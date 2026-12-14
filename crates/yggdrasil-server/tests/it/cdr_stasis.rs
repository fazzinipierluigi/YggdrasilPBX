//! Registro chiamate delle chiamate degli interni in Stasis (Fase 4, pezzo
//! 4, spec §9): per ogni scena registrata su Asterisk 22.11 con le due
//! strade (fixture `cdr/stasis/{scena}-dial.jsonl` e `-stasis.jsonl`) il
//! record è lo stesso. MongoDB di test (pool o container).

use crate::common;

use mongodb::bson::DateTime;
use yggdrasil_ari::{CallEvent, parse_call_event};
use yggdrasil_db::{MongoContext, TenantDocument, TenantSlug, TenantStatus};
use yggdrasil_server::cdr::collector::{Collector, CompletedCall};
use yggdrasil_server::cdr::writer::to_record;
use yggdrasil_telephony::cdr::record::{CdrRecord, Step};
use yggdrasil_telephony::extension::create_extension;

/// Scarto ammesso fra gli `offset_ms` dei passi delle due strade. In
/// Stasis ogni passo arriva più tardi di qualche decina di millisecondi
/// (bridge, gamba e `Dial` di ARI: 6-22 ms nelle nove scene), e due scene
/// hanno uno scarto di mezzo secondo che non viene dal collettore: il
/// `Local/_attended` che entra nel bridge del server nel trasferimento
/// assistito (+518 ms, attesa di Asterisk) e il riaggancio del chiamato nel
/// trasferimento di chi chiama (-491 ms, tempi dello script della prova).
/// 600 ms coprono questi casi con un margine e restano sotto i tempi delle
/// scene (squilli di almeno 500 ms, conversazioni di secondi): un passo
/// spostato di un'azione intera non passa.
const OFFSET_TOLERANCE_MS: i64 = 600;

/// Le nove scene della prova del Task 1.
pub const SCENES: [&str; 9] = [
    "internal_answered",
    "internal_no_answer_voicemail",
    "busy",
    "outbound_answered",
    "inbound_answered",
    "callee_blind_transfer",
    "caller_blind_transfer",
    "callee_attended_transfer",
    "ring_group_all",
];

/// Eventi della fixture `{scene}-{way}.jsonl` (`way`: `dial` o `stasis`),
/// senza i tipi che il collettore non legge.
pub fn events(scene: &str, way: &str) -> Vec<CallEvent> {
    let path = format!(
        "{}/tests/fixtures/cdr/stasis/{scene}-{way}.jsonl",
        env!("CARGO_MANIFEST_DIR")
    );
    std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("{path}: {error}"))
        .lines()
        .filter(|line| !line.trim().is_empty())
        .filter_map(parse_call_event)
        .collect()
}

