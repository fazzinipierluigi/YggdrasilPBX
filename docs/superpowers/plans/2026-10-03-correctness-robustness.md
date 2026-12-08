# Correttezza e robustezza (locali) Implementation Plan

> **Chiuso.** Pezzo completato e unito in `develop` (vedi `docs/progress/JOURNAL.md`); le caselle sono state spuntate a posteriori il 2026-12-08, perché all'epoca il piano non si spuntava.

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Chiudere otto voci di correttezza e robustezza con fix locali, ciascuna con test o verifica dichiarata.

**Architecture:** Modifiche puntuali in crate esistenti, nessuna nuova API pubblica. C2 e C8 introducono helper privati; C7 cambia una query Mongo mantenendo il contratto. Nessun refactor di shutdown, provisioning o generazione config.

**Tech Stack:** Rust, axum 0.8, tokio, reqwest 0.13, mongodb 3.x, argon2, tracing.

**Spec:** `docs/superpowers/specs/2026-10-03-correctness-robustness-design.md` (con correzioni C7 e C8 riportate in fondo al piano).

## Global Constraints

- Zero `unwrap`, `expect`, `panic!` introdotti in `src/` (i test possono usarli).
- DoD: `cargo test --workspace -- --test-threads=1` exit 0 verificato senza pipe (`echo EXIT_CODE=$?` su output in file), `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`.
- Nessun trailer `Co-Authored-By` o riferimenti AI nei commit (regola repo).
- Commenti e messaggi di commit in italiano, identificatori nel codice invariati.
- `$SCRATCH` = `/tmp/claude-1000/-home-gigi-Scrivania-Projects-YggdrasilPBX/9a3a19af-cf7a-4c00-81a4-6bd7c4adfe0e/scratchpad` (scratchpad di sessione, mai `/tmp` diretto).

## Review Focus

1. Shutdown durante il backoff del supervisor: deve uscire senza attendere `backoff`.
2. Host assente o non UTF-8 nel redirect: 400, nessuna `Location` malformata.
3. Path lookalike `/setupx`: non deve superare il setup mode.
4. Password multibyte: la soglia conta caratteri, non byte.
5. Ruoli mancanti o lista vuota in `resolve_effective_roles`: nessun errore, nessuna query su lista vuota, ordine preservato.
6. Download oltre il cap o oltre il timeout: errore esplicito, file parziale non installato.

---

### Task 1: C1 — ctrl_c non silenziato

**Files:**
- Modify: `crates/yggdrasil-server/src/main.rs:191-195` e `:241-243`

**Interfaces:**
- Consumes: `tracing` già importato in `main.rs`.
- Produces: nessuno.

- [x] **Step 1: Sostituire il primo handler (riga 192-195)**

Da:
```rust
        tokio::spawn(async move {
            let _ = tokio::signal::ctrl_c().await;
            ctrl_c_token.cancel();
        });
```
A:
```rust
        tokio::spawn(async move {
            if let Err(error) = tokio::signal::ctrl_c().await {
                tracing::warn!("ascolto di ctrl_c fallito: {error}");
            }
            ctrl_c_token.cancel();
        });
```

- [x] **Step 2: Sostituire il secondo handler (riga 241-243)**

Da:
```rust
    let shutdown = async {
        let _ = tokio::signal::ctrl_c().await;
    };
```
A:
```rust
    let shutdown = async {
        if let Err(error) = tokio::signal::ctrl_c().await {
            tracing::warn!("ascolto di ctrl_c fallito: {error}");
        }
    };
```

- [x] **Step 3: Verifica**

Run: `cargo build -p yggdrasil-server > "$SCRATCH/t1-build.log" 2>&1; echo EXIT_CODE=$?`
Expected: `EXIT_CODE=0`.

- [x] **Step 4: Commit**

```bash
git add crates/yggdrasil-server/src/main.rs
git commit -m "fix: logga errore di ascolto ctrl_c invece di ignorarlo"
```

---

### Task 2: C2 — backoff cancellabile dallo shutdown

**Files:**
- Modify: `crates/yggdrasil-asterisk-supervisor/src/supervisor.rs:128-131`
- Test: `crates/yggdrasil-asterisk-supervisor/tests/lifecycle.rs` (nuovo test in fondo)

**Interfaces:**
- Consumes: `run(config, binary_override, shutdown, reload)` (firma invariata); `shutdown` è già pinnato con `tokio::pin!` a riga 47, quindi `&mut shutdown` è utilizzabile in `select!`.
- Produces: nessuno.

