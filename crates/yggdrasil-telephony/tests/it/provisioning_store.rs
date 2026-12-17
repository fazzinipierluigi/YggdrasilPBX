//! Archivio dei telefoni e delle impostazioni del provisioning (Fase 3,
//! pezzo 1, Task 3).

use crate::common;

use futures::TryStreamExt;
use mongodb::bson::{DateTime, Document, doc};
use mongodb::{Database, IndexModel};
use yggdrasil_db::{TenantSlug, apply_pending, rollback_to};
use yggdrasil_telephony::TELEPHONY_MIGRATIONS;
use yggdrasil_telephony::TelephonyError;
use yggdrasil_telephony::extension::{create_extension, delete_extension, set_extension_options};
use yggdrasil_telephony::parking::{ParkingLot, create_lot};
use yggdrasil_telephony::provisioning::{
    ExtraLine, FetchScheme, FetchWrite, Key, KeyKind, LastFetch, Mac,
    PHONE_KEY_TEMPLATES_COLLECTION, PHONES_COLLECTION, PLATFORM_DOC_ID, PROVISIONING_COLLECTION,
    PhoneInput, PhoneOverrides, PlatformProvisioning, ProvLanguage, Ringtone, SETTINGS_ID,
    ServiceCode, SettingsInput, TimeFormat, Transport, UNKNOWN_COLLECTION, Vendor,
    clear_time_format, create_phone, delete_phone, delete_template, delete_unknown, find_model,
    find_phone, full_message, get_template, key_context, list_phones, list_templates, list_unknown,
    load_platform, load_settings, mark_secure_provisioned, note_unknown, peek_settings,
    phones_of_extension, put_template, record_fetch, record_refused, rotate_token, save_platform,
    save_settings, set_phone_keys, template_id, update_phone,
};
use yggdrasil_telephony::references::Ref;
use yggdrasil_telephony::route::{Destination, DestinationKind};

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

/// `secure_provisioned` manca nei telefoni mai cifrati (documento invariato),
/// si mette una volta e resta dopo una modifica del telefono.
#[tokio::test]
async fn secure_provisioned_is_set_once_and_kept() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    create_extension(&db, "101", "Mario", "acme").await.unwrap();
    let phone = create_phone(&db, &input("805ec0aa1601", Some("101")))
        .await
        .unwrap();
    assert!(!phone.secure_provisioned);
    let raw = |db: Database| async move {
        db.collection::<Document>(PHONES_COLLECTION)
            .find_one(doc! { "_id": "805ec0aa1601" })
            .await
            .unwrap()
            .unwrap()
    };
    assert!(!raw(db.clone()).await.contains_key("secure_provisioned"));

    mark_secure_provisioned(&db, &phone.mac).await.unwrap();
    mark_secure_provisioned(&db, &phone.mac).await.unwrap();
    assert!(
        find_phone(&db, &phone.mac)
            .await
            .unwrap()
            .unwrap()
            .secure_provisioned
    );
    assert_eq!(
        raw(db.clone()).await.get_bool("secure_provisioned"),
        Ok(true)
    );

    let mut changed = input("805ec0aa1601", Some("101"));
    changed.label = Some("Altro".to_string());
    let updated = update_phone(&db, &phone.mac, &changed).await.unwrap();
    assert!(updated.secure_provisioned);
    // Un telefono assente non è un errore.
    mark_secure_provisioned(&db, &mac("805ec0aa1699"))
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

    record_refused(&db, &m, "203.0.113.9", None, DateTime::from_millis(t0))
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
        vec![13, 14, 15, 16, 17, 18, 19, 20, 21, 22]
    );
    assert!(
        indexes(&db, PHONES_COLLECTION)
            .await
            .iter()
            .any(|i| i.keys == doc! { "extension": 1 })
    );
    assert!(list_phones(&db).await.unwrap().is_empty());
}

fn multi(mac: &str, model: &str, extension: &str, extra: &[(u8, &str)]) -> PhoneInput {
    PhoneInput {
        model: model.to_string(),
        extra_lines: Some(
            extra
                .iter()
                .map(|(line, number)| ExtraLine {
                    line: *line,
                    extension: number.to_string(),
                })
                .collect(),
        ),
        ..input(mac, Some(extension))
    }
}

fn key(module: u8, index: u16, kind: KeyKind, label: Option<&str>) -> Key {
    Key {
        module,
        index,
        kind,
        label: label.map(str::to_string),
    }
}

async fn extensions(db: &Database, numbers: &[&str]) {
    for number in numbers {
        create_extension(db, number, &format!("Interno {number}"), "acme")
            .await
            .unwrap();
    }
}

