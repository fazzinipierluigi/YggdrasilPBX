//! Conteggi dei riquadri della dashboard del tenant e della piattaforma.
//!
//! Un riquadro del tenant c'è solo se l'utente può aprire la pagina a cui
//! porta (`Elenco` sul modulo): `None` è "non mostrare". Una parte che non
//! risponde (MongoDB, ARI) è [`Counted::Unavailable`], non un errore della
//! dashboard.

use super::manage::ManageError;
use leptos::prelude::*;
use serde::{Deserialize, Serialize};

/// Conteggio letto, oppure non disponibile (il servizio non ha risposto).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Counted<T> {
    Unavailable,
    Known(T),
}

/// Interni e quanti sono registrati (`None`: Asterisk non risponde).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExtensionCounts {
    pub total: u32,
    pub registered: Option<u32>,
}

/// Trunk del tenant e quanti trunk per IP aspettano o sono stati rifiutati.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrunkCounts {
    pub total: u32,
    pub pending: u32,
    pub rejected: u32,
}

/// Rotte per verso.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct RouteCounts {
    pub outbound: u32,
    pub inbound: u32,
}

/// Risposta di [`tenant_dashboard_counts`]: un campo per riquadro, `None`
/// senza `Elenco` sul modulo.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct TenantCounts {
    pub extensions: Option<Counted<ExtensionCounts>>,
    pub queues: Option<Counted<u32>>,
    pub trunks: Option<Counted<TrunkCounts>>,
    pub routes: Option<Counted<RouteCounts>>,
    /// Canali attivi del tenant.
    pub calls: Option<Counted<u32>>,
}

/// Trunk per IP di tutta la piattaforma per stato.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlatformTrunkCounts {
    pub pending: u32,
    pub approved: u32,
    pub rejected: u32,
}

/// Risposta di [`platform_dashboard_counts`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlatformCounts {
    pub ip_trunks: Counted<PlatformTrunkCounts>,
    /// Canali attivi di tutti i tenant.
    pub calls: Counted<u32>,
}

/// Conteggi della dashboard del tenant. Accesso dichiarato:
/// `Stato: Lettura` (come la dashboard); ogni riquadro richiede anche
/// `Elenco` sul suo modulo.
#[server(prefix = "/api", endpoint = "tenant_dashboard_counts")]
pub async fn tenant_dashboard_counts(tenant: String) -> Result<TenantCounts, ManageError> {
    (super::manage::manage_backend()?.tenant_dashboard_counts)(tenant).await
}

/// Conteggi della dashboard della piattaforma. Accesso dichiarato: sessione
/// di piattaforma.
#[server(prefix = "/api", endpoint = "platform_dashboard_counts")]
pub async fn platform_dashboard_counts() -> Result<PlatformCounts, ManageError> {
    (super::manage::manage_backend()?.platform_dashboard_counts)().await
}
