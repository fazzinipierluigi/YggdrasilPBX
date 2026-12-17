//! Limite di esecuzioni contemporanee (spec §11, Ruling P5; pezzo 3, Ruling
//! P2): per tenant e tipo di flusso, e per piattaforma in comune. Il permesso
//! si rilascia nel `Drop`, quindi anche se il task che lo tiene va in panic.

use crate::runs::FlowKind;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

#[derive(Debug, Default)]
struct Counts {
    platform: usize,
    tenants: HashMap<(String, FlowKind), usize>,
}

#[derive(Debug)]
struct Inner {
    actuator_per_tenant: usize,
    route_per_tenant: usize,
    platform: usize,
    counts: Mutex<Counts>,
}

/// Limitatore condiviso: clonarlo dà lo stesso contatore.
#[derive(Debug, Clone)]
pub struct ConcurrencyLimiter {
    inner: Arc<Inner>,
}

/// Un posto occupato; si libera al `Drop`.
#[derive(Debug)]
pub struct Permit {
    inner: Arc<Inner>,
    key: (String, FlowKind),
}

impl ConcurrencyLimiter {
    pub fn new(
        actuator_per_tenant: usize,
        route_per_tenant: usize,
        platform: usize,
    ) -> ConcurrencyLimiter {
        ConcurrencyLimiter {
            inner: Arc::new(Inner {
                actuator_per_tenant,
                route_per_tenant,
                platform,
                counts: Mutex::new(Counts::default()),
            }),
        }
    }

    /// Un posto per `tenant` e `kind`, o `None` se il tenant (per quel tipo)
    /// o la piattaforma sono al limite.
    pub fn try_acquire(&self, tenant: &str, kind: FlowKind) -> Option<Permit> {
        let mut counts = self
            .inner
            .counts
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if counts.platform >= self.inner.platform {
            return None;
        }
        let key = (tenant.to_string(), kind);
        let used = counts.tenants.get(&key).copied().unwrap_or(0);
        let limit = match kind {
            FlowKind::Actuator => self.inner.actuator_per_tenant,
            FlowKind::DynamicRoute => self.inner.route_per_tenant,
        };
        if used >= limit {
            return None;
        }
        counts.platform += 1;
        counts.tenants.insert(key.clone(), used + 1);
        Some(Permit {
            inner: Arc::clone(&self.inner),
            key,
        })
    }
}

impl Drop for Permit {
    fn drop(&mut self) {
        let mut counts = self
            .inner
            .counts
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        counts.platform = counts.platform.saturating_sub(1);
        if let Some(used) = counts.tenants.get_mut(&self.key) {
            *used = used.saturating_sub(1);
            if *used == 0 {
                counts.tenants.remove(&self.key);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::limits::{MAX_ROUTE_RUNS_PER_TENANT, MAX_RUNS_PER_TENANT, MAX_RUNS_PLATFORM};

    const ACT: FlowKind = FlowKind::Actuator;
    const ROUTE: FlowKind = FlowKind::DynamicRoute;

    #[test]
    fn permit_released_on_drop_and_panic() {
        let limiter = ConcurrencyLimiter::new(
            MAX_RUNS_PER_TENANT,
            MAX_ROUTE_RUNS_PER_TENANT,
            MAX_RUNS_PLATFORM,
        );
        let mut held: Vec<Permit> = (0..20)
            .filter_map(|_| limiter.try_acquire("acme", ACT))
            .collect();
        assert_eq!(held.len(), 20);
        assert!(limiter.try_acquire("acme", ACT).is_none());
        // un altro tenant non risente del limite di acme
        assert!(limiter.try_acquire("beta", ACT).is_some());

        drop(held.pop());
        let again = limiter.try_acquire("acme", ACT);
        assert!(again.is_some());
        assert!(limiter.try_acquire("acme", ACT).is_none());

        // panic del task che tiene il permesso
        held.extend(again);
        let victim = held.pop();
        let handle = std::thread::spawn(move || {
            let _permit = victim;
            panic!("task in panic");
        });
        assert!(handle.join().is_err());
        assert!(limiter.try_acquire("acme", ACT).is_some());
    }

    #[test]
    fn permits_by_kind_released_on_drop_and_panic() {
        let limiter = ConcurrencyLimiter::new(20, 50, 200);
        let mut routes: Vec<Permit> = (0..50)
            .filter_map(|_| limiter.try_acquire("acme", ROUTE))
            .collect();
        assert_eq!(routes.len(), 50);
        assert!(limiter.try_acquire("acme", ROUTE).is_none());
        // gli attuatori hanno il loro contatore, anche per lo stesso tenant
        let actuators: Vec<Permit> = (0..20)
            .filter_map(|_| limiter.try_acquire("acme", ACT))
            .collect();
        assert_eq!(actuators.len(), 20);
        assert!(limiter.try_acquire("acme", ACT).is_none());

        drop(routes.pop());
        let victim = routes.pop();
        let handle = std::thread::spawn(move || {
            let _permit = victim;
            panic!("task in panic");
        });
        assert!(handle.join().is_err());
        // due posti liberi fra gli instradamenti, nessuno fra gli attuatori
        assert!(limiter.try_acquire("acme", ACT).is_none());
        let first = limiter.try_acquire("acme", ROUTE);
        let second = limiter.try_acquire("acme", ROUTE);
        assert!(first.is_some() && second.is_some());
        assert!(limiter.try_acquire("acme", ROUTE).is_none());
    }

    #[test]
    fn platform_cap_shared_across_kinds() {
        let limiter = ConcurrencyLimiter::new(200, 200, 200);
        let mut held: Vec<Permit> = (0..150)
            .filter_map(|_| limiter.try_acquire("acme", ROUTE))
            .collect();
        held.extend((0..50).filter_map(|_| limiter.try_acquire("acme", ACT)));
        assert_eq!(held.len(), 200);
        assert!(limiter.try_acquire("acme", ROUTE).is_none());
        assert!(limiter.try_acquire("acme", ACT).is_none());
        drop(held.pop());
        assert!(limiter.try_acquire("acme", ACT).is_some());
    }

    #[test]
    fn platform_limit_applies_across_tenants() {
        let limiter = ConcurrencyLimiter::new(20, 50, 200);
        let mut held = Vec::new();
        for tenant in 0..10 {
            for _ in 0..20 {
                held.extend(limiter.try_acquire(&format!("t{tenant}"), ACT));
            }
        }
        assert_eq!(held.len(), 200);
        assert!(limiter.try_acquire("t10", ACT).is_none());
        drop(held.pop());
        assert!(limiter.try_acquire("t10", ACT).is_some());
    }
}
