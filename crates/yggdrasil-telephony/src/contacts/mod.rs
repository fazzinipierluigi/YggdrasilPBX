//! Rubrica aziendale condivisa del tenant e nome del chiamante (Fase 3,
//! pezzo 6). Il dominio è separato dalla collezione: `model` ha i tipi,
//! `rules` le funzioni pure (validazione, chiavi dei numeri, nome mostrato),
//! `store` l'archivio su MongoDB e `csv` la lettura e la scrittura dei file.
//! Spec `docs/superpowers/specs/2026-12-07-phase3-contacts-design.md`.

pub mod csv;
pub mod model;
pub mod personal;
pub mod rules;
pub mod store;

pub use csv::{
    FileColumns, ImportCounts, ImportPlan, ImportReject, ParsedFile, ParsedRow, export_header,
    export_row, parse_import, plan_import, plan_import_with_limit,
};
pub use model::{
    CallerNameMode, Contact, ContactFields, ContactMatch, ContactNumber, ContactPage, ContactPatch,
    ContactsSettings, FieldError, ImportMode, NumberType, RowError, StoredNumber,
};
pub use personal::{
    LinkError, LinkableUserView, MAX_PERSONAL_CONTACTS, MAX_PERSONAL_IMPORT_BYTES,
    MAX_PERSONAL_IMPORT_ROWS, PERSONAL_CONTACTS_COLLECTION, PERSONAL_SETTINGS_COLLECTION,
    PersonalExtensionView, PersonalRekey, PersonalSettings, PurgeReport, extension_of, link_user,
    linkable_users, linked_user, load_personal_settings, purge_orphans, purge_user_data,
    save_personal_settings,
};
pub use rules::{
    caller_label, clean_fields, contact_label, dialplan_safe_name, fold, lookup_keys, number_key,
    regex_escape, validate_contact,
};
pub use store::{ContactStore, DirectoryEntry, load_contacts_settings, save_contacts_settings};

/// Collezione dei contatti condivisi, nel database del tenant.
pub const CONTACTS_COLLECTION: &str = "contacts";
/// `_id` del documento delle impostazioni della rubrica in `tenant_settings`.
pub const CONTACTS_SETTINGS_ID: &str = "contacts";
/// Contatti al massimo per tenant.
pub const MAX_CONTACTS: u64 = 20_000;
/// Numeri al massimo per contatto.
pub const MAX_NUMBERS: usize = 8;
/// Contatti per pagina dell'elenco.
pub const PAGE_SIZE: u64 = 50;
/// Caratteri al massimo del testo di ricerca.
pub const MAX_QUERY_CHARS: usize = 100;
/// Byte al massimo di un file CSV da importare.
pub const MAX_IMPORT_BYTES: usize = 5 * 1024 * 1024;
/// Righe al massimo di un file CSV da importare.
pub const MAX_IMPORT_ROWS: usize = 20_000;
/// Errori elencati al massimo nella risposta di un'importazione.
pub const MAX_REPORTED_ERRORS: usize = 100;
/// Id al massimo di una cancellazione multipla.
pub const MAX_DELETE_IDS: usize = 1000;
/// Caratteri al massimo del nome mostrato dal telefono.
pub const MAX_CALLER_NAME_CHARS: usize = 50;
