//! Directory per i telefoni (Fase 3, pezzo 8, Task 5): rotta
//! `/_prov/{token}/dir/{mac}/{name}` e `<mac>-directory.xml` di Poly, passi
//! di `decide`, intestazioni, `ETag` e 304, riservatezza dei personali,
//! limiti, REST delle impostazioni, dettaglio del telefono e `/me`.
//! MongoDB con testcontainers.

use crate::common;

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{HeaderMap, Method, Request, StatusCode, header};
use mongodb::Database;
use mongodb::bson::{DateTime, Document, doc};
use serde_json::{Value, json};
use sha2::Digest;
use std::io::Write;
use std::net::IpAddr;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tower::ServiceExt;
use yggdrasil_acl::{GrantEntry, Level, Module, Role, assign_roles};
use yggdrasil_db::{TenantSlug, apply_pending};
use yggdrasil_server::provisioning::{plain_app, rebuild_index};
use yggdrasil_server::security::{EventRow, FirewallSnapshot};
use yggdrasil_server::services::audit;
use yggdrasil_server::{AppState, ClientAddr, ClientScheme};
use yggdrasil_telephony::TELEPHONY_MIGRATIONS;
use yggdrasil_telephony::contacts::rules::{search_text, sort_key, stored_numbers};
use yggdrasil_telephony::contacts::{
    CONTACTS_COLLECTION, Contact, ContactFields, ContactNumber, ContactStore, NumberType,
    PersonalSettings, save_personal_settings,
};
use yggdrasil_telephony::extension::create_extension;
use yggdrasil_telephony::provisioning::{
    FetchScheme, LastFetch, Mac, PhoneInput, PlatformProvisioning, RefusedReason, Transport,
    Vendor, create_phone, find_phone, list_unknown, load_settings, peek_settings, record_fetch,
    save_platform,
};
use yggdrasil_telephony::security::{Cidr, NetworkEntry, SecuritySettings, Zone};
use yggdrasil_telephony::sip_tls::Encryption;

/// IP del client predefinito: non fidato, non bloccato.
const IP: &str = "203.0.113.10";
/// IP fidato da cui l'HTTP in chiaro è permesso.
const TRUSTED_IP: &str = "198.51.100.7";
const COUNTRY: &str = "IT";

/// Telefoni di acme: produttore, modello, MAC e interno della linea 1.
const YEALINK: &str = "805ec0aa1601";
const SNOM: &str = "000413aa1602";
const GRANDSTREAM: &str = "c074ad001603";
const FANVIL: &str = "0c383e001604";
const POLY: &str = "64167f001605";
/// Yealink sulla postazione 163.
const HOT_DESK: &str = "805ec0aa1606";

/// Nome di un contatto personale di pd161: mai fuori dal suo telefono.
const SECRET_FIRST: &str = "Segretina";
const SECRET_LAST: &str = "Riservatissima";
const SECRET_NUMBER: &str = "+39 333 7654321";
const SECRET_DIAL: &str = "3337654321";

struct Env {
    _mongo: common::TestMongo,
    state: AppState,
    acme: Database,
    beta: Database,
    tok: String,
    /// Id dell'utente pd161, legato all'interno 161.
    pd161: String,
}

async fn state_on(uri: &str) -> AppState {
    AppState {
        contacts_lookup: Default::default(),
        mongo: Arc::new(yggdrasil_db::MongoContext::connect(uri).await.unwrap()),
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
        sip_tls: Default::default(),
        provisioning: yggdrasil_server::provisioning::ProvisioningShared {
            render_binary: Some(std::path::PathBuf::from(env!("CARGO_BIN_EXE_yggdrasil"))),
            ..Default::default()
        },
        asterisk_config_dir: std::env::temp_dir(),
        asterisk_data_dir: std::env::temp_dir(),
        asterisk_control: yggdrasil_asterisk_supervisor::control_channel().0,
        tftp: Default::default(),
    }
}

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
    let db = state.mongo.tenant(&TenantSlug::parse(slug).unwrap());
    apply_pending(&db, &TELEPHONY_MIGRATIONS).await.unwrap();
    db
}

