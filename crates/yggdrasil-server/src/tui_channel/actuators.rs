//! Attuatori nel canale locale (Fase 5, pezzo 2, spec §19).
//!
//! Le stesse funzioni del pannello (`ActuatorsBackend` nel
//! `MANAGE_BACKEND`), quindi la stessa guardia (`Actuators: Elenco`,
//! `Lettura`, `Scrittura`, `Vault: Elenco` per l'elenco delle credenziali e
//! `Vault: Scrittura` per salvare passi con una credenziale), lo stesso
//! servizio e gli stessi testi d'errore. Nessuna
//! operazione esegue un passo (Ruling 27 della spec) e nessuna porta il
//! valore di un segreto: i passi citano solo l'identificatore. Nel log solo
//! il nome dell'operazione.

use crate::ui_manage::MANAGE_BACKEND;
use serde::Serialize;
use serde_json::Value;
use yggdrasil_tui::{ManageError, Op};
use yggdrasil_ui::server::SERVICE_UNAVAILABLE;

fn json<T: Serialize>(result: Result<T, ManageError>) -> Result<Value, ManageError> {
    super::json(result?, "risposta degli attuatori")
}

/// `t`: il tenant della sessione.
pub(super) async fn run(op: Op, t: String) -> Result<Value, ManageError> {
    let b = MANAGE_BACKEND.actuators;
    match op {
        Op::ActuatorsList { after } => json((b.ui_actuators_list)(t, after).await),
        Op::ActuatorGet { id } => json((b.ui_actuator_get)(t, id).await),
        Op::ActuatorCreate {
            number,
            name,
            description,
        } => json((b.ui_actuator_create)(t, number, name, description).await),
        Op::ActuatorUpdate { id, patch } => {
            // Stessa forma della v1: il campo assente resta com'è.
            let payload = serde_json::to_string(&patch)
                .map_err(|_| ManageError::general(SERVICE_UNAVAILABLE))?;
            json((b.ui_actuator_update)(t, id, payload).await)
        }
        Op::ActuatorDelete { id } => json((b.ui_actuator_delete)(t, id).await),
        Op::ActuatorRunsList { id, after, outcome } => {
            json((b.ui_actuator_runs)(t, id, after, outcome).await)
        }
        Op::ActuatorRunGet { id, run_id } => json((b.ui_actuator_run)(t, id, run_id).await),
        _ => Err(ManageError::general(SERVICE_UNAVAILABLE)),
    }
}
