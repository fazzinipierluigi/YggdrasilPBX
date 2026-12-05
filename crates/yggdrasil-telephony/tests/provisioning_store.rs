//! Archivio dei telefoni e delle impostazioni del provisioning (Fase 3,
//! pezzo 1, Task 3).

mod common;

use futures::TryStreamExt;
use mongodb::bson::{DateTime, Document, doc};
use mongodb::{Database, IndexModel};
use yggdrasil_db::{TenantSlug, apply_pending, rollback_to};
use yggdrasil_telephony::TELEPHONY_MIGRATIONS;
use yggdrasil_telephony::TelephonyError;
use yggdrasil_telephony::extension::{create_extension, delete_extension, set_extension_options};
use yggdrasil_telephony::provisioning::{
    FetchScheme, FetchWrite, LastFetch, Mac, PHONES_COLLECTION, PLATFORM_DOC_ID,
    PROVISIONING_COLLECTION, PhoneInput, PlatformProvisioning, ProvLanguage, SETTINGS_ID,
    SettingsInput, Transport, UNKNOWN_COLLECTION, Vendor, create_phone, delete_phone,
    delete_unknown, find_phone, full_message, list_phones, list_unknown, load_platform,
    load_settings, note_unknown, peek_settings, phones_of_extension, record_fetch, record_refused,
    rotate_token, save_platform, save_settings, update_phone,
};
use yggdrasil_telephony::references::Ref;

const DAY_MS: i64 = 86_400_000;

async fn tenant(mongo: &common::TestMongo) -> Database {
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());
    apply_pending(&db, &TELEPHONY_MIGRATIONS).await.unwrap();
    db
}

fn input(mac: &str, extension: Option<&str>) -> PhoneInput {
    PhoneInput {
        mac: mac.to_string(),
        vendor: Vendor::Yealink,
        model: "T54W".to_string(),
        extension: extension.map(str::to_string),
        transport: Transport::Udp,
        label: Some("  Reception  ".to_string()),
        extra_lines: None,
        expansion_modules: None,
        overrides: None,
    }
}

fn mac(text: &str) -> Mac {
    Mac::parse(text).unwrap()
}

fn fetch(at: DateTime, ip: &str, file: &str) -> LastFetch {
    LastFetch {
        at,
        ip: ip.to_string(),
        file: file.to_string(),
        user_agent: "Yealink SIP-T54W 96.86.0.100".to_string(),
        scheme: FetchScheme::Https,
    }
}

async fn indexes(db: &Database, name: &str) -> Vec<IndexModel> {
    db.collection::<Document>(name)
        .list_indexes()
        .await
        .unwrap()
        .try_collect()
        .await
        .unwrap_or_default()
}

#[tokio::test]
async fn create_list_update_delete_phone() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    create_extension(&db, "101", "Mario", "acme").await.unwrap();
    create_extension(&db, "102", "Anna", "acme").await.unwrap();

    let phone = create_phone(&db, &input("80:5E:C0:AA:16:01", Some("101")))
        .await
        .unwrap();
    assert_eq!(phone.mac.as_str(), "805ec0aa1601");
    assert_eq!(phone.label.as_deref(), Some("Reception"));
    assert!(phone.last_fetch.is_none());
    let mut no_extension = input("805ec0aa1600", None);
    no_extension.label = Some("   ".to_string());
    let other = create_phone(&db, &no_extension).await.unwrap();
    assert_eq!(other.label, None);

    let all = list_phones(&db).await.unwrap();
    let macs: Vec<&str> = all.iter().map(|p| p.mac.as_str()).collect();
    assert_eq!(macs, ["805ec0aa1600", "805ec0aa1601"]);
    assert_eq!(phones_of_extension(&db, "101").await.unwrap().len(), 1);

    let mut changed = input("805ec0aa1601", Some("102"));
    changed.model = "T46U".to_string();
    changed.transport = Transport::Tcp;
    changed.label = None;
    let updated = update_phone(&db, &mac("805ec0aa1601"), &changed)
        .await
        .unwrap();
    assert_eq!(updated.extension.as_deref(), Some("102"));
    assert_eq!(updated.model, "T46U");
    assert_eq!(updated.transport, Transport::Tcp);
    assert_eq!(updated.created_at, phone.created_at);
    let found = find_phone(&db, &mac("805ec0aa1601"))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(found.extension.as_deref(), Some("102"));
    assert!(phones_of_extension(&db, "101").await.unwrap().is_empty());

    assert!(delete_phone(&db, &mac("805ec0aa1601")).await.unwrap());
    assert!(!delete_phone(&db, &mac("805ec0aa1601")).await.unwrap());
    assert!(
        find_phone(&db, &mac("805ec0aa1601"))
            .await
            .unwrap()
            .is_none()
    );
    let missing = update_phone(&db, &mac("805ec0aa1601"), &changed).await;
    assert!(
        matches!(missing, Err(TelephonyError::NotFound(_))),
        "{missing:?}"
    );
}

