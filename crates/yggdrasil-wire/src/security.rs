//! Sicurezza: le zone implicite, le regole del rilevamento e le reti
//! interne aperte ai webhook, come le mandano la v1, il pannello e la TUI.

use serde::{Deserialize, Serialize};

/// Una zona implicita, in sola lettura, con il motivo.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ImplicitRow {
    pub network: String,
    pub reason: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct RuleSettings {
    pub enabled: bool,
    /// Eventi (o account distinti, per `sip_scan`) che fanno scattare il blocco.
    pub threshold: u32,
    /// Finestra di conteggio, in minuti.
    pub window_min: u32,
}

impl Default for RuleSettings {
    /// Come le regole nuove della piattaforma: attiva, 10 eventi in 10 minuti.
    fn default() -> Self {
        Self {
            enabled: true,
            threshold: 10,
            window_min: 10,
        }
    }
}

/// Una rete interna aperta ai webhook (Fase 4, pezzo 9), come la vedono
/// API, pannello e TUI.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct WebhookNetworkRow {
    pub network: String,
    /// `None`: tutti i tenant.
    pub tenants: Option<Vec<String>>,
}
