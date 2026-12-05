//! SIP cifrato della piattaforma (spec §8.4 e §14.2): stato, accensione e
//! spegnimento, «Ricarica ora». Usato dalla REST di piattaforma, dal
//! pannello e dalla TUI con gli stessi esiti.
//!
//! Accensione: controllo forzato della coppia (422 senza fonte o con una
//! coppia non valida), `enabled = true`, rigenerazione e ricarica (prova del
//! Task 1: aggiungere `[transport-tls]` con una ricarica funziona).
//! Spegnimento: 409 se un tenant usa il TLS, con i conteggi per tenant;
//! altrimenti serve `restart: true` (409 senza), perché togliere la sezione
//! con una ricarica lascia 5061 aperta con il certificato vecchio: si
//! rigenera senza la sezione e si riavvia Asterisk.

use std::time::Duration;

use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use mongodb::bson::DateTime;
use serde::Serialize;
use yggdrasil_asterisk_supervisor::{AsteriskDesired, AsteriskState};
use yggdrasil_telephony::sip_tls::{
    ActiveCert, CertSource, TenantTlsUse, find_ca_bundle, load_sip_tls, save_sip_tls,
    tls_references,
};

use super::ServiceError;
use super::platform_audit;
use super::security::PlatformCtx;
use crate::sip_tls::pair::{PairError, cert_source};
use crate::sip_tls::watch::{Actor, CheckOutcome, check_locked};
use crate::tenant::AppState;

/// Senza fonte il TLS non si accende.
pub const NO_SOURCE: &str =
    "Nessun certificato per il SIP cifrato: configura [sip_tls] in config.toml o usa direct_tls";
/// Spegnimento senza `restart: true`.
pub const RESTART_REQUIRED: &str = "Serve il riavvio di Asterisk: le chiamate in corso cadono";
/// Spegnimento rifiutato perché un tenant usa il TLS.
pub const IN_USE: &str = "Il SIP cifrato è in uso: togli la cifratura e il trasporto TLS da interni, telefoni e trunk dei tenant elencati";
/// Attesa massima dell'arresto di Asterisk nel riavvio dello spegnimento.
const STOP_TIMEOUT: Duration = Duration::from_secs(30);

/// Certificato installato, con le date in RFC 3339.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ActiveCertView {
    pub fingerprint: String,
    pub short: String,
    pub source: CertSource,
    pub subject: String,
    pub issuer: String,
    pub sans: Vec<String>,
    pub not_before: String,
    pub not_after: String,
    pub installed_at: String,
    /// Giorni interi alla scadenza (negativi se scaduto).
    pub days_left: i64,
}

/// Ultimo tentativo fallito, senza contenuto dei file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LastErrorView {
    pub at: String,
    pub message: String,
}

/// Vista di `GET /platform/sip-tls` (spec §14.2). Mai la chiave né il PEM.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SipTlsStatus {
    pub enabled: bool,
    pub source: Option<CertSource>,
    pub active: Option<ActiveCertView>,
    pub last_error: Option<LastErrorView>,
    pub next_check: Option<String>,
    /// C'è un archivio delle CA di sistema (serve ai trunk TLS).
    pub ca_bundle: bool,
    /// Tenant attivi o sospesi che usano il TLS.
    pub references: Vec<TenantTlsUse>,
    pub updated_at: Option<String>,
    pub updated_by: Option<String>,
}

/// Esito non riuscito di un'operazione sul SIP cifrato.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SipTlsServiceError {
    /// Nessuna fonte del certificato (422).
    NoSource,
    /// Coppia non valida, con il messaggio di §8.2 (422).
    Pair(PairError),
    /// Spegnimento con tenant che usano il TLS (409, con i conteggi).
    InUse(Vec<TenantTlsUse>),
    /// Spegnimento senza `restart: true` (409).
    RestartRequired,
    /// Errore del servizio (MongoDB, rigenerazione).
    Service(ServiceError),
}

impl SipTlsServiceError {
    pub fn status(&self) -> StatusCode {
        match self {
            SipTlsServiceError::NoSource | SipTlsServiceError::Pair(_) => {
                StatusCode::UNPROCESSABLE_ENTITY
            }
            SipTlsServiceError::InUse(_) | SipTlsServiceError::RestartRequired => {
                StatusCode::CONFLICT
            }
            SipTlsServiceError::Service(error) => error.status(),
        }
    }

