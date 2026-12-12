//! API delle rotte in uscita e in entrata nella v1 e campi di Fase 1 di
//! trunk e interni esposti via HTTP. Stesso stile di
//! `tests/trunks.rs`: router reali con sessione e ruolo di prova.

use crate::common;

use axum::Router;
use axum::http::StatusCode;
use tower::ServiceExt;
use yggdrasil_acl::{GrantEntry, Level, Module, PermissionDeclaration, Role, assign_roles};
use yggdrasil_db::{TenantDocument, TenantSlug, TenantStatus};
use yggdrasil_server::AppState;

const JSON: &str = "application/json";

async fn state(mongo: &common::TestMongo, config_dir: &std::path::Path) -> AppState {
    AppState {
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
        asterisk_config_dir: config_dir.to_path_buf(),
        asterisk_data_dir: config_dir.to_path_buf(),
        asterisk_control: yggdrasil_asterisk_supervisor::control_channel().0,
        sip_tls: Default::default(),
        provisioning: Default::default(),
        tftp: Default::default(),
    }
}

/// Tenant attivo con le migrazioni di telefonia (indici unici delle rotte)
/// e un utente con le grant indicate.
async fn setup_tenant(state: &AppState, tenant: &str, user_id: &str, grants: Vec<GrantEntry>) {
    state
        .mongo
        .control()
        .collection::<TenantDocument>("tenants")
        .insert_one(TenantDocument {
            slug: tenant.to_string(),
            display_name: tenant.to_string(),
            status: TenantStatus::Active,
            created_at: mongodb::bson::DateTime::now(),
        })
        .await
        .unwrap();
    let slug = TenantSlug::parse(tenant).unwrap();
    let db = state.mongo.tenant(&slug);
    yggdrasil_db::apply_pending(&db, &yggdrasil_telephony::TELEPHONY_MIGRATIONS)
        .await
        .unwrap();
    db.collection::<Role>("roles")
        .insert_one(Role {
            slug: "test-role".to_string(),
            name: "Test Role".to_string(),
            description: None,
            priority: 10,
            is_system: false,
            grants,
        })
        .await
        .unwrap();
    assign_roles(&state.mongo, &slug, user_id, vec!["test-role".to_string()])
        .await
        .unwrap();
}

fn all_write() -> Vec<GrantEntry> {
    [
        Module::Routes,
        Module::Trunks,
        Module::Extensions,
        Module::Queues,
    ]
    .into_iter()
    .map(|module| GrantEntry {
        module,
        level: Level::Scrittura,
    })
    .collect()
}

