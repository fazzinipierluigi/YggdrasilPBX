//! Archivio MongoDB del provisioning: telefoni (`phones`), impostazioni del
//! tenant (`provisioning`, documento `settings`), telefoni sconosciuti
//! (`provisioning_unknown`) e documento di piattaforma
//! (`platform_config`, `_id: "provisioning"`). I modelli dei tasti sono in
//! [`super::templates`].

use futures::TryStreamExt;
use mongodb::Database;
use mongodb::bson::{Bson, DateTime, Document, doc, to_bson, to_document};
use mongodb::options::ReturnDocument;
use serde::{Deserialize, Serialize};
use yggdrasil_db::is_duplicate_key_error;

use super::catalog::{ModelInfo, find_model};
use super::keys::{Key, KeyContext, KeyKind, validate_keys};
use super::mac::Mac;
use super::model::{
    ExtraLine, LastFetch, Phone, PhoneInput, PlatformProvisioning, PlatformProvisioningExt,
    ProvisioningSettings, RefusedReason,
};
use super::templates::{key_context, key_errors_message};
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

/// Filtro dei telefoni che usano l'interno `number`, come linea 1 o come
/// linea in più.
fn extension_filter(number: &str) -> Document {
    doc! { "$or": [{ "extension": number }, { "extra_lines.extension": number }] }
}

/// `NotFound` se l'interno non esiste; `ExtensionFull` con [`full_message`] se ha
/// già `max_devices` telefoni (`except` escluso dal conteggio). Un telefono
/// conta una volta per ogni linea con l'interno (linea 1 o linee in più).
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
    let mut filter = extension_filter(number);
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

/// Linee in più con l'interno senza spazi ai lati (l'input è già validato).
fn clean_extra_lines(input: &PhoneInput) -> Vec<ExtraLine> {
    input
        .extra_lines
        .iter()
        .flatten()
        .map(|extra| ExtraLine {
            line: extra.line,
            extension: extra.extension.trim().to_string(),
        })
        .collect()
}

/// Controlla che ogni interno del telefono (linea 1 e linee in più) esista e
/// abbia posto.
async fn ensure_room_for_lines(
    db: &Database,
    input: &PhoneInput,
    except: Option<&Mac>,
) -> Result<(), TelephonyError> {
    if let Some(number) = &input.extension {
        ensure_room(db, number, except).await?;
    }
    for extra in clean_extra_lines(input) {
        ensure_room(db, &extra.extension, except).await?;
    }
    Ok(())
}

/// Quello che non ci sta sul modello `model`: linee in più, moduli e tasti
/// propri (`keys`). Vuoto se ci sta tutto (spec §7.2, cambio di modello).
fn misfits(model: &ModelInfo, input: &PhoneInput, keys: Option<&[Key]>) -> Vec<String> {
    let lines = |n: u8| {
        if n == 1 {
            "1 linea".to_string()
        } else {
            format!("{n} linee")
        }
    };
    let mut out: Vec<String> = input
        .extra_lines
        .iter()
        .flatten()
        .filter(|extra| extra.line > model.lines)
        .map(|extra| {
            format!(
                "la linea {} non esiste sul {} ({})",
                extra.line,
                model.model,
                lines(model.lines)
            )
        })
        .collect();
    let max_modules = model.expansion.map_or(0, |e| e.max_modules);
    let modules = input.expansion_modules.unwrap_or(0);
    if modules > max_modules {
        out.push(if max_modules == 0 {
            format!("il {} non ha moduli di espansione", model.model)
        } else {
            format!(
                "il {} accetta al massimo {max_modules} moduli di espansione",
                model.model
            )
        });
    }
    if let Some(keys) = keys.filter(|k| !k.is_empty()) {
        // Solo la forma (posizioni, linee, moduli): interni e slot sono
        // quelli dei tasti stessi, perché un tasto rimasto orfano non blocca
        // il cambio di modello (lo segnala la generazione).
        let mut ctx = KeyContext::default();
        for key in keys {
            match &key.kind {
                KeyKind::Blf { extension } => {
                    ctx.extensions.insert(extension.clone(), String::new());
                }
                KeyKind::Park { slot } => {
                    ctx.park_slots.insert(*slot);
                }
                _ => {}
            }
        }
        if let Err(errors) = validate_keys(model, modules.min(max_modules), keys, &ctx) {
            out.push(key_errors_message(&errors));
        }
    }
    out
}

