mod common;

use axum::Router;
use axum::http::StatusCode;
use tower::ServiceExt;
use yggdrasil_acl::{GrantEntry, Level, Module, Role, assign_roles};
use yggdrasil_db::{TenantDocument, TenantSlug, TenantStatus};
use yggdrasil_server::AppState;
use yggdrasil_server::trunks::router;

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
            session.token,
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
    router(state)
}

#[tokio::test]
async fn list_with_elenco_permission_returns_200() {
    let mongo = common::start().await;
    let state = AppState {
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
    };
    setup_tenant_with_user_role(&state, "acme", "user-1", Module::Trunks, Level::Elenco).await;
    let cookie = login_session_cookie(&state, "acme", "user-1").await;
    let router = test_router(state);

    let request = axum::http::Request::builder()
        .uri("/acme/trunks")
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
    };
    setup_tenant_with_user_role(&state, "acme", "user-1", Module::Trunks, Level::Nessuno).await;
    let cookie = login_session_cookie(&state, "acme", "user-1").await;
    let router = test_router(state);

    let request = axum::http::Request::builder()
        .uri("/acme/trunks")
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
    };
    setup_tenant_with_user_role(&state, "acme", "user-1", Module::Trunks, Level::Scrittura).await;
    let cookie = login_session_cookie(&state, "acme", "user-1").await;
    let router = test_router(state);

    let request = axum::http::Request::builder()
        .method("POST")
        .uri("/acme/trunks")
        .header(axum::http::header::COOKIE, cookie)
        .header(
            axum::http::header::CONTENT_TYPE,
            "application/x-www-form-urlencoded",
        )
        .body(axum::body::Body::from(
            "name=provider1&display_name=Provider&host=sip.provider.test&port=5060&username=user1&password=secret1",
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
    };
    setup_tenant_with_user_role(&state, "acme", "user-1", Module::Trunks, Level::Scrittura).await;
    let cookie = login_session_cookie(&state, "acme", "user-1").await;
    let router = test_router(state);

    let body = "name=provider1&display_name=Provider&host=sip.provider.test&port=5060&username=user1&password=secret1";
    let first = axum::http::Request::builder()
        .method("POST")
        .uri("/acme/trunks")
        .header(axum::http::header::COOKIE, cookie.clone())
        .header(
            axum::http::header::CONTENT_TYPE,
            "application/x-www-form-urlencoded",
        )
        .body(axum::body::Body::from(body))
        .unwrap();
    assert_eq!(
        router.clone().oneshot(first).await.unwrap().status(),
        StatusCode::CREATED
    );

    let second = axum::http::Request::builder()
        .method("POST")
        .uri("/acme/trunks")
        .header(axum::http::header::COOKIE, cookie)
        .header(
            axum::http::header::CONTENT_TYPE,
            "application/x-www-form-urlencoded",
        )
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
    };
    setup_tenant_with_user_role(&state, "acme", "user-1", Module::Trunks, Level::Lettura).await;
    let cookie = login_session_cookie(&state, "acme", "user-1").await;
    let router = test_router(state);

    let request = axum::http::Request::builder()
        .uri("/acme/trunks/unknown")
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
    };
    setup_tenant_with_user_role(&state, "acme", "user-1", Module::Trunks, Level::Scrittura).await;
    let cookie = login_session_cookie(&state, "acme", "user-1").await;
    let router = test_router(state);

    let create = axum::http::Request::builder()
        .method("POST")
        .uri("/acme/trunks")
        .header(axum::http::header::COOKIE, cookie.clone())
        .header(
            axum::http::header::CONTENT_TYPE,
            "application/x-www-form-urlencoded",
        )
        .body(axum::body::Body::from(
            "name=provider1&display_name=Provider&host=sip.provider.test&port=5060&username=user1&password=secret1",
        ))
        .unwrap();
    router.clone().oneshot(create).await.unwrap();

    let delete = axum::http::Request::builder()
        .method("DELETE")
        .uri("/acme/trunks/provider1")
        .header(axum::http::header::COOKIE, cookie)
        .body(axum::body::Body::empty())
        .unwrap();
    let response = router.oneshot(delete).await.unwrap();

    assert_eq!(response.status(), StatusCode::OK);
}

#[tokio::test]
async fn put_valid_trunk_updates_and_regenerates_config() {
    let mongo = common::start().await;
    let tmp = tempfile::tempdir().unwrap();
    let state = AppState {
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
    };
    setup_tenant_with_user_role(&state, "acme", "user-1", Module::Trunks, Level::Scrittura).await;
    let cookie = login_session_cookie(&state, "acme", "user-1").await;
    let router = test_router(state);

    let create = axum::http::Request::builder()
        .method("POST")
        .uri("/acme/trunks")
        .header(axum::http::header::COOKIE, cookie.clone())
        .header(
            axum::http::header::CONTENT_TYPE,
            "application/x-www-form-urlencoded",
        )
        .body(axum::body::Body::from(
            "name=provider1&display_name=Provider&host=sip.provider.test&port=5060&username=user1&password=secret1",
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
        .method("PUT")
        .uri("/acme/trunks/provider1")
        .header(axum::http::header::COOKIE, cookie.clone())
        .header(
            axum::http::header::CONTENT_TYPE,
            "application/x-www-form-urlencoded",
        )
        .body(axum::body::Body::from(
            "display_name=Provider+Bis&host=sip.nuovo.test&port=5061&username=user2&password=secret2",
        ))
        .unwrap();
    let response = router.clone().oneshot(update).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    let get = axum::http::Request::builder()
        .uri("/acme/trunks/provider1")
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
    };
    setup_tenant_with_user_role(&state, "acme", "user-1", Module::Trunks, Level::Scrittura).await;
    let cookie = login_session_cookie(&state, "acme", "user-1").await;
    let router = test_router(state);

    let create = axum::http::Request::builder()
        .method("POST")
        .uri("/acme/trunks")
        .header(axum::http::header::COOKIE, cookie.clone())
        .header(
            axum::http::header::CONTENT_TYPE,
            "application/x-www-form-urlencoded",
        )
        .body(axum::body::Body::from(
            "name=provider1&display_name=Provider&host=sip.provider.test&port=5060&username=user1&password=secret1",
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
        .method("PUT")
        .uri("/acme/trunks/fantasma")
        .header(axum::http::header::COOKIE, cookie)
        .header(
            axum::http::header::CONTENT_TYPE,
            "application/x-www-form-urlencoded",
        )
        .body(axum::body::Body::from(
            "display_name=Fantasma&host=sip.fantasma.test&port=5060&username=user9&password=secret9",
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
    };
    setup_tenant_with_user_role(&state, "acme", "user-1", Module::Trunks, Level::Scrittura).await;
    let cookie = login_session_cookie(&state, "acme", "user-1").await;
    let router = test_router(state);

    let create = axum::http::Request::builder()
        .method("POST")
        .uri("/acme/trunks")
        .header(axum::http::header::COOKIE, cookie.clone())
        .header(
            axum::http::header::CONTENT_TYPE,
            "application/x-www-form-urlencoded",
        )
        .body(axum::body::Body::from(
            "name=provider1&display_name=Provider&host=sip.provider.test&port=5060&username=user1&password=secret1",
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
        .uri("/acme/trunks/fantasma")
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
        .uri("/acme/trunks/prov")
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
