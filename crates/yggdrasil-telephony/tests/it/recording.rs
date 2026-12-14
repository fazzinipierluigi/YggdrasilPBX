//! Opzioni, metadati e conservazione delle registrazioni (Fase 2, pezzo 6,
//! Task 2).

use crate::common;

use mongodb::Database;
use mongodb::bson::{DateTime, doc, from_document, to_document};
use yggdrasil_db::{TenantSlug, apply_pending};
use yggdrasil_telephony::TELEPHONY_MIGRATIONS;
use yggdrasil_telephony::cdr::record::Step;
use yggdrasil_telephony::conference::ConferenceRoom;
use yggdrasil_telephony::extension::Extension;
use yggdrasil_telephony::queue::Queue;
use yggdrasil_telephony::recording::{
    ExtensionRecordMode, RecordOption, RecordingMeta, RecordingOrigin, RecordingOriginKind,
    RecordingQuery, count_expired, delete_recording, expired_recordings, get_recording,
    insert_recording, list_recordings, mark_missing, recording_dir, recording_step,
    retention_days_valid, search_after,
};
use yggdrasil_telephony::route::{InboundRoute, OutboundRoute};
use yggdrasil_telephony::settings::TenantSettings;

const DAY_MS: i64 = 86_400_000;

async fn tenant(mongo: &common::TestMongo) -> Database {
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());
    apply_pending(&db, &TELEPHONY_MIGRATIONS).await.unwrap();
    db
}

fn meta(id: &str, file: &str, started_ms: i64, ended_ms: i64) -> RecordingMeta {
    RecordingMeta {
        id: id.to_string(),
        linkedid: format!("call-{id}"),
        origin: RecordingOrigin::Queue {
            id: "600".to_string(),
            name: "Vendite".to_string(),
        },
        file: file.to_string(),
        started_at: DateTime::from_millis(started_ms),
        ended_at: DateTime::from_millis(ended_ms),
        duration_s: 60,
        size_bytes: 960_000,
        caller: "+393331112222".to_string(),
        called: "201".to_string(),
        extensions: vec!["201".to_string()],
        search_numbers: vec!["+393331112222".to_string()],
        missing: false,
    }
}

#[test]
fn record_options_default_off_with_announce() {
    let option = RecordOption::default();
    assert!(!option.enabled);
    assert!(option.announce);
    assert_eq!(option.announce_sound, None);
    // Un documento parziale prende i valori predefiniti degli altri campi.
    let partial: RecordOption = from_document(doc! { "enabled": true }).unwrap();
    assert!(partial.enabled && partial.announce);
    assert_eq!(ExtensionRecordMode::default(), ExtensionRecordMode::None);
}

#[test]
fn old_documents_read_with_defaults() {
    let queue = Queue::new(
        "600",
        "Vendite",
        yggdrasil_telephony::queue::QueueStrategy::RingAll,
        vec![],
    );
    let mut stored = to_document(&queue).unwrap();
    stored.remove("record");
    let queue: Queue = from_document(stored).unwrap();
    assert_eq!(queue.record, RecordOption::default());

    let room = ConferenceRoom::new("riunione", "800");
    let mut stored = to_document(&room).unwrap();
    stored.remove("record");
    stored.remove("record_announce_sound");
    let room: ConferenceRoom = from_document(stored).unwrap();
    assert!(!room.record && room.record_announce_sound.is_none());

    let extension = Extension {
        number: "201".into(),
        display_name: "Anna".into(),
        sip_username: "acme-201".into(),
        sip_password: "x".into(),
        outbound_caller_id: None,
        class_of_service: None,
        max_devices: 1,
        mobile: None,
        hot_desk: false,
        pin_hash: None,
        occupant: None,
        follow_me: None,
        can_record_sounds: false,
        vm_on_no_answer: true,
        vm_on_busy: true,
        vm_on_unavailable: true,
        vm_ring_s: 20,
        record_mode: ExtensionRecordMode::All,
        record_on_demand: true,
        allowed_networks: Vec::new(),
        encryption: Default::default(),
        user_id: None,
        webrtc: None,
        created_at: DateTime::from_millis(0),
    };
    let mut stored = to_document(&extension).unwrap();
    stored.remove("record_mode");
    stored.remove("record_on_demand");
    let extension: Extension = from_document(stored).unwrap();
    assert_eq!(extension.record_mode, ExtensionRecordMode::None);
    assert!(!extension.record_on_demand);

    let inbound: InboundRoute = from_document(doc! {
        "_id": "r", "trunk": "t", "did": "any",
        "destination": { "kind": "hangup", "number": "" },
        "created_at": DateTime::from_millis(0),
    })
    .unwrap();
    assert_eq!(inbound.record, RecordOption::default());

    let outbound: OutboundRoute = from_document(doc! {
        "_id": "o", "priority": 1, "pattern": "_0X.", "strip": 0, "prepend": "",
        "fallback": { "strategy": "ordered", "trunks": ["t"] },
        "created_at": DateTime::from_millis(0),
    })
    .unwrap();
    assert_eq!(outbound.record, RecordOption::default());

    let settings: TenantSettings = from_document(doc! {
        "cdr_retention_months": 3,
        "mask_external_names": true,
        "default_country": "IT",
    })
    .unwrap();
    assert_eq!(settings.recording_retention_days, 30);
    assert_eq!(settings.recording_announce_sound, None);
}

