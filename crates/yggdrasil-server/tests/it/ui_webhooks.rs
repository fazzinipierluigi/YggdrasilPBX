//! Pannello web dei webhook (Fase 4, pezzo 9, Task 6), dal router della UI con
//! MongoDB:
//! - pagine e server function dichiarate con `Applications` (e la sessione di
//!   piattaforma per le reti);
//! - creazione, modifica, rotazione, prova e cancellazione dal pannello: il
//!   segreto esce solo dalla creazione e dalla rotazione, mai da elenco,
//!   scheda o pagine;
//! - la scheda e la pagina mostrano l'URL senza query, lo stato e le consegne;
//! - errori col testo nostro dell'elenco chiuso, mai quello del dominio;
//! - il corpo di una consegna `full` è nascosto senza `Dati personali`;
//! - le reti interne della piattaforma fanno il giro (lettura, sostituzione
//!   dell'elenco intero, errore sul campo `networks`).

use crate::common;

use axum::http::{StatusCode, header};
use axum::response::IntoResponse;
use axum_extra::extract::cookie::{Cookie, SignedCookieJar};
use mongodb::bson::{DateTime, doc};
use std::net::IpAddr;
use tower::ServiceExt;
use yggdrasil_acl::{GrantEntry, Level, Module, Role, assign_roles};
use yggdrasil_auth::app_token::{APPLICATIONS_COLLECTION, ApplicationDoc};
use yggdrasil_auth::session::{
    PLATFORM_SESSIONS_COLLECTION, TENANT_SESSIONS_COLLECTION, create_session,
};
use yggdrasil_auth::webhook::{
    DeliveryDoc, DeliveryKind, DeliveryStatus, EnvelopeView, WEBHOOK_DELIVERIES_COLLECTION,
};
use yggdrasil_db::{TenantDocument, TenantSlug, TenantStatus};
use yggdrasil_server::auth::SESSION_COOKIE_NAME;
use yggdrasil_server::platform_auth::PLATFORM_SESSION_COOKIE_NAME;
use yggdrasil_server::ui_auth::{UI_PAGES, UI_SERVER_FNS, UiAccess};
use yggdrasil_server::{AppState, ClientAddr, ui};
use yggdrasil_ui::server::is_manage_message;
use yggdrasil_ui::webhooks as texts;

const SECRET_QUERY: &str = "k=f4kquery";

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
                created_at: DateTime::now(),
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
    // Il client è `x-test-ip`, come lo metterebbe lo strato di `ClientAddr`.
    let router = ui::router(state.clone()).layer(axum::middleware::from_fn(
        |mut request: axum::extract::Request, next: axum::middleware::Next| async move {
            let client = request
                .headers()
                .get("x-test-ip")
                .and_then(|value| value.to_str().ok())
                .and_then(|value| value.parse::<IpAddr>().ok());
            if let Some(client) = client {
                request.extensions_mut().insert(ClientAddr(client));
            }
            next.run(request).await
        },
    ));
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

    fn field(&self) -> Option<String> {
        self.json()["field"].as_str().map(str::to_string)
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
            .header("x-test-ip", "203.0.113.9")
            .body(axum::body::Body::from(body.to_string()))
            .unwrap(),
    )
    .await
}

fn encode(text: &str) -> String {
    yggdrasil_ui::pages::manage::encode_query(text)
}

/// Applicazione che riceve le chiamate, entro i livelli di `tenant-admin`.
async fn calls_app(fx: &Fixture, name: &str) -> String {
    insert_app(
        &fx.state,
        name,
        &[
            (Module::ActiveCalls, Level::Elenco),
            (Module::Extensions, Level::Elenco),
        ],
    )
    .await
}

/// Crea un webhook dal pannello e ne dà la risposta.
async fn create_webhook(fx: &Fixture, cookie: &str, app: &str, url: &str) -> serde_json::Value {
    let created = call(
        fx,
        "ui_webhooks_create",
        &format!(
            "tenant=acme&app_id={app}&url={}&description=&events={}",
            encode(url),
            encode("call.*,extension.state")
        ),
        cookie,
    )
    .await;
    assert_eq!(created.status, StatusCode::OK, "{}", created.body);
    created.json()
}

