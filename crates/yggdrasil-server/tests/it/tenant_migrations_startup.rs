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

/// Migrazione 3 degli utenti: un utente scritto da un binario precedente
/// (senza i campi nuovi) diventa attivo, locale, senza obbligo di cambio,
/// con `updated_at` uguale a `created_at`. Un valore già presente (utente
/// disattivato) resta com'è; il secondo giro non cambia nulla.
#[tokio::test]
async fn user_migration_3_backfills_fields() {
    let mongo = common::start().await;
    let ctx = &mongo.ctx;
    let empty = MigrationSet {
        owner: "nessuna",
        steps: &[],
    };
    let users_v2 = MigrationSet {
        owner: yggdrasil_auth::user::USER_MIGRATIONS.owner,
        steps: &yggdrasil_auth::user::USER_MIGRATIONS.steps[..2],
    };
    let slug = TenantSlug::parse("acme").unwrap();
    yggdrasil_db::provision_tenant(ctx, slug.clone(), "acme", &empty, &[&users_v2])
        .await
        .unwrap();
    let db = ctx.tenant(&slug);
    let users = db.collection::<mongodb::bson::Document>("users");
    let created_at = mongodb::bson::DateTime::from_millis(1_700_000_000_000);
    users
        .insert_one(doc! {
            "_id": "vecchio",
            "display_name": "Vecchio",
            "username": "vecchio",
            "password_hash": "hash",
            "created_at": created_at,
        })
        .await
        .unwrap();
    users
        .insert_one(doc! {
            "_id": "fermo",
            "display_name": "Fermo",
            "username": "fermo",
            "password_hash": "hash",
            "created_at": created_at,
            "active": false,
        })
        .await
        .unwrap();

    for _ in 0..2 {
        yggdrasil_server::migrate_tenants(ctx).await.unwrap();

        let raw = users
            .find_one(doc! { "_id": "vecchio" })
            .await
            .unwrap()
            .unwrap();
        assert!(raw.get_bool("active").unwrap(), "{raw:?}");
        assert_eq!(
            raw.get_document("auth_source")
                .unwrap()
                .get_str("kind")
                .unwrap(),
            "local"
        );
        assert!(!raw.get_bool("must_change_password").unwrap(), "{raw:?}");
        assert_eq!(raw.get_datetime("updated_at").unwrap(), &created_at);

        let user = yggdrasil_auth::user::find_user_by_id(&db, "vecchio")
            .await
            .unwrap()
            .unwrap();
        assert!(user.active);
        assert_eq!(user.auth_source, yggdrasil_auth::user::AuthSource::Local);
        assert!(!user.must_change_password);
        assert_eq!(user.updated_at, Some(created_at));
        assert_eq!(user.last_login_at, None);

        let fermo = yggdrasil_auth::user::find_user_by_id(&db, "fermo")
            .await
            .unwrap()
            .unwrap();
        assert!(!fermo.active);
    }
}

/// Livelli del modulo `module` nelle grant del ruolo `slug`.
async fn module_levels(db: &mongodb::Database, slug: &str, module: Module) -> Vec<Level> {
    db.collection::<Role>("roles")
        .find_one(doc! { "_id": slug })
        .await
        .unwrap()
        .unwrap()
        .grants
        .iter()
        .filter(|grant| grant.module == module)
        .map(|grant| grant.level)
        .collect()
}

