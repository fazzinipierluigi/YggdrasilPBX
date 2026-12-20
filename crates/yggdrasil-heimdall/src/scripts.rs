//! Collezione `scripts` del tenant (spec degli script, §13, §21): forma del
//! documento, migrazione 2 (indice unico sul nome) e CRUD, con
//! `code_sha256` e `revision` calcolati qui. Campi, permessi, segreti e
//! sintassi si validano nel servizio; i riferimenti dai passi (`in_use`) li
//! controlla telephony prima di [`delete_script`].

use crate::limits::MAX_SCRIPTS_PER_TENANT;
use crate::runs::{INDEX_NOT_FOUND, NAMESPACE_NOT_FOUND};
use futures::TryStreamExt;
use futures::future::BoxFuture;
use mongodb::bson::oid::ObjectId;
use mongodb::bson::{DateTime, Document, doc};
use mongodb::options::IndexOptions;
use mongodb::{Collection, Database, IndexModel};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fmt;
use yggdrasil_db::{DbError, collect_sorted, is_duplicate_key_error};
use yggdrasil_wire::scripts::{CredentialGrant, DatabaseGrant, ExecGrant, Language, NetworkGrant};

pub const SCRIPTS_COLLECTION: &str = "scripts";
/// Indice unico sul nome (nome predefinito di MongoDB).
pub const SCRIPTS_NAME_INDEX: &str = "name_1";

/// Il documento di `scripts`. `Debug` scritto a mano: mai il codice (né nel
/// log né negli errori).
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Script {
    #[serde(rename = "_id")]
    pub id: ObjectId,
    pub name: String,
    #[serde(default)]
    pub description: String,
    pub language: Language,
    pub code: String,
    /// SHA-256 esadecimale dei byte esatti di `code`.
    pub code_sha256: String,
    /// +1 a ogni modifica di `code`.
    pub revision: u32,
    #[serde(default)]
    pub network: Vec<NetworkGrant>,
    #[serde(default)]
    pub credentials: Vec<CredentialGrant>,
    #[serde(default)]
    pub exec: Vec<ExecGrant>,
    /// Permessi di database (pezzo 6): assente nei documenti precedenti.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub databases: Vec<DatabaseGrant>,
    /// Il codice è stato salvato senza la verifica della sintassi (limitatore
    /// pieno o isolamento non disponibile): il dettaglio lo segnala.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub unchecked: bool,
    pub created_at: DateTime,
    pub updated_at: DateTime,
    pub updated_by: String,
}

impl fmt::Debug for Script {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Script")
            .field("id", &self.id)
            .field("name", &self.name)
            .field("language", &self.language)
            .field("code", &format_args!("<{} byte>", self.code.len()))
            .field("revision", &self.revision)
            .field("network", &self.network.len())
            .field("credentials", &self.credentials.len())
            .field("exec", &self.exec.len())
            .field("databases", &self.databases.len())
            .finish()
    }
}

/// Uno script senza `code` (proiezione di [`list_script_heads`]).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ScriptHead {
    #[serde(rename = "_id")]
    pub id: ObjectId,
    pub name: String,
    #[serde(default)]
    pub description: String,
    pub language: Language,
    /// Impronta del codice: serve a trovare lo stato delle richieste `exec`
    /// della coppia corrente senza caricare il codice.
    #[serde(default)]
    pub code_sha256: String,
    pub revision: u32,
    #[serde(default)]
    pub network: Vec<NetworkGrant>,
    #[serde(default)]
    pub credentials: Vec<CredentialGrant>,
    #[serde(default)]
    pub exec: Vec<ExecGrant>,
    #[serde(default)]
    pub databases: Vec<DatabaseGrant>,
    pub updated_at: DateTime,
}

/// I campi di uno script scelti da chi lo scrive: `id`, `code_sha256`,
/// `revision` e date li decide [`create_script`] o [`update_script`].
/// `Debug` scritto a mano: mai il codice.
#[derive(Clone, PartialEq, Eq)]
pub struct ScriptDraft {
    pub name: String,
    pub description: String,
    pub language: Language,
    pub code: String,
    pub network: Vec<NetworkGrant>,
    pub credentials: Vec<CredentialGrant>,
    pub exec: Vec<ExecGrant>,
    pub databases: Vec<DatabaseGrant>,
    /// Salvato senza la verifica della sintassi.
    pub unchecked: bool,
}

impl fmt::Debug for ScriptDraft {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ScriptDraft")
            .field("name", &self.name)
            .field("language", &self.language)
            .field("code", &format_args!("<{} byte>", self.code.len()))
            .field("network", &self.network.len())
            .field("credentials", &self.credentials.len())
            .field("exec", &self.exec.len())
            .field("databases", &self.databases.len())
            .finish()
    }
}

