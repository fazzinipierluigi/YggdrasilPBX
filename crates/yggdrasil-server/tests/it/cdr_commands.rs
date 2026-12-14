//! Registro chiamate dei comandi sulle chiamate (Fase 4, pezzo 5, spec
//! §10.3): per ogni scena registrata su Asterisk 22.11 dal Task 1 (fixture
//! `cdr/commands/{scena}.jsonl`) il record della tabella del §10.3.
//! MongoDB di test (pool o container).

use crate::common;

use mongodb::bson::DateTime;
use yggdrasil_ari::{AriCallEvent, CallEvent, parse_call_event};
use yggdrasil_db::{MongoContext, TenantDocument, TenantSlug, TenantStatus};
use yggdrasil_server::cdr::collector::{Collector, CompletedCall};
use yggdrasil_server::cdr::writer::to_record;
use yggdrasil_telephony::cdr::record::{CdrRecord, Direction, OutcomeKind, PartyKind, Step};
use yggdrasil_telephony::extension::create_extension;

/// Le dieci scene della prova del Task 1.
pub const SCENES: [&str; 10] = [
    "c2c_external_answered",
    "c2c_internal_answered",
    "c2c_extension_no_answer",
    "c2c_no_route",
    "c2c_destination_busy",
    "api_hold_resume",
    "api_blind_by_callee",
    "api_blind_by_caller",
    "api_attended_complete",
    "api_attended_cancel",
];

/// Numero esterno chiamato nelle scene verso il provider.
pub const EXTERNAL: &str = "0612345678";

/// Righe della fixture `cdr/commands/{scene}.jsonl`.
pub fn lines(scene: &str) -> Vec<String> {
    let path = format!(
        "{}/tests/fixtures/cdr/commands/{scene}.jsonl",
        env!("CARGO_MANIFEST_DIR")
    );
    std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("{path}: {error}"))
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(str::to_string)
        .collect()
}

/// Eventi della fixture, senza i tipi che il collettore non legge.
pub fn events(scene: &str) -> Vec<CallEvent> {
    lines(scene)
        .iter()
        .filter_map(|line| parse_call_event(line))
        .collect()
}

/// Eventi della fixture con il marcatore `api_transfer` subito prima del
/// `dial` di ARI verso la gamba di consultazione, con il suo istante:
/// l'ordine del server (marcatore dopo la creazione della consultazione,
/// prima del `dial`).
pub fn marker_before_consult(scene: &str) -> Vec<CallEvent> {
    let mut all: Vec<serde_json::Value> = lines(scene)
        .iter()
        .map(|line| serde_json::from_str(line).expect("riga della fixture"))
        .collect();
    let marker = all
        .iter()
        .position(|e| e["userevent"]["kind"] == "api_transfer")
        .expect("marcatore api_transfer");
    let mut marker = all.remove(marker);
    let consult = all
        .iter()
        .position(|e| {
            e["type"] == "Dial"
                && e["caller"].is_null()
                && e["peer"]["id"]
                    .as_str()
                    .is_some_and(|id| id.starts_with("ygg-cns-"))
        })
        .expect("dial della consultazione");
    marker["timestamp"] = all[consult]["timestamp"].clone();
    all.insert(consult, marker);
    all.iter()
        .filter_map(|e| parse_call_event(&e.to_string()))
        .collect()
}

/// L'unica chiamata conclusa dal collettore per questi eventi.
fn completed_from(label: &str, events: Vec<CallEvent>) -> CompletedCall {
    let mut collector = Collector::new();
    let mut done: Vec<CompletedCall> = events
        .into_iter()
        .flat_map(|event| collector.apply(event))
        .collect();
    assert!(collector.shutdown().is_empty(), "{label}: chiamate aperte");
    assert_eq!(done.len(), 1, "{label}: {done:#?}");
    done.remove(0)
}

/// Tenant `acme` con gli interni della prova.
async fn setup(mongo: &common::TestMongo) -> MongoContext {
    let ctx = MongoContext::connect(&mongo.uri).await.unwrap();
    ctx.control()
        .collection::<TenantDocument>("tenants")
        .insert_one(TenantDocument {
            slug: "acme".to_string(),
            display_name: "Acme".to_string(),
            status: TenantStatus::Active,
            created_at: DateTime::now(),
        })
        .await
        .unwrap();
    let db = ctx.tenant(&TenantSlug::parse("acme").unwrap());
    for (number, name) in [("100", "Mario"), ("101", "Luigi"), ("102", "Anna")] {
        create_extension(&db, number, name, "acme").await.unwrap();
    }
    ctx
}

async fn record_of(ctx: &MongoContext, label: &str, call: CompletedCall) -> CdrRecord {
    let slugs = vec!["acme".to_string()];
    to_record(ctx, &slugs, call)
        .await
        .unwrap_or_else(|| panic!("{label}: nessun record"))
        .1
}

async fn record(ctx: &MongoContext, scene: &str) -> CdrRecord {
    record_of(ctx, scene, completed_from(scene, events(scene))).await
}

