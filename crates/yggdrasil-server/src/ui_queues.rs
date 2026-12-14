//! Backend delle server function delle pagine delle code
//! (`yggdrasil_ui::server::queues`): controllo d'accesso sul tenant
//! dell'argomento, poi lo strato di servizio delle API REST
//! ([`crate::services::queues`]).

use crate::services::ServiceError;
use crate::services::extensions as extension_service;
use crate::services::queues::{self as service, NewQueue, QueueChanges};
use crate::ui_extensions::EXTENSIONS_ELENCO;
use crate::ui_manage::{Entity, TenantGuard, fail, fail_delete, redirect_to, tenant_guard};
use yggdrasil_acl::{Level, Module, RequiredPermission};
use yggdrasil_telephony::queue::QueueStrategy;
use yggdrasil_ui::server::{
    INVALID_STRATEGY, ManageError, ManageFuture, MemberOption, QueueDetail, QueueInput,
    QueueMember, QueueRow, QueueUsage, Strategy, parse_members,
};

pub const QUEUES_ELENCO: RequiredPermission = RequiredPermission {
    module: Module::Queues,
    level: Level::Elenco,
};
pub const QUEUES_LETTURA: RequiredPermission = RequiredPermission {
    module: Module::Queues,
    level: Level::Lettura,
};
pub const QUEUES_SCRITTURA: RequiredPermission = RequiredPermission {
    module: Module::Queues,
    level: Level::Scrittura,
};

fn to_ui(strategy: QueueStrategy) -> Strategy {
    match strategy {
        QueueStrategy::RingAll => Strategy::RingAll,
        QueueStrategy::LeastRecent => Strategy::LeastRecent,
        QueueStrategy::Random => Strategy::Random,
        QueueStrategy::RrMemory => Strategy::RrMemory,
        QueueStrategy::Linear => Strategy::Linear,
        QueueStrategy::FewestCalls => Strategy::FewestCalls,
        QueueStrategy::WRandom => Strategy::WRandom,
    }
}

/// Strategia dal valore del modulo; un valore sconosciuto è un errore del
/// campo `strategy` (400, come un valore non valido delle API REST).
fn from_form(value: &str) -> Result<QueueStrategy, ManageError> {
    match Strategy::from_value(value) {
        Some(Strategy::RingAll) => Ok(QueueStrategy::RingAll),
        Some(Strategy::LeastRecent) => Ok(QueueStrategy::LeastRecent),
        Some(Strategy::Random) => Ok(QueueStrategy::Random),
        Some(Strategy::RrMemory) => Ok(QueueStrategy::RrMemory),
        Some(Strategy::Linear) => Ok(QueueStrategy::Linear),
        Some(Strategy::FewestCalls) => Ok(QueueStrategy::FewestCalls),
        Some(Strategy::WRandom) => Ok(QueueStrategy::WRandom),
        None => {
            if let Some(options) = leptos::prelude::use_context::<leptos_axum::ResponseOptions>() {
                options.set_status(axum::http::StatusCode::BAD_REQUEST);
            }
            Err(ManageError::at("strategy", INVALID_STRATEGY))
        }
    }
}

pub fn queues_list(tenant: String) -> ManageFuture<Vec<QueueRow>> {
    Box::pin(async move {
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = tenant_guard(&tenant, Some(QUEUES_ELENCO)).await?;
        let queues = service::list_queues(&state, &context)
            .await
            .map_err(|error| fail(error, Entity::Queue))?;
        Ok(queues
            .into_iter()
            .map(|queue| QueueRow {
                number: queue.number,
                display_name: queue.display_name,
                strategy: to_ui(queue.strategy),
                members: queue.members,
            })
            .collect())
    })
}

