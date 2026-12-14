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

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::future::Future;
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures::future::BoxFuture;
use tokio::sync::broadcast::error::RecvError;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender};
use tokio::sync::watch;
use tracing::{debug, error};
use yggdrasil_ari::{ActiveCalls, AriCallEvent, AriClient, AriEndpoint, AriError, CallEvent};
use yggdrasil_db::{MongoContext, TenantSlug, list_tenant_slugs};
use yggdrasil_telephony::extension::{is_numeric_number, list_extensions};
use yggdrasil_telephony::presence::{self as presence_store, PresenceDoc};

use super::bus::{EventBus, PublishedEvent, SnapshotChange, TenantEvent, now_ms};
use super::calls::{CallSignal, CallTracker, SignalKind};
use super::extensions::ExtensionTracker;
use super::model::{ExtensionStateData, PresenceStateData};
use super::presence::PRESENCE_CHANGED;
use super::resolve::{ResolvedCall, resolve};
use crate::services::hotdesk::HotDeskEvent;

/// Tempo massimo per risolvere un evento.
pub const RESOLVE_TIMEOUT: Duration = Duration::from_secs(2);

/// Evento delle chiamate come lo riceve un consumatore della diramazione:
/// condiviso (`Arc<CallEvent>`, in servizio: la diramazione clona solo il
/// puntatore) o proprio (`CallEvent`, comodo nelle prove). Chi lo legge
/// soltanto usa [`event`](SharedCallEvent::event); chi lo consuma
/// [`into_event`](SharedCallEvent::into_event), che copia l'evento solo se
/// un altro consumatore lo tiene ancora.
pub trait SharedCallEvent: Send + Sync + 'static {
    /// Una copia per un'uscita della diramazione.
    fn share(event: &Arc<CallEvent>) -> Self;
    /// L'evento, per riferimento.
    fn event(&self) -> &CallEvent;
    /// L'evento di proprietà.
    fn into_event(self) -> CallEvent;
}

impl SharedCallEvent for Arc<CallEvent> {
    fn share(event: &Arc<CallEvent>) -> Self {
        Arc::clone(event)
    }

    fn event(&self) -> &CallEvent {
        self
    }

    fn into_event(self) -> CallEvent {
        Arc::unwrap_or_clone(self)
    }
}

impl SharedCallEvent for CallEvent {
    fn share(event: &Arc<CallEvent>) -> Self {
        CallEvent::clone(event)
    }

    fn event(&self) -> &CallEvent {
        self
    }

    fn into_event(self) -> CallEvent {
        self
    }
}

/// Manda ogni evento a tutte le uscite, nell'ordine, finché l'ingresso non
/// si chiude. Non ascolta lo spegnimento: si ferma quando esce chi la
/// alimenta (le postazioni, che allo spegnimento inoltrano anche gli eventi
/// rimasti in coda), così nessun evento inoltrato all'ultimo momento manca
/// al registro chiamate. Un'uscita chiusa non ferma le altre. In servizio le
/// uscite portano `Arc<CallEvent>`: l'evento non si copia per ogni uscita.
pub async fn fan_out<O: SharedCallEvent>(
    mut events: UnboundedReceiver<CallEvent>,
    outputs: Vec<UnboundedSender<O>>,
) {
    while let Some(event) = events.recv().await {
        let event = Arc::new(event);
        for output in &outputs {
            let _ = output.send(O::share(&event));
        }
    }
}

