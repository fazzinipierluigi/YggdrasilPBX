use crate::common;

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

/// Solo la versione 1 del seed: lo stato di un tenant creato prima del
/// modulo `Stato`.
fn seed_v1_only() -> yggdrasil_db::MigrationSet {
    seed_up_to(1)
}

/// Le versioni del seed fino a `version` compresa: lo stato di un binario
/// precedente.
fn seed_up_to(version: usize) -> yggdrasil_db::MigrationSet {
    yggdrasil_db::MigrationSet {
        owner: SEED_MIGRATIONS.owner,
        steps: &SEED_MIGRATIONS.steps[..version],
    }
}

fn stato_grants(role: &yggdrasil_acl::Role) -> Vec<Level> {
    role.grants
        .iter()
        .filter(|grant| grant.module == Module::Stato)
        .map(|grant| grant.level)
        .collect()
}

async fn role(db: &mongodb::Database, slug: &str) -> yggdrasil_acl::Role {
    db.collection::<yggdrasil_acl::Role>("roles")
        .find_one(mongodb::bson::doc! { "_id": slug })
        .await
        .unwrap()
        .unwrap_or_else(|| panic!("ruolo {slug} assente"))
}

#[tokio::test]
async fn fresh_seed_grants_stato_lettura_to_tenant_admin_only() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("gamma").unwrap());

    let applied = apply_pending(&db, &SEED_MIGRATIONS).await.unwrap();
    assert_eq!(
        applied,
        vec![
            1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18
        ]
    );

    let tenant_admin = role(&db, "tenant-admin").await;
    assert_eq!(stato_grants(&tenant_admin), vec![Level::Lettura]);
    assert_eq!(tenant_admin.level_for(Module::Stato), Level::Lettura);
    let privacy_admin = role(&db, "privacy-admin").await;
    assert_eq!(stato_grants(&privacy_admin), vec![Level::Nessuno]);
    assert_eq!(privacy_admin.level_for(Module::Stato), Level::Nessuno);
}

#[tokio::test]
async fn upgrade_from_v1_adds_stato_and_down_removes_it() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("delta").unwrap());

    apply_pending(&db, &seed_v1_only()).await.unwrap();
    let before = role(&db, "tenant-admin").await;
    assert!(stato_grants(&before).is_empty());
    assert_eq!(before.level_for(Module::Stato), Level::Nessuno);

    let applied = apply_pending(&db, &seed_up_to(2)).await.unwrap();
    assert_eq!(applied, vec![2]);
    let tenant_admin = role(&db, "tenant-admin").await;
    assert_eq!(stato_grants(&tenant_admin), vec![Level::Lettura]);
    // Le grant della versione 1 restano invariate.
    assert_eq!(
        tenant_admin
            .grants
            .iter()
            .filter(|grant| grant.module != Module::Stato)
            .copied()
            .collect::<Vec<_>>(),
        before.grants
    );
    assert_eq!(
        stato_grants(&role(&db, "privacy-admin").await),
        vec![Level::Nessuno]
    );

    yggdrasil_db::rollback_to(&db, &SEED_MIGRATIONS, 1)
        .await
        .unwrap();
    let after_down = role(&db, "tenant-admin").await;
    assert!(stato_grants(&after_down).is_empty());
    assert_eq!(after_down.grants, before.grants);
    assert!(stato_grants(&role(&db, "privacy-admin").await).is_empty());
    // Dopo il rollback i documenti si leggono anche come stringhe: nessun
    // valore "Stato" resta per un binario che non conosce la variante.
    let raw = db
        .collection::<mongodb::bson::Document>("roles")
        .find_one(mongodb::bson::doc! { "grants.module": "Stato" })
        .await
        .unwrap();
    assert!(raw.is_none(), "{raw:?}");

    // Di nuovo su: la versione 2 si riapplica.
    let reapplied = apply_pending(&db, &seed_up_to(2)).await.unwrap();
    assert_eq!(reapplied, vec![2]);
    assert_eq!(
        stato_grants(&role(&db, "tenant-admin").await),
        vec![Level::Lettura]
    );
}

#[tokio::test]
async fn stato_step_up_is_idempotent_and_keeps_a_customized_grant() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("epsilon").unwrap());
    apply_pending(&db, &SEED_MIGRATIONS).await.unwrap();
    let step = &SEED_MIGRATIONS.steps[1];
    assert_eq!(step.version, 2);

    // Grant già presente (per esempio cambiata da un amministratore): l'up
    // non la duplica né la sovrascrive.
    db.collection::<mongodb::bson::Document>("roles")
        .update_one(
            mongodb::bson::doc! { "_id": "privacy-admin", "grants.module": "Stato" },
            mongodb::bson::doc! { "$set": { "grants.$.level": "Elenco" } },
        )
        .await
        .unwrap();
    (step.up)(&db).await.unwrap();
    (step.up)(&db).await.unwrap();

    assert_eq!(
        stato_grants(&role(&db, "tenant-admin").await),
        vec![Level::Lettura]
    );
    assert_eq!(
        stato_grants(&role(&db, "privacy-admin").await),
        vec![Level::Elenco]
    );
}

