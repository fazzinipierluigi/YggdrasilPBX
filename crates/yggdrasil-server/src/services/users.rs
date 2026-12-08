//! Utenti del tenant: elenco, dettaglio, creazione, modifica,
//! disattivazione, cancellazione, ruoli e password (spec della Fase 4,
//! pezzo 1, §6-§7). Le regole di sicurezza stanno qui, una volta sola, per
//! API v1, pannello e TUI.
//!
//! Contratto del Task 1: le firme sono quelle definitive, i corpi arrivano
//! con il Task 2 (fino ad allora `ServiceError::Internal`).

use super::ServiceError;
use super::actor::Actor;
use crate::tenant::{AppState, TenantContext};
use mongodb::bson::DateTime;
use std::collections::BTreeMap;
use yggdrasil_acl::{Level, Module};
use yggdrasil_auth::user::AuthSource;

/// Utente come lo vedono API, pannello e TUI: mai `password_hash`.
#[derive(Debug, Clone, PartialEq)]
pub struct UserView {
    pub id: String,
    pub username: String,
    pub display_name: String,
    pub email: Option<String>,
    pub active: bool,
    pub auth_source: AuthSource,
    pub must_change_password: bool,
    /// Slug dei ruoli assegnati.
    pub roles: Vec<String>,
    /// Interno legato all'utente (sola lettura).
    pub extension: Option<String>,
    pub created_at: DateTime,
    pub updated_at: Option<DateTime>,
    pub last_login_at: Option<DateTime>,
}

/// Filtri dell'elenco degli utenti.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UserFilter {
    /// Testo cercato in nome utente, nome ed email.
    pub q: Option<String>,
    pub active: Option<bool>,
    /// Slug di un ruolo assegnato.
    pub role: Option<String>,
}

/// Pagina richiesta: al più `limit` voci dopo la chiave `after`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PageRequest {
    pub limit: u32,
    pub after: Option<String>,
}

/// Pagina di un elenco: `next_after` è la chiave dell'ultima voce se ce ne
/// sono altre, `None` in fondo.
#[derive(Debug, Clone, PartialEq)]
pub struct Page<T> {
    pub items: Vec<T>,
    pub next_after: Option<String>,
}

/// Utente nuovo. `password` assente: la genera il server.
#[derive(Clone, PartialEq, Eq)]
pub struct NewUser {
    pub username: String,
    pub display_name: String,
    pub email: Option<String>,
    pub password: Option<String>,
    pub roles: Vec<String>,
}

/// Senza la password.
impl std::fmt::Debug for NewUser {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NewUser")
            .field("username", &self.username)
            .field("display_name", &self.display_name)
            .field("email", &self.email)
            .field("password", &self.password.as_ref().map(|_| "***"))
            .field("roles", &self.roles)
            .finish()
    }
}

/// Campi da cambiare (assenti: invariati; `email: Some(None)` la toglie).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UserPatch {
    pub display_name: Option<String>,
    pub email: Option<Option<String>>,
    pub active: Option<bool>,
}

/// Esito della creazione: la password generata esce solo qui, una volta.
#[derive(Clone, PartialEq)]
pub struct CreatedUser {
    pub user: UserView,
    pub generated_password: Option<String>,
}

/// Senza la password generata.
impl std::fmt::Debug for CreatedUser {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CreatedUser")
            .field("user", &self.user)
            .field(
                "generated_password",
                &self.generated_password.as_ref().map(|_| "***"),
            )
            .finish()
    }
}

/// Profilo dell'utente della sessione con i permessi effettivi
/// (breakglass compreso).
#[derive(Debug, Clone, PartialEq)]
pub struct MeView {
    pub user: UserView,
    pub permissions: BTreeMap<Module, Level>,
}

pub async fn list_users(
    _state: &AppState,
    _tenant: &TenantContext,
    _filter: UserFilter,
    _page: PageRequest,
) -> Result<Page<UserView>, ServiceError> {
    Err(ServiceError::Internal)
}

pub async fn get_user(
    _state: &AppState,
    _tenant: &TenantContext,
    _id: &str,
) -> Result<UserView, ServiceError> {
    Err(ServiceError::Internal)
}

pub async fn create_user(
    _state: &AppState,
    _tenant: &TenantContext,
    _actor: &Actor,
    _new: NewUser,
) -> Result<CreatedUser, ServiceError> {
    Err(ServiceError::Internal)
}

pub async fn update_user(
    _state: &AppState,
    _tenant: &TenantContext,
    _actor: &Actor,
    _id: &str,
    _patch: UserPatch,
) -> Result<UserView, ServiceError> {
    Err(ServiceError::Internal)
}

pub async fn delete_user(
    _state: &AppState,
    _tenant: &TenantContext,
    _actor: &Actor,
    _id: &str,
) -> Result<(), ServiceError> {
    Err(ServiceError::Internal)
}

pub async fn set_user_roles(
    _state: &AppState,
    _tenant: &TenantContext,
    _actor: &Actor,
    _id: &str,
    _roles: Vec<String>,
) -> Result<UserView, ServiceError> {
    Err(ServiceError::Internal)
}

/// Reimposta la password (scelta o, con `None`, generata): restituisce la
/// password generata, una volta sola.
pub async fn reset_password(
    _state: &AppState,
    _tenant: &TenantContext,
    _actor: &Actor,
    _id: &str,
    _password: Option<String>,
) -> Result<Option<String>, ServiceError> {
    Err(ServiceError::Internal)
}

/// Cambio della propria password con la vecchia; chiude le altre sessioni
/// tranne quella di `keep_token`.
pub async fn change_own_password(
    _state: &AppState,
    _tenant: &TenantContext,
    _user_id: &str,
    _current: &str,
    _new: &str,
    _keep_token: &str,
) -> Result<(), ServiceError> {
    Err(ServiceError::Internal)
}

pub async fn me(
    _state: &AppState,
    _tenant: &TenantContext,
    _user_id: &str,
) -> Result<MeView, ServiceError> {
    Err(ServiceError::Internal)
}
