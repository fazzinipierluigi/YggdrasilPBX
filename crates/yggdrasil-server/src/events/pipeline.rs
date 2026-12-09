//! Task che collegano gli eventi ARI al bus degli eventi.
//!
//! [`fan_out`] è la diramazione: ogni evento in ingresso va, nello stesso
//! ordine, a ogni uscita (la prima è il registro chiamate, che lo riceve per
//! primo). Le uscite sono canali senza limite: una fonte lenta (gli eventi in
//! tempo reale con le loro letture del database) non rallenta le altre.
//!
//! [`run_call_events`] fa girare l'inseguitore delle chiamate, risolve i
//! segnali uno alla volta (al più [`RESOLVE_TIMEOUT`] ciascuno: oltre,
//! l'evento si perde con un `error!`), li pubblica e tiene aggiornata
//! l'istantanea delle chiamate aperte. `Connected`/`Disconnected` dicono al
//! bus se ARI è raggiungibile.

use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures::future::BoxFuture;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender};
use tokio::sync::watch;
use tracing::{debug, error};
use yggdrasil_ari::{ActiveCalls, AriCallEvent, AriClient, AriEndpoint, AriError, CallEvent};
use yggdrasil_db::{MongoContext, TenantSlug, list_tenant_slugs};
use yggdrasil_telephony::extension::list_extensions;

use super::bus::{EventBus, SnapshotChange, TenantEvent, now_ms};
use super::calls::{CallSignal, CallTracker, SignalKind};
use super::extensions::ExtensionTracker;
use super::model::ExtensionStateData;
use super::resolve::{ResolvedCall, resolve};

/// Tempo massimo per risolvere un evento.
pub const RESOLVE_TIMEOUT: Duration = Duration::from_secs(2);

/// Manda ogni evento a tutte le uscite, nell'ordine, finché l'ingresso non
/// si chiude. Non ascolta lo spegnimento: si ferma quando esce chi la
/// alimenta (le postazioni, che allo spegnimento inoltrano anche gli eventi
/// rimasti in coda), così nessun evento inoltrato all'ultimo momento manca
/// al registro chiamate. Un'uscita chiusa non ferma le altre.
pub async fn fan_out(
    mut events: UnboundedReceiver<CallEvent>,
    outputs: Vec<UnboundedSender<CallEvent>>,
) {
    while let Some(event) = events.recv().await {
        if let Some((last, rest)) = outputs.split_last() {
            for output in rest {
                let _ = output.send(event.clone());
            }
            let _ = last.send(event);
        }
    }
}

/// Eventi del ciclo di vita delle chiamate: inseguitore, risoluzione con
/// MongoDB, pubblicazione sul bus.
pub async fn run_call_events(
    mongo: Arc<MongoContext>,
    bus: EventBus,
    events: UnboundedReceiver<CallEvent>,
    shutdown: impl Future<Output = ()>,
) {
    let resolver = move |signal: CallSignal| {
        let mongo = mongo.clone();
        async move {
            let linkedid = signal.call.linkedid.clone();
            let Ok(slugs) = list_tenant_slugs(&mongo).await else {
                error!(
                    linkedid,
                    "eventi delle chiamate: elenco dei tenant non letto, evento perso"
                );
                return None;
            };
            resolve(&mongo, &slugs, signal).await
        }
    };
    run_call_events_with(bus, events, shutdown, resolver, RESOLVE_TIMEOUT).await;
}

/// Come [`run_call_events`], con la risoluzione e il suo tempo massimo come
/// parametri (per le prove).
pub async fn run_call_events_with<R, F>(
    bus: EventBus,
    mut events: UnboundedReceiver<CallEvent>,
    shutdown: impl Future<Output = ()>,
    resolver: R,
    timeout: Duration,
) where
    R: Fn(CallSignal) -> F,
    F: Future<Output = Option<ResolvedCall>>,
{
    let mut tracker = CallTracker::default();
    // Chiamate nell'istantanea: `linkedid` → tenant.
    let mut open: HashMap<String, String> = HashMap::new();
    tokio::pin!(shutdown);
    loop {
        let event = tokio::select! {
            () = &mut shutdown => break,
            received = events.recv() => match received {
                Some(event) => event,
                None => break,
            },
        };
        let process = handle(&bus, &mut tracker, &mut open, event, &resolver, timeout);
        tokio::select! {
            () = &mut shutdown => break,
            () = process => {}
        }
    }
}

