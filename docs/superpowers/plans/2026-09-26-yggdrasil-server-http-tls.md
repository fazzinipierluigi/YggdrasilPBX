# yggdrasil-server HTTP/TLS Layer Implementation Plan

> **Chiuso.** Pezzo completato e unito in `develop` (vedi `docs/progress/JOURNAL.md`); le caselle sono state spuntate a posteriori il 2026-12-08, perché all'epoca il piano non si spuntava.

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Build the HTTP/TLS bootstrap layer of `yggdrasil-server` (the `yggdrasil` binary): a TOML config loader, TLS validation, and a `run()` entrypoint that binds ports according to one of three modes (`direct_http` / `direct_tls` / `behind_proxy`), with HTTP→HTTPS redirect and reverse-proxy header trust.

**Architecture:** A validated `Config` type built by parsing+cross-validating `config.toml` (mode as an internally-tagged enum so invalid field combinations are unrepresentable), a `load_tls_config` wrapper around `axum-server`'s real `RustlsConfig::from_pem_file`, a `redirect_router()` producing a fallback-only 301 responder, a `behind_proxy` Tower middleware populating a `ClientAddr`/`ClientScheme` request extension from `X-Forwarded-*` headers (falling back to the real peer address), and a `run()` orchestrator that binds the right listener(s) per mode and drains them from one external shutdown future via a shared `tokio_util::sync::CancellationToken`.

**Tech Stack:** Axum 0.8.9, `axum-server` 0.8.0 (feature `tls-rustls`), `toml` 1.x + `serde`, `tokio-util` 0.7 (`CancellationToken`), `thiserror`. Dev-only: `rcgen` 0.14 (self-signed certs generated at test time, no fixtures committed), `reqwest` (test HTTP/HTTPS client), `tempfile`.

**Spec:** `docs/superpowers/specs/2026-09-26-yggdrasil-server-http-tls-design.md`

## Global Constraints

- Rust edition 2024, Linux-only target — no macOS/Windows conditional code.
- Zero `unwrap()`/`panic!()`/`.expect()` in library code under `crates/yggdrasil-server/src/` — this **includes `main.rs`** (unlike the test-fixture exemption used for `fake_asterisk.rs` in a prior plan: `main.rs` here is the real production entrypoint). Errors surface via `eprintln!` + `std::process::exit(1)`, never a panic.
- New external dependencies (`axum-server`, `toml`, `tokio-util`, `rcgen`, `tempfile`) are added to the root `[workspace.dependencies]` with a bare version — each consuming crate applies its own `features = [...]` list. Do not add per-crate ad hoc version pins for these.
- `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`, and `cargo test --workspace -- --test-threads=1` (the `--test-threads=1` flag is required workspace-wide because `yggdrasil-asterisk-supervisor`'s `tests/lifecycle.rs` shares process environment variables between tests — unrelated to this plan, but it is how "the workspace passes" is defined) must all be green before any task is marked complete.
- No commit in this plan may contain a `Co-Authored-By` line or any reference to Claude/Anthropic, in any form — permanent project rule.
- `tenant_routing = "domain"` is a reserved config value, not implemented in this plan: loading a config file that sets it must fail with a clear, explicit error. Do not implement any SNI/dynamic-cert logic for it.
- No ACME/certificate-renewal automation. Cert/key files are read-only inputs the operator provides.
- This plan builds no application routes, no tenant-from-path extraction, and no `yggdrasil-acl`/`yggdrasil-db`/`yggdrasil-asterisk-supervisor` wiring — `run()` accepts a caller-supplied `axum::Router` and treats its contents as opaque. `main.rs` in this plan builds only a placeholder `Router` sufficient to prove the layer works end-to-end.

## Review Focus

The spec describes what the software must do; it does not enumerate every input a real deployment will throw at it. The five most likely to bite a person using this software, and where each is pinned by a test:

- **Config file path that does not exist at all** (not just malformed content) — a person points `--config` at a typo'd path. Pinned in Task 2 (`load_config` on a missing path returns a clear `ServerConfigError`, not a bare unwrapped `io::Error` and not a panic).
- **`http_port` equal to `https_port` in `direct_tls` mode** — a person copy-pastes the same port into both fields. Two listeners cannot bind the same port; this must fail at config-validation time with a message naming the conflicting port, not as a confusing raw OS bind error discovered later. Pinned in Task 2.
- **`bind_addr` that is not a valid IP address** (e.g. a bare hostname typed by mistake) — must fail with a clear parse error at config-load time, not a panic deep in a `SocketAddr` construction later. Pinned in Task 2 (achieved by deserializing directly into `std::net::IpAddr`, which `serde`+`toml` reject automatically for invalid input — verified in this plan's research, not assumed).
- **One of the two `direct_tls` listeners fails to bind** (e.g. the HTTPS port is already in use, or the process lacks permission for the HTTP port) while the other succeeds — must not leave an orphaned listener running forever with no way for the caller to learn the whole `run()` call failed. Pinned in Task 6 (`tokio::try_join!` over both listener futures: first error returned, other future dropped/cancelled since neither is a detached task).
- **`behind_proxy` request with no `X-Forwarded-For`/`X-Forwarded-Proto` headers at all** (client bypassed the proxy, or the proxy is misconfigured) — must not panic on a missing header and must not leave the client-address extension unpopulated for downstream handlers; falls back to the real peer address (`ConnectInfo`) and assumes HTTP. Pinned in Task 5.

---

### Task 1: Workspace dependencies and crate scaffold

**Files:**
- Modify: `Cargo.toml` (root, `[workspace.dependencies]`)
- Modify: `crates/yggdrasil-server/Cargo.toml`
- Create: `crates/yggdrasil-server/src/lib.rs`
- Modify: `crates/yggdrasil-server/src/main.rs`

**Interfaces:**
- Produces: empty module skeleton (`config`, `tls`, `redirect`, `proxy`, `serve`) that later tasks fill in. `main.rs` becomes a thin wrapper calling `yggdrasil_server::` items (fleshed out fully in Task 7).

- [x] **Step 1: Add new shared dependencies to the workspace root**

Edit `/home/gigi/Scrivania/Projects/YggdrasilPBX/Cargo.toml`, in `[workspace.dependencies]`, add these four lines (keep existing entries untouched):

```toml
axum-server = "0.8.0"
toml = "1"
tokio-util = "0.7.19"
rcgen = "0.14.10"
tempfile = "3.27.0"
```

Note: `axum-server`'s `tls-rustls` feature (enabled per-crate in the next step, not
at the workspace level) pulls in `rustls`'s `aws-lc-rs` crypto provider, which
compiles a native C library via `cmake` at build time — this adds `cmake` and a C
compiler to the build-time toolchain requirements (verified: this plan's own research
build succeeded with them present on this machine). This is `axum-server`'s own
documented default recommendation, not a workspace-specific choice; no action needed
if the build environment already has them, otherwise install `cmake` alongside the
Rust toolchain.

- [x] **Step 2: Update `crates/yggdrasil-server/Cargo.toml`**

Replace the file's contents with:

```toml
[package]
name = "yggdrasil-server"
version = "0.1.0"
edition.workspace = true
license.workspace = true
publish.workspace = true

[[bin]]
name = "yggdrasil"
path = "src/main.rs"

[dependencies]
yggdrasil-shared = { workspace = true }
yggdrasil-acl = { workspace = true }
yggdrasil-db = { workspace = true }
yggdrasil-heimdall = { workspace = true }
yggdrasil-ari = { workspace = true }
yggdrasil-asterisk-supervisor = { workspace = true }
yggdrasil-bifrost = { workspace = true }
yggdrasil-tools = { workspace = true }
yggdrasil-sandbox = { workspace = true }
yggdrasil-vault = { workspace = true }
yggdrasil-telephony = { workspace = true }
yggdrasil-updater = { workspace = true }
yggdrasil-tui = { workspace = true }
axum = { workspace = true }
axum-server = { workspace = true, features = ["tls-rustls"] }
tokio = { workspace = true, features = ["rt-multi-thread", "macros", "net", "signal", "time"] }
tokio-util = { workspace = true }
serde = { workspace = true }
toml = { workspace = true }
thiserror = { workspace = true }

[dev-dependencies]
rcgen = { workspace = true }
reqwest = { workspace = true, features = ["json"] }
tempfile = { workspace = true }
```

Note: this crate has no `[lib]` section because none is needed — Cargo auto-detects `src/lib.rs` and derives the library target name (`yggdrasil_server`) from the package name automatically, exactly as it already does for `yggdrasil-asterisk-supervisor`.

- [x] **Step 3: Create `crates/yggdrasil-server/src/lib.rs`**

```rust
//! Layer di avvio HTTP/TLS di `yggdrasil-server` — vedi
//! `docs/superpowers/specs/2026-09-26-yggdrasil-server-http-tls-design.md`.
//!
//! Non contiene ancora nessuna rotta applicativa reale: `run()` accetta un
//! `axum::Router` costruito dal chiamante e lo tratta come contenuto opaco.

mod config;
mod proxy;
mod redirect;
mod serve;
mod tls;

pub use config::{Config, Mode, ServerConfigError, load_config};
pub use proxy::{ClientAddr, ClientScheme, trust_forwarded_headers};
pub use redirect::redirect_router;
pub use serve::run;
pub use tls::load_tls_config;
```

- [x] **Step 4: Create empty placeholder modules so the crate compiles**

Create `crates/yggdrasil-server/src/config.rs`:

```rust
// Filled in by Task 2.
```

Create `crates/yggdrasil-server/src/tls.rs`:

```rust
// Filled in by Task 3.
```

Create `crates/yggdrasil-server/src/redirect.rs`:

```rust
// Filled in by Task 4.
```

Create `crates/yggdrasil-server/src/proxy.rs`:

```rust
// Filled in by Task 5.
```

Create `crates/yggdrasil-server/src/serve.rs`:

```rust
// Filled in by Task 6.
```

These placeholders will not compile as-is against `lib.rs`'s `pub use` lines (the names don't exist yet) — that is expected and corrected immediately below in the same task, not left broken between tasks.

