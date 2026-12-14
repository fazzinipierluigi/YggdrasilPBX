//! Backend dei conteggi della dashboard
//! (`yggdrasil_ui::server::dashboard`).
//!
//! Del tenant: `Stato: Lettura` come la dashboard, e ogni riquadro solo con
//! `Elenco` sul suo modulo (gli stessi livelli della navigazione, dalla
//! stessa valutazione dei permessi). Ogni parte che non risponde (MongoDB,
//! ARI) è "non disponibile" nel suo riquadro, mai un errore della
//! dashboard.

use crate::services::active_calls::{known_calls, tenant_calls};
use crate::services::extensions;
use crate::services::platform_trunks::list_ip_trunks;
use crate::services::registration::{self, Registration, RegistrationStates};
use crate::tenant::{AppState, TenantContext};
use crate::ui_auth::STATO_LETTURA;
use crate::ui_manage::{TenantGuard, app_state, require_platform, tenant_guard};
use mongodb::bson::{Document, doc};
use yggdrasil_telephony::queue::QUEUES_COLLECTION;
use yggdrasil_telephony::route::{INBOUND_ROUTES_COLLECTION, OUTBOUND_ROUTES_COLLECTION};
use yggdrasil_telephony::trunk::{TRUNKS_COLLECTION, TrunkApproval, TrunkAuthMode};
use yggdrasil_ui::server::{
    AccessLevel, Counted, ExtensionCounts, ManageFuture, PlatformCounts, PlatformTrunkCounts,
    RouteCounts, TenantCounts, TrunkCounts,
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

/// Documenti di `collection` nel database del tenant che rispondono a
/// `filter`, senza leggerli.
async fn count_in(
    context: &TenantContext,
    collection: &str,
    filter: Document,
) -> Result<u32, mongodb::error::Error> {
    let total = context
        .db
        .collection::<Document>(collection)
        .count_documents(filter)
        .await?;
    Ok(u32::try_from(total).unwrap_or(u32::MAX))
}

/// Gli interni si leggono interi, non solo i numeri: un documento che non
/// si legge rende il riquadro "non disponibile", come nell'elenco.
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

async fn trunk_counts(context: &TenantContext) -> Counted<TrunkCounts> {
    let ip = TrunkAuthMode::Ip.as_storage_str();
    let approved = TrunkApproval::Approved.as_storage_str();
    let rejected = TrunkApproval::Rejected.as_storage_str();
    // Un trunk `ip` senza approvazione (scritto prima della migrazione v2) è
    // in attesa.
    let read = tokio::try_join!(
        count_in(context, TRUNKS_COLLECTION, doc! {}),
        count_in(
            context,
            TRUNKS_COLLECTION,
            doc! { "auth_mode": ip, "approval": { "$nin": [approved, rejected] } },
        ),
        count_in(
            context,
            TRUNKS_COLLECTION,
            doc! { "auth_mode": ip, "approval": rejected },
        ),
    );
    counted(read.map(|(total, pending, rejected)| TrunkCounts {
        total,
        pending,
        rejected,
    }))
}

async fn route_counts(context: &TenantContext) -> Counted<RouteCounts> {
    let read = tokio::try_join!(
        count_in(context, OUTBOUND_ROUTES_COLLECTION, doc! {}),
        count_in(context, INBOUND_ROUTES_COLLECTION, doc! {}),
    );
    counted(read.map(|(outbound, inbound)| RouteCounts { outbound, inbound }))
}

/// Canali del tenant (`Some`) o di tutta la piattaforma (`None`); il
/// conteggio non mostra numeri, quindi nessuna censura.
async fn call_count(state: &AppState, tenant: Option<&TenantContext>) -> Counted<u32> {
    let calls = match tenant {
        Some(tenant) => tenant_calls(state, tenant, true)
            .await
            .map(|calls| calls.map(|calls| count(calls.len()))),
        // Tutti i canali: il tenant di ciascuno non serve.
        None => Ok(known_calls(state).map(|calls| count(calls.len()))),
    };
    match calls {
        Ok(Some(calls)) => Counted::Known(calls),
        Ok(None) => Counted::Unavailable,
        Err(error) => counted(Err(format!("{error:?}"))),
    }
}

pub fn tenant_dashboard_counts(tenant: String) -> ManageFuture<TenantCounts> {
    Box::pin(async move {
        let TenantGuard {
            state,
            ctx: context,
            principal,
        } = tenant_guard(&tenant, Some(STATO_LETTURA)).await?;
        let permissions = crate::ui_auth::ui_permissions(&principal.roles, principal.elevated);
        let visible = |level: AccessLevel| level >= AccessLevel::Elenco;
        // I riquadri si leggono insieme; ognuno solo se visibile.
        let (extensions, queues, trunks, routes, calls) = tokio::join!(
            async {
                if visible(permissions.extensions) {
                    Some(extension_counts(&state, &context).await)
                } else {
                    None
                }
            },
            async {
                if visible(permissions.queues) {
                    Some(counted(
                        count_in(&context, QUEUES_COLLECTION, doc! {}).await,
                    ))
                } else {
                    None
                }
            },
            async {
                if visible(permissions.trunks) {
                    Some(trunk_counts(&context).await)
                } else {
                    None
                }
            },
            async {
                if visible(permissions.routes) {
                    Some(route_counts(&context).await)
                } else {
                    None
                }
            },
            async {
                if visible(permissions.active_calls) {
                    Some(call_count(&state, Some(&context)).await)
                } else {
                    None
                }
            },
        );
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
