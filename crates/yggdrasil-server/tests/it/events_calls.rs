//! Eventi del ciclo di vita delle chiamate (`events::resolve`,
//! `events::pipeline`): dagli eventi ARI della fixture agli eventi del bus,
//! con i campi e la censura dello storico. MongoDB di test (pool o container).

use crate::common;

use futures::stream::TryStreamExt;
use mongodb::bson::{DateTime, doc};
use serde_json::Value;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc;
use yggdrasil_ari::{CallEvent, parse_call_event};
use yggdrasil_db::{MongoContext, TenantDocument, TenantSlug, TenantStatus, list_tenant_slugs};
use yggdrasil_server::api_v1::cdr::PartyView;
use yggdrasil_server::cdr::writer::{run_cdr, to_record};
use yggdrasil_server::events::EventBus;
use yggdrasil_server::events::calls::{CallSignal, CallTracker, SignalKind};
use yggdrasil_server::events::pipeline::{
    RESOLVE_TIMEOUT, fan_out, run_call_events, run_call_events_with,
};
use yggdrasil_server::events::resolve::{ResolvedCall, resolve};
use yggdrasil_server::services::cdr::censor;
use yggdrasil_telephony::cdr::number::{display_number, mask_number, normalize};
use yggdrasil_telephony::cdr::record::{CDR_COLLECTION, CdrRecord};
use yggdrasil_telephony::extension::create_extension;
use yggdrasil_telephony::settings::{TenantSettings, get_settings, update_settings};

const INBOUND_QUEUE: &str =
    include_str!("../fixtures/cdr/inbound_queue_first_member_no_answer_second_answers.jsonl");
const INTERNAL: &str = include_str!("../fixtures/cdr/internal_answered.jsonl");
const BLIND: &str = include_str!("../fixtures/cdr/blind_transfer.jsonl");
const MOBILE: &str = include_str!("../fixtures/cdr/mobile_answers.jsonl");

/// Numero del chiamante esterno di `INBOUND_QUEUE`, senza prefisso.
const CALLER_DIGITS: &str = "3331234567";

fn lines(fixture: &str) -> Vec<String> {
    fixture
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(str::to_string)
        .collect()
}

fn events(fixture: &str) -> Vec<CallEvent> {
    lines(fixture)
        .iter()
        .map(|line| parse_call_event(line).expect("riga della fixture"))
        .collect()
}

fn signals(events: Vec<CallEvent>) -> Vec<CallSignal> {
    let mut tracker = CallTracker::default();
    events.into_iter().flat_map(|e| tracker.apply(e)).collect()
}

async fn add_tenant(ctx: &MongoContext, slug: &str) {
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
    for (number, name) in [
        ("100", "Mario"),
        ("101", "Luisa"),
        ("102", "Carla"),
        ("201", "Anna"),
        ("202", "Paolo"),
    ] {
        create_extension(&db, number, name, slug).await.unwrap();
    }
}

/// Tenant `acme` con gli interni e il chiamante esterno nella rubrica.
async fn setup(mongo: &common::TestMongo) -> Arc<MongoContext> {
    use yggdrasil_telephony::contacts::{ContactFields, ContactNumber, ContactStore, NumberType};
    let ctx = Arc::new(MongoContext::connect(&mongo.uri).await.unwrap());
    add_tenant(&ctx, "acme").await;
    let fields = ContactFields {
        first_name: "Mario".to_string(),
        last_name: "Rossi".to_string(),
        numbers: vec![ContactNumber {
            r#type: NumberType::Cellulare,
            number: format!("+39{CALLER_DIGITS}"),
        }],
        ..ContactFields::default()
    };
    ContactStore::shared(&acme(&ctx))
        .create(fields, "u1", "IT")
        .await
        .unwrap();
    ctx
}

fn acme(ctx: &MongoContext) -> mongodb::Database {
    ctx.tenant(&TenantSlug::parse("acme").unwrap())
}

async fn settings(ctx: &MongoContext) -> TenantSettings {
    get_settings(&acme(ctx)).await.unwrap()
}

async fn slugs(ctx: &MongoContext) -> Vec<String> {
    list_tenant_slugs(ctx).await.unwrap()
}

fn party(party: yggdrasil_telephony::cdr::record::Party) -> Value {
    serde_json::to_value(PartyView::from(party)).unwrap()
}

