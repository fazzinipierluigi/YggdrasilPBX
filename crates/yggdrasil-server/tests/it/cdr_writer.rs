//! Scrittore del registro chiamate (`cdr::writer`): dagli eventi ARI della
//! fixture ai record nel database del tenant. MongoDB di test (pool o container).

use crate::common;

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
    include_str!("../fixtures/cdr/inbound_queue_first_member_no_answer_second_answers.jsonl");
const INTERNAL: &str = include_str!("../fixtures/cdr/internal_answered.jsonl");
const BLIND: &str = include_str!("../fixtures/cdr/blind_transfer.jsonl");
const DESK: &str = include_str!("../fixtures/cdr/hotdesk_occupied_call.jsonl");
const MOBILE: &str = include_str!("../fixtures/cdr/mobile_answers.jsonl");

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

/// Chiamata conclusa vista solo dall'istantanea, con un solo canale.
fn snapshot_call(
    channel: &str,
    direction: Direction,
    caller: &str,
    callee: &str,
) -> yggdrasil_server::cdr::collector::CompletedCall {
    use yggdrasil_server::cdr::collector::{ChannelInfo, CompletedCall};
    CompletedCall {
        linkedid: "1793347200.40".to_string(),
        channels: vec![ChannelInfo {
            id: "1793347200.40".to_string(),
            name: format!("PJSIP/acme-{channel}-00000040"),
            endpoint: format!("acme-{channel}"),
            context: "tenant-acme".to_string(),
            exten: callee.to_string(),
            caller_number: caller.to_string(),
            caller_name: "Rossi".to_string(),
            connected_number: String::new(),
            connected_name: String::new(),
        }],
        started_ms: 1_793_347_200_000,
        answered_ms: None,
        ended_ms: 1_793_347_230_000,
        direction,
        caller_number: caller.to_string(),
        caller_name: "Rossi".to_string(),
        callee_number: callee.to_string(),
        callee_name: String::new(),
        outcome: OutcomeKind::Interrupted,
        answered_by: None,
        incomplete: true,
        steps: Vec::new(),
        recordings: Vec::new(),
    }
}

/// Fix I1 (review finale): chiamata in entrata vista dall'istantanea solo
/// dalla gamba dell'interno (direzione stimata interna). Il chiamante
/// esterno non diventa un interno e non entra nella ricerca per interno.
#[tokio::test]
async fn snapshot_inbound_external_caller_is_never_an_extension() {
    let mongo = common::start().await;
    let ctx = setup(&mongo).await;
    let slugs = vec!["acme".to_string()];
    let call = snapshot_call("201", Direction::Internal, "+393331234567", "201");
    let (_, record) = to_record(&ctx, &slugs, call).await.unwrap();
    assert_eq!(record.caller.kind, PartyKind::External);
    assert_eq!(record.caller.e164.as_deref(), Some("+393331234567"));
    assert_eq!(record.callee.kind, PartyKind::Extension);
    assert_eq!(record.search_extensions, ["201"]);
    assert!(record.search_numbers.contains(&"+393331234567".to_string()));
}

/// Fix I1 (review finale): chiamata in uscita vista dall'istantanea senza
/// marcatore della rotta (direzione stimata interna). Il numero composto
/// non è un numero del tenant: è esterno.
#[tokio::test]
async fn snapshot_outbound_callee_is_external() {
    let mongo = common::start().await;
    let ctx = setup(&mongo).await;
    let slugs = vec!["acme".to_string()];
    let call = snapshot_call("201", Direction::Internal, "201", "00442071234912");
    let (_, record) = to_record(&ctx, &slugs, call).await.unwrap();
    assert_eq!(record.caller.kind, PartyKind::Extension);
    assert_eq!(record.callee.kind, PartyKind::External);
    assert_eq!(record.callee.country.as_deref(), Some("GB"));
    assert_eq!(record.search_extensions, ["201"]);
}

/// Fix I1 (review finale): il numero di una coda del tenant resta un numero
/// del tenant, non diventa esterno.
#[tokio::test]
async fn internal_call_to_a_queue_number_is_a_tenant_number() {
    let mongo = common::start().await;
    let ctx = setup(&mongo).await;
    let db = ctx.tenant(&TenantSlug::parse("acme").unwrap());
    yggdrasil_telephony::queue::create_queue(
        &db,
        "600",
        "Assistenza",
        yggdrasil_telephony::queue::QueueStrategy::RingAll,
        vec!["201".to_string()],
    )
    .await
    .unwrap();
    let slugs = vec!["acme".to_string()];
    let call = snapshot_call("100", Direction::Internal, "100", "600");
    let (_, record) = to_record(&ctx, &slugs, call).await.unwrap();
    assert_eq!(record.callee.kind, PartyKind::TenantNumber);
    assert_eq!(record.search_extensions, ["100"]);
}

