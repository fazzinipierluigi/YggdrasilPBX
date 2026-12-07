//! Archivio della rubrica su MongoDB. Contratti del Task 2: le impostazioni
//! sono vere, il resto delle operazioni arriva nel Task 3.

use super::csv::{ImportCounts, ImportPlan};
use super::model::{
    Contact, ContactFields, ContactMatch, ContactPage, ContactPatch, ContactsSettings,
};
use super::{CONTACTS_COLLECTION, CONTACTS_SETTINGS_ID};
use crate::TelephonyError;
use crate::settings::SETTINGS_COLLECTION;
use mongodb::Database;
use mongodb::bson::oid::ObjectId;
use mongodb::bson::{Document, doc};

/// Archivio di una collezione di contatti. `owner` è sempre `None` per la
/// rubrica condivisa; il pezzo 7 lo userà per i contatti personali.
#[derive(Clone)]
pub struct ContactStore {
    pub db: Database,
    pub collection: String,
    pub owner: Option<String>,
}

/// Errore delle operazioni non ancora scritte.
fn pending<T>() -> Result<T, TelephonyError> {
    Err(TelephonyError::InvalidValue(
        "operazione della rubrica non ancora disponibile".to_string(),
    ))
}

impl ContactStore {
    /// La rubrica condivisa del tenant.
    pub fn shared(db: &Database) -> Self {
        Self {
            db: db.clone(),
            collection: CONTACTS_COLLECTION.to_string(),
            owner: None,
        }
    }

    pub async fn list(&self, _q: &str, _page: u64) -> Result<ContactPage, TelephonyError> {
        pending()
    }

    pub async fn get(&self, _id: ObjectId) -> Result<Option<Contact>, TelephonyError> {
        pending()
    }

    pub async fn create(
        &self,
        _fields: ContactFields,
        _by: &str,
        _country: &str,
    ) -> Result<Contact, TelephonyError> {
        pending()
    }

    pub async fn update(
        &self,
        _id: ObjectId,
        _patch: ContactPatch,
        _by: &str,
        _country: &str,
    ) -> Result<Contact, TelephonyError> {
        pending()
    }

    pub async fn delete(&self, _id: ObjectId) -> Result<bool, TelephonyError> {
        pending()
    }

    pub async fn delete_many(&self, _ids: &[ObjectId]) -> Result<u64, TelephonyError> {
        pending()
    }

    pub async fn count(&self) -> Result<u64, TelephonyError> {
        pending()
    }

    pub async fn find_by_keys(
        &self,
        _keys: &[String],
    ) -> Result<Vec<ContactMatch>, TelephonyError> {
        pending()
    }

    pub async fn duplicates(
        &self,
        _keys: &[String],
        _except: Option<ObjectId>,
    ) -> Result<Vec<ContactMatch>, TelephonyError> {
        pending()
    }

    /// Riscrive le chiavi dei numeri di tutti i contatti per il Paese.
    pub async fn rekey(&self, _country: &str) -> Result<u64, TelephonyError> {
        pending()
    }

    pub async fn apply_import(
        &self,
        _plan: &ImportPlan,
        _by: &str,
        _country: &str,
    ) -> Result<ImportCounts, TelephonyError> {
        pending()
    }
}

/// Impostazioni della rubrica del tenant; senza documento, i predefiniti.
pub async fn load_contacts_settings(db: &Database) -> Result<ContactsSettings, TelephonyError> {
    Ok(db
        .collection::<ContactsSettings>(SETTINGS_COLLECTION)
        .find_one(doc! { "_id": CONTACTS_SETTINGS_ID })
        .await?
        .unwrap_or_default())
}

/// Salva le impostazioni della rubrica (un solo documento `contacts`).
pub async fn save_contacts_settings(
    db: &Database,
    settings: &ContactsSettings,
) -> Result<(), TelephonyError> {
    let mut document = mongodb::bson::to_document(settings)
        .map_err(|error| TelephonyError::InvalidValue(error.to_string()))?;
    document.insert("_id", CONTACTS_SETTINGS_ID);
    db.collection::<Document>(SETTINGS_COLLECTION)
        .replace_one(doc! { "_id": CONTACTS_SETTINGS_ID }, document)
        .upsert(true)
        .await?;
    Ok(())
}
