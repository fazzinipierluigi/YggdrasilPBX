//! Tipi e server function degli script (Fase 5, pezzo 4a, spec degli
//! script §23): la pagina «Script» (`/{t}/admin/scripts`, `Scripts:
//! Elenco`), la pagina di uno script (`/{t}/admin/scripts/{id}`, anche
//! `new`), le scelte del passo `script` dell'editor comune e le operazioni
//! della TUI, che passano dalle stesse funzioni di [`ScriptsBackend`].
//!
//! Le regole (spec §13) stanno tutte in `services::scripts` del server: qui
//! e nel backend solo la guardia di rotta, la conversione dei campi e le
//! viste. Nessuna server function esegue uno script (la verifica compila
//! soltanto) né legge il valore di un segreto: un permesso di credenziale
//! porta solo l'identificatore.

use super::actuators::{SecretChoice, StepIssueRow};
use super::manage::ManageError;
use leptos::prelude::*;
use serde::{Deserialize, Serialize};

pub use yggdrasil_wire::scripts::{
    ArgRule, CredentialGrant, CredentialMode, DatabaseGrant, ExecGrant, ExecGrantView, GrantStatus,
    Language, NetworkGrant, SandboxView, Scheme, ScriptDetail, ScriptInput, ScriptPatchInput,
};

/// Una riga dell'elenco degli script (senza codice).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ScriptRow {
    pub id: String,
    pub name: String,
    pub description: String,
    pub language: Language,
    pub revision: u32,
    pub network_count: u32,
    pub credential_count: u32,
    pub exec_count: u32,
    /// Permessi di database (pezzo 6).
    #[serde(default)]
    pub database_count: u32,
    /// Attuatori e instradamenti che lo usano.
    pub used_by_count: u32,
}

/// Pagina dell'elenco.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScriptsPage {
    pub items: Vec<ScriptRow>,
    /// Cursore della pagina successiva (`after` di [`ui_scripts_list`]).
    pub next_after: Option<String>,
    /// Chi guarda ha `Scripts: Scrittura`.
    pub can_write: bool,
    /// Stato dell'isolamento (esito dell'ultima sonda) e limiti.
    pub sandbox: SandboxView,
}

/// Dati della pagina di uno script: lo script (`None` per `new`) e tutto
/// ciò che serve all'editor.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScriptEditorView {
    pub detail: Option<ScriptDetail>,
    /// Chi guarda ha `Scripts: Scrittura`.
    pub can_write: bool,
    /// Chi guarda ha `Vault: Scrittura`: solo così cambia le credenziali, i
    /// database e gli host che citano.
    pub can_use_secrets: bool,
    /// Credenziali del portafoglio (`None` senza `Vault: Elenco`).
    pub secrets: Option<Vec<SecretChoice>>,
    pub sandbox: SandboxView,
}

/// Esito di un salvataggio: `id` se salvato; altrimenti le righe dei
/// permessi o l'errore del codice (sintassi, «riga R, colonna C: errore di
/// sintassi.»), come dati da mostrare accanto ai campi.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScriptSaved {
    pub id: Option<String>,
    pub rows: Vec<StepIssueRow>,
    pub code_error: Option<String>,
}

/// Esito della verifica di un codice non salvato.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScriptCheck {
    pub ok: bool,
    /// L'errore, testo nostro senza quello di QuickJS.
    pub message: Option<String>,
}

/// Uno script da scegliere nel passo `script`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScriptChoice {
    pub id: String,
    pub name: String,
}

/// Scelte del passo `script` dell'editor comune: gli script del tenant e
/// lo stato dell'isolamento.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScriptChoices {
    pub scripts: Vec<ScriptChoice>,
    pub sandbox: SandboxView,
}

// ------------------------------------------------------------ backend ----

#[cfg(feature = "ssr")]
pub use backend::ScriptsBackend;

#[cfg(feature = "ssr")]
mod backend {
    use super::*;
    use crate::server::manage::ManageFuture;

