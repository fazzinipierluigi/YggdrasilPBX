//! SIP su TLS e SRTP (Fase 3, pezzo 4): fonte del certificato, validazione
//! della coppia, installazione per Asterisk e controllo periodico; le rotte
//! di piattaforma stanno nella v1 (`api_v1::platform_sip_tls`). Questo modulo
//! tiene lo stato condiviso e risolve la fonte.

pub mod install;
pub mod pair;
pub mod source;
pub mod watch;

use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use axum_server::tls_rustls::RustlsConfig;

pub use source::{SourcePaths, SourceStamp, resolve_source};

/// Intervallo fra due controlli delle sorgenti (spec §8.3).
pub const CHECK_INTERVAL: Duration = Duration::from_secs(600);

/// Attesa massima dell'arresto di Asterisk nel riavvio dello spegnimento.
pub const RESTART_TIMEOUT: Duration = Duration::from_secs(30);

/// Parte mutabile di [`SipTlsShared`].
#[derive(Default)]
pub struct SipTlsState {
    /// Ultimo stato letto dei file sorgente (`mtime` e dimensione).
    pub last_seen: Option<SourceStamp>,
    /// Listener HTTPS di `direct_tls`, ricaricato con la stessa coppia.
    /// Lo imposta l'avvio del servizio, dopo la costruzione dello stato.
    pub https: Option<RustlsConfig>,
    /// Ora dell'ultimo controllo, per il prossimo mostrato dal pannello.
    pub last_check: Option<mongodb::bson::DateTime>,
    /// Coppia installata ma non ancora applicata ad Asterisk (ricarica
    /// fallita): il soggetto dell'audit `sip_tls.cert_changed` da scrivere
    /// quando la ricarica riesce. Il controllo successivo riprova.
    pub apply_pending: Option<String>,
}

/// Stato condiviso del SIP su TLS, dentro `AppState` (in un `Arc`).
pub struct SipTlsShared {
    /// Da dove viene la coppia; `None`: nessun certificato configurato.
    pub source: Option<SourcePaths>,
    /// Un solo controllo alla volta.
    pub check_lock: tokio::sync::Mutex<()>,
    /// Intervallo del controllo periodico (sostituibile nei test).
    pub interval: Duration,
    /// Stato mutabile, sotto un solo lucchetto ([`SipTlsShared::state`]).
    pub state: Mutex<SipTlsState>,
    /// Spegnimento salvato ma riavvio di Asterisk non confermato: un nuovo
    /// spegnimento con il riavvio confermato (`PATCH /api/v1/platform/sip-tls`
    /// `{"enabled": false, "confirm_restart": true}`, o il pannello) lo rifà.
    /// In memoria: un riavvio del servizio riavvia anche Asterisk.
    pub restart_pending: std::sync::atomic::AtomicBool,
    /// `Stopped` del riavvio chiesto da questo servizio e non ancora seguito
    /// da `Running` (per non confonderlo con un arresto dell'operatore).
    pub restart_stopped: std::sync::atomic::AtomicBool,
    /// Attesa massima dell'arresto di Asterisk nel riavvio dello
    /// spegnimento (sostituibile nei test).
    pub restart_timeout: Duration,
}

impl SipTlsShared {
    pub fn new(source: Option<SourcePaths>) -> Self {
        SipTlsShared {
            source,
            ..Default::default()
        }
    }

    /// Lo stato mutabile, anche dopo il panico di chi lo teneva.
    pub fn state(&self) -> MutexGuard<'_, SipTlsState> {
        crate::util::lock_unpoisoned(&self.state)
    }

    /// Listener HTTPS del pannello da ricaricare con la coppia, se c'è.
    pub fn https(&self) -> Option<RustlsConfig> {
        self.state().https.clone()
    }

    /// Collega il listener HTTPS di `direct_tls` (una volta, all'avvio).
    pub fn set_https(&self, config: RustlsConfig) {
        self.state().https = Some(config);
    }

    /// Prossimo controllo periodico; `None` senza fonte o prima del primo.
    pub fn next_check(&self) -> Option<mongodb::bson::DateTime> {
        self.source.as_ref()?;
        let last = self.state().last_check?;
        let interval = i64::try_from(self.interval.as_millis()).unwrap_or(i64::MAX);
        Some(mongodb::bson::DateTime::from_millis(
            last.timestamp_millis().saturating_add(interval),
        ))
    }
}

impl Default for SipTlsShared {
    fn default() -> Self {
        SipTlsShared {
            source: None,
            check_lock: tokio::sync::Mutex::new(()),
            interval: CHECK_INTERVAL,
            state: Mutex::new(SipTlsState::default()),
            restart_pending: std::sync::atomic::AtomicBool::new(false),
            restart_stopped: std::sync::atomic::AtomicBool::new(false),
            restart_timeout: RESTART_TIMEOUT,
        }
    }
}

// Mai i percorsi della chiave nei log più del necessario: solo lo stato.
impl std::fmt::Debug for SipTlsShared {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SipTlsShared")
            .field("source", &self.source)
            .field("interval", &self.interval)
            .field("https", &self.https().is_some())
            .finish()
    }
}
