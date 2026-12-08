//! Catalogo delle collezioni, dump e scrittura dei database per il backup.

use crate::common;

use std::collections::BTreeMap;
use std::io::Cursor;

use futures::TryStreamExt;
use mongodb::bson::{Binary, DateTime, Decimal128, Document, doc, oid::ObjectId};
use mongodb::{Client, Database};
use yggdrasil_db::{TenantSlug, apply_pending};
use yggdrasil_server::backup::catalog::{
    CONTROL_EXCLUDED, CONTROL_INCLUDED, Classification, DbKind, TENANT_EXCLUDED, TENANT_INCLUDED,
    classify,
};
use yggdrasil_server::backup::manifest::CollectionEntry;
use yggdrasil_server::backup::mongo::{
    BackupDbError, drop_temp_database, dump_database, known_migrations, migrations_of,
    swap_collection, unknown_migrations, write_collection,
};

/// Esegue il dump in memoria: percorso -> byte concatenati.
async fn dump_all(
    db: &Database,
    kind: DbKind,
) -> (Vec<CollectionEntry>, BTreeMap<String, Vec<u8>>) {
    let mut files: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    let entries = dump_database(db, kind, &mut |path, bytes| {
        files.entry(path.to_string()).or_default().extend(bytes);
        Ok(())
    })
    .await
    .unwrap();
    (entries, files)
}

async fn all_docs(db: &Database, name: &str) -> Vec<Document> {
    db.collection::<Document>(name)
        .find(doc! {})
        .sort(doc! { "_id": 1 })
        .await
        .unwrap()
        .try_collect()
        .await
        .unwrap()
}

/// La copertura riguarda le collezioni create dalle migrazioni; quelle create
/// a runtime dai servizi, se non classificate, finiscono nel backup con un avviso.
#[tokio::test]
async fn every_collection_is_classified_exactly_once() {
    let mongo = common::start().await;
    let ctx = &mongo.ctx;
    let control = ctx.control();
    apply_pending(
        &control,
        &yggdrasil_auth::platform_admin::PLATFORM_ADMIN_MIGRATIONS,
    )
    .await
    .unwrap();
    apply_pending(
        &control,
        &yggdrasil_telephony::security::SECURITY_MIGRATIONS,
    )
    .await
    .unwrap();
    apply_pending(
        &control,
        &yggdrasil_telephony::provisioning::FIRMWARE_MIGRATIONS,
    )
    .await
    .unwrap();
    let tenant = ctx.tenant(&TenantSlug::parse("acme").unwrap());
    for set in [
        &yggdrasil_acl::SEED_MIGRATIONS,
        &yggdrasil_telephony::TELEPHONY_MIGRATIONS,
        &yggdrasil_auth::user::USER_MIGRATIONS,
    ] {
        apply_pending(&tenant, set).await.unwrap();
    }
    // Un documento in ogni collezione nota, per farle esistere tutte.
    for name in CONTROL_INCLUDED.iter().chain(CONTROL_EXCLUDED) {
        control
            .collection::<Document>(name)
            .insert_one(doc! { "_id": "prova" })
            .await
            .ok();
    }
    for name in TENANT_INCLUDED.iter().chain(TENANT_EXCLUDED) {
        tenant
            .collection::<Document>(name)
            .insert_one(doc! { "_id": "prova" })
            .await
            .ok();
    }
    // Le collezioni create a runtime (non dalle migrazioni) vanno classificate anche loro.
    for name in [
        yggdrasil_telephony::provisioning::PHONE_KEY_TEMPLATES_COLLECTION,
        yggdrasil_telephony::provisioning::file_templates::PHONE_FILE_TEMPLATES_COLLECTION,
        yggdrasil_telephony::contacts::CONTACTS_COLLECTION,
        yggdrasil_telephony::contacts::PERSONAL_CONTACTS_COLLECTION,
        yggdrasil_telephony::contacts::PERSONAL_SETTINGS_COLLECTION,
    ] {
        tenant
            .collection::<Document>(name)
            .insert_one(doc! { "_id": "prova" })
            .await
            .ok();
        assert_eq!(classify(DbKind::Tenant, name), Classification::Included);
    }
    control
        .collection::<Document>(yggdrasil_telephony::provisioning::FIRMWARE_COLLECTION)
        .insert_one(doc! { "_id": "prova" })
        .await
        .ok();
    assert_eq!(
        classify(
            DbKind::Control,
            yggdrasil_telephony::provisioning::FIRMWARE_COLLECTION
        ),
        Classification::Excluded
    );
    for (db, kind, included, excluded) in [
        (
            &control,
            DbKind::Control,
            CONTROL_INCLUDED,
            CONTROL_EXCLUDED,
        ),
        (&tenant, DbKind::Tenant, TENANT_INCLUDED, TENANT_EXCLUDED),
    ] {
        for name in db.list_collection_names().await.unwrap() {
            let hits = usize::from(included.contains(&name.as_str()))
                + usize::from(excluded.contains(&name.as_str()));
            assert_eq!(hits, 1, "{} deve stare in un solo elenco", name);
            assert_ne!(classify(kind, &name), Classification::Unknown);
        }
        for name in included.iter().chain(excluded) {
            assert!(!(included.contains(name) && excluded.contains(name)));
        }
    }
}

