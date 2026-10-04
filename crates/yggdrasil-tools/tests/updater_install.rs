//! Un tarball fatto come quello di `asterisk-build` (voci `./`, come
//! `tar -C dir .`) e firmato con `sign_tarball` viene installato dalla
//! funzione reale dell'updater, `install_from_url`.

use axum::{Router, routing::get};
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use tokio::net::TcpListener;
use yggdrasil_tools::{generate_key_pair, sign_tarball};
use yggdrasil_updater::{UpdaterError, VersionedInstall, install_from_url};
use zipsign_api::VerifyingKey;

/// Crea in `tarball` un `.tar.gz` con lo stesso comando di
/// `container-build.sh` (`tar -C <dir> -czf <file> .`): le voci iniziano con
/// `./`. Contenuto: un eseguibile `0755`, una sottodirectory con un file e un
/// symlink relativo.
fn write_build_like_tarball(work: &Path, tarball: &Path) {
    let pkg = work.join("pkg");
    std::fs::create_dir_all(pkg.join("lib")).unwrap();
    std::fs::write(pkg.join("asterisk"), b"#!/bin/sh\nexit 0\n").unwrap();
    std::fs::set_permissions(pkg.join("asterisk"), std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::write(pkg.join("lib/libasteriskssl.so.1"), b"libreria finta").unwrap();
    std::os::unix::fs::symlink("libasteriskssl.so.1", pkg.join("lib/libasteriskssl.so")).unwrap();

    let status = std::process::Command::new("tar")
        .arg("-C")
        .arg(&pkg)
        .arg("-czf")
        .arg(tarball)
        .arg(".")
        .status()
        .unwrap();
    assert!(status.success(), "tar deve creare il tarball di prova");

    let listing = std::process::Command::new("tar")
        .arg("-tzf")
        .arg(tarball)
        .output()
        .unwrap();
    let listing = String::from_utf8(listing.stdout).unwrap();
    assert!(
        listing.lines().any(|line| line == "./asterisk"),
        "le voci del tarball devono iniziare con `./`, trovate: {listing}"
    );
}

async fn serve_file(path: &Path) -> String {
    let body = std::fs::read(path).unwrap();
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

/// La chiave pubblica scritta da `gen-key` (32 byte), nel tipo che l'updater
/// riceve.
fn read_verifying_key(path: &Path) -> VerifyingKey {
    let bytes: [u8; 32] = std::fs::read(path).unwrap().try_into().unwrap();
    VerifyingKey::from_bytes(&bytes).unwrap()
}

fn asterisk_target(root: &Path) -> VersionedInstall {
    VersionedInstall {
        component: "asterisk".to_string(),
        version: "22.11.0".to_string(),
        root: root.to_path_buf(),
    }
}

#[tokio::test]
async fn updater_installs_a_tarball_signed_by_sign_tarball() {
    let dir = tempfile::tempdir().unwrap();
    let private = dir.path().join("chiave.priv");
    let public = dir.path().join("chiave.pub");
    let tarball = dir.path().join("artefatto.tar.gz");
    generate_key_pair(&private, &public).unwrap();
    write_build_like_tarball(dir.path(), &tarball);
    sign_tarball(&private, &tarball).unwrap();
    let url = serve_file(&tarball).await;
    let root = dir.path().join("data");

    let installed = install_from_url(
        &reqwest::Client::new(),
        &url,
        &[read_verifying_key(&public)],
        asterisk_target(&root),
    )
    .await
    .unwrap();

    assert_eq!(installed.path, root.join("versions/asterisk/22.11.0"));
    let binary = installed.path.join("asterisk");
    assert!(binary.is_file());
    assert_eq!(
        std::fs::metadata(&binary).unwrap().permissions().mode() & 0o777,
        0o755,
        "il bit eseguibile deve sopravvivere all'installazione"
    );
    assert!(installed.path.join("lib").is_dir());
    assert_eq!(
        std::fs::read(installed.path.join("lib/libasteriskssl.so.1")).unwrap(),
        b"libreria finta"
    );
    let link = installed.path.join("lib/libasteriskssl.so");
    assert!(
        std::fs::symlink_metadata(&link)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert_eq!(
        std::fs::read_link(&link).unwrap(),
        Path::new("libasteriskssl.so.1"),
        "il symlink deve restare relativo"
    );
    assert_eq!(std::fs::read(&link).unwrap(), b"libreria finta");
    assert_eq!(
        std::fs::canonicalize(&installed.current_symlink).unwrap(),
        std::fs::canonicalize(&installed.path).unwrap()
    );
}

#[tokio::test]
async fn updater_rejects_a_signed_tarball_with_another_public_key() {
    let dir = tempfile::tempdir().unwrap();
    let private = dir.path().join("chiave.priv");
    let public = dir.path().join("chiave.pub");
    let other_private = dir.path().join("altra.priv");
    let other_public = dir.path().join("altra.pub");
    let tarball = dir.path().join("artefatto.tar.gz");
    generate_key_pair(&private, &public).unwrap();
    generate_key_pair(&other_private, &other_public).unwrap();
    write_build_like_tarball(dir.path(), &tarball);
    sign_tarball(&private, &tarball).unwrap();
    let url = serve_file(&tarball).await;
    let root = dir.path().join("data");

    let result = install_from_url(
        &reqwest::Client::new(),
        &url,
        &[read_verifying_key(&other_public)],
        asterisk_target(&root),
    )
    .await;

    assert!(matches!(result, Err(UpdaterError::SignatureInvalid(_))));
    assert!(!root.join("versions/asterisk/22.11.0").exists());
}
