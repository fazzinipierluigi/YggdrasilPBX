//! API delle chiamate attive (`active_calls::router`): `GET /{tenant}/calls/active`
//! (permesso `ActiveCalls: Elenco`, solo i canali del tenant) e
//! `GET /platform/calls/active` (sessione di piattaforma, tutti i canali).
//! Lo stato arriva da un canale `watch` di prova, come lo pubblicherebbe
//! `yggdrasil_ari::run_events`.

use crate::common;

use axum::Router;
use axum::http::StatusCode;
use tower::ServiceExt;
use yggdrasil_acl::{GrantEntry, Level, Module, PermissionDeclaration, Role, assign_roles};
use yggdrasil_ari::{ActiveCall, ActiveCalls};
use yggdrasil_db::{TenantDocument, TenantSlug, TenantStatus};
use yggdrasil_server::AppState;

async fn state(mongo: &common::TestMongo, calls: ActiveCalls) -> AppState {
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
        active_calls: tokio::sync::watch::channel(calls).1,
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
    }
}

async fn insert_tenant(state: &AppState, tenant: &str) {
    insert_tenant_with_status(state, tenant, TenantStatus::Active).await;
}

async fn insert_tenant_with_status(state: &AppState, tenant: &str, status: TenantStatus) {
    state
        .mongo
        .control()
        .collection::<TenantDocument>("tenants")
        .insert_one(TenantDocument {
            slug: tenant.to_string(),
            display_name: tenant.to_string(),
            status,
            created_at: mongodb::bson::DateTime::now(),
        })
        .await
        .unwrap();
}

