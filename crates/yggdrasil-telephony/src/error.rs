use thiserror::Error;

#[derive(Debug, Error)]
pub enum TelephonyError {
    #[error("esiste già un'entità con questo identificatore")]
    AlreadyExists,

    #[error("errore database: {0}")]
    Db(#[from] mongodb::error::Error),

    #[error("errore migrazione/tenant: {0}")]
    Migration(#[from] yggdrasil_db::DbError),

    #[error("errore di I/O: {0}")]
    Io(#[from] std::io::Error),

    #[error("identificatore non valido: {0}")]
    InvalidIdentifier(String),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn already_exists_has_fixed_message() {
        assert_eq!(
            TelephonyError::AlreadyExists.to_string(),
            "esiste già un'entità con questo identificatore"
        );
    }
}
