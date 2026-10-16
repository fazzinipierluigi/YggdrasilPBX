//! Server function `system_status` della dashboard: stato di Asterisk
//! (canale `AppState.asterisk_status`) e raggiungibilità di MongoDB (`ping`).
//!
//! Con `tenant` richiede `Stato: Lettura` su quel tenant, senza la sessione di
//! piattaforma. Il controllo avviene prima di leggere qualunque dato.

use crate::tenant::AppState;
use crate::ui_auth::{STATO_LETTURA, require_platform, require_tenant};
use leptos::prelude::{ServerFnError, use_context};
use std::sync::Arc;
use std::time::Duration;
use yggdrasil_asterisk_supervisor as supervisor;
use yggdrasil_db::MongoContext;
use yggdrasil_ui::server::{
    AsteriskState, AsteriskStatus, SERVICE_UNAVAILABLE, StatusFuture, SystemStatus,
};

/// Attesa massima della risposta di MongoDB al `ping`. La dashboard si
/// aggiorna ogni 5 s: un `ping` più lento è già "non raggiungibile".
pub const PING_TIMEOUT: Duration = Duration::from_secs(2);

/// MongoDB a cui puntare il `ping` al posto di `AppState.mongo`: solo i test
/// lo mettono nel contesto (`ui::router_with_status_mongo`).
#[derive(Clone)]
pub struct StatusMongo(pub Arc<MongoContext>);

/// Corpo di `system_status` per `SessionBackend`-style: vedi
/// [`yggdrasil_ui::server::StatusBackend`].
pub fn system_status_backend(tenant: Option<String>) -> StatusFuture {
    Box::pin(system_status(tenant))
}

async fn system_status(tenant: Option<String>) -> Result<SystemStatus, ServerFnError> {
    match tenant.as_deref() {
        Some(tenant) => {
            require_tenant(tenant, STATO_LETTURA).await?;
        }
        None => {
            require_platform().await?;
        }
    }
    let Some(state) = use_context::<AppState>() else {
        tracing::error!("AppState assente dal contesto di system_status");
        return Err(ServerFnError::ServerError(SERVICE_UNAVAILABLE.to_string()));
    };
    let mongo = use_context::<StatusMongo>()
        .map(|status_mongo| status_mongo.0)
        .unwrap_or_else(|| state.mongo.clone());
    let mongo_ok = match mongo.ping(PING_TIMEOUT).await {
        Ok(()) => true,
        Err(error) => {
            tracing::warn!("ping di MongoDB fallito: {error}");
            false
        }
    };
    let asterisk = convert(&state.asterisk_status.borrow());
    Ok(SystemStatus { asterisk, mongo_ok })
}

fn convert(status: &supervisor::AsteriskStatus) -> AsteriskStatus {
    AsteriskStatus {
        state: match status.state {
            supervisor::AsteriskState::Installing => AsteriskState::Installing,
            supervisor::AsteriskState::Starting => AsteriskState::Starting,
            supervisor::AsteriskState::Running => AsteriskState::Running,
            supervisor::AsteriskState::Restarting => AsteriskState::Restarting,
            supervisor::AsteriskState::Stopped => AsteriskState::Stopped,
        },
        restarts: status.restarts,
        last_restart_unix: status.last_restart_unix,
        last_health_ok: status.last_health_ok,
    }
}
