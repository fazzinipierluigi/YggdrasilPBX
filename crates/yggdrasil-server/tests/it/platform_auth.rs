use crate::common;

use axum::Router;
use axum::extract::Extension;
use axum::http::StatusCode;
use axum::middleware;
use axum::response::IntoResponse;
use axum::routing::{get, post};
use axum_extra::extract::cookie::{Cookie, SignedCookieJar};
use tower::ServiceExt;
use yggdrasil_auth::platform_admin::create_platform_admin;
use yggdrasil_auth::session::{PLATFORM_SESSIONS_COLLECTION, create_session};
use yggdrasil_server::AppState;
use yggdrasil_server::platform_auth::{
    PLATFORM_SESSION_COOKIE_NAME, PlatformAdminId, authenticate_platform_admin, platform_login,
    platform_logout,
};

async fn echo_admin_id(
    Extension(PlatformAdminId(id)): Extension<PlatformAdminId>,
) -> impl IntoResponse {
    id
}

fn test_router(state: AppState) -> Router {
    // Ordine intenzionale: `.layer()` avvolge SOLO le rotte già registrate
    // al momento della chiamata (documentato in axum: "routes added after
    // layer is called will not have the middleware added"). Per questo
    // /platform/whoami è protetta e /platform/login e /platform/logout,
    // aggiunte dopo, non lo sono — non riordinare queste chiamate.
    Router::new()
        .route("/platform/whoami", get(echo_admin_id))
        .layer(middleware::from_fn_with_state(
            state.clone(),
            authenticate_platform_admin,
        ))
        .route("/platform/login", post(platform_login))
        .route("/platform/logout", post(platform_logout))
        .with_state(state)
}

// Stesso motivo di `signed_cookie_header` in `tests/auth.rs`: il valore
// firmato da mettere sul filo si ottiene serializzando la jar in una risposta.
fn signed_cookie_header(key: &axum_extra::extract::cookie::Key, name: &str, value: &str) -> String {
    let jar =
        SignedCookieJar::new(key.clone()).add(Cookie::new(name.to_string(), value.to_string()));
    let response = jar.into_response();
    let set_cookie = response
        .headers()
        .get(axum::http::header::SET_COOKIE)
        .unwrap()
        .to_str()
        .unwrap();
    set_cookie.split(';').next().unwrap().to_string()
}

