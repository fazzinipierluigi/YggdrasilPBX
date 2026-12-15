//! Tipi e server function delle applicazioni del tenant e dei loro token
//! (Fase 4, pezzo 2): pagine `/{t}/admin/applications` e
//! `/{t}/admin/applications/{id}`, e operazioni della TUI (che passano dalle
//! stesse funzioni di [`ApplicationsBackend`]).
//!
//! Le regole (spec §6-§8) stanno tutte in `services::applications` del
//! server: qui e nel backend solo la guardia di rotta, la conversione dei
//! campi e le viste. Quello che chi guarda può fare
//! ([`ApplicationRow::can_act`], [`ApplicationsView::can_write`],
//! [`ModuleView::max_level`]) lo calcola il servizio, così la pagina mostra
//! solo ciò che il servizio accetterebbe.
//!
//! Il valore di un token esce una volta sola, in [`CreatedTokenView::value`]
//! della risposta di [`ui_applications_token_create`], e non compare mai nel
//! `Debug`; nessun argomento delle server function porta segreti.

use super::manage::ManageError;
#[cfg(any(feature = "ssr", test))]
use super::users::grants_of;
use super::users::{GrantView, ModuleView};
use leptos::prelude::*;
use serde::{Deserialize, Serialize};

/// Stato di un token adesso.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Hash)]
#[serde(rename_all = "snake_case")]
pub enum TokenState {
    Active,
    Expired,
    Revoked,
}

/// Un token come lo mostrano scheda e TUI: mai il valore né l'hash.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Hash)]
pub struct TokenRow {
    pub id: String,
    pub label: Option<String>,
    /// `yggt_<slug>_<id>`: la parte pubblica, per riconoscerlo.
    pub prefix: String,
    pub state: TokenState,
    /// Creazione (secondi Unix).
    pub created_unix: i64,
    pub created_by: String,
    /// Scadenza (secondi Unix); `None`: nessuna.
    pub expires_unix: Option<i64>,
    /// Ultimo uso (secondi Unix), indietro al più di un minuto.
    pub last_used_unix: Option<i64>,
    pub revoked_unix: Option<i64>,
}

/// Un'applicazione come la mostrano elenco, scheda e TUI.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Hash)]
pub struct ApplicationRow {
    pub id: String,
    pub name: String,
    pub description: Option<String>,
    pub active: bool,
    /// Un livello per ogni modulo concedibile (senza `Users` e
    /// `Applications`), nell'ordine del catalogo.
    pub grants: Vec<GrantView>,
    pub active_tokens: u32,
    /// Ultimo uso del suo token usato più di recente (secondi Unix).
    pub last_used_unix: Option<i64>,
    pub created_unix: i64,
    pub updated_unix: i64,
    pub created_by: String,
    /// Chi guarda può agire su di lei (modifica, sospensione, token,
    /// cancellazione): `Applications: Scrittura` propria e permessi
    /// dell'applicazione entro i suoi.
    pub can_act: bool,
}

impl ApplicationRow {
    /// Moduli con un livello diverso da `Nessuno`.
    pub fn granted_modules(&self) -> usize {
        self.grants
            .iter()
            .filter(|grant| grant.level != super::manage::AccessLevel::Nessuno)
            .count()
    }
}

/// Pagina dell'elenco delle applicazioni.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApplicationsView {
    pub applications: Vec<ApplicationRow>,
    /// Cursore della pagina successiva (`after` di [`ui_applications_list`]).
    pub next_cursor: Option<String>,
    /// Moduli concedibili a un'applicazione, con il livello più alto che chi
    /// guarda può concedere.
    pub modules: Vec<ModuleView>,
    /// Chi guarda ha `Applications: Scrittura` propria (crea applicazioni).
    pub can_write: bool,
}

/// Scheda di un'applicazione con i suoi token, dal più recente.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApplicationDetail {
    pub application: ApplicationRow,
    pub tokens: Vec<TokenRow>,
    /// Come in [`ApplicationsView::modules`].
    pub modules: Vec<ModuleView>,
    pub can_write: bool,
}

