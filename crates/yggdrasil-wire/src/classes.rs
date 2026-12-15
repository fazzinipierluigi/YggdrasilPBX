//! Classi di servizio: la classe come la mandano la v1, il pannello e la
//! TUI.

use serde::{Deserialize, Serialize};

/// Classe come appare in elenco e in dettaglio. `allowed_routes` contiene
/// solo le rotte che esistono ancora: una rotta cancellata o rinominata
/// sparisce dalla classe (la generazione la salta con un `warn`). È anche
/// la risorsa della v1 (schema `ClassInfo`, spec 7a §12).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ClassInfo {
    pub name: String,
    pub description: Option<String>,
    pub allowed_routes: Vec<String>,
}
