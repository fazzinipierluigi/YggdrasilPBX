//! Collettore del registro chiamate: trasforma gli eventi ARI
//! ([`CallEvent`]) in chiamate concluse ([`CompletedCall`]) con il percorso
//! ordinato dei passaggi ([`RawStep`]).
//!
//! È puro: nessun I/O e nessun accesso al database. Tenant, nomi degli
//! interni e natura definitiva dei numeri li risolve chi riceve le chiamate
//! concluse, a partire dai dati grezzi dei canali ([`ChannelInfo`]).
//!
//! **Raggruppamento.** Una chiamata è l'insieme dei canali con lo stesso
//! `linkedid` (`channelvars["CHANNEL(linkedid)"]`, richiesto in `ari.conf`).
//! Un canale già visto resta nella sua chiamata anche se Asterisk gliene
//! cambia il `linkedid` entrando in un bridge. Ripiego se il `linkedid`
//! manca: il `peer` di un `Dial` si unisce alla chiamata del suo `caller`;
//! ogni altro canale fa chiamata a sé con il proprio id come `linkedid`.
//!
//! **Chiusura.** Una chiamata si chiude quando l'ultimo suo canale è
//! distrutto. Alla perdita della sessione ARI (`Disconnected`) le chiamate
//! aperte diventano incomplete; alla sessione successiva (`Connected`) quelle
//! senza più canali nell'istantanea si chiudono come `Interrupted`, e i
//! canali sconosciuti dell'istantanea aprono una chiamata già incompleta.
//! [`Collector::shutdown`] chiude tutte le aperte come `Interrupted`. Una
//! chiamata interrotta non riceve passaggi inventati: niente uscita dalla
//! coda né chiusura di squilli rimasti aperti.
//!
//! **Trasferimenti.** Il cieco è un passaggio `transfer` della stessa
//! chiamata. Con consultazione, i canali della chiamata di consultazione
//! passano alla chiamata del chiamante originale (quella del `transferee`),
//! che riceve un solo passaggio `transfer`; la consultazione non produce
//! record e i suoi passaggi non entrano nel percorso. Il passaggio registra
//! anche chi ha trasferito (`from`). La direzione resta quella di prima del
//! trasferimento: una rotta in uscita dopo un trasferimento non rende
//! `Outbound` una chiamata interna.
//!
//! **Ordine.** Stasis non garantisce l'ordine fra gli eventi di canali
//! diversi: un `Dial` finale arrivato dopo la distruzione del peer corregge
//! l'esito di ripiego dello squillo; gli eventi tardivi dei canali delle
//! ultime chiamate chiuse si ignorano.
//!
//! **Postazioni condivise.** Il marcatore `hotdesk` del primo canale (la
//! postazione occupata che chiama) fa dell'occupante il chiamante; nel
//! percorso resta un passaggio `hotdesk` con la postazione (`subject`) e
//! l'occupante (`detail`).
//!
//! **Cellulare.** Il canale `Local/{numero}@tenant-{slug}-mob_{interno}`
//! fa parte della chiamata all'interno (stesso `linkedid`; senza, le due
//! gambe stanno insieme). Lo squillo del cellulare è un solo passaggio
//! `ring` con il numero esterno e `detail` = `cellulare`: comincia con il
//! marcatore `ring` della gamba `;2` (dopo il ritardo) e si chiude con il
//! `Dial` dell'interno verso la gamba `;1`. Gli altri marcatori della gamba
//! (rotta e trunk in uscita) e il suo `Dial` verso il trunk non entrano nel
//! percorso e non rendono la chiamata `Outbound`; se il cellulare risponde,
//! a chiudere la chiamata è il suo canale verso il trunk.
//!
//! **Applicazioni di chiamata.** IVR, ring group, code e follow-me sono
//! passaggi dai loro marcatori, che restano dati non fidati: campi limitati
//! a [`MAX_MARKER_FIELD`] caratteri, senza caratteri di controllo, al massimo
//! [`MAX_CALL_STEPS`] passaggi per chiamata; un marcatore senza i campi
//! necessari si ignora. I canali `Local` interni di queste applicazioni
//! (`rg_…`, `fm_…`, `ext_out`, `sys_agent`) non sono squilli: lo squillo è il
//! `Dial` che fanno verso il telefono o il trunk. Il marcatore `answered`
//! del ring group e del follow-me viene dal canale che risponde, nella
//! stessa chiamata per `linkedid`. Per un'uscita esterna è lui la risposta:
//! il `Dial ANSWER` verso il trunk arriva prima della conferma «premi 1», e
//! senza conferma Asterisk chiude la gamba con `ABORT`. Un'uscita esterna non rende `Outbound` la
//! chiamata. Il numero di una destinazione esterna sta in `detail` come
//! `numero …`, e il servizio del registro lo censura.
//!
//! **Parcheggio, paging e filtro segretaria** (Fase 2, pezzo 4). Il
//! runtime (`call_services`) scrive sulla chiamata parcheggiata la variabile
//! [`PARK_STEP_VAR`] (`parked:{lotto}:{slot}` all'ingresso, `timeout:…`
//! all'uscita per scadenza): il suo `ChannelVarset` dà i passaggi `parked` e
//! `park_timeout`. La ripresa è una chiamata nuova, di chi compone lo slot:
//! il runtime mette i due canali in un bridge `ygg-park-…`, e quando due
//! chiamate diverse vi entrano la seconda si unisce alla parcheggiata, che
//! riceve un solo passaggio `retrieved` (i passaggi della chiamata di chi
//! riprende non entrano nel percorso, come nella consultazione). Il paging
//! è il bridge `ygg-page-{canale di chi chiama}`: quando chi chiama vi entra
//! la chiamata risulta risposta e riceve il passaggio `paging` (il gruppo
//! viene dagli argomenti di `Stasis()` del canale). I telefoni chiamati
//! (`ygg-pm-…`) sono canali di servizio: restano nella chiamata di chi
//! chiama, ma non sono gambe (niente squilli, risposte o chiusure, e non
//! entrano nell'elenco dei canali del record), come le gambe `Local` del
//! ritorno a chi ha parcheggiato. I passaggi `screened` e
//! `passed_by_secretary` del filtro vengono dai marcatori `YggStep` del
//! dialplan.
//!
//! **Chiamate in Stasis** (Fase 4, pezzo 4). Il `Dial()` di un interno passa
//! dall'applicazione `yggdrasil-calls`: chi chiama entra nel bridge
//! `ygg-call-{uniqueid}` del server, e la gamba
//! `Local/{uniqueid}@tenant-{slug}-sys_dleg` fa il `Dial()` vero dal suo
//! `;2`. Le due gambe sono canali di servizio come i telefoni del paging; il
//! `Dial` senza `caller` verso il `;1` (l'operazione `dial` di ARI) non è uno
//! squillo; il `Dial` del `;2` vale come quello di chi chiama, con l'interno
//! composto preso da `YGG_SC_ORIGIN` di chi chiama (`<context>,<exten>`, sul
//! canale con l'`uniqueid` dell'exten della gamba). Il bridge del server non
//! è un passaggio. Il record è lo stesso del `Dial()` classico.
//!
//! **Comandi sulle chiamate** (Fase 4, pezzo 5, spec §10.3). Le gambe
//! `Local` del server verso `sys_c2cring`, `sys_cmd_`, `sys_cmdtr_` e
//! `sys_cmdas_` sono gambe interne come `sys_dleg`; il `Dial` del `;2` di una
//! gamba dei comandi vale come un `Dial` della chiamata. Nel click-to-call il
//! primo canale è il `;1` della gamba d'anello: chiama l'interno `A` (exten
//! della gamba o marcatore `click_to_call`) verso `D` (`YGG_C2C_TO`), e lo
//! squillo di `A` (il `Dial` del `;2` d'anello) è il passo `click_to_call`,
//! mai un `ring` né una risposta. Il marcatore `api_transfer` del server apre
//! il passo `transfer` di oggi verso la destinazione della consultazione;
//! `api_hold`, `api_resume` e il bridge d'attesa `ygg-hold-*` non sono passi.
//!
//! Il marcatore `dnd` dell'exten di un interno chiamato direttamente apre il
//! passo `dnd` (subject l'interno, esito `Success`); seguono i passi
//! dell'uscita (casella, follow-me) o la chiusura per occupato. I membri dei
//! ring group e gli operatori delle code in non disturbare non hanno passi.
//!
//! I log riportano solo id dei canali e `linkedid`: mai numeri né nomi.

use std::borrow::Borrow;
use std::collections::{HashMap, HashSet, VecDeque};

use yggdrasil_ari::{
    AriCallEvent, AriChannel, CallEvent, endpoint_of, identifier_of, parse_ari_time_ms,
};
use yggdrasil_telephony::cdr::record::{Direction, OutcomeKind};
use yggdrasil_telephony::config_gen::{
    C2C_TO_VAR, MARKER_API_TRANSFER, MARKER_CLICK_TO_CALL, MARKER_DND, PARK_STEP_VAR,
    REFUSED_NUMBER_CAUSES, SC_ORIGIN_VAR, SERVICES_APP,
};
use yggdrasil_telephony::context_names::TENANT_PREFIX;

use crate::call_services::paging::{PAGE_BRIDGE_PREFIX, PAGE_MEMBER_PREFIX};
use crate::call_services::parking::PARK_BRIDGE_PREFIX;

mod markers;
mod names;
mod step;

pub use step::{StepKind, StepOutcome};

use names::{
    c2c_extension, dialed_extension, filter_did, gosub_origin_arg, identifier, is_app_leg,
    is_c2c_ring_leg, is_command_leg, is_dial_subroutine, is_external_leg, is_mobile_leg,
    is_mobile_second_leg, is_outbound_route_context, is_server_leg, local_app_context, local_exten,
    local_leg, local_siblings, mobile_owner, origin_extension, ring_subject, server_leg_caller,
};

/// Nome dei `UserEvent` scritti nel dialplan generato.
const MARKER_EVENT: &str = "YggStep";

/// `detail` del passaggio `ring` verso il cellulare di un interno.
const MOBILE_DETAIL: &str = "cellulare";
/// Prefisso del context in cui nasce una chiamata in entrata da un trunk.
const TRUNK_CONTEXT_PREFIX: &str = "from-trunk-";
/// Stati intermedi di un `Dial`: lo squillo resta aperto.
const DIAL_PROGRESS: [&str; 3] = ["RINGING", "PROGRESS", "PROCEEDING"];
/// Cause Q.850 di una chiusura regolare: normale, occupato, nessuna
/// risposta, rifiutata. Il CANCEL del chiamante (causa 127 su Asterisk
/// 22.11) si riconosce dal `Dial` finale `CANCEL`, non dalla causa.
const REGULAR_CAUSES: [i32; 4] = [16, 17, 19, 21];
/// Canali delle chiamate chiuse ricordati per ignorarne gli eventi tardivi.
const RECENTLY_CLOSED: usize = 1024;
/// Lunghezza massima, in caratteri, di un campo di un marcatore.
const MAX_MARKER_FIELD: usize = 80;
/// Lunghezza massima di un percorso in un marcatore.
const MAX_PATH_FIELD: usize = 512;
/// Tratti registrati tenuti per ogni chiamata.
const MAX_CALL_RECORDINGS: usize = 64;
/// Passaggi tenuti per ogni chiamata: oltre, il percorso è incompleto, ma
/// esito, risposta, uscita dalla coda aperta e chiusura restano.
const MAX_CALL_STEPS: usize = 500;
/// Canali tenuti per ogni chiamata: oltre, si scordano quelli già chiusi.
const MAX_CALL_CHANNELS: usize = 128;
/// Ultimi squilli sempre ricordati: decidono chi ha chiuso la chiamata.
const KEPT_RINGS: usize = 16;
/// Squillo oltre il tetto dei passaggi: non ha un passaggio da aggiornare.
const NO_STEP: usize = usize::MAX;
/// Prefissi dei context delle gambe dei comandi (`{prefisso}{interno}`).
const COMMAND_APPS: [&str; 3] = ["sys_cmd_", "sys_cmdtr_", "sys_cmdas_"];

/// Dati grezzi di un canale della chiamata.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelInfo {
    pub id: String,
    /// Nome del canale, per esempio `PJSIP/acme-100-00000001`.
    pub name: String,
    /// Endpoint del canale (`acme-100`), dal nome.
    pub endpoint: String,
    /// Context e exten del dialplan alla prima apparizione del canale.
    pub context: String,
    pub exten: String,
    /// CallerID alla prima apparizione (il dialplan in uscita lo cambia).
    pub caller_number: String,
    pub caller_name: String,
    /// Ultima linea connessa nota.
    pub connected_number: String,
    pub connected_name: String,
}

/// Passaggio del percorso, con l'istante assoluto in millisecondi Unix.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawStep {
    pub at_ms: i64,
    pub kind: StepKind,
    pub subject: String,
    /// `subject` è un numero esterno (da censurare). Per i trasferimenti è
    /// una stima del collettore: chi conosce gli interni del tenant la
    /// corregge.
    pub subject_external: bool,
    pub outcome: Option<StepOutcome>,
    pub duration_ms: Option<i64>,
    pub detail: Option<String>,
    /// Solo per `transfer`: l'interno (senza slug) che ha trasferito.
    pub from: Option<String>,
    /// Nome della coda o passo del follow-me (vedi `Step::name`).
    pub name: Option<String>,
}

/// Tratto registrato segnalato dal marcatore `recording` del dialplan. Per
/// una regola ci sono `file` (assoluto) e `start_s`; per il tasto in
/// chiamata `linkedid` (prefisso dei file) e `last`. `end_s` è l'istante di
/// fine (epoch, secondi).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawRecording {
    /// Tipo di origine: `inbound_route`, `outbound_route`, `queue`,
    /// `extension` o `on_demand`.
    pub origin: String,
    /// Oggetto (rotta, numero della coda) o interno.
    pub subject: String,
    pub file: Option<String>,
    pub start_s: Option<i64>,
    pub linkedid: Option<String>,
    pub last: Option<String>,
    pub end_s: i64,
}

