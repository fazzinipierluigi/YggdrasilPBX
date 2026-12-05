//! Archivio MongoDB del provisioning: telefoni (`phones`), impostazioni del
//! tenant (`provisioning`, documento `settings`), telefoni sconosciuti
//! (`provisioning_unknown`) e documento di piattaforma
//! (`platform_config`, `_id: "provisioning"`).

use futures::TryStreamExt;
use mongodb::Database;
use mongodb::bson::{Bson, DateTime, Document, doc, to_bson, to_document};
use mongodb::options::ReturnDocument;
use serde::{Deserialize, Serialize};
use yggdrasil_db::is_duplicate_key_error;

use super::catalog::find_model;
use super::mac::Mac;
use super::model::{LastFetch, Phone, PhoneInput, PlatformProvisioning, ProvisioningSettings};
use super::{SettingsInput, clean_user_agent, full_message, generate_token};
use crate::TelephonyError;
use crate::extension::find_extension;

pub const PHONES_COLLECTION: &str = "phones";
pub const PROVISIONING_COLLECTION: &str = "provisioning";
/// `_id` del documento delle impostazioni in [`PROVISIONING_COLLECTION`].
pub const SETTINGS_ID: &str = "settings";
pub const UNKNOWN_COLLECTION: &str = "provisioning_unknown";
/// `_id` del documento di piattaforma in `platform_config`.
pub const PLATFORM_DOC_ID: &str = "provisioning";
/// Telefoni sconosciuti tenuti per tenant: oltre, si cancella il più vecchio.
pub const MAX_UNKNOWN: u64 = 200;
/// Scadenza (TTL) dei telefoni sconosciuti su `last_seen`: 7 giorni.
pub const UNKNOWN_TTL_S: i32 = 604_800;
/// Giorni in cui il token precedente vale ancora dopo una rotazione.
pub const GRACE_DAYS: i64 = 7;
/// `last_fetch` si riscrive al massimo una volta ogni tanti secondi, salvo
/// IP o file cambiati.
pub const FETCH_WRITE_EVERY_S: i64 = 60;

const PLATFORM_CONFIG_COLLECTION: &str = "platform_config";
const DAY_MS: i64 = 86_400_000;
const DEFAULT_RESYNC_MIN: i32 = 60;

fn to_bson_value<T: Serialize>(value: &T) -> Result<Bson, TelephonyError> {
    to_bson(value).map_err(|error| TelephonyError::InvalidValue(error.to_string()))
}

fn phone_not_found(mac: &Mac) -> TelephonyError {
    TelephonyError::NotFound(format!("il telefono {} non esiste", mac.display()))
}

/// Esito di [`record_fetch`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FetchWrite {
    /// `last_fetch` scritto; `previous_ip` è l'IP dello scaricamento
    /// precedente, se c'era (uguale o diverso dal nuovo: lo confronta chi chiama).
    Written { previous_ip: Option<String> },
    /// Niente scritto: stesso IP e file nell'ultimo minuto, o telefono assente.
    Skipped,
}

/// Telefono non in inventario che ha chiesto il suo file con il token del tenant.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UnknownPhone {
    #[serde(rename = "_id")]
    pub mac: Mac,
    pub first_seen: DateTime,
    pub last_seen: DateTime,
    pub ip: String,
    pub file: String,
    pub user_agent: String,
    pub count: u32,
}

/// `NotFound` se l'interno non esiste; `ExtensionFull` con [`full_message`] se ha
/// già `max_devices` telefoni (`except` escluso dal conteggio).
///
/// Gara accettata (Ruling del piano): il conteggio e la scrittura non sono
/// atomici, quindi due assegnazioni simultanee allo stesso interno possono
/// superare `max_devices` di uno. Stesso schema delle altre entità, scritture
/// solo da amministratori; Asterisk limita comunque i contatti con
/// `max_contacts`.
async fn ensure_room(
    db: &Database,
    number: &str,
    except: Option<&Mac>,
) -> Result<(), TelephonyError> {
    let extension = find_extension(db, number)
        .await?
        .ok_or_else(|| TelephonyError::NotFound(format!("l'interno '{number}' non esiste")))?;
    let mut filter = doc! { "extension": number };
    if let Some(mac) = except {
        filter.insert("_id", doc! { "$ne": mac.as_str() });
    }
    let count = db
        .collection::<Document>(PHONES_COLLECTION)
        .count_documents(filter)
        .await?;
    if count >= u64::from(extension.max_devices) {
        return Err(TelephonyError::ExtensionFull(full_message(
            number,
            usize::try_from(count).unwrap_or(usize::MAX),
            extension.max_devices,
        )));
    }
    Ok(())
}

