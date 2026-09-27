mod common;

use axum::Router;
use axum::extract::Extension;
use axum::http::StatusCode;
use axum::middleware;
use axum::response::IntoResponse;
use axum::routing::get;
use axum_extra::extract::cookie::{Cookie, SignedCookieJar};
use mongodb::bson::DateTime;
use std::time::Duration;
use tower::ServiceExt;
use yggdrasil_acl::EffectiveRoles;
use yggdrasil_auth::session::{TENANT_SESSIONS_COLLECTION, create_session};
use yggdrasil_db::{TenantDocument, TenantSlug, TenantStatus};
use yggdrasil_server::auth::{SESSION_COOKIE_NAME, authenticate_tenant_user};
use yggdrasil_server::{AppState, mount_with_tenant_prefix, resolve_tenant};

async fn echo_roles(
    Extension(EffectiveRoles(roles)): Extension<EffectiveRoles>,
) -> impl IntoResponse {
    roles.len().to_string()
}

fn test_router(state: AppState) -> Router {
    let routes = Router::new().route("/whoami", get(echo_roles));
    mount_with_tenant_prefix(routes)
        .layer(middleware::from_fn_with_state(
            state.clone(),
            authenticate_tenant_user,
        ))
        .layer(middleware::from_fn_with_state(
            state.clone(),
            resolve_tenant,
        ))
        .with_state(state)
}

// `SignedCookieJar::get` restituisce il cookie in chiaro (verificato), non il
// valore firmato da mettere sul filo: per costruire un header `Cookie` valido
// come lo manderebbe un client vero, bisogna serializzare la jar in una
// risposta e leggere l'header `Set-Cookie` che ne risulta (contiene il valore
// firmato/percent-encoded). Deviazione dal codice del brief: lì
// `signed.get(...).unwrap().to_string()` restituisce il cookie in chiaro,
// che il middleware non riesce a verificare (401 invece di 200/expiry check).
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

async fn insert_active_tenant(state: &AppState, slug: &str) {
    state
        .mongo
        .control()
        .collection::<TenantDocument>("tenants")
        .insert_one(TenantDocument {
            slug: slug.to_string(),
            display_name: slug.to_string(),
            status: TenantStatus::Active,
            created_at: DateTime::now(),
        })
        .await
        .unwrap();
}

#[tokio::test]
async fn request_without_cookie_is_rejected() {
    let mongo = common::start().await;
    let state = AppState {
        mongo: std::sync::Arc::new(mongo.ctx),
        key: common::test_cookie_key(),
        shutdown: tokio_util::sync::CancellationToken::new(),
        asterisk_reload: std::sync::Arc::new(tokio::sync::Notify::new()),
        asterisk_config_dir: std::env::temp_dir(),
    };
    insert_active_tenant(&state, "acme").await;
    let router = test_router(state);

    let request = axum::http::Request::builder()
        .uri("/acme/whoami")
        .body(axum::body::Body::empty())
        .unwrap();
    let response = router.oneshot(request).await.unwrap();

    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn request_with_valid_session_cookie_is_authorized() {
    let mongo = common::start().await;
    let state = AppState {
        mongo: std::sync::Arc::new(mongo.ctx),
        key: common::test_cookie_key(),
        shutdown: tokio_util::sync::CancellationToken::new(),
        asterisk_reload: std::sync::Arc::new(tokio::sync::Notify::new()),
        asterisk_config_dir: std::env::temp_dir(),
    };
    insert_active_tenant(&state, "acme").await;
    let tenant_db = state.mongo.tenant(&TenantSlug::parse("acme").unwrap());
    let session = create_session(
        &tenant_db,
        TENANT_SESSIONS_COLLECTION,
        "user-1",
        Duration::from_secs(3600),
    )
    .await
    .unwrap();
    let cookie_header = signed_cookie_header(&state.key, SESSION_COOKIE_NAME, &session.token);
    let router = test_router(state);

    let request = axum::http::Request::builder()
        .uri("/acme/whoami")
        .header(axum::http::header::COOKIE, cookie_header)
        .body(axum::body::Body::empty())
        .unwrap();
    let response = router.oneshot(request).await.unwrap();

    assert_eq!(response.status(), StatusCode::OK);
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    // nessun ruolo assegnato in questo test: EffectiveRoles deve essere
    // popolata comunque, vuota (0 ruoli), non un errore.
    assert_eq!(body, "0".as_bytes());
}

#[tokio::test]
async fn request_with_tampered_cookie_is_rejected() {
    let mongo = common::start().await;
    let state = AppState {
        mongo: std::sync::Arc::new(mongo.ctx),
        key: common::test_cookie_key(),
        shutdown: tokio_util::sync::CancellationToken::new(),
        asterisk_reload: std::sync::Arc::new(tokio::sync::Notify::new()),
        asterisk_config_dir: std::env::temp_dir(),
    };
    insert_active_tenant(&state, "acme").await;
    let router = test_router(state);

    let request = axum::http::Request::builder()
        .uri("/acme/whoami")
        .header(
            axum::http::header::COOKIE,
            format!("{SESSION_COOKIE_NAME}=not-a-valid-signed-value"),
        )
        .body(axum::body::Body::empty())
        .unwrap();
    let response = router.oneshot(request).await.unwrap();

    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn request_with_expired_session_is_rejected() {
    let mongo = common::start().await;
    let state = AppState {
        mongo: std::sync::Arc::new(mongo.ctx),
        key: common::test_cookie_key(),
        shutdown: tokio_util::sync::CancellationToken::new(),
        asterisk_reload: std::sync::Arc::new(tokio::sync::Notify::new()),
        asterisk_config_dir: std::env::temp_dir(),
    };
    insert_active_tenant(&state, "acme").await;
    let tenant_db = state.mongo.tenant(&TenantSlug::parse("acme").unwrap());
    let session = create_session(
        &tenant_db,
        TENANT_SESSIONS_COLLECTION,
        "user-1",
        Duration::from_secs(0),
    )
    .await
    .unwrap();
    tokio::time::sleep(Duration::from_millis(50)).await;
    let cookie_header = signed_cookie_header(&state.key, SESSION_COOKIE_NAME, &session.token);
    let router = test_router(state);

    let request = axum::http::Request::builder()
        .uri("/acme/whoami")
        .header(axum::http::header::COOKIE, cookie_header)
        .body(axum::body::Body::empty())
        .unwrap();
    let response = router.oneshot(request).await.unwrap();

    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
}
