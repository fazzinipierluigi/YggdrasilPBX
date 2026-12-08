# Asterisk Lifecycle Implementation Plan (yggdrasil-updater / yggdrasil-ari / yggdrasil-asterisk-supervisor)

> **Chiuso.** Pezzo completato e unito in `develop` (vedi `docs/progress/JOURNAL.md`); le caselle sono state spuntate a posteriori il 2026-12-08, perché all'epoca il piano non si spuntava.

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Implementare tre crate correlati: `yggdrasil-updater` (primitiva download/verify/install versionato, riusabile), `yggdrasil-ari` (client REST minimo verso Asterisk ARI, solo health check), `yggdrasil-asterisk-supervisor` (orchestrazione: installazione, configurazione minima, avvio, supervisione con restart e backoff).

**Architecture:** `yggdrasil-updater` e `yggdrasil-ari` sono indipendenti tra loro. `yggdrasil-asterisk-supervisor` dipende da entrambi. Ogni crate è testato senza bisogno di un vero Asterisk: `yggdrasil-updater` con un server HTTP locale che serve un tarball firmato al volo con `zipsign-api` (nessun fixture binario committato), `yggdrasil-ari` con un server Axum locale che simula le risposte ARI, `yggdrasil-asterisk-supervisor` con un binario "fake asterisk" di test (un `[[bin]]` del crate stesso) che simula il processo reale.

**Tech Stack:** Rust edition 2024, `reqwest` (client HTTP, feature `stream`), `zipsign-api` (verifica/firma ed25519 di archivi `.tar.gz`, feature `verify-tar` in produzione + `sign-tar` nei test), `tar`+`flate2` (estrazione/costruzione archivi), `tokio` (runtime asincrono, processo, segnali, tempo), `axum` (server di test locali), `thiserror`.

**Spec:** `docs/superpowers/specs/2026-09-26-asterisk-lifecycle-design.md`

## Global Constraints

- Edizione Rust 2024, licenza MIT, nessun supporto macOS — solo Linux.
- Nessun `unwrap()`/`panic!()` su errori di rete/I/O/processo nel codice di libreria (`src/`, esclusi i `[[bin]]` di test) — sempre propagati come l'errore del crate (`UpdaterError`/`AriError`/`SupervisorError`).
- **Nessuna riga `Co-Authored-By`, nessun riferimento a Claude/Anthropic, in nessun messaggio di commit** — regola esplicita dell'utente per l'intero repository.
- Ogni task termina con `cargo test -p <crate>` verde, `cargo fmt -p <crate> -- --check` pulito, `cargo clippy -p <crate> --all-targets -- -D warnings` pulito, PRIMA del commit.
- Il download/verify/estrazione in `yggdrasil-updater` non deve mai lasciare uno stato parziale visibile in `<root>/versions/<component>/<version>/`: file temporanei sempre su nomi `.{...}.tmp` nella stessa directory, `rename()` atomico solo a operazione completata con successo.
- Nessun test di questo piano richiede un binario Asterisk reale — tutti usano server/processi fittizi locali, per il vincolo di fattibilità dichiarato nello spec (nessuna release Asterisk pubblicata ancora, ADR-0001/`asterisk-build/` non esiste).

---

## File Structure

```
Cargo.toml                                        # workspace.dependencies estese (Task 1)
crates/yggdrasil-acl/Cargo.toml                   # axum migrato a workspace dep (Task 1)
crates/yggdrasil-updater/
├── Cargo.toml                                    # dipendenze (Task 1)
├── src/
│   ├── lib.rs                                    # moduli + re-export (Task 1, completato Task 12)
│   ├── error.rs                                  # UpdaterError (Task 2)
│   └── install.rs                                # VersionedInstall/InstalledVersion/current_version (Task 2-3)/install_from_url (Task 4)
└── tests/
    └── install.rs                                # test integrazione con server HTTP locale (Task 3-4)
crates/yggdrasil-ari/
├── Cargo.toml                                    # dipendenze (Task 5)
├── src/
│   ├── lib.rs                                    # moduli + re-export (Task 5, completato Task 12)
│   ├── error.rs                                  # AriError (Task 5)
│   └── client.rs                                 # AriClient, AsteriskInfo (Task 5-6)
└── tests/
    └── client.rs                                 # test con server Axum locale (Task 6)
crates/yggdrasil-asterisk-supervisor/
├── Cargo.toml                                    # dipendenze (Task 7)
├── src/
│   ├── lib.rs                                    # moduli + re-export (Task 7, completato Task 12)
│   ├── error.rs                                  # SupervisorError (Task 7)
│   ├── config.rs                                 # SupervisorConfig, BackoffConfig (Task 7)
│   ├── install.rs                                # ensure_installed (Task 8)
│   ├── asterisk_config.rs                        # generate_minimal_config (Task 9)
│   ├── supervisor.rs                             # run() (Task 11)
│   └── bin/
│       └── fake_asterisk.rs                      # binario di test (Task 11)
└── tests/
    ├── install.rs                                # test ensure_installed (Task 8)
    ├── asterisk_config.rs                        # test generate_minimal_config (Task 9)
    └── lifecycle.rs                               # test end-to-end con fake_asterisk (Task 11)
```

---

### Task 1: Estendi workspace.dependencies + scaffold dei tre crate

**Files:**
- Modify: `Cargo.toml` (root)
- Modify: `crates/yggdrasil-acl/Cargo.toml`
- Modify: `crates/yggdrasil-updater/Cargo.toml`, `crates/yggdrasil-updater/src/lib.rs`
- Modify: `crates/yggdrasil-ari/Cargo.toml`, `crates/yggdrasil-ari/src/lib.rs`
- Modify: `crates/yggdrasil-asterisk-supervisor/Cargo.toml`, `crates/yggdrasil-asterisk-supervisor/src/lib.rs`

**Interfaces:**
- Produces: `[workspace.dependencies]` per `axum`, `reqwest`, `tar`, `flate2`, `zipsign-api`, `tokio` (solo versione, ogni crate consumer sceglie le proprie feature).

Questo task chiude anche un item di backlog lasciato dalla review finale di `yggdrasil-acl` ("centralizzare `axum` prima che un secondo crate lo duplichi") — questi tre crate sono quel caso.

- [x] **Step 1: Verifica la versione corrente di `axum` in `crates/yggdrasil-acl/Cargo.toml`**

Run: `grep axum crates/yggdrasil-acl/Cargo.toml`
Annota la versione esatta (es. `0.8.9`) — servirà per popolare `[workspace.dependencies]` con lo stesso valore, senza bump involontari.

- [x] **Step 2: Aggiungi le nuove dipendenze condivise alla root `Cargo.toml`**

Nel blocco `[workspace.dependencies]` già esistente (contiene già `mongodb`, `serde`, `thiserror`, `futures`), aggiungi (usa la versione annotata allo Step 1 al posto di quella indicativa qui sotto per `axum`):

```toml
axum = "0.8"
reqwest = "0.13"
tar = "0.4"
flate2 = "1"
zipsign-api = "0.2"
tokio = "1"
```

- [x] **Step 3: Migra `crates/yggdrasil-acl/Cargo.toml` alla dipendenza di workspace per `axum`**

Sostituisci la riga `axum = "0.8.9"` (o versione simile) con:

```toml
axum = { workspace = true }
```

Non toccare nient'altro nel file (in particolare non toccare le `[dev-dependencies]`, che restano come sono).

- [x] **Step 4: Verifica che `yggdrasil-acl` compili ancora e i suoi test passino**

Run: `cargo test -p yggdrasil-acl`
Expected: PASS, stesso numero di test di prima (47).

- [x] **Step 5: Scaffold `crates/yggdrasil-updater/Cargo.toml`**

```toml
[package]
name = "yggdrasil-updater"
version = "0.1.0"
edition.workspace = true
license.workspace = true
publish.workspace = true

[dependencies]
reqwest = { workspace = true, features = ["stream"] }
zipsign-api = { workspace = true, features = ["verify-tar"] }
tar = { workspace = true }
flate2 = { workspace = true }
thiserror = { workspace = true }
futures = { workspace = true }

[dev-dependencies]
tokio = { workspace = true, features = ["macros", "rt-multi-thread", "fs"] }
axum = { workspace = true }
zipsign-api = { workspace = true, features = ["verify-tar", "sign-tar"] }
```

Nota: `zipsign-api` compare sia in `[dependencies]` (solo `verify-tar`, quello che serve in produzione) sia in `[dev-dependencies]` con `sign-tar` aggiunto (serve solo nei test, per firmare al volo il fixture) — Cargo unisce le feature quando lo stesso crate è dichiarato in entrambe le sezioni, quindi in fase di test sono attive entrambe, in produzione solo `verify-tar`.

- [x] **Step 6: Crea `crates/yggdrasil-updater/src/lib.rs` minimo**

```rust
//! Primitiva riusabile di download, verifica firma e installazione versionata —
//! vedi `docs/superpowers/specs/2026-09-26-asterisk-lifecycle-design.md`.
```

- [x] **Step 7: Scaffold `crates/yggdrasil-ari/Cargo.toml`**

```toml
[package]
name = "yggdrasil-ari"
version = "0.1.0"
edition.workspace = true
license.workspace = true
publish.workspace = true

[dependencies]
reqwest = { workspace = true, features = ["json"] }
serde = { workspace = true }
thiserror = { workspace = true }

[dev-dependencies]
tokio = { workspace = true, features = ["macros", "rt-multi-thread"] }
axum = { workspace = true }
```

- [x] **Step 8: Crea `crates/yggdrasil-ari/src/lib.rs` minimo**

