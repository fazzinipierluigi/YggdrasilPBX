//! Pannello web dei contatti personali e legame utente-interno (Fase 3,
//! pezzo 7, Task 5), dal router della UI con MongoDB:
//! - le pagine `/{t}/admin/me/contacts` sono `TenantSelf`: si aprono a un utente
//!   senza alcun ruolo e mostrano solo i suoi dati;
//! - le server function personali lavorano solo sull'utente della sessione:
//!   un id altrui risponde come uno inesistente (stesso stato, stesso corpo);
//! - il form dell'interno ha «Utente collegato» con `Extensions: Scrittura`
//!   e solo in lettura con `Lettura`;
//! - ogni errore è un messaggio dell'elenco chiuso.

use crate::common;

use axum::http::{StatusCode, header};
use axum::response::IntoResponse;
use axum_extra::extract::cookie::{Cookie, SignedCookieJar};
use tower::ServiceExt;
use yggdrasil_acl::{GrantEntry, Level, Module, Role, assign_roles};
use yggdrasil_auth::session::{TENANT_SESSIONS_COLLECTION, create_session};
use yggdrasil_db::{TenantDocument, TenantSlug, TenantStatus};
use yggdrasil_server::auth::SESSION_COOKIE_NAME;
use yggdrasil_server::services::personal_contacts as service;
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

struct Person {
    id: String,
    cookie: String,
}

