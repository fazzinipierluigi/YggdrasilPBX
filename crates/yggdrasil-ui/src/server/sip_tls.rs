//! Tipi della pagina di piattaforma «SIP cifrato» (`/platform/admin/sip-tls`,
//! Fase 3, pezzo 4): stato, certificato attivo e tenant che usano il TLS.
//! Li usano anche la TUI e il suo canale.
//!
//! Il backend (`yggdrasil_server::ui_sip_tls`) chiama il servizio
//! `services::sip_tls`, lo stesso della REST di piattaforma. Mai la chiave
//! né il PEM: solo i dati pubblici del certificato. Date in secondi Unix.

use serde::{Deserialize, Serialize};

/// Certificato installato per Asterisk.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SipTlsCertView {
    /// Prime 16 cifre dell'impronta SHA-256.
    pub short: String,
    /// `panel` o `dedicated` (`crate::security::SOURCES`).
    pub source: String,
    pub subject: String,
    pub issuer: String,
    pub sans: Vec<String>,
    pub not_before_unix: i64,
    pub not_after_unix: i64,
    pub installed_unix: i64,
    /// Giorni interi alla scadenza (negativi se scaduto).
    pub days_left: i64,
}

/// Ultimo tentativo fallito, senza contenuto dei file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SipTlsErrorView {
    pub at_unix: i64,
    pub message: String,
}

/// Tenant che usa il SIP cifrato, con i conteggi.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SipTlsUseRow {
    pub tenant: String,
    pub extensions: u32,
    pub phones: u32,
    pub trunks: u32,
}

/// La pagina di piattaforma «SIP cifrato».
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct SipTlsView {
    pub enabled: bool,
    /// Fonte del certificato (`panel` o `dedicated`); `None`: nessuna
    /// configurata, il TLS non si accende.
    pub source: Option<String>,
    pub active: Option<SipTlsCertView>,
    pub last_error: Option<SipTlsErrorView>,
    pub next_check_unix: Option<i64>,
    /// C'è un archivio delle CA di sistema (serve ai trunk TLS).
    pub ca_bundle: bool,
    /// Tenant che usano il TLS: spegnere è rifiutato finché ce ne sono.
    pub references: Vec<SipTlsUseRow>,
    /// Spegnimento salvato con il riavvio di Asterisk da rifare.
    pub restart_pending: bool,
}
