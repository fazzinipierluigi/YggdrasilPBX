//! Classi di servizio: quali rotte in uscita può usare un interno. Elenco,
//! lettura, creazione, modifica e cancellazione; ogni scrittura rigenera la
//! configurazione. Vedi
//! `docs/superpowers/specs/2026-11-01-phase2-extensions-design.md`
//! (decisione 1).

use super::{ServiceError, non_empty, regenerate_and_reload};
use crate::tenant::{AppState, TenantContext};
use serde::Serialize;
use yggdrasil_telephony::TelephonyError;
use yggdrasil_telephony::class_of_service::{self as domain, ClassOfService};
use yggdrasil_telephony::route::list_outbound_routes;
use yggdrasil_telephony::validation::validate_identifier;

/// Classe come appare in elenco e in dettaglio. `allowed_routes` contiene
/// solo le rotte che esistono ancora: una rotta cancellata o rinominata
/// sparisce dalla classe (la generazione la salta con un `warn`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ClassInfo {
    pub name: String,
    pub description: Option<String>,
    pub allowed_routes: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewClass {
    pub name: String,
    /// Facoltativa; vuota equivale ad assente.
    pub description: Option<String>,
    pub allowed_routes: Vec<String>,
}

/// Modifica di una classe: il nome non cambia (gli interni la citano per
/// nome).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClassChanges {
    /// Vuota o assente: tolta.
    pub description: Option<String>,
    pub allowed_routes: Vec<String>,
}

/// Nomi delle rotte in uscita del tenant.
async fn route_names(tenant: &TenantContext) -> Result<Vec<String>, ServiceError> {
    Ok(list_outbound_routes(&tenant.db)
        .await
        .map_err(ServiceError::internal)?
        .into_iter()
        .map(|route| route.name)
        .collect())
}

fn info(class: ClassOfService, existing: &[String]) -> ClassInfo {
    ClassInfo {
        name: class.name,
        description: class.description,
        allowed_routes: class
            .allowed_routes
            .into_iter()
            .filter(|route| existing.contains(route))
            .collect(),
    }
}

/// Le rotte citate devono esistere: un nome non valido è `Invalid`, una
/// rotta inesistente `ReferenceMissing` (422 entrambi, come le rotte).
async fn check_routes(tenant: &TenantContext, routes: &[String]) -> Result<(), ServiceError> {
    for route in routes {
        validate_identifier(route)
            .map_err(|error| ServiceError::from_validation(error, "allowed_routes", false))?;
    }
    let existing = route_names(tenant).await?;
    if let Some(missing) = routes.iter().find(|route| !existing.contains(route)) {
        return Err(ServiceError::ReferenceMissing {
            field: "allowed_routes",
            message: format!("la rotta in uscita '{missing}' non esiste"),
        });
    }
    Ok(())
}

pub async fn list(
    _state: &AppState,
    tenant: &TenantContext,
) -> Result<Vec<ClassInfo>, ServiceError> {
    let existing = route_names(tenant).await?;
    let classes = domain::list_classes_of_service(&tenant.db)
        .await
        .map_err(ServiceError::internal)?;
    Ok(classes
        .into_iter()
        .map(|class| info(class, &existing))
        .collect())
}

pub async fn get(
    _state: &AppState,
    tenant: &TenantContext,
    name: &str,
) -> Result<ClassInfo, ServiceError> {
    let class = domain::find_class_of_service(&tenant.db, name)
        .await
        .map_err(ServiceError::internal)?
        .ok_or(ServiceError::NotFound)?;
    let existing = route_names(tenant).await?;
    Ok(info(class, &existing))
}

pub async fn create(
    state: &AppState,
    tenant: &TenantContext,
    input: NewClass,
) -> Result<ClassInfo, ServiceError> {
    yggdrasil_telephony::validation::validate_name(&input.name)
        .map_err(|error| ServiceError::from_validation(error, "name", false))?;
    check_routes(tenant, &input.allowed_routes).await?;
    let description = non_empty(input.description);
    let class = domain::create_class_of_service(
        &tenant.db,
        &input.name,
        description.as_deref(),
        &input.allowed_routes,
    )
    .await
    .map_err(|error| match error {
        TelephonyError::AlreadyExists => ServiceError::Duplicate { field: "name" },
        error => ServiceError::from_validation(error, "name", false),
    })?;
    regenerate_and_reload(state).await?;
    let existing = route_names(tenant).await?;
    Ok(info(class, &existing))
}

pub async fn update(
    state: &AppState,
    tenant: &TenantContext,
    name: &str,
    changes: ClassChanges,
) -> Result<(), ServiceError> {
    // Prima l'esistenza: una classe inesistente è 404 anche con rotte non
    // valide.
    domain::find_class_of_service(&tenant.db, name)
        .await
        .map_err(ServiceError::internal)?
        .ok_or(ServiceError::NotFound)?;
    check_routes(tenant, &changes.allowed_routes).await?;
    let description = non_empty(changes.description);
    let updated = domain::update_class_of_service(
        &tenant.db,
        name,
        description.as_deref(),
        &changes.allowed_routes,
    )
    .await
    .map_err(|error| ServiceError::from_validation(error, "allowed_routes", false))?;
    if !updated {
        return Err(ServiceError::NotFound);
    }
    regenerate_and_reload(state).await
}

/// `InUse` con i numeri degli interni che usano la classe; se nessun
/// interno la usa, con gli altri elementi che la usano come classe per le
/// uscite esterne (`"ivr menu"`, dal dominio).
pub async fn delete(
    state: &AppState,
    tenant: &TenantContext,
    name: &str,
) -> Result<(), ServiceError> {
    let by = domain::extensions_using_class(&tenant.db, name)
        .await
        .map_err(ServiceError::internal)?;
    if !by.is_empty() {
        return Err(ServiceError::InUse { by });
    }
    let deleted = domain::delete_class_of_service(&tenant.db, name)
        .await
        .map_err(|error| match error {
            TelephonyError::InUse(by) => ServiceError::InUse { by },
            error => ServiceError::internal(error),
        })?;
    if !deleted {
        return Err(ServiceError::NotFound);
    }
    regenerate_and_reload(state).await
}
