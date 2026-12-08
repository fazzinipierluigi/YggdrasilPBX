# Build di Asterisk — Implementation Plan

> **Chiuso.** Pezzo completato e unito in `develop` (vedi `docs/progress/JOURNAL.md`); le caselle sono state spuntate a posteriori il 2026-12-08, perché all'epoca il piano non si spuntava.

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Produrre con uno script riproducibile il tarball firmato di Asterisk 22 LTS (PJSIP + ARI) che l'updater esistente installa e il supervisor esistente avvia fino a rispondere su ARI.

**Architecture:** Uno strumento di firma nel workspace (`yggdrasil-tools`, su `zipsign-api`), una configurazione minima del supervisor adatta a un Asterisk reale, uno script di build dentro un container `debian:12` fissato per digest, uno smoke test in un container `debian:12-slim` pulito che usa la configurazione generata dal codice reale.

**Tech Stack:** Rust edition 2024, `zipsign-api` 0.2, `rand` 0.8, `base64`, Bash, Docker, Asterisk 22 LTS, `patchelf`.

**Spec:** `docs/superpowers/specs/2026-10-04-asterisk-build-design.md`

## Global Constraints

- Zero `unwrap`/`expect`/`panic!` nei `src/` di produzione (nei test sono ammessi).
- Ogni modifica al codice di produzione ha un test nel proprio crate che fallisce senza la modifica: scrivere prima il test, registrare il rosso, poi il fix.
- Tutti i comandi `cargo test` usano `--no-fail-fast`.
- Nessun binario, tarball o chiave nel repository. Artefatti in `asterisk-build/dist/` (git-ignored). Chiavi fuori dal repo.
- Nessun valore inventato: versione di Asterisk, SHA-256 del sorgente e digest delle immagini Docker si ottengono con i comandi indicati e si riportano nel report con il comando che li ha prodotti.
- La build di Asterisk e lo smoke test non entrano nella suite `cargo test`.
- Il comando della suite completa resta `cargo test --workspace -- --test-threads=1`.
- Commit senza trailer `Co-Authored-By` e senza riferimenti AI.
- Output di build e test su file, poi `echo EXIT_CODE=$?`. Nessuna pipe nei comandi `cargo`. Directory dei log: `.superpowers/sdd/2026-10-04-asterisk-build/logs/` (git-ignored). Non usare `/tmp` dell'host: i file temporanei degli script vanno sotto `asterisk-build/dist/`.
- Ricerche strutturali (definizioni, chiamanti): strumenti `codebase-memory-mcp` prima di `grep`. `grep` solo per letterali e file non di codice.
- Testi, commenti e messaggi in italiano. Identificatori nella forma originale.
- Base di build: `debian:12`; base dello smoke test: `debian:12-slim`. Entrambe fissate per digest in `asterisk-build/versions.env`.

## Review Focus

Condizioni che la spec implica e che i test automatici del piano non esercitano. Punti di controllo per il reviewer:

1. `build.sh` senza `YGGDRASIL_SIGNING_KEY`, o con un file inesistente: deve fallire subito, prima di avviare il container, con un messaggio che nomina la variabile.
2. Sorgente di Asterisk con hash diverso da quello fissato: la build deve fermarsi prima di compilare.
3. Tarball rilocato: binario e moduli devono trovare le librerie di `lib/` da qualunque directory di installazione, senza `LD_LIBRARY_PATH`.
4. Chiave privata: mai scritta nel repo, mai stampata nei log, file creato a `0600`; `gen-key` non sovrascrive file esistenti.
5. Lo smoke test deve fallire (codice ≠ 0) quando ARI non risponde 200, non restare appeso e non lasciare container in esecuzione.

---

### Task 1: Strumento di firma `yggdrasil-sign` (componente A)

**Files:**
- Modify: `crates/yggdrasil-tools/Cargo.toml`
- Modify: `crates/yggdrasil-tools/src/lib.rs`
- Create: `crates/yggdrasil-tools/src/bin/yggdrasil-sign.rs`
- Create: `crates/yggdrasil-tools/tests/sign.rs`

**Interfaces:**
- Consumes: `zipsign_api::{SigningKey, VerifyingKey}`, `zipsign_api::sign::copy_and_sign_tar(input, output, keys, context)`, `zipsign_api::verify::verify_tar(file, keys, context)`.
- Produces (usato dai Task 3 e 4):
  - `yggdrasil_tools::generate_key_pair(private_path: &Path, public_path: &Path) -> Result<String, ToolError>` (ritorna la chiave pubblica in base64 standard);
  - `yggdrasil_tools::sign_tarball(private_path: &Path, tarball: &Path) -> Result<(), ToolError>`;
  - `yggdrasil_tools::verify_tarball(public_path: &Path, tarball: &Path) -> Result<(), ToolError>`;
  - binario `yggdrasil-sign` con sottocomandi `gen-key <privata> <pubblica>`, `sign <privata> <tarball>`, `verify <pubblica> <tarball>`. Codice di uscita 0 a successo, 1 su errore, 2 su uso errato.
  - Formato dei file di chiave: 32 byte grezzi ciascuno.

- [x] **Step 1: Dipendenze**

`crates/yggdrasil-tools/Cargo.toml` diventa:

```toml
[package]
name = "yggdrasil-tools"
version = "0.1.0"
edition.workspace = true
license.workspace = true
publish.workspace = true

[dependencies]
zipsign-api = { workspace = true, features = ["sign-tar", "verify-tar"] }
rand = { workspace = true }
base64 = { workspace = true }
thiserror = { workspace = true }

[dev-dependencies]
tempfile = { workspace = true }
tar = { workspace = true }
flate2 = { workspace = true }
```

- [x] **Step 2: Scrivere i test che falliscono**

Creare `crates/yggdrasil-tools/tests/sign.rs`:

