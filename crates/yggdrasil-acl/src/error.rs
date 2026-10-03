use thiserror::Error;

#[derive(Debug, Error)]
pub enum AclError {
    #[error("errore dal connection manager MongoDB: {0}")]
    Db(#[from] yggdrasil_db::DbError),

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
}