/// Il `down` toglie `Stato` da ogni ruolo, anche da quelli creati da un
/// amministratore: un binario precedente non saprebbe leggere nessun
/// documento con la variante.
#[tokio::test]
async fn stato_step_down_removes_the_grant_from_custom_roles_too() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("zeta").unwrap());
    apply_pending(&db, &SEED_MIGRATIONS).await.unwrap();
    db.collection::<yggdrasil_acl::Role>("roles")
        .insert_one(yggdrasil_acl::Role {
            slug: "osservatore".to_string(),
            name: "Osservatore".to_string(),
            description: None,
            priority: 10,
            is_system: false,
            grants: vec![
                yggdrasil_acl::GrantEntry {
                    module: Module::Extensions,
                    level: Level::Elenco,
                },
                yggdrasil_acl::GrantEntry {
                    module: Module::Stato,
                    level: Level::Lettura,
                },
            ],
        })
        .await
        .unwrap();

    yggdrasil_db::rollback_to(&db, &SEED_MIGRATIONS, 1)
        .await
        .unwrap();

    let raw = db
        .collection::<mongodb::bson::Document>("roles")
        .find_one(mongodb::bson::doc! { "grants.module": "Stato" })
        .await
        .unwrap();
    assert!(raw.is_none(), "{raw:?}");
    let custom = role(&db, "osservatore").await;
    assert_eq!(
        custom.grants,
        vec![yggdrasil_acl::GrantEntry {
            module: Module::Extensions,
            level: Level::Elenco,
        }]
    );
}

fn level_entries(role: &yggdrasil_acl::Role, module: Module) -> Vec<Level> {
    role.grants
        .iter()
        .filter(|grant| grant.module == module)
        .map(|grant| grant.level)
        .collect()
}

/// Versione 3: `Routes` e `ActiveCalls`. Da un tenant alla versione 2 l'up
/// aggiunge le grant ai ruoli built-in, il down le toglie da ogni ruolo.
#[tokio::test]
async fn v3_grants_routes_and_active_calls_and_down_removes_them() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("theta").unwrap());

    apply_pending(&db, &seed_up_to(2)).await.unwrap();
    let before = role(&db, "tenant-admin").await;
    assert_eq!(before.level_for(Module::Routes), Level::Nessuno);
    assert_eq!(before.level_for(Module::ActiveCalls), Level::Nessuno);

    let applied = apply_pending(&db, &seed_up_to(3)).await.unwrap();
    assert_eq!(applied, vec![3]);
    let tenant_admin = role(&db, "tenant-admin").await;
    assert_eq!(
        level_entries(&tenant_admin, Module::Routes),
        vec![Level::Scrittura]
    );
    assert_eq!(
        level_entries(&tenant_admin, Module::ActiveCalls),
        vec![Level::Lettura]
    );
    let privacy_admin = role(&db, "privacy-admin").await;
    assert_eq!(
        level_entries(&privacy_admin, Module::Routes),
        vec![Level::Nessuno]
    );
    assert_eq!(
        level_entries(&privacy_admin, Module::ActiveCalls),
        vec![Level::Nessuno]
    );

    // Idempotente: un secondo up non duplica.
    (SEED_MIGRATIONS.steps[2].up)(&db).await.unwrap();
    assert_eq!(
        level_entries(&role(&db, "tenant-admin").await, Module::Routes),
        vec![Level::Scrittura]
    );

    // Un ruolo personalizzato con le grant nuove: il down le toglie anche lì.
    db.collection::<yggdrasil_acl::Role>("roles")
        .insert_one(yggdrasil_acl::Role {
            slug: "centralinista".to_string(),
            name: "Centralinista".to_string(),
            description: None,
            priority: 10,
            is_system: false,
            grants: vec![
                yggdrasil_acl::GrantEntry {
                    module: Module::Extensions,
                    level: Level::Elenco,
                },
                yggdrasil_acl::GrantEntry {
                    module: Module::ActiveCalls,
                    level: Level::Lettura,
                },
                yggdrasil_acl::GrantEntry {
                    module: Module::Routes,
                    level: Level::Elenco,
                },
            ],
        })
        .await
        .unwrap();

    yggdrasil_db::rollback_to(&db, &SEED_MIGRATIONS, 2)
        .await
        .unwrap();
    for module in ["Routes", "ActiveCalls"] {
        let raw = db
            .collection::<mongodb::bson::Document>("roles")
            .find_one(mongodb::bson::doc! { "grants.module": module })
            .await
            .unwrap();
        assert!(raw.is_none(), "{module}: {raw:?}");
    }
    assert_eq!(role(&db, "tenant-admin").await.grants, before.grants);
    assert_eq!(
        role(&db, "centralinista").await.grants,
        vec![yggdrasil_acl::GrantEntry {
            module: Module::Extensions,
            level: Level::Elenco,
        }]
    );
    // `Stato` (versione 2) resta.
    assert_eq!(
        stato_grants(&role(&db, "tenant-admin").await),
        vec![Level::Lettura]
    );
}

