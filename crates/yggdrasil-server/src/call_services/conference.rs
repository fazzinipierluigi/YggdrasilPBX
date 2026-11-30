//! Sale di conferenza nell'applicazione `yggdrasil-services` (spec
//! `2026-11-25-phase2-voicemail-conferences-design.md`, §4 e §8.7). Argomenti
//! di `Stasis()` scritti dal dialplan (`config_gen_services.rs`):
//! `conf,{slug},{numero della sala}`, con `TIMEOUT(absolute)` di 12 h. Il
//! tenant viene solo da qui.
//!
//! **Bridge.** La sala è il bridge [`bridge_id`] (`ygg-conf-{slug}-{numero}`),
//! creato `mixing,dtmf_events`: un `mixing` semplice con due soli canali
//! passa a `native_rtp` e i DTMF non arrivano più all'applicazione (prova del
//! Task 1). L'attesa del moderatore è il bridge `holding` [`wait_bridge_id`]
//! (`ygg-confwait-{slug}-{numero}`) con la musica del bridge. Da un bridge
//! all'altro si passa con un solo `addChannel`.
//!
//! **Sessioni.** Una [`Session`] per canale (quella aperta dal suo
//! `StasisStart`) e uno stato per sala in memoria ([`Rooms`]), protetto da un
//! lock per sala: due ingressi simultanei non superano il massimo né creano
//! due bridge. Ogni canale in sala ha una voce in `conference_sessions`
//! (sala, ruolo, silenziato, ingresso): i comandi del pannello
//! ([`ConferenceControl`]) e la riconciliazione identificano i canali da lì.
//!
//! **Ingresso.**
//! - Se la sala ha almeno un PIN si chiede con `conf-getpin`. Le cifre si
//!   raccolgono fino a `#`, fino a 10 cifre o dopo 5 s senza tasti; alla
//!   prima cifra il prompt si ferma con `stop_playback` (DTMF non interrompe
//!   una riproduzione ARI). Il ruolo è quello di [`pin_role`]. Tre tentativi
//!   sbagliati: `conf-invalidpin`, poi riaggancio. Senza PIN si entra subito
//!   come partecipante.
//! - Sala bloccata: un partecipante sente `conf-locked` ed è chiuso; un
//!   moderatore entra lo stesso. Sala piena (il moderatore conta come gli
//!   altri): `conf-full` e chiusura.
//! - Silenziato all'ingresso: solo i partecipanti (`mute` in ingresso).
//! - Con «annuncia» il canale sente, prima di entrare, `conf-onlyperson` se è
//!   il primo, altrimenti `conf-thereare`, il numero e `conf-otherinparty`
//!   (`conf-peopleinconf` non c'è nel tarball dei suoni).
//! - Con «suono di ingresso e uscita» `confbridge-join` e `confbridge-leave`
//!   si suonano sul bridge della sala.
//! - Con una sola persona nel bridge della sala parte la musica del bridge;
//!   si ferma quando entra la seconda.
//!
//! **Attesa del moderatore.** Con «attendi il moderatore» un partecipante
//! senza moderatori in sala sente `conf-waitforleader` e resta nel bridge di
//! attesa con la musica; all'ingresso di un moderatore tutti passano nella
//! sala. Una sala con «attendi il moderatore» ma senza PIN moderatore non si
//! potrebbe mai aprire: in quel caso non si attende, con un warn una volta
//! per sala. Quando esce l'ultimo moderatore, con «chiudi la sala» la sala si
//! chiude e tutti i canali sono chiusi; altrimenti, se si attende il
//! moderatore, i partecipanti tornano nel bridge di attesa.
//!
//! **Tasti in sala.** `1` silenzia o riattiva sé stessi, `*` blocca o sblocca
//! (solo moderatore), `#` esce; gli altri si ignorano.
//!
//! **Registrazione** (spec `2026-11-30-phase2-recordings-design.md`, §4 e
//! scostamenti 1 e 2; prova `2026-11-30-prova-registrazioni.md`, §7). Con
//! «registra» acceso:
//! - chi entra sente, solo lui e prima di entrare, l'avviso della sala
//!   (`conf-now-recording` o un audio della libreria);
//! - la registrazione del bridge della sala (`POST /bridges/{id}/record`)
//!   parte dopo che un canale vi è entrato: su un bridge vuoto finirebbe da
//!   sola. Il nome, relativo allo spool di Asterisk, è
//!   `<tenant>/AAAA/MM/GG/conf-<sala>-<istante in ms>`: niente numeri di chi
//!   chiama, niente `/` iniziale né `..`. Una sala che si riapre ha un nome
//!   nuovo, quindi un file nuovo;
//! - con la sala vuota la registrazione si ferma prima di distruggere il
//!   bridge; a `RecordingFinished` ([`recording_finished`]) il file passa
//!   da `spool/recording` alla cartella del tenant con i suoi metadati
//!   ([`crate::recordings::store_room_recording`]). Se l'evento si perde, lo
//!   fa una guardia dopo [`FINISH_GUARD`]; uno spostamento o un salvataggio
//!   falliti si riprovano ([`COLLECT_ATTEMPTS`]). Se la registrazione non è più
//!   viva quando la sala si svuota (finita mentre il WebSocket era chiuso)
//!   si cerca fra quelle salvate (`GET /recordings/stored/{nome}`);
//! - alla riconnessione, per ogni sala registrata con partecipanti vivi,
//!   `GET /recordings/live/{nome}`: con `200` continua nello stesso file,
//!   con `404` il vecchio file si raccoglie (se salvato) e se ne apre uno
//!   nuovo.
//!
//! **Riconnessione e avvio** ([`reconcile_tenant`], chiamata da
//! [`super::reconcile`]): bridge e canali restano. Una sessione il cui canale
//! non c'è più, o non è in uno dei bridge della sala, si cancella (all'avvio
//! così si svuotano le sessioni rimaste); un canale vivo nel bridge senza una
//! sessione in memoria (un `yggdrasil` riavviato con Asterisk vivo) è ripreso
//! con il ruolo e il silenziato del record. I bridge `ygg-conf-*` e
//! `ygg-confwait-*` senza sala in memoria sono distrutti.
//!
//! Nessun log riporta PIN o numeri di chi chiama; il numero della sala sì.

use super::{ServicesAri, ServicesContext, Session, SessionEvent, Sessions, internal, tenant_db};
use crate::recordings::RoomStore;
use crate::services::ServiceError;
use mongodb::Database;
use mongodb::bson::DateTime;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{Arc, PoisonError};
use std::time::Duration;
use tokio::sync::{Mutex, OwnedMutexGuard};
use tokio::time::Instant;
use yggdrasil_ari::{AriBridge, AriError, MuteDirection, StasisEvent};
use yggdrasil_db::TenantSlug;
use yggdrasil_telephony::conference::{
    ConferenceRoom, Role, find_room, join_session, leave_session, list_sessions, pin_role,
    set_muted,
};
use yggdrasil_telephony::config_gen::CONF_RECORDED_VAR;
use yggdrasil_telephony::recording::recording_dir;
use yggdrasil_telephony::sound::{SoundOrigin, find_sound, sound_dir};
use yggdrasil_telephony::validation::validate_identifier;

