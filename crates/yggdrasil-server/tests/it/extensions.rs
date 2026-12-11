use crate::common;

use axum::Router;
use axum::http::StatusCode;
use tower::ServiceExt;
use yggdrasil_acl::{GrantEntry, Level, Module, Role, assign_roles};
use yggdrasil_db::{TenantDocument, TenantSlug, TenantStatus};
use yggdrasil_server::AppState;

async fn setup_tenant_with_user_role(
    state: &AppState,
    tenant_slug: &str,
    user_id: &str,
    module: Module,
    level: Level,
) {
    state
        .mongo
        .control()
        .collection::<TenantDocument>("tenants")
        .insert_one(TenantDocument {
            slug: tenant_slug.to_string(),
            display_name: tenant_slug.to_string(),
            status: TenantStatus::Active,
            created_at: mongodb::bson::DateTime::now(),
        })
        .await
        .unwrap();
    let slug = TenantSlug::parse(tenant_slug).unwrap();
    let tenant_db = state.mongo.tenant(&slug);
    tenant_db
        .collection::<Role>("roles")
        .insert_one(Role {
            slug: "test-role".to_string(),
            name: "Test Role".to_string(),
            description: None,
            priority: 10,
            is_system: false,
            grants: vec![GrantEntry { module, level }],
        })
        .await
        .unwrap();
    assign_roles(&state.mongo, &slug, user_id, vec!["test-role".to_string()])
        .await
        .unwrap();
}

async fn login_session_cookie(state: &AppState, tenant_slug: &str, user_id: &str) -> String {
    let slug = TenantSlug::parse(tenant_slug).unwrap();
    let tenant_db = state.mongo.tenant(&slug);
    common::ensure_user(&tenant_db, user_id).await;
    let session = yggdrasil_auth::session::create_session(
        &tenant_db,
        yggdrasil_auth::session::TENANT_SESSIONS_COLLECTION,
        user_id,
        std::time::Duration::from_secs(3600),
    )
    .await
    .unwrap();
    let jar = axum_extra::extract::cookie::SignedCookieJar::new(state.key.clone()).add(
        axum_extra::extract::cookie::Cookie::new(
            yggdrasil_server::auth::SESSION_COOKIE_NAME,
            yggdrasil_auth::session::session_cookie_value(&slug, &session.token),
        ),
    );
    use axum::response::IntoResponse;
    let response = jar.into_response();
    response
        .headers()
        .get(axum::http::header::SET_COOKIE)
        .unwrap()
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string()
}

fn test_router(state: AppState) -> Router {
    yggdrasil_server::api_v1::router(state)
}

#[tokio::test]
async fn list_with_elenco_permission_returns_200() {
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
    setup_tenant_with_user_role(&state, "acme", "user-1", Module::Extensions, Level::Elenco).await;
    let cookie = login_session_cookie(&state, "acme", "user-1").await;
    let router = test_router(state);

    let request = axum::http::Request::builder()
        .uri("/api/v1/extensions")
        .header(axum::http::header::COOKIE, cookie)
        .body(axum::body::Body::empty())
        .unwrap();
    let response = router.oneshot(request).await.unwrap();

    assert_eq!(response.status(), StatusCode::OK);
}

