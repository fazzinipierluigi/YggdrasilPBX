//! Segnali di shutdown del processo: SIGINT (Ctrl-C) e SIGTERM (`systemctl
//! stop`). La registrazione avviene una volta, prima di servire richieste, ed
//! è fallibile: il chiamante deve rifiutare l'avvio se fallisce, perché un
//! servizio che non può ricevere SIGTERM non può essere fermato in modo
//! ordinato (Asterisk resterebbe senza il kill del supervisor).

use tokio::signal::unix::{SignalKind, signal};

/// Registra SIGINT e SIGTERM e restituisce un future che si completa alla
/// prima ricezione di uno dei due. Va chiamata dentro un runtime tokio.
pub fn shutdown_signal() -> std::io::Result<impl std::future::Future<Output = ()> + Send + 'static>
{
    let mut interrupt = signal(SignalKind::interrupt())?;
    let mut terminate = signal(SignalKind::terminate())?;
    Ok(async move {
        tokio::select! {
            _ = interrupt.recv() => tracing::info!("ricevuto SIGINT: arresto in corso"),
            _ = terminate.recv() => tracing::info!("ricevuto SIGTERM: arresto in corso"),
        }
    })
}