#[tokio::test]
async fn extra_lines_count_for_max_devices() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    extensions(&db, &["101", "102", "103"]).await;
    set_extension_options(&db, "101", None, 2, None, false)
        .await
        .unwrap();
    create_phone(&db, &input("805ec0aa1601", Some("101")))
        .await
        .unwrap();
    let base = create_phone(&db, &multi("805ec0aa1602", "W70B", "102", &[(2, "101")]))
        .await
        .unwrap();
    assert_eq!(
        base.extra_lines,
        [ExtraLine {
            line: 2,
            extension: "101".into()
        }]
    );
    let macs: Vec<String> = phones_of_extension(&db, "101")
        .await
        .unwrap()
        .iter()
        .map(|p| p.mac.as_str().to_string())
        .collect();
    assert_eq!(macs, ["805ec0aa1601", "805ec0aa1602"]);
    // La base riscritta con le sue linee non conta sé stessa.
    update_phone(
        &db,
        &mac("805ec0aa1602"),
        &multi("805ec0aa1602", "W70B", "102", &[(2, "101")]),
    )
    .await
    .unwrap();
    // Terza posizione per 101: come linea 1 e come linea in più.
    for third in [
        input("805ec0aa1603", Some("101")),
        multi("805ec0aa1603", "W70B", "103", &[(3, "101")]),
    ] {
        match create_phone(&db, &third).await.unwrap_err() {
            TelephonyError::ExtensionFull(text) => assert_eq!(text, full_message("101", 2, 2)),
            other => panic!("{other:?}"),
        }
    }
    // Interno inesistente su una linea in più.
    let error = create_phone(&db, &multi("805ec0aa1604", "W70B", "103", &[(2, "199")]))
        .await
        .unwrap_err();
    assert!(matches!(error, TelephonyError::NotFound(_)), "{error:?}");
}

#[tokio::test]
async fn same_extension_twice_on_one_phone_is_invalid() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    extensions(&db, &["101", "102"]).await;
    for bad in [
        multi("805ec0aa1601", "W70B", "101", &[(2, "101")]),
        multi("805ec0aa1601", "W70B", "101", &[(2, "102"), (3, "102")]),
    ] {
        let error = create_phone(&db, &bad).await.unwrap_err();
        assert!(
            matches!(error, TelephonyError::InvalidValue(_)),
            "{error:?}"
        );
    }
    assert!(list_phones(&db).await.unwrap().is_empty());
}

#[tokio::test]
async fn extension_on_extra_line_cannot_be_deleted() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    extensions(&db, &["101", "102"]).await;
    create_phone(&db, &multi("805ec0aa1601", "W70B", "101", &[(2, "102")]))
        .await
        .unwrap();
    match delete_extension(&db, "102").await.unwrap_err() {
        TelephonyError::InUse(users) => assert_eq!(users, ["phone 80:5e:c0:aa:16:01"]),
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn lowering_max_devices_counts_extra_lines() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    extensions(&db, &["101", "102"]).await;
    set_extension_options(&db, "101", None, 2, None, false)
        .await
        .unwrap();
    create_phone(&db, &input("805ec0aa1601", Some("101")))
        .await
        .unwrap();
    create_phone(&db, &multi("805ec0aa1602", "W70B", "102", &[(4, "101")]))
        .await
        .unwrap();
    match set_extension_options(&db, "101", None, 1, None, false)
        .await
        .unwrap_err()
    {
        TelephonyError::ExtensionFull(text) => assert_eq!(text, full_message("101", 2, 1)),
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn model_change_that_does_not_fit_is_refused() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    extensions(&db, &["101", "102", "105", "106"]).await;
    // W70B (10 linee) con la linea 5 → W60B (8 linee): ci sta.
    create_phone(&db, &multi("805ec0aa1601", "W70B", "101", &[(5, "105")]))
        .await
        .unwrap();
    let moved = update_phone(
        &db,
        &mac("805ec0aa1601"),
        &PhoneInput {
            extra_lines: None,
            ..multi("805ec0aa1601", "W60B", "101", &[])
        },
    )
    .await
    .unwrap();
    assert_eq!(moved.model, "W60B");
    assert_eq!(moved.extra_lines.len(), 1);

    // T54W con la linea 3 e il tasto 27 → T31G (2 linee, 2 tasti): rifiutato.
    create_phone(&db, &multi("805ec0aa1602", "T54W", "102", &[(3, "106")]))
        .await
        .unwrap();
    set_phone_keys(
        &db,
        &mac("805ec0aa1602"),
        Some(vec![key(
            0,
            27,
            KeyKind::Service {
                code: ServiceCode::Voicemail,
            },
            None,
        )]),
    )
    .await
    .unwrap();
    let error = update_phone(
        &db,
        &mac("805ec0aa1602"),
        &PhoneInput {
            extra_lines: None,
            ..multi("805ec0aa1602", "T31G", "102", &[])
        },
    )
    .await
    .unwrap_err();
    match error {
        TelephonyError::InvalidValue(text) => {
            assert!(
                text.contains("la linea 3 non esiste sul T31G (2 linee)"),
                "{text}"
            );
            assert!(text.contains("tasto 27"), "{text}");
        }
        other => panic!("{other:?}"),
    }
    let saved = find_phone(&db, &mac("805ec0aa1602"))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(saved.model, "T54W");
}

#[tokio::test]
async fn set_keys_inherit_and_custom_round_trip() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    extensions(&db, &["101", "102"]).await;
    create_phone(&db, &input("805ec0aa1601", Some("101")))
        .await
        .unwrap();
    let m = mac("805ec0aa1601");
    let custom = vec![
        key(
            0,
            2,
            KeyKind::SpeedDial {
                number: "*97".into(),
            },
            None,
        ),
        key(
            0,
            1,
            KeyKind::Blf {
                extension: "102".into(),
            },
            Some("  Anna  "),
        ),
    ];
    let phone = set_phone_keys(&db, &m, Some(custom)).await.unwrap();
    let keys = phone.keys.unwrap();
    assert_eq!(keys.len(), 2);
    assert_eq!(keys[0].index, 1);
    assert_eq!(keys[0].label.as_deref(), Some("Anna"));
    let found = find_phone(&db, &m).await.unwrap().unwrap();
    assert_eq!(found.keys.as_ref().map(Vec::len), Some(2));
    // Elenco vuoto: tasti propri, nessuno.
    let empty = set_phone_keys(&db, &m, Some(vec![])).await.unwrap();
    assert_eq!(empty.keys, Some(vec![]));
    // `None`: torna al modello del tenant.
    let inherit = set_phone_keys(&db, &m, None).await.unwrap();
    assert!(inherit.keys.is_none());
    assert!(find_phone(&db, &m).await.unwrap().unwrap().keys.is_none());
    // Un BLF verso un interno inesistente è rifiutato.
    let error = set_phone_keys(
        &db,
        &m,
        Some(vec![key(
            0,
            1,
            KeyKind::Blf {
                extension: "199".into(),
            },
            None,
        )]),
    )
    .await
    .unwrap_err();
    assert!(
        matches!(error, TelephonyError::InvalidValue(_)),
        "{error:?}"
    );
    let missing = set_phone_keys(&db, &mac("805ec0aa16ff"), None).await;
    assert!(matches!(missing, Err(TelephonyError::NotFound(_))));
}

