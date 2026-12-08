//! Dashboard su un runtime tokio multi-thread, come nel binario
//! (`#[tokio::main]`): la pagina arriva sempre intera.
//!
//! Il rendering in streaming lascia la pulizia del componente al thread che
//! chiude la risposta; un valore `LocalStorage` letto in `on_cleanup` da un
//! altro thread va in panic ("Dereferenced SendWrapper<T> variable from a
//! thread different to the one it has been created with") e la risposta si
//! interrompe prima del frammento con lo stato. Trovato dal test di
//! installazione (curl con codice 18 su circa tre risposte su quattro). I
//! test `#[tokio::test]` a un thread non lo vedono.
//!
//! Un solo router, condiviso fra le richieste come nel binario. I router
//! costruiti in parallelo alle richieste lasciavano alcune risposte bloccate
//! a metà (la generazione della lista delle rotte ferma ogni `Resource` del
//! processo, vedi `ui::route_list` e `ui_route_list_concurrency.rs`). File a
//! sé, cioè un processo a sé.

use crate::common;

use axum::http::{StatusCode, header};
use axum::response::IntoResponse;
use axum_extra::extract::cookie::{Cookie, SignedCookieJar};
use std::sync::Arc;
use tower::ServiceExt;
use yggdrasil_acl::{GrantEntry, Level, Module, Role, assign_roles};
use yggdrasil_asterisk_supervisor::{AsteriskState, AsteriskStatus, status_channel};
use yggdrasil_auth::session::{TENANT_SESSIONS_COLLECTION, create_session};
use yggdrasil_db::{MongoContext, TenantDocument, TenantSlug, TenantStatus};
use yggdrasil_server::AppState;
use yggdrasil_server::ui;

/// Tempo massimo per ciascuna risposta, intestazioni e corpo.
const RESPONSE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_dashboard_page_is_complete_on_a_multi_thread_runtime() {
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
    status.send_replace(AsteriskStatus {
        state: AsteriskState::Running,
        restarts: 0,
        last_restart_unix: None,
        last_health_ok: Some(true),
        reloads: 0,
        last_reload: None,
    });

    let shared = ui::router(state.clone());
    let mut tasks = Vec::new();
    for _ in 0..40 {
        let router = shared.clone();
        let cookie = cookie.clone();
        tasks.push(tokio::spawn(async move {
            // Ogni risposta (intestazioni e corpo) entro RESPONSE_TIMEOUT: una
            // risposta bloccata conta come incompleta, invece di appendere la
            // CI. `None` = scaduta.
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
                let status = response.status();
                let body = axum::body::to_bytes(response.into_body(), 4 * 1024 * 1024)
                    .await
                    .map(|bytes| String::from_utf8_lossy(&bytes).to_string());
                (status, body)
            })
            .await
            .ok()
        }));
    }
    let mut incomplete = 0;
    for task in tasks {
        match task.await.unwrap() {
            Some((status, Ok(body))) if body.contains("In esecuzione") => {
                assert_eq!(status, StatusCode::OK);
            }
            Some((status, _)) => {
                assert_eq!(status, StatusCode::OK);
                incomplete += 1;
            }
            None => incomplete += 1,
        }
    }
    assert_eq!(
        incomplete, 0,
        "risposte interrotte, scadute o senza lo stato su 40"
    );
}