/// Versione 4: i moduli delle applicazioni di chiamata ai ruoli built-in; il
/// down li toglie da ogni ruolo.
#[tokio::test]
async fn v4_grants_call_apps_and_down_removes_them() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("iota").unwrap());

    apply_pending(&db, &seed_up_to(3)).await.unwrap();
    assert_eq!(
        role(&db, "tenant-admin").await.level_for(Module::Sounds),
        Level::Nessuno
    );

    let applied = apply_pending(&db, &seed_up_to(4)).await.unwrap();
    assert_eq!(applied, vec![4]);
    let tenant_admin = role(&db, "tenant-admin").await;
    let privacy_admin = role(&db, "privacy-admin").await;
    for module in [Module::Sounds, Module::Ivr, Module::RingGroups] {
        assert_eq!(level_entries(&tenant_admin, module), vec![Level::Scrittura]);
        assert_eq!(level_entries(&privacy_admin, module), vec![Level::Nessuno]);
    }

    yggdrasil_db::rollback_to(&db, &SEED_MIGRATIONS, 3)
        .await
        .unwrap();
    let tenant_admin = role(&db, "tenant-admin").await;
    for module in [Module::Sounds, Module::Ivr, Module::RingGroups] {
        assert!(level_entries(&tenant_admin, module).is_empty());
    }
}

/// Versione 5: `Parking` e `Paging` ai ruoli built-in; il down li toglie da
/// ogni ruolo.
#[tokio::test]
async fn acl_seed_includes_parking_and_paging() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("kappa").unwrap());

    apply_pending(&db, &seed_up_to(4)).await.unwrap();
    assert!(level_entries(&role(&db, "tenant-admin").await, Module::Parking).is_empty());

    let applied = apply_pending(&db, &seed_up_to(5)).await.unwrap();
    assert_eq!(applied, vec![5]);
    let tenant_admin = role(&db, "tenant-admin").await;
    let privacy_admin = role(&db, "privacy-admin").await;
    for module in [Module::Parking, Module::Paging] {
        assert_eq!(level_entries(&tenant_admin, module), vec![Level::Scrittura]);
        assert_eq!(level_entries(&privacy_admin, module), vec![Level::Nessuno]);
    }

    yggdrasil_db::rollback_to(&db, &seed_up_to(5), 4)
        .await
        .unwrap();
    let tenant_admin = role(&db, "tenant-admin").await;
    for module in [Module::Parking, Module::Paging] {
        assert!(level_entries(&tenant_admin, module).is_empty());
    }
}

/// Versione 6: `Voicemail` e `Conferences` ai ruoli built-in; il down li
/// toglie da ogni ruolo.
#[tokio::test]
async fn acl_seed_includes_voicemail_and_conferences() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("lambda").unwrap());

    apply_pending(&db, &seed_up_to(5)).await.unwrap();
    assert!(level_entries(&role(&db, "tenant-admin").await, Module::Voicemail).is_empty());

    let applied = apply_pending(&db, &SEED_MIGRATIONS).await.unwrap();
    assert_eq!(
        applied,
        vec![6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18]
    );
    let tenant_admin = role(&db, "tenant-admin").await;
    let privacy_admin = role(&db, "privacy-admin").await;
    for module in [Module::Voicemail, Module::Conferences] {
        assert_eq!(level_entries(&tenant_admin, module), vec![Level::Scrittura]);
        assert_eq!(level_entries(&privacy_admin, module), vec![Level::Nessuno]);
    }

    yggdrasil_db::rollback_to(&db, &SEED_MIGRATIONS, 5)
        .await
        .unwrap();
    let tenant_admin = role(&db, "tenant-admin").await;
    for module in [Module::Voicemail, Module::Conferences] {
        assert!(level_entries(&tenant_admin, module).is_empty());
    }
}