/// Chiamata conclusa, pronta per diventare un record.
#[derive(Debug, Clone, PartialEq)]
pub struct CompletedCall {
    pub linkedid: String,
    pub channels: Vec<ChannelInfo>,
    pub started_ms: i64,
    pub answered_ms: Option<i64>,
    pub ended_ms: i64,
    pub direction: Direction,
    /// CallerID del primo canale.
    pub caller_number: String,
    pub caller_name: String,
    /// In entrata il DID e il nome della rotta; in uscita il numero mandato
    /// al trunk (primo squillo esterno; senza squillo il numero composto);
    /// altrimenti il numero composto dal primo canale. Nessun nome fuori
    /// dall'entrata.
    pub callee_number: String,
    pub callee_name: String,
    pub outcome: OutcomeKind,
    /// Interno (senza slug) che ha risposto per primo.
    pub answered_by: Option<String>,
    pub incomplete: bool,
    pub steps: Vec<RawStep>,
    /// Tratti registrati, uno per marcatore `recording`.
    pub recordings: Vec<RawRecording>,
}

/// Stato di un canale dentro una chiamata aperta.
#[derive(Debug, Clone)]
struct ChannelState {
    info: ChannelInfo,
    /// Canale verso o da un trunk (entrata da `from-trunk-…` o squillo
    /// verso `…@{slug}-{trunk}`).
    trunk: bool,
    live: bool,
    /// Primo `ChannelHangupRequest`: istante e causa.
    hangup_request: Option<(i64, Option<i32>)>,
    /// Ordine di arrivo di quel `ChannelHangupRequest`: a pari istante (al
    /// millisecondo capita spesso) ha chiuso chi è arrivato prima.
    hangup_seq: u64,
    /// `ChannelDestroyed`: istante, causa e testo.
    destroyed: Option<(i64, i32, String)>,
    /// Canale di servizio (telefono chiamato dal paging): resta nella
    /// chiamata ma non è una gamba.
    service: bool,
}

/// Squillo verso un peer: indice del passaggio `ring` e stato.
#[derive(Debug, Clone, Copy)]
struct Ring {
    step: usize,
    state: RingState,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RingState {
    Open,
    /// Chiuso "nessuna risposta" dalla distruzione del peer, senza `Dial`
    /// finale: un `Dial` finale tardivo lo corregge.
    DestroyFallback,
    /// Chiuso dal `Dial` finale.
    Closed,
}

/// Tentativo in corso su un trunk di una rotta in uscita: il canale del
/// trunk e gli indici dei passaggi che produce (`outbound_trunk` con più
/// trunk, e lo squillo).
#[derive(Debug, Clone)]
struct TrunkAttempt {
    trunk: String,
    peer: String,
    steps: Vec<usize>,
}

/// Tentativo su un trunk che non ha portato la chiamata (marcatore
/// `trunk_try` non disponibile, congestionato o pieno): diventa un
/// passaggio `trunk_try` se segue un tentativo su un altro trunk.
#[derive(Debug, Clone)]
struct FailedAttempt {
    at_ms: i64,
    trunk: String,
    outcome: StepOutcome,
    /// Canale e passaggi del tentativo, se il `Dial` c'è stato (un trunk
    /// pieno non viene chiamato).
    peer: Option<String>,
    steps: Vec<usize>,
}

/// Coda in cui il chiamante sta aspettando.
#[derive(Debug, Clone)]
struct OpenQueue {
    number: String,
    /// Nome della coda, dal marcatore (assente nei dialplan precedenti).
    name: Option<String>,
    entered_ms: i64,
    /// Canale che ha incontrato il marcatore (il chiamante in coda).
    channel: String,
    /// Il marcatore ha il campo `name` (anche vuoto): dialplan con i
    /// passaggi nuovi.
    named_marker: bool,
    /// L'ingresso è nel percorso: l'uscita ci va anche oltre il tetto.
    logged: bool,
}

#[derive(Debug, Clone)]
struct OpenCall {
    /// Versione data da [`OpenCalls`] a ogni accesso in scrittura.
    version: u64,
    linkedid: String,
    /// Chiamata aperta senza `linkedid` (vedi il ripiego nel modulo).
    without_linkedid: bool,
    channels: Vec<ChannelState>,
    started_ms: i64,
    last_ms: i64,
    answered_ms: Option<i64>,
    answered_by: Option<String>,
    incomplete: bool,
    steps: Vec<RawStep>,
    recordings: Vec<RawRecording>,
    /// Squilli: peer → passaggio e stato. Resta dopo la chiusura dello
    /// squillo, per il `Dial` finale che arriva dopo la distruzione del peer.
    rings: HashMap<String, Ring>,
    /// Soggetto di ogni squillo: peer → (soggetto, esterno).
    ring_subjects: HashMap<String, (String, bool)>,
    /// Chi ha avviato ogni squillo: peer → canale del `Dial`.
    ring_callers: HashMap<String, String>,
    /// Stato finale di ogni squillo chiuso dal `Dial`: peer → `dialstatus`.
    ring_status: HashMap<String, String>,
    /// Peer degli squilli, nell'ordine in cui sono iniziati.
    ring_order: Vec<String>,
    /// Gambe `;1` del cellulare chiuse senza risposta mentre un altro
    /// squillo era ancora aperto: non sono loro ad aver chiuso la chiamata.
    mobile_rejected: HashSet<String>,
    any_dial: bool,
    queue: Option<OpenQueue>,
    queue_entered: bool,
    outbound: bool,
    inbound_route: Option<String>,
    did: Option<String>,
    /// Canali che hanno risposto (squillo con `ANSWER` o destinatario di un
    /// trasferimento con consultazione).
    answered_peers: Vec<String>,
    /// Canali che hanno trasferito: la loro uscita non è la chiusura.
    transferers: HashSet<String>,
    /// C'è stato un trasferimento: la direzione resta quella di prima.
    transferred: bool,
    /// Occupante della postazione da cui parte la chiamata (marcatore
    /// `hotdesk` del primo canale): è lui il chiamante.
    desk_user: Option<String>,
    /// La chiamata è passata da una rotta in uscita.
    routed_out: bool,
    /// Il marcatore della rotta in uscita non ha il trunk (rotta con più
    /// trunk): `outbound_trunk` viene dai tentativi.
    trunk_from_attempts: bool,
    attempt: Option<TrunkAttempt>,
    failed_attempt: Option<FailedAttempt>,
    /// Passaggi tolti alla chiusura: squilli (e uscite dal trunk) dei
    /// tentativi seguiti da un tentativo su un altro trunk.
    dropped_steps: HashSet<usize>,
    /// Peer di quei tentativi: non contano per l'esito né per la chiusura.
    superseded: HashSet<String>,
    /// Trunk pieno in entrata: la chiamata è rifiutata come occupato.
    refused_busy: bool,
    /// Marcatore `dnd`: l'interno chiamato era in non disturbare.
    dnd: bool,
    /// Trunk che ha risposto a un'uscita esterna in attesa di conferma:
    /// gamba `Local` → peer.
    pending_external: HashMap<String, String>,
    /// Gambe esterne confermate prima del `Dial ANSWER` del trunk (Stasis
    /// non garantisce l'ordine fra canali diversi).
    confirmed_external: HashSet<String>,
    /// Stati degli squilli dei canali scordati oltre [`MAX_CALL_CHANNELS`].
    past_statuses: HashSet<String>,
    /// Slot occupato dalla chiamata (lotto e numero), finché è parcheggiata.
    parked: Option<(String, String)>,
    /// Il passaggio `paging` è già nel percorso.
    paging: bool,
    /// Passaggio `voicemail` aperto (indice nel percorso e ingresso nella
    /// casella), in attesa dell'esito `voicemail_end`.
    voicemail: Option<(usize, i64)>,
    /// `YGG_SC_ORIGIN` (`<context>,<exten>`) di chi chiama, per id del suo
    /// canale: dà l'interno composto ai `Dial` della sua gamba del server.
    origins: HashMap<String, String>,
    /// Context ed exten da cui ogni canale è entrato nella subroutine
    /// `sys_dial` (`LOCAL(ARG4)` e `LOCAL(ARG5)` del `Gosub`), per id del
    /// canale: il punto del `Dial()` prima del pezzo 4.
    gosub_origins: HashMap<String, (String, String)>,
    /// Click-to-call (Fase 4, pezzo 5): l'interno `A` che chiama, dalla gamba
    /// d'anello `sys_c2cring` (primo canale) o dal marcatore `click_to_call`.
    click_to_call: Option<String>,
    /// Numero `D` richiesto dal click-to-call (`YGG_C2C_TO` della gamba
    /// d'anello).
    c2c_to: Option<String>,
    /// Telefoni di `A` chiamati dalla gamba d'anello: il loro squillo è il
    /// passo `click_to_call`, non un `ring`, e non conta per l'esito salvo
    /// che `D` non sia mai stato chiamato.
    c2c_peers: HashSet<String>,
}

/// Canale entrato in un bridge di ripresa: chiave della sua chiamata, id e
/// nome.
#[derive(Debug, Clone)]
struct ParkEntry {
    key: String,
    channel: String,
    name: String,
}

/// Chiamate aperte per chiave. Ogni accesso in scrittura a una chiamata le
/// dà una versione nuova ([`OpenCall::version`], da un contatore che cresce
/// sempre): a versione uguale la chiamata, e quindi l'istantanea di
/// [`Collector::peek`], non è cambiata.
#[derive(Debug, Default)]
struct OpenCalls {
    map: HashMap<String, OpenCall>,
    last_version: u64,
}

impl OpenCalls {
    fn next_version(last_version: &mut u64) -> u64 {
        *last_version += 1;
        *last_version
    }

    fn get(&self, key: &str) -> Option<&OpenCall> {
        self.map.get(key)
    }

    fn get_mut(&mut self, key: &str) -> Option<&mut OpenCall> {
        let call = self.map.get_mut(key)?;
        call.version = Self::next_version(&mut self.last_version);
        Some(call)
    }

    /// La chiamata `key`, aperta con `open` se manca.
    fn get_or_insert_with(&mut self, key: &str, open: impl FnOnce() -> OpenCall) -> &mut OpenCall {
        let call = self.map.entry(key.to_string()).or_insert_with(open);
        call.version = Self::next_version(&mut self.last_version);
        call
    }

    fn iter(&self) -> impl Iterator<Item = (&String, &OpenCall)> {
        self.map.iter()
    }

    fn iter_mut(&mut self) -> impl Iterator<Item = (&String, &mut OpenCall)> {
        let last_version = &mut self.last_version;
        self.map.iter_mut().map(move |(key, call)| {
            call.version = Self::next_version(last_version);
            (key, call)
        })
    }

    fn keys(&self) -> impl Iterator<Item = &String> {
        self.map.keys()
    }

    fn len(&self) -> usize {
        self.map.len()
    }

    #[cfg(test)]
    fn is_empty(&self) -> bool {
        self.map.is_empty()
    }

    #[cfg(test)]
    fn values(&self) -> impl Iterator<Item = &OpenCall> {
        self.map.values()
    }

    fn contains_key(&self, key: &str) -> bool {
        self.map.contains_key(key)
    }

    fn remove(&mut self, key: &str) -> Option<OpenCall> {
        self.map.remove(key)
    }
}

#[cfg(test)]
impl<Q: AsRef<str> + ?Sized> std::ops::Index<&Q> for OpenCalls {
    type Output = OpenCall;

    fn index(&self, key: &Q) -> &OpenCall {
        &self.map[key.as_ref()]
    }
}

/// Accumulatore delle chiamate aperte.
#[derive(Debug, Default)]
pub struct Collector {
    /// Chiamate aperte per chiave (il `linkedid` della chiamata).
    calls: OpenCalls,
    /// Canale → chiave della chiamata.
    channel_call: HashMap<String, String>,
    /// `linkedid` di una chiamata unita a un'altra → chiave della seconda.
    aliases: HashMap<String, String>,
    /// Istante dell'ultimo evento visto.
    last_ms: i64,
    /// Canali delle ultime chiamate chiuse (al massimo
    /// [`RECENTLY_CLOSED`]): i loro eventi tardivi si ignorano invece di
    /// aprire una chiamata fantasma.
    closed: VecDeque<String>,
    closed_set: HashSet<String>,
    /// Contatore dei `ChannelHangupRequest` (ordine di arrivo).
    hangup_seq: u64,
    /// Bridge di ripresa (`ygg-park-…`) → i primi due canali di chiamate
    /// diverse che vi sono entrati; con due voci l'unione è fatta.
    park_bridges: HashMap<String, Vec<ParkEntry>>,
}

impl Collector {
    pub fn new() -> Self {
        Self::default()
    }

    /// Applica un messaggio del flusso ARI; restituisce le chiamate che ha
    /// concluso.
    /// L'evento si legge per riferimento (`&CallEvent`, `Arc<CallEvent>` o
    /// `CallEvent`): nessuna copia dell'evento intero.
    pub fn apply(&mut self, event: impl Borrow<CallEvent>) -> Vec<CompletedCall> {
        match event.borrow() {
            CallEvent::Connected { channels } => {
                // I canali di `ygg-astdb` (accesso ad AstDB) non sono chiamate.
                let channels: Vec<&AriChannel> = channels
                    .iter()
                    .filter(|channel| !yggdrasil_ari::is_astdb_channel(&channel.name))
                    .collect();
                self.connected(&channels)
            }
            CallEvent::Disconnected => {
                for (_, call) in self.calls.iter_mut() {
                    call.incomplete = true;
                }
                tracing::debug!(
                    open = self.calls.len(),
                    "sessione ARI chiusa: chiamate aperte segnate incomplete"
                );
                Vec::new()
            }
            CallEvent::Event { at_ms, event } => {
                let at_ms = *at_ms;
                if touches_astdb(event) {
                    return Vec::new();
                }
                self.last_ms = self.last_ms.max(at_ms);
                if let Some(channel) = late_channel(event)
                    && self.closed_set.contains(channel)
                {
                    tracing::debug!(channel, "evento tardivo di una chiamata chiusa: ignorato");
                    return Vec::new();
                }
                self.event(at_ms, event)
            }
        }
    }

