//! Pannello web delle applicazioni e dei loro token (Fase 4, pezzo 2,
//! Task 7), dal router della UI con MongoDB:
//! - pagine e server function dichiarate con `Applications`;
//! - la voce «Applicazioni» della barra solo con `Applications: Elenco`;
//! - elenco e scheda mostrano nome, stato, token attivi, ultimo uso e
//!   prefisso, mai il valore né l'hash; il valore esce solo nella risposta
//!   della creazione del token;
//! - le azioni che il servizio rifiuterebbe (§6) non compaiono; l'editor dei
//!   permessi non ha `Users` né `Applications` e spegne i livelli sopra i
//!   propri;
//! - revoca, sospensione, riattivazione e cancellazione vanno e tornano.

use crate::common;

use axum::http::{StatusCode, header};
use axum::response::IntoResponse;
use axum_extra::extract::cookie::{Cookie, SignedCookieJar};
use mongodb::bson::{DateTime, doc};
use tower::ServiceExt;
use yggdrasil_acl::{GrantEntry, Level, Module, Role, assign_roles};
use yggdrasil_auth::app_token::{
    APP_TOKENS_COLLECTION, APPLICATIONS_COLLECTION, AppTokenDoc, ApplicationDoc,
};
use yggdrasil_auth::session::{TENANT_SESSIONS_COLLECTION, create_session};
use yggdrasil_db::{TenantDocument, TenantSlug, TenantStatus};
use yggdrasil_server::auth::SESSION_COOKIE_NAME;
use yggdrasil_server::ui_auth::{UI_PAGES, UI_SERVER_FNS, UiAccess};
use yggdrasil_server::{AppState, ui};
use yggdrasil_ui::applications as texts;
use yggdrasil_ui::server::is_manage_message;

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
    let router = ui::router(state.clone());
    Fixture {
        _mongo: mongo,
        state,
        router,
    }
}

fn db(state: &AppState) -> mongodb::Database {
    state.mongo.tenant(&TenantSlug::parse("acme").unwrap())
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
    signed_cookie(state, session.token)
}

