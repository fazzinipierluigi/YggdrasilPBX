//! Server function della pagina della piattaforma "Trunk IP"
//! (`/platform/admin/trunks`): richieste in attesa, approvati e rifiutati di
//! tutti i tenant; approvazione, rifiuto (con motivo facoltativo, che il
//! tenant legge nella pagina del trunk) e revoca.
//!
//! Le operazioni ricevono host e porta che la pagina ha mostrato: se il
//! tenant li ha cambiati nel frattempo l'operazione non si applica
//! ([`super::manage::TRUNK_MODIFIED`]).

use super::manage::ManageError;
use leptos::prelude::*;
use serde::{Deserialize, Serialize};

/// Massimo di caratteri del motivo di un rifiuto (lo stesso dello strato di
/// servizio).
pub const MAX_REASON_CHARS: usize = 500;

/// Stato di approvazione di un trunk per IP.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Hash)]
pub enum IpApproval {
    Pending,
    Approved,
    Rejected,
}

/// Trunk per IP di un tenant come lo vede la piattaforma.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Hash)]
pub struct PlatformTrunkRow {
    pub tenant: String,
    pub name: String,
    pub display_name: String,
    pub host: String,
    pub port: u16,
    pub approval: IpApproval,
    /// Motivo del rifiuto, se dato.
    pub reason: Option<String>,
    /// Creazione del trunk, in secondi Unix.
    pub created_unix: i64,
    /// Per un trunk non approvato: i trunk vivi (`tenant/nome`) che occupano
    /// già il suo host e ne bloccano l'approvazione. Solo per la piattaforma.
    pub holders: Vec<String>,
}

/// Tutti i trunk per IP della piattaforma, ordinati per tenant e nome.
/// Accesso dichiarato: sessione di piattaforma.
#[server(prefix = "/api", endpoint = "platform_ip_trunks")]
pub async fn platform_ip_trunks() -> Result<Vec<PlatformTrunkRow>, ManageError> {
    (super::manage::manage_backend()?.platform_ip_trunks)().await
}

/// Il trunk su cui agisce la piattaforma, con host e porta mostrati dalla
/// pagina (`port` è il testo del campo nascosto).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlatformTrunkTarget {
    pub tenant: String,
    pub name: String,
    pub host: String,
    pub port: String,
}

/// Approva il trunk e ricarica la pagina. Accesso dichiarato: sessione di
/// piattaforma.
#[server(prefix = "/api", endpoint = "platform_trunk_approve")]
pub async fn platform_trunk_approve(
    tenant: String,
    name: String,
    host: String,
    port: String,
) -> Result<(), ManageError> {
    (super::manage::manage_backend()?.platform_trunk_approve)(PlatformTrunkTarget {
        tenant,
        name,
        host,
        port,
    })
    .await
}

/// Rifiuta il trunk (motivo facoltativo, vuoto = nessuno) e ricarica la
/// pagina. Accesso dichiarato: sessione di piattaforma.
#[server(prefix = "/api", endpoint = "platform_trunk_reject")]
pub async fn platform_trunk_reject(
    tenant: String,
    name: String,
    host: String,
    port: String,
    reason: String,
) -> Result<(), ManageError> {
    (super::manage::manage_backend()?.platform_trunk_reject)(
        PlatformTrunkTarget {
            tenant,
            name,
            host,
            port,
        },
        reason,
    )
    .await
}

/// Revoca l'approvazione (il trunk torna rifiutato, con il motivo
/// facoltativo) e ricarica la pagina. Accesso dichiarato: sessione di
/// piattaforma.
#[server(prefix = "/api", endpoint = "platform_trunk_revoke")]
pub async fn platform_trunk_revoke(
    tenant: String,
    name: String,
    host: String,
    port: String,
    reason: String,
) -> Result<(), ManageError> {
    (super::manage::manage_backend()?.platform_trunk_revoke)(
        PlatformTrunkTarget {
            tenant,
            name,
            host,
            port,
        },
        reason,
    )
    .await
}