#[tokio::test]
async fn templates_crud_and_dect_refused() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    extensions(&db, &["101"]).await;
    let t54w = find_model(Vendor::Yealink, "T54W").unwrap();
    assert_eq!(template_id(Vendor::Yealink, "T54W"), "yealink/T54W");
    assert!(
        get_template(&db, Vendor::Yealink, "T54W")
            .await
            .unwrap()
            .is_none()
    );
    let now = DateTime::from_millis(1_800_000_000_000);
    let saved = put_template(
        &db,
        t54w,
        vec![key(
            1,
            3,
            KeyKind::Blf {
                extension: "101".into(),
            },
            Some(" Mario "),
        )],
        now,
    )
    .await
    .unwrap();
    assert_eq!(saved.id, "yealink/T54W");
    assert_eq!(saved.updated_at, now);
    // Il modello vale il massimo dei moduli del modello.
    assert_eq!(saved.keys[0].label.as_deref(), Some("Mario"));
    let back = get_template(&db, Vendor::Yealink, "T54W")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(back.keys, saved.keys);
    put_template(&db, t54w, vec![], now).await.unwrap();
    let all = list_templates(&db).await.unwrap();
    assert_eq!(all.len(), 1);
    assert!(all[0].keys.is_empty());
    let error = put_template(
        &db,
        t54w,
        vec![key(
            0,
            28,
            KeyKind::Service {
                code: ServiceCode::Voicemail,
            },
            None,
        )],
        now,
    )
    .await
    .unwrap_err();
    assert!(
        matches!(error, TelephonyError::InvalidValue(_)),
        "{error:?}"
    );
    let w60b = find_model(Vendor::Yealink, "W60B").unwrap();
    let error = put_template(&db, w60b, vec![], now).await.unwrap_err();
    assert!(
        matches!(error, TelephonyError::InvalidValue(_)),
        "{error:?}"
    );
    assert!(delete_template(&db, Vendor::Yealink, "T54W").await.unwrap());
    assert!(!delete_template(&db, Vendor::Yealink, "T54W").await.unwrap());
    assert!(list_templates(&db).await.unwrap().is_empty());
}

#[tokio::test]
async fn key_context_lists_extensions_slots_and_queues() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    let empty = key_context(&db).await.unwrap();
    assert!(empty.extensions.is_empty() && empty.park_slots.is_empty() && !empty.has_queues);
    create_extension(&db, "101", "Mario", "acme").await.unwrap();
    create_lot(
        &db,
        &ParkingLot::new(
            "p",
            "7160",
            7161,
            2,
            Destination::new(DestinationKind::Hangup, ""),
        ),
    )
    .await
    .unwrap();
    yggdrasil_telephony::queue::create_queue(
        &db,
        "600",
        "Supporto",
        yggdrasil_telephony::queue::QueueStrategy::RingAll,
        vec![],
    )
    .await
    .unwrap();
    let ctx = key_context(&db).await.unwrap();
    assert_eq!(ctx.extensions.get("101").map(String::as_str), Some("Mario"));
    let mut slots: Vec<u32> = ctx.park_slots.iter().copied().collect();
    slots.sort_unstable();
    assert_eq!(slots, [7161, 7162]);
    assert!(ctx.has_queues);
}

