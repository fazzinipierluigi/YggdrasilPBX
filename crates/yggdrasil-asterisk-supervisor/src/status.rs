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
    /// Processo terminato (crash, health check fallito o reload via ARI
    /// fallito), in attesa di essere rilanciato.
    Restarting,
    /// Processo fermato su comando dell'operatore: il servizio continua e
    /// Asterisk resta fermo finché l'operatore non lo riavvia.
    StoppedByOperator,
    /// Supervisore terminato.
    Stopped,
}

/// Fotografia dello stato del supervisore.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AsteriskStatus {
    pub state: AsteriskState,
    pub restarts: u32,
    /// Secondi Unix dell'ultimo riavvio (crash, health check o reload via ARI
    /// fallito), `None` se mai riavviato.
    pub last_restart_unix: Option<i64>,
    /// Esito dell'ultimo health check ARI, `None` prima del primo.
    pub last_health_ok: Option<bool>,
    /// Reload della configurazione via ARI tentati (uno per raffica di
    /// notifiche), riusciti o no.
    #[serde(default)]
    pub reloads: u32,
    /// Reload via ARI iniziati: cresce quando la finestra di accorpamento
    /// si chiude, prima delle richieste ARI. Una notifica arrivata dopo
    /// quel punto vale per il reload seguente, quindi i file scritti prima
    /// di leggere questo valore `n` sono caricati al più tardi dal reload
    /// numero `n + 1` (contato in `reloads` alla fine).
    #[serde(default)]
    pub reloads_started: u32,
    /// Ora ed esito dell'ultimo reload via ARI, `None` se mai tentato. Un
    /// esito negativo è seguito da un riavvio (contato in `restarts`).
    #[serde(default)]
    pub last_reload: Option<ReloadOutcome>,
}

/// Esito di un reload della configurazione via ARI.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReloadOutcome {
    /// Secondi Unix della fine del reload.
    pub at_unix: i64,
    /// `true` se tutti i moduli sono stati ricaricati.
    pub ok: bool,
}

impl AsteriskStatus {
    /// Stato iniziale: processo in avvio, nessun riavvio, nessun health check.
    pub fn initial() -> Self {
        Self {
            state: AsteriskState::Starting,
            restarts: 0,
            last_restart_unix: None,
            last_health_ok: None,
            reloads: 0,
            reloads_started: 0,
            last_reload: None,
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
