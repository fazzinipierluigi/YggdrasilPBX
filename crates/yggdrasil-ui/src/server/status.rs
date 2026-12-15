//! Stato di Asterisk e di MongoDB per la dashboard.
//!
//! I tipi qui sotto rispecchiano quelli di `yggdrasil-asterisk-supervisor`
//! (`AsteriskState`, `AsteriskStatus`, `ReloadOutcome`; `RegenerationOutcome` viene da
//! `yggdrasil_server::services`): quel crate dipende da tokio, reqwest e
//! dal driver di MongoDB e non si compila per il browser, mentre la risposta
//! della server function deve essere nota anche al client WASM. Il server
//! converte l'uno nell'altro (`yggdrasil_server::ui_status`).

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

/// Esito di una rigenerazione della configurazione.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RegenerationOutcome {
    /// Secondi Unix della registrazione dell'esito: dopo la scrittura dei
    /// file e, se c'era, dopo il reload.
    pub at_unix: i64,
    /// File scritti e, se un reload era atteso, reload riuscito.
    pub ok: bool,
    /// Un file è cambiato e la rigenerazione ha chiesto il reload.
    pub reloaded: bool,
}

/// Esito di un reload della configurazione via ARI.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReloadOutcome {
    /// Secondi Unix della fine del reload.
    pub at_unix: i64,
    /// `true` se tutti i moduli sono stati ricaricati.
    pub ok: bool,
}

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