- [x] **Step 5: Make the placeholder actually compile for this task**

Since `lib.rs` re-exports names that don't exist yet, temporarily comment out the five `pub use` lines added in Step 3, leaving only the five `mod` declarations active:

```rust
//! Layer di avvio HTTP/TLS di `yggdrasil-server` — vedi
//! `docs/superpowers/specs/2026-09-26-yggdrasil-server-http-tls-design.md`.
//!
//! Non contiene ancora nessuna rotta applicativa reale: `run()` accetta un
//! `axum::Router` costruito dal chiamante e lo tratta come contenuto opaco.

mod config;
mod proxy;
mod redirect;
mod serve;
mod tls;

// Le seguenti pub use vengono abilitate mano a mano che i Task 2-6 le
// implementano.
// pub use config::{Config, Mode, ServerConfigError, load_config};
// pub use proxy::{ClientAddr, ClientScheme, trust_forwarded_headers};
// pub use redirect::redirect_router;
// pub use serve::run;
// pub use tls::load_tls_config;
```

- [x] **Step 6: Leave `main.rs` untouched for now**

`crates/yggdrasil-server/src/main.rs` already exists as an empty `fn main() {}` stub (or equivalent) from the original scaffold — verify with `cat crates/yggdrasil-server/src/main.rs` that it still compiles standalone; do not modify it in this task (Task 7 rewrites it fully).

- [x] **Step 7: Verify the workspace still builds**

Run: `cargo build --workspace`
Expected: success. Five new unused-`mod`-content warnings are fine (empty files); no errors.

Run: `cargo fmt --check && cargo clippy --workspace --all-targets -- -D warnings`
Expected: clean (empty files with just a comment produce no clippy warnings).

- [x] **Step 8: Commit**

```bash
git add Cargo.toml Cargo.lock crates/yggdrasil-server/Cargo.toml crates/yggdrasil-server/src/lib.rs crates/yggdrasil-server/src/config.rs crates/yggdrasil-server/src/tls.rs crates/yggdrasil-server/src/redirect.rs crates/yggdrasil-server/src/proxy.rs crates/yggdrasil-server/src/serve.rs
git commit -m "chore: centralizza nuove dipendenze condivise, scaffold yggdrasil-server"
```

---

### Task 2: Config types, TOML parsing, and cross-field validation

**Files:**
- Modify: `crates/yggdrasil-server/src/config.rs`
- Modify: `crates/yggdrasil-server/src/lib.rs` (uncomment the `config` re-export line)
- Test: `crates/yggdrasil-server/tests/config.rs`

**Interfaces:**
- Produces: `pub enum Mode { DirectHttp, DirectTls { https_port: u16, cert_path: PathBuf, key_path: PathBuf }, BehindProxy }`, `pub struct Config { pub mode: Mode, pub bind_addr: std::net::IpAddr, pub http_port: u16, pub domain: Option<String> }`, `pub enum ServerConfigError` (thiserror), `pub fn load_config(path: &std::path::Path) -> Result<Config, ServerConfigError>`.

`Mode` is an internally-tagged enum (`#[serde(tag = "mode", rename_all = "snake_case")]`) so a TOML file with `mode = "direct_tls"` but no `https_port`/`cert_path`/`key_path` fails to parse with a "missing field" error — this exact behavior (internally-tagged enum with a struct variant, flattened into a parent struct, deserialized by the `toml` crate) was verified against real `toml` 1.1.6 + `serde` 1.x source and a compiled reproduction before writing this plan; it works exactly as shown below.

