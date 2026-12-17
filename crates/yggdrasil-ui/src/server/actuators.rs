//! Tipi e server function degli attuatori (Fase 5, pezzo 2, spec §13-§14 e
//! §18): la pagina «Attuatori» (`/{t}/admin/actuators`, `Actuators:
//! Elenco`), la pagina di un attuatore con l'editor dei passi
//! (`/{t}/admin/actuators/{id}`) e le operazioni della TUI, che passano
//! dalle stesse funzioni di [`ActuatorsBackend`].
//!
//! Le regole (spec §8-§13) stanno tutte in `services::actuators` del
//! server: qui e nel backend solo la guardia di rotta, la conversione dei
//! campi e le viste. Nessuna server function esegue un passo (Ruling 27
//! della spec) né legge il valore di un segreto: i passi citano solo
//! l'identificatore della credenziale.

use super::call_apps::DestinationChoices;
use super::manage::ManageError;
use leptos::prelude::*;
use serde::{Deserialize, Serialize};

pub use yggdrasil_wire::actuators::{
    ActuatorDetail, ActuatorLimits, FlowRunDetail, HttpRunRow, RunStepRow, StepIssueRow, VarRow,
};

/// Una riga dell'elenco degli attuatori.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Hash)]
pub struct ActuatorRow {
    pub id: String,
    pub number: String,
    pub name: String,
    pub description: String,
    pub enabled: bool,
    /// Passi di primo livello.
    pub steps_count: u32,
    /// Esito dell'ultima esecuzione registrata.
    pub last_outcome: Option<String>,
}

/// Pagina dell'elenco.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActuatorsPage {
    pub items: Vec<ActuatorRow>,
    /// Cursore della pagina successiva (`after` di [`ui_actuators_list`]).
    pub next_after: Option<String>,
    /// Chi guarda ha `Actuators: Scrittura`.
    pub can_write: bool,
}

/// Una credenziale da scegliere in un passo `http`: mai il valore.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SecretChoice {
    pub id: String,
    pub name: String,
    /// `token`, `basic` o `database`.
    pub kind: String,
}

/// Dati della pagina di un attuatore: l'attuatore e tutto ciò che serve
/// all'editor, ogni elenco solo a chi vede il modulo relativo.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActuatorEditorView {
    pub detail: ActuatorDetail,
    /// Chi guarda ha `Actuators: Scrittura`.
    pub can_write: bool,
    /// Chi guarda ha `Vault: Scrittura`: solo così può salvare passi con una
    /// credenziale (Ruling P6).
    pub can_use_secrets: bool,
    /// Credenziali del portafoglio (`None` senza `Vault: Elenco`).
    pub secrets: Option<Vec<SecretChoice>>,
    /// Interni, audio, classi e attuatori da scegliere.
    pub choices: DestinationChoices,
}

/// Una riga del registro delle esecuzioni.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Hash)]
pub struct RunRow {
    pub id: String,
    /// Inizio (secondi Unix).
    pub started_at: i64,
    pub duration_ms: Option<i64>,
    /// `running`, `completed`, `failed`, …
    pub outcome: String,
    /// Mascherato, o `None`, senza `PersonalData: Lettura`.
    pub caller_number: Option<String>,
    pub dialed: Option<String>,
    /// La chiamata è uscita verso il ripiego di un instradamento dinamico
    /// (Fase 5, pezzo 3); sempre falso per gli attuatori.
    #[serde(default)]
    pub fallback: bool,
}

/// Pagina del registro.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunsPage {
    pub items: Vec<RunRow>,
    /// Cursore della pagina successiva (`after` di [`ui_actuator_runs`]).
    pub next_after: Option<String>,
    /// Chi guarda ha `PersonalData: Lettura`.
    pub personal_data: bool,
}

/// Un'esecuzione con i passi. Corpi e valori delle variabili solo con
/// `personal_data`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunDetailView {
    pub run: FlowRunDetail,
    pub personal_data: bool,
}

// ------------------------------------------------------------ backend ----

#[cfg(feature = "ssr")]
pub use backend::ActuatorsBackend;

#[cfg(feature = "ssr")]
mod backend {
    use super::*;
    use crate::server::manage::ManageFuture;

