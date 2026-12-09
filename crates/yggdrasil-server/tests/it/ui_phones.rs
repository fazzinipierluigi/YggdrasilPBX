//! Pannello web dei telefoni e del provisioning (Fase 3, pezzo 1, Task 9),
//! dal router della UI con MongoDB:
//! - la pagina «Telefoni» richiede `Phones: Elenco`;
//! - creazione e modifica dalla pagina dedicata con i testi condivisi
//!   (interno pieno, MAC già presente, campi non validi);
//! - il select dell'interno propone solo gli interni con posti liberi e
//!   marca le postazioni;
//! - la pagina del telefono non porta la password né il token;
//! - la scheda Impostazioni mostra l'URL e «Copia» solo con `Scrittura`;
//! - «Aggiungi» dagli sconosciuti precompila il modulo;
//! - la pagina di piattaforma valida e chiede conferma per l'HTTP in chiaro;
//! - la pagina Sicurezza mostra il servizio e la regola del provisioning;
//! - la pagina dell'interno elenca i telefoni solo con `Phones: Elenco`;
//! - il catalogo della UI arriva dal server (Fase 3, pezzo 2);
//! - scheda «Modelli dei tasti», editor dei tasti, scheda «Tasti» del
//!   telefono, linee in più, moduli, override e impostazioni nuove;
//! - schede «File personalizzati» e «Firmware», editor dei file
//!   personalizzati, riga del firmware e avvisi nuovi nella pagina del
//!   telefono (Fase 3, pezzo 3).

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
use yggdrasil_server::services::extensions::{NewExtension, create_extension};
use yggdrasil_server::{AppState, ClientAddr, TenantContext, ui};
use yggdrasil_telephony::provisioning::{self as prov, Mac};
use yggdrasil_ui::phones::{
    DESK_MARK, DHCP_GUIDE_TITLE, EXTENSION_FULL, INVALID_LABEL, INVALID_MAC, INVALID_MODEL,
    INVALID_PUBLIC_URL, INVALID_RESYNC, INVALID_RINGTONE, INVALID_TEMPLATE_MODEL,
    KEY_EXTENSION_MISSING, KEY_LINE_MISSING, KEY_LINE_NOT_ALLOWED, KEYS_COPY_TEMPLATE, KEYS_CUSTOM,
    KEYS_INHERIT, LAN_CARD_TITLE, MAC_TAKEN, PLAIN_HTTP_WARNING, ROTATE_CONFIRM, ROTATE_IMMEDIATE,
    SHOW_ALL_POSITIONS, SHOW_USED_POSITIONS, TAB_KEYS, TAB_TEMPLATES, TFTP_OFF_NOTE, TO_VERIFY,
    WARNING_ORPHAN_KEY, WARNING_QUEUE_CODE_WITHOUT_QUEUES,
};

/// L'IP del client dell'amministratore.
const OWN_IP: &str = "203.0.113.9";
/// MAC dei telefoni di prova.
const MAC_A: &str = "80:5e:c0:aa:16:01";
const MAC_B: &str = "80:5e:c0:aa:16:02";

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
        contacts_lookup: Default::default(),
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
        // Il processo figlio dei template è il binario vero.
        sip_tls: Default::default(),
        provisioning: yggdrasil_server::provisioning::ProvisioningShared {
            render_binary: Some(std::path::PathBuf::from(env!("CARGO_BIN_EXE_yggdrasil"))),
            ..Default::default()
        },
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

fn context(state: &AppState) -> TenantContext {
    let slug = TenantSlug::parse("acme").unwrap();
    TenantContext {
        db: state.mongo.tenant(&slug),
        slug,
    }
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

/// Amministratore dei telefoni (e lettore degli interni).
async fn admin(state: &AppState) -> String {
    tenant_user(
        state,
        "admin",
        vec![
            (Module::Phones, Level::Scrittura),
            (Module::Extensions, Level::Scrittura),
        ],
    )
    .await
}

/// Interno `number` con `max` telefoni registrabili; la password SIP.
async fn extension(state: &AppState, number: &str, max: u8, desk: bool) -> String {
    let context = context(state);
    let created = create_extension(
        state,
        &context,
        NewExtension {
            number: number.to_string(),
            display_name: format!("Interno {number}"),
            outbound_caller_id: None,
        },
    )
    .await
    .unwrap();
    yggdrasil_telephony::extension::set_extension_options(
        &context.db,
        number,
        None,
        max,
        None,
        desk,
    )
    .await
    .unwrap();
    created.sip_password
}

/// Provisioning della piattaforma configurato.
async fn configure_platform(fx: &Fixture) {
    let reply = call_platform(
        fx,
        "platform_provisioning_save",
        "public_url=https%3A%2F%2Fpbx.example.it&sip_host=pbx.example.it&allow_plain_http=false",
    )
    .await;
    assert!(reply.ok(), "{} {}", reply.status, reply.body);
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

fn phone_body(mac: &str, model: &str, extension: &str, label: &str) -> String {
    format!(
        "tenant=acme&mac={}&vendor=yealink&model={model}&extension={extension}&transport=udp&label={}",
        mac.replace(':', "%3A"),
        label.replace(' ', "+")
    )
}

// ---------------------------------------------------------------- test ----

#[tokio::test]
async fn phones_page_needs_phones_elenco() {
    let fx = fixture().await;
    let cookie = admin(&fx.state).await;
    let reply = page(&fx, "/acme/admin/phones", &cookie).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    for expected in [
        ">Telefoni</h1>",
        ">Sconosciuti<",
        ">Impostazioni<",
        "href=\"/acme/admin/phones\"",
        "href=\"/acme/admin/phones/new\"",
    ] {
        assert!(reply.body.contains(expected), "{expected}: {}", reply.body);
    }
    // Provisioning spento: l'avviso.
    assert!(
        reply
            .body
            .contains("Il provisioning non è ancora configurato dalla piattaforma"),
        "{}",
        reply.body
    );
    let other = tenant_user(
        &fx.state,
        "mario",
        vec![(Module::Extensions, Level::Scrittura)],
    )
    .await;
    let reply = page(&fx, "/acme/admin/phones", &other).await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN, "{}", reply.body);
    let reply = call_as(&fx, "phones_list", "tenant=acme", &other).await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN, "{}", reply.body);
    // Con `Elenco` la pagina, ma non le schede che richiedono `Lettura`.
    let lister = tenant_user(&fx.state, "lista", vec![(Module::Phones, Level::Elenco)]).await;
    let reply = page(&fx, "/acme/admin/phones", &lister).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert!(!reply.body.contains(">Sconosciuti<"), "{}", reply.body);
    assert!(
        !reply.body.contains("/acme/admin/phones/new"),
        "{}",
        reply.body
    );
}

#[tokio::test]
async fn create_and_update_use_the_shared_texts() {
    let fx = fixture().await;
    let cookie = admin(&fx.state).await;
    extension(&fx.state, "100", 1, false).await;

    let reply = call_as(
        &fx,
        "phone_create",
        &phone_body("80:5e:c0", "T54W", "", ""),
        &cookie,
    )
    .await;
    assert_eq!(reply.error(), (Some("mac".into()), INVALID_MAC.into()));
    let reply = call_as(
        &fx,
        "phone_create",
        &phone_body(MAC_A, "D785", "", ""),
        &cookie,
    )
    .await;
    assert_eq!(reply.error(), (Some("model".into()), INVALID_MODEL.into()));
    let long = "a".repeat(101);
    let reply = call_as(
        &fx,
        "phone_create",
        &phone_body(MAC_A, "T54W", "", &long),
        &cookie,
    )
    .await;
    assert_eq!(reply.error(), (Some("label".into()), INVALID_LABEL.into()));

    // Creato: porta alla pagina del telefono, MAC formattato.
    let reply = call_as(
        &fx,
        "phone_create",
        &phone_body("805EC0AA1601", "T54W", "100", "Reception"),
        &cookie,
    )
    .await;
    assert!(reply.ok(), "{} {}", reply.status, reply.body);
    assert_eq!(
        reply.location.as_deref(),
        Some("/acme/admin/phones/80:5e:c0:aa:16:01?creato=1")
    );
    // Lo stesso MAC: già presente.
    let reply = call_as(
        &fx,
        "phone_create",
        &phone_body(MAC_A, "T54W", "", ""),
        &cookie,
    )
    .await;
    assert_eq!(reply.status, StatusCode::CONFLICT, "{}", reply.body);
    assert_eq!(reply.error(), (Some("mac".into()), MAC_TAKEN.into()));
    // L'interno 100 è pieno: lo stesso testo in creazione e in modifica.
    let reply = call_as(
        &fx,
        "phone_create",
        &phone_body(MAC_B, "T54W", "100", ""),
        &cookie,
    )
    .await;
    assert_eq!(reply.status, StatusCode::CONFLICT, "{}", reply.body);
    assert_eq!(
        reply.error(),
        (Some("extension".into()), EXTENSION_FULL.into())
    );
    let reply = call_as(
        &fx,
        "phone_create",
        &phone_body(MAC_B, "T46U", "", ""),
        &cookie,
    )
    .await;
    assert!(reply.ok(), "{} {}", reply.status, reply.body);
    let reply = call_as(
        &fx,
        "phone_update",
        &phone_body(MAC_B, "T46U", "100", ""),
        &cookie,
    )
    .await;
    assert_eq!(
        reply.error(),
        (Some("extension".into()), EXTENSION_FULL.into())
    );
    // Modifica valida.
    let reply = call_as(
        &fx,
        "phone_update",
        &phone_body(MAC_B, "T48U", "", "Sala"),
        &cookie,
    )
    .await;
    assert!(reply.ok(), "{} {}", reply.status, reply.body);
    let phone = prov::find_phone(&context(&fx.state).db, &Mac::parse(MAC_B).unwrap())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(phone.model, "T48U");
    assert_eq!(phone.label.as_deref(), Some("Sala"));
    // Pagina dell'elenco con il MAC formattato e l'interno collegato.
    let reply = page(&fx, "/acme/admin/phones", &cookie).await;
    assert!(reply.body.contains(MAC_A), "{}", reply.body);
    assert!(
        reply.body.contains("href=\"/acme/admin/extensions/100\""),
        "{}",
        reply.body
    );
    // La modifica richiede `Scrittura`.
    let reader = tenant_user(&fx.state, "lettore", vec![(Module::Phones, Level::Lettura)]).await;
    let reply = call_as(
        &fx,
        "phone_update",
        &phone_body(MAC_B, "T48U", "", ""),
        &reader,
    )
    .await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN, "{}", reply.body);
}