#[tokio::test]
async fn list_without_sufficient_permission_returns_403() {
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
    setup_tenant_with_user_role(&state, "acme", "user-1", Module::Extensions, Level::Nessuno).await;
    let cookie = login_session_cookie(&state, "acme", "user-1").await;
    let router = test_router(state);

    let request = axum::http::Request::builder()
        .uri("/api/v1/extensions")
        .header(axum::http::header::COOKIE, cookie)
        .body(axum::body::Body::empty())
        .unwrap();
    let response = router.oneshot(request).await.unwrap();

    assert_eq!(response.status(), StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn create_with_scrittura_permission_returns_201_and_triggers_config_regen() {
    let mongo = common::start().await;
    let tmp = tempfile::tempdir().unwrap();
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
        asterisk_config_dir: tmp.path().to_path_buf(),
        asterisk_data_dir: tmp.path().to_path_buf(),
        asterisk_control: yggdrasil_asterisk_supervisor::control_channel().0,
        sip_tls: Default::default(),
        provisioning: Default::default(),
        tftp: Default::default(),
    };
    setup_tenant_with_user_role(
        &state,
        "acme",
        "user-1",
        Module::Extensions,
        Level::Scrittura,
    )
    .await;
    let cookie = login_session_cookie(&state, "acme", "user-1").await;
    let router = test_router(state);

    let request = axum::http::Request::builder()
        .method("POST")
        .uri("/api/v1/extensions")
        .header(axum::http::header::COOKIE, cookie)
        .header(axum::http::header::CONTENT_TYPE, "application/json")
        .body(axum::body::Body::from(
            r#"{"number":"100","display_name":"Reception"}"#,
        ))
        .unwrap();
    let response = router.oneshot(request).await.unwrap();

    assert_eq!(response.status(), StatusCode::CREATED);
    let pjsip = std::fs::read_to_string(tmp.path().join("pjsip.conf")).unwrap();
    assert!(pjsip.contains("[acme-100]"));
}

#[tokio::test]
async fn create_with_duplicate_number_returns_409() {
    let mongo = common::start().await;
    let tmp = tempfile::tempdir().unwrap();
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
        asterisk_config_dir: tmp.path().to_path_buf(),
        asterisk_data_dir: tmp.path().to_path_buf(),
        asterisk_control: yggdrasil_asterisk_supervisor::control_channel().0,
        sip_tls: Default::default(),
        provisioning: Default::default(),
        tftp: Default::default(),
    };
    setup_tenant_with_user_role(
        &state,
        "acme",
        "user-1",
        Module::Extensions,
        Level::Scrittura,
    )
    .await;
    let cookie = login_session_cookie(&state, "acme", "user-1").await;
    let router = test_router(state);

    let body = r#"{"number":"100","display_name":"Reception"}"#;
    let first = axum::http::Request::builder()
        .method("POST")
        .uri("/api/v1/extensions")
        .header(axum::http::header::COOKIE, cookie.clone())
        .header(axum::http::header::CONTENT_TYPE, "application/json")
        .body(axum::body::Body::from(body))
        .unwrap();
    assert_eq!(
        router.clone().oneshot(first).await.unwrap().status(),
        StatusCode::CREATED
    );

    let second = axum::http::Request::builder()
        .method("POST")
        .uri("/api/v1/extensions")
        .header(axum::http::header::COOKIE, cookie)
        .header(axum::http::header::CONTENT_TYPE, "application/json")
        .body(axum::body::Body::from(body))
        .unwrap();
    assert_eq!(
        router.oneshot(second).await.unwrap().status(),
        StatusCode::CONFLICT
    );
}

#[tokio::test]
async fn get_unknown_number_returns_404() {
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
    setup_tenant_with_user_role(&state, "acme", "user-1", Module::Extensions, Level::Lettura).await;
    let cookie = login_session_cookie(&state, "acme", "user-1").await;
    let router = test_router(state);

    let request = axum::http::Request::builder()
        .uri("/api/v1/extensions/999")
        .header(axum::http::header::COOKIE, cookie)
        .body(axum::body::Body::empty())
        .unwrap();
    let response = router.oneshot(request).await.unwrap();

    assert_eq!(response.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn delete_with_scrittura_permission_removes_extension() {
    let mongo = common::start().await;
    let tmp = tempfile::tempdir().unwrap();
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
        asterisk_config_dir: tmp.path().to_path_buf(),
        asterisk_data_dir: tmp.path().to_path_buf(),
        asterisk_control: yggdrasil_asterisk_supervisor::control_channel().0,
        sip_tls: Default::default(),
        provisioning: Default::default(),
        tftp: Default::default(),
    };
    setup_tenant_with_user_role(
        &state,
        "acme",
        "user-1",
        Module::Extensions,
        Level::Scrittura,
    )
    .await;
    let cookie = login_session_cookie(&state, "acme", "user-1").await;
    let router = test_router(state);

    let create = axum::http::Request::builder()
        .method("POST")
        .uri("/api/v1/extensions")
        .header(axum::http::header::COOKIE, cookie.clone())
        .header(axum::http::header::CONTENT_TYPE, "application/json")
        .body(axum::body::Body::from(
            r#"{"number":"100","display_name":"Reception"}"#,
        ))
        .unwrap();
    router.clone().oneshot(create).await.unwrap();

    let delete = axum::http::Request::builder()
        .method("DELETE")
        .uri("/api/v1/extensions/100")
        .header(axum::http::header::COOKIE, cookie)
        .body(axum::body::Body::empty())
        .unwrap();
    let response = router.oneshot(delete).await.unwrap();

    assert_eq!(response.status(), StatusCode::NO_CONTENT);
}

#[tokio::test]
async fn create_with_invalid_number_returns_422_and_does_not_touch_config() {
    let mongo = common::start().await;
    let tmp = tempfile::tempdir().unwrap();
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
        asterisk_config_dir: tmp.path().to_path_buf(),
        asterisk_data_dir: tmp.path().to_path_buf(),
        asterisk_control: yggdrasil_asterisk_supervisor::control_channel().0,
        sip_tls: Default::default(),
        provisioning: Default::default(),
        tftp: Default::default(),
    };
    setup_tenant_with_user_role(
        &state,
        "acme",
        "user-1",
        Module::Extensions,
        Level::Scrittura,
    )
    .await;
    let cookie = login_session_cookie(&state, "acme", "user-1").await;
    let router = test_router(state);

    let before = std::fs::read_to_string(tmp.path().join("pjsip.conf")).unwrap_or_default();

    let request = axum::http::Request::builder()
        .method("POST")
        .uri("/api/v1/extensions")
        .header(axum::http::header::COOKIE, cookie)
        .header(axum::http::header::CONTENT_TYPE, "application/json")
        .body(axum::body::Body::from(
            r#"{"number":"100\n[iniettata]","display_name":"Reception"}"#,
        ))
        .unwrap();
    let response = router.oneshot(request).await.unwrap();

    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let after = std::fs::read_to_string(tmp.path().join("pjsip.conf")).unwrap_or_default();
    assert_eq!(before, after);
}