/// Primo argomento di `Stasis()` per una sala.
pub const CONF_ARG: &str = "conf";
/// Prefisso del bridge di una sala; il resto è `{slug}-{numero}`.
pub const CONF_BRIDGE_PREFIX: &str = "ygg-conf-";
/// Prefisso del bridge di attesa del moderatore; il resto è `{slug}-{numero}`.
pub const CONF_WAIT_PREFIX: &str = "ygg-confwait-";

/// Cifre massime di un PIN.
const PIN_MAX_DIGITS: usize = 10;
/// Fine della raccolta del PIN senza tasti.
const PIN_IDLE: Duration = Duration::from_secs(5);
const PIN_ATTEMPTS: u32 = 3;
/// Attesa massima della fine di un prompt (se `PlaybackFinished` si perde).
const PROMPT_GUARD: Duration = Duration::from_secs(30);
/// Attesa di `RecordingFinished` dopo aver fermato la registrazione di una
/// sala: poi il file si raccoglie lo stesso.
pub const FINISH_GUARD: Duration = Duration::from_secs(10);
/// Tentativi di raccolta di una registrazione (spostamento e metadati).
pub const COLLECT_ATTEMPTS: u32 = 3;
/// Attesa fra due tentativi di raccolta.
pub const COLLECT_RETRY: Duration = Duration::from_secs(2);

/// Suoni nativi del tarball di Asterisk (`it` ed `en`).
mod sound {
    pub const GET_PIN: &str = "sound:conf-getpin";
    pub const INVALID_PIN: &str = "sound:conf-invalidpin";
    pub const LOCKED: &str = "sound:conf-locked";
    pub const FULL: &str = "sound:conf-full";
    pub const ONLY_PERSON: &str = "sound:conf-onlyperson";
    pub const THERE_ARE: &str = "sound:conf-thereare";
    /// «altri partecipanti»: `conf-peopleinconf` non c'è nel tarball.
    pub const OTHER_IN_PARTY: &str = "sound:conf-otherinparty";
    pub const WAIT_FOR_LEADER: &str = "sound:conf-waitforleader";
    pub const JOIN: &str = "sound:confbridge-join";
    pub const LEAVE: &str = "sound:confbridge-leave";
    pub const MUTED: &str = "sound:conf-muted";
    pub const UNMUTED: &str = "sound:conf-unmuted";
    pub const LOCKED_NOW: &str = "sound:conf-lockednow";
    pub const UNLOCKED_NOW: &str = "sound:conf-unlockednow";
    /// «La conferenza è ora registrata».
    pub const NOW_RECORDING: &str = "sound:conf-now-recording";
}

/// Bridge della sala `room` del tenant `slug`.
pub fn bridge_id(slug: &str, room: &str) -> String {
    format!("{CONF_BRIDGE_PREFIX}{slug}-{room}")
}

/// Bridge di attesa del moderatore della sala `room` del tenant `slug`.
pub fn wait_bridge_id(slug: &str, room: &str) -> String {
    format!("{CONF_WAIT_PREFIX}{slug}-{room}")
}

/// Numero della sala del tenant `slug` di un bridge della sala o di attesa.
fn room_of<'b>(bridge: &'b str, slug: &str) -> Option<&'b str> {
    let rest = bridge
        .strip_prefix(CONF_BRIDGE_PREFIX)
        .or_else(|| bridge.strip_prefix(CONF_WAIT_PREFIX))?;
    let number = rest.strip_prefix(slug)?.strip_prefix('-')?;
    (!number.is_empty() && number.chars().all(|c| c.is_ascii_digit())).then_some(number)
}

fn sounds(items: &[&str]) -> Vec<String> {
    items.iter().map(|item| (*item).to_string()).collect()
}

fn unavailable(error: AriError) -> ServiceError {
    ServiceError::Unavailable {
        message: error.without_url().to_string(),
    }
}

/// Dove è un canale della sala.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Place {
    /// Posto preso, ascolta l'annuncio prima di entrare.
    Joining,
    /// Nel bridge di attesa del moderatore.
    Waiting,
    /// Nel bridge della sala.
    Main,
}

#[derive(Debug, Clone)]
struct Member {
    role: Role,
    muted: bool,
    place: Place,
    /// Chi è, per i metadati della registrazione (solo in una sala
    /// registrata).
    party: Party,
}

/// Numero (`CALLERID(num)`) e `linkedid` di un canale, letti all'ingresso
/// in una sala registrata.
#[derive(Debug, Clone, Default)]
struct Party {
    number: Option<String>,
    linkedid: Option<String>,
}

/// Stato di una sala aperta.
struct Room {
    slug: String,
    number: String,
    /// Regole lette all'ultimo ingresso.
    config: ConferenceRoom,
    members: BTreeMap<String, Member>,
    locked: bool,
    /// Il bridge della sala esiste.
    main: bool,
    /// Il bridge di attesa esiste (con la musica).
    wait: bool,
    /// Musica sul bridge della sala (una sola persona).
    main_moh: bool,
    /// La sala si sta chiudendo: nessuno entra, nessuno si sposta.
    ending: bool,
    /// Bridge distrutti e sala tolta dal registro: chi la trova ne apre
    /// un'altra.
    closed: bool,
    plays: u64,
    /// Registrazione in corso sul bridge della sala (nome relativo allo
    /// spool, senza estensione).
    recording: Option<String>,
}

type Shared = Arc<Mutex<Room>>;

impl Room {
    fn new(slug: &str, number: &str) -> Self {
        Self {
            slug: slug.to_string(),
            number: number.to_string(),
            config: ConferenceRoom::new(number, number),
            members: BTreeMap::new(),
            locked: false,
            main: false,
            wait: false,
            main_moh: false,
            ending: false,
            closed: false,
            plays: 0,
            recording: None,
        }
    }

    fn main_id(&self) -> String {
        bridge_id(&self.slug, &self.number)
    }

    fn wait_id(&self) -> String {
        wait_bridge_id(&self.slug, &self.number)
    }

    fn in_main(&self) -> usize {
        self.members
            .values()
            .filter(|member| member.place == Place::Main)
            .count()
    }

    fn admin_in_main(&self) -> bool {
        self.members
            .values()
            .any(|member| member.place == Place::Main && member.role == Role::Admin)
    }

    fn has_admin(&self) -> bool {
        self.members
            .values()
            .any(|member| member.role == Role::Admin)
    }

    fn class(&self) -> Option<String> {
        self.config.music_class.clone()
    }

    async fn ensure_main(&mut self, ari: &dyn ServicesAri) -> Result<(), AriError> {
        if !self.main {
            let id = self.main_id();
            if let Err(error) = ari.create_bridge(&id, "mixing,dtmf_events").await {
                // Può esistere anche se la risposta è un errore.
                let _ = ari.destroy_bridge(&id).await;
                return Err(error);
            }
            self.main = true;
        }
        Ok(())
    }

