//! Gruppi di paging del tenant: elenco, lettura, creazione, modifica e
//! cancellazione. Validazione, numeri, membri e classi sono del dominio
//! (`yggdrasil_telephony::page_group`); qui si attribuisce l'errore al
//! campo e si rigenera la configurazione.

use super::{ServiceError, regenerate_and_reload};
use crate::tenant::{AppState, TenantContext};
use serde::Deserialize;
use yggdrasil_telephony::TelephonyError;
use yggdrasil_telephony::page_group::{self as domain, AutoAnswer, PageGroup, PageMode};
use yggdrasil_telephony::validation::validate_name;

/// Campi di un gruppo (il nome è a parte: in modifica non cambia). I campi
/// assenti prendono i predefiniti del dominio (a senso unico, occupati
/// saltati, risposta automatica, 120 s, tutte le classi).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct PageGroupInput {
    pub number: String,
    pub members: Vec<String>,
    #[serde(default)]
    pub mode: Option<PageMode>,
    #[serde(default)]
    pub skip_busy: Option<bool>,
    #[serde(default)]
    pub auto_answer: Option<AutoAnswer>,
    #[serde(default)]
    pub max_seconds: Option<u32>,
    #[serde(default)]
    pub allowed_classes: Vec<String>,
}

impl PageGroupInput {
    fn into_group(self, name: &str) -> PageGroup {
        let mut group = PageGroup::new(name, &self.number, self.members);
        group.mode = self.mode.unwrap_or(group.mode);
        group.skip_busy = self.skip_busy.unwrap_or(group.skip_busy);
        group.auto_answer = self.auto_answer.unwrap_or(group.auto_answer);
        group.max_seconds = self.max_seconds.unwrap_or(group.max_seconds);
        group.allowed_classes = self.allowed_classes;
        group
    }
}

/// Modifica parziale della v1 (spec 7b §10): un campo assente resta com'è;
/// `members` e `allowed_classes` sostituiscono l'elenco intero (`[]` di
/// classi = tutte).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PageGroupPatch {
    pub number: Option<String>,
    pub members: Option<Vec<String>>,
    pub mode: Option<PageMode>,
    pub skip_busy: Option<bool>,
    pub auto_answer: Option<AutoAnswer>,
    pub max_seconds: Option<u32>,
    pub allowed_classes: Option<Vec<String>>,
}

impl PageGroupPatch {
    /// Nessun campo da cambiare.
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// `group` con i campi presenti sostituiti.
    fn apply(self, mut group: PageGroup) -> PageGroup {
        if let Some(number) = self.number {
            group.number = number;
        }
        if let Some(members) = self.members {
            group.members = members;
        }
        if let Some(mode) = self.mode {
            group.mode = mode;
        }
        if let Some(skip_busy) = self.skip_busy {
            group.skip_busy = skip_busy;
        }
        if let Some(auto_answer) = self.auto_answer {
            group.auto_answer = auto_answer;
        }
        if let Some(max_seconds) = self.max_seconds {
            group.max_seconds = max_seconds;
        }
        if let Some(allowed_classes) = self.allowed_classes {
            group.allowed_classes = allowed_classes;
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
        error => ServiceError::from_validation(error, "members", false),
    }
}

pub async fn list(
    _state: &AppState,
    tenant: &TenantContext,
) -> Result<Vec<PageGroup>, ServiceError> {
    domain::list_page_groups(&tenant.db)
        .await
        .map_err(ServiceError::internal)
}

pub async fn get(
    _state: &AppState,
    tenant: &TenantContext,
    name: &str,
) -> Result<PageGroup, ServiceError> {
    domain::find_page_group(&tenant.db, name)
        .await
        .map_err(ServiceError::internal)?
        .ok_or(ServiceError::NotFound)
}

pub async fn create(
    state: &AppState,
    tenant: &TenantContext,
    name: &str,
    input: PageGroupInput,
) -> Result<PageGroup, ServiceError> {
    validate_name(name).map_err(|error| ServiceError::from_validation(error, "name", false))?;
    if domain::find_page_group(&tenant.db, name)
        .await
        .map_err(ServiceError::internal)?
        .is_some()
    {
        return Err(ServiceError::Duplicate { field: "name" });
    }
    let group = domain::create_page_group(&tenant.db, &input.into_group(name))
        .await
        .map_err(write_error)?;
    regenerate_and_reload(state).await?;
    Ok(group)
}

pub async fn update(
    state: &AppState,
    tenant: &TenantContext,
    name: &str,
    input: PageGroupInput,
) -> Result<(), ServiceError> {
    // Prima l'esistenza: un gruppo inesistente è 404 anche con campi non
    // validi.
    get(state, tenant, name).await?;
    let updated = domain::update_page_group(&tenant.db, &input.into_group(name))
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
    changes: PageGroupPatch,
) -> Result<PageGroup, ServiceError> {
    let current = get(state, tenant, name).await?;
    let merged = changes.apply(current);
    let updated = domain::update_page_group(&tenant.db, &merged)
        .await
        .map_err(write_error)?;
    if !updated {
        return Err(ServiceError::NotFound);
    }
    regenerate_and_reload(state).await?;
    // Il dominio scrive il gruppo così com'è: niente rilettura.
    Ok(merged)
}

pub async fn delete(
    state: &AppState,
    tenant: &TenantContext,
    name: &str,
) -> Result<(), ServiceError> {
    let deleted = domain::delete_page_group(&tenant.db, name)
        .await
        .map_err(|error| ServiceError::from_validation(error, "name", false))?;
    if !deleted {
        return Err(ServiceError::NotFound);
    }
    regenerate_and_reload(state).await
}
