//! WebSocket degli eventi della v1, connessione robusta (Fase 4, pezzo 3,
//! Task 5; spec §10.4-§10.7): ripresa con `resume_after`, heartbeat,
//! credenziale che cambia (avvisi, rilettura, scadenza), client lento,
//! limiti di dimensione, frequenza e connessioni, spegnimento. Tempi del
//! protocollo accorciati con `ProtocolTimings`. Server vero su
//! `127.0.0.1:0` e client `tokio-tungstenite`. Con MongoDB: sotto `flock`.

use crate::api_v1_bearer::app_with_token;
use crate::api_v1_personal_bearer::{personal_token, token_user};
use crate::api_v1_users::cookie_of;
use crate::common::{self, WS_WAIT, WsClient, ws_close, ws_open, ws_recv, ws_send, ws_silent};
use crate::users_service::{Fx, actor, add_role, add_user, fixture};

use axum::http::StatusCode;
use futures::{SinkExt, StreamExt};
use mongodb::bson::{DateTime, Document, doc};
use serde_json::{Value, json};
use std::net::SocketAddr;
use std::time::{Duration, Instant};
use tokio_tungstenite::tungstenite::Message;
use yggdrasil_acl::{GrantEntry, Level, Module, assign_roles};
use yggdrasil_auth::app_token::APP_TOKENS_COLLECTION;
use yggdrasil_auth::personal_token::PERSONAL_TOKENS_COLLECTION;
use yggdrasil_auth::session::TENANT_SESSIONS_COLLECTION;
use yggdrasil_server::events::bus::{BROADCAST_CAPACITY, SnapshotChange, TenantEvent};
use yggdrasil_server::events::ws::ProtocolTimings;
use yggdrasil_server::services::applications::{self, ApplicationPatch};
use yggdrasil_server::services::personal_tokens;
use yggdrasil_server::services::roles::{self, RolePatch};
use yggdrasil_server::services::users::{self, UserPatch};

const EVENTS: &str = "/api/v1/events";

/// Breve attesa per provare che un messaggio non arriva.
const QUIET: Duration = Duration::from_millis(300);

fn auth_header(token: &str) -> String {
    format!("Bearer {token}")
}

async fn open_bearer(addr: SocketAddr, token: &str) -> WsClient {
    ws_open(addr, EVENTS, &[("authorization", &auth_header(token))])
        .await
        .expect("apertura con il Bearer")
}

fn fake(tenant: &str, kind: &'static str, n: u32) -> TenantEvent {
    TenantEvent {
        tenant: tenant.to_string(),
        kind,
        at_ms: 1_796_000_000_000 + i64::from(n),
        full: json!({"call": {"id": format!("1.{n}"), "caller": {"number": "+393331234567"}}}),
        masked: json!({"call": {"id": format!("1.{n}"), "caller": {"number": "+39333*****67"}}}),
        snapshot: SnapshotChange::None,
    }
}

fn publish(fx: &Fx, event: TenantEvent) -> String {
    fx.state.services.events().publish(event).id.clone()
}

/// `subscribe` (con `resume_after` se c'è) e risposta `subscribed`.
async fn subscribe_from(ws: &mut WsClient, events: &[&str], resume_after: Option<&str>) -> Value {
    let mut message = json!({"type": "subscribe", "events": events});
    if let Some(id) = resume_after {
        message["resume_after"] = json!(id);
    }
    ws_send(ws, message).await;
    let subscribed = ws_recv(ws).await;
    assert_eq!(subscribed["type"], "subscribed", "{subscribed}");
    subscribed
}

async fn next_event(ws: &mut WsClient) -> Value {
    let message = ws_recv(ws).await;
    assert_eq!(message["type"], "event", "{message}");
    message["event"].clone()
}

fn set_timings(fx: &Fx, timings: ProtocolTimings) {
    fx.state.services.events().set_protocol_timings(timings);
}

/// Barriera: un `ping` applicativo e il suo `pong`.
async fn barrier(ws: &mut WsClient) {
    ws_send(ws, json!({"type": "ping"})).await;
    assert_eq!(ws_recv(ws).await, json!({"type": "pong"}));
}

/// Chiusura entro `wait` (anche oltre [`WS_WAIT`]).
async fn close_within(ws: &mut WsClient, wait: Duration) -> (u16, String) {
    let deadline = tokio::time::Instant::now() + wait;
    loop {
        let frame = tokio::time::timeout_at(deadline, ws.next())
            .await
            .expect("chiusura entro il tempo");
        match frame {
            Some(Ok(Message::Close(Some(frame)))) => {
                return (u16::from(frame.code), frame.reason.to_string());
            }
            Some(Ok(Message::Ping(_) | Message::Pong(_))) => {}
            other => panic!("attesa una chiusura, arrivato {other:?}"),
        }
    }
}

