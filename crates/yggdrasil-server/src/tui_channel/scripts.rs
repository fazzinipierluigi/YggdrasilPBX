//! Script nel canale locale (Fase 5, pezzo 4a, spec degli script §24).
//!
//! Le stesse funzioni del pannello (`ScriptsBackend` nel `MANAGE_BACKEND`),
//! quindi la stessa guardia (`Scripts: Elenco`, `Lettura`, `Scrittura`,
//! `Vault: Elenco` per elencare le credenziali, `Vault: Scrittura` per
//! cambiarle, cambiare i permessi di database o gli host che citano), lo
//! stesso servizio e gli stessi testi d'errore. `databases` (pezzo 6) viaggia
//! dentro `ScriptInput`/`ScriptPatchInput`, con `serde(default)`: una TUI
//! che non lo manda crea uno script senza database e, in modifica, li lascia
//! com'erano. Errori di sintassi e righe dei permessi tornano
//! come dati (`ScriptSaved`, `ScriptCheck`). Nessuna operazione esegue uno
//! script (la verifica compila soltanto) e nessuna porta il valore di un
//! segreto. Nel log solo il nome dell'operazione: mai il codice.

use crate::ui_manage::MANAGE_BACKEND;
use serde::Serialize;
use serde_json::Value;
use yggdrasil_tui::{ManageError, Op};
use yggdrasil_ui::server::SERVICE_UNAVAILABLE;

fn json<T: Serialize>(result: Result<T, ManageError>) -> Result<Value, ManageError> {
    super::json(result?, "risposta degli script")
}

/// Il JSON di una creazione o di una modifica, come lo manda il pannello.
fn payload<T: Serialize>(value: &T) -> Result<String, ManageError> {
    serde_json::to_string(value).map_err(|_| ManageError::general(SERVICE_UNAVAILABLE))
}

/// `t`: il tenant della sessione.
pub(super) async fn run(op: Op, t: String) -> Result<Value, ManageError> {
    let b = MANAGE_BACKEND.scripts;
    match op {
        Op::ScriptsList { after } => json((b.ui_scripts_list)(t, after).await),
        Op::ScriptGet { id } => json((b.ui_script_get)(t, id).await),
        Op::ScriptCreate { input } => json((b.ui_script_create)(t, payload(&input)?).await),
        Op::ScriptUpdate { id, patch } => {
            // Stessa forma della v1: il campo assente resta com'è.
            json((b.ui_script_update)(t, id, payload(&patch)?).await)
        }
        Op::ScriptDelete { id } => json((b.ui_script_delete)(t, id).await),
        Op::ScriptCheck { code, language } => json(
            (b.ui_script_check)(
                t,
                code,
                Some(yggdrasil_ui::scripts::language_code(language).to_string()),
            )
            .await,
        ),
        // Lo stato dell'isolamento delle scelte del passo, con la stessa
        // guardia (`Scripts: Elenco`) di `GET /api/v1/scripts/sandbox`.
        Op::ScriptSandbox => json(
            (b.ui_script_choices)(t)
                .await
                .map(|choices| choices.sandbox),
        ),
        _ => Err(ManageError::general(SERVICE_UNAVAILABLE)),
    }
}
