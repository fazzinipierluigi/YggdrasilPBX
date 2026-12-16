//! Libreria dei firmware della piattaforma: le voci con chi le usa, come le
//! manda il servizio alla pagina e alla TUI.
//!
//! Non sono corpi della REST (la v1 ha le sue viste): i campi che la TUI
//! riceveva come facoltativi hanno `#[serde(default)]` e chi usa una voce
//! scarta i tipi che questa versione non conosce, solo in lettura.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::phones::Vendor;

/// Chi usa una voce della libreria: il predefinito di piattaforma di un
/// modello o la scelta di un tenant (`model` è `"<vendor>/<modello>"`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum FirmwareReference {
    Platform { model: String },
    Tenant { slug: String, model: String },
}

/// Una voce della libreria come la vede la pagina.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EntryRow {
    pub short_id: String,
    #[serde(default)]
    pub sha256: String,
    pub vendor: Vendor,
    pub models: Vec<String>,
    pub version: String,
    pub file_name: String,
    pub size: u64,
    /// RFC 3339.
    #[serde(default)]
    pub uploaded_at: String,
    #[serde(default)]
    pub note: Option<String>,
    /// Il file `<sha256>.bin` c'è sul disco.
    #[serde(default)]
    pub file_present: bool,
    /// Predefiniti e scelte dei tenant che usano questa versione.
    #[serde(default, deserialize_with = "crate::known_only")]
    pub used_by: Vec<FirmwareReference>,
}

/// La libreria con lo spazio occupato e il massimo.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LibraryView {
    pub entries: Vec<EntryRow>,
    pub total_size: u64,
    pub quota: u64,
}

/// Risposta di `FirmwareLibrary` sul canale della TUI: la libreria e le
/// versioni predefinite per modello (`"<vendor>/<modello>"` → versione).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LibraryWithDefaults {
    #[serde(flatten)]
    pub library: LibraryView,
    #[serde(default)]
    pub defaults: BTreeMap<String, String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    type Outcome = Result<(), serde_json::Error>;

    /// Una voce scritta da un servizio con soli i campi obbligatori, e chi
    /// la usa con un tipo che questa versione non conosce.
    #[test]
    fn entry_tolerates_missing_fields_and_unknown_references() -> Outcome {
        let library: LibraryWithDefaults = serde_json::from_value(serde_json::json!({
            "entries": [{
                "short_id": "a1b2c3d4",
                "vendor": "yealink",
                "models": ["T54W"],
                "version": "96.86.0.20",
                "file_name": "T54W.rom",
                "size": 10,
                "used_by": [
                    {"type": "futuro", "model": "yealink/T54W"},
                    {"type": "tenant", "slug": "acme", "model": "yealink/T54W"}
                ],
                "campo_futuro": 1
            }],
            "total_size": 10,
            "quota": 20
        }))?;
        let entry = &library.library.entries[0];
        assert_eq!(entry.uploaded_at, "");
        assert!(!entry.file_present);
        assert_eq!(
            entry.used_by,
            vec![FirmwareReference::Tenant {
                slug: "acme".into(),
                model: "yealink/T54W".into()
            }]
        );
        assert!(library.defaults.is_empty());
        Ok(())
    }
}
