//! Pagina di piattaforma «SIP cifrato» (`/platform/admin/sip-tls`, Fase 3,
//! pezzo 4), dal router della UI con MongoDB:
//! - solo l'amministratore di piattaforma, mai un utente del tenant;
//! - stato con fonte, nomi coperti (SAN) e scadenza del certificato;
//! - senza fonte: istruzioni di `config.toml` e Switch disabilitato;
//! - spegnimento: 409 con i testi condivisi (riavvio da confermare,
//!   riferimenti dei tenant) e riuscito con `restart=true`;
//! - «Ricarica ora» con una coppia non valida: errore fisso, mai il motivo;
//! - mai la chiave nel codice HTML.
//!
//! Con MongoDB: uno alla volta, sotto `flock`.

use crate::common;

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use axum::response::IntoResponse;
use axum_extra::extract::cookie::{Cookie, SignedCookieJar};
use std::net::IpAddr;
use std::sync::Arc;
use std::time::Duration;
use tower::ServiceExt;
use yggdrasil_acl::{GrantEntry, Level, Module, Role, assign_roles};
use yggdrasil_auth::session::{
    PLATFORM_SESSIONS_COLLECTION, TENANT_SESSIONS_COLLECTION, create_session,
};
use yggdrasil_db::{TenantDocument, TenantSlug, TenantStatus, apply_pending};
use yggdrasil_server::auth::SESSION_COOKIE_NAME;
use yggdrasil_server::platform_auth::PLATFORM_SESSION_COOKIE_NAME;
use yggdrasil_server::services::extensions::{NewExtension, create_extension, set_encryption};
use yggdrasil_server::sip_tls::{SipTlsShared, SourcePaths};
use yggdrasil_server::{AppState, ClientAddr, TenantContext, ui};
use yggdrasil_telephony::sip_tls::Encryption;
use yggdrasil_ui::security as texts;

const OWN_IP: &str = "203.0.113.9";
const PAGE: &str = "/platform/admin/sip-tls";

struct Fixture {
    _mongo: common::TestMongo,
    _tmp: tempfile::TempDir,
    state: AppState,
    platform: String,
    cert_path: std::path::PathBuf,
    key_marker: String,
}

/// Stato con il tenant `acme`, la fonte dedicata (`source`) e un
/// amministratore di piattaforma.
async fn fixture(source: bool) -> Fixture {
    let mongo = common::start().await;
    let ctx = yggdrasil_db::MongoContext::connect(&mongo.uri)
        .await
        .unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let cert_path = tmp.path().join("fullchain.pem");
    let key_path = tmp.path().join("privkey.pem");
    let rcgen::CertifiedKey { cert, signing_key } =
        rcgen::generate_simple_self_signed(vec!["pbx.example".to_string()]).unwrap();
    std::fs::write(&cert_path, cert.pem()).unwrap();
    let key_pem = signing_key.serialize_pem();
    std::fs::write(&key_path, &key_pem).unwrap();
    let key_marker = key_pem.lines().nth(1).unwrap().to_string();
    let source = source.then(|| SourcePaths::Dedicated {
        cert: cert_path.clone(),
        key: key_path.clone(),
    });
    let (control_tx, _control_rx) = yggdrasil_asterisk_supervisor::control_channel();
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
        asterisk_config_dir: tmp.path().to_path_buf(),
        asterisk_data_dir: tmp.path().to_path_buf(),
        asterisk_control: control_tx,
        sip_tls: Arc::new(SipTlsShared {
            restart_timeout: Duration::from_millis(300),
            ..SipTlsShared::new(source)
        }),
        provisioning: Default::default(),
        tftp: Default::default(),
    };
    apply_pending(
        &state.mongo.control(),
        &yggdrasil_telephony::security::SECURITY_MIGRATIONS,
    )
    .await
    .unwrap();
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
    let db = state.mongo.tenant(&TenantSlug::parse("acme").unwrap());
    apply_pending(&db, &yggdrasil_telephony::TELEPHONY_MIGRATIONS)
        .await
        .unwrap();
    let platform = platform_cookie(&state).await;
    Fixture {
        _mongo: mongo,
        _tmp: tmp,
        state,
        platform,
        cert_path,
        key_marker,
    }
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
        Duration::from_secs(3600),
    )
    .await
    .unwrap();
    signed_cookie(state, PLATFORM_SESSION_COOKIE_NAME, session.token)
}

