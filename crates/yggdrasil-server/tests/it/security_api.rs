//! Servizi e REST della sicurezza di piattaforma (`/platform/security/...`):
//! reti, accesso per servizio, blocchi, eventi, impostazioni e controllo,
//! con audit di piattaforma e controllo anti-chiusura fuori. Con MongoDB: uno
//! alla volta, sotto `flock`.

use crate::common;

use axum::Router;
use axum::http::{Method, StatusCode, header};
use serde_json::{Value, json};
use std::net::IpAddr;
use std::sync::Arc;
use tower::ServiceExt;
use yggdrasil_acl::{GrantEntry, Level, Module, Role, assign_roles};
use yggdrasil_db::{TenantDocument, TenantSlug, TenantStatus};
use yggdrasil_server::platform_auth::PLATFORM_SESSION_COOKIE_NAME;
use yggdrasil_server::security::{Observation, apply_ban};
use yggdrasil_server::services::platform_audit;
use yggdrasil_server::services::security::{
    self as service, BAN_TRUSTED_REFUSED, PlatformCtx, lockout_message,
};
use yggdrasil_server::{AppState, ClientAddr};
use yggdrasil_telephony::security::{
    Access, BanRule, BanScope, Cidr, NetworkEntry, Service, ServiceAccess, Zone,
};

const OWN_IP: &str = "198.51.100.7";

fn ip(text: &str) -> IpAddr {
    text.parse().unwrap()
}

struct Fixture {
    _mongo: common::TestMongo,
    state: AppState,
    router: Router,
    cookie: String,
    admin_id: String,
    _dir: tempfile::TempDir,
}

