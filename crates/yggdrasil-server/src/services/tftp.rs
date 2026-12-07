//! TFTP integrato della piattaforma (spec §12.1): stato e accensione.
//! Usato dalla REST di piattaforma, dal pannello e dalla TUI con gli stessi
//! esiti.

use std::sync::atomic::Ordering;

use mongodb::bson::DateTime;
use serde::{Serialize, Serializer};
use yggdrasil_telephony::TelephonyError;
use yggdrasil_telephony::provisioning::tftp::{TftpConfig, save_tftp, validate_tftp};

use super::security::PlatformCtx;
use super::{ServiceError, platform_audit};
use crate::tenant::AppState;
use crate::tftp::{ListenerStatus, MAX_TRANSFERS};

/// Configurazione, stato del listener e contatori.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TftpView {
    pub config: TftpConfig,
    pub listener: ListenerStatus,
    /// Trasferimenti in corso.
    pub transfers: u64,
    /// Datagrammi scartati perché da un IP non fidato.
    pub refused_untrusted: u64,
}

/// Stato del listener come lo vede la REST.
#[derive(Serialize)]
struct StatusJson<'a> {
    listening: bool,
    error: Option<&'a str>,
    #[serde(serialize_with = "date")]
    since: Option<DateTime>,
    transfers: u64,
    refused_untrusted: u64,
}

fn date<S: Serializer>(at: &Option<DateTime>, s: S) -> Result<S::Ok, S::Error> {
    match at.and_then(|at| at.try_to_rfc3339_string().ok()) {
        Some(text) => s.serialize_some(&text),
        None => s.serialize_none(),
    }
}

impl Serialize for TftpView {
    /// `{enabled, port, status: {listening, error, since, transfers,
    /// refused_untrusted}}`.
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        let mut out = serializer.serialize_struct("TftpView", 3)?;
        out.serialize_field("enabled", &self.config.enabled)?;
        out.serialize_field("port", &self.config.port)?;
        out.serialize_field(
            "status",
            &StatusJson {
                listening: self.listener.listening,
                error: self.listener.error.as_deref(),
                since: self.listener.since,
                transfers: self.transfers,
                refused_untrusted: self.refused_untrusted,
            },
        )?;
        out.end()
    }
}

/// Configurazione corrente e stato del listener.
pub async fn tftp_get(state: &AppState) -> Result<TftpView, ServiceError> {
    let shared = &state.tftp;
    Ok(TftpView {
        config: shared.config.borrow().clone(),
        listener: shared.status(),
        transfers: (MAX_TRANSFERS - shared.transfers.available_permits()) as u64,
        refused_untrusted: shared.refused_untrusted.load(Ordering::Relaxed),
    })
}

/// Soggetto dell'audit: mai token né URL.
fn audit_subject(config: &TftpConfig) -> String {
    if config.enabled {
        format!("acceso, porta {}", config.port)
    } else {
        "spento".to_string()
    }
}

/// Cambia accensione e porta (`port` assente: resta quella corrente): valida,
/// salva, avvisa il listener sul canale di configurazione e scrive l'audit.
/// `Invalid` con il campo `port` per una porta fuori regola.
pub async fn tftp_set(
    state: &AppState,
    ctx: &PlatformCtx,
    enabled: bool,
    port: Option<u16>,
) -> Result<TftpView, ServiceError> {
    let current = state.tftp.config.borrow().clone();
    let config = TftpConfig {
        enabled,
        port: port.unwrap_or(current.port),
        updated_at: Some(DateTime::now()),
        updated_by: Some(ctx.admin.0.clone()),
    };
    validate_tftp(&config).map_err(|error| ServiceError::Invalid {
        field: "port",
        message: match error {
            TelephonyError::InvalidValue(message) => message,
            other => other.to_string(),
        },
    })?;
    save_tftp(&state.mongo.control(), &config)
        .await
        .map_err(ServiceError::internal)?;
    state.tftp.config.send_replace(config.clone());
    if let Err(error) = platform_audit::record(
        &state.mongo.control(),
        &ctx.admin.0,
        platform_audit::TFTP_SETTINGS_SET,
        &audit_subject(&config),
        ctx.ip,
    )
    .await
    {
        tracing::warn!(
            "audit di piattaforma non scritto (TFTP, utente {}): {error:?}",
            ctx.admin.0
        );
    }
    tftp_get(state).await
}
