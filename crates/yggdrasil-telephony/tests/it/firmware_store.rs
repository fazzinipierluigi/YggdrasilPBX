//! Libreria dei firmware nel database di controllo, predefiniti di
//! piattaforma e riferimenti dei tenant (Fase 3, pezzo 3, Task 5).

use crate::common;

use futures::TryStreamExt;
use mongodb::bson::{DateTime, Document, doc};
use mongodb::{Database, IndexModel};
use yggdrasil_db::{TenantDocument, TenantSlug, TenantStatus, apply_pending, rollback_to};
use yggdrasil_telephony::TelephonyError;
use yggdrasil_telephony::provisioning::file_templates::set_firmware_choice;
use yggdrasil_telephony::provisioning::firmware_store::{
    FIRMWARE_COLLECTION, FIRMWARE_MIGRATIONS, FirmwareReference, PLATFORM_FIRMWARE_ID,
    delete_firmware_entry, find_firmware_by_short_id, firmware_references, get_defaults,
    insert_firmware, list_firmware, set_default, update_firmware,
};
use yggdrasil_telephony::provisioning::{FirmwareChoice, FirmwareEntry, Vendor, find_model};

async fn control(mongo: &common::TestMongo) -> Database {
    let control = mongo.ctx.control();
    apply_pending(&control, &FIRMWARE_MIGRATIONS).await.unwrap();
    control
}

