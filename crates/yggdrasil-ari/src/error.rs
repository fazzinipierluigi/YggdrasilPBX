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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unauthorized_has_fixed_message() {
        let err = AriError::Unauthorized;
        assert_eq!(err.to_string(), "credenziali ARI non valide");
    }

    #[test]
    fn unexpected_status_message_includes_code() {
        let err = AriError::UnexpectedStatus(503);
        assert_eq!(err.to_string(), "risposta ARI inattesa: HTTP 503");
    }
}
