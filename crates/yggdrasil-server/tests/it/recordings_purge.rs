//! Metadati e conservazione delle registrazioni (Fase 2, pezzo 6, Task 4):
//! una cartella finta su `tempdir` e MongoDB di test (pool o container).

use crate::common;

use mongodb::bson::{DateTime, doc};
use std::fs;
use std::os::unix::fs::symlink;
use std::path::Path;
use yggdrasil_db::{MongoContext, TenantSlug, apply_pending};
use yggdrasil_server::cdr::collector::{CompletedCall, RawRecording};
use yggdrasil_server::cdr::writer::to_record;
use yggdrasil_server::recordings::{
    RecordingPaths, audio_file, check_present, expand_on_demand_steps, move_room_recording,
    purge_spools, purge_tenant, settled_size, store_call_recordings, tenant_audio_file,
};
use yggdrasil_telephony::TELEPHONY_MIGRATIONS;
use yggdrasil_telephony::cdr::record::{Direction, OutcomeKind};
use yggdrasil_telephony::recording::{
    RecordingMeta, RecordingOrigin, RecordingQuery, get_recording, insert_recording,
    list_recordings, recording_step,
};
use yggdrasil_telephony::settings::{get_settings, update_settings};

const DAY_MS: i64 = 86_400_000;

/// WAV mono 8 kHz 16 bit di `seconds` secondi di silenzio.
fn wav(seconds: u32) -> Vec<u8> {
    let data = seconds * 16_000;
    let mut bytes = Vec::new();
    bytes.extend_from_slice(b"RIFF");
    bytes.extend_from_slice(&(36 + data).to_le_bytes());
    bytes.extend_from_slice(b"WAVEfmt ");
    bytes.extend_from_slice(&16u32.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes());
    bytes.extend_from_slice(&8000u32.to_le_bytes());
    bytes.extend_from_slice(&16_000u32.to_le_bytes());
    bytes.extend_from_slice(&2u16.to_le_bytes());
    bytes.extend_from_slice(&16u16.to_le_bytes());
    bytes.extend_from_slice(b"data");
    bytes.extend_from_slice(&data.to_le_bytes());
    bytes.extend(std::iter::repeat_n(0u8, data as usize));
    bytes
}

fn write(path: &Path, bytes: &[u8]) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, bytes).unwrap();
}

async fn tenant(mongo: &common::TestMongo, slug: &str) -> mongodb::Database {
    let db = mongo.ctx.tenant(&TenantSlug::parse(slug).unwrap());
    apply_pending(&db, &TELEPHONY_MIGRATIONS).await.unwrap();
    db
}

fn meta(id: &str, file: &str, ended_ms: i64) -> RecordingMeta {
    RecordingMeta {
        id: id.to_string(),
        linkedid: format!("call-{id}"),
        origin: RecordingOrigin::Queue {
            id: "600".to_string(),
            name: "Vendite".to_string(),
        },
        file: file.to_string(),
        started_at: DateTime::from_millis(ended_ms - 60_000),
        ended_at: DateTime::from_millis(ended_ms),
        duration_s: 60,
        size_bytes: 10,
        caller: "+393331112222".to_string(),
        called: "201".to_string(),
        extensions: vec!["201".to_string()],
        search_numbers: vec![],
        missing: false,
    }
}

fn paths(root: &Path) -> RecordingPaths {
    RecordingPaths {
        root: root.join("recordings"),
        monitor: root.join("spool/monitor"),
        room_spool: root.join("spool/recording"),
    }
}

/// Chiamata conclusa con un solo canale di `acme`, per ottenere il record.
async fn record_of(
    ctx: &MongoContext,
    recordings: Vec<RawRecording>,
) -> yggdrasil_telephony::cdr::record::CdrRecord {
    use yggdrasil_server::cdr::collector::ChannelInfo;
    let call = CompletedCall {
        linkedid: "1793347200.40".to_string(),
        channels: vec![ChannelInfo {
            id: "1793347200.40".to_string(),
            name: "PJSIP/acme-201-00000040".to_string(),
            endpoint: "acme-201".to_string(),
            context: "tenant-acme".to_string(),
            exten: "600".to_string(),
            caller_number: "+393331234567".to_string(),
            caller_name: String::new(),
            connected_number: String::new(),
            connected_name: String::new(),
        }],
        started_ms: 1_793_347_200_000,
        answered_ms: None,
        ended_ms: 1_793_347_230_000,
        direction: Direction::Internal,
        caller_number: "+393331234567".to_string(),
        caller_name: String::new(),
        callee_number: "201".to_string(),
        callee_name: String::new(),
        outcome: OutcomeKind::Answered,
        answered_by: None,
        incomplete: false,
        steps: Vec::new(),
        recordings,
    };
    let (_, record) = to_record(ctx, &["acme".to_string()], call).await.unwrap();
    record
}

