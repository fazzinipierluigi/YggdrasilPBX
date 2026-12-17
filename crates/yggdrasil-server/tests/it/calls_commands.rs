//! Comandi sulle chiamate in `yggdrasil-calls` (Fase 4, pezzo 5, Task 7):
//! risoluzione delle parti, dispatcher dei comandi, runner delle azioni
//! nuove, registro e riconciliazione. Asterisk è un finto in memoria dietro
//! `ServicesAri`, AstDB un finto in memoria; MongoDB è reale, con i tenant
//! `acme`, `acme-100` (attivi) e `sospeso`. Vedi
//! `docs/superpowers/specs/2026-12-10-phase4-call-commands-design.md`, §6.1,
//! §8, §11 e §12.

use crate::common;

use mongodb::bson::DateTime;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::mpsc::UnboundedSender;
use tokio::sync::oneshot;
use tokio::time::Instant;
use yggdrasil_ari::{
    AppCreate, AppOriginate, AriBridge, AriChannel, AriError, CallerId, DialplanCep, MuteDirection,
    StasisEvent, StasisMessage, parse_stasis_event,
};
use yggdrasil_db::{MongoContext, TenantDocument, TenantStatus};
use yggdrasil_server::call_services::{ServicesAri, ServicesShared};
use yggdrasil_server::calls::runner::{marker_vars, resolve_party};
use yggdrasil_server::calls::session::{CallSession, Input};
use yggdrasil_server::calls::{
    CallControlLink, CallOrigin, CallRegistry, Command, CommandError, ControlMessage,
    ControlRequest, ControlState, OriginateRequest, REQUEST_TTL, TransferMode, reply_within,
    run_calls,
};
use yggdrasil_server::services::astdb::{AstDb, AstDbFuture};
use yggdrasil_server::sound_recorder::AriFuture;

const U: &str = "1795506737.1";
const LEG: &str = "ygg-leg-1795506737.1";
const LEG2: &str = "ygg-leg-1795506737.1-2";
const BRIDGE: &str = "ygg-call-1795506737.1";
const HOLD: &str = "ygg-hold-1795506737.1";
const CNS: &str = "ygg-cns-1795506737.1-1";
const NAME: &str = "PJSIP/acme-100-00000001";
const LEG_NAME: &str = "Local/1795506737.1@tenant-acme-sys_dleg-00000001;1";
const LEG2_NAME: &str = "Local/1795506737.1@tenant-acme-sys_dleg-00000001;2";
/// Il telefono di 101 che ha risposto alla gamba.
const PEER: &str = "1795506737.5";
const PEER_NAME: &str = "PJSIP/acme-101-00000002";
const LINKEDID: &str = "1795506737.0";
/// Numero esterno e CallerID del finto: mai nei log né nei marcatori.
const EXTERNAL: &str = "0699887756";
const CALLER_NUMBER: &str = "0699887755";
const CALLER_NAME: &str = "Mario Rossi";

type UserEventCall = (String, String, String, BTreeMap<String, String>);

/// Asterisk finto: registra le azioni, tiene variabili, canali e bridge.
#[derive(Default)]
struct Fake {
    actions: Mutex<Vec<String>>,
    vars: Mutex<HashMap<(String, String), String>>,
    /// Variabili per cui `GET …/variable` risponde 404.
    missing: Mutex<HashSet<(String, String)>>,
    channels: Mutex<Vec<AriChannel>>,
    bridges: Mutex<Vec<AriBridge>>,
    created: Mutex<Vec<AppCreate>>,
    originated: Mutex<Vec<AppOriginate>>,
    user_events: Mutex<Vec<UserEventCall>>,
    /// Metodi che falliscono: stato HTTP e quante volte ancora.
    failing: Mutex<HashMap<&'static str, (u16, usize)>>,
    /// Metodi che non rispondono finché non si sbloccano.
    blocked: Mutex<HashSet<&'static str>>,
    gate: Arc<tokio::sync::Notify>,
}

impl Fake {
    fn log(&self, action: String) {
        self.actions.lock().unwrap().push(action);
    }

    fn actions(&self) -> Vec<String> {
        self.actions.lock().unwrap().clone()
    }

    fn has(&self, action: &str) -> bool {
        self.actions().iter().any(|a| a == action)
    }

    /// Posizione dell'ultima `action`.
    fn last(&self, action: &str) -> usize {
        self.actions()
            .iter()
            .rposition(|a| a == action)
            .unwrap_or_else(|| panic!("manca {action}: {:?}", self.actions()))
    }

    fn set_var(&self, channel: &str, name: &str, value: &str) {
        self.vars
            .lock()
            .unwrap()
            .insert((channel.to_string(), name.to_string()), value.to_string());
    }

    fn missing(&self, channel: &str, name: &str) {
        self.missing
            .lock()
            .unwrap()
            .insert((channel.to_string(), name.to_string()));
    }

    fn var(&self, channel: &str, name: &str) -> Option<String> {
        self.vars
            .lock()
            .unwrap()
            .get(&(channel.to_string(), name.to_string()))
            .cloned()
    }

    fn add_channel(&self, channel: AriChannel) {
        self.channels.lock().unwrap().push(channel);
    }

    fn add_bridge(&self, id: &str, channels: &[&str]) {
        self.bridges.lock().unwrap().push(AriBridge {
            id: id.to_string(),
            channels: channels.iter().map(|c| c.to_string()).collect(),
        });
    }

    fn bridge(&self, id: &str) -> Option<Vec<String>> {
        self.bridges
            .lock()
            .unwrap()
            .iter()
            .find(|bridge| bridge.id == id)
            .map(|bridge| bridge.channels.clone())
    }

    fn user_events(&self) -> Vec<UserEventCall> {
        self.user_events.lock().unwrap().clone()
    }

    fn fail(&self, method: &'static str, status: u16, times: usize) {
        self.failing.lock().unwrap().insert(method, (status, times));
    }

    fn block(&self, method: &'static str) {
        self.blocked.lock().unwrap().insert(method);
    }

    fn unblock(&self, method: &'static str) {
        self.blocked.lock().unwrap().remove(method);
        self.gate.notify_waiters();
    }

    /// Il cancello da aspettare se `method` è bloccato.
    fn gate(&self, method: &'static str) -> Option<Arc<tokio::sync::Notify>> {
        self.blocked
            .lock()
            .unwrap()
            .contains(method)
            .then(|| self.gate.clone())
    }

    fn outcome(&self, method: &'static str) -> Result<(), AriError> {
        let mut failing = self.failing.lock().unwrap();
        match failing.get_mut(method) {
            Some((status, left)) if *left > 0 => {
                *left -= 1;
                Err(AriError::UnexpectedStatus(*status))
            }
            _ => Ok(()),
        }
    }

    fn result<'a>(&self, method: &'static str) -> AriFuture<'a, ()> {
        let gate = self.gate(method);
        let outcome = self.outcome(method);
        Box::pin(async move {
            if let Some(gate) = gate {
                gate.notified().await;
            }
            outcome
        })
    }
}

impl ServicesAri for Fake {
    fn answer<'a>(&'a self, channel: &'a str) -> AriFuture<'a, ()> {
        self.log(format!("answer {channel}"));
        self.result("answer")
    }

    fn hangup<'a>(&'a self, channel: &'a str) -> AriFuture<'a, ()> {
        self.log(format!("hangup {channel}"));
        self.result("hangup")
    }

    fn ring<'a>(&'a self, channel: &'a str) -> AriFuture<'a, ()> {
        self.log(format!("ring {channel}"));
        self.result("ring")
    }

    fn stop_ring<'a>(&'a self, channel: &'a str) -> AriFuture<'a, ()> {
        self.log(format!("stop_ring {channel}"));
        self.result("stop_ring")
    }

    fn play<'a>(&'a self, channel: &'a str, id: &'a str, media: &'a [String]) -> AriFuture<'a, ()> {
        self.log(format!("play {channel} {id} {}", media.join(",")));
        self.result("play")
    }

    fn stop_playback<'a>(&'a self, id: &'a str) -> AriFuture<'a, ()> {
        self.log(format!("stop_playback {id}"));
        self.result("stop_playback")
    }

