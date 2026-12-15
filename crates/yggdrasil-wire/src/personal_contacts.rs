//! Contatti personali: l'interno legato all'utente, come lo mostrano «me»,
//! il servizio e il pannello.

use serde::{Deserialize, Serialize};

/// L'interno collegato all'utente.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PersonalExtensionView {
    pub number: String,
    pub display_name: String,
}