/// Applicazione scritta direttamente nel DB, fuori dalle regole.
async fn insert_app(state: &AppState, name: &str, grants: &[(Module, Level)]) -> String {
    let id = uuid::Uuid::new_v4().to_string();
    db(state)
        .collection::<ApplicationDoc>(APPLICATIONS_COLLECTION)
        .insert_one(ApplicationDoc {
            id: id.clone(),
            name: name.to_string(),
            description: None,
            grants: grants
                .iter()
                .map(|(module, level)| GrantEntry {
                    module: *module,
                    level: *level,
                })
                .collect(),
            active: true,
            created_at: DateTime::now(),
            updated_at: DateTime::now(),
            created_by: "altro".to_string(),
        })
        .await
        .unwrap();
    id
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

/// Crea un'applicazione dal pannello e ne dà l'id.
async fn create_app(fx: &Fixture, cookie: &str, name: &str, grants: &str) -> String {
    let created = call(
        fx,
        "ui_applications_create",
        &format!("tenant=acme&name={name}&description=&grants={grants}"),
        cookie,
    )
    .await;
    assert_eq!(created.status, StatusCode::OK, "{}", created.body);
    created.json()["id"].as_str().unwrap().to_string()
}

/// Crea un token dal pannello e ne dà la risposta.
async fn create_token(fx: &Fixture, cookie: &str, id: &str, label: &str) -> serde_json::Value {
    let created = call(
        fx,
        "ui_applications_token_create",
        &format!("tenant=acme&id={id}&label={label}&expires_on="),
        cookie,
    )
    .await;
    assert_eq!(created.status, StatusCode::OK, "{}", created.body);
    created.json()
}

fn level_of(access: UiAccess) -> Option<Level> {
    match access {
        UiAccess::Tenant(required) if required.module == Module::Applications => {
            Some(required.level)
        }
        _ => None,
    }
}

#[test]
fn pages_declared_with_permissions() {
    let page_level = |path: &str| {
        UI_PAGES
            .iter()
            .find(|page| page.path == path)
            .map(|page| level_of(page.access))
            .unwrap_or_else(|| panic!("{path} non dichiarata"))
    };
    assert_eq!(
        page_level("/{tenant}/admin/applications"),
        Some(Level::Elenco)
    );
    assert_eq!(
        page_level("/{tenant}/admin/applications/{id}"),
        Some(Level::Lettura)
    );
    for (path, level) in [
        ("/api/ui_applications_list", Level::Elenco),
        ("/api/ui_applications_get", Level::Lettura),
        ("/api/ui_applications_create", Level::Scrittura),
        ("/api/ui_applications_update", Level::Scrittura),
        ("/api/ui_applications_delete", Level::Scrittura),
        ("/api/ui_applications_token_create", Level::Scrittura),
        ("/api/ui_applications_token_revoke", Level::Scrittura),
    ] {
        let access = UI_SERVER_FNS
            .iter()
            .find(|function| function.path == path)
            .unwrap_or_else(|| panic!("{path} non dichiarata"))
            .access;
        assert_eq!(level_of(access), Some(level), "{path}");
    }
}

#[tokio::test]
async fn nav_shows_applications_only_with_permission() {
    let fx = fixture().await;
    let nobody = person(&fx.state, "nessuno", &[]).await;
    role(
        &fx.state,
        "integratori",
        &[(Module::Applications, Level::Elenco)],
    )
    .await;
    let reader = person(&fx.state, "lettore", &["integratori"]).await;

    let html = page(&fx, "/acme/admin/me/contacts", &nobody.clone()).await;
    assert_eq!(html.status, StatusCode::OK);
    assert!(
        !html.body.contains("href=\"/acme/admin/applications\""),
        "{}",
        html.body
    );
    assert_eq!(
        page(&fx, "/acme/admin/applications", &nobody).await.status,
        StatusCode::FORBIDDEN
    );

    // Solo `Applications: Elenco`: il gruppo c'è con la sola voce delle
    // applicazioni.
    let html = page(&fx, "/acme/admin/me/contacts", &reader).await;
    assert!(
        html.body.contains(yggdrasil_ui::users::NAV_GROUP),
        "{}",
        html.body
    );
    assert!(html.body.contains("href=\"/acme/admin/applications\""));
    assert!(!html.body.contains("href=\"/acme/admin/users\""));
    let list = page(&fx, "/acme/admin/applications", &reader).await;
    assert_eq!(list.status, StatusCode::OK, "{}", list.body);
    assert!(list.body.contains(texts::DESCRIPTION), "{}", list.body);
    // Con `Elenco` niente creazione, e la scheda (`Lettura`) è chiusa.
    assert!(!list.body.contains(texts::NEW_APPLICATION), "{}", list.body);
    assert_eq!(
        page(&fx, "/acme/admin/applications/qualunque", &reader)
            .await
            .status,
        StatusCode::FORBIDDEN
    );
}

#[tokio::test]
async fn list_and_detail_render() {
    let fx = fixture().await;
    let admin = person(&fx.state, "admin", &["tenant-admin"]).await;
    let id = create_app(&fx, &admin, "Gestionale", "Cdr:Lettura,Contacts:Scrittura").await;
    let created = create_token(&fx, &admin, &id, "server").await;
    let value = created["value"].as_str().unwrap().to_string();
    let token_id = created["token"]["id"].as_str().unwrap().to_string();
    let prefix = created["token"]["prefix"].as_str().unwrap().to_string();
    // Un uso noto, per vedere l'ultimo uso nell'elenco e nella scheda.
    let used = DateTime::from_millis(1_790_000_000_000);
    db(&fx.state)
        .collection::<AppTokenDoc>(APP_TOKENS_COLLECTION)
        .update_one(
            doc! { "_id": &token_id },
            doc! { "$set": { "last_used_at": used } },
        )
        .await
        .unwrap();
    let hash = db(&fx.state)
        .collection::<AppTokenDoc>(APP_TOKENS_COLLECTION)
        .find_one(doc! { "_id": &token_id })
        .await
        .unwrap()
        .unwrap()
        .secret_hash;
    let used_label = yggdrasil_ui::pages::dashboard::format_restart(1_790_000_000);

    let list = page(&fx, "/acme/admin/applications", &admin).await;
    assert_eq!(list.status, StatusCode::OK, "{}", list.body);
    assert!(list.body.contains("Gestionale"), "{}", list.body);
    assert!(list.body.contains(texts::STATUS_ACTIVE), "{}", list.body);
    assert!(
        list.body.contains(&texts::grants_summary(2)),
        "{}",
        list.body
    );
    assert!(list.body.contains(&used_label), "{}", list.body);
    assert!(
        list.body
            .contains(&format!("href=\"/acme/admin/applications/{id}\""))
    );
    assert!(!list.body.contains(&value));
    assert!(!list.body.contains(&hash));

    let detail = page(&fx, &format!("/acme/admin/applications/{id}"), &admin).await;
    assert_eq!(detail.status, StatusCode::OK, "{}", detail.body);
    assert!(detail.body.contains("Gestionale"), "{}", detail.body);
    assert!(detail.body.contains("server"), "{}", detail.body);
    assert!(detail.body.contains(&prefix), "{}", detail.body);
    assert!(detail.body.contains(texts::TOKEN_ACTIVE), "{}", detail.body);
    assert!(detail.body.contains(&used_label), "{}", detail.body);
    assert!(detail.body.contains(texts::NEW_TOKEN), "{}", detail.body);
    assert!(!detail.body.contains(&value));
    assert!(!detail.body.contains(&hash));

    // Un'applicazione che non c'è: la pagina dice perché.
    let missing = page(&fx, "/acme/admin/applications/nessuna", &admin).await;
    assert!(
        missing.body.contains(texts::APPLICATION_NOT_FOUND),
        "{}",
        missing.body
    );
}

#[tokio::test]
async fn token_value_only_in_create_response() {
    let fx = fixture().await;
    let admin = person(&fx.state, "admin", &["tenant-admin"]).await;
    let id = create_app(&fx, &admin, "Centralino", "Cdr:Elenco").await;
    let created = create_token(&fx, &admin, &id, "").await;
    let value = created["value"].as_str().unwrap().to_string();
    assert!(value.starts_with("yggt_acme_"), "{value}");
    let secret = value.rsplit('_').next().unwrap().to_string();
    assert_eq!(secret.len(), 43);
    assert_eq!(created["token"]["state"], "active");
    assert!(value.starts_with(created["token"]["prefix"].as_str().unwrap()));

    for reply in [
        call(
            &fx,
            "ui_applications_get",
            &format!("tenant=acme&id={id}"),
            &admin,
        )
        .await,
        call(&fx, "ui_applications_list", "tenant=acme", &admin).await,
    ] {
        assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
        assert!(!reply.body.contains(&secret), "{}", reply.body);
        assert!(!reply.body.contains("\"value\""), "{}", reply.body);
    }
    let detail = call(
        &fx,
        "ui_applications_get",
        &format!("tenant=acme&id={id}"),
        &admin,
    )
    .await;
    assert_eq!(detail.json()["tokens"][0]["state"], "active");

    // Gli argomenti della server function non portano segreti: solo tenant,
    // applicazione, etichetta e giorno di scadenza.
    let args = serde_json::to_value(yggdrasil_ui::server::UiApplicationsTokenCreate {
        tenant: "acme".to_string(),
        id: id.clone(),
        label: "x".to_string(),
        expires_on: String::new(),
    })
    .unwrap();
    let mut keys: Vec<&str> = args
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort_unstable();
    assert_eq!(keys, ["expires_on", "id", "label", "tenant"]);
}

#[tokio::test]
async fn actions_hidden_when_forbidden() {
    let fx = fixture().await;
    let admin = person(&fx.state, "admin", &["tenant-admin"]).await;
    let mine = create_app(&fx, &admin, "Mia", "Cdr:Lettura").await;
    // Applicazione più forte di `tenant-admin`.
    let privacy = insert_app(
        &fx.state,
        "Archivio",
        &[(Module::CallRecordings, Level::Scrittura)],
    )
    .await;

    let list = call(&fx, "ui_applications_list", "tenant=acme", &admin).await;
    assert_eq!(list.status, StatusCode::OK, "{}", list.body);
    let value = list.json();
    assert_eq!(value["can_write"], true);
    let can_act = |name: &str| {
        value["applications"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["name"] == name)
            .unwrap()["can_act"]
            .clone()
    };
    assert_eq!(can_act("Mia"), true);
    assert_eq!(can_act("Archivio"), false);

    let html = page(&fx, "/acme/admin/applications", &admin).await;
    assert_eq!(html.status, StatusCode::OK, "{}", html.body);
    assert!(
        html.body
            .contains(&format!("data-app-action=\"delete:{mine}\"")),
        "{}",
        html.body
    );
    assert!(
        !html.body.contains(&format!(":{privacy}\"")),
        "{}",
        html.body
    );

    let detail = page(&fx, &format!("/acme/admin/applications/{privacy}"), &admin).await;
    assert_eq!(detail.status, StatusCode::OK, "{}", detail.body);
    assert!(detail.body.contains(texts::ABOVE_OWN), "{}", detail.body);
    assert!(!detail.body.contains(texts::NEW_TOKEN), "{}", detail.body);
    assert!(!detail.body.contains("data-app-action="), "{}", detail.body);

    let refused = call(
        &fx,
        "ui_applications_token_create",
        &format!("tenant=acme&id={privacy}&label=&expires_on="),
        &admin,
    )
    .await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN, "{}", refused.body);
    assert_eq!(refused.message(), texts::FORBIDDEN);
    assert!(is_manage_message(&refused.message()));

    // Con `Applications: Lettura` la scheda si vede, senza azioni.
    role(
        &fx.state,
        "lettori",
        &[
            (Module::Applications, Level::Lettura),
            (Module::Cdr, Level::Scrittura),
        ],
    )
    .await;
    let reader = person(&fx.state, "lettore", &["lettori"]).await;
    let detail = page(&fx, &format!("/acme/admin/applications/{mine}"), &reader).await;
    assert_eq!(detail.status, StatusCode::OK, "{}", detail.body);
    assert!(detail.body.contains(texts::READ_ONLY), "{}", detail.body);
    assert!(!detail.body.contains(texts::NEW_TOKEN), "{}", detail.body);
    assert!(!detail.body.contains("data-app-action="), "{}", detail.body);
}