#[tokio::test]
async fn extension_select_lists_free_extensions_and_marks_desks() {
    let fx = fixture().await;
    let cookie = admin(&fx.state).await;
    extension(&fx.state, "100", 1, false).await;
    extension(&fx.state, "101", 2, false).await;
    extension(&fx.state, "102", 1, true).await;
    let reply = call_as(
        &fx,
        "phone_create",
        &phone_body(MAC_A, "T54W", "100", ""),
        &cookie,
    )
    .await;
    assert!(reply.ok(), "{}", reply.body);

    let reply = page(&fx, "/acme/admin/phones/new", &cookie).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let html = &reply.body;
    assert!(!html.contains("value=\"100\""), "100 è pieno: {html}");
    assert!(html.contains("101 · Interno 101 (0/2)"), "{html}");
    assert!(
        html.contains(&format!("102 · Interno 102 (0/1) · {DESK_MARK}")),
        "{html}"
    );
    // Sulla pagina del telefono assegnato al 100, il 100 resta proposto.
    let reply = page(&fx, &format!("/acme/admin/phones/{MAC_A}"), &cookie).await;
    assert!(
        reply.body.contains("100 · Interno 100 (1/1)"),
        "{}",
        reply.body
    );
}

#[tokio::test]
async fn phone_page_has_no_password_nor_token() {
    let fx = fixture().await;
    configure_platform(&fx).await;
    let cookie = admin(&fx.state).await;
    let password = extension(&fx.state, "100", 1, false).await;
    let reply = call_as(
        &fx,
        "phone_create",
        &phone_body(MAC_A, "T54W", "100", ""),
        &cookie,
    )
    .await;
    assert!(reply.ok(), "{}", reply.body);
    let token = prov::load_settings(&context(&fx.state).db)
        .await
        .unwrap()
        .token;

    let reply = page(&fx, &format!("/acme/admin/phones/{MAC_A}"), &cookie).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let html = &reply.body;
    assert!(!html.contains(&password), "password nella pagina");
    assert!(!html.contains(&token), "token nella pagina");
    for expected in [
        "data-name=\"PhonePreview\"",
        "********",
        "Come collegarlo",
        "https://pbx.example.it/_prov/********/",
        "Il telefono non ha ancora scaricato la configurazione",
    ] {
        assert!(html.contains(expected), "{expected}: {html}");
    }
    // Neanche le server function della pagina.
    let reply = call_as(&fx, "phone_get", "tenant=acme&mac=805ec0aa1601", &cookie).await;
    assert!(!reply.body.contains(&password) && !reply.body.contains(&token));
    let reply = call_as(&fx, "phone_connect_url", "tenant=acme", &cookie).await;
    assert!(!reply.body.contains(&token), "{}", reply.body);
}

#[tokio::test]
async fn settings_tab_shows_the_url_only_to_writers() {
    let fx = fixture().await;
    configure_platform(&fx).await;
    let writer = admin(&fx.state).await;
    let reader = tenant_user(&fx.state, "lettore", vec![(Module::Phones, Level::Lettura)]).await;
    let page_uri = "/acme/admin/phones?scheda=impostazioni";
    let reply = page(&fx, page_uri, &writer).await;
    let token = prov::load_settings(&context(&fx.state).db)
        .await
        .unwrap()
        .token;
    let html = &reply.body;
    assert!(
        html.contains(&format!("https://pbx.example.it/_prov/{token}/")),
        "{html}"
    );
    assert!(html.contains("data-copy-target=\"prov-url\""), "{html}");
    assert!(html.contains(ROTATE_CONFIRM), "{html}");
    assert!(html.contains(ROTATE_IMMEDIATE), "{html}");

    let reply = page(&fx, page_uri, &reader).await;
    let html = &reply.body;
    assert!(!html.contains(&token), "{html}");
    assert!(!html.contains("data-copy-target=\"prov-url\""), "{html}");
    assert!(!html.contains(ROTATE_CONFIRM), "{html}");
    assert!(
        html.contains("https://pbx.example.it/_prov/********/"),
        "{html}"
    );

    // Rotazione con il periodo di grazia, poi immediata.
    let reply = call_as(
        &fx,
        "provisioning_rotate",
        "tenant=acme&immediate=false",
        &writer,
    )
    .await;
    assert!(reply.ok(), "{}", reply.body);
    assert_eq!(
        reply.location.as_deref(),
        Some("/acme/admin/phones?scheda=impostazioni&esito=url_nuovo")
    );
    let settings = prov::load_settings(&context(&fx.state).db).await.unwrap();
    assert_ne!(settings.token, token);
    assert_eq!(settings.previous_token.as_deref(), Some(token.as_str()));
    let reply = call_as(
        &fx,
        "provisioning_rotate",
        "tenant=acme&immediate=true",
        &writer,
    )
    .await;
    assert!(reply.ok(), "{}", reply.body);
    let settings = prov::load_settings(&context(&fx.state).db).await.unwrap();
    assert!(settings.previous_token.is_none(), "{settings:?}");
    let reply = call_as(&fx, "provisioning_rotate", "tenant=acme", &reader).await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN, "{}", reply.body);

    // Impostazioni validate con i testi condivisi.
    let reply = call_as(
        &fx,
        "provisioning_settings_save",
        "tenant=acme&sip_host=&resync_min=5&language=it&networks=",
        &writer,
    )
    .await;
    assert_eq!(
        reply.error(),
        (Some("resync_min".into()), INVALID_RESYNC.into())
    );
    let reply = call_as(
        &fx,
        "provisioning_settings_save",
        "tenant=acme&sip_host=sip.acme.it&resync_min=30&language=en&networks=192.168.1.0%2F24",
        &writer,
    )
    .await;
    assert!(reply.ok(), "{}", reply.body);
    let settings = prov::load_settings(&context(&fx.state).db).await.unwrap();
    assert_eq!(settings.resync_min, 30);
    assert_eq!(settings.networks, vec!["192.168.1.0/24".to_string()]);
}

#[tokio::test]
async fn lan_card_shows_tftp_url_and_dhcp_guide() {
    use yggdrasil_telephony::provisioning::tftp::TftpConfig;
    let fx = fixture().await;
    configure_platform(&fx).await;
    let writer = admin(&fx.state).await;
    let reader = tenant_user(&fx.state, "lettore", vec![(Module::Phones, Level::Lettura)]).await;
    let uri = "/acme/admin/phones?scheda=impostazioni";
    let token = prov::load_settings(&context(&fx.state).db)
        .await
        .unwrap()
        .token;

    // TFTP spento dalla piattaforma: la nota, nessun URL TFTP, la guida HTTPS.
    let html = page(&fx, uri, &writer).await.body;
    for expected in [LAN_CARD_TITLE, DHCP_GUIDE_TITLE, TFTP_OFF_NOTE, TO_VERIFY] {
        assert!(html.contains(expected), "{expected}: {html}");
    }
    assert!(!html.contains("tftp://"), "{html}");
    assert!(html.contains(&format!("https://pbx.example.it/_prov/{token}/")));

    // Acceso: URL con il token a chi scrive, mascherato a chi legge.
    fx.state.tftp.config.send_replace(TftpConfig {
        enabled: true,
        port: 6969,
        ..Default::default()
    });
    let html = page(&fx, uri, &writer).await.body;
    assert!(!html.contains(TFTP_OFF_NOTE), "{html}");
    assert!(
        html.contains(&format!("tftp://pbx.example.it:6969/{token}/")),
        "{html}"
    );
    assert!(html.contains("data-copy-target=\"tftp-url\""), "{html}");
    // La guida porta le righe del TFTP con «Da verificare».
    assert!(html.matches(TO_VERIFY).count() >= 2, "{html}");

    let html = page(&fx, uri, &reader).await.body;
    assert!(!html.contains(&token), "{html}");
    assert!(
        html.contains("tftp://pbx.example.it:6969/********/"),
        "{html}"
    );
    assert!(!html.contains("data-copy-target=\"tftp-url\""), "{html}");
    assert!(
        html.contains(LAN_CARD_TITLE) && html.contains(TO_VERIFY),
        "{html}"
    );
}

#[tokio::test]
async fn add_from_unknown_prefills_the_form() {
    let fx = fixture().await;
    let cookie = admin(&fx.state).await;
    prov::note_unknown(
        &context(&fx.state).db,
        &Mac::parse(MAC_A).unwrap(),
        "192.0.2.50",
        "805ec0aa1601.cfg",
        "Yealink SIP-T54W 96.86.0.100 80:5e:c0:aa:16:01",
        mongodb::bson::DateTime::now(),
    )
    .await
    .unwrap();
    let reply = page(&fx, "/acme/admin/phones?scheda=sconosciuti", &cookie).await;
    let html = &reply.body;
    let href =
        "/acme/admin/phones/new?mac=80%3A5e%3Ac0%3Aaa%3A16%3A01&amp;vendor=yealink&amp;model=T54W";
    assert!(html.contains(href), "{html}");
    assert!(html.contains("192.0.2.50"), "{html}");

    let reply = page(
        &fx,
        "/acme/admin/phones/new?mac=80%3A5e%3Ac0%3Aaa%3A16%3A01&vendor=yealink&model=T54W",
        &cookie,
    )
    .await;
    let html = &reply.body;
    assert!(html.contains(&format!("value=\"{MAC_A}\"")), "{html}");
    assert!(html.contains("value=\"T54W\" selected"), "{html}");
}

