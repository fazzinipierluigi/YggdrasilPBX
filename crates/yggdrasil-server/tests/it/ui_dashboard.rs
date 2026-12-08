//! Dashboard di stato: server function `tenant_system_status` e `platform_system_status` e pagine che la
//! mostrano, chiamate attraverso `ui::router` come farebbe il browser.
//!
//! - Senza sessione 401; con un utente senza `Stato: Lettura` 403; la
//!   sessione di piattaforma serve per `tenant` assente, quella del tenant
//!   non basta (e viceversa).
//! - Con il permesso la risposta riporta lo stato pubblicato sul canale
//!   (impostato dal test con `send_replace`) e `mongo_ok`.
//! - MongoDB che non risponde al `ping` (con l'autorizzazione riuscita, cioè
//!   sul MongoDB delle sessioni): 200 con `mongo_ok == false`. Per provarlo il
//!   `ping` va puntato a un MongoDB diverso da quello delle sessioni
//!   (`ui::router_with_status_mongo`).

use crate::common;

use axum::http::{StatusCode, header};
use axum::response::IntoResponse;
use axum_extra::extract::cookie::{Cookie, SignedCookieJar};
use std::sync::Arc;
use tower::ServiceExt;
use yggdrasil_acl::{GrantEntry, Level, Module, Role, assign_roles};
use yggdrasil_asterisk_supervisor::{AsteriskState, AsteriskStatus, ReloadOutcome, status_channel};
use yggdrasil_auth::session::{
    PLATFORM_SESSIONS_COLLECTION, TENANT_SESSIONS_COLLECTION, create_session,
};
use yggdrasil_db::{MongoContext, TenantDocument, TenantSlug, TenantStatus};
use yggdrasil_server::AppState;
use yggdrasil_server::ui;

const PASSWORD: &str = "password123";

struct Fixture {
    _mongo: common::TestMongo,
    state: AppState,
    status: tokio::sync::watch::Sender<AsteriskStatus>,
    /// Utente di `acme` con `Stato: Lettura`.
    reader: String,
    /// Utente di `acme` con `Stato: Elenco` (il livello subito inferiore).
    lister: String,
    /// Amministratore della piattaforma.
    platform: String,
}

