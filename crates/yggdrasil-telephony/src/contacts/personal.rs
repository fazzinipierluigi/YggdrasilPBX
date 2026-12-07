//! Contatti personali e legame utente-interno (Fase 3, pezzo 7). Tipi e
//! costanti sono veri; le funzioni sono i contratti del Task 1 e lavorano
//! davvero dal Task 2. Spec
//! `docs/superpowers/specs/2026-12-07-phase3-personal-contacts-design.md`.

use crate::TelephonyError;
use mongodb::Database;
use mongodb::bson::{Document, doc};
use serde::{Deserialize, Serialize};

/// Collezione dei contatti personali, nel database del tenant. Si apre solo
/// da `ContactStore::personal` (con il proprietario nel filtro), da
/// [`PersonalRekey`] e dalle pulizie di sistema.
pub const PERSONAL_CONTACTS_COLLECTION: &str = "personal_contacts";
/// Collezione delle scelte personali (`_id` = id dell'utente).
pub const PERSONAL_SETTINGS_COLLECTION: &str = "personal_settings";
/// Contatti personali al massimo per utente.
pub const MAX_PERSONAL_CONTACTS: u64 = 2000;
/// Byte al massimo di un file CSV personale da importare.
pub const MAX_PERSONAL_IMPORT_BYTES: usize = 1024 * 1024;
/// Righe al massimo di un file CSV personale da importare.
pub const MAX_PERSONAL_IMPORT_ROWS: usize = 2000;

fn default_caller_name() -> bool {
    true
}

/// Scelte personali dell'utente. Senza documento valgono i predefiniti.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PersonalSettings {
    /// Usa i contatti personali per il nome del chiamante.
    #[serde(default = "default_caller_name")]
    pub caller_name: bool,
}

impl Default for PersonalSettings {
    fn default() -> Self {
        Self { caller_name: true }
    }
}

/// L'interno legato a un utente, come lo mostra «me».
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinkedExtension {
    pub number: String,
    pub display_name: String,
}

/// Un utente che l'amministratore può legare a un interno: solo i campi
/// minimi, mai email, ruoli o password.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinkableUser {
    pub id: String,
    pub username: String,
    pub display_name: String,
    /// Interno a cui è già legato, se c'è.
    pub extension: Option<String>,
}

/// Perché un legame non si può fare.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LinkError {
    /// L'utente non esiste.
    UnknownUser,
    /// L'utente è già legato a un altro interno.
    AlreadyLinked { extension: String },
    /// Una postazione condivisa non si lega a un utente.
    HotDesk,
    /// L'interno non esiste.
    UnknownExtension,
    /// Errore del database o altro.
    Other(String),
}

impl std::fmt::Display for LinkError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::UnknownUser => write!(f, "Utente inesistente"),
            Self::AlreadyLinked { extension } => {
                write!(f, "Utente già legato all'interno {extension}")
            }
            Self::HotDesk => write!(f, "Una postazione condivisa non si lega a un utente"),
            Self::UnknownExtension => write!(f, "Interno inesistente"),
            Self::Other(message) => write!(f, "{message}"),
        }
    }
}

impl std::error::Error for LinkError {}

impl From<TelephonyError> for LinkError {
    fn from(error: TelephonyError) -> Self {
        Self::Other(error.to_string())
    }
}

/// Esito di [`purge_orphans`]: utenti puliti con i contatti cancellati, e
/// legami tolti. Mai contenuti.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PurgeReport {
    pub users: Vec<(String, u64)>,
    pub links_removed: u64,
}

/// Contratto del Task 1: l'operazione arriva con il Task 2.
fn not_yet<T>() -> Result<T, TelephonyError> {
    Err(TelephonyError::InvalidValue(
        "operazione non ancora implementata".to_string(),
    ))
}

/// L'utente legato all'interno, solo se esiste in `users`.
pub async fn linked_user(
    _db: &Database,
    _extension: &str,
) -> Result<Option<String>, TelephonyError> {
    not_yet()
}

/// L'interno legato all'utente.
pub async fn extension_of(
    _db: &Database,
    _user_id: &str,
) -> Result<Option<LinkedExtension>, TelephonyError> {
    not_yet()
}

/// Gli utenti legabili, ordinati per `username`.
pub async fn linkable_users(_db: &Database) -> Result<Vec<LinkableUser>, TelephonyError> {
    not_yet()
}

/// Lega (`Some`) o scollega (`None`) l'utente dell'interno.
pub async fn link_user(
    _db: &Database,
    _extension: &str,
    _user_id: Option<&str>,
) -> Result<(), LinkError> {
    Err(LinkError::Other(
        "operazione non ancora implementata".to_string(),
    ))
}

/// Le scelte dell'utente; senza documento, i predefiniti.
pub async fn load_personal_settings(
    db: &Database,
    user_id: &str,
) -> Result<PersonalSettings, TelephonyError> {
    Ok(db
        .collection::<PersonalSettings>(PERSONAL_SETTINGS_COLLECTION)
        .find_one(doc! { "_id": user_id })
        .await?
        .unwrap_or_default())
}

/// Salva le scelte dell'utente (un documento con `_id` = id dell'utente).
pub async fn save_personal_settings(
    db: &Database,
    user_id: &str,
    settings: &PersonalSettings,
) -> Result<(), TelephonyError> {
    let mut document = mongodb::bson::to_document(settings)
        .map_err(|error| TelephonyError::InvalidValue(error.to_string()))?;
    document.insert("_id", user_id);
    db.collection::<Document>(PERSONAL_SETTINGS_COLLECTION)
        .replace_one(doc! { "_id": user_id }, document)
        .upsert(true)
        .await?;
    Ok(())
}

/// Cancella contatti, scelte e legame dell'utente. Restituisce i contatti
/// cancellati.
pub async fn purge_user_data(_db: &Database, _user_id: &str) -> Result<u64, TelephonyError> {
    not_yet()
}

/// Pulizia di sistema: dati e legami di utenti che non esistono più.
pub async fn purge_orphans(_db: &Database) -> Result<PurgeReport, TelephonyError> {
    not_yet()
}

/// Rekey di sistema dei contatti personali di tutti i proprietari, al
/// cambio del Paese: scrive solo `numbers[].key` e non restituisce contenuti.
pub struct PersonalRekey;

impl PersonalRekey {
    /// Ricalcola le chiavi; restituisce i contatti aggiornati.
    pub async fn run(_db: &Database, _country: &str) -> Result<u64, TelephonyError> {
        not_yet()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn personal_settings_serde() {
        assert!(PersonalSettings::default().caller_name);
        let empty: PersonalSettings = serde_json::from_str("{}").unwrap();
        assert!(empty.caller_name);
        let off: PersonalSettings = serde_json::from_str(r#"{"caller_name":false}"#).unwrap();
        assert!(!off.caller_name);
        assert_eq!(
            serde_json::to_string(&off).unwrap(),
            r#"{"caller_name":false}"#
        );
        let from_bson: PersonalSettings =
            mongodb::bson::from_document(mongodb::bson::doc! { "_id": "u1" }).unwrap();
        assert!(from_bson.caller_name);
    }

    #[test]
    fn limits_match_the_spec() {
        assert_eq!(MAX_PERSONAL_CONTACTS, 2000);
        assert_eq!(MAX_PERSONAL_IMPORT_BYTES, 1024 * 1024);
        assert_eq!(MAX_PERSONAL_IMPORT_ROWS, 2000);
    }
}
