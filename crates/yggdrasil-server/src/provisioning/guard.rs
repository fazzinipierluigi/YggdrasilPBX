//! Limiti per IP della rotta `/_prov/`: un secchiello da 60 richieste al
//! minuto e il contatore dei MAC sconosciuti. Gli IP passano sempre da
//! `canonical_ip` (`::ffff:a.b.c.d` conta come `a.b.c.d`). Tutto in memoria,
//! con un tetto agli IP ricordati.

use std::collections::HashMap;
use std::net::IpAddr;
use std::time::{Duration, Instant};
use yggdrasil_telephony::provisioning::Mac;
use yggdrasil_telephony::security::canonical_ip;

/// Richieste al minuto per IP (e capienza del secchiello).
pub const RATE_PER_MINUTE: u32 = 60;
/// IP ricordati al massimo da ciascun contatore: oltre, si toglie quello
/// usato meno di recente.
pub const MAX_IPS: usize = 10_000;
/// MAC sconosciuti distinti per IP nella finestra oltre i quali le
/// richieste diventano eventi `prov_scan`.
pub const UNKNOWN_MACS_THRESHOLD: usize = 50;
/// MAC ricordati per IP: bastano a sapere se la soglia è superata.
const MAX_MACS_PER_IP: usize = 1024;

/// Toglie da `map` la voce usata meno di recente.
fn evict_oldest<V>(map: &mut HashMap<IpAddr, V>, last_used: impl Fn(&V) -> Instant) {
    if let Some(oldest) = map
        .iter()
        .min_by_key(|(_, value)| last_used(value))
        .map(|(ip, _)| *ip)
    {
        map.remove(&oldest);
    }
}

#[derive(Debug, Clone, Copy)]
struct Bucket {
    tokens: f64,
    last: Instant,
}

/// Secchiello per IP: [`RATE_PER_MINUTE`] richieste, che si ricaricano una
/// al secondo.
#[derive(Debug, Default)]
pub struct RateLimiter {
    buckets: HashMap<IpAddr, Bucket>,
}

impl RateLimiter {
    /// Consuma una richiesta di `ip`. `Err(attesa)` se il secchiello è
    /// vuoto: il tempo fino alla prossima richiesta ammessa.
    pub fn check(&mut self, ip: IpAddr, now: Instant) -> Result<(), Duration> {
        let ip = canonical_ip(ip);
        let capacity = f64::from(RATE_PER_MINUTE);
        let per_second = capacity / 60.0;
        if !self.buckets.contains_key(&ip) && self.buckets.len() >= MAX_IPS {
            evict_oldest(&mut self.buckets, |bucket| bucket.last);
        }
        let bucket = self.buckets.entry(ip).or_insert(Bucket {
            tokens: capacity,
            last: now,
        });
        let elapsed = now.saturating_duration_since(bucket.last).as_secs_f64();
        bucket.tokens = (bucket.tokens + elapsed * per_second).min(capacity);
        bucket.last = now;
        if bucket.tokens >= 1.0 {
            bucket.tokens -= 1.0;
            Ok(())
        } else {
            Err(Duration::from_secs_f64((1.0 - bucket.tokens) / per_second))
        }
    }

    /// IP ricordati.
    pub fn len(&self) -> usize {
        self.buckets.len()
    }

    /// Nessun IP ricordato.
    pub fn is_empty(&self) -> bool {
        self.buckets.is_empty()
    }
}

#[derive(Debug, Default)]
struct SeenMacs {
    /// Ultima richiesta per MAC.
    macs: HashMap<Mac, Instant>,
    last: Option<Instant>,
}

/// MAC sconosciuti distinti chiesti da ciascun IP.
#[derive(Debug, Default)]
pub struct UnknownMacs {
    by_ip: HashMap<IpAddr, SeenMacs>,
}

impl UnknownMacs {
    /// Annota `mac` chiesto da `ip` e dice se i MAC distinti dello stesso IP
    /// nella finestra (`window`) superano [`UNKNOWN_MACS_THRESHOLD`].
    pub fn over_threshold(
        &mut self,
        ip: IpAddr,
        mac: &Mac,
        now: Instant,
        window: Duration,
    ) -> bool {
        let ip = canonical_ip(ip);
        if !self.by_ip.contains_key(&ip) && self.by_ip.len() >= MAX_IPS {
            evict_oldest(&mut self.by_ip, |seen| seen.last.unwrap_or(now));
        }
        let seen = self.by_ip.entry(ip).or_default();
        seen.macs
            .retain(|_, at| now.saturating_duration_since(*at) < window);
        if !seen.macs.contains_key(mac)
            && seen.macs.len() >= MAX_MACS_PER_IP
            && let Some(oldest) = seen
                .macs
                .iter()
                .min_by_key(|(_, at)| **at)
                .map(|(mac, _)| mac.clone())
        {
            seen.macs.remove(&oldest);
        }
        seen.macs.insert(mac.clone(), now);
        seen.last = Some(now);
        seen.macs.len() > UNKNOWN_MACS_THRESHOLD
    }

