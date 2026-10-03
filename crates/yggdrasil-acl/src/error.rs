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

    #[error(
        "durata breakglass non valida: expires_at deve essere futuro e non oltre {max_hours} ore"
    )]
    BreakglassInvalidDuration { max_hours: u64 },

    #[error(
        "inventario permessi vuoto: nessuna PermissionDeclaration linkata nel binario corrente"
    )]
    EmptyPermissionInventory,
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
    fn breakglass_invalid_duration_message_includes_max_hours() {
        let err = AclError::BreakglassInvalidDuration { max_hours: 24 };
        assert_eq!(
            err.to_string(),
            "durata breakglass non valida: expires_at deve essere futuro e non oltre 24 ore"
        );
    }

    #[test]
    fn empty_permission_inventory_has_fixed_message() {
        let err = AclError::EmptyPermissionInventory;
        assert_eq!(
            err.to_string(),
            "inventario permessi vuoto: nessuna PermissionDeclaration linkata nel binario corrente"
        );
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