/// Nome del modello come nel catalogo (l'input è già validato).
fn catalog_model(input: &PhoneInput) -> String {
    find_model(input.vendor, &input.model)
        .map_or_else(|| input.model.clone(), |info| info.model.to_string())
}

/// Aggiunge un telefono all'inventario e toglie il suo MAC dai telefoni
/// sconosciuti. `NotFound` se l'interno non esiste, `ExtensionFull` se
/// l'interno è pieno, `Conflict` se il MAC è già nell'inventario.
pub async fn create_phone(db: &Database, input: &PhoneInput) -> Result<Phone, TelephonyError> {
    let mac = input.validate()?;
    if let Some(number) = &input.extension {
        ensure_room(db, number, None).await?;
    }
    let phone = Phone {
        mac: mac.clone(),
        vendor: input.vendor,
        model: catalog_model(input),
        extension: input.extension.clone(),
        transport: input.transport,
        label: input.clean_label(),
        created_at: DateTime::now(),
        last_fetch: None,
        last_refused: None,
        // Linee in più, moduli e override si salvano con il Task 4 (controlli sugli interni).
        extra_lines: Vec::new(),
        expansion_modules: 0,
        overrides: Default::default(),
        keys: None,
    };
    db.collection::<Phone>(PHONES_COLLECTION)
        .insert_one(&phone)
        .await
        .map_err(|error| {
            if is_duplicate_key_error(&error) {
                TelephonyError::Conflict(format!(
                    "Il telefono {} è già nell'inventario",
                    mac.display()
                ))
            } else {
                TelephonyError::Db(error)
            }
        })?;
    delete_unknown(db, &mac).await?;
    Ok(phone)
}

/// Cambia produttore, modello, interno, trasporto ed etichetta. Il MAC
/// dell'input deve essere `mac` (`InvalidValue` altrimenti); `NotFound` se
/// il telefono o l'interno non esistono; `ExtensionFull` se l'interno è pieno.
pub async fn update_phone(
    db: &Database,
    mac: &Mac,
    input: &PhoneInput,
) -> Result<Phone, TelephonyError> {
    if &input.validate()? != mac {
        return Err(TelephonyError::InvalidValue(
            "il MAC non si cambia".to_string(),
        ));
    }
    if let Some(number) = &input.extension {
        ensure_room(db, number, Some(mac)).await?;
    }
    let set = doc! {
        "vendor": to_bson_value(&input.vendor)?,
        "model": catalog_model(input),
        "extension": input.extension.as_deref(),
        "transport": to_bson_value(&input.transport)?,
        "label": input.clean_label(),
    };
    db.collection::<Phone>(PHONES_COLLECTION)
        .find_one_and_update(doc! { "_id": mac.as_str() }, doc! { "$set": set })
        .return_document(ReturnDocument::After)
        .await?
        .ok_or_else(|| phone_not_found(mac))
}

/// `false` se il telefono non c'era.
pub async fn delete_phone(db: &Database, mac: &Mac) -> Result<bool, TelephonyError> {
    let result = db
        .collection::<Phone>(PHONES_COLLECTION)
        .delete_one(doc! { "_id": mac.as_str() })
        .await?;
    Ok(result.deleted_count > 0)
}

pub async fn find_phone(db: &Database, mac: &Mac) -> Result<Option<Phone>, TelephonyError> {
    Ok(db
        .collection::<Phone>(PHONES_COLLECTION)
        .find_one(doc! { "_id": mac.as_str() })
        .await?)
}

async fn phones_matching(db: &Database, filter: Document) -> Result<Vec<Phone>, TelephonyError> {
    Ok(db
        .collection::<Phone>(PHONES_COLLECTION)
        .find(filter)
        .sort(doc! { "_id": 1 })
        .await?
        .try_collect()
        .await?)
}

/// Tutti i telefoni, per MAC.
pub async fn list_phones(db: &Database) -> Result<Vec<Phone>, TelephonyError> {
    phones_matching(db, doc! {}).await
}

/// Telefoni assegnati all'interno `number`, per MAC.
pub async fn phones_of_extension(
    db: &Database,
    number: &str,
) -> Result<Vec<Phone>, TelephonyError> {
    phones_matching(db, doc! { "extension": number }).await
}