```rust
use std::os::unix::fs::PermissionsExt;
use yggdrasil_tools::{generate_key_pair, sign_tarball, verify_tarball};

/// Un `.tar.gz` minimo con un solo file.
fn write_sample_tarball(path: &std::path::Path) {
    let file = std::fs::File::create(path).unwrap();
    let encoder = flate2::write::GzEncoder::new(file, flate2::Compression::default());
    let mut builder = tar::Builder::new(encoder);
    let content = b"contenuto di prova";
    let mut header = tar::Header::new_gnu();
    header.set_size(content.len() as u64);
    header.set_cksum();
    builder
        .append_data(&mut header, "marker.txt", &content[..])
        .unwrap();
    builder.into_inner().unwrap().finish().unwrap();
}

#[test]
fn signed_tarball_verifies_with_the_matching_public_key() {
    let dir = tempfile::tempdir().unwrap();
    let private = dir.path().join("chiave.priv");
    let public = dir.path().join("chiave.pub");
    let tarball = dir.path().join("artefatto.tar.gz");
    generate_key_pair(&private, &public).unwrap();
    write_sample_tarball(&tarball);

    sign_tarball(&private, &tarball).unwrap();

    verify_tarball(&public, &tarball).unwrap();
}

#[test]
fn signed_tarball_is_rejected_with_another_public_key() {
    let dir = tempfile::tempdir().unwrap();
    let private = dir.path().join("chiave.priv");
    let public = dir.path().join("chiave.pub");
    let other_private = dir.path().join("altra.priv");
    let other_public = dir.path().join("altra.pub");
    let tarball = dir.path().join("artefatto.tar.gz");
    generate_key_pair(&private, &public).unwrap();
    generate_key_pair(&other_private, &other_public).unwrap();
    write_sample_tarball(&tarball);
    sign_tarball(&private, &tarball).unwrap();

    assert!(verify_tarball(&other_public, &tarball).is_err());
}

#[test]
fn unsigned_tarball_is_rejected() {
    let dir = tempfile::tempdir().unwrap();
    let private = dir.path().join("chiave.priv");
    let public = dir.path().join("chiave.pub");
    let tarball = dir.path().join("artefatto.tar.gz");
    generate_key_pair(&private, &public).unwrap();
    write_sample_tarball(&tarball);

    assert!(verify_tarball(&public, &tarball).is_err());
}

#[test]
fn signed_tarball_still_extracts() {
    let dir = tempfile::tempdir().unwrap();
    let private = dir.path().join("chiave.priv");
    let public = dir.path().join("chiave.pub");
    let tarball = dir.path().join("artefatto.tar.gz");
    generate_key_pair(&private, &public).unwrap();
    write_sample_tarball(&tarball);
    sign_tarball(&private, &tarball).unwrap();

    let out = dir.path().join("estratto");
    std::fs::create_dir(&out).unwrap();
    let gz = flate2::read::GzDecoder::new(std::fs::File::open(&tarball).unwrap());
    tar::Archive::new(gz).unpack(&out).unwrap();

    assert_eq!(
        std::fs::read_to_string(out.join("marker.txt")).unwrap(),
        "contenuto di prova"
    );
}

#[test]
fn key_pair_files_have_expected_shape_and_permissions() {
    use base64::Engine;
    let dir = tempfile::tempdir().unwrap();
    let private = dir.path().join("chiave.priv");
    let public = dir.path().join("chiave.pub");

    let printed = generate_key_pair(&private, &public).unwrap();

    assert_eq!(std::fs::read(&private).unwrap().len(), 32);
    let public_bytes = std::fs::read(&public).unwrap();
    assert_eq!(public_bytes.len(), 32);
    // Stesso formato che `platform_config.public_keys` decodifica: base64
    // standard di 32 byte.
    let decoded = base64::engine::general_purpose::STANDARD
        .decode(&printed)
        .unwrap();
    assert_eq!(decoded, public_bytes);
    let mode = std::fs::metadata(&private).unwrap().permissions().mode();
    assert_eq!(
        mode & 0o077,
        0,
        "la chiave privata deve essere leggibile solo dal proprietario, mode={mode:o}"
    );
}

#[test]
fn key_generation_refuses_to_overwrite_existing_files() {
    let dir = tempfile::tempdir().unwrap();
    let private = dir.path().join("chiave.priv");
    let public = dir.path().join("chiave.pub");
    generate_key_pair(&private, &public).unwrap();
    let original = std::fs::read(&private).unwrap();

    assert!(generate_key_pair(&private, &public).is_err());

    assert_eq!(std::fs::read(&private).unwrap(), original);
}
```

Aggiungere `base64 = { workspace = true }` anche a `[dev-dependencies]` solo se il test non compila senza (è già una dipendenza normale del crate).

- [x] **Step 3: Eseguire e verificare che falliscono**

```bash
mkdir -p .superpowers/sdd/2026-10-04-asterisk-build/logs
cargo test --no-fail-fast -p yggdrasil-tools > .superpowers/sdd/2026-10-04-asterisk-build/logs/t1-red.log 2>&1; echo EXIT_CODE=$?
```

Expected: `EXIT_CODE=101` per errore di compilazione (le tre funzioni non esistono).

- [x] **Step 4: Implementare la libreria**

`crates/yggdrasil-tools/src/lib.rs` diventa:

```rust
//! Strumenti di sviluppo e rilascio di Yggdrasil. Oggi: generazione di chiavi
//! ed25519 e firma dei tarball nel formato zipsign per tar, lo stesso che
//! `yggdrasil-updater` verifica prima di installare.

use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use thiserror::Error;
use zipsign_api::{SigningKey, VerifyingKey};

#[derive(Debug, Error)]
pub enum ToolError {
    #[error("errore di I/O su {path}: {source}")]
    Io {
        path: String,
        source: std::io::Error,
    },

    #[error("il file {0} esiste già: non viene sovrascritto")]
    AlreadyExists(String),

    #[error("chiave non valida in {path}: attesi 32 byte, trovati {found}")]
    InvalidKeyLength { path: String, found: usize },

    #[error("chiave pubblica non valida in {0}")]
    InvalidPublicKey(String),

    #[error("firma del tarball fallita: {0}")]
    Sign(String),

    #[error("verifica della firma fallita: {0}")]
    Verify(String),
}

fn io_error(path: &Path, source: std::io::Error) -> ToolError {
    ToolError::Io {
        path: path.display().to_string(),
        source,
    }
}

fn read_key_bytes(path: &Path) -> Result<[u8; 32], ToolError> {
    let bytes = std::fs::read(path).map_err(|source| io_error(path, source))?;
    let found = bytes.len();
    bytes
        .try_into()
        .map_err(|_| ToolError::InvalidKeyLength {
            path: path.display().to_string(),
            found,
        })
}

/// Scrive `bytes` in un file nuovo con i permessi indicati. Fallisce se il
/// file esiste già: una chiave non viene mai sovrascritta.
fn write_new_file(path: &Path, bytes: &[u8], mode: u32) -> Result<(), ToolError> {
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(mode)
        .open(path)
        .map_err(|source| {
            if source.kind() == std::io::ErrorKind::AlreadyExists {
                ToolError::AlreadyExists(path.display().to_string())
            } else {
                io_error(path, source)
            }
        })?;
    file.write_all(bytes).map_err(|source| io_error(path, source))
}

/// Genera una coppia di chiavi ed25519. Scrive la privata (32 byte, `0600`)
/// e la pubblica (32 byte, `0644`) e ritorna la pubblica in base64 standard,
/// il formato di `platform_config.public_keys`.
pub fn generate_key_pair(private_path: &Path, public_path: &Path) -> Result<String, ToolError> {
    use base64::Engine;
    use rand::RngCore;

    if public_path.exists() {
        return Err(ToolError::AlreadyExists(public_path.display().to_string()));
    }

    let mut secret = [0u8; 32];
    rand::rngs::OsRng.fill_bytes(&mut secret);
    let signing_key = SigningKey::from_bytes(&secret);
    let public = signing_key.verifying_key().to_bytes();

    write_new_file(private_path, &secret, 0o600)?;
    write_new_file(public_path, &public, 0o644)?;

    Ok(base64::engine::general_purpose::STANDARD.encode(public))
}

/// Firma `tarball` sul posto. Scrive la versione firmata in un file
/// temporaneo accanto all'originale e lo rinomina: un errore a metà lascia
/// intatto il tarball non firmato.
pub fn sign_tarball(private_path: &Path, tarball: &Path) -> Result<(), ToolError> {
    let signing_key = SigningKey::from_bytes(&read_key_bytes(private_path)?);

    let mut input = std::fs::File::open(tarball).map_err(|source| io_error(tarball, source))?;
    let mut tmp_name = tarball.as_os_str().to_os_string();
    tmp_name.push(".signing.tmp");
    let tmp_path = std::path::PathBuf::from(tmp_name);

    let sign = || -> Result<(), ToolError> {
        let mut output = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(true)
            .open(&tmp_path)
            .map_err(|source| io_error(&tmp_path, source))?;
        zipsign_api::sign::copy_and_sign_tar(
            &mut input,
            &mut output,
            std::slice::from_ref(&signing_key),
            None,
        )
        .map_err(|error| ToolError::Sign(error.to_string()))?;
        output
            .sync_all()
            .map_err(|source| io_error(&tmp_path, source))?;
        std::fs::rename(&tmp_path, tarball).map_err(|source| io_error(tarball, source))
    };

    let result = sign();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp_path);
    }
    result
}

/// Verifica la firma di `tarball` con la chiave pubblica in `public_path`,
/// con la stessa funzione usata dall'updater.
pub fn verify_tarball(public_path: &Path, tarball: &Path) -> Result<(), ToolError> {
    let verifying_key = VerifyingKey::from_bytes(&read_key_bytes(public_path)?)
        .map_err(|_| ToolError::InvalidPublicKey(public_path.display().to_string()))?;
    let mut file = std::fs::File::open(tarball).map_err(|source| io_error(tarball, source))?;
    zipsign_api::verify::verify_tar(&mut file, &[verifying_key], None)
        .map(|_| ())
        .map_err(|error| ToolError::Verify(error.to_string()))
}
```

