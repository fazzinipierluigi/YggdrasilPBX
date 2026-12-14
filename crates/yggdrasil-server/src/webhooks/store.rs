//! Letture e scritture di `webhook_deliveries` e dei contatori dei webhook
//! (spec §10, §18). Ogni aggiornamento di una consegna ha un filtro sullo
//! stato atteso e mai un `upsert` (ruling P6): una consegna chiusa resta
//! chiusa e una cancellata non rinasce.

use std::collections::HashMap;

use futures::TryStreamExt;
use mongodb::bson::{Bson, DateTime, Document, doc};
use mongodb::options::ReturnDocument;
use mongodb::{Collection, Database};
use serde::{Deserialize, Serialize};
use yggdrasil_auth::webhook::{
    AttemptDoc, DeliveryDoc, DeliveryStatus, WEBHOOK_DELIVERIES_COLLECTION, WEBHOOKS_COLLECTION,
    WebhookDoc,
};
use yggdrasil_telephony::settings::PLATFORM_CONFIG_COLLECTION;

use super::MAX_ATTEMPTS_KEPT;
use super::net::OpenNetwork;
use crate::services::ServiceError;
use crate::services::page::{Page, PageRequest, invalid_cursor, join_key, split_key};

/// `_id` del documento delle reti interne in `platform_config`.
const NETWORKS_ID: &str = "webhooks";

/// Collezione dei webhook del tenant.
pub fn webhooks(db: &Database) -> Collection<WebhookDoc> {
    db.collection(WEBHOOKS_COLLECTION)
}

/// Collezione delle consegne del tenant.
pub fn deliveries(db: &Database) -> Collection<DeliveryDoc> {
    db.collection(WEBHOOK_DELIVERIES_COLLECTION)
}

#[derive(Serialize, Deserialize)]
struct StoredNetworks {
    #[serde(rename = "_id")]
    id: String,
    networks: Vec<OpenNetwork>,
}

/// Reti interne aperte dalla piattaforma; vuote se non è mai stato salvato
/// nulla.
pub async fn load_networks(control: &Database) -> Result<Vec<OpenNetwork>, ServiceError> {
    let stored = control
        .collection::<StoredNetworks>(PLATFORM_CONFIG_COLLECTION)
        .find_one(doc! { "_id": NETWORKS_ID })
        .await
        .map_err(ServiceError::internal)?;
    Ok(stored.map(|stored| stored.networks).unwrap_or_default())
}

/// Sostituisce l'elenco delle reti (documento `_id: "webhooks"`).
pub async fn save_networks(
    control: &Database,
    networks: &[OpenNetwork],
) -> Result<(), ServiceError> {
    let stored = StoredNetworks {
        id: NETWORKS_ID.to_string(),
        networks: networks.to_vec(),
    };
    control
        .collection::<StoredNetworks>(PLATFORM_CONFIG_COLLECTION)
        .replace_one(doc! { "_id": NETWORKS_ID }, &stored)
        .upsert(true)
        .await
        .map_err(ServiceError::internal)?;
    Ok(())
}

/// Consegne `pending` del webhook.
pub async fn count_pending(db: &Database, webhook_id: &str) -> Result<u64, ServiceError> {
    deliveries(db)
        .count_documents(
            doc! { "webhook_id": webhook_id, "status": DeliveryStatus::Pending.as_str() },
        )
        .await
        .map_err(ServiceError::internal)
}

