//! File personalizzati dei telefoni nel database del tenant (collezione
//! `phone_file_templates`) e scelte dei firmware (documento `firmware` di
//! `provisioning`), spec §7.1, §7.2.

use std::collections::BTreeMap;
use std::fmt;

use futures::TryStreamExt;
use mongodb::Database;
use mongodb::bson::{Bson, DateTime, Document, doc, to_bson};
use mongodb::options::ReturnDocument;
use serde::{Deserialize, Serialize};
use yggdrasil_db::is_duplicate_key_error;

use super::catalog::{ModelInfo, Vendor};
use super::custom::{MAX_SOURCE, TemplateMode};
use super::firmware::{FirmwareChoice, validate_version};
use super::mac::Mac;
use super::store::PROVISIONING_COLLECTION;
use super::templates::template_id;
use crate::TelephonyError;

/// Collezione dei file personalizzati (inclusa nel backup).
pub const PHONE_FILE_TEMPLATES_COLLECTION: &str = "phone_file_templates";
/// `_id` del documento delle scelte dei firmware nella collezione `provisioning`.
pub const FIRMWARE_DOC_ID: &str = "firmware";

/// File personalizzato di un modello, `_id` `"<vendor>/<modello>"`.
#[derive(Clone, Serialize, Deserialize)]
pub struct FileTemplate {
    #[serde(rename = "_id")]
    pub id: String,
    pub mode: TemplateMode,
    pub source: String,
    pub updated_at: DateTime,
    pub updated_by: String,
    /// Ultimo errore di rendering su un telefono vero, già ripulito dai segreti.
    #[serde(default)]
    pub last_error: Option<TemplateFailure>,
}

// La sorgente del template è un segreto del tenant: nei log solo la lunghezza.
impl fmt::Debug for FileTemplate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FileTemplate")
            .field("id", &self.id)
            .field("mode", &self.mode)
            .field("source_len", &self.source.len())
            .field("updated_at", &self.updated_at)
            .field("updated_by", &self.updated_by)
            .field("last_error", &self.last_error)
            .finish()
    }
}

/// Errore di rendering su un telefono: quando, quale MAC, il messaggio
/// ripulito con [`super::custom::redact`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TemplateFailure {
    pub at: DateTime,
    pub mac: String,
    pub message: String,
}

/// Scelte dei firmware del tenant (`"<vendor>/<modello>"` → scelta); chiave
/// assente: «come la piattaforma».
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FirmwareChoices {
    #[serde(default)]
    pub choices: BTreeMap<String, FirmwareChoice>,
}

/// Al massimo una scrittura di `last_error` al minuto per template, salvo
/// che cambi il messaggio (spec §8.7).
const FAILURE_WRITE_EVERY_MS: i64 = 60_000;

/// File personalizzato di un modello; `None` se il tenant non ne ha.
pub async fn get_file_template(
    db: &Database,
    vendor: Vendor,
    model: &str,
) -> Result<Option<FileTemplate>, TelephonyError> {
    Ok(db
        .collection::<FileTemplate>(PHONE_FILE_TEMPLATES_COLLECTION)
        .find_one(doc! { "_id": template_id(vendor, model) })
        .await?)
}

/// Tutti i file personalizzati, per `_id`.
pub async fn list_file_templates(db: &Database) -> Result<Vec<FileTemplate>, TelephonyError> {
    Ok(db
        .collection::<FileTemplate>(PHONE_FILE_TEMPLATES_COLLECTION)
        .find(doc! {})
        .sort(doc! { "_id": 1 })
        .await?
        .try_collect()
        .await?)
}

/// Salva (o sostituisce) il file personalizzato di `model` e azzera
/// `last_error`. Controlla solo la forma della sorgente (al massimo
/// [`MAX_SOURCE`] byte, niente `\0`): la validazione con il rendering è del
/// chiamante.
pub async fn put_file_template(
    db: &Database,
    model: &ModelInfo,
    mode: TemplateMode,
    source: &str,
    user: &str,
    now: DateTime,
) -> Result<FileTemplate, TelephonyError> {
    if source.len() > MAX_SOURCE {
        return Err(TelephonyError::InvalidValue(format!(
            "il file personalizzato supera i {} KiB",
            MAX_SOURCE / 1024
        )));
    }
    if source.contains('\0') {
        return Err(TelephonyError::InvalidValue(
            "il file personalizzato contiene il carattere nullo".to_string(),
        ));
    }
    let template = FileTemplate {
        id: template_id(model.vendor, model.model),
        mode,
        source: source.to_string(),
        updated_at: now,
        updated_by: user.to_string(),
        last_error: None,
    };
    db.collection::<FileTemplate>(PHONE_FILE_TEMPLATES_COLLECTION)
        .replace_one(doc! { "_id": template.id.as_str() }, &template)
        .upsert(true)
        .await?;
    Ok(template)
}

/// `false` se il file personalizzato non c'era.
pub async fn delete_file_template(
    db: &Database,
    vendor: Vendor,
    model: &str,
) -> Result<bool, TelephonyError> {
    let result = db
        .collection::<Document>(PHONE_FILE_TEMPLATES_COLLECTION)
        .delete_one(doc! { "_id": template_id(vendor, model) })
        .await?;
    Ok(result.deleted_count > 0)
}