    /// Chiude tutte le chiamate aperte come `Interrupted` e incomplete.
    pub fn shutdown(&mut self) -> Vec<CompletedCall> {
        let keys: Vec<String> = self.calls.keys().cloned().collect();
        let mut done: Vec<CompletedCall> = keys
            .into_iter()
            .filter_map(|key| self.close(&key, true))
            .collect();
        sort_calls(&mut done);
        done
    }

    /// Chiave della chiamata aperta del canale, se il canale ne fa parte.
    /// Dopo un'unione (trasferimento con consultazione, ripiego senza
    /// `linkedid`) è la chiave della chiamata che l'ha assorbita.
    pub fn call_of_channel(&self, channel_id: &str) -> Option<&str> {
        self.channel_call.get(channel_id).map(String::as_str)
    }

    /// La chiamata con chiave `key` è aperta. Dopo un'unione la chiave della
    /// chiamata assorbita non lo è più.
    pub fn is_open(&self, key: &str) -> bool {
        self.calls.contains_key(key)
    }

    /// Versione della chiamata aperta `key`: cambia a ogni modifica che può
    /// cambiare l'istantanea di [`Collector::peek`]; a versione uguale
    /// l'istantanea è la stessa.
    pub fn version(&self, key: &str) -> Option<u64> {
        self.calls.get(key).map(|call| call.version)
    }

    /// Istantanea non distruttiva della chiamata aperta `key`: come sarebbe
    /// conclusa adesso (`finish` su una copia), con `ended_ms` all'ultimo
    /// istante visto della chiamata. Lo stato del collettore non cambia.
    pub fn peek(&self, key: &str) -> Option<CompletedCall> {
        let call = self.calls.get(key)?;
        let last_ms = call.last_ms;
        let mut completed = call.clone().finish(false);
        completed.ended_ms = last_ms;
        Some(completed)
    }

    fn connected(&mut self, channels: &[&AriChannel]) -> Vec<CompletedCall> {
        let present: HashSet<&str> = channels.iter().map(|c| c.id.as_str()).collect();
        let mut vanished = Vec::new();
        for (key, call) in self.calls.iter_mut() {
            for channel in call.channels.iter_mut().filter(|c| c.live) {
                if !present.contains(channel.info.id.as_str()) {
                    channel.live = false;
                    call.incomplete = true;
                }
            }
            if call.channels.iter().all(|c| !c.live) {
                vanished.push(key.clone());
            }
        }
        let mut done: Vec<CompletedCall> = vanished
            .iter()
            .filter_map(|key| self.close(key, true))
            .collect();
        sort_calls(&mut done);

        // I canali sconosciuti in ordine di creazione, non in quello di
        // `GET /channels`: il primo canale di una chiamata (chiamante,
        // direzione) è quello nato per primo.
        let mut unknown: Vec<(i64, &AriChannel)> = channels
            .iter()
            .filter(|channel| !self.channel_call.contains_key(&channel.id))
            .map(|&channel| {
                let at_ms = parse_ari_time_ms(&channel.creationtime).unwrap_or(self.last_ms);
                (at_ms, channel)
            })
            .collect();
        unknown.sort_by(|(a_ms, a), (b_ms, b)| (a_ms, &a.id).cmp(&(b_ms, &b.id)));
        for (at_ms, channel) in unknown {
            if !self.channel_call.contains_key(&channel.id) {
                let key = self.call_key(channel, at_ms, false, None);
                if let Some(call) = self.calls.get_mut(&key) {
                    call.incomplete = true;
                }
                tracing::debug!(
                    channel = channel.id.as_str(),
                    linkedid = key.as_str(),
                    "canale sconosciuto nell'istantanea ARI: chiamata incompleta"
                );
            }
        }
        done
    }

    fn event(&mut self, at_ms: i64, event: &AriCallEvent) -> Vec<CompletedCall> {
        match event {
            AriCallEvent::ChannelCreated(channel) => {
                let key = self.call_key(&channel, at_ms, true, None);
                self.touch(&key, at_ms);
            }
            AriCallEvent::ChannelStateChange(channel)
            | AriCallEvent::ChannelLeftBridge { channel, .. } => {
                let key = self.call_key(&channel, at_ms, false, None);
                self.touch(&key, at_ms);
            }
            AriCallEvent::ChannelEnteredBridge { bridge_id, channel } => {
                let key = self.call_key(&channel, at_ms, false, None);
                self.touch(&key, at_ms);
                if bridge_id.starts_with(PARK_BRIDGE_PREFIX) {
                    self.park_bridge_entered(at_ms, bridge_id.clone(), channel, key);
                } else if let Some(caller) = bridge_id.strip_prefix(PAGE_BRIDGE_PREFIX)
                    && caller == channel.id
                    && let Some(call) = self.calls.get_mut(&key)
                {
                    call.paging_started(at_ms, &channel);
                }
            }
            AriCallEvent::ChannelHangupRequest { channel, cause } => {
                let key = self.call_key(&channel, at_ms, false, None);
                self.touch(&key, at_ms);
                self.hangup_seq += 1;
                let seq = self.hangup_seq;
                if let Some(call) = self.calls.get_mut(&key) {
                    if let Some(state) = call.channel_mut(&channel.id)
                        && state.hangup_request.is_none()
                    {
                        state.hangup_request = Some((at_ms, *cause));
                        state.hangup_seq = seq;
                    }
                    call.caller_left_queue(&channel.id, at_ms);
                }
            }
            AriCallEvent::ChannelDestroyed {
                channel,
                cause,
                cause_txt,
            } => return self.destroyed(at_ms, channel, *cause, cause_txt.clone()),
            AriCallEvent::Dial {
                caller,
                peer,
                dialstring,
                dialstatus,
            } => self.dial(at_ms, caller.as_ref(), &peer, &dialstring, &dialstatus),
            AriCallEvent::ChannelUserevent {
                channel,
                eventname,
                userevent,
            } => {
                let key = self.call_key(&channel, at_ms, false, None);
                self.touch(&key, at_ms);
                if eventname == MARKER_EVENT
                    && let Some(call) = self.calls.get_mut(&key)
                {
                    let get = |k: &str| userevent.get(k).cloned().unwrap_or_default();
                    let named = userevent.contains_key("name");
                    call.marker(at_ms, &channel.id, &get("kind"), named, get);
                }
            }
            AriCallEvent::ChannelVarset {
                channel: Some(channel),
                variable,
                value,
            } => {
                // Solo `QUEUESTATUS` e il passaggio del parcheggio interessano:
                // nessuna chiamata nuova per le altre variabili.
                if variable == "QUEUESTATUS" {
                    let key = self.call_key(&channel, at_ms, false, None);
                    self.touch(&key, at_ms);
                    if let Some(call) = self.calls.get_mut(&key) {
                        call.caller_left_queue(&channel.id, at_ms);
                    }
                } else if variable == SC_ORIGIN_VAR {
                    // Solo per un canale già in una chiamata: nessuna
                    // chiamata nuova per l'origine.
                    if let Some(key) = self.channel_call.get(&channel.id).cloned()
                        && let Some(call) = self.calls.get_mut(&key)
                    {
                        if value.is_empty() {
                            call.origins.remove(&channel.id);
                        } else {
                            call.origins.insert(channel.id.clone(), value.clone());
                        }
                    }
                } else if let Some(arg) = gosub_origin_arg(&variable)
                    && channel
                        .dialplan
                        .as_ref()
                        .is_some_and(|d| is_dial_subroutine(&d.context))
                {
                    // Il `Gosub` verso `sys_dial` passa il context e l'exten
                    // del `Dial()` (spec §7.1): `ARG4` apre l'origine,
                    // `ARG5` la completa.
                    if let Some(key) = self.channel_call.get(&channel.id).cloned()
                        && let Some(call) = self.calls.get_mut(&key)
                    {
                        let origin = call.gosub_origins.entry(channel.id.clone()).or_default();
                        if arg == 4 {
                            *origin = (value.clone(), String::new());
                        } else {
                            origin.1 = value.clone();
                        }
                    }
                } else if variable == PARK_STEP_VAR {
                    let key = self.call_key(&channel, at_ms, false, None);
                    self.touch(&key, at_ms);
                    if let Some(call) = self.calls.get_mut(&key) {
                        call.park_step(at_ms, &value);
                    }
                } else if variable.trim_start_matches('_') == C2C_TO_VAR
                    && is_c2c_ring_leg(&channel.name)
                {
                    // Il numero richiesto dal click-to-call, dalla gamba
                    // d'anello già nella chiamata, filtrato come nel dialplan.
                    if let Some(key) = self.channel_call.get(&channel.id).cloned()
                        && let Some(call) = self.calls.get_mut(&key)
                    {
                        let to: String = bounded(&value)
                            .chars()
                            .filter(|c| c.is_ascii_digit() || matches!(c, '*' | '#' | '+'))
                            .collect();
                        if !to.is_empty() {
                            call.c2c_to = Some(to);
                        }
                    }
                }
            }
            AriCallEvent::ChannelVarset { channel: None, .. } => {}
            AriCallEvent::BridgeBlindTransfer {
                channel,
                exten,
                result,
                ..
            } => {
                let key = self.call_key(&channel, at_ms, false, None);
                self.touch(&key, at_ms);
                if let Some(call) = self.calls.get_mut(&key) {
                    call.transferers.insert(channel.id.clone());
                    call.transferred = true;
                    let external = !call.is_extension_like(&exten);
                    call.push_step(RawStep {
                        at_ms,
                        kind: StepKind::Transfer,
                        subject: exten.clone(),
                        subject_external: external,
                        outcome: non_empty(result.clone()).map(StepOutcome::Asterisk),
                        duration_ms: None,
                        detail: Some("cieco".to_string()),
                        from: Some(identifier(&endpoint_of(&channel.name)).to_string()),
                        name: None,
                    });
                }
            }
            AriCallEvent::BridgeAttendedTransfer {
                transferer_first_leg,
                transferer_second_leg,
                transferee,
                transfer_target,
                result,
            } => self.attended_transfer(
                at_ms,
                &transferer_first_leg,
                &transferer_second_leg,
                transferee.as_ref(),
                transfer_target.as_ref(),
                result.clone(),
            ),
            // Attesa e stato degli endpoint servono agli eventi in tempo
            // reale, non allo storico.
            AriCallEvent::ChannelHold(_)
            | AriCallEvent::ChannelUnhold(_)
            | AriCallEvent::EndpointStateChange(_) => {}
        }
        Vec::new()
    }

    fn destroyed(
        &mut self,
        at_ms: i64,
        channel: &AriChannel,
        cause: i32,
        cause_txt: String,
    ) -> Vec<CompletedCall> {
        // Un canale mai visto e senza chiamata aperta: non c'è nulla da
        // ricostruire, nessuna chiamata nuova solo per chiuderla.
        let known = self.channel_call.contains_key(&channel.id)
            || channel
                .linkedid()
                .is_some_and(|l| self.calls.contains_key(self.resolve_alias(l)));
        if !known {
            tracing::debug!(
                channel = channel.id.as_str(),
                "canale distrutto mai visto: ignorato"
            );
            return Vec::new();
        }
        let key = self.call_key(channel, at_ms, false, None);
        self.touch(&key, at_ms);
        let Some(call) = self.calls.get_mut(&key) else {
            return Vec::new();
        };
        if let Some(state) = call.channel_mut(&channel.id) {
            state.live = false;
            state.destroyed = Some((at_ms, cause, cause_txt));
        }
        call.caller_left_queue(&channel.id, at_ms);
        // Squillo senza `Dial` finale: il peer se n'è andato senza
        // rispondere.
        let fallback = call
            .rings
            .get_mut(&channel.id)
            .filter(|ring| ring.state == RingState::Open)
            .map(|ring| {
                ring.state = RingState::DestroyFallback;
                ring.step
            });
        if let Some(step) = fallback {
            call.settle_ring(step, at_ms);
        }
        let forgotten = call.prune_channels();
        let open = call.channels.iter().any(|c| c.live);
        for id in forgotten {
            self.channel_call.remove(&id);
            self.remember_closed(id);
        }
        if open {
            return Vec::new();
        }
        self.close(&key, false).into_iter().collect()
    }

