# Asterisk Lifecycle Wiring Implementation Plan

> **Chiuso.** Pezzo completato e unito in `develop` (vedi `docs/progress/JOURNAL.md`); le caselle sono state spuntate a posteriori il 2026-12-08, perché all'epoca il piano non si spuntava.

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Start and supervise both the HTTP/TLS server and the Asterisk supervisor from the same `yggdrasil` process, sharing one shutdown signal, so that either subsystem failing brings down the whole process.

**Architecture:** A new `load_config` in `yggdrasil-asterisk-supervisor` reads `SupervisorConfig` from a single MongoDB document (`yggdrasil_control.platform_config`, `_id: "asterisk"`). A new `run_with_asterisk` orchestration function in `yggdrasil-server` creates one `CancellationToken`, derives a shutdown future for each subsystem's `run()` from it, and joins both futures with `tokio::try_join!` so a failure in either drops the other in place. `main.rs` becomes a thin caller of this function.

**Tech Stack:** `mongodb` 3.9.1, `tokio_util::sync::CancellationToken` (already used by `yggdrasil-server`), `zipsign_api::VerifyingKey::from_bytes` (real signature verified against `ed25519-dalek` source), `testcontainers-modules` (feature `mongo`) for the new Mongo-backed tests.

**Spec:** `docs/superpowers/specs/2026-09-26-asterisk-lifecycle-wiring-design.md`

## Global Constraints

- Rust edition 2024, Linux-only — no macOS/Windows conditional code.
- Zero `unwrap()`/`panic!()`/`.expect()` in library code (`crates/yggdrasil-asterisk-supervisor/src/`, `crates/yggdrasil-server/src/`, `main.rs` included — test code under `tests/` may use them freely).
- No commit in this plan may contain a `Co-Authored-By` line or any reference to Claude/Anthropic, in any form — permanent project rule.
- This plan does not build the setup wizard that creates the real `platform_config` document — for this plan's tests, the document is inserted directly by the test itself, never through a wizard. If the document is missing at real startup, the process must exit with a clear error, not guess a default.
- No hot-reload of the Asterisk configuration after startup — it is read once, at process start.
- Asterisk shutdown uses immediate termination via SIGKILL (no active call drain) (no AMI graceful drain) — unchanged by this plan.
- `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`, and `cargo test --workspace -- --test-threads=1` (real MongoDB via `testcontainers-modules`, Docker required) must all be green before any task is marked complete.

## Review Focus

- **The `platform_config` document exists but a public key is not valid base64** — a person miskeys a key while inserting the document by hand. Must fail with a clear `PlatformConfigInvalid`, not a panic on `.unwrap()` of a `Result<Vec<u8>, DecodeError>`. Pinned in Task 2.
- **The document exists, the base64 decodes fine, but the decoded bytes are not exactly 32 bytes** (wrong key type pasted, or truncated copy-paste) — must fail the same clear way, not panic on a `TryInto` unwrap. Pinned in Task 2.
- **The `platform_config` document is missing entirely** (first boot before the future wizard runs) — must fail with a message that says what to do (insert the document), not a generic MongoDB "not found" surfacing as a 500-style opaque error. Pinned in Task 2.
- **The Asterisk subsystem fails to even start** (not a crash-after-successful-start, which the existing supervisor already retries forever with backoff — a hard failure at `spawn_asterisk`, e.g. the binary path does not exist) — must bring down the HTTP listener too, not leave the process half-alive serving HTTP with no telephony backend. Pinned in Task 3, using a `binary_override` pointing at a nonexistent path (not the crash-marker fixture, which is designed to succeed on restart and would not exercise this path at all).
- **A clean shutdown (`ctrl_c`) while both subsystems are healthy** must stop both and exit with success, not be misreported as a failure by the same code path that handles a genuine subsystem crash. Pinned in Task 3.

---

### Task 1: Mongo dependencies and test harness for `yggdrasil-asterisk-supervisor`

**Files:**
- Modify: `crates/yggdrasil-asterisk-supervisor/Cargo.toml`
- Create: `crates/yggdrasil-asterisk-supervisor/tests/common/mod.rs`

**Interfaces:**
- Produces: `common::{TestMongo, start}` for Task 2's tests — same shape already used by `yggdrasil-db`/`yggdrasil-acl`/`yggdrasil-server`, not a new design.

This crate has no MongoDB dependency today. Add one, and copy the exact existing test harness pattern — do not invent a new one.

- [x] **Step 1: Add dependencies**

In `crates/yggdrasil-asterisk-supervisor/Cargo.toml`, add to `[dependencies]` (after the existing `reqwest` line):

```toml
mongodb = { workspace = true }
serde = { workspace = true }
```

Add to `[dev-dependencies]` (after the existing `zipsign-api` line):

```toml
testcontainers-modules = { version = "0.15.0", features = ["mongo"] }
```