fn phone(mac: &str, vendor: Vendor, model: &str, extension: &str) -> PhoneInput {
    PhoneInput {
        mac: mac.to_string(),
        vendor,
        model: model.to_string(),
        extension: Some(extension.to_string()),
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

fn fields(first: &str, last: &str, numbers: &[(NumberType, &str)]) -> ContactFields {
    ContactFields {
        first_name: first.into(),
        last_name: last.into(),
        numbers: numbers
            .iter()
            .map(|(kind, number)| ContactNumber {
                r#type: *kind,
                number: (*number).into(),
            })
            .collect(),
        ..ContactFields::default()
    }
}

async fn add_contact(store: &ContactStore, first: &str, last: &str, number: &str) {
    store
        .create(
            fields(first, last, &[(NumberType::Cellulare, number)]),
            "admin",
            COUNTRY,
        )
        .await
        .unwrap();
}

/// Utente del tenant acme, con un ruolo che dà `grants` (nessuno: senza ruoli).
async fn add_user(
    db: &Database,
    state: &AppState,
    username: &str,
    grants: &[(Module, Level)],
) -> String {
    let user = yggdrasil_auth::user::create_user(
        db,
        &format!("Nome di {username}"),
        username,
        None,
        "password123",
    )
    .await
    .unwrap();
    if !grants.is_empty() {
        let role = format!("role-{username}");
        db.collection::<Role>("roles")
            .insert_one(Role {
                slug: role.clone(),
                name: role.clone(),
                description: None,
                priority: 10,
                is_system: false,
                grants: grants
                    .iter()
                    .map(|(module, level)| GrantEntry {
                        module: *module,
                        level: *level,
                    })
                    .collect(),
            })
            .await
            .unwrap();
        let slug = TenantSlug::parse("acme").unwrap();
        assign_roles(&state.mongo, &slug, &user.user_id, vec![role])
            .await
            .unwrap();
    }
    user.user_id
}

/// Lega l'interno all'utente (campo `user_id` del pezzo 7).
async fn link(db: &Database, number: &str, user: &str) {
    db.collection::<Document>("extensions")
        .update_one(doc! { "_id": number }, doc! { "$set": { "user_id": user } })
        .await
        .unwrap();
}

async fn consent(db: &Database, user: &str, on: bool) {
    save_personal_settings(
        db,
        user,
        &PersonalSettings {
            caller_name: true,
            phone_directory: on,
        },
    )
    .await
    .unwrap();
}

/// Impostazioni della directory scritte direttamente (i campi assenti
/// prendono i predefiniti).
async fn directory(db: &Database, settings: Document) {
    let mut document = settings;
    document.insert("_id", "directory");
    db.collection::<Document>("provisioning")
        .replace_one(doc! { "_id": "directory" }, document)
        .upsert(true)
        .await
        .unwrap();
}

async fn directory_on(db: &Database) {
    directory(db, doc! { "enabled": true }).await;
}

/// acme: interni 161 (legato a pd161, che ha un contatto personale e la
/// scelta accesa solo se il test la accende), 162, 163 (postazione),
/// 164-166; un telefono per produttore, più un Yealink sulla postazione.
/// Rubrica condivisa con due contatti. beta: interno 200 con un Yealink.
async fn env() -> Env {
    let mongo = common::start().await;
    let state = state_on(&mongo.uri).await;
    let acme = add_tenant(&state, "acme").await;
    let beta = add_tenant(&state, "beta").await;
    for (number, name) in [
        ("161", "Paolo Diretti"),
        ("162", "Anna Bianchi"),
        ("163", "Postazione"),
        ("164", "Gino Grandi"),
        ("165", "Fausto Fanti"),
        ("166", "Piero Poli"),
    ] {
        create_extension(&acme, number, name, "acme").await.unwrap();
    }
    acme.collection::<Document>("extensions")
        .update_one(doc! { "_id": "163" }, doc! { "$set": { "hot_desk": true } })
        .await
        .unwrap();
    create_extension(&beta, "200", "Bruno Beta", "beta")
        .await
        .unwrap();
    for (mac, vendor, model, number) in [
        (YEALINK, Vendor::Yealink, "T54W", "161"),
        (SNOM, Vendor::Snom, "D785", "162"),
        (GRANDSTREAM, Vendor::Grandstream, "GRP2614", "164"),
        (FANVIL, Vendor::Fanvil, "X4U", "165"),
        (POLY, Vendor::Poly, "VVX450", "166"),
        (HOT_DESK, Vendor::Yealink, "T54W", "163"),
    ] {
        create_phone(&acme, &phone(mac, vendor, model, number))
            .await
            .unwrap();
    }
    create_phone(
        &beta,
        &phone("805ec0bb0200", Vendor::Yealink, "T54W", "200"),
    )
    .await
    .unwrap();
    let pd161 = add_user(&acme, &state, "pd161", &[]).await;
    link(&acme, "161", &pd161).await;
    add_contact(
        &ContactStore::personal(&acme, &pd161),
        SECRET_FIRST,
        SECRET_LAST,
        SECRET_NUMBER,
    )
    .await;
    let shared = ContactStore::shared(&acme);
    add_contact(&shared, "Studio", "Bianchi", "+39 02 7654321").await;
    add_contact(&shared, "Hotel", "Parigi", "+33 1 23456789").await;
    load_settings(&acme).await.unwrap();
    load_settings(&beta).await.unwrap();
    save_platform(&state.mongo.control(), &platform())
        .await
        .unwrap();
    rebuild_index(&state).await.unwrap();
    let tok = peek_settings(&acme).await.unwrap().unwrap().token;
    Env {
        _mongo: mongo,
        state,
        acme,
        beta,
        tok,
        pd161,
    }
}

// --- Client della rotta pubblica ---

struct Reply {
    status: StatusCode,
    headers: HeaderMap,
    body: String,
}

async fn call_with(
    env: &Env,
    method: Method,
    path: &str,
    ip: &str,
    scheme: ClientScheme,
    if_none_match: Option<&str>,
) -> Reply {
    let mut request = Request::builder()
        .method(method)
        .uri(path)
        .header(header::USER_AGENT, "Yealink SIP-T54W 96.86.0.100");
    if let Some(tag) = if_none_match {
        request = request.header(header::IF_NONE_MATCH, tag);
    }
    let mut request = request.body(Body::empty()).unwrap();
    request
        .extensions_mut()
        .insert(ClientAddr(ip.parse::<IpAddr>().unwrap()));
    request.extensions_mut().insert(scheme);
    let response = plain_app(env.state.clone()).oneshot(request).await.unwrap();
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
    call_with(env, Method::GET, path, ip, ClientScheme::Https, None).await
}

async fn get(env: &Env, path: &str) -> Reply {
    get_from(env, path, IP).await
}

/// HTTP in chiaro da un IP fidato, con `allow_plain_http`.
async fn plain(env: &Env, path: &str) -> Reply {
    call_with(env, Method::GET, path, TRUSTED_IP, ClientScheme::Http, None).await
}

fn dir(tok: &str, mac: &str, name: &str) -> String {
    format!("/_prov/{tok}/dir/{mac}/{name}")
}

fn prov(tok: &str, file: &str) -> String {
    format!("/_prov/{tok}/{file}")
}

fn assert_negative(reply: &Reply) {
    assert_eq!(reply.status, StatusCode::NOT_FOUND, "{}", reply.body);
    assert!(reply.body.is_empty(), "corpo inatteso: {}", reply.body);
    assert_eq!(reply.headers[header::CACHE_CONTROL], "no-store");
    assert_eq!(reply.headers[header::X_CONTENT_TYPE_OPTIONS], "nosniff");
    assert!(reply.headers.get(header::SET_COOKIE).is_none());
}

fn assert_served(reply: &Reply, content_type: &str) {
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.headers[header::CONTENT_TYPE], content_type);
    assert_eq!(reply.headers[header::CACHE_CONTROL], "private, no-cache");
    assert_eq!(reply.headers[header::X_CONTENT_TYPE_OPTIONS], "nosniff");
    assert!(reply.headers.get(header::SET_COOKIE).is_none());
    let etag = reply.headers[header::ETAG].to_str().unwrap();
    assert_eq!(etag.len(), 18, "{etag}");
    assert!(etag.starts_with('"') && etag.ends_with('"'), "{etag}");
    assert!(
        etag[1..17]
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)),
        "{etag}"
    );
}

const XML: &str = "text/xml; charset=utf-8";
const JSON: &str = "application/json; charset=utf-8";

fn prov_events(state: &AppState) -> Vec<EventRow> {
    state
        .security
        .recent_events()
        .into_iter()
        .filter(|event| event.source == "provisioning")
        .collect()
}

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

/// HTTP in chiaro permesso dalle reti fidate.
fn allow_plain(env: &Env) {
    trust(&env.state, "198.51.100.0/24");
    env.state.provisioning.set_platform(PlatformProvisioning {
        allow_plain_http: true,
        ..platform()
    });
}

async fn phone_of(db: &Database, mac: &str) -> yggdrasil_telephony::provisioning::Phone {
    find_phone(db, &Mac::parse(mac).unwrap())
        .await
        .unwrap()
        .unwrap()
}

/// Toglie `last_directory` e `last_personal` (le scritture sono al più una
/// al minuto).
async fn forget_directory(db: &Database, mac: &str) {
    db.collection::<Document>("phones")
        .update_one(
            doc! { "_id": mac },
            doc! { "$unset": { "last_directory": "", "last_personal": "" } },
        )
        .await
        .unwrap();
}

