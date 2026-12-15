//! Applicazione ARI `yggdrasil-services` ([`SERVICES_APP`]): i servizi di
//! chiamata che passano da Stasis (parcheggio, paging, filtro segretaria e
//! sale di conferenza, [`conference`]). Vedi
//! `docs/superpowers/specs/2026-11-24-phase2-call-services-design.md`, §1-§3,
//! e la prova su Asterisk reale `docs/progress/tasks/2026-11-24-prova-ari-servizi.md`.
//!
//! Il **dispatcher** ([`run_services`]) riceve gli eventi dell'applicazione e
//! li consegna alle **sessioni**. Una sessione è un task con la sua coda di
//! [`SessionEvent`]; il registro [`Sessions`] lega ogni canale alla coda
//! della sessione che lo possiede, e una sessione può possedere più canali
//! (le due parti di una conversazione ripresa, il canale entrato al posto di
//! una consultazione). Regole del dispatcher:
//! - `Start` apre una sessione ([`Session::open`], legata al canale prima di
//!   avviare il task, così nessun evento va perso) e la passa a [`dispatch`],
//!   che sceglie il servizio da `args[0]`;
//! - `Start` di un telefono chiamato dal paging (`args[0]` è
//!   [`paging::PAGE_MEMBER_ARG`]) non apre una sessione: va alla sessione
//!   dell'annuncio, che ha legato l'id del canale prima di chiamarlo. Senza
//!   sessione (annuncio finito, o canale che l'annuncio non ha chiamato) il
//!   telefono è chiuso;
//! - `Transfer { channel, replaced }` lega il canale nuovo alla sessione del
//!   canale sostituito e le inoltra l'evento: il canale nuovo entra con
//!   `args` vuoti, quindi servizio, tenant e slot vengono solo dalla
//!   sessione (vincolo 2 della prova). Senza sessione il canale va al suo
//!   ramo di riserva ([`to_fallback`]);
//! - `End` arriva alla sessione e scioglie il legame del canale;
//! - `RecordingFinished` o `RecordingFailed` senza canale (la registrazione
//!   di un bridge) va alle sale di conferenza
//!   ([`conference::recording_finished`]);
//! - `Connected` (a ogni connessione del WebSocket) riconcilia con Asterisk
//!   ([`reconcile::reconcile`]) in un task a parte, senza fermare gli
//!   eventi, e riprova con attese crescenti finché non riesce (una
//!   connessione nuova prende il posto del task ancora in corso). La
//!   modalità avvio vale fino alla prima riconciliazione riuscita; alla fine
//!   ogni sessione riceve [`SessionEvent::Reconnected`].
//!
//! Il tenant di una sessione viene solo dagli argomenti di `Stasis()`
//! scritti dal dialplan generato ([`tenant_db`]): argomenti non validi
//! mandano il canale alla sua riserva. Nessun log riporta numeri di telefono.
//!
//! Per collegare un servizio nuovo basta un ramo in [`dispatch`]
//! con una funzione `async fn(Session, &[String])`, che usa
//! [`Session::next`] per gli eventi e [`Session::bind`] per i canali che
//! crea; [`SessionEvent::Reconnected`] gli dice che la connessione è
//! tornata (il paging in corso si chiude).

pub mod conference;
pub mod filter;
pub mod paging;
pub mod parking;
pub mod reconcile;

use crate::recordings::RecordingPaths;
use crate::services::ServiceError;
use crate::sound_recorder::AriFuture;
use mongodb::Database;
use std::collections::{BTreeMap, HashMap};
use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use yggdrasil_ari::{
    AppCreate, AppOriginate, AriBridge, AriChannel, AriClient, MuteDirection, StasisEvent,
    StasisMessage,
};
use yggdrasil_db::{MongoContext, TenantSlug, TenantStatus};
use yggdrasil_telephony::config_gen::{SERVICE_FALLBACK_VAR, SERVICES_APP};

pub use reconcile::{ReconcileReport, reconcile};