#[tokio::test]
async fn duplicate_mac_is_conflict() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    create_phone(&db, &input("805ec0aa1601", None))
        .await
        .unwrap();
    let error = create_phone(&db, &input("80-5E-C0-AA-16-01", None))
        .await
        .unwrap_err();
    match error {
        TelephonyError::Conflict(text) => {
            assert_eq!(text, "Il telefono 80:5e:c0:aa:16:01 è già nell'inventario")
        }
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn phone_for_missing_extension_is_not_found() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    let error = create_phone(&db, &input("805ec0aa1601", Some("999")))
        .await
        .unwrap_err();
    assert!(matches!(error, TelephonyError::NotFound(_)), "{error:?}");
    assert!(list_phones(&db).await.unwrap().is_empty());
}

#[tokio::test]
async fn extension_full_is_conflict_with_the_message() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    create_extension(&db, "101", "Mario", "acme").await.unwrap();
    create_phone(&db, &input("805ec0aa1601", Some("101")))
        .await
        .unwrap();
    let error = create_phone(&db, &input("805ec0aa1602", Some("101")))
        .await
        .unwrap_err();
    match error {
        TelephonyError::ExtensionFull(text) => assert_eq!(
            text,
            "L'interno 101 ha già 1 telefono su 1: aumenta “Telefoni registrabili” nella pagina dell'interno"
        ),
        other => panic!("{other:?}"),
    }
    // Lo stesso telefono riscritto sullo stesso interno non conta due volte.
    update_phone(
        &db,
        &mac("805ec0aa1601"),
        &input("805ec0aa1601", Some("101")),
    )
    .await
    .unwrap();
    // Un altro telefono spostato sull'interno pieno no.
    create_phone(&db, &input("805ec0aa1602", None))
        .await
        .unwrap();
    let error = update_phone(
        &db,
        &mac("805ec0aa1602"),
        &input("805ec0aa1602", Some("101")),
    )
    .await
    .unwrap_err();
    assert!(
        matches!(error, TelephonyError::ExtensionFull(_)),
        "{error:?}"
    );
}

#[tokio::test]
async fn lowering_max_devices_below_phones_is_refused() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    create_extension(&db, "101", "Mario", "acme").await.unwrap();
    assert!(
        set_extension_options(&db, "101", None, 2, None, false)
            .await
            .unwrap()
    );
    for m in ["805ec0aa1601", "805ec0aa1602"] {
        create_phone(&db, &input(m, Some("101"))).await.unwrap();
    }
    let error = set_extension_options(&db, "101", None, 1, None, false)
        .await
        .unwrap_err();
    match error {
        TelephonyError::ExtensionFull(text) => assert_eq!(text, full_message("101", 2, 1)),
        other => panic!("{other:?}"),
    }
    // Pari al numero di telefoni va bene.
    assert!(
        set_extension_options(&db, "101", None, 2, None, false)
            .await
            .unwrap()
    );
}

#[tokio::test]
async fn extension_with_phones_cannot_be_deleted() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    create_extension(&db, "101", "Mario", "acme").await.unwrap();
    create_phone(&db, &input("805ec0aa1601", Some("101")))
        .await
        .unwrap();
    assert_eq!(
        Ref::Phone("80:5e:c0:aa:16:01".to_string()).to_string(),
        "phone 80:5e:c0:aa:16:01"
    );
    let error = delete_extension(&db, "101").await.unwrap_err();
    match error {
        TelephonyError::InUse(users) => assert_eq!(users, ["phone 80:5e:c0:aa:16:01"]),
        other => panic!("{other:?}"),
    }
    delete_phone(&db, &mac("805ec0aa1601")).await.unwrap();
    assert!(delete_extension(&db, "101").await.unwrap());
}