    fn dial(
        &mut self,
        at_ms: i64,
        caller: Option<&AriChannel>,
        peer: &AriChannel,
        dialstring: &str,
        dialstatus: &str,
    ) {
        // L'operazione `dial` di ARI verso il `;1` della gamba del server
        // (senza `caller`): lo squillo è il `Dial` del `;2`.
        if caller.is_none() && is_server_leg(&peer.name) {
            let key = self.call_key(peer, at_ms, false, None);
            self.touch(&key, at_ms);
            return;
        }
        let caller_key = caller.map(|c| self.call_key(c, at_ms, false, None));
        let mut key = self.call_key(peer, at_ms, false, caller_key.clone());
        // Ripiego senza `linkedid`: il peer, nato come chiamata a sé, passa
        // alla chiamata del caller.
        if let Some(caller_key) = caller_key
            && caller_key != key
            && self.calls.get(&key).is_some_and(|c| {
                // Il peer da solo, o con l'altra gamba del suo canale `Local`.
                c.without_linkedid
                    && c.channels
                        .iter()
                        .all(|s| s.info.id == peer.id || local_siblings(&s.info.name, &peer.name))
            })
        {
            self.merge(&caller_key, &key, true);
            key = caller_key;
        }
        self.touch(&key, at_ms);
        let Some(call) = self.calls.get_mut(&key) else {
            return;
        };
        call.any_dial = true;
        // `Dial` della gamba `;2` del cellulare verso il trunk: nessun
        // passaggio (lo squillo è quello della gamba `;1`); il canale del
        // trunk è esterno e, se risponde, è lui a chiudere la chiamata.
        if caller.is_some_and(|c| is_mobile_second_leg(&c.name)) {
            if dialstatus.is_empty()
                && let Some(state) = call.channel_mut(&peer.id)
            {
                state.trunk = true;
            } else if dialstatus == "ANSWER" && !call.answered_peers.contains(&peer.id) {
                call.answered_peers.push(peer.id.clone());
            }
            return;
        }
        // Squillo dell'interno del click-to-call: il passo `click_to_call`.
        if let Some(leg) = caller.filter(|c| is_c2c_ring_leg(&c.name)) {
            call.click_to_call_dial(at_ms, leg, peer, dialstatus);
            return;
        }
        // Gamba interna di un'applicazione: lo squillo è il suo `Dial` verso
        // il telefono o il trunk. Un telefono chiamato dal paging (l'originate
        // ARI produce anche i suoi `Dial`) è un canale di servizio: nessuno
        // squillo e nessuna risposta.
        if is_app_leg(&peer.name) || peer.id.starts_with(PAGE_MEMBER_PREFIX) {
            return;
        }
        let mobile = is_mobile_leg(&peer.name);
        if dialstatus.is_empty() {
            if call.rings.contains_key(&peer.id) {
                return;
            }
            let (subject, external) = ring_subject(&peer.name, dialstring);
            if mobile {
                // Lo squillo comincia con il marcatore `ring` della gamba
                // `;2`, dopo il ritardo del cellulare.
                if let Some(state) = call.channel_mut(&peer.id) {
                    state.trunk = true;
                }
                call.ring_subjects.insert(peer.id.clone(), (subject, true));
                return;
            }
            if external && let Some(state) = call.channel_mut(&peer.id) {
                state.trunk = true;
            }
            if external && call.routed_out {
                let trunk = identifier(&endpoint_of(&peer.name)).to_string();
                call.trunk_dial(at_ms, &trunk, &peer.id);
            }
            // Più telefoni dello stesso interno chiamati insieme dallo
            // stesso canale (un canale per contatto): un solo passaggio,
            // chiuso dall'ultimo (vedi `settle_ring`).
            let shared = (!external)
                .then(|| {
                    caller.and_then(|caller| {
                        call.rings.iter().find_map(|(other, ring)| {
                            (ring.state == RingState::Open
                                && call.ring_callers.get(other) == Some(&caller.id)
                                && call
                                    .ring_subjects
                                    .get(other)
                                    .is_some_and(|(s, ext)| *s == subject && !ext))
                            .then_some(ring.step)
                        })
                    })
                })
                .flatten();
            call.ring_subjects
                .insert(peer.id.clone(), (subject.clone(), external));
            call.rings.insert(
                peer.id.clone(),
                Ring {
                    step: shared.unwrap_or_else(|| call.next_step_index()),
                    state: RingState::Open,
                },
            );
            call.ring_order.push(peer.id.clone());
            if let Some(caller) = caller {
                call.ring_callers.insert(peer.id.clone(), caller.id.clone());
            }
            if shared.is_some() {
                return;
            }
            call.push_step(RawStep {
                at_ms,
                kind: StepKind::Ring,
                subject,
                subject_external: external,
                outcome: None,
                duration_ms: None,
                detail: None,
                from: None,
                name: None,
            });
            return;
        }
        if DIAL_PROGRESS.contains(&dialstatus) {
            return;
        }
        // Il cellulare ha rifiutato (occupato, non raggiungibile) mentre
        // squilla ancora un telefono: la chiamata continua, non è lui a
        // chiuderla.
        if mobile
            && dialstatus != "ANSWER"
            && call
                .rings
                .iter()
                .any(|(other, ring)| *other != peer.id && ring.state == RingState::Open)
        {
            call.mobile_rejected.insert(peer.id.clone());
        }
        // Lo stato del `Dial` vince anche sulla chiusura di ripiego fatta
        // alla distruzione del peer (Stasis non garantisce l'ordine fra i
        // canali); un secondo `Dial` finale non cambia nulla.
        // Il trunk di un'uscita esterna ha risposto, ma la chiamata è risposta
        // solo con il marcatore `answered`: può servire la conferma.
        if dialstatus == "ANSWER"
            && let Some(leg) = caller.filter(|c| is_external_leg(&c.name))
            && let Some((base, _)) = local_leg(&leg.name)
            && !call.confirmed_external.contains(base)
        {
            call.ring_status
                .insert(peer.id.clone(), "NOANSWER".to_string());
            call.pending_external
                .insert(base.to_string(), peer.id.clone());
            return;
        }
        let closing = call
            .rings
            .get_mut(&peer.id)
            .filter(|ring| ring.state != RingState::Closed)
            .map(|ring| {
                ring.state = RingState::Closed;
                ring.step
            });
        call.ring_status
            .insert(peer.id.clone(), dialstatus.to_string());
        if let Some(step) = closing {
            call.settle_ring(step, at_ms);
        }
        if dialstatus == "ANSWER" {
            call.answered_ms.get_or_insert(at_ms);
            let trunk = call.channel_mut(&peer.id).is_some_and(|c| c.trunk);
            if call.answered_by.is_none() {
                call.answered_by = if mobile {
                    // Il cellulare risponde per il suo interno.
                    mobile_owner(&peer.name)
                } else if trunk {
                    None
                } else {
                    let answered = identifier(&endpoint_of(&peer.name)).to_string();
                    // Una postazione occupata squilla nel `Dial` del suo
                    // occupante, insieme ai telefoni di lui: risponde per
                    // lui. Senza uno squillo verso l'interno composto nello
                    // stesso `Dial`, chi risponde risponde per sé.
                    let rang_dialed = |dialed: &str| {
                        caller.is_some_and(|caller| {
                            call.ring_subjects
                                .iter()
                                .any(|(peer, (subject, external))| {
                                    subject == dialed
                                        && !external
                                        && call.ring_callers.get(peer) == Some(&caller.id)
                                })
                        })
                    };
                    // Dal `;2` della gamba del server l'interno composto è
                    // quello di chi chiama (`YGG_SC_ORIGIN`).
                    let dialed = match caller {
                        Some(leg) if is_server_leg(&leg.name) => server_leg_caller(&leg.name)
                            .and_then(|uniqueid| call.origins.get(uniqueid))
                            .and_then(|origin| origin_extension(origin, &leg.name)),
                        _ => call.dialed_extension(caller),
                    };
                    Some(match dialed {
                        Some(dialed) if dialed != answered && rang_dialed(&dialed) => dialed,
                        _ => answered,
                    })
                };
            }
            // La gamba `;1` del cellulare sparisce quando Asterisk ottimizza
            // il canale `Local`: chi chiude è il canale verso il trunk.
            if !mobile {
                call.answered_peers.push(peer.id.clone());
            }
            if let Some(queue) = call.queue.take() {
                // Chi ha risposto, come in `answered_by` (l'occupante di una
                // postazione); i passaggi dei dialplan precedenti restano
                // come sono.
                let who = call
                    .answered_by
                    .as_ref()
                    .filter(|_| queue.named_marker && !trunk)
                    .map(|who| format!("interno {who}"));
                let logged = queue.logged;
                call.push_queue_leave(
                    logged,
                    RawStep {
                        detail: who,
                        ..queue_leave(queue, at_ms, StepOutcome::QueueAnswered)
                    },
                );
            }
        }
    }

    fn attended_transfer(
        &mut self,
        at_ms: i64,
        first_leg: &AriChannel,
        second_leg: &AriChannel,
        transferee: Option<&AriChannel>,
        target: Option<&AriChannel>,
        result: String,
    ) {
        let main = match transferee {
            Some(transferee) => self.call_key(transferee, at_ms, false, None),
            None => self.call_key(first_leg, at_ms, false, None),
        };
        let first_key = self.call_key(first_leg, at_ms, false, None);
        let other = self.call_key(second_leg, at_ms, false, None);
        let target_key = target.map(|t| self.call_key(t, at_ms, false, None));
        // Destinatario dietro la gamba del server (consultazione in Stasis):
        // il telefono che ha risposto al `Dial` del suo `;2`.
        let target_id = target.map(|t| {
            if is_server_leg(&t.name) {
                [&other, &main]
                    .into_iter()
                    .chain(target_key.as_ref())
                    .filter_map(|k| self.calls.get(k))
                    .find_map(|c| c.server_leg_answer(&t.name))
                    .unwrap_or_else(|| t.id.clone())
            } else {
                t.id.clone()
            }
        });

        // Oggetto del passaggio: lo squillo verso il destinatario (nella
        // consultazione), altrimenti il numero composto per consultare.
        let ring = target_id.as_ref().and_then(|id| {
            [&other, &main]
                .into_iter()
                .chain(target_key.as_ref())
                .filter_map(|k| self.calls.get(k))
                .find_map(|c| c.ring_subjects.get(id).cloned())
        });
        let consulted = self
            .calls
            .get(&other)
            .and_then(|c| c.channels.iter().find(|s| s.info.id == second_leg.id))
            .map(|s| s.info.exten.clone());

        for key in [Some(first_key), Some(other), target_key]
            .into_iter()
            .flatten()
        {
            if key != main && self.calls.contains_key(&key) {
                self.merge(&main, &key, false);
            }
        }
        self.touch(&main, at_ms);
        let Some(call) = self.calls.get_mut(&main) else {
            return;
        };
        call.transferers.insert(first_leg.id.clone());
        call.transferred = true;
        call.transferers.insert(second_leg.id.clone());
        if let Some(id) = target_id {
            call.answered_peers.push(id);
        }
        let (subject, external) = match (ring, target) {
            (Some(ring), _) => ring,
            (None, Some(target)) => {
                let trunk = call.channel_mut(&target.id).is_some_and(|c| c.trunk);
                (identifier(&endpoint_of(&target.name)).to_string(), trunk)
            }
            (None, None) => {
                let exten = consulted.unwrap_or_default();
                let external = !call.is_extension_like(&exten);
                (exten, external)
            }
        };
        call.push_step(RawStep {
            at_ms,
            kind: StepKind::Transfer,
            subject,
            subject_external: external,
            outcome: non_empty(result).map(StepOutcome::Asterisk),
            duration_ms: None,
            detail: Some("con consultazione".to_string()),
            from: Some(identifier(&endpoint_of(&first_leg.name)).to_string()),
            name: None,
        });
    }

    fn resolve_alias<'a>(&'a self, linkedid: &'a str) -> &'a str {
        self.aliases.get(linkedid).map_or(linkedid, String::as_str)
    }

    /// Chiave della chiamata del canale; la apre se serve. `created`: il
    /// canale nasce ora (`ChannelCreated`); altrimenti una chiamata aperta
    /// qui è incompleta. `fallback`: chiave da usare senza `linkedid`.
    fn call_key(
        &mut self,
        channel: &AriChannel,
        at_ms: i64,
        created: bool,
        fallback: Option<String>,
    ) -> String {
        if let Some(key) = self.channel_call.get(&channel.id).cloned() {
            // Solo se il connesso cambia: altrimenti la versione resta.
            let changed = self
                .calls
                .get(&key)
                .and_then(|c| c.channels.iter().find(|state| state.info.id == channel.id))
                .is_some_and(|state| {
                    state.info.connected_number != channel.connected.number
                        || state.info.connected_name != channel.connected.name
                });
            if changed
                && let Some(state) = self
                    .calls
                    .get_mut(&key)
                    .and_then(|c| c.channel_mut(&channel.id))
            {
                state.info.connected_number = channel.connected.number.clone();
                state.info.connected_name = channel.connected.name.clone();
            }
            return key;
        }
        let linkedid = channel.linkedid();
        let key = match linkedid {
            Some(linkedid) => self.resolve_alias(linkedid).to_string(),
            None => fallback
                .filter(|k| self.calls.contains_key(k))
                .or_else(|| self.local_sibling_key(&channel.name))
                .or_else(|| self.page_caller_key(&channel.id))
                .unwrap_or_else(|| channel.id.clone()),
        };
        let call = self.calls.get_or_insert_with(&key, || {
            let started_ms = if created {
                at_ms
            } else {
                parse_ari_time_ms(&channel.creationtime).unwrap_or(at_ms)
            };
            OpenCall::new(key.clone(), linkedid.is_none(), started_ms, !created)
        });
        call.attach(channel);
        self.channel_call.insert(channel.id.clone(), key.clone());
        key
    }

    /// Chiave della chiamata dell'altra gamba dello stesso canale `Local`,
    /// se già vista: senza `linkedid` le due gambe restano insieme.
    fn local_sibling_key(&self, name: &str) -> Option<String> {
        local_leg(name)?;
        self.calls.iter().find_map(|(key, call)| {
            call.channels
                .iter()
                .any(|c| local_siblings(&c.info.name, name))
                .then(|| key.clone())
        })
    }

    /// Chiave della chiamata di chi chiama il paging, dall'id di un suo
    /// telefono (`ygg-pm-{canale}-{n}`): senza `linkedid` il telefono resta
    /// con lui.
    fn page_caller_key(&self, id: &str) -> Option<String> {
        let (caller, _) = id.strip_prefix(PAGE_MEMBER_PREFIX)?.rsplit_once('-')?;
        self.channel_call.get(caller).cloned()
    }

    /// Un canale entra in un bridge di ripresa: quando i canali di due
    /// chiamate diverse vi sono entrati, la chiamata di chi riprende si
    /// unisce a quella parcheggiata (o, se nessuna lo è, alla più vecchia),
    /// che riceve il passaggio `retrieved`. Un terzo canale non cambia nulla.
    fn park_bridge_entered(
        &mut self,
        at_ms: i64,
        bridge_id: String,
        channel: &AriChannel,
        key: String,
    ) {
        let entries = self.park_bridges.entry(bridge_id).or_default();
        if entries.len() >= 2 || entries.iter().any(|entry| entry.key == key) {
            return;
        }
        entries.push(ParkEntry {
            key,
            channel: channel.id.clone(),
            name: channel.name.clone(),
        });
        let [first, second] = entries.as_slice() else {
            return;
        };
        let rank = |entry: &ParkEntry| {
            self.calls
                .get(&entry.key)
                .map(|call| (call.parked.is_none(), call.started_ms))
        };
        let (Some(rank_first), Some(rank_second)) = (rank(first), rank(second)) else {
            return;
        };
        let (into, from) = if rank_second < rank_first {
            (second.clone(), first.clone())
        } else {
            (first.clone(), second.clone())
        };
        self.merge(&into.key, &from.key, false);
        self.touch(&into.key, at_ms);
        let Some(call) = self.calls.get_mut(&into.key) else {
            return;
        };
        // Chi riprende può chiudere la chiamata, come chi ha risposto.
        call.answered_peers.push(from.channel.clone());
        let (lot, slot) = call.parked.take().unwrap_or_default();
        call.push_step(RawStep {
            from: non_empty(identifier(&endpoint_of(&from.name)).to_string()),
            name: non_empty(lot),
            ..app_step(at_ms, StepKind::Retrieved, slot)
        });
    }