/// Operazioni ARI dei servizi di chiamata e delle chiamate in Stasis
/// (`crate::calls`); nei test un finto.
pub trait ServicesAri: Send + Sync {
    fn answer<'a>(&'a self, channel: &'a str) -> AriFuture<'a, ()>;
    /// Chiude il canale; uno già chiuso non è un errore. Per `AriClient`
    /// manda `DELETE /channels/{id}?reason=normal`: `normal` è anche il
    /// motivo che Asterisk usa quando manca, quindi per i servizi di
    /// chiamata esistenti non cambia nulla.
    fn hangup<'a>(&'a self, channel: &'a str) -> AriFuture<'a, ()>;
    /// Fa sentire il tono di chiamata al canale.
    fn ring<'a>(&'a self, channel: &'a str) -> AriFuture<'a, ()>;
    /// Ferma il tono di chiamata.
    fn stop_ring<'a>(&'a self, channel: &'a str) -> AriFuture<'a, ()>;
    /// Riproduce `media` in ordine, con l'id `id`.
    fn play<'a>(&'a self, channel: &'a str, id: &'a str, media: &'a [String]) -> AriFuture<'a, ()>;
    /// Ferma la riproduzione `id`; una già finita non è un errore.
    fn stop_playback<'a>(&'a self, id: &'a str) -> AriFuture<'a, ()>;
    /// Zittisce il canale nella direzione data.
    fn mute<'a>(&'a self, channel: &'a str, direction: MuteDirection) -> AriFuture<'a, ()>;
    fn unmute<'a>(&'a self, channel: &'a str, direction: MuteDirection) -> AriFuture<'a, ()>;
    /// Musica d'attesa su tutto il bridge.
    fn start_bridge_moh<'a>(&'a self, bridge: &'a str, class: Option<&'a str>)
    -> AriFuture<'a, ()>;
    fn stop_bridge_moh<'a>(&'a self, bridge: &'a str) -> AriFuture<'a, ()>;
    /// Riproduce `media` in ordine su tutto il bridge, con l'id `playback`.
    fn play_on_bridge<'a>(
        &'a self,
        bridge: &'a str,
        media: &'a [String],
        playback: &'a str,
    ) -> AriFuture<'a, ()>;
    fn start_moh<'a>(&'a self, channel: &'a str, class: Option<&'a str>) -> AriFuture<'a, ()>;
    fn stop_moh<'a>(&'a self, channel: &'a str) -> AriFuture<'a, ()>;
    fn create_bridge<'a>(&'a self, id: &'a str, kind: &'a str) -> AriFuture<'a, ()>;
    fn destroy_bridge<'a>(&'a self, id: &'a str) -> AriFuture<'a, ()>;
    fn add_to_bridge<'a>(
        &'a self,
        bridge: &'a str,
        channel: &'a str,
        role: Option<&'a str>,
        mute: bool,
    ) -> AriFuture<'a, ()>;
    fn continue_in_dialplan<'a>(
        &'a self,
        channel: &'a str,
        context: &'a str,
        extension: &'a str,
        priority: u32,
    ) -> AriFuture<'a, ()>;
    fn get_variable<'a>(&'a self, channel: &'a str, name: &'a str)
    -> AriFuture<'a, Option<String>>;
    fn set_variable<'a>(
        &'a self,
        channel: &'a str,
        name: &'a str,
        value: &'a str,
    ) -> AriFuture<'a, ()>;
    /// Stato di un device (`INUSE`, `NOT_INUSE`), anche `Custom:`.
    fn set_device_state<'a>(&'a self, device: &'a str, state: &'a str) -> AriFuture<'a, ()>;
    fn channels(&self) -> AriFuture<'_, Vec<AriChannel>>;
    fn bridges(&self) -> AriFuture<'_, Vec<AriBridge>>;
    fn originate_to_app<'a>(&'a self, request: &'a AppOriginate) -> AriFuture<'a, String>;
    /// Registra il bridge in `{name}.{format}` sotto lo spool di Asterisk.
    fn record_bridge<'a>(
        &'a self,
        bridge: &'a str,
        name: &'a str,
        format: &'a str,
    ) -> AriFuture<'a, ()>;
    /// Ferma la registrazione viva `name`; una già finita non è un errore.
    fn stop_recording<'a>(&'a self, name: &'a str) -> AriFuture<'a, ()>;
    /// La registrazione `name` è ancora viva.
    fn live_recording<'a>(&'a self, name: &'a str) -> AriFuture<'a, bool>;
    /// La registrazione `name` è finita e salvata.
    fn stored_recording_exists<'a>(&'a self, name: &'a str) -> AriFuture<'a, bool>;
    /// Crea un canale senza chiamarlo, dentro l'applicazione Stasis della
    /// richiesta (la gamba delle chiamate in Stasis); restituisce l'id.
    fn create_channel<'a>(&'a self, request: &'a AppCreate) -> AriFuture<'a, String>;
    /// Chiama un canale creato con `create_channel`, con `caller` come
    /// canale che chiama; senza `timeout`.
    fn dial<'a>(&'a self, channel: &'a str, caller: Option<&'a str>) -> AriFuture<'a, ()>;
    /// Toglie il canale dal bridge.
    fn remove_from_bridge<'a>(&'a self, bridge: &'a str, channel: &'a str) -> AriFuture<'a, ()>;
    /// Evento utente `name` per l'applicazione, con il canale come sorgente.
    fn user_event<'a>(
        &'a self,
        name: &'a str,
        application: &'a str,
        source_channel: &'a str,
        variables: &'a BTreeMap<String, String>,
    ) -> AriFuture<'a, ()>;
}