/// Seed 9: `Users` Scrittura a `tenant-admin`, Nessuno a `privacy-admin`,
/// anche su un tenant fermo alla versione 8; il down lo toglie da ogni
/// ruolo e toglie l'indice sul nome.
#[tokio::test]
async fn seed_9_grants_users_to_tenant_admin_only() {
    let mongo = common::start().await;
    let ctx = &mongo.ctx;
    let empty = MigrationSet {
        owner: "nessuna",
        steps: &[],
    };
    let seed_v8 = MigrationSet {
        owner: SEED_MIGRATIONS.owner,
        steps: &SEED_MIGRATIONS.steps[..8],
    };
    let slug = TenantSlug::parse("acme").unwrap();
    yggdrasil_db::provision_tenant(ctx, slug.clone(), "acme", &empty, &[&seed_v8])
        .await
        .unwrap();
    let db = ctx.tenant(&slug);
    assert!(
        module_levels(&db, "tenant-admin", Module::Users)
            .await
            .is_empty()
    );

    for _ in 0..2 {
        yggdrasil_server::migrate_tenants(ctx).await.unwrap();
        assert_eq!(
            module_levels(&db, "tenant-admin", Module::Users).await,
            vec![Level::Scrittura]
        );
        assert_eq!(
            module_levels(&db, "privacy-admin", Module::Users).await,
            vec![Level::Nessuno]
        );
    }

    db.collection::<mongodb::bson::Document>("roles")
        .insert_one(doc! {
            "_id": "custom", "name": "Custom", "priority": 10, "is_system": false,
            "grants": [{ "module": "Users", "level": "Elenco" }, { "module": "Stato", "level": "Lettura" }],
        })
        .await
        .unwrap();
    yggdrasil_db::rollback_to(&db, &SEED_MIGRATIONS, 8)
        .await
        .unwrap();
    for slug in ["tenant-admin", "privacy-admin", "custom"] {
        assert!(
            module_levels(&db, slug, Module::Users).await.is_empty(),
            "{slug}"
        );
    }
    assert_eq!(
        module_levels(&db, "custom", Module::Stato).await,
        vec![Level::Lettura]
    );
    let indexes = db
        .collection::<mongodb::bson::Document>("roles")
        .list_index_names()
        .await
        .unwrap();
    assert!(!indexes.iter().any(|name| name == "name_1"), "{indexes:?}");
}

/// Dopo il seed 9 il nome di un ruolo è unico nel tenant.
#[tokio::test]
async fn role_name_unique_index() {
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
    let roles = ctx.tenant(&slug).collection::<Role>("roles");
    let role = |slug: &str| Role {
        slug: slug.to_string(),
        name: "Operatori".to_string(),
        description: Some("Centralino".to_string()),
        priority: 10,
        grants: vec![],
        is_system: false,
    };
    roles.insert_one(role("operatori")).await.unwrap();
    let error = roles.insert_one(role("operatori-bis")).await.unwrap_err();
    assert!(yggdrasil_db::is_duplicate_key_error(&error), "{error}");
}

/// Migrazione 4 degli utenti: indice unico `name_1` sulle applicazioni e
/// indice `app_id_1` sui token, anche su un tenant fermo alla versione 3;
/// il secondo giro non cambia nulla.
#[tokio::test]
async fn user_migration_4_creates_app_indexes() {
    use yggdrasil_auth::app_token::{APP_TOKENS_COLLECTION, APPLICATIONS_COLLECTION};

    let mongo = common::start().await;
    let ctx = &mongo.ctx;
    let empty = MigrationSet {
        owner: "nessuna",
        steps: &[],
    };
    let users_v3 = MigrationSet {
        owner: yggdrasil_auth::user::USER_MIGRATIONS.owner,
        steps: &yggdrasil_auth::user::USER_MIGRATIONS.steps[..3],
    };
    let slug = TenantSlug::parse("acme").unwrap();
    yggdrasil_db::provision_tenant(ctx, slug.clone(), "acme", &empty, &[&users_v3])
        .await
        .unwrap();
    let db = ctx.tenant(&slug);
    assert_eq!(yggdrasil_auth::user::USER_MIGRATIONS.steps.len(), 6);

    for _ in 0..2 {
        yggdrasil_server::migrate_tenants(ctx).await.unwrap();
        let apps = db.collection::<mongodb::bson::Document>(APPLICATIONS_COLLECTION);
        let names = apps.list_index_names().await.unwrap();
        assert!(names.iter().any(|name| name == "name_1"), "{names:?}");
        let tokens = db
            .collection::<mongodb::bson::Document>(APP_TOKENS_COLLECTION)
            .list_index_names()
            .await
            .unwrap();
        assert!(tokens.iter().any(|name| name == "app_id_1"), "{tokens:?}");
    }

    let apps = db.collection::<mongodb::bson::Document>(APPLICATIONS_COLLECTION);
    apps.insert_one(doc! { "_id": "a", "name": "Gestionale" })
        .await
        .unwrap();
    let error = apps
        .insert_one(doc! { "_id": "b", "name": "Gestionale" })
        .await
        .unwrap_err();
    assert!(yggdrasil_db::is_duplicate_key_error(&error), "{error}");

    yggdrasil_db::rollback_to(&db, &yggdrasil_auth::user::USER_MIGRATIONS, 3)
        .await
        .unwrap();
    let names = apps.list_index_names().await.unwrap();
    assert!(!names.iter().any(|name| name == "name_1"), "{names:?}");
}