async fn register_acme(mongo: &common::TestMongo) {
    use yggdrasil_db::{TenantDocument, TenantStatus};
    mongo
        .ctx
        .control()
        .collection::<TenantDocument>("tenants")
        .insert_one(TenantDocument {
            slug: "acme".to_string(),
            display_name: "Acme".to_string(),
            status: TenantStatus::Active,
            created_at: DateTime::now(),
        })
        .await
        .unwrap();
}

#[tokio::test]
async fn collector_writes_metadata_for_each_segment() {
    let mongo = common::start().await;
    register_acme(&mongo).await;
    let db = tenant(&mongo, "acme").await;
    let dir = tempfile::tempdir().unwrap();
    let paths = paths(dir.path());
    // Regola: il file nasce già in `recordings/acme/...`.
    let rule = paths.root.join("acme/2026/10/30/call-1-r.wav");
    write(&rule, &wav(3));
    // Tasto: due tratti in `spool/monitor`, più uno di un'altra chiamata.
    write(
        &paths.monitor.join("1793347200.40-1793347205-od.wav"),
        &wav(2),
    );
    write(
        &paths.monitor.join("1793347200.40-1793347220-od.wav"),
        &wav(4),
    );
    write(&paths.monitor.join("9999.1-1793347220-od.wav"), &wav(1));
    // Il tratto non ultimo finisce quando il file smette di cambiare.
    fs::File::options()
        .write(true)
        .open(paths.monitor.join("1793347200.40-1793347205-od.wav"))
        .unwrap()
        .set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_793_347_210))
        .unwrap();
    let raws = vec![
        RawRecording {
            origin: "inbound_route".to_string(),
            subject: "principale".to_string(),
            file: Some(rule.display().to_string()),
            start_s: Some(1_793_347_200),
            linkedid: None,
            last: None,
            end_s: 1_793_347_203,
        },
        RawRecording {
            origin: "on_demand".to_string(),
            subject: "201".to_string(),
            file: None,
            start_s: None,
            linkedid: Some("1793347200.40".to_string()),
            last: Some(
                paths
                    .monitor
                    .join("1793347200.40-1793347220-od.wav")
                    .display()
                    .to_string(),
            ),
            end_s: 1_793_347_224,
        },
    ];
    let record = record_of(&mongo.ctx, raws.clone()).await;
    let stored = store_call_recordings(&db, "acme", &paths, &record, &raws).await;
    assert_eq!(stored, 3);
    // Una seconda segnalazione degli stessi tratti non duplica nulla.
    assert_eq!(
        store_call_recordings(&db, "acme", &paths, &record, &raws).await,
        0
    );
    let all = list_recordings(&db, &RecordingQuery::default(), 0)
        .await
        .unwrap();
    assert_eq!(all.len(), 3);
    for stored in &all {
        assert_eq!(stored.linkedid, "1793347200.40");
        assert!(stored.file.starts_with("acme/"), "{}", stored.file);
        assert!(paths.root.join(&stored.file).is_file());
        assert!(!stored.missing);
        assert_eq!(stored.called, "201");
    }
    let by_origin = |kind: &str| {
        all.iter()
            .filter(|m| m.origin.kind().as_storage_str() == kind)
            .collect::<Vec<_>>()
    };
    let rule_meta = by_origin("inbound_route");
    assert_eq!(rule_meta.len(), 1);
    assert_eq!(rule_meta[0].file, "acme/2026/10/30/call-1-r.wav");
    assert_eq!(rule_meta[0].duration_s, 3);
    assert_eq!(rule_meta[0].size_bytes, 44 + 3 * 16_000);
    let keys = by_origin("on_demand");
    assert_eq!(keys.len(), 2);
    let mut durations: Vec<u32> = keys.iter().map(|m| m.duration_s).collect();
    durations.sort_unstable();
    assert_eq!(durations, [2, 4]);
    // Spostati con la data UTC della fine; di spool rimane solo l'altra chiamata.
    assert!(keys.iter().all(|m| m.file.starts_with("acme/2026/10/")));
    let left: Vec<_> = fs::read_dir(&paths.monitor)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().into_string().unwrap())
        .collect();
    assert_eq!(left, ["9999.1-1793347220-od.wav"]);
}