- [x] **Step 1: Write the failing tests**

Create `crates/yggdrasil-server/tests/config.rs`:

```rust
use std::io::Write;
use yggdrasil_server::{Mode, ServerConfigError, load_config};

fn write_temp_config(contents: &str) -> tempfile::TempPath {
    let mut file = tempfile::NamedTempFile::new().unwrap();
    file.write_all(contents.as_bytes()).unwrap();
    file.into_temp_path()
}

#[test]
fn parses_direct_http_mode() {
    let path = write_temp_config(
        r#"
[server]
mode = "direct_http"
bind_addr = "127.0.0.1"
http_port = 8080
tenant_routing = "segment"
"#,
    );

    let config = load_config(&path).unwrap();

    assert!(matches!(config.mode, Mode::DirectHttp));
    assert_eq!(config.http_port, 8080);
}

#[test]
fn parses_direct_tls_mode_with_all_required_fields() {
    let path = write_temp_config(
        r#"
[server]
mode = "direct_tls"
bind_addr = "0.0.0.0"
http_port = 8080
https_port = 8443
cert_path = "/etc/yggdrasil/tls/fullchain.pem"
key_path = "/etc/yggdrasil/tls/privkey.pem"
domain = "pbx.azienda.com"
tenant_routing = "segment"
"#,
    );

    let config = load_config(&path).unwrap();

    match config.mode {
        Mode::DirectTls {
            https_port,
            cert_path,
            key_path,
        } => {
            assert_eq!(https_port, 8443);
            assert_eq!(cert_path.to_str().unwrap(), "/etc/yggdrasil/tls/fullchain.pem");
            assert_eq!(key_path.to_str().unwrap(), "/etc/yggdrasil/tls/privkey.pem");
        }
        other => panic!("expected DirectTls, got {other:?}"),
    }
    assert_eq!(config.domain.as_deref(), Some("pbx.azienda.com"));
}

#[test]
fn parses_behind_proxy_mode() {
    let path = write_temp_config(
        r#"
[server]
mode = "behind_proxy"
bind_addr = "0.0.0.0"
http_port = 8080
tenant_routing = "segment"
"#,
    );

    let config = load_config(&path).unwrap();

    assert!(matches!(config.mode, Mode::BehindProxy));
}

#[test]
fn direct_tls_missing_https_port_fails_to_parse() {
    let path = write_temp_config(
        r#"
[server]
mode = "direct_tls"
bind_addr = "0.0.0.0"
http_port = 8080
cert_path = "/tmp/cert.pem"
key_path = "/tmp/key.pem"
tenant_routing = "segment"
"#,
    );

    let err = load_config(&path).unwrap_err();

    assert!(matches!(err, ServerConfigError::TomlParse { .. }));
}

#[test]
fn rejects_tenant_routing_domain() {
    let path = write_temp_config(
        r#"
[server]
mode = "direct_http"
bind_addr = "127.0.0.1"
http_port = 8080
tenant_routing = "domain"
"#,
    );

    let err = load_config(&path).unwrap_err();

    assert!(matches!(err, ServerConfigError::TenantRoutingNotImplemented));
}

#[test]
fn rejects_matching_http_and_https_ports_in_direct_tls() {
    let path = write_temp_config(
        r#"
[server]
mode = "direct_tls"
bind_addr = "0.0.0.0"
http_port = 8443
https_port = 8443
cert_path = "/tmp/cert.pem"
key_path = "/tmp/key.pem"
tenant_routing = "segment"
"#,
    );

    let err = load_config(&path).unwrap_err();

    assert!(matches!(err, ServerConfigError::PortConflict { port: 8443 }));
}

#[test]
fn rejects_invalid_bind_addr() {
    let path = write_temp_config(
        r#"
[server]
mode = "direct_http"
bind_addr = "not-an-ip"
http_port = 8080
tenant_routing = "segment"
"#,
    );

    let err = load_config(&path).unwrap_err();

    assert!(matches!(err, ServerConfigError::TomlParse { .. }));
}

#[test]
fn missing_config_file_gives_a_clear_error_not_a_panic() {
    let err = load_config(std::path::Path::new("/nonexistent/path/config.toml")).unwrap_err();

    match err {
        ServerConfigError::Io { path, .. } => {
            assert_eq!(path, std::path::PathBuf::from("/nonexistent/path/config.toml"));
        }
        other => panic!("expected Io error, got {other:?}"),
    }
}
```

- [x] **Step 2: Run tests, verify they fail**

Run: `cargo test -p yggdrasil-server --test config`
Expected: FAIL — `load_config`/`Mode`/`ServerConfigError` don't exist yet (compile error).

- [x] **Step 3: Implement `config.rs`**

Replace `crates/yggdrasil-server/src/config.rs` entirely with:

```rust
use serde::Deserialize;
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use thiserror::Error;

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum Mode {
    DirectHttp,
    DirectTls {
        https_port: u16,
        cert_path: PathBuf,
        key_path: PathBuf,
    },
    BehindProxy,
}

#[derive(Debug, Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum TenantRouting {
    Segment,
    Domain,
}

#[derive(Debug, Clone, Deserialize)]
struct ServerSection {
    #[serde(flatten)]
    mode: Mode,
    bind_addr: IpAddr,
    http_port: u16,
    domain: Option<String>,
    tenant_routing: TenantRouting,
}

#[derive(Debug, Clone, Deserialize)]
struct RawConfig {
    server: ServerSection,
}

/// Configurazione validata del layer HTTP/TLS. `tenant_routing = "domain"`
/// non può mai comparire qui: `load_config` lo rifiuta prima di costruire
/// questo tipo.
#[derive(Debug, Clone)]
pub struct Config {
    pub mode: Mode,
    pub bind_addr: IpAddr,
    pub http_port: u16,
    pub domain: Option<String>,
}

/// Copre sia gli errori di configurazione (lettura file, parsing, validazione
/// incrociata) sia gli errori di avvio del server (bind di una porta) — vedi
/// Task 6, che riusa questo stesso tipo per gli errori di bind.
#[derive(Debug, Error)]
pub enum ServerConfigError {
    #[error("errore di I/O su {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },

    #[error("errore di parsing in {path}: {source}")]
    TomlParse {
        path: PathBuf,
        #[source]
        source: toml::de::Error,
    },

    #[error(
        "porta {port}: http_port e https_port non possono essere uguali in modalità direct_tls"
    )]
    PortConflict { port: u16 },

    #[error("tenant_routing = \"domain\" non è ancora implementato, usa \"segment\"")]
    TenantRoutingNotImplemented,

    #[error("impossibile caricare cert/key TLS (cert: {cert_path}, key: {key_path}): {source}")]
    TlsLoad {
        cert_path: PathBuf,
        key_path: PathBuf,
        #[source]
        source: std::io::Error,
    },

    #[error("bind fallito su {addr}: {source}")]
    Bind {
        addr: std::net::SocketAddr,
        #[source]
        source: std::io::Error,
    },
}

pub fn load_config(path: &Path) -> Result<Config, ServerConfigError> {
    let contents = std::fs::read_to_string(path).map_err(|source| ServerConfigError::Io {
        path: path.to_path_buf(),
        source,
    })?;

    let raw: RawConfig = toml::from_str(&contents).map_err(|source| ServerConfigError::TomlParse {
        path: path.to_path_buf(),
        source,
    })?;

    if raw.server.tenant_routing == TenantRouting::Domain {
        return Err(ServerConfigError::TenantRoutingNotImplemented);
    }

    if let Mode::DirectTls { https_port, .. } = &raw.server.mode {
        if *https_port == raw.server.http_port {
            return Err(ServerConfigError::PortConflict {
                port: raw.server.http_port,
            });
        }
    }

    Ok(Config {
        mode: raw.server.mode,
        bind_addr: raw.server.bind_addr,
        http_port: raw.server.http_port,
        domain: raw.server.domain,
    })
}
```

