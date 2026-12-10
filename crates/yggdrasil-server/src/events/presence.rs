//! Annuncio dei cambi della presenza (`presence.changed`, spec della Fase
//! 4, pezzo 6, §10). Il servizio [`crate::services::presence`] chiama
//! [`announce`] per ogni cambio vero della copia del non disturbare o dello
//! stato manuale, nell'ordine in cui avvengono.
//!
//! L'evento ha una vista sola (nessun numero esterno: interno, nome, stato e
//! origine) e porta con sé la presenza aggiornata dell'istantanea. Il
//! tracciatore degli interni ([`super::pipeline::run_extension_states`])
//! legge dal bus i `presence.changed` con `dnd` fra i cambi e aggiorna il
//! campo `dnd` di `extension.state`.

use super::EventBus;
use super::bus::{SnapshotChange, TenantEvent, now_ms};
use super::model::PresenceChangedData;
use crate::services::presence::{PresenceChange, PresenceShared};

/// Tipo del catalogo.
pub const PRESENCE_CHANGED: &str = "presence.changed";

/// `data` dell'evento per il cambio `change`.
pub fn data_of(change: &PresenceChange) -> PresenceChangedData {
    PresenceChangedData {
        extension: change.extension.clone(),
        name: change.name.clone(),
        dnd: change.dnd,
        status: change.status,
        changed: change.changed.iter().map(|c| (*c).to_string()).collect(),
        source: change.source,
    }
}

/// Annuncia il cambio `change` del tenant `tenant`: lo pubblica sul bus
/// `bus` come `presence.changed` (con la presenza nell'istantanea) e lo
/// passa all'osservatore di `presence`.
pub fn announce(bus: &EventBus, presence: &PresenceShared, tenant: &str, change: &PresenceChange) {
    let data = data_of(change);
    let state = data.state();
    let value = serde_json::to_value(&data).unwrap_or_default();
    bus.publish(TenantEvent {
        tenant: tenant.to_string(),
        kind: PRESENCE_CHANGED,
        at_ms: now_ms(),
        full: value.clone(),
        masked: value,
        snapshot: SnapshotChange::Presence(state),
    });
    presence.observed(change);
}
