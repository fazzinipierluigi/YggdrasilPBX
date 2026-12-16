//! SIP cifrato: chi lo usa, come lo mandano la v1, il pannello e la TUI.

use serde::{Deserialize, Serialize};

/// Uso del TLS di un tenant: conteggi per il rifiuto dello spegnimento.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct TenantTlsUse {
    pub tenant: String,
    pub extensions: u32,
    pub phones: u32,
    pub trunks: u32,
}
