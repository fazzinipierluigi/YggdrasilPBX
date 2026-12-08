//! Ruoli del tenant: elenco, dettaglio, creazione, modifica e cancellazione
//! dei ruoli personalizzati, catalogo dei moduli (spec della Fase 4, pezzo
//! 1, §6.2 e §8). Le regole di concessione stanno qui, una volta sola.
//!
//! Contratto del Task 1: le firme sono quelle definitive, i corpi arrivano
//! con il Task 2 (fino ad allora `ServiceError::Internal`); il catalogo dei
//! moduli è già completo.

use super::ServiceError;
use super::actor::Actor;
use super::users::{Page, PageRequest};
use crate::tenant::{AppState, TenantContext};
use yggdrasil_acl::{GrantEntry, Level, Module};

/// Ruolo come lo vedono API, pannello e TUI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoleView {
    pub slug: String,
    pub name: String,
    pub description: Option<String>,
    pub priority: u8,
    /// Una voce per ogni modulo, nell'ordine di [`Module::ALL`] (i moduli
    /// assenti dal ruolo valgono `Nessuno`).
    pub grants: Vec<GrantEntry>,
    pub is_system: bool,
    /// Utenti a cui è assegnato.
    pub users: u64,
}

/// Ruolo nuovo; `priority` assente vale 10.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewRole {
    pub slug: String,
    pub name: String,
    pub description: Option<String>,
    pub priority: Option<u8>,
    pub grants: Vec<GrantEntry>,
}

/// Campi da cambiare (assenti: invariati; `description: Some(None)` la
/// toglie).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RolePatch {
    pub name: Option<String>,
    pub description: Option<Option<String>>,
    pub priority: Option<u8>,
    pub grants: Option<Vec<GrantEntry>>,
}

/// Voce del catalogo dei moduli: nome e descrizione italiani e livelli.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModuleInfo {
    pub module: Module,
    pub label: &'static str,
    pub description: &'static str,
    pub levels: [Level; 4],
}

/// Catalogo dei moduli e dei livelli, generato da [`Module::ALL`]: un
/// modulo nuovo compare da solo.
pub fn module_catalog() -> Vec<ModuleInfo> {
    Module::ALL
        .into_iter()
        .map(|module| ModuleInfo {
            module,
            label: module.label_it(),
            description: module.description_it(),
            levels: [
                Level::Nessuno,
                Level::Elenco,
                Level::Lettura,
                Level::Scrittura,
            ],
        })
        .collect()
}

pub async fn list_roles(
    _state: &AppState,
    _tenant: &TenantContext,
    _page: PageRequest,
) -> Result<Page<RoleView>, ServiceError> {
    Err(ServiceError::Internal)
}

pub async fn get_role(
    _state: &AppState,
    _tenant: &TenantContext,
    _slug: &str,
) -> Result<RoleView, ServiceError> {
    Err(ServiceError::Internal)
}

pub async fn create_role(
    _state: &AppState,
    _tenant: &TenantContext,
    _actor: &Actor,
    _new: NewRole,
) -> Result<RoleView, ServiceError> {
    Err(ServiceError::Internal)
}

pub async fn update_role(
    _state: &AppState,
    _tenant: &TenantContext,
    _actor: &Actor,
    _slug: &str,
    _patch: RolePatch,
) -> Result<RoleView, ServiceError> {
    Err(ServiceError::Internal)
}

pub async fn delete_role(
    _state: &AppState,
    _tenant: &TenantContext,
    _actor: &Actor,
    _slug: &str,
) -> Result<(), ServiceError> {
    Err(ServiceError::Internal)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_has_every_module_with_four_levels() {
        let catalog = module_catalog();
        assert_eq!(catalog.len(), Module::ALL.len());
        assert!(
            catalog
                .iter()
                .any(|info| info.module == Module::Users && info.label == "Utenti e ruoli")
        );
    }
}
