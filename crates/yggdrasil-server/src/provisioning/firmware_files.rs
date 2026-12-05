//! File della libreria dei firmware sul disco: `<firmware_dir>/<sha256>.bin`
//! (`0600`, cartella `0700`) e caricamenti parziali `.upload-<casuale>.part`
//! (spec §7.3, §9.1).
//!
//! Il nome sul disco viene sempre dallo SHA-256 calcolato qui, mai dal nome
//! caricato. Un parziale si cancella a ogni errore e anche quando chi carica
//! sparisce a metà (la richiesta abbandonata lascia cadere [`Received`]).

use super::ProvisioningShared;
use axum::body::Body;
use futures::StreamExt;
use sha2::{Digest, Sha256};
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use tokio::io::AsyncWriteExt;
use yggdrasil_telephony::provisioning::{FirmwareEntry, firmware_path};

/// Prefisso e suffisso dei caricamenti parziali.
const PART_PREFIX: &str = ".upload-";
const PART_SUFFIX: &str = ".part";

/// Perché un caricamento non è arrivato in fondo.
#[derive(Debug)]
pub enum UploadError {
    /// Il corpo supera `max_file` (dichiarato o contato).
    TooLarge,
    /// Il corpo si è interrotto (connessione chiusa o errore del client).
    Interrupted,
    /// Errore del disco.
    Io(io::Error),
}

impl From<io::Error> for UploadError {
    fn from(error: io::Error) -> Self {
        UploadError::Io(error)
    }
}

/// Corpo ricevuto per intero in un parziale. Finché non passa da
/// [`commit`], lasciarlo cadere cancella il parziale.
#[derive(Debug)]
pub struct Received {
    /// SHA-256 del contenuto, in 64 cifre esadecimali minuscole.
    pub sha256: String,
    /// Byte ricevuti.
    pub size: u64,
    /// Il parziale `.upload-<casuale>.part`.
    pub part_path: PathBuf,
    armed: bool,
}

impl Drop for Received {
    fn drop(&mut self) {
        if self.armed {
            remove_quietly(&self.part_path);
        }
    }
}

fn remove_quietly(path: &Path) {
    match std::fs::remove_file(path) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => tracing::warn!(
            "firmware: parziale {} non cancellato: {error}",
            path.display()
        ),
    }
}

/// Crea la cartella (anche i genitori) e le dà modo `0700`.
pub async fn ensure_dir(dir: &Path) -> io::Result<()> {
    tokio::fs::create_dir_all(dir).await?;
    tokio::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700)).await
}

/// Riceve `body` in un parziale `0600` nella cartella dei firmware,
/// calcolando lo SHA-256 a pezzi. `declared` è il `Content-Length`: oltre il
/// limite il corpo non si legge nemmeno.
pub async fn receive(
    shared: &ProvisioningShared,
    body: Body,
    declared: Option<u64>,
) -> Result<Received, UploadError> {
    let max = shared.firmware_limits.max_file;
    if declared.is_some_and(|len| len > max) {
        return Err(UploadError::TooLarge);
    }
    let dir = &shared.firmware_dir;
    ensure_dir(dir).await?;
    let part_path = dir.join(format!(
        "{PART_PREFIX}{}{PART_SUFFIX}",
        uuid::Uuid::new_v4().simple()
    ));
    let mut file = tokio::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&part_path)
        .await?;
    // Da qui in poi ogni uscita (anche la richiesta abbandonata) cancella.
    let mut received = Received {
        sha256: String::new(),
        size: 0,
        part_path,
        armed: true,
    };
    let mut hasher = Sha256::new();
    let mut stream = body.into_data_stream();
    while let Some(chunk) = stream.next().await {
        let Ok(chunk) = chunk else {
            return Err(UploadError::Interrupted);
        };
        received.size += chunk.len() as u64;
        if received.size > max {
            return Err(UploadError::TooLarge);
        }
        hasher.update(&chunk);
        file.write_all(&chunk).await?;
    }
    file.flush().await?;
    file.sync_all().await?;
    received.sha256 = hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    Ok(received)
}

/// Porta il parziale in `<dir>/<sha256>.bin` (`fsync` del file già fatto,
/// poi `rename` e `fsync` della cartella).
pub async fn commit(dir: &Path, mut received: Received) -> io::Result<PathBuf> {
    let target = firmware_path(dir, &received.sha256)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "SHA-256 non valido"))?;
    tokio::fs::rename(&received.part_path, &target).await?;
    received.armed = false;
    // La cartella: il nome nuovo sopravvive a un arresto.
    if let Ok(handle) = tokio::fs::File::open(dir).await {
        let _ = handle.sync_all().await;
    }
    Ok(target)
}

/// Cancella `<dir>/<sha256>.bin`; un file che non c'è non è un errore.
pub async fn remove(dir: &Path, sha256: &str) -> io::Result<()> {
    let Some(path) = firmware_path(dir, sha256) else {
        return Ok(());
    };
    match tokio::fs::remove_file(path).await {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

/// Cancella i caricamenti parziali rimasti da un avvio precedente; mai
/// bloccante (una cartella assente non è un errore).
pub async fn clean_partial(dir: &Path) {
    let mut entries = match tokio::fs::read_dir(dir).await {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return,
        Err(error) => {
            tracing::warn!("firmware: cartella {} non letta: {error}", dir.display());
            return;
        }
    };
    let mut removed = 0usize;
    while let Ok(Some(entry)) = entries.next_entry().await {
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        if name.starts_with(PART_PREFIX) && name.ends_with(PART_SUFFIX) {
            match tokio::fs::remove_file(entry.path()).await {
                Ok(()) => removed += 1,
                Err(error) => {
                    tracing::warn!("firmware: parziale {name} non cancellato: {error}")
                }
            }
        }
    }
    if removed > 0 {
        tracing::info!("firmware: cancellati {removed} caricamenti interrotti");
    }
}

/// Il file della voce c'è sul disco.
pub fn file_present(dir: &Path, sha256: &str) -> bool {
    firmware_path(dir, sha256).is_some_and(|path| path.is_file())
}

/// I file `<sha256>.bin` della cartella senza una voce in `library`, in
/// ordine; nessuno se la cartella non si legge.
pub fn orphan_files(dir: &Path, library: &[FirmwareEntry]) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut orphans: Vec<String> = entries
        .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
        .filter(|name| {
            name.strip_suffix(".bin").is_some_and(|sha| {
                firmware_path(dir, sha).is_some() && !library.iter().any(|e| e.sha256 == sha)
            })
        })
        .collect();
    orphans.sort();
    orphans
}
