//! Chiamate attive, conteggi della dashboard e pagine della piattaforma
//! (Fase 1, pezzo 2, Task 7):
//! - il tenant vede solo i propri canali, con la regola esatta di
//!   `yggdrasil_ari::tenant_of` sugli slug di TUTTI i tenant (`acme-sud`
//!   non è `acme`); la piattaforma li vede tutti con il tenant (o nessuno);
//!   ARI giù è "non disponibile", non "nessuna chiamata";
//! - la dashboard conta solo i moduli che l'utente può aprire e dice "non
//!   disponibile" per la parte che non risponde;
//! - la piattaforma approva, rifiuta (con motivo, mostrato al tenant) e
//!   revoca i trunk IP; il conflitto d'host nomina i trunk che lo occupano
//!   solo alla piattaforma; un trunk cambiato dal tenant dopo la lettura
//!   non viene approvato.

use crate::common;

use axum::http::{StatusCode, header};
use axum::response::IntoResponse;
use axum_extra::extract::cookie::{Cookie, SignedCookieJar};
use tower::ServiceExt;
use yggdrasil_acl::{GrantEntry, Level, Module, Role, assign_roles};
use yggdrasil_auth::session::{
    PLATFORM_SESSIONS_COLLECTION, TENANT_SESSIONS_COLLECTION, create_session,
};
use yggdrasil_db::{TenantDocument, TenantSlug, TenantStatus};
use yggdrasil_server::auth::SESSION_COOKIE_NAME;
use yggdrasil_server::platform_auth::PLATFORM_SESSION_COOKIE_NAME;
use yggdrasil_server::services::extensions::{NewExtension, create_extension};
use yggdrasil_server::services::platform_trunks;
use yggdrasil_server::services::trunks::{NewTrunk, create_trunk};
use yggdrasil_server::ui_auth::{UI_SERVER_FNS, UiAccess};
use yggdrasil_server::{AppState, TenantContext, ui};
use yggdrasil_telephony::trunk::TrunkAuthMode;
use yggdrasil_ui::server as ui_server;

struct Fixture {
    _mongo: common::TestMongo,
    _config: tempdir::Dir,
    state: AppState,
    calls: tokio::sync::watch::Sender<yggdrasil_ari::ActiveCalls>,
}

mod tempdir {
    pub struct Dir(pub std::path::PathBuf);