#[tokio::test]
async fn create_response_exposes_sip_password_but_get_does_not() {
    let mongo = common::start().await;
    let tmp = tempfile::tempdir().unwrap();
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
        asterisk_config_dir: tmp.path().to_path_buf(),
        asterisk_data_dir: tmp.path().to_path_buf(),
        asterisk_control: yggdrasil_asterisk_supervisor::control_channel().0,
        sip_tls: Default::default(),
        provisioning: Default::default(),
        tftp: Default::default(),
    };
    setup_tenant_with_user_role(
        &state,
        "acme",
        "user-1",
        Module::Extensions,
        Level::Scrittura,
    )
    .await;
    let cookie = login_session_cookie(&state, "acme", "user-1").await;
    let router = test_router(state);

    let create = axum::http::Request::builder()
        .method("POST")
        .uri("/api/v1/extensions")
        .header(axum::http::header::COOKIE, cookie.clone())
        .header(axum::http::header::CONTENT_TYPE, "application/json")
        .body(axum::body::Body::from(
            r#"{"number":"100","display_name":"Reception"}"#,
        ))
        .unwrap();
    let create_response = router.clone().oneshot(create).await.unwrap();
    assert_eq!(create_response.status(), StatusCode::CREATED);
    let create_body = axum::body::to_bytes(create_response.into_body(), usize::MAX)
        .await
        .unwrap();
    let create_json: serde_json::Value = serde_json::from_slice(&create_body).unwrap();
    let sip_password = create_json
        .get("sip_password")
        .and_then(|value| value.as_str())
        .expect("il body di creazione deve contenere sip_password");
    assert!(!sip_password.is_empty());

    let get = axum::http::Request::builder()
        .uri("/api/v1/extensions/100")
        .header(axum::http::header::COOKIE, cookie)
        .body(axum::body::Body::empty())
        .unwrap();
    let get_response = router.oneshot(get).await.unwrap();
    assert_eq!(get_response.status(), StatusCode::OK);
    let get_body = axum::body::to_bytes(get_response.into_body(), usize::MAX)
        .await
        .unwrap();
    let get_json: serde_json::Value = serde_json::from_slice(&get_body).unwrap();
    assert!(get_json.get("sip_password").is_none());
}

#[tokio::test]
async fn put_valid_extension_updates_and_regenerates_config() {
    let mongo = common::start().await;
    let tmp = tempfile::tempdir().unwrap();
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
        asterisk_config_dir: tmp.path().to_path_buf(),
        asterisk_data_dir: tmp.path().to_path_buf(),
        asterisk_control: yggdrasil_asterisk_supervisor::control_channel().0,
        sip_tls: Default::default(),
        provisioning: Default::default(),
        tftp: Default::default(),
    };
    setup_tenant_with_user_role(
        &state,
        "acme",
        "user-1",
        Module::Extensions,
        Level::Scrittura,
    )
    .await;
    let cookie = login_session_cookie(&state, "acme", "user-1").await;
    let router = test_router(state);

    let create = axum::http::Request::builder()
        .method("POST")
        .uri("/api/v1/extensions")
        .header(axum::http::header::COOKIE, cookie.clone())
        .header(axum::http::header::CONTENT_TYPE, "application/json")
        .body(axum::body::Body::from(
            r#"{"number":"100","display_name":"Reception"}"#,
        ))
        .unwrap();
    assert_eq!(
        router.clone().oneshot(create).await.unwrap().status(),
        StatusCode::CREATED
    );

    // Sentinella: `display_name` non entra in `extensions.conf`, quindi una
    // rigenerazione si riconosce solo dalla sostituzione del contenuto.
    let sentinel = "; sentinella\n";
    std::fs::write(tmp.path().join("extensions.conf"), sentinel).unwrap();

    let update = axum::http::Request::builder()
        .method("PATCH")
        .uri("/api/v1/extensions/100")
        .header(axum::http::header::COOKIE, cookie.clone())
        .header(axum::http::header::CONTENT_TYPE, "application/json")
        .body(axum::body::Body::from(
            r#"{"display_name":"Reception Bis"}"#,
        ))
        .unwrap();
    let response = router.clone().oneshot(update).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    let get = axum::http::Request::builder()
        .uri("/api/v1/extensions/100")
        .header(axum::http::header::COOKIE, cookie)
        .body(axum::body::Body::empty())
        .unwrap();
    let get_response = router.oneshot(get).await.unwrap();
    assert_eq!(get_response.status(), StatusCode::OK);
    let get_body = axum::body::to_bytes(get_response.into_body(), usize::MAX)
        .await
        .unwrap();
    let get_json: serde_json::Value = serde_json::from_slice(&get_body).unwrap();
    assert_eq!(
        get_json
            .get("display_name")
            .and_then(|value| value.as_str()),
        Some("Reception Bis")
    );

    let dialplan = std::fs::read_to_string(tmp.path().join("extensions.conf")).unwrap();
    assert_ne!(dialplan, sentinel);
    assert!(dialplan.contains(
        "exten => 100,1,GotoIf($[\"${DB(ygg/acme/dnd/100)}\"=\"1\"]?dnd)\nsame => n,Gosub(tenant-acme-sys_dial,s,1(PJSIP/acme-100,,,${CONTEXT},${EXTEN}))"
    ));
}