#[tokio::test]
async fn platform_page_validates_and_confirms_plain_http() {
    let fx = fixture().await;
    let reply = page(&fx, "/platform/admin/provisioning", &fx.platform).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let html = &reply.body;
    for expected in [
        ">Provisioning</h1>",
        "href=\"/platform/admin/provisioning\"",
        "Consenti l'HTTP in chiaro…",
        "Consentire l'HTTP in chiaro?",
        PLAIN_HTTP_WARNING,
        "data-name=\"PlainHttpWarning\"",
    ] {
        assert!(html.contains(expected), "{expected}: {html}");
    }
    let reply = call_platform(
        &fx,
        "platform_provisioning_save",
        "public_url=ftp%3A%2F%2Fpbx&sip_host=&allow_plain_http=false",
    )
    .await;
    assert_eq!(
        reply.error(),
        (Some("public_url".into()), INVALID_PUBLIC_URL.into())
    );
    configure_platform(&fx).await;
    let saved = prov::load_platform(&fx.state.mongo.control())
        .await
        .unwrap();
    assert_eq!(saved.public_url.as_deref(), Some("https://pbx.example.it"));
    // Senza l'indirizzo del client la modifica si rifiuta.
    let reply = send(
        &fx,
        axum::http::Request::builder()
            .method("POST")
            .uri("/api/platform_provisioning_save")
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
            .header(header::COOKIE, &fx.platform)
            .body(axum::body::Body::from(
                "public_url=&sip_host=&allow_plain_http=true",
            ))
            .unwrap(),
    )
    .await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN, "{}", reply.body);
    // Una sessione del tenant non apre la pagina.
    let tenant = admin(&fx.state).await;
    let reply = page(&fx, "/platform/admin/provisioning", &tenant).await;
    assert_ne!(reply.status, StatusCode::OK, "{}", reply.body);
}

#[tokio::test]
async fn security_page_shows_provisioning_service_and_rule() {
    let fx = fixture().await;
    let reply = page(&fx, "/platform/admin/security", &fx.platform).await;
    let html = &reply.body;
    assert!(html.contains("Provisioning dei telefoni"), "{html}");
    assert!(html.contains("Scansione del provisioning"), "{html}");
    assert!(html.contains("name=\"prov_scan_threshold\""), "{html}");
    // L'accesso del provisioning si cambia dalla pagina.
    let reply = call_platform(
        &fx,
        "platform_security_access_set",
        "service=provisioning&access=tutti",
    )
    .await;
    assert!(reply.ok(), "{} {}", reply.status, reply.body);
}

#[tokio::test]
async fn extension_page_lists_phones_only_with_phones_elenco() {
    let fx = fixture().await;
    let cookie = admin(&fx.state).await;
    extension(&fx.state, "100", 2, false).await;
    let reply = call_as(
        &fx,
        "phone_create",
        &phone_body(MAC_A, "T54W", "100", ""),
        &cookie,
    )
    .await;
    assert!(reply.ok(), "{}", reply.body);
    let reply = page(&fx, "/acme/admin/extensions/100", &cookie).await;
    assert!(reply.body.contains("Telefoni assegnati"), "{}", reply.body);
    assert!(reply.body.contains(MAC_A), "{}", reply.body);
    let without = tenant_user(
        &fx.state,
        "senza",
        vec![(Module::Extensions, Level::Scrittura)],
    )
    .await;
    let reply = page(&fx, "/acme/admin/extensions/100", &without).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert!(!reply.body.contains("Telefoni assegnati"), "{}", reply.body);
    assert!(!reply.body.contains(MAC_A), "{}", reply.body);
}

/// Percent-encoding di un valore per un corpo `application/x-www-form-urlencoded`.
fn enc(value: &str) -> String {
    value
        .bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
                (b as char).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect()
}

/// Righe dell'editor dei tasti come JSON (`KeyRow`).
fn keys_payload(rows: &[(u8, u16, &str, &str, &str)]) -> String {
    let rows: Vec<serde_json::Value> = rows
        .iter()
        .map(|(module, index, kind, value, label)| {
            serde_json::json!({
                "module": module, "index": index, "kind": kind, "value": value, "label": label
            })
        })
        .collect();
    enc(&serde_json::Value::Array(rows).to_string())
}

fn key_errors(reply: &Reply) -> Vec<(u8, u16, String)> {
    let value: serde_json::Value = serde_json::from_str(&reply.body)
        .unwrap_or_else(|error| panic!("{error}: {} {}", reply.status, reply.body));
    value
        .as_array()
        .unwrap_or_else(|| panic!("{}", reply.body))
        .iter()
        .map(|row| {
            (
                row["module"].as_u64().unwrap() as u8,
                row["index"].as_u64().unwrap() as u16,
                row["message"].as_str().unwrap().to_string(),
            )
        })
        .collect()
}

#[tokio::test]
async fn templates_tab_and_editor_validate_like_the_rest() {
    let fx = fixture().await;
    let cookie = admin(&fx.state).await;
    extension(&fx.state, "101", 1, false).await;

    let reply = page(&fx, "/acme/admin/phones?scheda=modelli", &cookie).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let html = &reply.body;
    assert!(html.contains(&format!(">{TAB_TEMPLATES}<")), "{html}");
    assert!(html.contains("data-name=\"TemplatesTab\""), "{html}");
    assert!(
        html.contains("href=\"/acme/admin/phones/templates/yealink/T54W\""),
        "{html}"
    );
    // Le basi DECT non hanno tasti: nessun modello dei tasti.
    assert!(!html.contains("/templates/yealink/W70B"), "{html}");
    let other = tenant_user(
        &fx.state,
        "mario",
        vec![(Module::Extensions, Level::Scrittura)],
    )
    .await;
    let reply = page(&fx, "/acme/admin/phones/templates/yealink/T54W", &other).await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN, "{}", reply.body);
    let reply = call_as(&fx, "phone_key_templates", "tenant=acme", &other).await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN, "{}", reply.body);

    // L'editor: una riga per posizione, «Tasto N».
    let reply = page(&fx, "/acme/admin/phones/templates/yealink/T54W", &cookie).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let html = &reply.body;
    // Modello vuoto: tutte le posizioni aperte.
    for expected in [
        "Tasto 1",
        "Tasto 27",
        SHOW_USED_POSITIONS,
        "data-name=\"KeysEditor\"",
    ] {
        assert!(html.contains(expected), "{expected}: {html}");
    }

    // La stessa validazione della REST, errore sulla riga giusta.
    let body = format!(
        "tenant=acme&vendor=yealink&model=T54W&payload={}",
        keys_payload(&[
            (0, 1, "blf", "101", ""),
            (0, 3, "blf", "999", ""),
            (0, 20, "line", "17", ""),
        ])
    );
    let reply = call_as(&fx, "phone_key_template_save", &body, &cookie).await;
    assert_eq!(
        key_errors(&reply),
        vec![
            (0, 3, KEY_EXTENSION_MISSING.to_string()),
            (0, 20, KEY_LINE_MISSING.to_string()),
        ],
        "{}",
        reply.body
    );
    // Grandstream: un tasto «linea» solo sui VPK fissi (V3).
    let body = format!(
        "tenant=acme&vendor=grandstream&model=GRP2614&payload={}",
        keys_payload(&[(0, 2, "line", "1", ""), (0, 5, "line", "1", "")])
    );
    let reply = call_as(&fx, "phone_key_template_save", &body, &cookie).await;
    assert_eq!(
        key_errors(&reply),
        vec![(0, 5, KEY_LINE_NOT_ALLOWED.to_string())],
        "{}",
        reply.body
    );
    let body = format!(
        "tenant=acme&vendor=yealink&model=T54W&payload={}",
        keys_payload(&[
            (0, 1, "blf", "101", "Mario"),
            (0, 2, "service", "voicemail", ""),
            (1, 4, "speed_dial", "+390212345678", ""),
        ])
    );
    let reply = call_as(&fx, "phone_key_template_save", &body, &cookie).await;
    assert!(reply.ok(), "{} {}", reply.status, reply.body);
    let saved = prov::get_template(&context(&fx.state).db, prov::Vendor::Yealink, "T54W")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(saved.keys.len(), 3);
    assert_eq!(saved.keys[0].label.as_deref(), Some("Mario"));
    let reply = call_as(&fx, "phone_key_templates", "tenant=acme", &cookie).await;
    assert!(
        reply.body.contains("\"model\":\"T54W\",\"keys\":3"),
        "{}",
        reply.body
    );
    // Una base DECT non ha un modello dei tasti.
    let body = format!(
        "tenant=acme&vendor=yealink&model=W70B&payload={}",
        keys_payload(&[])
    );
    let reply = call_as(&fx, "phone_key_template_save", &body, &cookie).await;
    assert_eq!(
        reply.error(),
        (Some("model".into()), INVALID_TEMPLATE_MODEL.into())
    );
    // Il lettore vede, non salva né cancella.
    let reader = tenant_user(&fx.state, "lettore", vec![(Module::Phones, Level::Lettura)]).await;
    let reply = page(&fx, "/acme/admin/phones/templates/yealink/T54W", &reader).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    // Con tasti salvati le righe vuote sono compresse.
    assert!(reply.body.contains(SHOW_ALL_POSITIONS), "{}", reply.body);
    let body = format!(
        "tenant=acme&vendor=yealink&model=T54W&payload={}",
        keys_payload(&[])
    );
    let reply = call_as(&fx, "phone_key_template_save", &body, &reader).await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN, "{}", reply.body);
    let reply = call_as(
        &fx,
        "phone_key_template_delete",
        "tenant=acme&vendor=yealink&model=T54W",
        &reader,
    )
    .await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN, "{}", reply.body);
    let reply = call_as(
        &fx,
        "phone_key_template_delete",
        "tenant=acme&vendor=yealink&model=T54W",
        &cookie,
    )
    .await;
    assert!(reply.ok(), "{} {}", reply.status, reply.body);
    assert!(
        prov::get_template(&context(&fx.state).db, prov::Vendor::Yealink, "T54W")
            .await
            .unwrap()
            .is_none()
    );
}

