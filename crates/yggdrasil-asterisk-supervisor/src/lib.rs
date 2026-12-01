//! Orchestrazione del ciclo di vita di Asterisk come sottoprocesso: assicura
//! l'installazione ([`ensure_installed`], via `yggdrasil-updater`), genera una
//! configurazione Asterisk minima e fissa ([`generate_minimal_config`] — non
//! legge ancora interni/trunk reali, arriverà con `yggdrasil-telephony`), avvia
//! il processo e lo supervisiona con health check periodico via `yggdrasil-ari`
//! e restart con backoff esponenziale ([`run`]). L'arresto usa arresto immediato
//! via SIGKILL (nessun drenaggio delle chiamate attive); lo stop "gracefully"
//! con drenaggio chiamate arriverà col self-update reale del binario Asterisk
//! (ADR-0004). Vedi `docs/superpowers/specs/2026-09-26-asterisk-lifecycle-design.md`.
//!
//! # Test suite
//! I test in `tests/lifecycle.rs` condividono variabili d'ambiente di processo
//! e richiedono l'esecuzione con un solo thread di test. Eseguire con:
//! `cargo test -p yggdrasil-asterisk-supervisor -- --test-threads=1`
//! (senza questo flag la suite è flaky per un motivo strutturale).

mod asterisk_config;
mod config;
mod control;
mod error;
mod install;
mod log_file;
mod platform_config;
mod status;
mod supervisor;

pub use asterisk_config::{
    FEATURES_CONF, FEATURES_CONF_TEXT, TENANT_MOH_CONF, VOICEMAIL_CONF, generate_minimal_config,
    sounds_base_dir, voicemail_spool_dir,
};
pub use config::{BackoffConfig, SupervisorConfig, next_delay, security_log_path};
pub use control::{AsteriskDesired, control_channel};
pub use error::SupervisorError;
pub use install::ensure_installed;
pub use platform_config::{load_config, validate_public_key};
pub use status::{AsteriskState, AsteriskStatus, ReloadOutcome, status_channel};
pub use supervisor::run;
