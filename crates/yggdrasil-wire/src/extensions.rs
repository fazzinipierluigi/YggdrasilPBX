//! Interni: l'utente legato a un interno e quelli che si possono legare,
//! come li mandano il servizio, il pannello e la TUI.

use serde::{Deserialize, Serialize};

/// L'utente collegato a un interno: mai email, ruoli o password.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinkedUserView {
    pub id: String,
    pub username: String,
    pub display_name: String,
}

/// Un utente che l'amministratore può legare a un interno: solo i campi
/// minimi, mai email, ruoli o password. La voce con `extension` non è
/// selezionabile.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinkableUserView {
    pub id: String,
    pub username: String,
    pub display_name: String,
    /// Interno a cui è già legato, se c'è.
    pub extension: Option<String>,
}
