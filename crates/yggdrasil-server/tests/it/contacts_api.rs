//! REST della rubrica (`contacts::rest`) e servizi: permessi per livello,
//! elenco senza email e note, duplicati, validazione con il campo,
//! cancellazione multipla, ricerca del nome, esportazione e importazione
//! (anteprima, tutto o niente, 413), rigenerazione solo al passaggio da
//! vuota a piena, impostazioni, rekey al cambio di Paese, log e audit senza
//! dati personali e isolamento dei tenant. Con MongoDB: sotto `flock`.

use crate::common;

use axum::Router;
use axum::http::{HeaderMap, StatusCode};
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
    let jar = axum_extra::extract::cookie::SignedCookieJar::new(state.key.clone()).add(
        axum_extra::extract::cookie::Cookie::new(
            yggdrasil_server::auth::SESSION_COOKIE_NAME,
            session.token,
        ),
    );
    use axum::response::IntoResponse;
    jar.into_response()
        .headers()
        .get(axum::http::header::SET_COOKIE)
        .unwrap()
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string()
}

fn app(state: &AppState) -> Router {
    yggdrasil_server::contacts::rest::router(state.clone())
}

fn tenant(state: &AppState, slug: &str) -> TenantContext {
    let slug = TenantSlug::parse(slug).unwrap();
    let db = state.mongo.tenant(&slug);
    TenantContext { slug, db }
}

struct Reply {
    status: StatusCode,
    headers: HeaderMap,
    bytes: Vec<u8>,
}

impl Reply {
    fn text(&self) -> String {
        String::from_utf8_lossy(&self.bytes).to_string()
    }
    fn json(&self) -> Value {
        serde_json::from_slice(&self.bytes).unwrap_or(Value::Null)
    }
}