    fn mute<'a>(&'a self, channel: &'a str, _direction: MuteDirection) -> AriFuture<'a, ()> {
        self.log(format!("mute {channel}"));
        self.result("mute")
    }

    fn unmute<'a>(&'a self, channel: &'a str, _direction: MuteDirection) -> AriFuture<'a, ()> {
        self.log(format!("unmute {channel}"));
        self.result("unmute")
    }

    fn start_bridge_moh<'a>(
        &'a self,
        bridge: &'a str,
        _class: Option<&'a str>,
    ) -> AriFuture<'a, ()> {
        self.log(format!("bridge_moh {bridge}"));
        self.result("start_bridge_moh")
    }

    fn stop_bridge_moh<'a>(&'a self, bridge: &'a str) -> AriFuture<'a, ()> {
        self.log(format!("bridge_unmoh {bridge}"));
        self.result("stop_bridge_moh")
    }

    fn play_on_bridge<'a>(
        &'a self,
        bridge: &'a str,
        _media: &'a [String],
        _playback: &'a str,
    ) -> AriFuture<'a, ()> {
        self.log(format!("bridge_play {bridge}"));
        self.result("play_on_bridge")
    }

    fn start_moh<'a>(&'a self, channel: &'a str, _class: Option<&'a str>) -> AriFuture<'a, ()> {
        self.log(format!("moh {channel}"));
        self.result("start_moh")
    }

    fn stop_moh<'a>(&'a self, channel: &'a str) -> AriFuture<'a, ()> {
        self.log(format!("unmoh {channel}"));
        self.result("stop_moh")
    }

    fn create_bridge<'a>(&'a self, id: &'a str, kind: &'a str) -> AriFuture<'a, ()> {
        self.log(format!("bridge {id} {kind}"));
        let outcome = self.outcome("create_bridge");
        if outcome.is_ok() {
            self.add_bridge(id, &[]);
        }
        Box::pin(async move { outcome })
    }

    fn destroy_bridge<'a>(&'a self, id: &'a str) -> AriFuture<'a, ()> {
        self.log(format!("destroy {id}"));
        self.bridges
            .lock()
            .unwrap()
            .retain(|bridge| bridge.id != id);
        self.result("destroy_bridge")
    }

    fn add_to_bridge<'a>(
        &'a self,
        bridge: &'a str,
        channel: &'a str,
        _role: Option<&'a str>,
        _mute: bool,
    ) -> AriFuture<'a, ()> {
        self.log(format!("add {bridge} {channel}"));
        let outcome = self.outcome("add_to_bridge");
        if outcome.is_ok()
            && let Some(found) = self
                .bridges
                .lock()
                .unwrap()
                .iter_mut()
                .find(|found| found.id == bridge)
        {
            found.channels.push(channel.to_string());
        }
        Box::pin(async move { outcome })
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
        let key = (channel.to_string(), name.to_string());
        let missing = self.missing.lock().unwrap().contains(&key);
        let value = self.var(channel, name);
        let outcome = self.outcome("get_variable");
        Box::pin(async move {
            if missing {
                return Err(AriError::UnexpectedStatus(404));
            }
            outcome.map(|()| value)
        })
    }

    fn set_variable<'a>(
        &'a self,
        channel: &'a str,
        name: &'a str,
        value: &'a str,
    ) -> AriFuture<'a, ()> {
        self.log(format!("setvar {channel} {name}={value}"));
        let outcome = self.outcome("set_variable");
        if outcome.is_ok() {
            self.set_var(channel, name, value);
        }
        Box::pin(async move { outcome })
    }

    fn set_device_state<'a>(&'a self, device: &'a str, state: &'a str) -> AriFuture<'a, ()> {
        self.log(format!("device {device} {state}"));
        self.result("set_device_state")
    }

    fn channels(&self) -> AriFuture<'_, Vec<AriChannel>> {
        let channels = self.channels.lock().unwrap().clone();
        let outcome = self.outcome("channels");
        Box::pin(async move { outcome.map(|()| channels) })
    }

    fn bridges(&self) -> AriFuture<'_, Vec<AriBridge>> {
        let bridges = self.bridges.lock().unwrap().clone();
        let outcome = self.outcome("bridges");
        Box::pin(async move { outcome.map(|()| bridges) })
    }

    fn originate_to_app<'a>(&'a self, request: &'a AppOriginate) -> AriFuture<'a, String> {
        self.log(format!("originate {}", request.endpoint));
        self.originated.lock().unwrap().push(request.clone());
        let outcome = self.outcome("originate_to_app");
        let id = request.channel_id.clone().unwrap_or_default();
        Box::pin(async move { outcome.map(|()| id) })
    }

    fn record_bridge<'a>(
        &'a self,
        bridge: &'a str,
        name: &'a str,
        _format: &'a str,
    ) -> AriFuture<'a, ()> {
        self.log(format!("record {bridge} {name}"));
        self.result("record_bridge")
    }

    fn stop_recording<'a>(&'a self, name: &'a str) -> AriFuture<'a, ()> {
        self.log(format!("stop_recording {name}"));
        self.result("stop_recording")
    }

    fn live_recording<'a>(&'a self, _name: &'a str) -> AriFuture<'a, bool> {
        Box::pin(async { Ok(false) })
    }

    fn stored_recording_exists<'a>(&'a self, _name: &'a str) -> AriFuture<'a, bool> {
        Box::pin(async { Ok(false) })
    }

    fn create_channel<'a>(&'a self, request: &'a AppCreate) -> AriFuture<'a, String> {
        self.log(format!("create {}", request.endpoint));
        self.created.lock().unwrap().push(request.clone());
        let outcome = self.outcome("create_channel");
        let id = request.channel_id.clone();
        Box::pin(async move { outcome.map(|()| id) })
    }

    fn dial<'a>(&'a self, channel: &'a str, caller: Option<&'a str>) -> AriFuture<'a, ()> {
        self.log(format!("dial {channel} {}", caller.unwrap_or("-")));
        self.result("dial")
    }

    fn remove_from_bridge<'a>(&'a self, bridge: &'a str, channel: &'a str) -> AriFuture<'a, ()> {
        self.log(format!("remove {bridge} {channel}"));
        let gate = self.gate("remove_from_bridge");
        // Come Asterisk: 404 senza il bridge, 422 se il canale non c'è.
        let mut bridges = self.bridges.lock().unwrap();
        let status = match bridges.iter_mut().find(|found| found.id == bridge) {
            None => Some(404),
            Some(found) if !found.channels.iter().any(|other| other == channel) => Some(422),
            Some(found) => {
                found.channels.retain(|other| other != channel);
                None
            }
        };
        drop(bridges);
        Box::pin(async move {
            if let Some(gate) = gate {
                gate.notified().await;
            }
            status.map_or(Ok(()), |s| Err(AriError::UnexpectedStatus(s)))
        })
    }

    fn user_event<'a>(
        &'a self,
        name: &'a str,
        application: &'a str,
        source_channel: &'a str,
        variables: &'a BTreeMap<String, String>,
    ) -> AriFuture<'a, ()> {
        self.log(format!("user_event {name} {source_channel}"));
        self.user_events.lock().unwrap().push((
            name.to_string(),
            application.to_string(),
            source_channel.to_string(),
            variables.clone(),
        ));
        self.result("user_event")
    }
}

/// AstDB in memoria.
#[derive(Default)]
struct Memory {
    db: Mutex<BTreeMap<String, String>>,
}

impl Memory {
    fn put_now(&self, family: &str, key: &str, value: &str) {
        self.db
            .lock()
            .unwrap()
            .insert(format!("{family}/{key}"), value.to_string());
    }
}

