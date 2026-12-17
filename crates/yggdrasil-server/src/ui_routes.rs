//! Backend delle server function delle pagine delle rotte
//! (`yggdrasil_ui::server::routes`): controllo d'accesso sul tenant
//! dell'argomento, poi lo strato di servizio delle API REST
//! ([`crate::services::routes`]).
//!
//! I dati di altri moduli arrivano solo a chi ha `Elenco` su quel modulo
//! ([`crate::ui_manage::TenantGuard::allowed`]): trunk da scegliere (`Trunks`), interni
//! (`Extensions`) e code (`Queues`) come destinazioni o come numeri che
//! hanno la precedenza sulle rotte. Lo stato del trunk di una rotta (se la
//! rotta instrada) arriva invece a chiunque veda la rotta: riguarda la rotta
//! del proprio tenant e non dice altro del trunk.

use crate::services::ServiceError;
use crate::services::extensions as extension_service;
use crate::services::queues as queue_service;
use crate::services::routes::{
    self as service, InboundRouteChanges, InboundRouteInfo, NewInboundRoute, NewOutboundRoute,
    OutboundRouteChanges, OutboundRouteInfo,
};
use crate::services::trunks as trunk_service;
use crate::tenant::{AppState, TenantContext};
use crate::ui_extensions::EXTENSIONS_ELENCO;
use crate::ui_manage::{Entity, TenantGuard, fail, redirect_to, rejected_field, tenant_guard};
use crate::ui_queues::QUEUES_ELENCO;
use crate::ui_trunks::TRUNKS_ELENCO;
use std::collections::HashMap;
use yggdrasil_acl::{Level, Module, RequiredPermission};
use yggdrasil_telephony::route::{Destination, DestinationKind, MoveDirection};
use yggdrasil_telephony::trunk::{TrunkApproval, TrunkAuthMode};
use yggdrasil_ui::server::{
    DestinationOption, DestinationType, INVALID_DESTINATION_TYPE, INVALID_DIRECTION,
    INVALID_PRIORITY, INVALID_STRIP, InboundFormOptions, InboundRouteInput, InboundRouteList,
    InboundRouteRow, LIST_CHANGED, MOVE_DOWN, MOVE_UP, ManageError, ManageFuture,
    OutboundFormOptions, OutboundRouteDetail, OutboundRouteInput, OutboundRouteList,
    OutboundRouteRow, RouteTrunkState, TrunkOption, UNSUPPORTED_DESTINATION,
};

pub const ROUTES_ELENCO: RequiredPermission = RequiredPermission {
    module: Module::Routes,
    level: Level::Elenco,
};
pub const ROUTES_LETTURA: RequiredPermission = RequiredPermission {
    module: Module::Routes,
    level: Level::Lettura,
};
pub const ROUTES_SCRITTURA: RequiredPermission = RequiredPermission {
    module: Module::Routes,
    level: Level::Scrittura,
};

/// Distanza fra la priorità proposta per una nuova rotta e l'ultima: lascia
/// spazio per inserirne altre in mezzo scrivendo la priorità a mano.
const PRIORITY_STEP: u32 = 10;

/// Trunk del tenant come li vede una rotta: stato (instrada o no) e
/// descrizione, per nome.
async fn trunks_of(
    state: &AppState,
    context: &TenantContext,
) -> Result<HashMap<String, TrunkOption>, ManageError> {
    let trunks = trunk_service::list_trunks(state, context)
        .await
        .map_err(|error| fail(error, Entity::Trunk))?;
    Ok(trunks
        .into_iter()
        .map(|trunk| {
            let state = match (trunk.auth_mode, trunk.approval) {
                (TrunkAuthMode::Registration, _)
                | (TrunkAuthMode::Ip, Some(TrunkApproval::Approved)) => RouteTrunkState::Active,
                (TrunkAuthMode::Ip, Some(TrunkApproval::Rejected)) => RouteTrunkState::Rejected,
                (TrunkAuthMode::Ip, Some(TrunkApproval::Pending) | None) => {
                    RouteTrunkState::Pending
                }
            };
            (
                trunk.name.clone(),
                TrunkOption {
                    name: trunk.name,
                    display_name: trunk.display_name,
                    state,
                },
            )
        })
        .collect())
}

