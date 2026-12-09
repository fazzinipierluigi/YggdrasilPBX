//! Bus degli eventi: un canale `broadcast` per tutte le connessioni, la
//! finestra di ripresa per tenant (ultimi [`REPLAY_MAX_EVENTS`] eventi e al
//! più quelli degli ultimi [`REPLAY_MAX_AGE`]), l'istantanea (chiamate aperte
//! e stati degli interni per tenant) e gli avvisi sulle credenziali di un
//! tenant. Vive in `ServicesShared` (`state.services.events()`).
//!
//! Ogni evento porta anche la sua modifica dell'istantanea
//! ([`SnapshotChange`]): il bus la applica e pubblica l'evento sotto lo stesso
//! lucchetto, così un'istantanea con `seq` = N contiene esattamente gli
//! effetti degli eventi fino a N (mai una chiamata aperta il cui
//! `call.ended` è già passato).
//!
//! Ogni evento arriva con le due viste già risolte (`full` con i numeri,
//! `masked` senza): il bus le chiude nella busta e le serializza una volta
//! sola, chi consegna sceglie la vista per connessione.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use serde_json::Value;
use tokio::sync::broadcast;

use super::model::{EventEnvelope, ExtensionStateData};

/// Eventi tenuti per tenant per la ripresa.
pub const REPLAY_MAX_EVENTS: usize = 1000;
/// Età massima di un evento nella finestra di ripresa.
pub const REPLAY_MAX_AGE: Duration = Duration::from_secs(120);
/// Capacità del canale `broadcast` degli eventi: un ricevitore più indietro
/// di così perde eventi (`Lagged`).
pub const BROADCAST_CAPACITY: usize = 4096;
/// Capacità del canale degli avvisi sulle credenziali.
const NOTICE_CAPACITY: usize = 256;

/// Tempi del protocollo del WebSocket degli eventi (spec §10.1, §10.4,
/// §10.6). Stanno nel bus perché i test li accorciano da qui.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProtocolTimings {
    /// Attesa del primo messaggio `auth`.
    pub auth: Duration,
    /// Intervallo dei ping del server.
    pub ping: Duration,
    /// Chiusura dopo questo tempo senza frame dal client.
    pub idle: Duration,
    /// Intervallo della rilettura della credenziale.
    pub recheck: Duration,
}

impl Default for ProtocolTimings {
    fn default() -> Self {
        Self {
            auth: Duration::from_secs(10),
            ping: Duration::from_secs(30),
            idle: Duration::from_secs(75),
            recheck: Duration::from_secs(30),
        }
    }
}

/// Modifica dell'istantanea del tenant che accompagna un evento.
#[derive(Debug, Clone, Default, PartialEq)]
pub enum SnapshotChange {
    /// Nessuna (per esempio un evento solo di passaggio).
    #[default]
    None,
    /// Mette o aggiorna una chiamata aperta: `data.call` nelle due viste
    /// (`call.*` diversi da `call.ended`).
    OpenCall {
        id: String,
        full: Value,
        masked: Value,
    },
    /// Toglie una chiamata (`call.ended`).
    EndCall { id: String },
    /// Mette o aggiorna lo stato di un interno (`extension.state`).
    Extension(ExtensionStateData),
    /// Toglie un interno (cancellato dal tenant): nessun evento, solo con
    /// [`EventBus::update_snapshot`].
    RemoveExtension(String),
}

/// Evento di un tenant con le due viste dei dati.
#[derive(Debug, Clone)]
pub struct TenantEvent {
    /// Slug del tenant.
    pub tenant: String,
    /// Tipo del catalogo.
    pub kind: &'static str,
    /// Istante dell'evento in millisecondi Unix.
    pub at_ms: i64,
    /// `data` con i numeri in chiaro (`PersonalData: Lettura`).
    pub full: Value,
    /// `data` mascherato come nello storico.
    pub masked: Value,
    /// Effetto sull'istantanea, applicato insieme alla pubblicazione.
    pub snapshot: SnapshotChange,
}

