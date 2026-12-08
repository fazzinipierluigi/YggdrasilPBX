//! Cartella delle esportazioni della rubrica dalla TUI
//! (`/var/lib/yggdrasil/exports/<slug>/`, [`CONTACTS_EXPORT_DIR`]).
//!
//! Le cartelle le crea il servizio, `0700`, come quella dei backup: root non
//! crea nulla sotto `/var/lib/yggdrasil`. Un collegamento al posto di una
//! cartella è rifiutato. I file contengono email e note: il giro notturno
//! ([`prune`]) cancella quelli più vecchi di [`EXPORT_RETENTION_DAYS`] giorni
//! e le cartelle dei tenant che non ci sono più.

use std::io;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

pub use yggdrasil_ui::contacts::{CONTACTS_EXPORT_DIR, EXPORT_RETENTION_DAYS};

/// Età oltre la quale un file esportato si cancella.
pub const EXPORT_RETENTION: Duration = Duration::from_secs(EXPORT_RETENTION_DAYS * 24 * 60 * 60);

/// Crea `path` (`0700`) se manca; una cartella vera esistente resta com'è,
/// un collegamento o un file al suo posto è un errore.
fn private_dir(path: &Path) -> io::Result<()> {
    match std::fs::DirBuilder::new().mode(0o700).create(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
            if std::fs::symlink_metadata(path)?.file_type().is_dir() {
                Ok(())
            } else {
                Err(io::Error::other("non è una cartella"))
            }
        }
        Err(error) => Err(error),
    }
}

/// Prepara `base` e `base/<slug>` (`0700`, mai collegamenti) e restituisce
/// la cartella del tenant.
pub fn prepare_export_dir(base: &Path, slug: &str) -> io::Result<PathBuf> {
    private_dir(base)?;
    let dir = base.join(slug);
    private_dir(&dir)?;
    Ok(dir)
}

/// Esito della pulizia delle esportazioni.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct PruneReport {
    /// File scaduti cancellati.
    pub files: usize,
    /// Cartelle di tenant che non ci sono più, cancellate.
    pub tenants: usize,
}

/// Cancella sotto `base` i file più vecchi di `max_age` rispetto a `now` e le
/// cartelle dei tenant che non sono in `live`. Non segue i collegamenti; una
/// `base` assente non è un errore.
pub fn prune(
    base: &Path,
    live: &[String],
    now: SystemTime,
    max_age: Duration,
) -> io::Result<PruneReport> {
    let mut report = PruneReport::default();
    let entries = match std::fs::read_dir(base) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(report),
        Err(error) => return Err(error),
    };
    for entry in entries {
        let entry = entry?;
        if !entry.file_type()?.is_dir() {
            continue;
        }
        let path = entry.path();
        let known = entry
            .file_name()
            .to_str()
            .is_some_and(|name| live.iter().any(|slug| slug == name));
        if !known {
            std::fs::remove_dir_all(&path)?;
            report.tenants += 1;
            continue;
        }
        for file in std::fs::read_dir(&path)? {
            let file = file?;
            let meta = std::fs::symlink_metadata(file.path())?;
            if !meta.file_type().is_file() {
                continue;
            }
            let old = meta
                .modified()
                .ok()
                .and_then(|at| now.duration_since(at).ok())
                .is_some_and(|age| age > max_age);
            if old {
                std::fs::remove_file(file.path())?;
                report.files += 1;
            }
        }
    }
    Ok(report)
}