```rust
//! Client REST minimo verso Asterisk ARI (solo health check) —
//! vedi `docs/superpowers/specs/2026-09-26-asterisk-lifecycle-design.md`.
```

- [x] **Step 9: Scaffold `crates/yggdrasil-asterisk-supervisor/Cargo.toml`**

```toml
[package]
name = "yggdrasil-asterisk-supervisor"
version = "0.1.0"
edition.workspace = true
license.workspace = true
publish.workspace = true

[dependencies]
yggdrasil-updater = { path = "../yggdrasil-updater" }
yggdrasil-ari = { path = "../yggdrasil-ari" }
zipsign-api = { workspace = true }
thiserror = { workspace = true }
tokio = { workspace = true, features = ["process", "time", "signal", "rt-multi-thread", "macros", "fs", "io-util"] }
axum = { workspace = true }
base64 = "0.22"
serde_json = "1"

[dev-dependencies]
reqwest = { workspace = true, features = ["json"] }
```

Nota: `axum`, `base64`, `serde_json` sono dipendenze NORMALI (non dev) di questo crate, non della sola libreria — servono al binario di test `src/bin/fake_asterisk.rs` (Task 11), che fa parte dello stesso package Cargo e quindi condivide le `[dependencies]` del crate (Cargo non permette dipendenze scoped al singolo `[[bin]]` senza una feature dedicata, e non ne serve una qui).

- [x] **Step 10: Crea `crates/yggdrasil-asterisk-supervisor/src/lib.rs` minimo**

```rust
//! Orchestrazione del ciclo di vita di Asterisk come sottoprocesso —
//! vedi `docs/superpowers/specs/2026-09-26-asterisk-lifecycle-design.md`.
```

- [x] **Step 11: Verifica che l'intero workspace compili**

Run: `cargo build --workspace`
Expected: successo.

- [x] **Step 12: Commit**

```bash
cd /home/gigi/Scrivania/Projects/YggdrasilPBX
git add Cargo.toml Cargo.lock crates/yggdrasil-acl/Cargo.toml crates/yggdrasil-updater/Cargo.toml crates/yggdrasil-updater/src/lib.rs crates/yggdrasil-ari/Cargo.toml crates/yggdrasil-ari/src/lib.rs crates/yggdrasil-asterisk-supervisor/Cargo.toml crates/yggdrasil-asterisk-supervisor/src/lib.rs
git commit -m "chore: estendi workspace.dependencies, scaffold updater/ari/asterisk-supervisor"
```

---

### Task 2: `UpdaterError` + tipi (`VersionedInstall`, `InstalledVersion`)

**Files:**
- Create: `crates/yggdrasil-updater/src/error.rs`
- Modify: `crates/yggdrasil-updater/src/install.rs` (crea con solo i tipi, la logica arriva Task 3-4)
- Modify: `crates/yggdrasil-updater/src/lib.rs`

**Interfaces:**
- Produces: `pub enum UpdaterError`, `pub struct VersionedInstall { pub component: String, pub version: String, pub root: PathBuf }`, `pub struct InstalledVersion { pub path: PathBuf, pub current_symlink: PathBuf }`.

- [x] **Step 1: Scrivi il test**

Crea `crates/yggdrasil-updater/src/error.rs`:

```rust
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signature_invalid_message_is_stable() {
        // Costruito solo per verificare che il messaggio Display esista ed abbia
        // il testo atteso; il vero VerifyTarError arriva popolato dal Task 4.
        let err = UpdaterError::Io(std::io::Error::new(std::io::ErrorKind::Other, "boom"));
        assert_eq!(err.to_string(), "errore di I/O: boom");
    }
}
```

- [x] **Step 2: Esegui i test, verifica il fallimento**

Run: `cargo test -p yggdrasil-updater error::tests`
Expected: FAIL — `UpdaterError` non esiste.

- [x] **Step 3: Implementa `UpdaterError`**

Aggiungi in cima a `crates/yggdrasil-updater/src/error.rs`:

```rust
use thiserror::Error;

#[derive(Debug, Error)]
pub enum UpdaterError {
    #[error("errore di rete durante il download: {0}")]
    Http(#[from] reqwest::Error),

    #[error("errore di I/O: {0}")]
    Io(#[from] std::io::Error),

    #[error("verifica della firma fallita: {0}")]
    SignatureInvalid(#[from] zipsign_api::verify::tar::VerifyTarError),
}
```

- [x] **Step 4: Crea `crates/yggdrasil-updater/src/install.rs` con i soli tipi**

```rust
use std::path::PathBuf;

pub struct VersionedInstall {
    pub component: String,
    pub version: String,
    pub root: PathBuf,
}

pub struct InstalledVersion {
    pub path: PathBuf,
    pub current_symlink: PathBuf,
}
```

- [x] **Step 5: Aggiorna `crates/yggdrasil-updater/src/lib.rs`**

```rust
//! Primitiva riusabile di download, verifica firma e installazione versionata —
//! vedi `docs/superpowers/specs/2026-09-26-asterisk-lifecycle-design.md`.

mod error;
mod install;

pub use error::UpdaterError;
pub use install::{InstalledVersion, VersionedInstall};
```

- [x] **Step 6: Esegui i test, verifica il successo**

Run: `cargo test -p yggdrasil-updater`
Expected: PASS (1 test).

- [x] **Step 7: Verifica fmt/clippy**

Run: `cargo fmt -p yggdrasil-updater -- --check && cargo clippy -p yggdrasil-updater --all-targets -- -D warnings`
Expected: puliti.

- [x] **Step 8: Commit**

```bash
cd /home/gigi/Scrivania/Projects/YggdrasilPBX
git add crates/yggdrasil-updater/src/error.rs crates/yggdrasil-updater/src/install.rs crates/yggdrasil-updater/src/lib.rs
git commit -m "feat(yggdrasil-updater): aggiungi UpdaterError, VersionedInstall, InstalledVersion"
```

---

### Task 3: `current_version()`

**Files:**
- Modify: `crates/yggdrasil-updater/src/install.rs`
- Create: `crates/yggdrasil-updater/tests/install.rs`
- Modify: `crates/yggdrasil-updater/src/lib.rs`

**Interfaces:**
- Consumes: `UpdaterError` (Task 2).
- Produces: `pub fn current_version(root: &Path, component: &str) -> Result<Option<PathBuf>, UpdaterError>`. Usata da Task 4 e da `yggdrasil-asterisk-supervisor` (Task 8).

Logica pura sul filesystem, nessuna rete: veloce da testare, nessun server locale necessario.

- [x] **Step 1: Scrivi il test**

Crea `crates/yggdrasil-updater/tests/install.rs`:

```rust
use std::os::unix::fs::symlink;
use yggdrasil_updater::current_version;

#[test]
fn current_version_is_none_when_symlink_absent() {
    let tmp = tempfile::tempdir().unwrap();

    let result = current_version(tmp.path(), "asterisk").unwrap();

    assert!(result.is_none());
}

#[test]
fn current_version_resolves_the_symlink_target() {
    let tmp = tempfile::tempdir().unwrap();
    let component_dir = tmp.path().join("versions").join("asterisk");
    std::fs::create_dir_all(&component_dir).unwrap();
    let target = component_dir.join("22.0.1");
    std::fs::create_dir_all(&target).unwrap();
    symlink(&target, component_dir.join("current")).unwrap();

    let result = current_version(tmp.path(), "asterisk").unwrap();

    assert_eq!(result, Some(target));
}
```

Aggiungi `tempfile` come dev-dependency:

```bash
cd /home/gigi/Scrivania/Projects/YggdrasilPBX
cargo add tempfile --package yggdrasil-updater --dev
```

- [x] **Step 2: Esegui i test, verifica il fallimento**

Run: `cargo test -p yggdrasil-updater --test install`
Expected: FAIL — `current_version` non esiste.

- [x] **Step 3: Implementa `current_version`**

Aggiungi a `crates/yggdrasil-updater/src/install.rs` (dopo i tipi già presenti):

```rust
use crate::error::UpdaterError;
use std::path::Path;

fn component_dir(root: &Path, component: &str) -> PathBuf {
    root.join("versions").join(component)
}

pub fn current_version(root: &Path, component: &str) -> Result<Option<PathBuf>, UpdaterError> {
    let symlink_path = component_dir(root, component).join("current");
    match std::fs::read_link(&symlink_path) {
        Ok(target) => {
            let resolved = if target.is_absolute() {
                target
            } else {
                symlink_path.parent().unwrap().join(target)
            };
            Ok(Some(resolved))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(UpdaterError::Io(e)),
    }
}
```

Aggiorna `crates/yggdrasil-updater/src/lib.rs`:

```rust
mod error;
mod install;

pub use error::UpdaterError;
pub use install::{current_version, InstalledVersion, VersionedInstall};
```

- [x] **Step 4: Esegui i test, verifica il successo**

Run: `cargo test -p yggdrasil-updater --test install`
Expected: PASS (2 test).

- [x] **Step 5: Verifica fmt/clippy**

Run: `cargo fmt -p yggdrasil-updater -- --check && cargo clippy -p yggdrasil-updater --all-targets -- -D warnings`
Expected: puliti.

- [x] **Step 6: Commit**

```bash
cd /home/gigi/Scrivania/Projects/YggdrasilPBX
git add crates/yggdrasil-updater/src/install.rs crates/yggdrasil-updater/src/lib.rs crates/yggdrasil-updater/tests/install.rs crates/yggdrasil-updater/Cargo.toml Cargo.lock
git commit -m "feat(yggdrasil-updater): aggiungi current_version"
```

---

### Task 4: `install_from_url`

