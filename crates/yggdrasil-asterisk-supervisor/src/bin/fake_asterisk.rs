//! Binario di test: simula un processo Asterisk minimale per i test di
//! `yggdrasil-asterisk-supervisor` (Task 11). Non fa parte dell'API pubblica
//! del crate. Legge il proprio comportamento da variabili d'ambiente:
//! - `FAKE_ASTERISK_PORT`: porta su cui rispondere per `/ari/asterisk/info`.
//! - `FAKE_ASTERISK_ARI_USER` / `FAKE_ASTERISK_ARI_PASS`: credenziali attese.
//! - `FAKE_ASTERISK_EXIT_AFTER_MS` (opzionale): se presente, il processo
//!   termina con `std::process::exit(1)` dopo quel numero di millisecondi,
//!   per simulare un crash — ma solo alla PRIMA esecuzione di un dato test
//!   (vedi `crash_marker_path` sotto). Legge (senza validarlo) l'argomento
//!   `-C <path>` per individuare la directory di configurazione, così da
//!   restare coerente con l'invocazione reale di `spawn_asterisk`
//!   (`-C <config_dir>/asterisk.conf -f`).
//!
//! Nota di correzione rispetto al brief (Task 11): il brief presumeva che,
//! nei test di riavvio, `FAKE_ASTERISK_EXIT_AFTER_MS` "non venisse ricreata"
//! ai riavvii successivi. In realtà un processo figlio (`tokio::process::Command`)
//! eredita per default l'intero ambiente del processo padre (il processo di
//! test), quindi quella variabile resta impostata per TUTTI i riavvii finché
//! il test non la rimuove esplicitamente — cosa che il test non fa. Senza
//! correzione, questo produce un crash-loop infinito (verificato
//! empiricamente: il test falliva in modo deterministico, non intermittente).
//! La correzione più corretta è rendere il trigger di crash "una tantum" qui,
//! nel fixture, tramite un file marker nella directory di configurazione
//! (stabile per l'intera durata di un singolo test, univoca per test perché
//! ogni test usa una propria tempdir): alla prima esecuzione crea il marker e
//! programma il crash; alle esecuzioni successive (marker già presente) resta
//! vivo, indipendentemente dal fatto che la variabile d'ambiente sia ancora
//! impostata.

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

/// Percorso del file marker usato per garantire che il crash simulato
/// (`FAKE_ASTERISK_EXIT_AFTER_MS`) scatti al più una volta per test: deriva
/// dalla directory contenente il file passato con `-C`, che è stabile tra i
/// riavvii di uno stesso test ma univoca tra test diversi (tempdir separate).
fn crash_marker_path() -> Option<PathBuf> {
    let mut args = std::env::args();
    while let Some(arg) = args.next() {
        if arg == "-C" {
            let config_file = PathBuf::from(args.next()?);
            return config_file
                .parent()
                .map(|dir| dir.join(".fake_asterisk_crash_triggered"));
        }
    }
    None
}

/// Percorso del file marker che accumula una riga per ogni avvio del
/// processo (a differenza di `crash_marker_path`, che scatta una volta sola):
/// usato dai test per dimostrare che un riavvio reale è avvenuto (nuovo PID,
/// nuovo processo), non solo che la vecchia connessione è ancora accettata.
fn start_marker_path() -> Option<PathBuf> {
    let mut args = std::env::args();
    while let Some(arg) = args.next() {
        if arg == "-C" {
            let config_file = PathBuf::from(args.next()?);
            return config_file
                .parent()
                .map(|dir| dir.join(".fake_asterisk_starts"));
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
    if let Some(path) = start_marker_path() {
        use std::io::Write;
        if let Ok(mut file) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
        {
            let _ = writeln!(file, "start");
        }
    }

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
        let marker = crash_marker_path();
        let already_triggered = marker.as_deref().is_some_and(|p| p.exists());

        if !already_triggered {
            if let Some(path) = &marker {
                let _ = std::fs::write(path, b"");
            }
            let ms: u64 = exit_after
                .parse()
                .expect("FAKE_ASTERISK_EXIT_AFTER_MS deve essere un numero");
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