    /// Messaggio per l'amministratore (italiano, senza segreti).
    pub fn message(&self) -> String {
        match self {
            SipTlsServiceError::NoSource => NO_SOURCE.to_string(),
            SipTlsServiceError::Pair(error) => error.0.clone(),
            SipTlsServiceError::InUse(_) => IN_USE.to_string(),
            SipTlsServiceError::RestartRequired => RESTART_REQUIRED.to_string(),
            SipTlsServiceError::Service(_) => "Errore interno".to_string(),
        }
    }
}

impl From<ServiceError> for SipTlsServiceError {
    fn from(error: ServiceError) -> Self {
        SipTlsServiceError::Service(error)
    }
}

/// 422 e 409 con il messaggio; il 409 dei riferimenti porta
/// `{"message", "references": [{tenant, extensions, phones, trunks}]}`.
impl IntoResponse for SipTlsServiceError {
    fn into_response(self) -> Response {
        let status = self.status();
        match self {
            SipTlsServiceError::Service(error) => error.into_response(),
            SipTlsServiceError::InUse(references) => (
                status,
                axum::Json(serde_json::json!({
                    "message": IN_USE,
                    "references": references,
                })),
            )
                .into_response(),
            other => (status, other.message()).into_response(),
        }
    }
}

fn rfc3339(at: DateTime) -> String {
    jiff::Timestamp::from_millisecond(at.timestamp_millis())
        .map(|ts| ts.to_string())
        .unwrap_or_default()
}

fn active_view(active: &ActiveCert, now: DateTime) -> ActiveCertView {
    let left_ms = active
        .not_after
        .timestamp_millis()
        .saturating_sub(now.timestamp_millis());
    ActiveCertView {
        fingerprint: active.fingerprint.clone(),
        short: active.short.clone(),
        source: active.source,
        subject: active.subject.clone(),
        issuer: active.issuer.clone(),
        sans: active.sans.clone(),
        not_before: rfc3339(active.not_before),
        not_after: rfc3339(active.not_after),
        installed_at: rfc3339(active.installed_at),
        days_left: left_ms.div_euclid(86_400_000),
    }
}

/// Stato attuale (spec §14.2).
pub async fn status(state: &AppState) -> Result<SipTlsStatus, ServiceError> {
    let control = state.mongo.control();
    let config = load_sip_tls(&control)
        .await
        .map_err(ServiceError::internal)?;
    let references = tls_references(control.client())
        .await
        .map_err(ServiceError::internal)?;
    let now = DateTime::now();
    Ok(SipTlsStatus {
        enabled: config.enabled,
        source: state.sip_tls.source.as_ref().map(cert_source),
        active: config.active.as_ref().map(|a| active_view(a, now)),
        last_error: config.last_error.as_ref().map(|e| LastErrorView {
            at: rfc3339(e.at),
            message: e.message.clone(),
        }),
        next_check: state.sip_tls.next_check().map(rfc3339),
        ca_bundle: find_ca_bundle(std::path::Path::new("/")).is_some(),
        references,
        updated_at: config.updated_at.map(rfc3339),
        updated_by: config.updated_by.clone(),
    })
}

async fn audit(
    state: &AppState,
    ctx: &PlatformCtx,
    action: &str,
    subject: &str,
) -> Result<(), ServiceError> {
    platform_audit::record(
        &state.mongo.control(),
        &ctx.admin.0,
        action,
        subject,
        ctx.ip,
    )
    .await
}