(bare local version, matching the identical choice already made by `yggdrasil-db`/`yggdrasil-acl`/`yggdrasil-server` for this same dependency — not centralized in `[workspace.dependencies]`, for consistency with that existing convention.)

- [x] **Step 2: Create the shared test harness**

Create `crates/yggdrasil-asterisk-supervisor/tests/common/mod.rs` (identical, line for line, to the harness already in `crates/yggdrasil-db/tests/common/mod.rs` — same pattern, no reinvention):

```rust
use testcontainers_modules::{
    mongo::Mongo,
    testcontainers::{ContainerAsync, runners::AsyncRunner},
};
use yggdrasil_db::MongoContext;

pub struct TestMongo {
    _container: ContainerAsync<Mongo>,
    pub ctx: MongoContext,
}

pub async fn start() -> TestMongo {
    let container = Mongo::default()
        .start()
        .await
        .expect("avvio container MongoDB per i test");
    let host = container
        .get_host()
        .await
        .expect("host del container MongoDB");
    let port = container
        .get_host_port_ipv4(27017)
        .await
        .expect("porta del container MongoDB");
    let uri = format!("mongodb://{host}:{port}/");
    let ctx = MongoContext::connect(&uri)
        .await
        .expect("connessione al MongoDB di test");

    TestMongo {
        _container: container,
        ctx,
    }
}
```

This harness returns a `yggdrasil_db::MongoContext`, so `yggdrasil-db` must also be added — add it to `[dev-dependencies]` (not `[dependencies]`: production code in this crate never depends on `yggdrasil-db`, only this test harness does):

```toml
yggdrasil-db = { workspace = true }
```

- [x] **Step 3: Verify the workspace still builds**

Run: `cargo build --workspace`
Expected: success (nothing references the new harness yet, so no test target compiles it until Task 2 adds `mod common;`).

Run: `cargo fmt -p yggdrasil-asterisk-supervisor -- --check && cargo clippy -p yggdrasil-asterisk-supervisor --all-targets -- -D warnings`
Expected: clean.

- [x] **Step 4: Commit**

```bash
git add crates/yggdrasil-asterisk-supervisor/Cargo.toml crates/yggdrasil-asterisk-supervisor/tests/common/mod.rs Cargo.lock
git commit -m "chore(yggdrasil-asterisk-supervisor): aggiungi mongodb e harness di test Mongo per la config piattaforma"
```

---

### Task 2: `load_config` — legge `SupervisorConfig` da MongoDB

**Files:**
- Create: `crates/yggdrasil-asterisk-supervisor/src/platform_config.rs`
- Modify: `crates/yggdrasil-asterisk-supervisor/src/error.rs`
- Modify: `crates/yggdrasil-asterisk-supervisor/src/lib.rs`
- Test: `crates/yggdrasil-asterisk-supervisor/tests/platform_config.rs`

**Interfaces:**
- Consumes: `SupervisorConfig`, `BackoffConfig` (already in this crate, `config.rs`).
- Produces: `pub async fn load_config(db: &mongodb::Database) -> Result<SupervisorConfig, SupervisorError>`. Consumed by Task 3.

