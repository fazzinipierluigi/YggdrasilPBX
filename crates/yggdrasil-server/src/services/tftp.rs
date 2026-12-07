//! TFTP integrato della piattaforma (spec §12.1): stato e accensione.
//! Usato dalla REST di piattaforma, dal pannello e dalla TUI con gli stessi
//! esiti. Segnaposto: le regole le scrive il Task 4.

use super::ServiceError;
use super::security::PlatformCtx;
use crate::tenant::AppState;
use crate::tftp::ListenerStatus;
use yggdrasil_telephony::provisioning::tftp::TftpConfig;

/// Configurazione e stato del listener.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TftpView {
    pub config: TftpConfig,
    pub listener: ListenerStatus,
}

/// Configurazione corrente e stato del listener.
pub async fn tftp_get(state: &AppState) -> Result<TftpView, ServiceError> {
    Ok(TftpView {
        config: state.tftp.config.borrow().clone(),
        listener: state.tftp.status(),
    })
}

/// Cambia accensione e porta (`port` assente: resta quella corrente).
/// Segnaposto: non cambia nulla.
pub async fn tftp_set(
    state: &AppState,
    _ctx: &PlatformCtx,
    _enabled: bool,
    _port: Option<u16>,
) -> Result<TftpView, ServiceError> {
    tftp_get(state).await
}