async fn send_raw(
    router: &Router,
    method: &str,
    uri: &str,
    cookie: &str,
    body: Option<(&str, Vec<u8>)>,
) -> Reply {
    let request = axum::http::Request::builder()
        .method(method)
        .uri(uri)
        .header(axum::http::header::COOKIE, cookie);
    let request = match body {
        Some((content_type, body)) => request
            .header(axum::http::header::CONTENT_TYPE, content_type)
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
    send(&fx.router, "POST", "/acme/contacts", &fx.admin, Some(body)).await
}

#[tokio::test]
async fn every_route_is_declared_with_its_level() {
    let fx = fixture().await;
    let none = add_user(&fx.state, "acme", "none", None).await;
    let elenco = add_user(&fx.state, "acme", "elenco", Some(Level::Elenco)).await;
    let lettura = add_user(&fx.state, "acme", "lettura", Some(Level::Lettura)).await;
    let id = create(&fx, mario()).await.json()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let csv = b"Nome;Cognome\r\nAnna;Bianchi\r\n".to_vec();
    type Route = (&'static str, String, Level, Option<(&'static str, Vec<u8>)>);
    let routes: Vec<Route> = vec![
        ("GET", "/acme/contacts".into(), Level::Elenco, None),
        (
            "GET",
            "/acme/contacts/lookup?number=0212345678".into(),
            Level::Elenco,
            None,
        ),
        ("GET", format!("/acme/contacts/{id}"), Level::Lettura, None),
        ("GET", "/acme/contacts/export".into(), Level::Lettura, None),
        (
            "GET",
            "/acme/contacts/settings".into(),
            Level::Lettura,
            None,
        ),
        (
            "POST",
            "/acme/contacts".into(),
            Level::Scrittura,
            Some((JSON, mario().to_string().into_bytes())),
        ),
        (
            "PUT",
            format!("/acme/contacts/{id}"),
            Level::Scrittura,
            Some((JSON, b"{}".to_vec())),
        ),
        (
            "POST",
            "/acme/contacts/delete".into(),
            Level::Scrittura,
            Some((JSON, br#"{"ids":[]}"#.to_vec())),
        ),
        (
            "POST",
            "/acme/contacts/import?mode=aggiungi&dry_run=true".into(),
            Level::Scrittura,
            Some((CSV, csv)),
        ),
        (
            "PUT",
            "/acme/contacts/settings".into(),
            Level::Scrittura,
            Some((JSON, br#"{"caller_name":"sempre"}"#.to_vec())),
        ),
        (
            "DELETE",
            format!("/acme/contacts/{id}"),
            Level::Scrittura,
            None,
        ),
    ];
    for (method, uri, needed, body) in routes {
        let r = send_raw(&fx.router, method, &uri, &none, body.clone()).await;
        assert_eq!(
            r.status,
            StatusCode::FORBIDDEN,
            "{method} {uri} senza modulo"
        );
        for (cookie, level) in [(&elenco, Level::Elenco), (&lettura, Level::Lettura)] {
            let r = send_raw(&fx.router, method, &uri, cookie, body.clone()).await;
            if level < needed {
                assert_eq!(r.status, StatusCode::FORBIDDEN, "{method} {uri} {level:?}");
            } else {
                assert!(
                    r.status.is_success(),
                    "{method} {uri} {level:?}: {}",
                    r.status
                );
            }
        }
        let r = send_raw(&fx.router, method, &uri, &fx.admin, body).await;
        assert!(
            r.status.is_success() || r.status == StatusCode::NOT_FOUND,
            "{method} {uri} scrittura: {}",
            r.status
        );
    }
}

#[tokio::test]
async fn elenco_hides_email_and_notes() {
    let fx = fixture().await;
    let elenco = add_user(&fx.state, "acme", "elenco", Some(Level::Elenco)).await;
    let created = create(&fx, mario()).await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.text());
    let list = send(&fx.router, "GET", "/acme/contacts", &elenco, None).await;
    assert_eq!(list.status, StatusCode::OK);
    let body = list.json();
    assert_eq!(body["total"], 1);
    assert_eq!(body["page_size"], 50);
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
        &format!("/acme/contacts/{id}"),
        &fx.admin,
        None,
    )
    .await;
    let d = detail.json();
    assert_eq!(d["email"], "mario@acme.it");
    assert_eq!(d["numbers"][1]["e164"], "+393331234567");
    assert!(d["created_at"].is_string() && d["updated_at"].is_string());
    let bad = send(&fx.router, "GET", "/acme/contacts/xyz", &fx.admin, None).await;
    assert_eq!(bad.status, StatusCode::NOT_FOUND);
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
    // Anche l'aggiornamento li segnala.
    let id = second.json()["id"].as_str().unwrap().to_string();
    let put = send(
        &fx.router,
        "PUT",
        &format!("/acme/contacts/{id}"),
        &fx.admin,
        Some(json!({"notes": "x"})),
    )
    .await;
    assert_eq!(put.status, StatusCode::OK);
    assert_eq!(put.json()["duplicates"].as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn put_without_numbers_keeps_them() {
    let fx = fixture().await;
    let id = create(&fx, mario()).await.json()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let uri = format!("/acme/contacts/{id}");
    let put = send(
        &fx.router,
        "PUT",
        &uri,
        &fx.admin,
        Some(json!({"company": ""})),
    )
    .await;
    assert_eq!(put.status, StatusCode::OK, "{}", put.text());
    let body = put.json();
    assert_eq!(body["company"], "");
    assert_eq!(body["first_name"], "Mario");
    assert_eq!(body["numbers"].as_array().unwrap().len(), 2);
    let put = send(
        &fx.router,
        "PUT",
        &uri,
        &fx.admin,
        Some(json!({"numbers": []})),
    )
    .await;
    assert_eq!(put.json()["numbers"], json!([]));
}

#[tokio::test]
async fn validation_errors_name_the_field() {
    let fx = fixture().await;
    let r = create(&fx, json!({"email": "a@b.it"})).await;
    assert_eq!(r.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(
        r.json()["message"],
        "Serve un nome, un cognome o un'azienda"
    );
    assert!(r.json()["field"].is_string());
    let r = create(
        &fx,
        json!({"first_name": "A", "email": "senza-chiocciola",
               "numbers": [{"type": "ufficio", "number": "123"}]}),
    )
    .await;
    assert_eq!(r.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(r.json()["field"], "email");
    let r = create(
        &fx,
        json!({"first_name": "A", "numbers": [{"type": "ufficio", "number": "abc"}]}),
    )
    .await;
    assert_eq!(r.json()["field"], "numbers");
    let r = create(
        &fx,
        json!({"first_name": "A", "numbers": [
            {"type": "ufficio", "number": "0212345678"},
            {"type": "casa", "number": "02-1234-5678"}]}),
    )
    .await;
    assert_eq!(r.status, StatusCode::UNPROCESSABLE_ENTITY, "{}", r.text());
    assert_eq!(r.json()["field"], "numbers");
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
        "/acme/contacts/delete",
        &fx.admin,
        Some(json!({"ids": many})),
    )
    .await;
    assert_eq!(r.status, StatusCode::UNPROCESSABLE_ENTITY);
    let r = send(
        &fx.router,
        "POST",
        "/acme/contacts/delete",
        &fx.admin,
        Some(json!({"ids": [ids[0], ids[1]]})),
    )
    .await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(r.json()["deleted"], 2);
    let one = send(
        &fx.router,
        "DELETE",
        &format!("/acme/contacts/{}", ids[2]),
        &fx.admin,
        None,
    )
    .await;
    assert_eq!(one.status, StatusCode::NO_CONTENT);
    let again = send(
        &fx.router,
        "DELETE",
        &format!("/acme/contacts/{}", ids[2]),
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
async fn lookup_reports_keys_and_match() {
    let fx = fixture().await;
    let elenco = add_user(&fx.state, "acme", "elenco", Some(Level::Elenco)).await;
    let id = create(&fx, mario()).await.json()["id"].clone();
    let r = send(
        &fx.router,
        "GET",
        "/acme/contacts/lookup?number=%2B39%2002%201234%205678",
        &elenco,
        None,
    )
    .await;
    assert_eq!(r.status, StatusCode::OK);
    let body = r.json();
    assert_eq!(body["match"]["id"], id);
    assert_eq!(body["match"]["label"], "Mario Rossi");
    assert_eq!(body["name"], "Mario Rossi");
    assert!(!body["keys"].as_array().unwrap().is_empty());
    let r = send(
        &fx.router,
        "GET",
        "/acme/contacts/lookup?number=0299999999",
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
    let r = send(&fx.router, "GET", "/acme/contacts/export", &fx.admin, None).await;
    assert_eq!(r.status, StatusCode::OK);
    let disposition = r.headers[axum::http::header::CONTENT_DISPOSITION]
        .to_str()
        .unwrap();
    assert!(
        disposition.starts_with("attachment; filename=\"rubrica-acme-")
            && disposition.ends_with(".csv\""),
        "{disposition}"
    );
    assert!(
        r.headers[axum::http::header::CONTENT_TYPE]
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
        "/acme/contacts/export?q=bianchi",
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
        &format!("/acme/contacts/import?{query}"),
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
    let errors = r.json()["errors"].clone();
    assert_eq!(errors[0]["row"], 3);
    assert!(errors[0]["column"].is_string() && errors[0]["message"].is_string());
    assert_eq!(count(&fx).await, 0);
    assert!(
        audit::list(&tenant(&fx.state, "acme").db)
            .await
            .unwrap()
            .is_empty()
    );
    let r = import(&fx, "mode=aggiungi", b"Nome;Cognome\r\n".to_vec()).await;
    assert_eq!(r.status, StatusCode::UNPROCESSABLE_ENTITY);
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
    let export = send(&fx.router, "GET", "/acme/contacts/export", &fx.admin, None)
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
async fn import_body_over_5_mib_is_413() {
    let fx = fixture().await;
    let mut body = b"Nome;Cognome\r\n".to_vec();
    body.resize(6 * 1024 * 1024, b'a');
    let r = import(&fx, "mode=aggiungi", body).await;
    assert_eq!(r.status, StatusCode::PAYLOAD_TOO_LARGE);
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
        "PUT",
        &format!("/acme/contacts/{b}"),
        &fx.admin,
        Some(json!({"notes": "x"})),
    )
    .await;
    assert!(!reloaded(&fx.state).await, "modifica");
    send(
        &fx.router,
        "DELETE",
        &format!("/acme/contacts/{a}"),
        &fx.admin,
        None,
    )
    .await;
    assert!(!reloaded(&fx.state).await, "ne resta uno");
    send(
        &fx.router,
        "POST",
        "/acme/contacts/delete",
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
                "/acme/contacts/settings",
                &fx.admin,
                Some(json!({"caller_name": mode})),
            )
            .await
        }
    };
    assert_eq!(put("se_manca").await.status, StatusCode::OK);
    assert!(!reloaded(&fx.state).await, "sempre -> se_manca");
    put("mai").await;
    assert!(reloaded(&fx.state).await, "verso mai");
    put("mai").await;
    assert!(!reloaded(&fx.state).await, "mai -> mai");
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
        &format!("/acme/contacts/{id}"),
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
        "/acme/contacts/settings",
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
        "/acme/contacts/settings",
        &fx.admin,
        Some(json!({"caller_name": "se_manca"})),
    )
    .await;
    assert_eq!(r.status, StatusCode::OK);
    let r = send(
        &fx.router,
        "GET",
        "/acme/contacts/settings",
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
        "/acme/contacts/settings",
        &fx.admin,
        Some(json!({"caller_name": "boh"})),
    )
    .await;
    assert!(r.status.is_client_error());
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
        "PUT",
        &format!("/acme/contacts/{id}"),
        &fx.admin,
        Some(json!({"last_name": "Quuxmarker2"})),
    )
    .await;
    send(
        &fx.router,
        "GET",
        "/acme/contacts?q=zorbaqwx",
        &fx.admin,
        None,
    )
    .await;
    send(
        &fx.router,
        "GET",
        "/acme/contacts/lookup?number=0287654321",
        &fx.admin,
        None,
    )
    .await;
    send(&fx.router, "GET", "/acme/contacts/export", &fx.admin, None).await;
    import(&fx, "mode=aggiungi", b"Nome;Cognome;Ufficio\r\nZorbaqwx;Quuxmarker;0287654321x\r\nZorbaqwx;Quuxmarker;0287654321\r\n".to_vec()).await;
    send(
        &fx.router,
        "DELETE",
        &format!("/acme/contacts/{id}"),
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

#[tokio::test]
async fn page_and_query_limits_are_422() {
    let fx = fixture().await;
    for uri in [
        "/acme/contacts?page=99999999999999999".to_string(),
        "/acme/contacts?page=400".to_string(),
        format!("/acme/contacts?q={}", "a".repeat(101)),
        format!("/acme/contacts/export?q={}", "a".repeat(101)),
    ] {
        let r = send(&fx.router, "GET", &uri, &fx.admin, None).await;
        assert_eq!(r.status, StatusCode::UNPROCESSABLE_ENTITY, "{uri}");
        assert!(r.json()["field"] == "page" || r.json()["field"] == "q");
    }
    let r = send(
        &fx.router,
        "GET",
        &format!("/acme/contacts?page=399&q={}", "a".repeat(100)),
        &fx.admin,
        None,
    )
    .await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(r.json()["items"], json!([]));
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
    let list = send(&fx.router, "GET", "/beta/contacts", &beta, None).await;
    assert_eq!(list.json()["total"], 0);
    let get = send(
        &fx.router,
        "GET",
        &format!("/beta/contacts/{id}"),
        &beta,
        None,
    )
    .await;
    assert_eq!(get.status, StatusCode::NOT_FOUND);
    let del = send(
        &fx.router,
        "DELETE",
        &format!("/beta/contacts/{id}"),
        &beta,
        None,
    )
    .await;
    assert_eq!(del.status, StatusCode::NOT_FOUND);
    let look = send(
        &fx.router,
        "GET",
        "/beta/contacts/lookup?number=0212345678",
        &beta,
        None,
    )
    .await;
    assert!(look.json()["match"].is_null());
    // Il cookie di un tenant non vale sull'altro.
    let cross = send(&fx.router, "GET", "/acme/contacts", &beta, None).await;
    assert!(cross.status.is_client_error());
    let own = send(
        &fx.router,
        "GET",
        &format!("/acme/contacts/{id}"),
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

#[tokio::test]
async fn import_reports_errors_beyond_the_listed_ones() {
    let fx = fixture().await;
    let rows: Vec<String> = (0..130).map(|_| "Mario;Rossi;abc".to_string()).collect();
    let refs: Vec<&str> = rows.iter().map(String::as_str).collect();
    let r = import(&fx, "mode=aggiungi", csv(&refs)).await;
    assert_eq!(r.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(r.json()["errors"].as_array().unwrap().len(), 100);
    assert_eq!(r.json()["more"], 30);
}
