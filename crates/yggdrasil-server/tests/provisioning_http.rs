//! Rotta pubblica `/_prov/{token}/{file}` (Fase 3, pezzo 1, Task 7): ordine
//! delle decisioni, indice dei token, limitatore, telefoni sconosciuti, log
//! con il token mascherato. MongoDB con testcontainers.

mod common;

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{HeaderMap, Method, Request, StatusCode, header};
use mongodb::Database;
use mongodb::bson::{DateTime, Document, doc};
use std::io::Write;
use std::net::IpAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tower::ServiceExt;
use yggdrasil_db::apply_pending;
use yggdrasil_server::provisioning::{plain_app, rebuild_index, refresh_tenant};
use yggdrasil_server::security::{EventRow, FirewallSnapshot};
use yggdrasil_server::{AppState, ClientAddr, ClientScheme};
use yggdrasil_telephony::TELEPHONY_MIGRATIONS;
use yggdrasil_telephony::extension::{
    create_extension, find_extension, regenerate_sip_password, set_extension_options,
};
use yggdrasil_telephony::provisioning::{
    FetchScheme, Mac, PhoneInput, PlatformProvisioning, ProvLanguage, SettingsInput, Transport,
    Vendor, create_phone, find_phone, list_unknown, load_settings, peek_settings, rotate_token,
    save_platform, save_settings,
};
use yggdrasil_telephony::security::{
    BanRule, BanScope, Cidr, NetworkEntry, SecuritySettings, Zone, active_bans,
};

/// IP del client predefinito: non fidato, non bloccato.
const IP: &str = "203.0.113.10";
const YEALINK_FILE: &str = "805ec0aa1601.cfg";
const USER_AGENT: &str = "Yealink SIP-T54W 96.86.0.100";
const DAY_MS: i64 = 86_400_000;

struct Env {
    _mongo: common::TestMongo,
    state: AppState,
    acme: Database,
    beta: Database,
}

async fn state_on(uri: &str) -> AppState {
    AppState {
        mongo: Arc::new(yggdrasil_db::MongoContext::connect(uri).await.unwrap()),
        key: axum_extra::extract::cookie::Key::generate(),
        shutdown: tokio_util::sync::CancellationToken::new(),
        asterisk_reload: Arc::new(tokio::sync::Notify::new()),
        asterisk_status: yggdrasil_asterisk_supervisor::status_channel().1,
        active_calls: tokio::sync::watch::channel(yggdrasil_ari::ActiveCalls::Unavailable).1,
        ari: None,
        hotdesk: Default::default(),
        services: Default::default(),
        security: Default::default(),
        backup: Default::default(),
        provisioning: Default::default(),
        asterisk_config_dir: std::env::temp_dir(),
        asterisk_data_dir: std::env::temp_dir(),
        asterisk_control: yggdrasil_asterisk_supervisor::control_channel().0,
    }
}

/// Tenant registrato e attivo con le migrazioni della telefonia.
async fn add_tenant(state: &AppState, slug: &str) -> Database {
    state
        .mongo
        .control()
        .collection::<Document>("tenants")
        .insert_one(doc! {
            "_id": slug,
            "display_name": slug,
            "status": "active",
            "created_at": DateTime::now(),
        })
        .await
        .unwrap();
    let db = state
        .mongo
        .tenant(&yggdrasil_db::TenantSlug::parse(slug).unwrap());
    apply_pending(&db, &TELEPHONY_MIGRATIONS).await.unwrap();
    db
}

fn phone(mac: &str, vendor: Vendor, model: &str, extension: Option<&str>) -> PhoneInput {
    PhoneInput {
        mac: mac.to_string(),
        vendor,
        model: model.to_string(),
        extension: extension.map(str::to_string),
        transport: Transport::Udp,
        label: None,
        extra_lines: None,
        expansion_modules: None,
        overrides: None,
    }
}

fn platform() -> PlatformProvisioning {
    PlatformProvisioning {
        public_url: Some("https://pbx.example.it".to_string()),
        sip_host: Some("sip.example.it".to_string()),
        allow_plain_http: false,
    }
}

