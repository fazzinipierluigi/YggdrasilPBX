//! Runtime del parcheggio nell'applicazione `yggdrasil-services` (Fase 2,
//! pezzo 4, Task 7): dispatcher, sessioni di parcheggio, consultazione,
//! ripresa, timeout e riconciliazione dopo la riconnessione di ARI. Asterisk
//! è un finto in memoria dietro `ServicesAri`; MongoDB è reale. Il dialplan
//! che segue le uscite (`timeout`, `return`, `fallback`) è provato nei test
//! di `yggdrasil-telephony` (`call_services_dialplan.rs`).

mod common;

use mongodb::Database;
use mongodb::bson::{DateTime, doc};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::mpsc::UnboundedSender;
use yggdrasil_ari::{
    AppOriginate, AriBridge, AriChannel, AriError, CallerId, DialplanCep, StasisEvent,
    StasisMessage,
};
use yggdrasil_db::{TenantDocument, TenantSlug, TenantStatus, apply_pending};
use yggdrasil_server::call_services::{ServicesAri, ServicesContext, run_services};
use yggdrasil_server::sound_recorder::AriFuture;
use yggdrasil_telephony::TELEPHONY_MIGRATIONS;
use yggdrasil_telephony::extension::{create_extension, delete_extension};
use yggdrasil_telephony::parking::{
    PARKING_LOTS_COLLECTION, ParkState, ParkedCall, ParkingLot, claim_slot, create_lot, list_parked,
};
use yggdrasil_telephony::route::{Destination, DestinationKind};

const CALLER: &str = "3331112222";
const FALLBACK: &str = "tenant-acme-park_auto,fallback,1";
const TIMEOUT_EXIT: &str = "tenant-acme-park_auto,timeout,1";

/// Asterisk finto: registra le azioni, tiene variabili, canali e bridge.
#[derive(Default)]
struct FakeAri {
    actions: Mutex<Vec<String>>,
    vars: Mutex<HashMap<(String, String), String>>,
    channels: Mutex<Vec<AriChannel>>,
    bridges: Mutex<Vec<AriBridge>>,
    /// Stati scritti, per device, in ordine.
    devices: Mutex<HashMap<String, Vec<String>>>,
    /// Metodi che falliscono, con quante volte ancora.
    failing: Mutex<HashMap<&'static str, usize>>,
    /// Ritardo di ogni `add_to_bridge`.
    add_delay: Mutex<Duration>,
    /// Ritardo di ogni `GET /bridges`.
    bridges_delay: Mutex<Duration>,
}

impl FakeAri {
    fn log(&self, action: String) {
        self.actions.lock().unwrap().push(action);
    }

    fn actions(&self) -> Vec<String> {
        self.actions.lock().unwrap().clone()
    }

    fn has(&self, action: &str) -> bool {
        self.actions().iter().any(|a| a == action)
    }

    fn count(&self, prefix: &str) -> usize {
        self.actions()
            .iter()
            .filter(|a| a.starts_with(prefix))
            .count()
    }

    fn set_var(&self, channel: &str, name: &str, value: &str) {
        self.vars
            .lock()
            .unwrap()
            .insert((channel.to_string(), name.to_string()), value.to_string());
    }

    fn device(&self, slug: &str, slot: u32) -> Vec<String> {
        self.devices
            .lock()
            .unwrap()
            .get(&format!("Custom:ygg-{slug}-park-{slot}"))
            .cloned()
            .unwrap_or_default()
    }

    fn add_channel(&self, channel: AriChannel) {
        self.channels.lock().unwrap().push(channel);
    }

    /// `method` fallisce le prossime `times` volte.
    fn fail(&self, method: &'static str, times: usize) {
        self.failing.lock().unwrap().insert(method, times);
    }

    /// Esito di `method`: un errore se deve fallire.
    fn outcome(&self, method: &'static str) -> Result<(), AriError> {
        let mut failing = self.failing.lock().unwrap();
        match failing.get_mut(method) {
            Some(left) if *left > 0 => {
                *left -= 1;
                Err(AriError::UnexpectedStatus(500))
            }
            _ => Ok(()),
        }
    }

    fn result<'a>(&self, method: &'static str) -> AriFuture<'a, ()> {
        let outcome = self.outcome(method);
        Box::pin(async move { outcome })
    }
}

fn ok<'a>() -> AriFuture<'a, ()> {
    Box::pin(async { Ok(()) })
}

impl ServicesAri for FakeAri {
    fn answer<'a>(&'a self, channel: &'a str) -> AriFuture<'a, ()> {
        self.log(format!("answer {channel}"));
        ok()
    }

    fn hangup<'a>(&'a self, channel: &'a str) -> AriFuture<'a, ()> {
        self.log(format!("hangup {channel}"));
        ok()
    }

    fn play<'a>(&'a self, channel: &'a str, id: &'a str, media: &'a [String]) -> AriFuture<'a, ()> {
        self.log(format!("play {channel} {id} {}", media.join(",")));
        ok()
    }