#[tokio::test]
async fn put_unknown_extension_returns_404_and_does_not_regenerate_config() {
    let mongo = common::start().await;
    let tmp = tempfile::tempdir().unwrap();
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
        asterisk_config_dir: tmp.path().to_path_buf(),
        asterisk_data_dir: tmp.path().to_path_buf(),
        asterisk_control: yggdrasil_asterisk_supervisor::control_channel().0,
        sip_tls: Default::default(),
        provisioning: Default::default(),
        tftp: Default::default(),
    };
    setup_tenant_with_user_role(
        &state,
        "acme",
        "user-1",
        Module::Extensions,
        Level::Scrittura,
    )
    .await;
    let cookie = login_session_cookie(&state, "acme", "user-1").await;
    let router = test_router(state);

    let create = axum::http::Request::builder()
        .method("POST")
        .uri("/api/v1/extensions")
        .header(axum::http::header::COOKIE, cookie.clone())
        .header(axum::http::header::CONTENT_TYPE, "application/json")
        .body(axum::body::Body::from(
            r#"{"number":"100","display_name":"Reception"}"#,
        ))
        .unwrap();
    assert_eq!(
        router.clone().oneshot(create).await.unwrap().status(),
        StatusCode::CREATED
    );

    // Sentinella: una rigenerazione indesiderata sostituirebbe questo contenuto.
    std::fs::write(tmp.path().join("extensions.conf"), "; sentinella\n").unwrap();
    let before = std::fs::read_to_string(tmp.path().join("extensions.conf")).unwrap();

    let update = axum::http::Request::builder()
        .method("PATCH")
        .uri("/api/v1/extensions/999")
        .header(axum::http::header::COOKIE, cookie)
        .header(axum::http::header::CONTENT_TYPE, "application/json")
        .body(axum::body::Body::from(r#"{"display_name":"Fantasma"}"#))
        .unwrap();
    let response = router.oneshot(update).await.unwrap();

    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    let after = std::fs::read_to_string(tmp.path().join("extensions.conf")).unwrap();
    assert_eq!(before, after);
}

#[tokio::test]
async fn delete_unknown_extension_returns_404_and_does_not_regenerate_config() {
    let mongo = common::start().await;
    let tmp = tempfile::tempdir().unwrap();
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
        asterisk_config_dir: tmp.path().to_path_buf(),
        asterisk_data_dir: tmp.path().to_path_buf(),
        asterisk_control: yggdrasil_asterisk_supervisor::control_channel().0,
        sip_tls: Default::default(),
        provisioning: Default::default(),
        tftp: Default::default(),
    };
    setup_tenant_with_user_role(
        &state,
        "acme",
        "user-1",
        Module::Extensions,
        Level::Scrittura,
    )
    .await;
    let cookie = login_session_cookie(&state, "acme", "user-1").await;
    let router = test_router(state);

    let create = axum::http::Request::builder()
        .method("POST")
        .uri("/api/v1/extensions")
        .header(axum::http::header::COOKIE, cookie.clone())
        .header(axum::http::header::CONTENT_TYPE, "application/json")
        .body(axum::body::Body::from(
            r#"{"number":"100","display_name":"Reception"}"#,
        ))
        .unwrap();
    assert_eq!(
        router.clone().oneshot(create).await.unwrap().status(),
        StatusCode::CREATED
    );

    // Sentinella: una rigenerazione indesiderata sostituirebbe questo contenuto.
    std::fs::write(tmp.path().join("extensions.conf"), "; sentinella\n").unwrap();
    let before = std::fs::read_to_string(tmp.path().join("extensions.conf")).unwrap();

    let delete = axum::http::Request::builder()
        .method("DELETE")
        .uri("/api/v1/extensions/999")
        .header(axum::http::header::COOKIE, cookie)
        .body(axum::body::Body::empty())
        .unwrap();
    let response = router.oneshot(delete).await.unwrap();

    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    let after = std::fs::read_to_string(tmp.path().join("extensions.conf")).unwrap();
    assert_eq!(before, after);
}