/// acme: interno 190 con un Yealink T54W; beta: interno 200 con uno Snom
/// D785. Con `configured` la piattaforma ha URL pubblico e host SIP.
async fn env_with(configured: bool) -> Env {
    let mongo = common::start().await;
    let state = state_on(&mongo.uri).await;
    let acme = add_tenant(&state, "acme").await;
    let beta = add_tenant(&state, "beta").await;
    create_extension(&acme, "190", "Mario Rossi", "acme")
        .await
        .unwrap();
    create_extension(&beta, "200", "Anna Bianchi", "beta")
        .await
        .unwrap();
    create_phone(
        &acme,
        &phone("80:5E:C0:AA:16:01", Vendor::Yealink, "T54W", Some("190")),
    )
    .await
    .unwrap();
    create_phone(
        &beta,
        &phone("00:04:13:AA:BB:CC", Vendor::Snom, "D785", Some("200")),
    )
    .await
    .unwrap();
    load_settings(&acme).await.unwrap();
    load_settings(&beta).await.unwrap();
    if configured {
        save_platform(&state.mongo.control(), &platform())
            .await
            .unwrap();
    }
    rebuild_index(&state).await.unwrap();
    Env {
        _mongo: mongo,
        state,
        acme,
        beta,
    }
}

async fn env() -> Env {
    env_with(true).await
}

async fn token(db: &Database) -> String {
    peek_settings(db).await.unwrap().unwrap().token
}

async fn password(db: &Database, number: &str) -> String {
    find_extension(db, number)
        .await
        .unwrap()
        .unwrap()
        .sip_password
}

fn app(state: &AppState) -> Router {
    plain_app(state.clone())
}

struct Reply {
    status: StatusCode,
    headers: HeaderMap,
    body: String,
}

async fn call(env: &Env, method: Method, path: &str, ip: &str, scheme: ClientScheme) -> Reply {
    let mut request = Request::builder()
        .method(method)
        .uri(path)
        .header(header::USER_AGENT, USER_AGENT)
        .body(Body::empty())
        .unwrap();
    request
        .extensions_mut()
        .insert(ClientAddr(ip.parse::<IpAddr>().unwrap()));
    request.extensions_mut().insert(scheme);
    let response = app(&env.state).oneshot(request).await.unwrap();
    let status = response.status();
    let headers = response.headers().clone();
    let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    Reply {
        status,
        headers,
        body: String::from_utf8_lossy(&body).into_owned(),
    }
}

async fn get_from(env: &Env, path: &str, ip: &str) -> Reply {
    call(env, Method::GET, path, ip, ClientScheme::Https).await
}

async fn get(env: &Env, path: &str) -> Reply {
    get_from(env, path, IP).await
}

fn prov(token: &str, file: &str) -> String {
    format!("/_prov/{token}/{file}")
}

fn assert_negative(reply: &Reply) {
    assert_eq!(reply.status, StatusCode::NOT_FOUND);
    assert!(reply.body.is_empty(), "corpo inatteso: {}", reply.body);
    assert_safe_headers(&reply.headers);
}

fn assert_safe_headers(headers: &HeaderMap) {
    assert_eq!(headers[header::CACHE_CONTROL], "no-store");
    assert_eq!(headers[header::X_CONTENT_TYPE_OPTIONS], "nosniff");
    assert!(headers.get(header::SET_COOKIE).is_none());
}

fn prov_events(state: &AppState) -> Vec<EventRow> {
    state
        .security
        .recent_events()
        .into_iter()
        .filter(|event| event.source == "provisioning")
        .collect()
}

