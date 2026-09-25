use crate::module::{Level, Module};
use crate::role::{GrantEntry, Role};
use futures::future::BoxFuture;
use mongodb::Database;
use yggdrasil_db::{DbError, MigrationSet, MigrationStep};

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