#[tokio::test]
async fn create_with_number_of_existing_queue_returns_409_without_config_regen() {
    let mongo = common::start().await;
    let tmp = tempfile::tempdir().unwrap();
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
        asterisk_config_dir: tmp.path().to_path_buf(),
        asterisk_data_dir: tmp.path().to_path_buf(),
        asterisk_control: yggdrasil_asterisk_supervisor::control_channel().0,
        sip_tls: Default::default(),
        provisioning: Default::default(),
        tftp: Default::default(),
    };
    setup_tenant_with_user_role(
        &state,
        "acme",
        "user-1",
        Module::Extensions,
        Level::Scrittura,
    )
    .await;
    let tenant_db = state.mongo.tenant(&TenantSlug::parse("acme").unwrap());
    yggdrasil_telephony::queue::create_queue(
        &tenant_db,
        "600",
        "Supporto",
        yggdrasil_telephony::queue::QueueStrategy::RingAll,
        vec![],
    )
    .await
    .unwrap();
    let cookie = login_session_cookie(&state, "acme", "user-1").await;
    let router = test_router(state);

    let request = axum::http::Request::builder()
        .method("POST")
        .uri("/api/v1/extensions")
        .header(axum::http::header::COOKIE, cookie)
        .header(axum::http::header::CONTENT_TYPE, "application/json")
        .body(axum::body::Body::from(
            r#"{"number":"600","display_name":"Reception"}"#,
        ))
        .unwrap();
    let response = router.oneshot(request).await.unwrap();

    assert_eq!(response.status(), StatusCode::CONFLICT);
    assert!(
        !tmp.path().join("pjsip.conf").exists(),
        "un 409 non deve rigenerare la configurazione"
    );
}

/// `new` è riservato: `/{t}/admin/extensions/new` è la pagina di creazione della
/// UI. Stesso codice di un numero non valido (422 nella v1), come il nome
/// `new` dei trunk.
#[tokio::test]
async fn create_with_reserved_number_new_returns_422_and_does_not_touch_config() {
    let mongo = common::start().await;
    let tmp = tempfile::tempdir().unwrap();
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
        asterisk_config_dir: tmp.path().to_path_buf(),
        asterisk_data_dir: tmp.path().to_path_buf(),
        asterisk_control: yggdrasil_asterisk_supervisor::control_channel().0,
        sip_tls: Default::default(),
        provisioning: Default::default(),
        tftp: Default::default(),
    };
    setup_tenant_with_user_role(
        &state,
        "acme",
        "user-1",
        Module::Extensions,
        Level::Scrittura,
    )
    .await;
    let cookie = login_session_cookie(&state, "acme", "user-1").await;
    let router = test_router(state);

    let request = axum::http::Request::builder()
        .method("POST")
        .uri("/api/v1/extensions")
        .header(axum::http::header::COOKIE, cookie)
        .header(axum::http::header::CONTENT_TYPE, "application/json")
        .body(axum::body::Body::from(
            r#"{"number":"new","display_name":"Nuovo"}"#,
        ))
        .unwrap();
    let response = router.oneshot(request).await.unwrap();

    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let bytes = axum::body::to_bytes(response.into_body(), 64 * 1024)
        .await
        .unwrap();
    let message = String::from_utf8(bytes.to_vec()).unwrap();
    assert!(message.contains("riservato"), "{message}");
    assert!(!tmp.path().join("pjsip.conf").exists());
}

