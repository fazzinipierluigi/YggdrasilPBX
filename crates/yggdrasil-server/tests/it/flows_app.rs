//! Applicazione Stasis `yggdrasil-heimdall` (Task 6 del piano
//! `2026-12-17-phase5-engine-actuators.md`): argomenti, attuatore spento,
//! rete di sicurezza, `continue` verso `g…` ed `err`, squillo, limite di
//! concorrenza, riconciliazione e variabili predefinite. Asterisk è il finto
//! di `services_fake`; MongoDB è reale.

use crate::common;
use crate::services_fake::FakeAri;

use mongodb::Database;
use mongodb::bson::oid::ObjectId;
use mongodb::bson::{DateTime, Document, doc};
use serde_json::{Value, json};
use std::future::Future;
use std::net::IpAddr;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc::UnboundedSender;
use yggdrasil_ari::{AriChannel, DialplanCep, StasisEvent, StasisMessage};
use yggdrasil_db::{TenantDocument, TenantSlug, TenantStatus, apply_pending};
use yggdrasil_heimdall::HEIMDALL_MIGRATIONS;
use yggdrasil_heimdall::runs::FLOW_RUNS_COLLECTION;
use yggdrasil_server::call_services::ServicesAri;
use yggdrasil_server::flows::{FlowsContext, run_flows_with};
use yggdrasil_server::webhooks::WebhooksShared;
use yggdrasil_server::webhooks::net::DestinationPolicy;
use yggdrasil_telephony::TELEPHONY_MIGRATIONS;
use yggdrasil_telephony::actuator::{ACTUATORS_COLLECTION, Actuator, ActuatorLimits};
use yggdrasil_telephony::dynamic_route::{DYNAMIC_ROUTES_COLLECTION, DynamicRoute, FlowLimits};
use yggdrasil_vault::Vault;

pub(crate) const CONTEXT_600: &str = "tenant-acme-act_600";

/// Context dell'instradamento `name` del tenant `acme`.
pub(crate) fn route_context(name: &str) -> String {
    format!("tenant-acme-dyn_{name}")
}

/// Il ripiego degli instradamenti di prova: l'interno 200.
pub(crate) fn fallback_200() -> Value {
    json!({ "kind": "extension", "number": "200" })
}

pub(crate) struct Harness {
    pub _mongo: common::TestMongo,
    pub _dir: tempfile::TempDir,
    pub ari: Arc<FakeAri>,
    pub events: UnboundedSender<StasisMessage>,
    pub db: Database,
}

/// Risolutore dei test: `blocked.test` va all'indirizzo dei metadati
/// (vietato), gli altri nomi `*.test` al loopback.
pub(crate) fn test_webhooks(allow_loopback: bool) -> WebhooksShared {
    let shared = WebhooksShared::default();
    shared.set_policy(DestinationPolicy {
        allow_loopback,
        lookup: Some(Arc::new(|name: &str| {
            let ip: IpAddr = if name == "blocked.test" {
                "169.254.169.254".parse().unwrap()
            } else if name.ends_with(".test") {
                "127.0.0.1".parse().unwrap()
            } else {
                return None;
            };
            Some(vec![ip])
        })),
        ..DestinationPolicy::default()
    });
    shared
}

/// Tenant `acme` con le migrazioni di telephony e heimdall e il dispatcher
/// in ascolto.
pub(crate) async fn harness_with(webhooks: WebhooksShared, vault: Option<Vault>) -> Harness {
    let test_mongo = common::start().await;
    let mongo = Arc::new(
        yggdrasil_db::MongoContext::connect(&test_mongo.uri)
            .await
            .unwrap(),
    );
    mongo
        .control()
        .collection::<TenantDocument>("tenants")
        .insert_one(TenantDocument {
            slug: "acme".to_string(),
            display_name: "acme".to_string(),
            status: TenantStatus::Active,
            created_at: DateTime::now(),
        })
        .await
        .unwrap();
    let slug = TenantSlug::parse("acme").unwrap();
    let db = mongo.tenant(&slug);
    apply_pending(&db, &TELEPHONY_MIGRATIONS).await.unwrap();
    apply_pending(&db, &HEIMDALL_MIGRATIONS).await.unwrap();
    let dir = tempfile::tempdir().unwrap();
    let vault = vault.unwrap_or_else(|| Vault::without_key(dir.path()));
    let ari = Arc::new(FakeAri::default());
    let (events, receiver) = tokio::sync::mpsc::unbounded_channel();
    let services: Arc<dyn ServicesAri> = ari.clone();
    let context = FlowsContext::new(mongo, webhooks, vault).with_data_dir(dir.path());
    tokio::spawn(run_flows_with(services, context, receiver));
    Harness {
        _mongo: test_mongo,
        _dir: dir,
        ari,
        events,
        db,
    }
}

async fn harness() -> Harness {
    harness_with(test_webhooks(false), None).await
}

impl Harness {
    /// Attuatore scritto direttamente (i controlli del servizio non servono
    /// qui).
    pub(crate) async fn actuator(&self, number: &str, enabled: bool, steps: Value) -> ObjectId {
        let now = DateTime::now();
        let actuator = Actuator {
            id: ObjectId::new(),
            number: number.to_string(),
            name: format!("Att {number}"),
            name_lower: format!("att {number}"),
            description: String::new(),
            enabled,
            allowed_extensions: Vec::new(),
            external_class: None,
            error_sound: None,
            limits: ActuatorLimits { total_s: 30 },
            steps: serde_json::from_value(steps).unwrap(),
            created_at: now,
            updated_at: now,
        };
        self.db
            .collection::<Actuator>(ACTUATORS_COLLECTION)
            .insert_one(&actuator)
            .await
            .unwrap();
        actuator.id
    }

    /// Lo `StasisStart` di `channel`: context e stato sono quelli dati al
    /// finto (`CONTEXT`, `CHANNEL(state)`), come li porta l'evento di
    /// Asterisk (spec del pezzo 3, §10.1); nessuno dei due, se mancano.
    pub(crate) fn start(&self, channel: &str, args: &[&str]) {
        self.events
            .send(StasisMessage {
                channel: channel.to_string(),
                event: StasisEvent::Start {
                    channel: channel.to_string(),
                    args: args.iter().map(|a| (*a).to_string()).collect(),
                    context: self.ari.var(channel, "CONTEXT"),
                    state: self.ari.var(channel, "CHANNEL(state)"),
                },
            })
            .unwrap();
    }

