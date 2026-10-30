//! Normalizzazione dei numeri (E.164, Paese) e censura per chi non ha il
//! permesso sui dati personali.

use phonenumber::Mode;
use phonenumber::country::Id;
use phonenumber::metadata::DATABASE;

/// Segnaposto per un nome censurato.
pub const MASKED_NAME: &str = "•••";
/// Etichetta per un numero privo di cifre (chiamante anonimo).
pub const ANONYMOUS: &str = "Anonimo";

const BULLET: char = '•';
/// Sotto questa lunghezza del numero nazionale la sequenza è un numero breve
/// o un interno, non un numero normalizzabile.
const MIN_NATIONAL_DIGITS: usize = 6;

/// Numero così come arrivato, con la forma normalizzata quando riconosciuta.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NormalizedNumber {
    pub raw: String,
    pub e164: Option<String>,
    /// ISO 3166-1 alpha-2 maiuscolo.
    pub country: Option<String>,
}

/// Normalizza `raw`: i numeri senza prefisso internazionale sono letti nel
/// Paese `default_country`, un `00` iniziale vale come `+`.
pub fn normalize(raw: &str, default_country: &str) -> NormalizedNumber {
    let trimmed = raw.trim();
    let candidate = match trimmed.strip_prefix("00") {
        Some(rest) => format!("+{rest}"),
        None => trimmed.to_string(),
    };
    let default_iso = default_country.to_ascii_uppercase();
    let default_id = default_iso.parse::<Id>().ok();
    let parsed = phonenumber::parse(default_id, &candidate)
        .ok()
        .filter(|number| number.national().value().to_string().len() >= MIN_NATIONAL_DIGITS);
    let (e164, country) = match parsed {
        Some(number) => {
            let cc = number.code().value();
            // `country().id()` è vuoto per i numeri non validi nei metadati:
            // ripiego sul Paese predefinito se ha lo stesso prefisso, o
            // sull'unica regione di quel prefisso.
            let country = number
                .country()
                .id()
                .map(|id| id.as_ref().to_string())
                .or_else(|| {
                    let default_cc = DATABASE.by_id(default_iso.as_str())?.country_code();
                    (default_cc == cc).then(|| default_iso.clone())
                })
                .or_else(|| match DATABASE.region(&cc)?.as_slice() {
                    [only] => Some((*only).to_string()),
                    _ => None,
                });
            (Some(number.format().mode(Mode::E164).to_string()), country)
        }
        None => (None, None),
    };
    NormalizedNumber {
        raw: raw.to_string(),
        e164,
        country,
    }
}

/// Prefisso internazionale e numero nazionale ricavati dall'E.164.
fn split_e164(number: &NormalizedNumber) -> Option<(u16, String)> {
    let e164 = number.e164.as_deref()?;
    let parsed = phonenumber::parse(None, e164).ok()?;
    let digits = e164.strip_prefix('+')?;
    let cc = parsed.code().value();
    let nsn = digits.strip_prefix(&cc.to_string())?;
    Some((cc, nsn.to_string()))
}

/// Forma per l'utente con permesso: `+{cc} {nsn}` se E.164, altrimenti `raw`.
pub fn display_number(number: &NormalizedNumber) -> String {
    match split_e164(number) {
        Some((cc, nsn)) => format!("+{cc} {nsn}"),
        None => number.raw.clone(),
    }
}

/// Raggruppa a 4 da destra, separando con uno spazio.
fn group_right(chars: &[char]) -> String {
    let mut groups: Vec<String> = chars
        .rchunks(4)
        .map(|chunk| chunk.iter().collect())
        .collect();
    groups.reverse();
    groups.join(" ")
}

/// Cifre centrali come `•`, poi le ultime 3, raggruppate a 4 da destra.
fn mask_tail(digits: &[char]) -> String {
    let keep = digits.len().min(3);
    let hidden = digits.len() - keep;
    let mut chars = vec![BULLET; hidden];
    chars.extend_from_slice(&digits[hidden..]);
    group_right(&chars)
}

/// Censura: lascia visibili solo prefisso, prime 3 cifre nazionali e ultime 3.
pub fn mask_number(number: &NormalizedNumber) -> String {
    if let Some((cc, nsn)) = split_e164(number) {
        let digits: Vec<char> = nsn.chars().collect();
        let head = digits.len().min(3);
        let first: String = digits[..head].iter().collect();
        let rest = &digits[head..];
        return if rest.is_empty() {
            format!("+{cc} {first}")
        } else {
            format!("+{cc} {first} {}", mask_tail(rest))
        };
    }
    let digits: Vec<char> = number.raw.chars().filter(char::is_ascii_digit).collect();
    if digits.is_empty() {
        return ANONYMOUS.to_string();
    }
    if digits.len() >= 7 {
        let head: String = digits[..3].iter().collect();
        return format!("{head} {}", mask_tail(&digits[3..]));
    }
    let hidden = digits.len().saturating_sub(2);
    let mut out: String = std::iter::repeat_n(BULLET, hidden).collect();
    out.extend(&digits[hidden..]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cdr::country;

    #[test]
    fn italian_mobile_is_masked_as_in_the_mockup() {
        let n = normalize("+393331234567", "IT");
        assert_eq!(n.country.as_deref(), Some("IT"));
        assert_eq!(mask_number(&n), "+39 333 ••• •567");
    }
    #[test]
    fn national_number_uses_the_default_country() {
        let n = normalize("0612345678", "IT");
        assert_eq!(n.e164.as_deref(), Some("+390612345678"));
        assert_eq!(n.country.as_deref(), Some("IT"));
    }
    #[test]
    fn double_zero_prefix_is_international() {
        assert_eq!(
            normalize("00442079460912", "IT").country.as_deref(),
            Some("GB")
        );
    }
    #[test]
    fn short_numbers_show_only_the_last_two_digits() {
        assert_eq!(mask_number(&normalize("12345", "IT")), "•••45");
    }
    #[test]
    fn anonymous_and_garbage_numbers() {
        for raw in ["", "anonymous", "Unknown", "+", "*#"] {
            let n = normalize(raw, "IT");
            assert_eq!(n.country, None);
            assert_eq!(mask_number(&n), ANONYMOUS);
        }
    }
    #[test]
    fn country_names_are_italian() {
        assert_eq!(country::country_name("GB"), Some("Regno Unito"));
        assert_eq!(country::country_name("US"), Some("Stati Uniti"));
        assert_eq!(country::country_name("ZZ"), None);
    }
    #[test]
    fn display_shows_country_code_and_national_number() {
        let n = normalize("0612345678", "IT");
        assert_eq!(display_number(&n), "+39 0612345678");
        let raw = normalize("anonymous", "IT");
        assert_eq!(display_number(&raw), "anonymous");
    }
    #[test]
    fn unparsable_number_with_seven_digits_is_masked_without_prefix() {
        let n = NormalizedNumber {
            raw: "1234567890".into(),
            e164: None,
            country: None,
        };
        assert_eq!(mask_number(&n), "123 ••• •890");
    }
}