#[tokio::test]
async fn settings_new_fields_round_trip_and_absent_keeps_saved() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    let base = SettingsInput {
        sip_host: None,
        resync_min: 60,
        language: ProvLanguage::It,
        networks: vec![],
        timezone: None,
        time_format: None,
        ringtone: None,
    };
    let fresh = save_settings(&db, &base).await.unwrap();
    assert_eq!(fresh.timezone, None);
    assert_eq!(fresh.time_format, None);
    assert_eq!(fresh.ringtone, Ringtone::Default);
    let set = save_settings(
        &db,
        &SettingsInput {
            timezone: Some("Europe/Rome".into()),
            time_format: Some(TimeFormat::H12),
            ringtone: Some(Ringtone::Ring2),
            ..base.clone()
        },
    )
    .await
    .unwrap();
    assert_eq!(set.timezone.as_deref(), Some("Europe/Rome"));
    assert_eq!(set.time_format, Some(TimeFormat::H12));
    assert_eq!(set.ringtone, Ringtone::Ring2);
    // Assenti: tengono il salvato.
    let kept = save_settings(&db, &base).await.unwrap();
    assert_eq!(kept.timezone.as_deref(), Some("Europe/Rome"));
    assert_eq!(kept.time_format, Some(TimeFormat::H12));
    assert_eq!(kept.ringtone, Ringtone::Ring2);
    // Fuso vuoto: torna al fuso del tenant, e il campo sparisce dal documento.
    let cleared = save_settings(
        &db,
        &SettingsInput {
            timezone: Some(String::new()),
            ..base.clone()
        },
    )
    .await
    .unwrap();
    assert_eq!(cleared.timezone, None);
    let raw = db
        .collection::<Document>(PROVISIONING_COLLECTION)
        .find_one(doc! { "_id": SETTINGS_ID })
        .await
        .unwrap()
        .unwrap();
    assert!(!raw.contains_key("timezone"), "{raw:?}");
    assert_eq!(cleared.time_format, Some(TimeFormat::H12));
    // `clear_time_format` toglie il campo e lascia il resto.
    let none = clear_time_format(&db).await.unwrap();
    assert_eq!(none.time_format, None);
    assert_eq!(none.ringtone, Ringtone::Ring2);
    assert_eq!(none.resync_min, 60);
    let raw = db
        .collection::<Document>(PROVISIONING_COLLECTION)
        .find_one(doc! { "_id": SETTINGS_ID })
        .await
        .unwrap()
        .unwrap();
    assert!(!raw.contains_key("time_format"), "{raw:?}");
}

#[tokio::test]
async fn put_without_new_phone_fields_keeps_saved_values() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    extensions(&db, &["101", "102"]).await;
    let overrides = PhoneOverrides {
        time_format: Some(TimeFormat::H24),
        ..PhoneOverrides::default()
    };
    let created = create_phone(
        &db,
        &PhoneInput {
            expansion_modules: Some(2),
            overrides: Some(overrides.clone()),
            ..multi("805ec0aa1601", "T54W", "101", &[(2, "102")])
        },
    )
    .await
    .unwrap();
    assert_eq!(created.expansion_modules, 2);
    assert_eq!(created.overrides, overrides);
    let m = mac("805ec0aa1601");
    let kept = update_phone(&db, &m, &input("805ec0aa1601", Some("101")))
        .await
        .unwrap();
    assert_eq!(kept.extra_lines.len(), 1);
    assert_eq!(kept.expansion_modules, 2);
    assert_eq!(kept.overrides, overrides);
    // Presenti e vuoti: sostituiscono.
    let cleared = update_phone(
        &db,
        &m,
        &PhoneInput {
            expansion_modules: Some(0),
            overrides: Some(PhoneOverrides::default()),
            ..multi("805ec0aa1601", "T54W", "101", &[])
        },
    )
    .await
    .unwrap();
    assert!(cleared.extra_lines.is_empty());
    assert_eq!(cleared.expansion_modules, 0);
    assert_eq!(cleared.overrides, PhoneOverrides::default());
    let found = find_phone(&db, &m).await.unwrap().unwrap();
    assert!(found.extra_lines.is_empty());
}