impl ServicesAri for AriClient {
    fn answer<'a>(&'a self, channel: &'a str) -> AriFuture<'a, ()> {
        Box::pin(AriClient::answer(self, channel))
    }

    fn hangup<'a>(&'a self, channel: &'a str) -> AriFuture<'a, ()> {
        // Motivo `normal` esplicito (spec delle chiamate in Stasis, §15): è
        // anche quello che Asterisk usa senza motivo.
        Box::pin(AriClient::hangup_with_reason(self, channel, "normal"))
    }

    fn ring<'a>(&'a self, channel: &'a str) -> AriFuture<'a, ()> {
        Box::pin(AriClient::ring(self, channel))
    }

    fn stop_ring<'a>(&'a self, channel: &'a str) -> AriFuture<'a, ()> {
        Box::pin(AriClient::stop_ring(self, channel))
    }

    fn play<'a>(&'a self, channel: &'a str, id: &'a str, media: &'a [String]) -> AriFuture<'a, ()> {
        Box::pin(AriClient::play(self, channel, id, media))
    }

    fn stop_playback<'a>(&'a self, id: &'a str) -> AriFuture<'a, ()> {
        Box::pin(AriClient::stop_playback(self, id))
    }

    fn mute<'a>(&'a self, channel: &'a str, direction: MuteDirection) -> AriFuture<'a, ()> {
        Box::pin(AriClient::mute(self, channel, direction))
    }

    fn unmute<'a>(&'a self, channel: &'a str, direction: MuteDirection) -> AriFuture<'a, ()> {
        Box::pin(AriClient::unmute(self, channel, direction))
    }