fn sha256_hex(bytes: &[u8]) -> String {
    sha2::Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

// --- Client della REST ---

fn cookie(state: &AppState, token: String) -> String {
    let jar = axum_extra::extract::cookie::SignedCookieJar::new(state.key.clone()).add(
        axum_extra::extract::cookie::Cookie::new(
            yggdrasil_server::auth::SESSION_COOKIE_NAME,
            token,
        ),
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

async fn login(env: &Env, db: &Database, user: &str) -> String {
    let session = yggdrasil_auth::session::create_session(
        db,
        yggdrasil_auth::session::TENANT_SESSIONS_COLLECTION,
        user,
        Duration::from_secs(3600),
    )
    .await
    .unwrap();
    cookie(&env.state, session.token)
}

struct Rest {
    status: StatusCode,
    body: String,
}

impl Rest {
    fn json(&self) -> Value {
        serde_json::from_str(&self.body).unwrap_or_else(|_| panic!("JSON: {}", self.body))
    }
}

async fn rest(router: &Router, method: &str, uri: &str, cookie: &str, body: Option<Value>) -> Rest {
    let request = Request::builder()
        .method(method)
        .uri(uri)
        .header(header::COOKIE, cookie);
    let mut request = match body {
        Some(body) => request
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body.to_string())),
        None => request.body(Body::empty()),
    }
    .unwrap();
    request
        .extensions_mut()
        .insert(ClientAddr(TRUSTED_IP.parse::<IpAddr>().unwrap()));
    let response = router.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    Rest {
        status,
        body: String::from_utf8_lossy(&body).into_owned(),
    }
}

fn phones_router(env: &Env) -> Router {
    yggdrasil_server::provisioning::rest::router(env.state.clone())
}

/// Router della v1: le scelte personali stanno in `/api/v1/me/settings`.
fn me_router(env: &Env) -> Router {
    yggdrasil_server::api_v1::router(env.state.clone())
}

/// Cookie `<slug>.<token>` della v1 per l'utente `user` di acme.
async fn login_v1(env: &Env, user: &str) -> String {
    let session = yggdrasil_auth::session::create_session(
        &env.acme,
        yggdrasil_auth::session::TENANT_SESSIONS_COLLECTION,
        user,
        Duration::from_secs(3600),
    )
    .await
    .unwrap();
    cookie(
        &env.state,
        yggdrasil_auth::session::session_cookie_value(
            &TenantSlug::parse("acme").unwrap(),
            &session.token,
        ),
    )
}

// --- Prove ---

/// Passi comuni con la configurazione (spec §9.2): schema, token, tenant,
/// provisioning, reti del tenant con `last_refused`.
#[tokio::test]
async fn directory_follows_decide_steps() {
    let env = env().await;
    directory_on(&env.acme).await;
    let path = dir(&env.tok, YEALINK, "yealink-interni.xml");
    assert_served(&get(&env, &path).await, XML);

    // 1. Schema: HTTP da un IP non fidato, prima del token.
    let reply = call_with(&env, Method::GET, &path, IP, ClientScheme::Http, None).await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN);
    assert_eq!(reply.body, "Provisioning solo in HTTPS");
    assert_no_events(&env.state).await;

    // 2-3. Token malformato e sconosciuto: 404 con evento.
    assert_negative(&get(&env, &dir("corto", YEALINK, "yealink-interni.xml")).await);
    let unknown = "A".repeat(32);
    assert_negative(&get(&env, &dir(&unknown, YEALINK, "yealink-interni.xml")).await);
    assert_eq!(wait_events(&env.state, 2).await.len(), 2);

    // 4. Tenant sospeso: 404 senza evento.
    let before = prov_events(&env.state).len();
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
    assert_negative(&get(&env, &path).await);
    env.state
        .mongo
        .control()
        .collection::<Document>("tenants")
        .update_one(
            doc! { "_id": "acme" },
            doc! { "$set": { "status": "active" } },
        )
        .await
        .unwrap();

    // 5. Provisioning spento dalla piattaforma: 404 senza evento.
    env.state
        .provisioning
        .set_platform(PlatformProvisioning::default());
    assert_negative(&get(&env, &path).await);
    env.state.provisioning.set_platform(platform());

    // 6. Reti del tenant: 404 e `last_refused` sul telefono.
    env.acme
        .collection::<Document>("provisioning")
        .update_one(
            doc! { "_id": "settings" },
            doc! { "$set": { "networks": ["10.0.0.0/8"] } },
        )
        .await
        .unwrap();
    assert_negative(&get(&env, &path).await);
    let refused = phone_of(&env.acme, YEALINK).await.last_refused.unwrap();
    assert_eq!(refused.ip, IP);
    assert_eq!(refused.reason, None);
    assert_served(&get_from(&env, &path, "10.1.2.3").await, XML);
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(prov_events(&env.state).len(), before);
}

/// Nessuna directory senza MAC (Ruling 2): né il comune Poly né un MAC
/// malformato; nessun telefono sconosciuto annotato.
#[tokio::test]
async fn no_directory_without_mac() {
    let env = env().await;
    directory_on(&env.acme).await;
    for path in [
        prov(&env.tok, "000000000000-directory.xml"),
        dir(&env.tok, "nomac", "directory.json"),
        dir(&env.tok, "805ec0aa160", "directory.json"),
        dir(&env.tok, "805ec0aa1601x", "directory.json"),
        dir(&env.tok, YEALINK, "64167f001605-directory.xml"),
        dir(&env.tok, YEALINK, "805ec0aa1601.cfg"),
        dir(&env.tok, YEALINK, "sconosciuto.xml"),
    ] {
        assert_negative(&get(&env, &path).await);
    }
    assert_no_events(&env.state).await;
    assert!(list_unknown(&env.acme).await.unwrap().is_empty());
    // Il MAC in maiuscolo è lo stesso telefono.
    assert_served(
        &get(&env, &dir(&env.tok, "805EC0AA1601", "directory.json")).await,
        JSON,
    );
}

/// Un formato solo al suo produttore (Ruling 19), il JSON a tutti.
#[tokio::test]
async fn wrong_vendor_is_404_without_event() {
    let env = env().await;
    directory_on(&env.acme).await;
    for name in [
        "snom-tbook.xml",
        "snom-menu.xml",
        "snom-dir-rubrica.xml",
        "snom-search-rubrica.xml",
        "phonebook.xml",
        "fanvil.xml",
    ] {
        assert_negative(&get(&env, &dir(&env.tok, YEALINK, name)).await);
    }
    assert_negative(&get(&env, &dir(&env.tok, SNOM, "yealink-rubrica.xml")).await);
    assert_negative(&get(&env, &prov(&env.tok, &format!("{YEALINK}-directory.xml"))).await);
    assert_no_events(&env.state).await;
    for mac in [YEALINK, SNOM, GRANDSTREAM, FANVIL, POLY] {
        assert_served(
            &get(&env, &dir(&env.tok, mac, "directory.json")).await,
            JSON,
        );
    }
}

/// Telefono assente: come un file con MAC sconosciuto (annotato).
#[tokio::test]
async fn unknown_mac_is_noted() {
    let env = env().await;
    directory_on(&env.acme).await;
    assert_negative(&get(&env, &dir(&env.tok, "001122334455", "directory.json")).await);
    assert_negative(&get(&env, &prov(&env.tok, "001122334466-directory.xml")).await);
    let unknown = list_unknown(&env.acme).await.unwrap();
    let macs: Vec<String> = unknown.iter().map(|u| u.mac.as_str().to_string()).collect();
    assert!(macs.contains(&"001122334455".to_string()), "{macs:?}");
    assert!(macs.contains(&"001122334466".to_string()), "{macs:?}");
    assert_no_events(&env.state).await;
}

/// Stesso corpo e stesse intestazioni per directory spenta, elenco spento,
/// telefono assente, nome sbagliato e produttore sbagliato.
#[tokio::test]
async fn negative_answers_are_indistinguishable() {
    let env = env().await;
    let off = get(&env, &dir(&env.tok, YEALINK, "yealink-interni.xml")).await;
    directory(&env.acme, doc! { "enabled": true, "shared": false }).await;
    let replies = [
        off,
        get(&env, &dir(&env.tok, YEALINK, "yealink-rubrica.xml")).await,
        get(&env, &dir(&env.tok, "001122334455", "yealink-interni.xml")).await,
        get(&env, &dir(&env.tok, YEALINK, "yealink-tutte.xml")).await,
        get(&env, &dir(&env.tok, YEALINK, "phonebook.xml")).await,
        get(&env, &dir(&env.tok, YEALINK, "directory.json?page=1000")).await,
    ];
    for reply in &replies {
        assert_negative(reply);
        assert_eq!(reply.headers, replies[0].headers);
        assert_eq!(reply.body, replies[0].body);
    }
}

#[tokio::test]
async fn directory_off_and_list_off_are_404() {
    let env = env().await;
    for name in ["yealink-interni.xml", "directory.json"] {
        assert_negative(&get(&env, &dir(&env.tok, YEALINK, name)).await);
    }
    assert_negative(&get(&env, &prov(&env.tok, &format!("{POLY}-directory.xml"))).await);
    directory(
        &env.acme,
        doc! { "enabled": true, "shared": false, "personal": false },
    )
    .await;
    assert_served(
        &get(&env, &dir(&env.tok, YEALINK, "yealink-interni.xml")).await,
        XML,
    );
    for name in [
        "yealink-rubrica.xml",
        "yealink-personali.xml",
        "directory.json?list=rubrica",
        "directory.json?list=personali",
    ] {
        assert_negative(&get(&env, &dir(&env.tok, YEALINK, name)).await);
    }
    assert_negative(&get(&env, &dir(&env.tok, SNOM, "snom-dir-rubrica.xml")).await);
    assert_negative(&get(&env, &dir(&env.tok, SNOM, "snom-search-personali.xml")).await);
    // `tutte` e i formati uniti restano, con i soli interni.
    let all = get(&env, &dir(&env.tok, YEALINK, "directory.json")).await;
    assert_served(&all, JSON);
    assert!(!all.body.contains("Studio Bianchi"), "{}", all.body);
    assert!(all.body.contains("Paolo Diretti"), "{}", all.body);
    assert_no_events(&env.state).await;
    assert!(list_unknown(&env.acme).await.unwrap().is_empty());
}

