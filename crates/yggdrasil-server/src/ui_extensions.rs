//! Backend delle server function delle pagine degli interni
//! (`yggdrasil_ui::server::extensions`): controllo d'accesso sul tenant
//! dell'argomento, poi lo strato di servizio delle API REST
//! ([`crate::services::extensions`]).
//!
//! La password SIP esce solo da [`extension_create`] e
//! [`extension_regenerate_password`]; non va mai nel log (`SipCredentials`
//! la oscura in `Debug`).

use crate::services::extensions::{
    self as service, CreatedExtension, ExtensionChanges, NewExtension,
};
use crate::services::registration::{self, Registration, RegistrationStates};
use crate::tenant::AppState;
use crate::ui_manage::{
    Entity, also_allowed, fail, fail_delete, names_or_count, redirect_to, request_host, tenant_call,
};
use crate::ui_queues::QUEUES_ELENCO;
use crate::ui_routes::ROUTES_ELENCO;
use std::collections::HashMap;
use yggdrasil_acl::{Level, Module, RequiredPermission};
use yggdrasil_ui::server::{
    CallsAvailability, ExtensionDetail, ExtensionInput, ExtensionList, ExtensionRow,
    ExtensionUsage, ManageFuture, RegistrationState, SIP_PORT, SipCredentials,
};

pub const EXTENSIONS_ELENCO: RequiredPermission = RequiredPermission {
    module: Module::Extensions,
    level: Level::Elenco,
};
pub const EXTENSIONS_LETTURA: RequiredPermission = RequiredPermission {
    module: Module::Extensions,
    level: Level::Lettura,
};
pub const EXTENSIONS_SCRITTURA: RequiredPermission = RequiredPermission {
    module: Module::Extensions,
    level: Level::Scrittura,
};
/// Le chiamate in corso degli interni si mostrano solo a chi vede le
/// chiamate attive.
const ACTIVE_CALLS_ELENCO: RequiredPermission = RequiredPermission {
    module: Module::ActiveCalls,
    level: Level::Elenco,
};

/// Stati di registrazione, chiamate in corso per interno e se le chiamate
/// si mostrano.
struct LiveState {
    registration: RegistrationStates,
    calls: CallsAvailability,
    calls_by_number: HashMap<String, u32>,
}

impl LiveState {
    async fn read(state: &AppState, tenant: &str) -> Self {
        let registration = registration::states(state, tenant).await;
        let (calls, calls_by_number) = if !also_allowed(state, tenant, ACTIVE_CALLS_ELENCO).await {
            (CallsAvailability::Hidden, HashMap::new())
        } else {
            match calls_by_identifier(state, tenant) {
                Some(counts) => (CallsAvailability::Known, counts),
                None => (CallsAvailability::Unavailable, HashMap::new()),
            }
        };
        Self {
            registration,
            calls,
            calls_by_number,
        }
    }

    fn registration_of(&self, number: &str) -> RegistrationState {
        match &self.registration {
            RegistrationStates::Unavailable => RegistrationState::Unavailable,
            RegistrationStates::Known(states) => match states.get(number) {
                Some(Registration::Online) => RegistrationState::Registered,
                Some(Registration::Offline) => RegistrationState::NotRegistered,
                Some(Registration::Unknown) | None => RegistrationState::Unknown,
            },
        }
    }

    fn calls_of(&self, number: &str) -> Option<u32> {
        (self.calls == CallsAvailability::Known)
            .then(|| self.calls_by_number.get(number).copied().unwrap_or(0))
    }
}

/// Canali attivi per identificatore degli endpoint del tenant (stessa
/// regola di `yggdrasil_ari::endpoint_identifier`: slug uguale al tenant);
/// `None` se ARI non è disponibile.
fn calls_by_identifier(state: &AppState, tenant: &str) -> Option<HashMap<String, u32>> {
    let yggdrasil_ari::ActiveCalls::Known(calls) = state.active_calls.borrow().clone() else {
        return None;
    };
    let mut counts = HashMap::new();
    for call in &calls {
        if let Some(identifier) = yggdrasil_ari::endpoint_identifier(&call.endpoint, tenant) {
            *counts.entry(identifier.to_string()).or_insert(0) += 1;
        }
    }
    Some(counts)
}

fn credentials(created: CreatedExtension) -> SipCredentials {
    SipCredentials {
        number: created.number,
        display_name: created.display_name,
        sip_username: created.sip_username,
        sip_password: created.sip_password,
        sip_server: request_host(),
        sip_port: SIP_PORT,
    }
}

