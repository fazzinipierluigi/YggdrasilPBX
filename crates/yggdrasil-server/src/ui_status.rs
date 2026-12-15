//! Server function `tenant_system_status` e `platform_system_status` della dashboard: stato di Asterisk
//! (canale `AppState.asterisk_status`, ultima rigenerazione da
//! `AppState.regeneration`) e raggiungibilità di MongoDB (`ping`).
//!
//! La prima richiede `Stato: Lettura` sul tenant, la seconda la sessione di
//! piattaforma. Il controllo avviene prima di leggere qualunque dato.

use crate::tenant::AppState;
use crate::ui_auth::{LoginPage, STATO_LETTURA, require_platform, server_fn_failure};
use axum::http::StatusCode;
use leptos::prelude::{ServerFnError, use_context};
use std::sync::Arc;
use std::time::Duration;
use yggdrasil_asterisk_supervisor as supervisor;
use yggdrasil_db::MongoContext;
use yggdrasil_ui::server::{
    AsteriskState, AsteriskStatus, RegenerationOutcome, ReloadOutcome, SERVICE_UNAVAILABLE,
    StatusFuture, SystemStatus,
};

/// Attesa massima della risposta di MongoDB al `ping`. La dashboard si
/// aggiorna ogni 5 s: un `ping` più lento è già "non raggiungibile".
pub const PING_TIMEOUT: Duration = Duration::from_secs(2);

/// MongoDB a cui puntare il `ping` al posto di `AppState.mongo`: solo i test
/// lo mettono nel contesto (`ui::router_with_status_mongo`).
#[doc(hidden)]
#[derive(Clone)]
pub struct StatusMongo(pub Arc<MongoContext>);

/// Corpo di `tenant_system_status` per
/// [`yggdrasil_ui::server::StatusBackend`]: `Stato: Lettura` sul tenant.
pub fn tenant_system_status_backend(tenant: String) -> StatusFuture {
    Box::pin(async move {
        crate::ui_manage::tenant_guard(&tenant, Some(STATO_LETTURA)).await?;
        read_status(LoginPage::Tenant(&tenant)).await
    })
}

/// Corpo di `platform_system_status`: sessione di piattaforma.
pub fn platform_system_status_backend() -> StatusFuture {
    Box::pin(async move {
        require_platform().await?;
        read_status(LoginPage::Platform).await
    })
}

/// Stato di Asterisk e `ping` di MongoDB; l'accesso è già stato verificato.
async fn read_status(login: LoginPage<'_>) -> Result<SystemStatus, ServerFnError> {
    let Some(state) = use_context::<AppState>() else {
        tracing::error!("AppState assente dal contesto di system_status");
        return Err(server_fn_failure(
            StatusCode::SERVICE_UNAVAILABLE,
            SERVICE_UNAVAILABLE,
            login,
        ));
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
    let asterisk = convert(&state.asterisk_status.borrow(), state.regeneration.last());
    Ok(SystemStatus { asterisk, mongo_ok })
}

fn convert(
    status: &supervisor::AsteriskStatus,
    regeneration: Option<crate::services::RegenerationOutcome>,
) -> AsteriskStatus {
    AsteriskStatus {
        state: match status.state {
            supervisor::AsteriskState::Installing => AsteriskState::Installing,
            supervisor::AsteriskState::Starting => AsteriskState::Starting,
            supervisor::AsteriskState::Running => AsteriskState::Running,
            supervisor::AsteriskState::Restarting => AsteriskState::Restarting,
            supervisor::AsteriskState::StoppedByOperator => AsteriskState::StoppedByOperator,
            supervisor::AsteriskState::Stopped => AsteriskState::Stopped,
        },
        restarts: status.restarts,
        last_restart_unix: status.last_restart_unix,
        last_health_ok: status.last_health_ok,
        reloads: status.reloads,
        last_reload: status.last_reload.as_ref().map(|outcome| ReloadOutcome {
            at_unix: outcome.at_unix,
            ok: outcome.ok,
        }),
        last_regeneration: regeneration.map(|outcome| RegenerationOutcome {
            at_unix: outcome.at_unix,
            ok: outcome.ok,
            reloaded: outcome.reloaded,
        }),
    }
}
