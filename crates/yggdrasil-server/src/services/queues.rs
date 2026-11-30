//! Code: elenco, lettura, creazione, modifica e cancellazione.

use super::{ServiceError, delete_unless_in_use, regenerate_and_reload};
use crate::tenant::{AppState, TenantContext};
use serde::{Deserialize, Serialize};
use yggdrasil_telephony::TelephonyError;
use yggdrasil_telephony::queue::{self as domain, MusicOnHold, Queue, QueueStrategy};
use yggdrasil_telephony::recording::RecordOption;
use yggdrasil_telephony::route::{Destination, DestinationKind};
use yggdrasil_telephony::validation::{validate_identifier, validate_name};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct QueueInfo {
    pub number: String,
    pub display_name: String,
    pub strategy: QueueStrategy,
    pub members: Vec<String>,
    /// Registrazione della conversazione con l'operatore.
    pub record: RecordOption,
}

impl From<Queue> for QueueInfo {
    fn from(queue: Queue) -> Self {
        Self {
            number: queue.number,
            display_name: queue.display_name,
            strategy: queue.strategy,
            members: queue.members,
            record: queue.record,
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

pub use super::queue_agents::{
    AgentLive, QueueLive, live, login as agent_login, logout as agent_logout, pause as agent_pause,
    resume as agent_resume,
};

/// Tutti i campi modificabili di una coda (`PUT …/settings`, in JSON perché
/// musica e uscite sono annidate). Il numero non cambia.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueueSettings {
    pub display_name: String,
    pub strategy: QueueStrategy,
    #[serde(default)]
    pub members: Vec<String>,
    #[serde(default)]
    pub moh: MusicOnHold,
    #[serde(default)]
    pub join_sound: Option<String>,
    pub announce_every_s: u16,
    #[serde(default)]
    pub announce_position: bool,
    #[serde(default)]
    pub announce_holdtime: bool,
    #[serde(default)]
    pub periodic_sound: Option<String>,
    #[serde(default)]
    pub max_wait_s: Option<u32>,
    #[serde(default)]
    pub on_timeout: Option<Destination>,
    #[serde(default)]
    pub max_len: Option<u16>,
    #[serde(default)]
    pub on_full: Option<Destination>,
    #[serde(default)]
    pub on_no_agents: Option<Destination>,
    pub agent_ring_s: u8,
    pub retry_s: u8,
    #[serde(default)]
    pub wrapup_s: u16,
    #[serde(default)]
    pub dynamic_agents: Vec<String>,
    /// Registrazione della conversazione con l'operatore; assente: resta
    /// quella salvata (un salvataggio che non la manda non la spegne).
    #[serde(default)]
    pub record: Option<RecordOption>,
}

impl From<Queue> for QueueSettings {
    fn from(queue: Queue) -> Self {
        Self {
            display_name: queue.display_name,
            strategy: queue.strategy,
            members: queue.members,
            moh: queue.moh,
            join_sound: queue.join_sound,
            announce_every_s: queue.announce_every_s,
            announce_position: queue.announce_position,
            announce_holdtime: queue.announce_holdtime,
            periodic_sound: queue.periodic_sound,
            max_wait_s: queue.max_wait_s,
            on_timeout: queue.on_timeout,
            max_len: queue.max_len,
            on_full: queue.on_full,
            on_no_agents: queue.on_no_agents,
            agent_ring_s: queue.agent_ring_s,
            retry_s: queue.retry_s,
            wrapup_s: queue.wrapup_s,
            dynamic_agents: queue.dynamic_agents,
            record: Some(queue.record),
        }
    }
}

/// Tutti i campi della coda, con i controlli del dominio. Gli operatori
/// tolti dagli autorizzati escono subito dalla coda.
pub async fn update_queue_settings(
    state: &AppState,
    tenant: &TenantContext,
    number: &str,
    settings: QueueSettings,
) -> Result<(), ServiceError> {
    let current = domain::find_queue(&tenant.db, number)
        .await
        .map_err(ServiceError::internal)?
        .ok_or(ServiceError::NotFound)?;
    let queue = Queue {
        number: current.number.clone(),
        display_name: settings.display_name,
        strategy: settings.strategy,
        members: settings.members,
        moh: settings.moh,
        join_sound: settings.join_sound,
        announce_every_s: settings.announce_every_s,
        announce_position: settings.announce_position,
        announce_holdtime: settings.announce_holdtime,
        periodic_sound: settings.periodic_sound,
        max_wait_s: settings.max_wait_s,
        on_timeout: settings.on_timeout,
        max_len: settings.max_len,
        on_full: settings.on_full,
        on_no_agents: settings.on_no_agents,
        agent_ring_s: settings.agent_ring_s,
        retry_s: settings.retry_s,
        wrapup_s: settings.wrapup_s,
        dynamic_agents: settings.dynamic_agents,
        record: settings.record.unwrap_or_else(|| current.record.clone()),
        created_at: current.created_at,
    };
    let updated = domain::replace_queue(&tenant.db, &queue)
        .await
        .map_err(|error| match error {
            TelephonyError::NotFound(message) => ServiceError::ReferenceMissing {
                field: "settings",
                message,
            },
            error => ServiceError::from_validation(error, "settings", false),
        })?;
    if !updated {
        return Err(ServiceError::NotFound);
    }
    super::queue_agents::remove_revoked(state, tenant, &current, &queue).await;
    regenerate_and_reload(state).await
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
    let known = domain::find_queue(&tenant.db, number)
        .await
        .map_err(ServiceError::internal)?;
    let deleted = delete_unless_in_use(
        || domain::delete_queue(&tenant.db, number),
        || super::destination_blockers(&tenant.db, DestinationKind::Queue, number),
    )
    .await?;
    if !deleted {
        return Err(ServiceError::NotFound);
    }
    // Prima della rigenerazione: Asterisk ha ancora la coda caricata.
    if let (Some(queue), Some(astdb)) = (&known, state.hotdesk.backend.as_deref()) {
        super::queue_agents::forget_queue(astdb, tenant.slug.as_str(), queue).await;
    }
    regenerate_and_reload(state).await
}
