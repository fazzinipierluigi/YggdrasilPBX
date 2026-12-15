//! Ring group del tenant: elenco, lettura, creazione, modifica e
//! cancellazione. Validazione, riferimenti e giri sono del dominio
//! (`yggdrasil_telephony::ring_group`); qui si attribuisce l'errore al campo.

use super::{ServiceError, non_empty, regenerate_and_reload};
use crate::tenant::{AppState, TenantContext};
use serde::{Deserialize, Serialize};
use yggdrasil_telephony::TelephonyError;
use yggdrasil_telephony::ring_group::{self as domain, RingGroup, RingMember, RingStrategy};
use yggdrasil_telephony::route::Destination;
use yggdrasil_telephony::validation::validate_name;

/// Ring group come appare in elenco e in dettaglio.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RingGroupInfo {
    pub name: String,
    pub number: Option<String>,
    pub strategy: RingStrategy,
    pub members: Vec<RingMember>,
    pub ring_s: u8,
    pub no_answer: Destination,
    pub cid_prefix: Option<String>,
    pub confirm_external: bool,
    pub external_class: Option<String>,
}

impl From<RingGroup> for RingGroupInfo {
    fn from(group: RingGroup) -> Self {
        Self {
            name: group.name,
            number: group.number,
            strategy: group.strategy,
            members: group.members,
            ring_s: group.ring_s,
            no_answer: group.no_answer,
            cid_prefix: group.cid_prefix,
            confirm_external: group.confirm_external,
            external_class: group.external_class,
        }
    }
}

/// Campi di un ring group (il nome è a parte: in modifica non cambia). I
/// campi assenti prendono i predefiniti del dominio.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct RingGroupInput {
    #[serde(default)]
    pub number: Option<String>,
    #[serde(default)]
    pub strategy: RingStrategy,
    pub members: Vec<RingMember>,
    #[serde(default)]
    pub ring_s: Option<u8>,
    pub no_answer: Destination,
    #[serde(default)]
    pub cid_prefix: Option<String>,
    #[serde(default)]
    pub confirm_external: bool,
    #[serde(default)]
    pub external_class: Option<String>,
}

impl RingGroupInput {
    fn into_group(self, name: &str) -> RingGroup {
        let mut group = RingGroup::new(name, self.members, self.no_answer);
        group.number = non_empty(self.number);
        group.strategy = self.strategy;
        group.ring_s = self.ring_s.unwrap_or(group.ring_s);
        group.cid_prefix = non_empty(self.cid_prefix);
        group.confirm_external = self.confirm_external;
        group.external_class = non_empty(self.external_class);
        group
    }
}

/// Modifica parziale della v1 (spec 7b §9): un campo assente resta com'è;
/// per `number`, `cid_prefix` ed `external_class` `Some(None)` (o vuoto)
/// toglie; `members` sostituisce l'elenco intero.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RingGroupPatch {
    pub number: Option<Option<String>>,
    pub strategy: Option<RingStrategy>,
    pub members: Option<Vec<RingMember>>,
    pub ring_s: Option<u8>,
    pub no_answer: Option<Destination>,
    pub cid_prefix: Option<Option<String>>,
    pub confirm_external: Option<bool>,
    pub external_class: Option<Option<String>>,
}

impl RingGroupPatch {
    /// Nessun campo da cambiare.
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// `group` con i campi presenti sostituiti.
    fn apply(self, mut group: RingGroup) -> RingGroup {
        if let Some(number) = self.number {
            group.number = non_empty(number);
        }
        if let Some(strategy) = self.strategy {
            group.strategy = strategy;
        }
        if let Some(members) = self.members {
            group.members = members;
        }
        if let Some(ring_s) = self.ring_s {
            group.ring_s = ring_s;
        }
        if let Some(no_answer) = self.no_answer {
            group.no_answer = no_answer;
        }
        if let Some(cid_prefix) = self.cid_prefix {
            group.cid_prefix = non_empty(cid_prefix);
        }
        if let Some(confirm_external) = self.confirm_external {
            group.confirm_external = confirm_external;
        }
        if let Some(external_class) = self.external_class {
            group.external_class = non_empty(external_class);
        }
        group
    }
}

