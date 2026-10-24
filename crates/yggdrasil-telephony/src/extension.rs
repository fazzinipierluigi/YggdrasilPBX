use crate::error::TelephonyError;
use crate::validation::{validate_caller_id, validate_name};
use base64::Engine;
use futures::stream::TryStreamExt;
use mongodb::Database;
use mongodb::bson::{DateTime, doc};
use mongodb::options::ReturnDocument;
use rand::RngCore;
use serde::{Deserialize, Serialize};
use yggdrasil_db::is_duplicate_key_error;

pub const EXTENSIONS_COLLECTION: &str = "extensions";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Extension {
    #[serde(rename = "_id")]
    pub number: String,
    pub display_name: String,
    pub sip_username: String,
    pub sip_password: String,
    /// Numero presentato sulle chiamate in uscita; assente → quello della
    /// rotta o del trunk. Assente nei documenti creati prima della Fase 1.
    #[serde(default)]
    pub outbound_caller_id: Option<String>,
    pub created_at: DateTime,
}

fn generate_sip_password() -> String {
    let mut bytes = [0u8; 24];
    rand::rngs::OsRng.fill_bytes(&mut bytes);
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes)
}

pub async fn create_extension(
    db: &Database,
    number: &str,
    display_name: &str,
    tenant_slug: &str,
) -> Result<Extension, TelephonyError> {
    create_extension_with_caller_id(db, number, display_name, tenant_slug, None).await
}

/// Come `create_extension`, con il numero presentato in uscita. Il CallerID
/// è validato prima di scrivere: se non è valido l'interno non è creato.
pub async fn create_extension_with_caller_id(
    db: &Database,
    number: &str,
    display_name: &str,
    tenant_slug: &str,
    outbound_caller_id: Option<&str>,
) -> Result<Extension, TelephonyError> {
    // `new` è riservato (pagina di creazione della UI), come per i trunk.
    validate_name(number)?;
    if let Some(caller_id) = outbound_caller_id {
        validate_caller_id(caller_id)?;
    }
    // Interni e code condividono il context dialplan `tenant-{slug}`: lo
    // stesso numero in entrambe produrrebbe due `exten` e Asterisk terrebbe
    // solo il primo, in silenzio.
    if crate::queue::find_queue(db, number).await?.is_some() {
        return Err(TelephonyError::AlreadyExists);
    }
    let extension = Extension {
        number: number.to_string(),
        display_name: display_name.to_string(),
        sip_username: format!("{tenant_slug}-{number}"),
        sip_password: generate_sip_password(),
        outbound_caller_id: outbound_caller_id.map(str::to_string),
        created_at: DateTime::now(),
    };
    db.collection::<Extension>(EXTENSIONS_COLLECTION)
        .insert_one(extension.clone())
        .await
        .map_err(|error| {
            if is_duplicate_key_error(&error) {
                TelephonyError::AlreadyExists
            } else {
                TelephonyError::Db(error)
            }
        })?;
    Ok(extension)
}

pub async fn find_extension(
    db: &Database,
    number: &str,
) -> Result<Option<Extension>, TelephonyError> {
    Ok(db
        .collection::<Extension>(EXTENSIONS_COLLECTION)
        .find_one(doc! { "_id": number })
        .await?)
}

pub async fn list_extensions(db: &Database) -> Result<Vec<Extension>, TelephonyError> {
    let mut cursor = db
        .collection::<Extension>(EXTENSIONS_COLLECTION)
        .find(doc! {})
        .await?;
    let mut result = Vec::new();
    while let Some(extension) = cursor.try_next().await? {
        result.push(extension);
    }
    Ok(result)
}

pub async fn update_extension(
    db: &Database,
    number: &str,
    display_name: &str,
) -> Result<bool, TelephonyError> {
    let result = db
        .collection::<Extension>(EXTENSIONS_COLLECTION)
        .update_one(
            doc! { "_id": number },
            doc! { "$set": { "display_name": display_name } },
        )
        .await?;
    Ok(result.matched_count > 0)
}

/// Imposta (o toglie, con `None`) il numero presentato in uscita
/// dall'interno. `false` se l'interno non esiste.
pub async fn set_outbound_caller_id(
    db: &Database,
    number: &str,
    caller_id: Option<&str>,
) -> Result<bool, TelephonyError> {
    if let Some(caller_id) = caller_id {
        validate_caller_id(caller_id)?;
    }
    let result = db
        .collection::<Extension>(EXTENSIONS_COLLECTION)
        .update_one(
            doc! { "_id": number },
            doc! { "$set": { "outbound_caller_id": caller_id } },
        )
        .await?;
    Ok(result.matched_count > 0)
}

/// Cancella l'interno. `Conflict` se è la destinazione di una rotta in
/// entrata: il dialplan generato punterebbe a un interno inesistente.
pub async fn delete_extension(db: &Database, number: &str) -> Result<bool, TelephonyError> {
    if crate::route::destination_in_use(db, crate::route::DestinationKind::Extension, number)
        .await?
    {
        return Err(TelephonyError::Conflict(format!(
            "l'interno '{number}' è la destinazione di una rotta in entrata"
        )));
    }
    let result = db
        .collection::<Extension>(EXTENSIONS_COLLECTION)
        .delete_one(doc! { "_id": number })
        .await?;
    Ok(result.deleted_count > 0)
}

/// Sostituisce la password SIP dell'interno con una nuova, generata come in
/// creazione; username, nome e CallerID restano invariati. Restituisce
/// l'interno aggiornato (con la nuova password, da mostrare una sola volta).
/// `NotFound` se l'interno non esiste.
pub async fn regenerate_sip_password(
    db: &Database,
    number: &str,
) -> Result<Extension, TelephonyError> {
    db.collection::<Extension>(EXTENSIONS_COLLECTION)
        .find_one_and_update(
            doc! { "_id": number },
            doc! { "$set": { "sip_password": generate_sip_password() } },
        )
        .return_document(ReturnDocument::After)
        .await?
        .ok_or_else(|| TelephonyError::NotFound(format!("l'interno '{number}' non esiste")))
}
