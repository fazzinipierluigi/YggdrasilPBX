//! Backend delle server function delle pagine dei trunk
//! (`yggdrasil_ui::server::trunks`): controllo d'accesso sul tenant
//! dell'argomento, poi lo strato di servizio delle API REST
//! ([`crate::services::trunks`]).
//!
//! La password di un trunk non esce mai: elenchi e dettagli dicono solo se
//! è impostata; in modifica una password vuota lascia quella salvata (letta
//! qui dal dominio e ripassata allo strato di servizio, che la richiede per
//! un trunk con registrazione). `TrunkInput` la oscura in `Debug`.

use crate::services::ServiceError;
use crate::services::registration::{self, Registration, RegistrationStates};
use crate::services::routes as route_service;
use crate::services::trunks::{self as service, NewTrunk, TrunkChanges, TrunkInfo, TrunkTls};
use crate::tenant::{AppState, TenantContext};
use crate::ui_manage::{
    Entity, TenantGuard, fail, fail_delete, names_or_count, redirect_to, rejected_field,
    tenant_guard,
};
use crate::ui_routes::ROUTES_ELENCO;
use std::collections::HashMap;
use yggdrasil_acl::{Level, Module, RequiredPermission};
use yggdrasil_telephony::sip_tls::TrunkTransport;
use yggdrasil_telephony::trunk::{TariffLine, TrunkApproval, TrunkAuthMode, find_trunk};
use yggdrasil_ui::routing::parse_max_channels;
use yggdrasil_ui::server::{
    self as ui, INVALID_AUTH_MODE, INVALID_PORT, ManageError, ManageFuture, RegistrationState,
    TrunkDetail, TrunkInput, TrunkList, TrunkMode, TrunkPricingView, TrunkRow, TrunkStatus,
    TrunkUsage,
};

pub const TRUNKS_ELENCO: RequiredPermission = RequiredPermission {
    module: Module::Trunks,
    level: Level::Elenco,
};
pub const TRUNKS_LETTURA: RequiredPermission = RequiredPermission {
    module: Module::Trunks,
    level: Level::Lettura,
};
pub const TRUNKS_SCRITTURA: RequiredPermission = RequiredPermission {
    module: Module::Trunks,
    level: Level::Scrittura,
};

fn mode_to_ui(mode: TrunkAuthMode) -> TrunkMode {
    match mode {
        TrunkAuthMode::Registration => TrunkMode::Registration,
        TrunkAuthMode::Ip => TrunkMode::Ip,
    }
}

/// Modo dal valore del modulo; sconosciuto: errore del campo (400).
fn mode_from_form(value: &str) -> Result<TrunkAuthMode, ManageError> {
    match TrunkMode::from_value(value) {
        Some(TrunkMode::Registration) => Ok(TrunkAuthMode::Registration),
        Some(TrunkMode::Ip) => Ok(TrunkAuthMode::Ip),
        None => Err(rejected_field("auth_mode", INVALID_AUTH_MODE)),
    }
}

/// Porta dal testo del modulo: da 1 a 65535.
fn port_from_form(value: &str) -> Result<u16, ManageError> {
    match value.trim().parse::<u16>() {
        Ok(port) if port > 0 => Ok(port),
        _ => Err(rejected_field("port", INVALID_PORT)),
    }
}

/// Trasporto e cifratura dai valori del modulo; vuoto tiene il salvato.
fn tls_from_form(input: &TrunkInput) -> Result<TrunkTls, ManageError> {
    let transport = match input.transport.as_str() {
        "" => None,
        "udp" => Some(TrunkTransport::Udp),
        "tls" => Some(TrunkTransport::Tls),
        _ => {
            return Err(rejected_field(
                "transport",
                yggdrasil_ui::security::INVALID_TRUNK_TRANSPORT,
            ));
        }
    };
    let encryption = crate::ui_extensions::encryption_from_form(&input.encryption)?;
    Ok(TrunkTls {
        transport,
        encryption,
    })
}

fn transport_name(transport: TrunkTransport) -> String {
    match transport {
        TrunkTransport::Udp => "udp",
        TrunkTransport::Tls => "tls",
    }
    .to_string()
}