#[tokio::test]
async fn keys_tab_inherit_custom_copy_and_warnings() {
    let fx = fixture().await;
    let cookie = admin(&fx.state).await;
    extension(&fx.state, "100", 1, false).await;
    extension(&fx.state, "101", 1, false).await;
    let reply = call_as(
        &fx,
        "phone_create",
        &phone_body(MAC_A, "T54W", "100", ""),
        &cookie,
    )
    .await;
    assert!(reply.ok(), "{}", reply.body);
    // Modello del tenant con un BLF e il codice delle code (il tenant non
    // ha code: avviso).
    let body = format!(
        "tenant=acme&vendor=yealink&model=T54W&payload={}",
        keys_payload(&[
            (0, 2, "blf", "101", ""),
            (0, 3, "service", "queue_toggle", ""),
        ])
    );
    let reply = call_as(&fx, "phone_key_template_save", &body, &cookie).await;
    assert!(reply.ok(), "{} {}", reply.status, reply.body);

    let uri = format!("/acme/admin/phones/{MAC_A}?scheda=tasti");
    let reply = page(&fx, &uri, &cookie).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let html = &reply.body;
    for expected in [
        format!(">{TAB_KEYS}<"),
        KEYS_INHERIT.to_string(),
        KEYS_CUSTOM.to_string(),
        KEYS_COPY_TEMPLATE.to_string(),
        format!("Tasto 3: {WARNING_QUEUE_CODE_WITHOUT_QUEUES}"),
        "data-name=\"EffectiveKeys\"".to_string(),
    ] {
        let escaped = expected.replace('\'', "&#x27;");
        assert!(
            html.contains(&expected) || html.contains(&escaped),
            "{expected}: {html}"
        );
    }
    let reply = call_as(&fx, "phone_keys", "tenant=acme&mac=805ec0aa1601", &cookie).await;
    assert!(
        reply.body.contains("\"mode\":\"inherit\""),
        "{}",
        reply.body
    );

    // «Personalizza partendo dal modello» copia i tasti nel telefono.
    let reply = call_as(
        &fx,
        "phone_keys_save",
        &format!(
            "tenant=acme&mac=805ec0aa1601&mode=copy&payload={}",
            keys_payload(&[])
        ),
        &cookie,
    )
    .await;
    assert!(reply.ok(), "{} {}", reply.status, reply.body);
    let phone = prov::find_phone(&context(&fx.state).db, &Mac::parse(MAC_A).unwrap())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(phone.keys.as_ref().map(Vec::len), Some(2));
    // Tasti propri con un errore sulla riga, poi validi.
    let reply = call_as(
        &fx,
        "phone_keys_save",
        &format!(
            "tenant=acme&mac=805ec0aa1601&mode=custom&payload={}",
            keys_payload(&[(0, 5, "blf", "999", "")])
        ),
        &cookie,
    )
    .await;
    assert_eq!(
        key_errors(&reply),
        vec![(0, 5, KEY_EXTENSION_MISSING.to_string())]
    );
    let reply = call_as(
        &fx,
        "phone_keys_save",
        &format!(
            "tenant=acme&mac=805ec0aa1601&mode=custom&payload={}",
            keys_payload(&[(0, 5, "blf", "101", "Anna")])
        ),
        &cookie,
    )
    .await;
    assert!(reply.ok(), "{} {}", reply.status, reply.body);
    // L'interno sparisce: il tasto è orfano e la pagina lo dice.
    yggdrasil_server::services::extensions::delete_extension(&fx.state, &context(&fx.state), "101")
        .await
        .unwrap();
    let reply = page(&fx, &uri, &cookie).await;
    assert!(
        reply
            .body
            .contains(&format!("Tasto 5: {WARNING_ORPHAN_KEY}")),
        "{}",
        reply.body
    );
    // Di nuovo come il modello.
    let reply = call_as(
        &fx,
        "phone_keys_save",
        &format!(
            "tenant=acme&mac=805ec0aa1601&mode=inherit&payload={}",
            keys_payload(&[])
        ),
        &cookie,
    )
    .await;
    assert!(reply.ok(), "{} {}", reply.status, reply.body);
    let phone = prov::find_phone(&context(&fx.state).db, &Mac::parse(MAC_A).unwrap())
        .await
        .unwrap()
        .unwrap();
    assert!(phone.keys.is_none());
    // Solo con `Scrittura`.
    let reader = tenant_user(&fx.state, "lettore", vec![(Module::Phones, Level::Lettura)]).await;
    let reply = call_as(
        &fx,
        "phone_keys_save",
        &format!(
            "tenant=acme&mac=805ec0aa1601&mode=inherit&payload={}",
            keys_payload(&[])
        ),
        &reader,
    )
    .await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN, "{}", reply.body);
}

#[tokio::test]
async fn dect_lines_modules_and_overrides_from_the_page() {
    let fx = fixture().await;
    let cookie = admin(&fx.state).await;
    let first = extension(&fx.state, "100", 1, false).await;
    let second = extension(&fx.state, "101", 1, false).await;
    extension(&fx.state, "102", 1, false).await;
    // W70B con due portatili.
    let body = format!(
        "{}&extra_lines={}",
        phone_body(MAC_A, "W70B", "100", "Magazzino"),
        enc("2=101")
    );
    let reply = call_as(&fx, "phone_create", &body, &cookie).await;
    assert!(reply.ok(), "{} {}", reply.status, reply.body);
    let reply = page(&fx, &format!("/acme/admin/phones/{MAC_A}"), &cookie).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let html = &reply.body;
    assert!(html.contains("Portatile 2"), "{html}");
    assert!(
        !html.contains(&first),
        "password della linea 1 nella pagina"
    );
    assert!(
        !html.contains(&second),
        "password della linea 2 nella pagina"
    );
    // Un PUT dalla pagina senza i campi nuovi non li perde.
    let reply = call_as(
        &fx,
        "phone_update",
        &phone_body(MAC_A, "W70B", "100", "Magazzino nord"),
        &cookie,
    )
    .await;
    assert!(reply.ok(), "{} {}", reply.status, reply.body);
    let phone = prov::find_phone(&context(&fx.state).db, &Mac::parse(MAC_A).unwrap())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(phone.extra_lines.len(), 1);
    assert_eq!(phone.extra_lines[0].extension, "101");
    // Linee, override: aggiunte e cambiate.
    let body = format!(
        "{}&extra_lines={}&override_language=en&override_timezone=&override_time_format=h12&override_ringtone=",
        phone_body(MAC_A, "W70B", "100", ""),
        enc("2=101,3=102")
    );
    let reply = call_as(&fx, "phone_update", &body, &cookie).await;
    assert!(reply.ok(), "{} {}", reply.status, reply.body);
    let phone = prov::find_phone(&context(&fx.state).db, &Mac::parse(MAC_A).unwrap())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(phone.extra_lines.len(), 2);
    assert_eq!(
        phone.overrides.time_format,
        Some(yggdrasil_telephony::provisioning::TimeFormat::H12)
    );
    assert_eq!(
        phone.overrides.language,
        Some(yggdrasil_telephony::provisioning::ProvLanguage::En)
    );
    assert!(phone.overrides.ringtone.is_none());
    // Un gruppo di override parziale tiene i valori salvati degli altri.
    let body = format!(
        "{}&override_timezone={}",
        phone_body(MAC_A, "W70B", "100", ""),
        enc("Europe/Rome")
    );
    let reply = call_as(&fx, "phone_update", &body, &cookie).await;
    assert!(reply.ok(), "{} {}", reply.status, reply.body);
    let phone = prov::find_phone(&context(&fx.state).db, &Mac::parse(MAC_A).unwrap())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(phone.overrides.timezone.as_deref(), Some("Europe/Rome"));
    assert_eq!(
        phone.overrides.time_format,
        Some(yggdrasil_telephony::provisioning::TimeFormat::H12)
    );
    assert_eq!(
        phone.overrides.language,
        Some(yggdrasil_telephony::provisioning::ProvLanguage::En)
    );
    assert!(phone.overrides.ringtone.is_none());
    // Moduli di espansione su un fisso, oltre il massimo: errore del campo.
    let reply = call_as(
        &fx,
        "phone_create",
        &format!("{}&expansion_modules=2", phone_body(MAC_B, "T54W", "", "")),
        &cookie,
    )
    .await;
    assert!(reply.ok(), "{} {}", reply.status, reply.body);
    let phone = prov::find_phone(&context(&fx.state).db, &Mac::parse(MAC_B).unwrap())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(phone.expansion_modules, 2);
    let reply = call_as(
        &fx,
        "phone_update",
        &format!("{}&expansion_modules=9", phone_body(MAC_B, "T54W", "", "")),
        &cookie,
    )
    .await;
    assert_eq!(reply.error().0.as_deref(), Some("expansion_modules"));
    let reply = page(&fx, &format!("/acme/admin/phones/{MAC_B}"), &cookie).await;
    assert!(
        reply.body.contains("Moduli di espansione"),
        "{}",
        reply.body
    );
    assert!(
        reply.body.contains("Impostazioni effettive"),
        "{}",
        reply.body
    );
}

#[tokio::test]
async fn settings_tab_has_timezone_time_format_and_ringtone() {
    let fx = fixture().await;
    configure_platform(&fx).await;
    let cookie = admin(&fx.state).await;
    let reply = page(&fx, "/acme/admin/phones?scheda=impostazioni", &cookie).await;
    let html = &reply.body;
    for expected in [
        "Fuso orario dei telefoni",
        "Formato dell&#x27;ora",
        "Suoneria",
        "Come il tenant",
        "Non gestito",
    ] {
        assert!(
            html.contains(expected) || html.contains(&expected.replace("&#x27;", "'")),
            "{expected}: {html}"
        );
    }
    let reply = call_as(
        &fx,
        "provisioning_settings_save",
        "tenant=acme&sip_host=&resync_min=60&language=it&networks=&timezone=Europe%2FRome&time_format=h12&ringtone=ring2",
        &cookie,
    )
    .await;
    assert!(reply.ok(), "{} {}", reply.status, reply.body);
    let settings = prov::load_settings(&context(&fx.state).db).await.unwrap();
    assert_eq!(settings.timezone.as_deref(), Some("Europe/Rome"));
    assert_eq!(
        settings.time_format,
        Some(yggdrasil_telephony::provisioning::TimeFormat::H12)
    );
    assert_eq!(
        settings.ringtone,
        yggdrasil_telephony::provisioning::Ringtone::Ring2
    );
    let reply = call_as(
        &fx,
        "provisioning_settings_save",
        "tenant=acme&sip_host=&resync_min=60&language=it&networks=&ringtone=ring9",
        &cookie,
    )
    .await;
    assert_eq!(
        reply.error(),
        (Some("ringtone".into()), INVALID_RINGTONE.into())
    );
    // Senza i campi nuovi le scelte salvate restano.
    let reply = call_as(
        &fx,
        "provisioning_settings_save",
        "tenant=acme&sip_host=&resync_min=30&language=it&networks=",
        &cookie,
    )
    .await;
    assert!(reply.ok(), "{} {}", reply.status, reply.body);
    let settings = prov::load_settings(&context(&fx.state).db).await.unwrap();
    assert_eq!(
        settings.ringtone,
        yggdrasil_telephony::provisioning::Ringtone::Ring2
    );
}