/// Eventi del ciclo di vita delle chiamate: inseguitore, risoluzione con
/// MongoDB, pubblicazione sul bus.
pub async fn run_call_events<E: SharedCallEvent>(
    mongo: Arc<MongoContext>,
    bus: EventBus,
    events: UnboundedReceiver<E>,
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
pub async fn run_call_events_with<E: SharedCallEvent, R, F>(
    bus: EventBus,
    mut events: UnboundedReceiver<E>,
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
                Some(event) => event.into_event(),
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

/// Solo l'ultimo cambio di ogni interno, nell'ordine dell'ultimo: più
/// cambi nella stessa rilettura escono come un evento solo.
fn last_per_extension(
    changes: Vec<(String, ExtensionStateData)>,
) -> Vec<(String, ExtensionStateData)> {
    let mut out: Vec<(String, ExtensionStateData)> = Vec::with_capacity(changes.len());
    for (tenant, data) in changes {
        out.retain(|(t, d)| !(*t == tenant && d.extension == data.extension));
        out.push((tenant, data));
    }
    out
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
/// Intervallo minimo fra due riletture da MongoDB (interni, postazioni e
/// presenza di tutti i tenant) chieste da un ricevitore del bus rimasto
/// indietro. Si resta indietro solo sotto una raffica di eventi: rileggere a
/// ogni `Lagged` la allungherebbe, e la rilettura completa di
/// [`EXTENSIONS_RELOAD`] resta comunque. 10 s come [`UNKNOWN_RELOAD_MIN`]:
/// un cambio del non disturbare perso si vede al più dopo 10 s, non 60.
pub const RESYNC_MIN: Duration = Duration::from_secs(10);

/// Stato degli interni: a `Connected` e ogni [`EXTENSIONS_RELOAD`] rilegge
/// endpoint ed elenchi degli interni; `EndpointStateChange` aggiorna la
/// registrazione (`yggdrasil-ari` vi traduce anche `PeerStatusChange` e
/// `ContactStatusChange`, gli unici che Asterisk 22.11 manda alla REGISTER;
/// un endpoint di un interno sconosciuto fa rileggere
/// l'elenco del suo tenant, al più ogni [`UNKNOWN_RELOAD_MIN`]); ogni cambio
/// del `watch` delle chiamate attive aggiorna l'attività. Pubblica
/// `extension.state` per ogni cambiamento e tiene aggiornata l'istantanea.
///
/// Dal pezzo 6 della Fase 4 (spec §7, §10):
/// - non disturbare: letto dalla copia in MongoDB con l'elenco degli
///   interni, poi dai `presence.changed` del bus;
/// - postazioni: lette dallo specchio `Extension::occupant` con l'elenco
///   degli interni, poi dagli `UserEvent(YggHotDesk,…)` del dialplan e,
///   per gli accessi e le uscite dal pannello, dagli avvisi del bus
///   ([`EventBus::desks_changed`], che fanno rileggere lo specchio);
/// - l'istantanea della presenza (§10.3) si semina dalla copia in MongoDB,
///   legata al `seq` del bus preso prima della lettura (un evento arrivato
///   durante la lettura vince).
///
/// Un ricevitore del bus rimasto indietro rilegge da MongoDB interni,
/// postazioni e presenza (non ARI), al più ogni [`RESYNC_MIN`]: una
/// rilettura chiesta prima si fa allo scadere.
pub async fn run_extension_states<E: SharedCallEvent>(
    mongo: Arc<MongoContext>,
    bus: EventBus,
    endpoints: Arc<dyn EndpointSource>,
    mut calls: watch::Receiver<ActiveCalls>,
    mut events: UnboundedReceiver<E>,
    shutdown: impl Future<Output = ()>,
) {
    // Prima di ogni lettura: nessun cambio resta fra lettura e ascolto.
    let mut published = bus.subscribe();
    let mut desk_notices = bus.desk_notices();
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
    let mut resync = Throttle::default();
    tokio::pin!(shutdown);
    loop {
        let resync_wait = resync.wait();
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
            received = events.recv() => match received.as_ref().map(SharedCallEvent::event) {
                None => break,
                Some(CallEvent::Connected { .. }) => Step::Reload,
                Some(CallEvent::Event {
                    event: AriCallEvent::EndpointStateChange(endpoint),
                    ..
                }) => Step::Endpoint(endpoint.clone()),
                Some(CallEvent::Event {
                    event:
                        AriCallEvent::ChannelUserevent {
                            channel,
                            eventname,
                            userevent,
                        },
                    ..
                }) => match HotDeskEvent::from_userevent(eventname, userevent) {
                    Some(event) => Step::HotDesk(channel.name.clone(), event),
                    None => continue,
                },
                Some(_) => continue,
            },
            received = published.recv() => match received {
                Ok(event) => match dnd_of(&event) {
                    Some((tenant, extension, dnd)) => Step::Dnd(tenant, extension, dnd),
                    None => continue,
                },
                Err(RecvError::Lagged(_)) => match resync.request() {
                    true => Step::Resync,
                    false => continue,
                },
                // Il bus è di chi chiama: non si chiude mentre gira.
                Err(RecvError::Closed) => break,
            },
            received = desk_notices.recv() => match received {
                Ok(tenant) => Step::Desks(tenant),
                Err(RecvError::Lagged(_)) => match resync.request() {
                    true => Step::Resync,
                    false => continue,
                },
                Err(RecvError::Closed) => break,
            },
            () = resync_wait => {
                resync.fired();
                Step::Resync
            }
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
    /// Non disturbare di un interno da un `presence.changed`: tenant,
    /// interno, valore.
    Dnd(String, String, bool),
    /// `YggHotDesk` dal canale (nome) del telefono della postazione.
    HotDesk(String, HotDeskEvent),
    /// Postazioni del tenant cambiate dal pannello.
    Desks(String),
    /// Rilettura da MongoDB di tutti i tenant (ricevitore del bus rimasto
    /// indietro).
    Resync,
}

/// Limite di frequenza delle riletture chieste da un `Lagged`.
#[derive(Default)]
struct Throttle {
    /// Ultima rilettura fatta.
    last: Option<tokio::time::Instant>,
    /// Rilettura chiesta troppo presto: si fa a quest'istante.
    due: Option<tokio::time::Instant>,
}

impl Throttle {
    /// Una rilettura chiesta: `true` se si fa subito, altrimenti resta in
    /// attesa per lo scadere di [`RESYNC_MIN`].
    fn request(&mut self) -> bool {
        let now = tokio::time::Instant::now();
        match self.last {
            Some(last) if now < last + RESYNC_MIN => {
                self.due.get_or_insert(last + RESYNC_MIN);
                false
            }
            _ => {
                self.fired();
                true
            }
        }
    }

    /// La rilettura parte ora.
    fn fired(&mut self) {
        self.last = Some(tokio::time::Instant::now());
        self.due = None;
    }

    /// Finisce allo scadere di una rilettura in attesa; mai senza.
    fn wait(&self) -> impl Future<Output = ()> + use<> {
        let due = self.due;
        async move {
            match due {
                Some(at) => tokio::time::sleep_until(at).await,
                None => std::future::pending().await,
            }
        }
    }
}

/// Tenant, interno e non disturbare di un `presence.changed` pubblicato
/// con `dnd` fra i cambi.
fn dnd_of(event: &PublishedEvent) -> Option<(String, String, bool)> {
    if event.kind != PRESENCE_CHANGED {
        return None;
    }
    let envelope: serde_json::Value = serde_json::from_str(&event.full).ok()?;
    let data = envelope.get("data")?;
    let changed = data.get("changed")?.as_array()?;
    if !changed.iter().any(|c| c.as_str() == Some("dnd")) {
        return None;
    }
    Some((
        event.tenant.clone(),
        data.get("extension")?.as_str()?.to_string(),
        data.get("dnd")?.as_bool()?,
    ))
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
            Step::Dnd(tenant, extension, dnd) => {
                let changes = self.tracker.set_dnd(&tenant, &extension, dnd);
                self.publish(changes);
            }
            Step::HotDesk(channel, event) => {
                if let Some(tenant) = yggdrasil_ari::tenant_of(&channel, &self.slugs) {
                    let changes = self.tracker.hotdesk_event(&tenant, &event);
                    self.publish(changes);
                }
            }
            Step::Desks(tenant) => {
                if self.slugs.contains(&tenant) {
                    self.load_extensions(&tenant).await;
                }
            }
            Step::Resync => {
                for tenant in self.slugs.clone() {
                    self.load_extensions(&tenant).await;
                }
            }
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
            let changes = self.tracker.forget_tenant(&tenant);
            self.publish(changes);
            self.loaded.remove(&tenant);
        }
        // I canali attivi prima degli elenchi: un interno nuovo (o appena
        // seduto a una postazione) esce già con la sua attività, senza un
        // `idle` di passaggio.
        let current = calls.borrow().clone();
        let changes = self.tracker.set_calls(&current, &self.slugs);
        self.publish(changes);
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

    /// Rilegge di un tenant l'elenco degli interni (numero e nome; le
    /// postazioni a parte, con il loro occupante) e la copia della presenza.
    async fn load_extensions(&mut self, tenant: &str) {
        let Ok(slug) = TenantSlug::parse(tenant) else {
            return;
        };
        let db = self.mongo.tenant(&slug);
        // Prima della lettura: lega la semina della presenza.
        let read_seq = self.bus.seq();
        let read = tokio::time::timeout(EXTENSIONS_READ_TIMEOUT, async {
            let extensions = list_extensions(&db).await?;
            let presence = presence_store::list(&db, None, u32::MAX).await?;
            Ok::<_, yggdrasil_telephony::TelephonyError>((extensions, presence))
        })
        .await;
        let (extensions, presence) = match read {
            Ok(Ok(read)) => read,
            Ok(Err(_)) => {
                error!(
                    tenant,
                    "stato degli interni: elenco degli interni non letto"
                );
                return;
            }
            Err(_) => {
                error!(
                    tenant,
                    "stato degli interni: elenco degli interni non letto in tempo"
                );
                return;
            }
        };
        let (desks, users): (Vec<_>, Vec<_>) = extensions.into_iter().partition(|e| e.hot_desk);
        let numbers: HashSet<&str> = users.iter().map(|e| e.number.as_str()).collect();
        // Occupante valido: un interno di sole cifre che non è una
        // postazione (come lo specchio).
        let occupancy: BTreeMap<String, String> = desks
            .iter()
            .filter_map(|desk| {
                let occupant = desk.occupant.as_ref()?;
                (is_numeric_number(occupant) && numbers.contains(occupant.as_str()))
                    .then(|| (desk.number.clone(), occupant.clone()))
            })
            .collect();
        let presence: HashMap<String, PresenceDoc> = presence
            .into_iter()
            .map(|doc| (doc.extension.clone(), doc))
            .collect();
        let in_dnd: BTreeSet<String> = users
            .iter()
            .filter(|e| presence.get(&e.number).is_some_and(|doc| doc.dnd))
            .map(|e| e.number.clone())
            .collect();
        let seeds: Vec<PresenceStateData> = users
            .iter()
            .map(|e| {
                let doc = presence
                    .get(&e.number)
                    .cloned()
                    .unwrap_or_else(|| PresenceDoc::new(&e.number));
                PresenceStateData {
                    extension: e.number.clone(),
                    name: e.display_name.clone(),
                    dnd: doc.dnd,
                    status: doc.status,
                }
            })
            .collect();
        let mut changes = Vec::new();
        changes.extend(self.tracker.set_desk_numbers(
            tenant,
            desks.iter().map(|desk| desk.number.clone()).collect(),
        ));
        changes.extend(self.tracker.set_desks(tenant, occupancy));
        changes.extend(self.tracker.set_dnd_all(tenant, in_dnd));
        self.publish(changes);
        self.set_extensions(
            tenant,
            users
                .into_iter()
                .map(|e| (e.number, e.display_name))
                .collect(),
        );
        for seed in seeds {
            self.bus.update_snapshot(
                tenant,
                SnapshotChange::SeedPresence {
                    data: seed,
                    read_seq,
                },
            );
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
        let changes = last_per_extension(changes);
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