/// Voce con uno SHA-256 fatto dalla cifra `digit` ripetuta.
fn entry(digit: char, vendor: Vendor, models: &[&str], version: &str) -> FirmwareEntry {
    let sha256: String = std::iter::repeat_n(digit, 64).collect();
    FirmwareEntry {
        short_id: sha256[..16].to_string(),
        sha256,
        vendor,
        models: models.iter().map(|m| m.to_string()).collect(),
        version: version.to_string(),
        file_name: "firmware.rom".to_string(),
        size: 1234,
        uploaded_at: DateTime::from_millis(1_800_000_000_000),
        uploaded_by: "admin".to_string(),
        note: None,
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
async fn insert_rejects_duplicates_and_shared_versions() {
    let mongo = common::start().await;
    let control = control(&mongo).await;
    let first = entry('a', Vendor::Yealink, &["T54W", "T57W"], "96.86.0.70");
    insert_firmware(&control, &first).await.unwrap();

    // Stesso SHA-256: conflitto.
    let same_file = entry('a', Vendor::Yealink, &["T46U"], "66.86.0.10");
    assert!(matches!(
        insert_firmware(&control, &same_file).await,
        Err(TelephonyError::Conflict(_))
    ));
    // Stesso `short_id` con uno SHA-256 diverso: conflitto.
    let mut same_short = entry('a', Vendor::Yealink, &["T46U"], "66.86.0.10");
    same_short.sha256.replace_range(63.., "b");
    assert!(matches!(
        insert_firmware(&control, &same_short).await,
        Err(TelephonyError::Conflict(_))
    ));
    // Un modello in comune con la stessa versione: non valido.
    let shared = entry('b', Vendor::Yealink, &["T57W"], "96.86.0.70");
    assert!(matches!(
        insert_firmware(&control, &shared).await,
        Err(TelephonyError::InvalidValue(_))
    ));
    // Stessa versione per altri modelli, o altra versione per lo stesso: sì.
    insert_firmware(
        &control,
        &entry('c', Vendor::Yealink, &["T46U"], "96.86.0.70"),
    )
    .await
    .unwrap();
    insert_firmware(
        &control,
        &entry('d', Vendor::Yealink, &["T57W"], "96.86.0.80"),
    )
    .await
    .unwrap();
    // Fanvil, versione, modelli e SHA-256 non validi.
    for bad in [
        entry('e', Vendor::Fanvil, &["X4U"], "2.12.1"),
        entry('e', Vendor::Yealink, &["T54W"], "96 86"),
        entry('e', Vendor::Yealink, &[], "1.0"),
        entry('e', Vendor::Yealink, &["D785"], "1.0"),
        entry('e', Vendor::Yealink, &["T54W", "T54W"], "1.0"),
        entry('E', Vendor::Yealink, &["T54W"], "1.0"),
    ] {
        assert!(
            matches!(
                insert_firmware(&control, &bad).await,
                Err(TelephonyError::InvalidValue(_))
            ),
            "{bad:?}"
        );
    }
    let mut wrong_short = entry('e', Vendor::Yealink, &["T54W"], "1.0");
    wrong_short.short_id = "f".repeat(16);
    assert!(matches!(
        insert_firmware(&control, &wrong_short).await,
        Err(TelephonyError::InvalidValue(_))
    ));
    let mut long_note = entry('e', Vendor::Yealink, &["T54W"], "1.0");
    long_note.note = Some("x".repeat(201));
    assert!(matches!(
        insert_firmware(&control, &long_note).await,
        Err(TelephonyError::InvalidValue(_))
    ));

    let all = list_firmware(&control).await.unwrap();
    assert_eq!(all.len(), 3);
    assert!(all.contains(&first));
}

#[tokio::test]
async fn short_id_lookup() {
    let mongo = common::start().await;
    let control = control(&mongo).await;
    let gigaset = entry('1', Vendor::Gigaset, &["N670"], "2.56.0");
    insert_firmware(&control, &gigaset).await.unwrap();
    assert_eq!(
        find_firmware_by_short_id(&control, "1111111111111111")
            .await
            .unwrap(),
        Some(gigaset.clone())
    );
    assert!(
        find_firmware_by_short_id(&control, "2222222222222222")
            .await
            .unwrap()
            .is_none()
    );
    assert_eq!(
        delete_firmware_entry(&control, "1111111111111111")
            .await
            .unwrap(),
        Some(gigaset)
    );
    assert!(
        delete_firmware_entry(&control, "1111111111111111")
            .await
            .unwrap()
            .is_none()
    );
    assert!(list_firmware(&control).await.unwrap().is_empty());
}

#[tokio::test]
async fn defaults_require_a_library_version() {
    let mongo = common::start().await;
    let control = control(&mongo).await;
    assert!(get_defaults(&control).await.unwrap().defaults.is_empty());
    insert_firmware(
        &control,
        &entry('a', Vendor::Yealink, &["T54W"], "96.86.0.70"),
    )
    .await
    .unwrap();
    let library = list_firmware(&control).await.unwrap();
    let t54w = find_model(Vendor::Yealink, "T54W").unwrap();
    let t57w = find_model(Vendor::Yealink, "T57W").unwrap();

    let defaults = set_default(&control, t54w, Some("96.86.0.70"), &library)
        .await
        .unwrap();
    assert_eq!(
        defaults.defaults.get("yealink/T54W").map(String::as_str),
        Some("96.86.0.70")
    );
    // Versione assente, o presente ma non per quel modello: non valida.
    for (model, version) in [(t54w, "96.86.0.99"), (t57w, "96.86.0.70")] {
        assert!(matches!(
            set_default(&control, model, Some(version), &library).await,
            Err(TelephonyError::InvalidValue(_))
        ));
    }
    assert_eq!(get_defaults(&control).await.unwrap(), defaults);
    let stored = control
        .collection::<Document>("platform_config")
        .find_one(doc! { "_id": PLATFORM_FIRMWARE_ID })
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        stored
            .get_document("defaults")
            .unwrap()
            .get_str("yealink/T54W")
            .unwrap(),
        "96.86.0.70"
    );
    // `None` toglie il predefinito.
    let defaults = set_default(&control, t54w, None, &library).await.unwrap();
    assert!(defaults.defaults.is_empty());
    assert!(get_defaults(&control).await.unwrap().defaults.is_empty());
}

#[tokio::test]
async fn references_cover_platform_and_tenants() {
    let mongo = common::start().await;
    let control = control(&mongo).await;
    for slug in ["acme", "beta", "gamma"] {
        control
            .collection::<TenantDocument>("tenants")
            .insert_one(TenantDocument {
                slug: slug.to_string(),
                display_name: slug.to_string(),
                status: if slug == "beta" {
                    TenantStatus::Suspended
                } else {
                    TenantStatus::Active
                },
                created_at: DateTime::now(),
            })
            .await
            .unwrap();
    }
    let used = entry('a', Vendor::Yealink, &["T54W", "T57W"], "96.86.0.70");
    let other = entry('b', Vendor::Yealink, &["T54W"], "96.86.0.80");
    insert_firmware(&control, &used).await.unwrap();
    insert_firmware(&control, &other).await.unwrap();
    let library = list_firmware(&control).await.unwrap();
    let t54w = find_model(Vendor::Yealink, "T54W").unwrap();
    let t57w = find_model(Vendor::Yealink, "T57W").unwrap();
    let t46u = find_model(Vendor::Yealink, "T46U").unwrap();

    assert!(
        firmware_references(&mongo.ctx, &used)
            .await
            .unwrap()
            .is_empty()
    );
    set_default(&control, t57w, Some("96.86.0.70"), &library)
        .await
        .unwrap();
    set_default(&control, t54w, Some("96.86.0.80"), &library)
        .await
        .unwrap();
    let acme = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());
    let beta = mongo.ctx.tenant(&TenantSlug::parse("beta").unwrap());
    let gamma = mongo.ctx.tenant(&TenantSlug::parse("gamma").unwrap());
    let version = |v: &str| {
        Some(FirmwareChoice::Version {
            version: v.to_string(),
        })
    };
    set_firmware_choice(&acme, t54w, version("96.86.0.70"))
        .await
        .unwrap();
    set_firmware_choice(&acme, t57w, Some(FirmwareChoice::Off))
        .await
        .unwrap();
    set_firmware_choice(&beta, t57w, version("96.86.0.70"))
        .await
        .unwrap();
    // Stessa versione su un modello che la voce non ha: non è un riferimento.
    set_firmware_choice(&beta, t46u, version("96.86.0.70"))
        .await
        .unwrap();
    set_firmware_choice(&gamma, t54w, version("96.86.0.80"))
        .await
        .unwrap();

    let references = firmware_references(&mongo.ctx, &used).await.unwrap();
    assert_eq!(
        references,
        vec![
            FirmwareReference::Platform {
                model: "yealink/T57W".into()
            },
            FirmwareReference::Tenant {
                slug: "acme".into(),
                model: "yealink/T54W".into()
            },
            FirmwareReference::Tenant {
                slug: "beta".into(),
                model: "yealink/T57W".into()
            },
        ]
    );
    let references = firmware_references(&mongo.ctx, &other).await.unwrap();
    assert_eq!(
        references,
        vec![
            FirmwareReference::Platform {
                model: "yealink/T54W".into()
            },
            FirmwareReference::Tenant {
                slug: "gamma".into(),
                model: "yealink/T54W".into()
            },
        ]
    );
}