/// Gli eventi partono in un task: si aspetta che arrivino.
async fn wait_events(state: &AppState, count: usize) -> Vec<EventRow> {
    for _ in 0..100 {
        let events = prov_events(state);
        if events.len() >= count {
            return events;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    prov_events(state)
}

/// Lascia girare i task lanciati, poi niente eventi.
async fn assert_no_events(state: &AppState) {
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(prov_events(state), Vec::new());
}

fn trust(state: &AppState, cidr: &str) {
    let settings = SecuritySettings {
        networks: vec![NetworkEntry {
            network: Cidr::parse(cidr).unwrap(),
            zone: Zone::Trusted,
            note: None,
        }],
        ..SecuritySettings::default()
    };
    state
        .security
        .replace(FirewallSnapshot::build(&settings, &[], &[]));
}

async fn bans_of(state: &AppState, ip: &str) -> Vec<yggdrasil_telephony::security::Ban> {
    active_bans(&state.mongo.control(), DateTime::now())
        .await
        .unwrap()
        .into_iter()
        .filter(|ban| ban.ip == ip)
        .collect()
}

#[tokio::test]
async fn provisioning_off_is_404_without_events() {
    let env = env_with(false).await;
    let tok = token(&env.acme).await;
    assert_negative(&get(&env, &prov(&tok, YEALINK_FILE)).await);
    assert_negative(&get(&env, &prov(&tok, "y000000000096.cfg")).await);
    assert_no_events(&env.state).await;
}

#[tokio::test]
async fn yealink_file_over_https_is_200_with_headers() {
    let env = env().await;
    let tok = token(&env.acme).await;
    let reply = get(&env, &prov(&tok, YEALINK_FILE)).await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_safe_headers(&reply.headers);
    assert!(
        reply.headers[header::CONTENT_TYPE]
            .to_str()
            .unwrap()
            .starts_with("text/plain")
    );
    assert!(reply.body.contains("acme-190"), "{}", reply.body);
    assert!(reply.body.contains(&password(&env.acme, "190").await));
    assert!(
        reply
            .body
            .contains(&format!("https://pbx.example.it/_prov/{tok}/"))
    );
    assert!(reply.body.contains("sip.example.it"));
    assert!(reply.body.contains("= 5060"));
}

#[tokio::test]
async fn head_returns_headers_without_body() {
    let env = env().await;
    let tok = token(&env.acme).await;
    let reply = call(
        &env,
        Method::HEAD,
        &prov(&tok, YEALINK_FILE),
        IP,
        ClientScheme::Https,
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_safe_headers(&reply.headers);
    assert!(reply.headers.get(header::CONTENT_TYPE).is_some());
    assert!(reply.body.is_empty());
}

#[tokio::test]
async fn post_is_405() {
    let env = env().await;
    let tok = token(&env.acme).await;
    let reply = call(
        &env,
        Method::POST,
        &prov(&tok, YEALINK_FILE),
        IP,
        ClientScheme::Https,
    )
    .await;
    assert_eq!(reply.status, StatusCode::METHOD_NOT_ALLOWED);
}

#[tokio::test]
async fn uppercase_mac_file_is_served() {
    let env = env().await;
    let tok = token(&env.acme).await;
    let reply = get(&env, &prov(&tok, "805EC0AA1601.cfg")).await;
    assert_eq!(reply.status, StatusCode::OK);
    assert!(reply.body.contains("acme-190"));
}

#[tokio::test]
async fn common_file_needs_only_the_token() {
    let env = env().await;
    let tok = token(&env.acme).await;
    let reply = get(&env, &prov(&tok, "y000000000096.cfg")).await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_safe_headers(&reply.headers);
    assert!(
        reply
            .body
            .contains(&format!("https://pbx.example.it/_prov/{tok}/"))
    );
    assert!(!reply.body.contains("acme-190"));

    let beta = token(&env.beta).await;
    let reply = get(&env, &prov(&beta, "snomD785.htm")).await;
    assert_eq!(reply.status, StatusCode::OK);
    assert!(reply.body.contains(&beta));
}

#[tokio::test]
async fn unknown_token_is_404_and_an_event() {
    let env = env().await;
    assert_negative(&get(&env, &prov(&"A".repeat(32), YEALINK_FILE)).await);
    let events = wait_events(&env.state, 1).await;
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].detail.as_deref(), Some("token sconosciuto"));
    assert_eq!(events[0].ip, IP.parse::<IpAddr>().unwrap());
}

#[tokio::test]
async fn invalid_token_is_404_and_an_event() {
    let env = env().await;
    assert_negative(&get(&env, &prov("corto", YEALINK_FILE)).await);
    let events = wait_events(&env.state, 1).await;
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].detail.as_deref(), Some("token non valido"));
}

