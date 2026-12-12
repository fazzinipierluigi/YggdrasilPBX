//! Servizi e REST di parcheggio, paging e filtro segretaria (Fase 2, pezzo 4,
//! Task 10). Asterisk è un finto in memoria dietro `AstDb`; MongoDB è reale.

use crate::common;

use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use mongodb::bson::DateTime;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tower::ServiceExt;
use yggdrasil_acl::{GrantEntry, Level, Module, Role, assign_roles};
use yggdrasil_db::{TenantDocument, TenantSlug, TenantStatus, apply_pending};
use yggdrasil_server::services::astdb::{AstDb, AstDbFuture, HotDesk};
use yggdrasil_server::{AppState, TenantContext};
use yggdrasil_telephony::TELEPHONY_MIGRATIONS;
use yggdrasil_telephony::extension::create_extension;
use yggdrasil_telephony::parking::{ParkState, ParkedCall, claim_slot, release_slot};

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
    dir: tempfile::TempDir,
    state: AppState,
    tenant: TenantContext,
    astdb: Arc<Memory>,
}

/// Tenant con gli interni 100-103 pronto per le scritture.
async fn add_tenant(state: &AppState, slug: &str) -> TenantContext {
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
    let slug = TenantSlug::parse(slug).unwrap();
    let db = state.mongo.tenant(&slug);
    apply_pending(&db, &TELEPHONY_MIGRATIONS).await.unwrap();
    for number in ["100", "101", "102", "103"] {
        create_extension(&db, number, "Interno", slug.as_str())
            .await
            .unwrap();
    }
    TenantContext { slug, db }
}

async fn fixture() -> Fixture {
    let mongo = common::start().await;
    let ctx = yggdrasil_db::MongoContext::connect(&mongo.uri)
        .await
        .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let astdb = Arc::new(Memory::default());
    let backend: Arc<dyn AstDb> = astdb.clone();
    let config_dir = dir.path().join("config");
    std::fs::create_dir_all(&config_dir).unwrap();
    let state = AppState {
        contacts_lookup: Default::default(),
        mongo: Arc::new(ctx),
        key: common::test_cookie_key(),
        shutdown: tokio_util::sync::CancellationToken::new(),
        asterisk_reload: Arc::new(tokio::sync::Notify::new()),
        asterisk_status: yggdrasil_asterisk_supervisor::status_channel().1,
        active_calls: tokio::sync::watch::channel(yggdrasil_ari::ActiveCalls::Unavailable).1,
        ari: None,
        hotdesk: HotDesk::new(Some(backend)),
        services: Default::default(),
        security: Default::default(),
        backup: Default::default(),
        asterisk_config_dir: config_dir,
        asterisk_data_dir: dir.path().to_path_buf(),
        asterisk_control: yggdrasil_asterisk_supervisor::control_channel().0,
        sip_tls: Default::default(),
        provisioning: Default::default(),
        tftp: Default::default(),
    };
    let tenant = add_tenant(&state, "acme").await;
    Fixture {
        _mongo: mongo,
        dir,
        state,
        tenant,
        astdb,
    }
}

fn app(state: &AppState) -> Router {
    yggdrasil_server::api_v1::router(state.clone())
}

