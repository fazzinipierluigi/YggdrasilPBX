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

    #[error(
        "nessuna configurazione Asterisk trovata in Mongo (collezione platform_config, _id=\"asterisk\") — inseriscila prima di avviare il servizio"
    )]
    PlatformConfigMissing,

    #[error("configurazione Asterisk in Mongo non valida: {0}")]
    PlatformConfigInvalid(String),

    #[error("errore database: {0}")]
    Db(#[from] mongodb::error::Error),
}
