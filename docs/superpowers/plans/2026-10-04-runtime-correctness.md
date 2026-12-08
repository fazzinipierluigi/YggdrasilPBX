# Correttezza runtime — Implementation Plan

> **Chiuso.** Pezzo completato e unito in `develop` (vedi `docs/progress/JOURNAL.md`); le caselle sono state spuntate a posteriori il 2026-12-08, perché all'epoca il piano non si spuntava.

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Correggere sette difetti di runtime in server, supervisor e client ARI: ping senza timeout, reload durante il backoff, collisione Extension/Queue, cookie non rimosso sul 401, `/healthz` sotto `resolve_tenant`, `ctrl_c` fallito, SIGTERM non gestito.

**Architecture:** Sette fix piccoli e indipendenti, uno per task, ciascuno con il test che fallisce senza il fix. Due funzioni pubbliche nuove nel crate `yggdrasil-server` (`health_router`, `shutdown_signal`), usate da `main.rs` in entrambe le modalità. Nessun refactor.

**Tech Stack:** Rust edition 2024, tokio (signal unix), axum 0.8, axum-extra (cookie), reqwest, mongodb, testcontainers.

**Spec:** `docs/superpowers/specs/2026-10-04-runtime-correctness-design.md`

## Global Constraints

- Zero `unwrap`/`expect`/`panic!` nei `src/` di produzione (nei test sono ammessi).
- Ogni fix ha almeno un test che fallisce senza il fix. Scrivere prima il test, eseguirlo, registrare il fallimento, poi il fix.
- Nessuna rinomina e nessuna modifica a codice non elencato nel task.
- Il comando della suite completa resta `cargo test --workspace -- --test-threads=1`.
- Commit senza trailer `Co-Authored-By` e senza riferimenti AI.
- Output di build e test su file, poi `echo EXIT_CODE=$?`. Nessuna pipe. Directory dei log: `.superpowers/sdd/2026-10-04-runtime-correctness/logs/` (git-ignored). Non usare `/tmp`.
- Ricerche strutturali (definizioni, chiamanti): strumenti `codebase-memory-mcp` (`search_graph`, `trace_path`) prima di `grep`. `grep` solo per letterali e file non di codice.
- Testi, commenti e messaggi in italiano. Identificatori nella forma originale.
- I test dei crate `yggdrasil-server` e `yggdrasil-telephony` usano MongoDB via testcontainers: serve Docker.

## Review Focus

Condizioni che la spec implica e che nessun test del piano esercita. Punti di controllo per il reviewer, da verificare leggendo il codice:

1. Registrazione dei segnali fallita all'avvio: `main.rs` deve loggare l'errore e uscire con codice 1, senza servire richieste. Non testabile in modo deterministico.
2. Cablaggio di `/healthz` in modalità normale: `placeholder_app` vive in `main.rs` e i test usano una copia del router. Il reviewer verifica a lettura che in `main.rs` `/healthz` sia fuori dal layer `resolve_tenant`.
3. Due creazioni simultanee di Extension e Queue con lo stesso numero: possono passare entrambe il controllo. Deve intervenire la guardia di `generate_config` (un solo `exten`, `warn` nel log).
4. Errore interno (500) nei middleware di autenticazione: il cookie non deve essere rimosso.
5. Reload notificato mentre il supervisor è nel ciclo normale (non nel backoff): il comportamento esistente non deve cambiare.

---

### Task 1: Timeout su `AriClient::ping` (voce P)

**Files:**
- Modify: `crates/yggdrasil-ari/src/client.rs`
- Modify: `crates/yggdrasil-ari/Cargo.toml` (solo `[dev-dependencies]`)
- Test: `crates/yggdrasil-ari/tests/client.rs`

**Interfaces:**
- Consumes: niente.
- Produces: `AriClient::ping` restituisce `Err(AriError::Http(e))` con `e.is_timeout()` dopo 2 s senza risposta. Firma invariata.

- [x] **Step 1: Abilitare `net` e `time` di tokio nei test**

In `crates/yggdrasil-ari/Cargo.toml`, la riga di `[dev-dependencies]`

```toml
tokio = { workspace = true, features = ["macros", "rt-multi-thread"] }
```

diventa

```toml
tokio = { workspace = true, features = ["macros", "rt-multi-thread", "net", "time"] }
```

- [x] **Step 2: Scrivere il test che fallisce**

Aggiungere in fondo a `crates/yggdrasil-ari/tests/client.rs`:

```rust
/// Un Asterisk che accetta la connessione TCP ma non risponde mai non deve
/// bloccare `ping` a tempo indeterminato: l'health check del supervisor lo
/// attende dentro un ramo del proprio `select!`.
#[tokio::test]
async fn ping_times_out_when_server_accepts_but_never_responds() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        // Tiene aperte le connessioni accettate senza mai scrivere nulla.
        let mut held = Vec::new();
        loop {
            if let Ok((socket, _)) = listener.accept().await {
                held.push(socket);
            }
        }
    });
    let client = AriClient::new(format!("http://{addr}/ari"), "ari-user", "ari-pass");

    let result = tokio::time::timeout(std::time::Duration::from_secs(4), client.ping())
        .await
        .expect("ping deve terminare da solo entro 4 s, senza il timeout esterno del test");

    assert!(matches!(result, Err(AriError::Http(ref e)) if e.is_timeout()));
}
```

- [x] **Step 3: Eseguire il test e verificare che fallisce**

```bash
mkdir -p .superpowers/sdd/2026-10-04-runtime-correctness/logs
cargo test -p yggdrasil-ari --test client ping_times_out > .superpowers/sdd/2026-10-04-runtime-correctness/logs/t1-red.log 2>&1; echo EXIT_CODE=$?
```

Expected: `EXIT_CODE=101`; il log contiene `ping deve terminare da solo entro 4 s`.

- [x] **Step 4: Implementare il timeout**

In `crates/yggdrasil-ari/src/client.rs`, dopo `use crate::error::AriError;` aggiungere:

```rust
/// Timeout di una singola richiesta ARI. ARI gira in loopback: 2 s sono
/// ampi per una risposta normale e tengono limitato il tempo in cui un
/// Asterisk bloccato trattiene il chiamante (l'health check del supervisor).
const REQUEST_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(2);
```

In `ping`, la catena della richiesta diventa:

```rust
        let response = self
            .http
            .get(&url)
            .basic_auth(&self.username, Some(&self.password))
            .timeout(REQUEST_TIMEOUT)
            .send()
            .await?;
```

- [x] **Step 5: Verificare**

```bash
cargo test -p yggdrasil-ari > .superpowers/sdd/2026-10-04-runtime-correctness/logs/t1-green.log 2>&1; echo EXIT_CODE=$?
cargo clippy -p yggdrasil-ari --all-targets -- -D warnings > .superpowers/sdd/2026-10-04-runtime-correctness/logs/t1-clippy.log 2>&1; echo EXIT_CODE=$?
cargo fmt --all --check > .superpowers/sdd/2026-10-04-runtime-correctness/logs/t1-fmt.log 2>&1; echo EXIT_CODE=$?
```

Expected: tre `EXIT_CODE=0`.

- [x] **Step 6: Commit**

```bash
git add crates/yggdrasil-ari/Cargo.toml crates/yggdrasil-ari/src/client.rs crates/yggdrasil-ari/tests/client.rs
git commit -m "fix: AriClient::ping con timeout di 2 s"
```

---

### Task 2: Reload durante il backoff del supervisor (voce F2)

**Files:**
- Modify: `crates/yggdrasil-asterisk-supervisor/src/supervisor.rs` (blocco `if should_backoff`, in fondo a `run`)
- Test: `crates/yggdrasil-asterisk-supervisor/tests/lifecycle.rs`

**Interfaces:**
- Consumes: helper già presenti in `tests/lifecycle.rs`: `free_port() -> u16`, `test_config(data_dir: PathBuf, ari_port: u16) -> SupervisorConfig`, `fake_asterisk_path() -> PathBuf`, `start_count(config_dir: &Path) -> usize`, `wait_for_starts(config_dir: &Path, at_least: usize) -> usize` (async), `wait_for_listening(port: u16) -> bool` (async). Il fake va in crash una sola volta se nella directory di configurazione esiste `.fake_asterisk_exit_after_ms` con i millisecondi.
- Produces: niente usato da altri task.

- [x] **Step 1: Scrivere il test che fallisce**

