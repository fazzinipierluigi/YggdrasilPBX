# Robustezza dei test `lifecycle` — Implementation Plan

> **Chiuso.** Pezzo completato e unito in `develop` (vedi `docs/progress/JOURNAL.md`); le caselle sono state spuntate a posteriori il 2026-12-08, perché all'epoca il piano non si spuntava.

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** I test `lifecycle` di `yggdrasil-asterisk-supervisor` e `yggdrasil-server` passano anche in parallelo e non dipendono da attese a tempo fisso.

**Architecture:** I due binari fake smettono di leggere variabili d'ambiente di processo e leggono porta e credenziali dai file `http.conf` e `ari.conf` nella directory del file passato con `-C`, già scritti da `generate_minimal_config`. I test perdono `set_var` e blocchi `unsafe`, ottengono un `free_port()` senza duplicati nel binario e sostituiscono le attese fisse con polling a scadenza.

**Tech Stack:** Rust edition 2024, tokio, axum, reqwest, tempfile.

**Spec:** `docs/superpowers/specs/2026-10-04-lifecycle-test-robustness-design.md`

## Global Constraints

- Nessuna modifica al comportamento di produzione. File ammessi: i due binari fake, i due `tests/lifecycle.rs`, il modulo `tests` di `crates/yggdrasil-updater/src/install.rs`, `docs/progress/STATE.md`, `docs/progress/JOURNAL.md`.
- Il comando della suite completa resta `cargo test --workspace -- --test-threads=1`.
- Nessun test aggiunto o rimosso: il totale resta 298.
- Nessuna rinomina e nessun refactor di test non elencati.
- Commit senza trailer `Co-Authored-By` e senza riferimenti AI.
- Output di build e test su file, poi `echo EXIT_CODE=$?`. Nessuna pipe. Directory dei log: `.superpowers/sdd/2026-10-04-lifecycle-test-robustness/logs/` (git-ignored). Non usare `/tmp`.
- Ricerche strutturali (definizioni, chiamanti): strumenti `codebase-memory-mcp` (`search_graph`, `trace_path`) prima di `grep`. `grep` solo per letterali e file non di codice.
- Testi, commenti e messaggi in italiano. Identificatori nella forma originale.
- I fake sono fixture di test dietro la feature `test-fixtures`: `expect` con messaggio esplicito è ammesso lì, come oggi.

## Review Focus

Condizioni che la spec implica e che nessun test esercita. La spec vieta di aggiungere test, quindi restano punti di controllo per il reviewer, da verificare leggendo il codice:

1. Fake avviato senza `-C`, o con `http.conf`/`ari.conf` assenti: deve terminare con un messaggio che nomina il file o l'argomento mancante, non con un panic generico.
2. Password ARI che contiene `=`: il parser deve dividere sulla prima `=` della riga e conservare il resto.
3. Variabili `FAKE_ASTERISK_*` rimaste nella shell dello sviluppatore: devono essere ignorate (nessuna lettura residua).
4. Porta occupata da un processo esterno tra rilascio e bind: non coperto, rischio accettato dalla spec. Il reviewer verifica solo che `free_port()` non possa restituire due volte la stessa porta nello stesso processo.
5. Polling che scade: l'asserzione deve fallire con il valore osservato nel messaggio, non restare bloccata.

---

### Task 1: Supervisor — fake da configurazione e test paralleli (A1, A2, A3, A4)

**Files:**
- Modify: `crates/yggdrasil-asterisk-supervisor/src/bin/fake_asterisk.rs` (file intero)
- Modify: `crates/yggdrasil-asterisk-supervisor/tests/lifecycle.rs` (file intero)

**Interfaces:**
- Consumes: `yggdrasil_asterisk_supervisor::generate_minimal_config`, che scrive `http.conf` con la riga `bindport = <porta>` e `ari.conf` con sezione `[<utente>]` e riga `password = <password>`.
- Produces: contratto del fake, usato solo da questo crate. Il fake legge la directory di configurazione dal genitore del file passato con `-C`. File letti: `http.conf`, `ari.conf`, `.fake_asterisk_exit_after_ms` (opzionale, millisecondi). File scritti: `.fake_asterisk_starts` (una riga per avvio), `.fake_asterisk_crash_triggered`.

- [x] **Step 1: Riprodurre il fallimento in parallelo**

```bash
mkdir -p .superpowers/sdd/2026-10-04-lifecycle-test-robustness/logs
for i in 1 2 3; do cargo test -p yggdrasil-asterisk-supervisor --test lifecycle > .superpowers/sdd/2026-10-04-lifecycle-test-robustness/logs/t1-before-$i.log 2>&1; echo "run $i EXIT_CODE=$?"; done
```

Expected: almeno un run con `EXIT_CODE=101`; nel log `impossibile fare bind sulla porta richiesta: Os { code: 98, kind: AddrInUse`.

- [x] **Step 2: Riscrivere il fake**

Sostituire l'intero contenuto di `crates/yggdrasil-asterisk-supervisor/src/bin/fake_asterisk.rs` con:

