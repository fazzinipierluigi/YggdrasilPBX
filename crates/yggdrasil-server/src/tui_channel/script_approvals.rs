//! Approvazioni degli script sul canale locale (Fase 5, pezzo 4b, spec degli
//! script §16.3, piano P10 e P19).
//!
//! Le stesse funzioni della pagina del pannello (`PlatformScriptsBackend` nel
//! `MANAGE_BACKEND`, in `ui_platform_scripts`): sessione di piattaforma,
//! regole del servizio, audit di piattaforma e messaggi d'errore sono quelli
//! del pannello; il canale rifiuta già a monte le operazioni di una sessione
//! del tenant. Qui si traducono solo le forme delle `Op`. Nessuna operazione
//! esegue un programma. Nel log solo il nome dell'operazione: mai il codice
//! dello script, le note o i percorsi.

use crate::ui_manage::MANAGE_BACKEND;
use serde::Serialize;
use serde_json::Value;
use yggdrasil_tui::{ManageError, Op};
use yggdrasil_ui::server::SERVICE_UNAVAILABLE;

fn json<T: Serialize>(result: Result<T, ManageError>) -> Result<Value, ManageError> {
    super::json(result?, "risposta delle approvazioni degli script")
}

pub(super) async fn run(op: Op) -> Result<Value, ManageError> {
    let b = MANAGE_BACKEND.platform_scripts;
    match op {
        Op::PlatformScriptApprovals { tab, after } => {
            json((b.platform_script_approvals)(tab, after).await)
        }
        Op::PlatformScriptApproval { id } => json((b.platform_script_approval)(id).await),
        Op::PlatformScriptApprove { id, note } => json((b.platform_script_approve)(id, note).await),
        Op::PlatformScriptRefuse { id, note } => json((b.platform_script_refuse)(id, note).await),
        Op::PlatformScriptRevoke { id, note } => json((b.platform_script_revoke)(id, note).await),
        _ => Err(ManageError::general(SERVICE_UNAVAILABLE)),
    }
}