Aggiungere in fondo a `crates/yggdrasil-asterisk-supervisor/tests/lifecycle.rs`:

```rust
/// Un reload notificato mentre il supervisor attende il backoff dopo un
/// crash deve interrompere il backoff e far ripartire il processo una sola
/// volta. Prima del fix il permesso del `Notify` restava in sospeso: il
/// processo ripartiva solo a backoff scaduto e veniva riavviato subito una
/// seconda volta.
#[tokio::test]
async fn reload_during_backoff_restarts_once_without_waiting() {
    let tmp = tempfile::tempdir().unwrap();
    let port = free_port();
    let mut config = test_config(tmp.path().to_path_buf(), port);
    // Intervallo breve per rilevare presto il crash; soglia alta perché un
    // avvio lento del fake sotto carico non venga scambiato per un crash.
    config.health_check_interval = Duration::from_millis(250);
    config.max_consecutive_health_check_failures = 20;
    // Backoff deliberatamente lungo: se il reload non lo interrompesse, il
    // secondo avvio non arriverebbe entro la scadenza del polling (5 s).
    config.restart_backoff = BackoffConfig {
        initial_delay: Duration::from_secs(30),
        max_delay: Duration::from_secs(30),
        multiplier: 2.0,
    };
    yggdrasil_asterisk_supervisor::generate_minimal_config(&config).unwrap();
    let config_dir = config.config_dir.clone();
    std::fs::write(config_dir.join(".fake_asterisk_exit_after_ms"), "300").unwrap();

    let (_shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel::<()>();
    let reload = std::sync::Arc::new(tokio::sync::Notify::new());
    let reload_for_run = reload.clone();
    let binary = fake_asterisk_path();

    let handle = tokio::spawn(async move {
        run(
            config,
            Some(binary),
            async move {
                let _ = shutdown_rx.await;
            },
            reload_for_run,
        )
        .await
    });

    assert_eq!(
        wait_for_starts(&config_dir, 1).await,
        1,
        "il processo deve partire una volta prima del crash"
    );

    // Crash a 300 ms dall'avvio, rilevato entro un health check (250 ms):
    // dopo 1,5 s il supervisor è nel backoff di 30 s.
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert_eq!(
        start_count(&config_dir),
        1,
        "durante il backoff non deve esserci un secondo avvio"
    );

    reload.notify_one();

    let starts_after_reload = wait_for_starts(&config_dir, 2).await;
    assert_eq!(
        starts_after_reload, 2,
        "il reload deve interrompere il backoff di 30 s e far ripartire il processo entro 5 s"
    );
    assert!(
        wait_for_listening(port).await,
        "il processo deve essere di nuovo in ascolto dopo il reload"
    );

    // Assestamento: il permesso del reload è stato consumato dal backoff,
    // quindi non deve seguire un riavvio extra.
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(
        start_count(&config_dir),
        2,
        "il reload notificato durante il backoff non deve causare un riavvio extra"
    );

    handle.abort();
}
```

- [x] **Step 2: Eseguire il test e verificare che fallisce**

```bash
mkdir -p .superpowers/sdd/2026-10-04-runtime-correctness/logs
cargo test -p yggdrasil-asterisk-supervisor --test lifecycle reload_during_backoff > .superpowers/sdd/2026-10-04-runtime-correctness/logs/t2-red.log 2>&1; echo EXIT_CODE=$?
```

Expected: `EXIT_CODE=101`; il log contiene `il reload deve interrompere il backoff di 30 s`.

- [x] **Step 3: Implementare il fix**

In `crates/yggdrasil-asterisk-supervisor/src/supervisor.rs`, il blocco

```rust
        if should_backoff {
            tokio::select! {
                _ = &mut shutdown => {
                    // Il processo è già terminato (crash o health-check): nessun kill da fare.
                    return Ok(());
                }
                _ = tokio::time::sleep(backoff) => {}
            }
            backoff = next_delay(backoff, &config.restart_backoff);
        }
```

diventa

```rust
        if should_backoff {
            tokio::select! {
                _ = &mut shutdown => {
                    // Il processo è già terminato (crash o health-check): nessun kill da fare.
                    return Ok(());
                }
                _ = reload.notified() => {
                    // Reload volontario durante il backoff: la configurazione
                    // è appena stata rigenerata, quindi si riparte subito.
                    // Il permesso del `Notify` viene consumato qui: senza
                    // questo ramo resterebbe in sospeso e farebbe riavviare
                    // una seconda volta il processo appena rilanciato.
                }
                _ = tokio::time::sleep(backoff) => {}
            }
            // L'escalation resta anche se il backoff è stato interrotto: il
            // crash è avvenuto.
            backoff = next_delay(backoff, &config.restart_backoff);
        }
```

Nel doc comment di `run`, la frase `Ascolta anche `reload`: quando notificato (dopo una modifica CRUD Extensions/Trunks/Queues), forza un riavvio immediato del processo, senza applicare il backoff (riservato ai crash reali) — vedi la distinzione `should_backoff` più sotto.` resta, seguita da una riga nuova: `Un reload notificato durante il backoff lo interrompe: il processo riparte subito, una sola volta.` (rispettare il ritorno a capo dei commenti `///`).

- [x] **Step 4: Verificare**

```bash
for i in 1 2 3 4 5; do cargo test -p yggdrasil-asterisk-supervisor --test lifecycle > .superpowers/sdd/2026-10-04-runtime-correctness/logs/t2-green-$i.log 2>&1; echo "run $i EXIT_CODE=$?"; done
cargo test -p yggdrasil-asterisk-supervisor -- --test-threads=1 > .superpowers/sdd/2026-10-04-runtime-correctness/logs/t2-crate.log 2>&1; echo EXIT_CODE=$?
cargo clippy -p yggdrasil-asterisk-supervisor --all-targets -- -D warnings > .superpowers/sdd/2026-10-04-runtime-correctness/logs/t2-clippy.log 2>&1; echo EXIT_CODE=$?
cargo fmt --all --check > .superpowers/sdd/2026-10-04-runtime-correctness/logs/t2-fmt.log 2>&1; echo EXIT_CODE=$?
```

Expected: tutti `EXIT_CODE=0`; i 5 run paralleli riportano `5 passed; 0 failed`.

- [x] **Step 5: Commit**

```bash
git add crates/yggdrasil-asterisk-supervisor/src/supervisor.rs crates/yggdrasil-asterisk-supervisor/tests/lifecycle.rs
git commit -m "fix: il reload durante il backoff del supervisor lo interrompe senza riavvio extra"
```

---

### Task 3: Collisione tra Extension e Queue (voce E)

**Files:**
- Modify: `crates/yggdrasil-telephony/Cargo.toml` (dipendenza `tracing`)
- Modify: `crates/yggdrasil-telephony/src/extension.rs` (`create_extension`)
- Modify: `crates/yggdrasil-telephony/src/queue.rs` (`create_queue`)
- Modify: `crates/yggdrasil-telephony/src/config_gen.rs` (`generate_config`)
- Test: `crates/yggdrasil-telephony/tests/extension.rs`, `tests/queue.rs`, `tests/config_gen.rs`
- Test: `crates/yggdrasil-server/tests/queues.rs`, `tests/extensions.rs`

**Interfaces:**
- Consumes: `yggdrasil_telephony::queue::find_queue(db: &Database, number: &str) -> Result<Option<Queue>, TelephonyError>`, `yggdrasil_telephony::extension::find_extension(db: &Database, number: &str) -> Result<Option<Extension>, TelephonyError>`. Gli handler HTTP mappano già `TelephonyError::AlreadyExists` a 409 (`crates/yggdrasil-server/src/extensions.rs:158`, `src/queues.rs:145`): non vanno toccati.
- Produces: `create_extension` e `create_queue` restituiscono `Err(TelephonyError::AlreadyExists)` se il numero è già usato dall'altra entità nello stesso database tenant.

- [x] **Step 1: Scrivere i test del crate telephony**

In fondo a `crates/yggdrasil-telephony/tests/extension.rs`:

```rust
#[tokio::test]
async fn create_fails_when_number_is_used_by_a_queue() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());
    yggdrasil_telephony::queue::create_queue(
        &db,
        "600",
        "Supporto",
        yggdrasil_telephony::queue::QueueStrategy::RingAll,
        vec![],
    )
    .await
    .unwrap();

    let result = create_extension(&db, "600", "Interno", "acme").await;

    assert!(matches!(
        result,
        Err(yggdrasil_telephony::TelephonyError::AlreadyExists)
    ));
    assert!(find_extension(&db, "600").await.unwrap().is_none());
}
```

