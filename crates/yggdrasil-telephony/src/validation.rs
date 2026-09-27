use crate::error::TelephonyError;

/// Identificatore usato come componente di un nome di sezione PJSIP
/// qualificato (`{tenant_slug}-{identificatore}`) o come nome di un membro
/// di coda (`PJSIP/{tenant_slug}-{membro}`). Deve escludere il trattino: è
/// quello che garantisce che `{slug}-{id}` sia sempre decomponibile in modo
/// univoco anche se `TenantSlug` ammette il trattino (altrimenti tenant
/// "acme" + id "corp-100" collide con tenant "acme-corp" + id "100").
pub(crate) fn validate_identifier(value: &str) -> Result<(), TelephonyError> {
    if value.is_empty() || value.len() > 64 {
        return Err(TelephonyError::InvalidIdentifier(format!(
            "'{value}': deve essere non vuoto e lungo al massimo 64 caratteri"
        )));
    }
    if !value.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        return Err(TelephonyError::InvalidIdentifier(format!(
            "'{value}': solo lettere ASCII, cifre e '_' sono ammessi"
        )));
    }
    Ok(())
}

/// Valore di configurazione libero (host/username/password di un trunk) che
/// finisce comunque, senza escaping, dentro una riga `chiave = valore` di
/// `pjsip.conf`. Non richiede un charset ristretto (host puo' essere un
/// dominio con punti, password puo' avere simboli) ma deve escludere i
/// caratteri che permetterebbero di terminare la riga/sezione corrente e
/// iniettarne una nuova.
pub(crate) fn validate_config_value(value: &str) -> Result<(), TelephonyError> {
    if value.is_empty() {
        return Err(TelephonyError::InvalidIdentifier(
            "il valore non può essere vuoto".to_string(),
        ));
    }
    if value.contains(['\n', '\r', '[', ']', ';', '=']) {
        return Err(TelephonyError::InvalidIdentifier(format!(
            "'{value}': non può contenere newline, '[', ']', ';' o '='"
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validate_identifier_rejects_hyphen() {
        assert!(matches!(
            validate_identifier("corp-100"),
            Err(TelephonyError::InvalidIdentifier(_))
        ));
    }

    #[test]
    fn validate_identifier_rejects_empty() {
        assert!(matches!(
            validate_identifier(""),
            Err(TelephonyError::InvalidIdentifier(_))
        ));
    }

    #[test]
    fn validate_identifier_rejects_too_long() {
        let value = "a".repeat(65);
        assert!(matches!(
            validate_identifier(&value),
            Err(TelephonyError::InvalidIdentifier(_))
        ));
    }

    #[test]
    fn validate_identifier_accepts_alphanumeric_and_underscore() {
        assert!(validate_identifier("corp_100").is_ok());
        assert!(validate_identifier("100").is_ok());
    }

    #[test]
    fn validate_config_value_rejects_injection_characters() {
        assert!(validate_config_value("host\n[injected]").is_err());
        assert!(validate_config_value("host;type=endpoint").is_err());
        assert!(validate_config_value("host=value").is_err());
        assert!(validate_config_value("[host]").is_err());
    }

    #[test]
    fn validate_config_value_accepts_domain_with_dots() {
        assert!(validate_config_value("sip.provider.test").is_ok());
    }

    #[test]
    fn validate_config_value_rejects_empty() {
        assert!(validate_config_value("").is_err());
    }
}
