//! Maschera dei segreti nel registro (spec §14).

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use yggdrasil_vault::SecretValue;

/// Sostituisce con `***` ogni occorrenza del valore del segreto e del base64
/// di `utente:valore` (modo `basic`). Un valore vuoto non si cerca.
pub fn mask_secret(text: &str, secret: &SecretValue) -> String {
    let value: &str = &secret.value;
    if value.is_empty() {
        return text.to_string();
    }
    let basic = STANDARD.encode(format!(
        "{}:{}",
        secret.username.as_deref().unwrap_or(""),
        value
    ));
    text.replace(&basic, "***").replace(value, "***")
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

    #[test]
    fn empty_value_untouched() {
        assert_eq!(mask_secret("abc", &secret(None, "")), "abc");
    }
}