/// Un utente di `acme` con i telefoni in scrittura.
async fn tenant_cookie(state: &AppState) -> String {
    let slug = TenantSlug::parse("acme").unwrap();
    let db = state.mongo.tenant(&slug);
    db.collection::<Role>("roles")
        .insert_one(Role {
            slug: "telefoni".to_string(),
            name: "telefoni".to_string(),
            description: None,
            priority: 10,
            is_system: false,
            grants: vec![
                GrantEntry {
                    module: Module::Phones,
                    level: Level::Scrittura,
                },
                GrantEntry {
                    module: Module::Extensions,
                    level: Level::Scrittura,
                },
            ],
        })
        .await
        .unwrap();
    let user = yggdrasil_auth::user::create_user(&db, "mario", "mario", None, "password123")
        .await
        .unwrap();
    assign_roles(&state.mongo, &slug, &user.user_id, vec!["telefoni".into()])
        .await
        .unwrap();
    let session = create_session(
        &db,
        TENANT_SESSIONS_COLLECTION,
        &user.user_id,
        Duration::from_secs(3600),
    )
    .await
    .unwrap();
    signed_cookie(state, SESSION_COOKIE_NAME, session.token)
}

struct Reply {
    status: StatusCode,
    location: Option<String>,
    body: String,
}

impl Reply {
    fn ok(&self) -> bool {
        self.status.is_success() || self.status.is_redirection()
    }

    fn message(&self) -> String {
        let value: serde_json::Value = serde_json::from_str(&self.body)
            .unwrap_or_else(|error| panic!("{error}: {} {}", self.status, self.body));
        value["message"].as_str().unwrap_or_default().to_string()
    }
}

fn router(state: &AppState) -> axum::Router {
    ui::router(state.clone()).layer(axum::middleware::from_fn(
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
    ))
}

async fn send(fx: &Fixture, request: Request<Body>) -> Reply {
    let response = router(&fx.state).oneshot(request).await.unwrap();
    let status = response.status();
    let location = response
        .headers()
        .get(header::LOCATION)
        .and_then(|value| value.to_str().ok())
        .map(str::to_string);
    let bytes = axum::body::to_bytes(response.into_body(), 16 * 1024 * 1024)
        .await
        .unwrap();
    Reply {
        status,
        location,
        body: String::from_utf8(bytes.to_vec()).unwrap(),
    }
}

async fn page(fx: &Fixture, cookie: &str) -> Reply {
    send(
        fx,
        Request::builder()
            .uri(PAGE)
            .header(header::COOKIE, cookie)
            .header(header::HOST, "pbx.example.it")
            .header(header::ACCEPT, "text/html")
            .header("x-test-ip", OWN_IP)
            .body(Body::empty())
            .unwrap(),
    )
    .await
}

async fn call_as(fx: &Fixture, function: &str, body: &str, cookie: &str) -> Reply {
    send(
        fx,
        Request::builder()
            .method("POST")
            .uri(format!("/api/{function}"))
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
            .header(header::COOKIE, cookie)
            .header(header::HOST, "pbx.example.it")
            .header("x-test-ip", OWN_IP)
            .body(Body::from(body.to_string()))
            .unwrap(),
    )
    .await
}

async fn enable(fx: &Fixture) {
    let reply = call_as(
        fx,
        "platform_sip_tls_set",
        "enabled=true",
        &fx.platform.clone(),
    )
    .await;
    assert!(reply.ok(), "{} {}", reply.status, reply.body);
    assert_eq!(
        reply.location.as_deref(),
        Some("/platform/admin/sip-tls?esito=acceso")
    );
}

/// Interno `100` di `acme`; con `encryption` anche la sua cifratura (serve
/// il SIP cifrato acceso).
async fn extension_100(fx: &Fixture, encryption: Option<Encryption>) {
    let slug = TenantSlug::parse("acme").unwrap();
    let context = TenantContext {
        db: fx.state.mongo.tenant(&slug),
        slug,
    };
    create_extension(
        &fx.state,
        &context,
        NewExtension {
            number: "100".to_string(),
            display_name: "Reception".to_string(),
            outbound_caller_id: None,
        },
    )
    .await
    .unwrap();
    if encryption.is_some() {
        set_encryption(&fx.state, &context, "100", encryption)
            .await
            .unwrap();
    }
}