#[tokio::test]
async fn migration_14_up_and_down() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    let extra_index = doc! { "extra_lines.extension": 1 };
    assert!(
        indexes(&db, PHONES_COLLECTION)
            .await
            .iter()
            .any(|i| i.keys == extra_index)
    );
    create_phone(&db, &input("805ec0aa1601", None))
        .await
        .unwrap();
    put_template(
        &db,
        find_model(Vendor::Yealink, "T54W").unwrap(),
        vec![],
        DateTime::now(),
    )
    .await
    .unwrap();

    rollback_to(&db, &TELEPHONY_MIGRATIONS, 13).await.unwrap();
    assert!(
        !indexes(&db, PHONES_COLLECTION)
            .await
            .iter()
            .any(|i| i.keys == extra_index)
    );
    let names = db.list_collection_names().await.unwrap();
    assert!(
        !names.iter().any(|n| n == PHONE_KEY_TEMPLATES_COLLECTION),
        "{names:?}"
    );
    assert_eq!(list_phones(&db).await.unwrap().len(), 1);
    assert_eq!(
        apply_pending(&db, &TELEPHONY_MIGRATIONS).await.unwrap(),
        vec![14, 15, 16, 17, 18, 19, 20, 21, 22]
    );
    assert!(
        indexes(&db, PHONES_COLLECTION)
            .await
            .iter()
            .any(|i| i.keys == extra_index)
    );
}

// --- Fase 3, pezzo 3, Task 5: file personalizzati e scelte dei firmware ---

mod file_templates_and_choices {
    use super::*;
    use yggdrasil_telephony::provisioning::FirmwareChoice;
    use yggdrasil_telephony::provisioning::custom::TemplateMode;
    use yggdrasil_telephony::provisioning::file_templates::{
        FIRMWARE_DOC_ID, PHONE_FILE_TEMPLATES_COLLECTION, clear_template_failure,
        delete_file_template, get_file_template, get_firmware_choices, list_file_templates,
        put_file_template, record_template_failure, set_firmware_choice,
    };

    fn at(ms: i64) -> DateTime {
        DateTime::from_millis(1_800_000_000_000 + ms)
    }

    #[tokio::test]
    async fn file_templates_crud_and_last_error_throttle() {
        let mongo = common::start().await;
        let db = tenant(&mongo).await;
        let t54w = find_model(Vendor::Yealink, "T54W").unwrap();
        let d785 = find_model(Vendor::Snom, "D785").unwrap();
        assert!(
            get_file_template(&db, Vendor::Yealink, "T54W")
                .await
                .unwrap()
                .is_none()
        );

        let saved = put_file_template(
            &db,
            t54w,
            TemplateMode::Extra,
            "features.dnd.enable = 1\n",
            "u1",
            at(0),
        )
        .await
        .unwrap();
        assert_eq!(saved.id, "yealink/T54W");
        assert_eq!(saved.mode, TemplateMode::Extra);
        assert_eq!(saved.updated_by, "u1");
        assert!(saved.last_error.is_none());
        put_file_template(&db, d785, TemplateMode::Replace, "<x/>", "u2", at(0))
            .await
            .unwrap();
        let all = list_file_templates(&db).await.unwrap();
        assert_eq!(
            all.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(),
            vec!["snom/D785", "yealink/T54W"]
        );

        // Troppo grande o con `\0`: rifiutato.
        let big = "a".repeat(64 * 1024 + 1);
        for source in [big.as_str(), "a\0b"] {
            assert!(matches!(
                put_file_template(&db, t54w, TemplateMode::Extra, source, "u1", at(0)).await,
                Err(TelephonyError::InvalidValue(_))
            ));
        }

        // `last_error`: scrive la prima volta, non entro un minuto con lo
        // stesso messaggio, sì con un messaggio diverso o dopo un minuto.
        let m = mac("805ec0aa1601");
        assert!(
            record_template_failure(&db, "yealink/T54W", at(0), &m, "riga 1: errore", at(1_000))
                .await
                .unwrap()
        );
        assert!(
            !record_template_failure(&db, "yealink/T54W", at(0), &m, "riga 1: errore", at(30_000))
                .await
                .unwrap()
        );
        assert!(
            record_template_failure(&db, "yealink/T54W", at(0), &m, "riga 2: errore", at(31_000))
                .await
                .unwrap()
        );
        assert!(
            !record_template_failure(&db, "yealink/T54W", at(0), &m, "riga 2: errore", at(90_000))
                .await
                .unwrap()
        );
        assert!(
            record_template_failure(&db, "yealink/T54W", at(0), &m, "riga 2: errore", at(91_000))
                .await
                .unwrap()
        );
        // Template assente: niente da scrivere.
        assert!(
            !record_template_failure(&db, "grandstream/GRP2614", at(0), &m, "x", at(0))
                .await
                .unwrap()
        );
        let failed = get_file_template(&db, Vendor::Yealink, "T54W")
            .await
            .unwrap()
            .unwrap();
        let error = failed.last_error.unwrap();
        assert_eq!(error.at, at(91_000));
        assert_eq!(error.mac, "805ec0aa1601");
        assert_eq!(error.message, "riga 2: errore");

        // Un rendering della versione vecchia (`updated_at` diverso) non
        // scrive né cancella nulla (revisione finale, I2/M2).
        assert!(
            !record_template_failure(&db, "yealink/T54W", at(-1), &m, "vecchio", at(500_000))
                .await
                .unwrap()
        );
        assert!(
            !clear_template_failure(&db, "yealink/T54W", at(-1), &m)
                .await
                .unwrap()
        );
        // Un rendering riuscito su un altro telefono non cancella l'errore.
        assert!(
            !clear_template_failure(&db, "yealink/T54W", at(0), &mac("805ec0aa1602"))
                .await
                .unwrap()
        );
        let kept = get_file_template(&db, Vendor::Yealink, "T54W")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(kept.last_error.unwrap().message, "riga 2: errore");
        // Riuscito sullo stesso telefono: cancellato.
        assert!(
            clear_template_failure(&db, "yealink/T54W", at(0), &m)
                .await
                .unwrap()
        );
        let cleared = get_file_template(&db, Vendor::Yealink, "T54W")
            .await
            .unwrap()
            .unwrap();
        assert!(cleared.last_error.is_none());

        // Un nuovo salvataggio azzera `last_error`.
        let resaved = put_file_template(
            &db,
            t54w,
            TemplateMode::Replace,
            "# intero\n",
            "u3",
            at(100_000),
        )
        .await
        .unwrap();
        assert!(resaved.last_error.is_none());
        let found = get_file_template(&db, Vendor::Yealink, "T54W")
            .await
            .unwrap()
            .unwrap();
        assert!(found.last_error.is_none());
        assert_eq!(found.mode, TemplateMode::Replace);
        assert_eq!(found.source, "# intero\n");
        assert_eq!(found.updated_at, at(100_000));

        assert!(
            delete_file_template(&db, Vendor::Yealink, "T54W")
                .await
                .unwrap()
        );
        assert!(
            !delete_file_template(&db, Vendor::Yealink, "T54W")
                .await
                .unwrap()
        );
        assert_eq!(list_file_templates(&db).await.unwrap().len(), 1);
    }

