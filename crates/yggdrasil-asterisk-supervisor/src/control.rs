//! Comando dell'operatore sul processo Asterisk: avviarlo o fermarlo senza
//! fermare il servizio. Il supervisore legge il valore desiderato da un canale
//! `tokio::sync::watch`.

use tokio::sync::watch;

/// Stato voluto dall'operatore per il processo Asterisk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AsteriskDesired {
    /// Asterisk deve girare (valore iniziale).
    Running,
    /// Asterisk deve restare fermo finché l'operatore non lo riavvia.
    Stopped,
}

/// Crea il canale di controllo, inizialmente [`AsteriskDesired::Running`].
pub fn control_channel() -> (
    watch::Sender<AsteriskDesired>,
    watch::Receiver<AsteriskDesired>,
) {
    watch::channel(AsteriskDesired::Running)
}