#[tokio::test]
async fn ten_unknown_tokens_ban_the_ip_with_scope_web() {
    let env = env().await;
    for i in 0..10 {
        let tok = format!("{i:0>32}");
        assert_negative(&get(&env, &prov(&tok, YEALINK_FILE)).await);
    }
    let mut bans = Vec::new();
    for _ in 0..100 {
        bans = bans_of(&env.state, IP).await;
        if !bans.is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(bans.len(), 1);
    assert_eq!(bans[0].scope, BanScope::Web);
    assert_eq!(bans[0].rule, BanRule::ProvScan);
    // Il blocco vale subito anche per il token giusto.
    let tok = token(&env.acme).await;
    let reply = get(&env, &prov(&tok, YEALINK_FILE)).await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn previous_token_works_during_grace_and_serves_the_new_url() {
    let env = env().await;
    let old = token(&env.acme).await;
    let rotated = rotate_token(&env.acme, false, DateTime::now())
        .await
        .unwrap();
    refresh_tenant(&env.state, "acme").await.unwrap();
    let reply = get(&env, &prov(&old, YEALINK_FILE)).await;
    assert_eq!(reply.status, StatusCode::OK);
    assert!(
        reply
            .body
            .contains(&format!("https://pbx.example.it/_prov/{}/", rotated.token))
    );
    assert!(!reply.body.contains(&old));
}

#[tokio::test]
async fn previous_token_after_grace_is_unknown() {
    let env = env().await;
    let old = token(&env.acme).await;
    // La grazia finisce fra poco più di un secondo; l'indice non si
    // ricostruisce più dopo `refresh_tenant`.
    let now = DateTime::now().timestamp_millis();
    rotate_token(
        &env.acme,
        false,
        DateTime::from_millis(now - 7 * DAY_MS + 1500),
    )
    .await
    .unwrap();
    refresh_tenant(&env.state, "acme").await.unwrap();
    assert_eq!(
        get(&env, &prov(&old, YEALINK_FILE)).await.status,
        StatusCode::OK
    );
    tokio::time::sleep(Duration::from_millis(2000)).await;
    assert_negative(&get(&env, &prov(&old, YEALINK_FILE)).await);
    let events = wait_events(&env.state, 1).await;
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].detail.as_deref(), Some("token sconosciuto"));
}

#[tokio::test]
async fn index_follows_two_rotations() {
    let env = env().await;
    let first = token(&env.acme).await;
    let second = rotate_token(&env.acme, false, DateTime::now())
        .await
        .unwrap()
        .token;
    refresh_tenant(&env.state, "acme").await.unwrap();
    let third = rotate_token(&env.acme, false, DateTime::now())
        .await
        .unwrap()
        .token;
    refresh_tenant(&env.state, "acme").await.unwrap();
    assert_negative(&get(&env, &prov(&first, YEALINK_FILE)).await);
    assert_eq!(
        get(&env, &prov(&second, YEALINK_FILE)).await.status,
        StatusCode::OK
    );
    assert_eq!(
        get(&env, &prov(&third, YEALINK_FILE)).await.status,
        StatusCode::OK
    );
    let events = wait_events(&env.state, 1).await;
    assert_eq!(events.len(), 1);
}

