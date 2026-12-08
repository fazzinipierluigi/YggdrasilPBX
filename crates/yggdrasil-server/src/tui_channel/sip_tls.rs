//! SIP cifrato della piattaforma sul canale locale (Fase 3, pezzo 4):
//! stato, accensione e spegnimento, «Ricarica ora».
//!
//! Chiamano il servizio condiviso (`services::sip_tls`, lo stesso della REST
//! di piattaforma) dopo il controllo della sessione di piattaforma. Dalla TUI
//! non c'è IP: l'audit di piattaforma parte con `ip: None`. Gli esiti non
//! riusciti diventano i testi condivisi di `yggdrasil_ui::security` (gli
//! stessi messaggi della REST); i tenant che usano il TLS sono nello stato
//! (`references`), che la TUI mostra per tenant. Mai la chiave né il PEM.

use crate::services::ServiceError;
use crate::services::security::PlatformCtx;
use crate::services::sip_tls::{self as service, SipTlsServiceError, SipTlsStatus};
use crate::ui_manage::{app_state, require_platform};
use serde::Serialize;
use serde_json::Value;
use yggdrasil_tui::{ManageError, Op};
use yggdrasil_ui::security::{
    APPLY_FAILED, GENERATION_FAILED, NO_SOURCE, PAIR_INVALID, RESTART_REQUIRED,
    RESTART_UNCONFIRMED, SIP_TLS_IN_USE,
};
use yggdrasil_ui::server::{
    SERVICE_UNAVAILABLE, SipTlsCertView, SipTlsErrorView, SipTlsUseRow, SipTlsView,
};

/// Secondi Unix di una data RFC 3339 del servizio; 0 se non si legge.
fn unix(rfc3339: &str) -> i64 {
    rfc3339
        .parse::<jiff::Timestamp>()
        .map_or(0, |at| at.as_second())
}

/// Valore serde di una fonte (`panel`, `dedicated`).
fn source_name<T: Serialize>(source: &T) -> Option<String> {
    serde_json::to_value(source)
        .ok()
        .and_then(|value| value.as_str().map(str::to_string))
}

/// Stato del servizio nella vista della UI e della TUI.
pub(super) fn view(status: &SipTlsStatus) -> SipTlsView {
    SipTlsView {
        enabled: status.enabled,
        source: status.source.as_ref().and_then(source_name),
        active: status.active.as_ref().map(|cert| SipTlsCertView {
            short: cert.short.clone(),
            source: source_name(&cert.source).unwrap_or_default(),
            subject: cert.subject.clone(),
            issuer: cert.issuer.clone(),
            sans: cert.sans.clone(),
            not_before_unix: unix(&cert.not_before),
            not_after_unix: unix(&cert.not_after),
            installed_unix: unix(&cert.installed_at),
            days_left: cert.days_left,
        }),
        last_error: status.last_error.as_ref().map(|error| SipTlsErrorView {
            at_unix: unix(&error.at),
            message: error.message.clone(),
        }),
        next_check_unix: status.next_check.as_deref().map(unix),
        ca_bundle: status.ca_bundle,
        references: status
            .references
            .iter()
            .map(|row| SipTlsUseRow {
                tenant: row.tenant.clone(),
                extensions: row.extensions,
                phones: row.phones,
                trunks: row.trunks,
            })
            .collect(),
        restart_pending: status.restart_pending,
    }
}

/// Testo condiviso di un esito non riuscito: mai il testo del dominio.
fn sip_tls_error(error: SipTlsServiceError) -> ManageError {
    ManageError::general(match error {
        SipTlsServiceError::NoSource => NO_SOURCE,
        // Il motivo della coppia è in «Ultimo errore» dello stato.
        SipTlsServiceError::Pair(_) => PAIR_INVALID,
        SipTlsServiceError::InUse(_) => SIP_TLS_IN_USE,
        SipTlsServiceError::RestartRequired => RESTART_REQUIRED,
        SipTlsServiceError::RestartUnconfirmed => RESTART_UNCONFIRMED,
        SipTlsServiceError::Apply(message) if message == service::GENERATION_FAILED => {
            GENERATION_FAILED
        }
        SipTlsServiceError::Apply(_) => APPLY_FAILED,
        SipTlsServiceError::Service(_) => SERVICE_UNAVAILABLE,
    })
}

fn json(status: &SipTlsStatus) -> Result<Value, ManageError> {
    serde_json::to_value(view(status)).map_err(|_| {
        tracing::error!("stato del SIP cifrato non serializzabile");
        ManageError::general(SERVICE_UNAVAILABLE)
    })
}

/// Esegue una `Op` del SIP cifrato con il servizio condiviso.
pub(super) async fn run(op: Op) -> Result<Value, ManageError> {
    let admin = require_platform().await?;
    let state = app_state()?;
    let ctx = PlatformCtx { admin, ip: None };
    match op {
        Op::SipTlsGet => {
            let status = service::status(&state)
                .await
                .map_err(|error: ServiceError| sip_tls_error(SipTlsServiceError::Service(error)))?;
            json(&status)
        }
        Op::SipTlsSet { enabled, restart } => {
            let status = service::set_enabled(&state, &ctx, enabled, restart)
                .await
                .map_err(sip_tls_error)?;
            json(&status)
        }
        Op::SipTlsReload => {
            let status = service::reload(&state, &ctx).await.map_err(sip_tls_error)?;
            json(&status)
        }
        // Le altre operazioni non passano di qui.
        _ => Err(ManageError::general(SERVICE_UNAVAILABLE)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Ogni esito del servizio diventa un testo condiviso, mai quello del
    /// dominio.
    #[test]
    fn errors_become_the_shared_texts() {
        let cases = [
            (SipTlsServiceError::NoSource, NO_SOURCE),
            (SipTlsServiceError::InUse(Vec::new()), SIP_TLS_IN_USE),
            (SipTlsServiceError::RestartRequired, RESTART_REQUIRED),
            (SipTlsServiceError::RestartUnconfirmed, RESTART_UNCONFIRMED),
            (
                SipTlsServiceError::Apply(service::GENERATION_FAILED.to_string()),
                GENERATION_FAILED,
            ),
            (
                SipTlsServiceError::Apply("errore di Asterisk con /etc/x".to_string()),
                APPLY_FAILED,
            ),
        ];
        for (error, text) in cases {
            assert_eq!(sip_tls_error(error), ManageError::general(text));
        }
        assert_eq!(
            sip_tls_error(SipTlsServiceError::Service(ServiceError::Internal)),
            ManageError::general(SERVICE_UNAVAILABLE)
        );
    }

    #[test]
    fn dates_become_unix_seconds() {
        assert_eq!(unix("2026-12-05T10:00:00Z"), 1_796_464_800);
        assert_eq!(unix("non una data"), 0);
    }
}
