//! Backend delle server function delle pagine delle classi di servizio
//! (`yggdrasil_ui::server::classes`): controllo d'accesso sul tenant
//! dell'argomento, poi lo strato di servizio delle API REST
//! ([`crate::services::classes`]). Le classi si vedono con `Routes: Elenco`
//! e si gestiscono con `Routes: Scrittura` (spec, decisione 1).

use crate::services::ServiceError;
use crate::services::classes::{self as service, ClassChanges, ClassInfo, NewClass};
use crate::services::extensions as extension_service;
use crate::tenant::{AppState, TenantContext};
use crate::ui_extensions::EXTENSIONS_ELENCO;
use crate::ui_manage::{Entity, TenantGuard, fail, names_or_count, redirect_to, tenant_guard};
use crate::ui_routes::{ROUTES_ELENCO, ROUTES_SCRITTURA};
use yggdrasil_telephony::route::list_outbound_routes;
use yggdrasil_ui::server::{
    ClassDetail, ClassInput, ClassRow, IN_USE_BY_CLASS_HIDDEN, IN_USE_BY_CLASS_HIDDEN_ONE,
    ManageError, ManageFuture, RouteOption, parse_members,
};

fn row(class: ClassInfo) -> ClassRow {
    ClassRow {
        name: class.name,
        description: class.description,
        allowed_routes: class.allowed_routes,
    }
}

/// Numeri degli interni che usano la classe `name`.
async fn users_of(
    state: &AppState,
    tenant: &TenantContext,
    name: &str,
) -> Result<Vec<String>, ServiceError> {
    Ok(extension_service::list_extensions(state, tenant)
        .await?
        .into_iter()
        .filter(|extension| extension.class_of_service.as_deref() == Some(name))
        .map(|extension| extension.number)
        .collect())
}

pub fn classes_list(tenant: String) -> ManageFuture<Vec<ClassRow>> {
    Box::pin(async move {
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = tenant_guard(&tenant, Some(ROUTES_ELENCO)).await?;
        let classes = service::list(&state, &context)
            .await
            .map_err(|error| fail(error, Entity::Class))?;
        Ok(classes.into_iter().map(row).collect())
    })
}

pub fn class_get(tenant: String, name: String) -> ManageFuture<Option<ClassDetail>> {
    Box::pin(async move {
        let guard = tenant_guard(&tenant, Some(ROUTES_ELENCO)).await?;
        let (state, context) = (&guard.state, &guard.ctx);
        let class = match service::get(state, context, &name).await {
            Ok(class) => class,
            Err(ServiceError::NotFound) => return Ok(None),
            Err(error) => return Err(fail(error, Entity::Class)),
        };
        let users = users_of(state, context, &class.name)
            .await
            .map_err(|error| fail(error, Entity::Class))?;
        // I numeri degli interni solo a chi vede gli interni.
        let visible = guard.allowed(EXTENSIONS_ELENCO);
        let (extensions, hidden_extensions) = names_or_count(users, visible);
        Ok(Some(ClassDetail {
            name: class.name,
            description: class.description,
            allowed_routes: class.allowed_routes,
            extensions,
            hidden_extensions,
        }))
    })
}

pub fn class_route_options(tenant: String) -> ManageFuture<Vec<RouteOption>> {
    Box::pin(async move {
        let TenantGuard { ctx: context, .. } =
            tenant_guard(&tenant, Some(ROUTES_SCRITTURA)).await?;
        let routes = list_outbound_routes(&context.db)
            .await
            .map_err(|error| fail(ServiceError::internal(error), Entity::Class))?;
        Ok(routes
            .into_iter()
            .map(|route| RouteOption {
                name: route.name,
                pattern: route.pattern,
            })
            .collect())
    })
}

pub fn class_create(tenant: String, input: ClassInput) -> ManageFuture<()> {
    Box::pin(async move {
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = tenant_guard(&tenant, Some(ROUTES_SCRITTURA)).await?;
        let created = service::create(
            &state,
            &context,
            NewClass {
                name: input.name,
                description: Some(input.description),
                allowed_routes: parse_members(&input.allowed_routes),
            },
        )
        .await
        .map_err(|error| fail(error, Entity::Class))?;
        // Nome validato dal dominio: sicuro nell'URL.
        redirect_to(&format!(
            "/{}/admin/classes/{}?creata=1",
            context.slug.as_str(),
            created.name
        ));
        Ok(())
    })
}

pub fn class_update(tenant: String, input: ClassInput) -> ManageFuture<()> {
    Box::pin(async move {
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = tenant_guard(&tenant, Some(ROUTES_SCRITTURA)).await?;
        service::update(
            &state,
            &context,
            &input.name,
            ClassChanges {
                description: Some(input.description),
                allowed_routes: parse_members(&input.allowed_routes),
            },
        )
        .await
        .map_err(|error| fail(error, Entity::Class))
    })
}

pub fn class_delete(tenant: String, name: String) -> ManageFuture<()> {
    Box::pin(async move {
        let guard = tenant_guard(&tenant, Some(ROUTES_SCRITTURA)).await?;
        let (state, context) = (&guard.state, &guard.ctx);
        let slug = context.slug.as_str();
        match service::delete(state, context, &name).await {
            Ok(()) => {}
            // Chi non vede gli interni sa quanti la usano, non quali.
            Err(ServiceError::InUse { by }) if !guard.allowed(EXTENSIONS_ELENCO) => {
                let count = by.len();
                let error = ServiceError::InUse { by };
                let hidden = if count == 1 {
                    ManageError::general(IN_USE_BY_CLASS_HIDDEN_ONE)
                } else {
                    ManageError::with_params(None, IN_USE_BY_CLASS_HIDDEN, &[&count.to_string()])
                };
                return Err(crate::ui_manage::with_status(error.status(), hidden));
            }
            Err(error) => return Err(fail(error, Entity::Class)),
        }
        // Il nome esisteva: è un identificatore valido, sicuro nell'URL.
        redirect_to(&format!("/{slug}/admin/classes?eliminata={name}"));
        Ok(())
    })
}