**Files:**
- Modify: `crates/yggdrasil-updater/src/install.rs`
- Modify: `crates/yggdrasil-updater/tests/install.rs`

**Interfaces:**
- Consumes: `UpdaterError`, `VersionedInstall`, `InstalledVersion`, `current_version` (Task 2-3).
- Produces: `pub async fn install_from_url(client: &reqwest::Client, download_url: &str, public_keys: &[zipsign_api::VerifyingKey], target: VersionedInstall) -> Result<InstalledVersion, UpdaterError>`. Usata da `yggdrasil-asterisk-supervisor` (Task 8).

- [x] **Step 1: Scrivi i test**

Aggiungi a `crates/yggdrasil-updater/tests/install.rs` (in cima al file, prima dei test già presenti):

```rust
use axum::{routing::get, Router};
use std::io::{Cursor, Write};
use tokio::net::TcpListener;
use yggdrasil_updater::{install_from_url, VersionedInstall};
use zipsign_api::SigningKey;

fn build_signed_tarball(signing_key: &SigningKey) -> Vec<u8> {
    // 1. costruisci un .tar.gz originale in memoria, con un unico file "marker.txt"
    let mut original_gz = Vec::new();
    {
        let encoder = flate2::write::GzEncoder::new(&mut original_gz, flate2::Compression::default());
        let mut builder = tar::Builder::new(encoder);
        let content = b"contenuto di prova";
        let mut header = tar::Header::new_gnu();
        header.set_size(content.len() as u64);
        header.set_cksum();
        builder.append_data(&mut header, "marker.txt", &content[..]).unwrap();
        builder.into_inner().unwrap().finish().unwrap();
    }

    // 2. firma il .tar.gz con zipsign-api (feature sign-tar)
    let mut signed = Vec::new();
    zipsign_api::sign::tar::copy_and_sign_tar(
        &mut Cursor::new(original_gz),
        &mut Cursor::new(&mut signed),
        &[signing_key.clone()],
        None,
    )
    .unwrap();
    signed
}

async fn start_artifact_server(body: Vec<u8>) -> String {
    let app = Router::new().route(
        "/artifact.tar.gz",
        get(move || {
            let body = body.clone();
            async move { body }
        }),
    );
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    format!("http://{addr}/artifact.tar.gz")
}

fn test_signing_key() -> SigningKey {
    SigningKey::from_bytes(&[7u8; 32])
}

#[tokio::test]
async fn install_from_url_downloads_verifies_and_installs() {
    let signing_key = test_signing_key();
    let body = build_signed_tarball(&signing_key);
    let url = start_artifact_server(body).await;
    let tmp = tempfile::tempdir().unwrap();
    let client = reqwest::Client::new();

    let installed = install_from_url(
        &client,
        &url,
        &[signing_key.verifying_key()],
        VersionedInstall {
            component: "asterisk".to_string(),
            version: "22.0.1".to_string(),
            root: tmp.path().to_path_buf(),
        },
    )
    .await
    .unwrap();

    assert!(installed.path.join("marker.txt").is_file());
    assert_eq!(
        std::fs::canonicalize(&installed.current_symlink).unwrap(),
        std::fs::canonicalize(&installed.path).unwrap()
    );
}

#[tokio::test]
async fn install_from_url_is_idempotent_on_second_call() {
    let signing_key = test_signing_key();
    let body = build_signed_tarball(&signing_key);
    let url = start_artifact_server(body).await;
    let tmp = tempfile::tempdir().unwrap();
    let client = reqwest::Client::new();
    let target = || VersionedInstall {
        component: "asterisk".to_string(),
        version: "22.0.1".to_string(),
        root: tmp.path().to_path_buf(),
    };

    install_from_url(&client, &url, &[signing_key.verifying_key()], target())
        .await
        .unwrap();
    let second = install_from_url(&client, &url, &[signing_key.verifying_key()], target())
        .await
        .unwrap();

    assert!(second.path.join("marker.txt").is_file());
}

#[tokio::test]
async fn install_from_url_rejects_wrong_signing_key() {
    let signing_key = test_signing_key();
    let wrong_key = SigningKey::from_bytes(&[9u8; 32]);
    let body = build_signed_tarball(&signing_key);
    let url = start_artifact_server(body).await;
    let tmp = tempfile::tempdir().unwrap();
    let client = reqwest::Client::new();

    let result = install_from_url(
        &client,
        &url,
        &[wrong_key.verifying_key()],
        VersionedInstall {
            component: "asterisk".to_string(),
            version: "22.0.1".to_string(),
            root: tmp.path().to_path_buf(),
        },
    )
    .await;

    assert!(matches!(result, Err(yggdrasil_updater::UpdaterError::SignatureInvalid(_))));
    assert!(!tmp
        .path()
        .join("versions")
        .join("asterisk")
        .join("22.0.1")
        .exists());
}
```

- [x] **Step 2: Esegui i test, verifica il fallimento**

Run: `cargo test -p yggdrasil-updater --test install`
Expected: FAIL — `install_from_url` non esiste.

- [x] **Step 3: Implementa `install_from_url`**

Aggiungi a `crates/yggdrasil-updater/src/install.rs`:

```rust
use futures::StreamExt;
use zipsign_api::verify::tar::verify_tar;
use zipsign_api::VerifyingKey;

pub async fn install_from_url(
    client: &reqwest::Client,
    download_url: &str,
    public_keys: &[VerifyingKey],
    target: VersionedInstall,
) -> Result<InstalledVersion, UpdaterError> {
    let comp_dir = component_dir(&target.root, &target.component);
    let final_dir = comp_dir.join(&target.version);
    let current_symlink = comp_dir.join("current");

    if final_dir.is_dir() {
        repoint_symlink(&current_symlink, &final_dir)?;
        return Ok(InstalledVersion {
            path: final_dir,
            current_symlink,
        });
    }

    std::fs::create_dir_all(&comp_dir)?;

    let tmp_download = comp_dir.join(format!(".download-{}.tar.gz.tmp", target.version));
    download_to_file(client, download_url, &tmp_download).await?;

    {
        let mut file = std::fs::File::open(&tmp_download)?;
        if let Err(e) = verify_tar(&mut file, public_keys, None) {
            drop(file);
            let _ = std::fs::remove_file(&tmp_download);
            return Err(UpdaterError::SignatureInvalid(e));
        }
    }

    let tmp_extract = comp_dir.join(format!(".extract-{}.tmp", target.version));
    if tmp_extract.exists() {
        std::fs::remove_dir_all(&tmp_extract)?;
    }
    std::fs::create_dir_all(&tmp_extract)?;
    {
        let file = std::fs::File::open(&tmp_download)?;
        let gz = flate2::read::GzDecoder::new(file);
        let mut archive = tar::Archive::new(gz);
        archive.unpack(&tmp_extract)?;
    }
    std::fs::remove_file(&tmp_download)?;
    std::fs::rename(&tmp_extract, &final_dir)?;

    repoint_symlink(&current_symlink, &final_dir)?;

    Ok(InstalledVersion {
        path: final_dir,
        current_symlink,
    })
}

fn repoint_symlink(symlink_path: &Path, target: &Path) -> Result<(), UpdaterError> {
    let tmp_symlink = symlink_path.with_file_name(format!(
        ".{}.tmp-symlink",
        symlink_path.file_name().unwrap().to_string_lossy()
    ));
    if std::fs::symlink_metadata(&tmp_symlink).is_ok() {
        std::fs::remove_file(&tmp_symlink)?;
    }
    std::os::unix::fs::symlink(target, &tmp_symlink)?;
    std::fs::rename(&tmp_symlink, symlink_path)?;
    Ok(())
}

async fn download_to_file(
    client: &reqwest::Client,
    url: &str,
    dest: &Path,
) -> Result<(), UpdaterError> {
    let response = client.get(url).send().await?.error_for_status()?;
    let mut stream = response.bytes_stream();
    let mut file = tokio::fs::File::create(dest).await?;
    use tokio::io::AsyncWriteExt;
    while let Some(chunk) = stream.next().await {
        let chunk = chunk?;
        file.write_all(&chunk).await?;
    }
    file.flush().await?;
    Ok(())
}
```

- [x] **Step 4: Esegui i test, verifica il successo**

Run: `cargo test -p yggdrasil-updater --test install`
Expected: PASS (5 test: i 2 di `current_version` più i 3 nuovi).

- [x] **Step 5: Verifica fmt/clippy**

Run: `cargo fmt -p yggdrasil-updater -- --check && cargo clippy -p yggdrasil-updater --all-targets -- -D warnings`
Expected: puliti.

- [x] **Step 6: Commit**

```bash
cd /home/gigi/Scrivania/Projects/YggdrasilPBX
git add crates/yggdrasil-updater/src/install.rs crates/yggdrasil-updater/tests/install.rs
git commit -m "feat(yggdrasil-updater): aggiungi install_from_url (download, verifica firma, installazione versionata)"
```

---

### Task 5: `yggdrasil-ari` — `AriError`, `AsteriskInfo`, `AriClient::new`

**Files:**
- Create: `crates/yggdrasil-ari/src/error.rs`
- Create: `crates/yggdrasil-ari/src/client.rs`
- Modify: `crates/yggdrasil-ari/src/lib.rs`

**Interfaces:**
- Produces: `pub enum AriError`, `pub struct AsteriskInfo`, `pub struct AriClient` con `pub fn new(base_url: impl Into<String>, username: impl Into<String>, password: impl Into<String>) -> Self`. `ping()` arriva Task 6.

- [x] **Step 1: Scrivi il test**

Crea `crates/yggdrasil-ari/src/error.rs`:

