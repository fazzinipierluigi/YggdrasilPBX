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
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Hash)]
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

// ---------------------------------------------------- server function ----

use super::manage::ManageError;
use leptos::prelude::*;

/// Stato della pagina di piattaforma. Accesso dichiarato: sessione di
/// piattaforma.
#[server(prefix = "/api", endpoint = "platform_sip_tls")]
pub async fn platform_sip_tls() -> Result<SipTlsView, ManageError> {
    (super::manage::manage_backend()?.sip_tls.status)().await
}

/// Accende o spegne il SIP cifrato (`enabled`: `true` o `false`). Lo
/// spegnimento riavvia Asterisk: serve `restart=true`, che la pagina manda
/// dopo la conferma. Dopo l'esito la pagina si ricarica. Accesso
/// dichiarato: sessione di piattaforma.
#[server(prefix = "/api", endpoint = "platform_sip_tls_set")]
pub async fn platform_sip_tls_set(
    enabled: String,
    #[server(default)] restart: String,
) -> Result<(), ManageError> {
    (super::manage::manage_backend()?.sip_tls.set)(enabled, restart).await
}

/// «Ricarica ora»: controlla la coppia del certificato e la applica. Dopo
/// l'esito la pagina si ricarica. Accesso dichiarato: sessione di
/// piattaforma.
#[server(prefix = "/api", endpoint = "platform_sip_tls_reload")]
pub async fn platform_sip_tls_reload() -> Result<(), ManageError> {
    (super::manage::manage_backend()?.sip_tls.reload)().await
}

#[cfg(feature = "ssr")]
pub use backend::SipTlsBackend;

#[cfg(feature = "ssr")]
mod backend {
    use super::SipTlsView;
    use crate::server::manage::ManageFuture;

    /// Implementazione lato server delle server function della pagina «SIP
    /// cifrato», fornita da `yggdrasil-server` (`ui_sip_tls`) nel campo
    /// `sip_tls` di `ManageBackend`.
    #[derive(Debug, Clone, Copy)]
    pub struct SipTlsBackend {
        pub status: fn() -> ManageFuture<SipTlsView>,
        /// `enabled` e `restart` come testo del modulo.
        pub set: fn(String, String) -> ManageFuture<()>,
        pub reload: fn() -> ManageFuture<()>,
    }
}