/// Versione 7: `Phones` a tenant-admin (Scrittura) e privacy-admin (Nessuno).
#[tokio::test]
async fn seed_v7_grants_phones_to_tenant_admin_only() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("lambda").unwrap());

    apply_pending(&db, &seed_up_to(6)).await.unwrap();
    assert!(level_entries(&role(&db, "tenant-admin").await, Module::Phones).is_empty());

    let applied = apply_pending(&db, &SEED_MIGRATIONS).await.unwrap();
    assert_eq!(applied, vec![7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18]);
    assert_eq!(
        level_entries(&role(&db, "tenant-admin").await, Module::Phones),
        vec![Level::Scrittura]
    );
    assert_eq!(
        level_entries(&role(&db, "privacy-admin").await, Module::Phones),
        vec![Level::Nessuno]
    );

    yggdrasil_db::rollback_to(&db, &SEED_MIGRATIONS, 6)
        .await
        .unwrap();
    assert!(level_entries(&role(&db, "tenant-admin").await, Module::Phones).is_empty());
    assert!(level_entries(&role(&db, "tenant-admin").await, Module::Contacts).is_empty());
}

/// Versione 8: `Contacts` a tenant-admin (Scrittura) e privacy-admin (Nessuno),
/// anche riapplicando il passo dopo un rollback.
#[tokio::test]
async fn seed_8_grants_contacts_to_builtin_roles_idempotently() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("lambda").unwrap());

    apply_pending(&db, &seed_up_to(7)).await.unwrap();
    assert!(level_entries(&role(&db, "tenant-admin").await, Module::Contacts).is_empty());

    let applied = apply_pending(&db, &SEED_MIGRATIONS).await.unwrap();
    assert_eq!(applied, vec![8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18]);
    assert_eq!(
        level_entries(&role(&db, "tenant-admin").await, Module::Contacts),
        vec![Level::Scrittura]
    );
    assert_eq!(
        level_entries(&role(&db, "privacy-admin").await, Module::Contacts),
        vec![Level::Nessuno]
    );

    // Riapplicato dopo il rollback: una sola grant per ruolo.
    yggdrasil_db::rollback_to(&db, &SEED_MIGRATIONS, 7)
        .await
        .unwrap();
    apply_pending(&db, &SEED_MIGRATIONS).await.unwrap();
    assert_eq!(
        level_entries(&role(&db, "tenant-admin").await, Module::Contacts),
        vec![Level::Scrittura]
    );
    yggdrasil_db::rollback_to(&db, &SEED_MIGRATIONS, 7)
        .await
        .unwrap();
    assert!(level_entries(&role(&db, "tenant-admin").await, Module::Contacts).is_empty());
}

#[tokio::test]
async fn seed_8_down_revokes_contacts() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("omicron").unwrap());

    apply_pending(&db, &SEED_MIGRATIONS).await.unwrap();
    // Un ruolo creato dopo l'up, con la grant, la perde con il rollback.
    db.collection::<mongodb::bson::Document>("roles")
        .insert_one(mongodb::bson::doc! {
            "_id": "custom", "name": "Custom", "priority": 10, "is_system": false,
            "grants": [{ "module": "Contacts", "level": "Lettura" }, { "module": "Stato", "level": "Lettura" }],
        })
        .await
        .unwrap();
    yggdrasil_db::rollback_to(&db, &SEED_MIGRATIONS, 7)
        .await
        .unwrap();
    for slug in ["tenant-admin", "privacy-admin", "custom"] {
        assert!(level_entries(&role(&db, slug).await, Module::Contacts).is_empty());
    }
    assert!(!level_entries(&role(&db, "custom").await, Module::Stato).is_empty());
}

/// Versione 11: `CallControl` a tenant-admin (Scrittura) e privacy-admin
/// (Nessuno); un secondo giro non cambia nulla e la rimozione toglie le
/// grant da tutti i ruoli, anche dai personalizzati.
#[tokio::test]
async fn seed_11_grants_call_control() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("sigma").unwrap());

    apply_pending(&db, &seed_up_to(10)).await.unwrap();
    assert!(level_entries(&role(&db, "tenant-admin").await, Module::CallControl).is_empty());

    let applied = apply_pending(&db, &SEED_MIGRATIONS).await.unwrap();
    assert_eq!(applied, vec![11, 12, 13, 14, 15, 16, 17, 18]);
    assert_eq!(
        level_entries(&role(&db, "tenant-admin").await, Module::CallControl),
        vec![Level::Scrittura]
    );
    assert_eq!(
        level_entries(&role(&db, "privacy-admin").await, Module::CallControl),
        vec![Level::Nessuno]
    );

    // Secondo giro dopo il rollback: una sola grant per ruolo.
    yggdrasil_db::rollback_to(&db, &SEED_MIGRATIONS, 10)
        .await
        .unwrap();
    apply_pending(&db, &SEED_MIGRATIONS).await.unwrap();
    assert_eq!(
        level_entries(&role(&db, "tenant-admin").await, Module::CallControl),
        vec![Level::Scrittura]
    );

    // Un ruolo personalizzato con la grant la perde con il rollback.
    db.collection::<mongodb::bson::Document>("roles")
        .insert_one(mongodb::bson::doc! {
            "_id": "custom", "name": "Custom", "priority": 10, "is_system": false,
            "grants": [{ "module": "CallControl", "level": "Lettura" }, { "module": "Stato", "level": "Lettura" }],
        })
        .await
        .unwrap();
    yggdrasil_db::rollback_to(&db, &SEED_MIGRATIONS, 10)
        .await
        .unwrap();
    for slug in ["tenant-admin", "privacy-admin", "custom"] {
        assert!(level_entries(&role(&db, slug).await, Module::CallControl).is_empty());
    }
    assert!(!level_entries(&role(&db, "custom").await, Module::Stato).is_empty());
}