/// Consegna scritta a mano nel registro.
async fn insert_delivery(
    state: &AppState,
    webhook: &str,
    app: &str,
    status: DeliveryStatus,
    view: EnvelopeView,
) -> String {
    let id = uuid::Uuid::new_v4().to_string();
    db(state)
        .collection::<DeliveryDoc>(WEBHOOK_DELIVERIES_COLLECTION)
        .insert_one(DeliveryDoc {
            id: id.clone(),
            webhook_id: webhook.to_string(),
            app_id: app.to_string(),
            kind: DeliveryKind::Event,
            event_id: Some("boot-1".to_string()),
            event_type: "call.started".to_string(),
            view,
            body: r#"{"id":"boot-1","type":"call.started","data":{"from":"+393331234567"}}"#
                .to_string(),
            status,
            error: (status == DeliveryStatus::Failed).then(|| "http_status".to_string()),
            attempts: Vec::new(),
            schedule_step: 0,
            next_attempt_at: None,
            created_at: DateTime::now(),
            completed_at: (status != DeliveryStatus::Pending).then(DateTime::now),
        })
        .await
        .unwrap();
    id
}

fn tenant_level(access: UiAccess, module: Module) -> Option<Level> {
    match access {
        UiAccess::Tenant(required) if required.module == module => Some(required.level),
        _ => None,
    }
}

#[test]
fn pages_and_server_fns_are_declared() {
    let page = UI_PAGES
        .iter()
        .find(|page| page.path == "/{tenant}/admin/applications/{id}/webhooks/{webhook_id}")
        .expect("pagina del webhook dichiarata");
    assert_eq!(
        tenant_level(page.access, Module::Applications),
        Some(Level::Lettura)
    );
    for (name, level) in [
        ("ui_webhooks_list", Level::Lettura),
        ("ui_webhooks_get", Level::Lettura),
        ("ui_webhooks_deliveries", Level::Lettura),
        ("ui_webhooks_delivery", Level::Lettura),
        ("ui_webhooks_create", Level::Scrittura),
        ("ui_webhooks_update", Level::Scrittura),
        ("ui_webhooks_delete", Level::Scrittura),
        ("ui_webhooks_rotate_secret", Level::Scrittura),
        ("ui_webhooks_ping", Level::Scrittura),
        ("ui_webhooks_delivery_retry", Level::Scrittura),
    ] {
        let path = format!("/api/{name}");
        let access = UI_SERVER_FNS
            .iter()
            .find(|function| function.path == path)
            .unwrap_or_else(|| panic!("{path} non dichiarata"))
            .access;
        assert_eq!(
            tenant_level(access, Module::Applications),
            Some(level),
            "{path}"
        );
    }
    for name in [
        "ui_security_webhook_networks",
        "ui_security_webhook_networks_set",
    ] {
        let path = format!("/api/{name}");
        let access = UI_SERVER_FNS
            .iter()
            .find(|function| function.path == path)
            .unwrap_or_else(|| panic!("{path} non dichiarata"))
            .access;
        assert!(matches!(access, UiAccess::PlatformSession), "{path}");
    }
}