// ----------------------------------------------------------------- ripresa

#[tokio::test]
async fn resume_after_replays_missing() {
    let fx = fixture().await;
    let (_, _, token) = app_with_token(&fx, "App", &[(Module::ActiveCalls, Level::Elenco)]).await;
    let addr = common::ws_server(fx.state.clone()).await;
    let mut ws = open_bearer(addr, &token).await;
    subscribe_from(&mut ws, &["call.*"], None).await;
    assert_eq!(ws_recv(&mut ws).await["type"], "snapshot");
    let first = publish(&fx, fake("acme", "call.started", 1));
    assert_eq!(next_event(&mut ws).await["id"], first);
    ws.close(None).await.unwrap();

    // Mentre il client è chiuso.
    let missed: Vec<String> = (2..6)
        .map(|n| publish(&fx, fake("acme", "call.ringing", n)))
        .collect();
    publish(&fx, fake("acme-100", "call.ringing", 9));

    let mut ws = open_bearer(addr, &token).await;
    let subscribed = subscribe_from(&mut ws, &["call.*"], Some(&first)).await;
    assert_eq!(subscribed["resumed"], true, "{subscribed}");
    for id in &missed {
        assert_eq!(&next_event(&mut ws).await["id"], id);
    }
    let fresh = publish(&fx, fake("acme", "call.ended", 7));
    assert_eq!(next_event(&mut ws).await["id"], fresh);
    // Niente istantanea né doppioni.
    ws_silent(&mut ws, QUIET).await;
}

#[tokio::test]
async fn resume_unknown_or_old_id_snapshot() {
    let fx = fixture().await;
    let (_, _, token) = app_with_token(&fx, "App", &[(Module::ActiveCalls, Level::Elenco)]).await;
    let addr = common::ws_server(fx.state.clone()).await;
    let first = publish(&fx, fake("acme", "call.started", 1));
    // Potato per numero: oltre la finestra.
    let mut last = String::new();
    for n in 0..1001 {
        last = publish(&fx, fake("acme", "call.ringing", n));
    }
    let (boot, seq) = last.split_once('-').unwrap();
    assert_ne!(boot, "0");
    for id in [
        "inventato".to_string(),
        first.clone(),
        // Un altro processo: altro boot, stesso seq.
        format!("0-{seq}"),
    ] {
        let mut ws = open_bearer(addr, &token).await;
        let subscribed = subscribe_from(&mut ws, &["call.*"], Some(&id)).await;
        assert_eq!(subscribed["resumed"], false, "{id}");
        assert_eq!(ws_recv(&mut ws).await["type"], "snapshot", "{id}");
        ws_silent(&mut ws, Duration::from_millis(100)).await;
    }
}

#[tokio::test]
async fn resume_with_other_tenant_id_fails() {
    let fx = fixture().await;
    let (_, _, token) = app_with_token(&fx, "App", &[(Module::ActiveCalls, Level::Elenco)]).await;
    let addr = common::ws_server(fx.state.clone()).await;
    let other = publish(&fx, fake("acme-100", "call.started", 1));
    publish(&fx, fake("acme-100", "call.ended", 2));
    publish(&fx, fake("acme", "call.started", 3));
    let mut ws = open_bearer(addr, &token).await;
    let subscribed = subscribe_from(&mut ws, &["call.*"], Some(&other)).await;
    assert_eq!(subscribed["resumed"], false);
    assert_eq!(ws_recv(&mut ws).await["type"], "snapshot");
    ws_silent(&mut ws, QUIET).await;
}

#[tokio::test]
async fn resume_uses_current_permissions() {
    let fx = fixture().await;
    add_role(
        &fx,
        "centralino-privacy",
        50,
        &[
            (Module::ActiveCalls, Level::Elenco),
            (Module::PersonalData, Level::Lettura),
        ],
    )
    .await;
    add_role(
        &fx,
        "centralino",
        50,
        &[(Module::ActiveCalls, Level::Elenco)],
    )
    .await;
    let user = add_user(&fx, "privacy", &["centralino-privacy"]).await;
    let cookie = cookie_of(&fx, &user).await;
    let addr = common::ws_server(fx.state.clone()).await;
    let mut ws = ws_open(addr, EVENTS, &[("cookie", &cookie)]).await.unwrap();
    subscribe_from(&mut ws, &["call.*"], None).await;
    assert_eq!(ws_recv(&mut ws).await["type"], "snapshot");
    let first = publish(&fx, fake("acme", "call.started", 1));
    let event = next_event(&mut ws).await;
    assert_eq!(event["data"]["call"]["caller"]["number"], "+393331234567");
    ws.close(None).await.unwrap();

    // Perde `PersonalData` fra le due connessioni.
    assign_roles(
        &fx.state.mongo,
        &fx.tenant.slug,
        &user,
        vec!["centralino".to_string()],
    )
    .await
    .unwrap();
    let missed = publish(&fx, fake("acme", "call.answered", 2));

    let mut ws = ws_open(addr, EVENTS, &[("cookie", &cookie)]).await.unwrap();
    let subscribed = subscribe_from(&mut ws, &["call.*"], Some(&first)).await;
    assert_eq!(subscribed["resumed"], true);
    let event = next_event(&mut ws).await;
    assert_eq!(event["id"], missed);
    assert_eq!(event["data"]["call"]["caller"]["number"], "+39333*****67");
}