/// Evento pubblicato: le due buste già serializzate.
#[derive(Debug)]
pub struct PublishedEvent {
    /// Numero progressivo nel processo.
    pub seq: u64,
    /// `id` della busta (`<boot in esadecimale>-<seq>`).
    pub id: String,
    pub tenant: String,
    pub kind: &'static str,
    /// Busta con `data` in chiaro.
    pub full: Arc<str>,
    /// Busta con `data` mascherato.
    pub masked: Arc<str>,
}

/// Istantanea di un tenant.
#[derive(Debug, Clone, Default)]
pub struct Snapshot {
    /// `seq` dell'ultimo evento pubblicato quando l'istantanea è stata letta:
    /// gli eventi fino a questo sono già nell'istantanea.
    pub seq: u64,
    /// ARI raggiungibile: senza, chiamate e stati possono essere vecchi.
    pub available: bool,
    /// Chiamate aperte, nell'ordine di apertura: (`full`, `masked`).
    pub calls: Vec<(Value, Value)>,
    /// Stati degli interni, per numero.
    pub extensions: Vec<ExtensionStateData>,
}

#[derive(Default)]
struct TenantState {
    /// Finestra di ripresa: istante di pubblicazione ed evento.
    window: VecDeque<(Instant, Arc<PublishedEvent>)>,
    /// Chiamate aperte nell'ordine di apertura: id → (`full`, `masked`).
    calls: Vec<(String, (Value, Value))>,
    extensions: BTreeMap<String, ExtensionStateData>,
}

impl TenantState {
    fn apply(&mut self, change: SnapshotChange) {
        match change {
            SnapshotChange::None => {}
            SnapshotChange::OpenCall { id, full, masked } => {
                match self.calls.iter_mut().find(|(open, _)| *open == id) {
                    Some((_, views)) => *views = (full, masked),
                    None => self.calls.push((id, (full, masked))),
                }
            }
            SnapshotChange::EndCall { id } => self.calls.retain(|(open, _)| *open != id),
            SnapshotChange::Extension(data) => {
                self.extensions.insert(data.extension.clone(), data);
            }
            SnapshotChange::RemoveExtension(extension) => {
                self.extensions.remove(&extension);
            }
        }
    }

    fn prune(&mut self, now: Instant) {
        while self.window.len() > REPLAY_MAX_EVENTS {
            self.window.pop_front();
        }
        while self
            .window
            .front()
            .is_some_and(|(at, _)| now.saturating_duration_since(*at) > REPLAY_MAX_AGE)
        {
            self.window.pop_front();
        }
    }
}

#[derive(Default)]
struct State {
    seq: u64,
    available: bool,
    tenants: HashMap<String, TenantState>,
}

struct Inner {
    /// Millisecondi Unix della nascita del bus: distingue gli id di un
    /// processo da quelli del precedente.
    boot: u64,
    state: Mutex<State>,
    events: broadcast::Sender<Arc<PublishedEvent>>,
    notices: broadcast::Sender<String>,
    /// Tempi del protocollo del WebSocket (più brevi nei test).
    timings: Mutex<ProtocolTimings>,
}

impl Default for Inner {
    fn default() -> Self {
        let boot = u64::try_from(now_ms()).unwrap_or(0);
        Self {
            boot,
            state: Mutex::new(State::default()),
            events: broadcast::channel(BROADCAST_CAPACITY).0,
            notices: broadcast::channel(NOTICE_CAPACITY).0,
            timings: Mutex::new(ProtocolTimings::default()),
        }
    }
}

/// Bus degli eventi, condiviso fra le fonti e le connessioni.
#[derive(Clone, Default)]
pub struct EventBus {
    inner: Arc<Inner>,
}

/// Istante attuale in millisecondi Unix.
pub(crate) fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

fn rfc3339(at_ms: i64) -> String {
    mongodb::bson::DateTime::from_millis(at_ms)
        .try_to_rfc3339_string()
        .unwrap_or_default()
}