#[tokio::test]
async fn unknown_collection_is_included_with_a_warning() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());
    db.collection::<Document>("misteriosa")
        .insert_one(doc! { "_id": 1 })
        .await
        .unwrap();
    db.collection::<Document>("cdr")
        .insert_one(doc! { "_id": 1 })
        .await
        .unwrap();
    assert_eq!(
        classify(DbKind::Tenant, "misteriosa"),
        Classification::Unknown
    );
    let (entries, files) = dump_all(&db, DbKind::Tenant).await;
    let names: Vec<_> = entries
        .iter()
        .filter(|e| !e.only_indexes)
        .map(|e| e.name.as_str())
        .collect();
    assert_eq!(names, ["misteriosa"]);
    assert!(files.contains_key("mongo/tenant_acme/misteriosa.bson"));
    // L'esclusa resta senza documenti: nel manifesto ci sono solo i suoi indici.
    let cdr = entries.iter().find(|e| e.name == "cdr").unwrap();
    assert!(cdr.only_indexes && cdr.documents == 0);
    assert!(!files.contains_key("mongo/tenant_acme/cdr.bson"));
}

#[tokio::test]
async fn dump_and_write_round_trip_documents_and_indexes() {
    let mongo = common::start().await;
    let src = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());
    let coll = src.collection::<Document>("extensions");
    let docs: Vec<Document> = (0..2500)
        .map(|i| {
            doc! {
                "_id": ObjectId::new(),
                "number": format!("n{i:05}"),
                "when": DateTime::now(),
                "price": "12.50".parse::<Decimal128>().unwrap(),
                "blob": Binary { subtype: mongodb::bson::spec::BinarySubtype::Generic, bytes: vec![0, 1, 2, i as u8] },
                "expires": DateTime::now(),
            }
        })
        .collect();
    coll.insert_many(&docs).await.unwrap();
    src.run_command(doc! { "createIndexes": "extensions", "indexes": [
        { "key": { "number": 1 }, "name": "number_unico", "unique": true },
        { "key": { "expires": 1 }, "name": "expires_ttl", "expireAfterSeconds": 86400 },
        { "key": { "number": 1, "when": 1 }, "name": "parziale", "partialFilterExpression": { "number": { "$gt": "n00100" } } },
        { "key": { "number": 1, "price": 1 }, "name": "collazione", "collation": { "locale": "it" } },
    ]})
    .await
    .unwrap();

    let (entries, files) = dump_all(&src, DbKind::Tenant).await;
    assert_eq!(entries.len(), 1);
    let entry = &entries[0];
    assert_eq!(entry.documents, 2500);
    assert_eq!(entry.indexes.len(), 4);

    let dst = mongo.ctx.tenant(&TenantSlug::parse("beta").unwrap());
    let bytes = &files["mongo/tenant_acme/extensions.bson"];
    let written = write_collection(&dst, entry, &mut Cursor::new(bytes.clone()))
        .await
        .unwrap();
    assert_eq!(written, 2500);
    assert_eq!(
        all_docs(&dst, "extensions").await,
        all_docs(&src, "extensions").await
    );

    let key = |d: &Document| {
        (
            d.get_str("name").unwrap().to_string(),
            d.get_document("key").unwrap().clone(),
            d.get_bool("unique").ok(),
            d.get_i32("expireAfterSeconds").ok(),
            d.get_document("partialFilterExpression").ok().cloned(),
            d.get_document("collation")
                .ok()
                .and_then(|c| c.get_str("locale").ok().map(str::to_string)),
        )
    };
    let (dst_entries, _) = dump_all(&dst, DbKind::Tenant).await;
    let a: Vec<_> = entry.indexes.iter().map(key).collect();
    let b: Vec<_> = dst_entries[0].indexes.iter().map(key).collect();
    assert_eq!(a, b);
}

#[tokio::test]
async fn write_refuses_when_document_count_differs() {
    let mongo = common::start().await;
    let src = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());
    src.collection::<Document>("users")
        .insert_many([doc! { "_id": 1 }, doc! { "_id": 2 }])
        .await
        .unwrap();
    let (mut entries, files) = dump_all(&src, DbKind::Tenant).await;
    entries[0].documents = 3;
    let dst = mongo.ctx.tenant(&TenantSlug::parse("beta").unwrap());
    let bytes = files["mongo/tenant_acme/users.bson"].clone();
    let err = write_collection(&dst, &entries[0], &mut Cursor::new(bytes))
        .await
        .unwrap_err();
    assert!(matches!(
        err,
        BackupDbError::CountMismatch {
            expected: 3,
            found: 2,
            ..
        }
    ));
}

