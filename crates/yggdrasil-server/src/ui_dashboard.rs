//! Backend dei conteggi della dashboard
//! (`yggdrasil_ui::server::dashboard`).
//!
//! Del tenant: `Stato: Lettura` come la dashboard, e ogni riquadro solo con
//! `Elenco` sul suo modulo (gli stessi livelli della navigazione, dalla
//! stessa valutazione dei permessi). Ogni parte che non risponde (MongoDB,
//! ARI) è "non disponibile" nel suo riquadro, mai un errore della
//! dashboard.

use crate::active_calls::calls_of_tenant;
use crate::services::platform_trunks::list_ip_trunks;
use crate::services::registration::{self, Registration, RegistrationStates};
use crate::services::{extensions, queues, routes, trunks};
use crate::tenant::{AppState, TenantContext};
use crate::ui_auth::STATO_LETTURA;
use crate::ui_calls::{all_slugs, known_calls};
use crate::ui_manage::{app_state, require_platform};
use yggdrasil_telephony::trunk::{TrunkApproval, TrunkAuthMode};
use yggdrasil_ui::server::{
    AccessLevel, Counted, ExtensionCounts, ManageError, ManageFuture, PlatformCounts,
    PlatformTrunkCounts, RouteCounts, TenantCounts, TrunkCounts,
};

fn count(len: usize) -> u32 {
    u32::try_from(len).unwrap_or(u32::MAX)
}

/// `Known` se la lettura è riuscita, altrimenti `Unavailable` (e il log).
fn counted<T, E: std::fmt::Display>(outcome: Result<T, E>) -> Counted<T> {
    match outcome {
        Ok(value) => Counted::Known(value),
        Err(error) => {
            tracing::warn!("conteggio della dashboard non disponibile: {error}");
            Counted::Unavailable
        }
    }
}

async fn extension_counts(state: &AppState, context: &TenantContext) -> Counted<ExtensionCounts> {
    let list = match extensions::list_extensions(state, context).await {
        Ok(list) => list,
        Err(error) => return counted(Err(format!("{error:?}"))),
    };
    let registered = match registration::states(state, context.slug.as_str()).await {
        RegistrationStates::Unavailable => None,
        RegistrationStates::Known(states) => Some(count(
            list.iter()
                .filter(|extension| states.get(&extension.number) == Some(&Registration::Online))
                .count(),
        )),
    };
    Counted::Known(ExtensionCounts {
        total: count(list.len()),
        registered,
    })
}

async fn trunk_counts(state: &AppState, context: &TenantContext) -> Counted<TrunkCounts> {
    counted(
        trunks::list_trunks(state, context)
            .await
            .map(|list| {
                let ip_with = |approval: TrunkApproval| {
                    count(
                        list.iter()
                            .filter(|trunk| {
                                trunk.auth_mode == TrunkAuthMode::Ip
                                    && trunk.approval.unwrap_or(TrunkApproval::Pending) == approval
                            })
                            .count(),
                    )
                };
                TrunkCounts {
                    total: count(list.len()),
                    pending: ip_with(TrunkApproval::Pending),
                    rejected: ip_with(TrunkApproval::Rejected),
                }
            })
            .map_err(|error| format!("{error:?}")),
    )
}

async fn route_counts(state: &AppState, context: &TenantContext) -> Counted<RouteCounts> {
    let outbound = routes::list_outbound_routes(state, context).await;
    let inbound = routes::list_inbound_routes(state, context).await;
    counted(match (outbound, inbound) {
        (Ok(outbound), Ok(inbound)) => Ok(RouteCounts {
            outbound: count(outbound.len()),
            inbound: count(inbound.len()),
        }),
        (Err(error), _) | (_, Err(error)) => Err(format!("{error:?}")),
    })
}

async fn call_count(state: &AppState, tenant: Option<&str>) -> Counted<u32> {
    let Some(calls) = known_calls(state) else {
        return Counted::Unavailable;
    };
    let Some(tenant) = tenant else {
        return Counted::Known(count(calls.len()));
    };
    counted(
        all_slugs(state)
            .await
            .map(|slugs| count(calls_of_tenant(calls, &slugs, tenant).len()))
            .map_err(|error| format!("{error:?}")),
    )
}

pub fn tenant_dashboard_counts(tenant: String) -> ManageFuture<TenantCounts> {
    Box::pin(async move {
        let (user, permissions) =
            crate::ui_auth::require_tenant_with_permissions(&tenant, STATO_LETTURA)
                .await
                .map_err(ManageError::from)?;
        let state = app_state()?;
        let context = TenantContext {
            db: state.mongo.tenant(&user.tenant),
            slug: user.tenant,
        };
        let visible = |level: AccessLevel| level >= AccessLevel::Elenco;
        let extensions = if visible(permissions.extensions) {
            Some(extension_counts(&state, &context).await)
        } else {
            None
        };
        let queues = if visible(permissions.queues) {
            Some(counted(
                queues::list_queues(&state, &context)
                    .await
                    .map(|list| count(list.len()))
                    .map_err(|error| format!("{error:?}")),
            ))
        } else {
            None
        };
        let trunks = if visible(permissions.trunks) {
            Some(trunk_counts(&state, &context).await)
        } else {
            None
        };
        let routes = if visible(permissions.routes) {
            Some(route_counts(&state, &context).await)
        } else {
            None
        };
        let calls = if visible(permissions.active_calls) {
            Some(call_count(&state, Some(context.slug.as_str())).await)
        } else {
            None
        };
        Ok(TenantCounts {
            extensions,
            queues,
            trunks,
            routes,
            calls,
        })
    })
}

pub fn platform_dashboard_counts() -> ManageFuture<PlatformCounts> {
    Box::pin(async move {
        require_platform().await?;
        let state = app_state()?;
        let ip_trunks = counted(
            list_ip_trunks(&state)
                .await
                .map(|list| {
                    let with = |approval: TrunkApproval| {
                        count(
                            list.iter()
                                .filter(|trunk| trunk.approval == approval)
                                .count(),
                        )
                    };
                    PlatformTrunkCounts {
                        pending: with(TrunkApproval::Pending),
                        approved: with(TrunkApproval::Approved),
                        rejected: with(TrunkApproval::Rejected),
                    }
                })
                .map_err(|error| format!("{error:?}")),
        );
        let calls = call_count(&state, None).await;
        Ok(PlatformCounts { ip_trunks, calls })
    })
}
