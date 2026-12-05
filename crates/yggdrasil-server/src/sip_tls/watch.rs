//! Controllo delle sorgenti: all'avvio, ogni 10 minuti, all'accensione e con
//! «Ricarica ora» (spec §8.3).
//!
//! Un controllo confronta `mtime` e dimensione dei due file sorgente con
//! l'ultimo letto; se cambiano (o il controllo è forzato) legge e valida la
//! coppia. Una coppia valida diversa da quella installata (o con i file
//! installati mancanti, come dopo un ripristino su un'altra macchina) si
//! installa, aggiorna `active`, rigenera la configurazione di Asterisk e la
//! ricarica se il TLS è acceso (prova del Task 1: file con l'impronta nel
//! nome e ricarica, nessun riavvio), ricarica il listener HTTPS di
//! `direct_tls` con la fonte `Panel` e scrive l'audit `sip_tls.cert_changed`.
//! Una coppia non valida va in `last_error` e nel log; per Asterisk non
//! cambia nulla.

use mongodb::bson::DateTime;
use tokio_util::sync::CancellationToken;
use yggdrasil_telephony::sip_tls::{
    ActiveCert, SipTlsConfig, SipTlsError, cert_file_names, load_sip_tls, save_sip_tls,
};

use super::install::{install, is_installed, prune, tls_dir};
use super::pair::{PairError, cert_source, display_date, read_pair, validate};
use super::{SourcePaths, SourceStamp};
use crate::services::platform_audit;
use crate::services::security::PlatformCtx;
use crate::tenant::AppState;

/// Utente dell'audit per i cambiamenti automatici.
pub const SYSTEM_ACTOR: &str = "sistema";

/// Esito di un controllo.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CheckOutcome {
    /// Sorgenti invariate o nessuna fonte: niente da fare.
    Unchanged,
    /// Coppia nuova installata; porta l'impronta corta.
    Installed(String),
}

/// Chi ha chiesto il controllo, per l'audit.
#[derive(Debug, Clone, Copy)]
pub enum Actor<'a> {
    /// Avvio o controllo periodico.
    System,
    /// Amministratore di piattaforma (accensione, «Ricarica ora»).
    Admin(&'a PlatformCtx),
}

fn source_paths(source: &SourcePaths) -> (&std::path::Path, &std::path::Path) {
    match source {
        SourcePaths::Panel { cert, key } | SourcePaths::Dedicated { cert, key } => (cert, key),
    }
}

/// `mtime` e dimensione dei due file sorgente; `None` se uno non si legge.
fn stamp(source: &SourcePaths) -> Option<SourceStamp> {
    let (cert, key) = source_paths(source);
    let one = |path: &std::path::Path| {
        let meta = std::fs::metadata(path).ok()?;
        Some((meta.modified().ok()?, meta.len()))
    };
    Some(SourceStamp {
        cert: one(cert)?,
        key: one(key)?,
    })
}

fn db_error(error: impl std::fmt::Display) -> PairError {
    tracing::error!("SIP cifrato: stato non letto o non salvato: {error}");
    PairError("Stato del SIP cifrato non letto o non salvato (MongoDB)".to_string())
}

/// Controlla ora le sorgenti, come il controllo periodico.
pub async fn check_now(state: &AppState) -> Result<CheckOutcome, PairError> {
    let _guard = state.sip_tls.check_lock.lock().await;
    check_locked(state, Actor::System, false).await
}

