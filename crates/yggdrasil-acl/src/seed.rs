use crate::module::{Level, Module};
use crate::role::{GrantEntry, Role};
use futures::future::BoxFuture;
use mongodb::Database;
use yggdrasil_db::{DbError, MigrationSet, MigrationStep};

// Nota sulla priorità dei ruoli built-in (scala 0-99, vedi `lock::can_override`).
//
// `tenant_admin()` e `privacy_admin()` condividono entrambi `priority: 90`.
// Poiché `can_override(acting_priority, lock) = acting_priority >= lock.locked_by_priority`,
// due ruoli con la STESSA priorità possono sbloccare reciprocamente i
// config-lock l'uno dell'altro: `tenant-admin` può quindi attualmente
// sovrascrivere un config-lock impostato da `privacy-admin` e viceversa,
// il che va contro la separazione dei compiti (separation of duties) che
// questi due ruoli dovrebbero garantire tra operazioni e privacy.
//
// Questo è un compromesso accettato per la Fase 0 (nessun altro ruolo
// built-in richiede una priorità distinta ancora) e va rivisto se in
// futuro servirà una separazione di priorità per-ruolo tra tenant-admin
// e privacy-admin.
fn tenant_admin() -> Role {
    Role {
        slug: "tenant-admin".to_string(),
        name: "Tenant Admin".to_string(),
        priority: 90,
        is_system: true,
        grants: vec![
            GrantEntry {
                module: Module::Extensions,
                level: Level::Scrittura,
            },
            GrantEntry {
                module: Module::Trunks,
                level: Level::Scrittura,
            },
            GrantEntry {
                module: Module::Queues,
                level: Level::Scrittura,
            },
            GrantEntry {
                module: Module::Cdr,
                level: Level::Scrittura,
            },
            GrantEntry {
                module: Module::CallRecordings,
                level: Level::Nessuno,
            },
            GrantEntry {
                module: Module::PersonalData,
                level: Level::Nessuno,
            },
        ],
    }
}

// Vedi il commento sopra `tenant_admin()`: stessa priorità 90, stesso
// compromesso accettato riguardo al mutuo override dei config-lock.
fn privacy_admin() -> Role {
    Role {
        slug: "privacy-admin".to_string(),
        name: "Privacy Admin".to_string(),
        priority: 90,
        is_system: true,
        grants: vec![
            GrantEntry {
                module: Module::Extensions,
                level: Level::Nessuno,
            },
            GrantEntry {
                module: Module::Trunks,
                level: Level::Nessuno,
            },
            GrantEntry {
                module: Module::Queues,
                level: Level::Nessuno,
            },
            GrantEntry {
                module: Module::Cdr,
                level: Level::Nessuno,
            },
            GrantEntry {
                module: Module::CallRecordings,
                level: Level::Scrittura,
            },
            GrantEntry {
                module: Module::PersonalData,
                level: Level::Scrittura,
            },
        ],
    }
}

fn seed_builtin_roles(db: &Database) -> BoxFuture<'_, Result<(), DbError>> {
    Box::pin(async move {
        let coll = db.collection::<Role>("roles");
        for role in [tenant_admin(), privacy_admin()] {
            let exists = coll
                .find_one(mongodb::bson::doc! { "_id": &role.slug })
                .await?
                .is_some();
            if !exists {
                coll.insert_one(role).await?;
            }
        }
        Ok(())
    })
}

fn remove_builtin_roles(db: &Database) -> BoxFuture<'_, Result<(), DbError>> {
    Box::pin(async move {
        db.collection::<Role>("roles")
            .delete_many(mongodb::bson::doc! {
                "_id": { "$in": ["tenant-admin", "privacy-admin"] }
            })
            .await?;
        Ok(())
    })
}

pub const SEED_MIGRATIONS: MigrationSet = MigrationSet {
    owner: "yggdrasil-acl",
    steps: &[MigrationStep {
        version: 1,
        description: "seed ruoli built-in tenant-admin e privacy-admin",
        up: seed_builtin_roles,
        down: remove_builtin_roles,
    }],
};
