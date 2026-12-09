//! Pannello web di utenti, ruoli e cambio password (Fase 4, pezzo 1, Task 5),
//! dal router della UI con MongoDB:
//! - pagine e server function dichiarate con il loro accesso: `Users` per
//!   utenti e ruoli, `TenantSelf` per il cambio della propria password
//!   (raggiungibile con la sessione limitata), la sessione di piattaforma
//!   per gli utenti dei tenant;
//! - la voce «Utenti e ruoli» della barra solo con `Users: Elenco`;
//! - con `must_change_password` ogni pagina porta a `/{t}/password`, che
//!   cambia la password e sblocca la sessione;
//! - la password generata esce solo nella risposta della creazione;
//! - le azioni non permesse dai servizi (§6) non compaiono, i livelli sopra
//!   i propri nell'editor dei ruoli sono spenti;
//! - la piattaforma vede i tenant e la sezione utenti di ognuno.

use crate::common;

use axum::http::{StatusCode, header};
use axum::response::IntoResponse;
use axum_extra::extract::cookie::{Cookie, SignedCookieJar};
use mongodb::bson::doc;
use tower::ServiceExt;
use yggdrasil_acl::{GrantEntry, Level, Module, Role, RoleAssignment, assign_roles};
use yggdrasil_auth::session::{
    PLATFORM_SESSIONS_COLLECTION, TENANT_SESSIONS_COLLECTION, create_session,
};
use yggdrasil_auth::user::{USERS_COLLECTION, User};
use yggdrasil_db::{TenantDocument, TenantSlug, TenantStatus};
use yggdrasil_server::auth::{SESSION_COOKIE_NAME, password_change_route};
use yggdrasil_server::platform_auth::PLATFORM_SESSION_COOKIE_NAME;
use yggdrasil_server::ui_auth::{UI_PAGES, UI_SERVER_FNS, UiAccess};
use yggdrasil_server::{AppState, ui};
use yggdrasil_ui::server::is_manage_message;
use yggdrasil_ui::users as texts;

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
    for slug in ["acme", "beta"] {
        state
            .mongo
            .control()
            .collection::<TenantDocument>("tenants")
            .insert_one(TenantDocument {
                slug: slug.to_string(),
                display_name: format!("Azienda {slug}"),
                status: TenantStatus::Active,
                created_at: mongodb::bson::DateTime::now(),
            })
            .await
            .unwrap();
        let db = state.mongo.tenant(&TenantSlug::parse(slug).unwrap());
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
    }
}

fn db(state: &AppState) -> mongodb::Database {
    state.mongo.tenant(&TenantSlug::parse("acme").unwrap())
}