#[tokio::test]
async fn grants_editor_hides_users_and_applications_and_disables_above_own() {
    let fx = fixture().await;
    role(
        &fx.state,
        "gestori",
        &[
            (Module::Applications, Level::Scrittura),
            (Module::Users, Level::Scrittura),
            (Module::Extensions, Level::Scrittura),
            (Module::Cdr, Level::Lettura),
        ],
    )
    .await;
    let manager = person(&fx.state, "gestore", &["gestori"]).await;

    let list = call(&fx, "ui_applications_list", "tenant=acme", &manager).await;
    assert_eq!(list.status, StatusCode::OK, "{}", list.body);
    let value = list.json();
    let modules = value["modules"].as_array().unwrap();
    assert!(!modules.iter().any(|module| module["module"] == "Users"));
    assert!(
        !modules
            .iter()
            .any(|module| module["module"] == "Applications")
    );
    let max = |key: &str| {
        modules
            .iter()
            .find(|module| module["module"] == key)
            .unwrap()["max_level"]
            .clone()
    };
    assert_eq!(max("Extensions"), "Scrittura");
    assert_eq!(max("Cdr"), "Lettura");
    assert_eq!(max("CallRecordings"), "Nessuno");

    let html = page(&fx, "/acme/admin/applications", &manager).await;
    assert_eq!(html.status, StatusCode::OK, "{}", html.body);
    assert!(html.body.contains(texts::NEW_APPLICATION), "{}", html.body);
    assert!(
        html.body.contains("data-above-own=\"Cdr:Scrittura\""),
        "{}",
        html.body
    );
    assert!(!html.body.contains("data-above-own=\"Cdr:Lettura\""));
    assert!(!html.body.contains("level-Users\""), "{}", html.body);
    assert!(!html.body.contains("level-Applications\""), "{}", html.body);

    // `Users` richiesto: 422 sul campo dei permessi.
    let users = call(
        &fx,
        "ui_applications_create",
        "tenant=acme&name=Hr&description=&grants=Users:Elenco",
        &manager,
    )
    .await;
    assert_eq!(
        users.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{}",
        users.body
    );
    assert_eq!(users.json()["field"], "grants");
    assert_eq!(users.message(), texts::INVALID_GRANTS);
    // Sopra i propri: 403.
    let above = call(
        &fx,
        "ui_applications_create",
        "tenant=acme&name=Hr&description=&grants=Cdr:Scrittura",
        &manager,
    )
    .await;
    assert_eq!(above.status, StatusCode::FORBIDDEN, "{}", above.body);
    assert_eq!(above.message(), texts::FORBIDDEN);
    // Nome già usato: 409 sul nome.
    create_app(&fx, &manager, "Hr", "Cdr:Lettura").await;
    let duplicate = call(
        &fx,
        "ui_applications_create",
        "tenant=acme&name=Hr&description=&grants=",
        &manager,
    )
    .await;
    assert_eq!(duplicate.status, StatusCode::CONFLICT, "{}", duplicate.body);
    assert_eq!(duplicate.json()["field"], "name");
    assert_eq!(duplicate.message(), texts::DUPLICATE_NAME);
}

