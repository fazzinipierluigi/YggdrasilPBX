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

use std::collections::{HashMap, HashSet, VecDeque};

use yggdrasil_ari::{
    AriCallEvent, AriChannel, CallEvent, device_of, endpoint_of, identifier_of, parse_ari_time_ms,
};
use yggdrasil_telephony::cdr::record::{Direction, OutcomeKind};
use yggdrasil_telephony::config_gen::{
    C2C_TO_VAR, MARKER_API_TRANSFER, MARKER_CLICK_TO_CALL, MARKER_DND, PARK_STEP_VAR,
    REFUSED_NUMBER_CAUSES, SC_ORIGIN_VAR, SERVICES_APP,
};

use crate::call_services::paging::{PAGE_BRIDGE_PREFIX, PAGE_MEMBER_PREFIX};
use crate::call_services::parking::PARK_BRIDGE_PREFIX;

/// Nome dei `UserEvent` scritti nel dialplan generato.
const MARKER_EVENT: &str = "YggStep";

/// Esito del passaggio `voicemail` con il messaggio salvato.
pub const VOICEMAIL_LEFT: &str = "messaggio lasciato";
/// Esito del passaggio `voicemail` senza messaggio (riaggancio prima del
/// bip o errore della casella).
pub const VOICEMAIL_NOT_LEFT: &str = "nessun messaggio";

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
/// Context della gamba d'anello del click-to-call.
const C2C_RING_APP: &str = "sys_c2cring";
/// Prefissi dei context delle gambe dei comandi (`{prefisso}{interno}`).
const COMMAND_APPS: [&str; 3] = ["sys_cmd_", "sys_cmdtr_", "sys_cmdas_"];
/// Esito del passo `transfer` di un trasferimento dall'API: quello che
/// Asterisk dà a un trasferimento riuscito dal telefono.
const API_TRANSFER_RESULT: &str = "Success";
/// Esito del passo `dnd` (interno chiamato in non disturbare): il controllo
/// del dialplan è riuscito, la chiamata prosegue verso l'uscita.
const DND_RESULT: &str = "Success";
/// Esito del passo `click_to_call` quando l'interno non ha mai squillato
/// (numero senza strada: la gamba d'anello chiude prima del `Dial`).
const C2C_NOT_STARTED: &str = "non riuscito";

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
    pub kind: String,
    pub subject: String,
    /// `subject` è un numero esterno (da censurare). Per i trasferimenti è
    /// una stima del collettore: chi conosce gli interni del tenant la
    /// corregge.
    pub subject_external: bool,
    pub outcome: Option<String>,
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
    outcome: &'static str,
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