#[tokio::test]
async fn update_models_round_trip() {
    let mongo = common::start().await;
    let control = control(&mongo).await;
    let first = entry('a', Vendor::Snom, &["D785"], "10.1.150.0");
    insert_firmware(&control, &first).await.unwrap();
    insert_firmware(&control, &entry('b', Vendor::Snom, &["D735"], "10.1.150.0"))
        .await
        .unwrap();

    let updated = update_firmware(
        &control,
        &first.short_id,
        vec!["D785".into(), "D862".into()],
        Some("  versione stabile ".into()),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(updated.models, vec!["D785", "D862"]);
    assert_eq!(updated.note.as_deref(), Some("versione stabile"));
    assert_eq!(
        find_firmware_by_short_id(&control, &first.short_id)
            .await
            .unwrap(),
        Some(updated.clone())
    );
    // La stessa versione di un'altra voce sullo stesso modello: non valida.
    assert!(matches!(
        update_firmware(
            &control,
            &first.short_id,
            vec!["D785".into(), "D735".into()],
            None
        )
        .await,
        Err(TelephonyError::InvalidValue(_))
    ));
    // Modelli non validi.
    for models in [vec![], vec!["T54W".to_string()]] {
        assert!(matches!(
            update_firmware(&control, &first.short_id, models, None).await,
            Err(TelephonyError::InvalidValue(_))
        ));
    }
    // Nota vuota: tolta.
    let updated = update_firmware(
        &control,
        &first.short_id,
        vec!["D785".into()],
        Some("   ".into()),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(updated.models, vec!["D785"]);
    assert!(updated.note.is_none());
    assert!(
        update_firmware(&control, "0000000000000000", vec!["D785".into()], None)
            .await
            .unwrap()
            .is_none()
    );
}

#[tokio::test]
async fn firmware_migration_1_up_and_down() {
    let mongo = common::start().await;
    let control = control(&mongo).await;
    let all = indexes(&control, FIRMWARE_COLLECTION).await;
    let short = all
        .iter()
        .find(|i| i.keys == doc! { "short_id": 1 })
        .expect("indice di short_id");
    assert_eq!(short.options.as_ref().and_then(|o| o.unique), Some(true));
    assert!(all.iter().any(|i| i.keys == doc! { "vendor": 1 }));

    insert_firmware(
        &control,
        &entry('a', Vendor::Yealink, &["T54W"], "96.86.0.70"),
    )
    .await
    .unwrap();
    let library = list_firmware(&control).await.unwrap();
    set_default(
        &control,
        find_model(Vendor::Yealink, "T54W").unwrap(),
        Some("96.86.0.70"),
        &library,
    )
    .await
    .unwrap();
    // Un altro documento di `platform_config` resta.
    control
        .collection::<Document>("platform_config")
        .insert_one(doc! { "_id": "provisioning", "enabled": false })
        .await
        .unwrap();

    rollback_to(&control, &FIRMWARE_MIGRATIONS, 0)
        .await
        .unwrap();
    let names = control.list_collection_names().await.unwrap();
    assert!(!names.iter().any(|n| n == FIRMWARE_COLLECTION), "{names:?}");
    assert!(get_defaults(&control).await.unwrap().defaults.is_empty());
    assert!(
        control
            .collection::<Document>("platform_config")
            .find_one(doc! { "_id": "provisioning" })
            .await
            .unwrap()
            .is_some()
    );
    assert_eq!(
        apply_pending(&control, &FIRMWARE_MIGRATIONS).await.unwrap(),
        vec![1]
    );
    assert!(
        indexes(&control, FIRMWARE_COLLECTION)
            .await
            .iter()
            .any(|i| i.keys == doc! { "short_id": 1 })
    );
}
