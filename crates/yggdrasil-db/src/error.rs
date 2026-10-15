use thiserror::Error;

#[derive(Debug, Error)]
pub enum DbError {
    #[error(
        "slug '{0}' non valido: deve essere minuscolo, alfanumerico con trattini, 3-32 caratteri"
    )]
    InvalidSlug(String),

    #[error("slug '{0}' riservato: coincide con un percorso del server")]
    ReservedSlug(String),

    #[error("errore di connessione o query MongoDB: {0}")]
    Connection(#[from] mongodb::error::Error),

    #[error("migrazione versione {version} fallita: {source}")]
    MigrationFailed {
        version: u32,
        #[source]
        source: Box<DbError>,
    },

    #[error("tenant '{0}' non trovato")]
    TenantNotFound(String),

    #[error("tenant '{0}' non è attivo")]
    TenantNotActive(String),
}

/// Riconosce un errore di chiave duplicata MongoDB (codice 11000) su una scrittura.
pub fn is_duplicate_key_error(error: &mongodb::error::Error) -> bool {
    matches!(
        error.kind.as_ref(),
        mongodb::error::ErrorKind::Write(mongodb::error::WriteFailure::WriteError(write_error))
            if write_error.code == 11000
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invalid_slug_message_includes_value() {
        let err = DbError::InvalidSlug("Not_Valid".to_string());
        assert_eq!(
            err.to_string(),
            "slug 'Not_Valid' non valido: deve essere minuscolo, alfanumerico con trattini, 3-32 caratteri"
        );
    }

    #[test]
    fn tenant_not_found_message_includes_slug() {
        let err = DbError::TenantNotFound("acme".to_string());
        assert_eq!(err.to_string(), "tenant 'acme' non trovato");
    }

    #[test]
    fn tenant_not_active_message_includes_slug() {
        let err = DbError::TenantNotActive("acme".to_string());
        assert_eq!(err.to_string(), "tenant 'acme' non è attivo");
    }

    #[test]
    fn migration_failed_message_includes_version_and_wraps_source() {
        let err = DbError::MigrationFailed {
            version: 3,
            source: Box::new(DbError::TenantNotFound("acme".to_string())),
        };
        assert_eq!(
            err.to_string(),
            "migrazione versione 3 fallita: tenant 'acme' non trovato"
        );
        assert!(std::error::Error::source(&err).is_some());
    }
}