/// Versione 12: `Presence` a tenant-admin (Scrittura) e privacy-admin
/// (Nessuno); un secondo giro non cambia nulla e la rimozione toglie le
/// grant da tutti i ruoli, anche dai personalizzati.
#[tokio::test]
async fn seed_12_grants_presence() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("sigma").unwrap());

    apply_pending(&db, &seed_up_to(11)).await.unwrap();
    assert!(level_entries(&role(&db, "tenant-admin").await, Module::Presence).is_empty());

    let applied = apply_pending(&db, &SEED_MIGRATIONS).await.unwrap();
    assert_eq!(applied, vec![12, 13, 14, 15, 16, 17, 18]);
    assert_eq!(
        level_entries(&role(&db, "tenant-admin").await, Module::Presence),
        vec![Level::Scrittura]
    );
    assert_eq!(
        level_entries(&role(&db, "privacy-admin").await, Module::Presence),
        vec![Level::Nessuno]
    );

    // Secondo giro dopo il rollback: una sola grant per ruolo.
    yggdrasil_db::rollback_to(&db, &SEED_MIGRATIONS, 11)
        .await
        .unwrap();
    apply_pending(&db, &SEED_MIGRATIONS).await.unwrap();
    assert_eq!(
        level_entries(&role(&db, "tenant-admin").await, Module::Presence),
        vec![Level::Scrittura]
    );

    // Un ruolo personalizzato con la grant la perde con il rollback.
    db.collection::<mongodb::bson::Document>("roles")
        .insert_one(mongodb::bson::doc! {
            "_id": "custom", "name": "Custom", "priority": 10, "is_system": false,
            "grants": [{ "module": "Presence", "level": "Lettura" }, { "module": "Stato", "level": "Lettura" }],
        })
        .await
        .unwrap();
    yggdrasil_db::rollback_to(&db, &SEED_MIGRATIONS, 11)
        .await
        .unwrap();
    for slug in ["tenant-admin", "privacy-admin", "custom"] {
        assert!(level_entries(&role(&db, slug).await, Module::Presence).is_empty());
    }
    assert!(!level_entries(&role(&db, "custom").await, Module::Stato).is_empty());
}

/// Versione 13: `PersonalTokens` a tenant-admin (Scrittura) e privacy-admin
/// (Nessuno); un secondo giro non cambia nulla e la rimozione toglie le
/// grant da tutti i ruoli, anche dai personalizzati.
#[tokio::test]
async fn seed_13_grants_personal_tokens() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("sigma").unwrap());

    apply_pending(&db, &seed_up_to(12)).await.unwrap();
    assert!(level_entries(&role(&db, "tenant-admin").await, Module::PersonalTokens).is_empty());

    let applied = apply_pending(&db, &SEED_MIGRATIONS).await.unwrap();
    assert_eq!(applied, vec![13, 14, 15, 16, 17, 18]);
    assert_eq!(
        level_entries(&role(&db, "tenant-admin").await, Module::PersonalTokens),
        vec![Level::Scrittura]
    );
    assert_eq!(
        level_entries(&role(&db, "privacy-admin").await, Module::PersonalTokens),
        vec![Level::Nessuno]
    );

    // Secondo giro dopo il rollback: una sola grant per ruolo.
    yggdrasil_db::rollback_to(&db, &SEED_MIGRATIONS, 12)
        .await
        .unwrap();
    apply_pending(&db, &SEED_MIGRATIONS).await.unwrap();
    assert_eq!(
        level_entries(&role(&db, "tenant-admin").await, Module::PersonalTokens),
        vec![Level::Scrittura]
    );

    // Un ruolo personalizzato con la grant la perde con il rollback.
    db.collection::<mongodb::bson::Document>("roles")
        .insert_one(mongodb::bson::doc! {
            "_id": "custom", "name": "Custom", "priority": 10, "is_system": false,
            "grants": [{ "module": "PersonalTokens", "level": "Lettura" }, { "module": "Stato", "level": "Lettura" }],
        })
        .await
        .unwrap();
    yggdrasil_db::rollback_to(&db, &SEED_MIGRATIONS, 12)
        .await
        .unwrap();
    for slug in ["tenant-admin", "privacy-admin", "custom"] {
        assert!(level_entries(&role(&db, slug).await, Module::PersonalTokens).is_empty());
    }
    assert!(!level_entries(&role(&db, "custom").await, Module::Stato).is_empty());
}

