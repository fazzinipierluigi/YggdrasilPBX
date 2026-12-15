//! Nucleo comune della lettura di un MAC (U-13): `Mac::parse` di
//! telephony e `parse_mac` della UI lo chiamano entrambi.

/// Le 12 cifre esadecimali minuscole del MAC, se il testo è un MAC:
/// separatori `:`, `-`, `.` e maiuscole ammessi. Nessun `trim`: gli spazi
/// ai bordi li toglie solo chi riceve il MAC da un utente, non il
/// provisioning (nomi di file, user agent).
pub fn mac_digits(text: &str) -> Option<String> {
    let digits: String = text
        .chars()
        .filter(|c| !matches!(c, ':' | '-' | '.'))
        .collect();
    (digits.len() == 12 && digits.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| digits.to_ascii_lowercase())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mac_digits_accepts_separators_and_uppercase() {
        for text in ["80:5E:C0:AA:16:01", "80-5e-c0-aa-16-01", "805e.c0aa.1601"] {
            assert_eq!(mac_digits(text).as_deref(), Some("805ec0aa1601"), "{text}");
        }
    }

    #[test]
    fn mac_digits_does_not_trim() {
        assert_eq!(mac_digits(" 80:5e:c0:aa:16:01"), None);
        assert_eq!(mac_digits("805ec0aa1601 "), None);
    }

    #[test]
    fn mac_digits_rejects_wrong_length_and_non_hex() {
        for text in ["", "805ec0aa160", "805ec0aa16011", "805ec0aa160g"] {
            assert_eq!(mac_digits(text), None, "{text}");
        }
    }
}
