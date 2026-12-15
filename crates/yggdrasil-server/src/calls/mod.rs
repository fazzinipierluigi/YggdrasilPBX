//! Applicazione Stasis `yggdrasil-calls` (ADR-0005, ADR-0006): le chiamate
//! degli interni passano da un bridge `mixing` del server e da una gamba
//! `Local` che esegue lo stesso `Dial()` del dialplan; i comandi (click-to-call,
//! riaggancio, attesa, trasferimenti) agiscono sui canali e sui bridge del
//! server.
//!
//! - [`session`]: la macchina a stati pura di una chiamata, senza I/O.
//! - [`runner`]: esegue le azioni della sessione con [`ServicesAri`] e ne
//!   trasforma le risposte in ingressi; risolve le parti e risponde ai
//!   comandi; una sessione è un task.
//! - [`reconcile`]: la riconciliazione a ogni connessione del WebSocket
//!   (spec §8.4 del pezzo 4, §11.3 del pezzo 5).
//! - qui: il dispatcher [`run_calls`], il registro delle sessioni vive
//!   [`CallSessions`], il registro delle chiamate [`CallRegistry`] e la coda
//!   dei comandi ([`CallControlLink`]).
//!
//! Regole del dispatcher:
//! - `Start` con `args[0] = "leg"` è la gamba (o una consultazione): la
//!   sessione l'ha legata prima di crearla e non serve altro. Una gamba
//!   senza sessione (server ripartito fra la creazione e lo `StasisStart`)
//!   viene chiusa;
//! - `Start` con `args[0] = "c2c"` è il `;1` d'anello di un click-to-call
//!   che ha risposto: va alla sessione che lo ha legato; senza sessione si
//!   chiude (spec §11.3);
//! - ogni altro `Start` apre una sessione per il canale di chi chiama (gli
//!   argomenti sconosciuti li rifiuta la sessione, con il ripiego);
//! - `Transfer { channel, replaced }` lega `channel` alla sessione di
//!   `replaced` e le inoltra l'evento; senza sessione l'evento è ignorato
//!   (il bridge, se c'è, lo sistema la riconciliazione);
//! - `End`, `Destroyed`, `Answered` e `Progress` vanno alla sessione del
//!   canale: la fine di una parte arriva anche dal solo `StasisEnd` (prova
//!   del Task 1: dopo `StasisEnd` l'app non riceve più `ChannelDestroyed`);
//! - `Connected` avvia la riconciliazione in un task a parte, con attese
//!   crescenti da 1 s a 30 s finché non riesce; alla fine ogni sessione
//!   viva rilegge i suoi canali;
//! - un comando ([`ControlMessage::Command`]) va alla sessione della
//!   chiamata trovata nel registro per `linkedid` **e** tenant; altrimenti
//!   [`CommandError::NotFound`]. Un click-to-call
//!   ([`ControlMessage::Originate`]) apre una sessione nuova legata
//!   all'id `ygg-c2c-{k}` prima dell'originate.
//!
//! Log: solo id di canali, `linkedid`, slug, interni, stati e codici; mai
//! numeri esterni, nomi, CallerID o nomi di canale (contengono l'interno o
//! il numero chiamato).
//!
//! Vedi `docs/superpowers/specs/2026-12-10-phase4-stasis-calls-design.md` e
//! `docs/superpowers/specs/2026-12-10-phase4-call-commands-design.md`.

pub mod reconcile;
pub mod runner;
pub mod session;

use crate::call_services::ServicesAri;
use crate::services::astdb::AstDb;
use std::collections::HashMap;
use std::future::Future;
use std::sync::{Arc, Mutex, MutexGuard, RwLock};
use std::time::Duration;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio::sync::oneshot;
use yggdrasil_ari::{AriClient, StasisEvent, StasisMessage};
use yggdrasil_db::MongoContext;
use yggdrasil_telephony::config_gen::CALLS_APP;

pub use reconcile::{CallsReconcileReport, reconcile};
use session::{C2C_ARG, CallSession, Input, LEG_ARG, c2c_id};
pub use session::{Command, CommandError, ControlState, Side, TransferMode};

