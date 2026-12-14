//! Smistamento degli eventi del bus in consegne (spec §10.2).
//!
//! Per ogni evento: i webhook bersaglio dalla cache (accesi, non sospesi,
//! applicazione attiva, tipo permesso), la busta `full` o `masked` secondo
//! `PersonalData: Lettura`, `dropped` oltre [`MAX_PENDING`] consegne
//! `pending` (contate per tutti i bersagli con una sola aggregazione), un solo `insert_many` per evento e le `pending` in coda. Il bus
//! non aspetta mai: se il ricevitore resta indietro gli eventi persi non
//! producono consegne (`warn!` col numero).

use std::sync::Arc;

use mongodb::bson::DateTime;
use tokio::sync::broadcast;
use yggdrasil_auth::webhook::{DeliveryDoc, DeliveryKind, DeliveryStatus, EnvelopeView};
use yggdrasil_db::TenantSlug;

use super::MAX_PENDING;
use super::registry::numbers_visible;
use super::store;
use super::worker::QueuedDelivery;
use crate::events::bus::PublishedEvent;
use crate::services::ServiceError;
use crate::tenant::AppState;

/// Il task dello smistamento, fino a `state.shutdown`.
pub async fn run_dispatch(state: AppState) {
    let events = state.services.events().subscribe();
    dispatch_from(state, events).await;
}

/// Lo smistamento da un ricevitore già aperto (così nessun evento pubblicato
/// dopo l'avvio va perso).
pub(crate) async fn dispatch_from(
    state: AppState,
    mut events: broadcast::Receiver<Arc<PublishedEvent>>,
) {
    loop {
        let received = tokio::select! {
            biased;
            () = state.shutdown.cancelled() => return,
            received = events.recv() => received,
        };
        match received {
            Ok(event) => {
                if let Err(error) = dispatch_event(&state, &event).await {
                    tracing::warn!(
                        tenant = event.tenant,
                        event = event.id,
                        "consegne dei webhook non scritte: {error:?}"
                    );
                }
            }
            Err(broadcast::error::RecvError::Lagged(lost)) => {
                tracing::warn!("smistamento dei webhook in ritardo: {lost} eventi senza consegne");
            }
            Err(broadcast::error::RecvError::Closed) => return,
        }
    }
}

async fn dispatch_event(state: &AppState, event: &PublishedEvent) -> Result<(), ServiceError> {
    let Ok(slug) = TenantSlug::parse(&event.tenant) else {
        return Ok(());
    };
    let shared = state.services.webhooks();
    let Some(cache) = shared.registry().ensure(state, slug.as_str()).await else {
        return Ok(());
    };
    let targets = cache.targets(event.kind);
    if targets.is_empty() {
        return Ok(());
    }
    let db = state.mongo.tenant(&slug);
    let now = DateTime::now();
    let ids: Vec<String> = targets
        .iter()
        .map(|(webhook, _)| webhook.id.clone())
        .collect();
    let pending = store::count_pending_many(&db, &ids).await?;
    let mut docs = Vec::with_capacity(targets.len());
    for (webhook, app) in targets {
        let (view, body) = if numbers_visible(app) {
            (EnvelopeView::Full, &event.full)
        } else {
            (EnvelopeView::Masked, &event.masked)
        };
        let full = pending.get(&webhook.id).copied().unwrap_or(0) >= MAX_PENDING as u64;
        if full {
            tracing::warn!(
                tenant = slug.as_str(),
                webhook = webhook.id,
                event = event.id,
                "consegna scartata: il webhook ha già {MAX_PENDING} consegne in attesa"
            );
        }
        docs.push(DeliveryDoc {
            id: uuid::Uuid::new_v4().to_string(),
            webhook_id: webhook.id.clone(),
            app_id: webhook.app_id.clone(),
            kind: DeliveryKind::Event,
            event_id: Some(event.id.clone()),
            event_type: event.kind.to_string(),
            view,
            body: body.to_string(),
            status: if full {
                DeliveryStatus::Dropped
            } else {
                DeliveryStatus::Pending
            },
            error: None,
            attempts: Vec::new(),
            schedule_step: 0,
            next_attempt_at: (!full).then_some(now),
            created_at: now,
            completed_at: full.then_some(now),
        });
    }
    store::insert_deliveries(&db, &docs).await?;
    for doc in docs
        .iter()
        .filter(|doc| doc.status == DeliveryStatus::Pending)
    {
        shared.queue().push(QueuedDelivery {
            due_ms: now.timestamp_millis(),
            tenant: slug.as_str().to_string(),
            delivery_id: doc.id.clone(),
            webhook_id: doc.webhook_id.clone(),
        });
    }
    Ok(())
}