/// Trunk visibili all'utente (`Trunks: Elenco`), altrimenti `None`.
async fn visible_trunks(
    guard: &TenantGuard,
) -> Result<Option<HashMap<String, TrunkOption>>, ManageError> {
    if guard.allowed(TRUNKS_ELENCO) {
        Ok(Some(trunks_of(&guard.state, &guard.ctx).await?))
    } else {
        Ok(None)
    }
}

/// Stato del trunk `name` (inesistente se manca). Arriva a chiunque veda la
/// rotta: dice solo se la rotta instrada, nessun altro dato del trunk.
fn trunk_state(trunks: &HashMap<String, TrunkOption>, name: &str) -> RouteTrunkState {
    trunks
        .get(name)
        .map(|trunk| trunk.state)
        .unwrap_or(RouteTrunkState::Missing)
}

/// Priorità proposta per una nuova rotta: [`PRIORITY_STEP`] dopo l'ultima,
/// o subito dopo se non c'è spazio; se l'ultima è `u32::MAX`, la prima
/// libera (come la priorità temporanea del riordino).
fn next_priority(used: &[u32]) -> u32 {
    let Some(&max) = used.iter().max() else {
        return PRIORITY_STEP;
    };
    if let Some(next) = max.checked_add(PRIORITY_STEP).or(max.checked_add(1)) {
        return next;
    }
    let used: std::collections::HashSet<u32> = used.iter().copied().collect();
    (0..=u32::MAX)
        .find(|priority| !used.contains(priority))
        .unwrap_or(max)
}

/// Numeri di interni e code del tenant (hanno la precedenza sulle rotte),
/// ognuno solo con `Elenco` sul suo modulo.
async fn local_numbers(guard: &TenantGuard) -> Result<(Vec<String>, Vec<String>), ManageError> {
    let (state, context) = (&guard.state, &guard.ctx);
    let extensions = if guard.allowed(EXTENSIONS_ELENCO) {
        extension_service::list_extensions(state, context)
            .await
            .map_err(|error| fail(error, Entity::OutboundRoute))?
            .into_iter()
            .map(|extension| extension.number)
            .collect()
    } else {
        Vec::new()
    };
    let queues = if guard.allowed(QUEUES_ELENCO) {
        queue_service::list_queues(state, context)
            .await
            .map_err(|error| fail(error, Entity::OutboundRoute))?
            .into_iter()
            .map(|queue| queue.number)
            .collect()
    } else {
        Vec::new()
    };
    Ok((extensions, queues))
}

/// Trunk da scegliere, ordinati per nome.
fn trunk_options(trunks: HashMap<String, TrunkOption>) -> Vec<TrunkOption> {
    let mut options: Vec<TrunkOption> = trunks.into_values().collect();
    options.sort_by(|a, b| a.name.cmp(&b.name));
    options
}

fn outbound_row(
    route: OutboundRouteInfo,
    trunks: &HashMap<String, TrunkOption>,
) -> OutboundRouteRow {
    OutboundRouteRow {
        trunk_state: Some(trunk_state(trunks, &route.trunk)),
        name: route.name,
        priority: route.priority,
        pattern: route.pattern,
        strip: route.strip,
        prepend: route.prepend,
        trunk: route.trunk,
        caller_id: route.caller_id,
    }
}

/// Tipo della destinazione per il pannello.
fn kind_to_ui(kind: DestinationKind) -> DestinationType {
    match kind {
        DestinationKind::Extension => DestinationType::Extension,
        DestinationKind::Queue => DestinationType::Queue,
        DestinationKind::Ivr => DestinationType::Ivr,
        DestinationKind::RingGroup => DestinationType::RingGroup,
        DestinationKind::Sound => DestinationType::Sound,
        DestinationKind::Hangup => DestinationType::Hangup,
        DestinationKind::External => DestinationType::External,
        DestinationKind::Voicemail => DestinationType::Voicemail,
        DestinationKind::VoicemailMain => DestinationType::VoicemailMain,
        DestinationKind::Conference => DestinationType::Conference,
        DestinationKind::Actuator => DestinationType::Actuator,
        DestinationKind::DynamicRoute => DestinationType::DynamicRoute,
    }
}

