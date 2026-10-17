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
//! - `.fake_asterisk_reloads`: il fake aggiunge una riga con il nome del
//!   modulo per ogni `PUT /ari/asterisk/modules/{module}` autenticato
//!   ricevuto, riuscito o no.
//! - `.fake_asterisk_reload_fails` (opzionale): se presente, i reload
//!   rispondono 500 invece di 204.
//! - `.fake_asterisk_reload_crashes` (opzionale): se presente, ogni
//!   reload ricevuto fa terminare il processo con `exit(1)` senza rispondere,
//!   per simulare un crash durante il reload.

use axum::{
    Router,
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    response::IntoResponse,
    routing::{get, put},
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
    config_dir: PathBuf,
}

fn authorized(headers: &HeaderMap, creds: &Creds) -> bool {
    headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        == creds.expected_auth_header
}

/// `PUT /ari/asterisk/modules/{module}`: registra il modulo e risponde 204,
/// o 500 se esiste `.fake_asterisk_reload_fails`.
async fn reload_module(
    headers: HeaderMap,
    Path(module): Path<String>,
    State(creds): State<Arc<Creds>>,
) -> StatusCode {
    if !authorized(&headers, &creds) {
        return StatusCode::UNAUTHORIZED;
    }
    {
        use std::io::Write;
        if let Ok(mut file) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(creds.config_dir.join(".fake_asterisk_reloads"))
        {
            let _ = writeln!(file, "{module}");
        }
    }
    if creds
        .config_dir
        .join(".fake_asterisk_reload_crashes")
        .exists()
    {
        std::process::exit(1);
    }
    if creds
        .config_dir
        .join(".fake_asterisk_reload_fails")
        .exists()
    {
        StatusCode::INTERNAL_SERVER_ERROR
    } else {
        StatusCode::NO_CONTENT
    }
}

async fn info(headers: HeaderMap, State(creds): State<Arc<Creds>>) -> impl IntoResponse {
    if !authorized(&headers, &creds) {
        return (StatusCode::UNAUTHORIZED, "").into_response();
    }

    (
        StatusCode::OK,
        axum::Json(serde_json::json!({
            "build": {
                "os": "Linux",
                "kernel": "fake",
                "machine": "x86_64",
                "options": "",
                "date": "1970-01-01 00:00:00 UTC",
                "user": "fake"
            },
            "system": { "version": "FAKE-1.0", "entity_id": "00:00:00:00:00:00" },
            "config": {
                "name": "",
                "default_language": "en",
                "setid": { "user": "", "group": "" }
            },
            "status": {
                "startup_time": "1970-01-01T00:00:00.000+0000",
                "last_reload_time": "1970-01-01T00:00:00.000+0000"
            }
        })),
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

    if let Ok(exit_after) = std::fs::read_to_string(config_dir.join(".fake_asterisk_exit_after_ms"))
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
        config_dir,
    });
    let app = Router::new()
        .route("/ari/asterisk/info", get(info))
        .route("/ari/asterisk/modules/{module}", put(reload_module))
        .with_state(state);

    let listener = TcpListener::bind(("127.0.0.1", port))
        .await
        .expect("impossibile fare bind sulla porta richiesta");
    axum::serve(listener, app)
        .await
        .expect("il server di test è terminato inaspettatamente");
}