pub fn queue_get(tenant: String, number: String) -> ManageFuture<Option<QueueDetail>> {
    Box::pin(async move {
        let guard = tenant_guard(&tenant, Some(QUEUES_LETTURA)).await?;
        let (state, context) = (&guard.state, &guard.ctx);
        let queue = match service::get_queue(state, context, &number).await {
            Ok(queue) => queue,
            Err(ServiceError::NotFound) => return Ok(None),
            Err(error) => return Err(fail(error, Entity::Queue)),
        };
        // I nomi degli interni membri solo a chi vede gli interni.
        let names_visible = guard.allowed(EXTENSIONS_ELENCO);
        let extensions = if names_visible {
            extension_service::list_extensions(state, context)
                .await
                .map_err(|error| fail(error, Entity::Queue))?
        } else {
            Vec::new()
        };
        let members = queue
            .members
            .into_iter()
            .map(|member| QueueMember {
                display_name: extensions
                    .iter()
                    .find(|extension| extension.number == member)
                    .map(|extension| extension.display_name.clone()),
                number: member,
            })
            .collect();
        Ok(Some(QueueDetail {
            number: queue.number,
            display_name: queue.display_name,
            strategy: to_ui(queue.strategy),
            members,
            names_visible,
        }))
    })
}

pub fn queue_blockers(tenant: String, number: String) -> ManageFuture<QueueUsage> {
    Box::pin(async move {
        let guard = tenant_guard(&tenant, Some(QUEUES_SCRITTURA)).await?;
        let (state, context) = (&guard.state, &guard.ctx);
        let routes = service::queue_references(state, context, &number)
            .await
            .map_err(|error| fail(error, Entity::Queue))?;
        // Ogni nome solo a chi vede il suo modulo.
        let blockers = crate::ui_call_apps::split_blockers(&guard, routes);
        Ok(QueueUsage {
            routes: blockers.routes,
            hidden_routes: blockers.hidden_routes,
            apps: blockers.apps,
            hidden_apps: blockers.hidden_apps,
        })
    })
}

pub fn queue_member_options(tenant: String) -> ManageFuture<Vec<MemberOption>> {
    Box::pin(async move {
        let guard = tenant_guard(&tenant, Some(QUEUES_SCRITTURA)).await?;
        let (state, context) = (&guard.state, &guard.ctx);
        let extensions = extension_service::list_extensions(state, context)
            .await
            .map_err(|error| fail(error, Entity::Queue))?;
        // Il numero serve a scegliere il membro; il nome solo a chi vede gli
        // interni.
        let names_visible = guard.allowed(EXTENSIONS_ELENCO);
        Ok(extensions
            .into_iter()
            .map(|extension| MemberOption {
                number: extension.number,
                display_name: if names_visible {
                    extension.display_name
                } else {
                    String::new()
                },
            })
            .collect())
    })
}

pub fn queue_create(tenant: String, input: QueueInput) -> ManageFuture<()> {
    Box::pin(async move {
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = tenant_guard(&tenant, Some(QUEUES_SCRITTURA)).await?;
        let strategy = from_form(&input.strategy)?;
        let created = service::create_queue(
            &state,
            &context,
            NewQueue {
                number: input.number,
                display_name: input.display_name,
                strategy,
                members: parse_members(&input.members),
            },
        )
        .await
        .map_err(|error| fail(error, Entity::Queue))?;
        // Numero validato dal dominio: sicuro nell'URL.
        redirect_to(&format!(
            "/{}/admin/queues/{}?creata=1",
            context.slug.as_str(),
            created.number
        ));
        Ok(())
    })
}

pub fn queue_update(tenant: String, input: QueueInput) -> ManageFuture<()> {
    Box::pin(async move {
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = tenant_guard(&tenant, Some(QUEUES_SCRITTURA)).await?;
        let strategy = from_form(&input.strategy)?;
        service::update_queue(
            &state,
            &context,
            &input.number,
            QueueChanges {
                display_name: input.display_name,
                strategy,
                members: parse_members(&input.members),
            },
        )
        .await
        .map_err(|error| fail(error, Entity::Queue))
    })
}

pub fn queue_delete(tenant: String, number: String) -> ManageFuture<()> {
    Box::pin(async move {
        let guard = tenant_guard(&tenant, Some(QUEUES_SCRITTURA)).await?;
        let (state, context) = (&guard.state, &guard.ctx);
        if let Err(error) = service::delete_queue(state, context, &number).await {
            return Err(fail_delete(&guard, error, Entity::Queue));
        }
        redirect_to(&format!(
            "/{}/admin/queues?eliminata={number}",
            context.slug.as_str()
        ));
        Ok(())
    })
}
