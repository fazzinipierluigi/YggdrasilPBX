//! Pannello di parcheggio, paging e filtro segretaria (Fase 2, pezzo 4,
//! Task 12): pagine con il permesso del modulo, slot dal vivo con il
//! chiamante censurato, filtro nella pagina dell'interno con salvataggio e
//! stato attivo. Asterisk è un finto in memoria dietro `AstDb`; MongoDB è
//! reale.

use crate::common;

use axum::http::{StatusCode, header};
use axum::response::IntoResponse;
use axum_extra::extract::cookie::{Cookie, SignedCookieJar};
use mongodb::bson::DateTime;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use tower::ServiceExt;
use yggdrasil_acl::{GrantEntry, Level, Module, Role, assign_roles};
use yggdrasil_auth::session::{TENANT_SESSIONS_COLLECTION, create_session};
use yggdrasil_db::{TenantDocument, TenantSlug, TenantStatus};
use yggdrasil_server::auth::SESSION_COOKIE_NAME;
use yggdrasil_server::services::astdb::{AstDb, AstDbFuture, HotDesk};
use yggdrasil_server::services::extensions::{NewExtension, create_extension};
use yggdrasil_server::services::{paging, parking, secretary};
use yggdrasil_server::{AppState, TenantContext, ui};
use yggdrasil_telephony::parking::{ParkState, ParkedCall, claim_slot};

/// AstDB in memoria.
#[derive(Default)]
struct Memory {
    db: Mutex<BTreeMap<String, String>>,
}

impl Memory {
    fn value(&self, key: &str) -> Option<String> {
        self.db.lock().unwrap().get(key).cloned()
    }
}

impl AstDb for Memory {
    fn get<'a>(&'a self, family: &'a str, key: &'a str) -> AstDbFuture<'a, Option<String>> {
        Box::pin(async move { Ok(self.value(&format!("{family}/{key}"))) })
    }

    fn put<'a>(&'a self, family: &'a str, key: &'a str, value: &'a str) -> AstDbFuture<'a, ()> {
        Box::pin(async move {
            self.db
                .lock()
                .unwrap()
                .insert(format!("{family}/{key}"), value.to_string());
            Ok(())
        })
    }

    fn del<'a>(&'a self, family: &'a str, key: &'a str) -> AstDbFuture<'a, bool> {
        Box::pin(async move {
            Ok(self
                .db
                .lock()
                .unwrap()
                .remove(&format!("{family}/{key}"))
                .is_some())
        })
    }

    fn del_if<'a>(
        &'a self,
        family: &'a str,
        key: &'a str,
        expected: &'a str,
    ) -> AstDbFuture<'a, bool> {
        Box::pin(async move {
            let full = format!("{family}/{key}");
            let mut db = self.db.lock().unwrap();
            if db.get(&full).map(String::as_str) == Some(expected) {
                db.remove(&full);
                return Ok(true);
            }
            Ok(false)
        })
    }

    fn tree<'a>(&'a self, family: &'a str) -> AstDbFuture<'a, Vec<(String, String)>> {
        Box::pin(async move {
            let prefix = format!("{family}/");
            Ok(self
                .db
                .lock()
                .unwrap()
                .iter()
                .filter_map(|(key, value)| {
                    let key = key.strip_prefix(&prefix)?;
                    (!key.contains('/')).then(|| (key.to_string(), value.clone()))
                })
                .collect())
        })
    }
}

struct Fixture {
    _mongo: common::TestMongo,
    _dir: tempfile::TempDir,
    state: AppState,
    astdb: Arc<Memory>,
    /// Tiene aperto il canale delle chiamate attive.
    _calls: tokio::sync::watch::Sender<yggdrasil_ari::ActiveCalls>,
}

