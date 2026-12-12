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
    setup_tenant_with_user_role(&state, "acme", "user-1", Module::Trunks, Level::Elenco).await;
    let cookie = login_session_cookie(&state, "acme", "user-1").await;
    let router = test_router(state);

    let request = axum::http::Request::builder()
        .uri("/api/v1/trunks")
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
    setup_tenant_with_user_role(&state, "acme", "user-1", Module::Trunks, Level::Nessuno).await;
    let cookie = login_session_cookie(&state, "acme", "user-1").await;
    let router = test_router(state);

    let request = axum::http::Request::builder()
        .uri("/api/v1/trunks")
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
    setup_tenant_with_user_role(&state, "acme", "user-1", Module::Trunks, Level::Scrittura).await;
    let cookie = login_session_cookie(&state, "acme", "user-1").await;
    let router = test_router(state);

    let request = axum::http::Request::builder()
        .method("POST")
        .uri("/api/v1/trunks")
        .header(axum::http::header::COOKIE, cookie)
        .header(
            axum::http::header::CONTENT_TYPE,
            "application/json",
        )
        .body(axum::body::Body::from(
            r#"{"name":"provider1","display_name":"Provider","host":"sip.provider.test","port":5060,"username":"user1","password":"secret1"}"#,
        ))
        .unwrap();
    let response = router.oneshot(request).await.unwrap();

    assert_eq!(response.status(), StatusCode::CREATED);
    let pjsip = std::fs::read_to_string(tmp.path().join("pjsip.conf")).unwrap();
    assert!(pjsip.contains("[acme-provider1]"));
}