    /// Implementazione lato server, nel [`crate::server::ManageBackend`]:
    /// una funzione per server function, con lo stesso nome; il primo
    /// argomento è il tenant.
    #[derive(Debug, Clone, Copy)]
    pub struct ScriptsBackend {
        /// Tenant e cursore (vuoto: la prima pagina).
        pub ui_scripts_list: fn(String, String) -> ManageFuture<ScriptsPage>,
        pub ui_script_choices: fn(String) -> ManageFuture<ScriptChoices>,
        /// Tenant e id (`new`: nessuno script).
        pub ui_script_get: fn(String, String) -> ManageFuture<ScriptEditorView>,
        /// Tenant e JSON della creazione (`ScriptInput`).
        pub ui_script_create: fn(String, String) -> ManageFuture<ScriptSaved>,
        /// Tenant, id e JSON della modifica parziale (`ScriptPatchInput`).
        pub ui_script_update: fn(String, String, String) -> ManageFuture<ScriptSaved>,
        pub ui_script_delete: fn(String, String) -> ManageFuture<()>,
        /// Tenant, codice e linguaggio (`javascript`, `python`; vuoto:
        /// `javascript`).
        pub ui_script_check: fn(String, String, Option<String>) -> ManageFuture<ScriptCheck>,
    }
}

#[cfg(feature = "ssr")]
fn backend() -> Result<ScriptsBackend, ManageError> {
    Ok(super::manage::manage_backend()?.scripts)
}

// --------------------------------------------------- server function ----

/// Script del tenant, per nome, senza codice, con lo stato
/// dell'isolamento. `Scripts: Elenco`.
#[server(prefix = "/api", endpoint = "ui_scripts_list")]
pub async fn ui_scripts_list(
    tenant: String,
    #[server(default)] after: String,
) -> Result<ScriptsPage, ManageError> {
    (backend()?.ui_scripts_list)(tenant, after).await
}

/// Gli script da scegliere nel passo `script` e lo stato dell'isolamento.
/// `Scripts: Elenco`.
#[server(prefix = "/api", endpoint = "ui_script_choices")]
pub async fn ui_script_choices(tenant: String) -> Result<ScriptChoices, ManageError> {
    (backend()?.ui_script_choices)(tenant).await
}

/// Uno script con il codice e i dati dell'editor (`new`: nessuno script).
/// `Scripts: Lettura`.
#[server(prefix = "/api", endpoint = "ui_script_get")]
pub async fn ui_script_get(tenant: String, id: String) -> Result<ScriptEditorView, ManageError> {
    (backend()?.ui_script_get)(tenant, id).await
}

/// Crea uno script (JSON di `ScriptInput` in `payload`). `Scripts:
/// Scrittura`; con credenziali anche `Vault: Scrittura`.
#[server(prefix = "/api", endpoint = "ui_script_create")]
pub async fn ui_script_create(tenant: String, payload: String) -> Result<ScriptSaved, ManageError> {
    (backend()?.ui_script_create)(tenant, payload).await
}

/// Modifica parziale (JSON di `ScriptPatchInput` in `payload`, liste
/// intere). `Scripts: Scrittura`; per le credenziali e gli host che citano
/// anche `Vault: Scrittura`.
#[server(prefix = "/api", endpoint = "ui_script_update")]
pub async fn ui_script_update(
    tenant: String,
    id: String,
    payload: String,
) -> Result<ScriptSaved, ManageError> {
    (backend()?.ui_script_update)(tenant, id, payload).await
}

/// Cancella uno script che nessun passo usa. `Scripts: Scrittura`.
#[server(prefix = "/api", endpoint = "ui_script_delete")]
pub async fn ui_script_delete(tenant: String, id: String) -> Result<(), ManageError> {
    (backend()?.ui_script_delete)(tenant, id).await
}

/// Verifica la sintassi di un codice non salvato: compila senza eseguire.
/// `Scripts: Scrittura`. `language` assente vale JavaScript.
#[server(prefix = "/api", endpoint = "ui_script_check")]
pub async fn ui_script_check(
    tenant: String,
    code: String,
    language: Option<String>,
) -> Result<ScriptCheck, ManageError> {
    (backend()?.ui_script_check)(tenant, code, language).await
}
