//! File della libreria dei firmware sul disco: `<firmware_dir>/<sha256>.bin`
//! (`0600`, cartella `0700`) e caricamenti parziali `.upload-<casuale>.part`.
//! Implementazione nel Task 6.

use std::path::Path;

/// Cancella i caricamenti parziali rimasti da un avvio precedente; mai
/// bloccante (una cartella assente non è un errore).
pub async fn clean_partial(dir: &Path) {
    let _ = dir;
}
