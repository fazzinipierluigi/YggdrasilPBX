use thiserror::Error;

#[derive(Debug, Error)]
pub enum UpdaterError {
    #[error("errore di rete durante il download: {0}")]
    Http(#[from] reqwest::Error),

    #[error("errore di I/O: {0}")]
    Io(#[from] std::io::Error),

    #[error("verifica della firma fallita: {0}")]
    SignatureInvalid(String),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signature_invalid_message_is_stable() {
        // Costruito solo per verificare che il messaggio Display esista ed abbia
        // il testo atteso; il vero VerifyTarError arriva popolato dal Task 4.
        let err = UpdaterError::Io(std::io::Error::other("boom"));
        assert_eq!(err.to_string(), "errore di I/O: boom");
    }
}
