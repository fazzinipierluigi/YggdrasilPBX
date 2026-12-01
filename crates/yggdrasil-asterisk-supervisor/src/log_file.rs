//! Contenimento del log di Asterisk: al massimo due file da 10 MiB, il
//! corrente e il precedente (`<nome>.1`). Rotazione copia-e-svuota sul posto.

use std::path::{Path, PathBuf};

/// Dimensione oltre la quale il log corrente diventa il precedente.
pub(crate) const LOG_MAX_BYTES: u64 = 10 * 1024 * 1024;

/// Percorso del log precedente: il nome del corrente con suffisso `.1`.
fn previous_path(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(".1");
    PathBuf::from(name)
}

/// Se `path` supera `max_bytes` lo copia in `<path>.1`, sostituendo il
/// precedente, e lo svuota sul posto. Ritorna `true` se ha ruotato. File
/// assente: nessuna rotazione. Asterisk apre i log in append: continua a
/// scrivere nello stesso file senza doverlo riaprire. Le righe scritte tra la
/// copia e lo svuotamento si perdono (finestra di pochi millisecondi).
pub(crate) async fn rotate_if_oversized(path: &Path, max_bytes: u64) -> std::io::Result<bool> {
    let size = match tokio::fs::metadata(path).await {
        Ok(metadata) => metadata.len(),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(error),
    };
    if size <= max_bytes {
        return Ok(false);
    }
    tokio::fs::copy(path, previous_path(path)).await?;
    tokio::fs::OpenOptions::new()
        .write(true)
        .open(path)
        .await?
        .set_len(0)
        .await?;
    Ok(true)
}

/// Crea `path` vuoto con modo 0600 se manca; se esiste non lo tocca.
pub(crate) async fn create_private_if_missing(path: &Path) -> std::io::Result<()> {
    match tokio::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .await
    {
        Ok(_) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => Ok(()),
        Err(error) => Err(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn sparse(path: &Path, len: u64) {
        let file = tokio::fs::File::create(path).await.unwrap();
        file.set_len(len).await.unwrap();
    }

    #[tokio::test]
    async fn file_over_the_limit_is_copied_then_truncated_in_place() {
        let tmp = tempfile::tempdir().unwrap();
        let log = tmp.path().join("asterisk.log");
        tokio::fs::write(&log, b"contenuto").await.unwrap();
        let file = tokio::fs::OpenOptions::new()
            .write(true)
            .open(&log)
            .await
            .unwrap();
        file.set_len(LOG_MAX_BYTES + 1).await.unwrap();
        drop(file);

        assert!(rotate_if_oversized(&log, LOG_MAX_BYTES).await.unwrap());

        assert_eq!(tokio::fs::metadata(&log).await.unwrap().len(), 0);
        let previous = tokio::fs::read(tmp.path().join("asterisk.log.1"))
            .await
            .unwrap();
        assert_eq!(previous.len() as u64, LOG_MAX_BYTES + 1);
        assert!(previous.starts_with(b"contenuto"));
    }

    #[tokio::test]
    async fn rotation_replaces_the_old_previous_file() {
        let tmp = tempfile::tempdir().unwrap();
        let log = tmp.path().join("asterisk.log");
        let previous = tmp.path().join("asterisk.log.1");
        tokio::fs::write(&previous, b"vecchio").await.unwrap();
        sparse(&log, LOG_MAX_BYTES + 5).await;

        assert!(rotate_if_oversized(&log, LOG_MAX_BYTES).await.unwrap());

        assert_eq!(
            tokio::fs::metadata(&previous).await.unwrap().len(),
            LOG_MAX_BYTES + 5
        );
        assert_eq!(tokio::fs::metadata(&log).await.unwrap().len(), 0);
    }

    #[tokio::test]
    async fn file_at_or_under_the_limit_is_left_alone() {
        let tmp = tempfile::tempdir().unwrap();
        let log = tmp.path().join("asterisk.log");
        sparse(&log, LOG_MAX_BYTES).await;

        assert!(!rotate_if_oversized(&log, LOG_MAX_BYTES).await.unwrap());

        assert!(log.exists());
        assert!(!tmp.path().join("asterisk.log.1").exists());
    }

    #[tokio::test]
    async fn missing_file_is_not_an_error() {
        let tmp = tempfile::tempdir().unwrap();
        let log = tmp.path().join("asterisk.log");
        assert!(!rotate_if_oversized(&log, LOG_MAX_BYTES).await.unwrap());
    }
}