fn cookie_header(state: &AppState, name: &str, token: String) -> String {
    let jar = axum_extra::extract::cookie::SignedCookieJar::new(state.key.clone()).add(
        axum_extra::extract::cookie::Cookie::new(name.to_string(), token),
    );
    use axum::response::IntoResponse;
    jar.into_response()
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

async fn fixture() -> Fixture {
    let mongo = common::start().await;
    let ctx = yggdrasil_db::MongoContext::connect(&mongo.uri)
        .await
        .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let state = AppState {
        contacts_lookup: Default::default(),
        mongo: Arc::new(ctx),
        key: common::test_cookie_key(),
        shutdown: tokio_util::sync::CancellationToken::new(),
        asterisk_reload: Arc::new(tokio::sync::Notify::new()),
        asterisk_status: yggdrasil_asterisk_supervisor::status_channel().1,
        active_calls: tokio::sync::watch::channel(yggdrasil_ari::ActiveCalls::Unavailable).1,
        ari: None,
        hotdesk: Default::default(),
        services: Default::default(),
        security: Default::default(),
        backup: Default::default(),
        asterisk_config_dir: dir.path().to_path_buf(),
        asterisk_data_dir: dir.path().to_path_buf(),
        asterisk_control: yggdrasil_asterisk_supervisor::control_channel().0,
        sip_tls: Default::default(),
        provisioning: Default::default(),
        tftp: Default::default(),
    };
    let control = state.mongo.control();
    let admin = yggdrasil_auth::platform_admin::create_platform_admin(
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
    let cookie = cookie_header(&state, PLATFORM_SESSION_COOKIE_NAME, session.token);
    // Il client è `x-test-ip`, come lo metterebbe lo strato di `ClientAddr`.
    let router =
        yggdrasil_server::security::rest::router(state.clone()).layer(axum::middleware::from_fn(
            |mut request: axum::extract::Request, next: axum::middleware::Next| async move {
                let client = request
                    .headers()
                    .get("x-test-ip")
                    .and_then(|value| value.to_str().ok())
                    .and_then(|value| value.parse::<IpAddr>().ok());
                if let Some(client) = client {
                    request.extensions_mut().insert(ClientAddr(client));
                }
                next.run(request).await
            },
        ));
    Fixture {
        _mongo: mongo,
        state,
        router,
        cookie,
        admin_id: admin.admin_id,
        _dir: dir,
    }
}

async fn call(
    fx: &Fixture,
    method: Method,
    uri: &str,
    cookie: Option<&str>,
    body: Option<Value>,
) -> (StatusCode, String) {
    let mut request = axum::http::Request::builder()
        .method(method)
        .uri(uri)
        .header("x-test-ip", OWN_IP);
    if let Some(cookie) = cookie {
        request = request.header(header::COOKIE, cookie);
    }
    let request = match body {
        Some(body) => request
            .header(header::CONTENT_TYPE, "application/json")
            .body(axum::body::Body::from(body.to_string())),
        None => request.body(axum::body::Body::empty()),
    }
    .unwrap();
    let response = fx.router.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    (status, String::from_utf8_lossy(&bytes).to_string())
}

async fn send(
    fx: &Fixture,
    method: Method,
    uri: &str,
    body: Option<Value>,
) -> (StatusCode, String) {
    let cookie = fx.cookie.clone();
    call(fx, method, uri, Some(&cookie), body).await
}

fn json_of(text: &str) -> Value {
    serde_json::from_str(text).unwrap_or(Value::Null)
}

async fn audit(fx: &Fixture) -> Vec<platform_audit::PlatformAuditEntry> {
    platform_audit::list(&fx.state.mongo.control())
        .await
        .unwrap()
}

fn ctx(fx: &Fixture, client: Option<&str>) -> PlatformCtx {
    PlatformCtx {
        admin: yggdrasil_server::platform_auth::PlatformAdminId(fx.admin_id.clone()),
        ip: client.map(ip),
    }
}

fn entry(network: &str, zone: Zone) -> NetworkEntry {
    NetworkEntry {
        network: Cidr::parse(network).unwrap(),
        zone,
        note: None,
    }
}

const ALL_ROUTES: [(&str, &str); 6] = [
    ("GET", "/platform/security/networks"),
    ("GET", "/platform/security/access"),
    ("GET", "/platform/security/bans"),
    ("GET", "/platform/security/events"),
    ("GET", "/platform/security/settings"),
    ("GET", "/platform/security/check"),
];

// ------------------------------------------------------ autenticazione ----

#[tokio::test]
async fn security_routes_need_a_platform_session() {
    let fx = fixture().await;
    for (method, uri) in ALL_ROUTES {
        let (status, _) = call(&fx, method.parse().unwrap(), uri, None, None).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{uri}");
    }
    for (method, uri) in [
        ("POST", "/platform/security/networks"),
        ("POST", "/platform/security/bans"),
        ("PUT", "/platform/security/access"),
        ("PUT", "/platform/security/settings"),
    ] {
        let (status, _) = call(&fx, method.parse().unwrap(), uri, None, Some(json!({}))).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{method} {uri}");
    }
    let (status, _) = call(
        &fx,
        Method::DELETE,
        "/platform/security/networks/10.0.0.0%2F8",
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn tenant_session_gets_401() {
    let fx = fixture().await;
    let state = &fx.state;
    state
        .mongo
        .control()
        .collection::<TenantDocument>("tenants")
        .insert_one(TenantDocument {
            slug: "acme".to_string(),
            display_name: "acme".to_string(),
            status: TenantStatus::Active,
            created_at: mongodb::bson::DateTime::now(),
        })
        .await
        .unwrap();
    let slug = TenantSlug::parse("acme").unwrap();
    let db = state.mongo.tenant(&slug);
    db.collection::<Role>("roles")
        .insert_one(Role {
            slug: "test-role".to_string(),
            name: "Test Role".to_string(),
            description: None,
            priority: 10,
            is_system: false,
            grants: vec![GrantEntry {
                module: Module::Extensions,
                level: Level::Scrittura,
            }],
        })
        .await
        .unwrap();
    assign_roles(&state.mongo, &slug, "user-1", vec!["test-role".to_string()])
        .await
        .unwrap();
    let session = yggdrasil_auth::session::create_session(
        &db,
        yggdrasil_auth::session::TENANT_SESSIONS_COLLECTION,
        "user-1",
        std::time::Duration::from_secs(3600),
    )
    .await
    .unwrap();
    let cookie = cookie_header(
        state,
        yggdrasil_server::auth::SESSION_COOKIE_NAME,
        session.token,
    );
    for (method, uri) in ALL_ROUTES {
        let (status, _) = call(&fx, method.parse().unwrap(), uri, Some(&cookie), None).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{uri}");
    }
}

// --------------------------------------------------------------- reti ----

#[tokio::test]
async fn add_and_remove_network_are_audited_with_ip() {
    let fx = fixture().await;
    let (status, body) = send(
        &fx,
        Method::POST,
        "/platform/security/networks",
        Some(json!({"network": "203.0.113.0/24", "zone": "fidata", "note": "ufficio"})),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");

    let (status, body) = send(&fx, Method::GET, "/platform/security/networks", None).await;
    assert_eq!(status, StatusCode::OK);
    let listed = json_of(&body);
    assert_eq!(listed["entries"][0]["network"], "203.0.113.0/24");
    assert_eq!(listed["entries"][0]["zone"], "fidata");
    assert_eq!(listed["entries"][0]["note"], "ufficio");
    // L'istantanea del firewall segue subito.
    assert_eq!(fx.state.security.snapshot().networks.len(), 1);

    let (status, body) = send(
        &fx,
        Method::DELETE,
        "/platform/security/networks/203.0.113.0%2F24",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    assert!(fx.state.security.snapshot().networks.is_empty());

    let (status, _) = send(
        &fx,
        Method::DELETE,
        "/platform/security/networks/203.0.113.0%2F24",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let entries = audit(&fx).await;
    let actions: Vec<_> = entries
        .iter()
        .map(|e| (e.action.as_str(), e.subject.as_str()))
        .collect();
    assert_eq!(
        actions,
        [
            ("security.network.add", "203.0.113.0/24"),
            ("security.network.remove", "203.0.113.0/24"),
        ]
    );
    for entry in &entries {
        assert_eq!(entry.user, fx.admin_id);
        assert_eq!(entry.ip.as_deref(), Some(OWN_IP));
    }
}

#[tokio::test]
async fn duplicate_network_is_422() {
    let fx = fixture().await;
    let body = json!({"network": "203.0.113.0/24", "zone": "fidata"});
    let (status, _) = send(
        &fx,
        Method::POST,
        "/platform/security/networks",
        Some(body.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let (status, _) = send(&fx, Method::POST, "/platform/security/networks", Some(body)).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    // Anche una rete scritta male.
    let (status, _) = send(
        &fx,
        Method::POST,
        "/platform/security/networks",
        Some(json!({"network": "non-una-rete", "zone": "fidata"})),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(audit(&fx).await.len(), 1);
}

#[tokio::test]
async fn implicit_zones_are_listed_read_only_with_reason() {
    let fx = fixture().await;
    fx.state
        .security
        .update_runtime(|runtime| runtime.trunk_ips = vec![ip("203.0.113.50")]);
    let (status, body) = send(&fx, Method::GET, "/platform/security/networks", None).await;
    assert_eq!(status, StatusCode::OK);
    let implicit = json_of(&body)["implicit"].as_array().unwrap().clone();
    let find = |network: &str| {
        implicit
            .iter()
            .find(|row| row["network"] == network)
            .unwrap_or_else(|| panic!("{network} non elencata: {implicit:?}"))
            .clone()
    };
    for network in ["127.0.0.0/8", "::1/128", "203.0.113.50/32"] {
        let reason = find(network)["reason"].as_str().unwrap().to_string();
        assert!(!reason.is_empty(), "{network}");
    }
    assert_ne!(
        find("127.0.0.0/8")["reason"],
        find("203.0.113.50/32")["reason"]
    );
    // Sola lettura: nessuna rotta le toglie.
    let (status, _) = send(
        &fx,
        Method::DELETE,
        "/platform/security/networks/127.0.0.0%2F8",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

// ------------------------------------------------- anti-chiusura fuori ----

#[tokio::test]
async fn trusted_only_platform_without_own_network_is_refused_with_the_message() {
    let fx = fixture().await;
    let solo = json!({"sip": "tutti", "web_tenant": "tutti", "web_piattaforma": "solo_fidate"});
    let (status, body) = send(
        &fx,
        Method::PUT,
        "/platform/security/access",
        Some(solo.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(body, lockout_message(OWN_IP));
    assert!(body.starts_with("questa modifica bloccherebbe il tuo accesso da 198.51.100.7;"));
    assert!(body.ends_with("aggiungi prima la tua rete alle fidate"));
    assert!(audit(&fx).await.is_empty());
    let (_, current) = send(&fx, Method::GET, "/platform/security/access", None).await;
    assert_eq!(json_of(&current)["web_piattaforma"], "tutti");

    // Con la propria rete fra le fidate il salvataggio passa.
    let (status, _) = send(
        &fx,
        Method::POST,
        "/platform/security/networks",
        Some(json!({"network": "198.51.100.0/24", "zone": "fidata"})),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let (status, body) = send(&fx, Method::PUT, "/platform/security/access", Some(solo)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(json_of(&body)["web_piattaforma"], "solo_fidate");
    let entries = audit(&fx).await;
    let last = entries.last().unwrap();
    assert_eq!(last.action, "security.access.set");
    assert_eq!(last.subject, "web_piattaforma");
}

/// Un `PUT /access` senza `provisioning` (script scritti prima della Fase 3)
/// tiene il valore salvato e non riapre il servizio a «tutti».
#[tokio::test]
async fn access_put_without_provisioning_keeps_the_saved_value() {
    let fx = fixture().await;
    let all = json!({
        "sip": "tutti",
        "web_tenant": "tutti",
        "web_piattaforma": "tutti",
        "provisioning": "solo_fidate",
    });
    let (status, body) = send(&fx, Method::PUT, "/platform/security/access", Some(all)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(json_of(&body)["provisioning"], "solo_fidate");

    let old_script =
        json!({"sip": "solo_fidate", "web_tenant": "tutti", "web_piattaforma": "tutti"});
    let (status, body) = send(
        &fx,
        Method::PUT,
        "/platform/security/access",
        Some(old_script),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(json_of(&body)["sip"], "solo_fidate");
    assert_eq!(json_of(&body)["provisioning"], "solo_fidate");
    let (_, current) = send(&fx, Method::GET, "/platform/security/access", None).await;
    assert_eq!(json_of(&current)["provisioning"], "solo_fidate");

    // Esplicito, si cambia come gli altri.
    let reopen = json!({
        "sip": "tutti",
        "web_tenant": "tutti",
        "web_piattaforma": "tutti",
        "provisioning": "tutti",
    });
    let (status, body) = send(&fx, Method::PUT, "/platform/security/access", Some(reopen)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(json_of(&body)["provisioning"], "tutti");
}

#[tokio::test]
async fn adding_a_blocked_network_with_own_ip_is_refused() {
    let fx = fixture().await;
    let (status, body) = send(
        &fx,
        Method::POST,
        "/platform/security/networks",
        Some(json!({"network": "198.51.100.0/24", "zone": "bloccata"})),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(body, lockout_message(OWN_IP));
    assert!(fx.state.security.snapshot().networks.is_empty());
    assert!(audit(&fx).await.is_empty());
    // Una rete bloccata che non contiene l'IP passa.
    let (status, _) = send(
        &fx,
        Method::POST,
        "/platform/security/networks",
        Some(json!({"network": "192.0.2.0/24", "zone": "bloccata"})),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
}

#[tokio::test]
async fn removing_the_trusted_network_in_use_is_refused() {
    let fx = fixture().await;
    send(
        &fx,
        Method::POST,
        "/platform/security/networks",
        Some(json!({"network": "198.51.100.0/24", "zone": "fidata"})),
    )
    .await;
    let (status, _) = send(
        &fx,
        Method::PUT,
        "/platform/security/access",
        Some(json!({"sip": "tutti", "web_tenant": "tutti", "web_piattaforma": "solo_fidate"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, body) = send(
        &fx,
        Method::DELETE,
        "/platform/security/networks/198.51.100.0%2F24",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(body, lockout_message(OWN_IP));
    assert_eq!(fx.state.security.snapshot().networks.len(), 1);
}

#[tokio::test]
async fn manual_ban_of_own_ip_is_refused() {
    let fx = fixture().await;
    let (status, body) = send(
        &fx,
        Method::POST,
        "/platform/security/bans",
        Some(json!({"ip": OWN_IP, "duration_s": 3600})),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(body, lockout_message(OWN_IP));
    assert!(fx.state.security.snapshot().web_bans.is_empty());
    assert!(audit(&fx).await.is_empty());
    // Un blocco solo SIP del proprio IP non chiude fuori dal pannello.
    let (status, _) = send(
        &fx,
        Method::POST,
        "/platform/security/bans",
        Some(json!({"ip": OWN_IP, "duration_s": 3600, "scope": "sip"})),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
}

#[tokio::test]
async fn tui_has_no_lockout_check() {
    let fx = fixture().await;
    let tui = ctx(&fx, None);
    let access = ServiceAccess {
        web_platform: Access::TrustedOnly,
        ..ServiceAccess::default()
    };
    service::set_access(&fx.state, &tui, access).await.unwrap();
    assert!(
        fx.state
            .security
            .snapshot()
            .is_trusted_only(Service::WebPlatform)
    );
    service::add_network(&fx.state, &tui, entry("198.51.100.0/24", Zone::Blocked))
        .await
        .unwrap();
    let ban = service::add_ban(&fx.state, &tui, OWN_IP, 3600, BanScope::All)
        .await
        .unwrap();
    assert_eq!(ban.ip, OWN_IP);
    // Registrato senza IP.
    let entries = audit(&fx).await;
    assert_eq!(entries.len(), 3);
    assert!(entries.iter().all(|e| e.ip.is_none()));
}

// ------------------------------------------------------------ blocchi ----

#[tokio::test]
async fn manual_ban_of_trusted_ip_is_refused() {
    let fx = fixture().await;
    send(
        &fx,
        Method::POST,
        "/platform/security/networks",
        Some(json!({"network": "192.0.2.0/24", "zone": "fidata"})),
    )
    .await;
    let (status, body) = send(
        &fx,
        Method::POST,
        "/platform/security/bans",
        Some(json!({"ip": "192.0.2.9", "duration_s": 3600})),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(body, BAN_TRUSTED_REFUSED);
    let (status, _) = send(
        &fx,
        Method::POST,
        "/platform/security/bans",
        Some(json!({"ip": "non-un-ip", "duration_s": 3600})),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let (status, _) = send(
        &fx,
        Method::POST,
        "/platform/security/bans",
        Some(json!({"ip": "203.0.113.9", "duration_s": 59})),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let (status, _) = send(
        &fx,
        Method::POST,
        "/platform/security/bans",
        Some(json!({"ip": "203.0.113.9", "duration_s": 2_592_001})),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(audit(&fx).await.len(), 1);
}

#[tokio::test]
async fn manual_ban_defaults_to_all_scopes_and_is_audited() {
    let fx = fixture().await;
    let (status, body) = send(
        &fx,
        Method::POST,
        "/platform/security/bans",
        Some(json!({"ip": "203.0.113.9", "duration_s": 600})),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let created = json_of(&body);
    assert_eq!(created["scope"], "tutti");
    assert_eq!(created["rule"], "manuale");
    assert_eq!(created["ip"], "203.0.113.9");
    assert_eq!(created["by"], fx.admin_id);
    assert_eq!(
        created["end"].as_i64().unwrap() - created["start"].as_i64().unwrap(),
        600
    );
    assert!(
        fx.state
            .security
            .snapshot()
            .web_bans
            .contains(&ip("203.0.113.9"))
    );

    let (_, body) = send(&fx, Method::GET, "/platform/security/bans", None).await;
    let active = json_of(&body);
    assert_eq!(active.as_array().unwrap().len(), 1);
    assert_eq!(active[0]["id"], created["id"]);

    let entries = audit(&fx).await;
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].action, "security.ban.add");
    assert_eq!(entries[0].subject, "203.0.113.9");
    assert_eq!(entries[0].ip.as_deref(), Some(OWN_IP));
}

#[tokio::test]
async fn unban_reopens_http_at_once() {
    let fx = fixture().await;
    let (_, body) = send(
        &fx,
        Method::POST,
        "/platform/security/bans",
        Some(json!({"ip": "203.0.113.9", "duration_s": 3600, "scope": "web"})),
    )
    .await;
    let id = json_of(&body)["id"].as_str().unwrap().to_string();
    assert!(
        !fx.state
            .security
            .snapshot()
            .web_admitted(ip("203.0.113.9"), Service::WebTenant)
    );

    let (status, _) = send(
        &fx,
        Method::DELETE,
        &format!("/platform/security/bans/{id}"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert!(
        fx.state
            .security
            .snapshot()
            .web_admitted(ip("203.0.113.9"), Service::WebTenant)
    );
    // Non più fra gli attivi, ma nello storico.
    let (_, body) = send(&fx, Method::GET, "/platform/security/bans", None).await;
    assert!(json_of(&body).as_array().unwrap().is_empty());
    let (_, body) = send(
        &fx,
        Method::GET,
        "/platform/security/bans?history=true",
        None,
    )
    .await;
    assert_eq!(json_of(&body).as_array().unwrap().len(), 1);

    let (status, _) = send(
        &fx,
        Method::DELETE,
        &format!("/platform/security/bans/{id}"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = send(
        &fx,
        Method::DELETE,
        "/platform/security/bans/non-un-id",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let entries = audit(&fx).await;
    assert_eq!(entries.last().unwrap().action, "security.ban.remove");
    assert_eq!(entries.last().unwrap().subject, "203.0.113.9");
}

#[tokio::test]
async fn automatic_bans_are_not_audited() {
    let fx = fixture().await;
    let ban = apply_ban(
        &fx.state,
        ip("203.0.113.77"),
        BanRule::WebLogin,
        BanScope::Web,
        None,
        None,
        mongodb::bson::DateTime::now(),
    )
    .await
    .unwrap();
    assert!(ban.is_some());
    assert!(audit(&fx).await.is_empty());
}

// ---------------------------------------------------- impostazioni ----

#[tokio::test]
async fn settings_out_of_range_are_422() {
    let fx = fixture().await;
    let (status, body) = send(&fx, Method::GET, "/platform/security/settings", None).await;
    assert_eq!(status, StatusCode::OK);
    let current = json_of(&body);
    assert_eq!(current["sip_password"]["threshold"], 5);
    assert_eq!(current["ban_base_s"], 3600);
    assert!(current.get("networks").is_none());
    assert!(current.get("access").is_none());

    for (path, value) in [
        (
            "sip_password",
            json!({"enabled": true, "threshold": 0, "window_min": 10}),
        ),
        (
            "sip_scan",
            json!({"enabled": true, "threshold": 3, "window_min": 1441}),
        ),
        (
            "web_login",
            json!({"enabled": true, "threshold": 1001, "window_min": 10}),
        ),
    ] {
        let mut bad = current.clone();
        bad[path] = value;
        let (status, _) = send(&fx, Method::PUT, "/platform/security/settings", Some(bad)).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{path}");
    }
    for (field, value) in [
        ("ban_base_s", 59),
        ("ban_max_s", 3599),
        ("recidive_s", 2_592_001),
    ] {
        let mut bad = current.clone();
        bad[field] = json!(value);
        let (status, _) = send(&fx, Method::PUT, "/platform/security/settings", Some(bad)).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{field}");
    }
    assert!(audit(&fx).await.is_empty());
}

#[tokio::test]
async fn settings_change_is_audited_without_values_in_subject() {
    let fx = fixture().await;
    send(
        &fx,
        Method::POST,
        "/platform/security/networks",
        Some(json!({"network": "203.0.113.0/24", "zone": "fidata"})),
    )
    .await;
    let (_, body) = send(&fx, Method::GET, "/platform/security/settings", None).await;
    let mut changed = json_of(&body);
    changed["sip_password"]["threshold"] = json!(8);
    changed["ban_base_s"] = json!(7200);
    let (status, body) = send(
        &fx,
        Method::PUT,
        "/platform/security/settings",
        Some(changed),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(json_of(&body)["sip_password"]["threshold"], 8);
    // Le impostazioni non toccano reti e accesso.
    assert_eq!(fx.state.security.snapshot().networks.len(), 1);
    assert_eq!(
        fx.state.security.snapshot().settings.sip_password.threshold,
        8
    );

    let entries = audit(&fx).await;
    let last = entries.last().unwrap();
    assert_eq!(last.action, "security.settings.set");
    assert_eq!(last.subject, "regole");
    assert_eq!(last.ip.as_deref(), Some(OWN_IP));
}

// ------------------------------------------------- eventi e controllo ----

#[tokio::test]
async fn events_endpoint_has_no_account_ids() {
    let fx = fixture().await;
    yggdrasil_server::security::runner::handle_observation(
        &fx.state,
        Observation::Sip(yggdrasil_server::security::SecEvent {
            kind: yggdrasil_server::security::SecEventKind::BadPassword,
            ip: ip("203.0.113.30"),
            account_hash: 424242,
        }),
    )
    .await;
    let (status, body) = send(&fx, Method::GET, "/platform/security/events", None).await;
    assert_eq!(status, StatusCode::OK);
    let rows = json_of(&body);
    let rows = rows.as_array().unwrap();
    assert_eq!(rows.len(), 1);
    let mut keys: Vec<_> = rows[0].as_object().unwrap().keys().cloned().collect();
    keys.sort();
    assert_eq!(keys, ["at", "detail", "ip", "outcome", "rule", "source"]);
    assert!(rows[0]["detail"].is_null());
    assert_eq!(rows[0]["ip"], "203.0.113.30");
    assert_eq!(rows[0]["source"], "sip");
    assert_eq!(rows[0]["rule"], "sip_password");
    assert!(!body.contains("424242"));
    assert!(!body.to_lowercase().contains("account"));
}

#[tokio::test]
async fn events_have_detail() {
    let fx = fixture().await;
    yggdrasil_server::security::runner::report_prov_scan(
        &fx.state,
        ip("203.0.113.31"),
        yggdrasil_server::security::ProvScanNote::UnknownMacs {
            tenant: "acme".into(),
        },
    )
    .await;
    let (status, body) = send(&fx, Method::GET, "/platform/security/events", None).await;
    assert_eq!(status, StatusCode::OK);
    let rows = json_of(&body);
    assert_eq!(rows[0]["source"], "provisioning");
    assert_eq!(rows[0]["rule"], "prov_scan");
    assert_eq!(rows[0]["detail"], "tenant acme");
}

#[tokio::test]
async fn settings_round_trip_includes_prov_scan() {
    let fx = fixture().await;
    let (_, body) = send(&fx, Method::GET, "/platform/security/settings", None).await;
    let mut changed = json_of(&body);
    assert_eq!(changed["prov_scan"]["threshold"], 10);
    assert_eq!(changed["prov_scan"]["enabled"], true);
    changed["prov_scan"]["threshold"] = json!(4);
    changed["prov_scan"]["enabled"] = json!(false);
    let (status, body) = send(
        &fx,
        Method::PUT,
        "/platform/security/settings",
        Some(changed),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(json_of(&body)["prov_scan"]["threshold"], 4);
    let saved = fx.state.security.snapshot().settings.prov_scan;
    assert!(!saved.enabled);
    assert_eq!(saved.threshold, 4);
}

/// Un PUT senza `prov_scan` (client scritto prima della regola) tiene il
/// valore salvato, come le pagine e la TUI.
#[tokio::test]
async fn settings_put_without_prov_scan_keeps_the_saved_rule() {
    let fx = fixture().await;
    let (_, body) = send(&fx, Method::GET, "/platform/security/settings", None).await;
    let mut changed = json_of(&body);
    changed["prov_scan"]["threshold"] = json!(4);
    let (status, _) = send(
        &fx,
        Method::PUT,
        "/platform/security/settings",
        Some(changed.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    changed.as_object_mut().unwrap().remove("prov_scan");
    changed["web_login"]["threshold"] = json!(7);
    let (status, body) = send(
        &fx,
        Method::PUT,
        "/platform/security/settings",
        Some(changed),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(json_of(&body)["prov_scan"]["threshold"], 4);
    assert_eq!(json_of(&body)["web_login"]["threshold"], 7);
    assert_eq!(fx.state.security.snapshot().settings.prov_scan.threshold, 4);
}

#[tokio::test]
async fn check_endpoint_returns_the_list() {
    let fx = fixture().await;
    let logs = tempfile::tempdir().unwrap();
    let config = test_config(logs.path());
    yggdrasil_server::security::check::set_config(config);
    let (status, body) = send(&fx, Method::GET, "/platform/security/check", None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let list = json_of(&body);
    let list = list.as_array().unwrap();
    assert!(list.len() >= 12, "{list:?}");
    for row in list {
        assert!(row["id"].is_number());
        assert!(["ok", "avviso", "errore"].contains(&row["level"].as_str().unwrap()));
        assert!(!row["title"].as_str().unwrap().is_empty());
        assert!(row["remedy"].is_string());
    }
    let ids: Vec<u64> = list.iter().map(|r| r["id"].as_u64().unwrap()).collect();
    assert_eq!(&ids[..10], [1, 2, 3, 4, 5, 6, 7, 8, 9, 10]);
}

fn test_config(logs: &std::path::Path) -> yggdrasil_server::Config {
    yggdrasil_server::Config {
        mode: yggdrasil_server::Mode::BehindProxy,
        bind_addr: ip("127.0.0.1"),
        http_port: 8080,
        domain: None,
        logging: yggdrasil_server::LoggingConfig {
            path: logs.to_path_buf(),
            level: tracing::level_filters::LevelFilter::INFO,
        },
        asterisk_release: None,
        tui_socket: logs.join("tui.sock"),
        sip_tls: None,
        trusted_proxies: vec![Cidr::parse("127.0.0.1/32").unwrap()],
    }
}

// ------------------------------------------- giro di correzione 1 ----

/// Una modifica senza `ClientAddr` è 403 (mai senza controllo anti-chiusura);
/// le letture restano permesse; senza sessione resta 401.
#[tokio::test]
async fn changes_without_client_addr_are_forbidden() {
    let fx = fixture().await;
    let request = |method: Method, uri: &str, cookie: Option<&str>, body: Value| {
        let mut builder = axum::http::Request::builder().method(method).uri(uri);
        if let Some(cookie) = cookie {
            builder = builder.header(header::COOKIE, cookie);
        }
        builder
            .header(header::CONTENT_TYPE, "application/json")
            .body(axum::body::Body::from(body.to_string()))
            .unwrap()
    };
    let cases = [
        (
            Method::POST,
            "/platform/security/networks",
            json!({"network": "203.0.113.0/24", "zone": "fidata"}),
        ),
        (
            Method::PUT,
            "/platform/security/access",
            json!({"sip": "tutti", "web_tenant": "tutti", "web_piattaforma": "solo_fidate"}),
        ),
        (
            Method::POST,
            "/platform/security/bans",
            json!({"ip": "203.0.113.9", "duration_s": 600}),
        ),
    ];
    for (method, uri, body) in cases {
        let response = fx
            .router
            .clone()
            .oneshot(request(method.clone(), uri, Some(&fx.cookie), body.clone()))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::FORBIDDEN, "{uri}");
        let response = fx
            .router
            .clone()
            .oneshot(request(method, uri, None, body))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED, "{uri}");
    }
    let read = axum::http::Request::builder()
        .uri("/platform/security/networks")
        .header(header::COOKIE, &fx.cookie)
        .body(axum::body::Body::empty())
        .unwrap();
    assert_eq!(
        fx.router.clone().oneshot(read).await.unwrap().status(),
        StatusCode::OK
    );
    assert!(fx.state.security.snapshot().networks.is_empty());
    assert!(audit(&fx).await.is_empty());
}

/// Con un blocco web attivo sul proprio IP ogni modifica che non lo rende di
/// nuovo ammesso è rifiutata; una propria rete fidata lo supera.
#[tokio::test]
async fn active_ban_on_own_ip_triggers_the_lockout_check() {
    let fx = fixture().await;
    let now = mongodb::bson::DateTime::now();
    let end = mongodb::bson::DateTime::from_millis(now.timestamp_millis() + 3_600_000);
    yggdrasil_telephony::security::insert_ban(
        &fx.state.mongo.control(),
        &yggdrasil_telephony::security::Ban {
            id: mongodb::bson::oid::ObjectId::new(),
            ip: OWN_IP.to_string(),
            rule: BanRule::WebLogin,
            scope: BanScope::Web,
            start: now,
            end,
            purge_at: end,
            recidive: 0,
            by: None,
        },
    )
    .await
    .unwrap();
    yggdrasil_server::security::rebuild_snapshot(&fx.state)
        .await
        .unwrap();
    let (status, body) = send(
        &fx,
        Method::POST,
        "/platform/security/networks",
        Some(json!({"network": "203.0.113.0/24", "zone": "fidata"})),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(body, lockout_message(OWN_IP));
    let (status, _) = send(
        &fx,
        Method::POST,
        "/platform/security/networks",
        Some(json!({"network": "198.51.100.0/24", "zone": "fidata"})),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
}

/// Reti e accesso SIP rigenerano `pjsip.conf` subito, con l'ACL aggiornata.
#[tokio::test]
async fn networks_and_sip_access_regenerate_the_acl() {
    let fx = fixture().await;
    let pjsip = || {
        std::fs::read_to_string(fx.state.asterisk_config_dir.join("pjsip.conf")).unwrap_or_default()
    };
    assert!(!pjsip().contains("deny = 192.0.2.0/24"));
    let (status, _) = send(
        &fx,
        Method::POST,
        "/platform/security/networks",
        Some(json!({"network": "192.0.2.0/24", "zone": "bloccata"})),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    assert!(pjsip().contains("deny = 192.0.2.0/24"), "{}", pjsip());

    let (status, _) = send(
        &fx,
        Method::PUT,
        "/platform/security/access",
        Some(json!({"sip": "solo_fidate", "web_tenant": "tutti", "web_piattaforma": "tutti"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(pjsip().contains("deny = 0.0.0.0/0"), "{}", pjsip());

    let (status, _) = send(
        &fx,
        Method::DELETE,
        "/platform/security/networks/192.0.2.0%2F24",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert!(!pjsip().contains("deny = 192.0.2.0/24"), "{}", pjsip());
}

/// Blocco inesistente (id valido) 404; lo storico tiene gli ultimi 30 giorni
/// e lascia fuori i più vecchi.
#[tokio::test]
async fn unknown_ban_is_404_and_history_keeps_thirty_days() {
    let fx = fixture().await;
    let (status, _) = send(
        &fx,
        Method::DELETE,
        &format!(
            "/platform/security/bans/{}",
            mongodb::bson::oid::ObjectId::new().to_hex()
        ),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let day = 86_400_000;
    let now = mongodb::bson::DateTime::now().timestamp_millis();
    for (address, started_days_ago) in [("203.0.113.1", 10), ("203.0.113.2", 40)] {
        let start = mongodb::bson::DateTime::from_millis(now - started_days_ago * day);
        let end = mongodb::bson::DateTime::from_millis(start.timestamp_millis() + 3_600_000);
        yggdrasil_telephony::security::insert_ban(
            &fx.state.mongo.control(),
            &yggdrasil_telephony::security::Ban {
                id: mongodb::bson::oid::ObjectId::new(),
                ip: address.to_string(),
                rule: BanRule::WebLogin,
                scope: BanScope::Web,
                start,
                end,
                purge_at: end,
                recidive: 0,
                by: None,
            },
        )
        .await
        .unwrap();
    }
    let (_, body) = send(&fx, Method::GET, "/platform/security/bans", None).await;
    assert!(json_of(&body).as_array().unwrap().is_empty());
    let (_, body) = send(
        &fx,
        Method::GET,
        "/platform/security/bans?history=true",
        None,
    )
    .await;
    let history = json_of(&body);
    let ips: Vec<_> = history
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["ip"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(ips, ["203.0.113.1"]);
}