    fn start_bridge_moh<'a>(
        &'a self,
        bridge: &'a str,
        class: Option<&'a str>,
    ) -> AriFuture<'a, ()> {
        Box::pin(AriClient::start_bridge_moh(self, bridge, class))
    }

    fn stop_bridge_moh<'a>(&'a self, bridge: &'a str) -> AriFuture<'a, ()> {
        Box::pin(AriClient::stop_bridge_moh(self, bridge))
    }

    fn play_on_bridge<'a>(
        &'a self,
        bridge: &'a str,
        media: &'a [String],
        playback: &'a str,
    ) -> AriFuture<'a, ()> {
        Box::pin(AriClient::play_on_bridge(self, bridge, media, playback))
    }

    fn start_moh<'a>(&'a self, channel: &'a str, class: Option<&'a str>) -> AriFuture<'a, ()> {
        Box::pin(AriClient::start_moh(self, channel, class))
    }

    fn stop_moh<'a>(&'a self, channel: &'a str) -> AriFuture<'a, ()> {
        Box::pin(AriClient::stop_moh(self, channel))
    }

    fn create_bridge<'a>(&'a self, id: &'a str, kind: &'a str) -> AriFuture<'a, ()> {
        Box::pin(AriClient::create_bridge(self, id, kind))
    }

    fn destroy_bridge<'a>(&'a self, id: &'a str) -> AriFuture<'a, ()> {
        Box::pin(AriClient::destroy_bridge(self, id))
    }

    fn add_to_bridge<'a>(
        &'a self,
        bridge: &'a str,
        channel: &'a str,
        role: Option<&'a str>,
        mute: bool,
    ) -> AriFuture<'a, ()> {
        Box::pin(AriClient::add_to_bridge(self, bridge, channel, role, mute))
    }

    fn continue_in_dialplan<'a>(
        &'a self,
        channel: &'a str,
        context: &'a str,
        extension: &'a str,
        priority: u32,
    ) -> AriFuture<'a, ()> {
        Box::pin(AriClient::continue_in_dialplan(
            self, channel, context, extension, priority,
        ))
    }

    fn get_variable<'a>(
        &'a self,
        channel: &'a str,
        name: &'a str,
    ) -> AriFuture<'a, Option<String>> {
        Box::pin(AriClient::get_variable(self, channel, name))
    }

    fn set_variable<'a>(
        &'a self,
        channel: &'a str,
        name: &'a str,
        value: &'a str,
    ) -> AriFuture<'a, ()> {
        Box::pin(AriClient::set_variable(self, channel, name, value))
    }

    fn set_device_state<'a>(&'a self, device: &'a str, state: &'a str) -> AriFuture<'a, ()> {
        Box::pin(async move {
            // `PUT /deviceStates` controlla solo i device `Stasis:`; gli hint
            // degli slot sono `Custom:` e si scrivono con `DEVICE_STATE`.
            if device.starts_with("Custom:") {
                AriClient::set_global_variable(self, &format!("DEVICE_STATE({device})"), state)
                    .await
            } else {
                AriClient::set_device_state(self, device, state).await
            }
        })
    }

    fn channels(&self) -> AriFuture<'_, Vec<AriChannel>> {
        Box::pin(AriClient::channels(self))
    }

    fn bridges(&self) -> AriFuture<'_, Vec<AriBridge>> {
        Box::pin(AriClient::bridges(self))
    }

    fn originate_to_app<'a>(&'a self, request: &'a AppOriginate) -> AriFuture<'a, String> {
        Box::pin(AriClient::originate_to_app(self, request))
    }

    fn record_bridge<'a>(
        &'a self,
        bridge: &'a str,
        name: &'a str,
        format: &'a str,
    ) -> AriFuture<'a, ()> {
        Box::pin(AriClient::record_bridge(self, bridge, name, format))
    }

    fn stop_recording<'a>(&'a self, name: &'a str) -> AriFuture<'a, ()> {
        Box::pin(AriClient::stop_recording(self, name))
    }

    fn live_recording<'a>(&'a self, name: &'a str) -> AriFuture<'a, bool> {
        Box::pin(AriClient::live_recording(self, name))
    }

    fn stored_recording_exists<'a>(&'a self, name: &'a str) -> AriFuture<'a, bool> {
        Box::pin(AriClient::stored_recording_exists(self, name))
    }

    fn create_channel<'a>(&'a self, request: &'a AppCreate) -> AriFuture<'a, String> {
        Box::pin(AriClient::create_channel(self, request))
    }

    fn dial<'a>(&'a self, channel: &'a str, caller: Option<&'a str>) -> AriFuture<'a, ()> {
        Box::pin(AriClient::dial(self, channel, caller))
    }

    fn remove_from_bridge<'a>(&'a self, bridge: &'a str, channel: &'a str) -> AriFuture<'a, ()> {
        Box::pin(AriClient::remove_from_bridge(self, bridge, channel))
    }

    fn user_event<'a>(
        &'a self,
        name: &'a str,
        application: &'a str,
        source_channel: &'a str,
        variables: &'a BTreeMap<String, String>,
    ) -> AriFuture<'a, ()> {
        Box::pin(AriClient::user_event(
            self,
            name,
            application,
            source_channel,
            variables,
        ))
    }
}

/// Quello che serve alle sessioni oltre ad ARI.
#[derive(Clone)]
pub struct ServicesContext {
    pub mongo: Arc<MongoContext>,
    /// Sale di conferenza aperte, condivise dalle sessioni dei partecipanti
    /// e dai comandi del pannello ([`conference::ConferenceControl`]).
    pub conferences: conference::Rooms,
    /// ARI dell'applicazione mentre il dispatcher è collegato: la usano i
    /// comandi del pannello ([`ServicesShared::conference_control`]).
    link: ServicesLink,
    /// Cartella dei dati di Yggdrasil: audio della libreria e registrazioni
    /// delle sale. Senza, le sale registrano ma il file resta nello spool.
    data_dir: Option<PathBuf>,
}

