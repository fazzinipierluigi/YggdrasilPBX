//! Applicazione Stasis `yggdrasil-calls` (ADR-0005): le chiamate degli
//! interni passano da un bridge `mixing` del server e da una gamba `Local`
//! che esegue lo stesso `Dial()` del dialplan.
//!
//! - [`session`]: la macchina a stati pura di una chiamata, senza I/O.
//! - [`runner`]: esegue le azioni della sessione con [`ServicesAri`] e ne
//!   trasforma le risposte in ingressi; una sessione è un task.
//! - [`reconcile`]: la riconciliazione a ogni connessione del WebSocket
//!   (spec §8.4).
//! - qui: il dispatcher [`run_calls`], il registro delle sessioni vive
//!   [`CallSessions`] e il registro delle chiamate risposte
//!   [`CallRegistry`].
//!
//! Regole del dispatcher:
//! - `Start` con `args[0] = "leg"` è la gamba: la sessione di chi chiama
//!   l'ha legata prima di crearla e non serve altro. Una gamba senza
//!   sessione (server ripartito fra la creazione e lo `StasisStart`) viene
//!   chiusa;
//! - ogni altro `Start` apre una sessione per il canale di chi chiama (gli
//!   argomenti sconosciuti li rifiuta la sessione, con il ripiego);
//! - `Transfer { channel, replaced }` lega `channel` alla sessione di
//!   `replaced` e le inoltra l'evento; senza sessione l'evento è ignorato
//!   (il bridge, se c'è, lo sistema la riconciliazione);
//! - `End`, `Destroyed` e `Answered` vanno alla sessione del canale: la fine
//!   di una parte arriva anche dal solo `StasisEnd` (prova del Task 1:
//!   dopo `StasisEnd` l'app non riceve più `ChannelDestroyed`);
//! - `Connected` avvia la riconciliazione in un task a parte, con attese
//!   crescenti da 1 s a 30 s finché non riesce; alla fine ogni sessione
//!   viva rilegge i suoi canali.
//!
//! Log: solo id di canali, `linkedid`, slug, stati e codici; mai numeri,
//! nomi, CallerID o nomi di canale (contengono l'interno).
//!
//! Vedi `docs/superpowers/specs/2026-12-10-phase4-stasis-calls-design.md`.

pub mod reconcile;
pub mod runner;
pub mod session;

use crate::call_services::ServicesAri;
use std::collections::HashMap;
use std::future::Future;
use std::sync::{Arc, Mutex, MutexGuard, RwLock};
use std::time::Duration;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use yggdrasil_ari::{AriClient, StasisEvent, StasisMessage};
use yggdrasil_db::MongoContext;
use yggdrasil_telephony::config_gen::CALLS_APP;

pub use reconcile::{CallsReconcileReport, reconcile};
use session::{CallSession, Input, LEG_ARG};

/// Una chiamata risposta in un bridge del server (spec §8.5). Solo lettura
/// in questo pezzo.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CallHandle {
    pub tenant: String,
    pub linkedid: String,
    pub bridge_id: String,
    pub caller_channel: String,
    pub leg_channel: String,
    pub answered: bool,
}

/// Registro delle chiamate risposte, per bridge; vive in
/// `ServicesShared` (`state.services.calls()`).
#[derive(Clone, Default)]
pub struct CallRegistry(Arc<RwLock<HashMap<String, CallHandle>>>);

impl CallRegistry {
    /// Chiamate del tenant, in ordine di bridge.
    pub fn calls_of(&self, tenant: &str) -> Vec<CallHandle> {
        let mut calls: Vec<CallHandle> = self
            .read()
            .values()
            .filter(|call| call.tenant == tenant)
            .cloned()
            .collect();
        calls.sort_by(|a, b| a.bridge_id.cmp(&b.bridge_id));
        calls
    }

    /// Chiamata con il `linkedid` dato.
    pub fn by_linkedid(&self, linkedid: &str) -> Option<CallHandle> {
        self.read()
            .values()
            .find(|call| call.linkedid == linkedid)
            .cloned()
    }

    fn read(&self) -> std::sync::RwLockReadGuard<'_, HashMap<String, CallHandle>> {
        self.0
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn write(&self) -> std::sync::RwLockWriteGuard<'_, HashMap<String, CallHandle>> {
        self.0
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub(crate) fn register(&self, call: CallHandle) {
        self.write().insert(call.bridge_id.clone(), call);
    }

