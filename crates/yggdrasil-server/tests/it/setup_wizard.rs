use crate::common;

use axum::Router;
use axum::http::StatusCode;
use tower::ServiceExt;
use yggdrasil_auth::platform_admin::find_platform_admin_by_username;
use yggdrasil_db::{TenantDocument, TenantSlug, TenantStatus};
use yggdrasil_server::setup::{wizard_router, wizard_router_with_release};
use yggdrasil_server::{AppState, AsteriskRelease};

fn test_router(state: AppState) -> Router {
    wizard_router(state)
}

fn form_request(uri: &str, body: &'static str) -> axum::http::Request<axum::body::Body> {
    axum::http::Request::builder()
        .method("POST")
        .uri(uri)
        .header(
            axum::http::header::CONTENT_TYPE,
            "application/x-www-form-urlencoded",
        )
        .body(axum::body::Body::from(body))
        .unwrap()
}

async fn body_text(response: axum::http::Response<axum::body::Body>) -> String {
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    String::from_utf8(body.to_vec()).unwrap()
}

#[tokio::test]
async fn step1_creates_platform_admin() {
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
    let router = test_router(state.clone());

    let request = form_request(
        "/setup/platform-admin",
        "display_name=Ops+Root&username=root&password=password123",
    );
    let response = router.oneshot(request).await.unwrap();

    assert_eq!(response.status(), StatusCode::OK);
    let admin = find_platform_admin_by_username(&state.mongo.control(), "root")
        .await
        .unwrap();
    assert!(admin.is_some());
}

#[tokio::test]
async fn step1_twice_with_same_username_is_rejected_by_step_guard() {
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
    let router = test_router(state.clone());

    let body = "display_name=Ops+Root&username=root&password=password123";
    let first_response = router
        .clone()
        .oneshot(form_request("/setup/platform-admin", body))
        .await
        .unwrap();
    assert_eq!(first_response.status(), StatusCode::OK);

    let second_response = router
        .oneshot(form_request("/setup/platform-admin", body))
        .await
        .unwrap();

    // La guardia di step (C2) scatta prima ancora del controllo username già
    // in uso: uno step già completato ritorna 409, non 400.
    assert_eq!(second_response.status(), StatusCode::CONFLICT);
    let count = state
        .mongo
        .control()
        .collection::<mongodb::bson::Document>("platform_admins")
        .count_documents(mongodb::bson::doc! {})
        .await
        .unwrap();
    assert_eq!(
        count, 1,
        "il secondo submit non deve creare un secondo platform admin"
    );
}

#[tokio::test]
async fn step1_twice_with_different_username_is_still_rejected() {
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
    let router = test_router(state.clone());

    let first_response = router
        .clone()
        .oneshot(form_request(
            "/setup/platform-admin",
            "display_name=Ops+Root&username=root&password=password123",
        ))
        .await
        .unwrap();
    assert_eq!(first_response.status(), StatusCode::OK);

    // Username DIVERSO dal primo: non deve bastare a bypassare la guardia di
    // step e riattivare la creazione di un secondo platform admin (privilege
    // escalation su piattaforma già bootstrapped, finding C2).
    let second_response = router
        .oneshot(form_request(
            "/setup/platform-admin",
            "display_name=Second+Admin&username=second&password=password123",
        ))
        .await
        .unwrap();

    assert!(
        second_response.status() == StatusCode::CONFLICT
            || second_response.status() == StatusCode::BAD_REQUEST,
        "atteso 409 o 400, ottenuto {}",
        second_response.status()
    );
    let count = state
        .mongo
        .control()
        .collection::<mongodb::bson::Document>("platform_admins")
        .count_documents(mongodb::bson::doc! {})
        .await
        .unwrap();
    assert_eq!(
        count, 1,
        "un username diverso non deve permettere la creazione di un secondo platform admin"
    );
}

#[tokio::test]
async fn step1_empty_email_field_is_stored_as_none() {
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
    let router = test_router(state.clone());

    let request = form_request(
        "/setup/platform-admin",
        "display_name=Ops+Root&username=root&email=&password=password123",
    );
    let response = router.oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    let admin = find_platform_admin_by_username(&state.mongo.control(), "root")
        .await
        .unwrap()
        .expect("l'admin deve esistere");
    assert_eq!(
        admin.email, None,
        "un campo email vuoto nel form non deve essere salvato come stringa vuota"
    );
}