fn signed_cookie(state: &AppState, name: &str, value: String) -> String {
    let response = SignedCookieJar::new(state.key.clone())
        .add(Cookie::new(name.to_string(), value))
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

/// Utente di `acme` con questi ruoli e una sessione.
async fn person(state: &AppState, username: &str, roles: &[&str]) -> Person {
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
    Person {
        id: user.user_id,
        cookie: signed_cookie(state, SESSION_COOKIE_NAME, session.token),
    }
}

async fn platform_cookie(state: &AppState) -> String {
    let admin = yggdrasil_auth::platform_admin::create_platform_admin(
        &state.mongo.control(),
        "Amministratore",
        "root",
        None,
        "password123",
    )
    .await
    .unwrap();
    let session = create_session(
        &state.mongo.control(),
        PLATFORM_SESSIONS_COLLECTION,
        &admin.admin_id,
        std::time::Duration::from_secs(3600),
    )
    .await
    .unwrap();
    signed_cookie(state, PLATFORM_SESSION_COOKIE_NAME, session.token)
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

async fn stored_user(fx: &Fixture, id: &str) -> User {
    db(&fx.state)
        .collection::<User>(USERS_COLLECTION)
        .find_one(doc! { "_id": id })
        .await
        .unwrap()
        .unwrap()
}

async fn force_change(fx: &Fixture, id: &str) {
    db(&fx.state)
        .collection::<mongodb::bson::Document>(USERS_COLLECTION)
        .update_one(
            doc! { "_id": id },
            doc! { "$set": { "must_change_password": true } },
        )
        .await
        .unwrap();
}

fn access_of_page(path: &str) -> UiAccess {
    UI_PAGES
        .iter()
        .find(|page| page.path == path)
        .unwrap_or_else(|| panic!("{path} non dichiarata"))
        .access
}

fn access_of_fn(path: &str) -> UiAccess {
    UI_SERVER_FNS
        .iter()
        .find(|function| function.path == path)
        .unwrap_or_else(|| panic!("{path} non dichiarata"))
        .access
}

fn users_level(access: UiAccess) -> Option<Level> {
    match access {
        UiAccess::Tenant(required) if required.module == Module::Users => Some(required.level),
        _ => None,
    }
}

#[test]
fn pages_declared_with_permissions() {
    assert_eq!(
        users_level(access_of_page("/{tenant}/admin/users")),
        Some(Level::Elenco)
    );
    assert_eq!(
        users_level(access_of_page("/{tenant}/admin/roles")),
        Some(Level::Elenco)
    );
    assert!(matches!(
        access_of_page("/{tenant}/password"),
        UiAccess::TenantSelf
    ));
    assert!(matches!(
        access_of_page("/platform/admin/tenants"),
        UiAccess::PlatformSession
    ));
    // La pagina e la server function del cambio sono ammesse con la
    // sessione limitata.
    assert!(password_change_route("GET", "/{tenant}/password"));
    assert!(password_change_route("POST", "/api/ui_change_password"));
    assert!(matches!(
        access_of_fn("/api/ui_change_password"),
        UiAccess::TenantSelf
    ));
    for (path, level) in [
        ("/api/ui_users_list", Level::Elenco),
        ("/api/ui_users_get", Level::Lettura),
        ("/api/ui_users_create", Level::Scrittura),
        ("/api/ui_users_update", Level::Scrittura),
        ("/api/ui_users_delete", Level::Scrittura),
        ("/api/ui_users_set_roles", Level::Scrittura),
        ("/api/ui_users_reset_password", Level::Scrittura),
        ("/api/ui_roles_list", Level::Elenco),
        ("/api/ui_roles_get", Level::Lettura),
        ("/api/ui_roles_create", Level::Scrittura),
        ("/api/ui_roles_update", Level::Scrittura),
        ("/api/ui_roles_delete", Level::Scrittura),
        ("/api/ui_roles_modules", Level::Elenco),
    ] {
        assert_eq!(users_level(access_of_fn(path)), Some(level), "{path}");
    }
    for path in [
        "/api/ui_platform_tenants_list",
        "/api/ui_platform_tenant_users_list",
        "/api/ui_platform_tenant_users_create",
        "/api/ui_platform_tenant_users_set_roles",
        "/api/ui_platform_tenant_users_reset_password",
    ] {
        assert!(
            matches!(access_of_fn(path), UiAccess::PlatformSession),
            "{path}"
        );
    }
}

#[tokio::test]
async fn nav_shows_users_only_with_permission() {
    let fx = fixture().await;
    let nobody = person(&fx.state, "nessuno", &[]).await;
    role(&fx.state, "lettori", &[(Module::Users, Level::Elenco)]).await;
    let reader = person(&fx.state, "lettore", &["lettori"]).await;

    let html = page(&fx, "/acme/admin/me/contacts", &nobody.cookie).await;
    assert_eq!(html.status, StatusCode::OK);
    assert!(
        !html.body.contains("href=\"/acme/admin/users\""),
        "{}",
        html.body
    );
    assert!(!html.body.contains("href=\"/acme/admin/roles\""));
    // «Cambia password» c'è per tutti, nel gruppo personale.
    assert!(
        html.body.contains("href=\"/acme/password\""),
        "{}",
        html.body
    );
    assert_eq!(
        page(&fx, "/acme/admin/users", &nobody.cookie).await.status,
        StatusCode::FORBIDDEN
    );

    let html = page(&fx, "/acme/admin/me/contacts", &reader.cookie).await;
    assert!(html.body.contains(texts::NAV_GROUP), "{}", html.body);
    assert!(html.body.contains("href=\"/acme/admin/users\""));
    assert!(html.body.contains("href=\"/acme/admin/roles\""));
    let users = page(&fx, "/acme/admin/users", &reader.cookie).await;
    assert_eq!(users.status, StatusCode::OK, "{}", users.body);
    assert!(users.body.contains("lettore"), "{}", users.body);
    // Con `Elenco` niente creazione.
    assert!(!users.body.contains(texts::NEW_USER), "{}", users.body);
    let roles = page(&fx, "/acme/admin/roles", &reader.cookie).await;
    assert_eq!(roles.status, StatusCode::OK, "{}", roles.body);
    assert!(roles.body.contains("tenant-admin"), "{}", roles.body);
}

#[tokio::test]
async fn forced_change_redirects_to_password_page() {
    let fx = fixture().await;
    let admin = person(&fx.state, "admin", &["tenant-admin"]).await;
    force_change(&fx, &admin.id).await;
    for uri in [
        "/acme/",
        "/acme/admin/users",
        "/acme/admin/roles",
        "/acme/admin/me/contacts",
    ] {
        let reply = page(&fx, uri, &admin.cookie).await;
        assert!(reply.status.is_redirection(), "{uri}: {}", reply.status);
        assert_eq!(reply.location.as_deref(), Some("/acme/password"), "{uri}");
    }
    let reply = page(&fx, "/acme/password", &admin.cookie).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert!(
        reply.body.contains(texts::PASSWORD_FORCED_DESCRIPTION),
        "{}",
        reply.body
    );
    assert!(reply.body.contains("name=\"current_password\""));
    assert!(reply.body.contains("name=\"new_password\""));
    // Il resto delle server function risponde 403.
    let reply = call(&fx, "ui_users_list", "tenant=acme", &admin.cookie).await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN, "{}", reply.body);
}

#[tokio::test]
async fn password_page_changes_and_unlocks() {
    let fx = fixture().await;
    let admin = person(&fx.state, "admin", &["tenant-admin"]).await;
    force_change(&fx, &admin.id).await;

    let wrong = call(
        &fx,
        "ui_change_password",
        "tenant=acme&current_password=sbagliata1&new_password=nuova-password",
        &admin.cookie,
    )
    .await;
    assert!(wrong.status.is_client_error(), "{}", wrong.body);
    assert_eq!(wrong.message(), texts::WRONG_CURRENT_PASSWORD);
    let same = call(
        &fx,
        "ui_change_password",
        "tenant=acme&current_password=password123&new_password=password123",
        &admin.cookie,
    )
    .await;
    assert_eq!(same.message(), texts::SAME_PASSWORD);

    let done = call(
        &fx,
        "ui_change_password",
        "tenant=acme&current_password=password123&new_password=nuova-password",
        &admin.cookie,
    )
    .await;
    assert_eq!(done.status, StatusCode::OK, "{}", done.body);
    assert!(!stored_user(&fx, &admin.id).await.must_change_password);
    // La stessa sessione ora apre il pannello.
    let reply = page(&fx, "/acme/admin/users", &admin.cookie).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    // Senza obbligo la pagina c'è ancora (cambio volontario).
    let reply = page(&fx, "/acme/password", &admin.cookie).await;
    assert_eq!(reply.status, StatusCode::OK);
    assert!(reply.body.contains(texts::PASSWORD_DESCRIPTION));
    // Il breadcrumb ha la pagina, anche se non è una voce della navigazione.
    let crumbs = reply
        .body
        .split_once("aria-label=\"Percorso\"")
        .and_then(|(_, rest)| rest.split_once("</nav>"))
        .map(|(crumbs, _)| crumbs.to_string())
        .unwrap_or_default();
    assert!(crumbs.contains(texts::PASSWORD_TITLE), "{crumbs}");
    // Un altro tenant: nessuna sessione.
    let other = call(
        &fx,
        "ui_change_password",
        "tenant=beta&current_password=nuova-password&new_password=altra-password",
        &admin.cookie,
    )
    .await;
    assert_eq!(other.status, StatusCode::UNAUTHORIZED, "{}", other.body);
}

#[tokio::test]
async fn generated_password_dialog_shown_once() {
    let fx = fixture().await;
    let admin = person(&fx.state, "admin", &["tenant-admin"]).await;
    let created = call(
        &fx,
        "ui_users_create",
        "tenant=acme&username=mrossi&display_name=Mario%20Rossi&email=&password=&roles=",
        &admin.cookie,
    )
    .await;
    assert_eq!(created.status, StatusCode::OK, "{}", created.body);
    let value = created.json();
    let password = value["generated_password"].as_str().unwrap().to_string();
    assert_eq!(password.chars().count(), 20);
    assert_eq!(value["user"]["username"], "mrossi");
    assert_eq!(value["user"]["must_change_password"], true);
    let id = value["user"]["id"].as_str().unwrap().to_string();

    // Mai più: né nella pagina, né nel dettaglio, né nell'elenco.
    let html = page(&fx, "/acme/admin/users", &admin.cookie).await;
    assert_eq!(html.status, StatusCode::OK);
    assert!(html.body.contains("mrossi"));
    assert!(!html.body.contains(&password));
    // Il dialogo della creazione è nella pagina (renderizzato dal server).
    assert!(
        html.body.contains("data-name=\"NewUserDialog\""),
        "{}",
        html.body
    );
    let get = call(
        &fx,
        "ui_users_get",
        &format!("tenant=acme&id={id}"),
        &admin.cookie,
    )
    .await;
    assert_eq!(get.status, StatusCode::OK, "{}", get.body);
    assert!(!get.body.contains(&password));
    let list = call(&fx, "ui_users_list", "tenant=acme", &admin.cookie).await;
    assert!(!list.body.contains(&password));

    // Con la password scelta nessuna password nella risposta.
    let chosen = call(
        &fx,
        "ui_users_create",
        "tenant=acme&username=lverdi&display_name=Luca&password=scelta-lunga&roles=",
        &admin.cookie,
    )
    .await;
    assert_eq!(chosen.status, StatusCode::OK, "{}", chosen.body);
    assert!(chosen.json()["generated_password"].is_null());
    assert!(!chosen.body.contains("scelta-lunga"));

    // Reimpostazione generata: una volta, nella risposta.
    let reset = call(
        &fx,
        "ui_users_reset_password",
        &format!("tenant=acme&id={id}&password="),
        &admin.cookie,
    )
    .await;
    assert_eq!(reset.status, StatusCode::OK, "{}", reset.body);
    let again = reset.json()["generated_password"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(again.chars().count(), 20);
    assert_ne!(again, password);

    // Errori dell'elenco chiuso.
    let duplicate = call(
        &fx,
        "ui_users_create",
        "tenant=acme&username=mrossi&display_name=Altro&roles=",
        &admin.cookie,
    )
    .await;
    assert_eq!(duplicate.status, StatusCode::CONFLICT, "{}", duplicate.body);
    assert_eq!(duplicate.message(), texts::DUPLICATE_USERNAME);
    let short = call(
        &fx,
        "ui_users_create",
        "tenant=acme&username=corto&display_name=Corto&password=abc&roles=",
        &admin.cookie,
    )
    .await;
    assert_eq!(short.message(), texts::WEAK_PASSWORD);
    assert_eq!(short.json()["field"], "password");
    let bad = call(
        &fx,
        "ui_users_create",
        "tenant=acme&username=Maiuscolo&display_name=X&roles=",
        &admin.cookie,
    )
    .await;
    assert_eq!(bad.message(), texts::INVALID_USERNAME);
    assert!(is_manage_message(&bad.message()));
}

/// La ricerca `?q=` va al server: le righe che non corrispondono non
/// arrivano nella pagina (non solo nascoste dal filtro del client).
#[tokio::test]
async fn users_search_runs_on_server() {
    let fx = fixture().await;
    let admin = person(&fx.state, "admin", &["tenant-admin"]).await;
    person(&fx.state, "pari", &["tenant-admin"]).await;
    person(&fx.state, "zeta", &[]).await;

    let html = page(&fx, "/acme/admin/users?q=pari", &admin.cookie).await;
    assert_eq!(html.status, StatusCode::OK, "{}", html.body);
    assert!(
        html.body.contains("data-user-action=\"reset:pari\""),
        "{}",
        html.body
    );
    assert!(!html.body.contains(":zeta\""), "{}", html.body);
    assert!(!html.body.contains("Nome zeta"), "{}", html.body);
}

#[tokio::test]
async fn actions_hidden_when_forbidden() {
    let fx = fixture().await;
    let admin = person(&fx.state, "admin", &["tenant-admin"]).await;
    let peer = person(&fx.state, "pari", &["tenant-admin"]).await;
    let privacy = person(&fx.state, "garante", &["privacy-admin"]).await;

    let list = call(&fx, "ui_users_list", "tenant=acme", &admin.cookie).await;
    assert_eq!(list.status, StatusCode::OK, "{}", list.body);
    let value = list.json();
    assert_eq!(value["can_write"], true);
    let row = |username: &str| {
        value["users"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["username"] == username)
            .unwrap_or_else(|| panic!("{username} assente: {value}"))
            .clone()
    };
    let none = serde_json::json!({
        "edit": false, "toggle_active": false, "delete": false,
        "reset_password": false, "set_roles": false,
    });
    let all = serde_json::json!({
        "edit": true, "toggle_active": true, "delete": true,
        "reset_password": true, "set_roles": true,
    });
    assert_eq!(row("garante")["actions"], none);
    assert_eq!(row("pari")["actions"], all);
    // Su se stessi solo nome ed email.
    assert_eq!(
        row("admin")["actions"],
        serde_json::json!({
            "edit": true, "toggle_active": false, "delete": false,
            "reset_password": false, "set_roles": false,
        })
    );
    // privacy-admin non si concede da tenant-admin.
    let roles = value["roles"].as_array().unwrap();
    let assignable = |slug: &str| {
        roles
            .iter()
            .find(|role| role["slug"] == slug)
            .unwrap_or_else(|| panic!("{slug} assente"))["assignable"]
            .clone()
    };
    assert_eq!(assignable("tenant-admin"), true);
    assert_eq!(assignable("privacy-admin"), false);

    // La pagina mostra le azioni dei pari, nessuna sul garante.
    let html = page(&fx, "/acme/admin/users", &admin.cookie).await;
    assert_eq!(html.status, StatusCode::OK, "{}", html.body);
    assert!(
        html.body.contains("data-user-action=\"reset:pari\""),
        "{}",
        html.body
    );
    assert!(html.body.contains("data-user-action=\"delete:pari\""));
    assert!(!html.body.contains(":garante\""), "{}", html.body);
    assert!(!html.body.contains("data-user-action=\"delete:admin\""));

    // Il servizio rifiuta comunque, con il messaggio dell'elenco chiuso.
    let refused = call(
        &fx,
        "ui_users_reset_password",
        &format!("tenant=acme&id={}&password=", privacy.id),
        &admin.cookie,
    )
    .await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN, "{}", refused.body);
    assert_eq!(refused.message(), texts::FORBIDDEN);
    let own = call(
        &fx,
        "ui_users_delete",
        &format!("tenant=acme&id={}", admin.id),
        &admin.cookie,
    )
    .await;
    assert_eq!(own.message(), texts::FORBIDDEN);
    // Su un pari sì: disattivazione e ruoli.
    let disabled = call(
        &fx,
        "ui_users_update",
        &format!(
            "tenant=acme&id={}&display_name=Pari&email=&active=false",
            peer.id
        ),
        &admin.cookie,
    )
    .await;
    assert_eq!(disabled.status, StatusCode::OK, "{}", disabled.body);
    assert_eq!(disabled.json()["active"], false);
    let assignment = db(&fx.state)
        .collection::<RoleAssignment>("role_assignments")
        .find_one(doc! { "_id": &peer.id })
        .await
        .unwrap()
        .unwrap();
    assert_eq!(assignment.role_slugs, vec!["tenant-admin".to_string()]);
    // L'ultimo gestore attivo resta: togliere i ruoli a se stessi è vietato,
    // al pari disattivato si possono togliere.
    let roles = call(
        &fx,
        "ui_users_set_roles",
        &format!("tenant=acme&id={}&roles=", peer.id),
        &admin.cookie,
    )
    .await;
    assert_eq!(roles.status, StatusCode::OK, "{}", roles.body);
    assert_eq!(roles.json()["roles"], serde_json::json!([]));
}

#[tokio::test]
async fn role_editor_disables_levels_above_own() {
    let fx = fixture().await;
    role(
        &fx.state,
        "gestori",
        &[
            (Module::Users, Level::Scrittura),
            (Module::Extensions, Level::Lettura),
        ],
    )
    .await;
    let manager = person(&fx.state, "gestore", &["gestori"]).await;

    let list = call(&fx, "ui_roles_list", "tenant=acme", &manager.cookie).await;
    assert_eq!(list.status, StatusCode::OK, "{}", list.body);
    let value = list.json();
    let max = |module: &str| {
        value["modules"]
            .as_array()
            .unwrap()
            .iter()
            .find(|info| info["module"] == module)
            .unwrap_or_else(|| panic!("{module} assente"))
            .clone()
    };
    assert_eq!(max("Extensions")["max_level"], "Lettura");
    assert_eq!(max("Users")["max_level"], "Scrittura");
    assert_eq!(max("CallRecordings")["max_level"], "Nessuno");
    assert_eq!(max("Users")["label"], "Utenti e ruoli");
    let editable = |slug: &str| {
        value["roles"]
            .as_array()
            .unwrap()
            .iter()
            .find(|role| role["slug"] == slug)
            .unwrap_or_else(|| panic!("{slug} assente"))["editable"]
            .clone()
    };
    assert_eq!(editable("privacy-admin"), false);
    assert_eq!(editable("tenant-admin"), false);
    assert_eq!(editable("gestori"), true);

    // L'editor del ruolo nuovo spegne i livelli sopra i propri.
    let html = page(&fx, "/acme/admin/roles", &manager.cookie).await;
    assert_eq!(html.status, StatusCode::OK, "{}", html.body);
    assert!(html.body.contains(texts::LEVEL_ABOVE_OWN), "{}", html.body);
    assert!(
        html.body
            .contains("data-above-own=\"CallRecordings:Elenco\"")
    );
    assert!(
        html.body
            .contains("data-above-own=\"Extensions:Scrittura\"")
    );
    assert!(!html.body.contains("data-above-own=\"Extensions:Lettura\""));

    // Il servizio rifiuta un ruolo sopra i propri; entro i propri lo crea.
    let refused = call(
        &fx,
        "ui_roles_create",
        "tenant=acme&slug=ascolto&name=Ascolto&priority=10&grants=CallRecordings:Lettura",
        &manager.cookie,
    )
    .await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN, "{}", refused.body);
    assert_eq!(refused.message(), texts::FORBIDDEN);
    let created = call(
        &fx,
        "ui_roles_create",
        "tenant=acme&slug=centralino&name=Centralino&description=&priority=5&grants=Extensions:Elenco",
        &manager.cookie,
    )
    .await;
    assert_eq!(created.status, StatusCode::OK, "{}", created.body);
    assert_eq!(created.json()["editable"], true);
    let bad = call(
        &fx,
        "ui_roles_create",
        "tenant=acme&slug=x&name=X&priority=10&grants=",
        &manager.cookie,
    )
    .await;
    assert_eq!(bad.message(), texts::INVALID_ROLE_SLUG);
    let priority = call(
        &fx,
        "ui_roles_create",
        "tenant=acme&slug=alto&name=Alto&priority=cento&grants=",
        &manager.cookie,
    )
    .await;
    assert_eq!(priority.message(), texts::INVALID_ROLE_PRIORITY);
    // Ruolo in uso: l'elenco degli utenti.
    let in_use = call(
        &fx,
        "ui_roles_delete",
        "tenant=acme&slug=gestori",
        &manager.cookie,
    )
    .await;
    assert_eq!(in_use.status, StatusCode::CONFLICT, "{}", in_use.body);
    assert_eq!(
        in_use.message(),
        "Il ruolo è assegnato agli utenti: gestore"
    );
}