    pub(crate) fn unregister(&self, bridge_id: &str) {
        self.write().remove(bridge_id);
    }

    /// Canali della chiamata dopo un trasferimento; nulla se non è
    /// registrata.
    pub(crate) fn update_channels(&self, bridge_id: &str, caller: &str, leg: &str) {
        if let Some(call) = self.write().get_mut(bridge_id) {
            call.caller_channel = caller.to_string();
            call.leg_channel = leg.to_string();
        }
    }
}

/// Evento consegnato a una sessione.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CallEvent {
    /// Evento di uno dei canali della sessione.
    Stasis(StasisEvent),
    /// Il WebSocket si è riconnesso e la riconciliazione è finita.
    Reconnected,
}

type Sender = UnboundedSender<CallEvent>;

/// Ciò che serve alle sessioni.
pub(crate) struct Shared {
    pub ari: Arc<dyn ServicesAri>,
    pub mongo: Arc<MongoContext>,
    pub registry: CallRegistry,
}

/// Sessioni vive: canale (o bridge) → coda della sessione che lo possiede.
/// Una sessione lega chi chiama, la gamba prima di crearla, il bridge e i
/// canali entrati con un trasferimento.
#[derive(Clone)]
pub struct CallSessions {
    map: Arc<Mutex<HashMap<String, Sender>>>,
    shared: Arc<Shared>,
}

impl CallSessions {
    fn new(shared: Shared) -> Self {
        Self {
            map: Arc::default(),
            shared: Arc::new(shared),
        }
    }

    fn lock(&self) -> MutexGuard<'_, HashMap<String, Sender>> {
        // Nessuna sezione critica può lasciare la mappa a metà.
        self.map
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub(crate) fn shared(&self) -> &Shared {
        &self.shared
    }

    /// Una sessione viva possiede `key` (canale o bridge).
    pub fn is_live(&self, key: &str) -> bool {
        self.get(key).is_some()
    }

    fn get(&self, key: &str) -> Option<Sender> {
        self.lock()
            .get(key)
            .filter(|sender| !sender.is_closed())
            .cloned()
    }

    pub(crate) fn bind(&self, key: &str, sender: &Sender) {
        self.lock().insert(key.to_string(), sender.clone());
    }

    /// Scioglie i legami della sessione di `sender`, e solo i suoi: un
    /// canale può già essere di una sessione nuova (due `Dial` in fila).
    pub(crate) fn release(&self, sender: &Sender) {
        self.lock().retain(|_, owner| !owner.same_channel(sender));
    }

    fn send(&self, key: &str, event: CallEvent) -> bool {
        self.get(key)
            .is_some_and(|sender| sender.send(event).is_ok())
    }

    /// Una coda per ogni sessione viva.
    fn senders(&self) -> Vec<Sender> {
        let map = self.lock();
        let mut unique: Vec<Sender> = Vec::new();
        for sender in map.values() {
            if !sender.is_closed() && !unique.iter().any(|seen| seen.same_channel(sender)) {
                unique.push(sender.clone());
            }
        }
        unique
    }

    /// Apre la sessione di `caller` e le passa `start`.
    fn open(&self, caller: &str, start: Input) {
        let (sender, events) = unbounded_channel();
        self.bind(caller, &sender);
        tokio::spawn(runner::run_session(
            self.clone(),
            sender.downgrade(),
            CallSession::new(),
            Some(start),
            events,
        ));
    }

    /// Avvia una sessione ricostruita dalla riconciliazione (la chiamata è
    /// già nel registro).
    pub(crate) fn resume(&self, session: CallSession) {
        let (sender, events) = unbounded_channel();
        let bridge = session.bridge();
        for key in [session.caller(), session.leg(), bridge.as_str()] {
            self.bind(key, &sender);
        }
        tokio::spawn(runner::run_session(
            self.clone(),
            sender.downgrade(),
            session,
            None,
            events,
        ));
    }

    /// Toglie ogni legame: le sessioni senza più code escono.
    fn clear(&self) {
        self.lock().clear();
    }
}

