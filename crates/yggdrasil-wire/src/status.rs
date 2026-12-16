//! Stato del sistema: gli esiti dell'ultimo reload di Asterisk e
//! dell'ultima rigenerazione della configurazione, come li mandano il
//! supervisore, il servizio e il pannello.

use serde::{Deserialize, Serialize};

/// Esito dell'ultima rigenerazione della configurazione, nello stato del
/// sistema (`asterisk.last_regeneration`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct RegenerationOutcome {
    /// Secondi Unix in cui l'esito è stato registrato: dopo la scrittura
    /// dei file e, se c'era, dopo il reload.
    pub at_unix: i64,
    /// File scritti e, se un reload era atteso (di questa generazione o di
    /// una precedente non ancora concluso), reload riuscito.
    pub ok: bool,
    /// Un file è cambiato e la generazione ha chiesto il reload.
    pub reloaded: bool,
}

/// Esito di un reload della configurazione via ARI.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReloadOutcome {
    /// Secondi Unix della fine del reload.
    pub at_unix: i64,
    /// `true` se tutti i moduli sono stati ricaricati.
    pub ok: bool,
}