/// Versione 14: `WebCti` a tenant-admin (Scrittura) e privacy-admin
/// (Nessuno); `up` idempotente in due giri e la rimozione toglie la grant da
/// tutti i ruoli, anche dai personalizzati.
#[tokio::test]
async fn seed_14_grants_web_cti() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("sigma").unwrap());

    apply_pending(&db, &seed_up_to(13)).await.unwrap();
    assert!(level_entries(&role(&db, "tenant-admin").await, Module::WebCti).is_empty());

    let applied = apply_pending(&db, &SEED_MIGRATIONS).await.unwrap();
    assert_eq!(applied, vec![14, 15, 16, 17, 18]);
    assert_eq!(
        level_entries(&role(&db, "tenant-admin").await, Module::WebCti),
        vec![Level::Scrittura]
    );
    assert_eq!(
        level_entries(&role(&db, "privacy-admin").await, Module::WebCti),
        vec![Level::Nessuno]
    );

    // Secondo giro dopo il rollback: una sola grant per ruolo.
    yggdrasil_db::rollback_to(&db, &SEED_MIGRATIONS, 13)
        .await
        .unwrap();
    apply_pending(&db, &SEED_MIGRATIONS).await.unwrap();
    assert_eq!(
        level_entries(&role(&db, "tenant-admin").await, Module::WebCti),
        vec![Level::Scrittura]
    );

    // Un ruolo personalizzato con la grant la perde con il rollback.
    db.collection::<mongodb::bson::Document>("roles")
        .insert_one(mongodb::bson::doc! {
            "_id": "custom", "name": "Custom", "priority": 10, "is_system": false,
            "grants": [{ "module": "WebCti", "level": "Lettura" }, { "module": "Stato", "level": "Lettura" }],
        })
        .await
        .unwrap();
    yggdrasil_db::rollback_to(&db, &SEED_MIGRATIONS, 13)
        .await
        .unwrap();
    for slug in ["tenant-admin", "privacy-admin", "custom"] {
        assert!(level_entries(&role(&db, slug).await, Module::WebCti).is_empty());
    }
    assert!(!level_entries(&role(&db, "custom").await, Module::Stato).is_empty());
}

/// Versione 15: `Vault` solo a tenant-admin (Scrittura), nessun altro ruolo
/// di sistema; `up` idempotente e la rimozione toglie la grant da tutti i
/// ruoli, anche dai personalizzati.
#[tokio::test]
async fn seed_15_grants_vault_to_tenant_admin_only() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("upsilon").unwrap());

    apply_pending(&db, &seed_up_to(14)).await.unwrap();
    assert!(level_entries(&role(&db, "tenant-admin").await, Module::Vault).is_empty());

    let applied = apply_pending(&db, &SEED_MIGRATIONS).await.unwrap();
    assert_eq!(applied, vec![15, 16, 17, 18]);
    assert_eq!(
        level_entries(&role(&db, "tenant-admin").await, Module::Vault),
        vec![Level::Scrittura]
    );
    assert!(level_entries(&role(&db, "privacy-admin").await, Module::Vault).is_empty());
    assert_eq!(
        role(&db, "privacy-admin").await.level_for(Module::Vault),
        Level::Nessuno
    );

    // Secondo giro dopo il rollback: una sola grant per ruolo.
    yggdrasil_db::rollback_to(&db, &SEED_MIGRATIONS, 14)
        .await
        .unwrap();
    assert!(level_entries(&role(&db, "tenant-admin").await, Module::Vault).is_empty());
    apply_pending(&db, &SEED_MIGRATIONS).await.unwrap();
    assert_eq!(
        level_entries(&role(&db, "tenant-admin").await, Module::Vault),
        vec![Level::Scrittura]
    );

    // Un ruolo personalizzato con la grant la perde con il rollback.
    db.collection::<mongodb::bson::Document>("roles")
        .insert_one(mongodb::bson::doc! {
            "_id": "custom", "name": "Custom", "priority": 10, "is_system": false,
            "grants": [{ "module": "Vault", "level": "Lettura" }, { "module": "Stato", "level": "Lettura" }],
        })
        .await
        .unwrap();
    yggdrasil_db::rollback_to(&db, &SEED_MIGRATIONS, 14)
        .await
        .unwrap();
    for slug in ["tenant-admin", "custom"] {
        assert!(level_entries(&role(&db, slug).await, Module::Vault).is_empty());
    }
    assert!(!level_entries(&role(&db, "custom").await, Module::Stato).is_empty());
}