async fn handle<R, F>(
    bus: &EventBus,
    tracker: &mut CallTracker,
    open: &mut HashMap<String, String>,
    event: CallEvent,
    resolver: &R,
    timeout: Duration,
) where
    R: Fn(CallSignal) -> F,
    F: Future<Output = Option<ResolvedCall>>,
{
    let available = match &event {
        CallEvent::Connected { .. } => Some(true),
        CallEvent::Disconnected => Some(false),
        CallEvent::Event { .. } => None,
    };
    let signals = tracker.apply(event);
    if let Some(available) = available {
        bus.set_available(available);
    }
    // Consultazioni unite a un'altra chiamata: escono dall'istantanea.
    for key in tracker.take_merged() {
        if let Some(tenant) = open.remove(&key) {
            bus.update_snapshot(&tenant, SnapshotChange::EndCall { id: key });
        }
    }
    for signal in signals {
        let linkedid = signal.call.linkedid.clone();
        let ended = signal.kind == SignalKind::Ended;
        match tokio::time::timeout(timeout, resolver(signal)).await {
            Ok(Some(resolved)) => {
                // L'evento porta la sua modifica dell'istantanea: il bus le
                // applica insieme.
                if resolved.ended {
                    open.remove(&resolved.call_id);
                } else {
                    open.insert(resolved.call_id, resolved.tenant);
                }
                bus.publish(resolved.event);
                continue;
            }
            Ok(None) => {}
            Err(_) => error!(
                linkedid,
                "eventi delle chiamate: risoluzione oltre il tempo massimo, evento perso"
            ),
        }
        // Evento perso: una chiamata conclusa esce comunque dall'istantanea.
        if ended && let Some(tenant) = open.remove(&linkedid) {
            bus.update_snapshot(&tenant, SnapshotChange::EndCall { id: linkedid });
        }
    }
}

/// Fonte degli endpoint PJSIP (`GET /ari/endpoints/PJSIP`).
pub trait EndpointSource: Send + Sync {
    fn endpoints(&self) -> BoxFuture<'_, Result<Vec<AriEndpoint>, AriError>>;
}

impl EndpointSource for AriClient {
    fn endpoints(&self) -> BoxFuture<'_, Result<Vec<AriEndpoint>, AriError>> {
        Box::pin(AriClient::endpoints(self))
    }
}

/// Tipo del catalogo degli eventi degli interni.
const EXTENSION_STATE: &str = "extension.state";

/// Intervallo del riallineamento: endpoint ed elenchi degli interni riletti.
pub const EXTENSIONS_RELOAD: Duration = Duration::from_secs(60);
/// Intervallo minimo fra due riletture dell'elenco degli interni di un
/// tenant chieste da un endpoint sconosciuto.
pub const UNKNOWN_RELOAD_MIN: Duration = Duration::from_secs(10);
/// Tempo massimo per leggere l'elenco degli interni di un tenant.
pub const EXTENSIONS_READ_TIMEOUT: Duration = Duration::from_secs(10);

/// Stato degli interni: a `Connected` e ogni [`EXTENSIONS_RELOAD`] rilegge
/// endpoint ed elenchi degli interni; `EndpointStateChange` aggiorna la
/// registrazione (`yggdrasil-ari` vi traduce anche `PeerStatusChange` e
/// `ContactStatusChange`, gli unici che Asterisk 22.11 manda alla REGISTER;
/// un endpoint di un interno sconosciuto fa rileggere
/// l'elenco del suo tenant, al più ogni [`UNKNOWN_RELOAD_MIN`]); ogni cambio
/// del `watch` delle chiamate attive aggiorna l'attività. Pubblica
/// `extension.state` per ogni cambiamento e tiene aggiornata l'istantanea.
pub async fn run_extension_states(
    mongo: Arc<MongoContext>,
    bus: EventBus,
    endpoints: Arc<dyn EndpointSource>,
    mut calls: watch::Receiver<ActiveCalls>,
    mut events: UnboundedReceiver<CallEvent>,
    shutdown: impl Future<Output = ()>,
) {
    let mut states = ExtensionStates {
        mongo,
        bus,
        endpoints,
        tracker: ExtensionTracker::default(),
        slugs: Vec::new(),
        unknown_reloads: HashMap::new(),
        loaded: HashSet::new(),
    };
    let mut reload = tokio::time::interval(EXTENSIONS_RELOAD);
    reload.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut calls_open = true;
    tokio::pin!(shutdown);
    loop {
        let step = tokio::select! {
            () = &mut shutdown => break,
            _ = reload.tick() => Step::Reload,
            changed = calls.changed(), if calls_open => {
                if changed.is_err() {
                    calls_open = false;
                    continue;
                }
                Step::Calls(calls.borrow_and_update().clone())
            }
            received = events.recv() => match received {
                None => break,
                Some(CallEvent::Connected { .. }) => Step::Reload,
                Some(CallEvent::Event {
                    event: AriCallEvent::EndpointStateChange(endpoint),
                    ..
                }) => Step::Endpoint(endpoint),
                Some(_) => continue,
            },
        };
        // Lo spegnimento interrompe anche una lettura in corso.
        let work = states.step(step, &calls);
        tokio::select! {
            () = &mut shutdown => break,
            () = work => {}
        }
    }
}

enum Step {
    Reload,
    Calls(ActiveCalls),
    Endpoint(AriEndpoint),
}

