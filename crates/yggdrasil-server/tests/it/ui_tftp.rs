//! Scheda «TFTP» della pagina di piattaforma (Fase 3, pezzo 5, Task 5), dal
//! router della UI con MongoDB:
//! - la scheda si apre con la sessione di piattaforma e non con quella del
//!   tenant;
//! - stato («Spento», «In ascolto», «Errore»), errore del bind, contatori,
//!   guida della porta 69 e note sul token e sugli host con più indirizzi;
//! - il salvataggio valida la porta con i testi condivisi (422), scrive
//!   l'audit e porta alla scheda con l'esito.

use crate::common;

use axum::http::{StatusCode, header};
use axum::response::IntoResponse;
use axum_extra::extract::cookie::{Cookie, SignedCookieJar};
use std::net::IpAddr;
use tower::ServiceExt;
use yggdrasil_acl::{GrantEntry, Level, Module, Role, assign_roles};
use yggdrasil_auth::session::{
    PLATFORM_SESSIONS_COLLECTION, TENANT_SESSIONS_COLLECTION, create_session,
};
use yggdrasil_db::{TenantDocument, TenantSlug, TenantStatus};
use yggdrasil_server::auth::SESSION_COOKIE_NAME;
use yggdrasil_server::platform_auth::PLATFORM_SESSION_COOKIE_NAME;
use yggdrasil_server::tftp::ListenerStatus;
use yggdrasil_server::{AppState, ClientAddr, ui};
use yggdrasil_telephony::provisioning::tftp::{TFTP_DEFAULT_PORT, load_tftp};
use yggdrasil_ui::phones::{
    INVALID_TFTP_PORT, LISTENER_ERROR, LISTENER_OFF, LISTENER_ON, MULTI_ADDRESS_NOTE,
    PORT_69_TITLE, TAB_TFTP, TFTP_ERROR_TITLE, TFTP_PORT_IS_SIP, TFTP_TITLE, TOKEN_IN_LAN_NOTE,
};

/// L'IP del client dell'amministratore.
const OWN_IP: &str = "203.0.113.9";
const PAGE: &str = "/platform/admin/provisioning?scheda=tftp";

struct Fixture {
    _mongo: common::TestMongo,
    _config: tempfile::TempDir,
    state: AppState,
    router: axum::Router,
    platform: String,
}