Se le firme reali di `copy_and_sign_tar` o `verify_tar` in `zipsign-api` 0.2 differiscono (leggere i sorgenti del crate in `~/.cargo/registry` o l'uso esistente in `crates/yggdrasil-updater/src/install.rs` e `crates/yggdrasil-updater/tests/install.rs`), adattare con la minima variazione che mantiene il comportamento descritto e riportarlo.

- [x] **Step 5: Implementare il binario**

Creare `crates/yggdrasil-tools/src/bin/yggdrasil-sign.rs`:

```rust
//! `yggdrasil-sign`: chiavi e firma dei tarball di rilascio.
//!
//!   yggdrasil-sign gen-key <file-privata> <file-pubblica>
//!   yggdrasil-sign sign    <file-privata> <tarball>
//!   yggdrasil-sign verify  <file-pubblica> <tarball>

use std::path::Path;
use std::process::ExitCode;

const USAGE: &str = "uso:\n  yggdrasil-sign gen-key <file-privata> <file-pubblica>\n  yggdrasil-sign sign <file-privata> <tarball>\n  yggdrasil-sign verify <file-pubblica> <tarball>";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [command, first, second] = args.as_slice() else {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    };
    let (first, second) = (Path::new(first), Path::new(second));

    let outcome = match command.as_str() {
        "gen-key" => yggdrasil_tools::generate_key_pair(first, second).map(|public_base64| {
            println!("{public_base64}");
        }),
        "sign" => yggdrasil_tools::sign_tarball(first, second),
        "verify" => yggdrasil_tools::verify_tarball(first, second),
        _ => {
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
    };

    match outcome {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("errore: {error}");
            ExitCode::FAILURE
        }
    }
}
```

`gen-key` stampa su stdout solo la chiave pubblica in base64. La chiave privata non viene mai stampata.

- [x] **Step 6: Verificare**

```bash
cargo test --no-fail-fast -p yggdrasil-tools > .superpowers/sdd/2026-10-04-asterisk-build/logs/t1-green.log 2>&1; echo EXIT_CODE=$?
cargo clippy -p yggdrasil-tools --all-targets -- -D warnings > .superpowers/sdd/2026-10-04-asterisk-build/logs/t1-clippy.log 2>&1; echo EXIT_CODE=$?
cargo fmt --all --check > .superpowers/sdd/2026-10-04-asterisk-build/logs/t1-fmt.log 2>&1; echo EXIT_CODE=$?
```

Expected: tre `EXIT_CODE=0`, 6 test passati. Se `cargo fmt --all --check` fallisce, eseguire `cargo fmt -p yggdrasil-tools` e nient'altro.

- [x] **Step 7: Commit**

```bash
git add crates/yggdrasil-tools Cargo.lock
git commit -m "feat: yggdrasil-sign, chiavi ed25519 e firma zipsign dei tarball"
```

---

### Task 2: Configurazione minima per un Asterisk reale (componente C, parte nota)

**Files:**
- Modify: `crates/yggdrasil-asterisk-supervisor/src/asterisk_config.rs`
- Test: `crates/yggdrasil-asterisk-supervisor/tests/asterisk_config.rs`
- Modify: `crates/yggdrasil-tools/Cargo.toml`
- Create: `crates/yggdrasil-tools/src/bin/yggdrasil-asterisk-config.rs`

**Interfaces:**
- Consumes: `yggdrasil_asterisk_supervisor::{SupervisorConfig, BackoffConfig, generate_minimal_config}`. Helper di test già presente: `test_config(config_dir: PathBuf) -> SupervisorConfig` (usa `data_dir` = genitore di `config_dir`, `version` = `"22.0.1"`).
- Produces (usato dal Task 4):
  - `generate_minimal_config` scrive `astmoddir => <data_dir>/versions/asterisk/<version>/modules`, scrive `modules.conf` e crea le directory di lavoro;
  - binario `yggdrasil-asterisk-config --data-dir <dir> --config-dir <dir> --version <v> --ari-port <porta> --ari-username <utente> --ari-password <password>`: genera la configurazione minima con il codice reale del supervisor. Uscita 0 a successo, 1 su errore, 2 su uso errato.

- [x] **Step 1: Scrivere i test che falliscono**

In fondo a `crates/yggdrasil-asterisk-supervisor/tests/asterisk_config.rs`:

```rust
#[test]
fn module_directory_points_into_the_installed_version() {
    let tmp = tempfile::tempdir().unwrap();
    let config_dir = tmp.path().join("etc");
    let config = test_config(config_dir.clone());

    generate_minimal_config(&config).unwrap();

    let content = std::fs::read_to_string(config_dir.join("asterisk.conf")).unwrap();
    let expected = format!(
        "astmoddir => {}",
        tmp.path()
            .join("versions")
            .join("asterisk")
            .join("22.0.1")
            .join("modules")
            .display()
    );
    assert!(
        content.lines().any(|line| line == expected),
        "atteso `{expected}` in asterisk.conf:\n{content}"
    );
    assert!(
        !content.contains("/usr/lib/asterisk/modules"),
        "astmoddir non deve più puntare ai moduli di sistema"
    );
}

#[test]
fn modules_conf_enables_autoload() {
    let tmp = tempfile::tempdir().unwrap();
    let config_dir = tmp.path().join("etc");
    let config = test_config(config_dir.clone());

    generate_minimal_config(&config).unwrap();

    let content = std::fs::read_to_string(config_dir.join("modules.conf")).unwrap();
    assert!(content.lines().any(|line| line == "[modules]"));
    assert!(content.lines().any(|line| line == "autoload = yes"));
}

#[test]
fn working_directories_are_created() {
    let tmp = tempfile::tempdir().unwrap();
    let config_dir = tmp.path().join("etc");
    let config = test_config(config_dir.clone());

    generate_minimal_config(&config).unwrap();

    let var = tmp.path().join("asterisk-var");
    for dir in [var.clone(), var.join("spool"), var.join("run"), var.join("log")] {
        assert!(dir.is_dir(), "directory di lavoro mancante: {}", dir.display());
    }
}
```

- [x] **Step 2: Eseguire e verificare che falliscono**

```bash
mkdir -p .superpowers/sdd/2026-10-04-asterisk-build/logs
cargo test --no-fail-fast -p yggdrasil-asterisk-supervisor --test asterisk_config > .superpowers/sdd/2026-10-04-asterisk-build/logs/t2-red.log 2>&1; echo EXIT_CODE=$?
```

Expected: `EXIT_CODE=101`; falliscono i tre test nuovi, gli altri passano.

- [x] **Step 3: Implementare**

In `crates/yggdrasil-asterisk-supervisor/src/asterisk_config.rs`, dentro `generate_minimal_config`:

Dopo `let astvarlibdir = …;` aggiungere:

```rust
    // Un Asterisk installato dall'updater vive in
    // `<data_dir>/versions/asterisk/<version>/`, con i moduli in `modules/`:
    // la directory dei moduli segue la versione configurata, non un percorso
    // di sistema.
    let astmoddir = config
        .data_dir
        .join("versions")
        .join("asterisk")
        .join(&config.version)
        .join("modules")
        .display()
        .to_string();

    // Asterisk non crea da sé le directory di lavoro dichiarate qui sotto.
    for dir in ["", "spool", "run", "log"] {
        std::fs::create_dir_all(config.data_dir.join("asterisk-var").join(dir))?;
    }
```

Nel `format!` di `asterisk.conf` la riga `astmoddir => /usr/lib/asterisk/modules\n\` diventa `astmoddir => {astmoddir}\n\`.

Dopo la scrittura di `asterisk.conf` aggiungere:

```rust
    std::fs::write(
        config.config_dir.join("modules.conf"),
        "; Generato da yggdrasil-asterisk-supervisor — senza questo file Asterisk\n\
         ; non carica alcun modulo.\n\
         [modules]\n\
         autoload = yes\n",
    )?;
```

Se un test esistente del crate (`tests/asterisk_config.rs` o i moduli `tests` in `src/`) asserisce il vecchio valore di `astmoddir`, aggiornarlo al nuovo e riportarlo.

- [x] **Step 4: Binario che genera la configurazione**

In `crates/yggdrasil-tools/Cargo.toml`, in `[dependencies]`, aggiungere:

```toml
yggdrasil-asterisk-supervisor = { workspace = true }
```

Se `yggdrasil-asterisk-supervisor` non è elencato in `[workspace.dependencies]` del `Cargo.toml` di workspace, usare la forma con cui gli altri crate lo dichiarano (per esempio in `crates/yggdrasil-server/Cargo.toml`) e riportarlo.

Creare `crates/yggdrasil-tools/src/bin/yggdrasil-asterisk-config.rs`:

```rust
//! `yggdrasil-asterisk-config`: genera la configurazione minima di Asterisk
//! con lo stesso codice del supervisor. Serve allo smoke test della build:
//! la configurazione provata è quella reale, non una copia scritta a mano.
//!
//!   yggdrasil-asterisk-config --data-dir <dir> --config-dir <dir> \
//!       --version <v> --ari-port <porta> --ari-username <u> --ari-password <p>

use std::collections::HashMap;
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;
use yggdrasil_asterisk_supervisor::{BackoffConfig, SupervisorConfig, generate_minimal_config};

const USAGE: &str = "uso: yggdrasil-asterisk-config --data-dir <dir> --config-dir <dir> --version <v> --ari-port <porta> --ari-username <utente> --ari-password <password>";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut options: HashMap<String, String> = HashMap::new();
    for pair in args.chunks(2) {
        let [name, value] = pair else {
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        };
        options.insert(name.clone(), value.clone());
    }
    let get = |name: &str| options.get(name).cloned();

    let (Some(data_dir), Some(config_dir), Some(version), Some(port), Some(user), Some(password)) = (
        get("--data-dir"),
        get("--config-dir"),
        get("--version"),
        get("--ari-port"),
        get("--ari-username"),
        get("--ari-password"),
    ) else {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    };
    let Ok(ari_port) = port.parse::<u16>() else {
        eprintln!("--ari-port deve essere un numero di porta valido");
        return ExitCode::from(2);
    };

    let config = SupervisorConfig {
        data_dir: PathBuf::from(data_dir),
        config_dir: PathBuf::from(config_dir),
        // Non usati da `generate_minimal_config`: valori di comodo.
        download_url: String::new(),
        public_keys: Vec::new(),
        version,
        ari_port,
        ari_username: user,
        ari_password: password,
        health_check_interval: Duration::from_secs(5),
        max_consecutive_health_check_failures: 3,
        restart_backoff: BackoffConfig {
            initial_delay: Duration::from_secs(1),
            max_delay: Duration::from_secs(30),
            multiplier: 2.0,
        },
    };

    match generate_minimal_config(&config) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("errore: {error}");
            ExitCode::FAILURE
        }
    }
}
```

- [x] **Step 5: Verificare**

```bash
cargo test --no-fail-fast -p yggdrasil-asterisk-supervisor -- --test-threads=1 > .superpowers/sdd/2026-10-04-asterisk-build/logs/t2-green.log 2>&1; echo EXIT_CODE=$?
cargo build -p yggdrasil-tools --bin yggdrasil-asterisk-config > .superpowers/sdd/2026-10-04-asterisk-build/logs/t2-build.log 2>&1; echo EXIT_CODE=$?
mkdir -p asterisk-build/dist/t2-check
target/debug/yggdrasil-asterisk-config --data-dir "$PWD/asterisk-build/dist/t2-check/data" --config-dir "$PWD/asterisk-build/dist/t2-check/etc" --version 22.0.1 --ari-port 8088 --ari-username prova --ari-password segreto > .superpowers/sdd/2026-10-04-asterisk-build/logs/t2-run.log 2>&1; echo EXIT_CODE=$?
ls asterisk-build/dist/t2-check/etc
rm -rf asterisk-build/dist/t2-check
cargo clippy -p yggdrasil-asterisk-supervisor -p yggdrasil-tools --all-targets -- -D warnings > .superpowers/sdd/2026-10-04-asterisk-build/logs/t2-clippy.log 2>&1; echo EXIT_CODE=$?
cargo fmt --all --check > .superpowers/sdd/2026-10-04-asterisk-build/logs/t2-fmt.log 2>&1; echo EXIT_CODE=$?
```

Expected: tutti `EXIT_CODE=0`; `ls` elenca `ari.conf asterisk.conf http.conf modules.conf`. Il `rm -rf` riguarda solo la directory appena creata sotto `asterisk-build/dist/`. `asterisk-build/dist/` non è ancora git-ignored (lo sarà dal Task 3): non aggiungerla al commit.

- [x] **Step 6: Commit**

```bash
git add crates/yggdrasil-asterisk-supervisor/src/asterisk_config.rs crates/yggdrasil-asterisk-supervisor/tests/asterisk_config.rs crates/yggdrasil-tools Cargo.lock
git commit -m "fix: configurazione minima per un Asterisk installato dall'updater (astmoddir, modules.conf, directory di lavoro)"
```

---

### Task 3: Script di build del tarball (componente B)

**Files:**
- Modify: `.gitignore`
- Create: `asterisk-build/versions.env`
- Create: `asterisk-build/build.sh`
- Create: `asterisk-build/container-build.sh`

**Interfaces:**
- Consumes: binario `yggdrasil-sign` (Task 1): `sign <file-privata> <tarball>`.
- Produces (usato dal Task 4):
  - `asterisk-build/dist/asterisk-<ASTERISK_VERSION>-linux-x86_64.tar.gz`, firmato, con `asterisk` alla radice, `lib/`, `modules/`;
  - `asterisk-build/dist/asterisk-<ASTERISK_VERSION>-linux-x86_64.runtime-deps.txt`: righe che iniziano con `#` sono commenti; ogni altra riga è il nome di un pacchetto Debian 12 richiesto a runtime;
  - `asterisk-build/versions.env` con le variabili `ASTERISK_VERSION`, `ASTERISK_SOURCE_URL`, `ASTERISK_SOURCE_SHA256`, `DEBIAN_IMAGE`, `DEBIAN_SLIM_IMAGE`.

