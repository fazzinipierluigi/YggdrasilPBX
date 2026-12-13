//! Letture e scritture di `webhook_deliveries` e dei contatori dei webhook
//! (spec §10, §18). Ogni aggiornamento di una consegna ha un filtro sullo
//! stato atteso e mai un `upsert` (ruling P6): una consegna chiusa resta
//! chiusa e una cancellata non rinasce.

use futures::TryStreamExt;
use mongodb::bson::{DateTime, doc};
use mongodb::{Collection, Database};
use serde::{Deserialize, Serialize};
use yggdrasil_auth::webhook::{
    DeliveryDoc, DeliveryStatus, WEBHOOK_DELIVERIES_COLLECTION, WEBHOOKS_COLLECTION, WebhookDoc,
};
use yggdrasil_telephony::settings::PLATFORM_CONFIG_COLLECTION;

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