fn inbound_row(route: InboundRouteInfo, trunks: &HashMap<String, TrunkOption>) -> InboundRouteRow {
    InboundRouteRow {
        trunk_state: Some(trunk_state(trunks, &route.trunk)),
        name: route.name,
        trunk: route.trunk,
        did: route.did,
        destination_type: kind_to_ui(route.destination.kind),
        destination_priority: route.destination.priority,
        destination_number: route.destination.number,
        external_class: route.external_class,
    }
}

/// Priorità dal testo del modulo.
fn priority_from_form(value: &str) -> Result<u32, ManageError> {
    value
        .trim()
        .parse::<u32>()
        .map_err(|_| rejected_field("priority", INVALID_PRIORITY))
}

/// Cifre da togliere dal testo del modulo (il limite di 20 lo controlla il
/// dominio).
fn strip_from_form(value: &str) -> Result<u8, ManageError> {
    value
        .trim()
        .parse::<u8>()
        .map_err(|_| rejected_field("strip", INVALID_STRIP))
}

fn destination_from_form(
    kind: &str,
    number: String,
    priority: Option<&str>,
) -> Result<Destination, ManageError> {
    let kind = match DestinationType::from_value(kind) {
        Some(DestinationType::Extension) => DestinationKind::Extension,
        Some(DestinationType::Queue) => DestinationKind::Queue,
        Some(DestinationType::Ivr) => DestinationKind::Ivr,
        Some(DestinationType::RingGroup) => DestinationKind::RingGroup,
        Some(DestinationType::Sound) => DestinationKind::Sound,
        Some(DestinationType::Hangup) => DestinationKind::Hangup,
        Some(DestinationType::External) => DestinationKind::External,
        Some(DestinationType::Voicemail) => DestinationKind::Voicemail,
        Some(DestinationType::VoicemailMain) => DestinationKind::VoicemailMain,
        Some(DestinationType::Conference) => DestinationKind::Conference,
        Some(DestinationType::Actuator) => DestinationKind::Actuator,
        Some(DestinationType::DynamicRoute) => DestinationKind::DynamicRoute,
        Some(DestinationType::Unsupported) | None => {
            return Err(rejected_field("destination_type", INVALID_DESTINATION_TYPE));
        }
    };
    let priority = match priority.map(str::trim).filter(|text| !text.is_empty()) {
        Some(text) if kind == DestinationKind::Queue => Some(
            text.parse::<u8>()
                .map_err(|_| rejected_field("destination_number", INVALID_DESTINATION_TYPE))?,
        ),
        _ => None,
    };
    // L'accesso alle caselle non ha un elemento.
    let number = if kind == DestinationKind::VoicemailMain {
        String::new()
    } else {
        number.trim().to_string()
    };
    Ok(Destination {
        kind,
        number,
        priority,
        greeting: None,
    })
}

// --- Rotte in uscita -------------------------------------------------------

pub fn outbound_routes_list(tenant: String) -> ManageFuture<OutboundRouteList> {
    Box::pin(async move {
        let guard = tenant_guard(&tenant, Some(ROUTES_ELENCO)).await?;
        let (state, context) = (&guard.state, &guard.ctx);
        let routes = service::list_outbound_routes(state, context)
            .await
            .map_err(|error| fail(error, Entity::OutboundRoute))?;
        let trunks = trunks_of(state, context).await?;
        let trunks_visible = guard.allowed(TRUNKS_ELENCO);
        let (extension_numbers, queue_numbers) = local_numbers(&guard).await?;
        Ok(OutboundRouteList {
            trunks_visible,
            rows: routes
                .into_iter()
                .map(|route| outbound_row(route, &trunks))
                .collect(),
            extension_numbers,
            queue_numbers,
        })
    })
}