Questo task è esplorativo: Asterisk non è mai stato compilato in questo ambiente. Gli script qui sotto sono il punto di partenza. Se un passo fallisce, leggere l'errore, applicare la correzione più piccola che mantiene il risultato descritto in "Produces", e registrare nel report ogni correzione con l'errore che l'ha motivata. La build dura 10–20 minuti e richiede rete e Docker: usare un timeout ampio e mandare l'output su file.

- [x] **Step 1: Ignorare gli artefatti**

Aggiungere in fondo a `.gitignore`:

```
/asterisk-build/dist
```

- [x] **Step 2: Fissare versioni e digest con valori reali**

Ottenere i valori con questi comandi (output su file sotto `.superpowers/sdd/2026-10-04-asterisk-build/logs/`), senza inventarne nessuno:

```bash
mkdir -p .superpowers/sdd/2026-10-04-asterisk-build/logs asterisk-build/dist
curl -fsSL https://downloads.asterisk.org/pub/telephony/asterisk/ -o .superpowers/sdd/2026-10-04-asterisk-build/logs/t3-index.html; echo EXIT_CODE=$?
grep -o 'asterisk-22\.[0-9]*\.[0-9]*\.tar\.gz' .superpowers/sdd/2026-10-04-asterisk-build/logs/t3-index.html
```

