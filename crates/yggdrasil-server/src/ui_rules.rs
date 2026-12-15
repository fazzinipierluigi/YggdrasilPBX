//! Backend delle server function delle regole delle rotte
//! (`yggdrasil_ui::server::rules`): controllo d'accesso sul tenant
//! dell'argomento, poi lo strato di servizio delle API REST
//! ([`crate::services::routes`]). Le regole si vedono con `Routes: Elenco`
//! e si modificano con `Routes: Scrittura` (spec, decisione 6).
//!
//! Le regole arrivano come JSON nel campo `rules` e si leggono direttamente
//! nei tipi del dominio (stessa forma di quelli della UI). Un riordino
//! riceve le regole intere nel nuovo ordine: il dominio lo scrive solo se
//! sono esattamente quelle salvate (Review Focus 5), altrimenti la pagina
//! dice di ricaricare.

use crate::services::ServiceError;
use crate::services::routes as service;
use crate::services::schedules as schedule_service;
use crate::services::trunks as trunk_service;
use crate::tenant::{AppState, TenantContext};
use crate::ui_manage::{
    Entity, TenantGuard, fail, redirect_to, rejected_field, tenant_guard, with_status,
};
use crate::ui_routes::{ROUTES_ELENCO, ROUTES_SCRITTURA};
use crate::ui_schedules::{convert, from_form};
use std::collections::HashSet;
use yggdrasil_telephony::route::{InboundRule, OutboundRule, TrunkGroup, TrunkStrategy};
use yggdrasil_ui::server::{
    INVALID_FALLBACK, INVALID_ROUTE_RULES, InboundRulesView, LIST_CHANGED, ManageError,
    ManageFuture, OutboundRulesView, parse_members,
};

/// Nomi degli orari del tenant.
async fn schedule_names(
    state: &AppState,
    context: &TenantContext,
    entity: Entity,
) -> Result<HashSet<String>, ManageError> {
    Ok(schedule_service::list(state, context)
        .await
        .map_err(|error| fail(error, entity))?
        .into_iter()
        .map(|schedule| schedule.name)
        .collect())
}

/// Nomi dei trunk del tenant.
async fn trunk_names(
    state: &AppState,
    context: &TenantContext,
) -> Result<HashSet<String>, ManageError> {
    Ok(trunk_service::list_trunks(state, context)
        .await
        .map_err(|error| fail(error, Entity::OutboundRoute))?
        .into_iter()
        .map(|trunk| trunk.name)
        .collect())
}

/// I nomi di `names` che non sono in `existing`, in ordine e senza doppioni.
fn missing<'a>(names: impl Iterator<Item = &'a String>, existing: &HashSet<String>) -> Vec<String> {
    let mut out: Vec<String> = names
        .filter(|name| !existing.contains(*name))
        .cloned()
        .collect();
    out.sort();
    out.dedup();
    out
}

/// Esito di un riordino: l'elenco cambiato nel frattempo (riordino
/// concorrente: 409; regole che non sono più quelle salvate: 422) è un
/// messaggio che dice di ricaricare, con lo stesso stato HTTP.
fn reorder_failed(error: ServiceError, entity: Entity) -> ManageError {
    let changed = matches!(
        error,
        ServiceError::Modified
            | ServiceError::Invalid { field: "rules", .. }
            | ServiceError::ExternalClassRequired { field: "rules" }
    );
    let status = error.status();
    let error = fail(error, entity);
    if changed {
        with_status(status, ManageError::general(LIST_CHANGED))
    } else {
        error
    }
}

// --- Rotte in entrata ------------------------------------------------------

pub fn inbound_route_rules(tenant: String, name: String) -> ManageFuture<Option<InboundRulesView>> {
    Box::pin(async move {
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = tenant_guard(&tenant, Some(ROUTES_ELENCO)).await?;
        let route = match service::get_inbound_route(&state, &context, &name).await {
            Ok(route) => route,
            Err(ServiceError::NotFound) => return Ok(None),
            Err(error) => return Err(fail(error, Entity::InboundRoute)),
        };
        let schedules = schedule_names(&state, &context, Entity::InboundRoute).await?;
        Ok(Some(InboundRulesView {
            missing_schedules: missing(route.rules.iter().map(|rule| &rule.schedule), &schedules),
            rules: convert(&route.rules)?,
            fallback: convert(&route.destination)?,
        }))
    })
}