    #[tokio::test]
    async fn firmware_choices_round_trip_and_platform_removes() {
        let mongo = common::start().await;
        let db = tenant(&mongo).await;
        assert!(get_firmware_choices(&db).await.unwrap().choices.is_empty());
        let t54w = find_model(Vendor::Yealink, "T54W").unwrap();
        let d785 = find_model(Vendor::Snom, "D785").unwrap();

        let version = FirmwareChoice::Version {
            version: "96.86.0.70".into(),
        };
        let after = set_firmware_choice(&db, t54w, Some(version.clone()))
            .await
            .unwrap();
        assert_eq!(after.choices.get("yealink/T54W"), Some(&version));
        let after = set_firmware_choice(&db, d785, Some(FirmwareChoice::Off))
            .await
            .unwrap();
        assert_eq!(after.choices.len(), 2);
        let read = get_firmware_choices(&db).await.unwrap();
        assert_eq!(read, after);
        assert_eq!(read.choices.get("snom/D785"), Some(&FirmwareChoice::Off));

        // Versione con un formato non valido: rifiutata, niente cambia.
        assert!(matches!(
            set_firmware_choice(
                &db,
                t54w,
                Some(FirmwareChoice::Version {
                    version: "96 86".into()
                })
            )
            .await,
            Err(TelephonyError::InvalidValue(_))
        ));
        assert_eq!(get_firmware_choices(&db).await.unwrap(), read);

        // `None` («come la piattaforma») toglie la chiave.
        let after = set_firmware_choice(&db, t54w, None).await.unwrap();
        assert_eq!(after.choices.len(), 1);
        assert!(!after.choices.contains_key("yealink/T54W"));
        let after = set_firmware_choice(&db, t54w, None).await.unwrap();
        assert_eq!(after.choices.len(), 1);

        let stored = db
            .collection::<Document>(PROVISIONING_COLLECTION)
            .find_one(doc! { "_id": FIRMWARE_DOC_ID })
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            stored
                .get_document("choices")
                .unwrap()
                .get_document("snom/D785")
                .unwrap()
                .get_str("type")
                .unwrap(),
            "off"
        );
    }

    #[tokio::test]
    async fn settings_save_does_not_touch_firmware_choices() {
        let mongo = common::start().await;
        let db = tenant(&mongo).await;
        let t54w = find_model(Vendor::Yealink, "T54W").unwrap();
        let choice = FirmwareChoice::Version {
            version: "96.86.0.70".into(),
        };
        set_firmware_choice(&db, t54w, Some(choice.clone()))
            .await
            .unwrap();
        load_settings(&db).await.unwrap();
        save_settings(
            &db,
            &SettingsInput {
                sip_host: Some("pbx.example.it".to_string()),
                resync_min: 120,
                language: ProvLanguage::En,
                networks: vec![],
                timezone: None,
                time_format: None,
                ringtone: None,
            },
        )
        .await
        .unwrap();
        rotate_token(&db, true, DateTime::now()).await.unwrap();
        let choices = get_firmware_choices(&db).await.unwrap();
        assert_eq!(choices.choices.len(), 1);
        assert_eq!(choices.choices.get("yealink/T54W"), Some(&choice));
    }

    #[tokio::test]
    async fn migration_15_up_and_down() {
        let mongo = common::start().await;
        let db = tenant(&mongo).await;
        let t54w = find_model(Vendor::Yealink, "T54W").unwrap();
        put_file_template(&db, t54w, TemplateMode::Extra, "# x\n", "u1", at(0))
            .await
            .unwrap();
        set_firmware_choice(&db, t54w, Some(FirmwareChoice::Off))
            .await
            .unwrap();
        let settings = load_settings(&db).await.unwrap();

        rollback_to(&db, &TELEPHONY_MIGRATIONS, 14).await.unwrap();
        let names = db.list_collection_names().await.unwrap();
        assert!(
            !names.iter().any(|n| n == PHONE_FILE_TEMPLATES_COLLECTION),
            "{names:?}"
        );
        assert!(
            db.collection::<Document>(PROVISIONING_COLLECTION)
                .find_one(doc! { "_id": FIRMWARE_DOC_ID })
                .await
                .unwrap()
                .is_none()
        );
        // Le impostazioni (token compreso) restano.
        assert_eq!(
            peek_settings(&db).await.unwrap().unwrap().token,
            settings.token
        );
        assert_eq!(
            apply_pending(&db, &TELEPHONY_MIGRATIONS).await.unwrap(),
            vec![15, 16, 17, 18, 19, 20, 21, 22]
        );
        assert!(get_firmware_choices(&db).await.unwrap().choices.is_empty());
    }
}

