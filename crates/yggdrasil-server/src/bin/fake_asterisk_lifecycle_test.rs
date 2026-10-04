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
