//! Libreria dei firmware nel database di controllo: collezione `firmware`
//! e predefiniti di piattaforma in `platform_config/_id: "firmware"`
//! (spec §7.3, §7.4, §7.6, §9.2).

use std::collections::BTreeMap;

use futures::TryStreamExt;
use futures::future::BoxFuture;
use mongodb::bson::{Document, doc};
use mongodb::options::{IndexOptions, ReturnDocument};
use mongodb::{Database, IndexModel};
use serde::{Deserialize, Serialize};
use yggdrasil_db::{
    DbError, MigrationSet, MigrationStep, MongoContext, TenantSlug, is_duplicate_key_error,
    list_tenant_slugs,
};

use super::catalog::ModelInfo;
use super::file_templates::get_firmware_choices;
use super::firmware::{
    FirmwareChoice, FirmwareEntry, SHORT_ID_LEN, validate_entry_models, validate_version,
};
use super::model::InvalidSetting;
use super::templates::template_id;
use crate::TelephonyError;
use crate::settings::PLATFORM_CONFIG_COLLECTION;

/// Collezione della libreria nel database di controllo (esclusa dal backup).
pub const FIRMWARE_COLLECTION: &str = "firmware";
/// `_id` del documento dei predefiniti in `platform_config`.
pub const PLATFORM_FIRMWARE_ID: &str = "firmware";

/// Nota di una voce: al massimo 200 caratteri.
const MAX_NOTE: usize = 200;

/// Versione predefinita per modello (`"<vendor>/<modello>"` → versione).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FirmwareDefaults {
    #[serde(default)]
    pub defaults: BTreeMap<String, String>,
}

/// Chi usa una voce della libreria: il predefinito di piattaforma di un
/// modello o la scelta di un tenant (`model` è `"<vendor>/<modello>"`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum FirmwareReference {
    Platform { model: String },
    Tenant { slug: String, model: String },
}

fn invalid(error: InvalidSetting) -> TelephonyError {
    TelephonyError::InvalidValue(error.message)
}