pub fn outbound_route_get(
    tenant: String,
    name: String,
) -> ManageFuture<Option<OutboundRouteDetail>> {
    Box::pin(async move {
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = tenant_guard(&tenant, Some(ROUTES_LETTURA)).await?;
        // L'elenco intero dà anche la posizione nell'ordine di valutazione.
        let routes = service::list_outbound_routes(&state, &context)
            .await
            .map_err(|error| fail(error, Entity::OutboundRoute))?;
        let total = routes.len();
        let Some((index, route)) = routes
            .into_iter()
            .enumerate()
            .find(|(_, route)| route.name == name)
        else {
            return Ok(None);
        };
        let trunks = trunks_of(&state, &context).await?;
        Ok(Some(OutboundRouteDetail {
            route: outbound_row(route, &trunks),
            position: index + 1,
            total,
        }))
    })
}

pub fn outbound_route_options(tenant: String) -> ManageFuture<OutboundFormOptions> {
    Box::pin(async move {
        let guard = tenant_guard(&tenant, Some(ROUTES_SCRITTURA)).await?;
        let (state, context) = (&guard.state, &guard.ctx);
        let routes = service::list_outbound_routes(state, context)
            .await
            .map_err(|error| fail(error, Entity::OutboundRoute))?;
        let used: Vec<u32> = routes.iter().map(|route| route.priority).collect();
        let next_priority = next_priority(&used);
        let trunks = visible_trunks(&guard).await?;
        Ok(OutboundFormOptions {
            trunks: trunks.map(trunk_options),
            next_priority,
        })
    })
}

pub fn outbound_route_create(tenant: String, input: OutboundRouteInput) -> ManageFuture<()> {
    Box::pin(async move {
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = tenant_guard(&tenant, Some(ROUTES_SCRITTURA)).await?;
        let priority = priority_from_form(&input.priority)?;
        let strip = strip_from_form(&input.strip)?;
        let created = service::create_outbound_route(
            &state,
            &context,
            NewOutboundRoute {
                name: input.name,
                priority,
                pattern: input.pattern.trim().to_string(),
                strip,
                prepend: input.prepend.trim().to_string(),
                trunk: input.trunk,
                caller_id: Some(input.caller_id.trim().to_string()),
            },
        )
        .await
        .map_err(|error| fail(error, Entity::OutboundRoute))?;
        redirect_to(&format!(
            "/{}/admin/outbound-routes/{}?creata=1",
            context.slug.as_str(),
            created.name
        ));
        Ok(())
    })
}

pub fn outbound_route_update(tenant: String, input: OutboundRouteInput) -> ManageFuture<()> {
    Box::pin(async move {
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = tenant_guard(&tenant, Some(ROUTES_SCRITTURA)).await?;
        let priority = priority_from_form(&input.priority)?;
        let strip = strip_from_form(&input.strip)?;
        service::update_outbound_route(
            &state,
            &context,
            &input.name,
            OutboundRouteChanges {
                priority,
                pattern: input.pattern.trim().to_string(),
                strip,
                prepend: input.prepend.trim().to_string(),
                trunk: input.trunk,
                caller_id: Some(input.caller_id.trim().to_string()),
            },
        )
        .await
        .map_err(|error| fail(error, Entity::OutboundRoute))?;
        // La rotta esiste con questo nome (appena modificata).
        redirect_to(&format!(
            "/{}/admin/outbound-routes/{}?salvata=1",
            context.slug.as_str(),
            input.name
        ));
        Ok(())
    })
}

pub fn outbound_route_delete(tenant: String, name: String) -> ManageFuture<()> {
    Box::pin(async move {
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = tenant_guard(&tenant, Some(ROUTES_SCRITTURA)).await?;
        service::delete_outbound_route(&state, &context, &name)
            .await
            .map_err(|error| fail(error, Entity::OutboundRoute))?;
        redirect_to(&format!(
            "/{}/admin/outbound-routes?eliminata={name}",
            context.slug.as_str()
        ));
        Ok(())
    })
}

pub fn outbound_route_move(tenant: String, name: String, direction: String) -> ManageFuture<()> {
    Box::pin(async move {
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = tenant_guard(&tenant, Some(ROUTES_SCRITTURA)).await?;
        let direction = match direction.as_str() {
            MOVE_UP => MoveDirection::Up,
            MOVE_DOWN => MoveDirection::Down,
            _ => return Err(rejected_field("direction", INVALID_DIRECTION)),
        };
        service::move_outbound_route(&state, &context, &name, direction)
            .await
            .map_err(|error| {
                // L'elenco è cambiato nel frattempo: un messaggio che dice
                // di ricaricare l'elenco (lo stato resta 409).
                let modified = error == ServiceError::Modified;
                let error = fail(error, Entity::OutboundRoute);
                if modified {
                    ManageError::general(LIST_CHANGED)
                } else {
                    error
                }
            })
    })
}

