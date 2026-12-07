//! Rubrica condivisa del tenant (Fase 3, pezzo 6): lo strato di servizio
//! di REST, pannello e TUI. Contratti del Task 2: le firme sono quelle
//! definitive, i corpi arrivano nel Task 4 (per ora `Internal`).
//!
//! Il chiamante ha già verificato il permesso del modulo `Contacts`; `user`
//! è l'id dell'utente per l'audit e `updated_by`.

use super::ServiceError;
use crate::tenant::{AppState, TenantContext};
use serde::Serialize;
use yggdrasil_telephony::contacts::{
    CallerNameMode, Contact, ContactFields, ContactMatch, ContactPage, ContactPatch,
    ContactsSettings, ImportMode, RowError,
};

/// Contatto scritto, con gli altri contatti che hanno già uno dei suoi
/// numeri.
#[derive(Debug, Clone, Serialize)]
pub struct Saved {
    pub contact: Contact,
    pub duplicates: Vec<ContactMatch>,
}

/// Che nome avrebbe un numero (`GET …/contacts/lookup`).
#[derive(Debug, Clone, Serialize)]
pub struct LookupResult {
    pub keys: Vec<String>,
    #[serde(rename = "match")]
    pub matched: Option<ContactMatch>,
    pub name: Option<String>,
}

/// Esito di un'importazione, anche in anteprima.
#[derive(Debug, Clone, Default, Serialize)]
pub struct ImportReport {
    pub created: u64,
    pub updated: u64,
    pub deleted: u64,
    pub warnings: Vec<String>,
    pub errors: Vec<RowError>,
    /// Errori oltre i primi elencati.
    pub more: u64,
}

/// Contatori del listener interno, per la scheda delle impostazioni.
#[derive(Debug, Clone, Default, Serialize)]
pub struct LookupStats {
    pub active: bool,
    pub hits: u64,
    pub misses: u64,
    pub refused: u64,
    pub errors: u64,
    pub last_hit: Option<String>,
}

/// Impostazioni della rubrica e stato del listener.
#[derive(Debug, Clone, Serialize)]
pub struct SettingsView {
    pub caller_name: CallerNameMode,
    pub lookup: LookupStats,
}

pub async fn list(
    _state: &AppState,
    _tenant: &TenantContext,
    _q: &str,
    _page: u64,
) -> Result<ContactPage, ServiceError> {
    Err(ServiceError::Internal)
}

pub async fn get(
    _state: &AppState,
    _tenant: &TenantContext,
    _id: &str,
) -> Result<Contact, ServiceError> {
    Err(ServiceError::Internal)
}

pub async fn create(
    _state: &AppState,
    _tenant: &TenantContext,
    _user: &str,
    _fields: ContactFields,
) -> Result<Saved, ServiceError> {
    Err(ServiceError::Internal)
}

pub async fn update(
    _state: &AppState,
    _tenant: &TenantContext,
    _user: &str,
    _id: &str,
    _patch: ContactPatch,
) -> Result<Saved, ServiceError> {
    Err(ServiceError::Internal)
}

pub async fn delete(
    _state: &AppState,
    _tenant: &TenantContext,
    _user: &str,
    _id: &str,
) -> Result<(), ServiceError> {
    Err(ServiceError::Internal)
}

pub async fn delete_many(
    _state: &AppState,
    _tenant: &TenantContext,
    _user: &str,
    _ids: &[String],
) -> Result<u64, ServiceError> {
    Err(ServiceError::Internal)
}

pub async fn lookup(
    _state: &AppState,
    _tenant: &TenantContext,
    _number: &str,
) -> Result<LookupResult, ServiceError> {
    Err(ServiceError::Internal)
}

pub async fn export_csv(
    _state: &AppState,
    _tenant: &TenantContext,
    _user: &str,
    _q: &str,
) -> Result<Vec<u8>, ServiceError> {
    Err(ServiceError::Internal)
}

pub async fn import_csv(
    _state: &AppState,
    _tenant: &TenantContext,
    _user: &str,
    _bytes: &[u8],
    _mode: ImportMode,
    _dry_run: bool,
) -> Result<ImportReport, ServiceError> {
    Err(ServiceError::Internal)
}

pub async fn settings_get(
    _state: &AppState,
    _tenant: &TenantContext,
) -> Result<SettingsView, ServiceError> {
    Err(ServiceError::Internal)
}

pub async fn settings_set(
    _state: &AppState,
    _tenant: &TenantContext,
    _user: &str,
    _settings: ContactsSettings,
) -> Result<SettingsView, ServiceError> {
    Err(ServiceError::Internal)
}