/// Accende o spegne il SIP cifrato. Già nello stato chiesto: nessun
/// cambiamento, lo stato.
pub async fn set_enabled(
    state: &AppState,
    ctx: &PlatformCtx,
    enabled: bool,
    restart: bool,
) -> Result<SipTlsStatus, SipTlsServiceError> {
    let _guard = state.sip_tls.check_lock.lock().await;
    let control = state.mongo.control();
    if enabled {
        if state.sip_tls.source.is_none() {
            return Err(SipTlsServiceError::NoSource);
        }
        check_locked(state, Actor::Admin(ctx), true)
            .await
            .map_err(SipTlsServiceError::Pair)?;
        let mut config = load_sip_tls(&control)
            .await
            .map_err(ServiceError::internal)?;
        if config.enabled {
            drop(_guard);
            return Ok(status(state).await?);
        }
        let Some(short) = config.active.as_ref().map(|a| a.short.clone()) else {
            return Err(ServiceError::internal("SIP cifrato: nessuna coppia installata").into());
        };
        config.enabled = true;
        config.updated_at = Some(DateTime::now());
        config.updated_by = Some(ctx.admin.0.clone());
        save_sip_tls(&control, &config)
            .await
            .map_err(ServiceError::internal)?;
        super::regenerate_and_reload(state).await?;
        audit(state, ctx, platform_audit::SIP_TLS_ENABLE, &short).await?;
    } else {
        let mut config = load_sip_tls(&control)
            .await
            .map_err(ServiceError::internal)?;
        if !config.enabled {
            drop(_guard);
            return Ok(status(state).await?);
        }
        let references = tls_references(control.client())
            .await
            .map_err(ServiceError::internal)?;
        if !references.is_empty() {
            return Err(SipTlsServiceError::InUse(references));
        }
        if !restart {
            return Err(SipTlsServiceError::RestartRequired);
        }
        config.enabled = false;
        config.updated_at = Some(DateTime::now());
        config.updated_by = Some(ctx.admin.0.clone());
        save_sip_tls(&control, &config)
            .await
            .map_err(ServiceError::internal)?;
        // La cartella `tls/` resta; `pjsip.conf` perde `[transport-tls]`.
        if let Err(error) = yggdrasil_telephony::config_gen::generate_config(
            &state.mongo,
            &state.asterisk_config_dir,
            &state.asterisk_data_dir,
        )
        .await
        {
            tracing::error!("errore rigenerazione configurazione telefonia: {error}");
            return Err(ServiceError::Internal.into());
        }
        restart_asterisk(state).await;
        audit(
            state,
            ctx,
            platform_audit::SIP_TLS_DISABLE,
            "riavvio di Asterisk",
        )
        .await?;
    }
    drop(_guard);
    Ok(status(state).await?)
}

/// «Ricarica ora»: controllo forzato della coppia; una coppia nuova si
/// installa e si applica come nel controllo periodico. Audit
/// `sip_tls.reload`.
pub async fn reload(
    state: &AppState,
    ctx: &PlatformCtx,
) -> Result<SipTlsStatus, SipTlsServiceError> {
    if state.sip_tls.source.is_none() {
        return Err(SipTlsServiceError::NoSource);
    }
    let outcome = {
        let _guard = state.sip_tls.check_lock.lock().await;
        check_locked(state, Actor::Admin(ctx), true)
            .await
            .map_err(SipTlsServiceError::Pair)?
    };
    let subject = match outcome {
        CheckOutcome::Installed(short) => format!("{short} installato"),
        CheckOutcome::Unchanged => {
            let config = load_sip_tls(&state.mongo.control())
                .await
                .map_err(ServiceError::internal)?;
            match config.active {
                Some(active) => format!("{} invariato", active.short),
                None => "invariato".to_string(),
            }
        }
    };
    audit(state, ctx, platform_audit::SIP_TLS_RELOAD, &subject).await?;
    Ok(status(state).await?)
}

/// Riavvio di Asterisk dello spegnimento: arresto, attesa dello stato
/// «fermato» e nuovo avvio. Un processo non vivo (fermo per scelta
/// dell'operatore, in riavvio, in installazione) parte già con la
/// configurazione nuova. Senza supervisore (modalità setup, test) non fa
/// nulla.
async fn restart_asterisk(state: &AppState) {
    if *state.asterisk_control.borrow() == AsteriskDesired::Stopped {
        return;
    }
    if state.asterisk_control.receiver_count() == 0 {
        tracing::warn!("SIP cifrato spento: nessun supervisore di Asterisk da riavviare");
        return;
    }
    let live = matches!(
        state.asterisk_status.borrow().state,
        AsteriskState::Running | AsteriskState::Starting
    );
    if !live {
        return;
    }
    tracing::warn!("SIP cifrato spento: riavvio di Asterisk, le chiamate in corso cadono");
    state
        .asterisk_control
        .send_replace(AsteriskDesired::Stopped);
    let mut status = state.asterisk_status.clone();
    let stopped = tokio::time::timeout(
        STOP_TIMEOUT,
        status.wait_for(|s| s.state == AsteriskState::StoppedByOperator),
    )
    .await;
    if !matches!(stopped, Ok(Ok(_))) {
        tracing::warn!("SIP cifrato spento: arresto di Asterisk non confermato, riavvio comunque");
    }
    state
        .asterisk_control
        .send_replace(AsteriskDesired::Running);
}