#[tokio::test]
async fn models_come_from_the_server() {
    let fx = fixture().await;
    let cookie = admin(&fx.state).await;
    let reply = call_as(&fx, "phone_models", "tenant=acme", &cookie).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let models: Vec<serde_json::Value> = serde_json::from_str(&reply.body).unwrap();
    let served: Vec<(String, String)> = models
        .iter()
        .map(|m| {
            (
                m["vendor"].as_str().unwrap().to_string(),
                m["model"].as_str().unwrap().to_string(),
            )
        })
        .collect();
    let domain: Vec<(String, String)> = prov::MODELS
        .iter()
        .map(|info| {
            let vendor = serde_json::to_value(info.vendor).unwrap();
            (vendor.as_str().unwrap().to_string(), info.model.to_string())
        })
        .collect();
    assert_eq!(served, domain);
    let w70b = models.iter().find(|m| m["model"] == "W70B").unwrap();
    assert_eq!(w70b["dect"], true);
    let other = tenant_user(
        &fx.state,
        "mario",
        vec![(Module::Extensions, Level::Scrittura)],
    )
    .await;
    let reply = call_as(&fx, "phone_models", "tenant=acme", &other).await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN, "{}", reply.body);
}

/// «Personalizza partendo dal modello» con un tasto del modello che il
/// telefono non usa (modulo 1 su un T54W senza moduli, che seguendo il
/// modello salta con `modulo_non_montato`): copia solo i tasti che il
/// telefono usa e torna alla pagina con le posizioni non copiate e il
/// motivo (`non_copiati`), che la scheda «Tasti» mostra come avviso.
#[tokio::test]
async fn copy_from_template_skips_the_keys_the_phone_does_not_use() {
    let fx = fixture().await;
    let cookie = admin(&fx.state).await;
    extension(&fx.state, "100", 1, false).await;
    extension(&fx.state, "101", 1, false).await;
    let reply = call_as(
        &fx,
        "phone_create",
        &phone_body(MAC_A, "T54W", "100", ""),
        &cookie,
    )
    .await;
    assert!(reply.ok(), "{}", reply.body);
    let body = format!(
        "tenant=acme&vendor=yealink&model=T54W&payload={}",
        keys_payload(&[(0, 2, "blf", "101", ""), (1, 3, "blf", "101", "")])
    );
    let reply = call_as(&fx, "phone_key_template_save", &body, &cookie).await;
    assert!(reply.ok(), "{} {}", reply.status, reply.body);
    let reply = call_as(
        &fx,
        "phone_keys_save",
        &format!(
            "tenant=acme&mac=805ec0aa1601&mode=copy&payload={}",
            keys_payload(&[])
        ),
        &cookie,
    )
    .await;
    assert!(reply.ok(), "{} {}", reply.status, reply.body);
    let skipped = yggdrasil_ui::phones::skipped_query(&[yggdrasil_ui::server::KeyErrorRow {
        module: 1,
        index: 3,
        message: yggdrasil_ui::phones::KEY_POSITION_MISSING.to_string(),
    }]);
    assert_eq!(
        reply.location.as_deref(),
        Some(
            format!(
                "/acme/admin/phones/80:5e:c0:aa:16:01?scheda=tasti&esito=tasti_salvati&non_copiati={skipped}"
            )
            .as_str()
        )
    );
    let phone = prov::find_phone(&context(&fx.state).db, &Mac::parse(MAC_A).unwrap())
        .await
        .unwrap()
        .unwrap();
    let keys = phone.keys.expect("tasti propri");
    assert_eq!(
        keys.iter().map(|k| (k.module, k.index)).collect::<Vec<_>>(),
        vec![(0, 2)]
    );
    // Tutti i tasti usati: nessun `non_copiati`.
    let body = format!(
        "tenant=acme&vendor=yealink&model=T54W&payload={}",
        keys_payload(&[(0, 2, "blf", "101", "")])
    );
    let reply = call_as(&fx, "phone_key_template_save", &body, &cookie).await;
    assert!(reply.ok(), "{} {}", reply.status, reply.body);
    let reply = call_as(
        &fx,
        "phone_keys_save",
        &format!(
            "tenant=acme&mac=805ec0aa1601&mode=copy&payload={}",
            keys_payload(&[])
        ),
        &cookie,
    )
    .await;
    assert_eq!(
        reply.location.as_deref(),
        Some("/acme/admin/phones/80:5e:c0:aa:16:01?scheda=tasti&esito=tasti_salvati")
    );
}

// ------------------------------------- file personalizzati e firmware ----

use yggdrasil_ui::phones as texts;

/// Testo che sta solo nella sorgente del template.
const SECRET_SOURCE: &str = "segreto-della-sorgente";
const EDITOR: &str = "/acme/admin/phones/files/yealink/T54W";

/// Provisioning configurato, un interno `201` con un telefono T54W (MAC_A):
/// il cookie dell'amministratore e la password SIP.
/// Il telefono `MAC_A` scarica il suo file dalla rotta pubblica.
async fn phone_fetch(fx: &Fixture) {
    yggdrasil_server::provisioning::rebuild_index(&fx.state)
        .await
        .unwrap();
    let token = prov::load_settings(&context(&fx.state).db)
        .await
        .unwrap()
        .token;
    let mut request = axum::http::Request::builder()
        .uri(format!("/_prov/{token}/805ec0aa1601.cfg"))
        .body(axum::body::Body::empty())
        .unwrap();
    request
        .extensions_mut()
        .insert(ClientAddr("203.0.113.10".parse::<IpAddr>().unwrap()));
    request
        .extensions_mut()
        .insert(yggdrasil_server::ClientScheme::Https);
    let response = yggdrasil_server::provisioning::plain_app(fx.state.clone())
        .oneshot(request)
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
}

/// Ruling 14 (revisione finale, I1): nella pagina del telefono il file
/// personalizzato è nell'anteprima solo per chi ha `Phones: Scrittura`;
/// con `Lettura` il file generato e il testo condiviso.
#[tokio::test]
async fn phone_preview_applies_template_only_for_writers() {
    let fx = fixture().await;
    let (cookie, _) = phone_setup(&fx).await;
    let reader = tenant_user(&fx.state, "lettore", vec![(Module::Phones, Level::Lettura)]).await;
    let marker = "pin-scritto-a-mano-4711";
    let reply = call_as(
        &fx,
        "phone_file_save",
        &file_body("extra", &format!("custom.pin = {marker}\n")),
        &cookie,
    )
    .await;
    assert!(reply.ok(), "{} {}", reply.status, reply.body);
    let query = "tenant=acme&mac=805ec0aa1601";
    let full = json(&call_as(&fx, "phone_get", query, &cookie).await);
    assert!(full["preview"].as_str().unwrap().contains(marker), "{full}");
    assert_eq!(full["preview_without_template"], false);
    let read = json(&call_as(&fx, "phone_get", query, &reader).await);
    let text = read["preview"].as_str().unwrap();
    assert!(!text.contains(marker), "{text}");
    assert!(text.contains("********"), "{text}");
    assert_eq!(read["preview_without_template"], true);
    let uri = format!("/acme/admin/phones/{MAC_A}");
    let html = page(&fx, &uri, &reader).await.body;
    assert!(html.contains(texts::PREVIEW_WITHOUT_TEMPLATE), "{html}");
    assert!(!html.contains(marker), "{html}");
    let html = page(&fx, &uri, &cookie).await.body;
    assert!(!html.contains(texts::PREVIEW_WITHOUT_TEMPLATE), "{html}");
    assert!(html.contains(marker), "{html}");
}

async fn phone_setup(fx: &Fixture) -> (String, String) {
    configure_platform(fx).await;
    let cookie = admin(&fx.state).await;
    let password = extension(&fx.state, "201", 2, false).await;
    let reply = call_as(
        fx,
        "phone_create",
        &phone_body(MAC_A, "T54W", "201", "Banco"),
        &cookie,
    )
    .await;
    assert!(reply.ok(), "{} {}", reply.status, reply.body);
    (cookie, password)
}

fn file_body(mode: &str, source: &str) -> String {
    format!(
        "tenant=acme&vendor=yealink&model=T54W&mode={mode}&source={}",
        enc(source)
    )
}

fn json(reply: &Reply) -> serde_json::Value {
    serde_json::from_str(&reply.body)
        .unwrap_or_else(|error| panic!("{error}: {} {}", reply.status, reply.body))
}

/// Errori per riga di un esito o di un'anteprima: `(riga, messaggio)`.
fn line_errors(value: &serde_json::Value) -> Vec<(Option<u64>, String)> {
    value["errors"]
        .as_array()
        .unwrap_or_else(|| panic!("{value}"))
        .iter()
        .map(|row| {
            (
                row["line"].as_u64(),
                row["message"].as_str().unwrap().to_string(),
            )
        })
        .collect()
}

