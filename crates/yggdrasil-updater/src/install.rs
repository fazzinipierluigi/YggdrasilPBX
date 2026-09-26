use crate::error::UpdaterError;
use futures::StreamExt;
use std::path::{Path, PathBuf};
use zipsign_api::VerifyingKey;
use zipsign_api::verify::verify_tar;

pub struct VersionedInstall {
    pub component: String,
    pub version: String,
    pub root: PathBuf,
}

pub struct InstalledVersion {
    pub path: PathBuf,
    pub current_symlink: PathBuf,
}

fn component_dir(root: &Path, component: &str) -> PathBuf {
    root.join("versions").join(component)
}

pub fn current_version(root: &Path, component: &str) -> Result<Option<PathBuf>, UpdaterError> {
    let symlink_path = component_dir(root, component).join("current");
    match std::fs::read_link(&symlink_path) {
        Ok(target) => {
            let resolved = if target.is_absolute() {
                target
            } else {
                match symlink_path.parent() {
                    Some(parent) => parent.join(&target),
                    None => target,
                }
            };
            Ok(Some(resolved))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(UpdaterError::Io(e)),
    }
}

pub async fn install_from_url(
    client: &reqwest::Client,
    download_url: &str,
    public_keys: &[VerifyingKey],
    target: VersionedInstall,
) -> Result<InstalledVersion, UpdaterError> {
    let comp_dir = component_dir(&target.root, &target.component);
    let final_dir = comp_dir.join(&target.version);
    let current_symlink = comp_dir.join("current");

    if final_dir.is_dir() {
        repoint_symlink(&current_symlink, &final_dir)?;
        return Ok(InstalledVersion {
            path: final_dir,
            current_symlink,
        });
    }

    std::fs::create_dir_all(&comp_dir)?;

    let tmp_download = comp_dir.join(format!(".download-{}.tar.gz.tmp", target.version));
    download_to_file(client, download_url, &tmp_download).await?;

    {
        let mut file = std::fs::File::open(&tmp_download)?;
        if let Err(e) = verify_tar(&mut file, public_keys, None) {
            drop(file);
            let _ = std::fs::remove_file(&tmp_download);
            return Err(UpdaterError::SignatureInvalid(e));
        }
    }

    let tmp_extract = comp_dir.join(format!(".extract-{}.tmp", target.version));
    if tmp_extract.exists() {
        std::fs::remove_dir_all(&tmp_extract)?;
    }
    std::fs::create_dir_all(&tmp_extract)?;
    {
        let file = std::fs::File::open(&tmp_download)?;
        let gz = flate2::read::GzDecoder::new(file);
        let mut archive = tar::Archive::new(gz);
        archive.unpack(&tmp_extract)?;
    }
    std::fs::remove_file(&tmp_download)?;
    std::fs::rename(&tmp_extract, &final_dir)?;

    repoint_symlink(&current_symlink, &final_dir)?;

    Ok(InstalledVersion {
        path: final_dir,
        current_symlink,
    })
}

fn repoint_symlink(symlink_path: &Path, target: &Path) -> Result<(), UpdaterError> {
    let tmp_symlink = symlink_path.with_file_name(format!(
        ".{}.tmp-symlink",
        symlink_path
            .file_name()
            .map(|name| name.to_string_lossy())
            .unwrap_or_default()
    ));
    if std::fs::symlink_metadata(&tmp_symlink).is_ok() {
        std::fs::remove_file(&tmp_symlink)?;
    }
    std::os::unix::fs::symlink(target, &tmp_symlink)?;
    std::fs::rename(&tmp_symlink, symlink_path)?;
    Ok(())
}

async fn download_to_file(
    client: &reqwest::Client,
    url: &str,
    dest: &Path,
) -> Result<(), UpdaterError> {
    let response = client.get(url).send().await?.error_for_status()?;
    let mut stream = response.bytes_stream();
    let mut file = tokio::fs::File::create(dest).await?;
    use tokio::io::AsyncWriteExt;
    while let Some(chunk) = stream.next().await {
        let chunk = chunk?;
        file.write_all(&chunk).await?;
    }
    file.flush().await?;
    Ok(())
}