/// Consegne `pending` di più webhook con una sola aggregazione (`$match` su
/// `webhook_id` e `status`, coperto dall'indice `(webhook_id, status)`, poi
/// `$group`). Un webhook senza consegne in attesa non compare.
pub async fn count_pending_many(
    db: &Database,
    ids: &[String],
) -> Result<HashMap<String, u64>, ServiceError> {
    let mut counts = HashMap::new();
    if ids.is_empty() {
        return Ok(counts);
    }
    let mut cursor = db
        .collection::<Document>(WEBHOOK_DELIVERIES_COLLECTION)
        .aggregate(vec![
            doc! { "$match": {
                "webhook_id": { "$in": ids },
                "status": DeliveryStatus::Pending.as_str(),
            } },
            doc! { "$group": { "_id": "$webhook_id", "count": { "$sum": 1 } } },
        ])
        .await
        .map_err(ServiceError::internal)?;
    while let Some(row) = cursor.try_next().await.map_err(ServiceError::internal)? {
        let Ok(id) = row.get_str("_id") else {
            continue;
        };
        let count = match row.get("count") {
            Some(Bson::Int32(n)) => u64::try_from(*n).unwrap_or(0),
            Some(Bson::Int64(n)) => u64::try_from(*n).unwrap_or(0),
            _ => 0,
        };
        counts.insert(id.to_string(), count);
    }
    Ok(counts)
}

/// Chiude `cancelled` con `error` le consegne `pending` del webhook;
/// restituisce quante. Solo le `pending`: le altre non si toccano.
pub async fn cancel_pending(
    db: &Database,
    webhook_id: &str,
    error: &str,
) -> Result<u64, ServiceError> {
    let result = deliveries(db)
        .update_many(
            doc! { "webhook_id": webhook_id, "status": DeliveryStatus::Pending.as_str() },
            doc! {
                "$set": {
                    "status": DeliveryStatus::Cancelled.as_str(),
                    "error": error,
                    "completed_at": DateTime::now(),
                },
                "$unset": { "next_attempt_at": "" },
            },
        )
        .await
        .map_err(ServiceError::internal)?;
    Ok(result.modified_count)
}

/// Cancella le consegne del webhook, anche `pending`.
pub async fn delete_for_webhook(db: &Database, webhook_id: &str) -> Result<(), ServiceError> {
    deliveries(db)
        .delete_many(doc! { "webhook_id": webhook_id })
        .await
        .map_err(ServiceError::internal)?;
    Ok(())
}

/// Cancella i webhook dell'applicazione e le loro consegne.
pub async fn delete_for_application(db: &Database, app_id: &str) -> Result<(), ServiceError> {
    deliveries(db)
        .delete_many(doc! { "app_id": app_id })
        .await
        .map_err(ServiceError::internal)?;
    webhooks(db)
        .delete_many(doc! { "app_id": app_id })
        .await
        .map_err(ServiceError::internal)?;
    Ok(())
}

/// Le consegne del webhook dal più recente, a cursore su (`created_at`,
/// `_id`), con i filtri facoltativi.
pub async fn list_deliveries(
    db: &Database,
    webhook_id: &str,
    status: Option<DeliveryStatus>,
    event_type: Option<&str>,
    page: PageRequest,
) -> Result<Page<DeliveryDoc>, ServiceError> {
    let mut filter = doc! { "webhook_id": webhook_id };
    if let Some(status) = status {
        filter.insert("status", status.as_str());
    }
    if let Some(event_type) = event_type {
        filter.insert("type", event_type);
    }
    if let Some(after) = &page.after {
        let (millis, id) = split_key(after).ok_or_else(invalid_cursor)?;
        let millis: i64 = millis.parse().map_err(|_| invalid_cursor())?;
        let at = DateTime::from_millis(millis);
        filter.insert(
            "$or",
            vec![
                doc! { "created_at": { "$lt": at } },
                doc! { "created_at": at, "_id": { "$lt": id } },
            ],
        );
    }
    let limit = page.limit.max(1);
    let mut items: Vec<DeliveryDoc> = deliveries(db)
        .find(filter)
        .sort(doc! { "created_at": -1, "_id": -1 })
        .limit(i64::from(limit) + 1)
        .await
        .map_err(ServiceError::internal)?
        .try_collect()
        .await
        .map_err(ServiceError::internal)?;
    let more = items.len() > limit as usize;
    items.truncate(limit as usize);
    let next_after = if more {
        items
            .last()
            .map(|last| join_key(&last.created_at.timestamp_millis().to_string(), &last.id))
    } else {
        None
    };
    Ok(Page { items, next_after })
}

