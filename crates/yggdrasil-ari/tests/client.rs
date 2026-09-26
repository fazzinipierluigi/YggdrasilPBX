use axum::{
    Router,
    extract::State,
    http::{HeaderMap, StatusCode},
    response::IntoResponse,
    routing::get,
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

async fn info_handler(
    headers: HeaderMap,
    State(expected): State<Arc<Expected>>,
) -> impl IntoResponse {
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
