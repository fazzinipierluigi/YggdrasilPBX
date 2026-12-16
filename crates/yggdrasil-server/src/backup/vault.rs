//! Portafoglio credenziali nei backup (Fase 5, pezzo 1, spec §10): la chiave
//! maestra entra nell'archivio come file `vault/master.key` (solo se esiste)
//! e il ripristino riconcilia la chiave dell'archivio con quella della
//! macchina.
//!
//! La chiave sta sotto `VAULT_DATA_DIR` (`/var/lib/yggdrasil`), la stessa
//! cartella da cui il servizio la carica all'avvio.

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
/// La chiave effettiva è quella in memoria del servizio in esecuzione, se
/// c'è (è con quella che cifra e decifra); altrimenti quella del file.
///
/// - macchina senza chiave: si scrive quella dell'archivio (e `vault`, se il
///   servizio è in esecuzione e non ne ha una, la tiene subito);
/// - servizio con una chiave in memoria e file assente: si riscrive quella
///   in memoria, poi si ricifra dall'archivio verso quella;
/// - servizio con una chiave in memoria e file diverso: avviso in `warnings`
///   («riavvia il servizio») e nessuna ricifratura;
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
    warnings: &mut Vec<String>,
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
    let in_use = vault.and_then(Vault::master_key);
    let effective = match (local, in_use) {
        (Some(local), Some(in_use)) => {
            if local.as_bytes() != in_use.as_bytes() {
                warnings.push(
                    "Chiave del file del portafoglio diversa da quella in uso: riavvia il servizio; i segreti ripristinati non sono stati ricifrati"
                        .to_string(),
                );
                return Ok(0);
            }
            local
        }
        (Some(local), None) => local,
        (None, Some(in_use)) => {
            write_key(local_path, &in_use)
                .map_err(|_| "chiave del portafoglio non scritta".to_string())?;
            in_use
        }
        (None, None) => {
            write_key(local_path, from_archive)
                .map_err(|_| "chiave del portafoglio non scritta".to_string())?;
            if let Some(vault) = vault {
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
        let stored_value = document.get_document("value").ok();
        let old_nonce = stored_value.and_then(|value| value.get("nonce").cloned());
        let sealed = stored_value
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
        // Compare-and-swap sul nonce letto: un segreto cambiato nel frattempo
        // da un'altra scrittura non si sovrascrive con il valore vecchio.
        let mut filter = doc! { "_id": id };
        if let Some(nonce) = old_nonce {
            filter.insert("value.nonce", nonce);
        }
        collection
            .update_one(filter, doc! { "$set": { "value": value } })
            .await
            .map_err(|error| {
                tracing::warn!(tenant = slug, secret = %id, "ripristino: segreto non aggiornato: {error}");
                "segreto del portafoglio non aggiornato".to_string()
            })?;
    }
    Ok(undecryptable)
}