/// Stato e router con un tenant `acme` e un utente con `Extensions:
/// Scrittura`; l'interno `100` esiste già. Restituisce anche la cartella
/// della configurazione generata.
async fn extension_fixture() -> (
    common::TestMongo,
    tempfile::TempDir,
    Router,
    String,
    AppState,
) {
    let mongo = common::start().await;
    let tmp = tempfile::tempdir().unwrap();
    let state = AppState {
        contacts_lookup: Default::default(),
        mongo: std::sync::Arc::new(
            yggdrasil_db::MongoContext::connect(&mongo.uri)
                .await
                .unwrap(),
        ),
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
        asterisk_config_dir: tmp.path().to_path_buf(),
        asterisk_data_dir: tmp.path().to_path_buf(),
        asterisk_control: yggdrasil_asterisk_supervisor::control_channel().0,
        sip_tls: Default::default(),
        provisioning: Default::default(),
        tftp: Default::default(),
    };
    setup_tenant_with_user_role(
        &state,
        "acme",
        "user-1",
        Module::Extensions,
        Level::Scrittura,
    )
    .await;
    let cookie = login_session_cookie(&state, "acme", "user-1").await;
    let router = test_router(state.clone());
    let create = axum::http::Request::builder()
        .method("POST")
        .uri("/api/v1/extensions")
        .header(axum::http::header::COOKIE, cookie.clone())
        .header(axum::http::header::CONTENT_TYPE, "application/json")
        .body(axum::body::Body::from(
            r#"{"number":"100","display_name":"Reception"}"#,
        ))
        .unwrap();
    assert_eq!(
        router.clone().oneshot(create).await.unwrap().status(),
        StatusCode::CREATED
    );
    (mongo, tmp, router, cookie, state)
}

/// Le opzioni dell'interno `100` con un `PATCH`: come il `PUT …/options` di
/// prima (spec §23.2), i quattro campi che il form azzerava se assenti sono
/// sempre presenti (`class_of_service` e `mobile_number` `null`,
/// `max_devices` 1, `hot_desk` falso), più quelli di `body`.
async fn put_options(router: &Router, cookie: &str, body: serde_json::Value) -> StatusCode {
    let mut body = body;
    let fields = body.as_object_mut().unwrap();
    for (name, default) in [
        ("class_of_service", serde_json::Value::Null),
        ("max_devices", serde_json::json!(1)),
        ("mobile_number", serde_json::Value::Null),
        ("hot_desk", serde_json::json!(false)),
    ] {
        fields.entry(name).or_insert(default);
    }
    let request = axum::http::Request::builder()
        .method("PATCH")
        .uri("/api/v1/extensions/100")
        .header(axum::http::header::COOKIE, cookie)
        .header(axum::http::header::CONTENT_TYPE, "application/json")
        .body(axum::body::Body::from(body.to_string()))
        .unwrap();
    router.clone().oneshot(request).await.unwrap().status()
}

async fn get_extension(router: &Router, cookie: &str) -> serde_json::Value {
    let request = axum::http::Request::builder()
        .uri("/api/v1/extensions/100")
        .header(axum::http::header::COOKIE, cookie)
        .body(axum::body::Body::empty())
        .unwrap();
    let response = router.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    serde_json::from_slice(&bytes).unwrap()
}