/// Fix I1 (review finale): una chiamata aperta dall'istantanea ARI e
/// scritta da `run_cdr`: l'istantanea ha solo la gamba dell'interno di una
/// chiamata in entrata.
#[tokio::test]
async fn snapshot_opened_call_does_not_index_the_external_caller() {
    let mongo = common::start().await;
    let ctx = setup(&mongo).await;
    let leg: yggdrasil_ari::AriChannel = serde_json::from_value(serde_json::json!({
        "id": "1793347200.50",
        "name": "PJSIP/acme-201-00000050",
        "state": "Up",
        "caller": {"name": "Rossi", "number": "+393331234567"},
        "connected": {"name": "", "number": ""},
        "dialplan": {"context": "tenant-acme", "exten": "201", "priority": 1},
        "creationtime": "2026-10-30T09:00:00.000+0100",
        "channelvars": {"CHANNEL(linkedid)": "1793347200.49"}
    }))
    .unwrap();
    run(
        &ctx,
        vec![
            CallEvent::Connected {
                channels: vec![leg.clone()],
            },
            CallEvent::Event {
                at_ms: 1_793_347_230_000,
                event: yggdrasil_ari::AriCallEvent::ChannelDestroyed {
                    channel: leg,
                    cause: 16,
                    cause_txt: "Normal Clearing".to_string(),
                },
            },
        ],
    )
    .await;
    let records = records(&ctx).await;
    assert_eq!(records.len(), 1);
    let record = &records[0];
    assert!(record.incomplete);
    assert_eq!(record.caller.kind, PartyKind::External);
    assert!(
        !record
            .search_extensions
            .iter()
            .any(|n| n.contains("3331234567"))
    );
    assert_eq!(record.search_extensions, ["201"]);
}

/// Chiamata da una postazione occupata: il chiamante è l'occupante, con il
/// suo nome; la postazione è nel percorso e nella ricerca per interno.
#[tokio::test]
async fn occupied_desk_call_has_the_occupant_as_caller() {
    let mongo = common::start().await;
    let ctx = setup(&mongo).await;
    let db = ctx.tenant(&TenantSlug::parse("acme").unwrap());
    create_extension(&db, "200", "Sala riunioni", "acme")
        .await
        .unwrap();
    run(&ctx, events(DESK)).await;

    let records = records(&ctx).await;
    assert_eq!(records.len(), 1);
    let record = &records[0];
    assert_eq!(record.direction, Direction::Internal);
    assert_eq!(record.caller.kind, PartyKind::Extension);
    assert_eq!(record.caller.number, "100");
    assert_eq!(record.caller.name.as_deref(), Some("Mario"));
    assert_eq!(record.callee.number, "101");
    let desk = &record.steps[0];
    assert_eq!(desk.kind, "hotdesk");
    assert_eq!(desk.subject, "200");
    assert_eq!(desk.subject_kind, PartyKind::Extension);
    assert_eq!(desk.detail.as_deref(), Some("100"));
    for number in ["100", "101", "200"] {
        assert!(
            record.search_extensions.contains(&number.to_string()),
            "{number} in {:?}",
            record.search_extensions
        );
    }
}

/// Il numero del cellulare è un numero esterno: censurato per chi non ha
/// `PersonalData`, completo per chi lo ha. Un solo record per la chiamata.
#[tokio::test]
async fn mobile_number_is_censored_like_other_external_numbers() {
    use yggdrasil_server::services::cdr::censor;
    use yggdrasil_telephony::cdr::number::{display_number, mask_number, normalize};
    use yggdrasil_telephony::settings::TenantSettings;

    let mongo = common::start().await;
    let ctx = setup(&mongo).await;
    run(&ctx, events(MOBILE)).await;

    let records = records(&ctx).await;
    assert_eq!(records.len(), 1);
    let record = records[0].clone();
    assert_eq!(record.direction, Direction::Internal);
    assert_eq!(record.caller.number, "101");
    assert_eq!(record.callee.number, "100");
    assert_eq!(record.callee.kind, PartyKind::Extension);
    let rings: Vec<_> = record.steps.iter().filter(|s| s.kind == "ring").collect();
    assert_eq!(rings.len(), 2, "{:?}", record.steps);
    assert_eq!(rings[1].subject, "0331234567");
    assert_eq!(rings[1].subject_kind, PartyKind::External);
    assert_eq!(rings[1].detail.as_deref(), Some("cellulare"));
    assert!(!record.steps.iter().any(|s| s.kind == "outbound_route"));

    let settings = TenantSettings::default();
    let normalized = normalize("0331234567", &settings.default_country);
    let hidden = censor(record.clone(), &settings, false);
    let ring = hidden
        .steps
        .iter()
        .find(|s| s.kind == "ring" && s.subject_kind == PartyKind::External)
        .unwrap();
    assert_eq!(ring.subject, mask_number(&normalized));
    let text = format!("{hidden:?}");
    assert!(!text.contains("0331234567"), "{text}");
    assert!(!text.contains("331234567"), "{text}");

    let shown = censor(record, &settings, true);
    let ring = shown
        .steps
        .iter()
        .find(|s| s.kind == "ring" && s.subject_kind == PartyKind::External)
        .unwrap();
    assert_eq!(ring.subject, display_number(&normalized));
}

