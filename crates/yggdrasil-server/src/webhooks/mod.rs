//! Webhook delle applicazioni (spec Fase 4, pezzo 9): consegna firmata
//! (Standard Webhooks) degli eventi del bus, con tentativi, sospensione e
//! rete in uscita protetta dalla SSRF.
//!
//! - [`net`]: classi degli indirizzi, reti aperte, politica, client per tenant;
//! - [`sign`]: segreto, firma e intestazioni;
//! - [`policy`]: attese, `Retry-After`, esito di un tentativo;
//! - [`registry`]: cache dei webhook per tenant;
//! - [`store`]: letture e scritture di `webhook_deliveries` e dei contatori;
//! - [`dispatch`] e [`worker`]: i due task del motore.
//!
//! Qui stanno le costanti, i tempi ([`WebhookTimings`]) e lo stato condiviso
//! ([`WebhooksShared`], dentro `ServicesShared`).

pub mod dispatch;
pub mod net;
pub mod policy;
pub mod registry;
pub mod sign;
pub mod store;
pub mod worker;

use std::collections::HashSet;
use std::future::Future;
use std::sync::{Arc, Mutex, PoisonError, RwLock};
use std::time::Duration;

use tokio::sync::broadcast;

use net::{ClientCache, DestinationPolicy, OpenNetwork};
use registry::WebhookRegistry;
use worker::DeliveryQueue;

use crate::tenant::AppState;

/// Webhook per applicazione.
pub const MAX_PER_APPLICATION: usize = 5;
/// Webhook per tenant.
pub const MAX_PER_TENANT: usize = 50;
/// Tipi di evento per webhook.
pub const MAX_EVENTS: usize = 20;
/// Lunghezza massima della descrizione.
pub const MAX_DESCRIPTION: usize = 200;
/// Lunghezza massima dell'URL.
pub const MAX_URL_LEN: usize = 2048;
/// Consegne `pending` per webhook; oltre, la nuova si scarta (`dropped`).
pub const MAX_PENDING: usize = 1000;
/// Tentativi in volo nel processo.
pub const MAX_IN_FLIGHT: usize = 32;
/// Tentativi in volo per webhook.
pub const MAX_IN_FLIGHT_PER_WEBHOOK: usize = 4;
/// Tentativi per consegna (7 attese fra uno e l'altro).
pub const MAX_ATTEMPTS: usize = 8;
/// Tentativi conservati nel documento della consegna.
pub const MAX_ATTEMPTS_KEPT: usize = 20;
/// Byte della risposta letti dal destinatario.
pub const RESPONSE_READ_LIMIT: usize = 4096;
/// Reti interne aperte dalla piattaforma.
pub const MAX_NETWORKS: usize = 50;
/// Tipo della busta di prova.
pub const PING_TYPE: &str = "webhook.ping";

/// Tempi del motore; i test li accorciano con
/// [`WebhooksShared::set_timings`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WebhookTimings {
    /// Attese fra un tentativo e il successivo.
    pub schedule: [Duration; 7],
    /// Variazione casuale delle attese (±frazione).
    pub jitter: f64,
    /// Tetto dell'attesa chiesta da `Retry-After`.
    pub retry_after_cap: Duration,
    /// Connessione al destinatario.
    pub connect: Duration,
    /// Richiesta intera, compresa la lettura della risposta.
    pub request: Duration,
    /// Rilettura della cache dei webhook di un tenant.
    pub refresh: Duration,
    /// Nuovo controllo di un tenant non attivo.
    pub tenant_recheck: Duration,
    /// Consegne fallite di fila dopo cui il webhook si sospende.
    pub suspend_after: u32,
    /// Validità del segreto precedente dopo una rotazione.
    pub previous_secret: Duration,
}

impl Default for WebhookTimings {
    fn default() -> Self {
        Self {
            schedule: [
                Duration::from_secs(10),
                Duration::from_secs(60),
                Duration::from_secs(5 * 60),
                Duration::from_secs(30 * 60),
                Duration::from_secs(2 * 3600),
                Duration::from_secs(6 * 3600),
                Duration::from_secs(12 * 3600),
            ],
            jitter: 0.1,
            retry_after_cap: Duration::from_secs(3600),
            connect: Duration::from_secs(5),
            request: Duration::from_secs(10),
            refresh: Duration::from_secs(60),
            tenant_recheck: Duration::from_secs(60),
            suspend_after: 10,
            previous_secret: Duration::from_secs(24 * 3600),
        }
    }
}

/// Stato condiviso dei webhook (`state.services.webhooks()`): tempi, politica
/// di destinazione, reti aperte, cache, client e coda. Come il bus degli
/// eventi vive dentro `ServicesShared`: nessun campo nuovo in `AppState`.
#[derive(Clone, Default)]
pub struct WebhooksShared {
    timings: Arc<RwLock<WebhookTimings>>,
    policy: Arc<RwLock<DestinationPolicy>>,
    networks: Arc<RwLock<Arc<Vec<OpenNetwork>>>>,
    registry: WebhookRegistry,
    clients: ClientCache,
    queue: DeliveryQueue,
    /// Webhook con una prova in corso.
    pings: Arc<Mutex<HashSet<String>>>,
}