In fondo a `crates/yggdrasil-telephony/tests/queue.rs`:

```rust
#[tokio::test]
async fn create_fails_when_number_is_used_by_an_extension() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());
    yggdrasil_telephony::extension::create_extension(&db, "600", "Interno", "acme")
        .await
        .unwrap();

    let result = create_queue(&db, "600", "Supporto", QueueStrategy::RingAll, vec![]).await;

    assert!(matches!(
        result,
        Err(yggdrasil_telephony::TelephonyError::AlreadyExists)
    ));
    assert!(find_queue(&db, "600").await.unwrap().is_none());
}
```

In fondo a `crates/yggdrasil-telephony/tests/config_gen.rs`:

```rust
/// Guardia contro dati già in collisione (o due creazioni simultanee che
/// hanno entrambe superato il controllo): il doppione viene inserito
/// direttamente in Mongo, aggirando `create_queue`.
#[tokio::test]
async fn generate_config_keeps_only_the_extension_when_a_queue_shares_its_number() {
    let mongo = common::start().await;
    make_active_tenant(&mongo.ctx, "acme", "Acme").await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());
    create_extension(&db, "100", "Uno", "acme").await.unwrap();
    db.collection::<yggdrasil_telephony::queue::Queue>(yggdrasil_telephony::queue::QUEUES_COLLECTION)
        .insert_one(yggdrasil_telephony::queue::Queue {
            number: "100".to_string(),
            display_name: "Doppione".to_string(),
            strategy: QueueStrategy::RingAll,
            members: vec![],
            created_at: mongodb::bson::DateTime::now(),
        })
        .await
        .unwrap();
    let tmp = tempfile::tempdir().unwrap();

    generate_config(&mongo.ctx, tmp.path()).await.unwrap();

    let dialplan = std::fs::read_to_string(tmp.path().join("extensions.conf")).unwrap();
    assert!(dialplan.contains("exten => 100,1,Dial(PJSIP/acme-100)"));
    assert!(
        !dialplan.contains("exten => 100,1,Queue(acme-100)"),
        "il dialplan non deve contenere due exten per lo stesso numero:\n{dialplan}"
    );
    let queues = std::fs::read_to_string(tmp.path().join("queues.conf")).unwrap();
    assert!(queues.contains("[acme-100]"));
}
```

Se `find_extension` o `find_queue` non sono già importati nel rispettivo file di test, aggiungerli alla `use` esistente in testa al file. Se `mongodb` non è risolvibile nei test del crate, usare il percorso completo già disponibile (`mongodb` è una dipendenza normale del crate, quindi è visibile ai test).

- [x] **Step 2: Scrivere i test HTTP nel crate server**

In fondo a `crates/yggdrasil-server/tests/queues.rs`:

```rust
#[tokio::test]
async fn create_with_number_of_existing_extension_returns_409_without_config_regen() {
    let mongo = common::start().await;
    let tmp = tempfile::tempdir().unwrap();
    let state = AppState {
        mongo: std::sync::Arc::new(mongo.ctx),
        key: common::test_cookie_key(),
        shutdown: tokio_util::sync::CancellationToken::new(),
        asterisk_reload: std::sync::Arc::new(tokio::sync::Notify::new()),
        asterisk_config_dir: tmp.path().to_path_buf(),
    };
    setup_tenant_with_user_role(&state, "acme", "user-1", Module::Queues, Level::Scrittura).await;
    let tenant_db = state.mongo.tenant(&TenantSlug::parse("acme").unwrap());
    yggdrasil_telephony::extension::create_extension(&tenant_db, "600", "Interno", "acme")
        .await
        .unwrap();
    let cookie = login_session_cookie(&state, "acme", "user-1").await;
    let router = test_router(state);

    let request = axum::http::Request::builder()
        .method("POST")
        .uri("/acme/queues")
        .header(axum::http::header::COOKIE, cookie)
        .header(
            axum::http::header::CONTENT_TYPE,
            "application/x-www-form-urlencoded",
        )
        .body(axum::body::Body::from(
            "number=600&display_name=Supporto&strategy=ring_all&members=100",
        ))
        .unwrap();
    let response = router.oneshot(request).await.unwrap();

    assert_eq!(response.status(), StatusCode::CONFLICT);
    assert!(
        !tmp.path().join("queues.conf").exists(),
        "un 409 non deve rigenerare la configurazione"
    );
}
```

In fondo a `crates/yggdrasil-server/tests/extensions.rs` (stessi helper `setup_tenant_with_user_role`, `login_session_cookie`, `test_router` già presenti nel file; usare per il modulo lo stesso `Module::…` del test esistente `create_with_duplicate_number_returns_409` a `:171`):

```rust
#[tokio::test]
async fn create_with_number_of_existing_queue_returns_409_without_config_regen() {
    let mongo = common::start().await;
    let tmp = tempfile::tempdir().unwrap();
    let state = AppState {
        mongo: std::sync::Arc::new(mongo.ctx),
        key: common::test_cookie_key(),
        shutdown: tokio_util::sync::CancellationToken::new(),
        asterisk_reload: std::sync::Arc::new(tokio::sync::Notify::new()),
        asterisk_config_dir: tmp.path().to_path_buf(),
    };
    setup_tenant_with_user_role(
        &state,
        "acme",
        "user-1",
        Module::Extensions,
        Level::Scrittura,
    )
    .await;
    let tenant_db = state.mongo.tenant(&TenantSlug::parse("acme").unwrap());
    yggdrasil_telephony::queue::create_queue(
        &tenant_db,
        "600",
        "Supporto",
        yggdrasil_telephony::queue::QueueStrategy::RingAll,
        vec![],
    )
    .await
    .unwrap();
    let cookie = login_session_cookie(&state, "acme", "user-1").await;
    let router = test_router(state);

    let request = axum::http::Request::builder()
        .method("POST")
        .uri("/acme/extensions")
        .header(axum::http::header::COOKIE, cookie)
        .header(
            axum::http::header::CONTENT_TYPE,
            "application/x-www-form-urlencoded",
        )
        .body(axum::body::Body::from("number=600&display_name=Reception"))
        .unwrap();
    let response = router.oneshot(request).await.unwrap();

    assert_eq!(response.status(), StatusCode::CONFLICT);
    assert!(
        !tmp.path().join("pjsip.conf").exists(),
        "un 409 non deve rigenerare la configurazione"
    );
}
```

- [x] **Step 3: Eseguire i test nuovi e verificare che falliscono**

```bash
mkdir -p .superpowers/sdd/2026-10-04-runtime-correctness/logs
cargo test -p yggdrasil-telephony -- --test-threads=1 > .superpowers/sdd/2026-10-04-runtime-correctness/logs/t3-red-telephony.log 2>&1; echo EXIT_CODE=$?
cargo test -p yggdrasil-server --test queues --test extensions -- --test-threads=1 > .superpowers/sdd/2026-10-04-runtime-correctness/logs/t3-red-server.log 2>&1; echo EXIT_CODE=$?
```

Expected: entrambi `EXIT_CODE=101`. Falliscono esattamente i 5 test nuovi; tutti gli altri passano.

- [x] **Step 4: Controllo alla creazione**

In `crates/yggdrasil-telephony/src/extension.rs`, dentro `create_extension`, subito dopo `validate_identifier(number)?;`:

```rust
    // Interni e code condividono il context dialplan `tenant-{slug}`: lo
    // stesso numero in entrambe produrrebbe due `exten` e Asterisk terrebbe
    // solo il primo, in silenzio.
    if crate::queue::find_queue(db, number).await?.is_some() {
        return Err(TelephonyError::AlreadyExists);
    }
```

In `crates/yggdrasil-telephony/src/queue.rs`, dentro `create_queue`, subito dopo il ciclo `for member in &members { validate_identifier(member)?; }`:

```rust
    // Vedi nota analoga in `create_extension`: stesso context dialplan.
    if crate::extension::find_extension(db, number).await?.is_some() {
        return Err(TelephonyError::AlreadyExists);
    }
```

- [x] **Step 5: Guardia in `generate_config`**

