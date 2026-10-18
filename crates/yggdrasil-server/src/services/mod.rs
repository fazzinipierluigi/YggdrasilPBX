//! Strato di servizio condiviso fra gli handler REST (`extensions.rs`,
//! `queues.rs`, `trunks.rs`, `call_routes.rs`) e i backend delle server
//! function della UI: validazione con il campo responsabile, integrità dei
//! riferimenti, unicità dell'host dei trunk, rigenerazione della
//! configurazione e reload passano da qui, una volta sola. Vedi
//! `docs/superpowers/specs/2026-10-18-phase1-ui-pages-design.md`.
//!
//! Ogni funzione riceve lo stato dell'applicazione e il tenant già
//! risolto (e autorizzato) dal chiamante; ogni scrittura riuscita rigenera
//! la configurazione di Asterisk e notifica il reload. Gli errori sono
//! [`ServiceError`]: il chiamante REST li traduce con
//! [`ServiceError::into_response`], la UI con i propri messaggi.

mod error;
pub mod extensions;
pub mod queues;
pub mod routes;
pub mod trunks;

pub use error::ServiceError;

use crate::tenant::AppState;

/// Rigenera la configurazione di Asterisk per tutti i tenant e notifica il
/// reload. Un errore resta nel log: verso il chiamante è `Internal`.
pub(crate) async fn regenerate_and_reload(state: &AppState) -> Result<(), ServiceError> {
    if let Err(error) =
        yggdrasil_telephony::config_gen::generate_config(&state.mongo, &state.asterisk_config_dir)
            .await
    {
        tracing::error!("errore rigenerazione configurazione telefonia: {error}");
        return Err(ServiceError::Internal);
    }
    state.asterisk_reload.notify_one();
    Ok(())
}

/// `None` per un campo facoltativo vuoto.
pub(crate) fn non_empty(value: Option<String>) -> Option<String> {
    value.filter(|value| !value.is_empty())
}