/// Spec §7: un passo `recording` per tratto. Il marcatore del tasto arriva
/// una volta per chiamata; i tratti si trovano in `spool/monitor` (prova
/// della sezione 16l: due tratti davano un solo passo).
#[test]
fn on_demand_step_is_one_per_segment() {
    let dir = tempfile::tempdir().unwrap();
    let paths = paths(dir.path());
    let call_start_ms = 1_793_347_200_000;
    for name in [
        "1793347200.40-1793347205-od.wav",
        "1793347200.40-1793347220-od.wav",
        "9999.1-1793347220-od.wav",
    ] {
        write(&paths.monitor.join(name), &wav(1));
    }
    let raw = |subject: &str| RawRecording {
        origin: "on_demand".to_string(),
        subject: subject.to_string(),
        file: None,
        start_s: None,
        linkedid: Some("1793347200.40".to_string()),
        last: None,
        end_s: 1_793_347_224,
    };
    let key = |extension: &str| {
        recording_step(
            24_000,
            &RecordingOrigin::OnDemand {
                extension: extension.to_string(),
            },
        )
    };
    let mut ring = key("201");
    ring.kind = "ring".to_string();
    ring.offset_ms = 1_000;
    // Due marcatori (X del chiamante, x del chiamato): i tratti vanno al
    // primo, come in `store_call_recordings`; il secondo resta senza tratti
    // e il suo passo sparisce.
    let mut steps = vec![ring.clone(), key("201"), key("202")];
    expand_on_demand_steps(
        &mut steps,
        call_start_ms,
        &paths.monitor,
        &[raw("201"), raw("202")],
    );
    let got: Vec<(i64, &str, &str)> = steps
        .iter()
        .map(|s| (s.offset_ms, s.kind.as_str(), s.subject.as_str()))
        .collect();
    assert_eq!(
        got,
        [
            (1_000, "ring", "201"),
            (5_000, "recording", "201"),
            (20_000, "recording", "201"),
        ]
    );
    assert!(
        steps[1..]
            .iter()
            .all(|s| s.detail.as_deref() == Some("tasto"))
    );
    // Un solo tratto: un passo, all'inizio del tratto.
    let mut single = vec![key("203")];
    let one = RawRecording {
        linkedid: Some("9999.1".to_string()),
        ..raw("203")
    };
    expand_on_demand_steps(&mut single, call_start_ms, &paths.monitor, &[one]);
    assert_eq!(single.len(), 1);
    assert_eq!(single[0].offset_ms, 20_000);
}

/// Il tasto acceso (`X`) ma nessun tratto: il `*1` ha dato il bip d'errore
/// perché una regola registrava (sezione 16l, membro di coda con regola).
/// L'hangup handler del tasto scrive comunque il marcatore: nessun passo.
#[test]
fn on_demand_step_without_segments_is_dropped() {
    let dir = tempfile::tempdir().unwrap();
    let paths = paths(dir.path());
    fs::create_dir_all(&paths.monitor).unwrap();
    let rule = recording_step(
        3_000,
        &RecordingOrigin::Extension {
            number: "145".to_string(),
        },
    );
    let key = recording_step(
        9_000,
        &RecordingOrigin::OnDemand {
            extension: "143".to_string(),
        },
    );
    let mut steps = vec![key, rule.clone()];
    expand_on_demand_steps(
        &mut steps,
        1_793_347_200_000,
        &paths.monitor,
        &[RawRecording {
            origin: "on_demand".to_string(),
            subject: "143".to_string(),
            file: None,
            start_s: None,
            linkedid: Some("1793347200.40".to_string()),
            last: None,
            end_s: 1_793_347_209,
        }],
    );
    assert_eq!(steps, [rule]);
}

