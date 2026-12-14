//! Rubrica condivisa nella v1 (`/api/v1/contacts`, spec Fase 4 §11.1) e
//! servizi: permessi per livello (200/201/204, 401, 403), elenco a cursore
//! senza email e note, duplicati, validazione con il campo, cancellazione
//! multipla, ricerca del nome, esportazione e importazione (anteprima, tutto
//! o niente con `import_rejected`, 413 col corpo unico), rigenerazione solo
//! al passaggio da vuota a piena, impostazioni, rekey al cambio di Paese, log
//! e audit senza dati personali, isolamento dei tenant e scritture di
//! un'applicazione con il suo attore. Convertiti dai casi della REST di
//! prima (`contacts_api`). Con MongoDB: sotto `flock`.

use crate::api_v1_bearer::app_with_token;
use crate::common;
use crate::users_service;

use axum::Router;
use axum::http::{HeaderMap, StatusCode, header};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use tower::ServiceExt;
use yggdrasil_acl::{GrantEntry, Level, Module, Role, assign_roles};
use yggdrasil_db::{TenantDocument, TenantSlug, TenantStatus};
use yggdrasil_server::services::{audit, cdr};
use yggdrasil_server::{AppState, TenantContext};
use yggdrasil_telephony::contacts::ContactStore;

const JSON: &str = "application/json";
const CSV: &str = "text/csv";

async fn state(mongo: &common::TestMongo, config_dir: &std::path::Path) -> AppState {
    AppState {
        contacts_lookup: Default::default(),
        tftp: Default::default(),
        mongo: Arc::new(
            yggdrasil_db::MongoContext::connect(&mongo.uri)
                .await
                .unwrap(),
        ),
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
        asterisk_config_dir: config_dir.to_path_buf(),
        asterisk_data_dir: config_dir.to_path_buf(),
        asterisk_control: yggdrasil_asterisk_supervisor::control_channel().0,
        sip_tls: Default::default(),
        provisioning: Default::default(),
    }
}

async fn setup_tenant(state: &AppState, tenant: &str) {
    state
        .mongo
        .control()
        .collection::<TenantDocument>("tenants")
        .insert_one(TenantDocument {
            slug: tenant.to_string(),
            display_name: tenant.to_string(),
            status: TenantStatus::Active,
            created_at: mongodb::bson::DateTime::now(),
        })
        .await
        .unwrap();
    let slug = TenantSlug::parse(tenant).unwrap();
    yggdrasil_db::apply_pending(
        &state.mongo.tenant(&slug),
        &yggdrasil_telephony::TELEPHONY_MIGRATIONS,
    )
    .await
    .unwrap();
}