```rust
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unauthorized_has_fixed_message() {
        let err = AriError::Unauthorized;
        assert_eq!(err.to_string(), "credenziali ARI non valide");
    }

    #[test]
    fn unexpected_status_message_includes_code() {
        let err = AriError::UnexpectedStatus(503);
        assert_eq!(err.to_string(), "risposta ARI inattesa: HTTP 503");
    }
}
```

- [x] **Step 2: Esegui i test, verifica il fallimento**

Run: `cargo test -p yggdrasil-ari error::tests`
Expected: FAIL — `AriError` non esiste.

- [x] **Step 3: Implementa `AriError`**

Aggiungi in cima a `crates/yggdrasil-ari/src/error.rs`:

```rust
use thiserror::Error;

#[derive(Debug, Error)]
pub enum AriError {
    #[error("errore HTTP verso ARI: {0}")]
    Http(#[from] reqwest::Error),

    #[error("credenziali ARI non valide")]
    Unauthorized,

    #[error("risposta ARI inattesa: HTTP {0}")]
    UnexpectedStatus(u16),
}
```

- [x] **Step 4: Crea `crates/yggdrasil-ari/src/client.rs`**

```rust
use serde::Deserialize;

#[derive(Debug, Deserialize)]
pub struct AsteriskInfo {
    pub build: BuildInfo,
}

#[derive(Debug, Deserialize)]
pub struct BuildInfo {
    pub version: String,
}

pub struct AriClient {
    base_url: String,
    username: String,
    password: String,
    http: reqwest::Client,
}

impl AriClient {
    pub fn new(
        base_url: impl Into<String>,
        username: impl Into<String>,
        password: impl Into<String>,
    ) -> Self {
        Self {
            base_url: base_url.into(),
            username: username.into(),
            password: password.into(),
            http: reqwest::Client::new(),
        }
    }
}
```

- [x] **Step 5: Aggiorna `crates/yggdrasil-ari/src/lib.rs`**

```rust
//! Client REST minimo verso Asterisk ARI (solo health check) —
//! vedi `docs/superpowers/specs/2026-09-26-asterisk-lifecycle-design.md`.

mod client;
mod error;

pub use client::{AriClient, AsteriskInfo, BuildInfo};
pub use error::AriError;
```

- [x] **Step 6: Esegui i test, verifica il successo**

Run: `cargo test -p yggdrasil-ari`
Expected: PASS (2 test).

- [x] **Step 7: Verifica fmt/clippy**

Run: `cargo fmt -p yggdrasil-ari -- --check && cargo clippy -p yggdrasil-ari --all-targets -- -D warnings`
Expected: puliti.

- [x] **Step 8: Commit**

```bash
cd /home/gigi/Scrivania/Projects/YggdrasilPBX
git add crates/yggdrasil-ari/src/error.rs crates/yggdrasil-ari/src/client.rs crates/yggdrasil-ari/src/lib.rs
git commit -m "feat(yggdrasil-ari): aggiungi AriError, AsteriskInfo, AriClient::new"
```

---

### Task 6: `AriClient::ping()`

**Files:**
- Modify: `crates/yggdrasil-ari/src/client.rs`
- Create: `crates/yggdrasil-ari/tests/client.rs`

**Interfaces:**
- Consumes: `AriError`, `AsteriskInfo`, `AriClient::new` (Task 5).
- Produces: `pub async fn ping(&self) -> Result<AsteriskInfo, AriError>`. Usata da `yggdrasil-asterisk-supervisor` (Task 11).

- [x] **Step 1: Scrivi i test**

Crea `crates/yggdrasil-ari/tests/client.rs`:

```rust
use axum::{
    extract::State,
    http::{HeaderMap, StatusCode},
    response::IntoResponse,
    routing::get,
    Router,
};
use std::sync::Arc;
use tokio::net::TcpListener;
use yggdrasil_ari::{AriClient, AriError};

struct Expected {
    auth_header: String,
    mode: Mode,
}

#[derive(Clone, Copy)]
enum Mode {
    Ok,
    MalformedBody,
}

async fn info_handler(headers: HeaderMap, State(expected): State<Arc<Expected>>) -> impl IntoResponse {
    let provided = headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default();

    if provided != expected.auth_header {
        return (StatusCode::UNAUTHORIZED, "").into_response();
    }

    match expected.mode {
        Mode::Ok => (
            StatusCode::OK,
            axum::Json(serde_json::json!({ "build": { "version": "22.0.1" } })),
        )
            .into_response(),
        Mode::MalformedBody => (StatusCode::OK, "non è json valido").into_response(),
    }
}

async fn start_server(expected: Expected) -> String {
    let state = Arc::new(expected);
    let app = Router::new()
        .route("/ari/asterisk/info", get(info_handler))
        .with_state(state);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    format!("http://{addr}/ari")
}

fn basic_auth_header(user: &str, pass: &str) -> String {
    use base64::Engine;
    format!(
        "Basic {}",
        base64::engine::general_purpose::STANDARD.encode(format!("{user}:{pass}"))
    )
}

#[tokio::test]
async fn ping_succeeds_with_valid_credentials() {
    let base_url = start_server(Expected {
        auth_header: basic_auth_header("ari-user", "ari-pass"),
        mode: Mode::Ok,
    })
    .await;
    let client = AriClient::new(base_url, "ari-user", "ari-pass");

    let info = client.ping().await.unwrap();

    assert_eq!(info.build.version, "22.0.1");
}

#[tokio::test]
async fn ping_fails_with_wrong_credentials() {
    let base_url = start_server(Expected {
        auth_header: basic_auth_header("ari-user", "ari-pass"),
        mode: Mode::Ok,
    })
    .await;
    let client = AriClient::new(base_url, "ari-user", "wrong-pass");

    let result = client.ping().await;

    assert!(matches!(result, Err(AriError::Unauthorized)));
}

#[tokio::test]
async fn ping_fails_on_malformed_body() {
    let base_url = start_server(Expected {
        auth_header: basic_auth_header("ari-user", "ari-pass"),
        mode: Mode::MalformedBody,
    })
    .await;
    let client = AriClient::new(base_url, "ari-user", "ari-pass");

    let result = client.ping().await;

    assert!(matches!(result, Err(AriError::Http(_))));
}
```

Aggiungi le dipendenze di test mancanti:

```bash
cd /home/gigi/Scrivania/Projects/YggdrasilPBX
cargo add serde_json --package yggdrasil-ari --dev
cargo add base64 --package yggdrasil-ari --dev
```

- [x] **Step 2: Esegui i test, verifica il fallimento**

Run: `cargo test -p yggdrasil-ari --test client`
Expected: FAIL — `ping` non esiste.

- [x] **Step 3: Implementa `ping`**

Aggiungi a `crates/yggdrasil-ari/src/client.rs`:

```rust
impl AriClient {
    pub async fn ping(&self) -> Result<AsteriskInfo, AriError> {
        let url = format!("{}/asterisk/info", self.base_url);
        let response = self
            .http
            .get(&url)
            .basic_auth(&self.username, Some(&self.password))
            .send()
            .await?;

        match response.status() {
            reqwest::StatusCode::OK => Ok(response.json::<AsteriskInfo>().await?),
            reqwest::StatusCode::UNAUTHORIZED => Err(AriError::Unauthorized),
            other => Err(AriError::UnexpectedStatus(other.as_u16())),
        }
    }
}
```

- [x] **Step 4: Esegui i test, verifica il successo**

Run: `cargo test -p yggdrasil-ari --test client`
Expected: PASS (3 test).

- [x] **Step 5: Verifica fmt/clippy**

Run: `cargo fmt -p yggdrasil-ari -- --check && cargo clippy -p yggdrasil-ari --all-targets -- -D warnings`
Expected: puliti.

- [x] **Step 6: Commit**

```bash
cd /home/gigi/Scrivania/Projects/YggdrasilPBX
git add crates/yggdrasil-ari/src/client.rs crates/yggdrasil-ari/tests/client.rs crates/yggdrasil-ari/Cargo.toml Cargo.lock
git commit -m "feat(yggdrasil-ari): aggiungi AriClient::ping"
```

---

### Task 7: `yggdrasil-asterisk-supervisor` — `SupervisorError`, `SupervisorConfig`, `BackoffConfig`

**Files:**
- Create: `crates/yggdrasil-asterisk-supervisor/src/error.rs`
- Create: `crates/yggdrasil-asterisk-supervisor/src/config.rs`
- Modify: `crates/yggdrasil-asterisk-supervisor/src/lib.rs`

**Interfaces:**
- Consumes: `yggdrasil_updater::UpdaterError`, `yggdrasil_ari::AriError`.
- Produces: `pub enum SupervisorError`, `pub struct SupervisorConfig { .. }`, `pub struct BackoffConfig { pub initial_delay: Duration, pub max_delay: Duration, pub multiplier: f64 }`, `pub fn next_delay(current: Duration, config: &BackoffConfig) -> Duration`.

- [x] **Step 1: Scrivi il test**

Crea `crates/yggdrasil-asterisk-supervisor/src/config.rs`:

```rust
#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn backoff() -> BackoffConfig {
        BackoffConfig {
            initial_delay: Duration::from_secs(1),
            max_delay: Duration::from_secs(30),
            multiplier: 2.0,
        }
    }

    #[test]
    fn next_delay_doubles_the_current_delay() {
        let result = next_delay(Duration::from_secs(1), &backoff());
        assert_eq!(result, Duration::from_secs(2));
    }

    #[test]
    fn next_delay_is_capped_at_max_delay() {
        let result = next_delay(Duration::from_secs(20), &backoff());
        assert_eq!(result, Duration::from_secs(30));
    }
}
```