#[tokio::test]
async fn panel_flow_keeps_the_secret_to_the_two_responses() {
    let fx = fixture().await;
    let admin = person(&fx.state, "admin", &["tenant-admin"]).await;
    let app = calls_app(&fx, "Gestionale").await;
    let url = format!("https://crm.example.com/hooks/pbx?{SECRET_QUERY}");

    let created = create_webhook(&fx, &admin, &app, &url).await;
    let secret = created["secret"].as_str().unwrap().to_string();
    assert!(secret.starts_with("whsec_"), "{created}");
    let id = created["webhook"]["id"].as_str().unwrap().to_string();
    assert_eq!(
        created["webhook"]["url_display"],
        "https://crm.example.com/hooks/pbx"
    );
    assert_eq!(created["webhook"]["status"], "active");

    // Elenco e scheda: mai il segreto né la query nell'elenco.
    let list = call(
        &fx,
        "ui_webhooks_list",
        &format!("tenant=acme&app_id={app}"),
        &admin,
    )
    .await;
    assert_eq!(list.status, StatusCode::OK, "{}", list.body);
    assert!(!list.body.contains(&secret), "{}", list.body);
    assert!(!list.body.contains(SECRET_QUERY), "{}", list.body);
    let json = list.json();
    assert_eq!(json["can_act"], true);
    assert_eq!(json["webhooks"].as_array().unwrap().len(), 1);
    // Il catalogo è tutto elencato; i tipi senza permesso hanno il motivo.
    let choices = json["choices"].as_array().unwrap();
    assert_eq!(choices.len(), 9);
    let presence = choices
        .iter()
        .find(|choice| choice["name"] == "presence.changed")
        .unwrap();
    assert_eq!(presence["allowed"], false);
    assert!(presence["reason"].as_str().is_some_and(|r| !r.is_empty()));
    let started = choices
        .iter()
        .find(|choice| choice["name"] == "call.started")
        .unwrap();
    assert_eq!(started["allowed"], true);

    let get = call(
        &fx,
        "ui_webhooks_get",
        &format!("tenant=acme&app_id={app}&webhook_id={id}"),
        &admin,
    )
    .await;
    assert_eq!(get.status, StatusCode::OK, "{}", get.body);
    assert!(!get.body.contains(&secret), "{}", get.body);
    // La scheda porta l'URL intero, per modificarlo.
    assert_eq!(get.json()["url"], url);
    assert_eq!(get.json()["application_name"], "Gestionale");

    // Le pagine: URL senza query, stato, mai il segreto.
    let app_page = page(&fx, &format!("/acme/admin/applications/{app}"), &admin).await;
    assert_eq!(app_page.status, StatusCode::OK, "{}", app_page.body);
    assert!(
        app_page.body.contains(texts::SECTION_TITLE),
        "{}",
        app_page.body
    );
    assert!(
        app_page.body.contains("https://crm.example.com/hooks/pbx"),
        "{}",
        app_page.body
    );
    assert!(!app_page.body.contains(SECRET_QUERY), "{}", app_page.body);
    assert!(!app_page.body.contains(&secret));
    assert!(
        app_page.body.contains(texts::NEW_WEBHOOK),
        "{}",
        app_page.body
    );
    let hook_page = page(
        &fx,
        &format!("/acme/admin/applications/{app}/webhooks/{id}"),
        &admin,
    )
    .await;
    assert_eq!(hook_page.status, StatusCode::OK, "{}", hook_page.body);
    assert!(
        hook_page.body.contains(texts::DELIVERIES_TITLE),
        "{}",
        hook_page.body
    );
    assert!(hook_page.body.contains(texts::ROTATE), "{}", hook_page.body);
    assert!(!hook_page.body.contains(&secret));

    // Modifica: l'interruttore parte solo se cambia; un `enabled` vuoto
    // lascia lo stato com'è.
    let off = call(
        &fx,
        "ui_webhooks_update",
        &format!(
            "tenant=acme&app_id={app}&webhook_id={id}&url={}&description=Nuova&events={}&enabled=false",
            encode(&url),
            encode("call.*")
        ),
        &admin,
    )
    .await;
    assert_eq!(off.status, StatusCode::OK, "{}", off.body);
    assert_eq!(off.json()["row"]["status"], "disabled");
    assert_eq!(off.json()["enabled"], false);
    assert_eq!(off.json()["description"], "Nuova");
    let same = call(
        &fx,
        "ui_webhooks_update",
        &format!(
            "tenant=acme&app_id={app}&webhook_id={id}&url={}&description=&events={}&enabled=",
            encode(&url),
            encode("call.*")
        ),
        &admin,
    )
    .await;
    assert_eq!(same.status, StatusCode::OK, "{}", same.body);
    assert_eq!(same.json()["row"]["status"], "disabled");
    assert_eq!(same.json()["description"], serde_json::Value::Null);

    // Rotazione: il segreto nuovo esce una sola volta e cambia.
    let rotated = call(
        &fx,
        "ui_webhooks_rotate_secret",
        &format!("tenant=acme&app_id={app}&webhook_id={id}&keep_previous=true"),
        &admin,
    )
    .await;
    assert_eq!(rotated.status, StatusCode::OK, "{}", rotated.body);
    let new_secret = rotated.json()["secret"].as_str().unwrap().to_string();
    assert_ne!(new_secret, secret);
    let get = call(
        &fx,
        "ui_webhooks_get",
        &format!("tenant=acme&app_id={app}&webhook_id={id}"),
        &admin,
    )
    .await;
    assert!(!get.body.contains(&new_secret), "{}", get.body);
    assert!(get.json()["previous_secret_expires_at"].is_i64());

    // Cancellazione.
    let deleted = call(
        &fx,
        "ui_webhooks_delete",
        &format!("tenant=acme&app_id={app}&webhook_id={id}"),
        &admin,
    )
    .await;
    assert_eq!(deleted.status, StatusCode::OK, "{}", deleted.body);
    let gone = call(
        &fx,
        "ui_webhooks_get",
        &format!("tenant=acme&app_id={app}&webhook_id={id}"),
        &admin,
    )
    .await;
    assert_eq!(gone.status, StatusCode::NOT_FOUND, "{}", gone.body);
    assert_eq!(gone.message(), texts::WEBHOOK_NOT_FOUND);
}

