use thiserror::Error;

#[derive(Debug, Error)]
pub enum AriError {
    #[error("errore HTTP verso ARI: {0}")]
    Http(#[from] reqwest::Error),

    #[error("credenziali ARI non valide")]
    Unauthorized,

    #[error("risposta ARI inattesa: HTTP {0}")]
    UnexpectedStatus(u16),
}

impl AriError {
    /// Lo stesso errore senza l'URL della richiesta, per i log: l'URL di
    /// ARI porta nella query endpoint, variabili e destinazioni, che possono
    /// contenere numeri di telefono.
    pub fn without_url(self) -> Self {
        match self {
            AriError::Http(error) => AriError::Http(error.without_url()),
            other => other,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unauthorized_has_fixed_message() {
        let err = AriError::Unauthorized;
        assert_eq!(err.to_string(), "credenziali ARI non valide");
    }

    #[tokio::test]
    async fn without_url_drops_the_request_url() {
        // Porta 9 (discard) su localhost: la connessione è rifiutata.
        let error: AriError =
            reqwest::get("http://127.0.0.1:9/ari/channels?endpoint=PJSIP/acme-101")
                .await
                .unwrap_err()
                .into();
        assert!(error.to_string().contains("acme-101"), "{error}");
        let quiet = error.without_url().to_string();
        assert!(!quiet.contains("acme-101"), "{quiet}");
    }

    #[test]
    fn unexpected_status_message_includes_code() {
        let err = AriError::UnexpectedStatus(503);
        assert_eq!(err.to_string(), "risposta ARI inattesa: HTTP 503");
    }
}
