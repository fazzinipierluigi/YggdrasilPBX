use crate::error::DbError;

/// Slug che non possono identificare un tenant: coincidono con il primo
/// segmento di un percorso statico montato alla radice dal server (asset
/// della UI, server function, piattaforma, wizard, `/healthz` e le rotte
/// senza prefisso del tenant di default). Il router (matchit) preferisce il
/// segmento statico al parametro `{tenant}`: un tenant con uno di questi
/// slug sarebbe irraggiungibile o finirebbe sulle rotte sbagliate.
pub const RESERVED_TENANT_SLUGS: &[&str] = &[
    "pkg",
    "fonts",
    "platform",
    "setup",
    "healthz",
    "api",
    "login",
    "logout",
    "extensions",
    "trunks",
    "queues",
    "calls",
    "outbound-routes",
    "inbound-routes",
    // Prefisso dei file statici di JsSIP e del telefono nel browser.
    "webphone",
];

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct TenantSlug(String);

impl TenantSlug {
    pub fn parse(raw: &str) -> Result<Self, DbError> {
        let len_ok = raw.len() >= 3 && raw.len() <= 32;
        let chars_ok = raw
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
        let edges_ok = !raw.starts_with('-') && !raw.ends_with('-');

        if !(len_ok && chars_ok && edges_ok) {
            Err(DbError::InvalidSlug(raw.to_string()))
        } else if RESERVED_TENANT_SLUGS.contains(&raw) {
            Err(DbError::ReservedSlug(raw.to_string()))
        } else {
            Ok(Self(raw.to_string()))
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
    fn rejects_every_reserved_slug() {
        for raw in [
            "pkg",
            "fonts",
            "platform",
            "setup",
            "healthz",
            "api",
            "login",
            "logout",
            "extensions",
            "trunks",
            "queues",
            "calls",
            "outbound-routes",
            "inbound-routes",
        ] {
            let err = TenantSlug::parse(raw).unwrap_err();
            assert_eq!(
                err.to_string(),
                format!("slug '{raw}' riservato: coincide con un percorso del server"),
                "{raw}"
            );
        }
    }

    #[test]
    fn reserved_list_matches_the_rejected_slugs() {
        assert_eq!(
            RESERVED_TENANT_SLUGS,
            &[
                "pkg",
                "fonts",
                "platform",
                "setup",
                "healthz",
                "api",
                "login",
                "logout",
                "extensions",
                "trunks",
                "queues",
                "calls",
                "outbound-routes",
                "inbound-routes",
                "webphone",
            ]
        );
    }

    /// `/webphone/` è un prefisso di file statici (spec 12b §14.5): nessun
    /// tenant può chiamarsi così.
    #[test]
    fn webphone_is_reserved() {
        assert!(matches!(
            TenantSlug::parse("webphone"),
            Err(DbError::ReservedSlug(_))
        ));
    }

    #[test]
    fn accepts_slugs_that_only_contain_a_reserved_word() {
        assert!(TenantSlug::parse("api-corp").is_ok());
        assert!(TenantSlug::parse("my-platform").is_ok());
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