#[tokio::test]
async fn errors_use_our_text_from_the_closed_list() {
    let fx = fixture().await;
    let admin = person(&fx.state, "admin", &["tenant-admin"]).await;
    let app = calls_app(&fx, "Gestionale").await;

    let bad_url = call(
        &fx,
        "ui_webhooks_create",
        &format!(
            "tenant=acme&app_id={app}&url={}&description=&events=call.*",
            encode("ftp://crm.example.com/")
        ),
        &admin,
    )
    .await;
    assert_eq!(
        bad_url.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{}",
        bad_url.body
    );
    assert_eq!(bad_url.field().as_deref(), Some("url"));
    assert_eq!(bad_url.message(), texts::INVALID_URL);

    let bad_events = call(
        &fx,
        "ui_webhooks_create",
        &format!(
            "tenant=acme&app_id={app}&url={}&description=&events=presence.changed",
            encode("https://crm.example.com/")
        ),
        &admin,
    )
    .await;
    assert_eq!(
        bad_events.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{}",
        bad_events.body
    );
    assert_eq!(bad_events.field().as_deref(), Some("events"));
    assert_eq!(bad_events.message(), texts::INVALID_EVENTS);

    let missing_app = call(
        &fx,
        "ui_webhooks_list",
        "tenant=acme&app_id=non-esiste",
        &admin,
    )
    .await;
    assert_eq!(
        missing_app.status,
        StatusCode::NOT_FOUND,
        "{}",
        missing_app.body
    );
    assert!(is_manage_message(&missing_app.message()));

    // Il limite: cinque per applicazione.
    for n in 0..5 {
        create_webhook(&fx, &admin, &app, &format!("https://crm.example.com/{n}")).await;
    }
    let sixth = call(
        &fx,
        "ui_webhooks_create",
        &format!(
            "tenant=acme&app_id={app}&url={}&description=&events=call.*",
            encode("https://crm.example.com/6")
        ),
        &admin,
    )
    .await;
    assert_eq!(sixth.status, StatusCode::CONFLICT, "{}", sixth.body);
    assert_eq!(sixth.message(), texts::LIMIT_WEBHOOKS);

    // Filtro sconosciuto sul registro.
    let list = call(
        &fx,
        "ui_webhooks_list",
        &format!("tenant=acme&app_id={app}"),
        &admin,
    )
    .await;
    let id = list.json()["webhooks"][0]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let filter = call(
        &fx,
        "ui_webhooks_deliveries",
        &format!("tenant=acme&app_id={app}&webhook_id={id}&status=boh&after="),
        &admin,
    )
    .await;
    assert_eq!(
        filter.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{}",
        filter.body
    );
    assert_eq!(filter.message(), texts::INVALID_FILTER);

    // Una consegna consegnata non si ritenta: testo nostro.
    let delivered = insert_delivery(
        &fx.state,
        &id,
        &app,
        DeliveryStatus::Delivered,
        EnvelopeView::Masked,
    )
    .await;
    let retry = call(
        &fx,
        "ui_webhooks_delivery_retry",
        &format!("tenant=acme&app_id={app}&webhook_id={id}&delivery_id={delivered}"),
        &admin,
    )
    .await;
    assert_eq!(retry.status, StatusCode::CONFLICT, "{}", retry.body);
    assert_eq!(retry.message(), texts::RETRY_NOT_ALLOWED);
    let missing = call(
        &fx,
        "ui_webhooks_delivery",
        &format!("tenant=acme&app_id={app}&webhook_id={id}&delivery_id=non-esiste"),
        &admin,
    )
    .await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND, "{}", missing.body);
    assert_eq!(missing.message(), texts::DELIVERY_NOT_FOUND);
}