async fn create_platform_admin_directly(state: &AppState) {
    yggdrasil_auth::platform_admin::create_platform_admin(
        &state.mongo.control(),
        "Ops Root",
        "root",
        None,
        "password123",
    )
    .await
    .unwrap();
}

#[tokio::test]
async fn step2_creates_tenant_admin_with_tenant_admin_role() {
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
    create_platform_admin_directly(&state).await;
    let router = test_router(state.clone());

    let request = form_request(
        "/setup/tenant",
        "tenant_slug=acme&tenant_name=Acme&display_name=Mario+Rossi&username=mrossi&password=password123",
    );
    let response = router.oneshot(request).await.unwrap();

    assert_eq!(response.status(), StatusCode::OK);
    let tenant_db = state.mongo.tenant(&TenantSlug::parse("acme").unwrap());
    let user = yggdrasil_auth::user::find_user_by_username(&tenant_db, "mrossi")
        .await
        .unwrap()
        .expect("l'utente admin del tenant deve esistere");
    let roles = yggdrasil_acl::resolve_effective_roles(
        &state.mongo,
        &TenantSlug::parse("acme").unwrap(),
        &user.user_id,
    )
    .await
    .unwrap();
    assert!(roles.iter().any(|role| role.slug == "tenant-admin"));
}

#[tokio::test]
async fn step2_twice_fails_the_second_time() {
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
    create_platform_admin_directly(&state).await;
    let router = test_router(state.clone());

    let body = "tenant_slug=acme&tenant_name=Acme&display_name=Mario+Rossi&username=mrossi&password=password123";
    let first_response = router
        .clone()
        .oneshot(form_request("/setup/tenant", body))
        .await
        .unwrap();
    assert_eq!(first_response.status(), StatusCode::OK);

    let second_response = router
        .oneshot(form_request("/setup/tenant", body))
        .await
        .unwrap();

    assert_eq!(second_response.status(), StatusCode::CONFLICT);
    let tenant_db = state.mongo.tenant(&TenantSlug::parse("acme").unwrap());
    let count = tenant_db
        .collection::<mongodb::bson::Document>("users")
        .count_documents(mongodb::bson::doc! {})
        .await
        .unwrap();
    assert_eq!(
        count, 1,
        "il secondo submit non deve creare un secondo utente admin del tenant"
    );
}

#[tokio::test]
async fn step2_rejects_slug_of_tenant_already_active_created_outside_the_wizard() {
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
    create_platform_admin_directly(&state).await;
    // Simula uno stato "quasi bootstrapped": un tenant Active esiste già in
    // Mongo (creato bypassando il wizard, es. da un import/migrazione manuale),
    // ma `platform_config` non esiste ancora. Il wizard non deve permettere
    // di ricreare un secondo utente admin per questo slug.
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
    let router = test_router(state.clone());

    let request = form_request(
        "/setup/tenant",
        "tenant_slug=acme&tenant_name=Acme&display_name=Mario+Rossi&username=mrossi&password=password123",
    );
    let response = router.oneshot(request).await.unwrap();

    assert!(
        response.status() == StatusCode::CONFLICT || response.status() == StatusCode::BAD_REQUEST,
        "atteso 409 o 400, ottenuto {}",
        response.status()
    );
    let tenant_db = state.mongo.tenant(&TenantSlug::parse("acme").unwrap());
    let count = tenant_db
        .collection::<mongodb::bson::Document>("users")
        .count_documents(mongodb::bson::doc! {})
        .await
        .unwrap();
    assert_eq!(
        count, 0,
        "non deve essere creato nessun utente admin per un tenant già esistente"
    );
}

