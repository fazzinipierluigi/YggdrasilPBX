use axum::{Router, routing::get};
use std::io::Cursor;
use std::os::unix::fs::symlink;
use tokio::net::TcpListener;
use yggdrasil_updater::{VersionedInstall, current_version, install_from_url};
use zipsign_api::SigningKey;

fn build_signed_tarball(signing_key: &SigningKey) -> Vec<u8> {
    // 1. costruisci un .tar.gz originale in memoria, con un unico file "marker.txt"
    let mut original_gz = Vec::new();
    {
        let encoder =
            flate2::write::GzEncoder::new(&mut original_gz, flate2::Compression::default());
        let mut builder = tar::Builder::new(encoder);
        let content = b"contenuto di prova";
        let mut header = tar::Header::new_gnu();
        header.set_size(content.len() as u64);
        header.set_cksum();
        builder
            .append_data(&mut header, "marker.txt", &content[..])
            .unwrap();
        builder.into_inner().unwrap().finish().unwrap();
    }

    // 2. firma il .tar.gz con zipsign-api (feature sign-tar)
    let mut signed = Vec::new();
    zipsign_api::sign::copy_and_sign_tar(
        &mut Cursor::new(original_gz),
        &mut Cursor::new(&mut signed),
        std::slice::from_ref(signing_key),
        None,
    )
    .unwrap();
    signed
}

async fn start_artifact_server(body: Vec<u8>) -> String {
    let app = Router::new().route(
        "/artifact.tar.gz",
        get(move || {
            let body = body.clone();
            async move { body }
        }),
    );
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    format!("http://{addr}/artifact.tar.gz")
}

fn test_signing_key() -> SigningKey {
    SigningKey::from_bytes(&[7u8; 32])
}

#[tokio::test]
async fn install_from_url_downloads_verifies_and_installs() {
    let signing_key = test_signing_key();
    let body = build_signed_tarball(&signing_key);
    let url = start_artifact_server(body).await;
    let tmp = tempfile::tempdir().unwrap();
    let client = reqwest::Client::new();

    let installed = install_from_url(
        &client,
        &url,
        &[signing_key.verifying_key()],
        VersionedInstall {
            component: "asterisk".to_string(),
            version: "22.0.1".to_string(),
            root: tmp.path().to_path_buf(),
        },
    )
    .await
    .unwrap();

    assert!(installed.path.join("marker.txt").is_file());
    assert_eq!(
        std::fs::canonicalize(&installed.current_symlink).unwrap(),
        std::fs::canonicalize(&installed.path).unwrap()
    );
}

#[tokio::test]
async fn install_from_url_is_idempotent_on_second_call() {
    let signing_key = test_signing_key();
    let body = build_signed_tarball(&signing_key);
    let url = start_artifact_server(body).await;
    let tmp = tempfile::tempdir().unwrap();
    let client = reqwest::Client::new();
    let target = || VersionedInstall {
        component: "asterisk".to_string(),
        version: "22.0.1".to_string(),
        root: tmp.path().to_path_buf(),
    };

    install_from_url(&client, &url, &[signing_key.verifying_key()], target())
        .await
        .unwrap();
    let second = install_from_url(&client, &url, &[signing_key.verifying_key()], target())
        .await
        .unwrap();

    assert!(second.path.join("marker.txt").is_file());
}

#[tokio::test]
async fn install_from_url_rejects_wrong_signing_key() {
    let signing_key = test_signing_key();
    let wrong_key = SigningKey::from_bytes(&[9u8; 32]);
    let body = build_signed_tarball(&signing_key);
    let url = start_artifact_server(body).await;
    let tmp = tempfile::tempdir().unwrap();
    let client = reqwest::Client::new();

    let result = install_from_url(
        &client,
        &url,
        &[wrong_key.verifying_key()],
        VersionedInstall {
            component: "asterisk".to_string(),
            version: "22.0.1".to_string(),
            root: tmp.path().to_path_buf(),
        },
    )
    .await;

    assert!(matches!(
        result,
        Err(yggdrasil_updater::UpdaterError::SignatureInvalid(_))
    ));
    assert!(
        !tmp.path()
            .join("versions")
            .join("asterisk")
            .join("22.0.1")
            .exists()
    );
}

#[test]
fn current_version_is_none_when_symlink_absent() {
    let tmp = tempfile::tempdir().unwrap();

    let result = current_version(tmp.path(), "asterisk").unwrap();

    assert!(result.is_none());
}

#[test]
fn current_version_resolves_the_symlink_target() {
    let tmp = tempfile::tempdir().unwrap();
    let component_dir = tmp.path().join("versions").join("asterisk");
    std::fs::create_dir_all(&component_dir).unwrap();
    let target = component_dir.join("22.0.1");
    std::fs::create_dir_all(&target).unwrap();
    symlink(&target, component_dir.join("current")).unwrap();

    let result = current_version(tmp.path(), "asterisk").unwrap();

    assert_eq!(result, Some(target));
}

