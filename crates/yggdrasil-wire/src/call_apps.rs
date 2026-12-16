//! Code: l'operatore come appare dal vivo nella v1, nel pannello e nella
//! TUI.

use serde::{Deserialize, Serialize};

/// Un operatore della coda, fisso o autorizzato, come appare dal vivo.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct AgentLive {
    pub extension: String,
    pub logged_in: bool,
    pub paused: bool,
    pub in_call: bool,
    pub static_member: bool,
}
