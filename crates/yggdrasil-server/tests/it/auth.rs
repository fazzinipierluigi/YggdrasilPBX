use crate::common;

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
use yggdrasil_acl::{EffectiveRoles, Elevated};
use yggdrasil_auth::session::{TENANT_SESSIONS_COLLECTION, create_session};
use yggdrasil_db::{TenantDocument, TenantSlug, TenantStatus};
use yggdrasil_server::auth::{SESSION_COOKIE_NAME, authenticate_tenant_user};
use yggdrasil_server::{AppState, mount_with_tenant_prefix, resolve_tenant};

async fn echo_roles(
    Extension(EffectiveRoles(roles)): Extension<EffectiveRoles>,
) -> impl IntoResponse {
    roles.len().to_string()
}

async fn echo_elevated(Extension(Elevated(elevated)): Extension<Elevated>) -> impl IntoResponse {
    elevated.to_string()
}

fn test_router(state: AppState) -> Router {
    let routes = Router::new()
        .route("/whoami", get(echo_roles))
        .route("/elevated-status", get(echo_elevated));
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
    insert_active_tenant(&state, "acme").await;
    let router = test_router(state);

    let request = axum::http::Request::builder()
        .uri("/acme/whoami")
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
async fn request_with_valid_session_cookie_is_authorized() {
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
    let removal = removal_set_cookie(&response, SESSION_COOKIE_NAME)
        .expect("un cookie manomesso deve essere rimosso dalla risposta 401");
    assert!(removal.contains("Path=/"));
}

#[tokio::test]
async fn request_with_expired_session_is_rejected() {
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
    let removal = removal_set_cookie(&response, SESSION_COOKIE_NAME)
        .expect("il cookie di una sessione scaduta deve essere rimosso dalla risposta 401");
    assert!(removal.contains("Path=/"));
}

#[tokio::test]
async fn request_with_active_global_breakglass_grant_reports_elevated() {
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

    yggdrasil_acl::activate_breakglass(
        &state.mongo,
        yggdrasil_acl::BreakglassGrant {
            activated_by: "root-admin".to_string(),
            elevated_user: "user-1".to_string(),
            scope: yggdrasil_acl::BreakglassScope::Global,
            reason: "test".to_string(),
            expires_at: mongodb::bson::DateTime::from_system_time(
                std::time::SystemTime::now() + Duration::from_secs(1800),
            ),
        },
        true,
    )
    .await
    .unwrap();

    let cookie_header = signed_cookie_header(&state.key, SESSION_COOKIE_NAME, &session.token);
    let router = test_router(state);

    let request = axum::http::Request::builder()
        .uri("/acme/elevated-status")
        .header(axum::http::header::COOKIE, cookie_header)
        .body(axum::body::Body::empty())
        .unwrap();
    let response = router.oneshot(request).await.unwrap();

    assert_eq!(response.status(), StatusCode::OK);
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    assert_eq!(body, "true".as_bytes());
}

#[tokio::test]
async fn request_without_any_breakglass_grant_reports_not_elevated() {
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
        .uri("/acme/elevated-status")
        .header(axum::http::header::COOKIE, cookie_header)
        .body(axum::body::Body::empty())
        .unwrap();
    let response = router.oneshot(request).await.unwrap();

    assert_eq!(response.status(), StatusCode::OK);
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    assert_eq!(body, "false".as_bytes());
}

#[tokio::test]
async fn tenant_scoped_breakglass_grant_does_not_elevate_in_a_different_tenant() {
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
    insert_active_tenant(&state, "acme").await;
    insert_active_tenant(&state, "other").await;
    let other_db = state.mongo.tenant(&TenantSlug::parse("other").unwrap());
    let session = create_session(
        &other_db,
        TENANT_SESSIONS_COLLECTION,
        "user-1",
        Duration::from_secs(3600),
    )
    .await
    .unwrap();

    // Grant valido ma scoped solo su "acme" — la request arriva su "other".
    yggdrasil_acl::activate_breakglass(
        &state.mongo,
        yggdrasil_acl::BreakglassGrant {
            activated_by: "root-admin".to_string(),
            elevated_user: "user-1".to_string(),
            scope: yggdrasil_acl::BreakglassScope::Tenant(TenantSlug::parse("acme").unwrap()),
            reason: "test".to_string(),
            expires_at: mongodb::bson::DateTime::from_system_time(
                std::time::SystemTime::now() + Duration::from_secs(1800),
            ),
        },
        false,
    )
    .await
    .unwrap();

    let cookie_header = signed_cookie_header(&state.key, SESSION_COOKIE_NAME, &session.token);
    let router = test_router(state);

    let request = axum::http::Request::builder()
        .uri("/other/elevated-status")
        .header(axum::http::header::COOKIE, cookie_header)
        .body(axum::body::Body::empty())
        .unwrap();
    let response = router.oneshot(request).await.unwrap();

    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    assert_eq!(body, "false".as_bytes());
}

#[tokio::test]
async fn expired_breakglass_grant_does_not_elevate() {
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

    // `activate_breakglass` rifiuta expires_at nel passato (validate_expiry) —
    // per simulare un grant scaduto bisogna scrivere il documento grezzo
    // direttamente, bypassando la validazione applicativa.
    state
        .mongo
        .control()
        .collection::<mongodb::bson::Document>("breakglass_grants")
        .insert_one(mongodb::bson::doc! {
            "activated_by": "root-admin",
            "elevated_user": "user-1",
            "tenant_scope": mongodb::bson::Bson::Null,
            "reason": "test",
            "activated_at": mongodb::bson::DateTime::from_system_time(
                std::time::SystemTime::now() - Duration::from_secs(120),
            ),
            "expires_at": mongodb::bson::DateTime::from_system_time(
                std::time::SystemTime::now() - Duration::from_secs(60),
            ),
        })
        .await
        .unwrap();

    let cookie_header = signed_cookie_header(&state.key, SESSION_COOKIE_NAME, &session.token);
    let router = test_router(state);

    let request = axum::http::Request::builder()
        .uri("/acme/elevated-status")
        .header(axum::http::header::COOKIE, cookie_header)
        .body(axum::body::Body::empty())
        .unwrap();
    let response = router.oneshot(request).await.unwrap();

    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    assert_eq!(body, "false".as_bytes());
}
