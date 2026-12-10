//! Evento `presence.changed` (spec della Fase 4, pezzo 6, §10.1 e §10.3):
//! catalogo, forma di `data`, istantanea della presenza solo con
//! `Presence: Elenco`, nessuna consegna a un altro tenant, nessun evento
//! senza un cambio. Gli annunci passano da `events::presence::announce`
//! (come li fa il servizio della presenza); il WebSocket è quello vero della
//! v1 su `127.0.0.1:0`. Con MongoDB: sotto `flock`.

use crate::api_v1_bearer::app_with_token;
use crate::common::{self, WsClient, ws_open, ws_recv, ws_send, ws_silent};
use crate::users_service::{Fx, fixture};

use serde_json::{Value, json};
use std::net::SocketAddr;
use std::time::Duration;
use yggdrasil_acl::{Level, Module};
use yggdrasil_server::events::catalog;
use yggdrasil_server::events::presence::announce;
use yggdrasil_server::services::presence::{self, PresenceChange, PresenceScope};
use yggdrasil_telephony::extension as domain;
use yggdrasil_telephony::presence::{PresenceSource, PresenceStatus};

/// Breve attesa per provare che un messaggio non arriva.
const QUIET: Duration = Duration::from_millis(300);

fn change(tenant: &str, extension: &str, dnd: bool, changed: &[&'static str]) -> PresenceChange {
    PresenceChange {
        tenant: tenant.to_string(),
        extension: extension.to_string(),
        name: "Mario Rossi".to_string(),
        dnd,
        status: PresenceStatus::Meeting,
        changed: changed.to_vec(),
        source: PresenceSource::Phone,
    }
}

fn announce_on(fx: &Fx, tenant: &str, change: &PresenceChange) {
    announce(
        fx.state.services.events(),
        &fx.state.hotdesk.presence,
        tenant,
        change,
    );
}

async fn open_bearer(addr: SocketAddr, token: &str) -> WsClient {
    ws_open(
        addr,
        "/api/v1/events",
        &[("authorization", &format!("Bearer {token}"))],
    )
    .await
    .expect("apertura con il Bearer")
}

/// `subscribe`, poi le risposte `subscribed` e `snapshot`.
async fn subscribe(ws: &mut WsClient, events: &[&str]) -> (Value, Value) {
    ws_send(ws, json!({"type": "subscribe", "events": events})).await;
    let subscribed = ws_recv(ws).await;
    assert_eq!(subscribed["type"], "subscribed", "{subscribed}");
    let snapshot = ws_recv(ws).await;
    assert_eq!(snapshot["type"], "snapshot", "{snapshot}");
    (subscribed, snapshot)
}

async fn next_event(ws: &mut WsClient) -> Value {
    let message = ws_recv(ws).await;
    assert_eq!(message["type"], "event", "{message}");
    message["event"].clone()
}

#[test]
fn presence_changed_catalog() {
    let t = catalog::find("presence.changed").expect("presence.changed nel catalogo");
    assert_eq!(t.module, Module::Presence);
    assert_eq!(t.level, Level::Elenco);
    assert_eq!(
        t.description,
        "Cambia il non disturbare o lo stato manuale di un interno."
    );
    assert_eq!(catalog::CATALOG.len(), 9);
    assert_eq!(catalog::CATALOG[8].name, "presence.changed");
    let group: Vec<&str> = catalog::expand("presence.*")
        .expect("presence.* si sottoscrive")
        .iter()
        .map(|t| t.name)
        .collect();
    assert_eq!(group, ["presence.changed"]);
    assert_eq!(catalog::expand("*").unwrap().len(), 9);
    for bad in ["presence.x", "presence", "presence.changed.x"] {
        assert!(catalog::expand(bad).is_none(), "{bad}");
    }
}

#[tokio::test]
async fn presence_changed_shape() {
    let fx = fixture().await;
    let mut rx = fx.state.services.events().subscribe();
    let mut observer = fx.state.hotdesk.presence.observe();
    let both = change("acme", "166", true, &["dnd", "status"]);
    announce_on(&fx, "acme", &both);
    let event = rx.try_recv().expect("presence.changed pubblicato");
    assert_eq!(event.kind, "presence.changed");
    assert_eq!(event.tenant, "acme");
    // Una vista sola: nessun numero esterno.
    assert_eq!(event.full, event.masked);
    let envelope: Value = serde_json::from_str(&event.full).unwrap();
    assert_eq!(envelope["type"], "presence.changed");
    assert_eq!(envelope["tenant"], "acme");
    assert_eq!(
        envelope["data"],
        json!({
            "extension": "166",
            "name": "Mario Rossi",
            "dnd": true,
            "status": "meeting",
            "changed": ["dnd", "status"],
            "source": "phone",
        })
    );
    // L'osservatore del servizio riceve ancora il cambio.
    assert_eq!(observer.try_recv().unwrap(), both);
    assert!(rx.try_recv().is_err());

    for (source, name) in [
        (PresenceSource::Api, "api"),
        (PresenceSource::Panel, "panel"),
        (PresenceSource::Tui, "tui"),
        (PresenceSource::Sync, "sync"),
    ] {
        announce_on(
            &fx,
            "acme",
            &PresenceChange {
                source,
                ..change("acme", "166", false, &["status"])
            },
        );
        let envelope: Value = serde_json::from_str(&rx.try_recv().unwrap().full).unwrap();
        assert_eq!(envelope["data"]["source"], name);
        assert_eq!(envelope["data"]["changed"], json!(["status"]));
        assert_eq!(envelope["data"]["dnd"], false);
    }
}

#[tokio::test]
async fn presence_snapshot_only_with_permission() {
    let fx = fixture().await;
    announce_on(&fx, "acme", &change("acme", "166", true, &["dnd"]));
    announce_on(&fx, "acme", &change("acme", "167", false, &["status"]));
    announce_on(&fx, "acme-100", &change("acme-100", "168", true, &["dnd"]));
    let addr = common::ws_server(fx.state.clone()).await;

    let (_, _, reader) = app_with_token(&fx, "Lettore", &[(Module::Presence, Level::Elenco)]).await;
    let mut ws = open_bearer(addr, &reader).await;
    let (subscribed, snapshot) = subscribe(&mut ws, &["presence.*"]).await;
    assert_eq!(subscribed["events"], json!(["presence.changed"]));
    assert_eq!(subscribed["denied"], json!([]));
    assert_eq!(
        snapshot["presence"],
        json!([
            {"extension": "166", "name": "Mario Rossi", "dnd": true, "status": "meeting"},
            {"extension": "167", "name": "Mario Rossi", "dnd": false, "status": "meeting"},
        ])
    );
    assert_eq!(snapshot["extensions"], json!([]));
    ws_silent(&mut ws, QUIET).await;

    // Senza `Presence: Elenco`: tipo negato e nessuna presenza.
    let (_, _, other) = app_with_token(
        &fx,
        "Interni",
        &[
            (Module::Extensions, Level::Elenco),
            (Module::ActiveCalls, Level::Elenco),
        ],
    )
    .await;
    let mut ws = open_bearer(addr, &other).await;
    let (subscribed, snapshot) = subscribe(&mut ws, &["*"]).await;
    assert_eq!(
        subscribed["denied"],
        json!([{"type": "presence.changed", "code": "forbidden"}])
    );
    assert!(snapshot.get("presence").is_none(), "{snapshot}");
    announce_on(&fx, "acme", &change("acme", "166", false, &["dnd"]));
    ws_silent(&mut ws, QUIET).await;

    // Con il permesso ma senza sottoscrivere `presence.changed`: nemmeno.
    let (_, _, both) = app_with_token(
        &fx,
        "Tutto",
        &[
            (Module::Extensions, Level::Elenco),
            (Module::Presence, Level::Elenco),
        ],
    )
    .await;
    let mut ws = open_bearer(addr, &both).await;
    let (_, snapshot) = subscribe(&mut ws, &["extension.*"]).await;
    assert!(snapshot.get("presence").is_none(), "{snapshot}");
}

#[tokio::test]
async fn other_tenant_never_receives() {
    let fx = fixture().await;
    let (_, _, token) = app_with_token(&fx, "Lettore", &[(Module::Presence, Level::Elenco)]).await;
    let addr = common::ws_server(fx.state.clone()).await;
    let mut ws = open_bearer(addr, &token).await;
    let (_, snapshot) = subscribe(&mut ws, &["presence.*"]).await;
    assert_eq!(snapshot["presence"], json!([]));
    for tenant in ["acme-100", "acm", "altro", "ACME"] {
        announce_on(&fx, tenant, &change(tenant, "166", true, &["dnd"]));
    }
    ws_silent(&mut ws, QUIET).await;
    announce_on(&fx, "acme", &change("acme", "166", true, &["dnd"]));
    let event = next_event(&mut ws).await;
    assert_eq!(event["type"], "presence.changed");
    assert_eq!(event["tenant"], "acme");
    assert_eq!(event["data"]["extension"], "166");
    ws_silent(&mut ws, QUIET).await;
    // Né nell'istantanea di un altro tenant.
    let mut ws = open_bearer(addr, &token).await;
    let (_, snapshot) = subscribe(&mut ws, &["presence.*"]).await;
    let extensions: Vec<&str> = snapshot["presence"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["extension"].as_str().unwrap())
        .collect();
    assert_eq!(extensions, ["166"]);
}

/// Lo stesso stato manuale due volte: un solo `presence.changed`.
#[tokio::test]
async fn no_event_without_change() {
    let fx = fixture().await;
    domain::create_extension(&fx.tenant.db, "166", "Mario Rossi", "acme")
        .await
        .unwrap();
    let mut rx = fx.state.services.events().subscribe();
    for _ in 0..2 {
        presence::set_status(
            &fx.state,
            &fx.tenant,
            "user-1",
            &PresenceScope::All,
            "166",
            PresenceStatus::Away,
            PresenceSource::Panel,
        )
        .await
        .unwrap();
    }
    let event = rx.try_recv().expect("un presence.changed");
    assert_eq!(event.kind, "presence.changed");
    let envelope: Value = serde_json::from_str(&event.full).unwrap();
    assert_eq!(
        envelope["data"],
        json!({
            "extension": "166",
            "name": "Mario Rossi",
            "dnd": false,
            "status": "away",
            "changed": ["status"],
            "source": "panel",
        })
    );
    assert!(rx.try_recv().is_err(), "un secondo evento senza cambio");
}
