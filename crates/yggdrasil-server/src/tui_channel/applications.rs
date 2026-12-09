//! Applicazioni del tenant e loro token nel canale locale (Fase 4, pezzo 2).
//!
//! Le stesse funzioni del pannello (`ApplicationsBackend` nel
//! `MANAGE_BACKEND`), quindi la stessa guardia (`Applications: Elenco`,
//! `Lettura`, `Scrittura`), gli stessi servizi e gli stessi testi d'errore.
//! Il valore di un token esce solo nella risposta di
//! `ApplicationTokenCreate`; nel log solo il nome dell'operazione.

use crate::ui_manage::MANAGE_BACKEND;
use serde::Serialize;
use serde_json::Value;
use yggdrasil_tui::{ManageError, Op};
use yggdrasil_ui::server::SERVICE_UNAVAILABLE;

fn json<T: Serialize>(result: Result<T, ManageError>) -> Result<Value, ManageError> {
    result.and_then(|value| {
        serde_json::to_value(value).map_err(|_| {
            tracing::error!("risposta delle applicazioni non serializzabile");
            ManageError::general(SERVICE_UNAVAILABLE)
        })
    })
}

/// `t`: il tenant della sessione.
pub(super) async fn run(op: Op, t: String) -> Result<Value, ManageError> {
    let b = MANAGE_BACKEND.applications;
    match op {
        Op::ApplicationsList { q, after } => json((b.ui_applications_list)(t, q, after).await),
        Op::ApplicationGet { id } => json((b.ui_applications_get)(t, id).await),
        Op::ApplicationCreate { input } => json((b.ui_applications_create)(t, input).await),
        Op::ApplicationUpdate { id, input } => json((b.ui_applications_update)(t, id, input).await),
        Op::ApplicationDelete { id } => json((b.ui_applications_delete)(t, id).await),
        Op::ApplicationTokenCreate { id, input } => {
            json((b.ui_applications_token_create)(t, id, input).await)
        }
        Op::ApplicationTokenRevoke { id, token_id } => {
            json((b.ui_applications_token_revoke)(t, id, token_id).await)
        }
        _ => Err(ManageError::general(SERVICE_UNAVAILABLE)),
    }
}