In `crates/yggdrasil-telephony/Cargo.toml`, in `[dependencies]`, aggiungere:

```toml
tracing = { workspace = true }
```

In `crates/yggdrasil-telephony/src/config_gen.rs`:

Il ciclo `for extension in list_extensions(&db).await? {` diventa

```rust
        let extensions = list_extensions(&db).await?;
        let extension_numbers: std::collections::HashSet<&str> = extensions
            .iter()
            .map(|extension| extension.number.as_str())
            .collect();

        for extension in &extensions {
```

(il corpo del ciclo resta identico).

Nel ciclo delle code, il blocco

```rust
            dialplan.push_str(&format!(
                "exten => {number},1,Queue({qualified})\n",
                number = queue.number,
            ));
```

diventa

```rust
            if extension_numbers.contains(queue.number.as_str()) {
                // La creazione rifiuta già questo caso; qui si coprono dati
                // preesistenti e due creazioni simultanee. Due `exten` per lo
                // stesso numero nello stesso context: Asterisk terrebbe il
                // primo in silenzio. Si scrive solo l'interno e lo si dice.
                tracing::warn!(
                    "tenant {slug_str}: il numero {} è sia un interno sia una coda; nel dialplan resta solo l'interno",
                    queue.number
                );
            } else {
                dialplan.push_str(&format!(
                    "exten => {number},1,Queue({qualified})\n",
                    number = queue.number,
                ));
            }
```

Aggiornare il doc comment di modulo in testa a `config_gen.rs` con una frase in coda: `Un numero usato sia da un interno sia da una coda produce un solo `exten`, quello dell'interno, e un `warn` nel log.`

- [x] **Step 6: Verificare**

```bash
cargo test -p yggdrasil-telephony -- --test-threads=1 > .superpowers/sdd/2026-10-04-runtime-correctness/logs/t3-green-telephony.log 2>&1; echo EXIT_CODE=$?
cargo test -p yggdrasil-server --test queues --test extensions --test telephony_end_to_end -- --test-threads=1 > .superpowers/sdd/2026-10-04-runtime-correctness/logs/t3-green-server.log 2>&1; echo EXIT_CODE=$?
cargo clippy -p yggdrasil-telephony -p yggdrasil-server --all-targets -- -D warnings > .superpowers/sdd/2026-10-04-runtime-correctness/logs/t3-clippy.log 2>&1; echo EXIT_CODE=$?
cargo fmt --all --check > .superpowers/sdd/2026-10-04-runtime-correctness/logs/t3-fmt.log 2>&1; echo EXIT_CODE=$?
```

Expected: tutti `EXIT_CODE=0`. Se `cargo fmt --all --check` fallisce, eseguire `rustfmt` solo sui file toccati.

- [x] **Step 7: Commit**

```bash
git add crates/yggdrasil-telephony crates/yggdrasil-server/tests/queues.rs crates/yggdrasil-server/tests/extensions.rs Cargo.lock
git commit -m "fix: rifiuta Extension e Queue con lo stesso numero, guardia in generate_config"
```

---

### Task 4: Cookie rimosso sul 401 (voce D)

**Files:**
- Modify: `crates/yggdrasil-server/src/auth.rs`
- Modify: `crates/yggdrasil-server/src/platform_auth.rs` (`authenticate_platform_admin`)
- Test: `crates/yggdrasil-server/tests/auth.rs`, `tests/platform_auth.rs`

**Interfaces:**
- Consumes: `axum_extra::extract::cookie::{Cookie, CookieJar, SignedCookieJar}`. `CookieJar::remove` emette un `Set-Cookie` di rimozione solo se il cookie era presente nella richiesta: per un cookie assente non emette nulla.
- Produces: `AuthRejection::Unauthenticated(CookieJar)` (la variante ora porta il jar non firmato della richiesta). Nessun altro task la usa.

- [x] **Step 1: Test del middleware tenant**

In `crates/yggdrasil-server/tests/auth.rs` aggiungere, dopo `signed_cookie_header`:

```rust
/// `Set-Cookie` che rimuove il cookie `name` dalla risposta, se presente.
fn removal_set_cookie(response: &axum::response::Response, name: &str) -> Option<String> {
    response
        .headers()
        .get_all(axum::http::header::SET_COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .find(|value| value.starts_with(&format!("{name}=;")) && value.contains("Max-Age=0"))
        .map(str::to_string)
}
```

Nei tre test esistenti aggiungere, subito dopo `assert_eq!(response.status(), StatusCode::UNAUTHORIZED);`:

- in `request_without_cookie_is_rejected`:

```rust
    assert!(
        response
            .headers()
            .get(axum::http::header::SET_COOKIE)
            .is_none(),
        "senza cookie nella richiesta la risposta non deve impostarne"
    );
```

- in `request_with_tampered_cookie_is_rejected`:

```rust
    let removal = removal_set_cookie(&response, SESSION_COOKIE_NAME)
        .expect("un cookie manomesso deve essere rimosso dalla risposta 401");
    assert!(removal.contains("Path=/"));
```

- in `request_with_expired_session_is_rejected`:

```rust
    let removal = removal_set_cookie(&response, SESSION_COOKIE_NAME)
        .expect("il cookie di una sessione scaduta deve essere rimosso dalla risposta 401");
    assert!(removal.contains("Path=/"));
```

- [x] **Step 2: Test del middleware platform**

In `crates/yggdrasil-server/tests/platform_auth.rs` aggiungere in testa agli import:

```rust
use axum_extra::extract::cookie::{Cookie, SignedCookieJar};
use yggdrasil_auth::session::{PLATFORM_SESSIONS_COLLECTION, create_session};
use yggdrasil_server::platform_auth::PLATFORM_SESSION_COOKIE_NAME;
```

(se un nome è già importato nel file, non duplicarlo), poi dopo `test_router`:

```rust
// Stesso motivo di `signed_cookie_header` in `tests/auth.rs`: il valore
// firmato da mettere sul filo si ottiene serializzando la jar in una risposta.
fn signed_cookie_header(key: &axum_extra::extract::cookie::Key, name: &str, value: &str) -> String {
    let jar =
        SignedCookieJar::new(key.clone()).add(Cookie::new(name.to_string(), value.to_string()));
    let response = jar.into_response();
    let set_cookie = response
        .headers()
        .get(axum::http::header::SET_COOKIE)
        .unwrap()
        .to_str()
        .unwrap();
    set_cookie.split(';').next().unwrap().to_string()
}

/// `Set-Cookie` che rimuove il cookie `name` dalla risposta, se presente.
fn removal_set_cookie(response: &axum::response::Response, name: &str) -> Option<String> {
    response
        .headers()
        .get_all(axum::http::header::SET_COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .find(|value| value.starts_with(&format!("{name}=;")) && value.contains("Max-Age=0"))
        .map(str::to_string)
}
```

e in fondo al file:

```rust
#[tokio::test]
async fn expired_platform_session_is_rejected_and_cookie_removed() {
    let mongo = common::start().await;
    let state = AppState {
        mongo: std::sync::Arc::new(mongo.ctx),
        key: common::test_cookie_key(),
        shutdown: tokio_util::sync::CancellationToken::new(),
        asterisk_reload: std::sync::Arc::new(tokio::sync::Notify::new()),
        asterisk_config_dir: std::env::temp_dir(),
    };
    let session = create_session(
        &state.mongo.control(),
        PLATFORM_SESSIONS_COLLECTION,
        "admin-1",
        std::time::Duration::from_secs(0),
    )
    .await
    .unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    let cookie_header =
        signed_cookie_header(&state.key, PLATFORM_SESSION_COOKIE_NAME, &session.token);
    let router = test_router(state);

    let request = axum::http::Request::builder()
        .uri("/platform/whoami")
        .header(axum::http::header::COOKIE, cookie_header)
        .body(axum::body::Body::empty())
        .unwrap();
    let response = router.oneshot(request).await.unwrap();

    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    let removal = removal_set_cookie(&response, PLATFORM_SESSION_COOKIE_NAME)
        .expect("il cookie di una sessione scaduta deve essere rimosso dalla risposta 401");
    assert!(removal.contains("Path=/"));
}

#[tokio::test]
async fn tampered_platform_cookie_is_rejected_and_removed() {
    let mongo = common::start().await;
    let state = AppState {
        mongo: std::sync::Arc::new(mongo.ctx),
        key: common::test_cookie_key(),
        shutdown: tokio_util::sync::CancellationToken::new(),
        asterisk_reload: std::sync::Arc::new(tokio::sync::Notify::new()),
        asterisk_config_dir: std::env::temp_dir(),
    };
    let router = test_router(state);

    let request = axum::http::Request::builder()
        .uri("/platform/whoami")
        .header(
            axum::http::header::COOKIE,
            format!("{PLATFORM_SESSION_COOKIE_NAME}=not-a-valid-signed-value"),
        )
        .body(axum::body::Body::empty())
        .unwrap();
    let response = router.oneshot(request).await.unwrap();

    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    let removal = removal_set_cookie(&response, PLATFORM_SESSION_COOKIE_NAME)
        .expect("un cookie manomesso deve essere rimosso dalla risposta 401");
    assert!(removal.contains("Path=/"));
}
```

