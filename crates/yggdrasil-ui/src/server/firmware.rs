//! Tipi della pagina di piattaforma «Firmware» (`/platform/admin/firmware`,
//! Fase 3, pezzo 3): libreria, predefiniti per modello e modelli del
//! catalogo per il caricamento. Li usano anche la TUI e il suo canale.
//!
//! Il backend (`yggdrasil_server::ui_firmware`) chiama il servizio
//! `services::firmware`, lo stesso della REST. Il caricamento non passa da
//! qui: la pagina manda il file come corpo a `POST /platform/firmware`
//! (stessa rotta e stessi errori della REST). Date in secondi Unix,
//! produttori come i valori serde del dominio.

use super::phones::ModelView;
use serde::{Deserialize, Serialize};

/// Una voce della libreria.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FirmwareEntryView {
    /// 16 cifre esadecimali minuscole.
    pub short_id: String,
    pub sha256: String,
    /// Valore serde del produttore (`crate::phones::VENDORS`).
    pub vendor: String,
    pub models: Vec<String>,
    pub version: String,
    pub file_name: String,
    pub size: u64,
    pub uploaded_at_unix: Option<i64>,
    /// Vuota: nessuna nota.
    pub note: String,
    /// Il file c'è sul disco (altrimenti Badge «File mancante»).
    pub file_present: bool,
    /// Chi la usa, come `crate::phones::firmware_reference_text`.
    pub used_by: Vec<String>,
}

/// Predefinito di piattaforma di un modello del catalogo.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FirmwareDefaultRow {
    pub vendor: String,
    pub model: String,
    /// `None`: nessun predefinito.
    pub version: Option<String>,
    /// Versioni della libreria per il modello.
    pub available: Vec<String>,
}

/// La pagina di piattaforma: libreria, occupazione, predefiniti e modelli
/// del catalogo che ricevono firmware (Fanvil no).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct FirmwareLibraryView {
    pub entries: Vec<FirmwareEntryView>,
    pub total_size: u64,
    pub quota: u64,
    pub defaults: Vec<FirmwareDefaultRow>,
    pub models: Vec<ModelView>,
}
