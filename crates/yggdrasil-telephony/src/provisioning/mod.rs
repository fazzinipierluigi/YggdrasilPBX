//! Provisioning dei telefoni: tipi del dominio, MAC, catalogo dei modelli e
//! nomi dei file; archivio MongoDB in [`store`].

mod catalog;
mod mac;
mod model;
pub mod store;

pub use catalog::{
    FetchScheme, MODELS, ModelInfo, RequestedFile, Transport, Vendor, find_model,
    model_from_user_agent, parse_file_name,
};
pub use mac::Mac;
pub use model::{
    Account, Effective, GeneratedFile, LastFetch, Phone, PhoneInput, PhoneProfile,
    PlatformProvisioning, ProvLanguage, ProvisioningSettings, RefusedFetch, SettingsInput,
    effective, provisioning_url,
};
pub use store::{
    FETCH_WRITE_EVERY_S, FetchWrite, GRACE_DAYS, MAX_UNKNOWN, PHONES_COLLECTION, PLATFORM_DOC_ID,
    PROVISIONING_COLLECTION, SETTINGS_ID, UNKNOWN_COLLECTION, UNKNOWN_TTL_S, UnknownPhone,
    create_phone, delete_phone, delete_unknown, find_phone, list_phones, list_unknown,
    load_platform, load_settings, note_unknown, peek_settings, phones_of_extension, record_fetch,
    record_refused, rotate_token, save_platform, save_settings, update_phone,
};

fn url_safe(text: &str, min: usize, max: usize) -> bool {
    (min..=max).contains(&text.len())
        && text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// `^[A-Za-z0-9_-]{32}$`.
pub fn is_valid_token(token: &str) -> bool {
    url_safe(token, 32, 32)
}

/// `^[A-Za-z0-9._-]{1,64}$`, senza `..`.
pub fn is_valid_file_name(name: &str) -> bool {
    (1..=64).contains(&name.len())
        && !name.contains("..")
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

/// 24 byte casuali in base64 URL senza padding: 32 caratteri.
pub fn generate_token() -> String {
    crate::extension::generate_sip_password()
}

/// Toglie i caratteri di controllo e taglia a 200 caratteri.
pub fn clean_user_agent(text: &str) -> String {
    text.chars().filter(|c| !c.is_control()).take(200).collect()
}

/// Messaggio di interno con tutti i telefoni già assegnati.
pub fn full_message(number: &str, count: usize, max: u8) -> String {
    let phones = if count == 1 {
        "1 telefono".to_string()
    } else {
        format!("{count} telefoni")
    };
    format!(
        "L'interno {number} ha già {phones} su {max}: aumenta “Telefoni registrabili” nella pagina dell'interno"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_and_file_regexes() {
        assert!(is_valid_token(&"a".repeat(32)));
        assert!(is_valid_token(&format!("{}_-", "Z".repeat(30))));
        assert!(!is_valid_token(&"a".repeat(31)));
        assert!(!is_valid_token(&"a".repeat(33)));
        assert!(!is_valid_token(&format!("{}+", "a".repeat(31))));
        assert!(!is_valid_token(&format!("{}/", "a".repeat(31))));
        assert!(is_valid_file_name("805ec0aa1601.cfg"));
        assert!(is_valid_file_name(&"a".repeat(64)));
        assert!(!is_valid_file_name(&"a".repeat(65)));
        assert!(!is_valid_file_name(""));
        assert!(!is_valid_file_name(".."));
        assert!(!is_valid_file_name("a..b"));
        assert!(!is_valid_file_name("a/b"));
        assert!(!is_valid_file_name("a+b"));
    }

    #[test]
    fn generated_token_is_32_url_safe_chars() {
        let a = generate_token();
        assert_eq!(a.len(), 32);
        assert!(is_valid_token(&a));
        assert_ne!(a, generate_token());
    }

    #[test]
    fn clean_user_agent_strips_controls_and_truncates() {
        assert_eq!(clean_user_agent("a\r\nb\x00c\x1b[0m"), "abc[0m");
        assert_eq!(clean_user_agent(&"x".repeat(500)).chars().count(), 200);
        assert_eq!(clean_user_agent(&"è".repeat(300)).chars().count(), 200);
    }

    #[test]
    fn full_message_text() {
        assert_eq!(
            full_message("101", 1, 1),
            "L'interno 101 ha già 1 telefono su 1: aumenta “Telefoni registrabili” nella pagina dell'interno"
        );
        assert_eq!(
            full_message("101", 2, 1),
            "L'interno 101 ha già 2 telefoni su 1: aumenta “Telefoni registrabili” nella pagina dell'interno"
        );
    }
}
