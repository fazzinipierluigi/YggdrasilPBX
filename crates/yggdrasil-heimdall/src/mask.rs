//! Maschera dei segreti nel registro (spec §14).

use std::fmt::Write as _;

use crate::template::UNRESERVED;
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use percent_encoding::utf8_percent_encode;
use yggdrasil_vault::SecretValue;
use zeroize::Zeroizing;

/// Sostituisce con `***` ogni occorrenza del valore del segreto, delle sue
/// forme percent-encoded (modo `query`, esadecimale maiuscolo o minuscolo,
/// anche con `/` lasciato com'è), delle sue forme JSON-escaped (`\"`, `\\`,
/// `/` com'è o `\/`, non ASCII com'è o `\uXXXX` minuscolo o maiuscolo) e
/// del base64 di `utente:valore` (modo `basic`). Un valore vuoto non si
/// cerca. Le copie del valore fatte qui si azzerano alla caduta.
///
/// Trasformazioni arbitrarie (valore invertito, hash, altre codifiche) non
/// si riconoscono: limite noto (ADR-0008).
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
    let mut out = text.replace(basic.as_str(), "***");
    let encoded = Zeroizing::new(utf8_percent_encode(value, UNRESERVED).to_string());
    let slash_kept = Zeroizing::new(utf8_percent_encode(value, UNRESERVED_SLASH).to_string());
    let mut forms: Vec<Zeroizing<String>> = Vec::new();
    for form in [encoded, slash_kept] {
        let lower = Zeroizing::new(lower_hex(&form));
        forms.push(form);
        forms.push(lower);
    }
    for slash in [false, true] {
        for unicode in [Unicode::Raw, Unicode::Lower, Unicode::Upper] {
            forms.push(json_escaped(value, slash, unicode));
        }
    }
    // Le forme più lunghe prima: una forma non resta a metà perché una più
    // corta ne ha già preso un pezzo.
    forms.sort_by_key(|form| std::cmp::Reverse(form.len()));
    for form in &forms {
        if form.as_str() != value && out.contains(form.as_str()) {
            out = out.replace(form.as_str(), "***");
        }
    }
    out.replace(value, "***")
}

/// [`UNRESERVED`] che lascia anche `/` (come `quote()` di Python).
const UNRESERVED_SLASH: &percent_encoding::AsciiSet = &UNRESERVED.remove(b'/');

/// Come scrivere i caratteri non ASCII in [`json_escaped`].
#[derive(Clone, Copy)]
enum Unicode {
    Raw,
    Lower,
    Upper,
}

/// `value` come contenuto di una stringa JSON: `\"`, `\\`, controlli come
/// `\n` (o `\u00XX`), `/` come `\/` se `slash`, non ASCII come `\uXXXX`
/// (coppie surrogate oltre il piano base) salvo [`Unicode::Raw`].
fn json_escaped(value: &str, slash: bool, unicode: Unicode) -> Zeroizing<String> {
    let mut out = Zeroizing::new(String::with_capacity(value.len() + 8));
    // Scritto direttamente nell'uscita: nessuna copia intermedia del valore.
    let push_unit = |out: &mut String, unit: u16| {
        let _ = match unicode {
            Unicode::Upper => write!(out, "\\u{unit:04X}"),
            Unicode::Raw | Unicode::Lower => write!(out, "\\u{unit:04x}"),
        };
    };
    for c in value.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '/' if slash => out.push_str("\\/"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            c if u32::from(c) < 0x20 => {
                push_unit(&mut out, u16::try_from(u32::from(c)).unwrap_or(0))
            }
            c if c.is_ascii() => out.push(c),
            c => match unicode {
                Unicode::Raw => out.push(c),
                Unicode::Lower | Unicode::Upper => {
                    let mut units = [0u16; 2];
                    for unit in c.encode_utf16(&mut units) {
                        push_unit(&mut out, *unit);
                    }
                }
            },
        }
    }
    out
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

    /// Un'API che rimanda il valore dentro un JSON lo scrive escaped: `\/`
    /// (PHP), `\"` e `\\`, caratteri non ASCII e di controllo come
    /// `\uXXXX` (esadecimale minuscolo o maiuscolo, coppie surrogate).
    #[test]
    fn masks_json_escaped_forms() {
        let s = secret(None, "ab/cd\"x\\y\u{e8}\u{1f600}\nz");
        for form in [
            "ab\\/cd\\\"x\\\\y\\u00e8\\ud83d\\ude00\\nz",
            "ab\\/cd\\\"x\\\\y\\u00E8\\uD83D\\uDE00\\nz",
            "ab/cd\\\"x\\\\y\u{e8}\u{1f600}\\nz",
            "ab\\/cd\\\"x\\\\y\u{e8}\u{1f600}\\nz",
            "ab/cd\\\"x\\\\y\\u00e8\\ud83d\\ude00\\nz",
        ] {
            let text = format!("{{\"t\":\"{form}\"}}");
            assert_eq!(mask_secret(&text, &s), "{\"t\":\"***\"}", "{form}");
        }
    }

    /// `quote()` di Python e simili lasciano `/` com'è.
    #[test]
    fn masks_percent_form_keeping_slash() {
        let s = secret(None, "ab/c+d");
        let text = "q=ab/c%2Bd e ab/c%2bd";
        assert_eq!(mask_secret(text, &s), "q=*** e ***");
    }

    #[test]
    fn empty_value_untouched() {
        assert_eq!(mask_secret("abc", &secret(None, "")), "abc");
    }
}
