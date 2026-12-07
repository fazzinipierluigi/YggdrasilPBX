//! Tipi delle pagine della rubrica (`/{t}/admin/contacts`), Fase 3, pezzo 6.
//! Li usano anche la TUI e il suo canale.
//!
//! Il backend (`yggdrasil_server::ui_contacts`) chiama il servizio
//! `services::contacts`, lo stesso della REST, con il livello vero di chi
//! chiede: sotto `Lettura` email e note non arrivano mai qui. Le date
//! viaggiano in secondi Unix. Il modulo del contatto è testo JSON in un campo
//! `payload`, convalidato dal servizio.

use crate::contacts::{CallerNameMode, NumberType};
use serde::{Deserialize, Serialize};

/// Un numero del contatto.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NumberView {
    pub r#type: NumberType,
    pub number: String,
}

/// Una riga dell'elenco. `email` è vuota sotto `Lettura`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContactRow {
    pub id: String,
    /// `nome cognome`, altrimenti l'azienda.
    pub label: String,
    pub first_name: String,
    pub last_name: String,
    pub company: String,
    pub email: String,
    pub numbers: Vec<NumberView>,
}

/// Una pagina dell'elenco (`page` parte da 0).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContactsView {
    pub rows: Vec<ContactRow>,
    pub total: u64,
    pub page: u64,
    pub page_size: u64,
    /// L'utente ha `Contacts: Lettura`: email e note si vedono.
    pub details_visible: bool,
}

/// Campi del modulo del contatto (JSON nel campo `payload`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ContactForm {
    pub first_name: String,
    pub last_name: String,
    pub company: String,
    pub email: String,
    pub notes: String,
    pub numbers: Vec<NumberView>,
}

/// Un contatto per la pagina di modifica.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContactDetail {
    pub id: String,
    pub label: String,
    pub form: ContactForm,
    pub created_unix: i64,
    pub updated_unix: i64,
}

/// Un altro contatto che ha già uno dei numeri salvati.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DuplicateView {
    pub id: String,
    pub label: String,
}

/// Esito di un salvataggio.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedContact {
    pub id: String,
    pub duplicates: Vec<DuplicateView>,
}

/// Errore di una riga del file importato (`row` conta dalla riga 1 del file,
/// l'intestazione; 0 per l'errore del file intero).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportRowError {
    pub row: u64,
    pub column: String,
    pub message: String,
}

/// Esito di un'importazione o di un'anteprima: la stessa forma del corpo
/// della REST (`POST /{t}/contacts/import`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ImportSummary {
    pub created: u64,
    pub updated: u64,
    pub deleted: u64,
    pub warnings: Vec<String>,
    pub errors: Vec<ImportRowError>,
    /// Errori oltre quelli elencati.
    pub more: u64,
}

/// Contatori della ricerca del nome al momento della chiamata.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LookupStatsView {
    pub active: bool,
    pub hits: u64,
    pub misses: u64,
    pub refused: u64,
    pub errors: u64,
    /// Data dell'ultima ricerca riuscita (RFC 3339), se c'è stata.
    pub last_hit: Option<String>,
}

/// Impostazioni della rubrica e stato della ricerca.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContactSettingsView {
    pub caller_name: CallerNameMode,
    pub lookup: LookupStatsView,
}

/// Che nome avrebbe un numero («Prova un numero»).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LookupOutcome {
    pub keys: Vec<String>,
    pub matched: Option<DuplicateView>,
    pub name: Option<String>,
}