impl AstDb for Memory {
    fn get<'a>(&'a self, family: &'a str, key: &'a str) -> AstDbFuture<'a, Option<String>> {
        let value = self
            .db
            .lock()
            .unwrap()
            .get(&format!("{family}/{key}"))
            .cloned();
        Box::pin(async move { Ok(value) })
    }

    fn put<'a>(&'a self, family: &'a str, key: &'a str, value: &'a str) -> AstDbFuture<'a, ()> {
        self.put_now(family, key, value);
        Box::pin(async { Ok(()) })
    }

    fn del<'a>(&'a self, family: &'a str, key: &'a str) -> AstDbFuture<'a, bool> {
        let removed = self
            .db
            .lock()
            .unwrap()
            .remove(&format!("{family}/{key}"))
            .is_some();
        Box::pin(async move { Ok(removed) })
    }

    fn del_if<'a>(
        &'a self,
        family: &'a str,
        key: &'a str,
        _expected: &'a str,
    ) -> AstDbFuture<'a, bool> {
        self.del(family, key)
    }

    fn tree<'a>(&'a self, _family: &'a str) -> AstDbFuture<'a, Vec<(String, String)>> {
        Box::pin(async { Ok(Vec::new()) })
    }
}

/// Canale vivo per `GET /channels`, con il CallerID del finto.
fn live(id: &str, name: &str, state: &str, app_data: &str) -> AriChannel {
    AriChannel {
        id: id.to_string(),
        name: name.to_string(),
        state: state.to_string(),
        caller: CallerId {
            name: CALLER_NAME.to_string(),
            number: CALLER_NUMBER.to_string(),
        },
        connected: CallerId::default(),
        dialplan: Some(DialplanCep {
            context: "tenant-acme-sys_dial".to_string(),
            exten: "s".to_string(),
            priority: 12,
            app_name: if app_data.is_empty() { "" } else { "Stasis" }.to_string(),
            app_data: app_data.to_string(),
        }),
        creationtime: String::new(),
        channelvars: [("CHANNEL(linkedid)".to_string(), LINKEDID.to_string())]
            .into_iter()
            .collect(),
    }
}

struct Harness {
    _mongo: common::TestMongo,
    ari: Arc<Fake>,
    registry: CallRegistry,
    link: CallControlLink,
    events: UnboundedSender<StasisMessage>,
}

async fn add_tenant(mongo: &MongoContext, slug: &str, status: TenantStatus) {
    mongo
        .control()
        .collection::<TenantDocument>("tenants")
        .insert_one(TenantDocument {
            slug: slug.to_string(),
            display_name: slug.to_string(),
            status,
            created_at: DateTime::now(),
        })
        .await
        .unwrap();
}

