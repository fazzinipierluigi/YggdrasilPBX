//! Applicazione Stasis `yggdrasil-calls` (Fase 4, pezzo 4, Task 5): runner,
//! dispatcher, riconciliazione e registro delle chiamate. Asterisk è un finto
//! in memoria dietro `ServicesAri`; MongoDB è reale, con i tenant `acme`,
//! `acme-100` (attivi) e `sospeso`. Vedi
//! `docs/superpowers/specs/2026-12-10-phase4-stasis-calls-design.md`, §6 e §8.

use crate::common;

use mongodb::bson::DateTime;
use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::mpsc::UnboundedSender;
use yggdrasil_ari::{
    AppCreate, AppOriginate, AriBridge, AriChannel, AriError, CallerId, DialplanCep, MuteDirection,
    StasisEvent, StasisMessage,
};
use yggdrasil_db::{MongoContext, TenantDocument, TenantStatus};
use yggdrasil_server::call_services::{ServicesAri, ServicesShared};
use yggdrasil_server::calls::{CallHandle, CallOrigin, CallRegistry, ControlState, run_calls};
use yggdrasil_server::sound_recorder::AriFuture;

/// `uniqueid` (e id) del canale di chi chiama.
const U: &str = "1795506737.1";
const LEG: &str = "ygg-leg-1795506737.1";
const BRIDGE: &str = "ygg-call-1795506737.1";
const NAME: &str = "PJSIP/acme-100-00000001";
const LINKEDID: &str = "1795506737.0";
/// CallerID del finto: non deve mai finire nei log.
const CALLER_NUMBER: &str = "0699887755";
const CALLER_NAME: &str = "Mario Rossi";

type UserEventCall = (String, String, String, BTreeMap<String, String>);

/// Asterisk finto: registra le azioni, tiene variabili, canali e bridge.
#[derive(Default)]
struct CallsFake {
    actions: Mutex<Vec<String>>,
    vars: Mutex<HashMap<(String, String), String>>,
    channels: Mutex<Vec<AriChannel>>,
    bridges: Mutex<Vec<AriBridge>>,
    created: Mutex<Vec<AppCreate>>,
    /// Eventi utente mandati: nome, applicazione, canale sorgente, variabili.
    user_events: Mutex<Vec<UserEventCall>>,
    /// Metodi che falliscono: stato HTTP e quante volte ancora.
    failing: Mutex<HashMap<&'static str, (u16, usize)>>,
}

impl CallsFake {
    fn log(&self, action: String) {
        self.actions.lock().unwrap().push(action);
    }

    fn actions(&self) -> Vec<String> {
        self.actions.lock().unwrap().clone()
    }

    fn has(&self, action: &str) -> bool {
        self.actions().iter().any(|a| a == action)
    }

    fn position(&self, action: &str) -> Option<usize> {
        self.actions().iter().position(|a| a == action)
    }

    fn set_var(&self, channel: &str, name: &str, value: &str) {
        self.vars
            .lock()
            .unwrap()
            .insert((channel.to_string(), name.to_string()), value.to_string());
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

    fn created(&self) -> Vec<AppCreate> {
        self.created.lock().unwrap().clone()
    }

    /// `method` fallisce le prossime `times` volte con lo stato `status`.
    fn fail(&self, method: &'static str, status: u16, times: usize) {
        self.failing.lock().unwrap().insert(method, (status, times));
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
        let outcome = self.outcome(method);
        Box::pin(async move { outcome })
    }
}

impl ServicesAri for CallsFake {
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

