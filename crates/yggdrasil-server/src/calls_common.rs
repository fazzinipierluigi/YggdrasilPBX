//! Scheletro comune del dispatcher delle chiamate ([`crate::calls`]) e dei
//! servizi di chiamata ([`crate::call_services`]): il registro canale (o
//! bridge) → coda della sessione che lo possiede e la riconciliazione
//! ripetuta con attese crescenti.

use std::collections::HashMap;
use std::future::Future;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use tokio::sync::mpsc::UnboundedSender;

/// Registro chiave (canale o bridge) → coda della sessione che la
/// possiede. Una sessione può possedere più chiavi.
pub struct SessionRegistry<E>(Arc<Mutex<HashMap<String, UnboundedSender<E>>>>);

impl<E> Clone for SessionRegistry<E> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<E> Default for SessionRegistry<E> {
    fn default() -> Self {
        Self(Arc::default())
    }
}

impl<E> SessionRegistry<E> {
    fn lock(&self) -> MutexGuard<'_, HashMap<String, UnboundedSender<E>>> {
        // Nessuna sezione critica può lasciare la mappa a metà.
        crate::util::lock_unpoisoned(&self.0)
    }

    /// Lega `key` a `sender`; restituisce la sessione che la possedeva
    /// prima, se era un'altra ed è ancora viva.
    pub fn bind(&self, key: &str, sender: &UnboundedSender<E>) -> Option<UnboundedSender<E>> {
        self.lock()
            .insert(key.to_string(), sender.clone())
            .filter(|old| !old.same_channel(sender) && !old.is_closed())
    }

    pub fn unbind(&self, key: &str) {
        self.lock().remove(key);
    }

    /// Coda della sessione viva che possiede `key`.
    pub fn get(&self, key: &str) -> Option<UnboundedSender<E>> {
        self.lock()
            .get(key)
            .filter(|sender| !sender.is_closed())
            .cloned()
    }

    /// Una sessione viva possiede `key`.
    pub fn is_live(&self, key: &str) -> bool {
        self.get(key).is_some()
    }

    /// Consegna `event` alla sessione di `key`; `false` se non c'è.
    pub fn send(&self, key: &str, event: E) -> bool {
        self.get(key)
            .is_some_and(|sender| sender.send(event).is_ok())
    }

    /// Chiavi legate a una sessione viva (toglie quelle delle sessioni
    /// finite).
    pub fn channels(&self) -> Vec<String> {
        let mut map = self.lock();
        map.retain(|_, sender| !sender.is_closed());
        map.keys().cloned().collect()
    }

    /// Chiavi legate alla sessione di `sender`.
    pub fn keys_of(&self, sender: &UnboundedSender<E>) -> Vec<String> {
        self.lock()
            .iter()
            .filter(|(_, owner)| owner.same_channel(sender))
            .map(|(key, _)| key.clone())
            .collect()
    }

    /// Scioglie i legami della sessione di `sender`, e solo i suoi: una
    /// chiave può già essere di una sessione nuova.
    pub fn release(&self, sender: &UnboundedSender<E>) {
        self.lock().retain(|_, owner| !owner.same_channel(sender));
    }

    /// Una coda per ogni sessione viva.
    pub fn senders(&self) -> Vec<UnboundedSender<E>> {
        let map = self.lock();
        let mut unique: Vec<UnboundedSender<E>> = Vec::new();
        for sender in map.values() {
            if !sender.is_closed() && !unique.iter().any(|seen| seen.same_channel(sender)) {
                unique.push(sender.clone());
            }
        }
        unique
    }

    /// Toglie ogni legame: le sessioni senza più code escono.
    pub fn clear(&self) {
        self.lock().clear();
    }
}

/// Ripete `attempt` finché non dà un valore, con attese che partono da
/// `start` e raddoppiano fino a `max`. Chi chiama scrive nel log i
/// tentativi falliti (`None`).
pub async fn retry_with_backoff<T, F, Fut>(start: Duration, max: Duration, mut attempt: F) -> T
where
    F: FnMut() -> Fut,
    Fut: Future<Output = Option<T>>,
{
    let mut wait = start;
    loop {
        if let Some(value) = attempt().await {
            return value;
        }
        tokio::time::sleep(wait).await;
        wait = (wait * 2).min(max);
    }
}