/// Cookie di un utente con i soli permessi `grants`.
async fn cookie_for(
    state: &AppState,
    slug: &str,
    user: &str,
    grants: &[(Module, Level)],
) -> String {
    let tenant = TenantSlug::parse(slug).unwrap();
    let db = state.mongo.tenant(&tenant);
    let role = format!("role-{user}");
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
    assign_roles(&state.mongo, &tenant, user, vec![role])
        .await
        .unwrap();
    common::ensure_user(&db, user).await;
    let session = yggdrasil_auth::session::create_session(
        &db,
        yggdrasil_auth::session::TENANT_SESSIONS_COLLECTION,
        user,
        Duration::from_secs(3600),
    )
    .await
    .unwrap();
    let jar = axum_extra::extract::cookie::SignedCookieJar::new(state.key.clone()).add(
        axum_extra::extract::cookie::Cookie::new(
            yggdrasil_server::auth::SESSION_COOKIE_NAME,
            yggdrasil_auth::session::session_cookie_value(&tenant, &session.token),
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

fn request(method: &str, uri: &str, cookie: &str) -> Request<Body> {
    Request::builder()
        .method(method)
        .uri(uri)
        .header(header::COOKIE, cookie)
        .body(Body::empty())
        .unwrap()
}

fn json_request(method: &str, uri: &str, cookie: &str, body: Value) -> Request<Body> {
    Request::builder()
        .method(method)
        .uri(uri)
        .header(header::COOKIE, cookie)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(body.to_string()))
        .unwrap()
}

/// Come [`request`], con il tenant atteso in `Yggdrasil-Tenant`.
fn tenant_request(method: &str, uri: &str, cookie: &str, tenant: &str) -> Request<Body> {
    Request::builder()
        .method(method)
        .uri(uri)
        .header(header::COOKIE, cookie)
        .header("Yggdrasil-Tenant", tenant)
        .body(Body::empty())
        .unwrap()
}

/// `PATCH` della v1 al posto del `PUT` che sostituiva lotto o gruppo (spec
/// §25.1): i campi che il corpo di prima lasciava ai predefiniti per
/// assenza ci sono sempre, espliciti.
fn patch_request(uri: &str, cookie: &str, body: Value) -> Request<Body> {
    let mut body = body;
    let fields = body.as_object_mut().unwrap();
    let defaults = if uri.contains("/parking-lots/") {
        vec![
            ("timeout_s", json!(120)),
            ("on_timeout", json!({ "kind": "return_to_parker" })),
            ("music_class", Value::Null),
            ("announce_slot", json!(true)),
        ]
    } else {
        vec![
            ("mode", json!("one_way")),
            ("skip_busy", json!(true)),
            ("auto_answer", json!("auto")),
            ("max_seconds", json!(120)),
            ("allowed_classes", json!([])),
        ]
    };
    for (name, default) in defaults {
        fields.entry(name).or_insert(default);
    }
    json_request("PATCH", uri, cookie, body)
}

async fn send(app: &Router, request: Request<Body>) -> (StatusCode, String) {
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let body = axum::body::to_bytes(response.into_body(), 1024 * 1024)
        .await
        .unwrap();
    (status, String::from_utf8_lossy(&body).into_owned())
}

fn lot_body(number: &str, first_slot: u32, slot_count: u32) -> Value {
    json!({
        "number": number,
        "first_slot": first_slot,
        "slot_count": slot_count,
        "fallback": { "kind": "extension", "number": "100" },
    })
}

fn lot_with_name(name: &str, number: &str, first_slot: u32, slot_count: u32) -> Value {
    let mut body = lot_body(number, first_slot, slot_count);
    body["name"] = json!(name);
    body
}

fn group_body(name: &str, number: &str) -> Value {
    json!({ "name": name, "number": number, "members": ["101", "102"] })
}

fn parked(
    lot: &str,
    slot: u32,
    state: ParkState,
    caller: &str,
    parked_by: Option<&str>,
    deadline_in_s: i64,
) -> ParkedCall {
    let now = DateTime::now().timestamp_millis();
    ParkedCall {
        lot: lot.to_string(),
        slot,
        channel: format!("PJSIP/ch-{slot}"),
        state,
        parked_by: parked_by.map(str::to_string),
        caller: caller.to_string(),
        parked_at: DateTime::from_millis(now - 10_000),
        deadline: DateTime::from_millis(now + deadline_in_s * 1000),
        bridge: None,
    }
}

fn json_of(body: &str) -> Value {
    serde_json::from_str(body).unwrap_or_else(|error| panic!("JSON non valido ({error}): {body}"))
}

async fn reload_notified(state: &AppState) -> bool {
    tokio::time::timeout(Duration::from_millis(200), state.asterisk_reload.notified())
        .await
        .is_ok()
}

fn dialplan(fixture: &Fixture) -> String {
    std::fs::read_to_string(fixture.dir.path().join("config/extensions.conf")).unwrap()
}

#[tokio::test]
async fn crud_requires_module_permissions() {
    let f = fixture().await;
    let app = app(&f.state);
    let reader = cookie_for(
        &f.state,
        "acme",
        "reader",
        &[
            (Module::Parking, Level::Elenco),
            (Module::Paging, Level::Elenco),
        ],
    )
    .await;
    let parking_writer = cookie_for(
        &f.state,
        "acme",
        "pw",
        &[(Module::Parking, Level::Scrittura)],
    )
    .await;
    let paging_writer = cookie_for(
        &f.state,
        "acme",
        "gw",
        &[(Module::Paging, Level::Scrittura)],
    )
    .await;
    let stranger = cookie_for(
        &f.state,
        "acme",
        "stranger",
        &[(Module::Cdr, Level::Lettura)],
    )
    .await;

    // Chi scrive il modulo giusto crea; l'altro modulo non basta.
    let (status, _) = send(
        &app,
        json_request(
            "POST",
            "/api/v1/parking-lots",
            &parking_writer,
            lot_with_name("sala", "700", 701, 5),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let (status, _) = send(
        &app,
        json_request(
            "POST",
            "/api/v1/parking-lots",
            &paging_writer,
            lot_with_name("altro", "710", 711, 5),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = send(
        &app,
        json_request(
            "POST",
            "/api/v1/page-groups",
            &paging_writer,
            group_body("tutti", "800"),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let (status, _) = send(
        &app,
        json_request(
            "POST",
            "/api/v1/page-groups",
            &parking_writer,
            group_body("altri", "810"),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    // Elenco legge ma non scrive.
    for uri in [
        "/api/v1/parking-lots",
        "/api/v1/parking-lots/sala",
        "/api/v1/parking-lots/sala/live",
        "/api/v1/page-groups",
        "/api/v1/page-groups/tutti",
    ] {
        let (status, _) = send(&app, request("GET", uri, &reader)).await;
        assert_eq!(status, StatusCode::OK, "{uri}");
        let (status, _) = send(&app, request("GET", uri, &stranger)).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{uri}");
    }
    for (method, uri) in [
        ("DELETE", "/api/v1/parking-lots/sala"),
        ("DELETE", "/api/v1/page-groups/tutti"),
    ] {
        let (status, _) = send(&app, request(method, uri, &reader)).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{method} {uri}");
    }
    let (status, _) = send(
        &app,
        patch_request(
            "/api/v1/parking-lots/sala",
            &reader,
            lot_body("700", 701, 5),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    // Letture, modifiche e cancellazioni di chi scrive.
    let (status, body) = send(
        &app,
        request("GET", "/api/v1/parking-lots/sala", &parking_writer),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let lot = json_of(&body);
    assert_eq!(lot["timeout_s"], 120);
    assert_eq!(lot["on_timeout"]["kind"], "return_to_parker");
    let (status, _) = send(
        &app,
        patch_request(
            "/api/v1/parking-lots/sala",
            &parking_writer,
            lot_body("700", 701, 8),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = send(
        &app,
        request("DELETE", "/api/v1/parking-lots/sala", &parking_writer),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, _) = send(
        &app,
        request("DELETE", "/api/v1/parking-lots/sala", &parking_writer),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, body) = send(
        &app,
        request("GET", "/api/v1/page-groups/tutti", &paging_writer),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let group = json_of(&body);
    assert_eq!(group["max_seconds"], 120);
    assert_eq!(group["members"], json!(["101", "102"]));
    let (status, _) = send(
        &app,
        patch_request(
            "/api/v1/page-groups/tutti",
            &paging_writer,
            json!({ "number": "800", "members": ["101"], "mode": "two_way" }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = send(
        &app,
        request("DELETE", "/api/v1/page-groups/tutti", &paging_writer),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
}

#[tokio::test]
async fn invalid_values_are_422() {
    let f = fixture().await;
    let app = app(&f.state);
    let writer = cookie_for(
        &f.state,
        "acme",
        "w",
        &[
            (Module::Parking, Level::Scrittura),
            (Module::Paging, Level::Scrittura),
        ],
    )
    .await;
    let mut external = lot_with_name("esterno", "700", 701, 5);
    external["fallback"] = json!({ "kind": "external", "number": "+390612345678" });
    let mut short = lot_with_name("corto", "700", 701, 5);
    short["timeout_s"] = json!(9);
    let mut missing = lot_with_name("manca", "700", 701, 5);
    missing["fallback"] = json!({ "kind": "extension", "number": "999" });
    for body in [
        lot_with_name("zero", "700", 701, 0),
        lot_with_name("troppi", "700", 701, 101),
        short,
        external,
        missing,
    ] {
        let (status, _) = send(
            &app,
            json_request("POST", "/api/v1/parking-lots", &writer, body.clone()),
        )
        .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    }
    let members: Vec<String> = (0..101).map(|n| format!("{}", 1000 + n)).collect();
    for body in [
        json!({ "name": "vuoto", "number": "800", "members": [] }),
        json!({ "name": "molti", "number": "800", "members": members }),
        json!({ "name": "ignoto", "number": "800", "members": ["999"] }),
        json!({ "name": "lungo", "number": "800", "members": ["101"], "max_seconds": 9 }),
    ] {
        let (status, _) = send(
            &app,
            json_request("POST", "/api/v1/page-groups", &writer, body.clone()),
        )
        .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    }
    // Un lotto inesistente è 404 anche con campi non validi.
    let (status, _) = send(
        &app,
        patch_request(
            "/api/v1/parking-lots/assente",
            &writer,
            lot_body("700", 701, 0),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn write_regenerates_and_reloads() {
    let f = fixture().await;
    let app = app(&f.state);
    let writer = cookie_for(
        &f.state,
        "acme",
        "w",
        &[
            (Module::Parking, Level::Scrittura),
            (Module::Paging, Level::Scrittura),
        ],
    )
    .await;
    assert!(!reload_notified(&f.state).await);

    let (status, _) = send(
        &app,
        json_request(
            "POST",
            "/api/v1/parking-lots",
            &writer,
            lot_with_name("sala", "700", 701, 5),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    assert!(reload_notified(&f.state).await);
    let context = yggdrasil_telephony::config_gen::park_context("acme", "sala");
    assert!(dialplan(&f).contains(&context));

    let (status, _) = send(
        &app,
        json_request(
            "POST",
            "/api/v1/page-groups",
            &writer,
            group_body("tutti", "800"),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    assert!(reload_notified(&f.state).await);
    assert!(dialplan(&f).contains("page_tutti"));

    let (status, _) = send(
        &app,
        request("DELETE", "/api/v1/parking-lots/sala", &writer),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert!(reload_notified(&f.state).await);
    assert!(!dialplan(&f).contains(&context));
    let (status, _) = send(
        &app,
        request("DELETE", "/api/v1/page-groups/tutti", &writer),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert!(reload_notified(&f.state).await);
    assert!(!dialplan(&f).contains("page_tutti"));

    // Una scrittura rifiutata non rigenera.
    let (status, _) = send(
        &app,
        json_request(
            "POST",
            "/api/v1/parking-lots",
            &writer,
            lot_with_name("rotto", "700", 701, 0),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(!reload_notified(&f.state).await);
}

#[tokio::test]
async fn number_collision_is_409() {
    let f = fixture().await;
    let app = app(&f.state);
    let writer = cookie_for(
        &f.state,
        "acme",
        "w",
        &[
            (Module::Parking, Level::Scrittura),
            (Module::Paging, Level::Scrittura),
        ],
    )
    .await;
    // Numero del lotto e slot che cadono su un interno.
    for body in [
        lot_with_name("sulinterno", "101", 701, 5),
        lot_with_name("slotinterno", "700", 99, 5),
    ] {
        let (status, _) = send(
            &app,
            json_request("POST", "/api/v1/parking-lots", &writer, body.clone()),
        )
        .await;
        assert_eq!(status, StatusCode::CONFLICT, "{body}");
    }
    let (status, _) = send(
        &app,
        json_request(
            "POST",
            "/api/v1/parking-lots",
            &writer,
            lot_with_name("sala", "700", 701, 5),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    // Stesso nome; slot sovrapposti; numero del lotto su uno slot altrui.
    for body in [
        lot_with_name("sala", "710", 711, 5),
        lot_with_name("secondo", "710", 703, 5),
        lot_with_name("terzo", "702", 711, 5),
        lot_with_name("quarto", "700", 711, 5),
    ] {
        let (status, _) = send(
            &app,
            json_request("POST", "/api/v1/parking-lots", &writer, body.clone()),
        )
        .await;
        assert_eq!(status, StatusCode::CONFLICT, "{body}");
    }
    // Il paging non prende un numero di lotto, di slot o di interno.
    for number in ["700", "703", "102"] {
        let (status, _) = send(
            &app,
            json_request(
                "POST",
                "/api/v1/page-groups",
                &writer,
                group_body("tutti", number),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::CONFLICT, "{number}");
    }
    let (status, _) = send(
        &app,
        json_request(
            "POST",
            "/api/v1/page-groups",
            &writer,
            group_body("tutti", "800"),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let (status, _) = send(
        &app,
        json_request(
            "POST",
            "/api/v1/page-groups",
            &writer,
            group_body("tutti", "810"),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    // Un lotto non prende il numero del paging, né un gruppo la modifica.
    let (status, _) = send(
        &app,
        patch_request(
            "/api/v1/parking-lots/sala",
            &writer,
            lot_body("800", 701, 5),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    // Il proprio numero non è una collisione.
    let (status, _) = send(
        &app,
        patch_request(
            "/api/v1/parking-lots/sala",
            &writer,
            lot_body("700", 701, 5),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
}

#[tokio::test]
async fn shrink_or_delete_with_calls_is_refused_with_slots() {
    let f = fixture().await;
    let app = app(&f.state);
    let writer = cookie_for(
        &f.state,
        "acme",
        "w",
        &[(Module::Parking, Level::Scrittura)],
    )
    .await;
    let (status, _) = send(
        &app,
        json_request(
            "POST",
            "/api/v1/parking-lots",
            &writer,
            lot_with_name("sala", "700", 701, 5),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    // Una chiamata sul quarto slot, una consultazione sul quinto.
    assert!(
        claim_slot(
            &f.tenant.db,
            &parked("sala", 704, ParkState::Parked, "+393331234567", None, 60)
        )
        .await
        .unwrap()
    );
    assert!(
        claim_slot(
            &f.tenant.db,
            &parked("sala", 705, ParkState::Reserved, "", Some("101"), 60)
        )
        .await
        .unwrap()
    );
    let _ = reload_notified(&f.state).await;

    // Ridurre a tre slot toglie il 704 e il 705.
    let (status, body) = send(
        &app,
        patch_request(
            "/api/v1/parking-lots/sala",
            &writer,
            lot_body("700", 701, 3),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(
        json_of(&body)["error"]["users"],
        json!(["slot 704", "slot 705"])
    );
    // Spostare l'inizio toglie il 704: solo gli occupati tolti sono elencati.
    let (status, body) = send(
        &app,
        patch_request(
            "/api/v1/parking-lots/sala",
            &writer,
            lot_body("700", 705, 5),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(json_of(&body)["error"]["users"], json!(["slot 704"]));
    let (status, body) = send(
        &app,
        request("DELETE", "/api/v1/parking-lots/sala", &writer),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(
        json_of(&body)["error"]["users"],
        json!(["slot 704", "slot 705"])
    );
    // Nulla è cambiato né rigenerato.
    assert!(!reload_notified(&f.state).await);
    let (_, body) = send(&app, request("GET", "/api/v1/parking-lots/sala", &writer)).await;
    assert_eq!(json_of(&body)["slot_count"], 5);

    // Allargare, o ridurre senza toccare gli occupati, si può.
    let (status, _) = send(
        &app,
        patch_request(
            "/api/v1/parking-lots/sala",
            &writer,
            lot_body("700", 701, 5),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    for slot in [704, 705] {
        assert!(
            release_slot(&f.tenant.db, "sala", slot, &format!("PJSIP/ch-{slot}"))
                .await
                .unwrap()
        );
    }
    let (status, _) = send(
        &app,
        request("DELETE", "/api/v1/parking-lots/sala", &writer),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
}

#[tokio::test]
async fn live_shows_slot_caller_and_remaining() {
    let f = fixture().await;
    let app = app(&f.state);
    let writer = cookie_for(
        &f.state,
        "acme",
        "w",
        &[
            (Module::Parking, Level::Scrittura),
            (Module::PersonalData, Level::Lettura),
        ],
    )
    .await;
    let mut body = lot_with_name("sala", "700", 701, 5);
    body["timeout_s"] = json!(90);
    let (status, _) = send(
        &app,
        json_request("POST", "/api/v1/parking-lots", &writer, body),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);

    // Vuoto.
    let (status, body) = send(
        &app,
        request("GET", "/api/v1/parking-lots/sala/live", &writer),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let live = json_of(&body);
    assert_eq!(live["name"], "sala");
    assert_eq!(live["timeout_s"], 90);
    assert_eq!(live["slots"], json!([]));

    claim_slot(
        &f.tenant.db,
        &parked(
            "sala",
            703,
            ParkState::Parked,
            "+393331234567",
            Some("101"),
            60,
        ),
    )
    .await
    .unwrap();
    claim_slot(
        &f.tenant.db,
        &parked("sala", 701, ParkState::Parked, "102", None, -5),
    )
    .await
    .unwrap();
    claim_slot(
        &f.tenant.db,
        &parked("sala", 702, ParkState::Reserved, "", Some("103"), 60),
    )
    .await
    .unwrap();
    let (_, body) = send(
        &app,
        request("GET", "/api/v1/parking-lots/sala/live", &writer),
    )
    .await;
    let slots = json_of(&body)["slots"].as_array().unwrap().clone();
    assert_eq!(slots.len(), 3);
    // In ordine di slot.
    assert_eq!(slots[0]["slot"], 701);
    assert_eq!(slots[1]["slot"], 702);
    assert_eq!(slots[2]["slot"], 703);
    // Parcheggiata da 10 s, scade fra circa 60 s.
    assert_eq!(slots[2]["state"], "parked");
    assert_eq!(slots[2]["caller"], "+39 3331234567");
    assert_eq!(slots[2]["parked_by"], "101");
    let remaining = slots[2]["remaining_s"].as_u64().unwrap();
    assert!((58..=60).contains(&remaining), "{remaining}");
    let elapsed = slots[2]["parked_s"].as_u64().unwrap();
    assert!((10..=12).contains(&elapsed), "{elapsed}");
    // Già scaduta: zero, mai negativo.
    assert_eq!(slots[0]["remaining_s"], 0);
    // La consultazione non ha chiamante né tempo residuo.
    assert_eq!(slots[1]["state"], "reserved");
    assert!(slots[1]["caller"].is_null());
    assert!(slots[1]["remaining_s"].is_null());

    let (status, _) = send(
        &app,
        request("GET", "/api/v1/parking-lots/assente/live", &writer),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn live_masks_numbers_without_personal_data() {
    let f = fixture().await;
    let app = app(&f.state);
    let writer = cookie_for(
        &f.state,
        "acme",
        "w",
        &[(Module::Parking, Level::Scrittura)],
    )
    .await;
    let personal = cookie_for(
        &f.state,
        "acme",
        "p",
        &[
            (Module::Parking, Level::Elenco),
            (Module::PersonalData, Level::Lettura),
        ],
    )
    .await;
    let (status, _) = send(
        &app,
        json_request(
            "POST",
            "/api/v1/parking-lots",
            &writer,
            lot_with_name("sala", "700", 701, 5),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    claim_slot(
        &f.tenant.db,
        &parked(
            "sala",
            701,
            ParkState::Parked,
            "+393331234567",
            Some("101"),
            60,
        ),
    )
    .await
    .unwrap();
    claim_slot(
        &f.tenant.db,
        &parked("sala", 702, ParkState::Parked, "3396543210", None, 60),
    )
    .await
    .unwrap();
    claim_slot(
        &f.tenant.db,
        &parked("sala", 703, ParkState::Parked, "102", None, 60),
    )
    .await
    .unwrap();

    let (_, masked) = send(
        &app,
        request("GET", "/api/v1/parking-lots/sala/live", &writer),
    )
    .await;
    for raw in ["3331234567", "6543210", "333 1234 567"] {
        assert!(!masked.contains(raw), "{raw} in {masked}");
    }
    let slots = json_of(&masked)["slots"].as_array().unwrap().clone();
    assert_eq!(slots[0]["caller"], "+39 333 ••• •567");
    assert_eq!(slots[1]["caller"], "+39 339 ••• •210");
    // Un interno non è un dato personale.
    assert_eq!(slots[2]["caller"], "102");

    let (_, visible) = send(
        &app,
        request("GET", "/api/v1/parking-lots/sala/live", &personal),
    )
    .await;
    let slots = json_of(&visible)["slots"].as_array().unwrap().clone();
    assert_eq!(slots[0]["caller"], "+39 3331234567");
    assert_eq!(slots[1]["caller"], "+39 3396543210");
    assert_eq!(slots[2]["caller"], "102");
}

#[tokio::test]
async fn filter_requires_extensions_permission() {
    let f = fixture().await;
    let app = app(&f.state);
    let uri = "/api/v1/extensions/100/secretary-filter";
    let body = json!({ "secretaries": ["101", "102"], "strategy": "ordered", "ring_seconds": 25 });
    // Parking e Paging in scrittura non bastano.
    let others = cookie_for(
        &f.state,
        "acme",
        "o",
        &[
            (Module::Parking, Level::Scrittura),
            (Module::Paging, Level::Scrittura),
        ],
    )
    .await;
    let reader = cookie_for(
        &f.state,
        "acme",
        "r",
        &[(Module::Extensions, Level::Elenco)],
    )
    .await;
    let writer = cookie_for(
        &f.state,
        "acme",
        "w",
        &[(Module::Extensions, Level::Scrittura)],
    )
    .await;
    for cookie in [&others, &reader] {
        let (status, _) = send(&app, json_request("PUT", uri, cookie, body.clone())).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        let (status, _) = send(
            &app,
            json_request("PATCH", uri, cookie, json!({ "active": true })),
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        let (status, _) = send(&app, request("DELETE", uri, cookie)).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
    }
    let (status, _) = send(&app, request("GET", uri, &others)).await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    // Senza filtro: 404 nella v1 (prima 200 con `null`); poi lo scrive chi
    // ha Extensions: Scrittura.
    let (status, text) = send(&app, request("GET", uri, &reader)).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(json_of(&text)["error"]["code"], "not_found", "{text}");
    let (status, _) = send(&app, json_request("PUT", uri, &writer, body.clone())).await;
    assert_eq!(status, StatusCode::OK);
    assert!(reload_notified(&f.state).await);
    let (_, text) = send(&app, request("GET", uri, &reader)).await;
    let filter = json_of(&text);
    // La vista della v1 non ripete il numero dell'interno, già nel percorso.
    assert_eq!(filter["pass_extensions"], json!([]));
    assert_eq!(filter["secretaries"], json!(["101", "102"]));
    assert_eq!(filter["strategy"], "ordered");
    assert_eq!(filter["ring_seconds"], 25);
    assert_eq!(filter["active"], false);

    // Attiva dal pannello: AstDB e copia.
    let (status, _) = send(
        &app,
        json_request("PATCH", uri, &writer, json!({ "active": true })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        f.astdb.value("ygg/acme/secretary/100").as_deref(),
        Some("1")
    );
    let (_, text) = send(&app, request("GET", uri, &reader)).await;
    assert_eq!(json_of(&text)["active"], true);
    // Una modifica non cambia lo stato attivo.
    let (status, _) = send(&app, json_request("PUT", uri, &writer, body.clone())).await;
    assert_eq!(status, StatusCode::OK);
    let (_, text) = send(&app, request("GET", uri, &reader)).await;
    assert_eq!(json_of(&text)["active"], true);

    // Errori: segretaria inesistente 422, interno inesistente 404.
    let (status, _) = send(
        &app,
        json_request("PUT", uri, &writer, json!({ "secretaries": ["999"] })),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let (status, _) = send(
        &app,
        json_request(
            "PUT",
            "/api/v1/extensions/999/secretary-filter",
            &writer,
            body.clone(),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let (status, _) = send(&app, request("DELETE", uri, &writer)).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert_eq!(f.astdb.value("ygg/acme/secretary/100"), None);
    let (status, _) = send(&app, request("GET", uri, &reader)).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn filter_masks_pass_numbers_without_personal_data() {
    let f = fixture().await;
    let app = app(&f.state);
    let uri = "/api/v1/extensions/100/secretary-filter";
    let writer = cookie_for(
        &f.state,
        "acme",
        "w",
        &[(Module::Extensions, Level::Scrittura)],
    )
    .await;
    let reader = cookie_for(
        &f.state,
        "acme",
        "r",
        &[(Module::Extensions, Level::Elenco)],
    )
    .await;
    let personal = cookie_for(
        &f.state,
        "acme",
        "p",
        &[
            (Module::Extensions, Level::Elenco),
            (Module::PersonalData, Level::Lettura),
        ],
    )
    .await;
    let body = json!({
        "secretaries": ["101"],
        "pass_numbers": ["+393331234567", "_0331X."],
    });
    let (status, _) = send(&app, json_request("PUT", uri, &writer, body)).await;
    assert_eq!(status, StatusCode::OK);

    let (_, text) = send(&app, request("GET", uri, &reader)).await;
    assert_eq!(
        json_of(&text)["pass_numbers"],
        json!(["+39 333 ••• •567", "pattern nascosto"])
    );
    let (_, text) = send(&app, request("GET", uri, &personal)).await;
    assert_eq!(
        json_of(&text)["pass_numbers"],
        json!(["+393331234567", "_0331X."])
    );
}

#[tokio::test]
async fn tenants_are_isolated() {
    let f = fixture().await;
    let other = add_tenant(&f.state, "other").await;
    let app = app(&f.state);
    let acme = cookie_for(
        &f.state,
        "acme",
        "a",
        &[
            (Module::Parking, Level::Scrittura),
            (Module::Paging, Level::Scrittura),
            (Module::Extensions, Level::Scrittura),
        ],
    )
    .await;
    let outsider = cookie_for(
        &f.state,
        "other",
        "o",
        &[
            (Module::Parking, Level::Scrittura),
            (Module::Paging, Level::Scrittura),
            (Module::Extensions, Level::Scrittura),
        ],
    )
    .await;
    let (status, _) = send(
        &app,
        json_request(
            "POST",
            "/api/v1/parking-lots",
            &acme,
            lot_with_name("sala", "700", 701, 5),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let (status, _) = send(
        &app,
        json_request(
            "POST",
            "/api/v1/page-groups",
            &acme,
            group_body("tutti", "800"),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let (status, _) = send(
        &app,
        json_request(
            "PUT",
            "/api/v1/extensions/100/secretary-filter",
            &acme,
            json!({ "secretaries": ["101"] }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    claim_slot(
        &f.tenant.db,
        &parked("sala", 701, ParkState::Parked, "+393331234567", None, 60),
    )
    .await
    .unwrap();

    // L'altro tenant non vede nulla e non tocca nulla di acme.
    for uri in [
        "/api/v1/parking-lots/sala",
        "/api/v1/parking-lots/sala/live",
        "/api/v1/page-groups/tutti",
    ] {
        let (status, _) = send(&app, request("GET", uri, &outsider)).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{uri}");
    }
    for uri in ["/api/v1/parking-lots", "/api/v1/page-groups"] {
        let (status, text) = send(&app, request("GET", uri, &outsider)).await;
        assert_eq!(status, StatusCode::OK, "{uri}");
        assert_eq!(json_of(&text)["items"], json!([]), "{uri}");
    }
    // Il tenant viene dalla sessione: other non ha l'interno 100 e non vede
    // il filtro di acme (prima 200 con `null`).
    let (status, _) = send(
        &app,
        request("GET", "/api/v1/extensions/100/secretary-filter", &outsider),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = send(
        &app,
        request("DELETE", "/api/v1/parking-lots/sala", &outsider),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    // La sessione di un tenant non vale sull'altro: nella v1 il tenant
    // atteso va in `Yggdrasil-Tenant`.
    for tenant in ["other", "acme"] {
        let cookie = if tenant == "acme" { &outsider } else { &acme };
        let uri = "/api/v1/parking-lots";
        let (status, _) = send(&app, tenant_request("GET", uri, cookie, tenant)).await;
        assert!(
            matches!(
                status,
                StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN | StatusCode::NOT_FOUND
            ),
            "{tenant}: {status}"
        );
    }
    // Stessi nomi e numeri sono liberi nell'altro tenant.
    let (status, _) = send(
        &app,
        json_request(
            "POST",
            "/api/v1/parking-lots",
            &outsider,
            lot_with_name("sala", "700", 701, 5),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let (status, _) = send(
        &app,
        json_request(
            "POST",
            "/api/v1/page-groups",
            &outsider,
            group_body("tutti", "800"),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    // Le chiamate di acme non compaiono, e il lotto di other si cancella.
    let (_, text) = send(
        &app,
        request("GET", "/api/v1/parking-lots/sala/live", &outsider),
    )
    .await;
    assert_eq!(json_of(&text)["slots"], json!([]));
    let (status, _) = send(
        &app,
        request("DELETE", "/api/v1/parking-lots/sala", &outsider),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (_, text) = send(
        &app,
        request("GET", "/api/v1/parking-lots/sala/live", &acme),
    )
    .await;
    assert_eq!(json_of(&text)["slots"].as_array().unwrap().len(), 1);
    let _ = other;
}

#[test]
fn every_new_route_declares_its_permission() {
    let declared: std::collections::BTreeSet<&str> =
        inventory::iter::<yggdrasil_acl::PermissionDeclaration>
            .into_iter()
            .map(|declaration| declaration.route)
            .collect();
    for route in [
        // Pezzo 7b: parcheggio e paging nella v1, il `PUT` è un `PATCH`.
        "GET /api/v1/parking-lots",
        "GET /api/v1/parking-lots/{name}",
        "GET /api/v1/parking-lots/{name}/live",
        "POST /api/v1/parking-lots",
        "PATCH /api/v1/parking-lots/{name}",
        "DELETE /api/v1/parking-lots/{name}",
        "GET /api/v1/page-groups",
        "GET /api/v1/page-groups/{name}",
        "POST /api/v1/page-groups",
        "PATCH /api/v1/page-groups/{name}",
        "DELETE /api/v1/page-groups/{name}",
        "GET /api/v1/extensions/{number}/secretary-filter",
        "PUT /api/v1/extensions/{number}/secretary-filter",
        "DELETE /api/v1/extensions/{number}/secretary-filter",
        // Lo stato attivo è il `PATCH` del filtro.
        "PATCH /api/v1/extensions/{number}/secretary-filter",
    ] {
        assert!(declared.contains(route), "{route}");
    }
}