- [x] **Step 1: Scrivere il test che fallisce**

Aggiungere in `tests/lifecycle.rs` il test seguente. Per costruire `SupervisorConfig`, copiare il helper esistente usato dagli altri test del file (cercare la funzione che costruisce la config nei test di `lifecycle.rs`) e sovrascrivere solo `restart_backoff` e `health_check_interval`.

```rust
#[tokio::test]
async fn shutdown_interrupts_restart_backoff() {
    let mut config = test_supervisor_config(); // helper esistente in lifecycle.rs
    config.health_check_interval = std::time::Duration::from_millis(10);
    config.restart_backoff = yggdrasil_asterisk_supervisor::config::BackoffConfig {
        initial_delay: std::time::Duration::from_secs(60),
        max_delay: std::time::Duration::from_secs(60),
        multiplier: 2.0,
    };
    let reload = std::sync::Arc::new(tokio::sync::Notify::new());
    // /bin/false esce subito: il primo crash attiva il backoff da 60 s.
    let shutdown = async { tokio::time::sleep(std::time::Duration::from_millis(500)).await };

    let started = std::time::Instant::now();
    let result = yggdrasil_asterisk_supervisor::supervisor::run(
        config,
        Some(std::path::PathBuf::from("/bin/false")),
        shutdown,
        reload,
    )
    .await;

    assert!(result.is_ok());
    assert!(started.elapsed() < std::time::Duration::from_secs(5));
}
```

Nota: se `BackoffConfig` o il path del modulo `supervisor` differiscono (es. re-export in `lib.rs`), usare il path reale trovato con `grep -n "pub use\|pub mod" crates/yggdrasil-asterisk-supervisor/src/lib.rs`. Non cambiare la firma di `run`.

- [x] **Step 2: Eseguire e verificare il fallimento**

Run: `cargo test -p yggdrasil-asterisk-supervisor --test lifecycle shutdown_interrupts_restart_backoff -- --test-threads=1 > "$SCRATCH/t2-red.log" 2>&1; echo EXIT_CODE=$?`
Expected: `EXIT_CODE` diverso da 0, test fallisce per timeout o asserzione `elapsed < 5s` (il sleep da 60 s blocca).

- [x] **Step 3: Implementare**

In `supervisor.rs`, sostituire le righe 128-131:
```rust
        if should_backoff {
            tokio::time::sleep(backoff).await;
            backoff = next_delay(backoff, &config.restart_backoff);
        }
```
con:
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

- [x] **Step 4: Eseguire e verificare il passaggio**

Run: `cargo test -p yggdrasil-asterisk-supervisor --test lifecycle -- --test-threads=1 > "$SCRATCH/t2-green.log" 2>&1; echo EXIT_CODE=$?`
Expected: `EXIT_CODE=0`, inclusi i test lifecycle esistenti.

- [x] **Step 5: Commit**

```bash
git add crates/yggdrasil-asterisk-supervisor/src/supervisor.rs crates/yggdrasil-asterisk-supervisor/tests/lifecycle.rs
git commit -m "fix: il backoff del supervisor è interrotto dallo shutdown"
```

---

### Task 3: C3 — Host assente nel redirect

**Files:**
- Modify: `crates/yggdrasil-server/src/redirect.rs:12-23`
- Test: `crates/yggdrasil-server/tests/redirect.rs` (nuovo test)

**Interfaces:**
- Consumes: `redirect_router()` (firma invariata).
- Produces: nessuno.

- [x] **Step 1: Test che fallisce (richiesta raw senza Host)**

Aggiungere in `tests/redirect.rs`:

```rust
#[tokio::test]
async fn request_without_host_gets_400_and_no_location() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let base_url = start_redirect_server().await;
    let addr = base_url.trim_start_matches("http://");
    let mut stream = tokio::net::TcpStream::connect(addr).await.unwrap();
    stream
        .write_all(b"GET /acme HTTP/1.0\r\n\r\n")
        .await
        .unwrap();
    let mut raw = String::new();
    stream.read_to_string(&mut raw).await.unwrap();

    assert!(raw.starts_with("HTTP/1.1 400") || raw.starts_with("HTTP/1.0 400"), "{raw}");
    assert!(!raw.to_ascii_lowercase().contains("location:"), "{raw}");
}
```

- [x] **Step 2: Verificare il fallimento**