impl ServicesContext {
    /// Contesto con il registro delle sale vuoto.
    pub fn new(mongo: Arc<MongoContext>) -> Self {
        Self {
            mongo,
            conferences: conference::Rooms::default(),
            link: ServicesLink::default(),
            data_dir: None,
        }
    }

    /// Lo stesso contesto con la cartella dei dati `data_dir`.
    pub fn with_data_dir(mut self, data_dir: &Path) -> Self {
        self.data_dir = Some(data_dir.to_path_buf());
        self
    }

    /// Cartella dei dati, se nota.
    pub fn data_dir(&self) -> Option<&Path> {
        self.data_dir.as_deref()
    }

    /// Cartelle delle registrazioni, se la cartella dei dati è nota.
    pub fn recording_paths(&self) -> Option<RecordingPaths> {
        self.data_dir.as_deref().map(RecordingPaths::from_data_dir)
    }

    /// Contesto con il registro delle sale e il collegamento di `shared`,
    /// gli stessi dello stato HTTP: i comandi REST agiscono sulle sale vive.
    pub fn with_shared(mongo: Arc<MongoContext>, shared: &ServicesShared) -> Self {
        Self {
            mongo,
            conferences: shared.conferences.clone(),
            link: shared.link.clone(),
            data_dir: None,
        }
    }
}

/// ARI dell'applicazione [`SERVICES_APP`], presente dal primo `Connected`
/// del dispatcher fino alla sua fine.
#[derive(Clone, Default)]
struct ServicesLink(Arc<std::sync::RwLock<Option<Arc<dyn ServicesAri>>>>);

impl ServicesLink {
    fn set(&self, ari: Option<Arc<dyn ServicesAri>>) {
        *self
            .0
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = ari;
    }

    fn get(&self) -> Option<Arc<dyn ServicesAri>> {
        self.0
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }
}

/// Parte dei servizi di chiamata condivisa con lo stato HTTP
/// (`AppState::services`): registro delle sale aperte e collegamento
/// all'applicazione ARI, bus degli eventi. Lo stesso valore va a
/// `run_with_asterisk`, che ne fa il [`ServicesContext`] del dispatcher
/// ([`ServicesContext::with_shared`]).
#[derive(Clone, Default)]
pub struct ServicesShared {
    conferences: conference::Rooms,
    link: ServicesLink,
    /// Bus degli eventi in tempo reale (`GET /api/v1/events`).
    events: crate::events::EventBus,
    /// Chiamate nei bridge di `yggdrasil-calls` ([`crate::calls`]).
    calls: crate::calls::CallRegistry,
    /// Coda dei comandi verso `yggdrasil-calls`, collegata da
    /// `run_with_asterisk`; vuota senza Asterisk.
    call_control: Arc<std::sync::RwLock<Option<crate::calls::CallControlLink>>>,
    /// Click-to-call in corso di avvio, per i limiti del servizio
    /// [`crate::services::call_control`].
    click_to_calls: crate::services::call_control::PendingClickToCalls,
    /// Webhook: cache, coda, tempi e politica di rete
    /// ([`crate::webhooks`]).
    webhooks: crate::webhooks::WebhooksShared,
}

impl ServicesShared {
    /// Bus degli eventi in tempo reale.
    pub fn events(&self) -> &crate::events::EventBus {
        &self.events
    }

    /// Registro delle chiamate in Stasis (`yggdrasil-calls`).
    pub fn calls(&self) -> &crate::calls::CallRegistry {
        &self.calls
    }

