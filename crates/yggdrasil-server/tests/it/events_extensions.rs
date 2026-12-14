//! Stato degli interni (`events::pipeline::run_extension_states`): endpoint
//! da una sorgente finta, canali da un `watch` scritto dal test, elenco degli
//! interni dal DB del tenant. MongoDB di test (pool o container). Dal pezzo 6 della
//! Fase 4: non disturbare (copia in MongoDB e `presence.changed` sul bus) e
//! postazioni occupate (specchio `Extension::occupant` ed eventi
//! `YggHotDesk`).

use crate::common;

use mongodb::bson::DateTime;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{broadcast, mpsc, watch};
use yggdrasil_ari::{ActiveCall, ActiveCalls, AriCallEvent, AriEndpoint, AriError, CallEvent};
use yggdrasil_db::{MongoContext, TenantDocument, TenantSlug, TenantStatus};
use yggdrasil_server::events::EventBus;
use yggdrasil_server::events::bus::PublishedEvent;
use yggdrasil_server::events::model::ExtensionStatus;
use yggdrasil_server::events::pipeline::{EndpointSource, run_extension_states};
use yggdrasil_server::events::presence::announce;
use yggdrasil_server::services::presence::{PresenceChange, PresenceShared};
use yggdrasil_telephony::extension::{
    EXTENSIONS_COLLECTION, create_extension, set_extension_options,
};
use yggdrasil_telephony::presence::{self as store, PresenceSource, PresenceStatus};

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
        Self::start_with(endpoints, ActiveCalls::Unavailable, false, &[]).await
    }

    /// Come [`Harness::start`], con i canali attivi iniziali, la postazione
    /// 190 con 102 seduto (se `desk`) e la copia del non disturbare accesa
    /// per gli interni `dnd`. Tutto è già in MongoDB quando il tracciatore
    /// parte: la sua prima rilettura è immediata, e una preparazione fatta
    /// dopo la leggerebbe a metà.
    async fn start_with(
        endpoints: &[(&str, &str)],
        active: ActiveCalls,
        desk: bool,
        dnd: &[&str],
    ) -> Self {
        let mongo = common::start().await;
        let ctx = Arc::new(MongoContext::connect(&mongo.uri).await.unwrap());
        add_tenant(&ctx, "acme", &[("100", "Mario"), ("101", "Luisa")]).await;
        let db = ctx.tenant(&TenantSlug::parse("acme").unwrap());
        if desk {
            add_desk_with_102(&db).await;
        }
        for extension in dnd {
            store::set_dnd_copy(&db, extension, true, PresenceSource::Phone, DateTime::now())
                .await
                .unwrap();
        }
        let bus = EventBus::default();
        let rx = bus.subscribe();
        let fake = Arc::new(FakeEndpoints::default());
        fake.set(endpoints);
        let (calls, calls_rx) = watch::channel(active);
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

    /// Prossimo `extension.state` pubblicato (al più 5 s): `data` della
    /// busta. I `presence.changed` pubblicati dal test si saltano.
    async fn next(&mut self) -> Value {
        let envelope = loop {
            let event = tokio::time::timeout(Duration::from_secs(5), self.rx.recv())
                .await
                .expect("nessun evento in tempo")
                .unwrap();
            if event.kind != "presence.changed" {
                break event;
            }
        };
        let event = envelope;
        let envelope: Value = serde_json::from_str(&event.full).unwrap();
        assert_eq!(envelope["type"], "extension.state");
        assert_eq!(envelope["tenant"], "acme");
        assert_eq!(event.full, event.masked);
        envelope["data"].clone()
    }

    /// Nessun altro `extension.state` entro 300 ms.
    async fn none(&mut self) {
        tokio::time::sleep(Duration::from_millis(300)).await;
        while let Ok(event) = self.rx.try_recv() {
            assert_eq!(event.kind, "presence.changed", "evento inatteso");
        }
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
        "devices": {"phone": registered, "browser": false},
        "status": status,
        "ringing": ringing,
        "dnd": false,
        "desk": null,
    })
}

/// Come [`state`], con il non disturbare e la postazione.
fn state_full(
    extension: &str,
    name: &str,
    (registered, status, ringing): (bool, &str, bool),
    dnd: bool,
    desk: Option<&str>,
) -> Value {
    let mut value = state(extension, name, registered, status, ringing);
    value["dnd"] = json!(dnd);
    value["desk"] = json!(desk);
    value
}

