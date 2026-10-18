//! Interni: elenco, lettura, creazione, modifica, cancellazione e
//! rigenerazione della password SIP.

use super::{ServiceError, delete_unless_in_use, non_empty, regenerate_and_reload};
use crate::tenant::{AppState, TenantContext};
use serde::Serialize;
use yggdrasil_telephony::TelephonyError;
use yggdrasil_telephony::extension::{self as domain, Extension};
use yggdrasil_telephony::route::{DestinationKind, routes_with_destination};

/// Interno come appare in elenco e in dettaglio: mai la password SIP.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ExtensionInfo {
    pub number: String,
    pub display_name: String,
    pub sip_username: String,
    pub outbound_caller_id: Option<String>,
}

impl From<Extension> for ExtensionInfo {
    fn from(extension: Extension) -> Self {
        Self {
            number: extension.number,
            display_name: extension.display_name,
            sip_username: extension.sip_username,
            outbound_caller_id: extension.outbound_caller_id,
        }
    }
}

/// Interno appena creato o con la password appena rigenerata: è l'unica
/// occasione in cui la password SIP esce dal server. `Debug` la oscura, così
/// non finisce nei log per sbaglio.
#[derive(Clone, PartialEq, Eq, Serialize)]
pub struct CreatedExtension {
    pub number: String,
    pub display_name: String,
    pub sip_username: String,
    pub sip_password: String,
    pub outbound_caller_id: Option<String>,
}

impl std::fmt::Debug for CreatedExtension {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CreatedExtension")
            .field("number", &self.number)
            .field("display_name", &self.display_name)
            .field("sip_username", &self.sip_username)
            .field("sip_password", &"<oscurata>")
            .field("outbound_caller_id", &self.outbound_caller_id)
            .finish()
    }
}

impl From<Extension> for CreatedExtension {
    fn from(extension: Extension) -> Self {
        Self {
            number: extension.number,
            display_name: extension.display_name,
            sip_username: extension.sip_username,
            sip_password: extension.sip_password,
            outbound_caller_id: extension.outbound_caller_id,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewExtension {
    pub number: String,
    pub display_name: String,
    /// Facoltativo; vuoto equivale ad assente.
    pub outbound_caller_id: Option<String>,
}

/// Modifica di un interno. Il numero (e quindi lo username SIP) non cambia.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtensionChanges {
    pub display_name: String,
    /// Assente: invariato; vuoto: tolto; altrimenti sostituito.
    pub outbound_caller_id: Option<String>,
}

pub async fn list_extensions(
    _state: &AppState,
    tenant: &TenantContext,
) -> Result<Vec<ExtensionInfo>, ServiceError> {
    let extensions = domain::list_extensions(&tenant.db)
        .await
        .map_err(ServiceError::internal)?;
    Ok(extensions.into_iter().map(ExtensionInfo::from).collect())
}

pub async fn get_extension(
    _state: &AppState,
    tenant: &TenantContext,
    number: &str,
) -> Result<ExtensionInfo, ServiceError> {
    domain::find_extension(&tenant.db, number)
        .await
        .map_err(ServiceError::internal)?
        .map(ExtensionInfo::from)
        .ok_or(ServiceError::NotFound)
}

pub async fn create_extension(
    state: &AppState,
    tenant: &TenantContext,
    input: NewExtension,
) -> Result<CreatedExtension, ServiceError> {
    let caller_id = non_empty(input.outbound_caller_id);
    // Il dominio valida il numero (`InvalidIdentifier`) e poi il CallerID
    // (`InvalidValue`): il tipo d'errore dice il campo.
    let extension = domain::create_extension_with_caller_id(
        &tenant.db,
        &input.number,
        &input.display_name,
        tenant.slug.as_str(),
        caller_id.as_deref(),
    )
    .await
    .map_err(|error| match error {
        TelephonyError::AlreadyExists => ServiceError::Duplicate { field: "number" },
        TelephonyError::InvalidValue(_) => {
            ServiceError::from_validation(error, "outbound_caller_id", true)
        }
        error => ServiceError::from_validation(error, "number", true),
    })?;
    regenerate_and_reload(state).await?;
    Ok(CreatedExtension::from(extension))
}

pub async fn update_extension(
    state: &AppState,
    tenant: &TenantContext,
    number: &str,
    changes: ExtensionChanges,
) -> Result<(), ServiceError> {
    // Il CallerID si scrive per primo: se non è valido o l'interno non
    // esiste il nome resta com'era.
    if let Some(caller_id) = changes.outbound_caller_id {
        let caller_id = non_empty(Some(caller_id));
        let found = domain::set_outbound_caller_id(&tenant.db, number, caller_id.as_deref())
            .await
            .map_err(|error| ServiceError::from_validation(error, "outbound_caller_id", true))?;
        if !found {
            return Err(ServiceError::NotFound);
        }
    }
    let updated = domain::update_extension(&tenant.db, number, &changes.display_name)
        .await
        .map_err(ServiceError::internal)?;
    if !updated {
        return Err(ServiceError::NotFound);
    }
    regenerate_and_reload(state).await
}

/// `InUse` con i nomi delle rotte in entrata che hanno l'interno come
/// destinazione.
pub async fn delete_extension(
    state: &AppState,
    tenant: &TenantContext,
    number: &str,
) -> Result<(), ServiceError> {
    let deleted = delete_unless_in_use(
        || domain::delete_extension(&tenant.db, number),
        || routes_with_destination(&tenant.db, DestinationKind::Extension, number),
    )
    .await?;
    if !deleted {
        return Err(ServiceError::NotFound);
    }
    regenerate_and_reload(state).await
}

/// Nomi delle rotte in entrata che hanno l'interno come destinazione (e ne
/// bloccano la cancellazione), per la conferma della UI.
pub async fn extension_references(
    _state: &AppState,
    tenant: &TenantContext,
    number: &str,
) -> Result<Vec<String>, ServiceError> {
    routes_with_destination(&tenant.db, DestinationKind::Extension, number)
        .await
        .map_err(ServiceError::internal)
}

/// Nuova password SIP per l'interno; username, nome e CallerID invariati.
/// La configurazione è rigenerata: il telefono va riconfigurato.
pub async fn regenerate_sip_password(
    state: &AppState,
    tenant: &TenantContext,
    number: &str,
) -> Result<CreatedExtension, ServiceError> {
    let extension = domain::regenerate_sip_password(&tenant.db, number)
        .await
        .map_err(|error| match error {
            TelephonyError::NotFound(_) => ServiceError::NotFound,
            error => ServiceError::internal(error),
        })?;
    regenerate_and_reload(state).await?;
    Ok(CreatedExtension::from(extension))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn created_extension_debug_hides_the_password() {
        let created = CreatedExtension {
            number: "100".to_string(),
            display_name: "Reception".to_string(),
            sip_username: "acme-100".to_string(),
            sip_password: "segreto-sip".to_string(),
            outbound_caller_id: None,
        };
        let debug = format!("{created:?}");
        assert!(!debug.contains("segreto-sip"), "{debug}");
        assert!(debug.contains("acme-100"), "{debug}");
    }
}
