//! Applicazioni del tenant e loro token (spec Fase 4, pezzo 2, §6-§8): chi
//! le gestisce, limiti, stato dei token e autenticazione del Bearer, una volta
//! sola per API v1, pannello e TUI.
//!
//! In questo passo ci sono solo i contratti (tipi e firme): i corpi arrivano
//! con il Task 2 e fino ad allora ogni funzione risponde con un errore
//! interno.

use super::ServiceError;
use super::actor::Actor;
use super::page::{Page, PageRequest};
use crate::tenant::{AppState, TenantContext};
use mongodb::bson::DateTime;
use serde::Serialize;
use yggdrasil_acl::GrantEntry;

/// Stato di un token nella risorsa.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TokenStatus {
    Active,
    Expired,
    Revoked,
}

/// Token come lo vedono API, pannello e TUI: mai il valore né l'hash.
#[derive(Debug, Clone, PartialEq)]
pub struct TokenView {
    pub id: String,
    pub label: Option<String>,
    /// `yggt_<slug>_<id>`.
    pub prefix: String,
    pub created_at: DateTime,
    pub created_by: String,
    pub expires_at: Option<DateTime>,
    pub last_used_at: Option<DateTime>,
    pub revoked_at: Option<DateTime>,
    pub status: TokenStatus,
}

/// Applicazione come la vedono API, pannello e TUI.
#[derive(Debug, Clone, PartialEq)]
pub struct ApplicationView {
    pub id: String,
    pub name: String,
    pub description: Option<String>,
    /// Tutti i moduli concedibili, nell'ordine di `Module::ALL`.
    pub grants: Vec<GrantEntry>,
    pub active: bool,
    pub created_at: DateTime,
    pub updated_at: DateTime,
    pub created_by: String,
    pub active_tokens: u32,
    pub last_used_at: Option<DateTime>,
    /// Solo nel dettaglio; vuoto nell'elenco.
    pub tokens: Vec<TokenView>,
}

/// Applicazione nuova.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewApplication {
    pub name: String,
    pub description: Option<String>,
    pub grants: Vec<GrantEntry>,
}

/// Campi da cambiare (assenti: invariati; `description: Some(None)` la
/// toglie).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ApplicationPatch {
    pub name: Option<String>,
    pub description: Option<Option<String>>,
    pub grants: Option<Vec<GrantEntry>>,
    pub active: Option<bool>,
}

/// Filtri dell'elenco delle applicazioni.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ApplicationFilter {
    /// Testo cercato nel nome e nella descrizione.
    pub q: Option<String>,
    pub active: Option<bool>,
}

/// Token nuovo.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NewToken {
    pub label: Option<String>,
    pub expires_at: Option<DateTime>,
}

/// Esito della creazione di un token: il valore esce solo qui, una volta.
#[derive(Clone, PartialEq)]
pub struct CreatedToken {
    pub token: TokenView,
    pub value: String,
}

/// Senza il valore.
impl std::fmt::Debug for CreatedToken {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CreatedToken")
            .field("token", &self.token)
            .field("value", &"<omesso>")
            .finish()
    }
}

/// Applicazione che fa la richiesta con un token valido.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppPrincipal {
    pub app_id: String,
    pub app_name: String,
    pub token_id: String,
    /// `yggt_<slug>_<id>`.
    pub prefix: String,
    pub expires_at: Option<DateTime>,
    pub grants: Vec<GrantEntry>,
}

/// Perché un Bearer non vale. `Expired`, `Revoked` e `Disabled` solo con il
/// segreto giusto; ogni altro caso è `Unknown`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TokenRejection {
    Unknown,
    Expired,
    Revoked,
    Disabled,
    Internal,
}

/// Errore dei contratti non ancora implementati.
fn not_implemented() -> ServiceError {
    ServiceError::internal("servizio delle applicazioni non ancora implementato")
}

pub async fn list_applications(
    _state: &AppState,
    _tenant: &TenantContext,
    _filter: ApplicationFilter,
    _page: PageRequest,
) -> Result<Page<ApplicationView>, ServiceError> {
    Err(not_implemented())
}

pub async fn get_application(
    _state: &AppState,
    _tenant: &TenantContext,
    _id: &str,
) -> Result<ApplicationView, ServiceError> {
    Err(not_implemented())
}

pub async fn create_application(
    _state: &AppState,
    _tenant: &TenantContext,
    _actor: &Actor,
    _new: NewApplication,
) -> Result<ApplicationView, ServiceError> {
    Err(not_implemented())
}

pub async fn update_application(
    _state: &AppState,
    _tenant: &TenantContext,
    _actor: &Actor,
    _id: &str,
    _patch: ApplicationPatch,
) -> Result<ApplicationView, ServiceError> {
    Err(not_implemented())
}

pub async fn delete_application(
    _state: &AppState,
    _tenant: &TenantContext,
    _actor: &Actor,
    _id: &str,
) -> Result<(), ServiceError> {
    Err(not_implemented())
}

pub async fn create_token(
    _state: &AppState,
    _tenant: &TenantContext,
    _actor: &Actor,
    _app_id: &str,
    _new: NewToken,
) -> Result<CreatedToken, ServiceError> {
    Err(not_implemented())
}

pub async fn revoke_token(
    _state: &AppState,
    _tenant: &TenantContext,
    _actor: &Actor,
    _app_id: &str,
    _token_id: &str,
) -> Result<(), ServiceError> {
    Err(not_implemented())
}

/// Tenant e applicazione di un Bearer (forma, slug, tenant attivo,
/// documento, hash, poi revoca, scadenza, applicazione esistente e attiva).
pub async fn authenticate_token(
    _state: &AppState,
    _raw: &str,
) -> Result<(TenantContext, AppPrincipal), TokenRejection> {
    Err(TokenRejection::Internal)
}

/// Scrive `last_used_at` del token (al più una volta al minuto).
pub async fn touch_last_used(_state: &AppState, _tenant: &TenantContext, _token_id: &str) {}
