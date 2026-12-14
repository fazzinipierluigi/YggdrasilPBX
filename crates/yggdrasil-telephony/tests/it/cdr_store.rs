use crate::common;

use mongodb::bson::{DateTime, Document, doc};
use yggdrasil_db::{TenantSlug, apply_pending};
use yggdrasil_telephony::cdr::record::{
    CDR_COLLECTION, CdrRecord, Direction, OutcomeKind, Party, PartyKind,
};
use yggdrasil_telephony::cdr::store::{CdrFilter, PAGE_SIZE, insert_record, search, set_retention};
use yggdrasil_telephony::settings::{
    DefaultPathView, SETTINGS_COLLECTION, SystemLanguage, TenantSettings, get_settings,
    update_settings,
};
use yggdrasil_telephony::{TELEPHONY_MIGRATIONS, TelephonyError};

fn party(kind: PartyKind, number: &str) -> Party {
    Party {
        kind,
        number: number.to_string(),
        name: None,
        e164: None,
        country: None,
        contact: None,
    }
}

fn record(id: &str, started_ms: i64) -> CdrRecord {
    CdrRecord {
        id: id.to_string(),
        started_at: DateTime::from_millis(started_ms),
        answered_at: None,
        ended_at: DateTime::from_millis(started_ms + 10_000),
        total_ms: 10_000,
        talk_ms: 0,
        direction: Direction::Internal,
        caller: party(PartyKind::Extension, "100"),
        callee: party(PartyKind::Extension, "101"),
        outcome: OutcomeKind::NoAnswer,
        answered_by: None,
        incomplete: false,
        steps: vec![],
        search_numbers: vec![],
        search_extensions: vec!["100".to_string(), "101".to_string()],
    }
}

fn external_record(id: &str, started_ms: i64) -> CdrRecord {
    let mut r = record(id, started_ms);
    r.direction = Direction::Inbound;
    r.caller = Party {
        kind: PartyKind::External,
        number: "+393331234567".to_string(),
        name: None,
        e164: Some("+393331234567".to_string()),
        country: Some("IT".to_string()),
        contact: None,
    };
    r.callee = party(PartyKind::Extension, "100");
    r.search_numbers = vec!["+393331234567".to_string()];
    r.search_extensions = vec!["100".to_string()];
    r
}

fn filter() -> CdrFilter {
    CdrFilter {
        number: None,
        numbers_allowed: false,
        default_country: "IT".to_string(),
        from: None,
        to: None,
        direction: None,
        outcome: None,
        extension: None,
    }
}

#[tokio::test]
async fn insert_and_search_newest_first() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());
    for (id, ms) in [("a", 1_000), ("c", 3_000), ("b", 2_000)] {
        insert_record(&db, &record(id, ms)).await.unwrap();
    }
    let (found, more) = search(&db, &filter(), 0).await.unwrap();
    let ids: Vec<_> = found.iter().map(|r| r.id.as_str()).collect();
    assert_eq!(ids, ["c", "b", "a"]);
    assert!(!more);
    // sostituzione sullo stesso _id
    let mut again = record("a", 1_000);
    again.talk_ms = 5;
    insert_record(&db, &again).await.unwrap();
    let (found, _) = search(&db, &filter(), 0).await.unwrap();
    assert_eq!(found.len(), 3);
    assert_eq!(found[2].talk_ms, 5);
}

#[tokio::test]
async fn search_pages_of_fifty() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());
    for i in 0..=PAGE_SIZE {
        insert_record(&db, &record(&format!("r{i}"), i64::from(i) * 1000))
            .await
            .unwrap();
    }
    let (first, more) = search(&db, &filter(), 0).await.unwrap();
    assert_eq!(first.len(), 50);
    assert!(more);
    let (second, more) = search(&db, &filter(), 1).await.unwrap();
    assert_eq!(second.len(), 1);
    assert!(!more);
}