/// Il record di una chiamata può arrivare prima che `MixMonitor` abbia
/// finito di scrivere il file (sezione 16l: metadati di 10,24 s per un file
/// più lungo). La dimensione si legge quando il file smette di crescere.
#[tokio::test]
async fn size_is_read_when_the_file_stops_growing() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("crescente.wav");
    write(&path, &wav(1));
    let writer_path = path.clone();
    let writer = std::thread::spawn(move || {
        for _ in 0..8 {
            std::thread::sleep(std::time::Duration::from_millis(100));
            let mut file = fs::File::options().append(true).open(&writer_path).unwrap();
            std::io::Write::write_all(&mut file, &[0u8; 1600]).unwrap();
        }
    });
    let size = settled_size(&path).await;
    writer.join().unwrap();
    assert_eq!(size, Some(fs::metadata(&path).unwrap().len()));
    assert_eq!(size, Some(44 + 16_000 + 8 * 1600));
    assert_eq!(settled_size(&dir.path().join("assente.wav")).await, None);
}

/// Modifica del file a `ago` fa.
fn modified_ago(path: &Path, ago: std::time::Duration) {
    fs::File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(std::time::SystemTime::now() - ago)
        .unwrap();
}

/// I-1 (revisione finale): un file chiuso (non modificato da più di un
/// secondo) si misura subito, senza il passo di 300 ms.
#[tokio::test]
async fn closed_file_size_is_read_at_once() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("chiuso.wav");
    write(&path, &wav(1));
    modified_ago(&path, std::time::Duration::from_secs(10));
    let started = std::time::Instant::now();
    assert_eq!(settled_size(&path).await, Some(44 + 16_000));
    assert!(
        started.elapsed() < std::time::Duration::from_millis(300),
        "{:?}",
        started.elapsed()
    );
}

/// I-1 (revisione finale): i tratti di una chiamata aspettano i loro file in
/// parallelo. Otto file appena scritti (ognuno aspetta almeno 300 ms) non
/// sommano 8 × 300 ms.
#[tokio::test]
async fn segments_wait_for_their_files_in_parallel() {
    let mongo = common::start().await;
    register_acme(&mongo).await;
    let db = tenant(&mongo, "acme").await;
    let dir = tempfile::tempdir().unwrap();
    let paths = paths(dir.path());
    let raws: Vec<RawRecording> = (0..8)
        .map(|n| {
            let file = paths.root.join(format!("acme/2026/10/30/call-{n}-r.wav"));
            write(&file, &wav(1));
            RawRecording {
                origin: "inbound_route".to_string(),
                subject: "principale".to_string(),
                file: Some(file.display().to_string()),
                start_s: Some(1_793_347_200),
                linkedid: None,
                last: None,
                end_s: 1_793_347_201,
            }
        })
        .collect();
    let record = record_of(&mongo.ctx, raws.clone()).await;
    let started = std::time::Instant::now();
    let stored = store_call_recordings(&db, "acme", &paths, &record, &raws).await;
    let elapsed = started.elapsed();
    assert_eq!(stored, 8);
    assert!(
        elapsed < std::time::Duration::from_millis(8 * 300),
        "i tratti si sono aspettati in serie: {elapsed:?}"
    );
}

/// I-2 (revisione finale): i file rimasti negli spool (tasto e sale) più
/// vecchi di un giorno si cancellano; quelli recenti, forse ancora in
/// registrazione, restano. Nessun symlink seguito.
#[test]
fn spool_leftovers_older_than_a_day_are_deleted() {
    let dir = tempfile::tempdir().unwrap();
    let paths = paths(dir.path());
    let day = std::time::Duration::from_secs(86_400);
    let old_od = paths.monitor.join("1793347200.40-1793347205-od.wav");
    let new_od = paths.monitor.join("1793347300.41-1793347305-od.wav");
    let old_room = paths.room_spool.join("acme/2026/10/30/conf-800-1.wav");
    let new_room = paths.room_spool.join("acme/2026/11/30/conf-800-2.wav");
    for path in [&old_od, &new_od, &old_room, &new_room] {
        write(path, &wav(1));
    }
    modified_ago(&old_od, day * 2);
    modified_ago(&old_room, day + std::time::Duration::from_secs(60));
    modified_ago(&new_od, std::time::Duration::from_secs(3600));
    // Un file vecchio fuori dagli spool, raggiungibile con un symlink.
    let outside = dir.path().join("fuori/vecchio.wav");
    write(&outside, &wav(1));
    modified_ago(&outside, day * 3);
    symlink(
        dir.path().join("fuori"),
        paths.room_spool.join("collegamento"),
    )
    .unwrap();

    let report = purge_spools(&paths, DateTime::now());
    assert_eq!(report.spool, 2);
    assert_eq!(report.deleted + report.missing + report.orphans, 0);
    assert!(!old_od.exists());
    assert!(!old_room.exists());
    assert!(new_od.exists());
    assert!(new_room.exists());
    assert!(outside.exists());
    // Un secondo giro non trova altro.
    assert_eq!(purge_spools(&paths, DateTime::now()).spool, 0);
}