fn signed(state: &AppState, cookie_name: &'static str, token: String) -> String {
    let response = SignedCookieJar::new(state.key.clone())
        .add(Cookie::new(cookie_name, token))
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

async fn user_with(state: &AppState, slug: &TenantSlug, role: &str, level: Level) -> String {
    let db = state.mongo.tenant(slug);
    db.collection::<Role>("roles")
        .insert_one(Role {
            slug: role.to_string(),
            name: role.to_string(),
            description: None,
            priority: 10,
            is_system: false,
            grants: vec![GrantEntry {
                module: Module::Stato,
                level,
            }],
        })
        .await
        .unwrap();
    let user = yggdrasil_auth::user::create_user(&db, role, role, None, PASSWORD)
        .await
        .unwrap();
    assign_roles(&state.mongo, slug, &user.user_id, vec![role.to_string()])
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
    signed(
        state,
        yggdrasil_server::auth::SESSION_COOKIE_NAME,
        session.token,
    )
}

async fn fixture() -> Fixture {
    let mongo = common::start().await;
    let ctx = MongoContext::connect(&mongo.uri).await.unwrap();
    let (status, receiver) = status_channel();
    let state = AppState {
        contacts_lookup: Default::default(),
        mongo: Arc::new(ctx),
        key: common::test_cookie_key(),
        shutdown: tokio_util::sync::CancellationToken::new(),
        asterisk_reload: Arc::new(tokio::sync::Notify::new()),
        asterisk_status: receiver,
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
        tftp: Default::default(),
    };
    state
        .mongo
        .control()
        .collection::<TenantDocument>("tenants")
        .insert_one(TenantDocument {
            slug: "acme".to_string(),
            display_name: "Acme".to_string(),
            status: TenantStatus::Active,
            created_at: mongodb::bson::DateTime::now(),
        })
        .await
        .unwrap();
    let slug = TenantSlug::parse("acme").unwrap();
    let reader = user_with(&state, &slug, "lettore", Level::Lettura).await;
    let lister = user_with(&state, &slug, "elenco", Level::Elenco).await;
    let admin = yggdrasil_auth::platform_admin::create_platform_admin(
        &state.mongo.control(),
        "Amministratore",
        "root",
        None,
        PASSWORD,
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
    let platform = signed(
        &state,
        yggdrasil_server::platform_auth::PLATFORM_SESSION_COOKIE_NAME,
        session.token,
    );
    Fixture {
        _mongo: mongo,
        state,
        status,
        reader,
        lister,
        platform,
    }
}

struct Reply {
    status: StatusCode,
    location: Option<String>,
    body: String,
}

async fn send(router: axum::Router, request: axum::http::Request<axum::body::Body>) -> Reply {
    let response = router.oneshot(request).await.unwrap();
    let status = response.status();
    let location = response
        .headers()
        .get(header::LOCATION)
        .map(|value| value.to_str().unwrap().to_string());
    let body = axum::body::to_bytes(response.into_body(), 4 * 1024 * 1024)
        .await
        .unwrap();
    Reply {
        status,
        location,
        body: String::from_utf8_lossy(&body).to_string(),
    }
}

/// Chiamata di `system_status` come la fa il client delle server function.
async fn status_call(router: axum::Router, body: &str, cookie: Option<&str>, form: bool) -> Reply {
    let mut request = axum::http::Request::builder()
        .method("POST")
        .uri(if body.is_empty() {
            "/api/platform_system_status"
        } else {
            "/api/tenant_system_status"
        })
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded");
    request = request.header(
        header::ACCEPT,
        if form {
            "text/html,*/*;q=0.8"
        } else {
            "application/json"
        },
    );
    if let Some(cookie) = cookie {
        request = request.header(header::COOKIE, cookie);
    }
    send(
        router,
        request
            .body(axum::body::Body::from(body.to_string()))
            .unwrap(),
    )
    .await
}

async fn page(router: axum::Router, path: &str, cookie: &str) -> Reply {
    send(
        router,
        axum::http::Request::builder()
            .uri(path)
            .header(header::COOKIE, cookie)
            .body(axum::body::Body::empty())
            .unwrap(),
    )
    .await
}

fn json(reply: &Reply) -> serde_json::Value {
    serde_json::from_str(&reply.body).unwrap_or_else(|error| panic!("{error}: {}", reply.body))
}

fn running() -> AsteriskStatus {
    AsteriskStatus {
        state: AsteriskState::Running,
        restarts: 3,
        last_restart_unix: Some(1_792_159_380),
        last_health_ok: Some(true),
        reloads: 5,
        last_reload: Some(ReloadOutcome {
            at_unix: 1_792_159_400,
            ok: true,
        }),
    }
}

#[tokio::test]
async fn system_status_without_a_session_is_401() {
    let fixture = fixture().await;
    for body in ["tenant=acme", ""] {
        for form in [false, true] {
            let reply = status_call(ui::router(fixture.state.clone()), body, None, form).await;
            if form {
                // Form senza JavaScript: redirect al login con l'errore.
                assert!(
                    reply.status.is_redirection(),
                    "{body:?}: {:?}",
                    reply.status
                );
                assert!(
                    reply
                        .location
                        .as_deref()
                        .is_some_and(|l| l.contains("__err=")),
                    "{body:?}: {:?}",
                    reply.location
                );
            } else {
                assert_eq!(reply.status, StatusCode::UNAUTHORIZED, "{body:?}");
            }
            assert!(!reply.body.contains("Running"), "{}", reply.body);
        }
    }
}

#[tokio::test]
async fn system_status_without_the_stato_permission_is_403() {
    let fixture = fixture().await;
    // Livello subito inferiore a `Lettura`.
    let reply = status_call(
        ui::router(fixture.state.clone()),
        "tenant=acme",
        Some(&fixture.lister),
        false,
    )
    .await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN, "{}", reply.body);
    assert!(!reply.body.contains("mongo_ok"), "{}", reply.body);
}

#[tokio::test]
async fn system_status_returns_the_published_status_and_mongo_ok() {
    let fixture = fixture().await;
    fixture.status.send_replace(running());
    let reply = status_call(
        ui::router(fixture.state.clone()),
        "tenant=acme",
        Some(&fixture.reader),
        false,
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(
        json(&reply),
        serde_json::json!({
            "asterisk": {
                "state": "Running",
                "restarts": 3,
                "last_restart_unix": 1_792_159_380_i64,
                "last_health_ok": true,
                "reloads": 5,
                "last_reload": { "at_unix": 1_792_159_400_i64, "ok": true }
            },
            "mongo_ok": true
        })
    );

    // Un nuovo valore sul canale è quello della chiamata successiva.
    fixture.status.send_replace(AsteriskStatus {
        state: AsteriskState::Restarting,
        restarts: 4,
        last_restart_unix: Some(1_792_159_999),
        last_health_ok: Some(true),
        reloads: 0,
        last_reload: None,
    });
    let reply = status_call(
        ui::router(fixture.state.clone()),
        "tenant=acme",
        Some(&fixture.reader),
        false,
    )
    .await;
    let value = json(&reply);
    assert_eq!(value["asterisk"]["state"], "Restarting");
    assert_eq!(value["asterisk"]["restarts"], 4);
}

#[tokio::test]
async fn system_status_of_the_platform_needs_the_platform_session() {
    let fixture = fixture().await;
    fixture.status.send_replace(running());
    // Con la sessione di piattaforma e senza tenant: lo stato.
    let reply = status_call(
        ui::router(fixture.state.clone()),
        "",
        Some(&fixture.platform),
        false,
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(json(&reply)["asterisk"]["state"], "Running");
    assert_eq!(json(&reply)["mongo_ok"], true);

    // Un utente del tenant, anche con `Stato: Lettura`, non è la piattaforma.
    let reply = status_call(
        ui::router(fixture.state.clone()),
        "",
        Some(&fixture.reader),
        false,
    )
    .await;
    assert_eq!(reply.status, StatusCode::UNAUTHORIZED, "{}", reply.body);
    assert!(!reply.body.contains("mongo_ok"), "{}", reply.body);

    // E la sessione di piattaforma non vale per un tenant.
    let reply = status_call(
        ui::router(fixture.state.clone()),
        "tenant=acme",
        Some(&fixture.platform),
        false,
    )
    .await;
    assert_eq!(reply.status, StatusCode::UNAUTHORIZED, "{}", reply.body);
    assert!(!reply.body.contains("mongo_ok"), "{}", reply.body);
}

/// Autorizzazione riuscita (MongoDB delle sessioni raggiungibile) e `ping`
/// verso un MongoDB che non risponde: la dashboard risponde 200 con
/// `mongo_ok == false`, non un errore.
#[tokio::test]
async fn an_unreachable_mongo_gives_200_with_mongo_ok_false() {
    let fixture = fixture().await;
    fixture.status.send_replace(running());
    // Porta chiusa: si lega una porta libera e si rilascia.
    let port = {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.local_addr().unwrap().port()
    };
    let down = Arc::new(
        MongoContext::connect(&format!(
            "mongodb://127.0.0.1:{port}/?serverSelectionTimeoutMS=300"
        ))
        .await
        .unwrap(),
    );
    let started = std::time::Instant::now();
    for (body, cookie) in [("tenant=acme", &fixture.reader), ("", &fixture.platform)] {
        let router = ui::router_with_status_mongo(fixture.state.clone(), down.clone());
        let reply = status_call(router, body, Some(cookie), false).await;
        assert_eq!(reply.status, StatusCode::OK, "{body:?}: {}", reply.body);
        let value = json(&reply);
        assert_eq!(value["mongo_ok"], false, "{body:?}");
        assert_eq!(value["asterisk"]["state"], "Running", "{body:?}");
    }
    assert!(started.elapsed() < std::time::Duration::from_secs(10));
}

#[tokio::test]
async fn the_dashboard_pages_show_asterisk_and_mongo() {
    let fixture = fixture().await;
    fixture.status.send_replace(running());
    for (path, cookie) in [
        ("/acme/", &fixture.reader),
        ("/platform/", &fixture.platform),
    ] {
        let reply = page(ui::router(fixture.state.clone()), path, cookie).await;
        assert_eq!(reply.status, StatusCode::OK, "{path}");
        for text in [
            "Asterisk",
            "In esecuzione",
            "MongoDB",
            "Raggiungibile",
            "16 ottobre 2026, 14:03 UTC",
        ] {
            assert!(reply.body.contains(text), "{path}: {text}: {}", reply.body);
        }
    }

    // Asterisk in riavvio con l'esito di un processo precedente: la pagina
    // non lo mostra.
    fixture.status.send_replace(AsteriskStatus {
        state: AsteriskState::Restarting,
        restarts: 4,
        last_restart_unix: Some(1_792_159_380),
        last_health_ok: Some(true),
        reloads: 0,
        last_reload: None,
    });
    let reply = page(ui::router(fixture.state.clone()), "/acme/", &fixture.reader).await;
    assert!(reply.body.contains("In riavvio"), "{}", reply.body);
    assert!(!reply.body.contains("Verifica ARI"), "{}", reply.body);
    assert!(!reply.body.contains("Superato"), "{}", reply.body);
}

#[tokio::test]
async fn the_dashboard_page_shows_an_unreachable_mongo() {
    let fixture = fixture().await;
    fixture.status.send_replace(running());
    let port = {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.local_addr().unwrap().port()
    };
    let down = Arc::new(
        MongoContext::connect(&format!(
            "mongodb://127.0.0.1:{port}/?serverSelectionTimeoutMS=300"
        ))
        .await
        .unwrap(),
    );
    let router = ui::router_with_status_mongo(fixture.state.clone(), down);
    let reply = page(router, "/acme/", &fixture.reader).await;
    assert_eq!(reply.status, StatusCode::OK);
    assert!(reply.body.contains("Non raggiungibile"), "{}", reply.body);
    assert!(!reply.body.contains(">Raggiungibile<"), "{}", reply.body);
}

/// Ogni stato del supervisore arriva al client con il proprio nome: uno
/// scambio nella conversione (per esempio `Installing` con `Starting`) lo
/// farebbe sbagliare qui.
#[tokio::test]
async fn every_supervisor_state_is_returned_with_its_own_name() {
    let fixture = fixture().await;
    for (state, name) in [
        (AsteriskState::Installing, "Installing"),
        (AsteriskState::Starting, "Starting"),
        (AsteriskState::Running, "Running"),
        (AsteriskState::Restarting, "Restarting"),
        (AsteriskState::StoppedByOperator, "StoppedByOperator"),
        (AsteriskState::Stopped, "Stopped"),
    ] {
        fixture.status.send_replace(AsteriskStatus {
            state,
            restarts: 7,
            last_restart_unix: Some(42),
            last_health_ok: Some(false),
            reloads: 1,
            last_reload: Some(ReloadOutcome {
                at_unix: 43,
                ok: false,
            }),
        });
        for (body, cookie) in [("tenant=acme", &fixture.reader), ("", &fixture.platform)] {
            let reply =
                status_call(ui::router(fixture.state.clone()), body, Some(cookie), false).await;
            assert_eq!(reply.status, StatusCode::OK, "{name}: {}", reply.body);
            assert_eq!(
                json(&reply)["asterisk"],
                serde_json::json!({
                    "state": name,
                    "restarts": 7,
                    "last_restart_unix": 42,
                    "last_health_ok": false,
                    "reloads": 1,
                    "last_reload": { "at_unix": 43, "ok": false }
                }),
                "{name} {body:?}"
            );
        }
    }
}