/// Tenant `acme` con gli interni 100-103.
async fn fixture() -> Fixture {
    let mongo = common::start().await;
    let ctx = yggdrasil_db::MongoContext::connect(&mongo.uri)
        .await
        .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let astdb = Arc::new(Memory::default());
    let backend: Arc<dyn AstDb> = astdb.clone();
    let (calls_tx, calls_rx) = tokio::sync::watch::channel(yggdrasil_ari::ActiveCalls::Unavailable);
    let state = AppState {
        contacts_lookup: Default::default(),
        mongo: Arc::new(ctx),
        key: common::test_cookie_key(),
        shutdown: tokio_util::sync::CancellationToken::new(),
        asterisk_reload: Arc::new(tokio::sync::Notify::new()),
        asterisk_status: yggdrasil_asterisk_supervisor::status_channel().1,
        active_calls: calls_rx,
        ari: None,
        hotdesk: HotDesk::new(Some(backend)),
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
    state
        .mongo
        .control()
        .collection::<TenantDocument>("tenants")
        .insert_one(TenantDocument {
            slug: "acme".to_string(),
            display_name: "acme".to_string(),
            status: TenantStatus::Active,
            created_at: DateTime::now(),
        })
        .await
        .unwrap();
    let db = state.mongo.tenant(&TenantSlug::parse("acme").unwrap());
    yggdrasil_db::apply_pending(&db, &yggdrasil_telephony::TELEPHONY_MIGRATIONS)
        .await
        .unwrap();
    let fixture = Fixture {
        _mongo: mongo,
        _dir: dir,
        state,
        astdb,
        _calls: calls_tx,
    };
    for number in ["100", "101", "102", "103"] {
        create_extension(
            &fixture.state,
            &tenant(&fixture.state),
            NewExtension {
                number: number.to_string(),
                display_name: format!("Interno {number}"),
                outbound_caller_id: None,
            },
        )
        .await
        .unwrap();
    }
    fixture
}

fn tenant(state: &AppState) -> TenantContext {
    let slug = TenantSlug::parse("acme").unwrap();
    let db = state.mongo.tenant(&slug);
    TenantContext { slug, db }
}

/// Utente di `acme` con le sole grant indicate; il cookie della sessione.
async fn user_with(state: &AppState, username: &str, grants: &[(Module, Level)]) -> String {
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
                .iter()
                .map(|(module, level)| GrantEntry {
                    module: *module,
                    level: *level,
                })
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
    let response = SignedCookieJar::new(state.key.clone())
        .add(Cookie::new(SESSION_COOKIE_NAME, session.token))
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
            .header(header::HOST, "pbx.example.it:8443")
            .body(axum::body::Body::from(body.to_string()))
            .unwrap(),
    )
    .await
}

fn encode(value: &str) -> String {
    value
        .bytes()
        .map(|byte| match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' => {
                (byte as char).to_string()
            }
            _ => format!("%{byte:02X}"),
        })
        .collect()
}

/// Pagina di modifica cablata: titolo, "Annulla" verso l'elenco e "Salva"
/// che invia il modulo `form`.
fn assert_edit_page(html: &str, title: &str, form: &str, list: &str) {
    assert!(html.contains(&format!(">{title}</h1>")), "{title}: {html}");
    let header = &html[html
        .find("data-name=\"EditPageHeader\"")
        .expect("EditPageHeader")..];
    assert!(
        header.contains(&format!("href=\"{list}\" rel=\"external\"")),
        "{header}"
    );
    assert!(header.contains(">Annulla<"), "{header}");
    assert!(
        header.contains(&format!("type=\"submit\" form=\"{form}\"")),
        "{header}"
    );
    assert!(
        html.contains(&format!("id=\"{form}\"")),
        "modulo {form}: {html}"
    );
}

fn error_of(reply: &Reply) -> (Option<String>, String) {
    let value = reply.json();
    (
        value["field"].as_str().map(str::to_string),
        value["message"].as_str().unwrap_or_default().to_string(),
    )
}