/// Chi rilegge MongoDB e scrive l'indice o la piattaforma in memoria aspetta
/// `refresh_lock`: una ricostruzione non pubblica dati letti prima che lo
/// scrittore precedente abbia finito.
#[tokio::test]
async fn index_writers_wait_for_the_refresh_lock() {
    let env = env().await;
    let held = env
        .state
        .provisioning
        .refresh_lock
        .clone()
        .lock_owned()
        .await;
    let rotated = rotate_token(&env.acme, true, DateTime::now())
        .await
        .unwrap()
        .token;
    let refresh = tokio::spawn({
        let state = env.state.clone();
        async move { refresh_tenant(&state, "acme").await }
    });
    let rebuild = tokio::spawn({
        let state = env.state.clone();
        async move { rebuild_index(&state).await }
    });
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(!refresh.is_finished());
    assert!(!rebuild.is_finished());
    // Ancora il vecchio indice: il nuovo token non c'è.
    assert_negative(&get(&env, &prov(&rotated, YEALINK_FILE)).await);
    drop(held);
    refresh.await.unwrap().unwrap();
    rebuild.await.unwrap().unwrap();
    assert_eq!(
        get(&env, &prov(&rotated, YEALINK_FILE)).await.status,
        StatusCode::OK
    );
}

#[tokio::test]
async fn token_of_a_suspended_tenant_is_404_without_event() {
    let env = env().await;
    let tok = token(&env.acme).await;
    env.state
        .mongo
        .control()
        .collection::<Document>("tenants")
        .update_one(
            doc! { "_id": "acme" },
            doc! { "$set": { "status": "suspended" } },
        )
        .await
        .unwrap();
    assert_negative(&get(&env, &prov(&tok, YEALINK_FILE)).await);
    assert_negative(&get(&env, &prov(&tok, "y000000000096.cfg")).await);
    assert_no_events(&env.state).await;
}

#[tokio::test]
async fn other_tenant_mac_is_404() {
    let env = env().await;
    let acme = token(&env.acme).await;
    let beta = token(&env.beta).await;
    assert_negative(&get(&env, &prov(&acme, "000413aabbcc.xml")).await);
    assert_negative(&get(&env, &prov(&beta, YEALINK_FILE)).await);
    assert_no_events(&env.state).await;
}

#[tokio::test]
async fn snom_name_for_a_yealink_mac_is_404() {
    let env = env().await;
    let tok = token(&env.acme).await;
    assert_negative(&get(&env, &prov(&tok, "snomD785-805ec0aa1601.htm")).await);
    assert_negative(&get(&env, &prov(&tok, "805ec0aa1601.xml")).await);
    assert_no_events(&env.state).await;
    // Il telefono c'è: non finisce fra gli sconosciuti.
    assert!(list_unknown(&env.acme).await.unwrap().is_empty());
}

#[tokio::test]
async fn unknown_mac_is_listed_and_not_an_event() {
    let env = env().await;
    let tok = token(&env.acme).await;
    assert_negative(&get(&env, &prov(&tok, "001122334455.cfg")).await);
    let unknown = list_unknown(&env.acme).await.unwrap();
    assert_eq!(unknown.len(), 1);
    assert_eq!(unknown[0].mac, Mac::parse("001122334455").unwrap());
    assert_eq!(unknown[0].ip, IP);
    assert_eq!(unknown[0].file, "001122334455.cfg");
    assert_eq!(unknown[0].user_agent, USER_AGENT);
    assert_no_events(&env.state).await;
}

#[tokio::test]
async fn over_50_unknown_macs_from_one_ip_become_events_and_stop_writing() {
    let env = env().await;
    let tok = token(&env.acme).await;
    for i in 0..55 {
        let file = format!("0011223344{i:02x}.cfg");
        assert_negative(&get(&env, &prov(&tok, &file)).await);
    }
    assert_eq!(list_unknown(&env.acme).await.unwrap().len(), 50);
    let events = wait_events(&env.state, 5).await;
    assert_eq!(events.len(), 5);
    assert!(
        events
            .iter()
            .all(|event| event.detail.as_deref() == Some("tenant acme"))
    );
}

#[tokio::test]
async fn thirty_unknown_macs_do_not_ban() {
    let env = env().await;
    let tok = token(&env.acme).await;
    for i in 0..30 {
        let file = format!("0011223344{i:02x}.cfg");
        assert_negative(&get(&env, &prov(&tok, &file)).await);
    }
    assert_eq!(list_unknown(&env.acme).await.unwrap().len(), 30);
    assert_no_events(&env.state).await;
    assert!(bans_of(&env.state, IP).await.is_empty());
}

