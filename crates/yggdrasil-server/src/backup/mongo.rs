//! Lettura e scrittura dei database MongoDB per il backup e il ripristino.

use std::io::Read;

use futures::TryStreamExt;
use mongodb::bson::{Bson, Document, RawDocumentBuf, doc};
use mongodb::{Client, Database};

use super::catalog::{Classification, DbKind, PLATFORM_CONFIG_NEVER, classify};
use super::manifest::CollectionEntry;

/// Documenti inseriti per volta in `write_collection`.
const WRITE_BATCH_DOCS: usize = 1000;
/// Tetto in byte di un blocco di inserimento.
const WRITE_BATCH_BYTES: usize = 8 * 1024 * 1024;
/// Dimensione oltre la quale un blocco di dump va al sink.
const DUMP_CHUNK_BYTES: usize = 4 * 1024 * 1024;

/// Destinazione del dump: riceve percorso del membro e blocco di byte.
/// `Send`, così il backup può girare in un task di tokio o in un handler.
pub type DumpSink<'a> = dyn FnMut(&str, Vec<u8>) -> Result<(), BackupDbError> + Send + 'a;

/// Errori del dump e della scrittura dei database.
#[derive(Debug, thiserror::Error)]
pub enum BackupDbError {
    #[error("errore di MongoDB: {0}")]
    Mongo(#[from] mongodb::error::Error),
    #[error("errore di I/O: {0}")]
    Io(#[from] std::io::Error),
    #[error("dati BSON non validi: {0}")]
    Format(String),
    #[error("collezione {collection}: attesi {expected} documenti, trovati {found}")]
    CountMismatch {
        collection: String,
        expected: u64,
        found: u64,
    },
    #[error("scrittura dell'archivio fallita: {0}")]
    Sink(String),
}

/// Tutte le migrazioni che il binario può applicare, come `(owner, versione)`.
pub fn known_migrations() -> Vec<(&'static str, u32)> {
    let sets: [&yggdrasil_db::MigrationSet; 9] = [
        &yggdrasil_acl::SEED_MIGRATIONS,
        &yggdrasil_telephony::TELEPHONY_MIGRATIONS,
        &yggdrasil_auth::user::USER_MIGRATIONS,
        &yggdrasil_telephony::security::SECURITY_MIGRATIONS,
        &yggdrasil_auth::platform_admin::PLATFORM_ADMIN_MIGRATIONS,
        &yggdrasil_telephony::provisioning::FIRMWARE_MIGRATIONS,
        &yggdrasil_vault::VAULT_MIGRATIONS,
        &yggdrasil_heimdall::HEIMDALL_MIGRATIONS,
        &yggdrasil_heimdall::exec_approvals::SANDBOX_MIGRATIONS,
    ];
    sets.iter()
        .flat_map(|set| set.steps.iter().map(|step| (set.owner, step.version)))
        .collect()
}

/// Migrazioni applicate al database, nella forma `owner:version`, in ordine.
pub async fn migrations_of(db: &Database) -> Result<Vec<String>, BackupDbError> {
    let mut ids: Vec<String> = db
        .collection::<Document>("_schema_migrations")
        .find(doc! {})
        .await?
        .try_collect::<Vec<_>>()
        .await?
        .into_iter()
        .filter_map(|d| d.get_str("_id").ok().map(str::to_string))
        .collect();
    ids.sort();
    Ok(ids)
}

/// Migrazioni del backup che il binario non conosce (backup di una versione
/// più nuova), per nome.
pub fn unknown_migrations(entry_migrations: &[String], known: &[(&str, u32)]) -> Vec<String> {
    entry_migrations
        .iter()
        .filter(|name| {
            let parsed = name
                .rsplit_once(':')
                .and_then(|(owner, version)| Some((owner, version.parse::<u32>().ok()?)));
            match parsed {
                Some((owner, version)) => !known.contains(&(owner, version)),
                None => true,
            }
        })
        .cloned()
        .collect()
}

/// Nomi delle collezioni di un database, senza view né collezioni di sistema.
async fn collection_names(db: &Database) -> Result<Vec<String>, BackupDbError> {
    let mut names = db
        .list_collection_names()
        .filter(doc! { "type": "collection" })
        .await?;
    names.retain(|n| !n.starts_with("system."));
    names.sort();
    Ok(names)
}

/// Interi come li rilegge il manifesto JSON: i non negativi a 32 bit se ci
/// stanno, i negativi a 64 bit (per esempio la chiave `-1` di un indice). Il
/// confronto del manifesto riletto deve coincidere con quello scritto.
fn narrow_integers(spec: Document) -> Document {
    spec.into_iter()
        .map(|(key, value)| {
            let value = match value {
                Bson::Int64(n) if n >= 0 => i32::try_from(n).map_or(Bson::Int64(n), Bson::Int32),
                Bson::Int32(n) if n < 0 => Bson::Int64(i64::from(n)),
                Bson::Document(inner) => Bson::Document(narrow_integers(inner)),
                other => other,
            };
            (key, value)
        })
        .collect()
}

/// Indici della collezione tranne `_id_`, come documenti di specifica.
async fn index_specs(db: &Database, name: &str) -> Result<Vec<Document>, BackupDbError> {
    let reply = db
        .run_command(doc! { "listIndexes": name, "cursor": { "batchSize": 1000 } })
        .await?;
    let batch = reply
        .get_document("cursor")
        .and_then(|c| c.get_array("firstBatch"))
        .map_err(|e| BackupDbError::Format(e.to_string()))?;
    let mut specs = Vec::new();
    for item in batch {
        if let Bson::Document(spec) = item
            && spec.get_str("name") != Ok("_id_")
        {
            specs.push(narrow_integers(spec.clone()));
        }
    }
    Ok(specs)
}

/// Delle collezioni escluse registra solo gli indici (`only_indexes`, nessun
/// membro). Legge le collezioni incluse (e le sconosciute, con un avviso) in ordine di
/// `_id` e le passa a `sink` come `mongo/<db>/<collezione>.bson`: documenti BSON
/// concatenati. Il sink può essere chiamato più volte per lo stesso percorso,
/// sempre in ordine, e deve concatenare i blocchi; una collezione vuota lo
/// chiama una volta con un blocco vuoto.
pub async fn dump_database(
    db: &Database,
    kind: DbKind,
    sink: &mut DumpSink<'_>,
) -> Result<Vec<CollectionEntry>, BackupDbError> {
    let mut entries = Vec::new();
    for name in collection_names(db).await? {
        match classify(kind, &name) {
            Classification::Excluded => {
                // Dati fuori dal backup, ma gli indici (unici compresi) sì: su
                // una macchina nuova nessuna migrazione li ricreerebbe.
                entries.push(CollectionEntry {
                    name: name.clone(),
                    documents: 0,
                    indexes: index_specs(db, &name).await?,
                    only_indexes: true,
                });
                continue;
            }
            Classification::Unknown => {
                tracing::warn!(
                    database = db.name(),
                    collection = %name,
                    "collezione non nel catalogo del backup: salvata comunque"
                );
            }
            Classification::Included => {}
        }
        let path = format!("mongo/{}/{}.bson", db.name(), name);
        let filter = if kind == DbKind::Control && name == "platform_config" {
            doc! { "_id": { "$nin": PLATFORM_CONFIG_NEVER.to_vec() } }
        } else {
            doc! {}
        };
        let mut cursor = db
            .collection::<RawDocumentBuf>(&name)
            .find(filter)
            .sort(doc! { "_id": 1 })
            .await?;
        let mut documents = 0u64;
        let mut chunk: Vec<u8> = Vec::new();
        let mut sent = false;
        while let Some(raw) = cursor.try_next().await? {
            chunk.extend_from_slice(raw.as_bytes());
            documents += 1;
            if chunk.len() >= DUMP_CHUNK_BYTES {
                sink(&path, std::mem::take(&mut chunk))?;
                sent = true;
            }
        }
        if !chunk.is_empty() || !sent {
            sink(&path, chunk)?;
        }
        entries.push(CollectionEntry {
            name: name.clone(),
            documents,
            indexes: index_specs(db, &name).await?,
            only_indexes: false,
        });
    }
    Ok(entries)
}

/// Legge il prossimo documento BSON del flusso; `None` a fine flusso.
fn next_document(docs: &mut dyn Read) -> Result<Option<RawDocumentBuf>, BackupDbError> {
    let mut len_bytes = [0u8; 4];
    let mut filled = 0;
    while filled < 4 {
        let n = docs.read(&mut len_bytes[filled..])?;
        if n == 0 {
            if filled == 0 {
                return Ok(None);
            }
            return Err(BackupDbError::Format("flusso BSON troncato".into()));
        }
        filled += n;
    }
    let len = i32::from_le_bytes(len_bytes);
    if !(5..=17 * 1024 * 1024).contains(&len) {
        return Err(BackupDbError::Format(format!(
            "lunghezza di documento non valida: {len}"
        )));
    }
    let mut bytes = vec![0u8; len as usize];
    bytes[..4].copy_from_slice(&len_bytes);
    docs.read_exact(&mut bytes[4..])?;
    RawDocumentBuf::from_bytes(bytes)
        .map(Some)
        .map_err(|e| BackupDbError::Format(e.to_string()))
}

/// Cancella la collezione (così gli indici finali sono esattamente quelli del
/// backup, anche su un database esistente con indici omonimi di opzioni
/// diverse), la ricrea e ci scrive i documenti del backup, poi crea gli indici.
/// `docs` è `Send`: il ripristino gira in un task di Tokio.
/// Ritorna i documenti scritti; errore se diversi da
/// `entry.documents`. Gli indici si creano a inserimento finito, così un TTL
/// non toglie documenti durante la scrittura.
pub async fn write_collection(
    db: &Database,
    entry: &CollectionEntry,
    docs: &mut (dyn Read + Send),
) -> Result<u64, BackupDbError> {
    let coll = db.collection::<RawDocumentBuf>(&entry.name);
    coll.drop().await?;
    db.create_collection(&entry.name).await?;

    let mut written = 0u64;
    let mut batch: Vec<RawDocumentBuf> = Vec::new();
    let mut batch_bytes = 0usize;
    while let Some(raw) = next_document(docs)? {
        batch_bytes += raw.as_bytes().len();
        batch.push(raw);
        if batch.len() >= WRITE_BATCH_DOCS || batch_bytes >= WRITE_BATCH_BYTES {
            written += batch.len() as u64;
            coll.insert_many(std::mem::take(&mut batch)).await?;
            batch_bytes = 0;
        }
    }
    if !batch.is_empty() {
        written += batch.len() as u64;
        coll.insert_many(batch).await?;
    }
    if written != entry.documents {
        return Err(BackupDbError::CountMismatch {
            collection: entry.name.clone(),
            expected: entry.documents,
            found: written,
        });
    }

    let specs = restorable_specs(entry);
    if !specs.is_empty() {
        db.run_command(doc! { "createIndexes": &entry.name, "indexes": specs })
            .await
            .map_err(|e| {
                BackupDbError::Format(format!(
                    "creazione degli indici di {} fallita: {e}",
                    entry.name
                ))
            })?;
    }
    Ok(written)
}

/// Specifiche degli indici da creare, senza `_id_` e senza la versione.
fn restorable_specs(entry: &CollectionEntry) -> Vec<Document> {
    entry
        .indexes
        .iter()
        .filter(|spec| spec.get_str("name") != Ok("_id_"))
        .map(|spec| {
            let mut spec = spec.clone();
            spec.remove("v");
            spec
        })
        .collect()
}

/// Crea gli indici di una collezione esclusa dal backup (`only_indexes`)
/// sulla collezione di destinazione, senza cancellarla né toccarne i
/// documenti. `createIndexes` è idempotente; un indice che non si può creare
/// (stesso nome con definizione diversa, dati già presenti che violano un
/// indice unico) dà solo un avviso nel log.
pub async fn ensure_indexes(db: &Database, entry: &CollectionEntry) -> Result<(), BackupDbError> {
    // La collezione si crea vuota se manca, anche quando ha solo `_id_`
    // (che `createIndexes` non crea): il database torna com'era.
    let exists = !db
        .list_collection_names()
        .filter(doc! { "name": &entry.name })
        .await?
        .is_empty();
    if !exists && let Err(error) = db.create_collection(&entry.name).await {
        tracing::warn!(
            database = db.name(),
            collection = %entry.name,
            "collezione esclusa non creata: {error}"
        );
    }
    for spec in restorable_specs(entry) {
        let index = spec.get_str("name").unwrap_or("?").to_string();
        if let Err(error) = db
            .run_command(doc! { "createIndexes": &entry.name, "indexes": [spec] })
            .await
        {
            tracing::warn!(
                database = db.name(),
                collection = %entry.name,
                index = %index,
                "indice non creato: {error}"
            );
        }
    }
    Ok(())
}

/// Sposta la collezione dal database temporaneo a quello vero, sostituendo
/// quella che c'è (`renameCollection` con `dropTarget`, comando di
/// amministrazione permesso a `readWriteAnyDatabase`).
pub async fn swap_collection(
    client: &Client,
    temp_db: &str,
    target_db: &str,
    name: &str,
) -> Result<(), BackupDbError> {
    client
        .database("admin")
        .run_command(doc! {
            "renameCollection": format!("{temp_db}.{name}"),
            "to": format!("{target_db}.{name}"),
            "dropTarget": true,
        })
        .await?;
    Ok(())
}

/// Cancella le collezioni del database temporaneo una per una: il database
/// sparisce da solo quando è vuoto. Il comando che cancella un intero database
/// è negato al ruolo `readWriteAnyDatabase`, quindi non si usa mai.
pub async fn drop_temp_database(client: &Client, name: &str) -> Result<(), BackupDbError> {
    let temp = client.database(name);
    for coll_name in collection_names(&temp).await? {
        temp.collection::<Document>(&coll_name).drop().await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::known_migrations;
    use crate::tenant_migrations::TENANT_MIGRATIONS;

    /// Un backup porta le migrazioni che il tenant ha applicato: ogni passo
    /// delle migrazioni dei tenant dev'essere noto al ripristino, se no un
    /// backup del binario stesso sarebbe «di una versione più nuova».
    #[test]
    fn every_tenant_migration_is_known_to_the_restore() {
        let known = known_migrations();
        for set in TENANT_MIGRATIONS {
            for step in set.steps {
                assert!(
                    known.contains(&(set.owner, step.version)),
                    "{}:{} manca da known_migrations",
                    set.owner,
                    step.version
                );
            }
        }
    }

    /// Le migrazioni del database di controllo del pezzo 4b (indici delle
    /// approvazioni exec) sono note al ripristino: un backup che le porta
    /// non è «di una versione più nuova».
    #[test]
    fn known_migrations_include_sandbox() {
        let known = known_migrations();
        assert!(known.contains(&("yggdrasil-sandbox", 1)));
        assert_eq!(
            yggdrasil_heimdall::exec_approvals::SANDBOX_MIGRATIONS.owner,
            "yggdrasil-sandbox"
        );
    }
}
