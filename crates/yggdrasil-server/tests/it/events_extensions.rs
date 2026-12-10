//! Stato degli interni (`events::pipeline::run_extension_states`): endpoint
//! da una sorgente finta, canali da un `watch` scritto dal test, elenco degli
//! interni dal DB del tenant. MongoDB con testcontainers.

use crate::common;

use mongodb::bson::DateTime;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{broadcast, mpsc, watch};
use yggdrasil_ari::{ActiveCall, ActiveCalls, AriCallEvent, AriEndpoint, AriError, CallEvent};
use yggdrasil_db::{MongoContext, TenantDocument, TenantSlug, TenantStatus};
use yggdrasil_server::events::EventBus;
use yggdrasil_server::events::bus::PublishedEvent;
use yggdrasil_server::events::model::ExtensionStatus;
use yggdrasil_server::events::pipeline::{EndpointSource, run_extension_states};
use yggdrasil_telephony::extension::create_extension;

#[derive(Default)]
struct FakeEndpoints(Mutex<Vec<AriEndpoint>>);

impl FakeEndpoints {
    fn set(&self, list: &[(&str, &str)]) {
        *self.0.lock().unwrap() = list.iter().map(|(r, s)| ep(r, s)).collect();
    }
}

impl EndpointSource for FakeEndpoints {
    fn endpoints(&self) -> futures::future::BoxFuture<'_, Result<Vec<AriEndpoint>, AriError>> {
        let list = self.0.lock().unwrap().clone();
        Box::pin(async move { Ok(list) })
    }
}

fn ep(resource: &str, state: &str) -> AriEndpoint {
    AriEndpoint {
        technology: "PJSIP".to_string(),
        resource: resource.to_string(),
        state: Some(state.to_string()),
    }
}

fn calls(list: &[(&str, &str)]) -> ActiveCalls {
    ActiveCalls::Known(
        list.iter()
            .enumerate()
            .map(|(n, (endpoint, state))| ActiveCall {
                channel_id: format!("1.{n}"),
                name: format!("PJSIP/{endpoint}-0000000{n}"),
                endpoint: (*endpoint).to_string(),
                caller: "100".to_string(),
                connected: "101".to_string(),
                state: (*state).to_string(),
                since_unix: 0,
            })
            .collect(),
    )
}

async fn add_tenant(ctx: &MongoContext, slug: &str, extensions: &[(&str, &str)]) {
    ctx.control()
        .collection::<TenantDocument>("tenants")
        .insert_one(TenantDocument {
            slug: slug.to_string(),
            display_name: slug.to_string(),
            status: TenantStatus::Active,
            created_at: DateTime::now(),
        })
        .await
        .unwrap();
    let db = ctx.tenant(&TenantSlug::parse(slug).unwrap());
    for (number, name) in extensions {
        create_extension(&db, number, name, slug).await.unwrap();
    }
}

struct Harness {
    ctx: Arc<MongoContext>,
    bus: EventBus,
    rx: broadcast::Receiver<Arc<PublishedEvent>>,
    endpoints: Arc<FakeEndpoints>,
    calls: watch::Sender<ActiveCalls>,
    events: mpsc::UnboundedSender<CallEvent>,
    _mongo: common::TestMongo,
}

impl Harness {
    async fn start(endpoints: &[(&str, &str)]) -> Self {
        let mongo = common::start().await;
        let ctx = Arc::new(MongoContext::connect(&mongo.uri).await.unwrap());
        add_tenant(&ctx, "acme", &[("100", "Mario"), ("101", "Luisa")]).await;
        let bus = EventBus::default();
        let rx = bus.subscribe();
        let fake = Arc::new(FakeEndpoints::default());
        fake.set(endpoints);
        let (calls, calls_rx) = watch::channel(ActiveCalls::Unavailable);
        let (events, events_rx) = mpsc::unbounded_channel();
        tokio::spawn(run_extension_states(
            ctx.clone(),
            bus.clone(),
            fake.clone(),
            calls_rx,
            events_rx,
            std::future::pending::<()>(),
        ));
        Self {
            ctx,
            bus,
            rx,
            endpoints: fake,
            calls,
            events,
            _mongo: mongo,
        }
    }

    fn connect(&self) {
        self.events
            .send(CallEvent::Connected {
                channels: Vec::new(),
            })
            .unwrap();
    }

    fn endpoint(&self, resource: &str, state: &str) {
        self.events
            .send(CallEvent::Event {
                at_ms: 0,
                event: AriCallEvent::EndpointStateChange(ep(resource, state)),
            })
            .unwrap();
    }

