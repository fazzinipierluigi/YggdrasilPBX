//! Tipi della pagina di piattaforma «Firmware» (`/platform/admin/firmware`,
//! Fase 3, pezzo 3): libreria, predefiniti per modello e modelli del
//! catalogo per il caricamento. Li usano anche la TUI e il suo canale.
//!
//! Il backend (`yggdrasil_server::ui_firmware`) chiama il servizio
//! `services::firmware`, lo stesso della REST. Il caricamento non passa da
//! qui: la pagina manda il file come corpo a `POST /platform/firmware`
//! (stessa rotta e stessi errori della REST). Date in secondi Unix,
//! produttori come i valori serde del dominio.

use super::manage::ManageError;
use super::phones::ModelView;
use leptos::prelude::*;
use serde::{Deserialize, Serialize};

/// Una voce della libreria.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Hash)]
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
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Hash)]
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
    /// Byte di un file, al massimo: la pagina rifiuta prima di inviare.
    #[serde(default)]
    pub max_file: u64,
    pub defaults: Vec<FirmwareDefaultRow>,
    pub models: Vec<ModelView>,
}

// ---------------------------------------------------- server function ----

/// La pagina di piattaforma. Accesso dichiarato: sessione di piattaforma.
#[server(prefix = "/api", endpoint = "platform_firmware")]
pub async fn platform_firmware() -> Result<FirmwareLibraryView, ManageError> {
    (firmware_backend()?.library)().await
}

/// Modelli (separati da virgola) e nota di una voce. Vuoto: salvato, la
/// pagina si ricarica; altrimenti chi usa un modello tolto (409 della
/// REST), e nulla cambia. Accesso dichiarato: sessione di piattaforma.
#[server(prefix = "/api", endpoint = "platform_firmware_update")]
pub async fn platform_firmware_update(
    short_id: String,
    #[server(default)] models: String,
    #[server(default)] note: String,
) -> Result<Vec<String>, ManageError> {
    (firmware_backend()?.update)(short_id, models, note).await
}

/// Cancella una voce. Vuoto: cancellata, la pagina si ricarica; altrimenti
/// chi la usa (409 della REST), e nulla cambia. Accesso dichiarato:
/// sessione di piattaforma.
#[server(prefix = "/api", endpoint = "platform_firmware_delete")]
pub async fn platform_firmware_delete(short_id: String) -> Result<Vec<String>, ManageError> {
    (firmware_backend()?.delete)(short_id).await
}

/// Predefinito di piattaforma di un modello; `version` vuota lo toglie.
/// Accesso dichiarato: sessione di piattaforma.
#[server(prefix = "/api", endpoint = "platform_firmware_default")]
pub async fn platform_firmware_default(
    vendor: String,
    model: String,
    #[server(default)] version: String,
) -> Result<(), ManageError> {
    (firmware_backend()?.set_default)(vendor, model, version).await
}

#[cfg(feature = "ssr")]
pub use backend::{FirmwareBackend, firmware_backend};

#[cfg(feature = "ssr")]
mod backend {
    use super::FirmwareLibraryView;
    use crate::server::manage::{ManageError, ManageFuture};

    /// Implementazione lato server delle server function della pagina
    /// «Firmware», fornita da `yggdrasil-server` (`ui_firmware`) nel campo
    /// `firmware` di `ManageBackend`.
    #[derive(Debug, Clone, Copy)]
    pub struct FirmwareBackend {
        pub library: fn() -> ManageFuture<FirmwareLibraryView>,
        /// `short_id`, modelli separati da virgola, nota.
        pub update: fn(String, String, String) -> ManageFuture<Vec<String>>,
        pub delete: fn(String) -> ManageFuture<Vec<String>>,
        /// Produttore, modello, versione (vuota: nessuna).
        pub set_default: fn(String, String, String) -> ManageFuture<()>,
    }

    /// Backend di `ManageBackend`; se manca dal contesto, un errore generico.
    pub fn firmware_backend() -> Result<FirmwareBackend, ManageError> {
        Ok(crate::server::manage::manage_backend()?.firmware)
    }
}
