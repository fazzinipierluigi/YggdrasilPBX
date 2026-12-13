//! Worker dei tentativi di consegna (spec §10.3, §10.5). Il Task 1 fissa la
//! coda condivisa; il motore è del Task 4.

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};

/// Voce della coda: ordinata per scadenza, poi tenant e consegna.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct QueuedDelivery {
    /// Istante in cui tentare, in millisecondi dall'epoca.
    pub due_ms: i64,
    pub tenant: String,
    pub delivery_id: String,
    pub webhook_id: String,
}

/// Coda delle consegne da tentare (guscio; la riempie e la svuota il Task 4).
#[derive(Clone, Default)]
pub struct DeliveryQueue {
    #[allow(dead_code)]
    pub(crate) entries: Arc<Mutex<BTreeSet<QueuedDelivery>>>,
}
