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
