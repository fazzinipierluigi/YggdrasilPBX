//! IVR del tenant: elenco, lettura, creazione, modifica e cancellazione.
//! Validazione, riferimenti e giri sono del dominio
//! (`yggdrasil_telephony::ivr`); qui si attribuisce l'errore al campo.

use super::{ServiceError, non_empty, regenerate_and_reload};
use crate::tenant::{AppState, TenantContext};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use yggdrasil_telephony::TelephonyError;
use yggdrasil_telephony::ivr::{self as domain, Ivr};
use yggdrasil_telephony::route::Destination;
use yggdrasil_telephony::validation::validate_name;

/// IVR come appare in elenco e in dettaglio.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct IvrInfo {
    pub name: String,
    pub number: Option<String>,
    pub greeting: String,
    pub options: BTreeMap<String, Destination>,
    pub timeout_s: u8,
    pub timeout_repeats: u8,
    pub no_input: Destination,
    pub invalid_sound: Option<String>,
    pub invalid_attempts: u8,
    pub invalid: Destination,
    pub direct_dial: bool,
    pub external_class: Option<String>,
}

impl From<Ivr> for IvrInfo {
    fn from(ivr: Ivr) -> Self {
        Self {
            name: ivr.name,
            number: ivr.number,
            greeting: ivr.greeting,
            options: ivr.options,
            timeout_s: ivr.timeout_s,
            timeout_repeats: ivr.timeout_repeats,
            no_input: ivr.no_input,
            invalid_sound: ivr.invalid_sound,
            invalid_attempts: ivr.invalid_attempts,
            invalid: ivr.invalid,
            direct_dial: ivr.direct_dial,
            external_class: ivr.external_class,
        }
    }
}

/// Campi di un IVR (il nome è a parte: in modifica non cambia). I campi
/// assenti prendono i predefiniti del dominio.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct IvrInput {
    #[serde(default)]
    pub number: Option<String>,
    pub greeting: String,
    #[serde(default)]
    pub options: BTreeMap<String, Destination>,
    #[serde(default)]
    pub timeout_s: Option<u8>,
    #[serde(default)]
    pub timeout_repeats: Option<u8>,
    pub no_input: Destination,
    #[serde(default)]
    pub invalid_sound: Option<String>,
    #[serde(default)]
    pub invalid_attempts: Option<u8>,
    pub invalid: Destination,
    #[serde(default)]
    pub direct_dial: bool,
    #[serde(default)]
    pub external_class: Option<String>,
}

impl IvrInput {
    fn into_ivr(self, name: &str) -> Ivr {
        let mut ivr = Ivr::new(name, &self.greeting, self.no_input, self.invalid);
        ivr.number = non_empty(self.number);
        ivr.options = self.options;
        ivr.timeout_s = self.timeout_s.unwrap_or(ivr.timeout_s);
        ivr.timeout_repeats = self.timeout_repeats.unwrap_or(ivr.timeout_repeats);
        ivr.invalid_sound = non_empty(self.invalid_sound);
        ivr.invalid_attempts = self.invalid_attempts.unwrap_or(ivr.invalid_attempts);
        ivr.direct_dial = self.direct_dial;
        ivr.external_class = non_empty(self.external_class);
        ivr
    }
}

/// Modifica parziale della v1 (spec 7b §8): un campo assente resta com'è;
/// per `number`, `invalid_sound` ed `external_class` `Some(None)` (o vuoto)
/// toglie; `options` sostituisce la mappa intera.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct IvrPatch {
    pub number: Option<Option<String>>,
    pub greeting: Option<String>,
    pub options: Option<BTreeMap<String, Destination>>,
    pub timeout_s: Option<u8>,
    pub timeout_repeats: Option<u8>,
    pub no_input: Option<Destination>,
    pub invalid_sound: Option<Option<String>>,
    pub invalid_attempts: Option<u8>,
    pub invalid: Option<Destination>,
    pub direct_dial: Option<bool>,
    pub external_class: Option<Option<String>>,
}

impl IvrPatch {
    /// Nessun campo da cambiare.
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// `ivr` con i campi presenti sostituiti.
    fn apply(self, mut ivr: Ivr) -> Ivr {
        if let Some(number) = self.number {
            ivr.number = non_empty(number);
        }
        if let Some(greeting) = self.greeting {
            ivr.greeting = greeting;
        }
        if let Some(options) = self.options {
            ivr.options = options;
        }
        if let Some(timeout_s) = self.timeout_s {
            ivr.timeout_s = timeout_s;
        }
        if let Some(timeout_repeats) = self.timeout_repeats {
            ivr.timeout_repeats = timeout_repeats;
        }
        if let Some(no_input) = self.no_input {
            ivr.no_input = no_input;
        }
        if let Some(invalid_sound) = self.invalid_sound {
            ivr.invalid_sound = non_empty(invalid_sound);
        }
        if let Some(invalid_attempts) = self.invalid_attempts {
            ivr.invalid_attempts = invalid_attempts;
        }
        if let Some(invalid) = self.invalid {
            ivr.invalid = invalid;
        }
        if let Some(direct_dial) = self.direct_dial {
            ivr.direct_dial = direct_dial;
        }
        if let Some(external_class) = self.external_class {
            ivr.external_class = non_empty(external_class);
        }
        ivr
    }
}