#[tokio::test]
async fn platform_config_security_runtime_is_never_dumped() {
    let mongo = common::start().await;
    let control = mongo.ctx.control();
    control
        .collection::<Document>("platform_config")
        .insert_many([
            doc! { "_id": "security", "x": 1 },
            doc! { "_id": "security_runtime", "x": 2 },
        ])
        .await
        .unwrap();
    let (entries, files) = dump_all(&control, DbKind::Control).await;
    assert_eq!(entries[0].documents, 1);
    let bytes = &files["mongo/yggdrasil_control/platform_config.bson"];
    let d = Document::from_reader(&mut Cursor::new(bytes)).unwrap();
    assert_eq!(d.get_str("_id").unwrap(), "security");
}

#[tokio::test]
async fn unknown_migration_is_reported_by_name() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());
    apply_pending(&db, &yggdrasil_acl::SEED_MIGRATIONS)
        .await
        .unwrap();
    let applied = migrations_of(&db).await.unwrap();
    assert!(!applied.is_empty());
    let known = known_migrations();
    assert!(unknown_migrations(&applied, &known).is_empty());

    let mut newer = applied.clone();
    newer.push("yggdrasil-acl:9999".to_string());
    assert_eq!(
        unknown_migrations(&newer, &known),
        vec!["yggdrasil-acl:9999".to_string()]
    );
    // Un insieme vuoto non conosce nulla.
    assert_eq!(unknown_migrations(&applied, &[]).len(), applied.len());
}

#[tokio::test]
async fn temp_database_is_dropped() {
    let mongo = common::start().await;
    let client: Client = mongo.ctx.control().client().clone();
    let temp = client.database("tenant_acme__ripristino");
    for name in ["a", "b"] {
        temp.collection::<Document>(name)
            .insert_one(doc! { "_id": 1 })
            .await
            .unwrap();
    }
    assert!(
        client
            .list_database_names()
            .await
            .unwrap()
            .contains(&"tenant_acme__ripristino".to_string())
    );
    drop_temp_database(&client, "tenant_acme__ripristino")
        .await
        .unwrap();
    assert!(
        !client
            .list_database_names()
            .await
            .unwrap()
            .contains(&"tenant_acme__ripristino".to_string())
    );
}

/// Il comando che cancella un intero database è negato a `readWriteAnyDatabase`
/// e i container di prova senza autenticazione non lo scoprirebbero: il modulo
/// non deve mai usarlo.
#[test]
fn module_never_drops_a_whole_database() {
    let source = include_str!("../../src/backup/mongo.rs");
    let code: String = source
        .lines()
        .filter(|l| !l.trim_start().starts_with("//"))
        .collect::<Vec<_>>()
        .join("\n");
    assert!(!code.contains("dropDatabase"));
    assert!(!code.contains("db.drop("));
    assert!(!code.contains("temp.drop("));
}

#[tokio::test]
async fn swap_collection_replaces_the_target() {
    let mongo = common::start().await;
    let client: Client = mongo.ctx.control().client().clone();
    let temp = client.database("tenant_acme__ripristino");
    let real = client.database("tenant_acme");
    temp.collection::<Document>("users")
        .insert_one(doc! { "_id": "nuovo" })
        .await
        .unwrap();
    real.collection::<Document>("users")
        .insert_one(doc! { "_id": "vecchio" })
        .await
        .unwrap();
    swap_collection(&client, "tenant_acme__ripristino", "tenant_acme", "users")
        .await
        .unwrap();
    assert_eq!(
        all_docs(&real, "users").await,
        vec![doc! { "_id": "nuovo" }]
    );
    assert!(all_docs(&temp, "users").await.is_empty());
}

#[tokio::test]
async fn write_replaces_a_same_name_index_with_different_options() {
    let mongo = common::start().await;
    let src = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());
    src.collection::<Document>("users")
        .insert_one(doc! { "_id": 1, "n": 1 })
        .await
        .unwrap();
    src.run_command(doc! { "createIndexes": "users", "indexes": [
        { "key": { "n": 1 }, "name": "n_idx", "unique": true },
    ]})
    .await
    .unwrap();
    let (entries, files) = dump_all(&src, DbKind::Tenant).await;

    let dst = mongo.ctx.tenant(&TenantSlug::parse("beta").unwrap());
    dst.collection::<Document>("users")
        .insert_one(doc! { "_id": 9, "n": 9 })
        .await
        .unwrap();
    dst.run_command(doc! { "createIndexes": "users", "indexes": [
        { "key": { "n": -1 }, "name": "n_idx" },
    ]})
    .await
    .unwrap();
    let bytes = files["mongo/tenant_acme/users.bson"].clone();
    write_collection(&dst, &entries[0], &mut Cursor::new(bytes))
        .await
        .unwrap();
    let (after, _) = dump_all(&dst, DbKind::Tenant).await;
    assert_eq!(after[0].indexes.len(), 1);
    let idx = &after[0].indexes[0];
    assert_eq!(idx.get_document("key").unwrap(), &doc! { "n": 1 });
    assert_eq!(idx.get_bool("unique"), Ok(true));
    assert_eq!(
        all_docs(&dst, "users").await,
        vec![doc! { "_id": 1, "n": 1 }]
    );
}
