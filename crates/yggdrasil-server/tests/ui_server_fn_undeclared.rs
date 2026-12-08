//! Prova che l'inventario delle server function fallisce davvero: questo
//! binario di test registra una server function NON dichiarata in
//! `UI_SERVER_FNS` (solo qui, mai nel codice di produzione) e verifica che
//! il controllo la segnali e che la guardia la rifiuti a runtime.

use axum::http::StatusCode;
use tower::ServiceExt;
use yggdrasil_server::ui_auth::undeclared_server_fns;

#[leptos::server(prefix = "/api", endpoint = "fittizia_non_dichiarata")]
pub async fn fittizia_non_dichiarata() -> Result<String, leptos::prelude::ServerFnError> {
    Ok("dati".to_string())
}

#[test]
fn an_undeclared_server_fn_is_reported() {
    let naked = undeclared_server_fns();
    assert_eq!(naked, vec!["/api/fittizia_non_dichiarata".to_string()]);
}

#[tokio::test]
async fn the_guard_rejects_an_undeclared_server_fn() {
    let mongo = yggdrasil_db::MongoContext::connect("mongodb://127.0.0.1:1/")
        .await
        .unwrap();
    let state = yggdrasil_server::AppState {
        contacts_lookup: Default::default(),
        mongo: std::sync::Arc::new(mongo),
        key: axum_extra::extract::cookie::Key::generate(),
        shutdown: tokio_util::sync::CancellationToken::new(),
        asterisk_reload: std::sync::Arc::new(tokio::sync::Notify::new()),
        asterisk_status: yggdrasil_asterisk_supervisor::status_channel().1,
        active_calls: tokio::sync::watch::channel(yggdrasil_ari::ActiveCalls::Unavailable).1,
        ari: None,
        hotdesk: Default::default(),
        services: Default::default(),
        security: Default::default(),
        backup: Default::default(),
        asterisk_config_dir: std::env::temp_dir(),
        asterisk_data_dir: std::env::temp_dir(),
        asterisk_control: yggdrasil_asterisk_supervisor::control_channel().0,
        sip_tls: Default::default(),
        provisioning: Default::default(),
        tftp: Default::default(),
    };
    let request = axum::http::Request::builder()
        .method("POST")
        .uri("/api/fittizia_non_dichiarata")
        .header("content-type", "application/x-www-form-urlencoded")
        .body(axum::body::Body::empty())
        .unwrap();

    let response = yggdrasil_server::ui::router(state)
        .oneshot(request)
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    let body = axum::body::to_bytes(response.into_body(), 1024 * 1024)
        .await
        .unwrap();
    assert!(!String::from_utf8_lossy(&body).contains("dati"));
}