#[test]
fn retention_range_is_1_to_3650() {
    assert!(!retention_days_valid(0));
    assert!(retention_days_valid(1));
    assert!(retention_days_valid(30));
    assert!(retention_days_valid(3650));
    assert!(!retention_days_valid(3651));
}

#[test]
fn recording_dir_uses_utc_dates() {
    // 2026-11-30 23:30 UTC: in Italia è già il primo dicembre.
    let ended = DateTime::from_millis(1_796_081_400_000);
    assert_eq!(
        recording_dir("acme", ended),
        std::path::PathBuf::from("acme/2026/11/30")
    );
    let ended = DateTime::from_millis(1_796_083_200_000 - 1_000);
    assert_eq!(
        recording_dir("acme", ended),
        std::path::PathBuf::from("acme/2026/11/30")
    );
    let ended = DateTime::from_millis(1_796_083_200_000 + 1_000);
    assert_eq!(
        recording_dir("acme", ended),
        std::path::PathBuf::from("acme/2026/12/01")
    );
}

#[tokio::test]
async fn insert_is_idempotent_on_file() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    let first = meta("a", "acme/2026/11/30/a.wav", 1_000, 61_000);
    assert!(insert_recording(&db, &first).await.unwrap());
    // Stesso file, altro id: non duplica e non sovrascrive.
    let again = meta("b", "acme/2026/11/30/a.wav", 2_000, 62_000);
    assert!(!insert_recording(&db, &again).await.unwrap());
    assert!(!insert_recording(&db, &first).await.unwrap());
    let all = list_recordings(&db, &RecordingQuery::default(), 0)
        .await
        .unwrap();
    assert_eq!(all, vec![first.clone()]);

    assert_eq!(get_recording(&db, "a").await.unwrap(), Some(first));
    assert!(get_recording(&db, "b").await.unwrap().is_none());
    assert!(mark_missing(&db, "a").await.unwrap());
    assert!(get_recording(&db, "a").await.unwrap().unwrap().missing);
    assert!(!mark_missing(&db, "zzz").await.unwrap());
    assert!(delete_recording(&db, "a").await.unwrap());
    assert!(!delete_recording(&db, "a").await.unwrap());
}

#[tokio::test]
async fn expired_counts_from_end_of_segment() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    let now = DateTime::from_millis(100 * DAY_MS);
    // Inizia 40 giorni fa e finisce 29: non scaduta con 30 giorni.
    let long = meta("long", "f/long.wav", 60 * DAY_MS, 71 * DAY_MS);
    // Finisce 31 giorni fa: scaduta.
    let old = meta("old", "f/old.wav", 68 * DAY_MS, 69 * DAY_MS);
    let fresh = meta("fresh", "f/fresh.wav", 99 * DAY_MS, 99 * DAY_MS + 60_000);
    for m in [&long, &old, &fresh] {
        insert_recording(&db, m).await.unwrap();
    }
    assert_eq!(count_expired(&db, now, 30).await.unwrap(), 1);
    let expired = expired_recordings(&db, now, 30).await.unwrap();
    assert_eq!(
        expired.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(),
        ["old"]
    );
    // Con conservazione più corta scade anche l'altra.
    assert_eq!(count_expired(&db, now, 20).await.unwrap(), 2);
    assert_eq!(count_expired(&db, now, 1).await.unwrap(), 2);
}