Scegliere la versione 22.x.y più alta elencata (non `-rc`, non `certified`). Poi, con `V` = quella versione:

```bash
curl -fsSL "https://downloads.asterisk.org/pub/telephony/asterisk/asterisk-$V.tar.gz" -o "asterisk-build/dist/asterisk-$V.src.tar.gz"; echo EXIT_CODE=$?
sha256sum "asterisk-build/dist/asterisk-$V.src.tar.gz"
curl -fsSL "https://downloads.asterisk.org/pub/telephony/asterisk/asterisk-$V.sha256"; echo EXIT_CODE=$?
docker pull debian:12 > .superpowers/sdd/2026-10-04-asterisk-build/logs/t3-pull.log 2>&1; echo EXIT_CODE=$?
docker pull debian:12-slim >> .superpowers/sdd/2026-10-04-asterisk-build/logs/t3-pull.log 2>&1; echo EXIT_CODE=$?
docker inspect --format '{{index .RepoDigests 0}}' debian:12
docker inspect --format '{{index .RepoDigests 0}}' debian:12-slim
```

L'hash calcolato localmente deve coincidere con quello pubblicato nel file `.sha256` ufficiale: se non coincide o il file non esiste, fermarsi e riportare BLOCKED. Se l'indice o la rete non sono raggiungibili, riportare BLOCKED con l'errore.

Creare `asterisk-build/versions.env` con i valori ottenuti:

```bash
# Versioni fissate per la build di Asterisk. Aggiornare tutti i valori insieme.
# ASTERISK_SOURCE_SHA256: da https://downloads.asterisk.org/pub/telephony/asterisk/asterisk-<versione>.sha256
# Digest delle immagini: `docker inspect --format '{{index .RepoDigests 0}}' <immagine>`
ASTERISK_VERSION=<versione ottenuta, es. 22.x.y>
ASTERISK_SOURCE_URL=https://downloads.asterisk.org/pub/telephony/asterisk/asterisk-${ASTERISK_VERSION}.tar.gz
ASTERISK_SOURCE_SHA256=<sha256 ottenuto>
DEBIAN_IMAGE=<valore di RepoDigests per debian:12, forma debian@sha256:…>
DEBIAN_SLIM_IMAGE=<valore di RepoDigests per debian:12-slim, forma debian@sha256:…>
```

Le parti tra `<…>` vanno sostituite con i valori reali: il file committato non deve contenere parentesi angolari.

- [x] **Step 3: Script eseguito dentro il container**

Creare `asterisk-build/container-build.sh` (eseguibile):

```bash
#!/usr/bin/env bash
# Eseguito DENTRO il container di build (debian:12), come root.
# Variabili attese: ASTERISK_VERSION, ASTERISK_SOURCE_URL,
# ASTERISK_SOURCE_SHA256, ARTIFACT_NAME, HOST_UID, HOST_GID. Output in /out.
set -euo pipefail

REQUIRED_MODULES="chan_pjsip res_pjsip res_pjsip_session res_ari res_ari_asterisk res_http_websocket res_stasis app_dial app_queue pbx_config"

export DEBIAN_FRONTEND=noninteractive
apt-get update
apt-get install -y --no-install-recommends ca-certificates curl build-essential patchelf file

mkdir -p /work/src
cd /work
curl -fsSL -o asterisk.tar.gz "$ASTERISK_SOURCE_URL"
echo "$ASTERISK_SOURCE_SHA256  asterisk.tar.gz" | sha256sum -c -
tar -xzf asterisk.tar.gz -C src --strip-components=1
cd src

contrib/scripts/install_prereq install
./configure --prefix=/opt/asterisk --with-jansson-bundled --with-pjproject-bundled
make menuselect.makeopts
enable_args=""
for module in $REQUIRED_MODULES; do
    enable_args="$enable_args --enable $module"
done
# shellcheck disable=SC2086
menuselect/menuselect $enable_args menuselect.makeopts
make -j"$(nproc)"
make install DESTDIR=/stage

# Layout del tarball: `asterisk` alla radice, `lib/`, `modules/`.
pkg=/work/pkg
mkdir -p "$pkg/lib" "$pkg/modules"
cp /stage/opt/asterisk/sbin/asterisk "$pkg/asterisk"
cp -a /stage/opt/asterisk/lib/libasterisk*.so* "$pkg/lib/"
cp /stage/opt/asterisk/lib/asterisk/modules/*.so "$pkg/modules/"

for module in $REQUIRED_MODULES; do
    if [ ! -f "$pkg/modules/$module.so" ]; then
        echo "modulo richiesto non compilato: $module" >&2
        exit 1
    fi
done

# Rilocabilità: librerie cercate rispetto alla posizione del file.
patchelf --set-rpath '$ORIGIN/lib' "$pkg/asterisk"
for lib in "$pkg"/lib/*.so*; do
    [ -L "$lib" ] || patchelf --set-rpath '$ORIGIN' "$lib"
done
for module in "$pkg"/modules/*.so; do
    patchelf --set-rpath '$ORIGIN/../lib' "$module"
done

# Librerie di sistema richieste a runtime e pacchetti che le forniscono.
deps_file="/out/$ARTIFACT_NAME.runtime-deps.txt"
{
    echo "# Pacchetti Debian 12 richiesti a runtime da Asterisk $ASTERISK_VERSION."
    echo "# Generato da asterisk-build/container-build.sh con ldd + dpkg -S."
    ldd "$pkg/asterisk" "$pkg"/modules/*.so "$pkg"/lib/*.so* 2>/dev/null \
        | awk '/=> \// { print $3 }' \
        | sort -u \
        | grep -v "^$pkg/" \
        | while read -r library; do
            dpkg -S "$(readlink -f "$library")" 2>/dev/null | cut -d: -f1
        done \
        | sort -u
} > "$deps_file"

tar -C "$pkg" -czf "/out/$ARTIFACT_NAME.tar.gz" .
chown "$HOST_UID:$HOST_GID" "/out/$ARTIFACT_NAME.tar.gz" "$deps_file"
```

- [x] **Step 4: Script sull'host**

Creare `asterisk-build/build.sh` (eseguibile):

