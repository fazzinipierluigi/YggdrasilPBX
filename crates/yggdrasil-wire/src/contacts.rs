//! Rubrica: i contatori della ricerca del nome, come li mandano il servizio
//! e il pannello.

use serde::{Deserialize, Serialize};

/// Contatori della ricerca del nome al momento della chiamata (listener
/// interno), per la scheda delle impostazioni.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LookupStatsView {
    pub active: bool,
    pub hits: u64,
    pub misses: u64,
    pub refused: u64,
    pub errors: u64,
    /// Data dell'ultima ricerca riuscita (RFC 3339), se c'è stata.
    pub last_hit: Option<String>,
}