fn write_error(error: TelephonyError) -> ServiceError {
    match error {
        TelephonyError::AlreadyExists => ServiceError::Duplicate { field: "number" },
        TelephonyError::NotFound(message) => ServiceError::ReferenceMissing {
            field: "members",
            message,
        },
        error @ TelephonyError::ExternalClassRequired => {
            ServiceError::from_validation(error, "external_class", false)
        }
        error => ServiceError::from_validation(error, "members", false),
    }
}

pub async fn list(
    _state: &AppState,
    tenant: &TenantContext,
) -> Result<Vec<RingGroupInfo>, ServiceError> {
    let groups = domain::list_ring_groups(&tenant.db)
        .await
        .map_err(ServiceError::internal)?;
    Ok(groups.into_iter().map(RingGroupInfo::from).collect())
}

pub async fn get(
    _state: &AppState,
    tenant: &TenantContext,
    name: &str,
) -> Result<RingGroupInfo, ServiceError> {
    domain::find_ring_group(&tenant.db, name)
        .await
        .map_err(ServiceError::internal)?
        .map(RingGroupInfo::from)
        .ok_or(ServiceError::NotFound)
}

pub async fn create(
    state: &AppState,
    tenant: &TenantContext,
    name: &str,
    input: RingGroupInput,
) -> Result<RingGroupInfo, ServiceError> {
    validate_name(name).map_err(|error| ServiceError::from_validation(error, "name", false))?;
    let name_taken = domain::find_ring_group(&tenant.db, name)
        .await
        .map_err(ServiceError::internal)?
        .is_some();
    if name_taken {
        return Err(ServiceError::Duplicate { field: "name" });
    }
    let group = domain::create_ring_group(&tenant.db, &input.into_group(name))
        .await
        .map_err(write_error)?;
    regenerate_and_reload(state).await?;
    Ok(RingGroupInfo::from(group))
}

pub async fn update(
    state: &AppState,
    tenant: &TenantContext,
    name: &str,
    input: RingGroupInput,
) -> Result<(), ServiceError> {
    // Prima l'esistenza: un gruppo inesistente è 404 anche con campi non
    // validi.
    domain::find_ring_group(&tenant.db, name)
        .await
        .map_err(ServiceError::internal)?
        .ok_or(ServiceError::NotFound)?;
    let updated = domain::update_ring_group(&tenant.db, &input.into_group(name))
        .await
        .map_err(write_error)?;
    if !updated {
        return Err(ServiceError::NotFound);
    }
    regenerate_and_reload(state).await
}

/// Modifica parziale (v1): legge il gruppo, unisce i campi presenti, valida
/// il gruppo intero col dominio prima di scrivere e rigenera una volta.
pub async fn patch(
    state: &AppState,
    tenant: &TenantContext,
    name: &str,
    changes: RingGroupPatch,
) -> Result<RingGroupInfo, ServiceError> {
    let current = domain::find_ring_group(&tenant.db, name)
        .await
        .map_err(ServiceError::internal)?
        .ok_or(ServiceError::NotFound)?;
    let merged = changes.apply(current);
    let updated = domain::update_ring_group(&tenant.db, &merged)
        .await
        .map_err(write_error)?;
    if !updated {
        return Err(ServiceError::NotFound);
    }
    regenerate_and_reload(state).await?;
    // Il dominio scrive il gruppo così com'è (con il `created_at` letto, lo
    // stesso di `merged`): niente rilettura.
    Ok(RingGroupInfo::from(merged))
}

/// `InUse` con chi ha il ring group come destinazione.
pub async fn delete(
    state: &AppState,
    tenant: &TenantContext,
    name: &str,
) -> Result<(), ServiceError> {
    let deleted = domain::delete_ring_group(&tenant.db, name)
        .await
        .map_err(|error| ServiceError::from_validation(error, "name", false))?;
    if !deleted {
        return Err(ServiceError::NotFound);
    }
    regenerate_and_reload(state).await
}