struct ExtensionStates {
    mongo: Arc<MongoContext>,
    bus: EventBus,
    endpoints: Arc<dyn EndpointSource>,
    tracker: ExtensionTracker,
    /// Slug di tutti i tenant all'ultima rilettura.
    slugs: Vec<String>,
    /// Ultima rilettura per endpoint sconosciuto, per tenant.
    unknown_reloads: HashMap<String, Instant>,
    /// Tenant con l'elenco degli interni caricato.
    loaded: HashSet<String>,
}

impl ExtensionStates {
    async fn step(&mut self, step: Step, calls: &watch::Receiver<ActiveCalls>) {
        match step {
            Step::Reload => self.reload_all(calls).await,
            Step::Calls(current) => {
                let changes = self.tracker.set_calls(&current, &self.slugs);
                self.publish(changes);
            }
            Step::Endpoint(endpoint) => self.endpoint_changed(&endpoint).await,
        }
    }

    /// Rilegge slug, endpoint ed elenchi degli interni di tutti i tenant,
    /// poi riapplica i canali attivi: escono solo le differenze.
    async fn reload_all(&mut self, calls: &watch::Receiver<ActiveCalls>) {
        match list_tenant_slugs(&self.mongo).await {
            Ok(slugs) => self.slugs = slugs,
            Err(_) => error!("stato degli interni: elenco dei tenant non letto"),
        }
        match self.endpoints.endpoints().await {
            Ok(endpoints) => {
                let changes = self.tracker.set_endpoints(&endpoints, &self.slugs);
                self.publish(changes);
            }
            Err(error) => debug!("stato degli interni: endpoint non letti: {error}"),
        }
        // Tenant cancellati: i loro interni escono dall'istantanea.
        let gone: Vec<String> = self
            .loaded
            .iter()
            .filter(|tenant| !self.slugs.contains(tenant))
            .cloned()
            .collect();
        for tenant in gone {
            self.set_extensions(&tenant, Vec::new());
            self.loaded.remove(&tenant);
        }
        for tenant in self.slugs.clone() {
            self.load_extensions(&tenant).await;
        }
        let current = calls.borrow().clone();
        let changes = self.tracker.set_calls(&current, &self.slugs);
        self.publish(changes);
    }

    async fn endpoint_changed(&mut self, endpoint: &AriEndpoint) {
        let change = self.tracker.endpoint_changed(endpoint, &self.slugs);
        self.publish(change.changes);
        let Some(tenant) = change.unknown_tenant else {
            return;
        };
        let now = Instant::now();
        if self
            .unknown_reloads
            .get(&tenant)
            .is_some_and(|last| now.duration_since(*last) < UNKNOWN_RELOAD_MIN)
        {
            return;
        }
        self.unknown_reloads.insert(tenant.clone(), now);
        self.load_extensions(&tenant).await;
    }

    /// Rilegge l'elenco degli interni (numero e nome) di un tenant.
    async fn load_extensions(&mut self, tenant: &str) {
        let Ok(slug) = TenantSlug::parse(tenant) else {
            return;
        };
        let read = tokio::time::timeout(
            EXTENSIONS_READ_TIMEOUT,
            list_extensions(&self.mongo.tenant(&slug)),
        )
        .await;
        match read {
            Ok(Ok(extensions)) => self.set_extensions(
                tenant,
                extensions
                    .into_iter()
                    .map(|e| (e.number, e.display_name))
                    .collect(),
            ),
            Ok(Err(_)) => error!(
                tenant,
                "stato degli interni: elenco degli interni non letto"
            ),
            Err(_) => error!(
                tenant,
                "stato degli interni: elenco degli interni non letto in tempo"
            ),
        }
    }

    /// Sostituisce l'elenco di un tenant: pubblica i cambiamenti e allinea
    /// l'istantanea (nomi nuovi, interni tolti).
    fn set_extensions(&mut self, tenant: &str, extensions: Vec<(String, String)>) {
        let before = self.tracker.states(tenant);
        let changes = self.tracker.set_extensions(tenant, extensions);
        self.publish(changes);
        self.loaded.insert(tenant.to_string());
        let states = self.tracker.states(tenant);
        for old in before {
            if !states.iter().any(|s| s.extension == old.extension) {
                self.bus
                    .update_snapshot(tenant, SnapshotChange::RemoveExtension(old.extension));
            }
        }
        // Nomi nuovi e interni nuovi ancora `offline`: nessun evento.
        for state in states {
            self.bus
                .update_snapshot(tenant, SnapshotChange::Extension(state));
        }
    }

    fn publish(&self, changes: Vec<(String, ExtensionStateData)>) {
        for (tenant, data) in changes {
            let value = serde_json::to_value(&data).unwrap_or_default();
            self.bus.publish(TenantEvent {
                tenant,
                kind: EXTENSION_STATE,
                at_ms: now_ms(),
                full: value.clone(),
                masked: value,
                snapshot: SnapshotChange::Extension(data),
            });
        }
    }
}