fn is_sha256(text: &str) -> bool {
    text.len() == 64 && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn validate_note(note: Option<&str>) -> Result<(), TelephonyError> {
    if let Some(note) = note {
        if note.chars().count() > MAX_NOTE {
            return Err(TelephonyError::InvalidValue(format!(
                "la nota va al massimo a {MAX_NOTE} caratteri"
            )));
        }
        if note.chars().any(char::is_control) {
            return Err(TelephonyError::InvalidValue(
                "la nota non può contenere caratteri di controllo".to_string(),
            ));
        }
    }
    Ok(())
}

/// Un'altra voce dello stesso produttore con la stessa versione e un
/// modello in comune: la versione desiderata indicherebbe due voci.
async fn check_shared_version(
    control: &Database,
    entry: &FirmwareEntry,
) -> Result<(), TelephonyError> {
    let vendor = mongodb::bson::to_bson(&entry.vendor)
        .map_err(|error| TelephonyError::InvalidValue(error.to_string()))?;
    let other = control
        .collection::<FirmwareEntry>(FIRMWARE_COLLECTION)
        .find_one(doc! {
            "_id": { "$ne": entry.sha256.as_str() },
            "vendor": vendor,
            "version": entry.version.as_str(),
            "models": { "$in": entry.models.as_slice() },
        })
        .await?;
    match other {
        None => Ok(()),
        Some(other) => {
            let shared: Vec<&str> = entry
                .models
                .iter()
                .filter(|m| other.models.contains(m))
                .map(String::as_str)
                .collect();
            Err(TelephonyError::InvalidValue(format!(
                "la versione {} c'è già nella libreria per {}",
                entry.version,
                shared.join(", ")
            )))
        }
    }
}

/// Tutta la libreria, per produttore, versione e SHA-256.
pub async fn list_firmware(control: &Database) -> Result<Vec<FirmwareEntry>, TelephonyError> {
    Ok(control
        .collection::<FirmwareEntry>(FIRMWARE_COLLECTION)
        .find(doc! {})
        .sort(doc! { "vendor": 1, "version": 1, "_id": 1 })
        .await?
        .try_collect()
        .await?)
}

pub async fn find_firmware_by_short_id(
    control: &Database,
    short_id: &str,
) -> Result<Option<FirmwareEntry>, TelephonyError> {
    Ok(control
        .collection::<FirmwareEntry>(FIRMWARE_COLLECTION)
        .find_one(doc! { "short_id": short_id })
        .await?)
}

/// Aggiunge una voce. `InvalidValue` per SHA-256, `short_id`, versione,
/// modelli (Fanvil compreso) o nota non validi, o per una versione già
/// presente su un modello in comune; `Conflict` se lo SHA-256 o lo
/// `short_id` ci sono già.
pub async fn insert_firmware(
    control: &Database,
    entry: &FirmwareEntry,
) -> Result<(), TelephonyError> {
    if !is_sha256(&entry.sha256) {
        return Err(TelephonyError::InvalidValue(
            "lo SHA-256 va scritto con 64 cifre esadecimali minuscole".to_string(),
        ));
    }
    if entry.short_id != entry.sha256[..SHORT_ID_LEN] {
        return Err(TelephonyError::InvalidValue(format!(
            "lo short_id è fatto delle prime {SHORT_ID_LEN} cifre dello SHA-256"
        )));
    }
    validate_version(&entry.version).map_err(invalid)?;
    validate_entry_models(entry.vendor, &entry.models).map_err(invalid)?;
    validate_note(entry.note.as_deref())?;
    let coll = control.collection::<FirmwareEntry>(FIRMWARE_COLLECTION);
    if let Some(existing) = coll.find_one(doc! { "_id": entry.sha256.as_str() }).await? {
        return Err(TelephonyError::Conflict(format!(
            "Questo file è già nella libreria (versione {})",
            existing.version
        )));
    }
    check_shared_version(control, entry).await?;
    match coll.insert_one(entry).await {
        Ok(_) => Ok(()),
        Err(error) if is_duplicate_key_error(&error) => Err(TelephonyError::Conflict(
            "un firmware con lo stesso identificativo è già nella libreria".to_string(),
        )),
        Err(error) => Err(error.into()),
    }
}

/// Cambia modelli e nota di una voce (nota vuota o di soli spazi: tolta);
/// `None` se la voce non c'è. Togliere un modello in uso è un controllo del
/// chiamante con [`firmware_references`].
pub async fn update_firmware(
    control: &Database,
    short_id: &str,
    models: Vec<String>,
    note: Option<String>,
) -> Result<Option<FirmwareEntry>, TelephonyError> {
    let Some(mut entry) = find_firmware_by_short_id(control, short_id).await? else {
        return Ok(None);
    };
    validate_entry_models(entry.vendor, &models).map_err(invalid)?;
    let note = note.map(|n| n.trim().to_string()).filter(|n| !n.is_empty());
    validate_note(note.as_deref())?;
    entry.models = models;
    entry.note = note;
    check_shared_version(control, &entry).await?;
    Ok(control
        .collection::<FirmwareEntry>(FIRMWARE_COLLECTION)
        .find_one_and_update(
            doc! { "_id": entry.sha256.as_str() },
            doc! { "$set": { "models": entry.models.as_slice(), "note": entry.note.as_deref() } },
        )
        .return_document(ReturnDocument::After)
        .await?)
}

/// Cancella la voce (non il file) e la restituisce; `None` se non c'era.
pub async fn delete_firmware_entry(
    control: &Database,
    short_id: &str,
) -> Result<Option<FirmwareEntry>, TelephonyError> {
    Ok(control
        .collection::<FirmwareEntry>(FIRMWARE_COLLECTION)
        .find_one_and_delete(doc! { "short_id": short_id })
        .await?)
}

/// Predefiniti di piattaforma; nessuno se il documento manca.
pub async fn get_defaults(control: &Database) -> Result<FirmwareDefaults, TelephonyError> {
    Ok(control
        .collection::<FirmwareDefaults>(PLATFORM_CONFIG_COLLECTION)
        .find_one(doc! { "_id": PLATFORM_FIRMWARE_ID })
        .await?
        .unwrap_or_default())
}

/// Scrive il predefinito di `model`; `None` lo toglie. `InvalidValue` se
/// `library` non ha una voce del produttore con quella versione per il
/// modello.
pub async fn set_default(
    control: &Database,
    model: &ModelInfo,
    version: Option<&str>,
    library: &[FirmwareEntry],
) -> Result<FirmwareDefaults, TelephonyError> {
    let key = template_id(model.vendor, model.model);
    let path = format!("defaults.{key}");
    let update = match version {
        Some(version) => {
            validate_version(version).map_err(invalid)?;
            let found = library.iter().any(|entry| {
                entry.vendor == model.vendor
                    && entry.version == version
                    && entry.models.iter().any(|m| m == model.model)
            });
            if !found {
                return Err(TelephonyError::InvalidValue(format!(
                    "la versione {version} non è nella libreria per {key}"
                )));
            }
            doc! { "$set": { path: version } }
        }
        None => doc! { "$unset": { path: "" } },
    };
    let coll = control.collection::<FirmwareDefaults>(PLATFORM_CONFIG_COLLECTION);
    let mut attempt = 0;
    loop {
        match coll
            .find_one_and_update(doc! { "_id": PLATFORM_FIRMWARE_ID }, update.clone())
            .upsert(true)
            .return_document(ReturnDocument::After)
            .await
        {
            Ok(after) => return Ok(after.unwrap_or_default()),
            // Due prime scritture insieme: la seconda aggiorna il documento.
            Err(error) if is_duplicate_key_error(&error) && attempt == 0 => attempt += 1,
            Err(error) => return Err(error.into()),
        }
    }
}

/// Chi usa la versione di `entry` per uno dei suoi modelli: i predefiniti di
/// piattaforma, poi le scelte di ogni tenant registrato (qualunque stato),
/// per slug e per modello.
pub async fn firmware_references(
    mongo: &MongoContext,
    entry: &FirmwareEntry,
) -> Result<Vec<FirmwareReference>, TelephonyError> {
    let keys: Vec<String> = entry
        .models
        .iter()
        .map(|model| template_id(entry.vendor, model))
        .collect();
    let mut references = Vec::new();
    let defaults = get_defaults(&mongo.control()).await?;
    for key in &keys {
        if defaults.defaults.get(key) == Some(&entry.version) {
            references.push(FirmwareReference::Platform { model: key.clone() });
        }
    }
    for slug in list_tenant_slugs(mongo).await? {
        // Uno slug non valido non ha un database da leggere.
        let Ok(parsed) = TenantSlug::parse(&slug) else {
            continue;
        };
        let choices = get_firmware_choices(&mongo.tenant(&parsed)).await?;
        for key in &keys {
            if let Some(FirmwareChoice::Version { version }) = choices.choices.get(key)
                && *version == entry.version
            {
                references.push(FirmwareReference::Tenant {
                    slug: slug.clone(),
                    model: key.clone(),
                });
            }
        }
    }
    Ok(references)
}

fn firmware_up(db: &Database) -> BoxFuture<'_, Result<(), DbError>> {
    Box::pin(async move {
        let coll = db.collection::<Document>(FIRMWARE_COLLECTION);
        coll.create_index(
            IndexModel::builder()
                .keys(doc! { "short_id": 1 })
                .options(IndexOptions::builder().unique(true).build())
                .build(),
        )
        .await?;
        coll.create_index(IndexModel::builder().keys(doc! { "vendor": 1 }).build())
            .await?;
        Ok(())
    })
}

/// Cancella la libreria e i predefiniti; i file sul disco restano.
fn firmware_down(db: &Database) -> BoxFuture<'_, Result<(), DbError>> {
    Box::pin(async move {
        db.collection::<Document>(FIRMWARE_COLLECTION)
            .drop()
            .await?;
        db.collection::<Document>(PLATFORM_CONFIG_COLLECTION)
            .delete_one(doc! { "_id": PLATFORM_FIRMWARE_ID })
            .await?;
        Ok(())
    })
}

/// Migrazioni del database di controllo per la libreria dei firmware.
pub const FIRMWARE_MIGRATIONS: MigrationSet = MigrationSet {
    owner: "yggdrasil-firmware",
    steps: &[MigrationStep {
        version: 1,
        description: "libreria dei firmware: indice unico di short_id, indice di vendor (down: cancella firmware e il documento firmware di platform_config; i file restano)",
        up: firmware_up,
        down: firmware_down,
    }],
};