fn kinds(record: &CdrRecord) -> Vec<&str> {
    record.steps.iter().map(|s| s.kind.as_str()).collect()
}

fn only<'a>(record: &'a CdrRecord, kind: &str) -> &'a Step {
    let found: Vec<&Step> = record.steps.iter().filter(|s| s.kind == kind).collect();
    assert_eq!(found.len(), 1, "{kind}: {:#?}", record.steps);
    found[0]
}

/// Valori della tabella del §10.3 per una scena.
struct Expected {
    caller: &'static str,
    callee: &'static str,
    outcome: OutcomeKind,
    direction: Direction,
    kinds: &'static [&'static str],
}

async fn check(scene: &str, expected: Expected) -> CdrRecord {
    let mongo = common::start().await;
    let ctx = setup(&mongo).await;
    let record = record(&ctx, scene).await;
    assert_eq!(record.caller.number, expected.caller, "{scene}: caller");
    assert_eq!(record.callee.number, expected.callee, "{scene}: callee");
    assert_eq!(record.outcome, expected.outcome, "{scene}: outcome");
    assert_eq!(record.direction, expected.direction, "{scene}: direction");
    assert_eq!(
        kinds(&record),
        expected.kinds,
        "{scene}: {:#?}",
        record.steps
    );
    // Le gambe del server non sono mai l'oggetto di un passo.
    assert!(
        record.steps.iter().all(|s| !s.subject.contains("sys_")),
        "{scene}: {:#?}",
        record.steps
    );
    record
}

#[tokio::test]
async fn c2c_external_answered() {
    let record = check(
        "c2c_external_answered",
        Expected {
            caller: "100",
            callee: EXTERNAL,
            outcome: OutcomeKind::Answered,
            direction: Direction::Outbound,
            kinds: &[
                "click_to_call",
                "outbound_route",
                "outbound_trunk",
                "ring",
                "hangup",
            ],
        },
    )
    .await;
    assert_eq!(record.caller.kind, PartyKind::Extension);
    assert_eq!(record.caller.name.as_deref(), Some("Mario"));
    assert_eq!(record.callee.kind, PartyKind::External);
    let c2c = only(&record, "click_to_call");
    assert_eq!(
        (c2c.subject.as_str(), c2c.outcome.as_deref()),
        ("100", Some("risposto"))
    );
    assert_eq!(c2c.subject_kind, PartyKind::Extension);
    let ring = only(&record, "ring");
    assert_eq!(ring.subject, EXTERNAL);
    assert_eq!(ring.subject_kind, PartyKind::External);
    assert_eq!(record.answered_by, None);
    assert_eq!(only(&record, "hangup").subject, "chiamante");
}

#[tokio::test]
async fn c2c_internal_answered() {
    let record = check(
        "c2c_internal_answered",
        Expected {
            caller: "100",
            callee: "101",
            outcome: OutcomeKind::Answered,
            direction: Direction::Internal,
            kinds: &["click_to_call", "ring", "hangup"],
        },
    )
    .await;
    assert_eq!(record.callee.kind, PartyKind::Extension);
    assert_eq!(
        only(&record, "click_to_call").outcome.as_deref(),
        Some("risposto")
    );
    let ring = only(&record, "ring");
    assert_eq!(
        (ring.subject.as_str(), ring.outcome.as_deref()),
        ("101", Some("risposto"))
    );
    // Risponde `D`, mai `A`.
    assert_eq!(record.answered_by.as_deref(), Some("101"));
    assert_eq!(only(&record, "hangup").subject, "chiamante");
}

#[tokio::test]
async fn c2c_extension_no_answer() {
    let record = check(
        "c2c_extension_no_answer",
        Expected {
            caller: "100",
            callee: EXTERNAL,
            outcome: OutcomeKind::NoAnswer,
            direction: Direction::Outbound,
            kinds: &["click_to_call", "hangup"],
        },
    )
    .await;
    let c2c = only(&record, "click_to_call");
    assert_eq!(
        (c2c.subject.as_str(), c2c.outcome.as_deref()),
        ("100", Some("nessuna risposta"))
    );
    assert!(record.answered_at.is_none());
    assert_eq!(record.answered_by, None);
}

#[tokio::test]
async fn c2c_no_route() {
    let record = check(
        "c2c_no_route",
        Expected {
            caller: "100",
            callee: "999",
            outcome: OutcomeKind::Failed,
            direction: Direction::Internal,
            kinds: &["click_to_call", "hangup"],
        },
    )
    .await;
    let c2c = only(&record, "click_to_call");
    assert_eq!(
        (c2c.subject.as_str(), c2c.outcome.as_deref()),
        ("100", Some("non riuscito"))
    );
    assert_eq!(c2c.offset_ms, 0);
}

#[tokio::test]
async fn c2c_destination_busy() {
    let record = check(
        "c2c_destination_busy",
        Expected {
            caller: "100",
            callee: "102",
            outcome: OutcomeKind::Busy,
            direction: Direction::Internal,
            kinds: &["click_to_call", "ring", "hangup"],
        },
    )
    .await;
    assert_eq!(
        only(&record, "click_to_call").outcome.as_deref(),
        Some("risposto")
    );
    let ring = only(&record, "ring");
    assert_eq!(
        (ring.subject.as_str(), ring.outcome.as_deref()),
        ("102", Some("occupato"))
    );
    assert!(record.answered_at.is_none());
}

