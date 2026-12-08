//! Tipi delle pagine dei contatti personali (`/{t}/admin/me/contacts`), Fase 3,
//! pezzo 7. Righe, moduli, dettagli e prove di un numero sono quelli della
//! rubrica condivisa ([`super::contacts`]): qui solo l'utente e il suo
//! interno.
//!
//! Il proprietario dei contatti non è mai un argomento: il backend lo ricava
//! dalla sessione (`require_tenant_self`).

use super::contacts::{ContactDetail, ContactsView, LookupOutcome, SavedContact};
use super::manage::ManageError;
use leptos::prelude::*;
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
    /// «Mostra i miei contatti sul telefono» (pezzo 8, predefinito: no).
    #[serde(default)]
    pub phone_directory: bool,
    /// Ultimo scaricamento dei propri contatti da un telefono.
    #[serde(default)]
    pub phone_directory_last: Option<PhoneDirectoryLastView>,
    /// Perché la scelta non può valere (valori di
    /// `crate::personal_contacts::PHONE_DIRECTORY_REASONS`); `None`:
    /// disponibile.
    #[serde(default)]
    pub phone_directory_unavailable: Option<String>,
}

/// Quando e da dove un telefono ha scaricato i contatti dell'utente.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PhoneDirectoryLastView {
    pub at_unix: i64,
    pub ip: String,
}

#[cfg(feature = "ssr")]
pub use backend::PersonalContactsBackend;

#[cfg(feature = "ssr")]
mod backend {
    use super::*;
    use crate::server::manage::ManageFuture;

    /// Implementazione lato server, nel [`crate::server::ManageBackend`].
    /// Nessuna funzione prende un proprietario: il primo argomento è il
    /// tenant, l'utente è quello della sessione.
    #[derive(Debug, Clone, Copy)]
    pub struct PersonalContactsBackend {
        pub personal_me: fn(String) -> ManageFuture<PersonalMeView>,
        pub personal_settings_save: fn(String, bool) -> ManageFuture<PersonalMeView>,
        /// «Mostra i miei contatti sul telefono» (pezzo 8).
        pub personal_phone_directory_save: fn(String, bool) -> ManageFuture<PersonalMeView>,
        pub personal_contacts_list: fn(String, String, u64) -> ManageFuture<ContactsView>,
        pub personal_contact_get: fn(String, String) -> ManageFuture<ContactDetail>,
        pub personal_contact_save: fn(String, String, String) -> ManageFuture<SavedContact>,
        pub personal_contact_delete: fn(String, String) -> ManageFuture<()>,
        pub personal_contacts_delete: fn(String, String) -> ManageFuture<u64>,
        pub personal_contacts_delete_all: fn(String) -> ManageFuture<u64>,
        pub personal_contact_lookup: fn(String, String) -> ManageFuture<LookupOutcome>,
    }
}

#[cfg(feature = "ssr")]
fn backend() -> Result<PersonalContactsBackend, ManageError> {
    Ok(super::manage::manage_backend()?.personal)
}

macro_rules! personal_fn {
    ($(#[$doc:meta])* $endpoint:literal, $name:ident ( $($arg:ident : $ty:ty),* $(,)? ) -> $out:ty) => {
        $(#[$doc])*
        #[server(prefix = "/api", endpoint = $endpoint)]
        pub async fn $name(tenant: String, $($arg: $ty),*) -> Result<$out, ManageError> {
            (backend()?.$name)(tenant, $($arg),*).await
        }
    };
}

personal_fn!(
    /// L'utente della sessione, il suo interno e la sua scelta sul nome del
    /// chiamante. Accesso `TenantSelf` (ogni utente del tenant).
    "personal_me",
    personal_me() -> PersonalMeView
);
personal_fn!(
    /// Salva «Usa i miei contatti per il nome del chiamante». `TenantSelf`.
    "personal_settings_save",
    personal_settings_save(caller_name: bool) -> PersonalMeView
);
personal_fn!(
    /// Salva «Mostra i miei contatti sul telefono»; le altre scelte restano.
    /// `TenantSelf`.
    "personal_phone_directory_save",
    personal_phone_directory_save(phone_directory: bool) -> PersonalMeView
);
personal_fn!(
    /// Una pagina dei contatti personali (`page` da 0). `TenantSelf`.
    "personal_contacts_list",
    personal_contacts_list(q: String, page: u64) -> ContactsView
);
personal_fn!(
    /// Un contatto personale; un id altrui risponde come uno inesistente.
    /// `TenantSelf`.
    "personal_contact_get",
    personal_contact_get(id: String) -> ContactDetail
);
personal_fn!(
    /// Crea (`id` vuoto) o modifica un contatto personale; `payload` è il
    /// [`ContactForm`](super::contacts::ContactForm) in JSON. `TenantSelf`.
    "personal_contact_save",
    personal_contact_save(id: String, payload: String) -> SavedContact
);
personal_fn!(
    /// Cancella un contatto personale. `TenantSelf`.
    "personal_contact_delete",
    personal_contact_delete(id: String) -> ()
);
personal_fn!(
    /// Cancella più contatti personali (`ids` separati da virgole, al
    /// massimo 1000); restituisce quanti ne ha tolti. `TenantSelf`.
    "personal_contacts_delete",
    personal_contacts_delete(ids: String) -> u64
);
personal_fn!(
    /// Cancella tutti i contatti personali dell'utente; restituisce quanti.
    /// `TenantSelf`.
    "personal_contacts_delete_all",
    personal_contacts_delete_all() -> u64
);
personal_fn!(
    /// Che nome avrebbe un numero fra i contatti personali. `TenantSelf`.
    "personal_contact_lookup",
    personal_contact_lookup(number: String) -> LookupOutcome
);
