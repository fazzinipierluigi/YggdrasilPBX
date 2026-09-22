use crate::error::DbError;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct TenantSlug(String);

impl TenantSlug {
    pub fn parse(raw: &str) -> Result<Self, DbError> {
        let len_ok = raw.len() >= 3 && raw.len() <= 32;
        let chars_ok = raw
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
        let edges_ok = !raw.starts_with('-') && !raw.ends_with('-');

        if len_ok && chars_ok && edges_ok {
            Ok(Self(raw.to_string()))
        } else {
            Err(DbError::InvalidSlug(raw.to_string()))
        }
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub(crate) fn database_name(&self) -> String {
        format!("tenant_{}", self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_valid_slug() {
        let slug = TenantSlug::parse("acme-corp").unwrap();
        assert_eq!(slug.as_str(), "acme-corp");
    }

    #[test]
    fn database_name_has_tenant_prefix() {
        let slug = TenantSlug::parse("acme").unwrap();
        assert_eq!(slug.database_name(), "tenant_acme");
    }

    #[test]
    fn rejects_uppercase() {
        assert!(TenantSlug::parse("Acme").is_err());
    }

    #[test]
    fn rejects_underscore() {
        assert!(TenantSlug::parse("acme_corp").is_err());
    }

    #[test]
    fn rejects_leading_hyphen() {
        assert!(TenantSlug::parse("-acme").is_err());
    }

    #[test]
    fn rejects_trailing_hyphen() {
        assert!(TenantSlug::parse("acme-").is_err());
    }

    #[test]
    fn rejects_too_short() {
        assert!(TenantSlug::parse("ab").is_err());
    }

    #[test]
    fn rejects_too_long() {
        let raw = "a".repeat(33);
        assert!(TenantSlug::parse(&raw).is_err());
    }

    #[test]
    fn accepts_minimum_length() {
        assert!(TenantSlug::parse("abc").is_ok());
    }

    #[test]
    fn accepts_maximum_length() {
        let raw = "a".repeat(32);
        assert!(TenantSlug::parse(&raw).is_ok());
    }

    #[test]
    fn error_message_contains_original_value() {
        let err = TenantSlug::parse("Bad Slug").unwrap_err();
        assert_eq!(
            err.to_string(),
            "slug 'Bad Slug' non valido: deve essere minuscolo, alfanumerico con trattini, 3-32 caratteri"
        );
    }
}
