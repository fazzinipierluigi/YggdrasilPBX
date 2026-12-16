//! Portafoglio credenziali (Fase 5, pezzo 1): cifratura dei segreti del
//! tenant, file della chiave maestra, documento e migrazioni di
//! `vault_secrets` e interfaccia dei riferimenti (spec
//! `2026-12-16-phase5-vault-design.md`).
//!
//! Il valore di un segreto e la chiave non compaiono mai in un `Debug`, in un
//! log o in un messaggio d'errore.

pub mod crypto;
pub mod error;
pub mod keyfile;
pub mod store;

pub use error::VaultError;
pub use store::{SecretDoc, SecretKind, VAULT_MIGRATIONS, VAULT_SECRETS_COLLECTION};

use futures::future::BoxFuture;
use mongodb::Database;
use zeroize::Zeroizing;

/// Il valore di un segreto risolto, per i soli consumatori del processo.
pub struct SecretValue {
    pub kind: SecretKind,
    pub username: Option<String>,
    pub value: Zeroizing<String>,
}

impl std::fmt::Debug for SecretValue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SecretValue")
            .field("kind", &self.kind)
            .field("username", &self.username)
            .field("value", &"***")
            .finish()
    }
}

/// Chi usa un segreto: tipo di risorsa (`"actuator"`, `"dynamic_route"`, ...),
/// id e nome.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reference {
    pub kind: &'static str,
    pub id: String,
    pub name: String,
}

/// Registro dei riferimenti a un segreto: il server lo implementa con gli
/// attuatori e gli instradamenti (pezzi 2-3); la cancellazione di un segreto
/// in uso è rifiutata (spec §7.2).
pub trait SecretReferences: Send + Sync {
    fn used_by<'a>(
        &'a self,
        db: &'a Database,
        secret_id: &'a str,
    ) -> BoxFuture<'a, Result<Vec<Reference>, VaultError>>;
}

/// Implementazione vuota di questo pezzo: nessuno usa ancora i segreti.
pub struct NoReferences;

impl SecretReferences for NoReferences {
    fn used_by<'a>(
        &'a self,
        _db: &'a Database,
        _secret_id: &'a str,
    ) -> BoxFuture<'a, Result<Vec<Reference>, VaultError>> {
        Box::pin(async { Ok(Vec::new()) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mongodb::bson::{DateTime, oid::ObjectId};

    const MARKER: &str = "valore-segreto-MARKER-1234567890";

    fn doc_with_value() -> SecretDoc {
        let sealed = crypto::seal(
            &crypto::MasterKey::from_bytes([5u8; 32]),
            "acme",
            "id",
            MARKER.as_bytes(),
        )
        .unwrap();
        SecretDoc {
            id: ObjectId::new(),
            name: "crm".into(),
            name_lower: "crm".into(),
            description: String::new(),
            kind: SecretKind::Token,
            username: None,
            value: store::StoredValue::from_sealed(&sealed),
            value_hint: "7890".into(),
            value_updated_at: DateTime::now(),
            created_at: DateTime::now(),
            updated_at: DateTime::now(),
        }
    }

    #[test]
    fn debug_hides_secrets() {
        let key = crypto::MasterKey::from_bytes([5u8; 32]);
        assert_eq!(format!("{key:?}"), "MasterKey(***)");

        let value = SecretValue {
            kind: SecretKind::Basic,
            username: Some("mario".into()),
            value: Zeroizing::new(MARKER.to_string()),
        };
        for text in [format!("{value:?}"), format!("{value:#?}")] {
            assert!(!text.contains(MARKER), "{text}");
            assert!(text.contains("***") && text.contains("mario"), "{text}");
        }

        let secret = doc_with_value();
        let sealed = secret.value.to_sealed().unwrap();
        for text in [format!("{secret:?}"), format!("{secret:#?}")] {
            assert!(!text.contains(MARKER), "{text}");
            assert!(!text.contains("7890"), "{text}");
            assert!(
                !text.contains(&format!("{:?}", sealed.ciphertext)),
                "{text}"
            );
            assert!(text.contains("crm") && text.contains("***"), "{text}");
        }
        let debug_sealed = format!("{sealed:?}");
        assert!(!debug_sealed.contains(&format!("{:?}", sealed.nonce)));
    }
}
