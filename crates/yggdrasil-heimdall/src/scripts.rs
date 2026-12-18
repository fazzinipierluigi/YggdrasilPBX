//! Collezione `scripts` del tenant (spec degli script, §13, §21): forma del
//! documento e migrazione 2 (indice unico sul nome). Il CRUD, con
//! `code_sha256` e `revision` calcolati qui, arriva col passo nel motore.

use crate::runs::{INDEX_NOT_FOUND, NAMESPACE_NOT_FOUND};
use futures::future::BoxFuture;
use mongodb::bson::oid::ObjectId;
use mongodb::bson::{DateTime, Document, doc};
use mongodb::options::IndexOptions;
use mongodb::{Database, IndexModel};
use serde::{Deserialize, Serialize};
use std::fmt;
use yggdrasil_db::DbError;
use yggdrasil_wire::scripts::{CredentialGrant, ExecGrant, Language, NetworkGrant};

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
            .finish()
    }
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