    async fn ensure_wait(&mut self, ari: &dyn ServicesAri) -> Result<(), AriError> {
        if !self.wait {
            let id = self.wait_id();
            if let Err(error) = ari.create_bridge(&id, "holding").await {
                let _ = ari.destroy_bridge(&id).await;
                return Err(error);
            }
            self.wait = true;
            let class = self.class();
            if let Err(error) = ari.start_bridge_moh(&id, class.as_deref()).await {
                tracing::debug!("conferenza: musica d'attesa: {}", error.without_url());
            }
        }
        Ok(())
    }

    /// Mette il canale nel bridge di attesa (`waiting`) o in quello della
    /// sala, con un solo `addChannel`.
    async fn put(
        &mut self,
        ari: &dyn ServicesAri,
        channel: &str,
        waiting: bool,
    ) -> Result<(), AriError> {
        let (bridge, place) = if waiting {
            self.ensure_wait(ari).await?;
            (self.wait_id(), Place::Waiting)
        } else {
            self.ensure_main(ari).await?;
            (self.main_id(), Place::Main)
        };
        ari.add_to_bridge(&bridge, channel, None, false).await?;
        if let Some(member) = self.members.get_mut(channel) {
            member.place = place;
        }
        // Ammesso in una sala registrata: l'hangup handler della sala
        // scriverà il passo `recording` nel suo registro.
        if place == Place::Main
            && self.config.record
            && let Err(error) = ari.set_variable(channel, CONF_RECORDED_VAR, "1").await
        {
            tracing::debug!(
                "conferenza: passo della registrazione: {}",
                error.without_url()
            );
        }
        Ok(())
    }

    /// È entrato un moderatore: chi attendeva passa nella sala.
    async fn release_waiting(&mut self, ari: &dyn ServicesAri) {
        let waiting: Vec<String> = self
            .members
            .iter()
            .filter(|(_, member)| member.place == Place::Waiting)
            .map(|(channel, _)| channel.clone())
            .collect();
        for channel in waiting {
            if let Err(error) = self.put(ari, &channel, false).await {
                tracing::warn!(
                    room = %self.number,
                    "conferenza: partecipante non entrato dopo l'attesa: {}",
                    error.without_url()
                );
            }
        }
    }

    /// È uscito l'ultimo moderatore: i partecipanti tornano in attesa.
    async fn send_back(&mut self, ari: &dyn ServicesAri) {
        let users: Vec<String> = self
            .members
            .iter()
            .filter(|(_, member)| member.place == Place::Main && member.role == Role::User)
            .map(|(channel, _)| channel.clone())
            .collect();
        for channel in users {
            if let Err(error) = self.put(ari, &channel, true).await {
                tracing::warn!(
                    room = %self.number,
                    "conferenza: partecipante non tornato in attesa: {}",
                    error.without_url()
                );
            }
        }
    }

    /// Musica sul bridge della sala solo con una persona.
    async fn refresh_music(&mut self, ari: &dyn ServicesAri) {
        if !self.main {
            return;
        }
        let alone = self.in_main() == 1;
        let id = self.main_id();
        if alone && !self.main_moh {
            let class = self.class();
            match ari.start_bridge_moh(&id, class.as_deref()).await {
                Ok(()) => self.main_moh = true,
                Err(error) => tracing::debug!("conferenza: musica: {}", error.without_url()),
            }
        } else if !alone && self.main_moh {
            match ari.stop_bridge_moh(&id).await {
                Ok(()) => self.main_moh = false,
                Err(error) => tracing::debug!("conferenza: musica: {}", error.without_url()),
            }
        }
    }

    async fn play_on_main(&mut self, ari: &dyn ServicesAri, media: &str) {
        self.plays += 1;
        let id = format!("ygg-confb-{}-{}-{}", self.slug, self.number, self.plays);
        if let Err(error) = ari
            .play_on_bridge(&self.main_id(), &sounds(&[media]), &id)
            .await
        {
            tracing::debug!("conferenza: suono sul bridge: {}", error.without_url());
        }
    }

    /// Avvia la registrazione della sala se è registrata, non ne ha una in
    /// corso e qualcuno è nel bridge della sala.
    async fn ensure_recording(&mut self, ari: &dyn ServicesAri, rooms: &Rooms) {
        if !self.config.record || self.recording.is_some() || !self.main || self.in_main() == 0 {
            return;
        }
        let started_at = DateTime::now();
        let name = format!(
            "{}/conf-{}-{}",
            recording_dir(&self.slug, started_at).display(),
            self.number,
            started_at.timestamp_millis()
        );
        match ari.record_bridge(&self.main_id(), &name, "wav").await {
            Ok(()) => {
                rooms.track(
                    &name,
                    PendingRecording {
                        slug: self.slug.clone(),
                        number: self.number.clone(),
                        room_name: self.config.name.clone(),
                        started_at,
                        numbers: Vec::new(),
                        linkedid: None,
                        attempts: 0,
                        moved: None,
                    },
                );
                self.recording = Some(name);
                tracing::info!(room = %self.number, "conferenza: registrazione avviata");
            }
            Err(error) => tracing::warn!(
                room = %self.number,
                "conferenza: registrazione non avviata: {}",
                error.without_url()
            ),
        }
    }

    /// Aggiunge alla registrazione in corso chi è nel bridge della sala.
    fn note_parties(&self, rooms: &Rooms) {
        let Some(name) = self.recording.as_deref() else {
            return;
        };
        for member in self.members.values() {
            if member.place == Place::Main {
                rooms.add_party(name, &member.party);
            }
        }
    }

    async fn close(&mut self, ari: &dyn ServicesAri) {
        for (exists, id) in [(self.main, self.main_id()), (self.wait, self.wait_id())] {
            if exists && let Err(error) = ari.destroy_bridge(&id).await {
                tracing::debug!("conferenza: bridge: {}", error.without_url());
            }
        }
        self.main = false;
        self.wait = false;
        self.closed = true;
    }
}

/// Registrazione di una sala avviata e non ancora raccolta.
#[derive(Debug, Clone)]
struct PendingRecording {
    slug: String,
    number: String,
    room_name: String,
    started_at: DateTime,
    /// Numeri di chi è entrato durante il tratto, senza doppioni.
    numbers: Vec<String>,
    /// `linkedid` del primo partecipante.
    linkedid: Option<String>,
    /// Tentativi di raccolta falliti.
    attempts: u32,
    /// File già spostato nella cartella del tenant (relativo alla radice
    /// delle registrazioni) da un tentativo i cui metadati non si sono
    /// salvati.
    moved: Option<String>,
}

#[derive(Default)]
struct Registry {
    rooms: HashMap<(String, String), Shared>,
    /// Sale già segnalate per «attendi il moderatore» senza PIN moderatore.
    warned: HashSet<(String, String)>,
    /// Registrazioni delle sale da raccogliere, per nome.
    recordings: HashMap<String, PendingRecording>,
}

