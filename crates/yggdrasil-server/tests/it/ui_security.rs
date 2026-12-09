//! Pagina «Sicurezza» della piattaforma e «Reti ammesse» degli interni
//! (Fase 2, pezzo 7, Task 8), dal router della UI con MongoDB:
//! - la pagina è solo della piattaforma e mostra le quattro schede;
//! - le modifiche passano dalle server function con l'IP del client e lo
//!   stesso controllo anti-chiusura della REST; senza `ClientAddr` 403;
//! - i testi d'errore sono quelli condivisi, mai quelli del dominio;
//! - `parse_network` della UI e `Cidr::parse` del dominio sono d'accordo.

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
use yggdrasil_telephony::security::Cidr;
use yggdrasil_ui::security::{
    BAN_TRUSTED_REFUSED, CHECK_UNAVAILABLE, CONFIRM_TRUSTED_ONLY, DUPLICATE_NETWORK,
    INVALID_BAN_DURATION, INVALID_CHOICE, INVALID_IP, INVALID_NETWORK, TOO_MANY_NETWORKS,
    lockout_message, parse_network,
};

/// L'IP del client dell'amministratore: non è in nessuna rete fidata.
const OWN_IP: &str = "203.0.113.9";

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
        sip_tls: Default::default(),
        provisioning: Default::default(),
        tftp: Default::default(),
    };
    // Il client è `x-test-ip`, come lo metterebbe lo strato di `ClientAddr`.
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

/// Cookie di un utente del tenant con le grant indicate.
async fn tenant_user(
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

struct Reply {
    status: StatusCode,
    body: String,
}

impl Reply {
    fn json(&self) -> serde_json::Value {
        serde_json::from_str(&self.body).unwrap_or_else(|error| panic!("{error}: {}", self.body))
    }

    /// Campo e messaggio di un errore di server function.
    fn error(&self) -> (Option<String>, String) {
        let value = self.json();
        (
            value["field"].as_str().map(str::to_string),
            value["message"].as_str().unwrap_or_default().to_string(),
        )
    }
}

async fn send(fx: &Fixture, request: axum::http::Request<axum::body::Body>) -> Reply {
    let response = fx.router.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 16 * 1024 * 1024)
        .await
        .unwrap();
    Reply {
        status,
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
            .header("x-test-ip", OWN_IP)
            .body(axum::body::Body::empty())
            .unwrap(),
    )
    .await
}

/// Server function dal client `ip` (se c'è), come il WASM.
async fn call_from(
    fx: &Fixture,
    function: &str,
    body: &str,
    cookie: &str,
    client: Option<&str>,
) -> Reply {
    let mut request = axum::http::Request::builder()
        .method("POST")
        .uri(format!("/api/{function}"))
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .header(header::COOKIE, cookie)
        .header(header::HOST, "pbx.example.it");
    if let Some(client) = client {
        request = request.header("x-test-ip", client);
    }
    send(
        fx,
        request
            .body(axum::body::Body::from(body.to_string()))
            .unwrap(),
    )
    .await
}

async fn call(fx: &Fixture, function: &str, body: &str) -> Reply {
    call_from(fx, function, body, &fx.platform, Some(OWN_IP)).await
}

// ---------------------------------------------------------------- pagina ----

#[tokio::test]
async fn security_page_renders_for_platform_admin() {
    let fx = fixture().await;
    let reply = page(&fx, "/platform/admin/security", &fx.platform).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let html = &reply.body;
    assert!(!html.contains("<template"), "{html}");
    for expected in [
        ">Sicurezza</h1>",
        "Accesso ai servizi",
        "Zone implicite",
        "127.0.0.0/8",
        "Storico dei 30 giorni",
        "Rilevamento delle intrusioni",
        "Eventi del rilevamento",
        "Controllo dell'hardening",
        "Ricontrolla",
        "href=\"/platform/admin/security\"",
    ] {
        assert!(html.contains(expected), "{expected}: {html}");
    }
    // Con la configurazione del processo, gli esiti; senza, il messaggio
    // (la configurazione è di processo: dipende dall'ordine dei test).
    assert!(
        html.contains(CHECK_UNAVAILABLE) || html.contains("data-name=\"CheckSummary\""),
        "{html}"
    );
    // L'avviso di un'azione riuscita e la scheda scelta.
    let reply = page(
        &fx,
        "/platform/admin/security?scheda=blocchi&esito=blocco_tolto",
        &fx.platform,
    )
    .await;
    assert!(
        reply
            .body
            .contains("Blocco tolto: l'IP può di nuovo accedere."),
        "{}",
        reply.body
    );
}