#[tokio::test]
async fn read_only_user_cannot_write_and_sees_no_actions() {
    let fx = fixture().await;
    let admin = person(&fx.state, "admin", &["tenant-admin"]).await;
    let app = calls_app(&fx, "Gestionale").await;
    let created = create_webhook(&fx, &admin, &app, "https://crm.example.com/hook").await;
    let id = created["webhook"]["id"].as_str().unwrap().to_string();
    role(
        &fx.state,
        "lettori",
        &[(Module::Applications, Level::Lettura)],
    )
    .await;
    let reader = person(&fx.state, "lettore", &["lettori"]).await;

    let write = call(
        &fx,
        "ui_webhooks_create",
        &format!(
            "tenant=acme&app_id={app}&url={}&description=&events=call.*",
            encode("https://crm.example.com/x")
        ),
        &reader,
    )
    .await;
    assert_eq!(write.status, StatusCode::FORBIDDEN, "{}", write.body);
    let list = call(
        &fx,
        "ui_webhooks_list",
        &format!("tenant=acme&app_id={app}"),
        &reader,
    )
    .await;
    assert_eq!(list.status, StatusCode::OK, "{}", list.body);
    assert_eq!(list.json()["can_act"], false);
    let detail = page(&fx, &format!("/acme/admin/applications/{app}"), &reader).await;
    assert_eq!(detail.status, StatusCode::OK, "{}", detail.body);
    assert!(!detail.body.contains(texts::NEW_WEBHOOK), "{}", detail.body);
    let hook = page(
        &fx,
        &format!("/acme/admin/applications/{app}/webhooks/{id}"),
        &reader,
    )
    .await;
    assert_eq!(hook.status, StatusCode::OK, "{}", hook.body);
    assert!(!hook.body.contains(texts::ROTATE), "{}", hook.body);
}

#[tokio::test]
async fn delivery_payload_follows_personal_data() {
    let fx = fixture().await;
    let admin = person(&fx.state, "admin", &["tenant-admin"]).await;
    let app = calls_app(&fx, "Gestionale").await;
    let created = create_webhook(&fx, &admin, &app, "https://crm.example.com/hook").await;
    let id = created["webhook"]["id"].as_str().unwrap().to_string();
    let full = insert_delivery(
        &fx.state,
        &id,
        &app,
        DeliveryStatus::Failed,
        EnvelopeView::Full,
    )
    .await;
    role(
        &fx.state,
        "senza-numeri",
        &[
            (Module::Applications, Level::Scrittura),
            (Module::ActiveCalls, Level::Elenco),
            (Module::Extensions, Level::Elenco),
        ],
    )
    .await;
    let blind = person(&fx.state, "cieco", &["senza-numeri"]).await;
    let uri = format!("tenant=acme&app_id={app}&webhook_id={id}&delivery_id={full}");

    let hidden = call(&fx, "ui_webhooks_delivery", &uri, &blind).await;
    assert_eq!(hidden.status, StatusCode::OK, "{}", hidden.body);
    assert_eq!(hidden.json()["payload_hidden"], true);
    assert_eq!(hidden.json()["payload"], serde_json::Value::Null);
    assert!(!hidden.body.contains("393331234567"), "{}", hidden.body);
    assert_eq!(hidden.json()["can_retry"], true);

    // Il registro: righe senza corpo.
    let listed = call(
        &fx,
        "ui_webhooks_deliveries",
        &format!("tenant=acme&app_id={app}&webhook_id={id}&status=failed&after="),
        &blind,
    )
    .await;
    assert_eq!(listed.status, StatusCode::OK, "{}", listed.body);
    assert_eq!(listed.json()["items"].as_array().unwrap().len(), 1);
    assert!(!listed.body.contains("393331234567"), "{}", listed.body);

    // Con `Dati personali` il corpo c'è.
    role(
        &fx.state,
        "con-numeri",
        &[
            (Module::Applications, Level::Lettura),
            (Module::PersonalData, Level::Lettura),
        ],
    )
    .await;
    let sighted = person(&fx.state, "vedente", &["con-numeri"]).await;
    let shown = call(&fx, "ui_webhooks_delivery", &uri, &sighted).await;
    assert_eq!(shown.json()["payload_hidden"], false);
    assert!(
        shown.json()["payload"]
            .as_str()
            .unwrap()
            .contains("393331234567"),
        "{}",
        shown.body
    );

    // Il nuovo tentativo rimette in coda e non rimostra i numeri.
    let retried = call(&fx, "ui_webhooks_delivery_retry", &uri, &blind).await;
    assert_eq!(retried.status, StatusCode::OK, "{}", retried.body);
    assert_eq!(retried.json()["row"]["status"], "pending");
    assert_eq!(retried.json()["can_retry"], false);
    assert_eq!(retried.json()["payload_hidden"], true);
    assert!(!retried.body.contains("393331234567"), "{}", retried.body);
    assert_eq!(
        db(&fx.state)
            .collection::<DeliveryDoc>(WEBHOOK_DELIVERIES_COLLECTION)
            .count_documents(doc! { "status": "pending" })
            .await
            .unwrap(),
        1
    );
}