Run: `cargo test -p yggdrasil-server --test redirect > "$SCRATCH/t3-red.log" 2>&1; echo EXIT_CODE=$?`
Expected: `EXIT_CODE` diverso da 0; la risposta attuale è 301 con `Location: https:///acme`.

- [x] **Step 3: Implementare**

Sostituire `redirect_to_https` in `redirect.rs`:

```rust
async fn redirect_to_https(request: Request) -> Response {
    let Some(host) = request
        .headers()
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
    else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let path_and_query = request
        .uri()
        .path_and_query()
        .map(|pq| pq.as_str())
        .unwrap_or("/");
    let location = format!("https://{host}{path_and_query}");

    (
        StatusCode::MOVED_PERMANENTLY,
        [(header::LOCATION, location)],
    )
        .into_response()
}
```

Nota: `.unwrap_or("/")` su `path_and_query` non è un `unwrap` vietato (è `unwrap_or`), resta invariato.

- [x] **Step 4: Verificare il passaggio**

Run: `cargo test -p yggdrasil-server --test redirect > "$SCRATCH/t3-green.log" 2>&1; echo EXIT_CODE=$?`
Expected: `EXIT_CODE=0`.

- [x] **Step 5: Commit**

```bash
git add crates/yggdrasil-server/src/redirect.rs crates/yggdrasil-server/tests/redirect.rs
git commit -m "fix: redirect HTTPS risponde 400 se manca Host"
```

---

### Task 4: C4 — prefisso `/setup` esatto

**Files:**
- Modify: `crates/yggdrasil-server/src/setup.rs:23-28`
- Test: `crates/yggdrasil-server/tests/setup_redirect.rs` (nuovo test)

**Interfaces:**
- Consumes: `SETUP_PATH_PREFIX` (costante pubblica, invariata); `setup_mode_redirect` (firma invariata).
- Produces: nessuno.

- [x] **Step 1: Test che fallisce**

In `tests/setup_redirect.rs` copiare la struttura del test esistente `non_setup_route_is_redirected_to_setup` (righe 23-47: stesso helper `test_router`, stesso client senza redirect follow). Aggiungere:

```rust
#[tokio::test]
async fn setup_lookalike_prefix_is_redirected_not_passed_through() {
    // Stesso setup del test non_setup_route_is_redirected_to_setup, con path /setupx.
    // Atteso: 307 verso /setup. Prima del fix passa al router e risponde 404.
    // Copiare il corpo di non_setup_route_is_redirected_to_setup e cambiare
    // il path della richiesta in "/setupx".
}
```

Nota per l'implementer: sostituire il commento con il corpo completo copiato dal test esistente, cambiando solo il path richiesto. Non lasciare il corpo vuoto. Aggiungere anche asserzione `location == "/setup"`.

- [x] **Step 2: Verificare il fallimento**

Run: `cargo test -p yggdrasil-server --test setup_redirect > "$SCRATCH/t4-red.log" 2>&1; echo EXIT_CODE=$?`
Expected: `EXIT_CODE` diverso da 0 sul nuovo test (risposta 404 invece di 307).

- [x] **Step 3: Implementare**

In `setup.rs`:
```rust
pub async fn setup_mode_redirect(request: Request, next: Next) -> Result<Response, StatusCode> {
    let path = request.uri().path();
    if path == SETUP_PATH_PREFIX || path.starts_with("/setup/") {
        return Ok(next.run(request).await);
    }
    Ok(Redirect::temporary(SETUP_PATH_PREFIX).into_response())
}
```

- [x] **Step 4: Verificare il passaggio**

Run: `cargo test -p yggdrasil-server --test setup_redirect > "$SCRATCH/t4-green.log" 2>&1; echo EXIT_CODE=$?`
Expected: `EXIT_CODE=0`.

- [x] **Step 5: Commit**

```bash
git add crates/yggdrasil-server/src/setup.rs crates/yggdrasil-server/tests/setup_redirect.rs
git commit -m "fix: il setup mode ammette solo /setup e /setup/* come path esenti"
```

---

### Task 5: C5 — lunghezza password in caratteri

**Files:**
- Modify: `crates/yggdrasil-auth/src/password.rs:14` e test in fondo al modulo

**Interfaces:**
- Consumes: `hash_password` (firma invariata).
- Produces: nessuno.

- [x] **Step 1: Test che fallisce**

Aggiungere nel `mod tests` di `password.rs`:

```rust
    #[test]
    fn hash_password_counts_characters_not_bytes() {
        // 7 caratteri, 14 byte UTF-8: sotto il minimo di 8 caratteri.
        let result = hash_password("àèìòùàè");
        assert!(matches!(result, Err(crate::error::AuthError::WeakPassword)));
    }
```

- [x] **Step 2: Verificare il fallimento**

Run: `cargo test -p yggdrasil-auth password > "$SCRATCH/t5-red.log" 2>&1; echo EXIT_CODE=$?`
Expected: `EXIT_CODE` diverso da 0 (la password passa perché 14 byte ≥ 8).

- [x] **Step 3: Implementare**

Riga 14:
```rust
    if plain.chars().count() < MIN_PASSWORD_LEN {
```

- [x] **Step 4: Verificare il passaggio**

Run: `cargo test -p yggdrasil-auth > "$SCRATCH/t5-green.log" 2>&1; echo EXIT_CODE=$?`
Expected: `EXIT_CODE=0`.

- [x] **Step 5: Commit**

```bash
git add crates/yggdrasil-auth/src/password.rs
git commit -m "fix: lunghezza minima password contata in caratteri, non in byte"
```

---

### Task 6: C6 — log su TenantContext mancante

**Files:**
- Modify: `crates/yggdrasil-server/src/auth.rs:36-38`

**Interfaces:**
- Consumes: `AuthRejection::Internal` (invariato).
- Produces: nessuno.

- [x] **Step 1: Implementare**

Sostituire:
```rust
    let Some(tenant_ctx) = request.extensions().get::<TenantContext>().cloned() else {
        return Err(AuthRejection::Internal);
    };
```
con:
```rust
    let Some(tenant_ctx) = request.extensions().get::<TenantContext>().cloned() else {
        tracing::warn!("TenantContext assente: resolve_tenant non montato su questa rotta");
        return Err(AuthRejection::Internal);
    };
```

Nessun test nuovo: il comportamento HTTP è invariato (500). Verifica in Task 9.

- [x] **Step 2: Verifica compilazione**

Run: `cargo build -p yggdrasil-server > "$SCRATCH/t6-build.log" 2>&1; echo EXIT_CODE=$?`
Expected: `EXIT_CODE=0`.

- [x] **Step 3: Commit**

```bash
git add crates/yggdrasil-server/src/auth.rs
git commit -m "fix: logga TenantContext assente prima del 500"
```

---

### Task 7: C7 — ruoli in una query, ordine preservato

**Files:**
- Modify: `crates/yggdrasil-acl/src/assignment.rs:42-63`
- Test: verificare prima se esistono test di `resolve_effective_roles` (`grep -rn "resolve_effective_roles" crates/yggdrasil-acl/tests/ crates/yggdrasil-acl/src/`). Se esistono, estenderli. Se non esistono, aggiungere test nello stesso harness Mongo usato dagli altri test di `yggdrasil-acl`.

**Interfaces:**
- Consumes: `Role` (campo slug/`_id`: verificare il nome in `crates/yggdrasil-acl/src/role.rs` prima di scrivere il codice), `RoleAssignment.role_slugs: Vec<String>`.
- Produces: `resolve_effective_roles` con stessa firma e stesso contratto.

Contratto attuale, da preservare: ruoli mancanti vengono saltati (`if let Some`), non danno errore. Lista vuota non interroga. Ordine = ordine di `role_slugs`.

- [x] **Step 1: Test di contratto (prima della modifica, deve passare già)**

Test: assegnazione con `role_slugs = ["b", "mancante", "a"]` e ruoli `a`, `b` esistenti restituisce `[b, a]` nell'ordine di `role_slugs`, senza errore. Scriverlo nello harness di test esistente. Eseguire: `cargo test -p yggdrasil-acl > "$SCRATCH/t7-pre.log" 2>&1; echo EXIT_CODE=$?` → `EXIT_CODE=0`. Questo test fissa il contratto prima del cambio.

- [x] **Step 2: Implementare**

Sostituire il corpo di `resolve_effective_roles` dopo il `let Some(assignment) ... else` con:

