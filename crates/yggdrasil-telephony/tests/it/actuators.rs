//! Prove degli attuatori in telephony (numeri, passi, riferimenti, dialplan):
//! il resto arriva con il Task 4 del piano
//! `2026-12-17-phase5-engine-actuators.md`. Per ora la migrazione 21 e il
//! documento. Con MongoDB.

use crate::common;

use futures::TryStreamExt;
use mongodb::bson::{Document, doc};
use yggdrasil_db::{TenantSlug, apply_pending, rollback_to};
use yggdrasil_telephony::TELEPHONY_MIGRATIONS;
use yggdrasil_telephony::actuator::ACTUATORS_COLLECTION;

/// Indici della collezione: nome, chiavi, unico.
async fn indexes(db: &mongodb::Database) -> Vec<(String, Document, bool)> {
    let models: Vec<mongodb::IndexModel> = db
        .collection::<Document>(ACTUATORS_COLLECTION)
        .list_indexes()
        .await
        .unwrap()
        .try_collect()
        .await
        .unwrap();
    models
        .into_iter()
        .map(|model| {
            let options = model.options.unwrap_or_default();
            (
                options.name.unwrap_or_default(),
                model.keys,
                options.unique.unwrap_or(false),
            )
        })
        .collect()
}

/// Versione 21: indici unici `number` e `name_lower`; `down` li toglie e i
/// documenti restano; di nuovo su li rimette.
#[tokio::test]
async fn migration_21_up_creates_unique_indexes_and_down_drops_them() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("attuatori").unwrap());
    apply_pending(&db, &TELEPHONY_MIGRATIONS).await.unwrap();
    assert!(
        TELEPHONY_MIGRATIONS
            .steps
            .iter()
            .any(|step| step.version == 21)
    );

    let found = indexes(&db).await;
    for (name, keys) in [
        ("number_1", doc! { "number": 1 }),
        ("name_lower_1", doc! { "name_lower": 1 }),
    ] {
        let entry = found.iter().find(|entry| entry.0 == name);
        assert_eq!(entry.map(|entry| entry.1.clone()), Some(keys), "{name}");
        assert_eq!(entry.map(|entry| entry.2), Some(true), "{name}");
    }

    let actuators = db.collection::<Document>(ACTUATORS_COLLECTION);
    actuators
        .insert_one(doc! { "number": "600", "name_lower": "cancello" })
        .await
        .unwrap();
    assert!(
        actuators
            .insert_one(doc! { "number": "600", "name_lower": "altro" })
            .await
            .is_err()
    );
    assert!(
        actuators
            .insert_one(doc! { "number": "601", "name_lower": "cancello" })
            .await
            .is_err()
    );

    rollback_to(&db, &TELEPHONY_MIGRATIONS, 20).await.unwrap();
    let after = indexes(&db).await;
    assert!(after.iter().all(|entry| entry.0 == "_id_"), "{after:?}");
    assert_eq!(actuators.count_documents(doc! {}).await.unwrap(), 1);

    assert_eq!(
        apply_pending(&db, &TELEPHONY_MIGRATIONS).await.unwrap(),
        vec![21]
    );
    assert_eq!(indexes(&db).await.len(), 3);
}