/// Prova in corso su un webhook; alla `Drop` il webhook si libera.
pub struct PingGuard {
    pings: Arc<Mutex<HashSet<String>>>,
    webhook_id: String,
}

impl Drop for PingGuard {
    fn drop(&mut self) {
        self.pings
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&self.webhook_id);
    }
}

impl WebhooksShared {
    /// Tempi correnti.
    pub fn timings(&self) -> WebhookTimings {
        *self.timings.read().unwrap_or_else(PoisonError::into_inner)
    }

    /// Sostituisce i tempi (i test li accorciano).
    pub fn set_timings(&self, timings: WebhookTimings) {
        *self.timings.write().unwrap_or_else(PoisonError::into_inner) = timings;
    }

    /// Politica di destinazione corrente.
    pub fn policy(&self) -> DestinationPolicy {
        self.policy
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Sostituisce la politica (i test ammettono il loopback).
    pub fn set_policy(&self, policy: DestinationPolicy) {
        *self.policy.write().unwrap_or_else(PoisonError::into_inner) = policy;
    }

    /// Reti interne aperte dalla piattaforma; il risolutore le rilegge a ogni
    /// risoluzione.
    pub fn networks(&self) -> Arc<Vec<OpenNetwork>> {
        self.networks
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Sostituisce le reti aperte. Se l'elenco cambia svuota anche i client
    /// dei tenant: le connessioni keep-alive già nel pool non passano dal
    /// risolutore, e una rete chiusa deve valere anche per loro. I client tolti
    /// chiudono il pool quando finiscono le richieste in volo. Lo stesso
    /// elenco riscritto (la rilettura periodica) non tocca il pool.
    pub fn set_networks(&self, networks: Vec<OpenNetwork>) {
        let mut current = self
            .networks
            .write()
            .unwrap_or_else(PoisonError::into_inner);
        if **current == networks {
            return;
        }
        *current = Arc::new(networks);
        drop(current);
        self.clients.clear();
    }

    /// Cache dei webhook per tenant.
    pub fn registry(&self) -> &WebhookRegistry {
        &self.registry
    }

    /// Client `reqwest` per tenant.
    pub fn clients(&self) -> &ClientCache {
        &self.clients
    }

    /// Coda delle consegne da tentare.
    pub fn queue(&self) -> &DeliveryQueue {
        &self.queue
    }

    /// Una prova alla volta per webhook: `None` se un'altra è in corso.
    pub fn try_begin_ping(&self, webhook_id: &str) -> Option<PingGuard> {
        let inserted = self
            .pings
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(webhook_id.to_string());
        inserted.then(|| PingGuard {
            pings: self.pings.clone(),
            webhook_id: webhook_id.to_string(),
        })
    }
}

/// Il motore dei webhook, fino a `state.shutdown`: carica le reti aperte,
/// poi lo smistamento, il worker (che riprende le consegne `pending`) e la
/// rilettura della cache (a ogni `credentials_changed` del tenant e ogni
/// `timings.refresh` per i tenant attivi, con le reti).
///
/// I ricevitori del bus si aprono alla chiamata, prima di restituire il
/// futuro: un evento pubblicato subito dopo `tokio::spawn(run(…))` non va
/// perso.
pub fn run(state: AppState) -> impl Future<Output = ()> + Send + 'static {
    let events = state.services.events().subscribe();
    let notices = state.services.events().credential_notices();
    async move {
        refresh_networks(&state).await;
        let dispatch = tokio::spawn(dispatch::dispatch_from(state.clone(), events));
        let worker = tokio::spawn(worker::run_worker(state.clone()));
        refresh_loop(&state, notices).await;
        if let Err(error) = dispatch.await {
            tracing::error!("smistamento dei webhook terminato in modo anomalo: {error}");
        }
        if let Err(error) = worker.await {
            tracing::error!("worker dei webhook terminato in modo anomalo: {error}");
        }
    }
}

async fn refresh_networks(state: &AppState) {
    match store::load_networks(&state.mongo.control()).await {
        Ok(networks) => state.services.webhooks().set_networks(networks),
        Err(error) => tracing::warn!("reti aperte dei webhook non lette: {error:?}"),
    }
}

/// Rilegge le reti e la cache di ogni tenant attivo.
async fn refresh_all(state: &AppState) {
    refresh_networks(state).await;
    let tenants = match yggdrasil_db::list_active_tenants(&state.mongo).await {
        Ok(tenants) => tenants,
        Err(error) => {
            tracing::warn!("rilettura dei webhook: tenant non letti: {error}");
            return;
        }
    };
    let registry = state.services.webhooks().registry();
    for tenant in tenants {
        if let Err(error) = registry.reload(state, &tenant.slug).await {
            tracing::warn!(
                tenant = tenant.slug,
                "rilettura dei webhook non riuscita: {error:?}"
            );
        }
    }
}

async fn refresh_loop(state: &AppState, mut notices: broadcast::Receiver<String>) {
    let shared = state.services.webhooks();
    let mut next = tokio::time::Instant::now() + shared.timings().refresh;
    loop {
        tokio::select! {
            biased;
            () = state.shutdown.cancelled() => return,
            notice = notices.recv() => match notice {
                Ok(slug) => shared.registry().invalidate(&slug),
                Err(broadcast::error::RecvError::Lagged(_)) => refresh_all(state).await,
                Err(broadcast::error::RecvError::Closed) => {
                    state.shutdown.cancelled().await;
                    return;
                }
            },
            () = tokio::time::sleep_until(next) => {
                refresh_all(state).await;
                next = tokio::time::Instant::now() + shared.timings().refresh;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// I valori del piano: sette attese, ±10%, tetto di `Retry-After`, tempi
    /// della rete, rilettura della cache, sospensione a 10, segreto
    /// precedente 24 ore.
    #[test]
    fn default_timings_match_spec() {
        let t = WebhookTimings::default();
        assert_eq!(
            t.schedule,
            [
                Duration::from_secs(10),
                Duration::from_secs(60),
                Duration::from_secs(300),
                Duration::from_secs(1800),
                Duration::from_secs(7200),
                Duration::from_secs(21_600),
                Duration::from_secs(43_200),
            ]
        );
        assert_eq!(t.jitter, 0.1);
        assert_eq!(t.retry_after_cap, Duration::from_secs(3600));
        assert_eq!(t.connect, Duration::from_secs(5));
        assert_eq!(t.request, Duration::from_secs(10));
        assert_eq!(t.refresh, Duration::from_secs(60));
        assert_eq!(t.tenant_recheck, Duration::from_secs(60));
        assert_eq!(t.suspend_after, 10);
        assert_eq!(t.previous_secret, Duration::from_secs(24 * 3600));
        // Il numero dei tentativi sta nelle attese: 7 attese, 8 tentativi.
        assert_eq!(t.schedule.len() + 1, MAX_ATTEMPTS);
    }
}

#[cfg(test)]
mod shared_tests {
    use super::*;

    /// Le reti e i tempi si cambiano a caldo e si rileggono dalle copie.
    #[test]
    fn shared_state_is_replaceable() {
        let shared = WebhooksShared::default();
        assert_eq!(shared.timings(), WebhookTimings::default());
        assert!(shared.networks().is_empty());
        let copy = shared.clone();
        copy.set_networks(vec![OpenNetwork {
            network: yggdrasil_telephony::security::Cidr::parse("10.0.0.0/8").unwrap(),
            tenants: None,
        }]);
        assert_eq!(shared.networks().len(), 1);
        let mut timings = shared.timings();
        timings.suspend_after = 3;
        copy.set_timings(timings);
        assert_eq!(shared.timings().suspend_after, 3);
        copy.set_policy(DestinationPolicy {
            allow_loopback: true,
            ..DestinationPolicy::default()
        });
        assert!(shared.policy().allow_loopback);
    }

    /// Un elenco di reti diverso svuota i client dei tenant; lo stesso
    /// elenco li lascia.
    #[test]
    fn changed_networks_drop_clients() {
        let shared = WebhooksShared::default();
        let open = || {
            vec![OpenNetwork {
                network: yggdrasil_telephony::security::Cidr::parse("10.0.0.0/8").unwrap(),
                tenants: None,
            }]
        };
        let cached = |shared: &WebhooksShared| shared.clients.clients.lock().unwrap().len();
        shared.clients().client_for(&shared, "acme", true).unwrap();
        shared.clients().client_for(&shared, "beta", false).unwrap();
        assert_eq!(cached(&shared), 2);
        shared.set_networks(Vec::new());
        assert_eq!(cached(&shared), 2, "elenco uguale (vuoto)");
        shared.set_networks(open());
        assert_eq!(cached(&shared), 0, "rete aperta");
        shared.clients().client_for(&shared, "acme", true).unwrap();
        shared.set_networks(open());
        assert_eq!(cached(&shared), 1, "elenco uguale");
        shared.set_networks(Vec::new());
        assert_eq!(cached(&shared), 0, "rete chiusa");
    }

    /// Una prova alla volta per webhook, liberata alla `Drop` del guard.
    #[test]
    fn one_ping_per_webhook() {
        let shared = WebhooksShared::default();
        let first = shared.try_begin_ping("w1").unwrap();
        assert!(shared.clone().try_begin_ping("w1").is_none());
        assert!(shared.try_begin_ping("w2").is_some());
        drop(first);
        assert!(shared.try_begin_ping("w1").is_some());
    }
}
