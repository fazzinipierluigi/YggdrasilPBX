use axum::{Router, routing::get};
use std::io::Cursor;
use tokio::net::TcpListener;
use yggdrasil_asterisk_supervisor::{BackoffConfig, SupervisorConfig, ensure_installed};
use zipsign_api::SigningKey;

fn build_signed_tarball(signing_key: &SigningKey) -> Vec<u8> {
    let mut original_gz = Vec::new();
    {
        let encoder =
            flate2::write::GzEncoder::new(&mut original_gz, flate2::Compression::default());
        let mut builder = tar::Builder::new(encoder);
        let content = b"#!/bin/sh\necho fake asterisk binary\n";
        let mut header = tar::Header::new_gnu();
        header.set_size(content.len() as u64);
        header.set_mode(0o755);
        header.set_cksum();
        builder
            .append_data(&mut header, "asterisk", &content[..])
            .unwrap();
        builder.into_inner().unwrap().finish().unwrap();
    }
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

fn test_config(
    data_dir: std::path::PathBuf,
    download_url: String,
    signing_key: &SigningKey,
) -> SupervisorConfig {
    SupervisorConfig {
        data_dir: data_dir.clone(),
        config_dir: data_dir.join("etc"),
        download_url,
        public_keys: vec![signing_key.verifying_key()],
        version: "22.0.1".to_string(),
        ari_port: 8088,
        ari_username: "yggdrasil".to_string(),
        ari_password: "changeme".to_string(),
        health_check_interval: std::time::Duration::from_secs(1),
        max_consecutive_health_check_failures: 3,
        restart_backoff: BackoffConfig {
            initial_delay: std::time::Duration::from_secs(1),
            max_delay: std::time::Duration::from_secs(30),
            multiplier: 2.0,
        },
    }
}

#[tokio::test]
async fn ensure_installed_downloads_when_absent() {
    let signing_key = SigningKey::from_bytes(&[3u8; 32]);
    let body = build_signed_tarball(&signing_key);
    let url = start_artifact_server(body).await;
    let tmp = tempfile::tempdir().unwrap();
    let config = test_config(tmp.path().to_path_buf(), url, &signing_key);

    let path = ensure_installed(&config).await.unwrap();

    assert!(path.join("asterisk").is_file());
}

#[tokio::test]
async fn ensure_installed_is_idempotent_on_second_call() {
    let signing_key = SigningKey::from_bytes(&[3u8; 32]);
    let body = build_signed_tarball(&signing_key);
    let url = start_artifact_server(body).await;
    let tmp = tempfile::tempdir().unwrap();
    let config = test_config(tmp.path().to_path_buf(), url, &signing_key);

    ensure_installed(&config).await.unwrap();
    let path = ensure_installed(&config).await.unwrap();

    assert!(path.join("asterisk").is_file());
}