/// Utente `user_id` del tenant con un ruolo di prova che ha le grant indicate.
async fn insert_user(state: &AppState, tenant: &str, user_id: &str, grants: Vec<GrantEntry>) {
    let slug = TenantSlug::parse(tenant).unwrap();
    state
        .mongo
        .tenant(&slug)
        .collection::<Role>("roles")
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

fn grant(module: Module, level: Level) -> Vec<GrantEntry> {
    vec![GrantEntry { module, level }]
}

fn cookie_header(state: &AppState, name: &str, token: String) -> String {
    let jar = axum_extra::extract::cookie::SignedCookieJar::new(state.key.clone()).add(
        axum_extra::extract::cookie::Cookie::new(name.to_string(), token),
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

async fn tenant_cookie(state: &AppState, tenant: &str, user_id: &str) -> String {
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
    cookie_header(
        state,
        yggdrasil_server::auth::SESSION_COOKIE_NAME,
        session.token,
    )
}

async fn platform_cookie(state: &AppState) -> String {
    let control = state.mongo.control();
    yggdrasil_auth::platform_admin::create_platform_admin(
        &control,
        "Root",
        "root",
        None,
        "password123",
    )
    .await
    .unwrap();
    let session =
        yggdrasil_server::platform_auth::create_platform_session(&control, "root", "password123")
            .await
            .unwrap();
    cookie_header(
        state,
        yggdrasil_server::platform_auth::PLATFORM_SESSION_COOKIE_NAME,
        session.token,
    )
}

async fn get(router: &Router, uri: &str, cookie: Option<&str>) -> (StatusCode, serde_json::Value) {
    let mut request = axum::http::Request::builder().method("GET").uri(uri);
    if let Some(cookie) = cookie {
        request = request.header(axum::http::header::COOKIE, cookie);
    }
    let request = request.body(axum::body::Body::empty()).unwrap();
    let response = router.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let json = serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null);
    (status, json)
}

fn call(id: &str, name: &str) -> ActiveCall {
    ActiveCall {
        channel_id: id.to_string(),
        name: name.to_string(),
        endpoint: String::new(),
        caller: "100".to_string(),
        connected: "101".to_string(),
        state: "Up".to_string(),
        since_unix: 1_760_000_000,
    }
}

/// Canali di `acme`, di `acme-two` (slug che ha `acme` come prefisso), di
/// `beta` e due senza tenant (un endpoint sconosciuto e un canale `Local`).
fn mixed_calls() -> ActiveCalls {
    ActiveCalls::Known(vec![
        call("1.1", "PJSIP/acme-100-00000001"),
        call("1.2", "PJSIP/acme-two-100-00000002"),
        call("1.3", "PJSIP/beta-200-00000003"),
        call("1.4", "PJSIP/sconosciuto-00000004"),
        call("1.5", "Local/100@tenant-acme-00000005;1"),
    ])
}

fn ids(body: &serde_json::Value) -> Vec<String> {
    body["calls"]
        .as_array()
        .unwrap()
        .iter()
        .map(|call| call["channel_id"].as_str().unwrap().to_string())
        .collect()
}

async fn setup_tenants(state: &AppState) {
    for tenant in ["acme", "acme-two", "beta"] {
        insert_tenant(state, tenant).await;
    }
}

#[tokio::test]
async fn tenant_sees_only_its_own_channels() {
    let mongo = common::start().await;
    let state = state(&mongo, mixed_calls()).await;
    setup_tenants(&state).await;
    insert_user(
        &state,
        "acme",
        "user-1",
        grant(Module::ActiveCalls, Level::Elenco),
    )
    .await;
    let cookie = tenant_cookie(&state, "acme", "user-1").await;
    let router = yggdrasil_server::active_calls::router(state);

    let (status, body) = get(&router, "/acme/calls/active", Some(&cookie)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["available"], true);
    assert_eq!(ids(&body), vec!["1.1"]);
    let only = &body["calls"][0];
    assert_eq!(only["name"], "PJSIP/acme-100-00000001");
    assert_eq!(only["caller"], "100");
    assert_eq!(only["connected"], "101");
    assert_eq!(only["state"], "Up");
    assert_eq!(only["since_unix"], 1_760_000_000);
}

#[tokio::test]
async fn tenant_without_active_calls_permission_is_forbidden() {
    let mongo = common::start().await;
    let state = state(&mongo, mixed_calls()).await;
    setup_tenants(&state).await;
    insert_user(
        &state,
        "acme",
        "user-1",
        grant(Module::Routes, Level::Scrittura),
    )
    .await;
    let cookie = tenant_cookie(&state, "acme", "user-1").await;
    let router = yggdrasil_server::active_calls::router(state);

    let (status, _) = get(&router, "/acme/calls/active", Some(&cookie)).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn tenant_without_session_is_unauthorized() {
    let mongo = common::start().await;
    let state = state(&mongo, mixed_calls()).await;
    setup_tenants(&state).await;
    let router = yggdrasil_server::active_calls::router(state);

    let (status, _) = get(&router, "/acme/calls/active", None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn platform_sees_every_channel_with_its_tenant() {
    let mongo = common::start().await;
    let state = state(&mongo, mixed_calls()).await;
    setup_tenants(&state).await;
    let cookie = platform_cookie(&state).await;
    let router = yggdrasil_server::active_calls::router(state);

    let (status, body) = get(&router, "/platform/calls/active", Some(&cookie)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["available"], true);
    assert_eq!(ids(&body), vec!["1.1", "1.2", "1.3", "1.4", "1.5"]);
    let tenants: Vec<serde_json::Value> = body["calls"]
        .as_array()
        .unwrap()
        .iter()
        .map(|call| call["tenant"].clone())
        .collect();
    assert_eq!(
        tenants,
        vec![
            serde_json::json!("acme"),
            serde_json::json!("acme-two"),
            serde_json::json!("beta"),
            serde_json::Value::Null,
            serde_json::Value::Null,
        ]
    );
}

/// Una sessione del tenant non apre la vista di piattaforma.
#[tokio::test]
async fn platform_view_requires_a_platform_session() {
    let mongo = common::start().await;
    let state = state(&mongo, mixed_calls()).await;
    setup_tenants(&state).await;
    insert_user(
        &state,
        "acme",
        "user-1",
        grant(Module::ActiveCalls, Level::Scrittura),
    )
    .await;
    let tenant_cookie = tenant_cookie(&state, "acme", "user-1").await;
    let router = yggdrasil_server::active_calls::router(state);

    let (status, _) = get(&router, "/platform/calls/active", None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (status, _) = get(&router, "/platform/calls/active", Some(&tenant_cookie)).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

/// Un tenant non attivo (sospeso) con chiamate ancora in corso: i suoi
/// canali `PJSIP/acme-two-…` non vanno attribuiti ad `acme`, il cui slug ne è
/// prefisso; la piattaforma li etichetta `acme-two`.
#[tokio::test]
async fn suspended_tenant_channels_are_not_attributed_to_a_prefix_tenant() {
    let mongo = common::start().await;
    let state = state(&mongo, mixed_calls()).await;
    insert_tenant(&state, "acme").await;
    insert_tenant_with_status(&state, "acme-two", TenantStatus::Suspended).await;
    insert_tenant(&state, "beta").await;
    insert_user(
        &state,
        "acme",
        "user-1",
        grant(Module::ActiveCalls, Level::Elenco),
    )
    .await;
    let tenant = tenant_cookie(&state, "acme", "user-1").await;
    let platform = platform_cookie(&state).await;
    let router = yggdrasil_server::active_calls::router(state);

    let (status, body) = get(&router, "/acme/calls/active", Some(&tenant)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(ids(&body), vec!["1.1"]);

    let (status, body) = get(&router, "/platform/calls/active", Some(&platform)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["calls"][1]["channel_id"], "1.2");
    assert_eq!(body["calls"][1]["tenant"], "acme-two");
}

/// Il tenant il cui slug ha un altro slug come prefisso vede solo i propri
/// canali.
#[tokio::test]
async fn tenant_with_a_prefixed_slug_sees_only_its_own_channels() {
    let mongo = common::start().await;
    let state = state(&mongo, mixed_calls()).await;
    setup_tenants(&state).await;
    insert_user(
        &state,
        "acme-two",
        "user-2",
        grant(Module::ActiveCalls, Level::Elenco),
    )
    .await;
    let cookie = tenant_cookie(&state, "acme-two", "user-2").await;
    let router = yggdrasil_server::active_calls::router(state);

    let (status, body) = get(&router, "/acme-two/calls/active", Some(&cookie)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(ids(&body), vec!["1.2"]);
}

/// Fix I1 (review finale): l'interno 100 e il trunk `two` di `acme`
/// accanto ai tenant `acme-100` e `acme-two`. Ogni canale va al tenant
/// dell'endpoint, non a quello con lo slug più lungo.
#[tokio::test]
async fn channels_are_attributed_by_endpoint_not_by_longest_slug() {
    let mongo = common::start().await;
    let calls = ActiveCalls::Known(vec![
        call("2.1", "PJSIP/acme-100-00000001"),
        call("2.2", "PJSIP/acme-two-00000002"),
        call("2.3", "PJSIP/acme-two-100-00000003"),
        call("2.4", "PJSIP/acme-100-100-00000004"),
    ]);
    let state = state(&mongo, calls).await;
    for tenant in ["acme", "acme-100", "acme-two"] {
        insert_tenant(&state, tenant).await;
    }
    insert_user(
        &state,
        "acme",
        "user-1",
        grant(Module::ActiveCalls, Level::Elenco),
    )
    .await;
    let tenant = tenant_cookie(&state, "acme", "user-1").await;
    let platform = platform_cookie(&state).await;
    let router = yggdrasil_server::active_calls::router(state);

    let (status, body) = get(&router, "/acme/calls/active", Some(&tenant)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(ids(&body), vec!["2.1", "2.2"]);

    let (status, body) = get(&router, "/platform/calls/active", Some(&platform)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let tenants: Vec<serde_json::Value> = body["calls"]
        .as_array()
        .unwrap()
        .iter()
        .map(|call| call["tenant"].clone())
        .collect();
    assert_eq!(
        tenants,
        vec![
            serde_json::json!("acme"),
            serde_json::json!("acme"),
            serde_json::json!("acme-two"),
            serde_json::json!("acme-100"),
        ]
    );
}

/// La sessione di `acme` non apre le chiamate di `beta`.
#[tokio::test]
async fn session_of_another_tenant_is_rejected() {
    let mongo = common::start().await;
    let state = state(&mongo, mixed_calls()).await;
    setup_tenants(&state).await;
    insert_user(
        &state,
        "acme",
        "user-1",
        grant(Module::ActiveCalls, Level::Elenco),
    )
    .await;
    let cookie = tenant_cookie(&state, "acme", "user-1").await;
    let router = yggdrasil_server::active_calls::router(state);

    // Le sessioni stanno nel database del tenant: quella di acme non
    // esiste in beta, quindi nessuna sessione (401), non un permesso
    // mancante (403).
    let (status, body) = get(&router, "/beta/calls/active", Some(&cookie)).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "{body}");
    assert!(body.get("calls").is_none(), "{body}");
}

/// ARI non raggiungibile: "non disponibile", non una lista vuota.
#[tokio::test]
async fn unavailable_calls_are_reported_as_not_available() {
    let mongo = common::start().await;
    let state = state(&mongo, ActiveCalls::Unavailable).await;
    setup_tenants(&state).await;
    insert_user(
        &state,
        "acme",
        "user-1",
        grant(Module::ActiveCalls, Level::Elenco),
    )
    .await;
    let tenant = tenant_cookie(&state, "acme", "user-1").await;
    let platform = platform_cookie(&state).await;
    let router = yggdrasil_server::active_calls::router(state);

    for (uri, cookie) in [
        ("/acme/calls/active", tenant),
        ("/platform/calls/active", platform),
    ] {
        let (status, body) = get(&router, uri, Some(&cookie)).await;
        assert_eq!(status, StatusCode::OK, "{uri}");
        assert_eq!(
            body,
            serde_json::json!({ "available": false, "calls": [] }),
            "{uri}"
        );
    }
}

/// Lo stato è letto a ogni richiesta: un aggiornamento del `watch` si vede
/// subito, senza ricostruire il router.
#[tokio::test]
async fn reads_the_latest_published_state() {
    let mongo = common::start().await;
    let (tx, rx) = tokio::sync::watch::channel(ActiveCalls::Unavailable);
    let mut state = state(&mongo, ActiveCalls::Unavailable).await;
    state.active_calls = rx;
    setup_tenants(&state).await;
    let cookie = platform_cookie(&state).await;
    let router = yggdrasil_server::active_calls::router(state);

    let (_, body) = get(&router, "/platform/calls/active", Some(&cookie)).await;
    assert_eq!(body["available"], false);
    tx.send_replace(ActiveCalls::Known(vec![call(
        "2.1",
        "PJSIP/beta-200-00000009",
    )]));
    let (_, body) = get(&router, "/platform/calls/active", Some(&cookie)).await;
    assert_eq!(body["available"], true);
    assert_eq!(ids(&body), vec!["2.1"]);
}

/// La route REST del tenant dichiara il suo permesso (nessuna route nuda).
#[test]
fn active_calls_endpoint_declares_its_permission() {
    // Il router è referenziato dal binario: le dichiarazioni del modulo
    // restano collegate.
    let _ = yggdrasil_server::active_calls::router;
    let route = "GET /{tenant}/calls/active";
    let declaration = inventory::iter::<PermissionDeclaration>()
        .find(|declaration| declaration.route == route)
        .unwrap_or_else(|| panic!("nessuna PermissionDeclaration per {route}"));
    assert_eq!(declaration.module, Module::ActiveCalls);
    assert_eq!(declaration.level, Level::Elenco);
}