#[tokio::test]
async fn serves_each_format_with_headers() {
    let env = env().await;
    directory_on(&env.acme).await;
    let cases = [
        (
            dir(&env.tok, YEALINK, "yealink-interni.xml"),
            XML,
            "<YealinkIPPhoneDirectory>",
            "yealink",
        ),
        (
            dir(&env.tok, YEALINK, "yealink-rubrica.xml"),
            XML,
            "Studio Bianchi",
            "yealink",
        ),
        (
            dir(&env.tok, SNOM, "snom-tbook.xml"),
            XML,
            "<tbook complete=\"true\">",
            "snom_tbook",
        ),
        (
            dir(&env.tok, SNOM, "snom-menu.xml"),
            XML,
            "<SnomIPPhoneMenu>",
            "snom_minibrowser",
        ),
        (
            dir(&env.tok, SNOM, "snom-dir-rubrica.xml"),
            XML,
            "<SnomIPPhoneDirectory>",
            "snom_minibrowser",
        ),
        (
            dir(&env.tok, SNOM, "snom-search-rubrica.xml"),
            XML,
            "<SnomIPPhoneInput>",
            "snom_minibrowser",
        ),
        (
            dir(&env.tok, GRANDSTREAM, "phonebook.xml"),
            XML,
            "<AddressBook>",
            "grandstream",
        ),
        (
            dir(&env.tok, FANVIL, "fanvil.xml"),
            XML,
            "<FanvilIPPhoneDirectory>",
            "fanvil",
        ),
        (
            prov(&env.tok, &format!("{POLY}-directory.xml")),
            XML,
            "<directory>",
            "poly",
        ),
        (
            dir(&env.tok, POLY, "directory.json"),
            JSON,
            "\"version\":1",
            "json",
        ),
    ];
    for (path, content_type, marker, format) in cases {
        let reply = get(&env, &path).await;
        assert_served(&reply, content_type);
        assert!(reply.body.contains(marker), "{path}: {}", reply.body);
        // `ETag` = 16 cifre del SHA-256 del corpo.
        let etag = reply.headers[header::ETAG].to_str().unwrap();
        assert_eq!(&etag[1..17], &sha256_hex(reply.body.as_bytes())[..16]);
        // HEAD: le stesse intestazioni senza corpo.
        let head = call_with(&env, Method::HEAD, &path, IP, ClientScheme::Https, None).await;
        assert_eq!(head.status, StatusCode::OK);
        assert_eq!(head.headers[header::ETAG], reply.headers[header::ETAG]);
        assert!(head.body.is_empty());
        let mac = path
            .split('/')
            .find(|part| part.len() == 12 || part.ends_with("-directory.xml"))
            .map(|part| part[..12].to_string())
            .unwrap();
        let last = phone_of(&env.acme, &mac).await.last_directory.unwrap();
        assert_eq!(last.format, format, "{path}");
        assert_eq!(last.scheme, FetchScheme::Https);
        assert_eq!(last.ip, IP);
        assert!(!last.unchanged && !last.search && !last.truncated);
    }
    // Rubrica Yealink: due voci, numero da comporre senza `+`.
    let rubrica = get(&env, &dir(&env.tok, YEALINK, "yealink-rubrica.xml")).await;
    assert!(rubrica.body.contains(">027654321<"), "{}", rubrica.body);
    assert!(rubrica.body.contains(">0033123456789<"), "{}", rubrica.body);
    assert!(!rubrica.body.contains('+'), "{}", rubrica.body);
    // Il menu Snom porta gli URL con il token attuale.
    let menu = get(&env, &dir(&env.tok, SNOM, "snom-menu.xml")).await;
    assert!(
        menu.body.contains(&format!(
            "https://pbx.example.it/_prov/{}/dir/{SNOM}/snom-dir-rubrica.xml",
            env.tok
        )),
        "{}",
        menu.body
    );
    assert_no_events(&env.state).await;
}

#[tokio::test]
async fn etag_and_304() {
    let env = env().await;
    directory_on(&env.acme).await;
    let path = dir(&env.tok, YEALINK, "yealink-rubrica.xml");
    let first = get(&env, &path).await;
    assert_served(&first, XML);
    let etag = first.headers[header::ETAG].to_str().unwrap().to_string();
    forget_directory(&env.acme, YEALINK).await;
    let again = call_with(
        &env,
        Method::GET,
        &path,
        IP,
        ClientScheme::Https,
        Some(&etag),
    )
    .await;
    assert_eq!(again.status, StatusCode::NOT_MODIFIED);
    assert!(again.body.is_empty());
    assert_eq!(again.headers[header::ETAG], etag.as_str());
    assert_eq!(again.headers[header::CACHE_CONTROL], "private, no-cache");
    let last = phone_of(&env.acme, YEALINK).await.last_directory.unwrap();
    assert!(last.unchanged);
    assert_eq!(last.entries, 2);
    // Un `ETag` diverso: il corpo intero.
    let other = call_with(
        &env,
        Method::GET,
        &path,
        IP,
        ClientScheme::Https,
        Some("\"0000000000000000\""),
    )
    .await;
    assert_served(&other, XML);
    assert_eq!(other.body, first.body);
    // Il corpo cambia con la rubrica.
    add_contact(
        &ContactStore::shared(&env.acme),
        "Nuovo",
        "Arrivato",
        "+39 06 1234567",
    )
    .await;
    let changed = call_with(
        &env,
        Method::GET,
        &path,
        IP,
        ClientScheme::Https,
        Some(&etag),
    )
    .await;
    assert_served(&changed, XML);
    assert_ne!(changed.headers[header::ETAG], etag.as_str());
}

/// Personali solo in HTTPS (Ruling 4); `last_personal` solo con voci.
#[tokio::test]
async fn personal_empty_over_plain_http() {
    let env = env().await;
    directory_on(&env.acme).await;
    consent(&env.acme, &env.pd161, true).await;
    allow_plain(&env);
    let path = dir(&env.tok, YEALINK, "yealink-personali.xml");
    let over_http = plain(&env, &path).await;
    assert_served(&over_http, XML);
    assert!(!over_http.body.contains(SECRET_LAST), "{}", over_http.body);
    let json = plain(&env, &dir(&env.tok, YEALINK, "directory.json")).await;
    assert!(!json.body.contains(SECRET_LAST), "{}", json.body);
    let phone = phone_of(&env.acme, YEALINK).await;
    assert_eq!(phone.last_directory.unwrap().scheme, FetchScheme::Http);
    assert!(phone.last_personal.is_none());

    let over_https = get(&env, &path).await;
    assert_served(&over_https, XML);
    assert!(over_https.body.contains(SECRET_LAST), "{}", over_https.body);
    assert!(over_https.body.contains(SECRET_DIAL), "{}", over_https.body);
    let personal = phone_of(&env.acme, YEALINK).await.last_personal.unwrap();
    assert_eq!(personal.user_id, env.pd161);
    assert_eq!(personal.entries, 1);
    assert_eq!(personal.ip, IP);

    // Senza la scelta: vuoto, stessa forma.
    consent(&env.acme, &env.pd161, false).await;
    let off = get(&env, &path).await;
    assert_served(&off, XML);
    assert!(!off.body.contains(SECRET_LAST));
    assert!(off.body.contains("<YealinkIPPhoneDirectory>"));
}

