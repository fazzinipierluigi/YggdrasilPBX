//! Ricerca del nome del chiamante per il dialplan (spec §9). Contratti del
//! Task 2: lo stato condiviso è vero, il listener e la ricerca arrivano nel
//! Task 4 (per ora `run` non apre nulla).

use crate::tenant::AppState;
use mongodb::bson::DateTime;
use std::net::SocketAddr;
use std::sync::Mutex;
use std::sync::atomic::AtomicU64;

/// Stato del listener interno, dentro `AppState`: indirizzo (assente finché
/// non è aperto), chiave dell'intestazione `X-Ygg-Key` e contatori.
pub struct LookupShared {
    /// Indirizzo del listener su `127.0.0.1`; `None` se non è aperto.
    pub addr: Mutex<Option<SocketAddr>>,
    /// Chiave generata all'avvio, solo in memoria e mai nei log.
    pub key: String,
    pub hits: AtomicU64,
    pub misses: AtomicU64,
    pub refused: AtomicU64,
    pub errors: AtomicU64,
    pub last_hit: Mutex<Option<DateTime>>,
}

impl LookupShared {
    /// Stato nuovo con una chiave casuale di 32 byte in esadecimale.
    pub fn new() -> Self {
        let key = format!(
            "{}{}",
            uuid::Uuid::new_v4().simple(),
            uuid::Uuid::new_v4().simple()
        );
        Self {
            addr: Mutex::new(None),
            key,
            hits: AtomicU64::new(0),
            misses: AtomicU64::new(0),
            refused: AtomicU64::new(0),
            errors: AtomicU64::new(0),
            last_hit: Mutex::new(None),
        }
    }
}

impl Default for LookupShared {
    fn default() -> Self {
        Self::new()
    }
}

impl std::fmt::Debug for LookupShared {
    /// Senza la chiave.
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("LookupShared")
            .field("addr", &self.addr)
            .finish_non_exhaustive()
    }
}

/// Apre il listener interno e lo tiene fino allo spegnimento (Task 4: per
/// ora non apre nulla e ritorna subito).
pub async fn run(_state: AppState, _shutdown: tokio_util::sync::CancellationToken) {}

/// Nome da mostrare per `number` nel tenant `slug` (Task 4: per ora `None`).
/// `current_name` è il nome del provider, `destination` la destinazione
/// effettiva (`extension:101`).
pub async fn lookup_name(
    _state: &AppState,
    _slug: &str,
    _number: &str,
    _current_name: &str,
    _destination: &str,
) -> Option<String> {
    None
}