/// Versione 16: `Actuators` solo a tenant-admin (Scrittura), nessun altro
/// ruolo di sistema; la rimozione toglie la grant da tutti i ruoli, anche
/// dai personalizzati.
#[tokio::test]
async fn seed_16_grants_actuators_to_tenant_admin_only() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("phi").unwrap());

    apply_pending(&db, &seed_up_to(15)).await.unwrap();
    assert!(level_entries(&role(&db, "tenant-admin").await, Module::Actuators).is_empty());

    let applied = apply_pending(&db, &SEED_MIGRATIONS).await.unwrap();
    assert_eq!(applied, vec![16, 17, 18]);
    assert_eq!(
        level_entries(&role(&db, "tenant-admin").await, Module::Actuators),
        vec![Level::Scrittura]
    );
    assert!(level_entries(&role(&db, "privacy-admin").await, Module::Actuators).is_empty());
    assert_eq!(
        role(&db, "privacy-admin")
            .await
            .level_for(Module::Actuators),
        Level::Nessuno
    );

    // Un ruolo personalizzato con la grant la perde con il rollback; Vault
    // (versione 15) resta.
    db.collection::<mongodb::bson::Document>("roles")
        .insert_one(mongodb::bson::doc! {
            "_id": "custom", "name": "Custom", "priority": 10, "is_system": false,
            "grants": [{ "module": "Actuators", "level": "Lettura" }, { "module": "Vault", "level": "Lettura" }],
        })
        .await
        .unwrap();
    yggdrasil_db::rollback_to(&db, &SEED_MIGRATIONS, 15)
        .await
        .unwrap();
    for slug in ["tenant-admin", "custom"] {
        assert!(level_entries(&role(&db, slug).await, Module::Actuators).is_empty());
    }
    assert!(!level_entries(&role(&db, "custom").await, Module::Vault).is_empty());
    assert!(!level_entries(&role(&db, "tenant-admin").await, Module::Vault).is_empty());

    // Secondo giro: una sola grant.
    apply_pending(&db, &SEED_MIGRATIONS).await.unwrap();
    assert_eq!(
        level_entries(&role(&db, "tenant-admin").await, Module::Actuators),
        vec![Level::Scrittura]
    );
}

/// Versione 17: `DynamicRoutes` solo a tenant-admin (Scrittura), nessun
/// altro ruolo di sistema; la rimozione toglie la grant da tutti i ruoli,
/// anche dai personalizzati, e lascia `Actuators` (versione 16).
#[tokio::test]
async fn seed_17_grants_dynamic_routes_to_tenant_admin_only() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("chi").unwrap());

    apply_pending(&db, &seed_up_to(16)).await.unwrap();
    assert!(level_entries(&role(&db, "tenant-admin").await, Module::DynamicRoutes).is_empty());

    let applied = apply_pending(&db, &SEED_MIGRATIONS).await.unwrap();
    assert_eq!(applied, vec![17, 18]);
    assert_eq!(
        level_entries(&role(&db, "tenant-admin").await, Module::DynamicRoutes),
        vec![Level::Scrittura]
    );
    assert!(level_entries(&role(&db, "privacy-admin").await, Module::DynamicRoutes).is_empty());
    assert_eq!(
        role(&db, "privacy-admin")
            .await
            .level_for(Module::DynamicRoutes),
        Level::Nessuno
    );

    db.collection::<mongodb::bson::Document>("roles")
        .insert_one(mongodb::bson::doc! {
            "_id": "custom", "name": "Custom", "priority": 10, "is_system": false,
            "grants": [{ "module": "DynamicRoutes", "level": "Lettura" }, { "module": "Actuators", "level": "Lettura" }],
        })
        .await
        .unwrap();
    yggdrasil_db::rollback_to(&db, &SEED_MIGRATIONS, 16)
        .await
        .unwrap();
    for slug in ["tenant-admin", "custom"] {
        assert!(level_entries(&role(&db, slug).await, Module::DynamicRoutes).is_empty());
    }
    assert!(!level_entries(&role(&db, "custom").await, Module::Actuators).is_empty());
    assert!(!level_entries(&role(&db, "tenant-admin").await, Module::Actuators).is_empty());

    // Secondo giro: una sola grant.
    apply_pending(&db, &SEED_MIGRATIONS).await.unwrap();
    assert_eq!(
        level_entries(&role(&db, "tenant-admin").await, Module::DynamicRoutes),
        vec![Level::Scrittura]
    );
}