Nel test esistente `request_without_platform_cookie_is_rejected`, dopo l'asserzione sullo status 401, aggiungere:

```rust
    assert!(
        response
            .headers()
            .get(axum::http::header::SET_COOKIE)
            .is_none(),
        "senza cookie nella richiesta la risposta non deve impostarne"
    );
```

Se in quel test la risposta è consumata prima (per esempio `router.oneshot(request).await.unwrap().status()` inline), legarla prima a `let response = ...;` senza cambiare altro.

- [x] **Step 3: Eseguire e verificare che falliscono**

```bash
mkdir -p .superpowers/sdd/2026-10-04-runtime-correctness/logs
cargo test -p yggdrasil-server --test auth --test platform_auth -- --test-threads=1 > .superpowers/sdd/2026-10-04-runtime-correctness/logs/t4-red.log 2>&1; echo EXIT_CODE=$?
```

Expected: `EXIT_CODE=101`. Falliscono i test con sessione scaduta e cookie manomesso (4 in tutto). I due test "senza cookie" passano già: sono guardie di comportamento corretto.

- [x] **Step 4: Fix del middleware tenant**

In `crates/yggdrasil-server/src/auth.rs`:

L'import `use axum_extra::extract::cookie::SignedCookieJar;` diventa

```rust
use axum_extra::extract::cookie::{Cookie, CookieJar, SignedCookieJar};
```

L'enum e la sua `IntoResponse` diventano:

```rust
#[derive(Debug)]
pub enum AuthRejection {
    /// 401. Porta il jar non firmato della richiesta: se conteneva il cookie
    /// di sessione (scaduta, sconosciuta o con firma non valida), la risposta
    /// lo rimuove. `CookieJar::remove` non emette nulla per un cookie assente.
    Unauthenticated(CookieJar),
    Internal,
}

impl IntoResponse for AuthRejection {
    fn into_response(self) -> Response {
        match self {
            AuthRejection::Unauthenticated(raw_jar) => (
                raw_jar.remove(Cookie::build(SESSION_COOKIE_NAME).path("/")),
                StatusCode::UNAUTHORIZED,
            )
                .into_response(),
            AuthRejection::Internal => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
        }
    }
}
```

La firma di `authenticate_tenant_user` guadagna un parametro dopo `jar`:

```rust
pub async fn authenticate_tenant_user(
    State(state): State<AppState>,
    jar: SignedCookieJar,
    raw_jar: CookieJar,
    mut request: Request,
    next: Next,
) -> Result<Response, AuthRejection> {
```

I due punti che oggi fanno `return Err(AuthRejection::Unauthenticated);` (cookie assente dal jar firmato; sessione `None`) diventano `return Err(AuthRejection::Unauthenticated(raw_jar));`. I rami `AuthRejection::Internal` restano invariati.

Prima di modificare l'enum, cercare con `codebase-memory-mcp` (`search_graph` su `AuthRejection`, poi `trace_path`) gli altri punti che costruiscono o fanno match su `AuthRejection::Unauthenticated`. Se ce ne sono fuori da `auth.rs`, adeguarli nello stesso modo e riportarlo.

- [x] **Step 5: Fix del middleware platform**

In `crates/yggdrasil-server/src/platform_auth.rs`:

L'import `use axum_extra::extract::cookie::{Cookie, SignedCookieJar};` diventa

```rust
use axum_extra::extract::cookie::{Cookie, CookieJar, SignedCookieJar};
```

Aggiungere sopra `authenticate_platform_admin`:

```rust
/// 401 che rimuove il cookie di sessione platform se la richiesta lo portava
/// (sessione scaduta, sconosciuta o cookie con firma non valida).
/// `CookieJar::remove` non emette nulla per un cookie assente.
fn unauthorized_clearing_cookie(raw_jar: CookieJar) -> Response {
    (
        raw_jar.remove(Cookie::build(PLATFORM_SESSION_COOKIE_NAME).path("/")),
        StatusCode::UNAUTHORIZED,
    )
        .into_response()
}
```

`authenticate_platform_admin` diventa:

```rust
pub async fn authenticate_platform_admin(
    State(state): State<AppState>,
    jar: SignedCookieJar,
    raw_jar: CookieJar,
    mut request: Request,
    next: Next,
) -> Result<Response, StatusCode> {
    let Some(cookie) = jar.get(PLATFORM_SESSION_COOKIE_NAME) else {
        return Ok(unauthorized_clearing_cookie(raw_jar));
    };
    let session = validate_session(
        &state.mongo.control(),
        PLATFORM_SESSIONS_COLLECTION,
        cookie.value(),
    )
    .await
    .map_err(|error| {
        tracing::error!("errore interno: {error}");
        StatusCode::INTERNAL_SERVER_ERROR
    })?;
    let Some(session) = session else {
        return Ok(unauthorized_clearing_cookie(raw_jar));
    };
    request
        .extensions_mut()
        .insert(PlatformAdminId(session.subject_id));
    Ok(next.run(request).await)
}
```

- [x] **Step 6: Verificare**

```bash
cargo test -p yggdrasil-server --test auth --test platform_auth --test end_to_end_auth --test login -- --test-threads=1 > .superpowers/sdd/2026-10-04-runtime-correctness/logs/t4-green.log 2>&1; echo EXIT_CODE=$?
cargo clippy -p yggdrasil-server --all-targets -- -D warnings > .superpowers/sdd/2026-10-04-runtime-correctness/logs/t4-clippy.log 2>&1; echo EXIT_CODE=$?
cargo fmt --all --check > .superpowers/sdd/2026-10-04-runtime-correctness/logs/t4-fmt.log 2>&1; echo EXIT_CODE=$?
```

Expected: tre `EXIT_CODE=0`.

- [x] **Step 7: Commit**

```bash
git add crates/yggdrasil-server/src/auth.rs crates/yggdrasil-server/src/platform_auth.rs crates/yggdrasil-server/tests/auth.rs crates/yggdrasil-server/tests/platform_auth.rs
git commit -m "fix: il 401 dei middleware di autenticazione rimuove il cookie di sessione non valido"
```

---

### Task 5: `/healthz` fuori da `resolve_tenant` (voce I)

**Files:**
- Create: `crates/yggdrasil-server/src/health.rs`
- Modify: `crates/yggdrasil-server/src/lib.rs` (modulo e re-export)
- Modify: `crates/yggdrasil-server/src/setup.rs` (`setup_mode_redirect`)
- Modify: `crates/yggdrasil-server/src/main.rs` (`placeholder_app`, router di setup)
- Create: `crates/yggdrasil-server/tests/health.rs`
- Test: `crates/yggdrasil-server/tests/setup_redirect.rs`, `tests/telephony_end_to_end.rs`

**Interfaces:**
- Consumes: niente.
- Produces: `yggdrasil_server::HEALTH_PATH: &str` (`"/healthz"`) e `yggdrasil_server::health_router() -> axum::Router`. Il Task 6 usa `/healthz` in un test sul binario reale.

- [x] **Step 1: Scrivere i test**

Creare `crates/yggdrasil-server/tests/health.rs`:

```rust
use axum::http::StatusCode;
use tower::ServiceExt;
use yggdrasil_server::{HEALTH_PATH, health_router};

/// Liveness: risponde senza stato, quindi senza Mongo e senza alcun tenant.
#[tokio::test]
async fn healthz_answers_200_ok_without_any_state() {
    let request = axum::http::Request::builder()
        .uri(HEALTH_PATH)
        .body(axum::body::Body::empty())
        .unwrap();

    let response = health_router().oneshot(request).await.unwrap();

    assert_eq!(response.status(), StatusCode::OK);
    let body = axum::body::to_bytes(response.into_body(), 64).await.unwrap();
    assert_eq!(&body[..], b"ok");
}
```

