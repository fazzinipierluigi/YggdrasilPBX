//! Directory per i telefoni (Fase 3, pezzo 8): migrazione 20, impostazioni,
//! elenchi e accesso registrato sul telefono. Con MongoDB.

use crate::common;

use mongodb::bson::{Bson, Document, doc};
use yggdrasil_db::{TenantSlug, apply_pending, rollback_to};
use yggdrasil_telephony::TELEPHONY_MIGRATIONS;
use yggdrasil_telephony::contacts::PERSONAL_SETTINGS_COLLECTION;
use yggdrasil_telephony::provisioning::directory::DIRECTORY_SETTINGS_ID;
use yggdrasil_telephony::provisioning::{
    PHONE_KEY_TEMPLATES_COLLECTION, PHONES_COLLECTION, PROVISIONING_COLLECTION, SETTINGS_ID,
};

async fn tenant(mongo: &common::TestMongo) -> mongodb::Database {
    let db = mongo.ctx.tenant(&TenantSlug::parse("rubrica-tel").unwrap());
    apply_pending(&db, &TELEPHONY_MIGRATIONS).await.unwrap();
    db
}

fn key(index: i32, kind: Document) -> Document {
    doc! { "module": 0, "index": index, "kind": kind, "label": Bson::Null }
}

fn keys() -> Vec<Document> {
    vec![
        key(1, doc! { "type": "line", "line": 1 }),
        key(2, doc! { "type": "directory" }),
        key(3, doc! { "type": "blf", "extension": "101" }),
    ]
}

/// Tipi dei tasti di un documento, nell'ordine.
fn key_types(document: &Document) -> Vec<String> {
    document
        .get_array("keys")
        .unwrap()
        .iter()
        .map(|k| {
            k.as_document()
                .unwrap()
                .get_document("kind")
                .unwrap()
                .get_str("type")
                .unwrap()
                .to_string()
        })
        .collect()
}

#[tokio::test]
async fn migration_20_up_is_noop_and_down_cleans() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    let phones = db.collection::<Document>(PHONES_COLLECTION);
    let templates = db.collection::<Document>(PHONE_KEY_TEMPLATES_COLLECTION);
    let provisioning = db.collection::<Document>(PROVISIONING_COLLECTION);
    let personal = db.collection::<Document>(PERSONAL_SETTINGS_COLLECTION);

    // `up` non scrive: si torna a 19 e si riapplica la 20 su dati del pezzo 7.
    rollback_to(&db, &TELEPHONY_MIGRATIONS, 19).await.unwrap();
    phones
        .insert_one(doc! { "_id": "805ec0aa1601", "vendor": "yealink", "keys": keys() })
        .await
        .unwrap();
    personal
        .insert_one(doc! { "_id": "u1", "caller_name": false })
        .await
        .unwrap();
    let before: Vec<Document> = {
        use futures::TryStreamExt;
        phones
            .find(doc! {})
            .await
            .unwrap()
            .try_collect()
            .await
            .unwrap()
    };
    let applied = apply_pending(&db, &TELEPHONY_MIGRATIONS).await.unwrap();
    assert_eq!(applied, vec![20]);
    let after: Vec<Document> = {
        use futures::TryStreamExt;
        phones
            .find(doc! {})
            .await
            .unwrap()
            .try_collect()
            .await
            .unwrap()
    };
    assert_eq!(after, before);
    assert_eq!(
        personal
            .find_one(doc! { "_id": "u1" })
            .await
            .unwrap()
            .unwrap(),
        doc! { "_id": "u1", "caller_name": false }
    );
    assert!(
        provisioning
            .find_one(doc! { "_id": DIRECTORY_SETTINGS_ID })
            .await
            .unwrap()
            .is_none()
    );

    // Dati scritti dal pezzo 8.
    phones
        .update_one(
            doc! { "_id": "805ec0aa1601" },
            doc! { "$set": {
                "last_directory": { "at": mongodb::bson::DateTime::now(), "ip": "192.0.2.10",
                    "format": "yealink", "scheme": "https", "entries": 3,
                    "truncated": false, "search": false, "unchanged": false },
                "last_personal": { "at": mongodb::bson::DateTime::now(), "ip": "192.0.2.10",
                    "user_id": "u1", "entries": 2 },
            } },
        )
        .await
        .unwrap();
    phones
        .insert_one(doc! { "_id": "805ec0aa1602", "vendor": "yealink" })
        .await
        .unwrap();
    templates
        .insert_one(doc! { "_id": "yealink/T54W", "keys": keys(),
        "updated_at": mongodb::bson::DateTime::now() })
        .await
        .unwrap();
    provisioning
        .insert_one(doc! { "_id": DIRECTORY_SETTINGS_ID, "enabled": true })
        .await
        .unwrap();
    provisioning
        .insert_one(doc! { "_id": SETTINGS_ID, "token": "t", "resync_min": 60 })
        .await
        .unwrap();
    personal
        .update_one(
            doc! { "_id": "u1" },
            doc! { "$set": { "phone_directory": true } },
        )
        .await
        .unwrap();

    rollback_to(&db, &TELEPHONY_MIGRATIONS, 19).await.unwrap();

    let phone = phones
        .find_one(doc! { "_id": "805ec0aa1601" })
        .await
        .unwrap()
        .unwrap();
    assert!(!phone.contains_key("last_directory"));
    assert!(!phone.contains_key("last_personal"));
    assert_eq!(key_types(&phone), vec!["line", "blf"]);
    // Un telefono senza tasti resta com'è.
    assert_eq!(
        phones
            .find_one(doc! { "_id": "805ec0aa1602" })
            .await
            .unwrap()
            .unwrap(),
        doc! { "_id": "805ec0aa1602", "vendor": "yealink" }
    );
    let template = templates
        .find_one(doc! { "_id": "yealink/T54W" })
        .await
        .unwrap()
        .unwrap();
    assert_eq!(key_types(&template), vec!["line", "blf"]);
    assert!(
        provisioning
            .find_one(doc! { "_id": DIRECTORY_SETTINGS_ID })
            .await
            .unwrap()
            .is_none()
    );
    // Le impostazioni del pezzo 1 restano.
    assert!(
        provisioning
            .find_one(doc! { "_id": SETTINGS_ID })
            .await
            .unwrap()
            .is_some()
    );
    assert_eq!(
        personal
            .find_one(doc! { "_id": "u1" })
            .await
            .unwrap()
            .unwrap(),
        doc! { "_id": "u1", "caller_name": false }
    );

    // Di nuovo su.
    assert_eq!(
        apply_pending(&db, &TELEPHONY_MIGRATIONS).await.unwrap(),
        vec![20]
    );
}
