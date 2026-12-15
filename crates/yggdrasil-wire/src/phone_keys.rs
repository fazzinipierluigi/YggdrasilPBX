//! Tasti dei telefoni e modelli dei tasti del tenant: il catalogo dei
//! modelli, i tasti salvati e quelli che il file scrive, gli avvisi della
//! risoluzione. I tipi dei tasti vengono da telephony, che li ri-esporta e
//! tiene la logica (codici di servizio, validazione, risoluzione).
//!
//! Le date sono [`Timestamp`]. Sono tutti corpi della REST (`ToSchema`):
//! l'unica tolleranza in lettura sono gli avvisi dei tasti di
//! [`PhoneKeysView`] (`deserialize_with`, che lo schema non vede).

use serde::{Deserialize, Serialize};

use crate::Timestamp;
use crate::phones::Vendor;

// ------------------------------------------------------------- telephony ----

/// Telefono fisso o base DECT (la linea N va al portatile N).
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeviceKind {
    Desk,
    DectBase,
}

crate::wire_names!(DeviceKind {
    Desk => "desk",
    DectBase => "dect_base",
});

/// Codici di servizio del PBX richiamabili da un tasto.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ServiceCode {
    HotdeskLogin,
    HotdeskLogout,
    QueueToggle,
    QueuePause,
    Voicemail,
    /// Non disturbare (Fase 4, pezzo 6): BLF su `*76{linea 1}`, con la spia.
    Dnd,
}

crate::wire_names!(ServiceCode {
    HotdeskLogin => "hotdesk_login",
    HotdeskLogout => "hotdesk_logout",
    QueueToggle => "queue_toggle",
    QueuePause => "queue_pause",
    Voicemail => "voicemail",
    Dnd => "dnd",
});

#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum KeyKind {
    Line {
        line: u8,
    },
    Blf {
        extension: String,
    },
    Park {
        slot: u32,
    },
    SpeedDial {
        number: String,
    },
    Service {
        code: ServiceCode,
    },
    /// Apre la directory del telefono (pezzo 8).
    Directory,
}

/// Tasto salvato: `module` 0 è il telefono, 1… i moduli di espansione;
/// `index` parte da 1.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Key {
    pub module: u8,
    pub index: u16,
    pub kind: KeyKind,
    #[serde(default)]
    pub label: Option<String>,
}

/// Azione di un tasto per i generatori.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum KeyAction {
    Line {
        line: u8,
    },
    /// Interni e slot di parcheggio (lo slot ha il suo `hint`).
    Blf {
        number: String,
    },
    /// Chiamate rapide e codici di servizio.
    SpeedDial {
        number: String,
    },
    /// Directory del telefono (pezzo 8).
    Directory,
}

#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResolvedKey {
    pub module: u8,
    pub index: u16,
    pub action: KeyAction,
    /// Etichetta da scrivere: quella del tasto o la predefinita, al massimo 20 caratteri.
    pub label: String,
}

/// Avviso della risoluzione: il tasto (tranne i codici di coda) non va nel file.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum KeyWarning {
    #[serde(rename = "tasto_orfano")]
    Orphan {
        module: u8,
        index: u16,
        reason: String,
    },
    #[serde(rename = "linea_senza_interno")]
    LineWithoutExtension { index: u16, line: u8 },
    #[serde(rename = "modulo_non_montato")]
    ModuleNotMounted { module: u8 },
    #[serde(rename = "codice_coda_senza_code")]
    QueueCodeWithoutQueues { index: u16 },
}

// ------------------------------------------------------------- servizio ----

/// Modulo di espansione di un modello del catalogo.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExpansionRow {
    pub name: String,
    pub keys: u16,
    pub max_modules: u8,
}

/// Modello del catalogo (`GET /{slug}/phones/models`).
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelRow {
    pub vendor: Vendor,
    pub model: String,
    pub kind: DeviceKind,
    pub lines: u8,
    pub keys: u16,
    /// Posizioni (1…`line_keys`) che accettano un tasto «linea».
    pub line_keys: u16,
    pub expansion: Option<ExpansionRow>,
}

/// I tasti seguono il modello del tenant o sono propri del telefono.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum KeysMode {
    Inherit,
    Custom,
}

crate::wire_names!(KeysMode {
    Inherit => "inherit",
    Custom => "custom",
});

/// Tasti del telefono: quelli salvati (del modello del tenant con
/// `inherit`, propri con `custom`), quelli che il file scrive e gli avvisi.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PhoneKeysView {
    pub mode: KeysMode,
    pub keys: Vec<Key>,
    pub effective: Vec<ResolvedKey>,
    #[serde(deserialize_with = "crate::known_only")]
    pub warnings: Vec<KeyWarning>,
}

/// Modello dei tasti del tenant nell'elenco.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TemplateRow {
    pub vendor: Vendor,
    pub model: String,
    /// Tasti configurati.
    pub keys: usize,
    /// Telefoni di quel modello che seguono il modello (`inherit`).
    pub phones: usize,
}

/// Modello dei tasti del tenant.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TemplateView {
    pub vendor: Vendor,
    pub model: String,
    pub keys: Vec<Key>,
    #[cfg_attr(feature = "openapi", schema(value_type = Option<String>, format = DateTime))]
    pub updated_at: Option<Timestamp>,
}

#[cfg(test)]
mod tests {
    use super::*;

    type Outcome = Result<(), serde_json::Error>;

    fn assert_names<T>(variants: &[T], as_str: fn(T) -> &'static str)
    where
        T: Copy + std::fmt::Debug + PartialEq + Serialize + std::str::FromStr,
    {
        for &variant in variants {
            let name = as_str(variant);
            assert_eq!(
                serde_json::to_value(variant).ok(),
                Some(serde_json::Value::String(name.to_string())),
                "{variant:?}"
            );
            assert!(name.parse::<T>().ok() == Some(variant), "{variant:?}");
        }
    }

    #[test]
    fn as_str_matches_serde() {
        assert_names(DeviceKind::WIRE_VARIANTS, DeviceKind::as_str);
        assert_names(ServiceCode::WIRE_VARIANTS, ServiceCode::as_str);
        assert_names(KeysMode::WIRE_VARIANTS, KeysMode::as_str);
    }

    /// Un avviso dei tasti che questa versione non conosce si scarta, gli
    /// altri restano.
    #[test]
    fn keys_view_skips_unknown_warnings() -> Outcome {
        let view: PhoneKeysView = serde_json::from_value(serde_json::json!({
            "mode": "custom",
            "keys": [],
            "effective": [],
            "warnings": [
                {"type": "tasto_futuro", "index": 3},
                {"type": "modulo_non_montato", "module": 2}
            ]
        }))?;
        assert_eq!(
            view.warnings,
            vec![KeyWarning::ModuleNotMounted { module: 2 }]
        );
        Ok(())
    }
}