In `crates/yggdrasil-server/tests/setup_redirect.rs`, `test_router` diventa:

```rust
fn test_router(state: AppState) -> Router {
    Router::new()
        .route("/setup", get(|| async { "wizard" }))
        .route("/anything-else", get(|| async { "should not be reached" }))
        .with_state(state.clone())
        .merge(yggdrasil_server::health_router())
        .layer(middleware::from_fn_with_state(state, setup_mode_redirect))
}
```

e in fondo al file:

```rust
#[tokio::test]
async fn healthz_is_served_in_setup_mode_without_redirect() {
    let mongo = common::start().await;
    let state = AppState {
        mongo: std::sync::Arc::new(mongo.ctx),
        key: common::test_cookie_key(),
        shutdown: tokio_util::sync::CancellationToken::new(),
        asterisk_reload: std::sync::Arc::new(tokio::sync::Notify::new()),
        asterisk_config_dir: std::env::temp_dir(),
    };
    let router = test_router(state);

    let request = axum::http::Request::builder()
        .uri("/healthz")
        .body(axum::body::Body::empty())
        .unwrap();
    let response = router.oneshot(request).await.unwrap();

    assert_eq!(response.status(), StatusCode::OK);
}

#[tokio::test]
async fn healthz_lookalike_is_still_redirected_in_setup_mode() {
    let mongo = common::start().await;
    let state = AppState {
        mongo: std::sync::Arc::new(mongo.ctx),
        key: common::test_cookie_key(),
        shutdown: tokio_util::sync::CancellationToken::new(),
        asterisk_reload: std::sync::Arc::new(tokio::sync::Notify::new()),
        asterisk_config_dir: std::env::temp_dir(),
    };
    let router = test_router(state);

    let request = axum::http::Request::builder()
        .uri("/healthzx")
        .body(axum::body::Body::empty())
        .unwrap();
    let response = router.oneshot(request).await.unwrap();

    assert_eq!(response.status(), StatusCode::TEMPORARY_REDIRECT);
    assert_eq!(
        response
            .headers()
            .get(axum::http::header::LOCATION)
            .unwrap(),
        "/setup"
    );
}
```

Se la nuova forma di `test_router` non compila per i tipi di `Router` (stato), mantenere il comportamento descritto (rotte esistenti, più `health_router()`, tutte sotto `setup_mode_redirect`) con la minima variazione necessaria e riportarla.

- [x] **Step 2: Eseguire e verificare che falliscono**

```bash
mkdir -p .superpowers/sdd/2026-10-04-runtime-correctness/logs
cargo test -p yggdrasil-server --test health --test setup_redirect -- --test-threads=1 > .superpowers/sdd/2026-10-04-runtime-correctness/logs/t5-red.log 2>&1; echo EXIT_CODE=$?
```

Expected: `EXIT_CODE=101` per errore di compilazione: `health_router` e `HEALTH_PATH` non esistono ancora.

- [x] **Step 3: Creare `health_router`**

Creare `crates/yggdrasil-server/src/health.rs`:

```rust
//! Liveness del servizio. Risponde senza toccare MongoDB né la risoluzione
//! del tenant: un probe (systemd, bilanciatore) deve poter distinguere
//! "processo vivo" da "database o tenant non disponibili".

use axum::Router;
use axum::routing::get;

pub const HEALTH_PATH: &str = "/healthz";

pub fn health_router() -> Router {
    Router::new().route(HEALTH_PATH, get(|| async { "ok" }))
}
```

In `crates/yggdrasil-server/src/lib.rs`: aggiungere `mod health;` nell'elenco dei moduli (ordine alfabetico, dopo `pub mod extensions;`) e `pub use health::{HEALTH_PATH, health_router};` tra i re-export (ordine alfabetico, dopo `pub use config::…`). Aggiornare nel doc comment di modulo la menzione del placeholder `/healthz` se descrive il vecchio cablaggio sotto tenant.

- [x] **Step 4: Esenzione in setup mode**

In `crates/yggdrasil-server/src/setup.rs`, `setup_mode_redirect` diventa:

```rust
pub async fn setup_mode_redirect(request: Request, next: Next) -> Result<Response, StatusCode> {
    let path = request.uri().path();
    // `/healthz` (match esatto) resta raggiungibile: i probe di liveness
    // devono funzionare anche prima del bootstrap.
    if path == SETUP_PATH_PREFIX || path.starts_with("/setup/") || path == crate::HEALTH_PATH {
        return Ok(next.run(request).await);
    }
    Ok(Redirect::temporary(SETUP_PATH_PREFIX).into_response())
}
```

- [x] **Step 5: Cablaggio in `main.rs`**

In `crates/yggdrasil-server/src/main.rs`:

- L'import `use axum::{Router, routing::get};` diventa `use axum::Router;`.
- In `placeholder_app` rimuovere la riga `let health = Router::new().route("/healthz", get(|| async { "ok" }));` e cambiare `yggdrasil_server::mount_with_tenant_prefix(health.merge(tenant_public))` in `yggdrasil_server::mount_with_tenant_prefix(tenant_public)`.
- La catena finale di `placeholder_app` diventa:

```rust
    // `/healthz` è montato alla radice, fuori dal layer `resolve_tenant`:
    // la liveness non deve dipendere da MongoDB né dal tenant di default.
    tenant_and_platform_routes
        .merge(yggdrasil_server::health_router())
        .merge(yggdrasil_server::extensions::router(state.clone()))
        .merge(yggdrasil_server::trunks::router(state.clone()))
        .merge(yggdrasil_server::queues::router(state))
```

- Nel ramo setup mode, la costruzione di `setup_router` diventa:

```rust
        let setup_router = yggdrasil_server::setup::wizard_router(state.clone())
            .merge(yggdrasil_server::health_router())
            .layer(axum::middleware::from_fn(
                yggdrasil_server::setup::setup_mode_redirect,
            ));
```

- [x] **Step 6: Allineare il router copia in `telephony_end_to_end.rs`**

In `crates/yggdrasil-server/tests/telephony_end_to_end.rs`, `full_router` è una copia di `placeholder_app`: applicare le stesse tre modifiche (via la riga `let health = …`, `mount_with_tenant_prefix(tenant_public)`, `.merge(yggdrasil_server::health_router())` nella catena finale). Aggiornare il doc comment in testa alla funzione se nomina `/healthz` sotto tenant.

Il controllo al punto 1 del test diventa:

```rust
    // 1. /healthz raggiungibile alla radice, fuori dalla risoluzione tenant.
    let healthz = axum::http::Request::builder()
        .uri("/healthz")
        .body(axum::body::Body::empty())
        .unwrap();
    assert_eq!(
        router.clone().oneshot(healthz).await.unwrap().status(),
        StatusCode::OK
    );
```

- [x] **Step 7: Verificare**

```bash
cargo test -p yggdrasil-server --test health --test setup_redirect --test telephony_end_to_end --test tenant_resolution --test logging_sighup -- --test-threads=1 > .superpowers/sdd/2026-10-04-runtime-correctness/logs/t5-green.log 2>&1; echo EXIT_CODE=$?
cargo clippy -p yggdrasil-server --all-targets -- -D warnings > .superpowers/sdd/2026-10-04-runtime-correctness/logs/t5-clippy.log 2>&1; echo EXIT_CODE=$?
cargo fmt --all --check > .superpowers/sdd/2026-10-04-runtime-correctness/logs/t5-fmt.log 2>&1; echo EXIT_CODE=$?
```

Expected: tre `EXIT_CODE=0`.

- [x] **Step 8: Commit**

```bash
git add crates/yggdrasil-server/src/health.rs crates/yggdrasil-server/src/lib.rs crates/yggdrasil-server/src/setup.rs crates/yggdrasil-server/src/main.rs crates/yggdrasil-server/tests/health.rs crates/yggdrasil-server/tests/setup_redirect.rs crates/yggdrasil-server/tests/telephony_end_to_end.rs
git commit -m "fix: /healthz alla radice, fuori da resolve_tenant e raggiungibile in setup mode"
```

---

### Task 6: Segnali di shutdown SIGINT e SIGTERM (voci F1 e SIGTERM)