/// Lotto `principale` (700, slot 701-703) e gruppo `tutti` (790: 100, 101).
async fn add_lot_and_group(state: &AppState) {
    let context = tenant(state);
    let lot = serde_json::from_value(serde_json::json!({
        "number": "700",
        "first_slot": 701,
        "slot_count": 3,
        "fallback": { "kind": "extension", "number": "100" },
    }))
    .unwrap();
    parking::create(state, &context, "principale", lot)
        .await
        .unwrap();
    let group = serde_json::from_value(serde_json::json!({
        "number": "790",
        "members": ["100", "101"],
    }))
    .unwrap();
    paging::create(state, &context, "tutti", group)
        .await
        .unwrap();
}

fn parked(slot: u32, state: ParkState, caller: &str, parked_by: Option<&str>) -> ParkedCall {
    let now = DateTime::now().timestamp_millis();
    ParkedCall {
        lot: "principale".to_string(),
        slot,
        channel: format!("PJSIP/ch-{slot}"),
        state,
        parked_by: parked_by.map(str::to_string),
        caller: caller.to_string(),
        parked_at: DateTime::from_millis(now - 10_000),
        deadline: DateTime::from_millis(now + 60_000),
        bridge: None,
    }
}

const READERS: [(Module, Level); 2] = [
    (Module::Parking, Level::Elenco),
    (Module::Paging, Level::Elenco),
];
const WRITERS: [(Module, Level); 3] = [
    (Module::Parking, Level::Scrittura),
    (Module::Paging, Level::Scrittura),
    (Module::Extensions, Level::Elenco),
];

#[tokio::test]
async fn pages_render_for_allowed_roles() {
    let fixture = fixture().await;
    let router = ui::router(fixture.state.clone());
    add_lot_and_group(&fixture.state).await;
    let reader = user_with(&fixture.state, "lettore", &READERS).await;
    let list = page(&router, "/acme/admin/parking", &reader).await;
    assert_eq!(list.status, StatusCode::OK, "{}", list.body);
    for expected in [
        "href=\"/acme/admin/parking\"",
        "href=\"/acme/admin/paging\"",
        ">Telefonia<",
        ">Parcheggio</h1>",
        "data-name=\"ListGrid\"",
        "principale",
        "701-703",
    ] {
        assert!(list.body.contains(expected), "{expected}: {}", list.body);
    }
    assert!(
        !list.body.contains("Nuovo lotto"),
        "senza Scrittura nessun pulsante: {}",
        list.body
    );
    let groups = page(&router, "/acme/admin/paging", &reader).await;
    assert_eq!(groups.status, StatusCode::OK, "{}", groups.body);
    assert!(groups.body.contains(">Paging</h1>"), "{}", groups.body);
    assert!(groups.body.contains("tutti"), "{}", groups.body);
    // Il dettaglio in sola lettura.
    let detail = page(&router, "/acme/admin/parking/principale", &reader).await;
    assert_eq!(detail.status, StatusCode::OK, "{}", detail.body);
    assert!(!detail.body.contains("data-name=\"EditPageHeader\""));
    assert!(detail.body.contains("data-name=\"ParkingSlots\""));

    let writer = user_with(&fixture.state, "scrittore", &WRITERS).await;
    let new_lot = page(&router, "/acme/admin/parking/new", &writer).await;
    assert_eq!(new_lot.status, StatusCode::OK, "{}", new_lot.body);
    assert_edit_page(
        &new_lot.body,
        "Nuovo lotto di parcheggio",
        "parking-form",
        "/acme/admin/parking",
    );
    // I valori predefiniti del dominio nel modulo: 120 s di timeout, 10
    // slot, ritorno a chi ha parcheggiato.
    for expected in [
        "&quot;slot_count&quot;:10,",
        "&quot;timeout_s&quot;:120,",
        "&quot;return_to_parker&quot;:true",
    ] {
        assert!(
            new_lot.body.contains(expected),
            "{expected}: {}",
            new_lot.body
        );
    }
    let lot = page(&router, "/acme/admin/parking/principale", &writer).await;
    assert_eq!(lot.status, StatusCode::OK, "{}", lot.body);
    assert_edit_page(
        &lot.body,
        "Modifica lotto principale",
        "parking-form",
        "/acme/admin/parking",
    );
    // Il numero da assegnare ai tasti BLF di ogni slot.
    let slots = &lot.body[lot.body.find("data-name=\"ParkingSlots\"").expect("slot")..];
    assert!(slots.contains("Tasto BLF"), "{slots}");
    for slot in ["701", "702", "703"] {
        assert!(slots.contains(&format!(">{slot}<")), "{slot}: {slots}");
    }
    let new_group = page(&router, "/acme/admin/paging/new", &writer).await;
    assert_eq!(new_group.status, StatusCode::OK, "{}", new_group.body);
    assert_edit_page(
        &new_group.body,
        "Nuovo gruppo di paging",
        "page-group-form",
        "/acme/admin/paging",
    );
    for expected in [
        "&quot;max_seconds&quot;:120,",
        "&quot;mode&quot;:&quot;one_way&quot;",
        "&quot;skip_busy&quot;:true",
    ] {
        assert!(
            new_group.body.contains(expected),
            "{expected}: {}",
            new_group.body
        );
    }
    let group = page(&router, "/acme/admin/paging/tutti", &writer).await;
    assert_eq!(group.status, StatusCode::OK, "{}", group.body);
    assert_edit_page(
        &group.body,
        "Modifica gruppo di paging tutti",
        "page-group-form",
        "/acme/admin/paging",
    );
    assert!(group.body.contains("data-name=\"MembersPicker\""));
}