```bash
#!/usr/bin/env bash
# Compila Asterisk in un container e produce il tarball firmato in
# asterisk-build/dist/. Richiede Docker, rete e la chiave privata di firma:
#   YGGDRASIL_SIGNING_KEY=/percorso/chiave.priv asterisk-build/build.sh
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$here/.." && pwd)

if [ -z "${YGGDRASIL_SIGNING_KEY:-}" ]; then
    echo "YGGDRASIL_SIGNING_KEY non impostata: indicare il percorso della chiave privata di firma" >&2
    exit 1
fi
if [ ! -f "$YGGDRASIL_SIGNING_KEY" ]; then
    echo "YGGDRASIL_SIGNING_KEY punta a un file inesistente: $YGGDRASIL_SIGNING_KEY" >&2
    exit 1
fi

# shellcheck source=versions.env
. "$here/versions.env"

dist="$here/dist"
mkdir -p "$dist"
artifact="asterisk-${ASTERISK_VERSION}-linux-x86_64"

docker run --rm \
    -v "$here/container-build.sh:/container-build.sh:ro" \
    -v "$dist:/out" \
    -e ASTERISK_VERSION="$ASTERISK_VERSION" \
    -e ASTERISK_SOURCE_URL="$ASTERISK_SOURCE_URL" \
    -e ASTERISK_SOURCE_SHA256="$ASTERISK_SOURCE_SHA256" \
    -e ARTIFACT_NAME="$artifact" \
    -e HOST_UID="$(id -u)" \
    -e HOST_GID="$(id -g)" \
    "$DEBIAN_IMAGE" \
    bash /container-build.sh

cargo run --quiet --manifest-path "$repo/Cargo.toml" -p yggdrasil-tools --bin yggdrasil-sign -- \
    sign "$YGGDRASIL_SIGNING_KEY" "$dist/$artifact.tar.gz"

echo "tarball firmato: $dist/$artifact.tar.gz"
echo "prerequisiti di runtime: $dist/$artifact.runtime-deps.txt"
```

- [x] **Step 5: Controlli rapidi, prima della build lunga**

```bash
chmod +x asterisk-build/build.sh asterisk-build/container-build.sh
bash -n asterisk-build/build.sh; echo EXIT_CODE=$?
bash -n asterisk-build/container-build.sh; echo EXIT_CODE=$?
env -u YGGDRASIL_SIGNING_KEY asterisk-build/build.sh > .superpowers/sdd/2026-10-04-asterisk-build/logs/t3-nokey.log 2>&1; echo EXIT_CODE=$?
YGGDRASIL_SIGNING_KEY=/percorso/inesistente asterisk-build/build.sh > .superpowers/sdd/2026-10-04-asterisk-build/logs/t3-badkey.log 2>&1; echo EXIT_CODE=$?
```

Expected: i due `bash -n` danno `EXIT_CODE=0`; le due esecuzioni senza chiave valida danno `EXIT_CODE=1`, con il messaggio che nomina `YGGDRASIL_SIGNING_KEY` nel log e senza avviare alcun container.

- [x] **Step 6: Chiave di sviluppo e build reale**

La chiave di sviluppo va FUORI dal repository. Usare la directory `~/.config/yggdrasil-dev/` dell'utente:

```bash
mkdir -p "$HOME/.config/yggdrasil-dev"
ls "$HOME/.config/yggdrasil-dev"
```

Se `asterisk-signing.priv` non esiste ancora, generarla:

```bash
cargo run --quiet -p yggdrasil-tools --bin yggdrasil-sign -- gen-key "$HOME/.config/yggdrasil-dev/asterisk-signing.priv" "$HOME/.config/yggdrasil-dev/asterisk-signing.pub" > .superpowers/sdd/2026-10-04-asterisk-build/logs/t3-genkey.log 2>&1; echo EXIT_CODE=$?
```

Se esiste già, riusarla senza rigenerarla. Poi la build:

```bash
YGGDRASIL_SIGNING_KEY="$HOME/.config/yggdrasil-dev/asterisk-signing.priv" asterisk-build/build.sh > .superpowers/sdd/2026-10-04-asterisk-build/logs/t3-build.log 2>&1; echo EXIT_CODE=$?
```

Expected: `EXIT_CODE=0`. In caso di errore: leggere la coda del log, correggere lo script, rieseguire. Ogni correzione va nel report con l'errore che l'ha motivata. Fermarsi con BLOCKED se dopo un numero ragionevole di tentativi (indicativamente 6 build) non si arriva al tarball, riportando l'ultimo errore.

- [x] **Step 7: Verificare l'artefatto**

Con `A` = `asterisk-build/dist/asterisk-<ASTERISK_VERSION>-linux-x86_64`:

```bash
ls -l "$A.tar.gz" "$A.runtime-deps.txt"
cargo run --quiet -p yggdrasil-tools --bin yggdrasil-sign -- verify "$HOME/.config/yggdrasil-dev/asterisk-signing.pub" "$A.tar.gz"; echo EXIT_CODE=$?
cat "$A.runtime-deps.txt"
git status --short
```

Expected: i due file esistono; `verify` dà `EXIT_CODE=0`; `runtime-deps.txt` elenca almeno un pacchetto; `git status --short` non mostra nulla sotto `asterisk-build/dist/` né alcun file di chiave. Riportare dimensione del tarball ed elenco dei pacchetti.

- [x] **Step 8: Commit**

```bash
git add .gitignore asterisk-build/versions.env asterisk-build/build.sh asterisk-build/container-build.sh
git commit -m "feat: script di build del tarball firmato di Asterisk 22 in container Debian 12"
```

---

### Task 4: Smoke test in container pulito (componente D e parte da scoprire di C)

**Files:**
- Create: `asterisk-build/smoke-test.sh`
- Create: `asterisk-build/container-smoke.sh`
- Modify (solo se lo smoke test lo richiede): `crates/yggdrasil-asterisk-supervisor/src/asterisk_config.rs`, `crates/yggdrasil-asterisk-supervisor/tests/asterisk_config.rs`, `asterisk-build/container-build.sh`

**Interfaces:**
- Consumes: tarball e `runtime-deps.txt` del Task 3; `asterisk-build/versions.env` (`ASTERISK_VERSION`, `DEBIAN_SLIM_IMAGE`); binari `yggdrasil-sign verify <pubblica> <tarball>` (Task 1) e `yggdrasil-asterisk-config --data-dir … --config-dir … --version … --ari-port … --ari-username … --ari-password …` (Task 2).
- Produces: `asterisk-build/smoke-test.sh`, codice di uscita 0 solo se ARI risponde 200. Variabile richiesta: `YGGDRASIL_VERIFY_KEY` (percorso della chiave pubblica).

Anche questo task è esplorativo: lo smoke test dirà quali file di configurazione e directory mancano a un Asterisk reale. Per ogni mancanza: aggiungere prima un test in `tests/asterisk_config.rs` che fallisce, poi la modifica in `generate_minimal_config`, poi rieseguire lo smoke test. Le correzioni che riguardano il contenuto del tarball vanno in `container-build.sh`, seguite da una nuova build (Task 3, Step 6). Registrare ogni scoperta nel report: sintomo nel log di Asterisk, causa, modifica.

- [x] **Step 1: Script eseguito dentro il container pulito**

Creare `asterisk-build/container-smoke.sh` (eseguibile):