#[tokio::test]
async fn update_cannot_change_mac() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    create_phone(&db, &input("805ec0aa1601", None))
        .await
        .unwrap();
    let error = update_phone(&db, &mac("805ec0aa1601"), &input("805ec0aa1602", None))
        .await
        .unwrap_err();
    match error {
        TelephonyError::InvalidValue(text) => assert_eq!(text, "il MAC non si cambia"),
        other => panic!("{other:?}"),
    }
    // Lo stesso MAC scritto in un'altra forma è lo stesso MAC.
    update_phone(&db, &mac("805ec0aa1601"), &input("80:5E:C0:AA:16:01", None))
        .await
        .unwrap();
}

#[tokio::test]
async fn record_fetch_writes_at_most_once_a_minute_unless_ip_or_file_change() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    create_phone(&db, &input("805ec0aa1601", None))
        .await
        .unwrap();
    let m = mac("805ec0aa1601");
    let t0 = DateTime::now().timestamp_millis();
    let first = record_fetch(
        &db,
        &m,
        &fetch(DateTime::from_millis(t0), "10.0.0.5", "805ec0aa1601.cfg"),
    )
    .await
    .unwrap();
    assert_eq!(first, FetchWrite::Written { previous_ip: None });
    let same = record_fetch(
        &db,
        &m,
        &fetch(
            DateTime::from_millis(t0 + 10_000),
            "10.0.0.5",
            "805ec0aa1601.cfg",
        ),
    )
    .await
    .unwrap();
    assert_eq!(same, FetchWrite::Skipped);
    let moved = record_fetch(
        &db,
        &m,
        &fetch(
            DateTime::from_millis(t0 + 20_000),
            "10.0.0.6",
            "805ec0aa1601.cfg",
        ),
    )
    .await
    .unwrap();
    assert_eq!(
        moved,
        FetchWrite::Written {
            previous_ip: Some("10.0.0.5".to_string())
        }
    );
    // Altro file nello stesso minuto: scrive.
    let other_file = record_fetch(
        &db,
        &m,
        &fetch(
            DateTime::from_millis(t0 + 30_000),
            "10.0.0.6",
            "y000000000123.cfg",
        ),
    )
    .await
    .unwrap();
    assert!(matches!(other_file, FetchWrite::Written { .. }));
    // Dopo un minuto: scrive.
    let later = record_fetch(
        &db,
        &m,
        &fetch(
            DateTime::from_millis(t0 + 95_000),
            "10.0.0.6",
            "y000000000123.cfg",
        ),
    )
    .await
    .unwrap();
    assert!(matches!(later, FetchWrite::Written { .. }));
    let phone = find_phone(&db, &m).await.unwrap().unwrap();
    let last = phone.last_fetch.unwrap();
    assert_eq!(last.at.timestamp_millis(), t0 + 95_000);
    assert_eq!(last.file, "y000000000123.cfg");

    // Telefono inesistente: niente da scrivere.
    let ghost = record_fetch(
        &db,
        &mac("000000000000"),
        &fetch(DateTime::now(), "10.0.0.5", "x.cfg"),
    )
    .await
    .unwrap();
    assert_eq!(ghost, FetchWrite::Skipped);

    record_refused(&db, &m, "203.0.113.9", DateTime::from_millis(t0))
        .await
        .unwrap();
    let refused = find_phone(&db, &m)
        .await
        .unwrap()
        .unwrap()
        .last_refused
        .unwrap();
    assert_eq!(refused.ip, "203.0.113.9");
    assert_eq!(refused.at.timestamp_millis(), t0);
}

#[tokio::test]
async fn settings_are_created_once_with_a_token() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    assert!(peek_settings(&db).await.unwrap().is_none());
    let (a, b) = tokio::join!(load_settings(&db), load_settings(&db));
    let (a, b) = (a.unwrap(), b.unwrap());
    assert_eq!(a.token, b.token);
    assert_eq!(a.token.len(), 32);
    assert_eq!(a.resync_min, 60);
    assert_eq!(a.language, ProvLanguage::It);
    assert!(a.networks.is_empty());
    assert!(a.previous_token.is_none());
    let peeked = peek_settings(&db).await.unwrap().unwrap();
    assert_eq!(peeked.token, a.token);
    assert_eq!(load_settings(&db).await.unwrap().token, a.token);
    let stored = db
        .collection::<Document>(PROVISIONING_COLLECTION)
        .find_one(doc! { "_id": SETTINGS_ID })
        .await
        .unwrap()
        .unwrap();
    assert_eq!(stored.get_str("token").unwrap(), a.token);

    let saved = save_settings(
        &db,
        &SettingsInput {
            sip_host: Some("pbx.example.it".to_string()),
            resync_min: 120,
            language: ProvLanguage::En,
            networks: vec!["10.0.0.0/24".to_string()],
            timezone: None,
            time_format: None,
            ringtone: None,
        },
    )
    .await
    .unwrap();
    assert_eq!(saved.token, a.token);
    assert_eq!(saved.resync_min, 120);
    assert_eq!(saved.language, ProvLanguage::En);
    assert_eq!(saved.sip_host.as_deref(), Some("pbx.example.it"));
    assert_eq!(saved.networks, ["10.0.0.0/24"]);
    let invalid = save_settings(
        &db,
        &SettingsInput {
            sip_host: None,
            resync_min: 5,
            language: ProvLanguage::It,
            networks: vec![],
            timezone: None,
            time_format: None,
            ringtone: None,
        },
    )
    .await;
    assert!(matches!(invalid, Err(TelephonyError::InvalidValue(_))));
    assert_eq!(load_settings(&db).await.unwrap().resync_min, 120);
}