// --- Fase 3, pezzo 4, Task 5: SIP su TLS ---

mod sip_tls_phones {
    use super::*;
    use yggdrasil_telephony::provisioning::{RefusedReason, check_phone_transport};
    use yggdrasil_telephony::sip_tls::Encryption;

    #[tokio::test]
    async fn phone_tls_transport_round_trip() {
        let mongo = common::start().await;
        let db = tenant(&mongo).await;
        let mut i = input("805ec0aa1601", None);
        i.transport = Transport::Tls;
        create_phone(&db, &i).await.unwrap();
        let found = find_phone(&db, &mac("805ec0aa1601"))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(found.transport, Transport::Tls);
        let raw = db
            .collection::<Document>(PHONES_COLLECTION)
            .find_one(doc! {})
            .await
            .unwrap()
            .unwrap();
        assert_eq!(raw.get_str("transport").unwrap(), "tls");
        i.transport = Transport::Udp;
        let updated = update_phone(&db, &mac("805ec0aa1601"), &i).await.unwrap();
        assert_eq!(updated.transport, Transport::Udp);
    }

    #[test]
    fn phone_transport_rules() {
        let model = find_model(Vendor::Yealink, "T54W").unwrap();
        assert!(check_phone_transport(model, Transport::Tls, &[], true).is_ok());
        assert!(check_phone_transport(model, Transport::Tls, &[], false).is_err());
        assert!(
            check_phone_transport(model, Transport::Udp, &[Encryption::Preferita], true).is_ok()
        );
    }

    #[tokio::test]
    async fn refused_reason_is_recorded() {
        let mongo = common::start().await;
        let db = tenant(&mongo).await;
        create_phone(&db, &input("805ec0aa1601", None))
            .await
            .unwrap();
        let m = mac("805ec0aa1601");
        record_refused(
            &db,
            &m,
            "203.0.113.9",
            Some(RefusedReason::SecureConfigOverHttp),
            DateTime::now(),
        )
        .await
        .unwrap();
        let refused = find_phone(&db, &m)
            .await
            .unwrap()
            .unwrap()
            .last_refused
            .unwrap();
        assert_eq!(refused.reason, Some(RefusedReason::SecureConfigOverHttp));
        record_refused(&db, &m, "203.0.113.9", None, DateTime::now())
            .await
            .unwrap();
        let refused = find_phone(&db, &m)
            .await
            .unwrap()
            .unwrap()
            .last_refused
            .unwrap();
        assert_eq!(refused.reason, None);
    }