/// La consegna `delivery_id` del webhook; `NotFound` se non c'è o è di un
/// altro webhook.
pub async fn find_delivery(
    db: &Database,
    webhook_id: &str,
    delivery_id: &str,
) -> Result<DeliveryDoc, ServiceError> {
    deliveries(db)
        .find_one(doc! { "_id": delivery_id, "webhook_id": webhook_id })
        .await
        .map_err(ServiceError::internal)?
        .ok_or(ServiceError::NotFound)
}

/// Scrive le consegne nuove di un evento con un solo `insert_many`.
pub async fn insert_deliveries(db: &Database, docs: &[DeliveryDoc]) -> Result<(), ServiceError> {
    if docs.is_empty() {
        return Ok(());
    }
    deliveries(db)
        .insert_many(docs)
        .await
        .map_err(ServiceError::internal)?;
    Ok(())
}

/// Le consegne `pending` del tenant: (id, webhook, scadenza in millisecondi).
/// Una consegna senza scadenza conta come scaduta.
pub async fn pending_all(db: &Database) -> Result<Vec<(String, String, i64)>, ServiceError> {
    let docs: Vec<Document> = db
        .collection::<Document>(WEBHOOK_DELIVERIES_COLLECTION)
        .find(doc! { "status": DeliveryStatus::Pending.as_str() })
        .projection(doc! { "_id": 1, "webhook_id": 1, "next_attempt_at": 1 })
        .await
        .map_err(ServiceError::internal)?
        .try_collect()
        .await
        .map_err(ServiceError::internal)?;
    Ok(docs
        .into_iter()
        .filter_map(|doc| {
            let id = doc.get_str("_id").ok()?.to_string();
            let webhook = doc.get_str("webhook_id").ok()?.to_string();
            let due = match doc.get("next_attempt_at") {
                Some(Bson::DateTime(at)) => at.timestamp_millis(),
                _ => 0,
            };
            Some((id, webhook, due))
        })
        .collect())
}

/// La consegna, solo se è ancora `pending` (ruling P6).
pub async fn find_pending(
    db: &Database,
    delivery_id: &str,
) -> Result<Option<DeliveryDoc>, ServiceError> {
    deliveries(db)
        .find_one(doc! { "_id": delivery_id, "status": DeliveryStatus::Pending.as_str() })
        .await
        .map_err(ServiceError::internal)
}

/// Che cosa segue un tentativo.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AttemptNext {
    /// Nuovo tentativo a `at`; `step` tentativi fatti nel giro corrente.
    Retry {
        at: DateTime,
        step: u32,
    },
    Delivered,
    Failed,
    /// Chiusa senza altri tentativi con l'errore dato.
    Cancelled(&'static str),
}

/// Aggiunge il tentativo (al più [`MAX_ATTEMPTS_KEPT`], i più vecchi escono)
/// e applica l'esito, solo se la consegna è ancora `pending`: `false` se non
/// c'è più o se nel frattempo è stata chiusa (cancellata, webhook spento o
/// cancellato). Mai un `upsert`.
pub async fn record_attempt(
    db: &Database,
    delivery_id: &str,
    attempt: AttemptDoc,
    next: AttemptNext,
) -> Result<bool, ServiceError> {
    let attempt = mongodb::bson::to_bson(&attempt).map_err(ServiceError::internal)?;
    let kept = -i32::try_from(MAX_ATTEMPTS_KEPT).unwrap_or(i32::MAX);
    let now = DateTime::now();
    let mut update = doc! {
        "$push": { "attempts": { "$each": [attempt], "$slice": kept } },
    };
    match next {
        AttemptNext::Retry { at, step } => {
            update.insert(
                "$set",
                doc! { "next_attempt_at": at, "schedule_step": i32::try_from(step).unwrap_or(i32::MAX) },
            );
        }
        AttemptNext::Delivered | AttemptNext::Failed | AttemptNext::Cancelled(_) => {
            let status = match next {
                AttemptNext::Delivered => DeliveryStatus::Delivered,
                AttemptNext::Failed => DeliveryStatus::Failed,
                _ => DeliveryStatus::Cancelled,
            };
            let mut set = doc! { "status": status.as_str(), "completed_at": now };
            if let AttemptNext::Cancelled(error) = next {
                set.insert("error", error);
            }
            update.insert("$set", set);
            update.insert("$unset", doc! { "next_attempt_at": "" });
        }
    }
    let result = deliveries(db)
        .update_one(
            doc! { "_id": delivery_id, "status": DeliveryStatus::Pending.as_str() },
            update,
        )
        .await
        .map_err(ServiceError::internal)?;
    Ok(result.matched_count == 1)
}

