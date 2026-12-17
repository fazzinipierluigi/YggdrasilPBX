//! Pannello del portafoglio credenziali (Fase 5, pezzo 1, Task 4), dal router
//! della UI con MongoDB:
//! - pagina e server function dichiarate con `Vault` del tenant; senza
//!   `Vault: Elenco` la voce «Credenziali» non c'è e tutto risponde 403;
//! - creazione, elenco, dettaglio, modifica, sostituzione e cancellazione:
//!   il valore non compare mai in una risposta né in una pagina;
//! - errori con i testi nostri (nome doppio, campi non validi, chiave
//!   mancante, credenziale in uso).

use crate::common;
use crate::common::ui::signed_cookie;

use axum::http::{StatusCode, header};
use futures::future::BoxFuture;
use mongodb::bson::DateTime;
use std::sync::Arc;
use tower::ServiceExt;
use yggdrasil_acl::{GrantEntry, Level, Module, Role, assign_roles};
use yggdrasil_auth::session::{TENANT_SESSIONS_COLLECTION, create_session};
use yggdrasil_db::{TenantDocument, TenantSlug, TenantStatus};
use yggdrasil_server::auth::SESSION_COOKIE_NAME;
use yggdrasil_server::ui_auth::{UI_PAGES, UI_SERVER_FNS, UiAccess};
use yggdrasil_server::{AppState, ui};
use yggdrasil_ui::server::is_manage_message;
use yggdrasil_ui::vault as texts;
use yggdrasil_vault::{Reference, SecretReferences, VAULT_MIGRATIONS, Vault, VaultError};

/// Valori da cercare nelle risposte: lunghi almeno 16 caratteri, con un
/// indizio (gli ultimi 4) diverso dal resto.
const MARKER: &str = "marcatore-segreto-UNO-ABCD";
const MARKER_2: &str = "marcatore-segreto-DUE-WXYZ";

struct Fixture {
    _mongo: common::TestMongo,
    _data: tempfile::TempDir,
    state: AppState,
    router: axum::Router,
}

async fn fixture_with(references: Option<Arc<dyn SecretReferences>>) -> Fixture {
    let mongo = common::start().await;
    let ctx = yggdrasil_db::MongoContext::connect(&mongo.uri)
        .await
        .unwrap();
    let data = tempfile::tempdir().unwrap();
    let mut state = AppState {
        vault: Vault::load(data.path()).unwrap(),
        ..AppState::for_tests(ctx)
    };
    if let Some(references) = references {
        state = state.with_secret_references(references);
    }
    state
        .mongo
        .control()
        .collection::<TenantDocument>("tenants")
        .insert_one(TenantDocument {
            slug: "acme".to_string(),
            display_name: "Azienda acme".to_string(),
            status: TenantStatus::Active,
            created_at: DateTime::now(),
        })
        .await
        .unwrap();
    let db = state.mongo.tenant(&TenantSlug::parse("acme").unwrap());
    yggdrasil_db::apply_pending(&db, &yggdrasil_telephony::TELEPHONY_MIGRATIONS)
        .await
        .unwrap();
    yggdrasil_db::apply_pending(&db, &yggdrasil_acl::SEED_MIGRATIONS)
        .await
        .unwrap();
    yggdrasil_db::apply_pending(&db, &VAULT_MIGRATIONS)
        .await
        .unwrap();
    let router = ui::router(state.clone());
    Fixture {
        _mongo: mongo,
        _data: data,
        state,
        router,
    }
}

async fn fixture() -> Fixture {
    fixture_with(None).await
}

fn db(state: &AppState) -> mongodb::Database {
    state.mongo.tenant(&TenantSlug::parse("acme").unwrap())
}