#[tokio::test]
async fn files_tab_and_editor_keep_the_source_to_writers() {
    let fx = fixture().await;
    let (cookie, _) = phone_setup(&fx).await;

    // Nessun template: il modello in uso con il file generato.
    let reply = page(&fx, "/acme/admin/phones?scheda=file", &cookie).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    for expected in [
        format!(">{}<", texts::TAB_FILES),
        format!(">{}<", texts::TAB_FIRMWARE),
        "data-name=\"FilesTab\"".to_string(),
        texts::MODE_GENERATED.to_string(),
        format!("href=\"{EDITOR}\""),
    ] {
        assert!(reply.body.contains(&expected), "{expected}: {}", reply.body);
    }

    let source = format!("{{# {SECRET_SOURCE} #}}\ncustom.mac = {{{{ phone.mac }}}}\n");
    let reply = call_as(
        &fx,
        "phone_file_save",
        &file_body("extra", &source),
        &cookie,
    )
    .await;
    assert!(reply.ok(), "{} {}", reply.status, reply.body);
    assert_eq!(
        reply.location.as_deref(),
        Some("/acme/admin/phones/files/yealink/T54W?esito=file_salvato"),
        "{}",
        reply.body
    );

    // Il lettore vede la riga, non la sorgente né l'editor.
    let reader = tenant_user(&fx.state, "lettore", vec![(Module::Phones, Level::Lettura)]).await;
    let reply = page(&fx, "/acme/admin/phones?scheda=file", &reader).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert!(
        reply.body.contains("data-name=\"FilesTab\""),
        "{}",
        reply.body
    );
    assert!(reply.body.contains(texts::MODE_EXTRA), "{}", reply.body);
    assert!(!reply.body.contains(SECRET_SOURCE), "{}", reply.body);
    assert!(!reply.body.contains(EDITOR), "{}", reply.body);
    let reply = page(&fx, EDITOR, &reader).await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN, "{}", reply.body);
    for (function, body) in [
        (
            "phone_file",
            "tenant=acme&vendor=yealink&model=T54W".to_string(),
        ),
        ("phone_file_save", file_body("extra", "# x")),
        ("phone_file_preview", file_body("extra", "# x") + "&mac="),
        (
            "phone_file_delete",
            "tenant=acme&vendor=yealink&model=T54W".to_string(),
        ),
    ] {
        let reply = call_as(&fx, function, &body, &reader).await;
        assert_eq!(
            reply.status,
            StatusCode::FORBIDDEN,
            "{function}: {}",
            reply.body
        );
    }
    // L'elenco con `Lettura` non porta la sorgente.
    let reply = call_as(&fx, "phone_files", "tenant=acme", &reader).await;
    assert!(reply.ok(), "{} {}", reply.status, reply.body);
    assert!(!reply.body.contains(SECRET_SOURCE), "{}", reply.body);
    // La pagina del telefono: il Badge, mai la sorgente.
    let reply = page(&fx, &format!("/acme/admin/phones/{MAC_A}"), &reader).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert!(
        reply.body.contains(texts::FILE_TEMPLATE_BADGE),
        "{}",
        reply.body
    );
    assert!(!reply.body.contains(SECRET_SOURCE), "{}", reply.body);

    // L'editor con `Scrittura`: modo, punto d'inserimento, variabili,
    // anteprima per il telefono di esempio o per un telefono vero.
    let reply = page(&fx, EDITOR, &cookie).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    for expected in [
        SECRET_SOURCE,
        texts::MODE_EXTRA,
        texts::MODE_REPLACE,
        "Le aggiunte vanno in fondo al file .cfg",
        texts::START_FROM_GENERATED,
        texts::RESET_TEMPLATE,
        texts::VARIABLES_LABEL,
        "phone.mac_colon",
        texts::SAMPLE_PHONE,
        texts::PREVIEW_BUTTON,
        MAC_A,
        "data-name=\"FileEditor\"",
    ] {
        assert!(reply.body.contains(expected), "{expected}: {}", reply.body);
    }
    // Fanvil e Poly: le aggiunte rimandano al «File intero».
    let reply = page(&fx, "/acme/admin/phones/files/poly/VVX450", &cookie).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert!(reply.body.contains("usa «File intero»"), "{}", reply.body);
    // Un modello fuori catalogo.
    let reply = call_as(
        &fx,
        "phone_file",
        "tenant=acme&vendor=yealink&model=T99",
        &cookie,
    )
    .await;
    assert!(reply.ok(), "{} {}", reply.status, reply.body);
    assert_eq!(reply.body, "null");
}

#[tokio::test]
async fn file_save_preview_and_reset_like_the_rest() {
    let fx = fixture().await;
    let (cookie, password) = phone_setup(&fx).await;
    let context = context(&fx.state);

    // Errore di sintassi: lo stesso errore per riga della REST, nulla salvato.
    let bad = "# riga uno\ncustom.x = {{ phone.mac }\n";
    let reply = call_as(&fx, "phone_file_save", &file_body("extra", bad), &cookie).await;
    assert!(reply.ok(), "{} {}", reply.status, reply.body);
    assert_eq!(reply.location, None);
    let ui_errors = line_errors(&json(&reply));
    assert!(!ui_errors.is_empty(), "{}", reply.body);
    let rest = yggdrasil_server::services::phones::put_file_template(
        &fx.state,
        &context,
        "admin",
        "yealink",
        "T54W",
        serde_json::from_value(serde_json::json!({"mode": "extra", "source": bad})).unwrap(),
    )
    .await;
    let Err(yggdrasil_server::services::ServiceError::TemplateErrors(rest_errors)) = rest else {
        panic!("{rest:?}");
    };
    let rest_errors: Vec<(Option<u64>, String)> = rest_errors
        .into_iter()
        .map(|error| (error.line.map(u64::from), error.message))
        .collect();
    assert_eq!(ui_errors, rest_errors);
    assert!(
        prov::file_templates::get_file_template(&context.db, prov::Vendor::Yealink, "T54W")
            .await
            .unwrap()
            .is_none()
    );
    // Il modo si convalida con i testi condivisi.
    let reply = call_as(&fx, "phone_file_save", &file_body("altro", "# x"), &cookie).await;
    assert_eq!(
        reply.error(),
        (Some("mode".into()), texts::INVALID_FILE_MODE.into())
    );

    // Anteprima per il telefono di esempio e per il telefono vero: le
    // password mascherate, mai quella vera.
    let source = "custom.pw = {{ lines[0].password }}\n";
    for mac in ["", MAC_A] {
        let body = format!("{}&mac={}", file_body("extra", source), enc(mac));
        let reply = call_as(&fx, "phone_file_preview", &body, &cookie).await;
        assert!(reply.ok(), "{} {}", reply.status, reply.body);
        let value = json(&reply);
        let text = value["text"].as_str().unwrap();
        assert!(text.contains("custom.pw = ********"), "{mac}: {text}");
        assert!(!text.contains(&password), "{mac}: {text}");
        assert!(!text.contains("campione-1"), "{mac}: {text}");
        assert!(line_errors(&value).is_empty(), "{}", reply.body);
    }
    // Un'anteprima con un errore: il file generato e l'errore con la riga.
    let body = format!("{}&mac=", file_body("extra", bad));
    let reply = call_as(&fx, "phone_file_preview", &body, &cookie).await;
    assert!(reply.ok(), "{} {}", reply.status, reply.body);
    assert!(!line_errors(&json(&reply)).is_empty(), "{}", reply.body);
    // Un telefono che non è del modello.
    let body = format!("{}&mac={}", file_body("extra", source), enc(MAC_B));
    let reply = call_as(&fx, "phone_file_preview", &body, &cookie).await;
    assert_eq!(
        reply.error().1,
        texts::PREVIEW_PHONE_MISSING,
        "{}",
        reply.body
    );

    // Un template che usa la seconda linea: salvato, con l'avviso per il
    // telefono vero (una linea sola), senza ritorno alla pagina.
    let source = format!("{{# {SECRET_SOURCE} #}}\ncustom.two = {{{{ lines[1].number }}}}\n");
    let reply = call_as(
        &fx,
        "phone_file_save",
        &file_body("extra", &source),
        &cookie,
    )
    .await;
    assert!(reply.ok(), "{} {}", reply.status, reply.body);
    assert_eq!(reply.location, None, "{}", reply.body);
    let value = json(&reply);
    assert!(line_errors(&value).is_empty(), "{}", reply.body);
    let warnings = value["warnings"].as_array().unwrap();
    assert!(
        warnings.iter().any(|w| w.as_str().unwrap().contains(MAC_A)),
        "{}",
        reply.body
    );
    // La pagina del telefono: l'avviso nuovo dopo che il telefono ha
    // scaricato il file (l'avviso viene da `last_error`, revisione finale
    // I2), mai la sorgente né la password.
    phone_fetch(&fx).await;
    let reply = page(&fx, &format!("/acme/admin/phones/{MAC_A}"), &cookie).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert!(
        reply.body.contains(texts::WARNING_TEMPLATE_INVALID),
        "{}",
        reply.body
    );
    assert!(!reply.body.contains(SECRET_SOURCE), "{}", reply.body);
    assert!(!reply.body.contains(&password), "{}", reply.body);
    // L'editor non porta la password.
    let reply = page(&fx, EDITOR, &cookie).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert!(!reply.body.contains(&password), "{}", reply.body);

    // Ripristino del file generato.
    let reply = call_as(
        &fx,
        "phone_file_delete",
        "tenant=acme&vendor=yealink&model=T54W",
        &cookie,
    )
    .await;
    assert!(reply.ok(), "{} {}", reply.status, reply.body);
    assert_eq!(
        reply.location.as_deref(),
        Some("/acme/admin/phones?scheda=file&esito=file_ripristinato")
    );
    assert!(
        prov::file_templates::get_file_template(&context.db, prov::Vendor::Yealink, "T54W")
            .await
            .unwrap()
            .is_none()
    );
    let reply = call_as(
        &fx,
        "phone_file_delete",
        "tenant=acme&vendor=yealink&model=T54W",
        &cookie,
    )
    .await;
    assert_eq!(reply.error().1, texts::FILE_TEMPLATE_MISSING);
    let reply = page(
        &fx,
        "/acme/admin/phones?scheda=file&esito=file_ripristinato",
        &cookie,
    )
    .await;
    assert!(reply.body.contains(texts::FILE_RESET), "{}", reply.body);
}

/// Due versioni del T54W nella libreria, «1.0» predefinita dalla
/// piattaforma.
async fn firmware_library(fx: &Fixture) {
    use prov::firmware_store;
    let control = fx.state.mongo.control();
    for (version, seed) in [("1.0", 'a'), ("2.0", 'b')] {
        let sha: String = std::iter::repeat_n(seed, 64).collect();
        firmware_store::insert_firmware(
            &control,
            &prov::FirmwareEntry {
                short_id: sha[..prov::SHORT_ID_LEN].to_string(),
                sha256: sha,
                vendor: prov::Vendor::Yealink,
                models: vec!["T54W".to_string()],
                version: version.to_string(),
                file_name: format!("T54W-{version}.rom"),
                size: 1024,
                uploaded_at: mongodb::bson::DateTime::now(),
                uploaded_by: "root".to_string(),
                note: None,
            },
        )
        .await
        .unwrap();
    }
    let library = firmware_store::list_firmware(&control).await.unwrap();
    let model = prov::find_model(prov::Vendor::Yealink, "T54W").unwrap();
    firmware_store::set_default(&control, model, Some("1.0"), &library)
        .await
        .unwrap();
}