    fn start_moh<'a>(&'a self, channel: &'a str, class: Option<&'a str>) -> AriFuture<'a, ()> {
        self.log(format!("moh {channel} {}", class.unwrap_or("-")));
        ok()
    }

    fn stop_moh<'a>(&'a self, channel: &'a str) -> AriFuture<'a, ()> {
        self.log(format!("unmoh {channel}"));
        ok()
    }

    fn create_bridge<'a>(&'a self, id: &'a str, kind: &'a str) -> AriFuture<'a, ()> {
        self.log(format!("bridge {id} {kind}"));
        if let Err(error) = self.outcome("create_bridge") {
            return Box::pin(async move { Err(error) });
        }
        self.bridges.lock().unwrap().push(AriBridge {
            id: id.to_string(),
            channels: Vec::new(),
        });
        ok()
    }

    fn destroy_bridge<'a>(&'a self, id: &'a str) -> AriFuture<'a, ()> {
        self.log(format!("destroy {id}"));
        self.bridges
            .lock()
            .unwrap()
            .retain(|bridge| bridge.id != id);
        ok()
    }

    fn add_to_bridge<'a>(
        &'a self,
        bridge: &'a str,
        channel: &'a str,
        _role: Option<&'a str>,
        mute: bool,
    ) -> AriFuture<'a, ()> {
        self.log(format!(
            "add {bridge} {channel}{}",
            if mute { " mute" } else { "" }
        ));
        if let Some(found) = self
            .bridges
            .lock()
            .unwrap()
            .iter_mut()
            .find(|found| found.id == bridge)
        {
            found.channels.push(channel.to_string());
        }
        let delay = *self.add_delay.lock().unwrap();
        let outcome = self.outcome("add_to_bridge");
        Box::pin(async move {
            tokio::time::sleep(delay).await;
            outcome
        })
    }

    fn continue_in_dialplan<'a>(
        &'a self,
        channel: &'a str,
        context: &'a str,
        extension: &'a str,
        priority: u32,
    ) -> AriFuture<'a, ()> {
        self.log(format!(
            "continue {channel} {context},{extension},{priority}"
        ));
        self.result("continue_in_dialplan")
    }

    fn get_variable<'a>(
        &'a self,
        channel: &'a str,
        name: &'a str,
    ) -> AriFuture<'a, Option<String>> {
        let value = self
            .vars
            .lock()
            .unwrap()
            .get(&(channel.to_string(), name.to_string()))
            .cloned();
        Box::pin(async move { Ok(value) })
    }

    fn set_variable<'a>(
        &'a self,
        channel: &'a str,
        name: &'a str,
        value: &'a str,
    ) -> AriFuture<'a, ()> {
        self.log(format!("setvar {channel} {name}={value}"));
        self.set_var(channel, name, value);
        ok()
    }

    fn set_device_state<'a>(&'a self, device: &'a str, state: &'a str) -> AriFuture<'a, ()> {
        self.devices
            .lock()
            .unwrap()
            .entry(device.to_string())
            .or_default()
            .push(state.to_string());
        ok()
    }

    fn channels(&self) -> AriFuture<'_, Vec<AriChannel>> {
        let channels = self.channels.lock().unwrap().clone();
        let outcome = self.outcome("channels");
        Box::pin(async move { outcome.map(|()| channels) })
    }

    fn bridges(&self) -> AriFuture<'_, Vec<AriBridge>> {
        let bridges = self.bridges.lock().unwrap().clone();
        let delay = *self.bridges_delay.lock().unwrap();
        Box::pin(async move {
            tokio::time::sleep(delay).await;
            Ok(bridges)
        })
    }

    fn originate_to_app<'a>(&'a self, request: &'a AppOriginate) -> AriFuture<'a, String> {
        self.log(format!("originate {}", request.endpoint));
        Box::pin(async { Ok("orig-1".to_string()) })
    }
}

/// Canale vivo per `GET /channels`; `app_data` è quello di `Stasis()`.
fn live(id: &str, app_data: &str) -> AriChannel {
    AriChannel {
        id: id.to_string(),
        name: format!("PJSIP/acme-prov-{id}"),
        state: "Up".to_string(),
        caller: CallerId::default(),
        connected: CallerId::default(),
        dialplan: Some(DialplanCep {
            context: "tenant-acme-park_auto".to_string(),
            exten: "park".to_string(),
            priority: 9,
            app_name: if app_data.is_empty() { "" } else { "Stasis" }.to_string(),
            app_data: app_data.to_string(),
        }),
        creationtime: String::new(),
        channelvars: Default::default(),
    }
}

struct Harness {
    _mongo: common::TestMongo,
    mongo: Arc<yggdrasil_db::MongoContext>,
    ari: Arc<FakeAri>,
    events: UnboundedSender<StasisMessage>,
    acme: Database,
}