```bash
#!/usr/bin/env bash
# Eseguito DENTRO il container pulito (debian:12-slim), come root.
# Variabili attese: WORK (directory montata allo stesso percorso dell'host),
# ASTERISK_VERSION, ARI_PORT, ARI_USER, ARI_PASSWORD, HOST_UID, HOST_GID,
# RUNTIME_PACKAGES (nomi separati da spazi).
set -euo pipefail

export DEBIAN_FRONTEND=noninteractive
apt-get update
# shellcheck disable=SC2086
apt-get install -y --no-install-recommends ca-certificates curl util-linux $RUNTIME_PACKAGES

install_dir="$WORK/data/versions/asterisk/$ASTERISK_VERSION"
log="$WORK/asterisk-stdout.log"

# Avvio come utente non root, con lo stesso comando del supervisor.
setpriv --reuid="$HOST_UID" --regid="$HOST_GID" --clear-groups \
    "$install_dir/asterisk" -C "$WORK/etc/asterisk.conf" -f > "$log" 2>&1 &
asterisk_pid=$!

status=000
for _ in $(seq 1 60); do
    if ! kill -0 "$asterisk_pid" 2>/dev/null; then
        echo "Asterisk è terminato prima di rispondere su ARI" >&2
        break
    fi
    status=$(curl -s -o /dev/null -w '%{http_code}' --max-time 2 \
        -u "$ARI_USER:$ARI_PASSWORD" \
        "http://127.0.0.1:$ARI_PORT/ari/asterisk/info" || true)
    if [ "$status" = "200" ]; then
        break
    fi
    sleep 1
done

unauthorized=$(curl -s -o /dev/null -w '%{http_code}' --max-time 2 \
    -u "$ARI_USER:password-sbagliata" \
    "http://127.0.0.1:$ARI_PORT/ari/asterisk/info" || true)

kill "$asterisk_pid" 2>/dev/null || true
wait "$asterisk_pid" 2>/dev/null || true

if [ "$status" != "200" ]; then
    echo "ARI non ha risposto 200 (ultimo stato: $status). Log di Asterisk:" >&2
    cat "$log" >&2
    find "$WORK/data/asterisk-var/log" -type f -exec sh -c 'echo "== $1" >&2; cat "$1" >&2' _ {} \; 2>/dev/null || true
    exit 1
fi
if [ "$unauthorized" != "401" ]; then
    echo "ARI con password sbagliata deve rispondere 401, ha risposto $unauthorized" >&2
    exit 1
fi
echo "ARI risponde 200 con le credenziali configurate e 401 con credenziali sbagliate"
```

- [x] **Step 2: Script sull'host**

Creare `asterisk-build/smoke-test.sh` (eseguibile):

```bash
#!/usr/bin/env bash
# Verifica il tarball prodotto da build.sh: firma, estrazione, avvio in un
# container Debian 12 pulito con la configurazione generata dal codice reale
# del supervisor, risposta di ARI.
#   YGGDRASIL_VERIFY_KEY=/percorso/chiave.pub asterisk-build/smoke-test.sh
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$here/.." && pwd)

if [ -z "${YGGDRASIL_VERIFY_KEY:-}" ] || [ ! -f "$YGGDRASIL_VERIFY_KEY" ]; then
    echo "YGGDRASIL_VERIFY_KEY deve indicare il file della chiave pubblica di firma" >&2
    exit 1
fi

# shellcheck source=versions.env
. "$here/versions.env"

artifact="asterisk-${ASTERISK_VERSION}-linux-x86_64"
tarball="$here/dist/$artifact.tar.gz"
deps="$here/dist/$artifact.runtime-deps.txt"
if [ ! -f "$tarball" ] || [ ! -f "$deps" ]; then
    echo "artefatti mancanti in $here/dist: eseguire prima build.sh" >&2
    exit 1
fi

run_tool() {
    cargo run --quiet --manifest-path "$repo/Cargo.toml" -p yggdrasil-tools --bin "$1" -- "${@:2}"
}

run_tool yggdrasil-sign verify "$YGGDRASIL_VERIFY_KEY" "$tarball"

work=$(mktemp -d "$here/dist/smoke.XXXXXX")
cleanup() { rm -rf "$work"; }
trap cleanup EXIT

install_dir="$work/data/versions/asterisk/$ASTERISK_VERSION"
mkdir -p "$install_dir"
# Il tarball firmato ha dati dopo il flusso gzip (la firma): gzip li segnala
# con codice 2, che qui non è un errore.
gzip -dc "$tarball" 2>/dev/null | tar -x -C "$install_dir" || true
if [ ! -x "$install_dir/asterisk" ]; then
    echo "estrazione fallita: $install_dir/asterisk assente o non eseguibile" >&2
    exit 1
fi

ari_port=8088
ari_user=smoke
ari_password=smoke-password
run_tool yggdrasil-asterisk-config \
    --data-dir "$work/data" --config-dir "$work/etc" \
    --version "$ASTERISK_VERSION" \
    --ari-port "$ari_port" --ari-username "$ari_user" --ari-password "$ari_password"

packages=$(grep -v '^#' "$deps" | tr '\n' ' ')

docker run --rm \
    -v "$here/container-smoke.sh:/container-smoke.sh:ro" \
    -v "$work:$work" \
    -e WORK="$work" \
    -e ASTERISK_VERSION="$ASTERISK_VERSION" \
    -e ARI_PORT="$ari_port" \
    -e ARI_USER="$ari_user" \
    -e ARI_PASSWORD="$ari_password" \
    -e HOST_UID="$(id -u)" \
    -e HOST_GID="$(id -g)" \
    -e RUNTIME_PACKAGES="$packages" \
    "$DEBIAN_SLIM_IMAGE" \
    bash /container-smoke.sh
```

La directory di lavoro è montata nel container allo stesso percorso dell'host, perché `asterisk.conf` contiene percorsi assoluti.

- [x] **Step 3: Eseguire lo smoke test e iterare**

```bash
chmod +x asterisk-build/smoke-test.sh asterisk-build/container-smoke.sh
bash -n asterisk-build/smoke-test.sh; echo EXIT_CODE=$?
bash -n asterisk-build/container-smoke.sh; echo EXIT_CODE=$?
mkdir -p .superpowers/sdd/2026-10-04-asterisk-build/logs
YGGDRASIL_VERIFY_KEY="$HOME/.config/yggdrasil-dev/asterisk-signing.pub" asterisk-build/smoke-test.sh > .superpowers/sdd/2026-10-04-asterisk-build/logs/t4-smoke-1.log 2>&1; echo EXIT_CODE=$?
```

Numerare i log dei tentativi (`t4-smoke-1.log`, `t4-smoke-2.log`, …). Per ogni fallimento:
1. leggere il log di Asterisk in fondo al file;
2. se manca un file di configurazione o una directory: aggiungere un test che fallisce in `crates/yggdrasil-asterisk-supervisor/tests/asterisk_config.rs`, poi la modifica in `generate_minimal_config`, poi `cargo test --no-fail-fast -p yggdrasil-asterisk-supervisor --test asterisk_config` (log su file);
3. se manca una libreria o un modulo nel tarball: correggere `container-build.sh` e rieseguire la build (Task 3, Step 6);
4. se un modulo fallisce il caricamento per configurazione assente ma ARI parte comunque, non è un fallimento: annotarlo nel report;
5. rieseguire lo smoke test.

Non indebolire le condizioni di successo dello script (ARI 200 con le credenziali giuste, 401 con quelle sbagliate) per farlo passare. Fermarsi con BLOCKED se dopo un numero ragionevole di tentativi (indicativamente 8) ARI non risponde 200, riportando l'ultimo log.

- [x] **Step 4: Controllo del fallimento**

Dimostrare che lo smoke test fallisce quando deve. Eseguirlo con una chiave pubblica diversa da quella di firma:

```bash
cargo run --quiet -p yggdrasil-tools --bin yggdrasil-sign -- gen-key asterisk-build/dist/altra.priv asterisk-build/dist/altra.pub > .superpowers/sdd/2026-10-04-asterisk-build/logs/t4-otherkey.log 2>&1; echo EXIT_CODE=$?
YGGDRASIL_VERIFY_KEY="$PWD/asterisk-build/dist/altra.pub" asterisk-build/smoke-test.sh > .superpowers/sdd/2026-10-04-asterisk-build/logs/t4-smoke-wrongkey.log 2>&1; echo EXIT_CODE=$?
rm -f asterisk-build/dist/altra.priv asterisk-build/dist/altra.pub
docker ps --format '{{.Image}} {{.Status}}'
```

Expected: lo smoke test con la chiave sbagliata dà `EXIT_CODE` diverso da 0 con `verifica della firma fallita` nel log, senza avviare il container. `docker ps` non mostra container dello smoke test rimasti in esecuzione.

