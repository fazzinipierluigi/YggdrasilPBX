//! Segreteria: le caselle e i messaggi come li manda il servizio al
//! pannello e alla TUI.
//!
//! Non sono corpi della REST (la v1 ha le sue viste, `BoxSummary` e
//! `VoicemailMessage` di `api_v1::voicemail`). `Folder` invece sì: lo usa
//! anche la v1.

use serde::{Deserialize, Serialize};

/// Cartella di una casella: `inbox` («nuovi») e `old` («vecchi») in JSON.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "snake_case")]
pub enum Folder {
    Inbox,
    Old,
}

/// Una casella nell'elenco delle caselle.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BoxSummary {
    pub extension: String,
    pub enabled: bool,
    pub new: usize,
    pub old: usize,
}

/// Un messaggio nell'elenco. La riga si indica con `folder`, `index` e `id`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MessageRow {
    pub id: String,
    pub folder: Folder,
    pub index: u32,
    /// Numero di chi ha chiamato: un interno com'è, un numero esterno
    /// completo con `PersonalData: Lettura` e censurato senza. `None` se il
    /// messaggio non lo porta.
    pub caller: Option<String>,
    /// Nome di chi ha chiamato: per un numero esterno solo con
    /// `PersonalData: Lettura`.
    pub caller_name: Option<String>,
    /// Ricezione, in millisecondi Unix.
    pub received_ms: i64,
    pub duration_s: u32,
}