    #[tokio::test]
    async fn migration_16_up_and_down() {
        let mongo = common::start().await;
        let db = tenant(&mongo).await;
        // Documenti scritti prima della migrazione 16.
        rollback_to(&db, &TELEPHONY_MIGRATIONS, 15).await.unwrap();
        db.collection::<Document>("extensions")
            .insert_one(doc! { "_id": "100", "number": "100" })
            .await
            .unwrap();
        db.collection::<Document>("trunks")
            .insert_one(doc! { "_id": "t", "port": 5060 })
            .await
            .unwrap();
        let mut i = input("805ec0aa1601", None);
        i.transport = Transport::Tls;
        create_phone(&db, &i).await.unwrap();
        let mut j = input("805ec0aa1602", None);
        j.transport = Transport::Tcp;
        create_phone(&db, &j).await.unwrap();

        assert_eq!(
            apply_pending(&db, &TELEPHONY_MIGRATIONS).await.unwrap(),
            vec![16, 17, 18, 19, 20, 21, 22]
        );
        let ext = db
            .collection::<Document>("extensions")
            .find_one(doc! {})
            .await
            .unwrap()
            .unwrap();
        assert_eq!(ext.get_str("encryption").unwrap(), "nessuna");
        let trunk = db
            .collection::<Document>("trunks")
            .find_one(doc! {})
            .await
            .unwrap()
            .unwrap();
        assert_eq!(trunk.get_str("transport").unwrap(), "udp");
        assert_eq!(trunk.get_str("encryption").unwrap(), "nessuna");

        rollback_to(&db, &TELEPHONY_MIGRATIONS, 15).await.unwrap();
        let ext = db
            .collection::<Document>("extensions")
            .find_one(doc! {})
            .await
            .unwrap()
            .unwrap();
        assert!(!ext.contains_key("encryption"));
        let trunk = db
            .collection::<Document>("trunks")
            .find_one(doc! {})
            .await
            .unwrap()
            .unwrap();
        assert!(!trunk.contains_key("transport") && !trunk.contains_key("encryption"));
        assert_eq!(
            find_phone(&db, &mac("805ec0aa1601"))
                .await
                .unwrap()
                .unwrap()
                .transport,
            Transport::Udp
        );
        assert_eq!(
            find_phone(&db, &mac("805ec0aa1602"))
                .await
                .unwrap()
                .unwrap()
                .transport,
            Transport::Tcp
        );
    }

    #[tokio::test]
    async fn migration_17_up_and_down() {
        let mongo = common::start().await;
        let db = tenant(&mongo).await;
        rollback_to(&db, &TELEPHONY_MIGRATIONS, 16).await.unwrap();
        // Scaricamento e rifiuto via TFTP, uno via HTTPS e uno via HTTP.
        let phones = db.collection::<Document>("phones");
        phones
            .insert_many([
                doc! { "_id": "805ec0aa1601",
                "last_fetch": { "scheme": "tftp", "file": "a.cfg" },
                "last_refused": { "reason": "secure_config_over_tftp", "ip": "10.0.0.1" } },
                doc! { "_id": "805ec0aa1602",
                "last_fetch": { "scheme": "https", "file": "b.cfg" },
                "last_refused": { "reason": "secure_config_over_http" } },
                doc! { "_id": "805ec0aa1603",
                "last_fetch": { "scheme": "http", "file": "c.cfg" } },
                doc! { "_id": "805ec0aa1604" },
            ])
            .await
            .unwrap();
        // `up` non cambia nulla (la 18 è la rubrica).
        assert_eq!(
            apply_pending(&db, &TELEPHONY_MIGRATIONS).await.unwrap(),
            vec![17, 18, 19, 20, 21, 22]
        );
        let get = |id: &'static str| {
            let phones = phones.clone();
            async move { phones.find_one(doc! { "_id": id }).await.unwrap().unwrap() }
        };
        let first = get("805ec0aa1601").await;
        assert_eq!(
            first
                .get_document("last_fetch")
                .unwrap()
                .get_str("scheme")
                .unwrap(),
            "tftp"
        );
        assert_eq!(
            first
                .get_document("last_refused")
                .unwrap()
                .get_str("reason")
                .unwrap(),
            "secure_config_over_tftp"
        );

        // `down` riporta ai valori che il binario precedente conosce.
        rollback_to(&db, &TELEPHONY_MIGRATIONS, 16).await.unwrap();
        let first = get("805ec0aa1601").await;
        let fetch = first.get_document("last_fetch").unwrap();
        assert_eq!(fetch.get_str("scheme").unwrap(), "http");
        assert_eq!(fetch.get_str("file").unwrap(), "a.cfg");
        let refused = first.get_document("last_refused").unwrap();
        assert_eq!(
            refused.get_str("reason").unwrap(),
            "secure_config_over_http"
        );
        assert_eq!(refused.get_str("ip").unwrap(), "10.0.0.1");
        let second = get("805ec0aa1602").await;
        assert_eq!(
            second
                .get_document("last_fetch")
                .unwrap()
                .get_str("scheme")
                .unwrap(),
            "https"
        );
        assert_eq!(
            second
                .get_document("last_refused")
                .unwrap()
                .get_str("reason")
                .unwrap(),
            "secure_config_over_http"
        );
        assert_eq!(
            get("805ec0aa1603")
                .await
                .get_document("last_fetch")
                .unwrap()
                .get_str("scheme")
                .unwrap(),
            "http"
        );
        let last = get("805ec0aa1604").await;
        assert!(!last.contains_key("last_fetch") && !last.contains_key("last_refused"));
    }
}