Note on `rejects_invalid_bind_addr`: `std::net::IpAddr` implements `serde::Deserialize` directly (via its `FromStr` impl, as part of `serde`'s standard-library support) — an invalid string surfaces as a `toml::de::Error` from the `toml::from_str` call itself, with no custom validation code needed for this field.

- [x] **Step 4: Enable the `config` re-export**

In `crates/yggdrasil-server/src/lib.rs`, uncomment exactly this one line (leave the other four `pub use` lines commented — later tasks uncomment their own):

```rust
pub use config::{Config, Mode, ServerConfigError, load_config};
```

- [x] **Step 5: Run tests, verify they pass**

Run: `cargo test -p yggdrasil-server --test config`
Expected: PASS (8 tests).

- [x] **Step 6: Verify fmt/clippy**

Run: `cargo fmt -p yggdrasil-server -- --check && cargo clippy -p yggdrasil-server --all-targets -- -D warnings`
Expected: clean.

- [x] **Step 7: Commit**

```bash
git add crates/yggdrasil-server/src/config.rs crates/yggdrasil-server/src/lib.rs crates/yggdrasil-server/tests/config.rs
git commit -m "feat(yggdrasil-server): aggiungi Config, Mode, ServerConfigError, load_config"
```

---

### Task 3: TLS config loading

**Files:**
- Modify: `crates/yggdrasil-server/src/tls.rs`
- Modify: `crates/yggdrasil-server/src/lib.rs` (uncomment the `tls` re-export line)
- Test: `crates/yggdrasil-server/tests/tls.rs`

**Interfaces:**
- Consumes: `ServerConfigError` (Task 2).
- Produces: `pub async fn load_tls_config(cert_path: &std::path::Path, key_path: &std::path::Path) -> Result<axum_server::tls_rustls::RustlsConfig, ServerConfigError>`. Consumed by Task 6.

`axum_server::tls_rustls::RustlsConfig::from_pem_file(cert, key) -> io::Result<RustlsConfig>` is the real, verified signature (checked against the `axum-server` 0.8.0 source in this plan's research) — it is `async fn`, and it performs real certificate/key parsing (not just an existence check), so a corrupt PEM or a mismatched key fails here with a real `io::Error`.

- [x] **Step 1: Write the failing tests**

Create `crates/yggdrasil-server/tests/tls.rs`:

```rust
use rcgen::{CertifiedKey, generate_simple_self_signed};
use std::io::Write;
use yggdrasil_server::{ServerConfigError, load_tls_config};

fn write_self_signed_cert_and_key() -> (tempfile::TempPath, tempfile::TempPath) {
    let CertifiedKey { cert, signing_key } =
        generate_simple_self_signed(vec!["localhost".to_string()]).unwrap();

    let mut cert_file = tempfile::NamedTempFile::new().unwrap();
    cert_file.write_all(cert.pem().as_bytes()).unwrap();

    let mut key_file = tempfile::NamedTempFile::new().unwrap();
    key_file.write_all(signing_key.serialize_pem().as_bytes()).unwrap();

    (cert_file.into_temp_path(), key_file.into_temp_path())
}

#[tokio::test]
async fn loads_a_valid_self_signed_cert_and_key() {
    let (cert_path, key_path) = write_self_signed_cert_and_key();

    let result = load_tls_config(&cert_path, &key_path).await;

    assert!(result.is_ok());
}

#[tokio::test]
async fn rejects_a_missing_cert_file() {
    let (_cert_path, key_path) = write_self_signed_cert_and_key();
    let missing = std::path::Path::new("/nonexistent/cert.pem");

    let err = load_tls_config(missing, &key_path).await.unwrap_err();

    assert!(matches!(err, ServerConfigError::TlsLoad { .. }));
}

#[tokio::test]
async fn rejects_a_corrupted_cert_file() {
    let (_cert_path, key_path) = write_self_signed_cert_and_key();
    let mut corrupted = tempfile::NamedTempFile::new().unwrap();
    corrupted.write_all(b"this is not a certificate").unwrap();
    let corrupted_path = corrupted.into_temp_path();

    let err = load_tls_config(&corrupted_path, &key_path).await.unwrap_err();

    assert!(matches!(err, ServerConfigError::TlsLoad { .. }));
}
```

- [x] **Step 2: Run tests, verify they fail**

Run: `cargo test -p yggdrasil-server --test tls`
Expected: FAIL — `load_tls_config` doesn't exist yet.

- [x] **Step 3: Implement `tls.rs`**

Replace `crates/yggdrasil-server/src/tls.rs` entirely with:

```rust
use crate::config::ServerConfigError;
use axum_server::tls_rustls::RustlsConfig;
use std::path::Path;

pub async fn load_tls_config(
    cert_path: &Path,
    key_path: &Path,
) -> Result<RustlsConfig, ServerConfigError> {
    RustlsConfig::from_pem_file(cert_path, key_path)
        .await
        .map_err(|source| ServerConfigError::TlsLoad {
            cert_path: cert_path.to_path_buf(),
            key_path: key_path.to_path_buf(),
            source,
        })
}
```

- [x] **Step 4: Enable the `tls` re-export**

In `crates/yggdrasil-server/src/lib.rs`, uncomment:

```rust
pub use tls::load_tls_config;
```

- [x] **Step 5: Run tests, verify they pass**

Run: `cargo test -p yggdrasil-server --test tls`
Expected: PASS (3 tests).

- [x] **Step 6: Verify fmt/clippy**

Run: `cargo fmt -p yggdrasil-server -- --check && cargo clippy -p yggdrasil-server --all-targets -- -D warnings`
Expected: clean.

- [x] **Step 7: Commit**

```bash
git add crates/yggdrasil-server/src/tls.rs crates/yggdrasil-server/src/lib.rs crates/yggdrasil-server/tests/tls.rs
git commit -m "feat(yggdrasil-server): aggiungi load_tls_config"
```

---

### Task 4: HTTP→HTTPS redirect router

**Files:**
- Modify: `crates/yggdrasil-server/src/redirect.rs`
- Modify: `crates/yggdrasil-server/src/lib.rs` (uncomment the `redirect` re-export line)
- Test: `crates/yggdrasil-server/tests/redirect.rs`

**Interfaces:**
- Produces: `pub fn redirect_router() -> axum::Router`. Consumed by Task 6.

`axum::response::Redirect::permanent()` produces a **308**, not the 301 the spec calls for (verified against the `axum` 0.8.9 source in this plan's research) — so the response is built directly with `axum::http::StatusCode::MOVED_PERMANENTLY` (301) and an explicit `Location` header instead of using that helper.

- [x] **Step 1: Write the failing test**

Create `crates/yggdrasil-server/tests/redirect.rs`:

```rust
use tokio::net::TcpListener;
use yggdrasil_server::redirect_router;

async fn start_redirect_server() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, redirect_router()).await.unwrap();
    });
    format!("http://{addr}")
}

#[tokio::test]
async fn redirects_to_https_preserving_host_path_and_query() {
    let base_url = start_redirect_server().await;
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();

    let response = client
        .get(format!("{base_url}/acme/status?verbose=1"))
        .header("Host", "pbx.azienda.com")
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), reqwest::StatusCode::MOVED_PERMANENTLY);
    let location = response.headers().get("location").unwrap().to_str().unwrap();
    assert_eq!(location, "https://pbx.azienda.com/acme/status?verbose=1");
}
```

- [x] **Step 2: Run test, verify it fails**

Run: `cargo test -p yggdrasil-server --test redirect`
Expected: FAIL — `redirect_router` doesn't exist yet.

- [x] **Step 3: Implement `redirect.rs`**

Replace `crates/yggdrasil-server/src/redirect.rs` entirely with:

```rust
use axum::{
    Router,
    extract::Request,
    http::{StatusCode, header},
    response::{IntoResponse, Response},
};

pub fn redirect_router() -> Router {
    Router::new().fallback(redirect_to_https)
}

async fn redirect_to_https(request: Request) -> Response {
    let host = request
        .headers()
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    let path_and_query = request
        .uri()
        .path_and_query()
        .map(|pq| pq.as_str())
        .unwrap_or("/");
    let location = format!("https://{host}{path_and_query}");

    (StatusCode::MOVED_PERMANENTLY, [(header::LOCATION, location)]).into_response()
}
```

- [x] **Step 4: Enable the `redirect` re-export**

In `crates/yggdrasil-server/src/lib.rs`, uncomment:

```rust
pub use redirect::redirect_router;
```

- [x] **Step 5: Run test, verify it passes**

Run: `cargo test -p yggdrasil-server --test redirect`
Expected: PASS (1 test).

- [x] **Step 6: Verify fmt/clippy**

Run: `cargo fmt -p yggdrasil-server -- --check && cargo clippy -p yggdrasil-server --all-targets -- -D warnings`
Expected: clean.

- [x] **Step 7: Commit**

```bash
git add crates/yggdrasil-server/src/redirect.rs crates/yggdrasil-server/src/lib.rs crates/yggdrasil-server/tests/redirect.rs
git commit -m "feat(yggdrasil-server): aggiungi redirect_router (301 HTTP->HTTPS)"
```

---

### Task 5: `behind_proxy` header-trust middleware

**Files:**
- Modify: `crates/yggdrasil-server/src/proxy.rs`
- Modify: `crates/yggdrasil-server/src/lib.rs` (uncomment the `proxy` re-export line)
- Test: `crates/yggdrasil-server/tests/proxy.rs`

**Interfaces:**
- Produces: `pub struct ClientAddr(pub std::net::IpAddr)`, `pub enum ClientScheme { Http, Https }`, `pub async fn trust_forwarded_headers(ConnectInfo(peer): axum::extract::ConnectInfo<std::net::SocketAddr>, request: axum::extract::Request, next: axum::middleware::Next) -> axum::response::Response`. Consumed by Task 6 via `axum::middleware::from_fn`.

Falls back to the real peer address (`ConnectInfo`) and `ClientScheme::Http` when `X-Forwarded-For`/`X-Forwarded-Proto` are absent — this is Review Focus item 5.

- [x] **Step 1: Write the failing tests**

Create `crates/yggdrasil-server/tests/proxy.rs`:

```rust
use axum::{Router, extract::Extension, middleware, response::IntoResponse, routing::get};
use std::net::SocketAddr;
use tokio::net::TcpListener;
use yggdrasil_server::{ClientAddr, ClientScheme, trust_forwarded_headers};

async fn echo_client_info(
    Extension(addr): Extension<ClientAddr>,
    Extension(scheme): Extension<ClientScheme>,
) -> impl IntoResponse {
    let scheme_str = match scheme {
        ClientScheme::Http => "http",
        ClientScheme::Https => "https",
    };
    format!("{}:{scheme_str}", addr.0)
}

async fn start_server() -> String {
    let app = Router::new()
        .route("/", get(echo_client_info))
        .layer(middleware::from_fn(trust_forwarded_headers));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(
            listener,
            app.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .await
        .unwrap();
    });
    format!("http://{addr}")
}

#[tokio::test]
async fn uses_forwarded_headers_when_present() {
    let base_url = start_server().await;
    let client = reqwest::Client::new();

    let response = client
        .get(&base_url)
        .header("X-Forwarded-For", "203.0.113.7, 10.0.0.1")
        .header("X-Forwarded-Proto", "https")
        .send()
        .await
        .unwrap();

    let body = response.text().await.unwrap();
    assert_eq!(body, "203.0.113.7:https");
}

#[tokio::test]
async fn falls_back_to_peer_address_and_http_when_headers_absent() {
    let base_url = start_server().await;
    let client = reqwest::Client::new();

    let response = client.get(&base_url).send().await.unwrap();

    let body = response.text().await.unwrap();
    assert!(body.starts_with("127.0.0.1:http"));
}
```

- [x] **Step 2: Run tests, verify they fail**

Run: `cargo test -p yggdrasil-server --test proxy`
Expected: FAIL — `ClientAddr`/`ClientScheme`/`trust_forwarded_headers` don't exist yet.

- [x] **Step 3: Implement `proxy.rs`**

Replace `crates/yggdrasil-server/src/proxy.rs` entirely with:

```rust
use axum::{
    extract::{ConnectInfo, Request},
    middleware::Next,
    response::Response,
};
use std::net::{IpAddr, SocketAddr};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClientAddr(pub IpAddr);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClientScheme {
    Http,
    Https,
}

pub async fn trust_forwarded_headers(
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    mut request: Request,
    next: Next,
) -> Response {
    let client_addr = request
        .headers()
        .get("x-forwarded-for")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.split(',').next())
        .and_then(|first| first.trim().parse::<IpAddr>().ok())
        .map(ClientAddr)
        .unwrap_or(ClientAddr(peer.ip()));

    let client_scheme = request
        .headers()
        .get("x-forwarded-proto")
        .and_then(|v| v.to_str().ok())
        .map(|v| {
            if v.eq_ignore_ascii_case("https") {
                ClientScheme::Https
            } else {
                ClientScheme::Http
            }
        })
        .unwrap_or(ClientScheme::Http);

    request.extensions_mut().insert(client_addr);
    request.extensions_mut().insert(client_scheme);

    next.run(request).await
}
```

- [x] **Step 4: Enable the `proxy` re-export**

In `crates/yggdrasil-server/src/lib.rs`, uncomment:

```rust
pub use proxy::{ClientAddr, ClientScheme, trust_forwarded_headers};
```

- [x] **Step 5: Run tests, verify they pass**

Run: `cargo test -p yggdrasil-server --test proxy`
Expected: PASS (2 tests).

- [x] **Step 6: Verify fmt/clippy**

Run: `cargo fmt -p yggdrasil-server -- --check && cargo clippy -p yggdrasil-server --all-targets -- -D warnings`
Expected: clean.

- [x] **Step 7: Commit**

```bash
git add crates/yggdrasil-server/src/proxy.rs crates/yggdrasil-server/src/lib.rs crates/yggdrasil-server/tests/proxy.rs
git commit -m "feat(yggdrasil-server): aggiungi middleware trust_forwarded_headers"
```

---

### Task 6: `run()` — bind orchestration per mode

**Files:**
- Modify: `crates/yggdrasil-server/src/serve.rs`
- Modify: `crates/yggdrasil-server/src/lib.rs` (uncomment the `serve` re-export line)
- Test: `crates/yggdrasil-server/tests/serve.rs`

**Interfaces:**
- Consumes: `Config`, `Mode`, `ServerConfigError` (Task 2), `load_tls_config` (Task 3), `redirect_router` (Task 4), `trust_forwarded_headers` (Task 5).
- Produces: `pub async fn run(config: Config, app: axum::Router, shutdown: impl std::future::Future<Output = ()> + Send + 'static) -> Result<(), ServerConfigError>`. Consumed by Task 7 (`main.rs`).

Shutdown design: a single `tokio_util::sync::CancellationToken` is created in `run()`; one spawned task awaits the caller's `shutdown` future once and calls `.cancel()` on it. Every listener derives its own shutdown signal from `token.clone().cancelled()` (an already-fired token still resolves `.cancelled()` immediately for a *new* clone/waiter — this is `tokio-util`'s documented behavior, verified against its 0.7.19 source in this plan's research — so there is no missed-wakeup race regardless of how many listeners subscribe or when). For `direct_tls`, `axum-server`'s own `Handle` (not `CancellationToken` directly) drives its graceful shutdown, bridged by a second small spawned task.

- [x] **Step 1: Write the failing tests**

Create `crates/yggdrasil-server/tests/serve.rs`:

```rust
use axum::{Router, routing::get};
use rcgen::{CertifiedKey, generate_simple_self_signed};
use std::io::Write;
use std::net::{IpAddr, Ipv4Addr};
use std::time::Duration;
use yggdrasil_server::{Config, Mode, run};

fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

fn test_app() -> Router {
    Router::new().route("/ping", get(|| async { "pong" }))
}

fn write_self_signed_cert_and_key() -> (tempfile::TempPath, tempfile::TempPath) {
    let CertifiedKey { cert, signing_key } =
        generate_simple_self_signed(vec!["localhost".to_string()]).unwrap();
    let mut cert_file = tempfile::NamedTempFile::new().unwrap();
    cert_file.write_all(cert.pem().as_bytes()).unwrap();
    let mut key_file = tempfile::NamedTempFile::new().unwrap();
    key_file.write_all(signing_key.serialize_pem().as_bytes()).unwrap();
    (cert_file.into_temp_path(), key_file.into_temp_path())
}

#[tokio::test]
async fn direct_http_serves_the_app_router() {
    let port = free_port();
    let config = Config {
        mode: Mode::DirectHttp,
        bind_addr: IpAddr::V4(Ipv4Addr::LOCALHOST),
        http_port: port,
        domain: None,
    };
    let (shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel();

    let handle = tokio::spawn(run(config, test_app(), async move {
        let _ = shutdown_rx.await;
    }));
    tokio::time::sleep(Duration::from_millis(100)).await;

    let response = reqwest::get(format!("http://127.0.0.1:{port}/ping"))
        .await
        .unwrap();
    assert_eq!(response.text().await.unwrap(), "pong");

    let _ = shutdown_tx.send(());
    tokio::time::timeout(Duration::from_secs(5), handle)
        .await
        .expect("run() did not shut down in time")
        .unwrap()
        .unwrap();
}

#[tokio::test]
async fn direct_tls_serves_https_and_redirects_http() {
    let http_port = free_port();
    let https_port = free_port();
    let (cert_path, key_path) = write_self_signed_cert_and_key();
    let config = Config {
        mode: Mode::DirectTls {
            https_port,
            cert_path: cert_path.to_path_buf(),
            key_path: key_path.to_path_buf(),
        },
        bind_addr: IpAddr::V4(Ipv4Addr::LOCALHOST),
        http_port,
        domain: None,
    };
    let (shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel();

    let handle = tokio::spawn(run(config, test_app(), async move {
        let _ = shutdown_rx.await;
    }));
    tokio::time::sleep(Duration::from_millis(100)).await;

    let https_client = reqwest::Client::builder()
        .tls_danger_accept_invalid_certs(true)
        .build()
        .unwrap();
    let https_response = https_client
        .get(format!("https://127.0.0.1:{https_port}/ping"))
        .send()
        .await
        .unwrap();
    assert_eq!(https_response.text().await.unwrap(), "pong");

    let http_client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();
    let http_response = http_client
        .get(format!("http://127.0.0.1:{http_port}/anything"))
        .header("Host", "localhost")
        .send()
        .await
        .unwrap();
    assert_eq!(http_response.status(), reqwest::StatusCode::MOVED_PERMANENTLY);

    let _ = shutdown_tx.send(());
    tokio::time::timeout(Duration::from_secs(5), handle)
        .await
        .expect("run() did not shut down in time")
        .unwrap()
        .unwrap();
}

#[tokio::test]
async fn direct_tls_fails_cleanly_when_https_port_is_already_taken() {
    let http_port = free_port();
    let https_port = free_port();
    // Occupy the https port before calling run(), forcing a bind failure on
    // that listener while the http listener would otherwise succeed.
    let _blocker = std::net::TcpListener::bind(("127.0.0.1", https_port)).unwrap();
    let (cert_path, key_path) = write_self_signed_cert_and_key();
    let config = Config {
        mode: Mode::DirectTls {
            https_port,
            cert_path: cert_path.to_path_buf(),
            key_path: key_path.to_path_buf(),
        },
        bind_addr: IpAddr::V4(Ipv4Addr::LOCALHOST),
        http_port,
        domain: None,
    };
    let (_shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel::<()>();

    let result = tokio::time::timeout(
        Duration::from_secs(5),
        run(config, test_app(), async move {
            let _ = shutdown_rx.await;
        }),
    )
    .await
    .expect("run() should fail promptly, not hang");

    assert!(result.is_err());
}

#[tokio::test]
async fn behind_proxy_serves_the_app_router_without_redirect() {
    let port = free_port();
    let config = Config {
        mode: Mode::BehindProxy,
        bind_addr: IpAddr::V4(Ipv4Addr::LOCALHOST),
        http_port: port,
        domain: None,
    };
    let (shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel();

    let handle = tokio::spawn(run(config, test_app(), async move {
        let _ = shutdown_rx.await;
    }));
    tokio::time::sleep(Duration::from_millis(100)).await;

    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();
    let response = client
        .get(format!("http://127.0.0.1:{port}/ping"))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), reqwest::StatusCode::OK);
    assert_eq!(response.text().await.unwrap(), "pong");

    let _ = shutdown_tx.send(());
    tokio::time::timeout(Duration::from_secs(5), handle)
        .await
        .expect("run() did not shut down in time")
        .unwrap()
        .unwrap();
}
```

- [x] **Step 2: Run tests, verify they fail**

Run: `cargo test -p yggdrasil-server --test serve`
Expected: FAIL — `run` doesn't exist yet.

- [x] **Step 3: Implement `serve.rs`**

Replace `crates/yggdrasil-server/src/serve.rs` entirely with:

```rust
use crate::config::{Config, Mode, ServerConfigError};
use crate::proxy::trust_forwarded_headers;
use crate::redirect::redirect_router;
use crate::tls::load_tls_config;
use axum::Router;
use axum::middleware;
use std::net::{IpAddr, SocketAddr};
use std::path::Path;
use std::time::Duration;
use tokio::net::TcpListener;
use tokio_util::sync::CancellationToken;

pub async fn run(
    config: Config,
    app: Router,
    shutdown: impl std::future::Future<Output = ()> + Send + 'static,
) -> Result<(), ServerConfigError> {
    let cancel = CancellationToken::new();
    let cancel_for_task = cancel.clone();
    tokio::spawn(async move {
        shutdown.await;
        cancel_for_task.cancel();
    });

    match config.mode {
        Mode::DirectHttp => run_plain(config.bind_addr, config.http_port, app, cancel).await,
        Mode::BehindProxy => {
            let app = app.layer(middleware::from_fn(trust_forwarded_headers));
            run_plain(config.bind_addr, config.http_port, app, cancel).await
        }
        Mode::DirectTls {
            https_port,
            cert_path,
            key_path,
        } => {
            run_direct_tls(
                config.bind_addr,
                config.http_port,
                https_port,
                &cert_path,
                &key_path,
                app,
                cancel,
            )
            .await
        }
    }
}

async fn run_plain(
    bind_addr: IpAddr,
    port: u16,
    app: Router,
    cancel: CancellationToken,
) -> Result<(), ServerConfigError> {
    let addr = SocketAddr::new(bind_addr, port);
    let listener = TcpListener::bind(addr)
        .await
        .map_err(|source| ServerConfigError::Bind { addr, source })?;

    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown(async move { cancel.cancelled().await })
    .await
    .map_err(|source| ServerConfigError::Bind { addr, source })
}

async fn run_direct_tls(
    bind_addr: IpAddr,
    http_port: u16,
    https_port: u16,
    cert_path: &Path,
    key_path: &Path,
    app: Router,
    cancel: CancellationToken,
) -> Result<(), ServerConfigError> {
    let tls_config = load_tls_config(cert_path, key_path).await?;

    let handle = axum_server::Handle::new();
    let handle_for_task = handle.clone();
    let cancel_for_handle = cancel.clone();
    tokio::spawn(async move {
        cancel_for_handle.cancelled().await;
        handle_for_task.graceful_shutdown(Some(Duration::from_secs(10)));
    });

    let https_addr = SocketAddr::new(bind_addr, https_port);
    let http_addr = SocketAddr::new(bind_addr, http_port);

    let https_fut = async {
        axum_server::bind_rustls(https_addr, tls_config)
            .handle(handle)
            .serve(app.into_make_service())
            .await
            .map_err(|source| ServerConfigError::Bind {
                addr: https_addr,
                source,
            })
    };

    let http_fut = async {
        let listener = TcpListener::bind(http_addr)
            .await
            .map_err(|source| ServerConfigError::Bind {
                addr: http_addr,
                source,
            })?;
        axum::serve(listener, redirect_router().into_make_service())
            .with_graceful_shutdown(async move { cancel.cancelled().await })
            .await
            .map_err(|source| ServerConfigError::Bind {
                addr: http_addr,
                source,
            })
    };

    let (https_result, http_result) = tokio::try_join!(https_fut, http_fut)?;
    let _ = (https_result, http_result);
    Ok(())
}
```

Note on `direct_tls_fails_cleanly_when_https_port_is_already_taken`: `tokio::try_join!` polls both `https_fut` and `http_fut` concurrently; the moment either resolves to `Err`, `try_join!` returns that error immediately and drops the other (still-pending) future in place — since neither is a detached `tokio::spawn`ed task, dropping it releases its listener/connection state, so no orphaned listener survives the failed `run()` call.

- [x] **Step 4: Enable the `serve` re-export**

In `crates/yggdrasil-server/src/lib.rs`, uncomment:

```rust
pub use serve::run;
```

- [x] **Step 5: Run tests, verify they pass**

Run: `cargo test -p yggdrasil-server --test serve`
Expected: PASS (4 tests).

- [x] **Step 6: Verify fmt/clippy**

Run: `cargo fmt -p yggdrasil-server -- --check && cargo clippy -p yggdrasil-server --all-targets -- -D warnings`
Expected: clean.

- [x] **Step 7: Commit**

```bash
git add crates/yggdrasil-server/src/serve.rs crates/yggdrasil-server/src/lib.rs crates/yggdrasil-server/tests/serve.rs
git commit -m "feat(yggdrasil-server): aggiungi run() (bind per modalità, redirect, shutdown condiviso)"
```

---

### Task 7: `main.rs` wiring, crate docs, final workspace verification

**Files:**
- Modify: `crates/yggdrasil-server/src/main.rs`
- Modify: `crates/yggdrasil-server/src/lib.rs` (add crate-level doc comment)
- Modify: `docs/progress/STATE.md`
- Modify: `docs/progress/JOURNAL.md`

**Interfaces:**
- Consumes: everything produced by Tasks 1-6.
- Produces: a working `yggdrasil` binary that loads `config.toml`, builds a placeholder `Router`, and calls `run()` until `Ctrl+C`.

- [x] **Step 1: Write `main.rs`**

Replace `crates/yggdrasil-server/src/main.rs` entirely with:

```rust
use axum::{Router, routing::get};
use std::path::PathBuf;
use yggdrasil_server::{load_config, run};

fn config_path_from_args() -> PathBuf {
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--config" {
            if let Some(path) = args.next() {
                return PathBuf::from(path);
            }
        }
    }
    PathBuf::from("/etc/yggdrasil/config.toml")
}

fn placeholder_app() -> Router {
    // Nessuna rotta applicativa reale: il routing per-tenant e l'integrazione
    // con yggdrasil-acl/yggdrasil-db arrivano in un pezzo successivo (vedi
    // docs/superpowers/specs/2026-09-26-yggdrasil-server-http-tls-design.md,
    // sezione "Fuori scope").
    Router::new().route("/healthz", get(|| async { "ok" }))
}

#[tokio::main]
async fn main() {
    let config_path = config_path_from_args();

    let config = match load_config(&config_path) {
        Ok(config) => config,
        Err(error) => {
            eprintln!("errore di configurazione ({}): {error}", config_path.display());
            std::process::exit(1);
        }
    };

    let shutdown = async {
        let _ = tokio::signal::ctrl_c().await;
    };

    if let Err(error) = run(config, placeholder_app(), shutdown).await {
        eprintln!("errore del server: {error}");
        std::process::exit(1);
    }
}
```

No `unwrap()`/`panic!()`/`.expect()` anywhere in this file, consistent with the Global Constraints (this is real production entrypoint code, not a test fixture).

- [x] **Step 2: Add the crate-level doc comment**

In `crates/yggdrasil-server/src/lib.rs`, replace the existing `//!` header (from Task 1) with:

```rust
//! Layer di avvio HTTP/TLS di `yggdrasil-server` — vedi
//! `docs/superpowers/specs/2026-09-26-yggdrasil-server-http-tls-design.md`.
//!
//! Carica `config.toml` ([`load_config`]), valida cert/key TLS quando
//! richiesti ([`load_tls_config`]), e avvia i listener giusti per la
//! modalità configurata ([`run`]): `direct_http` (un solo listener in
//! chiaro), `direct_tls` (HTTPS con l'app reale + HTTP che risponde solo con
//! un redirect 301, [`redirect_router`]), `behind_proxy` (un solo listener
//! in chiaro che si fida di `X-Forwarded-For`/`X-Forwarded-Proto` tramite
//! [`trust_forwarded_headers`], con fallback sul peer address reale quando
//! quegli header sono assenti).
//!
//! Non contiene ancora nessuna rotta applicativa reale, nessuna estrazione
//! del tenant dal path, e nessuna integrazione con `yggdrasil-acl`/
//! `yggdrasil-db`/`yggdrasil-asterisk-supervisor`: `run()` accetta un
//! `axum::Router` costruito dal chiamante e lo tratta come contenuto opaco —
//! tutti pezzi di lavoro successivi (vedi la sezione "Fuori scope" della
//! spec).

mod config;
mod proxy;
mod redirect;
mod serve;
mod tls;

pub use config::{Config, Mode, ServerConfigError, load_config};
pub use proxy::{ClientAddr, ClientScheme, trust_forwarded_headers};
pub use redirect::redirect_router;
pub use serve::run;
pub use tls::load_tls_config;
```

- [x] **Step 3: Verify the crate and the whole workspace**

Run: `cargo build --workspace`
Expected: success.

Run: `cargo test -p yggdrasil-server -- --test-threads=1`
Expected: PASS. Count the total: 8 (config) + 3 (tls) + 1 (redirect) + 2 (proxy) + 4 (serve) = 18 tests.

Run: `cargo fmt --check` (whole workspace) `&& cargo clippy --workspace --all-targets -- -D warnings`
Expected: clean.

Run: `cargo test --workspace -- --test-threads=1`
Expected: success — this must include the 101 pre-existing tests (47 yggdrasil-acl + 31 yggdrasil-db + 12 yggdrasil-asterisk-supervisor + 6 yggdrasil-updater + 5 yggdrasil-ari) plus this plan's 18, for 119 total. Copy the real number from the command's own output into the STATE.md/JOURNAL.md updates in Step 4 — do not use this plan's arithmetic if the real run disagrees with it.

- [x] **Step 4: Update progress tracking**

Read `docs/progress/STATE.md` and `docs/progress/JOURNAL.md` in full first, to match their existing style and structure.

In `docs/progress/STATE.md`, add a "Completato" entry for `yggdrasil-server` (HTTP/TLS layer) alongside the existing crate entries, with the real test count from Step 3, and move "PROSSIMA AZIONE CONCRETA" to the next piece of work: tenant-from-path extraction and Mongo resolution (the piece explicitly deferred by this plan's spec).

In `docs/progress/JOURNAL.md`, add an entry (today's date) summarizing: what was built (config loading, TLS validation, three serving modes, redirect, proxy-header trust), the real test count, and the risks/limits explicitly deferred (`tenant_routing = "domain"` reserved-but-unimplemented, no ACME, no real application routes yet).

```bash
git add crates/yggdrasil-server/src/main.rs crates/yggdrasil-server/src/lib.rs docs/progress/STATE.md docs/progress/JOURNAL.md
git commit -m "feat(yggdrasil-server): wiring main.rs, doc di crate, aggiorna tracciamento progresso"
```

---

## Self-Review Notes

**Spec coverage:** every section of the spec has a task — config format/parsing (Task 2), TLS validation (Task 3), redirect (Task 4), proxy trust (Task 5), bind/shutdown per mode (Task 6), CLI wiring + docs (Task 7). The reserved `tenant_routing = "domain"` value is rejected, not implemented, exactly as the spec requires.

**Type consistency check:** `Config`/`Mode` as defined in Task 2 are the exact same types constructed and matched on in Task 6's tests and implementation; `ServerConfigError` variants introduced across Tasks 2, 3, and 6 (`Io`, `TomlParse`, `PortConflict`, `TenantRoutingNotImplemented`, `TlsLoad`, `Bind`) are all declared once, in Task 2, so no later task redefines or renames one.

**Review Focus:** all five items above are pinned by a test in the task that owns the relevant code (Tasks 2, 2, 2, 6, 5 respectively) — none were left as a gap.
