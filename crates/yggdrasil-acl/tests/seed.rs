mod common;

use yggdrasil_acl::{Level, Module, SEED_MIGRATIONS};
use yggdrasil_db::{TenantSlug, apply_pending};

#[tokio::test]
async fn seeds_tenant_admin_and_privacy_admin() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());

    apply_pending(&db, &SEED_MIGRATIONS).await.unwrap();

    let coll = db.collection::<yggdrasil_acl::Role>("roles");
    let tenant_admin = coll
        .find_one(mongodb::bson::doc! { "_id": "tenant-admin" })
        .await
        .unwrap()
        .expect("tenant-admin deve esistere dopo il seed");
    let privacy_admin = coll
        .find_one(mongodb::bson::doc! { "_id": "privacy-admin" })
        .await
        .unwrap()
        .expect("privacy-admin deve esistere dopo il seed");

    assert!(tenant_admin.is_system);
    assert_eq!(tenant_admin.level_for(Module::Extensions), Level::Scrittura);
    assert_eq!(
        tenant_admin.level_for(Module::CallRecordings),
        Level::Nessuno
    );
    assert_eq!(tenant_admin.level_for(Module::PersonalData), Level::Nessuno);

    assert!(privacy_admin.is_system);
    assert_eq!(
        privacy_admin.level_for(Module::CallRecordings),
        Level::Scrittura
    );
    assert_eq!(
        privacy_admin.level_for(Module::PersonalData),
        Level::Scrittura
    );
    assert_eq!(privacy_admin.level_for(Module::Extensions), Level::Nessuno);
}

#[tokio::test]
async fn seeding_twice_is_idempotent() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("beta").unwrap());

    apply_pending(&db, &SEED_MIGRATIONS).await.unwrap();
    let second = apply_pending(&db, &SEED_MIGRATIONS).await.unwrap();

    assert_eq!(second, Vec::<u32>::new());
    let count = db
        .collection::<yggdrasil_acl::Role>("roles")
        .count_documents(mongodb::bson::doc! {})
        .await
        .unwrap();
    assert_eq!(count, 2);
}
