//! Registro chiamate del non disturbare (Fase 4, pezzo 6, spec §12): per ogni
//! scena registrata su Asterisk 22.11 dal Task 1 (fixture
//! `cdr/dnd/{scena}.jsonl`) il record del collettore. Il passo `dnd` vale
//! solo per le chiamate dirette all'interno: i membri dei ring group e gli
//! operatori delle code in non disturbare non lasciano passi.
//! MongoDB di test (pool o container).

use crate::common;

use mongodb::bson::DateTime;
use yggdrasil_ari::{CallEvent, parse_call_event};
use yggdrasil_db::{MongoContext, TenantDocument, TenantSlug, TenantStatus};
use yggdrasil_server::cdr::collector::{Collector, CompletedCall};
use yggdrasil_server::cdr::writer::to_record;
use yggdrasil_telephony::cdr::record::{CdrRecord, Direction, OutcomeKind, PartyKind, Step};
use yggdrasil_telephony::extension::create_extension;

/// Eventi della fixture `cdr/dnd/{scene}.jsonl`, senza i tipi che il
/// collettore non legge.
fn events(scene: &str) -> Vec<CallEvent> {
    let path = format!(
        "{}/tests/fixtures/cdr/dnd/{scene}.jsonl",
        env!("CARGO_MANIFEST_DIR")
    );
    std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("{path}: {error}"))
        .lines()
        .filter(|line| !line.trim().is_empty())
        .filter_map(parse_call_event)
        .collect()
}

/// Chiamate concluse dal collettore per la scena.
fn completed(scene: &str) -> Vec<CompletedCall> {
    let mut collector = Collector::new();
    let done: Vec<CompletedCall> = events(scene)
        .into_iter()
        .flat_map(|event| collector.apply(event))
        .collect();
    assert!(collector.shutdown().is_empty(), "{scene}: chiamate aperte");
    done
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
    for (number, name) in [
        ("100", "Mario"),
        ("101", "Luigi"),
        ("102", "Anna"),
        ("103", "Paolo"),
        ("104", "Sara"),
    ] {
        create_extension(&db, number, name, "acme").await.unwrap();
    }
    ctx
}

/// Il record dell'unica chiamata della scena.
async fn record(scene: &str) -> CdrRecord {
    let mongo = common::start().await;
    let ctx = setup(&mongo).await;
    let mut done = completed(scene);
    assert_eq!(done.len(), 1, "{scene}: {done:#?}");
    let slugs = vec!["acme".to_string()];
    to_record(&ctx, &slugs, done.remove(0))
        .await
        .unwrap_or_else(|| panic!("{scene}: nessun record"))
        .1
}

fn kinds(record: &CdrRecord) -> Vec<&str> {
    record.steps.iter().map(|s| s.kind.as_str()).collect()
}

fn only<'a>(record: &'a CdrRecord, kind: &str) -> &'a Step {
    let found: Vec<&Step> = record.steps.iter().filter(|s| s.kind == kind).collect();
    assert_eq!(found.len(), 1, "{kind}: {:#?}", record.steps);
    found[0]
}

/// Il passo `dnd` del record: subject l'interno, esito `Success`.
fn check_dnd(record: &CdrRecord, extension: &str) {
    let dnd = only(record, "dnd");
    assert_eq!(dnd.subject, extension, "{:#?}", record.steps);
    assert_eq!(dnd.subject_kind, PartyKind::Extension);
    assert_eq!(dnd.outcome.as_deref(), Some("Success"));
    assert_eq!(record.steps[0].kind, "dnd", "{:#?}", record.steps);
}

/// Nessun passo riguarda l'interno in non disturbare.
fn untouched(record: &CdrRecord, extension: &str) {
    assert!(
        record
            .steps
            .iter()
            .all(|s| s.kind != "dnd" && !(s.kind == "ring" && s.subject == extension)),
        "{:#?}",
        record.steps
    );
}

#[tokio::test]
async fn dnd_voicemail() {
    let record = record("dnd_voicemail").await;
    assert_eq!(
        kinds(&record),
        ["dnd", "voicemail", "hangup"],
        "{:#?}",
        record.steps
    );
    check_dnd(&record, "101");
    assert_eq!(record.caller.number, "100");
    assert_eq!(record.callee.number, "101");
    assert_eq!(record.direction, Direction::Internal);
    // Chi chiama riaggancia prima del bip: nessun messaggio.
    let voicemail = only(&record, "voicemail");
    assert_eq!(voicemail.subject, "101");
    assert_eq!(voicemail.outcome.as_deref(), Some("nessun messaggio"));
    assert_eq!(record.outcome, OutcomeKind::NoAnswer);
    assert_eq!(record.answered_by, None);
}

#[tokio::test]
async fn dnd_busy() {
    let record = record("dnd_busy").await;
    assert_eq!(kinds(&record), ["dnd", "hangup"], "{:#?}", record.steps);
    check_dnd(&record, "102");
    assert_eq!(record.caller.number, "100");
    assert_eq!(record.callee.number, "102");
    assert_eq!(record.outcome, OutcomeKind::Busy);
    assert!(record.answered_at.is_none());
}

#[tokio::test]
async fn dnd_follow_me_final() {
    let record = record("dnd_follow_me_final").await;
    // Il passo finale del follow-me di 103 è il ring group 600: squillano
    // 104 e 102, risponde 104. Nessun passo `follow_me`.
    assert_eq!(
        kinds(&record),
        ["dnd", "ring_group", "ring", "ring", "hangup"],
        "{:#?}",
        record.steps
    );
    check_dnd(&record, "103");
    assert_eq!(only(&record, "ring_group").subject, "commerciale");
    assert_eq!(record.outcome, OutcomeKind::Answered);
    assert_eq!(record.answered_by.as_deref(), Some("104"));
}

#[tokio::test]
async fn dnd_ring_group_member() {
    let record = record("dnd_ring_group_member").await;
    // Il membro 102 in non disturbare non squilla: né `dnd` né `ring`.
    assert_eq!(
        kinds(&record),
        ["ring_group", "ring", "hangup"],
        "{:#?}",
        record.steps
    );
    untouched(&record, "102");
    assert_eq!(only(&record, "ring").subject, "104");
    assert_eq!(record.outcome, OutcomeKind::Answered);
    assert_eq!(record.answered_by.as_deref(), Some("104"));
}

#[tokio::test]
async fn dnd_queue_agent() {
    let record = record("dnd_queue_agent").await;
    // L'operatore 102 in non disturbare non compare affatto.
    untouched(&record, "102");
    assert!(
        record.steps.iter().all(|s| s.subject != "102"),
        "{:#?}",
        record.steps
    );
    assert_eq!(record.outcome, OutcomeKind::Answered);
    assert_eq!(record.answered_by.as_deref(), Some("104"));
}

#[tokio::test]
async fn dnd_toggle_code() {
    let record = record("dnd_toggle_code").await;
    // Come gli altri codici di servizio: una chiamata dell'interno verso il
    // codice, senza passi `dnd`; l'`YggDnd` non è un passo.
    assert_eq!(kinds(&record), ["hangup"], "{:#?}", record.steps);
    assert_eq!(record.caller.number, "100");
    assert_eq!(record.callee.number, "*76");
}