async fn add_tenant(mongo: &yggdrasil_db::MongoContext, slug: &str) -> Database {
    mongo
        .control()
        .collection::<TenantDocument>("tenants")
        .insert_one(TenantDocument {
            slug: slug.to_string(),
            display_name: slug.to_string(),
            status: TenantStatus::Active,
            created_at: DateTime::now(),
        })
        .await
        .unwrap();
    let db = mongo.tenant(&TenantSlug::parse(slug).unwrap());
    apply_pending(&db, &TELEPHONY_MIGRATIONS).await.unwrap();
    for number in ["100", "101", "102"] {
        create_extension(&db, number, "Interno", slug)
            .await
            .unwrap();
    }
    let mut lot = ParkingLot::new(
        "auto",
        "700",
        701,
        3,
        Destination::new(DestinationKind::Extension, "100"),
    );
    lot.music_class = Some("attesa".to_string());
    create_lot(&db, &lot).await.unwrap();
    db
}

/// Tenant `acme` (interni 100-102, lotto `auto`: 700, slot 701-703, musica
/// `attesa`) e il dispatcher in ascolto.
async fn harness() -> Harness {
    let test_mongo = common::start().await;
    let mongo = Arc::new(
        yggdrasil_db::MongoContext::connect(&test_mongo.uri)
            .await
            .unwrap(),
    );
    let acme = add_tenant(&mongo, "acme").await;
    let ari = Arc::new(FakeAri::default());
    let (events, receiver) = tokio::sync::mpsc::unbounded_channel();
    let context = ServicesContext {
        mongo: mongo.clone(),
    };
    let services: Arc<dyn ServicesAri> = ari.clone();
    tokio::spawn(run_services(services, context, receiver));
    Harness {
        _mongo: test_mongo,
        mongo,
        ari,
        events,
        acme,
    }
}

impl Harness {
    fn send(&self, channel: &str, event: StasisEvent) {
        self.events
            .send(StasisMessage {
                channel: channel.to_string(),
                event,
            })
            .unwrap();
    }

    /// Il canale entra con gli argomenti `args` (separati da virgole).
    fn start(&self, channel: &str, args: &str) {
        self.send(
            channel,
            StasisEvent::Start {
                channel: channel.to_string(),
                args: args.split(',').map(str::to_string).collect(),
            },
        );
    }

    fn end(&self, channel: &str) {
        self.send(
            channel,
            StasisEvent::End {
                channel: channel.to_string(),
            },
        );
    }

    fn connected(&self) {
        self.send("", StasisEvent::Connected);
    }

    /// Una chiamata esterna che 100 trasferisce alla cieca nel lotto.
    fn blind(&self, channel: &str, slot: &str) {
        self.ari.set_var(channel, "CALLERID(num)", CALLER);
        self.ari.set_var(channel, "YGG_PARKER", "100");
        self.ari.set_var(channel, "YGG_SERVICE_FALLBACK", FALLBACK);
        self.start(channel, &format!("park,acme,auto,{slot},blind"));
    }

    async fn parked(&self, db: &Database) -> Vec<ParkedCall> {
        list_parked(db, Some("auto")).await.unwrap()
    }