```rust
//! Binario di test: simula un processo Asterisk minimale per i test di
//! `yggdrasil-asterisk-supervisor`. Non fa parte dell'API pubblica del crate.
//!
//! Legge il proprio comportamento dalla directory di configurazione, cioè
//! quella che contiene il file passato con `-C` (stessa invocazione di
//! `spawn_asterisk`: `-C <config_dir>/asterisk.conf -f`). Non legge variabili
//! d'ambiente: l'ambiente è globale al processo di test, quindi due test in
//! parallelo si passerebbero la porta l'uno dell'altro.
//! - `http.conf`: riga `bindport = N`, porta su cui rispondere per
//!   `/ari/asterisk/info`.
//! - `ari.conf`: la prima sezione diversa da `[general]` è l'utente atteso,
//!   la sua riga `password = ...` è la password attesa.
//! - `.fake_asterisk_exit_after_ms` (opzionale): se presente, il processo
//!   termina con `std::process::exit(1)` dopo quel numero di millisecondi,
//!   per simulare un crash. Scatta una sola volta per directory: alla prima
//!   esecuzione il fake crea `.fake_asterisk_crash_triggered` e programma il
//!   crash, alle esecuzioni successive resta vivo. Senza questo marker il
//!   file resterebbe valido a ogni riavvio e il test andrebbe in crash-loop.
//! - `.fake_asterisk_starts`: il fake aggiunge una riga a ogni avvio. I test
//!   la usano per dimostrare che un riavvio reale è avvenuto.

use axum::{
    Router,
    extract::State,
    http::{HeaderMap, StatusCode},
    response::IntoResponse,
    routing::get,
};
use base64::Engine;
use std::path::PathBuf;
use std::sync::Arc;
use tokio::net::TcpListener;

/// Directory di configurazione: quella che contiene il file passato con `-C`.
/// È stabile tra i riavvii di uno stesso test e univoca tra test diversi
/// (tempdir separate).
fn config_dir() -> Option<PathBuf> {
    let mut args = std::env::args();
    while let Some(arg) = args.next() {
        if arg == "-C" {
            let config_file = PathBuf::from(args.next()?);
            return config_file.parent().map(|dir| dir.to_path_buf());
        }
    }
    None
}

/// Valore della prima riga `chiave = valore`. Divide sulla prima `=`.
fn conf_value(contents: &str, key: &str) -> Option<String> {
    contents.lines().find_map(|line| {
        let (found_key, value) = line.split_once('=')?;
        (found_key.trim() == key).then(|| value.trim().to_string())
    })
}

/// Utente e password ARI: prima sezione diversa da `[general]` e la sua
/// riga `password = ...`.
fn ari_credentials(contents: &str) -> Option<(String, String)> {
    let mut user: Option<String> = None;
    for line in contents.lines() {
        let line = line.trim();
        if let Some(name) = line
            .strip_prefix('[')
            .and_then(|rest| rest.strip_suffix(']'))
        {
            if name != "general" && user.is_none() {
                user = Some(name.to_string());
            }
            continue;
        }
        if let Some(user) = &user
            && let Some((key, value)) = line.split_once('=')
            && key.trim() == "password"
        {
            return Some((user.clone(), value.trim().to_string()));
        }
    }
    None
}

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
    let config_dir = config_dir().expect("argomento `-C <file di configurazione>` mancante");

    {
        use std::io::Write;
        if let Ok(mut file) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(config_dir.join(".fake_asterisk_starts"))
        {
            let _ = writeln!(file, "start");
        }
    }

    let http_conf = std::fs::read_to_string(config_dir.join("http.conf"))
        .expect("http.conf non leggibile nella directory di configurazione");
    let port: u16 = conf_value(&http_conf, "bindport")
        .expect("riga `bindport` assente in http.conf")
        .parse()
        .expect("`bindport` in http.conf deve essere un numero di porta valido");

    let ari_conf = std::fs::read_to_string(config_dir.join("ari.conf"))
        .expect("ari.conf non leggibile nella directory di configurazione");
    let (user, pass) =
        ari_credentials(&ari_conf).expect("utente ARI con `password` assente in ari.conf");
    let expected_auth_header = format!(
        "Basic {}",
        base64::engine::general_purpose::STANDARD.encode(format!("{user}:{pass}"))
    );

    if let Ok(exit_after) =
        std::fs::read_to_string(config_dir.join(".fake_asterisk_exit_after_ms"))
    {
        let marker = config_dir.join(".fake_asterisk_crash_triggered");
        if !marker.exists() {
            let _ = std::fs::write(&marker, b"");
            let ms: u64 = exit_after
                .trim()
                .parse()
                .expect(".fake_asterisk_exit_after_ms deve contenere un numero");
            tokio::spawn(async move {
                tokio::time::sleep(std::time::Duration::from_millis(ms)).await;
                std::process::exit(1);
            });
        }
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

- [x] **Step 3: Riscrivere i test**

Sostituire l'intero contenuto di `crates/yggdrasil-asterisk-supervisor/tests/lifecycle.rs` con:

```rust
use std::collections::BTreeSet;
use std::path::Path;
use std::sync::Mutex;
use std::time::Duration;
use yggdrasil_asterisk_supervisor::{BackoffConfig, SupervisorConfig, run};

