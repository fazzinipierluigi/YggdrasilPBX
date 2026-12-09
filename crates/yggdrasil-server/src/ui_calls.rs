//! Backend delle server function delle chiamate attive
//! (`yggdrasil_ui::server::calls`): l'istantanea del servizio
//! [`crate::services::active_calls`] (stessa regola di API e TUI, cioè
//! `yggdrasil_ari::tenant_of` sugli slug di TUTTI i tenant), con i numeri
//! esterni mascherati a chi non ha `PersonalData: Lettura`.

use crate::services::active_calls::{platform_calls, tenant_calls};
use crate::services::extensions::list_extensions;
use crate::services::trunks::list_trunks;
use crate::tenant::{AppState, TenantContext};
use crate::ui_cdr::PERSONAL_DATA_LETTURA;
use crate::ui_manage::{Entity, also_allowed, app_state, fail, require_platform, tenant_call};
use std::collections::HashSet;
use yggdrasil_acl::{Level, Module, RequiredPermission};
use yggdrasil_ari::ActiveCall;
use yggdrasil_ui::server::{CallRow, CallsSnapshot, EndpointKind, ManageFuture};

pub const ACTIVE_CALLS_ELENCO: RequiredPermission = RequiredPermission {
    module: Module::ActiveCalls,
    level: Level::Elenco,
};

/// Ora del server in secondi Unix.
pub fn now_unix() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| {
            i64::try_from(elapsed.as_secs()).unwrap_or(i64::MAX)
        })
}

fn unavailable() -> CallsSnapshot {
    CallsSnapshot {
        available: false,
        now_unix: now_unix(),
        calls: Vec::new(),
    }
}

/// Numeri degli interni e nomi dei trunk del tenant, per dire che cosa è
/// l'endpoint di un canale; vuoti se MongoDB non risponde (l'endpoint resta
/// com'è).
async fn known_endpoints(
    state: &AppState,
    context: &TenantContext,
) -> (HashSet<String>, HashSet<String>) {
    let extensions = list_extensions(state, context)
        .await
        .map(|list| list.into_iter().map(|extension| extension.number).collect())
        .unwrap_or_default();
    let trunks = list_trunks(state, context)
        .await
        .map(|list| list.into_iter().map(|trunk| trunk.name).collect())
        .unwrap_or_default();
    (extensions, trunks)
}

pub fn active_calls_list(tenant: String) -> ManageFuture<CallsSnapshot> {
    Box::pin(async move {
        let (state, context) = tenant_call(&tenant, ACTIVE_CALLS_ELENCO).await?;
        let numbers_visible = also_allowed(&state, &tenant, PERSONAL_DATA_LETTURA).await;
        let Some(own) = tenant_calls(&state, &context, numbers_visible)
            .await
            .map_err(|error| fail(error, Entity::Extension))?
        else {
            return Ok(unavailable());
        };
        let slug = context.slug.as_str().to_string();
        let (extensions, trunks) = if own.is_empty() {
            (HashSet::new(), HashSet::new())
        } else {
            known_endpoints(&state, &context).await
        };
        let calls = own
            .into_iter()
            .map(|call| {
                // Dopo `calls_of_tenant` l'endpoint è `{slug}-{identificatore}`.
                let identifier = yggdrasil_ari::endpoint_identifier(&call.endpoint, &slug)
                    .unwrap_or(&call.endpoint)
                    .to_string();
                let endpoint_kind = if extensions.contains(&identifier) {
                    EndpointKind::Extension
                } else if trunks.contains(&identifier) {
                    EndpointKind::Trunk
                } else {
                    EndpointKind::Other
                };
                row(call, identifier, endpoint_kind, None)
            })
            .collect();
        Ok(CallsSnapshot {
            available: true,
            now_unix: now_unix(),
            calls,
        })
    })
}

pub fn platform_active_calls() -> ManageFuture<CallsSnapshot> {
    Box::pin(async move {
        require_platform().await?;
        let state = app_state()?;
        let Some(calls) = platform_calls(&state)
            .await
            .map_err(|error| fail(error, Entity::PlatformTrunk))?
        else {
            return Ok(unavailable());
        };
        let calls = calls
            .into_iter()
            .map(|(call, tenant)| {
                let endpoint = call.endpoint.clone();
                row(call, endpoint, EndpointKind::Other, tenant)
            })
            .collect();
        Ok(CallsSnapshot {
            available: true,
            now_unix: now_unix(),
            calls,
        })
    })
}

fn row(
    call: ActiveCall,
    endpoint: String,
    endpoint_kind: EndpointKind,
    tenant: Option<String>,
) -> CallRow {
    CallRow {
        channel_id: call.channel_id,
        channel: call.name,
        endpoint,
        endpoint_kind,
        tenant,
        caller: call.caller,
        connected: call.connected,
        state: call.state,
        since_unix: call.since_unix,
    }
}