/// Registro delle sale aperte, per tenant e numero.
#[derive(Clone, Default)]
pub struct Rooms(Arc<std::sync::Mutex<Registry>>);

impl Rooms {
    fn registry(&self) -> std::sync::MutexGuard<'_, Registry> {
        // Nessuna sezione critica lascia il registro a metà.
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn get(&self, slug: &str, number: &str) -> Option<Shared> {
        self.registry()
            .rooms
            .get(&(slug.to_string(), number.to_string()))
            .cloned()
    }

    /// Sale in memoria del tenant `slug`.
    fn of_tenant(&self, slug: &str) -> Vec<Shared> {
        self.registry()
            .rooms
            .iter()
            .filter(|((owner, _), _)| owner == slug)
            .map(|(_, shared)| shared.clone())
            .collect()
    }

    fn track(&self, name: &str, pending: PendingRecording) {
        self.registry().recordings.insert(name.to_string(), pending);
    }

    fn add_party(&self, name: &str, party: &Party) {
        let mut registry = self.registry();
        let Some(pending) = registry.recordings.get_mut(name) else {
            return;
        };
        if let Some(number) = party.number.as_deref().filter(|n| !n.is_empty())
            && !pending.numbers.iter().any(|known| known == number)
        {
            pending.numbers.push(number.to_string());
        }
        if pending.linkedid.is_none() {
            pending.linkedid = party.linkedid.clone().filter(|l| !l.is_empty());
        }
    }

    fn pending(&self, name: &str) -> Option<PendingRecording> {
        self.registry().recordings.get(name).cloned()
    }

    /// Toglie la registrazione da raccogliere: solo chi la ottiene la
    /// raccoglie.
    fn take_recording(&self, name: &str) -> Option<PendingRecording> {
        self.registry().recordings.remove(name)
    }

    /// La sala `number` del tenant `slug` è aperta e bloccata.
    pub async fn is_locked(&self, slug: &str, number: &str) -> bool {
        match self.get(slug, number) {
            Some(shared) => {
                let room = shared.lock().await;
                !room.closed && room.locked
            }
            None => false,
        }
    }

    /// Lock della sala aperta, creata se non c'è.
    async fn open(&self, slug: &str, number: &str) -> OwnedMutexGuard<Room> {
        loop {
            let shared = self
                .registry()
                .rooms
                .entry((slug.to_string(), number.to_string()))
                .or_insert_with(|| Arc::new(Mutex::new(Room::new(slug, number))))
                .clone();
            let room = shared.lock_owned().await;
            if !room.closed {
                return room;
            }
            // Chiusa mentre si aspettava il lock: ormai è fuori dal registro.
        }
    }

    /// Toglie dal registro la sala `shared`, se è ancora quella.
    fn forget(&self, slug: &str, number: &str, shared: &Shared) {
        let mut registry = self.registry();
        let key = (slug.to_string(), number.to_string());
        if registry
            .rooms
            .get(&key)
            .is_some_and(|current| Arc::ptr_eq(current, shared))
        {
            registry.rooms.remove(&key);
        }
    }

    /// I partecipanti attendono il moderatore: solo se la sala lo chiede e
    /// ha un PIN moderatore, altrimenti nessuno potrebbe aprirla (un warn
    /// per sala).
    fn waits_for_admin(&self, slug: &str, config: &ConferenceRoom) -> bool {
        if !config.wait_for_admin {
            return false;
        }
        if config.admin_pin.is_some() {
            return true;
        }
        let key = (slug.to_string(), config.number.clone());
        if self.registry().warned.insert(key) {
            tracing::warn!(
                room = %config.number,
                "conferenza: «attendi il moderatore» senza PIN moderatore; non si attende"
            );
        }
        false
    }
}

/// Silenzia o riattiva un canale della sala (ARI, stato e record).
async fn apply_mute(
    room: &mut Room,
    ari: &dyn ServicesAri,
    db: &Database,
    channel: &str,
    muted: bool,
) -> Result<(), AriError> {
    if muted {
        ari.mute(channel, MuteDirection::In).await?;
    } else {
        ari.unmute(channel, MuteDirection::In).await?;
    }
    if let Some(member) = room.members.get_mut(channel) {
        member.muted = muted;
    }
    if let Err(error) = set_muted(db, channel, muted).await {
        tracing::warn!("conferenza: silenziato non salvato: {error}");
    }
    Ok(())
}

/// Raccoglie la registrazione `name`: file nella cartella del tenant e
/// metadati. Chi prende la registrazione in attesa la raccoglie; se lo
/// spostamento o il salvataggio non riescono la rimette in attesa, con il
/// punto in cui è il file, e riprova dopo [`COLLECT_RETRY`], fino a
/// [`COLLECT_ATTEMPTS`] tentativi (poi un `warn`).
async fn collect(context: &ServicesContext, name: &str) {
    if collect_once(context, name).await {
        let context = context.clone();
        let name = name.to_string();
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(COLLECT_RETRY).await;
                if !collect_once(&context, &name).await {
                    break;
                }
            }
        });
    }
}

/// Un tentativo di [`collect`]; `true` se la registrazione è tornata in
/// attesa per un altro tentativo.
async fn collect_once(context: &ServicesContext, name: &str) -> bool {
    let Some(mut pending) = context.conferences.take_recording(name) else {
        return false;
    };
    let Some(paths) = context.recording_paths() else {
        tracing::warn!(
            room = %pending.number,
            "conferenza: cartella dei dati sconosciuta; registrazione lasciata nello spool"
        );
        return false;
    };
    let Ok(slug) = TenantSlug::parse(&pending.slug) else {
        return false;
    };
    let db = context.mongo.tenant(&slug);
    let spool_file = format!("{name}.wav");
    let outcome = crate::recordings::store_room_recording(
        &db,
        slug.as_str(),
        &paths,
        &crate::recordings::RoomRecording {
            number: &pending.number,
            name: &pending.room_name,
            spool_file: &spool_file,
            started_at: pending.started_at,
            numbers: &pending.numbers,
            linkedid: pending.linkedid.as_deref().unwrap_or_default(),
            moved: pending.moved.as_deref(),
        },
    )
    .await;
    let moved = match outcome {
        RoomStore::Stored => return false,
        RoomStore::NotMoved => None,
        RoomStore::NotSaved { file } => Some(file),
    };
    if moved.is_some() {
        pending.moved = moved;
    }
    pending.attempts += 1;
    if pending.attempts >= COLLECT_ATTEMPTS {
        tracing::warn!(
            room = %pending.number,
            attempts = pending.attempts,
            moved = pending.moved.is_some(),
            "conferenza: registrazione della sala non salvata; tentativi finiti"
        );
        return false;
    }
    // Di nuovo in attesa: un altro tentativo più tardi (o il prossimo
    // evento) la riprende da dove è il file.
    context.conferences.track(name, pending);
    true
}

/// Raccoglie `name` dopo [`FINISH_GUARD`], se `RecordingFinished` non l'ha
/// già fatto.
fn collect_later(context: &ServicesContext, name: &str) {
    let context = context.clone();
    let name = name.to_string();
    tokio::spawn(async move {
        tokio::time::sleep(FINISH_GUARD).await;
        collect(&context, &name).await;
    });
}