/// Dati di un'applicazione nuova.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApplicationInput {
    pub name: String,
    /// Vuota: nessuna descrizione.
    pub description: String,
    /// I moduli assenti valgono `Nessuno`.
    pub grants: Vec<GrantView>,
}

/// Nome, descrizione, permessi e stato di un'applicazione (tutti, come si
/// vogliono dopo la modifica).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApplicationUpdateInput {
    pub name: String,
    /// Vuota: nessuna descrizione.
    pub description: String,
    pub grants: Vec<GrantView>,
    pub active: bool,
}

/// Token nuovo.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TokenInput {
    /// Vuota: nessuna etichetta.
    pub label: String,
    /// Ultimo giorno di validità `AAAA-MM-GG` (il token scade all'inizio del
    /// giorno dopo, nel fuso del centralino); vuoto: nessuna scadenza.
    pub expires_on: String,
}

/// Token appena creato con il suo valore: esce solo in questa risposta.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreatedTokenView {
    pub token: TokenRow,
    pub value: String,
}

/// Senza il valore.
impl std::fmt::Debug for CreatedTokenView {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CreatedTokenView")
            .field("token", &self.token)
            .field("value", &"<nascosto>")
            .finish()
    }
}

// ------------------------------------------------------------ backend ----

#[cfg(feature = "ssr")]
pub use backend::ApplicationsBackend;

#[cfg(feature = "ssr")]
mod backend {
    use super::*;
    use crate::server::manage::ManageFuture;

    /// Implementazione lato server, nel [`crate::server::ManageBackend`]:
    /// una funzione per server function, con lo stesso nome; il primo
    /// argomento è il tenant.
    #[derive(Debug, Clone, Copy)]
    pub struct ApplicationsBackend {
        /// Ricerca `q`, pagina dopo il cursore `after` (vuoto: la prima).
        pub ui_applications_list: fn(String, String, String) -> ManageFuture<ApplicationsView>,
        /// Tenant e id dell'applicazione.
        pub ui_applications_get: fn(String, String) -> ManageFuture<ApplicationDetail>,
        pub ui_applications_create: fn(String, ApplicationInput) -> ManageFuture<ApplicationRow>,
        /// Tenant, id e dati come si vogliono dopo.
        pub ui_applications_update:
            fn(String, String, ApplicationUpdateInput) -> ManageFuture<ApplicationDetail>,
        /// Tenant, id e stato voluto: il resto dell'applicazione non cambia.
        pub ui_applications_set_active: fn(String, String, bool) -> ManageFuture<ApplicationDetail>,
        pub ui_applications_delete: fn(String, String) -> ManageFuture<()>,
        /// Tenant, id dell'applicazione e token: il valore solo qui.
        pub ui_applications_token_create:
            fn(String, String, TokenInput) -> ManageFuture<CreatedTokenView>,
        /// Tenant, id dell'applicazione e id del token.
        pub ui_applications_token_revoke: fn(String, String, String) -> ManageFuture<()>,
    }
}

#[cfg(feature = "ssr")]
fn backend() -> Result<ApplicationsBackend, ManageError> {
    Ok(super::manage::manage_backend()?.applications)
}

// --------------------------------------------------- server function ----

/// Applicazioni del tenant (ricerca `q` nel nome e nella descrizione,
/// pagina dopo `after`). `Applications: Elenco`.
#[server(prefix = "/api", endpoint = "ui_applications_list")]
pub async fn ui_applications_list(
    tenant: String,
    #[server(default)] q: String,
    #[server(default)] after: String,
) -> Result<ApplicationsView, ManageError> {
    (backend()?.ui_applications_list)(tenant, q, after).await
}

/// Scheda di un'applicazione con i token (mai i valori).
/// `Applications: Lettura`.
#[server(prefix = "/api", endpoint = "ui_applications_get")]
pub async fn ui_applications_get(
    tenant: String,
    id: String,
) -> Result<ApplicationDetail, ManageError> {
    (backend()?.ui_applications_get)(tenant, id).await
}