- [x] **Step 2: Esegui i test, verifica il fallimento**

Run: `cargo test -p yggdrasil-asterisk-supervisor config::tests`
Expected: FAIL — `BackoffConfig`/`next_delay` non esistono.

- [x] **Step 3: Implementa `BackoffConfig`, `next_delay`, `SupervisorConfig`**

Aggiungi in cima a `crates/yggdrasil-asterisk-supervisor/src/config.rs`:

```rust
use std::path::PathBuf;
use std::time::Duration;
use zipsign_api::VerifyingKey;

#[derive(Debug, Clone)]
pub struct BackoffConfig {
    pub initial_delay: Duration,
    pub max_delay: Duration,
    pub multiplier: f64,
}

pub fn next_delay(current: Duration, config: &BackoffConfig) -> Duration {
    let next = current.mul_f64(config.multiplier);
    next.min(config.max_delay)
}

pub struct SupervisorConfig {
    pub data_dir: PathBuf,
    pub config_dir: PathBuf,
    pub download_url: String,
    pub public_keys: Vec<VerifyingKey>,
    pub version: String,
    pub ari_port: u16,
    pub ari_username: String,
    pub ari_password: String,
    pub health_check_interval: Duration,
    pub max_consecutive_health_check_failures: u32,
    pub restart_backoff: BackoffConfig,
}
```

- [x] **Step 4: Crea `crates/yggdrasil-asterisk-supervisor/src/error.rs`**

```rust
use thiserror::Error;

#[derive(Debug, Error)]
pub enum SupervisorError {
    #[error("errore dal modulo di installazione: {0}")]
    Updater(#[from] yggdrasil_updater::UpdaterError),

    #[error("errore dal client ARI: {0}")]
    Ari(#[from] yggdrasil_ari::AriError),

    #[error("errore di I/O: {0}")]
    Io(#[from] std::io::Error),

    #[error("il processo Asterisk è terminato inaspettatamente")]
    ProcessExitedUnexpectedly,
}
```

- [x] **Step 5: Aggiorna `crates/yggdrasil-asterisk-supervisor/src/lib.rs`**

```rust
//! Orchestrazione del ciclo di vita di Asterisk come sottoprocesso —
//! vedi `docs/superpowers/specs/2026-09-26-asterisk-lifecycle-design.md`.

mod config;
mod error;

pub use config::{next_delay, BackoffConfig, SupervisorConfig};
pub use error::SupervisorError;
```

- [x] **Step 6: Esegui i test, verifica il successo**

Run: `cargo test -p yggdrasil-asterisk-supervisor`
Expected: PASS (2 test).

- [x] **Step 7: Verifica fmt/clippy**

Run: `cargo fmt -p yggdrasil-asterisk-supervisor -- --check && cargo clippy -p yggdrasil-asterisk-supervisor --all-targets -- -D warnings`
Expected: puliti.

- [x] **Step 8: Commit**

```bash
cd /home/gigi/Scrivania/Projects/YggdrasilPBX
git add crates/yggdrasil-asterisk-supervisor/src/config.rs crates/yggdrasil-asterisk-supervisor/src/error.rs crates/yggdrasil-asterisk-supervisor/src/lib.rs
git commit -m "feat(yggdrasil-asterisk-supervisor): aggiungi SupervisorError, SupervisorConfig, BackoffConfig"
```

---

### Task 8: `ensure_installed`

**Files:**
- Create: `crates/yggdrasil-asterisk-supervisor/src/install.rs`
- Create: `crates/yggdrasil-asterisk-supervisor/tests/install.rs`
- Modify: `crates/yggdrasil-asterisk-supervisor/src/lib.rs`

**Interfaces:**
- Consumes: `yggdrasil_updater::{install_from_url, current_version, VersionedInstall}`, `SupervisorConfig`, `SupervisorError` (Task 7).
- Produces: `pub async fn ensure_installed(config: &SupervisorConfig) -> Result<std::path::PathBuf, SupervisorError>`. Ritorna il path della directory contenente l'eseguibile `asterisk` da lanciare (Task 11).

- [x] **Step 1: Scrivi i test**

Crea `crates/yggdrasil-asterisk-supervisor/tests/install.rs`:

```rust
use axum::{routing::get, Router};
use std::io::Cursor;
use tokio::net::TcpListener;
use yggdrasil_asterisk_supervisor::{ensure_installed, BackoffConfig, SupervisorConfig};
use zipsign_api::SigningKey;

fn build_signed_tarball(signing_key: &SigningKey) -> Vec<u8> {
    let mut original_gz = Vec::new();
    {
        let encoder =
            flate2::write::GzEncoder::new(&mut original_gz, flate2::Compression::default());
        let mut builder = tar::Builder::new(encoder);
        let content = b"#!/bin/sh\necho fake asterisk binary\n";
        let mut header = tar::Header::new_gnu();
        header.set_size(content.len() as u64);
        header.set_mode(0o755);
        header.set_cksum();
        builder
            .append_data(&mut header, "asterisk", &content[..])
            .unwrap();
        builder.into_inner().unwrap().finish().unwrap();
    }
    let mut signed = Vec::new();
    zipsign_api::sign::tar::copy_and_sign_tar(
        &mut Cursor::new(original_gz),
        &mut Cursor::new(&mut signed),
        &[signing_key.clone()],
        None,
    )
    .unwrap();
    signed
}

async fn start_artifact_server(body: Vec<u8>) -> String {
    let app = Router::new().route(
        "/artifact.tar.gz",
        get(move || {
            let body = body.clone();
            async move { body }
        }),
    );
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    format!("http://{addr}/artifact.tar.gz")
}

fn test_config(data_dir: std::path::PathBuf, download_url: String, signing_key: &SigningKey) -> SupervisorConfig {
    SupervisorConfig {
        data_dir: data_dir.clone(),
        config_dir: data_dir.join("etc"),
        download_url,
        public_keys: vec![signing_key.verifying_key()],
        version: "22.0.1".to_string(),
        ari_port: 8088,
        ari_username: "yggdrasil".to_string(),
        ari_password: "changeme".to_string(),
        health_check_interval: std::time::Duration::from_secs(1),
        max_consecutive_health_check_failures: 3,
        restart_backoff: BackoffConfig {
            initial_delay: std::time::Duration::from_secs(1),
            max_delay: std::time::Duration::from_secs(30),
            multiplier: 2.0,
        },
    }
}

#[tokio::test]
async fn ensure_installed_downloads_when_absent() {
    let signing_key = SigningKey::from_bytes(&[3u8; 32]);
    let body = build_signed_tarball(&signing_key);
    let url = start_artifact_server(body).await;
    let tmp = tempfile::tempdir().unwrap();
    let config = test_config(tmp.path().to_path_buf(), url, &signing_key);

    let path = ensure_installed(&config).await.unwrap();

    assert!(path.join("asterisk").is_file());
}

#[tokio::test]
async fn ensure_installed_is_idempotent_on_second_call() {
    let signing_key = SigningKey::from_bytes(&[3u8; 32]);
    let body = build_signed_tarball(&signing_key);
    let url = start_artifact_server(body).await;
    let tmp = tempfile::tempdir().unwrap();
    let config = test_config(tmp.path().to_path_buf(), url, &signing_key);

    ensure_installed(&config).await.unwrap();
    let path = ensure_installed(&config).await.unwrap();

    assert!(path.join("asterisk").is_file());
}
```

Aggiungi `tempfile` come dev-dependency:

```bash
cd /home/gigi/Scrivania/Projects/YggdrasilPBX
cargo add tempfile --package yggdrasil-asterisk-supervisor --dev
cargo add tar --package yggdrasil-asterisk-supervisor --dev
cargo add flate2 --package yggdrasil-asterisk-supervisor --dev
cargo add zipsign-api --package yggdrasil-asterisk-supervisor --dev --features sign-tar
```

- [x] **Step 2: Esegui i test, verifica il fallimento**

Run: `cargo test -p yggdrasil-asterisk-supervisor --test install`
Expected: FAIL — `ensure_installed` non esiste.

- [x] **Step 3: Implementa `ensure_installed`**

Crea `crates/yggdrasil-asterisk-supervisor/src/install.rs`:

```rust
use crate::{config::SupervisorConfig, error::SupervisorError};
use std::path::PathBuf;
use yggdrasil_updater::{current_version, install_from_url, VersionedInstall};

pub async fn ensure_installed(config: &SupervisorConfig) -> Result<PathBuf, SupervisorError> {
    if let Some(path) = current_version(&config.data_dir, "asterisk")? {
        return Ok(path);
    }

    let client = reqwest::Client::new();
    let installed = install_from_url(
        &client,
        &config.download_url,
        &config.public_keys,
        VersionedInstall {
            component: "asterisk".to_string(),
            version: config.version.clone(),
            root: config.data_dir.clone(),
        },
    )
    .await?;

    Ok(installed.path)
}
```

Nota: `current_version` restituisce già il path risolto se il symlink `current` esiste — non serve richiamare `install_from_url` in quel caso. `install_from_url` gestisce comunque autonomamente l'idempotenza se la versione richiesta è già presente (Task 4), quindi anche una chiamata concorrente/ripetuta resta sicura.

Aggiorna `crates/yggdrasil-asterisk-supervisor/src/lib.rs`:

```rust
mod config;
mod error;
mod install;

pub use config::{next_delay, BackoffConfig, SupervisorConfig};
pub use error::SupervisorError;
pub use install::ensure_installed;
```

- [x] **Step 4: Esegui i test, verifica il successo**