#[tokio::test]
async fn revoke_and_disable_roundtrip() {
    let fx = fixture().await;
    let admin = person(&fx.state, "admin", &["tenant-admin"]).await;
    let id = create_app(&fx, &admin, "Crm", "Contacts:Lettura").await;
    let first = create_token(&fx, &admin, &id, "vecchio").await;
    let token_id = first["token"]["id"].as_str().unwrap().to_string();
    create_token(&fx, &admin, &id, "nuovo").await;

    let revoked = call(
        &fx,
        "ui_applications_token_revoke",
        &format!("tenant=acme&id={id}&token_id={token_id}"),
        &admin,
    )
    .await;
    assert_eq!(revoked.status, StatusCode::OK, "{}", revoked.body);
    let detail = call(
        &fx,
        "ui_applications_get",
        &format!("tenant=acme&id={id}"),
        &admin,
    )
    .await;
    let value = detail.json();
    assert_eq!(value["application"]["active_tokens"], 1);
    let state_of = |label: &str| {
        value["tokens"]
            .as_array()
            .unwrap()
            .iter()
            .find(|token| token["label"] == label)
            .unwrap()["state"]
            .clone()
    };
    assert_eq!(state_of("vecchio"), "revoked");
    assert_eq!(state_of("nuovo"), "active");
    let missing = call(
        &fx,
        "ui_applications_token_revoke",
        &format!("tenant=acme&id={id}&token_id=0000000000000000"),
        &admin,
    )
    .await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND, "{}", missing.body);
    assert_eq!(missing.message(), texts::TOKEN_NOT_FOUND);

    let disabled = call(
        &fx,
        "ui_applications_update",
        &format!("tenant=acme&id={id}&name=Crm&description=&grants=Contacts:Lettura&active=false"),
        &admin,
    )
    .await;
    assert_eq!(disabled.status, StatusCode::OK, "{}", disabled.body);
    assert_eq!(disabled.json()["application"]["active"], false);
    let html = page(&fx, &format!("/acme/admin/applications/{id}"), &admin).await;
    assert!(html.body.contains(texts::STATUS_DISABLED), "{}", html.body);
    assert!(html.body.contains(texts::TOKEN_REVOKED), "{}", html.body);
    let stored = db(&fx.state)
        .collection::<ApplicationDoc>(APPLICATIONS_COLLECTION)
        .find_one(doc! { "_id": &id })
        .await
        .unwrap()
        .unwrap();
    assert!(!stored.active);

    let enabled = call(
        &fx,
        "ui_applications_update",
        &format!("tenant=acme&id={id}&name=Crm&description=&grants=Contacts:Lettura&active=true"),
        &admin,
    )
    .await;
    assert_eq!(enabled.json()["application"]["active"], true);

    let deleted = call(
        &fx,
        "ui_applications_delete",
        &format!("tenant=acme&id={id}"),
        &admin,
    )
    .await;
    assert_eq!(deleted.status, StatusCode::OK, "{}", deleted.body);
    let gone = call(
        &fx,
        "ui_applications_get",
        &format!("tenant=acme&id={id}"),
        &admin,
    )
    .await;
    assert_eq!(gone.status, StatusCode::NOT_FOUND, "{}", gone.body);
    assert_eq!(gone.message(), texts::APPLICATION_NOT_FOUND);
    let tokens = db(&fx.state)
        .collection::<AppTokenDoc>(APP_TOKENS_COLLECTION)
        .count_documents(doc! { "app_id": &id })
        .await
        .unwrap();
    assert_eq!(tokens, 0);
}

