//! Registro chiamate (Fase 1, pezzo 4, Task 7): ricerca con censura dei
//! numeri e dei nomi esterni, permessi (`Cdr`, `PersonalData`), isolamento
//! fra tenant, paginazione, vista del percorso dell'utente e impostazioni del
//! tenant, chiamati come li chiama il client (`/api/…`). Più le frasi e le
//! colonne del percorso condivise fra web e TUI.

use crate::common;

use axum::http::{StatusCode, header};
use axum::response::IntoResponse;
use axum_extra::extract::cookie::{Cookie, SignedCookieJar};
use mongodb::bson::DateTime;
use tower::ServiceExt;
use yggdrasil_acl::{GrantEntry, Level, Module, Role, assign_roles};
use yggdrasil_auth::session::{TENANT_SESSIONS_COLLECTION, create_session};
use yggdrasil_db::{TenantDocument, TenantSlug, TenantStatus};
use yggdrasil_server::auth::SESSION_COOKIE_NAME;
use yggdrasil_server::ui_auth::{UI_SERVER_FNS, UiAccess};
use yggdrasil_server::{AppState, ui};
use yggdrasil_telephony::cdr::number::{mask_number, normalize};
use yggdrasil_telephony::cdr::record::{CdrRecord, Direction, OutcomeKind, Party, PartyKind, Step};
use yggdrasil_telephony::cdr::store::insert_record;
use yggdrasil_telephony::settings::{TenantSettings, update_settings};
use yggdrasil_ui::server::{
    CdrStepRow, format_duration, format_offset, step_columns, step_sentence,
};

/// Numero esterno della bozza della spec, censurato in `+39 333 ••• •567`.
const CALLER: &str = "+393331234567";
const CALLER_DIGITS: &str = "3331234567";
/// Numero esterno chiamato in uscita (Regno Unito).
const ABROAD: &str = "00442071234912";

struct Fixture {
    _mongo: common::TestMongo,
    state: AppState,
    router: axum::Router,
    _calls: tokio::sync::watch::Sender<yggdrasil_ari::ActiveCalls>,
}

async fn fixture() -> Fixture {
    let mongo = common::start().await;
    let ctx = yggdrasil_db::MongoContext::connect(&mongo.uri)
        .await
        .unwrap();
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
        asterisk_config_dir: std::env::temp_dir(),
        asterisk_data_dir: std::env::temp_dir(),
        asterisk_control: yggdrasil_asterisk_supervisor::control_channel().0,
        sip_tls: Default::default(),
        provisioning: Default::default(),
        tftp: Default::default(),
    };
    for slug in ["acme", "beta"] {
        state
            .mongo
            .control()
            .collection::<TenantDocument>("tenants")
            .insert_one(TenantDocument {
                slug: slug.to_string(),
                display_name: slug.to_string(),
                status: TenantStatus::Active,
                created_at: DateTime::now(),
            })
            .await
            .unwrap();
        let db = db(&state, slug);
        yggdrasil_db::apply_pending(&db, &yggdrasil_telephony::TELEPHONY_MIGRATIONS)
            .await
            .unwrap();
        yggdrasil_db::apply_pending(&db, &yggdrasil_acl::SEED_MIGRATIONS)
            .await
            .unwrap();
    }
    let router = ui::router(state.clone());
    Fixture {
        _mongo: mongo,
        state,
        router,
        _calls: calls_tx,
    }
}

fn db(state: &AppState, slug: &str) -> mongodb::Database {
    state.mongo.tenant(&TenantSlug::parse(slug).unwrap())
}