/// Scrive `last_fetch` con un solo aggiornamento condizionato: solo se
/// manca, se è più vecchio di [`FETCH_WRITE_EVERY_S`] o se IP o file sono
/// cambiati. `Skipped` anche per un telefono assente.
pub async fn record_fetch(
    db: &Database,
    mac: &Mac,
    fetch: &LastFetch,
) -> Result<FetchWrite, TelephonyError> {
    let cutoff = DateTime::from_millis(fetch.at.timestamp_millis() - FETCH_WRITE_EVERY_S * 1000);
    let filter = doc! {
        "_id": mac.as_str(),
        "$or": [
            { "last_fetch": Bson::Null },
            { "last_fetch.at": { "$lte": cutoff } },
            { "last_fetch.ip": { "$ne": fetch.ip.as_str() } },
            { "last_fetch.file": { "$ne": fetch.file.as_str() } },
        ],
    };
    let before = db
        .collection::<Document>(PHONES_COLLECTION)
        .find_one_and_update(
            filter,
            doc! { "$set": { "last_fetch": to_bson_value(fetch)? } },
        )
        .projection(doc! { "last_fetch.ip": 1 })
        .return_document(ReturnDocument::Before)
        .await?;
    Ok(match before {
        None => FetchWrite::Skipped,
        Some(document) => FetchWrite::Written {
            previous_ip: document
                .get_document("last_fetch")
                .ok()
                .and_then(|last| last.get_str("ip").ok())
                .map(str::to_string),
        },
    })
}

/// Segna l'ultima richiesta rifiutata perché fuori dalle reti del tenant.
pub async fn record_refused(
    db: &Database,
    mac: &Mac,
    ip: &str,
    at: DateTime,
) -> Result<(), TelephonyError> {
    db.collection::<Document>(PHONES_COLLECTION)
        .update_one(
            doc! { "_id": mac.as_str() },
            doc! { "$set": { "last_refused": { "at": at, "ip": ip } } },
        )
        .await?;
    Ok(())
}

/// Impostazioni del tenant senza crearle (`None` se mancano).
pub async fn peek_settings(db: &Database) -> Result<Option<ProvisioningSettings>, TelephonyError> {
    Ok(db
        .collection::<ProvisioningSettings>(PROVISIONING_COLLECTION)
        .find_one(doc! { "_id": SETTINGS_ID })
        .await?)
}

/// Impostazioni del tenant; alla prima lettura le crea con un token nuovo.
/// Due prime letture simultanee vedono lo stesso token (`$setOnInsert`).
pub async fn load_settings(db: &Database) -> Result<ProvisioningSettings, TelephonyError> {
    let defaults = doc! {
        "token": generate_token(),
        "resync_min": DEFAULT_RESYNC_MIN,
        "language": "it",
        "networks": [],
    };
    match db
        .collection::<Document>(PROVISIONING_COLLECTION)
        .update_one(
            doc! { "_id": SETTINGS_ID },
            doc! { "$setOnInsert": defaults },
        )
        .upsert(true)
        .await
    {
        Ok(_) => {}
        // Un'altra prima lettura ha inserito il documento nel frattempo.
        Err(error) if is_duplicate_key_error(&error) => {}
        Err(error) => return Err(error.into()),
    }
    peek_settings(db).await?.ok_or(TelephonyError::Modified)
}

/// Salva le impostazioni del tenant; il token resta.
pub async fn save_settings(
    db: &Database,
    input: &SettingsInput,
) -> Result<ProvisioningSettings, TelephonyError> {
    input.validate()?;
    load_settings(db).await?;
    let set = doc! {
        "sip_host": input.sip_host.as_deref(),
        "resync_min": i64::from(input.resync_min),
        "language": to_bson_value(&input.language)?,
        "networks": input.networks.as_slice(),
    };
    db.collection::<ProvisioningSettings>(PROVISIONING_COLLECTION)
        .find_one_and_update(doc! { "_id": SETTINGS_ID }, doc! { "$set": set })
        .return_document(ReturnDocument::After)
        .await?
        .ok_or(TelephonyError::Modified)
}