/// Versione 18: `Scripts` solo a tenant-admin (Scrittura), nessun altro
/// ruolo di sistema; la rimozione toglie la grant da tutti i ruoli, anche
/// dai personalizzati, e lascia `DynamicRoutes` (versione 17).
#[tokio::test]
async fn seed_18_grants_scripts_to_tenant_admin_only() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("psi").unwrap());

    apply_pending(&db, &seed_up_to(17)).await.unwrap();
    assert!(level_entries(&role(&db, "tenant-admin").await, Module::Scripts).is_empty());

    let applied = apply_pending(&db, &SEED_MIGRATIONS).await.unwrap();
    assert_eq!(applied, vec![18]);
    assert_eq!(
        level_entries(&role(&db, "tenant-admin").await, Module::Scripts),
        vec![Level::Scrittura]
    );
    assert!(level_entries(&role(&db, "privacy-admin").await, Module::Scripts).is_empty());
    assert_eq!(
        role(&db, "privacy-admin").await.level_for(Module::Scripts),
        Level::Nessuno
    );

    db.collection::<mongodb::bson::Document>("roles")
        .insert_one(mongodb::bson::doc! {
            "_id": "custom", "name": "Custom", "priority": 10, "is_system": false,
            "grants": [{ "module": "Scripts", "level": "Lettura" }, { "module": "DynamicRoutes", "level": "Lettura" }],
        })
        .await
        .unwrap();
    yggdrasil_db::rollback_to(&db, &SEED_MIGRATIONS, 17)
        .await
        .unwrap();
    for slug in ["tenant-admin", "custom"] {
        assert!(level_entries(&role(&db, slug).await, Module::Scripts).is_empty());
    }
    assert!(!level_entries(&role(&db, "custom").await, Module::DynamicRoutes).is_empty());
    assert!(!level_entries(&role(&db, "tenant-admin").await, Module::DynamicRoutes).is_empty());

    // Secondo giro: una sola grant.
    apply_pending(&db, &SEED_MIGRATIONS).await.unwrap();
    assert_eq!(
        level_entries(&role(&db, "tenant-admin").await, Module::Scripts),
        vec![Level::Scrittura]
    );
}

/// I ruoli built-in conoscono `WebCti` dopo il seed completo: tenant-admin
/// `Scrittura`, privacy-admin `Nessuno`.
#[tokio::test]
async fn builtin_roles_know_web_cti() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("tau").unwrap());

    apply_pending(&db, &SEED_MIGRATIONS).await.unwrap();
    assert_eq!(
        role(&db, "tenant-admin").await.level_for(Module::WebCti),
        Level::Scrittura
    );
    assert_eq!(
        role(&db, "privacy-admin").await.level_for(Module::WebCti),
        Level::Nessuno
    );
}

/// Fissa numero e descrizione di ogni passo del seed: il refactoring dei
/// passi (T-04) non deve cambiarli, perché `_migrations` li registra.
#[test]
fn seed_versions_unchanged() {
    const EXPECTED: [(u32, &str); 18] = [
        (1, "seed ruoli built-in tenant-admin e privacy-admin"),
        (
            2,
            "modulo Stato: Lettura a tenant-admin, Nessuno a privacy-admin",
        ),
        (
            3,
            "moduli Routes e ActiveCalls: Scrittura e Lettura a tenant-admin, Nessuno a privacy-admin",
        ),
        (
            4,
            "moduli Sounds, Ivr e RingGroups: Scrittura a tenant-admin, Nessuno a privacy-admin",
        ),
        (
            5,
            "moduli Parking e Paging: Scrittura a tenant-admin, Nessuno a privacy-admin",
        ),
        (
            6,
            "moduli Voicemail e Conferences: Scrittura a tenant-admin, Nessuno a privacy-admin",
        ),
        (
            7,
            "modulo Phones: Scrittura a tenant-admin, Nessuno a privacy-admin",
        ),
        (
            8,
            "modulo Contacts: Scrittura a tenant-admin, Nessuno a privacy-admin",
        ),
        (
            9,
            "modulo Users: Scrittura a tenant-admin, Nessuno a privacy-admin; nome dei ruoli unico",
        ),
        (
            10,
            "modulo Applications: Scrittura a tenant-admin, Nessuno a privacy-admin",
        ),
        (
            11,
            "modulo CallControl: Scrittura a tenant-admin, Nessuno a privacy-admin",
        ),
        (
            12,
            "modulo Presence: Scrittura a tenant-admin, Nessuno a privacy-admin",
        ),
        (
            13,
            "modulo PersonalTokens: Scrittura a tenant-admin, Nessuno a privacy-admin",
        ),
        (
            14,
            "modulo WebCti: Scrittura a tenant-admin, Nessuno a privacy-admin",
        ),
        (15, "modulo Vault: Scrittura a tenant-admin"),
        (16, "modulo Actuators: Scrittura a tenant-admin"),
        (17, "modulo DynamicRoutes: Scrittura a tenant-admin"),
        (18, "modulo Scripts: Scrittura a tenant-admin"),
    ];
    assert_eq!(SEED_MIGRATIONS.owner, "yggdrasil-acl");
    let got: Vec<(u32, &str)> = SEED_MIGRATIONS
        .steps
        .iter()
        .map(|step| (step.version, step.description))
        .collect();
    assert_eq!(got, EXPECTED);
}