/// Attesa massima della risposta di una sessione a un comando (spec §9.5).
pub const REPLY_TIMEOUT: Duration = Duration::from_secs(5);
/// Validità di una richiesta dalla ricezione: un comando ancora in coda
/// oltre la scadenza si scarta senza eseguirlo (spec §9.5).
pub const REQUEST_TTL: Duration = Duration::from_secs(5);

/// Da dove viene una chiamata controllabile (spec §9.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CallOrigin {
    /// Chiamata del pezzo 4 (dal telefono o dal provider).
    Phone,
    /// Click-to-call dell'API.
    ClickToCall,
}

/// Una chiamata in un bridge del server (spec §8.5 del pezzo 4, §9.4 del
/// pezzo 5): registrata allo squillo (`answered: false`) e aggiornata a
/// ogni cambio di stato.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CallHandle {
    pub tenant: String,
    pub linkedid: String,
    pub bridge_id: String,
    pub caller_channel: String,
    pub leg_channel: String,
    pub answered: bool,
    pub origin: CallOrigin,
    pub state: ControlState,
    /// Interno che ha messo in attesa; `None` senza attesa.
    pub held_by: Option<String>,
    /// Destinazione e risposta della consultazione, solo in `Consulting`.
    pub consultation: Option<(String, bool)>,
}

/// Registro delle chiamate, per bridge; vive in `ServicesShared`
/// (`state.services.calls()`).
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

    /// Chiamata con il `linkedid` dato (solo per i test).
    #[cfg(any(test, feature = "test-fixtures"))]
    pub fn by_linkedid(&self, linkedid: &str) -> Option<CallHandle> {
        self.read()
            .values()
            .find(|call| call.linkedid == linkedid)
            .cloned()
    }

    /// Chiamata del tenant `tenant` con il `linkedid` dato: un `id` di un
    /// altro tenant (anche con uno slug che ne è il prefisso) non c'è.
    pub fn find(&self, tenant: &str, linkedid: &str) -> Option<CallHandle> {
        self.read()
            .values()
            .find(|call| call.tenant == tenant && call.linkedid == linkedid)
            .cloned()
    }

    /// Chiamata del bridge `bridge_id`.
    pub(crate) fn get(&self, bridge_id: &str) -> Option<CallHandle> {
        self.read().get(bridge_id).cloned()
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

    /// Registra (o riscrive) la chiamata: lo fa la sessione; pubblica per i
    /// test d'integrazione del servizio dei comandi.
    pub fn register(&self, call: CallHandle) {
        self.write().insert(call.bridge_id.clone(), call);
    }

    /// Toglie la chiamata del bridge `bridge_id`.
    pub fn unregister(&self, bridge_id: &str) {
        self.write().remove(bridge_id);
    }
}

/// Richiesta di un comando su una chiamata, per conto dell'interno
/// `extension` (`None`: nessun interno, per esempio un'applicazione con
/// ambito su tutto il tenant).
pub struct ControlRequest {
    pub tenant: String,
    /// `linkedid` della chiamata (l'`id` della v1).
    pub call_id: String,
    pub extension: Option<String>,
    pub command: Command,
    /// Oltre questo istante il comando si scarta senza eseguirlo.
    pub deadline: tokio::time::Instant,
    pub reply: oneshot::Sender<Result<(), CommandError>>,
}

/// Richiesta di un click-to-call dell'interno `extension` verso `to`; la
/// risposta è l'`id` della chiamata (`ygg-c2c-{k}`).
pub struct OriginateRequest {
    pub tenant: String,
    pub extension: String,
    pub to: String,
    pub deadline: tokio::time::Instant,
    pub reply: oneshot::Sender<Result<String, CommandError>>,
}

/// Messaggio della coda dei comandi.
pub enum ControlMessage {
    Command(ControlRequest),
    Originate(OriginateRequest),
}

/// Coda dei comandi verso il dispatcher di `yggdrasil-calls`
/// (`ServicesShared::call_control`).
#[derive(Clone)]
pub struct CallControlLink(UnboundedSender<ControlMessage>);