**Files:**
- Create: `crates/yggdrasil-server/src/shutdown.rs`
- Modify: `crates/yggdrasil-server/src/lib.rs` (modulo e re-export)
- Modify: `crates/yggdrasil-server/src/main.rs`
- Create: `crates/yggdrasil-server/tests/shutdown_signals.rs`

**Interfaces:**
- Consumes: `/healthz` servito in setup mode (Task 5). `run_with_asterisk(…, shutdown: impl Future<Output = ()> + Send + 'static, …)`.
- Produces: `yggdrasil_server::shutdown_signal() -> std::io::Result<impl std::future::Future<Output = ()> + Send + 'static>`.

- [x] **Step 1: Scrivere il test sul binario reale**

Creare `crates/yggdrasil-server/tests/shutdown_signals.rs`:

```rust
//! Shutdown ordinato del binario reale su SIGTERM (`systemctl stop`) e
//! SIGINT. Il processo gira in setup mode, l'unica modalità avviabile senza
//! un Asterisk installato: il percorso dei segnali è lo stesso della
//! modalità normale (`yggdrasil_server::shutdown_signal`).

mod common;

use base64::Engine;
use std::io::Write;
use std::time::Duration;

fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

fn random_base64_session_key() -> String {
    let key = axum_extra::extract::cookie::Key::generate();
    base64::engine::general_purpose::STANDARD.encode(key.master())
}

async fn assert_exits_cleanly_on(signal: libc::c_int, signal_name: &str) {
    let mongo = common::start().await;
    let http_port = free_port();
    let log_dir = tempfile::TempDir::new().unwrap();
    let log_path = log_dir.path().join("yggdrasil.log");

    let mut config_file = tempfile::NamedTempFile::new().unwrap();
    write!(
        config_file,
        r#"
[server]
mode = "direct_http"
bind_addr = "127.0.0.1"
http_port = {http_port}
tenant_routing = "segment"

[logging]
path = "{log_path}"
level = "info"
"#,
        log_path = log_path.display()
    )
    .unwrap();
    let config_path = config_file.into_temp_path();

    let mut child = std::process::Command::new(env!("CARGO_BIN_EXE_yggdrasil"))
        .arg("--config")
        .arg(&config_path)
        .env("MONGODB_URI", &mongo.uri)
        .env("YGGDRASIL_SESSION_KEY", random_base64_session_key())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .expect("avvio del processo figlio yggdrasil");
    let pid = child.id() as libc::pid_t;

    // Il processo è pronto quando la liveness risponde.
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(1))
        .build()
        .unwrap();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    let mut health = None;
    while tokio::time::Instant::now() < deadline {
        if let Ok(response) = client
            .get(format!("http://127.0.0.1:{http_port}/healthz"))
            .send()
            .await
        {
            health = Some((response.status(), response.text().await.unwrap_or_default()));
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    if health != Some((reqwest::StatusCode::OK, "ok".to_string())) {
        let _ = child.kill();
        let _ = child.wait();
        panic!("/healthz deve rispondere 200 `ok` in setup mode prima del test (osservato: {health:?})");
    }

    // SAFETY: invia un segnale a un processo figlio che possediamo (il pid è
    // quello appena restituito da spawn) — nessuna precondizione di libc violata.
    unsafe {
        libc::kill(pid, signal);
    }

    let wait_result = tokio::time::timeout(
        Duration::from_secs(5),
        tokio::task::spawn_blocking(move || child.wait()),
    )
    .await;
    let status = match wait_result {
        Ok(joined) => joined.unwrap().unwrap(),
        Err(_) => {
            // SAFETY: stesso pid del figlio; evita di lasciare un processo orfano.
            unsafe {
                libc::kill(pid, libc::SIGKILL);
            }
            panic!("il processo non è terminato entro 5 s da {signal_name}");
        }
    };

    assert!(
        status.success(),
        "{signal_name} deve produrre uno shutdown ordinato con codice 0 (osservato: {status:?})"
    );
}

#[tokio::test]
async fn real_process_shuts_down_cleanly_on_sigterm() {
    assert_exits_cleanly_on(libc::SIGTERM, "SIGTERM").await;
}

#[tokio::test]
async fn real_process_shuts_down_cleanly_on_sigint() {
    assert_exits_cleanly_on(libc::SIGINT, "SIGINT").await;
}
```

- [x] **Step 2: Eseguire e verificare che il test SIGTERM fallisce**

```bash
mkdir -p .superpowers/sdd/2026-10-04-runtime-correctness/logs
cargo test -p yggdrasil-server --test shutdown_signals -- --test-threads=1 > .superpowers/sdd/2026-10-04-runtime-correctness/logs/t6-red.log 2>&1; echo EXIT_CODE=$?
```