// --- Rubrica condivisa (Fase 3, pezzo 6, Task 5): nome dal contatto ---

/// Contatto `Mario Rossi` della rubrica condivisa di `acme` con `number`;
/// restituisce il suo id in esadecimale.
async fn add_contact(ctx: &MongoContext, number: &str) -> String {
    use yggdrasil_telephony::contacts::{ContactFields, ContactNumber, ContactStore, NumberType};
    let db = ctx.tenant(&TenantSlug::parse("acme").unwrap());
    let fields = ContactFields {
        first_name: "Mario".to_string(),
        last_name: "Rossi".to_string(),
        numbers: vec![ContactNumber {
            r#type: NumberType::Cellulare,
            number: number.to_string(),
        }],
        ..ContactFields::default()
    };
    ContactStore::shared(&db)
        .create(fields, "u1", "IT")
        .await
        .unwrap()
        .id
        .to_hex()
}

/// La fixture in entrata con il nome del chiamante cambiato dopo la prima
/// apparizione, come lo vede il collettore dopo il `Gosub` del nome: un
/// evento `ChannelCallerId` e il nuovo nome in tutti gli eventi seguenti.
fn renamed_after_gosub(fixture: &str, name: &str) -> Vec<CallEvent> {
    let caller_id = r#"{"type":"ChannelCallerId","timestamp":"2026-10-30T09:14:02.005+0100","caller_presentation":0,"caller_presentation_txt":"Presentation Allowed, Not Screened","channel":{"id":"1793348042.10","name":"PJSIP/acme-Telecom-0000000a","state":"Ring","caller":{"name":"NAME","number":"+393331234567"},"connected":{"name":"","number":""},"dialplan":{"context":"from-trunk-acme-Telecom","exten":"0612345678","priority":5},"creationtime":"2026-10-30T09:14:02.000+0100","channelvars":{"CHANNEL(linkedid)":"1793348042.10"}}}"#
        .replace("NAME", name);
    let mut lines: Vec<String> = fixture
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(str::to_string)
        .collect();
    for line in lines.iter_mut().skip(1) {
        *line = line.replace(
            r#""caller":{"name":"Rossi""#,
            &format!(r#""caller":{{"name":"{name}""#),
        );
    }
    lines.insert(1, caller_id);
    lines
        .iter()
        .filter_map(|line| parse_call_event(line))
        .collect()
}

#[tokio::test]
async fn inbound_caller_gets_contact_name_and_id() {
    let mongo = common::start().await;
    let ctx = setup(&mongo).await;
    let id = add_contact(&ctx, "333 1234567").await;
    run(&ctx, events(INBOUND_QUEUE)).await;

    let records = records(&ctx).await;
    assert_eq!(records.len(), 1);
    let caller = &records[0].caller;
    assert_eq!(caller.kind, PartyKind::External);
    assert_eq!(caller.name.as_deref(), Some("Mario Rossi"));
    assert_eq!(caller.contact.as_deref(), Some(id.as_str()));
    // Il chiamato è un numero del tenant: nessun contatto.
    assert_eq!(records[0].callee.contact, None);
}

#[tokio::test]
async fn outbound_callee_gets_contact_name() {
    let mongo = common::start().await;
    let ctx = setup(&mongo).await;
    let id = add_contact(&ctx, "+44 20 7123 4912").await;
    let slugs = vec!["acme".to_string()];
    let call = snapshot_call("201", Direction::Outbound, "201", "00442071234912");
    let (_, record) = to_record(&ctx, &slugs, call).await.unwrap();
    assert_eq!(record.caller.kind, PartyKind::Extension);
    assert_eq!(record.caller.contact, None);
    assert_eq!(record.callee.kind, PartyKind::External);
    assert_eq!(record.callee.name.as_deref(), Some("Mario Rossi"));
    assert_eq!(record.callee.contact.as_deref(), Some(id.as_str()));
}

#[tokio::test]
async fn contact_name_even_with_mode_mai() {
    use yggdrasil_telephony::contacts::{CallerNameMode, ContactsSettings, save_contacts_settings};
    let mongo = common::start().await;
    let ctx = setup(&mongo).await;
    let id = add_contact(&ctx, "+393331234567").await;
    let db = ctx.tenant(&TenantSlug::parse("acme").unwrap());
    save_contacts_settings(
        &db,
        &ContactsSettings {
            caller_name: CallerNameMode::Mai,
        },
    )
    .await
    .unwrap();
    run(&ctx, events(INBOUND_QUEUE)).await;

    let records = records(&ctx).await;
    assert_eq!(records[0].caller.name.as_deref(), Some("Mario Rossi"));
    assert_eq!(records[0].caller.contact.as_deref(), Some(id.as_str()));
}

#[tokio::test]
async fn no_contact_keeps_channel_name() {
    let mongo = common::start().await;
    let ctx = setup(&mongo).await;
    // Un contatto con un altro numero non cambia nulla.
    add_contact(&ctx, "+390299999999").await;
    run(&ctx, events(INBOUND_QUEUE)).await;

    let records = records(&ctx).await;
    assert_eq!(records[0].caller.name.as_deref(), Some("Rossi"));
    assert_eq!(records[0].caller.contact, None);
}

#[tokio::test]
async fn name_changed_after_gosub_is_ignored() {
    let mongo = common::start().await;
    let ctx = setup(&mongo).await;
    // Senza contatto: resta il nome della prima apparizione (il provider),
    // non quello messo dalla subroutine.
    run(&ctx, renamed_after_gosub(INBOUND_QUEUE, "Dalla Subroutine")).await;
    let records = records(&ctx).await;
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].caller.name.as_deref(), Some("Rossi"));
    assert_eq!(records[0].caller.contact, None);

    // Con il contatto: il nome del contatto, qualunque cosa dica l'evento.
    let id = add_contact(&ctx, "+393331234567").await;
    let call = completed_from(renamed_after_gosub(INBOUND_QUEUE, "Dalla Subroutine"));
    let slugs = vec!["acme".to_string()];
    let (_, record) = to_record(&ctx, &slugs, call).await.unwrap();
    assert_eq!(record.caller.name.as_deref(), Some("Mario Rossi"));
    assert_eq!(record.caller.contact.as_deref(), Some(id.as_str()));
}