Run: `cargo test -p yggdrasil-asterisk-supervisor --test install`
Expected: PASS (2 test).

- [x] **Step 5: Verifica fmt/clippy**

Run: `cargo fmt -p yggdrasil-asterisk-supervisor -- --check && cargo clippy -p yggdrasil-asterisk-supervisor --all-targets -- -D warnings`
Expected: puliti.

- [x] **Step 6: Commit**

```bash
cd /home/gigi/Scrivania/Projects/YggdrasilPBX
git add crates/yggdrasil-asterisk-supervisor/src/install.rs crates/yggdrasil-asterisk-supervisor/src/lib.rs crates/yggdrasil-asterisk-supervisor/tests/install.rs crates/yggdrasil-asterisk-supervisor/Cargo.toml Cargo.lock
git commit -m "feat(yggdrasil-asterisk-supervisor): aggiungi ensure_installed"
```

---

### Task 9: `generate_minimal_config`

**Files:**
- Create: `crates/yggdrasil-asterisk-supervisor/src/asterisk_config.rs`
- Create: `crates/yggdrasil-asterisk-supervisor/tests/asterisk_config.rs`
- Modify: `crates/yggdrasil-asterisk-supervisor/src/lib.rs`

**Interfaces:**
- Consumes: `SupervisorConfig`, `SupervisorError` (Task 7).
- Produces: `pub fn generate_minimal_config(config: &SupervisorConfig) -> Result<(), SupervisorError>`. Scrive `asterisk.conf`, `http.conf`, `ari.conf`, `pjsip.conf` in `config.config_dir`.

**Rischio dichiarato (già nello spec)**: il contenuto esatto di questi file non è verificabile contro un Asterisk reale in questa fase — i test verificano solo che il codice scriva esattamente il contenuto che dichiara di scrivere, non che Asterisk lo accetti.

- [x] **Step 1: Scrivi il test**

Crea `crates/yggdrasil-asterisk-supervisor/tests/asterisk_config.rs`:

```rust
use yggdrasil_asterisk_supervisor::{generate_minimal_config, BackoffConfig, SupervisorConfig};

fn test_config(config_dir: std::path::PathBuf) -> SupervisorConfig {
    SupervisorConfig {
        data_dir: config_dir.parent().unwrap().to_path_buf(),
        config_dir,
        download_url: "http://example.invalid/artifact.tar.gz".to_string(),
        public_keys: vec![],
        version: "22.0.1".to_string(),
        ari_port: 8088,
        ari_username: "yggdrasil".to_string(),
        ari_password: "changeme".to_string(),
        health_check_interval: std::time::Duration::from_secs(5),
        max_consecutive_health_check_failures: 3,
        restart_backoff: BackoffConfig {
            initial_delay: std::time::Duration::from_secs(1),
            max_delay: std::time::Duration::from_secs(30),
            multiplier: 2.0,
        },
    }
}

#[test]
fn writes_all_expected_files() {
    let tmp = tempfile::tempdir().unwrap();
    let config_dir = tmp.path().join("etc");
    let config = test_config(config_dir.clone());

    generate_minimal_config(&config).unwrap();

    assert!(config_dir.join("asterisk.conf").is_file());
    assert!(config_dir.join("http.conf").is_file());
    assert!(config_dir.join("ari.conf").is_file());
    assert!(config_dir.join("pjsip.conf").is_file());
}

#[test]
fn ari_conf_contains_configured_credentials() {
    let tmp = tempfile::tempdir().unwrap();
    let config_dir = tmp.path().join("etc");
    let config = test_config(config_dir.clone());

    generate_minimal_config(&config).unwrap();

    let content = std::fs::read_to_string(config_dir.join("ari.conf")).unwrap();
    assert!(content.contains("yggdrasil"));
    assert!(content.contains("changeme"));
}

#[test]
fn http_conf_binds_the_configured_ari_port() {
    let tmp = tempfile::tempdir().unwrap();
    let config_dir = tmp.path().join("etc");
    let config = test_config(config_dir.clone());

    generate_minimal_config(&config).unwrap();

    let content = std::fs::read_to_string(config_dir.join("http.conf")).unwrap();
    assert!(content.contains("8088"));
}

#[test]
fn generating_twice_is_idempotent() {
    let tmp = tempfile::tempdir().unwrap();
    let config_dir = tmp.path().join("etc");
    let config = test_config(config_dir.clone());

    generate_minimal_config(&config).unwrap();
    generate_minimal_config(&config).unwrap();

    assert!(config_dir.join("ari.conf").is_file());
}
```

- [x] **Step 2: Esegui i test, verifica il fallimento**

Run: `cargo test -p yggdrasil-asterisk-supervisor --test asterisk_config`
Expected: FAIL — `generate_minimal_config` non esiste.

- [x] **Step 3: Implementa `generate_minimal_config`**

Crea `crates/yggdrasil-asterisk-supervisor/src/asterisk_config.rs`:

```rust
use crate::{config::SupervisorConfig, error::SupervisorError};

pub fn generate_minimal_config(config: &SupervisorConfig) -> Result<(), SupervisorError> {
    std::fs::create_dir_all(&config.config_dir)?;

    let astetcdir = config.config_dir.display();
    let astvarlibdir = config.data_dir.join("asterisk-var").display().to_string();

    std::fs::write(
        config.config_dir.join("asterisk.conf"),
        format!(
            "; Generato da yggdrasil-asterisk-supervisor — configurazione minima Fase 0.\n\
             [directories](!)\n\
             astetcdir => {astetcdir}\n\
             astmoddir => /usr/lib/asterisk/modules\n\
             astvarlibdir => {astvarlibdir}\n\
             astdbdir => {astvarlibdir}\n\
             astkeydir => {astvarlibdir}\n\
             astdatadir => {astvarlibdir}\n\
             astagidir => {astvarlibdir}/agi-bin\n\
             astspooldir => {astvarlibdir}/spool\n\
             astrundir => {astvarlibdir}/run\n\
             astlogdir => {astvarlibdir}/log\n"
        ),
    )?;

    std::fs::write(
        config.config_dir.join("http.conf"),
        format!(
            "; Generato da yggdrasil-asterisk-supervisor — abilita il server HTTP\n\
             ; usato da ARI.\n\
             [general]\n\
             enabled = yes\n\
             bindaddr = 127.0.0.1\n\
             bindport = {}\n",
            config.ari_port
        ),
    )?;

    std::fs::write(
        config.config_dir.join("ari.conf"),
        format!(
            "; Generato da yggdrasil-asterisk-supervisor — abilita ARI con un\n\
             ; singolo utente per l'health check del supervisor.\n\
             [general]\n\
             enabled = yes\n\
             \n\
             [{}]\n\
             type = user\n\
             read_only = no\n\
             password = {}\n",
            config.ari_username, config.ari_password
        ),
    )?;

    std::fs::write(
        config.config_dir.join("pjsip.conf"),
        "; Generato da yggdrasil-asterisk-supervisor — endpoint di test minimo,\n\
         ; sufficiente a dimostrare che Asterisk parte e risponde. La\n\
         ; configurazione da interni/trunk reali arriva con yggdrasil-telephony.\n\
         [transport-udp]\n\
         type = transport\n\
         protocol = udp\n\
         bind = 0.0.0.0\n\
         \n\
         [test-endpoint]\n\
         type = endpoint\n\
         context = default\n\
         disallow = all\n\
         allow = ulaw\n",
    )?;

    Ok(())
}
```

Aggiorna `crates/yggdrasil-asterisk-supervisor/src/lib.rs`:

```rust
mod asterisk_config;
mod config;
mod error;
mod install;

pub use asterisk_config::generate_minimal_config;
pub use config::{next_delay, BackoffConfig, SupervisorConfig};
pub use error::SupervisorError;
pub use install::ensure_installed;
```

- [x] **Step 4: Esegui i test, verifica il successo**

Run: `cargo test -p yggdrasil-asterisk-supervisor --test asterisk_config`
Expected: PASS (4 test).

- [x] **Step 5: Verifica fmt/clippy**

Run: `cargo fmt -p yggdrasil-asterisk-supervisor -- --check && cargo clippy -p yggdrasil-asterisk-supervisor --all-targets -- -D warnings`
Expected: puliti.

- [x] **Step 6: Commit**

```bash
cd /home/gigi/Scrivania/Projects/YggdrasilPBX
git add crates/yggdrasil-asterisk-supervisor/src/asterisk_config.rs crates/yggdrasil-asterisk-supervisor/src/lib.rs crates/yggdrasil-asterisk-supervisor/tests/asterisk_config.rs
git commit -m "feat(yggdrasil-asterisk-supervisor): aggiungi generate_minimal_config"
```

---

### Task 10: Binario di test "fake asterisk"

**Files:**
- Create: `crates/yggdrasil-asterisk-supervisor/src/bin/fake_asterisk.rs`

**Interfaces:**
- Produces: un binario eseguibile `fake_asterisk` (raggiungibile nei test tramite `env!("CARGO_BIN_EXE_fake_asterisk")`), che risponde su `GET /ari/asterisk/info` con autenticazione Basic e resta vivo finché non viene terminato — usato da Task 11.

Non è una libreria: nessun test unitario proprio, la sua correttezza è verificata indirettamente dai test di Task 11 che lo usano come processo reale.

- [x] **Step 1: Crea `crates/yggdrasil-asterisk-supervisor/src/bin/fake_asterisk.rs`**

