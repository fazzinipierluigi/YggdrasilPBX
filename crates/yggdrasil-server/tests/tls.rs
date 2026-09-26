use rcgen::{CertifiedKey, generate_simple_self_signed};
use std::io::Write;
use yggdrasil_server::{ServerConfigError, load_tls_config};

fn init_crypto_provider() {
    let _ = rustls::crypto::ring::default_provider().install_default();
}

fn write_self_signed_cert_and_key() -> (tempfile::TempPath, tempfile::TempPath) {
    let CertifiedKey { cert, signing_key } =
        generate_simple_self_signed(vec!["localhost".to_string()]).unwrap();

    let mut cert_file = tempfile::NamedTempFile::new().unwrap();
    cert_file.write_all(cert.pem().as_bytes()).unwrap();

    let mut key_file = tempfile::NamedTempFile::new().unwrap();
    key_file
        .write_all(signing_key.serialize_pem().as_bytes())
        .unwrap();

    (cert_file.into_temp_path(), key_file.into_temp_path())
}

#[tokio::test]
async fn loads_a_valid_self_signed_cert_and_key() {
    init_crypto_provider();
    let (cert_path, key_path) = write_self_signed_cert_and_key();

    let result = load_tls_config(&cert_path, &key_path).await;

    assert!(result.is_ok());
}

#[tokio::test]
async fn rejects_a_missing_cert_file() {
    init_crypto_provider();
    let (_cert_path, key_path) = write_self_signed_cert_and_key();
    let missing = std::path::Path::new("/nonexistent/cert.pem");

    let err = load_tls_config(missing, &key_path).await.unwrap_err();

    assert!(matches!(err, ServerConfigError::TlsLoad { .. }));
}

#[tokio::test]
async fn rejects_a_corrupted_cert_file() {
    init_crypto_provider();
    let (_cert_path, key_path) = write_self_signed_cert_and_key();
    let mut corrupted = tempfile::NamedTempFile::new().unwrap();
    corrupted.write_all(b"this is not a certificate").unwrap();
    let corrupted_path = corrupted.into_temp_path();

    let err = load_tls_config(&corrupted_path, &key_path)
        .await
        .unwrap_err();

    assert!(matches!(err, ServerConfigError::TlsLoad { .. }));
}
