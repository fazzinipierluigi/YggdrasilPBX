//! Collezione `scripts` su un MongoDB del pool di test (spec degli script,
//! §21). Il CRUD arriva nel Task 4; qui la migrazione 2.

use mongodb::Database;
use mongodb::bson::{Document, doc};
use yggdrasil_db::{MongoContext, TenantSlug, apply_pending, rollback_to};
use yggdrasil_heimdall::HEIMDALL_MIGRATIONS;
use yggdrasil_heimdall::scripts::{SCRIPTS_COLLECTION, SCRIPTS_NAME_INDEX};

struct Fixture {
    db: Database,
    // Dopo il client: il lucchetto dell'istanza si libera per ultimo.
    _ctx: MongoContext,
    _lease: yggdrasil_testkit::MongoLease,
}

async fn fixture() -> Fixture {
    let lease = yggdrasil_testkit::mongo().await;
    let ctx = MongoContext::connect(lease.uri()).await.unwrap();
    let db = ctx.tenant(&TenantSlug::parse("acme").unwrap());
    Fixture {
        db,
        _ctx: ctx,
        _lease: lease,
    }
}

async fn index_names(db: &Database) -> Vec<String> {
    db.collection::<Document>(SCRIPTS_COLLECTION)
        .list_index_names()
        .await
        .unwrap_or_default()
}

/// La migrazione 2 crea l'indice unico `name_1` (due script con lo stesso
/// nome non si scrivono); `down` lo toglie e si può ripetere.
#[tokio::test]
async fn migration_2_up_down() {
    let fixture = fixture().await;
    let db = &fixture.db;
    let applied = apply_pending(db, &HEIMDALL_MIGRATIONS).await.unwrap();
    assert_eq!(applied, vec![1, 2]);
    assert!(
        index_names(db)
            .await
            .contains(&SCRIPTS_NAME_INDEX.to_string())
    );

    let scripts = db.collection::<Document>(SCRIPTS_COLLECTION);
    scripts.insert_one(doc! { "name": "crm" }).await.unwrap();
    assert!(scripts.insert_one(doc! { "name": "crm" }).await.is_err());

    rollback_to(db, &HEIMDALL_MIGRATIONS, 1).await.unwrap();
    assert!(
        !index_names(db)
            .await
            .contains(&SCRIPTS_NAME_INDEX.to_string())
    );
    scripts.insert_one(doc! { "name": "crm" }).await.unwrap();
    scripts.delete_many(doc! {}).await.unwrap();

    rollback_to(db, &HEIMDALL_MIGRATIONS, 1).await.unwrap();
    assert_eq!(
        apply_pending(db, &HEIMDALL_MIGRATIONS).await.unwrap(),
        vec![2]
    );
    assert!(
        index_names(db)
            .await
            .contains(&SCRIPTS_NAME_INDEX.to_string())
    );
}