    fn touch(&mut self, key: &str, at_ms: i64) {
        // Solo se l'istante cresce: un tocco che non cambia nulla lascia la
        // versione com'è.
        if self.calls.get(key).is_some_and(|call| at_ms > call.last_ms)
            && let Some(call) = self.calls.get_mut(key)
        {
            call.last_ms = at_ms;
        }
    }

    /// Sposta i canali della chiamata `from` in `into`. `keep_steps`: i
    /// passaggi di `from` entrano nel percorso (ripiego senza `linkedid`);
    /// altrimenti (consultazione) restano fuori.
    fn merge(&mut self, into: &str, from: &str, keep_steps: bool) {
        let Some(other) = self.calls.remove(from) else {
            return;
        };
        for channel in &other.channels {
            self.channel_call
                .insert(channel.info.id.clone(), into.to_string());
        }
        for target in self.aliases.values_mut().filter(|t| t.as_str() == from) {
            *target = into.to_string();
        }
        self.aliases.insert(from.to_string(), into.to_string());
        tracing::debug!(into, from, "chiamate unite");
        let Some(call) = self.calls.get_mut(into) else {
            return;
        };
        call.incomplete |= other.incomplete;
        call.last_ms = call.last_ms.max(other.last_ms);
        call.ring_subjects.extend(other.ring_subjects);
        call.ring_callers.extend(other.ring_callers);
        // I canali passano di chiamata con l'origine di chi chiama.
        call.origins.extend(other.origins);
        call.gosub_origins.extend(other.gosub_origins);
        if keep_steps {
            // Il peer di un `Dial` non è un'entrata: un canale verso il
            // trunk nasce nel context `from-trunk-…` dell'endpoint, e da
            // solo avrebbe aperto la sua chiamata con un `inbound_trunk`.
            let mut index = HashMap::new();
            for (old, step) in other.steps.into_iter().enumerate() {
                if step.kind != StepKind::InboundTrunk {
                    let at = call.steps.len();
                    if call.try_push_step(step) {
                        index.insert(old, at);
                    }
                }
            }
            call.rings
                .extend(other.rings.into_iter().filter_map(|(peer, ring)| {
                    let step = *index.get(&ring.step)?;
                    Some((peer, Ring { step, ..ring }))
                }));
            call.ring_order.extend(other.ring_order);
            call.mobile_rejected.extend(other.mobile_rejected);
            call.ring_status.extend(other.ring_status);
            call.answered_peers.extend(other.answered_peers);
            call.any_dial |= other.any_dial;
        }
        call.channels.extend(other.channels);
    }

    /// Ricorda un canale chiuso (al massimo [`RECENTLY_CLOSED`]): i suoi
    /// eventi tardivi si ignorano.
    fn remember_closed(&mut self, id: String) {
        if self.closed_set.insert(id.clone()) {
            self.closed.push_back(id);
        }
        while self.closed.len() > RECENTLY_CLOSED {
            if let Some(old) = self.closed.pop_front() {
                self.closed_set.remove(&old);
            }
        }
    }

    /// Toglie la chiamata dalle aperte e la conclude.
    fn close(&mut self, key: &str, interrupted: bool) -> Option<CompletedCall> {
        let call = self.calls.remove(key)?;
        for channel in &call.channels {
            self.channel_call.remove(&channel.info.id);
            self.remember_closed(channel.info.id.clone());
        }
        self.aliases.retain(|_, target| target.as_str() != key);
        self.park_bridges
            .retain(|_, entries| entries.iter().all(|entry| entry.key != key));
        tracing::debug!(
            linkedid = call.linkedid.as_str(),
            channels = call.channels.len(),
            interrupted,
            incomplete = call.incomplete || interrupted,
            "chiamata conclusa"
        );
        Some(call.finish(interrupted))
    }
}

impl OpenCall {
    fn new(linkedid: String, without_linkedid: bool, started_ms: i64, incomplete: bool) -> Self {
        Self {
            version: 0,
            linkedid,
            without_linkedid,
            channels: Vec::new(),
            started_ms,
            last_ms: started_ms,
            answered_ms: None,
            answered_by: None,
            incomplete,
            steps: Vec::new(),
            recordings: Vec::new(),
            rings: HashMap::new(),
            ring_subjects: HashMap::new(),
            ring_callers: HashMap::new(),
            ring_status: HashMap::new(),
            ring_order: Vec::new(),
            mobile_rejected: HashSet::new(),
            any_dial: false,
            queue: None,
            queue_entered: false,
            outbound: false,
            inbound_route: None,
            did: None,
            answered_peers: Vec::new(),
            transferers: HashSet::new(),
            transferred: false,
            desk_user: None,
            routed_out: false,
            trunk_from_attempts: false,
            attempt: None,
            failed_attempt: None,
            dropped_steps: HashSet::new(),
            superseded: HashSet::new(),
            refused_busy: false,
            dnd: false,
            pending_external: HashMap::new(),
            confirmed_external: HashSet::new(),
            past_statuses: HashSet::new(),
            parked: None,
            paging: false,
            voicemail: None,
            origins: HashMap::new(),
            gosub_origins: HashMap::new(),
            click_to_call: None,
            c2c_to: None,
            c2c_peers: HashSet::new(),
        }
    }

    fn channel_mut(&mut self, id: &str) -> Option<&mut ChannelState> {
        self.channels.iter_mut().find(|c| c.info.id == id)
    }

    /// Interno chiamato con un `Dial` del canale `caller`: dalla subroutine
    /// `sys_dial` (ripiego classico, canali `Local`) è l'exten da cui il
    /// canale vi è entrato, altrimenti quello del canale (vedi
    /// [`dialed_extension`]).
    fn dialed_extension(&self, caller: Option<&AriChannel>) -> Option<String> {
        let behind = caller.filter(|c| {
            c.dialplan
                .as_ref()
                .is_some_and(|d| d.app_name == "Dial" && is_dial_subroutine(&d.context))
        });
        match behind {
            Some(caller) => self
                .gosub_origins
                .get(&caller.id)
                .filter(|(context, exten)| {
                    context.starts_with(TENANT_PREFIX)
                        && !exten.is_empty()
                        && exten.chars().all(|c| c.is_ascii_digit())
                })
                .map(|(_, exten)| exten.clone()),
            None => dialed_extension(caller),
        }
    }

    /// Canale che ha risposto al `Dial` fatto dall'altra gamba della gamba
    /// del server `leg`.
    fn server_leg_answer(&self, leg: &str) -> Option<String> {
        self.ring_callers.iter().find_map(|(peer, caller)| {
            let from_leg = self
                .channels
                .iter()
                .any(|c| c.info.id == *caller && local_siblings(&c.info.name, leg));
            (from_leg && self.ring_status.get(peer).is_some_and(|s| s == "ANSWER"))
                .then(|| peer.clone())
        })
    }

    fn attach(&mut self, channel: &AriChannel) {
        let (context, exten) = channel
            .dialplan
            .as_ref()
            .map(|d| (d.context.clone(), d.exten.clone()))
            .unwrap_or_default();
        // `from-trunk-{slug}-{trunk}`: il resto ha la forma di un endpoint.
        let trunk_entry = context
            .strip_prefix(TRUNK_CONTEXT_PREFIX)
            .map(|rest| identifier_of(rest).to_string());
        if self.channels.is_empty()
            && is_c2c_ring_leg(&channel.name)
            && let Some(extension) = c2c_extension(&channel.name)
        {
            self.click_to_call = Some(extension.to_string());
        }
        if self.channels.is_empty()
            && let Some(trunk) = &trunk_entry
        {
            // Entrata dal trunk: il DID è l'exten iniziale, poi quello del
            // marcatore della rotta.
            self.push_step(RawStep {
                at_ms: self.started_ms,
                kind: StepKind::InboundTrunk,
                subject: trunk.clone(),
                subject_external: false,
                outcome: None,
                duration_ms: None,
                detail: non_empty(filter_did(&exten)),
                from: None,
                name: None,
            });
        }
        self.channels.push(ChannelState {
            info: ChannelInfo {
                id: channel.id.clone(),
                name: channel.name.clone(),
                endpoint: endpoint_of(&channel.name),
                context,
                exten,
                caller_number: channel.caller.number.clone(),
                caller_name: channel.caller.name.clone(),
                connected_number: channel.connected.number.clone(),
                connected_name: channel.connected.name.clone(),
            },
            trunk: trunk_entry.is_some(),
            live: true,
            hangup_request: None,
            hangup_seq: 0,
            destroyed: None,
            service: channel.id.starts_with(PAGE_MEMBER_PREFIX)
                || is_server_leg(&channel.name)
                || is_command_leg(&channel.name),
        });
    }

    /// `PARK_STEP_VAR` della chiamata parcheggiata: `parked:{lotto}:{slot}`
    /// o `timeout:{lotto}:{slot}`. Valori senza i tre campi si ignorano.
    fn park_step(&mut self, at_ms: i64, value: &str) {
        let mut parts = value.splitn(3, ':').map(bounded);
        let (Some(kind), Some(lot), Some(slot)) = (parts.next(), parts.next(), parts.next()) else {
            tracing::debug!("passaggio del parcheggio malformato: ignorato");
            return;
        };
        if lot.is_empty() || slot.is_empty() || !slot.chars().all(|c| c.is_ascii_digit()) {
            tracing::debug!("passaggio del parcheggio malformato: ignorato");
            return;
        }
        let kind = match kind.as_str() {
            "parked" => {
                self.parked = Some((lot.clone(), slot.clone()));
                StepKind::Parked
            }
            "timeout" => {
                self.parked = None;
                StepKind::ParkTimeout
            }
            _ => return,
        };
        self.push_step(RawStep {
            name: Some(lot),
            ..app_step(at_ms, kind, slot)
        });
    }

    /// Chi chiama il paging è entrato nel bridge dell'annuncio: la chiamata
    /// è risposta (un telefono ha risposto) e il gruppo, scritto negli
    /// argomenti di `Stasis()` del canale, è l'oggetto del passaggio. Un
    /// telefono chiamato non è chi chiama.
    fn paging_started(&mut self, at_ms: i64, channel: &AriChannel) {
        if self.paging || channel.id.starts_with(PAGE_MEMBER_PREFIX) {
            return;
        }
        self.paging = true;
        self.answered_ms.get_or_insert(at_ms);
        let group = channel
            .dialplan
            .as_ref()
            .filter(|d| d.app_name == "Stasis")
            .and_then(|d| {
                let mut args = d.app_data.split(',');
                (args.next() == Some(SERVICES_APP) && args.next() == Some("page"))
                    .then(|| args.nth(1).map(bounded))
                    .flatten()
            })
            .unwrap_or_default();
        self.push_step(app_step(at_ms, StepKind::Paging, group));
    }