#[tokio::test]
async fn number_search_without_permission_matches_only_extensions() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());
    insert_record(&db, &external_record("x", 1_000))
        .await
        .unwrap();

    let mut f = filter();
    f.number = Some("3331234567".to_string());
    assert_eq!(search(&db, &f, 0).await.unwrap().0.len(), 0);
    f.numbers_allowed = true;
    assert_eq!(search(&db, &f, 0).await.unwrap().0.len(), 1);

    f.number = Some("100".to_string());
    assert_eq!(search(&db, &f, 0).await.unwrap().0.len(), 1);
    f.numbers_allowed = false;
    assert_eq!(search(&db, &f, 0).await.unwrap().0.len(), 1);
}

#[tokio::test]
async fn filters_by_direction_outcome_and_dates() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());
    let mut a = record("a", 1_000);
    a.direction = Direction::Outbound;
    a.outcome = OutcomeKind::Answered;
    insert_record(&db, &a).await.unwrap();
    insert_record(&db, &record("b", 2_000)).await.unwrap();
    insert_record(&db, &record("c", 3_000)).await.unwrap();

    let mut f = filter();
    f.direction = Some(Direction::Outbound);
    assert_eq!(search(&db, &f, 0).await.unwrap().0.len(), 1);

    let mut f = filter();
    f.outcome = Some(OutcomeKind::NoAnswer);
    assert_eq!(search(&db, &f, 0).await.unwrap().0.len(), 2);

    let mut f = filter();
    f.from = Some(DateTime::from_millis(2_000));
    f.to = Some(DateTime::from_millis(3_000));
    let ids: Vec<_> = search(&db, &f, 0)
        .await
        .unwrap()
        .0
        .into_iter()
        .map(|r| r.id)
        .collect();
    assert_eq!(ids, ["b"]);
}

#[tokio::test]
async fn settings_default_when_absent() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());
    assert_eq!(get_settings(&db).await.unwrap(), TenantSettings::default());
    let changed = TenantSettings {
        cdr_retention_months: 6,
        mask_external_names: false,
        default_country: "DE".to_string(),
        cdr_default_path_view: DefaultPathView::Table,
        timezone: "Europe/Rome".to_string(),
        language: SystemLanguage::En,
        recording_retention_days: 90,
        recording_announce_sound: Some("avviso".to_string()),
    };
    update_settings(&db, &changed).await.unwrap();
    assert_eq!(get_settings(&db).await.unwrap(), changed);
}

/// Documento salvato prima della vista del percorso predefinita: si legge
/// con la linea del tempo.
#[tokio::test]
async fn settings_saved_before_the_default_view_read_timeline() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());
    db.collection::<Document>(SETTINGS_COLLECTION)
        .insert_one(doc! {
            "_id": "tenant",
            "cdr_retention_months": 6,
            "mask_external_names": false,
            "default_country": "FR",
        })
        .await
        .unwrap();
    let settings = get_settings(&db).await.unwrap();
    assert_eq!(settings.cdr_default_path_view, DefaultPathView::Timeline);
    assert_eq!(settings.cdr_retention_months, 6);
    assert_eq!(settings.default_country, "FR");
}

#[tokio::test]
async fn settings_reject_out_of_range_and_unknown_country() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());
    for months in [0u8, 61] {
        let s = TenantSettings {
            cdr_retention_months: months,
            ..TenantSettings::default()
        };
        assert!(matches!(
            update_settings(&db, &s).await,
            Err(TelephonyError::InvalidValue(_))
        ));
    }
    let s = TenantSettings {
        default_country: "XX".to_string(),
        ..TenantSettings::default()
    };
    assert!(matches!(
        update_settings(&db, &s).await,
        Err(TelephonyError::InvalidValue(_))
    ));
    assert_eq!(get_settings(&db).await.unwrap(), TenantSettings::default());
}

async fn ttl_seconds(db: &mongodb::Database) -> Option<i64> {
    let mut cursor = db
        .run_command(doc! { "listIndexes": CDR_COLLECTION })
        .await
        .unwrap();
    let batch = cursor
        .get_document_mut("cursor")
        .unwrap()
        .get_array("firstBatch")
        .unwrap()
        .clone();
    batch
        .iter()
        .filter_map(|b| b.as_document())
        .find(|d: &&Document| d.get_str("name") == Ok("ended_at_1"))
        .and_then(|d| {
            d.get_i64("expireAfterSeconds")
                .ok()
                .or_else(|| d.get_i32("expireAfterSeconds").ok().map(i64::from))
        })
}

