use thiserror::Error;

#[derive(Debug, Error)]
pub enum AclError {
    #[error("errore dal connection manager MongoDB: {0}")]
    Db(#[from] yggdrasil_db::DbError),

    #[error("permesso negato: modulo {module:?} richiede {required:?}, posseduto {actual:?}")]
    Forbidden {
        module: crate::module::Module,
        required: crate::module::Level,
        actual: crate::module::Level,
    },

    #[error("ruolo '{0}' non trovato")]
    RoleNotFound(String),

    #[error("il grant breakglass è scaduto")]
    BreakglassExpired,

    #[error("attivazione --global non autorizzata dalla configurazione")]
    BreakglassNotAuthorized,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn breakglass_expired_has_fixed_message() {
        let err = AclError::BreakglassExpired;
        assert_eq!(err.to_string(), "il grant breakglass è scaduto");
    }

    #[test]
    fn breakglass_not_authorized_has_fixed_message() {
        let err = AclError::BreakglassNotAuthorized;
        assert_eq!(
            err.to_string(),
            "attivazione --global non autorizzata dalla configurazione"
        );
    }

    #[test]
    fn role_not_found_message_includes_slug() {
        let err = AclError::RoleNotFound("editor".to_string());
        assert_eq!(err.to_string(), "ruolo 'editor' non trovato");
    }

    #[test]
    fn forbidden_message_includes_module_and_levels() {
        use crate::module::{Level, Module};
        let err = AclError::Forbidden {
            module: Module::Extensions,
            required: Level::Scrittura,
            actual: Level::Lettura,
        };
        assert_eq!(
            err.to_string(),
            "permesso negato: modulo Extensions richiede Scrittura, posseduto Lettura"
        );
    }
}