#[tokio::test]
async fn on_demand_never_overwrites_an_existing_file() {
    let mongo = common::start().await;
    register_acme(&mongo).await;
    let db = tenant(&mongo, "acme").await;
    let dir = tempfile::tempdir().unwrap();
    let paths = paths(dir.path());
    let name = "1793347200.40-1793347205-od.wav";
    write(&paths.monitor.join(name), &wav(2));
    // La destinazione (data della fine, 2026-10-30) esiste già.
    let taken = paths.root.join("acme/2026/10/30").join(name);
    write(&taken, b"vecchio");
    let raws = vec![RawRecording {
        origin: "on_demand".to_string(),
        subject: "201".to_string(),
        file: None,
        start_s: None,
        linkedid: Some("1793347200.40".to_string()),
        last: Some(name.to_string()),
        end_s: 1_793_347_210,
    }];
    let record = record_of(&mongo.ctx, raws.clone()).await;
    assert_eq!(
        store_call_recordings(&db, "acme", &paths, &record, &raws).await,
        1
    );
    assert_eq!(fs::read(&taken).unwrap(), b"vecchio");
    let all = list_recordings(&db, &RecordingQuery::default(), 0)
        .await
        .unwrap();
    assert_eq!(
        all[0].file,
        "acme/2026/10/30/1793347200.40-1793347205-od-2.wav"
    );
}

#[test]
fn room_recording_moves_into_the_tenant_folder() {
    let dir = tempfile::tempdir().unwrap();
    let paths = paths(dir.path());
    write(
        &paths.room_spool.join("acme/2026/11/30/conf-1-5.wav"),
        &wav(1),
    );
    let file = move_room_recording(
        &paths,
        "acme",
        "acme/2026/11/30/conf-1-5.wav",
        DateTime::from_millis(1_793_347_200_000),
    )
    .unwrap();
    assert_eq!(file, "acme/2026/10/30/conf-1-5.wav");
    assert!(paths.root.join(&file).is_file());
    assert!(move_room_recording(&paths, "acme", "../x.wav", DateTime::now()).is_err());
}

#[tokio::test]
async fn purge_deletes_file_and_metadata_after_retention() {
    let mongo = common::start().await;
    let db = tenant(&mongo, "acme").await;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("recordings");
    let now = DateTime::now().timestamp_millis();
    let old = "acme/2026/01/01/old.wav";
    let recent = "acme/2026/01/02/recent.wav";
    write(&root.join(old), b"x");
    write(&root.join(recent), b"x");
    insert_recording(&db, &meta("a", old, now - 40 * DAY_MS))
        .await
        .unwrap();
    insert_recording(&db, &meta("b", recent, now - 10 * DAY_MS))
        .await
        .unwrap();
    let report = purge_tenant(&db, &root, DateTime::from_millis(now))
        .await
        .unwrap();
    assert_eq!((report.deleted, report.missing), (1, 0));
    assert!(!root.join(old).exists());
    assert!(root.join(recent).exists());
    assert!(get_recording(&db, "a").await.unwrap().is_none());
    assert!(get_recording(&db, "b").await.unwrap().is_some());
    // Cartelle vuote tolte, quella del tenant resta.
    assert!(!root.join("acme/2026/01/01").exists());
    assert!(root.join("acme").exists());
}