#[tokio::test]
async fn plain_http_is_403_without_redirect_and_without_event() {
    let env = env().await;
    let tok = token(&env.acme).await;
    for path in [
        prov(&tok, YEALINK_FILE),
        prov(&"A".repeat(32), YEALINK_FILE),
        prov("corto", YEALINK_FILE),
    ] {
        let reply = call(&env, Method::GET, &path, IP, ClientScheme::Http).await;
        assert_eq!(reply.status, StatusCode::FORBIDDEN);
        assert_eq!(reply.body, "Provisioning solo in HTTPS");
        assert!(reply.headers.get(header::LOCATION).is_none());
        assert_safe_headers(&reply.headers);
    }
    assert_no_events(&env.state).await;
    // Nessuna traccia di uno scaricamento.
    let phone = find_phone(
        &env.acme,
        &Mac::parse(YEALINK_FILE.trim_end_matches(".cfg")).unwrap(),
    )
    .await
    .unwrap()
    .unwrap();
    assert!(phone.last_fetch.is_none());
}

#[tokio::test]
async fn plain_http_allowed_only_from_trusted() {
    let env = env().await;
    let tok = token(&env.acme).await;
    let path = prov(&tok, YEALINK_FILE);
    trust(&env.state, "198.51.100.0/24");
    // Permesso spento: neanche dalle reti fidate.
    let reply = call(&env, Method::GET, &path, "198.51.100.7", ClientScheme::Http).await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN);

    env.state.provisioning.set_platform(PlatformProvisioning {
        allow_plain_http: true,
        ..platform()
    });
    let reply = call(&env, Method::GET, &path, "198.51.100.7", ClientScheme::Http).await;
    assert_eq!(reply.status, StatusCode::OK);
    let reply = call(&env, Method::GET, &path, IP, ClientScheme::Http).await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN);
    assert_no_events(&env.state).await;
    let phone = find_phone(&env.acme, &Mac::parse("805ec0aa1601").unwrap())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(phone.last_fetch.unwrap().scheme, FetchScheme::Http);
}

#[tokio::test]
async fn tenant_networks_outside_is_404_without_event_and_recorded_on_the_phone() {
    let env = env().await;
    let tok = token(&env.acme).await;
    save_settings(
        &env.acme,
        &SettingsInput {
            sip_host: None,
            resync_min: 60,
            language: ProvLanguage::It,
            networks: vec!["192.0.2.0/24".to_string()],
            timezone: None,
            time_format: None,
            ringtone: None,
        },
    )
    .await
    .unwrap();
    assert_negative(&get(&env, &prov(&tok, YEALINK_FILE)).await);
    assert_negative(&get(&env, &prov(&tok, "y000000000096.cfg")).await);
    assert_no_events(&env.state).await;
    let phone = find_phone(&env.acme, &Mac::parse("805ec0aa1601").unwrap())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(phone.last_refused.unwrap().ip, IP);
    assert!(phone.last_fetch.is_none());

    let reply = get_from(&env, &prov(&tok, YEALINK_FILE), "192.0.2.5").await;
    assert_eq!(reply.status, StatusCode::OK);
    let reply = get_from(&env, &prov(&tok, YEALINK_FILE), "::ffff:192.0.2.6").await;
    assert_eq!(reply.status, StatusCode::OK);
}

#[tokio::test]
async fn rate_limit_returns_429_with_retry_after_and_no_ban() {
    let env = env().await;
    let tok = token(&env.acme).await;
    let missing = prov(&tok, "nessuno.txt");
    for _ in 0..60 {
        assert_negative(&get(&env, &missing).await);
    }
    let reply = get(&env, &missing).await;
    assert_eq!(reply.status, StatusCode::TOO_MANY_REQUESTS);
    assert_safe_headers(&reply.headers);
    let retry: u64 = reply.headers[header::RETRY_AFTER]
        .to_str()
        .unwrap()
        .parse()
        .unwrap();
    assert!(retry >= 1);
    // Il file di un telefono vero non è mai limitato.
    let reply = get(&env, &prov(&tok, YEALINK_FILE)).await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_no_events(&env.state).await;
    assert!(bans_of(&env.state, IP).await.is_empty());
}