#[tokio::test]
async fn create_with_duplicate_name_returns_409() {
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
    setup_tenant_with_user_role(&state, "acme", "user-1", Module::Trunks, Level::Scrittura).await;
    let cookie = login_session_cookie(&state, "acme", "user-1").await;
    let router = test_router(state);

    let body = r#"{"name":"provider1","display_name":"Provider","host":"sip.provider.test","port":5060,"username":"user1","password":"secret1"}"#;
    let first = axum::http::Request::builder()
        .method("POST")
        .uri("/api/v1/trunks")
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
        .uri("/api/v1/trunks")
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
async fn get_unknown_name_returns_404() {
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
    setup_tenant_with_user_role(&state, "acme", "user-1", Module::Trunks, Level::Lettura).await;
    let cookie = login_session_cookie(&state, "acme", "user-1").await;
    let router = test_router(state);

    let request = axum::http::Request::builder()
        .uri("/api/v1/trunks/unknown")
        .header(axum::http::header::COOKIE, cookie)
        .body(axum::body::Body::empty())
        .unwrap();
    let response = router.oneshot(request).await.unwrap();

    assert_eq!(response.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn delete_with_scrittura_permission_removes_trunk() {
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
    setup_tenant_with_user_role(&state, "acme", "user-1", Module::Trunks, Level::Scrittura).await;
    let cookie = login_session_cookie(&state, "acme", "user-1").await;
    let router = test_router(state);

    let create = axum::http::Request::builder()
        .method("POST")
        .uri("/api/v1/trunks")
        .header(axum::http::header::COOKIE, cookie.clone())
        .header(
            axum::http::header::CONTENT_TYPE,
            "application/json",
        )
        .body(axum::body::Body::from(
            r#"{"name":"provider1","display_name":"Provider","host":"sip.provider.test","port":5060,"username":"user1","password":"secret1"}"#,
        ))
        .unwrap();
    router.clone().oneshot(create).await.unwrap();

    let delete = axum::http::Request::builder()
        .method("DELETE")
        .uri("/api/v1/trunks/provider1")
        .header(axum::http::header::COOKIE, cookie)
        .body(axum::body::Body::empty())
        .unwrap();
    let response = router.oneshot(delete).await.unwrap();

    assert_eq!(response.status(), StatusCode::NO_CONTENT);
}

#[tokio::test]
async fn put_valid_trunk_updates_and_regenerates_config() {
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
    setup_tenant_with_user_role(&state, "acme", "user-1", Module::Trunks, Level::Scrittura).await;
    let cookie = login_session_cookie(&state, "acme", "user-1").await;
    let router = test_router(state);

    let create = axum::http::Request::builder()
        .method("POST")
        .uri("/api/v1/trunks")
        .header(axum::http::header::COOKIE, cookie.clone())
        .header(
            axum::http::header::CONTENT_TYPE,
            "application/json",
        )
        .body(axum::body::Body::from(
            r#"{"name":"provider1","display_name":"Provider","host":"sip.provider.test","port":5060,"username":"user1","password":"secret1"}"#,
        ))
        .unwrap();
    assert_eq!(
        router.clone().oneshot(create).await.unwrap().status(),
        StatusCode::CREATED
    );

    // Sentinella: una rigenerazione si riconosce dalla sostituzione del contenuto.
    let sentinel = "; sentinella\n";
    std::fs::write(tmp.path().join("pjsip.conf"), sentinel).unwrap();

    let update = axum::http::Request::builder()
        .method("PATCH")
        .uri("/api/v1/trunks/provider1")
        .header(axum::http::header::COOKIE, cookie.clone())
        .header(
            axum::http::header::CONTENT_TYPE,
            "application/json",
        )
        .body(axum::body::Body::from(
            r#"{"display_name":"Provider Bis","host":"sip.nuovo.test","port":5061,"username":"user2","password":"secret2"}"#,
        ))
        .unwrap();
    let response = router.clone().oneshot(update).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    let get = axum::http::Request::builder()
        .uri("/api/v1/trunks/provider1")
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
        Some("Provider Bis")
    );

    let pjsip = std::fs::read_to_string(tmp.path().join("pjsip.conf")).unwrap();
    assert_ne!(pjsip, sentinel);
    assert!(pjsip.contains("server_uri = sip:sip.nuovo.test:5061"));
}

#[tokio::test]
async fn put_unknown_trunk_returns_404_and_does_not_regenerate_config() {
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
    setup_tenant_with_user_role(&state, "acme", "user-1", Module::Trunks, Level::Scrittura).await;
    let cookie = login_session_cookie(&state, "acme", "user-1").await;
    let router = test_router(state);

    let create = axum::http::Request::builder()
        .method("POST")
        .uri("/api/v1/trunks")
        .header(axum::http::header::COOKIE, cookie.clone())
        .header(
            axum::http::header::CONTENT_TYPE,
            "application/json",
        )
        .body(axum::body::Body::from(
            r#"{"name":"provider1","display_name":"Provider","host":"sip.provider.test","port":5060,"username":"user1","password":"secret1"}"#,
        ))
        .unwrap();
    assert_eq!(
        router.clone().oneshot(create).await.unwrap().status(),
        StatusCode::CREATED
    );

    // Sentinella: una rigenerazione indesiderata sostituirebbe questo contenuto.
    std::fs::write(tmp.path().join("pjsip.conf"), "; sentinella\n").unwrap();
    let before = std::fs::read_to_string(tmp.path().join("pjsip.conf")).unwrap();

    let update = axum::http::Request::builder()
        .method("PATCH")
        .uri("/api/v1/trunks/fantasma")
        .header(axum::http::header::COOKIE, cookie)
        .header(
            axum::http::header::CONTENT_TYPE,
            "application/json",
        )
        .body(axum::body::Body::from(
            r#"{"display_name":"Fantasma","host":"sip.fantasma.test","port":5060,"username":"user9","password":"secret9"}"#,
        ))
        .unwrap();
    let response = router.oneshot(update).await.unwrap();

    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    let after = std::fs::read_to_string(tmp.path().join("pjsip.conf")).unwrap();
    assert_eq!(before, after);
}

#[tokio::test]
async fn delete_unknown_trunk_returns_404_and_does_not_regenerate_config() {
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
    setup_tenant_with_user_role(&state, "acme", "user-1", Module::Trunks, Level::Scrittura).await;
    let cookie = login_session_cookie(&state, "acme", "user-1").await;
    let router = test_router(state);

    let create = axum::http::Request::builder()
        .method("POST")
        .uri("/api/v1/trunks")
        .header(axum::http::header::COOKIE, cookie.clone())
        .header(
            axum::http::header::CONTENT_TYPE,
            "application/json",
        )
        .body(axum::body::Body::from(
            r#"{"name":"provider1","display_name":"Provider","host":"sip.provider.test","port":5060,"username":"user1","password":"secret1"}"#,
        ))
        .unwrap();
    assert_eq!(
        router.clone().oneshot(create).await.unwrap().status(),
        StatusCode::CREATED
    );

    // Sentinella: una rigenerazione indesiderata sostituirebbe questo contenuto.
    std::fs::write(tmp.path().join("pjsip.conf"), "; sentinella\n").unwrap();
    let before = std::fs::read_to_string(tmp.path().join("pjsip.conf")).unwrap();

    let delete = axum::http::Request::builder()
        .method("DELETE")
        .uri("/api/v1/trunks/fantasma")
        .header(axum::http::header::COOKIE, cookie)
        .body(axum::body::Body::empty())
        .unwrap();
    let response = router.oneshot(delete).await.unwrap();

    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    let after = std::fs::read_to_string(tmp.path().join("pjsip.conf")).unwrap();
    assert_eq!(before, after);
}

#[tokio::test]
async fn delete_trunk_used_by_route_returns_409_and_keeps_it() {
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
    setup_tenant_with_user_role(&state, "acme", "user-1", Module::Trunks, Level::Scrittura).await;
    let cookie = login_session_cookie(&state, "acme", "user-1").await;
    let tenant_db = state.mongo.tenant(&TenantSlug::parse("acme").unwrap());
    yggdrasil_telephony::trunk::create_trunk(&tenant_db, "prov", "P", "sip.test", 5060, "u", "p")
        .await
        .unwrap();
    yggdrasil_telephony::route::create_outbound_route(
        &tenant_db,
        "uscita",
        10,
        "_0X.",
        1,
        "",
        &yggdrasil_telephony::route::TrunkGroup::single("prov"),
        None,
    )
    .await
    .unwrap();
    let router = test_router(state);

    let delete = axum::http::Request::builder()
        .method("DELETE")
        .uri("/api/v1/trunks/prov")
        .header(axum::http::header::COOKIE, cookie)
        .body(axum::body::Body::empty())
        .unwrap();
    let response = router.oneshot(delete).await.unwrap();

    assert_eq!(response.status(), StatusCode::CONFLICT);
    assert!(
        yggdrasil_telephony::trunk::find_trunk(&tenant_db, "prov")
            .await
            .unwrap()
            .is_some()
    );
    assert!(!tmp.path().join("pjsip.conf").exists());
}

// --- Trunk su TLS (Fase 3, pezzo 4, spec §7.4 e §12) ---

struct TlsFx {
    _mongo: common::TestMongo,
    _tmp: tempfile::TempDir,
    state: AppState,
    router: Router,
    cookie: String,
}

async fn tls_fixture() -> TlsFx {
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
    setup_tenant_with_user_role(&state, "acme", "user-1", Module::Trunks, Level::Scrittura).await;
    let cookie = login_session_cookie(&state, "acme", "user-1").await;
    let router = test_router(state.clone());
    TlsFx {
        _mongo: mongo,
        _tmp: tmp,
        state,
        router,
        cookie,
    }
}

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

async fn send(
    fx: &TlsFx,
    method: &str,
    uri: &str,
    body: Option<serde_json::Value>,
) -> (StatusCode, String) {
    let request = axum::http::Request::builder()
        .method(method)
        .uri(uri)
        .header(axum::http::header::COOKIE, fx.cookie.clone())
        .header(axum::http::header::CONTENT_TYPE, "application/json")
        .body(match body {
            Some(body) => axum::body::Body::from(body.to_string()),
            None => axum::body::Body::empty(),
        })
        .unwrap();
    let response = fx.router.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    (status, String::from_utf8_lossy(&bytes).into_owned())
}

async fn trunk_json(fx: &TlsFx, name: &str) -> serde_json::Value {
    let (status, body) = send(fx, "GET", &format!("/api/v1/trunks/{name}"), None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    serde_json::from_str(&body).unwrap()
}

/// Trunk `tls1` con registrazione, più i campi di `extra`.
fn registration(extra: serde_json::Value) -> serde_json::Value {
    let mut body = serde_json::json!({
        "name": "tls1",
        "display_name": "Provider",
        "host": "192.0.2.20",
        "username": "user1",
        "password": "secret1",
    });
    for (name, value) in extra.as_object().unwrap() {
        body[name] = value.clone();
    }
    body
}

#[tokio::test]
async fn tls_trunk_round_trip_and_rules() {
    let fx = tls_fixture().await;
    // TLS della piattaforma spento: `tls` è 422.
    let (status, body) = send(
        &fx,
        "POST",
        "/api/v1/trunks",
        Some(registration(
            serde_json::json!({"port": 5061, "transport": "tls"}),
        )),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert!(body.contains("Il SIP cifrato non è attivo"), "{body}");
    set_platform_tls(&fx.state, true).await;
    // Cifratura senza TLS: 422, il trunk non nasce.
    let (status, body) = send(
        &fx,
        "POST",
        "/api/v1/trunks",
        Some(registration(
            serde_json::json!({"port": 5060, "encryption": "preferita"}),
        )),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    let (status, _) = send(&fx, "GET", "/api/v1/trunks/tls1", None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let (status, body) = send(
        &fx,
        "POST",
        "/api/v1/trunks",
        Some(registration(
            serde_json::json!({"port": 5061, "transport": "tls", "encryption": "obbligatoria"}),
        )),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let created: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(created["transport"], "tls");
    assert_eq!(created["encryption"], "obbligatoria");
    let saved = trunk_json(&fx, "tls1").await;
    assert_eq!(saved["transport"], "tls");
    assert_eq!(saved["encryption"], "obbligatoria");
    assert_eq!(saved["port"], 5061);

    // Tornare a `udp` con la cifratura ancora `obbligatoria`: 422, invariato.
    let (status, body) = send(
        &fx,
        "PATCH",
        "/api/v1/trunks/tls1",
        Some(serde_json::json!({"display_name": "Provider", "host": "192.0.2.20", "port": 5060, "username": "user1", "password": "secret1", "transport": "udp"})),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    let saved = trunk_json(&fx, "tls1").await;
    assert_eq!(saved["transport"], "tls");
    assert_eq!(saved["port"], 5061);
    // Insieme a `nessuna` sì.
    let (status, body) = send(
        &fx,
        "PATCH",
        "/api/v1/trunks/tls1",
        Some(serde_json::json!({"display_name": "Provider", "host": "192.0.2.20", "port": 5060, "username": "user1", "password": "secret1", "transport": "udp", "encryption": "nessuna"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let saved = trunk_json(&fx, "tls1").await;
    assert_eq!(saved["transport"], "udp");
    assert_eq!(saved["encryption"], "nessuna");
}

/// Review Focus 5: un `PATCH` senza `transport` né `encryption` li tiene,
/// anche con il TLS spento nel frattempo.
#[tokio::test]
async fn put_without_transport_keeps_it() {
    let fx = tls_fixture().await;
    set_platform_tls(&fx.state, true).await;
    let (status, body) = send(
        &fx,
        "POST",
        "/api/v1/trunks",
        Some(registration(
            serde_json::json!({"port": 5061, "transport": "tls", "encryption": "preferita"}),
        )),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    set_platform_tls(&fx.state, false).await;
    let (status, body) = send(
        &fx,
        "PATCH",
        "/api/v1/trunks/tls1",
        Some(serde_json::json!({"display_name": "Nuovo", "host": "192.0.2.20", "port": 5061, "username": "user1", "password": "secret1"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let saved = trunk_json(&fx, "tls1").await;
    assert_eq!(saved["transport"], "tls");
    assert_eq!(saved["encryption"], "preferita");
    assert_eq!(saved["display_name"], "Nuovo");
}

/// Cambiare il trasporto di un trunk `ip` (stessi host e porta) non chiede
/// una nuova approvazione.
#[tokio::test]
async fn transport_change_keeps_approval() {
    let fx = tls_fixture().await;
    set_platform_tls(&fx.state, true).await;
    let (status, body) = send(
        &fx,
        "POST",
        "/api/v1/trunks",
        Some(serde_json::json!({"name": "ip1", "display_name": "Operatore", "host": "192.0.2.30", "port": 5061, "auth_mode": "ip"})),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let db = fx.state.mongo.tenant(&TenantSlug::parse("acme").unwrap());
    assert!(
        yggdrasil_telephony::trunk::approve_trunk(&db, "ip1", "192.0.2.30", 5061)
            .await
            .unwrap()
    );
    assert_eq!(trunk_json(&fx, "ip1").await["approval"], "approved");

    let (status, body) = send(
        &fx,
        "PATCH",
        "/api/v1/trunks/ip1",
        Some(serde_json::json!({"display_name": "Operatore", "host": "192.0.2.30", "port": 5061, "transport": "tls", "encryption": "obbligatoria"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let saved = trunk_json(&fx, "ip1").await;
    assert_eq!(saved["transport"], "tls");
    assert_eq!(saved["approval"], "approved");
}