#[tokio::test]
async fn toggle_keeps_grants_changed_meanwhile() {
    let fx = fixture().await;
    let first = person(&fx.state, "primo", &["tenant-admin"]).await;
    let second = person(&fx.state, "secondo", &["tenant-admin"]).await;
    let id = create_app(&fx, &first, "Crm", "Contacts:Scrittura,Cdr:Lettura").await;

    // Il primo amministratore apre l'elenco con i permessi di allora.
    let list = call(&fx, "ui_applications_list", "tenant=acme", &first).await;
    assert_eq!(list.status, StatusCode::OK, "{}", list.body);
    // Il secondo li riduce nel frattempo.
    let reduced = call(
        &fx,
        "ui_applications_update",
        &format!("tenant=acme&id={id}&name=Crm&description=&grants=Contacts:Lettura&active=true"),
        &second,
    )
    .await;
    assert_eq!(reduced.status, StatusCode::OK, "{}", reduced.body);

    let grants = |value: &serde_json::Value| value["application"]["grants"].clone();
    for active in [false, true] {
        let toggled = call(
            &fx,
            "ui_applications_set_active",
            &format!("tenant=acme&id={id}&active={active}"),
            &first,
        )
        .await;
        assert_eq!(toggled.status, StatusCode::OK, "{}", toggled.body);
        let value = toggled.json();
        assert_eq!(value["application"]["active"], active);
        assert_eq!(grants(&value), grants(&reduced.json()));
        assert_eq!(value["application"]["name"], "Crm");
    }
    let stored = db(&fx.state)
        .collection::<ApplicationDoc>(APPLICATIONS_COLLECTION)
        .find_one(doc! { "_id": &id })
        .await
        .unwrap()
        .unwrap();
    assert!(stored.active);
    assert_eq!(stored.grants.len(), 1);
    assert_eq!(stored.grants[0].module, Module::Contacts);
    assert_eq!(stored.grants[0].level, Level::Lettura);

    // Senza `Applications: Scrittura` lo stato non cambia.
    role(
        &fx.state,
        "integratori",
        &[(Module::Applications, Level::Lettura)],
    )
    .await;
    let reader = person(&fx.state, "lettore", &["integratori"]).await;
    let refused = call(
        &fx,
        "ui_applications_set_active",
        &format!("tenant=acme&id={id}&active=false"),
        &reader,
    )
    .await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN, "{}", refused.body);
}

#[tokio::test]
async fn list_links_detail_only_with_lettura() {
    let fx = fixture().await;
    let id = insert_app(&fx.state, "Crm", &[(Module::Contacts, Level::Lettura)]).await;
    role(
        &fx.state,
        "elenco",
        &[(Module::Applications, Level::Elenco)],
    )
    .await;
    role(
        &fx.state,
        "lettura",
        &[(Module::Applications, Level::Lettura)],
    )
    .await;
    let lister = person(&fx.state, "elencatore", &["elenco"]).await;
    let reader = person(&fx.state, "lettore", &["lettura"]).await;
    let link = format!("href=\"/acme/admin/applications/{id}\"");

    let html = page(&fx, "/acme/admin/applications", &lister).await;
    assert_eq!(html.status, StatusCode::OK, "{}", html.body);
    assert!(html.body.contains("Crm"), "{}", html.body);
    assert!(!html.body.contains(&link), "{}", html.body);

    let html = page(&fx, "/acme/admin/applications", &reader).await;
    assert_eq!(html.status, StatusCode::OK, "{}", html.body);
    assert!(html.body.contains(&link), "{}", html.body);
}