impl CallControlLink {
    pub fn new(sender: UnboundedSender<ControlMessage>) -> Self {
        Self(sender)
    }

    /// Consegna `message` al dispatcher; `Unavailable` se il dispatcher non
    /// c'è più.
    pub fn send(&self, message: ControlMessage) -> Result<(), CommandError> {
        self.0.send(message).map_err(|_| CommandError::Unavailable)
    }
}

/// Aspetta la risposta della sessione al più [`REPLY_TIMEOUT`]. Oltre,
/// `Err(None)`: il ricevitore resta a chi chiama per la risposta tardiva.
/// Una sessione sparita senza rispondere vale `Unavailable`.
pub async fn reply_within<T>(
    reply: &mut oneshot::Receiver<Result<T, CommandError>>,
) -> Result<T, Option<CommandError>> {
    match tokio::time::timeout(REPLY_TIMEOUT, reply).await {
        Ok(Ok(Ok(value))) => Ok(value),
        Ok(Ok(Err(error))) => Err(Some(error)),
        Ok(Err(_)) => Err(Some(CommandError::Unavailable)),
        Err(_) => Err(None),
    }
}

/// Evento consegnato a una sessione.
pub enum CallEvent {
    /// Evento di uno dei canali della sessione.
    Stasis(StasisEvent),
    /// Il WebSocket si è riconnesso e la riconciliazione è finita.
    Reconnected,
    /// Comando o click-to-call da eseguire.
    Control(Control),
}

/// Richiesta consegnata a una sessione.
pub enum Control {
    Command(ControlRequest),
    /// Click-to-call con l'id `ygg-c2c-{k}` già legato alla sessione.
    Originate {
        request: OriginateRequest,
        id: String,
    },
}

type Sender = UnboundedSender<CallEvent>;

/// Ciò che serve alle sessioni.
pub(crate) struct Shared {
    pub ari: Arc<dyn ServicesAri>,
    pub mongo: Arc<MongoContext>,
    pub registry: CallRegistry,
    /// AstDB per l'occupante di una postazione (risoluzione delle parti);
    /// `None` senza Asterisk.
    pub astdb: Option<Arc<dyn AstDb>>,
    /// Applicazione degli eventi (`ARI_APP`): i marcatori dei comandi le
    /// arrivano come `ChannelUserevent`.
    pub events_app: String,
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