#[tokio::test]
async fn trusted_ip_is_not_rate_limited() {
    let env = env().await;
    let tok = token(&env.acme).await;
    trust(&env.state, "198.51.100.0/24");
    let missing = prov(&tok, "nessuno.txt");
    for _ in 0..70 {
        assert_negative(&get_from(&env, &missing, "198.51.100.7").await);
    }
}

#[tokio::test]
async fn mapped_ipv4_shares_the_rate_bucket() {
    let env = env().await;
    let tok = token(&env.acme).await;
    let missing = prov(&tok, "nessuno.txt");
    for _ in 0..30 {
        assert_negative(&get_from(&env, &missing, "203.0.113.9").await);
        assert_negative(&get_from(&env, &missing, "::ffff:203.0.113.9").await);
    }
    let reply = get_from(&env, &missing, "203.0.113.9").await;
    assert_eq!(reply.status, StatusCode::TOO_MANY_REQUESTS);
    let reply = get_from(&env, &missing, "::ffff:203.0.113.9").await;
    assert_eq!(reply.status, StatusCode::TOO_MANY_REQUESTS);
    // Un altro IP ha il suo secchiello.
    assert_negative(&get_from(&env, &missing, "203.0.113.8").await);
}

#[tokio::test]
async fn phone_with_missing_extension_gets_file_without_account() {
    let env = env().await;
    let tok = token(&env.acme).await;
    let secret = password(&env.acme, "190").await;
    env.acme
        .collection::<Document>("extensions")
        .delete_one(doc! { "_id": "190" })
        .await
        .unwrap();
    let reply = get(&env, &prov(&tok, YEALINK_FILE)).await;
    assert_eq!(reply.status, StatusCode::OK);
    assert!(!reply.body.contains("acme-190"));
    assert!(!reply.body.contains(&secret));
    assert!(!reply.body.contains("account.1"));
    assert!(reply.body.contains(&tok));
}

#[tokio::test]
async fn phone_without_extension_gets_file_without_account() {
    let env = env().await;
    let tok = token(&env.acme).await;
    create_phone(
        &env.acme,
        &phone("80:5E:C0:AA:16:02", Vendor::Yealink, "T54W", None),
    )
    .await
    .unwrap();
    let reply = get(&env, &prov(&tok, "805ec0aa1602.cfg")).await;
    assert_eq!(reply.status, StatusCode::OK);
    assert!(!reply.body.contains("account.1"));
    assert!(reply.body.contains(&tok));
}

#[tokio::test]
async fn regenerated_password_is_in_the_next_file() {
    let env = env().await;
    let tok = token(&env.acme).await;
    let first = password(&env.acme, "190").await;
    assert!(
        get(&env, &prov(&tok, YEALINK_FILE))
            .await
            .body
            .contains(&first)
    );
    let second = regenerate_sip_password(&env.acme, "190")
        .await
        .unwrap()
        .sip_password;
    let reply = get(&env, &prov(&tok, YEALINK_FILE)).await;
    assert!(reply.body.contains(&second));
    assert!(!reply.body.contains(&first));
}

#[tokio::test]
async fn hot_desk_phone_gets_the_desk_credentials() {
    let env = env().await;
    let tok = token(&env.acme).await;
    create_extension(&env.acme, "180", "Postazione", "acme")
        .await
        .unwrap();
    assert!(
        set_extension_options(&env.acme, "180", None, 1, None, true)
            .await
            .unwrap()
    );
    create_phone(
        &env.acme,
        &phone("80:5E:C0:AA:16:03", Vendor::Yealink, "T54W", Some("180")),
    )
    .await
    .unwrap();
    let reply = get(&env, &prov(&tok, "805ec0aa1603.cfg")).await;
    assert_eq!(reply.status, StatusCode::OK);
    assert!(reply.body.contains("acme-180"));
    assert!(reply.body.contains(&password(&env.acme, "180").await));
    assert!(!reply.body.contains("acme-190"));
}

