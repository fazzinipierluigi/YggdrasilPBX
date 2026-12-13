//! Pannello dei token personali (Fase 4, pezzo 10, Task 6), dal router
//! della UI con MongoDB:
//! - pagine e server function dichiarate: le «mie» `TenantSelf`, quelle
//!   dell'amministratore con `Users`;
//! - le voci «I miei token» (ogni sessione) e «Token personali»
//!   (`Users: Elenco`) della barra;
//! - il valore del token esce solo nella risposta della creazione, mai
//!   nelle pagine né negli elenchi;
//! - la creazione segue i permessi propri (breakglass escluso), le sole
//!   scadenze ammesse e i testi nostri; gli altri token sono «non trovati»;
//! - la revoca dell'amministratore compare e riesce solo dove la regola
//!   del servizio la ammette.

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
use yggdrasil_server::ui_auth::{UI_PAGES, UI_SERVER_FNS, UiAccess};
use yggdrasil_server::{AppState, ui};
use yggdrasil_ui::personal_tokens as texts;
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

/// Cookie di sessione e id di un utente di `acme` con questi ruoli.
async fn person(state: &AppState, username: &str, roles: &[&str]) -> (String, String) {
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
    (signed_cookie(state, session.token), user.user_id)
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

fn level_of(access: UiAccess, module: Module) -> Option<Level> {
    match access {
        UiAccess::Tenant(required) if required.module == module => Some(required.level),
        _ => None,
    }
}

#[test]
fn pages_and_functions_declared() {
    let page = |path: &str| {
        UI_PAGES
            .iter()
            .find(|page| page.path == path)
            .unwrap_or_else(|| panic!("{path} non dichiarata"))
            .access
    };
    assert!(matches!(
        page("/{tenant}/admin/me/tokens"),
        UiAccess::TenantSelf
    ));
    assert_eq!(
        level_of(page("/{tenant}/admin/personal-tokens"), Module::Users),
        Some(Level::Elenco)
    );
    let function = |path: &str| {
        UI_SERVER_FNS
            .iter()
            .find(|function| function.path == path)
            .unwrap_or_else(|| panic!("{path} non dichiarata"))
            .access
    };
    for path in [
        "/api/ui_my_tokens",
        "/api/ui_my_token_get",
        "/api/ui_my_token_create",
        "/api/ui_my_token_revoke",
    ] {
        assert!(matches!(function(path), UiAccess::TenantSelf), "{path}");
    }
    for (path, level) in [
        ("/api/ui_personal_tokens", Level::Elenco),
        ("/api/ui_personal_token_get", Level::Lettura),
        ("/api/ui_personal_token_revoke", Level::Scrittura),
    ] {
        assert_eq!(
            level_of(function(path), Module::Users),
            Some(level),
            "{path}"
        );
    }
}

#[tokio::test]
async fn nav_entries_follow_permissions() {
    let fx = fixture().await;
    let (nobody, _) = person(&fx.state, "nessuno", &[]).await;
    role(&fx.state, "lettori", &[(Module::Users, Level::Elenco)]).await;
    let (reader, _) = person(&fx.state, "lettore", &["lettori"]).await;

    let html = page(&fx, "/acme/admin/me/tokens", &nobody).await;
    assert_eq!(html.status, StatusCode::OK, "{}", html.body);
    assert!(
        html.body.contains("href=\"/acme/admin/me/tokens\""),
        "{}",
        html.body
    );
    assert!(
        !html.body.contains("href=\"/acme/admin/personal-tokens\""),
        "{}",
        html.body
    );
    assert_eq!(
        page(&fx, "/acme/admin/personal-tokens", &nobody)
            .await
            .status,
        StatusCode::FORBIDDEN
    );

    let html = page(&fx, "/acme/admin/personal-tokens", &reader).await;
    assert_eq!(html.status, StatusCode::OK, "{}", html.body);
    assert!(
        html.body.contains("href=\"/acme/admin/personal-tokens\""),
        "{}",
        html.body
    );
    assert!(html.body.contains(texts::PAGE_TITLE_ADMIN), "{}", html.body);
}

/// Crea un token proprio dal pannello.
async fn create_mine(fx: &Fixture, cookie: &str, extra: &str) -> Reply {
    call(
        fx,
        "ui_my_token_create",
        &format!(
            "tenant=acme&label=script&days=30&all_permissions=true&grants=&me_access=true{extra}"
        ),
        cookie,
    )
    .await
}

#[tokio::test]
async fn value_only_in_create_response_and_revoke() {
    let fx = fixture().await;
    let (admin, _) = person(&fx.state, "admin", &["tenant-admin"]).await;
    let created = create_mine(&fx, &admin, "").await;
    assert_eq!(created.status, StatusCode::OK, "{}", created.body);
    let json = created.json();
    let value = json["value"].as_str().unwrap().to_string();
    assert!(value.starts_with("yggp_acme_"), "{value}");
    let secret = value.rsplit('_').next().unwrap().to_string();
    assert_eq!(secret.len(), 43);
    let id = json["token"]["id"].as_str().unwrap().to_string();
    assert!(value.starts_with(json["token"]["prefix"].as_str().unwrap()));
    assert_eq!(json["token"]["status"], "active");
    assert_eq!(json["token"]["grants_label"], "Tutti i miei permessi");

    for reply in [
        call(&fx, "ui_my_tokens", "tenant=acme", &admin).await,
        call(
            &fx,
            "ui_my_token_get",
            &format!("tenant=acme&id={id}"),
            &admin,
        )
        .await,
        call(&fx, "ui_personal_tokens", "tenant=acme", &admin).await,
        page(&fx, "/acme/admin/me/tokens", &admin).await,
        page(&fx, "/acme/admin/personal-tokens", &admin).await,
    ] {
        assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
        assert!(!reply.body.contains(&secret), "{}", reply.body);
        assert!(!reply.body.contains("\"value\""), "{}", reply.body);
    }
    let html = page(&fx, "/acme/admin/me/tokens", &admin).await;
    assert!(html.body.contains("script"), "{}", html.body);
    assert!(
        html.body
            .contains(json["token"]["prefix"].as_str().unwrap()),
        "{}",
        html.body
    );
    assert!(html.body.contains(texts::NEW_TOKEN), "{}", html.body);
    assert!(
        html.body
            .contains(&format!("data-user-action=\"revoke:{id}\"")),
        "{}",
        html.body
    );

    // Gli argomenti della server function non portano segreti.
    let args = serde_json::to_value(yggdrasil_ui::server::UiMyTokenCreate {
        tenant: "acme".to_string(),
        label: "x".to_string(),
        days: 30,
        all_permissions: true,
        grants: String::new(),
        me_access: true,
    })
    .unwrap();
    let mut keys: Vec<&str> = args
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort_unstable();
    assert_eq!(
        keys,
        [
            "all_permissions",
            "days",
            "grants",
            "label",
            "me_access",
            "tenant"
        ]
    );

    let revoked = call(
        &fx,
        "ui_my_token_revoke",
        &format!("tenant=acme&id={id}"),
        &admin,
    )
    .await;
    assert_eq!(revoked.status, StatusCode::OK, "{}", revoked.body);
    let detail = call(
        &fx,
        "ui_my_token_get",
        &format!("tenant=acme&id={id}"),
        &admin,
    )
    .await;
    assert_eq!(detail.json()["row"]["status"], "revoked");
    assert_eq!(detail.json()["usable"], false);
    assert_eq!(detail.json()["unusable_reason"], "revoked");
    // Revocato: niente più «Revoca» nella pagina.
    let html = page(&fx, "/acme/admin/me/tokens", &admin).await;
    assert!(
        !html.body.contains(&format!("revoke:{id}")),
        "{}",
        html.body
    );
}

#[tokio::test]
async fn create_validation_uses_our_texts() {
    let fx = fixture().await;
    role(
        &fx.state,
        "creatori",
        &[
            (Module::PersonalTokens, Level::Scrittura),
            (Module::Cdr, Level::Lettura),
            (Module::Users, Level::Scrittura),
        ],
    )
    .await;
    let (cookie, _) = person(&fx.state, "creatore", &["creatori"]).await;
    let body = |days: &str, grants: &str, me: &str, label: &str| {
        format!(
            "tenant=acme&label={label}&days={days}&all_permissions=false&grants={grants}&me_access={me}"
        )
    };
    let check = |reply: Reply, status: StatusCode, field: &str, message: &str| {
        assert_eq!(reply.status, status, "{}", reply.body);
        assert_eq!(reply.json()["field"], field, "{}", reply.body);
        assert_eq!(reply.message(), message);
        assert!(is_manage_message(&reply.message()));
    };
    check(
        call(
            &fx,
            "ui_my_token_create",
            &body("45", "Cdr:Lettura", "true", ""),
            &cookie,
        )
        .await,
        StatusCode::UNPROCESSABLE_ENTITY,
        "expires_at",
        texts::INVALID_EXPIRES,
    );
    check(
        call(
            &fx,
            "ui_my_token_create",
            &body("30", "Cdr:Scrittura", "true", ""),
            &cookie,
        )
        .await,
        StatusCode::UNPROCESSABLE_ENTITY,
        "grants",
        texts::INVALID_GRANTS,
    );
    check(
        call(
            &fx,
            "ui_my_token_create",
            &body("30", "Users:Lettura", "true", ""),
            &cookie,
        )
        .await,
        StatusCode::UNPROCESSABLE_ENTITY,
        "grants",
        texts::INVALID_GRANTS,
    );
    check(
        call(
            &fx,
            "ui_my_token_create",
            &body("30", "", "false", ""),
            &cookie,
        )
        .await,
        StatusCode::UNPROCESSABLE_ENTITY,
        "grants",
        texts::INVALID_GRANTS,
    );
    check(
        call(
            &fx,
            "ui_my_token_create",
            &body("30", "Cdr:Boh", "true", ""),
            &cookie,
        )
        .await,
        StatusCode::UNPROCESSABLE_ENTITY,
        "grants",
        texts::INVALID_GRANTS,
    );
    let long = "x".repeat(61);
    check(
        call(
            &fx,
            "ui_my_token_create",
            &body("30", "Cdr:Lettura", "true", &long),
            &cookie,
        )
        .await,
        StatusCode::UNPROCESSABLE_ENTITY,
        "label",
        texts::INVALID_LABEL,
    );
    // Un token con i soli moduli scelti.
    let ok = call(
        &fx,
        "ui_my_token_create",
        &body("7", "Cdr:Lettura,Extensions:Nessuno", "false", ""),
        &cookie,
    )
    .await;
    assert_eq!(ok.status, StatusCode::OK, "{}", ok.body);
    assert_eq!(ok.json()["token"]["grants_label"], "1 modulo");
    assert_eq!(ok.json()["token"]["me_access"], false);
    // Il limite di 10 token attivi: il testo è il nostro.
    for _ in 0..9 {
        let reply = create_mine(&fx, &cookie, "").await;
        assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    }
    let limit = create_mine(&fx, &cookie, "").await;
    assert_eq!(limit.status, StatusCode::CONFLICT, "{}", limit.body);
    assert_eq!(limit.message(), texts::LIMIT_USER);
    assert!(is_manage_message(&limit.message()));
}

#[tokio::test]
async fn can_create_false_with_breakglass_only() {
    let fx = fixture().await;
    let (cookie, user_id) = person(&fx.state, "senzaruoli", &[]).await;
    yggdrasil_acl::activate_breakglass(
        &fx.state.mongo,
        yggdrasil_acl::BreakglassGrant {
            activated_by: "root".to_string(),
            elevated_user: user_id,
            scope: yggdrasil_acl::BreakglassScope::Tenant(TenantSlug::parse("acme").unwrap()),
            reason: "test".to_string(),
            expires_at: DateTime::from_millis(DateTime::now().timestamp_millis() + 3_600_000),
        },
        false,
    )
    .await
    .unwrap();

    let list = call(&fx, "ui_my_tokens", "tenant=acme", &cookie).await;
    assert_eq!(list.status, StatusCode::OK, "{}", list.body);
    assert_eq!(list.json()["can_create"], false);
    assert_eq!(list.json()["choices"].as_array().unwrap().len(), 0);
    let html = page(&fx, "/acme/admin/me/tokens", &cookie).await;
    assert_eq!(html.status, StatusCode::OK, "{}", html.body);
    assert!(
        html.body.contains(texts::CREATE_NEEDS_PERMISSION),
        "{}",
        html.body
    );
    assert!(!html.body.contains(texts::NEW_TOKEN), "{}", html.body);
    let refused = create_mine(&fx, &cookie, "").await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN, "{}", refused.body);
    assert_eq!(refused.message(), texts::FORBIDDEN);
}

