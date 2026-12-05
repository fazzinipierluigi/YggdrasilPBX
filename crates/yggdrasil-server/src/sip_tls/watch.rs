//! Controllo delle sorgenti: all'avvio, ogni 10 minuti, all'accensione e con
//! «Ricarica ora» (spec §8.3). Stub: Task 6.

use super::pair::PairError;
use crate::tenant::AppState;

/// Esito di un controllo.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CheckOutcome {
    /// Sorgenti invariate o nessuna fonte: niente da fare.
    Unchanged,
    /// Coppia nuova installata; porta l'impronta corta.
    Installed(String),
}

/// Controlla ora le sorgenti. Stub: nessun cambiamento.
pub async fn check_now(_state: &AppState) -> Result<CheckOutcome, PairError> {
    Ok(CheckOutcome::Unchanged)
}
