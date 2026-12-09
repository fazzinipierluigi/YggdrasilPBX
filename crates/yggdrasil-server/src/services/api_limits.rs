//! Limiti dei token delle applicazioni nella memoria del processo (spec
//! Fase 4, pezzo 2, §8.5 e §9.5): un secchiello per token (60 richieste,
//! 10 al secondo) e la cadenza con cui si scrive `last_used_at` (al più una
//! volta al minuto). Lo stato si azzera al riavvio e tiene al più
//! [`MAX_TRACKED`] token: oltre, si scartano quelli fermi da più tempo.
//!
//! Il tempo arriva da chi chiama (`now`), così i test non aspettano.

use std::collections::HashMap;
use std::time::{Duration, Instant};

/// Richieste di fila che un token può fare a secchiello pieno.
pub const BURST: u32 = 60;
/// Gettoni che tornano nel secchiello ogni secondo.
pub const REFILL_PER_SEC: u32 = 10;
/// Token seguiti al massimo (per ciascuna delle due tabelle).
pub const MAX_TRACKED: usize = 10_000;
/// Intervallo minimo fra due scritture di `last_used_at` dello stesso token.
pub const TOUCH_EVERY: Duration = Duration::from_secs(60);

/// Secchiello di un token.
#[derive(Debug, Clone, Copy)]
struct Bucket {
    /// Gettoni rimasti (frazionari: il riempimento è continuo).
    tokens: f64,
    /// Ultimo aggiornamento.
    updated: Instant,
}

/// Stato dei limiti di tutti i token del processo.
#[derive(Debug, Default)]
pub struct ApiLimits {
    buckets: HashMap<String, Bucket>,
    touched: HashMap<String, Instant>,
}

/// Toglie la voce aggiornata meno di recente se la tabella è piena.
fn make_room<V>(map: &mut HashMap<String, V>, updated: impl Fn(&V) -> Instant) {
    if map.len() < MAX_TRACKED {
        return;
    }
    let oldest = map
        .iter()
        .min_by_key(|(_, value)| updated(value))
        .map(|(key, _)| key.clone());
    if let Some(key) = oldest {
        map.remove(&key);
    }
}

impl ApiLimits {
    /// Consuma un gettone del token `token_id`: `Err` con l'attesa prima del
    /// prossimo gettone se il secchiello è vuoto.
    pub fn check(&mut self, token_id: &str, now: Instant) -> Result<(), Duration> {
        if !self.buckets.contains_key(token_id) {
            make_room(&mut self.buckets, |bucket| bucket.updated);
        }
        let bucket = self.buckets.entry(token_id.to_string()).or_insert(Bucket {
            tokens: f64::from(BURST),
            updated: now,
        });
        let elapsed = now.saturating_duration_since(bucket.updated).as_secs_f64();
        bucket.tokens = (bucket.tokens + elapsed * f64::from(REFILL_PER_SEC)).min(f64::from(BURST));
        bucket.updated = now.max(bucket.updated);
        if bucket.tokens >= 1.0 {
            bucket.tokens -= 1.0;
            Ok(())
        } else {
            Err(Duration::from_secs_f64(
                (1.0 - bucket.tokens) / f64::from(REFILL_PER_SEC),
            ))
        }
    }

    /// `true` se è ora di scrivere `last_used_at` del token (la prima volta
    /// e poi al più ogni [`TOUCH_EVERY`]); se sì, segna `now`.
    pub fn should_touch(&mut self, token_id: &str, now: Instant) -> bool {
        match self.touched.get_mut(token_id) {
            Some(last) if now.saturating_duration_since(*last) < TOUCH_EVERY => false,
            Some(last) => {
                *last = now;
                true
            }
            None => {
                make_room(&mut self.touched, |last| *last);
                self.touched.insert(token_id.to_string(), now);
                true
            }
        }
    }

    /// Token con un secchiello in memoria.
    pub fn tracked(&self) -> usize {
        self.buckets.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn burst_then_wait() {
        let mut limits = ApiLimits::default();
        let now = Instant::now();
        for _ in 0..BURST {
            assert_eq!(limits.check("t1", now), Ok(()));
        }
        let wait = limits.check("t1", now).unwrap_err();
        assert!(wait > Duration::ZERO, "{wait:?}");
        assert!(wait <= Duration::from_millis(100), "{wait:?}");
    }

    #[test]
    fn refills_ten_per_second() {
        let mut limits = ApiLimits::default();
        let start = Instant::now();
        for _ in 0..BURST {
            limits.check("t1", start).unwrap();
        }
        assert!(limits.check("t1", start).is_err());
        let later = start + Duration::from_secs(1);
        for _ in 0..REFILL_PER_SEC {
            assert_eq!(limits.check("t1", later), Ok(()));
        }
        assert!(limits.check("t1", later).is_err());
        // Dopo un'attesa lunga il secchiello non supera il massimo.
        let much_later = later + Duration::from_secs(3600);
        for _ in 0..BURST {
            assert_eq!(limits.check("t1", much_later), Ok(()));
        }
        assert!(limits.check("t1", much_later).is_err());
    }

    #[test]
    fn tokens_are_independent() {
        let mut limits = ApiLimits::default();
        let now = Instant::now();
        for _ in 0..BURST {
            limits.check("t1", now).unwrap();
        }
        assert!(limits.check("t1", now).is_err());
        assert_eq!(limits.check("t2", now), Ok(()));
        assert!(limits.check("t1", now).is_err());
    }

    #[test]
    fn evicts_oldest_over_max_tracked() {
        let mut limits = ApiLimits::default();
        let start = Instant::now();
        // Il token più vecchio svuota il secchiello.
        for _ in 0..BURST {
            limits.check("old", start).unwrap();
        }
        let later = start + Duration::from_millis(1);
        for index in 0..MAX_TRACKED {
            limits.check(&format!("t{index}"), later).unwrap();
        }
        assert_eq!(limits.tracked(), MAX_TRACKED);
        // `old` è stato scartato: riparte con il secchiello pieno (se ci
        // fosse ancora, in 1 ms avrebbe 0,01 gettoni).
        assert_eq!(limits.check("old", later), Ok(()));
        assert_eq!(limits.tracked(), MAX_TRACKED);
    }

    #[test]
    fn touch_once_per_minute() {
        let mut limits = ApiLimits::default();
        let start = Instant::now();
        assert!(limits.should_touch("t1", start));
        assert!(!limits.should_touch("t1", start));
        assert!(!limits.should_touch("t1", start + Duration::from_secs(59)));
        assert!(limits.should_touch("t2", start + Duration::from_secs(59)));
        assert!(limits.should_touch("t1", start + TOUCH_EVERY));
        assert!(!limits.should_touch("t1", start + TOUCH_EVERY + Duration::from_secs(1)));
    }
}