pub fn inbound_rules_set(tenant: String, name: String, rules: String) -> ManageFuture<()> {
    Box::pin(async move {
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = tenant_guard(&tenant, Some(ROUTES_SCRITTURA)).await?;
        let rules: Vec<InboundRule> = from_form(&rules, "rules", INVALID_ROUTE_RULES)?;
        service::set_inbound_rules(&state, &context, &name, &rules)
            .await
            .map_err(crate::ui_call_apps::rules_error)?;
        // La rotta esiste con questo nome (appena modificata).
        redirect_to(&format!(
            "/{}/admin/inbound-routes/{name}?regole=1",
            context.slug.as_str()
        ));
        Ok(())
    })
}

pub fn inbound_rules_reorder(tenant: String, name: String, rules: String) -> ManageFuture<()> {
    Box::pin(async move {
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = tenant_guard(&tenant, Some(ROUTES_SCRITTURA)).await?;
        let rules: Vec<InboundRule> = from_form(&rules, "rules", INVALID_ROUTE_RULES)?;
        service::reorder_inbound_rules(&state, &context, &name, &rules)
            .await
            .map_err(|error| reorder_failed(error, Entity::InboundRoute))?;
        redirect_to(&format!(
            "/{}/admin/inbound-routes/{name}?ordine=1",
            context.slug.as_str()
        ));
        Ok(())
    })
}

// --- Rotte in uscita -------------------------------------------------------

pub fn outbound_route_rules(
    tenant: String,
    name: String,
) -> ManageFuture<Option<OutboundRulesView>> {
    Box::pin(async move {
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = tenant_guard(&tenant, Some(ROUTES_ELENCO)).await?;
        let route = match service::get_outbound_route(&state, &context, &name).await {
            Ok(route) => route,
            Err(ServiceError::NotFound) => return Ok(None),
            Err(error) => return Err(fail(error, Entity::OutboundRoute)),
        };
        let schedules = schedule_names(&state, &context, Entity::OutboundRoute).await?;
        // Che un trunk esista non dice altro del trunk: arriva a chi vede la
        // rotta, come lo stato del trunk nelle pagine delle rotte.
        let trunks = trunk_names(&state, &context).await?;
        let used_trunks = route
            .fallback
            .trunks
            .iter()
            .chain(route.rules.iter().flat_map(|rule| rule.group.trunks.iter()));
        Ok(Some(OutboundRulesView {
            missing_schedules: missing(
                route
                    .rules
                    .iter()
                    .filter_map(|rule| rule.conditions.schedule.as_ref()),
                &schedules,
            ),
            missing_trunks: missing(used_trunks, &trunks),
            rules: convert(&route.rules)?,
            fallback: convert(&route.fallback)?,
        }))
    })
}

pub fn outbound_rules_set(tenant: String, name: String, rules: String) -> ManageFuture<()> {
    Box::pin(async move {
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = tenant_guard(&tenant, Some(ROUTES_SCRITTURA)).await?;
        let rules: Vec<OutboundRule> = from_form(&rules, "rules", INVALID_ROUTE_RULES)?;
        service::set_outbound_rules(&state, &context, &name, &rules)
            .await
            .map_err(|error| fail(error, Entity::OutboundRoute))?;
        redirect_to(&format!(
            "/{}/admin/outbound-routes/{name}?regole=1",
            context.slug.as_str()
        ));
        Ok(())
    })
}

pub fn outbound_rules_reorder(tenant: String, name: String, rules: String) -> ManageFuture<()> {
    Box::pin(async move {
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = tenant_guard(&tenant, Some(ROUTES_SCRITTURA)).await?;
        let rules: Vec<OutboundRule> = from_form(&rules, "rules", INVALID_ROUTE_RULES)?;
        service::reorder_outbound_rules(&state, &context, &name, &rules)
            .await
            .map_err(|error| reorder_failed(error, Entity::OutboundRoute))?;
        redirect_to(&format!(
            "/{}/admin/outbound-routes/{name}?ordine=1",
            context.slug.as_str()
        ));
        Ok(())
    })
}

pub fn outbound_fallback_set(
    tenant: String,
    name: String,
    trunks: String,
    strategy: String,
) -> ManageFuture<()> {
    Box::pin(async move {
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = tenant_guard(&tenant, Some(ROUTES_SCRITTURA)).await?;
        let strategy = match strategy.as_str() {
            "ordered" => TrunkStrategy::Ordered,
            "cost" => TrunkStrategy::Cost,
            _ => return Err(rejected_field("fallback", INVALID_FALLBACK)),
        };
        let group = TrunkGroup {
            trunks: parse_members(&trunks),
            strategy,
        };
        service::set_outbound_fallback(&state, &context, &name, &group)
            .await
            .map_err(|error| fail(error, Entity::OutboundRoute))?;
        redirect_to(&format!(
            "/{}/admin/outbound-routes/{name}?gruppo=1",
            context.slug.as_str()
        ));
        Ok(())
    })
}