/// Interno 102 (Carla) e postazione 190 (Sala) con 102 seduto, nello
/// specchio in MongoDB.
async fn add_desk_with_102(db: &mongodb::Database) {
    create_extension(db, "102", "Carla", "acme").await.unwrap();
    create_extension(db, "190", "Sala", "acme").await.unwrap();
    set_extension_options(db, "190", None, 1, None, true)
        .await
        .unwrap();
    db.collection::<mongodb::bson::Document>(EXTENSIONS_COLLECTION)
        .update_one(
            mongodb::bson::doc! { "_id": "190" },
            mongodb::bson::doc! { "$set": { "occupant": "102" } },
        )
        .await
        .unwrap();
}

impl Harness {
    fn db(&self) -> mongodb::Database {
        self.ctx.tenant(&TenantSlug::parse("acme").unwrap())
    }

    /// `UserEvent(YggHotDesk,…)` dal telefono della postazione.
    fn hotdesk(&self, action: &str, desk: &str, user: &str) {
        let channel: yggdrasil_ari::AriChannel = serde_json::from_value(json!({
            "id": "1700000000.1",
            "name": format!("PJSIP/acme-{desk}-00000001"),
            "state": "Up",
        }))
        .unwrap();
        let userevent = BTreeMap::from([
            ("action".to_string(), action.to_string()),
            ("desk".to_string(), desk.to_string()),
            ("user".to_string(), user.to_string()),
        ]);
        self.events
            .send(CallEvent::Event {
                at_ms: 1,
                event: AriCallEvent::ChannelUserevent {
                    channel,
                    eventname: "YggHotDesk".to_string(),
                    userevent,
                },
            })
            .unwrap();
    }

