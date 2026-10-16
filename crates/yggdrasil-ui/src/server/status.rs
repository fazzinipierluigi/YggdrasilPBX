//! Stato di Asterisk e di MongoDB per la dashboard.
//!
//! I tipi qui sotto rispecchiano quelli di `yggdrasil-asterisk-supervisor`
//! (`AsteriskState`, `AsteriskStatus`): quel crate dipende da tokio, reqwest e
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
}

/// Risposta di [`system_status`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SystemStatus {
    pub asterisk: AsteriskStatus,
    /// `ping` di MongoDB riuscito.
    pub mongo_ok: bool,
}

/// Stato di Asterisk e di MongoDB. Accesso dichiarato: `Some(tenant)` richiede
/// `Stato: Lettura` su quel tenant, `None` la sessione di piattaforma.
#[server(name = SystemStatusCall, prefix = "/api", endpoint = "system_status")]
pub async fn system_status(tenant: Option<String>) -> Result<SystemStatus, ServerFnError> {
    (super::backend::status_backend()?.system_status)(tenant).await
}
