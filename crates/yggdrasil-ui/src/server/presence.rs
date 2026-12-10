//! Server function della presenza (Fase 4, pezzo 6): non disturbare e stato
//! manuale di un interno. Il backend (`yggdrasil_server::ui_presence`)
//! controlla il permesso `Presence` sul tenant dell'argomento e chiama
//! `services::presence` con l'origine `panel` (o `tui` dal canale locale).

use super::manage::ManageError;
use leptos::prelude::*;
use serde::{Deserialize, Serialize};

/// Presenza di un interno, per la scheda «Presenza».
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PresenceView {
    pub extension: String,
    pub dnd: bool,
    /// Ora locale (`AAAA-MM-GG hh:mm:ss`) dell'ultimo cambio del non
    /// disturbare; `None` se mai cambiato.
    pub dnd_changed_at: Option<String>,
    /// Origine dell'ultimo cambio (`phone`, `api`, `panel`, `tui`, `sync`).
    pub dnd_source: Option<String>,
    /// Stato manuale (`available`, `away`, `meeting`, `break`,
    /// `out_of_office`).
    pub status: String,
    /// Ora locale dell'ultimo cambio dello stato; `None` se mai cambiato.
    pub status_changed_at: Option<String>,
}

/// Una riga dell'elenco della presenza (distintivo e colonna «DND»).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PresenceRow {
    pub extension: String,
    pub dnd: bool,
    pub status: String,
}

#[cfg(feature = "ssr")]
pub use backend::PresenceBackend;

#[cfg(feature = "ssr")]
mod backend {
    use super::*;
    use crate::server::manage::ManageFuture;

    /// Implementazione lato server, nel [`crate::server::ManageBackend`].
    #[derive(Debug, Clone, Copy)]
    pub struct PresenceBackend {
        pub presence_list: fn(String) -> ManageFuture<Vec<PresenceRow>>,
        pub presence_get: fn(String, String) -> ManageFuture<Option<PresenceView>>,
        pub presence_set_dnd: fn(String, String, bool) -> ManageFuture<PresenceView>,
        pub presence_set_status: fn(String, String, String) -> ManageFuture<PresenceView>,
    }
}

/// Backend dal contesto.
#[cfg(feature = "ssr")]
fn presence() -> Result<PresenceBackend, ManageError> {
    Ok(super::manage::manage_backend()?.presence)
}

/// Gli interni del tenant con non disturbare e stato. `Presence: Elenco`.
#[server(prefix = "/api", endpoint = "presence_list")]
pub async fn presence_list(tenant: String) -> Result<Vec<PresenceRow>, ManageError> {
    (presence()?.presence_list)(tenant).await
}

/// Presenza dell'interno `number`; `None` per una postazione o un interno
/// che non c'è. `Presence: Lettura`.
#[server(prefix = "/api", endpoint = "presence_get")]
pub async fn presence_get(
    tenant: String,
    number: String,
) -> Result<Option<PresenceView>, ManageError> {
    (presence()?.presence_get)(tenant, number).await
}

/// Attiva o disattiva il non disturbare. `Presence: Scrittura`.
#[server(prefix = "/api", endpoint = "presence_set_dnd")]
pub async fn presence_set_dnd(
    tenant: String,
    number: String,
    dnd: bool,
) -> Result<PresenceView, ManageError> {
    (presence()?.presence_set_dnd)(tenant, number, dnd).await
}

/// Cambia lo stato manuale. `Presence: Scrittura`.
#[server(prefix = "/api", endpoint = "presence_set_status")]
pub async fn presence_set_status(
    tenant: String,
    number: String,
    status: String,
) -> Result<PresenceView, ManageError> {
    (presence()?.presence_set_status)(tenant, number, status).await
}
