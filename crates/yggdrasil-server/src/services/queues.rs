//! Code: elenco, lettura, creazione, modifica e cancellazione.

use super::{ServiceError, delete_unless_in_use, regenerate_and_reload};
use crate::tenant::{AppState, TenantContext};
use serde::Serialize;
use yggdrasil_telephony::TelephonyError;
use yggdrasil_telephony::queue::{self as domain, Queue, QueueStrategy};
use yggdrasil_telephony::route::DestinationKind;
use yggdrasil_telephony::validation::{validate_identifier, validate_name};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct QueueInfo {
    pub number: String,
    pub display_name: String,
    pub strategy: QueueStrategy,
    pub members: Vec<String>,
}

impl From<Queue> for QueueInfo {
    fn from(queue: Queue) -> Self {
        Self {
            number: queue.number,
            display_name: queue.display_name,
            strategy: queue.strategy,
            members: queue.members,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewQueue {
    pub number: String,
    pub display_name: String,
    pub strategy: QueueStrategy,
    /// Numeri degli interni membri.
    pub members: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueueChanges {
    pub display_name: String,
    pub strategy: QueueStrategy,
    pub members: Vec<String>,
}

/// Membri validi come identificatori (400 come oggi, campo `members`).
fn check_members(members: &[String]) -> Result<(), ServiceError> {
    for member in members {
        validate_identifier(member)
            .map_err(|error| ServiceError::from_validation(error, "members", true))?;
    }
    Ok(())
}

pub async fn list_queues(
    _state: &AppState,
    tenant: &TenantContext,
) -> Result<Vec<QueueInfo>, ServiceError> {
    let queues = domain::list_queues(&tenant.db)
        .await
        .map_err(ServiceError::internal)?;
    Ok(queues.into_iter().map(QueueInfo::from).collect())
}

pub async fn get_queue(
    _state: &AppState,
    tenant: &TenantContext,
    number: &str,
) -> Result<QueueInfo, ServiceError> {
    domain::find_queue(&tenant.db, number)
        .await
        .map_err(ServiceError::internal)?
        .map(QueueInfo::from)
        .ok_or(ServiceError::NotFound)
}

pub async fn create_queue(
    state: &AppState,
    tenant: &TenantContext,
    input: NewQueue,
) -> Result<QueueInfo, ServiceError> {
    // Stesso ordine del dominio: prima il numero (`new` riservato), poi i
    // membri.
    validate_name(&input.number)
        .map_err(|error| ServiceError::from_validation(error, "number", true))?;
    check_members(&input.members)?;
    let queue = domain::create_queue(
        &tenant.db,
        &input.number,
        &input.display_name,
        input.strategy,
        input.members,
    )
    .await
    .map_err(|error| match error {
        TelephonyError::AlreadyExists => ServiceError::Duplicate { field: "number" },
        error => ServiceError::from_validation(error, "number", true),
    })?;
    regenerate_and_reload(state).await?;
    Ok(QueueInfo::from(queue))
}

pub async fn update_queue(
    state: &AppState,
    tenant: &TenantContext,
    number: &str,
    changes: QueueChanges,
) -> Result<(), ServiceError> {
    check_members(&changes.members)?;
    let updated = domain::update_queue(
        &tenant.db,
        number,
        &changes.display_name,
        changes.strategy,
        changes.members,
    )
    .await
    .map_err(|error| ServiceError::from_validation(error, "members", true))?;
    if !updated {
        return Err(ServiceError::NotFound);
    }
    regenerate_and_reload(state).await
}

/// Nomi delle rotte in entrata, poi IVR e ring group, che hanno la coda
/// come destinazione (e ne bloccano la cancellazione), per la conferma
/// della UI.
pub async fn queue_references(
    _state: &AppState,
    tenant: &TenantContext,
    number: &str,
) -> Result<Vec<String>, ServiceError> {
    super::destination_blockers(&tenant.db, DestinationKind::Queue, number)
        .await
        .map_err(ServiceError::internal)
}

/// Numeri delle code di cui l'interno `member` è membro (avviso, non
/// blocco, dell'eliminazione dell'interno).
pub async fn queues_with_member(
    state: &AppState,
    tenant: &TenantContext,
    member: &str,
) -> Result<Vec<String>, ServiceError> {
    Ok(list_queues(state, tenant)
        .await?
        .into_iter()
        .filter(|queue| queue.members.iter().any(|known| known == member))
        .map(|queue| queue.number)
        .collect())
}

/// `InUse` con le rotte in entrata, gli IVR e i ring group che hanno la
/// coda come destinazione ([`super::destination_blockers`]).
pub async fn delete_queue(
    state: &AppState,
    tenant: &TenantContext,
    number: &str,
) -> Result<(), ServiceError> {
    let deleted = delete_unless_in_use(
        || domain::delete_queue(&tenant.db, number),
        || super::destination_blockers(&tenant.db, DestinationKind::Queue, number),
    )
    .await?;
    if !deleted {
        return Err(ServiceError::NotFound);
    }
    regenerate_and_reload(state).await
}