/// Un utente di `acme` con un ruolo fatto di sole queste grant (nessuna:
/// nessun ruolo), e una sessione.
async fn person(state: &AppState, username: &str, grants: Vec<(Module, Level)>) -> Person {
    let slug = TenantSlug::parse("acme").unwrap();
    let db = state.mongo.tenant(&slug);
    let user = yggdrasil_auth::user::create_user(&db, username, username, None, "password123")
        .await
        .unwrap();
    if !grants.is_empty() {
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
        assign_roles(&state.mongo, &slug, &user.user_id, vec![role])
            .await
            .unwrap();
    }
    let session = create_session(
        &db,
        TENANT_SESSIONS_COLLECTION,
        &user.user_id,
        std::time::Duration::from_secs(3600),
    )
    .await
    .unwrap();
    Person {
        id: user.user_id,
        cookie: signed_cookie(state, session.token),
    }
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

/// Crea un contatto personale di `owner` dal servizio; il suo id.
async fn seed(fx: &Fixture, owner: &str, first: &str, last: &str, number: &str) -> String {
    service::create(
        &fx.state,
        &context(&fx.state),
        owner,
        owner,
        fields(first, last, number),
    )
    .await
    .unwrap()
    .contact
    .id
    .to_hex()
}

fn payload(first: &str, number: &str) -> String {
    encode(
        &serde_json::json!({
            "first_name": first,
            "numbers": [{"type": "cellulare", "number": number}],
        })
        .to_string(),
    )
}

async fn make_extension(fx: &Fixture, number: &str, name: &str) {
    yggdrasil_telephony::extension::create_extension(&tenant_db(&fx.state), number, name, "acme")
        .await
        .unwrap();
}

#[test]
fn the_personal_pages_and_server_functions_are_declared_as_tenant_self() {
    for path in [
        "/{tenant}/admin/me/contacts",
        "/{tenant}/admin/me/contacts/new",
        "/{tenant}/admin/me/contacts/{id}",
    ] {
        let page = UI_PAGES
            .iter()
            .find(|page| page.path == path)
            .unwrap_or_else(|| panic!("{path} non dichiarata"));
        assert!(matches!(page.access, UiAccess::TenantSelf), "{path}");
    }
    for path in [
        "/api/personal_me",
        "/api/personal_settings_save",
        "/api/personal_phone_directory_save",
        "/api/personal_contacts_list",
        "/api/personal_contact_get",
        "/api/personal_contact_save",
        "/api/personal_contact_delete",
        "/api/personal_contacts_delete",
        "/api/personal_contacts_delete_all",
        "/api/personal_contact_lookup",
    ] {
        let function = UI_SERVER_FNS
            .iter()
            .find(|function| function.path == path)
            .unwrap_or_else(|| panic!("{path} non dichiarata"));
        assert!(matches!(function.access, UiAccess::TenantSelf), "{path}");
        // Nessun argomento che indichi un proprietario.
        for forbidden in ["owner", "user_id", "user"] {
            assert!(
                !function
                    .probe_body
                    .split('&')
                    .any(|pair| pair.split('=').next() == Some(forbidden)),
                "{path}: {forbidden}"
            );
        }
    }
    for path in ["/api/extension_linkable_users", "/api/extension_link_set"] {
        let function = UI_SERVER_FNS
            .iter()
            .find(|function| function.path == path)
            .unwrap_or_else(|| panic!("{path} non dichiarata"));
        let UiAccess::Tenant(required) = function.access else {
            panic!("{path}: {:?}", function.access);
        };
        assert_eq!(
            (required.module, required.level),
            (Module::Extensions, Level::Scrittura),
            "{path}"
        );
    }
}

#[tokio::test]
async fn page_opens_for_a_user_without_roles_and_shows_only_their_data() {
    let fx = fixture().await;
    let alice = person(&fx.state, "alice", vec![]).await;
    let bruno = person(&fx.state, "bruno", vec![]).await;
    seed(&fx, &alice.id, "Mario", "Rossi", "+390612345678").await;
    seed(&fx, &bruno.id, "Giulia", "Verdi", "+390698765432").await;

    let reply = page(&fx, "/acme/admin/me/contacts", &alice.cookie).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    for text in [
        "I miei contatti",
        "Il tuo interno",
        "Nessun interno collegato: chiedi all'amministratore",
        "Usa i miei contatti per il nome del chiamante",
        "Questi contatti li vedi solo tu.",
        "Cancella tutti i miei contatti",
        "Importa ed esporta",
        "Mario Rossi",
        "+390612345678",
        "Personale",
    ] {
        assert!(
            reply.body.contains(text) || reply.body.contains(&text.replace('\'', "&#x27;")),
            "manca «{text}»"
        );
    }
    // I dati dell'altro utente non ci sono.
    assert!(!reply.body.contains("Giulia"));
    assert!(!reply.body.contains("Verdi"));
    assert!(!reply.body.contains("+390698765432"));
    // Un utente senza ruoli non ha le voci del tenant, solo «Personale».
    assert!(!reply.body.contains("Rubrica"));
    // Nessun percorso del pannello fuori dalle proprie pagine.
    assert_eq!(
        reply.body.matches("/acme/admin/").count(),
        reply.body.matches("/acme/admin/me/").count()
    );
}

#[tokio::test]
async fn page_shows_the_linked_extension() {
    let fx = fixture().await;
    let alice = person(&fx.state, "alice", vec![]).await;
    make_extension(&fx, "101", "Alice interno").await;
    yggdrasil_telephony::contacts::link_user(&tenant_db(&fx.state), "101", Some(&alice.id))
        .await
        .unwrap();
    let reply = page(&fx, "/acme/admin/me/contacts", &alice.cookie).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert!(reply.body.contains("Alice interno"));
    assert!(reply.body.contains("101"));
    assert!(!reply.body.contains("Nessun interno collegato"));
}

#[tokio::test]
async fn form_pages_open_for_the_owner_and_not_found_for_others() {
    let fx = fixture().await;
    let alice = person(&fx.state, "alice", vec![]).await;
    let bruno = person(&fx.state, "bruno", vec![]).await;
    let mine = seed(&fx, &alice.id, "Mario", "Rossi", "+390612345678").await;
    let theirs = seed(&fx, &bruno.id, "Giulia", "Verdi", "+390698765432").await;

    let new = page(&fx, "/acme/admin/me/contacts/new", &alice.cookie).await;
    assert_eq!(new.status, StatusCode::OK, "{}", new.body);
    assert!(new.body.contains("Nuovo contatto personale"));
    assert!(new.body.contains("Aggiungi numero"));

    let detail = page(
        &fx,
        &format!("/acme/admin/me/contacts/{mine}"),
        &alice.cookie,
    )
    .await;
    assert_eq!(detail.status, StatusCode::OK, "{}", detail.body);
    assert!(detail.body.contains("Mario"));
    assert!(detail.body.contains(SECRET_NOTE));

    // Un id altrui e uno inesistente rispondono allo stesso modo.
    let foreign = page(
        &fx,
        &format!("/acme/admin/me/contacts/{theirs}"),
        &alice.cookie,
    )
    .await;
    let missing = page(
        &fx,
        "/acme/admin/me/contacts/000000000000000000000000",
        &alice.cookie,
    )
    .await;
    assert_eq!(foreign.status, missing.status);
    assert!(
        foreign.body.contains("potrebbe essere stato eliminato"),
        "{}",
        foreign.body
    );
    assert_eq!(
        foreign.body.contains("potrebbe essere stato eliminato"),
        missing.body.contains("potrebbe essere stato eliminato")
    );
    assert!(!foreign.body.contains("Giulia"));
    assert!(!foreign.body.contains("Verdi"));
    assert!(!foreign.body.contains(SECRET_NOTE));
}

#[tokio::test]
async fn pages_need_a_session_of_the_tenant() {
    let fx = fixture().await;
    let reply = send(
        &fx,
        axum::http::Request::builder()
            .uri("/acme/admin/me/contacts")
            .header(header::HOST, "pbx.example.it:8443")
            .header(header::ACCEPT, "text/html")
            .body(axum::body::Body::empty())
            .unwrap(),
    )
    .await;
    assert!(
        reply.status == StatusCode::SEE_OTHER || reply.status == StatusCode::UNAUTHORIZED,
        "{}",
        reply.status
    );
    assert!(!reply.body.contains("I miei contatti"));
}

#[tokio::test]
async fn server_functions_create_update_delete_only_on_the_session_user() {
    let fx = fixture().await;
    let alice = person(&fx.state, "alice", vec![]).await;
    let bruno = person(&fx.state, "bruno", vec![]).await;

    // Creazione, con il duplicato dello stesso utente.
    let first = call(
        &fx,
        "personal_contact_save",
        &format!(
            "tenant=acme&id=&payload={}",
            payload("Mario", "+390612345678")
        ),
        &alice.cookie,
    )
    .await;
    assert_eq!(first.status, StatusCode::OK, "{}", first.body);
    let first_id = first.json()["id"].as_str().unwrap().to_string();
    let second = call(
        &fx,
        "personal_contact_save",
        &format!(
            "tenant=acme&id=&payload={}",
            payload("Maria", "+39 06 1234 5678")
        ),
        &alice.cookie,
    )
    .await;
    assert_eq!(second.json()["duplicates"][0]["id"], first_id.as_str());
    let second_id = second.json()["id"].as_str().unwrap().to_string();

    // Bruno non vede nulla di Alice, nemmeno nel duplicato.
    let brunos = call(
        &fx,
        "personal_contact_save",
        &format!(
            "tenant=acme&id=&payload={}",
            payload("Altro", "+390612345678")
        ),
        &bruno.cookie,
    )
    .await;
    assert_eq!(brunos.json()["duplicates"], serde_json::json!([]));
    let list = call(
        &fx,
        "personal_contacts_list",
        "tenant=acme&q=&page=0",
        &bruno.cookie,
    )
    .await;
    assert_eq!(list.json()["total"], 1);
    assert!(!list.body.contains("Mario"));

    // Modifica.
    let update = call(
        &fx,
        "personal_contact_save",
        &format!(
            "tenant=acme&id={second_id}&payload={}",
            payload("Marina", "+390699999999")
        ),
        &alice.cookie,
    )
    .await;
    assert_eq!(update.status, StatusCode::OK, "{}", update.body);
    let detail = call(
        &fx,
        "personal_contact_get",
        &format!("tenant=acme&id={second_id}"),
        &alice.cookie,
    )
    .await;
    assert_eq!(detail.json()["form"]["first_name"], "Marina");

    // Cancellazione multipla: l'id di Bruno non conta.
    let theirs = brunos.json()["id"].as_str().unwrap().to_string();
    let deleted = call(
        &fx,
        "personal_contacts_delete",
        &format!("tenant=acme&ids={first_id}%2C{second_id}%2C{theirs}"),
        &alice.cookie,
    )
    .await;
    assert_eq!(deleted.status, StatusCode::OK, "{}", deleted.body);
    assert_eq!(deleted.json(), 2);
    let list = call(
        &fx,
        "personal_contacts_list",
        "tenant=acme&q=&page=0",
        &bruno.cookie,
    )
    .await;
    assert_eq!(list.json()["total"], 1);
}

#[tokio::test]
async fn delete_all_removes_only_the_own_contacts() {
    let fx = fixture().await;
    let alice = person(&fx.state, "alice", vec![]).await;
    let bruno = person(&fx.state, "bruno", vec![]).await;
    seed(&fx, &alice.id, "Uno", "Rossi", "+390611111111").await;
    seed(&fx, &alice.id, "Due", "Rossi", "+390622222222").await;
    seed(&fx, &bruno.id, "Tre", "Verdi", "+390633333333").await;

    let reply = call(
        &fx,
        "personal_contacts_delete_all",
        "tenant=acme",
        &alice.cookie,
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.json(), 2);
    let mine = call(
        &fx,
        "personal_contacts_list",
        "tenant=acme&q=&page=0",
        &alice.cookie,
    )
    .await;
    assert_eq!(mine.json()["total"], 0);
    let theirs = call(
        &fx,
        "personal_contacts_list",
        "tenant=acme&q=&page=0",
        &bruno.cookie,
    )
    .await;
    assert_eq!(theirs.json()["total"], 1);
}

#[tokio::test]
async fn caller_name_choice_is_personal() {
    let fx = fixture().await;
    let alice = person(&fx.state, "alice", vec![]).await;
    let bruno = person(&fx.state, "bruno", vec![]).await;
    make_extension(&fx, "101", "Alice interno").await;
    yggdrasil_telephony::contacts::link_user(&tenant_db(&fx.state), "101", Some(&alice.id))
        .await
        .unwrap();

    let me = call(&fx, "personal_me", "tenant=acme", &alice.cookie).await;
    assert_eq!(me.status, StatusCode::OK, "{}", me.body);
    assert_eq!(me.json()["caller_name"], true);
    assert_eq!(me.json()["extension"]["number"], "101");
    assert_eq!(me.json()["extension"]["display_name"], "Alice interno");

    let saved = call(
        &fx,
        "personal_settings_save",
        "tenant=acme&caller_name=false",
        &alice.cookie,
    )
    .await;
    assert_eq!(saved.status, StatusCode::OK, "{}", saved.body);
    assert_eq!(saved.json()["caller_name"], false);
    let again = call(&fx, "personal_me", "tenant=acme", &alice.cookie).await;
    assert_eq!(again.json()["caller_name"], false);
    // La scelta di Alice non tocca quella di Bruno, che non ha un interno.
    let other = call(&fx, "personal_me", "tenant=acme", &bruno.cookie).await;
    assert_eq!(other.json()["caller_name"], true);
    assert_eq!(other.json()["extension"], serde_json::Value::Null);
}

#[tokio::test]
async fn lookup_only_looks_at_the_own_contacts() {
    let fx = fixture().await;
    let alice = person(&fx.state, "alice", vec![]).await;
    let bruno = person(&fx.state, "bruno", vec![]).await;
    seed(&fx, &bruno.id, "Giulia", "Verdi", "+390698765432").await;
    seed(&fx, &alice.id, "Mario", "Rossi", "+390612345678").await;

    let mine = call(
        &fx,
        "personal_contact_lookup",
        "tenant=acme&number=%2B390612345678",
        &alice.cookie,
    )
    .await;
    assert_eq!(mine.status, StatusCode::OK, "{}", mine.body);
    assert_eq!(mine.json()["name"], "Mario Rossi");
    let theirs = call(
        &fx,
        "personal_contact_lookup",
        "tenant=acme&number=%2B390698765432",
        &alice.cookie,
    )
    .await;
    assert_eq!(theirs.status, StatusCode::OK, "{}", theirs.body);
    assert_eq!(theirs.json()["matched"], serde_json::Value::Null);
    assert_eq!(theirs.json()["name"], serde_json::Value::Null);
    assert!(!theirs.body.contains("Giulia"));
}

#[tokio::test]
async fn a_foreign_id_answers_like_a_missing_one() {
    let fx = fixture().await;
    let alice = person(&fx.state, "alice", vec![]).await;
    let bruno = person(&fx.state, "bruno", vec![]).await;
    let theirs = seed(&fx, &bruno.id, "Giulia", "Verdi", "+390698765432").await;
    let missing = "000000000000000000000000";
    for (function, body) in [
        ("personal_contact_get", "tenant=acme&id={}".to_string()),
        (
            "personal_contact_save",
            format!(
                "tenant=acme&id={{}}&payload={}",
                payload("X", "+390611111111")
            ),
        ),
        ("personal_contact_delete", "tenant=acme&id={}".to_string()),
    ] {
        let foreign = call(&fx, function, &body.replace("{}", &theirs), &alice.cookie).await;
        let nothing = call(&fx, function, &body.replace("{}", missing), &alice.cookie).await;
        assert_eq!(foreign.status, StatusCode::NOT_FOUND, "{function}");
        assert_eq!(foreign.status, nothing.status, "{function}");
        assert_eq!(foreign.body, nothing.body, "{function}");
    }
    // Il contatto di Bruno è intatto.
    let still = call(
        &fx,
        "personal_contact_get",
        &format!("tenant=acme&id={theirs}"),
        &bruno.cookie,
    )
    .await;
    assert_eq!(still.status, StatusCode::OK);
}

#[tokio::test]
async fn invalid_input_gets_a_closed_list_message() {
    let fx = fixture().await;
    let alice = person(&fx.state, "alice", vec![]).await;
    let empty = call(
        &fx,
        "personal_contact_save",
        &format!("tenant=acme&id=&payload={}", encode("{}")),
        &alice.cookie,
    )
    .await;
    assert_eq!(
        empty.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{}",
        empty.body
    );
    assert_eq!(
        empty.json()["message"],
        "Serve un nome, un cognome o un'azienda"
    );
    assert!(is_manage_message(empty.json()["message"].as_str().unwrap()));

    let bad = call(
        &fx,
        "personal_contact_save",
        &format!("tenant=acme&id=&payload={}", payload("Mario", "abc")),
        &alice.cookie,
    )
    .await;
    assert_eq!(bad.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(bad.json()["field"], "numbers");
    assert!(!bad.body.contains("abc"));

    let page = call(
        &fx,
        "personal_contacts_list",
        "tenant=acme&q=&page=5000",
        &alice.cookie,
    )
    .await;
    assert_eq!(page.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(is_manage_message(page.json()["message"].as_str().unwrap()));
}

#[tokio::test]
async fn personal_functions_refuse_other_tenants_and_anonymous() {
    let fx = fixture().await;
    let alice = person(&fx.state, "alice", vec![]).await;
    for function in ["personal_me", "personal_contacts_delete_all"] {
        let anonymous = send(
            &fx,
            axum::http::Request::builder()
                .method("POST")
                .uri(format!("/api/{function}"))
                .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                .header(header::HOST, "pbx.example.it:8443")
                .body(axum::body::Body::from("tenant=acme"))
                .unwrap(),
        )
        .await;
        assert!(
            anonymous.status == StatusCode::UNAUTHORIZED
                || anonymous.status == StatusCode::FORBIDDEN,
            "{function}: {}",
            anonymous.status
        );
        // Con il cookie giusto sì.
        let ok = call(&fx, function, "tenant=acme", &alice.cookie).await;
        assert_eq!(ok.status, StatusCode::OK, "{function}");
    }
}

#[tokio::test]
async fn extension_form_has_the_linked_user_for_scrittura_and_read_only_for_lettura() {
    let fx = fixture().await;
    make_extension(&fx, "101", "Alice interno").await;
    let alice = person(&fx.state, "alice", vec![]).await;
    yggdrasil_telephony::contacts::link_user(&tenant_db(&fx.state), "101", Some(&alice.id))
        .await
        .unwrap();
    let writer = person(
        &fx.state,
        "scrittore",
        vec![(Module::Extensions, Level::Scrittura)],
    )
    .await;
    let reader = person(
        &fx.state,
        "lettore",
        vec![(Module::Extensions, Level::Lettura)],
    )
    .await;

    let write = page(&fx, "/acme/admin/extensions/101", &writer.cookie).await;
    assert_eq!(write.status, StatusCode::OK, "{}", write.body);
    assert!(write.body.contains("Utente collegato"));
    assert!(write.body.contains("Nessuno"));
    assert!(write.body.contains("alice"));
    assert!(write.body.contains("Salva il collegamento"));

    let read = page(&fx, "/acme/admin/extensions/101", &reader.cookie).await;
    assert_eq!(read.status, StatusCode::OK, "{}", read.body);
    assert!(read.body.contains("Utente collegato"));
    assert!(read.body.contains("alice"));
    assert!(!read.body.contains("Salva il collegamento"));
    // Senza `Scrittura` non c'è nemmeno l'elenco degli altri utenti.
    let other = person(&fx.state, "zeno", vec![]).await;
    let _ = other;
    assert!(!read.body.contains("zeno"));
}

#[tokio::test]
async fn link_functions_need_scrittura_and_report_closed_list_errors() {
    let fx = fixture().await;
    make_extension(&fx, "101", "Interno uno").await;
    make_extension(&fx, "102", "Interno due").await;
    let alice = person(&fx.state, "alice", vec![]).await;
    let writer = person(
        &fx.state,
        "scrittore",
        vec![(Module::Extensions, Level::Scrittura)],
    )
    .await;
    let reader = person(
        &fx.state,
        "lettore",
        vec![(Module::Extensions, Level::Lettura)],
    )
    .await;

    for function in ["extension_linkable_users", "extension_link_set"] {
        let reply = call(
            &fx,
            function,
            &format!("tenant=acme&number=101&user_id={}", alice.id),
            &reader.cookie,
        )
        .await;
        assert_eq!(reply.status, StatusCode::FORBIDDEN, "{function}");
    }

    let linkable = call(
        &fx,
        "extension_linkable_users",
        "tenant=acme",
        &writer.cookie,
    )
    .await;
    assert_eq!(linkable.status, StatusCode::OK, "{}", linkable.body);
    let users = linkable.json();
    let alice_row = users
        .as_array()
        .unwrap()
        .iter()
        .find(|user| user["username"] == "alice")
        .unwrap()
        .clone();
    assert_eq!(alice_row["extension"], serde_json::Value::Null);
    // Nessun campo oltre ai minimi.
    let mut keys: Vec<&str> = alice_row
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort_unstable();
    assert_eq!(keys, ["display_name", "extension", "id", "username"]);

    let linked = call(
        &fx,
        "extension_link_set",
        &format!("tenant=acme&number=101&user_id={}", alice.id),
        &writer.cookie,
    )
    .await;
    assert_eq!(linked.status, StatusCode::OK, "{}", linked.body);

    // Già legato altrove: 409 con il numero dell'altro interno.
    let taken = call(
        &fx,
        "extension_link_set",
        &format!("tenant=acme&number=102&user_id={}", alice.id),
        &writer.cookie,
    )
    .await;
    assert_eq!(taken.status, StatusCode::CONFLICT, "{}", taken.body);
    assert_eq!(taken.json()["message"], "Utente già legato all'interno 101");
    assert!(is_manage_message(taken.json()["message"].as_str().unwrap()));
    // Utente inesistente: 422 sul campo.
    let unknown = call(
        &fx,
        "extension_link_set",
        "tenant=acme&number=102&user_id=nessuno",
        &writer.cookie,
    )
    .await;
    assert_eq!(
        unknown.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{}",
        unknown.body
    );
    assert_eq!(unknown.json()["field"], "user_id");
    assert!(is_manage_message(
        unknown.json()["message"].as_str().unwrap()
    ));
    // Interno inesistente: 404.
    let missing = call(
        &fx,
        "extension_link_set",
        &format!("tenant=acme&number=999&user_id={}", alice.id),
        &writer.cookie,
    )
    .await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND, "{}", missing.body);

    // Scollega: `user_id` vuoto.
    let unlinked = call(
        &fx,
        "extension_link_set",
        "tenant=acme&number=101&user_id=",
        &writer.cookie,
    )
    .await;
    assert_eq!(unlinked.status, StatusCode::OK, "{}", unlinked.body);
    let detail = call(
        &fx,
        "extension_get",
        "tenant=acme&number=101",
        &writer.cookie,
    )
    .await;
    assert_eq!(detail.json()["user"], serde_json::Value::Null);
}

/// Pezzo 8, Step 4b: salvare il nome del chiamante dalla pagina non spegne
/// `phone_directory` (il documento delle scelte non si sostituisce intero).
#[tokio::test]
async fn caller_name_save_keeps_phone_directory() {
    let fx = fixture().await;
    let alice = person(&fx.state, "alice", vec![]).await;
    let db = tenant_db(&fx.state);
    yggdrasil_telephony::contacts::save_personal_settings(
        &db,
        &alice.id,
        &yggdrasil_telephony::contacts::PersonalSettings {
            caller_name: true,
            phone_directory: true,
        },
    )
    .await
    .unwrap();
    let saved = call(
        &fx,
        "personal_settings_save",
        "tenant=acme&caller_name=false",
        &alice.cookie,
    )
    .await;
    assert_eq!(saved.status, StatusCode::OK, "{}", saved.body);
    let settings = yggdrasil_telephony::contacts::load_personal_settings(&db, &alice.id)
        .await
        .unwrap();
    assert!(!settings.caller_name);
    assert!(settings.phone_directory);
}

// ------------------------------------------- rubrica sul telefono ----

/// Rubrica sui telefoni del tenant accesa, con l'elenco personale ammesso
/// o no.
async fn directory_on(fx: &Fixture, personal: bool) {
    use yggdrasil_telephony::provisioning::directory::{DirectorySettings, store};
    store::save_directory_settings(
        &tenant_db(&fx.state),
        &DirectorySettings {
            enabled: true,
            personal,
            ..DirectorySettings::default()
        },
        "amministratore",
    )
    .await
    .unwrap();
}

/// Il testo nell'HTML, anche con l'apostrofo codificato da Leptos.
fn html_has(html: &str, text: &str) -> bool {
    html.contains(text) || html.contains(&text.replace('\'', "&#x27;"))
}

/// Pezzo 8: lo Switch «Mostra i miei contatti sul telefono» con il testo
/// della spec §8.2, spento di predefinito, salvato solo per sé e senza
/// toccare il nome del chiamante.
#[tokio::test]
async fn phone_directory_switch_is_personal_and_off_by_default() {
    use yggdrasil_ui::personal_contacts as texts;

    let fx = fixture().await;
    let alice = person(&fx.state, "alice", vec![]).await;
    let bruno = person(&fx.state, "bruno", vec![]).await;
    make_extension(&fx, "101", "Alice interno").await;
    yggdrasil_telephony::contacts::link_user(&tenant_db(&fx.state), "101", Some(&alice.id))
        .await
        .unwrap();
    directory_on(&fx, true).await;

    let me = call(&fx, "personal_me", "tenant=acme", &alice.cookie).await;
    assert_eq!(me.status, StatusCode::OK, "{}", me.body);
    assert_eq!(me.json()["phone_directory"], false, "{}", me.body);
    assert_eq!(
        me.json()["phone_directory_unavailable"],
        serde_json::Value::Null
    );
    let html = page(&fx, "/acme/admin/me/contacts", &alice.cookie)
        .await
        .body;
    assert!(html_has(&html, texts::PHONE_DIRECTORY_SWITCH), "{html}");
    assert!(html_has(&html, texts::PHONE_DIRECTORY_HELP), "{html}");
    assert!(html_has(&html, texts::PHONE_DIRECTORY_NEVER), "{html}");
    assert!(html.contains("id=\"personal-phone-directory\""), "{html}");
    assert!(
        !html_has(&html, texts::PHONE_DIRECTORY_UNAVAILABLE),
        "{html}"
    );

    let saved = call(
        &fx,
        "personal_phone_directory_save",
        "tenant=acme&phone_directory=true",
        &alice.cookie,
    )
    .await;
    assert_eq!(saved.status, StatusCode::OK, "{}", saved.body);
    assert_eq!(saved.json()["phone_directory"], true);
    assert_eq!(saved.json()["caller_name"], true);
    let settings =
        yggdrasil_telephony::contacts::load_personal_settings(&tenant_db(&fx.state), &alice.id)
            .await
            .unwrap();
    assert!(settings.phone_directory && settings.caller_name);
    // La scelta di Alice non tocca quella di Bruno.
    let other = call(&fx, "personal_me", "tenant=acme", &bruno.cookie).await;
    assert_eq!(other.json()["phone_directory"], false);
    // Il nome del chiamante non spegne la rubrica sul telefono.
    let saved = call(
        &fx,
        "personal_settings_save",
        "tenant=acme&caller_name=false",
        &alice.cookie,
    )
    .await;
    assert_eq!(saved.json()["phone_directory"], true, "{}", saved.body);
}

/// Pezzo 8: lo Switch è disattivato e spiegato senza interno, con un
/// interno postazione e con i personali spenti dal tenant (o la rubrica
/// spenta).
#[tokio::test]
async fn phone_directory_switch_is_disabled_and_explained() {
    use yggdrasil_ui::personal_contacts as texts;

    let fx = fixture().await;
    let alice = person(&fx.state, "alice", vec![]).await;
    let reason = |reply: &Reply| reply.json()["phone_directory_unavailable"].clone();

    // Nessun interno.
    directory_on(&fx, true).await;
    let me = call(&fx, "personal_me", "tenant=acme", &alice.cookie).await;
    assert_eq!(reason(&me), "senza_interno", "{}", me.body);
    let html = page(&fx, "/acme/admin/me/contacts", &alice.cookie)
        .await
        .body;
    assert!(
        html_has(&html, texts::PHONE_DIRECTORY_NO_EXTENSION),
        "{html}"
    );
    assert!(
        html_has(&html, texts::PHONE_DIRECTORY_UNAVAILABLE),
        "{html}"
    );
    let switch = html
        .split("id=\"personal-phone-directory\"")
        .nth(1)
        .and_then(|rest| rest.split('>').next())
        .unwrap_or_else(|| panic!("{html}"));
    assert!(switch.contains("disabled"), "{switch}");

    // Interno postazione.
    make_extension(&fx, "101", "Alice interno").await;
    let db = tenant_db(&fx.state);
    yggdrasil_telephony::contacts::link_user(&db, "101", Some(&alice.id))
        .await
        .unwrap();
    yggdrasil_telephony::extension::set_extension_options(&db, "101", None, 1, None, true)
        .await
        .unwrap();
    let me = call(&fx, "personal_me", "tenant=acme", &alice.cookie).await;
    assert_eq!(reason(&me), "postazione", "{}", me.body);
    let html = page(&fx, "/acme/admin/me/contacts", &alice.cookie)
        .await
        .body;
    assert!(html_has(&html, texts::PHONE_DIRECTORY_HOT_DESK), "{html}");

    // Personali spenti dal tenant.
    yggdrasil_telephony::extension::set_extension_options(&db, "101", None, 1, None, false)
        .await
        .unwrap();
    directory_on(&fx, false).await;
    let me = call(&fx, "personal_me", "tenant=acme", &alice.cookie).await;
    assert_eq!(reason(&me), "spenti", "{}", me.body);
    let html = page(&fx, "/acme/admin/me/contacts", &alice.cookie)
        .await
        .body;
    assert!(html_has(&html, texts::PHONE_DIRECTORY_TENANT_OFF), "{html}");
    directory_on(&fx, true).await;
    let me = call(&fx, "personal_me", "tenant=acme", &alice.cookie).await;
    assert_eq!(reason(&me), serde_json::Value::Null, "{}", me.body);
}

/// Pezzo 8, spec §8.6: l'ultimo scaricamento dei propri contatti, solo
/// all'utente a cui appartengono.
#[tokio::test]
async fn phone_directory_last_only_for_self() {
    use yggdrasil_ui::personal_contacts as texts;

    let fx = fixture().await;
    let alice = person(&fx.state, "alice", vec![]).await;
    let bruno = person(&fx.state, "bruno", vec![]).await;
    tenant_db(&fx.state)
        .collection::<mongodb::bson::Document>("phones")
        .insert_one(mongodb::bson::doc! {
            "_id": "805ec0aa1601",
            "last_personal": {
                "at": mongodb::bson::DateTime::from_millis(1_796_640_000_000),
                "ip": "192.0.2.10",
                "user_id": alice.id.clone(),
                "entries": 3,
            },
        })
        .await
        .unwrap();
    let me = call(&fx, "personal_me", "tenant=acme", &alice.cookie).await;
    assert_eq!(
        me.json()["phone_directory_last"]["ip"],
        "192.0.2.10",
        "{}",
        me.body
    );
    assert_eq!(
        me.json()["phone_directory_last"]["at_unix"],
        1_796_640_000,
        "{}",
        me.body
    );
    let html = page(&fx, "/acme/admin/me/contacts", &alice.cookie)
        .await
        .body;
    assert!(html_has(&html, texts::PHONE_DIRECTORY_LAST), "{html}");
    assert!(html.contains("192.0.2.10"), "{html}");
    let other = call(&fx, "personal_me", "tenant=acme", &bruno.cookie).await;
    assert_eq!(
        other.json()["phone_directory_last"],
        serde_json::Value::Null,
        "{}",
        other.body
    );
    let html = page(&fx, "/acme/admin/me/contacts", &bruno.cookie)
        .await
        .body;
    assert!(!html.contains("192.0.2.10"), "{html}");
}