```rust
//! Binario di test: simula un processo Asterisk minimale per i test di
//! `yggdrasil-asterisk-supervisor` (Task 11). Non fa parte dell'API pubblica
//! del crate. Ignora gli argomenti reali di Asterisk (es. `-C`, `-f`) e legge
//! il proprio comportamento da variabili d'ambiente:
//! - `FAKE_ASTERISK_PORT`: porta su cui rispondere per `/ari/asterisk/info`.
//! - `FAKE_ASTERISK_ARI_USER` / `FAKE_ASTERISK_ARI_PASS`: credenziali attese.
//! - `FAKE_ASTERISK_EXIT_AFTER_MS` (opzionale): se presente, il processo
//!   termina con `std::process::exit(1)` dopo quel numero di millisecondi,
//!   per simulare un crash.

use axum::{
    extract::State,
    http::{HeaderMap, StatusCode},
    response::IntoResponse,
    routing::get,
    Router,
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

    if let Ok(exit_after) = std::env::var("FAKE_ASTERISK_EXIT_AFTER_MS") {
        let ms: u64 = exit_after
            .parse()
            .expect("FAKE_ASTERISK_EXIT_AFTER_MS deve essere un numero");
        tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(ms)).await;
            std::process::exit(1);
        });
    }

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

- [x] **Step 2: Verifica che il binario compili**

Run: `cargo build -p yggdrasil-asterisk-supervisor --bin fake_asterisk`
Expected: successo.

- [x] **Step 3: Verifica manuale rapida (non un test automatizzato — solo un fumo di conferma)**

Run:
```bash
FAKE_ASTERISK_PORT=39123 FAKE_ASTERISK_ARI_USER=u FAKE_ASTERISK_ARI_PASS=p timeout 2 cargo run -p yggdrasil-asterisk-supervisor --bin fake_asterisk &
sleep 1
curl -s -u u:p http://127.0.0.1:39123/ari/asterisk/info
wait
```
Expected: il `curl` stampa `{"build":{"version":"FAKE-1.0"}}`.

- [x] **Step 4: Verifica fmt/clippy**

Run: `cargo fmt -p yggdrasil-asterisk-supervisor -- --check && cargo clippy -p yggdrasil-asterisk-supervisor --all-targets -- -D warnings`
Expected: puliti.

- [x] **Step 5: Commit**

```bash
cd /home/gigi/Scrivania/Projects/YggdrasilPBX
git add crates/yggdrasil-asterisk-supervisor/src/bin/fake_asterisk.rs
git commit -m "test(yggdrasil-asterisk-supervisor): aggiungi binario fake_asterisk per i test di ciclo di vita"
```

---

### Task 11: `run()` — loop di supervisione

**Files:**
- Create: `crates/yggdrasil-asterisk-supervisor/src/supervisor.rs`
- Create: `crates/yggdrasil-asterisk-supervisor/tests/lifecycle.rs`
- Modify: `crates/yggdrasil-asterisk-supervisor/src/lib.rs`

**Interfaces:**
- Consumes: `ensure_installed`, `generate_minimal_config`, `SupervisorConfig`, `SupervisorError`, `next_delay` (Task 7-9), `yggdrasil_ari::AriClient`, il binario `fake_asterisk` (Task 10).
- Produces: `pub async fn run(config: SupervisorConfig, binary_override: Option<PathBuf>, shutdown: impl std::future::Future<Output = ()> + Unpin) -> Result<(), SupervisorError>`.

Nota di design: `binary_override` esiste perché nei test l'eseguibile da lanciare è
`fake_asterisk` (Task 10), non un binario scaricato — e i test usano deliberatamente un
`download_url` non valido (non serve mai davvero scaricare nulla in questi test). Se
`run()` chiamasse comunque sempre `ensure_installed` prima di controllare
`binary_override`, i test fallirebbero per un errore di rete verso quell'URL fittizio
prima ancora di arrivare alla logica che si vuole testare. `binary_override: Some(path)`
salta del tutto `ensure_installed` (path noto, nessun download); `None` (uso reale in
produzione) chiama `ensure_installed` e usa il path restituito. `generate_minimal_config`
viene comunque sempre chiamata in entrambi i casi (economica, nessuna rete, e nel caso
reale il file `asterisk.conf` deve esistere per l'argomento `-C`).

- [x] **Step 1: Scrivi i test**

Crea `crates/yggdrasil-asterisk-supervisor/tests/lifecycle.rs`:

```rust
use std::time::Duration;
use yggdrasil_asterisk_supervisor::{run, BackoffConfig, SupervisorConfig};

fn fake_asterisk_path() -> std::path::PathBuf {
    std::path::PathBuf::from(env!("CARGO_BIN_EXE_fake_asterisk"))
}

fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

