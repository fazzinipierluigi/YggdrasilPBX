use crate::common;

use axum::Router;
use axum::http::StatusCode;
use axum::middleware;
use axum::response::IntoResponse;
use axum::routing::get;
use mongodb::bson::DateTime;
use tower::ServiceExt;
use yggdrasil_db::{TenantDocument, TenantStatus};
use yggdrasil_server::{AppState, TenantContext, mount_with_tenant_prefix, resolve_tenant};

async fn echo_tenant_slug(
    axum::extract::Extension(ctx): axum::extract::Extension<TenantContext>,
) -> impl IntoResponse {
    ctx.slug.as_str().to_string()
}

fn test_router(state: AppState) -> Router {
    Router::new()
        .route("/{tenant}/whoami", get(echo_tenant_slug))
        .route("/whoami", get(echo_tenant_slug))
        .layer(middleware::from_fn_with_state(
            state.clone(),
            resolve_tenant,
        ))
        .with_state(state)
}

async fn send(router: Router, uri: &str) -> axum::http::Response<axum::body::Body> {
    let request = axum::http::Request::builder()
        .uri(uri)
        .body(axum::body::Body::empty())
        .unwrap();
    router.oneshot(request).await.unwrap()
}

#[tokio::test]
async fn resolves_tenant_from_path_segment() {
    let mongo = common::start().await;
    let coll = mongo.ctx.control().collection::<TenantDocument>("tenants");
    coll.insert_one(TenantDocument {
        slug: "acme".to_string(),
        display_name: "Acme".to_string(),
        status: TenantStatus::Active,
        created_at: DateTime::now(),
    })
    .await
    .unwrap();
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

    let response = send(router, "/acme/whoami").await;

    assert_eq!(response.status(), StatusCode::OK);
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    assert_eq!(body, "acme".as_bytes());
}

#[tokio::test]
async fn resolves_default_tenant_when_path_segment_absent() {
    let mongo = common::start().await;
    let coll = mongo.ctx.control().collection::<TenantDocument>("tenants");
    coll.insert_one(TenantDocument {
        slug: "only-tenant".to_string(),
        display_name: "Only Tenant".to_string(),
        status: TenantStatus::Active,
        created_at: DateTime::now(),
    })
    .await
    .unwrap();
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

    let response = send(router, "/whoami").await;

    assert_eq!(response.status(), StatusCode::OK);
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    assert_eq!(body, "only-tenant".as_bytes());
}

#[tokio::test]
async fn unknown_tenant_slug_returns_404() {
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

    let response = send(router, "/nonexistent/whoami").await;

    assert_eq!(response.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn suspended_tenant_returns_403() {
    let mongo = common::start().await;
    let coll = mongo.ctx.control().collection::<TenantDocument>("tenants");
    coll.insert_one(TenantDocument {
        slug: "suspended".to_string(),
        display_name: "Suspended Co".to_string(),
        status: TenantStatus::Suspended,
        created_at: DateTime::now(),
    })
    .await
    .unwrap();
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

    let response = send(router, "/suspended/whoami").await;

    assert_eq!(response.status(), StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn provisioning_tenant_returns_403() {
    let mongo = common::start().await;
    let coll = mongo.ctx.control().collection::<TenantDocument>("tenants");
    coll.insert_one(TenantDocument {
        slug: "mid-setup".to_string(),
        display_name: "Mid Setup Co".to_string(),
        status: TenantStatus::Provisioning,
        created_at: DateTime::now(),
    })
    .await
    .unwrap();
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

    let response = send(router, "/mid-setup/whoami").await;

    assert_eq!(response.status(), StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn no_active_tenants_at_all_returns_503_on_root_request() {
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

    let response = send(router, "/whoami").await;

    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
}

#[tokio::test]
async fn same_routes_respond_both_prefixed_and_at_root() {
    let mongo = common::start().await;
    let coll = mongo.ctx.control().collection::<TenantDocument>("tenants");
    coll.insert_one(TenantDocument {
        slug: "acme".to_string(),
        display_name: "Acme".to_string(),
        status: TenantStatus::Active,
        created_at: DateTime::now(),
    })
    .await
    .unwrap();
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
    let routes = Router::new().route("/whoami", get(echo_tenant_slug));
    let router = mount_with_tenant_prefix(routes)
        .layer(middleware::from_fn_with_state(
            state.clone(),
            resolve_tenant,
        ))
        .with_state(state);

    let prefixed = send(router.clone(), "/acme/whoami").await;
    assert_eq!(prefixed.status(), StatusCode::OK);
    let prefixed_body = axum::body::to_bytes(prefixed.into_body(), usize::MAX)
        .await
        .unwrap();
    assert_eq!(prefixed_body, "acme".as_bytes());

    let root = send(router, "/whoami").await;
    assert_eq!(root.status(), StatusCode::OK);
    let root_body = axum::body::to_bytes(root.into_body(), usize::MAX)
        .await
        .unwrap();
    assert_eq!(root_body, "acme".as_bytes());
}