```rust
    if assignment.role_slugs.is_empty() {
        return Ok(Vec::new());
    }

    let coll = ctx.tenant(tenant).collection::<Role>("roles");
    let fetched: Vec<Role> = coll
        .find(doc! { "_id": { "$in": &assignment.role_slugs } })
        .await
        .map_err(yggdrasil_db::DbError::from)?
        .try_collect()
        .await
        .map_err(yggdrasil_db::DbError::from)?;

    // Ricostruisce l'ordine di `role_slugs`: `$in` non garantisce ordine.
    let roles = assignment
        .role_slugs
        .iter()
        .filter_map(|slug| fetched.iter().find(|role| role.slug() == slug).cloned())
        .collect();
    Ok(roles)
```

Nota: `role.slug()` è un placeholder del nome: sostituire con il campo reale verificato allo Step precedente. Se `Role` non è `Clone`, usare `into_iter` su `fetched` con `Vec` riordinata via `position`. `try_collect` richiede `use futures::TryStreamExt;` in cima al file (verificare che `futures` sia dipendenza di `yggdrasil-acl`; se no, aggiungerla con `workspace = true`).

- [x] **Step 3: Verificare**

Run: `cargo test -p yggdrasil-acl > "$SCRATCH/t7-green.log" 2>&1; echo EXIT_CODE=$?`
Expected: `EXIT_CODE=0`, incluso il test di contratto dello Step 1.

- [x] **Step 4: Commit**

```bash
git add crates/yggdrasil-acl/src/assignment.rs crates/yggdrasil-acl/tests/ crates/yggdrasil-acl/Cargo.toml
git commit -m "perf: risoluzione ruoli in una query \$in, ordine preservato"
```

(Aggiungere a `git add` solo i file effettivamente modificati.)

---

### Task 8: C8 — timeout e cap sul download dell'updater

**Files:**
- Modify: `crates/yggdrasil-updater/src/error.rs` (variante nuova)
- Modify: `crates/yggdrasil-updater/src/install.rs:111-126` (`download_to_file`)
- Test: unit test in `install.rs` (`#[cfg(test)] mod tests`)

**Interfaces:**
- Consumes: `install_from_url(client, url, keys, target)` (firma invariata, chiama `download_to_file` a riga 62).
- Produces: `UpdaterError::DownloadTooLarge { limit: u64 }`; `download_to_file(client, url, dest, timeout: Duration, max_bytes: u64)` privata.

Correzione alla spec: timeout 300 s, non 30 s. In `reqwest`, `RequestBuilder::timeout` copre anche la lettura del body; 30 s ucciderebbe download legittimi di tarball grandi su link lenti.

- [x] **Step 1: Variante di errore**

In `error.rs` aggiungere:
```rust
    #[error("download oltre il limite di {limit} byte")]
    DownloadTooLarge { limit: u64 },
```

- [x] **Step 2: Test che fallisce**

In `install.rs` aggiungere `#[cfg(test)] mod tests` con:

```rust
#[cfg(test)]
mod tests {
    use super::*;
    use axum::{Router, routing::get};
    use tokio::net::TcpListener;

    async fn serve(router: Router) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(listener, router).await.unwrap();
        });
        format!("http://{addr}")
    }

    #[tokio::test]
    async fn download_over_cap_fails_explicitly() {
        let base = serve(Router::new().route("/f", get(|| async { vec![0u8; 100]}))).await;
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("out");
        let result = download_to_file(
            &reqwest::Client::new(),
            &format!("{base}/f"),
            &dest,
            Duration::from_secs(5),
            10,
        )
        .await;
        assert!(matches!(result, Err(UpdaterError::DownloadTooLarge { limit: 10 })));
    }

    #[tokio::test]
    async fn download_slower_than_timeout_fails() {
        let base = serve(Router::new().route(
            "/f",
            get(|| async {
                tokio::time::sleep(Duration::from_secs(2)).await;
                "tardi"
            }),
        ))
        .await;
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("out");
        let result = download_to_file(
            &reqwest::Client::new(),
            &format!("{base}/f"),
            &dest,
            Duration::from_millis(100),
            MAX_DOWNLOAD_BYTES,
        )
        .await;
        assert!(matches!(result, Err(UpdaterError::Http(_))));
    }
}
```

Nota: `tempfile` deve essere in `[dev-dependencies]` di `yggdrasil-updater` (verificare; è già usato dai test di install). Se `Duration` non è nel scope, aggiungere `use std::time::Duration;`.

- [x] **Step 3: Verificare il fallimento**

Run: `cargo test -p yggdrasil-updater --lib > "$SCRATCH/t8-red.log" 2>&1; echo EXIT_CODE=$?`
Expected: non compila (signature e costanti assenti). Accettabile come rosso.

