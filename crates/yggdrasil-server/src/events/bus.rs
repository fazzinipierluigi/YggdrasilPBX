//! Bus degli eventi: un canale `broadcast` per tutte le connessioni, la
//! finestra di ripresa per tenant (ultimi [`REPLAY_MAX_EVENTS`] eventi e al
//! più quelli degli ultimi [`REPLAY_MAX_AGE`]), l'istantanea (chiamate aperte
//! stati degli interni e presenza per tenant), gli avvisi sulle credenziali
//! di un tenant, gli avvisi sulle postazioni occupate dal pannello e i
//! contatori delle connessioni del WebSocket. Vive in
//! `ServicesShared` (`state.services.events()`).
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
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use serde_json::Value;
use tokio::sync::broadcast;

use axum::extract::ws::Utf8Bytes;

use super::model::{ExtensionStateData, PresenceStateData};
use super::ws::Close;

/// Eventi tenuti per tenant per la ripresa.
pub const REPLAY_MAX_EVENTS: usize = 1000;
/// Età massima di un evento nella finestra di ripresa.
pub const REPLAY_MAX_AGE: Duration = Duration::from_secs(120);
/// Capacità del canale `broadcast` degli eventi: un ricevitore più indietro
/// di così perde eventi (`Lagged`).
pub const BROADCAST_CAPACITY: usize = 4096;
/// Capacità del canale degli avvisi sulle credenziali.
const NOTICE_CAPACITY: usize = 256;
/// Connessioni del WebSocket aperte al più con la stessa credenziale.
pub const MAX_CONNECTIONS_PER_CREDENTIAL: usize = 10;
/// Connessioni del WebSocket aperte al più nello stesso tenant.
pub const MAX_CONNECTIONS_PER_TENANT: usize = 200;
/// Connessioni senza credenziale in attesa del primo messaggio, in tutto il
/// processo.
pub const MAX_PENDING_CONNECTIONS: usize = 256;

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
    /// Tempo massimo di ogni scrittura sul socket: oltre, il client non
    /// legge e la connessione si abbandona senza chiusura.
    pub write: Duration,
    /// Silenzio dopo il quale la Web CTI manda `heartbeat` (spec Fase 4
    /// pezzo 11, §10.3).
    pub heartbeat: Duration,
    /// Finestra in cui la Web CTI unisce gli avvisi vicini in un solo
    /// `changed` (§10.3).
    pub coalesce: Duration,
}

impl Default for ProtocolTimings {
    fn default() -> Self {
        Self {
            auth: Duration::from_secs(10),
            ping: Duration::from_secs(30),
            idle: Duration::from_secs(75),
            recheck: Duration::from_secs(30),
            write: Duration::from_secs(10),
            heartbeat: Duration::from_secs(25),
            coalesce: Duration::from_millis(200),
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
    /// Toglie un interno (cancellato dal tenant, o diventato postazione):
    /// stato e presenza. Nessun evento, solo con
    /// [`EventBus::update_snapshot`].
    RemoveExtension(String),
    /// Mette o aggiorna la presenza di un interno (`presence.changed`).
    Presence(PresenceStateData),
    /// Presenza letta da MongoDB dal tracciatore degli interni, senza
    /// evento. `read_seq` è il `seq` del bus ([`EventBus::seq`]) preso prima
    /// della lettura: la presenza entra se l'interno non ne ha una o se
    /// l'ultimo evento applicato alla sua voce ha `seq` <= `read_seq` (la
    /// lettura lo contiene già); un `presence.changed` arrivato durante la
    /// lettura vince. Così una scrittura in MongoDB senza evento (restore
    /// del backup, interno ricreato) si riallinea alla rilettura seguente.
    SeedPresence {
        data: PresenceStateData,
        read_seq: u64,
    },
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

/// Inizio del messaggio del WebSocket che porta una busta:
/// `{"type":"event","event":<busta>}` (la forma di `ServerMessage::Event`).
const FRAME_PREFIX: &str = r#"{"type":"event","event":"#;

/// Busta serializzata di un evento, tenuta già dentro il messaggio del
/// WebSocket `{"type":"event","event":<busta>}`: tutte le connessioni
/// mandano lo stesso messaggio senza copiarlo ([`Envelope::frame`]), gli
/// altri leggono la busta (`Deref` a `str`).
#[derive(Clone, PartialEq, Eq)]
pub struct Envelope {
    frame: Utf8Bytes,
}

impl Envelope {
    /// Il messaggio del WebSocket con la busta.
    pub fn frame(&self) -> Utf8Bytes {
        self.frame.clone()
    }
}

impl From<&str> for Envelope {
    fn from(envelope: &str) -> Self {
        Envelope {
            frame: format!("{FRAME_PREFIX}{envelope}}}").into(),
        }
    }
}

impl From<String> for Envelope {
    fn from(envelope: String) -> Self {
        Envelope::from(envelope.as_str())
    }
}

impl std::ops::Deref for Envelope {
    type Target = str;

    fn deref(&self) -> &str {
        let frame = self.frame.as_str();
        frame
            .get(FRAME_PREFIX.len()..frame.len().saturating_sub(1))
            .unwrap_or_default()
    }
}

impl std::fmt::Debug for Envelope {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Debug::fmt(&**self, f)
    }
}

impl std::fmt::Display for Envelope {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self)
    }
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
    pub full: Envelope,
    /// Busta con `data` mascherato.
    pub masked: Envelope,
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
    /// Presenza degli interni, per numero.
    pub presence: Vec<PresenceStateData>,
}