    /// Coda dei comandi sulle chiamate (`yggdrasil-calls`); `None` se
    /// Asterisk non è configurato.
    pub fn call_control(&self) -> Option<crate::calls::CallControlLink> {
        self.call_control
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// Click-to-call in corso di avvio (limiti del §7.2 dei comandi sulle
    /// chiamate).
    pub fn click_to_calls(&self) -> &crate::services::call_control::PendingClickToCalls {
        &self.click_to_calls
    }

    /// Stato condiviso dei webhook.
    pub fn webhooks(&self) -> &crate::webhooks::WebhooksShared {
        &self.webhooks
    }

    /// Collega (o scollega, con `None`) la coda dei comandi sulle chiamate.
    pub fn attach_call_control(&self, link: Option<crate::calls::CallControlLink>) {
        *self
            .call_control
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = link;
    }

    /// Registro delle sale aperte.
    pub fn conferences(&self) -> &conference::Rooms {
        &self.conferences
    }

    /// Collega a mano l'ARI dell'applicazione (il dispatcher lo fa al
    /// `Connected`).
    pub fn attach(&self, ari: Arc<dyn ServicesAri>) {
        self.link.set(Some(ari));
    }

    /// L'applicazione ARI è collegata (solo per i test).
    #[cfg(any(test, feature = "test-fixtures"))]
    pub fn is_attached(&self) -> bool {
        self.link.get().is_some()
    }

    /// Comandi del pannello sulle sale vive; `Unavailable` se l'applicazione
    /// ARI non è collegata.
    pub fn conference_control(
        &self,
        mongo: Arc<MongoContext>,
    ) -> Result<conference::ConferenceControl, ServiceError> {
        let ari = self.link.get().ok_or_else(|| ServiceError::Unavailable {
            message: "servizi di chiamata non connessi ad Asterisk: riprova fra poco".to_string(),
        })?;
        Ok(conference::ConferenceControl::new(
            ServicesContext::with_shared(mongo, self),
            ari,
        ))
    }
}

/// Evento consegnato a una sessione.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionEvent {
    /// Evento di uno dei canali della sessione.
    Stasis(StasisEvent),
    /// Un'altra sessione ha preso i canali (per esempio la ripresa di una
    /// chiamata parcheggiata): la sessione esce senza toccarli.
    Stop,
    /// Il WebSocket si è riconnesso e la riconciliazione è finita.
    Reconnected,
}

type Sender = UnboundedSender<SessionEvent>;

/// Registro canale → coda della sessione che lo possiede.
#[derive(Clone, Default)]
pub struct Sessions(Arc<Mutex<HashMap<String, Sender>>>);

impl Sessions {
    fn lock(&self) -> MutexGuard<'_, HashMap<String, Sender>> {
        // Nessuna sezione critica può lasciare la mappa a metà.
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Lega `channel` a `sender`; restituisce la sessione che lo possedeva
    /// prima, se era un'altra ed è ancora viva.
    pub fn bind(&self, channel: &str, sender: &Sender) -> Option<Sender> {
        self.lock()
            .insert(channel.to_string(), sender.clone())
            .filter(|old| !old.same_channel(sender) && !old.is_closed())
    }

    pub fn unbind(&self, channel: &str) {
        self.lock().remove(channel);
    }

    /// Coda della sessione viva che possiede `channel`.
    pub fn get(&self, channel: &str) -> Option<Sender> {
        self.lock()
            .get(channel)
            .filter(|sender| !sender.is_closed())
            .cloned()
    }

    /// Consegna `event` alla sessione di `channel`; `false` se non c'è.
    pub fn send(&self, channel: &str, event: SessionEvent) -> bool {
        self.get(channel)
            .is_some_and(|sender| sender.send(event).is_ok())
    }

    /// Canali legati a una sessione viva.
    pub fn channels(&self) -> Vec<String> {
        let mut map = self.lock();
        map.retain(|_, sender| !sender.is_closed());
        map.keys().cloned().collect()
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
}

/// Una sessione: il canale che l'ha aperta, la sua coda e ciò che serve.
pub struct Session {
    pub channel: String,
    pub ari: Arc<dyn ServicesAri>,
    pub context: ServicesContext,
    pub sessions: Sessions,
    sender: Sender,
    events: UnboundedReceiver<SessionEvent>,
}

impl Session {
    /// Sessione nuova per `channel`, già legata nel registro.
    pub fn open(
        channel: &str,
        ari: Arc<dyn ServicesAri>,
        context: ServicesContext,
        sessions: Sessions,
    ) -> Session {
        let (sender, events) = unbounded_channel();
        if let Some(old) = sessions.bind(channel, &sender) {
            let _ = old.send(SessionEvent::Stop);
        }
        Session {
            channel: channel.to_string(),
            ari,
            context,
            sessions,
            sender,
            events,
        }
    }

    /// Prossimo evento; `None` quando il dispatcher è finito.
    pub async fn next(&mut self) -> Option<SessionEvent> {
        self.events.recv().await
    }

    /// Canali legati a questa sessione.
    pub fn channels(&self) -> Vec<String> {
        self.sessions
            .lock()
            .iter()
            .filter(|(_, sender)| sender.same_channel(&self.sender))
            .map(|(channel, _)| channel.clone())
            .collect()
    }

