//! All'avvio in modalità normale le migrazioni ACL dei tenant
//! (`yggdrasil_acl::SEED_MIGRATIONS`, oggi fino alla versione 2 con il modulo
//! `Stato`) si applicano a OGNI tenant esistente, attivo o sospeso: un tenant
//! creato da un binario precedente (ruoli della versione 1) riceve la grant
//! `Stato: Lettura` su `tenant-admin` senza passare dal provisioning.

mod common;

use mongodb::bson::doc;
use yggdrasil_acl::{Level, Module, Role, SEED_MIGRATIONS};
use yggdrasil_db::{MigrationSet, TenantDocument, TenantSlug, TenantStatus};

/// Le migrazioni ACL di un binario precedente: solo la versione 1.
fn seed_v1() -> MigrationSet {
    MigrationSet {
        owner: SEED_MIGRATIONS.owner,
        steps: &SEED_MIGRATIONS.steps[..1],
    }
}

async fn stato_level(mongo: &yggdrasil_db::MongoContext, tenant: &str) -> Option<Level> {
    let slug = TenantSlug::parse(tenant).unwrap();
    let role = mongo
        .tenant(&slug)
        .collection::<Role>("roles")
        .find_one(doc! { "_id": "tenant-admin" })
        .await
        .unwrap()
        .unwrap();
    role.grants
        .iter()
        .find(|grant| grant.module == Module::Stato)
        .map(|grant| grant.level)
}

#[tokio::test]
async fn startup_migrates_every_tenant_to_the_current_acl_seed() {
    let mongo = common::start().await;
    let ctx = &mongo.ctx;
    let empty = MigrationSet {
        owner: "nessuna",
        steps: &[],
    };
    for tenant in ["acme", "beta"] {
        yggdrasil_db::provision_tenant(
            ctx,
            TenantSlug::parse(tenant).unwrap(),
            tenant,
            &empty,
            &seed_v1(),
        )
        .await
        .unwrap();
    }
    // `beta` è sospeso: le migrazioni valgono anche per lui.
    ctx.control()
        .collection::<TenantDocument>("tenants")
        .update_one(
            doc! { "_id": "beta" },
            doc! { "$set": { "status": "suspended" } },
        )
        .await
        .unwrap();
    assert_eq!(
        yggdrasil_db::get_tenant(ctx, &TenantSlug::parse("beta").unwrap())
            .await
            .unwrap()
            .unwrap()
            .status,
        TenantStatus::Suspended
    );
    for tenant in ["acme", "beta"] {
        assert_eq!(stato_level(ctx, tenant).await, None, "{tenant} prima");
    }

    yggdrasil_server::migrate_tenants(ctx).await.unwrap();

    for tenant in ["acme", "beta"] {
        assert_eq!(
            stato_level(ctx, tenant).await,
            Some(Level::Lettura),
            "{tenant} dopo"
        );
    }
    // Idempotente: un secondo avvio non cambia nulla e non fallisce.
    yggdrasil_server::migrate_tenants(ctx).await.unwrap();
    assert_eq!(stato_level(ctx, "acme").await, Some(Level::Lettura));
}

/// MongoDB che non risponde: errore (il chiamante ferma l'avvio), non panic.
#[tokio::test]
async fn startup_migration_reports_an_unreachable_mongodb() {
    let ctx =
        yggdrasil_db::MongoContext::connect("mongodb://127.0.0.1:1/?serverSelectionTimeoutMS=300")
            .await
            .unwrap();
    assert!(yggdrasil_server::migrate_tenants(&ctx).await.is_err());
}
