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

use crypto::{MasterKey, Sealed};
use futures::future::BoxFuture;
use mongodb::Database;
use mongodb::bson::{doc, oid::ObjectId};
use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};
use zeroize::Zeroizing;

/// Stato del portafoglio condiviso nel server: la chiave maestra (se c'è) e
/// il percorso del suo file. Si clona a basso costo; i cloni vedono la stessa
/// chiave.
#[derive(Clone)]
pub struct Vault {
    key: Arc<RwLock<Option<MasterKey>>>,
    key_path: Arc<PathBuf>,
    /// Serializza la generazione della chiave.
    generation: Arc<futures::lock::Mutex<()>>,
}

impl std::fmt::Debug for Vault {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Vault")
            .field("has_key", &self.has_key())
            .finish_non_exhaustive()
    }
}

impl Vault {
    /// Portafoglio senza chiave caricata, con il file in `data_dir`.
    pub fn without_key(data_dir: &Path) -> Vault {
        Vault {
            key: Arc::new(RwLock::new(None)),
            key_path: Arc::new(keyfile::key_path(data_dir)),
            generation: Arc::new(futures::lock::Mutex::new(())),
        }
    }

    /// Legge la chiave dal file se c'è; non la genera mai. Un file non valido
    /// è `KeyFileInvalid`: chi avvia il servizio lo registra e usa
    /// [`Vault::without_key`], senza fermarsi.
    pub fn load(data_dir: &Path) -> Result<Vault, VaultError> {
        let vault = Vault::without_key(data_dir);
        if let Some(key) = keyfile::read_key(&vault.key_path)? {
            vault.install_key(key);
        }
        Ok(vault)
    }

    pub fn key_path(&self) -> &Path {
        &self.key_path
    }

    pub fn has_key(&self) -> bool {
        self.key.read().map(|key| key.is_some()).unwrap_or(false)
    }

    /// Tiene `key` in memoria (il ripristino l'ha appena scritta nel file).
    pub fn install_key(&self, key: MasterKey) {
        if let Ok(mut slot) = self.key.write() {
            *slot = Some(key);
        }
    }

    /// Copia della chiave tenuta in memoria, se c'è: è quella con cui il
    /// servizio in esecuzione cifra e decifra davvero.
    pub fn master_key(&self) -> Option<MasterKey> {
        self.current_key().ok()
    }

    fn current_key(&self) -> Result<MasterKey, VaultError> {
        self.key
            .read()
            .ok()
            .and_then(|key| key.clone())
            .ok_or(VaultError::KeyMissing)
    }

    /// La chiave per cifrare. Presente: quella. Assente e nessun segreto in
    /// nessun tenant (`any_secret_exists` dà `false`): la genera, la scrive e
    /// la tiene. Assente con segreti: `KeyMissing`, mai una chiave nuova (i
    /// segreti esistenti diventerebbero illeggibili). Un file della chiave
    /// comparso dopo l'avvio si carica; uno non valido non si sovrascrive.
    pub async fn key_for_write(
        &self,
        any_secret_exists: impl Future<Output = Result<bool, VaultError>>,
    ) -> Result<MasterKey, VaultError> {
        if let Ok(key) = self.current_key() {
            return Ok(key);
        }
        let _generating = self.generation.lock().await;
        if let Ok(key) = self.current_key() {
            return Ok(key);
        }
        if let Some(key) = keyfile::read_key(&self.key_path)? {
            self.install_key(key.clone());
            return Ok(key);
        }
        if any_secret_exists.await? {
            return Err(VaultError::KeyMissing);
        }
        let key = MasterKey::generate();
        keyfile::write_key(&self.key_path, &key)?;
        self.install_key(key.clone());
        Ok(key)
    }

    /// Cifra il valore del segreto `id` del tenant `slug`.
    pub fn seal(&self, slug: &str, id: &str, plaintext: &[u8]) -> Result<Sealed, VaultError> {
        crypto::seal(&self.current_key()?, slug, id, plaintext)
    }

    /// Decifra il valore del segreto `id` del tenant `slug`.
    pub fn open(
        &self,
        slug: &str,
        id: &str,
        sealed: &Sealed,
    ) -> Result<Zeroizing<Vec<u8>>, VaultError> {
        crypto::open(&self.current_key()?, slug, id, sealed)
    }

    /// Il valore in chiaro del segreto `id` del database `db` (tenant
    /// `slug`), per i soli consumatori del processo. `NotFound` se il
    /// documento non c'è.
    pub async fn resolve(
        &self,
        db: &Database,
        slug: &str,
        id: &str,
    ) -> Result<SecretValue, VaultError> {
        let oid = ObjectId::parse_str(id).map_err(|_| VaultError::NotFound)?;
        let secret = db
            .collection::<SecretDoc>(VAULT_SECRETS_COLLECTION)
            .find_one(doc! { "_id": oid })
            .await
            .map_err(yggdrasil_db::DbError::from)?
            .ok_or(VaultError::NotFound)?;
        let sealed = secret.value.to_sealed().ok_or(VaultError::Undecryptable)?;
        let plain = self.open(slug, &oid.to_hex(), &sealed)?;
        let text = std::str::from_utf8(&plain)
            .map_err(|_| VaultError::Undecryptable)?
            .to_owned();
        Ok(SecretValue {
            kind: secret.kind,
            username: secret.username,
            value: Zeroizing::new(text),
        })
    }
}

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

    fn no_secrets() -> std::future::Ready<Result<bool, VaultError>> {
        std::future::ready(Ok(false))
    }

    fn some_secrets() -> std::future::Ready<Result<bool, VaultError>> {
        std::future::ready(Ok(true))
    }

    #[test]
    fn key_for_write_generates_only_without_secrets() {
        let dir = tempfile::tempdir().unwrap();
        let vault = Vault::load(dir.path()).unwrap();
        assert!(!vault.has_key());
        // Con segreti e senza chiave: mai una chiave nuova.
        let error = futures::executor::block_on(vault.key_for_write(some_secrets()));
        assert!(matches!(error, Err(VaultError::KeyMissing)));
        assert!(!vault.has_key() && !vault.key_path().exists());
        // Senza segreti: generata, scritta e tenuta; poi sempre la stessa.
        let key = futures::executor::block_on(vault.key_for_write(no_secrets())).unwrap();
        assert!(vault.has_key() && vault.key_path().exists());
        let again = futures::executor::block_on(vault.key_for_write(some_secrets())).unwrap();
        assert_eq!(key.as_bytes(), again.as_bytes());
        // Un nuovo caricamento legge lo stesso file.
        let loaded = Vault::load(dir.path()).unwrap();
        assert!(loaded.has_key());
        let sealed = vault.seal("acme", "id", b"x").unwrap();
        assert_eq!(&**loaded.open("acme", "id", &sealed).unwrap(), b"x");
    }

    #[test]
    fn invalid_key_file_is_never_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        let path = keyfile::key_path(dir.path());
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "non una chiave\n").unwrap();
        assert!(matches!(
            Vault::load(dir.path()),
            Err(VaultError::KeyFileInvalid)
        ));
        let vault = Vault::without_key(dir.path());
        let error = futures::executor::block_on(vault.key_for_write(no_secrets()));
        assert!(matches!(error, Err(VaultError::KeyFileInvalid)));
        assert_eq!(std::fs::read(&path).unwrap(), b"non una chiave\n");
        assert!(matches!(
            vault.seal("acme", "id", b"x"),
            Err(VaultError::KeyMissing)
        ));
    }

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
