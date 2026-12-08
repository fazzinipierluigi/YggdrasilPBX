//! All'avvio in modalità normale le migrazioni ACL dei tenant
//! (`yggdrasil_acl::SEED_MIGRATIONS`, oggi fino alla versione 3; la 2 aggiunge il modulo
//! `Stato`) si applicano a OGNI tenant esistente, attivo o sospeso: un tenant
//! creato da un binario precedente (ruoli della versione 1) riceve la grant
//! `Stato: Lettura` su `tenant-admin` senza passare dal provisioning.

use crate::common;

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
            &[&seed_v1()],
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

/// Un tenant creato da un binario senza le migrazioni di telefonia (trunk
/// senza `auth_mode`, nessun indice delle rotte) le riceve all'avvio.
#[tokio::test]
async fn startup_applies_telephony_migrations_to_legacy_tenants() {
    let mongo = common::start().await;
    let ctx = &mongo.ctx;
    let empty = MigrationSet {
        owner: "nessuna",
        steps: &[],
    };
    let slug = TenantSlug::parse("acme").unwrap();
    yggdrasil_db::provision_tenant(ctx, slug.clone(), "acme", &empty, &[&SEED_MIGRATIONS])
        .await
        .unwrap();
    let db = ctx.tenant(&slug);
    db.collection::<mongodb::bson::Document>("trunks")
        .insert_one(doc! {
            "_id": "vecchio",
            "display_name": "Vecchio",
            "host": "sip.provider.test",
            "port": 5060,
            "username": "u",
            "password": "p",
            "created_at": mongodb::bson::DateTime::now(),
        })
        .await
        .unwrap();

    for _ in 0..2 {
        // Il secondo giro è idempotente: nessun errore, stesso stato.
        yggdrasil_server::migrate_tenants(ctx).await.unwrap();

        let trunk = db
            .collection::<mongodb::bson::Document>("trunks")
            .find_one(doc! { "_id": "vecchio" })
            .await
            .unwrap()
            .unwrap();
        assert_eq!(trunk.get_str("auth_mode").unwrap(), "registration");

        let outbound = db
            .collection::<mongodb::bson::Document>("outbound_routes")
            .list_index_names()
            .await
            .unwrap();
        assert!(
            outbound.iter().any(|name| name == "priority_1"),
            "{outbound:?}"
        );
        let inbound = db
            .collection::<mongodb::bson::Document>("inbound_routes")
            .list_index_names()
            .await
            .unwrap();
        assert!(
            inbound.iter().any(|name| name == "trunk_1_did_1"),
            "{inbound:?}"
        );
    }
}

/// Prima della preferenza facoltativa `create_user` scriveva sempre
/// `cdr_path_view: "timeline"`: quel valore non era una scelta. L'avvio lo
/// toglie (l'utente segue il default del tenant); `"table"` resta, perché è
/// certamente una scelta. Il secondo giro non cambia nulla.
#[tokio::test]
async fn startup_clears_the_legacy_timeline_path_view() {
    let mongo = common::start().await;
    let ctx = &mongo.ctx;
    let empty = MigrationSet {
        owner: "nessuna",
        steps: &[],
    };
    let slug = TenantSlug::parse("acme").unwrap();
    yggdrasil_db::provision_tenant(ctx, slug.clone(), "acme", &empty, &[&SEED_MIGRATIONS])
        .await
        .unwrap();
    let db = ctx.tenant(&slug);
    let users = db.collection::<mongodb::bson::Document>("users");
    for (id, view) in [("linea", "timeline"), ("tabella", "table")] {
        users
            .insert_one(doc! {
                "_id": id,
                "display_name": id,
                "username": id,
                "password_hash": "hash",
                "created_at": mongodb::bson::DateTime::now(),
                "cdr_path_view": view,
            })
            .await
            .unwrap();
    }

    for _ in 0..2 {
        yggdrasil_server::migrate_tenants(ctx).await.unwrap();

        let linea = users
            .find_one(doc! { "_id": "linea" })
            .await
            .unwrap()
            .unwrap();
        assert!(!linea.contains_key("cdr_path_view"), "{linea:?}");
        let tabella = users
            .find_one(doc! { "_id": "tabella" })
            .await
            .unwrap()
            .unwrap();
        assert_eq!(tabella.get_str("cdr_path_view").unwrap(), "table");
    }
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

/// Indice TTL del registro chiamate: durata in secondi, `None` se manca.
async fn ttl_seconds(db: &mongodb::Database) -> Option<u64> {
    use futures::TryStreamExt;
    db.collection::<mongodb::bson::Document>("cdr")
        .list_indexes()
        .await
        .unwrap()
        .try_collect::<Vec<_>>()
        .await
        .unwrap()
        .into_iter()
        .find(|index| index.options.as_ref().and_then(|o| o.name.as_deref()) == Some("ended_at_1"))
        .and_then(|index| index.options.and_then(|o| o.expire_after))
        .map(|expire| expire.as_secs())
}

/// Cambiare la conservazione cancella e ricrea l'indice TTL: se la
/// creazione fallisce l'indice resta assente. All'avvio la conservazione
/// salvata nelle impostazioni si riallinea su ogni tenant; un indice già
/// giusto resta com'è.
#[tokio::test]
async fn startup_restores_a_missing_cdr_ttl_index() {
    let mongo = common::start().await;
    let ctx = &mongo.ctx;
    let empty = MigrationSet {
        owner: "nessuna",
        steps: &[],
    };
    let slug = TenantSlug::parse("acme").unwrap();
    yggdrasil_db::provision_tenant(
        ctx,
        slug.clone(),
        "acme",
        &empty,
        &[&yggdrasil_telephony::TELEPHONY_MIGRATIONS],
    )
    .await
    .unwrap();
    let db = ctx.tenant(&slug);
    yggdrasil_telephony::settings::update_settings(
        &db,
        &yggdrasil_telephony::settings::TenantSettings {
            cdr_retention_months: 6,
            ..Default::default()
        },
    )
    .await
    .unwrap();
    db.collection::<mongodb::bson::Document>("cdr")
        .drop_index("ended_at_1")
        .await
        .unwrap();
    assert_eq!(ttl_seconds(&db).await, None);

    for _ in 0..2 {
        yggdrasil_server::reconcile_cdr_retention(ctx).await;
        assert_eq!(ttl_seconds(&db).await, Some(6 * 30 * 86_400));
    }
}
