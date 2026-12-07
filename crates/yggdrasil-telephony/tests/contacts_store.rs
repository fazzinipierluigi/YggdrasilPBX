//! Archivio della rubrica condivisa (Fase 3, pezzo 6): migrazione 18 e
//! impostazioni. Il resto dell'archivio è del Task 3.

mod common;

use futures::TryStreamExt;
use mongodb::bson::{Document, doc};
use yggdrasil_db::{TenantSlug, apply_pending, rollback_to};
use yggdrasil_telephony::TELEPHONY_MIGRATIONS;
use yggdrasil_telephony::contacts::{
    CONTACTS_COLLECTION, CONTACTS_SETTINGS_ID, CallerNameMode, ContactsSettings,
    load_contacts_settings, save_contacts_settings,
};

async fn tenant(mongo: &common::TestMongo) -> mongodb::Database {
    let db = mongo.ctx.tenant(&TenantSlug::parse("rubrica").unwrap());
    apply_pending(&db, &TELEPHONY_MIGRATIONS).await.unwrap();
    db
}

async fn index_keys(db: &mongodb::Database, collection: &str) -> Vec<(String, Document)> {
    db.collection::<Document>(collection)
        .list_indexes()
        .await
        .unwrap()
        .map_ok(|index| {
            (
                index.options.and_then(|o| o.name).unwrap_or_default(),
                index.keys,
            )
        })
        .try_collect()
        .await
        .unwrap()
}

#[tokio::test]
async fn migration_18_up_creates_indexes_and_down_drops_data() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;

    let indexes = index_keys(&db, CONTACTS_COLLECTION).await;
    let by_name = |name: &str| {
        indexes
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, k)| k.clone())
    };
    assert_eq!(by_name("numbers.key_1"), Some(doc! { "numbers.key": 1 }));
    assert_eq!(
        by_name("sort_key_1__id_1"),
        Some(doc! { "sort_key": 1, "_id": 1 })
    );

    // Dati scritti con la migrazione su: contatto, impostazioni, registro.
    db.collection::<Document>(CONTACTS_COLLECTION)
        .insert_one(doc! { "first_name": "Mario" })
        .await
        .unwrap();
    save_contacts_settings(
        &db,
        &ContactsSettings {
            caller_name: CallerNameMode::Mai,
        },
    )
    .await
    .unwrap();
    db.collection::<Document>("tenant_settings")
        .insert_one(doc! { "_id": "altro", "x": 1 })
        .await
        .unwrap();
    db.collection::<Document>("cdr")
        .insert_one(doc! {
            "_id": "r1",
            "caller": { "number": "+39", "contact": "64b000000000000000000001" },
            "callee": { "number": "100", "contact": "64b000000000000000000002" },
        })
        .await
        .unwrap();

    rollback_to(&db, &TELEPHONY_MIGRATIONS, 17).await.unwrap();
    assert!(
        !db.list_collection_names()
            .await
            .unwrap()
            .contains(&CONTACTS_COLLECTION.to_string())
    );
    assert!(
        db.collection::<Document>("tenant_settings")
            .find_one(doc! { "_id": CONTACTS_SETTINGS_ID })
            .await
            .unwrap()
            .is_none()
    );
    // Le altre impostazioni restano.
    assert!(
        db.collection::<Document>("tenant_settings")
            .find_one(doc! { "_id": "altro" })
            .await
            .unwrap()
            .is_some()
    );
    let record = db
        .collection::<Document>("cdr")
        .find_one(doc! { "_id": "r1" })
        .await
        .unwrap()
        .unwrap();
    assert!(
        !record
            .get_document("caller")
            .unwrap()
            .contains_key("contact")
    );
    assert!(
        !record
            .get_document("callee")
            .unwrap()
            .contains_key("contact")
    );
    assert_eq!(
        record
            .get_document("caller")
            .unwrap()
            .get_str("number")
            .unwrap(),
        "+39"
    );

    // Di nuovo su: gli indici tornano.
    let applied = apply_pending(&db, &TELEPHONY_MIGRATIONS).await.unwrap();
    assert!(applied.contains(&18));
    assert!(
        index_keys(&db, CONTACTS_COLLECTION)
            .await
            .iter()
            .any(|(name, _)| name == "numbers.key_1")
    );
}

#[tokio::test]
async fn settings_absent_is_sempre() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;

    let settings = load_contacts_settings(&db).await.unwrap();
    assert_eq!(settings.caller_name, CallerNameMode::Sempre);

    for mode in [
        CallerNameMode::SeManca,
        CallerNameMode::Mai,
        CallerNameMode::Sempre,
    ] {
        save_contacts_settings(&db, &ContactsSettings { caller_name: mode })
            .await
            .unwrap();
        assert_eq!(load_contacts_settings(&db).await.unwrap().caller_name, mode);
    }
    // Un solo documento, con l'id atteso.
    let count = db
        .collection::<Document>("tenant_settings")
        .count_documents(doc! { "_id": CONTACTS_SETTINGS_ID })
        .await
        .unwrap();
    assert_eq!(count, 1);
}