#[derive(Default)]
struct TenantState {
    /// Finestra di ripresa: istante di pubblicazione ed evento.
    window: VecDeque<(Instant, Arc<PublishedEvent>)>,
    /// Chiamate aperte nell'ordine di apertura: id → (`full`, `masked`).
    calls: Vec<(String, (Value, Value))>,
    extensions: BTreeMap<String, ExtensionStateData>,
    /// Presenza per interno, con il `seq` dell'ultimo evento (o della
    /// lettura) che l'ha scritta.
    presence: BTreeMap<String, (u64, PresenceStateData)>,
}

impl TenantState {
    /// Applica `change`; `seq` è quello dell'evento che la porta (0 senza
    /// evento).
    fn apply(&mut self, change: SnapshotChange, seq: u64) {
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
                self.presence.remove(&extension);
            }
            SnapshotChange::Presence(data) => {
                self.presence.insert(data.extension.clone(), (seq, data));
            }
            SnapshotChange::SeedPresence { data, read_seq } => {
                match self.presence.get_mut(&data.extension) {
                    // Un evento arrivato durante la lettura vince.
                    Some((last, _)) if *last > read_seq => {}
                    _ => {
                        self.presence
                            .insert(data.extension.clone(), (read_seq, data));
                    }
                }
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

/// Connessioni aperte con una credenziale, per chiave e per tenant.
#[derive(Default)]
struct Connections {
    per_credential: HashMap<String, usize>,
    per_tenant: HashMap<String, usize>,
}

/// Toglie un posto da `map[key]`, e la voce quando arriva a zero.
fn release(map: &mut HashMap<String, usize>, key: &str) {
    if let Some(count) = map.get_mut(key) {
        *count = count.saturating_sub(1);
        if *count == 0 {
            map.remove(key);
        }
    }
}

/// Posto di una connessione con credenziale: lo libera il `Drop`.
#[must_use]
pub struct ConnectionGuard {
    bus: EventBus,
    tenant: String,
    credential_key: String,
}

impl Drop for ConnectionGuard {
    fn drop(&mut self) {
        let mut connections = self.bus.connections();
        release(&mut connections.per_credential, &self.credential_key);
        release(&mut connections.per_tenant, &self.tenant);
    }
}

/// Posto di una connessione in attesa del primo messaggio: lo libera il
/// `Drop`.
#[must_use]
pub struct PendingGuard {
    bus: EventBus,
}

impl Drop for PendingGuard {
    fn drop(&mut self) {
        self.bus.inner.pending.fetch_sub(1, Ordering::AcqRel);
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
    /// Tenant le cui postazioni sono cambiate dal pannello: il tracciatore
    /// degli interni rilegge lo specchio.
    desks: broadcast::Sender<String>,
    /// Tempi del protocollo del WebSocket (più brevi nei test).
    timings: Mutex<ProtocolTimings>,
    connections: Mutex<Connections>,
    /// Connessioni in attesa del primo messaggio.
    pending: AtomicUsize,
}

impl Default for Inner {
    fn default() -> Self {
        let boot = u64::try_from(now_ms()).unwrap_or(0);
        Self {
            boot,
            state: Mutex::new(State::default()),
            events: broadcast::channel(BROADCAST_CAPACITY).0,
            notices: broadcast::channel(NOTICE_CAPACITY).0,
            desks: broadcast::channel(NOTICE_CAPACITY).0,
            timings: Mutex::new(ProtocolTimings::default()),
            connections: Mutex::new(Connections::default()),
            pending: AtomicUsize::new(0),
        }
    }
}

/// Bus degli eventi, condiviso fra le fonti e le connessioni.
#[derive(Clone, Default)]
pub struct EventBus {
    inner: Arc<Inner>,
}

pub(crate) use crate::util::now_ms;

fn rfc3339(at_ms: i64) -> String {
    crate::api_v1::users::rfc3339(mongodb::bson::DateTime::from_millis(at_ms))
}

/// La busta ([`super::model::EventEnvelope`]) dopo `id`: `,"type":…,"at":…,"tenant":…,"data":…}`.
/// Si serializza fuori dal lucchetto del bus; sotto resta solo l'`id`
/// ([`envelope`]).
fn envelope_tail(kind: &str, at: &str, tenant: &str, data: &Value) -> String {
    #[derive(serde::Serialize)]
    struct Tail<'a> {
        #[serde(rename = "type")]
        kind: &'a str,
        at: &'a str,
        tenant: &'a str,
        data: &'a Value,
    }
    // Stringhe e `Value`: la serializzazione non può fallire.
    let object = serde_json::to_string(&Tail {
        kind,
        at,
        tenant,
        data,
    })
    .unwrap_or_default();
    tail_of(&object)
}

/// Un oggetto JSON `{…}` con la prima graffa sostituita da una virgola.
/// Una stringa che non apre un oggetto (anche vuota) dà una coda vuota, senza
/// panic.
fn tail_of(object: &str) -> String {
    match object.strip_prefix('{') {
        Some(rest) => format!(",{rest}"),
        None => String::new(),
    }
}

/// La busta con `id` e la coda di [`envelope_tail`], già nel messaggio del
/// WebSocket: gli stessi byte di `serde_json::to_string` della
/// [`super::model::EventEnvelope`].
fn envelope(id: &str, tail: &str) -> Envelope {
    let id = serde_json::to_string(id).unwrap_or_default();
    Envelope {
        frame: format!(r#"{FRAME_PREFIX}{{"id":{id}{tail}}}"#).into(),
    }
}

impl EventBus {
    fn state(&self) -> MutexGuard<'_, State> {
        crate::util::lock_unpoisoned(&self.inner.state)
    }

    /// Pubblica un evento: sotto un solo lucchetto applica la sua modifica
    /// dell'istantanea ([`TenantEvent::snapshot`]), lo mette nella finestra
    /// del suo tenant e lo manda a tutti i ricevitori, nell'ordine di `seq`.
    pub fn publish(&self, event: TenantEvent) -> Arc<PublishedEvent> {
        self.publish_at(event, Instant::now())
    }

    pub(crate) fn publish_at(&self, event: TenantEvent, now: Instant) -> Arc<PublishedEvent> {
        let TenantEvent {
            tenant,
            kind,
            at_ms,
            full,
            masked,
            snapshot,
        } = event;
        // Le due viste si serializzano prima del lucchetto: sotto restano
        // solo `seq`, `id` e la busta composta.
        let at = rfc3339(at_ms);
        let full_tail = envelope_tail(kind, &at, &tenant, &full);
        let masked_tail = envelope_tail(kind, &at, &tenant, &masked);
        let mut state = self.state();
        state.seq += 1;
        let seq = state.seq;
        let id = format!("{:x}-{seq}", self.inner.boot);
        let published = Arc::new(PublishedEvent {
            seq,
            full: envelope(&id, &full_tail),
            masked: envelope(&id, &masked_tail),
            id,
            tenant: tenant.clone(),
            kind,
        });
        let tenant = state.tenants.entry(tenant).or_default();
        tenant.apply(snapshot, seq);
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
            .apply(change, 0);
    }

    /// `seq` dell'ultimo evento pubblicato: preso prima di una lettura da
    /// MongoDB, lega la sua semina dell'istantanea
    /// ([`SnapshotChange::SeedPresence`]).
    pub fn seq(&self) -> u64 {
        self.state().seq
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
            presence: tenant
                .presence
                .values()
                .map(|(_, data)| data.clone())
                .collect(),
        }
    }

    /// ARI raggiungibile o no, senza copiare l'istantanea.
    pub fn available(&self) -> bool {
        self.state().available
    }

    /// Lo stato dell'interno `extension` del tenant nell'istantanea (lo
    /// stesso di [`super::extensions::ExtensionTracker::state_of`]). `None`
    /// se l'interno non c'è o se ARI non è raggiungibile (stato vecchio).
    pub fn extension_state(&self, tenant: &str, extension: &str) -> Option<ExtensionStateData> {
        let state = self.state();
        if !state.available {
            return None;
        }
        state
            .tenants
            .get(tenant)?
            .extensions
            .get(extension)
            .cloned()
    }

    /// Le postazioni del tenant sono cambiate fuori dal dialplan (accesso o
    /// uscita dal pannello): il tracciatore degli interni rilegge lo
    /// specchio `Extension::occupant`.
    pub fn desks_changed(&self, tenant: &str) {
        let _ = self.inner.desks.send(tenant.to_string());
    }

    /// Ricevitore degli avvisi sulle postazioni (slug del tenant).
    pub fn desk_notices(&self) -> broadcast::Receiver<String> {
        self.inner.desks.subscribe()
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

    fn connections(&self) -> MutexGuard<'_, Connections> {
        crate::util::lock_unpoisoned(&self.inner.connections)
    }

    /// Un posto per una connessione del WebSocket con la credenziale
    /// `credential_key` (`token:<id>` o `user:<user_id>`) nel tenant
    /// `tenant`: al più [`MAX_CONNECTIONS_PER_CREDENTIAL`] per credenziale e
    /// [`MAX_CONNECTIONS_PER_TENANT`] per tenant, altrimenti
    /// `too_many_connections`.
    pub fn try_connect(
        &self,
        tenant: &str,
        credential_key: &str,
    ) -> Result<ConnectionGuard, Close> {
        self.try_connect_limited(tenant, credential_key, MAX_CONNECTIONS_PER_CREDENTIAL)
    }

    /// Come [`EventBus::try_connect`], con un tetto per chiave scelto da chi
    /// chiama (la Web CTI ne ammette 5 per utente, chiave `cti:<user_id>`);
    /// il tetto per tenant resta quello di oggi.
    pub fn try_connect_limited(
        &self,
        tenant: &str,
        credential_key: &str,
        max_per_key: usize,
    ) -> Result<ConnectionGuard, Close> {
        let mut connections = self.connections();
        let by_credential = connections
            .per_credential
            .get(credential_key)
            .copied()
            .unwrap_or(0);
        let by_tenant = connections.per_tenant.get(tenant).copied().unwrap_or(0);
        if by_credential >= max_per_key || by_tenant >= MAX_CONNECTIONS_PER_TENANT {
            return Err(Close::TOO_MANY_CONNECTIONS);
        }
        *connections
            .per_credential
            .entry(credential_key.to_string())
            .or_default() += 1;
        *connections
            .per_tenant
            .entry(tenant.to_string())
            .or_default() += 1;
        Ok(ConnectionGuard {
            bus: self.clone(),
            tenant: tenant.to_string(),
            credential_key: credential_key.to_string(),
        })
    }

    /// Un posto per una connessione senza credenziale in attesa del primo
    /// messaggio: `None` oltre [`MAX_PENDING_CONNECTIONS`].
    pub fn try_pending(&self) -> Option<PendingGuard> {
        self.inner
            .pending
            .try_update(Ordering::AcqRel, Ordering::Acquire, |count| {
                (count < MAX_PENDING_CONNECTIONS).then_some(count + 1)
            })
            .ok()?;
        Some(PendingGuard { bus: self.clone() })
    }

    /// Tempi del protocollo per le connessioni che si aprono da ora.
    pub fn protocol_timings(&self) -> ProtocolTimings {
        *crate::util::lock_unpoisoned(&self.inner.timings)
    }

    /// Cambia i tempi del protocollo (i test li accorciano).
    pub fn set_protocol_timings(&self, timings: ProtocolTimings) {
        *crate::util::lock_unpoisoned(&self.inner.timings) = timings;
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::super::model::{ExtensionDevices, ExtensionStatus};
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

    /// La busta composta fuori dal lucchetto ha gli stessi byte della
    /// serializzazione di `EventEnvelope`, e il messaggio del WebSocket è
    /// quello di `ServerMessage::Event`.
    #[test]
    fn envelope_bytes_match_serde() {
        let data = json!({"n": 1, "name": "Nicolò \"D'Amico\"", "list": [1, null]});
        let id = "18f2a-7";
        let at = rfc3339(1_794_214_800_001);
        let expected = serde_json::to_string(&super::super::model::EventEnvelope {
            id: id.to_string(),
            kind: "call.started".to_string(),
            at: at.clone(),
            tenant: "acme".to_string(),
            data: data.clone(),
        })
        .unwrap();
        let built = envelope(id, &envelope_tail("call.started", &at, "acme", &data));
        assert_eq!(&*built, expected);
        assert_eq!(built.to_string(), expected);
        assert_eq!(
            built.frame().as_str(),
            format!(r#"{{"type":"event","event":{expected}}}"#)
        );
        assert_eq!(Envelope::from(expected.as_str()), built);
    }

    /// La coda di un oggetto sostituisce la graffa; una stringa vuota o che
    /// non apre un oggetto dà una coda vuota invece del panic.
    #[test]
    fn tail_of_empty_or_non_object_is_empty() {
        assert_eq!(tail_of(r#"{"a":1}"#), r#","a":1}"#);
        assert_eq!(tail_of(""), "");
        assert_eq!(tail_of("null"), "");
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

    /// Il tetto per chiave è quello passato; il tetto per tenant resta.
    #[test]
    fn try_connect_limited_caps_per_key() {
        let bus = EventBus::default();
        let guards: Vec<_> = (0..3)
            .map(|_| bus.try_connect_limited("acme", "cti:u1", 3).unwrap())
            .collect();
        assert_eq!(
            bus.try_connect_limited("acme", "cti:u1", 3).err(),
            Some(Close::TOO_MANY_CONNECTIONS)
        );
        // Un'altra chiave passa; la stessa con un tetto più alto pure.
        let _other = bus.try_connect_limited("acme", "cti:u2", 3).unwrap();
        let _higher = bus.try_connect_limited("acme", "cti:u1", 4).unwrap();
        // Liberato un posto, la chiave riparte.
        drop(guards);
        assert!(bus.try_connect_limited("acme", "cti:u1", 3).is_ok());
        // `try_connect` resta al tetto di oggi.
        let bus = EventBus::default();
        let _held: Vec<_> = (0..MAX_CONNECTIONS_PER_CREDENTIAL)
            .map(|_| bus.try_connect("acme", "user:1").unwrap())
            .collect();
        assert!(bus.try_connect("acme", "user:1").is_err());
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
            devices: ExtensionDevices {
                phone: true,
                browser: false,
            },
            status,
            ringing: false,
            dnd: false,
            desk: None,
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
            devices: ExtensionDevices {
                phone: false,
                browser: false,
            },
            status: ExtensionStatus::Offline,
            ringing: false,
            dnd: false,
            desk: None,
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
    fn presence_snapshot_seed_bound_to_seq() {
        use yggdrasil_telephony::presence::PresenceStatus;
        let bus = EventBus::default();
        let item = |name: &str, dnd: bool| PresenceStateData {
            extension: "101".to_string(),
            name: name.to_string(),
            dnd,
            status: PresenceStatus::Available,
        };
        let seed = |data, read_seq| SnapshotChange::SeedPresence { data, read_seq };
        change(&bus, "acme", SnapshotChange::Presence(item("Anna", true)));
        // Una lettura cominciata prima dell'evento non lo sovrascrive.
        let before = bus.seq() - 1;
        bus.update_snapshot("acme", seed(item("Anna", false), before));
        assert_eq!(bus.snapshot("acme").presence, [item("Anna", true)]);
        // Una lettura cominciata dopo lo contiene: vince, anche se MongoDB è
        // cambiato senza evento (restore del backup).
        let after = bus.seq();
        bus.update_snapshot("acme", seed(item("Anna B.", false), after));
        assert_eq!(bus.snapshot("acme").presence, [item("Anna B.", false)]);
        // Un evento sulla voce seminata vale di nuovo più di una lettura
        // vecchia.
        let stale = bus.seq();
        change(
            &bus,
            "acme",
            SnapshotChange::Presence(item("Anna B.", true)),
        );
        bus.update_snapshot("acme", seed(item("Anna B.", false), stale));
        assert_eq!(bus.snapshot("acme").presence, [item("Anna B.", true)]);
        // Senza presenza la lettura entra.
        bus.update_snapshot("beta", seed(item("Anna", false), 0));
        assert_eq!(bus.snapshot("beta").presence, [item("Anna", false)]);
        // L'interno tolto perde anche la presenza.
        bus.update_snapshot("acme", SnapshotChange::RemoveExtension("101".to_string()));
        assert!(bus.snapshot("acme").presence.is_empty());
    }

    #[test]
    fn extension_state_only_when_available() {
        let bus = EventBus::default();
        let state = ExtensionStateData {
            extension: "100".to_string(),
            name: "Mario".to_string(),
            registered: true,
            devices: ExtensionDevices {
                phone: true,
                browser: false,
            },
            status: ExtensionStatus::Idle,
            ringing: false,
            dnd: true,
            desk: None,
        };
        change(&bus, "acme", SnapshotChange::Extension(state.clone()));
        assert_eq!(bus.extension_state("acme", "100"), None);
        bus.set_available(true);
        assert_eq!(bus.extension_state("acme", "100"), Some(state));
        assert_eq!(bus.extension_state("acme", "101"), None);
        assert_eq!(bus.extension_state("beta", "100"), None);
    }

    #[test]
    fn desk_notices_received() {
        let bus = EventBus::default();
        bus.desks_changed("acme");
        let mut rx = bus.desk_notices();
        bus.desks_changed("acme-100");
        assert_eq!(rx.try_recv().unwrap(), "acme-100");
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn connection_limits_per_credential_and_tenant() {
        let bus = EventBus::default();
        let mut held: Vec<ConnectionGuard> = (0..MAX_CONNECTIONS_PER_CREDENTIAL)
            .map(|_| bus.try_connect("acme", "token:a").unwrap())
            .collect();
        assert_eq!(
            bus.try_connect("acme", "token:a").err(),
            Some(Close::TOO_MANY_CONNECTIONS)
        );
        // Un'altra credenziale e un altro tenant hanno i loro posti.
        held.push(bus.try_connect("acme", "user:u1").unwrap());
        held.push(bus.try_connect("acme-100", "token:b").unwrap());
        // Il `Drop` libera il posto.
        drop(held.remove(0));
        held.push(bus.try_connect("acme", "token:a").unwrap());
        drop(held);
        assert!(bus.connections().per_credential.is_empty());
        assert!(bus.connections().per_tenant.is_empty());

        let mut tenant = Vec::new();
        for n in 0..MAX_CONNECTIONS_PER_TENANT {
            tenant.push(bus.try_connect("acme", &format!("token:{n}")).unwrap());
        }
        assert_eq!(
            bus.try_connect("acme", "token:nuovo").err(),
            Some(Close::TOO_MANY_CONNECTIONS)
        );
        assert!(bus.try_connect("beta", "token:nuovo").is_ok());
    }

    #[test]
    fn pending_limit() {
        let bus = EventBus::default();
        let mut held: Vec<PendingGuard> = (0..MAX_PENDING_CONNECTIONS)
            .map(|_| bus.try_pending().unwrap())
            .collect();
        assert!(bus.try_pending().is_none());
        held.pop();
        held.push(bus.try_pending().unwrap());
        assert!(bus.try_pending().is_none());
        drop(held);
        assert_eq!(bus.inner.pending.load(Ordering::Acquire), 0);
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
