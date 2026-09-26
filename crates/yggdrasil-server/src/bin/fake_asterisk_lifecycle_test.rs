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