/// Ruolo personalizzato `slug` di `acme` con queste voci.
async fn role(state: &AppState, slug: &str, grants: &[(Module, Level)]) {
    db(state)
        .collection::<Role>("roles")
        .insert_one(Role {
            slug: slug.to_string(),
            name: format!("Ruolo {slug}"),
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
}

/// Cookie di sessione di un utente di `acme` con questi ruoli.
async fn person(state: &AppState, username: &str, roles: &[&str]) -> String {
    let slug = TenantSlug::parse("acme").unwrap();
    let user = yggdrasil_auth::user::create_user(
        &db(state),
        &format!("Nome {username}"),
        username,
        None,
        "password123",
    )
    .await
    .unwrap();
    if !roles.is_empty() {
        assign_roles(
            &state.mongo,
            &slug,
            &user.user_id,
            roles.iter().map(|role| role.to_string()).collect(),
        )
        .await
        .unwrap();
    }
    let session = create_session(
        &db(state),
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

    fn message(&self) -> String {
        self.json()["message"]
            .as_str()
            .unwrap_or_default()
            .to_string()
    }
}

async fn send(router: &axum::Router, request: axum::http::Request<axum::body::Body>) -> Reply {
    let response = router.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 16 * 1024 * 1024)
        .await
        .unwrap();
    Reply {
        status,
        body: String::from_utf8(bytes.to_vec()).unwrap(),
    }
}

async fn page_on(router: &axum::Router, uri: &str, cookie: &str) -> Reply {
    send(
        router,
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

async fn call_on(router: &axum::Router, function: &str, body: &str, cookie: &str) -> Reply {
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

async fn page(fx: &Fixture, uri: &str, cookie: &str) -> Reply {
    page_on(&fx.router, uri, cookie).await
}

async fn call(fx: &Fixture, function: &str, body: &str, cookie: &str) -> Reply {
    call_on(&fx.router, function, body, cookie).await
}

fn level_of(access: UiAccess) -> Option<Level> {
    match access {
        UiAccess::Tenant(required) if required.module == Module::Vault => Some(required.level),
        _ => None,
    }
}

#[test]
fn pages_and_functions_declared() {
    let page = UI_PAGES
        .iter()
        .find(|page| page.path == "/{tenant}/admin/vault")
        .expect("pagina non dichiarata");
    assert_eq!(level_of(page.access), Some(Level::Elenco));
    for (path, level) in [
        ("/api/ui_vault_list", Level::Elenco),
        ("/api/ui_vault_get", Level::Lettura),
        ("/api/ui_vault_create", Level::Scrittura),
        ("/api/ui_vault_update", Level::Scrittura),
        ("/api/ui_vault_set_value", Level::Scrittura),
        ("/api/ui_vault_delete", Level::Scrittura),
    ] {
        let function = UI_SERVER_FNS
            .iter()
            .find(|function| function.path == path)
            .unwrap_or_else(|| panic!("{path} non dichiarata"));
        assert_eq!(level_of(function.access), Some(level), "{path}");
    }
}

fn create_body(name: &str, kind: &str, username: &str, value: &str) -> String {
    format!(
        "tenant=acme&name={name}&description=Per+il+CRM&kind={kind}&username={username}&value={value}"
    )
}

#[tokio::test]
async fn ui_vault_requires_module() {
    let fx = fixture().await;
    let nobody = person(&fx.state, "nessuno", &[]).await;
    role(&fx.state, "lettori", &[(Module::Vault, Level::Elenco)]).await;
    let reader = person(&fx.state, "lettore", &["lettori"]).await;
    let admin = person(&fx.state, "admin", &["tenant-admin"]).await;

    // Senza `Vault: Elenco`: la voce non c'è, pagina e server function 403.
    let html = page(&fx, "/acme/admin/me/tokens", &nobody).await;
    assert_eq!(html.status, StatusCode::OK, "{}", html.body);
    assert!(
        !html.body.contains("href=\"/acme/admin/vault\""),
        "{}",
        html.body
    );
    assert_eq!(
        page(&fx, "/acme/admin/vault", &nobody).await.status,
        StatusCode::FORBIDDEN
    );
    for (function, body) in [
        ("ui_vault_list", "tenant=acme".to_string()),
        (
            "ui_vault_get",
            "tenant=acme&id=0123456789abcdef01234567".to_string(),
        ),
        ("ui_vault_create", create_body("crm", "token", "", MARKER)),
        (
            "ui_vault_update",
            "tenant=acme&id=0123456789abcdef01234567&name=crm&description=&username=".to_string(),
        ),
        (
            "ui_vault_set_value",
            format!("tenant=acme&id=0123456789abcdef01234567&value={MARKER}"),
        ),
        (
            "ui_vault_delete",
            "tenant=acme&id=0123456789abcdef01234567".to_string(),
        ),
    ] {
        let reply = call(&fx, function, &body, &nobody).await;
        assert_eq!(
            reply.status,
            StatusCode::FORBIDDEN,
            "{function}: {}",
            reply.body
        );
        assert!(!reply.body.contains(MARKER), "{}", reply.body);
    }

    // Con `Vault: Elenco`: voce, pagina ed elenco; le scritture restano 403.
    let html = page(&fx, "/acme/admin/vault", &reader).await;
    assert_eq!(html.status, StatusCode::OK, "{}", html.body);
    assert!(
        html.body.contains("href=\"/acme/admin/vault\""),
        "{}",
        html.body
    );
    assert!(html.body.contains(texts::NAV_GROUP), "{}", html.body);
    assert!(html.body.contains(texts::TITLE), "{}", html.body);
    // Chi non scrive non vede «Nuova credenziale».
    assert!(!html.body.contains(texts::NEW_SECRET), "{}", html.body);
    assert_eq!(
        call(&fx, "ui_vault_list", "tenant=acme", &reader)
            .await
            .status,
        StatusCode::OK
    );
    assert_eq!(
        call(
            &fx,
            "ui_vault_create",
            &create_body("crm", "token", "", MARKER),
            &reader
        )
        .await
        .status,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        call(
            &fx,
            "ui_vault_get",
            "tenant=acme&id=0123456789abcdef01234567",
            &reader
        )
        .await
        .status,
        StatusCode::FORBIDDEN
    );

    // Il `tenant-admin` ha `Scrittura` (seed 15) e vede il pulsante.
    let html = page(&fx, "/acme/admin/vault", &admin).await;
    assert_eq!(html.status, StatusCode::OK, "{}", html.body);
    assert!(html.body.contains(texts::NEW_SECRET), "{}", html.body);
}

/// Pagina e risposte senza alcuna traccia del valore intero.
fn assert_no_value(reply: &Reply) {
    assert!(!reply.body.contains(MARKER), "{}", reply.body);
    assert!(!reply.body.contains(MARKER_2), "{}", reply.body);
    assert!(!reply.body.contains("\"value\""), "{}", reply.body);
    assert!(!reply.body.contains("marcatore"), "{}", reply.body);
}

#[tokio::test]
async fn ui_vault_crud_never_returns_value() {
    let fx = fixture().await;
    let admin = person(&fx.state, "admin", &["tenant-admin"]).await;

    let created = call(
        &fx,
        "ui_vault_create",
        &create_body("CRM+principale", "token", "", MARKER),
        &admin,
    )
    .await;
    assert_eq!(created.status, StatusCode::OK, "{}", created.body);
    assert_no_value(&created);
    let json = created.json();
    let id = json["id"].as_str().unwrap().to_string();
    assert_eq!(json["name"], "CRM principale");
    assert_eq!(json["kind"], "token");
    assert_eq!(json["value_set"], true);
    assert_eq!(json["value_hint"], "ABCD");
    assert_eq!(json["decryptable"], true);

    // Un tipo `basic` con utente.
    let basic = call(
        &fx,
        "ui_vault_create",
        &create_body("Posta", "basic", "mario", "password-lunga-1234"),
        &admin,
    )
    .await;
    assert_eq!(basic.status, StatusCode::OK, "{}", basic.body);
    assert_eq!(basic.json()["username"], "mario");
    assert!(
        !basic.body.contains("password-lunga-1234"),
        "{}",
        basic.body
    );

    // Elenco, dettaglio e pagina: mai il valore.
    let list = call(&fx, "ui_vault_list", "tenant=acme", &admin).await;
    assert_eq!(list.status, StatusCode::OK, "{}", list.body);
    assert_no_value(&list);
    assert_eq!(list.json()["items"].as_array().unwrap().len(), 2);
    assert_eq!(list.json()["can_write"], true);
    assert_eq!(list.json()["undecryptable"], false);
    let detail = call(&fx, "ui_vault_get", &format!("tenant=acme&id={id}"), &admin).await;
    assert_eq!(detail.status, StatusCode::OK, "{}", detail.body);
    assert_no_value(&detail);
    assert_eq!(detail.json()["row"]["id"], id);
    assert_eq!(detail.json()["used_by"].as_array().unwrap().len(), 0);
    let html = page(&fx, "/acme/admin/vault", &admin).await;
    assert_eq!(html.status, StatusCode::OK, "{}", html.body);
    assert!(!html.body.contains(MARKER), "{}", html.body);
    assert!(!html.body.contains("password-lunga-1234"), "{}", html.body);
    assert!(html.body.contains("CRM principale"), "{}", html.body);
    assert!(html.body.contains("Posta"), "{}", html.body);
    // Indizio, tipo e azioni della riga.
    assert!(html.body.contains("…ABCD"), "{}", html.body);
    assert!(html.body.contains("Utente e password"), "{}", html.body);
    assert!(html.body.contains(texts::SET_VALUE), "{}", html.body);

    // Modifica: nome, descrizione, utente.
    let updated = call(
        &fx,
        "ui_vault_update",
        &format!("tenant=acme&id={id}&name=CRM+nuovo&description=&username="),
        &admin,
    )
    .await;
    assert_eq!(updated.status, StatusCode::OK, "{}", updated.body);
    assert_no_value(&updated);
    assert_eq!(updated.json()["name"], "CRM nuovo");

    // Sostituzione del valore: l'indizio cambia, il valore no.
    let replaced = call(
        &fx,
        "ui_vault_set_value",
        &format!("tenant=acme&id={id}&value={MARKER_2}"),
        &admin,
    )
    .await;
    assert_eq!(replaced.status, StatusCode::OK, "{}", replaced.body);
    assert_no_value(&replaced);
    assert_eq!(replaced.json()["value_hint"], "WXYZ");
    let html = page(&fx, "/acme/admin/vault", &admin).await;
    assert!(!html.body.contains(MARKER_2), "{}", html.body);
    assert!(html.body.contains("…WXYZ"), "{}", html.body);

    // Cancellazione.
    let deleted = call(
        &fx,
        "ui_vault_delete",
        &format!("tenant=acme&id={id}"),
        &admin,
    )
    .await;
    assert_eq!(deleted.status, StatusCode::OK, "{}", deleted.body);
    let list = call(&fx, "ui_vault_list", "tenant=acme", &admin).await;
    assert_eq!(list.json()["items"].as_array().unwrap().len(), 1);
    let gone = call(&fx, "ui_vault_get", &format!("tenant=acme&id={id}"), &admin).await;
    assert_eq!(gone.status, StatusCode::NOT_FOUND, "{}", gone.body);
    assert_eq!(gone.message(), texts::NOT_FOUND);
}

#[tokio::test]
async fn list_paginates_by_cursor() {
    let fx = fixture().await;
    let admin = person(&fx.state, "admin", &["tenant-admin"]).await;
    for index in 0..3 {
        let reply = call(
            &fx,
            "ui_vault_create",
            &create_body(&format!("segreto+{index}"), "token", "", MARKER),
            &admin,
        )
        .await;
        assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    }
    // Una pagina di 50: niente cursore con tre voci.
    let list = call(&fx, "ui_vault_list", "tenant=acme", &admin).await;
    assert!(list.json()["next_after"].is_null(), "{}", list.body);
    // Un cursore illeggibile non esce come testo del dominio.
    let bad = call(&fx, "ui_vault_list", "tenant=acme&after=boh", &admin).await;
    assert!(bad.status.is_client_error(), "{}", bad.body);
    assert!(is_manage_message(&bad.message()), "{}", bad.body);
}

#[tokio::test]
async fn validation_and_conflicts_use_our_texts() {
    let fx = fixture().await;
    let admin = person(&fx.state, "admin", &["tenant-admin"]).await;
    let check = |reply: Reply, status: StatusCode, field: Option<&str>, message: &str| {
        assert_eq!(reply.status, status, "{}", reply.body);
        match field {
            Some(field) => assert_eq!(reply.json()["field"], field, "{}", reply.body),
            None => assert!(reply.json()["field"].is_null(), "{}", reply.body),
        }
        assert_eq!(reply.message(), message);
        assert!(is_manage_message(&reply.message()));
        assert!(!reply.body.contains(MARKER), "{}", reply.body);
    };
    check(
        call(
            &fx,
            "ui_vault_create",
            &create_body("", "token", "", MARKER),
            &admin,
        )
        .await,
        StatusCode::UNPROCESSABLE_ENTITY,
        Some("name"),
        texts::INVALID_NAME,
    );
    check(
        call(
            &fx,
            "ui_vault_create",
            &create_body("bad%21name", "token", "", MARKER),
            &admin,
        )
        .await,
        StatusCode::UNPROCESSABLE_ENTITY,
        Some("name"),
        texts::INVALID_NAME,
    );
    check(
        call(
            &fx,
            "ui_vault_create",
            &create_body("crm", "boh", "", MARKER),
            &admin,
        )
        .await,
        StatusCode::UNPROCESSABLE_ENTITY,
        Some("kind"),
        texts::INVALID_KIND,
    );
    check(
        call(
            &fx,
            "ui_vault_create",
            &create_body("crm", "token", "mario", MARKER),
            &admin,
        )
        .await,
        StatusCode::UNPROCESSABLE_ENTITY,
        Some("username"),
        texts::INVALID_USERNAME,
    );
    check(
        call(
            &fx,
            "ui_vault_create",
            &create_body("crm", "token", "", ""),
            &admin,
        )
        .await,
        StatusCode::UNPROCESSABLE_ENTITY,
        Some("value"),
        texts::INVALID_VALUE,
    );
    // Il nome doppio, senza distinguere le maiuscole.
    let first = call(
        &fx,
        "ui_vault_create",
        &create_body("crm", "token", "", MARKER),
        &admin,
    )
    .await;
    assert_eq!(first.status, StatusCode::OK, "{}", first.body);
    check(
        call(
            &fx,
            "ui_vault_create",
            &create_body("CRM", "token", "", MARKER),
            &admin,
        )
        .await,
        StatusCode::CONFLICT,
        Some("name"),
        texts::DUPLICATE_NAME,
    );
    check(
        call(
            &fx,
            "ui_vault_get",
            "tenant=acme&id=0123456789abcdef01234567",
            &admin,
        )
        .await,
        StatusCode::NOT_FOUND,
        None,
        texts::NOT_FOUND,
    );
}

/// Chi usa il segreto: per la prova, sempre un riferimento.
struct UsedBy(&'static str);

impl SecretReferences for UsedBy {
    fn used_by<'a>(
        &'a self,
        _db: &'a mongodb::Database,
        _secret_id: &'a str,
    ) -> BoxFuture<'a, Result<Vec<Reference>, VaultError>> {
        let name = self.0.to_string();
        Box::pin(async move {
            Ok(vec![Reference {
                kind: "actuator",
                id: "a1".to_string(),
                name,
            }])
        })
    }
}

#[tokio::test]
async fn delete_in_use_says_who_uses_it() {
    // I nomi degli attuatori hanno spazi («<numero> <nome>»): ogni
    // riferimento resta una voce dell'elenco strutturato `users`, mai testo
    // nel messaggio.
    for (name, expected) in [
        ("Notifica", "Attuatore Notifica"),
        ("600 Notifica CRM", "Attuatore 600 Notifica CRM"),
    ] {
        let fx = fixture_with(Some(Arc::new(UsedBy(name)))).await;
        let admin = person(&fx.state, "admin", &["tenant-admin"]).await;
        let created = call(
            &fx,
            "ui_vault_create",
            &create_body("crm", "token", "", MARKER),
            &admin,
        )
        .await;
        let id = created.json()["id"].as_str().unwrap().to_string();
        let reply = call(
            &fx,
            "ui_vault_delete",
            &format!("tenant=acme&id={id}"),
            &admin,
        )
        .await;
        assert_eq!(reply.status, StatusCode::CONFLICT, "{}", reply.body);
        assert_eq!(reply.message(), texts::IN_USE);
        assert!(is_manage_message(&reply.message()), "{}", reply.message());
        let users = reply.json()["users"].clone();
        assert_eq!(users, serde_json::json!([expected]), "{}", reply.body);
        // Il segreto c'è ancora.
        let list = call(&fx, "ui_vault_list", "tenant=acme", &admin).await;
        assert_eq!(list.json()["items"].as_array().unwrap().len(), 1);
    }
}

#[tokio::test]
async fn missing_key_is_vault_unavailable_and_flagged() {
    let fx = fixture().await;
    let admin = person(&fx.state, "admin", &["tenant-admin"]).await;
    let created = call(
        &fx,
        "ui_vault_create",
        &create_body("crm", "token", "", MARKER),
        &admin,
    )
    .await;
    assert_eq!(created.status, StatusCode::OK, "{}", created.body);
    let id = created.json()["id"].as_str().unwrap().to_string();

    // Lo stesso database con un portafoglio senza la chiave.
    let empty = tempfile::tempdir().unwrap();
    let state = AppState {
        vault: Vault::load(empty.path()).unwrap(),
        ..fx.state.clone()
    };
    let router = ui::router(state);
    let reply = call_on(
        &router,
        "ui_vault_create",
        &create_body("altro", "token", "", MARKER),
        &admin,
    )
    .await;
    assert_eq!(
        reply.status,
        StatusCode::SERVICE_UNAVAILABLE,
        "{}",
        reply.body
    );
    assert_eq!(reply.message(), texts::VAULT_UNAVAILABLE);
    assert!(is_manage_message(&reply.message()));
    let reply = call_on(
        &router,
        "ui_vault_set_value",
        &format!("tenant=acme&id={id}&value={MARKER_2}"),
        &admin,
    )
    .await;
    assert_eq!(
        reply.status,
        StatusCode::SERVICE_UNAVAILABLE,
        "{}",
        reply.body
    );
    assert_eq!(reply.message(), texts::VAULT_UNAVAILABLE);

    // L'elenco funziona, segnala «non decifrabile» e la pagina mostra
    // l'avviso e il badge.
    let list = call_on(&router, "ui_vault_list", "tenant=acme", &admin).await;
    assert_eq!(list.status, StatusCode::OK, "{}", list.body);
    assert_eq!(list.json()["undecryptable"], true);
    assert_eq!(list.json()["items"][0]["decryptable"], false);
    assert_no_value(&list);
    let html = page_on(&router, "/acme/admin/vault", &admin).await;
    assert_eq!(html.status, StatusCode::OK, "{}", html.body);
    assert!(
        html.body.contains(texts::UNDECRYPTABLE_ALERT_TITLE),
        "{}",
        html.body
    );
    assert!(html.body.contains(texts::NOT_DECRYPTABLE), "{}", html.body);
    assert!(!html.body.contains(MARKER), "{}", html.body);
}
