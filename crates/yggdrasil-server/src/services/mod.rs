//! Strato di servizio condiviso fra gli handler REST (la v1 in `api_v1/`,
//! le rotte interne del pannello in `panel_files.rs`) e i backend delle server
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

pub mod active_calls;
pub mod actor;
pub mod api_limits;
pub mod applications;
pub mod astdb;
pub mod audit;
pub mod backup;
pub mod call_control;
pub mod cdr;
pub mod classes;
pub mod conferences;
pub mod config_audit;
pub mod contacts;
pub mod cti;
mod error;
pub mod events;
pub mod extensions;
pub mod firmware;
pub mod follow_me;
pub mod hotdesk;
pub mod ivrs;
pub mod page;
pub mod paging;
pub mod parking;
pub mod personal_contacts;
pub mod personal_tokens;
pub mod phones;
pub mod platform_audit;
pub mod platform_trunks;
pub mod presence;
pub mod queue_agents;
pub mod queues;
pub mod recordings;
pub mod registration;
pub mod ring_groups;
pub mod roles;
pub mod routes;
pub mod schedules;
pub mod secretary;
pub mod security;
pub mod settings;
pub mod sip_tls;
pub mod sounds;
pub mod tftp;
pub mod trunks;
pub mod users;
pub mod voicemail;
pub mod webhooks;

pub use error::ServiceError;

use crate::tenant::AppState;
use yggdrasil_telephony::TelephonyError;

/// Rigenera la configurazione di Asterisk per tutti i tenant e notifica il
/// reload. Un errore resta nel log: verso il chiamante è `Internal`.
pub(crate) async fn regenerate_and_reload(state: &AppState) -> Result<(), ServiceError> {
    let changed = match yggdrasil_telephony::config_gen::generate_config(
        &state.mongo,
        &state.asterisk_config_dir,
        &state.asterisk_data_dir,
    )
    .await
    {
        Ok(changed) => changed,
        Err(error) => {
            tracing::error!("errore rigenerazione configurazione telefonia: {error}");
            return Err(ServiceError::Internal);
        }
    };
    // Il reload solo se un file è cambiato.
    if changed {
        state.asterisk_reload.notify_one();
    }
    // Follow-me e operatori: la semina di AstDB segue ogni generazione.
    state.hotdesk.state_sync.notify_one();
    Ok(())
}

/// `None` per un campo facoltativo vuoto.
pub(crate) fn non_empty(value: Option<String>) -> Option<String> {
    value.filter(|value| !value.is_empty())
}

/// Chi blocca la cancellazione dell'interno o della coda perché lo ha come
/// destinazione: i nomi delle rotte in entrata, poi IVR e ring group come
/// testo del dominio (`"ivr menu"`). I membri di un ring group non bloccano,
/// come i membri di una coda.
pub(crate) async fn destination_blockers(
    db: &mongodb::Database,
    kind: yggdrasil_telephony::route::DestinationKind,
    number: &str,
) -> Result<Vec<String>, TelephonyError> {
    let mut by = yggdrasil_telephony::route::routes_with_destination(db, kind, number).await?;
    if let Some(target) = yggdrasil_telephony::route::Destination::new(kind, number).target() {
        by.extend(yggdrasil_telephony::references::destination_users(db, &target).await?);
    }
    Ok(by)
}

/// Cancellazione che il dominio può rifiutare con `Conflict` perché l'entità
/// è usata da rotte: in quel caso `InUse` con i nomi letti da `references`.
/// Se le rotte sono sparite fra il rifiuto e la lettura (`by` vuoto) la
/// cancellazione si riprova una volta; un secondo rifiuto senza nomi è
/// `Internal`. `Ok(false)`: l'entità non esiste.
pub(crate) async fn delete_unless_in_use<Delete, Deleting, References, Reading>(
    delete: Delete,
    references: References,
) -> Result<bool, ServiceError>
where
    Delete: Fn() -> Deleting,
    Deleting: Future<Output = Result<bool, TelephonyError>>,
    References: Fn() -> Reading,
    Reading: Future<Output = Result<Vec<String>, TelephonyError>>,
{
    for _ in 0..2 {
        match delete().await {
            Ok(deleted) => return Ok(deleted),
            Err(TelephonyError::Conflict(_)) => {
                let by = references().await.map_err(ServiceError::internal)?;
                if !by.is_empty() {
                    return Err(ServiceError::InUse { by });
                }
            }
            Err(TelephonyError::InUse(by)) => return Err(ServiceError::InUse { by }),
            Err(error) => return Err(ServiceError::internal(error)),
        }
    }
    Err(ServiceError::internal(
        "cancellazione rifiutata due volte senza rotte che la bloccano",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn conflict() -> TelephonyError {
        TelephonyError::Conflict("in uso".to_string())
    }

    #[tokio::test]
    async fn delete_in_use_lists_the_blocking_routes() {
        let result = delete_unless_in_use(
            || async { Err(conflict()) },
            || async { Ok(vec!["entrata".to_string()]) },
        )
        .await;
        assert_eq!(
            result,
            Err(ServiceError::InUse {
                by: vec!["entrata".to_string()]
            })
        );
    }

    #[tokio::test]
    async fn delete_retries_once_when_the_references_vanished() {
        let attempts = AtomicUsize::new(0);
        let result = delete_unless_in_use(
            || async {
                if attempts.fetch_add(1, Ordering::SeqCst) == 0 {
                    Err(conflict())
                } else {
                    Ok(true)
                }
            },
            || async { Ok(vec![]) },
        )
        .await;
        assert_eq!(result, Ok(true));
        assert_eq!(attempts.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn delete_refused_twice_without_references_is_internal() {
        let attempts = AtomicUsize::new(0);
        let result = delete_unless_in_use(
            || async {
                attempts.fetch_add(1, Ordering::SeqCst);
                Err(conflict())
            },
            || async { Ok(vec![]) },
        )
        .await;
        assert_eq!(result, Err(ServiceError::Internal));
        assert_eq!(attempts.load(Ordering::SeqCst), 2);
    }
}