- [x] **Step 5: Verifica finale del task**

```bash
YGGDRASIL_VERIFY_KEY="$HOME/.config/yggdrasil-dev/asterisk-signing.pub" asterisk-build/smoke-test.sh > .superpowers/sdd/2026-10-04-asterisk-build/logs/t4-smoke-final.log 2>&1; echo EXIT_CODE=$?
cargo test --no-fail-fast -p yggdrasil-asterisk-supervisor -p yggdrasil-tools -- --test-threads=1 > .superpowers/sdd/2026-10-04-asterisk-build/logs/t4-tests.log 2>&1; echo EXIT_CODE=$?
cargo clippy -p yggdrasil-asterisk-supervisor -p yggdrasil-tools --all-targets -- -D warnings > .superpowers/sdd/2026-10-04-asterisk-build/logs/t4-clippy.log 2>&1; echo EXIT_CODE=$?
cargo fmt --all --check > .superpowers/sdd/2026-10-04-asterisk-build/logs/t4-fmt.log 2>&1; echo EXIT_CODE=$?
git status --short
```

Expected: tutti `EXIT_CODE=0`; il log finale termina con `ARI risponde 200 con le credenziali configurate e 401 con credenziali sbagliate`; `git status --short` mostra solo i file di questo task.

- [x] **Step 6: Commit**

```bash
git add asterisk-build/smoke-test.sh asterisk-build/container-smoke.sh asterisk-build/container-build.sh crates/yggdrasil-asterisk-supervisor
git commit -m "feat: smoke test del tarball di Asterisk in container pulito, configurazione minima completata"
```

Aggiungere al commit solo i file realmente modificati.

---

### Task 5: Documentazione e verifica finale

**Files:**
- Modify: `asterisk-build/README.md`
- Modify: `docs/progress/STATE.md`
- Modify: `docs/progress/JOURNAL.md`

**Interfaces:**
- Consumes: i commit dei Task 1–4 e i report dei Task 3 e 4 (`.superpowers/sdd/2026-10-04-asterisk-build/task-3-report.md`, `task-4-report.md`) per versione, pacchetti di runtime e scoperte.
- Produces: niente.

- [x] **Step 1: Suite completa, clippy, fmt, controllo `unwrap`**

```bash
mkdir -p .superpowers/sdd/2026-10-04-asterisk-build/logs
cargo test --workspace -- --test-threads=1 > .superpowers/sdd/2026-10-04-asterisk-build/logs/t5-suite.log 2>&1; echo EXIT_CODE=$?
cargo clippy --workspace --all-targets -- -D warnings > .superpowers/sdd/2026-10-04-asterisk-build/logs/t5-clippy.log 2>&1; echo EXIT_CODE=$?
cargo fmt --all --check > .superpowers/sdd/2026-10-04-asterisk-build/logs/t5-fmt.log 2>&1; echo EXIT_CODE=$?
git diff $(git merge-base develop HEAD)..HEAD -- 'crates/*/src' > .superpowers/sdd/2026-10-04-asterisk-build/logs/t5-src.diff; echo EXIT_CODE=$?
grep -n '^+.*\(\.unwrap()\|\.expect(\|panic!(\)' .superpowers/sdd/2026-10-04-asterisk-build/logs/t5-src.diff; echo EXIT_CODE=$?
```

Expected: i primi quattro `EXIT_CODE=0`; l'ultimo `grep` non stampa righe (`EXIT_CODE=1`). Calcolare il totale dei test sommando i `N passed` delle righe `test result:`: è superiore a 322 (almeno 6 nuovi in `yggdrasil-tools` e 3 in `yggdrasil-asterisk-supervisor`); riportare il numero esatto. Se un test fallisce o clippy/fmt non sono puliti: non toccare i documenti, riportare BLOCKED.

- [x] **Step 2: `asterisk-build/README.md`**

Sostituire il contenuto con una guida in italiano che contenga, con i valori reali presi da `versions.env` e dai report dei Task 3 e 4:
- cosa produce la directory (tarball firmato, layout `asterisk` / `lib/` / `modules/`, file dei prerequisiti di runtime) e su quali sistemi gira (glibc ≥ 2.36: Debian 12 e successivi, Ubuntu 24.04 e successivi, Arch);
- prerequisiti per eseguire la build: Docker, rete, toolchain Rust del workspace, tempo indicativo misurato nel Task 3;
- generazione della coppia di chiavi: `cargo run -p yggdrasil-tools --bin yggdrasil-sign -- gen-key <privata> <pubblica>`, con l'avvertenza che la chiave privata resta fuori dal repository e non va mai committata;
- build: `YGGDRASIL_SIGNING_KEY=<privata> asterisk-build/build.sh`;
- smoke test: `YGGDRASIL_VERIFY_KEY=<pubblica> asterisk-build/smoke-test.sh`, e cosa verifica;
- come aggiornare la versione: i cinque valori di `versions.env` e i comandi per ottenerli;
- come usare l'artefatto: pubblicare il tarball a un URL raggiungibile e impostare nel documento `platform_config` (`_id: "asterisk"`) `download_url`, `version` (uguale ad `ASTERISK_VERSION`) e `public_keys` (la riga base64 stampata da `gen-key`);
- elenco dei pacchetti di runtime, copiato dal `runtime-deps.txt` prodotto;
- limiti noti: quelli emersi dai Task 3 e 4, più whitelist dei moduli non ristretta e solo x86_64.

Nessun segnaposto: ogni comando deve essere eseguibile così com'è scritto, salvo i percorsi delle chiavi indicati tra `<…>`.

- [x] **Step 3: `STATE.md` e `JOURNAL.md`**

In `docs/progress/STATE.md`: aggiornare la riga `Aggiornato:` in `Aggiornato: 2026-10-04 (packaging, pezzo 1: build di Asterisk)`; inserire prima di `## PROSSIMA AZIONE CONCRETA` una voce `- **Build di Asterisk** (packaging, pezzo 1; branch `feat/asterisk-build`): …` che riporti: strumento `yggdrasil-sign`, script di build in container Debian 12 con versione e digest fissati, layout e rilocabilità del tarball, modifiche a `generate_minimal_config`, smoke test, versione di Asterisk compilata, totale dei test reale. Nella sezione `## PROSSIMA AZIONE CONCRETA`: la prima frase e la voce sul merge vanno riscritte per questo branch (merge di `feat/asterisk-build` non ancora eseguito, solo dopo conferma utente); il paragrafo sul packaging va aggiornato dicendo che il pezzo 1 è fatto e restano il pezzo 2 (unit systemd e layout di installazione) e il pezzo 3 (workflow di release CI, con la riconciliazione tra ADR-0001 e ADR-0004 sulla firma). Le voci di backlog esistenti restano invariate.

In `docs/progress/JOURNAL.md`: aggiungere in fondo una voce `## 2026-10-04 — Packaging, pezzo 1: build di Asterisk` con: riferimenti a spec e piano; componenti realizzati; decisioni dell'utente (container Debian 12, chiave fuori dal repo, smoke test in container pulito, strumento di firma nel workspace); ogni scoperta dei Task 3 e 4 (sintomo, causa, modifica); versione di Asterisk e digest usati; verifiche finali con i numeri reali; cosa resta (pezzi 2 e 3, whitelist dei moduli, ARM64, chiamata SIP end-to-end).

Ogni affermazione deve corrispondere a un commit o a un log: niente numeri stimati.

- [x] **Step 4: Commit**

```bash
git add asterisk-build/README.md docs/progress/STATE.md docs/progress/JOURNAL.md
git commit -m "docs: build di Asterisk, guida e stato (packaging, pezzo 1)"
```