/// Registrazione non più viva: si raccoglie se Asterisk l'ha salvata
/// (`GET /recordings/stored/{nome}`), altrimenti si lascia perdere.
async fn collect_stored(context: &ServicesContext, ari: &dyn ServicesAri, name: &str) {
    match ari.stored_recording_exists(name).await {
        Ok(true) => collect(context, name).await,
        Ok(false) => {
            if let Some(pending) = context.conferences.take_recording(name) {
                tracing::warn!(
                    room = %pending.number,
                    "conferenza: registrazione della sala non trovata in Asterisk"
                );
            }
        }
        Err(error) => {
            tracing::debug!("conferenza: registrazione salvata: {}", error.without_url());
            collect_later(context, name);
        }
    }
}

/// La sala si è svuotata: ferma la registrazione `name` se è viva (il file
/// si raccoglie a `RecordingFinished` o dopo la guardia), altrimenti la
/// cerca fra quelle salvate.
async fn end_recording(context: &ServicesContext, ari: &dyn ServicesAri, name: &str) {
    match ari.live_recording(name).await {
        Ok(true) => {
            if let Err(error) = ari.stop_recording(name).await {
                tracing::debug!(
                    "conferenza: fine della registrazione: {}",
                    error.without_url()
                );
            }
            collect_later(context, name);
        }
        Ok(false) => collect_stored(context, ari, name).await,
        Err(error) => {
            tracing::debug!("conferenza: registrazione viva: {}", error.without_url());
            collect_later(context, name);
        }
    }
}

/// `RecordingFinished` (o `RecordingFailed`) della registrazione di un
/// bridge: se è di una sala, la sala non la considera più in corso e il file
/// si raccoglie. Un evento ripetuto non fa nulla.
pub async fn recording_finished(context: &ServicesContext, name: &str) {
    let Some(pending) = context.conferences.pending(name) else {
        return;
    };
    if let Some(shared) = context.conferences.get(&pending.slug, &pending.number) {
        let mut room = shared.lock().await;
        if room.recording.as_deref() == Some(name) {
            // Finita da sola (il bridge della sala si è svuotato): il
            // prossimo ingresso ne apre una nuova.
            room.recording = None;
        }
    }
    collect(context, name).await;
}

/// `conf,{slug},{numero}`.
pub async fn conference(session: Session, args: &[String]) {
    match args {
        [_, slug, room] => join(session, slug, room).await,
        _ => {
            tracing::warn!("conferenza: argomenti non validi; ramo di riserva");
            super::to_fallback(session.ari.as_ref(), &session.channel).await;
        }
    }
}

/// Il canale della sessione entra nella sala `room` del tenant `slug`: PIN,
/// regole della sala e poi i tasti fino all'uscita (vedi il commento del
/// modulo). Tenant o sala sconosciuti: ramo di riserva.
pub async fn join(session: Session, slug: &str, room: &str) {
    let found = match tenant_db(&session.context, slug).await {
        Some((slug, db)) => match find_room(&db, room).await {
            Ok(Some(config)) => Some((slug, db, config)),
            Ok(None) => None,
            Err(error) => {
                tracing::warn!("conferenza: sala non letta: {error}");
                None
            }
        },
        None => None,
    };
    let Some((slug, db, config)) = found else {
        tracing::warn!("conferenza: tenant o sala sconosciuti; ramo di riserva");
        super::to_fallback(session.ari.as_ref(), &session.channel).await;
        return;
    };
    if let Err(error) = session.ari.answer(&session.channel).await {
        tracing::debug!("conferenza: risposta: {}", error.without_url());
    }
    let mut call = Call {
        session,
        slug: slug.as_str().to_string(),
        db,
        number: config.number.clone(),
        plays: 0,
    };
    let Some(role) = call.collect_role(&config).await else {
        return;
    };
    call.enter(config, role).await;
}

/// Un canale nella sala, dalla sua sessione.
struct Call {
    session: Session,
    slug: String,
    db: Database,
    number: String,
    plays: u32,
}

impl Call {
    fn ari(&self) -> Arc<dyn ServicesAri> {
        self.session.ari.clone()
    }

    fn channel(&self) -> String {
        self.session.channel.clone()
    }

    fn rooms(&self) -> Rooms {
        self.session.context.conferences.clone()
    }

    async fn hangup(&self) {
        if let Err(error) = self.session.ari.hangup(&self.session.channel).await {
            tracing::debug!("riaggancio: {}", error.without_url());
        }
    }

    /// L'evento dice che il canale non è più di questa sessione.
    fn gone(&self, event: &Option<SessionEvent>) -> bool {
        match event {
            None | Some(SessionEvent::Stop) => true,
            Some(SessionEvent::Stasis(
                StasisEvent::End { channel } | StasisEvent::Destroyed { channel, .. },
            )) => *channel == self.session.channel,
            _ => false,
        }
    }

    /// Riproduce sul canale; l'id della riproduzione se è partita.
    async fn play(&mut self, media: Vec<String>) -> Option<String> {
        self.plays += 1;
        let id = format!("ygg-confp-{}-{}", self.session.channel, self.plays);
        match self
            .session
            .ari
            .play(&self.session.channel, &id, &media)
            .await
        {
            Ok(()) => Some(id),
            Err(error) => {
                tracing::debug!("conferenza: prompt: {}", error.without_url());
                None
            }
        }
    }

    /// Riproduce e aspetta la fine; `false` se il canale se ne è andato.
    async fn play_and_wait(&mut self, media: Vec<String>) -> bool {
        let Some(id) = self.play(media).await else {
            return true;
        };
        let until = Instant::now() + PROMPT_GUARD;
        loop {
            let event = tokio::select! {
                event = self.session.next() => event,
                () = tokio::time::sleep_until(until) => return true,
            };
            match event {
                Some(SessionEvent::Stasis(StasisEvent::PlaybackFinished { id: done }))
                    if done == id =>
                {
                    return true;
                }
                event if self.gone(&event) => return false,
                _ => {}
            }
        }
    }

    async fn stop(&self, playback: &str) {
        if let Err(error) = self.session.ari.stop_playback(playback).await {
            tracing::debug!("conferenza: fine del prompt: {}", error.without_url());
        }
    }