pub fn trunk_form_options(tenant: String) -> ManageFuture<ui::TrunkFormChoices> {
    Box::pin(async move {
        let TenantGuard { state, .. } = tenant_guard(&tenant, Some(TRUNKS_SCRITTURA)).await?;
        let tls_available = crate::services::extensions::tls_available(&state)
            .await
            .map_err(|error| fail(error, Entity::Trunk))?;
        Ok(ui::TrunkFormChoices { tls_available })
    })
}

/// Testo vuoto: assente.
fn present(value: String) -> Option<String> {
    (!value.is_empty()).then_some(value)
}

/// Stato di registrazione dell'endpoint del trunk `name`.
fn registration_state(states: &RegistrationStates, name: &str) -> RegistrationState {
    match states {
        RegistrationStates::Unavailable => RegistrationState::Unavailable,
        RegistrationStates::Known(states) => match states.get(name) {
            Some(Registration::Online) => RegistrationState::Registered,
            Some(Registration::Offline) => RegistrationState::NotRegistered,
            Some(Registration::Unknown) | None => RegistrationState::Unknown,
        },
    }
}

/// Stato del trunk: per la registrazione dagli stati letti da Asterisk, per
/// IP dall'approvazione (un trunk `ip` senza approvazione non è approvato).
fn status_of(
    auth_mode: TrunkAuthMode,
    approval: Option<TrunkApproval>,
    name: &str,
    states: &RegistrationStates,
) -> TrunkStatus {
    match (auth_mode, approval) {
        (TrunkAuthMode::Registration, _) => {
            TrunkStatus::Registration(registration_state(states, name))
        }
        (TrunkAuthMode::Ip, Some(TrunkApproval::Approved)) => TrunkStatus::Approved,
        (TrunkAuthMode::Ip, Some(TrunkApproval::Rejected)) => TrunkStatus::Rejected,
        (TrunkAuthMode::Ip, Some(TrunkApproval::Pending) | None) => TrunkStatus::Pending,
    }
}

/// Stati di registrazione da Asterisk, letti solo se servono (qualche
/// trunk con registrazione).
async fn states_if(state: &AppState, tenant: &str, needed: bool) -> RegistrationStates {
    if needed {
        registration::states(state, tenant).await
    } else {
        RegistrationStates::Known(HashMap::new())
    }
}

/// Rotte in uscita e in entrata che usano il trunk `name` (nomi ordinati).
async fn usage(
    state: &AppState,
    context: &TenantContext,
    name: &str,
) -> Result<TrunkUsage, ServiceError> {
    // Dal dominio: il trunk può essere in un punto qualunque del gruppo
    // «altrimenti» o nel gruppo di una regola, non solo il primo.
    let mut outbound: Vec<String> = yggdrasil_telephony::route::list_outbound_routes(&context.db)
        .await
        .map_err(ServiceError::internal)?
        .into_iter()
        .filter(|route| route.uses_trunk(name))
        .map(|route| route.name)
        .collect();
    let mut inbound: Vec<String> = route_service::list_inbound_routes(state, context)
        .await?
        .into_iter()
        .filter(|route| route.trunk == name)
        .map(|route| route.name)
        .collect();
    outbound.sort();
    inbound.sort();
    Ok(TrunkUsage {
        outbound,
        inbound,
        hidden_routes: 0,
    })
}

pub fn trunks_list(tenant: String) -> ManageFuture<TrunkList> {
    Box::pin(async move {
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = tenant_guard(&tenant, Some(TRUNKS_ELENCO)).await?;
        let mut trunks: Vec<TrunkInfo> = service::list_trunks(&state, &context)
            .await
            .map_err(|error| fail(error, Entity::Trunk))?;
        trunks.sort_by(|a, b| a.name.cmp(&b.name));
        let needed = trunks
            .iter()
            .any(|trunk| trunk.auth_mode == TrunkAuthMode::Registration);
        let states = states_if(&state, context.slug.as_str(), needed).await;
        let rows = trunks
            .into_iter()
            .map(|trunk| TrunkRow {
                status: status_of(trunk.auth_mode, trunk.approval, &trunk.name, &states),
                name: trunk.name,
                display_name: trunk.display_name,
                host: trunk.host,
                port: trunk.port,
                auth_mode: mode_to_ui(trunk.auth_mode),
                caller_id: trunk.caller_id,
            })
            .collect();
        Ok(TrunkList {
            rows,
            registration_available: !matches!(states, RegistrationStates::Unavailable),
        })
    })
}