/// Interno `100` di `acme` con la cifratura preferita.
async fn encrypted_extension(fx: &Fixture) {
    extension_100(fx, Some(Encryption::Preferita)).await;
}

/// Il tag dello Switch dell'accensione, dall'`id` alla chiusura.
fn switch_tag(html: &str) -> &str {
    let at = html.find("id=\"sip-tls-switch\"").expect("Switch assente");
    let start = html[..at].rfind('<').unwrap();
    let end = at + html[at..].find('>').unwrap();
    &html[start..=end]
}

/// Il tag ha l'attributo `disabled` (non la variante `disabled:` delle classi).
fn is_disabled(tag: &str) -> bool {
    tag.split([' ', '>'])
        .any(|part| part == "disabled" || part.starts_with("disabled=\""))
}

#[tokio::test]
async fn page_is_only_for_the_platform_admin() {
    let fx = fixture(true).await;
    let reply = page(&fx, &fx.platform).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    for expected in [
        format!(">{}</h1>", texts::SIP_TLS_TITLE),
        "href=\"/platform/admin/sip-tls\"".to_string(),
        texts::RELOAD_NOW.to_string(),
        texts::SWITCH_LABEL.to_string(),
    ] {
        assert!(reply.body.contains(&expected), "{expected}: {}", reply.body);
    }
    let tenant = tenant_cookie(&fx.state).await;
    let reply = page(&fx, &tenant).await;
    assert_ne!(reply.status, StatusCode::OK, "{}", reply.body);
    assert!(!reply.body.contains(texts::RELOAD_NOW), "{}", reply.body);
    for (function, body) in [
        ("platform_sip_tls", ""),
        ("platform_sip_tls_set", "enabled=true"),
        ("platform_sip_tls_reload", ""),
    ] {
        let reply = call_as(&fx, function, body, &tenant).await;
        assert!(!reply.ok(), "{function}: {} {}", reply.status, reply.body);
    }
}

#[tokio::test]
async fn status_shows_source_san_and_expiry() {
    let fx = fixture(true).await;
    let before = page(&fx, &fx.platform).await;
    assert!(before.body.contains(texts::STATE_OFF), "{}", before.body);
    assert!(before.body.contains(texts::NO_CERT), "{}", before.body);
    enable(&fx).await;
    let reply = page(&fx, &fx.platform).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    for expected in [
        texts::STATE_ON.to_string(),
        texts::CERT_TITLE.to_string(),
        texts::SANS_LABEL.to_string(),
        "pbx.example".to_string(),
        texts::label_of(&texts::SOURCES, "dedicated"),
        "scade fra".to_string(),
    ] {
        assert!(reply.body.contains(&expected), "{expected}: {}", reply.body);
    }
    assert!(reply.body.contains("data-name=\"SipTlsCert\""));
    assert!(!reply.body.contains("data-name=\"NoSourceHelp\""));
}

#[tokio::test]
async fn without_a_source_the_help_shows_and_the_switch_is_disabled() {
    let fx = fixture(false).await;
    let reply = page(&fx, &fx.platform).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert!(
        reply.body.contains(texts::NO_SOURCE_TITLE),
        "{}",
        reply.body
    );
    assert!(reply.body.contains("data-name=\"NoSourceHelp\""));
    assert!(reply.body.contains("[sip_tls]"), "{}", reply.body);
    let tag = switch_tag(&reply.body);
    assert!(is_disabled(tag), "{tag}");
    // Il server rifiuta comunque l'accensione.
    let reply = call_as(&fx, "platform_sip_tls_set", "enabled=true", &fx.platform).await;
    assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(reply.message(), texts::NO_SOURCE);
}

