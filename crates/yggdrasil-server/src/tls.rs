use crate::config::ServerConfigError;
use axum_server::tls_rustls::RustlsConfig;
use std::path::Path;

pub async fn load_tls_config(
    cert_path: &Path,
    key_path: &Path,
) -> Result<RustlsConfig, ServerConfigError> {
    // rustls 0.23+ richiede un CryptoProvider di default installato per
    // l'intero processo prima di costruire un ServerConfig — altrimenti
    // panica. Un secondo tentativo di installazione (es. se questa funzione
    // viene chiamata più volte nello stesso processo, o se qualcos'altro lo
    // ha già installato) è innocuo: install_default() ritorna un Err in tal
    // caso, che ignoriamo deliberatamente.
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();

    RustlsConfig::from_pem_file(cert_path, key_path)
        .await
        .map_err(|source| ServerConfigError::TlsLoad {
            cert_path: cert_path.to_path_buf(),
            key_path: key_path.to_path_buf(),
            source,
        })
}
