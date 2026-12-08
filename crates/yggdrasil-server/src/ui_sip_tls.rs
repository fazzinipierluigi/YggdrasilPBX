//! Backend delle server function della pagina di piattaforma «SIP cifrato»
//! (`yggdrasil_ui::server::sip_tls`, Fase 3, pezzo 4): sessione di
//! piattaforma, poi lo stesso servizio della REST
//! ([`crate::services::sip_tls`]).
//!
//! Gli esiti diventano messaggi dell'elenco chiuso. Il motivo di una coppia
//! non valida non esce da qui (può nominare file e percorsi): sta in
//! `last_error` dello stato, che la pagina mostra. Mai la chiave né il PEM.

use crate::services::sip_tls::{self as service, ActiveCertView, SipTlsServiceError, SipTlsStatus};
use crate::ui_manage::{
    Entity, app_state, fail, redirect_to, rejected_field, require_platform, with_status,
};
use crate::ui_security::platform_ctx;
use yggdrasil_ui::security as texts;
use yggdrasil_ui::server::{
    ManageError, ManageFuture, SipTlsBackend, SipTlsCertView, SipTlsErrorView, SipTlsUseRow,
    SipTlsView,
};

pub const BACKEND: SipTlsBackend = SipTlsBackend {
    status,
    set,
    reload,
};

fn unix(rfc3339: &str) -> i64 {
    rfc3339
        .parse::<jiff::Timestamp>()
        .map(|at| at.as_second())
        .unwrap_or_default()
}

fn source_name(source: yggdrasil_telephony::sip_tls::CertSource) -> String {
    match source {
        yggdrasil_telephony::sip_tls::CertSource::Panel => "panel",
        yggdrasil_telephony::sip_tls::CertSource::Dedicated => "dedicated",
    }
    .to_string()
}

fn cert_view(active: ActiveCertView) -> SipTlsCertView {
    SipTlsCertView {
        short: active.short,
        source: source_name(active.source),
        subject: active.subject,
        issuer: active.issuer,
        sans: active.sans,
        not_before_unix: unix(&active.not_before),
        not_after_unix: unix(&active.not_after),
        installed_unix: unix(&active.installed_at),
        days_left: active.days_left,
    }
}

/// La vista della pagina dallo stato del servizio.
pub(crate) fn status_view(status: SipTlsStatus) -> SipTlsView {
    SipTlsView {
        enabled: status.enabled,
        source: status.source.map(source_name),
        active: status.active.map(cert_view),
        last_error: status.last_error.map(|error| SipTlsErrorView {
            at_unix: unix(&error.at),
            message: error.message,
        }),
        next_check_unix: status.next_check.as_deref().map(unix),
        ca_bundle: status.ca_bundle,
        references: status
            .references
            .into_iter()
            .map(|reference| SipTlsUseRow {
                tenant: reference.tenant,
                extensions: reference.extensions,
                phones: reference.phones,
                trunks: reference.trunks,
            })
            .collect(),
        restart_pending: status.restart_pending,
    }
}

/// Esito del servizio nei testi condivisi, con lo stato HTTP della REST
/// (409 per i riferimenti e il riavvio, 422, 500, 503).
pub(crate) fn sip_tls_fail(error: SipTlsServiceError) -> ManageError {
    let status = error.status();
    let message = match &error {
        SipTlsServiceError::NoSource => texts::NO_SOURCE,
        SipTlsServiceError::Pair(_) => texts::PAIR_INVALID,
        SipTlsServiceError::InUse(_) => texts::SIP_TLS_IN_USE,
        SipTlsServiceError::RestartRequired => texts::RESTART_REQUIRED,
        SipTlsServiceError::RestartUnconfirmed => texts::RESTART_UNCONFIRMED,
        SipTlsServiceError::Apply(message) => match message.as_str() {
            service::GENERATION_FAILED => texts::GENERATION_FAILED,
            crate::sip_tls::watch::APPLY_FAILED => texts::APPLY_FAILED,
            _ => texts::INSTALL_FAILED,
        },
        SipTlsServiceError::Service(error) => {
            return fail(error.clone(), Entity::Settings);
        }
    };
    tracing::info!("SIP cifrato: operazione rifiutata ({status})");
    with_status(status, ManageError::general(message))
}

fn status() -> ManageFuture<SipTlsView> {
    Box::pin(async move {
        require_platform().await?;
        let state = app_state()?;
        service::status(&state)
            .await
            .map(status_view)
            .map_err(|error| fail(error, Entity::Settings))
    })
}

fn set(enabled: String, restart: String) -> ManageFuture<()> {
    Box::pin(async move {
        let ctx = platform_ctx().await?;
        let state = app_state()?;
        let enabled = match enabled.as_str() {
            "true" => true,
            "false" => false,
            _ => return Err(rejected_field("enabled", texts::INVALID_CHOICE)),
        };
        service::set_enabled(&state, &ctx, enabled, restart == "true")
            .await
            .map_err(sip_tls_fail)?;
        redirect_to(&format!(
            "/platform/admin/sip-tls?esito={}",
            if enabled { "acceso" } else { "spento" }
        ));
        Ok(())
    })
}

fn reload() -> ManageFuture<()> {
    Box::pin(async move {
        let ctx = platform_ctx().await?;
        let state = app_state()?;
        service::reload(&state, &ctx).await.map_err(sip_tls_fail)?;
        redirect_to("/platform/admin/sip-tls?esito=ricaricato");
        Ok(())
    })
}