    fn play<'a>(
        &'a self,
        channel: &'a str,
        id: &'a str,
        _media: &'a [String],
    ) -> AriFuture<'a, ()> {
        self.log(format!("play {channel} {id}"));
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
        if let Some(found) = self
            .bridges
            .lock()
            .unwrap()
            .iter_mut()
            .find(|found| found.id == bridge)
        {
            found.channels.push(channel.to_string());
        }
        self.result("add_to_bridge")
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
        let value = self.var(channel, name);
        let outcome = self.outcome("get_variable");
        Box::pin(async move { outcome.map(|()| value) })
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
        let outcome = self.outcome("originate_to_app");
        Box::pin(async move { outcome.map(|()| "orig-1".to_string()) })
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
        Box::pin(async move { status.map_or(Ok(()), |s| Err(AriError::UnexpectedStatus(s))) })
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
    ari: Arc<CallsFake>,
    registry: CallRegistry,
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

/// Tenant `acme`, `acme-100` e `sospeso`, e il dispatcher in ascolto. Il
/// registro è quello di `ServicesShared`, come in `lifecycle.rs`.
async fn harness() -> Harness {
    let test_mongo = common::start().await;
    let mongo = Arc::new(MongoContext::connect(&test_mongo.uri).await.unwrap());
    add_tenant(&mongo, "acme", TenantStatus::Active).await;
    add_tenant(&mongo, "acme-100", TenantStatus::Active).await;
    add_tenant(&mongo, "sospeso", TenantStatus::Suspended).await;
    let ari = Arc::new(CallsFake::default());
    let shared = ServicesShared::default();
    let registry = shared.calls().clone();
    let (events, receiver) = tokio::sync::mpsc::unbounded_channel();
    let dyn_ari: Arc<dyn ServicesAri> = ari.clone();
    let (_control, control) = tokio::sync::mpsc::unbounded_channel();
    tokio::spawn(run_calls(
        mongo,
        dyn_ari,
        None,
        registry.clone(),
        receiver,
        control,
        "yggdrasil".to_string(),
        std::future::pending(),
    ));
    Harness {
        _mongo: test_mongo,
        ari,
        registry,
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

    /// `channel` (nome `name`) entra in Stasis con gli argomenti `args`.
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

    fn start(&self, args: &str) {
        self.start_named(U, NAME, args);
    }

    fn answered(&self, channel: &str) {
        self.send(
            channel,
            StasisEvent::Answered {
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

    /// Aspetta l'azione `action` (al più 5 s).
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

    /// Lascia lavorare il dispatcher, per le asserzioni su ciò che non
    /// succede.
    async fn settle(&self) {
        tokio::time::sleep(Duration::from_millis(300)).await;
    }

    /// Chiamata fino allo squillo della gamba.
    async fn ringing(&self) {
        self.start("dial,acme");
        self.wait_for(&format!("dial {LEG} {U}")).await;
        // Lo `StasisStart` della gamba, legata prima di crearla.
        self.start_named(
            LEG,
            "Local/1795506737.1@tenant-acme-sys_dleg-00000001;1",
            "leg,acme",
        );
    }

    /// Chiamata risposta e registrata.
    async fn talking(&self) {
        self.ringing().await;
        self.answered(LEG);
        self.wait_until(
            || {
                self.registry
                    .by_linkedid(LINKEDID)
                    .is_some_and(|c| c.answered)
            },
            "registro",
        )
        .await;
        self.wait_for(&format!("setvar {U} SHARED(YGG_SC_RESULT)=ANSWER,16"))
            .await;
    }
}

fn continued(channel: &str) -> String {
    format!("continue {channel} ,,0")
}

/// Azzeramento dell'esito di un `Dial` precedente.
fn reset(channel: &str) -> String {
    format!("setvar {channel} SHARED(YGG_SC_RESULT)=")
}

fn handled(channel: &str) -> String {
    format!("setvar {channel} YGG_SC_HANDLED=1")
}

/// Le azioni di ARI della strada normale, nell'ordine dei Valori.
#[tokio::test]
async fn answered_call_full_flow() {
    let h = harness().await;
    h.talking().await;
    assert_eq!(
        h.ari.actions(),
        [
            format!("setvar {U} TIMEOUT(absolute)=0"),
            reset(U),
            format!("bridge {BRIDGE} mixing"),
            format!("add {BRIDGE} {U}"),
            format!("create Local/{U}@tenant-acme-sys_dleg/n"),
            format!("add {BRIDGE} {LEG}"),
            format!("dial {LEG} {U}"),
            format!("answer {U}"),
            format!("setvar {U} SHARED(YGG_SC_RESULT)=ANSWER,16"),
        ]
    );
    let created = h.ari.created();
    assert_eq!(created.len(), 1);
    assert_eq!(created[0].app, "yggdrasil-calls");
    assert_eq!(created[0].app_args, ["leg", "acme"]);
    assert_eq!(created[0].channel_id, LEG);
    assert_eq!(created[0].other_channel_id, format!("{LEG}-2"));
    assert_eq!(created[0].originator.as_deref(), Some(U));

    let expected = CallHandle {
        tenant: "acme".to_string(),
        linkedid: LINKEDID.to_string(),
        bridge_id: BRIDGE.to_string(),
        caller_channel: U.to_string(),
        leg_channel: LEG.to_string(),
        answered: true,
        origin: CallOrigin::Phone,
        state: ControlState::Talking,
        held_by: None,
        consultation: None,
    };
    assert_eq!(h.registry.by_linkedid(LINKEDID), Some(expected.clone()));
    assert_eq!(h.registry.calls_of("acme"), [expected]);
    assert!(h.registry.calls_of("acme-100").is_empty());

    // Chi chiama riaggancia: il server chiude la gamba e il bridge.
    h.destroyed(U);
    h.wait_for(&format!("destroy {BRIDGE}")).await;
    assert!(h.ari.has(&format!("hangup {LEG}")));
    h.wait_until(|| h.registry.calls_of("acme").is_empty(), "registro vuoto")
        .await;
    assert!(h.registry.by_linkedid(LINKEDID).is_none());
}

#[tokio::test]
async fn no_answer_flow_continues_with_status() {
    let h = harness().await;
    h.ringing().await;
    // Il `;2` scrive l'esito e riaggancia.
    h.ari.set_var(U, "SHARED(YGG_SC_RESULT)", "BUSY,17");
    h.destroyed(LEG);
    h.end(LEG);
    h.wait_for(&continued(U)).await;
    let actions = h.ari.actions();
    let tail: Vec<&str> = actions
        .iter()
        .skip_while(|a| !a.starts_with("destroy"))
        .map(String::as_str)
        .collect();
    assert_eq!(
        tail,
        [
            format!("destroy {BRIDGE}").as_str(),
            &format!("setvar {U} DIALSTATUS=BUSY"),
            &format!("setvar {U} YGG_DIALCAUSE=17"),
            &handled(U),
            &continued(U),
        ]
    );
    assert!(!actions.iter().any(|a| a.starts_with("answer")));
    assert!(h.registry.calls_of("acme").is_empty());
}

#[tokio::test]
async fn leg_gone_without_result_is_chanunavail() {
    // Gamba distrutta senza `SHARED(YGG_SC_RESULT)`: `CHANUNAVAIL` e causa
    // vuota (`Hangup()` del dialplan chiude con 16 senza avvisi).
    let h = harness().await;
    h.ringing().await;
    h.destroyed(LEG);
    h.wait_for(&continued(U)).await;
    assert!(h.ari.has(&format!("setvar {U} DIALSTATUS=CHANUNAVAIL")));
    assert!(h.ari.has(&format!("setvar {U} YGG_DIALCAUSE=")));
    assert!(h.ari.has(&handled(U)));
}

#[tokio::test]
async fn suspended_tenant_falls_back() {
    let h = harness().await;
    h.start_named(U, "PJSIP/sospeso-100-00000001", "dial,sospeso");
    h.wait_for(&continued(U)).await;
    h.settle().await;
    assert_eq!(
        h.ari.actions(),
        [
            format!("setvar {U} TIMEOUT(absolute)=0"),
            reset(U),
            continued(U)
        ]
    );
}

#[tokio::test]
async fn prefix_slug_rejected() {
    // Interno 200 del tenant `acme-100`, con lo slug `acme` negli argomenti.
    let h = harness().await;
    h.start_named(U, "PJSIP/acme-100-200-00000001", "dial,acme");
    h.wait_for(&continued(U)).await;
    h.settle().await;
    assert_eq!(
        h.ari.actions(),
        [
            format!("setvar {U} TIMEOUT(absolute)=0"),
            reset(U),
            continued(U)
        ]
    );
}

#[tokio::test]
async fn late_start_after_timeout_ignored() {
    let h = harness().await;
    // La guardia è già scaduta: Asterisk rifiuta la scrittura con 409.
    h.ari.fail("set_variable", 409, 1);
    h.start("dial,acme");
    h.wait_for(&format!("setvar {U} TIMEOUT(absolute)=0")).await;
    h.settle().await;
    assert_eq!(h.ari.actions(), [format!("setvar {U} TIMEOUT(absolute)=0")]);

    // Il dispatcher non si è fermato: la chiamata dopo passa.
    h.start_named("1795506737.9", NAME, "dial,acme");
    h.wait_for("dial ygg-leg-1795506737.9 1795506737.9").await;
}

#[tokio::test]
async fn create_channel_error_falls_back() {
    let h = harness().await;
    h.ari.fail("create_channel", 500, 1);
    h.start("dial,acme");
    h.wait_for(&continued(U)).await;
    let actions = h.ari.actions();
    assert_eq!(
        actions,
        [
            format!("setvar {U} TIMEOUT(absolute)=0"),
            reset(U),
            format!("bridge {BRIDGE} mixing"),
            format!("add {BRIDGE} {U}"),
            format!("create Local/{U}@tenant-acme-sys_dleg/n"),
            format!("hangup {LEG}"),
            format!("destroy {BRIDGE}"),
            continued(U),
        ]
    );
    assert!(!actions.contains(&handled(U)));
}

/// `POST /channels/create` risponde prima che la gamba sia in Stasis: un
/// `addChannel` subito dopo può avere 422 («Channel not in Stasis
/// application», visto nella f4d su Asterisk 22.11). Il server riprova e la
/// chiamata resta sulla strada di Stasis, senza ripiego.
#[tokio::test]
async fn add_to_bridge_retries_not_yet_in_stasis() {
    let h = harness().await;
    h.ari.fail("add_to_bridge", 422, 2);
    h.start("dial,acme");
    h.wait_for(&format!("dial {LEG} {U}")).await;
    let actions = h.ari.actions();
    assert_eq!(
        actions,
        [
            format!("setvar {U} TIMEOUT(absolute)=0"),
            reset(U),
            format!("bridge {BRIDGE} mixing"),
            format!("add {BRIDGE} {U}"),
            format!("add {BRIDGE} {U}"),
            format!("add {BRIDGE} {U}"),
            format!("create Local/{U}@tenant-acme-sys_dleg/n"),
            format!("add {BRIDGE} {LEG}"),
            format!("dial {LEG} {U}"),
        ]
    );
    assert!(!actions.contains(&continued(U)));
}

/// La gamba non entra mai in Stasis: dopo 20 risposte 422 di fila (un
/// secondo) si va al ripiego come per ogni altro errore prima dello squillo.
#[tokio::test]
async fn add_to_bridge_gives_up_after_twenty_unprocessable() {
    let h = harness().await;
    h.ari.fail("add_to_bridge", 422, 20);
    h.start("dial,acme");
    h.wait_for(&continued(U)).await;
    let actions = h.ari.actions();
    assert_eq!(
        actions
            .iter()
            .filter(|a| **a == format!("add {BRIDGE} {U}"))
            .count(),
        20
    );
    assert!(!actions.iter().any(|a| a.starts_with("create ")));
    assert!(!actions.iter().any(|a| a.starts_with("dial ")));
    assert!(!actions.contains(&handled(U)));
    assert!(h.ari.has(&format!("destroy {BRIDGE}")));
}

/// Gli errori diversi da 422 non si riprovano.
#[tokio::test]
async fn add_to_bridge_other_errors_not_retried() {
    let h = harness().await;
    h.ari.fail("add_to_bridge", 500, 1);
    h.start("dial,acme");
    h.wait_for(&continued(U)).await;
    assert_eq!(
        h.ari
            .actions()
            .iter()
            .filter(|a| a.starts_with("add "))
            .count(),
        1
    );
}

#[tokio::test]
async fn sequential_dials_one_bridge_each() {
    // Ring group in ordine: lo stesso canale fa due `Dial` uno dopo l'altro.
    let h = harness().await;
    h.ringing().await;
    h.ari.set_var(U, "SHARED(YGG_SC_RESULT)", "NOANSWER,19");
    h.destroyed(LEG);
    h.wait_for(&continued(U)).await;
    h.end(U);

    h.start("dial,acme");
    h.wait_until(
        || {
            h.ari
                .actions()
                .iter()
                .filter(|a| a.starts_with("dial "))
                .count()
                == 2
        },
        "secondo dial",
    )
    .await;
    let actions = h.ari.actions();
    let bridges: Vec<usize> = actions
        .iter()
        .enumerate()
        .filter(|(_, a)| **a == format!("bridge {BRIDGE} mixing"))
        .map(|(i, _)| i)
        .collect();
    assert_eq!(bridges.len(), 2, "{actions:?}");
    let destroyed = h.ari.position(&format!("destroy {BRIDGE}")).unwrap();
    assert!(
        bridges[0] < destroyed && destroyed < bridges[1],
        "mai due bridge insieme: {actions:?}"
    );
    let continued_at = h.ari.position(&continued(U)).unwrap();
    assert!(continued_at < bridges[1], "{actions:?}");
    assert_eq!(h.ari.created().len(), 2);
}

#[tokio::test]
async fn transfer_keeps_session() {
    let h = harness().await;
    h.talking().await;
    // Chi chiama trasferisce: un `Local` entra nel bridge al suo posto.
    let entered = "1795506737.7";
    h.send(
        entered,
        StasisEvent::Transfer {
            channel: entered.to_string(),
            replaced: Some(U.to_string()),
        },
    );
    h.end(U);
    h.destroyed(U);
    h.wait_until(
        || h.registry.by_linkedid(LINKEDID).map(|c| c.caller_channel) == Some(entered.to_string()),
        "registro aggiornato",
    )
    .await;
    h.settle().await;
    assert!(!h.ari.has(&format!("hangup {LEG}")));
    assert!(!h.ari.has(&format!("destroy {BRIDGE}")));

    // La chiamata finisce con il canale entrato.
    h.end(entered);
    h.wait_for(&format!("destroy {BRIDGE}")).await;
    assert!(h.ari.has(&format!("hangup {LEG}")));
    h.wait_until(|| h.registry.calls_of("acme").is_empty(), "registro vuoto")
        .await;
}

/// Chi chiama trasferisce alla cieca (f4d, Asterisk 22.11): Asterisk mette
/// un `Local` nel bridge al suo posto, ma il canale di chi ha trasferito
/// resta in Stasis (`yggdrasil-calls`, fermo in `sys_dial`) e non arriva né
/// `StasisEnd` né `ChannelDestroyed`. Con il `Dial()` classico Asterisk lo
/// chiude; qui il server deve chiuderlo, altrimenti resta appeso finché il
/// telefono non manda il BYE, e lo storico non chiude la chiamata.
#[tokio::test]
async fn caller_transfer_hangs_up_transferer() {
    let h = harness().await;
    h.talking().await;
    let entered = "1795506737.7";
    h.send(
        entered,
        StasisEvent::Transfer {
            channel: entered.to_string(),
            replaced: Some(U.to_string()),
        },
    );
    // Nessun `End` né `Destroyed` di chi ha trasferito.
    h.wait_for(&format!("hangup {U}")).await;
    h.settle().await;
    assert!(!h.ari.has(&format!("hangup {LEG}")));
    assert!(!h.ari.has(&format!("destroy {BRIDGE}")));
}

#[tokio::test]
async fn unknown_args_continue() {
    let h = harness().await;
    h.start("boh,acme");
    h.wait_for(&continued(U)).await;
    h.settle().await;
    assert_eq!(h.ari.actions(), [continued(U)]);
}

#[tokio::test]
async fn orphan_leg_hung_up() {
    // Lo `StasisStart` di una gamba che nessuna sessione ha creato.
    let h = harness().await;
    h.start_named(
        LEG,
        "Local/1795506737.1@tenant-acme-sys_dleg-00000001;1",
        "leg,acme",
    );
    h.wait_for(&format!("hangup {LEG}")).await;
}

#[tokio::test]
async fn continue_failure_rearms_the_guard() {
    // Due errori 500 di `continue` dopo il ripiego: il canale resterebbe in
    // Stasis senza guardia; riarmata, `T` lo porta al `Dial()` classico.
    let h = harness().await;
    h.ari.fail("continue_in_dialplan", 500, 2);
    h.start("boh");
    h.wait_for(&format!("setvar {U} TIMEOUT(absolute)=1")).await;
    h.settle().await;
    assert_eq!(
        h.ari.actions(),
        [
            continued(U),
            continued(U),
            format!("setvar {U} TIMEOUT(absolute)=1")
        ]
    );
}

#[tokio::test]
async fn continue_failure_hangs_up_as_last_resort() {
    // Anche la guardia non si riarma: solo allora il canale si chiude.
    let h = harness().await;
    h.ari.fail("continue_in_dialplan", 500, 2);
    h.ari.fail("set_variable", 500, 1);
    h.start("boh");
    h.wait_for(&format!("hangup {U}")).await;
    assert_eq!(
        h.ari.actions(),
        [
            continued(U),
            continued(U),
            format!("setvar {U} TIMEOUT(absolute)=1"),
            format!("hangup {U}")
        ]
    );
}

#[tokio::test]
async fn guard_error_falls_back_once() {
    // 500 su `TIMEOUT(absolute)=0`: un solo `continue`, nessun nuovo
    // tentativo della guardia e nessuna chiusura.
    let h = harness().await;
    h.ari.fail("set_variable", 500, 1);
    h.start("dial,acme");
    h.wait_for(&continued(U)).await;
    h.settle().await;
    assert_eq!(
        h.ari.actions(),
        [format!("setvar {U} TIMEOUT(absolute)=0"), continued(U)]
    );
}

#[tokio::test]
async fn missing_channel_name_falls_back() {
    // `CHANNEL(name)` assente (canale già uscito): ripiego, nessun bridge.
    let h = harness().await;
    h.send(
        U,
        StasisEvent::Start {
            channel: U.to_string(),
            args: vec!["dial".to_string(), "acme".to_string()],
            context: None,
            state: None,
        },
    );
    h.wait_for(&continued(U)).await;
    h.settle().await;
    assert_eq!(
        h.ari.actions(),
        [
            format!("setvar {U} TIMEOUT(absolute)=0"),
            reset(U),
            continued(U)
        ]
    );
}

#[tokio::test]
async fn foreign_pjsip_channel_falls_back() {
    // Canali PJSIP che non sono del tenant degli argomenti.
    let h = harness().await;
    for (id, name) in [
        ("1795506737.11", "PJSIP/other-100-00000001"),
        ("1795506737.12", "PJSIP/acme-00000001"),
    ] {
        h.start_named(id, name, "dial,acme");
        h.wait_for(&continued(id)).await;
    }
    h.settle().await;
    assert!(!h.ari.actions().iter().any(|a| a.starts_with("bridge ")));
}

#[tokio::test]
async fn sequential_dials_never_reuse_the_result() {
    // Il primo `Dial` lascia `BUSY,17`; la seconda gamba sparisce senza
    // esito: l'esito vecchio non vale, `CHANUNAVAIL`.
    let h = harness().await;
    h.ringing().await;
    h.ari.set_var(U, "SHARED(YGG_SC_RESULT)", "BUSY,17");
    h.destroyed(LEG);
    h.wait_for(&continued(U)).await;
    h.end(U);

    h.start("dial,acme");
    h.wait_until(
        || {
            h.ari
                .actions()
                .iter()
                .filter(|a| a.starts_with("dial "))
                .count()
                == 2
        },
        "secondo dial",
    )
    .await;
    h.destroyed(LEG);
    h.wait_for(&format!("setvar {U} DIALSTATUS=CHANUNAVAIL"))
        .await;
    h.wait_until(
        || {
            h.ari
                .actions()
                .iter()
                .filter(|a| **a == continued(U))
                .count()
                == 2
        },
        "secondo continue",
    )
    .await;
    assert_eq!(
        h.ari
            .actions()
            .iter()
            .filter(|a| **a == format!("setvar {U} DIALSTATUS=BUSY"))
            .count(),
        1
    );
}

#[tokio::test]
async fn continue_conflict_does_not_hang_up() {
    // 409: il canale non è più in Stasis (è già nel dialplan).
    let h = harness().await;
    h.ari.fail("continue_in_dialplan", 409, 1);
    h.start("boh");
    h.wait_for(&continued(U)).await;
    h.settle().await;
    assert_eq!(h.ari.actions(), [continued(U)]);
}

#[tokio::test]
async fn reconcile_lonely_bridge_closed() {
    let h = harness().await;
    // La gamba è rimasta sola nel bridge (chi chiama è uscito mentre il
    // server era fermo).
    h.ari.add_channel(live(
        LEG,
        "Local/1795506737.1@tenant-acme-sys_dleg-00000001;1",
        "Up",
        "yggdrasil-calls,leg,acme",
    ));
    h.ari.add_bridge(BRIDGE, &[LEG]);
    h.connected();
    h.wait_for(&format!("destroy {BRIDGE}")).await;
    let hangup = h.ari.position(&format!("hangup {LEG}")).unwrap();
    assert!(hangup < h.ari.position(&format!("destroy {BRIDGE}")).unwrap());
}

#[tokio::test]
async fn reconcile_empty_bridge_destroyed() {
    let h = harness().await;
    h.ari.add_bridge(BRIDGE, &[]);
    // Un bridge di un'altra applicazione resta.
    h.ari.add_bridge("ygg-park-acme-auto", &[]);
    h.connected();
    h.wait_for(&format!("destroy {BRIDGE}")).await;
    h.settle().await;
    assert_eq!(h.ari.actions(), [format!("destroy {BRIDGE}")]);
}

#[tokio::test]
async fn reconcile_waiting_caller_gets_result() {
    let h = harness().await;
    h.ari
        .add_channel(live(U, NAME, "Ring", "yggdrasil-calls,dial,acme"));
    h.ari.set_var(U, "SHARED(YGG_SC_RESULT)", "BUSY,17");
    h.connected();
    h.wait_for(&continued(U)).await;
    assert_eq!(
        h.ari.actions(),
        [
            format!("setvar {U} DIALSTATUS=BUSY"),
            format!("setvar {U} YGG_DIALCAUSE=17"),
            handled(U),
            continued(U),
        ]
    );
}

#[tokio::test]
async fn reconcile_waiting_caller_without_result_falls_back() {
    let h = harness().await;
    h.ari
        .add_channel(live(U, NAME, "Ring", "yggdrasil-calls,dial,acme"));
    // Un canale fuori da `yggdrasil-calls` resta com'è.
    h.ari.add_channel(live("1795506737.5", NAME, "Up", ""));
    h.connected();
    h.wait_for(&continued(U)).await;
    h.settle().await;
    assert_eq!(h.ari.actions(), [continued(U)]);
}

#[tokio::test]
async fn reconcile_lonely_ringing_caller_gets_result() {
    // La gamba è uscita senza risposta mentre il server era fermo: chi
    // chiama, solo nel bridge, aspetta un esito.
    let h = harness().await;
    h.ari
        .add_channel(live(U, NAME, "Ring", "yggdrasil-calls,dial,acme"));
    h.ari.add_bridge(BRIDGE, &[U]);
    h.ari.set_var(U, "SHARED(YGG_SC_RESULT)", "NOANSWER,19");
    h.connected();
    h.wait_for(&continued(U)).await;
    assert_eq!(
        h.ari.actions(),
        [
            format!("destroy {BRIDGE}"),
            format!("setvar {U} DIALSTATUS=NOANSWER"),
            format!("setvar {U} YGG_DIALCAUSE=19"),
            handled(U),
            continued(U),
        ]
    );
}

#[tokio::test]
async fn reconcile_rebuilds_talking_session() {
    let h = harness().await;
    h.ari
        .add_channel(live(U, NAME, "Up", "yggdrasil-calls,dial,acme"));
    h.ari.add_channel(live(
        LEG,
        "Local/1795506737.1@tenant-acme-sys_dleg-00000001;1",
        "Up",
        "yggdrasil-calls,leg,acme",
    ));
    h.ari.add_bridge(BRIDGE, &[U, LEG]);
    h.connected();
    h.wait_until(|| h.registry.by_linkedid(LINKEDID).is_some(), "registro")
        .await;
    assert_eq!(
        h.registry.calls_of("acme"),
        [CallHandle {
            tenant: "acme".to_string(),
            linkedid: LINKEDID.to_string(),
            bridge_id: BRIDGE.to_string(),
            caller_channel: U.to_string(),
            leg_channel: LEG.to_string(),
            answered: true,
            origin: CallOrigin::Phone,
            state: ControlState::Talking,
            held_by: None,
            consultation: None,
        }]
    );
    // L'esito `ANSWER`, come alla risposta.
    assert_eq!(
        h.ari.actions(),
        [format!("setvar {U} SHARED(YGG_SC_RESULT)=ANSWER,16")]
    );

    // La sessione ricostruita chiude la chiamata come quella originale.
    h.destroyed(LEG);
    h.wait_for(&format!("destroy {BRIDGE}")).await;
    assert!(h.ari.has(&format!("hangup {U}")));
    h.wait_until(|| h.registry.calls_of("acme").is_empty(), "registro vuoto")
        .await;
}

#[tokio::test]
async fn reconnect_closes_session_whose_leg_vanished() {
    // Durante la disconnessione la gamba è uscita e l'evento è perso: la
    // sessione viva rilegge i canali e applica l'esito.
    let h = harness().await;
    h.ringing().await;
    h.ari
        .add_channel(live(U, NAME, "Ring", "yggdrasil-calls,dial,acme"));
    h.ari.set_var(U, "SHARED(YGG_SC_RESULT)", "BUSY,17");
    h.connected();
    h.wait_for(&continued(U)).await;
    assert!(h.ari.has(&format!("setvar {U} DIALSTATUS=BUSY")));
    // Una sola volta: la riconciliazione lascia chi chiama alla sessione.
    assert_eq!(
        h.ari
            .actions()
            .iter()
            .filter(|a| **a == continued(U))
            .count(),
        1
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
    // Strada normale, errori ARI, ripiego e riconciliazione.
    h.talking().await;
    h.ari.fail("hangup", 500, 1);
    h.destroyed(U);
    h.wait_for(&format!("destroy {BRIDGE}")).await;
    h.ari.fail("continue_in_dialplan", 500, 2);
    h.start_named("1795506737.3", NAME, "boh");
    h.wait_for("setvar 1795506737.3 TIMEOUT(absolute)=1").await;
    h.ari.add_channel(live(
        "1795506737.4",
        NAME,
        "Ring",
        "yggdrasil-calls,dial,acme",
    ));
    h.connected();
    h.wait_for("continue 1795506737.4 ,,0").await;
    h.settle().await;

    let text = String::from_utf8(logs.0.lock().unwrap().clone()).unwrap();
    let lines: Vec<&str> = text
        .lines()
        .filter(|line| line.contains("yggdrasil_server::calls"))
        .collect();
    assert!(!lines.is_empty(), "nessun log del modulo: {text}");
    for line in lines {
        assert!(!line.contains(CALLER_NUMBER), "{line}");
        assert!(!line.contains(CALLER_NAME), "{line}");
        assert!(!line.contains("PJSIP/"), "{line}");
    }
}

#[tokio::test]
async fn reconcile_lonely_answered_caller_settles() {
    // Chi chiama era già `Up` (DID con annuncio, IVR) e la gamba è uscita
    // mentre il server era fermo: esito, non chiusura.
    let h = harness().await;
    h.ari
        .add_channel(live(U, NAME, "Up", "yggdrasil-calls,dial,acme"));
    h.ari.add_bridge(BRIDGE, &[U]);
    h.ari.set_var(U, "SHARED(YGG_SC_RESULT)", "NOANSWER,19");
    h.connected();
    h.wait_for(&continued(U)).await;
    assert_eq!(
        h.ari.actions(),
        [
            format!("destroy {BRIDGE}"),
            format!("setvar {U} DIALSTATUS=NOANSWER"),
            format!("setvar {U} YGG_DIALCAUSE=19"),
            handled(U),
            continued(U),
        ]
    );
}

#[tokio::test]
async fn reconcile_rebuilds_ringing_session() {
    // Riavvio durante lo squillo: la gamba non ha risposto, la sessione
    // ricostruita aspetta e la mancata risposta dà l'esito a chi chiama.
    let h = harness().await;
    h.ari
        .add_channel(live(U, NAME, "Ring", "yggdrasil-calls,dial,acme"));
    h.ari.add_channel(live(
        LEG,
        "Local/1795506737.1@tenant-acme-sys_dleg-00000001;1",
        "Ringing",
        "yggdrasil-calls,leg,acme",
    ));
    h.ari.add_bridge(BRIDGE, &[U, LEG]);
    h.connected();
    h.settle().await;
    assert!(h.ari.actions().is_empty(), "{:?}", h.ari.actions());
    // Registrata già in squillo (pezzo 5), non ancora risposta.
    let answered: Vec<bool> = h
        .registry
        .calls_of("acme")
        .iter()
        .map(|c| c.answered)
        .collect();
    assert_eq!(answered, [false]);

    h.ari.set_var(U, "SHARED(YGG_SC_RESULT)", "BUSY,17");
    h.destroyed(LEG);
    h.wait_for(&continued(U)).await;
    assert_eq!(
        h.ari.actions(),
        [
            format!("destroy {BRIDGE}"),
            format!("setvar {U} DIALSTATUS=BUSY"),
            format!("setvar {U} YGG_DIALCAUSE=17"),
            handled(U),
            continued(U),
        ]
    );
    assert!(!h.ari.has(&format!("hangup {U}")));
}

#[tokio::test]
async fn reconcile_rebuilt_ringing_session_registers_on_answer() {
    let h = harness().await;
    h.ari
        .add_channel(live(U, NAME, "Ring", "yggdrasil-calls,dial,acme"));
    h.ari.add_channel(live(
        LEG,
        "Local/1795506737.1@tenant-acme-sys_dleg-00000001;1",
        "Ringing",
        "yggdrasil-calls,leg,acme",
    ));
    h.ari.add_bridge(BRIDGE, &[U, LEG]);
    h.ari.set_var(U, "CHANNEL(linkedid)", LINKEDID);
    h.connected();
    h.settle().await;
    h.answered(LEG);
    h.wait_until(
        || h.registry.by_linkedid(LINKEDID).is_some_and(|c| c.answered),
        "registro",
    )
    .await;
    assert!(h.ari.has(&format!("answer {U}")));
}

#[tokio::test]
async fn reconcile_orphan_leg_closed() {
    // Una gamba fuori da ogni bridge e senza sessione.
    let h = harness().await;
    h.ari.add_channel(live(
        LEG,
        "Local/1795506737.1@tenant-acme-sys_dleg-00000001;1",
        "Ringing",
        "yggdrasil-calls,leg,acme",
    ));
    h.connected();
    h.wait_for(&format!("hangup {LEG}")).await;
    h.settle().await;
    assert_eq!(h.ari.actions(), [format!("hangup {LEG}")]);
}

#[tokio::test]
async fn reconnect_registers_leg_answered_meanwhile() {
    // La gamba ha risposto durante la disconnessione (evento perso).
    let h = harness().await;
    h.ringing().await;
    h.ari
        .add_channel(live(U, NAME, "Up", "yggdrasil-calls,dial,acme"));
    h.ari.add_channel(live(
        LEG,
        "Local/1795506737.1@tenant-acme-sys_dleg-00000001;1",
        "Up",
        "yggdrasil-calls,leg,acme",
    ));
    h.connected();
    h.wait_until(
        || h.registry.by_linkedid(LINKEDID).is_some_and(|c| c.answered),
        "registro",
    )
    .await;
    assert!(h.ari.has(&format!("answer {U}")));
    assert!(!h.ari.has(&continued(U)));
}

/// `;2` della gamba, che esegue il `Dial()` verso i destinatari.
fn leg_two(state: &str) -> AriChannel {
    let mut channel = live(
        &format!("{LEG}-2"),
        "Local/1795506737.1@tenant-acme-sys_dleg-00000001;2",
        state,
        "",
    );
    if let Some(dialplan) = channel.dialplan.as_mut() {
        dialplan.context = "tenant-acme-sys_dleg".to_string();
        dialplan.app_name = "Dial".to_string();
        dialplan.app_data = "PJSIP/acme-101,,".to_string();
    }
    channel
}

#[tokio::test]
async fn reconnect_leaves_ringing_leg_two_alone() {
    let h = harness().await;
    h.ringing().await;
    h.ari
        .add_channel(live(U, NAME, "Ring", "yggdrasil-calls,dial,acme"));
    h.ari.add_channel(live(
        LEG,
        "Local/1795506737.1@tenant-acme-sys_dleg-00000001;1",
        "Ringing",
        "yggdrasil-calls,leg,acme",
    ));
    h.ari.add_channel(leg_two("Ringing"));
    let before = h.ari.actions().len();
    h.connected();
    h.settle().await;
    assert_eq!(h.ari.actions()[before..], [] as [String; 0]);
}

#[tokio::test]
async fn reconnect_leaves_talking_leg_two_alone() {
    let h = harness().await;
    h.talking().await;
    h.ari
        .add_channel(live(U, NAME, "Up", "yggdrasil-calls,dial,acme"));
    h.ari.add_channel(live(
        LEG,
        "Local/1795506737.1@tenant-acme-sys_dleg-00000001;1",
        "Up",
        "yggdrasil-calls,leg,acme",
    ));
    h.ari.add_channel(leg_two("Up"));
    let before = h.ari.actions().len();
    h.connected();
    h.settle().await;
    assert_eq!(h.ari.actions()[before..], [] as [String; 0]);
    assert!(h.registry.by_linkedid(LINKEDID).is_some());
}

#[tokio::test]
async fn reconcile_lonely_caller_after_answer_closed() {
    // Chi chiama aveva parlato: con l'esito `ANSWER` si chiude, nessun
    // `continue` che richiami il membro successivo di un ring group.
    let h = harness().await;
    h.ari
        .add_channel(live(U, NAME, "Up", "yggdrasil-calls,dial,acme"));
    h.ari.add_bridge(BRIDGE, &[U]);
    h.ari.set_var(U, "SHARED(YGG_SC_RESULT)", "ANSWER,16");
    h.connected();
    h.wait_for(&format!("hangup {U}")).await;
    h.settle().await;
    assert_eq!(
        h.ari.actions(),
        [format!("destroy {BRIDGE}"), format!("hangup {U}")]
    );
}

#[tokio::test]
async fn reconcile_idle_leg_closed_and_caller_falls_back() {
    // Gamba creata e mai chiamata (`Down`): non squillerà mai.
    let h = harness().await;
    h.ari
        .add_channel(live(U, NAME, "Ring", "yggdrasil-calls,dial,acme"));
    h.ari.add_channel(live(
        LEG,
        "Local/1795506737.1@tenant-acme-sys_dleg-00000001;1",
        "Down",
        "yggdrasil-calls,leg,acme",
    ));
    h.ari.add_bridge(BRIDGE, &[U, LEG]);
    h.connected();
    h.wait_for(&continued(U)).await;
    h.settle().await;
    assert_eq!(
        h.ari.actions(),
        [
            format!("hangup {LEG}"),
            format!("destroy {BRIDGE}"),
            continued(U)
        ]
    );
    assert!(h.registry.calls_of("acme").is_empty());
}

/// Il chiamato trasferisce alla cieca e la chiamata trasferita finisce
/// mentre il server è giù: il `;2` non scrive l'esito. Chi chiama, rimasto
/// solo nel bridge, ha già parlato: la riconciliazione del server ripartito
/// trova `ANSWER` (scritto alla risposta) e lo chiude, senza richiamare.
#[tokio::test]
async fn caller_alone_after_answer_without_leg_result_closed() {
    let h = harness().await;
    h.talking().await;
    assert_eq!(
        h.ari.var(U, "SHARED(YGG_SC_RESULT)").as_deref(),
        Some("ANSWER,16")
    );

    // Server ripartito: un dispatcher nuovo, senza sessioni, sullo stesso
    // Asterisk.
    let mongo = Arc::new(MongoContext::connect(&h._mongo.uri).await.unwrap());
    let (events, receiver) = tokio::sync::mpsc::unbounded_channel();
    let dyn_ari: Arc<dyn ServicesAri> = h.ari.clone();
    let (_control, control) = tokio::sync::mpsc::unbounded_channel();
    tokio::spawn(run_calls(
        mongo,
        dyn_ari,
        None,
        CallRegistry::default(),
        receiver,
        control,
        "yggdrasil".to_string(),
        std::future::pending(),
    ));
    h.ari
        .add_channel(live(U, NAME, "Up", "yggdrasil-calls,dial,acme"));
    for bridge in h.ari.bridges.lock().unwrap().iter_mut() {
        bridge.channels.retain(|c| c == U);
    }
    let before = h.ari.actions().len();
    events
        .send(StasisMessage {
            channel: String::new(),
            event: StasisEvent::Connected,
        })
        .unwrap();
    h.wait_for(&format!("hangup {U}")).await;
    h.settle().await;
    assert_eq!(
        h.ari.actions()[before..],
        [format!("destroy {BRIDGE}"), format!("hangup {U}")]
    );
}