    /// Aspetta che il record dello slot sia nello stato atteso.
    async fn wait_slot(&self, slot: u32, state: Option<ParkState>) -> Option<ParkedCall> {
        for _ in 0..500 {
            let found = self
                .parked(&self.acme)
                .await
                .into_iter()
                .find(|call| call.slot == slot);
            if found.as_ref().map(|call| call.state) == state {
                return found;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!(
            "slot {slot} non in {state:?}: {:?} / {:?}",
            self.parked(&self.acme).await,
            self.ari.actions()
        );
    }

    async fn wait_action(&self, action: &str) {
        for _ in 0..500 {
            if self.ari.has(action) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("azione «{action}» non arrivata: {:?}", self.ari.actions());
    }

    /// Ultima azione che comincia con `prefix`.
    async fn wait_prefix(&self, prefix: &str) -> String {
        for _ in 0..500 {
            if let Some(found) = self
                .ari
                .actions()
                .into_iter()
                .rev()
                .find(|a| a.starts_with(prefix))
            {
                return found;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("azione «{prefix}…» non arrivata: {:?}", self.ari.actions());
    }

    async fn set_timeout(&self, seconds: u32) {
        self.acme
            .collection::<ParkingLot>(PARKING_LOTS_COLLECTION)
            .update_one(
                doc! { "name": "auto" },
                doc! { "$set": { "timeout_s": i64::from(seconds) } },
            )
            .await
            .unwrap();
    }

    /// Bridge della ripresa dello slot.
    async fn bridge_of(&self, slot: u32) -> String {
        self.wait_slot(slot, Some(ParkState::Connected))
            .await
            .and_then(|call| call.bridge)
            .unwrap()
    }
}

fn record(slot: u32, channel: &str, state: ParkState, deadline_ms: i64) -> ParkedCall {
    ParkedCall {
        lot: "auto".to_string(),
        slot,
        channel: channel.to_string(),
        state,
        parked_by: Some("100".to_string()),
        caller: CALLER.to_string(),
        parked_at: DateTime::now(),
        deadline: DateTime::from_millis(DateTime::now().timestamp_millis() + deadline_ms),
        bridge: None,
    }
}

async fn settle() {
    tokio::time::sleep(Duration::from_millis(300)).await;
}

fn word(action: &str, index: usize) -> String {
    action.split(' ').nth(index).unwrap().to_string()
}

#[tokio::test]
async fn blind_park_takes_a_slot_and_plays_moh() {
    let h = harness().await;
    h.blind("b1", "");
    let call = h.wait_slot(701, Some(ParkState::Parked)).await.unwrap();
    assert_eq!(call.channel, "b1");
    assert_eq!(call.parked_by.as_deref(), Some("100"));
    assert_eq!(call.caller, CALLER);
    h.wait_action("moh b1 attesa").await;
    assert_eq!(h.ari.device("acme", 701), ["INUSE"]);
    // Nessun annuncio dello slot per un trasferimento cieco.
    assert_eq!(h.ari.count("play"), 0, "{:?}", h.ari.actions());
}

#[tokio::test]
async fn requested_busy_slot_uses_first_free() {
    let h = harness().await;
    h.blind("b1", "702");
    h.wait_slot(702, Some(ParkState::Parked)).await;
    h.blind("b2", "702");
    let call = h.wait_slot(701, Some(ParkState::Parked)).await.unwrap();
    assert_eq!(call.channel, "b2");
}

#[tokio::test]
async fn full_lot_goes_to_reserve() {
    let h = harness().await;
    for (channel, slot) in [("b1", 701), ("b2", 702), ("b3", 703)] {
        h.blind(channel, "");
        h.wait_slot(slot, Some(ParkState::Parked)).await;
    }
    h.blind("b4", "");
    h.wait_action(&format!("continue b4 {FALLBACK}")).await;
    assert!(
        h.parked(&h.acme)
            .await
            .iter()
            .all(|call| call.channel != "b4")
    );
}

#[tokio::test]
async fn direct_call_reserves_announces_and_releases() {
    let h = harness().await;
    h.ari.set_var("c1", "YGG_PARKER", "102");
    h.start("c1", "park,acme,auto,,direct");
    let call = h.wait_slot(701, Some(ParkState::Reserved)).await.unwrap();
    assert_eq!(call.channel, "c1");
    assert_eq!(call.parked_by.as_deref(), Some("102"));
    h.wait_action("answer c1").await;
    let play = h.wait_prefix("play c1").await;
    assert!(play.ends_with("digits:701"), "{play}");
    assert_eq!(h.ari.device("acme", 701), ["INUSE"]);
    // Fine dell'annuncio: musica d'attesa, fuori da ogni bridge.
    h.send("c1", StasisEvent::PlaybackFinished { id: word(&play, 2) });
    h.wait_action("moh c1 attesa").await;
    assert_eq!(h.ari.count("add"), 0);
    // Riaggancio senza trasferire: lo slot torna libero.
    h.end("c1");
    h.wait_slot(701, None).await;
    for _ in 0..100 {
        if h.ari.device("acme", 701).len() == 2 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(h.ari.device("acme", 701), ["INUSE", "NOT_INUSE"]);
}

#[tokio::test]
async fn attended_transfer_parks_the_call_in_the_reserved_slot() {
    let h = harness().await;
    h.ari.set_var("c1", "YGG_PARKER", "102");
    h.start("c1", "park,acme,auto,,direct");
    h.wait_slot(701, Some(ParkState::Reserved)).await;
    // Il trasferimento assistito: B entra al posto della consultazione.
    h.ari.set_var("b1", "CALLERID(num)", CALLER);
    h.send(
        "b1",
        StasisEvent::Transfer {
            channel: "b1".to_string(),
            replaced: Some("c1".to_string()),
        },
    );
    h.end("c1");
    let call = h.wait_slot(701, Some(ParkState::Parked)).await.unwrap();
    assert_eq!(call.channel, "b1");
    assert_eq!(call.parked_by.as_deref(), Some("102"));
    assert_eq!(call.caller, CALLER);
    settle().await;
    // La fine della consultazione non libera lo slot di B.
    assert_eq!(
        h.wait_slot(701, Some(ParkState::Parked))
            .await
            .unwrap()
            .channel,
        "b1"
    );
    assert_eq!(h.ari.device("acme", 701), ["INUSE"]);
    // Il limite armato all'ingresso della consultazione riparte per B:
    // timeout del lotto (120 s) più 300.
    let renewed = h.wait_prefix("setvar b1 TIMEOUT(absolute)=").await;
    let seconds: u32 = renewed.rsplit('=').next().unwrap().parse().unwrap();
    assert!((419..=420).contains(&seconds), "{renewed}");
}

#[tokio::test]
async fn retrieve_bridges_the_two_channels() {
    let h = harness().await;
    h.blind("b1", "");
    h.wait_slot(701, Some(ParkState::Parked)).await;
    h.start("r1", "retrieve,acme,auto,701");
    let bridge = h.bridge_of(701).await;
    h.wait_action(&format!("add {bridge} r1")).await;
    let actions = h.ari.actions();
    for expected in [
        format!("bridge {bridge} mixing"),
        "unmoh b1".to_string(),
        "setvar b1 TIMEOUT(absolute)=0".to_string(),
        format!("add {bridge} b1"),
    ] {
        assert!(actions.contains(&expected), "{expected}: {actions:?}");
    }
    // Lo slot resta occupato finché dura la conversazione.
    assert_eq!(h.ari.device("acme", 701), ["INUSE"]);
}

#[tokio::test]
async fn empty_slot_refuses() {
    let h = harness().await;
    h.start("r1", "retrieve,acme,auto,702");
    let play = h.wait_prefix("play r1").await;
    assert!(play.ends_with("sound:pbx-invalidpark"), "{play}");
    h.send("r1", StasisEvent::PlaybackFinished { id: word(&play, 2) });
    h.wait_action("hangup r1").await;
    assert_eq!(h.ari.count("bridge"), 0);
}

#[tokio::test]
async fn double_retrieve_connects_only_one() {
    let h = harness().await;
    h.blind("b1", "");
    h.wait_slot(701, Some(ParkState::Parked)).await;
    h.start("r1", "retrieve,acme,auto,701");
    h.start("r2", "retrieve,acme,auto,701");
    let bridge = h.bridge_of(701).await;
    let refused = h.wait_prefix("play r").await;
    assert!(refused.ends_with("sound:pbx-invalidpark"), "{refused}");
    settle().await;
    let winner = if word(&refused, 1) == "r1" {
        "r2"
    } else {
        "r1"
    };
    assert!(h.ari.has(&format!("add {bridge} {winner}")));
    assert_eq!(h.ari.count("bridge "), 1, "{:?}", h.ari.actions());
    assert_eq!(h.ari.count(&format!("add {bridge}")), 2);
}

#[tokio::test]
async fn timeout_returns_to_parker() {
    let h = harness().await;
    h.set_timeout(1).await;
    h.blind("b1", "");
    h.wait_slot(701, Some(ParkState::Parked)).await;
    h.wait_action(&format!("continue b1 {TIMEOUT_EXIT}")).await;
    let actions = h.ari.actions();
    let parker = actions
        .iter()
        .position(|a| a == "setvar b1 YGG_PARKER=100")
        .expect("YGG_PARKER scritto");
    let exit = actions
        .iter()
        .position(|a| a == &format!("continue b1 {TIMEOUT_EXIT}"))
        .unwrap();
    assert!(parker < exit, "{actions:?}");
    // Lo slot è libero subito.
    h.wait_slot(701, None).await;
    assert_eq!(h.ari.device("acme", 701), ["INUSE", "NOT_INUSE"]);
}

#[tokio::test]
async fn parker_no_answer_goes_to_reserve() {
    // Il ritorno squilla dal dialplan (`return`, poi `fallback` senza
    // risposta: `return_no_answer_goes_to_fallback`). Il runtime manda la
    // chiamata all'uscita e non la tocca più: lo slot è già libero.
    let h = harness().await;
    h.set_timeout(1).await;
    h.blind("b1", "");
    h.wait_action(&format!("continue b1 {TIMEOUT_EXIT}")).await;
    h.end("b1");
    h.wait_slot(701, None).await;
    settle().await;
    assert!(!h.ari.has("hangup b1"), "{:?}", h.ari.actions());
    // Durante il ritorno lo slot è di nuovo disponibile.
    h.blind("b2", "");
    assert_eq!(
        h.wait_slot(701, Some(ParkState::Parked))
            .await
            .unwrap()
            .channel,
        "b2"
    );
}

#[tokio::test]
async fn deleted_parker_goes_to_reserve() {
    let h = harness().await;
    h.set_timeout(2).await;
    h.ari.set_var("b1", "YGG_PARKER", "101");
    h.ari.set_var("b1", "CALLERID(num)", CALLER);
    h.start("b1", "park,acme,auto,,blind");
    let call = h.wait_slot(701, Some(ParkState::Parked)).await.unwrap();
    assert_eq!(call.parked_by.as_deref(), Some("101"));
    delete_extension(&h.acme, "101").await.unwrap();
    // L'interno non c'è più: `YGG_PARKER` vuoto, e il dialplan di
    // `return` manda alla riserva.
    h.wait_action(&format!("continue b1 {TIMEOUT_EXIT}")).await;
    assert!(h.ari.has("setvar b1 YGG_PARKER="), "{:?}", h.ari.actions());
}

#[tokio::test]
async fn timeout_and_retrieve_race_has_one_winner() {
    let h = harness().await;
    h.set_timeout(1).await;
    h.blind("b1", "");
    let call = h.wait_slot(701, Some(ParkState::Parked)).await.unwrap();
    let wait = call.deadline.timestamp_millis() - DateTime::now().timestamp_millis();
    tokio::time::sleep(Duration::from_millis(wait.max(0) as u64)).await;
    h.start("r1", "retrieve,acme,auto,701");
    tokio::time::sleep(Duration::from_millis(800)).await;
    let timed_out = h.ari.has(&format!("continue b1 {TIMEOUT_EXIT}"));
    let bridged = h.ari.count("bridge ") == 1;
    assert!(timed_out != bridged, "{:?}", h.ari.actions());
    if timed_out {
        // La scadenza ha vinto: slot libero, ripresa rifiutata.
        h.wait_prefix("play r1").await;
        assert!(h.parked(&h.acme).await.is_empty());
        assert_eq!(h.ari.device("acme", 701), ["INUSE", "NOT_INUSE"]);
    } else {
        // La ripresa ha vinto: la conversazione tiene lo slot.
        let call = h.wait_slot(701, Some(ParkState::Connected)).await.unwrap();
        assert_eq!(call.channel, "b1");
        assert!(call.bridge.is_some());
        assert_eq!(h.ari.device("acme", 701), ["INUSE"]);
        assert!(!h.ari.has(&format!("continue b1 {TIMEOUT_EXIT}")));
    }
}

#[tokio::test]
async fn hangup_of_either_side_closes_and_frees_slot() {
    let h = harness().await;
    // Riaggancia chi ha ripreso.
    h.blind("b1", "");
    h.wait_slot(701, Some(ParkState::Parked)).await;
    h.start("r1", "retrieve,acme,auto,701");
    let bridge = h.bridge_of(701).await;
    h.wait_action(&format!("add {bridge} r1")).await;
    h.end("r1");
    h.wait_action("hangup b1").await;
    h.wait_action(&format!("destroy {bridge}")).await;
    h.wait_slot(701, None).await;

    // Riaggancia la chiamata ripresa.
    h.blind("b2", "");
    h.wait_slot(701, Some(ParkState::Parked)).await;
    h.start("r2", "retrieve,acme,auto,701");
    let bridge = h.bridge_of(701).await;
    h.wait_action(&format!("add {bridge} r2")).await;
    h.end("b2");
    h.wait_action("hangup r2").await;
    h.wait_action(&format!("destroy {bridge}")).await;
    h.wait_slot(701, None).await;
}

#[tokio::test]
async fn refer_in_conversation_keeps_the_slot() {
    let h = harness().await;
    h.blind("b1", "");
    h.wait_slot(701, Some(ParkState::Parked)).await;
    h.start("r1", "retrieve,acme,auto,701");
    let bridge = h.bridge_of(701).await;
    h.wait_action(&format!("add {bridge} r1")).await;
    // B trasferisce: un `Local` entra nel bridge al suo posto.
    h.send(
        "l1",
        StasisEvent::Transfer {
            channel: "l1".to_string(),
            replaced: Some("b1".to_string()),
        },
    );
    for _ in 0..200 {
        if h.parked(&h.acme).await[0].channel == "l1" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(h.parked(&h.acme).await[0].channel, "l1");
    // B esce da Stasis: la conversazione resta.
    h.end("b1");
    settle().await;
    assert!(!h.ari.has("hangup r1"), "{:?}", h.ari.actions());
    assert_eq!(h.parked(&h.acme).await.len(), 1);
    // Finisce quando riaggancia una delle parti rimaste.
    h.end("l1");
    h.wait_action("hangup r1").await;
    h.wait_slot(701, None).await;
}

#[tokio::test]
async fn blf_follows_slot_state() {
    let h = harness().await;
    h.blind("b1", "");
    h.wait_slot(701, Some(ParkState::Parked)).await;
    h.start("r1", "retrieve,acme,auto,701");
    let bridge = h.bridge_of(701).await;
    h.wait_action(&format!("add {bridge} r1")).await;
    // Ripresa: lo stato resta INUSE.
    assert_eq!(h.ari.device("acme", 701), ["INUSE"]);
    h.end("b1");
    h.wait_slot(701, None).await;
    for _ in 0..100 {
        if h.ari.device("acme", 701).len() == 2 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(h.ari.device("acme", 701), ["INUSE", "NOT_INUSE"]);
    assert!(h.ari.device("acme", 702).is_empty());
}

#[tokio::test]
async fn reconnect_resumes_deadline() {
    let h = harness().await;
    h.connected();
    settle().await;
    // Parcheggiata prima della caduta della connessione.
    claim_slot(&h.acme, &record(702, "b1", ParkState::Parked, 1500))
        .await
        .unwrap();
    h.ari.add_channel(live("b1", ""));
    h.connected();
    // Il limite lato Asterisk è rinnovato: residuo più 300 s.
    let renewed = h.wait_prefix("setvar b1 TIMEOUT(absolute)=").await;
    let seconds: u32 = renewed.rsplit('=').next().unwrap().parse().unwrap();
    assert!((300..=302).contains(&seconds), "{renewed}");
    assert!(!h.ari.has(&format!("continue b1 {TIMEOUT_EXIT}")));
    // La scadenza ripresa scatta.
    h.wait_action(&format!("continue b1 {TIMEOUT_EXIT}")).await;
    assert!(h.ari.has("setvar b1 YGG_PARKER=100"));
    h.wait_slot(702, None).await;
}

#[tokio::test]
async fn reconnect_expired_goes_to_timeout_exit() {
    let h = harness().await;
    h.connected();
    settle().await;
    claim_slot(&h.acme, &record(701, "b1", ParkState::Parked, -5000))
        .await
        .unwrap();
    h.ari.add_channel(live("b1", ""));
    h.connected();
    h.wait_action(&format!("continue b1 {TIMEOUT_EXIT}")).await;
    h.wait_slot(701, None).await;
}

#[tokio::test]
async fn reconnect_leaves_connected_call_intact() {
    let h = harness().await;
    h.connected();
    settle().await;
    let mut call = record(703, "b1", ParkState::Connected, 1000);
    call.bridge = Some("br1".to_string());
    claim_slot(&h.acme, &call).await.unwrap();
    h.ari.add_channel(live("b1", ""));
    // Dopo un REFER il bridge contiene un `Local`: è una parte valida.
    h.ari.add_channel(live("l1", ""));
    h.ari.bridges.lock().unwrap().push(AriBridge {
        id: "br1".to_string(),
        channels: vec!["b1".to_string(), "l1".to_string()],
    });
    let before = h.ari.actions().len();
    h.connected();
    settle().await;
    let after: Vec<String> = h.ari.actions()[before..].to_vec();
    assert!(
        after.iter().all(|a| !a.starts_with("hangup")
            && !a.starts_with("destroy")
            && !a.starts_with("continue")),
        "{after:?}"
    );
    assert_eq!(h.parked(&h.acme).await.len(), 1);
    // La conversazione ritrovata resta dell'applicazione.
    h.end("l1");
    h.wait_action("hangup b1").await;
    h.wait_action("destroy br1").await;
    h.wait_slot(703, None).await;
}

#[tokio::test]
async fn startup_clears_records_without_channel() {
    let h = harness().await;
    claim_slot(&h.acme, &record(701, "gone", ParkState::Parked, 60_000))
        .await
        .unwrap();
    claim_slot(&h.acme, &record(702, "b2", ParkState::Parked, 60_000))
        .await
        .unwrap();
    h.ari.add_channel(live("b2", ""));
    h.connected();
    h.wait_slot(701, None).await;
    assert_eq!(
        h.wait_slot(702, Some(ParkState::Parked))
            .await
            .unwrap()
            .channel,
        "b2"
    );
    for _ in 0..200 {
        if !h.ari.device("acme", 703).is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(h.ari.device("acme", 701).last().unwrap(), "NOT_INUSE");
    assert_eq!(h.ari.device("acme", 702).last().unwrap(), "INUSE");
    assert_eq!(h.ari.device("acme", 703).last().unwrap(), "NOT_INUSE");
}

#[tokio::test]
async fn unknown_channel_goes_to_its_fallback() {
    let h = harness().await;
    h.ari
        .add_channel(live("u1", "yggdrasil-services,park,acme,auto,,blind"));
    h.ari.set_var("u1", "YGG_SERVICE_FALLBACK", FALLBACK);
    // Un canale dell'applicazione di registrazione non è suo.
    h.ari.add_channel(live("x1", "yggdrasil-record,acme,12"));
    h.ari.set_var("x1", "YGG_SERVICE_FALLBACK", FALLBACK);
    h.connected();
    h.wait_action(&format!("continue u1 {FALLBACK}")).await;
    settle().await;
    assert!(
        h.ari.actions().iter().all(|a| !a.contains("x1")),
        "{:?}",
        h.ari.actions()
    );
}

#[tokio::test]
async fn tenant_comes_only_from_args() {
    let h = harness().await;
    let beta = add_tenant(&h.mongo, "beta").await;
    // Il canale è di `acme`, ma gli argomenti dicono `beta`.
    h.ari.set_var("b1", "CALLERID(num)", CALLER);
    h.start("b1", "park,beta,auto,,blind");
    for _ in 0..300 {
        if !h.parked(&beta).await.is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(h.parked(&beta).await[0].channel, "b1");
    assert!(h.parked(&h.acme).await.is_empty());
    h.wait_action("moh b1 attesa").await;
    assert_eq!(h.ari.device("beta", 701), ["INUSE"]);
    // Da `acme` lo slot di `beta` è vuoto.
    h.start("r1", "retrieve,acme,auto,701");
    let refused = h.wait_prefix("play r1").await;
    assert!(refused.ends_with("sound:pbx-invalidpark"), "{refused}");
    // Tenant inesistente, lotto inesistente, argomenti malformati: la
    // riserva scritta dal dialplan.
    for (channel, args) in [
        ("g1", "park,ghost,auto,,blind"),
        ("g2", "park,acme,nope,,blind"),
        ("g3", "park,acme,auto,,sideways"),
        ("g4", "retrieve,acme,auto,abc"),
        ("g5", "park,ACME!,auto,,blind"),
        ("g6", "nonsense"),
    ] {
        h.ari.set_var(channel, "YGG_SERVICE_FALLBACK", FALLBACK);
        h.start(channel, args);
        h.wait_action(&format!("continue {channel} {FALLBACK}"))
            .await;
    }
    assert!(h.parked(&h.acme).await.is_empty());
    assert_eq!(h.parked(&beta).await.len(), 1);
}

#[tokio::test]
async fn retrieve_bridge_failure_sends_call_to_timeout_exit() {
    let h = harness().await;
    h.blind("b1", "");
    h.wait_slot(701, Some(ParkState::Parked)).await;
    h.ari.fail("create_bridge", 1);
    h.start("r1", "retrieve,acme,auto,701");
    // Chi riprende è chiuso, la chiamata non resta senza uscita.
    h.wait_action("hangup r1").await;
    h.wait_action(&format!("continue b1 {TIMEOUT_EXIT}")).await;
    assert!(h.ari.has("setvar b1 YGG_PARKER=100"));
    h.wait_slot(701, None).await;
    assert_eq!(h.ari.device("acme", 701), ["INUSE", "NOT_INUSE"]);
}

#[tokio::test]
async fn reconnect_during_retrieve_keeps_conversation() {
    let h = harness().await;
    h.blind("b1", "");
    h.wait_slot(701, Some(ParkState::Parked)).await;
    h.ari.add_channel(live("b1", ""));
    h.ari.add_channel(live("r1", ""));
    *h.ari.add_delay.lock().unwrap() = Duration::from_millis(700);
    h.start("r1", "retrieve,acme,auto,701");
    let bridge = h.bridge_of(701).await;
    // La connessione torna mentre il bridge è ancora vuoto.
    h.wait_prefix("add ").await;
    h.connected();
    h.wait_action(&format!("add {bridge} r1")).await;
    settle().await;
    let actions = h.ari.actions();
    assert!(
        actions
            .iter()
            .all(|a| !a.starts_with("hangup") && !a.starts_with("destroy")),
        "{actions:?}"
    );
    let call = h.wait_slot(701, Some(ParkState::Connected)).await.unwrap();
    assert_eq!(call.bridge.as_deref(), Some(bridge.as_str()));
    assert_eq!(h.ari.device("acme", 701).last().unwrap(), "INUSE");
    // La conversazione resta della sessione di ripresa.
    h.end("r1");
    h.wait_action("hangup b1").await;
    h.wait_slot(701, None).await;
}

#[tokio::test]
async fn transfer_without_session_goes_to_fallback() {
    let h = harness().await;
    h.ari.set_var("l9", "YGG_SERVICE_FALLBACK", FALLBACK);
    h.send(
        "l9",
        StasisEvent::Transfer {
            channel: "l9".to_string(),
            replaced: Some("nobody".to_string()),
        },
    );
    h.wait_action(&format!("continue l9 {FALLBACK}")).await;
}

#[tokio::test]
async fn startup_reconcile_error_is_retried() {
    let h = harness().await;
    claim_slot(&h.acme, &record(701, "gone", ParkState::Parked, 60_000))
        .await
        .unwrap();
    // Il primo `GET /channels` fallisce: la riconciliazione riprova da sé.
    h.ari.fail("channels", 1);
    h.connected();
    h.wait_slot(701, None).await;
    for _ in 0..300 {
        if !h.ari.device("acme", 703).is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    // Modalità avvio anche al secondo tentativo: tutti i BLF riscritti.
    assert_eq!(h.ari.device("acme", 703), ["NOT_INUSE"]);
}

#[tokio::test]
async fn failed_continue_hangs_up() {
    let h = harness().await;
    h.ari.fail("continue_in_dialplan", 2);
    // Argomenti non validi: la riserva non si raggiunge, il canale si chiude.
    h.ari.set_var("g1", "YGG_SERVICE_FALLBACK", FALLBACK);
    h.start("g1", "park,acme,nope,,blind");
    h.wait_action("hangup g1").await;
    // Uscita al timeout non raggiunta: la chiamata si chiude.
    h.set_timeout(1).await;
    h.blind("b1", "");
    h.wait_action(&format!("continue b1 {TIMEOUT_EXIT}")).await;
    h.wait_action("hangup b1").await;
    h.wait_slot(701, None).await;
}

#[tokio::test]
async fn session_opened_during_reconcile_survives() {
    let h = harness().await;
    // La riconciliazione legge `GET /channels`, poi aspetta `GET /bridges`:
    // intanto entra una chiamata che l'istantanea non contiene.
    *h.ari.bridges_delay.lock().unwrap() = Duration::from_millis(800);
    h.connected();
    tokio::time::sleep(Duration::from_millis(200)).await;
    h.blind("b1", "");
    h.wait_slot(701, Some(ParkState::Parked)).await;
    tokio::time::sleep(Duration::from_millis(1200)).await;
    // La sessione nuova non è chiusa: lo slot resta suo.
    let call = h.wait_slot(701, Some(ParkState::Parked)).await.unwrap();
    assert_eq!(call.channel, "b1");
    assert_eq!(h.ari.device("acme", 701).last().unwrap(), "INUSE");
    assert!(!h.ari.has("hangup b1"), "{:?}", h.ari.actions());
}
