use thiserror::Error;

#[derive(Debug, Error)]
pub enum SupervisorError {
    #[error("errore dal modulo di installazione: {0}")]
    Updater(#[from] yggdrasil_updater::UpdaterError),

    #[error("errore dal client ARI: {0}")]
    Ari(#[from] yggdrasil_ari::AriError),

    #[error("errore di I/O: {0}")]
    Io(#[from] std::io::Error),

    #[error("il processo Asterisk è terminato inaspettatamente")]
    ProcessExitedUnexpectedly,
}