/// Il dispatcher (vedi il commento del modulo): consegna gli eventi di
/// `yggdrasil-calls` alle sessioni finché `events` non si chiude o arriva
/// `shutdown`.
pub async fn run_calls(
    mongo: Arc<MongoContext>,
    ari: Arc<dyn ServicesAri>,
    registry: CallRegistry,
    mut events: UnboundedReceiver<StasisMessage>,
    shutdown: impl Future<Output = ()>,
) {
    let sessions = CallSessions::new(Shared {
        ari: ari.clone(),
        mongo,
        registry,
    });
    let mut reconciling: Option<tokio::task::JoinHandle<()>> = None;
    tokio::pin!(shutdown);
    loop {
        let message = tokio::select! {
            () = &mut shutdown => break,
            message = events.recv() => match message {
                Some(message) => message,
                None => break,
            },
        };
        let StasisMessage { channel, event } = message;
        match event {
            StasisEvent::Connected => {
                // Una riconnessione nuova prende il posto della
                // riconciliazione ancora in corso.
                if let Some(previous) = reconciling.take() {
                    previous.abort();
                }
                reconciling = Some(tokio::spawn(reconcile_until_done(sessions.clone())));
            }
            StasisEvent::Start { ref args, .. }
                if args.first().map(String::as_str) == Some(LEG_ARG) =>
            {
                if !sessions.is_live(&channel) {
                    tracing::warn!("chiamate: gamba {channel} senza sessione; chiusa");
                    let ari = ari.clone();
                    tokio::spawn(async move {
                        if let Err(error) = ari.hangup(&channel).await {
                            tracing::debug!("chiamate: gamba {channel}: {}", error.without_url());
                        }
                    });
                }
            }
            StasisEvent::Start { args, .. } => {
                // L'id di un canale è il suo `uniqueid`; il nome lo legge il
                // runner al controllo del tenant.
                let start = Input::Start {
                    caller: channel.clone(),
                    uniqueid: channel.clone(),
                    channel_name: String::new(),
                    args,
                };
                sessions.open(&channel, start);
            }
            StasisEvent::Transfer {
                channel: ref entered,
                ref replaced,
            } => match replaced.as_deref().and_then(|old| sessions.get(old)) {
                Some(owner) => {
                    sessions.bind(entered, &owner);
                    let _ = owner.send(CallEvent::Stasis(event));
                }
                None => tracing::debug!("chiamate: trasferimento di {entered} senza sessione"),
            },
            event @ (StasisEvent::End { .. }
            | StasisEvent::Destroyed { .. }
            | StasisEvent::Answered { .. }) => {
                sessions.send(&channel, CallEvent::Stasis(event));
            }
            _ => {}
        }
    }
    if let Some(running) = reconciling {
        running.abort();
    }
    sessions.clear();
}

/// Primo intervallo fra due tentativi di riconciliazione; raddoppia fino a
/// [`RECONCILE_RETRY_MAX`].
const RECONCILE_RETRY_START: Duration = Duration::from_secs(1);
const RECONCILE_RETRY_MAX: Duration = Duration::from_secs(30);

/// Riconcilia finché non riesce, con attese crescenti; alla fine ogni
/// sessione viva riceve [`CallEvent::Reconnected`].
async fn reconcile_until_done(sessions: CallSessions) {
    let mut wait = RECONCILE_RETRY_START;
    let ari = sessions.shared().ari.clone();
    let registry = sessions.shared().registry.clone();
    loop {
        match reconcile(ari.as_ref(), &registry, &sessions).await {
            Ok(report) => {
                tracing::info!(?report, "chiamate riconciliate");
                break;
            }
            Err(error) => {
                tracing::warn!(
                    "chiamate: riconciliazione non riuscita ({}); nuovo tentativo",
                    error.without_url()
                );
                tokio::time::sleep(wait).await;
                wait = (wait * 2).min(RECONCILE_RETRY_MAX);
            }
        }
    }
    for sender in sessions.senders() {
        let _ = sender.send(CallEvent::Reconnected);
    }
}

/// Tiene connessa l'applicazione [`CALLS_APP`] e consegna i suoi eventi al
/// dispatcher, fino a `shutdown`.
pub async fn run_calls_app(
    ari: AriClient,
    ws_url: String,
    mongo: Arc<MongoContext>,
    registry: CallRegistry,
    shutdown: impl Future<Output = ()> + Send + 'static,
) {
    let (sender, receiver) = unbounded_channel::<StasisMessage>();
    let stasis =
        yggdrasil_ari::run_stasis_app(ari.clone(), ws_url, CALLS_APP.to_string(), sender, shutdown);
    let calls: Arc<dyn ServicesAri> = Arc::new(ari);
    // Finita l'applicazione (spegnimento) il mittente cade e il dispatcher
    // esce.
    tokio::join!(
        stasis,
        run_calls(mongo, calls, registry, receiver, std::future::pending())
    );
}