/// Tenant `acme`, `acme-100` e `sospeso`, e il dispatcher in ascolto con la
/// coda dei comandi di `ServicesShared`, come in `lifecycle.rs`.
async fn harness() -> Harness {
    let test_mongo = common::start().await;
    let mongo = Arc::new(MongoContext::connect(&test_mongo.uri).await.unwrap());
    add_tenant(&mongo, "acme", TenantStatus::Active).await;
    add_tenant(&mongo, "acme-100", TenantStatus::Active).await;
    add_tenant(&mongo, "sospeso", TenantStatus::Suspended).await;
    let ari = Arc::new(Fake::default());
    let astdb = Arc::new(Memory::default());
    let shared = ServicesShared::default();
    assert!(
        shared.call_control().is_none(),
        "senza Asterisk nessuna coda"
    );
    let registry = shared.calls().clone();
    let (events, receiver) = tokio::sync::mpsc::unbounded_channel();
    let (control, control_rx) = tokio::sync::mpsc::unbounded_channel();
    shared.attach_call_control(Some(CallControlLink::new(control)));
    let dyn_ari: Arc<dyn ServicesAri> = ari.clone();
    let dyn_astdb: Arc<dyn AstDb> = astdb;
    tokio::spawn(run_calls(
        mongo,
        dyn_ari,
        Some(dyn_astdb),
        registry.clone(),
        receiver,
        control_rx,
        "yggdrasil".to_string(),
        std::future::pending(),
    ));
    Harness {
        _mongo: test_mongo,
        ari,
        registry,
        link: shared.call_control().unwrap(),
        events,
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

    fn start_named(&self, channel: &str, name: &str, args: &str) {
        self.ari.set_var(channel, "CHANNEL(name)", name);
        self.ari.set_var(channel, "CHANNEL(linkedid)", LINKEDID);
        self.ari.set_var(channel, "CALLERID(num)", CALLER_NUMBER);
        self.ari.set_var(channel, "CALLERID(name)", CALLER_NAME);
        self.send(
            channel,
            StasisEvent::Start {
                channel: channel.to_string(),
                args: args.split(',').map(str::to_string).collect(),
                context: None,
                state: None,
            },
        );
    }

    fn answered(&self, channel: &str) {
        self.send(
            channel,
            StasisEvent::Answered {
                channel: channel.to_string(),
            },
        );
    }

    fn progress(&self, channel: &str) {
        self.send(
            channel,
            StasisEvent::Progress {
                channel: channel.to_string(),
            },
        );
    }

    fn destroyed(&self, channel: &str) {
        self.send(
            channel,
            StasisEvent::Destroyed {
                channel: channel.to_string(),
                cause: 16,
            },
        );
    }

    fn connected(&self) {
        self.send("", StasisEvent::Connected);
    }

    async fn wait_for(&self, action: &str) {
        self.wait_until(|| self.ari.has(action), action).await;
    }

    async fn wait_until(&self, done: impl Fn() -> bool, what: &str) {
        for _ in 0..500 {
            if done() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("atteso {what}; azioni: {:?}", self.ari.actions());
    }

    async fn settle(&self) {
        tokio::time::sleep(Duration::from_millis(300)).await;
    }

    /// I canali di una chiamata di `acme`: chi chiama è 100, alla gamba
    /// risponde 101 (`BRIDGEPEER` del `;2`).
    fn phone_channels(&self) {
        self.ari
            .add_channel(live(U, NAME, "Up", "yggdrasil-calls,dial,acme"));
        self.ari
            .add_channel(live(LEG, LEG_NAME, "Up", "yggdrasil-calls,leg,acme"));
        self.ari.add_channel(live(LEG2, LEG2_NAME, "Up", ""));
        self.ari.add_channel(live(PEER, PEER_NAME, "Up", ""));
        self.ari.set_var(LEG2, "BRIDGEPEER", PEER_NAME);
    }

    /// Chiamata di 100 risposta da 101, registrata.
    async fn talking(&self) {
        self.phone_channels();
        self.start_named(U, NAME, "dial,acme");
        self.wait_for(&format!("dial {LEG} {U}")).await;
        self.start_named(LEG, LEG_NAME, "leg,acme");
        self.wait_until(
            || self.registry.by_linkedid(LINKEDID).is_some(),
            "registro in squillo",
        )
        .await;
        self.answered(LEG);
        self.wait_until(
            || {
                self.registry
                    .by_linkedid(LINKEDID)
                    .is_some_and(|c| c.answered)
            },
            "registro risposto",
        )
        .await;
        self.wait_for(&format!("setvar {U} SHARED(YGG_SC_RESULT)=ANSWER,16"))
            .await;
    }

    fn request(
        &self,
        tenant: &str,
        extension: Option<&str>,
        command: Command,
        deadline: Instant,
    ) -> oneshot::Receiver<Result<(), CommandError>> {
        let (reply, receiver) = oneshot::channel();
        self.link
            .send(ControlMessage::Command(ControlRequest {
                tenant: tenant.to_string(),
                call_id: LINKEDID.to_string(),
                extension: extension.map(str::to_string),
                command,
                deadline,
                reply,
            }))
            .unwrap();
        receiver
    }

    /// Comando su `LINKEDID` di `acme` per conto di `extension`.
    async fn command(&self, extension: &str, command: Command) -> Result<(), Option<CommandError>> {
        let mut receiver = self.request(
            "acme",
            Some(extension),
            command,
            Instant::now() + REQUEST_TTL,
        );
        reply_within(&mut receiver).await
    }

    /// Click-to-call di `extension` verso [`EXTERNAL`]: l'`id`.
    async fn click_to_call(&self, extension: &str) -> Result<String, Option<CommandError>> {
        let (reply, mut receiver) = oneshot::channel();
        self.link
            .send(ControlMessage::Originate(OriginateRequest {
                tenant: "acme".to_string(),
                extension: extension.to_string(),
                to: EXTERNAL.to_string(),
                deadline: Instant::now() + REQUEST_TTL,
                reply,
            }))
            .unwrap();
        reply_within(&mut receiver).await
    }

    /// Ogni marcatore va all'app degli eventi, con variabili note e senza
    /// numeri esterni né CallerID.
    fn assert_markers_clean(&self) {
        for (name, application, _, vars) in self.ari.user_events() {
            assert_eq!(name, "YggStep");
            assert_eq!(application, "yggdrasil");
            for (key, value) in &vars {
                assert!(
                    ["kind", "party", "from", "extension", "mode"].contains(&key.as_str()),
                    "{key}"
                );
                assert!(
                    ![EXTERNAL, CALLER_NUMBER, CALLER_NAME].contains(&value.as_str()),
                    "{key}={value}"
                );
            }
        }
    }

    fn marker(&self, kind: &str) -> (String, BTreeMap<String, String>) {
        self.ari
            .user_events()
            .into_iter()
            .rev()
            .find(|(_, _, _, vars)| vars.get("kind").map(String::as_str) == Some(kind))
            .map(|(_, _, source, vars)| (source, vars))
            .unwrap_or_else(|| panic!("manca il marcatore {kind}"))
    }
}

fn vars(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    pairs
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

#[tokio::test]
async fn party_resolution() {
    let ari = Fake::default();
    let astdb = Memory::default();
    let session = CallSession::resumed(U, U, "acme", LEG, true);
    ari.add_channel(live(U, NAME, "Up", ""));
    ari.add_channel(live(LEG, LEG_NAME, "Up", ""));
    ari.add_channel(live(LEG2, LEG2_NAME, "Up", ""));
    let resolve = |channel: &'static str| {
        let ari = &ari;
        let astdb = &astdb;
        let session = &session;
        async move { resolve_party(ari, Some(astdb as &dyn AstDb), "acme", channel, session).await }
    };

    // Telefono dell'interno.
    ari.add_channel(live("c1", "PJSIP/acme-101-00000011", "Up", ""));
    assert_eq!(resolve("c1").await.as_deref(), Some("101"));
    // Postazione occupata da 101, confermata.
    ari.add_channel(live("c2", "PJSIP/acme-201-00000012", "Up", ""));
    astdb.put_now("ygg/acme/hotdesk", "201", "101");
    astdb.put_now("ygg/acme/at", "101", "201");
    assert_eq!(resolve("c2").await.as_deref(), Some("101"));
    // Postazione con l'occupazione non confermata: nessuno.
    ari.add_channel(live("c2b", "PJSIP/acme-202-00000013", "Up", ""));
    astdb.put_now("ygg/acme/hotdesk", "202", "103");
    astdb.put_now("ygg/acme/at", "103", "299");
    assert_eq!(resolve("c2b").await, None);
    // Trunk, e un interno di `acme-100` (slug prefisso) visto da `acme`.
    ari.add_channel(live("c3", "PJSIP/acme-provider-00000014", "Up", ""));
    assert_eq!(resolve("c3").await, None);
    ari.add_channel(live("c3b", "PJSIP/acme-100-101-00000015", "Up", ""));
    assert_eq!(resolve("c3b").await, None);
    // Cellulare dell'interno.
    ari.add_channel(live(
        "c4",
        "Local/0612345679@tenant-acme-mob_101-00000016;1",
        "Up",
        "",
    ));
    assert_eq!(resolve("c4").await.as_deref(), Some("101"));
    // `;1` con il `;2` che ha risposto: un passo.
    ari.add_channel(live(
        "c5",
        "Local/102@tenant-acme-rg_vendite-00000017;1",
        "Up",
        "",
    ));
    ari.add_channel(live(
        "c5-2",
        "Local/102@tenant-acme-rg_vendite-00000017;2",
        "Up",
        "",
    ));
    ari.add_channel(live("c6", "PJSIP/acme-102-00000002", "Up", ""));
    ari.set_var("c5-2", "BRIDGEPEER", "PJSIP/acme-102-00000002");
    assert_eq!(resolve("c5").await.as_deref(), Some("102"));
    // La gamba che squilla: il `;2` ha il `BRIDGEPEER` del `;1`, cioè chi
    // chiama, un canale della stessa sessione (V5).
    ari.set_var(LEG2, "BRIDGEPEER", NAME);
    assert_eq!(resolve(LEG).await, None);
    // `BRIDGEPEER` di un canale che non c'è più.
    ari.set_var(LEG2, "BRIDGEPEER", "PJSIP/acme-104-00000099");
    assert_eq!(resolve(LEG).await, None);
    // `BRIDGEPEER` mai scritto (REFER, il `;2` richiama): 404.
    ari.missing(LEG2, "BRIDGEPEER");
    assert_eq!(resolve(LEG).await, None);
    // Catene di `Local`: quattro letture bastano, cinque no.
    for i in 1..=5 {
        let one = format!("Local/x@tenant-acme-rg_c{i}-0000002{i};1");
        let two = format!("Local/x@tenant-acme-rg_c{i}-0000002{i};2");
        ari.add_channel(live(&format!("l{i}"), &one, "Up", ""));
        ari.add_channel(live(&format!("l{i}-2"), &two, "Up", ""));
        let next = if i == 5 {
            "PJSIP/acme-103-00000030".to_string()
        } else {
            format!("Local/x@tenant-acme-rg_c{}-0000002{};1", i + 1, i + 1)
        };
        ari.set_var(&format!("l{i}-2"), "BRIDGEPEER", &next);
    }
    ari.add_channel(live("p3", "PJSIP/acme-103-00000030", "Up", ""));
    assert_eq!(resolve("l2").await.as_deref(), Some("103"));
    assert_eq!(resolve("l1").await, None);

    // Gamba d'anello: l'interno del click-to-call, senza chiamate ARI.
    let mut c2c = CallSession::new();
    let _ = c2c.on(Input::Originate {
        slug: "acme".to_string(),
        extension: "105".to_string(),
        to: EXTERNAL.to_string(),
        id: "ygg-c2c-0123456789abcdef".to_string(),
    });
    ari.fail("channels", 500, 1);
    assert_eq!(
        resolve_party(
            &ari,
            Some(&astdb as &dyn AstDb),
            "acme",
            "ygg-c2c-0123456789abcdef",
            &c2c
        )
        .await
        .as_deref(),
        Some("105")
    );
}

#[test]
fn marker_vars_drop_numbers() {
    let out = marker_vars(
        "api_transfer",
        &[
            ("from", EXTERNAL.to_string()),
            ("mode", "blind".to_string()),
            ("to", EXTERNAL.to_string()),
        ],
        &["101"],
    );
    assert_eq!(
        out,
        vars(&[("kind", "api_transfer"), ("from", ""), ("mode", "blind")])
    );
    let out = marker_vars("api_hold", &[("party", "101".to_string())], &["101"]);
    assert_eq!(out, vars(&[("kind", "api_hold"), ("party", "101")]));
}

#[test]
fn dial_progress_parsed() {
    let message = parse_stasis_event(
        r#"{"type":"Dial","peer":{"id":"ygg-leg-1"},"caller":{"id":"ygg-c2c-1"},"dialstatus":"PROGRESS"}"#,
    )
    .unwrap();
    assert_eq!(message.channel, "ygg-leg-1");
    assert_eq!(
        message.event,
        StasisEvent::Progress {
            channel: "ygg-leg-1".to_string()
        }
    );
    assert!(
        parse_stasis_event(r#"{"type":"Dial","peer":{"id":"x"},"dialstatus":"RINGING"}"#).is_none()
    );
}

#[tokio::test]
async fn command_routed_by_linkedid_and_tenant() {
    let h = harness().await;
    h.talking().await;
    assert_eq!(h.command("100", Command::Hangup).await, Ok(()));
    assert!(h.ari.has(&format!("hangup {LEG}")));
    assert!(h.ari.has(&format!("hangup {U}")));
    assert!(h.ari.has(&format!("destroy {BRIDGE}")));
    assert!(h.registry.calls_of("acme").is_empty());
    // Chi chiama non torna nel dialplan.
    assert!(!h.ari.actions().iter().any(|a| a.starts_with("continue")));
}

#[tokio::test]
async fn other_tenant_not_found() {
    let h = harness().await;
    h.talking().await;
    let before = h.ari.actions();
    let mut receiver = h.request(
        "acme-100",
        Some("100"),
        Command::Hangup,
        Instant::now() + REQUEST_TTL,
    );
    assert_eq!(
        reply_within(&mut receiver).await,
        Err(Some(CommandError::NotFound))
    );
    h.settle().await;
    assert_eq!(h.ari.actions(), before);
    assert!(h.registry.by_linkedid(LINKEDID).is_some());
}

#[tokio::test]
async fn prefix_slug_not_found() {
    let h = harness().await;
    // Chiamata di `acme-100`; la richiesta arriva da `acme`.
    h.start_named(U, "PJSIP/acme-100-100-00000001", "dial,acme-100");
    h.wait_for(&format!("dial {LEG} {U}")).await;
    h.wait_until(|| h.registry.calls_of("acme-100").len() == 1, "registro")
        .await;
    let before = h.ari.actions();
    let mut receiver = h.request("acme", None, Command::Hangup, Instant::now() + REQUEST_TTL);
    assert_eq!(
        reply_within(&mut receiver).await,
        Err(Some(CommandError::NotFound))
    );
    h.settle().await;
    assert_eq!(h.ari.actions(), before);
}

#[tokio::test]
async fn phone_call_registered_while_ringing() {
    let h = harness().await;
    h.phone_channels();
    h.start_named(U, NAME, "dial,acme");
    h.wait_for(&format!("dial {LEG} {U}")).await;
    h.wait_until(|| h.registry.by_linkedid(LINKEDID).is_some(), "registro")
        .await;
    let call = h.registry.by_linkedid(LINKEDID).unwrap();
    assert!(!call.answered);
    assert_eq!(call.state, ControlState::Ringing);
    assert_eq!(call.origin, CallOrigin::Phone);
    // Riaggancio mentre squilla: chi chiama si chiude, nessun `continue`.
    assert_eq!(h.command("100", Command::Hangup).await, Ok(()));
    assert!(h.ari.has(&format!("hangup {U}")));
    assert!(!h.ari.actions().iter().any(|a| a.starts_with("continue")));
    // Prima della risposta l'attesa non vale.
    assert_eq!(
        h.command("100", Command::Hold).await,
        Err(Some(CommandError::NotFound))
    );
}

#[tokio::test]
async fn click_to_call_end_to_end_with_fake() {
    let h = harness().await;
    let id = h.click_to_call("100").await.unwrap();
    let k = id.strip_prefix("ygg-c2c-").unwrap();
    assert_eq!(k.len(), 16);
    assert!(k.bytes().all(|b| b.is_ascii_hexdigit()));
    let bridge = format!("ygg-call-{id}");
    let leg = format!("ygg-leg-{id}");
    // Originate e marcatore, con l'app degli eventi.
    assert_eq!(
        h.ari.actions(),
        [
            "originate Local/100@tenant-acme-sys_c2cring/n".to_string(),
            format!("user_event YggStep {id}"),
        ]
    );
    let originated = h.ari.originated.lock().unwrap()[0].clone();
    assert_eq!(originated.channel_id.as_deref(), Some(id.as_str()));
    assert_eq!(
        originated.other_channel_id.as_deref(),
        Some(format!("{id}-2").as_str())
    );
    assert_eq!(originated.app, "yggdrasil-calls");
    assert_eq!(originated.app_args, ["c2c", "acme"]);
    assert_eq!(originated.formats.as_deref(), Some("alaw,ulaw"));
    assert_eq!(originated.timeout_s, 30);
    assert_eq!(
        h.marker("click_to_call").1,
        vars(&[("kind", "click_to_call"), ("extension", "100")])
    );
    let call = h.registry.by_linkedid(&id).unwrap();
    assert_eq!(call.origin, CallOrigin::ClickToCall);
    assert_eq!(call.state, ControlState::Ringing);
    assert!(!call.answered);
    assert_eq!(call.bridge_id, bridge);

    // L'interno risponde: bridge, gamba, tono prima del `dial`.
    h.start_named(
        &id,
        "Local/100@tenant-acme-sys_c2cring-00000001;1",
        "c2c,acme",
    );
    h.wait_for(&format!("dial {leg} {id}")).await;
    let actions = h.ari.actions();
    assert_eq!(
        actions[2..],
        [
            format!("bridge {bridge} mixing"),
            format!("add {bridge} {id}"),
            format!("create Local/{EXTERNAL}@tenant-acme-sys_cmdas_100/n"),
            format!("add {bridge} {leg}"),
            format!("play {id} ygg-tone-{id}-1 tone:425/1000,0/4000"),
            format!("dial {leg} {id}"),
        ]
    );
    // Il 183 della destinazione ferma il tono.
    h.progress(&leg);
    h.wait_for(&format!("stop_playback ygg-tone-{id}-1")).await;
    h.answered(&leg);
    h.wait_until(
        || h.registry.by_linkedid(&id).is_some_and(|c| c.answered),
        "risposta",
    )
    .await;
    let call = h.registry.by_linkedid(&id).unwrap();
    assert_eq!(call.state, ControlState::Talking);
    h.assert_markers_clean();
}

#[tokio::test]
async fn click_to_call_extension_no_answer_unregisters() {
    let h = harness().await;
    let id = h.click_to_call("100").await.unwrap();
    // L'originate fallisce dopo: il `;1` sparisce senza Stasis.
    h.destroyed(&id);
    h.wait_until(|| h.registry.by_linkedid(&id).is_none(), "registro vuoto")
        .await;
}

#[tokio::test]
async fn click_to_call_originate_refused() {
    let h = harness().await;
    h.ari.fail("originate_to_app", 400, 1);
    assert_eq!(
        h.click_to_call("100").await,
        Err(Some(CommandError::Unavailable))
    );
    assert!(h.registry.calls_of("acme").is_empty());
}

#[tokio::test]
async fn hold_resume_with_fake() {
    let h = harness().await;
    h.talking().await;
    let start = h.ari.actions().len();
    assert_eq!(h.command("100", Command::Hold).await, Ok(()));
    assert_eq!(
        h.ari.actions()[start..],
        [
            format!("remove {BRIDGE} {LEG}"),
            format!("bridge {HOLD} holding"),
            format!("add {HOLD} {LEG}"),
            format!("bridge_moh {HOLD}"),
            format!("user_event YggStep {LEG}"),
        ]
    );
    assert_eq!(
        h.marker("api_hold").1,
        vars(&[("kind", "api_hold"), ("party", "100")])
    );
    let call = h.registry.by_linkedid(LINKEDID).unwrap();
    assert_eq!(call.held_by.as_deref(), Some("100"));
    // Stesso interno: nulla da fare; l'altro lato: in attesa.
    assert_eq!(h.command("100", Command::Hold).await, Ok(()));
    assert_eq!(
        h.command("101", Command::Hold).await,
        Err(Some(CommandError::AlreadyHeld))
    );
    assert_eq!(
        h.command("107", Command::Hold).await,
        Err(Some(CommandError::NotAParty))
    );

    // Ripresa dall'altro lato: al contrario, musica fermata prima.
    let start = h.ari.actions().len();
    assert_eq!(h.command("101", Command::Resume).await, Ok(()));
    assert_eq!(
        h.ari.actions()[start..],
        [
            format!("bridge_unmoh {HOLD}"),
            format!("remove {HOLD} {LEG}"),
            format!("add {BRIDGE} {LEG}"),
            format!("user_event YggStep {U}"),
        ]
    );
    assert_eq!(
        h.marker("api_resume").1,
        vars(&[("kind", "api_resume"), ("party", "101")])
    );
    assert_eq!(h.registry.by_linkedid(LINKEDID).unwrap().held_by, None);
    assert_eq!(
        h.command("101", Command::Resume).await,
        Err(Some(CommandError::NotHeld))
    );
    // Seconda attesa: il bridge d'attesa c'è già.
    assert_eq!(h.command("101", Command::Hold).await, Ok(()));
    let creations = h
        .ari
        .actions()
        .iter()
        .filter(|a| a.starts_with(&format!("bridge {HOLD}")))
        .count();
    assert_eq!(creations, 1);
    assert_eq!(
        h.registry.by_linkedid(LINKEDID).unwrap().held_by.as_deref(),
        Some("101")
    );
    // Il riaggancio distrugge anche il bridge d'attesa.
    assert_eq!(h.command("100", Command::Hangup).await, Ok(()));
    assert!(h.ari.has(&format!("destroy {HOLD}")));
    h.assert_markers_clean();
}

#[tokio::test]
async fn blind_transfer_events_in_any_order() {
    for end_first in [true, false] {
        let h = harness().await;
        h.talking().await;
        let start = h.ari.actions().len();
        // 101 (il chiamato) trasferisce chi chiama verso il numero esterno.
        let blind = Command::Transfer {
            to: EXTERNAL.to_string(),
            mode: TransferMode::Blind,
        };
        assert_eq!(h.command("101", blind).await, Ok(()));
        assert_eq!(
            h.ari.actions()[start..],
            [
                format!("hangup {LEG}"),
                format!("create Local/{EXTERNAL}@tenant-acme-sys_cmdtr_101/n"),
                format!("add {BRIDGE} {CNS}"),
                format!("user_event YggStep {U}"),
                format!("play {U} ygg-tone-{U}-1 tone:425/1000,0/4000"),
                format!("dial {CNS} {U}"),
            ]
        );
        assert_eq!(
            h.marker("api_transfer").1,
            vars(&[("kind", "api_transfer"), ("from", "101"), ("mode", "blind")])
        );
        let created = h.ari.created.lock().unwrap().last().cloned().unwrap();
        assert_eq!(created.channel_id, CNS);
        assert_eq!(created.other_channel_id, format!("{CNS}-2"));
        assert_eq!(created.originator.as_deref(), Some(U));
        assert_eq!(
            h.registry.by_linkedid(LINKEDID).unwrap().state,
            ControlState::Transferring
        );
        if end_first {
            h.destroyed(LEG);
            h.start_named(
                CNS,
                "Local/x@tenant-acme-sys_cmdtr_101-00000003;1",
                "leg,acme",
            );
        } else {
            h.start_named(
                CNS,
                "Local/x@tenant-acme-sys_cmdtr_101-00000003;1",
                "leg,acme",
            );
            h.destroyed(LEG);
        }
        h.settle().await;
        assert!(!h.ari.has(&format!("hangup {U}")), "{end_first}");
        assert!(!h.ari.has(&format!("hangup {CNS}")), "{end_first}");
        assert!(h.registry.by_linkedid(LINKEDID).is_some());
        h.answered(CNS);
        h.wait_until(
            || {
                h.registry
                    .by_linkedid(LINKEDID)
                    .is_some_and(|c| c.state == ControlState::Talking)
            },
            "conversazione",
        )
        .await;
        assert!(h.ari.has(&format!("stop_playback ygg-tone-{U}-1")));
        let call = h.registry.by_linkedid(LINKEDID).unwrap();
        assert_eq!(call.leg_channel, CNS);
        h.assert_markers_clean();
    }
}

#[tokio::test]
async fn attended_transfer_complete_with_fake() {
    let h = harness().await;
    h.talking().await;
    let attended = Command::Transfer {
        to: "102".to_string(),
        mode: TransferMode::Attended,
    };
    assert_eq!(h.command("100", attended).await, Ok(()));
    assert!(h.ari.has("create Local/102@tenant-acme-sys_cmdas_100/n"));
    assert!(h.ari.has(&format!("dial {CNS} {U}")));
    let call = h.registry.by_linkedid(LINKEDID).unwrap();
    assert_eq!(call.state, ControlState::Consulting);
    assert_eq!(call.held_by.as_deref(), Some("100"));
    assert_eq!(call.consultation, Some(("102".to_string(), false)));
    // Un secondo trasferimento non vale.
    let again = Command::Transfer {
        to: "103".to_string(),
        mode: TransferMode::Attended,
    };
    assert_eq!(
        h.command("100", again).await,
        Err(Some(CommandError::TransferInProgress))
    );
    h.answered(CNS);
    h.wait_until(
        || {
            h.registry
                .by_linkedid(LINKEDID)
                .and_then(|c| c.consultation)
                == Some(("102".to_string(), true))
        },
        "consultazione risposta",
    )
    .await;
    // Completamento: chi agisce si chiude (Proceed), il trasferito torna.
    let start = h.ari.actions().len();
    assert_eq!(h.command("100", Command::Complete).await, Ok(()));
    let actions = h.ari.actions()[start..].to_vec();
    assert_eq!(actions[0], format!("hangup {U}"));
    assert!(actions.contains(&format!("add {BRIDGE} {LEG}")));
    assert_eq!(
        h.marker("api_transfer").1,
        vars(&[
            ("kind", "api_transfer"),
            ("from", "100"),
            ("mode", "attended")
        ])
    );
    assert_eq!(
        h.marker("api_resume").1,
        vars(&[("kind", "api_resume"), ("party", "100")])
    );
    let call = h.registry.by_linkedid(LINKEDID).unwrap();
    assert_eq!(call.state, ControlState::Talking);
    assert_eq!(call.held_by, None);
    assert_eq!(call.consultation, None);
    assert_eq!(call.caller_channel, CNS);
    h.assert_markers_clean();
}

/// Assistito aperto da 100 verso 102, con la consultazione risposta.
async fn consulting(h: &Harness) {
    h.talking().await;
    let attended = Command::Transfer {
        to: "102".to_string(),
        mode: TransferMode::Attended,
    };
    assert_eq!(h.command("100", attended).await, Ok(()));
    h.answered(CNS);
    h.wait_until(
        || {
            h.registry
                .by_linkedid(LINKEDID)
                .and_then(|c| c.consultation)
                == Some(("102".to_string(), true))
        },
        "consultazione risposta",
    )
    .await;
}

#[tokio::test]
async fn complete_acts_for_holder_whoever_asks() {
    // Il trasferito chiede il completamento: agisce comunque chi ha aperto.
    let h = harness().await;
    consulting(&h).await;
    assert_eq!(h.command("101", Command::Complete).await, Ok(()));
    assert!(h.ari.has(&format!("hangup {U}")));
    assert_eq!(
        h.marker("api_transfer").1,
        vars(&[
            ("kind", "api_transfer"),
            ("from", "100"),
            ("mode", "attended")
        ])
    );
    assert_eq!(
        h.marker("api_resume").1,
        vars(&[("kind", "api_resume"), ("party", "100")])
    );
    h.assert_markers_clean();
}

#[tokio::test]
async fn complete_without_extension_acts_for_holder() {
    let h = harness().await;
    consulting(&h).await;
    let mut receiver = h.request(
        "acme",
        None,
        Command::Complete,
        Instant::now() + REQUEST_TTL,
    );
    assert_eq!(reply_within(&mut receiver).await, Ok(()));
    assert_eq!(
        h.marker("api_transfer").1,
        vars(&[
            ("kind", "api_transfer"),
            ("from", "100"),
            ("mode", "attended")
        ])
    );
    assert_eq!(
        h.marker("api_resume").1,
        vars(&[("kind", "api_resume"), ("party", "100")])
    );
}

#[tokio::test]
async fn cancel_acts_for_holder_whoever_asks() {
    for extension in [None, Some("101")] {
        let h = harness().await;
        consulting(&h).await;
        let mut receiver = h.request(
            "acme",
            extension,
            Command::Cancel,
            Instant::now() + REQUEST_TTL,
        );
        assert_eq!(reply_within(&mut receiver).await, Ok(()), "{extension:?}");
        assert!(h.ari.has(&format!("hangup {CNS}")));
        assert_eq!(
            h.marker("api_resume").1,
            vars(&[("kind", "api_resume"), ("party", "100")]),
            "{extension:?}"
        );
        assert_eq!(h.registry.by_linkedid(LINKEDID).unwrap().held_by, None);
    }
}

#[tokio::test]
async fn resume_tolerates_side_already_in_main() {
    let h = harness().await;
    h.talking().await;
    assert_eq!(h.command("100", Command::Hold).await, Ok(()));
    // 409: il lato è già nel bridge principale.
    h.ari.fail("add_to_bridge", 409, 1);
    assert_eq!(h.command("100", Command::Resume).await, Ok(()));
    let call = h.registry.by_linkedid(LINKEDID).unwrap();
    assert_eq!(call.held_by, None);
    assert_eq!(call.state, ControlState::Talking);
    assert!(!h.ari.has(&format!("hangup {U}")));
}

#[tokio::test]
async fn automatic_cancel_marker_has_holder() {
    let h = harness().await;
    h.talking().await;
    let attended = Command::Transfer {
        to: "102".to_string(),
        mode: TransferMode::Attended,
    };
    assert_eq!(h.command("100", attended).await, Ok(()));
    // La consultazione esce da sola: annullamento automatico.
    h.destroyed(CNS);
    h.wait_until(
        || {
            h.registry
                .by_linkedid(LINKEDID)
                .is_some_and(|c| c.state == ControlState::Talking)
        },
        "annullamento",
    )
    .await;
    assert_eq!(
        h.marker("api_resume").1,
        vars(&[("kind", "api_resume"), ("party", "100")])
    );
    assert!(h.ari.has(&format!("hangup {CNS}")));
    assert!(h.ari.bridge(BRIDGE).unwrap().contains(&LEG.to_string()));
    assert!(h.ari.bridge(HOLD).unwrap().is_empty());
}

#[tokio::test]
async fn ari_error_mid_command_never_isolates() {
    let h = harness().await;
    h.talking().await;
    h.ari.fail("add_to_bridge", 500, 1);
    assert_eq!(
        h.command("100", Command::Hold).await,
        Err(Some(CommandError::Unavailable))
    );
    // Il lato torna nel bridge principale; nessuna musica rimasta accesa.
    assert_eq!(h.ari.bridge(BRIDGE).unwrap(), [U, LEG]);
    assert!(h.ari.last(&format!("add {BRIDGE} {LEG}")) > h.ari.last(&format!("add {HOLD} {LEG}")));
    assert!(!h.ari.has(&format!("bridge_moh {HOLD}")));
    assert!(!h.ari.has(&format!("hangup {U}")));
    let call = h.registry.by_linkedid(LINKEDID).unwrap();
    assert_eq!(call.held_by, None);
    assert_eq!(call.state, ControlState::Talking);
    // Il comando dopo funziona.
    assert_eq!(h.command("100", Command::Hold).await, Ok(()));
}

#[tokio::test]
async fn session_reply_timeout() {
    let h = harness().await;
    h.talking().await;
    h.ari.block("remove_from_bridge");
    tokio::time::pause();
    let started = Instant::now();
    assert_eq!(h.command("100", Command::Hold).await, Err(None));
    assert!(started.elapsed() >= Duration::from_secs(5));
}

#[tokio::test]
async fn expired_command_skipped() {
    let h = harness().await;
    h.talking().await;
    // Un comando lento tiene la sessione; il riaggancio dietro scade in coda.
    h.ari.block("remove_from_bridge");
    let mut slow = h.request(
        "acme",
        Some("100"),
        Command::Hold,
        Instant::now() + REQUEST_TTL,
    );
    h.wait_for(&format!("remove {BRIDGE} {LEG}")).await;
    let mut late = h.request(
        "acme",
        Some("100"),
        Command::Hangup,
        Instant::now() + Duration::from_millis(100),
    );
    tokio::time::sleep(Duration::from_millis(200)).await;
    h.ari.unblock("remove_from_bridge");
    assert_eq!(reply_within(&mut slow).await, Ok(()));
    assert_eq!(
        reply_within(&mut late).await,
        Err(Some(CommandError::Unavailable))
    );
    h.settle().await;
    assert!(!h.ari.has(&format!("hangup {U}")));
    assert!(!h.ari.has(&format!("hangup {LEG}")));
    let call = h.registry.by_linkedid(LINKEDID).unwrap();
    assert_eq!(call.state, ControlState::Talking);
    assert_eq!(call.held_by.as_deref(), Some("100"));
}

#[tokio::test]
async fn expired_command_makes_no_ari_calls() {
    let h = harness().await;
    h.talking().await;
    let before = h.ari.actions();
    let mut receiver = h.request(
        "acme",
        Some("100"),
        Command::Hangup,
        Instant::now() - Duration::from_millis(1),
    );
    assert_eq!(
        reply_within(&mut receiver).await,
        Err(Some(CommandError::Unavailable))
    );
    h.settle().await;
    assert_eq!(h.ari.actions(), before);
    let call = h.registry.by_linkedid(LINKEDID).unwrap();
    assert_eq!(call.state, ControlState::Talking);
}

#[tokio::test]
async fn c2c_start_without_session_hung_up() {
    let h = harness().await;
    h.start_named(
        "ygg-c2c-0123456789abcdef",
        "Local/100@tenant-acme-sys_c2cring-00000001;1",
        "c2c,acme",
    );
    h.wait_for("hangup ygg-c2c-0123456789abcdef").await;
    h.settle().await;
    assert_eq!(h.ari.actions(), ["hangup ygg-c2c-0123456789abcdef"]);
}

#[tokio::test]
async fn reconcile_resumes_held_party() {
    let h = harness().await;
    h.phone_channels();
    h.ari.add_bridge(BRIDGE, &[U]);
    h.ari.add_bridge(HOLD, &[LEG]);
    h.connected();
    h.wait_until(|| h.registry.by_linkedid(LINKEDID).is_some(), "registro")
        .await;
    h.settle().await;
    assert_eq!(
        h.ari.actions()[..5],
        [
            format!("bridge_unmoh {HOLD}"),
            format!("remove {HOLD} {LEG}"),
            format!("add {BRIDGE} {LEG}"),
            format!("user_event YggStep {LEG}"),
            format!("destroy {HOLD}"),
        ]
    );
    assert_eq!(
        h.marker("api_resume").1,
        vars(&[("kind", "api_resume"), ("party", "")])
    );
    let call = h.registry.by_linkedid(LINKEDID).unwrap();
    assert_eq!(call.state, ControlState::Talking);
    assert_eq!(call.held_by, None);
    // La sessione ricostruita accetta subito i comandi.
    assert_eq!(h.command("100", Command::Hold).await, Ok(()));
    assert!(h.ari.has(&format!("bridge {HOLD} holding")));
}

#[tokio::test]
async fn reconcile_cancels_interrupted_consultation() {
    let h = harness().await;
    h.phone_channels();
    h.ari.add_channel(live(
        CNS,
        "Local/102@tenant-acme-sys_cmdas_100-00000003;1",
        "Up",
        "yggdrasil-calls,leg,acme",
    ));
    h.ari.add_bridge(BRIDGE, &[U, CNS]);
    h.ari.add_bridge(HOLD, &[LEG]);
    h.connected();
    h.wait_until(|| h.registry.by_linkedid(LINKEDID).is_some(), "registro")
        .await;
    h.settle().await;
    assert!(h.ari.has(&format!("hangup {CNS}")));
    assert!(h.ari.has(&format!("add {BRIDGE} {LEG}")));
    assert!(!h.ari.has(&format!("hangup {U}")));
    assert!(!h.ari.has(&format!("hangup {LEG}")));
    let call = h.registry.by_linkedid(LINKEDID).unwrap();
    assert_eq!(call.caller_channel, U);
    assert_eq!(call.leg_channel, LEG);
    assert!(call.answered);
}

#[tokio::test]
async fn reconcile_held_party_not_back_is_closed() {
    // Il canale non rientra nel principale: chiuso, mai isolato.
    let h = harness().await;
    h.phone_channels();
    h.ari.add_bridge(BRIDGE, &[U]);
    h.ari.add_bridge(HOLD, &[LEG]);
    h.ari.fail("add_to_bridge", 500, 1);
    h.connected();
    h.wait_for(&format!("destroy {HOLD}")).await;
    h.settle().await;
    assert!(h.ari.last(&format!("hangup {LEG}")) < h.ari.last(&format!("destroy {HOLD}")));
    assert!(h.ari.user_events().is_empty());
}

#[tokio::test]
async fn reconcile_hold_bridge_without_main() {
    let h = harness().await;
    h.phone_channels();
    h.ari.add_bridge(HOLD, &[LEG]);
    h.ari.add_bridge("ygg-hold-1795506737.9", &[]);
    h.connected();
    h.wait_for("destroy ygg-hold-1795506737.9").await;
    h.wait_for(&format!("destroy {HOLD}")).await;
    assert!(h.ari.has(&format!("hangup {LEG}")));
    assert!(!h.ari.has(&format!("add {BRIDGE} {LEG}")));
    assert!(h.registry.calls_of("acme").is_empty());
}

#[tokio::test]
async fn reconcile_c2c_ring_without_bridge() {
    let h = harness().await;
    let id = "ygg-c2c-0123456789abcdef";
    h.ari.add_channel(live(
        id,
        "Local/100@tenant-acme-sys_c2cring-00000001;1",
        "Up",
        "yggdrasil-calls,c2c,acme",
    ));
    h.ari.add_channel(live(
        &format!("{id}-2"),
        "Local/100@tenant-acme-sys_c2cring-00000001;2",
        "Up",
        "",
    ));
    h.connected();
    h.wait_for(&format!("hangup {id}")).await;
    h.settle().await;
    assert_eq!(h.ari.actions(), [format!("hangup {id}")]);
}

#[tokio::test]
async fn reconcile_cns_like_leg() {
    let h = harness().await;
    // Consultazione fuori dai bridge e senza sessione: il `;1` si chiude,
    // il `;2` mai.
    h.ari.add_channel(live(
        CNS,
        "Local/102@tenant-acme-sys_cmdas_100-00000003;1",
        "Ringing",
        "yggdrasil-calls,leg,acme",
    ));
    h.ari.add_channel(live(
        &format!("{CNS}-2"),
        "Local/102@tenant-acme-sys_cmdas_100-00000003;2",
        "Ringing",
        "yggdrasil-calls,leg,acme",
    ));
    // Un cieco in squillo: chi è rimasto e la consultazione che squilla.
    let other = "1795506737.7";
    let cns = "ygg-cns-1795506737.7-1";
    h.ari.add_channel(live(
        other,
        "PJSIP/acme-103-00000007",
        "Up",
        "yggdrasil-calls,dial,acme",
    ));
    h.ari.add_channel(live(
        cns,
        "Local/x@tenant-acme-sys_cmdtr_101-00000008;1",
        "Ringing",
        "yggdrasil-calls,leg,acme",
    ));
    h.ari.add_bridge("ygg-call-1795506737.7", &[other, cns]);
    h.connected();
    h.wait_for(&format!("hangup {CNS}")).await;
    h.settle().await;
    assert!(!h.ari.has(&format!("hangup {CNS}-2")));
    // La consultazione che squilla vale come la gamba che squilla.
    let call = h
        .registry
        .calls_of("acme")
        .into_iter()
        .find(|c| c.bridge_id == "ygg-call-1795506737.7")
        .unwrap();
    assert!(!call.answered);
    assert_eq!(call.state, ControlState::Ringing);
    assert_eq!(call.leg_channel, cns);
    // Dopo un trasferimento fatto da chi chiama restano gamba e
    // consultazione, nessun canale fuori dal server: la consultazione fa da
    // chi chiama.
    h.ari.add_channel(live(
        "ygg-leg-1795506737.8",
        "Local/1795506737.8@tenant-acme-sys_dleg-00000009;1",
        "Up",
        "yggdrasil-calls,leg,acme",
    ));
    h.ari.add_channel(live(
        "ygg-cns-1795506737.8-1",
        "Local/102@tenant-acme-sys_cmdas_100-00000010;1",
        "Up",
        "yggdrasil-calls,leg,acme",
    ));
    h.ari.add_bridge(
        "ygg-call-1795506737.8",
        &["ygg-leg-1795506737.8", "ygg-cns-1795506737.8-1"],
    );
    h.connected();
    h.wait_until(
        || {
            h.registry
                .calls_of("acme")
                .iter()
                .any(|c| c.bridge_id == "ygg-call-1795506737.8")
        },
        "sessione ricostruita",
    )
    .await;
    let call = h
        .registry
        .calls_of("acme")
        .into_iter()
        .find(|c| c.bridge_id == "ygg-call-1795506737.8")
        .unwrap();
    assert!(call.answered);
    assert_eq!(call.caller_channel, "ygg-cns-1795506737.8-1");
    assert_eq!(call.leg_channel, "ygg-leg-1795506737.8");
    assert!(!h.ari.has("hangup ygg-leg-1795506737.8"));
    assert!(!h.ari.has("hangup ygg-cns-1795506737.8-1"));
    // La consultazione non è in un `Dial`: nessun esito `ANSWER` su di lei
    // (scritto prima della registrazione, che è già avvenuta).
    let actions = h.ari.actions();
    assert!(
        !actions
            .iter()
            .any(|a| a.starts_with("setvar ygg-cns-1795506737.8-1 ")),
        "{actions:?}"
    );
}

#[tokio::test]
async fn reconcile_c2c_ring_alone_in_bridge() {
    // Il `;1` d'anello rimasto solo nel bridge (destinazione uscita mentre
    // il server era giù) non aspetta esiti: si chiude con il bridge, senza
    // `continue` né esito (il ramo dei canali rimasti soli, `lonely_closed`:
    // chiusura prima della distruzione; l'esito distruggerebbe prima il
    // bridge e leggerebbe `SHARED(YGG_SC_RESULT)`).
    let h = harness().await;
    let id = "ygg-c2c-0123456789abcdef";
    h.ari.add_channel(live(
        id,
        "Local/100@tenant-acme-sys_c2cring-00000001;1",
        "Up",
        "yggdrasil-calls,c2c,acme",
    ));
    h.ari.add_bridge(&format!("ygg-call-{id}"), &[id]);
    h.connected();
    h.wait_for(&format!("destroy ygg-call-{id}")).await;
    h.settle().await;
    assert_eq!(
        h.ari.actions(),
        [format!("hangup {id}"), format!("destroy ygg-call-{id}")]
    );
}

/// Buffer in cui un subscriber di `tracing` scrive i log del test.
#[derive(Clone, Default)]
struct Logs(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for Logs {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for Logs {
    type Writer = Logs;

    fn make_writer(&'a self) -> Self::Writer {
        self.clone()
    }
}

#[tokio::test]
async fn logs_have_no_numbers() {
    let logs = Logs::default();
    let subscriber = tracing_subscriber::fmt()
        .with_writer(logs.clone())
        .with_ansi(false)
        .without_time()
        .with_max_level(tracing::Level::TRACE)
        .finish();
    // Globale: raccoglie anche i task del dispatcher (nextest: un processo
    // per test).
    tracing::subscriber::set_global_default(subscriber).expect("un solo subscriber globale");

    let h = harness().await;
    // Click-to-call verso il numero esterno, fino alla risposta.
    let id = h.click_to_call("100").await.unwrap();
    h.start_named(
        &id,
        "Local/100@tenant-acme-sys_c2cring-00000001;1",
        "c2c,acme",
    );
    let leg = format!("ygg-leg-{id}");
    h.wait_for(&format!("dial {leg} {id}")).await;
    h.answered(&leg);
    // Chiamata dal telefono: attesa, errore, cieco verso il numero esterno.
    h.talking().await;
    assert_eq!(h.command("100", Command::Hold).await, Ok(()));
    h.ari.fail("add_to_bridge", 500, 1);
    assert_eq!(
        h.command("100", Command::Resume).await,
        Err(Some(CommandError::Unavailable))
    );
    let blind = Command::Transfer {
        to: EXTERNAL.to_string(),
        mode: TransferMode::Blind,
    };
    assert_eq!(h.command("101", blind).await, Ok(()));
    h.destroyed(CNS);
    // Riconciliazione con un bridge d'attesa orfano.
    h.ari.add_bridge("ygg-hold-1795506737.9", &[PEER]);
    h.connected();
    h.wait_for("destroy ygg-hold-1795506737.9").await;
    h.settle().await;
    h.assert_markers_clean();

    let text = String::from_utf8(logs.0.lock().unwrap().clone()).unwrap();
    let lines: Vec<&str> = text
        .lines()
        .filter(|line| line.contains("yggdrasil_server::calls"))
        .collect();
    assert!(!lines.is_empty(), "nessun log del modulo: {text}");
    for line in lines {
        for forbidden in [EXTERNAL, CALLER_NUMBER, CALLER_NAME, "PJSIP/", "Local/"] {
            assert!(!line.contains(forbidden), "{line}");
        }
    }
}