#[tokio::test]
async fn firmware_tab_choice_and_back_to_the_platform() {
    let fx = fixture().await;
    let (cookie, _) = phone_setup(&fx).await;
    firmware_library(&fx).await;
    let context = context(&fx.state);

    let reader = tenant_user(&fx.state, "lettore", vec![(Module::Phones, Level::Lettura)]).await;
    let reply = page(&fx, "/acme/admin/phones?scheda=firmware", &reader).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    for expected in [
        "data-name=\"FirmwareTab\"",
        texts::NO_FIRMWARE_VENDOR,
        texts::CHOICE_PLATFORM,
        "T54W",
        "1.0",
    ] {
        assert!(reply.body.contains(expected), "{expected}: {}", reply.body);
    }
    let body = "tenant=acme&vendor=yealink&model=T54W&choice=off";
    let reply = call_as(&fx, "phone_firmware_choice", body, &reader).await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN, "{}", reply.body);

    // Una versione della libreria.
    let body = format!(
        "tenant=acme&vendor=yealink&model=T54W&choice={}",
        enc(&texts::choice_value("version", Some("2.0")))
    );
    let reply = call_as(&fx, "phone_firmware_choice", &body, &cookie).await;
    assert!(reply.ok(), "{} {}", reply.status, reply.body);
    assert_eq!(
        reply.location.as_deref(),
        Some("/acme/admin/phones?scheda=firmware&esito=firmware_scelto")
    );
    let reply = call_as(&fx, "phone_firmware", "tenant=acme", &cookie).await;
    assert!(reply.ok(), "{} {}", reply.status, reply.body);
    assert!(
        reply.body.contains("\"effective\":\"2.0\""),
        "{}",
        reply.body
    );
    // Il Select dello scrittore con le scelte.
    let reply = page(&fx, "/acme/admin/phones?scheda=firmware", &cookie).await;
    assert!(reply.body.contains(texts::CHOICE_OFF), "{}", reply.body);
    assert!(reply.body.contains("version:2.0"), "{}", reply.body);
    // Versione assente, valore malformato, Fanvil.
    for (body, message) in [
        (
            "tenant=acme&vendor=yealink&model=T54W&choice=version%3A9.9".to_string(),
            texts::INVALID_FIRMWARE_CHOICE,
        ),
        (
            "tenant=acme&vendor=yealink&model=T54W&choice=boh".to_string(),
            texts::INVALID_FIRMWARE_CHOICE,
        ),
        (
            "tenant=acme&vendor=fanvil&model=X4U&choice=off".to_string(),
            texts::NO_FIRMWARE_VENDOR,
        ),
    ] {
        let reply = call_as(&fx, "phone_firmware_choice", &body, &cookie).await;
        assert_eq!(
            reply.error(),
            (Some("choice".into()), message.into()),
            "{body}"
        );
    }
    // Ritorno a «Come la piattaforma».
    let body = "tenant=acme&vendor=yealink&model=T54W&choice=platform";
    let reply = call_as(&fx, "phone_firmware_choice", body, &cookie).await;
    assert!(reply.ok(), "{} {}", reply.status, reply.body);
    let choices = prov::file_templates::get_firmware_choices(&context.db)
        .await
        .unwrap();
    assert!(choices.choices.is_empty(), "{choices:?}");
    let reply = call_as(&fx, "phone_firmware", "tenant=acme", &cookie).await;
    assert!(
        reply.body.contains("\"effective\":\"1.0\""),
        "{}",
        reply.body
    );
    assert!(
        reply.body.contains("\"choice\":\"platform\""),
        "{}",
        reply.body
    );

    // La pagina del telefono: la riga del firmware con lo stato.
    let reply = page(&fx, &format!("/acme/admin/phones/{MAC_A}"), &reader).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    for expected in [
        "data-name=\"FirmwareRow\"",
        texts::DESIRED_FIRMWARE_LABEL,
        "1.0",
        "Sconosciuto",
    ] {
        assert!(reply.body.contains(expected), "{expected}: {}", reply.body);
    }
    // Una scelta che la libreria non ha più: l'avviso con la versione.
    let model = prov::find_model(prov::Vendor::Yealink, "T54W").unwrap();
    prov::file_templates::set_firmware_choice(
        &context.db,
        model,
        Some(prov::FirmwareChoice::Version {
            version: "7.7".to_string(),
        }),
    )
    .await
    .unwrap();
    let reply = page(&fx, &format!("/acme/admin/phones/{MAC_A}"), &reader).await;
    assert!(
        reply.body.contains(&texts::firmware_missing_text("7.7")),
        "{}",
        reply.body
    );
}

/// SIP cifrato nel telefono (Fase 3, pezzo 4): «TLS» fra i trasporti del
/// modulo, rifiutato con i testi fissi a SIP cifrato spento, e le linee
/// effettive nel dettaglio.
#[tokio::test]
async fn phones_offer_tls_and_show_the_effective_lines() {
    use yggdrasil_ui::phones as texts;
    use yggdrasil_ui::security;

    let fx = fixture().await;
    configure_platform(&fx).await;
    let cookie = admin(&fx.state).await;
    extension(&fx.state, "100", 1, false).await;

    // «TLS» è fra i trasporti del modulo.
    let reply = page(&fx, "/acme/admin/phones/new", &cookie).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    for (value, label) in texts::TRANSPORTS {
        assert!(reply.body.contains(label), "{label}: {}", reply.body);
        assert!(
            reply.body.contains(&format!("value=\"{value}\"")),
            "{value}"
        );
    }
    assert!(reply.body.contains(texts::TRANSPORT_TLS), "{}", reply.body);

    // Il trasporto `tls` è riconosciuto; con il SIP cifrato spento è
    // rifiutato dal servizio con il testo fisso, non come trasporto sconosciuto.
    let body = phone_body(MAC_A, "T54W", "100", "").replace("transport=udp", "transport=tls");
    let reply = call_as(&fx, "phone_create", &body, &cookie).await;
    assert!(!reply.ok(), "{} {}", reply.status, reply.body);
    let (field, message) = reply.error();
    assert_ne!(message, texts::INVALID_TRANSPORT, "{}", reply.body);
    assert_eq!(field.as_deref(), Some("transport"), "{}", reply.body);
    assert_eq!(message, security::ENCRYPTION_OFF, "{}", reply.body);
    let body = phone_body(MAC_A, "T54W", "100", "").replace("transport=udp", "transport=sctp");
    let reply = call_as(&fx, "phone_create", &body, &cookie).await;
    assert_eq!(
        reply.error(),
        (Some("transport".into()), texts::INVALID_TRANSPORT.into())
    );

    // Un telefono in chiaro: «Linee effettive» con trasporto, porta e SRTP.
    let reply = call_as(
        &fx,
        "phone_create",
        &phone_body(MAC_A, "T54W", "100", ""),
        &cookie,
    )
    .await;
    assert!(reply.ok(), "{} {}", reply.status, reply.body);
    let reply = page(&fx, &format!("/acme/admin/phones/{MAC_A}"), &cookie).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    for expected in [
        texts::EFFECTIVE_LINES_LABEL,
        "data-name=\"EffectiveLines\"",
        texts::LINE_PORT_LABEL,
        texts::LINE_SRTP_LABEL,
        "5060",
    ] {
        assert!(reply.body.contains(expected), "{expected}: {}", reply.body);
    }
    // Gli avvisi nuovi hanno il loro testo, anche senza la causa.
    assert_eq!(
        texts::warning_label("cifrato_rifiutato_in_chiaro"),
        texts::WARNING_SECURE_REFUSED
    );
    assert_eq!(
        texts::warning_label("certificato_non_copre_host"),
        texts::WARNING_CERT_HOST_MISMATCH
    );
}

// ------------------------------------------- rubrica sui telefoni ----

/// Il testo nell'HTML, anche con l'apostrofo e i segni di minore e maggiore
/// codificati da Leptos.
fn html_has(html: &str, text: &str) -> bool {
    let escaped = text
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('\'', "&#x27;");
    html.contains(text) || html.contains(&escaped)
}

fn directory_body(
    enabled: bool,
    lists: (bool, bool, bool),
    max: &str,
    refresh: &str,
    prefix: &str,
) -> String {
    format!(
        "tenant=acme&enabled={enabled}&extensions={}&shared={}&personal={}&max_entries={max}&refresh_min={refresh}&outside_prefix={prefix}",
        lists.0, lists.1, lists.2
    )
}

