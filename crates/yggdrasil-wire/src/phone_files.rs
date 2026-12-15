//! File e firmware dei telefoni: per ora il firmware del dettaglio del
//! telefono e il suo avviso (il resto arriva con il task W3).

use serde::{Deserialize, Serialize};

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
