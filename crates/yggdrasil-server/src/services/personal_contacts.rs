//! Contatti personali dell'utente (Fase 3, pezzo 7): lo strato di servizio
//! di REST e pannello. Contratti del Task 1: le firme sono quelle
//! definitive, i corpi arrivano nel Task 3.
//!
//! Regola di riservatezza: `owner` è l'id dell'utente della sessione
//! (`TenantUser` nella REST, `require_tenant_self` nella web), mai un input.
//! Nessun nome, numero, email o nota in log, audit o errori.

use super::ServiceError;
use super::contacts::{ImportReport, LookupResult, Saved};
use crate::tenant::{AppState, TenantContext};
use serde::Serialize;
use yggdrasil_telephony::contacts::{Contact, LinkedExtension};
use yggdrasil_telephony::contacts::{
    ContactFields, ContactPage, ContactPatch, ImportMode, PersonalSettings,
};

/// L'utente della sessione, il suo interno e le sue scelte (`GET /me`).
#[derive(Debug, Clone, Serialize)]
pub struct Me {
    pub id: String,
    pub username: String,
    pub display_name: String,
    pub extension: Option<LinkedExtension>,
    pub settings: PersonalSettings,
}

fn not_yet<T>() -> Result<T, ServiceError> {
    Err(ServiceError::Failed {
        message: "operazione non ancora implementata".to_string(),
    })
}

pub async fn me(
    _state: &AppState,
    _tenant: &TenantContext,
    _owner: &str,
) -> Result<Me, ServiceError> {
    not_yet()
}

pub async fn settings_set(
    _state: &AppState,
    _tenant: &TenantContext,
    _owner: &str,
    _settings: PersonalSettings,
) -> Result<PersonalSettings, ServiceError> {
    not_yet()
}

pub async fn list(
    _state: &AppState,
    _tenant: &TenantContext,
    _owner: &str,
    _q: &str,
    _page: u64,
) -> Result<ContactPage, ServiceError> {
    not_yet()
}

pub async fn get(
    _state: &AppState,
    _tenant: &TenantContext,
    _owner: &str,
    _id: &str,
) -> Result<Contact, ServiceError> {
    not_yet()
}

pub async fn create(
    _state: &AppState,
    _tenant: &TenantContext,
    _owner: &str,
    _fields: ContactFields,
) -> Result<Saved, ServiceError> {
    not_yet()
}

pub async fn update(
    _state: &AppState,
    _tenant: &TenantContext,
    _owner: &str,
    _id: &str,
    _patch: ContactPatch,
) -> Result<Saved, ServiceError> {
    not_yet()
}

pub async fn delete(
    _state: &AppState,
    _tenant: &TenantContext,
    _owner: &str,
    _id: &str,
) -> Result<(), ServiceError> {
    not_yet()
}

pub async fn delete_many(
    _state: &AppState,
    _tenant: &TenantContext,
    _owner: &str,
    _ids: &[String],
) -> Result<u64, ServiceError> {
    not_yet()
}

pub async fn delete_all(
    _state: &AppState,
    _tenant: &TenantContext,
    _owner: &str,
) -> Result<u64, ServiceError> {
    not_yet()
}

pub async fn lookup(
    _state: &AppState,
    _tenant: &TenantContext,
    _owner: &str,
    _number: &str,
) -> Result<LookupResult, ServiceError> {
    not_yet()
}

pub async fn export_csv(
    _state: &AppState,
    _tenant: &TenantContext,
    _owner: &str,
    _q: &str,
) -> Result<Vec<u8>, ServiceError> {
    not_yet()
}

pub async fn import_csv(
    _state: &AppState,
    _tenant: &TenantContext,
    _owner: &str,
    _bytes: &[u8],
    _mode: ImportMode,
    _dry_run: bool,
) -> Result<ImportReport, ServiceError> {
    not_yet()
}