/// `Set-Cookie` che rimuove il cookie `name` dalla risposta, se presente.
fn removal_set_cookie(response: &axum::response::Response, name: &str) -> Option<String> {
    response
        .headers()
        .get_all(axum::http::header::SET_COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .find(|value| value.starts_with(&format!("{name}=;")) && value.contains("Max-Age=0"))
        .map(str::to_string)
}

#[tokio::test]
async fn login_then_authenticated_request_succeeds() {
    let mongo = common::start().await;
    let state = AppState {
        contacts_lookup: Default::default(),
        mongo: std::sync::Arc::new(mongo.ctx),
        key: common::test_cookie_key(),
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
    create_platform_admin(&state.mongo.control(), "Root", "root", None, "password123")
        .await
        .unwrap();
    let router = test_router(state);

    let login_request = axum::http::Request::builder()
        .method("POST")
        .uri("/platform/login")
        .header(
            axum::http::header::CONTENT_TYPE,
            "application/x-www-form-urlencoded",
        )
        .body(axum::body::Body::from("username=root&password=password123"))
        .unwrap();
    let login_response = router.clone().oneshot(login_request).await.unwrap();
    assert_eq!(login_response.status(), StatusCode::OK);
    let header_str = login_response
        .headers()
        .get(axum::http::header::SET_COOKIE)
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();
    assert!(header_str.contains("HttpOnly"));
    assert!(header_str.contains("Secure"));
    assert!(header_str.contains("SameSite=Strict"));
    assert!(header_str.contains("Path=/"));
    let cookie_header = header_str.split(';').next().unwrap().to_string();

    let whoami_request = axum::http::Request::builder()
        .uri("/platform/whoami")
        .header(axum::http::header::COOKIE, cookie_header)
        .body(axum::body::Body::empty())
        .unwrap();
    let whoami_response = router.oneshot(whoami_request).await.unwrap();

    assert_eq!(whoami_response.status(), StatusCode::OK);
}

#[tokio::test]
async fn request_without_platform_cookie_is_rejected() {
    let mongo = common::start().await;
    let state = AppState {
        contacts_lookup: Default::default(),
        mongo: std::sync::Arc::new(mongo.ctx),
        key: common::test_cookie_key(),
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
    let router = test_router(state);

    let request = axum::http::Request::builder()
        .uri("/platform/whoami")
        .body(axum::body::Body::empty())
        .unwrap();
    let response = router.oneshot(request).await.unwrap();

    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    assert!(
        response
            .headers()
            .get(axum::http::header::SET_COOKIE)
            .is_none(),
        "senza cookie nella richiesta la risposta non deve impostarne"
    );
}

#[tokio::test]
async fn login_with_wrong_password_returns_401() {
    let mongo = common::start().await;
    let state = AppState {
        contacts_lookup: Default::default(),
        mongo: std::sync::Arc::new(mongo.ctx),
        key: common::test_cookie_key(),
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
    create_platform_admin(&state.mongo.control(), "Root", "root", None, "password123")
        .await
        .unwrap();
    let router = test_router(state);

    let request = axum::http::Request::builder()
        .method("POST")
        .uri("/platform/login")
        .header(
            axum::http::header::CONTENT_TYPE,
            "application/x-www-form-urlencoded",
        )
        .body(axum::body::Body::from("username=root&password=wrong"))
        .unwrap();
    let response = router.oneshot(request).await.unwrap();

    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn platform_login_unknown_username_returns_same_401_as_wrong_password() {
    let mongo = common::start().await;
    let state = AppState {
        contacts_lookup: Default::default(),
        mongo: std::sync::Arc::new(mongo.ctx),
        key: common::test_cookie_key(),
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
    create_platform_admin(&state.mongo.control(), "Root", "root", None, "password123")
        .await
        .unwrap();
    let router = test_router(state);

    // Username sconosciuto: il login deve rispondere come una password sbagliata
    // su un utente esistente, senza rivelare quali username esistono.
    let unknown_request = axum::http::Request::builder()
        .method("POST")
        .uri("/platform/login")
        .header(
            axum::http::header::CONTENT_TYPE,
            "application/x-www-form-urlencoded",
        )
        .body(axum::body::Body::from(
            "username=ghost&password=password123",
        ))
        .unwrap();
    let unknown_response = router.clone().oneshot(unknown_request).await.unwrap();
    let unknown_status = unknown_response.status();
    let unknown_body = axum::body::to_bytes(unknown_response.into_body(), usize::MAX)
        .await
        .unwrap();

    let wrong_request = axum::http::Request::builder()
        .method("POST")
        .uri("/platform/login")
        .header(
            axum::http::header::CONTENT_TYPE,
            "application/x-www-form-urlencoded",
        )
        .body(axum::body::Body::from("username=root&password=wrong"))
        .unwrap();
    let wrong_response = router.oneshot(wrong_request).await.unwrap();
    let wrong_status = wrong_response.status();
    let wrong_body = axum::body::to_bytes(wrong_response.into_body(), usize::MAX)
        .await
        .unwrap();

    assert_eq!(unknown_status, StatusCode::UNAUTHORIZED);
    assert_eq!(unknown_status, wrong_status);
    assert_eq!(unknown_body, wrong_body);
}

#[tokio::test]
async fn expired_platform_session_is_rejected_and_cookie_removed() {
    let mongo = common::start().await;
    let state = AppState {
        contacts_lookup: Default::default(),
        mongo: std::sync::Arc::new(mongo.ctx),
        key: common::test_cookie_key(),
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
    let session = create_session(
        &state.mongo.control(),
        PLATFORM_SESSIONS_COLLECTION,
        "admin-1",
        std::time::Duration::from_secs(0),
    )
    .await
    .unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    let cookie_header =
        signed_cookie_header(&state.key, PLATFORM_SESSION_COOKIE_NAME, &session.token);
    let router = test_router(state);

    let request = axum::http::Request::builder()
        .uri("/platform/whoami")
        .header(axum::http::header::COOKIE, cookie_header)
        .body(axum::body::Body::empty())
        .unwrap();
    let response = router.oneshot(request).await.unwrap();

    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    let removal = removal_set_cookie(&response, PLATFORM_SESSION_COOKIE_NAME)
        .expect("il cookie di una sessione scaduta deve essere rimosso dalla risposta 401");
    assert!(removal.contains("Path=/"));
}

#[tokio::test]
async fn tampered_platform_cookie_is_rejected_and_removed() {
    let mongo = common::start().await;
    let state = AppState {
        contacts_lookup: Default::default(),
        mongo: std::sync::Arc::new(mongo.ctx),
        key: common::test_cookie_key(),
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
    let router = test_router(state);

    let request = axum::http::Request::builder()
        .uri("/platform/whoami")
        .header(
            axum::http::header::COOKIE,
            format!("{PLATFORM_SESSION_COOKIE_NAME}=not-a-valid-signed-value"),
        )
        .body(axum::body::Body::empty())
        .unwrap();
    let response = router.oneshot(request).await.unwrap();

    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    let removal = removal_set_cookie(&response, PLATFORM_SESSION_COOKIE_NAME)
        .expect("un cookie manomesso deve essere rimosso dalla risposta 401");
    assert!(removal.contains("Path=/"));
}

fn platform_login_request(headers: &[(&str, &str)]) -> axum::http::Request<axum::body::Body> {
    let mut request = axum::http::Request::builder()
        .method("POST")
        .uri("/platform/login")
        .header(
            axum::http::header::CONTENT_TYPE,
            "application/x-www-form-urlencoded",
        );
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    request
        .body(axum::body::Body::from("username=root&password=password123"))
        .unwrap()
}

/// Login CSRF sulla piattaforma: `Origin` di un altro sito → 403 senza
/// cookie né sessione; dalla stessa origine il login riesce.
#[tokio::test]
async fn cross_site_platform_login_post_is_rejected() {
    let mongo = common::start().await;
    let state = AppState {
        contacts_lookup: Default::default(),
        mongo: std::sync::Arc::new(mongo.ctx),
        key: common::test_cookie_key(),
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
    create_platform_admin(&state.mongo.control(), "Root", "root", None, "password123")
        .await
        .unwrap();
    let router = test_router(state.clone());

    let response = router
        .clone()
        .oneshot(platform_login_request(&[
            ("origin", "https://evil.example"),
            ("host", "localhost"),
        ]))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    assert!(
        response
            .headers()
            .get(axum::http::header::SET_COOKIE)
            .is_none()
    );
    let sessions = state
        .mongo
        .control()
        .collection::<mongodb::bson::Document>(PLATFORM_SESSIONS_COLLECTION)
        .count_documents(mongodb::bson::doc! {})
        .await
        .unwrap();
    assert_eq!(sessions, 0);

    let response = router
        .oneshot(platform_login_request(&[
            ("origin", "http://localhost"),
            ("host", "localhost"),
            ("sec-fetch-site", "same-origin"),
        ]))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert!(
        response
            .headers()
            .get(axum::http::header::SET_COOKIE)
            .is_some()
    );
}