/// Raccoglie le righe del log in memoria.
#[derive(Clone, Default)]
struct Capture(Arc<Mutex<Vec<u8>>>);

impl Write for Capture {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Sottoscrittore globale del binario: uno di thread (`set_default`) perde
/// le righe quando altri test girano insieme, per la cache dell'interesse
/// dei callsite. Raccoglie anche le righe degli altri test, che non hanno
/// questi token.
fn capture() -> Capture {
    static CAPTURE: std::sync::OnceLock<Capture> = std::sync::OnceLock::new();
    CAPTURE
        .get_or_init(|| {
            let capture = Capture::default();
            let writer = capture.clone();
            let subscriber = tracing_subscriber::fmt()
                .with_max_level(tracing::Level::TRACE)
                .with_ansi(false)
                .with_writer(move || writer.clone())
                .finish();
            tracing::subscriber::set_global_default(subscriber).unwrap();
            capture
        })
        .clone()
}

#[tokio::test]
async fn logs_never_contain_token_or_password() {
    let capture = capture();

    let env = env().await;
    let old = token(&env.acme).await;
    let new = rotate_token(&env.acme, false, DateTime::now())
        .await
        .unwrap()
        .token;
    refresh_tenant(&env.state, "acme").await.unwrap();
    let secret = password(&env.acme, "190").await;

    assert_eq!(
        get(&env, &prov(&new, YEALINK_FILE)).await.status,
        StatusCode::OK
    );
    assert_negative(&get(&env, &prov(&"B".repeat(32), YEALINK_FILE)).await);
    let reply = call(
        &env,
        Method::GET,
        &prov(&old, YEALINK_FILE),
        IP,
        ClientScheme::Http,
    )
    .await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN);
    assert_eq!(
        get_from(&env, &prov(&old, YEALINK_FILE), "203.0.113.77")
            .await
            .status,
        StatusCode::OK
    );
    wait_events(&env.state, 1).await;
    tokio::time::sleep(Duration::from_millis(200)).await;

    let text = String::from_utf8(capture.0.lock().unwrap().clone()).unwrap();
    for secret in [&old, &new, &secret, &"B".repeat(32)] {
        assert!(!text.contains(secret.as_str()), "segreto nel log:\n{text}");
    }
    assert!(text.contains("/_prov/***/805ec0aa1601.cfg"), "{text}");
    // Il cambio di IP del telefono è nel log, con i due IP.
    assert!(
        text.lines()
            .any(|line| line.contains(IP) && line.contains("203.0.113.77")),
        "{text}"
    );
}

#[tokio::test]
async fn last_fetch_is_written_at_most_once_a_minute() {
    let env = env().await;
    let tok = token(&env.acme).await;
    let mac = Mac::parse("805ec0aa1601").unwrap();
    assert_eq!(
        get(&env, &prov(&tok, YEALINK_FILE)).await.status,
        StatusCode::OK
    );
    let first = find_phone(&env.acme, &mac)
        .await
        .unwrap()
        .unwrap()
        .last_fetch
        .unwrap();
    assert_eq!(first.ip, IP);
    assert_eq!(first.file, YEALINK_FILE);
    assert_eq!(first.user_agent, USER_AGENT);
    assert_eq!(first.scheme, FetchScheme::Https);
    tokio::time::sleep(Duration::from_millis(20)).await;
    get(&env, &prov(&tok, YEALINK_FILE)).await;
    let second = find_phone(&env.acme, &mac)
        .await
        .unwrap()
        .unwrap()
        .last_fetch
        .unwrap();
    assert_eq!(second.at, first.at);
    // Un IP diverso si scrive subito.
    get_from(&env, &prov(&tok, YEALINK_FILE), "203.0.113.11").await;
    let third = find_phone(&env.acme, &mac)
        .await
        .unwrap()
        .unwrap()
        .last_fetch
        .unwrap();
    assert_eq!(third.ip, "203.0.113.11");
}
