//! Contatti personali e legame utente-interno (Fase 3, pezzo 7). Tipi e
//! costanti sono veri; le funzioni sono i contratti del Task 1 e lavorano
//! davvero dal Task 2. Spec
//! `docs/superpowers/specs/2026-12-07-phase3-personal-contacts-design.md`.

use super::rules::number_key;
use crate::TelephonyError;
use futures::TryStreamExt;
use futures::future::try_join_all;
use mongodb::Database;
use mongodb::bson::oid::ObjectId;
use mongodb::bson::{Bson, DateTime, Document, doc};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap};
use yggdrasil_db::is_duplicate_key_error;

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
    /// Mostra i contatti personali sui telefoni dell'interno (pezzo 8).
    /// Assente: spenta; spenta non si scrive.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub phone_directory: bool,
}

impl Default for PersonalSettings {
    fn default() -> Self {
        Self {
            caller_name: true,
            phone_directory: false,
        }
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
    /// L'interno è già legato a un altro utente.
    ExtensionTaken,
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
            Self::ExtensionTaken => write!(f, "Interno già legato a un altro utente"),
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

const USERS_COLLECTION: &str = "users";
const EXTENSIONS: &str = crate::extension::EXTENSIONS_COLLECTION;
/// Contatti per blocco nel rekey di sistema.
const BLOCK: i64 = 500;

async fn user_exists(db: &Database, user_id: &str) -> Result<bool, TelephonyError> {
    Ok(db
        .collection::<Document>(USERS_COLLECTION)
        .find_one(doc! { "_id": user_id })
        .projection(doc! { "_id": 1 })
        .await?
        .is_some())
}

/// L'utente legato all'interno, solo se esiste in `users`.
pub async fn linked_user(db: &Database, extension: &str) -> Result<Option<String>, TelephonyError> {
    let Some(found) = db
        .collection::<Document>(EXTENSIONS)
        .find_one(doc! { "_id": extension })
        .projection(doc! { "user_id": 1 })
        .await?
    else {
        return Ok(None);
    };
    let Ok(user_id) = found.get_str("user_id") else {
        return Ok(None);
    };
    Ok(user_exists(db, user_id).await?.then(|| user_id.to_string()))
}

/// L'interno legato all'utente.
pub async fn extension_of(
    db: &Database,
    user_id: &str,
) -> Result<Option<LinkedExtension>, TelephonyError> {
    let Some(found) = db
        .collection::<Document>(EXTENSIONS)
        .find_one(doc! { "user_id": user_id })
        .projection(doc! { "display_name": 1 })
        .await?
    else {
        return Ok(None);
    };
    Ok(Some(LinkedExtension {
        number: found.get_str("_id").unwrap_or_default().to_string(),
        display_name: found
            .get_str("display_name")
            .unwrap_or_default()
            .to_string(),
    }))
}

/// Gli utenti legabili, ordinati per `username`.
pub async fn linkable_users(db: &Database) -> Result<Vec<LinkableUser>, TelephonyError> {
    let users: Vec<Document> = db
        .collection::<Document>(USERS_COLLECTION)
        .find(doc! {})
        .projection(doc! { "username": 1, "display_name": 1 })
        .sort(doc! { "username": 1 })
        .await?
        .try_collect()
        .await?;
    let links: Vec<Document> = db
        .collection::<Document>(EXTENSIONS)
        .find(doc! { "user_id": { "$type": "string" } })
        .projection(doc! { "user_id": 1 })
        .await?
        .try_collect()
        .await?;
    let linked: HashMap<String, String> = links
        .iter()
        .filter_map(|d| {
            Some((
                d.get_str("user_id").ok()?.to_string(),
                d.get_str("_id").ok()?.to_string(),
            ))
        })
        .collect();
    Ok(users
        .iter()
        .filter_map(|user| {
            let id = user.get_str("_id").ok()?.to_string();
            Some(LinkableUser {
                username: user.get_str("username").unwrap_or_default().to_string(),
                display_name: user.get_str("display_name").unwrap_or_default().to_string(),
                extension: linked.get(&id).cloned(),
                id,
            })
        })
        .collect())
}

/// Lega (`Some`) o scollega (`None`) l'utente dell'interno. Un utente legato
/// altrove dà `AlreadyLinked` (l'indice unico è l'arbitro, senza gare); un
/// interno legato a un altro utente dà `ExtensionTaken` e il legame resta
/// (va scollegato prima). Rifare lo stesso legame è innocuo.
pub async fn link_user(
    db: &Database,
    extension: &str,
    user_id: Option<&str>,
) -> Result<(), LinkError> {
    let extensions = db.collection::<Document>(EXTENSIONS);
    let existing = extensions
        .find_one(doc! { "_id": extension })
        .projection(doc! { "hot_desk": 1, "user_id": 1 })
        .await
        .map_err(TelephonyError::from)?
        .ok_or(LinkError::UnknownExtension)?;
    let Some(user_id) = user_id else {
        let result = extensions
            .update_one(
                doc! { "_id": extension },
                doc! { "$unset": { "user_id": "", "user_linked_at": "" } },
            )
            .await
            .map_err(TelephonyError::from)?;
        // Un legame tolto davvero cambia il titolare: la credenziale del
        // telefono nel browser si rigenera (spec 12 §8.3).
        if result.modified_count > 0 {
            crate::extension::rotate_web_password(db, extension).await?;
        }
        return Ok(());
    };
    if existing.get_bool("hot_desk").unwrap_or(false) {
        return Err(LinkError::HotDesk);
    }
    if !user_exists(db, user_id).await? {
        return Err(LinkError::UnknownUser);
    }
    // Utente già legato a un altro interno: rifiuto con il numero di quello,
    // anche se l'interno chiesto è a sua volta di qualcun altro (messaggio
    // più utile, e lo stesso di prima del controllo sull'interno preso).
    if let Some(other) = extensions
        .find_one(doc! { "user_id": user_id, "_id": { "$ne": extension } })
        .projection(doc! { "_id": 1 })
        .await
        .map_err(TelephonyError::from)?
        .and_then(|d| d.get_str("_id").ok().map(str::to_string))
    {
        return Err(LinkError::AlreadyLinked { extension: other });
    }
    if existing
        .get_str("user_id")
        .is_ok_and(|current| current != user_id)
    {
        return Err(LinkError::ExtensionTaken);
    }
    // `user_linked_at` (da dove parte lo storico della Web CTI) si scrive solo
    // quando l'utente cambia davvero: rifare lo stesso legame non lo rinnova.
    let already_linked = existing
        .get_str("user_id")
        .is_ok_and(|current| current == user_id);
    let set = if already_linked {
        doc! { "user_id": user_id }
    } else {
        doc! { "user_id": user_id, "user_linked_at": DateTime::now() }
    };
    // Il filtro ripete i controlli: un legame o una postazione arrivati nel
    // frattempo non vengono sovrascritti.
    let result = extensions
        .update_one(
            doc! {
                "_id": extension,
                "hot_desk": { "$ne": true },
                "user_id": { "$in": [Bson::Null, user_id] },
            },
            doc! { "$set": set },
        )
        .await;
    match result {
        Ok(done) if done.matched_count == 0 => {
            let now = extensions
                .find_one(doc! { "_id": extension })
                .projection(doc! { "hot_desk": 1 })
                .await
                .map_err(TelephonyError::from)?
                .ok_or(LinkError::UnknownExtension)?;
            if now.get_bool("hot_desk").unwrap_or(false) {
                Err(LinkError::HotDesk)
            } else {
                Err(LinkError::ExtensionTaken)
            }
        }
        Ok(_) => {
            // Utente nuovo sull'interno: credenziale del browser nuova (spec
            // 12 §8.3); rifare lo stesso legame la lascia com'è.
            if !already_linked {
                crate::extension::rotate_web_password(db, extension).await?;
            }
            Ok(())
        }
        Err(error) if is_duplicate_key_error(&error) => {
            let other = extensions
                .find_one(doc! { "user_id": user_id })
                .projection(doc! { "_id": 1 })
                .await
                .map_err(TelephonyError::from)?
                .and_then(|d| d.get_str("_id").ok().map(str::to_string))
                .unwrap_or_default();
            Err(LinkError::AlreadyLinked { extension: other })
        }
        Err(error) => Err(TelephonyError::from(error).into()),
    }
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

/// Cancella contatti, scelte e legame dell'utente; restituisce i contatti
/// cancellati e i legami tolti.
async fn purge_one(db: &Database, user_id: &str) -> Result<(u64, u64), TelephonyError> {
    let contacts = db
        .collection::<Document>(PERSONAL_CONTACTS_COLLECTION)
        .delete_many(doc! { "owner": user_id })
        .await?
        .deleted_count;
    db.collection::<Document>(PERSONAL_SETTINGS_COLLECTION)
        .delete_one(doc! { "_id": user_id })
        .await?;
    let linked = distinct_strings(db, EXTENSIONS, "_id", doc! { "user_id": user_id }).await?;
    let links = db
        .collection::<Document>(EXTENSIONS)
        .update_many(
            doc! { "user_id": user_id },
            doc! { "$unset": { "user_id": "", "user_linked_at": "" } },
        )
        .await?
        .modified_count;
    // Legame tolto: la credenziale del telefono nel browser si rigenera
    // (spec 12 §8.3).
    for number in &linked {
        crate::extension::rotate_web_password(db, number).await?;
    }
    Ok((contacts, links))
}

/// Cancella contatti, scelte e legame dell'utente. Restituisce i contatti
/// cancellati.
pub async fn purge_user_data(db: &Database, user_id: &str) -> Result<u64, TelephonyError> {
    Ok(purge_one(db, user_id).await?.0)
}

async fn distinct_strings(
    db: &Database,
    collection: &str,
    field: &str,
    filter: Document,
) -> Result<BTreeSet<String>, TelephonyError> {
    Ok(db
        .collection::<Document>(collection)
        .distinct(field, filter)
        .await?
        .into_iter()
        .filter_map(|value| match value {
            Bson::String(text) => Some(text),
            _ => None,
        })
        .collect())
}

/// Pulizia di sistema: dati e legami di utenti che non esistono più.
pub async fn purge_orphans(db: &Database) -> Result<PurgeReport, TelephonyError> {
    let mut candidates =
        distinct_strings(db, PERSONAL_CONTACTS_COLLECTION, "owner", doc! {}).await?;
    candidates.extend(distinct_strings(db, PERSONAL_SETTINGS_COLLECTION, "_id", doc! {}).await?);
    candidates.extend(
        distinct_strings(
            db,
            EXTENSIONS,
            "user_id",
            doc! { "user_id": { "$type": "string" } },
        )
        .await?,
    );
    let mut report = PurgeReport::default();
    for user_id in candidates {
        if user_exists(db, &user_id).await? {
            continue;
        }
        let (contacts, links) = purge_one(db, &user_id).await?;
        report.users.push((user_id, contacts));
        report.links_removed += links;
    }
    Ok(report)
}

/// Rekey di sistema dei contatti personali di tutti i proprietari, al
/// cambio del Paese: scrive solo `numbers[].key` e non restituisce contenuti.
pub struct PersonalRekey;

impl PersonalRekey {
    /// Ricalcola le chiavi, a blocchi di 500; restituisce i contatti
    /// aggiornati.
    pub async fn run(db: &Database, country: &str) -> Result<u64, TelephonyError> {
        let collection = db.collection::<Document>(PERSONAL_CONTACTS_COLLECTION);
        let mut changed = 0u64;
        let mut last: Option<ObjectId> = None;
        loop {
            let mut filter = Document::new();
            if let Some(id) = last {
                filter.insert("_id", doc! { "$gt": id });
            }
            let block: Vec<Document> = collection
                .find(filter)
                .projection(doc! { "numbers.number": 1 })
                .sort(doc! { "_id": 1 })
                .limit(BLOCK)
                .await?
                .try_collect()
                .await?;
            let Some(tail) = block.last() else { break };
            last = tail.get_object_id("_id").ok();
            let mut updates = Vec::new();
            for contact in &block {
                let Ok(id) = contact.get_object_id("_id") else {
                    continue;
                };
                let mut set = Document::new();
                for (index, number) in contact
                    .get_array("numbers")
                    .map(|numbers| numbers.as_slice())
                    .unwrap_or_default()
                    .iter()
                    .enumerate()
                {
                    let text = number
                        .as_document()
                        .and_then(|d| d.get_str("number").ok())
                        .unwrap_or_default();
                    set.insert(
                        format!("numbers.{index}.key"),
                        number_key(text, country).unwrap_or_default(),
                    );
                }
                if !set.is_empty() {
                    updates.push((id, set));
                }
            }
            let writes = try_join_all(updates.into_iter().map(|(id, set)| {
                let collection = collection.clone();
                async move {
                    // Solo se una chiave cambia davvero: il filtro confronta
                    // le chiavi nuove, così il conteggio è quello dei cambiati.
                    let mut differs = Vec::new();
                    for (field, value) in &set {
                        differs.push(doc! { field.as_str(): { "$ne": value.clone() } });
                    }
                    collection
                        .update_one(doc! { "_id": id, "$or": differs }, doc! { "$set": set })
                        .await
                }
            }))
            .await?;
            changed += writes.iter().map(|w| w.modified_count).sum::<u64>();
            if block.len() < BLOCK as usize {
                break;
            }
        }
        Ok(changed)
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
    fn personal_settings_phone_directory_absent_is_false() {
        assert!(!PersonalSettings::default().phone_directory);
        let empty: PersonalSettings = serde_json::from_str("{}").unwrap();
        assert!(!empty.phone_directory && empty.caller_name);
        let old: PersonalSettings =
            mongodb::bson::from_document(mongodb::bson::doc! { "_id": "u1", "caller_name": false })
                .unwrap();
        assert!(!old.phone_directory && !old.caller_name);
        let on: PersonalSettings = serde_json::from_str(r#"{"phone_directory":true}"#).unwrap();
        assert!(on.phone_directory && on.caller_name);
        assert_eq!(
            serde_json::to_string(&on).unwrap(),
            r#"{"caller_name":true,"phone_directory":true}"#
        );
    }

    #[test]
    fn limits_match_the_spec() {
        assert_eq!(MAX_PERSONAL_CONTACTS, 2000);
        assert_eq!(MAX_PERSONAL_IMPORT_BYTES, 1024 * 1024);
        assert_eq!(MAX_PERSONAL_IMPORT_ROWS, 2000);
    }
}