#[tokio::test]
async fn pages_forbidden_without_module() {
    let fixture = fixture().await;
    let router = ui::router(fixture.state.clone());
    add_lot_and_group(&fixture.state).await;
    let other = user_with(
        &fixture.state,
        "altro",
        &[(Module::Extensions, Level::Scrittura)],
    )
    .await;
    let extensions = page(&router, "/acme/admin/extensions", &other).await;
    assert_eq!(extensions.status, StatusCode::OK);
    assert!(!extensions.body.contains("href=\"/acme/admin/parking\""));
    assert!(!extensions.body.contains("href=\"/acme/admin/paging\""));
    for uri in [
        "/acme/admin/parking",
        "/acme/admin/parking/principale",
        "/acme/admin/paging",
        "/acme/admin/paging/tutti",
    ] {
        let reply = page(&router, uri, &other).await;
        assert_eq!(reply.status, StatusCode::FORBIDDEN, "{uri}");
    }
    for (function, body) in [
        ("parking_lots_list", "tenant=acme"),
        ("parking_live", "tenant=acme&name=principale"),
        ("page_groups_list", "tenant=acme"),
    ] {
        let reply = call(&router, function, body, &other).await;
        assert_eq!(reply.status, StatusCode::FORBIDDEN, "{function}");
    }
    // `Elenco` legge ma non crea né scrive.
    let reader = user_with(&fixture.state, "lettore", &READERS).await;
    for uri in ["/acme/admin/parking/new", "/acme/admin/paging/new"] {
        let reply = page(&router, uri, &reader).await;
        assert_eq!(reply.status, StatusCode::FORBIDDEN, "{uri}");
    }
    for (function, body) in [
        ("parking_lot_delete", "tenant=acme&name=principale"),
        ("page_group_delete", "tenant=acme&name=tutti"),
    ] {
        let reply = call(&router, function, body, &reader).await;
        assert_eq!(reply.status, StatusCode::FORBIDDEN, "{function}");
    }
}

fn lot_form(slot_count: u32, timeout_s: u32) -> String {
    serde_json::json!({
        "name": "principale", "number": "700", "first_slot": 701,
        "slot_count": slot_count, "timeout_s": timeout_s, "return_to_parker": true,
        "on_timeout": { "kind": "hangup", "number": "" },
        "fallback": { "kind": "extension", "number": "100" },
        "music_class": "", "announce_slot": true
    })
    .to_string()
}