    /// Instradamento dinamico `name` scritto direttamente, con ripiego
    /// l'interno 200 e `total_s` 30.
    pub(crate) async fn route(&self, name: &str, enabled: bool, steps: Value) -> ObjectId {
        self.route_with(name, enabled, steps, 30).await
    }

    pub(crate) async fn route_with(
        &self,
        name: &str,
        enabled: bool,
        steps: Value,
        total_s: u32,
    ) -> ObjectId {
        let now = DateTime::now();
        let route = DynamicRoute {
            id: ObjectId::new(),
            name: name.to_string(),
            description: String::new(),
            enabled,
            fallback: serde_json::from_value(fallback_200()).unwrap(),
            external_class: None,
            limits: FlowLimits { total_s },
            steps: serde_json::from_value(steps).unwrap(),
            created_at: now,
            updated_at: now,
        };
        self.db
            .collection::<DynamicRoute>(DYNAMIC_ROUTES_COLLECTION)
            .insert_one(&route)
            .await
            .unwrap();
        route.id
    }

    /// Chiamata `channel` già risposta verso l'instradamento `id`, nel
    /// context dell'instradamento `name`.
    pub(crate) fn call_route(&self, channel: &str, id: &ObjectId, name: &str) {
        self.ari.set_var(channel, "CHANNEL(state)", "Up");
        self.in_context(channel, &route_context(name));
        self.start(channel, &["route", "acme", &id.to_hex()]);
    }

    /// Chiamata `channel` già risposta verso l'attuatore `id` (numero 600).
    pub(crate) fn call(&self, channel: &str, id: &ObjectId) {
        self.call_number(channel, id, "600");
    }

    /// Chiamata `channel` già risposta, nel context dell'attuatore `number`.
    pub(crate) fn call_number(&self, channel: &str, id: &ObjectId, number: &str) {
        self.ari.set_var(channel, "CHANNEL(state)", "Up");
        self.in_context(channel, &format!("tenant-acme-act_{number}"));
        self.start(channel, &["actuator", "acme", &id.to_hex()]);
    }

    /// Il canale esegue `Stasis()` nel context `context`, che ha `err`.
    pub(crate) fn in_context(&self, channel: &str, context: &str) {
        self.ari.set_var(channel, "CONTEXT", context);
        self.ari
            .set_var(channel, &format!("DIALPLAN_EXISTS({context},err,1)"), "1");
    }

    pub(crate) fn end(&self, channel: &str) {
        self.events
            .send(StasisMessage {
                channel: channel.to_string(),
                event: StasisEvent::End {
                    channel: channel.to_string(),
                },
            })
            .unwrap();
    }

    /// Azioni del finto sul canale `channel`, in ordine.
    pub(crate) fn actions_of(&self, channel: &str) -> Vec<String> {
        self.ari
            .actions()
            .into_iter()
            .filter(|action| action.split(' ').nth(1) == Some(channel))
            .collect()
    }

    pub(crate) async fn runs(&self, filter: Document) -> Vec<Document> {
        use futures::TryStreamExt;
        self.db
            .collection::<Document>(FLOW_RUNS_COLLECTION)
            .find(filter)
            .await
            .unwrap()
            .try_collect()
            .await
            .unwrap()
    }

    pub(crate) async fn count(&self, outcome: &str) -> usize {
        self.runs(doc! { "outcome": outcome }).await.len()
    }
}