/// `AlreadyExists` è del nome se l'IVR esiste già (solo in creazione),
/// altrimenti del numero.
fn write_error(error: TelephonyError, name_taken: bool) -> ServiceError {
    match error {
        TelephonyError::AlreadyExists => ServiceError::Duplicate {
            field: if name_taken { "name" } else { "number" },
        },
        TelephonyError::NotFound(message) => ServiceError::ReferenceMissing {
            field: "destinations",
            message,
        },
        error @ TelephonyError::ExternalClassRequired => {
            ServiceError::from_validation(error, "external_class", false)
        }
        error => ServiceError::from_validation(error, "destinations", false),
    }
}

pub async fn list(_state: &AppState, tenant: &TenantContext) -> Result<Vec<IvrInfo>, ServiceError> {
    let ivrs = domain::list_ivrs(&tenant.db)
        .await
        .map_err(ServiceError::internal)?;
    Ok(ivrs.into_iter().map(IvrInfo::from).collect())
}

pub async fn get(
    _state: &AppState,
    tenant: &TenantContext,
    name: &str,
) -> Result<IvrInfo, ServiceError> {
    domain::find_ivr(&tenant.db, name)
        .await
        .map_err(ServiceError::internal)?
        .map(IvrInfo::from)
        .ok_or(ServiceError::NotFound)
}

pub async fn create(
    state: &AppState,
    tenant: &TenantContext,
    name: &str,
    input: IvrInput,
) -> Result<IvrInfo, ServiceError> {
    validate_name(name).map_err(|error| ServiceError::from_validation(error, "name", false))?;
    let name_taken = domain::find_ivr(&tenant.db, name)
        .await
        .map_err(ServiceError::internal)?
        .is_some();
    if name_taken {
        return Err(ServiceError::Duplicate { field: "name" });
    }
    let ivr = domain::create_ivr(&tenant.db, &input.into_ivr(name))
        .await
        .map_err(|error| write_error(error, false))?;
    regenerate_and_reload(state).await?;
    Ok(IvrInfo::from(ivr))
}

pub async fn update(
    state: &AppState,
    tenant: &TenantContext,
    name: &str,
    input: IvrInput,
) -> Result<(), ServiceError> {
    // Prima l'esistenza: un IVR inesistente è 404 anche con campi non validi.
    domain::find_ivr(&tenant.db, name)
        .await
        .map_err(ServiceError::internal)?
        .ok_or(ServiceError::NotFound)?;
    let updated = domain::update_ivr(&tenant.db, &input.into_ivr(name))
        .await
        .map_err(|error| write_error(error, false))?;
    if !updated {
        return Err(ServiceError::NotFound);
    }
    regenerate_and_reload(state).await
}

/// Modifica parziale (v1): legge l'IVR, unisce i campi presenti, valida
/// l'IVR intero col dominio prima di scrivere e rigenera una volta.
pub async fn patch(
    state: &AppState,
    tenant: &TenantContext,
    name: &str,
    changes: IvrPatch,
) -> Result<IvrInfo, ServiceError> {
    let current = domain::find_ivr(&tenant.db, name)
        .await
        .map_err(ServiceError::internal)?
        .ok_or(ServiceError::NotFound)?;
    let merged = changes.apply(current);
    let updated = domain::update_ivr(&tenant.db, &merged)
        .await
        .map_err(|error| write_error(error, false))?;
    if !updated {
        return Err(ServiceError::NotFound);
    }
    regenerate_and_reload(state).await?;
    // Il dominio scrive l'IVR così com'è (con il `created_at` letto, lo
    // stesso di `merged`): niente rilettura.
    Ok(IvrInfo::from(merged))
}

/// `InUse` con chi ha l'IVR come destinazione.
pub async fn delete(
    state: &AppState,
    tenant: &TenantContext,
    name: &str,
) -> Result<(), ServiceError> {
    let deleted = domain::delete_ivr(&tenant.db, name)
        .await
        .map_err(|error| ServiceError::from_validation(error, "name", false))?;
    if !deleted {
        return Err(ServiceError::NotFound);
    }
    regenerate_and_reload(state).await
}