/// Token nuovo. Con `immediate` il vecchio smette subito di valere;
/// altrimenti vale ancora [`GRACE_DAYS`] giorni da `now` (e quello prima
/// ancora è perso). `Modified` se il token cambia nel frattempo.
pub async fn rotate_token(
    db: &Database,
    immediate: bool,
    now: DateTime,
) -> Result<ProvisioningSettings, TelephonyError> {
    let current = load_settings(db).await?;
    let (previous_token, previous_until) = if immediate {
        (None, None)
    } else {
        (
            Some(current.token.clone()),
            Some(DateTime::from_millis(
                now.timestamp_millis() + GRACE_DAYS * DAY_MS,
            )),
        )
    };
    db.collection::<ProvisioningSettings>(PROVISIONING_COLLECTION)
        .find_one_and_update(
            doc! { "_id": SETTINGS_ID, "token": current.token.as_str() },
            doc! { "$set": {
                "token": generate_token(),
                "previous_token": previous_token,
                "previous_until": previous_until,
            } },
        )
        .return_document(ReturnDocument::After)
        .await?
        .ok_or(TelephonyError::Modified)
}

/// Annota la richiesta di un telefono sconosciuto (un documento per MAC);
/// oltre [`MAX_UNKNOWN`] documenti cancella i meno recenti.
pub async fn note_unknown(
    db: &Database,
    mac: &Mac,
    ip: &str,
    file: &str,
    user_agent: &str,
    now: DateTime,
) -> Result<(), TelephonyError> {
    let coll = db.collection::<Document>(UNKNOWN_COLLECTION);
    let update = doc! {
        "$setOnInsert": { "first_seen": now },
        "$set": {
            "last_seen": now,
            "ip": ip,
            "file": file,
            "user_agent": clean_user_agent(user_agent),
        },
        "$inc": { "count": 1 },
    };
    let mut attempt = 0;
    loop {
        match coll
            .update_one(doc! { "_id": mac.as_str() }, update.clone())
            .upsert(true)
            .await
        {
            Ok(_) => break,
            // Due prime richieste dello stesso MAC: la seconda aggiorna.
            Err(error) if is_duplicate_key_error(&error) && attempt == 0 => attempt += 1,
            Err(error) => return Err(error.into()),
        }
    }
    let total = coll.count_documents(doc! {}).await?;
    if total > MAX_UNKNOWN {
        let excess = i64::try_from(total - MAX_UNKNOWN).unwrap_or(i64::MAX);
        let oldest: Vec<Document> = coll
            .find(doc! {})
            .sort(doc! { "last_seen": 1 })
            .limit(excess)
            .projection(doc! { "_id": 1 })
            .await?
            .try_collect()
            .await?;
        let ids: Vec<Bson> = oldest
            .into_iter()
            .filter_map(|d| d.get("_id").cloned())
            .collect();
        coll.delete_many(doc! { "_id": { "$in": ids } }).await?;
    }
    Ok(())
}

/// Telefoni sconosciuti, dal più recente.
pub async fn list_unknown(db: &Database) -> Result<Vec<UnknownPhone>, TelephonyError> {
    Ok(db
        .collection::<UnknownPhone>(UNKNOWN_COLLECTION)
        .find(doc! {})
        .sort(doc! { "last_seen": -1 })
        .await?
        .try_collect()
        .await?)
}

/// `false` se il MAC non c'era.
pub async fn delete_unknown(db: &Database, mac: &Mac) -> Result<bool, TelephonyError> {
    let result = db
        .collection::<Document>(UNKNOWN_COLLECTION)
        .delete_one(doc! { "_id": mac.as_str() })
        .await?;
    Ok(result.deleted_count > 0)
}

/// Documento di piattaforma; il predefinito (provisioning spento) se manca.
pub async fn load_platform(control: &Database) -> Result<PlatformProvisioning, TelephonyError> {
    Ok(control
        .collection::<PlatformProvisioning>(PLATFORM_CONFIG_COLLECTION)
        .find_one(doc! { "_id": PLATFORM_DOC_ID })
        .await?
        .unwrap_or_default())
}

/// Salva il documento di piattaforma dopo averlo validato.
pub async fn save_platform(
    control: &Database,
    platform: &PlatformProvisioning,
) -> Result<(), TelephonyError> {
    platform.validate()?;
    let mut document =
        to_document(platform).map_err(|error| TelephonyError::InvalidValue(error.to_string()))?;
    document.insert("_id", PLATFORM_DOC_ID);
    control
        .collection::<Document>(PLATFORM_CONFIG_COLLECTION)
        .replace_one(doc! { "_id": PLATFORM_DOC_ID }, document)
        .upsert(true)
        .await?;
    Ok(())
}
