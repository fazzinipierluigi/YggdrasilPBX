//! Scrittore del registro chiamate (`cdr::writer`): dagli eventi ARI della
//! fixture ai record nel database del tenant. MongoDB con testcontainers.

mod common;

use futures::stream::TryStreamExt;
use mongodb::bson::{DateTime, doc};
use std::sync::Arc;
use tokio::sync::mpsc;
use yggdrasil_ari::{CallEvent, parse_call_event};
use yggdrasil_db::{MongoContext, TenantDocument, TenantSlug, TenantStatus};
use yggdrasil_server::cdr::collector::Collector;
use yggdrasil_server::cdr::writer::{run_cdr, to_record};
use yggdrasil_telephony::cdr::record::{
    CDR_COLLECTION, CdrRecord, Direction, OutcomeKind, PartyKind,
};
use yggdrasil_telephony::extension::create_extension;

const INBOUND_QUEUE: &str =
    include_str!("fixtures/cdr/inbound_queue_first_member_no_answer_second_answers.jsonl");
const INTERNAL: &str = include_str!("fixtures/cdr/internal_answered.jsonl");
const BLIND: &str = include_str!("fixtures/cdr/blind_transfer.jsonl");

fn events(fixture: &str) -> Vec<CallEvent> {
    fixture
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| parse_call_event(line).expect("riga della fixture"))
        .collect()
}

async fn setup(mongo: &common::TestMongo) -> Arc<MongoContext> {
    let ctx = Arc::new(MongoContext::connect(&mongo.uri).await.unwrap());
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
        ("101", "Luisa"),
        ("102", "Carla"),
        ("201", "Anna"),
        ("202", "Paolo"),
    ] {
        create_extension(&db, number, name, "acme").await.unwrap();
    }
    ctx
}

async fn records(ctx: &MongoContext) -> Vec<CdrRecord> {
    let db = ctx.tenant(&TenantSlug::parse("acme").unwrap());
    db.collection::<CdrRecord>(CDR_COLLECTION)
        .find(doc! {})
        .await
        .unwrap()
        .try_collect()
        .await
        .unwrap()
}

/// Esegue `run_cdr` con gli eventi dati e il canale chiuso subito dopo.
async fn run(ctx: &Arc<MongoContext>, events: Vec<CallEvent>) {
    let (tx, rx) = mpsc::unbounded_channel();
    for event in events {
        tx.send(event).unwrap();
    }
    drop(tx);
    run_cdr(ctx.clone(), rx, std::future::pending::<()>()).await;
}

/// Chiamate concluse dal collettore per gli eventi dati.
fn completed(fixture: &str) -> Vec<yggdrasil_server::cdr::collector::CompletedCall> {
    let mut collector = Collector::new();
    let mut done = Vec::new();
    for event in events(fixture) {
        done.extend(collector.apply(event));
    }
    done
}

#[tokio::test]
async fn inbound_call_is_written_to_its_tenant() {
    let mongo = common::start().await;
    let ctx = setup(&mongo).await;
    run(&ctx, events(INBOUND_QUEUE)).await;

    let records = records(&ctx).await;
    assert_eq!(records.len(), 1);
    let record = &records[0];
    assert_eq!(record.id, "1793348042.10");
    assert_eq!(record.direction, Direction::Inbound);
    assert_eq!(record.outcome, OutcomeKind::Answered);
    assert_eq!(record.caller.kind, PartyKind::External);
    assert_eq!(record.caller.country.as_deref(), Some("IT"));
    assert_eq!(record.caller.e164.as_deref(), Some("+393331234567"));
    assert_eq!(record.caller.name.as_deref(), Some("Rossi"));
    assert_eq!(record.callee.kind, PartyKind::TenantNumber);
    assert_eq!(record.callee.number, "0612345678");
    assert_eq!(record.answered_by.as_deref(), Some("202"));
    assert!(record.search_extensions.contains(&"202".to_string()));
    assert!(record.search_numbers.contains(&"+393331234567".to_string()));
    assert_eq!(record.steps[0].offset_ms, 0);
    let ring = record.steps.iter().find(|s| s.kind == "ring").unwrap();
    assert_eq!(ring.subject_kind, PartyKind::Extension);
    let trunk = &record.steps[0];
    assert_eq!(trunk.subject_kind, PartyKind::TenantNumber);
}

#[tokio::test]
async fn internal_call_uses_extension_display_names() {
    let mongo = common::start().await;
    let ctx = setup(&mongo).await;
    run(&ctx, events(INTERNAL)).await;

    let records = records(&ctx).await;
    assert_eq!(records.len(), 1);
    let record = &records[0];
    assert_eq!(record.direction, Direction::Internal);
    assert_eq!(record.caller.kind, PartyKind::Extension);
    assert_eq!(record.caller.name.as_deref(), Some("Mario"));
    assert_eq!(record.callee.kind, PartyKind::Extension);
    assert_eq!(record.callee.name.as_deref(), Some("Luisa"));
    assert!(record.search_numbers.is_empty());
}

#[tokio::test]
async fn call_without_tenant_is_dropped() {
    let mongo = common::start().await;
    let ctx = setup(&mongo).await;
    let foreign = INBOUND_QUEUE.replace("PJSIP/acme-", "PJSIP/other-");

    let mut done = completed(&foreign);
    assert_eq!(done.len(), 1);
    let slugs = vec!["acme".to_string()];
    assert!(to_record(&ctx, &slugs, done.remove(0)).await.is_none());

    run(&ctx, events(&foreign)).await;
    assert!(records(&ctx).await.is_empty());
}

#[tokio::test]
async fn shutdown_flushes_open_calls() {
    let mongo = common::start().await;
    let ctx = setup(&mongo).await;

    let (tx, rx) = mpsc::unbounded_channel();
    for event in events(INBOUND_QUEUE).into_iter().take(5) {
        tx.send(event).unwrap();
    }
    // Il canale resta aperto: a fermare il collettore è lo spegnimento.
    run_cdr(ctx.clone(), rx, std::future::ready(())).await;
    drop(tx);

    let records = records(&ctx).await;
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].outcome, OutcomeKind::Interrupted);
    assert!(records[0].incomplete);
}

#[tokio::test]
async fn transfer_to_an_extension_is_not_external() {
    let mongo = common::start().await;
    let ctx = setup(&mongo).await;
    run(&ctx, events(BLIND)).await;

    let records = records(&ctx).await;
    assert_eq!(records.len(), 1);
    let transfer = records[0]
        .steps
        .iter()
        .find(|s| s.kind == "transfer")
        .unwrap();
    assert_eq!(transfer.subject, "102");
    assert_eq!(transfer.subject_kind, PartyKind::Extension);
    assert_eq!(transfer.from.as_deref(), Some("101"));
}

#[tokio::test]
async fn transfer_to_a_number_that_is_not_an_extension_is_external() {
    let mongo = common::start().await;
    let ctx = setup(&mongo).await;
    let fixture = BLIND.replace("\"exten\":\"102\"", "\"exten\":\"0612345000\"");
    let mut done = completed(&fixture);
    assert_eq!(done.len(), 1);
    let slugs = vec!["acme".to_string()];
    let (_, record) = to_record(&ctx, &slugs, done.remove(0)).await.unwrap();
    let transfer = record.steps.iter().find(|s| s.kind == "transfer").unwrap();
    assert_eq!(transfer.subject, "0612345000");
    assert_eq!(transfer.subject_kind, PartyKind::External);
    assert_eq!(record.direction, Direction::Internal);
}