#[tokio::test]
async fn choices_follow_own_levels() {
    let fx = fixture().await;
    role(
        &fx.state,
        "creatori",
        &[
            (Module::PersonalTokens, Level::Scrittura),
            (Module::Cdr, Level::Lettura),
            (Module::Extensions, Level::Scrittura),
            (Module::Users, Level::Scrittura),
        ],
    )
    .await;
    let (cookie, _) = person(&fx.state, "creatore", &["creatori"]).await;
    let list = call(&fx, "ui_my_tokens", "tenant=acme", &cookie).await;
    let json = list.json();
    assert_eq!(json["can_create"], true);
    let choices = json["choices"].as_array().unwrap();
    let max = |module: &str| {
        choices
            .iter()
            .find(|choice| choice["module"] == module)
            .map(|choice| choice["max_level"].clone())
    };
    assert_eq!(max("Cdr"), Some(serde_json::json!("Lettura")));
    assert_eq!(max("Extensions"), Some(serde_json::json!("Scrittura")));
    for never in ["Users", "Applications", "PersonalTokens", "Queues"] {
        assert_eq!(max(never), None, "{never}");
    }
    let html = page(&fx, "/acme/admin/me/tokens", &cookie).await;
    assert!(html.body.contains(texts::NEW_TOKEN), "{}", html.body);
}