#[tokio::test]
async fn disable_needs_the_restart_and_the_references() {
    let fx = fixture(true).await;
    enable(&fx).await;
    let on = page(&fx, &fx.platform).await;
    assert!(
        !is_disabled(switch_tag(&on.body)),
        "{}",
        switch_tag(&on.body)
    );
    // Senza `restart` il servizio rifiuta: 409 con il testo del riavvio.
    let reply = call_as(&fx, "platform_sip_tls_set", "enabled=false", &fx.platform).await;
    assert_eq!(reply.status, StatusCode::CONFLICT, "{}", reply.body);
    assert_eq!(reply.message(), texts::RESTART_REQUIRED);

    // Con un interno cifrato i riferimenti vincono, anche con `restart`.
    encrypted_extension(&fx).await;
    let reply = call_as(
        &fx,
        "platform_sip_tls_set",
        "enabled=false&restart=true",
        &fx.platform,
    )
    .await;
    assert_eq!(reply.status, StatusCode::CONFLICT, "{}", reply.body);
    assert_eq!(reply.message(), texts::SIP_TLS_IN_USE);
    let reply = page(&fx, &fx.platform).await;
    for expected in [
        texts::REFERENCES_TITLE,
        "data-name=\"SipTlsReferences\"",
        "acme",
        texts::EXTENSIONS_LABEL,
    ] {
        assert!(reply.body.contains(expected), "{expected}: {}", reply.body);
    }
    // Resta acceso.
    assert!(reply.body.contains(texts::STATE_ON), "{}", reply.body);
}

#[tokio::test]
async fn reload_with_a_broken_pair_shows_a_fixed_error() {
    let fx = fixture(true).await;
    enable(&fx).await;
    std::fs::write(&fx.cert_path, "non e un certificato").unwrap();
    let reply = call_as(&fx, "platform_sip_tls_reload", "", &fx.platform).await;
    assert_eq!(
        reply.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{}",
        reply.body
    );
    assert_eq!(reply.message(), texts::PAIR_INVALID);
    // Nessun percorso di file nell'errore.
    assert!(!reply.body.contains("fullchain"), "{}", reply.body);
}

#[tokio::test]
async fn the_page_never_carries_the_key() {
    let fx = fixture(true).await;
    enable(&fx).await;
    let reply = page(&fx, &fx.platform).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    for forbidden in [fx.key_marker.as_str(), "PRIVATE KEY", "BEGIN CERTIFICATE"] {
        assert!(!reply.body.contains(forbidden), "{forbidden}");
    }
    let status = call_as(&fx, "platform_sip_tls", "", &fx.platform).await;
    assert!(status.ok(), "{} {}", status.status, status.body);
    for forbidden in [fx.key_marker.as_str(), "PRIVATE KEY", "BEGIN CERTIFICATE"] {
        assert!(!status.body.contains(forbidden), "{forbidden}");
    }
}

const SAVE_FIELDS: &str = "class_of_service=&max_devices=1&mobile_number=&mobile_mode=together&mobile_delay=&hot_desk=false";

fn save_body(name: &str, encryption: &str) -> String {
    format!(
        "tenant=acme&number=100&display_name={name}&outbound_caller_id=&{SAVE_FIELDS}&encryption={encryption}"
    )
}

async fn extension_detail(fx: &Fixture, cookie: &str) -> serde_json::Value {
    let reply = call_as(fx, "extension_get", "tenant=acme&number=100", cookie).await;
    serde_json::from_str(&reply.body).unwrap_or_else(|error| panic!("{error}: {}", reply.body))
}

/// «Salva» dell'interno con la «Cifratura» (SIP cifrato acceso): la scrive
/// insieme al nome.
#[tokio::test]
async fn extension_save_writes_the_encryption() {
    let fx = fixture(true).await;
    enable(&fx).await;
    extension_100(&fx, None).await;
    let writer = tenant_cookie(&fx.state).await;
    let reply = call_as(
        &fx,
        "extension_save",
        &save_body("Nuovo", "obbligatoria"),
        &writer,
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let detail = extension_detail(&fx, &writer).await;
    assert_eq!(detail["encryption"], "obbligatoria", "{detail}");
    assert_eq!(detail["display_name"], "Nuovo", "{detail}");
}

/// Con il SIP cifrato spento «Salva» con una cifratura è rifiutato (422) e
/// non scrive nulla, nemmeno il nome.
#[tokio::test]
async fn extension_save_with_tls_off_refuses_without_partial_writes() {
    let fx = fixture(true).await;
    extension_100(&fx, None).await;
    let writer = tenant_cookie(&fx.state).await;
    let before = extension_detail(&fx, &writer).await;
    let reply = call_as(
        &fx,
        "extension_save",
        &save_body("Altro", "preferita"),
        &writer,
    )
    .await;
    assert_eq!(
        reply.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{}",
        reply.body
    );
    assert_eq!(reply.message(), texts::ENCRYPTION_OFF);
    let after = extension_detail(&fx, &writer).await;
    assert_eq!(after["display_name"], before["display_name"], "{after}");
    assert_eq!(after["encryption"], "nessuna", "{after}");
}