- [x] **Step 4: Implementare**

In `install.rs`:
```rust
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(300);
const MAX_DOWNLOAD_BYTES: u64 = 512 * 1024 * 1024;
```

Sostituire `download_to_file` e aggiornare la chiamata a riga 62:
```rust
    download_to_file(client, download_url, &tmp_download, DOWNLOAD_TIMEOUT, MAX_DOWNLOAD_BYTES).await?;
```

```rust
async fn download_to_file(
    client: &reqwest::Client,
    url: &str,
    dest: &Path,
    timeout: Duration,
    max_bytes: u64,
) -> Result<(), UpdaterError> {
    let response = client
        .get(url)
        .timeout(timeout)
        .send()
        .await?
        .error_for_status()?;
    let mut stream = response.bytes_stream();
    let mut file = tokio::fs::File::create(dest).await?;
    use tokio::io::AsyncWriteExt;
    let mut written: u64 = 0;
    while let Some(chunk) = stream.next().await {
        let chunk = chunk?;
        written += chunk.len() as u64;
        if written > max_bytes {
            return Err(UpdaterError::DownloadTooLarge { limit: max_bytes });
        }
        file.write_all(&chunk).await?;
    }
    file.flush().await?;
    Ok(())
}
```

Aggiungere `use std::time::Duration;` se assente.

- [x] **Step 5: Verificare il passaggio, poi i test di integrazione install**

Run: `cargo test -p yggdrasil-updater > "$SCRATCH/t8-green.log" 2>&1; echo EXIT_CODE=$?`
Expected: `EXIT_CODE=0`, inclusi `tests/install.rs` esistenti.

- [x] **Step 6: Commit**

```bash
git add crates/yggdrasil-updater/src/error.rs crates/yggdrasil-updater/src/install.rs
git commit -m "fix: download dell'updater con timeout e cap di dimensione"
```

---

### Task 9: Verifica finale e documentazione di stato

**Files:**
- Modify: `docs/progress/STATE.md`, `docs/progress/JOURNAL.md` (sezione Completato, PROSSIMA AZIONE, voce datata, backlog residuo con le voci separate: drain shutdown, lock provision_tenant, generate_config atomico, healthz da verificare, collisione cross-entità)
- Modify: `docs/superpowers/specs/2026-10-03-correctness-robustness-design.md` (correzioni C7 e C8, già decise)

- [x] **Step 1: Verifica completa, output su file, nessuna pipe**

```bash
cargo fmt --check > "$SCRATCH/final-fmt.log" 2>&1; echo EXIT_CODE=$?
cargo clippy --workspace --all-targets -- -D warnings > "$SCRATCH/final-clippy.log" 2>&1; echo EXIT_CODE=$?
cargo test --workspace -- --test-threads=1 > "$SCRATCH/final-test.log" 2>&1; echo EXIT_CODE=$?
```
Expected: tre `EXIT_CODE=0`. Se un test fallisce, riportare l'output e fermarsi.

- [x] **Step 2: Controllo zero unwrap/expect/panic introdotti in src/**

```bash
git diff develop -- '*/src/*' | grep -E '^\+.*(\.unwrap\(\)|\.expect\(|panic!)' > "$SCRATCH/final-unwrap.log"; echo EXIT_CODE=$?
```
Expected: file vuoto (grep exit 1 significa nessuna riga, accettabile; verificare che il file sia vuoto).

- [x] **Step 3: Aggiornare STATE.md e JOURNAL.md**

Registrare: pezzo 4 completato, otto voci chiuse con commit, voci separate come backlog residuo, correzioni C7 e C8 rispetto alla spec.

- [x] **Step 4: Commit docs**

```bash
git add docs/progress/STATE.md docs/progress/JOURNAL.md docs/superpowers/specs/2026-10-03-correctness-robustness-design.md docs/superpowers/plans/2026-10-03-correctness-robustness.md
git commit -m "docs: stato pezzo 4 correttezza e robustezza, piano e correzioni spec"
```

---

## Correzioni rispetto alla spec

- **C7**: il codice attuale salta i ruoli mancanti (`if let Some`), non dà errore. Il contratto resta quello: nessun errore per ruolo mancante.
- **C8**: timeout 300 s sul download intero, non 30 s. `RequestBuilder::timeout` in reqwest copre anche la lettura del body; 30 s ucciderebbe download legittimi di tarball grandi. Cap 512 MiB invariato.