    /// Lo stato di `extension` nell'istantanea di `acme`.
    fn snapshot_of(&self, extension: &str) -> Option<Value> {
        self.bus
            .snapshot("acme")
            .extensions
            .iter()
            .find(|s| s.extension == extension)
            .map(|s| serde_json::to_value(s).unwrap())
    }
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

// ------------------------------------------- Fase 4, pezzo 6: dnd e desk

/// `dnd` e `desk` nella forma; `dnd` letto dalla copia in MongoDB al
/// caricamento e aggiornato da `presence.changed`: un evento al cambio.
#[tokio::test]
async fn extension_state_dnd_and_desk() {
    let mut h = Harness::start_with(&[("acme-100", "online")], calls(&[]), true, &["101"]).await;
    h.connect();
    // 100 registrato; 101 in non disturbare; 102 seduto alla 190. La
    // postazione non ha uno stato suo.
    let mut first = Vec::new();
    for _ in 0..3 {
        first.push(h.next().await);
    }
    first.sort_by_key(|v| v["extension"].as_str().unwrap().to_string());
    assert_eq!(
        first,
        [
            state("100", "Mario", true, "idle", false),
            state_full("101", "Luisa", (false, "offline", false), true, None),
            state_full(
                "102",
                "Carla",
                (false, "offline", false),
                false,
                Some("190")
            ),
        ]
    );
    h.wait_snapshot(3).await;
    assert!(h.snapshot_of("190").is_none());
    h.none().await;

    // Il non disturbare di 100 cambia: un `extension.state` con `dnd`.
    let presence = PresenceShared::default();
    let change = |dnd: bool| PresenceChange {
        tenant: "acme".to_string(),
        extension: "100".to_string(),
        name: "Mario".to_string(),
        dnd,
        status: PresenceStatus::Available,
        changed: vec!["dnd"],
        source: PresenceSource::Api,
    };
    announce(&h.bus, &presence, "acme", &change(true));
    assert_eq!(
        h.next().await,
        state_full("100", "Mario", (true, "idle", false), true, None)
    );
    h.none().await;
    // Solo lo stato manuale: nessun `extension.state`.
    announce(
        &h.bus,
        &presence,
        "acme",
        &PresenceChange {
            status: PresenceStatus::Meeting,
            changed: vec!["status"],
            ..change(true)
        },
    );
    h.none().await;
    announce(&h.bus, &presence, "acme", &change(false));
    assert_eq!(h.next().await, state("100", "Mario", true, "idle", false));
    assert_eq!(
        h.snapshot_of("100").unwrap(),
        state("100", "Mario", true, "idle", false)
    );
}

/// I canali della postazione contano per chi ci siede.
#[tokio::test]
async fn desk_activity_counts_for_occupant() {
    let mut h = Harness::start_with(&[], calls(&[]), true, &[]).await;
    h.connect();
    assert_eq!(
        h.next().await,
        state_full(
            "102",
            "Carla",
            (false, "offline", false),
            false,
            Some("190")
        )
    );
    h.wait_snapshot(3).await;
    h.calls.send_replace(calls(&[("acme-190", "Ringing")]));
    assert_eq!(
        h.next().await,
        state_full("102", "Carla", (false, "ringing", true), false, Some("190"))
    );
    h.calls.send_replace(calls(&[("acme-190", "Up")]));
    assert_eq!(
        h.next().await,
        state_full("102", "Carla", (false, "busy", false), false, Some("190"))
    );
    // Il canale del telefono di 102 conta come sempre, insieme.
    h.calls
        .send_replace(calls(&[("acme-190", "Up"), ("acme-102", "Ringing")]));
    assert_eq!(
        h.next().await,
        state_full("102", "Carla", (false, "busy", true), false, Some("190"))
    );
    h.none().await;
}

/// La registrazione della postazione conta per chi ci siede.
#[tokio::test]
async fn desk_registered_counts_for_occupant() {
    let mut h = Harness::start_with(&[("acme-190", "online")], calls(&[]), true, &[]).await;
    h.connect();
    assert_eq!(
        h.next().await,
        state_full("102", "Carla", (true, "idle", false), false, Some("190"))
    );
    h.wait_snapshot(3).await;
    h.none().await;
    // La postazione si scollega: 102 non è più registrato.
    h.endpoint("acme-190", "offline");
    assert_eq!(
        h.next().await,
        state_full(
            "102",
            "Carla",
            (false, "offline", false),
            false,
            Some("190")
        )
    );
    // Il telefono di 102 si registra: registrato di nuovo.
    h.endpoint("acme-102", "online");
    assert_eq!(
        h.next().await,
        state_full("102", "Carla", (true, "idle", false), false, Some("190"))
    );
    h.none().await;
}

/// Dopo l'uscita dalla postazione (`YggHotDesk` dal telefono) `desk` torna
/// `null` e conta solo l'endpoint di 102; un nuovo accesso la riporta.
#[tokio::test]
async fn desk_release_restores() {
    let mut h = Harness::start_with(
        &[("acme-190", "online")],
        calls(&[("acme-190", "Ringing")]),
        true,
        &[],
    )
    .await;
    h.connect();
    assert_eq!(
        h.next().await,
        state_full("102", "Carla", (true, "ringing", true), false, Some("190"))
    );
    h.wait_snapshot(3).await;
    h.none().await;

    // Un evento di un altro occupante non libera la postazione.
    h.hotdesk("logout", "190", "100");
    h.none().await;

    h.hotdesk("logout", "190", "102");
    assert_eq!(
        h.next().await,
        state("102", "Carla", false, "offline", false)
    );
    assert_eq!(
        h.snapshot_of("102").unwrap(),
        state("102", "Carla", false, "offline", false)
    );
    h.none().await;

    // Un nuovo accesso (di 101) porta a 101 la postazione.
    h.hotdesk("login", "190", "101");
    assert_eq!(
        h.next().await,
        state_full("101", "Luisa", (true, "ringing", true), false, Some("190"))
    );
    h.none().await;
}

/// Una scrittura in MongoDB senza evento (restore del backup, interno
/// ricreato) si riallinea nell'istantanea della presenza alla rilettura
/// seguente; un `presence.changed` arrivato prima della rilettura resta
/// finché MongoDB non dice altro.
#[tokio::test]
async fn presence_snapshot_realigned_after_silent_write() {
    let mut h = Harness::start_with(&[], calls(&[]), false, &["101"]).await;
    let presence_of = |h: &Harness, extension: &str| {
        h.bus
            .snapshot("acme")
            .presence
            .into_iter()
            .find(|p| p.extension == extension)
            .map(|p| (p.dnd, p.status))
    };
    h.connect();
    assert_eq!(
        h.next().await,
        state_full("101", "Luisa", (false, "offline", false), true, None)
    );
    h.wait_snapshot(2).await;
    tokio::time::timeout(Duration::from_secs(10), async {
        while presence_of(&h, "100").is_none() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("presenza seminata in tempo");
    assert_eq!(
        presence_of(&h, "101"),
        Some((true, PresenceStatus::Available))
    );

    // Il servizio scrive e annuncia: l'evento entra nell'istantanea.
    let db = h.db();
    store::set_status(&db, "100", PresenceStatus::Meeting, DateTime::now())
        .await
        .unwrap();
    announce(
        &h.bus,
        &PresenceShared::default(),
        "acme",
        &PresenceChange {
            tenant: "acme".to_string(),
            extension: "100".to_string(),
            name: "Mario".to_string(),
            dnd: false,
            status: PresenceStatus::Meeting,
            changed: vec!["status"],
            source: PresenceSource::Api,
        },
    );
    assert_eq!(
        presence_of(&h, "100"),
        Some((false, PresenceStatus::Meeting))
    );

    // MongoDB cambia senza evento: la rilettura seguente riallinea.
    store::set_status(&db, "100", PresenceStatus::Away, DateTime::now())
        .await
        .unwrap();
    store::set_dnd_copy(&db, "101", false, PresenceSource::Sync, DateTime::now())
        .await
        .unwrap();
    h.connect();
    tokio::time::timeout(Duration::from_secs(10), async {
        while presence_of(&h, "100") != Some((false, PresenceStatus::Away))
            || presence_of(&h, "101") != Some((false, PresenceStatus::Available))
        {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("istantanea della presenza riallineata in tempo");
    // Anche il `dnd` di `extension.state` segue la copia.
    assert_eq!(
        h.next().await,
        state("101", "Luisa", false, "offline", false)
    );
    h.none().await;
}

// ------------------------------------------------------- telefono nel browser

/// Come [`state`], con i due dispositivi (spec 12 §13.9).
fn state_devices(
    extension: &str,
    name: &str,
    (phone, browser): (bool, bool),
    status: &str,
) -> Value {
    let mut value = state(extension, name, phone || browser, status, false);
    value["devices"] = json!({"phone": phone, "browser": browser});
    value
}

/// Nel tracciatore vero (`ExtensionStates`) il browser di un interno noto
/// non fa rileggere l'elenco degli interni; quello di un interno sconosciuto
/// sì, come il suo telefono.
#[tokio::test]
async fn browser_endpoint_no_reload_in_pipeline() {
    let mut h = Harness::start(&[]).await;
    h.connect();
    h.wait_snapshot(2).await;
    h.none().await;
    // Un interno scritto senza evento: lo porta solo una rilettura.
    create_extension(&h.db(), "102", "Carla", "acme")
        .await
        .unwrap();
    h.endpoint("acme-100.web", "online");
    assert_eq!(
        h.next().await,
        state_devices("100", "Mario", (false, true), "idle")
    );
    h.endpoint("acme-100.web", "offline");
    assert_eq!(
        h.next().await,
        state_devices("100", "Mario", (false, false), "offline")
    );
    h.none().await;
    assert_eq!(h.bus.snapshot("acme").extensions.len(), 2);
    // Il browser di 102, sconosciuto: si rilegge e 102 arriva già online.
    h.endpoint("acme-102.web", "online");
    assert_eq!(
        h.next().await,
        state_devices("102", "Carla", (false, true), "idle")
    );
    h.wait_snapshot(3).await;
}

/// `extension.state` con `devices` e `registered = phone || browser` sul
/// WebSocket della v1: nell'istantanea e negli eventi.
#[tokio::test]
async fn browser_state_over_ws() {
    use crate::api_v1_bearer::app_with_token;
    use crate::api_v1_events::{next_event, open_bearer, subscribe};
    use yggdrasil_acl::{Level, Module};

    let fx = crate::users_service::fixture().await;
    create_extension(&fx.tenant.db, "166", "Mario", "acme")
        .await
        .unwrap();
    let bus = fx.state.services.events();
    let fake = Arc::new(FakeEndpoints::default());
    fake.set(&[("acme-166.web", "online")]);
    let (_calls, calls_rx) = watch::channel(ActiveCalls::Unavailable);
    let (events, events_rx) = mpsc::unbounded_channel();
    tokio::spawn(run_extension_states(
        fx.state.mongo.clone(),
        bus.clone(),
        fake,
        calls_rx,
        events_rx,
        std::future::pending::<()>(),
    ));
    events
        .send(CallEvent::Connected {
            channels: Vec::new(),
        })
        .unwrap();
    tokio::time::timeout(Duration::from_secs(10), async {
        while !bus
            .snapshot("acme")
            .extensions
            .iter()
            .any(|s| s.extension == "166" && s.registered)
        {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("istantanea non pronta in tempo");

    let (_, _, token) = app_with_token(&fx, "App", &[(Module::Extensions, Level::Elenco)]).await;
    let addr = common::ws_server(fx.state.clone()).await;
    let mut ws = open_bearer(addr, &token).await;
    let (_, snapshot) = subscribe(&mut ws, &["extension.state"]).await;
    assert_eq!(
        snapshot["extensions"],
        json!([state_devices("166", "Mario", (false, true), "idle")])
    );

    // Si registra anche il telefono: tutti e due.
    events
        .send(CallEvent::Event {
            at_ms: 0,
            event: AriCallEvent::EndpointStateChange(ep("acme-166", "online")),
        })
        .unwrap();
    let event = next_event(&mut ws).await;
    assert_eq!(event["type"], "extension.state");
    assert_eq!(
        event["data"],
        state_devices("166", "Mario", (true, true), "idle")
    );
    // Il browser si scollega: resta il telefono, sempre registrato.
    events
        .send(CallEvent::Event {
            at_ms: 0,
            event: AriCallEvent::EndpointStateChange(ep("acme-166.web", "offline")),
        })
        .unwrap();
    let event = next_event(&mut ws).await;
    assert_eq!(
        event["data"],
        state_devices("166", "Mario", (true, false), "idle")
    );
}
