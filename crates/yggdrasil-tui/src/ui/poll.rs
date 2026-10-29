//! Richiesta periodica o una tantum delle sezioni.

use std::time::{Duration, Instant};

/// Richiesta periodica (o una tantum, senza periodo) che non si
/// sovrappone a se stessa.
#[derive(Debug, Clone)]
pub struct Poll {
    period: Option<Duration>,
    next: Option<Instant>,
    forced: bool,
    inflight: bool,
    stopped: bool,
}

impl Poll {
    pub fn every(period: Duration) -> Self {
        Self {
            period: Some(period),
            next: None,
            forced: true,
            inflight: false,
            stopped: false,
        }
    }

    pub fn once() -> Self {
        Self {
            period: None,
            ..Self::every(Duration::ZERO)
        }
    }

    /// `true` se è il momento di chiedere; segna la richiesta in volo.
    pub fn due(&mut self, now: Instant) -> bool {
        if self.stopped || self.inflight {
            return false;
        }
        let scheduled = self.period.is_some() && self.next.is_none_or(|next| now >= next);
        if !(self.forced || scheduled) {
            return false;
        }
        self.forced = false;
        self.inflight = true;
        self.next = self.period.map(|period| now + period);
        true
    }

    pub fn done(&mut self) {
        self.inflight = false;
    }

    /// Chiede di nuovo al prossimo giro.
    pub fn force(&mut self) {
        self.forced = true;
    }

    /// Smette di chiedere (sessione senza permesso).
    pub fn stop(&mut self) {
        self.stopped = true;
    }
}