/// Crea un'applicazione attiva; `grants` come `Extensions:Scrittura,Cdr:Lettura`.
/// `Applications: Scrittura`.
#[server(prefix = "/api", endpoint = "ui_applications_create")]
pub async fn ui_applications_create(
    tenant: String,
    name: String,
    #[server(default)] description: String,
    #[server(default)] grants: String,
) -> Result<ApplicationRow, ManageError> {
    let input = ApplicationInput {
        name,
        description,
        grants: grants_of(&grants)?,
    };
    (backend()?.ui_applications_create)(tenant, input).await
}

/// Nome, descrizione, permessi e stato (tutti, come si vogliono dopo).
/// `Applications: Scrittura`.
#[server(prefix = "/api", endpoint = "ui_applications_update")]
pub async fn ui_applications_update(
    tenant: String,
    id: String,
    name: String,
    #[server(default)] description: String,
    #[server(default)] grants: String,
    active: bool,
) -> Result<ApplicationDetail, ManageError> {
    let input = ApplicationUpdateInput {
        name,
        description,
        grants: grants_of(&grants)?,
        active,
    };
    (backend()?.ui_applications_update)(tenant, id, input).await
}

/// Sospende (`active` falso) o riattiva un'applicazione senza toccare nome,
/// descrizione e permessi. `Applications: Scrittura`.
#[server(prefix = "/api", endpoint = "ui_applications_set_active")]
pub async fn ui_applications_set_active(
    tenant: String,
    id: String,
    active: bool,
) -> Result<ApplicationDetail, ManageError> {
    (backend()?.ui_applications_set_active)(tenant, id, active).await
}

/// Elimina un'applicazione e tutti i suoi token. `Applications: Scrittura`.
#[server(prefix = "/api", endpoint = "ui_applications_delete")]
pub async fn ui_applications_delete(tenant: String, id: String) -> Result<(), ManageError> {
    (backend()?.ui_applications_delete)(tenant, id).await
}

/// Token nuovo dell'applicazione `id` (etichetta e ultimo giorno
/// `AAAA-MM-GG` facoltativi): l'unica risposta con il valore.
/// `Applications: Scrittura`.
#[server(prefix = "/api", endpoint = "ui_applications_token_create")]
pub async fn ui_applications_token_create(
    tenant: String,
    id: String,
    #[server(default)] label: String,
    #[server(default)] expires_on: String,
) -> Result<CreatedTokenView, ManageError> {
    let input = TokenInput { label, expires_on };
    (backend()?.ui_applications_token_create)(tenant, id, input).await
}

/// Revoca il token `token_id` dell'applicazione `id`. `Applications:
/// Scrittura`.
#[server(prefix = "/api", endpoint = "ui_applications_token_revoke")]
pub async fn ui_applications_token_revoke(
    tenant: String,
    id: String,
    token_id: String,
) -> Result<(), ManageError> {
    (backend()?.ui_applications_token_revoke)(tenant, id, token_id).await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn token() -> TokenRow {
        TokenRow {
            id: "0123456789abcdef".to_string(),
            label: None,
            prefix: "yggt_acme_0123456789abcdef".to_string(),
            state: TokenState::Active,
            created_unix: 0,
            created_by: "u1".to_string(),
            expires_unix: None,
            last_used_unix: None,
            revoked_unix: None,
        }
    }

    #[test]
    fn debug_never_shows_the_token_value() {
        let created = CreatedTokenView {
            token: token(),
            value: "yggt_acme_0123456789abcdef_segretissimo".to_string(),
        };
        let debug = format!("{created:?}");
        assert!(!debug.contains("segretissimo"), "{debug}");
        assert!(debug.contains("<nascosto>"), "{debug}");
    }

    #[test]
    fn token_state_is_snake_case_on_the_wire() {
        assert_eq!(
            serde_json::to_string(&TokenState::Revoked).unwrap(),
            "\"revoked\""
        );
    }

    #[test]
    fn grants_field_reports_its_field() {
        assert_eq!(
            grants_of("Cdr:Tutto").unwrap_err().field.as_deref(),
            Some("grants")
        );
    }
}