#[tokio::test]
async fn step2_with_weak_password_returns_400_not_500() {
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
    create_platform_admin_directly(&state).await;
    let router = test_router(state.clone());

    let request = form_request(
        "/setup/tenant",
        "tenant_slug=acme&tenant_name=Acme&display_name=Mario+Rossi&username=mrossi&password=abc",
    );
    let response = router.oneshot(request).await.unwrap();

    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn step2_recovers_after_weak_password_on_same_slug() {
    // Regressione sulla rottura introdotta dal fix-wave precedente: un primo
    // POST /setup/tenant con una password debole (< 8 caratteri, controllati
    // con `.chars().count()`) deve fallire con 400 SENZA marcare il tenant
    // come `Active` — altrimenti la guardia di step (C2) risponderebbe 409 a
    // un ritentativo dello stesso slug, un vicolo cieco senza intervento
    // manuale su Mongo (`provision_tenant` deve restare l'ultima operazione
    // mutante prima di `create_user`, non la prima).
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
    create_platform_admin_directly(&state).await;
    let router = test_router(state.clone());

    let weak_request = form_request(
        "/setup/tenant",
        "tenant_slug=acme&tenant_name=Acme&display_name=Mario+Rossi&username=mrossi&password=abc",
    );
    let weak_response = router.clone().oneshot(weak_request).await.unwrap();
    assert_eq!(weak_response.status(), StatusCode::BAD_REQUEST);

    let retry_request = form_request(
        "/setup/tenant",
        "tenant_slug=acme&tenant_name=Acme&display_name=Mario+Rossi&username=mrossi&password=password123",
    );
    let retry_response = router.oneshot(retry_request).await.unwrap();
    assert_eq!(
        retry_response.status(),
        StatusCode::OK,
        "un ritentativo dello stesso slug tenant con una password valida deve riuscire, \
         non essere respinto con 409 da un tenant lasciato Active senza utenti"
    );

    let tenant_db = state.mongo.tenant(&TenantSlug::parse("acme").unwrap());
    let count = tenant_db
        .collection::<mongodb::bson::Document>("users")
        .count_documents(mongodb::bson::doc! {})
        .await
        .unwrap();
    assert_eq!(
        count, 1,
        "dopo il recupero deve esistere esattamente un utente admin del tenant"
    );
}

#[tokio::test]
async fn get_setup_resumes_at_step2_when_step1_already_done() {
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
    create_platform_admin_directly(&state).await;
    let router = test_router(state);

    let request = axum::http::Request::builder()
        .uri("/setup")
        .body(axum::body::Body::empty())
        .unwrap();
    let response = router.oneshot(request).await.unwrap();

    assert_eq!(response.status(), StatusCode::OK);
    let body_text = body_text(response).await;
    // `/setup` è ora la pagina di Leptos con il form del passo corrente
    // (server function `setup_create_tenant`), non più un collegamento a
    // `/setup/tenant`.
    assert!(
        body_text.contains("/setup/api/setup_create_tenant")
            && !body_text.contains("/setup/api/setup_create_platform_admin"),
        "con il platform admin già creato, il wizard deve mostrare lo step del tenant, non quello del platform admin"
    );
}

async fn complete_step1_and_step2(router: &Router) {
    let step1 = form_request(
        "/setup/platform-admin",
        "display_name=Ops+Root&username=root&password=password123",
    );
    assert_eq!(
        router.clone().oneshot(step1).await.unwrap().status(),
        StatusCode::OK
    );
    let step2 = form_request(
        "/setup/tenant",
        "tenant_slug=acme&tenant_name=Acme&display_name=Mario+Rossi&username=mrossi&password=password123",
    );
    assert_eq!(
        router.clone().oneshot(step2).await.unwrap().status(),
        StatusCode::OK
    );
}

#[tokio::test]
async fn step3_writes_placeholder_platform_config_and_cancels_shutdown_token() {
    let mongo = common::start().await;
    let shutdown = tokio_util::sync::CancellationToken::new();
    let state = AppState {
        contacts_lookup: Default::default(),
        mongo: std::sync::Arc::new(mongo.ctx),
        key: common::test_cookie_key(),
        shutdown: shutdown.clone(),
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
    let router = wizard_router(state.clone());
    complete_step1_and_step2(&router).await;

    let request = axum::http::Request::builder()
        .method("POST")
        .uri("/setup/config")
        .body(axum::body::Body::empty())
        .unwrap();
    let response = router.oneshot(request).await.unwrap();

    assert_eq!(response.status(), StatusCode::OK);
    let doc = state
        .mongo
        .control()
        .collection::<mongodb::bson::Document>("platform_config")
        .find_one(mongodb::bson::doc! { "_id": "asterisk" })
        .await
        .unwrap()
        .expect("il documento platform_config deve esistere dopo lo step 3");
    assert_eq!(doc.get_str("download_url").unwrap(), "");
    assert!(
        shutdown.is_cancelled(),
        "lo step 3 deve cancellare il token di shutdown condiviso"
    );
}

#[tokio::test]
async fn step3_with_release_writes_real_values_and_plain_restart_message() {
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
    let release = AsteriskRelease {
        download_url: "https://esempio/asterisk.tar.gz".to_string(),
        version: "22.11.0".to_string(),
        public_keys: vec!["AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=".to_string()],
    };
    let router = wizard_router_with_release(state.clone(), Some(release));
    complete_step1_and_step2(&router).await;

    let request = axum::http::Request::builder()
        .method("POST")
        .uri("/setup/config")
        .body(axum::body::Body::empty())
        .unwrap();
    let response = router.oneshot(request).await.unwrap();

    assert_eq!(response.status(), StatusCode::OK);
    let body = body_text(response).await;
    assert!(
        !body.contains("aggiorna manualmente"),
        "con la release configurata non va chiesta alcuna modifica manuale: {body}"
    );
    assert!(
        body.contains("Riavvia il servizio"),
        "il messaggio deve chiedere il riavvio: {body}"
    );
    let doc = state
        .mongo
        .control()
        .collection::<mongodb::bson::Document>("platform_config")
        .find_one(mongodb::bson::doc! { "_id": "asterisk" })
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        doc.get_str("download_url").unwrap(),
        "https://esempio/asterisk.tar.gz"
    );
    assert_eq!(doc.get_str("version").unwrap(), "22.11.0");
    let keys: Vec<&str> = doc
        .get_array("public_keys")
        .unwrap()
        .iter()
        .filter_map(|value| value.as_str())
        .collect();
    assert_eq!(keys, vec!["AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA="]);
}

#[tokio::test]
async fn step3_without_release_still_asks_for_the_manual_update() {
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
    let router = wizard_router_with_release(state, None);
    complete_step1_and_step2(&router).await;

    let request = axum::http::Request::builder()
        .method("POST")
        .uri("/setup/config")
        .body(axum::body::Body::empty())
        .unwrap();
    let response = router.oneshot(request).await.unwrap();

    assert_eq!(response.status(), StatusCode::OK);
    assert!(body_text(response).await.contains("aggiorna manualmente"));
}

#[tokio::test]
async fn step3_twice_is_idempotent_not_a_500() {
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
    let router = wizard_router(state.clone());
    complete_step1_and_step2(&router).await;

    let first = axum::http::Request::builder()
        .method("POST")
        .uri("/setup/config")
        .body(axum::body::Body::empty())
        .unwrap();
    assert_eq!(
        router.clone().oneshot(first).await.unwrap().status(),
        StatusCode::OK
    );

    let second = axum::http::Request::builder()
        .method("POST")
        .uri("/setup/config")
        .body(axum::body::Body::empty())
        .unwrap();
    let second_response = router.oneshot(second).await.unwrap();
    assert_eq!(
        second_response.status(),
        StatusCode::OK,
        "il secondo POST /setup/config deve ri-scrivere lo stesso documento (upsert), non fallire"
    );

    let count = state
        .mongo
        .control()
        .collection::<mongodb::bson::Document>("platform_config")
        .count_documents(mongodb::bson::doc! {})
        .await
        .unwrap();
    assert_eq!(
        count, 1,
        "non deve esserci più di un documento platform_config"
    );
}

/// Le pagine GET storiche dei passi (HTML scritto a mano) non esistono più:
/// il wizard è la pagina di Leptos `/setup`, che mostra il passo corrente.
/// Ogni GET storico, qualunque sia il passo corrente, rimanda lì con 303.
/// (Sostituisce i test che verificavano i campi dei form storici e la
/// pagina "step sbagliato" con il link al passo corrente.)
#[tokio::test]
async fn historic_step_pages_redirect_to_the_leptos_wizard() {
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
    let router = wizard_router(state.clone());
    for completed in 0..3 {
        for uri in ["/setup/platform-admin", "/setup/tenant", "/setup/config"] {
            let request = axum::http::Request::builder()
                .uri(uri)
                .body(axum::body::Body::empty())
                .unwrap();
            let response = router.clone().oneshot(request).await.unwrap();
            assert_eq!(
                response.status(),
                StatusCode::SEE_OTHER,
                "{uri} ({completed})"
            );
            assert_eq!(
                response
                    .headers()
                    .get(axum::http::header::LOCATION)
                    .unwrap(),
                "/setup",
                "{uri} ({completed})"
            );
            let body = body_text(response).await;
            assert!(!body.contains("<form"), "{uri}: {body}");
        }
        match completed {
            0 => create_platform_admin_directly(&state).await,
            1 => {
                let step2 = form_request(
                    "/setup/tenant",
                    "tenant_slug=acme&tenant_name=Acme&display_name=Mario+Rossi&username=mrossi&password=password123",
                );
                assert_eq!(
                    router.clone().oneshot(step2).await.unwrap().status(),
                    StatusCode::OK
                );
            }
            _ => {}
        }
    }
}

fn form_request_with(
    uri: &str,
    body: &'static str,
    headers: &[(&str, &str)],
) -> axum::http::Request<axum::body::Body> {
    let mut request = axum::http::Request::builder()
        .method("POST")
        .uri(uri)
        .header(
            axum::http::header::CONTENT_TYPE,
            "application/x-www-form-urlencoded",
        );
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    request.body(axum::body::Body::from(body)).unwrap()
}

const EVIL_ORIGIN: &[(&str, &str)] = &[("origin", "https://evil.example"), ("host", "localhost")];
const SAME_ORIGIN: &[(&str, &str)] = &[
    ("origin", "http://localhost"),
    ("host", "localhost"),
    ("sec-fetch-site", "same-origin"),
];

/// CSRF sugli handler POST del wizard: da un altro sito 403 e nessun effetto
/// (nessun amministratore, tenant o configurazione; il token di shutdown non
/// è cancellato); dalla stessa origine ogni passo riesce.
#[tokio::test]
async fn cross_site_wizard_posts_are_rejected() {
    let mongo = common::start().await;
    let shutdown = tokio_util::sync::CancellationToken::new();
    let state = AppState {
        contacts_lookup: Default::default(),
        mongo: std::sync::Arc::new(mongo.ctx),
        key: common::test_cookie_key(),
        shutdown: shutdown.clone(),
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
    let router = test_router(state.clone());
    let count = |collection: &'static str| {
        let state = state.clone();
        async move {
            state
                .mongo
                .control()
                .collection::<mongodb::bson::Document>(collection)
                .count_documents(mongodb::bson::doc! {})
                .await
                .unwrap()
        }
    };
    let steps = [
        (
            "/setup/platform-admin",
            "display_name=Ops+Root&username=root&password=password123",
            "platform_admins",
        ),
        (
            "/setup/tenant",
            "tenant_slug=acme&tenant_name=Acme&display_name=Mario+Rossi&username=mrossi&password=password123",
            "tenants",
        ),
        ("/setup/config", "", "platform_config"),
    ];
    for (uri, body, collection) in steps {
        let response = router
            .clone()
            .oneshot(form_request_with(uri, body, EVIL_ORIGIN))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::FORBIDDEN, "{uri}");
        assert!(!body_text(response).await.contains("creat"), "{uri}");
        assert_eq!(count(collection).await, 0, "{uri}");
        assert!(!shutdown.is_cancelled(), "{uri}");

        let response = router
            .clone()
            .oneshot(form_request_with(uri, body, SAME_ORIGIN))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK, "{uri}");
        assert_eq!(count(collection).await, 1, "{uri}");
    }
    assert!(shutdown.is_cancelled());
}

/// Il primo utente del tenant ha scelto lui la password: nasce attivo,
/// locale e senza obbligo di cambiarla (spec della Fase 4, pezzo 1, §16).
#[tokio::test]
async fn first_user_active_without_forced_change() {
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
    create_platform_admin_directly(&state).await;
    let router = test_router(state.clone());

    let request = form_request(
        "/setup/tenant",
        "tenant_slug=acme&tenant_name=Acme&display_name=Mario+Rossi&username=mrossi&password=password123",
    );
    let response = router.oneshot(request).await.unwrap();

    assert_eq!(response.status(), StatusCode::OK);
    let tenant_db = state.mongo.tenant(&TenantSlug::parse("acme").unwrap());
    let user = yggdrasil_auth::user::find_user_by_username(&tenant_db, "mrossi")
        .await
        .unwrap()
        .expect("l'utente admin del tenant deve esistere");
    assert!(user.active);
    assert!(!user.must_change_password);
    assert_eq!(user.auth_source, yggdrasil_auth::user::AuthSource::Local);
    assert_eq!(user.updated_at, Some(user.created_at));
    assert_eq!(user.last_login_at, None);
}
