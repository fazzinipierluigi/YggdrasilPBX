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

/// Controllo non riuscito.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CheckError {
    /// Coppia sorgente illeggibile o non valida (messaggio di §8.2).
    #[error("{0}")]
    Pair(PairError),
    /// Coppia installata ma non applicata (installazione dei file o
    /// ricarica di Asterisk fallita): il controllo successivo riprova.
    #[error("{0}")]
    Apply(String),
    /// Stato non letto o non salvato (MongoDB); dettagli solo nel log.
    #[error("Stato del SIP cifrato non letto o non salvato (MongoDB)")]
    Db,
}

/// Ricarica di Asterisk fallita dopo l'installazione di una coppia nuova.
pub const APPLY_FAILED: &str = "Ricarica di Asterisk non riuscita: il certificato nuovo è installato ma Asterisk usa ancora il precedente";

fn db_error(error: impl std::fmt::Display) -> CheckError {
    tracing::error!("SIP cifrato: stato non letto o non salvato: {error}");
    CheckError::Db
}

fn lock<T>(mutex: &std::sync::Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

/// Controlla ora le sorgenti, come il controllo periodico. L'errore porta
/// il messaggio per l'amministratore.
pub async fn check_now(state: &AppState) -> Result<CheckOutcome, PairError> {
    let _guard = state.sip_tls.check_lock.lock().await;
    check_locked(state, Actor::System, false)
        .await
        .map_err(|error| match error {
            CheckError::Pair(error) => error,
            other => PairError(other.to_string()),
        })
}

/// Il controllo, con `check_lock` già preso da chi chiama. `force` salta il
/// confronto con l'ultimo `mtime` e dimensione letti. Una ricarica di
/// Asterisk fallita in un controllo precedente si riprova sempre.
pub(crate) async fn check_locked(
    state: &AppState,
    actor: Actor<'_>,
    force: bool,
) -> Result<CheckOutcome, CheckError> {
    let Some(source) = state.sip_tls.source.clone() else {
        return Ok(CheckOutcome::Unchanged);
    };
    let now = DateTime::now();
    *lock(&state.sip_tls.last_check) = Some(now);
    let pending = lock(&state.sip_tls.apply_pending).clone();
    let current = stamp(&source);
    if !force
        && pending.is_none()
        && current.is_some()
        && *lock(&state.sip_tls.last_seen) == current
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
            record_failure(state, now, &error.0).await?;
            return Err(CheckError::Pair(error));
        }
    };

    let mut config = load_sip_tls(&control).await.map_err(db_error)?;
    let same = config
        .active
        .as_ref()
        .is_some_and(|active| active.fingerprint == info.fingerprint);
    let installed = same && is_installed(&state.asterisk_config_dir, &info.short);
    if installed && pending.is_none() {
        if config.last_error.take().is_some() {
            save_sip_tls(&control, &config).await.map_err(db_error)?;
        }
        *lock(&state.sip_tls.last_seen) = current;
        return Ok(CheckOutcome::Unchanged);
    }

    // Coppia nuova (o file mancanti): installazione e `active`.
    let mut subject = format!("{} scade il {}", info.short, display_date(info.not_after));
    let mut previous = None;
    if !installed {
        if let Err(error) = install(&state.asterisk_config_dir, &pair, &info) {
            tracing::error!(
                "SIP cifrato: installazione in {} non riuscita: {error}",
                tls_dir(&state.asterisk_config_dir).display()
            );
            let message = "Installazione del certificato non riuscita".to_string();
            record_failure(state, now, &message).await?;
            return Err(CheckError::Apply(message));
        }
        previous = config
            .active
            .as_ref()
            .map(|active| active.short.clone())
            .filter(|short| *short != info.short);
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
    } else if let Some(pending) = &pending {
        // Ricarica rimasta da fare per la stessa coppia: l'audit è quello
        // dell'installazione.
        subject.clone_from(pending);
    }

    // Asterisk prende la coppia con la rigenerazione (nomi dei file con
    // l'impronta, `pjsip.conf` riscritto) e la ricarica.
    if config.enabled && crate::services::regenerate_and_reload(state).await.is_err() {
        tracing::error!("SIP cifrato: {APPLY_FAILED} ({})", info.short);
        *lock(&state.sip_tls.apply_pending) = Some(subject);
        record_failure(state, now, APPLY_FAILED).await?;
        return Err(CheckError::Apply(APPLY_FAILED.to_string()));
    }
    *lock(&state.sip_tls.apply_pending) = None;
    if pending.is_some() {
        let mut config = load_sip_tls(&control).await.map_err(db_error)?;
        if config.last_error.take().is_some() {
            save_sip_tls(&control, &config).await.map_err(db_error)?;
        }
    }
    if let Err(error) = prune(&state.asterisk_config_dir, &info.short, previous.as_deref()) {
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
    *lock(&state.sip_tls.last_seen) = current;
    Ok(CheckOutcome::Installed(info.short))
}

/// Tentativo fallito: `last_error` e log; nulla cambia per Asterisk.
pub(crate) async fn record_failure(
    state: &AppState,
    now: DateTime,
    message: &str,
) -> Result<(), CheckError> {
    tracing::warn!("SIP cifrato: {message}");
    let control = state.mongo.control();
    let mut config: SipTlsConfig = load_sip_tls(&control).await.map_err(db_error)?;
    config.last_error = Some(SipTlsError {
        at: now,
        message: message.to_string(),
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
