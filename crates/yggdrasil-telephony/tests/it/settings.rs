//! Lingua dei messaggi di sistema nelle impostazioni del tenant.

use mongodb::bson::{doc, from_document, to_document};
use yggdrasil_telephony::settings::{SystemLanguage, TenantSettings};

/// Documento salvato prima che esistesse la lingua.
fn saved_before_language() -> mongodb::bson::Document {
    doc! {
        "cdr_retention_months": 3,
        "mask_external_names": true,
        "default_country": "IT",
        "timezone": "Europe/Rome",
    }
}

#[test]
fn language_defaults_to_italian() {
    assert_eq!(TenantSettings::default().language, SystemLanguage::It);
    assert_eq!(SystemLanguage::default(), SystemLanguage::It);
}

#[test]
fn settings_saved_before_language_read_as_italian() {
    let settings: TenantSettings = from_document(saved_before_language()).unwrap();
    assert_eq!(settings.language, SystemLanguage::It);
}

#[test]
fn language_is_saved_as_its_code() {
    for (language, code) in [(SystemLanguage::It, "it"), (SystemLanguage::En, "en")] {
        let settings = TenantSettings {
            language,
            ..TenantSettings::default()
        };
        let stored = to_document(&settings).unwrap();
        assert_eq!(stored.get_str("language").unwrap(), code);
        assert_eq!(from_document::<TenantSettings>(stored).unwrap(), settings);
    }
}

#[test]
fn unknown_language_is_rejected() {
    for bad in ["fr", "IT", "", "it_IT", "../en"] {
        let mut stored = saved_before_language();
        stored.insert("language", bad);
        assert!(
            from_document::<TenantSettings>(stored).is_err(),
            "lingua '{bad}' accettata"
        );
    }
}
