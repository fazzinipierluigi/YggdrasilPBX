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
    // Limite euristico: un numero nazionale che inizia con 00 è letto come internazionale.
    let candidate = match trimmed.strip_prefix("00") {
        Some(rest) => format!("+{rest}"),
        None => trimmed.to_string(),
    };
    let default_iso = default_country.to_ascii_uppercase();
    let default_id = default_iso.parse::<Id>().ok();
    // Le cifre nazionali si contano dall'E.164: `national().value()` perde gli zeri iniziali.
    let parsed = phonenumber::parse(default_id, &candidate)
        .ok()
        .filter(|number| {
            let e164 = number.format().mode(Mode::E164).to_string();
            let cc_len = number.code().value().to_string().len();
            e164.len().saturating_sub(1 + cc_len) >= MIN_NATIONAL_DIGITS
        });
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

/// Cifre del numero nazionale (senza prefisso internazionale), se il numero
/// ha un E.164.
pub fn national_digits(number: &NormalizedNumber) -> Option<String> {
    split_e164(number).map(|(_, nsn)| nsn)
}

/// Forma per l'utente con permesso:`+{cc} {nsn}` se E.164, altrimenti `raw`.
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

/// Meno di 7 cifre: tutte `•` tranne le ultime 2, raggruppate a 4 da destra.
fn mask_short(digits: &[char]) -> String {
    let hidden = digits.len().saturating_sub(2);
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
        if digits.len() < 7 {
            return format!("+{cc} {}", mask_short(&digits));
        }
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
    mask_short(&digits).replace(' ', "")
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
    #[test]
    fn six_digit_national_number_is_masked_except_last_two() {
        let n = normalize("+299123456", "IT");
        assert_eq!(n.e164.as_deref(), Some("+299123456"));
        assert_eq!(mask_number(&n), "+299 •• ••56");
    }
    #[test]
    fn seven_digit_national_number_keeps_head_and_tail() {
        let n = normalize("+2991234567", "IT");
        assert_eq!(mask_number(&n), "+299 123 •567");
    }
    #[test]
    fn separators_do_not_change_the_mask() {
        let n = normalize("+39 333-123 4567", "IT");
        assert_eq!(mask_number(&n), "+39 333 ••• •567");
    }
    #[test]
    fn national_digits_come_from_the_e164() {
        assert_eq!(
            national_digits(&normalize("0612345678", "IT")).as_deref(),
            Some("0612345678")
        );
        assert_eq!(national_digits(&normalize("anonymous", "IT")), None);
    }
    #[test]
    fn minimum_national_digits_boundary() {
        assert_eq!(normalize("+29912345", "IT").e164, None);
        assert!(normalize("+299123456", "IT").e164.is_some());
    }
}