/// Chiude `cancelled` con `error` una consegna ancora `pending`, senza
/// tentativo; `false` se non lo era più.
pub async fn cancel_delivery(
    db: &Database,
    delivery_id: &str,
    error: &str,
) -> Result<bool, ServiceError> {
    let result = deliveries(db)
        .update_one(
            doc! { "_id": delivery_id, "status": DeliveryStatus::Pending.as_str() },
            doc! {
                "$set": {
                    "status": DeliveryStatus::Cancelled.as_str(),
                    "error": error,
                    "completed_at": DateTime::now(),
                },
                "$unset": { "next_attempt_at": "" },
            },
        )
        .await
        .map_err(ServiceError::internal)?;
    Ok(result.matched_count == 1)
}

/// Esito di una consegna chiusa nei contatori del webhook, con `$inc`/`$set`
/// atomici: `delivered` azzera `consecutive_failures` e scrive
/// `last_success_at`, altrimenti lo incrementa e scrive `last_failure_at`.
/// Restituisce il conto dopo; `None` se il webhook non c'è più.
pub async fn record_result(
    db: &Database,
    webhook_id: &str,
    delivered: bool,
) -> Result<Option<u32>, ServiceError> {
    let now = DateTime::now();
    let update = if delivered {
        doc! { "$set": { "consecutive_failures": 0_i32, "last_success_at": now } }
    } else {
        doc! { "$inc": { "consecutive_failures": 1_i32 }, "$set": { "last_failure_at": now } }
    };
    let after = webhooks(db)
        .find_one_and_update(doc! { "_id": webhook_id }, update)
        .return_document(ReturnDocument::After)
        .await
        .map_err(ServiceError::internal)?;
    Ok(after.map(|webhook| webhook.consecutive_failures))
}

/// Sospende il webhook (`suspended_at` = adesso) se non lo è già; `true` se
/// questa chiamata l'ha sospeso.
pub async fn suspend(db: &Database, webhook_id: &str) -> Result<bool, ServiceError> {
    let result = webhooks(db)
        .update_one(
            doc! { "_id": webhook_id, "suspended_at": { "$exists": false } },
            doc! { "$set": { "suspended_at": DateTime::now() } },
        )
        .await
        .map_err(ServiceError::internal)?;
    Ok(result.modified_count == 1)
}

/// Rimette `pending` una consegna `failed`, `dropped` o `cancelled` per un
/// nuovo tentativo a mano: dal primo gradino, adesso, tentativi conservati.
/// `Conflict` se nel frattempo non è più in uno di quegli stati.
pub async fn reset_for_retry(
    db: &Database,
    delivery_id: &str,
) -> Result<DeliveryDoc, ServiceError> {
    let closed = [
        DeliveryStatus::Failed.as_str(),
        DeliveryStatus::Dropped.as_str(),
        DeliveryStatus::Cancelled.as_str(),
    ];
    deliveries(db)
        .find_one_and_update(
            doc! { "_id": delivery_id, "status": { "$in": closed.to_vec() } },
            doc! {
                "$set": {
                    "status": DeliveryStatus::Pending.as_str(),
                    "schedule_step": 0_i32,
                    "next_attempt_at": DateTime::now(),
                },
                "$unset": { "error": "", "completed_at": "" },
            },
        )
        .return_document(ReturnDocument::After)
        .await
        .map_err(ServiceError::internal)?
        .ok_or_else(|| ServiceError::Conflict {
            field: "status",
            message: "la consegna non è più chiusa".to_string(),
        })
}