/// Tutti gli eventi pubblicati finora sul ricevitore, `full` come JSON.
fn published(
    rx: &mut tokio::sync::broadcast::Receiver<Arc<yggdrasil_server::events::bus::PublishedEvent>>,
) -> Vec<(Value, Value)> {
    let mut out = Vec::new();
    while let Ok(event) = rx.try_recv() {
        out.push((
            serde_json::from_str(&event.full).unwrap(),
            serde_json::from_str(&event.masked).unwrap(),
        ));
    }
    out
}

/// Esegue `run_call_events` con gli eventi dati e il canale chiuso.
async fn run_events(ctx: &Arc<MongoContext>, bus: &EventBus, events: Vec<CallEvent>) {
    let (tx, rx) = mpsc::unbounded_channel();
    for event in events {
        tx.send(event).unwrap();
    }
    drop(tx);
    run_call_events(ctx.clone(), bus.clone(), rx, std::future::pending::<()>()).await;
}

/// Aspetta (al più 10 s) che `check` sia vero.
async fn wait_for(mut check: impl FnMut() -> bool) {
    tokio::time::timeout(Duration::from_secs(10), async {
        while !check() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("condizione non raggiunta in tempo");
}

#[tokio::test]
async fn masked_view_matches_cdr_censor() {
    let mongo = common::start().await;
    let ctx = setup(&mongo).await;
    let slugs = slugs(&ctx).await;
    let all = signals(events(INBOUND_QUEUE));
    assert_eq!(all.first().map(|s| &s.kind), Some(&SignalKind::Started));
    assert_eq!(all.last().map(|s| &s.kind), Some(&SignalKind::Ended));

    for mask_names in [true, false] {
        let mut stored = settings(&ctx).await;
        stored.mask_external_names = mask_names;
        update_settings(&acme(&ctx), &stored).await.unwrap();
        let settings = settings(&ctx).await;
        for signal in &all {
            let resolved = resolve(&ctx, &slugs, signal.clone()).await.unwrap();
            let (_, record) = to_record(&ctx, &slugs, signal.call.clone()).await.unwrap();
            let hidden = censor(record.clone(), &settings, false);
            let shown = censor(record, &settings, true);
            let masked = &resolved.event.masked["call"];
            let full = &resolved.event.full["call"];
            assert_eq!(masked["caller"], party(hidden.caller.clone()));
            assert_eq!(masked["callee"], party(hidden.callee.clone()));
            assert_eq!(full["caller"], party(shown.caller.clone()));
            assert_eq!(full["callee"], party(shown.callee.clone()));
            assert_eq!(resolved.open_masked, *masked);
            assert_eq!(resolved.open_full, *full);
            assert_eq!(masked["id"], "1793348042.10");

            let text = resolved.event.masked.to_string();
            assert!(!text.contains(CALLER_DIGITS), "{text}");
            assert_eq!(text.contains("Rossi"), !mask_names, "{text}");
            assert!(resolved.event.full.to_string().contains("Rossi"));
            assert_eq!(full["caller"]["e164"], "+393331234567");
            assert_eq!(masked["caller"]["e164"], Value::Null);
        }
    }
}

#[tokio::test]
async fn ended_matches_stored_record() {
    let mongo = common::start().await;
    let ctx = setup(&mongo).await;
    let bus = EventBus::default();
    let mut rx = bus.subscribe();

    let (tx, cdr_rx) = mpsc::unbounded_channel();
    for event in events(INBOUND_QUEUE) {
        tx.send(event).unwrap();
    }
    drop(tx);
    run_cdr(ctx.clone(), cdr_rx, std::future::pending::<()>()).await;
    run_events(&ctx, &bus, events(INBOUND_QUEUE)).await;

    let record: CdrRecord = acme(&ctx)
        .collection::<CdrRecord>(CDR_COLLECTION)
        .find_one(doc! {})
        .await
        .unwrap()
        .unwrap();
    let shown = censor(record.clone(), &settings(&ctx).await, true);
    let all = published(&mut rx);
    let types: Vec<&str> = all
        .iter()
        .map(|(full, _)| full["type"].as_str().unwrap())
        .collect();
    assert_eq!(types.first(), Some(&"call.started"));
    assert_eq!(types.iter().filter(|t| **t == "call.ended").count(), 1);
    let (ended, _) = all.iter().find(|(e, _)| e["type"] == "call.ended").unwrap();
    assert_eq!(ended["tenant"], "acme");
    let call = &ended["data"]["call"];
    assert_eq!(call["id"], record.id.as_str());
    assert_eq!(call["caller"], party(shown.caller));
    assert_eq!(call["callee"], party(shown.callee));
    assert_eq!(
        call["outcome"],
        serde_json::to_value(record.outcome).unwrap()
    );
    assert_eq!(call["talk_ms"], record.talk_ms);
    assert_eq!(call["total_ms"], record.total_ms);
    assert_eq!(call["answered_by"], "202");
    assert_eq!(call["incomplete"], false);
    assert_eq!(
        call["ended_at"],
        record.ended_at.try_to_rfc3339_string().unwrap()
    );

    // Prima della fine i campi del riepilogo sono `null`.
    let (started, _) = &all[0];
    for key in ["ended_at", "total_ms", "talk_ms", "outcome", "incomplete"] {
        assert_eq!(started["data"]["call"][key], Value::Null, "{key}");
    }
    assert!(bus.snapshot("acme").calls.is_empty());
}

/// Trasferimento cieco 100 → 101 → 102: dal `call.transferred` in poi la
/// vista (anche quella dell'istantanea) dice che 101 ha lasciato la
/// chiamata e che 102 ci è entrato; il chiamante e il chiamato restano quelli
/// dello storico, ma il filtro della Web CTI considera parte 102 e non più
/// 101.
#[tokio::test]
async fn transferer_leaves_the_call() {
    use yggdrasil_server::services::cti::{Topic, topic_of};
    let mongo = common::start().await;
    let ctx = setup(&mongo).await;
    let bus = EventBus::default();
    let mut rx = bus.subscribe();
    run_events(&ctx, &bus, events(BLIND)).await;

    let all = published(&mut rx);
    let at = all
        .iter()
        .position(|(full, _)| full["type"] == "call.transferred")
        .expect("call.transferred");
    for (index, (full, masked)) in all.iter().enumerate() {
        let kind = full["type"].as_str().unwrap();
        let call = &full["data"]["call"];
        assert_eq!(call["callee"]["number"], "101", "{kind}");
        let expected = if index >= at {
            serde_json::json!(["101"])
        } else {
            serde_json::json!([])
        };
        assert_eq!(call["transferred_out"], expected, "{kind}");
        assert_eq!(
            masked["data"]["call"]["transferred_out"], expected,
            "{kind}"
        );
        let joined = if index >= at {
            serde_json::json!(["102"])
        } else {
            serde_json::json!([])
        };
        assert_eq!(call["transferred_in"], joined, "{kind}");
        assert_eq!(masked["data"]["call"]["transferred_in"], joined, "{kind}");
        let data = &full["data"];
        let for_101 = topic_of(kind, data, "101", false, false);
        assert_eq!(for_101.is_some(), index < at, "{kind} per 101");
        let for_102 = topic_of(kind, data, "102", false, false);
        assert_eq!(for_102.is_some(), index >= at, "{kind} per 102");
        assert_eq!(
            topic_of(kind, data, "100", false, false),
            Some(Topic::Calls),
            "{kind} per 100"
        );
    }
}

#[tokio::test]
async fn ringing_external_step_masked() {
    let mongo = common::start().await;
    let ctx = setup(&mongo).await;
    let slugs = slugs(&ctx).await;
    let number = normalize("0331234567", "IT");
    let mut external = 0;
    for signal in signals(events(MOBILE)) {
        if !matches!(signal.kind, SignalKind::Ringing { .. }) {
            continue;
        }
        let resolved = resolve(&ctx, &slugs, signal).await.unwrap();
        assert_eq!(resolved.event.kind, "call.ringing");
        let masked = &resolved.event.masked["step"];
        let full = &resolved.event.full["step"];
        assert_eq!(masked["kind"], "ring");
        if masked["subject_kind"] != "external" {
            continue;
        }
        external += 1;
        assert_eq!(masked["subject"], mask_number(&number));
        assert_eq!(full["subject"], display_number(&number));
        let text = resolved.event.masked.to_string();
        assert!(!text.contains("331234567"), "{text}");
    }
    assert_eq!(external, 1);
}

#[tokio::test]
async fn held_external_party_masked() {
    let mongo = common::start().await;
    let ctx = setup(&mongo).await;
    let slugs = slugs(&ctx).await;
    let fixture = lines(INBOUND_QUEUE);
    // Le prime 19 righe: la chiamata è risposta da 202 e i due canali sono
    // nel bridge. Poi l'attesa del trunk (il chiamante) e di 202.
    let hold = |line: &str, kind: &str| {
        let mut value: Value = serde_json::from_str(line).unwrap();
        value["type"] = Value::from(kind);
        value["timestamp"] = Value::from("2026-10-30T09:15:00.000+0100");
        parse_call_event(&value.to_string()).unwrap()
    };
    let mut all: Vec<CallEvent> = fixture[..19]
        .iter()
        .map(|l| parse_call_event(l).unwrap())
        .collect();
    all.push(hold(&fixture[0], "ChannelHold"));
    all.push(hold(&fixture[0], "ChannelUnhold"));
    all.push(hold(&fixture[11], "ChannelHold"));
    let held: Vec<CallSignal> = signals(all)
        .into_iter()
        .filter(|s| matches!(s.kind, SignalKind::Held { .. } | SignalKind::Resumed { .. }))
        .collect();
    assert_eq!(held.len(), 3);

    let number = normalize("+393331234567", "IT");
    for (signal, kind) in held[..2].iter().zip(["call.held", "call.resumed"]) {
        let resolved = resolve(&ctx, &slugs, signal.clone()).await.unwrap();
        assert_eq!(resolved.event.kind, kind);
        let masked = &resolved.event.masked["party"];
        let full = &resolved.event.full["party"];
        assert_eq!(masked["kind"], "external");
        assert_eq!(masked["number"], mask_number(&number));
        assert_eq!(masked["e164"], Value::Null);
        assert_eq!(full["number"], display_number(&number));
        assert_eq!(full["e164"], "+393331234567");
        assert_eq!(masked, &resolved.event.masked["call"]["caller"]);
        let text = resolved.event.masked.to_string();
        assert!(!text.contains(CALLER_DIGITS), "{text}");
    }

    let resolved = resolve(&ctx, &slugs, held[2].clone()).await.unwrap();
    let masked = &resolved.event.masked["party"];
    assert_eq!(masked["kind"], "extension");
    assert_eq!(masked["number"], "202");
    assert_eq!(masked["name"], "Paolo");
    assert_eq!(masked, &resolved.event.full["party"]);
}

#[tokio::test]
async fn prefix_slug_tenant_isolation() {
    let mongo = common::start().await;
    let ctx = setup(&mongo).await;
    add_tenant(&ctx, "acme-100").await;
    let slugs = slugs(&ctx).await;
    let prefixed = INTERNAL.replace("PJSIP/acme-", "PJSIP/acme-100-");
    held_in_prefix_tenant(&ctx, &slugs).await;

    for signal in signals(events(&prefixed)) {
        let resolved = resolve(&ctx, &slugs, signal).await.unwrap();
        assert_eq!(resolved.tenant, "acme-100");
        assert_eq!(resolved.event.tenant, "acme-100");
    }
    for signal in signals(events(INTERNAL)) {
        let resolved = resolve(&ctx, &slugs, signal).await.unwrap();
        assert_eq!(resolved.tenant, "acme");
    }

    let bus = EventBus::default();
    let mut rx = bus.subscribe();
    let mut open = events(&prefixed);
    open.truncate(3);
    run_events(&ctx, &bus, open).await;
    assert!(bus.snapshot("acme").calls.is_empty());
    assert_eq!(bus.snapshot("acme-100").calls.len(), 1);

    let bus = EventBus::default();
    let mut rx_all = bus.subscribe();
    run_events(&ctx, &bus, events(&prefixed)).await;
    let all: Vec<(Value, Value)> = published(&mut rx)
        .into_iter()
        .chain(published(&mut rx_all))
        .collect();
    assert_eq!(all.len(), 5);
    for (full, masked) in &all {
        assert_eq!(full["tenant"], "acme-100");
        assert_eq!(masked["tenant"], "acme-100");
    }
}

/// Attesa sul canale dell'interno 300 di `acme-100` (endpoint
/// `acme-100-300`): la parte è l'interno di `acme-100`, l'evento è di
/// `acme-100`.
async fn held_in_prefix_tenant(ctx: &MongoContext, slugs: &[String]) {
    let db = ctx.tenant(&TenantSlug::parse("acme-100").unwrap());
    create_extension(&db, "300", "Zeta", "acme-100")
        .await
        .unwrap();
    let fixture = INTERNAL
        .replace("PJSIP/acme-100-", "PJSIP/caller-")
        .replace("PJSIP/acme-101-", "PJSIP/acme-100-300-")
        .replace("PJSIP/caller-", "PJSIP/acme-100-100-");
    let fixture = lines(&fixture);
    let mut all: Vec<CallEvent> = fixture[..8]
        .iter()
        .map(|l| parse_call_event(l).unwrap())
        .collect();
    let mut hold: Value = serde_json::from_str(&fixture[2]).unwrap();
    hold["type"] = Value::from("ChannelHold");
    all.push(parse_call_event(&hold.to_string()).unwrap());
    let held = signals(all)
        .into_iter()
        .find(|s| matches!(s.kind, SignalKind::Held { .. }))
        .unwrap();
    assert_eq!(
        held.kind,
        SignalKind::Held {
            endpoint: "acme-100-300".to_string()
        }
    );
    let resolved = resolve(ctx, slugs, held).await.unwrap();
    assert_eq!(resolved.tenant, "acme-100");
    assert_eq!(resolved.event.kind, "call.held");
    let party = &resolved.event.masked["party"];
    assert_eq!(party["kind"], "extension");
    assert_eq!(party["number"], "300");
    assert_eq!(party["name"], "Zeta");
}

#[tokio::test]
async fn call_without_tenant_no_event() {
    let mongo = common::start().await;
    let ctx = setup(&mongo).await;
    let slugs = slugs(&ctx).await;
    let foreign = INTERNAL.replace("PJSIP/acme-", "PJSIP/other-");
    let all = signals(events(&foreign));
    assert!(!all.is_empty());
    for signal in all {
        assert!(resolve(&ctx, &slugs, signal).await.is_none());
    }

    let bus = EventBus::default();
    let mut rx = bus.subscribe();
    let mut open = events(&foreign);
    open.truncate(3);
    run_events(&ctx, &bus, open).await;
    assert!(bus.snapshot("acme").calls.is_empty());
    assert!(bus.snapshot("other").calls.is_empty());
    run_events(&ctx, &bus, events(&foreign)).await;
    assert!(published(&mut rx).is_empty());
}

#[tokio::test]
async fn open_calls_snapshot_follows_lifecycle() {
    let mongo = common::start().await;
    let ctx = setup(&mongo).await;
    let bus = EventBus::default();
    let (tx, rx) = mpsc::unbounded_channel();
    let task = tokio::spawn(run_call_events(
        ctx.clone(),
        bus.clone(),
        rx,
        std::future::pending::<()>(),
    ));

    assert!(!bus.snapshot("acme").available);
    tx.send(CallEvent::Connected {
        channels: Vec::new(),
    })
    .unwrap();
    wait_for(|| bus.snapshot("acme").available).await;

    let mut all = events(INBOUND_QUEUE);
    let rest = all.split_off(1);
    for event in all {
        tx.send(event).unwrap();
    }
    wait_for(|| bus.snapshot("acme").calls.len() == 1).await;
    let (full, masked) = bus.snapshot("acme").calls.remove(0);
    assert_eq!(full["id"], "1793348042.10");
    assert_eq!(masked["id"], "1793348042.10");
    assert_eq!(masked["answered_at"], Value::Null);
    assert!(!masked.to_string().contains(CALLER_DIGITS));
    assert!(full.to_string().contains(CALLER_DIGITS));

    // Dopo la risposta l'istantanea è aggiornata, alla fine è vuota.
    let (until_answer, after) = rest.split_at(16);
    for event in until_answer {
        tx.send(event.clone()).unwrap();
    }
    wait_for(|| {
        bus.snapshot("acme")
            .calls
            .first()
            .is_some_and(|(full, _)| full["answered_at"] != Value::Null)
    })
    .await;
    for event in after {
        tx.send(event.clone()).unwrap();
    }
    wait_for(|| bus.snapshot("acme").calls.is_empty()).await;

    tx.send(CallEvent::Disconnected).unwrap();
    wait_for(|| !bus.snapshot("acme").available).await;
    drop(tx);
    tokio::time::timeout(Duration::from_secs(10), task)
        .await
        .unwrap()
        .unwrap();
}

#[tokio::test]
async fn slow_resolution_does_not_block_cdr() {
    let mongo = common::start().await;
    let ctx = setup(&mongo).await;
    let bus = EventBus::default();
    let mut published_rx = bus.subscribe();

    let (in_tx, in_rx) = mpsc::unbounded_channel();
    let (cdr_tx, cdr_rx) = mpsc::unbounded_channel::<std::sync::Arc<CallEvent>>();
    let (events_tx, events_rx) = mpsc::unbounded_channel();
    let fan = tokio::spawn(fan_out(in_rx, vec![cdr_tx, events_tx]));
    let cdr = tokio::spawn(run_cdr(ctx.clone(), cdr_rx, std::future::pending::<()>()));
    // Risoluzione bloccata: ogni segnale aspetta il tempo massimo vero.
    let slow = tokio::spawn(run_call_events_with(
        bus.clone(),
        events_rx,
        std::future::pending::<()>(),
        |_signal: CallSignal| std::future::pending::<Option<ResolvedCall>>(),
        RESOLVE_TIMEOUT,
    ));

    let started = tokio::time::Instant::now();
    for event in events(INTERNAL).into_iter().chain(events(BLIND)) {
        in_tx.send(event).unwrap();
    }
    let db = acme(&ctx);
    loop {
        let count = db
            .collection::<CdrRecord>(CDR_COLLECTION)
            .count_documents(doc! {})
            .await
            .unwrap();
        if count == 2 {
            break;
        }
        assert!(
            started.elapsed() < RESOLVE_TIMEOUT,
            "il registro chiamate ha aspettato gli eventi"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    // Gli eventi sono ancora fermi sulla prima risoluzione; la diramazione
    // no.
    assert!(!slow.is_finished());
    assert!(!fan.is_finished());
    assert!(published(&mut published_rx).is_empty());
    let records: Vec<CdrRecord> = db
        .collection::<CdrRecord>(CDR_COLLECTION)
        .find(doc! {})
        .await
        .unwrap()
        .try_collect()
        .await
        .unwrap();
    assert_eq!(records.len(), 2);
    slow.abort();
    cdr.abort();
    fan.abort();
}

#[tokio::test]
async fn fan_out_preserves_order() {
    let input: Vec<CallEvent> = events(INTERNAL)
        .into_iter()
        .chain(events(BLIND))
        .chain([CallEvent::Disconnected])
        .collect();
    let expected: Vec<String> = input.iter().map(|e| format!("{e:?}")).collect();

    let (in_tx, in_rx) = mpsc::unbounded_channel();
    let (a_tx, mut a_rx) = mpsc::unbounded_channel();
    let (b_tx, mut b_rx) = mpsc::unbounded_channel();
    // Un'uscita chiusa non ferma le altre.
    let (closed_tx, closed_rx) = mpsc::unbounded_channel::<CallEvent>();
    drop(closed_rx);
    for event in input.clone() {
        in_tx.send(event).unwrap();
    }
    drop(in_tx);
    tokio::time::timeout(
        Duration::from_secs(10),
        fan_out(in_rx, vec![a_tx, closed_tx, b_tx]),
    )
    .await
    .unwrap();
    let drain = |rx: &mut mpsc::UnboundedReceiver<CallEvent>| {
        let mut out = Vec::new();
        while let Ok(event) = rx.try_recv() {
            out.push(format!("{event:?}"));
        }
        out
    };
    assert_eq!(drain(&mut a_rx), expected);
    assert_eq!(drain(&mut b_rx), expected);
    // Uscite chiuse quando l'ingresso si chiude.
    assert!(a_rx.recv().await.is_none());
}

/// Allo spegnimento le postazioni inoltrano gli eventi rimasti in coda e poi
/// escono: la diramazione, che si ferma solo quando il suo ingresso si
/// chiude, li porta tutti al registro chiamate.
#[tokio::test]
async fn hotdesk_last_events_reach_cdr_through_fan_out() {
    use yggdrasil_server::services::astdb::HotDesk;
    use yggdrasil_server::services::hotdesk::run_hotdesk_events;

    let mongo = common::start().await;
    let ctx = setup(&mongo).await;
    let (ari_tx, ari_rx) = mpsc::unbounded_channel();
    let (fan_tx, fan_rx) = mpsc::unbounded_channel();
    let (cdr_tx, cdr_rx) = mpsc::unbounded_channel::<std::sync::Arc<CallEvent>>();
    let (live_tx, mut live_rx) = mpsc::unbounded_channel();
    // Tutta la chiamata è ancora in coda alle postazioni quando arriva lo
    // spegnimento (già chiesto: `async {}`).
    for event in events(INTERNAL) {
        ari_tx.send(event).unwrap();
    }
    let hotdesk = run_hotdesk_events(ctx.clone(), HotDesk::default(), ari_rx, fan_tx, async {});
    let fan = fan_out(fan_rx, vec![cdr_tx, live_tx]);
    let cdr = run_cdr(ctx.clone(), cdr_rx, std::future::pending::<()>());
    tokio::time::timeout(Duration::from_secs(30), async {
        tokio::join!(hotdesk, fan, cdr);
    })
    .await
    .expect("catena non terminata");
    drop(ari_tx);

    let records: Vec<CdrRecord> = acme(&ctx)
        .collection::<CdrRecord>(CDR_COLLECTION)
        .find(doc! {})
        .await
        .unwrap()
        .try_collect()
        .await
        .unwrap();
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].id, "1793347200.1");
    let mut live = 0;
    while live_rx.try_recv().is_ok() {
        live += 1;
    }
    assert_eq!(live, events(INTERNAL).len());
}

/// `data.call` senza `id` e istanti; delle durate resta il segno.
fn normalized_call(call: &Value) -> Value {
    let mut call = call.clone();
    let object = call.as_object_mut().expect("data.call come oggetto");
    object.remove("id");
    object.remove("started_at");
    for key in ["answered_at", "ended_at"] {
        let present = object.get(key).is_some_and(|v| !v.is_null());
        object.insert(key.to_string(), Value::from(present));
    }
    for key in ["total_ms", "talk_ms"] {
        let sign = match object.get(key).and_then(Value::as_i64) {
            Some(n) if n > 0 => Value::from("positivo"),
            Some(n) => Value::from(n.signum()),
            None => Value::Null,
        };
        object.insert(key.to_string(), sign);
    }
    call
}

/// Chiamate degli interni in Stasis (Fase 4, pezzo 4, spec §10): per ogni
/// scena del Task 1 le due strade danno la stessa sequenza di `call.*` e gli
/// stessi `data.call`; nessun `call.started` per le gambe del server.
#[tokio::test]
async fn stasis_path_same_events() {
    use crate::cdr_stasis::{SCENES, events as scene_events};
    let mongo = common::start().await;
    let ctx = setup(&mongo).await;
    for scene in SCENES {
        let mut seen = Vec::new();
        for way in ["dial", "stasis"] {
            let bus = EventBus::default();
            let mut rx = bus.subscribe();
            run_events(&ctx, &bus, scene_events(scene, way)).await;
            let all: Vec<(String, Value)> = published(&mut rx)
                .into_iter()
                .map(|(full, _)| {
                    (
                        full["type"].as_str().unwrap().to_string(),
                        normalized_call(&full["data"]["call"]),
                    )
                })
                .collect();
            assert!(!all.is_empty(), "{scene}-{way}: nessun evento");
            seen.push(all);
        }
        let types = |events: &[(String, Value)]| -> Vec<String> {
            events.iter().map(|(kind, _)| kind.clone()).collect()
        };
        assert_eq!(types(&seen[1]), types(&seen[0]), "{scene}: tipi");
        assert_eq!(seen[1], seen[0], "{scene}: data.call");
    }
}

/// Tipi e dati (`full`) degli eventi risolti di una scena dei comandi
/// sulle chiamate.
async fn command_events(
    ctx: &MongoContext,
    slugs: &[String],
    scene: &str,
) -> Vec<(&'static str, Value)> {
    let mut out = Vec::new();
    for signal in signals(crate::cdr_commands::events(scene)) {
        let resolved = resolve(ctx, slugs, signal)
            .await
            .unwrap_or_else(|| panic!("{scene}: segnale non risolto"));
        assert_eq!(resolved.tenant, "acme");
        out.push((resolved.event.kind, resolved.event.full));
    }
    out
}

/// Comandi sulle chiamate (Fase 4, pezzo 5, spec §10.2): i marcatori del
/// server danno `call.held`, `call.resumed` e `call.transferred` con la parte
/// e il passo giusti; le gambe nuove non aprono chiamate; il click-to-call
/// comincia con `A` come chiamante e squilla solo per `D`.
#[tokio::test]
async fn api_markers() {
    use crate::cdr_commands::{EXTERNAL, SCENES};
    let mongo = common::start().await;
    let ctx = setup(&mongo).await;
    let slugs = slugs(&ctx).await;
    let of_type = |events: &[(&str, Value)], kind: &str| -> Vec<Value> {
        events
            .iter()
            .filter(|(event, _)| *event == kind)
            .map(|(_, full)| full.clone())
            .collect()
    };
    for scene in SCENES {
        let events = command_events(&ctx, &slugs, scene).await;
        assert_eq!(of_type(&events, "call.started").len(), 1, "{scene}");
        assert_eq!(of_type(&events, "call.ended").len(), 1, "{scene}");
    }

    let events = command_events(&ctx, &slugs, "api_hold_resume").await;
    for kind in ["call.held", "call.resumed"] {
        let data = of_type(&events, kind);
        assert_eq!(data.len(), 1, "{kind}");
        assert_eq!(data[0]["party"]["number"], "101", "{kind}");
        assert_eq!(data[0]["party"]["kind"], "extension", "{kind}");
        assert_eq!(data[0]["party"]["name"], "Luisa", "{kind}");
    }
    let order: Vec<&str> = events
        .iter()
        .map(|(kind, _)| *kind)
        .filter(|kind| matches!(*kind, "call.held" | "call.resumed"))
        .collect();
    assert_eq!(order, ["call.held", "call.resumed"]);
    assert!(of_type(&events, "call.transferred").is_empty());

    for (scene, mode, from, held) in [
        ("api_blind_by_callee", "blind", "101", false),
        ("api_blind_by_caller", "blind", "100", false),
        ("api_attended_complete", "attended", "101", true),
    ] {
        let events = command_events(&ctx, &slugs, scene).await;
        let transferred = of_type(&events, "call.transferred");
        assert_eq!(transferred.len(), 1, "{scene}");
        assert_eq!(transferred[0]["transfer"], mode, "{scene}");
        assert_eq!(transferred[0]["step"]["from"], from, "{scene}");
        assert_eq!(transferred[0]["step"]["subject"], "102", "{scene}");
        let holds = of_type(&events, "call.held").len() + of_type(&events, "call.resumed").len();
        assert_eq!(holds, if held { 2 } else { 0 }, "{scene}");
    }
    let cancel = command_events(&ctx, &slugs, "api_attended_cancel").await;
    assert!(of_type(&cancel, "call.transferred").is_empty());
    assert_eq!(of_type(&cancel, "call.held")[0]["party"]["number"], "101");

    let c2c = command_events(&ctx, &slugs, "c2c_external_answered").await;
    let started = of_type(&c2c, "call.started");
    assert_eq!(started[0]["call"]["caller"]["number"], "100");
    assert_eq!(started[0]["call"]["caller"]["kind"], "extension");
    let ringing = of_type(&c2c, "call.ringing");
    assert_eq!(ringing.len(), 1, "{ringing:#?}");
    assert_eq!(ringing[0]["step"]["kind"], "ring");
    assert_eq!(ringing[0]["step"]["subject_kind"], "external");
    assert_eq!(
        ringing[0]["step"]["subject"],
        display_number(&normalize(EXTERNAL, "IT"))
    );
    assert_eq!(of_type(&c2c, "call.answered").len(), 1);
    assert_eq!(
        of_type(&c2c, "call.ended")[0]["call"]["caller"]["number"],
        "100"
    );
}

/// Le variabili dei marcatori del server nelle fixture non portano mai il
/// numero esterno (spec §10.1).
#[test]
fn markers_carry_no_numbers() {
    use crate::cdr_commands::{EXTERNAL, SCENES, lines};
    let mut seen = 0;
    for scene in SCENES {
        for line in lines(scene) {
            let event: Value = serde_json::from_str(&line).unwrap();
            let kind = event["userevent"]["kind"].as_str().unwrap_or_default();
            if event["type"] != "ChannelUserevent"
                || !matches!(
                    kind,
                    "click_to_call" | "api_hold" | "api_resume" | "api_transfer"
                )
            {
                continue;
            }
            seen += 1;
            let variables = event["userevent"].as_object().unwrap();
            for (key, value) in variables {
                let value = value.as_str().unwrap_or_default();
                assert!(!value.contains(EXTERNAL), "{scene}: {key}={value}");
                assert!(value.len() <= 16, "{scene}: {key}={value}");
            }
        }
    }
    assert!(seen >= 10, "{seen}");
}

/// Con il marcatore `api_transfer` prima del `dial` della consultazione
/// (l'ordine del server) `call.transferred` precede lo squillo della
/// destinazione, come dal telefono.
#[test]
fn api_transfer_before_ringing() {
    for scene in [
        "api_blind_by_callee",
        "api_blind_by_caller",
        "api_attended_complete",
    ] {
        let order: Vec<String> = signals(crate::cdr_commands::marker_before_consult(scene))
            .into_iter()
            .filter_map(|signal| match signal.kind {
                SignalKind::Ringing { step } => {
                    Some(format!("ringing {}", signal.call.steps[step].subject))
                }
                SignalKind::Transferred { step, .. } => {
                    Some(format!("transferred {}", signal.call.steps[step].subject))
                }
                _ => None,
            })
            .collect();
        assert_eq!(
            order,
            ["ringing 101", "transferred 102", "ringing 102"],
            "{scene}"
        );
    }
}