pub fn extensions_list(tenant: String) -> ManageFuture<ExtensionList> {
    Box::pin(async move {
        let (state, context) = tenant_call(&tenant, EXTENSIONS_ELENCO).await?;
        let extensions = service::list_extensions(&state, &context)
            .await
            .map_err(|error| fail(error, Entity::Extension))?;
        let live = LiveState::read(&state, context.slug.as_str()).await;
        let rows = extensions
            .into_iter()
            .map(|extension| ExtensionRow {
                registration: live.registration_of(&extension.number),
                active_calls: live.calls_of(&extension.number),
                number: extension.number,
                display_name: extension.display_name,
                outbound_caller_id: extension.outbound_caller_id,
            })
            .collect();
        Ok(ExtensionList {
            rows,
            registration_available: live.registration != RegistrationStates::Unavailable,
            calls: live.calls,
        })
    })
}

pub fn extension_get(tenant: String, number: String) -> ManageFuture<Option<ExtensionDetail>> {
    Box::pin(async move {
        let (state, context) = tenant_call(&tenant, EXTENSIONS_LETTURA).await?;
        let extension = match service::get_extension(&state, &context, &number).await {
            Ok(extension) => extension,
            Err(crate::services::ServiceError::NotFound) => return Ok(None),
            Err(error) => return Err(fail(error, Entity::Extension)),
        };
        let live = LiveState::read(&state, context.slug.as_str()).await;
        Ok(Some(ExtensionDetail {
            registration: live.registration_of(&extension.number),
            active_calls: live.calls_of(&extension.number),
            calls: live.calls,
            number: extension.number,
            display_name: extension.display_name,
            sip_username: extension.sip_username,
            outbound_caller_id: extension.outbound_caller_id,
            sip_server: request_host(),
            sip_port: SIP_PORT,
        }))
    })
}

pub fn extension_blockers(tenant: String, number: String) -> ManageFuture<ExtensionUsage> {
    Box::pin(async move {
        let (state, context) = tenant_call(&tenant, EXTENSIONS_SCRITTURA).await?;
        let routes = service::extension_references(&state, &context, &number)
            .await
            .map_err(|error| fail(error, Entity::Extension))?;
        let queues = crate::services::queues::queues_with_member(&state, &context, &number)
            .await
            .map_err(|error| fail(error, Entity::Extension))?;
        // Nomi delle rotte e numeri delle code solo a chi vede il modulo.
        let slug = context.slug.as_str();
        let (routes, hidden_routes) =
            names_or_count(routes, also_allowed(&state, slug, ROUTES_ELENCO).await);
        let (queues, hidden_queues) =
            names_or_count(queues, also_allowed(&state, slug, QUEUES_ELENCO).await);
        Ok(ExtensionUsage {
            routes,
            queues,
            hidden_routes,
            hidden_queues,
        })
    })
}

pub fn extension_create(tenant: String, input: ExtensionInput) -> ManageFuture<SipCredentials> {
    Box::pin(async move {
        let (state, context) = tenant_call(&tenant, EXTENSIONS_SCRITTURA).await?;
        let created = service::create_extension(
            &state,
            &context,
            NewExtension {
                number: input.number,
                display_name: input.display_name,
                outbound_caller_id: Some(input.outbound_caller_id),
            },
        )
        .await
        .map_err(|error| fail(error, Entity::Extension))?;
        Ok(credentials(created))
    })
}

pub fn extension_update(tenant: String, input: ExtensionInput) -> ManageFuture<()> {
    Box::pin(async move {
        let (state, context) = tenant_call(&tenant, EXTENSIONS_SCRITTURA).await?;
        service::update_extension(
            &state,
            &context,
            &input.number,
            ExtensionChanges {
                display_name: input.display_name,
                // Il modulo invia sempre il campo: vuoto toglie il CallerID.
                outbound_caller_id: Some(input.outbound_caller_id),
            },
        )
        .await
        .map_err(|error| fail(error, Entity::Extension))
    })
}

pub fn extension_delete(tenant: String, number: String) -> ManageFuture<()> {
    Box::pin(async move {
        let (state, context) = tenant_call(&tenant, EXTENSIONS_SCRITTURA).await?;
        if let Err(error) = service::delete_extension(&state, &context, &number).await {
            return Err(fail_delete(&state, context.slug.as_str(), error, Entity::Extension).await);
        }
        // Il numero esisteva: è un identificatore valido, sicuro nell'URL.
        redirect_to(&format!(
            "/{}/admin/extensions?eliminato={number}",
            context.slug.as_str()
        ));
        Ok(())
    })
}

pub fn extension_regenerate_password(
    tenant: String,
    number: String,
) -> ManageFuture<SipCredentials> {
    Box::pin(async move {
        let (state, context) = tenant_call(&tenant, EXTENSIONS_SCRITTURA).await?;
        let created = service::regenerate_sip_password(&state, &context, &number)
            .await
            .map_err(|error| fail(error, Entity::Extension))?;
        Ok(credentials(created))
    })
}
