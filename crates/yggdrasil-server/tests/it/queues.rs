use crate::common;

use axum::Router;
use axum::http::StatusCode;
use tower::ServiceExt;
use yggdrasil_acl::{GrantEntry, Level, Module, Role, assign_roles};
use yggdrasil_db::{TenantDocument, TenantSlug, TenantStatus};
use yggdrasil_server::AppState;
use yggdrasil_server::api_v1::router;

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
    router(state)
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
    setup_tenant_with_user_role(&state, "acme", "user-1", Module::Queues, Level::Elenco).await;
    let cookie = login_session_cookie(&state, "acme", "user-1").await;
    let router = test_router(state);

    let request = axum::http::Request::builder()
        .uri("/api/v1/queues")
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
    setup_tenant_with_user_role(&state, "acme", "user-1", Module::Queues, Level::Nessuno).await;
    let cookie = login_session_cookie(&state, "acme", "user-1").await;
    let router = test_router(state);

    let request = axum::http::Request::builder()
        .uri("/api/v1/queues")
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
    setup_tenant_with_user_role(&state, "acme", "user-1", Module::Queues, Level::Scrittura).await;
    let cookie = login_session_cookie(&state, "acme", "user-1").await;
    // La generazione salta gli operatori che non sono interni del tenant.
    let tenant_db = state.mongo.tenant(&TenantSlug::parse("acme").unwrap());
    for number in ["100", "101"] {
        yggdrasil_telephony::extension::create_extension(&tenant_db, number, "Interno", "acme")
            .await
            .unwrap();
    }
    let router = test_router(state);

    let request = axum::http::Request::builder()
        .method("POST")
        .uri("/api/v1/queues")
        .header(axum::http::header::COOKIE, cookie)
        .header(
            axum::http::header::CONTENT_TYPE,
            "application/json",
        )
        .body(axum::body::Body::from(
            serde_json::json!({"number": "600", "display_name": "Supporto", "strategy": "ring_all", "members": ["100", "101"]}).to_string(),
        ))
        .unwrap();
    let response = router.oneshot(request).await.unwrap();

    assert_eq!(response.status(), StatusCode::CREATED);
    let queues_conf = std::fs::read_to_string(tmp.path().join("queues.conf")).unwrap();
    assert!(queues_conf.contains("[acme-600]"));
    assert!(queues_conf.contains(
        "member => Local/100@tenant-acme-sys_agent/n,0,100,hint:100@tenant-acme-sys_agent"
    ));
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
    setup_tenant_with_user_role(&state, "acme", "user-1", Module::Queues, Level::Scrittura).await;
    let cookie = login_session_cookie(&state, "acme", "user-1").await;
    let router = test_router(state);

    let body = serde_json::json!({"number": "600", "display_name": "Supporto", "strategy": "ring_all", "members": ["100", "101"]}).to_string();
    let first = axum::http::Request::builder()
        .method("POST")
        .uri("/api/v1/queues")
        .header(axum::http::header::COOKIE, cookie.clone())
        .header(axum::http::header::CONTENT_TYPE, "application/json")
        .body(axum::body::Body::from(body.clone()))
        .unwrap();
    assert_eq!(
        router.clone().oneshot(first).await.unwrap().status(),
        StatusCode::CREATED
    );

    let second = axum::http::Request::builder()
        .method("POST")
        .uri("/api/v1/queues")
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
    setup_tenant_with_user_role(&state, "acme", "user-1", Module::Queues, Level::Lettura).await;
    let cookie = login_session_cookie(&state, "acme", "user-1").await;
    let router = test_router(state);

    let request = axum::http::Request::builder()
        .uri("/api/v1/queues/unknown")
        .header(axum::http::header::COOKIE, cookie)
        .body(axum::body::Body::empty())
        .unwrap();
    let response = router.oneshot(request).await.unwrap();

    assert_eq!(response.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn update_with_scrittura_permission_replaces_members() {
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
    setup_tenant_with_user_role(&state, "acme", "user-1", Module::Queues, Level::Scrittura).await;
    let cookie = login_session_cookie(&state, "acme", "user-1").await;
    // La generazione salta gli operatori che non sono interni del tenant.
    let tenant_db = state.mongo.tenant(&TenantSlug::parse("acme").unwrap());
    for number in ["100", "101", "102"] {
        yggdrasil_telephony::extension::create_extension(&tenant_db, number, "Interno", "acme")
            .await
            .unwrap();
    }
    let router = test_router(state);

    let create = axum::http::Request::builder()
        .method("POST")
        .uri("/api/v1/queues")
        .header(axum::http::header::COOKIE, cookie.clone())
        .header(
            axum::http::header::CONTENT_TYPE,
            "application/json",
        )
        .body(axum::body::Body::from(
            serde_json::json!({"number": "600", "display_name": "Supporto", "strategy": "ring_all", "members": ["100", "101"]}).to_string(),
        ))
        .unwrap();
    router.clone().oneshot(create).await.unwrap();

    let update = axum::http::Request::builder()
        .method("PATCH")
        .uri("/api/v1/queues/600")
        .header(axum::http::header::COOKIE, cookie)
        .header(
            axum::http::header::CONTENT_TYPE,
            "application/json",
        )
        .body(axum::body::Body::from(
            serde_json::json!({"display_name": "Supporto Tecnico", "strategy": "least_recent", "members": ["102"]}).to_string(),
        ))
        .unwrap();
    let response = router.oneshot(update).await.unwrap();

    assert_eq!(response.status(), StatusCode::OK);
    let queues_conf = std::fs::read_to_string(tmp.path().join("queues.conf")).unwrap();
    assert!(queues_conf.contains(
        "member => Local/102@tenant-acme-sys_agent/n,0,102,hint:102@tenant-acme-sys_agent"
    ));
    assert!(!queues_conf.contains("member => Local/100@"));
}

#[tokio::test]
async fn delete_with_scrittura_permission_removes_queue() {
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
    setup_tenant_with_user_role(&state, "acme", "user-1", Module::Queues, Level::Scrittura).await;
    let cookie = login_session_cookie(&state, "acme", "user-1").await;
    let router = test_router(state);

    let create = axum::http::Request::builder()
        .method("POST")
        .uri("/api/v1/queues")
        .header(axum::http::header::COOKIE, cookie.clone())
        .header(
            axum::http::header::CONTENT_TYPE,
            "application/json",
        )
        .body(axum::body::Body::from(
            serde_json::json!({"number": "600", "display_name": "Supporto", "strategy": "ring_all", "members": ["100", "101"]}).to_string(),
        ))
        .unwrap();
    router.clone().oneshot(create).await.unwrap();

    let delete = axum::http::Request::builder()
        .method("DELETE")
        .uri("/api/v1/queues/600")
        .header(axum::http::header::COOKIE, cookie)
        .body(axum::body::Body::empty())
        .unwrap();
    let response = router.oneshot(delete).await.unwrap();

    assert_eq!(response.status(), StatusCode::NO_CONTENT);
}

#[tokio::test]
async fn create_with_number_of_existing_extension_returns_409_without_config_regen() {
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
    setup_tenant_with_user_role(&state, "acme", "user-1", Module::Queues, Level::Scrittura).await;
    let tenant_db = state.mongo.tenant(&TenantSlug::parse("acme").unwrap());
    yggdrasil_telephony::extension::create_extension(&tenant_db, "600", "Interno", "acme")
        .await
        .unwrap();
    let cookie = login_session_cookie(&state, "acme", "user-1").await;
    let router = test_router(state);

    let request = axum::http::Request::builder()
        .method("POST")
        .uri("/api/v1/queues")
        .header(axum::http::header::COOKIE, cookie)
        .header(
            axum::http::header::CONTENT_TYPE,
            "application/json",
        )
        .body(axum::body::Body::from(
            serde_json::json!({"number": "600", "display_name": "Supporto", "strategy": "ring_all", "members": ["100"]}).to_string(),
        ))
        .unwrap();
    let response = router.oneshot(request).await.unwrap();

    assert_eq!(response.status(), StatusCode::CONFLICT);
    assert!(
        !tmp.path().join("queues.conf").exists(),
        "un 409 non deve rigenerare la configurazione"
    );
}

/// `new` è riservato: `/{t}/admin/queues/new` è la pagina di creazione della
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
    setup_tenant_with_user_role(&state, "acme", "user-1", Module::Queues, Level::Scrittura).await;
    let cookie = login_session_cookie(&state, "acme", "user-1").await;
    let router = test_router(state);

    let request = axum::http::Request::builder()
        .method("POST")
        .uri("/api/v1/queues")
        .header(axum::http::header::COOKIE, cookie)
        .header(
            axum::http::header::CONTENT_TYPE,
            "application/json",
        )
        .body(axum::body::Body::from(
            serde_json::json!({"number": "new", "display_name": "Nuova", "strategy": "ring_all", "members": ["100"]}).to_string(),
        ))
        .unwrap();
    let response = router.oneshot(request).await.unwrap();

    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let bytes = axum::body::to_bytes(response.into_body(), 64 * 1024)
        .await
        .unwrap();
    let message = String::from_utf8(bytes.to_vec()).unwrap();
    assert!(message.contains("riservato"), "{message}");
    assert!(!tmp.path().join("queues.conf").exists());
}