#[tokio::test]
async fn platform_tenant_users_section() {
    let fx = fixture().await;
    let platform = platform_cookie(&fx.state).await;
    let admin = person(&fx.state, "admin", &["tenant-admin"]).await;

    let tenants = call(&fx, "ui_platform_tenants_list", "", &platform).await;
    assert_eq!(tenants.status, StatusCode::OK, "{}", tenants.body);
    let slugs: Vec<String> = tenants
        .json()
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["slug"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(slugs, vec!["acme".to_string(), "beta".to_string()]);

    let html = page(&fx, "/platform/admin/tenants", &platform).await;
    assert_eq!(html.status, StatusCode::OK, "{}", html.body);
    assert!(html.body.contains("Azienda acme"), "{}", html.body);
    assert!(html.body.contains("href=\"/platform/admin/tenants\""));
    let html = page(&fx, "/platform/admin/tenants?tenant=acme", &platform).await;
    assert_eq!(html.status, StatusCode::OK, "{}", html.body);
    assert!(
        html.body.contains("data-name=\"TenantUsers\""),
        "{}",
        html.body
    );
    assert!(html.body.contains("admin"));

    // Creazione con privacy-admin: la piattaforma non ha le regole di
    // concessione del tenant.
    let created = call(
        &fx,
        "ui_platform_tenant_users_create",
        "slug=acme&username=garante&display_name=Garante&roles=privacy-admin",
        &platform,
    )
    .await;
    assert_eq!(created.status, StatusCode::OK, "{}", created.body);
    let value = created.json();
    assert_eq!(
        value["generated_password"]
            .as_str()
            .unwrap()
            .chars()
            .count(),
        20
    );
    assert_eq!(value["user"]["roles"], serde_json::json!(["privacy-admin"]));
    let id = value["user"]["id"].as_str().unwrap().to_string();
    // Nella sezione: ruoli e password sì, modifica ed eliminazione no.
    let list = call(&fx, "ui_platform_tenant_users_list", "slug=acme", &platform).await;
    assert_eq!(list.status, StatusCode::OK, "{}", list.body);
    let list = list.json();
    let row = list["users"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["username"] == "garante")
        .unwrap()
        .clone();
    assert_eq!(
        row["actions"],
        serde_json::json!({
            "edit": false, "toggle_active": false, "delete": false,
            "reset_password": true, "set_roles": true,
        })
    );
    assert!(
        list["roles"]
            .as_array()
            .unwrap()
            .iter()
            .all(|role| role["assignable"] == true)
    );
    let roles = call(
        &fx,
        "ui_platform_tenant_users_set_roles",
        &format!("slug=acme&id={id}&roles=privacy-admin,tenant-admin"),
        &platform,
    )
    .await;
    assert_eq!(roles.status, StatusCode::OK, "{}", roles.body);
    let reset = call(
        &fx,
        "ui_platform_tenant_users_reset_password",
        &format!(
            "slug=acme&id={}&password=scelta-dalla-piattaforma",
            admin.id
        ),
        &platform,
    )
    .await;
    assert_eq!(reset.status, StatusCode::OK, "{}", reset.body);
    assert!(reset.json()["generated_password"].is_null());
    assert!(stored_user(&fx, &admin.id).await.must_change_password);
    // Ultimo gestore anche per la piattaforma: `garante` ora gestisce, quindi
    // ad `admin` si possono togliere i ruoli; a `garante` poi no.
    let removed = call(
        &fx,
        "ui_platform_tenant_users_set_roles",
        &format!("slug=acme&id={}&roles=", admin.id),
        &platform,
    )
    .await;
    assert_eq!(removed.status, StatusCode::OK, "{}", removed.body);
    let last = call(
        &fx,
        "ui_platform_tenant_users_set_roles",
        &format!("slug=acme&id={id}&roles=privacy-admin"),
        &platform,
    )
    .await;
    assert_eq!(last.status, StatusCode::CONFLICT, "{}", last.body);
    assert_eq!(last.message(), texts::LAST_USER_MANAGER);
    // Tenant sconosciuto.
    let unknown = call(&fx, "ui_platform_tenant_users_list", "slug=zeta", &platform).await;
    assert_eq!(unknown.status, StatusCode::NOT_FOUND, "{}", unknown.body);
    assert_eq!(unknown.message(), texts::TENANT_NOT_FOUND);
    // La sessione del tenant non apre le funzioni della piattaforma.
    let tenant_cookie = person(&fx.state, "altro", &["tenant-admin"]).await.cookie;
    let refused = call(
        &fx,
        "ui_platform_tenant_users_list",
        "slug=acme",
        &tenant_cookie,
    )
    .await;
    assert_eq!(refused.status, StatusCode::UNAUTHORIZED, "{}", refused.body);
    assert_eq!(
        page(&fx, "/platform/admin/tenants", &tenant_cookie)
            .await
            .status,
        StatusCode::SEE_OTHER
    );
}