#[tokio::test]
async fn platform_networks_round_trip() {
    let fx = fixture().await;
    let platform = platform_cookie(&fx.state).await;

    let empty = call(&fx, "ui_security_webhook_networks", "", &platform).await;
    assert_eq!(empty.status, StatusCode::OK, "{}", empty.body);
    assert_eq!(empty.json(), serde_json::json!([]));

    let set = call(
        &fx,
        "ui_security_webhook_networks_set",
        &format!(
            "networks={}",
            encode("192.168.10.0/24=acme,beta;10.0.0.0/8")
        ),
        &platform,
    )
    .await;
    assert_eq!(set.status, StatusCode::OK, "{}", set.body);
    let expected = serde_json::json!([
        { "network": "192.168.10.0/24", "tenants": ["acme", "beta"] },
        { "network": "10.0.0.0/8", "tenants": null }
    ]);
    assert_eq!(set.json(), expected);
    let read = call(&fx, "ui_security_webhook_networks", "", &platform).await;
    assert_eq!(read.json(), expected);

    // Errori col testo nostro e il campo `networks`.
    let public = call(
        &fx,
        "ui_security_webhook_networks_set",
        &format!("networks={}", encode("8.8.8.0/24")),
        &platform,
    )
    .await;
    assert_eq!(
        public.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{}",
        public.body
    );
    assert_eq!(public.field().as_deref(), Some("networks"));
    assert_eq!(
        public.message(),
        texts::NETWORK_PUBLIC_TEMPLATE.replace("{}", "8.8.8.0/24")
    );
    assert!(is_manage_message(&public.message()));
    let unknown = call(
        &fx,
        "ui_security_webhook_networks_set",
        &format!("networks={}", encode("10.0.0.0/8=nessuno")),
        &platform,
    )
    .await;
    assert_eq!(
        unknown.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{}",
        unknown.body
    );
    assert_eq!(
        unknown.message(),
        texts::NETWORK_TENANT_TEMPLATE.replace("{}", "10.0.0.0/8")
    );
    // Un errore non cambia l'elenco.
    let read = call(&fx, "ui_security_webhook_networks", "", &platform).await;
    assert_eq!(read.json(), expected);

    // Con l'elenco vuoto si chiudono tutte le reti.
    let cleared = call(
        &fx,
        "ui_security_webhook_networks_set",
        "networks=",
        &platform,
    )
    .await;
    assert_eq!(cleared.status, StatusCode::OK, "{}", cleared.body);
    assert_eq!(cleared.json(), serde_json::json!([]));
}

#[tokio::test]
async fn platform_networks_need_the_platform_session() {
    let fx = fixture().await;
    let admin = person(&fx.state, "admin", &["tenant-admin"]).await;
    for function in [
        "ui_security_webhook_networks",
        "ui_security_webhook_networks_set",
    ] {
        let denied = call(&fx, function, "networks=", &admin).await;
        assert!(
            denied.status == StatusCode::UNAUTHORIZED || denied.status == StatusCode::FORBIDDEN,
            "{function}: {} {}",
            denied.status,
            denied.body
        );
    }
}
