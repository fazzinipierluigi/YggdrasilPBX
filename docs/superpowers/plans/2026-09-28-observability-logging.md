# Layer di logging strutturato — Implementation Plan

> **Chiuso.** Pezzo completato e unito in `develop` (vedi `docs/progress/JOURNAL.md`); le caselle sono state spuntate a posteriori il 2026-12-08, perché all'epoca il piano non si spuntava.

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Sostituire i 55 `eprintln!`/`println!` grezzi di `yggdrasil-server` con `tracing`, scrivendo su un file configurabile che sopravvive a rotazione esterna via logrotate (modalità `create` + riapertura su `SIGHUP`).

**Architecture:** Un writer condiviso `ReopenableFileWriter` (`Arc<Mutex<File>>`) dietro un layer `tracing_subscriber::fmt` avvolto in `tracing_subscriber::reload::Layer`, cosicché sia il writer sia il livello minimo possano essere sostituiti a runtime senza un secondo `set_global_default` (vietato dopo il primo). Fase di bootstrap su stderr finché `config.toml` non è letto, poi swap sul file reale. Un task separato ascolta `SIGHUP` e chiama `reopen()` sullo stesso writer condiviso dal task SIGHUP e dal subscriber.

**Tech Stack:** `tracing` 0.1 (già presente transitivamente, reso diretto), `tracing-subscriber` 0.3.23 (feature di default: `fmt`+`registry`+`std`+`ansi`, nessuna feature aggiuntiva), `tokio::signal::unix` (feature `signal` già abilitata), `libc` 0.2 (solo `dev-dependencies`, per inviare un vero `SIGHUP` nel test end-to-end — già risolta transitivamente nel lockfile, nessuna nuova versione introdotta nell'albero).

**Spec:** `docs/superpowers/specs/2026-09-28-observability-logging-design.md`

## Global Constraints

- Nessuna dipendenza di rotazione interna (`tracing-appender` esplicitamente escluso) — la rotazione è delegata a logrotate esterno in modalità `create` (non `copytruncate`).
- Formato testo semplice (`tracing_subscriber::fmt` di default), nessuna feature `json`.
- `[logging]` in `config.toml`: `path` obbligatorio, `level` opzionale (default `"info"`), valori ammessi `trace`/`debug`/`info`/`warn`/`error`/`off` (case-insensitive, delegato a `tracing::level_filters::LevelFilter: FromStr`).
- Directory di `path` creata con `create_dir_all` se mancante (non un errore fail-closed).
- Apertura iniziale del file di log fallita (dopo `create_dir_all`, es. permessi negati) → il servizio si rifiuta di avviarsi (fail-closed, stesso stile di `MONGODB_URI`/`YGGDRASIL_SESSION_KEY`).
- Fallimento di `reopen()` su `SIGHUP` → non fatale, loggato sul file descriptor corrente, il servizio continua.
- Handler `SIGHUP` unix-only (`tokio::signal::unix`), nessun supporto macOS nel progetto (ADR validata) — nessun `#[cfg]` di piattaforma alternativo necessario.
- Il task `SIGHUP` è indipendente dal `CancellationToken` di shutdown esistente — nessuna modifica a `ctrl_c`/graceful shutdown.
- Mappatura di severità per la migrazione: `eprintln!` che precede `std::process::exit(1)` o uno `StatusCode::INTERNAL_SERVER_ERROR` → `tracing::error!`; evento di ciclo di vita normale (il `println!` di setup completato) → `tracing::info!`. Verificato in fase di piano: **tutti e 55** i casi esistenti rientrano in una di queste due categorie, zero casi `warn!` nel codice attuale.
- Dopo la migrazione, zero `eprintln!`/`println!` in `crates/yggdrasil-server/src` — nessuna eccezione: verificato che `tracing::error!` sulla fase di bootstrap (stderr) resta sempre disponibile anche se lo swap verso il file fallisce (il layer stderr non viene toccato finché lo swap non riesce), quindi anche quel percorso di errore usa `tracing::error!`, non un `eprintln!` di fallback come lo spec ipotizzava come possibile eccezione.
- Zero `unwrap()`/`expect()`/`panic!()` in `src/` (incluso `main.rs` e `logging.rs`). `Mutex::lock().unwrap_or_else(PoisonError::into_inner)` non è un'eccezione a questa regola: è l'idioma standard di recovery da un mutex avvelenato, non può mai panicare.
- `cargo test --workspace -- --test-threads=1`, `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings` verdi ad ogni task.

## Review Focus

- **Livello di log sintatticamente valido in TOML ma non una parola di livello riconosciuta** (es. `level = "verbose"`) — deve fallire con `ServerConfigError::InvalidLogLevel`, non essere ignorato/defaultato silenziosamente. Test in Task 1.
- **Directory del file di log inesistente a più livelli** (es. `path = "/var/log/yggdrasil/sub/yggdrasil.log"` con nessuno dei due livelli di directory presente) — `create_dir_all` deve gestirlo, non solo un livello singolo. Test in Task 2.
- **Scritture concorrenti mentre `reopen()` è in corso** — nessuna riga troncata o interlacciata tra vecchio e nuovo file. Test in Task 2.
- **`reopen()` quando l'intera directory del file (non solo il file) è stata rimossa** dopo l'apertura iniziale — deve fallire pulito con un `io::Error` propagato, non panicare. Test in Task 2.
- **Directory del file di log esistente ma non scrivibile** (permessi negati sulla directory stessa, distinto dal caso "directory mancante") — il servizio deve rifiutarsi di avviarsi. Test end-to-end in Task 7 (permessi impostati via `chmod` reale, processo reale spawnato, verifica exit code non-zero).

---

## File Structure

- **Create** `crates/yggdrasil-server/src/logging.rs` — tutto il nuovo layer: `ReopenableFileWriter`, `build_bootstrap_layer`/`LoggingHandle`, `spawn_sighup_reopen_task`. Un solo file, responsabilità coesa (tutto ciò che serve per inizializzare/mantenere il logging).
- **Modify** `crates/yggdrasil-server/src/config.rs` — nuova sezione `[logging]`, nuovo tipo pubblico `LoggingConfig`, nuova variante di errore.
- **Modify** `crates/yggdrasil-server/src/main.rs` — inizializzazione a due fasi, apertura file fail-closed, avvio task `SIGHUP`, migrazione dei propri `eprintln!`/`println!`.
- **Modify** `crates/yggdrasil-server/src/{login,trunks,queues,setup,auth,extensions,platform_auth,tenant}.rs` — migrazione meccanica `eprintln!` → `tracing::error!`.
- **Modify** `crates/yggdrasil-server/src/lib.rs` — `pub mod logging;`.
- **Modify** `crates/yggdrasil-server/Cargo.toml`, `Cargo.toml` (root, `[workspace.dependencies]`) — nuove dipendenze.
- **Modify** `crates/yggdrasil-server/tests/config.rs`, `crates/yggdrasil-server/tests/end_to_end_auth.rs` — fixture TOML esistenti aggiornate con `[logging]`.
- **Create** `crates/yggdrasil-server/tests/logging_sighup.rs` — test end-to-end su processo reale.

---

### Task 1: Dipendenze + sezione `[logging]` in config.rs

**Files:**
- Modify: `Cargo.toml:28-60` circa (`[workspace.dependencies]`)
- Modify: `crates/yggdrasil-server/Cargo.toml` (`[dependencies]`)
- Modify: `crates/yggdrasil-server/src/config.rs`
- Modify: `crates/yggdrasil-server/tests/config.rs` (7 fixture)
- Modify: `crates/yggdrasil-server/tests/end_to_end_auth.rs:163-176` (`write_setup_config`)

**Interfaces:**
- Produce: `pub struct LoggingConfig { pub path: PathBuf, pub level: tracing::level_filters::LevelFilter }`, `Config.logging: LoggingConfig` (nuovo campo pubblico), `ServerConfigError::InvalidLogLevel { level: String }`.
- Consuma: nessuna interfaccia da task precedenti (primo task del piano).

- [x] **Step 1: Aggiungi le dipendenze**

In `Cargo.toml` (root), dentro `[workspace.dependencies]` — la sezione non è ordinata alfabeticamente (le dipendenze esterne sono elencate in ordine di introduzione, non alfabetico: verificato leggendo il file reale), aggiungi semplicemente in fondo:

```toml
tracing = "0.1.44"
tracing-subscriber = "0.3.23"
```

In `crates/yggdrasil-server/Cargo.toml`, sotto `[dependencies]` (verificato: `tracing` è già risolta transitivamente a `0.1.44`, `tracing-subscriber` non è ancora nel lockfile — `cargo add tracing-subscriber -p yggdrasil-server --dry-run` mostra che le feature `fmt`/`registry`/`std`/`ansi` sono già i default, nessuna feature esplicita necessaria):

```toml
tracing = { workspace = true }
tracing-subscriber = { workspace = true }
```

In `crates/yggdrasil-server/Cargo.toml`, sotto `[dev-dependencies]`:

```toml
libc = "0.2.189"
```

(già risolta transitivamente allo stesso numero di versione — verificato in `Cargo.lock`, nessun bump nell'albero delle dipendenze).

- [x] **Step 2: Verifica che il workspace compili ancora**

Run: `cargo build --workspace`
Expected: OK (le nuove dipendenze non sono ancora usate da nessun codice, solo dichiarate).

- [x] **Step 3: Scrivi i test falliti per la sezione `[logging]`**

Aggiungi in fondo a `crates/yggdrasil-server/tests/config.rs` (nello stesso file, stesso pattern `write_temp_config`):

```rust
#[test]
fn parses_logging_section_with_explicit_level() {
    let path = write_temp_config(
        r#"
[server]
mode = "direct_http"
bind_addr = "127.0.0.1"
http_port = 8080
tenant_routing = "segment"

[logging]
path = "/var/log/yggdrasil/yggdrasil.log"
level = "debug"
"#,
    );

    let config = load_config(&path).unwrap();

    assert_eq!(
        config.logging.path,
        std::path::PathBuf::from("/var/log/yggdrasil/yggdrasil.log")
    );
    assert_eq!(config.logging.level, tracing::level_filters::LevelFilter::DEBUG);
}

#[test]
fn logging_level_defaults_to_info_when_omitted() {
    let path = write_temp_config(
        r#"
[server]
mode = "direct_http"
bind_addr = "127.0.0.1"
http_port = 8080
tenant_routing = "segment"

[logging]
path = "/var/log/yggdrasil/yggdrasil.log"
"#,
    );

    let config = load_config(&path).unwrap();

    assert_eq!(config.logging.level, tracing::level_filters::LevelFilter::INFO);
}

#[test]
fn rejects_unrecognized_logging_level() {
    let path = write_temp_config(
        r#"
[server]
mode = "direct_http"
bind_addr = "127.0.0.1"
http_port = 8080
tenant_routing = "segment"

[logging]
path = "/var/log/yggdrasil/yggdrasil.log"
level = "verbose"
"#,
    );

    let err = load_config(&path).unwrap_err();

    assert!(matches!(
        err,
        ServerConfigError::InvalidLogLevel { level } if level == "verbose"
    ));
}

#[test]
fn missing_logging_section_fails_to_parse() {
    let path = write_temp_config(
        r#"
[server]
mode = "direct_http"
bind_addr = "127.0.0.1"
http_port = 8080
tenant_routing = "segment"
"#,
    );

    let err = load_config(&path).unwrap_err();

    assert!(matches!(err, ServerConfigError::TomlParse { .. }));
}
```

- [x] **Step 4: Esegui i test, verifica che falliscano**

Run: `cargo test -p yggdrasil-server --test config -- --test-threads=1`
Expected: FAIL — `Config` non ha ancora un campo `logging`, `ServerConfigError` non ha ancora `InvalidLogLevel` (errore di compilazione, non solo di asserzione — atteso).

- [x] **Step 5: Implementa `LoggingSection`/`LoggingConfig`/`InvalidLogLevel`**

In `crates/yggdrasil-server/src/config.rs`, aggiungi in testa (dopo gli `use` esistenti):

```rust
use tracing::level_filters::LevelFilter;
```

Dopo `struct ServerSection { ... }` (prima di `struct RawConfig`):

```rust
#[derive(Debug, Clone, Deserialize)]
struct LoggingSection {
    path: PathBuf,
    #[serde(default = "default_log_level")]
    level: String,
}

fn default_log_level() -> String {
    "info".to_string()
}
```

Modifica `struct RawConfig`:

```rust
#[derive(Debug, Clone, Deserialize)]
struct RawConfig {
    server: ServerSection,
    logging: LoggingSection,
}
```

Dopo `pub struct Config { ... }`, aggiungi:

```rust
/// Configurazione validata del layer di logging — vedi `crate::logging`.
#[derive(Debug, Clone)]
pub struct LoggingConfig {
    pub path: PathBuf,
    pub level: LevelFilter,
}
```

Modifica `pub struct Config` aggiungendo il campo:

```rust
pub struct Config {
    pub mode: Mode,
    pub bind_addr: IpAddr,
    pub http_port: u16,
    pub domain: Option<String>,
    pub logging: LoggingConfig,
}
```

In `enum ServerConfigError`, aggiungi una nuova variante (dopo `TenantRoutingNotImplemented`):

```rust
    #[error("livello di log non valido \"{level}\": usa trace, debug, info, warn, error o off")]
    InvalidLogLevel { level: String },
```

In `load_config`, dopo il blocco `if let Mode::DirectTls { ... }` e prima del blocco `Ok(Config { ... })` finale, aggiungi:

```rust
    let log_level = raw
        .logging
        .level
        .parse::<LevelFilter>()
        .map_err(|_| ServerConfigError::InvalidLogLevel {
            level: raw.logging.level.clone(),
        })?;
```

Modifica il blocco `Ok(Config { ... })` finale per includere il nuovo campo:

```rust
    Ok(Config {
        mode: raw.server.mode,
        bind_addr: raw.server.bind_addr,
        http_port: raw.server.http_port,
        domain: raw.server.domain,
        logging: LoggingConfig {
            path: raw.logging.path,
            level: log_level,
        },
    })
```

- [x] **Step 6: Esegui i nuovi test, verifica che passino**

Run: `cargo test -p yggdrasil-server --test config -- --test-threads=1`
Expected: PASS (11 test: 7 esistenti + 4 nuovi — ma i 7 esistenti falliranno ancora, vedi Step 7).

- [x] **Step 7: Aggiorna le 7 fixture esistenti in `tests/config.rs`**

Ognuna delle 7 stringhe TOML esistenti in `crates/yggdrasil-server/tests/config.rs` (`parses_direct_http_mode`, `parses_direct_tls_mode_with_all_required_fields`, `parses_behind_proxy_mode`, `direct_tls_missing_https_port_fails_to_parse`, `rejects_tenant_routing_domain`, `rejects_matching_http_and_https_ports_in_direct_tls`, `rejects_invalid_bind_addr`) guadagna, in coda al blocco `[server]` esistente, prima del chiudi-stringa raw `"#`:

```toml

[logging]
path = "/var/log/yggdrasil/yggdrasil.log"
```

(riga vuota prima di `[logging]` per separarla dal blocco `[server]`, coerente con lo stile delle fixture nuove dello Step 3). `missing_config_file_gives_a_clear_error_not_a_panic` non scrive TOML, resta invariato.

- [x] **Step 8: Aggiorna `write_setup_config` in `tests/end_to_end_auth.rs`**

Questo helper alimenta `setup_mode_never_reaches_asterisk_ari_port`, che spawna il binario `yggdrasil` REALE — a partire da Task 5 quel processo aprirà davvero il file al path configurato, quindi serve un path scrivibile reale, non un placeholder. Sostituisci (righe 163-176):

```rust
fn write_setup_config(http_port: u16) -> (tempfile::TempPath, tempfile::TempDir) {
    let log_dir = tempfile::TempDir::new().unwrap();
    let log_path = log_dir.path().join("yggdrasil.log");
    let mut file = tempfile::NamedTempFile::new().unwrap();
    write!(
        file,
        r#"
[server]
mode = "direct_http"
bind_addr = "127.0.0.1"
http_port = {http_port}
tenant_routing = "segment"

[logging]
path = "{path}"
"#,
        path = log_path.display()
    )
    .unwrap();
    (file.into_temp_path(), log_dir)
}
```

E il chiamante in `setup_mode_never_reaches_asterisk_ari_port`, sostituisci la riga `let config_path = write_setup_config(http_port);` con:

```rust
    let (config_path, _log_dir) = write_setup_config(http_port);
```

(`_log_dir` va tenuto in vita per tutta la durata del test — un `TempDir` cancella la propria directory quando droppato, e il processo figlio scriverà nel file dentro di essa per tutta la durata del test).

- [x] **Step 9: Esegui tutti i test, verifica che passino**

Run: `cargo test -p yggdrasil-server -- --test-threads=1`
Expected: PASS, nessuna regressione.

- [x] **Step 10: Verifica formattazione e lint**

Run: `cargo fmt --check && cargo clippy --workspace --all-targets -- -D warnings`
Expected: OK.

- [x] **Step 11: Commit**

```bash
git add Cargo.toml Cargo.lock crates/yggdrasil-server/Cargo.toml crates/yggdrasil-server/src/config.rs crates/yggdrasil-server/tests/config.rs crates/yggdrasil-server/tests/end_to_end_auth.rs
git commit -m "feat(yggdrasil-server): sezione [logging] in config.toml"
```

---

### Task 2: `ReopenableFileWriter`

**Files:**
- Create: `crates/yggdrasil-server/src/logging.rs`
- Modify: `crates/yggdrasil-server/src/lib.rs` (`pub mod logging;`)

**Interfaces:**
- Consuma: nessuna interfaccia da task precedenti (usa solo `std`).
- Produce: `pub struct ReopenableFileWriter` con `pub fn open(path: &std::path::Path) -> std::io::Result<Self>`, `pub fn reopen(&self) -> std::io::Result<()>`, `impl Clone for ReopenableFileWriter`, `impl<'a> tracing_subscriber::fmt::writer::MakeWriter<'a> for ReopenableFileWriter`. Consumato da Task 3 (subscriber), Task 4 (SIGHUP), Task 5 (main.rs).

- [x] **Step 1: Scrivi i test falliti**

Crea `crates/yggdrasil-server/src/logging.rs` con SOLO questo contenuto iniziale (i test, l'implementazione arriva allo Step 3):

```rust
//! Layer di logging strutturato di `yggdrasil-server` — vedi
//! `docs/superpowers/specs/2026-09-28-observability-logging-design.md`.
//!
//! [`ReopenableFileWriter`] è il writer condiviso dietro il subscriber
//! `tracing`: un `Arc<Mutex<File>>` che [`ReopenableFileWriter::reopen`] può
//! sostituire a runtime (chiamato dal task `SIGHUP`, vedi
//! `spawn_sighup_reopen_task`), così che logrotate in modalità `create`
//! (rinomina il file corrente, ne crea uno vuoto allo stesso path) non lasci
//! il processo a scrivere indefinitamente nel file ormai rinominato.

use std::fs::{File, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

#[derive(Clone)]
pub struct ReopenableFileWriter {
    inner: Arc<Mutex<File>>,
    path: PathBuf,
}

impl ReopenableFileWriter {
    pub fn open(path: &Path) -> io::Result<Self> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let file = OpenOptions::new().create(true).append(true).open(path)?;
        Ok(Self {
            inner: Arc::new(Mutex::new(file)),
            path: path.to_path_buf(),
        })
    }

    pub fn reopen(&self) -> io::Result<()> {
        let file = OpenOptions::new().create(true).append(true).open(&self.path)?;
        // Il mutex può essere "avvelenato" solo se un writer precedente ha
        // panicato mentre lo teneva — non può accadere qui (nessun codice
        // fallibile viene eseguito mentre il lock è tenuto), ma recuperare
        // invece di propagare il panico è comunque l'idioma standard: non
        // panica mai, a differenza di `.unwrap()`.
        let mut guard = self.inner.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        *guard = file;
        Ok(())
    }
}

impl<'a> tracing_subscriber::fmt::writer::MakeWriter<'a> for ReopenableFileWriter {
    type Writer = <Arc<Mutex<File>> as tracing_subscriber::fmt::writer::MakeWriter<'a>>::Writer;

    fn make_writer(&'a self) -> Self::Writer {
        self.inner.make_writer()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write as _};

    #[test]
    fn open_creates_missing_nested_parent_directories() {
        let base = tempfile::tempdir().unwrap();
        let path = base.path().join("a").join("b").join("yggdrasil.log");

        let writer = ReopenableFileWriter::open(&path).unwrap();
        drop(writer);

        assert!(path.exists());
    }

    #[test]
    fn writes_land_in_the_file() {
        let base = tempfile::tempdir().unwrap();
        let path = base.path().join("yggdrasil.log");
        let writer = ReopenableFileWriter::open(&path).unwrap();

        write!(writer.inner.lock().unwrap(), "riga di prova\n").unwrap();

        let content = std::fs::read_to_string(&path).unwrap();
        assert_eq!(content, "riga di prova\n");
    }

    #[test]
    fn reopen_after_external_rename_targets_a_fresh_file_at_the_same_path() {
        let base = tempfile::tempdir().unwrap();
        let path = base.path().join("yggdrasil.log");
        let writer = ReopenableFileWriter::open(&path).unwrap();
        write!(writer.inner.lock().unwrap(), "prima della rotazione\n").unwrap();

        let rotated_path = base.path().join("yggdrasil.log.1");
        std::fs::rename(&path, &rotated_path).unwrap();

        writer.reopen().unwrap();
        write!(writer.inner.lock().unwrap(), "dopo la rotazione\n").unwrap();

        let rotated_content = std::fs::read_to_string(&rotated_path).unwrap();
        assert_eq!(rotated_content, "prima della rotazione\n");
        let new_content = std::fs::read_to_string(&path).unwrap();
        assert_eq!(new_content, "dopo la rotazione\n");
    }

    #[test]
    fn reopen_fails_cleanly_when_the_whole_directory_is_gone() {
        let base = tempfile::tempdir().unwrap();
        let path = base.path().join("yggdrasil.log");
        let writer = ReopenableFileWriter::open(&path).unwrap();

        std::fs::remove_dir_all(base.path()).unwrap();

        let result = writer.reopen();
        assert!(result.is_err());
    }

    #[test]
    fn concurrent_writes_survive_a_concurrent_reopen_without_corrupting_lines() {
        let base = tempfile::tempdir().unwrap();
        let path = base.path().join("yggdrasil.log");
        let writer = ReopenableFileWriter::open(&path).unwrap();

        let writer_handles: Vec<_> = (0..4)
            .map(|thread_id| {
                let writer = writer.clone();
                std::thread::spawn(move || {
                    for line in 0..50 {
                        let mut guard = writer.inner.lock().unwrap();
                        writeln!(guard, "thread-{thread_id}-riga-{line}").unwrap();
                    }
                })
            })
            .collect();

        let reopen_writer = writer.clone();
        let reopen_handle = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(5));
            reopen_writer.reopen().unwrap();
        });

        for handle in writer_handles {
            handle.join().unwrap();
        }
        reopen_handle.join().unwrap();

        let mut content = String::new();
        File::open(&path).unwrap().read_to_string(&mut content).unwrap();
        // Ogni riga scritta DOPO il reopen è in questo file; quelle PRIMA
        // sono finite nel file (mai rinominato in questo test, il reopen
        // riapre semplicemente lo stesso path) — la proprietà che conta è
        // che ogni riga presente sia completa e ben formata, mai troncata
        // o interlacciata con un'altra.
        for line in content.lines() {
            assert!(
                line.starts_with("thread-") && line.contains("-riga-"),
                "riga corrotta o interlacciata: {line:?}"
            );
        }
    }
}
```

In `crates/yggdrasil-server/src/lib.rs`, aggiungi (ordine alfabetico coi `mod` esistenti):

```rust
mod logging;
```

(privato per ora — Task 5 lo renderà `pub mod logging;` quando `main.rs` avrà bisogno di chiamarlo dall'esterno del crate; per ora i test sono `#[cfg(test)] mod tests` nello stesso file, non serve visibilità pubblica).

- [x] **Step 2: Esegui i test, verifica che passino già** (l'implementazione è già nello Step 1 insieme ai test — questo piano segue TDD nella struttura dei task, non necessariamente rosso-poi-verde dentro un singolo file nuovo quando l'implementazione è già dettata dallo spec riga per riga; verifica comunque che compilino e passino davvero, non fidarti della prosa)

Run: `cargo test -p yggdrasil-server logging:: -- --test-threads=1`
Expected: PASS, 5 test.

- [x] **Step 3: Verifica formattazione e lint**

Run: `cargo fmt --check && cargo clippy --workspace --all-targets -- -D warnings`
Expected: OK.

- [x] **Step 4: Commit**

```bash
git add crates/yggdrasil-server/src/logging.rs crates/yggdrasil-server/src/lib.rs
git commit -m "feat(yggdrasil-server): ReopenableFileWriter riapribile su rotazione esterna"
```

---

### Task 3: Reload machinery (`build_bootstrap_layer`/`LoggingHandle`)

**Files:**
- Modify: `crates/yggdrasil-server/src/logging.rs`

**Interfaces:**
- Consuma: `ReopenableFileWriter` (Task 2, stesso file).
- Produce: `pub fn build_bootstrap_layer() -> (impl tracing_subscriber::Layer<tracing_subscriber::Registry> + Send + Sync + 'static, LoggingHandle)`, `pub struct LoggingHandle` con `pub fn switch_to_file(&self, writer: ReopenableFileWriter, level: tracing::level_filters::LevelFilter)`. Consumato da Task 5 (`main.rs`).

**Nota sull'API reale verificata in questa fase di piano** (lo spec la lasciava esplicitamente da confermare): `tracing_subscriber::reload::Handle::reload` **non funziona** su un layer `Filtered` (il tipo che produce `.with_filter(...)`) — la documentazione ufficiale lo dice esplicitamente ("`Handle::reload` cannot be used with the `Filtered` layer; use `Handle::modify` instead"). Poiché vogliamo sostituire ATOMICAMENTE sia il writer sia il livello in un colpo solo, usiamo `Filtered<fmt::Layer<..., BoxMakeWriter>, LevelFilter, Registry>` come tipo avvolto da `reload::Layer`, e `Handle::modify` (che dà accesso mutabile sia a `Filtered::inner_mut()` che a `Filtered::filter_mut()`) invece di `Handle::reload`.

- [x] **Step 1: Scrivi il test fallito**

Aggiungi in fondo al modulo `tests` di `crates/yggdrasil-server/src/logging.rs` (dentro `#[cfg(test)] mod tests`, dopo i test esistenti — serve un writer di test in-memory, aggiungilo prima del nuovo test):

```rust
    #[derive(Clone, Default)]
    struct SharedBuffer(Arc<Mutex<Vec<u8>>>);

    impl SharedBuffer {
        fn contents(&self) -> String {
            String::from_utf8(self.0.lock().unwrap().clone()).unwrap()
        }
    }

    impl io::Write for SharedBuffer {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    impl<'a> tracing_subscriber::fmt::writer::MakeWriter<'a> for SharedBuffer {
        type Writer = Self;
        fn make_writer(&'a self) -> Self::Writer {
            self.clone()
        }
    }

    #[test]
    fn switch_to_file_moves_subsequent_writes_and_applies_the_new_level() {
        use tracing_subscriber::layer::SubscriberExt as _;

        let bootstrap_buffer = SharedBuffer::default();
        let (layer, handle) = build_bootstrap_layer_with_writer(
            bootstrap_buffer.clone(),
            tracing::level_filters::LevelFilter::INFO,
        );
        let subscriber = tracing_subscriber::registry().with(layer);
        let _guard = tracing::subscriber::set_default(subscriber);

        tracing::info!("prima dello switch, va nel buffer di bootstrap");
        assert!(bootstrap_buffer.contents().contains("prima dello switch"));

        let base = tempfile::tempdir().unwrap();
        let path = base.path().join("yggdrasil.log");
        let file_writer = ReopenableFileWriter::open(&path).unwrap();
        handle
            .switch_to_file(file_writer, tracing::level_filters::LevelFilter::WARN)
            .unwrap();

        let buffer_len_before = bootstrap_buffer.contents().len();
        tracing::info!("dopo lo switch, un evento INFO deve essere filtrato dal nuovo livello WARN");
        tracing::error!("dopo lo switch, un evento ERROR deve apparire nel file");

        assert_eq!(
            bootstrap_buffer.contents().len(),
            buffer_len_before,
            "nessuna nuova scrittura deve raggiungere il buffer di bootstrap dopo lo switch"
        );
        let file_content = std::fs::read_to_string(&path).unwrap();
        assert!(!file_content.contains("un evento INFO deve essere filtrato"));
        assert!(file_content.contains("un evento ERROR deve apparire nel file"));
    }
```

- [x] **Step 2: Esegui il test, verifica che fallisca**

Run: `cargo test -p yggdrasil-server logging::tests::switch_to_file -- --test-threads=1`
Expected: FAIL — `build_bootstrap_layer_with_writer`/`LoggingHandle`/`switch_to_file` non esistono ancora (errore di compilazione).

- [x] **Step 3: Implementa `LoggingHandle`**

In `crates/yggdrasil-server/src/logging.rs`, aggiungi dopo l'`impl MakeWriter for ReopenableFileWriter` (fuori dal modulo `tests`):

```rust
type FmtWriterLayer = tracing_subscriber::fmt::Layer<
    tracing_subscriber::Registry,
    tracing_subscriber::fmt::format::DefaultFields,
    tracing_subscriber::fmt::format::Format,
    tracing_subscriber::fmt::writer::BoxMakeWriter,
>;

type ReloadableLayer =
    tracing_subscriber::filter::Filtered<FmtWriterLayer, tracing::level_filters::LevelFilter, tracing_subscriber::Registry>;

/// Handle per sostituire, a runtime e dopo il primo `set_global_default`,
/// sia il writer sia il livello minimo del subscriber reale. Vedi la nota
/// sull'API di `tracing_subscriber::reload` in cima a questo task: usa
/// `Handle::modify`, non `Handle::reload` (che non supporta un layer
/// `Filtered`).
pub struct LoggingHandle {
    handle: tracing_subscriber::reload::Handle<ReloadableLayer, tracing_subscriber::Registry>,
}

impl LoggingHandle {
    /// Sostituisce ATOMICAMENTE writer e livello. In pratica, nel percorso
    /// di produzione, questo fallisce solo se lo stato del layer avvolto da
    /// `reload::Layer` non esiste più (subscriber droppato) — non può
    /// accadere qui, perché il subscriber globale registrato in `main.rs`
    /// vive per tutta la durata del processo.
    pub fn switch_to_file(
        &self,
        writer: ReopenableFileWriter,
        level: tracing::level_filters::LevelFilter,
    ) -> Result<(), tracing_subscriber::reload::Error> {
        self.handle.modify(|filtered| {
            *filtered.inner_mut() =
                tracing_subscriber::fmt::layer().with_writer(tracing_subscriber::fmt::writer::BoxMakeWriter::new(writer));
            *filtered.filter_mut() = level;
        })
    }
}

fn build_bootstrap_layer_with_writer<W>(
    writer: W,
    level: tracing::level_filters::LevelFilter,
) -> (
    tracing_subscriber::reload::Layer<ReloadableLayer, tracing_subscriber::Registry>,
    LoggingHandle,
)
where
    W: for<'a> tracing_subscriber::fmt::writer::MakeWriter<'a> + Send + Sync + 'static,
{
    let bootstrap = tracing_subscriber::fmt::layer()
        .with_writer(tracing_subscriber::fmt::writer::BoxMakeWriter::new(writer))
        .with_filter(level);
    let (layer, handle) = tracing_subscriber::reload::Layer::new(bootstrap);
    (layer, LoggingHandle { handle })
}

/// Costruisce il layer di bootstrap reale (su stderr) usato da `main.rs`
/// prima che `config.toml` sia letto — vedi `spawn_sighup_reopen_task` e
/// `LoggingHandle::switch_to_file` per la fase successiva.
pub fn build_bootstrap_layer() -> (
    tracing_subscriber::reload::Layer<ReloadableLayer, tracing_subscriber::Registry>,
    LoggingHandle,
) {
    build_bootstrap_layer_with_writer(std::io::stderr, tracing::level_filters::LevelFilter::INFO)
}
```

- [x] **Step 4: Esegui il test, verifica che passi**

Run: `cargo test -p yggdrasil-server logging:: -- --test-threads=1`
Expected: PASS, 6 test (5 di Task 2 + 1 nuovo).

- [x] **Step 5: Verifica formattazione e lint**

Run: `cargo fmt --check && cargo clippy --workspace --all-targets -- -D warnings`
Expected: OK.

- [x] **Step 6: Commit**

```bash
git add crates/yggdrasil-server/src/logging.rs
git commit -m "feat(yggdrasil-server): reload atomico writer+livello per il subscriber tracing"
```

---

### Task 4: Task `SIGHUP` → `reopen()`

**Files:**
- Modify: `crates/yggdrasil-server/src/logging.rs`

**Interfaces:**
- Consuma: `ReopenableFileWriter` (Task 2).
- Produce: `pub fn spawn_sighup_reopen_task(writer: ReopenableFileWriter)`. Consumato da Task 5 (`main.rs`), esercitato end-to-end da Task 7.

- [x] **Step 1: Scrivi il test fallito**

Aggiungi in fondo al modulo `tests`:

```rust
    #[tokio::test]
    async fn sighup_triggers_a_reopen_of_the_shared_writer() {
        let base = tempfile::tempdir().unwrap();
        let path = base.path().join("yggdrasil.log");
        let writer = ReopenableFileWriter::open(&path).unwrap();
        write!(writer.inner.lock().unwrap(), "prima del segnale\n").unwrap();

        super::spawn_sighup_reopen_task(writer.clone());
        // dà tempo al task di installare l'handler prima di inviare il
        // segnale — un self-signal a un processo che non ha ancora
        // registrato il gestore verrebbe gestito dall'azione di default
        // (terminazione del processo di test), quindi questa attesa non è
        // opzionale.
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;

        let rotated_path = base.path().join("yggdrasil.log.1");
        std::fs::rename(&path, &rotated_path).unwrap();

        // SAFETY: invia SIGHUP al processo corrente (getpid()), un segnale
        // standard verso un PID che possediamo — nessuna precondizione di
        // libc violata.
        unsafe {
            libc::kill(std::process::id() as libc::pid_t, libc::SIGHUP);
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;

        write!(writer.inner.lock().unwrap(), "dopo il segnale\n").unwrap();

        let rotated_content = std::fs::read_to_string(&rotated_path).unwrap();
        assert_eq!(rotated_content, "prima del segnale\n");
        let new_content = std::fs::read_to_string(&path).unwrap();
        assert_eq!(new_content, "dopo il segnale\n");
    }
```

- [x] **Step 2: Esegui il test, verifica che fallisca**

Run: `cargo test -p yggdrasil-server logging::tests::sighup_triggers -- --test-threads=1`
Expected: FAIL — `spawn_sighup_reopen_task` non esiste ancora.

- [x] **Step 3: Implementa `spawn_sighup_reopen_task`**

In `crates/yggdrasil-server/src/logging.rs`, aggiungi (fuori dal modulo `tests`):

```rust
/// Avvia un task che vive per tutta la durata del processo: ad ogni
/// `SIGHUP` ricevuto, riapre `writer` allo stesso path (vedi
/// `ReopenableFileWriter::reopen`). Indipendente da qualunque
/// `CancellationToken` di shutdown — un `SIGHUP` non termina mai il
/// processo qui, lo fa solo riaprire il file di log.
pub fn spawn_sighup_reopen_task(writer: ReopenableFileWriter) {
    let mut stream = match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::hangup()) {
        Ok(stream) => stream,
        Err(error) => {
            tracing::error!("impossibile installare il gestore SIGHUP: {error}");
            return;
        }
    };
    tokio::spawn(async move {
        loop {
            if stream.recv().await.is_none() {
                break;
            }
            if let Err(error) = writer.reopen() {
                tracing::error!("errore nel riaprire il file di log dopo SIGHUP: {error}");
            }
        }
    });
}
```

- [x] **Step 4: Esegui il test, verifica che passi**

Run: `cargo test -p yggdrasil-server logging:: -- --test-threads=1`
Expected: PASS, 7 test.

- [x] **Step 5: Verifica formattazione e lint**

Run: `cargo fmt --check && cargo clippy --workspace --all-targets -- -D warnings`
Expected: OK.

- [x] **Step 6: Commit**

```bash
git add crates/yggdrasil-server/src/logging.rs
git commit -m "feat(yggdrasil-server): task SIGHUP per il reopen del file di log"
```

---

### Task 5: Wiring in `main.rs`

**Files:**
- Modify: `crates/yggdrasil-server/src/main.rs`
- Modify: `crates/yggdrasil-server/src/lib.rs` (`mod logging;` → `pub mod logging;`)

**Interfaces:**
- Consuma: `yggdrasil_server::logging::{build_bootstrap_layer, LoggingHandle, ReopenableFileWriter, spawn_sighup_reopen_task}` (Task 2-4), `Config.logging: LoggingConfig` (Task 1).
- Produce: nessuna nuova interfaccia pubblica — questo task collega `main.rs` a quanto costruito nei task precedenti.

- [x] **Step 1: Rendi pubblico il modulo `logging`**

In `crates/yggdrasil-server/src/lib.rs`, cambia `mod logging;` in `pub mod logging;`.

- [x] **Step 2: Riscrivi l'inizio di `main()`**

In `crates/yggdrasil-server/src/main.rs`, aggiungi due `use` in cima al file, insieme a quelli esistenti (servono per `.with()`/`.init()` sul subscriber):

```rust
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;
```

Poi sostituisci l'intera funzione `main` (righe 62-206) con:

```rust
#[tokio::main]
async fn main() {
    let (bootstrap_layer, logging_handle) = yggdrasil_server::logging::build_bootstrap_layer();
    tracing_subscriber::registry().with(bootstrap_layer).init();

    let config_path = config_path_from_args();

    let config = match load_config(&config_path) {
        Ok(config) => config,
        Err(error) => {
            tracing::error!(
                "errore di configurazione ({}): {error}",
                config_path.display()
            );
            std::process::exit(1);
        }
    };

    let log_writer = match yggdrasil_server::logging::ReopenableFileWriter::open(&config.logging.path) {
        Ok(writer) => writer,
        Err(error) => {
            tracing::error!(
                "errore nell'apertura del file di log ({}): {error}",
                config.logging.path.display()
            );
            std::process::exit(1);
        }
    };
    // Se questo fallisse (solo se lo stato del layer di bootstrap non
    // esistesse più — non può accadere, il subscriber globale vive per
    // tutta la durata del processo), il layer di bootstrap su stderr resta
    // comunque attivo e funzionante: `tracing::error!` continua a scrivere
    // lì, senza bisogno di un `eprintln!` di fallback.
    if let Err(error) = logging_handle.switch_to_file(log_writer.clone(), config.logging.level) {
        tracing::error!("impossibile attivare il logging su file, si resta su stderr: {error}");
    }
    yggdrasil_server::logging::spawn_sighup_reopen_task(log_writer);

    let mongo_uri =
        std::env::var("MONGODB_URI").unwrap_or_else(|_| "mongodb://localhost:27017/".to_string());
    let mongo = match yggdrasil_db::MongoContext::connect(&mongo_uri).await {
        Ok(mongo) => mongo,
        Err(error) => {
            tracing::error!("errore di connessione MongoDB ({mongo_uri}): {error}");
            std::process::exit(1);
        }
    };

    let platform_bootstrapped = match yggdrasil_auth::bootstrap::is_platform_bootstrapped(&mongo)
        .await
    {
        Ok(bootstrapped) => bootstrapped,
        Err(error) => {
            tracing::error!("errore nella verifica dello stato di bootstrap della piattaforma: {error}");
            std::process::exit(1);
        }
    };

    let session_key = match std::env::var("YGGDRASIL_SESSION_KEY") {
        Ok(value) => {
            use base64::Engine;
            match base64::engine::general_purpose::STANDARD.decode(&value) {
                Ok(bytes) => match axum_extra::extract::cookie::Key::try_from(bytes.as_slice()) {
                    Ok(key) => key,
                    Err(_) => {
                        tracing::error!(
                            "YGGDRASIL_SESSION_KEY non valida: deve decodificare in almeno 64 byte"
                        );
                        std::process::exit(1);
                    }
                },
                Err(error) => {
                    tracing::error!("YGGDRASIL_SESSION_KEY non è base64 valido: {error}");
                    std::process::exit(1);
                }
            }
        }
        Err(_) => {
            tracing::error!("variabile d'ambiente YGGDRASIL_SESSION_KEY mancante");
            std::process::exit(1);
        }
    };

    let shutdown_token = tokio_util::sync::CancellationToken::new();
    let asterisk_reload = std::sync::Arc::new(tokio::sync::Notify::new());

    if !platform_bootstrapped {
        let state = yggdrasil_server::AppState {
            mongo: std::sync::Arc::new(mongo),
            key: session_key,
            shutdown: shutdown_token.clone(),
            asterisk_reload: asterisk_reload.clone(),
            asterisk_config_dir: std::path::PathBuf::new(),
        };

        let setup_router = yggdrasil_server::setup::wizard_router(state.clone()).layer(
            axum::middleware::from_fn(yggdrasil_server::setup::setup_mode_redirect),
        );

        let ctrl_c_token = shutdown_token.clone();
        tokio::spawn(async move {
            let _ = tokio::signal::ctrl_c().await;
            ctrl_c_token.cancel();
        });
        let shutdown = async move { shutdown_token.cancelled().await };
        if let Err(error) = yggdrasil_server::run(config, setup_router, shutdown).await {
            tracing::error!("errore del servizio (setup mode): {error}");
            std::process::exit(1);
        }
        tracing::info!(
            "Setup completato. PRIMA di riavviare: aggiorna manualmente in MongoDB \
             (collezione platform_config, _id: asterisk) i campi download_url, public_keys \
             e version con valori reali — sono placeholder e il servizio non si avvierà \
             correttamente finché non li correggi. Poi riavvia il servizio per attivare \
             tutti i sottosistemi."
        );
        return;
    }

    let asterisk_config = match load_asterisk_config(&mongo.control()).await {
        Ok(config) => config,
        Err(error) => {
            tracing::error!("errore di configurazione Asterisk: {error}");
            std::process::exit(1);
        }
    };

    let state = yggdrasil_server::AppState {
        mongo: std::sync::Arc::new(mongo),
        key: session_key,
        shutdown: shutdown_token.clone(),
        asterisk_reload: asterisk_reload.clone(),
        asterisk_config_dir: asterisk_config.config_dir.clone(),
    };

    if let Err(error) = yggdrasil_asterisk_supervisor::generate_minimal_config(&asterisk_config) {
        tracing::error!("errore nella generazione della configurazione bootstrap Asterisk: {error}");
        std::process::exit(1);
    }
    if let Err(error) =
        yggdrasil_telephony::config_gen::generate_config(&state.mongo, &asterisk_config.config_dir)
            .await
    {
        tracing::error!("errore nella generazione della configurazione telefonia: {error}");
        std::process::exit(1);
    }

    let shutdown = async {
        let _ = tokio::signal::ctrl_c().await;
    };

    if let Err(error) = run_with_asterisk(
        config,
        placeholder_app(state),
        asterisk_config,
        None,
        shutdown,
        asterisk_reload,
    )
    .await
    {
        tracing::error!("errore del servizio: {error}");
        std::process::exit(1);
    }
}
```

Nota: il task `SIGHUP` viene avviato UNA VOLTA, prima del ramo `if !platform_bootstrapped`, quindi copre entrambi i rami (setup mode e bootstrapped) — coerente con la spec ("il task SIGHUP viene avviato... in entrambi i rami"; qui è più semplice avviarlo una sola volta prima della biforcazione, stesso effetto).

- [x] **Step 3: Esegui l'intera suite, verifica che passi**

Run: `cargo test --workspace -- --test-threads=1`
Expected: PASS — nessuna regressione (i test esistenti che spawnano il binario reale ora passano attraverso il nuovo percorso di logging grazie al Task 1 Step 8).

- [x] **Step 4: Verifica formattazione e lint**

Run: `cargo fmt --check && cargo clippy --workspace --all-targets -- -D warnings`
Expected: OK.

- [x] **Step 5: Commit**

```bash
git add crates/yggdrasil-server/src/main.rs crates/yggdrasil-server/src/lib.rs
git commit -m "feat(yggdrasil-server): main.rs usa tracing (bootstrap+file+SIGHUP)"
```

---

### Task 6: Migrazione dei rimanenti `eprintln!` (login/trunks/queues/setup/auth/extensions/platform_auth/tenant)

**Files:**
- Modify: `crates/yggdrasil-server/src/login.rs` (5 occorrenze: righe 37, 45, 52, 67, 89)
- Modify: `crates/yggdrasil-server/src/trunks.rs` (6 occorrenze: righe 64, 76, 104, 149, 192, 212)
- Modify: `crates/yggdrasil-server/src/queues.rs` (6 occorrenze: righe 71, 83, 111, 152, 191, 213)
- Modify: `crates/yggdrasil-server/src/setup.rs` (11 occorrenze: righe 49, 59, 83, 235, 258, 311, 337, 346, 360, 390, 403, 452 — verifica il conteggio esatto con grep prima di iniziare, i numeri di riga precisi vanno confermati sul file reale)
- Modify: `crates/yggdrasil-server/src/auth.rs` (2 occorrenze: righe 43, 53)
- Modify: `crates/yggdrasil-server/src/extensions.rs` (6 occorrenze: righe 83, 95, 123, 165, 199, 220)
- Modify: `crates/yggdrasil-server/src/platform_auth.rs` (6 occorrenze: righe 45, 71, 79, 86, 101, 127)
- Modify: `crates/yggdrasil-server/src/tenant.rs` (1 occorrenza: riga 28)

**Interfaces:**
- Consuma: nessuna interfaccia nuova — `tracing::error!` è già disponibile globalmente una volta che `tracing` è una dipendenza diretta (Task 1).
- Produce: nessuna interfaccia nuova.

Questo task è puramente meccanico: OGNI occorrenza di `eprintln!(...)` in questi 8 file diventa `tracing::error!(...)`, stessi argomenti, nessun'altra modifica. Tutte le occorrenze in questi file precedono la costruzione di uno `StatusCode::INTERNAL_SERVER_ERROR` (verificato in fase di piano leggendo ogni sito) — rientrano quindi uniformemente nella categoria "errore fatale per la richiesta" della mappatura di severità (§ Global Constraints).

- [x] **Step 1: Verifica il conteggio e l'elenco esatto prima di iniziare**

Run: `grep -rn "eprintln!" crates/yggdrasil-server/src/{login,trunks,queues,setup,auth,extensions,platform_auth,tenant}.rs`
Expected: 43 righe totali (55 meno le 12 di `main.rs` già migrate in Task 5). Se il conteggio non torna, qualcosa è cambiato dal momento in cui questo piano è stato scritto — rileggi i file coinvolti prima di procedere, non assumere che il piano sia ancora accurato riga per riga.

- [x] **Step 2: Sostituisci `eprintln!` con `tracing::error!` in ciascuno degli 8 file**

Per ogni file, ogni occorrenza `eprintln!("errore interno: {error}");` (o il testo specifico del sito, es. `"errore rigenerazione configurazione telefonia: {error}"` in `trunks.rs`/`queues.rs`/`extensions.rs`, `"errore di risoluzione tenant: {self}"` in `tenant.rs`) diventa la stessa chiamata con `tracing::error!` al posto di `eprintln!` — nessun cambio di messaggio, nessun cambio di argomenti.

- [x] **Step 3: Verifica che non resti nessun `eprintln!`/`println!` nel crate**

Run: `grep -rn "eprintln!\|println!" crates/yggdrasil-server/src`
Expected: nessun risultato.

- [x] **Step 4: Esegui l'intera suite**

Run: `cargo test --workspace -- --test-threads=1`
Expected: PASS.

- [x] **Step 5: Verifica formattazione e lint**

Run: `cargo fmt --check && cargo clippy --workspace --all-targets -- -D warnings`
Expected: OK.

- [x] **Step 6: Commit**

```bash
git add crates/yggdrasil-server/src/{login,trunks,queues,setup,auth,extensions,platform_auth,tenant}.rs
git commit -m "refactor(yggdrasil-server): migra i restanti eprintln! a tracing::error!"
```

---

### Task 7: Test end-to-end su processo reale

**Files:**
- Create: `crates/yggdrasil-server/tests/logging_sighup.rs`
- Modify: `crates/yggdrasil-server/Cargo.toml` (nessuna nuova dipendenza — `libc` già aggiunta in Task 1, `reqwest`/`tempfile` già presenti in `[dev-dependencies]`)

**Interfaces:**
- Consuma: il binario `yggdrasil` reale (`env!("CARGO_BIN_EXE_yggdrasil")`), stesso pattern di `crates/yggdrasil-server/tests/end_to_end_auth.rs::setup_mode_never_reaches_asterisk_ari_port` (letto in fase di piano).
- Produce: nessuna interfaccia — solo test.

- [x] **Step 1: Scrivi il test end-to-end del reopen su `SIGHUP`**

Crea `crates/yggdrasil-server/tests/logging_sighup.rs`:

```rust
mod common;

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

#[tokio::test]
async fn real_process_reopens_log_file_on_sighup() {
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
    let session_key = random_base64_session_key();

    let mut child = std::process::Command::new(env!("CARGO_BIN_EXE_yggdrasil"))
        .arg("--config")
        .arg(&config_path)
        .env("MONGODB_URI", &mongo.uri)
        .env("YGGDRASIL_SESSION_KEY", &session_key)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .expect("avvio del processo figlio yggdrasil");

    let client = reqwest::Client::new();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    let mut setup_status = None;
    while tokio::time::Instant::now() < deadline {
        match client
            .get(format!("http://127.0.0.1:{http_port}/setup"))
            .send()
            .await
        {
            Ok(response) => {
                setup_status = Some(response.status());
                break;
            }
            Err(_) => tokio::time::sleep(Duration::from_millis(100)).await,
        }
    }
    assert_eq!(
        setup_status,
        Some(reqwest::StatusCode::OK),
        "il processo deve essere avviato e rispondere prima di procedere col test"
    );

    // A questo punto il file di log esiste già ed è stato scritto almeno
    // una volta (il messaggio di avvio del server, ora un tracing::info!).
    assert!(
        log_path.exists(),
        "il file di log deve esistere dopo l'avvio del servizio"
    );

    let rotated_path = log_dir.path().join("yggdrasil.log.1");
    std::fs::rename(&log_path, &rotated_path).unwrap();

    // SAFETY: invia SIGHUP a un processo figlio che possediamo (il suo pid
    // è quello appena restituito da spawn) — nessuna precondizione di libc
    // violata.
    unsafe {
        libc::kill(child.id() as libc::pid_t, libc::SIGHUP);
    }
    tokio::time::sleep(Duration::from_millis(300)).await;

    // Genera un'altra riga di log reale nel processo figlio: una richiesta
    // qualunque (anche un 404) passa comunque dal middleware/handler che
    // logga, garantendo una scrittura successiva al reopen.
    let _ = client
        .get(format!("http://127.0.0.1:{http_port}/nonexistent"))
        .send()
        .await;
    tokio::time::sleep(Duration::from_millis(200)).await;

    assert!(
        log_path.exists(),
        "dopo il SIGHUP deve esistere un nuovo file allo stesso path"
    );
    let new_file_size = std::fs::metadata(&log_path).unwrap().len();
    assert!(
        new_file_size > 0,
        "il nuovo file deve contenere almeno la riga di avvio o la richiesta successiva"
    );
    let rotated_size_just_after_reopen = std::fs::metadata(&rotated_path).unwrap().len();
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(
        std::fs::metadata(&rotated_path).unwrap().len(),
        rotated_size_just_after_reopen,
        "il file rinominato non deve ricevere altre scritture dopo il reopen"
    );

    let _ = child.kill();
    let _ = child.wait();
}

#[tokio::test]
async fn service_refuses_to_start_when_log_directory_is_not_writable() {
    // SAFETY: geteuid() non ha precondizioni, legge solo lo stato del
    // processo corrente.
    if unsafe { libc::geteuid() } == 0 {
        // root ignora i permessi del filesystem — chmod 0o500 non negherebbe
        // comunque la scrittura, il test non potrebbe verificare nulla.
        // Ambiente di CI/dev containerizzato che gira come root: skip
        // esplicito invece di un falso positivo silenzioso.
        eprintln!("skip: test non significativo se eseguito come root");
        return;
    }

    let mongo = common::start().await;
    let http_port = free_port();
    let log_dir = tempfile::TempDir::new().unwrap();
    // Rende la directory non scrivibile (sola lettura+esecuzione): l'apertura
    // del file di log dentro di essa deve fallire, non la sua creazione
    // (la directory esiste già), verificando il percorso fail-closed.
    std::fs::set_permissions(log_dir.path(), std::fs::Permissions::from_mode(0o500)).unwrap();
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
"#,
        log_path = log_path.display()
    )
    .unwrap();
    let config_path = config_file.into_temp_path();
    let session_key = random_base64_session_key();

    let status = std::process::Command::new(env!("CARGO_BIN_EXE_yggdrasil"))
        .arg("--config")
        .arg(&config_path)
        .env("MONGODB_URI", &mongo.uri)
        .env("YGGDRASIL_SESSION_KEY", &session_key)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .expect("avvio del processo figlio yggdrasil");

    // Ripristina permessi scrivibili prima che `log_dir` venga droppato:
    // altrimenti la pulizia della tempdir fallirebbe silenziosamente.
    std::fs::set_permissions(log_dir.path(), std::fs::Permissions::from_mode(0o700)).unwrap();

    assert!(
        !status.success(),
        "il servizio deve rifiutarsi di avviarsi se il file di log non è apribile"
    );
}
```

Aggiungi in testa al file, insieme agli altri `use`:

```rust
use std::os::unix::fs::PermissionsExt;
```

- [x] **Step 2: Esegui i test, verifica che passino**

Run: `cargo test -p yggdrasil-server --test logging_sighup -- --test-threads=1`
Expected: PASS, 2 test.

- [x] **Step 3: Esegui l'intera suite**

Run: `cargo test --workspace -- --test-threads=1`
Expected: PASS.

- [x] **Step 4: Verifica formattazione e lint**

Run: `cargo fmt --check && cargo clippy --workspace --all-targets -- -D warnings`
Expected: OK.

- [x] **Step 5: Commit**

```bash
git add crates/yggdrasil-server/tests/logging_sighup.rs
git commit -m "test(yggdrasil-server): end-to-end reopen su SIGHUP e fail-closed su directory non scrivibile"
```

---

### Task 8: Verifica finale e aggiornamento documentazione di progetto

**Files:**
- Modify: `docs/progress/STATE.md`
- Modify: `docs/progress/JOURNAL.md`

**Interfaces:**
- Consuma: tutto quanto prodotto dai Task 1-7.
- Produce: nessuna interfaccia — solo documentazione.

- [x] **Step 1: Verifica finale completa**

Run in sequenza:
```bash
cargo test --workspace -- --test-threads=1
cargo fmt --check
cargo clippy --workspace --all-targets -- -D warnings
grep -rn "unwrap()\|expect(\|panic!(" crates/yggdrasil-server/src
grep -rn "eprintln!\|println!" crates/yggdrasil-server/src
```
Expected: tutti i test passano, fmt/clippy puliti, il primo grep trova solo occorrenze preesistenti fuori scope di questo piano (se ne trova di nuove nei file toccati da questo piano, vanno rimosse prima di procedere), il secondo grep non trova nulla.

- [x] **Step 2: Aggiorna `docs/progress/STATE.md`**

Aggiungi una voce nella sezione "Completato", seguendo lo stesso stile delle voci precedenti (vedi la voce "Rotte di dominio Extensions/Trunks/Queues" già presente), descrivendo: nuovo layer `tracing`+`tracing-subscriber` in `yggdrasil-server`, `ReopenableFileWriter` con reopen su `SIGHUP` (rotazione esterna via logrotate `create`), sezione `[logging]` in `config.toml`, migrazione di tutti i 55 `eprintln!`/`println!` esistenti. Aggiorna anche "PROSSIMA AZIONE CONCRETA": questo era il sotto-pezzo 1 di 5 della pulizia backlog — restano 4 sotto-pezzi (sicurezza, correttezza-robustezza, copertura-test, stile-debito-tecnico), il prossimo da scegliere con l'utente.

- [x] **Step 3: Aggiorna `docs/progress/JOURNAL.md`**

Aggiungi una voce datata per questo pezzo, stesso stile delle voci precedenti (task completati, verifiche finali, eventuali finding della review finale whole-branch una volta eseguita — questo passo va ripetuto/integrato dopo quella review, non prima).

- [x] **Step 4: Commit**

```bash
git add docs/progress/STATE.md docs/progress/JOURNAL.md
git commit -m "docs: aggiorna STATE/JOURNAL per il layer di logging strutturato"
```
