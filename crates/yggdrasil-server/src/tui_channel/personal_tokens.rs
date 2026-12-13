//! Token personali nel canale locale (Fase 4, pezzo 10, spec §20).
//!
//! Le stesse funzioni del pannello (`PersonalTokensBackend` nel
//! `MANAGE_BACKEND`), quindi la stessa guardia («mie» di ogni utente del
//! tenant, quelle dell'amministratore con `Users: Elenco`, `Lettura`,
//! `Scrittura`), gli stessi servizi e gli stessi testi d'errore. Le «mie»
//! ricavano il proprietario dalla sessione del canale, mai dall'operazione.
//! Il valore di un token esce solo nella risposta di `MyTokenCreate`; nel
//! log solo il nome dell'operazione.

use crate::ui_manage::MANAGE_BACKEND;
use serde::Serialize;
use serde_json::Value;
use yggdrasil_tui::{ManageError, Op};
use yggdrasil_ui::server::SERVICE_UNAVAILABLE;

fn json<T: Serialize>(result: Result<T, ManageError>) -> Result<Value, ManageError> {
    result.and_then(|value| {
        serde_json::to_value(value).map_err(|_| {
            tracing::error!("risposta dei token personali non serializzabile");
            ManageError::general(SERVICE_UNAVAILABLE)
        })
    })
}

/// `t`: il tenant della sessione.
pub(super) async fn run(op: Op, t: String) -> Result<Value, ManageError> {
    let b = MANAGE_BACKEND.personal_tokens;
    match op {
        Op::MyTokensList { after } => json((b.ui_my_tokens)(t, after).await),
        Op::MyTokenGet { id } => json((b.ui_my_token_get)(t, id).await),
        Op::MyTokenCreate { input } => json((b.ui_my_token_create)(t, input).await),
        Op::MyTokenRevoke { id } => json((b.ui_my_token_revoke)(t, id).await),
        Op::PersonalTokensList {
            user_id,
            status,
            after,
        } => json((b.ui_personal_tokens)(t, user_id, status, after).await),
        Op::PersonalTokenGet { id } => json((b.ui_personal_token_get)(t, id).await),
        Op::PersonalTokenRevoke { id } => json((b.ui_personal_token_revoke)(t, id).await),
        _ => Err(ManageError::general(SERVICE_UNAVAILABLE)),
    }
}
