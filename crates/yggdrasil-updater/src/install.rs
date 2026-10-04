use crate::error::UpdaterError;
use futures::StreamExt;
use std::path::{Path, PathBuf};
use std::time::Duration;
use zipsign_api::VerifyingKey;
use zipsign_api::verify::verify_tar;

/// Timeout complessivo del download, body incluso: un tarball grande su link lento
/// non deve essere interrotto da un timeout troppo corto.
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(300);
/// Dimensione massima accettata per il tarball scaricato.
const MAX_DOWNLOAD_BYTES: u64 = 512 * 1024 * 1024;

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

/// Rimuove i temporanei di un'installazione quando esce dallo scope: file di
/// download e directory di estrazione. Copre errore, timeout, limite di
/// dimensione superato e anche la cancellazione del future a metà download
/// (per esempio lo shutdown del servizio). A installazione riuscita i due
/// percorsi non esistono più (il download è stato rimosso, la directory di
/// estrazione rinominata in quella finale), quindi la rimozione non fa nulla.
/// Gli errori di pulizia sono ignorati: non devono mascherare quello originale.
struct TemporaryCleanup {
    download: PathBuf,
    extract: PathBuf,
}

impl Drop for TemporaryCleanup {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.download);
        let _ = std::fs::remove_dir_all(&self.extract);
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
    let tmp_extract = comp_dir.join(format!(".extract-{}.tmp", target.version));
    let _cleanup = TemporaryCleanup {
        download: tmp_download.clone(),
        extract: tmp_extract.clone(),
    };
    download_to_file(
        client,
        download_url,
        &tmp_download,
        DOWNLOAD_TIMEOUT,
        MAX_DOWNLOAD_BYTES,
    )
    .await?;

    {
        let mut file = std::fs::File::open(&tmp_download)?;
        if let Err(e) = verify_tar(&mut file, public_keys, None) {
            drop(file);
            let _ = std::fs::remove_file(&tmp_download);
            return Err(UpdaterError::SignatureInvalid(e));
        }
    }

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
    timeout: Duration,
    max_bytes: u64,
) -> Result<(), UpdaterError> {
    let response = client
        .get(url)
        .timeout(timeout)
        .send()
        .await?
        .error_for_status()?;
    let mut stream = response.bytes_stream();
    let mut file = tokio::fs::File::create(dest).await?;
    use tokio::io::AsyncWriteExt;
    let mut written: u64 = 0;
    while let Some(chunk) = stream.next().await {
        let chunk = chunk?;
        written += chunk.len() as u64;
        if written > max_bytes {
            return Err(UpdaterError::DownloadTooLarge { limit: max_bytes });
        }
        file.write_all(&chunk).await?;
    }
    file.flush().await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::{Router, routing::get};
    use std::convert::Infallible;
    use tokio::net::TcpListener;

    async fn serve(router: Router) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(listener, router).await.unwrap();
        });
        format!("http://{addr}")
    }

    #[tokio::test]
    async fn download_over_cap_fails_explicitly() {
        // Due chunk da 6 byte con limite 10: il cap deve valere sul cumulativo.
        let base = serve(Router::new().route(
            "/f",
            get(|| async {
                Body::from_stream(futures::stream::iter(vec![
                    Ok::<&'static [u8], Infallible>(&b"abcdef"[..]),
                    Ok(&b"ghijkl"[..]),
                ]))
            }),
        ))
        .await;
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("out");
        let result = download_to_file(
            &reqwest::Client::new(),
            &format!("{base}/f"),
            &dest,
            Duration::from_secs(5),
            10,
        )
        .await;
        assert!(matches!(
            result,
            Err(UpdaterError::DownloadTooLarge { limit: 10 })
        ));
    }

    #[tokio::test]
    async fn download_slower_than_timeout_fails() {
        let base = serve(Router::new().route(
            "/f",
            get(|| async {
                tokio::time::sleep(Duration::from_secs(2)).await;
                "tardi"
            }),
        ))
        .await;
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("out");
        let result = download_to_file(
            &reqwest::Client::new(),
            &format!("{base}/f"),
            &dest,
            Duration::from_millis(100),
            MAX_DOWNLOAD_BYTES,
        )
        .await;
        assert!(matches!(
            result,
            Err(UpdaterError::Http(ref e)) if e.is_timeout()
        ));
    }

    /// Il timeout deve coprire anche la lettura del body: gli header arrivano
    /// subito, poi il body stalla oltre il timeout.
    #[tokio::test]
    async fn download_body_stall_hits_timeout() {
        let base = serve(Router::new().route(
            "/f",
            get(|| async {
                Body::from_stream(
                    futures::stream::once(async { Ok::<&'static [u8], Infallible>(&b"primo"[..]) })
                        .chain(futures::stream::once(async {
                            tokio::time::sleep(Duration::from_secs(3)).await;
                            Ok::<&'static [u8], Infallible>(&b"tardi"[..])
                        })),
                )
            }),
        ))
        .await;
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("out");
        let result = download_to_file(
            &reqwest::Client::new(),
            &format!("{base}/f"),
            &dest,
            Duration::from_secs(1),
            MAX_DOWNLOAD_BYTES,
        )
        .await;
        assert!(matches!(
            result,
            Err(UpdaterError::Http(ref e)) if e.is_timeout()
        ));
        assert_eq!(std::fs::read(&dest).unwrap(), b"primo");
    }
}
