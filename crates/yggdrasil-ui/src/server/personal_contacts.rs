//! Tipi delle pagine dei contatti personali (`/{t}/me/contacts`), Fase 3,
//! pezzo 7. Righe, moduli, dettagli e prove di un numero sono quelli della
//! rubrica condivisa ([`super::contacts`]): qui solo l'utente e il suo
//! interno.
//!
//! Il proprietario dei contatti non è mai un argomento: il backend lo ricava
//! dalla sessione (`require_tenant_self`).

use serde::{Deserialize, Serialize};

/// L'interno collegato all'utente.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PersonalExtensionView {
    pub number: String,
    pub display_name: String,
}

/// L'utente della sessione, il suo interno e la sua scelta sul nome del
/// chiamante.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PersonalMeView {
    pub username: String,
    pub display_name: String,
    pub extension: Option<PersonalExtensionView>,
    /// «Usa i miei contatti per il nome del chiamante» (predefinito: sì).
    pub caller_name: bool,
}