/// L'unica chiamata conclusa dal collettore per questi eventi.
fn completed_from(events: Vec<CallEvent>) -> yggdrasil_server::cdr::collector::CompletedCall {
    let mut collector = Collector::new();
    let mut done = Vec::new();
    for event in events {
        done.extend(collector.apply(event));
    }
    assert_eq!(done.len(), 1);
    done.remove(0)
}

// --- Contatti personali (Fase 3, pezzo 7, Task 4, spec §7.6) ---

#[tokio::test]
async fn personal_name_never_in_cdr() {
    use yggdrasil_telephony::contacts::{
        ContactFields, ContactNumber, ContactStore, NumberType, link_user,
    };
    let mongo = common::start().await;
    let ctx = setup(&mongo).await;
    let db = ctx.tenant(&TenantSlug::parse("acme").unwrap());
    // L'interno che risponde (202) è legato a `u202`, che ha il chiamante
    // fra i suoi contatti personali.
    db.collection::<mongodb::bson::Document>("users")
        .insert_one(doc! { "_id": "u202", "username": "u202" })
        .await
        .unwrap();
    link_user(&db, "202", Some("u202")).await.unwrap();
    let personal = ContactStore::personal(&db, "u202")
        .create(
            ContactFields {
                first_name: "Zia".to_string(),
                last_name: "Pina".to_string(),
                numbers: vec![ContactNumber {
                    r#type: NumberType::Cellulare,
                    number: "+39 333 1234567".to_string(),
                }],
                ..ContactFields::default()
            },
            "u202",
            "IT",
        )
        .await
        .unwrap()
        .id
        .to_hex();
    let no_personal_data = |record: &CdrRecord| {
        let text = serde_json::to_string(record).unwrap();
        assert!(!text.contains("Zia"), "{text}");
        assert!(!text.contains("Pina"), "{text}");
        assert!(!text.contains(&personal), "{text}");
    };

    // Nome personale impostato sul canale dopo `ChannelCreated`: nel
    // registro il nome del provider e nessun contatto.
    run(&ctx, renamed_after_gosub(INBOUND_QUEUE, "Zia Pina")).await;
    let records = records(&ctx).await;
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].caller.name.as_deref(), Some("Rossi"));
    assert_eq!(records[0].caller.contact, None);
    no_personal_data(&records[0]);

    // Con un contatto condiviso: il nome e l'id condivisi.
    let shared = add_contact(&ctx, "+393331234567").await;
    let call = completed_from(renamed_after_gosub(INBOUND_QUEUE, "Zia Pina"));
    let slugs = vec!["acme".to_string()];
    let (_, record) = to_record(&ctx, &slugs, call).await.unwrap();
    assert_eq!(record.caller.name.as_deref(), Some("Mario Rossi"));
    assert_eq!(record.caller.contact.as_deref(), Some(shared.as_str()));
    no_personal_data(&record);
}
