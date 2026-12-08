# File e persistenza — Implementation Plan

> **Chiuso.** Pezzo completato e unito in `develop` (vedi `docs/progress/JOURNAL.md`); le caselle sono state spuntate a posteriori il 2026-12-08, perché all'epoca il piano non si spuntava.

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Rendere sicure rispetto a interruzioni e chiamate concorrenti tre scritture: il provisioning di un tenant, i temporanei dell'updater, i file di configurazione Asterisk generati.

**Architecture:** Tre fix indipendenti, uno per crate. `provision_tenant` e `generate_config` prendono un lock async di processo (`tokio::sync::Mutex` statico). `generate_config` scrive ogni file su un temporaneo nella stessa directory e lo rinomina sul nome finale. `install_from_url` usa una guardia RAII che rimuove i temporanei quando l'installazione non si completa, anche per cancellazione del future.

**Tech Stack:** Rust edition 2024, tokio (`sync`), mongodb, reqwest, tar/flate2, zipsign-api, testcontainers.

**Spec:** `docs/superpowers/specs/2026-10-04-files-persistence-design.md`

## Global Constraints

- Zero `unwrap`/`expect`/`panic!` nei `src/` di produzione (nei test sono ammessi).
- Ogni fix ha almeno un test che fallisce senza il fix. Scrivere prima il test, eseguirlo, registrare il fallimento (RED), poi il fix (GREEN). I test dichiarati "guardia" nel task passano già prima: va scritto nel report.
- Tutti i comandi `cargo test` usano `--no-fail-fast`, così ogni binario di test gira anche se un altro fallisce.
- Nessuna rinomina e nessuna modifica a codice non elencato nel task.
- Il comando della suite completa resta `cargo test --workspace -- --test-threads=1`.
- Commit senza trailer `Co-Authored-By` e senza riferimenti AI.
- Output di build e test su file, poi `echo EXIT_CODE=$?`. Nessuna pipe. Directory dei log: `.superpowers/sdd/2026-10-04-files-persistence/logs/` (git-ignored). Non usare `/tmp`.
- Ricerche strutturali (definizioni, chiamanti): strumenti `codebase-memory-mcp` (`search_graph`, `trace_path`) prima di `grep`. `grep` solo per letterali e file non di codice.
- Testi, commenti e messaggi in italiano. Identificatori nella forma originale.
- I test di `yggdrasil-db` e `yggdrasil-telephony` usano MongoDB via testcontainers: serve Docker.

## Review Focus

Condizioni che la spec implica e che nessun test del piano esercita in modo deterministico. Punti di controllo per il reviewer, da verificare leggendo il codice:

1. Crash del processo tra la scrittura del temporaneo e il rename: il file finale deve restare quello vecchio, intero. Il temporaneo residuo deve essere sovrascritto alla generazione successiva, con i permessi giusti prima del contenuto.
2. Il lock di `generate_config` deve coprire anche la lettura da Mongo, non solo la scrittura: altrimenti l'ultima scrittura può contenere dati più vecchi.
3. Nessun rollback multi-file: se il terzo file fallisce i primi due restano nuovi. Deve essere dichiarato nel doc comment.
4. La guardia dell'updater non deve rimuovere nulla di un'installazione riuscita (directory finale, symlink `current`).
5. Due istanze `yggdrasil` sullo stesso MongoDB: il lock di processo di `provision_tenant` non le copre. Deve essere dichiarato nel doc comment.

---

### Task 1: `provision_tenant` serializzato (voce G)

**Files:**
- Modify: `crates/yggdrasil-db/Cargo.toml`
- Modify: `crates/yggdrasil-db/src/tenant.rs`
- Test: `crates/yggdrasil-db/tests/provisioning.rs`

**Interfaces:**
- Consumes: `yggdrasil_db::{MigrationSet, MigrationStep, DbError, provision_tenant, get_tenant, TenantSlug, TenantStatus}`. `MigrationStep { version: u32, description: &'static str, up: fn(&Database) -> BoxFuture<'_, Result<(), DbError>>, down: fn(&Database) -> BoxFuture<'_, Result<(), DbError>> }`.
- Produces: `provision_tenant` è sicura per chiamate concorrenti nello stesso processo. Firma invariata.

- [x] **Step 1: Scrivere il test che fallisce**

In `crates/yggdrasil-db/tests/provisioning.rs` aggiungere agli import in testa (senza duplicare nomi già importati):

```rust
use futures::future::BoxFuture;
use mongodb::Database;
use std::sync::atomic::{AtomicUsize, Ordering};
use yggdrasil_db::MigrationStep;
```

e in fondo al file:

```rust
static CONCURRENT_UP_CALLS: AtomicUsize = AtomicUsize::new(0);

fn counting_up(db: &Database) -> BoxFuture<'_, Result<(), DbError>> {
    Box::pin(async move {
        CONCURRENT_UP_CALLS.fetch_add(1, Ordering::SeqCst);
        // Una scrittura reale: cede il controllo al runtime, così senza
        // serializzazione l'altra chiamata entra qui prima che questa
        // registri la versione come applicata.
        db.collection::<mongodb::bson::Document>("concurrent_probe")
            .insert_one(doc! { "probe": true })
            .await?;
        Ok(())
    })
}

fn counting_down(_db: &Database) -> BoxFuture<'_, Result<(), DbError>> {
    Box::pin(async { Ok(()) })
}

const COUNTING_SET: MigrationSet = MigrationSet {
    owner: "test-concurrent",
    steps: &[MigrationStep {
        version: 1,
        description: "conta le esecuzioni",
        up: counting_up,
        down: counting_down,
    }],
};

/// Due provisioning concorrenti dello stesso tenant nuovo devono comportarsi
/// come due chiamate in sequenza: la prima crea e migra, la seconda trova il
/// tenant `Active` e non fa nulla.
#[tokio::test]
async fn concurrent_provisioning_of_same_tenant_runs_migrations_once() {
    let mongo = common::start().await;
    let slug = TenantSlug::parse("delta").unwrap();

    let (first, second) = tokio::join!(
        provision_tenant(&mongo.ctx, slug.clone(), "Delta", &EMPTY_SET, &COUNTING_SET),
        provision_tenant(&mongo.ctx, slug.clone(), "Delta", &EMPTY_SET, &COUNTING_SET),
    );

    assert!(first.is_ok(), "prima chiamata: {first:?}");
    assert!(second.is_ok(), "seconda chiamata: {second:?}");
    let doc = get_tenant(&mongo.ctx, &slug).await.unwrap().unwrap();
    assert_eq!(doc.status, TenantStatus::Active);
    assert_eq!(
        CONCURRENT_UP_CALLS.load(Ordering::SeqCst),
        1,
        "la migrazione del tenant deve essere eseguita una sola volta"
    );
}
```

Se `DbError` non converte da `mongodb::error::Error` con `?`, usare la conversione che il crate già offre (leggere `crates/yggdrasil-db/src/error.rs`) e riportarlo. Se le migrazioni dei test esistenti in `tests/migrations.rs` costruiscono gli step in un altro modo, seguire quello stile mantenendo lo stesso comportamento.

- [x] **Step 2: Eseguire il test e verificare che fallisce**

```bash
mkdir -p .superpowers/sdd/2026-10-04-files-persistence/logs
cargo test --no-fail-fast -p yggdrasil-db --test provisioning concurrent_provisioning > .superpowers/sdd/2026-10-04-files-persistence/logs/t1-red.log 2>&1; echo EXIT_CODE=$?
```

