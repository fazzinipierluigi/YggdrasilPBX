//! Limite di esecuzioni contemporanee (spec §11, Ruling P5): per tenant e per
//! piattaforma. Il permesso si rilascia nel `Drop`, quindi anche se il task
//! che lo tiene va in panic.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

#[derive(Debug, Default)]
struct Counts {
    platform: usize,
    tenants: HashMap<String, usize>,
}

#[derive(Debug)]
struct Inner {
    per_tenant: usize,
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
    tenant: String,
}

impl ConcurrencyLimiter {
    pub fn new(per_tenant: usize, platform: usize) -> ConcurrencyLimiter {
        ConcurrencyLimiter {
            inner: Arc::new(Inner {
                per_tenant,
                platform,
                counts: Mutex::new(Counts::default()),
            }),
        }
    }

    /// Un posto per `tenant`, o `None` se il tenant o la piattaforma sono al
    /// limite.
    pub fn try_acquire(&self, tenant: &str) -> Option<Permit> {
        let mut counts = self
            .inner
            .counts
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if counts.platform >= self.inner.platform {
            return None;
        }
        let used = counts.tenants.get(tenant).copied().unwrap_or(0);
        if used >= self.inner.per_tenant {
            return None;
        }
        counts.platform += 1;
        counts.tenants.insert(tenant.to_string(), used + 1);
        Some(Permit {
            inner: Arc::clone(&self.inner),
            tenant: tenant.to_string(),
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
        if let Some(used) = counts.tenants.get_mut(&self.tenant) {
            *used = used.saturating_sub(1);
            if *used == 0 {
                counts.tenants.remove(&self.tenant);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::limits::{MAX_RUNS_PER_TENANT, MAX_RUNS_PLATFORM};

    #[test]
    fn permit_released_on_drop_and_panic() {
        let limiter = ConcurrencyLimiter::new(MAX_RUNS_PER_TENANT, MAX_RUNS_PLATFORM);
        let mut held: Vec<Permit> = (0..20)
            .map(|_| limiter.try_acquire("acme").unwrap())
            .collect();
        assert!(limiter.try_acquire("acme").is_none());
        // un altro tenant non risente del limite di acme
        assert!(limiter.try_acquire("beta").is_some());

        drop(held.pop());
        let again = limiter.try_acquire("acme");
        assert!(again.is_some());
        assert!(limiter.try_acquire("acme").is_none());

        // panic del task che tiene il permesso
        held.push(again.unwrap());
        let victim = held.pop().unwrap();
        let handle = std::thread::spawn(move || {
            let _permit = victim;
            panic!("task in panic");
        });
        assert!(handle.join().is_err());
        assert!(limiter.try_acquire("acme").is_some());
    }

    #[test]
    fn platform_limit_applies_across_tenants() {
        let limiter = ConcurrencyLimiter::new(20, 200);
        let mut held = Vec::new();
        for tenant in 0..10 {
            for _ in 0..20 {
                held.push(limiter.try_acquire(&format!("t{tenant}")).unwrap());
            }
        }
        assert_eq!(held.len(), 200);
        assert!(limiter.try_acquire("t10").is_none());
        drop(held.pop());
        assert!(limiter.try_acquire("t10").is_some());
    }
}