/// Card «Rubrica sui telefoni» della scheda Impostazioni (pezzo 8): valori,
/// Alert del tbook Snom, URL d'esempio con il token solo per `Scrittura`,
/// salvataggio solo con `Scrittura`, errori sul campo con i testi condivisi
/// e l'Alert dell'HTTP in chiaro.
#[tokio::test]
async fn directory_card_values_save_and_errors() {
    use yggdrasil_ui::phones as texts;

    let fx = fixture().await;
    configure_platform(&fx).await;
    let cookie = admin(&fx.state).await;
    let reader = tenant_user(&fx.state, "lettore", vec![(Module::Phones, Level::Lettura)]).await;
    let token = prov::load_settings(&context(&fx.state).db)
        .await
        .unwrap()
        .token;

    let reply = page(&fx, "/acme/admin/phones?scheda=impostazioni", &cookie).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let html = &reply.body;
    for expected in [
        texts::DIRECTORY_CARD,
        texts::DIRECTORY_ENABLE,
        texts::DIRECTORY_LIST_EXTENSIONS,
        texts::DIRECTORY_LIST_SHARED,
        texts::DIRECTORY_LIST_PERSONAL,
        texts::DIRECTORY_MAX_ENTRIES,
        texts::DIRECTORY_REFRESH,
        texts::DIRECTORY_OUTSIDE_PREFIX,
        texts::DIRECTORY_SNOM_TBOOK_WARNING,
        texts::DIRECTORY_FORMATS,
        texts::DIRECTORY_FANVIL_NOTE,
        "data-name=\"DirectoryCard\"",
        "value=\"1000\"",
        "yealink-interni.xml",
        "snom-tbook.xml",
        "fanvil.xml",
        "/dir/<mac>/directory.json",
    ] {
        assert!(html_has(html, expected), "{expected}: {html}");
    }
    assert!(html.contains(&token), "token per chi ha Scrittura");
    // Con un URL pubblico in HTTPS nessun Alert dell'HTTP.
    assert!(
        !html_has(html, texts::DIRECTORY_PLAIN_HTTP_WARNING),
        "{html}"
    );

    // Lettura: i valori e il token mascherato, nessun salvataggio.
    let reply = page(&fx, "/acme/admin/phones?scheda=impostazioni", &reader).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert!(
        html_has(&reply.body, texts::DIRECTORY_CARD),
        "{}",
        reply.body
    );
    assert!(
        html_has(&reply.body, "/_prov/<token>/dir/<mac>/"),
        "{}",
        reply.body
    );
    assert!(!reply.body.contains(&token), "{}", reply.body);
    let view = json(&call_as(&fx, "directory_settings", "tenant=acme", &reader).await);
    assert_eq!(view["url_masked"], true, "{view}");
    assert_eq!(view["enabled"], false, "{view}");
    assert!(!view.to_string().contains(&token), "{view}");
    let body = directory_body(true, (true, true, true), "1000", "60", "");
    let reply = call_as(&fx, "directory_settings_save", &body, &reader).await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN, "{}", reply.body);

    // Errori sul campo, con i testi condivisi.
    let cases = [
        (
            directory_body(true, (false, false, false), "1000", "60", ""),
            "enabled",
            texts::DIRECTORY_NO_LISTS,
        ),
        (
            directory_body(true, (true, true, true), "10", "60", ""),
            "max_entries",
            texts::INVALID_DIRECTORY_MAX_ENTRIES,
        ),
        (
            directory_body(true, (true, true, true), "mille", "60", ""),
            "max_entries",
            texts::INVALID_DIRECTORY_MAX_ENTRIES,
        ),
        (
            directory_body(true, (true, true, true), "1000", "5", ""),
            "refresh_min",
            texts::INVALID_DIRECTORY_REFRESH,
        ),
        (
            directory_body(true, (true, true, true), "1000", "60", "12345"),
            "outside_prefix",
            texts::INVALID_OUTSIDE_PREFIX,
        ),
    ];
    for (body, field, message) in cases {
        let reply = call_as(&fx, "directory_settings_save", &body, &cookie).await;
        assert!(!reply.ok(), "{body}: {}", reply.body);
        assert_eq!(
            reply.error(),
            (Some(field.into()), message.into()),
            "{body}"
        );
    }
    let reply = call_as(
        &fx,
        "directory_settings_save",
        &directory_body(true, (false, false, false), "1000", "60", ""),
        &cookie,
    )
    .await;
    assert_eq!(
        reply.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{}",
        reply.body
    );

    // Salvataggio riuscito: l'esito nella pagina e i valori salvati.
    let body = directory_body(true, (true, false, true), "500", "120", "0");
    let reply = call_as(&fx, "directory_settings_save", &body, &cookie).await;
    assert!(reply.ok(), "{} {}", reply.status, reply.body);
    let view = json(&call_as(&fx, "directory_settings", "tenant=acme", &cookie).await);
    assert_eq!(view["enabled"], true, "{view}");
    assert_eq!(view["shared"], false, "{view}");
    assert_eq!(view["max_entries"], 500, "{view}");
    assert_eq!(view["refresh_min"], 120, "{view}");
    assert_eq!(view["outside_prefix"], "0", "{view}");
    let reply = page(
        &fx,
        "/acme/admin/phones?scheda=impostazioni&esito=rubrica_salvata",
        &cookie,
    )
    .await;
    assert!(
        html_has(&reply.body, texts::DIRECTORY_SAVED),
        "{}",
        reply.body
    );
    assert!(reply.body.contains("value=\"500\""), "{}", reply.body);
    // Elenco spento: niente URL di Yealink per la rubrica condivisa.
    assert!(
        !reply.body.contains("yealink-rubrica.xml"),
        "{}",
        reply.body
    );

    // URL pubblico in HTTP: l'Alert dei contatti personali.
    let reply = call_platform(
        &fx,
        "platform_provisioning_save",
        "public_url=http%3A%2F%2Fpbx.example.it&sip_host=pbx.example.it&allow_plain_http=true",
    )
    .await;
    assert!(reply.ok(), "{} {}", reply.status, reply.body);
    let reply = page(&fx, "/acme/admin/phones?scheda=impostazioni", &cookie).await;
    assert!(
        html_has(&reply.body, texts::DIRECTORY_PLAIN_HTTP_WARNING),
        "{}",
        reply.body
    );
}

/// Riquadro «Rubrica» della pagina del telefono (pezzo 8): «mai
/// scaricata» con l'avviso, poi l'ultimo scaricamento con i Badge e
/// l'avviso della rubrica tagliata; mai i contatti personali.
#[tokio::test]
async fn phone_directory_card_and_warnings() {
    use yggdrasil_ui::phones as texts;

    let fx = fixture().await;
    let (cookie, _) = phone_setup(&fx).await;
    let uri = format!("/acme/admin/phones/{MAC_A}");
    // Rubrica spenta: il riquadro lo dice, nessun avviso della rubrica.
    let html = page(&fx, &uri, &cookie).await.body;
    assert!(html.contains("data-name=\"DirectoryPhoneCard\""), "{html}");
    assert!(html_has(&html, texts::DIRECTORY_OFF), "{html}");
    assert!(!html_has(&html, texts::DIRECTORY_NEVER_WARNING), "{html}");

    let body = directory_body(true, (true, true, true), "1000", "60", "");
    let reply = call_as(&fx, "directory_settings_save", &body, &cookie).await;
    assert!(reply.ok(), "{} {}", reply.status, reply.body);
    phone_fetch(&fx).await;
    let html = page(&fx, &uri, &cookie).await.body;
    for expected in [
        texts::DIRECTORY_PHONE_CARD,
        texts::DIRECTORY_NEVER,
        texts::DIRECTORY_NEVER_WARNING,
        texts::DIRECTORY_PHONE_URLS,
        "yealink-interni.xml",
        "/_prov/<token>/dir/805ec0aa1601/",
    ] {
        assert!(html_has(&html, expected), "{expected}: {html}");
    }

    // Ultimo scaricamento tagliato, con una ricerca; e un `last_personal`
    // che non deve uscire.
    let mac = Mac::parse(MAC_A).unwrap();
    context(&fx.state)
        .db
        .collection::<mongodb::bson::Document>("phones")
        .update_one(
            mongodb::bson::doc! { "_id": mac.as_str() },
            mongodb::bson::doc! { "$set": {
                "last_directory": {
                    "at": mongodb::bson::DateTime::now(),
                    "ip": "192.0.2.77",
                    "format": "yealink",
                    "scheme": "https",
                    "entries": 1000,
                    "truncated": true,
                    "search": true,
                    "unchanged": false,
                },
                "last_personal": {
                    "at": mongodb::bson::DateTime::now(),
                    "ip": "192.0.2.77",
                    "user_id": "utente-riservato-42",
                    "entries": 7,
                },
            } },
        )
        .await
        .unwrap();
    let html = page(&fx, &uri, &cookie).await.body;
    for expected in [
        texts::DIRECTORY_LAST,
        texts::DIRECTORY_TRUNCATED,
        texts::DIRECTORY_SEARCH,
        texts::DIRECTORY_TRUNCATED_WARNING,
        "192.0.2.77",
        "Yealink",
        "1000",
    ] {
        assert!(html_has(&html, expected), "{expected}: {html}");
    }
    assert!(!html_has(&html, texts::DIRECTORY_NEVER_WARNING), "{html}");
    assert!(!html.contains("utente-riservato-42"), "{html}");
    let detail = call_as(&fx, "phone_get", "tenant=acme&mac=805ec0aa1601", &cookie).await;
    assert!(detail.ok(), "{}", detail.body);
    assert!(
        !detail.body.contains("utente-riservato-42"),
        "{}",
        detail.body
    );
    assert!(!detail.body.contains("last_personal"), "{}", detail.body);
    let value = json(&detail);
    assert_eq!(value["last_directory"]["truncated"], true, "{value}");
    assert_eq!(value["last_directory"]["entries"], 1000, "{value}");
    let list = call_as(&fx, "phones_list", "tenant=acme", &cookie).await;
    assert!(
        json(&list)["rows"][0]["last_directory_unix"].is_i64(),
        "{}",
        list.body
    );
}

/// Tipo «Rubrica» nell'editor dei tasti (pezzo 8): fra i tipi del Select,
/// salvato senza valore e mostrato con la sua etichetta.
#[tokio::test]
async fn directory_key_kind_in_the_keys_editor() {
    use yggdrasil_ui::phones as texts;

    let fx = fixture().await;
    let (cookie, _) = phone_setup(&fx).await;
    let body = format!(
        "tenant=acme&mac=805ec0aa1601&mode=custom&payload={}",
        keys_payload(&[(0, 2, "directory", "", "")])
    );
    let reply = call_as(&fx, "phone_keys_save", &body, &cookie).await;
    assert!(reply.ok(), "{} {}", reply.status, reply.body);
    assert_eq!(key_errors(&reply), Vec::new(), "{}", reply.body);
    let reply = call_as(&fx, "phone_keys", "tenant=acme&mac=805ec0aa1601", &cookie).await;
    assert!(
        reply.body.contains("\"kind\":\"directory\""),
        "{}",
        reply.body
    );
    let uri = format!("/acme/admin/phones/{MAC_A}?scheda=tasti");
    let html = page(&fx, &uri, &cookie).await.body;
    assert!(html.contains("value=\"directory\""), "{html}");
    assert!(html_has(&html, texts::KEY_DIRECTORY), "{html}");
    // Modello dei tasti del tenant: lo stesso tipo.
    let html = page(&fx, "/acme/admin/phones/templates/yealink/T54W", &cookie)
        .await
        .body;
    assert!(html.contains("value=\"directory\""), "{html}");
}