/// L'unica chiamata conclusa dal collettore per la fixture.
fn completed(scene: &str, way: &str) -> CompletedCall {
    let mut collector = Collector::new();
    let mut done: Vec<CompletedCall> = events(scene, way)
        .into_iter()
        .flat_map(|event| collector.apply(event))
        .collect();
    assert!(
        collector.shutdown().is_empty(),
        "{scene}-{way}: chiamate aperte"
    );
    assert_eq!(done.len(), 1, "{scene}-{way}: {done:#?}");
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

async fn record(ctx: &MongoContext, scene: &str, way: &str) -> CdrRecord {
    let slugs = vec!["acme".to_string()];
    to_record(ctx, &slugs, completed(scene, way))
        .await
        .unwrap_or_else(|| panic!("{scene}-{way}: nessun record"))
        .1
}

fn transfer(record: &CdrRecord) -> &Step {
    let transfers: Vec<&Step> = record
        .steps
        .iter()
        .filter(|s| s.kind == "transfer")
        .collect();
    assert_eq!(transfers.len(), 1, "{:#?}", record.steps);
    transfers[0]
}

#[tokio::test]
async fn stasis_path_same_record() {
    let mongo = common::start().await;
    let ctx = setup(&mongo).await;
    for scene in SCENES {
        let dial = record(&ctx, scene, "dial").await;
        let mut stasis = record(&ctx, scene, "stasis").await;
        if scene == "internal_no_answer_voicemail" {
            // Unica differenza ammessa: la causa della chiusura di chi
            // chiama. Con il `Dial()` classico Asterisk copia su di lui la
            // causa del telefono che non ha risposto (0); in Stasis il
            // `Dial()` è della gamba, e resta quella del BYE (16).
            let cause = |r: &CdrRecord| {
                r.steps
                    .iter()
                    .find(|s| s.kind == "hangup")
                    .and_then(|s| s.detail.clone())
            };
            assert_eq!(cause(&dial).as_deref(), Some("0 Unknown"));
            assert_eq!(cause(&stasis).as_deref(), Some("16 Normal Clearing"));
            for step in stasis.steps.iter_mut().filter(|s| s.kind == "hangup") {
                step.detail = cause(&dial);
            }
        }
        if scene == "busy" {
            // Il telefono occupato rifiuta subito: lo squillo dura pochi
            // millisecondi con il `Dial()` classico (2) e zero in Stasis,
            // dove `Dial` e `BUSY` hanno lo stesso istante. Non è una durata
            // persa: entrambe sono un rifiuto immediato.
            let ring = |r: &CdrRecord| {
                r.steps
                    .iter()
                    .find(|s| s.kind == "ring")
                    .and_then(|s| s.duration_ms)
            };
            assert!(ring(&dial).is_some_and(|ms| (0..=10).contains(&ms)));
            assert_eq!(ring(&stasis), Some(0));
            for step in stasis.steps.iter_mut().filter(|s| s.kind == "ring") {
                step.duration_ms = ring(&dial);
            }
        }
        common::assert_same_path(
            &common::normalized(&stasis),
            &common::normalized(&dial),
            OFFSET_TOLERANCE_MS,
            scene,
        );
    }
}

/// Il chiamato trasferisce: il trasferito è il `;2` della gamba, il passo
/// `transfer` è quello di oggi (cieco e con consultazione).
#[tokio::test]
async fn callee_transfer_via_leg() {
    let mongo = common::start().await;
    let ctx = setup(&mongo).await;
    for (scene, detail) in [
        ("callee_blind_transfer", "cieco"),
        ("callee_attended_transfer", "con consultazione"),
    ] {
        let record = record(&ctx, scene, "stasis").await;
        let step = transfer(&record);
        assert_eq!(step.from.as_deref(), Some("101"), "{scene}");
        assert_eq!(step.subject, "102", "{scene}");
        assert_eq!(step.detail.as_deref(), Some(detail), "{scene}");
        assert_eq!(record.answered_by.as_deref(), Some("101"), "{scene}");
    }
}

/// Chi chiama trasferisce dal bridge del server: Asterisk mette un `Local`
/// al suo posto; il passo `transfer` è quello di oggi.
#[tokio::test]
async fn caller_transfer_in_server_bridge() {
    let mongo = common::start().await;
    let ctx = setup(&mongo).await;
    let record = record(&ctx, "caller_blind_transfer", "stasis").await;
    let step = transfer(&record);
    assert_eq!(step.from.as_deref(), Some("100"));
    assert_eq!(step.subject, "102");
    assert_eq!(step.detail.as_deref(), Some("cieco"));
}

/// Chi ha risposto è il telefono, non il `;1` della gamba; un trunk non è
/// un interno.
#[tokio::test]
async fn answered_by_is_phone_not_leg() {
    let mongo = common::start().await;
    let ctx = setup(&mongo).await;
    for (scene, answered_by) in [
        ("internal_answered", Some("101")),
        ("inbound_answered", Some("101")),
        ("ring_group_all", Some("101")),
        ("outbound_answered", None),
    ] {
        let record = record(&ctx, scene, "stasis").await;
        assert_eq!(record.answered_by.as_deref(), answered_by, "{scene}");
        assert!(
            record.steps.iter().all(|s| !s.subject.contains("sys_dleg")),
            "{scene}: {:#?}",
            record.steps
        );
    }
}