fn test_config(data_dir: std::path::PathBuf, ari_port: u16) -> SupervisorConfig {
    SupervisorConfig {
        data_dir: data_dir.clone(),
        config_dir: data_dir.join("etc"),
        download_url: "http://example.invalid/unused".to_string(),
        public_keys: vec![],
        version: "22.0.1".to_string(),
        ari_port,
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
async fn run_starts_the_process_and_stops_on_shutdown() {
    let tmp = tempfile::tempdir().unwrap();
    let port = free_port();
    let config = test_config(tmp.path().to_path_buf(), port);
    std::fs::create_dir_all(&config.config_dir).unwrap();

    std::env::set_var("FAKE_ASTERISK_PORT", port.to_string());
    std::env::set_var("FAKE_ASTERISK_ARI_USER", &config.ari_username);
    std::env::set_var("FAKE_ASTERISK_ARI_PASS", &config.ari_password);
    std::env::remove_var("FAKE_ASTERISK_EXIT_AFTER_MS");

    let (shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel();
    let binary = fake_asterisk_path();

    let handle = tokio::spawn(async move {
        run(
            config,
            Some(binary),
            async move {
                let _ = shutdown_rx.await;
            },
        )
        .await
    });

    // dà tempo al processo di avviarsi e superare almeno un health check
    tokio::time::sleep(Duration::from_millis(500)).await;

    let _ = shutdown_tx.send(());
    let result = tokio::time::timeout(Duration::from_secs(5), handle)
        .await
        .expect("run() non è terminato entro il timeout")
        .unwrap();

    assert!(result.is_ok());
}

#[tokio::test]
async fn run_restarts_the_process_after_a_crash() {
    let tmp = tempfile::tempdir().unwrap();
    let port = free_port();
    let mut config = test_config(tmp.path().to_path_buf(), port);
    config.health_check_interval = Duration::from_millis(100);
    std::fs::create_dir_all(&config.config_dir).unwrap();

    std::env::set_var("FAKE_ASTERISK_PORT", port.to_string());
    std::env::set_var("FAKE_ASTERISK_ARI_USER", &config.ari_username);
    std::env::set_var("FAKE_ASTERISK_ARI_PASS", &config.ari_password);
    // il processo va in crash dopo 300ms dal primo avvio; ai riavvii successivi
    // non ricrea la variabile, quindi resta vivo (evita crash-loop infinito nel test)
    std::env::set_var("FAKE_ASTERISK_EXIT_AFTER_MS", "300");

    let (shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel();
    let binary = fake_asterisk_path();

    let handle = tokio::spawn(async move {
        run(
            config,
            Some(binary),
            async move {
                let _ = shutdown_rx.await;
            },
        )
        .await
    });

    // aspetta più a lungo del crash simulato + almeno un ciclo di health check
    // dopo il riavvio, per dare tempo al supervisor di rilevare il crash e
    // rilanciare il processo con successo
    tokio::time::sleep(Duration::from_millis(1500)).await;

    let ari = yggdrasil_ari::AriClient::new(
        format!("http://127.0.0.1:{port}/ari"),
        "yggdrasil",
        "changeme",
    );
    let post_restart_ping = ari.ping().await;

    let _ = shutdown_tx.send(());
    let _ = tokio::time::timeout(Duration::from_secs(5), handle).await;

    assert!(
        post_restart_ping.is_ok(),
        "il processo dovrebbe essere stato riavviato ed essere di nuovo raggiungibile"
    );
}
```

Nota: questi due test condividono variabili d'ambiente di processo (`std::env::set_var`) — Rust esegue i test di un binario in thread paralleli per default, il che renderebbe questi due test non isolati tra loro. Nello Step 3, aggiungi `#[serial_test::serial]` (o l'equivalente lock manuale già eventualmente presente nel workspace) a entrambi i test per forzarne l'esecuzione sequenziale, oppure — più semplice e senza nuove dipendenze — esegui la suite di questo file con `cargo test -p yggdrasil-asterisk-supervisor --test lifecycle -- --test-threads=1` sia in CI sia nei comandi di verifica di questo task.

- [x] **Step 2: Esegui i test, verifica il fallimento**

Run: `cargo test -p yggdrasil-asterisk-supervisor --test lifecycle -- --test-threads=1`
Expected: FAIL — `run` non esiste con quella firma.

- [x] **Step 3: Implementa `run`**

Crea `crates/yggdrasil-asterisk-supervisor/src/supervisor.rs`:

```rust
use crate::{
    asterisk_config::generate_minimal_config, config::next_delay, config::SupervisorConfig,
    error::SupervisorError, install::ensure_installed,
};
use std::path::{Path, PathBuf};
use tokio::process::{Child, Command};

fn spawn_asterisk(binary: &Path, config: &SupervisorConfig) -> Result<Child, SupervisorError> {
    let child = Command::new(binary)
        .arg("-C")
        .arg(config.config_dir.join("asterisk.conf"))
        .arg("-f")
        .kill_on_drop(true)
        .spawn()?;
    Ok(child)
}

/// Esegue il ciclo di vita completo: assicura l'installazione, genera la
/// configurazione, avvia il processo e lo supervisiona (health check +
/// restart con backoff) finché `shutdown` non si completa.
///
/// `binary_override`: se `Some(path)`, salta del tutto `ensure_installed`
/// (e quindi qualunque download) e lancia direttamente `path` — usato dai
/// test per puntare al binario `fake_asterisk`. Se `None` (uso reale),
/// chiama `ensure_installed` e lancia l'eseguibile `asterisk` installato.
pub async fn run(
    config: SupervisorConfig,
    binary_override: Option<PathBuf>,
    mut shutdown: impl std::future::Future<Output = ()> + Unpin,
) -> Result<(), SupervisorError> {
    generate_minimal_config(&config)?;
    let binary = match binary_override {
        Some(path) => path,
        None => ensure_installed(&config).await?.join("asterisk"),
    };

    loop {
        let mut child = spawn_asterisk(&binary, &config)?;
        let ari = yggdrasil_ari::AriClient::new(
            format!("http://127.0.0.1:{}/ari", config.ari_port),
            config.ari_username.clone(),
            config.ari_password.clone(),
        );

        let mut consecutive_failures = 0u32;
        let mut backoff = config.restart_backoff.initial_delay;

        let should_restart = loop {
            tokio::select! {
                _ = &mut shutdown => {
                    let _ = child.start_kill();
                    let _ = child.wait().await;
                    return Ok(());
                }
                _ = tokio::time::sleep(config.health_check_interval) => {
                    match child.try_wait()? {
                        Some(_status) => break true,
                        None => {}
                    }
                    match ari.ping().await {
                        Ok(_) => {
                            consecutive_failures = 0;
                        }
                        Err(_) => {
                            consecutive_failures += 1;
                            if consecutive_failures >= config.max_consecutive_health_check_failures {
                                let _ = child.start_kill();
                                let _ = child.wait().await;
                                break true;
                            }
                        }
                    }
                }
            }
        };

        if should_restart {
            tokio::time::sleep(backoff).await;
            backoff = next_delay(backoff, &config.restart_backoff);
        }
    }
}
```

Aggiorna `crates/yggdrasil-asterisk-supervisor/src/lib.rs`:

```rust
mod asterisk_config;
mod config;
mod error;
mod install;
mod supervisor;

pub use asterisk_config::generate_minimal_config;
pub use config::{next_delay, BackoffConfig, SupervisorConfig};
pub use error::SupervisorError;
pub use install::ensure_installed;
pub use supervisor::run;
```

- [x] **Step 4: Esegui i test, verifica il successo**

Run: `cargo test -p yggdrasil-asterisk-supervisor --test lifecycle -- --test-threads=1`
Expected: PASS (2 test). Il secondo test è temporizzato (`sleep`/`timeout`): se risultasse
non deterministico nell'ambiente di esecuzione, aumenta i valori di `Duration` usati nel
test (non nella logica di produzione) finché non diventa stabile — non ridurre la soglia
`max_consecutive_health_check_failures` sotto 2 per compensare, altrimenti il test perde
di significato.

- [x] **Step 5: Verifica fmt/clippy**

Run: `cargo fmt -p yggdrasil-asterisk-supervisor -- --check && cargo clippy -p yggdrasil-asterisk-supervisor --all-targets -- -D warnings`
Expected: puliti.

- [x] **Step 6: Commit**

```bash
cd /home/gigi/Scrivania/Projects/YggdrasilPBX
git add crates/yggdrasil-asterisk-supervisor/src/supervisor.rs crates/yggdrasil-asterisk-supervisor/src/lib.rs crates/yggdrasil-asterisk-supervisor/tests/lifecycle.rs
git commit -m "feat(yggdrasil-asterisk-supervisor): aggiungi run() (avvio, health check, restart con backoff)"
```

---

### Task 12: Rifinitura API pubblica e verifica finale workspace

**Files:**
- Modify: `crates/yggdrasil-updater/src/lib.rs`
- Modify: `crates/yggdrasil-ari/src/lib.rs`
- Modify: `crates/yggdrasil-asterisk-supervisor/src/lib.rs`
- Modify: `docs/progress/STATE.md`
- Modify: `docs/progress/JOURNAL.md`

**Interfaces:**
- Consumes: tutto quanto prodotto nei Task 1-11.
- Produces: nessuna nuova interfaccia — solo documentazione e verifica finale.

- [x] **Step 1: Aggiungi un doc comment a livello di crate a ciascuno dei tre `lib.rs`**

`crates/yggdrasil-updater/src/lib.rs` — sostituisci la prima riga (il doc comment minimo
di Task 1) con:

```rust
//! Primitiva riusabile di download, verifica firma (ed25519 via `zipsign-api`) e
//! installazione versionata (directory `versions/<component>/<version>/` +
//! symlink `current`, rename atomico). Pensata per essere riusata sia dal
//! provisioning iniziale di Asterisk ([`yggdrasil-asterisk-supervisor`]) sia
//! dal futuro self-update di `yggdrasil` stesso (ADR-0004). Vedi
//! `docs/superpowers/specs/2026-09-26-asterisk-lifecycle-design.md`.
```

`crates/yggdrasil-ari/src/lib.rs` — sostituisci la prima riga con:

```rust
//! Client REST minimo verso Asterisk ARI, limitato a `GET /ari/asterisk/info`
//! per l'health check di [`yggdrasil-asterisk-supervisor`]. Un client ARI
//! completo (WebSocket, eventi, channels, bridges) è fuori scope qui — arriverà
//! come progetto a sé quando servirà per instradamento dinamico e attuatori
//! (Fase 5). Vedi `docs/superpowers/specs/2026-09-26-asterisk-lifecycle-design.md`.
```

`crates/yggdrasil-asterisk-supervisor/src/lib.rs` — sostituisci la prima riga con:

```rust
//! Orchestrazione del ciclo di vita di Asterisk come sottoprocesso: assicura
//! l'installazione ([`ensure_installed`], via `yggdrasil-updater`), genera una
//! configurazione Asterisk minima e fissa ([`generate_minimal_config`] — non
//! legge ancora interni/trunk reali, arriverà con `yggdrasil-telephony`), avvia
//! il processo e lo supervisiona con health check periodico via `yggdrasil-ari`
//! e restart con backoff esponenziale ([`run`]). L'arresto usa `SIGTERM`
//! (stop immediato); lo stop "gracefully" con drenaggio chiamate arriverà col
//! self-update reale del binario Asterisk (ADR-0004). Vedi
//! `docs/superpowers/specs/2026-09-26-asterisk-lifecycle-design.md`.
```

- [x] **Step 2: Esegui la suite di tutti e tre i crate**

Run: `cargo test -p yggdrasil-updater -p yggdrasil-ari && cargo test -p yggdrasil-asterisk-supervisor -- --test-threads=1`
Expected: PASS — tutti i test di Task 2-11 (updater: 6, ari: 5, asterisk-supervisor: 2+2+4+2 = 10; nota: `-- --test-threads=1` per l'intero comando `cargo test -p yggdrasil-asterisk-supervisor` è necessario solo per i test in `tests/lifecycle.rs` che condividono variabili d'ambiente, ma applicarlo all'intera invocazione di quel crate è più semplice e non cambia il risultato degli altri test, solo la velocità).

- [x] **Step 3: Verifica formattazione e lint di tutti e tre**

Run: `cargo fmt -p yggdrasil-updater -p yggdrasil-ari -p yggdrasil-asterisk-supervisor --check`
Expected: nessun output.

Run: `cargo clippy -p yggdrasil-updater -p yggdrasil-ari -p yggdrasil-asterisk-supervisor --all-targets -- -D warnings`
Expected: nessun warning/errore.

- [x] **Step 4: Verifica l'intero workspace**

Run: `cargo build --workspace`
Expected: successo.

Run: `cargo fmt --check`
Expected: nessun output.

Run: `cargo test --workspace -- --test-threads=1`
Expected: successo (include i test già esistenti di `yggdrasil-db` e `yggdrasil-acl`, che restano invariati; usare un solo thread rallenta l'esecuzione ma evita ogni interferenza dei test di `tests/lifecycle.rs` con variabili d'ambiente condivise).

- [x] **Step 5: Commit**

```bash
cd /home/gigi/Scrivania/Projects/YggdrasilPBX
git add crates/yggdrasil-updater/src/lib.rs crates/yggdrasil-ari/src/lib.rs crates/yggdrasil-asterisk-supervisor/src/lib.rs
git commit -m "docs: doc comment a livello di crate per updater/ari/asterisk-supervisor"
```

- [x] **Step 6: Aggiorna il tracciamento di progresso**

Modifica `docs/progress/STATE.md`: aggiungi una voce "Completato" per i tre crate (conteggio
test reale copiato dall'output di Step 2-4, non un numero a memoria), sposta "PROSSIMA AZIONE
CONCRETA" al prossimo pezzo di Fase 0 (probabilmente il wiring reale in `yggdrasil-server`,
ora che tutti i pezzi di dominio Fase 0 — `yggdrasil-db`, `yggdrasil-acl`,
`yggdrasil-updater`/`yggdrasil-ari`/`yggdrasil-asterisk-supervisor` — esistono). Aggiungi una
voce a `docs/progress/JOURNAL.md` che riassume il completamento (data odierna, riferimento a
questo piano e alla spec, nota sul rischio dichiarato — nessuna verifica contro un Asterisk
reale, bloccata su `asterisk-build/`/ADR-0001). Poi:

```bash
cd /home/gigi/Scrivania/Projects/YggdrasilPBX
git add docs/progress/STATE.md docs/progress/JOURNAL.md
git commit -m "docs: ciclo di vita Asterisk completato, aggiorna tracciamento progresso"
```