/// La regola del canale sicuro del pezzo 4 vale per la directory (Ruling 5).
#[tokio::test]
async fn secure_phone_directory_refused_over_http() {
    let env = env().await;
    directory_on(&env.acme).await;
    let control = env.state.mongo.control();
    let mut config = yggdrasil_telephony::sip_tls::load_sip_tls(&control)
        .await
        .unwrap();
    config.enabled = true;
    yggdrasil_telephony::sip_tls::save_sip_tls(&control, &config)
        .await
        .unwrap();
    allow_plain(&env);
    assert!(
        yggdrasil_telephony::extension::set_extension_encryption(
            &env.acme,
            "161",
            Some(Encryption::Preferita),
            true
        )
        .await
        .unwrap()
    );
    for name in ["yealink-interni.xml", "directory.json"] {
        let reply = plain(&env, &dir(&env.tok, YEALINK, name)).await;
        assert_eq!(reply.status, StatusCode::FORBIDDEN, "{}", reply.body);
        assert_eq!(reply.body, "Configurazione cifrata: solo in HTTPS");
    }
    let phone = phone_of(&env.acme, YEALINK).await;
    assert_eq!(
        phone.last_refused.unwrap().reason,
        Some(RefusedReason::SecureConfigOverHttp)
    );
    assert!(phone.last_directory.is_none());
    // In HTTPS sì; un telefono in chiaro anche in HTTP.
    assert_served(
        &get(&env, &dir(&env.tok, YEALINK, "yealink-interni.xml")).await,
        XML,
    );
    assert_served(
        &plain(&env, &dir(&env.tok, SNOM, "snom-tbook.xml")).await,
        XML,
    );
    assert_no_events(&env.state).await;
}

/// Le postazioni non ricevono mai personali (Ruling 7), nemmeno legate a
/// un utente con la scelta accesa.
#[tokio::test]
async fn hot_desk_phone_never_gets_personal() {
    let env = env().await;
    directory_on(&env.acme).await;
    let desk = add_user(&env.acme, &env.state, "pd163", &[]).await;
    link(&env.acme, "163", &desk).await;
    consent(&env.acme, &desk, true).await;
    add_contact(
        &ContactStore::personal(&env.acme, &desk),
        "Postino",
        "Personalissimo",
        "+39 347 1112223",
    )
    .await;
    for name in [
        "yealink-personali.xml",
        "directory.json",
        "directory.json?list=personali",
    ] {
        let reply = get(&env, &dir(&env.tok, HOT_DESK, name)).await;
        assert_served(&reply, if name.ends_with(".xml") { XML } else { JSON });
        assert!(!reply.body.contains("Personalissimo"), "{}", reply.body);
    }
    assert!(phone_of(&env.acme, HOT_DESK).await.last_personal.is_none());
    // Il file di configurazione della postazione non ha la riga.
    let cfg = get(&env, &prov(&env.tok, &format!("{HOT_DESK}.cfg"))).await;
    assert_eq!(cfg.status, StatusCode::OK);
    assert!(cfg.body.contains("yealink-interni.xml"), "{}", cfg.body);
    assert!(!cfg.body.contains("yealink-personali.xml"), "{}", cfg.body);
}

/// Un telefono legato a un altro utente non riceve mai i miei contatti.
#[tokio::test]
async fn other_phone_never_gets_my_contacts() {
    let env = env().await;
    directory_on(&env.acme).await;
    consent(&env.acme, &env.pd161, true).await;
    let other = add_user(&env.acme, &env.state, "pd162", &[]).await;
    link(&env.acme, "162", &other).await;
    consent(&env.acme, &other, true).await;
    add_contact(
        &ContactStore::personal(&env.acme, &other),
        "Suo",
        "Contattino",
        "+39 347 9998887",
    )
    .await;
    for name in ["snom-tbook.xml", "snom-dir-personali.xml", "directory.json"] {
        let reply = get(&env, &dir(&env.tok, SNOM, name)).await;
        assert_served(&reply, if name.ends_with(".xml") { XML } else { JSON });
        assert!(!reply.body.contains(SECRET_LAST), "{name}: {}", reply.body);
        assert!(reply.body.contains("Contattino"), "{name}: {}", reply.body);
    }
    for mac in [GRANDSTREAM, FANVIL, HOT_DESK] {
        let reply = get(&env, &dir(&env.tok, mac, "directory.json")).await;
        assert!(!reply.body.contains(SECRET_LAST), "{mac}: {}", reply.body);
        assert!(!reply.body.contains("Contattino"), "{mac}: {}", reply.body);
    }
    let poly = get(&env, &prov(&env.tok, &format!("{POLY}-directory.xml"))).await;
    assert!(!poly.body.contains(SECRET_LAST) && !poly.body.contains("Contattino"));
    let mine = get(&env, &dir(&env.tok, YEALINK, "yealink-personali.xml")).await;
    assert!(mine.body.contains(SECRET_LAST) && !mine.body.contains("Contattino"));
}

/// La scelta personale non cambia il file di configurazione (Ruling 11).
#[tokio::test]
async fn consent_toggle_does_not_change_config() {
    let env = env().await;
    directory_on(&env.acme).await;
    let path = prov(&env.tok, &format!("{YEALINK}.cfg"));
    let before = get(&env, &path).await;
    assert_eq!(before.status, StatusCode::OK);
    assert!(
        before.body.contains("yealink-personali.xml"),
        "{}",
        before.body
    );
    assert!(
        before.body.contains("yealink-rubrica.xml"),
        "{}",
        before.body
    );
    consent(&env.acme, &env.pd161, true).await;
    let after = get(&env, &path).await;
    assert_eq!(
        sha256_hex(before.body.as_bytes()),
        sha256_hex(after.body.as_bytes())
    );
    // Senza legame la riga «I miei contatti» non c'è.
    let snom = get(&env, &prov(&env.tok, &format!("{SNOM}.xml"))).await;
    assert_eq!(snom.status, StatusCode::OK);
    assert!(
        !snom.body.contains("snom-dir-personali.xml"),
        "{}",
        snom.body
    );
    assert!(snom.body.contains("snom-menu.xml"), "{}", snom.body);
    // Con la directory spenta il file non porta alcun URL della directory.
    directory(&env.acme, doc! { "enabled": false }).await;
    let off = get(&env, &path).await;
    assert!(!off.body.contains("/dir/"), "{}", off.body);
}