    /// Marcatore `YggStep` del dialplan. I tipi sconosciuti (di versioni
    /// successive del dialplan) si ignorano.
    fn marker(
        &mut self,
        at_ms: i64,
        channel: &str,
        kind: &str,
        named: bool,
        get: impl Fn(&str) -> String,
    ) {
        let step = |kind: StepKind, subject: String| RawStep {
            at_ms,
            kind,
            subject,
            subject_external: false,
            outcome: None,
            duration_ms: None,
            detail: None,
            from: None,
            name: None,
        };
        let name = self
            .channels
            .iter()
            .find(|c| c.info.id == channel)
            .map(|c| c.info.name.clone())
            .unwrap_or_default();
        if is_mobile_second_leg(&name) {
            if kind == "ring" {
                self.mobile_ring(at_ms, &name, get("number"));
            }
            return;
        }
        // Rotta e tentativi di un'uscita esterna di un'applicazione: non
        // rendono `Outbound` la chiamata, lo squillo verso il trunk basta.
        if is_external_leg(&name) && matches!(kind, "outbound_route" | "trunk_try") {
            return;
        }
        match kind {
            "ivr" => self.ivr_marker(at_ms, &get),
            "ring_group" => self.ring_group_marker(at_ms, &name, &get),
            "queue_exit" => self.queue_exit_marker(at_ms, channel, &get),
            "follow_me" => self.follow_me_marker(at_ms, &name, &get),
            "sound" => {
                let sound = bounded(&get("sound"));
                if !sound.is_empty() {
                    self.push_step(step(StepKind::Sound, sound));
                }
            }
            "external" if get("status") == "refused" => {
                let number = bounded(&get("number"));
                if !number.is_empty() {
                    self.push_step(RawStep {
                        subject_external: true,
                        detail: non_empty(bounded(&get("class"))),
                        ..step(StepKind::ExternalRefused, number)
                    });
                }
            }
            "voicemail" => {
                let mailbox = bounded(&get("mailbox"));
                if mailbox.is_empty() {
                    return;
                }
                self.close_voicemail(at_ms, None);
                let index = self.next_step_index();
                if self.try_push_step(step(StepKind::Voicemail, mailbox)) {
                    self.voicemail = Some((index, at_ms));
                }
            }
            "voicemail_end" => {
                // `VMSTATUS` vale `SUCCESS` solo se il messaggio è stato
                // salvato; un riaggancio prima del bip lascia `FAILED` o
                // niente.
                let left = get("status") == "SUCCESS";
                self.close_voicemail(at_ms, Some(left));
            }
            "voicemail_access" => {
                // Casella vuota: `*98` o l'accesso da una rotta, la sceglie
                // chi chiama.
                self.push_step(step(StepKind::VoicemailAccess, bounded(&get("mailbox"))));
            }
            "conference" => {
                let room = bounded(&get("room"));
                if !room.is_empty() {
                    self.push_step(step(StepKind::Conference, room));
                }
            }
            "recording" => self.recording_marker(at_ms, &get),
            MARKER_CLICK_TO_CALL => {
                // Solo dalla gamba d'anello: fissa chi chiama.
                let extension = bounded(&get("extension"));
                if is_c2c_ring_leg(&name)
                    && !extension.is_empty()
                    && extension.chars().all(|c| c.is_ascii_digit())
                {
                    self.click_to_call = Some(extension);
                }
            }
            MARKER_API_TRANSFER => self.api_transfer_marker(at_ms, &get),
            MARKER_DND => {
                // L'interno chiamato direttamente era in non disturbare: il
                // passo spiega perché non ha squillato. La destinazione
                // d'uscita (casella, follow-me) apre i suoi passi.
                let extension = bounded(&get("extension"));
                if !extension.is_empty() {
                    self.dnd = true;
                    self.push_step(RawStep {
                        outcome: Some(StepOutcome::Success),
                        ..step(StepKind::Dnd, extension)
                    });
                }
            }
            "screened" => {
                let extension = bounded(&get("extension"));
                if !extension.is_empty() {
                    self.push_step(step(StepKind::Screened, extension));
                }
            }
            "passed_by_secretary" => {
                let extension = bounded(&get("extension"));
                if !extension.is_empty() {
                    self.push_step(RawStep {
                        from: non_empty(bounded(&get("secretary"))),
                        ..step(StepKind::PassedBySecretary, extension)
                    });
                }
            }
            "hop_limit" => {
                // Un nome che il dialplan non può scrivere arriva vuoto.
                let element =
                    non_empty(bounded(&get("name"))).unwrap_or_else(|| bounded(&get("number")));
                if !element.is_empty() {
                    self.push_step(RawStep {
                        detail: non_empty(bounded(&get("element"))),
                        ..step(StepKind::HopLimit, element)
                    });
                }
            }
            "hotdesk" => {
                // Vale solo all'inizio di una chiamata fatta dal telefono
                // della postazione: una parte trasferita dalla postazione
                // passa dallo stesso context (dialplan precedente alla
                // correzione) ma non è l'occupante che chiama.
                let (desk, user) = (get("desk"), get("user"));
                let from_desk = self
                    .channels
                    .first()
                    .is_some_and(|c| c.info.id == channel && identifier(&c.info.endpoint) == desk);
                if !from_desk
                    || user.is_empty()
                    || self.transferred
                    || self.any_dial
                    || self.desk_user.is_some()
                {
                    tracing::debug!(channel, "marcatore hotdesk fuori posto: ignorato");
                    return;
                }
                self.desk_user = Some(user.clone());
                self.push_step(RawStep {
                    detail: Some(user),
                    ..step(StepKind::Hotdesk, desk)
                });
            }
            "inbound_route" => {
                let route = get("route");
                self.inbound_entry(at_ms, get("trunk"), get("did"));
                self.inbound_route = Some(route.clone());
                self.push_step(step(StepKind::InboundRoute, route));
            }
            "trunk_full" => {
                // Trunk al limite di canali: il dialplan rifiuta la chiamata
                // come occupato (`Busy()`), senza rotta.
                let trunk = get("trunk");
                self.inbound_entry(at_ms, trunk.clone(), get("did"));
                self.refused_busy = true;
                self.push_step(step(StepKind::TrunkFull, trunk));
            }
            "schedule" => {
                // Una regola oraria della rotta in entrata (`schedule` vuoto:
                // «altrimenti»): corrisponde o no, e dove manda.
                let matched = get("matched") == "1";
                self.push_step(RawStep {
                    outcome: Some(if matched {
                        StepOutcome::ScheduleMatched
                    } else {
                        StepOutcome::ScheduleNotMatched
                    }),
                    detail: non_empty(destination_label(&get("destination"), &get("number"))),
                    ..step(StepKind::Schedule, get("schedule"))
                });
            }
            "outbound_route" => {
                // Dopo un trasferimento la rotta in uscita è un passaggio
                // del percorso, non cambia la direzione della chiamata.
                self.outbound |= !self.transferred;
                self.routed_out = true;
                self.push_step(step(StepKind::OutboundRoute, get("route")));
                // Con più trunk il marcatore non ha il trunk: lo dicono i
                // tentativi (vedi `trunk_dial`).
                // Vale per la gamba di questa rotta: una gamba successiva
                // (dopo un trasferimento) può avere un solo trunk.
                let trunk = get("trunk");
                self.trunk_from_attempts = trunk.is_empty();
                if !trunk.is_empty() {
                    self.push_step(step(StepKind::OutboundTrunk, trunk));
                }
            }
            "trunk_try" => {
                let trunk = get("trunk");
                self.trunk_try(at_ms, trunk, &get("status"), &get("cause"));
            }
            "queue" => {
                let number = bounded(&get("queue"));
                let queue_name = non_empty(bounded(&get("name")));
                self.queue_entered = true;
                let logged = self.try_push_step(RawStep {
                    name: queue_name.clone(),
                    ..step(StepKind::QueueEnter, number.clone())
                });
                self.queue = Some(OpenQueue {
                    number,
                    name: queue_name,
                    entered_ms: at_ms,
                    channel: channel.to_string(),
                    named_marker: named,
                    logged,
                });
            }
            _ => {}
        }
    }

    /// `Dial` del `;2` della gamba d'anello `leg` verso un telefono `peer`
    /// dell'interno del click-to-call: il passo `click_to_call` (uno per
    /// tutti i telefoni chiamati insieme), con l'esito dello squillo. Non è
    /// un `ring`, non risponde la chiamata e non dà `answered_by`.
    fn click_to_call_dial(
        &mut self,
        at_ms: i64,
        leg: &AriChannel,
        peer: &AriChannel,
        dialstatus: &str,
    ) {
        if dialstatus.is_empty() {
            if self.rings.contains_key(&peer.id) {
                return;
            }
            let subject = self
                .click_to_call
                .clone()
                .or_else(|| c2c_extension(&leg.name).map(str::to_string))
                .unwrap_or_default();
            let shared = self.c2c_peers.iter().find_map(|other| {
                self.rings
                    .get(other)
                    .filter(|ring| ring.state == RingState::Open)
                    .map(|ring| ring.step)
            });
            self.c2c_peers.insert(peer.id.clone());
            self.rings.insert(
                peer.id.clone(),
                Ring {
                    step: shared.unwrap_or_else(|| self.next_step_index()),
                    state: RingState::Open,
                },
            );
            if shared.is_none() {
                self.push_step(app_step(at_ms, StepKind::ClickToCall, subject));
            }
            return;
        }
        if DIAL_PROGRESS.contains(&dialstatus) {
            return;
        }
        let closing = self
            .rings
            .get_mut(&peer.id)
            .filter(|ring| ring.state != RingState::Closed)
            .map(|ring| {
                ring.state = RingState::Closed;
                ring.step
            });
        self.ring_status
            .insert(peer.id.clone(), dialstatus.to_string());
        if let Some(step) = closing {
            self.settle_ring(step, at_ms);
        }
    }

    /// Marcatore `api_transfer` del server (spec §10.3): il passo `transfer`
    /// di un trasferimento dal telefono, verso la destinazione dell'ultima
    /// gamba di consultazione dell'interno `from` (`sys_cmdtr_{from}` per il
    /// cieco, `sys_cmdas_{from}` con consultazione). I canali di chi
    /// trasferisce non chiudono la chiamata.
    fn api_transfer_marker(&mut self, at_ms: i64, get: &impl Fn(&str) -> String) {
        let from = bounded(&get("from"));
        let (detail, prefix) = match get("mode").as_str() {
            "blind" => ("cieco", "sys_cmdtr_"),
            "attended" => ("con consultazione", "sys_cmdas_"),
            _ => return,
        };
        if from.is_empty() || !from.chars().all(|c| c.is_ascii_digit()) {
            return;
        }
        let context = format!("{prefix}{from}");
        let Some(subject) = self
            .channels
            .iter()
            .rev()
            .filter(|c| local_app_context(&c.info.name) == Some(context.as_str()))
            .find_map(|c| local_exten(&c.info.name))
            .map(bounded)
        else {
            tracing::debug!("marcatore api_transfer senza consultazione: ignorato");
            return;
        };
        let c2c_actor = self.click_to_call.as_deref() == Some(from.as_str());
        let actors: Vec<String> = self
            .channels
            .iter()
            .filter(|c| {
                let phone = c.info.name.starts_with("PJSIP/")
                    && !c.trunk
                    && identifier(&c.info.endpoint) == from;
                phone || (c2c_actor && is_c2c_ring_leg(&c.info.name))
            })
            .map(|c| c.info.id.clone())
            .collect();
        self.transferers.extend(actors);
        self.transferred = true;
        let external = !self.is_extension_like(&subject);
        self.push_step(RawStep {
            subject_external: external,
            outcome: Some(StepOutcome::Success),
            detail: Some(detail.to_string()),
            from: Some(from),
            ..app_step(at_ms, StepKind::Transfer, subject)
        });
    }

    /// Marcatore `recording` dell'hangup handler: un passo del percorso e il
    /// tratto da salvare. Senza origine o oggetto si ignora. Per una sala
    /// (`conference`) solo il passo: il file lo raccoglie il runtime delle
    /// sale.
    fn recording_marker(&mut self, at_ms: i64, get: &impl Fn(&str) -> String) {
        let (origin, subject) = (bounded(&get("origin")), bounded(&get("subject")));
        if !matches!(
            origin.as_str(),
            "inbound_route" | "outbound_route" | "queue" | "extension" | "on_demand" | "conference"
        ) || subject.is_empty()
        {
            return;
        }
        let on_demand = origin == "on_demand";
        let epoch = |key: &str| get(key).trim().parse::<i64>().ok();
        let Some(end_s) = epoch("end") else {
            return;
        };
        if origin != "conference" && self.recordings.len() < MAX_CALL_RECORDINGS {
            self.recordings.push(RawRecording {
                origin: origin.clone(),
                subject: subject.clone(),
                file: non_empty(path_field(&get("file"))),
                start_s: epoch("start"),
                linkedid: non_empty(bounded(&get("linkedid"))),
                last: non_empty(path_field(&get("last"))),
                end_s,
            });
        }
        self.push_step(RawStep {
            detail: Some(if on_demand { "tasto" } else { "regola" }.to_string()),
            name: Some(origin),
            ..RawStep {
                at_ms,
                kind: StepKind::Recording,
                subject,
                subject_external: false,
                outcome: None,
                duration_ms: None,
                from: None,
                detail: None,
                name: None,
            }
        });
    }

    /// Chiude il passaggio `voicemail` aperto: durata fino a `at_ms` ed esito
    /// (`left`: messaggio lasciato; `None`: esito mai arrivato).
    fn close_voicemail(&mut self, at_ms: i64, left: Option<bool>) {
        let Some((index, started_ms)) = self.voicemail.take() else {
            return;
        };
        if let Some(step) = self.steps.get_mut(index) {
            step.duration_ms = Some((at_ms - started_ms).max(0));
            step.outcome = left.map(|left| {
                if left {
                    StepOutcome::VoicemailLeft
                } else {
                    StepOutcome::VoicemailNotLeft
                }
            });
        }
    }

    /// Aggiunge un passaggio; oltre [`MAX_CALL_STEPS`] lo scarta e segna il
    /// percorso incompleto. `true` se il passaggio è entrato.
    fn try_push_step(&mut self, step: RawStep) -> bool {
        if self.steps.len() < MAX_CALL_STEPS {
            self.steps.push(step);
            true
        } else {
            self.incomplete = true;
            false
        }
    }

    /// Indice che avrà il prossimo passaggio, [`NO_STEP`] oltre il tetto:
    /// un'uscita dalla coda aggiunta dopo non va scambiata per lui.
    fn next_step_index(&self) -> usize {
        if self.steps.len() < MAX_CALL_STEPS {
            self.steps.len()
        } else {
            NO_STEP
        }
    }

    /// Come [`OpenCall::try_push_step`], quando non importa se è entrato.
    fn push_step(&mut self, step: RawStep) {
        self.try_push_step(step);
    }

    /// Uscita dalla coda: se l'ingresso è nel percorso c'è anche lei, oltre
    /// il tetto (una sola per ingresso).
    fn push_queue_leave(&mut self, logged: bool, step: RawStep) {
        if logged {
            self.steps.push(step);
        } else {
            self.push_step(step);
        }
    }

    /// Il marcatore `answered` di un'uscita esterna: ora la chiamata è
    /// risposta, e lo squillo del trunk con lei.
    fn external_answered(&mut self, at_ms: i64, leg: &str) {
        self.answered_ms.get_or_insert(at_ms);
        let Some((base, _)) = local_leg(leg) else {
            return;
        };
        let Some(peer) = self.pending_external.remove(base) else {
            self.confirmed_external.insert(base.to_string());
            return;
        };
        let closing = self
            .rings
            .get_mut(&peer)
            .filter(|ring| ring.state != RingState::Closed)
            .map(|ring| {
                ring.state = RingState::Closed;
                ring.step
            });
        self.ring_status.insert(peer.clone(), "ANSWER".to_string());
        if let Some(step) = closing {
            self.settle_ring(step, at_ms);
        }
        if !self.answered_peers.contains(&peer) {
            self.answered_peers.push(peer);
        }
    }

