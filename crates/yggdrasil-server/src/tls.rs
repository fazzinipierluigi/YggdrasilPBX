use crate::config::ServerConfigError;
use axum_server::tls_rustls::RustlsConfig;
use std::path::Path;

pub async fn load_tls_config(
    cert_path: &Path,
    key_path: &Path,
) -> Result<RustlsConfig, ServerConfigError> {
    RustlsConfig::from_pem_file(cert_path, key_path)
        .await
        .map_err(|source| ServerConfigError::TlsLoad {
            cert_path: cert_path.to_path_buf(),
            key_path: key_path.to_path_buf(),
            source,
        })
}
