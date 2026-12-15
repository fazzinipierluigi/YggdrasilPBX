//! Server function delle chiamate attive (`/{t}/admin/calls` e
//! `/platform/admin/calls`).
//!
//! I canali vengono dal `watch` delle chiamate attive del server
//! (`AppState.active_calls`, eventi ARI). Il tenant di un canale si ricava
//! con `yggdrasil_ari::tenant_of` sugli slug di TUTTI i tenant: il tenant
//! vede solo i propri, la piattaforma tutti con il loro tenant.

use super::manage::ManageError;
use leptos::prelude::*;
use serde::{Deserialize, Serialize};

/// Che cosa c'è dall'altra parte del canale, per il tenant: uno dei suoi
/// interni, uno dei suoi trunk, oppure altro (o non si sa).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Hash)]
pub enum EndpointKind {
    Extension,
    Trunk,
    Other,
}

/// Un canale attivo. Una chiamata fra due parti ha un canale per parte.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Hash)]
pub struct CallRow {
    /// Id ARI del canale.
    pub channel_id: String,
    /// Nome del canale (`PJSIP/acme-100-00000001`).
    pub channel: String,
    /// Per il tenant l'identificatore senza lo slug (`100`, `sede`); per la
    /// piattaforma l'endpoint completo (`acme-100`).
    pub endpoint: String,
    pub endpoint_kind: EndpointKind,
    /// Solo nella vista della piattaforma: il tenant del canale, `None` se
    /// non è riconoscibile.
    pub tenant: Option<String>,
    /// Numero (o nome) del chiamante.
    pub caller: String,
    /// Numero (o nome) della linea connessa.
    pub connected: String,
    /// Stato ARI del canale (`Up`, `Ringing`, ...).
    pub state: String,
    /// Inizio del canale, in secondi Unix.
    pub since_unix: i64,
}

/// Risposta di [`active_calls_list`] e [`platform_active_calls`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CallsSnapshot {
    /// ARI raggiungibile: con `false` l'elenco è vuoto perché non si sa,
    /// non perché non ci sono chiamate.
    pub available: bool,
    /// Ora del server alla lettura (secondi Unix): la durata si calcola su
    /// questa, non sull'orologio del browser.
    pub now_unix: i64,
    pub calls: Vec<CallRow>,
}

/// Canali attivi del tenant. Accesso dichiarato: `ActiveCalls: Elenco`.
#[server(prefix = "/api", endpoint = "active_calls_list")]
pub async fn active_calls_list(tenant: String) -> Result<CallsSnapshot, ManageError> {
    (super::manage::manage_backend()?.active_calls_list)(tenant).await
}

/// Canali attivi di tutti i tenant. Accesso dichiarato: sessione di
/// piattaforma.
#[server(prefix = "/api", endpoint = "platform_active_calls")]
pub async fn platform_active_calls() -> Result<CallsSnapshot, ManageError> {
    (super::manage::manage_backend()?.platform_active_calls)().await
}
