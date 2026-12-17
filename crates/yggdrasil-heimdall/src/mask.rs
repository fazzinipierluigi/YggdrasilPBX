//! Maschera dei segreti nel registro (spec §14).

use crate::template::UNRESERVED;
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use percent_encoding::utf8_percent_encode;
use yggdrasil_vault::SecretValue;
use zeroize::Zeroizing;

/// Sostituisce con `***` ogni occorrenza del valore del segreto, della sua
/// forma percent-encoded (modo `query`, esadecimale maiuscolo o minuscolo) e
/// del base64 di `utente:valore` (modo `basic`). Un valore vuoto non si
/// cerca. Le copie del valore fatte qui si azzerano alla caduta.
pub fn mask_secret(text: &str, secret: &SecretValue) -> String {
    let value: &str = &secret.value;
    if value.is_empty() {
        return text.to_string();
    }
    let raw = Zeroizing::new(format!(
        "{}:{}",
        secret.username.as_deref().unwrap_or(""),
        value
    ));
    let basic = Zeroizing::new(STANDARD.encode(raw.as_bytes()));
    let encoded = Zeroizing::new(utf8_percent_encode(value, UNRESERVED).to_string());
    let lower = Zeroizing::new(lower_hex(&encoded));
    let mut out = text.replace(basic.as_str(), "***");
    if encoded.as_str() != value {
        out = out
            .replace(encoded.as_str(), "***")
            .replace(lower.as_str(), "***");
    }
    out.replace(value, "***")
}

/// `%2B` → `%2b`: solo le due cifre dopo ogni `%`.
fn lower_hex(encoded: &str) -> String {
    let mut out = String::with_capacity(encoded.len());
    let mut hex_left = 0;
    for c in encoded.chars() {
        if hex_left > 0 {
            out.push(c.to_ascii_lowercase());
            hex_left -= 1;
        } else {
            if c == '%' {
                hex_left = 2;
            }
            out.push(c);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use yggdrasil_vault::SecretKind;

    fn secret(user: Option<&str>, value: &str) -> SecretValue {
        SecretValue {
            kind: SecretKind::Basic,
            username: user.map(str::to_string),
            value: value.to_string().into(),
        }
    }

    #[test]
    fn masks_plain_and_base64() {
        let s = secret(Some("mario"), "hunter2");
        let b64 = STANDARD.encode("mario:hunter2");
        let text = format!("a hunter2 b {b64} c hunter2");
        assert_eq!(mask_secret(&text, &s), "a *** b *** c ***");
    }

    /// Modo `query`: il valore esce percent-encoded nell'URL; un server che
    /// rimanda l'URL nella risposta lo mostra così (anche con l'esadecimale
    /// minuscolo).
    #[test]
    fn masks_percent_encoded_form() {
        let s = secret(None, "ab+c/d==");
        let text = "url=https://h.example/x?key=ab%2Bc%2Fd%3D%3D e ab%2bc%2fd%3d%3d e ab+c/d==";
        let masked = mask_secret(text, &s);
        assert_eq!(masked, "url=https://h.example/x?key=*** e *** e ***");
    }

    #[test]
    fn empty_value_untouched() {
        assert_eq!(mask_secret("abc", &secret(None, "")), "abc");
    }
}