#[tokio::test]
async fn retention_update_creates_or_modifies_ttl() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());
    set_retention(&db, 6).await.unwrap();
    assert_eq!(ttl_seconds(&db).await, Some(6 * 30 * 86_400));
    set_retention(&db, 12).await.unwrap();
    assert_eq!(ttl_seconds(&db).await, Some(12 * 30 * 86_400));
}

/// Con l'utente che `docs/mongodb.md` prescrive (ruolo
/// `readWriteAnyDatabase`, MongoDB con autenticazione) la conservazione si
/// cambia e si riscrive uguale: `collMod` richiede `dbAdmin`, che quel ruolo
/// non ha, quindi non va usato. Il salvataggio delle impostazioni del tenant
/// (anche solo il fuso orario) passa sempre di qui.
#[tokio::test]
async fn retention_update_works_with_the_documented_mongodb_role() {
    use yggdrasil_testkit::testcontainers_modules::{
        mongo::Mongo,
        testcontainers::{ImageExt, runners::AsyncRunner},
    };
    let container = Mongo::default()
        .with_env_var("MONGO_INITDB_ROOT_USERNAME", "root")
        .with_env_var("MONGO_INITDB_ROOT_PASSWORD", "radice")
        .start()
        .await
        .unwrap();
    let host = container.get_host().await.unwrap();
    let port = container.get_host_port_ipv4(27017).await.unwrap();
    // Con l'utente iniziale l'immagine avvia prima un mongod temporaneo solo
    // su localhost: si riprova finché risponde quello vero.
    let root = mongodb::Client::with_uri_str(format!(
        "mongodb://root:radice@{host}:{port}/?authSource=admin"
    ))
    .await
    .unwrap();
    let mut created = None;
    for _ in 0..60 {
        created = Some(
            root.database("admin")
                .run_command(doc! {
                    "createUser": "yggdrasil",
                    "pwd": "segreta",
                    "roles": [{ "role": "readWriteAnyDatabase", "db": "admin" }],
                })
                .await,
        );
        if matches!(created, Some(Ok(_))) {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    }
    created.unwrap().unwrap();
    let app = mongodb::Client::with_uri_str(format!(
        "mongodb://yggdrasil:segreta@{host}:{port}/?authSource=admin"
    ))
    .await
    .unwrap();
    let db = app.database("tenant_acme");
    apply_pending(&db, &TELEPHONY_MIGRATIONS).await.unwrap();
    assert_eq!(ttl_seconds(&db).await, Some(3 * 30 * 86_400));
    set_retention(&db, 3).await.unwrap();
    set_retention(&db, 12).await.unwrap();
    assert_eq!(ttl_seconds(&db).await, Some(12 * 30 * 86_400));
    update_settings(
        &db,
        &TenantSettings {
            timezone: "Asia/Tokyo".to_string(),
            ..TenantSettings::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(ttl_seconds(&db).await, Some(3 * 30 * 86_400));
}

#[tokio::test]
async fn migration_creates_ttl_of_three_months() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());
    apply_pending(&db, &TELEPHONY_MIGRATIONS).await.unwrap();
    assert_eq!(ttl_seconds(&db).await, Some(3 * 30 * 86_400));
    let names = db
        .collection::<Document>(CDR_COLLECTION)
        .list_index_names()
        .await
        .unwrap();
    assert_eq!(names.len(), 5, "{names:?}");
    yggdrasil_db::rollback_to(&db, &TELEPHONY_MIGRATIONS, 2)
        .await
        .unwrap();
    let names = db
        .collection::<Document>(CDR_COLLECTION)
        .list_index_names()
        .await
        .unwrap();
    assert_eq!(names, ["_id_"]);
}
