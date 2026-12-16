//! Portafoglio credenziali nei backup (Fase 5, pezzo 1, spec §10): la chiave
//! maestra entra nell'archivio come file `vault/master.key` (solo se esiste)
//! e il ripristino riconcilia la chiave dell'archivio con quella della
//! macchina.
//!
//! La cartella dati è sempre quella di `platform_config` `asterisk`: la
//! stessa da cui il servizio carica la chiave all'avvio.

use std::io;
use std::path::Path;

use mongodb::bson::{Document, doc};
use yggdrasil_db::{MongoContext, TenantSlug};
use yggdrasil_vault::crypto::{MasterKey, open, seal};
use yggdrasil_vault::keyfile::{read_key, write_key};
use yggdrasil_vault::store::StoredValue;
use yggdrasil_vault::{VAULT_SECRETS_COLLECTION, Vault, VaultError};

use super::archive::{ArchiveError, ArchiveWriter};
use super::ops::BackupError;

/// Percorso del file della chiave nell'archivio.
pub const KEY_MEMBER: &str = "vault/master.key";

/// Aggiunge la chiave all'archivio se il file esiste.
pub fn add_key(writer: &mut ArchiveWriter, data_dir: &Path) -> Result<(), BackupError> {
    if data_dir.as_os_str().is_empty() {
        return Ok(());
    }
    let path = yggdrasil_vault::keyfile::key_path(data_dir);
    match writer.add_file(KEY_MEMBER, &path) {
        Ok(()) => Ok(()),
        Err(ArchiveError::Io(error)) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error.into()),
    }
}

/// Testo del riepilogo per `count` segreti non decifrabili.
pub fn undecryptable_message(count: u64) -> String {
    if count == 1 {
        "1 segreto del portafoglio non decifrabile".to_string()
    } else {
        format!("{count} segreti del portafoglio non decifrabili")
    }
}

/// I tre casi del §10 per i tenant ripristinati. `from_archive` è la chiave
/// dell'archivio, tenuta solo in memoria; `local_path` è il file della
/// macchina.
///
/// - macchina senza chiave: si scrive quella dell'archivio (e `vault`, se il
///   servizio è in esecuzione e non ne ha una, la tiene subito);
/// - stessa chiave: niente da fare;
/// - chiave diversa: i segreti dei tenant ripristinati si decifrano con
///   quella dell'archivio e si cifrano con quella locale, che non cambia.
///   Un segreto che si apre già con la chiave locale è già ricifrato (una
///   riconciliazione interrotta e ripetuta) e si salta.
///
/// Restituisce quanti segreti non si decifrano né con la chiave dell'archivio
/// né con quella locale: restano come sono. Mai un nome o un valore nei
/// messaggi d'errore.
pub async fn reconcile(
    mongo: &MongoContext,
    slugs: &[String],
    from_archive: &MasterKey,
    local_path: &Path,
    vault: Option<&Vault>,
) -> Result<u64, String> {
    let local = match read_key(local_path) {
        Ok(local) => local,
        Err(VaultError::KeyFileInvalid) => {
            return Err(
                "il file della chiave del portafoglio di questa macchina non è valido: non è stato sovrascritto"
                    .to_string(),
            );
        }
        Err(_) => {
            return Err(
                "il file della chiave del portafoglio di questa macchina non si legge".to_string(),
            );
        }
    };
    let effective = match local {
        Some(local) => local,
        None => {
            write_key(local_path, from_archive)
                .map_err(|_| "chiave del portafoglio non scritta".to_string())?;
            if let Some(vault) = vault
                && !vault.has_key()
            {
                vault.install_key(from_archive.clone());
            }
            from_archive.clone()
        }
    };
    let differs = effective.as_bytes() != from_archive.as_bytes();
    let mut undecryptable = 0u64;
    for slug in slugs {
        undecryptable += reencrypt_tenant(mongo, slug, from_archive, &effective, differs).await?;
    }
    Ok(undecryptable)
}

/// Ricifra (se `differs`) i segreti di un tenant e conta quelli che la chiave
/// dell'archivio non decifra.
async fn reencrypt_tenant(
    mongo: &MongoContext,
    slug: &str,
    from_archive: &MasterKey,
    effective: &MasterKey,
    differs: bool,
) -> Result<u64, String> {
    let parsed = TenantSlug::parse(slug).map_err(|_| "tenant non valido".to_string())?;
    let collection = mongo
        .tenant(&parsed)
        .collection::<Document>(VAULT_SECRETS_COLLECTION);
    let mut cursor = collection.find(doc! {}).await.map_err(|error| {
        tracing::warn!(tenant = slug, "ripristino: segreti non letti: {error}");
        "segreti del portafoglio non letti".to_string()
    })?;
    let mut documents = Vec::new();
    while cursor.advance().await.map_err(|error| {
        tracing::warn!(tenant = slug, "ripristino: segreti non letti: {error}");
        "segreti del portafoglio non letti".to_string()
    })? {
        documents.push(
            cursor
                .deserialize_current()
                .map_err(|_| "segreti del portafoglio non letti".to_string())?,
        );
    }
    let mut undecryptable = 0u64;
    for document in documents {
        let Ok(id) = document.get_object_id("_id") else {
            undecryptable += 1;
            continue;
        };
        let sealed = document
            .get_document("value")
            .ok()
            .and_then(|value| mongodb::bson::from_document::<StoredValue>(value.clone()).ok())
            .and_then(|stored| stored.to_sealed());
        let Some(sealed) = sealed else {
            undecryptable += 1;
            tracing::warn!(tenant = slug, secret = %id, "ripristino: segreto non decifrabile");
            continue;
        };
        let hex = id.to_hex();
        let plain = open(from_archive, slug, &hex, &sealed).ok();
        let Some(plain) = plain else {
            // Già ricifrato con la chiave locale (riconciliazione ripetuta).
            if differs && open(effective, slug, &hex, &sealed).is_ok() {
                continue;
            }
            undecryptable += 1;
            tracing::warn!(tenant = slug, secret = %id, "ripristino: segreto non decifrabile");
            continue;
        };
        if !differs {
            continue;
        }
        let resealed = seal(effective, slug, &id.to_hex(), &plain)
            .map_err(|_| "segreto del portafoglio non ricifrato".to_string())?;
        let value = mongodb::bson::to_bson(&StoredValue::from_sealed(&resealed))
            .map_err(|_| "segreto del portafoglio non ricifrato".to_string())?;
        collection
            .update_one(doc! { "_id": id }, doc! { "$set": { "value": value } })
            .await
            .map_err(|error| {
                tracing::warn!(tenant = slug, secret = %id, "ripristino: segreto non aggiornato: {error}");
                "segreto del portafoglio non aggiornato".to_string()
            })?;
    }
    Ok(undecryptable)
}