// --------------------------------------------------------------- heartbeat

#[tokio::test]
async fn server_pings_and_idle_closes() {
    let fx = fixture().await;
    let (_, _, token) = app_with_token(&fx, "App", &[]).await;
    let addr = common::ws_server(fx.state.clone()).await;
    // Un client che non risponde: nessun frame per `idle`. I ping del server
    // qui sono rari, così il client non ha pong in sospeso da scrivere su un
    // socket già chiuso quando legge la chiusura.
    set_timings(
        &fx,
        ProtocolTimings {
            idle: Duration::from_millis(500),
            ..ProtocolTimings::default()
        },
    );
    let mut silent = open_bearer(addr, &token).await;
    let started = Instant::now();
    assert_eq!(
        close_within(&mut silent, WS_WAIT).await,
        (4408, "heartbeat_timeout".into())
    );
    assert!(started.elapsed() >= Duration::from_millis(400));

    // I ping arrivano; leggendoli il client risponde e la connessione resta
    // aperta ben oltre `idle`.
    set_timings(
        &fx,
        ProtocolTimings {
            ping: Duration::from_millis(100),
            idle: Duration::from_millis(500),
            ..ProtocolTimings::default()
        },
    );
    let mut ws = open_bearer(addr, &token).await;
    let started = Instant::now();
    let mut pings = 0;
    while started.elapsed() < Duration::from_millis(1200) {
        match tokio::time::timeout(WS_WAIT, ws.next()).await.unwrap() {
            Some(Ok(Message::Ping(_))) => pings += 1,
            other => panic!("atteso un ping, arrivato {other:?}"),
        }
    }
    assert!(pings >= 5, "ping: {pings}");
    barrier(&mut ws).await;
}

// ------------------------------------------------- credenziale che cambia

async fn tenant_admin(fx: &Fx) -> yggdrasil_server::services::actor::Actor {
    let admin = add_user(
        fx,
        &format!("ta-{}", uuid::Uuid::new_v4().simple()),
        &["tenant-admin"],
    )
    .await;
    actor(fx, &admin).await
}

#[tokio::test]
async fn revoked_token_closes_connection() {
    let fx = fixture().await;
    let (app_id, token_id, token) = app_with_token(&fx, "App", &[]).await;
    let addr = common::ws_server(fx.state.clone()).await;
    let mut ws = open_bearer(addr, &token).await;
    barrier(&mut ws).await;
    let admin = tenant_admin(&fx).await;
    let started = Instant::now();
    applications::revoke_token(&fx.state, &fx.tenant, &admin, &app_id, &token_id)
        .await
        .unwrap();
    assert_eq!(
        close_within(&mut ws, Duration::from_secs(1)).await,
        (4401, "token_revoked".into())
    );
    assert!(started.elapsed() < Duration::from_secs(1));
}