Expected: `EXIT_CODE=101`. Fallisce `real_process_shuts_down_cleanly_on_sigterm` con `SIGTERM deve produrre uno shutdown ordinato con codice 0` (il processo muore per l'azione di default del segnale). `real_process_shuts_down_cleanly_on_sigint` passa già: è una guardia del comportamento esistente.

- [x] **Step 3: Creare `shutdown_signal`**

Creare `crates/yggdrasil-server/src/shutdown.rs`:

```rust
//! Segnali di shutdown del processo: SIGINT (Ctrl-C) e SIGTERM (`systemctl
//! stop`). La registrazione avviene una volta, prima di servire richieste, ed
//! è fallibile: il chiamante deve rifiutare l'avvio se fallisce, perché un
//! servizio che non può ricevere SIGTERM non può essere fermato in modo
//! ordinato (Asterisk resterebbe senza il kill del supervisor).

use tokio::signal::unix::{SignalKind, signal};

/// Registra SIGINT e SIGTERM e restituisce un future che si completa alla
/// prima ricezione di uno dei due. Va chiamata dentro un runtime tokio.
pub fn shutdown_signal() -> std::io::Result<impl std::future::Future<Output = ()> + Send + 'static>
{
    let mut interrupt = signal(SignalKind::interrupt())?;
    let mut terminate = signal(SignalKind::terminate())?;
    Ok(async move {
        tokio::select! {
            _ = interrupt.recv() => tracing::info!("ricevuto SIGINT: arresto in corso"),
            _ = terminate.recv() => tracing::info!("ricevuto SIGTERM: arresto in corso"),
        }
    })
}
```

In `crates/yggdrasil-server/src/lib.rs`: aggiungere `mod shutdown;` (ordine alfabetico, dopo `mod serve;`) e `pub use shutdown::shutdown_signal;` (dopo `pub use serve::run;`).

- [x] **Step 4: Usarla in `main.rs`**

In `crates/yggdrasil-server/src/main.rs`:

Subito prima di `if !platform_bootstrapped {` aggiungere:

```rust
    // Registrazione fail-closed: senza SIGINT/SIGTERM il servizio non potrebbe
    // essere fermato in modo ordinato, quindi si rifiuta di partire.
    let shutdown_signal = match yggdrasil_server::shutdown_signal() {
        Ok(signal) => signal,
        Err(error) => {
            tracing::error!(
                "impossibile registrare i segnali di shutdown (SIGINT/SIGTERM): {error}"
            );
            std::process::exit(1);
        }
    };
```

Nel ramo setup mode, il blocco

```rust
        let ctrl_c_token = shutdown_token.clone();
        tokio::spawn(async move {
            if let Err(error) = tokio::signal::ctrl_c().await {
                tracing::warn!("ascolto di ctrl_c fallito: {error}");
            }
            ctrl_c_token.cancel();
        });
```

diventa

```rust
        let signal_token = shutdown_token.clone();
        tokio::spawn(async move {
            shutdown_signal.await;
            signal_token.cancel();
        });
```

In modalità normale, rimuovere il blocco

```rust
    let shutdown = async {
        if let Err(error) = tokio::signal::ctrl_c().await {
            tracing::warn!("ascolto di ctrl_c fallito: {error}");
        }
    };
```

e nella chiamata a `run_with_asterisk` passare `shutdown_signal` al posto di `shutdown`.

- [x] **Step 5: Verificare**

```bash
cargo test -p yggdrasil-server --test shutdown_signals --test logging_sighup --test lifecycle -- --test-threads=1 > .superpowers/sdd/2026-10-04-runtime-correctness/logs/t6-green.log 2>&1; echo EXIT_CODE=$?
cargo clippy -p yggdrasil-server --all-targets -- -D warnings > .superpowers/sdd/2026-10-04-runtime-correctness/logs/t6-clippy.log 2>&1; echo EXIT_CODE=$?
cargo fmt --all --check > .superpowers/sdd/2026-10-04-runtime-correctness/logs/t6-fmt.log 2>&1; echo EXIT_CODE=$?
grep -rn 'ctrl_c' crates/yggdrasil-server/src; echo EXIT_CODE=$?
```

Expected: i primi tre `EXIT_CODE=0`. Il `grep` non stampa righe e dà `EXIT_CODE=1`. Se `cargo fmt --all --check` fallisce, eseguire `rustfmt` solo sui file toccati.

- [x] **Step 6: Commit**

```bash
git add crates/yggdrasil-server/src/shutdown.rs crates/yggdrasil-server/src/lib.rs crates/yggdrasil-server/src/main.rs crates/yggdrasil-server/tests/shutdown_signals.rs
git commit -m "fix: shutdown ordinato su SIGTERM e SIGINT, registrazione fail-closed all'avvio"
```

---

### Task 7: Verifica finale e documentazione di stato

**Files:**
- Modify: `docs/progress/STATE.md`
- Modify: `docs/progress/JOURNAL.md`

**Interfaces:**
- Consumes: i commit dei Task 1–6.
- Produces: niente.

- [x] **Step 1: Suite completa, clippy, fmt, controllo `unwrap`**

```bash
mkdir -p .superpowers/sdd/2026-10-04-runtime-correctness/logs
cargo test --workspace -- --test-threads=1 > .superpowers/sdd/2026-10-04-runtime-correctness/logs/t7-suite.log 2>&1; echo EXIT_CODE=$?
cargo clippy --workspace --all-targets -- -D warnings > .superpowers/sdd/2026-10-04-runtime-correctness/logs/t7-clippy.log 2>&1; echo EXIT_CODE=$?
cargo fmt --all --check > .superpowers/sdd/2026-10-04-runtime-correctness/logs/t7-fmt.log 2>&1; echo EXIT_CODE=$?
git diff develop..HEAD -- 'crates/*/src' > .superpowers/sdd/2026-10-04-runtime-correctness/logs/t7-src.diff; echo EXIT_CODE=$?
grep -n '^+.*\(\.unwrap()\|\.expect(\|panic!(\)' .superpowers/sdd/2026-10-04-runtime-correctness/logs/t7-src.diff; echo EXIT_CODE=$?
```

Expected: i primi quattro `EXIT_CODE=0`. L'ultimo `grep` non stampa righe (`EXIT_CODE=1`): nessun `unwrap`/`expect`/`panic!` nuovo nei `src/`. Calcolare il totale dei test sommando i `N passed` delle righe `test result:` del log; atteso 312 (298 + 14 nuovi: 1 ARI, 1 supervisor, 3 telephony, 2 server per la collisione, 2 platform auth, 1 health, 2 setup redirect, 2 segnali), con `0 failed` ovunque. Se il totale reale è diverso, scrivere nei documenti il numero reale e segnalarlo. Se un test fallisce o clippy/fmt non sono puliti: non toccare i documenti, non committare, riportare BLOCKED.

- [x] **Step 2: Voce di completamento in `STATE.md`**

Aggiornare la riga `Aggiornato:` in `Aggiornato: 2026-10-04 (backlog residuo, tema 2 di 3: correttezza runtime)`.

Inserire, subito prima di `## PROSSIMA AZIONE CONCRETA`:

```
- **Correttezza runtime** (backlog residuo, tema 2 di 3; branch `feat/runtime-correctness`,
  elenco in `git log --oneline develop..HEAD`): sette fix, ciascuno con il test che fallisce
  senza il fix. `AriClient::ping` ha un timeout di 2 s: un Asterisk che accetta la connessione
  e non risponde non blocca più health check, shutdown e reload. Un reload notificato durante
  il backoff del supervisor lo interrompe e fa ripartire il processo una sola volta.
  `create_extension` e `create_queue` rifiutano un numero già usato dall'altra entità
  (`AlreadyExists`, 409); `generate_config` scrive un solo `exten` se trova comunque un
  doppione e lo segnala con un `warn`. Il 401 dei middleware di autenticazione tenant e
  platform rimuove il cookie di sessione scaduto, sconosciuto o manomesso. `/healthz` è alla
  radice, fuori da `resolve_tenant`, e risponde anche in setup mode; `/{tenant}/healthz` non
  esiste più. `shutdown_signal()` registra SIGINT e SIGTERM all'avvio (fail-closed) e
  sostituisce i due blocchi `ctrl_c` di `main.rs`: `systemctl stop` produce ora uno shutdown
  ordinato. Rischio residuo dichiarato: due creazioni simultanee di interno e coda con lo
  stesso numero possono passare entrambe il controllo; interviene la guardia di
  `generate_config`.
  Testato: suite completa 312 test passati, 0 falliti (prima 298); clippy e `cargo fmt`
  puliti; nessun `unwrap`/`expect`/`panic!` nuovo nei `src/` di produzione.
```

Nella sezione `## PROSSIMA AZIONE CONCRETA`:
- la prima frase diventa `Backlog residuo, tema 2 di 3 (correttezza runtime) completato sul branch `feat/runtime-correctness`. Passi successivi:`;
- la voce sul merge diventa `- merge locale di `feat/runtime-correctness` in `develop`, fast-forward, solo dopo conferma utente (non ancora eseguito);`;
- rimuovere le due voci di elenco `tema 2, correttezza runtime: …` ed `emerso dalla review finale del tema 1 … `AriClient::ping` …` (chiuse da questo tema);
- lasciare invariate le voci `tema 3`, `rinviato`, `scartato` e il paragrafo sul packaging.

- [x] **Step 3: Voce in `JOURNAL.md`**

Aggiungere in fondo al file:

```
## 2026-10-04 — Backlog residuo, tema 2: correttezza runtime

Pezzo eseguito sul branch `feat/runtime-correctness`, spec in
`docs/superpowers/specs/2026-10-04-runtime-correctness-design.md`, piano in
`docs/superpowers/plans/2026-10-04-runtime-correctness.md`. Un commit per voce.

Voci chiuse:
- P: `AriClient::ping` con timeout di 2 s (emersa dalla review finale del tema 1).
- F2: il reload durante il backoff del supervisor lo interrompe; nessun riavvio extra.
- E: `create_extension`/`create_queue` rifiutano il numero già usato dall'altra entità;
  guardia in `generate_config` con `warn`.
- D: il 401 dei middleware tenant e platform rimuove il cookie di sessione non valido.
- I: `/healthz` alla radice, fuori da `resolve_tenant`, servito anche in setup mode.
- F1 + SIGTERM: `shutdown_signal()` registra SIGINT e SIGTERM, fail-closed all'avvio.

Decisioni dell'utente:
- F2: il reload interrompe il backoff (non lo attende). L'escalation del backoff resta.
- E: controllo alla creazione più guardia; scartato il registro atomico dei numeri, perché
  richiede una migrazione.
- F1: registrazione dei segnali fail-closed (`exit(1)` se fallisce).
- I: `/healthz` solo alla radice, esente dal redirect in setup mode.

Rischio residuo:
- E: due creazioni simultanee possono passare entrambe il controllo. La guardia rende il
  dialplan deterministico (resta l'interno) e lo segnala nel log.
- F1: il ramo "registrazione fallita" non è coperto da test: non è riproducibile in modo
  deterministico.
- I: il cablaggio di `/healthz` in modalità normale vive in `main.rs` (`placeholder_app`) ed è
  coperto da una copia del router in `tests/telephony_end_to_end.rs`, non dal binario reale.

Verifiche finali: suite completa 312 passati, 0 falliti; `clippy -D warnings` e
`cargo fmt --all --check` puliti.

### Backlog residuo ancora aperto

- Tema 3, file e persistenza: `generate_config` atomico e serializzato, pulizia dei
  `.download-*.tmp`, lease su `provision_tenant`.
- Rinviato: drain delle chiamate attive allo shutdown (ADR-0004).
- Poi, come pezzo separato: packaging/deploy.
```

- [x] **Step 4: Commit**

```bash
git add docs/progress/STATE.md docs/progress/JOURNAL.md
git commit -m "docs: stato tema 2 backlog residuo, correttezza runtime"
```