/// Errore del CRUD degli script. Il testo è nostro: quello di MongoDB resta
/// in [`DbError`], che il servizio annota a livello `debug`.
#[derive(Debug)]
pub enum ScriptsError {
    /// Un altro script del tenant ha già questo nome.
    NameTaken,
    /// Il tenant ha già [`MAX_SCRIPTS_PER_TENANT`] script.
    Limit,
    /// Lo script è cambiato fra la lettura e la scrittura: la modifica non
    /// è applicata.
    Modified,
    Db(DbError),
}

impl fmt::Display for ScriptsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ScriptsError::NameTaken => f.write_str("esiste già uno script con questo nome"),
            ScriptsError::Limit => write!(f, "al più {MAX_SCRIPTS_PER_TENANT} script per tenant"),
            ScriptsError::Modified => f.write_str("lo script è cambiato nel frattempo"),
            ScriptsError::Db(_) => f.write_str("errore del database degli script"),
        }
    }
}

impl std::error::Error for ScriptsError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            ScriptsError::Db(error) => Some(error),
            ScriptsError::NameTaken | ScriptsError::Limit | ScriptsError::Modified => None,
        }
    }
}

impl From<DbError> for ScriptsError {
    fn from(error: DbError) -> ScriptsError {
        ScriptsError::Db(error)
    }
}

impl From<mongodb::error::Error> for ScriptsError {
    fn from(error: mongodb::error::Error) -> ScriptsError {
        if is_duplicate_key_error(&error) {
            ScriptsError::NameTaken
        } else {
            ScriptsError::Db(error.into())
        }
    }
}

fn scripts(db: &Database) -> Collection<Script> {
    db.collection::<Script>(SCRIPTS_COLLECTION)
}