    /// Lega anche `channel` a questa sessione; la sessione che lo
    /// possedeva riceve [`SessionEvent::Stop`].
    pub fn bind(&self, channel: &str) {
        if let Some(old) = self.sessions.bind(channel, &self.sender) {
            let _ = old.send(SessionEvent::Stop);
        }
    }
}

/// Tenant attivo con lo slug scritto negli argomenti di `Stasis()`.
pub async fn tenant_db(context: &ServicesContext, slug: &str) -> Option<(TenantSlug, Database)> {
    let slug = TenantSlug::parse(slug).ok()?;
    let tenant = match yggdrasil_db::get_tenant(&context.mongo, &slug).await {
        Ok(tenant) => tenant?,
        Err(error) => {
            tracing::warn!(
                "servizi di chiamata: tenant {} non letto: {error}",
                slug.as_str()
            );
            return None;
        }
    };
    if tenant.status != TenantStatus::Active {
        return None;
    }
    let db = context.mongo.tenant(&slug);
    Some((slug, db))
}

/// Manda il canale al ramo di riserva del suo servizio, letto da
/// [`SERVICE_FALLBACK_VAR`] (`context,exten,priorità`); senza un valore
/// valido, o se `continue` non riesce, il canale viene chiuso.
pub async fn to_fallback(ari: &dyn ServicesAri, channel: &str) {
    let fallback = ari
        .get_variable(channel, SERVICE_FALLBACK_VAR)
        .await
        .ok()
        .flatten()
        .unwrap_or_default();
    let mut parts = fallback.splitn(3, ',');
    if let (Some(context), Some(exten), Some(priority)) = (parts.next(), parts.next(), parts.next())
        && let Ok(priority) = priority.parse::<u32>()
        && !context.is_empty()
        && !exten.is_empty()
    {
        match ari
            .continue_in_dialplan(channel, context, exten, priority)
            .await
        {
            Ok(()) => return,
            Err(error) => tracing::warn!(
                "servizi di chiamata: riserva non raggiunta: {}",
                error.without_url()
            ),
        }
    } else {
        tracing::warn!("servizi di chiamata: canale senza ramo di riserva; chiuso");
    }
    if let Err(error) = ari.hangup(channel).await {
        tracing::debug!("riaggancio: {error}");
    }
}

/// Sceglie il servizio da `args[0]`.
pub async fn dispatch(session: Session, args: Vec<String>) {
    match args.first().map(String::as_str) {
        Some("park") => parking::park(session, &args).await,
        Some("retrieve") => parking::retrieve(session, &args).await,
        Some("page") => paging::page(session, &args).await,
        Some("filter") => filter::filter(session, &args).await,
        Some(conference::CONF_ARG) => conference::conference(session, &args).await,
        _ => {
            tracing::warn!("servizi di chiamata: servizio sconosciuto; ramo di riserva");
            to_fallback(session.ari.as_ref(), &session.channel).await;
        }
    }
}

/// Il dispatcher: consegna gli eventi alle sessioni (vedi il commento del
/// modulo) finché `receiver` non si chiude.
pub async fn run_services(
    ari: Arc<dyn ServicesAri>,
    context: ServicesContext,
    mut receiver: UnboundedReceiver<StasisMessage>,
) {
    let sessions = Sessions::default();
    let startup = Arc::new(AtomicBool::new(true));
    let mut reconciling: Option<tokio::task::JoinHandle<()>> = None;
    while let Some(StasisMessage { channel, event }) = receiver.recv().await {
        match event {
            StasisEvent::Connected => {
                // Da qui i comandi del pannello hanno l'ARI dell'applicazione.
                context.link.set(Some(ari.clone()));
                // Fuori dal giro degli eventi; una riconnessione nuova prende
                // il posto di quella ancora in corso.
                if let Some(previous) = reconciling.take() {
                    previous.abort();
                }
                reconciling = Some(tokio::spawn(reconcile_until_done(
                    context.clone(),
                    ari.clone(),
                    sessions.clone(),
                    startup.clone(),
                )));
            }
            StasisEvent::Start { ref args, .. }
                if args.first().map(String::as_str) == Some(paging::PAGE_MEMBER_ARG) =>
            {
                // La sessione dell'annuncio lega l'id del telefono prima di
                // chiamarlo (`channel_id` dell'originate).
                match sessions.get(&channel) {
                    Some(sender) => {
                        let _ = sender.send(SessionEvent::Stasis(event));
                    }
                    None => {
                        let ari = ari.clone();
                        tokio::spawn(async move {
                            if let Err(error) = ari.hangup(&channel).await {
                                tracing::debug!("riaggancio: {error}");
                            }
                        });
                    }
                }
            }
            StasisEvent::Start { args, .. } => {
                let session =
                    Session::open(&channel, ari.clone(), context.clone(), sessions.clone());
                tokio::spawn(dispatch(session, args));
            }
            StasisEvent::Transfer {
                channel: ref entered,
                ref replaced,
            } => {
                let owner = replaced.as_deref().and_then(|old| sessions.get(old));
                match owner {
                    Some(sender) => {
                        sessions.bind(entered, &sender);
                        let _ = sender.send(SessionEvent::Stasis(event));
                    }
                    None => {
                        let ari = ari.clone();
                        tokio::spawn(async move { to_fallback(ari.as_ref(), &channel).await });
                    }
                }
            }
            StasisEvent::End { .. } => {
                sessions.send(&channel, SessionEvent::Stasis(event));
                sessions.unbind(&channel);
            }
            StasisEvent::RecordingFinished { name } | StasisEvent::RecordingFailed { name }
                if channel.is_empty() =>
            {
                // Registrazione di un bridge: una sala di conferenza.
                let context = context.clone();
                tokio::spawn(async move { conference::recording_finished(&context, &name).await });
            }
            event => {
                sessions.send(&channel, SessionEvent::Stasis(event));
            }
        }
    }
    if let Some(running) = reconciling {
        running.abort();
    }
    context.link.set(None);
}

/// Primo intervallo fra due tentativi di riconciliazione; raddoppia fino a
/// [`RECONCILE_RETRY_MAX`].
const RECONCILE_RETRY_START: Duration = Duration::from_secs(1);
const RECONCILE_RETRY_MAX: Duration = Duration::from_secs(30);

/// Riconcilia finché non riesce, con attese crescenti; la modalità avvio
/// resta finché una riconciliazione non riesce. Alla fine ogni sessione
/// riceve [`SessionEvent::Reconnected`].
async fn reconcile_until_done(
    context: ServicesContext,
    ari: Arc<dyn ServicesAri>,
    sessions: Sessions,
    startup: Arc<AtomicBool>,
) {
    let mut wait = RECONCILE_RETRY_START;
    loop {
        match reconcile(&context, &ari, &sessions, startup.load(Ordering::SeqCst)).await {
            Ok(report) => {
                startup.store(false, Ordering::SeqCst);
                tracing::info!(?report, "servizi di chiamata riconciliati");
                break;
            }
            Err(error) => {
                tracing::warn!(
                    ?error,
                    "servizi di chiamata: riconciliazione non riuscita; nuovo tentativo"
                );
                tokio::time::sleep(wait).await;
                wait = (wait * 2).min(RECONCILE_RETRY_MAX);
            }
        }
    }
    for sender in sessions.senders() {
        let _ = sender.send(SessionEvent::Reconnected);
    }
}

/// Tiene connessa l'applicazione [`SERVICES_APP`] e consegna i suoi eventi
/// al dispatcher, fino a `shutdown`.
pub async fn run_call_services(
    ari: AriClient,
    ws_url: String,
    context: ServicesContext,
    shutdown: impl Future<Output = ()> + Send + 'static,
) {
    let (sender, receiver) = unbounded_channel::<StasisMessage>();
    let stasis = yggdrasil_ari::run_stasis_app(
        ari.clone(),
        ws_url,
        SERVICES_APP.to_string(),
        sender,
        shutdown,
    );
    let services: Arc<dyn ServicesAri> = Arc::new(ari);
    // Finita l'applicazione (spegnimento) il mittente cade e il dispatcher
    // esce.
    tokio::join!(stasis, run_services(services, context, receiver));
}

/// Errore di Mongo di un'operazione dei servizi, solo nel log.
pub(crate) fn internal(error: impl std::fmt::Display) -> ServiceError {
    tracing::warn!("servizi di chiamata: {error}");
    ServiceError::Internal
}