#[tokio::test]
async fn other_peoples_tokens_are_not_found() {
    let fx = fixture().await;
    let (alice, _) = person(&fx.state, "alice", &["tenant-admin"]).await;
    let (bob, _) = person(&fx.state, "bob", &["tenant-admin"]).await;
    let created = create_mine(&fx, &alice, "").await;
    let id = created.json()["token"]["id"].as_str().unwrap().to_string();
    for function in ["ui_my_token_get", "ui_my_token_revoke"] {
        let reply = call(&fx, function, &format!("tenant=acme&id={id}"), &bob).await;
        assert_eq!(
            reply.status,
            StatusCode::NOT_FOUND,
            "{function}: {}",
            reply.body
        );
        assert_eq!(reply.message(), texts::NOT_FOUND);
        assert!(is_manage_message(&reply.message()));
    }
    let list = call(&fx, "ui_my_tokens", "tenant=acme", &bob).await;
    assert_eq!(list.json()["items"].as_array().unwrap().len(), 0);
}

#[tokio::test]
async fn can_revoke_follows_admin_rule() {
    let fx = fixture().await;
    role(&fx.state, "gestori", &[(Module::Users, Level::Scrittura)]).await;
    role(
        &fx.state,
        "forti",
        &[
            (Module::PersonalTokens, Level::Scrittura),
            (Module::CallRecordings, Level::Scrittura),
        ],
    )
    .await;
    role(&fx.state, "lettori", &[(Module::Users, Level::Elenco)]).await;
    let (manager, _) = person(&fx.state, "gestore", &["gestori"]).await;
    let (reader, _) = person(&fx.state, "lettore", &["lettori"]).await;
    let (strong, _) = person(&fx.state, "forte", &["forti"]).await;
    let (weak, weak_id) = person(&fx.state, "debole", &["tenant-admin"]).await;
    let weak_token = create_mine(&fx, &weak, "").await.json()["token"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let strong_token = create_mine(&fx, &strong, "").await.json()["token"]["id"]
        .as_str()
        .unwrap()
        .to_string();

    let rows = |reply: &Reply| -> Vec<(String, bool)> {
        reply.json()["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| {
                (
                    row["id"].as_str().unwrap().to_string(),
                    row["can_revoke"].as_bool().unwrap(),
                )
            })
            .collect()
    };
    // `Users: Scrittura` ma proprietari con livelli sopra i suoi: no;
    // il proprietario `tenant-admin` ha livelli sopra il gestore: no.
    let list = call(&fx, "ui_personal_tokens", "tenant=acme", &manager).await;
    assert_eq!(list.status, StatusCode::OK, "{}", list.body);
    for (_, can) in rows(&list) {
        assert!(!can);
    }
    // Chi ha tutto (`tenant-admin`) revoca quello del più debole, non del
    // più forte quando ha livelli propri sopra.
    let (root, _) = person(&fx.state, "radice", &["tenant-admin"]).await;
    let list = call(&fx, "ui_personal_tokens", "tenant=acme", &root).await;
    let rows_root = rows(&list);
    assert!(rows_root.iter().any(|(id, can)| id == &weak_token && *can));
    assert!(
        rows_root
            .iter()
            .any(|(id, can)| id == &strong_token && !*can)
    );
    // Solo `Elenco`: nessuna revoca, nemmeno nella pagina.
    let list = call(&fx, "ui_personal_tokens", "tenant=acme", &reader).await;
    assert!(rows(&list).iter().all(|(_, can)| !can));
    let html = page(&fx, "/acme/admin/personal-tokens", &reader).await;
    assert_eq!(html.status, StatusCode::OK, "{}", html.body);
    assert!(!html.body.contains("revoke:"), "{}", html.body);
    assert!(
        html.body.contains(&format!("detail:{weak_token}")),
        "{}",
        html.body
    );
    let refused = call(
        &fx,
        "ui_personal_token_revoke",
        &format!("tenant=acme&id={weak_token}"),
        &reader,
    )
    .await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN, "{}", refused.body);
    let refused = call(
        &fx,
        "ui_personal_token_revoke",
        &format!("tenant=acme&id={strong_token}"),
        &root,
    )
    .await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN, "{}", refused.body);
    assert_eq!(refused.message(), texts::FORBIDDEN);

    // La pagina dell'amministratore offre «Revoca» solo dove vale.
    let html = page(&fx, "/acme/admin/personal-tokens", &root).await;
    assert!(
        html.body
            .contains(&format!("data-user-action=\"revoke:{weak_token}\"")),
        "{}",
        html.body
    );
    assert!(
        !html.body.contains(&format!("revoke:{strong_token}")),
        "{}",
        html.body
    );
    let revoked = call(
        &fx,
        "ui_personal_token_revoke",
        &format!("tenant=acme&id={weak_token}"),
        &root,
    )
    .await;
    assert_eq!(revoked.status, StatusCode::OK, "{}", revoked.body);
    let missing = call(
        &fx,
        "ui_personal_token_revoke",
        "tenant=acme&id=0000000000000000",
        &root,
    )
    .await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND, "{}", missing.body);
    assert_eq!(missing.message(), texts::NOT_FOUND);

    // Filtri e dettaglio dell'amministratore.
    let by_user = call(
        &fx,
        "ui_personal_tokens",
        &format!("tenant=acme&user_id={weak_id}&status=revoked"),
        &root,
    )
    .await;
    assert_eq!(rows(&by_user).len(), 1);
    assert!(by_user.json()["users"].as_array().unwrap().len() >= 5);
    let bad = call(&fx, "ui_personal_tokens", "tenant=acme&status=boh", &root).await;
    assert_eq!(bad.status, StatusCode::UNPROCESSABLE_ENTITY, "{}", bad.body);
    assert_eq!(bad.message(), texts::INVALID_STATUS);
    let detail = call(
        &fx,
        "ui_personal_token_get",
        &format!("tenant=acme&id={strong_token}"),
        &root,
    )
    .await;
    assert_eq!(detail.status, StatusCode::OK, "{}", detail.body);
    assert_eq!(detail.json()["usable"], true);
    assert!(
        detail.json()["permissions"]
            .as_array()
            .unwrap()
            .iter()
            .any(|entry| entry[0] == Module::CallRecordings.label_it() && entry[1] == "Scrittura"),
        "{}",
        detail.body
    );
    assert_eq!(detail.json()["row"]["can_revoke"], false);
}
