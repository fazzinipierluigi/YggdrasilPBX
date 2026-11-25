//! Osservatore di `voicemail.conf` (Fase 2, pezzo 5, scostamento 1 della
//! spec): `app_voicemail` riscrive il file sul posto quando il proprietario
//! di una casella cambia il PIN dal telefono, e il PIN nuovo deve tornare nel
//! database. Ogni [`CHECK_EVERY`] il task cerca il file per nome nella
//! cartella di configurazione (non tiene aperto l'inode: la generazione lo
//! sostituisce con una rinomina) e ne confronta inode, dimensione e data di
//! modifica con l'ultimo controllo. Se sono cambiati importa i PIN cambiati
//! (`config_gen::import_voicemail_pins`, la funzione pura di confronto sta
//! nella telefonia) e, se ce n'è almeno uno, chiede la rigenerazione come
//! ogni altra modifica. Una rigenerazione cambia il file ma non i PIN: il
//! controllo successivo non importa nulla.
//!
//! Nessun PIN nei log: la telefonia scrive solo tenant e casella.

use crate::services::regenerate_and_reload;
use crate::tenant::AppState;
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::time::Duration;
use yggdrasil_telephony::config_gen::{VOICEMAIL_CONF, import_voicemail_pins};

/// Intervallo fra due controlli del file.
pub const CHECK_EVERY: Duration = Duration::from_secs(2);

/// Quello che cambia quando il file è riscritto sul posto o sostituito:
/// inode, dimensione, data di modifica (secondi e nanosecondi). `None` se
/// il file non c'è.
pub fn file_signature(path: &Path) -> Option<(u64, u64, i64, i64)> {
    let metadata = std::fs::metadata(path).ok()?;
    Some((
        metadata.ino(),
        metadata.len(),
        metadata.mtime(),
        metadata.mtime_nsec(),
    ))
}

/// Guarda `voicemail.conf` finché il servizio non si spegne. Gli errori
/// restano nel log e non fermano il task.
pub async fn run(state: AppState) {
    let path = state.asterisk_config_dir.join(VOICEMAIL_CONF);
    // La generazione all'avvio ha già letto il file.
    let mut seen = file_signature(&path);
    loop {
        tokio::select! {
            () = state.shutdown.cancelled() => return,
            () = tokio::time::sleep(CHECK_EVERY) => {}
        }
        let now = file_signature(&path);
        if now == seen {
            continue;
        }
        seen = now;
        match import_voicemail_pins(&state.mongo, &state.asterisk_config_dir).await {
            Ok(0) => {}
            Ok(_) => {
                // L'errore è già nel log.
                let _ = regenerate_and_reload(&state).await;
                seen = file_signature(&path);
            }
            Err(error) => {
                tracing::error!(
                    "errore nella lettura dei PIN delle caselle da {VOICEMAIL_CONF}: {error}"
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::file_signature;

    #[test]
    fn signature_changes_on_rewrite_and_on_rename() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("voicemail.conf");
        assert_eq!(file_signature(&path), None);
        std::fs::write(&path, "100 => 1234,A\n").unwrap();
        let first = file_signature(&path);
        assert!(first.is_some());
        // Riscritto sul posto, stessa lunghezza (come `app_voicemail`).
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::write(&path, "100 => 5678,A\n").unwrap();
        let second = file_signature(&path);
        assert_ne!(first, second);
        // Sostituito con una rinomina (come la generazione).
        let tmp = dir.path().join(".voicemail.conf.tmp");
        std::fs::write(&tmp, "100 => 5678,A\n").unwrap();
        std::fs::rename(&tmp, &path).unwrap();
        assert_ne!(file_signature(&path), second);
    }
}
