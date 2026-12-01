use crate::error::TelephonyError;

/// Identificatore usato come componente di un nome di sezione PJSIP
/// qualificato (`{tenant_slug}-{identificatore}`) o come nome di un membro
/// di coda (`PJSIP/{tenant_slug}-{membro}`). Deve escludere il trattino: è
/// quello che garantisce che `{slug}-{id}` sia sempre decomponibile in modo
/// univoco anche se `TenantSlug` ammette il trattino (altrimenti tenant
/// "acme" + id "corp-100" collide con tenant "acme-corp" + id "100").
pub fn validate_identifier(value: &str) -> Result<(), TelephonyError> {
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

/// Nome riservato: nella UI `/{t}/admin/trunks/new` (e lo stesso per rotte,
/// interni e code) è la pagina di creazione, quindi un trunk, una rotta, un
/// interno o una coda con questo nome (o numero) non avrebbe la pagina di
/// dettaglio.
pub const RESERVED_NAME: &str = "new";

/// Nome di un trunk o di una rotta, numero di un interno o di una coda: un
/// identificatore ([`validate_identifier`]) diverso da [`RESERVED_NAME`].
/// Vale in creazione (nome e numero non si possono cambiare); i membri di una
/// coda restano [`validate_identifier`].
pub fn validate_name(value: &str) -> Result<(), TelephonyError> {
    validate_identifier(value)?;
    if value == RESERVED_NAME {
        return Err(TelephonyError::InvalidIdentifier(format!(
            "'{RESERVED_NAME}' è riservato: scegliere un altro nome"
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
pub fn validate_config_value(value: &str) -> Result<(), TelephonyError> {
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

/// Host di un trunk: un hostname (etichette di lettere ASCII, cifre e `-`,
/// separate da punti) oppure un singolo indirizzo IP. Finisce in
/// `match = {host}` della sezione `identify`, che accetterebbe anche reti
/// (`0.0.0.0/0`) ed elenchi separati da virgole: con quelli il trunk di un
/// tenant riconoscerebbe come proprie le chiamate di chiunque. Restituisce
/// `InvalidIdentifier` come `validate_config_value`, che applica per primo.
pub fn validate_host(value: &str) -> Result<(), TelephonyError> {
    validate_config_value(value)?;
    let is_hostname = value.len() <= 253
        && value.split('.').all(|label| {
            (1..=63).contains(&label.len())
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
        });
    if is_hostname || value.parse::<std::net::IpAddr>().is_ok() {
        Ok(())
    } else {
        Err(TelephonyError::InvalidIdentifier(format!(
            "host '{}': un nome (lettere, cifre, '-' e '.') oppure un singolo indirizzo IP, senza reti né elenchi",
            value.escape_debug()
        )))
    }
}

/// Pattern di una rotta in uscita, scritto come `exten => {pattern},...` in
/// `extensions.conf`: un numero esatto (`0-9 * # +`) oppure `_` seguito da
/// cifre e dai metacaratteri di Asterisk `X Z N . ! [ ] -`. 1-40 caratteri.
/// Nessun altro carattere: virgole, punti e virgola, newline e spazi
/// spezzerebbero la riga.
pub fn validate_pattern(value: &str) -> Result<(), TelephonyError> {
    let length = value.chars().count();
    let valid = (1..=40).contains(&length)
        && match value.strip_prefix('_') {
            Some(rest) => {
                !rest.is_empty()
                    && rest
                        .chars()
                        .all(|c| c.is_ascii_digit() || "XZN.![]-".contains(c))
            }
            None => value
                .chars()
                .all(|c| c.is_ascii_digit() || "*#+".contains(c)),
        };
    if valid {
        Ok(())
    } else {
        Err(TelephonyError::InvalidValue(format!(
            "pattern '{}': un numero (cifre, '*', '#', '+') oppure '_' seguito da cifre e 'X Z N . ! [ ] -', 1-40 caratteri",
            value.escape_debug()
        )))
    }
}

/// Cifre aggiunte in testa al numero composto: `0-9 + * #`, 0-20 caratteri.
pub fn validate_prepend(value: &str) -> Result<(), TelephonyError> {
    if value.chars().count() <= 20
        && value
            .chars()
            .all(|c| c.is_ascii_digit() || "+*#".contains(c))
    {
        Ok(())
    } else {
        Err(TelephonyError::InvalidValue(format!(
            "prefisso '{}': solo cifre, '+', '*' e '#', al massimo 20 caratteri",
            value.escape_debug()
        )))
    }
}

/// Prefisso di un numero (condizione di una regola in uscita, riga di un
/// listino): solo cifre, 1-20.
pub fn validate_number_prefix(value: &str) -> Result<(), TelephonyError> {
    if (1..=20).contains(&value.len()) && value.chars().all(|c| c.is_ascii_digit()) {
        Ok(())
    } else {
        Err(TelephonyError::InvalidValue(format!(
            "prefisso del numero '{}': solo cifre, da 1 a 20",
            value.escape_debug()
        )))
    }
}

/// DID di una rotta in entrata: `any` oppure `+?[0-9]{1,20}`.
pub fn validate_did(value: &str) -> Result<(), TelephonyError> {
    let digits = value.strip_prefix('+').unwrap_or(value);
    if value == "any"
        || ((1..=20).contains(&digits.len()) && digits.chars().all(|c| c.is_ascii_digit()))
    {
        Ok(())
    } else {
        Err(TelephonyError::InvalidValue(format!(
            "DID '{}': 'any' oppure un numero di 1-20 cifre, con '+' facoltativo in testa",
            value.escape_debug()
        )))
    }
}

/// Numero presentato (CallerID): solo cifre e `+`, 1-20 caratteri.
pub fn validate_caller_id(value: &str) -> Result<(), TelephonyError> {
    if (1..=20).contains(&value.chars().count())
        && value.chars().all(|c| c.is_ascii_digit() || c == '+')
    {
        Ok(())
    } else {
        Err(TelephonyError::InvalidValue(format!(
            "CallerID '{}': solo cifre e '+', 1-20 caratteri",
            value.escape_debug()
        )))
    }
}

/// PIN di accesso a una postazione condivisa: 4-8 cifre.
pub fn validate_pin(value: &str) -> Result<(), TelephonyError> {
    if (4..=8).contains(&value.len()) && value.chars().all(|c| c.is_ascii_digit()) {
        Ok(())
    } else {
        // Il valore non compare nel messaggio: è un segreto.
        Err(TelephonyError::InvalidValue(
            "PIN: da 4 a 8 cifre".to_string(),
        ))
    }
}

/// Numero esterno di un cellulare: le regole dei numeri composti
/// ([`validate_pattern`]) ma solo un numero esatto, senza `_` né
/// metacaratteri.
pub fn validate_mobile_number(value: &str) -> Result<(), TelephonyError> {
    if value.starts_with('_') {
        return Err(TelephonyError::InvalidValue(format!(
            "numero del cellulare '{}': un numero esatto (cifre, '*', '#', '+'), 1-40 caratteri",
            value.escape_debug()
        )));
    }
    validate_pattern(value).map_err(|_| {
        TelephonyError::InvalidValue(format!(
            "numero del cellulare '{}': un numero esatto (cifre, '*', '#', '+'), 1-40 caratteri",
            value.escape_debug()
        ))
    })
}

/// Numero esterno di una destinazione `external` o di un membro esterno di
/// un ring group: le regole del cellulare ([`validate_mobile_number`]).
pub fn validate_external_number(value: &str) -> Result<(), TelephonyError> {
    validate_mobile_number(value).map_err(|_| {
        TelephonyError::InvalidValue(format!(
            "numero esterno '{}': un numero esatto (cifre, '*', '#', '+'), 1-40 caratteri",
            value.escape_debug()
        ))
    })
}

/// Lunghezza massima del prefisso del nome chiamante di un ring group.
pub const MAX_CID_PREFIX_CHARS: usize = 20;

/// Prefisso del nome chiamante («Vendite: »): finisce nel dialplan dentro
/// `CALLERID(name)`, quindi solo lettere, cifre, spazi e `:` `-` `.` `_`,
/// da 1 a [`MAX_CID_PREFIX_CHARS`] caratteri.
pub fn validate_cid_prefix(value: &str) -> Result<(), TelephonyError> {
    let length = value.chars().count();
    let allowed = value
        .chars()
        .all(|c| c.is_alphanumeric() || matches!(c, ' ' | ':' | '-' | '.' | '_'));
    if (1..=MAX_CID_PREFIX_CHARS).contains(&length) && allowed {
        Ok(())
    } else {
        Err(TelephonyError::InvalidValue(format!(
            "prefisso del nome '{}': da 1 a {MAX_CID_PREFIX_CHARS} caratteri fra lettere, cifre, spazi e ':' '-' '.' '_'",
            value.escape_debug()
        )))
    }
}

/// Reti ammesse di un interno: al massimo
/// [`crate::security::MAX_ALLOWED_NETWORKS`] CIDR validi. Restituisce le reti
/// normalizzate, senza doppioni (la prima occorrenza resta al suo posto).
pub fn validate_allowed_networks(
    networks: &[String],
) -> Result<Vec<crate::security::Cidr>, TelephonyError> {
    if networks.len() > crate::security::MAX_ALLOWED_NETWORKS {
        return Err(TelephonyError::InvalidValue(format!(
            "reti ammesse: al massimo {}",
            crate::security::MAX_ALLOWED_NETWORKS
        )));
    }
    let mut parsed: Vec<crate::security::Cidr> = Vec::with_capacity(networks.len());
    for text in networks {
        let cidr = crate::security::Cidr::parse(text)
            .map_err(|e| TelephonyError::InvalidValue(format!("reti ammesse: {e}")))?;
        if !parsed.contains(&cidr) {
            parsed.push(cidr);
        }
    }
    Ok(parsed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validate_name_reserves_new() {
        assert!(matches!(
            validate_name("new"),
            Err(TelephonyError::InvalidIdentifier(_))
        ));
        assert!(matches!(
            validate_name("corp-100"),
            Err(TelephonyError::InvalidIdentifier(_))
        ));
        // Solo `new` esatto: le pagine distinguono maiuscole e minuscole.
        for name in ["New", "news", "nuovo", "new_1"] {
            assert!(validate_name(name).is_ok(), "{name}");
        }
    }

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

    #[test]
    fn validate_host_accepts_hostnames_and_single_ips() {
        for value in [
            "sip.provider.test",
            "host-vecchio",
            "203.0.113.5",
            "2001:db8::1",
            "localhost",
        ] {
            assert!(validate_host(value).is_ok(), "{value}");
        }
    }

    #[test]
    fn validate_host_rejects_networks_lists_and_garbage() {
        let long_label = format!("{}.example", "a".repeat(64));
        for value in [
            "",
            "0.0.0.0/0",
            "10.0.0.0/8",
            "1.2.3.4,0.0.0.0/0",
            "1.2.3.4 5.6.7.8",
            "1.2.3.4\n[x]",
            "-bad.example",
            "bad-.example",
            "a..b",
            "example.",
            "host_name",
            "[::1]",
            long_label.as_str(),
        ] {
            assert!(
                matches!(
                    validate_host(value),
                    Err(TelephonyError::InvalidIdentifier(_))
                ),
                "{value}"
            );
        }
    }

    #[test]
    fn validate_pattern_accepts_numbers_and_asterisk_patterns() {
        for value in [
            "112",
            "*72",
            "+39#",
            "_0X.",
            "_00X.",
            "_[1-9]XXX",
            "_NXXNXXXXXX",
            "_0!",
        ] {
            assert!(validate_pattern(value).is_ok(), "{value}");
        }
    }

    #[test]
    fn validate_pattern_rejects_invalid_values() {
        let too_long = format!("_{}", "X".repeat(40));
        for value in [
            "",
            "_",
            "_0X.\n[evil]",
            "_0x.",
            "0X",
            "_0X,1",
            "_0X;",
            "_0 X",
            "12a",
            too_long.as_str(),
        ] {
            assert!(
                matches!(
                    validate_pattern(value),
                    Err(TelephonyError::InvalidValue(_))
                ),
                "{value}"
            );
        }
        assert!(validate_pattern(&format!("_{}", "X".repeat(39))).is_ok());
    }

    #[test]
    fn validate_prepend_limits_charset_and_length() {
        assert!(validate_prepend("").is_ok());
        assert!(validate_prepend("+39").is_ok());
        assert!(validate_prepend("*#0").is_ok());
        assert!(validate_prepend(&"1".repeat(20)).is_ok());
        assert!(validate_prepend(&"1".repeat(21)).is_err());
        assert!(validate_prepend("1;x").is_err());
        assert!(validate_prepend("1\n").is_err());
    }

    #[test]
    fn validate_did_accepts_any_or_number() {
        assert!(validate_did("any").is_ok());
        assert!(validate_did("0612345678").is_ok());
        assert!(validate_did("+390612345678").is_ok());
        assert!(validate_did(&"1".repeat(20)).is_ok());
        for value in ["", "+", "ANY", "1,2", "++1", "1+2", "12 3", "1\n"] {
            assert!(validate_did(value).is_err(), "{value}");
        }
        assert!(validate_did(&"1".repeat(21)).is_err());
    }

    #[test]
    fn validate_caller_id_accepts_digits_and_plus() {
        assert!(validate_caller_id("+390612345").is_ok());
        assert!(validate_caller_id(&"1".repeat(20)).is_ok());
        assert!(validate_caller_id("").is_err());
        assert!(validate_caller_id(&"1".repeat(21)).is_err());
        assert!(validate_caller_id("12;x").is_err());
        assert!(validate_caller_id("\"x\" <1>").is_err());
    }
}
