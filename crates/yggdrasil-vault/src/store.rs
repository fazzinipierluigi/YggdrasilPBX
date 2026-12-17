//! Collezione `vault_secrets` del tenant: documento, tipi e migrazioni
//! (spec §7-§8).

use crate::crypto::{NONCE_LEN, Sealed};
use futures::future::BoxFuture;
use mongodb::bson::spec::BinarySubtype;
use mongodb::bson::{Binary, DateTime, Document, doc, oid::ObjectId};
use mongodb::options::IndexOptions;
use mongodb::{Database, IndexModel};
use serde::{Deserialize, Serialize};
use yggdrasil_db::{DbError, MigrationSet, MigrationStep};

pub const VAULT_SECRETS_COLLECTION: &str = "vault_secrets";

/// Indice unico sul nome senza distinzione di maiuscole.
pub const NAME_INDEX: &str = "name_lower_1";

/// Indice dell'elenco, dal più recente.
pub const LIST_INDEX: &str = "created_at_-1__id_-1";

/// Tipo di segreto (spec §7.1, Ruling 2). Non si cambia dopo la creazione.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SecretKind {
    Token,
    Basic,
    Database,
}

impl SecretKind {
    pub const ALL: [SecretKind; 3] = [SecretKind::Token, SecretKind::Basic, SecretKind::Database];

    /// Codice del tipo nella v1 e nel documento.
    pub fn as_str(self) -> &'static str {
        match self {
            SecretKind::Token => "token",
            SecretKind::Basic => "basic",
            SecretKind::Database => "database",
        }
    }

    /// Nome italiano del tipo, per il pannello e la TUI.
    pub fn label_it(self) -> &'static str {
        match self {
            SecretKind::Token => "Token",
            SecretKind::Basic => "Utente e password",
            SecretKind::Database => "Database",
        }
    }

    /// Il tipo con questo codice, se esiste.
    pub fn parse(code: &str) -> Option<SecretKind> {
        SecretKind::ALL
            .into_iter()
            .find(|kind| kind.as_str() == code)
    }
}

/// Il campo `value` del documento: il valore cifrato.
#[derive(Clone, Serialize, Deserialize)]
pub struct StoredValue {
    pub v: u32,
    pub key_version: u32,
    pub nonce: Binary,
    pub ciphertext: Binary,
}

impl StoredValue {
    pub fn from_sealed(sealed: &Sealed) -> StoredValue {
        let binary = |bytes: &[u8]| Binary {
            subtype: BinarySubtype::Generic,
            bytes: bytes.to_vec(),
        };
        StoredValue {
            v: sealed.v,
            key_version: sealed.key_version,
            nonce: binary(&sealed.nonce),
            ciphertext: binary(&sealed.ciphertext),
        }
    }

    /// `None` se il nonce non è di 24 byte: il valore non è decifrabile.
    pub fn to_sealed(&self) -> Option<Sealed> {
        let nonce: [u8; NONCE_LEN] = self.nonce.bytes.as_slice().try_into().ok()?;
        Some(Sealed {
            v: self.v,
            key_version: self.key_version,
            nonce,
            ciphertext: self.ciphertext.bytes.clone(),
        })
    }
}

/// Documento di `vault_secrets`.
#[derive(Clone, Serialize, Deserialize)]
pub struct SecretDoc {
    #[serde(rename = "_id")]
    pub id: ObjectId,
    pub name: String,
    pub name_lower: String,
    pub description: String,
    pub kind: SecretKind,
    #[serde(default)]
    pub username: Option<String>,
    pub value: StoredValue,
    pub value_hint: String,
    pub value_updated_at: DateTime,
    pub created_at: DateTime,
    pub updated_at: DateTime,
}

impl std::fmt::Debug for SecretDoc {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SecretDoc")
            .field("id", &self.id)
            .field("name", &self.name)
            .field("kind", &self.kind)
            .field("value", &"***")
            .finish_non_exhaustive()
    }
}

fn create_indexes(db: &Database) -> BoxFuture<'_, Result<(), DbError>> {
    Box::pin(async move {
        let secrets = db.collection::<Document>(VAULT_SECRETS_COLLECTION);
        secrets
            .create_index(
                IndexModel::builder()
                    .keys(doc! { "name_lower": 1 })
                    .options(
                        IndexOptions::builder()
                            .name(NAME_INDEX.to_string())
                            .unique(true)
                            .build(),
                    )
                    .build(),
            )
            .await?;
        secrets
            .create_index(
                IndexModel::builder()
                    .keys(doc! { "created_at": -1, "_id": -1 })
                    .options(IndexOptions::builder().name(LIST_INDEX.to_string()).build())
                    .build(),
            )
            .await?;
        Ok(())
    })
}

/// Toglie i due indici; i documenti restano.
fn drop_indexes(db: &Database) -> BoxFuture<'_, Result<(), DbError>> {
    Box::pin(async move {
        let secrets = db.collection::<Document>(VAULT_SECRETS_COLLECTION);
        for name in [NAME_INDEX, LIST_INDEX] {
            secrets.drop_index(name).await?;
        }
        Ok(())
    })
}

pub const VAULT_MIGRATIONS: MigrationSet = MigrationSet {
    owner: "yggdrasil-vault",
    steps: &[MigrationStep {
        version: 1,
        description: "indici del portafoglio credenziali",
        up: create_indexes,
        down: drop_indexes,
    }],
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds_have_codes_and_italian_labels() {
        let got: Vec<_> = SecretKind::ALL
            .iter()
            .map(|kind| (kind.as_str(), kind.label_it()))
            .collect();
        assert_eq!(
            got,
            vec![
                ("token", "Token"),
                ("basic", "Utente e password"),
                ("database", "Database"),
            ]
        );
        for kind in SecretKind::ALL {
            assert_eq!(SecretKind::parse(kind.as_str()), Some(kind));
            assert_eq!(
                mongodb::bson::to_bson(&kind).unwrap(),
                mongodb::bson::Bson::String(kind.as_str().to_string())
            );
        }
        assert_eq!(SecretKind::parse("Token"), None);
        assert_eq!(SecretKind::parse("altro"), None);
    }

    #[test]
    fn stored_value_roundtrips_through_bson() {
        let sealed = Sealed {
            v: 1,
            key_version: 1,
            nonce: [4u8; NONCE_LEN],
            ciphertext: vec![1, 2, 3],
        };
        let stored = StoredValue::from_sealed(&sealed);
        let bson = mongodb::bson::to_document(&stored).unwrap();
        let back: StoredValue = mongodb::bson::from_document(bson).unwrap();
        assert_eq!(back.to_sealed(), Some(sealed));

        let mut bad = StoredValue::from_sealed(&Sealed {
            v: 1,
            key_version: 1,
            nonce: [0u8; NONCE_LEN],
            ciphertext: vec![],
        });
        bad.nonce.bytes.pop();
        assert_eq!(bad.to_sealed(), None);
    }

    #[test]
    fn migrations_are_version_one_of_the_vault() {
        assert_eq!(VAULT_MIGRATIONS.owner, "yggdrasil-vault");
        assert_eq!(VAULT_MIGRATIONS.steps.len(), 1);
        assert_eq!(VAULT_MIGRATIONS.steps[0].version, 1);
        assert_eq!(
            VAULT_MIGRATIONS.steps[0].description,
            "indici del portafoglio credenziali"
        );
    }
}
