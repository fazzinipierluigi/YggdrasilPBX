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
