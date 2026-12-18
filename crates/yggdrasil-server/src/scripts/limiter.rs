//! Limitatore dei processi `muspell` (spec degli script, §18, Ruling 8 e
//! P6): al più 32 processi sulla piattaforma e 8 per tenant. Un passo
//! `script` attende un posto **dentro** il proprio tempo (niente errore
//! immediato: un'ondata di chiamate rallenta invece di fallire); scaduto il
//! tempo, il chiamante risponde `timeout`.

use crate::util::lock_unpoisoned;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Instant;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use yggdrasil_heimdall::limits::{MAX_SCRIPT_PROCESSES_PER_TENANT, MAX_SCRIPT_PROCESSES_PLATFORM};

/// Posti dei processi: uno della piattaforma e uno del tenant, restituiti
/// alla caduta.
#[derive(Clone)]
pub struct ScriptLimiter {
    platform: Arc<Semaphore>,
    per_tenant: usize,
    tenants: Arc<Mutex<HashMap<String, Arc<Semaphore>>>>,
}

/// Un posto preso: tenerlo finché il processo non è finito.
pub struct ScriptPermit {
    _tenant: OwnedSemaphorePermit,
    _platform: OwnedSemaphorePermit,
}

impl Default for ScriptLimiter {
    fn default() -> Self {
        Self::new(
            MAX_SCRIPT_PROCESSES_PLATFORM,
            MAX_SCRIPT_PROCESSES_PER_TENANT,
        )
    }
}

impl ScriptLimiter {
    pub fn new(platform: usize, per_tenant: usize) -> Self {
        Self {
            platform: Arc::new(Semaphore::new(platform)),
            per_tenant,
            tenants: Arc::default(),
        }
    }

    fn tenant(&self, tenant: &str) -> Arc<Semaphore> {
        lock_unpoisoned(&self.tenants)
            .entry(tenant.to_string())
            .or_insert_with(|| Arc::new(Semaphore::new(self.per_tenant)))
            .clone()
    }

    /// Un posto per `tenant`, atteso al più fino a `until`; `None` se il
    /// tempo finisce prima. Prima il posto del tenant, poi quello della
    /// piattaforma: un tenant pieno non occupa posti comuni mentre aspetta.
    pub async fn acquire(&self, tenant: &str, until: Instant) -> Option<ScriptPermit> {
        let deadline = tokio::time::Instant::from_std(until);
        let tenant = tokio::time::timeout_at(deadline, self.tenant(tenant).acquire_owned())
            .await
            .ok()?
            .ok()?;
        let platform = tokio::time::timeout_at(deadline, self.platform.clone().acquire_owned())
            .await
            .ok()?
            .ok()?;
        Some(ScriptPermit {
            _tenant: tenant,
            _platform: platform,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[tokio::test]
    async fn waits_inside_the_deadline_then_gives_up() {
        let limiter = ScriptLimiter::new(3, 2);
        let soon = || Instant::now() + Duration::from_millis(100);
        let a = limiter.acquire("acme", soon()).await;
        let b = limiter.acquire("acme", soon()).await;
        assert!(a.is_some() && b.is_some());
        // Tenant pieno: il terzo scade.
        assert!(limiter.acquire("acme", soon()).await.is_none());
        // Un altro tenant prende l'ultimo posto della piattaforma.
        let c = limiter.acquire("beta", soon()).await;
        assert!(c.is_some());
        assert!(limiter.acquire("beta", soon()).await.is_none());
        drop(a);
        assert!(limiter.acquire("acme", soon()).await.is_some());
    }
}