Expected: `EXIT_CODE=101`. Fallisce su `seconda chiamata` o `prima chiamata` (errore di chiave duplicata sull'inserimento del tenant) oppure sul contatore diverso da 1. Registrare nel report quale delle due.

- [x] **Step 3: Aggiungere la dipendenza**

In `crates/yggdrasil-db/Cargo.toml`, in `[dependencies]`, aggiungere:

```toml
tokio = { workspace = true, features = ["sync"] }
```

La riga `tokio` già presente in `[dev-dependencies]` resta invariata.

- [x] **Step 4: Implementare il lock**

In `crates/yggdrasil-db/src/tenant.rs`, sopra il doc comment di `provision_tenant`, aggiungere:

```rust
/// Serializza `provision_tenant` nel processo. Il provisioning è raro (wizard
/// di primo avvio) e fa più passi non atomici su MongoDB: un lock unico è più
/// semplice e più sicuro di un lock per slug.
static PROVISION_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
```

Nel doc comment di `provision_tenant` sostituire l'intera sezione `# Concorrenza` (dal titolo fino alla fine del commento) con:

```rust
/// # Concorrenza
///
/// Le chiamate concorrenti nello stesso processo sono eseguite in sequenza
/// (lock di processo): due provisioning dello stesso `slug` si comportano come
/// due chiamate successive, la seconda trova il tenant `Active` e non fa nulla.
///
/// Il lock NON copre più processi: due istanze di `yggdrasil` collegate allo
/// stesso MongoDB possono ancora intrecciare il provisioning dello stesso
/// tenant. È uno scenario non previsto; servirebbe un lease nel database.
```

Come prima istruzione del corpo di `provision_tenant` aggiungere:

```rust
    let _guard = PROVISION_LOCK.lock().await;
```

- [x] **Step 5: Verificare**

```bash
cargo test --no-fail-fast -p yggdrasil-db -- --test-threads=1 > .superpowers/sdd/2026-10-04-files-persistence/logs/t1-green.log 2>&1; echo EXIT_CODE=$?
cargo clippy -p yggdrasil-db --all-targets -- -D warnings > .superpowers/sdd/2026-10-04-files-persistence/logs/t1-clippy.log 2>&1; echo EXIT_CODE=$?
cargo fmt --all --check > .superpowers/sdd/2026-10-04-files-persistence/logs/t1-fmt.log 2>&1; echo EXIT_CODE=$?
```

Expected: tre `EXIT_CODE=0`. Se `cargo fmt --all --check` fallisce, eseguire `rustfmt` solo sui file toccati.

- [x] **Step 6: Commit**

```bash
git add crates/yggdrasil-db/Cargo.toml crates/yggdrasil-db/src/tenant.rs crates/yggdrasil-db/tests/provisioning.rs Cargo.lock
git commit -m "fix: provision_tenant serializzato con un lock di processo"
```

---

### Task 2: Pulizia dei temporanei dell'updater (voce J)

**Files:**
- Modify: `crates/yggdrasil-updater/src/install.rs` (`install_from_url` e una struct privata nuova)
- Test: `crates/yggdrasil-updater/tests/install.rs`

**Interfaces:**
- Consumes: helper già presenti in `tests/install.rs`: `build_signed_tarball(signing_key: &SigningKey) -> Vec<u8>`, `test_signing_key() -> SigningKey`. `install_from_url(client: &reqwest::Client, download_url: &str, public_keys: &[VerifyingKey], target: VersionedInstall) -> Result<InstalledVersion, UpdaterError>`. I temporanei vivono in `<root>/versions/<component>/`: `.download-<version>.tar.gz.tmp` (file) e `.extract-<version>.tmp` (directory).
- Produces: nessun temporaneo resta in `<root>/versions/<component>/` dopo un'installazione non completata. Firma invariata.

- [x] **Step 1: Scrivere i test che falliscono**

In `crates/yggdrasil-updater/tests/install.rs` aggiungere in fondo:

```rust
/// Nomi delle voci temporanee (`*.tmp`) rimaste nella directory del
/// componente `asterisk`.
fn temporary_leftovers(root: &std::path::Path) -> Vec<String> {
    let component_dir = root.join("versions").join("asterisk");
    let Ok(entries) = std::fs::read_dir(component_dir) else {
        return Vec::new();
    };
    entries
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name.ends_with(".tmp"))
        .collect()
}

fn asterisk_target(root: &std::path::Path) -> VersionedInstall {
    VersionedInstall {
        component: "asterisk".to_string(),
        version: "22.0.1".to_string(),
        root: root.to_path_buf(),
    }
}

/// Server che manda un primo pezzo di body e poi `tail`: un errore (la
/// connessione si interrompe a metà) oppure uno stallo senza fine.
async fn start_partial_body_server(stall_forever: bool) -> String {
    use axum::body::Body;
    use futures::StreamExt;

    let app = Router::new().route(
        "/artifact.tar.gz",
        get(move || async move {
            let first = futures::stream::once(async {
                Ok::<Vec<u8>, std::io::Error>(b"inizio del download".to_vec())
            });
            let tail = futures::stream::once(async move {
                if stall_forever {
                    std::future::pending::<()>().await;
                }
                Err::<Vec<u8>, std::io::Error>(std::io::Error::other("connessione interrotta"))
            });
            Body::from_stream(first.chain(tail))
        }),
    );
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    format!("http://{addr}/artifact.tar.gz")
}

#[tokio::test]
async fn interrupted_download_leaves_no_temporary_file() {
    let url = start_partial_body_server(false).await;
    let tmp = tempfile::tempdir().unwrap();
    let client = reqwest::Client::new();

    let result = install_from_url(
        &client,
        &url,
        &[test_signing_key().verifying_key()],
        asterisk_target(tmp.path()),
    )
    .await;

    assert!(result.is_err(), "il download interrotto deve fallire");
    assert_eq!(temporary_leftovers(tmp.path()), Vec::<String>::new());
}

#[tokio::test]
async fn unextractable_archive_leaves_no_temporary_file_or_directory() {
    // Un gzip valido e firmato che non contiene un tar: la firma passa,
    // l'estrazione fallisce.
    let signing_key = test_signing_key();
    let mut not_a_tar_gz = Vec::new();
    {
        use std::io::Write;
        let mut encoder =
            flate2::write::GzEncoder::new(&mut not_a_tar_gz, flate2::Compression::default());
        encoder
            .write_all(&[0xFFu8; 4096])
            .unwrap();
        encoder.finish().unwrap();
    }
    let mut signed = Vec::new();
    zipsign_api::sign::copy_and_sign_tar(
        &mut Cursor::new(not_a_tar_gz),
        &mut Cursor::new(&mut signed),
        std::slice::from_ref(&signing_key),
        None,
    )
    .unwrap();
    let url = start_artifact_server(signed).await;
    let tmp = tempfile::tempdir().unwrap();
    let client = reqwest::Client::new();

    let result = install_from_url(
        &client,
        &url,
        &[signing_key.verifying_key()],
        asterisk_target(tmp.path()),
    )
    .await;

    assert!(
        matches!(result, Err(yggdrasil_updater::UpdaterError::Io(_))),
        "l'estrazione di un archivio non valido deve fallire con un errore di I/O"
    );
    assert_eq!(temporary_leftovers(tmp.path()), Vec::<String>::new());
}

/// Lo shutdown del servizio può cancellare l'installazione a metà download
/// (il future viene abbandonato): anche in quel caso non deve restare nulla.
#[tokio::test]
async fn cancelled_download_leaves_no_temporary_file() {
    let url = start_partial_body_server(true).await;
    let tmp = tempfile::tempdir().unwrap();
    let client = reqwest::Client::new();

    let outcome = tokio::time::timeout(
        std::time::Duration::from_millis(800),
        install_from_url(
            &client,
            &url,
            &[test_signing_key().verifying_key()],
            asterisk_target(tmp.path()),
        ),
    )
    .await;

    assert!(
        outcome.is_err(),
        "il download in stallo deve essere ancora in corso quando viene cancellato"
    );
    assert_eq!(temporary_leftovers(tmp.path()), Vec::<String>::new());
}
```

Se `futures` o `flate2` non sono risolvibili nei test del crate, aggiungerli a `[dev-dependencies]` di `crates/yggdrasil-updater/Cargo.toml` con `{ workspace = true }` e riportarlo (sono già dipendenze normali del crate, quindi dovrebbero essere visibili). Se il test dell'archivio non estraibile non fallisce in estrazione ma prima (firma) o non fallisce affatto, non forzarlo: riportare l'esito esatto e fermarsi con NEEDS_CONTEXT su quel solo test, completando gli altri due.

- [x] **Step 2: Eseguire i test e verificare che falliscono**

```bash
mkdir -p .superpowers/sdd/2026-10-04-files-persistence/logs
cargo test --no-fail-fast -p yggdrasil-updater --test install > .superpowers/sdd/2026-10-04-files-persistence/logs/t2-red.log 2>&1; echo EXIT_CODE=$?
```

Expected: `EXIT_CODE=101`. Falliscono i tre test nuovi sull'asserzione `temporary_leftovers` (elenco non vuoto); i tre test esistenti passano.

- [x] **Step 3: Implementare la guardia**

In `crates/yggdrasil-updater/src/install.rs`, sopra `install_from_url`, aggiungere:

```rust
/// Rimuove i temporanei di un'installazione quando esce dallo scope: file di
/// download e directory di estrazione. Copre errore, timeout, limite di
/// dimensione superato e anche la cancellazione del future a metà download
/// (per esempio lo shutdown del servizio). A installazione riuscita i due
/// percorsi non esistono più (il download è stato rimosso, la directory di
/// estrazione rinominata in quella finale), quindi la rimozione non fa nulla.
/// Gli errori di pulizia sono ignorati: non devono mascherare quello originale.
struct TemporaryCleanup {
    download: PathBuf,
    extract: PathBuf,
}

impl Drop for TemporaryCleanup {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.download);
        let _ = std::fs::remove_dir_all(&self.extract);
    }
}
```

In `install_from_url`, il blocco

```rust
    std::fs::create_dir_all(&comp_dir)?;

    let tmp_download = comp_dir.join(format!(".download-{}.tar.gz.tmp", target.version));
```

diventa

```rust
    std::fs::create_dir_all(&comp_dir)?;

    let tmp_download = comp_dir.join(format!(".download-{}.tar.gz.tmp", target.version));
    let tmp_extract = comp_dir.join(format!(".extract-{}.tmp", target.version));
    let _cleanup = TemporaryCleanup {
        download: tmp_download.clone(),
        extract: tmp_extract.clone(),
    };
```

e più sotto rimuovere la riga, ora duplicata,

```rust
    let tmp_extract = comp_dir.join(format!(".extract-{}.tmp", target.version));
```

Non toccare altro: il ramo che rimuove il download dopo una firma non valida e la pulizia preventiva di `tmp_extract` restano come sono. Non modificare `download_to_file`: il test `download_body_stall_hits_timeout` nel modulo `tests` dello stesso file legge il file parziale lasciato da quella funzione.

- [x] **Step 4: Verificare**

```bash
cargo test --no-fail-fast -p yggdrasil-updater > .superpowers/sdd/2026-10-04-files-persistence/logs/t2-green.log 2>&1; echo EXIT_CODE=$?
cargo clippy -p yggdrasil-updater --all-targets -- -D warnings > .superpowers/sdd/2026-10-04-files-persistence/logs/t2-clippy.log 2>&1; echo EXIT_CODE=$?
cargo fmt --all --check > .superpowers/sdd/2026-10-04-files-persistence/logs/t2-fmt.log 2>&1; echo EXIT_CODE=$?
```

Expected: tre `EXIT_CODE=0`; tutti i test del crate passano, compresi quelli del modulo `tests` di `src/install.rs`. Se `cargo fmt --all --check` fallisce, eseguire `rustfmt` solo sui file toccati.

- [x] **Step 5: Commit**

```bash
git add crates/yggdrasil-updater
git commit -m "fix: l'updater rimuove i temporanei di un'installazione non completata"
```

---

### Task 3: `generate_config` atomico e serializzato (voce H)

**Files:**
- Modify: `crates/yggdrasil-telephony/Cargo.toml`
- Modify: `crates/yggdrasil-telephony/src/config_gen.rs`
- Test: `crates/yggdrasil-telephony/tests/config_gen.rs`

**Interfaces:**
- Consumes: helper già presenti in `tests/config_gen.rs`: `make_active_tenant(mongo: &MongoContext, slug: &str, display_name: &str)` (async), `create_extension`, `generate_config(mongo: &MongoContext, config_dir: &Path) -> Result<(), TelephonyError>`.
- Produces: `generate_config` scrive `pjsip.conf`, `extensions.conf`, `queues.conf` con temporaneo + rename ed è serializzata nel processo. Firma invariata. Nome dei temporanei: `.{nome}.tmp` nella stessa directory.

- [x] **Step 1: Scrivere i test**

In fondo a `crates/yggdrasil-telephony/tests/config_gen.rs`:

```rust
/// Nomi dei file temporanei (`*.tmp`) rimasti nella directory di configurazione.
fn temporary_leftovers(dir: &std::path::Path) -> Vec<String> {
    std::fs::read_dir(dir)
        .unwrap()
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name.ends_with(".tmp"))
        .collect()
}

/// Con la sostituzione atomica (temporaneo + rename) chi ha già aperto un
/// file continua a leggere il contenuto precedente, intero: non vede mai un
/// file troncato o scritto a metà. Con la scrittura in place leggerebbe il
/// contenuto nuovo (o un file vuoto).
#[tokio::test]
async fn regeneration_replaces_files_atomically_for_an_open_reader() {
    use std::io::Read;
    let mongo = common::start().await;
    let tmp = tempfile::tempdir().unwrap();
    let names = ["pjsip.conf", "extensions.conf", "queues.conf"];
    let mut readers = Vec::new();
    for name in names {
        let path = tmp.path().join(name);
        std::fs::write(&path, format!("contenuto precedente di {name}")).unwrap();
        readers.push((name, std::fs::File::open(&path).unwrap()));
    }

    generate_config(&mongo.ctx, tmp.path()).await.unwrap();

    for (name, mut reader) in readers {
        let mut seen = String::new();
        reader.read_to_string(&mut seen).unwrap();
        assert_eq!(
            seen,
            format!("contenuto precedente di {name}"),
            "il lettore già aperto di {name} deve vedere il contenuto precedente intero"
        );
        let current = std::fs::read_to_string(tmp.path().join(name)).unwrap();
        assert_ne!(
            current, seen,
            "{name} deve essere stato sostituito dal contenuto nuovo"
        );
    }
}

#[tokio::test]
async fn successful_generation_leaves_no_temporary_files() {
    let mongo = common::start().await;
    let tmp = tempfile::tempdir().unwrap();

    generate_config(&mongo.ctx, tmp.path()).await.unwrap();

    assert_eq!(temporary_leftovers(tmp.path()), Vec::<String>::new());
}

/// Se un file non può essere sostituito, l'errore viene propagato e non
/// resta alcun temporaneo. `queues.conf` è reso non sostituibile mettendo al
/// suo posto una directory non vuota.
#[tokio::test]
async fn failed_generation_reports_the_error_and_leaves_no_temporary_files() {
    let mongo = common::start().await;
    let tmp = tempfile::tempdir().unwrap();
    std::fs::create_dir(tmp.path().join("queues.conf")).unwrap();
    std::fs::write(tmp.path().join("queues.conf").join("occupato"), "x").unwrap();

    let result = generate_config(&mongo.ctx, tmp.path()).await;

    assert!(result.is_err(), "la generazione deve fallire");
    assert_eq!(temporary_leftovers(tmp.path()), Vec::<String>::new());
    let pjsip = std::fs::read_to_string(tmp.path().join("pjsip.conf")).unwrap();
    assert!(
        pjsip.contains("[transport-udp]"),
        "i file scritti prima dell'errore devono essere completi"
    );
}

/// Più rigenerazioni simultanee (richieste CRUD concorrenti) non devono
/// intrecciarsi: tutte riescono e i file finali sono completi.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_generations_all_succeed_with_complete_files() {
    let mongo = common::start().await;
    make_active_tenant(&mongo.ctx, "acme", "Acme").await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());
    create_extension(&db, "100", "Uno", "acme").await.unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let ctx = std::sync::Arc::new(mongo.ctx);

    let mut handles = Vec::new();
    for _ in 0..16 {
        let ctx = ctx.clone();
        let dir = tmp.path().to_path_buf();
        handles.push(tokio::spawn(
            async move { generate_config(&ctx, &dir).await },
        ));
    }
    for handle in handles {
        handle
            .await
            .unwrap()
            .expect("ogni rigenerazione concorrente deve riuscire");
    }

    let pjsip = std::fs::read_to_string(tmp.path().join("pjsip.conf")).unwrap();
    assert!(pjsip.contains("[transport-udp]"));
    assert!(pjsip.contains("[acme-100]"));
    let dialplan = std::fs::read_to_string(tmp.path().join("extensions.conf")).unwrap();
    assert!(dialplan.contains("exten => 100,1,Dial(PJSIP/acme-100)"));
    assert_eq!(temporary_leftovers(tmp.path()), Vec::<String>::new());
}
```

Se `let ctx = std::sync::Arc::new(mongo.ctx);` non compila (spostamento parziale da `TestMongo`), ottenere un contesto condivisibile nel modo più semplice che il crate offre (per esempio `MongoContext::connect(&mongo.uri)` se `uri` è disponibile nel `common` di questo crate) e riportarlo. Il container deve restare vivo fino alla fine del test.

- [x] **Step 2: Eseguire i test e registrare il rosso**

```bash
mkdir -p .superpowers/sdd/2026-10-04-files-persistence/logs
cargo test --no-fail-fast -p yggdrasil-telephony --test config_gen -- --test-threads=1 > .superpowers/sdd/2026-10-04-files-persistence/logs/t3-red.log 2>&1; echo EXIT_CODE=$?
```

Expected: `EXIT_CODE=101`. Fallisce `regeneration_replaces_files_atomically_for_an_open_reader` (il lettore vede il contenuto nuovo). Gli altri tre test nuovi passano già: sono guardie (nessun temporaneo esiste nel codice attuale; la scrittura in place non si intreccia in modo osservabile). Registrare nel report l'esito reale di ciascuno dei quattro.

- [x] **Step 3: Aggiungere la dipendenza**

In `crates/yggdrasil-telephony/Cargo.toml`, in `[dependencies]`, aggiungere:

```toml
tokio = { workspace = true, features = ["sync"] }
```

La riga `tokio` già presente in `[dev-dependencies]` resta invariata.

- [x] **Step 4: Scrittura atomica, ancora senza lock**

In `crates/yggdrasil-telephony/src/config_gen.rs` sostituire l'intera funzione `write_secret_file` (doc comment compreso) con:

```rust
/// Scrive `contents` in `path` in modo atomico: scrive un file temporaneo
/// nella stessa directory (`.{nome}.tmp`), lo sincronizza su disco e lo
/// rinomina sul nome finale. Chi legge `path` vede sempre il file precedente
/// intero o quello nuovo intero, mai un file troncato; un crash a metà lascia
/// intatto il file precedente.
///
/// `mode`: se `Some`, il temporaneo nasce con quei permessi e, se esisteva già
/// (residuo di un crash) con permessi diversi, viene riportato a quei
/// permessi PRIMA di scriverci il contenuto. Usato a `0o600` per i file che
/// contengono segreti SIP: il file finale non è mai esposto con permessi più
/// ampi. Se `None`, valgono i permessi di default del processo.
///
/// In caso di errore il temporaneo viene rimosso e il file finale non cambia.
fn write_atomic(path: &Path, contents: &str, mode: Option<u32>) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};

    let file_name = path.file_name().ok_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "percorso di configurazione senza nome di file",
        )
    })?;
    let tmp_path = path.with_file_name(format!(".{}.tmp", file_name.to_string_lossy()));

    let write_and_rename = || -> std::io::Result<()> {
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create(true).truncate(true);
        if let Some(mode) = mode {
            options.mode(mode);
        }
        let mut file = options.open(&tmp_path)?;
        if let Some(mode) = mode {
            file.set_permissions(std::fs::Permissions::from_mode(mode))?;
        }
        file.write_all(contents.as_bytes())?;
        file.sync_all()?;
        std::fs::rename(&tmp_path, path)
    };

    let result = write_and_rename();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp_path);
    }
    result
}
```

e in fondo a `generate_config` le tre righe

```rust
    write_secret_file(&config_dir.join("pjsip.conf"), &pjsip)?;
    std::fs::write(config_dir.join("extensions.conf"), dialplan)?;
    write_secret_file(&config_dir.join("queues.conf"), &queues_conf)?;
```

diventano

```rust
    // Nessun rollback tra i tre file: se una scrittura fallisce, quelli già
    // sostituiti restano nuovi. Ogni singolo file è comunque sempre intero.
    write_atomic(&config_dir.join("pjsip.conf"), &pjsip, Some(0o600))?;
    write_atomic(&config_dir.join("extensions.conf"), &dialplan, None)?;
    write_atomic(&config_dir.join("queues.conf"), &queues_conf, Some(0o600))?;
```

- [x] **Step 5: Eseguire i test senza lock e registrare l'esito della concorrenza**

```bash
for i in 1 2 3 4 5; do cargo test --no-fail-fast -p yggdrasil-telephony --test config_gen -- --test-threads=1 > .superpowers/sdd/2026-10-04-files-persistence/logs/t3-nolock-$i.log 2>&1; echo "run $i EXIT_CODE=$?"; done
```

Expected: `regeneration_replaces_files_atomically_for_an_open_reader` ora passa. `concurrent_generations_all_succeed_with_complete_files` può fallire in uno o più run (due chiamate condividono lo stesso nome di temporaneo: il rename della seconda non trova più il file). La corsa tra thread non è deterministica: registrare nel report in quanti run su 5 fallisce, anche se sono zero. Non modificare il test per forzare il fallimento.

- [x] **Step 6: Aggiungere il lock**

In `crates/yggdrasil-telephony/src/config_gen.rs`, sopra `generate_config`, aggiungere:

```rust
/// Serializza `generate_config` nel processo. Tutti i tenant condividono la
/// stessa directory di configurazione e gli stessi tre file: senza lock due
/// rigenerazioni simultanee (richieste CRUD concorrenti) userebbero gli
/// stessi file temporanei e potrebbero scrivere dati letti prima di quelli di
/// un'altra. Il lock copre anche la lettura da MongoDB, così l'ultima
/// scrittura contiene sempre i dati più recenti.
static GENERATE_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
```

Come prima istruzione del corpo di `generate_config` aggiungere:

```rust
    let _guard = GENERATE_LOCK.lock().await;
```

Aggiornare il doc comment di modulo in testa al file con una frase in coda: `I tre file sono sostituiti in modo atomico (temporaneo + rename) e la generazione è serializzata nel processo; non c'è rollback tra i file.`

- [x] **Step 7: Verificare**

```bash
for i in 1 2 3 4 5; do cargo test --no-fail-fast -p yggdrasil-telephony --test config_gen -- --test-threads=1 > .superpowers/sdd/2026-10-04-files-persistence/logs/t3-green-$i.log 2>&1; echo "run $i EXIT_CODE=$?"; done
cargo test --no-fail-fast -p yggdrasil-telephony -- --test-threads=1 > .superpowers/sdd/2026-10-04-files-persistence/logs/t3-crate.log 2>&1; echo EXIT_CODE=$?
cargo test --no-fail-fast -p yggdrasil-server --test queues --test extensions --test trunks --test telephony_end_to_end -- --test-threads=1 > .superpowers/sdd/2026-10-04-files-persistence/logs/t3-server.log 2>&1; echo EXIT_CODE=$?
cargo clippy -p yggdrasil-telephony -p yggdrasil-server --all-targets -- -D warnings > .superpowers/sdd/2026-10-04-files-persistence/logs/t3-clippy.log 2>&1; echo EXIT_CODE=$?
cargo fmt --all --check > .superpowers/sdd/2026-10-04-files-persistence/logs/t3-fmt.log 2>&1; echo EXIT_CODE=$?
```

Expected: tutti `EXIT_CODE=0`, in tutti e 5 i run. Se `cargo fmt --all --check` fallisce, eseguire `rustfmt` solo sui file toccati.

- [x] **Step 8: Commit**

```bash
git add crates/yggdrasil-telephony Cargo.lock
git commit -m "fix: generate_config sostituisce i file in modo atomico ed è serializzata"
```

---

### Task 4: Verifica finale e documentazione di stato

**Files:**
- Modify: `docs/progress/STATE.md`
- Modify: `docs/progress/JOURNAL.md`

**Interfaces:**
- Consumes: i commit dei Task 1–3.
- Produces: niente.

- [x] **Step 1: Suite completa, clippy, fmt, controllo `unwrap`**

Sia `BASE` il commit da cui parte il branch (`git merge-base develop HEAD`).

```bash
mkdir -p .superpowers/sdd/2026-10-04-files-persistence/logs
cargo test --workspace -- --test-threads=1 > .superpowers/sdd/2026-10-04-files-persistence/logs/t4-suite.log 2>&1; echo EXIT_CODE=$?
cargo clippy --workspace --all-targets -- -D warnings > .superpowers/sdd/2026-10-04-files-persistence/logs/t4-clippy.log 2>&1; echo EXIT_CODE=$?
cargo fmt --all --check > .superpowers/sdd/2026-10-04-files-persistence/logs/t4-fmt.log 2>&1; echo EXIT_CODE=$?
git diff $(git merge-base develop HEAD)..HEAD -- 'crates/*/src' > .superpowers/sdd/2026-10-04-files-persistence/logs/t4-src.diff; echo EXIT_CODE=$?
grep -n '^+.*\(\.unwrap()\|\.expect(\|panic!(\)' .superpowers/sdd/2026-10-04-files-persistence/logs/t4-src.diff; echo EXIT_CODE=$?
```

Expected: i primi quattro `EXIT_CODE=0`. L'ultimo `grep` non stampa righe (`EXIT_CODE=1`). Calcolare il totale dei test sommando i `N passed` delle righe `test result:` del log; atteso 321 (313 + 8 nuovi: 1 db, 3 updater, 4 telephony), con `0 failed` ovunque. Se il totale reale è diverso, scrivere nei documenti il numero reale e segnalarlo. Se un test fallisce o clippy/fmt non sono puliti: non toccare i documenti, non committare, riportare BLOCKED.

- [x] **Step 2: Voce di completamento in `STATE.md`**

Aggiornare la riga `Aggiornato:` in `Aggiornato: 2026-10-04 (backlog residuo, tema 3 di 3: file e persistenza)`.

Inserire, subito prima di `## PROSSIMA AZIONE CONCRETA`:

```
- **File e persistenza** (backlog residuo, tema 3 di 3; branch `feat/files-persistence`): tre
  fix. `provision_tenant` è serializzata da un lock di processo: due provisioning concorrenti
  dello stesso tenant si comportano come due chiamate in sequenza (chiusi il TOCTOU
  sull'inserimento e le migrazioni applicate in parallelo). `install_from_url` rimuove i
  temporanei `.download-*.tmp` e `.extract-*.tmp` quando l'installazione non si completa:
  errore, timeout, limite superato, archivio non estraibile e cancellazione del future (lo
  shutdown che interrompe il download). `generate_config` sostituisce `pjsip.conf`,
  `extensions.conf` e `queues.conf` in modo atomico (temporaneo, `sync_all`, rename) ed è
  serializzata nel processo, lettura da MongoDB compresa. Rischi dichiarati: nessun rollback
  tra i tre file di configurazione; il lock di `provision_tenant` non copre due istanze
  `yggdrasil` sullo stesso MongoDB.
  Testato: suite completa 321 test passati, 0 falliti (prima 313); clippy e `cargo fmt`
  puliti; nessun `unwrap`/`expect`/`panic!` nuovo nei `src/` di produzione.
```

Nella sezione `## PROSSIMA AZIONE CONCRETA` (leggerla prima per intero):
- la prima frase diventa `Backlog residuo completato: tema 3 di 3 (file e persistenza) chiuso sul branch `feat/files-persistence`. Passi successivi:`;
- la voce sul merge diventa `- merge locale di `feat/files-persistence` in `develop`, fast-forward, solo dopo conferma utente (non ancora eseguito);`;
- rimuovere la voce di elenco `tema 3, file e persistenza: …` (chiusa da questo tema);
- lasciare invariate la voce `emerso dalla review finale del tema 2 …`, le voci `rinviato` e `scartato` e il paragrafo sul packaging.

- [x] **Step 3: Voce in `JOURNAL.md`**

Aggiungere in fondo al file:

```
## 2026-10-04 — Backlog residuo, tema 3: file e persistenza

Pezzo eseguito sul branch `feat/files-persistence`, spec in
`docs/superpowers/specs/2026-10-04-files-persistence-design.md`, piano in
`docs/superpowers/plans/2026-10-04-files-persistence.md`. Un commit per voce.

Voci chiuse:
- G: `provision_tenant` serializzata con un lock di processo (`tokio::sync::Mutex` statico).
- J: guardia RAII in `install_from_url` che rimuove download ed estrazione temporanei quando
  l'installazione non si completa, anche per cancellazione del future.
- H: `generate_config` scrive ogni file su un temporaneo `.{nome}.tmp`, lo sincronizza e lo
  rinomina; lock di processo sull'intera funzione.

Decisioni dell'utente:
- G: lock di processo, non lease nel database.
- H: `extensions.conf` mantiene i permessi di default; solo `pjsip.conf` e `queues.conf` sono
  `0600`. Nessun rollback multi-file.

Rischi dichiarati:
- G: due istanze `yggdrasil` sullo stesso MongoDB non sono coperte dal lock.
- H: se la scrittura di un file fallisce, quelli già sostituiti restano nuovi.
- H: il test di concorrenza non fallisce in modo deterministico senza il lock (la corsa tra
  thread non è riproducibile a comando); il lock è verificato a lettura.

Verifiche finali: suite completa 321 passati, 0 falliti; `clippy -D warnings` e
`cargo fmt --all --check` puliti.

### Backlog residuo ancora aperto

- Emersi dalla review finale del tema 2: messaggio "Setup completato…" su stop, scadenza del
  graceful shutdown HTTP plain, stop differito dalle query Mongo all'avvio, disconnessione
  cross-tenant sul 401 (accettata dall'utente, a backlog).
- Rinviato: drain delle chiamate attive allo shutdown (ADR-0004).
- Prossimo pezzo, con spec e piano propri: packaging/deploy (systemd, Asterisk reale).
```

Se nello Step 5 del Task 3 il test di concorrenza è fallito almeno una volta senza il lock, sostituire il terzo punto dei "Rischi dichiarati" con: `- H: senza il lock il test di concorrenza fallisce in N run su 5 (vedi log \`t3-nolock-*\`).`, con N reale letto dal report del Task 3 (`.superpowers/sdd/2026-10-04-files-persistence/task-3-report.md`).

- [x] **Step 4: Commit**

```bash
git add docs/progress/STATE.md docs/progress/JOURNAL.md
git commit -m "docs: stato tema 3 backlog residuo, file e persistenza"
```