#[tokio::test]
async fn security_page_is_forbidden_to_tenant_sessions() {
    let fx = fixture().await;
    add_tenant(&fx.state, "acme").await;
    let tenant = tenant_user(
        &fx.state,
        "acme",
        "mario",
        vec![(Module::Extensions, Level::Scrittura)],
    )
    .await;
    // Nessuna sessione, o una sessione di tenant: la guardia non mostra la
    // pagina né i dati.
    let anonymous = page(&fx, "/platform/admin/security", "").await;
    assert_ne!(anonymous.status, StatusCode::OK, "{}", anonymous.body);
    let reply = page(&fx, "/platform/admin/security", &tenant).await;
    assert_ne!(reply.status, StatusCode::OK, "{}", reply.body);
    assert!(!reply.body.contains("Zone implicite"), "{}", reply.body);
    for function in [
        "platform_security_networks",
        "platform_security_bans",
        "platform_security_events",
        "platform_security_check",
    ] {
        let reply = call_from(&fx, function, "", &tenant, Some(OWN_IP)).await;
        assert!(
            matches!(
                reply.status,
                StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN
            ),
            "{function}: {} {}",
            reply.status,
            reply.body
        );
        assert!(!reply.body.contains("127.0.0.0"), "{}", reply.body);
    }
}

// ----------------------------------------------------------------- reti ----

