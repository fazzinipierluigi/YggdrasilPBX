//! Ascolto UDP e trasferimenti del server TFTP (spec §8). Vuoto di
//! comportamento: lo scrive il Task 3.

use crate::tenant::AppState;
use tokio_util::sync::CancellationToken;

/// Serve il TFTP sulla porta `port` finché `cancel` non è cancellato. Con
/// `Err` il bind è fallito o l'ascolto è caduto: [`super::run`] riprova dopo
/// `TftpShared::retry`. Segnaposto: ritorna subito.
pub async fn serve(
    _state: AppState,
    _port: u16,
    _cancel: CancellationToken,
) -> std::io::Result<()> {
    Ok(())
}