/// Utente di `slug` con i ruoli indicati; il cookie della sua sessione.
async fn user_with_roles(
    state: &AppState,
    slug: &str,
    username: &str,
    roles: Vec<String>,
) -> String {
    let tenant = TenantSlug::parse(slug).unwrap();
    let db = state.mongo.tenant(&tenant);
    let user = yggdrasil_auth::user::create_user(&db, username, username, None, "password123")
        .await
        .unwrap();
    assign_roles(&state.mongo, &tenant, &user.user_id, roles)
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

/// Utente di `acme` con un ruolo creato qui con solo le grant indicate.
async fn user_with(state: &AppState, username: &str, grants: Vec<(Module, Level)>) -> String {
    let role = format!("ruolo-{username}");
    db(state, "acme")
        .collection::<Role>("roles")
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
    user_with_roles(state, "acme", username, vec![role]).await
}

/// Amministratore del tenant con il ruolo del seed (`Cdr: Scrittura`,
/// `PersonalData: Nessuno`).
async fn seed_admin(state: &AppState) -> String {
    user_with_roles(
        state,
        "acme",
        "amministratore",
        vec!["tenant-admin".to_string()],
    )
    .await
}

/// Ruolo creato dall'amministratore con `Cdr: Lettura` e
/// `PersonalData: Lettura`.
async fn privacy_reader(state: &AppState) -> String {
    user_with(
        state,
        "garante",
        vec![
            (Module::Cdr, Level::Lettura),
            (Module::PersonalData, Level::Lettura),
        ],
    )
    .await
}

struct Reply {
    status: StatusCode,
    body: String,
}

impl Reply {
    fn json(&self) -> serde_json::Value {
        serde_json::from_str(&self.body).unwrap_or_else(|error| panic!("{error}: {}", self.body))
    }
}

/// Chiamata di una server function come la fa il client WASM.
async fn call(router: &axum::Router, function: &str, body: &str, cookie: &str) -> Reply {
    let response = router
        .clone()
        .oneshot(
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
        .unwrap();
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 16 * 1024 * 1024)
        .await
        .unwrap();
    Reply {
        status,
        body: String::from_utf8(bytes.to_vec()).unwrap(),
    }
}

/// Ricerca con il numero e le date indicate (vuoti: nessun filtro).
async fn search_with(
    fixture: &Fixture,
    cookie: &str,
    tenant: &str,
    filters: &str,
    page: u32,
) -> Reply {
    call(
        &fixture.router,
        "cdr_search",
        &format!("tenant={tenant}&{filters}&page={page}"),
        cookie,
    )
    .await
}

/// Ricerca senza filtri; la risposta deve essere 200.
async fn search(fixture: &Fixture, cookie: &str) -> serde_json::Value {
    let reply = search_with(
        fixture,
        cookie,
        "acme",
        "number=&from=&to=&direction=&outcome=",
        0,
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    reply.json()
}

fn number_filter(number: &str) -> String {
    format!(
        "number={}&from=&to=&direction=&outcome=",
        number.replace('+', "%2B")
    )
}

fn rows(page: &serde_json::Value) -> &Vec<serde_json::Value> {
    page["rows"].as_array().unwrap()
}

fn ids(page: &serde_json::Value) -> Vec<String> {
    rows(page)
        .iter()
        .map(|row| row["id"].as_str().unwrap().to_string())
        .collect()
}

fn step(offset_ms: i64, kind: &str, subject: &str, subject_kind: PartyKind) -> Step {
    Step {
        offset_ms,
        kind: kind.to_string(),
        subject: subject.to_string(),
        subject_kind,
        outcome: None,
        duration_ms: None,
        detail: None,
        from: None,
        name: None,
    }
}

/// Chiamata in entrata della bozza: dal cellulare `CALLER` (nome "Rossi")
/// al DID del Centralino, risposta dal 202.
fn inbound(id: &str, started_ms: i64) -> CdrRecord {
    CdrRecord {
        id: id.to_string(),
        started_at: DateTime::from_millis(started_ms),
        answered_at: Some(DateTime::from_millis(started_ms + 51_000)),
        ended_at: DateTime::from_millis(started_ms + 272_000),
        total_ms: 272_000,
        talk_ms: 221_000,
        direction: Direction::Inbound,
        caller: Party {
            kind: PartyKind::External,
            number: CALLER.to_string(),
            name: Some("Rossi".to_string()),
            e164: Some(CALLER.to_string()),
            country: Some("IT".to_string()),
            contact: None,
        },
        callee: Party {
            kind: PartyKind::TenantNumber,
            number: "0612345678".to_string(),
            name: Some("Centralino".to_string()),
            e164: Some("+390612345678".to_string()),
            country: None,
            contact: None,
        },
        outcome: OutcomeKind::Answered,
        answered_by: Some("202".to_string()),
        incomplete: false,
        steps: vec![
            Step {
                detail: Some("0612345678".to_string()),
                ..step(0, "inbound_trunk", "Telecom", PartyKind::TenantNumber)
            },
            step(10, "inbound_route", "Centralino", PartyKind::TenantNumber),
            Step {
                outcome: Some("risposto".to_string()),
                duration_ms: Some(22_000),
                ..step(29_000, "ring", "202", PartyKind::Extension)
            },
            // Trasferimento verso il cellulare del chiamante (numero esterno).
            Step {
                outcome: Some("Success".to_string()),
                detail: Some("cieco".to_string()),
                from: Some("202".to_string()),
                ..step(60_000, "transfer", CALLER, PartyKind::External)
            },
            Step {
                detail: Some("16 Normal Clearing".to_string()),
                ..step(272_000, "hangup", "chiamante", PartyKind::TenantNumber)
            },
        ],
        search_numbers: vec![CALLER.to_string(), CALLER.to_string()],
        search_extensions: vec!["202".to_string()],
    }
}

/// Chiamata interna 100 → 101.
fn internal(id: &str, started_ms: i64) -> CdrRecord {
    CdrRecord {
        id: id.to_string(),
        started_at: DateTime::from_millis(started_ms),
        answered_at: None,
        ended_at: DateTime::from_millis(started_ms + 5_000),
        total_ms: 5_000,
        talk_ms: 0,
        direction: Direction::Internal,
        caller: Party {
            kind: PartyKind::Extension,
            number: "100".to_string(),
            name: Some("Mario".to_string()),
            e164: None,
            country: None,
            contact: None,
        },
        callee: Party {
            kind: PartyKind::Extension,
            number: "101".to_string(),
            name: Some("Luisa".to_string()),
            e164: None,
            country: None,
            contact: None,
        },
        outcome: OutcomeKind::NoAnswer,
        answered_by: None,
        incomplete: false,
        steps: vec![Step {
            outcome: Some("nessuna risposta".to_string()),
            duration_ms: Some(5_000),
            ..step(0, "ring", "101", PartyKind::Extension)
        }],
        search_numbers: vec![],
        search_extensions: vec!["100".to_string(), "101".to_string()],
    }
}

/// Chiamata in uscita dal 201 verso Londra, occupato.
fn outbound(id: &str, started_ms: i64) -> CdrRecord {
    CdrRecord {
        id: id.to_string(),
        started_at: DateTime::from_millis(started_ms),
        answered_at: None,
        ended_at: DateTime::from_millis(started_ms + 2_040),
        total_ms: 2_040,
        talk_ms: 0,
        direction: Direction::Outbound,
        caller: Party {
            kind: PartyKind::Extension,
            number: "201".to_string(),
            name: Some("Mario".to_string()),
            e164: None,
            country: None,
            contact: None,
        },
        callee: Party {
            kind: PartyKind::External,
            number: ABROAD.to_string(),
            name: None,
            e164: Some("+442071234912".to_string()),
            country: Some("GB".to_string()),
            contact: None,
        },
        outcome: OutcomeKind::Busy,
        answered_by: None,
        incomplete: false,
        steps: vec![
            step(
                10,
                "outbound_route",
                "Internazionali",
                PartyKind::TenantNumber,
            ),
            step(10, "outbound_trunk", "Telecom", PartyKind::TenantNumber),
            Step {
                outcome: Some("occupato".to_string()),
                duration_ms: Some(2_010),
                ..step(40, "ring", ABROAD, PartyKind::External)
            },
        ],
        search_numbers: vec![ABROAD.to_string(), "+442071234912".to_string()],
        search_extensions: vec!["201".to_string()],
    }
}

const T0: i64 = 1_793_348_042_000;

async fn insert(state: &AppState, slug: &str, record: &CdrRecord) {
    insert_record(&db(state, slug), record).await.unwrap();
}

fn masked(raw: &str) -> String {
    mask_number(&normalize(raw, "IT"))
}

#[test]
fn the_cdr_server_functions_are_declared_with_their_access() {
    for (path, level) in [
        ("/api/cdr_search", Level::Lettura),
        ("/api/cdr_set_view", Level::Lettura),
        ("/api/cdr_clear_view", Level::Lettura),
        ("/api/cdr_view_settings", Level::Lettura),
        ("/api/cdr_set_default_view", Level::Scrittura),
        ("/api/tenant_settings_get", Level::Lettura),
        ("/api/tenant_settings_update", Level::Scrittura),
    ] {
        let function = UI_SERVER_FNS
            .iter()
            .find(|function| function.path == path)
            .unwrap_or_else(|| panic!("{path} non dichiarata"));
        let UiAccess::Tenant(required) = function.access else {
            panic!("{path}: {:?}", function.access);
        };
        assert_eq!(
            (required.module, required.level),
            (Module::Cdr, level),
            "{path}"
        );
    }
}

#[tokio::test]
async fn without_cdr_module_is_forbidden() {
    let fixture = fixture().await;
    insert(&fixture.state, "acme", &inbound("a", T0)).await;
    let other = user_with(
        &fixture.state,
        "centralino",
        vec![
            (Module::Extensions, Level::Scrittura),
            (Module::PersonalData, Level::Lettura),
        ],
    )
    .await;
    for (function, body) in [
        (
            "cdr_search",
            "tenant=acme&number=&from=&to=&direction=&outcome=&page=0",
        ),
        ("cdr_set_view", "tenant=acme&view=Table"),
        ("cdr_clear_view", "tenant=acme"),
        ("cdr_view_settings", "tenant=acme"),
        ("cdr_set_default_view", "tenant=acme&view=Table"),
        ("tenant_settings_get", "tenant=acme"),
        (
            "tenant_settings_update",
            "tenant=acme&retention_months=6&mask_external_names=on&default_country=IT",
        ),
    ] {
        let reply = call(&fixture.router, function, body, &other).await;
        assert_eq!(
            reply.status,
            StatusCode::FORBIDDEN,
            "{function}: {}",
            reply.body
        );
        assert!(!reply.body.contains("Rossi"), "{}", reply.body);
    }
}

#[tokio::test]
async fn admin_of_the_seed_sees_masked_numbers() {
    let fixture = fixture().await;
    insert(&fixture.state, "acme", &inbound("a", T0)).await;
    let admin = seed_admin(&fixture.state).await;

    let page = search(&fixture, &admin).await;
    assert_eq!(page["numbers_visible"], false);
    assert_eq!(page["view"], "Timeline");
    assert_eq!(page["page"], 0);
    assert_eq!(page["has_more"], false);
    let row = &rows(&page)[0];
    assert_eq!(row["caller"]["number"], "+39 333 ••• •567");
    assert_eq!(row["caller"]["external"], true);
    assert_eq!(row["caller"]["name"], "•••");
    // Il DID del tenant resta in chiaro.
    assert_eq!(row["callee"]["number"], "0612345678");
    assert_eq!(row["callee"]["name"], "Centralino");
    assert_eq!(row["callee"]["external"], false);
    assert_eq!(row["country"], serde_json::json!(["IT", "Italia"]));
    assert_eq!(row["direction"], "Entrata");
    assert_eq!(row["outcome"], "Risposta");
    assert_eq!(row["answered_by"], "202");
    assert_eq!(row["talk_ms"], 221_000);
    assert_eq!(row["total_ms"], 272_000);
    assert_eq!(row["incomplete"], false);
    let expected_start = jiff::Timestamp::from_millisecond(T0)
        .unwrap()
        .to_zoned(jiff::tz::TimeZone::system())
        .strftime("%Y-%m-%d %H:%M:%S")
        .to_string();
    assert_eq!(row["started"], expected_start.as_str());
}

#[tokio::test]
async fn role_with_personal_data_sees_full_numbers() {
    let fixture = fixture().await;
    insert(&fixture.state, "acme", &inbound("a", T0)).await;
    let reader = privacy_reader(&fixture.state).await;

    let page = search(&fixture, &reader).await;
    assert_eq!(page["numbers_visible"], true);
    let row = &rows(&page)[0];
    assert_eq!(row["caller"]["number"], "+39 3331234567");
    assert_eq!(row["caller"]["name"], "Rossi");
    let transfer = row["steps"]
        .as_array()
        .unwrap()
        .iter()
        .find(|step| step["kind"] == "transfer")
        .unwrap();
    assert_eq!(transfer["subject"], "+39 3331234567");
    assert_eq!(transfer["from"], "202");
    assert_eq!(transfer["external"], true);
}

#[tokio::test]
async fn steps_mask_external_numbers() {
    let fixture = fixture().await;
    insert(&fixture.state, "acme", &inbound("a", T0)).await;
    insert(&fixture.state, "acme", &outbound("b", T0 + 1_000)).await;
    let admin = seed_admin(&fixture.state).await;

    let page = search(&fixture, &admin).await;
    assert_eq!(ids(&page), ["b", "a"]);
    let outbound = &rows(&page)[0];
    assert_eq!(outbound["callee"]["number"], masked(ABROAD).as_str());
    assert_eq!(
        outbound["country"],
        serde_json::json!(["GB", "Regno Unito"])
    );
    let ring = &outbound["steps"][2];
    assert_eq!(ring["kind"], "ring");
    assert_eq!(ring["subject"], masked(ABROAD).as_str());
    assert_eq!(ring["external"], true);
    // Gli oggetti che non sono numeri esterni restano com'erano.
    assert_eq!(outbound["steps"][0]["subject"], "Internazionali");

    let inbound = &rows(&page)[1];
    let steps = inbound["steps"].as_array().unwrap();
    assert_eq!(steps[0]["subject"], "Telecom");
    assert_eq!(steps[0]["detail"], "0612345678");
    assert_eq!(steps[2]["subject"], "202");
    assert_eq!(steps[2]["external"], false);
    assert_eq!(steps[3]["subject"], "+39 333 ••• •567");
    assert_eq!(steps[3]["from"], "202");
    assert!(!page.to_string().contains("1234912"), "{page}");
}

#[tokio::test]
async fn external_name_masked_unless_setting_off() {
    let fixture = fixture().await;
    insert(&fixture.state, "acme", &inbound("a", T0)).await;
    let admin = seed_admin(&fixture.state).await;
    assert_eq!(
        rows(&search(&fixture, &admin).await)[0]["caller"]["name"],
        "•••"
    );

    update_settings(
        &db(&fixture.state, "acme"),
        &TenantSettings {
            mask_external_names: false,
            ..TenantSettings::default()
        },
    )
    .await
    .unwrap();
    let page = search(&fixture, &admin).await;
    let row = &rows(&page)[0];
    assert_eq!(row["caller"]["name"], "Rossi");
    // Il numero resta censurato: la censura del nome è indipendente.
    assert_eq!(row["caller"]["number"], "+39 333 ••• •567");
    assert_eq!(page["numbers_visible"], false);
}

#[tokio::test]
async fn number_search_is_extension_only_without_personal_data() {
    let fixture = fixture().await;
    insert(&fixture.state, "acme", &inbound("a", T0)).await;
    insert(&fixture.state, "acme", &internal("i", T0 + 1_000)).await;
    let admin = seed_admin(&fixture.state).await;
    let reader = privacy_reader(&fixture.state).await;

    for number in [CALLER, CALLER_DIGITS, "00393331234567"] {
        let reply = search_with(&fixture, &admin, "acme", &number_filter(number), 0).await;
        assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
        assert!(ids(&reply.json()).is_empty(), "{number}: {}", reply.body);

        let reply = search_with(&fixture, &reader, "acme", &number_filter(number), 0).await;
        assert_eq!(ids(&reply.json()), ["a"], "{number}");
    }
    // Gli interni si cercano con o senza il permesso.
    for cookie in [&admin, &reader] {
        let reply = search_with(&fixture, cookie, "acme", &number_filter("202"), 0).await;
        assert_eq!(ids(&reply.json()), ["a"]);
        let reply = search_with(&fixture, cookie, "acme", &number_filter("101"), 0).await;
        assert_eq!(ids(&reply.json()), ["i"]);
    }
}

#[tokio::test]
async fn direction_outcome_and_dates_filter_the_list() {
    let fixture = fixture().await;
    let tz = jiff::tz::TimeZone::system();
    let day = jiff::civil::date(2026, 10, 30);
    let start = |date: jiff::civil::Date| {
        date.to_zoned(tz.clone())
            .unwrap()
            .start_of_day()
            .unwrap()
            .timestamp()
            .as_millisecond()
    };
    let midnight = start(day);
    let next = start(day.tomorrow().unwrap());
    insert(&fixture.state, "acme", &inbound("before", midnight - 1_000)).await;
    insert(&fixture.state, "acme", &inbound("first", midnight)).await;
    insert(&fixture.state, "acme", &internal("last", next - 1_000)).await;
    insert(&fixture.state, "acme", &outbound("after", next)).await;
    let admin = seed_admin(&fixture.state).await;

    let filter = |extra: &str| format!("number={extra}");
    let reply = search_with(
        &fixture,
        &admin,
        "acme",
        &filter("&from=2026-10-30&to=2026-10-30&direction=&outcome="),
        0,
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(ids(&reply.json()), ["last", "first"]);

    let reply = search_with(
        &fixture,
        &admin,
        "acme",
        &filter("&from=2026-10-31&to=&direction=&outcome="),
        0,
    )
    .await;
    assert_eq!(ids(&reply.json()), ["after"]);

    let reply = search_with(
        &fixture,
        &admin,
        "acme",
        &filter("&from=&to=&direction=inbound&outcome="),
        0,
    )
    .await;
    assert_eq!(ids(&reply.json()), ["first", "before"]);

    let reply = search_with(
        &fixture,
        &admin,
        "acme",
        &filter("&from=&to=&direction=&outcome=busy"),
        0,
    )
    .await;
    assert_eq!(ids(&reply.json()), ["after"]);

    for (filters, field) in [
        ("&from=30/10/2026&to=&direction=&outcome=", "from"),
        ("&from=&to=2026-13-01&direction=&outcome=", "to"),
        ("&from=&to=&direction=sideways&outcome=", "direction"),
        ("&from=&to=&direction=&outcome=maybe", "outcome"),
    ] {
        let reply = search_with(&fixture, &admin, "acme", &filter(filters), 0).await;
        assert!(
            reply.status.is_client_error(),
            "{filters}: {}",
            reply.status
        );
        assert_eq!(reply.json()["field"], field, "{}", reply.body);
    }
}

#[tokio::test]
async fn records_of_another_tenant_are_invisible() {
    let fixture = fixture().await;
    insert(&fixture.state, "acme", &internal("nostra", T0)).await;
    insert(&fixture.state, "beta", &inbound("altrui", T0 + 1_000)).await;
    let admin = seed_admin(&fixture.state).await;

    assert_eq!(ids(&search(&fixture, &admin).await), ["nostra"]);
    // La sessione di acme non vale per beta.
    let reply = search_with(
        &fixture,
        &admin,
        "beta",
        "number=&from=&to=&direction=&outcome=",
        0,
    )
    .await;
    assert_eq!(reply.status, StatusCode::UNAUTHORIZED, "{}", reply.body);
    assert!(!reply.body.contains("altrui"));
}

#[tokio::test]
async fn page_past_the_end_is_empty() {
    let fixture = fixture().await;
    for index in 0..51 {
        insert(
            &fixture.state,
            "acme",
            &internal(&format!("r{index:02}"), T0 + index * 1_000),
        )
        .await;
    }
    let admin = seed_admin(&fixture.state).await;
    let filters = "number=&from=&to=&direction=&outcome=";

    let first = search_with(&fixture, &admin, "acme", filters, 0)
        .await
        .json();
    assert_eq!(rows(&first).len(), 50);
    assert_eq!(first["has_more"], true);
    assert_eq!(ids(&first)[0], "r50");
    let second = search_with(&fixture, &admin, "acme", filters, 1)
        .await
        .json();
    assert_eq!(ids(&second), ["r00"]);
    assert_eq!(second["has_more"], false);
    assert_eq!(second["page"], 1);
    let past = search_with(&fixture, &admin, "acme", filters, 7).await;
    assert_eq!(past.status, StatusCode::OK, "{}", past.body);
    let past = past.json();
    assert!(rows(&past).is_empty());
    assert_eq!(past["has_more"], false);
}

#[tokio::test]
async fn set_view_persists_for_the_user() {
    let fixture = fixture().await;
    let admin = seed_admin(&fixture.state).await;
    let reader = privacy_reader(&fixture.state).await;
    assert_eq!(search(&fixture, &admin).await["view"], "Timeline");

    let reply = call(
        &fixture.router,
        "cdr_set_view",
        "tenant=acme&view=Table",
        &admin,
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(search(&fixture, &admin).await["view"], "Table");
    // La scelta è dell'utente, non del tenant.
    assert_eq!(search(&fixture, &reader).await["view"], "Timeline");

    let reply = call(
        &fixture.router,
        "cdr_set_view",
        "tenant=acme&view=Timeline",
        &admin,
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(search(&fixture, &admin).await["view"], "Timeline");
}

/// Vista del percorso e impostazioni della vista dell'utente `cookie`.
async fn view_settings(fixture: &Fixture, cookie: &str) -> serde_json::Value {
    let reply = call(&fixture.router, "cdr_view_settings", "tenant=acme", cookie).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    reply.json()
}

async fn set_default_view(fixture: &Fixture, cookie: &str, view: &str) -> Reply {
    call(
        &fixture.router,
        "cdr_set_default_view",
        &format!("tenant=acme&view={view}"),
        cookie,
    )
    .await
}

/// Senza una scelta personale vale il default del tenant (linea del tempo
/// finché non si cambia), anche per gli utenti che non lo possono cambiare.
#[tokio::test]
async fn effective_view_falls_back_to_tenant_default() {
    let fixture = fixture().await;
    let admin = seed_admin(&fixture.state).await;
    let reader = privacy_reader(&fixture.state).await;
    let settings = view_settings(&fixture, &reader).await;
    assert_eq!(settings["tenant_default"], "Timeline");
    assert_eq!(settings["user_choice"], serde_json::Value::Null);
    assert_eq!(search(&fixture, &reader).await["view"], "Timeline");

    let reply = set_default_view(&fixture, &admin, "Table").await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let settings = view_settings(&fixture, &reader).await;
    assert_eq!(settings["tenant_default"], "Table");
    assert_eq!(settings["user_choice"], serde_json::Value::Null);
    assert_eq!(search(&fixture, &reader).await["view"], "Table");
    assert_eq!(search(&fixture, &admin).await["view"], "Table");

    // Le altre impostazioni del registro non toccano il default della vista.
    let reply = call(
        &fixture.router,
        "tenant_settings_update",
        "tenant=acme&retention_months=6&mask_external_names=on&default_country=IT",
        &admin,
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(
        view_settings(&fixture, &admin).await["tenant_default"],
        "Table"
    );
    let form = call(
        &fixture.router,
        "tenant_settings_get",
        "tenant=acme",
        &admin,
    )
    .await
    .json();
    assert_eq!(form["retention_months"], 6);
}

/// La scelta dell'utente vale solo per lui e prevale sul default del
/// tenant; tolta, l'utente torna a seguire il tenant.
#[tokio::test]
async fn user_choice_overrides_tenant_default() {
    let fixture = fixture().await;
    let admin = seed_admin(&fixture.state).await;
    let reader = privacy_reader(&fixture.state).await;
    let reply = set_default_view(&fixture, &admin, "Table").await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);

    let reply = call(
        &fixture.router,
        "cdr_set_view",
        "tenant=acme&view=Timeline",
        &reader,
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(search(&fixture, &reader).await["view"], "Timeline");
    assert_eq!(search(&fixture, &admin).await["view"], "Table");
    let settings = view_settings(&fixture, &reader).await;
    assert_eq!(settings["tenant_default"], "Table");
    assert_eq!(settings["user_choice"], "Timeline");

    let reply = call(&fixture.router, "cdr_clear_view", "tenant=acme", &reader).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(search(&fixture, &reader).await["view"], "Table");
    assert_eq!(
        view_settings(&fixture, &reader).await["user_choice"],
        serde_json::Value::Null
    );
}

/// Il default del tenant si cambia con `Cdr: Scrittura`, come le altre
/// impostazioni (stesso errore).
#[tokio::test]
async fn set_default_view_requires_cdr_write() {
    let fixture = fixture().await;
    let reader = user_with(
        &fixture.state,
        "lettore",
        vec![(Module::Cdr, Level::Lettura)],
    )
    .await;
    let denied = set_default_view(&fixture, &reader, "Table").await;
    assert_eq!(denied.status, StatusCode::FORBIDDEN, "{}", denied.body);
    let settings_denied = call(
        &fixture.router,
        "tenant_settings_update",
        "tenant=acme&retention_months=3&default_country=IT",
        &reader,
    )
    .await;
    assert_eq!(settings_denied.status, StatusCode::FORBIDDEN);
    assert_eq!(denied.json(), settings_denied.json());
    assert_eq!(
        view_settings(&fixture, &reader).await["tenant_default"],
        "Timeline"
    );
}

#[tokio::test]
async fn settings_update_requires_scrittura() {
    let fixture = fixture().await;
    let reader = user_with(
        &fixture.state,
        "lettore",
        vec![(Module::Cdr, Level::Lettura)],
    )
    .await;
    let admin = seed_admin(&fixture.state).await;

    let reply = call(
        &fixture.router,
        "tenant_settings_get",
        "tenant=acme",
        &reader,
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let form = reply.json();
    assert_eq!(form["retention_months"], 3);
    assert_eq!(form["mask_external_names"], true);
    assert_eq!(form["default_country"], "IT");
    let countries = form["countries"].as_array().unwrap();
    assert!(countries.len() > 200);
    assert!(countries.contains(&serde_json::json!(["GB", "Regno Unito"])));

    let update = "tenant=acme&retention_months=12&default_country=GB";
    let reply = call(&fixture.router, "tenant_settings_update", update, &reader).await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN, "{}", reply.body);

    // Casella non spuntata: il campo manca dal modulo.
    let reply = call(&fixture.router, "tenant_settings_update", update, &admin).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let form = call(
        &fixture.router,
        "tenant_settings_get",
        "tenant=acme",
        &reader,
    )
    .await
    .json();
    assert_eq!(form["retention_months"], 12);
    assert_eq!(form["mask_external_names"], false);
    assert_eq!(form["default_country"], "GB");

    let reply = call(
        &fixture.router,
        "tenant_settings_update",
        "tenant=acme&retention_months=3&mask_external_names=on&default_country=IT",
        &admin,
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let form = call(
        &fixture.router,
        "tenant_settings_get",
        "tenant=acme",
        &admin,
    )
    .await
    .json();
    assert_eq!(form["mask_external_names"], true);
}

#[tokio::test]
async fn settings_reject_invalid_values() {
    let fixture = fixture().await;
    let admin = seed_admin(&fixture.state).await;
    for (body, field) in [
        ("retention_months=0&default_country=IT", "retention_months"),
        ("retention_months=61&default_country=IT", "retention_months"),
        (
            "retention_months=tre&default_country=IT",
            "retention_months",
        ),
        ("retention_months=3&default_country=ZZ", "default_country"),
        ("retention_months=3&default_country=", "default_country"),
    ] {
        let reply = call(
            &fixture.router,
            "tenant_settings_update",
            &format!("tenant=acme&{body}"),
            &admin,
        )
        .await;
        assert!(reply.status.is_client_error(), "{body}: {}", reply.status);
        let error = reply.json();
        assert_eq!(error["field"], field, "{body}: {}", reply.body);
        assert_ne!(
            error["message"],
            yggdrasil_ui::server::SERVICE_UNAVAILABLE,
            "{body}"
        );
    }
    // Nulla è cambiato.
    let form = call(
        &fixture.router,
        "tenant_settings_get",
        "tenant=acme",
        &admin,
    )
    .await
    .json();
    assert_eq!(form["retention_months"], 3);
    assert_eq!(form["default_country"], "IT");
}

#[tokio::test]
async fn masked_numbers_never_in_the_json() {
    let fixture = fixture().await;
    insert(&fixture.state, "acme", &inbound("a", T0)).await;
    insert(&fixture.state, "acme", &outbound("b", T0 + 1_000)).await;
    let admin = seed_admin(&fixture.state).await;

    let reply = search_with(
        &fixture,
        &admin,
        "acme",
        "number=&from=&to=&direction=&outcome=",
        0,
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    // `1234567` da solo no: è dentro il DID del tenant (0612345678), in chiaro.
    for secret in [CALLER_DIGITS, "+39333", "2071234912", "1234912", "Rossi"] {
        assert!(!reply.body.contains(secret), "{secret}: {}", reply.body);
    }
    // Neanche cercando il numero esatto.
    let reply = search_with(&fixture, &admin, "acme", &number_filter(CALLER), 0).await;
    assert!(!reply.body.contains(CALLER_DIGITS), "{}", reply.body);
}

// --- Frasi e colonne del percorso -----------------------------------------

fn row(kind: &str, subject: &str) -> CdrStepRow {
    CdrStepRow {
        offset_ms: 0,
        kind: kind.to_string(),
        subject: subject.to_string(),
        external: false,
        outcome: None,
        duration_ms: None,
        detail: None,
        from: None,
        name: None,
    }
}

#[test]
fn step_sentences_follow_the_mockup() {
    let cases = [
        (
            CdrStepRow {
                detail: Some("0612345678".to_string()),
                ..row("inbound_trunk", "Telecom")
            },
            "Entrata dal trunk Telecom, DID 0612345678",
        ),
        (row("inbound_trunk", "Telecom"), "Entrata dal trunk Telecom"),
        (
            row("inbound_route", "Centralino"),
            "Rotta in entrata Centralino",
        ),
        (
            row("outbound_route", "Internazionali"),
            "Rotta in uscita Internazionali",
        ),
        (row("outbound_trunk", "Telecom"), "Uscita dal trunk Telecom"),
        (row("queue_enter", "Supporto"), "Coda Supporto: in attesa"),
        (
            CdrStepRow {
                outcome: Some("nessuna risposta".to_string()),
                duration_ms: Some(20_000),
                ..row("ring", "201")
            },
            "Squilla interno 201 → nessuna risposta dopo 20s",
        ),
        (
            CdrStepRow {
                outcome: Some("risposto".to_string()),
                duration_ms: Some(22_000),
                ..row("ring", "202")
            },
            "Squilla interno 202 → risposto",
        ),
        (
            CdrStepRow {
                external: true,
                outcome: Some("occupato".to_string()),
                duration_ms: Some(2_010),
                ..row("ring", "+44 207 ••• •912")
            },
            "Squilla il numero +44 207 ••• •912 → occupato dopo 2s",
        ),
        (row("ring", "201"), "Squilla interno 201"),
        (
            CdrStepRow {
                outcome: Some("risposta".to_string()),
                duration_ms: Some(42_110),
                ..row("queue_leave", "Supporto")
            },
            "Uscita dalla coda: attesa totale 42s",
        ),
        (
            CdrStepRow {
                outcome: Some("persa".to_string()),
                duration_ms: Some(90_000),
                ..row("queue_leave", "Supporto")
            },
            "Uscita dalla coda senza risposta: attesa totale 1:30",
        ),
        (
            CdrStepRow {
                detail: Some("16 Normal clearing".to_string()),
                ..row("hangup", "chiamante")
            },
            "Chiusa dal chiamante · causa 16 \"Normal clearing\"",
        ),
        (
            CdrStepRow {
                detail: Some("17".to_string()),
                ..row("hangup", "chiamato")
            },
            "Chiusa dal chiamato · causa 17",
        ),
        (row("hangup", "chiamato"), "Chiusa dal chiamato"),
        (
            CdrStepRow {
                outcome: Some("Success".to_string()),
                detail: Some("cieco".to_string()),
                from: Some("201".to_string()),
                ..row("transfer", "203")
            },
            "Trasferita da 201 a 203 (cieco)",
        ),
        (
            CdrStepRow {
                outcome: Some("Success".to_string()),
                detail: Some("con consultazione".to_string()),
                ..row("transfer", "203")
            },
            "Trasferita a 203 (con consultazione)",
        ),
        (
            CdrStepRow {
                outcome: Some("Fail".to_string()),
                detail: Some("cieco".to_string()),
                from: Some("201".to_string()),
                ..row("transfer", "203")
            },
            "Trasferita da 201 a 203 (cieco) → non riuscito",
        ),
        // Un tipo della Fase 2 letto da questa versione.
        (
            row("time_condition", "Orario ufficio"),
            "time_condition: Orario ufficio",
        ),
    ];
    for (step, expected) in cases {
        assert_eq!(step_sentence(&step), expected, "{step:?}");
    }
}

#[test]
fn step_columns_fill_the_table_view() {
    let ring = CdrStepRow {
        offset_ms: 9_060,
        outcome: Some("nessuna risposta".to_string()),
        duration_ms: Some(20_000),
        ..row("ring", "201")
    };
    assert_eq!(
        step_columns(&ring),
        ["+9s", "Squillo", "interno 201", "nessuna risposta", "0:20"].map(str::to_string)
    );
    let trunk = CdrStepRow {
        detail: Some("0612345678".to_string()),
        ..row("inbound_trunk", "Telecom")
    };
    assert_eq!(
        step_columns(&trunk),
        [
            "+0s",
            "Entrata dal trunk",
            "Telecom, DID 0612345678",
            "",
            ""
        ]
        .map(str::to_string)
    );
    let hangup = CdrStepRow {
        offset_ms: 272_000,
        detail: Some("16 Normal Clearing".to_string()),
        ..row("hangup", "chiamante")
    };
    assert_eq!(
        step_columns(&hangup),
        [
            "+4:32",
            "Chiusura",
            "chiamante",
            "causa 16 \"Normal Clearing\"",
            ""
        ]
        .map(str::to_string)
    );
    let transfer = CdrStepRow {
        offset_ms: 20_000,
        outcome: Some("Success".to_string()),
        detail: Some("cieco".to_string()),
        from: Some("201".to_string()),
        ..row("transfer", "203")
    };
    assert_eq!(
        step_columns(&transfer),
        ["+20s", "Trasferimento", "da 201 a 203", "cieco", ""].map(str::to_string)
    );
    assert_eq!(
        step_columns(&row("time_condition", "x")),
        ["+0s", "time_condition", "x", "", ""].map(str::to_string)
    );
}

/// Fase 2: postazione occupata e squillo del cellulare. Gli altri
/// passaggi restano come prima (test qui sopra).
#[test]
fn hotdesk_and_mobile_steps() {
    let desk = CdrStepRow {
        offset_ms: 10,
        detail: Some("100".to_string()),
        ..row("hotdesk", "200")
    };
    assert_eq!(
        step_sentence(&desk),
        "Dalla postazione 200, occupata da 100"
    );
    assert_eq!(
        step_columns(&desk),
        [
            "+0s",
            "Postazione condivisa",
            "postazione 200, occupata da 100",
            "",
            ""
        ]
        .map(str::to_string)
    );
    // Senza occupante (record scritto male): solo la postazione.
    let bare = row("hotdesk", "200");
    assert_eq!(step_sentence(&bare), "Dalla postazione 200");
    assert_eq!(
        step_columns(&bare),
        ["+0s", "Postazione condivisa", "postazione 200", "", ""].map(str::to_string)
    );

    let mobile = CdrStepRow {
        offset_ms: 5_040,
        external: true,
        outcome: Some("risposto".to_string()),
        duration_ms: Some(6_970),
        detail: Some("cellulare".to_string()),
        ..row("ring", "+39 0331 ••• •567")
    };
    assert_eq!(
        step_sentence(&mobile),
        "Squilla il cellulare +39 0331 ••• •567 → risposto"
    );
    assert_eq!(
        step_columns(&mobile),
        [
            "+5s",
            "Squillo",
            "cellulare +39 0331 ••• •567",
            "risposto",
            "0:06"
        ]
        .map(str::to_string)
    );
    let missed = CdrStepRow {
        outcome: Some("nessuna risposta".to_string()),
        duration_ms: Some(2_970),
        ..mobile
    };
    assert_eq!(
        step_sentence(&missed),
        "Squilla il cellulare +39 0331 ••• •567 → nessuna risposta dopo 2s"
    );
}

#[test]
fn offsets_and_durations() {
    assert_eq!(format_offset(0), "+0s");
    assert_eq!(format_offset(29_110), "+29s");
    assert_eq!(format_offset(59_999), "+59s");
    assert_eq!(format_offset(60_000), "+1:00");
    assert_eq!(format_offset(272_000), "+4:32");
    assert_eq!(format_offset(3_723_000), "+1:02:03");
    assert_eq!(format_offset(-5), "+0s");
    assert_eq!(format_duration(0), "0:00");
    assert_eq!(format_duration(221_000), "3:41");
    assert_eq!(format_duration(3_723_000), "1:02:03");
    assert_eq!(format_duration(-1), "0:00");
}

/// Fase 2, instradamento: orari delle rotte in entrata, tentativi sui trunk
/// in uscita e trunk pieno in entrata.
#[test]
fn schedule_failover_and_channel_limit_steps() {
    let office = CdrStepRow {
        offset_ms: 10,
        outcome: Some("sì".to_string()),
        detail: Some("coda vendite".to_string()),
        ..row("schedule", "Ufficio")
    };
    assert_eq!(step_sentence(&office), "Orario Ufficio: sì → coda vendite");
    assert_eq!(
        step_columns(&office),
        ["+0s", "Orario", "Ufficio", "sì → coda vendite", ""].map(str::to_string)
    );
    let closed = CdrStepRow {
        outcome: Some("no".to_string()),
        detail: Some("interno 101".to_string()),
        ..row("schedule", "Chiuso")
    };
    assert_eq!(step_sentence(&closed), "Orario Chiuso: no");
    assert_eq!(
        step_columns(&closed),
        ["+0s", "Orario", "Chiuso", "no", ""].map(str::to_string)
    );
    let otherwise = CdrStepRow {
        outcome: Some("sì".to_string()),
        detail: Some("interno 100".to_string()),
        ..row("schedule", "")
    };
    assert_eq!(step_sentence(&otherwise), "Altrimenti → interno 100");
    assert_eq!(
        step_columns(&otherwise),
        ["+0s", "Orario", "altrimenti", "→ interno 100", ""].map(str::to_string)
    );

    let unavailable = CdrStepRow {
        outcome: Some("non disponibile".to_string()),
        detail: Some("B".to_string()),
        ..row("trunk_try", "A")
    };
    assert_eq!(
        step_sentence(&unavailable),
        "Trunk A non disponibile → trunk B"
    );
    assert_eq!(
        step_columns(&unavailable),
        [
            "+0s",
            "Tentativo sul trunk",
            "A",
            "non disponibile → trunk B",
            ""
        ]
        .map(str::to_string)
    );
    // L'ultimo tentativo, senza un trunk successivo.
    let full = CdrStepRow {
        outcome: Some("pieno".to_string()),
        ..row("trunk_try", "A")
    };
    assert_eq!(step_sentence(&full), "Trunk A pieno");
    assert_eq!(
        step_columns(&full),
        ["+0s", "Tentativo sul trunk", "A", "pieno", ""].map(str::to_string)
    );

    let refused = row("trunk_full", "A");
    assert_eq!(
        step_sentence(&refused),
        "Trunk A pieno: rifiutata come occupato"
    );
    assert_eq!(
        step_columns(&refused),
        ["+0s", "Trunk pieno", "A", "rifiutata come occupato", ""].map(str::to_string)
    );
}

/// Rubrica (Fase 3, pezzo 6): l'id del contatto segue il nome. Si toglie
/// quando il nome è censurato o il numero è nascosto, resta per chi vede
/// i numeri.
#[test]
fn censored_name_drops_contact() {
    use yggdrasil_server::services::cdr::censor;
    let contact = "65a1b2c3d4e5f60718293a4b".to_string();
    let mut record = inbound("a", T0);
    record.caller.name = Some("Mario Rossi".to_string());
    record.caller.contact = Some(contact.clone());

    // Nessun `PersonalData`, nomi censurati (predefinito): niente contatto.
    let hidden = censor(record.clone(), &TenantSettings::default(), false);
    assert_eq!(hidden.caller.name.as_deref(), Some("•••"));
    assert_eq!(hidden.caller.contact, None);

    // Nome in chiaro ma numero nascosto: il contatto si toglie lo stesso.
    let names_shown = TenantSettings {
        mask_external_names: false,
        ..TenantSettings::default()
    };
    let numbers_hidden = censor(record.clone(), &names_shown, false);
    assert_eq!(numbers_hidden.caller.name.as_deref(), Some("Mario Rossi"));
    assert_eq!(numbers_hidden.caller.contact, None);

    // Chi vede i numeri vede anche il contatto.
    let shown = censor(record, &TenantSettings::default(), true);
    assert_eq!(shown.caller.name.as_deref(), Some("Mario Rossi"));
    assert_eq!(shown.caller.contact.as_deref(), Some(contact.as_str()));
}

/// Rubrica (Fase 3, pezzo 6): il link al contatto nel registro compare solo
/// con `Contacts: Lettura`; senza, l'id non lascia il server (né nel JSON né
/// nella pagina).
#[tokio::test]
async fn contact_link_only_with_contacts_lettura() {
    let fixture = fixture().await;
    let contact = "65a1b2c3d4e5f60718293a4b";
    let mut record = inbound("a", T0);
    record.caller.contact = Some(contact.to_string());
    insert(&fixture.state, "acme", &record).await;
    let with = user_with(
        &fixture.state,
        "con-rubrica",
        vec![
            (Module::Cdr, Level::Lettura),
            (Module::PersonalData, Level::Lettura),
            (Module::Contacts, Level::Lettura),
        ],
    )
    .await;
    let without = user_with(
        &fixture.state,
        "senza-rubrica",
        vec![
            (Module::Cdr, Level::Lettura),
            (Module::PersonalData, Level::Lettura),
            (Module::Contacts, Level::Elenco),
        ],
    )
    .await;

    let page = search(&fixture, &with).await;
    assert_eq!(rows(&page)[0]["caller"]["contact"], contact);
    let page = search(&fixture, &without).await;
    assert!(rows(&page)[0]["caller"]["contact"].is_null());
    assert!(
        !search_with(
            &fixture,
            &without,
            "acme",
            "number=&from=&to=&direction=&outcome=",
            0
        )
        .await
        .body
        .contains(contact)
    );

    // La pagina: il nome è un link solo con `Contacts: Lettura`.
    for (cookie, linked) in [(&with, true), (&without, false)] {
        let response = fixture
            .router
            .clone()
            .oneshot(
                axum::http::Request::builder()
                    .uri("/acme/admin/cdr")
                    .header(header::COOKIE, cookie.as_str())
                    .header(header::HOST, "pbx.example.it:8443")
                    .header(header::ACCEPT, "text/html")
                    .body(axum::body::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let bytes = axum::body::to_bytes(response.into_body(), 16 * 1024 * 1024)
            .await
            .unwrap();
        let html = String::from_utf8(bytes.to_vec()).unwrap();
        assert_eq!(
            html.contains(&format!("/acme/admin/contacts/{contact}")),
            linked,
            "{linked}"
        );
        assert!(!html.contains("CdrContactLink") || linked);
    }
}
