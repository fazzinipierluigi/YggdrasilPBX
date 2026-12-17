//! WebSocket degli eventi della v1 (Fase 4, pezzo 3, Task 4; spec §10):
//! credenziale nei tre modi (Bearer, sessione con il controllo d'origine,
//! primo messaggio), sottoscrizione, istantanea, consegna filtrata per tenant
//! e tipo con la vista dei numeri della connessione, `ping`/`pong`, chiusure
//! e catalogo `GET /api/v1/events/types`. Gli eventi sono pubblicati a mano
//! sul bus dello stato. Server vero su `127.0.0.1:0` e client
//! `tokio-tungstenite`. Con MongoDB: sotto `flock`.

use crate::api_v1_bearer::{app_with_token, bearer, send};
use crate::api_v1_users::cookie_of;
use crate::common::{self, WsClient, ws_close, ws_open, ws_recv, ws_send, ws_silent};
use crate::users_service::{Fx, actor, add_role, add_user, fixture};

use axum::http::{Request, StatusCode, header};
use mongodb::bson::{DateTime, Document, doc};
use serde_json::{Value, json};
use std::net::SocketAddr;
use std::time::Duration;
use yggdrasil_acl::{Level, Module};
use yggdrasil_auth::app_token::APP_TOKENS_COLLECTION;
use yggdrasil_server::events::bus::{SnapshotChange, TenantEvent};
use yggdrasil_server::events::model::{ExtensionDevices, ExtensionStateData, ExtensionStatus};
use yggdrasil_server::events::ws::ProtocolTimings;
use yggdrasil_server::services::applications;

const EVENTS: &str = "/api/v1/events";
const CALL_TYPES: [&str; 7] = [
    "call.started",
    "call.ringing",
    "call.answered",
    "call.held",
    "call.resumed",
    "call.transferred",
    "call.ended",
];

/// Breve attesa per provare che un messaggio non arriva.
const QUIET: Duration = Duration::from_millis(300);

/// Eventi della sorgente `api` nel rilevatore.
fn api_events(fx: &Fx) -> usize {
    fx.state
        .security
        .recent_events()
        .iter()
        .filter(|row| row.source == "api")
        .count()
}