    /// Ruolo dal PIN (vedi il commento del modulo); `None`: il canale è
    /// uscito o è stato chiuso dopo tre PIN sbagliati.
    async fn collect_role(&mut self, room: &ConferenceRoom) -> Option<Role> {
        if room.user_pin.is_none() && room.admin_pin.is_none() {
            return Some(Role::User);
        }
        for attempt in 1..=PIN_ATTEMPTS {
            let media = if attempt == 1 {
                sounds(&[sound::GET_PIN])
            } else {
                sounds(&[sound::INVALID_PIN, sound::GET_PIN])
            };
            let mut playing = self.play(media).await;
            let mut digits = String::new();
            // Durante il prompt vale solo il limite del prompt: i 5 s senza
            // tasti partono alla sua fine, alla sua interruzione o a ogni
            // cifra.
            let mut deadline = Instant::now()
                + if playing.is_some() {
                    PROMPT_GUARD
                } else {
                    PIN_IDLE
                };
            loop {
                let event = tokio::select! {
                    event = self.session.next() => event,
                    () = tokio::time::sleep_until(deadline) => {
                        if playing.take().is_some() {
                            // `PlaybackFinished` perso: si considera finito.
                            deadline = Instant::now() + PIN_IDLE;
                            continue;
                        }
                        break;
                    }
                };
                match event {
                    Some(SessionEvent::Stasis(StasisEvent::Dtmf { digit, .. })) => {
                        if let Some(id) = playing.take() {
                            self.stop(&id).await;
                        }
                        deadline = Instant::now() + PIN_IDLE;
                        if digit == "#" {
                            break;
                        }
                        if digit.len() == 1 && digit.chars().all(|c| c.is_ascii_digit()) {
                            digits.push_str(&digit);
                            if digits.len() >= PIN_MAX_DIGITS {
                                break;
                            }
                        }
                    }
                    Some(SessionEvent::Stasis(StasisEvent::PlaybackFinished { id }))
                        if playing.as_deref() == Some(id.as_str()) =>
                    {
                        playing = None;
                        deadline = Instant::now() + PIN_IDLE;
                    }
                    event if self.gone(&event) => return None,
                    _ => {}
                }
            }
            if let Some(id) = playing.take() {
                self.stop(&id).await;
            }
            if let Some(role) = pin_role(room, &digits) {
                return Some(role);
            }
            tracing::info!(room = %self.number, attempt, "conferenza: PIN errato");
        }
        if self.play_and_wait(sounds(&[sound::INVALID_PIN])).await {
            self.hangup().await;
        }
        None
    }

    /// Numero e `linkedid` del canale; un valore che non si legge manca.
    async fn party(&self) -> Party {
        let ari = self.session.ari.as_ref();
        let channel = self.session.channel.as_str();
        let read = |name: &'static str| async move {
            ari.get_variable(channel, name)
                .await
                .ok()
                .flatten()
                .filter(|value| !value.is_empty())
        };
        Party {
            number: read("CALLERID(num)").await,
            linkedid: read("CHANNEL(linkedid)").await,
        }
    }

    /// Audio dell'avviso di registrazione della sala: quello della libreria
    /// se c'è e si può suonare, altrimenti `conf-now-recording`.
    async fn record_announcement(&self, config: &ConferenceRoom) -> String {
        let Some(name) = config.record_announce_sound.as_deref() else {
            return sound::NOW_RECORDING.to_string();
        };
        let playable = validate_identifier(name).is_ok()
            && matches!(
                find_sound(&self.db, name).await,
                Ok(Some(found)) if found.origin != SoundOrigin::Pending
            );
        match self.session.context.data_dir() {
            Some(data_dir) if playable => format!(
                "sound:{}",
                sound_dir(data_dir, &self.slug).join(name).display()
            ),
            _ => {
                tracing::warn!(
                    room = %self.number,
                    "conferenza: audio dell'avviso di registrazione inesistente o da registrare; al suo posto quello di sistema"
                );
                sound::NOW_RECORDING.to_string()
            }
        }
    }

    /// Prompt di rifiuto, poi chiusura.
    async fn refuse(&mut self, prompt: Option<&str>) {
        if let Some(prompt) = prompt
            && !self.play_and_wait(sounds(&[prompt])).await
        {
            return;
        }
        self.hangup().await;
    }

    /// Ingresso con il ruolo `role`, poi i tasti fino all'uscita.
    async fn enter(mut self, config: ConferenceRoom, role: Role) {
        let ari = self.ari();
        let rooms = self.rooms();
        let channel = self.channel();
        let waits = rooms.waits_for_admin(&self.slug, &config);
        let party = if config.record {
            self.party().await
        } else {
            Party::default()
        };

        // Il posto si prende sotto il lock della sala: il massimo vale anche
        // per gli ingressi simultanei.
        let mut room = rooms.open(&self.slug, &self.number).await;
        let shared = OwnedMutexGuard::mutex(&room).clone();
        room.config = config.clone();
        let refusal = if room.ending {
            Some(None)
        } else if room.locked && role == Role::User {
            Some(Some(sound::LOCKED))
        } else if room.members.len() >= config.max_members as usize {
            Some(Some(sound::FULL))
        } else {
            None
        };
        if let Some(prompt) = refusal {
            if room.members.is_empty() {
                room.close(ari.as_ref()).await;
                rooms.forget(&self.slug, &self.number, &shared);
            }
            drop(room);
            tracing::info!(room = %self.number, "conferenza: ingresso rifiutato (bloccata o piena)");
            self.refuse(prompt).await;
            return;
        }
        room.members.insert(
            channel.clone(),
            Member {
                role,
                muted: false,
                place: Place::Joining,
                party,
            },
        );
        let present = room.in_main();
        let will_wait = waits && role == Role::User && !room.admin_in_main();
        let recorded = room.config.record;
        // Record e silenziato d'ingresso sotto il lock: un comando del
        // pannello (che prende lo stesso lock) arriva dopo e non viene
        // sovrascritto. Lo stato cambia solo se ARI ha silenziato.
        if let Err(error) = join_session(&self.db, &self.number, &channel, role).await {
            tracing::warn!("conferenza: sessione non salvata: {error}");
        }
        if config.muted_on_join
            && role == Role::User
            && let Err(error) = apply_mute(&mut room, ari.as_ref(), &self.db, &channel, true).await
        {
            tracing::warn!(
                room = %self.number,
                "conferenza: silenziato d'ingresso non applicato: {}",
                error.without_url()
            );
        }
        drop(room);

        // L'avviso di registrazione, solo a chi entra, prima di tutto.
        let mut media = Vec::new();
        if recorded {
            media.push(self.record_announcement(&config).await);
        }
        if will_wait {
            media.push(sound::WAIT_FOR_LEADER.to_string());
        } else if config.announce_count {
            if present == 0 {
                media.push(sound::ONLY_PERSON.to_string());
            } else {
                media.extend([
                    sound::THERE_ARE.to_string(),
                    format!("number:{present}"),
                    sound::OTHER_IN_PARTY.to_string(),
                ]);
            }
        }
        let alive = media.is_empty() || self.play_and_wait(media).await;
        if !alive {
            self.depart(&shared).await;
            return;
        }

        let mut room = shared.lock().await;
        if room.ending || !room.members.contains_key(&channel) {
            // Sala chiusa (o canale espulso) durante l'annuncio.
            drop(room);
            self.hangup().await;
            self.depart(&shared).await;
            return;
        }
        let wait_now = waits && role == Role::User && !room.admin_in_main();
        if let Err(error) = room.put(ari.as_ref(), &channel, wait_now).await {
            tracing::warn!(
                room = %self.number,
                "conferenza: canale non entrato nel bridge: {}",
                error.without_url()
            );
            drop(room);
            self.hangup().await;
            self.depart(&shared).await;
            return;
        }
        if role == Role::Admin {
            room.release_waiting(ari.as_ref()).await;
        }
        room.ensure_recording(ari.as_ref(), &rooms).await;
        room.note_parties(&rooms);
        if !wait_now && config.join_leave_sound && room.in_main() > 1 {
            room.play_on_main(ari.as_ref(), sound::JOIN).await;
        }
        room.refresh_music(ari.as_ref()).await;
        drop(room);
        tracing::info!(room = %self.number, ?role, waiting = wait_now, "conferenza: ingresso");
        self.in_room(shared, role).await;
    }

    /// Tasti in sala fino all'uscita.
    async fn in_room(mut self, shared: Shared, role: Role) {
        loop {
            let event = self.session.next().await;
            match event {
                Some(SessionEvent::Stasis(StasisEvent::Dtmf { digit, .. })) => {
                    match digit.as_str() {
                        "1" => self.toggle_mute(&shared).await,
                        "*" if role == Role::Admin => self.toggle_lock(&shared).await,
                        "#" => {
                            self.hangup().await;
                            break;
                        }
                        _ => {}
                    }
                }
                event if self.gone(&event) => break,
                _ => {}
            }
        }
        self.depart(&shared).await;
    }

    async fn toggle_mute(&mut self, shared: &Shared) {
        let ari = self.ari();
        let channel = self.channel();
        let mut room = shared.lock().await;
        let Some(muted) = room.members.get(&channel).map(|member| !member.muted) else {
            return;
        };
        match apply_mute(&mut room, ari.as_ref(), &self.db, &channel, muted).await {
            Ok(()) => {
                drop(room);
                let prompt = if muted { sound::MUTED } else { sound::UNMUTED };
                self.play(sounds(&[prompt])).await;
            }
            Err(error) => tracing::debug!("conferenza: silenziato: {}", error.without_url()),
        }
    }

    async fn toggle_lock(&mut self, shared: &Shared) {
        let locked = {
            let mut room = shared.lock().await;
            room.locked = !room.locked;
            room.locked
        };
        tracing::info!(room = %self.number, locked, "conferenza: sala bloccata o sbloccata");
        let prompt = if locked {
            sound::LOCKED_NOW
        } else {
            sound::UNLOCKED_NOW
        };
        self.play(sounds(&[prompt])).await;
    }

    /// Il canale esce: record tolto, regole dell'ultimo moderatore, musica,
    /// e con l'ultimo canale la sala si chiude.
    async fn depart(&self, shared: &Shared) {
        let ari = self.ari();
        let ari = ari.as_ref();
        let rooms = self.rooms();
        let channel = self.channel();
        let mut room = shared.lock().await;
        let Some(member) = room.members.remove(&channel) else {
            return;
        };
        if let Err(error) = leave_session(&self.db, &channel).await {
            tracing::warn!("conferenza: sessione non tolta: {error}");
        }
        if !room.ending {
            if member.place == Place::Main && room.config.join_leave_sound && room.in_main() > 0 {
                room.play_on_main(ari, sound::LEAVE).await;
            }
            if member.role == Role::Admin && !room.has_admin() {
                if room.config.end_on_admin_leave {
                    tracing::info!(room = %self.number, "conferenza: uscito l'ultimo moderatore; sala chiusa");
                    room.ending = true;
                    for other in room.members.keys() {
                        if let Err(error) = ari.hangup(other).await {
                            tracing::debug!("riaggancio: {}", error.without_url());
                        }
                    }
                } else if rooms.waits_for_admin(&room.slug, &room.config) {
                    room.send_back(ari).await;
                }
            }
        }
        if room.members.is_empty() {
            // Prima della distruzione del bridge, che la chiuderebbe.
            if let Some(name) = room.recording.take() {
                end_recording(&self.session.context, ari, &name).await;
            }
            room.close(ari).await;
            rooms.forget(&self.slug, &self.number, shared);
        } else {
            room.refresh_music(ari).await;
        }
    }
}

