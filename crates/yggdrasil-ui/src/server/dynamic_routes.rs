//! Tipi e server function degli instradamenti dinamici (Fase 5, pezzo 3,
//! spec §17): la pagina «Instradamenti dinamici»
//! (`/{t}/admin/dynamic-routes`, `DynamicRoutes: Elenco`), la pagina di un
//! instradamento con l'editor dei passi comune
//! (`/{t}/admin/dynamic-routes/{id}`, anche dal nome) e le operazioni della
//! TUI, che passano dalle stesse funzioni di [`DynamicRoutesBackend`].
//!
//! Le regole (spec §8-§16) stanno tutte in `services::dynamic_routes` del
//! server: qui e nel backend solo la guardia di rotta, la conversione dei
//! campi e le viste. Nessuna server function esegue un passo né legge il
//! valore di un segreto: i passi citano solo l'identificatore della
//! credenziale. Il registro usa i tipi degli attuatori ([`RunsPage`],
//! [`RunDetailView`]), comuni ai due tipi di flusso.

use super::actuators::{RunDetailView, RunsPage, SecretChoice, StepIssueRow};
use super::call_apps::DestinationChoices;
use super::manage::ManageError;
use leptos::prelude::*;
use serde::{Deserialize, Serialize};

pub use yggdrasil_wire::dynamic_routes::{
    DynamicRouteDetail, DynamicRouteInput, DynamicRoutePatchInput,
};

/// Una riga dell'elenco degli instradamenti.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DynamicRouteRow {
    pub id: String,
    pub name: String,
    pub description: String,
    pub enabled: bool,
    /// La destinazione di ripiego.
    pub fallback: yggdrasil_wire::destination::Destination,
    /// Passi di primo livello.
    pub steps_count: u32,
    /// Esito dell'ultima esecuzione registrata.
    pub last_outcome: Option<String>,
}

/// Per le righe della griglia: la destinazione del wire non è `Hash`, si
/// usano i campi che la identificano (righe uguali, hash uguali).
impl std::hash::Hash for DynamicRouteRow {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.id.hash(state);
        self.name.hash(state);
        self.description.hash(state);
        self.enabled.hash(state);
        self.fallback.kind.as_storage_str().hash(state);
        self.fallback.number.hash(state);
        self.steps_count.hash(state);
        self.last_outcome.hash(state);
    }
}

/// Pagina dell'elenco.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DynamicRoutesPage {
    pub items: Vec<DynamicRouteRow>,
    /// Cursore della pagina successiva (`after` di
    /// [`ui_dynamic_routes_list`]).
    pub next_after: Option<String>,
    /// Chi guarda ha `DynamicRoutes: Scrittura`.
    pub can_write: bool,
    /// Le scelte del selettore della destinazione di ripiego per «Nuovo
    /// instradamento»: solo a chi scrive.
    pub choices: Option<DestinationChoices>,
}

/// Dati della pagina di un instradamento: l'instradamento e tutto ciò che
/// serve all'editor, ogni elenco solo a chi vede il modulo relativo.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DynamicRouteEditorView {
    pub detail: DynamicRouteDetail,
    /// Chi guarda ha `DynamicRoutes: Scrittura`.
    pub can_write: bool,
    /// Chi guarda ha `Vault: Scrittura`: solo così può salvare passi con una
    /// credenziale.
    pub can_use_secrets: bool,
    /// Credenziali del portafoglio (`None` senza `Vault: Elenco`).
    pub secrets: Option<Vec<SecretChoice>>,
    /// Interni, audio, classi, attuatori e instradamenti da scegliere.
    pub choices: DestinationChoices,
}

// ------------------------------------------------------------ backend ----

#[cfg(feature = "ssr")]
pub use backend::DynamicRoutesBackend;

#[cfg(feature = "ssr")]
mod backend {
    use super::*;
    use crate::server::manage::ManageFuture;

