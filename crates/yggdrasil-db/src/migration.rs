use crate::error::DbError;
use futures::{future::BoxFuture, stream::TryStreamExt};
use mongodb::{
    Database,
    bson::{DateTime, doc},
};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

pub struct MigrationStep {
    pub version: u32,
    pub description: &'static str,
    pub up: fn(&Database) -> BoxFuture<'_, Result<(), DbError>>,
    pub down: fn(&Database) -> BoxFuture<'_, Result<(), DbError>>,
}

pub struct MigrationSet {
    pub owner: &'static str,
    pub steps: &'static [MigrationStep],
}

#[derive(Debug, Serialize, Deserialize)]
struct MigrationRecord {
    #[serde(rename = "_id")]
    id: String,
    owner: String,
    version: i64,
    description: String,
    applied_at: DateTime,
}

async fn applied_versions(db: &Database, owner: &str) -> Result<HashSet<u32>, DbError> {
    let coll = db.collection::<MigrationRecord>("_schema_migrations");
    let mut cursor = coll.find(doc! { "owner": owner }).await?;
    let mut versions = HashSet::new();
    while let Some(record) = cursor.try_next().await? {
        versions.insert(record.version as u32);
    }
    Ok(versions)
}

pub async fn apply_pending(db: &Database, set: &MigrationSet) -> Result<Vec<u32>, DbError> {
    let applied = applied_versions(db, set.owner).await?;
    let mut applied_now = Vec::new();
    let mut steps: Vec<&MigrationStep> = set.steps.iter().collect();
    steps.sort_by_key(|s| s.version);

    for step in steps {
        if applied.contains(&step.version) {
            continue;
        }

        (step.up)(db).await.map_err(|e| DbError::MigrationFailed {
            version: step.version,
            source: Box::new(e),
        })?;

        let record = MigrationRecord {
            id: format!("{}:{}", set.owner, step.version),
            owner: set.owner.to_string(),
            version: step.version as i64,
            description: step.description.to_string(),
            applied_at: DateTime::now(),
        };
        db.collection::<MigrationRecord>("_schema_migrations")
            .insert_one(record)
            .await?;

        applied_now.push(step.version);
    }

    Ok(applied_now)
}

pub async fn rollback_to(
    db: &Database,
    set: &MigrationSet,
    target_version: u32,
) -> Result<(), DbError> {
    let applied = applied_versions(db, set.owner).await?;
    let mut steps: Vec<&MigrationStep> = set.steps.iter().collect();
    steps.sort_by_key(|s| std::cmp::Reverse(s.version));

    for step in steps {
        if step.version <= target_version || !applied.contains(&step.version) {
            continue;
        }

        (step.down)(db)
            .await
            .map_err(|e| DbError::MigrationFailed {
                version: step.version,
                source: Box::new(e),
            })?;

        db.collection::<MigrationRecord>("_schema_migrations")
            .delete_one(doc! { "_id": format!("{}:{}", set.owner, step.version) })
            .await?;
    }

    Ok(())
}