`zipsign_api::VerifyingKey::from_bytes(bytes: &[u8; 32]) -> Result<VerifyingKey, SignatureError>` is the real, verified signature (checked against `ed25519-dalek` 2.2.0 source in this plan's research) — `VerifyingKey` in this crate is `zipsign_api::VerifyingKey`, already imported by `config.rs`.

- [x] **Step 1: Add the new error variants**

In `crates/yggdrasil-asterisk-supervisor/src/error.rs`, add three variants to the existing `SupervisorError` enum (do not remove or rename the existing four):

```rust
    #[error(
        "nessuna configurazione Asterisk trovata in Mongo (collezione platform_config, _id=\"asterisk\") — inseriscila prima di avviare il servizio"
    )]
    PlatformConfigMissing,

    #[error("configurazione Asterisk in Mongo non valida: {0}")]
    PlatformConfigInvalid(String),

    #[error("errore database: {0}")]
    Db(#[from] mongodb::error::Error),
```

The full enum after this change has 7 variants: `Updater`, `Ari`, `Io`, `ProcessExitedUnexpectedly` (unchanged), plus the three above.

- [x] **Step 2: Write the failing tests**

Create `crates/yggdrasil-asterisk-supervisor/tests/platform_config.rs`:

```rust
mod common;

use mongodb::bson::doc;
use yggdrasil_asterisk_supervisor::{SupervisorError, load_config};

fn valid_document() -> mongodb::bson::Document {
    // Chiave ed25519 di test valida (32 byte a zero, encoded in base64) — non
    // deve essere una chiave "vera" per questo test: solo un valore che superi
    // la decodifica base64 e la validazione di lunghezza/formato.
    let key_bytes = [0u8; 32];
    let key_b64 = base64::Engine::encode(&base64::engine::general_purpose::STANDARD, key_bytes);

    doc! {
        "_id": "asterisk",
        "data_dir": "/var/lib/yggdrasil",
        "config_dir": "/etc/yggdrasil/asterisk",
        "download_url": "https://example.invalid/asterisk.tar.gz",
        "public_keys": [key_b64],
        "version": "22.0.1",
        "ari_port": 8088i32,
        "ari_username": "yggdrasil",
        "ari_password": "changeme",
        "health_check_interval_secs": 5i64,
        "max_consecutive_health_check_failures": 3i32,
        "restart_backoff": {
            "initial_delay_secs": 1i64,
            "max_delay_secs": 30i64,
            "multiplier": 2.0,
        },
    }
}

#[tokio::test]
async fn loads_a_valid_document() {
    let mongo = common::start().await;
    let db = mongo.ctx.control();
    db.collection::<mongodb::bson::Document>("platform_config")
        .insert_one(valid_document())
        .await
        .unwrap();

    let config = load_config(&db).await.unwrap();

    assert_eq!(config.download_url, "https://example.invalid/asterisk.tar.gz");
    assert_eq!(config.version, "22.0.1");
    assert_eq!(config.ari_port, 8088);
    assert_eq!(config.public_keys.len(), 1);
    assert_eq!(config.public_keys[0].as_bytes(), &[0u8; 32]);
}

#[tokio::test]
async fn missing_document_gives_a_clear_error() {
    let mongo = common::start().await;
    let db = mongo.ctx.control();

    let err = load_config(&db).await.unwrap_err();

    assert!(matches!(err, SupervisorError::PlatformConfigMissing));
}

#[tokio::test]
async fn invalid_base64_public_key_gives_a_clear_error() {
    let mongo = common::start().await;
    let db = mongo.ctx.control();
    let mut document = valid_document();
    document.insert("public_keys", vec!["not valid base64!!"]);
    db.collection::<mongodb::bson::Document>("platform_config")
        .insert_one(document)
        .await
        .unwrap();

    let err = load_config(&db).await.unwrap_err();

    assert!(matches!(err, SupervisorError::PlatformConfigInvalid(_)));
}

#[tokio::test]
async fn wrong_length_public_key_gives_a_clear_error() {
    let mongo = common::start().await;
    let db = mongo.ctx.control();
    let mut document = valid_document();
    let short_key_b64 =
        base64::Engine::encode(&base64::engine::general_purpose::STANDARD, [0u8; 16]);
    document.insert("public_keys", vec![short_key_b64]);
    db.collection::<mongodb::bson::Document>("platform_config")
        .insert_one(document)
        .await
        .unwrap();

    let err = load_config(&db).await.unwrap_err();

    assert!(matches!(err, SupervisorError::PlatformConfigInvalid(_)));
}
```

Add `base64` as a dev-dependency test-side import: it is already a normal dependency of this crate (`base64 = "0.22"`), so the test file can use it directly with no `Cargo.toml` change.

- [x] **Step 3: Run the tests, verify they fail**

Run: `cargo test -p yggdrasil-asterisk-supervisor --test platform_config`
Expected: FAIL (compile error) — `load_config` does not exist yet.

- [x] **Step 4: Implement `load_config`**

Create `crates/yggdrasil-asterisk-supervisor/src/platform_config.rs`:

```rust
use crate::config::{BackoffConfig, SupervisorConfig};
use crate::error::SupervisorError;
use mongodb::bson::doc;
use serde::Deserialize;
use std::path::PathBuf;
use std::time::Duration;
use zipsign_api::VerifyingKey;

#[derive(Debug, Deserialize)]
struct RawBackoffConfig {
    initial_delay_secs: u64,
    max_delay_secs: u64,
    multiplier: f64,
}

#[derive(Debug, Deserialize)]
struct RawSupervisorConfig {
    data_dir: String,
    config_dir: String,
    download_url: String,
    public_keys: Vec<String>,
    version: String,
    ari_port: u16,
    ari_username: String,
    ari_password: String,
    health_check_interval_secs: u64,
    max_consecutive_health_check_failures: u32,
    restart_backoff: RawBackoffConfig,
}

fn decode_public_key(encoded: &str) -> Result<VerifyingKey, SupervisorError> {
    use base64::Engine;

    let bytes = base64::engine::general_purpose::STANDARD
        .decode(encoded)
        .map_err(|error| {
            SupervisorError::PlatformConfigInvalid(format!(
                "chiave pubblica non valida (base64): {error}"
            ))
        })?;

    let bytes: [u8; 32] = bytes.try_into().map_err(|bytes: Vec<u8>| {
        SupervisorError::PlatformConfigInvalid(format!(
            "chiave pubblica non valida: attesi 32 byte, trovati {}",
            bytes.len()
        ))
    })?;

    VerifyingKey::from_bytes(&bytes).map_err(|error| {
        SupervisorError::PlatformConfigInvalid(format!("chiave pubblica non valida: {error}"))
    })
}

pub async fn load_config(db: &mongodb::Database) -> Result<SupervisorConfig, SupervisorError> {
    let coll = db.collection::<RawSupervisorConfig>("platform_config");
    let raw = coll
        .find_one(doc! { "_id": "asterisk" })
        .await?
        .ok_or(SupervisorError::PlatformConfigMissing)?;

    let mut public_keys = Vec::with_capacity(raw.public_keys.len());
    for encoded in &raw.public_keys {
        public_keys.push(decode_public_key(encoded)?);
    }

    Ok(SupervisorConfig {
        data_dir: PathBuf::from(raw.data_dir),
        config_dir: PathBuf::from(raw.config_dir),
        download_url: raw.download_url,
        public_keys,
        version: raw.version,
        ari_port: raw.ari_port,
        ari_username: raw.ari_username,
        ari_password: raw.ari_password,
        health_check_interval: Duration::from_secs(raw.health_check_interval_secs),
        max_consecutive_health_check_failures: raw.max_consecutive_health_check_failures,
        restart_backoff: BackoffConfig {
            initial_delay: Duration::from_secs(raw.restart_backoff.initial_delay_secs),
            max_delay: Duration::from_secs(raw.restart_backoff.max_delay_secs),
            multiplier: raw.restart_backoff.multiplier,
        },
    })
}
```

- [x] **Step 5: Wire the module**

In `crates/yggdrasil-asterisk-supervisor/src/lib.rs`, add `mod platform_config;` (alphabetically, after `mod install;` and before `mod supervisor;`), and add to the `pub use` list:

```rust
pub use platform_config::load_config;
```

- [x] **Step 6: Run the tests, verify they pass**

Run: `cargo test -p yggdrasil-asterisk-supervisor --test platform_config`
Expected: PASS (4 tests).

- [x] **Step 7: Verify fmt/clippy**

Run: `cargo fmt -p yggdrasil-asterisk-supervisor -- --check && cargo clippy -p yggdrasil-asterisk-supervisor --all-targets -- -D warnings`
Expected: clean.

- [x] **Step 8: Commit**

```bash
git add crates/yggdrasil-asterisk-supervisor/src/platform_config.rs crates/yggdrasil-asterisk-supervisor/src/error.rs crates/yggdrasil-asterisk-supervisor/src/lib.rs crates/yggdrasil-asterisk-supervisor/tests/platform_config.rs
git commit -m "feat(yggdrasil-asterisk-supervisor): aggiungi load_config (SupervisorConfig da Mongo)"
```

---

### Task 3: `run_with_asterisk` — orchestrazione condivisa in `yggdrasil-server`

**Files:**
- Create: `crates/yggdrasil-server/src/lifecycle.rs`
- Modify: `crates/yggdrasil-server/src/lib.rs`
- Test: `crates/yggdrasil-server/tests/lifecycle.rs`

**Interfaces:**
- Consumes: `run` (HTTP/TLS layer, `crates/yggdrasil-server/src/serve.rs`), `yggdrasil_asterisk_supervisor::{run, SupervisorConfig, SupervisorError}` (already a workspace dependency of this crate, declared but never used until now).
- Produces: `pub async fn run_with_asterisk(http_config: Config, app: axum::Router, asterisk_config: yggdrasil_asterisk_supervisor::SupervisorConfig, asterisk_binary_override: Option<std::path::PathBuf>, shutdown: impl std::future::Future<Output = ()> + Send + 'static) -> Result<(), String>`. Consumed by Task 4 (`main.rs`).

`yggdrasil_asterisk_supervisor::run` does **not** return `Err` on an ordinary process crash — a crash is retried forever with exponential backoff (this is existing, correct, already-tested behavior; see `crates/yggdrasil-asterisk-supervisor/src/supervisor.rs`). It only returns `Err` on a **failure to spawn the process at all** (e.g. the binary path does not exist), or on a config-generation/install failure. The test below exercises exactly that path — pointing `asterisk_binary_override` at a nonexistent file — not the `fake_asterisk` crash-marker fixture, which is designed to succeed on restart and would not demonstrate a failure here at all.

- [x] **Step 1: Write the failing test**

Create `crates/yggdrasil-server/tests/lifecycle.rs`:

```rust
use axum::{Router, routing::get};
use std::net::{IpAddr, Ipv4Addr};
use std::path::PathBuf;
use std::time::Duration;
use yggdrasil_asterisk_supervisor::{BackoffConfig, SupervisorConfig};
use yggdrasil_server::{Config, Mode, run_with_asterisk};

fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

fn test_http_config(port: u16) -> Config {
    Config {
        mode: Mode::DirectHttp,
        bind_addr: IpAddr::V4(Ipv4Addr::LOCALHOST),
        http_port: port,
        domain: None,
    }
}

fn test_asterisk_config(tmp: &std::path::Path) -> SupervisorConfig {
    SupervisorConfig {
        data_dir: tmp.join("data"),
        config_dir: tmp.join("etc"),
        download_url: "http://example.invalid/unused".to_string(),
        public_keys: vec![],
        version: "22.0.1".to_string(),
        ari_port: free_port(),
        ari_username: "yggdrasil".to_string(),
        ari_password: "changeme".to_string(),
        health_check_interval: Duration::from_millis(200),
        max_consecutive_health_check_failures: 2,
        restart_backoff: BackoffConfig {
            initial_delay: Duration::from_millis(100),
            max_delay: Duration::from_secs(2),
            multiplier: 2.0,
        },
    }
}

#[tokio::test]
async fn asterisk_startup_failure_also_stops_the_http_server() {
    let http_port = free_port();
    let tmp = tempfile::tempdir().unwrap();
    let asterisk_config = test_asterisk_config(tmp.path());
    let nonexistent_binary = PathBuf::from("/nonexistent/asterisk-binary");
    let app = Router::new().route("/ping", get(|| async { "pong" }));
    let (_shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel::<()>();

    let result = tokio::time::timeout(
        Duration::from_secs(5),
        run_with_asterisk(
            test_http_config(http_port),
            app,
            asterisk_config,
            Some(nonexistent_binary),
            async move {
                let _ = shutdown_rx.await;
            },
        ),
    )
    .await
    .expect("run_with_asterisk non è tornato entro il timeout");

    assert!(result.is_err());

    // Il listener HTTP deve essere stato chiuso insieme al fallimento Asterisk:
    // un tentativo di connessione alla stessa porta ora fallisce.
    let connect_result =
        tokio::time::timeout(Duration::from_millis(500), tokio::net::TcpStream::connect(("127.0.0.1", http_port)))
            .await;
    assert!(
        connect_result.is_err() || connect_result.unwrap().is_err(),
        "la porta HTTP risulta ancora in ascolto dopo il fallimento di Asterisk"
    );
}

#[tokio::test]
async fn clean_shutdown_stops_both_subsystems_successfully() {
    let http_port = free_port();
    let tmp = tempfile::tempdir().unwrap();
    let asterisk_config = test_asterisk_config(tmp.path());
    // Un binario che esiste sempre e resta vivo indefinitamente: usiamo lo
    // stesso binario fittizio già usato dai test di yggdrasil-asterisk-supervisor.
    let fake_asterisk = PathBuf::from(env!("CARGO_BIN_EXE_fake_asterisk_lifecycle_test"));
    let app = Router::new().route("/ping", get(|| async { "pong" }));
    let (shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel::<()>();

    std::env::set_var("FAKE_ASTERISK_PORT", asterisk_config.ari_port.to_string());
    std::env::set_var("FAKE_ASTERISK_ARI_USER", &asterisk_config.ari_username);
    std::env::set_var("FAKE_ASTERISK_ARI_PASS", &asterisk_config.ari_password);
    std::env::remove_var("FAKE_ASTERISK_EXIT_AFTER_MS");

    let handle = tokio::spawn(run_with_asterisk(
        test_http_config(http_port),
        app,
        asterisk_config,
        Some(fake_asterisk),
        async move {
            let _ = shutdown_rx.await;
        },
    ));

    tokio::time::sleep(Duration::from_millis(300)).await;
    let _ = shutdown_tx.send(());

    let result = tokio::time::timeout(Duration::from_secs(5), handle)
        .await
        .expect("run_with_asterisk non è tornato entro il timeout")
        .unwrap();

    assert!(result.is_ok());
}
```

Nota sul secondo test: serve un binario `fake_asterisk` raggiungibile da questo crate. `yggdrasil-server` non ha un proprio fixture di questo tipo — aggiungilo come `[[bin]]` di test in questo stesso crate (non riusare quello di `yggdrasil-asterisk-supervisor`, che appartiene a un altro crate e non è raggiungibile da qui tramite `CARGO_BIN_EXE_`). Crea `crates/yggdrasil-server/src/bin/fake_asterisk_lifecycle_test.rs`, copiando **esattamente** la stessa logica già presente in `crates/yggdrasil-asterisk-supervisor/src/bin/fake_asterisk.rs` (stesso comportamento: legge `FAKE_ASTERISK_PORT`/`FAKE_ASTERISK_ARI_USER`/`FAKE_ASTERISK_ARI_PASS`, risponde su `/ari/asterisk/info`, ignora `FAKE_ASTERISK_EXIT_AFTER_MS` dato che questo test non lo imposta mai) — stesso fixture, duplicato perché ogni crate `[[bin]]` di test deve vivere nel crate che lo consuma via `env!("CARGO_BIN_EXE_...")`. Questo richiede aggiungere `axum`, `base64`, `serde_json` come dipendenze **normali** di `yggdrasil-server` se non già presenti (verifica il `Cargo.toml` attuale: `axum` c'è già; `base64`/`serde_json` no, aggiungili con `cargo add base64 --package yggdrasil-server` e `cargo add serde_json --package yggdrasil-server`, senza `--dev`, perché un `[[bin]]` non può usare dev-dependency).

- [x] **Step 2: Crea il binario fittizio**

Crea `crates/yggdrasil-server/src/bin/fake_asterisk_lifecycle_test.rs`:

```rust
//! Binario di test: simula un processo Asterisk minimale per i test di
//! `tests/lifecycle.rs` in questo crate. Non fa parte dell'API pubblica del
//! crate. Duplica intenzionalmente lo stesso fixture già esistente in
//! `yggdrasil-asterisk-supervisor` — un `[[bin]]` di test deve vivere nel
//! crate che lo consuma tramite `env!("CARGO_BIN_EXE_...")`.

use axum::{
    Router,
    extract::State,
    http::{HeaderMap, StatusCode},
    response::IntoResponse,
    routing::get,
};
use base64::Engine;
use std::sync::Arc;
use tokio::net::TcpListener;

struct Creds {
    expected_auth_header: String,
}

async fn info(headers: HeaderMap, State(creds): State<Arc<Creds>>) -> impl IntoResponse {
    let provided = headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default();

    if provided != creds.expected_auth_header {
        return (StatusCode::UNAUTHORIZED, "").into_response();
    }

    (
        StatusCode::OK,
        axum::Json(serde_json::json!({ "build": { "version": "FAKE-1.0" } })),
    )
        .into_response()
}

#[tokio::main]
async fn main() {
    let port: u16 = std::env::var("FAKE_ASTERISK_PORT")
        .expect("FAKE_ASTERISK_PORT deve essere impostata")
        .parse()
        .expect("FAKE_ASTERISK_PORT deve essere un numero di porta valido");
    let user = std::env::var("FAKE_ASTERISK_ARI_USER").unwrap_or_default();
    let pass = std::env::var("FAKE_ASTERISK_ARI_PASS").unwrap_or_default();
    let expected_auth_header = format!(
        "Basic {}",
        base64::engine::general_purpose::STANDARD.encode(format!("{user}:{pass}"))
    );

    let state = Arc::new(Creds {
        expected_auth_header,
    });
    let app = Router::new()
        .route("/ari/asterisk/info", get(info))
        .with_state(state);

    let listener = TcpListener::bind(("127.0.0.1", port))
        .await
        .expect("impossibile fare bind sulla porta richiesta");
    axum::serve(listener, app)
        .await
        .expect("il server di test è terminato inaspettatamente");
}
```

- [x] **Step 3: Aggiungi `tempfile` come dev-dependency se non già presente**

`tempfile` è già dev-dependency di questo crate (aggiunta da un piano precedente) — verifica con `grep tempfile crates/yggdrasil-server/Cargo.toml` prima di aggiungerla di nuovo.

- [x] **Step 4: Esegui i test, verifica il fallimento**

Run: `cargo test -p yggdrasil-server --test lifecycle`
Expected: FAIL — `run_with_asterisk` non esiste ancora.

- [x] **Step 5: Implementa `run_with_asterisk`**

Crea `crates/yggdrasil-server/src/lifecycle.rs`:

```rust
use crate::config::Config;
use crate::run;
use axum::Router;
use std::path::PathBuf;
use tokio_util::sync::CancellationToken;
use yggdrasil_asterisk_supervisor::SupervisorConfig;

pub async fn run_with_asterisk(
    http_config: Config,
    app: Router,
    asterisk_config: SupervisorConfig,
    asterisk_binary_override: Option<PathBuf>,
    shutdown: impl std::future::Future<Output = ()> + Send + 'static,
) -> Result<(), String> {
    let cancel = CancellationToken::new();
    let cancel_for_task = cancel.clone();
    tokio::spawn(async move {
        shutdown.await;
        cancel_for_task.cancel();
    });

    let http_cancel = cancel.clone();
    let http_fut = async move {
        run(http_config, app, async move { http_cancel.cancelled().await })
            .await
            .map_err(|error| format!("errore server HTTP: {error}"))
    };

    let asterisk_cancel = cancel.clone();
    let asterisk_fut = async move {
        yggdrasil_asterisk_supervisor::run(
            asterisk_config,
            asterisk_binary_override,
            async move { asterisk_cancel.cancelled().await },
        )
        .await
        .map_err(|error| format!("errore supervisore Asterisk: {error}"))
    };

    tokio::try_join!(http_fut, asterisk_fut)?;
    Ok(())
}
```

Nota: `use crate::run;` importa la funzione `run` del layer HTTP/TLS tramite il suo re-export pubblico già presente in cima a `lib.rs` (`pub use serve::run;`) — path semplice e univoco, nessuna ambiguità col modulo `serve` stesso.

- [x] **Step 6: Aggiorna `lib.rs`**

In `crates/yggdrasil-server/src/lib.rs`, aggiungi `mod lifecycle;` (in ordine alfabetico, dopo `mod config;` e prima di `mod proxy;`), e aggiungi al `pub use`:

```rust
pub use lifecycle::run_with_asterisk;
```

- [x] **Step 7: Esegui i test, verifica il successo**

Run: `cargo test -p yggdrasil-server --test lifecycle`
Expected: PASS (2 test).

- [x] **Step 8: Verifica fmt/clippy**

Run: `cargo fmt -p yggdrasil-server -- --check && cargo clippy -p yggdrasil-server --all-targets -- -D warnings`
Expected: clean.

- [x] **Step 9: Commit**

```bash
git add crates/yggdrasil-server/src/lifecycle.rs crates/yggdrasil-server/src/lib.rs crates/yggdrasil-server/src/bin/fake_asterisk_lifecycle_test.rs crates/yggdrasil-server/tests/lifecycle.rs crates/yggdrasil-server/Cargo.toml Cargo.lock
git commit -m "feat(yggdrasil-server): aggiungi run_with_asterisk (orchestrazione condivisa server+Asterisk)"
```

---

### Task 4: Wiring in `main.rs`, verifica finale, tracciamento progresso

**Files:**
- Modify: `crates/yggdrasil-server/src/main.rs`
- Modify: `docs/progress/STATE.md`
- Modify: `docs/progress/JOURNAL.md`

**Interfaces:**
- Consumes: `run_with_asterisk` (Task 3), `yggdrasil_asterisk_supervisor::load_config` (Task 2).
- Produces: nessuna nuova interfaccia — solo wiring del binario reale.

- [x] **Step 1: Leggi il file attuale**

`crates/yggdrasil-server/src/main.rs` oggi (letto dal vero file prima di scrivere questo piano, verifica comunque tu stesso che non sia cambiato):

```rust
use axum::{Router, routing::get};
use std::path::PathBuf;
use yggdrasil_server::{load_config, run};

fn config_path_from_args() -> PathBuf {
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--config"
            && let Some(path) = args.next()
        {
            return PathBuf::from(path);
        }
    }
    PathBuf::from("/etc/yggdrasil/config.toml")
}

fn placeholder_app(state: yggdrasil_server::AppState) -> Router {
    let routes = Router::new().route("/healthz", get(|| async { "ok" }));
    yggdrasil_server::mount_with_tenant_prefix(routes)
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            yggdrasil_server::resolve_tenant,
        ))
        .with_state(state)
}

#[tokio::main]
async fn main() {
    let config_path = config_path_from_args();

    let config = match load_config(&config_path) {
        Ok(config) => config,
        Err(error) => {
            eprintln!(
                "errore di configurazione ({}): {error}",
                config_path.display()
            );
            std::process::exit(1);
        }
    };

    let mongo_uri =
        std::env::var("MONGODB_URI").unwrap_or_else(|_| "mongodb://localhost:27017/".to_string());
    let mongo = match yggdrasil_db::MongoContext::connect(&mongo_uri).await {
        Ok(mongo) => mongo,
        Err(error) => {
            eprintln!("errore di connessione MongoDB ({mongo_uri}): {error}");
            std::process::exit(1);
        }
    };
    let state = yggdrasil_server::AppState {
        mongo: std::sync::Arc::new(mongo),
    };

    let shutdown = async {
        let _ = tokio::signal::ctrl_c().await;
    };

    if let Err(error) = run(config, placeholder_app(state), shutdown).await {
        eprintln!("errore del server: {error}");
        std::process::exit(1);
    }
}
```

Nota: la funzione libreria `load_config` (configurazione HTTP/TLS da file) e la nuova `yggdrasil_asterisk_supervisor::load_config` (configurazione Asterisk da Mongo) hanno lo stesso nome ma vivono in crate diversi — nello Step 2 sotto, importa quest'ultima con un alias per evitare l'ambiguità.

- [x] **Step 2: Riscrivi `main.rs`**

Sostituisci il file intero con:

```rust
use axum::{Router, routing::get};
use std::path::PathBuf;
use yggdrasil_asterisk_supervisor::load_config as load_asterisk_config;
use yggdrasil_server::{load_config, run_with_asterisk};

fn config_path_from_args() -> PathBuf {
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--config"
            && let Some(path) = args.next()
        {
            return PathBuf::from(path);
        }
    }
    PathBuf::from("/etc/yggdrasil/config.toml")
}

fn placeholder_app(state: yggdrasil_server::AppState) -> Router {
    let routes = Router::new().route("/healthz", get(|| async { "ok" }));
    yggdrasil_server::mount_with_tenant_prefix(routes)
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            yggdrasil_server::resolve_tenant,
        ))
        .with_state(state)
}

#[tokio::main]
async fn main() {
    let config_path = config_path_from_args();

    let config = match load_config(&config_path) {
        Ok(config) => config,
        Err(error) => {
            eprintln!(
                "errore di configurazione ({}): {error}",
                config_path.display()
            );
            std::process::exit(1);
        }
    };

    let mongo_uri =
        std::env::var("MONGODB_URI").unwrap_or_else(|_| "mongodb://localhost:27017/".to_string());
    let mongo = match yggdrasil_db::MongoContext::connect(&mongo_uri).await {
        Ok(mongo) => mongo,
        Err(error) => {
            eprintln!("errore di connessione MongoDB ({mongo_uri}): {error}");
            std::process::exit(1);
        }
    };

    let asterisk_config = match load_asterisk_config(&mongo.control()).await {
        Ok(config) => config,
        Err(error) => {
            eprintln!("errore di configurazione Asterisk: {error}");
            std::process::exit(1);
        }
    };

    let state = yggdrasil_server::AppState {
        mongo: std::sync::Arc::new(mongo),
    };

    let shutdown = async {
        let _ = tokio::signal::ctrl_c().await;
    };

    if let Err(error) = run_with_asterisk(
        config,
        placeholder_app(state),
        asterisk_config,
        None,
        shutdown,
    )
    .await
    {
        eprintln!("errore del servizio: {error}");
        std::process::exit(1);
    }
}
```

Zero `unwrap()`/`panic!()`/`.expect()` — vincolo globale del piano, `main.rs` non è esente.

- [x] **Step 3: Verifica l'intero crate e il workspace**

Run: `cargo build --workspace`
Expected: successo.

Run: `cargo test -p yggdrasil-asterisk-supervisor -- --test-threads=1` (richiesto: `tests/lifecycle.rs` di quel crate condivide variabili d'ambiente, invariato da questo piano)
Expected: PASS. Conta il totale reale (atteso: 12 preesistenti + 4 platform_config = 16), copia il numero reale osservato.

Run: `cargo test -p yggdrasil-server -- --test-threads=1`
Expected: PASS. Conta il totale reale (atteso: 28 preesistenti + 2 lifecycle = 30), copia il numero reale osservato.

Run: `cargo fmt --check` (intero workspace) `&& cargo clippy --workspace --all-targets -- -D warnings`
Expected: clean.

Run: `cargo test --workspace -- --test-threads=1`
Expected: successo — deve includere i 132 test preesistenti più i nuovi di questo piano. Copia il numero reale osservato nell'aggiornamento di STATE.md/JOURNAL.md, non un calcolo.

- [x] **Step 4: Aggiorna il tracciamento di progresso**

Leggi `docs/progress/STATE.md` e `docs/progress/JOURNAL.md` per intero prima di modificarli, per imitarne stile e struttura (non sovrascrivere le voci precedenti, aggiungi in coda).

In `STATE.md`: aggiungi una voce "Completato" per questo pezzo (aggancio lifecycle Asterisk), coi conteggi di test reali osservati allo Step 3, e sposta "PROSSIMA AZIONE CONCRETA" all'unico pezzo rimasto esplicitamente deferred: autenticazione utente + wiring RBAC (menziona anche, come nota, che il wizard di setup che crea davvero il documento `platform_config` in produzione resta ancora da costruire).

In `JOURNAL.md`: aggiungi una voce (data odierna) che riassume cosa è stato costruito (`load_config` per Asterisk da Mongo, `run_with_asterisk`, wiring in `main.rs`), i conteggi di test reali, e la nota esplicita sul wizard di setup mancante (nessun modo oggi di inserire il documento `platform_config` reale se non a mano).

```bash
git add crates/yggdrasil-server/src/main.rs docs/progress/STATE.md docs/progress/JOURNAL.md
git commit -m "feat(yggdrasil-server): avvia e supervisiona Asterisk insieme al server HTTP, aggiorna tracciamento progresso"
```

## Self-Review Notes

**Spec coverage:** ogni sezione della spec ha un task — dipendenze/harness Mongo per `yggdrasil-asterisk-supervisor` (Task 1), `load_config` (Task 2), orchestrazione condivisa `run_with_asterisk` (Task 3), wiring reale in `main.rs` (Task 4). Nessuna migrazione di default per il documento Mongo, come richiesto esplicitamente dalla spec (il wizard futuro se ne occuperà).

**Coerenza dei tipi:** `SupervisorConfig`/`BackoffConfig` usati identici in Task 2 e Task 3 (nessuna ridefinizione); `SupervisorError` esteso in Task 2 con le tre nuove varianti, mai più toccato dopo; `run_with_asterisk` definito in Task 3 con la firma esatta usata identica nel test del Task 3 e nel wiring del Task 4.

**Review Focus:** tutti e cinque i punti sono coperti — base64 non valida (Task 2), lunghezza chiave errata (Task 2), documento assente (Task 2), fallimento all'avvio di Asterisk che ferma anche l'HTTP (Task 3, con la correzione esplicita sul non usare il fixture crash-marker che è progettato per sopravvivere al restart), shutdown pulito che ferma entrambi con successo (Task 3).