fn envelope(id: &str, event: &TenantEvent, at: &str, data: Value) -> Arc<str> {
    let envelope = EventEnvelope {
        id: id.to_string(),
        kind: event.kind.to_string(),
        at: at.to_string(),
        tenant: event.tenant.clone(),
        data,
    };
    // Stringhe e `Value`: la serializzazione non può fallire.
    serde_json::to_string(&envelope).unwrap_or_default().into()
}

impl EventBus {
    fn state(&self) -> MutexGuard<'_, State> {
        self.inner
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Pubblica un evento: sotto un solo lucchetto applica la sua modifica
    /// dell'istantanea ([`TenantEvent::snapshot`]), lo mette nella finestra
    /// del suo tenant e lo manda a tutti i ricevitori, nell'ordine di `seq`.
    pub fn publish(&self, event: TenantEvent) -> Arc<PublishedEvent> {
        self.publish_at(event, Instant::now())
    }

    pub(crate) fn publish_at(&self, event: TenantEvent, now: Instant) -> Arc<PublishedEvent> {
        let mut state = self.state();
        state.seq += 1;
        let seq = state.seq;
        let id = format!("{:x}-{seq}", self.inner.boot);
        let at = rfc3339(event.at_ms);
        let full = envelope(&id, &event, &at, event.full.clone());
        let masked = envelope(&id, &event, &at, event.masked.clone());
        let published = Arc::new(PublishedEvent {
            seq,
            id,
            tenant: event.tenant.clone(),
            kind: event.kind,
            full,
            masked,
        });
        let tenant = state.tenants.entry(event.tenant).or_default();
        tenant.apply(event.snapshot);
        tenant.window.push_back((now, published.clone()));
        tenant.prune(now);
        // Sotto il lucchetto: i ricevitori vedono gli eventi in ordine di
        // `seq`. Nessun ricevitore non è un errore.
        let _ = self.inner.events.send(published.clone());
        published
    }

    /// Ricevitore di tutti gli eventi pubblicati da ora (di ogni tenant: il
    /// filtro è di chi consegna).
    pub fn subscribe(&self) -> broadcast::Receiver<Arc<PublishedEvent>> {
        self.inner.events.subscribe()
    }

    /// Gli eventi del tenant pubblicati dopo quello con `id`, in ordine.
    /// `None` se `id` non è nella finestra del tenant: troppo vecchio,
    /// di un processo precedente, inventato o di un altro tenant.
    pub fn replay_after(&self, tenant: &str, id: &str) -> Option<Vec<Arc<PublishedEvent>>> {
        self.replay_after_at(tenant, id, Instant::now())
    }

    pub(crate) fn replay_after_at(
        &self,
        tenant: &str,
        id: &str,
        now: Instant,
    ) -> Option<Vec<Arc<PublishedEvent>>> {
        let mut state = self.state();
        let window = state.tenants.get_mut(tenant)?;
        window.prune(now);
        let position = window.window.iter().position(|(_, e)| e.id == id)?;
        Some(
            window
                .window
                .iter()
                .skip(position + 1)
                .map(|(_, e)| e.clone())
                .collect(),
        )
    }

    /// Modifica dell'istantanea senza evento: solo per quello che non ha un
    /// evento da annunciare (interno tolto, nome cambiato, interno nuovo
    /// ancora `offline`; chiamata assorbita da un'altra o il cui
    /// `call.ended` è andato perso). Non avanza `seq`: nessun evento da
    /// coprire.
    /// Ogni modifica che accompagna un evento passa da [`EventBus::publish`].
    pub fn update_snapshot(&self, tenant: &str, change: SnapshotChange) {
        self.state()
            .tenants
            .entry(tenant.to_string())
            .or_default()
            .apply(change);
    }

    /// ARI raggiungibile o no (`snapshot.available`).
    pub fn set_available(&self, available: bool) {
        self.state().available = available;
    }