#[tokio::test]
async fn reduced_retention_deletes_on_next_run() {
    let mongo = common::start().await;
    let db = tenant(&mongo, "acme").await;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("recordings");
    let now = DateTime::now().timestamp_millis();
    let mut settings = get_settings(&db).await.unwrap();
    settings.recording_retention_days = 90;
    update_settings(&db, &settings).await.unwrap();
    for n in 0..5 {
        let file = format!("acme/2026/01/01/f{n}.wav");
        write(&root.join(&file), b"x");
        insert_recording(&db, &meta(&format!("m{n}"), &file, now - 20 * DAY_MS))
            .await
            .unwrap();
    }
    let first = purge_tenant(&db, &root, DateTime::from_millis(now))
        .await
        .unwrap();
    assert_eq!((first.deleted, first.missing), (0, 0));
    settings.recording_retention_days = 7;
    update_settings(&db, &settings).await.unwrap();
    let second = purge_tenant(&db, &root, DateTime::from_millis(now))
        .await
        .unwrap();
    assert_eq!(second.deleted, 5);
    let left = list_recordings(&db, &RecordingQuery::default(), 0)
        .await
        .unwrap();
    assert!(left.is_empty());
    // Nessun file orfano.
    let mut files = 0;
    let mut stack = vec![root.clone()];
    while let Some(dir) = stack.pop() {
        for entry in fs::read_dir(&dir).unwrap().flatten() {
            if entry.path().is_dir() {
                stack.push(entry.path());
            } else {
                files += 1;
            }
        }
    }
    assert_eq!(files, 0);
}

#[tokio::test]
async fn missing_file_is_marked_not_an_error() {
    let mongo = common::start().await;
    let db = tenant(&mongo, "acme").await;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("recordings");
    let now = DateTime::now().timestamp_millis();
    // Non scaduta, file sparito: la lettura la segna «mancante».
    let gone = meta("g", "acme/2026/01/01/gone.wav", now - DAY_MS);
    insert_recording(&db, &gone).await.unwrap();
    assert!(!check_present(&db, &root, "acme", &gone).await.unwrap());
    assert!(get_recording(&db, "g").await.unwrap().unwrap().missing);
    // Scaduta, file sparito: la pulizia prosegue e toglie i metadati.
    let old = meta("o", "acme/2026/01/01/old.wav", now - 40 * DAY_MS);
    insert_recording(&db, &old).await.unwrap();
    write(&root.join("acme/2026/01/01/other.wav"), b"x");
    insert_recording(
        &db,
        &meta("p", "acme/2026/01/01/other.wav", now - 41 * DAY_MS),
    )
    .await
    .unwrap();
    let report = purge_tenant(&db, &root, DateTime::from_millis(now))
        .await
        .unwrap();
    assert_eq!((report.deleted, report.missing), (1, 1));
    assert!(get_recording(&db, "o").await.unwrap().is_none());
    assert!(get_recording(&db, "p").await.unwrap().is_none());
    assert!(get_recording(&db, "g").await.unwrap().is_some());
}

#[test]
fn audio_file_rejects_paths_outside_the_tenant() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("recordings");
    write(&root.join("acme/2026/01/01/a.wav"), b"x");
    write(&root.join("beta/2026/01/01/b.wav"), b"x");
    write(&dir.path().join("fuori.wav"), b"x");
    symlink(dir.path().join("fuori.wav"), root.join("acme/link.wav")).unwrap();
    symlink(root.join("beta"), root.join("acme/dir")).unwrap();
    let at = |file: &str| audio_file(&root, &meta("x", file, 0));
    assert_eq!(
        at("acme/2026/01/01/a.wav"),
        Some(root.join("acme/2026/01/01/a.wav"))
    );
    // Un file che non c'è non è un errore: lo dice chi lo apre.
    assert!(at("acme/2026/01/01/manca.wav").is_some());
    for bad in [
        "../fuori.wav",
        "acme/../beta/2026/01/01/b.wav",
        "acme/../../fuori.wav",
        "/etc/passwd",
        &format!("{}/fuori.wav", dir.path().display()),
        "acme",
        "",
        "acme/link.wav",
        "acme/dir/2026/01/01/b.wav",
    ] {
        assert_eq!(at(bad), None, "{bad}");
    }
    // Anche con il tenant dato (symlink verso fuori radice o verso un altro).
    for bad in ["acme/link.wav", "acme/dir/2026/01/01/b.wav"] {
        assert_eq!(tenant_audio_file(&root, "acme", bad), None, "{bad}");
    }
    // Il tenant lo decide chi chiama: i metadati di un altro non passano.
    assert!(tenant_audio_file(&root, "acme", "beta/2026/01/01/b.wav").is_none());
}