async fn wait_api_events(fx: &Fx, count: usize) {
    for _ in 0..200 {
        if api_events(fx) >= count {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("eventi api: {} invece di {count}", api_events(fx));
}

fn auth_header(token: &str) -> String {
    format!("Bearer {token}")
}

/// Connessione aperta con il Bearer nell'intestazione.
pub(crate) async fn open_bearer(addr: SocketAddr, token: &str) -> WsClient {
    ws_open(addr, EVENTS, &[("authorization", &auth_header(token))])
        .await
        .expect("apertura con il Bearer")
}

/// Evento finto di `tenant`: `data` con il numero in chiaro in `full`,
/// mascherato in `masked`.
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

/// `subscribe` e risposta `subscribed`, poi l'istantanea.
pub(crate) async fn subscribe(ws: &mut WsClient, events: &[&str]) -> (Value, Value) {
    ws_send(ws, json!({"type": "subscribe", "events": events})).await;
    let subscribed = ws_recv(ws).await;
    assert_eq!(subscribed["type"], "subscribed", "{subscribed}");
    let snapshot = ws_recv(ws).await;
    assert_eq!(snapshot["type"], "snapshot", "{snapshot}");
    (subscribed, snapshot)
}

/// Prossimo evento: la busta dentro `{"type": "event"}`.
pub(crate) async fn next_event(ws: &mut WsClient) -> Value {
    let message = ws_recv(ws).await;
    assert_eq!(message["type"], "event", "{message}");
    message["event"].clone()
}

fn short_auth(fx: &Fx) {
    fx.state
        .services
        .events()
        .set_protocol_timings(ProtocolTimings {
            auth: Duration::from_millis(300),
            ..ProtocolTimings::default()
        });
}

// ---------------------------------------------------------------- ingresso

#[tokio::test]
async fn bearer_header_upgrade_101() {
    let fx = fixture().await;
    let (_, _, token) = app_with_token(&fx, "App", &[]).await;
    let addr = common::ws_server(fx.state.clone()).await;
    let mut ws = open_bearer(addr, &token).await;
    ws_send(&mut ws, json!({"type": "ping"})).await;
    assert_eq!(ws_recv(&mut ws).await, json!({"type": "pong"}));
}

#[tokio::test]
async fn bearer_header_wrong_401_reported() {
    let fx = fixture().await;
    let addr = common::ws_server(fx.state.clone()).await;
    let rejected = ws_open(
        addr,
        EVENTS,
        &[(
            "authorization",
            "Bearer yggt_acme_0123456789abcdef_sbagliato",
        )],
    )
    .await
    .unwrap_err();
    assert_eq!(rejected.status, StatusCode::UNAUTHORIZED);
    assert_eq!(rejected.body["error"]["code"], "unauthenticated");
    assert!(
        rejected
            .headers
            .get(header::WWW_AUTHENTICATE)
            .and_then(|value| value.to_str().ok())
            .is_some_and(|value| value.starts_with("Bearer"))
    );
    wait_api_events(&fx, 1).await;
}

#[tokio::test]
async fn bearer_header_revoked_401_token_revoked() {
    let fx = fixture().await;
    let (app_id, token_id, token) = app_with_token(&fx, "App", &[]).await;
    let admin = add_user(&fx, "ta-revoca", &["tenant-admin"]).await;
    let admin = actor(&fx, &admin).await;
    applications::revoke_token(&fx.state, &fx.tenant, &admin, &app_id, &token_id)
        .await
        .unwrap();
    let addr = common::ws_server(fx.state.clone()).await;
    let rejected = ws_open(addr, EVENTS, &[("authorization", &auth_header(&token))])
        .await
        .unwrap_err();
    assert_eq!(rejected.status, StatusCode::UNAUTHORIZED);
    assert_eq!(rejected.body["error"]["code"], "token_revoked");
}

#[tokio::test]
async fn tenant_header_mismatch_403() {
    let fx = fixture().await;
    let (_, _, token) = app_with_token(&fx, "App", &[]).await;
    let addr = common::ws_server(fx.state.clone()).await;
    let rejected = ws_open(
        addr,
        EVENTS,
        &[
            ("authorization", &auth_header(&token)),
            ("yggdrasil-tenant", "altro"),
        ],
    )
    .await
    .unwrap_err();
    assert_eq!(rejected.status, StatusCode::FORBIDDEN);
    assert_eq!(rejected.body["error"]["code"], "tenant_mismatch");

    let user = add_user(&fx, "admin", &["tenant-admin"]).await;
    let cookie = cookie_of(&fx, &user).await;
    let rejected = ws_open(
        addr,
        EVENTS,
        &[("cookie", &cookie), ("yggdrasil-tenant", "altro")],
    )
    .await
    .unwrap_err();
    assert_eq!(rejected.status, StatusCode::FORBIDDEN);
    assert_eq!(rejected.body["error"]["code"], "tenant_mismatch");
}

#[tokio::test]
async fn cookie_same_origin_upgrade_101() {
    let fx = fixture().await;
    let user = add_user(&fx, "admin", &["tenant-admin"]).await;
    let cookie = cookie_of(&fx, &user).await;
    let addr = common::ws_server(fx.state.clone()).await;
    let origin = format!("http://{addr}");
    let mut ws = ws_open(
        addr,
        EVENTS,
        &[
            ("cookie", &cookie),
            ("origin", &origin),
            ("sec-fetch-site", "same-origin"),
        ],
    )
    .await
    .expect("apertura con la sessione della stessa origine");
    let (subscribed, _) = subscribe(&mut ws, &["extension.state"]).await;
    assert_eq!(subscribed["events"], json!(["extension.state"]));
}

#[tokio::test]
async fn cookie_cross_site_upgrade_403() {
    let fx = fixture().await;
    let user = add_user(&fx, "admin", &["tenant-admin"]).await;
    let cookie = cookie_of(&fx, &user).await;
    let addr = common::ws_server(fx.state.clone()).await;
    for headers in [
        vec![
            ("cookie", cookie.as_str()),
            ("origin", "https://evil.example"),
        ],
        vec![
            ("cookie", cookie.as_str()),
            ("sec-fetch-site", "cross-site"),
        ],
        vec![
            ("cookie", cookie.as_str()),
            ("origin", "https://evil.example"),
            ("sec-fetch-site", "cross-site"),
        ],
    ] {
        let rejected = ws_open(addr, EVENTS, &headers).await.unwrap_err();
        assert_eq!(rejected.status, StatusCode::FORBIDDEN, "{headers:?}");
        assert_eq!(rejected.body["error"]["code"], "forbidden", "{headers:?}");
    }
}

#[tokio::test]
async fn first_message_auth_ok() {
    let fx = fixture().await;
    let (app_id, token_id, token) =
        app_with_token(&fx, "Centralino", &[(Module::ActiveCalls, Level::Elenco)]).await;
    let addr = common::ws_server(fx.state.clone()).await;
    let mut ws = ws_open(addr, EVENTS, &[])
        .await
        .expect("apertura senza credenziale");
    ws_send(&mut ws, json!({"type": "auth", "token": token})).await;
    let message = ws_recv(&mut ws).await;
    assert_eq!(message["type"], "authenticated", "{message}");
    let credential = &message["credential"];
    assert_eq!(credential["kind"], "application");
    assert_eq!(credential["application"]["id"], app_id);
    assert_eq!(credential["token"]["id"], token_id);
    assert_eq!(credential["permissions"]["ActiveCalls"], "Elenco");
    let secret = token.rsplit('_').next().unwrap();
    assert!(!message.to_string().contains(secret), "{message}");
    // La connessione è autenticata: la sottoscrizione funziona.
    subscribe(&mut ws, &["call.*"]).await;
}

#[tokio::test]
async fn first_message_wrong_token_reported() {
    let fx = fixture().await;
    let addr = common::ws_server(fx.state.clone()).await;
    let mut ws = ws_open(addr, EVENTS, &[]).await.unwrap();
    ws_send(
        &mut ws,
        json!({"type": "auth", "token": "yggt_acme_0123456789abcdef_sbagliato"}),
    )
    .await;
    assert_eq!(ws_close(&mut ws).await, (4401, "unauthenticated".into()));
    wait_api_events(&fx, 1).await;
}

#[tokio::test]
async fn first_message_expired_4401_token_expired() {
    let fx = fixture().await;
    let (_, token_id, token) = app_with_token(&fx, "App", &[]).await;
    fx.tenant
        .db
        .collection::<Document>(APP_TOKENS_COLLECTION)
        .update_one(
            doc! { "_id": &token_id },
            doc! { "$set": { "expires_at": DateTime::from_millis(1) } },
        )
        .await
        .unwrap();
    let addr = common::ws_server(fx.state.clone()).await;
    let mut ws = ws_open(addr, EVENTS, &[]).await.unwrap();
    ws_send(&mut ws, json!({"type": "auth", "token": token})).await;
    assert_eq!(ws_close(&mut ws).await, (4401, "token_expired".into()));
    tokio::time::sleep(QUIET).await;
    assert_eq!(api_events(&fx), 0);
}

#[tokio::test]
async fn first_message_timeout_4408() {
    let fx = fixture().await;
    short_auth(&fx);
    let addr = common::ws_server(fx.state.clone()).await;
    let mut ws = ws_open(addr, EVENTS, &[]).await.unwrap();
    assert_eq!(ws_close(&mut ws).await, (4408, "auth_timeout".into()));
}

#[tokio::test]
async fn message_before_auth_4401() {
    let fx = fixture().await;
    let addr = common::ws_server(fx.state.clone()).await;
    for first in [
        json!({"type": "ping"}),
        json!({"type": "subscribe", "events": ["*"]}),
    ] {
        let mut ws = ws_open(addr, EVENTS, &[]).await.unwrap();
        ws_send(&mut ws, first).await;
        assert_eq!(ws_close(&mut ws).await, (4401, "unauthenticated".into()));
    }
}

#[tokio::test]
async fn token_in_query_ignored() {
    let fx = fixture().await;
    let (_, _, token) = app_with_token(&fx, "App", &[(Module::ActiveCalls, Level::Elenco)]).await;
    let addr = common::ws_server(fx.state.clone()).await;
    for query in ["token", "access_token"] {
        let mut ws = ws_open(addr, &format!("{EVENTS}?{query}={token}"), &[])
            .await
            .expect("apertura senza credenziale");
        ws_send(&mut ws, json!({"type": "subscribe", "events": ["*"]})).await;
        assert_eq!(ws_close(&mut ws).await, (4401, "unauthenticated".into()));
    }
}

#[tokio::test]
async fn second_auth_rejected_4400() {
    let fx = fixture().await;
    let (_, _, token) = app_with_token(&fx, "App", &[]).await;
    let addr = common::ws_server(fx.state.clone()).await;
    // Dopo un `auth` riuscito.
    let mut ws = ws_open(addr, EVENTS, &[]).await.unwrap();
    ws_send(&mut ws, json!({"type": "auth", "token": token})).await;
    assert_eq!(ws_recv(&mut ws).await["type"], "authenticated");
    ws_send(&mut ws, json!({"type": "auth", "token": token})).await;
    assert_eq!(ws_close(&mut ws).await, (4400, "invalid_message".into()));
    // Con la credenziale già nell'intestazione.
    let mut ws = open_bearer(addr, &token).await;
    ws_send(&mut ws, json!({"type": "auth", "token": token})).await;
    assert_eq!(ws_close(&mut ws).await, (4400, "invalid_message".into()));
}

#[tokio::test]
async fn types_route_200_401() {
    let fx = fixture().await;
    let (_, _, token) = app_with_token(&fx, "App", &[(Module::ActiveCalls, Level::Elenco)]).await;
    let reply = bearer(&fx, "GET", "/api/v1/events/types", &token, None).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let items = reply.body["items"].as_array().unwrap();
    let names: Vec<&str> = items.iter().map(|i| i["type"].as_str().unwrap()).collect();
    let mut expected = CALL_TYPES.to_vec();
    expected.push("extension.state");
    expected.push("presence.changed");
    assert_eq!(names, expected);
    for item in items {
        let name = item["type"].as_str().unwrap();
        let calls = name.starts_with("call.");
        assert_eq!(item["allowed"], calls, "{item}");
        assert_eq!(item["level"], "Elenco");
        let module = if calls {
            "ActiveCalls"
        } else if name == "presence.changed" {
            "Presence"
        } else {
            "Extensions"
        };
        assert_eq!(item["module"], module);
        assert!(!item["description"].as_str().unwrap().is_empty());
    }

    let reply = send(
        &fx,
        Request::builder()
            .uri("/api/v1/events/types")
            .body(axum::body::Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(reply.status, StatusCode::UNAUTHORIZED);
    assert_eq!(reply.code(), "unauthenticated");

    let reply = send(
        &fx,
        Request::builder()
            .uri("/api/v1/events/types")
            .header(header::AUTHORIZATION, auth_header(&token))
            .header("Yggdrasil-Tenant", "altro")
            .body(axum::body::Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN);
    assert_eq!(reply.code(), "tenant_mismatch");
}

// ------------------------------------------------ sottoscrizione e consegna

#[tokio::test]
async fn subscribe_star_lists_allowed_and_denied() {
    let fx = fixture().await;
    let (_, _, token) = app_with_token(&fx, "App", &[(Module::ActiveCalls, Level::Elenco)]).await;
    let addr = common::ws_server(fx.state.clone()).await;
    let mut ws = open_bearer(addr, &token).await;
    let (subscribed, snapshot) = subscribe(&mut ws, &["*"]).await;
    assert_eq!(
        subscribed,
        json!({
            "type": "subscribed",
            "events": CALL_TYPES,
            "denied": [
                {"type": "extension.state", "code": "forbidden"},
                {"type": "presence.changed", "code": "forbidden"},
            ],
            "resumed": false,
        })
    );
    assert_eq!(snapshot["extensions"], json!([]));
}

#[tokio::test]
async fn unknown_type_4400() {
    let fx = fixture().await;
    let (_, _, token) = app_with_token(&fx, "App", &[(Module::ActiveCalls, Level::Elenco)]).await;
    let addr = common::ws_server(fx.state.clone()).await;
    for bad in [
        json!({"type": "subscribe", "events": ["call.nope"]}),
        json!({"type": "subscribe", "events": ["presence.x"]}),
        json!({"type": "unsubscribe", "events": ["call"]}),
        json!({"type": "boh"}),
        json!({"events": ["*"]}),
    ] {
        let mut ws = open_bearer(addr, &token).await;
        ws_send(&mut ws, bad.clone()).await;
        assert_eq!(
            ws_close(&mut ws).await,
            (4400, "invalid_message".into()),
            "{bad}"
        );
    }
    let mut ws = open_bearer(addr, &token).await;
    use futures::SinkExt;
    ws.send(tokio_tungstenite::tungstenite::Message::text("non è JSON"))
        .await
        .unwrap();
    assert_eq!(ws_close(&mut ws).await, (4400, "invalid_message".into()));
}

#[tokio::test]
async fn snapshot_after_subscribe() {
    let fx = fixture().await;
    let bus = fx.state.services.events();
    bus.set_available(true);
    let open = |id: &str, full: Value, masked: Value| SnapshotChange::OpenCall {
        id: id.to_string(),
        full,
        masked,
    };
    bus.publish(TenantEvent {
        snapshot: open(
            "1.1",
            json!({"id": "1.1", "caller": {"number": "+393331234567"}}),
            json!({"id": "1.1", "caller": {"number": "+39333*****67"}}),
        ),
        ..fake("acme", "call.started", 1)
    });
    bus.publish(TenantEvent {
        snapshot: open("9.9", json!({"id": "9.9"}), json!({"id": "9.9"})),
        ..fake("acme-100", "call.started", 9)
    });
    let state = ExtensionStateData {
        extension: "101".to_string(),
        name: "Anna".to_string(),
        registered: true,
        devices: ExtensionDevices {
            phone: true,
            browser: false,
        },
        status: ExtensionStatus::Idle,
        ringing: false,
        dnd: false,
        desk: None,
    };
    bus.publish(TenantEvent {
        snapshot: SnapshotChange::Extension(state.clone()),
        ..fake("acme", "extension.state", 2)
    });
    // Gli eventi già nell'istantanea non arrivano.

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
    let mut ws = open_bearer(addr, &token).await;
    let (_, snapshot) = subscribe(&mut ws, &["*"]).await;
    assert_eq!(
        snapshot,
        json!({
            "type": "snapshot",
            "available": true,
            "calls": [{"id": "1.1", "caller": {"number": "+39333*****67"}}],
            "extensions": [serde_json::to_value(&state).unwrap()],
        })
    );
    ws_silent(&mut ws, QUIET).await;

    // Solo le chiamate: niente interni nell'istantanea.
    let mut ws = open_bearer(addr, &token).await;
    let (_, snapshot) = subscribe(&mut ws, &["call.*"]).await;
    assert_eq!(snapshot["calls"].as_array().unwrap().len(), 1);
    assert_eq!(snapshot["extensions"], json!([]));
    // Solo gli interni: niente chiamate.
    let mut ws = open_bearer(addr, &token).await;
    let (_, snapshot) = subscribe(&mut ws, &["extension.*"]).await;
    assert_eq!(snapshot["calls"], json!([]));
    assert_eq!(snapshot["extensions"].as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn only_subscribed_types_delivered() {
    let fx = fixture().await;
    let (_, _, token) = app_with_token(&fx, "App", &[(Module::ActiveCalls, Level::Elenco)]).await;
    let addr = common::ws_server(fx.state.clone()).await;
    let mut ws = open_bearer(addr, &token).await;
    // Prima di `subscribe` non arriva niente.
    publish(&fx, fake("acme", "call.ended", 0));
    ws_silent(&mut ws, QUIET).await;
    subscribe(&mut ws, &["call.ended"]).await;
    publish(&fx, fake("acme", "call.started", 1));
    publish(&fx, fake("acme", "call.ringing", 2));
    let id = publish(&fx, fake("acme", "call.ended", 3));
    let event = next_event(&mut ws).await;
    assert_eq!(event["id"], id);
    assert_eq!(event["type"], "call.ended");
    assert_eq!(event["tenant"], "acme");
    ws_silent(&mut ws, QUIET).await;
}

#[tokio::test]
async fn unsubscribe_stops_type() {
    let fx = fixture().await;
    let (_, _, token) = app_with_token(&fx, "App", &[(Module::ActiveCalls, Level::Elenco)]).await;
    let addr = common::ws_server(fx.state.clone()).await;
    let mut ws = open_bearer(addr, &token).await;
    subscribe(&mut ws, &["call.*"]).await;
    publish(&fx, fake("acme", "call.started", 1));
    assert_eq!(next_event(&mut ws).await["type"], "call.started");
    ws_send(
        &mut ws,
        json!({"type": "unsubscribe", "events": ["call.started"]}),
    )
    .await;
    // Il `ping` fa da barriera: l'`unsubscribe` è già applicato.
    ws_send(&mut ws, json!({"type": "ping"})).await;
    assert_eq!(ws_recv(&mut ws).await["type"], "pong");
    publish(&fx, fake("acme", "call.started", 2));
    publish(&fx, fake("acme", "call.ended", 3));
    assert_eq!(next_event(&mut ws).await["type"], "call.ended");
    ws_silent(&mut ws, QUIET).await;
}

#[tokio::test]
async fn other_tenant_events_never_delivered() {
    let fx = fixture().await;
    let (_, _, token) = app_with_token(&fx, "App", &[(Module::ActiveCalls, Level::Elenco)]).await;
    let addr = common::ws_server(fx.state.clone()).await;
    let mut ws = open_bearer(addr, &token).await;
    subscribe(&mut ws, &["*"]).await;
    for tenant in ["acme-100", "acm", "altro", "ACME", ""] {
        publish(&fx, fake(tenant, "call.started", 1));
    }
    let id = publish(&fx, fake("acme", "call.started", 2));
    let event = next_event(&mut ws).await;
    assert_eq!(event["id"], id);
    assert_eq!(event["tenant"], "acme");
    ws_silent(&mut ws, QUIET).await;
}

#[tokio::test]
async fn masked_for_app_full_for_privacy_session() {
    let fx = fixture().await;
    let (_, _, token) = app_with_token(&fx, "App", &[(Module::ActiveCalls, Level::Elenco)]).await;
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
    let user = add_user(&fx, "privacy", &["centralino-privacy"]).await;
    let cookie = cookie_of(&fx, &user).await;
    let addr = common::ws_server(fx.state.clone()).await;
    let mut app = open_bearer(addr, &token).await;
    let mut session = ws_open(addr, EVENTS, &[("cookie", &cookie)])
        .await
        .expect("apertura con la sessione");
    subscribe(&mut app, &["call.*"]).await;
    subscribe(&mut session, &["call.*"]).await;
    let id = publish(&fx, fake("acme", "call.started", 7));
    let masked = next_event(&mut app).await;
    let full = next_event(&mut session).await;
    assert_eq!(masked["id"], id);
    assert_eq!(full["id"], id);
    assert_eq!(masked["data"]["call"]["caller"]["number"], "+39333*****67");
    assert_eq!(full["data"]["call"]["caller"]["number"], "+393331234567");
    assert_eq!(masked["at"], full["at"]);
}

#[tokio::test]
async fn events_in_id_order() {
    let fx = fixture().await;
    let (_, _, token) = app_with_token(&fx, "App", &[(Module::ActiveCalls, Level::Elenco)]).await;
    let addr = common::ws_server(fx.state.clone()).await;
    let mut ws = open_bearer(addr, &token).await;
    subscribe(&mut ws, &["call.*"]).await;
    let ids: Vec<String> = (0..50)
        .map(|n| publish(&fx, fake("acme", CALL_TYPES[n % 7], n as u32)))
        .collect();
    for id in &ids {
        assert_eq!(&next_event(&mut ws).await["id"], id);
    }
    ws_silent(&mut ws, QUIET).await;
}

#[tokio::test]
async fn ping_pong() {
    let fx = fixture().await;
    let (_, _, token) = app_with_token(&fx, "App", &[]).await;
    let addr = common::ws_server(fx.state.clone()).await;
    let mut ws = ws_open(addr, EVENTS, &[]).await.unwrap();
    ws_send(&mut ws, json!({"type": "auth", "token": token})).await;
    assert_eq!(ws_recv(&mut ws).await["type"], "authenticated");
    for _ in 0..3 {
        ws_send(&mut ws, json!({"type": "ping"})).await;
        assert_eq!(ws_recv(&mut ws).await, json!({"type": "pong"}));
    }
}

#[test]
fn openapi_has_events_routes_and_schemas() {
    let document = serde_json::to_value(yggdrasil_server::api_v1::openapi()).unwrap();
    let open = &document["paths"]["/api/v1/events"]["get"];
    for status in ["101", "401", "403", "429", "503"] {
        assert!(open["responses"].get(status).is_some(), "manca {status}");
    }
    let types = &document["paths"]["/api/v1/events/types"]["get"];
    for status in ["200", "401", "403", "429"] {
        assert!(types["responses"].get(status).is_some(), "manca {status}");
    }
    let schemas = &document["components"]["schemas"];
    for name in [
        "EventEnvelope",
        "CallEventData",
        "CallEventView",
        "ExtensionStateData",
        "ClientMessage",
        "ServerMessage",
    ] {
        assert!(schemas.get(name).is_some(), "manca lo schema {name}");
    }
}

// ------------------------------------------------------------ fix round 1

/// Un secondo `subscribe` non fa perdere gli eventi già in coda dei tipi
/// sottoscritti prima (anche senza stato, come `call.ended`).
#[tokio::test]
async fn second_subscribe_keeps_queued_events() {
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
    let mut ws = open_bearer(addr, &token).await;
    subscribe(&mut ws, &["call.ended"]).await;
    let id = publish(&fx, fake("acme", "call.ended", 1));
    ws_send(
        &mut ws,
        json!({"type": "subscribe", "events": ["extension.state"]}),
    )
    .await;
    let mut kinds = Vec::new();
    let mut delivered = None;
    for _ in 0..3 {
        let message = ws_recv(&mut ws).await;
        if message["type"] == "event" {
            delivered = Some(message["event"]["id"].clone());
        }
        kinds.push(message["type"].as_str().unwrap().to_string());
    }
    assert_eq!(delivered, Some(json!(id)), "{kinds:?}");
    assert!(kinds.contains(&"subscribed".to_string()), "{kinds:?}");
    assert!(kinds.contains(&"snapshot".to_string()), "{kinds:?}");
    ws_silent(&mut ws, QUIET).await;
}

/// Il tenant atteso dell'apertura vale anche per il token del messaggio
/// `auth`.
#[tokio::test]
async fn auth_message_tenant_mismatch_4401() {
    let fx = fixture().await;
    let (_, _, token) = app_with_token(&fx, "App", &[]).await;
    let addr = common::ws_server(fx.state.clone()).await;
    let mut ws = ws_open(addr, EVENTS, &[("yggdrasil-tenant", "altro")])
        .await
        .expect("apertura senza credenziale");
    ws_send(&mut ws, json!({"type": "auth", "token": token})).await;
    assert_eq!(ws_close(&mut ws).await, (4401, "unauthenticated".into()));
    // Con il tenant giusto passa.
    let mut ws = ws_open(addr, EVENTS, &[("yggdrasil-tenant", "acme")])
        .await
        .unwrap();
    ws_send(&mut ws, json!({"type": "auth", "token": token})).await;
    assert_eq!(ws_recv(&mut ws).await["type"], "authenticated");
}

#[tokio::test]
async fn cookie_must_change_password_403() {
    let fx = fixture().await;
    let user = add_user(&fx, "limitato", &["tenant-admin"]).await;
    fx.tenant
        .db
        .collection::<Document>("users")
        .update_one(
            doc! { "_id": &user },
            doc! { "$set": { "must_change_password": true } },
        )
        .await
        .unwrap();
    let cookie = cookie_of(&fx, &user).await;
    let addr = common::ws_server(fx.state.clone()).await;
    let rejected = ws_open(addr, EVENTS, &[("cookie", &cookie)])
        .await
        .unwrap_err();
    assert_eq!(rejected.status, StatusCode::FORBIDDEN);
    assert_eq!(rejected.body["error"]["code"], "password_change_required");
}

#[tokio::test]
async fn auth_rate_limited_4429() {
    let fx = fixture().await;
    let (_, token_id, token) = app_with_token(&fx, "App", &[]).await;
    {
        let mut limits = fx.state.security.api_limits.lock().unwrap();
        // Svuotato «nel futuro»: fino a quell'istante il secchiello non si
        // ricarica (`saturating_duration_since`), anche su un runner lento
        // fra lo svuotamento e l'autenticazione.
        let now = std::time::Instant::now() + std::time::Duration::from_secs(60);
        let mut emptied = false;
        for _ in 0..1000 {
            if limits.check(&token_id, now).is_err() {
                emptied = true;
                break;
            }
        }
        assert!(emptied, "secchiello mai vuoto");
    }
    let addr = common::ws_server(fx.state.clone()).await;
    let mut ws = ws_open(addr, EVENTS, &[]).await.unwrap();
    ws_send(&mut ws, json!({"type": "auth", "token": token})).await;
    assert_eq!(ws_close(&mut ws).await, (4429, "rate_limited".into()));
}

#[tokio::test]
async fn get_without_upgrade_400_or_401() {
    let fx = fixture().await;
    let (_, _, token) = app_with_token(&fx, "App", &[]).await;
    let reply = bearer(&fx, "GET", EVENTS, &token, None).await;
    assert_eq!(reply.status, StatusCode::BAD_REQUEST, "{}", reply.body);
    assert_eq!(reply.code(), "validation");
    let reply = send(
        &fx,
        Request::builder()
            .uri(EVENTS)
            .body(axum::body::Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(reply.status, StatusCode::UNAUTHORIZED);
    assert_eq!(reply.code(), "unauthenticated");
}

#[tokio::test]
async fn binary_frame_before_and_after_auth() {
    use futures::SinkExt;
    use tokio_tungstenite::tungstenite::Message;
    let fx = fixture().await;
    let (_, _, token) = app_with_token(&fx, "App", &[]).await;
    let addr = common::ws_server(fx.state.clone()).await;
    let mut ws = ws_open(addr, EVENTS, &[]).await.unwrap();
    ws.send(Message::binary(b"{}".to_vec())).await.unwrap();
    assert_eq!(ws_close(&mut ws).await, (4401, "unauthenticated".into()));

    let mut ws = ws_open(addr, EVENTS, &[]).await.unwrap();
    ws_send(&mut ws, json!({"type": "auth", "token": token})).await;
    assert_eq!(ws_recv(&mut ws).await["type"], "authenticated");
    ws.send(Message::binary(b"{}".to_vec())).await.unwrap();
    assert_eq!(ws_close(&mut ws).await, (4400, "invalid_message".into()));
}

/// Spec 12 §13.9: `ExtensionStateData.devices` (oggetto `ExtensionDevices`
/// con `phone` e `browser`, sempre presente) nello schema OpenAPI.
#[test]
fn openapi_extension_state_devices() {
    let document = serde_json::to_value(yggdrasil_server::api_v1::openapi()).unwrap();
    let schemas = &document["components"]["schemas"];
    let state = &schemas["ExtensionStateData"];
    assert_eq!(
        state["properties"]["devices"]["$ref"], "#/components/schemas/ExtensionDevices",
        "{state}"
    );
    let required: Vec<&str> = state["required"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert!(required.contains(&"devices"), "{state}");
    assert!(required.contains(&"registered"), "{state}");
    let devices = &schemas["ExtensionDevices"];
    for field in ["phone", "browser"] {
        assert_eq!(devices["properties"][field]["type"], "boolean", "{devices}");
    }
    assert_eq!(
        devices["required"],
        json!(["phone", "browser"]),
        "{devices}"
    );
}