    /// IP ricordati.
    pub fn len(&self) -> usize {
        self.by_ip.len()
    }

    /// Nessun IP ricordato.
    pub fn is_empty(&self) -> bool {
        self.by_ip.is_empty()
    }
}

/// Limitatore e contatore, sotto lo stesso lucchetto.
#[derive(Debug, Default)]
pub struct Guard {
    pub rate: RateLimiter,
    pub unknown: UnknownMacs,
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::Ipv4Addr;

    fn ip(text: &str) -> IpAddr {
        text.parse().unwrap()
    }

    fn mac(n: usize) -> Mac {
        Mac::parse(&format!("{n:012x}")).unwrap()
    }

    #[test]
    fn bucket_refills_at_60_per_minute() {
        let mut limiter = RateLimiter::default();
        let start = Instant::now();
        for _ in 0..60 {
            assert!(limiter.check(ip("203.0.113.1"), start).is_ok());
        }
        let wait = limiter.check(ip("203.0.113.1"), start).unwrap_err();
        assert!(wait > Duration::ZERO && wait <= Duration::from_secs(1));
        // L'IPv4 dentro IPv6 è lo stesso secchiello.
        assert!(limiter.check(ip("::ffff:203.0.113.1"), start).is_err());
        // Un altro IP ha il suo.
        assert!(limiter.check(ip("203.0.113.2"), start).is_ok());
        // Dopo un secondo, una richiesta in più.
        let later = start + Duration::from_secs(1);
        assert!(limiter.check(ip("203.0.113.1"), later).is_ok());
        assert!(limiter.check(ip("203.0.113.1"), later).is_err());
        // Dopo un minuto, di nuovo 60 e non di più.
        let minute = later + Duration::from_secs(120);
        for _ in 0..60 {
            assert!(limiter.check(ip("203.0.113.1"), minute).is_ok());
        }
        assert!(limiter.check(ip("203.0.113.1"), minute).is_err());
    }

    #[test]
    fn limiter_keeps_at_most_10000_ips() {
        let mut limiter = RateLimiter::default();
        let start = Instant::now();
        // Il primo IP svuota il suo secchiello.
        for _ in 0..61 {
            let _ = limiter.check(ip("198.51.100.1"), start);
        }
        for n in 0..MAX_IPS as u32 {
            let at = start + Duration::from_millis(u64::from(n) + 1);
            let other = IpAddr::V4(Ipv4Addr::from(0x0a00_0000 + n));
            assert!(limiter.check(other, at).is_ok());
            assert!(limiter.len() <= MAX_IPS);
        }
        assert_eq!(limiter.len(), MAX_IPS);
        // Il primo IP, il meno recente, è stato tolto: riparte pieno.
        let at = start + Duration::from_millis(MAX_IPS as u64 + 1);
        assert!(limiter.check(ip("198.51.100.1"), at).is_ok());
        assert_eq!(limiter.len(), MAX_IPS);
    }

    #[test]
    fn unknown_macs_threshold_is_more_than_50_distinct() {
        let mut unknown = UnknownMacs::default();
        let window = Duration::from_secs(600);
        let start = Instant::now();
        for n in 0..50 {
            assert!(!unknown.over_threshold(ip("203.0.113.1"), &mac(n), start, window));
        }
        // Lo stesso MAC di nuovo non aumenta i distinti.
        assert!(!unknown.over_threshold(ip("203.0.113.1"), &mac(0), start, window));
        // Il 51° distinto supera la soglia, anche da IPv4 dentro IPv6.
        assert!(unknown.over_threshold(ip("::ffff:203.0.113.1"), &mac(50), start, window));
        // Un altro IP conta da capo.
        assert!(!unknown.over_threshold(ip("203.0.113.2"), &mac(51), start, window));
        // Fuori dalla finestra i vecchi MAC non contano più.
        let later = start + window;
        assert!(!unknown.over_threshold(ip("203.0.113.1"), &mac(52), later, window));
    }

    #[test]
    fn unknown_macs_keeps_at_most_10000_ips() {
        let mut unknown = UnknownMacs::default();
        let window = Duration::from_secs(600);
        let start = Instant::now();
        for n in 0..(MAX_IPS as u32 + 5) {
            let at = start + Duration::from_millis(u64::from(n));
            let other = IpAddr::V4(Ipv4Addr::from(0x0a00_0000 + n));
            unknown.over_threshold(other, &mac(1), at, window);
        }
        assert_eq!(unknown.len(), MAX_IPS);
    }
}