async fn fixture() -> Fixture {
    let mongo = common::start().await;
    let ctx = yggdrasil_db::MongoContext::connect(&mongo.uri)
        .await
        .unwrap();
    let config = tempfile::tempdir().unwrap();
    let state = AppState {
        mongo: std::sync::Arc::new(ctx),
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
        asterisk_config_dir: config.path().to_path_buf(),
        asterisk_data_dir: config.path().to_path_buf(),
        asterisk_control: yggdrasil_asterisk_supervisor::control_channel().0,
        tftp: Default::default(),
        contacts_lookup: Default::default(),
        sip_tls: Default::default(),
        provisioning: Default::default(),
    };
    let router = ui::router(state.clone()).layer(axum::middleware::from_fn(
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
    let platform = platform_cookie(&state).await;
    add_tenant(&state, "acme").await;
    Fixture {
        _mongo: mongo,
        _config: config,
        state,
        router,
        platform,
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
        std::time::Duration::from_secs(3600),
    )
    .await
    .unwrap();
    signed_cookie(state, PLATFORM_SESSION_COOKIE_NAME, session.token)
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

/// Cookie di un utente di `acme` con le grant indicate.
async fn tenant_user(state: &AppState, username: &str, grants: Vec<(Module, Level)>) -> String {
    let slug = TenantSlug::parse("acme").unwrap();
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
struct Reply {
    status: StatusCode,
    location: Option<String>,
    body: String,
}

impl Reply {
    fn ok(&self) -> bool {
        self.status.is_success() || self.status.is_redirection()
    }

    fn error(&self) -> (Option<String>, String) {
        let value: serde_json::Value = serde_json::from_str(&self.body)
            .unwrap_or_else(|error| panic!("{error}: {}", self.body));
        (
            value["field"].as_str().map(str::to_string),
            value["message"].as_str().unwrap_or_default().to_string(),
        )
    }
}

async fn send(fx: &Fixture, request: axum::http::Request<axum::body::Body>) -> Reply {
    let response = fx.router.clone().oneshot(request).await.unwrap();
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

async fn page(fx: &Fixture, uri: &str, cookie: &str) -> Reply {
    send(
        fx,
        axum::http::Request::builder()
            .uri(uri)
            .header(header::COOKIE, cookie)
            .header(header::HOST, "pbx.example.it")
            .header(header::ACCEPT, "text/html")
            .header("x-test-ip", OWN_IP)
            .body(axum::body::Body::empty())
            .unwrap(),
    )
    .await
}

async fn call_as(fx: &Fixture, function: &str, body: &str, cookie: &str) -> Reply {
    send(
        fx,
        axum::http::Request::builder()
            .method("POST")
            .uri(format!("/api/{function}"))
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
            .header(header::COOKIE, cookie)
            .header(header::HOST, "pbx.example.it")
            .header("x-test-ip", OWN_IP)
            .body(axum::body::Body::from(body.to_string()))
            .unwrap(),
    )
    .await
}

async fn call_platform(fx: &Fixture, function: &str, body: &str) -> Reply {
    call_as(fx, function, body, &fx.platform).await
}

/// Il testo come nell'HTML: gli apostrofi diventano entità.
fn has(html: &str, text: &str) -> bool {
    html.contains(text) || html.contains(&text.replace('\'', "&#x27;"))
}

#[tokio::test]
async fn tftp_tab_opens_for_the_platform_only() {
    let fx = fixture().await;
    let reply = page(&fx, PAGE, &fx.platform).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    for expected in [TAB_TFTP, TFTP_TITLE, "Salva", LISTENER_OFF] {
        assert!(has(&reply.body, expected), "{expected}: {}", reply.body);
    }
    // Le impostazioni di oggi restano nella pagina.
    assert!(reply.body.contains("Consenti l'HTTP in chiaro…"));
    let tenant = tenant_user(&fx.state, "admin", vec![(Module::Phones, Level::Scrittura)]).await;
    let reply = page(&fx, PAGE, &tenant).await;
    assert_ne!(reply.status, StatusCode::OK, "{}", reply.body);
    let reply = call_as(&fx, "platform_tftp", "", &tenant).await;
    assert!(!reply.ok(), "{} {}", reply.status, reply.body);
    let reply = call_as(&fx, "platform_tftp_save", "enabled=true&port=6969", &tenant).await;
    assert!(!reply.ok(), "{} {}", reply.status, reply.body);
}

#[tokio::test]
async fn status_error_and_guide_are_shown() {
    let fx = fixture().await;
    let html = page(&fx, PAGE, &fx.platform).await.body;
    // Spento: nessun errore, ma la guida e le note ci sono sempre.
    assert!(!has(&html, TFTP_ERROR_TITLE), "{html}");
    for expected in [
        PORT_69_TITLE,
        "nft add table inet ygg_tftp",
        "type nat hook prerouting priority dstnat",
        "udp dport 69 redirect to :6969",
        "iptables -t nat -A PREROUTING -p udp --dport 69 -j REDIRECT --to-ports 6969",
        TOKEN_IN_LAN_NOTE,
        MULTI_ADDRESS_NOTE,
    ] {
        assert!(has(&html, expected), "{expected}: {html}");
    }

    // In ascolto.
    fx.state.tftp.set_status(ListenerStatus {
        listening: true,
        error: None,
        since: Some(mongodb::bson::DateTime::now()),
        port: 6969,
    });
    let html = page(&fx, PAGE, &fx.platform).await.body;
    assert!(has(&html, LISTENER_ON), "{html}");
    assert!(!has(&html, TFTP_ERROR_TITLE), "{html}");

    // Bind fallito.
    fx.state.tftp.set_status(ListenerStatus {
        listening: false,
        error: Some("Address already in use (os error 98)".into()),
        since: Some(mongodb::bson::DateTime::now()),
        port: 6969,
    });
    fx.state
        .tftp
        .refused_untrusted
        .store(7, std::sync::atomic::Ordering::Relaxed);
    let html = page(&fx, PAGE, &fx.platform).await.body;
    for expected in [
        LISTENER_ERROR,
        TFTP_ERROR_TITLE,
        "Address already in use (os error 98)",
        "data-name=\"TftpRefused\">7<",
    ] {
        assert!(has(&html, expected), "{expected}: {html}");
    }
}

#[tokio::test]
async fn save_validates_the_port_and_goes_back_to_the_tab() {
    let fx = fixture().await;
    for (port, message) in [
        ("80", INVALID_TFTP_PORT),
        ("1023", INVALID_TFTP_PORT),
        ("70000", INVALID_TFTP_PORT),
        ("abc", INVALID_TFTP_PORT),
        ("5060", TFTP_PORT_IS_SIP),
        ("5061", TFTP_PORT_IS_SIP),
    ] {
        let reply = call_platform(
            &fx,
            "platform_tftp_save",
            &format!("enabled=true&port={port}"),
        )
        .await;
        assert_eq!(reply.status, StatusCode::BAD_REQUEST, "{port}");
        assert_eq!(
            reply.error(),
            (Some("port".into()), message.into()),
            "{port}"
        );
    }
    let stored = load_tftp(&fx.state.mongo.control()).await.unwrap();
    assert!(
        !stored.enabled && stored.port == TFTP_DEFAULT_PORT,
        "{stored:?}"
    );

    let reply = call_platform(&fx, "platform_tftp_save", "enabled=true&port=6970").await;
    assert!(reply.ok(), "{} {}", reply.status, reply.body);
    assert_eq!(
        reply.location.as_deref(),
        Some("/platform/admin/provisioning?scheda=tftp&esito=salvato")
    );
    let stored = load_tftp(&fx.state.mongo.control()).await.unwrap();
    assert!(stored.enabled && stored.port == 6970, "{stored:?}");
    assert!(stored.updated_by.is_some(), "{stored:?}");
    assert!(fx.state.tftp.config.borrow().enabled);

    let html = page(&fx, &format!("{PAGE}&esito=salvato"), &fx.platform)
        .await
        .body;
    assert!(has(&html, "TFTP salvato"), "{html}");
    assert!(html.contains("value=\"6970\""), "{html}");
    assert!(html.contains("redirect to :6970"), "{html}");

    // La porta vuota tiene quella corrente; spegnere non la perde.
    let reply = call_platform(&fx, "platform_tftp_save", "enabled=false&port=").await;
    assert!(reply.ok(), "{} {}", reply.status, reply.body);
    let stored = load_tftp(&fx.state.mongo.control()).await.unwrap();
    assert!(!stored.enabled && stored.port == 6970, "{stored:?}");
    let reply = call_platform(&fx, "platform_tftp", "").await;
    assert!(reply.ok(), "{}", reply.body);
    assert!(reply.body.contains("6970"), "{}", reply.body);
}
