//! Stato di Asterisk e di MongoDB per la dashboard.
//!
//! I tipi qui sotto rispecchiano quelli di `yggdrasil-asterisk-supervisor`
//! (`AsteriskState`, `AsteriskStatus`): quel crate dipende da tokio,
//! reqwest e dal driver di MongoDB e non si compila per il browser, mentre
//! la risposta della server function deve essere nota anche al client WASM.
//! Il server converte l'uno nell'altro (`yggdrasil_server::ui_status`).
//! `ReloadOutcome` e `RegenerationOutcome` sono invece gli stessi del
//! supervisore e del servizio (`yggdrasil-wire`).

use leptos::prelude::*;
use serde::{Deserialize, Serialize};

/// Fase del ciclo di vita del processo Asterisk.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum AsteriskState {
    Installing,
    Starting,
    Running,
    Restarting,
    /// Fermato dall'operatore (TUI): il servizio continua a girare.
    StoppedByOperator,
    Stopped,
}

/// Fotografia dello stato del supervisore di Asterisk.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AsteriskStatus {
    pub state: AsteriskState,
    pub restarts: u32,
    /// Secondi Unix dell'ultimo riavvio, `None` se mai riavviato.
    pub last_restart_unix: Option<i64>,
    /// Esito dell'ultimo health check ARI, `None` prima del primo. Dopo un
    /// riavvio conserva il valore del processo precedente: va mostrato solo
    /// con lo stato `Running`.
    pub last_health_ok: Option<bool>,
    /// Reload della configurazione via ARI tentati.
    #[serde(default)]
    pub reloads: u32,
    /// Ora ed esito dell'ultimo reload via ARI, `None` se mai tentato.
    #[serde(default)]
    pub last_reload: Option<ReloadOutcome>,
    /// Ora ed esito dell'ultima rigenerazione della configurazione, anche
    /// senza file cambiati (e quindi senza reload); `None` se mai fatta o
    /// se l'ultima aspetta ancora il reload.
    #[serde(default)]
    pub last_regeneration: Option<RegenerationOutcome>,
}

pub use yggdrasil_wire::status::{RegenerationOutcome, ReloadOutcome};

/// Risposta di [`tenant_system_status`] e [`platform_system_status`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SystemStatus {
    pub asterisk: AsteriskStatus,
    /// `ping` di MongoDB riuscito.
    pub mongo_ok: bool,
}

/// Stato di Asterisk e di MongoDB per il tenant `tenant`. Accesso dichiarato:
/// `Stato: Lettura` su quel tenant.
#[server(prefix = "/api", endpoint = "tenant_system_status")]
pub async fn tenant_system_status(tenant: String) -> Result<SystemStatus, ServerFnError> {
    (super::backend::status_backend()?.tenant_system_status)(tenant).await
}

/// Stato di Asterisk e di MongoDB per la piattaforma. Accesso dichiarato:
/// sessione di piattaforma.
#[server(prefix = "/api", endpoint = "platform_system_status")]
pub async fn platform_system_status() -> Result<SystemStatus, ServerFnError> {
    (super::backend::status_backend()?.platform_system_status)().await
}
