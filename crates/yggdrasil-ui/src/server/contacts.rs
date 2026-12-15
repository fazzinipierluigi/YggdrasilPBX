//! Tipi delle pagine della rubrica (`/{t}/admin/contacts`), Fase 3, pezzo 6.
//! Li usano anche la TUI e il suo canale.
//!
//! Il backend (`yggdrasil_server::ui_contacts`) chiama il servizio
//! `services::contacts`, lo stesso della REST, con il livello vero di chi
//! chiede: sotto `Lettura` email e note non arrivano mai qui. Le date
//! viaggiano in secondi Unix. Il modulo del contatto è testo JSON in un campo
//! `payload`, convalidato dal servizio.

use super::manage::ManageError;
use crate::contacts::{CallerNameMode, NumberType};
use leptos::prelude::*;
use serde::{Deserialize, Serialize};

/// Un numero del contatto.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Hash)]
pub struct NumberView {
    pub r#type: NumberType,
    pub number: String,
}

/// Una riga dell'elenco. `email` è vuota sotto `Lettura`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Hash)]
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

#[cfg(feature = "ssr")]
pub use backend::ContactsBackend;

#[cfg(feature = "ssr")]
mod backend {
    use super::*;
    use crate::server::manage::ManageFuture;

    /// Implementazione lato server, nel [`crate::server::ManageBackend`].
    #[derive(Debug, Clone, Copy)]
    pub struct ContactsBackend {
        pub contacts_list: fn(String, String, u64) -> ManageFuture<ContactsView>,
        pub contact_get: fn(String, String) -> ManageFuture<ContactDetail>,
        pub contact_save: fn(String, String, String) -> ManageFuture<SavedContact>,
        pub contact_delete: fn(String, String) -> ManageFuture<()>,
        pub contacts_delete: fn(String, String) -> ManageFuture<u64>,
        pub contacts_settings: fn(String) -> ManageFuture<ContactSettingsView>,
        pub contacts_settings_save: fn(String, String) -> ManageFuture<ContactSettingsView>,
        pub contact_lookup: fn(String, String) -> ManageFuture<LookupOutcome>,
    }
}

/// Backend dal contesto.
#[cfg(feature = "ssr")]
fn backend() -> Result<ContactsBackend, ManageError> {
    Ok(super::manage::manage_backend()?.contacts)
}

macro_rules! contacts_fn {
    ($(#[$doc:meta])* $endpoint:literal, $name:ident ( $($arg:ident : $ty:ty),* $(,)? ) -> $out:ty) => {
        $(#[$doc])*
        #[server(prefix = "/api", endpoint = $endpoint)]
        pub async fn $name(tenant: String, $($arg: $ty),*) -> Result<$out, ManageError> {
            (backend()?.$name)(tenant, $($arg),*).await
        }
    };
}

contacts_fn!(
    /// Una pagina dell'elenco (`page` da 0). Email e note solo con
    /// `Contacts: Lettura`. `Contacts: Elenco`.
    "contacts_list",
    contacts_list(q: String, page: u64) -> ContactsView
);
contacts_fn!(
    /// Un contatto per la pagina di modifica. `Contacts: Lettura`.
    "contact_get",
    contact_get(id: String) -> ContactDetail
);
contacts_fn!(
    /// Crea (`id` vuoto) o modifica un contatto; `payload` è il
    /// [`ContactForm`] in JSON. `Contacts: Scrittura`.
    "contact_save",
    contact_save(id: String, payload: String) -> SavedContact
);
contacts_fn!(
    /// Cancella un contatto. `Contacts: Scrittura`.
    "contact_delete",
    contact_delete(id: String) -> ()
);
contacts_fn!(
    /// Cancella più contatti (`ids` separati da virgole, al massimo 1000);
    /// restituisce quanti ne ha tolti. `Contacts: Scrittura`.
    "contacts_delete",
    contacts_delete(ids: String) -> u64
);
contacts_fn!(
    /// Impostazioni della rubrica e contatori della ricerca. `Contacts:
    /// Lettura`.
    "contacts_settings",
    contacts_settings() -> ContactSettingsView
);
contacts_fn!(
    /// Salva il modo del nome del chiamante (`sempre`, `se_manca`, `mai`).
    /// `Contacts: Scrittura`.
    "contacts_settings_save",
    contacts_settings_save(caller_name: String) -> ContactSettingsView
);
contacts_fn!(
    /// Che nome avrebbe un numero. `Contacts: Elenco`.
    "contact_lookup",
    contact_lookup(number: String) -> LookupOutcome
);
