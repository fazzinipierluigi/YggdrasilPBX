mod common;

use axum::Router;
use axum::extract::Extension;
use axum::http::StatusCode;
use axum::middleware;
use axum::response::IntoResponse;
use axum::routing::{get, post};
use tower::ServiceExt;
use yggdrasil_auth::platform_admin::create_platform_admin;
use yggdrasil_server::AppState;
use yggdrasil_server::platform_auth::{
    PlatformAdminId, authenticate_platform_admin, platform_login, platform_logout,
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

#[tokio::test]
async fn login_then_authenticated_request_succeeds() {
    let mongo = common::start().await;
    let state = AppState {
        mongo: std::sync::Arc::new(mongo.ctx),
        key: common::test_cookie_key(),
        shutdown: tokio_util::sync::CancellationToken::new(),
        asterisk_reload: std::sync::Arc::new(tokio::sync::Notify::new()),
        asterisk_config_dir: std::env::temp_dir(),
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
        mongo: std::sync::Arc::new(mongo.ctx),
        key: common::test_cookie_key(),
        shutdown: tokio_util::sync::CancellationToken::new(),
        asterisk_reload: std::sync::Arc::new(tokio::sync::Notify::new()),
        asterisk_config_dir: std::env::temp_dir(),
    };
    let router = test_router(state);

    let request = axum::http::Request::builder()
        .uri("/platform/whoami")
        .body(axum::body::Body::empty())
        .unwrap();
    let response = router.oneshot(request).await.unwrap();

    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn login_with_wrong_password_returns_401() {
    let mongo = common::start().await;
    let state = AppState {
        mongo: std::sync::Arc::new(mongo.ctx),
        key: common::test_cookie_key(),
        shutdown: tokio_util::sync::CancellationToken::new(),
        asterisk_reload: std::sync::Arc::new(tokio::sync::Notify::new()),
        asterisk_config_dir: std::env::temp_dir(),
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
        mongo: std::sync::Arc::new(mongo.ctx),
        key: common::test_cookie_key(),
        shutdown: tokio_util::sync::CancellationToken::new(),
        asterisk_reload: std::sync::Arc::new(tokio::sync::Notify::new()),
        asterisk_config_dir: std::env::temp_dir(),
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
