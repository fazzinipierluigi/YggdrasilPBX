//! Costruire un router della UI mentre un altro thread renderizza una pagina
//! non deve bloccare la risposta di quella pagina.
//!
//! `leptos_axum::generate_route_list` esegue `App` sotto
//! `leptos::server::SuppressResourceLoad`, che in leptos_server 0.8 è un flag
//! globale del processo, non del thread: ogni `Resource` che parte, in
//! qualunque thread, mentre il flag è attivo resta in attesa per sempre, e la
//! risposta in streaming della dashboard (i suoi `Transition`) non si chiude
//! mai. Succedeva nei test che costruiscono un router per ogni richiesta, in
//! parallelo (`ui_login`, `ui_auth`, `ui_dashboard`): il router deve generare
//! la lista delle rotte una volta sola per processo (`ui::route_list`).
//!
//! Il test rende la corsa sistematica: alcuni thread, ciascuno con il suo
//! runtime a un thread come `#[tokio::test]`, chiedono la dashboard con un
//! router nuovo a ogni richiesta, mentre un altro thread costruisce router
//! (della UI e del wizard di setup) senza sosta. File a sé, cioè un processo
//! a sé: il flag è globale.

use crate::common;

use axum::http::{StatusCode, header};
use axum::response::IntoResponse;
use axum_extra::extract::cookie::{Cookie, SignedCookieJar};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use tower::ServiceExt;
use yggdrasil_acl::{GrantEntry, Level, Module, Role, assign_roles};
use yggdrasil_auth::session::{TENANT_SESSIONS_COLLECTION, create_session};
use yggdrasil_db::{MongoContext, TenantDocument, TenantSlug, TenantStatus};
use yggdrasil_server::AppState;
use yggdrasil_server::ui;

/// Thread che chiedono la dashboard e richieste di ciascuno.
const CLIENTS: usize = 4;
const REQUESTS: usize = 10;
/// Tempo massimo per ciascuna risposta, intestazioni e corpo: in condizioni
/// normali bastano pochi millisecondi.
const RESPONSE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);

/// Tenant `acme` con un utente con `Stato: Lettura` e il cookie della sua
/// sessione.
async fn fixture() -> (common::TestMongo, AppState, String) {
    let mongo = common::start().await;
    let ctx = MongoContext::connect(&mongo.uri).await.unwrap();
    let state = AppState {
        contacts_lookup: Default::default(),
        mongo: Arc::new(ctx),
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
    let db = state.mongo.tenant(&slug);
    db.collection::<Role>("roles")
        .insert_one(Role {
            slug: "lettore".to_string(),
            name: "lettore".to_string(),
            description: None,
            priority: 10,
            is_system: false,
            grants: vec![GrantEntry {
                module: Module::Stato,
                level: Level::Lettura,
            }],
        })
        .await
        .unwrap();
    let user = yggdrasil_auth::user::create_user(&db, "lettore", "lettore", None, "password123")
        .await
        .unwrap();
    assign_roles(
        &state.mongo,
        &slug,
        &user.user_id,
        vec!["lettore".to_string()],
    )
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
    let cookie = SignedCookieJar::new(state.key.clone())
        .add(Cookie::new(
            yggdrasil_server::auth::SESSION_COOKIE_NAME,
            session.token,
        ))
        .into_response()
        .headers()
        .get(header::SET_COOKIE)
        .unwrap()
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string();
    (mongo, state, cookie)
}

/// Dashboard di `acme` con un router nuovo: `Some(corpo)` se la risposta si
/// chiude entro [`RESPONSE_TIMEOUT`], `None` se resta appesa.
async fn dashboard(state: &AppState, cookie: &str) -> Option<String> {
    let router = ui::router(state.clone());
    tokio::time::timeout(RESPONSE_TIMEOUT, async move {
        let response = router
            .oneshot(
                axum::http::Request::builder()
                    .uri("/acme/")
                    .header(header::COOKIE, cookie)
                    .body(axum::body::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let body = axum::body::to_bytes(response.into_body(), 4 * 1024 * 1024)
            .await
            .unwrap();
        String::from_utf8_lossy(&body).to_string()
    })
    .await
    .ok()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn building_routers_does_not_block_pages_rendered_meanwhile() {
    let (_mongo, state, cookie) = fixture().await;

    let stop = Arc::new(AtomicBool::new(false));
    let builder = {
        let state = state.clone();
        let stop = stop.clone();
        std::thread::spawn(move || {
            while !stop.load(Ordering::SeqCst) {
                drop(ui::router(state.clone()));
                drop(yggdrasil_server::setup::wizard_router(state.clone()));
            }
        })
    };
    let clients: Vec<_> = (0..CLIENTS)
        .map(|_| {
            let state = state.clone();
            let cookie = cookie.clone();
            std::thread::spawn(move || {
                let runtime = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .unwrap();
                runtime.block_on(async move {
                    let mut blocked = 0;
                    for _ in 0..REQUESTS {
                        match dashboard(&state, &cookie).await {
                            // Lo stato arriva nel frammento in streaming del
                            // suo `Transition`, dopo la shell.
                            Some(body) => assert!(body.contains("Raggiungibile"), "{body}"),
                            None => blocked += 1,
                        }
                    }
                    blocked
                })
            })
        })
        .collect();
    let blocked: usize = tokio::task::spawn_blocking(move || {
        clients
            .into_iter()
            .map(|client| client.join().unwrap())
            .sum()
    })
    .await
    .unwrap();
    stop.store(true, Ordering::SeqCst);
    tokio::task::spawn_blocking(move || builder.join().unwrap())
        .await
        .unwrap();
    assert_eq!(
        blocked,
        0,
        "risposte della dashboard rimaste appese su {}",
        CLIENTS * REQUESTS
    );
}