    /// Implementazione lato server, nel [`crate::server::ManageBackend`]:
    /// una funzione per server function, con lo stesso nome; il primo
    /// argomento è il tenant.
    #[derive(Debug, Clone, Copy)]
    pub struct DynamicRoutesBackend {
        /// Tenant e cursore (vuoto: la prima pagina).
        pub ui_dynamic_routes_list: fn(String, String) -> ManageFuture<DynamicRoutesPage>,
        /// Tenant e id (o nome).
        pub ui_dynamic_route_get: fn(String, String) -> ManageFuture<DynamicRouteEditorView>,
        /// Tenant e JSON della creazione (`DynamicRouteInput`).
        pub ui_dynamic_route_create: fn(String, String) -> ManageFuture<DynamicRouteRow>,
        /// Tenant, id e JSON della modifica parziale
        /// (`DynamicRoutePatchInput`). Righe vuote: salvato; altrimenti il
        /// 422 dei passi, riga per riga.
        pub ui_dynamic_route_update: fn(String, String, String) -> ManageFuture<Vec<StepIssueRow>>,
        pub ui_dynamic_route_delete: fn(String, String) -> ManageFuture<()>,
        /// Tenant, instradamento, cursore ed esito (vuoti: nessun filtro).
        pub ui_dynamic_route_runs: fn(String, String, String, String) -> ManageFuture<RunsPage>,
        /// Tenant, instradamento ed esecuzione.
        pub ui_dynamic_route_run: fn(String, String, String) -> ManageFuture<RunDetailView>,
    }
}

#[cfg(feature = "ssr")]
fn backend() -> Result<DynamicRoutesBackend, ManageError> {
    Ok(super::manage::manage_backend()?.dynamic_routes)
}

// --------------------------------------------------- server function ----

/// Instradamenti del tenant, per nome. `DynamicRoutes: Elenco`.
#[server(prefix = "/api", endpoint = "ui_dynamic_routes_list")]
pub async fn ui_dynamic_routes_list(
    tenant: String,
    #[server(default)] after: String,
) -> Result<DynamicRoutesPage, ManageError> {
    (backend()?.ui_dynamic_routes_list)(tenant, after).await
}

/// Un instradamento (dall'id o dal nome) con i dati dell'editor.
/// `DynamicRoutes: Lettura`.
#[server(prefix = "/api", endpoint = "ui_dynamic_route_get")]
pub async fn ui_dynamic_route_get(
    tenant: String,
    id: String,
) -> Result<DynamicRouteEditorView, ManageError> {
    (backend()?.ui_dynamic_route_get)(tenant, id).await
}

/// Crea un instradamento (JSON di `DynamicRouteInput` in `payload`).
/// `DynamicRoutes: Scrittura`; con un `auth` nei passi anche `Vault:
/// Scrittura`.
#[server(prefix = "/api", endpoint = "ui_dynamic_route_create")]
pub async fn ui_dynamic_route_create(
    tenant: String,
    payload: String,
) -> Result<DynamicRouteRow, ManageError> {
    (backend()?.ui_dynamic_route_create)(tenant, payload).await
}

/// Modifica parziale (JSON di `DynamicRoutePatchInput` in `payload`: la
/// lista dei passi intera, se cambia; il nome non si cambia). Con passi non
/// validi risponde le righe (percorso e messaggio) e non salva.
/// `DynamicRoutes: Scrittura`; con un `auth` nei passi anche `Vault:
/// Scrittura`.
#[server(prefix = "/api", endpoint = "ui_dynamic_route_update")]
pub async fn ui_dynamic_route_update(
    tenant: String,
    id: String,
    payload: String,
) -> Result<Vec<StepIssueRow>, ManageError> {
    (backend()?.ui_dynamic_route_update)(tenant, id, payload).await
}

/// Cancella un instradamento non citato da altri. `DynamicRoutes:
/// Scrittura`.
#[server(prefix = "/api", endpoint = "ui_dynamic_route_delete")]
pub async fn ui_dynamic_route_delete(tenant: String, id: String) -> Result<(), ManageError> {
    (backend()?.ui_dynamic_route_delete)(tenant, id).await
}

/// Registro delle esecuzioni di un instradamento, dalla più recente, senza
/// i passi. Numeri mascherati senza `PersonalData: Lettura`.
/// `DynamicRoutes: Lettura`.
#[server(prefix = "/api", endpoint = "ui_dynamic_route_runs")]
pub async fn ui_dynamic_route_runs(
    tenant: String,
    id: String,
    #[server(default)] after: String,
    #[server(default)] outcome: String,
) -> Result<RunsPage, ManageError> {
    (backend()?.ui_dynamic_route_runs)(tenant, id, after, outcome).await
}

/// Un'esecuzione con i passi e la destinazione finale. URL, corpi e valori
/// delle variabili solo con `PersonalData: Lettura`. `DynamicRoutes:
/// Lettura`.
#[server(prefix = "/api", endpoint = "ui_dynamic_route_run")]
pub async fn ui_dynamic_route_run(
    tenant: String,
    id: String,
    run_id: String,
) -> Result<RunDetailView, ManageError> {
    (backend()?.ui_dynamic_route_run)(tenant, id, run_id).await
}