/// Aspetta che `check` sia vera (al più 10 s).
pub(crate) async fn until<F, Fut>(what: &str, mut check: F)
where
    F: FnMut() -> Fut,
    Fut: Future<Output = bool>,
{
    for _ in 0..400 {
        if check().await {
            return;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("non è successo: {what}");
}

fn position(actions: &[String], wanted: &str) -> usize {
    actions
        .iter()
        .position(|a| a == wanted)
        .unwrap_or_else(|| panic!("manca «{wanted}» in {actions:?}"))
}

fn goto_201() -> Value {
    json!([
        { "type": "set", "var": "x", "value": "1" },
        { "type": "goto", "destination": { "kind": "extension", "number": "201" } }
    ])
}

/// `g` + SHA-256 di `{"kind":"extension","number":"201"}` (Ruling P2).
const G_201: &str = "g3d3637396480";

#[tokio::test]
async fn bad_args_go_to_err() {
    let h = harness().await;
    let id = h.actuator("600", true, json!([{ "type": "hangup" }])).await;
    let hex = id.to_hex();
    let cases: [(&str, Vec<&str>); 5] = [
        ("c1", vec!["actuator", "acme"]),
        ("c2", vec!["route", "acme", &hex]),
        ("c3", vec!["actuator", "nessuno", &hex]),
        ("c4", vec!["actuator", "acme", "non-un-id"]),
        ("c5", vec!["actuator", "acme", &hex, "in-piu"]),
    ];
    for (channel, args) in &cases {
        h.ari.set_var(channel, "CHANNEL(state)", "Up");
        h.start(channel, args);
    }
    // Con il context del canale noto (e un `err` che c'è) si va lì.
    h.ari.set_var("c7", "CHANNEL(state)", "Up");
    h.in_context("c7", CONTEXT_600);
    h.start("c7", &["actuator", "acme"]);
    let err7 = format!("continue c7 {CONTEXT_600},err,1");
    until(&err7, || async { h.ari.has(&err7) }).await;
    assert_eq!(
        h.actions_of("c7"),
        vec!["setvar c7 TIMEOUT(absolute)=0".to_string(), err7]
    );
    // Context `tenant-…` senza `err` (non è di un attuatore): sul posto.
    h.ari.set_var("c8", "CHANNEL(state)", "Up");
    h.ari.set_var("c8", "CONTEXT", "tenant-acme-sys_internal");
    h.start("c8", &["actuator", "acme"]);
    until("c8 sul posto", || async { h.ari.has("continue c8 ,,0") }).await;
    assert_eq!(h.actions_of("c8"), vec!["continue c8 ,,0".to_string()]);
    for (channel, _) in &cases {
        let wanted = format!("continue {channel} ,,0");
        until(&wanted, || async { h.ari.has(&wanted) }).await;
        // Context ignoto: niente azzeramento, la rete di 3 s resta.
        assert_eq!(h.actions_of(channel), vec![wanted.clone()], "{channel}");
    }
    // Un id valido di un attuatore che non c'è: il context non si conosce.
    h.ari.set_var("c6", "CHANNEL(state)", "Up");
    h.start("c6", &["actuator", "acme", &ObjectId::new().to_hex()]);
    until("c6 a err", || async { h.ari.has("continue c6 ,,0") }).await;
    assert!(h.runs(doc! {}).await.is_empty(), "nessuna esecuzione");
}

#[tokio::test]
async fn disabled_actuator_goes_to_err() {
    let h = harness().await;
    let id = h.actuator("600", false, goto_201()).await;
    h.call("c1", &id);
    let wanted = format!("continue c1 {CONTEXT_600},err,1");
    until(&wanted, || async { h.ari.has(&wanted) }).await;
    assert_eq!(
        h.actions_of("c1"),
        vec!["setvar c1 TIMEOUT(absolute)=0".to_string(), wanted]
    );
    // Ruling P8: un attuatore spento non scrive nulla.
    assert!(h.runs(doc! {}).await.is_empty());
}

#[tokio::test]
async fn safety_net_set_then_reset_before_continue() {
    let h = harness().await;
    let id = h.actuator("600", true, goto_201()).await;
    h.ari.set_var(
        "c1",
        &format!("DIALPLAN_EXISTS({CONTEXT_600},{G_201},1)"),
        "1",
    );
    h.call("c1", &id);
    let wanted = format!("continue c1 {CONTEXT_600},{G_201},1");
    until(&wanted, || async { h.ari.has(&wanted) }).await;
    let actions = h.actions_of("c1");
    // total_s 30 + 15 di margine.
    let net = position(&actions, "setvar c1 TIMEOUT(absolute)=45");
    let handled = position(&actions, "setvar c1 YGG_FLOW_HANDLED=1");
    let reset = position(&actions, "setvar c1 TIMEOUT(absolute)=0");
    let cont = position(&actions, &wanted);
    assert_eq!(
        net, 0,
        "la rete di sicurezza è la prima azione: {actions:?}"
    );
    assert!(
        net < handled && handled < reset && reset < cont,
        "{actions:?}"
    );
    assert_eq!(reset + 1, cont);
    // Canale già risposto: niente squillo né risposta.
    assert!(
        !actions
            .iter()
            .any(|a| a.starts_with("ring ") || a.starts_with("answer "))
    );
}

#[tokio::test]
async fn goto_continues_to_hashed_exten() {
    let h = harness().await;
    let id = h.actuator("600", true, goto_201()).await;
    h.ari.set_var(
        "c1",
        &format!("DIALPLAN_EXISTS({CONTEXT_600},{G_201},1)"),
        "1",
    );
    h.call("c1", &id);
    let wanted = format!("continue c1 {CONTEXT_600},{G_201},1");
    until(&wanted, || async { h.ari.has(&wanted) }).await;
    assert!(h.ari.has("setvar c1 YGG_FLOW_HANDLED=1"));
    assert!(!h.ari.has(&format!("continue c1 {CONTEXT_600},err,1")));
    until("esito goto", || async { h.count("goto").await == 1 }).await;
    let run = h.runs(doc! {}).await.remove(0);
    let destination = run.get_document("destination").unwrap();
    assert_eq!(destination.get_str("kind").unwrap(), "extension");
    assert_eq!(destination.get_str("number").unwrap(), "201");
    assert_eq!(run.get_str("call_id").unwrap(), "c1");
    assert_eq!(run.get_array("steps").unwrap().len(), 2);
}

#[tokio::test]
async fn failed_goto_continue_goes_to_err() {
    let h = harness().await;
    let id = h.actuator("600", true, goto_201()).await;
    // c1: la destinazione non c'è più nel dialplan (DIALPLAN_EXISTS vuoto).
    h.call("c1", &id);
    let err1 = format!("continue c1 {CONTEXT_600},err,1");
    until(&err1, || async { h.ari.has(&err1) }).await;
    let actions = h.actions_of("c1");
    assert!(
        !actions.iter().any(|a| a.contains(G_201)),
        "nessun continue verso g…: {actions:?}"
    );
    assert_eq!(actions[actions.len() - 2], "setvar c1 TIMEOUT(absolute)=0");

    // c2: l'exten c'è ma Asterisk rifiuta il primo continue.
    h.ari.set_var(
        "c2",
        &format!("DIALPLAN_EXISTS({CONTEXT_600},{G_201},1)"),
        "1",
    );
    h.ari.fail("continue_in_dialplan", 1);
    h.call("c2", &id);
    let err2 = format!("continue c2 {CONTEXT_600},err,1");
    until(&err2, || async { h.ari.has(&err2) }).await;
    let actions = h.actions_of("c2");
    let first = position(&actions, &format!("continue c2 {CONTEXT_600},{G_201},1"));
    let second = position(&actions, &err2);
    assert!(first < second);
    assert_eq!(actions[first - 1], "setvar c2 TIMEOUT(absolute)=0");
    assert_eq!(actions[second - 1], "setvar c2 TIMEOUT(absolute)=0");
    until("due esiti failed", || async {
        h.count("failed").await == 2
    })
    .await;
    // Il registro dice quale passo: il `goto` (indice 1), codice `call`.
    for run in h.runs(doc! { "outcome": "failed" }).await {
        let error = run.get_document("error").unwrap();
        assert_eq!(error.get_str("code").unwrap(), "call");
        assert_eq!(error.get_str("step").unwrap(), "1");
    }
}

/// Il chiamante riaggancia mentre il server legge tenant e attuatore (per
/// esempio `T` scattato dopo un MongoDB lento): la sessione esce senza
/// toccare il canale (niente rete di sicurezza, niente `continue`, niente
/// riaggancio) e senza documento.
#[tokio::test]
async fn hung_up_during_admission_leaves_channel_alone() {
    let h = harness().await;
    let id = h.actuator("600", true, goto_201()).await;
    *h.ari.get_variable_delay.lock().unwrap() = Duration::from_millis(300);
    h.call("c1", &id);
    h.end("c1");
    // Un'altra chiamata dopo: quando ha finito, c1 ha avuto tutto il tempo.
    *h.ari.get_variable_delay.lock().unwrap() = Duration::ZERO;
    tokio::time::sleep(Duration::from_millis(600)).await;
    h.ari.set_var(
        "c2",
        &format!("DIALPLAN_EXISTS({CONTEXT_600},{G_201},1)"),
        "1",
    );
    h.call("c2", &id);
    until("c2 al goto", || async { h.count("goto").await == 1 }).await;
    assert_eq!(h.actions_of("c1"), Vec::<String>::new());
    assert_eq!(h.runs(doc! { "call_id": "c1" }).await.len(), 0);
}

#[tokio::test]
async fn failure_goes_to_err() {
    let h = harness().await;
    let id = h
        .actuator(
            "600",
            true,
            json!([
                { "type": "http", "method": "GET", "url": "https://blocked.test/apri" },
                { "type": "hangup" }
            ]),
        )
        .await;
    h.call("c1", &id);
    let wanted = format!("continue c1 {CONTEXT_600},err,1");
    until(&wanted, || async { h.ari.has(&wanted) }).await;
    until("esito failed", || async { h.count("failed").await == 1 }).await;
    let run = h.runs(doc! {}).await.remove(0);
    let error = run.get_document("error").unwrap();
    assert_eq!(error.get_str("code").unwrap(), "blocked");
    assert_eq!(error.get_str("step").unwrap(), "0");
    assert!(!h.ari.has("hangup c1"));
}

#[tokio::test]
async fn every_continue_resets_timeout() {
    let h = harness().await;
    let goto = h.actuator("600", true, goto_201()).await;
    let off = h.actuator("601", false, goto_201()).await;
    let broken = h
        .actuator(
            "602",
            true,
            json!([{ "type": "http", "method": "GET", "url": "https://blocked.test/" }]),
        )
        .await;
    h.ari.set_var(
        "c1",
        &format!("DIALPLAN_EXISTS({CONTEXT_600},{G_201},1)"),
        "1",
    );
    h.call("c1", &goto);
    h.call("c2", &goto);
    h.call_number("c3", &off, "601");
    h.call_number("c4", &broken, "602");
    h.ari.set_var("c5", "CHANNEL(state)", "Up");
    h.in_context("c5", CONTEXT_600);
    h.start("c5", &["actuator"]);
    // Gli stessi casi per gli instradamenti, più la fine senza `goto`.
    let r_goto = h.route("r_goto", true, goto_201()).await;
    let r_off = h.route("r_off", false, goto_201()).await;
    let r_broken = h
        .route(
            "r_broken",
            true,
            json!([{ "type": "http", "method": "GET", "url": "https://blocked.test/" }]),
        )
        .await;
    let r_open = h
        .route(
            "r_open",
            true,
            json!([{ "type": "set", "var": "x", "value": "1" }]),
        )
        .await;
    h.ari.set_var(
        "r1",
        &format!("DIALPLAN_EXISTS({},{G_201},1)", route_context("r_goto")),
        "1",
    );
    h.call_route("r1", &r_goto, "r_goto");
    h.call_route("r2", &r_goto, "r_goto");
    h.call_route("r3", &r_off, "r_off");
    h.call_route("r4", &r_broken, "r_broken");
    h.call_route("r5", &r_open, "r_open");
    let channels = ["c1", "c2", "c3", "c4", "c5", "r1", "r2", "r3", "r4", "r5"];
    for channel in channels {
        until(channel, || async {
            h.actions_of(channel)
                .iter()
                .any(|a| a.starts_with("continue "))
        })
        .await;
    }
    // Il tempo di finire i rami d'errore.
    tokio::time::sleep(Duration::from_millis(300)).await;
    for channel in channels {
        let actions = h.actions_of(channel);
        for (index, action) in actions.iter().enumerate() {
            if action.starts_with("continue ") {
                assert!(index > 0, "{channel}: {actions:?}");
                assert_eq!(
                    actions[index - 1],
                    format!("setvar {channel} TIMEOUT(absolute)=0"),
                    "{channel}: {actions:?}"
                );
            }
        }
    }
}

#[tokio::test]
async fn ring_before_first_step_when_unanswered() {
    let h = harness().await;
    let id = h
        .actuator(
            "600",
            true,
            json!([{ "type": "play", "sound": "benvenuto" }, { "type": "hangup" }]),
        )
        .await;
    h.ari.set_var("c1", "CHANNEL(state)", "Ring");
    h.in_context("c1", CONTEXT_600);
    h.start("c1", &["actuator", "acme", &id.to_hex()]);
    let wanted = format!("continue c1 {CONTEXT_600},err,1");
    until(&wanted, || async { h.ari.has(&wanted) }).await;
    let actions = h.actions_of("c1");
    let net = position(&actions, "setvar c1 TIMEOUT(absolute)=45");
    let ring = position(&actions, "ring c1");
    let answer = position(&actions, "answer c1");
    assert!(net < ring && ring < answer, "{actions:?}");
    // L'audio non è nella libreria: il passo fallisce.
    until("esito failed", || async { h.count("failed").await == 1 }).await;
    let run = h.runs(doc! {}).await.remove(0);
    assert_eq!(
        run.get_document("error").unwrap().get_str("code").unwrap(),
        "sound_missing"
    );
}

/// 20 esecuzioni in attesa di un minuto.
async fn twenty_waiting(h: &Harness) -> ObjectId {
    let id = h
        .actuator("600", true, json!([{ "type": "wait", "seconds": 60 }]))
        .await;
    for n in 0..20 {
        h.call(&format!("w{n}"), &id);
    }
    until("20 in corso", || async { h.count("running").await == 20 }).await;
    id
}

#[tokio::test]
async fn concurrency_limit_rejects() {
    let h = harness().await;
    let id = twenty_waiting(&h).await;
    h.call("w20", &id);
    let wanted = format!("continue w20 {CONTEXT_600},err,1");
    until(&wanted, || async { h.ari.has(&wanted) }).await;
    until("rifiutata", || async { h.count("rejected").await == 1 }).await;
    let rejected = h.runs(doc! { "outcome": "rejected" }).await.remove(0);
    assert_eq!(rejected.get_str("call_id").unwrap(), "w20");
    assert!(rejected.get_array("steps").unwrap().is_empty());
    assert_eq!(h.count("running").await, 20);
    assert!(!h.ari.has("setvar w20 TIMEOUT(absolute)=45"));
}

#[tokio::test]
async fn concurrency_slot_freed_after_hangup() {
    let h = harness().await;
    let id = twenty_waiting(&h).await;
    h.end("w0");
    until("riaggancio", || async {
        h.count("caller_hangup").await == 1
    })
    .await;
    let ended = h.runs(doc! { "outcome": "caller_hangup" }).await.remove(0);
    assert_eq!(ended.get_str("call_id").unwrap(), "w0");
    // Il posto torna libero (il permesso cade a fine sessione).
    until("posto libero", || async {
        h.call("w20", &id);
        tokio::time::sleep(Duration::from_millis(200)).await;
        h.runs(doc! { "call_id": "w20", "outcome": "running" })
            .await
            .len()
            == 1
            || {
                // Rifiutata perché arrivata prima del rilascio: si riprova.
                h.db.collection::<Document>(FLOW_RUNS_COLLECTION)
                    .delete_many(doc! { "call_id": "w20" })
                    .await
                    .unwrap();
                false
            }
    })
    .await;
    assert_eq!(h.count("running").await, 20);
}

fn app_channel(id: &str, actuator: &ObjectId) -> AriChannel {
    AriChannel {
        id: id.to_string(),
        name: format!("PJSIP/acme-100-{id}"),
        state: "Up".to_string(),
        caller: Default::default(),
        connected: Default::default(),
        dialplan: Some(DialplanCep {
            context: CONTEXT_600.to_string(),
            exten: "s".to_string(),
            priority: 3,
            app_name: "Stasis".to_string(),
            app_data: format!("yggdrasil-heimdall,actuator,acme,{}", actuator.to_hex()),
        }),
        creationtime: String::new(),
        channelvars: Default::default(),
    }
}

#[tokio::test]
async fn reconcile_orphans_and_interrupts() {
    let h = harness().await;
    let id = h
        .actuator("600", true, json!([{ "type": "wait", "seconds": 60 }]))
        .await;
    // Una sessione viva, col suo canale ancora in Asterisk.
    h.call("live", &id);
    until("in corso", || async { h.count("running").await == 1 }).await;
    h.ari.add_channel(app_channel("live", &id));
    // Un canale dell'applicazione senza sessione (server riavviato) e un
    // documento rimasto `running` di un'esecuzione precedente.
    h.ari.add_channel(app_channel("orphan", &id));
    h.ari.set_var(
        "orphan",
        &format!("DIALPLAN_EXISTS({CONTEXT_600},err,1)"),
        "1",
    );
    let stale = ObjectId::new();
    h.db.collection::<Document>(FLOW_RUNS_COLLECTION)
        .insert_one(doc! {
            "_id": stale,
            "flow": { "kind": "actuator", "id": id, "number": "600", "name": "Att 600" },
            "call_id": "old", "caller_number": "", "dialed": "",
            "started_at": DateTime::now(), "outcome": "running", "steps": []
        })
        .await
        .unwrap();
    h.events
        .send(StasisMessage {
            channel: String::new(),
            event: StasisEvent::Connected,
        })
        .unwrap();
    let wanted = format!("continue orphan {CONTEXT_600},err,1");
    until(&wanted, || async { h.ari.has(&wanted) }).await;
    assert_eq!(
        h.actions_of("orphan"),
        vec!["setvar orphan TIMEOUT(absolute)=0".to_string(), wanted]
    );
    until("interrotta", || async {
        h.runs(doc! { "_id": stale, "outcome": "interrupted" })
            .await
            .len()
            == 1
    })
    .await;
    // Quella della sessione viva resta `running` e il suo canale non si tocca.
    assert_eq!(
        h.runs(doc! { "call_id": "live", "outcome": "running" })
            .await
            .len(),
        1
    );
    assert!(
        !h.actions_of("live")
            .iter()
            .any(|a| a.starts_with("continue "))
    );
}

#[tokio::test]
async fn predefined_variables_from_channel() {
    let h = harness().await;
    let id = h
        .actuator(
            "600",
            true,
            json!([
                { "type": "set", "var": "tutto", "value":
                  "{{caller.number}}|{{caller.name}}|{{caller.extension}}|{{call.dialed}}|{{call.id}}|{{flow.kind}}|{{flow.number}}|{{flow.name}}|{{tenant.slug}}" },
                { "type": "hangup" }
            ]),
        )
        .await;
    h.ari.set_var("c1", "CALLERID(num)", "3331234567");
    h.ari.set_var("c1", "CALLERID(name)", "Mario Rossi");
    h.ari.set_var("c1", "CALLERID(dnid)", "0612345");
    h.ari.set_var("c1", "YGG_AGENT", "101");
    h.call("c1", &id);
    until("hangup", || async { h.ari.has("hangup c1") }).await;
    until("esito hangup", || async { h.count("hangup").await == 1 }).await;
    let run = h.runs(doc! {}).await.remove(0);
    assert_eq!(run.get_str("caller_number").unwrap(), "3331234567");
    assert_eq!(run.get_str("dialed").unwrap(), "0612345");
    let step = run.get_array("steps").unwrap()[0]
        .as_document()
        .unwrap()
        .clone();
    let var = step.get_array("vars").unwrap()[0]
        .as_document()
        .unwrap()
        .clone();
    assert_eq!(var.get_str("name").unwrap(), "tutto");
    assert_eq!(
        var.get_str("value").unwrap(),
        "3331234567|Mario Rossi|101|0612345|c1|actuator|600|Att 600|acme"
    );
    // Niente `continue` dopo un passo `hangup`.
    assert!(
        !h.actions_of("c1")
            .iter()
            .any(|a| a.starts_with("continue "))
    );
}

impl Harness {
    fn dtmf(&self, channel: &str, digit: &str) {
        self.events
            .send(StasisMessage {
                channel: channel.to_string(),
                event: StasisEvent::Dtmf {
                    channel: channel.to_string(),
                    digit: digit.to_string(),
                },
            })
            .unwrap();
    }

    /// Id della riproduzione avviata sul canale (`play {canale} {id} …`).
    fn playback_id(&self, channel: &str) -> Option<String> {
        self.actions_of(channel)
            .iter()
            .find(|a| a.starts_with("play "))
            .and_then(|a| a.split(' ').nth(2).map(str::to_string))
    }
}

async fn library_sound(h: &Harness, name: &str) {
    yggdrasil_telephony::sound::create_sound(
        &h.db,
        name,
        None,
        yggdrasil_telephony::sound::SoundOrigin::Uploaded,
        1000,
        None,
    )
    .await
    .unwrap();
}

#[tokio::test]
async fn prompt_stopped_by_digit_and_digits_read() {
    let h = harness().await;
    library_sound(&h, "chiedi_codice").await;
    let id = h
        .actuator(
            "600",
            true,
            json!([
                { "type": "read_digits", "var": "codice", "prompt": "chiedi_codice",
                  "max_digits": 4, "timeout_s": 5, "terminator": "#" },
                { "type": "hangup" }
            ]),
        )
        .await;
    h.call("c1", &id);
    until("audio avviato", || async { h.playback_id("c1").is_some() }).await;
    let playback = h.playback_id("c1").unwrap();
    let play = h
        .actions_of("c1")
        .into_iter()
        .find(|a| a.starts_with("play "))
        .unwrap();
    assert!(
        play.ends_with(&format!(
            "sound:{}/sounds/acme/chiedi_codice",
            h._dir.path().display()
        )),
        "{play}"
    );
    h.dtmf("c1", "4");
    let stop = format!("stop_playback {playback}");
    until(&stop, || async { h.ari.has(&stop) }).await;
    h.dtmf("c1", "2");
    h.dtmf("c1", "#");
    until("esito hangup", || async { h.count("hangup").await == 1 }).await;
    let run = h.runs(doc! {}).await.remove(0);
    let var = run.get_array("steps").unwrap()[0]
        .as_document()
        .unwrap()
        .get_array("vars")
        .unwrap()[0]
        .as_document()
        .unwrap()
        .clone();
    assert_eq!(var.get_str("value").unwrap(), "42");
    // Canale già risposto: nessun `answer`.
    assert!(!h.ari.has("answer c1"));
}

#[tokio::test]
async fn playback_stopped_on_caller_hangup() {
    let h = harness().await;
    library_sound(&h, "musica").await;
    let id = h
        .actuator("600", true, json!([{ "type": "play", "sound": "musica" }]))
        .await;
    h.call("c1", &id);
    until("audio avviato", || async { h.playback_id("c1").is_some() }).await;
    let playback = h.playback_id("c1").unwrap();
    h.end("c1");
    let stop = format!("stop_playback {playback}");
    until(&stop, || async { h.ari.has(&stop) }).await;
    until("riaggancio", || async {
        h.count("caller_hangup").await == 1
    })
    .await;
    let run = h.runs(doc! {}).await.remove(0);
    let step = run.get_array("steps").unwrap()[0]
        .as_document()
        .unwrap()
        .clone();
    assert_eq!(step.get_str("result").unwrap(), "cancelled");
}

#[tokio::test]
async fn playback_finished_is_not_stopped() {
    let h = harness().await;
    library_sound(&h, "musica").await;
    let id = h
        .actuator(
            "600",
            true,
            json!([{ "type": "play", "sound": "musica" }, { "type": "hangup" }]),
        )
        .await;
    h.call("c1", &id);
    until("audio avviato", || async { h.playback_id("c1").is_some() }).await;
    let playback = h.playback_id("c1").unwrap();
    // Una cifra durante un audio senza interruzione si scarta.
    h.dtmf("c1", "5");
    h.events
        .send(StasisMessage {
            channel: "c1".to_string(),
            event: StasisEvent::PlaybackFinished {
                id: playback.clone(),
            },
        })
        .unwrap();
    until("esito hangup", || async { h.count("hangup").await == 1 }).await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(h.ari.count("stop_playback"), 0);
}

/// Il riaggancio durante un audio arriva come `PlaybackFinished` e poi, dopo
/// un attimo, come fine del canale: l'esito è `caller_hangup`, non `completed`.
#[tokio::test]
async fn hangup_right_after_playback_finished_is_caller_hangup() {
    let h = harness().await;
    library_sound(&h, "musica").await;
    let id = h
        .actuator("600", true, json!([{ "type": "play", "sound": "musica" }]))
        .await;
    h.call("c1", &id);
    until("audio avviato", || async { h.playback_id("c1").is_some() }).await;
    let playback = h.playback_id("c1").unwrap();
    h.events
        .send(StasisMessage {
            channel: "c1".to_string(),
            event: StasisEvent::PlaybackFinished { id: playback },
        })
        .unwrap();
    tokio::time::sleep(Duration::from_millis(50)).await;
    h.end("c1");
    until("riaggancio", || async {
        h.count("caller_hangup").await == 1
    })
    .await;
    assert_eq!(h.count("completed").await, 0);
}

#[tokio::test]
async fn context_mismatch_goes_to_err() {
    let h = harness().await;
    let id = h.actuator("600", true, goto_201()).await;
    // Argomenti dell'attuatore 600 da un canale nel context del 601.
    h.ari.set_var("c1", "CHANNEL(state)", "Up");
    h.in_context("c1", "tenant-acme-act_601");
    h.start("c1", &["actuator", "acme", &id.to_hex()]);
    let wanted = "continue c1 tenant-acme-act_601,err,1".to_string();
    until(&wanted, || async { h.ari.has(&wanted) }).await;
    assert_eq!(
        h.actions_of("c1"),
        vec!["setvar c1 TIMEOUT(absolute)=0".to_string(), wanted]
    );
    // Context illeggibile: sul posto, senza eseguire nulla.
    h.ari.set_var("c2", "CHANNEL(state)", "Up");
    h.start("c2", &["actuator", "acme", &id.to_hex()]);
    until("c2 sul posto", || async { h.ari.has("continue c2 ,,0") }).await;
    assert_eq!(h.actions_of("c2"), vec!["continue c2 ,,0".to_string()]);
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(h.runs(doc! {}).await.is_empty(), "nessuna esecuzione");
}

#[tokio::test]
async fn missing_state_does_not_ring() {
    let h = harness().await;
    let id = h.actuator("600", true, json!([{ "type": "hangup" }])).await;
    h.in_context("c1", CONTEXT_600);
    h.start("c1", &["actuator", "acme", &id.to_hex()]);
    until("hangup", || async { h.ari.has("hangup c1") }).await;
    let actions = h.actions_of("c1");
    assert_eq!(actions[0], "setvar c1 TIMEOUT(absolute)=45");
    assert!(
        !actions.iter().any(|a| a.starts_with("ring ")),
        "{actions:?}"
    );
}

// --- Instradamenti dinamici (spec del pezzo 3, §10) ---

/// Il documento di `channel`, quando ha l'esito `outcome`.
async fn run_of(h: &Harness, channel: &str, outcome: &str) -> Document {
    until(&format!("{channel} {outcome}"), || async {
        h.runs(doc! { "call_id": channel, "outcome": outcome })
            .await
            .len()
            == 1
    })
    .await;
    h.runs(doc! { "call_id": channel }).await.remove(0)
}

/// Il documento dice che la chiamata è uscita dal ripiego: `fallback` e la
/// copia del ripiego in `destination`.
fn assert_fallback(run: &Document) {
    assert_eq!(run.get_bool("fallback"), Ok(true), "{run:?}");
    let destination = run.get_document("destination").unwrap();
    assert_eq!(destination.get_str("kind").unwrap(), "extension");
    assert_eq!(destination.get_str("number").unwrap(), "200");
}

#[tokio::test]
async fn route_admitted() {
    let h = harness().await;
    let id = h.route("cattivi", true, goto_201()).await;
    h.ari.set_var(
        "c1",
        &format!("DIALPLAN_EXISTS({},{G_201},1)", route_context("cattivi")),
        "1",
    );
    h.call_route("c1", &id, "cattivi");
    let run = run_of(&h, "c1", "goto").await;
    let flow = run.get_document("flow").unwrap();
    assert_eq!(flow.get_str("kind").unwrap(), "dynamic_route");
    assert_eq!(flow.get_object_id("id").unwrap(), id);
    assert_eq!(flow.get_str("name").unwrap(), "cattivi");
    assert_eq!(flow.get_str("number").unwrap(), "");
    assert_eq!(run.get_bool("fallback"), Ok(false));
    // total_s 30 + 15 di margine, prima di tutto.
    assert_eq!(h.actions_of("c1")[0], "setvar c1 TIMEOUT(absolute)=45");
}

#[tokio::test]
async fn route_context_mismatch_left_in_place() {
    let h = harness().await;
    let id = h.route("cattivi", true, goto_201()).await;
    // Argomenti di `cattivi` da un canale nel context di un altro.
    let other = route_context("altro");
    h.ari.set_var("c1", "CHANNEL(state)", "Up");
    h.in_context("c1", &other);
    h.start("c1", &["route", "acme", &id.to_hex()]);
    let wanted = format!("continue c1 {other},err,1");
    until(&wanted, || async { h.ari.has(&wanted) }).await;
    assert_eq!(
        h.actions_of("c1"),
        vec!["setvar c1 TIMEOUT(absolute)=0".to_string(), wanted]
    );
    // Lo `StasisStart` senza context: sul posto, senza eseguire nulla.
    h.ari.set_var("c2", "CHANNEL(state)", "Up");
    h.start("c2", &["route", "acme", &id.to_hex()]);
    until("c2 sul posto", || async { h.ari.has("continue c2 ,,0") }).await;
    assert_eq!(h.actions_of("c2"), vec!["continue c2 ,,0".to_string()]);
    // Un attuatore negli argomenti `route` non è un instradamento.
    let actuator = h.actuator("600", true, goto_201()).await;
    h.ari.set_var("c3", "CHANNEL(state)", "Up");
    h.in_context("c3", CONTEXT_600);
    h.start("c3", &["route", "acme", &actuator.to_hex()]);
    let err3 = format!("continue c3 {CONTEXT_600},err,1");
    until(&err3, || async { h.ari.has(&err3) }).await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(h.runs(doc! {}).await.is_empty(), "nessuna esecuzione");
}

#[tokio::test]
async fn no_context_or_state_reads_on_entry() {
    let h = harness().await;
    let route = h
        .route("cattivi", true, json!([{ "type": "hangup" }]))
        .await;
    let actuator = h.actuator("600", true, json!([{ "type": "hangup" }])).await;
    // Canali che squillano: lo stato arriva solo dallo `StasisStart`.
    h.ari.set_var("r1", "CHANNEL(state)", "Ring");
    h.in_context("r1", &route_context("cattivi"));
    h.start("r1", &["route", "acme", &route.to_hex()]);
    h.ari.set_var("a1", "CHANNEL(state)", "Ring");
    h.in_context("a1", CONTEXT_600);
    h.start("a1", &["actuator", "acme", &actuator.to_hex()]);
    for channel in ["r1", "a1"] {
        let hangup = format!("hangup {channel}");
        until(&hangup, || async { h.ari.has(&hangup) }).await;
        assert!(h.ari.has(&format!("ring {channel}")), "{channel}");
        let reads = h.ari.reads_of(channel);
        assert!(
            !reads
                .iter()
                .any(|name| name == "CONTEXT" || name == "CHANNEL(state)"),
            "{channel}: {reads:?}"
        );
    }
}

#[tokio::test]
async fn route_goto_continues_to_hashed_exten() {
    let h = harness().await;
    let id = h.route("cattivi", true, goto_201()).await;
    let context = route_context("cattivi");
    h.ari
        .set_var("c1", &format!("DIALPLAN_EXISTS({context},{G_201},1)"), "1");
    h.call_route("c1", &id, "cattivi");
    let wanted = format!("continue c1 {context},{G_201},1");
    until(&wanted, || async { h.ari.has(&wanted) }).await;
    assert!(h.ari.has("setvar c1 YGG_FLOW_HANDLED=1"));
    assert!(!h.ari.has(&format!("continue c1 {context},err,1")));
    let run = run_of(&h, "c1", "goto").await;
    let destination = run.get_document("destination").unwrap();
    assert_eq!(destination.get_str("number").unwrap(), "201");
    assert_eq!(run.get_bool("fallback"), Ok(false));
}

#[tokio::test]
async fn route_completed_goes_to_fallback() {
    let h = harness().await;
    let id = h
        .route(
            "cattivi",
            true,
            json!([{ "type": "set", "var": "x", "value": "1" }]),
        )
        .await;
    h.call_route("c1", &id, "cattivi");
    let wanted = format!("continue c1 {},err,1", route_context("cattivi"));
    until(&wanted, || async { h.ari.has(&wanted) }).await;
    let run = run_of(&h, "c1", "completed").await;
    assert_fallback(&run);
    assert_eq!(run.get_array("steps").unwrap().len(), 1);
    // Il ripiego decide: niente riaggancio.
    assert!(!h.ari.has("hangup c1"));
    let actions = h.actions_of("c1");
    assert_eq!(actions[actions.len() - 2], "setvar c1 TIMEOUT(absolute)=0");
}

#[tokio::test]
async fn route_failures_go_to_err() {
    let h = harness().await;
    let broken = h
        .route(
            "rotto",
            true,
            json!([{ "type": "http", "method": "GET", "url": "https://blocked.test/" }]),
        )
        .await;
    let slow = h
        .route_with("lento", true, json!([{ "type": "wait", "seconds": 60 }]), 1)
        .await;
    // La destinazione del `goto` manca dal dialplan (DIALPLAN_EXISTS vuoto).
    let missing = h.route("assente", true, goto_201()).await;
    h.call_route("c1", &broken, "rotto");
    h.call_route("c2", &slow, "lento");
    h.call_route("c3", &missing, "assente");
    for (channel, name, outcome) in [
        ("c1", "rotto", "failed"),
        ("c2", "lento", "timed_out"),
        ("c3", "assente", "failed"),
    ] {
        let wanted = format!("continue {channel} {},err,1", route_context(name));
        until(&wanted, || async { h.ari.has(&wanted) }).await;
        let run = run_of(&h, channel, outcome).await;
        assert_fallback(&run);
        assert!(!h.ari.has(&format!("hangup {channel}")), "{channel}");
    }
    let run = h.runs(doc! { "call_id": "c3" }).await.remove(0);
    let error = run.get_document("error").unwrap();
    assert_eq!(error.get_str("code").unwrap(), "call");
    assert_eq!(error.get_str("step").unwrap(), "1");
}

#[tokio::test]
async fn route_rejected_over_50() {
    let h = harness().await;
    let id = h
        .route("attesa", true, json!([{ "type": "wait", "seconds": 60 }]))
        .await;
    for n in 0..50 {
        h.call_route(&format!("w{n}"), &id, "attesa");
    }
    until("50 in corso", || async { h.count("running").await == 50 }).await;
    h.call_route("w50", &id, "attesa");
    let wanted = format!("continue w50 {},err,1", route_context("attesa"));
    until(&wanted, || async { h.ari.has(&wanted) }).await;
    let rejected = run_of(&h, "w50", "rejected").await;
    assert_fallback(&rejected);
    assert!(rejected.get_array("steps").unwrap().is_empty());
    assert!(!h.ari.has("setvar w50 TIMEOUT(absolute)=45"));
    // Un attuatore dello stesso tenant entra ancora.
    let actuator = h
        .actuator("600", true, json!([{ "type": "wait", "seconds": 60 }]))
        .await;
    h.call("a1", &actuator);
    let run = run_of(&h, "a1", "running").await;
    assert_eq!(
        run.get_document("flow").unwrap().get_str("kind").unwrap(),
        "actuator"
    );
    assert_eq!(h.count("running").await, 51);
}

/// Il chiamante riaggancia fra la fine del motore e il `continue` verso
/// `err`: il `continue` fallisce, il canale si chiude e il registro non dice
/// che la chiamata è uscita dal ripiego.
#[tokio::test]
async fn route_err_not_reached_is_not_fallback() {
    let h = harness().await;
    let id = h
        .route(
            "cattivi",
            true,
            json!([{ "type": "set", "var": "x", "value": "1" }]),
        )
        .await;
    h.ari.fail("continue_in_dialplan", 1);
    h.call_route("c1", &id, "cattivi");
    until("hangup", || async { h.ari.has("hangup c1") }).await;
    let run = run_of(&h, "c1", "completed").await;
    assert_eq!(run.get_bool("fallback"), Ok(false), "{run:?}");
    assert!(run.get("destination").is_none_or(|d| d.as_null().is_some()));
}

#[tokio::test]
async fn route_hangup_step_hangs_up() {
    let h = harness().await;
    let id = h
        .route(
            "nera",
            true,
            json!([{ "type": "set", "var": "x", "value": "1" }, { "type": "hangup" }]),
        )
        .await;
    h.call_route("c1", &id, "nera");
    until("hangup", || async { h.ari.has("hangup c1") }).await;
    let run = run_of(&h, "c1", "hangup").await;
    assert_eq!(run.get_bool("fallback"), Ok(false));
    assert!(run.get("destination").is_none_or(|d| d.as_null().is_some()));
    assert!(
        !h.actions_of("c1")
            .iter()
            .any(|a| a.starts_with("continue "))
    );
}

/// Un canale fermo nell'instradamento `id` senza sessione (server
/// riavviato a metà esecuzione), col suo documento rimasto `running`.
async fn route_orphan(h: &Harness, id: &ObjectId, name: &str) -> ObjectId {
    let context = route_context(name);
    let mut orphan = app_channel("orphan", id);
    if let Some(dialplan) = orphan.dialplan.as_mut() {
        dialplan.context = context.clone();
        dialplan.app_data = format!("yggdrasil-heimdall,route,acme,{}", id.to_hex());
    }
    h.ari.add_channel(orphan);
    h.ari
        .set_var("orphan", &format!("DIALPLAN_EXISTS({context},err,1)"), "1");
    let run = ObjectId::new();
    h.db.collection::<Document>(FLOW_RUNS_COLLECTION)
        .insert_one(doc! {
            "_id": run,
            "flow": { "kind": "dynamic_route", "id": id, "number": "", "name": name },
            "call_id": "orphan", "caller_number": "", "dialed": "",
            "started_at": DateTime::now(), "outcome": "running", "steps": []
        })
        .await
        .unwrap();
    h.events
        .send(StasisMessage {
            channel: String::new(),
            event: StasisEvent::Connected,
        })
        .unwrap();
    run
}

#[tokio::test]
async fn reconcile_route_orphan_to_err() {
    let h = harness().await;
    let id = h
        .route("cattivi", true, json!([{ "type": "wait", "seconds": 60 }]))
        .await;
    let context = route_context("cattivi");
    let run = route_orphan(&h, &id, "cattivi").await;
    let wanted = format!("continue orphan {context},err,1");
    until(&wanted, || async { h.ari.has(&wanted) }).await;
    assert_eq!(
        h.actions_of("orphan"),
        vec!["setvar orphan TIMEOUT(absolute)=0".to_string(), wanted]
    );
    // L'orfano è uscito da `err`: interrotto, ma dal ripiego (§10.3).
    let run = run_of_id(&h, run, "interrupted").await;
    assert_fallback(&run);
}

/// Il `continue` dell'orfano verso `err` non riesce: il canale si chiude e
/// il registro non dice che la chiamata è uscita dal ripiego.
#[tokio::test]
async fn reconcile_route_orphan_not_reached_is_not_fallback() {
    let h = harness().await;
    let id = h
        .route("cattivi", true, json!([{ "type": "wait", "seconds": 60 }]))
        .await;
    h.ari.fail("continue_in_dialplan", 1);
    let run = route_orphan(&h, &id, "cattivi").await;
    until("hangup", || async { h.ari.has("hangup orphan") }).await;
    let run = run_of_id(&h, run, "interrupted").await;
    assert_ne!(run.get_bool("fallback"), Ok(true), "{run:?}");
    assert!(run.get("destination").is_none_or(|d| d.as_null().is_some()));
}

/// Il documento `id`, quando ha l'esito `outcome`.
async fn run_of_id(h: &Harness, id: ObjectId, outcome: &str) -> Document {
    until(&format!("{id} {outcome}"), || async {
        h.runs(doc! { "_id": id, "outcome": outcome }).await.len() == 1
    })
    .await;
    h.runs(doc! { "_id": id }).await.remove(0)
}
