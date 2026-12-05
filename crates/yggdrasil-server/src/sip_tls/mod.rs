//! SIP su TLS e SRTP (Fase 3, pezzo 4): fonte del certificato, validazione
//! della coppia, installazione per Asterisk, controllo periodico e REST di
//! piattaforma. Questo modulo tiene lo stato condiviso e risolve la fonte.

pub mod install;
pub mod pair;
pub mod rest;
pub mod source;
pub mod watch;

use std::sync::Mutex;
use std::time::Duration;

use axum_server::tls_rustls::RustlsConfig;

pub use source::{SourcePaths, SourceStamp, resolve_source};

/// Intervallo fra due controlli delle sorgenti (spec §8.3).
pub const CHECK_INTERVAL: Duration = Duration::from_secs(600);

/// Stato condiviso del SIP su TLS, dentro `AppState` (in un `Arc`).
pub struct SipTlsShared {
    /// Da dove viene la coppia; `None`: nessun certificato configurato.
    pub source: Option<SourcePaths>,
    /// Un solo controllo alla volta.
    pub check_lock: tokio::sync::Mutex<()>,
    /// Intervallo del controllo periodico (sostituibile nei test).
    pub interval: Duration,
    /// Ultimo stato letto dei file sorgente (`mtime` e dimensione).
    pub last_seen: Mutex<Option<SourceStamp>>,
    /// Listener HTTPS di `direct_tls`, ricaricato con la stessa coppia.
    pub https: Option<RustlsConfig>,
}

impl SipTlsShared {
    pub fn new(source: Option<SourcePaths>) -> Self {
        SipTlsShared {
            source,
            ..Default::default()
        }
    }
}

impl Default for SipTlsShared {
    fn default() -> Self {
        SipTlsShared {
            source: None,
            check_lock: tokio::sync::Mutex::new(()),
            interval: CHECK_INTERVAL,
            last_seen: Mutex::new(None),
            https: None,
        }
    }
}

// Mai i percorsi della chiave nei log più del necessario: solo lo stato.
impl std::fmt::Debug for SipTlsShared {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SipTlsShared")
            .field("source", &self.source)
            .field("interval", &self.interval)
            .field("https", &self.https.is_some())
            .finish()
    }
}