    /// Oltre [`MAX_CALL_CHANNELS`] scorda i canali già chiusi che non
    /// servono più per esito e chiusura, conservando lo stato dei loro
    /// squilli. Restituisce gli id scordati.
    fn prune_channels(&mut self) -> Vec<String> {
        if self.channels.len() <= MAX_CALL_CHANNELS {
            return Vec::new();
        }
        let mut kept: HashSet<&str> = HashSet::new();
        kept.extend(self.channels.first().map(|c| c.info.id.as_str()));
        kept.extend(self.answered_peers.iter().map(String::as_str));
        kept.extend(self.transferers.iter().map(String::as_str));
        kept.extend(
            self.ring_order
                .iter()
                .rev()
                .take(KEPT_RINGS)
                .map(String::as_str),
        );
        kept.extend(self.attempt.as_ref().map(|a| a.peer.as_str()));
        kept.extend(
            self.failed_attempt
                .as_ref()
                .and_then(|failed| failed.peer.as_deref()),
        );
        kept.extend(self.queue.as_ref().map(|q| q.channel.as_str()));
        kept.extend(
            self.rings
                .iter()
                .filter(|(_, ring)| ring.state == RingState::Open)
                .map(|(peer, _)| peer.as_str()),
        );
        let excess = self.channels.len() - MAX_CALL_CHANNELS / 2;
        let gone: Vec<String> = self
            .channels
            .iter()
            .filter(|c| !c.live && !kept.contains(c.info.id.as_str()))
            .take(excess)
            .map(|c| c.info.id.clone())
            .collect();
        let forgotten: HashSet<&str> = gone.iter().map(String::as_str).collect();
        for id in &gone {
            let rang = self.rings.remove(id).is_some();
            let status = self.ring_status.remove(id);
            if rang && !self.superseded.contains(id) && !self.c2c_peers.contains(id) {
                self.past_statuses
                    .insert(status.unwrap_or_else(|| "NOANSWER".to_string()));
            }
            self.ring_subjects.remove(id);
            self.ring_callers.remove(id);
            self.mobile_rejected.remove(id);
            self.superseded.remove(id);
        }
        self.ring_order
            .retain(|peer| !forgotten.contains(peer.as_str()));
        self.pending_external
            .retain(|_, peer| !forgotten.contains(peer.as_str()));
        self.channels
            .retain(|c| !forgotten.contains(c.info.id.as_str()));
        gone
    }

    /// Ultimo passaggio `kind` di `subject` ancora senza esito.
    fn open_app_step(&mut self, kind: StepKind, subject: &str) -> Option<&mut RawStep> {
        self.steps
            .iter_mut()
            .rev()
            .find(|s| s.kind == kind && s.subject == subject && s.outcome.is_none())
    }

    /// Dà esito e destinazione al passaggio aperto di `subject`, o ne apre
    /// uno se manca (ingresso perso con la sessione ARI).
    fn settle_app_step(
        &mut self,
        at_ms: i64,
        kind: StepKind,
        subject: String,
        outcome: StepOutcome,
        detail: Option<String>,
    ) {
        if let Some(open) = self.open_app_step(kind, &subject) {
            open.outcome = Some(outcome);
            open.detail = detail;
            return;
        }
        self.push_step(RawStep {
            at_ms,
            kind,
            subject,
            subject_external: false,
            outcome: Some(outcome),
            duration_ms: None,
            detail,
            from: None,
            name: None,
        });
    }

    /// Entrata dal trunk `trunk` con il DID `did` del marcatore: il DID
    /// passa nel passaggio `inbound_trunk`, che nasce qui se manca.
    fn inbound_entry(&mut self, at_ms: i64, trunk: String, did: String) {
        if !did.is_empty() {
            self.did = Some(did.clone());
        }
        match self
            .steps
            .iter_mut()
            .find(|s| s.kind == StepKind::InboundTrunk)
        {
            Some(entry) => {
                if !did.is_empty() {
                    entry.detail = Some(did);
                }
            }
            None => self.push_step(RawStep {
                at_ms,
                kind: StepKind::InboundTrunk,
                subject: trunk,
                subject_external: false,
                outcome: None,
                duration_ms: None,
                detail: non_empty(did),
                from: None,
                name: None,
            }),
        }
    }

    /// Marcatore `trunk_try` dopo un tentativo su `trunk`. Solo un trunk che
    /// non ha portato la chiamata (come nel dialplan: `CHANUNAVAIL` salvo
    /// numero rifiutato, `CONGESTION`, `FULL` del limite di canali) apre un
    /// tentativo fallito; occupato, nessuna risposta e annullata sono
    /// l'esito dello squillo.
    fn trunk_try(&mut self, at_ms: i64, trunk: String, status: &str, cause: &str) {
        let refused = cause
            .parse::<u8>()
            .is_ok_and(|cause| REFUSED_NUMBER_CAUSES.contains(&cause));
        let outcome = match status {
            "FULL" => StepOutcome::TrunkFull,
            "CONGESTION" => StepOutcome::TrunkCongested,
            "CHANUNAVAIL" if !refused => StepOutcome::TrunkUnavailable,
            _ => return,
        };
        self.next_attempt(&trunk);
        let (peer, steps) = match self.attempt.take() {
            Some(attempt) if attempt.trunk == trunk => (Some(attempt.peer), attempt.steps),
            other => {
                self.attempt = other;
                (None, Vec::new())
            }
        };
        self.failed_attempt = Some(FailedAttempt {
            at_ms,
            trunk,
            outcome,
            peer,
            steps,
        });
    }

    /// Comincia un tentativo su `trunk`: il tentativo fallito su un altro
    /// trunk diventa il passaggio `trunk_try` verso questo, e il suo squillo
    /// esce dal percorso e dall'esito.
    fn next_attempt(&mut self, trunk: &str) {
        if self
            .failed_attempt
            .as_ref()
            .is_none_or(|failed| failed.trunk == trunk)
        {
            return;
        }
        if let Some(mut failed) = self.failed_attempt.take() {
            self.dropped_steps.extend(std::mem::take(&mut failed.steps));
            self.superseded.extend(failed.peer.clone());
            self.steps
                .push(failed_step(failed, Some(trunk.to_string())));
        }
    }

    /// `Dial` di una rotta in uscita verso il canale `peer` del trunk
    /// `trunk`, prima del suo passaggio `ring`. Con più trunk nella rotta
    /// il trunk usato è un passaggio `outbound_trunk` del tentativo.
    fn trunk_dial(&mut self, at_ms: i64, trunk: &str, peer: &str) {
        self.next_attempt(trunk);
        let mut steps = Vec::new();
        if self.trunk_from_attempts {
            steps.push(self.next_step_index());
            self.push_step(RawStep {
                at_ms,
                kind: StepKind::OutboundTrunk,
                subject: trunk.to_string(),
                subject_external: false,
                outcome: None,
                duration_ms: None,
                detail: None,
                from: None,
                name: None,
            });
        }
        // Il passaggio `ring` che segue.
        steps.push(self.next_step_index());
        self.attempt = Some(TrunkAttempt {
            trunk: trunk.to_string(),
            peer: peer.to_string(),
            steps,
        });
    }

    /// Il cellulare comincia a squillare (marcatore `ring` della gamba `;2`
    /// di `leg`): passaggio `ring` legato alla gamba `;1`, che il `Dial`
    /// dell'interno chiude.
    fn mobile_ring(&mut self, at_ms: i64, leg: &str, number: String) {
        let Some(first_leg) = self
            .channels
            .iter()
            .find(|c| local_siblings(&c.info.name, leg))
            .map(|c| c.info.id.clone())
        else {
            return;
        };
        if self.rings.contains_key(&first_leg) {
            return;
        }
        let subject = match non_empty(number) {
            Some(number) => number,
            None => self
                .ring_subjects
                .get(&first_leg)
                .map(|(subject, _)| subject.clone())
                .unwrap_or_default(),
        };
        self.ring_subjects
            .insert(first_leg.clone(), (subject.clone(), true));
        self.rings.insert(
            first_leg.clone(),
            Ring {
                step: self.next_step_index(),
                state: RingState::Open,
            },
        );
        // Il canale `;1` è lo squillo verso un numero esterno (anche se il
        // marcatore arriva prima del `Dial` dell'interno).
        if let Some(state) = self.channel_mut(&first_leg) {
            state.trunk = true;
        }
        self.ring_order.push(first_leg);
        self.push_step(RawStep {
            at_ms,
            kind: StepKind::Ring,
            subject,
            subject_external: true,
            outcome: None,
            duration_ms: None,
            detail: Some(MOBILE_DETAIL.to_string()),
            from: None,
            name: None,
        });
    }

    /// Esito e durata del passaggio `ring` numero `step` quando uno dei suoi
    /// squilli si chiude. Un passaggio può avere più squilli (i telefoni di
    /// un interno chiamati insieme): finché uno è aperto non cambia; poi
    /// vale "risposto" se uno ha risposto, "nessuna risposta" se uno non ha
    /// risposto (o è sparito senza `Dial` finale), "occupato" se lo erano
    /// tutti, altrimenti "non raggiungibile". La durata va dal primo squillo
    /// all'ultima chiusura. Con un solo squillo è l'esito del suo `Dial`.
    fn settle_ring(&mut self, step: usize, at_ms: i64) {
        let mut statuses = Vec::new();
        for (peer, ring) in &self.rings {
            if ring.step != step {
                continue;
            }
            match ring.state {
                RingState::Open => return,
                RingState::DestroyFallback => statuses.push("NOANSWER"),
                RingState::Closed => statuses.push(
                    self.ring_status
                        .get(peer)
                        .map(String::as_str)
                        .unwrap_or("NOANSWER"),
                ),
            }
        }
        let outcome = if statuses.contains(&"ANSWER") {
            StepOutcome::Answered
        } else if statuses.iter().any(|s| matches!(*s, "NOANSWER" | "CANCEL")) {
            StepOutcome::NoAnswer
        } else if !statuses.is_empty() && statuses.iter().all(|s| *s == "BUSY") {
            StepOutcome::Busy
        } else {
            StepOutcome::Unreachable
        };
        if let Some(step) = self.steps.get_mut(step) {
            step.outcome = Some(outcome);
            step.duration_ms = Some(at_ms - step.at_ms);
        }
    }

    /// Il chiamante in coda se ne va senza risposta (riaggancio o
    /// `QUEUESTATUS`): uscita dalla coda "persa".
    fn caller_left_queue(&mut self, channel: &str, at_ms: i64) {
        if self.queue.as_ref().is_some_and(|q| q.channel == channel)
            && let Some(queue) = self.queue.take()
        {
            let logged = queue.logged;
            self.push_queue_leave(logged, queue_leave(queue, at_ms, StepOutcome::Lost));
        }
    }

    /// `true` se `number` ha il numero di cifre di un interno noto nella
    /// chiamata (endpoint `{slug}-{interno}` che non è un trunk).
    fn is_extension_like(&self, number: &str) -> bool {
        !number.is_empty()
            && self.channels.iter().any(|c| {
                let id = identifier(&c.info.endpoint);
                !c.trunk
                    && !c.service
                    && c.info.endpoint.contains('-')
                    && id.chars().all(|ch| ch.is_ascii_digit())
                    && id.len() == number.len()
            })
    }

    /// Canale che ha chiuso: fra il chiamante, chi ha risposto e chi ha
    /// rifiutato l'ultimo squillo (occupato o non raggiungibile), esclusi
    /// i canali che hanno trasferito, il primo con un `ChannelHangupRequest`
    /// o, se nessuno, il primo distrutto.
    fn closer(&self) -> Option<&ChannelState> {
        let first = self.channels.first()?;
        let mut relevant: Vec<&str> = vec![first.info.id.as_str()];
        relevant.extend(self.answered_peers.iter().map(String::as_str));
        if self.answered_ms.is_none()
            && let Some(peer) = self.ring_order.iter().rev().find(|peer| {
                !self.mobile_rejected.contains(*peer) && !self.superseded.contains(*peer)
            })
            && self
                .ring_status
                .get(peer)
                .is_some_and(|s| s != "NOANSWER" && s != "CANCEL")
        {
            relevant.push(peer.as_str());
        }
        let candidates: Vec<&ChannelState> = self
            .channels
            .iter()
            .filter(|c| relevant.contains(&c.info.id.as_str()))
            .filter(|c| !self.transferers.contains(&c.info.id) && !c.service)
            .collect();
        let earliest = |time: fn(&ChannelState) -> Option<(i64, u64)>| {
            candidates
                .iter()
                .filter_map(|c| time(c).map(|t| (t, *c)))
                .fold(
                    None,
                    |best: Option<((i64, u64), &ChannelState)>, (t, c)| match best {
                        Some((bt, _)) if bt <= t => best,
                        _ => Some((t, c)),
                    },
                )
                .map(|(_, c)| c)
        };
        earliest(|c| c.hangup_request.map(|(t, _)| (t, c.hangup_seq)))
            .or_else(|| earliest(|c| c.destroyed.as_ref().map(|(t, _, _)| (*t, 0))))
    }

    /// Un'applicazione ha preso la chiamata senza farla squillare (chi
    /// chiama riaggancia nell'IVR o dopo un audio): non è un guasto, salvo
    /// un'uscita rifiutata o il limite di salti.
    fn served_by_app(&self) -> bool {
        let has = |kinds: &[&str]| self.steps.iter().any(|s| kinds.contains(&s.kind.as_str()));
        has(&[
            "ivr",
            "ring_group",
            "follow_me",
            "sound",
            "paging",
            "parked",
        ]) && !has(&["external_refused", "hop_limit"])
    }