/// Seed 10: `Applications` Scrittura a `tenant-admin`, Nessuno a
/// `privacy-admin`, anche su un tenant fermo alla versione 9; il down lo
/// toglie da ogni ruolo.
#[tokio::test]
async fn seed_10_grants_applications_to_tenant_admin_only() {
    let mongo = common::start().await;
    let ctx = &mongo.ctx;
    let empty = MigrationSet {
        owner: "nessuna",
        steps: &[],
    };
    let seed_v9 = MigrationSet {
        owner: SEED_MIGRATIONS.owner,
        steps: &SEED_MIGRATIONS.steps[..9],
    };
    let slug = TenantSlug::parse("acme").unwrap();
    yggdrasil_db::provision_tenant(ctx, slug.clone(), "acme", &empty, &[&seed_v9])
        .await
        .unwrap();
    let db = ctx.tenant(&slug);
    assert!(
        module_levels(&db, "tenant-admin", Module::Applications)
            .await
            .is_empty()
    );
    assert_eq!(SEED_MIGRATIONS.steps.len(), 16);

    for _ in 0..2 {
        yggdrasil_server::migrate_tenants(ctx).await.unwrap();
        assert_eq!(
            module_levels(&db, "tenant-admin", Module::Applications).await,
            vec![Level::Scrittura]
        );
        assert_eq!(
            module_levels(&db, "privacy-admin", Module::Applications).await,
            vec![Level::Nessuno]
        );
    }

    db.collection::<mongodb::bson::Document>("roles")
        .insert_one(doc! {
            "_id": "custom", "name": "Custom", "priority": 10, "is_system": false,
            "grants": [{ "module": "Applications", "level": "Elenco" }, { "module": "Users", "level": "Lettura" }],
        })
        .await
        .unwrap();
    yggdrasil_db::rollback_to(&db, &SEED_MIGRATIONS, 9)
        .await
        .unwrap();
    for slug in ["tenant-admin", "privacy-admin", "custom"] {
        assert!(
            module_levels(&db, slug, Module::Applications)
                .await
                .is_empty(),
            "{slug}"
        );
    }
    assert_eq!(
        module_levels(&db, "custom", Module::Users).await,
        vec![Level::Lettura]
    );
    assert_eq!(
        module_levels(&db, "tenant-admin", Module::Users).await,
        vec![Level::Scrittura]
    );
}

/// Il portafoglio credenziali (`VAULT_MIGRATIONS`) arriva a ogni tenant
/// all'avvio: gli indici di `vault_secrets` ci sono, anche dopo un secondo
/// giro, e `down` li toglie.
#[tokio::test]
async fn startup_applies_vault_migrations_to_every_tenant() {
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
    let secrets = db.collection::<mongodb::bson::Document>("vault_secrets");

    for _ in 0..2 {
        yggdrasil_server::migrate_tenants(ctx).await.unwrap();
        let names = secrets.list_index_names().await.unwrap();
        for expected in ["name_lower_1", "created_at_-1__id_-1"] {
            assert!(names.iter().any(|name| name == expected), "{names:?}");
        }
    }

    // Il nome è unico senza distinzione di maiuscole (`name_lower`).
    secrets
        .insert_one(doc! { "name_lower": "crm", "created_at": mongodb::bson::DateTime::now() })
        .await
        .unwrap();
    assert!(
        secrets
            .insert_one(doc! { "name_lower": "crm", "created_at": mongodb::bson::DateTime::now() })
            .await
            .is_err()
    );

    yggdrasil_db::rollback_to(&db, &yggdrasil_vault::VAULT_MIGRATIONS, 0)
        .await
        .unwrap();
    let names = secrets.list_index_names().await.unwrap();
    assert!(
        !names.iter().any(|name| name == "name_lower_1"),
        "{names:?}"
    );
}