/// La telefonia scrive le classi di musica d'attesa dei tenant nel file che
/// il `musiconhold.conf` del supervisore include: i due crate non dipendono
/// l'uno dall'altro, quindi il nome è controllato qui.
#[test]
fn tenant_moh_file_name_matches_the_supervisor_include() {
    assert_eq!(
        yggdrasil_telephony::config_gen::TENANT_MOH_CONF,
        yggdrasil_asterisk_supervisor::TENANT_MOH_CONF
    );
}

/// Il `voicemail.conf` minimo del supervisore e quello della telefonia sono
/// lo stesso file.
#[test]
fn voicemail_file_name_matches_the_supervisor() {
    assert_eq!(
        yggdrasil_telephony::config_gen::VOICEMAIL_CONF,
        yggdrasil_asterisk_supervisor::VOICEMAIL_CONF
    );
}

/// Il `features.conf` scritto dal supervisore è quello della telefonia: il
/// tasto `*1` delle registrazioni e la funzione d'errore delle regole.
#[test]
fn features_conf_matches_the_supervisor() {
    assert_eq!(
        yggdrasil_telephony::config_gen::FEATURES_CONF,
        yggdrasil_asterisk_supervisor::FEATURES_CONF
    );
    assert_eq!(
        yggdrasil_telephony::config_gen::render_features_conf(),
        yggdrasil_asterisk_supervisor::FEATURES_CONF_TEXT
    );
}