/// Accumulatore delle chiamate aperte.
#[derive(Debug, Default)]
pub struct Collector {
    /// Chiamate aperte per chiave (il `linkedid` della chiamata).
    calls: HashMap<String, OpenCall>,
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
    pub fn apply(&mut self, event: CallEvent) -> Vec<CompletedCall> {
        match event {
            CallEvent::Connected { mut channels } => {
                // I canali di `ygg-astdb` (accesso ad AstDB) non sono chiamate.
                channels.retain(|channel| !yggdrasil_ari::is_astdb_channel(&channel.name));
                self.connected(channels)
            }
            CallEvent::Disconnected => {
                for call in self.calls.values_mut() {
                    call.incomplete = true;
                }
                tracing::debug!(
                    open = self.calls.len(),
                    "sessione ARI chiusa: chiamate aperte segnate incomplete"
                );
                Vec::new()
            }
            CallEvent::Event { at_ms, event } => {
                if touches_astdb(&event) {
                    return Vec::new();
                }
                self.last_ms = self.last_ms.max(at_ms);
                if let Some(channel) = late_channel(&event)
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

    fn connected(&mut self, channels: Vec<AriChannel>) -> Vec<CompletedCall> {
        let present: HashSet<&str> = channels.iter().map(|c| c.id.as_str()).collect();
        let mut vanished = Vec::new();
        for (key, call) in &mut self.calls {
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
            .map(|channel| {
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

    fn event(&mut self, at_ms: i64, event: AriCallEvent) -> Vec<CompletedCall> {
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
                    self.park_bridge_entered(at_ms, bridge_id, &channel, key);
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
                        state.hangup_request = Some((at_ms, cause));
                        state.hangup_seq = seq;
                    }
                    call.caller_left_queue(&channel.id, at_ms);
                }
            }
            AriCallEvent::ChannelDestroyed {
                channel,
                cause,
                cause_txt,
            } => return self.destroyed(at_ms, &channel, cause, cause_txt),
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
                            call.origins.insert(channel.id.clone(), value);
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
                            *origin = (value, String::new());
                        } else {
                            origin.1 = value;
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
                        kind: "transfer".to_string(),
                        subject: exten,
                        subject_external: external,
                        outcome: non_empty(result),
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
                result,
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
                kind: "ring".to_string(),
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
                        ..queue_leave(queue, at_ms, "risposta")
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
            kind: "transfer".to_string(),
            subject,
            subject_external: external,
            outcome: non_empty(result),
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
            if let Some(state) = self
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
        let call = self.calls.entry(key.clone()).or_insert_with(|| {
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
            ..app_step(at_ms, "retrieved", slot)
        });
    }

    fn touch(&mut self, key: &str, at_ms: i64) {
        if let Some(call) = self.calls.get_mut(key) {
            call.last_ms = call.last_ms.max(at_ms);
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
                if step.kind != "inbound_trunk" {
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
                    context.starts_with("tenant-")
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
                kind: "inbound_trunk".to_string(),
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
                "parked"
            }
            "timeout" => {
                self.parked = None;
                "park_timeout"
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
        self.push_step(app_step(at_ms, "paging", group));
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
        let step = |kind: &str, subject: String| RawStep {
            at_ms,
            kind: kind.to_string(),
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
                    self.push_step(step("sound", sound));
                }
            }
            "external" if get("status") == "refused" => {
                let number = bounded(&get("number"));
                if !number.is_empty() {
                    self.push_step(RawStep {
                        subject_external: true,
                        detail: non_empty(bounded(&get("class"))),
                        ..step("external_refused", number)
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
                if self.try_push_step(step("voicemail", mailbox)) {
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
                self.push_step(step("voicemail_access", bounded(&get("mailbox"))));
            }
            "conference" => {
                let room = bounded(&get("room"));
                if !room.is_empty() {
                    self.push_step(step("conference", room));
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
                        outcome: Some(DND_RESULT.to_string()),
                        ..step(MARKER_DND, extension)
                    });
                }
            }
            "screened" => {
                let extension = bounded(&get("extension"));
                if !extension.is_empty() {
                    self.push_step(step("screened", extension));
                }
            }
            "passed_by_secretary" => {
                let extension = bounded(&get("extension"));
                if !extension.is_empty() {
                    self.push_step(RawStep {
                        from: non_empty(bounded(&get("secretary"))),
                        ..step("passed_by_secretary", extension)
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
                        ..step("hop_limit", element)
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
                    ..step("hotdesk", desk)
                });
            }
            "inbound_route" => {
                let route = get("route");
                self.inbound_entry(at_ms, get("trunk"), get("did"));
                self.inbound_route = Some(route.clone());
                self.push_step(step("inbound_route", route));
            }
            "trunk_full" => {
                // Trunk al limite di canali: il dialplan rifiuta la chiamata
                // come occupato (`Busy()`), senza rotta.
                let trunk = get("trunk");
                self.inbound_entry(at_ms, trunk.clone(), get("did"));
                self.refused_busy = true;
                self.push_step(step("trunk_full", trunk));
            }
            "schedule" => {
                // Una regola oraria della rotta in entrata (`schedule` vuoto:
                // «altrimenti»): corrisponde o no, e dove manda.
                let matched = get("matched") == "1";
                self.push_step(RawStep {
                    outcome: Some(if matched { "sì" } else { "no" }.to_string()),
                    detail: non_empty(destination_label(&get("destination"), &get("number"))),
                    ..step("schedule", get("schedule"))
                });
            }
            "outbound_route" => {
                // Dopo un trasferimento la rotta in uscita è un passaggio
                // del percorso, non cambia la direzione della chiamata.
                self.outbound |= !self.transferred;
                self.routed_out = true;
                self.push_step(step("outbound_route", get("route")));
                // Con più trunk il marcatore non ha il trunk: lo dicono i
                // tentativi (vedi `trunk_dial`).
                // Vale per la gamba di questa rotta: una gamba successiva
                // (dopo un trasferimento) può avere un solo trunk.
                let trunk = get("trunk");
                self.trunk_from_attempts = trunk.is_empty();
                if !trunk.is_empty() {
                    self.push_step(step("outbound_trunk", trunk));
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
                    ..step("queue_enter", number.clone())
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
                self.push_step(app_step(at_ms, "click_to_call", subject));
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
            outcome: Some(API_TRANSFER_RESULT.to_string()),
            detail: Some(detail.to_string()),
            from: Some(from),
            ..app_step(at_ms, "transfer", subject)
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
                kind: "recording".to_string(),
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
                    VOICEMAIL_LEFT
                } else {
                    VOICEMAIL_NOT_LEFT
                }
                .to_string()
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
    fn open_app_step(&mut self, kind: &str, subject: &str) -> Option<&mut RawStep> {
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
        kind: &str,
        subject: String,
        outcome: String,
        detail: Option<String>,
    ) {
        if let Some(open) = self.open_app_step(kind, &subject) {
            open.outcome = Some(outcome);
            open.detail = detail;
            return;
        }
        self.push_step(RawStep {
            at_ms,
            kind: kind.to_string(),
            subject,
            subject_external: false,
            outcome: Some(outcome),
            duration_ms: None,
            detail,
            from: None,
            name: None,
        });
    }

    /// Marcatore `ivr`: l'ingresso apre il passaggio, scelta o uscita lo
    /// chiudono con la destinazione.
    fn ivr_marker(&mut self, at_ms: i64, get: &impl Fn(&str) -> String) {
        let ivr = bounded(&get("ivr"));
        if ivr.is_empty() {
            return;
        }
        let key = || {
            bounded(&get("key"))
                .chars()
                .filter(|c| c.is_ascii_digit() || matches!(c, '*' | '#'))
                .collect::<String>()
        };
        let outcome = match get("result").as_str() {
            "enter" => {
                self.push_step(app_step(at_ms, "ivr", ivr));
                return;
            }
            "choice" => format!("premuto {}", key()),
            "direct" => format!("composto {}", key()),
            "no_input" => "nessuna scelta".to_string(),
            "invalid" => "opzione non valida".to_string(),
            _ => return,
        };
        let destination = marker_destination(get);
        self.settle_app_step(at_ms, "ivr", ivr, outcome, destination);
    }

    /// Marcatore `ring_group`. `answered` arriva dal canale che risponde: un
    /// canale `ext_out` è un membro esterno, ogni altro un interno.
    fn ring_group_marker(&mut self, at_ms: i64, channel: &str, get: &impl Fn(&str) -> String) {
        let group = bounded(&get("ring_group"));
        if group.is_empty() {
            return;
        }
        match get("result").as_str() {
            "enter" => self.push_step(app_step(at_ms, "ring_group", group)),
            "answered" => {
                let member = bounded(&get("member"));
                if member.is_empty() {
                    return;
                }
                let who = if is_external_leg(channel) {
                    self.external_answered(at_ms, channel);
                    format!("numero {member}")
                } else {
                    format!("interno {member}")
                };
                self.settle_app_step(
                    at_ms,
                    "ring_group",
                    group,
                    "risposto".to_string(),
                    Some(who),
                );
            }
            "no_answer" => {
                let destination = marker_destination(get);
                self.settle_app_step(
                    at_ms,
                    "ring_group",
                    group,
                    "nessuna risposta".to_string(),
                    destination,
                );
            }
            _ => {}
        }
    }

    /// Marcatore `queue_exit`: l'uscita dalla coda (già chiusa da
    /// `QUEUESTATUS`) prende il motivo e la destinazione.
    fn queue_exit_marker(&mut self, at_ms: i64, channel: &str, get: &impl Fn(&str) -> String) {
        let number = bounded(&get("queue"));
        let reason = match get("reason").as_str() {
            "timeout" => "tempo massimo",
            "full" => "coda piena",
            "no_agents" => "nessun operatore",
            _ => return,
        };
        if number.is_empty() {
            return;
        }
        self.caller_left_queue(channel, at_ms);
        let destination = marker_destination(get);
        let leave = self.steps.iter_mut().rev().find(|s| {
            s.kind == "queue_leave"
                && s.subject == number
                && s.detail.is_none()
                && s.outcome.as_deref() == Some("persa")
        });
        match leave {
            Some(leave) => {
                leave.outcome = Some(reason.to_string());
                leave.detail = destination;
            }
            None => self.push_step(RawStep {
                outcome: Some(reason.to_string()),
                detail: destination,
                name: non_empty(bounded(&get("name"))),
                ..app_step(at_ms, "queue_leave", number)
            }),
        }
    }

    /// Marcatore `follow_me`: un passaggio per l'ingresso (i telefoni
    /// dell'interno, passo 0) e uno per ogni passo. Se risponde un passo
    /// esterno, la chiamata è risposta per l'interno, come con il cellulare.
    fn follow_me_marker(&mut self, at_ms: i64, channel: &str, get: &impl Fn(&str) -> String) {
        let extension = bounded(&get("extension"));
        if extension.is_empty() {
            return;
        }
        match get("result").as_str() {
            "enter" => self.push_step(app_step(at_ms, "follow_me", extension)),
            "step" => {
                let Ok(position) = get("step").parse::<u16>() else {
                    return;
                };
                self.push_step(RawStep {
                    detail: marker_destination(get),
                    name: Some(format!("passo {position}")),
                    ..app_step(at_ms, "follow_me", extension)
                });
            }
            "answered" => {
                let Ok(position) = get("step").parse::<u16>() else {
                    return;
                };
                let label = (position > 0).then(|| format!("passo {position}"));
                if let Some(open) = self.steps.iter_mut().rev().find(|s| {
                    s.kind == "follow_me"
                        && s.subject == extension
                        && s.outcome.is_none()
                        && s.name == label
                }) {
                    open.outcome = Some("risposto".to_string());
                }
                if is_external_leg(channel) {
                    self.external_answered(at_ms, channel);
                    self.answered_by.get_or_insert(extension);
                }
            }
            "no_answer" => {
                if let Some(open) =
                    self.steps.iter_mut().rev().find(|s| {
                        s.kind == "follow_me" && s.subject == extension && s.name.is_none()
                    })
                {
                    open.outcome = Some("nessuna risposta".to_string());
                }
            }
            _ => {}
        }
    }

    /// Entrata dal trunk `trunk` con il DID `did` del marcatore: il DID
    /// passa nel passaggio `inbound_trunk`, che nasce qui se manca.
    fn inbound_entry(&mut self, at_ms: i64, trunk: String, did: String) {
        if !did.is_empty() {
            self.did = Some(did.clone());
        }
        match self.steps.iter_mut().find(|s| s.kind == "inbound_trunk") {
            Some(entry) => {
                if !did.is_empty() {
                    entry.detail = Some(did);
                }
            }
            None => self.push_step(RawStep {
                at_ms,
                kind: "inbound_trunk".to_string(),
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
            "FULL" => "pieno",
            "CONGESTION" => "congestionato",
            "CHANUNAVAIL" if !refused => "non disponibile",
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
                kind: "outbound_trunk".to_string(),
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
            kind: "ring".to_string(),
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
            "risposto"
        } else if statuses.iter().any(|s| matches!(*s, "NOANSWER" | "CANCEL")) {
            "nessuna risposta"
        } else if !statuses.is_empty() && statuses.iter().all(|s| *s == "BUSY") {
            "occupato"
        } else {
            "non raggiungibile"
        };
        if let Some(step) = self.steps.get_mut(step) {
            step.outcome = Some(outcome.to_string());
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
            self.push_queue_leave(logged, queue_leave(queue, at_ms, "persa"));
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
                outcome: Some(C2C_NOT_STARTED.to_string()),
                ..app_step(started_ms, "click_to_call", extension)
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
            self.push_queue_leave(logged, queue_leave(queue, ended_ms, "persa"));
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
                kind: "hangup".to_string(),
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
            let rings = || self.steps.iter().filter(|s| s.kind == "ring");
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
                        .find(|s| s.kind == "ring" && s.subject_external)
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
                .find(|s| s.kind == "ring" && s.subject_external)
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
        kind: "trunk_try".to_string(),
        subject: failed.trunk,
        subject_external: false,
        outcome: Some(failed.outcome.to_string()),
        duration_ms: None,
        detail: next,
        from: None,
        name: None,
    }
}

/// Passaggio di un'applicazione appena aperto, senza esito.
fn app_step(at_ms: i64, kind: &str, subject: String) -> RawStep {
    RawStep {
        at_ms,
        kind: kind.to_string(),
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

fn queue_leave(queue: OpenQueue, at_ms: i64, outcome: &str) -> RawStep {
    RawStep {
        at_ms,
        kind: "queue_leave".to_string(),
        subject: queue.number,
        subject_external: false,
        outcome: Some(outcome.to_string()),
        duration_ms: Some(at_ms - queue.entered_ms),
        detail: None,
        from: None,
        name: queue.name,
    }
}

/// Oggetto di uno squillo: il numero composto (esterno) per un `Dial` verso
/// `…@{slug}-{trunk}`, altrimenti l'interno del peer senza slug (anche per
/// `{slug}-{interno}/{uri}`, un contatto di un interno con più telefoni).
fn ring_subject(peer_name: &str, dialstring: &str) -> (String, bool) {
    let endpoint = endpoint_of(peer_name);
    // `{endpoint}/{uri}`: uno dei contatti di un interno con più telefoni
    // (il dialplan chiama `PJSIP/{endpoint}/{uri}` per ogni contatto). L'URI
    // contiene `@` ma non è un numero esterno.
    if dialstring
        .strip_prefix(endpoint.as_str())
        .is_some_and(|rest| rest.starts_with('/'))
    {
        return (identifier(&endpoint).to_string(), false);
    }
    match dialstring.split_once('@') {
        Some((number, _)) => {
            let number = number.rsplit_once('/').map_or(number, |(_, n)| n);
            (number.to_string(), true)
        }
        None => (identifier(&endpoint_of(peer_name)).to_string(), false),
    }
}

/// `acme-100` → `100`: gli identificatori non contengono `-`. Il browser di
/// un interno è l'interno (`acme-166.web` → `166`, spec 12 §10.2): i suoi
/// squilli, risposte e trasferimenti sono quelli dell'interno.
fn identifier(endpoint: &str) -> &str {
    device_of(identifier_of(endpoint)).0
}

/// Gamba di un canale `Local`: `Local/{exten}@{context}-{seq};{n}` →
/// (`Local/{exten}@{context}-{seq}`, `n`).
fn local_leg(name: &str) -> Option<(&str, &str)> {
    name.rsplit_once(';')
        .filter(|(base, leg)| base.starts_with("Local/") && matches!(*leg, "1" | "2"))
}

/// Le due gambe (diverse) dello stesso canale `Local`.
fn local_siblings(a: &str, b: &str) -> bool {
    match (local_leg(a), local_leg(b)) {
        (Some((base_a, leg_a)), Some((base_b, leg_b))) => base_a == base_b && leg_a != leg_b,
        _ => false,
    }
}

/// Ultimo pezzo del context di un canale `Local` di un tenant:
/// `Local/m1@tenant-acme-rg_vendite-00000001;1` → `rg_vendite`. Un context
/// accorciato da `context_name` finisce con `-` e 20 cifre esadecimali: conta
/// il pezzo prima, che comincia ancora con il tipo.
fn local_app_context(name: &str) -> Option<&str> {
    let rest = local_leg(name)
        .and_then(|(base, _)| base.split_once('@'))
        .and_then(|(_, context)| context.rsplit_once('-'))
        .and_then(|(context, _)| context.strip_prefix("tenant-"))?;
    let (head, last) = rest.rsplit_once('-')?;
    let is_hash = last.len() == 20 && last.bytes().all(|byte| byte.is_ascii_hexdigit());
    if is_hash {
        head.rsplit_once('-').map(|(_, app)| app)
    } else {
        Some(last)
    }
}

/// Gamba interna di ring group, follow-me, uscita esterna, operatore di coda,
/// ritorno a chi ha parcheggiato, segretaria del filtro, gamba del server
/// delle chiamate in Stasis o dei comandi sulle chiamate: non è uno squillo.
fn is_app_leg(name: &str) -> bool {
    local_app_context(name).is_some_and(|app| {
        app.starts_with("rg_")
            || app.starts_with("fm_")
            || app.starts_with("sf_")
            || matches!(app, "ext_out" | "sys_agent" | "sys_svcring" | "sys_dleg")
    }) || is_c2c_ring_leg(name)
        || is_command_leg(name)
}

/// Una delle due gambe `Local/{uniqueid}@tenant-{slug}-sys_dleg` con cui il
/// server (`yggdrasil-calls`) chiama i destinatari di un `Dial()`.
fn is_server_leg(name: &str) -> bool {
    local_app_context(name) == Some("sys_dleg")
}

/// Id del canale di chi chiama di una gamba del server: l'exten della gamba
/// è il suo `uniqueid`.
fn server_leg_caller(name: &str) -> Option<&str> {
    local_leg(name)
        .filter(|_| is_server_leg(name))
        .and_then(|(base, _)| base.strip_prefix("Local/"))
        .and_then(|rest| rest.split_once('@'))
        .map(|(exten, _)| exten)
        .filter(|exten| !exten.is_empty())
}

/// Slug del tenant della gamba del server: `Local/…@tenant-{slug}-sys_dleg-…`
/// (anche con il context accorciato da `context_name`, se `-sys_dleg` è
/// rimasto intero).
fn server_leg_slug(name: &str) -> Option<&str> {
    let context = local_leg(name)
        .and_then(|(base, _)| base.split_once('@'))
        .and_then(|(_, context)| context.rsplit_once('-'))
        .and_then(|(context, _)| context.strip_prefix("tenant-"))?;
    let context = match context.rsplit_once('-') {
        Some((head, last))
            if last.len() == 20 && last.bytes().all(|byte| byte.is_ascii_hexdigit()) =>
        {
            head
        }
        _ => context,
    };
    context
        .strip_suffix("-sys_dleg")
        .filter(|slug| !slug.is_empty())
}

/// Interno composto da `YGG_SC_ORIGIN` (`<context>,<exten>`) per la gamba
/// del server `leg`: l'exten, di sole cifre, di un context dello stesso
/// tenant della gamba, come [`dialed_extension`]. Il context è
/// `tenant-{slug}` o `tenant-{slug}-{tipo}…`, con il tipo che contiene `_`
/// (gli slug non ne hanno): `tenant-acme-due` non è un context di `acme`.
fn origin_extension(value: &str, leg: &str) -> Option<String> {
    let (context, exten) = value.rsplit_once(',')?;
    let slug = server_leg_slug(leg)?;
    let same_tenant = context
        .strip_prefix("tenant-")
        .and_then(|rest| rest.strip_prefix(slug))
        .is_some_and(|rest| {
            rest.is_empty()
                || rest
                    .strip_prefix('-')
                    .and_then(|kind| kind.split('-').next())
                    .is_some_and(|kind| kind.contains('_'))
        });
    (same_tenant && !exten.is_empty() && exten.chars().all(|c| c.is_ascii_digit()))
        .then(|| exten.to_string())
}

/// Exten di un canale `Local`: `Local/{exten}@…;n` → `exten`.
fn local_exten(name: &str) -> Option<&str> {
    local_leg(name)
        .and_then(|(base, _)| base.strip_prefix("Local/"))
        .and_then(|rest| rest.split_once('@'))
        .map(|(exten, _)| exten)
        .filter(|exten| !exten.is_empty())
}

/// Una delle due gambe d'anello del click-to-call
/// `Local/{A}@tenant-{slug}-sys_c2cring-…;n`.
fn is_c2c_ring_leg(name: &str) -> bool {
    local_app_context(name) == Some(C2C_RING_APP)
}

/// Interno `A` della gamba d'anello del click-to-call (l'exten, di sole
/// cifre).
fn c2c_extension(name: &str) -> Option<&str> {
    local_exten(name)
        .filter(|_| is_c2c_ring_leg(name))
        .filter(|exten| exten.chars().all(|c| c.is_ascii_digit()))
}

/// Una delle due gambe dei comandi del server verso `sys_cmd_{n}`,
/// `sys_cmdtr_{n}` o `sys_cmdas_{n}` (consultazione, gamba verso `D` del
/// click-to-call).
fn is_command_leg(name: &str) -> bool {
    local_app_context(name).is_some_and(|app| {
        COMMAND_APPS
            .iter()
            .any(|prefix| app.strip_prefix(prefix).is_some_and(|n| !n.is_empty()))
    })
}

/// Gamba del context delle uscite esterne.
fn is_external_leg(name: &str) -> bool {
    local_app_context(name) == Some("ext_out")
}

/// Interno proprietario della gamba del canale `Local` verso il cellulare
/// (`Local/{numero}@tenant-{slug}-mob_{interno}-{seq};{n}`).
fn mobile_owner(name: &str) -> Option<String> {
    local_leg(name)
        .and_then(|(base, _)| base.split_once('@'))
        .and_then(|(_, context)| context.rsplit_once('-'))
        .and_then(|(context, _)| context.strip_prefix("tenant-"))
        .and_then(|rest| rest.rsplit_once("-mob_"))
        .filter(|(slug, extension)| !slug.is_empty() && !extension.is_empty())
        .map(|(_, extension)| extension.to_string())
}

/// Una delle due gambe del canale `Local` verso il cellulare.
fn is_mobile_leg(name: &str) -> bool {
    mobile_owner(name).is_some()
}

/// La gamba `;2` del cellulare: quella che esegue il dialplan.
fn is_mobile_second_leg(name: &str) -> bool {
    is_mobile_leg(name) && local_leg(name).is_some_and(|(_, leg)| leg == "2")
}

/// Interno chiamato con un `Dial` del dialplan di un tenant (non da una
/// coda né da una rotta in entrata): l'exten, di sole cifre, del chiamante.
fn dialed_extension(caller: Option<&AriChannel>) -> Option<String> {
    caller
        .and_then(|c| c.dialplan.as_ref())
        .filter(|d| {
            d.app_name == "Dial"
                && d.context.starts_with("tenant-")
                && !d.exten.is_empty()
                && d.exten.chars().all(|c| c.is_ascii_digit())
        })
        .map(|d| d.exten.clone())
}

/// Context `tenant-{slug}-sys_dial` della subroutine che sostituisce ogni
/// `Dial()` del tenant.
fn is_dial_subroutine(context: &str) -> bool {
    context
        .strip_prefix("tenant-")
        .and_then(|rest| rest.strip_suffix("-sys_dial"))
        .is_some_and(|slug| !slug.is_empty())
}

/// `LOCAL(ARG4)` e `LOCAL(ARG5)` di un `Gosub`: 4 o 5.
fn gosub_origin_arg(variable: &str) -> Option<u8> {
    match variable {
        "LOCAL(ARG4)" => Some(4),
        "LOCAL(ARG5)" => Some(5),
        _ => None,
    }
}

/// Context `tenant-{slug}-out_{priorità}` di una rotta in uscita.
fn is_outbound_route_context(context: &str) -> bool {
    context.strip_prefix("tenant-").is_some_and(|rest| {
        rest.rsplit_once("-out_").is_some_and(|(slug, priority)| {
            !slug.is_empty() && !priority.is_empty() && priority.chars().all(|c| c.is_ascii_digit())
        })
    })
}

/// Solo cifre e `+`, come `${FILTER(0-9+,…)}` del dialplan.
fn filter_did(exten: &str) -> String {
    exten
        .chars()
        .filter(|c| c.is_ascii_digit() || *c == '+')
        .collect()
}

fn non_empty(value: String) -> Option<String> {
    (!value.is_empty()).then_some(value)
}

/// Ordine stabile per i gruppi di chiamate concluse insieme.
fn sort_calls(calls: &mut [CompletedCall]) {
    calls.sort_by(|a, b| (a.started_ms, &a.linkedid).cmp(&(b.started_ms, &b.linkedid)));
}

#[cfg(test)]
mod app_leg_tests {
    use super::{is_app_leg, is_external_leg, local_app_context};

    /// Context accorciato da `context_name`: prefisso, `-`, 20 cifre di SHA-1.
    const HASH: &str = "0123456789abcdef0123";

    #[test]
    fn a_shortened_context_is_still_an_app_leg() {
        for app in ["rg_vendite_con_un_nome_molto_lungo", "fm_1000000000000000"] {
            let leg = format!("Local/m1@tenant-acme2-{app}-{HASH}-00000001;1");
            assert_eq!(local_app_context(&leg), Some(app));
            assert!(is_app_leg(&leg), "{leg}");
            assert!(!is_external_leg(&leg), "{leg}");
        }
    }

    #[test]
    fn a_full_context_and_a_slug_with_hyphens_keep_working() {
        let leg = "Local/m1@tenant-acme-due-rg_vendite-00000001;1";
        assert_eq!(local_app_context(leg), Some("rg_vendite"));
        assert!(is_app_leg(leg));
        assert!(is_external_leg("Local/1@tenant-acme-ext_out-00000001;2"));
        assert!(!is_app_leg("Local/1@tenant-acme-mob_100-00000001;2"));
        // Il ritorno a chi ha parcheggiato squilla con un `Local`.
        assert!(is_app_leg("Local/101@tenant-acme-sys_svcring-00000001;1"));
    }

    /// Le segretarie del filtro squillano con un `Local` verso il context
    /// del filtro (`m{n}`): visto come squillo «1» su Asterisk reale (16j).
    #[test]
    fn a_secretary_leg_is_an_app_leg() {
        assert!(is_app_leg("Local/m1@tenant-acme-sf_126-00000003;1"));
        assert!(is_app_leg("Local/m2@tenant-acme-sf_126-00000004;2"));
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use serde_json::{Value, json};
    use yggdrasil_ari::{AriCallEvent, AriChannel, CallEvent, parse_call_event};
    use yggdrasil_telephony::cdr::record::{Direction, OutcomeKind};

    use super::*;

    const INTERNAL: &str = include_str!("../../tests/fixtures/cdr/internal_answered.jsonl");
    const INBOUND_QUEUE: &str = include_str!(
        "../../tests/fixtures/cdr/inbound_queue_first_member_no_answer_second_answers.jsonl"
    );
    const OUTBOUND_BUSY: &str = include_str!("../../tests/fixtures/cdr/outbound_busy.jsonl");
    const LOST_HANGUP: &str =
        include_str!("../../tests/fixtures/cdr/lost_in_queue_caller_hangup.jsonl");
    const LOST_TIMEOUT: &str = include_str!("../../tests/fixtures/cdr/lost_in_queue_timeout.jsonl");
    const BLIND: &str = include_str!("../../tests/fixtures/cdr/blind_transfer.jsonl");
    const ATTENDED: &str = include_str!("../../tests/fixtures/cdr/attended_transfer.jsonl");
    const INTERLEAVED: &str = include_str!("../../tests/fixtures/cdr/interleaved_calls.jsonl");
    const NO_ANSWER: &str = include_str!("../../tests/fixtures/cdr/internal_no_answer.jsonl");
    const NO_ROUTE: &str = include_str!("../../tests/fixtures/cdr/inbound_no_route.jsonl");
    // Eventi registrati da Asterisk 22.11 nel test di installazione (sezione
    // 16f), filtrati ai tipi che il collettore legge; numeri solo interni.
    const REAL_BLIND: &str =
        include_str!("../../tests/fixtures/cdr/blind_transfer_asterisk22.jsonl");
    const REAL_CANCEL: &str =
        include_str!("../../tests/fixtures/cdr/caller_cancel_asterisk22.jsonl");
    const REAL_LOST: &str =
        include_str!("../../tests/fixtures/cdr/lost_in_queue_cancel_asterisk22.jsonl");
    // Postazioni condivise e cellulare (Fase 2): eventi sintetici con i
    // marcatori del dialplan generato (`config_gen.rs`) e i nomi dei canali
    // `Local` di Asterisk 22.
    const DESK: &str = include_str!("../../tests/fixtures/cdr/hotdesk_occupied_call.jsonl");
    const DESK_OUT: &str = include_str!("../../tests/fixtures/cdr/hotdesk_outbound_call.jsonl");
    const MOBILE: &str = include_str!("../../tests/fixtures/cdr/mobile_answers.jsonl");
    const MOBILE_INBOUND: &str =
        include_str!("../../tests/fixtures/cdr/mobile_answers_inbound.jsonl");
    const MOBILE_MISSED: &str =
        include_str!("../../tests/fixtures/cdr/mobile_no_answer_phone_answers.jsonl");
    // Registrati da Asterisk 22.11 con il dialplan generato (prova del Task 4,
    // `shots/task4-real`): due istanze nello stesso container, una fa da
    // PBX, l'altra da telefoni, cellulari e provider. Numeri finti.
    const REAL_MOBILE_ANSWERS: &str =
        include_str!("../../tests/fixtures/cdr/mobile_answers_asterisk22.jsonl");
    const REAL_TWO_PHONES_ANSWER: &str =
        include_str!("../../tests/fixtures/cdr/two_phones_second_answers_asterisk22.jsonl");
    const REAL_TWO_PHONES_NOBODY: &str =
        include_str!("../../tests/fixtures/cdr/two_phones_nobody_answers_asterisk22.jsonl");
    const REAL_MOBILE_PHONE: &str =
        include_str!("../../tests/fixtures/cdr/mobile_phone_answers_asterisk22.jsonl");
    const REAL_MOBILE_BUSY: &str =
        include_str!("../../tests/fixtures/cdr/mobile_busy_nobody_answers_asterisk22.jsonl");
    const REAL_MOBILE_UNREACHABLE: &str =
        include_str!("../../tests/fixtures/cdr/mobile_unreachable_phone_answers_asterisk22.jsonl");
    const REAL_MOBILE_NOBODY: &str =
        include_str!("../../tests/fixtures/cdr/mobile_nobody_answers_asterisk22.jsonl");
    const REAL_MOBILE_DELAY: &str =
        include_str!("../../tests/fixtures/cdr/mobile_caller_gives_up_in_delay_asterisk22.jsonl");
    const REAL_MOBILE_TOGETHER: &str =
        include_str!("../../tests/fixtures/cdr/mobile_together_asterisk22.jsonl");
    const REAL_MOBILE_INBOUND: &str =
        include_str!("../../tests/fixtures/cdr/mobile_inbound_answers_asterisk22.jsonl");
    const REAL_DESK_TRANSFER_OLD: &str =
        include_str!("../../tests/fixtures/cdr/desk_blind_transfer_old_dialplan_asterisk22.jsonl");
    const REAL_DESK_TRANSFER: &str =
        include_str!("../../tests/fixtures/cdr/desk_blind_transfer_asterisk22.jsonl");
    const REAL_DESK_TRANSFER_EXTERNAL: &str =
        include_str!("../../tests/fixtures/cdr/desk_blind_transfer_external_asterisk22.jsonl");
    const REAL_DESK_CALL: &str =
        include_str!("../../tests/fixtures/cdr/desk_occupied_call_asterisk22.jsonl");
    // Fase 2, instradamento: registrazioni vere da Asterisk 22.11.
    const REAL_SCHEDULE_QUEUE: &str =
        include_str!("../../tests/fixtures/cdr/schedule_matches_queue_asterisk22.jsonl");
    const REAL_SCHEDULE_OTHERWISE: &str =
        include_str!("../../tests/fixtures/cdr/schedule_otherwise_extension_asterisk22.jsonl");
    const REAL_FAILOVER: &str =
        include_str!("../../tests/fixtures/cdr/failover_answered_asterisk22.jsonl");
    const REAL_FAILOVER_BUSY: &str =
        include_str!("../../tests/fixtures/cdr/failover_busy_asterisk22.jsonl");
    const REAL_FAILOVER_CONGESTED: &str =
        include_str!("../../tests/fixtures/cdr/failover_all_congested_asterisk22.jsonl");
    const REAL_TRUNK_LIMIT: &str =
        include_str!("../../tests/fixtures/cdr/trunk_limit_asterisk22.jsonl");

    // Fase 2, applicazioni di chiamata: registrazioni vere da Asterisk 22.11.
    const REAL_IVR_QUEUE: &str =
        include_str!("../../tests/fixtures/cdr/ivr_choice_queue_asterisk22.jsonl");
    const REAL_RING_GROUP: &str =
        include_str!("../../tests/fixtures/cdr/ring_group_second_member_asterisk22.jsonl");
    const REAL_QUEUE_WAIT: &str =
        include_str!("../../tests/fixtures/cdr/queue_wait_answered_asterisk22.jsonl");
    const REAL_QUEUE_TIMEOUT: &str =
        include_str!("../../tests/fixtures/cdr/queue_timeout_asterisk22.jsonl");
    const REAL_FOLLOW_ME: &str =
        include_str!("../../tests/fixtures/cdr/follow_me_external_asterisk22.jsonl");
    const REAL_FOLLOW_ME_REFUSED: &str =
        include_str!("../../tests/fixtures/cdr/follow_me_confirm_refused_asterisk22.jsonl");
    const REAL_RING_GROUP_REFUSED: &str =
        include_str!("../../tests/fixtures/cdr/ring_group_confirm_refused_asterisk22.jsonl");

    /// 2026-11-09T10:00:00+0100 in millisecondi Unix.
    const TEN: i64 = 1_794_214_800_000;

    /// 2026-10-30T09:00:00+0100 in millisecondi Unix.
    const NINE: i64 = 1_793_347_200_000;

    type StepView<'a> = (
        i64,
        &'a str,
        &'a str,
        bool,
        Option<&'a str>,
        Option<i64>,
        Option<&'a str>,
    );

    fn lines(fixture: &str) -> Vec<&str> {
        fixture.lines().filter(|l| !l.trim().is_empty()).collect()
    }

    fn event(line: &str) -> CallEvent {
        parse_call_event(line).unwrap_or_else(|| panic!("riga non valida: {line}"))
    }

    fn feed(collector: &mut Collector, lines: &[&str]) -> Vec<CompletedCall> {
        lines
            .iter()
            .flat_map(|line| collector.apply(event(line)))
            .collect()
    }

    fn run(fixture: &str) -> Vec<CompletedCall> {
        let mut collector = Collector::new();
        let calls = feed(&mut collector, &lines(fixture));
        assert!(collector.shutdown().is_empty(), "chiamate rimaste aperte");
        calls
    }

    fn one(fixture: &str) -> CompletedCall {
        let mut calls = run(fixture);
        assert_eq!(calls.len(), 1, "{calls:#?}");
        calls.remove(0)
    }

    fn steps(call: &CompletedCall) -> Vec<StepView<'_>> {
        for step in &call.steps {
            assert!(
                step.kind == "transfer" || step.from.is_none(),
                "from solo nei trasferimenti: {step:?}"
            );
        }
        call.steps
            .iter()
            .map(|s| {
                (
                    s.at_ms - call.started_ms,
                    s.kind.as_str(),
                    s.subject.as_str(),
                    s.subject_external,
                    s.outcome.as_deref(),
                    s.duration_ms,
                    s.detail.as_deref(),
                )
            })
            .collect()
    }

    /// Indice della prima riga che contiene `needle`.
    fn index_of(lines: &[&str], needle: &str) -> usize {
        lines
            .iter()
            .position(|l| l.contains(needle))
            .unwrap_or_else(|| panic!("nessuna riga con {needle}"))
    }

    /// Ultimo stato noto di ogni canale negli eventi `lines`.
    fn live_channels(lines: &[&str]) -> Vec<AriChannel> {
        let mut channels: HashMap<String, AriChannel> = HashMap::new();
        let mut destroyed = Vec::new();
        for line in lines {
            let v: Value = serde_json::from_str(line).unwrap();
            for key in ["channel", "caller", "peer"] {
                if let Some(c) = v.get(key).filter(|c| c.is_object()) {
                    let c: AriChannel = serde_json::from_value(c.clone()).unwrap();
                    channels.insert(c.id.clone(), c);
                }
            }
            if let CallEvent::Event {
                event: AriCallEvent::ChannelDestroyed { channel, .. },
                ..
            } = event(line)
            {
                destroyed.push(channel.id);
            }
        }
        let mut live: Vec<AriChannel> = channels
            .into_values()
            .filter(|c| !destroyed.contains(&c.id))
            .collect();
        live.sort_by(|a, b| a.id.cmp(&b.id));
        live
    }

    /// Gli eventi di `fixture` con il telefono dell'interno `number`
    /// sostituito dal suo browser (`PJSIP/acme-{n}.web-…`, `Dial` verso
    /// `acme-{n}.web`).
    fn from_browser(fixture: &str, number: &str) -> String {
        fixture
            .replace(
                &format!("\"PJSIP/acme-{number}-"),
                &format!("\"PJSIP/acme-{number}.web-"),
            )
            .replace(
                &format!("\"dialstring\":\"acme-{number}\""),
                &format!("\"dialstring\":\"acme-{number}.web\""),
            )
    }

    /// Il browser è l'interno nel registro: una chiamata fatta, risposta o
    /// trasferita dal browser dà lo stesso record di quella del telefono
    /// (chiamante, chiamato, chi risponde, squilli e `from` dei
    /// trasferimenti, da cui `search_extensions`).
    #[test]
    fn cdr_browser_is_extension() {
        for (fixture, name) in [
            (INTERNAL, "interna"),
            (BLIND, "cieco"),
            (ATTENDED, "consultazione"),
        ] {
            let phone = one(fixture);
            for number in ["100", "101", "102"] {
                let browser = from_browser(fixture, number);
                if browser == fixture {
                    continue;
                }
                let web = one(&browser);
                let what = format!("{name}, browser di {number}");
                assert!(
                    web.channels.iter().any(|c| c.endpoint.ends_with(".web")),
                    "{what}"
                );
                assert_eq!(web.direction, phone.direction, "{what}");
                assert_eq!(web.caller_number, phone.caller_number, "{what}");
                assert_eq!(web.callee_number, phone.callee_number, "{what}");
                assert_eq!(web.answered_by, phone.answered_by, "{what}");
                assert_eq!(web.outcome, phone.outcome, "{what}");
                assert_eq!(steps(&web), steps(&phone), "{what}");
                let from = |call: &CompletedCall| -> Vec<Option<String>> {
                    call.steps.iter().map(|s| s.from.clone()).collect()
                };
                assert_eq!(from(&web), from(&phone), "{what}");
            }
        }
        // Squillo del browser: un passo `ring` dell'interno.
        let call = one(&from_browser(INTERNAL, "101"));
        assert_eq!(call.answered_by.as_deref(), Some("101"));
        assert!(
            call.steps
                .iter()
                .any(|s| s.kind == "ring" && s.subject == "101" && !s.subject_external)
        );
    }

    #[test]
    fn internal_answered() {
        let call = one(INTERNAL);
        assert_eq!(call.linkedid, "1793347200.1");
        assert_eq!(call.started_ms, NINE + 600_000);
        assert_eq!(call.answered_ms, Some(NINE + 605_030));
        assert_eq!(call.ended_ms, NINE + 665_070);
        assert_eq!(call.direction, Direction::Internal);
        assert_eq!(call.caller_number, "100");
        assert_eq!(call.caller_name, "Mario");
        assert_eq!(call.callee_number, "101");
        assert_eq!(call.outcome, OutcomeKind::Answered);
        assert_eq!(call.answered_by.as_deref(), Some("101"));
        assert!(!call.incomplete);
        assert_eq!(call.channels.len(), 2);
        assert_eq!(call.channels[0].name, "PJSIP/acme-100-00000001");
        assert_eq!(call.channels[0].endpoint, "acme-100");
        assert_eq!(call.channels[0].context, "tenant-acme");
        assert_eq!(call.channels[1].endpoint, "acme-101");
        assert_eq!(
            steps(&call),
            [
                (30, "ring", "101", false, Some("risposto"), Some(5000), None),
                (
                    65_030,
                    "hangup",
                    "chiamato",
                    false,
                    None,
                    None,
                    Some("16 Normal Clearing")
                ),
            ]
        );
    }

    /// I passaggi nell'ordine della bozza della spec.
    #[test]
    fn inbound_queue_first_member_no_answer_second_answers() {
        let call = one(INBOUND_QUEUE);
        assert_eq!(call.linkedid, "1793348042.10");
        assert_eq!(call.started_ms, 1_793_348_042_000);
        assert_eq!(call.direction, Direction::Inbound);
        assert_eq!(call.caller_number, "+393331234567");
        assert_eq!(call.caller_name, "Rossi");
        assert_eq!(call.callee_number, "0612345678");
        assert_eq!(call.callee_name, "Centralino");
        assert_eq!(call.outcome, OutcomeKind::Answered);
        assert_eq!(call.answered_by.as_deref(), Some("202"));
        assert_eq!(call.answered_ms, Some(call.started_ms + 51_110));
        assert_eq!(call.ended_ms, call.started_ms + 272_040);
        assert!(!call.incomplete);
        assert_eq!(call.channels[0].context, "from-trunk-acme-Telecom");
        assert_eq!(
            steps(&call),
            [
                (
                    0,
                    "inbound_trunk",
                    "Telecom",
                    false,
                    None,
                    None,
                    Some("0612345678")
                ),
                (10, "inbound_route", "Centralino", false, None, None, None),
                (9_000, "queue_enter", "600", false, None, None, None),
                (
                    9_060,
                    "ring",
                    "201",
                    false,
                    Some("nessuna risposta"),
                    Some(20_000),
                    None
                ),
                (
                    29_110,
                    "ring",
                    "202",
                    false,
                    Some("risposto"),
                    Some(22_000),
                    None
                ),
                (
                    51_110,
                    "queue_leave",
                    "600",
                    false,
                    Some("risposta"),
                    Some(42_110),
                    None
                ),
                (
                    272_000,
                    "hangup",
                    "chiamante",
                    false,
                    None,
                    None,
                    Some("16 Normal Clearing")
                ),
            ]
        );
    }

    #[test]
    fn outbound_busy() {
        let call = one(OUTBOUND_BUSY);
        assert_eq!(call.direction, Direction::Outbound);
        assert_eq!(call.caller_number, "201");
        assert_eq!(call.caller_name, "Mario");
        assert_eq!(call.callee_number, "00442071234912");
        assert_eq!(call.outcome, OutcomeKind::Busy);
        assert_eq!(call.answered_ms, None);
        assert_eq!(call.answered_by, None);
        assert_eq!(
            steps(&call),
            [
                (
                    10,
                    "outbound_route",
                    "Internazionali",
                    false,
                    None,
                    None,
                    None
                ),
                (10, "outbound_trunk", "Telecom", false, None, None, None),
                (
                    40,
                    "ring",
                    "00442071234912",
                    true,
                    Some("occupato"),
                    Some(2_010),
                    None
                ),
                (
                    2_040,
                    "hangup",
                    "chiamato",
                    false,
                    None,
                    None,
                    Some("17 User busy")
                ),
            ]
        );
    }

    #[test]
    fn lost_in_queue() {
        // Il chiamante chiude mentre è in coda.
        let call = one(LOST_HANGUP);
        assert_eq!(call.direction, Direction::Inbound);
        assert_eq!(call.callee_number, "0612345679");
        assert_eq!(call.outcome, OutcomeKind::LostInQueue);
        assert_eq!(call.answered_ms, None);
        assert_eq!(
            steps(&call),
            [
                (
                    0,
                    "inbound_trunk",
                    "Telecom",
                    false,
                    None,
                    None,
                    Some("0612345679")
                ),
                (10, "inbound_route", "Assistenza", false, None, None, None),
                (20, "queue_enter", "600", false, None, None, None),
                (
                    60,
                    "ring",
                    "201",
                    false,
                    Some("nessuna risposta"),
                    Some(29_970),
                    None
                ),
                (
                    30_020,
                    "queue_leave",
                    "600",
                    false,
                    Some("persa"),
                    Some(30_000),
                    None
                ),
                (
                    30_020,
                    "hangup",
                    "chiamante",
                    false,
                    None,
                    None,
                    Some("16 Normal Clearing")
                ),
            ]
        );

        // La coda scade (`QUEUESTATUS`) e il dialplan chiude.
        let call = one(LOST_TIMEOUT);
        assert_eq!(call.outcome, OutcomeKind::LostInQueue);
        let view = steps(&call);
        assert_eq!(
            view[3],
            (
                60,
                "ring",
                "201",
                false,
                Some("nessuna risposta"),
                Some(15_000),
                None
            )
        );
        assert_eq!(
            view[4],
            (
                60_020,
                "queue_leave",
                "600",
                false,
                Some("persa"),
                Some(60_000),
                None
            )
        );
        assert_eq!(view[5].1, "hangup");
        assert_eq!(view.len(), 6);
    }

    #[test]
    fn blind_transfer_is_one_record() {
        let call = one(BLIND);
        assert_eq!(call.linkedid, "1793348800.70");
        assert_eq!(call.direction, Direction::Internal);
        assert_eq!(call.callee_number, "101");
        assert_eq!(call.outcome, OutcomeKind::Answered);
        assert_eq!(call.answered_by.as_deref(), Some("101"));
        assert_eq!(call.channels.len(), 3);
        assert_eq!(call.ended_ms, call.started_ms + 83_100);
        assert_eq!(
            steps(&call),
            [
                (
                    30,
                    "ring",
                    "101",
                    false,
                    Some("risposto"),
                    Some(4_000),
                    None
                ),
                (
                    20_000,
                    "transfer",
                    "102",
                    false,
                    Some("Success"),
                    None,
                    Some("cieco")
                ),
                (
                    20_060,
                    "ring",
                    "102",
                    false,
                    Some("risposto"),
                    Some(3_000),
                    None
                ),
                (
                    83_060,
                    "hangup",
                    "chiamato",
                    false,
                    None,
                    None,
                    Some("16 Normal Clearing")
                ),
            ]
        );
    }

    #[test]
    fn blind_transfer_records_the_transferer() {
        let call = one(BLIND);
        let transfer = call.steps.iter().find(|s| s.kind == "transfer").unwrap();
        assert_eq!(transfer.from.as_deref(), Some("101"));
    }

    /// Il trasferimento verso un numero esterno passa da una rotta in
    /// uscita, ma la direzione resta quella di prima del trasferimento.
    #[test]
    fn blind_transfer_to_external_number_is_external() {
        let fixture = BLIND.replace("\"exten\":\"102\"", "\"exten\":\"0612345000\"");
        let all = lines(&fixture);
        let split = index_of(&all, "BridgeBlindTransfer") + 1;
        let transferee = live_channels(&all[..split])
            .into_iter()
            .find(|c| c.id == "1793348800.70")
            .unwrap();
        let mut collector = Collector::new();
        assert!(feed(&mut collector, &all[..split]).is_empty());
        let marker = CallEvent::Event {
            at_ms: NINE + 30 * 60_000 + 20_040,
            event: AriCallEvent::ChannelUserevent {
                channel: transferee,
                eventname: "YggStep".to_string(),
                userevent: [
                    ("kind", "outbound_route"),
                    ("route", "nazionali"),
                    ("trunk", "Telecom"),
                ]
                .into_iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
            },
        };
        assert!(collector.apply(marker).is_empty());
        let mut calls = feed(&mut collector, &all[split..]);
        assert_eq!(calls.len(), 1);
        let call = calls.remove(0);
        let transfer = call.steps.iter().find(|s| s.kind == "transfer").unwrap();
        assert_eq!(transfer.subject, "0612345000");
        assert!(transfer.subject_external);
        assert!(call.steps.iter().any(|s| s.kind == "outbound_route"));
        assert_eq!(call.direction, Direction::Internal);
    }

    /// Il `Dial` finale arriva dopo la distruzione del peer (Stasis non
    /// garantisce l'ordine fra canali): vince lo stato del `Dial`.
    #[test]
    fn late_final_dial_overrides_destroy_fallback() {
        let mut all = lines(OUTBOUND_BUSY);
        let dial = index_of(&all, "\"BUSY\"");
        let destroyed = index_of(&all, "ChannelDestroyed");
        assert_eq!(destroyed, dial + 1);
        all.swap(dial, destroyed);
        let mut collector = Collector::new();
        let mut calls = feed(&mut collector, &all);
        assert_eq!(calls.len(), 1);
        let call = calls.remove(0);
        assert_eq!(call.outcome, OutcomeKind::Busy);
        assert_eq!(steps(&call), steps(&one(OUTBOUND_BUSY)));
    }

    /// I canali di `ygg-astdb` (accesso ad AstDB via ARI) non sono chiamate:
    /// nessun record, nessuna chiamata aperta, né dagli eventi né
    /// dall'istantanea di una connessione.
    #[test]
    fn astdb_channels_never_become_calls() {
        let channel = |id: &str, leg: u8, state: &str| -> AriChannel {
            serde_json::from_value(serde_json::json!({
                "id": id,
                "name": format!("Local/answer@ygg-astdb-00000001;{leg}"),
                "state": state,
                "creationtime": "2026-11-08T10:00:00.000+0100",
                "channelvars": { "CHANNEL(linkedid)": "1800000000.1" },
            }))
            .unwrap()
        };
        let mut collector = Collector::new();
        assert!(
            collector
                .apply(CallEvent::Connected {
                    channels: vec![channel("1800000000.9", 1, "Up")],
                })
                .is_empty()
        );
        let events = vec![
            AriCallEvent::ChannelCreated(channel("1800000000.1", 1, "Down")),
            AriCallEvent::ChannelCreated(channel("1800000000.2", 2, "Down")),
            AriCallEvent::ChannelStateChange(channel("1800000000.2", 2, "Up")),
            AriCallEvent::ChannelUserevent {
                channel: channel("1800000000.1", 1, "Up"),
                eventname: "YggAstDb".to_string(),
                userevent: [("req", "r1"), ("status", "ok")]
                    .into_iter()
                    .map(|(k, v)| (k.to_string(), v.to_string()))
                    .collect(),
            },
            AriCallEvent::ChannelDestroyed {
                channel: channel("1800000000.1", 1, "Up"),
                cause: 16,
                cause_txt: "Normal Clearing".to_string(),
            },
            AriCallEvent::ChannelDestroyed {
                channel: channel("1800000000.2", 2, "Up"),
                cause: 16,
                cause_txt: "Normal Clearing".to_string(),
            },
        ];
        for (n, event) in events.into_iter().enumerate() {
            let at_ms = 1_800_000_000_000 + i64::try_from(n).unwrap();
            assert!(
                collector
                    .apply(CallEvent::Event { at_ms, event })
                    .is_empty()
            );
        }
        assert!(collector.calls.is_empty());
        assert!(collector.shutdown().is_empty());
    }

    /// Eventi tardivi di una chiamata già chiusa non aprono una chiamata
    /// fantasma; quelli di canali davvero sconosciuti sì (inizio a metà).
    #[test]
    fn late_events_of_closed_calls_are_ignored() {
        let all = lines(INTERNAL);
        let mut collector = Collector::new();
        assert_eq!(feed(&mut collector, &all).len(), 1);
        let state = all
            .iter()
            .find(|l| l.contains("ChannelStateChange"))
            .unwrap();
        assert!(feed(&mut collector, &[state]).is_empty());
        assert!(collector.shutdown().is_empty());

        let mut unknown = snapshot_channel();
        unknown.id = "1793347200.99".to_string();
        let calls = collector.apply(CallEvent::Event {
            at_ms: NINE,
            event: AriCallEvent::ChannelStateChange(unknown),
        });
        assert!(calls.is_empty());
        let calls = collector.shutdown();
        assert_eq!(calls.len(), 1);
        assert!(calls[0].incomplete);
        assert_eq!(calls[0].outcome, OutcomeKind::Interrupted);
    }

    #[test]
    fn caller_gives_up_is_no_answer() {
        // Forma vista su Asterisk 22.11: il CANCEL di un chiamante PJSIP
        // chiude con la causa 127 ("Interworking, unspecified"), non 16; il
        // `Dial` finale è `CANCEL`. Resta "Non risposta", non "Fallita".
        let call = one(NO_ANSWER);
        assert_eq!(call.direction, Direction::Internal);
        assert_eq!(call.outcome, OutcomeKind::NoAnswer);
        assert_eq!(call.answered_ms, None);
        assert_eq!(
            steps(&call),
            [
                (
                    30,
                    "ring",
                    "101",
                    false,
                    Some("nessuna risposta"),
                    Some(15_010),
                    None
                ),
                (
                    15_030,
                    "hangup",
                    "chiamante",
                    false,
                    None,
                    None,
                    Some("127 Interworking, unspecified")
                ),
            ]
        );
    }

    /// Solo tipo, oggetto, esito e dettaglio: gli istanti reali variano.
    fn kinds(call: &CompletedCall) -> Vec<(&str, &str, Option<&str>, Option<&str>)> {
        call.steps
            .iter()
            .map(|s| {
                (
                    s.kind.as_str(),
                    s.subject.as_str(),
                    s.outcome.as_deref(),
                    s.detail.as_deref(),
                )
            })
            .collect()
    }

    #[test]
    fn real_blind_transfer_by_refer_is_one_record() {
        // REFER di 101 verso 102: `BridgeBlindTransfer` sul canale di 101
        // (che Asterisk distrugge senza `ChannelHangupRequest`), poi il
        // canale di 100 esegue l'exten 102 e fa un `Dial` nuovo, sempre con
        // lo stesso `linkedid` in `channelvars`.
        let call = one(REAL_BLIND);
        assert_eq!(call.direction, Direction::Internal);
        assert_eq!(call.outcome, OutcomeKind::Answered);
        assert_eq!(call.answered_by.as_deref(), Some("101"));
        assert_eq!(call.caller_number, "100");
        assert_eq!(call.callee_number, "101");
        assert_eq!(call.channels.len(), 3);
        assert_eq!(
            kinds(&call),
            [
                ("ring", "101", Some("risposto"), None),
                ("transfer", "102", Some("Success"), Some("cieco")),
                ("ring", "102", Some("risposto"), None),
                ("hangup", "chiamante", None, Some("16 Normal Clearing")),
            ]
        );
        let transfer = call.steps.iter().find(|s| s.kind == "transfer").unwrap();
        assert_eq!(transfer.from.as_deref(), Some("101"));
        assert!(!transfer.subject_external);
    }

    #[test]
    fn real_caller_cancel_is_no_answer() {
        let call = one(REAL_CANCEL);
        assert_eq!(call.outcome, OutcomeKind::NoAnswer);
        assert_eq!(
            kinds(&call),
            [
                ("ring", "101", Some("nessuna risposta"), None),
                (
                    "hangup",
                    "chiamante",
                    None,
                    Some("127 Interworking, unspecified")
                ),
            ]
        );
    }

    #[test]
    fn real_caller_leaving_queue_is_lost_in_queue() {
        // app_queue pubblica i `Dial` del membro (dialstring
        // `PJSIP/acme-101`); con il chiamante che rinuncia non c'è
        // `QUEUESTATUS`: l'uscita dalla coda viene dal riaggancio.
        let call = one(REAL_LOST);
        assert_eq!(call.outcome, OutcomeKind::LostInQueue);
        assert_eq!(call.answered_by, None);
        assert_eq!(
            kinds(&call),
            [
                ("queue_enter", "200", None, None),
                ("ring", "101", Some("nessuna risposta"), None),
                ("queue_leave", "200", Some("persa"), None),
                (
                    "hangup",
                    "chiamante",
                    None,
                    Some("127 Interworking, unspecified")
                ),
            ]
        );
    }

    #[test]
    fn inbound_without_number_has_no_callee_number() {
        // Visto su Asterisk 22.11: un provider con registrazione chiama la
        // Request-URI senza numero, il canale entra nell'exten `s` e il
        // marcatore della rotta porta un DID vuoto. Il chiamato resta il
        // nome della rotta, senza il finto numero "s".
        let fixture = INBOUND_QUEUE
            .replace("\"exten\":\"0612345678\"", "\"exten\":\"s\"")
            .replace("\"did\":\"0612345678\"", "\"did\":\"\"");
        let call = one(&fixture);
        assert_eq!(call.direction, Direction::Inbound);
        assert_eq!(call.callee_number, "");
        assert_eq!(call.callee_name, "Centralino");
        let entry = call
            .steps
            .iter()
            .find(|s| s.kind == "inbound_trunk")
            .unwrap();
        assert_eq!(entry.detail, None);
    }

    #[test]
    fn did_without_route_is_failed() {
        let call = one(NO_ROUTE);
        assert_eq!(call.direction, Direction::Inbound);
        assert_eq!(call.outcome, OutcomeKind::Failed);
        assert_eq!(call.callee_number, "0699999999");
        assert_eq!(
            steps(&call),
            [
                (
                    0,
                    "inbound_trunk",
                    "Telecom",
                    false,
                    None,
                    None,
                    Some("0699999999")
                ),
                (
                    10,
                    "hangup",
                    "chiamante",
                    false,
                    None,
                    None,
                    Some("1 Unallocated (unassigned) number")
                ),
            ]
        );
    }

    #[test]
    fn attended_transfer_is_one_record() {
        let call = one(ATTENDED);
        let transfer = call.steps.iter().find(|s| s.kind == "transfer").unwrap();
        assert_eq!(transfer.from.as_deref(), Some("101"));
        assert_eq!(call.linkedid, "1793349400.80");
        assert_eq!(call.caller_number, "100");
        assert_eq!(call.callee_number, "101");
        assert_eq!(call.outcome, OutcomeKind::Answered);
        assert_eq!(call.answered_by.as_deref(), Some("101"));
        assert_eq!(call.channels.len(), 4);
        assert_eq!(call.ended_ms, call.started_ms + 95_040);
        assert!(!call.incomplete);
        assert_eq!(
            steps(&call),
            [
                (
                    30,
                    "ring",
                    "101",
                    false,
                    Some("risposto"),
                    Some(3_000),
                    None
                ),
                (
                    25_000,
                    "transfer",
                    "102",
                    false,
                    Some("Success"),
                    None,
                    Some("con consultazione")
                ),
                (
                    95_000,
                    "hangup",
                    "chiamante",
                    false,
                    None,
                    None,
                    Some("16 Normal Clearing")
                ),
            ]
        );
    }

    /// Dopo ogni ingresso in un bridge: attesa, ripresa e stato
    /// dell'endpoint del canale, allo stesso istante.
    fn with_hold_events(fixture: &str) -> Vec<String> {
        let mut out = Vec::new();
        for line in lines(fixture) {
            out.push(line.to_string());
            if !line.contains("\"ChannelEnteredBridge\"") {
                continue;
            }
            let v: Value = serde_json::from_str(line).unwrap();
            let at = v["timestamp"].clone();
            let channel = v["channel"].clone();
            let resource = endpoint_of(channel["name"].as_str().unwrap());
            out.push(
                json!({"type": "ChannelHold", "timestamp": at, "channel": channel,
                    "musicclass": "default"})
                .to_string(),
            );
            out.push(
                json!({"type": "EndpointStateChange", "timestamp": at,
                    "endpoint": {"technology": "PJSIP", "resource": resource,
                        "state": "online", "channel_ids": []}})
                .to_string(),
            );
            out.push(
                json!({"type": "ChannelUnhold", "timestamp": at, "channel": channel}).to_string(),
            );
        }
        out
    }

    #[test]
    fn new_variants_change_nothing() {
        for fixture in [INTERNAL, ATTENDED, BLIND] {
            let with = with_hold_events(fixture);
            let with: Vec<&str> = with.iter().map(String::as_str).collect();
            assert!(with.len() > lines(fixture).len());
            let mut collector = Collector::new();
            let calls = feed(&mut collector, &with);
            assert!(collector.shutdown().is_empty(), "chiamate rimaste aperte");
            assert_eq!(calls, run(fixture));
        }
    }

    #[test]
    fn peek_is_non_destructive() {
        let all = lines(INTERNAL);
        let split = index_of(&all, "\"ChannelEnteredBridge\"") + 1;
        let mut collector = Collector::new();
        assert!(feed(&mut collector, &all[..split]).is_empty());
        assert_eq!(collector.peek("nessuna"), None);
        let snapshot = collector.peek("1793347200.1").expect("chiamata aperta");
        assert_eq!(collector.peek("1793347200.1"), Some(snapshot.clone()));
        assert_eq!(snapshot.linkedid, "1793347200.1");
        assert_eq!(snapshot.answered_ms, Some(NINE + 605_030));
        assert_eq!(snapshot.ended_ms, NINE + 605_050);
        assert_eq!(snapshot.answered_by.as_deref(), Some("101"));
        assert_eq!(snapshot.outcome, OutcomeKind::Answered);
        let ring = snapshot.steps.iter().find(|s| s.kind == "ring").unwrap();
        assert_eq!(ring.subject, "101");
        assert_eq!(ring.outcome.as_deref(), Some("risposto"));
        // Lo stesso flusso, dopo il `peek`, chiude la chiamata come senza.
        let mut calls = feed(&mut collector, &all[split..]);
        assert!(collector.shutdown().is_empty());
        assert_eq!(calls.len(), 1);
        assert_eq!(calls.remove(0), one(INTERNAL));
        assert_eq!(collector.peek("1793347200.1"), None);
    }

    #[test]
    fn call_of_channel_follows_merge() {
        let all = lines(ATTENDED);
        let transfer = index_of(&all, "\"BridgeAttendedTransfer\"");
        let mut collector = Collector::new();
        assert!(feed(&mut collector, &all[..transfer]).is_empty());
        assert_eq!(collector.call_of_channel("nessuno"), None);
        assert_eq!(
            collector.call_of_channel("1793349400.81"),
            Some("1793349400.80")
        );
        assert_eq!(
            collector.call_of_channel("1793349410.83"),
            Some("1793349410.82")
        );
        assert!(feed(&mut collector, &all[transfer..=transfer]).is_empty());
        assert_eq!(
            collector.call_of_channel("1793349410.83"),
            Some("1793349400.80")
        );
        assert!(collector.peek("1793349410.82").is_none());
        assert!(collector.peek("1793349400.80").is_some());
    }

    #[test]
    fn interleaved_calls_stay_separate() {
        let calls = run(INTERLEAVED);
        assert_eq!(calls.len(), 2, "{calls:#?}");
        // La chiamata occupata finisce per prima.
        assert_eq!(calls[0].linkedid, "1793347200.60");
        assert_eq!(calls[1].linkedid, "1793347200.50");
        let busy = one(OUTBOUND_BUSY);
        let internal = one(INTERNAL);
        assert_eq!(steps(&calls[0]), steps(&busy));
        assert_eq!(steps(&calls[1]), steps(&internal));
        assert_eq!(calls[0].outcome, OutcomeKind::Busy);
        assert_eq!(calls[1].outcome, OutcomeKind::Answered);
        assert_eq!(calls[0].channels.len(), 2);
        assert_eq!(calls[1].channels.len(), 2);
    }

    #[test]
    fn missing_linkedid_groups_dial_peer_with_caller() {
        let fixture = INTERNAL.replace(
            r#""channelvars":{"CHANNEL(linkedid)":"1793347200.1"}"#,
            r#""channelvars":{}"#,
        );
        assert!(!fixture.contains("CHANNEL(linkedid)"));
        let call = one(&fixture);
        assert_eq!(call.linkedid, "1793347200.1");
        assert_eq!(call.channels.len(), 2);
        assert_eq!(steps(&call), steps(&one(INTERNAL)));
    }

    #[test]
    fn disconnect_marks_open_calls_incomplete() {
        let all = lines(INTERNAL);
        let split = index_of(&all, "\"ANSWER\"") + 1;
        let mut collector = Collector::new();
        assert!(feed(&mut collector, &all[..split]).is_empty());
        assert!(collector.apply(CallEvent::Disconnected).is_empty());
        let channels = live_channels(&all[..split]);
        assert_eq!(channels.len(), 2);
        assert!(
            collector
                .apply(CallEvent::Connected { channels })
                .is_empty()
        );
        let mut calls = feed(&mut collector, &all[split..]);
        assert_eq!(calls.len(), 1);
        let call = calls.remove(0);
        assert!(call.incomplete);
        assert_eq!(call.outcome, OutcomeKind::Answered);
        assert_eq!(steps(&call), steps(&one(INTERNAL)));
    }

    #[test]
    fn reconnect_closes_vanished_calls_as_interrupted() {
        let all = lines(INTERNAL);
        let split = index_of(&all, "\"ANSWER\"") + 1;
        let mut collector = Collector::new();
        feed(&mut collector, &all[..split]);
        assert!(collector.apply(CallEvent::Disconnected).is_empty());
        let mut calls = collector.apply(CallEvent::Connected { channels: vec![] });
        assert_eq!(calls.len(), 1);
        let call = calls.remove(0);
        assert_eq!(call.linkedid, "1793347200.1");
        assert_eq!(call.outcome, OutcomeKind::Interrupted);
        assert!(call.incomplete);
        assert_eq!(call.answered_by.as_deref(), Some("101"));
        // Fine = ultimo evento visto (la risposta).
        assert_eq!(call.ended_ms, NINE + 605_030);
        assert!(call.steps.iter().all(|s| s.kind != "hangup"));
        assert!(collector.shutdown().is_empty());
    }

    fn snapshot_channel() -> AriChannel {
        serde_json::from_value(json!({
            "id": "1793347200.9",
            "name": "PJSIP/acme-100-00000009",
            "state": "Up",
            "caller": {"name": "Mario", "number": "100"},
            "connected": {"name": "", "number": "101"},
            "dialplan": {"context": "tenant-acme", "exten": "101", "priority": 1},
            "creationtime": "2026-10-30T09:00:00.000+0100",
            "channelvars": {"CHANNEL(linkedid)": "1793347200.9"}
        }))
        .unwrap()
    }

    #[test]
    fn unknown_channel_in_snapshot_opens_incomplete_call() {
        let mut collector = Collector::new();
        let channel = snapshot_channel();
        assert!(
            collector
                .apply(CallEvent::Connected {
                    channels: vec![channel.clone()]
                })
                .is_empty()
        );
        let mut calls = collector.apply(CallEvent::Event {
            at_ms: NINE + 30_000,
            event: AriCallEvent::ChannelDestroyed {
                channel,
                cause: 16,
                cause_txt: "Normal Clearing".to_string(),
            },
        });
        assert_eq!(calls.len(), 1);
        let call = calls.remove(0);
        assert_eq!(call.linkedid, "1793347200.9");
        assert!(call.incomplete);
        assert_eq!(call.started_ms, NINE);
        assert_eq!(call.ended_ms, NINE + 30_000);
        assert_eq!(call.caller_number, "100");
        assert_eq!(call.channels[0].name, "PJSIP/acme-100-00000009");
        assert!(collector.shutdown().is_empty());
    }

    /// Fix I1 (review finale): i canali sconosciuti dell'istantanea si
    /// aprono nell'ordine di creazione, non in quello di `GET /channels`:
    /// la gamba dal trunk resta il primo canale e la chiamata è in entrata.
    #[test]
    fn snapshot_channels_open_in_creation_order() {
        let trunk: AriChannel = serde_json::from_value(json!({
            "id": "1793347200.30",
            "name": "PJSIP/acme-Telecom-00000030",
            "state": "Up",
            "caller": {"name": "Rossi", "number": "+393331234567"},
            "connected": {"name": "Anna", "number": "201"},
            "dialplan": {"context": "from-trunk-acme-Telecom", "exten": "0612345678", "priority": 3},
            "creationtime": "2026-10-30T09:00:00.000+0100",
            "channelvars": {"CHANNEL(linkedid)": "1793347200.30"}
        }))
        .unwrap();
        let leg: AriChannel = serde_json::from_value(json!({
            "id": "1793347200.31",
            "name": "PJSIP/acme-201-00000031",
            "state": "Up",
            "caller": {"name": "Rossi", "number": "+393331234567"},
            "connected": {"name": "", "number": ""},
            "dialplan": {"context": "tenant-acme", "exten": "201", "priority": 1},
            "creationtime": "2026-10-30T09:00:00.050+0100",
            "channelvars": {"CHANNEL(linkedid)": "1793347200.30"}
        }))
        .unwrap();
        let mut collector = Collector::new();
        assert!(
            collector
                .apply(CallEvent::Connected {
                    channels: vec![leg.clone(), trunk.clone()]
                })
                .is_empty()
        );
        let mut calls = Vec::new();
        for channel in [leg, trunk] {
            calls.extend(collector.apply(CallEvent::Event {
                at_ms: NINE + 30_000,
                event: AriCallEvent::ChannelDestroyed {
                    channel,
                    cause: 16,
                    cause_txt: "Normal Clearing".to_string(),
                },
            }));
        }
        assert_eq!(calls.len(), 1);
        let call = &calls[0];
        assert!(call.incomplete);
        assert_eq!(call.direction, Direction::Inbound);
        assert_eq!(call.channels[0].name, "PJSIP/acme-Telecom-00000030");
        assert_eq!(call.callee_number, "0612345678");
    }

    /// Fix I1 (review finale): una chiamata vista solo dall'istantanea, con
    /// il primo canale in un context `tenant-{slug}-out_{n}`, è in uscita
    /// anche senza il marcatore della rotta.
    #[test]
    fn snapshot_channel_in_an_outbound_route_context_is_outbound() {
        let mut channel = snapshot_channel();
        if let Some(dialplan) = channel.dialplan.as_mut() {
            dialplan.context = "tenant-acme-out_10".to_string();
            dialplan.exten = "00442071234912".to_string();
        }
        let mut collector = Collector::new();
        collector.apply(CallEvent::Connected {
            channels: vec![channel],
        });
        let mut calls = collector.shutdown();
        assert_eq!(calls.len(), 1);
        let call = calls.remove(0);
        assert_eq!(call.direction, Direction::Outbound);
        assert_eq!(call.callee_number, "00442071234912");
    }

    /// Fix I2 (review finale): in uscita il chiamato è il numero mandato
    /// al trunk (dopo `strip` e `prepend` della rotta), non quello composto
    /// con il prefisso d'accesso.
    #[test]
    fn outbound_callee_is_the_number_sent_to_the_trunk() {
        // Rotta `_0X.` con strip=1 e prepend=39: composto 00612345678,
        // al trunk 390612345678.
        let fixture = OUTBOUND_BUSY
            .replace("00442071234912@acme-Telecom", "390612345678@acme-Telecom")
            .replace("00442071234912", "00612345678");
        let call = one(&fixture);
        assert_eq!(call.direction, Direction::Outbound);
        assert_eq!(call.callee_number, "390612345678");
        let ring = call.steps.iter().find(|s| s.kind == "ring").unwrap();
        assert_eq!(ring.subject, "390612345678");
    }

    #[test]
    fn shutdown_closes_open_calls() {
        let all = lines(INBOUND_QUEUE);
        let split = index_of(&all, "\"RINGING\"") + 1;
        let mut collector = Collector::new();
        assert!(feed(&mut collector, &all[..split]).is_empty());
        let mut calls = collector.shutdown();
        assert_eq!(calls.len(), 1);
        let call = calls.remove(0);
        assert_eq!(call.outcome, OutcomeKind::Interrupted);
        assert!(call.incomplete);
        assert_eq!(call.direction, Direction::Inbound);
        let kinds: Vec<&str> = call.steps.iter().map(|s| s.kind.as_str()).collect();
        assert_eq!(
            kinds,
            ["inbound_trunk", "inbound_route", "queue_enter", "ring"]
        );
        assert!(collector.shutdown().is_empty());
    }

    /// Chiamata da una postazione occupata: il chiamante è l'occupante, il
    /// percorso comincia con la postazione.
    #[test]
    fn occupied_desk_calls_as_the_occupant() {
        let call = one(DESK);
        assert_eq!(call.started_ms, TEN);
        assert_eq!(call.direction, Direction::Internal);
        assert_eq!(call.caller_number, "100");
        assert_eq!(call.caller_name, "");
        assert_eq!(call.callee_number, "101");
        assert_eq!(call.outcome, OutcomeKind::Answered);
        assert_eq!(call.answered_by.as_deref(), Some("101"));
        // Il canale resta quello della postazione.
        assert_eq!(call.channels[0].endpoint, "acme-200");
        assert_eq!(call.channels[0].caller_number, "200");
        assert_eq!(
            steps(&call),
            [
                (10, "hotdesk", "200", false, None, None, Some("100")),
                (30, "ring", "101", false, Some("risposto"), Some(5000), None),
                (
                    65_030,
                    "hangup",
                    "chiamato",
                    false,
                    None,
                    None,
                    Some("16 Normal Clearing")
                ),
            ]
        );
    }

    #[test]
    fn occupied_desk_outbound_call_is_the_occupant() {
        let call = one(DESK_OUT);
        assert_eq!(call.direction, Direction::Outbound);
        assert_eq!(call.caller_number, "100");
        assert_eq!(call.callee_number, "0612345678");
        let kinds: Vec<&str> = call.steps.iter().map(|s| s.kind.as_str()).collect();
        assert_eq!(
            kinds,
            [
                "hotdesk",
                "outbound_route",
                "outbound_trunk",
                "ring",
                "hangup"
            ]
        );
    }

    /// Un marcatore `hotdesk` che non viene dal primo canale (per esempio
    /// da una parte trasferita) non cambia il chiamante.
    #[test]
    fn hotdesk_marker_of_another_channel_keeps_the_caller() {
        let all = lines(DESK);
        let marker = index_of(&all, "\"kind\":\"hotdesk\"");
        let moved = all[marker].replace(
            r#""channel":{"id":"1793955600.1","name":"PJSIP/acme-200-00000001""#,
            r#""channel":{"id":"1793955600.2","name":"PJSIP/acme-101-00000002""#,
        );
        assert_ne!(moved, all[marker]);
        let mut events: Vec<&str> = all.clone();
        events.remove(marker);
        let peer_created = index_of(&events, "\"ChannelCreated\"") + 1;
        let peer_created = peer_created
            + events[peer_created..]
                .iter()
                .position(|l| l.contains("\"ChannelCreated\""))
                .unwrap();
        events.insert(peer_created + 1, &moved);
        let mut collector = Collector::new();
        let mut calls = feed(&mut collector, &events);
        assert_eq!(calls.len(), 1);
        let call = calls.remove(0);
        assert_eq!(call.caller_number, "200");
        assert!(!call.steps.iter().any(|s| s.kind == "hotdesk"));
    }

    /// Un marcatore `hotdesk` con una postazione diversa dall'endpoint del
    /// primo canale non vale: niente occupante né passaggio.
    #[test]
    fn hotdesk_marker_for_another_desk_is_ignored() {
        let fixture = DESK.replace("\"desk\":\"200\"", "\"desk\":\"201\"");
        assert_ne!(fixture, DESK);
        let call = one(&fixture);
        assert_eq!(call.caller_number, "200");
        assert!(!call.steps.iter().any(|s| s.kind == "hotdesk"));
    }

    /// Chiamata interna all'interno 100 con cellulare: risponde il
    /// cellulare. Un solo record, interno, con lo squillo del cellulare
    /// come passaggio `ring` della stessa chiamata e nessuna rotta in uscita.
    #[test]
    fn mobile_answers_inside_the_same_call() {
        let call = one(MOBILE);
        assert_eq!(call.direction, Direction::Internal);
        assert_eq!(call.caller_number, "101");
        assert_eq!(call.callee_number, "100");
        assert_eq!(call.outcome, OutcomeKind::Answered);
        assert_eq!(call.answered_ms, Some(TEN + 12_010));
        // Ha risposto il cellulare dell'interno 100.
        assert_eq!(call.answered_by.as_deref(), Some("100"));
        assert_eq!(call.channels.len(), 5);
        assert_eq!(
            steps(&call),
            [
                (
                    30,
                    "ring",
                    "100",
                    false,
                    Some("nessuna risposta"),
                    Some(11_990),
                    None
                ),
                (
                    5_040,
                    "ring",
                    "0331234567",
                    true,
                    Some("risposto"),
                    Some(6_970),
                    Some("cellulare")
                ),
                (
                    72_000,
                    "hangup",
                    "chiamato",
                    false,
                    None,
                    None,
                    Some("16 Normal Clearing")
                ),
            ]
        );
    }

    /// Da una rotta in entrata la chiamata resta in entrata.
    #[test]
    fn mobile_answers_an_inbound_call() {
        let call = one(MOBILE_INBOUND);
        assert_eq!(call.direction, Direction::Inbound);
        assert_eq!(call.caller_number, "+393471112222");
        assert_eq!(call.callee_number, "111");
        assert_eq!(call.callee_name, "Diretta");
        assert_eq!(call.outcome, OutcomeKind::Answered);
        let kinds: Vec<(&str, &str)> = call
            .steps
            .iter()
            .map(|s| (s.kind.as_str(), s.subject.as_str()))
            .collect();
        assert_eq!(
            kinds,
            [
                ("inbound_trunk", "prov"),
                ("inbound_route", "Diretta"),
                ("ring", "100"),
                ("ring", "0331234567"),
                ("hangup", "chiamato"),
            ]
        );
    }

    /// Il cellulare squilla, ma risponde il telefono dell'interno.
    #[test]
    fn phone_answers_while_the_mobile_rings() {
        let call = one(MOBILE_MISSED);
        assert_eq!(call.direction, Direction::Internal);
        assert_eq!(call.outcome, OutcomeKind::Answered);
        assert_eq!(call.answered_by.as_deref(), Some("100"));
        assert_eq!(call.answered_ms, Some(TEN + 8_000));
        assert_eq!(
            steps(&call),
            [
                (
                    30,
                    "ring",
                    "100",
                    false,
                    Some("risposto"),
                    Some(7_970),
                    None
                ),
                (
                    5_040,
                    "ring",
                    "0331234567",
                    true,
                    Some("nessuna risposta"),
                    Some(2_970),
                    Some("cellulare")
                ),
                (
                    60_000,
                    "hangup",
                    "chiamato",
                    false,
                    None,
                    None,
                    Some("16 Normal Clearing")
                ),
            ]
        );
    }

    /// Senza `linkedid` le due gambe del canale `Local` e il trunk del
    /// cellulare restano nella chiamata dell'interno: un solo record.
    #[test]
    fn mobile_without_linkedid_is_one_record() {
        let fixture = MOBILE.replace(
            r#""channelvars":{"CHANNEL(linkedid)":"1793955600.1"}"#,
            r#""channelvars":{}"#,
        );
        assert!(!fixture.contains("CHANNEL(linkedid)"));
        let call = one(&fixture);
        assert_eq!(call.linkedid, "1793955600.1");
        assert_eq!(call.channels.len(), 5);
        assert_eq!(steps(&call), steps(&one(MOBILE)));
    }

    /// La fixture senza `linkedid` in nessun canale.
    fn without_linkedid(fixture: &str) -> String {
        let marker = "\"channelvars\":{\"CHANNEL(linkedid)\":\"";
        let mut out = String::new();
        let mut rest = fixture;
        while let Some(start) = rest.find(marker) {
            out.push_str(&rest[..start]);
            out.push_str("\"channelvars\":{}");
            let after = &rest[start + marker.len()..];
            let end = after.find("\"}").unwrap();
            rest = &after[end + 2..];
        }
        out.push_str(rest);
        assert!(!out.contains("CHANNEL(linkedid)"));
        out
    }

    /// Passaggi senza i tempi: tipo, soggetto, esterno, esito, dettaglio.
    type PathStep<'a> = (&'a str, &'a str, bool, Option<&'a str>, Option<&'a str>);

    fn path(call: &CompletedCall) -> Vec<PathStep<'_>> {
        call.steps
            .iter()
            .map(|s| {
                (
                    s.kind.as_str(),
                    s.subject.as_str(),
                    s.subject_external,
                    s.outcome.as_deref(),
                    s.detail.as_deref(),
                )
            })
            .collect()
    }

    const NO: Option<&str> = None;

    /// Revisione C1 (sequenza vera, dialplan prima della correzione): la
    /// postazione occupata risponde a una chiamata dal trunk e trasferisce
    /// alla cieca; il trunk passa dal context della postazione e incontra
    /// il marcatore `hotdesk`. Il chiamante resta il numero esterno.
    #[test]
    fn real_desk_blind_transfer_keeps_the_external_caller() {
        let all = lines(REAL_DESK_TRANSFER_OLD);
        let marker = index_of(&all, "\"kind\":\"hotdesk\"");
        assert!(
            all[marker].contains("PJSIP/acme-prov-"),
            "marcatore sul trunk"
        );
        for fixture in [REAL_DESK_TRANSFER_OLD, REAL_DESK_TRANSFER] {
            let call = one(fixture);
            assert_eq!(call.direction, Direction::Inbound);
            assert_eq!(call.caller_number, "+393471112222");
            assert_eq!(call.callee_number, "111");
            assert_eq!(call.outcome, OutcomeKind::Answered);
            // Ha risposto la postazione occupata da 100.
            assert_eq!(call.answered_by.as_deref(), Some("100"));
            assert_eq!(
                call.steps
                    .iter()
                    .map(|s| s.kind.as_str())
                    .collect::<Vec<_>>(),
                [
                    "inbound_trunk",
                    "inbound_route",
                    "ring",
                    "ring",
                    "transfer",
                    "ring",
                    "hangup"
                ],
                "{:?}",
                path(&call)
            );
        }
    }

    #[test]
    fn real_occupied_desk_calls_as_the_occupant() {
        let call = one(REAL_DESK_CALL);
        assert_eq!(call.direction, Direction::Internal);
        assert_eq!(call.caller_number, "100");
        assert_eq!(call.callee_number, "101");
        assert_eq!(call.answered_by.as_deref(), Some("101"));
        assert_eq!(
            path(&call),
            [
                ("hotdesk", "200", false, NO, Some("100")),
                ("ring", "101", false, Some("risposto"), NO),
                ("hangup", "chiamato", false, NO, Some("16 Normal Clearing")),
            ]
        );
    }

    /// Risponde il cellulare; dopo la risposta Asterisk ottimizza il canale
    /// `Local` (le due gambe spariscono subito): chi chiude è il cellulare.
    #[test]
    fn real_mobile_answers_after_local_optimization() {
        let call = one(REAL_MOBILE_ANSWERS);
        assert_eq!(call.direction, Direction::Internal);
        assert_eq!(call.caller_number, "101");
        assert_eq!(call.callee_number, "100");
        assert_eq!(call.outcome, OutcomeKind::Answered);
        assert_eq!(call.answered_by.as_deref(), Some("100"));
        assert_eq!(
            path(&call),
            [
                ("ring", "100", false, Some("nessuna risposta"), NO),
                (
                    "ring",
                    "0331234567",
                    true,
                    Some("risposto"),
                    Some("cellulare")
                ),
                ("hangup", "chiamato", false, NO, Some("16 Normal Clearing")),
            ]
        );
        let mobile = &call.steps[1];
        assert_eq!(mobile.at_ms - call.started_ms, 5_014);
        assert_eq!(mobile.duration_ms, Some(3_009));
    }

    #[test]
    fn real_phone_answers_while_the_mobile_rings() {
        for fixture in [
            REAL_MOBILE_PHONE.to_string(),
            without_linkedid(REAL_MOBILE_PHONE),
        ] {
            let call = one(&fixture);
            assert_eq!(call.direction, Direction::Internal);
            assert_eq!(call.outcome, OutcomeKind::Answered);
            assert_eq!(call.answered_by.as_deref(), Some("100"));
            assert_eq!(call.channels.len(), 5);
            assert_eq!(
                path(&call),
                [
                    ("ring", "100", false, Some("risposto"), NO),
                    (
                        "ring",
                        "0331234567",
                        true,
                        Some("nessuna risposta"),
                        Some("cellulare")
                    ),
                    ("hangup", "chiamato", false, NO, Some("16 Normal Clearing")),
                ]
            );
        }
    }

    /// Revisione I1: il cellulare occupato mentre il telefono squilla non
    /// fa "occupato" la chiamata né chiude al posto del chiamante.
    #[test]
    fn real_busy_mobile_while_the_phone_rings() {
        let call = one(REAL_MOBILE_BUSY);
        assert_eq!(call.outcome, OutcomeKind::NoAnswer);
        assert_eq!(call.answered_by, None);
        assert_eq!(
            path(&call),
            [
                ("ring", "100", false, Some("nessuna risposta"), NO),
                (
                    "ring",
                    "0331234567",
                    true,
                    Some("occupato"),
                    Some("cellulare")
                ),
                (
                    "hangup",
                    "chiamante",
                    false,
                    NO,
                    Some("19 User alerting, no answer")
                ),
            ]
        );
    }

    #[test]
    fn real_unreachable_mobile_then_the_phone_answers() {
        let call = one(REAL_MOBILE_UNREACHABLE);
        assert_eq!(call.outcome, OutcomeKind::Answered);
        assert_eq!(call.answered_by.as_deref(), Some("100"));
        assert_eq!(
            path(&call),
            [
                ("ring", "100", false, Some("risposto"), NO),
                (
                    "ring",
                    "0331234567",
                    true,
                    Some("non raggiungibile"),
                    Some("cellulare")
                ),
                ("hangup", "chiamato", false, NO, Some("16 Normal Clearing")),
            ]
        );
    }

    /// Il cellulare non raggiungibile e poi nessuna risposta dal telefono:
    /// la chiamata è "nessuna risposta", chiusa dal chiamante.
    #[test]
    fn unreachable_mobile_then_nobody_answers() {
        let all = lines(REAL_MOBILE_UNREACHABLE);
        let answer = index_of(&all, "\"dialstatus\":\"ANSWER\"");
        // Il chiamante rinuncia invece della risposta del telefono: gli
        // eventi di chiusura sono quelli di `REAL_MOBILE_NOBODY` per lo
        // stesso schema di canali, qui ricostruiti a mano.
        let caller = event(all[0]);
        let CallEvent::Event {
            event: AriCallEvent::ChannelCreated(caller),
            at_ms,
        } = caller
        else {
            panic!("primo evento: ChannelCreated");
        };
        let phone_line = all[index_of(&all, "PJSIP/acme-100-")];
        let CallEvent::Event {
            event: AriCallEvent::ChannelCreated(phone),
            ..
        } = event(phone_line)
        else {
            panic!("telefono");
        };
        let mut collector = Collector::new();
        assert!(feed(&mut collector, &all[..answer]).is_empty());
        let end = at_ms + 12_000;
        let mut done = Vec::new();
        for (n, ev) in [
            AriCallEvent::ChannelHangupRequest {
                channel: caller.clone(),
                cause: Some(19),
            },
            AriCallEvent::Dial {
                caller: Some(caller.clone()),
                peer: phone.clone(),
                dialstring: String::new(),
                dialstatus: "CANCEL".to_string(),
            },
            AriCallEvent::ChannelDestroyed {
                channel: phone,
                cause: 19,
                cause_txt: "User alerting, no answer".to_string(),
            },
            AriCallEvent::ChannelDestroyed {
                channel: caller,
                cause: 19,
                cause_txt: "User alerting, no answer".to_string(),
            },
        ]
        .into_iter()
        .enumerate()
        {
            done.extend(collector.apply(CallEvent::Event {
                at_ms: end + i64::try_from(n).unwrap(),
                event: ev,
            }));
        }
        assert_eq!(done.len(), 1);
        let call = &done[0];
        assert_eq!(call.outcome, OutcomeKind::NoAnswer);
        assert_eq!(
            path(call),
            [
                ("ring", "100", false, Some("nessuna risposta"), NO),
                (
                    "ring",
                    "0331234567",
                    true,
                    Some("non raggiungibile"),
                    Some("cellulare")
                ),
                (
                    "hangup",
                    "chiamante",
                    false,
                    NO,
                    Some("19 User alerting, no answer")
                ),
            ]
        );
    }

    #[test]
    fn real_nobody_answers_is_no_answer_closed_by_the_caller() {
        let call = one(REAL_MOBILE_NOBODY);
        assert_eq!(call.outcome, OutcomeKind::NoAnswer);
        assert_eq!(
            path(&call),
            [
                ("ring", "100", false, Some("nessuna risposta"), NO),
                (
                    "ring",
                    "0331234567",
                    true,
                    Some("nessuna risposta"),
                    Some("cellulare")
                ),
                (
                    "hangup",
                    "chiamante",
                    false,
                    NO,
                    Some("19 User alerting, no answer")
                ),
            ]
        );
    }

    /// Il chiamante chiude durante il ritardo: il cellulare non ha mai
    /// squillato e non compare.
    #[test]
    fn real_caller_gives_up_during_the_mobile_delay() {
        let call = one(REAL_MOBILE_DELAY);
        assert_eq!(call.outcome, OutcomeKind::NoAnswer);
        assert_eq!(call.channels.len(), 4);
        assert_eq!(
            path(&call),
            [
                ("ring", "100", false, Some("nessuna risposta"), NO),
                (
                    "hangup",
                    "chiamante",
                    false,
                    NO,
                    Some("19 User alerting, no answer")
                ),
            ]
        );
    }

    /// Modalità "insieme": il marcatore `ring` arriva subito; anche prima
    /// del `Dial` dell'interno (revisione M2) il passaggio è lo stesso.
    #[test]
    fn real_mobile_together_in_both_orders() {
        let all = lines(REAL_MOBILE_TOGETHER);
        let dial = index_of(&all, "\"dialstring\":\"0332222222@tenant-acme-mob_102\"");
        let marker = index_of(&all, "\"kind\":\"ring\"");
        assert!(dial < marker, "nella registrazione il Dial viene prima");
        let mut reordered = all.clone();
        let line = reordered.remove(marker);
        reordered.insert(dial, line);
        let expected = [
            ("ring", "102", false, Some("nessuna risposta"), NO),
            (
                "ring",
                "0332222222",
                true,
                Some("risposto"),
                Some("cellulare"),
            ),
            ("hangup", "chiamato", false, NO, Some("16 Normal Clearing")),
        ];
        for events in [all, reordered] {
            let mut collector = Collector::new();
            let mut calls = feed(&mut collector, &events);
            assert!(collector.shutdown().is_empty());
            assert_eq!(calls.len(), 1);
            let call = calls.remove(0);
            assert_eq!(call.direction, Direction::Internal);
            assert_eq!(call.answered_by.as_deref(), Some("102"));
            assert_eq!(path(&call), expected);
        }
    }

    #[test]
    fn real_mobile_answers_an_inbound_call_with_and_without_linkedid() {
        for fixture in [
            REAL_MOBILE_INBOUND.to_string(),
            without_linkedid(REAL_MOBILE_INBOUND),
        ] {
            let call = one(&fixture);
            assert_eq!(call.direction, Direction::Inbound);
            assert_eq!(call.caller_number, "+393471112222");
            assert_eq!(call.callee_number, "111");
            assert_eq!(call.answered_by.as_deref(), Some("100"));
            assert_eq!(call.channels.len(), 5);
            assert_eq!(
                path(&call),
                [
                    ("inbound_trunk", "prov", false, NO, Some("111")),
                    ("inbound_route", "diretta", false, NO, NO),
                    ("ring", "100", false, Some("nessuna risposta"), NO),
                    (
                        "ring",
                        "0331234567",
                        true,
                        Some("risposto"),
                        Some("cellulare")
                    ),
                    ("hangup", "chiamato", false, NO, Some("16 Normal Clearing")),
                ]
            );
        }
    }

    /// `answered_by` va all'interno composto solo se nello stesso `Dial`
    /// ha squillato anche quell'interno: senza lo squillo verso 100, chi
    /// risponde (la postazione 200) risponde per sé.
    #[test]
    fn answered_by_needs_a_ring_to_the_dialed_extension() {
        let events: Vec<&str> = lines(REAL_DESK_TRANSFER)
            .into_iter()
            .filter(|l| {
                !(l.contains("\"type\":\"Dial\"") && l.contains("\"name\":\"PJSIP/acme-100-"))
            })
            .collect();
        let mut collector = Collector::new();
        let mut calls = feed(&mut collector, &events);
        assert!(collector.shutdown().is_empty());
        assert_eq!(calls.len(), 1);
        let call = calls.remove(0);
        assert!(
            !call
                .steps
                .iter()
                .any(|s| s.kind == "ring" && s.subject == "100")
        );
        assert_eq!(call.answered_by.as_deref(), Some("200"));
    }

    /// La postazione occupata da 100 trasferisce alla cieca un esterno
    /// verso un numero esterno: la parte trasferita esce con la classe
    /// dell'occupante e il suo CallerID; il registro resta una chiamata in
    /// entrata dal suo numero, senza passaggio `hotdesk`.
    #[test]
    fn real_desk_blind_transfer_to_an_external_number() {
        let call = one(REAL_DESK_TRANSFER_EXTERNAL);
        assert_eq!(call.direction, Direction::Inbound);
        assert_eq!(call.caller_number, "+393471112222");
        assert_eq!(call.answered_by.as_deref(), Some("100"));
        let kinds: Vec<(&str, &str, bool)> = call
            .steps
            .iter()
            .map(|s| (s.kind.as_str(), s.subject.as_str(), s.subject_external))
            .collect();
        assert_eq!(
            kinds,
            [
                ("inbound_trunk", "prov", false),
                ("inbound_route", "diretta", false),
                ("ring", "100", false),
                ("ring", "200", false),
                ("transfer", "0612345678", true),
                ("outbound_route", "nazionali", false),
                ("outbound_trunk", "prov", false),
                ("ring", "0612345678", true),
                ("hangup", "chiamato", false),
            ]
        );
    }

    /// Due telefoni registrati sullo stesso interno (Asterisk 22.11, un
    /// canale per contatto, `Dial` verso `acme-100/sip:…`): un solo passaggio
    /// `ring` per l'interno, dal primo squillo all'ultima chiusura;
    /// risponde il secondo telefono, `answered_by` resta l'interno.
    #[test]
    fn real_two_phones_are_one_ring_answered_by_the_extension() {
        for fixture in [
            REAL_TWO_PHONES_ANSWER.to_string(),
            // ANSWER prima del CANCEL dell'altro telefono.
            swapped_dials(REAL_TWO_PHONES_ANSWER, "\"CANCEL\"", "\"ANSWER\""),
            without_linkedid(REAL_TWO_PHONES_ANSWER),
        ] {
            let call = one(&fixture);
            assert_eq!(call.direction, Direction::Internal);
            assert_eq!(call.outcome, OutcomeKind::Answered);
            assert_eq!(call.answered_by.as_deref(), Some("100"));
            assert_eq!(
                path(&call),
                [
                    ("ring", "100", false, Some("risposto"), NO),
                    ("hangup", "chiamato", false, NO, Some("16 Normal Clearing")),
                ]
            );
            assert_eq!(call.steps[0].duration_ms, Some(3005));
        }
    }

    /// Due telefoni, nessuno risponde e il chiamante rinuncia: un solo
    /// squillo "nessuna risposta" lungo quanto i due.
    #[test]
    fn real_two_phones_nobody_answers_is_one_ring() {
        let call = one(REAL_TWO_PHONES_NOBODY);
        assert_eq!(call.outcome, OutcomeKind::NoAnswer);
        assert_eq!(call.answered_by, None);
        assert_eq!(
            path(&call)[0],
            ("ring", "100", false, Some("nessuna risposta"), NO)
        );
        assert_eq!(path(&call).iter().filter(|s| s.0 == "ring").count(), 1);
        assert_eq!(call.steps[0].duration_ms, Some(6005));
    }

    /// Due telefoni dello stesso interno, uno occupato e uno non
    /// raggiungibile: "non raggiungibile", sempre (l'esito non dipende
    /// dall'ordine in cui la mappa degli squilli restituisce i telefoni).
    #[test]
    fn busy_and_unreachable_phones_are_unreachable() {
        let fixture = REAL_TWO_PHONES_NOBODY
            .lines()
            .map(|l| {
                if l.contains("\"type\":\"Dial\"") && l.contains("\"CANCEL\"") {
                    if l.contains("acme-100-0000000d") {
                        l.replace("\"CANCEL\"", "\"BUSY\"")
                    } else {
                        l.replace("\"CANCEL\"", "\"CHANUNAVAIL\"")
                    }
                } else {
                    l.to_string()
                }
            })
            .collect::<Vec<_>>()
            .join("\n");
        for _ in 0..32 {
            let call = one(&fixture);
            assert_eq!(
                path(&call)[0],
                ("ring", "100", false, Some("non raggiungibile"), NO)
            );
        }
    }

    /// Due squilli allo stesso interno uno dopo l'altro (il secondo comincia
    /// quando il primo è già chiuso, come una coda che riprova lo stesso
    /// membro) restano due passaggi: si uniscono solo squilli aperti insieme
    /// dallo stesso canale. Sequenza vera riordinata: gli eventi del secondo
    /// telefono (`…-0000000e`) prima della chiusura passano dopo quella del
    /// primo.
    #[test]
    fn sequential_rings_to_the_same_extension_stay_separate() {
        let mut rows = lines(REAL_TWO_PHONES_NOBODY);
        let second = |l: &&str| {
            l.contains("\"type\":\"Dial\"")
                && l.contains("acme-100-0000000e")
                && !l.contains("CANCEL")
        };
        let moved: Vec<&str> = rows.iter().copied().filter(second).collect();
        rows.retain(|l| !second(l));
        let closed = rows
            .iter()
            .position(|l| {
                l.contains("\"type\":\"Dial\"")
                    && l.contains("acme-100-0000000d")
                    && l.contains("CANCEL")
            })
            .unwrap();
        for (offset, row) in moved.into_iter().enumerate() {
            rows.insert(closed + 1 + offset, row);
        }
        let call = one(&rows.join("\n"));
        let rings: Vec<_> = path(&call).into_iter().filter(|s| s.0 == "ring").collect();
        assert_eq!(
            rings,
            [
                ("ring", "100", false, Some("nessuna risposta"), NO),
                ("ring", "100", false, Some("nessuna risposta"), NO),
            ]
        );
    }

    /// La riga del `Dial` finale con `first` viene spostata dopo quella con
    /// `second` (stessa sequenza, ordine inverso delle due risposte).
    fn swapped_dials(fixture: &str, first: &str, second: &str) -> String {
        let mut rows: Vec<&str> = lines(fixture);
        let a = rows
            .iter()
            .position(|l| l.contains("\"type\":\"Dial\"") && l.contains(first))
            .unwrap();
        let b = rows
            .iter()
            .position(|l| l.contains("\"type\":\"Dial\"") && l.contains(second))
            .unwrap();
        let row = rows.remove(a);
        let b = if a < b { b } else { b + 1 };
        rows.insert(b, row);
        rows.join("\n")
    }

    // --- Fase 2, instradamento: orari, failover, limite di canali ----------

    /// Entrata con regole: «Chiuso» non corrisponde, «Ufficio» sì e manda
    /// alla coda 600, dove risponde 101.
    #[test]
    fn real_schedule_decides_the_inbound_destination() {
        let call = one(REAL_SCHEDULE_QUEUE);
        assert_eq!(call.direction, Direction::Inbound);
        assert_eq!(call.callee_number, "555100");
        assert_eq!(call.callee_name, "centralino");
        assert_eq!(call.outcome, OutcomeKind::Answered);
        assert_eq!(call.answered_by.as_deref(), Some("101"));
        assert_eq!(
            path(&call),
            [
                ("inbound_trunk", "prov", false, NO, Some("555100")),
                ("inbound_route", "centralino", false, NO, NO),
                ("schedule", "Chiuso", false, Some("no"), Some("interno 101")),
                ("schedule", "Ufficio", false, Some("sì"), Some("coda 600")),
                ("queue_enter", "600", false, NO, NO),
                ("ring", "101", false, Some("risposto"), NO),
                ("queue_leave", "600", false, Some("risposta"), NO),
                ("hangup", "chiamato", false, NO, Some("16 Normal Clearing")),
            ]
        );
    }

    /// Nessun orario corrisponde: «altrimenti» (marcatore con `schedule`
    /// vuoto, arrivato da ARI come stringa vuota) verso l'interno 100.
    #[test]
    fn real_otherwise_decides_the_inbound_destination() {
        assert!(REAL_SCHEDULE_OTHERWISE.contains(r#""schedule":"","matched":"1""#));
        let call = one(REAL_SCHEDULE_OTHERWISE);
        assert_eq!(call.outcome, OutcomeKind::Answered);
        assert_eq!(call.answered_by.as_deref(), Some("100"));
        assert_eq!(
            path(&call),
            [
                ("inbound_trunk", "prov", false, NO, Some("555200")),
                ("inbound_route", "notte", false, NO, NO),
                ("schedule", "Chiuso", false, Some("no"), Some("coda 600")),
                ("schedule", "", false, Some("sì"), Some("interno 100")),
                ("ring", "100", false, Some("risposto"), NO),
                ("hangup", "chiamato", false, NO, Some("16 Normal Clearing")),
            ]
        );
    }

    /// Failover: il trunk `dead` dà congestione, la chiamata esce da `prov`.
    /// Un solo record; il tentativo fallito è un passaggio `trunk_try` con
    /// il trunk successivo, non uno squillo.
    #[test]
    fn real_failover_to_the_second_trunk_is_one_record() {
        let call = one(REAL_FAILOVER);
        assert_eq!(call.direction, Direction::Outbound);
        assert_eq!(call.callee_number, "0200123");
        assert_eq!(call.outcome, OutcomeKind::Answered);
        assert_eq!(call.answered_by, None);
        assert_eq!(
            path(&call),
            [
                ("outbound_route", "nazionali", false, NO, NO),
                (
                    "trunk_try",
                    "dead",
                    false,
                    Some("congestionato"),
                    Some("prov")
                ),
                ("outbound_trunk", "prov", false, NO, NO),
                ("ring", "0200123", true, Some("risposto"), NO),
                ("hangup", "chiamato", false, NO, Some("16 Normal Clearing")),
            ]
        );
    }

    /// Dopo il failover il secondo trunk dà occupato: si chiude lì e
    /// l'esito è quello dell'ultimo tentativo.
    #[test]
    fn real_failover_then_busy_is_busy() {
        let call = one(REAL_FAILOVER_BUSY);
        assert_eq!(call.outcome, OutcomeKind::Busy);
        assert_eq!(
            path(&call),
            [
                ("outbound_route", "nazionali", false, NO, NO),
                (
                    "trunk_try",
                    "dead",
                    false,
                    Some("congestionato"),
                    Some("prov")
                ),
                ("outbound_trunk", "prov", false, NO, NO),
                ("ring", "0200126", true, Some("occupato"), NO),
                ("hangup", "chiamato", false, NO, Some("17 User busy")),
            ]
        );
    }

    /// Tutti i trunk in congestione: l'ultimo tentativo resta lo squillo
    /// non raggiungibile, la chiamata è fallita.
    #[test]
    fn real_all_trunks_congested_is_failed() {
        let call = one(REAL_FAILOVER_CONGESTED);
        assert_eq!(call.outcome, OutcomeKind::Failed);
        assert_eq!(call.callee_number, "0200125");
        assert_eq!(
            path(&call)[..5],
            [
                ("outbound_route", "nazionali", false, NO, NO),
                (
                    "trunk_try",
                    "dead",
                    false,
                    Some("congestionato"),
                    Some("prov")
                ),
                (
                    "trunk_try",
                    "prov",
                    false,
                    Some("congestionato"),
                    Some("prov2")
                ),
                ("outbound_trunk", "prov2", false, NO, NO),
                ("ring", "0200125", true, Some("non raggiungibile"), NO),
            ]
        );
        assert_eq!(call.steps.len(), 6, "{:#?}", call.steps);
        assert_eq!(call.steps[5].kind, "hangup");
    }

    /// Limite di un canale su `prov`, occupato da una chiamata in uscita:
    /// un'entrata su `prov` è rifiutata come occupato, un'uscita salta
    /// `prov` (pieno) ed esce da `prov2`.
    #[test]
    fn real_trunk_limit_refuses_inbound_and_skips_outbound() {
        let calls = run(REAL_TRUNK_LIMIT);
        assert_eq!(calls.len(), 3, "{calls:#?}");
        let by_id = |id: &str| {
            calls
                .iter()
                .find(|c| c.linkedid == id)
                .unwrap_or_else(|| panic!("nessuna chiamata {id}"))
        };
        let holding = by_id("1794712883.14");
        assert_eq!(holding.outcome, OutcomeKind::Answered);
        assert_eq!(
            path(holding)[..3],
            [
                ("outbound_route", "nazionali", false, NO, NO),
                (
                    "trunk_try",
                    "dead",
                    false,
                    Some("congestionato"),
                    Some("prov")
                ),
                ("outbound_trunk", "prov", false, NO, NO),
            ]
        );

        let refused = by_id("1794712888.17");
        assert_eq!(refused.direction, Direction::Inbound);
        assert_eq!(refused.outcome, OutcomeKind::Busy);
        assert_eq!(refused.callee_number, "555100");
        assert_eq!(refused.callee_name, "");
        assert_eq!(
            path(refused),
            [
                ("inbound_trunk", "prov", false, NO, Some("555100")),
                ("trunk_full", "prov", false, NO, NO),
                ("hangup", "chiamante", false, NO, Some("17 User busy")),
            ]
        );

        let skipped = by_id("1794712892.18");
        assert_eq!(skipped.outcome, OutcomeKind::Answered);
        assert_eq!(
            path(skipped),
            [
                ("outbound_route", "nazionali", false, NO, NO),
                (
                    "trunk_try",
                    "dead",
                    false,
                    Some("congestionato"),
                    Some("prov")
                ),
                ("trunk_try", "prov", false, Some("pieno"), Some("prov2")),
                ("outbound_trunk", "prov2", false, NO, NO),
                ("ring", "0200125", true, Some("risposto"), NO),
                ("hangup", "chiamato", false, NO, Some("16 Normal Clearing")),
            ]
        );
    }

    /// Rotta con un solo trunk e il limite (il marcatore della rotta ha il
    /// trunk): pieno, la chiamata finisce in congestione e il percorso lo
    /// dice dopo l'uscita dal trunk della Fase 1.
    #[test]
    fn single_trunk_full_keeps_the_phase1_steps() {
        let mut rows = lines(REAL_FAILOVER_CONGESTED);
        // Solo il chiamante: rotta con `trunk: dead`, poi `dead` pieno.
        rows.retain(|l| l.contains("acme-101-0000000a") && !l.contains("\"type\":\"Dial\""));
        let fixture = rows
            .iter()
            .filter(|l| !l.contains("trunk_try"))
            .map(|l| {
                l.replace(
                    r#""route":"nazionali","trunk":"""#,
                    r#""route":"nazionali","trunk":"dead""#,
                )
            })
            .collect::<Vec<_>>();
        let marker = fixture
            .iter()
            .position(|l| l.contains("outbound_route"))
            .unwrap();
        let mut fixture = fixture;
        let full = fixture[marker].replace(
            r#""kind":"outbound_route","route":"nazionali","trunk":"dead""#,
            r#""kind":"trunk_try","trunk":"dead","status":"FULL""#,
        );
        fixture.insert(marker + 1, full);
        let call = one(&fixture.join("\n"));
        assert_eq!(call.outcome, OutcomeKind::Failed);
        assert_eq!(
            path(&call),
            [
                ("outbound_route", "nazionali", false, NO, NO),
                ("outbound_trunk", "dead", false, NO, NO),
                ("trunk_try", "dead", false, Some("pieno"), NO),
                (
                    "hangup",
                    "chiamante",
                    false,
                    NO,
                    Some("34 Circuit/channel congestion")
                ),
            ]
        );
    }

    /// `CHANUNAVAIL` con una causa di numero rifiutato (1, 3, 28) non fa
    /// failover: nessun passaggio `trunk_try`, resta lo squillo.
    #[test]
    fn refused_number_is_not_a_failover() {
        let fixture = REAL_FAILOVER_BUSY
            .replace(
                r#""status":"BUSY","cause":"17""#,
                r#""status":"CHANUNAVAIL","cause":"28""#,
            )
            .replace(r#""dialstatus":"BUSY""#, r#""dialstatus":"CHANUNAVAIL""#);
        let call = one(&fixture);
        assert_eq!(
            path(&call),
            [
                ("outbound_route", "nazionali", false, NO, NO),
                (
                    "trunk_try",
                    "dead",
                    false,
                    Some("congestionato"),
                    Some("prov")
                ),
                ("outbound_trunk", "prov", false, NO, NO),
                ("ring", "0200126", true, Some("non raggiungibile"), NO),
                ("hangup", "chiamato", false, NO, Some("17 User busy")),
            ]
        );
        assert_eq!(call.outcome, OutcomeKind::Failed);
    }

    /// `CHANUNAVAIL` con una causa che non è di numero rifiutato fa
    /// failover come la congestione: «non disponibile → prov».
    #[test]
    fn unavailable_trunk_fails_over() {
        let fixture = REAL_FAILOVER
            .replace(
                r#""status":"CONGESTION","cause":"34""#,
                r#""status":"CHANUNAVAIL","cause":"18""#,
            )
            .replace(
                r#""dialstatus":"CONGESTION""#,
                r#""dialstatus":"CHANUNAVAIL""#,
            );
        let call = one(&fixture);
        assert_eq!(call.outcome, OutcomeKind::Answered);
        assert_eq!(
            path(&call),
            [
                ("outbound_route", "nazionali", false, NO, NO),
                (
                    "trunk_try",
                    "dead",
                    false,
                    Some("non disponibile"),
                    Some("prov")
                ),
                ("outbound_trunk", "prov", false, NO, NO),
                ("ring", "0200123", true, Some("risposto"), NO),
                ("hangup", "chiamato", false, NO, Some("16 Normal Clearing")),
            ]
        );
    }

    /// Una seconda gamba in uscita nella stessa chiamata (come dopo un
    /// trasferimento) da una rotta con un solo trunk: il marcatore ha il
    /// trunk, il suo `Dial` non aggiunge un'altra uscita. Un'«Uscita dal
    /// trunk» per gamba.
    #[test]
    fn single_trunk_leg_after_a_multi_trunk_leg_has_one_trunk_step() {
        let rows = lines(REAL_FAILOVER);
        let later = |line: &str, at: &str| {
            let mut v: Value = serde_json::from_str(
                &line
                    .replace("1794712868.6", "1794712868.9")
                    .replace("acme-prov-00000006", "acme-prov2-00000009")
                    .replace("@acme-prov\"", "@acme-prov2\""),
            )
            .unwrap();
            v["timestamp"] = json!(format!("2026-11-15T03:21:{at}+0000"));
            v.to_string()
        };
        // Fino ai bridge della prima gamba, poi la seconda: marcatore con
        // `trunk: prov2`, `Dial` e risposta; chiusura dopo la prima.
        let mut fixture: Vec<String> = rows[..17].iter().map(|l| l.to_string()).collect();
        let marker = later(rows[1], "12.000").replace(
            r#""route":"nazionali","trunk":"""#,
            r#""route":"altra","trunk":"prov2""#,
        );
        fixture.push(marker);
        for (row, at) in [(8, "12.001"), (9, "12.002"), (11, "12.003"), (13, "12.500")] {
            fixture.push(later(rows[row], at));
        }
        fixture.extend(rows[17..].iter().map(|l| l.to_string()));
        for (row, at) in [(17, "14.390"), (20, "14.391")] {
            fixture.push(later(rows[row], at));
        }
        let call = one(&fixture.join("\n"));
        assert_eq!(
            path(&call),
            [
                ("outbound_route", "nazionali", false, NO, NO),
                (
                    "trunk_try",
                    "dead",
                    false,
                    Some("congestionato"),
                    Some("prov")
                ),
                ("outbound_trunk", "prov", false, NO, NO),
                ("ring", "0200123", true, Some("risposto"), NO),
                ("outbound_route", "altra", false, NO, NO),
                ("outbound_trunk", "prov2", false, NO, NO),
                ("ring", "0200123", true, Some("risposto"), NO),
                ("hangup", "chiamato", false, NO, Some("16 Normal Clearing")),
            ]
        );
    }

    /// I passaggi senza entrata e chiusura, già provate altrove.
    fn app_path(call: &CompletedCall) -> Vec<PathStep<'_>> {
        path(call)
            .into_iter()
            .filter(|(kind, ..)| !matches!(*kind, "inbound_trunk" | "inbound_route" | "hangup"))
            .collect()
    }

    fn step_named<'a>(call: &'a CompletedCall, kind: &str) -> &'a RawStep {
        call.steps.iter().find(|s| s.kind == kind).unwrap()
    }

    /// Un marcatore con i campi dati, sul canale del marcatore `line`.
    fn marker_line(line: &str, fields: &[(&str, &str)]) -> String {
        let mut value: serde_json::Value = serde_json::from_str(line).unwrap();
        let mut event = serde_json::Map::new();
        event.insert("eventname".to_string(), "YggStep".into());
        for (key, field) in fields {
            event.insert((*key).to_string(), (*field).into());
        }
        value["userevent"] = serde_json::Value::Object(event);
        value.to_string()
    }

    /// La chiamata vera dell'IVR con i marcatori dati al posto della scelta.
    fn ivr_call_with(markers: &[&[(&str, &str)]]) -> CompletedCall {
        let all = lines(REAL_IVR_QUEUE);
        let at = index_of(&all, "\"result\":\"choice\"");
        let extra: Vec<String> = markers.iter().map(|m| marker_line(all[at], m)).collect();
        let mut fed: Vec<&str> = all[..at].to_vec();
        fed.extend(extra.iter().map(String::as_str));
        fed.extend(
            all[at + 1..]
                .iter()
                .filter(|line| !line.contains("\"kind\":\"queue\"")),
        );
        let mut collector = Collector::new();
        let mut done = feed(&mut collector, &fed);
        assert_eq!(done.len(), 1);
        done.remove(0)
    }

    /// Il marcatore `recording` dà un passo e un tratto da salvare per ogni
    /// segnalazione; senza origine nota o senza fine si ignora.
    #[test]
    fn recording_markers_collect_segments_and_steps() {
        let call = ivr_call_with(&[
            &[
                ("kind", "recording"),
                ("origin", "queue"),
                ("subject", "600"),
                ("file", "/var/ast/recordings/acme/2026/11/30/1.0-5-r.wav"),
                ("start", "5"),
                ("end", "65"),
            ],
            &[
                ("kind", "recording"),
                ("origin", "on_demand"),
                ("subject", "102"),
                ("linkedid", "1.0"),
                ("last", "/var/ast/spool/monitor/1.0-9-od.wav"),
                ("end", "70"),
            ],
            &[
                ("kind", "recording"),
                ("origin", "boh"),
                ("subject", "x"),
                ("end", "1"),
            ],
            &[
                ("kind", "recording"),
                ("origin", "queue"),
                ("subject", "600"),
            ],
        ]);
        assert_eq!(call.recordings.len(), 2);
        assert_eq!(call.recordings[0].origin, "queue");
        assert_eq!(call.recordings[0].start_s, Some(5));
        assert_eq!(call.recordings[0].end_s, 65);
        assert_eq!(call.recordings[1].linkedid.as_deref(), Some("1.0"));
        let steps: Vec<_> = call
            .steps
            .iter()
            .filter(|s| s.kind == "recording")
            .map(|s| (s.subject.as_str(), s.detail.as_deref(), s.name.as_deref()))
            .collect();
        assert_eq!(
            steps,
            [
                ("600", Some("regola"), Some("queue")),
                ("102", Some("tasto"), Some("on_demand")),
            ]
        );
    }

    /// Il marcatore di una sala registrata dà solo il passo: il file lo
    /// raccoglie il runtime delle sale.
    #[test]
    fn conference_recording_marker_is_only_a_step() {
        let call = ivr_call_with(&[&[
            ("kind", "recording"),
            ("origin", "conference"),
            ("subject", "900"),
            ("end", "65"),
        ]]);
        assert!(call.recordings.is_empty());
        let steps: Vec<_> = call
            .steps
            .iter()
            .filter(|s| s.kind == "recording")
            .map(|s| (s.subject.as_str(), s.detail.as_deref(), s.name.as_deref()))
            .collect();
        assert_eq!(steps, [("900", Some("regola"), Some("conference"))]);
    }

    #[test]
    fn real_ivr_choice_then_queue() {
        let call = one(REAL_IVR_QUEUE);
        assert_eq!(call.direction, Direction::Inbound);
        assert_eq!(call.outcome, OutcomeKind::Answered);
        assert_eq!(call.answered_by.as_deref(), Some("102"));
        assert_eq!(
            app_path(&call),
            [
                (
                    "ivr",
                    "benvenuto",
                    false,
                    Some("premuto 2"),
                    Some("coda 600")
                ),
                ("queue_enter", "600", false, NO, NO),
                ("ring", "102", false, Some("risposto"), NO),
                (
                    "queue_leave",
                    "600",
                    false,
                    Some("risposta"),
                    Some("interno 102")
                ),
            ]
        );
        assert_eq!(
            step_named(&call, "queue_enter").name.as_deref(),
            Some("Vendite")
        );
    }

    /// Il marcatore `answered` viene dal canale di chi risponde: sta nella
    /// stessa chiamata per `linkedid`.
    #[test]
    fn real_ring_group_second_member_answers() {
        let call = one(REAL_RING_GROUP);
        assert_eq!(call.outcome, OutcomeKind::Answered);
        assert_eq!(call.answered_by.as_deref(), Some("101"));
        assert_eq!(
            app_path(&call),
            [
                (
                    "ring_group",
                    "commerciale",
                    false,
                    Some("risposto"),
                    Some("interno 101")
                ),
                ("ring", "100", false, Some("nessuna risposta"), NO),
                ("ring", "101", false, Some("risposto"), NO),
            ]
        );
    }

    #[test]
    fn real_queue_wait_then_answer_has_name_and_wait() {
        let call = one(REAL_QUEUE_WAIT);
        assert_eq!(call.outcome, OutcomeKind::Answered);
        assert_eq!(call.answered_by.as_deref(), Some("102"));
        assert_eq!(
            app_path(&call),
            [
                ("queue_enter", "600", false, NO, NO),
                ("ring", "102", false, Some("risposto"), NO),
                (
                    "queue_leave",
                    "600",
                    false,
                    Some("risposta"),
                    Some("interno 102")
                ),
            ]
        );
        let leave = step_named(&call, "queue_leave");
        assert_eq!(leave.name.as_deref(), Some("Vendite"));
        assert!(
            (2_900..3_200).contains(&leave.duration_ms.unwrap()),
            "{leave:?}"
        );
    }

    #[test]
    fn real_queue_timeout_goes_to_its_exit() {
        let call = one(REAL_QUEUE_TIMEOUT);
        assert_eq!(call.outcome, OutcomeKind::LostInQueue);
        assert_eq!(
            app_path(&call),
            [
                ("queue_enter", "601", false, NO, NO),
                ("ring", "102", false, Some("nessuna risposta"), NO),
                (
                    "queue_leave",
                    "601",
                    false,
                    Some("tempo massimo"),
                    Some("riaggancio")
                ),
            ]
        );
        assert_eq!(
            step_named(&call, "queue_leave").name.as_deref(),
            Some("Assistenza")
        );
    }

    /// Il passo esterno risponde: un solo record, il numero resta esterno
    /// (da censurare) e la chiamata non diventa in uscita.
    #[test]
    fn real_follow_me_external_step_answers() {
        let call = one(REAL_FOLLOW_ME);
        assert_eq!(call.direction, Direction::Inbound);
        assert_eq!(call.outcome, OutcomeKind::Answered);
        assert_eq!(call.answered_by.as_deref(), Some("103"));
        assert_eq!(
            app_path(&call),
            [
                ("follow_me", "103", false, NO, NO),
                ("ring", "103", false, Some("nessuna risposta"), NO),
                (
                    "follow_me",
                    "103",
                    false,
                    Some("risposto"),
                    Some("numero 0612300000")
                ),
                ("ring", "0612300000", true, Some("risposto"), NO),
            ]
        );
        let passo = call
            .steps
            .iter()
            .filter(|s| s.kind == "follow_me")
            .nth(1)
            .unwrap();
        assert_eq!(passo.name.as_deref(), Some("passo 1"));
    }

    #[test]
    fn ivr_exits_sound_refusal_and_hop_limit_are_steps() {
        let ivr = ("ivr", "benvenuto");
        let call = ivr_call_with(&[
            &[
                ("kind", "ivr"),
                ivr,
                ("result", "no_input"),
                ("destination", "ring_group"),
                ("target", "commerciale"),
            ],
            &[("kind", "ivr"), ivr, ("result", "enter")],
            &[
                ("kind", "ivr"),
                ivr,
                ("result", "invalid"),
                ("destination", "hangup"),
                ("target", ""),
            ],
            &[("kind", "ivr"), ivr, ("result", "enter")],
            &[
                ("kind", "ivr"),
                ivr,
                ("result", "direct"),
                ("key", "101"),
                ("destination", "extension"),
                ("target", "101"),
            ],
            &[("kind", "sound"), ("sound", "chiusura")],
            &[
                ("kind", "external"),
                ("number", "0612345"),
                ("class", "base"),
                ("status", "refused"),
            ],
            &[
                ("kind", "external"),
                ("number", "0612345"),
                ("class", "base"),
                ("route", "r"),
                ("status", "ok"),
            ],
            &[
                ("kind", "hop_limit"),
                ("element", "queue"),
                ("name", "Vendite"),
                ("number", "600"),
                ("hops", "20"),
            ],
            &[("kind", "hangup")],
        ]);
        let found: Vec<PathStep<'_>> = app_path(&call)
            .into_iter()
            .filter(|(kind, ..)| *kind != "ring" && *kind != "queue_leave")
            .collect();
        assert_eq!(
            found,
            [
                (
                    "ivr",
                    "benvenuto",
                    false,
                    Some("nessuna scelta"),
                    Some("ring group commerciale")
                ),
                (
                    "ivr",
                    "benvenuto",
                    false,
                    Some("opzione non valida"),
                    Some("riaggancio")
                ),
                (
                    "ivr",
                    "benvenuto",
                    false,
                    Some("composto 101"),
                    Some("interno 101")
                ),
                ("sound", "chiusura", false, NO, NO),
                ("external_refused", "0612345", true, NO, Some("base")),
                ("hop_limit", "Vendite", false, NO, Some("queue")),
            ]
        );
    }

    /// I marcatori sono dati non fidati: lunghezze limitate, mai un panico,
    /// un marcatore senza i campi necessari non fa passaggi.
    #[test]
    fn malformed_markers_are_bounded_and_never_panic() {
        let long = "è".repeat(5_000);
        let call = ivr_call_with(&[
            &[("kind", "ivr"), ("ivr", &long), ("result", "enter")],
            &[("kind", "ivr"), ("result", "choice")],
            &[("kind", "ivr"), ("ivr", "x"), ("result", "boh")],
            &[("kind", "ring_group"), ("result", "answered")],
            &[("kind", "queue_exit"), ("reason", "boh")],
            &[
                ("kind", "follow_me"),
                ("extension", "100"),
                ("result", "answered"),
                ("step", "molti"),
            ],
            &[("kind", "follow_me"), ("result", "enter")],
            &[("kind", "sound")],
            &[("kind", "external"), ("status", "refused")],
            &[("kind", "hop_limit")],
        ]);
        let long_step = call
            .steps
            .iter()
            .find(|s| s.kind == "ivr" && s.subject.starts_with('è'))
            .unwrap();
        assert_eq!(long_step.subject.chars().count(), MAX_MARKER_FIELD);
        assert!(call.steps.iter().all(|s| !s.subject.contains('\n')));
        for kind in [
            "ring_group",
            "follow_me",
            "sound",
            "external_refused",
            "hop_limit",
        ] {
            assert!(
                call.steps.iter().all(|s| s.kind != kind),
                "{kind}: {:?}",
                call.steps
            );
        }
    }

    /// Chi preme tasti all'infinito non fa crescere il record senza limite.
    #[test]
    fn app_steps_of_a_call_are_bounded() {
        let enter: &[(&str, &str)] = &[("kind", "ivr"), ("ivr", "menu"), ("result", "enter")];
        let markers = vec![enter; MAX_CALL_STEPS + 50];
        let call = ivr_call_with(&markers);
        let count = call.steps.iter().filter(|s| s.kind == "ivr").count();
        assert!(count <= MAX_CALL_STEPS, "{count}");
    }

    /// Risponde una segreteria e nessuno preme 1: il trunk ha risposto, la
    /// chiamata no.
    #[test]
    fn real_refused_confirmation_of_a_follow_me_is_not_an_answer() {
        let call = one(REAL_FOLLOW_ME_REFUSED);
        assert_eq!(call.outcome, OutcomeKind::NoAnswer);
        assert_eq!(call.answered_ms, None);
        assert_eq!(call.answered_by, None);
        assert_eq!(
            app_path(&call),
            [
                ("follow_me", "103", false, Some("nessuna risposta"), NO),
                ("ring", "103", false, Some("nessuna risposta"), NO),
                ("follow_me", "103", false, NO, Some("numero 0612300000")),
                ("ring", "0612300000", true, Some("nessuna risposta"), NO),
            ]
        );
    }

    /// Il membro esterno non conferma, risponde il secondo: la risposta è
    /// la sua, con il suo istante.
    #[test]
    fn real_refused_confirmation_then_another_member_answers() {
        let call = one(REAL_RING_GROUP_REFUSED);
        assert_eq!(call.outcome, OutcomeKind::Answered);
        assert_eq!(call.answered_by.as_deref(), Some("101"));
        assert_eq!(
            app_path(&call),
            [
                (
                    "ring_group",
                    "rifiuto",
                    false,
                    Some("risposto"),
                    Some("interno 101")
                ),
                ("ring", "0612300000", true, Some("nessuna risposta"), NO),
                ("ring", "101", false, Some("risposto"), NO),
            ]
        );
        let member = call
            .steps
            .iter()
            .find(|s| s.subject == "101" && s.kind == "ring")
            .unwrap();
        assert!(call.answered_ms.unwrap() >= member.at_ms, "{call:?}");
    }

    /// Senza conferma il trunk che risponde è la risposta, con l'istante
    /// del marcatore.
    #[test]
    fn real_external_step_without_confirmation_is_answered_with_its_ring() {
        let call = one(REAL_FOLLOW_ME);
        assert!(call.answered_ms.is_some());
        let ring = call
            .steps
            .iter()
            .find(|s| s.subject_external && s.kind == "ring")
            .unwrap();
        assert_eq!(ring.outcome.as_deref(), Some("risposto"));
    }

    /// Un nome che il dialplan non può scrivere arriva vuoto: la coda resta
    /// con il motivo e con chi ha risposto.
    #[test]
    fn queue_with_a_name_the_dialplan_cannot_write_keeps_its_details() {
        let answered = REAL_QUEUE_WAIT.replace("\"name\":\"Vendite\"", "\"name\":\"\"");
        let call = one(&answered);
        let leave = step_named(&call, "queue_leave");
        assert_eq!(leave.name, None);
        assert_eq!(leave.detail.as_deref(), Some("interno 102"));
        let timeout = REAL_QUEUE_TIMEOUT.replace("\"name\":\"Assistenza\"", "\"name\":\"\"");
        let call = one(&timeout);
        let leave = step_named(&call, "queue_leave");
        assert_eq!(leave.outcome.as_deref(), Some("tempo massimo"));
        assert_eq!(leave.detail.as_deref(), Some("riaggancio"));
    }

    #[test]
    fn hop_limit_without_a_name_uses_the_number() {
        let call = ivr_call_with(&[&[
            ("kind", "hop_limit"),
            ("element", "queue"),
            ("name", ""),
            ("number", "600"),
            ("hops", "20"),
        ]]);
        let hop = step_named(&call, "hop_limit");
        assert_eq!(
            (hop.subject.as_str(), hop.detail.as_deref()),
            ("600", Some("queue"))
        );
    }

    /// L'operatore 102 risponde dalla postazione 200 che occupa: la frase
    /// dice chi ha risposto come `answered_by`.
    #[test]
    fn queue_answered_from_an_occupied_desk_names_the_occupant() {
        let all = lines(REAL_QUEUE_WAIT);
        let start = index_of(&all, "\"dialstring\":\"acme-102\"");
        let value: serde_json::Value = serde_json::from_str(all[start]).unwrap();
        let phone = value["peer"]["id"].as_str().unwrap().to_string();
        let phone_name = value["peer"]["name"].as_str().unwrap().to_string();
        let desk_name = phone_name.replace("acme-102", "acme-200");
        let mut fed = Vec::new();
        for line in &all {
            if line.contains(&phone)
                && line.contains("\"type\":\"Dial\"")
                && line.contains("\"dialstring\":\"acme-102\"")
            {
                // Il telefono dell'operatore squilla insieme alla postazione.
                fed.push(
                    line.replace(&phone, "phone.102")
                        .replace(&phone_name, "PJSIP/acme-102-99"),
                );
            }
            if line.contains(&phone) && line.contains("\"type\":\"ChannelDestroyed\"") {
                fed.push(
                    line.replace(&phone, "phone.102")
                        .replace(&phone_name, "PJSIP/acme-102-99"),
                );
            }
            fed.push(
                line.replace(&phone_name, &desk_name)
                    .replace("\"dialstring\":\"acme-102\"", "\"dialstring\":\"acme-200\""),
            );
        }
        let refs: Vec<&str> = fed.iter().map(String::as_str).collect();
        let mut collector = Collector::new();
        let mut done = feed(&mut collector, &refs);
        assert_eq!(done.len(), 1);
        let call = done.remove(0);
        assert_eq!(call.answered_by.as_deref(), Some("102"));
        assert_eq!(
            step_named(&call, "queue_leave").detail.as_deref(),
            Some("interno 102")
        );
    }

    /// Una lunga attesa con tanti tentativi non fa crescere la chiamata:
    /// risposta, uscita dalla coda e chiusura restano, il percorso è
    /// segnato incompleto.
    #[test]
    fn a_call_over_the_limits_keeps_answer_and_closing() {
        let all = lines(REAL_QUEUE_WAIT);
        let start = index_of(&all, "\"dialstring\":\"acme-102\"");
        let dial: serde_json::Value = serde_json::from_str(all[start]).unwrap();
        let phone = dial["peer"]["id"].as_str().unwrap();
        let destroyed = all
            .iter()
            .find(|line| line.contains("\"type\":\"ChannelDestroyed\"") && line.contains(phone))
            .unwrap();
        let destroyed: serde_json::Value = serde_json::from_str(destroyed).unwrap();
        let mut retries = Vec::new();
        for attempt in 0..MAX_CALL_STEPS + 40 {
            let id = format!("retry.{attempt}");
            let name = format!("PJSIP/acme-102-r{attempt}");
            let mut open = dial.clone();
            open["peer"]["id"] = id.clone().into();
            open["peer"]["name"] = name.clone().into();
            let mut close = open.clone();
            close["dialstatus"] = "NOANSWER".into();
            close["dialstring"] = "".into();
            let mut gone = destroyed.clone();
            gone["channel"]["id"] = id.into();
            gone["channel"]["name"] = name.into();
            retries.extend([open.to_string(), close.to_string(), gone.to_string()]);
        }
        let mut collector = Collector::new();
        assert!(feed(&mut collector, &all[..start]).is_empty());
        let refs: Vec<&str> = retries.iter().map(String::as_str).collect();
        assert!(feed(&mut collector, &refs).is_empty());
        let open = collector.calls.values().next().unwrap();
        assert!(
            open.channels.len() <= MAX_CALL_CHANNELS + 1,
            "{}",
            open.channels.len()
        );
        assert!(
            open.rings.len() <= MAX_CALL_CHANNELS + 1,
            "{}",
            open.rings.len()
        );
        assert!(open.ring_order.len() <= MAX_CALL_CHANNELS + 1);
        assert!(collector.channel_call.len() <= MAX_CALL_CHANNELS + 1);

        // Un altro squillo oltre il tetto si chiude dopo la risposta: non
        // deve scrivere sull'uscita dalla coda.
        let mut late = dial.clone();
        late["peer"]["id"] = "late.1".into();
        late["peer"]["name"] = "PJSIP/acme-102-late".into();
        let mut late_close = late.clone();
        late_close["dialstatus"] = "NOANSWER".into();
        late_close["dialstring"] = "".into();
        let mut late_gone = destroyed.clone();
        late_gone["channel"]["id"] = "late.1".into();
        late_gone["channel"]["name"] = "PJSIP/acme-102-late".into();
        let answer = start
            + all[start..]
                .iter()
                .position(|line| {
                    line.contains("\"type\":\"Dial\"")
                        && line.contains("\"dialstatus\":\"ANSWER\"")
                        && line.contains(phone)
                })
                .unwrap();
        let (late, late_close, late_gone) = (
            late.to_string(),
            late_close.to_string(),
            late_gone.to_string(),
        );
        let mut rest: Vec<&str> = vec![late.as_str()];
        rest.extend(&all[start..=answer]);
        rest.extend([late_close.as_str(), late_gone.as_str()]);
        rest.extend(&all[answer + 1..]);
        let mut done = feed(&mut collector, &rest);
        assert_eq!(done.len(), 1);
        let call = done.remove(0);
        assert_eq!(call.outcome, OutcomeKind::Answered);
        assert_eq!(call.answered_by.as_deref(), Some("102"));
        assert!(call.incomplete);
        assert_eq!(
            step_named(&call, "queue_leave").outcome.as_deref(),
            Some("risposta")
        );
        assert!(
            call.steps.len() <= MAX_CALL_STEPS + 2,
            "{}",
            call.steps.len()
        );
        assert_eq!(call.steps.last().unwrap().kind, "hangup");
        assert_eq!(
            step_named(&call, "queue_leave").detail.as_deref(),
            Some("interno 102")
        );
    }
}

/// Parcheggio, paging e filtro segretaria nel registro chiamate.
#[cfg(test)]
mod call_service_tests {
    use serde_json::json;
    use yggdrasil_ari::{AriCallEvent, AriChannel, CallEvent};
    use yggdrasil_telephony::cdr::record::OutcomeKind;
    use yggdrasil_telephony::config_gen::PARK_STEP_VAR;

    use super::*;

    /// 2026-11-09T10:00:00+0100 in millisecondi Unix.
    const TEN: i64 = 1_794_214_800_000;

    fn channel(id: &str, name: &str, linkedid: Option<&str>, app_data: &str) -> AriChannel {
        let mut value = json!({
            "id": id,
            "name": name,
            "state": "Up",
            "caller": {"name": "", "number": ""},
            "connected": {"name": "", "number": ""},
            "dialplan": {
                "context": "tenant-acme-sys_internal",
                "exten": "701",
                "priority": 1,
                "app_name": if app_data.is_empty() { "" } else { "Stasis" },
                "app_data": app_data
            },
            "creationtime": "2026-11-09T10:00:00.000+0100"
        });
        if let Some(linkedid) = linkedid {
            value["channelvars"] = json!({"CHANNEL(linkedid)": linkedid});
        }
        serde_json::from_value(value).expect("canale di prova")
    }

    fn at(offset_ms: i64, event: AriCallEvent) -> CallEvent {
        CallEvent::Event {
            at_ms: TEN + offset_ms,
            event,
        }
    }

    fn feed(collector: &mut Collector, events: Vec<CallEvent>) -> Vec<CompletedCall> {
        events
            .into_iter()
            .flat_map(|event| collector.apply(event))
            .collect()
    }

    fn created(offset_ms: i64, channel: &AriChannel) -> CallEvent {
        at(offset_ms, AriCallEvent::ChannelCreated(channel.clone()))
    }

    fn destroyed(offset_ms: i64, channel: &AriChannel) -> CallEvent {
        at(
            offset_ms,
            AriCallEvent::ChannelDestroyed {
                channel: channel.clone(),
                cause: 16,
                cause_txt: "Normal Clearing".to_string(),
            },
        )
    }

    fn hangup(offset_ms: i64, channel: &AriChannel) -> CallEvent {
        at(
            offset_ms,
            AriCallEvent::ChannelHangupRequest {
                channel: channel.clone(),
                cause: Some(16),
            },
        )
    }

    fn dial(
        offset_ms: i64,
        caller: &AriChannel,
        peer: &AriChannel,
        dialstring: &str,
        status: &str,
    ) -> CallEvent {
        at(
            offset_ms,
            AriCallEvent::Dial {
                caller: Some(caller.clone()),
                peer: peer.clone(),
                dialstring: dialstring.to_string(),
                dialstatus: status.to_string(),
            },
        )
    }

    fn varset(offset_ms: i64, channel: &AriChannel, variable: &str, value: &str) -> CallEvent {
        at(
            offset_ms,
            AriCallEvent::ChannelVarset {
                channel: Some(channel.clone()),
                variable: variable.to_string(),
                value: value.to_string(),
            },
        )
    }

    fn bridge(offset_ms: i64, id: &str, channel: &AriChannel) -> CallEvent {
        at(
            offset_ms,
            AriCallEvent::ChannelEnteredBridge {
                bridge_id: id.to_string(),
                channel: channel.clone(),
            },
        )
    }

    fn marker(offset_ms: i64, channel: &AriChannel, fields: &[(&str, &str)]) -> CallEvent {
        at(
            offset_ms,
            AriCallEvent::ChannelUserevent {
                channel: channel.clone(),
                eventname: "YggStep".to_string(),
                userevent: fields
                    .iter()
                    .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
                    .collect(),
            },
        )
    }

    /// Il 100 chiama il 101 e risponde; il 101 trasferisce il 100 allo slot
    /// 701 del lotto `auto`, che lo parcheggia. Il 101 è il canale `b1`.
    fn parked_call(a: &AriChannel, b: &AriChannel) -> Vec<CallEvent> {
        vec![
            created(0, a),
            created(10, b),
            dial(20, a, b, "acme-101", ""),
            dial(1_000, a, b, "acme-101", "ANSWER"),
            at(
                5_000,
                AriCallEvent::BridgeBlindTransfer {
                    channel: b.clone(),
                    transferee: Some(a.clone()),
                    exten: "701".to_string(),
                    result: "Success".to_string(),
                },
            ),
            varset(5_100, a, PARK_STEP_VAR, "parked:auto:701"),
            destroyed(5_200, b),
        ]
    }

    fn kinds(call: &CompletedCall) -> Vec<&str> {
        call.steps.iter().map(|s| s.kind.as_str()).collect()
    }

    fn step<'a>(call: &'a CompletedCall, kind: &str) -> &'a RawStep {
        call.steps
            .iter()
            .find(|s| s.kind == kind)
            .unwrap_or_else(|| panic!("passaggio {kind} mancante: {:?}", kinds(call)))
    }

    #[test]
    fn park_and_retrieve_stay_in_one_record() {
        let a = channel("a1", "PJSIP/acme-100-00000001", Some("L1"), "");
        let b = channel("b1", "PJSIP/acme-101-00000002", Some("L1"), "");
        let c = channel("c1", "PJSIP/acme-102-00000003", Some("L2"), "");
        let mut events = parked_call(&a, &b);
        events.extend([
            created(8_000, &c),
            bridge(8_100, "ygg-park-abc", &a),
            bridge(8_110, "ygg-park-abc", &c),
            hangup(20_000, &c),
            hangup(20_001, &a),
            destroyed(20_010, &c),
            destroyed(20_011, &a),
        ]);
        let mut collector = Collector::new();
        let done = feed(&mut collector, events);
        assert_eq!(done.len(), 1, "{done:#?}");
        let call = &done[0];
        assert_eq!(call.linkedid, "L1");
        assert_eq!(call.outcome, OutcomeKind::Answered);
        assert_eq!(call.channels.len(), 3);
        assert_eq!(
            kinds(call),
            ["ring", "transfer", "parked", "retrieved", "hangup"]
        );
        let parked = step(call, "parked");
        assert_eq!(parked.subject, "701");
        assert_eq!(parked.name.as_deref(), Some("auto"));
        assert_eq!(parked.at_ms, TEN + 5_100);
        let retrieved = step(call, "retrieved");
        assert_eq!(retrieved.subject, "701");
        assert_eq!(retrieved.name.as_deref(), Some("auto"));
        assert_eq!(retrieved.from.as_deref(), Some("102"));
        assert_eq!(retrieved.at_ms, TEN + 8_110);
        // Chi ha riagganciato per primo è chi ha ripreso.
        assert_eq!(step(call, "hangup").subject, "chiamato");
        assert!(collector.shutdown().is_empty());
    }

    #[test]
    fn retrieval_in_the_other_order_is_still_one_record() {
        let a = channel("a1", "PJSIP/acme-100-00000001", Some("L1"), "");
        let b = channel("b1", "PJSIP/acme-101-00000002", Some("L1"), "");
        let c = channel("c1", "PJSIP/acme-102-00000003", Some("L2"), "");
        let mut events = parked_call(&a, &b);
        events.extend([
            created(8_000, &c),
            bridge(8_100, "ygg-park-abc", &c),
            bridge(8_110, "ygg-park-abc", &a),
            hangup(20_000, &a),
            destroyed(20_010, &c),
            destroyed(20_011, &a),
        ]);
        let done = feed(&mut Collector::new(), events);
        assert_eq!(done.len(), 1, "{done:#?}");
        assert_eq!(done[0].linkedid, "L1");
        assert_eq!(
            kinds(&done[0]),
            ["ring", "transfer", "parked", "retrieved", "hangup"]
        );
    }

    #[test]
    fn timeout_return_is_recorded() {
        let a = channel("a1", "PJSIP/acme-100-00000001", Some("L1"), "");
        let b = channel("b1", "PJSIP/acme-101-00000002", Some("L1"), "");
        let leg1 = channel(
            "l1",
            "Local/101@tenant-acme-sys_svcring-00000004;1",
            Some("L1"),
            "",
        );
        let leg2 = channel(
            "l2",
            "Local/101@tenant-acme-sys_svcring-00000004;2",
            Some("L1"),
            "",
        );
        let phone = channel("p1", "PJSIP/acme-101-00000005", Some("L1"), "");
        let mut events = parked_call(&a, &b);
        events.extend([
            varset(130_000, &a, PARK_STEP_VAR, "timeout:auto:701"),
            created(130_010, &leg1),
            created(130_011, &leg2),
            dial(130_020, &a, &leg1, "Local/101@tenant-acme-sys_svcring", ""),
            created(130_030, &phone),
            dial(130_040, &leg2, &phone, "acme-101", ""),
            dial(135_000, &leg2, &phone, "acme-101", "ANSWER"),
            dial(
                135_001,
                &a,
                &leg1,
                "Local/101@tenant-acme-sys_svcring",
                "ANSWER",
            ),
            hangup(150_000, &phone),
            destroyed(150_010, &phone),
            destroyed(150_011, &leg1),
            destroyed(150_012, &leg2),
            destroyed(150_013, &a),
        ]);
        let done = feed(&mut Collector::new(), events);
        assert_eq!(done.len(), 1, "{done:#?}");
        let call = &done[0];
        assert_eq!(
            kinds(call),
            [
                "ring",
                "transfer",
                "parked",
                "park_timeout",
                "ring",
                "hangup"
            ]
        );
        let timeout = step(call, "park_timeout");
        assert_eq!(timeout.subject, "701");
        assert_eq!(timeout.name.as_deref(), Some("auto"));
        assert_eq!(timeout.at_ms, TEN + 130_000);
        // Il ritorno è uno squillo del telefono di chi ha parcheggiato, non
        // della gamba `Local` che lo ha chiamato.
        let rings: Vec<(&str, Option<&str>)> = call
            .steps
            .iter()
            .filter(|s| s.kind == "ring")
            .map(|s| (s.subject.as_str(), s.outcome.as_deref()))
            .collect();
        assert_eq!(
            rings,
            [("101", Some("risposto")), ("101", Some("risposto"))]
        );
        assert_eq!(call.outcome, OutcomeKind::Answered);
    }

    #[test]
    fn page_members_are_grouped_under_the_call() {
        let caller = channel(
            "p1",
            "PJSIP/acme-100-00000001",
            Some("L1"),
            "yggdrasil-services,page,acme,tutti",
        );
        // Uno con `linkedid`, uno senza: resta con chi chiama dall'id.
        let m1 = channel("ygg-pm-p1-1", "PJSIP/acme-101-00000002", Some("L1"), "");
        let m2 = channel("ygg-pm-p1-2", "PJSIP/acme-102-00000003", None, "");
        let events = vec![
            created(0, &caller),
            created(100, &m1),
            created(110, &m2),
            bridge(2_000, "ygg-page-p1", &caller),
            bridge(2_010, "ygg-page-p1", &m1),
            bridge(2_020, "ygg-page-p1", &m2),
            hangup(9_000, &caller),
            destroyed(9_010, &m1),
            destroyed(9_011, &m2),
            destroyed(9_012, &caller),
        ];
        let mut collector = Collector::new();
        let done = feed(&mut collector, events);
        assert_eq!(done.len(), 1, "{done:#?}");
        let call = &done[0];
        assert_eq!(call.linkedid, "L1");
        assert_eq!(kinds(call), ["paging", "hangup"]);
        let paging = step(call, "paging");
        assert_eq!(paging.subject, "tutti");
        assert_eq!(paging.at_ms, TEN + 2_000);
        assert_eq!(call.answered_ms, Some(TEN + 2_000));
        assert_eq!(call.outcome, OutcomeKind::Answered);
        assert_eq!(call.answered_by, None);
        assert!(collector.shutdown().is_empty());
    }

    #[test]
    fn a_page_member_in_the_bridge_is_not_the_caller() {
        let caller = channel(
            "p1",
            "PJSIP/acme-100-00000001",
            Some("L1"),
            "yggdrasil-services,page,acme,tutti",
        );
        let m1 = channel("ygg-pm-p1-1", "PJSIP/acme-101-00000002", Some("L1"), "");
        // Un telefono che entra nel bridge di un altro canale non è chi
        // chiama: nessun passaggio.
        let events = vec![
            created(0, &caller),
            created(100, &m1),
            bridge(1_000, "ygg-page-p1", &m1),
            hangup(3_000, &caller),
            destroyed(3_010, &m1),
            destroyed(3_011, &caller),
        ];
        let done = feed(&mut Collector::new(), events);
        assert_eq!(done.len(), 1);
        assert_eq!(kinds(&done[0]), ["hangup"]);
        assert_eq!(done[0].answered_ms, None);
    }

    #[test]
    fn filter_steps_are_recorded() {
        let x = channel("x1", "PJSIP/acme-100-00000001", Some("L1"), "");
        let secretary = channel("s1", "PJSIP/acme-103-00000002", Some("L1"), "");
        let y = channel("y1", "PJSIP/acme-104-00000003", Some("L2"), "");
        let events = vec![
            created(0, &x),
            marker(10, &x, &[("kind", "screened"), ("extension", "102")]),
            created(20, &secretary),
            dial(30, &x, &secretary, "acme-103", ""),
            dial(2_000, &x, &secretary, "acme-103", "ANSWER"),
            hangup(8_000, &x),
            destroyed(8_010, &secretary),
            destroyed(8_011, &x),
            // Chiamata passata dalla segretaria 103 all'interno 102; un
            // marcatore senza interno si ignora.
            created(10_000, &y),
            marker(
                10_010,
                &y,
                &[
                    ("kind", "passed_by_secretary"),
                    ("extension", "102"),
                    ("secretary", "103"),
                ],
            ),
            marker(10_020, &y, &[("kind", "screened")]),
            hangup(12_000, &y),
            destroyed(12_010, &y),
        ];
        let done = feed(&mut Collector::new(), events);
        assert_eq!(done.len(), 2, "{done:#?}");
        let screened = &done[0];
        assert_eq!(kinds(screened), ["screened", "ring", "hangup"]);
        assert_eq!(step(screened, "screened").subject, "102");
        assert_eq!(screened.answered_by.as_deref(), Some("103"));
        let passed = &done[1];
        assert_eq!(kinds(passed), ["passed_by_secretary", "hangup"]);
        let passed_step = step(passed, "passed_by_secretary");
        assert_eq!(passed_step.subject, "102");
        assert_eq!(passed_step.from.as_deref(), Some("103"));
    }

    /// Il marcatore `dnd` dell'exten dell'interno apre il passo `dnd`
    /// (subject l'interno, esito `Success`); senza interno si ignora.
    #[test]
    fn dnd_marker_opens_step() {
        let x = channel("x1", "PJSIP/acme-100-00000001", Some("L1"), "");
        let events = vec![
            created(0, &x),
            marker(10, &x, &[("kind", "dnd"), ("extension", "101")]),
            marker(20, &x, &[("kind", "dnd")]),
            hangup(30, &x),
            destroyed(40, &x),
        ];
        let done = feed(&mut Collector::new(), events);
        assert_eq!(done.len(), 1, "{done:#?}");
        assert_eq!(kinds(&done[0]), ["dnd", "hangup"]);
        let dnd = step(&done[0], "dnd");
        assert_eq!(dnd.subject, "101");
        assert!(!dnd.subject_external);
        assert_eq!(dnd.outcome.as_deref(), Some("Success"));
        assert_eq!(dnd.at_ms, TEN + 10);
    }

    #[test]
    fn service_channels_are_not_legs() {
        let caller = channel(
            "p1",
            "PJSIP/acme-100-00000001",
            Some("L1"),
            "yggdrasil-services,page,acme,tutti",
        );
        let m1 = channel("ygg-pm-p1-1", "PJSIP/acme-101-00000002", Some("L1"), "");
        let events = vec![
            created(0, &caller),
            created(100, &m1),
            bridge(2_000, "ygg-page-p1", &caller),
            bridge(2_010, "ygg-page-p1", &m1),
            // Il telefono riaggancia per primo: non chiude lui la chiamata.
            hangup(5_000, &m1),
            destroyed(5_010, &m1),
            hangup(9_000, &caller),
            destroyed(9_010, &caller),
        ];
        let done = feed(&mut Collector::new(), events);
        assert_eq!(done.len(), 1, "{done:#?}");
        let call = &done[0];
        assert_eq!(call.channels.len(), 1);
        assert_eq!(call.channels[0].id, "p1");
        let closing = step(call, "hangup");
        assert_eq!(closing.subject, "chiamante");
        assert_eq!(closing.at_ms, TEN + 9_000);
        assert!(!call.steps.iter().any(|s| s.kind == "ring"));
    }

    /// Su Asterisk reale l'originate dei telefoni del paging produce anche
    /// gli eventi `Dial` (senza caller) verso il canale `ygg-pm-…`: nessuno
    /// squillo e nessuna risposta per loro (test di installazione, 16j).
    #[test]
    fn page_member_dials_are_not_rings() {
        let caller = channel(
            "p1",
            "PJSIP/acme-100-00000001",
            Some("L1"),
            "yggdrasil-services,page,acme,tutti",
        );
        let m1 = channel("ygg-pm-p1-1", "PJSIP/acme-101-00000002", Some("L1"), "");
        let originate = |offset_ms: i64, status: &str| {
            at(
                offset_ms,
                AriCallEvent::Dial {
                    caller: None,
                    peer: m1.clone(),
                    dialstring: "acme-101/sip:101@192.0.2.1:5060".to_string(),
                    dialstatus: status.to_string(),
                },
            )
        };
        let events = vec![
            created(0, &caller),
            created(100, &m1),
            originate(110, ""),
            originate(1_900, "ANSWER"),
            bridge(2_000, "ygg-page-p1", &caller),
            bridge(2_010, "ygg-page-p1", &m1),
            hangup(9_000, &caller),
            destroyed(9_010, &caller),
            hangup(9_020, &m1),
            destroyed(9_030, &m1),
        ];
        let done = feed(&mut Collector::new(), events);
        assert_eq!(done.len(), 1, "{done:#?}");
        let call = &done[0];
        assert_eq!(kinds(call), ["paging", "hangup"]);
        assert_eq!(call.answered_by, None);
        assert_eq!(call.outcome, OutcomeKind::Answered);
    }

    #[test]
    fn park_step_values_are_validated() {
        let a = channel("a1", "PJSIP/acme-100-00000001", Some("L1"), "");
        let events = vec![
            created(0, &a),
            varset(10, &a, PARK_STEP_VAR, "parked:auto"),
            varset(20, &a, PARK_STEP_VAR, "parked:auto:70x"),
            varset(30, &a, PARK_STEP_VAR, "altro:auto:701"),
            varset(40, &a, PARK_STEP_VAR, ""),
            destroyed(50, &a),
        ];
        let done = feed(&mut Collector::new(), events);
        assert_eq!(done.len(), 1);
        assert!(!kinds(&done[0]).contains(&"parked"));
        assert!(!kinds(&done[0]).contains(&"park_timeout"));
    }
}

/// Chiamate degli interni in Stasis (Fase 4, pezzo 4, spec §9): le gambe
/// `sys_dleg` del server, il bridge `ygg-call-*` e `YGG_SC_ORIGIN`.
#[cfg(test)]
mod stasis_tests {
    use serde_json::json;
    use yggdrasil_ari::{AriCallEvent, AriChannel, CallEvent, parse_call_event};
    use yggdrasil_telephony::config_gen::SC_ORIGIN_VAR;

    use super::*;

    /// Context accorciato da `context_name`: prefisso, `-`, 20 cifre di SHA-1.
    const HASH: &str = "0123456789abcdef0123";

    /// 2026-11-09T10:00:00+0100 in millisecondi Unix.
    const TEN: i64 = 1_794_214_800_000;

    const INTERNAL_STASIS: &str =
        include_str!("../../tests/fixtures/cdr/stasis/internal_answered-stasis.jsonl");

    fn channel(id: &str, name: &str, context: &str, exten: &str, app: &str) -> AriChannel {
        serde_json::from_value(json!({
            "id": id,
            "name": name,
            "state": "Up",
            "caller": {"name": "", "number": ""},
            "connected": {"name": "", "number": ""},
            "dialplan": {
                "context": context,
                "exten": exten,
                "priority": 1,
                "app_name": app,
                "app_data": ""
            },
            "creationtime": "2026-11-09T10:00:00.000+0100",
            "channelvars": {"CHANNEL(linkedid)": "10.1"}
        }))
        .expect("canale di prova")
    }

    fn at(offset_ms: i64, event: AriCallEvent) -> CallEvent {
        CallEvent::Event {
            at_ms: TEN + offset_ms,
            event,
        }
    }

    fn dial(
        offset_ms: i64,
        caller: Option<&AriChannel>,
        peer: &AriChannel,
        dialstring: &str,
        status: &str,
    ) -> CallEvent {
        at(
            offset_ms,
            AriCallEvent::Dial {
                caller: caller.cloned(),
                peer: peer.clone(),
                dialstring: dialstring.to_string(),
                dialstatus: status.to_string(),
            },
        )
    }

    fn destroyed(offset_ms: i64, channel: &AriChannel) -> CallEvent {
        at(
            offset_ms,
            AriCallEvent::ChannelDestroyed {
                channel: channel.clone(),
                cause: 16,
                cause_txt: "Normal Clearing".to_string(),
            },
        )
    }

    fn feed(events: Vec<CallEvent>) -> Vec<CompletedCall> {
        let mut collector = Collector::new();
        let mut done: Vec<CompletedCall> = events
            .into_iter()
            .flat_map(|event| collector.apply(event))
            .collect();
        done.extend(collector.shutdown());
        done
    }

    /// Il 200 compone il 153 (context `sys_internal`): la gamba del server
    /// chiama il telefono del 153 e la postazione 160 da lui occupata, e
    /// risponde la postazione. `origin_on`: il canale con `YGG_SC_ORIGIN`.
    fn desk_answers(origin_on: &str) -> CompletedCall {
        let caller = channel(
            "10.1",
            "PJSIP/acme-200-00000001",
            "tenant-acme-sys_dial",
            "s",
            "Stasis",
        );
        let leg1 = channel(
            "ygg-leg-10.1",
            "Local/10.1@tenant-acme-sys_dleg-00000001;1",
            "tenant-acme-sys_dleg",
            "10.1",
            "Stasis",
        );
        let leg2 = channel(
            "ygg-leg-10.1-2",
            "Local/10.1@tenant-acme-sys_dleg-00000001;2",
            "tenant-acme-sys_dleg",
            "10.1",
            "Dial",
        );
        let phone = channel(
            "10.4",
            "PJSIP/acme-153-00000002",
            "tenant-acme",
            "10.1",
            "AppDial",
        );
        let desk = channel(
            "10.5",
            "PJSIP/acme-160-00000003",
            "tenant-acme",
            "10.1",
            "AppDial",
        );
        let origin = [&caller, &phone]
            .into_iter()
            .find(|c| c.id == origin_on)
            .expect("canale dell'origine");
        // L'origine arriva quando tutti i canali sono già nella chiamata: se
        // non conta, non è perché il canale è ancora sconosciuto.
        let events = vec![
            at(0, AriCallEvent::ChannelCreated(caller.clone())),
            at(2, AriCallEvent::ChannelCreated(leg1.clone())),
            at(2, AriCallEvent::ChannelCreated(leg2.clone())),
            dial(3, None, &leg1, "10.1@tenant-acme-sys_dleg/n", ""),
            at(4, AriCallEvent::ChannelCreated(phone.clone())),
            at(4, AriCallEvent::ChannelCreated(desk.clone())),
            at(
                4,
                AriCallEvent::ChannelVarset {
                    channel: Some(origin.clone()),
                    variable: SC_ORIGIN_VAR.to_string(),
                    value: "tenant-acme-sys_internal,153".to_string(),
                },
            ),
            dial(5, Some(&leg2), &phone, "acme-153", ""),
            dial(5, Some(&leg2), &desk, "acme-160", ""),
            dial(2000, Some(&leg2), &desk, "", "ANSWER"),
            dial(2000, Some(&leg2), &phone, "", "CANCEL"),
            dial(2000, None, &leg1, "", "ANSWER"),
            destroyed(2001, &phone),
            destroyed(9000, &caller),
            destroyed(9001, &leg1),
            destroyed(9001, &leg2),
            destroyed(9002, &desk),
        ];
        let mut done = feed(events);
        assert_eq!(done.len(), 1, "{done:#?}");
        done.remove(0)
    }

    #[test]
    fn dleg_is_app_leg() {
        let hashed = |n: u8| format!("Local/1796835110.0@tenant-acme-sys_dleg-{HASH}-00000001;{n}");
        let (hashed1, hashed2) = (hashed(1), hashed(2));
        for leg in [
            "Local/1796835110.0@tenant-acme-sys_dleg-00000000;1",
            "Local/1796835110.0@tenant-acme-sys_dleg-00000000;2",
            "Local/1796835110.0@tenant-acme-due-sys_dleg-00000000;2",
            hashed1.as_str(),
            hashed2.as_str(),
        ] {
            assert!(is_app_leg(leg), "{leg}");
            assert!(!is_external_leg(leg), "{leg}");
            assert!(!is_mobile_leg(leg), "{leg}");
        }
    }

    /// Il bridge `ygg-call-*` del server non è un trasferimento né un
    /// parcheggio, e le gambe non sono squilli né parti della chiamata.
    #[test]
    fn server_bridge_not_a_step() {
        let done = feed(
            INTERNAL_STASIS
                .lines()
                .filter(|line| !line.trim().is_empty())
                .filter_map(parse_call_event)
                .collect(),
        );
        assert_eq!(done.len(), 1, "{done:#?}");
        let call = &done[0];
        let kinds: Vec<(&str, &str)> = call
            .steps
            .iter()
            .map(|s| (s.kind.as_str(), s.subject.as_str()))
            .collect();
        assert_eq!(kinds, [("ring", "101"), ("hangup", "chiamante")]);
        assert_eq!(call.answered_by.as_deref(), Some("101"));
        assert!(
            call.channels.iter().all(|c| !c.name.contains("sys_dleg")),
            "{:?}",
            call.channels
        );
    }

    #[test]
    fn origin_slug_must_match_leg() {
        let leg = "Local/10.1@tenant-acme-sys_dleg-00000001;2";
        let hashed = format!("Local/10.1@tenant-acme-sys_dleg-{HASH}-00000001;2");
        let leg_due = "Local/10.1@tenant-acme-due-sys_dleg-00000001;2";
        let hashed_origin = format!("tenant-acme-rg_vendite-{HASH},153");
        for (value, leg, expected) in [
            ("tenant-acme-sys_internal,153", leg, Some("153")),
            ("tenant-acme,101", leg, Some("101")),
            ("tenant-acme-sys_internal,153", hashed.as_str(), Some("153")),
            (hashed_origin.as_str(), leg, Some("153")),
            ("tenant-acme-due-sys_internal,153", leg, None),
            ("tenant-acme-due,153", leg, None),
            ("tenant-acme2,153", leg, None),
            ("tenant-altro,153", leg, None),
            ("tenant-acme-due-sys_internal,153", leg_due, Some("153")),
            ("tenant-acme-sys_internal,153", leg_due, None),
            ("tenant-acme-sys_internal,s", leg, None),
            ("tenant-acme-sys_internal", leg, None),
            ("tenant-acme,153", "PJSIP/acme-100-00000001", None),
        ] {
            assert_eq!(
                origin_extension(value, leg).as_deref(),
                expected,
                "{value} {leg}"
            );
        }
    }

    /// Le origini passano con i canali quando due chiamate si uniscono.
    #[test]
    fn merge_keeps_origins() {
        let phone = |id: &str, name: &str| -> AriChannel {
            serde_json::from_value(json!({
                "id": id,
                "name": name,
                "state": "Up",
                "caller": {"name": "", "number": ""},
                "connected": {"name": "", "number": ""},
                "dialplan": {
                    "context": "tenant-acme-sys_dial",
                    "exten": "s",
                    "priority": 1,
                    "app_name": "Stasis",
                    "app_data": ""
                },
                "creationtime": "2026-11-09T10:00:00.000+0100",
                "channelvars": {"CHANNEL(linkedid)": id}
            }))
            .expect("canale di prova")
        };
        let caller = phone("20.1", "PJSIP/acme-200-00000001");
        let other = phone("30.1", "PJSIP/acme-201-00000002");
        let mut collector = Collector::new();
        for event in [
            at(0, AriCallEvent::ChannelCreated(other.clone())),
            at(1, AriCallEvent::ChannelCreated(caller.clone())),
            at(
                2,
                AriCallEvent::ChannelVarset {
                    channel: Some(caller.clone()),
                    variable: SC_ORIGIN_VAR.to_string(),
                    value: "tenant-acme-sys_internal,153".to_string(),
                },
            ),
        ] {
            assert!(collector.apply(event).is_empty());
        }
        collector.merge("30.1", "20.1", false);
        assert_eq!(collector.call_of_channel("20.1"), Some("30.1"));
        assert_eq!(
            collector.calls["30.1"]
                .origins
                .get("20.1")
                .map(String::as_str),
            Some("tenant-acme-sys_internal,153")
        );
    }

    /// Un `Dial` classico dietro la subroutine `sys_dial` (ripiego,
    /// `Local` che salta a `plain`), come lo produce il dialplan del Task 2:
    /// chi chiama nasce in `origin` (`context`, `exten`), il `Gosub` scrive
    /// `LOCAL(ARG4)` e `LOCAL(ARG5)` con il canale già in `sys_dial`, e il
    /// `Dial` parte da `sys_dial`, exten `s`. Chiama i telefoni dell'interno
    /// `exten` (con il cellulare, se `mobile`) e la postazione 160 da lui
    /// occupata, che risponde. `subroutine = false`: lo stesso `Dial` prima
    /// del pezzo 4, dal context d'origine.
    fn desk_behind_subroutine(
        caller_name: &str,
        origin: (&str, &str),
        mobile: bool,
        subroutine: bool,
    ) -> CompletedCall {
        let (context, exten) = origin;
        let created = channel("20.1", caller_name, context, exten, "");
        let at_gosub = channel("20.1", caller_name, "tenant-acme-sys_dial", "s", "Gosub");
        let dialing = if subroutine {
            channel("20.1", caller_name, "tenant-acme-sys_dial", "s", "Dial")
        } else {
            channel("20.1", caller_name, context, exten, "Dial")
        };
        let phone = channel(
            "20.4",
            &format!("PJSIP/acme-{exten}-00000002"),
            "tenant-acme",
            "s",
            "AppDial",
        );
        let desk = channel(
            "20.5",
            "PJSIP/acme-160-00000003",
            "tenant-acme",
            "s",
            "AppDial",
        );
        let cell = channel(
            "20.6",
            &format!("Local/3331234567@tenant-acme-mob_{exten}-00000004;1"),
            &format!("tenant-acme-mob_{exten}"),
            "3331234567",
            "",
        );
        let arg = |n: u8, value: &str| {
            at(
                1,
                AriCallEvent::ChannelVarset {
                    channel: Some(at_gosub.clone()),
                    variable: format!("LOCAL(ARG{n})"),
                    value: value.to_string(),
                },
            )
        };
        let mut events = vec![at(0, AriCallEvent::ChannelCreated(created.clone()))];
        if subroutine {
            events.extend([
                arg(1, &format!("PJSIP/acme-{exten}&PJSIP/acme-160")),
                arg(2, "20"),
                arg(3, ""),
                arg(4, context),
                arg(5, exten),
            ]);
        }
        events.extend([
            at(2, AriCallEvent::ChannelCreated(phone.clone())),
            at(2, AriCallEvent::ChannelCreated(desk.clone())),
            dial(3, Some(&dialing), &phone, &format!("acme-{exten}"), ""),
            dial(3, Some(&dialing), &desk, "acme-160", ""),
        ]);
        if mobile {
            events.extend([
                at(2, AriCallEvent::ChannelCreated(cell.clone())),
                dial(
                    3,
                    Some(&dialing),
                    &cell,
                    &format!("3331234567@tenant-acme-mob_{exten}"),
                    "",
                ),
                dial(2000, Some(&dialing), &cell, "", "CANCEL"),
                destroyed(2001, &cell),
            ]);
        }
        events.extend([
            dial(2000, Some(&dialing), &desk, "", "ANSWER"),
            dial(2000, Some(&dialing), &phone, "", "CANCEL"),
            destroyed(2001, &phone),
            destroyed(9000, &created),
            destroyed(9001, &desk),
        ]);
        let mut done = feed(events);
        assert_eq!(done.len(), 1, "{done:#?}");
        done.remove(0)
    }

    /// (a) Ripiego classico verso un interno: `sys_dial` salta a `plain`.
    #[test]
    fn classic_fallback_behind_subroutine_keeps_dialed_extension() {
        for subroutine in [false, true] {
            let call = desk_behind_subroutine(
                "PJSIP/acme-200-00000001",
                ("tenant-acme", "101"),
                false,
                subroutine,
            );
            assert_eq!(call.answered_by.as_deref(), Some("101"), "{subroutine}");
        }
    }

    /// (b) Operatore di coda: il `Local/{interno}@…-sys_agent` passa da
    /// `sys_dial` e va a `plain` senza `YGG_SC_ORIGIN`.
    #[test]
    fn queue_agent_behind_subroutine_keeps_dialed_extension() {
        for subroutine in [false, true] {
            let call = desk_behind_subroutine(
                "Local/100@tenant-acme-sys_agent-00000001;2",
                ("tenant-acme-sys_agent", "100"),
                false,
                subroutine,
            );
            assert_eq!(call.answered_by.as_deref(), Some("100"), "{subroutine}");
        }
    }

    /// (c) Interno con il cellulare nello stesso `Dial`, e ritorno a chi ha
    /// parcheggiato (`Local/{interno}@…-sys_svcring`).
    #[test]
    fn mobile_and_park_return_behind_subroutine_keep_dialed_extension() {
        for subroutine in [false, true] {
            let call = desk_behind_subroutine(
                "PJSIP/acme-200-00000001",
                ("tenant-acme-sys_internal", "101"),
                true,
                subroutine,
            );
            assert_eq!(call.answered_by.as_deref(), Some("101"), "{subroutine}");
            let call = desk_behind_subroutine(
                "Local/101@tenant-acme-sys_svcring-00000001;2",
                ("tenant-acme-sys_svcring", "101"),
                false,
                subroutine,
            );
            assert_eq!(call.answered_by.as_deref(), Some("101"), "{subroutine}");
        }
    }

    /// Gli argomenti di un altro `Gosub` (non `sys_dial`) non contano.
    #[test]
    fn args_of_other_subroutines_ignored() {
        let caller = channel(
            "30.1",
            "PJSIP/acme-200-00000001",
            "tenant-acme-rec_sub",
            "s",
            "Gosub",
        );
        let mut collector = Collector::new();
        collector.apply(at(0, AriCallEvent::ChannelCreated(caller.clone())));
        for (n, value) in [(4, "tenant-acme"), (5, "101")] {
            collector.apply(at(
                1,
                AriCallEvent::ChannelVarset {
                    channel: Some(caller.clone()),
                    variable: format!("LOCAL(ARG{n})"),
                    value: value.to_string(),
                },
            ));
        }
        let key = collector
            .call_of_channel("30.1")
            .expect("chiamata")
            .to_string();
        assert!(collector.calls[&key].gosub_origins.is_empty());
    }

    #[test]
    fn dialed_extension_from_origin() {
        assert_eq!(desk_answers("10.1").answered_by.as_deref(), Some("153"));
    }

    /// `YGG_SC_ORIGIN` di un canale che non è chi chiama della gamba (l'exten
    /// della gamba è l'`uniqueid` di chi chiama) non conta.
    #[test]
    fn origin_of_other_channel_ignored() {
        assert_eq!(desk_answers("10.4").answered_by.as_deref(), Some("160"));
    }
}

/// Comandi sulle chiamate (Fase 4, pezzo 5, spec §10.3): gambe del
/// click-to-call e dei comandi, squillo dell'interno del click-to-call e
/// bridge d'attesa.
#[cfg(test)]
mod command_tests {
    use serde_json::json;
    use yggdrasil_ari::{AriCallEvent, AriChannel, CallEvent, parse_call_event};

    use super::*;

    /// Context accorciato da `context_name`: prefisso, `-`, 20 cifre di SHA-1.
    const HASH: &str = "0123456789abcdef0123";

    /// 2026-12-10T10:00:00+0100 in millisecondi Unix.
    const TEN: i64 = 1_796_893_200_000;

    const C2C_INTERNAL: &str =
        include_str!("../../tests/fixtures/cdr/commands/c2c_internal_answered.jsonl");
    const HOLD_RESUME: &str =
        include_str!("../../tests/fixtures/cdr/commands/api_hold_resume.jsonl");
    const BLIND_BY_CALLEE: &str =
        include_str!("../../tests/fixtures/cdr/commands/api_blind_by_callee.jsonl");
    const BLIND_BY_CALLER: &str =
        include_str!("../../tests/fixtures/cdr/commands/api_blind_by_caller.jsonl");
    const ATTENDED_COMPLETE: &str =
        include_str!("../../tests/fixtures/cdr/commands/api_attended_complete.jsonl");

    fn channel(id: &str, name: &str, context: &str, exten: &str, app: &str) -> AriChannel {
        serde_json::from_value(json!({
            "id": id,
            "name": name,
            "state": "Up",
            "caller": {"name": "", "number": ""},
            "connected": {"name": "", "number": ""},
            "dialplan": {
                "context": context,
                "exten": exten,
                "priority": 1,
                "app_name": app,
                "app_data": ""
            },
            "creationtime": "2026-12-10T10:00:00.000+0100",
            "channelvars": {"CHANNEL(linkedid)": "20.1"}
        }))
        .expect("canale di prova")
    }

    fn at(offset_ms: i64, event: AriCallEvent) -> CallEvent {
        CallEvent::Event {
            at_ms: TEN + offset_ms,
            event,
        }
    }

    fn dial(
        offset_ms: i64,
        caller: Option<&AriChannel>,
        peer: &AriChannel,
        status: &str,
    ) -> CallEvent {
        at(
            offset_ms,
            AriCallEvent::Dial {
                caller: caller.cloned(),
                peer: peer.clone(),
                dialstring: String::new(),
                dialstatus: status.to_string(),
            },
        )
    }

    fn varset(offset_ms: i64, channel: &AriChannel, variable: &str, value: &str) -> CallEvent {
        at(
            offset_ms,
            AriCallEvent::ChannelVarset {
                channel: Some(channel.clone()),
                variable: variable.to_string(),
                value: value.to_string(),
            },
        )
    }

    fn destroyed(offset_ms: i64, channel: &AriChannel) -> CallEvent {
        at(
            offset_ms,
            AriCallEvent::ChannelDestroyed {
                channel: channel.clone(),
                cause: 16,
                cause_txt: "Normal Clearing".to_string(),
            },
        )
    }

    fn feed(events: Vec<CallEvent>) -> CompletedCall {
        let mut collector = Collector::new();
        let mut done: Vec<CompletedCall> = events
            .into_iter()
            .flat_map(|event| collector.apply(event))
            .collect();
        done.extend(collector.shutdown());
        assert_eq!(done.len(), 1, "{done:#?}");
        done.remove(0)
    }

    fn fixture(text: &str) -> CompletedCall {
        feed(
            text.lines()
                .filter(|line| !line.trim().is_empty())
                .filter_map(parse_call_event)
                .collect(),
        )
    }

    fn path(call: &CompletedCall) -> Vec<(&str, &str)> {
        call.steps
            .iter()
            .map(|s| (s.kind.as_str(), s.subject.as_str()))
            .collect()
    }

    #[test]
    fn c2c_legs_are_app_legs() {
        let mut legs = Vec::new();
        for app in [
            "sys_c2cring",
            "sys_cmd_101",
            "sys_cmdtr_101",
            "sys_cmdas_101",
        ] {
            for n in [1, 2] {
                legs.push(format!("Local/102@tenant-acme-{app}-00000001;{n}"));
                legs.push(format!("Local/102@tenant-acme-due-{app}-00000001;{n}"));
                legs.push(format!("Local/102@tenant-acme-{app}-{HASH}-00000001;{n}"));
            }
        }
        for leg in &legs {
            assert!(is_app_leg(leg), "{leg}");
            assert!(!is_external_leg(leg), "{leg}");
            assert!(!is_mobile_leg(leg), "{leg}");
            assert!(!is_server_leg(leg), "{leg}");
        }
        // Le gambe dei comandi sono canali di servizio; quella d'anello no:
        // il suo `;1` è il primo canale, al posto del telefono di `A`.
        assert!(is_command_leg(
            "Local/102@tenant-acme-sys_cmdas_101-00000001;1"
        ));
        assert!(!is_command_leg(
            "Local/100@tenant-acme-sys_c2cring-00000001;1"
        ));
        assert!(is_c2c_ring_leg(&format!(
            "Local/100@tenant-acme-sys_c2cring-{HASH}-00000001;2"
        )));
        // Senza interno nel context non è una gamba dei comandi.
        for name in [
            "Local/102@tenant-acme-sys_cmd_-00000001;1",
            "Local/102@tenant-acme-sys_cmdtr_-00000001;1",
            "PJSIP/acme-sys_cmd_101-00000001",
        ] {
            assert!(!is_command_leg(name), "{name}");
        }
        assert_eq!(
            c2c_extension("Local/100@tenant-acme-sys_c2cring-00000001;1"),
            Some("100")
        );
        assert_eq!(
            c2c_extension("Local/100@tenant-acme-sys_cmdas_100-00000001;1"),
            None
        );
    }

    /// Il `Dial` del `;2` di una gamba dei comandi è uno squillo della
    /// chiamata, con chi risponde; la gamba non è un canale del record.
    #[test]
    fn cmd_leg_dial_is_call_dial() {
        let caller = channel(
            "20.1",
            "PJSIP/acme-100-00000001",
            "tenant-acme-sys_dial",
            "s",
            "Stasis",
        );
        let leg1 = channel(
            "ygg-cns-20.1-1",
            "Local/102@tenant-acme-sys_cmdtr_101-00000001;1",
            "tenant-acme-sys_cmdtr_101",
            "102",
            "Stasis",
        );
        let leg2 = channel(
            "ygg-cns-20.1-1-2",
            "Local/102@tenant-acme-sys_cmdtr_101-00000001;2",
            "tenant-acme-sys_dial",
            "s",
            "Dial",
        );
        let phone = channel(
            "20.4",
            "PJSIP/acme-102-00000002",
            "tenant-acme",
            "s",
            "AppDial",
        );
        let call = feed(vec![
            at(0, AriCallEvent::ChannelCreated(caller.clone())),
            at(2, AriCallEvent::ChannelCreated(leg1.clone())),
            at(2, AriCallEvent::ChannelCreated(leg2.clone())),
            dial(3, None, &leg1, ""),
            varset(3, &leg2, "LOCAL(ARG4)", "tenant-acme-sys_cmd_101"),
            varset(3, &leg2, "LOCAL(ARG5)", "102"),
            at(4, AriCallEvent::ChannelCreated(phone.clone())),
            dial(4, Some(&leg2), &phone, ""),
            dial(1000, Some(&leg2), &phone, "ANSWER"),
            dial(1000, None, &leg1, "ANSWER"),
            destroyed(5000, &caller),
            destroyed(5001, &leg1),
            destroyed(5001, &leg2),
            destroyed(5002, &phone),
        ]);
        assert_eq!(path(&call), [("ring", "102"), ("hangup", "chiamante")]);
        assert_eq!(call.steps[0].outcome.as_deref(), Some("risposto"));
        assert_eq!(call.answered_by.as_deref(), Some("102"));
        assert_eq!(call.outcome, OutcomeKind::Answered);
        assert!(
            call.channels.iter().all(|c| !c.name.contains("sys_cmd")),
            "{:?}",
            call.channels
        );
    }

    /// Lo squillo di `A` dalla gamba d'anello è il passo `click_to_call`:
    /// né un `ring` né una risposta; `A` chiama `D`.
    #[test]
    fn c2c_ring_is_not_a_ring_step() {
        let call = fixture(C2C_INTERNAL);
        assert_eq!(
            path(&call),
            [
                ("click_to_call", "100"),
                ("ring", "101"),
                ("hangup", "chiamante")
            ]
        );
        assert_eq!(call.steps[0].outcome.as_deref(), Some("risposto"));
        assert!(!call.steps[0].subject_external);
        assert_eq!(call.answered_by.as_deref(), Some("101"));
        assert_eq!(call.caller_number, "100");
        assert_eq!(call.callee_number, "101");
        assert_eq!(call.direction, Direction::Internal);
        // Risposta della chiamata alla risposta di `D`, non di `A`.
        let ring = &call.steps[1];
        assert_eq!(
            call.answered_ms,
            Some(ring.at_ms + ring.duration_ms.unwrap_or(0))
        );
    }

    /// Il bridge d'attesa `ygg-hold-*` e i marcatori `api_hold`/`api_resume`
    /// non sono passi: il record è quello della chiamata senza attesa.
    #[test]
    fn hold_bridge_not_a_step() {
        let call = fixture(HOLD_RESUME);
        assert_eq!(path(&call), [("ring", "101"), ("hangup", "chiamante")]);
        assert_eq!(call.answered_by.as_deref(), Some("101"));
        assert_eq!(call.outcome, OutcomeKind::Answered);
        assert!(HOLD_RESUME.contains("ygg-hold-"));
        assert!(HOLD_RESUME.contains("api_hold"));
    }

    /// Eventi della fixture con il marcatore `api_transfer` spostato subito
    /// prima del `dial` di ARI verso la gamba di consultazione, con il suo
    /// istante: l'ordine del server (marcatore dopo la creazione della
    /// consultazione, prima del `dial`).
    fn marker_before_consult(text: &str) -> Vec<CallEvent> {
        let mut lines: Vec<serde_json::Value> = text
            .lines()
            .filter(|line| !line.trim().is_empty())
            .map(|line| serde_json::from_str(line).expect("riga della fixture"))
            .collect();
        let marker = lines
            .iter()
            .position(|e| e["userevent"]["kind"] == "api_transfer")
            .expect("marcatore api_transfer");
        let mut marker = lines.remove(marker);
        let consult = lines
            .iter()
            .position(|e| {
                e["type"] == "Dial"
                    && e["caller"].is_null()
                    && e["peer"]["id"]
                        .as_str()
                        .is_some_and(|id| id.starts_with("ygg-cns-"))
            })
            .expect("dial della consultazione");
        marker["timestamp"] = lines[consult]["timestamp"].clone();
        lines.insert(consult, marker);
        lines
            .iter()
            .filter_map(|e| parse_call_event(&e.to_string()))
            .collect()
    }

    /// Il marcatore `api_transfer` prima del `Dial` della consultazione: il
    /// passo `transfer` precede lo squillo della destinazione, come dal
    /// telefono, e il record non cambia altrimenti.
    #[test]
    fn api_transfer_before_consult_dial() {
        for (text, from, detail) in [
            (BLIND_BY_CALLEE, "101", "cieco"),
            (BLIND_BY_CALLER, "100", "cieco"),
            (ATTENDED_COMPLETE, "101", "con consultazione"),
        ] {
            let moved = feed(marker_before_consult(text));
            let order: Vec<(&str, &str)> = path(&moved)
                .into_iter()
                .filter(|(kind, _)| *kind != "hangup")
                .collect();
            assert_eq!(
                order,
                [("ring", "101"), ("transfer", "102"), ("ring", "102")],
                "{from} {detail}"
            );
            let transfer = &moved.steps[1];
            assert_eq!(transfer.from.as_deref(), Some(from));
            assert_eq!(transfer.detail.as_deref(), Some(detail));
            let original = fixture(text);
            let transfer_of = |call: &CompletedCall| {
                call.steps.iter().find(|s| s.kind == "transfer").map(|s| {
                    (
                        s.subject.clone(),
                        s.from.clone(),
                        s.detail.clone(),
                        s.outcome.clone(),
                    )
                })
            };
            assert_eq!(transfer_of(&moved), transfer_of(&original));
            assert_eq!(
                (
                    moved.caller_number.as_str(),
                    moved.callee_number.as_str(),
                    moved.outcome
                ),
                (
                    original.caller_number.as_str(),
                    original.callee_number.as_str(),
                    original.outcome
                )
            );
            assert_eq!(moved.answered_by, original.answered_by);
            assert_eq!(path(&moved).last(), path(&original).last());
        }
    }
}