    /// Prossimo evento pubblicato (al più 5 s): `data` della busta.
    async fn next(&mut self) -> Value {
        let event = tokio::time::timeout(Duration::from_secs(5), self.rx.recv())
            .await
            .expect("nessun evento in tempo")
            .unwrap();
        let envelope: Value = serde_json::from_str(&event.full).unwrap();
        assert_eq!(envelope["type"], "extension.state");
        assert_eq!(envelope["tenant"], "acme");
        assert_eq!(event.full, event.masked);
        envelope["data"].clone()
    }

    /// Nessun altro evento entro 300 ms.
    async fn none(&mut self) {
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(self.rx.try_recv().is_err(), "evento inatteso");
    }

    /// Aspetta (al più 10 s) che l'istantanea di `acme` abbia `count` interni.
    async fn wait_snapshot(&self, count: usize) {
        tokio::time::timeout(Duration::from_secs(10), async {
            while self.bus.snapshot("acme").extensions.len() != count {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("istantanea non pronta in tempo");
    }
}

fn state(extension: &str, name: &str, registered: bool, status: &str, ringing: bool) -> Value {
    json!({
        "extension": extension,
        "name": name,
        "registered": registered,
        "status": status,
        "ringing": ringing,
    })
}

#[tokio::test]
async fn registration_then_call_then_idle() {
    let mut h = Harness::start(&[("acme-100", "offline")]).await;
    h.connect();
    h.wait_snapshot(2).await;
    h.none().await;
    let snapshot = h.bus.snapshot("acme").extensions;
    assert_eq!(snapshot[0].status, ExtensionStatus::Offline);

    h.endpoint("acme-100", "online");
    assert_eq!(h.next().await, state("100", "Mario", true, "idle", false));
    h.calls.send_replace(calls(&[("acme-100", "Ringing")]));
    assert_eq!(h.next().await, state("100", "Mario", true, "ringing", true));
    h.calls.send_replace(calls(&[("acme-100", "Up")]));
    assert_eq!(h.next().await, state("100", "Mario", true, "busy", false));
    h.calls.send_replace(calls(&[]));
    assert_eq!(h.next().await, state("100", "Mario", true, "idle", false));
    h.none().await;
}

#[tokio::test]
async fn new_extension_seen_after_reload() {
    let mut h = Harness::start(&[]).await;
    h.connect();
    h.wait_snapshot(2).await;
    let db = h.ctx.tenant(&TenantSlug::parse("acme").unwrap());
    create_extension(&db, "102", "Carla", "acme").await.unwrap();
    h.endpoint("acme-102", "online");
    assert_eq!(h.next().await, state("102", "Carla", true, "idle", false));
    h.wait_snapshot(3).await;
}

#[tokio::test]
async fn snapshot_has_current_states() {
    let h = Harness::start(&[("acme-100", "online")]).await;
    h.calls.send_replace(calls(&[("acme-101", "Up")]));
    h.connect();
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let snapshot = h.bus.snapshot("acme").extensions;
            if snapshot.len() == 2 && snapshot[1].status == ExtensionStatus::Busy {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("istantanea non aggiornata in tempo");
    let snapshot: Vec<Value> = h
        .bus
        .snapshot("acme")
        .extensions
        .iter()
        .map(|s| serde_json::to_value(s).unwrap())
        .collect();
    assert_eq!(
        snapshot,
        [
            state("100", "Mario", true, "idle", false),
            state("101", "Luisa", false, "busy", false)
        ]
    );
}

#[tokio::test]
async fn reconnect_emits_only_differences() {
    let mut h = Harness::start(&[("acme-100", "online"), ("acme-101", "online")]).await;
    h.calls.send_replace(calls(&[]));
    h.connect();
    let mut first = vec![h.next().await, h.next().await];
    first.sort_by_key(|v| v["extension"].as_str().unwrap().to_string());
    assert_eq!(
        first,
        [
            state("100", "Mario", true, "idle", false),
            state("101", "Luisa", true, "idle", false)
        ]
    );
    h.none().await;

    h.events.send(CallEvent::Disconnected).unwrap();
    h.calls.send_replace(ActiveCalls::Unavailable);
    h.endpoints
        .set(&[("acme-100", "online"), ("acme-101", "offline")]);
    h.none().await;
    h.connect();
    h.calls.send_replace(calls(&[]));
    assert_eq!(
        h.next().await,
        state("101", "Luisa", false, "offline", false)
    );
    h.none().await;
}

/// Le gambe `Local` delle chiamate in Stasis (Fase 4, pezzo 4) fra i canali
/// attivi non cambiano lo stato degli interni: solo i canali dei telefoni.
#[tokio::test]
async fn local_legs_ignored() {
    let mut h = Harness::start(&[("acme-100", "online"), ("acme-101", "online")]).await;
    h.calls.send_replace(calls(&[]));
    h.connect();
    let mut first = vec![h.next().await, h.next().await];
    first.sort_by_key(|v| v["extension"].as_str().unwrap().to_string());
    assert_eq!(
        first,
        [
            state("100", "Mario", true, "idle", false),
            state("101", "Luisa", true, "idle", false)
        ]
    );
    let leg = |n: u8, state: &str| ActiveCall {
        channel_id: format!("ygg-leg-1796835110.0{}", if n == 2 { "-2" } else { "" }),
        name: format!("Local/1796835110.0@tenant-acme-sys_dleg-00000000;{n}"),
        endpoint: "1796835110.0@tenant-acme-sys_dleg".to_string(),
        caller: "100".to_string(),
        connected: "101".to_string(),
        state: state.to_string(),
        since_unix: 0,
    };
    h.calls
        .send_replace(ActiveCalls::Known(vec![leg(1, "Ringing"), leg(2, "Up")]));
    h.none().await;
    h.calls
        .send_replace(ActiveCalls::Known(vec![leg(1, "Up"), leg(2, "Up")]));
    h.none().await;
    // Il telefono chiamato cambia lo stato come sempre.
    let mut with_phone = match calls(&[("acme-101", "Up")]) {
        ActiveCalls::Known(list) => list,
        ActiveCalls::Unavailable => unreachable!(),
    };
    with_phone.extend([leg(1, "Up"), leg(2, "Up")]);
    h.calls.send_replace(ActiveCalls::Known(with_phone));
    assert_eq!(h.next().await, state("101", "Luisa", true, "busy", false));
    h.calls.send_replace(calls(&[]));
    assert_eq!(h.next().await, state("101", "Luisa", true, "idle", false));
    h.none().await;
}

/// Le gambe `Local` del click-to-call e dei comandi (Fase 4, pezzo 5) fra
/// i canali attivi non cambiano lo stato degli interni, nemmeno quella che
/// ha come exten il numero di un interno: solo i canali dei telefoni.
#[tokio::test]
async fn c2c_and_cmd_legs_ignored() {
    let mut h = Harness::start(&[("acme-100", "online"), ("acme-101", "online")]).await;
    h.calls.send_replace(calls(&[]));
    h.connect();
    let mut first = vec![h.next().await, h.next().await];
    first.sort_by_key(|v| v["extension"].as_str().unwrap().to_string());
    assert_eq!(
        first,
        [
            state("100", "Mario", true, "idle", false),
            state("101", "Luisa", true, "idle", false)
        ]
    );
    let leg = |id: &str, exten: &str, app: &str, n: u8, state: &str| ActiveCall {
        channel_id: format!("{id}{}", if n == 2 { "-2" } else { "" }),
        name: format!("Local/{exten}@tenant-acme-{app}-00000000;{n}"),
        endpoint: format!("{exten}@tenant-acme-{app}"),
        caller: "100".to_string(),
        connected: "101".to_string(),
        state: state.to_string(),
        since_unix: 0,
    };
    let legs = |state: &str| {
        vec![
            leg("ygg-c2c-0123456789abcdef", "100", "sys_c2cring", 1, state),
            leg("ygg-c2c-0123456789abcdef", "100", "sys_c2cring", 2, "Up"),
            leg(
                "ygg-leg-ygg-c2c-0123456789abcdef",
                "101",
                "sys_cmdas_100",
                1,
                state,
            ),
            leg(
                "ygg-leg-ygg-c2c-0123456789abcdef",
                "101",
                "sys_cmdas_100",
                2,
                "Up",
            ),
            leg("ygg-cns-1796835110.0-1", "101", "sys_cmdtr_100", 1, state),
            leg("ygg-cns-1796835110.0-1", "101", "sys_cmdtr_100", 2, "Up"),
        ]
    };
    h.calls.send_replace(ActiveCalls::Known(legs("Ringing")));
    h.none().await;
    h.calls.send_replace(ActiveCalls::Known(legs("Up")));
    h.none().await;
    // Il telefono di `A` cambia lo stato come sempre.
    let mut with_phone = match calls(&[("acme-100", "Up")]) {
        ActiveCalls::Known(list) => list,
        ActiveCalls::Unavailable => unreachable!(),
    };
    with_phone.extend(legs("Up"));
    h.calls.send_replace(ActiveCalls::Known(with_phone));
    assert_eq!(h.next().await, state("100", "Mario", true, "busy", false));
    h.calls.send_replace(calls(&[]));
    assert_eq!(h.next().await, state("100", "Mario", true, "idle", false));
    h.none().await;
}