    /// Apre la sessione di un click-to-call, legata a `id` prima
    /// dell'originate.
    fn open_click_to_call(&self, id: String, request: OriginateRequest) {
        let (sender, events) = unbounded_channel();
        self.bind(&id, &sender);
        let _ = sender.send(CallEvent::Control(Control::Originate { request, id }));
        tokio::spawn(runner::run_session(
            self.clone(),
            sender.downgrade(),
            CallSession::new(),
            None,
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

/// `{k}` di un click-to-call: 16 cifre esadecimali casuali.
fn click_to_call_key() -> String {
    let mut key = uuid::Uuid::new_v4().simple().to_string();
    key.truncate(16);
    key
}

/// Il dispatcher (vedi il commento del modulo): consegna gli eventi di
/// `yggdrasil-calls` e i comandi di `control` alle sessioni finché
/// `events` non si chiude o arriva `shutdown`. I marcatori dei comandi
/// vanno all'applicazione `events_app`.
#[allow(clippy::too_many_arguments)]
pub async fn run_calls(
    mongo: Arc<MongoContext>,
    ari: Arc<dyn ServicesAri>,
    astdb: Option<Arc<dyn AstDb>>,
    registry: CallRegistry,
    mut events: UnboundedReceiver<StasisMessage>,
    mut control: UnboundedReceiver<ControlMessage>,
    events_app: String,
    shutdown: impl Future<Output = ()>,
) {
    let sessions = CallSessions::new(Shared {
        ari: ari.clone(),
        mongo,
        registry: registry.clone(),
        astdb,
        events_app,
    });
    let mut reconciling: Option<tokio::task::JoinHandle<()>> = None;
    let mut control_open = true;
    tokio::pin!(shutdown);
    loop {
        let message = tokio::select! {
            () = &mut shutdown => break,
            request = control.recv(), if control_open => {
                match request {
                    Some(request) => dispatch_control(&sessions, &registry, request),
                    None => control_open = false,
                }
                continue;
            }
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
                    hang_up_later(&ari, channel);
                }
            }
            StasisEvent::Start { ref args, .. }
                if args.first().map(String::as_str) == Some(C2C_ARG) =>
            {
                if !sessions.send(&channel, CallEvent::Stasis(event)) {
                    tracing::warn!("chiamate: click-to-call {channel} senza sessione; chiuso");
                    hang_up_later(&ari, channel);
                }
            }
            StasisEvent::Start { args, .. } => {
                // L'id di un canale è il suo `uniqueid`; il nome (per
                // `tenant_of`) lo legge il runner al controllo del tenant.
                let start = Input::Start {
                    caller: channel.clone(),
                    uniqueid: channel.clone(),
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
            | StasisEvent::Answered { .. }
            | StasisEvent::Progress { .. }) => {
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

/// Chiude `channel` in un task a parte (solo un log se non riesce).
fn hang_up_later(ari: &Arc<dyn ServicesAri>, channel: String) {
    let ari = ari.clone();
    tokio::spawn(async move {
        if let Err(error) = ari.hangup(&channel).await {
            tracing::debug!("chiamate: {channel}: {}", error.without_url());
        }
    });
}

/// Consegna un comando alla sessione della sua chiamata, o apre la sessione
/// di un click-to-call. Una richiesta già scaduta si scarta.
fn dispatch_control(sessions: &CallSessions, registry: &CallRegistry, message: ControlMessage) {
    let now = tokio::time::Instant::now();
    match message {
        ControlMessage::Command(request) => {
            if request.deadline <= now {
                tracing::info!(
                    "chiamate: comando su {} scaduto in coda; scartato",
                    request.call_id
                );
                let _ = request.reply.send(Err(CommandError::Unavailable));
                return;
            }
            let Some(call) = registry.find(&request.tenant, &request.call_id) else {
                tracing::info!(
                    "chiamate: comando su {} (tenant {}): chiamata sconosciuta",
                    request.call_id,
                    request.tenant
                );
                let _ = request.reply.send(Err(CommandError::NotFound));
                return;
            };
            match sessions.get(&call.bridge_id) {
                Some(owner) => {
                    if let Err(error) = owner.send(CallEvent::Control(Control::Command(request)))
                        && let CallEvent::Control(Control::Command(request)) = error.0
                    {
                        let _ = request.reply.send(Err(CommandError::Unavailable));
                    }
                }
                None => {
                    tracing::info!(
                        "chiamate: {} registrata senza sessione viva",
                        call.bridge_id
                    );
                    let _ = request.reply.send(Err(CommandError::NotFound));
                }
            }
        }
        ControlMessage::Originate(request) => {
            if request.deadline <= now {
                tracing::info!("chiamate: click-to-call scaduto in coda; scartato");
                let _ = request.reply.send(Err(CommandError::Unavailable));
                return;
            }
            let id = c2c_id(&click_to_call_key());
            tracing::info!(
                "chiamate: click-to-call {id} (tenant {}, interno {})",
                request.tenant,
                request.extension
            );
            sessions.open_click_to_call(id, request);
        }
    }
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

/// Tiene connessa l'applicazione [`CALLS_APP`] e consegna i suoi eventi e
/// i comandi di `control` al dispatcher, fino a `shutdown`; i marcatori
/// vanno a `events_app`.
#[allow(clippy::too_many_arguments)]
pub async fn run_calls_app(
    ari: AriClient,
    ws_url: String,
    mongo: Arc<MongoContext>,
    registry: CallRegistry,
    astdb: Option<Arc<dyn AstDb>>,
    control: UnboundedReceiver<ControlMessage>,
    events_app: String,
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
        run_calls(
            mongo,
            calls,
            astdb,
            registry,
            receiver,
            control,
            events_app,
            std::future::pending()
        )
    );
}
