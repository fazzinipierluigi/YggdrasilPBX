//! Portafoglio credenziali nel canale locale (Fase 5, pezzo 1, spec §15).
//!
//! Le stesse funzioni del pannello (`VaultBackend` nel `MANAGE_BACKEND`),
//! quindi la stessa guardia (`Vault: Elenco`, `Lettura`, `Scrittura`), lo
//! stesso servizio e gli stessi testi d'errore. Il valore di un segreto
//! entra solo in `VaultSecretCreate` e `VaultSecretSetValue` e non esce
//! mai: nessuna risposta lo porta e nel log c'è solo il nome
//! dell'operazione. Nessuna operazione chiama `resolve`.

use crate::ui_manage::MANAGE_BACKEND;
use serde::Serialize;
use serde_json::Value;
use yggdrasil_tui::{ManageError, Op};
use yggdrasil_ui::server::SERVICE_UNAVAILABLE;

fn json<T: Serialize>(result: Result<T, ManageError>) -> Result<Value, ManageError> {
    super::json(result?, "risposta del portafoglio credenziali")
}

/// `t`: il tenant della sessione.
pub(super) async fn run(op: Op, t: String) -> Result<Value, ManageError> {
    let b = MANAGE_BACKEND.vault;
    match op {
        Op::VaultSecretsList { after } => json((b.ui_vault_list)(t, after).await),
        Op::VaultSecretGet { id } => json((b.ui_vault_get)(t, id).await),
        Op::VaultSecretCreate { input } => json((b.ui_vault_create)(t, input).await),
        Op::VaultSecretUpdate { id, input } => json((b.ui_vault_update)(t, id, input).await),
        Op::VaultSecretSetValue { id, value } => json((b.ui_vault_set_value)(t, id, value.0).await),
        Op::VaultSecretDelete { id } => json((b.ui_vault_delete)(t, id).await),
        _ => Err(ManageError::general(SERVICE_UNAVAILABLE)),
    }
}
