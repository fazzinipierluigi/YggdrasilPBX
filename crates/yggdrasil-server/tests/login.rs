mod common;

use axum::Router;
use axum::http::StatusCode;
use axum::middleware;
use axum::routing::post;
use tower::ServiceExt;
use yggdrasil_auth::user::create_user;
use yggdrasil_db::{TenantDocument, TenantSlug, TenantStatus};
use yggdrasil_server::login::{tenant_login, tenant_logout};
use yggdrasil_server::{AppState, mount_with_tenant_prefix, resolve_tenant};

fn test_router(state: AppState) -> Router {
    let routes = Router::new()
        .route("/login", post(tenant_login))
        .route("/logout", post(tenant_logout));
    mount_with_tenant_prefix(routes)
        .layer(middleware::from_fn_with_state(
            state.clone(),
            resolve_tenant,
        ))
        .with_state(state)
}

async fn setup_tenant_with_user(state: &AppState) {
    state
        .mongo
        .control()
        .collection::<TenantDocument>("tenants")
        .insert_one(TenantDocument {
            slug: "acme".to_string(),
            display_name: "Acme".to_string(),
            status: TenantStatus::Active,
            created_at: mongodb::bson::DateTime::now(),
        })
        .await
        .unwrap();
    let tenant_db = state.mongo.tenant(&TenantSlug::parse("acme").unwrap());
    create_user(&tenant_db, "Mario Rossi", "mrossi", None, "password123")
        .await
        .unwrap();
}

#[tokio::test]
async fn login_with_correct_credentials_sets_cookie() {
    let mongo = common::start().await;
    let state = AppState {
        mongo: std::sync::Arc::new(mongo.ctx),
        key: common::test_cookie_key(),
        shutdown: tokio_util::sync::CancellationToken::new(),
        asterisk_reload: std::sync::Arc::new(tokio::sync::Notify::new()),
        asterisk_status: yggdrasil_asterisk_supervisor::status_channel().1,
        asterisk_config_dir: std::env::temp_dir(),
    };
    setup_tenant_with_user(&state).await;
    let router = test_router(state);

    let request = axum::http::Request::builder()
        .method("POST")
        .uri("/acme/login")
        .header(
            axum::http::header::CONTENT_TYPE,
            "application/x-www-form-urlencoded",
        )
        .body(axum::body::Body::from(
            "username=mrossi&password=password123",
        ))
        .unwrap();
    let response = router.oneshot(request).await.unwrap();

    assert_eq!(response.status(), StatusCode::OK);
    let header_str = response
        .headers()
        .get(axum::http::header::SET_COOKIE)
        .expect("il login riuscito deve impostare il cookie di sessione")
        .to_str()
        .unwrap();
    assert!(header_str.contains("HttpOnly"));
    assert!(header_str.contains("Secure"));
    assert!(header_str.contains("SameSite=Strict"));
    assert!(header_str.contains("Path=/"));
}

#[tokio::test]
async fn login_with_wrong_password_returns_401() {
    let mongo = common::start().await;
    let state = AppState {
        mongo: std::sync::Arc::new(mongo.ctx),
        key: common::test_cookie_key(),
        shutdown: tokio_util::sync::CancellationToken::new(),
        asterisk_reload: std::sync::Arc::new(tokio::sync::Notify::new()),
        asterisk_status: yggdrasil_asterisk_supervisor::status_channel().1,
        asterisk_config_dir: std::env::temp_dir(),
    };
    setup_tenant_with_user(&state).await;
    let router = test_router(state);

    let request = axum::http::Request::builder()
        .method("POST")
        .uri("/acme/login")
        .header(
            axum::http::header::CONTENT_TYPE,
            "application/x-www-form-urlencoded",
        )
        .body(axum::body::Body::from("username=mrossi&password=wrong"))
        .unwrap();
    let response = router.oneshot(request).await.unwrap();

    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn login_with_unknown_username_returns_same_401_as_wrong_password() {
    let mongo = common::start().await;
    let state = AppState {
        mongo: std::sync::Arc::new(mongo.ctx),
        key: common::test_cookie_key(),
        shutdown: tokio_util::sync::CancellationToken::new(),
        asterisk_reload: std::sync::Arc::new(tokio::sync::Notify::new()),
        asterisk_status: yggdrasil_asterisk_supervisor::status_channel().1,
        asterisk_config_dir: std::env::temp_dir(),
    };
    setup_tenant_with_user(&state).await;
    let router = test_router(state);

    let request = axum::http::Request::builder()
        .method("POST")
        .uri("/acme/login")
        .header(
            axum::http::header::CONTENT_TYPE,
            "application/x-www-form-urlencoded",
        )
        .body(axum::body::Body::from(
            "username=nonexistent&password=whatever",
        ))
        .unwrap();
    let response = router.oneshot(request).await.unwrap();

    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
}