#[tokio::test]
async fn rotation_with_grace_keeps_previous_for_7_days() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    let first = load_settings(&db).await.unwrap();
    let now = DateTime::now();
    let rotated = rotate_token(&db, false, now).await.unwrap();
    assert_ne!(rotated.token, first.token);
    assert_eq!(rotated.token.len(), 32);
    assert_eq!(
        rotated.previous_token.as_deref(),
        Some(first.token.as_str())
    );
    assert_eq!(
        rotated.previous_until.unwrap().timestamp_millis(),
        now.timestamp_millis() + 7 * DAY_MS
    );
    let reloaded = load_settings(&db).await.unwrap();
    assert_eq!(reloaded.token, rotated.token);
    assert_eq!(reloaded.previous_token, rotated.previous_token);
}

#[tokio::test]
async fn immediate_rotation_clears_previous() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    let first = load_settings(&db).await.unwrap();
    rotate_token(&db, false, DateTime::now()).await.unwrap();
    let rotated = rotate_token(&db, true, DateTime::now()).await.unwrap();
    assert_ne!(rotated.token, first.token);
    assert!(rotated.previous_token.is_none());
    assert!(rotated.previous_until.is_none());
    let reloaded = load_settings(&db).await.unwrap();
    assert!(reloaded.previous_token.is_none());
    assert!(reloaded.previous_until.is_none());
}

#[tokio::test]
async fn second_rotation_drops_the_first_token() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    let first = load_settings(&db).await.unwrap();
    let second = rotate_token(&db, false, DateTime::now()).await.unwrap();
    let third = rotate_token(&db, false, DateTime::now()).await.unwrap();
    assert_eq!(third.previous_token.as_deref(), Some(second.token.as_str()));
    assert_ne!(third.token, first.token);
    assert_ne!(third.previous_token.as_deref(), Some(first.token.as_str()));
}

#[tokio::test]
async fn unknown_is_capped_at_200_and_has_ttl_index() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    let t0 = DateTime::now().timestamp_millis();
    for i in 0..201_i64 {
        let m = mac(&format!("0000000{i:05x}"));
        note_unknown(
            &db,
            &m,
            "10.0.0.5",
            &format!("{}.cfg", m.as_str()),
            "Yealink",
            DateTime::from_millis(t0 + i * 1000),
        )
        .await
        .unwrap();
    }
    let unknown = list_unknown(&db).await.unwrap();
    assert_eq!(unknown.len(), 200);
    // Il più vecchio è sparito, il primo è il più recente.
    assert!(unknown.iter().all(|u| u.mac.as_str() != "000000000000"));
    assert_eq!(unknown[0].mac.as_str(), "0000000000c8");
    assert_eq!(unknown[0].count, 1);

    // Seconda richiesta dello stesso MAC: conta e aggiorna, first_seen resta.
    let m = mac("0000000000c8");
    note_unknown(
        &db,
        &m,
        "10.0.0.7",
        "altro.cfg",
        "Yealink 2",
        DateTime::from_millis(t0 + 500_000),
    )
    .await
    .unwrap();
    let again = list_unknown(&db).await.unwrap();
    assert_eq!(again.len(), 200);
    let entry = &again[0];
    assert_eq!(entry.mac.as_str(), "0000000000c8");
    assert_eq!(entry.count, 2);
    assert_eq!(entry.ip, "10.0.0.7");
    assert_eq!(entry.file, "altro.cfg");
    assert_eq!(entry.user_agent, "Yealink 2");
    assert_eq!(entry.first_seen.timestamp_millis(), t0 + 200_000);
    assert_eq!(entry.last_seen.timestamp_millis(), t0 + 500_000);

    assert!(delete_unknown(&db, &m).await.unwrap());
    assert!(!delete_unknown(&db, &m).await.unwrap());

    let ttl = indexes(&db, UNKNOWN_COLLECTION)
        .await
        .into_iter()
        .find(|i| i.keys == doc! { "last_seen": 1 })
        .expect("indice TTL");
    assert_eq!(
        ttl.options.and_then(|o| o.expire_after),
        Some(std::time::Duration::from_secs(604_800))
    );
}