#[tokio::test]
async fn query_limits() {
    let env = env().await;
    directory_on(&env.acme).await;
    let long = "a".repeat(101);
    let reply = get(
        &env,
        &dir(&env.tok, SNOM, &format!("snom-dir-rubrica.xml?q={long}")),
    )
    .await;
    assert_served(&reply, XML);
    assert!(!reply.body.contains("Bianchi"), "{}", reply.body);
    let hundred = "a".repeat(100);
    assert_served(
        &get(
            &env,
            &dir(&env.tok, SNOM, &format!("snom-dir-rubrica.xml?q={hundred}")),
        )
        .await,
        XML,
    );
    for query in ["page=1000", "page=abc", "page=-1", "list=altro"] {
        assert_negative(
            &get(
                &env,
                &dir(&env.tok, YEALINK, &format!("directory.json?{query}")),
            )
            .await,
        );
    }
    assert_served(
        &get(&env, &dir(&env.tok, YEALINK, "directory.json?page=999")).await,
        JSON,
    );
    // Parametri sconosciuti ignorati.
    assert_served(
        &get(
            &env,
            &dir(&env.tok, YEALINK, "directory.json?pippo=1&list=interni"),
        )
        .await,
        JSON,
    );
    // `q` percent-encoded e grezzo: stesso risultato; il testo non va in
    // `last_directory`.
    let encoded = get(
        &env,
        &dir(&env.tok, SNOM, "snom-dir-rubrica.xml?q=Studio%20Bianchi"),
    )
    .await;
    let plus = get(
        &env,
        &dir(&env.tok, SNOM, "snom-dir-rubrica.xml?q=Studio+Bianchi"),
    )
    .await;
    let raw = get(&env, &dir(&env.tok, SNOM, "snom-dir-rubrica.xml?q=bianchi")).await;
    for reply in [&encoded, &plus, &raw] {
        assert_served(reply, XML);
        assert!(reply.body.contains("Studio Bianchi"), "{}", reply.body);
        assert!(!reply.body.contains("Parigi"), "{}", reply.body);
    }
    let last = phone_of(&env.acme, SNOM).await.last_directory.unwrap();
    assert!(last.search);
    let stored = format!("{last:?}");
    assert!(!stored.contains("Bianchi"), "{stored}");
    assert_no_events(&env.state).await;
}

/// Tetto delle costruzioni contemporanee: 503 con `Retry-After: 5`, senza
/// evento.
#[tokio::test]
async fn build_semaphore_503() {
    let env = env().await;
    directory_on(&env.acme).await;
    let held = env
        .state
        .provisioning
        .directory_builds
        .clone()
        .acquire_many_owned(8)
        .await
        .unwrap();
    let started = Instant::now();
    let reply = get(&env, &dir(&env.tok, YEALINK, "yealink-interni.xml")).await;
    assert_eq!(reply.status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(reply.headers[header::RETRY_AFTER], "5");
    assert!(reply.body.is_empty());
    assert!(
        started.elapsed() >= Duration::from_millis(2900),
        "{:?}",
        started.elapsed()
    );
    drop(held);
    assert_served(
        &get(&env, &dir(&env.tok, YEALINK, "yealink-interni.xml")).await,
        XML,
    );
    assert_no_events(&env.state).await;
}

/// 120 richieste al minuto per telefono, poi 429 senza evento; gli altri
/// telefoni non sono toccati.
#[tokio::test]
async fn per_phone_bucket_429() {
    let env = env().await;
    directory_on(&env.acme).await;
    let mac = Mac::parse(YEALINK).unwrap();
    {
        let now = Instant::now();
        let mut bucket = env.state.provisioning.directory_bucket.lock().unwrap();
        for _ in 0..120 {
            bucket.check("acme", &mac, now).unwrap();
        }
    }
    let reply = get(&env, &dir(&env.tok, YEALINK, "yealink-interni.xml")).await;
    assert_eq!(reply.status, StatusCode::TOO_MANY_REQUESTS);
    assert!(reply.headers.get(header::RETRY_AFTER).is_some());
    assert!(reply.body.is_empty());
    assert_served(
        &get(&env, &dir(&env.tok, SNOM, "snom-tbook.xml")).await,
        XML,
    );
    assert_no_events(&env.state).await;
    // Il 429 non conta come scaricamento.
    assert!(phone_of(&env.acme, YEALINK).await.last_directory.is_none());
}

/// `count` contatti della rubrica condivisa scritti in blocco.
async fn bulk_shared(db: &Database, count: usize, surname: &str) {
    let now = DateTime::now();
    let documents: Vec<Contact> = (0..count)
        .map(|i| {
            let fields = fields(
                &format!("Nome{i:05}"),
                surname,
                &[(NumberType::Ufficio, &format!("02 {:07}", 1_000_000 + i))],
            );
            Contact {
                id: mongodb::bson::oid::ObjectId::new(),
                first_name: fields.first_name.clone(),
                last_name: fields.last_name.clone(),
                company: String::new(),
                email: String::new(),
                notes: String::new(),
                numbers: stored_numbers(&fields.numbers, COUNTRY),
                sort_key: sort_key(&fields),
                search: search_text(&fields),
                created_at: now,
                updated_at: now,
                updated_by: "admin".into(),
            }
        })
        .collect();
    for block in documents.chunks(5000) {
        db.collection::<Contact>(CONTACTS_COLLECTION)
            .insert_many(block)
            .await
            .unwrap();
    }
}

/// Richiesta HTTP intera sotto 300 ms con 20 000 contatti (spec §9.5).
#[tokio::test]
async fn twenty_thousand_contacts_under_300_ms() {
    let env = env().await;
    directory_on(&env.acme).await;
    bulk_shared(&env.acme, 20_000, "Massa").await;
    let path = dir(&env.tok, YEALINK, "yealink-rubrica.xml");
    // Un giro a vuoto per le connessioni del pool.
    assert_served(
        &get(&env, &dir(&env.tok, YEALINK, "yealink-interni.xml")).await,
        XML,
    );
    forget_directory(&env.acme, YEALINK).await;
    let started = Instant::now();
    let reply = get(&env, &path).await;
    let elapsed = started.elapsed();
    assert_served(&reply, XML);
    assert_eq!(reply.body.matches("<DirectoryEntry>").count(), 1000);
    assert!(elapsed < Duration::from_millis(300), "{elapsed:?}");
    let last = phone_of(&env.acme, YEALINK).await.last_directory.unwrap();
    assert!(last.truncated);
    assert_eq!(last.entries, 1000);
    let started = Instant::now();
    let search = get(
        &env,
        &dir(&env.tok, SNOM, "snom-dir-rubrica.xml?q=Nome19999"),
    )
    .await;
    assert_served(&search, XML);
    assert!(search.body.contains("Nome19999"), "{}", search.body);
    assert!(
        started.elapsed() < Duration::from_millis(300),
        "{:?}",
        started.elapsed()
    );
}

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

/// Sottoscrittore globale del binario (vedi `provisioning_http.rs`).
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

/// Mai `q`, nomi, numeri o token nel log (spec §17).
#[tokio::test]
async fn logs_carry_no_query_names_or_token() {
    let capture = capture();
    let env = env().await;
    directory_on(&env.acme).await;
    consent(&env.acme, &env.pd161, true).await;
    for path in [
        dir(&env.tok, SNOM, "snom-dir-rubrica.xml?q=Cercatissimo"),
        dir(
            &env.tok,
            YEALINK,
            "directory.json?q=Cercatissimo&list=tutte",
        ),
        dir(&env.tok, YEALINK, "yealink-personali.xml"),
        dir(&env.tok, YEALINK, "directory.json?page=1000&q=Cercatissimo"),
        dir(&env.tok, "001122334455", "directory.json?q=Cercatissimo"),
        prov(&env.tok, &format!("{POLY}-directory.xml")),
    ] {
        get(&env, &path).await;
    }
    allow_plain(&env);
    plain(
        &env,
        &dir(&env.tok, YEALINK, "yealink-personali.xml?q=Cercatissimo"),
    )
    .await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    let text = String::from_utf8(capture.0.lock().unwrap().clone()).unwrap();
    for leak in [
        env.tok.as_str(),
        "Cercatissimo",
        SECRET_FIRST,
        SECRET_LAST,
        SECRET_DIAL,
        "Studio",
        "027654321",
    ] {
        assert!(!text.contains(leak), "{leak} nel log:\n{text}");
    }
    assert!(text.contains("/_prov/***/dir/"), "{text}");
}

/// Il dettaglio del telefono mostra `last_directory`, mai `last_personal`
/// (Ruling 18); l'elenco ha `last_directory_at`.
#[tokio::test]
async fn phone_detail_has_no_personal_fields() {
    let env = env().await;
    directory_on(&env.acme).await;
    consent(&env.acme, &env.pd161, true).await;
    assert_served(
        &get(&env, &dir(&env.tok, YEALINK, "yealink-personali.xml")).await,
        XML,
    );
    assert!(phone_of(&env.acme, YEALINK).await.last_personal.is_some());
    let admin = add_user(
        &env.acme,
        &env.state,
        "admin",
        &[(Module::Phones, Level::Scrittura)],
    )
    .await;
    let cookie = login(&env, &env.acme, &admin).await;
    let router = phones_router(&env);
    let detail = rest(
        &router,
        "GET",
        &format!("/acme/phones/{YEALINK}"),
        &cookie,
        None,
    )
    .await;
    assert_eq!(detail.status, StatusCode::OK, "{}", detail.body);
    for leak in [
        "last_personal",
        env.pd161.as_str(),
        SECRET_LAST,
        SECRET_DIAL,
        env.tok.as_str(),
    ] {
        assert!(!detail.body.contains(leak), "{leak}: {}", detail.body);
    }
    let value = detail.json();
    assert_eq!(value["last_directory"]["format"], "yealink");
    assert_eq!(value["last_directory"]["scheme"], "https");
    assert_eq!(value["last_directory"]["entries"], 0);
    assert!(value["last_directory"]["at"].is_string());
    let formats = value["directory"]["formats"].as_array().unwrap();
    let urls: Vec<&str> = formats.iter().map(|f| f["url"].as_str().unwrap()).collect();
    assert!(
        urls.contains(
            &format!("https://pbx.example.it/_prov/<token>/dir/{YEALINK}/yealink-personali.xml")
                .as_str()
        ),
        "{urls:?}"
    );
    assert!(
        urls.contains(
            &format!("https://pbx.example.it/_prov/<token>/dir/{YEALINK}/directory.json").as_str()
        ),
        "{urls:?}"
    );
    let list = rest(&router, "GET", "/acme/phones", &cookie, None).await;
    assert_eq!(list.status, StatusCode::OK);
    assert!(!list.body.contains("last_personal"), "{}", list.body);
    let rows = list.json();
    let row = rows
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["mac"] == "80:5e:c0:aa:16:01")
        .unwrap();
    assert!(row["last_directory_at"].is_string(), "{row}");
    // Fanvil: l'URL unito c'è anche se il file di configurazione non lo ha.
    let fanvil = rest(
        &router,
        "GET",
        &format!("/acme/phones/{FANVIL}"),
        &cookie,
        None,
    )
    .await;
    assert!(fanvil.body.contains("/fanvil.xml"), "{}", fanvil.body);
    // Directory spenta: nessun formato.
    directory(&env.acme, doc! { "enabled": false }).await;
    let off = rest(
        &router,
        "GET",
        &format!("/acme/phones/{YEALINK}"),
        &cookie,
        None,
    )
    .await;
    assert!(off.json()["directory"].is_null(), "{}", off.body);
}