#[tokio::test]
async fn list_filters_by_date_number_extension_origin() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    let mut a = meta("a", "f/a.wav", 1_000, 2_000);
    a.origin = RecordingOrigin::InboundRoute {
        id: "r1".into(),
        name: "Principale".into(),
    };
    let mut b = meta("b", "f/b.wav", 3_000, 4_000);
    b.origin = RecordingOrigin::OnDemand {
        extension: "202".into(),
    };
    b.caller = "202".into();
    b.called = "201".into();
    b.extensions = vec!["202".into(), "201".into()];
    b.search_numbers = vec![];
    let mut c = meta("c", "f/c.wav", 5_000, 6_000);
    c.origin = RecordingOrigin::Conference {
        id: "800".into(),
        name: "riunione".into(),
    };
    c.extensions = vec!["203".into()];
    c.search_numbers = vec![];
    for m in [&a, &b, &c] {
        insert_recording(&db, m).await.unwrap();
    }
    let ids = |found: Vec<RecordingMeta>| found.into_iter().map(|m| m.id).collect::<Vec<_>>();
    let query = || RecordingQuery {
        default_country: "IT".into(),
        ..RecordingQuery::default()
    };

    // Più recente in alto.
    assert_eq!(
        ids(list_recordings(&db, &query(), 0).await.unwrap()),
        ["c", "b", "a"]
    );

    // Date: da incluso, a escluso.
    let mut q = query();
    q.from = Some(DateTime::from_millis(3_000));
    q.to = Some(DateTime::from_millis(5_000));
    assert_eq!(ids(list_recordings(&db, &q, 0).await.unwrap()), ["b"]);

    // Interno.
    let mut q = query();
    q.extension = Some("201".into());
    assert_eq!(ids(list_recordings(&db, &q, 0).await.unwrap()), ["b", "a"]);

    // Origine.
    let mut q = query();
    q.origin = Some(RecordingOriginKind::OnDemand);
    assert_eq!(ids(list_recordings(&db, &q, 0).await.unwrap()), ["b"]);
    q.origin = Some(RecordingOriginKind::Conference);
    assert_eq!(ids(list_recordings(&db, &q, 0).await.unwrap()), ["c"]);

    // Numero senza permesso: solo interni, nessun oracolo sui numeri esterni.
    let mut q = query();
    q.number = Some("+393331112222".into());
    assert!(list_recordings(&db, &q, 0).await.unwrap().is_empty());
    q.number = Some("201".into());
    assert_eq!(ids(list_recordings(&db, &q, 0).await.unwrap()), ["b", "a"]);

    // Numero con permesso: anche gli esterni, grezzi o normalizzati.
    let mut q = query();
    q.numbers_allowed = true;
    q.number = Some("+393331112222".into());
    assert_eq!(ids(list_recordings(&db, &q, 0).await.unwrap()), ["a"]);
    q.number = Some("333 1112222".into());
    assert_eq!(ids(list_recordings(&db, &q, 0).await.unwrap()), ["a"]);
}

#[test]
fn cdr_step_recording_round_trips() {
    let origins = [
        RecordingOrigin::InboundRoute {
            id: "r".into(),
            name: "Principale".into(),
        },
        RecordingOrigin::OnDemand {
            extension: "201".into(),
        },
    ];
    for origin in origins {
        let step = recording_step(1_500, &origin);
        assert_eq!(step.kind, "recording");
        assert_eq!(step.subject, origin.subject());
        let back: Step = from_document(to_document(&step).unwrap()).unwrap();
        assert_eq!(back, step);
    }
    let rule = recording_step(
        0,
        &RecordingOrigin::Queue {
            id: "600".into(),
            name: "Vendite".into(),
        },
    );
    assert_eq!(rule.detail.as_deref(), Some("regola"));
    assert_eq!(rule.name.as_deref(), Some("queue"));
    let key = recording_step(
        0,
        &RecordingOrigin::OnDemand {
            extension: "201".into(),
        },
    );
    assert_eq!(key.detail.as_deref(), Some("tasto"));
}

/// Cursore nel dominio (Fase 4, pezzo 7b, spec §14): dal più recente, a pari
/// `started_at` per `_id` crescente come `recordings_page`, senza ripetere né
/// saltare, con i filtri.
#[tokio::test]
async fn search_after_walks_ties_in_page_order() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    for (id, started) in [
        ("e", 3_000),
        ("b", 2_000),
        ("a", 2_000),
        ("c", 2_000),
        ("g", 1_000),
        ("d", 1_000),
        ("f", 0),
    ] {
        insert_recording(
            &db,
            &meta(id, &format!("f/{id}.wav"), started, started + 500),
        )
        .await
        .unwrap();
    }
    let expected = ["e", "a", "b", "c", "d", "g", "f"];
    let query = RecordingQuery::default();
    for limit in [1, 2, 3, 7, 50] {
        let mut seen: Vec<String> = Vec::new();
        let mut after: Option<(i64, String)> = None;
        for _ in 0..20 {
            let (rows, more) = search_after(&db, &query, after.clone(), limit)
                .await
                .unwrap();
            assert!(rows.len() <= limit as usize);
            after = rows
                .last()
                .map(|row| (row.started_at.timestamp_millis(), row.id.clone()));
            seen.extend(rows.into_iter().map(|row| row.id));
            if !more {
                break;
            }
        }
        assert_eq!(seen, expected, "limit {limit}");
    }
    // Lo stesso ordine della pagina a numero.
    let (page, _) = yggdrasil_telephony::recording::recordings_page(&db, &query, 0)
        .await
        .unwrap();
    let page: Vec<String> = page.into_iter().map(|row| row.id).collect();
    assert_eq!(page, expected);
    // Con un filtro.
    let filtered = RecordingQuery {
        from: Some(DateTime::from_millis(1_000)),
        to: Some(DateTime::from_millis(3_000)),
        ..RecordingQuery::default()
    };
    let (rows, more) = search_after(&db, &filtered, Some((2_000, "a".to_string())), 2)
        .await
        .unwrap();
    let ids: Vec<String> = rows.into_iter().map(|row| row.id).collect();
    assert_eq!(ids, ["b", "c"]);
    assert!(more);
}
