//! Tipi e server function della pagina della piattaforma «Approvazioni
//! degli script» (`/platform/admin/script-approvals`, Fase 5, pezzo 4b,
//! spec degli script §16.3, piano P10, P19): le richieste dei tenant a
//! lanciare un programma, il dettaglio con il codice completo e i controlli
//! sul file, e le tre decisioni (approva, rifiuta, revoca) con la nota.
//!
//! Le regole stanno tutte in `services::script_approvals` del server: qui
//! e nel backend solo la guardia di sessione della piattaforma, la
//! conversione dei campi e le viste. Il codice dello script e i percorsi
//! dei programmi viaggiano solo verso la piattaforma; nessuna server
//! function esegue un programma.

use super::manage::ManageError;
use leptos::prelude::*;
use serde::{Deserialize, Serialize};
use yggdrasil_wire::scripts::ApprovalStatus;

pub use yggdrasil_wire::scripts::{
    ApprovalDecision, ExecApprovalDetail, ExecApprovalView, FileCheck, FileCheckName, ProgramNow,
};

/// Una riga dell'elenco: la richiesta senza il codice dello script.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ApprovalRow {
    pub id: String,
    pub tenant: String,
    pub script_name: String,
    pub exec_name: String,
    pub path: String,
    /// Gli argomenti in una riga (testi fissi e regole).
    pub args: String,
    pub reason: String,
    /// Data della richiesta, in secondi Unix.
    pub requested_unix: i64,
    pub status: ApprovalStatus,
}

/// Una pagina di una scheda dell'elenco.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApprovalsPage {
    pub items: Vec<ApprovalRow>,
    /// Cursore della pagina successiva (`after`), se la scheda ne ha una.
    pub next_after: Option<String>,
    /// Quante richieste attendono la piattaforma, qualunque sia la scheda.
    pub pending: u64,
}

#[cfg(feature = "ssr")]
pub use backend::PlatformScriptsBackend;

#[cfg(feature = "ssr")]
mod backend {
    use super::*;
    use crate::server::manage::ManageFuture;

    /// Implementazione lato server, nel [`crate::server::ManageBackend`]:
    /// una funzione per server function, con lo stesso nome. Ogni funzione
    /// controlla la sessione della piattaforma.
    #[derive(Debug, Clone, Copy)]
    pub struct PlatformScriptsBackend {
        /// Scheda (`pending`, `approved`, `refused`) e cursore (vuoto: la
        /// prima pagina).
        pub platform_script_approvals: fn(String, String) -> ManageFuture<ApprovalsPage>,
        pub platform_script_approval: fn(String) -> ManageFuture<ExecApprovalDetail>,
        /// Identificatore e nota (facoltativa).
        pub platform_script_approve: fn(String, String) -> ManageFuture<()>,
        /// Identificatore e nota (obbligatoria).
        pub platform_script_refuse: fn(String, String) -> ManageFuture<()>,
        /// Identificatore e nota (facoltativa).
        pub platform_script_revoke: fn(String, String) -> ManageFuture<()>,
    }
}

#[cfg(feature = "ssr")]
fn backend() -> Result<PlatformScriptsBackend, ManageError> {
    Ok(super::manage::manage_backend()?.platform_scripts)
}

// --------------------------------------------------- server function ----

/// Le richieste di una scheda: `pending`, `approved`, `refused` (con le
/// revocate), con il numero di quelle in attesa. Sessione di piattaforma.
#[server(prefix = "/api", endpoint = "platform_script_approvals")]
pub async fn platform_script_approvals(
    tab: String,
    #[server(default)] after: String,
) -> Result<ApprovalsPage, ManageError> {
    (backend()?.platform_script_approvals)(tab, after).await
}

/// Una richiesta con il codice completo dello script (solo se è ancora
/// quello della richiesta), i controlli sul file e le impronte. Sessione di
/// piattaforma.
#[server(prefix = "/api", endpoint = "platform_script_approval")]
pub async fn platform_script_approval(id: String) -> Result<ExecApprovalDetail, ManageError> {
    (backend()?.platform_script_approval)(id).await
}

/// Approva una richiesta in attesa (nota facoltativa). Sessione di
/// piattaforma.
#[server(prefix = "/api", endpoint = "platform_script_approve")]
pub async fn platform_script_approve(id: String, note: String) -> Result<(), ManageError> {
    (backend()?.platform_script_approve)(id, note).await
}

/// Rifiuta una richiesta in attesa (nota obbligatoria). Sessione di
/// piattaforma.
#[server(prefix = "/api", endpoint = "platform_script_refuse")]
pub async fn platform_script_refuse(id: String, note: String) -> Result<(), ManageError> {
    (backend()?.platform_script_refuse)(id, note).await
}

/// Revoca un'approvazione concessa (nota facoltativa). Sessione di
/// piattaforma.
#[server(prefix = "/api", endpoint = "platform_script_revoke")]
pub async fn platform_script_revoke(id: String, note: String) -> Result<(), ManageError> {
    (backend()?.platform_script_revoke)(id, note).await
}
