//! Stato osservabile del supervisore di Asterisk, pubblicato su un canale
//! `tokio::sync::watch`: il supervisore scrive a ogni transizione, la UI web
//! (dashboard) legge l'ultimo valore senza mai bloccare il supervisore.

use serde::{Deserialize, Serialize};
use tokio::sync::watch;

/// Fase del ciclo di vita del processo Asterisk.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum AsteriskState {
    /// Download o verifica dell'installazione in corso.
    Installing,
    /// Processo lanciato, primo health check ARI non ancora superato.
    Starting,
    /// Processo vivo e health check ARI superato.
    Running,
    /// Processo terminato (crash o reload), in attesa di essere rilanciato.
    Restarting,
    /// Supervisore terminato.
    Stopped,
}

/// Fotografia dello stato del supervisore.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AsteriskStatus {
    pub state: AsteriskState,
    pub restarts: u32,
    /// Secondi Unix dell'ultimo riavvio (crash o reload), `None` se mai riavviato.
    pub last_restart_unix: Option<i64>,
    /// Esito dell'ultimo health check ARI, `None` prima del primo.
    pub last_health_ok: Option<bool>,
}

impl AsteriskStatus {
    /// Stato iniziale: processo in avvio, nessun riavvio, nessun health check.
    pub fn initial() -> Self {
        Self {
            state: AsteriskState::Starting,
            restarts: 0,
            last_restart_unix: None,
            last_health_ok: None,
        }
    }
}

/// Crea il canale di stato, inizialmente [`AsteriskStatus::initial`] (`Starting`).
pub fn status_channel() -> (
    watch::Sender<AsteriskStatus>,
    watch::Receiver<AsteriskStatus>,
) {
    watch::channel(AsteriskStatus::initial())
}
