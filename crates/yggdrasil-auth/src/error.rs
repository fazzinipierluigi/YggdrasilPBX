use thiserror::Error;

#[derive(Debug, Error)]
pub enum AuthError {
    #[error("password troppo corta (minimo 8 caratteri)")]
    WeakPassword,

    #[error("errore hashing/verifica password: {0}")]
    Hash(String),

    #[error("credenziali non valide")]
    InvalidCredentials,

    #[error("username già in uso")]
    UsernameTaken,

    #[error("errore database: {0}")]
    Db(#[from] mongodb::error::Error),

    #[error("errore migrazione: {0}")]
    Migration(#[from] yggdrasil_db::DbError),

    #[error("errore lettura configurazione piattaforma: {0}")]
    PlatformConfig(String),
}

impl From<argon2::password_hash::Error> for AuthError {
    fn from(err: argon2::password_hash::Error) -> Self {
        AuthError::Hash(err.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn weak_password_has_fixed_message() {
        assert_eq!(
            AuthError::WeakPassword.to_string(),
            "password troppo corta (minimo 8 caratteri)"
        );
    }

    #[test]
    fn username_taken_has_fixed_message() {
        assert_eq!(AuthError::UsernameTaken.to_string(), "username già in uso");
    }
}
