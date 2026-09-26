use crate::{config::SupervisorConfig, error::SupervisorError};
use std::path::PathBuf;
use yggdrasil_updater::{VersionedInstall, install_from_url};

const COMPONENT: &str = "asterisk";

/// Ritorna il path della directory di installazione per `config.version`,
/// scaricandola tramite `install_from_url` se non è già presente.
///
/// Non ci si basa sul symlink `current` (che potrebbe puntare a una
/// versione diversa da quella richiesta): si verifica direttamente se
/// `<data_dir>/versions/asterisk/<version>` esiste già, ed eventualmente si
/// evita ogni accesso di rete. `install_from_url` è a sua volta idempotente
/// per versione, quindi è sempre sicuro chiamarla quando la directory della
/// versione richiesta non esiste ancora.
pub async fn ensure_installed(config: &SupervisorConfig) -> Result<PathBuf, SupervisorError> {
    let expected_path = config
        .data_dir
        .join("versions")
        .join(COMPONENT)
        .join(&config.version);

    if expected_path.is_dir() {
        return Ok(expected_path);
    }

    let client = reqwest::Client::new();
    let installed = install_from_url(
        &client,
        &config.download_url,
        &config.public_keys,
        VersionedInstall {
            component: COMPONENT.to_string(),
            version: config.version.clone(),
            root: config.data_dir.clone(),
        },
    )
    .await?;

    Ok(installed.path)
}