    impl Dir {
        pub fn new() -> Self {
            let path = std::env::temp_dir().join(format!(
                "yggdrasil-ui-t7-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
}

async fn fixture() -> Fixture {
    let mongo = common::start().await;
    let ctx = yggdrasil_db::MongoContext::connect(&mongo.uri)
        .await
        .unwrap();
    let config = tempdir::Dir::new();
    let (calls_tx, calls_rx) = tokio::sync::watch::channel(yggdrasil_ari::ActiveCalls::Unavailable);
    let state = AppState {
        contacts_lookup: Default::default(),
        mongo: std::sync::Arc::new(ctx),
        key: common::test_cookie_key(),
        shutdown: tokio_util::sync::CancellationToken::new(),
        asterisk_reload: std::sync::Arc::new(tokio::sync::Notify::new()),
        asterisk_status: yggdrasil_asterisk_supervisor::status_channel().1,
        active_calls: calls_rx,
        ari: None,
        hotdesk: Default::default(),
        services: Default::default(),
        security: Default::default(),
        backup: Default::default(),
        asterisk_config_dir: config.0.clone(),
        asterisk_data_dir: config.0.clone(),
        asterisk_control: yggdrasil_asterisk_supervisor::control_channel().0,
        sip_tls: Default::default(),
        provisioning: Default::default(),
        tftp: Default::default(),
    };
    for slug in ["acme", "beta", "acme-sud"] {
        add_tenant(&state, slug).await;
    }
    Fixture {
        _mongo: mongo,
        _config: config,
        state,
        calls: calls_tx,
    }
}

async fn add_tenant(state: &AppState, slug: &str) {
    state
        .mongo
        .control()
        .collection::<TenantDocument>("tenants")
        .insert_one(TenantDocument {
            slug: slug.to_string(),
            display_name: slug.to_string(),
            status: TenantStatus::Active,
            created_at: mongodb::bson::DateTime::now(),
        })
        .await
        .unwrap();
    let db = state.mongo.tenant(&TenantSlug::parse(slug).unwrap());
    yggdrasil_db::apply_pending(&db, &yggdrasil_telephony::TELEPHONY_MIGRATIONS)
        .await
        .unwrap();
}

fn tenant(state: &AppState, slug: &str) -> TenantContext {
    let slug = TenantSlug::parse(slug).unwrap();
    let db = state.mongo.tenant(&slug);
    TenantContext { slug, db }
}

fn signed_cookie(state: &AppState, name: &str, value: String) -> String {
    let response = SignedCookieJar::new(state.key.clone())
        .add(Cookie::new(name.to_string(), value))
        .into_response();
    response
        .headers()
        .get(header::SET_COOKIE)
        .unwrap()
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string()
}

/// Utente di `slug` con un ruolo che ha solo le grant indicate.
async fn user_of(
    state: &AppState,
    slug: &str,
    username: &str,
    grants: Vec<(Module, Level)>,
) -> String {
    let slug = TenantSlug::parse(slug).unwrap();
    let db = state.mongo.tenant(&slug);
    let role = format!("ruolo-{username}");
    db.collection::<Role>("roles")
        .insert_one(Role {
            slug: role.clone(),
            name: role.clone(),
            description: None,
            priority: 10,
            is_system: false,
            grants: grants
                .into_iter()
                .map(|(module, level)| GrantEntry { module, level })
                .collect(),
        })
        .await
        .unwrap();
    let user = yggdrasil_auth::user::create_user(&db, username, username, None, "password123")
        .await
        .unwrap();
    assign_roles(&state.mongo, &slug, &user.user_id, vec![role])
        .await
        .unwrap();
    let session = create_session(
        &db,
        TENANT_SESSIONS_COLLECTION,
        &user.user_id,
        std::time::Duration::from_secs(3600),
    )
    .await
    .unwrap();
    signed_cookie(state, SESSION_COOKIE_NAME, session.token)
}

async fn user_with(state: &AppState, username: &str, grants: Vec<(Module, Level)>) -> String {
    user_of(state, "acme", username, grants).await
}

async fn platform_cookie(state: &AppState) -> String {
    let admin = yggdrasil_auth::platform_admin::create_platform_admin(
        &state.mongo.control(),
        "Amministratore",
        "root",
        None,
        "password123",
    )
    .await
    .unwrap();
    let session = create_session(
        &state.mongo.control(),
        PLATFORM_SESSIONS_COLLECTION,
        &admin.admin_id,
        std::time::Duration::from_secs(3600),
    )
    .await
    .unwrap();
    signed_cookie(state, PLATFORM_SESSION_COOKIE_NAME, session.token)
}

struct Reply {
    status: StatusCode,
    location: Option<String>,
    body: String,
}

impl Reply {
    fn json(&self) -> serde_json::Value {
        serde_json::from_str(&self.body).unwrap_or_else(|error| panic!("{error}: {}", self.body))
    }
}

async fn send(router: &axum::Router, request: axum::http::Request<axum::body::Body>) -> Reply {
    let response = router.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let location = response
        .headers()
        .get(header::LOCATION)
        .map(|value| value.to_str().unwrap().to_string());
    let bytes = axum::body::to_bytes(response.into_body(), 16 * 1024 * 1024)
        .await
        .unwrap();
    Reply {
        status,
        location,
        body: String::from_utf8(bytes.to_vec()).unwrap(),
    }
}

async fn page(router: &axum::Router, uri: &str, cookie: &str) -> Reply {
    send(
        router,
        axum::http::Request::builder()
            .uri(uri)
            .header(header::COOKIE, cookie)
            .header(header::HOST, "pbx.example.it")
            .body(axum::body::Body::empty())
            .unwrap(),
    )
    .await
}

/// Chiamata di una server function come la fa il client WASM.
async fn call(router: &axum::Router, function: &str, body: &str, cookie: &str) -> Reply {
    send(
        router,
        axum::http::Request::builder()
            .method("POST")
            .uri(format!("/api/{function}"))
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
            .header(header::COOKIE, cookie)
            .header(header::HOST, "pbx.example.it")
            .body(axum::body::Body::from(body.to_string()))
            .unwrap(),
    )
    .await
}

fn error_of(reply: &Reply) -> (Option<String>, String) {
    let value = reply.json();
    (
        value["field"].as_str().map(str::to_string),
        value["message"].as_str().unwrap_or_default().to_string(),
    )
}

fn assert_rendered_in_place(html: &str) {
    assert!(!html.contains("<template"), "{html}");
}

fn active_call(name: &str, state: &str, since: i64) -> yggdrasil_ari::ActiveCall {
    let rest = name.split_once('/').map_or(name, |(_, rest)| rest);
    let endpoint = rest.rsplit_once('-').map_or(rest, |(endpoint, _)| endpoint);
    yggdrasil_ari::ActiveCall {
        channel_id: format!("id-{name}"),
        name: name.to_string(),
        endpoint: endpoint.to_string(),
        caller: "100".to_string(),
        connected: "0212345678".to_string(),
        state: state.to_string(),
        since_unix: since,
    }
}

fn now_unix() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64
}

/// Canali di `acme`, di `beta`, di `acme-sud` (lo slug inizia come `acme`
/// ma è un altro tenant), di un tenant sconosciuto e non PJSIP.
fn mixed_calls() -> yggdrasil_ari::ActiveCalls {
    let now = now_unix();
    yggdrasil_ari::ActiveCalls::Known(vec![
        active_call("PJSIP/acme-100-00000001", "Up", now - 75),
        active_call("PJSIP/acme-sede-00000002", "Up", now - 74),
        active_call("PJSIP/beta-200-00000003", "Ringing", now - 10),
        active_call("PJSIP/acme-sud-102-00000004", "Up", now - 5),
        active_call("PJSIP/ignoto-5-00000005", "Up", now - 3),
        active_call("Local/100@from-internal-00000006;1", "Up", now - 2),
    ])
}

async fn add_extension(state: &AppState, slug: &str, number: &str) {
    create_extension(
        state,
        &tenant(state, slug),
        NewExtension {
            number: number.to_string(),
            display_name: format!("Interno {number}"),
            outbound_caller_id: None,
        },
    )
    .await
    .unwrap();
}

fn registration_trunk(name: &str) -> NewTrunk {
    NewTrunk {
        name: name.to_string(),
        display_name: format!("Trunk {name}"),
        host: "sip.example.it".to_string(),
        port: 5060,
        username: Some("utente".to_string()),
        password: Some("segreto".to_string()),
        auth_mode: None,
        caller_id: None,
    }
}

fn ip_trunk(name: &str, host: &str) -> NewTrunk {
    NewTrunk {
        name: name.to_string(),
        display_name: format!("Trunk {name}"),
        host: host.to_string(),
        port: 5060,
        username: None,
        password: None,
        auth_mode: Some(TrunkAuthMode::Ip),
        caller_id: None,
    }
}

async fn add_trunk(state: &AppState, slug: &str, trunk: NewTrunk) {
    create_trunk(state, &tenant(state, slug), trunk)
        .await
        .unwrap();
}

fn channels(reply: &Reply) -> Vec<String> {
    reply.json()["calls"]
        .as_array()
        .unwrap()
        .iter()
        .map(|call| call["channel"].as_str().unwrap().to_string())
        .collect()
}

#[test]
fn the_new_server_functions_are_declared_with_their_access() {
    let tenant = [
        ("/api/active_calls_list", Module::ActiveCalls, Level::Elenco),
        (
            "/api/tenant_dashboard_counts",
            Module::Stato,
            Level::Lettura,
        ),
    ];
    for (path, module, level) in tenant {
        let function = UI_SERVER_FNS
            .iter()
            .find(|function| function.path == path)
            .unwrap_or_else(|| panic!("{path} non dichiarata"));
        let UiAccess::Tenant(required) = function.access else {
            panic!("{path}: {:?}", function.access);
        };
        assert_eq!((required.module, required.level), (module, level), "{path}");
    }
    for path in [
        "/api/platform_active_calls",
        "/api/platform_dashboard_counts",
        "/api/platform_ip_trunks",
        "/api/platform_trunk_approve",
        "/api/platform_trunk_reject",
        "/api/platform_trunk_revoke",
    ] {
        let function = UI_SERVER_FNS
            .iter()
            .find(|function| function.path == path)
            .unwrap_or_else(|| panic!("{path} non dichiarata"));
        assert!(
            matches!(function.access, UiAccess::PlatformSession),
            "{path}: {:?}",
            function.access
        );
    }
}

#[tokio::test]
async fn the_tenant_sees_only_its_own_channels() {
    let fixture = fixture().await;
    let state = &fixture.state;
    fixture.calls.send_replace(mixed_calls());
    add_extension(state, "acme", "100").await;
    add_trunk(state, "acme", registration_trunk("sede")).await;
    let router = ui::router(state.clone());
    let viewer = user_with(
        state,
        "centralino",
        vec![(Module::ActiveCalls, Level::Elenco)],
    )
    .await;

    let reply = call(&router, "active_calls_list", "tenant=acme", &viewer).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.json()["available"], true);
    assert_eq!(
        channels(&reply),
        ["PJSIP/acme-100-00000001", "PJSIP/acme-sede-00000002"]
    );
    let calls = reply.json()["calls"].clone();
    // L'endpoint senza lo slug, con il suo tipo; nessun tenant per il
    // tenant stesso.
    assert_eq!(calls[0]["endpoint"], "100");
    assert_eq!(calls[0]["endpoint_kind"], "Extension");
    assert_eq!(calls[1]["endpoint"], "sede");
    assert_eq!(calls[1]["endpoint_kind"], "Trunk");
    assert!(calls[0]["tenant"].is_null());
    let now = reply.json()["now_unix"].as_i64().unwrap();
    assert!((now - now_unix()).abs() < 5, "{now}");

    // `acme-sud` vede solo il suo canale, `beta` solo il suo.
    let south = user_of(
        state,
        "acme-sud",
        "sud",
        vec![(Module::ActiveCalls, Level::Elenco)],
    )
    .await;
    let reply = call(&router, "active_calls_list", "tenant=acme-sud", &south).await;
    assert_eq!(channels(&reply), ["PJSIP/acme-sud-102-00000004"]);
    let reply = call(&router, "active_calls_list", "tenant=beta", &viewer).await;
    assert_eq!(reply.status, StatusCode::UNAUTHORIZED, "{}", reply.body);

    // La pagina, completa dal server.
    let reply = page(&router, "/acme/admin/calls", &viewer).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let html = &reply.body;
    assert_rendered_in_place(html);
    for expected in [
        ">Chiamate attive</h1>",
        "2 canali attivi",
        "Interno 100",
        "Trunk sede",
        "In conversazione",
        "PJSIP/acme-100-00000001",
        "1:1",
    ] {
        assert!(html.contains(expected), "{expected}: {html}");
    }
    for absent in ["beta-200", "acme-sud-102", "ignoto", "Local/", ">Tenant<"] {
        assert!(!html.contains(absent), "{absent}: {html}");
    }

    // Senza ARI: non disponibile, non "nessuna chiamata".
    fixture
        .calls
        .send_replace(yggdrasil_ari::ActiveCalls::Unavailable);
    let reply = call(&router, "active_calls_list", "tenant=acme", &viewer).await;
    assert_eq!(reply.json()["available"], false);
    assert!(channels(&reply).is_empty());
    let reply = page(&router, "/acme/admin/calls", &viewer).await;
    assert!(
        reply.body.contains("Chiamate attive non disponibili"),
        "{}",
        reply.body
    );
    assert!(!reply.body.contains("Nessuna chiamata in corso"));

    fixture
        .calls
        .send_replace(yggdrasil_ari::ActiveCalls::Known(Vec::new()));
    let reply = page(&router, "/acme/admin/calls", &viewer).await;
    assert!(
        reply.body.contains("Nessuna chiamata in corso"),
        "{}",
        reply.body
    );

    // Senza il permesso: niente dati.
    let other = user_with(state, "altro", vec![(Module::Extensions, Level::Scrittura)]).await;
    let reply = call(&router, "active_calls_list", "tenant=acme", &other).await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN, "{}", reply.body);
}

#[tokio::test]
async fn the_platform_sees_every_channel_with_its_tenant() {
    let fixture = fixture().await;
    let state = &fixture.state;
    fixture.calls.send_replace(mixed_calls());
    let router = ui::router(state.clone());
    let platform = platform_cookie(state).await;

    let reply = call(&router, "platform_active_calls", "", &platform).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let calls = reply.json()["calls"].as_array().unwrap().clone();
    assert_eq!(calls.len(), 6);
    let tenant_of = |channel: &str| {
        calls
            .iter()
            .find(|call| call["channel"] == channel)
            .map(|call| call["tenant"].clone())
            .unwrap()
    };
    assert_eq!(tenant_of("PJSIP/acme-100-00000001"), "acme");
    assert_eq!(tenant_of("PJSIP/beta-200-00000003"), "beta");
    assert_eq!(tenant_of("PJSIP/acme-sud-102-00000004"), "acme-sud");
    assert!(tenant_of("PJSIP/ignoto-5-00000005").is_null());
    assert!(tenant_of("Local/100@from-internal-00000006;1").is_null());

    let reply = page(&router, "/platform/admin/calls", &platform).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let html = &reply.body;
    assert_rendered_in_place(html);
    for expected in [
        ">Chiamate attive</h1>",
        "6 canali attivi",
        ">Tenant<",
        ">acme-sud<",
        ">beta<",
        ">—<",
        "Squilla",
    ] {
        assert!(html.contains(expected), "{expected}: {html}");
    }

    // Un utente di un tenant non è la piattaforma.
    let viewer = user_with(
        state,
        "centralino",
        vec![(Module::ActiveCalls, Level::Elenco)],
    )
    .await;
    let reply = call(&router, "platform_active_calls", "", &viewer).await;
    assert!(reply.status.is_client_error(), "{}", reply.status);
    assert!(!reply.body.contains("beta-200"), "{}", reply.body);
}

#[tokio::test]
async fn the_dashboard_counts_only_the_modules_the_user_can_open() {
    let fixture = fixture().await;
    let state = &fixture.state;
    fixture.calls.send_replace(mixed_calls());
    for number in ["100", "101", "102"] {
        add_extension(state, "acme", number).await;
    }
    add_extension(state, "beta", "200").await;
    add_trunk(state, "acme", registration_trunk("sede")).await;
    add_trunk(state, "acme", ip_trunk("operatore", "203.0.113.10")).await;
    let router = ui::router(state.clone());

    let status_only = user_with(state, "stato", vec![(Module::Stato, Level::Lettura)]).await;
    let reply = call(
        &router,
        "tenant_dashboard_counts",
        "tenant=acme",
        &status_only,
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let counts = reply.json();
    for tile in ["extensions", "queues", "trunks", "routes", "calls"] {
        assert!(counts[tile].is_null(), "{tile}: {counts}");
    }

    let wide = user_with(
        state,
        "ampio",
        vec![
            (Module::Stato, Level::Lettura),
            (Module::Extensions, Level::Elenco),
            (Module::Trunks, Level::Elenco),
            (Module::ActiveCalls, Level::Elenco),
        ],
    )
    .await;
    let reply = call(&router, "tenant_dashboard_counts", "tenant=acme", &wide).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let counts = reply.json();
    assert_eq!(counts["extensions"]["Known"]["total"], 3, "{counts}");
    // ARI assente: la registrazione non si sa.
    assert!(
        counts["extensions"]["Known"]["registered"].is_null(),
        "{counts}"
    );
    assert_eq!(counts["trunks"]["Known"]["total"], 2, "{counts}");
    assert_eq!(counts["trunks"]["Known"]["pending"], 1, "{counts}");
    // Solo i canali di acme (non acme-sud).
    assert_eq!(counts["calls"]["Known"], 2, "{counts}");
    assert!(
        counts["queues"].is_null() && counts["routes"].is_null(),
        "{counts}"
    );

    let reply = page(&router, "/acme/", &wide).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    for expected in [
        "href=\"/acme/admin/extensions\"",
        "href=\"/acme/admin/trunks\"",
        "href=\"/acme/admin/calls\"",
        "1 in attesa di approvazione",
        "Registrazione non disponibile",
    ] {
        assert!(reply.body.contains(expected), "{expected}: {}", reply.body);
    }
    assert!(
        !reply.body.contains("href=\"/acme/admin/queues\""),
        "{}",
        reply.body
    );

    // MongoDB che non legge gli interni e ARI giù: "non disponibile" nei
    // riquadri, la dashboard risponde.
    fixture
        .calls
        .send_replace(yggdrasil_ari::ActiveCalls::Unavailable);
    state
        .mongo
        .tenant(&TenantSlug::parse("acme").unwrap())
        .collection::<mongodb::bson::Document>("extensions")
        .insert_one(mongodb::bson::doc! { "_id": "rotto", "display_name": 42 })
        .await
        .unwrap();
    let reply = call(&router, "tenant_dashboard_counts", "tenant=acme", &wide).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let counts = reply.json();
    assert_eq!(counts["extensions"], "Unavailable", "{counts}");
    assert_eq!(counts["calls"], "Unavailable", "{counts}");
    assert_eq!(counts["trunks"]["Known"]["total"], 2, "{counts}");
    let reply = page(&router, "/acme/", &wide).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert!(reply.body.contains("Non disponibile"), "{}", reply.body);

    // Senza `Stato: Lettura` nessun conteggio.
    let no_status = user_with(state, "senza", vec![(Module::Extensions, Level::Scrittura)]).await;
    let reply = call(
        &router,
        "tenant_dashboard_counts",
        "tenant=acme",
        &no_status,
    )
    .await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN, "{}", reply.body);
}

#[tokio::test]
async fn the_platform_dashboard_counts_requests_and_calls() {
    let fixture = fixture().await;
    let state = &fixture.state;
    fixture.calls.send_replace(mixed_calls());
    add_trunk(state, "acme", ip_trunk("operatore", "203.0.113.10")).await;
    add_trunk(state, "beta", ip_trunk("sede", "203.0.113.20")).await;
    add_trunk(state, "beta", ip_trunk("vecchio", "203.0.113.30")).await;
    platform_trunks::approve(state, "beta", "vecchio")
        .await
        .unwrap();
    let router = ui::router(state.clone());
    let platform = platform_cookie(state).await;

    let reply = call(&router, "platform_dashboard_counts", "", &platform).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let counts = reply.json();
    assert_eq!(counts["ip_trunks"]["Known"]["pending"], 2, "{counts}");
    assert_eq!(counts["ip_trunks"]["Known"]["approved"], 1, "{counts}");
    assert_eq!(counts["calls"]["Known"], 6, "{counts}");

    let reply = page(&router, "/platform/", &platform).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    for expected in [
        "href=\"/platform/admin/trunks\"",
        "Richieste di trunk IP",
        "href=\"/platform/admin/calls\"",
    ] {
        assert!(reply.body.contains(expected), "{expected}: {}", reply.body);
    }
}

#[tokio::test]
async fn the_platform_approves_rejects_and_revokes_ip_trunks() {
    let fixture = fixture().await;
    let state = &fixture.state;
    add_trunk(state, "acme", ip_trunk("operatore", "203.0.113.10")).await;
    add_trunk(state, "acme", ip_trunk("secondo", "203.0.113.11")).await;
    add_trunk(state, "acme", registration_trunk("sede")).await;
    let router = ui::router(state.clone());
    let platform = platform_cookie(state).await;

    let reply = call(&router, "platform_ip_trunks", "", &platform).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let rows = reply.json();
    let rows = rows.as_array().unwrap();
    // Solo i trunk per IP.
    assert_eq!(rows.len(), 2, "{rows:?}");
    assert_eq!(rows[0]["name"], "operatore");
    assert_eq!(rows[0]["approval"], "Pending");
    assert_eq!(rows[0]["display_name"], "Trunk operatore");

    let reply = page(&router, "/platform/admin/trunks", &platform).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let html = &reply.body;
    assert_rendered_in_place(html);
    for expected in [
        ">Trunk IP</h1>",
        "Richieste in attesa",
        "203.0.113.10:5060",
        "Approva",
        "Rifiuta",
        "data-name=\"AlertDialogBody\"",
        "name=\"reason\"",
        "maxlength=\"500\"",
        "Nessun trunk approvato",
    ] {
        assert!(html.contains(expected), "{expected}: {html}");
    }

    // Approvazione con i dati letti: approvato, poi revocabile.
    let reply = call(
        &router,
        "platform_trunk_approve",
        "tenant=acme&name=operatore&host=203.0.113.10&port=5060",
        &platform,
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(
        reply.location.as_deref(),
        Some("/platform/admin/trunks?esito=approvato&tenant=acme&trunk=operatore")
    );
    let trunk =
        yggdrasil_server::services::trunks::get_trunk(state, &tenant(state, "acme"), "operatore")
            .await
            .unwrap();
    assert_eq!(
        trunk.approval,
        Some(yggdrasil_telephony::trunk::TrunkApproval::Approved)
    );
    let reply = page(
        &router,
        "/platform/admin/trunks?esito=approvato&tenant=acme&trunk=operatore",
        &platform,
    )
    .await;
    assert!(
        reply.body.contains("Trunk operatore di acme approvato"),
        "{}",
        reply.body
    );
    assert!(reply.body.contains("Revoca"), "{}", reply.body);

    // Il tenant ha cambiato l'host dopo la lettura: niente approvazione.
    let reply = call(
        &router,
        "platform_trunk_approve",
        "tenant=acme&name=secondo&host=203.0.113.99&port=5060",
        &platform,
    )
    .await;
    assert_eq!(reply.status, StatusCode::CONFLICT, "{}", reply.body);
    assert_eq!(error_of(&reply).1, ui_server::TRUNK_MODIFIED);

    // Rifiuto con motivo: il tenant lo legge nella pagina del trunk.
    let long = "x".repeat(501);
    let reply = call(
        &router,
        "platform_trunk_reject",
        &format!("tenant=acme&name=secondo&host=203.0.113.11&port=5060&reason={long}"),
        &platform,
    )
    .await;
    assert_eq!(
        reply.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{}",
        reply.body
    );
    assert_eq!(
        error_of(&reply),
        (
            Some("reason".to_string()),
            "Il motivo supera i 500 caratteri".to_string()
        )
    );
    let reply = call(
        &router,
        "platform_trunk_reject",
        "tenant=acme&name=secondo&host=203.0.113.11&port=5060&reason=Indirizzo+non+del+provider",
        &platform,
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(
        reply.location.as_deref(),
        Some("/platform/admin/trunks?esito=rifiutato&tenant=acme&trunk=secondo")
    );
    let writer = user_with(state, "scrittore", vec![(Module::Trunks, Level::Lettura)]).await;
    let reply = page(&router, "/acme/admin/trunks/secondo", &writer).await;
    assert!(
        reply.body.contains("Indirizzo non del provider"),
        "{}",
        reply.body
    );
    let reply = page(&router, "/platform/admin/trunks", &platform).await;
    assert!(
        reply.body.contains("Indirizzo non del provider"),
        "{}",
        reply.body
    );
    assert!(reply.body.contains("Rifiutati"), "{}", reply.body);

    // Revoca: solo di un trunk approvato.
    let reply = call(
        &router,
        "platform_trunk_revoke",
        "tenant=acme&name=secondo&host=203.0.113.11&port=5060&reason=",
        &platform,
    )
    .await;
    assert_eq!(
        reply.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{}",
        reply.body
    );
    assert_eq!(error_of(&reply).1, ui_server::APPROVAL_STATE);
    let reply = call(
        &router,
        "platform_trunk_revoke",
        "tenant=acme&name=operatore&host=203.0.113.10&port=5060&reason=Contratto+scaduto",
        &platform,
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(
        reply.location.as_deref(),
        Some("/platform/admin/trunks?esito=revocato&tenant=acme&trunk=operatore")
    );
    let trunk =
        yggdrasil_server::services::trunks::get_trunk(state, &tenant(state, "acme"), "operatore")
            .await
            .unwrap();
    assert_eq!(
        trunk.approval,
        Some(yggdrasil_telephony::trunk::TrunkApproval::Rejected)
    );
    assert_eq!(trunk.rejection_reason.as_deref(), Some("Contratto scaduto"));

    // Trunk inesistente o con registrazione: non è un trunk IP.
    let reply = call(
        &router,
        "platform_trunk_approve",
        "tenant=acme&name=sede&host=sip.example.it&port=5060",
        &platform,
    )
    .await;
    assert_eq!(reply.status, StatusCode::NOT_FOUND, "{}", reply.body);

    // Un utente del tenant non approva.
    let admin = user_with(state, "admin", vec![(Module::Trunks, Level::Scrittura)]).await;
    let reply = call(
        &router,
        "platform_trunk_approve",
        "tenant=acme&name=secondo&host=203.0.113.11&port=5060",
        &admin,
    )
    .await;
    assert!(reply.status.is_client_error(), "{}", reply.status);
}

#[tokio::test]
async fn a_held_host_names_the_holders_only_to_the_platform() {
    let fixture = fixture().await;
    let state = &fixture.state;
    add_trunk(state, "beta", ip_trunk("trunk_beta", "203.0.113.10")).await;
    platform_trunks::approve(state, "beta", "trunk_beta")
        .await
        .unwrap();
    add_trunk(state, "acme", ip_trunk("operatore", "203.0.113.10")).await;
    let router = ui::router(state.clone());
    let platform = platform_cookie(state).await;

    // L'elenco mostra già il conflitto della richiesta.
    let reply = call(&router, "platform_ip_trunks", "", &platform).await;
    let rows = reply.json();
    let pending = rows
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["name"] == "operatore")
        .unwrap()
        .clone();
    assert_eq!(pending["holders"], serde_json::json!(["beta/trunk_beta"]));
    let reply = page(&router, "/platform/admin/trunks", &platform).await;
    assert!(reply.body.contains("beta/trunk_beta"), "{}", reply.body);

    let reply = call(
        &router,
        "platform_trunk_approve",
        "tenant=acme&name=operatore&host=203.0.113.10&port=5060",
        &platform,
    )
    .await;
    assert_eq!(reply.status, StatusCode::CONFLICT, "{}", reply.body);
    assert_eq!(
        error_of(&reply),
        (
            Some("host".to_string()),
            "L'host è già usato dai trunk: beta/trunk_beta".to_string()
        )
    );

    // Il tenant non vede chi occupa l'host.
    let reader = user_with(state, "lettore", vec![(Module::Trunks, Level::Lettura)]).await;
    let reply = page(&router, "/acme/admin/trunks/operatore", &reader).await;
    assert!(!reply.body.contains("trunk_beta"), "{}", reply.body);
    assert!(!reply.body.contains("beta/"), "{}", reply.body);
}

/// Utente di `acme` con i ruoli del seed indicati; il cookie della sua
/// sessione.
async fn seed_user(state: &AppState, username: &str, roles: Vec<String>) -> String {
    let slug = TenantSlug::parse("acme").unwrap();
    let db = state.mongo.tenant(&slug);
    yggdrasil_db::apply_pending(&db, &yggdrasil_acl::SEED_MIGRATIONS)
        .await
        .unwrap();
    let user = yggdrasil_auth::user::create_user(&db, username, username, None, "password123")
        .await
        .unwrap();
    assign_roles(&state.mongo, &slug, &user.user_id, roles)
        .await
        .unwrap();
    let session = create_session(
        &db,
        TENANT_SESSIONS_COLLECTION,
        &user.user_id,
        std::time::Duration::from_secs(3600),
    )
    .await
    .unwrap();
    signed_cookie(state, SESSION_COOKIE_NAME, session.token)
}

/// Censura della spec della Fase 4, pezzo 2, §11.4: senza `PersonalData:
/// Lettura` i numeri esterni del canale escono mascherati come nello
/// storico; gli interni restano.
#[tokio::test]
async fn active_calls_masked_without_personal_data() {
    use yggdrasil_telephony::cdr::number::{mask_number, normalize};

    let fixture = fixture().await;
    let state = &fixture.state;
    let mut external = active_call("PJSIP/acme-sede-00000002", "Up", now_unix() - 30);
    external.caller = "+393331234567".to_string();
    external.connected = "101".to_string();
    let internal = active_call("PJSIP/acme-100-00000001", "Up", now_unix() - 60);
    fixture
        .calls
        .send_replace(yggdrasil_ari::ActiveCalls::Known(vec![internal, external]));
    let router = ui::router(state.clone());
    let admin = seed_user(state, "amministratore", vec!["tenant-admin".to_string()]).await;
    let reader = user_with(
        state,
        "garante",
        vec![
            (Module::ActiveCalls, Level::Elenco),
            (Module::PersonalData, Level::Lettura),
        ],
    )
    .await;
    let masked = |raw: &str| mask_number(&normalize(raw, "IT"));

    let reply = call(&router, "active_calls_list", "tenant=acme", &admin).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let calls = reply.json()["calls"].clone();
    assert_eq!(calls[0]["caller"], "100");
    assert_eq!(calls[0]["connected"], masked("0212345678"));
    assert_eq!(calls[1]["caller"], masked("+393331234567"));
    assert_eq!(calls[1]["connected"], "101");
    for full in ["3331234567", "0212345678"] {
        assert!(!reply.body.contains(full), "{full}: {}", reply.body);
    }
    let html = page(&router, "/acme/admin/calls", &admin).await.body;
    assert!(!html.contains("3331234567"), "{html}");

    let reply = call(&router, "active_calls_list", "tenant=acme", &reader).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let calls = reply.json()["calls"].clone();
    assert_eq!(calls[0]["connected"], "0212345678");
    assert_eq!(calls[1]["caller"], "+393331234567");

    // La piattaforma vede i numeri completi.
    let platform = platform_cookie(state).await;
    let reply = call(&router, "platform_active_calls", "", &platform).await;
    assert!(reply.body.contains("+393331234567"), "{}", reply.body);
}