    fn finish(mut self, interrupted: bool) -> CompletedCall {
        // Casella senza esito (marcatore perso): la durata arriva alla fine
        // della chiamata, l'esito resta sconosciuto.
        let last_ms = self.last_ms;
        self.close_voicemail(last_ms, None);
        // Ultimo tentativo fallito, senza un trunk dopo: se il trunk ha
        // squillato l'esito è nello squillo, se era pieno resta il passaggio.
        if let Some(failed) = self.failed_attempt.take()
            && failed.peer.is_none()
        {
            self.push_step(failed_step(failed, None));
        }
        // Click-to-call senza squillo dell'interno (numero senza strada: la
        // gamba d'anello chiude prima del `Dial`, a volte prima del
        // marcatore): il passo c'è lo stesso, senza riuscita.
        if !interrupted
            && self.c2c_peers.is_empty()
            && let Some(extension) = self.click_to_call.clone()
            && self
                .channels
                .iter()
                .filter(|c| is_c2c_ring_leg(&c.info.name))
                .all(|c| !c.live)
        {
            let started_ms = self.started_ms;
            self.push_step(RawStep {
                outcome: Some(StepOutcome::NotStarted),
                ..app_step(started_ms, StepKind::ClickToCall, extension)
            });
        }
        if !self.dropped_steps.is_empty() {
            let mut index = 0;
            self.steps.retain(|_| {
                index += 1;
                !self.dropped_steps.contains(&(index - 1))
            });
        }
        let ended_ms = if interrupted {
            self.last_ms
        } else {
            self.channels
                .iter()
                .filter_map(|c| c.destroyed.as_ref().map(|(t, _, _)| *t))
                .max()
                .unwrap_or(self.last_ms)
        };
        if !interrupted && let Some(queue) = self.queue.take() {
            let logged = queue.logged;
            self.push_queue_leave(logged, queue_leave(queue, ended_ms, StepOutcome::Lost));
        }
        // Chiusura: chi e con quale causa.
        let closing = self.closer().map(|closer| {
            let is_caller = self
                .channels
                .first()
                .is_some_and(|c| c.info.id == closer.info.id);
            let at = closer
                .hangup_request
                .map(|(t, _)| t)
                .or(closer.destroyed.as_ref().map(|(t, _, _)| *t))
                .unwrap_or(ended_ms);
            let cause = match (&closer.destroyed, closer.hangup_request) {
                (Some((_, cause, text)), _) => Some((*cause, text.clone())),
                (None, Some((_, Some(cause)))) => Some((cause, String::new())),
                _ => None,
            };
            (at, is_caller, cause)
        });
        if let Some((at, is_caller, cause)) = &closing {
            self.steps.push(RawStep {
                at_ms: *at,
                kind: StepKind::Hangup,
                subject: if *is_caller { "chiamante" } else { "chiamato" }.to_string(),
                subject_external: false,
                outcome: None,
                duration_ms: None,
                detail: cause.as_ref().map(|(code, text)| {
                    if text.is_empty() {
                        code.to_string()
                    } else {
                        format!("{code} {text}")
                    }
                }),
                from: None,
                name: None,
            });
        }
        // Ordine per istante, stabile: a pari istante resta l'ordine di
        // arrivo (la chiusura, aggiunta per ultima, resta dopo l'uscita
        // dalla coda dello stesso istante).
        self.steps.sort_by_key(|s| s.at_ms);
        let closing_cause = closing.and_then(|(_, _, cause)| cause).map(|(c, _)| c);

        // Esito di tutti gli squilli (telefoni, postazione, cellulare): il
        // cellulare occupato non fa "occupata" una chiamata in cui il
        // telefono ha squillato senza risposta.
        let mut statuses: Vec<&str> = self
            .ring_order
            .iter()
            .filter(|peer| !self.superseded.contains(*peer))
            .filter_map(|peer| self.ring_status.get(peer))
            .chain(&self.past_statuses)
            .map(String::as_str)
            .collect();
        // Click-to-call in cui `D` non ha mai squillato: l'esito è quello
        // dello squillo di `A`.
        if statuses.is_empty() {
            statuses.extend(
                self.c2c_peers
                    .iter()
                    .filter_map(|peer| self.ring_status.get(peer))
                    .map(String::as_str),
            );
        }
        let outcome = if interrupted {
            OutcomeKind::Interrupted
        } else if self.answered_ms.is_some() {
            OutcomeKind::Answered
        } else if self.refused_busy {
            OutcomeKind::Busy
        } else if self.queue_entered {
            OutcomeKind::LostInQueue
        } else if self.dnd && statuses.is_empty() {
            // Interno in non disturbare e nulla ha squillato: senza uscita il
            // dialplan chiude con la causa 17 (occupato), altrimenti la
            // chiamata è finita in casella senza risposta.
            if closing_cause == Some(17) {
                OutcomeKind::Busy
            } else {
                OutcomeKind::NoAnswer
            }
        } else if statuses.iter().any(|s| matches!(*s, "CANCEL" | "NOANSWER")) {
            // Il chiamante ha rinunciato mentre squillava (o lo squillo è
            // scaduto): Asterisk 22.11 chiude un CANCEL PJSIP con la causa
            // 127, che non è un guasto.
            OutcomeKind::NoAnswer
        } else if !statuses.is_empty() && statuses.iter().all(|s| *s == "BUSY") {
            OutcomeKind::Busy
        } else if statuses
            .iter()
            .any(|s| matches!(*s, "CONGESTION" | "CHANUNAVAIL"))
            || (!self.any_dial && !self.served_by_app())
            || closing_cause.is_some_and(|c| !REGULAR_CAUSES.contains(&c))
        {
            OutcomeKind::Failed
        } else {
            OutcomeKind::NoAnswer
        };

        let first = self.channels.first().map(|c| &c.info);
        let inbound = first.is_some_and(|c| c.context.starts_with(TRUNK_CONTEXT_PREFIX));
        // Senza marcatore (chiamata vista solo dall'istantanea) un primo
        // canale fermo nel context di una rotta in uscita è in uscita.
        let in_outbound_route = first.is_some_and(|c| is_outbound_route_context(&c.context));
        // Click-to-call: la direzione dal destinatario, come una chiamata
        // fatta da `A`: verso un trunk se `D` vi ha squillato; se `D` non ha
        // mai squillato, se il numero non ha la forma di un interno (le cifre
        // di `A`).
        let click_to_call = self.click_to_call.take();
        let c2c_external = click_to_call.as_ref().is_some_and(|extension| {
            let rings = || self.steps.iter().filter(|s| s.kind == StepKind::Ring);
            let to = self.c2c_to.as_deref().unwrap_or_default();
            let extension_like =
                to.len() == extension.len() && to.chars().all(|c| c.is_ascii_digit());
            rings().any(|s| s.subject_external)
                || (rings().next().is_none() && !to.is_empty() && !extension_like)
        });
        let direction = if inbound {
            Direction::Inbound
        } else if self.outbound || in_outbound_route || c2c_external {
            Direction::Outbound
        } else {
            Direction::Internal
        };
        let first_exten = first.map(|c| c.exten.clone()).unwrap_or_default();
        let c2c_to = self.c2c_to.take().unwrap_or_default();
        let (callee_number, callee_name) = if click_to_call.is_some() {
            // Il numero richiesto; verso un trunk quello mandato, come oggi.
            let sent = (direction == Direction::Outbound)
                .then(|| {
                    self.steps
                        .iter()
                        .find(|s| s.kind == StepKind::Ring && s.subject_external)
                        .map(|s| s.subject.clone())
                })
                .flatten();
            (sent.unwrap_or(c2c_to), String::new())
        } else if inbound {
            (
                // Senza marcatore il DID è l'exten iniziale filtrato come nel
                // dialplan: `s` (Request-URI senza numero) non è un numero.
                self.did.clone().unwrap_or_else(|| filter_did(&first_exten)),
                self.inbound_route.clone().unwrap_or_default(),
            )
        } else if direction == Direction::Outbound {
            // Il numero mandato al trunk (dopo `strip` e `prepend` della
            // rotta) è il primo squillo esterno; il numero composto, con il
            // prefisso d'accesso, solo se lo squillo manca.
            let sent = self
                .steps
                .iter()
                .find(|s| s.kind == StepKind::Ring && s.subject_external)
                .map(|s| s.subject.clone());
            (sent.unwrap_or(first_exten), String::new())
        } else {
            (first_exten, String::new())
        };

        // Da una postazione occupata il chiamante è l'occupante: il nome lo
        // risolve chi conosce gli interni del tenant.
        let (caller_number, caller_name) = match click_to_call.or(self.desk_user.take()) {
            Some(user) => (user, String::new()),
            None => (
                first.map(|c| c.caller_number.clone()).unwrap_or_default(),
                first.map(|c| c.caller_name.clone()).unwrap_or_default(),
            ),
        };
        CompletedCall {
            linkedid: self.linkedid,
            caller_number,
            caller_name,
            channels: self
                .channels
                .into_iter()
                .filter(|c| !c.service)
                .map(|c| c.info)
                .collect(),
            started_ms: self.started_ms,
            answered_ms: self.answered_ms,
            ended_ms,
            direction,
            callee_number,
            callee_name,
            outcome,
            answered_by: self.answered_by,
            incomplete: self.incomplete || interrupted,
            steps: self.steps,
            recordings: self.recordings,
        }
    }
}

/// `true` se l'evento riguarda un canale di `ygg-astdb`: l'accesso ad AstDB
/// via ARI non è una chiamata, e quei canali non si legano mai ad altri.
fn touches_astdb(event: &AriCallEvent) -> bool {
    let astdb = |channel: &AriChannel| yggdrasil_ari::is_astdb_channel(&channel.name);
    match event {
        AriCallEvent::ChannelCreated(channel)
        | AriCallEvent::ChannelStateChange(channel)
        | AriCallEvent::ChannelHangupRequest { channel, .. }
        | AriCallEvent::ChannelDestroyed { channel, .. }
        | AriCallEvent::ChannelUserevent { channel, .. }
        | AriCallEvent::ChannelEnteredBridge { channel, .. }
        | AriCallEvent::ChannelLeftBridge { channel, .. }
        | AriCallEvent::BridgeBlindTransfer { channel, .. } => astdb(channel),
        AriCallEvent::ChannelVarset { channel, .. } => channel.as_ref().is_some_and(astdb),
        AriCallEvent::Dial { caller, peer, .. } => {
            astdb(peer) || caller.as_ref().is_some_and(astdb)
        }
        AriCallEvent::BridgeAttendedTransfer {
            transferer_first_leg,
            transferer_second_leg,
            ..
        } => astdb(transferer_first_leg) || astdb(transferer_second_leg),
        AriCallEvent::ChannelHold(_)
        | AriCallEvent::ChannelUnhold(_)
        | AriCallEvent::EndpointStateChange(_) => false,
    }
}

/// Canale che identifica la chiamata di un evento, per riconoscere gli
/// eventi tardivi di chiamate già chiuse. `ChannelCreated` non lo è mai.
fn late_channel(event: &AriCallEvent) -> Option<&str> {
    match event {
        AriCallEvent::ChannelCreated(_) => None,
        AriCallEvent::ChannelStateChange(channel)
        | AriCallEvent::ChannelHangupRequest { channel, .. }
        | AriCallEvent::ChannelDestroyed { channel, .. }
        | AriCallEvent::ChannelUserevent { channel, .. }
        | AriCallEvent::ChannelEnteredBridge { channel, .. }
        | AriCallEvent::ChannelLeftBridge { channel, .. }
        | AriCallEvent::BridgeBlindTransfer { channel, .. } => Some(&channel.id),
        AriCallEvent::ChannelVarset { channel, .. } => channel.as_ref().map(|c| c.id.as_str()),
        AriCallEvent::Dial { peer, .. } => Some(&peer.id),
        AriCallEvent::BridgeAttendedTransfer {
            transferer_first_leg,
            ..
        } => Some(&transferer_first_leg.id),
        AriCallEvent::ChannelHold(_)
        | AriCallEvent::ChannelUnhold(_)
        | AriCallEvent::EndpointStateChange(_) => None,
    }
}

/// Passaggio `trunk_try` di un tentativo fallito; `next` è il trunk
/// provato dopo.
fn failed_step(failed: FailedAttempt, next: Option<String>) -> RawStep {
    RawStep {
        at_ms: failed.at_ms,
        kind: StepKind::TrunkTry,
        subject: failed.trunk,
        subject_external: false,
        outcome: Some(failed.outcome),
        duration_ms: None,
        detail: next,
        from: None,
        name: None,
    }
}

/// Passaggio di un'applicazione appena aperto, senza esito.
fn app_step(at_ms: i64, kind: StepKind, subject: String) -> RawStep {
    RawStep {
        at_ms,
        kind,
        subject,
        subject_external: false,
        outcome: None,
        duration_ms: None,
        detail: None,
        from: None,
        name: None,
    }
}

/// Campo di un marcatore: senza caratteri di controllo e al massimo
/// [`MAX_MARKER_FIELD`] caratteri.
fn bounded(value: &str) -> String {
    value
        .chars()
        .filter(|c| !c.is_control())
        .take(MAX_MARKER_FIELD)
        .collect()
}

/// Percorso di un marcatore: senza caratteri di controllo, limitato.
fn path_field(value: &str) -> String {
    value
        .chars()
        .filter(|c| !c.is_control())
        .take(MAX_PATH_FIELD)
        .collect()
}

/// Destinazione di un marcatore (`destination`, `target`) come si legge nel
/// percorso; `None` se il marcatore non la porta.
fn marker_destination(get: &impl Fn(&str) -> String) -> Option<String> {
    non_empty(destination_label(
        &bounded(&get("destination")),
        &bounded(&get("target")),
    ))
}

/// Destinazione come si legge nel percorso: `interno 100`, `coda 600`,
/// `numero 0612345` (censurato dal servizio del registro); un tipo
/// sconosciuto resta com'è.
fn destination_label(kind: &str, number: &str) -> String {
    let kind = match kind {
        "extension" => "interno",
        "queue" => "coda",
        "ivr" => "IVR",
        "ring_group" => "ring group",
        "sound" => "audio",
        "external" => "numero",
        "hangup" => return "riaggancio".to_string(),
        other => other,
    };
    format!("{kind} {number}").trim().to_string()
}

fn queue_leave(queue: OpenQueue, at_ms: i64, outcome: StepOutcome) -> RawStep {
    RawStep {
        at_ms,
        kind: StepKind::QueueLeave,
        subject: queue.number,
        subject_external: false,
        outcome: Some(outcome),
        duration_ms: Some(at_ms - queue.entered_ms),
        detail: None,
        from: None,
        name: queue.name,
    }
}

fn non_empty(value: String) -> Option<String> {
    (!value.is_empty()).then_some(value)
}

/// Ordine stabile per i gruppi di chiamate concluse insieme.
fn sort_calls(calls: &mut [CompletedCall]) {
    calls.sort_by(|a, b| (a.started_ms, &a.linkedid).cmp(&(b.started_ms, &b.linkedid)));
}

#[cfg(test)]
mod tests;