#[tokio::test]
async fn lot_save_refuses_ranges_and_busy_slots() {
    let fixture = fixture().await;
    let router = ui::router(fixture.state.clone());
    add_lot_and_group(&fixture.state).await;
    let writer = user_with(&fixture.state, "scrittore", &WRITERS).await;
    let save = |payload: String| {
        let (router, writer) = (router.clone(), writer.clone());
        async move {
            call(
                &router,
                "parking_lot_save",
                &format!("tenant=acme&creating=false&payload={}", encode(&payload)),
                &writer,
            )
            .await
        }
    };
    for (payload, field) in [
        (lot_form(0, 120), "slot_count"),
        (lot_form(101, 120), "slot_count"),
        (lot_form(3, 9), "timeout_s"),
        (lot_form(3, 3601), "timeout_s"),
    ] {
        let reply = save(payload).await;
        assert_eq!(reply.status, StatusCode::BAD_REQUEST, "{}", reply.body);
        assert_eq!(error_of(&reply).0.as_deref(), Some(field), "{}", reply.body);
    }
    // Un lotto ridotto con una chiamata sullo slot tolto: rifiutato con lo slot.
    claim_slot(
        &tenant(&fixture.state).db,
        &parked(703, ParkState::Parked, "0698765432", Some("101")),
    )
    .await
    .unwrap();
    let reply = save(lot_form(2, 120)).await;
    assert_eq!(reply.status, StatusCode::CONFLICT, "{}", reply.body);
    assert!(error_of(&reply).1.contains("703"), "{}", reply.body);
    let reply = save(lot_form(3, 300)).await;
    assert_eq!(
        reply.location.as_deref(),
        Some("/acme/admin/parking/principale?salvato=1"),
        "{}",
        reply.body
    );
    let lot = parking::get(&fixture.state, &tenant(&fixture.state), "principale")
        .await
        .unwrap();
    assert_eq!(lot.timeout_s, 300);
}

#[tokio::test]
async fn live_slots_render() {
    let fixture = fixture().await;
    let router = ui::router(fixture.state.clone());
    add_lot_and_group(&fixture.state).await;
    let db = tenant(&fixture.state).db;
    claim_slot(
        &db,
        &parked(702, ParkState::Parked, "+393331234567", Some("101")),
    )
    .await
    .unwrap();
    claim_slot(&db, &parked(703, ParkState::Reserved, "", Some("102")))
        .await
        .unwrap();
    let reader = user_with(&fixture.state, "lettore", &READERS).await;
    let detail = page(&router, "/acme/admin/parking/principale", &reader).await;
    assert_eq!(detail.status, StatusCode::OK, "{}", detail.body);
    let slots = &detail.body[detail
        .body
        .find("data-name=\"ParkingSlots\"")
        .expect("slot")..];
    for expected in ["Libero", "In attesa", "Prenotato", "101", "•"] {
        assert!(slots.contains(expected), "{expected}: {slots}");
    }
    assert!(!detail.body.contains("3331234567"), "{}", detail.body);
    let live = call(
        &router,
        "parking_live",
        "tenant=acme&name=principale",
        &reader,
    )
    .await;
    assert_eq!(live.status, StatusCode::OK, "{}", live.body);
    let value = live.json();
    let rows = value["slots"].as_array().expect("slot");
    assert_eq!(rows.len(), 3, "anche gli slot liberi: {value}");
    assert_eq!(rows[0]["slot"], 701);
    assert_eq!(rows[0]["state"], "free");
    assert_eq!(rows[1]["state"], "parked");
    assert!(rows[1]["remaining_s"].as_u64().unwrap() > 50, "{value}");
    assert!(
        !rows[1]["caller"].as_str().unwrap().contains("3331234567"),
        "{value}"
    );
    assert_eq!(rows[2]["state"], "reserved");
    // Con `PersonalData: Lettura` il numero intero.
    let privacy = user_with(
        &fixture.state,
        "privacy",
        &[
            (Module::Parking, Level::Elenco),
            (Module::PersonalData, Level::Lettura),
        ],
    )
    .await;
    let live = call(
        &router,
        "parking_live",
        "tenant=acme&name=principale",
        &privacy,
    )
    .await;
    assert_eq!(live.json()["slots"][1]["caller"], "+39 3331234567");
}

