use crate::{config::SupervisorConfig, error::SupervisorError};
use std::path::PathBuf;
use yggdrasil_updater::{VersionedInstall, current_version, install_from_url};

pub async fn ensure_installed(config: &SupervisorConfig) -> Result<PathBuf, SupervisorError> {
    if let Some(path) = current_version(&config.data_dir, "asterisk")? {
        return Ok(path);
    }

    let client = reqwest::Client::new();
    let installed = install_from_url(
        &client,
        &config.download_url,
        &config.public_keys,
        VersionedInstall {
            component: "asterisk".to_string(),
            version: config.version.clone(),
            root: config.data_dir.clone(),
        },
    )
    .await?;

    Ok(installed.path)
}
