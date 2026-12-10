//! Annuncio dei cambi della presenza (`presence.changed`, spec della Fase
//! 4, pezzo 6, §10). Il servizio [`crate::services::presence`] chiama
//! [`announce`] per ogni cambio vero della copia del non disturbare o dello
//! stato manuale, nell'ordine in cui avvengono.

use super::EventBus;
use crate::services::presence::{PresenceChange, PresenceShared};

/// Annuncia il cambio `change` del tenant `tenant`. Oggi lo passa solo
/// all'osservatore di `presence`: il tipo `presence.changed` e il campo
/// `dnd` di `extension.state` sul bus `bus` li aggiunge il Task 8.
pub fn announce(bus: &EventBus, presence: &PresenceShared, tenant: &str, change: &PresenceChange) {
    let _ = (bus, tenant);
    presence.observed(change);
}
