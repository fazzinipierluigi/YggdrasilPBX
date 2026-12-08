//! Pannello web della rubrica (Fase 3, pezzo 6, Task 6), dal router della UI
//! con MongoDB:
//! - la pagina «Rubrica» richiede `Contacts: Elenco` e non porta email né
//!   note a chi non ha `Lettura`;
//! - il modulo del contatto richiede `Scrittura` (nuovo) o `Lettura` (pagina);
//! - le server function salvano con i duplicati, cancellano più contatti,
//!   leggono e salvano le impostazioni e provano un numero;
//! - gli errori sono messaggi dell'elenco chiuso.

use crate::common;

use axum::http::{StatusCode, header};
use axum::response::IntoResponse;
use axum_extra::extract::cookie::{Cookie, SignedCookieJar};
use tower::ServiceExt;
use yggdrasil_acl::{GrantEntry, Level, Module, Role, assign_roles};
use yggdrasil_auth::session::{TENANT_SESSIONS_COLLECTION, create_session};
use yggdrasil_db::{TenantDocument, TenantSlug, TenantStatus};
use yggdrasil_server::auth::SESSION_COOKIE_NAME;
use yggdrasil_server::services::contacts as service;
use yggdrasil_server::ui_auth::{UI_PAGES, UI_SERVER_FNS, UiAccess};
use yggdrasil_server::{AppState, TenantContext, ui};
use yggdrasil_telephony::contacts::{ContactFields, ContactNumber, NumberType};
use yggdrasil_ui::server::is_manage_message;

const SECRET_NOTE: &str = "NOTA-RISERVATA-XYZ";
const SECRET_EMAIL: &str = "mario.rossi@example.it";

struct Fixture {
    _mongo: common::TestMongo,
    state: AppState,
    router: axum::Router,
}

async fn fixture() -> Fixture {
    let mongo = common::start().await;
    let ctx = yggdrasil_db::MongoContext::connect(&mongo.uri)
        .await
        .unwrap();
    let state = AppState {
        contacts_lookup: Default::default(),
        tftp: Default::default(),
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
        asterisk_config_dir: std::env::temp_dir(),
        asterisk_data_dir: std::env::temp_dir(),
        asterisk_control: yggdrasil_asterisk_supervisor::control_channel().0,
        sip_tls: Default::default(),
        provisioning: Default::default(),
    };
    state
        .mongo
        .control()
        .collection::<TenantDocument>("tenants")
        .insert_one(TenantDocument {
            slug: "acme".to_string(),
            display_name: "acme".to_string(),
            status: TenantStatus::Active,
            created_at: mongodb::bson::DateTime::now(),
        })
        .await
        .unwrap();
    let db = tenant_db(&state);
    yggdrasil_db::apply_pending(&db, &yggdrasil_telephony::TELEPHONY_MIGRATIONS)
        .await
        .unwrap();
    yggdrasil_db::apply_pending(&db, &yggdrasil_acl::SEED_MIGRATIONS)
        .await
        .unwrap();
    let router = ui::router(state.clone());
    Fixture {
        _mongo: mongo,
        state,
        router,
    }
}

fn tenant_db(state: &AppState) -> mongodb::Database {
    state.mongo.tenant(&TenantSlug::parse("acme").unwrap())
}

fn context(state: &AppState) -> TenantContext {
    let slug = TenantSlug::parse("acme").unwrap();
    TenantContext {
        db: state.mongo.tenant(&slug),
        slug,
    }
}

fn signed_cookie(state: &AppState, value: String) -> String {
    let response = SignedCookieJar::new(state.key.clone())
        .add(Cookie::new(SESSION_COOKIE_NAME.to_string(), value))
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

/// Cookie di un utente di `acme` con un ruolo fatto di sole queste grant.
async fn user_with(state: &AppState, username: &str, grants: Vec<(Module, Level)>) -> String {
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
    signed_cookie(state, session.token)
}

async fn as_level(state: &AppState, username: &str, level: Level) -> String {
    user_with(state, username, vec![(Module::Contacts, level)]).await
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
            .header(header::HOST, "pbx.example.it:8443")
            .header(header::ACCEPT, "text/html")
            .body(axum::body::Body::empty())
            .unwrap(),
    )
    .await
}