fn filter_form(pass_numbers: &[&str]) -> String {
    serde_json::json!({
        "secretaries": ["101"], "strategy": "ring_all", "ring_seconds": 20,
        "pass_numbers": pass_numbers, "pass_extensions": ["102"],
        "no_answer": "ring_target", "destination": { "kind": "hangup", "number": "" }
    })
    .to_string()
}

#[tokio::test]
async fn filter_section_saves_and_toggles() {
    let fixture = fixture().await;
    let router = ui::router(fixture.state.clone());
    let context = tenant(&fixture.state);
    let full = user_with(
        &fixture.state,
        "completo",
        &[
            (Module::Extensions, Level::Scrittura),
            (Module::PersonalData, Level::Lettura),
        ],
    )
    .await;
    let writer = user_with(
        &fixture.state,
        "scrittore",
        &[(Module::Extensions, Level::Scrittura)],
    )
    .await;
    let detail = page(&router, "/acme/admin/extensions/100", &writer).await;
    assert_eq!(detail.status, StatusCode::OK, "{}", detail.body);
    let card = &detail.body[detail
        .body
        .find("data-name=\"SecretaryFilterCard\"")
        .expect("scheda del filtro")..];
    assert!(card.contains("Filtro segretaria"), "{card}");
    // Il filtro sta accanto al follow-me.
    let follow_me = detail
        .body
        .find("data-name=\"FollowMeCard\"")
        .expect("follow-me");
    assert!(
        follow_me < detail.body.len() - card.len(),
        "{}",
        detail.body
    );

    let saved = call(
        &router,
        "secretary_filter_save",
        &format!(
            "tenant=acme&number=100&payload={}",
            encode(&filter_form(&["0698765432"]))
        ),
        &full,
    )
    .await;
    assert_eq!(
        saved.location.as_deref(),
        Some("/acme/admin/extensions/100?filtro=salvato#filtro-segretaria"),
        "{}",
        saved.body
    );
    let stored = secretary::get(&fixture.state, &context, "100")
        .await
        .unwrap()
        .expect("filtro");
    assert_eq!(stored.secretaries, vec!["101".to_string()]);
    assert_eq!(stored.pass_numbers, vec!["0698765432".to_string()]);
    assert!(!stored.active_copy);

    // Senza `PersonalData` i numeri che passano sono censurati e il
    // salvataggio li lascia com'erano.
    let html = page(
        &router,
        "/acme/admin/extensions/100?filtro=salvato",
        &writer,
    )
    .await
    .body;
    assert!(html.contains("Filtro segretaria salvato."), "{html}");
    assert!(html.contains("data-name=\"PassNumbersMasked\""), "{html}");
    assert!(!html.contains("0698765432"), "{html}");
    let view = call(
        &router,
        "secretary_filter_get",
        "tenant=acme&number=100",
        &writer,
    )
    .await;
    assert!(!view.body.contains("0698765432"), "{}", view.body);
    let resaved = call(
        &router,
        "secretary_filter_save",
        &format!(
            "tenant=acme&number=100&payload={}",
            encode(&filter_form(&["069 ••• ••32"]))
        ),
        &writer,
    )
    .await;
    assert!(resaved.location.is_some(), "{}", resaved.body);
    let stored = secretary::get(&fixture.state, &context, "100")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(stored.pass_numbers, vec!["0698765432".to_string()]);

    // Attivo e non attivo, come *47.
    let on = call(
        &router,
        "secretary_filter_set_active",
        "tenant=acme&number=100&active=true",
        &writer,
    )
    .await;
    assert_eq!(on.status, StatusCode::OK, "{}", on.body);
    assert_eq!(
        fixture.astdb.value("ygg/acme/secretary/100").as_deref(),
        Some("1")
    );
    let html = page(&router, "/acme/admin/extensions/100", &writer)
        .await
        .body;
    let state = &html[html
        .find("data-name=\"SecretaryFilterState\"")
        .expect("stato")..];
    let state = &state[..state.find("</span></span>").expect("badge")];
    assert!(state.ends_with(">Attivo"), "{state}");
    let off = call(
        &router,
        "secretary_filter_set_active",
        "tenant=acme&number=100&active=false",
        &writer,
    )
    .await;
    assert_eq!(off.status, StatusCode::OK, "{}", off.body);
    assert_eq!(
        fixture.astdb.value("ygg/acme/secretary/100").as_deref(),
        Some("0")
    );

    // `Elenco` legge, non scrive.
    let reader = user_with(
        &fixture.state,
        "lettore",
        &[(Module::Extensions, Level::Elenco)],
    )
    .await;
    let read = call(
        &router,
        "secretary_filter_get",
        "tenant=acme&number=100",
        &reader,
    )
    .await;
    assert_eq!(read.status, StatusCode::OK, "{}", read.body);
    let denied = call(
        &router,
        "secretary_filter_set_active",
        "tenant=acme&number=100&active=true",
        &reader,
    )
    .await;
    assert_eq!(denied.status, StatusCode::FORBIDDEN);

    // Un valore fuori intervallo resta sul suo campo; poi il filtro si toglie.
    let bad = serde_json::json!({
        "secretaries": ["101"], "strategy": "ring_all", "ring_seconds": 3,
        "pass_numbers": [], "pass_extensions": [], "no_answer": "ring_target",
        "destination": { "kind": "hangup", "number": "" }
    })
    .to_string();
    let reply = call(
        &router,
        "secretary_filter_save",
        &format!("tenant=acme&number=100&payload={}", encode(&bad)),
        &writer,
    )
    .await;
    assert_eq!(reply.status, StatusCode::BAD_REQUEST, "{}", reply.body);
    assert_eq!(error_of(&reply).0.as_deref(), Some("ring_seconds"));
    let cleared = call(
        &router,
        "secretary_filter_clear",
        "tenant=acme&number=100",
        &writer,
    )
    .await;
    assert_eq!(
        cleared.location.as_deref(),
        Some("/acme/admin/extensions/100?filtro=tolto#filtro-segretaria"),
        "{}",
        cleared.body
    );
    assert!(
        secretary::get(&fixture.state, &context, "100")
            .await
            .unwrap()
            .is_none()
    );
}