#[tokio::test]
async fn purge_never_touches_another_tenant() {
    let mongo = common::start().await;
    let acme = tenant(&mongo, "acme").await;
    let beta = tenant(&mongo, "beta").await;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("recordings");
    let now = DateTime::now().timestamp_millis();
    write(&root.join("acme/2026/01/01/a.wav"), b"x");
    write(&root.join("beta/2026/01/01/b.wav"), b"x");
    insert_recording(
        &acme,
        &meta("a", "acme/2026/01/01/a.wav", now - 40 * DAY_MS),
    )
    .await
    .unwrap();
    insert_recording(
        &beta,
        &meta("b", "beta/2026/01/01/b.wav", now - 40 * DAY_MS),
    )
    .await
    .unwrap();
    // Metadati di acme che puntano a un file di beta: non si cancella.
    insert_recording(
        &acme,
        &meta("evil", "beta/2026/01/01/b.wav", now - 40 * DAY_MS),
    )
    .await
    .unwrap();
    let report = purge_tenant(&acme, &root, DateTime::from_millis(now))
        .await
        .unwrap();
    assert_eq!(report.deleted, 1);
    assert!(root.join("beta/2026/01/01/b.wav").exists());
    assert!(get_recording(&beta, "b").await.unwrap().is_some());
    let _ = doc! {};
}

#[tokio::test]
async fn orphan_files_older_than_retention_are_deleted() {
    let mongo = common::start().await;
    let acme = tenant(&mongo, "acme").await;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("recordings");
    let now = DateTime::now();
    let old_time = std::time::SystemTime::now() - std::time::Duration::from_secs(40 * 86_400);
    let age = |path: &Path, time: std::time::SystemTime| {
        fs::File::options()
            .write(true)
            .open(path)
            .unwrap()
            .set_modified(time)
            .unwrap();
    };
    let files = [
        "acme/2026/01/01/orfano-vecchio.wav",
        "acme/2026/01/01/orfano-recente.wav",
        "acme/2026/01/01/con-metadati.wav",
        "beta/2026/01/01/altro-tenant.wav",
    ];
    for file in files {
        write(&root.join(file), b"x");
        age(&root.join(file), old_time);
    }
    age(&root.join(files[1]), std::time::SystemTime::now());
    // Con metadati ma non ancora scaduti: non è orfano.
    insert_recording(&acme, &meta("k", files[2], now.timestamp_millis() - DAY_MS))
        .await
        .unwrap();
    let report = purge_tenant(&acme, &root, now).await.unwrap();
    assert_eq!(report.orphans, 1);
    assert!(!root.join(files[0]).exists());
    assert!(root.join(files[1]).exists());
    assert!(root.join(files[2]).exists());
    assert!(root.join(files[3]).exists());
}

#[tokio::test]
async fn rule_file_is_accepted_through_a_symlinked_root() {
    let mongo = common::start().await;
    register_acme(&mongo).await;
    let db = tenant(&mongo, "acme").await;
    let dir = tempfile::tempdir().unwrap();
    let real = dir.path().join("reale");
    fs::create_dir_all(&real).unwrap();
    // La radice configurata passa da un symlink e da un `..`.
    symlink(&real, dir.path().join("link")).unwrap();
    let mut paths = paths(dir.path());
    paths.root = dir.path().join("link/../link");
    let file = real.join("acme/2026/10/30/call-1-r.wav");
    write(&file, &wav(2));
    let raws = vec![RawRecording {
        origin: "extension".to_string(),
        subject: "201".to_string(),
        file: Some(file.display().to_string()),
        start_s: Some(1_793_347_200),
        linkedid: None,
        last: None,
        end_s: 1_793_347_202,
    }];
    let record = record_of(&mongo.ctx, raws.clone()).await;
    assert_eq!(
        store_call_recordings(&db, "acme", &paths, &record, &raws).await,
        1
    );
    let all = list_recordings(&db, &RecordingQuery::default(), 0)
        .await
        .unwrap();
    assert_eq!(all[0].file, "acme/2026/10/30/call-1-r.wav");
}