// --- Rotte in entrata ------------------------------------------------------

pub fn inbound_routes_list(tenant: String) -> ManageFuture<InboundRouteList> {
    Box::pin(async move {
        let guard = tenant_guard(&tenant, Some(ROUTES_ELENCO)).await?;
        let (state, context) = (&guard.state, &guard.ctx);
        let routes = service::list_inbound_routes(state, context)
            .await
            .map_err(|error| fail(error, Entity::InboundRoute))?;
        let trunks = trunks_of(state, context).await?;
        let trunks_visible = guard.allowed(TRUNKS_ELENCO);
        Ok(InboundRouteList {
            trunks_visible,
            rows: routes
                .into_iter()
                .map(|route| inbound_row(route, &trunks))
                .collect(),
        })
    })
}

pub fn inbound_route_get(tenant: String, name: String) -> ManageFuture<Option<InboundRouteRow>> {
    Box::pin(async move {
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = tenant_guard(&tenant, Some(ROUTES_LETTURA)).await?;
        let route = match service::get_inbound_route(&state, &context, &name).await {
            Ok(route) => route,
            Err(ServiceError::NotFound) => return Ok(None),
            Err(error) => return Err(fail(error, Entity::InboundRoute)),
        };
        let trunks = trunks_of(&state, &context).await?;
        Ok(Some(inbound_row(route, &trunks)))
    })
}

pub fn inbound_route_options(tenant: String) -> ManageFuture<InboundFormOptions> {
    Box::pin(async move {
        let guard = tenant_guard(&tenant, Some(ROUTES_SCRITTURA)).await?;
        let (state, context) = (&guard.state, &guard.ctx);
        let trunks = visible_trunks(&guard).await?.map(trunk_options);
        let extensions = if guard.allowed(EXTENSIONS_ELENCO) {
            let extensions = extension_service::list_extensions(state, context)
                .await
                .map_err(|error| fail(error, Entity::InboundRoute))?;
            Some(
                extensions
                    .into_iter()
                    .map(|extension| DestinationOption {
                        number: extension.number,
                        display_name: extension.display_name,
                    })
                    .collect(),
            )
        } else {
            None
        };
        let queues = if guard.allowed(QUEUES_ELENCO) {
            let queues = queue_service::list_queues(state, context)
                .await
                .map_err(|error| fail(error, Entity::InboundRoute))?;
            Some(
                queues
                    .into_iter()
                    .map(|queue| DestinationOption {
                        number: queue.number,
                        display_name: queue.display_name,
                    })
                    .collect(),
            )
        } else {
            None
        };
        let apps = crate::ui_call_apps::destination_lists(&guard).await?;
        Ok(InboundFormOptions {
            trunks,
            extensions,
            queues,
            ivrs: apps.ivrs,
            ring_groups: apps.ring_groups,
            sounds: apps.sounds,
            classes: apps.classes,
        })
    })
}

pub fn inbound_route_create(tenant: String, input: InboundRouteInput) -> ManageFuture<()> {
    Box::pin(async move {
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = tenant_guard(&tenant, Some(ROUTES_SCRITTURA)).await?;
        let destination = destination_from_form(
            &input.destination_type,
            input.destination_number,
            input.destination_priority.as_deref(),
        )?;
        let external_class = input
            .external_class
            .map(|class| class.trim().to_string())
            .filter(|class| !class.is_empty());
        let created = service::create_inbound_route(
            &state,
            &context,
            NewInboundRoute {
                name: input.name,
                trunk: input.trunk,
                did: input.did.trim().to_string(),
                destination,
                external_class,
            },
        )
        .await
        .map_err(crate::ui_call_apps::route_error)?;
        redirect_to(&format!(
            "/{}/admin/inbound-routes/{}?creata=1",
            context.slug.as_str(),
            created.name
        ));
        Ok(())
    })
}