/// Comandi del pannello su una sala aperta (Task 8). Ogni comando su un
/// canale controlla prima, nelle sessioni di `conference_sessions` del
/// tenant, che il canale sia di quella sala: altrimenti `NotFound`.
#[derive(Clone)]
pub struct ConferenceControl {
    context: ServicesContext,
    ari: Arc<dyn ServicesAri>,
}

impl ConferenceControl {
    pub fn new(context: ServicesContext, ari: Arc<dyn ServicesAri>) -> Self {
        Self { context, ari }
    }

    /// Database del tenant, se `channel` è in sessione nella sala `room`.
    async fn member(
        &self,
        slug: &TenantSlug,
        room: &str,
        channel: &str,
    ) -> Result<Database, ServiceError> {
        let db = self.context.mongo.tenant(slug);
        let found = list_sessions(&db, Some(room))
            .await
            .map_err(internal)?
            .iter()
            .any(|session| session.channel == channel && session.room == room);
        if found {
            Ok(db)
        } else {
            Err(ServiceError::NotFound)
        }
    }

    async fn set_mute(
        &self,
        slug: &TenantSlug,
        room: &str,
        channel: &str,
        muted: bool,
    ) -> Result<(), ServiceError> {
        let db = self.member(slug, room, channel).await?;
        let ari = self.ari.as_ref();
        match self.context.conferences.get(slug.as_str(), room) {
            Some(shared) => {
                let mut state = shared.lock().await;
                apply_mute(&mut state, ari, &db, channel, muted)
                    .await
                    .map_err(unavailable)
            }
            None => {
                let mut state = Room::new(slug.as_str(), room);
                apply_mute(&mut state, ari, &db, channel, muted)
                    .await
                    .map_err(unavailable)
            }
        }
    }

    /// Silenzia il canale `channel` della sala `room`.
    pub async fn mute(
        &self,
        slug: &TenantSlug,
        room: &str,
        channel: &str,
    ) -> Result<(), ServiceError> {
        self.set_mute(slug, room, channel, true).await
    }

    /// Riattiva il canale `channel` della sala `room`.
    pub async fn unmute(
        &self,
        slug: &TenantSlug,
        room: &str,
        channel: &str,
    ) -> Result<(), ServiceError> {
        self.set_mute(slug, room, channel, false).await
    }

    /// Espelle il canale `channel` della sala `room` (lo chiude: la sua
    /// sessione fa l'uscita).
    pub async fn kick(
        &self,
        slug: &TenantSlug,
        room: &str,
        channel: &str,
    ) -> Result<(), ServiceError> {
        self.member(slug, room, channel).await?;
        tracing::info!(room = %room, "conferenza: canale espulso dal pannello");
        self.ari.hangup(channel).await.map_err(unavailable)
    }

