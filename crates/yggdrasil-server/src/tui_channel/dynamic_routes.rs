//! Instradamenti dinamici nel canale locale (Fase 5, pezzo 3, spec §18).
//!
//! Le stesse funzioni del pannello (`DynamicRoutesBackend` nel
//! `MANAGE_BACKEND`), quindi la stessa guardia (`DynamicRoutes: Elenco`,
//! `Lettura`, `Scrittura`, `Vault: Elenco` per l'elenco delle credenziali,
//! `Vault: Scrittura` per salvare passi con una credenziale,
//! `PersonalData: Lettura` per numeri, URL e corpi del registro), lo stesso
//! servizio e gli stessi testi d'errore. Nessuna operazione esegue un passo
//! e nessuna porta il valore di un segreto: i passi citano solo
//! l'identificatore. Nel log solo il nome dell'operazione.

use crate::ui_manage::MANAGE_BACKEND;
use serde::Serialize;
use serde_json::Value;
use yggdrasil_tui::{ManageError, Op};
use yggdrasil_ui::server::SERVICE_UNAVAILABLE;

fn json<T: Serialize>(result: Result<T, ManageError>) -> Result<Value, ManageError> {
    super::json(result?, "risposta degli instradamenti dinamici")
}

/// Il JSON di una creazione o di una modifica, come lo manda il pannello.
fn payload<T: Serialize>(value: &T) -> Result<String, ManageError> {
    serde_json::to_string(value).map_err(|_| ManageError::general(SERVICE_UNAVAILABLE))
}

/// `t`: il tenant della sessione.
pub(super) async fn run(op: Op, t: String) -> Result<Value, ManageError> {
    let b = MANAGE_BACKEND.dynamic_routes;
    match op {
        Op::DynamicRoutesList { after } => json((b.ui_dynamic_routes_list)(t, after).await),
        Op::DynamicRouteGet { id } => json((b.ui_dynamic_route_get)(t, id).await),
        Op::DynamicRouteCreate { input } => {
            json((b.ui_dynamic_route_create)(t, payload(&input)?).await)
        }
        Op::DynamicRouteUpdate { id, patch } => {
            // Stessa forma della v1: il campo assente resta com'è.
            json((b.ui_dynamic_route_update)(t, id, payload(&patch)?).await)
        }
        Op::DynamicRouteDelete { id } => json((b.ui_dynamic_route_delete)(t, id).await),
        Op::DynamicRouteRunsList { id, after, outcome } => {
            json((b.ui_dynamic_route_runs)(t, id, after, outcome).await)
        }
        Op::DynamicRouteRunGet { id, run_id } => {
            json((b.ui_dynamic_route_run)(t, id, run_id).await)
        }
        _ => Err(ManageError::general(SERVICE_UNAVAILABLE)),
    }
}