/// Scadenza e intervallo dei polling: i test girano in parallelo, quindi i
/// tempi di avvio del processo fake non sono prevedibili.
const POLL_DEADLINE: Duration = Duration::from_secs(5);
const POLL_INTERVAL: Duration = Duration::from_millis(50);

fn fake_asterisk_path() -> std::path::PathBuf {
    std::path::PathBuf::from(env!("CARGO_BIN_EXE_fake_asterisk"))
}

/// Porta libera mai consegnata prima in questo processo di test. Il kernel
/// può riassegnare una porta appena rilasciata: senza il registro due test
/// in parallelo possono ricevere la stessa porta. `BTreeSet` perché
/// `HashSet::new` non è `const`.
fn free_port() -> u16 {
    static HANDED_OUT: Mutex<BTreeSet<u16>> = Mutex::new(BTreeSet::new());
    loop {
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        if HANDED_OUT.lock().unwrap().insert(port) {
            return port;
        }
    }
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

/// Numero di avvii del processo fake registrati nella directory di
/// configurazione (una riga per avvio).
fn start_count(config_dir: &Path) -> usize {
    std::fs::read_to_string(config_dir.join(".fake_asterisk_starts"))
        .unwrap_or_default()
        .lines()
        .count()
}

/// Attende che gli avvii registrati siano almeno `at_least`. Ritorna
/// l'ultimo conteggio osservato, anche se la scadenza è passata.
async fn wait_for_starts(config_dir: &Path, at_least: usize) -> usize {
    let deadline = tokio::time::Instant::now() + POLL_DEADLINE;
    loop {
        let count = start_count(config_dir);
        if count >= at_least || tokio::time::Instant::now() >= deadline {
            return count;
        }
        tokio::time::sleep(POLL_INTERVAL).await;
    }
}

/// Attende che la porta accetti connessioni. `false` se la scadenza passa.
async fn wait_for_listening(port: u16) -> bool {
    let deadline = tokio::time::Instant::now() + POLL_DEADLINE;
    loop {
        let connect = tokio::time::timeout(
            Duration::from_millis(500),
            tokio::net::TcpStream::connect(("127.0.0.1", port)),
        )
        .await;
        if matches!(connect, Ok(Ok(_))) {
            return true;
        }
        if tokio::time::Instant::now() >= deadline {
            return false;
        }
        tokio::time::sleep(POLL_INTERVAL).await;
    }
}

#[tokio::test]
async fn run_starts_the_process_and_stops_on_shutdown() {
    let tmp = tempfile::tempdir().unwrap();
    let port = free_port();
    let config = test_config(tmp.path().to_path_buf(), port);
    std::fs::create_dir_all(&config.config_dir).unwrap();
    yggdrasil_asterisk_supervisor::generate_minimal_config(&config).unwrap();

    let (shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel();
    let binary = fake_asterisk_path();

    let handle = tokio::spawn(async move {
        run(
            config,
            Some(binary),
            async move {
                let _ = shutdown_rx.await;
            },
            std::sync::Arc::new(tokio::sync::Notify::new()),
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
    yggdrasil_asterisk_supervisor::generate_minimal_config(&config).unwrap();
    let config_dir = config.config_dir.clone();

    // Il processo va in crash dopo 300 ms dal primo avvio. Il fake attiva il
    // crash una sola volta per directory, quindi dopo il riavvio resta vivo.
    std::fs::write(config_dir.join(".fake_asterisk_exit_after_ms"), "300").unwrap();

    let (shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel();
    let binary = fake_asterisk_path();

    let handle = tokio::spawn(async move {
        run(
            config,
            Some(binary),
            async move {
                let _ = shutdown_rx.await;
            },
            std::sync::Arc::new(tokio::sync::Notify::new()),
        )
        .await
    });

    // Due avvii registrati: il supervisor ha rilevato il crash e ha
    // rilanciato il processo.
    let starts = wait_for_starts(&config_dir, 2).await;

    let ari = yggdrasil_ari::AriClient::new(
        format!("http://127.0.0.1:{port}/ari"),
        "yggdrasil",
        "changeme",
    );
    let deadline = tokio::time::Instant::now() + POLL_DEADLINE;
    let mut post_restart_ping = ari.ping().await;
    while post_restart_ping.is_err() && tokio::time::Instant::now() < deadline {
        tokio::time::sleep(POLL_INTERVAL).await;
        post_restart_ping = ari.ping().await;
    }

    let _ = shutdown_tx.send(());
    let _ = tokio::time::timeout(Duration::from_secs(5), handle).await;

    assert!(
        starts >= 2,
        "il processo deve essere stato riavviato dopo il crash (avvii: {starts})"
    );
    assert!(
        post_restart_ping.is_ok(),
        "il processo dovrebbe essere stato riavviato ed essere di nuovo raggiungibile"
    );
}

#[tokio::test]
async fn reload_signal_restarts_immediately_without_backoff() {
    let tmp = tempfile::tempdir().unwrap();
    let port = free_port();
    let mut config = test_config(tmp.path().to_path_buf(), port);
    config.restart_backoff.initial_delay = Duration::from_secs(30); // deliberatamente alto:
    // se il reload rispettasse (per errore) il backoff, il test fallirebbe per timeout
    yggdrasil_asterisk_supervisor::generate_minimal_config(&config).unwrap();
    let config_dir = config.config_dir.clone();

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

    let starts_before_reload = wait_for_starts(&config_dir, 1).await;
    assert_eq!(
        starts_before_reload, 1,
        "prima del reload il processo deve essere partito esattamente una volta"
    );

    reload.notify_one();

    // Dimostra un vero riavvio del processo (nuovo avvio), non solo la
    // sopravvivenza del vecchio processo. La scadenza del polling (5 s) è
    // molto sotto il backoff di 30 s configurato sopra: se il reload avesse
    // (erroneamente) applicato il backoff, il secondo avvio non arriverebbe
    // in tempo.
    let starts_after_reload = wait_for_starts(&config_dir, 2).await;
    assert!(
        starts_after_reload >= 2,
        "il processo deve essere stato riavviato entro 5 s dal reload, senza attendere il backoff di 30 s (avvii: {starts_after_reload})"
    );

    assert!(
        wait_for_listening(port).await,
        "il processo deve essere di nuovo in ascolto dopo il reload"
    );

    handle.abort();
}

#[tokio::test]
async fn shutdown_interrupts_restart_backoff() {
    let tmp = tempfile::tempdir().unwrap();
    let mut config = test_config(tmp.path().to_path_buf(), free_port());
    config.health_check_interval = Duration::from_millis(10);
    config.restart_backoff = BackoffConfig {
        initial_delay: Duration::from_secs(60),
        max_delay: Duration::from_secs(60),
        multiplier: 2.0,
    };
    let reload = std::sync::Arc::new(tokio::sync::Notify::new());
    // /bin/false esce subito: il primo crash attiva il backoff da 60 s.
    let shutdown = async { tokio::time::sleep(Duration::from_millis(500)).await };

    let started = std::time::Instant::now();
    let result = run(
        config,
        Some(std::path::PathBuf::from("/bin/false")),
        shutdown,
        reload,
    )
    .await;

    assert!(result.is_ok());
    assert!(started.elapsed() < Duration::from_secs(5));
}
```

- [x] **Step 4: Verificare 10 run paralleli**

```bash
for i in 1 2 3 4 5 6 7 8 9 10; do cargo test -p yggdrasil-asterisk-supervisor --test lifecycle > .superpowers/sdd/2026-10-04-lifecycle-test-robustness/logs/t1-after-$i.log 2>&1; echo "run $i EXIT_CODE=$?"; done
```

Expected: `EXIT_CODE=0` per tutti e 10; ogni log contiene `test result: ok. 4 passed; 0 failed`.

- [x] **Step 5: Verificare suite del crate, clippy, fmt e assenza dell'ambiente**

```bash
cargo test -p yggdrasil-asterisk-supervisor -- --test-threads=1 > .superpowers/sdd/2026-10-04-lifecycle-test-robustness/logs/t1-crate.log 2>&1; echo EXIT_CODE=$?
cargo clippy -p yggdrasil-asterisk-supervisor --all-targets -- -D warnings > .superpowers/sdd/2026-10-04-lifecycle-test-robustness/logs/t1-clippy.log 2>&1; echo EXIT_CODE=$?
cargo fmt --all --check > .superpowers/sdd/2026-10-04-lifecycle-test-robustness/logs/t1-fmt.log 2>&1; echo EXIT_CODE=$?
grep -rn 'FAKE_ASTERISK_\|set_var\|remove_var' crates/yggdrasil-asterisk-supervisor; echo EXIT_CODE=$?
```

Expected: i primi tre `EXIT_CODE=0`. Il `grep` non stampa righe e dà `EXIT_CODE=1`.

- [x] **Step 6: Commit**

```bash
git add crates/yggdrasil-asterisk-supervisor/src/bin/fake_asterisk.rs crates/yggdrasil-asterisk-supervisor/tests/lifecycle.rs
git commit -m "test: lifecycle del supervisor senza variabili d'ambiente, sicuro in parallelo"
```

---

### Task 2: Server — fake da configurazione, probe con retry (A1, A2, A3, B, C)

**Files:**
- Modify: `crates/yggdrasil-server/src/bin/fake_asterisk_lifecycle_test.rs` (file intero)
- Modify: `crates/yggdrasil-server/tests/lifecycle.rs` (file intero)

**Interfaces:**
- Consumes: `yggdrasil_asterisk_supervisor::generate_minimal_config`, che scrive `http.conf` (`bindport = <porta>`) e `ari.conf` (`[<utente>]`, `password = <password>`). Il supervisor avvia il binario con `-C <config_dir>/asterisk.conf -f`.
- Produces: niente usato da altri task.

- [x] **Step 1: Riscrivere il fake**

Sostituire l'intero contenuto di `crates/yggdrasil-server/src/bin/fake_asterisk_lifecycle_test.rs` con:

```rust
//! Binario di test: simula un processo Asterisk minimale per i test di
//! `tests/lifecycle.rs` in questo crate. Non fa parte dell'API pubblica del
//! crate. Duplica intenzionalmente lo stesso fixture già esistente in
//! `yggdrasil-asterisk-supervisor` — un `[[bin]]` di test deve vivere nel
//! crate che lo consuma tramite `env!("CARGO_BIN_EXE_...")`.
//!
//! Legge porta e credenziali dalla directory che contiene il file passato
//! con `-C`: `bindport = N` in `http.conf`, prima sezione diversa da
//! `[general]` e relativa `password = ...` in `ari.conf`. Non legge variabili
//! d'ambiente: l'ambiente è globale al processo di test e non è sicuro con
//! test in parallelo.

use axum::{
    Router,
    extract::State,
    http::{HeaderMap, StatusCode},
    response::IntoResponse,
    routing::get,
};
use base64::Engine;
use std::path::PathBuf;
use std::sync::Arc;
use tokio::net::TcpListener;

/// Directory di configurazione: quella che contiene il file passato con `-C`.
fn config_dir() -> Option<PathBuf> {
    let mut args = std::env::args();
    while let Some(arg) = args.next() {
        if arg == "-C" {
            let config_file = PathBuf::from(args.next()?);
            return config_file.parent().map(|dir| dir.to_path_buf());
        }
    }
    None
}

/// Valore della prima riga `chiave = valore`. Divide sulla prima `=`.
fn conf_value(contents: &str, key: &str) -> Option<String> {
    contents.lines().find_map(|line| {
        let (found_key, value) = line.split_once('=')?;
        (found_key.trim() == key).then(|| value.trim().to_string())
    })
}

/// Utente e password ARI: prima sezione diversa da `[general]` e la sua
/// riga `password = ...`.
fn ari_credentials(contents: &str) -> Option<(String, String)> {
    let mut user: Option<String> = None;
    for line in contents.lines() {
        let line = line.trim();
        if let Some(name) = line
            .strip_prefix('[')
            .and_then(|rest| rest.strip_suffix(']'))
        {
            if name != "general" && user.is_none() {
                user = Some(name.to_string());
            }
            continue;
        }
        if let Some(user) = &user
            && let Some((key, value)) = line.split_once('=')
            && key.trim() == "password"
        {
            return Some((user.clone(), value.trim().to_string()));
        }
    }
    None
}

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
    let config_dir = config_dir().expect("argomento `-C <file di configurazione>` mancante");

    let http_conf = std::fs::read_to_string(config_dir.join("http.conf"))
        .expect("http.conf non leggibile nella directory di configurazione");
    let port: u16 = conf_value(&http_conf, "bindport")
        .expect("riga `bindport` assente in http.conf")
        .parse()
        .expect("`bindport` in http.conf deve essere un numero di porta valido");

    let ari_conf = std::fs::read_to_string(config_dir.join("ari.conf"))
        .expect("ari.conf non leggibile nella directory di configurazione");
    let (user, pass) =
        ari_credentials(&ari_conf).expect("utente ARI con `password` assente in ari.conf");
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

- [x] **Step 2: Riscrivere i test**

Sostituire l'intero contenuto di `crates/yggdrasil-server/tests/lifecycle.rs` con:

```rust
use axum::{Router, routing::get};
use std::collections::BTreeSet;
use std::net::{IpAddr, Ipv4Addr};
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Duration;
use tracing::level_filters::LevelFilter;
use yggdrasil_asterisk_supervisor::{BackoffConfig, SupervisorConfig};
use yggdrasil_server::{Config, LoggingConfig, Mode, run_with_asterisk};

/// Porta libera mai consegnata prima in questo processo di test. Il kernel
/// può riassegnare una porta appena rilasciata: senza il registro due test
/// in parallelo possono ricevere la stessa porta. `BTreeSet` perché
/// `HashSet::new` non è `const`.
fn free_port() -> u16 {
    static HANDED_OUT: Mutex<BTreeSet<u16>> = Mutex::new(BTreeSet::new());
    loop {
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        if HANDED_OUT.lock().unwrap().insert(port) {
            return port;
        }
    }
}

fn test_http_config(port: u16) -> Config {
    Config {
        mode: Mode::DirectHttp,
        bind_addr: IpAddr::V4(Ipv4Addr::LOCALHOST),
        http_port: port,
        domain: None,
        logging: LoggingConfig {
            path: PathBuf::from("/tmp/test.log"),
            level: LevelFilter::INFO,
        },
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

    yggdrasil_asterisk_supervisor::generate_minimal_config(&asterisk_config).unwrap();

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
            std::sync::Arc::new(tokio::sync::Notify::new()),
        ),
    )
    .await
    .expect("run_with_asterisk non è tornato entro il timeout");

    assert!(result.is_err());

    // Il listener HTTP deve essere stato chiuso insieme al fallimento Asterisk:
    // un tentativo di connessione alla stessa porta ora fallisce.
    let connect_result = tokio::time::timeout(
        Duration::from_millis(500),
        tokio::net::TcpStream::connect(("127.0.0.1", http_port)),
    )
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
    // Un binario che esiste sempre e resta vivo indefinitamente: il fake legge
    // porta e credenziali dai file scritti qui sotto da `generate_minimal_config`.
    let fake_asterisk = PathBuf::from(env!("CARGO_BIN_EXE_fake_asterisk_lifecycle_test"));
    let app = Router::new().route("/ping", get(|| async { "pong" }));
    let (shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel::<()>();

    yggdrasil_asterisk_supervisor::generate_minimal_config(&asterisk_config).unwrap();

    // Valori ARI copiati prima dello spawn, perché `asterisk_config` viene mosso.
    let ari_port = asterisk_config.ari_port;
    let ari_username = asterisk_config.ari_username.clone();
    let ari_password = asterisk_config.ari_password.clone();

    let handle = tokio::spawn(run_with_asterisk(
        test_http_config(http_port),
        app,
        asterisk_config,
        Some(fake_asterisk),
        async move {
            let _ = shutdown_rx.await;
        },
        std::sync::Arc::new(tokio::sync::Notify::new()),
    ));

    // Prima dello shutdown, entrambi i sottosistemi devono essere operativi.
    // I tempi di avvio non sono prevedibili con test in parallelo: ogni probe
    // riprova per al massimo 5 s, con timeout di 1 s per richiesta.
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(1))
        .build()
        .unwrap();

    let ping_url = format!("http://127.0.0.1:{http_port}/ping");
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    let http_response = loop {
        match client.get(&ping_url).send().await {
            Ok(response) => break response,
            Err(error) => assert!(
                tokio::time::Instant::now() < deadline,
                "HTTP /ping non raggiungibile prima dello shutdown: {error}"
            ),
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    };
    assert_eq!(
        http_response.status(),
        reqwest::StatusCode::OK,
        "HTTP /ping non risponde 200 prima dello shutdown"
    );
    assert_eq!(
        http_response.text().await.unwrap(),
        "pong",
        "body di HTTP /ping inatteso prima dello shutdown"
    );

    // Il probe ARI usa `/ari/asterisk/info`, lo stesso endpoint del supervisor
    // e l'unico servito dal fake asterisk.
    let ari_url = format!("http://127.0.0.1:{ari_port}/ari/asterisk/info");
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    let mut ari_ok = false;
    let mut last_ari_outcome = String::from("nessun tentativo");
    while tokio::time::Instant::now() < deadline {
        match client
            .get(&ari_url)
            .basic_auth(&ari_username, Some(&ari_password))
            .send()
            .await
        {
            Ok(response) if response.status() == reqwest::StatusCode::OK => {
                ari_ok = true;
                break;
            }
            Ok(response) => last_ari_outcome = format!("status {}", response.status()),
            Err(error) => last_ari_outcome = format!("errore di connessione: {error}"),
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(
        ari_ok,
        "ARI non risponde 200 prima dello shutdown (ultimo esito: {last_ari_outcome})"
    );

    let _ = shutdown_tx.send(());

    let result = tokio::time::timeout(Duration::from_secs(5), handle)
        .await
        .expect("run_with_asterisk non è tornato entro il timeout")
        .unwrap();

    assert!(result.is_ok());
}
```

- [x] **Step 3: Verificare 10 run paralleli**

```bash
mkdir -p .superpowers/sdd/2026-10-04-lifecycle-test-robustness/logs
for i in 1 2 3 4 5 6 7 8 9 10; do cargo test -p yggdrasil-server --test lifecycle > .superpowers/sdd/2026-10-04-lifecycle-test-robustness/logs/t2-after-$i.log 2>&1; echo "run $i EXIT_CODE=$?"; done
```

Expected: `EXIT_CODE=0` per tutti e 10; ogni log contiene `test result: ok. 2 passed; 0 failed`.

- [x] **Step 4: Controllo di mutazione del messaggio ARI**

Dimostra che il messaggio della voce C riporta l'esito reale. Usare un `CARGO_TARGET_DIR` separato: un binario stale ha già causato falsi fallimenti.

In `crates/yggdrasil-server/tests/lifecycle.rs`, cambiare temporaneamente `.basic_auth(&ari_username, Some(&ari_password))` in `.basic_auth(&ari_username, Some("sbagliata"))`, poi:

```bash
CARGO_TARGET_DIR=.superpowers/sdd/2026-10-04-lifecycle-test-robustness/target-mut cargo test -p yggdrasil-server --test lifecycle clean_shutdown > .superpowers/sdd/2026-10-04-lifecycle-test-robustness/logs/t2-mut.log 2>&1; echo EXIT_CODE=$?
```

Expected: `EXIT_CODE=101`; il log contiene `ultimo esito: status 401 Unauthorized`.

Poi ripristinare la riga originale e verificare che non resti traccia:

```bash
git diff --stat crates/yggdrasil-server/tests/lifecycle.rs
grep -n 'sbagliata' crates/yggdrasil-server/tests/lifecycle.rs; echo EXIT_CODE=$?
```

Expected: il `grep` non stampa righe e dà `EXIT_CODE=1`.

- [x] **Step 5: Verificare clippy, fmt e assenza dell'ambiente**

```bash
cargo clippy -p yggdrasil-server --all-targets -- -D warnings > .superpowers/sdd/2026-10-04-lifecycle-test-robustness/logs/t2-clippy.log 2>&1; echo EXIT_CODE=$?
cargo fmt --all --check > .superpowers/sdd/2026-10-04-lifecycle-test-robustness/logs/t2-fmt.log 2>&1; echo EXIT_CODE=$?
grep -rn 'FAKE_ASTERISK_\|set_var\|remove_var' crates/yggdrasil-server; echo EXIT_CODE=$?
```

Expected: i primi due `EXIT_CODE=0`. Il `grep` non stampa righe e dà `EXIT_CODE=1`.

- [x] **Step 6: Commit**

```bash
git add crates/yggdrasil-server/src/bin/fake_asterisk_lifecycle_test.rs crates/yggdrasil-server/tests/lifecycle.rs
git commit -m "test: lifecycle del server senza variabili d'ambiente, probe con retry e timeout"
```

---

### Task 3: Updater — import ridondante e timeout del test body-stall (L)

**Files:**
- Modify: `crates/yggdrasil-updater/src/install.rs:159` e `:250` (solo modulo `tests`)

**Interfaces:**
- Consumes: niente.
- Produces: niente.

- [x] **Step 1: Rimuovere l'import ridondante**

Nel modulo `tests` di `crates/yggdrasil-updater/src/install.rs`, da:

```rust
    use super::*;
    use axum::body::Body;
    use axum::{Router, routing::get};
    use futures::StreamExt;
    use std::convert::Infallible;
```

a:

```rust
    use super::*;
    use axum::body::Body;
    use axum::{Router, routing::get};
    use std::convert::Infallible;
```

`StreamExt` resta disponibile tramite `use super::*` (import a riga 2 del file), e serve a `.chain(...)` nel test `download_body_stall_hits_timeout`.

- [x] **Step 2: Alzare il timeout del test body-stall**

Nel test `download_body_stall_hits_timeout`, da:

```rust
            Duration::from_millis(300),
            MAX_DOWNLOAD_BYTES,
```

a:

```rust
            Duration::from_secs(1),
            MAX_DOWNLOAD_BYTES,
```

Lo stallo del server resta `Duration::from_secs(3)`: il test continua a scadere sul body. Non toccare il `Duration::from_millis(100)` del test `download_slower_than_timeout_fails`.

- [x] **Step 3: Verificare**

```bash
mkdir -p .superpowers/sdd/2026-10-04-lifecycle-test-robustness/logs
cargo test -p yggdrasil-updater > .superpowers/sdd/2026-10-04-lifecycle-test-robustness/logs/t3-test.log 2>&1; echo EXIT_CODE=$?
cargo clippy -p yggdrasil-updater --all-targets -- -D warnings > .superpowers/sdd/2026-10-04-lifecycle-test-robustness/logs/t3-clippy.log 2>&1; echo EXIT_CODE=$?
cargo fmt --all --check > .superpowers/sdd/2026-10-04-lifecycle-test-robustness/logs/t3-fmt.log 2>&1; echo EXIT_CODE=$?
```

Expected: tre `EXIT_CODE=0`; nessun test fallito in `t3-test.log`.

Se la compilazione fallisce con `no method named chain` dopo lo Step 1, l'import non è ridondante: ripristinarlo, lasciare solo lo Step 2 e segnalarlo nel report.

- [x] **Step 4: Commit**

```bash
git add crates/yggdrasil-updater/src/install.rs
git commit -m "test: updater, import ridondante rimosso e timeout body-stall a 1 s"
```

---

### Task 4: Verifica finale e documentazione di stato

**Files:**
- Modify: `docs/progress/STATE.md`
- Modify: `docs/progress/JOURNAL.md`

**Interfaces:**
- Consumes: i commit dei Task 1, 2 e 3.
- Produces: niente.

- [x] **Step 1: Suite completa, clippy, fmt**

```bash
mkdir -p .superpowers/sdd/2026-10-04-lifecycle-test-robustness/logs
cargo test --workspace -- --test-threads=1 > .superpowers/sdd/2026-10-04-lifecycle-test-robustness/logs/t4-suite.log 2>&1; echo EXIT_CODE=$?
cargo clippy --workspace --all-targets -- -D warnings > .superpowers/sdd/2026-10-04-lifecycle-test-robustness/logs/t4-clippy.log 2>&1; echo EXIT_CODE=$?
cargo fmt --all --check > .superpowers/sdd/2026-10-04-lifecycle-test-robustness/logs/t4-fmt.log 2>&1; echo EXIT_CODE=$?
grep -c 'test result: ok' .superpowers/sdd/2026-10-04-lifecycle-test-robustness/logs/t4-suite.log
grep -n 'FAILED\|failed;' .superpowers/sdd/2026-10-04-lifecycle-test-robustness/logs/t4-suite.log
```

Expected: tre `EXIT_CODE=0`. Sommando i `N passed` delle righe `test result: ok` il totale è 298, con `0 failed` ovunque. La suite richiede Docker (testcontainers per MongoDB). Se Docker non è disponibile, fermarsi e segnalarlo: non dichiarare la suite verde.

- [x] **Step 2: Aggiornare la nota operativa in `STATE.md`**

Nel paragrafo **yggdrasil-asterisk-supervisor**, da:

```
  3 install + 2 lifecycle, dopo il fix finale su versionamento e permessi file). Nota
  operativa: i test in `tests/lifecycle.rs` condividono variabili d'ambiente e vanno
  eseguiti con `cargo test -p yggdrasil-asterisk-supervisor -- --test-threads=1`.
```

a:

```
  3 install + 2 lifecycle, dopo il fix finale su versionamento e permessi file). Nota
  operativa: dal 2026-10-04 i test in `tests/lifecycle.rs` non usano più variabili
  d'ambiente e non richiedono `--test-threads=1` (vedi "Robustezza dei test lifecycle").
```

- [x] **Step 3: Aggiungere la voce di completamento in `STATE.md`**

Aggiornare la prima riga di data in `Aggiornato: 2026-10-04 (backlog residuo, tema 1 di 3: robustezza test lifecycle)`.

Inserire, subito prima di `## PROSSIMA AZIONE CONCRETA`:

```
- **Robustezza dei test `lifecycle`** (backlog residuo, tema 1 di 3; branch
  `feat/lifecycle-test-robustness`, elenco in `git log --oneline develop..HEAD`): solo test e
  fixture, nessuna modifica al comportamento di produzione. I due binari fake leggono porta e
  credenziali da `http.conf` e `ari.conf` nella directory passata con `-C`, non più da
  variabili d'ambiente di processo; spariti `set_var` e blocchi `unsafe`. `free_port()` non
  consegna due volte la stessa porta nello stesso binario di test. Attese a tempo fisso
  sostituite da polling con scadenza di 5 s. Probe HTTP `/ping` con retry e timeout di 1 s;
  il messaggio ARI riporta l'ultimo esito. Updater: import ridondante rimosso, timeout del
  test body-stall a 1 s. Causa della race verificata su HEAD `c377688` prima del fix:
  supervisor 6 run paralleli falliti su 6 (`AddrInUse`), server 1 su 6.
  Testato: 10 run paralleli consecutivi verdi per ciascuno dei due `lifecycle`; suite completa
  298 test passati, 0 falliti; clippy e `cargo fmt` puliti.
```

Nella sezione `## PROSSIMA AZIONE CONCRETA`, sostituire le voci di backlog `(a)`, `(b)`, `(c)` e `(g)` con una sola riga:

```
  (a)(b)(c) chiuse dal tema 1 (robustezza test lifecycle); (g) boilerplate nei test di
  `extensions.rs`/`trunks.rs` scartata come estetica;
```

Lasciare invariate `(d)`, `(e)`, `(f)`.

- [x] **Step 4: Aggiungere la voce in `JOURNAL.md`**

Aggiungere in fondo al file:

```
## 2026-10-04 — Backlog residuo, tema 1: robustezza dei test `lifecycle`

Pezzo eseguito sul branch `feat/lifecycle-test-robustness`, spec in
`docs/superpowers/specs/2026-10-04-lifecycle-test-robustness-design.md`, piano in
`docs/superpowers/plans/2026-10-04-lifecycle-test-robustness.md`. Solo test e fixture.

Triage del backlog residuo (voci a–l) fatto sul codice a HEAD `c377688`. Race riprodotta prima
del fix: supervisor 6 run paralleli falliti su 6, server 1 su 6.
- Causa nel supervisor: `FAKE_ASTERISK_PORT` è globale al processo di test, i processi figli
  ereditano il valore dell'ultimo `set_var` e fanno bind sulla stessa porta.
- Causa nel server: `free_port()` bind-then-release, porta riassegnata a un altro test.

Voci chiuse:
- A1/A2: i fake leggono `http.conf` e `ari.conf` dalla directory passata con `-C`; crash
  simulato tramite il file `.fake_asterisk_exit_after_ms`; nessun `set_var` nei test.
- A3: `free_port()` con registro statico per binario di test.
- A4: polling con scadenza di 5 s al posto delle attese fisse nel supervisor.
- B: probe HTTP `/ping` con retry e timeout di 1 s.
- C: il messaggio ARI riporta l'ultimo esito (status o errore di connessione).
- L: import ridondante rimosso e timeout body-stall a 1 s in `yggdrasil-updater`.

Decisioni:
- Il comando della suite completa resta `cargo test --workspace -- --test-threads=1`.
- `BTreeSet` al posto di `HashSet` nel registro delle porte: `HashSet::new` non è `const`.
- Rischio accettato: un processo esterno può occupare la porta tra rilascio e bind.

Scartate nel triage: boilerplate nei test di `extensions.rs`/`trunks.rs` (estetico).
Riclassificata: healthz senza tenant non risponde 404 ma 503/500 (va nel tema 2).
Nuova voce emersa: SIGTERM non gestito in `main.rs` (va nel tema 2).

Verifiche finali: 10 run paralleli verdi per ciascun `lifecycle`; suite completa 298 passati,
0 falliti; `clippy -D warnings` e `cargo fmt --all --check` puliti.

### Backlog residuo ancora aperto

- Tema 2, correttezza runtime: cookie non rimosso sul 401, collisione Extension/Queue,
  `ctrl_c` fallito, reload durante il backoff, SIGTERM, healthz sotto `resolve_tenant`.
- Tema 3, file e persistenza: `generate_config` atomico e serializzato, pulizia dei
  `.download-*.tmp`, lease su `provision_tenant`.
- Poi, come pezzo separato: packaging/deploy.
```

- [x] **Step 5: Commit**

```bash
git add docs/progress/STATE.md docs/progress/JOURNAL.md
git commit -m "docs: stato tema 1 backlog residuo, robustezza test lifecycle"
```