/// I limiti dei moduli (testi e validazioni condivisi in `yggdrasil_ui`)
/// sono quelli del dominio.
#[test]
fn shared_ranges_match_the_domain() {
    use yggdrasil_ui::call_apps as shared;
    let slots = yggdrasil_telephony::parking::SLOT_COUNT_RANGE;
    assert_eq!(
        shared::LOT_SLOT_RANGE,
        (u32::from(*slots.start()), u32::from(*slots.end()))
    );
    let timeout = yggdrasil_telephony::parking::PARK_TIMEOUT_RANGE;
    assert_eq!(
        shared::LOT_TIMEOUT_RANGE,
        (*timeout.start(), *timeout.end())
    );
    assert_eq!(
        shared::MAX_SLOT_NUMBER,
        yggdrasil_telephony::parking::MAX_SLOT_NUMBER
    );
    let members = yggdrasil_telephony::page_group::PAGE_MEMBERS_RANGE;
    assert_eq!(
        shared::PAGE_MEMBERS_RANGE,
        (*members.start(), *members.end())
    );
    let seconds = yggdrasil_telephony::page_group::PAGE_SECONDS_RANGE;
    assert_eq!(
        shared::PAGE_SECONDS_RANGE,
        (*seconds.start(), *seconds.end())
    );
    let ring = yggdrasil_telephony::secretary_filter::FILTER_RING_RANGE;
    assert_eq!(
        shared::FILTER_RING_RANGE,
        (u32::from(*ring.start()), u32::from(*ring.end()))
    );
    assert_eq!(
        shared::MAX_SECRETARIES,
        yggdrasil_telephony::secretary_filter::MAX_SECRETARIES
    );
}
