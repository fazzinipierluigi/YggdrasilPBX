//! Provisioning dei telefoni: tipi del dominio, MAC, catalogo dei modelli e
//! nomi dei file; archivio MongoDB in [`store`].

mod catalog;
pub mod fanvil;
pub mod gigaset;
pub mod grandstream;
pub mod keys;
mod mac;
mod model;
pub mod poly;
pub mod settings;
pub mod snom;
pub mod store;
pub mod templates;
pub mod yealink;

pub use catalog::{
    CFG_VENDORS, DeviceKind, ExpansionInfo, FetchScheme, FilePart, MODELS, ModelInfo,
    RequestedFile, Transport, Vendor, XML_VENDORS, find_model, model_from_user_agent, models_of,
    parse_file_name, vendor_hint,
};
pub use keys::{
    Key, KeyAction, KeyContext, KeyError, KeyKind, KeyWarning, ResolvedKey, ServiceCode,
    resolve_keys, validate_keys,
};
pub use mac::Mac;
pub use model::{
    Account, Effective, ExtraLine, GeneratedFile, InvalidSetting, LastFetch, LineAccount, Phone,
    PhoneInput, PhoneProfile, PlatformProvisioning, ProvLanguage, ProvisioningSettings,
    RefusedFetch, SettingsInput, effective, provisioning_url,
};
pub use settings::{
    EffectiveSettings, PhoneOverrides, Ringtone, TimeFormat, effective_settings, validate_timezone,
};
pub use store::{
    FETCH_WRITE_EVERY_S, FetchWrite, GRACE_DAYS, MAX_UNKNOWN, PHONES_COLLECTION, PLATFORM_DOC_ID,
    PROVISIONING_COLLECTION, SETTINGS_ID, UNKNOWN_COLLECTION, UNKNOWN_TTL_S, UnknownPhone,
    create_phone, delete_phone, delete_unknown, find_phone, list_phones, list_unknown,
    load_platform, load_settings, note_unknown, peek_settings, phones_of_extension, record_fetch,
    record_refused, rotate_token, save_platform, save_settings, set_phone_keys, update_phone,
};
pub use templates::{
    KeyTemplate, PHONE_KEY_TEMPLATES_COLLECTION, delete_template, get_template, key_context,
    list_templates, put_template, template_id,
};

pub use snom::xml_escape;
pub use yealink::yealink_value;

/// URL di provisioning con il token mascherato (`/_prov/***/`), per i log
/// e per i `Debug` delle viste che portano l'URL.
pub fn mask_url(url: &str) -> String {
    match url.split_once("/_prov/") {
        Some((head, rest)) => {
            let tail = rest.split_once('/').map_or("", |(_, t)| t);
            format!("{head}/_prov/***/{tail}")
        }
        None => url.to_string(),
    }
}

/// Parte del profilo che non dipende dal telefono: per i file comuni.
#[derive(Clone)]
pub struct CommonProfile {
    pub provisioning_url: String,
    /// Impostazioni del tenant (nessun override: il file è di tutti i telefoni del modello).
    pub settings: EffectiveSettings,
    pub resync_min: u32,
}

// Mai il token nei log.
impl std::fmt::Debug for CommonProfile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CommonProfile")
            .field("provisioning_url", &mask_url(&self.provisioning_url))
            .field("settings", &self.settings)
            .field("resync_min", &self.resync_min)
            .finish()
    }
}

/// File con MAC del telefono, nel formato del suo produttore (per Poly il
/// master `<mac>.cfg`, senza segreti).
pub fn generate(profile: &PhoneProfile) -> GeneratedFile {
    match profile.model.vendor {
        Vendor::Yealink => yealink::mac_file(profile),
        Vendor::Snom => snom::mac_file(profile),
        Vendor::Grandstream => grandstream::mac_file(profile),
        Vendor::Fanvil => fanvil::mac_file(profile),
        Vendor::Poly => poly::mac_file(profile),
        Vendor::Gigaset => gigaset::mac_file(profile),
    }
}

/// Secondo file con MAC: solo Poly, `<mac>-yggdrasil.cfg` con le password;
/// `None` per gli altri produttori.
pub fn generate_secondary(profile: &PhoneProfile) -> Option<GeneratedFile> {
    match profile.model.vendor {
        Vendor::Poly => Some(poly::phone_file(profile)),
        _ => None,
    }
}

/// File comune del modello: nessun account, nessun segreto.
pub fn generate_common(model: &'static ModelInfo, common: &CommonProfile) -> GeneratedFile {
    match model.vendor {
        Vendor::Yealink => yealink::common_file(model, common),
        Vendor::Snom => snom::common_file(model, common),
        Vendor::Grandstream => grandstream::common_file(model, common),
        Vendor::Fanvil => fanvil::common_file(model, common),
        Vendor::Poly => poly::common_file(model, common),
        Vendor::Gigaset => gigaset::common_file(model, common),
    }
}

/// Anteprima per la pagina: password di ogni linea a `********` e token a
/// `<token>`, sostituiti nel profilo prima di generare. Per Poly è il file
/// `<mac>-yggdrasil.cfg`, quello con le password.
pub fn preview(profile: &PhoneProfile) -> String {
    let mut p = profile.clone();
    for line in &mut p.accounts {
        line.account.sip_password = "********".into();
    }
    if let Some((head, rest)) = p.provisioning_url.split_once("/_prov/") {
        let tail = rest.split_once('/').map_or("", |(_, t)| t);
        p.provisioning_url = format!("{head}/_prov/<token>/{tail}");
    }
    let file = generate_secondary(&p).unwrap_or_else(|| generate(&p));
    String::from_utf8_lossy(&file.body).into_owned()
}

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
