//! Contatti personali e legame utente-interno (Fase 3, pezzo 7): migrazione
//! 19 e scelte personali. Con MongoDB: sotto `flock`.

mod common;

use futures::TryStreamExt;
use mongodb::bson::{Document, doc};
use yggdrasil_db::{TenantSlug, apply_pending, rollback_to};
use yggdrasil_telephony::TELEPHONY_MIGRATIONS;
use yggdrasil_telephony::contacts::{
    PERSONAL_CONTACTS_COLLECTION, PERSONAL_SETTINGS_COLLECTION, PersonalSettings,
};

async fn tenant(mongo: &common::TestMongo) -> mongodb::Database {
    let db = mongo.ctx.tenant(&TenantSlug::parse("personale").unwrap());
    apply_pending(&db, &TELEPHONY_MIGRATIONS).await.unwrap();
    db
}

async fn indexes(db: &mongodb::Database, collection: &str) -> Vec<(String, Document, Document)> {
    db.collection::<Document>(collection)
        .list_indexes()
        .await
        .unwrap()
        .map_ok(|index| {
            let options = index.options.unwrap_or_default();
            let partial = options.partial_filter_expression.unwrap_or_default();
            (options.name.unwrap_or_default(), index.keys, partial)
        })
        .try_collect()
        .await
        .unwrap()
}

#[tokio::test]
async fn migration_19_up_creates_indexes_and_down_drops_data() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;

    let personal = indexes(&db, PERSONAL_CONTACTS_COLLECTION).await;
    let keys_of = |name: &str| {
        personal
            .iter()
            .find(|(n, _, _)| n == name)
            .map(|i| i.1.clone())
    };
    assert_eq!(
        keys_of("owner_1_numbers.key_1"),
        Some(doc! { "owner": 1, "numbers.key": 1 })
    );
    assert_eq!(
        keys_of("owner_1_sort_key_1__id_1"),
        Some(doc! { "owner": 1, "sort_key": 1, "_id": 1 })
    );
    let link = indexes(&db, "extensions").await;
    let user_index = link.iter().find(|(n, _, _)| n == "user_id_1").unwrap();
    assert_eq!(user_index.1, doc! { "user_id": 1 });
    assert_eq!(user_index.2, doc! { "user_id": { "$type": "string" } });

    // Unico e parziale: due interni senza `user_id` convivono, due con lo
    // stesso no.
    let extensions = db.collection::<Document>("extensions");
    extensions
        .insert_many([doc! { "_id": "100" }, doc! { "_id": "101" }])
        .await
        .unwrap();
    extensions
        .insert_one(doc! { "_id": "102", "user_id": "u1" })
        .await
        .unwrap();
    assert!(
        extensions
            .insert_one(doc! { "_id": "103", "user_id": "u1" })
            .await
            .is_err()
    );

    // Dati scritti con la migrazione su.
    db.collection::<Document>(PERSONAL_CONTACTS_COLLECTION)
        .insert_one(doc! { "owner": "u1", "first_name": "Mario" })
        .await
        .unwrap();
    db.collection::<Document>(PERSONAL_SETTINGS_COLLECTION)
        .insert_one(doc! { "_id": "u1", "caller_name": false })
        .await
        .unwrap();

    rollback_to(&db, &TELEPHONY_MIGRATIONS, 18).await.unwrap();
    let names = db.list_collection_names().await.unwrap();
    assert!(!names.contains(&PERSONAL_CONTACTS_COLLECTION.to_string()));
    assert!(!names.contains(&PERSONAL_SETTINGS_COLLECTION.to_string()));
    assert!(
        indexes(&db, "extensions")
            .await
            .iter()
            .all(|(n, _, _)| n != "user_id_1")
    );
    assert_eq!(
        extensions
            .count_documents(doc! { "user_id": { "$exists": true } })
            .await
            .unwrap(),
        0
    );
    // Gli interni restano.
    assert_eq!(extensions.count_documents(doc! {}).await.unwrap(), 3);

    // Di nuovo su: gli indici tornano.
    let applied = apply_pending(&db, &TELEPHONY_MIGRATIONS).await.unwrap();
    assert_eq!(applied, vec![19]);
    assert!(
        indexes(&db, "extensions")
            .await
            .iter()
            .any(|(n, _, _)| n == "user_id_1")
    );
}

#[tokio::test]
async fn settings_absent_is_caller_name_true() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    let settings = yggdrasil_telephony::contacts::load_personal_settings(&db, "u1")
        .await
        .unwrap();
    assert_eq!(settings, PersonalSettings { caller_name: true });
}