    /// Implementazione lato server, nel [`crate::server::ManageBackend`]:
    /// una funzione per server function, con lo stesso nome; il primo
    /// argomento è il tenant.
    #[derive(Debug, Clone, Copy)]
    pub struct ActuatorsBackend {
        /// Tenant e cursore (vuoto: la prima pagina).
        pub ui_actuators_list: fn(String, String) -> ManageFuture<ActuatorsPage>,
        /// Tenant e id.
        pub ui_actuator_get: fn(String, String) -> ManageFuture<ActuatorEditorView>,
        /// Tenant, numero, nome e descrizione: un solo passo, il riaggancio.
        pub ui_actuator_create: fn(String, String, String, String) -> ManageFuture<ActuatorRow>,
        /// Tenant, id e JSON della modifica parziale (`ActuatorPatchInput`).
        /// Righe vuote: salvato; altrimenti il 422 dei passi, riga per riga.
        pub ui_actuator_update: fn(String, String, String) -> ManageFuture<Vec<StepIssueRow>>,
        pub ui_actuator_delete: fn(String, String) -> ManageFuture<()>,
        /// Tenant, attuatore, cursore ed esito (vuoti: nessun filtro).
        pub ui_actuator_runs: fn(String, String, String, String) -> ManageFuture<RunsPage>,
        /// Tenant, attuatore ed esecuzione.
        pub ui_actuator_run: fn(String, String, String) -> ManageFuture<RunDetailView>,
    }
}

#[cfg(feature = "ssr")]
fn backend() -> Result<ActuatorsBackend, ManageError> {
    Ok(super::manage::manage_backend()?.actuators)
}

// --------------------------------------------------- server function ----

/// Attuatori del tenant, per numero. `Actuators: Elenco`.
#[server(prefix = "/api", endpoint = "ui_actuators_list")]
pub async fn ui_actuators_list(
    tenant: String,
    #[server(default)] after: String,
) -> Result<ActuatorsPage, ManageError> {
    (backend()?.ui_actuators_list)(tenant, after).await
}

/// Un attuatore con i dati dell'editor. `Actuators: Lettura`.
#[server(prefix = "/api", endpoint = "ui_actuator_get")]
pub async fn ui_actuator_get(
    tenant: String,
    id: String,
) -> Result<ActuatorEditorView, ManageError> {
    (backend()?.ui_actuator_get)(tenant, id).await
}

/// Crea un attuatore con il solo riaggancio. `Actuators: Scrittura`.
#[server(prefix = "/api", endpoint = "ui_actuator_create")]
pub async fn ui_actuator_create(
    tenant: String,
    number: String,
    name: String,
    #[server(default)] description: String,
) -> Result<ActuatorRow, ManageError> {
    (backend()?.ui_actuator_create)(tenant, number, name, description).await
}

/// Modifica parziale (JSON di `ActuatorPatchInput` in `payload`: la lista
/// dei passi intera, se cambia). Con passi non validi risponde le righe
/// (percorso e messaggio) e non salva. `Actuators: Scrittura`; con un
/// `auth` nei passi anche `Vault: Scrittura`.
#[server(prefix = "/api", endpoint = "ui_actuator_update")]
pub async fn ui_actuator_update(
    tenant: String,
    id: String,
    payload: String,
) -> Result<Vec<StepIssueRow>, ManageError> {
    (backend()?.ui_actuator_update)(tenant, id, payload).await
}

/// Cancella un attuatore non citato da altri. `Actuators: Scrittura`.
#[server(prefix = "/api", endpoint = "ui_actuator_delete")]
pub async fn ui_actuator_delete(tenant: String, id: String) -> Result<(), ManageError> {
    (backend()?.ui_actuator_delete)(tenant, id).await
}

/// Registro delle esecuzioni di un attuatore, dalla più recente, senza i
/// passi. Numeri mascherati senza `PersonalData: Lettura`. `Actuators:
/// Lettura`.
#[server(prefix = "/api", endpoint = "ui_actuator_runs")]
pub async fn ui_actuator_runs(
    tenant: String,
    id: String,
    #[server(default)] after: String,
    #[server(default)] outcome: String,
) -> Result<RunsPage, ManageError> {
    (backend()?.ui_actuator_runs)(tenant, id, after, outcome).await
}

/// Un'esecuzione con i passi. Corpi e valori delle variabili solo con
/// `PersonalData: Lettura`. `Actuators: Lettura`.
#[server(prefix = "/api", endpoint = "ui_actuator_run")]
pub async fn ui_actuator_run(
    tenant: String,
    id: String,
    run_id: String,
) -> Result<RunDetailView, ManageError> {
    (backend()?.ui_actuator_run)(tenant, id, run_id).await
}
