//! Utenti: le azioni che chi guarda può fare su un utente, come le manda il
//! servizio al pannello e alla TUI.

use serde::{Deserialize, Serialize};

/// Azioni che chi agisce può fare su un utente, con le stesse regole delle
/// scritture (§6.3-§6.6): pannello e TUI mostrano solo queste. Non dice
/// nulla dell'ultimo gestore (§6.5), che si controlla solo scrivendo.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct UserActionsView {
    /// Nome ed email.
    pub edit: bool,
    /// Disattivazione e riattivazione.
    pub toggle_active: bool,
    pub delete: bool,
    pub reset_password: bool,
    pub set_roles: bool,
}