/// Le «Reti ammesse» si salvano normalizzate, si rileggono dalla REST, un
/// PATCH senza il campo le lascia com'erano, un elenco vuoto le toglie, e
/// valori non validi (CIDR sbagliato, più di 20 reti) sono 422.
#[tokio::test]
async fn extension_allowed_networks_round_trip_and_absent_keeps_value() {
    let (_mongo, _tmp, router, cookie, _state) = extension_fixture().await;
    assert_eq!(
        get_extension(&router, &cookie).await["allowed_networks"],
        serde_json::json!([])
    );

    let status = put_options(
        &router,
        &cookie,
        serde_json::json!({
            "max_devices": 1,
            "allowed_networks": ["192.168.77.5", "10.0.0.0/8", "192.168.77.5"],
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        get_extension(&router, &cookie).await["allowed_networks"],
        serde_json::json!(["192.168.77.5/32", "10.0.0.0/8"])
    );

    // Assente: resta com'è.
    assert_eq!(
        put_options(&router, &cookie, serde_json::json!({"max_devices": 2})).await,
        StatusCode::OK
    );
    let kept = get_extension(&router, &cookie).await;
    assert_eq!(kept["allowed_networks"].as_array().unwrap().len(), 2);
    assert_eq!(kept["max_devices"], 2);

    // Non valido: nulla cambia.
    assert_eq!(
        put_options(
            &router,
            &cookie,
            serde_json::json!({"allowed_networks": ["non-una-rete"]})
        )
        .await,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    let many = (1..=21)
        .map(|n| format!("10.0.{n}.0/24"))
        .collect::<Vec<_>>();
    assert_eq!(
        put_options(
            &router,
            &cookie,
            serde_json::json!({"allowed_networks": many})
        )
        .await,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    assert_eq!(
        get_extension(&router, &cookie).await["allowed_networks"]
            .as_array()
            .unwrap()
            .len(),
        2
    );

    // Vuoto: toglie le reti.
    assert_eq!(
        put_options(
            &router,
            &cookie,
            serde_json::json!({"allowed_networks": []})
        )
        .await,
        StatusCode::OK
    );
    assert_eq!(
        get_extension(&router, &cookie).await["allowed_networks"],
        serde_json::json!([])
    );
}

/// Le reti ammesse entrano nella sezione endpoint di `pjsip.conf` e la
/// generazione è fatta subito.
#[tokio::test]
async fn extension_allowed_networks_regenerates_pjsip() {
    let (_mongo, tmp, router, cookie, state) = extension_fixture().await;
    assert!(
        !std::fs::read_to_string(tmp.path().join("pjsip.conf"))
            .unwrap()
            .contains("permit = 192.168.77.0/24")
    );
    // Il reload è già stato notificato dalla creazione.
    let _ = tokio::time::timeout(
        std::time::Duration::from_millis(100),
        state.asterisk_reload.notified(),
    )
    .await;

    assert_eq!(
        put_options(
            &router,
            &cookie,
            serde_json::json!({"allowed_networks": ["192.168.77.0/24"]})
        )
        .await,
        StatusCode::OK
    );
    let pjsip = std::fs::read_to_string(tmp.path().join("pjsip.conf")).unwrap();
    assert!(pjsip.contains("deny = 0.0.0.0/0.0.0.0"), "{pjsip}");
    assert!(pjsip.contains("permit = 192.168.77.0/24"), "{pjsip}");
    assert!(
        tokio::time::timeout(
            std::time::Duration::from_millis(500),
            state.asterisk_reload.notified()
        )
        .await
        .is_ok(),
        "reload notificato"
    );
}

// --- Cifratura dell'interno (Fase 3, pezzo 4, spec §7.3 e §9.4) ---

/// Accende o spegne il SIP su TLS della piattaforma.
async fn set_platform_tls(state: &AppState, enabled: bool) {
    let control = state.mongo.control();
    let mut config = yggdrasil_telephony::sip_tls::load_sip_tls(&control)
        .await
        .unwrap();
    config.enabled = enabled;
    yggdrasil_telephony::sip_tls::save_sip_tls(&control, &config)
        .await
        .unwrap();
}

/// Richiesta JSON a una rotta v1 degli interni; stato e corpo.
async fn send_form(
    router: &Router,
    cookie: &str,
    method: &str,
    uri: &str,
    body: Option<serde_json::Value>,
) -> (StatusCode, String) {
    let request = axum::http::Request::builder()
        .method(method)
        .uri(uri)
        .header(axum::http::header::COOKIE, cookie)
        .header(axum::http::header::CONTENT_TYPE, "application/json")
        .body(match body {
            Some(body) => axum::body::Body::from(body.to_string()),
            None => axum::body::Body::empty(),
        })
        .unwrap();
    let response = router.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    (status, String::from_utf8_lossy(&bytes).into_owned())
}

#[tokio::test]
async fn encryption_round_trip_and_422_without_tls() {
    let (_mongo, tmp, router, cookie, state) = extension_fixture().await;
    assert_eq!(
        get_extension(&router, &cookie).await["encryption"],
        "nessuna"
    );

    // TLS spento: 422 col messaggio, nulla cambia, l'interno nuovo non nasce.
    let (status, body) = send_form(
        &router,
        &cookie,
        "PATCH",
        "/api/v1/extensions/100",
        Some(serde_json::json!({"display_name": "Cambiato", "encryption": "preferita"})),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert!(body.contains("Il SIP cifrato non è attivo"), "{body}");
    let saved = get_extension(&router, &cookie).await;
    assert_eq!(saved["encryption"], "nessuna");
    assert_eq!(saved["display_name"], "Reception");
    let (status, body) = send_form(
        &router,
        &cookie,
        "POST",
        "/api/v1/extensions",
        Some(serde_json::json!({"number": "101", "display_name": "Ufficio", "encryption": "obbligatoria"})),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    let (status, _) = send_form(&router, &cookie, "GET", "/api/v1/extensions/101", None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // TLS acceso: si salva, si rilegge e la configurazione è rigenerata.
    set_platform_tls(&state, true).await;
    let (status, body) = send_form(
        &router,
        &cookie,
        "PATCH",
        "/api/v1/extensions/100",
        Some(serde_json::json!({"display_name": "Reception", "encryption": "preferita"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        get_extension(&router, &cookie).await["encryption"],
        "preferita"
    );
    let (status, body) = send_form(
        &router,
        &cookie,
        "POST",
        "/api/v1/extensions",
        Some(serde_json::json!({"number": "101", "display_name": "Ufficio", "encryption": "obbligatoria"})),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    // La configurazione è rigenerata con la cifratura: senza certificato
    // installato l'interno «obbligatoria» è chiuso (endpoint senza `auth`),
    // mai in chiaro.
    let pjsip = std::fs::read_to_string(tmp.path().join("pjsip.conf")).unwrap();
    assert!(pjsip.contains("[acme-101]"), "pjsip senza l'interno 101");
    assert!(
        !pjsip.contains("username = acme-101"),
        "interno obbligatoria aperto in chiaro"
    );
    assert!(pjsip.contains("username = acme-100"), "interno 100 chiuso");
    let (status, body) = send_form(&router, &cookie, "GET", "/api/v1/extensions/101", None).await;
    assert_eq!(status, StatusCode::OK);
    let created: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(created["encryption"], "obbligatoria");

    // Valore sconosciuto: rifiutato, nulla cambia.
    let (status, _) = send_form(
        &router,
        &cookie,
        "PATCH",
        "/api/v1/extensions/100",
        Some(serde_json::json!({"display_name": "Reception", "encryption": "massima"})),
    )
    .await;
    assert!(status.is_client_error(), "{status}");
    assert_eq!(
        get_extension(&router, &cookie).await["encryption"],
        "preferita"
    );
}

/// Review Focus 5: un `PATCH` senza `encryption` tiene il valore salvato,
/// anche con il TLS della piattaforma spento nel frattempo.
#[tokio::test]
async fn put_without_encryption_keeps_it() {
    let (_mongo, _tmp, router, cookie, state) = extension_fixture().await;
    set_platform_tls(&state, true).await;
    let (status, body) = send_form(
        &router,
        &cookie,
        "PATCH",
        "/api/v1/extensions/100",
        Some(serde_json::json!({"display_name": "Reception", "encryption": "obbligatoria"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    set_platform_tls(&state, false).await;

    let (status, body) = send_form(
        &router,
        &cookie,
        "PATCH",
        "/api/v1/extensions/100",
        Some(serde_json::json!({"display_name": "Nuovo nome"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let saved = get_extension(&router, &cookie).await;
    assert_eq!(saved["encryption"], "obbligatoria");
    assert_eq!(saved["display_name"], "Nuovo nome");

    // Lo stesso valore di prima non è un cambio: passa anche a TLS spento.
    let (status, body) = send_form(
        &router,
        &cookie,
        "PATCH",
        "/api/v1/extensions/100",
        Some(serde_json::json!({"display_name": "Nuovo nome", "encryption": "obbligatoria"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    // Tornare a `nessuna` è sempre permesso.
    let (status, body) = send_form(
        &router,
        &cookie,
        "PATCH",
        "/api/v1/extensions/100",
        Some(serde_json::json!({"display_name": "Nuovo nome", "encryption": "nessuna"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        get_extension(&router, &cookie).await["encryption"],
        "nessuna"
    );
}

/// Un telefono dell'interno di un modello senza SIP cifrato blocca la
/// cifratura: 422 con il MAC del telefono.
#[tokio::test]
async fn encryption_refused_for_phone_without_secure_sip() {
    let (_mongo, _tmp, router, cookie, state) = extension_fixture().await;
    set_platform_tls(&state, true).await;
    // Un modello fuori catalogo non ha `secure_sip` (tutti i modelli del
    // catalogo ce l'hanno).
    state
        .mongo
        .tenant(&TenantSlug::parse("acme").unwrap())
        .collection::<mongodb::bson::Document>("phones")
        .insert_one(mongodb::bson::doc! {
            "_id": "805ec0aa1601",
            "vendor": "yealink",
            "model": "T00",
            "extension": "100",
            "transport": "udp",
            "label": null,
            "created_at": mongodb::bson::DateTime::now(),
        })
        .await
        .unwrap();
    let (status, body) = send_form(
        &router,
        &cookie,
        "PATCH",
        "/api/v1/extensions/100",
        Some(serde_json::json!({"display_name": "Reception", "encryption": "preferita"})),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert!(body.contains("80:5e:c0:aa:16:01"), "{body}");
    assert_eq!(
        get_extension(&router, &cookie).await["encryption"],
        "nessuna"
    );
}

/// Revisione del Task 7, I1: la cifratura si scrive solo dopo che tutto il
/// resto è valido; un CallerID non valido lascia la cifratura salvata
/// com'era (e nome e CallerID invariati).
#[tokio::test]
async fn invalid_caller_id_leaves_encryption_unchanged() {
    let (_mongo, _tmp, router, cookie, state) = extension_fixture().await;
    set_platform_tls(&state, true).await;
    let (status, body) = send_form(
        &router,
        &cookie,
        "PATCH",
        "/api/v1/extensions/100",
        Some(serde_json::json!({"display_name": "Cambiato", "outbound_caller_id": "abc", "encryption": "obbligatoria"})),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    let saved = get_extension(&router, &cookie).await;
    assert_eq!(saved["encryption"], "nessuna");
    assert_eq!(saved["display_name"], "Reception");
    assert_eq!(saved["outbound_caller_id"], serde_json::Value::Null);
}