pub fn inbound_route_update(tenant: String, input: InboundRouteInput) -> ManageFuture<()> {
    Box::pin(async move {
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = tenant_guard(&tenant, Some(ROUTES_SCRITTURA)).await?;
        let current = service::get_inbound_route(&state, &context, &input.name)
            .await
            .map_err(|error| fail(error, Entity::InboundRoute))?;
        // Chi non manda priorità e classe gestisce solo interni e code: una
        // destinazione d'altro tipo non si riscrive.
        let full_editor = input.full_editor;
        let simple = matches!(
            current.destination.kind,
            DestinationKind::Extension | DestinationKind::Queue
        );
        if !full_editor && !simple {
            return Err(rejected_field("destination_type", UNSUPPORTED_DESTINATION));
        }
        let priority = if full_editor {
            input.destination_priority.clone()
        } else {
            // La priorità letta resta se il tipo resta `queue`.
            current.destination.priority.map(|p| p.to_string())
        };
        let mut destination = destination_from_form(
            &input.destination_type,
            input.destination_number,
            priority.as_deref(),
        )?;
        // Il modulo della rotta (web e TUI) non porta il saluto della
        // casella: se la destinazione resta una casella, resta quello
        // salvato (anche da REST).
        if destination.kind == DestinationKind::Voicemail
            && current.destination.kind == DestinationKind::Voicemail
        {
            destination.greeting = current.destination.greeting;
        }
        let class = input
            .external_class
            .map(|class| class.trim().to_string())
            .filter(|class| !class.is_empty());
        let changes = InboundRouteChanges {
            trunk: input.trunk,
            did: input.did.trim().to_string(),
            destination,
        };
        // Il modulo completo scrive destinazione e classe insieme: un
        // rifiuto non lascia una classe cambiata.
        let outcome = if full_editor {
            service::update_inbound_route_with_class(&state, &context, &input.name, changes, class)
                .await
        } else {
            service::update_inbound_route(&state, &context, &input.name, changes).await
        };
        outcome.map_err(crate::ui_call_apps::route_error)?;
        redirect_to(&format!(
            "/{}/admin/inbound-routes/{}?salvata=1",
            context.slug.as_str(),
            input.name
        ));
        Ok(())
    })
}

pub fn inbound_route_delete(tenant: String, name: String) -> ManageFuture<()> {
    Box::pin(async move {
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = tenant_guard(&tenant, Some(ROUTES_SCRITTURA)).await?;
        service::delete_inbound_route(&state, &context, &name)
            .await
            .map_err(|error| fail(error, Entity::InboundRoute))?;
        redirect_to(&format!(
            "/{}/admin/inbound-routes?eliminata={name}",
            context.slug.as_str()
        ));
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// I tipi che il pannello non gestisce ancora non diventano «Interno».
    #[test]
    fn every_kind_is_shown_as_itself() {
        for (kind, shown) in [
            (DestinationKind::Extension, DestinationType::Extension),
            (DestinationKind::Queue, DestinationType::Queue),
            (DestinationKind::Ivr, DestinationType::Ivr),
            (DestinationKind::RingGroup, DestinationType::RingGroup),
            (DestinationKind::Sound, DestinationType::Sound),
            (DestinationKind::Hangup, DestinationType::Hangup),
            (DestinationKind::External, DestinationType::External),
            (DestinationKind::Voicemail, DestinationType::Voicemail),
            (
                DestinationKind::VoicemailMain,
                DestinationType::VoicemailMain,
            ),
            (DestinationKind::Conference, DestinationType::Conference),
        ] {
            assert_eq!(kind_to_ui(kind), shown);
        }
        assert!(!DestinationType::ALL.contains(&DestinationType::Unsupported));
    }

    #[test]
    fn the_proposed_priority_follows_the_last_or_takes_the_first_free() {
        assert_eq!(next_priority(&[]), PRIORITY_STEP);
        assert_eq!(next_priority(&[10, 30, 20]), 40);
        // Oltre il massimo: subito dopo l'ultima, se c'è spazio.
        assert_eq!(next_priority(&[u32::MAX - 3]), u32::MAX - 2);
        // L'ultima è `u32::MAX`: la prima libera, mai una già usata.
        assert_eq!(next_priority(&[0, 1, u32::MAX]), 2);
    }
}