#[test]
fn current_version_resolves_a_relative_symlink_target() {
    let tmp = tempfile::tempdir().unwrap();
    let component_dir = tmp.path().join("versions").join("asterisk");
    std::fs::create_dir_all(&component_dir).unwrap();
    std::fs::create_dir_all(component_dir.join("22.0.1")).unwrap();
    // symlink stored as a RELATIVE path, as some tools/installers do
    symlink("22.0.1", component_dir.join("current")).unwrap();

    let result = current_version(tmp.path(), "asterisk").unwrap();

    assert_eq!(result, Some(component_dir.join("22.0.1")));
}

/// Nomi delle voci temporanee (`*.tmp`) rimaste nella directory del
/// componente `asterisk`.
fn temporary_leftovers(root: &std::path::Path) -> Vec<String> {
    let component_dir = root.join("versions").join("asterisk");
    let Ok(entries) = std::fs::read_dir(component_dir) else {
        return Vec::new();
    };
    entries
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name.ends_with(".tmp"))
        .collect()
}

fn asterisk_target(root: &std::path::Path) -> VersionedInstall {
    VersionedInstall {
        component: "asterisk".to_string(),
        version: "22.0.1".to_string(),
        root: root.to_path_buf(),
    }
}

/// Server che manda un primo pezzo di body e poi `tail`: un errore (la
/// connessione si interrompe a metà) oppure uno stallo senza fine.
async fn start_partial_body_server(stall_forever: bool) -> String {
    use axum::body::Body;
    use futures::StreamExt;

    let app = Router::new().route(
        "/artifact.tar.gz",
        get(move || async move {
            let first = futures::stream::once(async {
                Ok::<Vec<u8>, std::io::Error>(b"inizio del download".to_vec())
            });
            let tail = futures::stream::once(async move {
                if stall_forever {
                    std::future::pending::<()>().await;
                } else {
                    // L'errore arriva dopo che il client ha ricevuto header e
                    // primo pezzo: il file parziale esiste già.
                    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
                }
                Err::<Vec<u8>, std::io::Error>(std::io::Error::other("connessione interrotta"))
            });
            Body::from_stream(first.chain(tail))
        }),
    );
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    format!("http://{addr}/artifact.tar.gz")
}

#[tokio::test]
async fn interrupted_download_leaves_no_temporary_file() {
    let url = start_partial_body_server(false).await;
    let tmp = tempfile::tempdir().unwrap();
    let client = reqwest::Client::new();

    let result = install_from_url(
        &client,
        &url,
        &[test_signing_key().verifying_key()],
        asterisk_target(tmp.path()),
    )
    .await;

    assert!(result.is_err(), "il download interrotto deve fallire");
    assert_eq!(temporary_leftovers(tmp.path()), Vec::<String>::new());
}

#[tokio::test]
async fn unextractable_archive_leaves_no_temporary_file_or_directory() {
    // Un gzip valido e firmato che non contiene un tar: la firma passa,
    // l'estrazione fallisce.
    let signing_key = test_signing_key();
    let mut not_a_tar_gz = Vec::new();
    {
        use std::io::Write;
        let mut encoder =
            flate2::write::GzEncoder::new(&mut not_a_tar_gz, flate2::Compression::default());
        encoder.write_all(&[0xFFu8; 4096]).unwrap();
        encoder.finish().unwrap();
    }
    let mut signed = Vec::new();
    zipsign_api::sign::copy_and_sign_tar(
        &mut Cursor::new(not_a_tar_gz),
        &mut Cursor::new(&mut signed),
        std::slice::from_ref(&signing_key),
        None,
    )
    .unwrap();
    let url = start_artifact_server(signed).await;
    let tmp = tempfile::tempdir().unwrap();
    let client = reqwest::Client::new();

    let result = install_from_url(
        &client,
        &url,
        &[signing_key.verifying_key()],
        asterisk_target(tmp.path()),
    )
    .await;

    assert!(
        matches!(result, Err(yggdrasil_updater::UpdaterError::Io(_))),
        "l'estrazione di un archivio non valido deve fallire con un errore di I/O"
    );
    assert_eq!(temporary_leftovers(tmp.path()), Vec::<String>::new());
}

/// Lo shutdown del servizio può cancellare l'installazione a metà download
/// (il future viene abbandonato): anche in quel caso non deve restare nulla.
#[tokio::test]
async fn cancelled_download_leaves_no_temporary_file() {
    let url = start_partial_body_server(true).await;
    let tmp = tempfile::tempdir().unwrap();
    let client = reqwest::Client::new();

    let outcome = tokio::time::timeout(
        std::time::Duration::from_millis(800),
        install_from_url(
            &client,
            &url,
            &[test_signing_key().verifying_key()],
            asterisk_target(tmp.path()),
        ),
    )
    .await;

    assert!(
        outcome.is_err(),
        "il download in stallo deve essere ancora in corso quando viene cancellato"
    );
    assert_eq!(temporary_leftovers(tmp.path()), Vec::<String>::new());
}