/// Il controllo, con `check_lock` già preso da chi chiama. `force` salta il
/// confronto con l'ultimo `mtime` e dimensione letti.
pub(crate) async fn check_locked(
    state: &AppState,
    actor: Actor<'_>,
    force: bool,
) -> Result<CheckOutcome, PairError> {
    let Some(source) = state.sip_tls.source.clone() else {
        return Ok(CheckOutcome::Unchanged);
    };
    let now = DateTime::now();
    *state
        .sip_tls
        .last_check
        .lock()
        .unwrap_or_else(|e| e.into_inner()) = Some(now);
    let current = stamp(&source);
    if !force
        && current.is_some()
        && *state
            .sip_tls
            .last_seen
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            == current
    {
        return Ok(CheckOutcome::Unchanged);
    }

    let control = state.mongo.control();
    let (cert_path, key_path) = source_paths(&source);
    let checked = read_pair(cert_path, key_path).and_then(|pair| {
        let info = validate(&pair, now)?;
        Ok((pair, info))
    });
    let (pair, info) = match checked {
        Ok(found) => found,
        Err(error) => {
            record_failure(state, now, &error).await?;
            return Err(error);
        }
    };

    let mut config = load_sip_tls(&control).await.map_err(db_error)?;
    let same = config
        .active
        .as_ref()
        .is_some_and(|active| active.fingerprint == info.fingerprint);
    if same && is_installed(&state.asterisk_config_dir, &info.short) {
        if config.last_error.take().is_some() {
            save_sip_tls(&control, &config).await.map_err(db_error)?;
        }
        *state
            .sip_tls
            .last_seen
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = current;
        return Ok(CheckOutcome::Unchanged);
    }

    if let Err(error) = install(&state.asterisk_config_dir, &pair, &info) {
        tracing::error!(
            "SIP cifrato: installazione in {} non riuscita: {error}",
            tls_dir(&state.asterisk_config_dir).display()
        );
        let error = PairError("Installazione del certificato non riuscita".to_string());
        record_failure(state, now, &error).await?;
        return Err(error);
    }
    let previous = config
        .active
        .as_ref()
        .map(|active| active.short.clone())
        .filter(|short| *short != info.short);
    let subject = format!("{} scade il {}", info.short, display_date(info.not_after));
    config.active = Some(ActiveCert {
        fingerprint: info.fingerprint.clone(),
        short: info.short.clone(),
        source: cert_source(&source),
        subject: info.subject.clone(),
        issuer: info.issuer.clone(),
        sans: info.sans.clone(),
        not_before: info.not_before,
        not_after: info.not_after,
        installed_at: now,
    });
    config.last_error = None;
    save_sip_tls(&control, &config).await.map_err(db_error)?;
    tracing::info!("SIP cifrato: certificato {subject} installato");

    // Asterisk prende la coppia nuova con la rigenerazione (nomi dei file
    // con l'impronta, `pjsip.conf` riscritto) e la ricarica.
    let applied = if config.enabled {
        crate::services::regenerate_and_reload(state).await.is_ok()
    } else {
        true
    };
    if applied
        && let Err(error) = prune(&state.asterisk_config_dir, &info.short, previous.as_deref())
    {
        tracing::warn!("SIP cifrato: pulizia delle coppie vecchie non riuscita: {error}");
    }

    // Il pannello in `direct_tls` usa la stessa coppia.
    if matches!(source, SourcePaths::Panel { .. })
        && let Some(https) = state.sip_tls.https()
    {
        let (cert, key) = cert_file_names(&info.short);
        let dir = tls_dir(&state.asterisk_config_dir);
        if let Err(error) = https
            .reload_from_pem_file(dir.join(cert), dir.join(key))
            .await
        {
            tracing::warn!("SIP cifrato: certificato del pannello non ricaricato: {error}");
        }
    }

    let (user, ip) = match actor {
        Actor::System => (SYSTEM_ACTOR.to_string(), None),
        Actor::Admin(ctx) => (ctx.admin.0.clone(), ctx.ip),
    };
    if let Err(error) = platform_audit::record(
        &control,
        &user,
        platform_audit::SIP_TLS_CERT_CHANGED,
        &subject,
        ip,
    )
    .await
    {
        tracing::warn!("SIP cifrato: audit del cambio di certificato non scritto: {error:?}");
    }
    *state
        .sip_tls
        .last_seen
        .lock()
        .unwrap_or_else(|e| e.into_inner()) = current;
    Ok(CheckOutcome::Installed(info.short))
}

/// Coppia rifiutata: `last_error` e log; nulla cambia per Asterisk.
async fn record_failure(
    state: &AppState,
    now: DateTime,
    error: &PairError,
) -> Result<(), PairError> {
    tracing::warn!("SIP cifrato: coppia sorgente rifiutata: {error}");
    let control = state.mongo.control();
    let mut config: SipTlsConfig = load_sip_tls(&control).await.map_err(db_error)?;
    config.last_error = Some(SipTlsError {
        at: now,
        message: error.0.clone(),
    });
    save_sip_tls(&control, &config).await.map_err(db_error)
}

/// Controllo all'avvio e poi a ogni `SipTlsShared::interval`, finché
/// `shutdown` non è cancellato. Senza fonte il task finisce subito.
pub fn spawn(state: AppState, shutdown: CancellationToken) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        if state.sip_tls.source.is_none() {
            return;
        }
        let interval = state.sip_tls.interval;
        loop {
            // L'errore è già nel log e in `last_error`.
            let _ = check_now(&state).await;
            tokio::select! {
                _ = shutdown.cancelled() => return,
                _ = tokio::time::sleep(interval) => {}
            }
        }
    })
}