#[tokio::test]
async fn rubrica_tagliata_and_mai_scaricata_warnings() {
    let env = env().await;
    directory(&env.acme, doc! { "enabled": true, "max_entries": 50, "updated_at": DateTime::from_millis(DateTime::now().timestamp_millis() - 60_000) }).await;
    bulk_shared(&env.acme, 60, "Tagli").await;
    assert_served(
        &get(&env, &dir(&env.tok, YEALINK, "yealink-rubrica.xml")).await,
        XML,
    );
    let admin = add_user(
        &env.acme,
        &env.state,
        "admin",
        &[(Module::Phones, Level::Lettura)],
    )
    .await;
    let cookie = login(&env, &env.acme, &admin).await;
    let router = phones_router(&env);
    let detail = rest(
        &router,
        "GET",
        &format!("/acme/phones/{YEALINK}"),
        &cookie,
        None,
    )
    .await;
    let warnings = detail.json()["warnings"].clone();
    assert!(
        warnings
            .as_array()
            .unwrap()
            .contains(&json!("rubrica_tagliata")),
        "{warnings}"
    );
    assert!(
        !warnings
            .as_array()
            .unwrap()
            .contains(&json!("rubrica_mai_scaricata")),
        "{warnings}"
    );
    // Configurazione scaricata dopo l'accensione, directory mai.
    record_fetch(
        &env.acme,
        &Mac::parse(SNOM).unwrap(),
        &LastFetch {
            at: DateTime::now(),
            ip: IP.into(),
            file: format!("{SNOM}.xml"),
            user_agent: String::new(),
            scheme: FetchScheme::Https,
        },
    )
    .await
    .unwrap();
    let snom = rest(
        &router,
        "GET",
        &format!("/acme/phones/{SNOM}"),
        &cookie,
        None,
    )
    .await;
    let warnings = snom.json()["warnings"].clone();
    assert!(
        warnings
            .as_array()
            .unwrap()
            .contains(&json!("rubrica_mai_scaricata")),
        "{warnings}"
    );
    assert!(
        !warnings
            .as_array()
            .unwrap()
            .contains(&json!("rubrica_tagliata")),
        "{warnings}"
    );
    // Directory spenta: nessuno dei due.
    directory(&env.acme, doc! { "enabled": false }).await;
    for mac in [YEALINK, SNOM] {
        let body = rest(
            &router,
            "GET",
            &format!("/acme/phones/{mac}"),
            &cookie,
            None,
        )
        .await
        .body;
        assert!(!body.contains("rubrica_"), "{body}");
    }
}

