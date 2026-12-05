//! File personalizzati dei telefoni nel database del tenant (collezione
//! `phone_file_templates`) e scelte dei firmware (documento `firmware` di
//! `provisioning`), spec §7.1, §7.2. Le funzioni dell'archivio arrivano nel
//! Task 5.

use std::collections::BTreeMap;
use std::fmt;

use mongodb::bson::DateTime;
use serde::{Deserialize, Serialize};

use super::custom::TemplateMode;
use super::firmware::FirmwareChoice;

/// Collezione dei file personalizzati (inclusa nel backup).
pub const PHONE_FILE_TEMPLATES_COLLECTION: &str = "phone_file_templates";
/// `_id` del documento delle scelte dei firmware nella collezione `provisioning`.
pub const FIRMWARE_DOC_ID: &str = "firmware";

/// File personalizzato di un modello, `_id` `"<vendor>/<modello>"`.
#[derive(Clone, Serialize, Deserialize)]
pub struct FileTemplate {
    #[serde(rename = "_id")]
    pub id: String,
    pub mode: TemplateMode,
    pub source: String,
    pub updated_at: DateTime,
    pub updated_by: String,
    /// Ultimo errore di rendering su un telefono vero, già ripulito dai segreti.
    #[serde(default)]
    pub last_error: Option<TemplateFailure>,
}

// La sorgente del template è un segreto del tenant: nei log solo la lunghezza.
impl fmt::Debug for FileTemplate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FileTemplate")
            .field("id", &self.id)
            .field("mode", &self.mode)
            .field("source_len", &self.source.len())
            .field("updated_at", &self.updated_at)
            .field("updated_by", &self.updated_by)
            .field("last_error", &self.last_error)
            .finish()
    }
}

/// Errore di rendering su un telefono: quando, quale MAC, il messaggio
/// ripulito con [`super::custom::redact`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TemplateFailure {
    pub at: DateTime,
    pub mac: String,
    pub message: String,
}

/// Scelte dei firmware del tenant (`"<vendor>/<modello>"` → scelta); chiave
/// assente: «come la piattaforma».
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FirmwareChoices {
    #[serde(default)]
    pub choices: BTreeMap<String, FirmwareChoice>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use mongodb::bson::DateTime;

    #[test]
    fn file_template_debug_hides_source() {
        let template = FileTemplate {
            id: "yealink/T54W".into(),
            mode: TemplateMode::Extra,
            source: "# sorgente-segreta {{ lines[0].password }}".into(),
            updated_at: DateTime::from_millis(0),
            updated_by: "u1".into(),
            last_error: Some(TemplateFailure {
                at: DateTime::from_millis(0),
                mac: "805ec0aa1601".into(),
                message: "riga 1: errore".into(),
            }),
        };
        for text in [format!("{template:?}"), format!("{template:#?}")] {
            assert!(!text.contains("sorgente-segreta"), "{text}");
            assert!(text.contains(&template.source.len().to_string()), "{text}");
            assert!(text.contains("yealink/T54W"), "{text}");
        }
        let document = mongodb::bson::to_document(&template).unwrap();
        assert_eq!(document.get_str("_id").unwrap(), "yealink/T54W");
        assert_eq!(document.get_str("mode").unwrap(), "extra");
    }

    #[test]
    fn firmware_choices_shape() {
        let choices: FirmwareChoices = serde_json::from_value(serde_json::json!({
            "choices": {
                "yealink/T54W": {"type": "version", "version": "96.86.0.70"},
                "snom/D785": {"type": "off"}
            }
        }))
        .unwrap();
        assert_eq!(choices.choices.len(), 2);
        assert_eq!(
            choices.choices.get("snom/D785"),
            Some(&crate::provisioning::FirmwareChoice::Off)
        );
        let empty: FirmwareChoices = serde_json::from_value(serde_json::json!({})).unwrap();
        assert!(empty.choices.is_empty());
        assert_eq!(PHONE_FILE_TEMPLATES_COLLECTION, "phone_file_templates");
        assert_eq!(FIRMWARE_DOC_ID, "firmware");
    }
}