/// Cookie firmato `<slug>.<token>` della v1.
fn cookie(state: &AppState, slug: &TenantSlug, token: &str) -> String {
    let jar = axum_extra::extract::cookie::SignedCookieJar::new(state.key.clone()).add(
        axum_extra::extract::cookie::Cookie::new(
            yggdrasil_server::auth::SESSION_COOKIE_NAME,
            yggdrasil_auth::session::session_cookie_value(slug, token),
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

async fn add_user(state: &AppState, tenant: &str, user_id: &str, level: Option<Level>) -> String {
    let slug = TenantSlug::parse(tenant).unwrap();
    let db = state.mongo.tenant(&slug);
    let role = format!("role-{user_id}");
    db.collection::<Role>("roles")
        .insert_one(Role {
            slug: role.clone(),
            name: role.clone(),
            description: None,
            priority: 10,
            is_system: false,
            grants: level
                .map(|level| {
                    vec![GrantEntry {
                        module: Module::Contacts,
                        level,
                    }]
                })
                .unwrap_or_default(),
        })
        .await
        .unwrap();
    assign_roles(&state.mongo, &slug, user_id, vec![role])
        .await
        .unwrap();
    common::ensure_user(&db, user_id).await;
    let session = yggdrasil_auth::session::create_session(
        &db,
        yggdrasil_auth::session::TENANT_SESSIONS_COLLECTION,
        user_id,
        std::time::Duration::from_secs(3600),
    )
    .await
    .unwrap();
    cookie(state, &slug, &session.token)
}

fn app(state: &AppState) -> Router {
    yggdrasil_server::api_v1::router(state.clone())
}

fn tenant(state: &AppState, slug: &str) -> TenantContext {
    let slug = TenantSlug::parse(slug).unwrap();
    let db = state.mongo.tenant(&slug);
    TenantContext { slug, db }
}

pub(crate) struct Reply {
    pub status: StatusCode,
    pub headers: HeaderMap,
    pub bytes: Vec<u8>,
}

impl Reply {
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.bytes).to_string()
    }
    pub fn json(&self) -> Value {
        serde_json::from_slice(&self.bytes).unwrap_or(Value::Null)
    }
    pub fn code(&self) -> String {
        self.json()["error"]["code"]
            .as_str()
            .unwrap_or("")
            .to_string()
    }
    pub fn field(&self) -> String {
        self.json()["error"]["field"]
            .as_str()
            .unwrap_or("")
            .to_string()
    }
}

/// Richiesta con le intestazioni `headers` (una vuota non si manda) e il
/// corpo, se c'è.
pub(crate) async fn send_with(
    router: &Router,
    method: &str,
    uri: &str,
    headers: &[(header::HeaderName, String)],
    body: Option<(&str, Vec<u8>)>,
) -> Reply {
    let mut request = axum::http::Request::builder().method(method).uri(uri);
    for (name, value) in headers {
        if !value.is_empty() {
            request = request.header(name, value);
        }
    }
    let request = match body {
        Some((content_type, body)) => request
            .header(header::CONTENT_TYPE, content_type)
            .body(axum::body::Body::from(body)),
        None => request.body(axum::body::Body::empty()),
    }
    .unwrap();
    let response = router.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let headers = response.headers().clone();
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap()
        .to_vec();
    Reply {
        status,
        headers,
        bytes,
    }
}

async fn send_raw(
    router: &Router,
    method: &str,
    uri: &str,
    cookie: &str,
    body: Option<(&str, Vec<u8>)>,
) -> Reply {
    send_with(
        router,
        method,
        uri,
        &[(header::COOKIE, cookie.to_string())],
        body,
    )
    .await
}

async fn send(
    router: &Router,
    method: &str,
    uri: &str,
    cookie: &str,
    body: Option<Value>,
) -> Reply {
    send_raw(
        router,
        method,
        uri,
        cookie,
        body.map(|b| (JSON, b.to_string().into_bytes())),
    )
    .await
}

async fn reloaded(state: &AppState) -> bool {
    tokio::time::timeout(
        std::time::Duration::from_millis(200),
        state.asterisk_reload.notified(),
    )
    .await
    .is_ok()
}

struct Fixture {
    _mongo: common::TestMongo,
    _tmp: tempfile::TempDir,
    state: AppState,
    router: Router,
    admin: String,
}

async fn fixture() -> Fixture {
    let tmp = tempfile::tempdir().unwrap();
    let mongo = common::start().await;
    let state = state(&mongo, tmp.path()).await;
    setup_tenant(&state, "acme").await;
    let admin = add_user(&state, "acme", "admin", Some(Level::Scrittura)).await;
    let router = app(&state);
    Fixture {
        _mongo: mongo,
        _tmp: tmp,
        state,
        router,
        admin,
    }
}

fn mario() -> Value {
    json!({
        "first_name": "Mario", "last_name": "Rossi", "company": "ACME",
        "email": "mario@acme.it", "notes": "cliente storico",
        "numbers": [{"type": "ufficio", "number": "02 1234 5678"},
                    {"type": "cellulare", "number": "+39 333 1234567"}],
    })
}

async fn create(fx: &Fixture, body: Value) -> Reply {
    send(
        &fx.router,
        "POST",
        "/api/v1/contacts",
        &fx.admin,
        Some(body),
    )
    .await
}

#[tokio::test]
async fn contacts_200_401_403_per_route() {
    let fx = fixture().await;
    let none = add_user(&fx.state, "acme", "none", None).await;
    let elenco = add_user(&fx.state, "acme", "elenco", Some(Level::Elenco)).await;
    let lettura = add_user(&fx.state, "acme", "lettura", Some(Level::Lettura)).await;
    let id = create(&fx, mario()).await.json()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let csv = b"Nome;Cognome\r\nAnna;Bianchi\r\n".to_vec();
    type Route = (
        &'static str,
        String,
        Level,
        StatusCode,
        Option<(&'static str, Vec<u8>)>,
    );
    let routes: Vec<Route> = vec![
        (
            "GET",
            "/api/v1/contacts".into(),
            Level::Elenco,
            StatusCode::OK,
            None,
        ),
        (
            "GET",
            "/api/v1/contacts/lookup?number=0212345678".into(),
            Level::Elenco,
            StatusCode::OK,
            None,
        ),
        (
            "GET",
            format!("/api/v1/contacts/{id}"),
            Level::Lettura,
            StatusCode::OK,
            None,
        ),
        (
            "GET",
            "/api/v1/contacts/export".into(),
            Level::Lettura,
            StatusCode::OK,
            None,
        ),
        (
            "GET",
            "/api/v1/contacts/settings".into(),
            Level::Lettura,
            StatusCode::OK,
            None,
        ),
        (
            "POST",
            "/api/v1/contacts".into(),
            Level::Scrittura,
            StatusCode::CREATED,
            Some((JSON, mario().to_string().into_bytes())),
        ),
        (
            "PATCH",
            format!("/api/v1/contacts/{id}"),
            Level::Scrittura,
            StatusCode::OK,
            Some((JSON, b"{}".to_vec())),
        ),
        (
            "POST",
            "/api/v1/contacts/bulk-delete".into(),
            Level::Scrittura,
            StatusCode::OK,
            Some((JSON, br#"{"ids":[]}"#.to_vec())),
        ),
        (
            "POST",
            "/api/v1/contacts/import?mode=aggiungi&dry_run=true".into(),
            Level::Scrittura,
            StatusCode::OK,
            Some((CSV, csv)),
        ),
        (
            "PUT",
            "/api/v1/contacts/settings".into(),
            Level::Scrittura,
            StatusCode::OK,
            Some((JSON, br#"{"caller_name":"sempre"}"#.to_vec())),
        ),
        (
            "DELETE",
            format!("/api/v1/contacts/{id}"),
            Level::Scrittura,
            StatusCode::NO_CONTENT,
            None,
        ),
    ];
    assert_eq!(routes.len(), 11, "le undici rotte di spec §11.1");
    for (method, uri, needed, ok, body) in routes {
        let r = send_raw(&fx.router, method, &uri, "", body.clone()).await;
        assert_eq!(r.status, StatusCode::UNAUTHORIZED, "{method} {uri} anonimo");
        assert_eq!(r.code(), "unauthenticated", "{method} {uri}");
        let r = send_raw(&fx.router, method, &uri, &none, body.clone()).await;
        assert_eq!(
            r.status,
            StatusCode::FORBIDDEN,
            "{method} {uri} senza modulo"
        );
        assert_eq!(r.code(), "forbidden");
        for (cookie, level) in [(&elenco, Level::Elenco), (&lettura, Level::Lettura)] {
            let r = send_raw(&fx.router, method, &uri, cookie, body.clone()).await;
            if level < needed {
                assert_eq!(r.status, StatusCode::FORBIDDEN, "{method} {uri} {level:?}");
                assert_eq!(r.code(), "forbidden");
            } else {
                assert_eq!(r.status, ok, "{method} {uri} {level:?}: {}", r.text());
            }
        }
        let r = send_raw(&fx.router, method, &uri, &fx.admin, body).await;
        assert_eq!(r.status, ok, "{method} {uri} scrittura: {}", r.text());
    }
}

#[tokio::test]
async fn elenco_hides_email_and_notes() {
    let fx = fixture().await;
    let elenco = add_user(&fx.state, "acme", "elenco", Some(Level::Elenco)).await;
    let created = create(&fx, mario()).await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.text());
    let list = send(&fx.router, "GET", "/api/v1/contacts", &elenco, None).await;
    assert_eq!(list.status, StatusCode::OK);
    let body = list.json();
    assert_eq!(body["items"].as_array().unwrap().len(), 1);
    assert!(body["next_cursor"].is_null());
    assert!(body.get("total").is_none() && body.get("page").is_none());
    let item = &body["items"][0];
    assert_eq!(item["label"], "Mario Rossi");
    assert_eq!(item["numbers"][0]["type"], "ufficio");
    let text = list.text();
    assert!(
        !text.contains("mario@acme.it") && !text.contains("storico"),
        "{text}"
    );
    assert!(item.get("email").is_none() && item.get("notes").is_none());
    let id = item["id"].as_str().unwrap();
    let detail = send(
        &fx.router,
        "GET",
        &format!("/api/v1/contacts/{id}"),
        &fx.admin,
        None,
    )
    .await;
    let d = detail.json();
    assert_eq!(d["email"], "mario@acme.it");
    assert_eq!(d["numbers"][1]["e164"], "+393331234567");
    assert!(d["created_at"].is_string() && d["updated_at"].is_string());
    let bad = send(&fx.router, "GET", "/api/v1/contacts/xyz", &fx.admin, None).await;
    assert_eq!(bad.status, StatusCode::NOT_FOUND);
    assert_eq!(bad.code(), "not_found");
}

#[tokio::test]
async fn create_returns_duplicates() {
    let fx = fixture().await;
    let first = create(&fx, mario()).await.json();
    assert_eq!(first["duplicates"], json!([]));
    let second = create(
        &fx,
        json!({"first_name": "Anna", "numbers": [{"type": "casa", "number": "+39 02 12345678"}]}),
    )
    .await;
    assert_eq!(second.status, StatusCode::CREATED);
    let dup = &second.json()["duplicates"];
    assert_eq!(dup.as_array().unwrap().len(), 1, "{dup}");
    assert_eq!(dup[0]["id"], first["id"]);
    assert_eq!(dup[0]["label"], "Mario Rossi");
    assert_eq!(dup[0]["number"], "02 1234 5678");
    // Anche la modifica li segnala.
    let id = second.json()["id"].as_str().unwrap().to_string();
    let patch = send(
        &fx.router,
        "PATCH",
        &format!("/api/v1/contacts/{id}"),
        &fx.admin,
        Some(json!({"notes": "x"})),
    )
    .await;
    assert_eq!(patch.status, StatusCode::OK);
    assert_eq!(patch.json()["duplicates"].as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn patch_without_numbers_keeps_them() {
    let fx = fixture().await;
    let id = create(&fx, mario()).await.json()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let uri = format!("/api/v1/contacts/{id}");
    let patch = send(
        &fx.router,
        "PATCH",
        &uri,
        &fx.admin,
        Some(json!({"company": ""})),
    )
    .await;
    assert_eq!(patch.status, StatusCode::OK, "{}", patch.text());
    let body = patch.json();
    assert_eq!(body["company"], "");
    assert_eq!(body["first_name"], "Mario");
    assert_eq!(body["numbers"].as_array().unwrap().len(), 2);
    let patch = send(
        &fx.router,
        "PATCH",
        &uri,
        &fx.admin,
        Some(json!({"numbers": []})),
    )
    .await;
    assert_eq!(patch.json()["numbers"], json!([]));
}

#[tokio::test]
async fn validation_errors_name_the_field() {
    let fx = fixture().await;
    let r = create(&fx, json!({"email": "a@b.it"})).await;
    assert_eq!(r.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(r.code(), "validation");
    assert_eq!(
        r.json()["error"]["message"],
        "Serve un nome, un cognome o un'azienda"
    );
    assert!(r.json()["error"]["field"].is_string());
    let r = create(
        &fx,
        json!({"first_name": "A", "email": "senza-chiocciola",
               "numbers": [{"type": "ufficio", "number": "123"}]}),
    )
    .await;
    assert_eq!(r.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(r.field(), "email");
    let r = create(
        &fx,
        json!({"first_name": "A", "numbers": [{"type": "ufficio", "number": "abc"}]}),
    )
    .await;
    assert_eq!(r.field(), "numbers");
    let r = create(
        &fx,
        json!({"first_name": "A", "numbers": [
            {"type": "ufficio", "number": "0212345678"},
            {"type": "casa", "number": "02-1234-5678"}]}),
    )
    .await;
    assert_eq!(r.status, StatusCode::UNPROCESSABLE_ENTITY, "{}", r.text());
    assert_eq!(r.field(), "numbers");
    // Un corpo con un tipo sbagliato: validazione sul campo.
    let r = create(&fx, json!({"first_name": 3})).await;
    assert_eq!(r.status, StatusCode::UNPROCESSABLE_ENTITY, "{}", r.text());
    assert_eq!(r.field(), "first_name");
}

#[tokio::test]
async fn bulk_delete_limit_and_audit() {
    let fx = fixture().await;
    let mut ids = Vec::new();
    for name in ["Uno", "Due", "Tre"] {
        ids.push(
            create(&fx, json!({"first_name": name})).await.json()["id"]
                .as_str()
                .unwrap()
                .to_string(),
        );
    }
    let many: Vec<String> = (0..1001).map(|_| ids[0].clone()).collect();
    let r = send(
        &fx.router,
        "POST",
        "/api/v1/contacts/bulk-delete",
        &fx.admin,
        Some(json!({"ids": many})),
    )
    .await;
    assert_eq!(r.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(r.field(), "ids");
    let r = send(
        &fx.router,
        "POST",
        "/api/v1/contacts/bulk-delete",
        &fx.admin,
        Some(json!({"ids": [ids[0], ids[1]]})),
    )
    .await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(r.json()["deleted"], 2);
    let one = send(
        &fx.router,
        "DELETE",
        &format!("/api/v1/contacts/{}", ids[2]),
        &fx.admin,
        None,
    )
    .await;
    assert_eq!(one.status, StatusCode::NO_CONTENT);
    let again = send(
        &fx.router,
        "DELETE",
        &format!("/api/v1/contacts/{}", ids[2]),
        &fx.admin,
        None,
    )
    .await;
    assert_eq!(again.status, StatusCode::NOT_FOUND);
    let entries = audit::list(&tenant(&fx.state, "acme").db).await.unwrap();
    let actions: Vec<(&str, &str)> = entries
        .iter()
        .map(|e| (e.action.as_str(), e.subject.as_str()))
        .collect();
    assert!(actions.contains(&("contacts.delete", "2")), "{actions:?}");
    assert!(
        actions.contains(&("contact.delete", ids[2].as_str())),
        "{actions:?}"
    );
    assert!(entries.iter().all(|e| e.user == "admin"));
}

#[tokio::test]
async fn lookup_reports_match_and_name() {
    let fx = fixture().await;
    let elenco = add_user(&fx.state, "acme", "elenco", Some(Level::Elenco)).await;
    let id = create(&fx, mario()).await.json()["id"].clone();
    let r = send(
        &fx.router,
        "GET",
        "/api/v1/contacts/lookup?number=%2B39%2002%201234%205678",
        &elenco,
        None,
    )
    .await;
    assert_eq!(r.status, StatusCode::OK);
    let body = r.json();
    assert_eq!(body["match"]["id"], id);
    assert_eq!(body["match"]["label"], "Mario Rossi");
    assert_eq!(body["name"], "Mario Rossi");
    // Spec §11.1: solo `match` e `name`.
    assert!(body.get("keys").is_none(), "{body}");
    let r = send(
        &fx.router,
        "GET",
        "/api/v1/contacts/lookup?number=0299999999",
        &elenco,
        None,
    )
    .await;
    assert!(r.json()["match"].is_null() && r.json()["name"].is_null());
    let before = audit::list(&tenant(&fx.state, "acme").db)
        .await
        .unwrap()
        .len();
    assert_eq!(before, 1, "solo la creazione: lookup non scrive audit");
}

#[tokio::test]
async fn export_csv_headers_and_filter() {
    let fx = fixture().await;
    create(&fx, mario()).await;
    create(&fx, json!({"first_name": "Anna", "last_name": "Bianchi", "numbers": [{"type": "casa", "number": "0611111111"}]})).await;
    let r = send(
        &fx.router,
        "GET",
        "/api/v1/contacts/export",
        &fx.admin,
        None,
    )
    .await;
    assert_eq!(r.status, StatusCode::OK);
    let disposition = r.headers[header::CONTENT_DISPOSITION].to_str().unwrap();
    assert!(
        disposition.starts_with("attachment; filename=\"rubrica-acme-")
            && disposition.ends_with(".csv\""),
        "{disposition}"
    );
    assert!(
        r.headers[header::CONTENT_TYPE]
            .to_str()
            .unwrap()
            .starts_with("text/csv")
    );
    assert!(r.bytes.starts_with(&[0xEF, 0xBB, 0xBF]));
    let text = r.text();
    assert!(
        text.contains("ID;Nome;Cognome;Azienda;Email;Ufficio;Cellulare;Casa;Fax;Altro;Note\r\n")
    );
    assert!(text.contains("Mario") && text.contains("Anna"));
    let r = send(
        &fx.router,
        "GET",
        "/api/v1/contacts/export?q=bianchi",
        &fx.admin,
        None,
    )
    .await;
    let text = r.text();
    assert!(text.contains("Anna") && !text.contains("Mario"), "{text}");
    let entries = audit::list(&tenant(&fx.state, "acme").db).await.unwrap();
    let subjects: Vec<&str> = entries
        .iter()
        .filter(|e| e.action == "contacts.export")
        .map(|e| e.subject.as_str())
        .collect();
    assert_eq!(subjects, ["2 righe, tutta", "1 righe, con filtro"]);
    assert!(
        entries
            .iter()
            .filter(|e| e.action == "contacts.export")
            .all(|e| e.user == "admin")
    );
}

fn csv(rows: &[&str]) -> Vec<u8> {
    let mut text = String::from("Nome;Cognome;Ufficio\r\n");
    for row in rows {
        text.push_str(row);
        text.push_str("\r\n");
    }
    text.into_bytes()
}

async fn import(fx: &Fixture, query: &str, body: Vec<u8>) -> Reply {
    send_raw(
        &fx.router,
        "POST",
        &format!("/api/v1/contacts/import?{query}"),
        &fx.admin,
        Some((CSV, body)),
    )
    .await
}

async fn count(fx: &Fixture) -> u64 {
    ContactStore::shared(&tenant(&fx.state, "acme").db)
        .count()
        .await
        .unwrap()
}

#[tokio::test]
async fn import_dry_run_writes_nothing() {
    let fx = fixture().await;
    let r = import(
        &fx,
        "mode=aggiungi&dry_run=true",
        csv(&["Anna;Bianchi;0611111111", "Luca;Verdi;0622222222"]),
    )
    .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    assert_eq!(r.json()["created"], 2);
    assert_eq!(count(&fx).await, 0);
    assert!(!reloaded(&fx.state).await);
    let r = import(
        &fx,
        "mode=aggiungi&dry_run=true",
        csv(&["Anna;Bianchi;abc"]),
    )
    .await;
    assert_eq!(r.status, StatusCode::OK, "anteprima con errori: 200");
    assert_eq!(r.json()["errors"].as_array().unwrap().len(), 1);
    let entries = audit::list(&tenant(&fx.state, "acme").db).await.unwrap();
    assert!(entries.is_empty());
}

#[tokio::test]
async fn import_is_all_or_nothing() {
    let fx = fixture().await;
    let r = import(
        &fx,
        "mode=aggiungi",
        csv(&["Anna;Bianchi;0611111111", "Luca;Verdi;abc", ";;"]),
    )
    .await;
    assert_eq!(r.status, StatusCode::UNPROCESSABLE_ENTITY, "{}", r.text());
    assert_eq!(r.code(), "import_rejected");
    let rows = r.json()["error"]["rows"].clone();
    assert_eq!(rows[0]["row"], 3);
    assert!(rows[0]["column"].is_string() && rows[0]["message"].is_string());
    assert_eq!(count(&fx).await, 0);
    assert!(
        audit::list(&tenant(&fx.state, "acme").db)
            .await
            .unwrap()
            .is_empty()
    );
    let r = import(&fx, "mode=aggiungi", b"Nome;Cognome\r\n".to_vec()).await;
    assert_eq!(r.status, StatusCode::UNPROCESSABLE_ENTITY);
    // Corpo vuoto: 422 su `file`.
    let r = import(&fx, "mode=aggiungi", Vec::new()).await;
    assert_eq!(r.status, StatusCode::UNPROCESSABLE_ENTITY, "{}", r.text());
    assert_eq!(r.code(), "validation");
    assert_eq!(r.field(), "file");
    // Senza `mode`: errore di validazione della query.
    let r = import(&fx, "dry_run=true", csv(&["Anna;Bianchi;0611111111"])).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST, "{}", r.text());
    assert_eq!(r.code(), "validation");
}

#[tokio::test]
async fn import_aggiungi_and_sostituisci_counts_and_audit() {
    let fx = fixture().await;
    let r = import(
        &fx,
        "mode=aggiungi",
        csv(&["Anna;Bianchi;0611111111", "Luca;Verdi;0622222222"]),
    )
    .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    assert_eq!(
        (r.json()["created"].clone(), r.json()["updated"].clone()),
        (json!(2), json!(0))
    );
    assert!(reloaded(&fx.state).await, "da vuota a piena rigenera");
    let export = send(
        &fx.router,
        "GET",
        "/api/v1/contacts/export",
        &fx.admin,
        None,
    )
    .await
    .text();
    let anna_id = export
        .lines()
        .find(|l| l.contains("Anna"))
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .trim_start_matches('\u{feff}')
        .to_string();
    // aggiungi: l'ID esistente si aggiorna, il resto si crea.
    let body = format!(
        "ID;Nome;Cognome;Ufficio\r\n{anna_id};Anna;Neri;0611111111\r\n;Piero;Gialli;0633333333\r\n"
    );
    let r = import(&fx, "mode=aggiungi", body.clone().into_bytes()).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    assert_eq!(
        (
            r.json()["created"].clone(),
            r.json()["updated"].clone(),
            r.json()["deleted"].clone()
        ),
        (json!(1), json!(1), json!(0))
    );
    assert_eq!(count(&fx).await, 3);
    // sostituisci: restano i due del file, gli altri si tolgono.
    let r = import(&fx, "mode=sostituisci", body.into_bytes()).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    assert_eq!(
        (
            r.json()["created"].clone(),
            r.json()["updated"].clone(),
            r.json()["deleted"].clone()
        ),
        (json!(1), json!(1), json!(2))
    );
    assert_eq!(count(&fx).await, 2);
    let entries = audit::list(&tenant(&fx.state, "acme").db).await.unwrap();
    let imports: Vec<&str> = entries
        .iter()
        .filter(|e| e.action == "contacts.import")
        .map(|e| e.subject.as_str())
        .collect();
    assert_eq!(imports[0], "aggiungi: 2 nuovi, 0 aggiornati");
    assert_eq!(imports[1], "aggiungi: 1 nuovi, 1 aggiornati");
    assert_eq!(imports[2], "sostituisci: 1 nuovi, 1 aggiornati, 2 tolti");
    let r = import(&fx, "mode=sostituisci", csv(&["Z;Z;0600000000"])).await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(count(&fx).await, 1);
}

#[tokio::test]
async fn import_too_large_413_json() {
    let fx = fixture().await;
    let mut body = b"Nome;Cognome\r\n".to_vec();
    body.resize(6 * 1024 * 1024, b'a');
    let r = import(&fx, "mode=aggiungi", body).await;
    assert_eq!(r.status, StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(r.code(), "validation", "{}", r.text());
    assert_eq!(r.field(), "file");
    assert!(
        r.headers[header::CONTENT_TYPE]
            .to_str()
            .unwrap()
            .starts_with("application/json")
    );
    assert_eq!(count(&fx).await, 0);
}

#[tokio::test]
async fn regeneration_only_on_zero_crossing_and_mode() {
    let fx = fixture().await;
    let a = create(&fx, json!({"first_name": "Uno"})).await.json()["id"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(reloaded(&fx.state).await, "primo contatto");
    let b = create(&fx, json!({"first_name": "Due"})).await.json()["id"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(!reloaded(&fx.state).await, "secondo contatto");
    send(
        &fx.router,
        "PATCH",
        &format!("/api/v1/contacts/{b}"),
        &fx.admin,
        Some(json!({"notes": "x"})),
    )
    .await;
    assert!(!reloaded(&fx.state).await, "modifica");
    send(
        &fx.router,
        "DELETE",
        &format!("/api/v1/contacts/{a}"),
        &fx.admin,
        None,
    )
    .await;
    assert!(!reloaded(&fx.state).await, "ne resta uno");
    send(
        &fx.router,
        "POST",
        "/api/v1/contacts/bulk-delete",
        &fx.admin,
        Some(json!({"ids": [b]})),
    )
    .await;
    assert!(
        reloaded(&fx.state).await,
        "cancellazione multipla dell'ultimo"
    );
    let put = |mode: &'static str| {
        let fx = &fx;
        async move {
            send(
                &fx.router,
                "PUT",
                "/api/v1/contacts/settings",
                &fx.admin,
                Some(json!({"caller_name": mode})),
            )
            .await
        }
    };
    assert_eq!(put("se_manca").await.status, StatusCode::OK);
    assert!(!reloaded(&fx.state).await, "sempre -> se_manca");
    // Senza contatti il nome dalla rubrica è già spento: la configurazione
    // non cambia, e solo un file mancante mostra la rigenerazione (T-01).
    crate::config_v1::expect_regeneration(&fx.state);
    put("mai").await;
    assert!(reloaded(&fx.state).await, "verso mai");
    put("mai").await;
    assert!(!reloaded(&fx.state).await, "mai -> mai");
    crate::config_v1::expect_regeneration(&fx.state);
    put("sempre").await;
    assert!(reloaded(&fx.state).await, "da mai");
    let id = create(&fx, json!({"first_name": "Tre"})).await.json()["id"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(reloaded(&fx.state).await);
    send(
        &fx.router,
        "DELETE",
        &format!("/api/v1/contacts/{id}"),
        &fx.admin,
        None,
    )
    .await;
    assert!(reloaded(&fx.state).await, "cancellazione dell'ultimo");
}

#[tokio::test]
async fn settings_get_and_put() {
    let fx = fixture().await;
    let r = send(
        &fx.router,
        "GET",
        "/api/v1/contacts/settings",
        &fx.admin,
        None,
    )
    .await;
    let body = r.json();
    assert_eq!(body["caller_name"], "sempre");
    for key in ["active", "hits", "misses", "refused", "errors", "last_hit"] {
        assert!(body["lookup"].get(key).is_some(), "{key}");
    }
    assert_eq!(body["lookup"]["active"], false);
    let r = send(
        &fx.router,
        "PUT",
        "/api/v1/contacts/settings",
        &fx.admin,
        Some(json!({"caller_name": "se_manca"})),
    )
    .await;
    assert_eq!(r.status, StatusCode::OK);
    let r = send(
        &fx.router,
        "GET",
        "/api/v1/contacts/settings",
        &fx.admin,
        None,
    )
    .await;
    assert_eq!(r.json()["caller_name"], "se_manca");
    let entries = audit::list(&tenant(&fx.state, "acme").db).await.unwrap();
    assert_eq!(entries[0].action, "contacts.settings");
    assert_eq!(entries[0].subject, "se_manca");
    let r = send(
        &fx.router,
        "PUT",
        "/api/v1/contacts/settings",
        &fx.admin,
        Some(json!({"caller_name": "boh"})),
    )
    .await;
    assert!(r.status.is_client_error());
    assert_eq!(r.code(), "validation");
    assert_eq!(r.field(), "caller_name");
}

#[tokio::test]
async fn country_change_rekeys() {
    let fx = fixture().await;
    let ctx = tenant(&fx.state, "acme");
    let current = cdr::settings_get(&fx.state, &ctx).await.unwrap();
    let mut it = current.clone();
    it.default_country = "IT".into();
    cdr::settings_update(&fx.state, &ctx, it.clone())
        .await
        .unwrap();
    let id = create(
        &fx,
        json!({"first_name": "A", "numbers": [{"type": "ufficio", "number": "0212345678"}]}),
    )
    .await
    .json()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let store = ContactStore::shared(&ctx.db);
    let oid = mongodb::bson::oid::ObjectId::parse_str(&id).unwrap();
    let key_it = store.get(oid).await.unwrap().unwrap().numbers[0]
        .key
        .clone();
    assert_eq!(key_it, "+390212345678");
    let mut gb = it;
    gb.default_country = "GB".into();
    cdr::settings_update(&fx.state, &ctx, gb).await.unwrap();
    let key_gb = store.get(oid).await.unwrap().unwrap().numbers[0]
        .key
        .clone();
    assert_eq!(
        key_gb,
        yggdrasil_telephony::contacts::number_key("0212345678", "GB").unwrap()
    );
    assert_ne!(key_gb, key_it);
}

#[derive(Clone, Default)]
struct Logs(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for Logs {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for Logs {
    type Writer = Logs;
    fn make_writer(&'a self) -> Self::Writer {
        self.clone()
    }
}

#[tokio::test]
async fn logs_and_audit_carry_no_contact_data() {
    let logs = Logs::default();
    let subscriber = tracing_subscriber::fmt()
        .with_writer(logs.clone())
        .with_ansi(false)
        .without_time()
        .with_max_level(tracing::Level::TRACE)
        .finish();
    tracing::subscriber::set_global_default(subscriber).expect("un solo subscriber globale");
    let fx = fixture().await;
    let body = json!({
        "first_name": "Zorbaqwx", "last_name": "Quuxmarker", "company": "Frobnitz",
        "email": "zorba@qwx-mail.it", "notes": "nota-segretissima",
        "numbers": [{"type": "ufficio", "number": "0287654321"}],
    });
    let created = create(&fx, body.clone()).await;
    let id = created.json()["id"].as_str().unwrap().to_string();
    create(&fx, body).await;
    create(&fx, json!({"first_name": "Zorbaqwx", "email": "zorba@qwx-mail.it", "numbers": [{"type": "ufficio", "number": "xx0287654321"}]})).await;
    send(
        &fx.router,
        "PATCH",
        &format!("/api/v1/contacts/{id}"),
        &fx.admin,
        Some(json!({"last_name": "Quuxmarker2"})),
    )
    .await;
    send(
        &fx.router,
        "GET",
        "/api/v1/contacts?q=zorbaqwx",
        &fx.admin,
        None,
    )
    .await;
    send(
        &fx.router,
        "GET",
        "/api/v1/contacts/lookup?number=0287654321",
        &fx.admin,
        None,
    )
    .await;
    send(
        &fx.router,
        "GET",
        "/api/v1/contacts/export",
        &fx.admin,
        None,
    )
    .await;
    import(&fx, "mode=aggiungi", b"Nome;Cognome;Ufficio\r\nZorbaqwx;Quuxmarker;0287654321x\r\nZorbaqwx;Quuxmarker;0287654321\r\n".to_vec()).await;
    send(
        &fx.router,
        "DELETE",
        &format!("/api/v1/contacts/{id}"),
        &fx.admin,
        None,
    )
    .await;
    let log = String::from_utf8_lossy(&logs.0.lock().unwrap()).to_string();
    let entries = audit::list(&tenant(&fx.state, "acme").db).await.unwrap();
    assert!(!entries.is_empty());
    let audit_text = format!("{entries:?}");
    for marker in [
        "Zorbaqwx",
        "Quuxmarker",
        "Frobnitz",
        "qwx-mail",
        "nota-segretissima",
        "0287654321",
    ] {
        assert!(!log.contains(marker), "log con {marker}");
        assert!(!audit_text.contains(marker), "audit con {marker}");
    }
}

/// Era `page_and_query_limits_are_422`: `page` non c'è più, al suo posto
/// `limit` e `cursor`; una ricerca troppo lunga resta 422 su `q`.
#[tokio::test]
async fn list_limits_cursor_and_query() {
    let fx = fixture().await;
    for uri in [
        format!("/api/v1/contacts?q={}", "a".repeat(101)),
        format!("/api/v1/contacts/export?q={}", "a".repeat(101)),
    ] {
        let r = send(&fx.router, "GET", &uri, &fx.admin, None).await;
        assert_eq!(r.status, StatusCode::UNPROCESSABLE_ENTITY, "{uri}");
        assert_eq!(r.field(), "q", "{uri}");
    }
    for (uri, field) in [
        ("/api/v1/contacts?limit=0", "limit"),
        ("/api/v1/contacts?limit=201", "limit"),
        ("/api/v1/contacts?limit=abc", "limit"),
        ("/api/v1/contacts?cursor=%21%21", "cursor"),
        // base64url valido, chiave senza separatore.
        ("/api/v1/contacts?cursor=YWJj", "cursor"),
    ] {
        let r = send(&fx.router, "GET", uri, &fx.admin, None).await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{uri}");
        assert_eq!(r.code(), "validation", "{uri}");
        assert_eq!(r.field(), field, "{uri}");
    }
    let r = send(
        &fx.router,
        "GET",
        &format!("/api/v1/contacts?q={}", "a".repeat(100)),
        &fx.admin,
        None,
    )
    .await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(r.json()["items"], json!([]));
    // Tre contatti a pagine da due: nessuna ripetizione, poi la fine.
    for name in ["Alfa", "Beta", "Gamma"] {
        create(&fx, json!({"first_name": name})).await;
    }
    let first = send(
        &fx.router,
        "GET",
        "/api/v1/contacts?limit=2",
        &fx.admin,
        None,
    )
    .await
    .json();
    assert_eq!(first["items"].as_array().unwrap().len(), 2);
    let cursor = first["next_cursor"].as_str().unwrap();
    let second = send(
        &fx.router,
        "GET",
        &format!("/api/v1/contacts?limit=2&cursor={cursor}"),
        &fx.admin,
        None,
    )
    .await
    .json();
    assert_eq!(second["items"].as_array().unwrap().len(), 1);
    assert!(second["next_cursor"].is_null());
    let names: Vec<&str> = first["items"]
        .as_array()
        .unwrap()
        .iter()
        .chain(second["items"].as_array().unwrap())
        .map(|item| item["first_name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["Alfa", "Beta", "Gamma"]);
}

#[tokio::test]
async fn tenant_isolation() {
    let fx = fixture().await;
    setup_tenant(&fx.state, "beta").await;
    let beta = add_user(&fx.state, "beta", "admin", Some(Level::Scrittura)).await;
    let id = create(&fx, mario()).await.json()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let list = send(&fx.router, "GET", "/api/v1/contacts", &beta, None).await;
    assert_eq!(list.json()["items"], json!([]));
    let get = send(
        &fx.router,
        "GET",
        &format!("/api/v1/contacts/{id}"),
        &beta,
        None,
    )
    .await;
    assert_eq!(get.status, StatusCode::NOT_FOUND);
    let del = send(
        &fx.router,
        "DELETE",
        &format!("/api/v1/contacts/{id}"),
        &beta,
        None,
    )
    .await;
    assert_eq!(del.status, StatusCode::NOT_FOUND);
    let look = send(
        &fx.router,
        "GET",
        "/api/v1/contacts/lookup?number=0212345678",
        &beta,
        None,
    )
    .await;
    assert!(look.json()["match"].is_null());
    // Il cookie di un tenant non vale sull'altro: il tenant atteso diverso è
    // 403 `tenant_mismatch`.
    let cross = send_with(
        &fx.router,
        "GET",
        "/api/v1/contacts",
        &[
            (header::COOKIE, beta.clone()),
            (
                header::HeaderName::from_static("yggdrasil-tenant"),
                "acme".into(),
            ),
        ],
        None,
    )
    .await;
    assert_eq!(cross.status, StatusCode::FORBIDDEN);
    assert_eq!(cross.code(), "tenant_mismatch");
    let own = send(
        &fx.router,
        "GET",
        &format!("/api/v1/contacts/{id}"),
        &fx.admin,
        None,
    )
    .await;
    assert_eq!(own.status, StatusCode::OK);
}

#[tokio::test]
async fn service_strips_email_and_notes_below_lettura() {
    use yggdrasil_server::services::contacts as service;
    let fx = fixture().await;
    let ctx = tenant(&fx.state, "acme");
    let id = create(&fx, mario()).await.json()["id"]
        .as_str()
        .unwrap()
        .to_string();
    for (level, visible) in [
        (Level::Elenco, false),
        (Level::Lettura, true),
        (Level::Scrittura, true),
    ] {
        let page = service::list(&fx.state, &ctx, level, "", 0).await.unwrap();
        assert_eq!(page.items[0].email.is_empty(), !visible, "{level:?}");
        assert_eq!(page.items[0].notes.is_empty(), !visible, "{level:?}");
        let one = service::get(&fx.state, &ctx, level, &id).await.unwrap();
        assert_eq!(one.email.is_empty(), !visible, "{level:?}");
        assert_eq!(one.notes.is_empty(), !visible, "{level:?}");
        assert_eq!(one.first_name, "Mario");
    }
}

/// Era `import_reports_errors_beyond_the_listed_ones`: le righe elencate
/// stanno in `error.rows`, quelle oltre le prime cento nel messaggio.
#[tokio::test]
async fn import_errors_422_rows() {
    let fx = fixture().await;
    let rows: Vec<String> = (0..130).map(|_| "Mario;Rossi;abc".to_string()).collect();
    let refs: Vec<&str> = rows.iter().map(String::as_str).collect();
    let r = import(&fx, "mode=aggiungi", csv(&refs)).await;
    assert_eq!(r.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(r.code(), "import_rejected");
    let body = r.json();
    assert_eq!(body["error"]["rows"].as_array().unwrap().len(), 100);
    assert_eq!(body["error"]["rows"][0]["row"], 2);
    assert_eq!(body["error"]["rows"][0]["column"], "Ufficio");
    assert!(
        body["error"]["message"].as_str().unwrap().contains("30"),
        "{body}"
    );
    assert_eq!(count(&fx).await, 0);
}

/// Un'applicazione con `Contacts: Scrittura` crea, modifica e importa; le
/// voci d'audit hanno l'attore `applicazione:<id>`.
#[tokio::test]
async fn app_writes_contacts_with_app_actor() {
    let fx = users_service::fixture().await;
    let (app_id, _, token) =
        app_with_token(&fx, "Crm", &[(Module::Contacts, Level::Scrittura)]).await;
    let router = yggdrasil_server::api_v1::router(fx.state.clone());
    let auth = [(header::AUTHORIZATION, format!("Bearer {token}"))];
    let created = send_with(
        &router,
        "POST",
        "/api/v1/contacts",
        &auth,
        Some((JSON, mario().to_string().into_bytes())),
    )
    .await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.text());
    let id = created.json()["id"].as_str().unwrap().to_string();
    let patched = send_with(
        &router,
        "PATCH",
        &format!("/api/v1/contacts/{id}"),
        &auth,
        Some((JSON, br#"{"company":"Nuova"}"#.to_vec())),
    )
    .await;
    assert_eq!(patched.status, StatusCode::OK, "{}", patched.text());
    assert_eq!(patched.json()["company"], "Nuova");
    let detail = send_with(
        &router,
        "GET",
        &format!("/api/v1/contacts/{id}"),
        &auth,
        None,
    )
    .await;
    assert_eq!(detail.json()["email"], "mario@acme.it");
    let imported = send_with(
        &router,
        "POST",
        "/api/v1/contacts/import?mode=aggiungi",
        &auth,
        Some((CSV, csv(&["Anna;Bianchi;0611111111"]))),
    )
    .await;
    assert_eq!(imported.status, StatusCode::OK, "{}", imported.text());
    assert_eq!(imported.json()["created"], 1);

    let actor = format!("applicazione:{app_id}");
    let entries = audit::list(&fx.tenant.db).await.unwrap();
    for action in ["contact.create", "contact.update", "contacts.import"] {
        let entry = entries
            .iter()
            .find(|e| e.action == action)
            .unwrap_or_else(|| panic!("audit {action}"));
        assert_eq!(entry.user, actor, "{action}");
    }
    // Il contatto porta l'applicazione come autore della modifica.
    let stored = ContactStore::shared(&fx.tenant.db)
        .get(mongodb::bson::oid::ObjectId::parse_str(&id).unwrap())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(stored.updated_by, actor);

    // Senza `Contacts` il token riceve 403 sulle stesse rotte.
    let (_, _, reader) = app_with_token(&fx, "Altro", &[(Module::Cdr, Level::Lettura)]).await;
    let refused = send_with(
        &router,
        "GET",
        "/api/v1/contacts",
        &[(header::AUTHORIZATION, format!("Bearer {reader}"))],
        None,
    )
    .await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN);
    assert_eq!(refused.code(), "forbidden");
}