#[tokio::test]
async fn settings_rest_permissions_and_audit() {
    let env = env().await;
    let router = phones_router(&env);
    let reader = add_user(
        &env.acme,
        &env.state,
        "lettore",
        &[(Module::Phones, Level::Lettura)],
    )
    .await;
    let reader = login(&env, &env.acme, &reader).await;
    let writer_id = add_user(
        &env.acme,
        &env.state,
        "scrittore",
        &[(Module::Phones, Level::Scrittura)],
    )
    .await;
    let writer = login(&env, &env.acme, &writer_id).await;
    let nobody = add_user(
        &env.acme,
        &env.state,
        "nessuno",
        &[(Module::Contacts, Level::Lettura)],
    )
    .await;
    let nobody = login(&env, &env.acme, &nobody).await;

    let read = rest(
        &router,
        "GET",
        "/acme/provisioning/directory",
        &reader,
        None,
    )
    .await;
    assert_eq!(read.status, StatusCode::OK, "{}", read.body);
    let value = read.json();
    assert_eq!(value["enabled"], false);
    assert_eq!(value["extensions"], true);
    assert_eq!(value["max_entries"], 1000);
    assert_eq!(value["refresh_min"], 60);
    assert_eq!(value["outside_prefix"], "");
    let example = value["json_url_example"].as_str().unwrap();
    assert!(example.contains("/_prov/<token>/dir/"), "{example}");
    assert!(!read.body.contains(&env.tok));
    let full = rest(
        &router,
        "GET",
        "/acme/provisioning/directory",
        &writer,
        None,
    )
    .await;
    assert!(
        full.json()["json_url_example"]
            .as_str()
            .unwrap()
            .contains(&env.tok)
    );
    assert_eq!(
        rest(
            &router,
            "GET",
            "/acme/provisioning/directory",
            &nobody,
            None
        )
        .await
        .status,
        StatusCode::FORBIDDEN
    );

    let body = json!({
        "enabled": true, "extensions": true, "shared": false, "personal": true,
        "max_entries": 200, "refresh_min": 30, "outside_prefix": "0",
    });
    assert_eq!(
        rest(
            &router,
            "PUT",
            "/acme/provisioning/directory",
            &reader,
            Some(body.clone())
        )
        .await
        .status,
        StatusCode::FORBIDDEN
    );
    let none = json!({
        "enabled": true, "extensions": false, "shared": false, "personal": false,
        "max_entries": 200, "refresh_min": 30, "outside_prefix": "",
    });
    let refused = rest(
        &router,
        "PUT",
        "/acme/provisioning/directory",
        &writer,
        Some(none),
    )
    .await;
    assert_eq!(
        refused.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{}",
        refused.body
    );
    assert_eq!(refused.json()["field"], "enabled");
    let bad = json!({ "enabled": true, "max_entries": 10 });
    let refused = rest(
        &router,
        "PUT",
        "/acme/provisioning/directory",
        &writer,
        Some(bad),
    )
    .await;
    assert_eq!(refused.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(refused.json()["field"], "max_entries");
    let saved = rest(
        &router,
        "PUT",
        "/acme/provisioning/directory",
        &writer,
        Some(body),
    )
    .await;
    assert_eq!(saved.status, StatusCode::OK, "{}", saved.body);
    assert_eq!(saved.json()["enabled"], true);
    assert_eq!(saved.json()["shared"], false);
    assert_eq!(saved.json()["outside_prefix"], "0");
    let entries = audit::list(&env.acme).await.unwrap();
    let entry = entries
        .iter()
        .find(|e| e.action == "provisioning.directory.set")
        .unwrap();
    assert_eq!(entry.user, writer_id);
    assert!(entry.subject.starts_with("attiva"), "{}", entry.subject);
    assert!(entry.subject.contains("shared"), "{}", entry.subject);
    // Le impostazioni valgono subito per la rotta.
    assert_negative(&get(&env, &dir(&env.tok, YEALINK, "yealink-rubrica.xml")).await);
    let interni = get(&env, &dir(&env.tok, YEALINK, "yealink-interni.xml")).await;
    assert_served(&interni, XML);
}

/// `GET /api/v1/me/settings`: la scelta e l'ultimo scaricamento dei propri
/// contatti, solo per sé; `PATCH /api/v1/me/settings` con `phone_directory`.
#[tokio::test]
async fn me_reports_phone_directory_last_only_for_self() {
    let env = env().await;
    directory_on(&env.acme).await;
    let router = me_router(&env);
    let me = login_v1(&env, &env.pd161).await;
    let other = add_user(&env.acme, &env.state, "altro", &[]).await;
    let other = login_v1(&env, &other).await;

    let before = rest(&router, "GET", "/api/v1/me/settings", &me, None).await;
    assert_eq!(before.status, StatusCode::OK, "{}", before.body);
    assert!(
        before.json()["phone_directory_last"].is_null(),
        "{}",
        before.body
    );
    let patch = rest(
        &router,
        "PATCH",
        "/api/v1/me/settings",
        &me,
        Some(json!({"phone_directory": true})),
    )
    .await;
    assert_eq!(patch.status, StatusCode::OK, "{}", patch.body);
    assert_eq!(patch.json()["phone_directory"], true);
    assert_served(
        &get(&env, &dir(&env.tok, YEALINK, "yealink-personali.xml")).await,
        XML,
    );

    let after = rest(&router, "GET", "/api/v1/me/settings", &me, None)
        .await
        .json();
    assert_eq!(after["phone_directory"], true);
    assert_eq!(after["phone_directory_last"]["ip"], IP);
    assert!(after["phone_directory_last"]["at"].is_string(), "{after}");
    assert!(
        after["phone_directory_last"].get("user_id").is_none(),
        "{after}"
    );
    let theirs = rest(&router, "GET", "/api/v1/me/settings", &other, None).await;
    assert!(
        theirs.json()["phone_directory_last"].is_null(),
        "{}",
        theirs.body
    );
    let entries = audit::list(&env.acme).await.unwrap();
    assert!(
        entries
            .iter()
            .any(|e| e.action == "personal_settings.update"
                && e.subject.contains("phone_directory: sì")),
        "{:?}",
        entries.iter().map(|e| &e.subject).collect::<Vec<_>>()
    );
}

/// Step 4b: un campo assente in `PATCH /api/v1/me/settings` resta com'è.
#[tokio::test]
async fn me_settings_absent_field_is_kept() {
    let env = env().await;
    let router = me_router(&env);
    let me = login_v1(&env, &env.pd161).await;
    rest(
        &router,
        "PATCH",
        "/api/v1/me/settings",
        &me,
        Some(json!({"phone_directory": true})),
    )
    .await;
    let patch = rest(
        &router,
        "PATCH",
        "/api/v1/me/settings",
        &me,
        Some(json!({"caller_name": false})),
    )
    .await;
    assert_eq!(patch.status, StatusCode::OK, "{}", patch.body);
    let choices = |body: Value| (body["caller_name"].clone(), body["phone_directory"].clone());
    assert_eq!(choices(patch.json()), (json!(false), json!(true)));
    let settings = rest(&router, "GET", "/api/v1/me/settings", &me, None)
        .await
        .json();
    assert_eq!(choices(settings), (json!(false), json!(true)));
    let patch = rest(
        &router,
        "PATCH",
        "/api/v1/me/settings",
        &me,
        Some(json!({"phone_directory": false})),
    )
    .await;
    assert_eq!(choices(patch.json()), (json!(false), json!(false)));
}

#[tokio::test]
async fn tenant_isolation_of_directory() {
    let env = env().await;
    directory_on(&env.acme).await;
    let beta_tok = peek_settings(&env.beta).await.unwrap().unwrap().token;
    // Il telefono di beta con il token di acme: sconosciuto ad acme.
    assert_negative(&get(&env, &dir(&env.tok, "805ec0bb0200", "directory.json")).await);
    // beta ha la directory spenta.
    assert_negative(&get(&env, &dir(&beta_tok, "805ec0bb0200", "directory.json")).await);
    directory_on(&env.beta).await;
    // Un telefono di acme con il token di beta: sconosciuto a beta.
    assert_negative(&get(&env, &dir(&beta_tok, YEALINK, "directory.json")).await);
    let reply = get(&env, &dir(&beta_tok, "805ec0bb0200", "directory.json")).await;
    assert_served(&reply, JSON);
    assert!(reply.body.contains("Bruno Beta"), "{}", reply.body);
    assert!(!reply.body.contains("Paolo Diretti") && !reply.body.contains("Bianchi"));
    let beta_unknown = list_unknown(&env.beta).await.unwrap();
    assert_eq!(beta_unknown.len(), 1);
    assert_eq!(beta_unknown[0].mac.as_str(), YEALINK);
}

/// Template personalizzati (spec §12.4): con la directory accesa il profilo
/// d'esempio della validazione ha gli URL della directory, e «Aggiunte» con
/// `{{ directory.json_url }}` si salva; spenta, `directory` è `none`.
#[tokio::test]
async fn template_validation_sees_directory_variables() {
    let env = env().await;
    let router = phones_router(&env);
    let writer = add_user(
        &env.acme,
        &env.state,
        "scrittore",
        &[(Module::Phones, Level::Scrittura)],
    )
    .await;
    let writer = login(&env, &env.acme, &writer).await;
    let body = json!({
        "mode": "extra",
        "source": "# yggdrasil\nyggdrasil.dir = {{ directory.json_url }}\n",
    });

    directory_on(&env.acme).await;
    let saved = rest(
        &router,
        "PUT",
        "/acme/phone-files/yealink/T54W",
        &writer,
        Some(body.clone()),
    )
    .await;
    assert_eq!(saved.status, StatusCode::OK, "{}", saved.body);

    directory(&env.acme, doc! { "enabled": false }).await;
    let off = json!({
        "mode": "extra",
        "source": "{% if directory is none %}# yggdrasil spenta{% endif %}\n",
    });
    let saved = rest(
        &router,
        "PUT",
        "/acme/phone-files/yealink/T54W",
        &writer,
        Some(off),
    )
    .await;
    assert_eq!(saved.status, StatusCode::OK, "{}", saved.body);
}