pub fn trunk_get(tenant: String, name: String) -> ManageFuture<Option<TrunkDetail>> {
    Box::pin(async move {
        let guard = tenant_guard(&tenant, Some(TRUNKS_LETTURA)).await?;
        let (state, context) = (&guard.state, &guard.ctx);
        let trunk = find_trunk(&context.db, &name)
            .await
            .map_err(|error| fail(ServiceError::internal(error), Entity::Trunk))?;
        let Some(trunk) = trunk else {
            return Ok(None);
        };
        // Solo se la password c'è: il valore resta qui.
        let password_set =
            trunk.auth_mode == TrunkAuthMode::Registration && !trunk.password.is_empty();
        let info = TrunkInfo::from(trunk);
        let states = states_if(
            state,
            context.slug.as_str(),
            info.auth_mode == TrunkAuthMode::Registration,
        )
        .await;
        // Le rotte che usano il trunk solo a chi vede le rotte.
        let used_by = if guard.allowed(ROUTES_ELENCO) {
            Some(
                usage(state, context, &info.name)
                    .await
                    .map_err(|error| fail(error, Entity::Trunk))?,
            )
        } else {
            None
        };
        Ok(Some(TrunkDetail {
            accepts_foreign_cli: info.accepts_foreign_cli,
            status: status_of(info.auth_mode, info.approval, &info.name, &states),
            name: info.name,
            display_name: info.display_name,
            host: info.host,
            port: info.port,
            auth_mode: mode_to_ui(info.auth_mode),
            username: info.username,
            caller_id: info.caller_id,
            rejection_reason: info.rejection_reason,
            password_set,
            used_by,
            transport: transport_name(info.transport),
            encryption: crate::ui_extensions::encryption_name(info.encryption),
        }))
    })
}

pub fn trunk_blockers(tenant: String, name: String) -> ManageFuture<TrunkUsage> {
    Box::pin(async move {
        let guard = tenant_guard(&tenant, Some(TRUNKS_SCRITTURA)).await?;
        let (state, context) = (&guard.state, &guard.ctx);
        let usage = usage(state, context, &name)
            .await
            .map_err(|error| fail(error, Entity::Trunk))?;
        // I nomi delle rotte solo a chi vede le rotte.
        if guard.allowed(ROUTES_ELENCO) {
            return Ok(usage);
        }
        let mut routes = usage.outbound;
        routes.extend(usage.inbound);
        let (_, hidden_routes) = names_or_count(routes, false);
        Ok(TrunkUsage {
            outbound: Vec::new(),
            inbound: Vec::new(),
            hidden_routes,
        })
    })
}

pub fn trunk_create(tenant: String, input: TrunkInput) -> ManageFuture<()> {
    Box::pin(async move {
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = tenant_guard(&tenant, Some(TRUNKS_SCRITTURA)).await?;
        let auth_mode = mode_from_form(&input.auth_mode)?;
        let port = port_from_form(&input.port)?;
        let tls = tls_from_form(&input)?;
        let created = service::create_trunk_with_tls(
            &state,
            &context,
            NewTrunk {
                name: input.name,
                display_name: input.display_name,
                host: input.host.trim().to_string(),
                port,
                username: present(input.username),
                password: present(input.password),
                auth_mode: Some(auth_mode),
                caller_id: Some(input.caller_id.trim().to_string()),
            },
            tls,
        )
        .await
        .map_err(|error| fail(error, Entity::Trunk))?;
        // Nome validato dal dominio: sicuro nell'URL.
        redirect_to(&format!(
            "/{}/admin/trunks/{}?creato=1",
            context.slug.as_str(),
            created.name
        ));
        Ok(())
    })
}