    /// Istantanea del tenant: chiamate aperte (le due viste) e stati degli
    /// interni.
    pub fn snapshot(&self, tenant: &str) -> Snapshot {
        let state = self.state();
        let available = state.available;
        let seq = state.seq;
        let Some(tenant) = state.tenants.get(tenant) else {
            return Snapshot {
                seq,
                available,
                ..Snapshot::default()
            };
        };
        Snapshot {
            seq,
            available,
            calls: tenant
                .calls
                .iter()
                .map(|(_, views)| views.clone())
                .collect(),
            extensions: tenant.extensions.values().cloned().collect(),
        }
    }

    /// Le credenziali del tenant sono cambiate (revoca, aggiornamento,
    /// sospensione o cancellazione di un'applicazione): le connessioni del
    /// tenant le rileggono subito.
    pub fn credentials_changed(&self, tenant: &str) {
        let _ = self.inner.notices.send(tenant.to_string());
    }

    /// Ricevitore degli avvisi sulle credenziali (slug del tenant).
    pub fn credential_notices(&self) -> broadcast::Receiver<String> {
        self.inner.notices.subscribe()
    }

    /// Tempi del protocollo per le connessioni che si aprono da ora.
    pub fn protocol_timings(&self) -> ProtocolTimings {
        *self
            .inner
            .timings
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Cambia i tempi del protocollo (i test li accorciano).
    pub fn set_protocol_timings(&self, timings: ProtocolTimings) {
        *self
            .inner
            .timings
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = timings;
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::super::model::ExtensionStatus;
    use super::*;

    fn event(tenant: &str, n: i64) -> TenantEvent {
        TenantEvent {
            tenant: tenant.to_string(),
            kind: "call.started",
            at_ms: 1_794_214_800_000 + n,
            full: json!({"n": n, "number": "+39 02 1234567"}),
            masked: json!({"n": n, "number": "+39 02 •••••67"}),
            snapshot: SnapshotChange::None,
        }
    }

    /// Evento di `tenant` che porta solo la modifica `change`.
    fn change(bus: &EventBus, tenant: &str, change: SnapshotChange) -> Arc<PublishedEvent> {
        bus.publish(TenantEvent {
            snapshot: change,
            ..event(tenant, 0)
        })
    }

    fn open(id: &str, full: Value, masked: Value) -> SnapshotChange {
        SnapshotChange::OpenCall {
            id: id.to_string(),
            full,
            masked,
        }
    }

    fn ids(events: &[Arc<PublishedEvent>]) -> Vec<&str> {
        events.iter().map(|e| e.id.as_str()).collect()
    }

    #[test]
    fn ids_increase_and_carry_boot() {
        let bus = EventBus::default();
        let mut rx = bus.subscribe();
        let a = bus.publish(event("acme", 1));
        let b = bus.publish(event("beta", 2));
        assert_eq!(b.seq, a.seq + 1);
        let boot = format!("{:x}", bus.inner.boot);
        assert_eq!(a.id, format!("{boot}-{}", a.seq));
        assert_eq!(b.id, format!("{boot}-{}", b.seq));
        assert_eq!(rx.try_recv().unwrap().id, a.id);
        assert_eq!(rx.try_recv().unwrap().id, b.id);

        let full: Value = serde_json::from_str(&a.full).unwrap();
        assert_eq!(
            full,
            json!({
                "id": a.id, "type": "call.started", "at": "2026-11-09T09:00:00.001Z",
                "tenant": "acme", "data": {"n": 1, "number": "+39 02 1234567"}
            })
        );
        let masked: Value = serde_json::from_str(&a.masked).unwrap();
        assert_eq!(masked["data"]["number"], "+39 02 •••••67");
        assert_eq!(masked["id"], full["id"]);
        assert_eq!((a.tenant.as_str(), a.kind), ("acme", "call.started"));

        // Un bus nuovo (un altro processo) non riconosce gli id del primo.
        let other = EventBus::default();
        assert!(other.replay_after("acme", &a.id).is_none());
    }

    #[test]
    fn replay_after_within_window() {
        let bus = EventBus::default();
        let a1 = bus.publish(event("acme", 1));
        let _b1 = bus.publish(event("acme-100", 2));
        let a2 = bus.publish(event("acme", 3));
        let a3 = bus.publish(event("acme", 4));
        let replay = bus.replay_after("acme", &a1.id).unwrap();
        assert_eq!(ids(&replay), [a2.id.as_str(), a3.id.as_str()]);
        assert!(bus.replay_after("acme", &a3.id).unwrap().is_empty());
    }

    #[test]
    fn replay_none_when_pruned_by_count_or_age() {
        let bus = EventBus::default();
        let t0 = Instant::now();
        let first = bus.publish_at(event("acme", 0), t0);
        let mut second = None;
        for n in 1..=REPLAY_MAX_EVENTS as i64 {
            let e = bus.publish_at(event("acme", n), t0);
            second.get_or_insert(e);
        }
        let second = second.unwrap();
        assert!(bus.replay_after_at("acme", &first.id, t0).is_none());
        assert_eq!(
            bus.replay_after_at("acme", &second.id, t0).unwrap().len(),
            REPLAY_MAX_EVENTS - 1
        );

        let bus = EventBus::default();
        let old = bus.publish_at(event("acme", 1), t0);
        let newer = bus.publish_at(event("acme", 2), t0 + Duration::from_secs(1));
        let later = t0 + Duration::from_secs(121);
        assert!(bus.replay_after_at("acme", &old.id, later).is_none());
        assert!(
            bus.replay_after_at("acme", &newer.id, later)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn replay_none_for_other_tenant_or_unknown_id() {
        let bus = EventBus::default();
        let a = bus.publish(event("acme", 1));
        let _b = bus.publish(event("acme-100", 2));
        assert!(bus.replay_after("acme-100", &a.id).is_none());
        assert!(bus.replay_after("beta", &a.id).is_none());
        assert!(bus.replay_after("acme", "nessuno-1").is_none());
        assert!(bus.replay_after("acme", "").is_none());
    }

    #[test]
    fn snapshot_seq_covers_published_events() {
        let bus = EventBus::default();
        assert_eq!(bus.snapshot("acme").seq, 0);
        bus.publish(event("altro", 1));
        let last = bus.publish(event("acme", 2));
        assert_eq!(bus.snapshot("acme").seq, last.seq);
        assert_eq!(bus.snapshot("nessuno").seq, last.seq);
    }

    /// Un solo pubblicatore apre e chiude le chiamate una dopo l'altra
    /// (`call.started` con `seq` dispari, `call.ended` con il pari
    /// successivo) mentre un altro thread legge istantanee: ognuna contiene
    /// esattamente gli effetti degli eventi fino al suo `seq`, quindi mai una
    /// chiamata il cui `call.ended` è già pubblicato (e già scartato da chi
    /// riceve dopo l'istantanea).
    #[test]
    fn snapshot_and_publish_are_atomic() {
        const CALLS: u64 = 5000;
        let bus = EventBus::default();
        let publisher = {
            let bus = bus.clone();
            std::thread::spawn(move || {
                for n in 0..CALLS {
                    let id = format!("{n}");
                    let started = change(&bus, "acme", open(&id, json!({}), json!({})));
                    assert_eq!(started.seq, 2 * n + 1);
                    change(&bus, "acme", SnapshotChange::EndCall { id });
                }
            })
        };
        let mut checked = 0u64;
        loop {
            let snap = bus.snapshot("acme");
            let expected = usize::from(snap.seq % 2 == 1);
            assert_eq!(snap.calls.len(), expected, "seq {}", snap.seq);
            checked += 1;
            if snap.seq == 2 * CALLS {
                break;
            }
        }
        publisher.join().unwrap();
        assert!(checked > 0);
    }

    #[test]
    fn protocol_timings_are_replaceable() {
        let bus = EventBus::default();
        assert_eq!(bus.protocol_timings(), ProtocolTimings::default());
        let short = ProtocolTimings {
            auth: Duration::from_millis(5),
            ..ProtocolTimings::default()
        };
        bus.clone().set_protocol_timings(short);
        assert_eq!(bus.protocol_timings(), short);
    }

    #[test]
    fn snapshot_tracks_open_calls_and_states() {
        let bus = EventBus::default();
        let empty = bus.snapshot("acme");
        assert!(!empty.available && empty.calls.is_empty() && empty.extensions.is_empty());

        bus.set_available(true);
        change(
            &bus,
            "acme",
            open("1.1", json!({"id": "1.1"}), json!({"id": "1.1", "m": true})),
        );
        change(
            &bus,
            "acme",
            open("2.1", json!({"id": "2.1"}), json!({"id": "2.1"})),
        );
        change(
            &bus,
            "acme-100",
            open("3.1", json!({"id": "3.1"}), json!({"id": "3.1"})),
        );
        change(
            &bus,
            "acme",
            open("1.1", json!({"id": "1.1", "v": 2}), json!({"id": "1.1"})),
        );
        let state = |n: &str, status| ExtensionStateData {
            extension: n.to_string(),
            name: format!("Interno {n}"),
            registered: true,
            status,
            ringing: false,
        };
        for (n, status) in [
            ("101", ExtensionStatus::Idle),
            ("100", ExtensionStatus::Idle),
            ("101", ExtensionStatus::Busy),
        ] {
            change(&bus, "acme", SnapshotChange::Extension(state(n, status)));
        }

        let snap = bus.snapshot("acme");
        assert!(snap.available);
        assert_eq!(
            snap.calls,
            [
                (json!({"id": "1.1", "v": 2}), json!({"id": "1.1"})),
                (json!({"id": "2.1"}), json!({"id": "2.1"})),
            ]
        );
        assert_eq!(
            snap.extensions,
            [
                state("100", ExtensionStatus::Idle),
                state("101", ExtensionStatus::Busy)
            ]
        );

        let end = |id: &str| SnapshotChange::EndCall { id: id.to_string() };
        change(&bus, "acme", end("1.1"));
        change(&bus, "nessuno", end("1.1"));
        let snap = bus.snapshot("acme");
        assert_eq!(snap.calls, [(json!({"id": "2.1"}), json!({"id": "2.1"}))]);
        assert_eq!(bus.snapshot("acme-100").calls.len(), 1);
        assert!(bus.snapshot("acme-100").extensions.is_empty());
        bus.set_available(false);
        assert!(!bus.snapshot("acme").available);
    }

    #[test]
    fn update_snapshot_without_event() {
        let bus = EventBus::default();
        let mut rx = bus.subscribe();
        let state = ExtensionStateData {
            extension: "100".to_string(),
            name: "Mario".to_string(),
            registered: false,
            status: ExtensionStatus::Offline,
            ringing: false,
        };
        bus.update_snapshot("acme", SnapshotChange::Extension(state.clone()));
        let snap = bus.snapshot("acme");
        assert_eq!(snap.extensions, [state]);
        assert_eq!(snap.seq, 0);
        bus.update_snapshot("acme", SnapshotChange::RemoveExtension("100".to_string()));
        bus.update_snapshot(
            "acme-100",
            SnapshotChange::RemoveExtension("100".to_string()),
        );
        assert!(bus.snapshot("acme").extensions.is_empty());
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn credentials_notice_received() {
        let bus = EventBus::default();
        // Nessun ricevitore: nessun errore.
        bus.credentials_changed("acme");
        let mut rx = bus.credential_notices();
        let clone = bus.clone();
        clone.credentials_changed("acme-100");
        assert_eq!(rx.try_recv().unwrap(), "acme-100");
        assert!(rx.try_recv().is_err());
    }
}