async fn call(fx: &Fixture, function: &str, body: &str, cookie: &str) -> Reply {
    send(
        fx,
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

fn encode(text: &str) -> String {
    text.bytes()
        .map(|byte| {
            if byte.is_ascii_alphanumeric() {
                (byte as char).to_string()
            } else {
                format!("%{byte:02X}")
            }
        })
        .collect()
}

fn fields(first: &str, last: &str, number: &str) -> ContactFields {
    ContactFields {
        first_name: first.to_string(),
        last_name: last.to_string(),
        email: SECRET_EMAIL.to_string(),
        notes: SECRET_NOTE.to_string(),
        numbers: vec![ContactNumber {
            r#type: NumberType::Ufficio,
            number: number.to_string(),
        }],
        ..ContactFields::default()
    }
}

/// Crea un contatto dal servizio; il suo id.
async fn seed(fx: &Fixture, first: &str, last: &str, number: &str) -> String {
    service::create(
        &fx.state,
        &context(&fx.state),
        "utente",
        fields(first, last, number),
    )
    .await
    .unwrap()
    .contact
    .id
    .to_hex()
}

#[test]
fn the_contacts_pages_and_server_functions_are_declared_with_their_access() {
    for (path, level) in [
        ("/{tenant}/admin/contacts", Level::Elenco),
        ("/{tenant}/admin/contacts/new", Level::Scrittura),
        ("/{tenant}/admin/contacts/{id}", Level::Lettura),
    ] {
        let page = UI_PAGES
            .iter()
            .find(|page| page.path == path)
            .unwrap_or_else(|| panic!("{path} non dichiarata"));
        let UiAccess::Tenant(required) = page.access else {
            panic!("{path}: {:?}", page.access);
        };
        assert_eq!((required.module, required.level), (Module::Contacts, level));
    }
    for (path, level) in [
        ("/api/contacts_list", Level::Elenco),
        ("/api/contact_get", Level::Lettura),
        ("/api/contact_save", Level::Scrittura),
        ("/api/contact_delete", Level::Scrittura),
        ("/api/contacts_delete", Level::Scrittura),
        ("/api/contacts_settings", Level::Lettura),
        ("/api/contacts_settings_save", Level::Scrittura),
        ("/api/contact_lookup", Level::Elenco),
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
            (Module::Contacts, level),
            "{path}"
        );
    }
}

#[tokio::test]
async fn list_page_without_lettura_has_neither_email_nor_notes() {
    let fx = fixture().await;
    seed(&fx, "Mario", "Rossi", "+390612345678").await;
    let elenco = as_level(&fx.state, "elenco", Level::Elenco).await;

    let reply = page(&fx, "/acme/admin/contacts", &elenco).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert!(reply.body.contains("Mario Rossi"), "{}", reply.body);
    assert!(reply.body.contains("+390612345678"));
    assert!(!reply.body.contains(SECRET_EMAIL));
    assert!(!reply.body.contains(SECRET_NOTE));
    assert!(!reply.body.contains(">Email<"));
    // Senza `Lettura` niente schede, niente «Nuovo contatto».
    assert!(!reply.body.contains("Importa ed esporta"));
    assert!(!reply.body.contains("Nuovo contatto"));
}

#[tokio::test]
async fn list_page_with_lettura_shows_email_but_never_notes() {
    let fx = fixture().await;
    seed(&fx, "Mario", "Rossi", "+390612345678").await;
    let reader = as_level(&fx.state, "lettore", Level::Lettura).await;

    let reply = page(&fx, "/acme/admin/contacts", &reader).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert!(reply.body.contains(SECRET_EMAIL));
    assert!(reply.body.contains(">Email<"));
    assert!(!reply.body.contains(SECRET_NOTE));
    assert!(reply.body.contains("Importa ed esporta"));
    assert!(reply.body.contains("Impostazioni"));
    // Senza `Scrittura` niente «Nuovo contatto».
    assert!(!reply.body.contains("Nuovo contatto"));
}

#[tokio::test]
async fn pages_are_forbidden_without_the_module() {
    let fx = fixture().await;
    let id = seed(&fx, "Mario", "Rossi", "+390612345678").await;
    let nobody = user_with(&fx.state, "nessuno", vec![(Module::Cdr, Level::Lettura)]).await;
    for uri in [
        "/acme/admin/contacts".to_string(),
        "/acme/admin/contacts/new".to_string(),
        format!("/acme/admin/contacts/{id}"),
    ] {
        let reply = page(&fx, &uri, &nobody).await;
        assert_eq!(reply.status, StatusCode::FORBIDDEN, "{uri}");
    }
    let reply = call(&fx, "contacts_list", "tenant=acme&q=&page=0", &nobody).await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn form_pages_follow_the_level() {
    let fx = fixture().await;
    let id = seed(&fx, "Mario", "Rossi", "+390612345678").await;
    let writer = as_level(&fx.state, "scrittore", Level::Scrittura).await;
    let reader = as_level(&fx.state, "lettore", Level::Lettura).await;
    let lister = as_level(&fx.state, "elenco", Level::Elenco).await;

    let new = page(&fx, "/acme/admin/contacts/new", &writer).await;
    assert_eq!(new.status, StatusCode::OK, "{}", new.body);
    assert!(new.body.contains("Nuovo contatto"));
    assert!(new.body.contains("Aggiungi numero"));
    // Lettura: il modulo nuovo è rifiutato; la pagina del contatto no.
    assert_eq!(
        page(&fx, "/acme/admin/contacts/new", &reader).await.status,
        StatusCode::FORBIDDEN
    );
    let detail = page(&fx, &format!("/acme/admin/contacts/{id}"), &reader).await;
    assert_eq!(detail.status, StatusCode::OK, "{}", detail.body);
    assert!(detail.body.contains("Mario"));
    assert!(detail.body.contains(SECRET_NOTE));
    // Il lettore non cancella né salva.
    assert!(!detail.body.contains("Aggiungi numero"));
    // Elenco: nemmeno la pagina del contatto, quindi nessuna nota in HTML.
    let denied = page(&fx, &format!("/acme/admin/contacts/{id}"), &lister).await;
    assert_eq!(denied.status, StatusCode::FORBIDDEN);
    assert!(!denied.body.contains(SECRET_NOTE));
}

#[tokio::test]
async fn saving_reports_the_contacts_that_share_a_number() {
    let fx = fixture().await;
    let first = seed(&fx, "Mario", "Rossi", "+390612345678").await;
    let writer = as_level(&fx.state, "scrittore", Level::Scrittura).await;

    let payload = serde_json::json!({
        "first_name": "Maria",
        "last_name": "Rossi",
        "numbers": [{"type": "cellulare", "number": "+39 06 1234 5678"}],
    })
    .to_string();
    let reply = call(
        &fx,
        "contact_save",
        &format!("tenant=acme&id=&payload={}", encode(&payload)),
        &writer,
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let saved = reply.json();
    assert_eq!(saved["duplicates"].as_array().unwrap().len(), 1);
    assert_eq!(saved["duplicates"][0]["id"], first.as_str());
    assert_eq!(saved["duplicates"][0]["label"], "Mario Rossi");
    let second = saved["id"].as_str().unwrap().to_string();

    // Modifica: stesso id, il campo cambia.
    let update = serde_json::json!({
        "first_name": "Marina",
        "numbers": [{"type": "casa", "number": "+390698765432"}],
    })
    .to_string();
    let reply = call(
        &fx,
        "contact_save",
        &format!("tenant=acme&id={second}&payload={}", encode(&update)),
        &writer,
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.json()["duplicates"], serde_json::json!([]));
    let detail = call(
        &fx,
        "contact_get",
        &format!("tenant=acme&id={second}"),
        &writer,
    )
    .await;
    assert_eq!(detail.json()["form"]["first_name"], "Marina");
    assert_eq!(detail.json()["form"]["numbers"][0]["type"], "casa");
}

#[tokio::test]
async fn invalid_contacts_get_a_closed_list_message() {
    let fx = fixture().await;
    let writer = as_level(&fx.state, "scrittore", Level::Scrittura).await;
    let empty = call(
        &fx,
        "contact_save",
        &format!("tenant=acme&id=&payload={}", encode("{}")),
        &writer,
    )
    .await;
    assert_eq!(
        empty.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{}",
        empty.body
    );
    let error = empty.json();
    assert_eq!(error["message"], "Serve un nome, un cognome o un'azienda");
    assert_eq!(error["field"], "first_name");
    assert!(is_manage_message(error["message"].as_str().unwrap()));

    let bad_number = serde_json::json!({
        "first_name": "Mario",
        "numbers": [{"type": "ufficio", "number": "abc"}],
    })
    .to_string();
    let reply = call(
        &fx,
        "contact_save",
        &format!("tenant=acme&id=&payload={}", encode(&bad_number)),
        &writer,
    )
    .await;
    assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(reply.json()["field"], "numbers");
    // Il valore scritto non torna indietro.
    assert!(!reply.body.contains("abc"));

    let reply = call(
        &fx,
        "contact_save",
        "tenant=acme&id=&payload=non-json",
        &writer,
    )
    .await;
    assert_eq!(reply.status, StatusCode::BAD_REQUEST);
    assert_eq!(reply.json()["field"], "payload");

    let reply = call(&fx, "contacts_list", "tenant=acme&q=&page=400", &writer).await;
    assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(reply.json()["field"], "page");
    let long = "a".repeat(101);
    let reply = call(
        &fx,
        "contacts_list",
        &format!("tenant=acme&q={long}&page=0"),
        &writer,
    )
    .await;
    assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(reply.json()["field"], "q");
}

#[tokio::test]
async fn lettura_cannot_write() {
    let fx = fixture().await;
    let id = seed(&fx, "Mario", "Rossi", "+390612345678").await;
    let reader = as_level(&fx.state, "lettore", Level::Lettura).await;
    for (function, body) in [
        ("contact_save", "tenant=acme&id=&payload=%7B%7D".to_string()),
        ("contact_delete", format!("tenant=acme&id={id}")),
        ("contacts_delete", format!("tenant=acme&ids={id}")),
        (
            "contacts_settings_save",
            "tenant=acme&caller_name=mai".to_string(),
        ),
    ] {
        let reply = call(&fx, function, &body, &reader).await;
        assert_eq!(reply.status, StatusCode::FORBIDDEN, "{function}");
    }
}

#[tokio::test]
async fn list_function_strips_email_below_lettura() {
    let fx = fixture().await;
    seed(&fx, "Mario", "Rossi", "+390612345678").await;
    let lister = as_level(&fx.state, "elenco", Level::Elenco).await;
    let reader = as_level(&fx.state, "lettore", Level::Lettura).await;

    let reply = call(&fx, "contacts_list", "tenant=acme&q=rossi&page=0", &lister).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let view = reply.json();
    assert_eq!(view["total"], 1);
    assert_eq!(view["details_visible"], false);
    assert_eq!(view["rows"][0]["email"], "");
    assert!(!reply.body.contains(SECRET_EMAIL));
    assert!(!reply.body.contains(SECRET_NOTE));

    let reply = call(&fx, "contacts_list", "tenant=acme&q=rossi&page=0", &reader).await;
    assert_eq!(reply.json()["details_visible"], true);
    assert_eq!(reply.json()["rows"][0]["email"], SECRET_EMAIL);
}

#[tokio::test]
async fn deleting_several_contacts_at_once() {
    let fx = fixture().await;
    let one = seed(&fx, "Uno", "Rossi", "+390611111111").await;
    let two = seed(&fx, "Due", "Rossi", "+390622222222").await;
    let keep = seed(&fx, "Tre", "Rossi", "+390633333333").await;
    let writer = as_level(&fx.state, "scrittore", Level::Scrittura).await;

    let reply = call(
        &fx,
        "contacts_delete",
        &format!("tenant=acme&ids={one}%2C{two}"),
        &writer,
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.json(), 2);
    let reply = call(&fx, "contacts_list", "tenant=acme&q=&page=0", &writer).await;
    let view = reply.json();
    assert_eq!(view["total"], 1);
    assert_eq!(view["rows"][0]["id"], keep.as_str());

    // Un id non valido è un errore del campo `ids`.
    let reply = call(&fx, "contacts_delete", "tenant=acme&ids=zzz", &writer).await;
    assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(reply.json()["field"], "ids");

    // La cancellazione di uno solo.
    let reply = call(
        &fx,
        "contact_delete",
        &format!("tenant=acme&id={keep}"),
        &writer,
    )
    .await;
    assert!(reply.status.is_success() || reply.status.is_redirection());
    let reply = call(&fx, "contacts_list", "tenant=acme&q=&page=0", &writer).await;
    assert_eq!(reply.json()["total"], 0);
}

#[tokio::test]
async fn settings_save_and_read_back_with_the_lookup_counters() {
    let fx = fixture().await;
    let writer = as_level(&fx.state, "scrittore", Level::Scrittura).await;
    let lister = as_level(&fx.state, "elenco", Level::Elenco).await;

    let reply = call(&fx, "contacts_settings", "tenant=acme", &writer).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.json()["caller_name"], "sempre");
    assert_eq!(reply.json()["lookup"]["active"], false);
    assert_eq!(reply.json()["lookup"]["hits"], 0);

    let reply = call(
        &fx,
        "contacts_settings_save",
        "tenant=acme&caller_name=se_manca",
        &writer,
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.json()["caller_name"], "se_manca");
    let reply = call(&fx, "contacts_settings", "tenant=acme", &writer).await;
    assert_eq!(reply.json()["caller_name"], "se_manca");

    let reply = call(
        &fx,
        "contacts_settings_save",
        "tenant=acme&caller_name=boh",
        &writer,
    )
    .await;
    assert_eq!(reply.status, StatusCode::BAD_REQUEST);
    assert_eq!(reply.json()["field"], "caller_name");
    // Le impostazioni richiedono `Lettura`.
    let reply = call(&fx, "contacts_settings", "tenant=acme", &lister).await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn trying_a_number_gives_the_name_and_the_contact() {
    let fx = fixture().await;
    let id = seed(&fx, "Mario", "Rossi", "+39 06 1234 5678").await;
    let lister = as_level(&fx.state, "elenco", Level::Elenco).await;

    let reply = call(
        &fx,
        "contact_lookup",
        "tenant=acme&number=0612345678",
        &lister,
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let outcome = reply.json();
    assert_eq!(outcome["matched"]["id"], id.as_str());
    assert_eq!(outcome["matched"]["label"], "Mario Rossi");
    assert_eq!(outcome["name"], "Mario Rossi");
    assert!(!outcome["keys"].as_array().unwrap().is_empty());

    let reply = call(
        &fx,
        "contact_lookup",
        "tenant=acme&number=0699999999",
        &lister,
    )
    .await;
    assert!(reply.json()["matched"].is_null());
    assert!(reply.json()["name"].is_null());
}