/// Aggiunge un telefono all'inventario e toglie il suo MAC dai telefoni
/// sconosciuti. `NotFound` se l'interno di una linea non esiste,
/// `ExtensionFull` se un interno è pieno, `Conflict` se il MAC è già
/// nell'inventario. Linee in più, moduli e override assenti: i predefiniti.
pub async fn create_phone(db: &Database, input: &PhoneInput) -> Result<Phone, TelephonyError> {
    let input = input.merge_into(None);
    let mac = input.validate()?;
    ensure_room_for_lines(db, &input, None).await?;
    let phone = Phone {
        mac: mac.clone(),
        vendor: input.vendor,
        model: catalog_model(&input),
        extension: input.extension.clone(),
        transport: input.transport,
        label: input.clean_label(),
        created_at: DateTime::now(),
        last_fetch: None,
        last_refused: None,
        extra_lines: clean_extra_lines(&input),
        expansion_modules: input.expansion_modules.unwrap_or(0),
        overrides: input.overrides.clone().unwrap_or_default(),
        keys: None,
        last_directory: None,
        last_personal: None,
        secure_provisioned: false,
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

/// Cambia produttore, modello, interno, trasporto, etichetta, linee in più,
/// moduli e override. Linee in più, moduli e override assenti tengono il
/// valore salvato. Il MAC dell'input deve essere `mac` (`InvalidValue`
/// altrimenti); `NotFound` se il telefono o un interno non esistono;
/// `ExtensionFull` se un interno è pieno; `InvalidValue` con l'elenco se
/// linee, moduli o tasti propri non ci stanno sul modello (nessun taglio).
pub async fn update_phone(
    db: &Database,
    mac: &Mac,
    input: &PhoneInput,
) -> Result<Phone, TelephonyError> {
    if &Mac::parse(&input.mac)? != mac {
        return Err(TelephonyError::InvalidValue(
            "il MAC non si cambia".to_string(),
        ));
    }
    let saved = find_phone(db, mac)
        .await?
        .ok_or_else(|| phone_not_found(mac))?;
    let input = input.merge_into(Some(&saved));
    if let Some(model) = find_model(input.vendor, &input.model) {
        let problems = misfits(model, &input, saved.keys.as_deref());
        if !problems.is_empty() {
            return Err(TelephonyError::InvalidValue(problems.join("; ")));
        }
    }
    input.validate()?;
    ensure_room_for_lines(db, &input, Some(mac)).await?;
    let set = doc! {
        "vendor": to_bson_value(&input.vendor)?,
        "model": catalog_model(&input),
        "extension": input.extension.as_deref(),
        "transport": to_bson_value(&input.transport)?,
        "label": input.clean_label(),
        "extra_lines": to_bson_value(&clean_extra_lines(&input))?,
        "expansion_modules": i32::from(input.expansion_modules.unwrap_or(0)),
        "overrides": to_bson_value(&input.overrides.clone().unwrap_or_default())?,
    };
    db.collection::<Phone>(PHONES_COLLECTION)
        .find_one_and_update(doc! { "_id": mac.as_str() }, doc! { "$set": set })
        .return_document(ReturnDocument::After)
        .await?
        .ok_or_else(|| phone_not_found(mac))
}

/// Tasti propri del telefono (`Some`, anche vuoto) o modello del tenant
/// (`None`, «inherit»). `NotFound` se il telefono non esiste;
/// `InvalidValue` con l'elenco se un tasto non è valido per il modello, i
/// moduli montati o il tenant. Le etichette si salvano pulite.
pub async fn set_phone_keys(
    db: &Database,
    mac: &Mac,
    keys: Option<Vec<Key>>,
) -> Result<Phone, TelephonyError> {
    let phone = find_phone(db, mac)
        .await?
        .ok_or_else(|| phone_not_found(mac))?;
    let keys = match keys {
        None => None,
        Some(keys) => {
            let model = find_model(phone.vendor, &phone.model).ok_or_else(|| {
                TelephonyError::InvalidValue(format!(
                    "modello non in catalogo: {}",
                    super::clean_user_agent(&phone.model)
                ))
            })?;
            let ctx = key_context(db).await?;
            Some(
                validate_keys(model, phone.expansion_modules, &keys, &ctx)
                    .map_err(|errors| TelephonyError::InvalidValue(key_errors_message(&errors)))?,
            )
        }
    };
    db.collection::<Phone>(PHONES_COLLECTION)
        .find_one_and_update(
            doc! { "_id": mac.as_str() },
            doc! { "$set": { "keys": to_bson_value(&keys)? } },
        )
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

/// Telefoni con l'interno `number` sulla linea 1 o su una linea in più, per
/// MAC: li vedono il limite `max_devices` e i riferimenti (`Ref::Phone`).
pub async fn phones_of_extension(
    db: &Database,
    number: &str,
) -> Result<Vec<Phone>, TelephonyError> {
    phones_matching(db, extension_filter(number)).await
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

/// Segna che il telefono ha ricevuto un file con TLS o SRTP
/// ([`Phone::secure_provisioned`]). Il flag non si toglie mai: un solo
/// aggiornamento, che non scrive se è già vero.
pub async fn mark_secure_provisioned(db: &Database, mac: &Mac) -> Result<(), TelephonyError> {
    db.collection::<Document>(PHONES_COLLECTION)
        .update_one(
            doc! { "_id": mac.as_str(), "secure_provisioned": { "$ne": true } },
            doc! { "$set": { "secure_provisioned": true } },
        )
        .await?;
    Ok(())
}

/// Segna l'ultima richiesta rifiutata, con il motivo (`None`: fuori dalle
/// reti del tenant, come prima del SIP su TLS).
pub async fn record_refused(
    db: &Database,
    mac: &Mac,
    ip: &str,
    reason: Option<RefusedReason>,
    at: DateTime,
) -> Result<(), TelephonyError> {
    db.collection::<Document>(PHONES_COLLECTION)
        .update_one(
            doc! { "_id": mac.as_str() },
            doc! { "$set": { "last_refused": {
                "at": at,
                "ip": ip,
                "reason": to_bson_value(&reason)?,
            } } },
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

/// Salva le impostazioni del tenant; il token resta. `timezone`,
/// `time_format` e `ringtone` assenti tengono il salvato; `timezone` vuoto
/// toglie il campo (torna il fuso del tenant). `time_format` non torna più
/// «non impostato»: si sceglie 24 o 12 ore (spec, Ruling 19).
pub async fn save_settings(
    db: &Database,
    input: &SettingsInput,
) -> Result<ProvisioningSettings, TelephonyError> {
    input.validate()?;
    load_settings(db).await?;
    let mut set = doc! {
        "sip_host": input.sip_host.as_deref(),
        "resync_min": i64::from(input.resync_min),
        "language": to_bson_value(&input.language)?,
        "networks": input.networks.as_slice(),
    };
    let mut update = Document::new();
    match input.timezone.as_deref() {
        None => {}
        Some("") => {
            update.insert("$unset", doc! { "timezone": "" });
        }
        Some(zone) => {
            set.insert("timezone", zone);
        }
    }
    if let Some(format) = &input.time_format {
        set.insert("time_format", to_bson_value(format)?);
    }
    if let Some(ringtone) = &input.ringtone {
        set.insert("ringtone", to_bson_value(ringtone)?);
    }
    update.insert("$set", set);
    db.collection::<ProvisioningSettings>(PROVISIONING_COLLECTION)
        .find_one_and_update(doc! { "_id": SETTINGS_ID }, update)
        .return_document(ReturnDocument::After)
        .await?
        .ok_or(TelephonyError::Modified)
}

/// Toglie il formato dell'ora dalle impostazioni: il file del telefono non lo
/// scrive più (`PATCH` della v1 con `time_format: null`). `save_settings` non
/// lo azzera mai; il resto delle impostazioni resta com'è.
pub async fn clear_time_format(db: &Database) -> Result<ProvisioningSettings, TelephonyError> {
    load_settings(db).await?;
    db.collection::<ProvisioningSettings>(PROVISIONING_COLLECTION)
        .find_one_and_update(
            doc! { "_id": SETTINGS_ID },
            doc! { "$unset": { "time_format": "" } },
        )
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

/// Regole del trasporto di un telefono (spec §10.1): `tls` chiede il TLS
/// della piattaforma acceso, e `tls` o una linea cifrata un modello con
/// `secure_sip`. `line_encryptions` sono le cifrature degli interni delle
/// linee.
pub fn check_phone_transport(
    model: &ModelInfo,
    transport: super::catalog::Transport,
    line_encryptions: &[crate::sip_tls::Encryption],
    tls_enabled: bool,
) -> Result<(), TelephonyError> {
    let tls = transport == super::catalog::Transport::Tls;
    if tls && !tls_enabled {
        return Err(TelephonyError::InvalidValue(
            crate::extension::ENCRYPTION_OFF_MESSAGE.to_string(),
        ));
    }
    if (tls || line_encryptions.iter().any(|e| e.requires_tls())) && !model.secure_sip {
        return Err(TelephonyError::InvalidValue(
            "Questo modello non supporta il SIP cifrato".to_string(),
        ));
    }
    Ok(())
}
