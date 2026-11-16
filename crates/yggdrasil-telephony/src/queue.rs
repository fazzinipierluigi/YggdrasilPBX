use crate::error::TelephonyError;
use crate::validation::{validate_identifier, validate_name};
use futures::stream::TryStreamExt;
use mongodb::Database;
use mongodb::bson::{DateTime, doc};
use serde::{Deserialize, Serialize};
use yggdrasil_db::is_duplicate_key_error;

pub const QUEUES_COLLECTION: &str = "queues";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum QueueStrategy {
    RingAll,
    LeastRecent,
    Random,
}

impl QueueStrategy {
    pub fn as_asterisk_str(self) -> &'static str {
        match self {
            QueueStrategy::RingAll => "ringall",
            QueueStrategy::LeastRecent => "leastrecent",
            QueueStrategy::Random => "random",
        }
    }

    /// Rappresentazione testuale usata per lo storage Mongo, identica a
    /// quella che `#[serde(rename_all = "snake_case")]` produce/consuma —
    /// scritta a mano per evitare una (de)serializzazione fallibile
    /// dell'enum in un singolo campo `$set` di un `update_one` (mongodb::bson::to_bson
    /// ritorna un Result che andrebbe comunque propagato, questa via lo evita).
    pub fn as_storage_str(self) -> &'static str {
        match self {
            QueueStrategy::RingAll => "ring_all",
            QueueStrategy::LeastRecent => "least_recent",
            QueueStrategy::Random => "random",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Queue {
    #[serde(rename = "_id")]
    pub number: String,
    pub display_name: String,
    pub strategy: QueueStrategy,
    pub members: Vec<String>,
    pub created_at: DateTime,
}

pub async fn create_queue(
    db: &Database,
    number: &str,
    display_name: &str,
    strategy: QueueStrategy,
    members: Vec<String>,
) -> Result<Queue, TelephonyError> {
    // `new` è riservato (pagina di creazione della UI), come per i trunk.
    validate_name(number)?;
    for member in &members {
        validate_identifier(member)?;
    }
    // Vedi nota analoga in `create_extension`: stesso context dialplan.
    if crate::references::number_taken(db, number).await?.is_some() {
        return Err(TelephonyError::AlreadyExists);
    }
    let queue = Queue {
        number: number.to_string(),
        display_name: display_name.to_string(),
        strategy,
        members,
        created_at: DateTime::now(),
    };
    db.collection::<Queue>(QUEUES_COLLECTION)
        .insert_one(queue.clone())
        .await
        .map_err(|error| {
            if is_duplicate_key_error(&error) {
                TelephonyError::AlreadyExists
            } else {
                TelephonyError::Db(error)
            }
        })?;
    Ok(queue)
}

pub async fn find_queue(db: &Database, number: &str) -> Result<Option<Queue>, TelephonyError> {
    Ok(db
        .collection::<Queue>(QUEUES_COLLECTION)
        .find_one(doc! { "_id": number })
        .await?)
}

pub async fn list_queues(db: &Database) -> Result<Vec<Queue>, TelephonyError> {
    let mut cursor = db
        .collection::<Queue>(QUEUES_COLLECTION)
        .find(doc! {})
        .await?;
    let mut result = Vec::new();
    while let Some(queue) = cursor.try_next().await? {
        result.push(queue);
    }
    Ok(result)
}

pub async fn update_queue(
    db: &Database,
    number: &str,
    display_name: &str,
    strategy: QueueStrategy,
    members: Vec<String>,
) -> Result<bool, TelephonyError> {
    for member in &members {
        validate_identifier(member)?;
    }
    let result = db
        .collection::<Queue>(QUEUES_COLLECTION)
        .update_one(
            doc! { "_id": number },
            doc! { "$set": {
                "display_name": display_name,
                "strategy": strategy.as_storage_str(),
                "members": members,
            } },
        )
        .await?;
    Ok(result.matched_count > 0)
}

/// Cancella la coda. `Conflict` se è la destinazione di una rotta in
/// entrata, `InUse` se lo è di un IVR o di un ring group (vedi
/// `delete_extension`).
pub async fn delete_queue(db: &Database, number: &str) -> Result<bool, TelephonyError> {
    if crate::route::destination_in_use(db, crate::route::DestinationKind::Queue, number).await? {
        return Err(TelephonyError::Conflict(format!(
            "la coda '{number}' è la destinazione di una rotta in entrata"
        )));
    }
    let users = crate::references::destination_users(
        db,
        &crate::references::Ref::Queue(number.to_string()),
    )
    .await?;
    if !users.is_empty() {
        return Err(TelephonyError::InUse(users));
    }
    let result = db
        .collection::<Queue>(QUEUES_COLLECTION)
        .delete_one(doc! { "_id": number })
        .await?;
    Ok(result.deleted_count > 0)
}