/// Registra l'errore di rendering su un telefono vero (`message` già
/// ripulito dai segreti) con un solo aggiornamento condizionato: scrive se
/// `last_error` manca, se il messaggio cambia o se l'ultimo ha almeno un
/// minuto, e solo se il template è ancora la versione resa (`updated_at`):
/// un rendering della versione vecchia finito dopo un salvataggio non
/// riscrive l'errore che il salvataggio ha azzerato. `true` se ha scritto;
/// `false` anche per un template assente o cambiato.
pub async fn record_template_failure(
    db: &Database,
    id: &str,
    updated_at: DateTime,
    mac: &Mac,
    message: &str,
    now: DateTime,
) -> Result<bool, TelephonyError> {
    let cutoff = DateTime::from_millis(now.timestamp_millis() - FAILURE_WRITE_EVERY_MS);
    let filter = doc! {
        "_id": id,
        "updated_at": updated_at,
        "$or": [
            { "last_error": Bson::Null },
            { "last_error.message": { "$ne": message } },
            { "last_error.at": { "$lte": cutoff } },
        ],
    };
    let failure = TemplateFailure {
        at: now,
        mac: mac.as_str().to_string(),
        message: message.to_string(),
    };
    let failure =
        to_bson(&failure).map_err(|error| TelephonyError::InvalidValue(error.to_string()))?;
    let result = db
        .collection::<Document>(PHONE_FILE_TEMPLATES_COLLECTION)
        .update_one(filter, doc! { "$set": { "last_error": failure } })
        .await?;
    Ok(result.modified_count > 0)
}

/// Toglie `last_error` dopo un rendering riuscito sul telefono `mac`, se
/// l'errore è proprio di quel telefono e il template è ancora la versione
/// resa (`updated_at`). `true` se ha scritto.
pub async fn clear_template_failure(
    db: &Database,
    id: &str,
    updated_at: DateTime,
    mac: &Mac,
) -> Result<bool, TelephonyError> {
    let result = db
        .collection::<Document>(PHONE_FILE_TEMPLATES_COLLECTION)
        .update_one(
            doc! { "_id": id, "updated_at": updated_at, "last_error.mac": mac.as_str() },
            doc! { "$set": { "last_error": Bson::Null } },
        )
        .await?;
    Ok(result.modified_count > 0)
}

/// Scelte dei firmware del tenant; documento assente: nessuna scelta.
pub async fn get_firmware_choices(db: &Database) -> Result<FirmwareChoices, TelephonyError> {
    Ok(db
        .collection::<FirmwareChoices>(PROVISIONING_COLLECTION)
        .find_one(doc! { "_id": FIRMWARE_DOC_ID })
        .await?
        .unwrap_or_default())
}

/// Scrive la scelta del tenant per `model`; `None` («come la piattaforma»)
/// toglie la chiave. Tocca solo la chiave del modello nel documento
/// `firmware`, mai `settings`. La versione si controlla nella forma; la sua
/// presenza nella libreria è del chiamante.
pub async fn set_firmware_choice(
    db: &Database,
    model: &ModelInfo,
    choice: Option<FirmwareChoice>,
) -> Result<FirmwareChoices, TelephonyError> {
    let path = format!("choices.{}", template_id(model.vendor, model.model));
    let update = match &choice {
        Some(choice) => {
            if let FirmwareChoice::Version { version } = choice {
                validate_version(version)
                    .map_err(|error| TelephonyError::InvalidValue(error.message))?;
            }
            let value =
                to_bson(choice).map_err(|error| TelephonyError::InvalidValue(error.to_string()))?;
            doc! { "$set": { path: value } }
        }
        None => doc! { "$unset": { path: "" } },
    };
    let coll = db.collection::<FirmwareChoices>(PROVISIONING_COLLECTION);
    let mut attempt = 0;
    loop {
        match coll
            .find_one_and_update(doc! { "_id": FIRMWARE_DOC_ID }, update.clone())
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

#[cfg(test)]
mod tests {
    use super::*;
    use mongodb::bson::DateTime;

    #[test]
    fn file_template_debug_hides_source() {
        let template = FileTemplate {
            id: "yealink/T54W".into(),
            mode: TemplateMode::Extra,
            source: "# sorgente-segreta {{ lines[0].password }}".into(),
            updated_at: DateTime::from_millis(0),
            updated_by: "u1".into(),
            last_error: Some(TemplateFailure {
                at: DateTime::from_millis(0),
                mac: "805ec0aa1601".into(),
                message: "riga 1: errore".into(),
            }),
        };
        for text in [format!("{template:?}"), format!("{template:#?}")] {
            assert!(!text.contains("sorgente-segreta"), "{text}");
            assert!(text.contains(&template.source.len().to_string()), "{text}");
            assert!(text.contains("yealink/T54W"), "{text}");
        }
        let document = mongodb::bson::to_document(&template).unwrap();
        assert_eq!(document.get_str("_id").unwrap(), "yealink/T54W");
        assert_eq!(document.get_str("mode").unwrap(), "extra");
    }

    #[test]
    fn firmware_choices_shape() {
        let choices: FirmwareChoices = serde_json::from_value(serde_json::json!({
            "choices": {
                "yealink/T54W": {"type": "version", "version": "96.86.0.70"},
                "snom/D785": {"type": "off"}
            }
        }))
        .unwrap();
        assert_eq!(choices.choices.len(), 2);
        assert_eq!(
            choices.choices.get("snom/D785"),
            Some(&crate::provisioning::FirmwareChoice::Off)
        );
        let empty: FirmwareChoices = serde_json::from_value(serde_json::json!({})).unwrap();
        assert!(empty.choices.is_empty());
        assert_eq!(PHONE_FILE_TEMPLATES_COLLECTION, "phone_file_templates");
        assert_eq!(FIRMWARE_DOC_ID, "firmware");
    }
}