pub fn trunk_update(tenant: String, input: TrunkInput) -> ManageFuture<()> {
    Box::pin(async move {
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = tenant_guard(&tenant, Some(TRUNKS_SCRITTURA)).await?;
        let auth_mode = mode_from_form(&input.auth_mode)?;
        let port = port_from_form(&input.port)?;
        let tls = tls_from_form(&input)?;
        // Password vuota: resta quella salvata (se il trunk ne ha una).
        let password = match present(input.password) {
            Some(password) => Some(password),
            None => find_trunk(&context.db, &input.name)
                .await
                .map_err(|error| fail(ServiceError::internal(error), Entity::Trunk))?
                .map(|trunk| trunk.password)
                .filter(|password| !password.is_empty()),
        };
        service::update_trunk_with_tls(
            &state,
            &context,
            &input.name,
            TrunkChanges {
                display_name: input.display_name,
                host: input.host.trim().to_string(),
                port,
                username: present(input.username),
                password,
                auth_mode: Some(auth_mode),
                caller_id: Some(input.caller_id.trim().to_string()),
            },
            tls,
        )
        .await
        .map_err(|error| fail(error, Entity::Trunk))?;
        // Il trunk esiste con questo nome (appena modificato): sicuro
        // nell'URL. Il dettaglio si ricarica: lo stato può essere cambiato.
        redirect_to(&format!(
            "/{}/admin/trunks/{}?salvato=1",
            context.slug.as_str(),
            input.name
        ));
        Ok(())
    })
}

pub fn trunk_delete(tenant: String, name: String) -> ManageFuture<()> {
    Box::pin(async move {
        let guard = tenant_guard(&tenant, Some(TRUNKS_SCRITTURA)).await?;
        let (state, context) = (&guard.state, &guard.ctx);
        if let Err(error) = service::delete_trunk(state, context, &name).await {
            return Err(fail_delete(&guard, error, Entity::Trunk));
        }
        redirect_to(&format!(
            "/{}/admin/trunks?eliminato={name}",
            context.slug.as_str()
        ));
        Ok(())
    })
}

pub fn trunk_request_approval(tenant: String, name: String) -> ManageFuture<()> {
    Box::pin(async move {
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = tenant_guard(&tenant, Some(TRUNKS_SCRITTURA)).await?;
        service::request_approval(&state, &context, &name)
            .await
            .map_err(|error| fail(error, Entity::Trunk))?;
        redirect_to(&format!(
            "/{}/admin/trunks/{name}?richiesta=1",
            context.slug.as_str()
        ));
        Ok(())
    })
}

// --- Listino e limite di canali (Fase 2) ------------------------------------

pub fn trunk_pricing(tenant: String, name: String) -> ManageFuture<Option<TrunkPricingView>> {
    Box::pin(async move {
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = tenant_guard(&tenant, Some(TRUNKS_LETTURA)).await?;
        let trunk = match service::get_trunk(&state, &context, &name).await {
            Ok(trunk) => trunk,
            Err(ServiceError::NotFound) => return Ok(None),
            Err(error) => return Err(fail(error, Entity::Trunk)),
        };
        Ok(Some(TrunkPricingView {
            tariff: crate::ui_schedules::convert(&trunk.tariff)?,
            max_channels: trunk.max_channels,
        }))
    })
}

pub fn trunk_tariff_set(tenant: String, name: String, tariff: String) -> ManageFuture<()> {
    Box::pin(async move {
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = tenant_guard(&tenant, Some(TRUNKS_SCRITTURA)).await?;
        let tariff: Vec<TariffLine> =
            crate::ui_schedules::from_form(&tariff, "tariff", ui::INVALID_TARIFF)?;
        service::set_tariff(&state, &context, &name, &tariff)
            .await
            .map_err(|error| fail(error, Entity::Trunk))?;
        // Il trunk esiste con questo nome (appena modificato).
        redirect_to(&format!(
            "/{}/admin/trunks/{name}?listino=1",
            context.slug.as_str()
        ));
        Ok(())
    })
}

pub fn trunk_limit_set(tenant: String, name: String, max_channels: String) -> ManageFuture<()> {
    Box::pin(async move {
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = tenant_guard(&tenant, Some(TRUNKS_SCRITTURA)).await?;
        let limit = parse_max_channels(&max_channels)
            .map_err(|_| rejected_field("max_channels", ui::INVALID_MAX_CHANNELS))?;
        service::set_limit(&state, &context, &name, limit)
            .await
            .map_err(|error| fail(error, Entity::Trunk))?;
        redirect_to(&format!(
            "/{}/admin/trunks/{name}?limite=1",
            context.slug.as_str()
        ));
        Ok(())
    })
}
