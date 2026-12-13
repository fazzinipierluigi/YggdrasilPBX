//! Webhook delle applicazioni nel canale locale (Fase 4, pezzo 9).
//!
//! Le stesse funzioni del pannello (`WebhooksBackend` nel
//! `MANAGE_BACKEND`), quindi la stessa guardia (`Applications: Lettura` per
//! leggere, `Scrittura` per il resto), gli stessi servizi e gli stessi testi
//! d'errore. Il segreto `whsec_…` esce solo nelle risposte di
//! `WebhookCreate` e `WebhookRotateSecret`, il corpo di una consegna solo a
//! chi ha `Dati personali`; nel log solo il nome dell'operazione.

use crate::ui_manage::MANAGE_BACKEND;
use serde::Serialize;
use serde_json::Value;
use yggdrasil_tui::{ManageError, Op};
use yggdrasil_ui::server::SERVICE_UNAVAILABLE;

fn json<T: Serialize>(result: Result<T, ManageError>) -> Result<Value, ManageError> {
    result.and_then(|value| {
        serde_json::to_value(value).map_err(|_| {
            tracing::error!("risposta dei webhook non serializzabile");
            ManageError::general(SERVICE_UNAVAILABLE)
        })
    })
}

/// `t`: il tenant della sessione.
pub(super) async fn run(op: Op, t: String) -> Result<Value, ManageError> {
    let b = MANAGE_BACKEND.webhooks;
    match op {
        Op::WebhooksList { app_id } => json((b.ui_webhooks_list)(t, app_id).await),
        Op::WebhookGet { app_id, webhook_id } => {
            json((b.ui_webhooks_get)(t, app_id, webhook_id).await)
        }
        Op::WebhookCreate { app_id, input } => json((b.ui_webhooks_create)(t, app_id, input).await),
        Op::WebhookUpdate {
            app_id,
            webhook_id,
            input,
        } => json((b.ui_webhooks_update)(t, app_id, webhook_id, input).await),
        Op::WebhookDelete { app_id, webhook_id } => {
            json((b.ui_webhooks_delete)(t, app_id, webhook_id).await)
        }
        Op::WebhookRotateSecret {
            app_id,
            webhook_id,
            keep_previous,
        } => json((b.ui_webhooks_rotate_secret)(t, app_id, webhook_id, keep_previous).await),
        Op::WebhookPing { app_id, webhook_id } => {
            json((b.ui_webhooks_ping)(t, app_id, webhook_id).await)
        }
        Op::WebhookDeliveries {
            app_id,
            webhook_id,
            status,
            after,
        } => json((b.ui_webhooks_deliveries)(t, app_id, webhook_id, status, after).await),
        Op::WebhookDelivery {
            app_id,
            webhook_id,
            delivery_id,
        } => json((b.ui_webhooks_delivery)(t, app_id, webhook_id, delivery_id).await),
        Op::WebhookDeliveryRetry {
            app_id,
            webhook_id,
            delivery_id,
        } => json((b.ui_webhooks_delivery_retry)(t, app_id, webhook_id, delivery_id).await),
        _ => Err(ManageError::general(SERVICE_UNAVAILABLE)),
    }
}
