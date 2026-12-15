//! Piccoli helper condivisi dal crate: mutex senza avvelenamento, istante
//! attuale in millisecondi, esadecimale.

use std::sync::{Mutex, MutexGuard, PoisonError};

/// Prende il mutex anche se un thread è morto tenendolo: i dati protetti
/// restano coerenti a ogni passo, quindi l'avvelenamento non conta.
pub(crate) fn lock_unpoisoned<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Istante attuale in millisecondi Unix.
pub(crate) fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

/// Byte in esadecimale minuscolo, due cifre per byte (condiviso con
/// `yggdrasil-auth`, vedi `yggdrasil_tools::hex`).
pub(crate) use yggdrasil_tools::hex;