#[tokio::test]
async fn disabled_app_closes() {
    let fx = fixture().await;
    let (app_id, _, token) = app_with_token(&fx, "App", &[]).await;
    let addr = common::ws_server(fx.state.clone()).await;
    // Anche con la credenziale del primo messaggio.
    let mut ws = ws_open(addr, EVENTS, &[]).await.unwrap();
    ws_send(&mut ws, json!({"type": "auth", "token": token})).await;
    assert_eq!(ws_recv(&mut ws).await["type"], "authenticated");
    let admin = tenant_admin(&fx).await;
    applications::update_application(
        &fx.state,
        &fx.tenant,
        &admin,
        &app_id,
        ApplicationPatch {
            active: Some(false),
            ..ApplicationPatch::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(
        close_within(&mut ws, Duration::from_secs(1)).await,
        (4401, "application_disabled".into())
    );
}

#[tokio::test]
async fn deleted_app_closes() {
    let fx = fixture().await;
    let (app_id, _, token) = app_with_token(&fx, "App", &[]).await;
    let addr = common::ws_server(fx.state.clone()).await;
    let mut ws = open_bearer(addr, &token).await;
    barrier(&mut ws).await;
    let admin = tenant_admin(&fx).await;
    applications::delete_application(&fx.state, &fx.tenant, &admin, &app_id)
        .await
        .unwrap();
    assert_eq!(
        close_within(&mut ws, Duration::from_secs(1)).await,
        (4401, "unauthenticated".into())
    );
}

#[tokio::test]
async fn grants_change_stops_types() {
    let fx = fixture().await;
    let (app_id, _, token) = app_with_token(
        &fx,
        "App",
        &[
            (Module::ActiveCalls, Level::Elenco),
            (Module::Extensions, Level::Elenco),
        ],
    )
    .await;
    let addr = common::ws_server(fx.state.clone()).await;
    let mut ws = open_bearer(addr, &token).await;
    subscribe_from(&mut ws, &["*"], None).await;
    assert_eq!(ws_recv(&mut ws).await["type"], "snapshot");
    publish(&fx, fake("acme", "call.started", 1));
    assert_eq!(next_event(&mut ws).await["type"], "call.started");

    let admin = tenant_admin(&fx).await;
    applications::update_application(
        &fx.state,
        &fx.tenant,
        &admin,
        &app_id,
        ApplicationPatch {
            grants: Some(vec![GrantEntry {
                module: Module::Extensions,
                level: Level::Elenco,
            }]),
            ..ApplicationPatch::default()
        },
    )
    .await
    .unwrap();
    // L'avviso è già nella coda della connessione: dopo il `pong` la
    // rilettura è fatta.
    barrier(&mut ws).await;
    publish(&fx, fake("acme", "call.ended", 2));
    let state = publish(&fx, fake("acme", "extension.state", 3));
    assert_eq!(next_event(&mut ws).await["id"], state);
    ws_silent(&mut ws, QUIET).await;
    barrier(&mut ws).await;
}

#[tokio::test]
async fn expiry_closes_at_expires_at() {
    let fx = fixture().await;
    let (_, token_id, token) = app_with_token(&fx, "App", &[]).await;
    let expires = DateTime::from_millis(DateTime::now().timestamp_millis() + 800);
    fx.tenant
        .db
        .collection::<Document>(APP_TOKENS_COLLECTION)
        .update_one(
            doc! { "_id": &token_id },
            doc! { "$set": { "expires_at": expires } },
        )
        .await
        .unwrap();
    let addr = common::ws_server(fx.state.clone()).await;
    let mut ws = open_bearer(addr, &token).await;
    assert_eq!(
        close_within(&mut ws, Duration::from_secs(3)).await,
        (4401, "token_expired".into())
    );
    assert!(DateTime::now().timestamp_millis() >= expires.timestamp_millis());
}

#[tokio::test]
async fn session_logout_closes_on_recheck() {
    let fx = fixture().await;
    set_timings(
        &fx,
        ProtocolTimings {
            recheck: Duration::from_millis(200),
            ..ProtocolTimings::default()
        },
    );
    let user = add_user(&fx, "admin", &["tenant-admin"]).await;
    let cookie = cookie_of(&fx, &user).await;
    let addr = common::ws_server(fx.state.clone()).await;
    let mut ws = ws_open(addr, EVENTS, &[("cookie", &cookie)]).await.unwrap();
    // Le riletture con la sessione valida non chiudono.
    tokio::time::sleep(Duration::from_millis(500)).await;
    barrier(&mut ws).await;
    // Logout: la sessione sparisce.
    fx.tenant
        .db
        .collection::<Document>(TENANT_SESSIONS_COLLECTION)
        .delete_many(doc! {})
        .await
        .unwrap();
    assert_eq!(
        close_within(&mut ws, Duration::from_secs(2)).await,
        (4401, "unauthenticated".into())
    );
}

// ------------------------------------------------------- client e limiti

#[tokio::test]
async fn lagged_client_closed() {
    let fx = fixture().await;
    let (_, _, token) = app_with_token(&fx, "App", &[(Module::ActiveCalls, Level::Elenco)]).await;
    let addr = common::ws_server(fx.state.clone()).await;
    let mut ws = open_bearer(addr, &token).await;
    subscribe_from(&mut ws, &["call.*"], None).await;
    assert_eq!(ws_recv(&mut ws).await["type"], "snapshot");
    // Tutto senza cedere il controllo: la connessione non legge il bus
    // finché non sono pubblicati.
    for n in 0..(BROADCAST_CAPACITY + 100) as u32 {
        publish(&fx, fake("acme", "call.ringing", n));
    }
    assert_eq!(ws_close(&mut ws).await, (4410, "lagged".into()));
}

#[tokio::test]
async fn oversized_message_1009() {
    let fx = fixture().await;
    let (_, _, token) = app_with_token(&fx, "App", &[]).await;
    let addr = common::ws_server(fx.state.clone()).await;
    let big = json!({"type": "subscribe", "events": ["x".repeat(5000)]});
    // Con la credenziale e prima di `auth`.
    let mut ws = open_bearer(addr, &token).await;
    ws_send(&mut ws, big.clone()).await;
    assert_eq!(ws_close(&mut ws).await.0, 1009);
    let mut ws = ws_open(addr, EVENTS, &[]).await.unwrap();
    ws_send(&mut ws, big).await;
    assert_eq!(ws_close(&mut ws).await.0, 1009);
    // Al limite passa: 4096 byte.
    let mut ws = open_bearer(addr, &token).await;
    let pad = 4096 - json!({"type": "ping", "p": ""}).to_string().len();
    ws_send(&mut ws, json!({"type": "ping", "p": "x".repeat(pad)})).await;
    assert_eq!(ws_recv(&mut ws).await, json!({"type": "pong"}));
}

#[tokio::test]
async fn message_flood_4429() {
    let fx = fixture().await;
    let (_, _, token) = app_with_token(&fx, "App", &[]).await;
    let addr = common::ws_server(fx.state.clone()).await;
    let mut ws = open_bearer(addr, &token).await;
    for _ in 0..20 {
        barrier(&mut ws).await;
    }
    ws_send(&mut ws, json!({"type": "ping"})).await;
    assert_eq!(ws_close(&mut ws).await, (4429, "rate_limited".into()));
}

#[tokio::test]
async fn connection_limits() {
    let fx = fixture().await;
    let (_, _, token) = app_with_token(&fx, "App", &[]).await;
    let addr = common::ws_server(fx.state.clone()).await;
    let mut open = Vec::new();
    for _ in 0..10 {
        let mut ws = open_bearer(addr, &token).await;
        barrier(&mut ws).await;
        open.push(ws);
    }
    let rejected = ws_open(addr, EVENTS, &[("authorization", &auth_header(&token))])
        .await
        .unwrap_err();
    assert_eq!(rejected.status, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(rejected.body["error"]["code"], "too_many_connections");
    // Nel modo 3: chiusura dopo `auth`.
    let mut ws = ws_open(addr, EVENTS, &[]).await.unwrap();
    ws_send(&mut ws, json!({"type": "auth", "token": token})).await;
    assert_eq!(
        ws_close(&mut ws).await,
        (4429, "too_many_connections".into())
    );
    // Un posto liberato torna disponibile.
    let mut first = open.remove(0);
    first.close(None).await.unwrap();
    let mut reopened = None;
    for _ in 0..50 {
        if let Ok(ws) = ws_open(addr, EVENTS, &[("authorization", &auth_header(&token))]).await {
            reopened = Some(ws);
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    barrier(&mut reopened.expect("posto liberato")).await;
    // Un'altra credenziale dello stesso tenant non conta sul token.
    let (_, _, other) = app_with_token(&fx, "Altra", &[]).await;
    barrier(&mut open_bearer(addr, &other).await).await;
}

#[tokio::test]
async fn pending_limit_503() {
    let fx = fixture().await;
    let (_, _, token) = app_with_token(&fx, "App", &[]).await;
    let addr = common::ws_server(fx.state.clone()).await;
    let mut pending = Vec::new();
    for _ in 0..256 {
        pending.push(ws_open(addr, EVENTS, &[]).await.expect("in attesa"));
    }
    let rejected = ws_open(addr, EVENTS, &[]).await.unwrap_err();
    assert_eq!(rejected.status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(rejected.body["error"]["code"], "unavailable");
    // Con la credenziale nell'intestazione non è in attesa.
    barrier(&mut open_bearer(addr, &token).await).await;
    // Un `auth` libera il posto.
    let mut ws = pending.pop().unwrap();
    ws_send(&mut ws, json!({"type": "auth", "token": token})).await;
    assert_eq!(ws_recv(&mut ws).await["type"], "authenticated");
    let mut ws = ws_open(addr, EVENTS, &[]).await.expect("posto liberato");
    ws_send(&mut ws, json!({"type": "auth", "token": token})).await;
    assert_eq!(ws_recv(&mut ws).await["type"], "authenticated");
}

#[tokio::test]
async fn shutdown_closes_1001() {
    let fx = fixture().await;
    let (_, _, token) = app_with_token(&fx, "App", &[]).await;
    let addr = common::ws_server(fx.state.clone()).await;
    let mut ready = open_bearer(addr, &token).await;
    barrier(&mut ready).await;
    let mut pending = ws_open(addr, EVENTS, &[]).await.unwrap();
    fx.state.shutdown.cancel();
    assert_eq!(ws_close(&mut ready).await, (1001, "shutting_down".into()));
    assert_eq!(ws_close(&mut pending).await, (1001, "shutting_down".into()));
}

#[tokio::test]
async fn close_reasons_have_no_secrets() {
    let fx = fixture().await;
    let (app_id, token_id, token) = app_with_token(&fx, "App", &[]).await;
    let secret = token.rsplit('_').next().unwrap().to_string();
    let addr = common::ws_server(fx.state.clone()).await;
    let mut seen: Vec<String> = Vec::new();
    // Token sbagliato con lo stesso prefisso.
    let mut ws = ws_open(addr, EVENTS, &[]).await.unwrap();
    ws_send(
        &mut ws,
        json!({"type": "auth", "token": format!("{token}x")}),
    )
    .await;
    let (_, reason) = ws_close(&mut ws).await;
    seen.push(reason);
    // Messaggio non valido che contiene il token.
    let mut ws = open_bearer(addr, &token).await;
    ws_send(&mut ws, json!({"type": "subscribe", "events": [token]})).await;
    let (_, reason) = ws_close(&mut ws).await;
    seen.push(reason);
    // Revoca.
    let mut ws = open_bearer(addr, &token).await;
    let mut messages = Vec::new();
    ws_send(&mut ws, json!({"type": "ping"})).await;
    messages.push(ws_recv(&mut ws).await.to_string());
    let admin = tenant_admin(&fx).await;
    applications::revoke_token(&fx.state, &fx.tenant, &admin, &app_id, &token_id)
        .await
        .unwrap();
    let (_, reason) = ws_close(&mut ws).await;
    seen.push(reason);
    for text in seen.iter().chain(&messages) {
        assert!(!text.contains(&secret), "{text}");
        assert!(!text.contains(&token), "{text}");
    }
    assert_eq!(
        seen,
        ["unauthenticated", "invalid_message", "token_revoked"]
    );
}

// ------------------------------------------------------------ fix round 1

/// Un client che non legge mai (la finestra TCP va a zero): la scrittura
/// scade dopo `timings.write`, la connessione si abbandona e il suo posto
/// fra le connessioni della credenziale si libera. Gli eventi restano sotto
/// la capacità del canale: il posto non si libera per `lagged`.
#[tokio::test]
async fn stalled_writer_frees_slot() {
    let fx = fixture().await;
    set_timings(
        &fx,
        ProtocolTimings {
            write: Duration::from_millis(300),
            ..ProtocolTimings::default()
        },
    );
    let (_, _, token) = app_with_token(&fx, "App", &[(Module::ActiveCalls, Level::Elenco)]).await;
    let addr = common::ws_server(fx.state.clone()).await;
    let mut stalled = open_bearer(addr, &token).await;
    subscribe_from(&mut stalled, &["call.*"], None).await;
    assert_eq!(ws_recv(&mut stalled).await["type"], "snapshot");
    // Le altre nove non sottoscrivono: nessuna scrittura verso di loro.
    let mut others = Vec::new();
    for _ in 0..9 {
        let mut ws = open_bearer(addr, &token).await;
        barrier(&mut ws).await;
        others.push(ws);
    }
    let big = "x".repeat(32 * 1024);
    let mut published = 0;
    let mut reopened = None;
    while published < 3000 {
        for _ in 0..50 {
            let mut event = fake("acme", "call.ringing", published);
            event.full["pad"] = json!(big);
            event.masked["pad"] = json!(big);
            publish(&fx, event);
            published += 1;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
        if let Ok(ws) = ws_open(addr, EVENTS, &[("authorization", &auth_header(&token))]).await {
            reopened = Some(ws);
            break;
        }
    }
    let mut reopened = reopened.expect("posto liberato dalla scrittura scaduta");
    assert!((published as usize) < BROADCAST_CAPACITY);
    barrier(&mut reopened).await;
    drop(stalled);
}

/// I ping del protocollo del client contano nel limite di frequenza.
#[tokio::test]
async fn protocol_ping_flood_4429() {
    let fx = fixture().await;
    let (_, _, token) = app_with_token(&fx, "App", &[]).await;
    let addr = common::ws_server(fx.state.clone()).await;
    let mut ws = open_bearer(addr, &token).await;
    for _ in 0..21 {
        ws.send(Message::Ping(Default::default())).await.unwrap();
    }
    assert_eq!(ws_close(&mut ws).await, (4429, "rate_limited".into()));
}

/// `resume_after` su un secondo `subscribe` si ignora: niente ripresa,
/// risposta come senza ripresa.
#[tokio::test]
async fn resume_ignored_on_second_subscribe() {
    let fx = fixture().await;
    let (_, _, token) = app_with_token(
        &fx,
        "App",
        &[
            (Module::ActiveCalls, Level::Elenco),
            (Module::Extensions, Level::Elenco),
        ],
    )
    .await;
    let addr = common::ws_server(fx.state.clone()).await;
    let old = publish(&fx, fake("acme", "call.started", 1));
    publish(&fx, fake("acme", "extension.state", 2));
    let mut ws = open_bearer(addr, &token).await;
    subscribe_from(&mut ws, &["call.*"], None).await;
    assert_eq!(ws_recv(&mut ws).await["type"], "snapshot");
    let subscribed = subscribe_from(&mut ws, &["extension.state"], Some(&old)).await;
    assert_eq!(subscribed["resumed"], false);
    assert_eq!(ws_recv(&mut ws).await["type"], "snapshot");
    ws_silent(&mut ws, QUIET).await;
}

// ------------------------------------------- token personali (pezzo 10)

/// Ruolo per i test del WebSocket con un token personale: chiamate,
/// interni e token.
async fn ws_token_role(fx: &Fx, slug: &str, grants: &[(Module, Level)]) {
    add_role(fx, slug, 10, grants).await;
}

#[tokio::test]
async fn ws_personal_three_ways() {
    let fx = fixture().await;
    let (id, actor) = token_user(&fx, "mario").await;
    let token = personal_token(&fx, &actor, None, true).await;
    let addr = common::ws_server(fx.state.clone()).await;
    // Intestazione.
    let mut ws = open_bearer(addr, &token.value).await;
    subscribe_from(&mut ws, &["call.*"], None).await;
    assert_eq!(ws_recv(&mut ws).await["type"], "snapshot");
    let published = publish(&fx, fake("acme", "call.started", 1));
    assert_eq!(next_event(&mut ws).await["id"], published);
    // Primo messaggio `auth`.
    let mut ws = ws_open(addr, EVENTS, &[]).await.unwrap();
    ws_send(&mut ws, json!({"type": "auth", "token": token.value})).await;
    let authenticated = ws_recv(&mut ws).await;
    assert_eq!(authenticated["type"], "authenticated", "{authenticated}");
    let credential = &authenticated["credential"];
    assert_eq!(credential["kind"], "personal");
    assert_eq!(credential["user_id"], id.as_str());
    assert_eq!(credential["token"]["id"], token.token.id.as_str());
    assert_eq!(credential["me_access"], true);
    assert_eq!(credential["permissions"]["ActiveCalls"], "Elenco");
    assert!(!authenticated.to_string().contains(&token.value));
    barrier(&mut ws).await;
    // Mai la query.
    for query in ["token", "access_token"] {
        let mut ws = ws_open(addr, &format!("{EVENTS}?{query}={}", token.value), &[])
            .await
            .expect("apertura senza credenziale");
        ws_send(&mut ws, json!({"type": "subscribe", "events": ["*"]})).await;
        assert_eq!(ws_close(&mut ws).await, (4401, "unauthenticated".into()));
    }
}

#[tokio::test]
async fn ws_personal_closes_on_revoke_and_disable() {
    let fx = fixture().await;
    let (_, actor) = token_user(&fx, "mario").await;
    let token = personal_token(&fx, &actor, None, true).await;
    let addr = common::ws_server(fx.state.clone()).await;
    let mut ws = open_bearer(addr, &token.value).await;
    barrier(&mut ws).await;
    let started = Instant::now();
    personal_tokens::revoke_own(&fx.state, &fx.tenant, &actor, &token.token.id)
        .await
        .unwrap();
    assert_eq!(
        close_within(&mut ws, Duration::from_secs(1)).await,
        (4401, "token_revoked".into())
    );
    assert!(started.elapsed() < Duration::from_secs(1));

    // Utente disattivato, con il primo messaggio `auth`.
    let (id, owner) = token_user(&fx, "luigi").await;
    let token = personal_token(&fx, &owner, None, true).await;
    let mut ws = ws_open(addr, EVENTS, &[]).await.unwrap();
    ws_send(&mut ws, json!({"type": "auth", "token": token.value})).await;
    assert_eq!(ws_recv(&mut ws).await["type"], "authenticated");
    // Con i dati personali: l'utente ha `PersonalData: Lettura`.
    let admin = add_user(&fx, "admin", &["tenant-admin", "privacy-admin"]).await;
    let admin = crate::users_service::actor(&fx, &admin).await;
    users::update_user(
        &fx.state,
        &fx.tenant,
        &admin,
        &id,
        UserPatch {
            active: Some(false),
            ..UserPatch::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(
        close_within(&mut ws, Duration::from_secs(1)).await,
        (4401, "user_disabled".into())
    );
}

#[tokio::test]
async fn ws_personal_closes_at_expiry() {
    let fx = fixture().await;
    let (_, actor) = token_user(&fx, "mario").await;
    let token = personal_token(&fx, &actor, None, true).await;
    let expires = DateTime::from_millis(DateTime::now().timestamp_millis() + 800);
    fx.tenant
        .db
        .collection::<Document>(PERSONAL_TOKENS_COLLECTION)
        .update_one(
            doc! { "_id": &token.token.id },
            doc! { "$set": { "expires_at": expires } },
        )
        .await
        .unwrap();
    let addr = common::ws_server(fx.state.clone()).await;
    let mut ws = open_bearer(addr, &token.value).await;
    assert_eq!(
        close_within(&mut ws, Duration::from_secs(3)).await,
        (4401, "token_expired".into())
    );
    assert!(DateTime::now().timestamp_millis() >= expires.timestamp_millis());
}

/// Review Focus 3: ruolo tolto, ruolo modificato, `PersonalTokens` tolto a
/// connessione aperta. L'avviso basta (la rilettura periodica resta a 30
/// s): tipi ristretti subito, poi chiusura 4401 `token_not_allowed`.
#[tokio::test]
async fn ws_follows_role_changes_at_once() {
    let fx = fixture().await;
    ws_token_role(
        &fx,
        "ws-calls",
        &[
            (Module::PersonalTokens, Level::Scrittura),
            (Module::ActiveCalls, Level::Elenco),
        ],
    )
    .await;
    ws_token_role(
        &fx,
        "ws-ext",
        &[
            (Module::PersonalTokens, Level::Scrittura),
            (Module::Extensions, Level::Elenco),
        ],
    )
    .await;
    let user = add_user(&fx, "mario", &["ws-calls", "ws-ext"]).await;
    let token = personal_token(&fx, &actor(&fx, &user).await, None, true).await;
    let admin = tenant_admin(&fx).await;
    let addr = common::ws_server(fx.state.clone()).await;
    let mut ws = open_bearer(addr, &token.value).await;
    subscribe_from(&mut ws, &["*"], None).await;
    assert_eq!(ws_recv(&mut ws).await["type"], "snapshot");
    publish(&fx, fake("acme", "call.started", 1));
    assert_eq!(next_event(&mut ws).await["type"], "call.started");

    // Ruolo tolto: niente più chiamate, subito.
    users::set_user_roles(
        &fx.state,
        &fx.tenant,
        &admin,
        &user,
        vec!["ws-ext".to_string()],
    )
    .await
    .unwrap();
    // L'avviso è già nella coda della connessione: dopo il `pong` la
    // rilettura è fatta.
    barrier(&mut ws).await;
    publish(&fx, fake("acme", "call.ended", 2));
    let state = publish(&fx, fake("acme", "extension.state", 3));
    assert_eq!(next_event(&mut ws).await["id"], state);
    ws_silent(&mut ws, QUIET).await;

    // Ruolo modificato: le chiamate non tornano nella sottoscrizione (i tipi
    // tolti escono), ma `extension.state` resta.
    roles::update_role(
        &fx.state,
        &fx.tenant,
        &admin,
        "ws-ext",
        RolePatch {
            grants: Some(vec![
                GrantEntry {
                    module: Module::PersonalTokens,
                    level: Level::Scrittura,
                },
                GrantEntry {
                    module: Module::Extensions,
                    level: Level::Elenco,
                },
                GrantEntry {
                    module: Module::ActiveCalls,
                    level: Level::Elenco,
                },
            ]),
            ..RolePatch::default()
        },
    )
    .await
    .unwrap();
    barrier(&mut ws).await;
    let state = publish(&fx, fake("acme", "extension.state", 4));
    assert_eq!(next_event(&mut ws).await["id"], state);
    // Risottoscritte, ora le chiamate arrivano di nuovo.
    subscribe_from(&mut ws, &["call.*"], None).await;
    assert_eq!(ws_recv(&mut ws).await["type"], "snapshot");
    let call = publish(&fx, fake("acme", "call.started", 5));
    assert_eq!(next_event(&mut ws).await["id"], call);

    // `PersonalTokens` tolto: chiusura subito.
    let started = Instant::now();
    roles::update_role(
        &fx.state,
        &fx.tenant,
        &admin,
        "ws-ext",
        RolePatch {
            grants: Some(vec![GrantEntry {
                module: Module::Extensions,
                level: Level::Elenco,
            }]),
            ..RolePatch::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(
        close_within(&mut ws, Duration::from_secs(1)).await,
        (4401, "token_not_allowed".into())
    );
    assert!(started.elapsed() < Duration::from_secs(1));
}

#[tokio::test]
async fn ws_personal_connection_limit() {
    let fx = fixture().await;
    let (_, actor) = token_user(&fx, "mario").await;
    let token = personal_token(&fx, &actor, None, true).await;
    let addr = common::ws_server(fx.state.clone()).await;
    let mut open = Vec::new();
    for _ in 0..10 {
        let mut ws = open_bearer(addr, &token.value).await;
        barrier(&mut ws).await;
        open.push(ws);
    }
    let rejected = ws_open(
        addr,
        EVENTS,
        &[("authorization", &auth_header(&token.value))],
    )
    .await
    .unwrap_err();
    assert_eq!(rejected.status, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(rejected.body["error"]["code"], "too_many_connections");
    // Un altro token dello stesso utente ha i suoi posti.
    let other = personal_token(&fx, &actor, None, true).await;
    barrier(&mut open_bearer(addr, &other.value).await).await;
}
