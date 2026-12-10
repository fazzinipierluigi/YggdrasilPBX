//! Modelli dei tasti del tenant, uno per modello di telefono (collezione
//! `phone_key_templates`, spec §7.4), e dati del tenant per validare e
//! risolvere i tasti.

use futures::TryStreamExt;
use mongodb::Database;
use mongodb::bson::{DateTime, Document, doc};
use serde::{Deserialize, Serialize};

use super::catalog::{DeviceKind, ModelInfo, Vendor};
use super::keys::{Key, KeyContext, KeyError, validate_keys};
use crate::TelephonyError;
use crate::extension::list_extensions;
use crate::parking::list_lots;
use crate::queue::QUEUES_COLLECTION;

pub const PHONE_KEY_TEMPLATES_COLLECTION: &str = "phone_key_templates";

/// Tasti del tenant per un modello di telefono.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct KeyTemplate {
    /// `"<produttore>/<modello>"`, per esempio `"yealink/T54W"`.
    #[serde(rename = "_id")]
    pub id: String,
    pub keys: Vec<Key>,
    pub updated_at: DateTime,
}

/// `_id` del modello dei tasti: produttore come nel JSON (`yealink`) e
/// modello come nel catalogo.
pub fn template_id(vendor: Vendor, model: &str) -> String {
    let vendor = match mongodb::bson::to_bson(&vendor) {
        Ok(mongodb::bson::Bson::String(name)) => name,
        _ => format!("{vendor:?}").to_lowercase(),
    };
    format!("{vendor}/{model}")
}

/// Errori di validazione dei tasti in un solo messaggio, nell'ordine dato.
pub(crate) fn key_errors_message(errors: &[KeyError]) -> String {
    errors
        .iter()
        .map(|e| {
            if e.module == 0 {
                format!("tasto {}: {}", e.index, e.message)
            } else {
                format!("modulo {}, tasto {}: {}", e.module, e.index, e.message)
            }
        })
        .collect::<Vec<_>>()
        .join("; ")
}

pub async fn get_template(
    db: &Database,
    vendor: Vendor,
    model: &str,
) -> Result<Option<KeyTemplate>, TelephonyError> {
    Ok(db
        .collection::<KeyTemplate>(PHONE_KEY_TEMPLATES_COLLECTION)
        .find_one(doc! { "_id": template_id(vendor, model) })
        .await?)
}

/// Tutti i modelli dei tasti, per `_id`.
pub async fn list_templates(db: &Database) -> Result<Vec<KeyTemplate>, TelephonyError> {
    Ok(db
        .collection::<KeyTemplate>(PHONE_KEY_TEMPLATES_COLLECTION)
        .find(doc! {})
        .sort(doc! { "_id": 1 })
        .await?
        .try_collect()
        .await?)
}

/// Salva (o sostituisce) il modello dei tasti di `model`. I tasti si
/// validano con tutti i moduli del modello; `InvalidValue` per una base DECT
/// o per tasti non validi (con l'elenco degli errori).
pub async fn put_template(
    db: &Database,
    model: &ModelInfo,
    keys: Vec<Key>,
    now: DateTime,
) -> Result<KeyTemplate, TelephonyError> {
    if model.kind == DeviceKind::DectBase {
        return Err(TelephonyError::InvalidValue(format!(
            "il {} è una base DECT: non ha tasti programmabili",
            model.model
        )));
    }
    let max_modules = model.expansion.map_or(0, |e| e.max_modules);
    let ctx = key_context(db).await?;
    let keys = validate_keys(model, max_modules, &keys, &ctx)
        .map_err(|errors| TelephonyError::InvalidValue(key_errors_message(&errors)))?;
    let template = KeyTemplate {
        id: template_id(model.vendor, model.model),
        keys,
        updated_at: now,
    };
    db.collection::<KeyTemplate>(PHONE_KEY_TEMPLATES_COLLECTION)
        .replace_one(doc! { "_id": template.id.as_str() }, &template)
        .upsert(true)
        .await?;
    Ok(template)
}

/// `false` se il modello dei tasti non c'era.
pub async fn delete_template(
    db: &Database,
    vendor: Vendor,
    model: &str,
) -> Result<bool, TelephonyError> {
    let result = db
        .collection::<KeyTemplate>(PHONE_KEY_TEMPLATES_COLLECTION)
        .delete_one(doc! { "_id": template_id(vendor, model) })
        .await?;
    Ok(result.deleted_count > 0)
}

/// Interni con il nome, slot di tutti i lotti di parcheggio e presenza di code.
pub async fn key_context(db: &Database) -> Result<KeyContext, TelephonyError> {
    let extensions = list_extensions(db)
        .await?
        .into_iter()
        .map(|e| (e.number, e.display_name))
        .collect();
    let park_slots = list_lots(db)
        .await?
        .iter()
        .filter(|lot| lot.slot_count > 0)
        .flat_map(|lot| lot.slots())
        .collect();
    let has_queues = db
        .collection::<Document>(QUEUES_COLLECTION)
        .find_one(doc! {})
        .projection(doc! { "_id": 1 })
        .await?
        .is_some();
    let directory = super::directory::store::load_directory_settings(db)
        .await?
        .enabled;
    Ok(KeyContext {
        extensions,
        park_slots,
        has_queues,
        directory,
        line_one: None,
    })
}