#[tokio::test]
async fn creating_a_phone_removes_its_unknown_entry() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    for m in ["805ec0aa1601", "805ec0aa1602"] {
        note_unknown(&db, &mac(m), "10.0.0.5", "x.cfg", "ua", DateTime::now())
            .await
            .unwrap();
    }
    create_phone(&db, &input("805ec0aa1601", None))
        .await
        .unwrap();
    let left: Vec<String> = list_unknown(&db)
        .await
        .unwrap()
        .into_iter()
        .map(|u| u.mac.as_str().to_string())
        .collect();
    assert_eq!(left, ["805ec0aa1602"]);
}

#[tokio::test]
async fn platform_document_round_trip_and_defaults() {
    let mongo = common::start().await;
    let control = mongo.ctx.control();
    let empty = load_platform(&control).await.unwrap();
    assert!(empty.public_url.is_none());
    assert!(empty.sip_host.is_none());
    assert!(!empty.allow_plain_http);

    let platform = PlatformProvisioning {
        public_url: Some("https://pbx.example.it:8443".to_string()),
        sip_host: Some("sip.example.it".to_string()),
        allow_plain_http: false,
    };
    save_platform(&control, &platform).await.unwrap();
    let back = load_platform(&control).await.unwrap();
    assert_eq!(back.public_url, platform.public_url);
    assert_eq!(back.sip_host, platform.sip_host);
    assert!(!back.allow_plain_http);
    let stored = control
        .collection::<Document>("platform_config")
        .find_one(doc! { "_id": PLATFORM_DOC_ID })
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        stored.get_str("public_url").unwrap(),
        "https://pbx.example.it:8443"
    );

    let invalid = PlatformProvisioning {
        public_url: Some("http://pbx.example.it".to_string()),
        sip_host: None,
        allow_plain_http: false,
    };
    assert!(matches!(
        save_platform(&control, &invalid).await,
        Err(TelephonyError::InvalidValue(_))
    ));
    assert_eq!(
        load_platform(&control).await.unwrap().public_url,
        platform.public_url
    );
}

#[tokio::test]
async fn migration_13_up_and_down() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    assert!(
        indexes(&db, PHONES_COLLECTION)
            .await
            .iter()
            .any(|i| i.keys == doc! { "extension": 1 })
    );
    assert!(
        indexes(&db, UNKNOWN_COLLECTION)
            .await
            .iter()
            .any(|i| i.keys == doc! { "last_seen": 1 })
    );
    create_phone(&db, &input("805ec0aa1601", None))
        .await
        .unwrap();
    note_unknown(
        &db,
        &mac("805ec0aa1602"),
        "10.0.0.5",
        "x.cfg",
        "ua",
        DateTime::now(),
    )
    .await
    .unwrap();
    load_settings(&db).await.unwrap();
    // Un altro documento della collezione `provisioning` resta.
    db.collection::<Document>(PROVISIONING_COLLECTION)
        .insert_one(doc! { "_id": "altro" })
        .await
        .unwrap();

    rollback_to(&db, &TELEPHONY_MIGRATIONS, 12).await.unwrap();
    let names = db.list_collection_names().await.unwrap();
    assert!(!names.iter().any(|n| n == PHONES_COLLECTION), "{names:?}");
    assert!(!names.iter().any(|n| n == UNKNOWN_COLLECTION), "{names:?}");
    assert!(peek_settings(&db).await.unwrap().is_none());
    assert!(
        db.collection::<Document>(PROVISIONING_COLLECTION)
            .find_one(doc! { "_id": "altro" })
            .await
            .unwrap()
            .is_some()
    );

    assert_eq!(
        apply_pending(&db, &TELEPHONY_MIGRATIONS).await.unwrap(),
        vec![13]
    );
    assert!(
        indexes(&db, PHONES_COLLECTION)
            .await
            .iter()
            .any(|i| i.keys == doc! { "extension": 1 })
    );
    assert!(list_phones(&db).await.unwrap().is_empty());
}