#[tokio::test]
async fn api_hold_resume() {
    let record = check(
        "api_hold_resume",
        Expected {
            caller: "100",
            callee: "101",
            outcome: OutcomeKind::Answered,
            direction: Direction::Internal,
            kinds: &["ring", "hangup"],
        },
    )
    .await;
    assert_eq!(record.answered_by.as_deref(), Some("101"));
}

#[tokio::test]
async fn api_blind_by_callee() {
    let record = check(
        "api_blind_by_callee",
        Expected {
            caller: "100",
            callee: "101",
            outcome: OutcomeKind::Answered,
            direction: Direction::Internal,
            kinds: &["ring", "ring", "transfer", "hangup"],
        },
    )
    .await;
    let transfer = only(&record, "transfer");
    assert_eq!(transfer.subject, "102");
    assert_eq!(transfer.from.as_deref(), Some("101"));
    assert_eq!(transfer.detail.as_deref(), Some("cieco"));
    assert_eq!(record.answered_by.as_deref(), Some("101"));
}

#[tokio::test]
async fn api_blind_by_caller() {
    let record = check(
        "api_blind_by_caller",
        Expected {
            caller: "100",
            callee: "101",
            outcome: OutcomeKind::Answered,
            direction: Direction::Internal,
            kinds: &["ring", "ring", "transfer", "hangup"],
        },
    )
    .await;
    let transfer = only(&record, "transfer");
    assert_eq!(transfer.subject, "102");
    assert_eq!(transfer.from.as_deref(), Some("100"));
    assert_eq!(transfer.detail.as_deref(), Some("cieco"));
}

#[tokio::test]
async fn api_attended_complete() {
    let record = check(
        "api_attended_complete",
        Expected {
            caller: "100",
            callee: "101",
            outcome: OutcomeKind::Answered,
            direction: Direction::Internal,
            kinds: &["ring", "ring", "transfer", "hangup"],
        },
    )
    .await;
    let rings: Vec<&str> = record
        .steps
        .iter()
        .filter(|s| s.kind == "ring")
        .map(|s| s.subject.as_str())
        .collect();
    assert_eq!(rings, ["101", "102"]);
    let transfer = only(&record, "transfer");
    assert_eq!(transfer.subject, "102");
    assert_eq!(transfer.from.as_deref(), Some("101"));
    assert_eq!(transfer.detail.as_deref(), Some("con consultazione"));
}

#[tokio::test]
async fn api_attended_cancel() {
    let record = check(
        "api_attended_cancel",
        Expected {
            caller: "100",
            callee: "101",
            outcome: OutcomeKind::Answered,
            direction: Direction::Internal,
            kinds: &["ring", "ring", "hangup"],
        },
    )
    .await;
    assert_eq!(record.answered_by.as_deref(), Some("101"));
}

/// Senza il marcatore `click_to_call` (il server non è riuscito a
/// scriverlo) il click-to-call si riconosce dalla gamba d'anello: stesso
/// record.
#[test]
fn c2c_without_marker() {
    for scene in [
        "c2c_internal_answered",
        "c2c_extension_no_answer",
        "c2c_destination_busy",
    ] {
        let all = events(scene);
        let without: Vec<CallEvent> = all
            .iter()
            .filter(|event| {
                !matches!(
                    event,
                    CallEvent::Event {
                        event: AriCallEvent::ChannelUserevent { userevent, .. },
                        ..
                    } if userevent.get("kind").map(String::as_str) == Some("click_to_call")
                )
            })
            .cloned()
            .collect();
        assert_eq!(without.len() + 1, all.len(), "{scene}");
        assert_eq!(
            completed_from(scene, without),
            completed_from(scene, all),
            "{scene}"
        );
    }
}

/// Il passo `transfer` del cieco dall'API è quello del cieco dal telefono
/// nella stessa scena (pezzo 4), a parte numeri e istanti.
#[tokio::test]
async fn api_transfer_step_like_phone() {
    let mongo = common::start().await;
    let ctx = setup(&mongo).await;
    let api = record(&ctx, "api_blind_by_callee").await;
    let phone = record_of(
        &ctx,
        "callee_blind_transfer-stasis",
        completed_from(
            "callee_blind_transfer-stasis",
            crate::cdr_stasis::events("callee_blind_transfer", "stasis"),
        ),
    )
    .await;
    let comparable = |step: &Step| {
        let mut value = serde_json::to_value(step).unwrap();
        let object = value.as_object_mut().unwrap();
        for key in ["offset_ms", "subject", "from"] {
            object.remove(key);
        }
        value
    };
    let (api, phone) = (only(&api, "transfer"), only(&phone, "transfer"));
    assert_eq!(comparable(api), comparable(phone));
    assert_eq!(api.from.is_some(), phone.from.is_some());
    assert_eq!(api.subject_kind, PartyKind::Extension);
}