/// SHA-256 esadecimale (minuscolo) dei byte esatti di `code`.
pub fn code_sha256(code: &str) -> String {
    Sha256::digest(code.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// Lo script con `_id` uguale a `id`, se c'è.
pub async fn find_script(db: &Database, id: &ObjectId) -> Result<Option<Script>, DbError> {
    Ok(scripts(db).find_one(doc! { "_id": id }).await?)
}

/// Lo script di nome `name`, se c'è.
pub async fn find_script_by_name(db: &Database, name: &str) -> Result<Option<Script>, DbError> {
    Ok(scripts(db).find_one(doc! { "name": name }).await?)
}

/// Gli script del tenant per nome.
pub async fn list_scripts(db: &Database) -> Result<Vec<Script>, DbError> {
    Ok(collect_sorted(&scripts(db), doc! {}, doc! { "name": 1 }).await?)
}

/// Le teste degli script (tutto salvo `code`) che rispondono a `filter`, per
/// nome: elenchi e ricerche senza caricare il codice.
pub async fn list_script_heads(
    db: &Database,
    filter: Document,
) -> Result<Vec<ScriptHead>, DbError> {
    Ok(db
        .collection::<ScriptHead>(SCRIPTS_COLLECTION)
        .find(filter)
        .projection(doc! { "code": 0 })
        .sort(doc! { "name": 1 })
        .await?
        .try_collect()
        .await?)
}

/// Quanti script ha il tenant.
pub async fn count_scripts(db: &Database) -> Result<u64, DbError> {
    Ok(scripts(db).count_documents(doc! {}).await?)
}

/// Crea lo script con revisione 1. `Limit` oltre
/// [`MAX_SCRIPTS_PER_TENANT`]; `NameTaken` se il nome c'è già (indice unico
/// della migrazione 2).
pub async fn create_script(
    db: &Database,
    draft: &ScriptDraft,
    by: &str,
) -> Result<Script, ScriptsError> {
    if count_scripts(db).await? >= MAX_SCRIPTS_PER_TENANT as u64 {
        return Err(ScriptsError::Limit);
    }
    let now = DateTime::now();
    let script = Script {
        id: ObjectId::new(),
        name: draft.name.clone(),
        description: draft.description.clone(),
        language: draft.language,
        code: draft.code.clone(),
        code_sha256: code_sha256(&draft.code),
        revision: 1,
        network: draft.network.clone(),
        credentials: draft.credentials.clone(),
        exec: draft.exec.clone(),
        databases: draft.databases.clone(),
        unchecked: draft.unchecked,
        created_at: now,
        updated_at: now,
        updated_by: by.to_string(),
    };
    scripts(db).insert_one(&script).await?;
    Ok(script)
}

/// Sostituisce i campi di `draft` nello script `id`: la revisione sale di
/// uno solo se `code` cambia (byte esatti), `created_at` resta. `None` se lo
/// script non c'è; `NameTaken` se il nome nuovo è di un altro script;
/// `Modified` se cambia mentre si scrive (vedi [`update_script_from`]).
pub async fn update_script(
    db: &Database,
    id: &ObjectId,
    draft: &ScriptDraft,
    by: &str,
) -> Result<Option<Script>, ScriptsError> {
    let Some(current) = find_script(db, id).await? else {
        return Ok(None);
    };
    update_script_from(db, &current, draft, by).await
}

/// Come [`update_script`], a partire da `current` già letto. La scrittura
/// vale solo se lo script è ancora quello letto (stessi revisione, impronta
/// e data di modifica): due modifiche insieme non danno mai la stessa
/// revisione a due codici diversi. Altrimenti `Modified` (o `None` se nel
/// frattempo è sparito).
pub async fn update_script_from(
    db: &Database,
    current: &Script,
    draft: &ScriptDraft,
    by: &str,
) -> Result<Option<Script>, ScriptsError> {
    let code_changed = current.code != draft.code;
    let mut updated_at = DateTime::now();
    if updated_at <= current.updated_at {
        updated_at = DateTime::from_millis(current.updated_at.timestamp_millis().saturating_add(1));
    }
    let script = Script {
        id: current.id,
        name: draft.name.clone(),
        description: draft.description.clone(),
        language: draft.language,
        code: draft.code.clone(),
        code_sha256: code_sha256(&draft.code),
        revision: if code_changed {
            current.revision.saturating_add(1)
        } else {
            current.revision
        },
        network: draft.network.clone(),
        credentials: draft.credentials.clone(),
        exec: draft.exec.clone(),
        databases: draft.databases.clone(),
        unchecked: draft.unchecked,
        created_at: current.created_at,
        updated_at,
        updated_by: by.to_string(),
    };
    let filter = doc! {
        "_id": current.id,
        "revision": i64::from(current.revision),
        "code_sha256": &current.code_sha256,
        "updated_at": current.updated_at,
    };
    let result = scripts(db).replace_one(filter, &script).await?;
    if result.matched_count > 0 {
        return Ok(Some(script));
    }
    if find_script(db, &current.id).await?.is_some() {
        return Err(ScriptsError::Modified);
    }
    Ok(None)
}

/// Cancella lo script; `false` se non c'è. Chi lo usa (`in_use`) lo
/// controlla il servizio prima, con i riferimenti di telephony.
pub async fn delete_script(db: &Database, id: &ObjectId) -> Result<bool, DbError> {
    let result = scripts(db).delete_one(doc! { "_id": id }).await?;
    Ok(result.deleted_count > 0)
}

/// Migrazione 2: indice unico su `name`.
pub(crate) fn scripts_index_up(db: &Database) -> BoxFuture<'_, Result<(), DbError>> {
    Box::pin(async move {
        db.collection::<Document>(SCRIPTS_COLLECTION)
            .create_index(
                IndexModel::builder()
                    .keys(doc! { "name": 1 })
                    .options(
                        IndexOptions::builder()
                            .name(SCRIPTS_NAME_INDEX.to_string())
                            .unique(true)
                            .build(),
                    )
                    .build(),
            )
            .await?;
        Ok(())
    })
}

/// Toglie l'indice; i documenti restano. Un indice o una collezione che non
/// ci sono non sono un errore.
pub(crate) fn scripts_index_down(db: &Database) -> BoxFuture<'_, Result<(), DbError>> {
    Box::pin(async move {
        match db
            .collection::<Document>(SCRIPTS_COLLECTION)
            .drop_index(SCRIPTS_NAME_INDEX)
            .await
        {
            Ok(()) => Ok(()),
            Err(error)
                if matches!(
                    error.kind.as_ref(),
                    mongodb::error::ErrorKind::Command(command)
                        if command.code == NAMESPACE_NOT_FOUND || command.code == INDEX_NOT_FOUND
                ) =>
            {
                Ok(())
            }
            Err(error) => Err(error.into()),
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use mongodb::bson;

    /// Il documento va su BSON e torna uguale; `Debug` non mostra il codice.
    #[test]
    fn script_document_roundtrip_and_debug_hides_code() {
        let script = Script {
            id: ObjectId::new(),
            name: "crm_moroso".into(),
            description: String::new(),
            language: Language::Javascript,
            code: "function main() { return 'codice-riservato'; }".into(),
            code_sha256: "ab".repeat(32),
            revision: 1,
            network: vec![],
            credentials: vec![],
            exec: vec![],
            databases: vec![],
            unchecked: false,
            created_at: DateTime::from_millis(1_700_000_000_000),
            updated_at: DateTime::from_millis(1_700_000_000_000),
            updated_by: "mario".into(),
        };
        let document = bson::to_document(&script).unwrap();
        assert_eq!(document.get_str("language").unwrap(), "javascript");
        let back: Script = bson::from_document(document).unwrap();
        assert_eq!(back, script);
        let text = format!("{script:?}");
        assert!(!text.contains("codice-riservato"), "{text}");
        assert!(text.contains("crm_moroso"), "{text}");
    }
}
