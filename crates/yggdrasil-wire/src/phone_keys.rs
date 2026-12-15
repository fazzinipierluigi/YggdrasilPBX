//! Tasti dei telefoni: per ora l'avviso della risoluzione, che il dettaglio
//! del telefono porta fra i suoi avvisi (il resto arriva con il task W3).

use serde::{Deserialize, Serialize};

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
