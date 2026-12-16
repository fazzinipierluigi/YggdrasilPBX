//! File personalizzati e firmware dei telefoni del tenant: le righe e le
//! viste che il servizio dei telefoni manda alla REST v1, alle pagine e
//! alla TUI, e i tipi di telephony che portano (modo del file, errore del
//! template, firmware del dettaglio).
//!
//! Le date sono [`Timestamp`]. Sono tutti corpi della REST (`ToSchema`):
//! nessun attributo di tolleranza in lettura, cambierebbe lo schema.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::Timestamp;
use crate::phones::{FileTemplateKind, Vendor};

// ------------------------------------------------------------- telephony ----

/// `extra` = «Aggiunte», `replace` = «File intero».
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TemplateMode {
    Extra,
    Replace,
}

crate::wire_names!(TemplateMode {
    Extra => "extra",
    Replace => "replace",
});

/// Il file personalizzato del modello come lo mostra il dettaglio del
/// telefono.
impl From<TemplateMode> for FileTemplateKind {
    fn from(mode: TemplateMode) -> Self {
        match mode {
            TemplateMode::Extra => Self::Extra,
            TemplateMode::Replace => Self::Replace,
        }
    }
}

/// Errore del template: riga (se nota) e messaggio, mai con i valori delle
/// variabili dopo [`redact`].
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TemplateError {
    pub line: Option<u32>,
    pub message: String,
}

impl fmt::Display for TemplateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.line {
            Some(line) => write!(f, "riga {line}: {}", self.message),
            None => f.write_str(&self.message),
        }
    }
}

impl std::error::Error for TemplateError {}

/// Da dove viene la versione desiderata.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FirmwareSource {
    Platform,
    Tenant,
    Off,
    None,
}

crate::wire_names!(FirmwareSource {
    Platform => "platform",
    Tenant => "tenant",
    Off => "off",
    None => "none",
});

/// Avviso del firmware effettivo: la versione desiderata non è nella libreria.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum FirmwareWarning {
    #[serde(rename = "firmware_mancante")]
    Missing { version: String },
}

/// Stato del firmware sul telefono.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FirmwareStatus {
    Aggiornato,
    DaAggiornare,
    Sconosciuto,
}

crate::wire_names!(FirmwareStatus {
    Aggiornato => "aggiornato",
    DaAggiornare => "da_aggiornare",
    Sconosciuto => "sconosciuto",
});

/// Firmware del telefono (spec §9.5): versione desiderata e sua origine,
/// versione letta dallo User-Agent dell'ultimo scaricamento, stato.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FirmwareDetail {
    pub desired: Option<String>,
    pub source: FirmwareSource,
    pub current: Option<String>,
    pub status: FirmwareStatus,
}

// ------------------------------------------------------------- servizio ----

/// Riga dell'elenco dei file personalizzati: mai la sorgente.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileTemplateRow {
    pub vendor: Vendor,
    pub model: String,
    pub mode: TemplateMode,
    #[cfg_attr(feature = "openapi", schema(value_type = Option<String>, format = DateTime))]
    pub updated_at: Option<Timestamp>,
    /// C'è un errore di rendering su un telefono vero (`last_error`).
    pub error: bool,
    /// Telefoni del tenant di quel modello.
    pub phones: usize,
}

/// Ultimo errore di rendering su un telefono vero, già ripulito.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TemplateFailureView {
    #[cfg_attr(feature = "openapi", schema(value_type = Option<String>, format = DateTime))]
    pub at: Option<Timestamp>,
    /// `80:5e:c0:aa:16:01`.
    pub mac: String,
    pub message: String,
}

/// File personalizzato con la sorgente (solo con `Phones: Scrittura`).
/// `Debug` scritto a mano: la sorgente può contenere segreti.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileTemplateView {
    pub vendor: Vendor,
    pub model: String,
    pub mode: TemplateMode,
    pub source: String,
    #[cfg_attr(feature = "openapi", schema(value_type = Option<String>, format = DateTime))]
    pub updated_at: Option<Timestamp>,
    pub last_error: Option<TemplateFailureView>,
}

impl fmt::Debug for FileTemplateView {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FileTemplateView")
            .field("vendor", &self.vendor)
            .field("model", &self.model)
            .field("mode", &self.mode)
            .field("source_len", &self.source.len())
            .field("updated_at", &self.updated_at)
            .field("last_error", &self.last_error)
            .finish()
    }
}

/// Anteprima di un file personalizzato non salvato: il file come lo
/// riceverebbe il telefono, con password e token mascherati; con un errore
/// il file generato e gli errori.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct TemplatePreview {
    pub text: String,
    pub errors: Vec<TemplateError>,
    pub warnings: Vec<String>,
}

/// Scelta del tenant per un modello come la mostra e la riceve la REST:
/// `{"type": "platform"}` (nessuna scelta), `{"type": "off"}`,
/// `{"type": "version", "version": …}`.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum FirmwareChoiceInput {
    Platform,
    Off,
    Version { version: String },
}

/// Firmware di un modello per il tenant (`GET /{slug}/firmware`).
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FirmwareRow {
    pub vendor: Vendor,
    pub model: String,
    pub platform_default: Option<String>,
    pub choice: FirmwareChoiceInput,
    /// Versione effettiva; `None`: nessun firmware.
    pub effective: Option<String>,
    pub source: FirmwareSource,
    /// La versione desiderata non è nella libreria.
    pub warning: Option<FirmwareWarning>,
    /// Versioni della libreria per il modello.
    pub available: Vec<String>,
    /// Telefoni del tenant di quel modello.
    pub phones: usize,
    /// Telefoni con una versione letta diversa da quella effettiva.
    pub outdated: usize,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn as_str_matches_serde() {
        for &mode in TemplateMode::WIRE_VARIANTS {
            assert_eq!(
                serde_json::to_value(mode).ok(),
                Some(serde_json::Value::String(mode.as_str().to_string()))
            );
            assert_eq!(mode.as_str().parse::<TemplateMode>().ok(), Some(mode));
        }
    }

    #[test]
    fn template_error_text_has_the_line() {
        let at = |line| TemplateError {
            line,
            message: "filtro sconosciuto".into(),
        };
        assert_eq!(at(Some(4)).to_string(), "riga 4: filtro sconosciuto");
        assert_eq!(at(None).to_string(), "filtro sconosciuto");
    }

    #[test]
    fn file_template_debug_never_shows_the_source() {
        let view = FileTemplateView {
            vendor: Vendor::Yealink,
            model: "T54W".into(),
            mode: TemplateMode::Extra,
            source: "account.1.password = segretissima".into(),
            updated_at: None,
            last_error: None,
        };
        for text in [format!("{view:?}"), format!("{view:#?}")] {
            assert!(!text.contains("segretissima"), "{text}");
            assert!(text.contains("source_len"), "{text}");
        }
    }
}
