use thiserror::Error;
use zipsign_api::verify::VerifyTarError;

#[derive(Debug, Error)]
pub enum UpdaterError {
    #[error("errore di rete durante il download: {0}")]
    Http(#[from] reqwest::Error),

    #[error("errore di I/O: {0}")]
    Io(#[from] std::io::Error),

    #[error("verifica della firma fallita: {0}")]
    SignatureInvalid(#[from] VerifyTarError),

    #[error("download oltre il limite di {limit} byte")]
    DownloadTooLarge { limit: u64 },
}