    /// Blocca (`locked`) o sblocca la sala aperta `room`; `NotFound` se non
    /// è aperta.
    pub async fn lock(
        &self,
        slug: &TenantSlug,
        room: &str,
        locked: bool,
    ) -> Result<(), ServiceError> {
        let shared = self
            .context
            .conferences
            .get(slug.as_str(), room)
            .ok_or(ServiceError::NotFound)?;
        let mut state = shared.lock().await;
        if state.closed {
            return Err(ServiceError::NotFound);
        }
        state.locked = locked;
        tracing::info!(room = %room, locked, "conferenza: sala bloccata o sbloccata dal pannello");
        Ok(())
    }

    /// Chiude la sala `room`: tutti i canali sono chiusi. `NotFound` se non
    /// c'è nessuno.
    pub async fn end(&self, slug: &TenantSlug, room: &str) -> Result<(), ServiceError> {
        let mut channels: Vec<String> = Vec::new();
        if let Some(shared) = self.context.conferences.get(slug.as_str(), room) {
            let mut state = shared.lock().await;
            if !state.closed {
                state.ending = true;
                channels.extend(state.members.keys().cloned());
            }
        }
        let db = self.context.mongo.tenant(slug);
        for session in list_sessions(&db, Some(room)).await.map_err(internal)? {
            if !channels.contains(&session.channel) {
                channels.push(session.channel);
            }
        }
        if channels.is_empty() {
            return Err(ServiceError::NotFound);
        }
        tracing::info!(room = %room, "conferenza: sala chiusa dal pannello");
        let mut failure = None;
        for channel in &channels {
            if let Err(error) = self.ari.hangup(channel).await {
                failure = Some(unavailable(error));
            }
        }
        match failure {
            Some(error) => Err(error),
            None => Ok(()),
        }
    }
}

/// Quanto ha fatto la riconciliazione delle sale di un tenant.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct ConferenceReport {
    /// Canali vivi ripresi da una sessione nuova.
    pub adopted: usize,
    /// Sessioni tolte (canale sparito o fuori dai bridge della sala).
    pub removed: usize,
    /// Bridge di sale senza stato in memoria distrutti.
    pub bridges: usize,
}

/// Riconcilia le sale del tenant `slug` (vedi il commento del modulo).
/// Ripetibile; una sessione il cui canale è di una sessione viva non si
/// tocca.
pub(crate) async fn reconcile_tenant(
    context: &ServicesContext,
    ari: &Arc<dyn ServicesAri>,
    sessions: &Sessions,
    live: &HashSet<&str>,
    bridges: &[AriBridge],
    slug: &TenantSlug,
) -> Result<ConferenceReport, ServiceError> {
    let db = context.mongo.tenant(slug);
    let rooms = &context.conferences;
    let mut report = ConferenceReport::default();
    let mut failure = None;
    let in_bridge = |id: &str, channel: &str| {
        bridges
            .iter()
            .any(|bridge| bridge.id == id && bridge.channels.iter().any(|c| c == channel))
    };
    for record in list_sessions(&db, None).await.map_err(internal)? {
        if sessions.get(&record.channel).is_some() {
            continue;
        }
        let main = bridge_id(slug.as_str(), &record.room);
        let wait = wait_bridge_id(slug.as_str(), &record.room);
        let place = if in_bridge(&main, &record.channel) {
            Some(Place::Main)
        } else if in_bridge(&wait, &record.channel) {
            Some(Place::Waiting)
        } else {
            None
        };
        let config = match place {
            Some(_) if live.contains(record.channel.as_str()) => {
                match find_room(&db, &record.room).await {
                    Ok(config) => config,
                    Err(error) => {
                        failure = Some(internal(error));
                        continue;
                    }
                }
            }
            _ => None,
        };
        let (Some(place), Some(config)) = (place, config) else {
            // Canale sparito, fuori dalla sala o sala cancellata: un canale
            // vivo senza sessione va poi alla sua riserva.
            match leave_session(&db, &record.channel).await {
                Ok(_) => report.removed += 1,
                Err(error) => failure = Some(internal(error)),
            }
            continue;
        };
        let mut room = rooms.open(slug.as_str(), &record.room).await;
        let shared = OwnedMutexGuard::mutex(&room).clone();
        room.config = config;
        room.main = bridges.iter().any(|bridge| bridge.id == main);
        room.wait = bridges.iter().any(|bridge| bridge.id == wait);
        // Stato della musica sconosciuto: la si ferma se non si è soli.
        room.main_moh = true;
        room.members.insert(
            record.channel.clone(),
            Member {
                role: record.role,
                muted: record.muted,
                place,
                party: Party::default(),
            },
        );
        room.refresh_music(ari.as_ref()).await;
        let session = Session::open(
            &record.channel,
            ari.clone(),
            context.clone(),
            sessions.clone(),
        );
        drop(room);
        let call = Call {
            session,
            slug: slug.as_str().to_string(),
            db: db.clone(),
            number: record.room.clone(),
            plays: 0,
        };
        tokio::spawn(call.in_room(shared, record.role));
        report.adopted += 1;
    }
    // Registrazione delle sale con partecipanti vivi nel bridge della sala:
    // quella viva continua, quella sparita si raccoglie e se ne apre una
    // nuova (scostamento 1 della spec delle registrazioni). Una sala senza
    // partecipanti vivi la chiude l'uscita delle sue sessioni.
    for shared in rooms.of_tenant(slug.as_str()) {
        let mut room = shared.lock().await;
        let present = room.members.iter().any(|(channel, member)| {
            member.place == Place::Main && live.contains(channel.as_str())
        });
        if room.closed || !room.config.record || !room.main || !present {
            continue;
        }
        if let Some(name) = room.recording.clone() {
            match ari.live_recording(&name).await {
                Ok(true) => continue,
                Ok(false) => {
                    room.recording = None;
                    let (context, ari) = (context.clone(), ari.clone());
                    tokio::spawn(async move {
                        collect_stored(&context, ari.as_ref(), &name).await;
                    });
                }
                Err(error) => {
                    failure = Some(unavailable(error));
                    continue;
                }
            }
        }
        room.ensure_recording(ari.as_ref(), rooms).await;
        room.note_parties(rooms);
    }
    for bridge in bridges {
        let Some(number) = room_of(&bridge.id, slug.as_str()) else {
            continue;
        };
        if rooms.get(slug.as_str(), number).is_none() {
            match ari.destroy_bridge(&bridge.id).await {
                Ok(()) => report.bridges += 1,
                Err(error) => failure = Some(unavailable(error)),
            }
        }
    }
    match failure {
        Some(error) => Err(error),
        None => Ok(report),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bridge_names_round_trip() {
        assert_eq!(bridge_id("acme", "900"), "ygg-conf-acme-900");
        assert_eq!(wait_bridge_id("acme", "900"), "ygg-confwait-acme-900");
        assert_eq!(room_of("ygg-conf-acme-900", "acme"), Some("900"));
        assert_eq!(room_of("ygg-confwait-acme-900", "acme"), Some("900"));
        assert_eq!(room_of("ygg-conf-acme-2-900", "acme"), None);
        assert_eq!(room_of("ygg-conf-acme-2-900", "acme-2"), Some("900"));
        assert_eq!(room_of("ygg-page-x", "acme"), None);
    }
}