#[tokio::test]
async fn networks_are_added_validated_and_removed() {
    let fx = fixture().await;
    let reply = call(
        &fx,
        "platform_security_network_add",
        "network=192.168.1.77%2F24&zone=fidata&note=Ufficio",
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let reply = call(&fx, "platform_security_networks", "").await;
    let networks = reply.json();
    assert_eq!(networks["entries"][0]["network"], "192.168.1.0/24");
    assert_eq!(networks["entries"][0]["zone"], "fidata");
    assert_eq!(networks["entries"][0]["note"], "Ufficio");
    assert_eq!(networks["access"]["sip"], "tutti");
    // Le zone implicite non si cambiano da qui: ci sono nella lista.
    assert!(
        networks["implicit"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["network"] == "127.0.0.0/8"),
        "{networks}"
    );
    // Non valida, zona sconosciuta, già nell'elenco.
    let bad = call(
        &fx,
        "platform_security_network_add",
        "network=abc&zone=fidata&note=",
    )
    .await;
    assert_eq!(bad.status, StatusCode::BAD_REQUEST, "{}", bad.body);
    assert_eq!(
        bad.error(),
        (Some("network".into()), INVALID_NETWORK.into())
    );
    let bad = call(
        &fx,
        "platform_security_network_add",
        "network=10.0.0.0%2F8&zone=altra&note=",
    )
    .await;
    assert_eq!(bad.error(), (Some("zone".into()), INVALID_CHOICE.into()));
    let dup = call(
        &fx,
        "platform_security_network_add",
        "network=192.168.1.0%2F24&zone=bloccata&note=",
    )
    .await;
    assert_eq!(dup.status, StatusCode::UNPROCESSABLE_ENTITY, "{}", dup.body);
    assert_eq!(
        dup.error(),
        (Some("network".into()), DUPLICATE_NETWORK.into())
    );
    // Togliere.
    let reply = call(
        &fx,
        "platform_security_network_remove",
        "network=192.168.1.0%2F24",
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let reply = call(&fx, "platform_security_networks", "").await;
    assert!(reply.json()["entries"].as_array().unwrap().is_empty());
    let gone = call(
        &fx,
        "platform_security_network_remove",
        "network=192.168.1.0%2F24",
    )
    .await;
    assert_eq!(gone.status, StatusCode::NOT_FOUND, "{}", gone.body);
}

#[tokio::test]
async fn trusted_only_asks_confirmation() {
    let fx = fixture().await;
    let reply = page(&fx, "/platform/admin/security", &fx.platform).await;
    let html = reply.body.replace("&#39;", "'");
    assert!(html.contains(CONFIRM_TRUSTED_ONLY), "{html}");
    assert!(html.contains("Limita alle reti fidate"), "{html}");
    // Una scelta sconosciuta non passa.
    let bad = call(
        &fx,
        "platform_security_access_set",
        "service=sip&access=forse",
    )
    .await;
    assert_eq!(bad.error(), (Some("access".into()), INVALID_CHOICE.into()));
    let bad = call(
        &fx,
        "platform_security_access_set",
        "service=ftp&access=tutti",
    )
    .await;
    assert_eq!(bad.error(), (Some("service".into()), INVALID_CHOICE.into()));
    // «Solo fidate» sul servizio dei telefoni non toglie l'accesso al
    // pannello: passa.
    let reply = call(
        &fx,
        "platform_security_access_set",
        "service=sip&access=solo_fidate",
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let networks = call(&fx, "platform_security_networks", "").await.json();
    assert_eq!(networks["access"]["sip"], "solo_fidate");
}

#[tokio::test]
async fn lockout_error_shows_the_message_with_the_ip() {
    let fx = fixture().await;
    // «Solo fidate» sul pannello di piattaforma con l'IP di chi salva fuori
    // da ogni rete fidata: rifiutato, col testo e l'IP.
    let reply = call(
        &fx,
        "platform_security_access_set",
        "service=web_piattaforma&access=solo_fidate",
    )
    .await;
    assert_eq!(reply.status, StatusCode::CONFLICT, "{}", reply.body);
    assert_eq!(reply.error(), (None, lockout_message(OWN_IP)));
    // Con la propria rete fidata prima, passa.
    let added = call(
        &fx,
        "platform_security_network_add",
        "network=203.0.113.0%2F24&zone=fidata&note=",
    )
    .await;
    assert_eq!(added.status, StatusCode::OK, "{}", added.body);
    let reply = call(
        &fx,
        "platform_security_access_set",
        "service=web_piattaforma&access=solo_fidate",
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    // Togliere la rete che dà accesso è il caso inverso.
    let reply = call(
        &fx,
        "platform_security_network_remove",
        "network=203.0.113.0%2F24",
    )
    .await;
    assert_eq!(reply.status, StatusCode::CONFLICT, "{}", reply.body);
    assert_eq!(reply.error(), (None, lockout_message(OWN_IP)));
}

// --------------------------------------------------------------- blocchi ----

fn id_of(bans: &serde_json::Value) -> String {
    bans["active"][0]["id"].as_str().unwrap().to_string()
}

#[tokio::test]
async fn bans_tab_unbans_with_one_click() {
    let fx = fixture().await;
    let reply = call(
        &fx,
        "platform_security_ban_add",
        "ip=198.51.100.7&duration_s=3600&scope=sip",
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let page_html = page(&fx, "/platform/admin/security?scheda=blocchi", &fx.platform).await;
    assert!(
        page_html.body.contains("198.51.100.7"),
        "{}",
        page_html.body
    );
    assert!(page_html.body.contains("Sblocca"), "{}", page_html.body);
    assert!(
        page_html.body.contains("Blocco manuale"),
        "{}",
        page_html.body
    );
    let bans = call(&fx, "platform_security_bans", "").await.json();
    assert_eq!(bans["active"].as_array().unwrap().len(), 1, "{bans}");
    assert_eq!(bans["active"][0]["rule"], "manuale");
    assert_eq!(bans["active"][0]["scope"], "sip");
    assert!(bans["active"][0]["by"].is_string(), "{bans}");
    let id = id_of(&bans);
    // Un clic: sbloccato, l'esito porta alla stessa scheda.
    let reply = call(&fx, "platform_security_ban_remove", &format!("id={id}")).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let bans = call(&fx, "platform_security_bans", "").await.json();
    assert!(bans["active"].as_array().unwrap().is_empty(), "{bans}");
    // Nello storico c'è ancora; un blocco già tolto o un id sbagliato è 404.
    assert_eq!(bans["history"].as_array().unwrap().len(), 1, "{bans}");
    let again = call(&fx, "platform_security_ban_remove", &format!("id={id}")).await;
    assert_eq!(again.status, StatusCode::NOT_FOUND, "{}", again.body);
    let wrong = call(&fx, "platform_security_ban_remove", "id=non-un-id").await;
    assert_eq!(wrong.status, StatusCode::NOT_FOUND, "{}", wrong.body);
}

#[tokio::test]
async fn manual_ban_form_validates_ip_and_duration() {
    let fx = fixture().await;
    let cases = [
        ("ip=non-un-ip&duration_s=3600&scope=tutti", "ip", INVALID_IP),
        (
            "ip=1.2.3.0%2F24&duration_s=3600&scope=tutti",
            "ip",
            INVALID_IP,
        ),
        (
            "ip=198.51.100.7&duration_s=59&scope=tutti",
            "duration_s",
            INVALID_BAN_DURATION,
        ),
        (
            "ip=198.51.100.7&duration_s=2592001&scope=tutti",
            "duration_s",
            INVALID_BAN_DURATION,
        ),
        (
            "ip=198.51.100.7&duration_s=abc&scope=tutti",
            "duration_s",
            INVALID_BAN_DURATION,
        ),
        (
            "ip=198.51.100.7&duration_s=3600&scope=boh",
            "scope",
            INVALID_CHOICE,
        ),
    ];
    for (body, field, message) in cases {
        let reply = call(&fx, "platform_security_ban_add", body).await;
        assert_eq!(
            reply.status,
            StatusCode::BAD_REQUEST,
            "{body}: {}",
            reply.body
        );
        assert_eq!(
            reply.error(),
            (Some(field.into()), message.into()),
            "{body}"
        );
    }
    // Un IP fidato (loopback) non si blocca.
    let reply = call(
        &fx,
        "platform_security_ban_add",
        "ip=127.0.0.1&duration_s=3600&scope=sip",
    )
    .await;
    assert_eq!(
        reply.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{}",
        reply.body
    );
    assert_eq!(
        reply.error(),
        (Some("ip".into()), BAN_TRUSTED_REFUSED.into())
    );
    // Il proprio IP, con ambito web o tutti, no: lo dice col testo e l'IP.
    let reply = call(
        &fx,
        "platform_security_ban_add",
        &format!("ip={OWN_IP}&duration_s=3600&scope=tutti"),
    )
    .await;
    assert_eq!(reply.status, StatusCode::CONFLICT, "{}", reply.body);
    assert_eq!(reply.error(), (None, lockout_message(OWN_IP)));
    // Un IPv6 e gli estremi della durata passano.
    for body in [
        "ip=2001%3Adb8%3A%3A5&duration_s=60&scope=web",
        "ip=198.51.100.8&duration_s=2592000&scope=sip",
    ] {
        let reply = call(&fx, "platform_security_ban_add", body).await;
        assert_eq!(reply.status, StatusCode::OK, "{body}: {}", reply.body);
    }
    let bans = call(&fx, "platform_security_bans", "").await.json();
    assert_eq!(bans["active"].as_array().unwrap().len(), 2, "{bans}");
}

#[tokio::test]
async fn detection_settings_are_saved_and_limited() {
    let fx = fixture().await;
    let form = |threshold: &str, base: &str| {
        format!(
            "sip_password_enabled=true&sip_password_threshold={threshold}&sip_password_window=10\
             &sip_scan_enabled=false&sip_scan_threshold=5&sip_scan_window=15\
             &web_login_enabled=true&web_login_threshold=8&web_login_window=10\
             &ban_base_min={base}&ban_max_min=2880&recidive_min=1440"
        )
    };
    let reply = call(&fx, "platform_security_settings_save", &form("12", "30")).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let bans = call(&fx, "platform_security_bans", "").await.json();
    let settings = &bans["settings"];
    assert_eq!(settings["sip_password"]["threshold"], 12);
    assert_eq!(settings["sip_scan"]["enabled"], false);
    assert_eq!(settings["ban_base_s"], 1800);
    assert_eq!(settings["ban_max_s"], 172_800);
    // Fuori limite (soglia 0, durata base 0) o non numerica: rifiutata.
    for (body, status) in [
        (form("0", "30"), StatusCode::UNPROCESSABLE_ENTITY),
        (form("12", "0"), StatusCode::UNPROCESSABLE_ENTITY),
        (form("abc", "30"), StatusCode::BAD_REQUEST),
    ] {
        let reply = call(&fx, "platform_security_settings_save", &body).await;
        assert_eq!(reply.status, status, "{body}: {}", reply.body);
    }
    // Reti e accesso non cambiano con le impostazioni.
    let networks = call(&fx, "platform_security_networks", "").await.json();
    assert_eq!(networks["access"]["sip"], "tutti");
}

/// Un campo durata non toccato si risalva con il valore originale in
/// secondi: 90 s (mostrati come 1 minuto) non diventano 60 s. Solo un campo
/// modificato passa da minuti a secondi.
#[tokio::test]
async fn untouched_duration_keeps_its_seconds() {
    let fx = fixture().await;
    let control = fx.state.mongo.control();
    let mut settings = yggdrasil_telephony::security::load_settings(&control)
        .await
        .unwrap();
    settings.ban_base_s = 90;
    yggdrasil_telephony::security::save_settings(&control, &settings)
        .await
        .unwrap();
    let form = |threshold: &str, base: &str| {
        format!(
            "sip_password_enabled=true&sip_password_threshold={threshold}&sip_password_window=10\
             &sip_scan_enabled=false&sip_scan_threshold=5&sip_scan_window=15\
             &web_login_enabled=true&web_login_threshold=8&web_login_window=10\
             &ban_base_min={base}&ban_max_min=2880&recidive_min=1440"
        )
    };
    let base_s = |bans: serde_json::Value| bans["settings"]["ban_base_s"].as_u64().unwrap();
    // Il modulo mostra 1 minuto; salvando un'altra soglia il campo resta 90 s.
    let bans = call(&fx, "platform_security_bans", "").await.json();
    assert_eq!(base_s(bans), 90);
    let reply = call(&fx, "platform_security_settings_save", &form("12", "1")).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let bans = call(&fx, "platform_security_bans", "").await.json();
    assert_eq!(base_s(bans.clone()), 90);
    assert_eq!(bans["settings"]["sip_password"]["threshold"], 12);
    // Modificato: 2 minuti = 120 s.
    let reply = call(&fx, "platform_security_settings_save", &form("12", "2")).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let bans = call(&fx, "platform_security_bans", "").await.json();
    assert_eq!(base_s(bans), 120);
}

// ---------------------------------------------------------- eventi, check ----

#[tokio::test]
async fn events_tab_shows_outcomes_without_accounts() {
    let fx = fixture().await;
    let reply = call(&fx, "platform_security_events", "").await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert!(reply.json().as_array().unwrap().is_empty());
    let html = page(&fx, "/platform/admin/security?scheda=eventi", &fx.platform).await;
    assert!(html.body.contains("Nessun evento"), "{}", html.body);
    assert!(
        html.body.contains("non riportano mai gli account"),
        "{}",
        html.body
    );
}

#[tokio::test]
async fn check_tab_lists_levels_and_recheck_button() {
    let fx = fixture().await;
    let logs = tempfile::tempdir().unwrap();
    yggdrasil_server::security::check::set_config(yggdrasil_server::Config {
        mode: yggdrasil_server::Mode::BehindProxy,
        bind_addr: "127.0.0.1".parse().unwrap(),
        http_port: 8080,
        domain: None,
        logging: yggdrasil_server::LoggingConfig {
            path: logs.path().to_path_buf(),
            level: tracing::level_filters::LevelFilter::INFO,
        },
        asterisk_release: None,
        tui_socket: logs.path().join("tui.sock"),
        sip_tls: None,
        trusted_proxies: vec![Cidr::parse("127.0.0.1/32").unwrap()],
    });
    let reply = call(&fx, "platform_security_check", "").await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let rows = reply.json();
    let rows = rows.as_array().unwrap();
    assert!(rows.len() >= 12, "{rows:?}");
    for row in rows {
        assert!(["ok", "avviso", "errore"].contains(&row["level"].as_str().unwrap()));
        assert!(!row["title"].as_str().unwrap().is_empty());
    }
    let html = page(
        &fx,
        "/platform/admin/security?scheda=controllo",
        &fx.platform,
    )
    .await;
    for expected in ["Ricontrolla", "Esposizione del pannello web", "Avviso"] {
        assert!(html.body.contains(expected), "{expected}: {}", html.body);
    }
}

// ----------------------------------------------------------- senza ClientAddr ----

#[tokio::test]
async fn changes_without_client_addr_are_forbidden() {
    let fx = fixture().await;
    for (function, body) in [
        (
            "platform_security_network_add",
            "network=10.0.0.0%2F8&zone=fidata&note=",
        ),
        ("platform_security_network_remove", "network=10.0.0.0%2F8"),
        ("platform_security_access_set", "service=sip&access=tutti"),
        (
            "platform_security_ban_add",
            "ip=198.51.100.7&duration_s=3600&scope=sip",
        ),
        (
            "platform_security_ban_remove",
            "id=000000000000000000000000",
        ),
        (
            "platform_security_settings_save",
            "sip_password_enabled=true&sip_password_threshold=10&sip_password_window=10\
             &sip_scan_enabled=true&sip_scan_threshold=10&sip_scan_window=10\
             &web_login_enabled=true&web_login_threshold=10&web_login_window=10\
             &ban_base_min=15&ban_max_min=1440&recidive_min=1440",
        ),
    ] {
        let reply = call_from(&fx, function, body, &fx.platform, None).await;
        assert_eq!(
            reply.status,
            StatusCode::FORBIDDEN,
            "{function}: {}",
            reply.body
        );
    }
    // Niente è cambiato, e le letture restano permesse.
    let networks = call_from(&fx, "platform_security_networks", "", &fx.platform, None).await;
    assert_eq!(networks.status, StatusCode::OK, "{}", networks.body);
    assert!(networks.json()["entries"].as_array().unwrap().is_empty());
    let bans = call_from(&fx, "platform_security_bans", "", &fx.platform, None).await;
    assert!(bans.json()["active"].as_array().unwrap().is_empty());
    // Senza sessione resta 401 (o 403), mai un cambiamento.
    let reply = call_from(
        &fx,
        "platform_security_network_add",
        "network=10.0.0.0%2F8&zone=fidata&note=",
        "",
        Some(OWN_IP),
    )
    .await;
    assert!(
        matches!(
            reply.status,
            StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN
        ),
        "{}",
        reply.status
    );
}

// ------------------------------------------------- reti ammesse dell'interno ----

#[tokio::test]
async fn extension_options_show_allowed_networks_and_validate() {
    let fx = fixture().await;
    add_tenant(&fx.state, "acme").await;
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
    let user = tenant_user(
        &fx.state,
        "acme",
        "editor",
        vec![(Module::Extensions, Level::Scrittura)],
    )
    .await;
    let save = |networks: Option<&str>| {
        let mut body = "tenant=acme&number=100&display_name=Reception&outbound_caller_id=\
                        &class_of_service=&max_devices=1&mobile_number=&mobile_mode=together\
                        &mobile_delay=&hot_desk=false&can_record_sounds="
            .to_string();
        if let Some(networks) = networks {
            body.push_str("&allowed_networks_set=true&allowed_networks=");
            body.push_str(&networks.replace('\n', "%0A").replace('/', "%2F"));
        }
        body
    };
    let get = || async {
        call_from(
            &fx,
            "extension_get",
            "tenant=acme&number=100",
            &user,
            Some(OWN_IP),
        )
        .await
    };

    // Righe, spazi e duplicati: normalizzate nell'ordine scritto.
    let reply = call_from(
        &fx,
        "extension_save",
        &save(Some("192.168.1.77/24\n10.0.0.5\n192.168.1.0/24")),
        &user,
        Some(OWN_IP),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let detail = get().await.json();
    assert_eq!(
        detail["devices"]["allowed_networks"],
        serde_json::json!(["192.168.1.0/24", "10.0.0.5/32"]),
        "{detail}"
    );
    // La pagina mostra le reti salvate.
    let html = page(&fx, "/acme/admin/extensions/100", &user).await;
    assert_eq!(html.status, StatusCode::OK, "{}", html.body);
    for expected in ["Reti ammesse", "192.168.1.0/24, 10.0.0.5/32"] {
        assert!(html.body.contains(expected), "{expected}: {}", html.body);
    }
    // Non valida: errore del campo, valore salvato intatto.
    let bad = call_from(
        &fx,
        "extension_save",
        &save(Some("10.0.0.0/8\nnope")),
        &user,
        Some(OWN_IP),
    )
    .await;
    assert_eq!(bad.status, StatusCode::BAD_REQUEST, "{}", bad.body);
    assert_eq!(
        bad.error(),
        (Some("allowed_networks".into()), INVALID_NETWORK.into())
    );
    let many: String = (1..=21).map(|n| format!("10.0.{n}.0/24\n")).collect();
    let bad = call_from(
        &fx,
        "extension_save",
        &save(Some(&many)),
        &user,
        Some(OWN_IP),
    )
    .await;
    assert_eq!(
        bad.error(),
        (Some("allowed_networks".into()), TOO_MANY_NETWORKS.into())
    );
    assert_eq!(
        get().await.json()["devices"]["allowed_networks"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    // Campo assente: lascia il valore; vuoto: toglie la lista.
    let reply = call_from(&fx, "extension_save", &save(None), &user, Some(OWN_IP)).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(
        get().await.json()["devices"]["allowed_networks"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    let reply = call_from(&fx, "extension_save", &save(Some("")), &user, Some(OWN_IP)).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert!(
        get().await.json()["devices"]["allowed_networks"]
            .as_array()
            .unwrap()
            .is_empty()
    );
}

// ------------------------------------------------------------ UI e dominio ----

/// `yggdrasil_ui::security::parse_network` e `Cidr::parse` del dominio
/// accettano e normalizzano le stesse reti (come `FEATURES_CONF_TEXT` nel
/// pezzo 6, per i testi che la UI non può importare dal dominio).
#[test]
fn ui_and_domain_agree_on_networks() {
    let cases = [
        "192.168.1.0/24",
        "192.168.1.77/24",
        "10.0.0.5",
        " 10.0.0.5 ",
        "0.0.0.0/0",
        "255.255.255.255/32",
        "2001:db8::1",
        "2001:db8::1/64",
        "::1/128",
        "::/0",
        "::ffff:10.1.2.3/120",
        "::ffff:10.1.2.3",
        "1.2.3.4/33",
        "1.2.3.4/",
        "1.2.3.4/+8",
        "1.2.3/24",
        "abc",
        "",
        "2001:db8::/129",
        "10.0.0.0/08",
    ];
    for case in cases {
        let ui = parse_network(case);
        let domain = Cidr::parse(case.trim());
        match (ui, domain) {
            (Ok(text), Ok(cidr)) => assert_eq!(text, cidr.to_string(), "{case:?}"),
            (Err(message), Err(_)) => assert_eq!(message, INVALID_NETWORK, "{case:?}"),
            (ui, domain) => panic!("{case:?}: ui {ui:?}, dominio {domain:?}"),
        }
    }
}