async fn login_session_cookie(state: &AppState, tenant: &str, user_id: &str) -> String {
    let slug = TenantSlug::parse(tenant).unwrap();
    common::ensure_user(&state.mongo.tenant(&slug), user_id).await;
    let session = yggdrasil_auth::session::create_session(
        &state.mongo.tenant(&slug),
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
    jar.into_response()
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

fn app(state: AppState) -> Router {
    yggdrasil_server::api_v1::router(state)
}

async fn send(
    router: &Router,
    method: &str,
    uri: &str,
    cookie: Option<&str>,
    body: Option<&str>,
) -> (StatusCode, serde_json::Value) {
    let mut request = axum::http::Request::builder().method(method).uri(uri);
    if let Some(cookie) = cookie {
        request = request.header(axum::http::header::COOKIE, cookie);
    }
    let request = match body {
        Some(body) => request
            .header(axum::http::header::CONTENT_TYPE, JSON)
            .body(axum::body::Body::from(body.to_string())),
        None => request.body(axum::body::Body::empty()),
    }
    .unwrap();
    let response = router.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let json = serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null);
    (status, json)
}

async fn create_trunk(db: &mongodb::Database, name: &str) {
    yggdrasil_telephony::trunk::create_trunk(db, name, "P", "sip.provider.test", 5060, "u", "p")
        .await
        .unwrap();
}

/// Vero se il reload è stato notificato (il permesso di `notify_one` resta
/// in attesa del prossimo `notified`).
async fn reload_notified(state: &AppState) -> bool {
    tokio::time::timeout(
        std::time::Duration::from_millis(200),
        state.asterisk_reload.notified(),
    )
    .await
    .is_ok()
}

#[tokio::test]
async fn outbound_route_crud_regenerates_config_and_notifies_reload() {
    let tmp = tempfile::tempdir().unwrap();
    let mongo = common::start().await;
    let state = state(&mongo, tmp.path()).await;
    setup_tenant(&state, "acme", "user-1", all_write()).await;
    let db = state.mongo.tenant(&TenantSlug::parse("acme").unwrap());
    create_trunk(&db, "prov").await;
    let cookie = login_session_cookie(&state, "acme", "user-1").await;
    let router = app(state.clone());

    let (status, created) = send(
        &router,
        "POST",
        "/api/v1/outbound-routes",
        Some(&cookie),
        Some(r#"{"name":"nazionali","priority":10,"pattern":"_0X.","strip":1,"prepend":"0039","trunk":"prov","caller_id":"021234"}"#),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    assert_eq!(created["name"], "nazionali");
    assert_eq!(created["priority"], 10);
    assert_eq!(created["pattern"], "_0X.");
    assert_eq!(created["strip"], 1);
    assert_eq!(created["prepend"], "0039");
    assert_eq!(created["trunk"], "prov");
    assert_eq!(created["caller_id"], "021234");
    assert!(reload_notified(&state).await);
    let pjsip = std::fs::read_to_string(tmp.path().join("pjsip.conf")).unwrap();
    assert!(pjsip.contains("[acme-prov]"), "{pjsip}");
    let dialplan = std::fs::read_to_string(tmp.path().join("extensions.conf")).unwrap();
    assert!(
        dialplan.contains("include => tenant-acme-out_10"),
        "{dialplan}"
    );
    assert!(dialplan.contains("[tenant-acme-out_10]"), "{dialplan}");

    let (status, list) = send(
        &router,
        "GET",
        "/api/v1/outbound-routes",
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(list["items"].as_array().unwrap().len(), 1);
    assert_eq!(list["items"][0]["name"], "nazionali");

    let (status, one) = send(
        &router,
        "GET",
        "/api/v1/outbound-routes/nazionali",
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(one["pattern"], "_0X.");

    let (status, _) = send(
        &router,
        "PATCH",
        "/api/v1/outbound-routes/nazionali",
        Some(&cookie),
        Some(r#"{"priority":20,"pattern":"_00X.","strip":2,"prepend":"","trunk":"prov","caller_id":null}"#),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(reload_notified(&state).await);
    let (_, one) = send(
        &router,
        "GET",
        "/api/v1/outbound-routes/nazionali",
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(one["priority"], 20);
    assert_eq!(one["pattern"], "_00X.");
    assert_eq!(one["strip"], 2);
    assert_eq!(one["prepend"], "");
    assert_eq!(one["caller_id"], serde_json::Value::Null);
    let dialplan = std::fs::read_to_string(tmp.path().join("extensions.conf")).unwrap();
    assert!(dialplan.contains("[tenant-acme-out_20]"), "{dialplan}");

    let (status, _) = send(
        &router,
        "DELETE",
        "/api/v1/outbound-routes/nazionali",
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert!(reload_notified(&state).await);
    let dialplan = std::fs::read_to_string(tmp.path().join("extensions.conf")).unwrap();
    assert!(!dialplan.contains("tenant-acme-out_20"), "{dialplan}");
    let (status, _) = send(
        &router,
        "GET",
        "/api/v1/outbound-routes/nazionali",
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = send(
        &router,
        "DELETE",
        "/api/v1/outbound-routes/nazionali",
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn inbound_route_crud_regenerates_config_and_notifies_reload() {
    let tmp = tempfile::tempdir().unwrap();
    let mongo = common::start().await;
    let state = state(&mongo, tmp.path()).await;
    setup_tenant(&state, "acme", "user-1", all_write()).await;
    let db = state.mongo.tenant(&TenantSlug::parse("acme").unwrap());
    create_trunk(&db, "prov").await;
    yggdrasil_telephony::extension::create_extension(&db, "100", "Mario", "acme")
        .await
        .unwrap();
    yggdrasil_telephony::queue::create_queue(
        &db,
        "500",
        "Supporto",
        yggdrasil_telephony::queue::QueueStrategy::RingAll,
        vec!["100".to_string()],
    )
    .await
    .unwrap();
    let cookie = login_session_cookie(&state, "acme", "user-1").await;
    let router = app(state.clone());

    let (status, created) = send(
        &router,
        "POST",
        "/api/v1/inbound-routes",
        Some(&cookie),
        Some(r#"{"name":"centralino","trunk":"prov","did":"0212345678","destination":{"kind":"extension","number":"100"}}"#),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    assert_eq!(created["name"], "centralino");
    assert_eq!(created["trunk"], "prov");
    assert_eq!(created["did"], "0212345678");
    assert_eq!(created["destination"]["kind"], "extension");
    assert_eq!(created["destination"]["number"], "100");
    assert!(reload_notified(&state).await);
    let dialplan = std::fs::read_to_string(tmp.path().join("extensions.conf")).unwrap();
    assert!(dialplan.contains("[from-trunk-acme-prov]"), "{dialplan}");
    assert!(dialplan.contains("0212345678"), "{dialplan}");

    let (status, list) = send(
        &router,
        "GET",
        "/api/v1/inbound-routes",
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(list["items"].as_array().unwrap().len(), 1);

    let (status, _) = send(
        &router,
        "PATCH",
        "/api/v1/inbound-routes/centralino",
        Some(&cookie),
        Some(r#"{"trunk":"prov","did":"any","destination":{"kind":"queue","number":"500"}}"#),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(reload_notified(&state).await);
    let (status, one) = send(
        &router,
        "GET",
        "/api/v1/inbound-routes/centralino",
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(one["did"], "any");
    assert_eq!(one["destination"]["kind"], "queue");
    assert_eq!(one["destination"]["number"], "500");

    // La coda è usata dalla rotta: non si cancella.
    assert!(
        yggdrasil_telephony::queue::delete_queue(&db, "500")
            .await
            .is_err()
    );

    let (status, _) = send(
        &router,
        "DELETE",
        "/api/v1/inbound-routes/centralino",
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert!(reload_notified(&state).await);
    let (status, _) = send(
        &router,
        "GET",
        "/api/v1/inbound-routes/centralino",
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn invalid_values_and_missing_references_return_422_without_regenerating() {
    let tmp = tempfile::tempdir().unwrap();
    let mongo = common::start().await;
    let state = state(&mongo, tmp.path()).await;
    setup_tenant(&state, "acme", "user-1", all_write()).await;
    let db = state.mongo.tenant(&TenantSlug::parse("acme").unwrap());
    create_trunk(&db, "prov").await;
    let cookie = login_session_cookie(&state, "acme", "user-1").await;
    let router = app(state.clone());

    for body in [
        // Pattern con caratteri non ammessi (iniezione nel dialplan).
        r#"{"name":"r1","priority":10,"pattern":"_0X.,Hangup()","trunk":"prov"}"#,
        // Trunk inesistente.
        r#"{"name":"r1","priority":10,"pattern":"_0X.","trunk":"fantasma"}"#,
        // Prefisso non valido.
        r#"{"name":"r1","priority":10,"pattern":"_0X.","prepend":"12a","trunk":"prov"}"#,
        // Troppe cifre da togliere.
        r#"{"name":"r1","priority":10,"pattern":"_0X.","strip":21,"trunk":"prov"}"#,
        // Nome non valido.
        r#"{"name":"r-1","priority":10,"pattern":"_0X.","trunk":"prov"}"#,
    ] {
        let (status, _) = send(
            &router,
            "POST",
            "/api/v1/outbound-routes",
            Some(&cookie),
            Some(body),
        )
        .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    }
    for body in [
        r#"{"name":"i1","trunk":"fantasma","did":"any","destination":{"kind":"extension","number":"100"}}"#,
        r#"{"name":"i1","trunk":"prov","did":"any","destination":{"kind":"extension","number":"100"}}"#,
        r#"{"name":"i1","trunk":"prov","did":"abc","destination":{"kind":"queue","number":"500"}}"#,
    ] {
        let (status, _) = send(
            &router,
            "POST",
            "/api/v1/inbound-routes",
            Some(&cookie),
            Some(body),
        )
        .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    }
    assert!(!tmp.path().join("extensions.conf").exists());
    assert!(!reload_notified(&state).await);
}

#[tokio::test]
async fn put_distinguishes_unknown_route_from_missing_trunk() {
    let tmp = tempfile::tempdir().unwrap();
    let mongo = common::start().await;
    let state = state(&mongo, tmp.path()).await;
    setup_tenant(&state, "acme", "user-1", all_write()).await;
    let db = state.mongo.tenant(&TenantSlug::parse("acme").unwrap());
    create_trunk(&db, "prov").await;
    yggdrasil_telephony::route::create_outbound_route(
        &db,
        "r1",
        10,
        "_0X.",
        0,
        "",
        &yggdrasil_telephony::route::TrunkGroup::single("prov"),
        None,
    )
    .await
    .unwrap();
    let cookie = login_session_cookie(&state, "acme", "user-1").await;
    let router = app(state.clone());

    let (status, _) = send(
        &router,
        "PATCH",
        "/api/v1/outbound-routes/fantasma",
        Some(&cookie),
        Some(r#"{"priority":10,"pattern":"_0X.","trunk":"prov","strip":0,"prepend":"","caller_id":null}"#),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = send(
        &router,
        "PATCH",
        "/api/v1/outbound-routes/fantasma",
        Some(&cookie),
        Some(r#"{"priority":10,"pattern":"_0X.","trunk":"fantasma","strip":0,"prepend":"","caller_id":null}"#),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = send(
        &router,
        "PATCH",
        "/api/v1/outbound-routes/r1",
        Some(&cookie),
        Some(r#"{"priority":10,"pattern":"_0X.","trunk":"fantasma","strip":0,"prepend":"","caller_id":null}"#),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let (status, _) = send(
        &router,
        "PATCH",
        "/api/v1/inbound-routes/fantasma",
        Some(&cookie),
        Some(r#"{"trunk":"prov","did":"any","destination":{"kind":"extension","number":"100"}}"#),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert!(!reload_notified(&state).await);
}

/// Fix-wave T3-M7: la modifica di una rotta in entrata esistente controlla
/// i riferimenti (422) come la creazione; un `(trunk, DID)` già usato da
/// un'altra rotta è 409 sia in creazione sia in modifica.
#[tokio::test]
async fn inbound_route_references_and_duplicate_did_over_http() {
    use yggdrasil_telephony::route::{Destination, DestinationKind, create_inbound_route};
    let tmp = tempfile::tempdir().unwrap();
    let mongo = common::start().await;
    let state = state(&mongo, tmp.path()).await;
    setup_tenant(&state, "acme", "user-1", all_write()).await;
    let db = state.mongo.tenant(&TenantSlug::parse("acme").unwrap());
    create_trunk(&db, "prov").await;
    yggdrasil_telephony::extension::create_extension(&db, "100", "Mario", "acme")
        .await
        .unwrap();
    let to_100 = Destination {
        kind: DestinationKind::Extension,
        number: "100".to_string(),
        priority: None,
        greeting: None,
    };
    for (name, did) in [("i1", "0212345678"), ("i2", "0299999999")] {
        create_inbound_route(&db, name, "prov", did, &to_100)
            .await
            .unwrap();
    }
    let cookie = login_session_cookie(&state, "acme", "user-1").await;
    let router = app(state.clone());

    for body in [
        r#"{"trunk":"fantasma","did":"0212345678","destination":{"kind":"extension","number":"100"}}"#,
        r#"{"trunk":"prov","did":"0212345678","destination":{"kind":"extension","number":"999"}}"#,
        r#"{"trunk":"prov","did":"0212345678","destination":{"kind":"queue","number":"100"}}"#,
    ] {
        let (status, _) = send(
            &router,
            "PATCH",
            "/api/v1/inbound-routes/i1",
            Some(&cookie),
            Some(body),
        )
        .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    }

    let (status, _) = send(
        &router,
        "POST",
        "/api/v1/inbound-routes",
        Some(&cookie),
        Some(r#"{"name":"i3","trunk":"prov","did":"0212345678","destination":{"kind":"extension","number":"100"}}"#),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    let (status, _) = send(
        &router,
        "PATCH",
        "/api/v1/inbound-routes/i2",
        Some(&cookie),
        Some(r#"{"trunk":"prov","did":"0212345678","destination":{"kind":"extension","number":"100"}}"#),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);

    // Nulla è cambiato e nulla è stato rigenerato.
    let (_, one) = send(
        &router,
        "GET",
        "/api/v1/inbound-routes/i2",
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(one["did"], "0299999999");
    let (_, list) = send(
        &router,
        "GET",
        "/api/v1/inbound-routes",
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(list["items"].as_array().unwrap().len(), 2);
    assert!(!reload_notified(&state).await);
}

#[tokio::test]
async fn duplicate_priority_and_used_trunk_return_409() {
    let tmp = tempfile::tempdir().unwrap();
    let mongo = common::start().await;
    let state = state(&mongo, tmp.path()).await;
    setup_tenant(&state, "acme", "user-1", all_write()).await;
    let db = state.mongo.tenant(&TenantSlug::parse("acme").unwrap());
    create_trunk(&db, "prov").await;
    let cookie = login_session_cookie(&state, "acme", "user-1").await;
    let router = app(state.clone());

    let (status, _) = send(
        &router,
        "POST",
        "/api/v1/outbound-routes",
        Some(&cookie),
        Some(r#"{"name":"r1","priority":10,"pattern":"_0X.","trunk":"prov"}"#),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    // Stessa priorità, altro nome.
    let (status, _) = send(
        &router,
        "POST",
        "/api/v1/outbound-routes",
        Some(&cookie),
        Some(r#"{"name":"r2","priority":10,"pattern":"_3X.","trunk":"prov"}"#),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    // Stesso nome.
    let (status, _) = send(
        &router,
        "POST",
        "/api/v1/outbound-routes",
        Some(&cookie),
        Some(r#"{"name":"r1","priority":11,"pattern":"_3X.","trunk":"prov"}"#),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    // Priorità di un'altra rotta in modifica.
    let (status, _) = send(
        &router,
        "POST",
        "/api/v1/outbound-routes",
        Some(&cookie),
        Some(r#"{"name":"r3","priority":30,"pattern":"_3X.","trunk":"prov"}"#),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let (status, _) = send(
        &router,
        "PATCH",
        "/api/v1/outbound-routes/r3",
        Some(&cookie),
        Some(r#"{"priority":10,"pattern":"_3X.","trunk":"prov","strip":0,"prepend":"","caller_id":null}"#),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);

    // Il trunk usato dalla rotta non si cancella.
    let (status, _) = send(
        &router,
        "DELETE",
        "/api/v1/trunks/prov",
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(
        yggdrasil_telephony::trunk::find_trunk(&db, "prov")
            .await
            .unwrap()
            .is_some()
    );
}

#[tokio::test]
async fn elenco_lists_but_cannot_write_and_no_session_is_401() {
    let tmp = tempfile::tempdir().unwrap();
    let mongo = common::start().await;
    let state = state(&mongo, tmp.path()).await;
    setup_tenant(
        &state,
        "acme",
        "user-1",
        vec![GrantEntry {
            module: Module::Routes,
            level: Level::Elenco,
        }],
    )
    .await;
    let db = state.mongo.tenant(&TenantSlug::parse("acme").unwrap());
    create_trunk(&db, "prov").await;
    let cookie = login_session_cookie(&state, "acme", "user-1").await;
    let router = app(state.clone());

    for uri in ["/api/v1/outbound-routes", "/api/v1/inbound-routes"] {
        let (status, _) = send(&router, "GET", uri, Some(&cookie), None).await;
        assert_eq!(status, StatusCode::OK, "{uri}");
        let (status, _) = send(&router, "GET", uri, None, None).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{uri}");
    }
    let (status, _) = send(
        &router,
        "GET",
        "/api/v1/outbound-routes/r1",
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = send(
        &router,
        "POST",
        "/api/v1/outbound-routes",
        Some(&cookie),
        Some(r#"{"name":"r1","priority":10,"pattern":"_0X.","trunk":"prov"}"#),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = send(
        &router,
        "POST",
        "/api/v1/inbound-routes",
        Some(&cookie),
        Some(r#"{"name":"i1","trunk":"prov","did":"any","destination":{"kind":"extension","number":"100"}}"#),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = send(
        &router,
        "POST",
        "/api/v1/outbound-routes",
        None,
        Some(r#"{"name":"r1","priority":10,"pattern":"_0X.","trunk":"prov"}"#),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert!(
        yggdrasil_telephony::route::list_outbound_routes(&db)
            .await
            .unwrap()
            .is_empty()
    );
}

/// Ogni rotta v1 delle rotte ha la sua `PermissionDeclaration` con il
/// livello della mappatura CRUD (nessuna route nuda).
#[test]
fn every_route_endpoint_declares_its_permission() {
    for (route, level) in [
        ("GET /api/v1/outbound-routes", Level::Elenco),
        ("GET /api/v1/outbound-routes/{name}", Level::Lettura),
        ("POST /api/v1/outbound-routes", Level::Scrittura),
        ("PATCH /api/v1/outbound-routes/{name}", Level::Scrittura),
        ("DELETE /api/v1/outbound-routes/{name}", Level::Scrittura),
        ("GET /api/v1/inbound-routes", Level::Elenco),
        ("GET /api/v1/inbound-routes/{name}", Level::Lettura),
        ("POST /api/v1/inbound-routes", Level::Scrittura),
        ("PATCH /api/v1/inbound-routes/{name}", Level::Scrittura),
        ("DELETE /api/v1/inbound-routes/{name}", Level::Scrittura),
    ] {
        let declaration = inventory::iter::<PermissionDeclaration>()
            .find(|declaration| declaration.route == route)
            .unwrap_or_else(|| panic!("nessuna PermissionDeclaration per {route}"));
        assert_eq!(declaration.module, Module::Routes, "{route}");
        assert_eq!(declaration.level, level, "{route}");
    }
}

#[tokio::test]
async fn ip_trunk_is_created_and_updated_without_credentials() {
    let tmp = tempfile::tempdir().unwrap();
    let mongo = common::start().await;
    let state = state(&mongo, tmp.path()).await;
    setup_tenant(&state, "acme", "user-1", all_write()).await;
    let cookie = login_session_cookie(&state, "acme", "user-1").await;
    let router = app(state.clone());

    let (status, created) = send(
        &router,
        "POST",
        "/api/v1/trunks",
        Some(&cookie),
        Some(
            r#"{"name":"ipprov","display_name":"IP","host":"192.0.2.10","port":5060,"auth_mode":"ip","caller_id":"0298765"}"#,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    assert_eq!(created["auth_mode"], "ip");
    assert_eq!(created["caller_id"], "0298765");
    assert_eq!(created["username"], "");
    // Un trunk ip nasce in attesa dell'approvazione della piattaforma e non
    // entra nella configurazione finché non è approvato.
    assert_eq!(created["approval"], "pending");
    assert_eq!(created["rejection_reason"], serde_json::Value::Null);
    let pjsip = std::fs::read_to_string(tmp.path().join("pjsip.conf")).unwrap();
    assert!(!pjsip.contains("match = 192.0.2.10"), "{pjsip}");
    yggdrasil_server::services::platform_trunks::approve(&state, "acme", "ipprov")
        .await
        .unwrap();
    let pjsip = std::fs::read_to_string(tmp.path().join("pjsip.conf")).unwrap();
    assert!(pjsip.contains("match = 192.0.2.10"), "{pjsip}");
    // L'approvazione non è scrivibile dal tenant: nella v1 `approval` e
    // `rejection_reason` sono campi sconosciuti, 422 e il trunk non nasce.
    let (status, created) = send(
        &router,
        "POST",
        "/api/v1/trunks",
        Some(&cookie),
        Some(r#"{"name":"ipself","display_name":"IP","host":"192.0.2.30","port":5060,"auth_mode":"ip","approval":"approved","rejection_reason":"x"}"#),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{created}");
    assert_eq!(created["error"]["code"], "validation", "{created}");
    let (status, _) = send(&router, "GET", "/api/v1/trunks/ipself", Some(&cookie), None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let (status, _) = send(
        &router,
        "PATCH",
        "/api/v1/trunks/ipprov",
        Some(&cookie),
        Some(r#"{"display_name":"IP2","host":"192.0.2.11","port":5070}"#),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (_, one) = send(&router, "GET", "/api/v1/trunks/ipprov", Some(&cookie), None).await;
    // Campi di Fase 1 assenti nel PATCH: restano quelli memorizzati.
    assert_eq!(one["auth_mode"], "ip");
    assert_eq!(one["caller_id"], "0298765");
    assert_eq!(one["host"], "192.0.2.11");
    // Host e porta cambiati: di nuovo in attesa, fino all'approvazione.
    assert_eq!(one["approval"], "pending");
    let pjsip = std::fs::read_to_string(tmp.path().join("pjsip.conf")).unwrap();
    assert!(!pjsip.contains("match = 192.0.2.1"), "{pjsip}");
    yggdrasil_server::services::platform_trunks::approve(&state, "acme", "ipprov")
        .await
        .unwrap();
    let (_, one) = send(&router, "GET", "/api/v1/trunks/ipprov", Some(&cookie), None).await;
    assert_eq!(one["approval"], "approved");
    let pjsip = std::fs::read_to_string(tmp.path().join("pjsip.conf")).unwrap();
    assert!(pjsip.contains("match = 192.0.2.11"), "{pjsip}");

    // CallerID vuoto: tolto.
    let (status, _) = send(
        &router,
        "PATCH",
        "/api/v1/trunks/ipprov",
        Some(&cookie),
        Some(r#"{"display_name":"IP2","host":"192.0.2.11","port":5070,"caller_id":null}"#),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (_, one) = send(&router, "GET", "/api/v1/trunks/ipprov", Some(&cookie), None).await;
    assert_eq!(one["caller_id"], serde_json::Value::Null);

    // CallerID non valido: 422.
    let (status, _) = send(
        &router,
        "PATCH",
        "/api/v1/trunks/ipprov",
        Some(&cookie),
        Some(r#"{"display_name":"IP2","host":"192.0.2.11","port":5070,"caller_id":"abc"}"#),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);

    // Registrazione senza credenziali: rifiutata come prima.
    let (status, _) = send(
        &router,
        "POST",
        "/api/v1/trunks",
        Some(&cookie),
        Some(r#"{"name":"reg","display_name":"R","host":"sip.reg.test","port":5060}"#),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);

    // Passaggio da ip a registrazione con le credenziali.
    let (status, _) = send(
        &router,
        "PATCH",
        "/api/v1/trunks/ipprov",
        Some(&cookie),
        Some(r#"{"display_name":"IP2","host":"192.0.2.11","port":5070,"auth_mode":"registration","username":"u","password":"p"}"#),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (_, one) = send(&router, "GET", "/api/v1/trunks/ipprov", Some(&cookie), None).await;
    assert_eq!(one["auth_mode"], "registration");
    assert_eq!(one["username"], "u");
    assert_eq!(one["approval"], serde_json::Value::Null);
}

#[tokio::test]
async fn trunk_host_is_unique_on_the_platform_when_one_trunk_is_ip() {
    let tmp = tempfile::tempdir().unwrap();
    let mongo = common::start().await;
    let state = state(&mongo, tmp.path()).await;
    setup_tenant(&state, "acme", "user-1", all_write()).await;
    setup_tenant(&state, "beta", "user-2", all_write()).await;
    let acme = login_session_cookie(&state, "acme", "user-1").await;
    let beta = login_session_cookie(&state, "beta", "user-2").await;
    let router = app(state.clone());

    let post = |cookie: String, body: &'static str| {
        let router = router.clone();
        async move {
            send(&router, "POST", "/api/v1/trunks", Some(&cookie), Some(body))
                .await
                .0
        }
    };

    assert_eq!(
        post(
            acme.clone(),
            r#"{"name":"ip1","display_name":"A","host":"2001:db8::1","port":5060,"auth_mode":"ip"}"#
        )
        .await,
        StatusCode::CREATED
    );
    // Fra tenant conta solo un trunk ip approvato (fix round 1 del task 2):
    // la piattaforma approva ip1 prima del controllo che segue.
    yggdrasil_server::services::platform_trunks::approve(&state, "acme", "ip1")
        .await
        .unwrap();
    // Stesso IP in un'altra forma, altro tenant, con registrazione: 409.
    assert_eq!(
        post(
            beta.clone(),
            r#"{"name":"reg1","display_name":"B","host":"2001:db8:0::1","port":5060,"username":"u","password":"p"}"#
        )
        .await,
        StatusCode::CONFLICT
    );
    // Stesso tenant, altro trunk ip: 409.
    assert_eq!(
        post(
            acme.clone(),
            r#"{"name":"ip2","display_name":"A","host":"2001:DB8::1","port":5060,"auth_mode":"ip"}"#
        )
        .await,
        StatusCode::CONFLICT
    );

    // Due trunk con registrazione sullo stesso provider: ammessi.
    assert_eq!(
        post(
            acme.clone(),
            r#"{"name":"reg1","display_name":"A","host":"sip.provider.test","port":5060,"username":"u","password":"p"}"#
        )
        .await,
        StatusCode::CREATED
    );
    assert_eq!(
        post(
            beta.clone(),
            r#"{"name":"reg1","display_name":"B","host":"SIP.Provider.test","port":5060,"username":"u2","password":"p2"}"#
        )
        .await,
        StatusCode::CREATED
    );
    // Un trunk ip su quell'host: un nome non è ammesso per un trunk ip
    // (fix-wave I3), 422 prima di qualunque controllo dei conflitti.
    assert_eq!(
        post(
            beta.clone(),
            r#"{"name":"ip3","display_name":"B","host":"Sip.Provider.Test","port":5060,"auth_mode":"ip"}"#
        )
        .await,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    // Fix-wave T3-M2: nome o host non validi rispondono 422 anche se l'host
    // è in conflitto, senza scandire i trunk della piattaforma.
    assert_eq!(
        post(
            acme.clone(),
            r#"{"name":"nome-non-valido","display_name":"A","host":"2001:db8::1","port":5060,"auth_mode":"ip"}"#
        )
        .await,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    let (status, _) = send(
        &router,
        "PATCH",
        "/api/v1/trunks/ip1",
        Some(&acme),
        Some(r#"{"display_name":"A","host":"sip.provider.test","port":5060}"#),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);

    // Modifica verso un host in conflitto: 409; il trunk resta com'era.
    let (status, _) = send(
        &router,
        "PATCH",
        "/api/v1/trunks/reg1",
        Some(&beta),
        Some(r#"{"display_name":"B","host":"2001:db8::1","port":5060,"username":"u2","password":"p2"}"#),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    let (_, one) = send(&router, "GET", "/api/v1/trunks/reg1", Some(&beta), None).await;
    assert_eq!(one["host"], "SIP.Provider.test");
    // Il trunk ip può essere modificato restando sul proprio host.
    let (status, _) = send(
        &router,
        "PATCH",
        "/api/v1/trunks/ip1",
        Some(&acme),
        Some(r#"{"display_name":"A2","host":"2001:db8::1","port":5060}"#),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
}

#[tokio::test]
async fn extension_outbound_caller_id_is_exposed_and_editable() {
    let tmp = tempfile::tempdir().unwrap();
    let mongo = common::start().await;
    let state = state(&mongo, tmp.path()).await;
    setup_tenant(&state, "acme", "user-1", all_write()).await;
    let db = state.mongo.tenant(&TenantSlug::parse("acme").unwrap());
    let cookie = login_session_cookie(&state, "acme", "user-1").await;
    let router = app(state.clone());

    let (status, created) = send(
        &router,
        "POST",
        "/api/v1/extensions",
        Some(&cookie),
        Some(r#"{"number":"100","display_name":"Mario","outbound_caller_id":"+39021234"}"#),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    assert_eq!(created["outbound_caller_id"], "+39021234");
    let (_, one) = send(
        &router,
        "GET",
        "/api/v1/extensions/100",
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(one["outbound_caller_id"], "+39021234");

    // Assente nel PATCH: invariato.
    let (status, _) = send(
        &router,
        "PATCH",
        "/api/v1/extensions/100",
        Some(&cookie),
        Some(r#"{"display_name":"Mario Rossi"}"#),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (_, one) = send(
        &router,
        "GET",
        "/api/v1/extensions/100",
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(one["outbound_caller_id"], "+39021234");
    assert_eq!(one["display_name"], "Mario Rossi");

    // Non valido: 422 e nulla cambia.
    let (status, _) = send(
        &router,
        "PATCH",
        "/api/v1/extensions/100",
        Some(&cookie),
        Some(r#"{"display_name":"Altro","outbound_caller_id":"12a"}"#),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let (_, one) = send(
        &router,
        "GET",
        "/api/v1/extensions/100",
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(one["display_name"], "Mario Rossi");

    // Vuoto: tolto.
    let (status, _) = send(
        &router,
        "PATCH",
        "/api/v1/extensions/100",
        Some(&cookie),
        Some(r#"{"display_name":"Mario Rossi","outbound_caller_id":null}"#),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (_, one) = send(
        &router,
        "GET",
        "/api/v1/extensions/100",
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(one["outbound_caller_id"], serde_json::Value::Null);

    // Creazione con CallerID non valido: 422, nessun interno creato.
    let (status, _) = send(
        &router,
        "POST",
        "/api/v1/extensions",
        Some(&cookie),
        Some(r#"{"number":"101","display_name":"Luigi","outbound_caller_id":"12a"}"#),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(
        yggdrasil_telephony::extension::find_extension(&db, "101")
            .await
            .unwrap()
            .is_none()
    );
}
