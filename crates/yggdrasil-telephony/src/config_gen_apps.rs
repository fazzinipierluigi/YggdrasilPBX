//! Applicazioni di chiamata nel dialplan (Fase 2, pezzo 3): destinazioni,
//! IVR, ring group, audio e riaggancio, uscite esterne con la classe e
//! limite dei salti. Modulo figlio di `config_gen` (file a sé per la
//! dimensione di `config_gen.rs`), con accesso ai suoi aiuti privati.
//!
//! Nomi generati, con le regole anti-collisione di `config_gen` (lo slug non
//! contiene `_`, gli identificatori non contengono `-`, i nomi lunghi sono
//! accorciati con l'hash da [`context_name`]):
//! - `tenant-{slug}-ivr_{nome}`: IVR, exten `s`, le opzioni, i numeri della
//!   composizione diretta, `t` (nessuna scelta) e `i` (scelta non valida);
//! - `tenant-{slug}-rg_{nome}`: ring group, exten `s` e un exten `m{n}` per
//!   membro, chiamato con un canale `Local`; `tenant-{slug}-rga_{nome}`:
//!   subroutine eseguita sul canale che risponde (opzione `U()` di `Dial`,
//!   che entra sempre nell'exten `s`): conferma «premi 1» dei membri
//!   esterni, passaggio di chi ha risposto e, per `memory`, la chiave AstDB
//!   `ygg/{slug}/rg/{nome}` con la posizione del membro;
//! - `tenant-{slug}-snd_{nome}`: audio della libreria e riaggancio;
//! - `tenant-{slug}-sys_hangup`: riaggancio;
//! - `tenant-{slug}-ext_out`: uscite esterne, un exten per numero esterno
//!   citato. La classe arriva in `YGG_XCLASS` (scritta con `__`, così passa
//!   anche ai canali `Local` dei membri dei ring group): l'exten salta al
//!   context della classe solo se una delle sue rotte accetta il numero
//!   (deciso qui, con le rotte generate), altrimenti chiude con il passaggio
//!   `kind: external,status: refused` senza alcun `Dial`. Il valore `*` vale
//!   «tutte le rotte» (un interno senza classe, per il follow-me);
//! - `tenant-{slug}-q_{numero}`: coda (exten `s`) con le sue uscite;
//!   `tenant-{slug}-sys_agent`: un exten per interno, il canale `Local` con
//!   cui la coda fa squillare tutti i telefoni dell'operatore, senza
//!   cellulare né follow-me;
//! - `tenant-{slug}-qa_{numero}`, `-sys_qall`, `-sys_qpause`, `-sys_fm`,
//!   `-sys_rec`, `-sys_codes`: codici `*45`+coda, `*45`, `*46`, `*21`, `*77`
//!   (vedi [`AppTargets::service_codes`]);
//! - `tenant-{slug}-fm_{interno}` e `tenant-{slug}-fma_{interno}`: follow-me
//!   e subroutine sul canale che risponde, con la chiave AstDB
//!   `ygg/{slug}/followme/{interno}` (`1` attivo, `0` spento; assente = vale la
//!   copia scritta nel dialplan; si scrive `0` e non si cancella, perché la
//!   semina tocca solo le chiavi che mancano);
//! - `ygg-queue` e `ygg-followme`: context di controllo per `yggdrasil` via
//!   ARI, come `ygg-astdb`.
//!
//! Marcatori `UserEvent(YggStep,…)` letti dal registro chiamate, con nome e
//! numero dell'elemento (il numero è vuoto se l'elemento non lo ha):
//! - `kind: ivr,ivr: {nome},number: {numero},result: enter`; poi
//!   `result: choice,key: {tasto}` o `result: direct,key: {cifre}` (scelte
//!   di chi chiama), `result: no_input`, `result: invalid`, ognuno con
//!   `destination: {tipo},target: {numero o nome}`;
//! - `kind: ring_group,ring_group: {nome},number: {numero},result: enter`,
//!   `result: answered,member: {interno o numero}`, `result: no_answer` con
//!   la destinazione;
//! - `kind: queue,queue: {numero},name: {nome}` all'ingresso (Ruling 2) e
//!   `kind: queue_exit,queue: {numero},name: {nome},reason: {timeout|full|no_agents},destination: {tipo},target: {numero o nome}`;
//! - `kind: follow_me,extension: {interno},result: enter`, poi
//!   `result: step,step: {n},destination: {tipo},target: {numero}`,
//!   `result: answered,step: {n}` (0 = i telefoni dell'interno),
//!   `result: no_answer`;
//! - `kind: sound,sound: {nome}`; `kind: hangup`;
//! - `kind: external,number: {numero},class: {classe},route: {rotta},status: ok`
//!   o `…,class: {classe},status: refused`;
//! - `kind: hop_limit,element: {ivr|ring_group|queue|follow_me},name: {nome},number: {numero},hops: 20`.
//!
//! Salti: `YGG_HOPS` cresce all'ingresso di ogni IVR, ring group, coda e
//! follow-me; oltre
//! [`MAX_HOPS`] la chiamata si chiude con `kind: hop_limit`. Ogni scelta
//! DTMF (opzione o composizione diretta) lo azzera (Ruling 4): solo i giri
//! che non aspettano un tasto chiudono la chiamata.
//!
//! Riferimenti spariti (documenti modificati a mano, cancellazioni non
//! controllate): un'opzione verso un elemento inesistente è tolta (il tasto
//! diventa non valido), «nessuna scelta», «non valida» e «nessuna risposta»
//! verso un elemento inesistente riagganciano; sempre con un `warn`.

use super::{
    DIAL_HANGUP, RoutePlan, WEB_DIAL, allowed_routes, contacts_steps, context_name,
    desk_check_steps, desk_steps, dial_step, dialplan_name, exten_block, exten_block_into,
    pattern_matches, web_dial_steps,
};
use crate::actuator::Actuator;
use crate::astdb;
use crate::conference::ConferenceRoom;
use crate::config_gen_actuators::{DEFAULT_ERROR_SOUND, ERR_EXTEN};
use crate::dynamic_route::DynamicRoute;
use crate::extension::{Extension, MobileMode};
use crate::follow_me::{FollowMe, INITIAL_RING_RANGE, STEP_RING_RANGE, validate_follow_me};
use crate::ivr::{IVR_ATTEMPTS_RANGE, IVR_OPTION_KEYS, IVR_REPEATS_RANGE, IVR_TIMEOUT_RANGE, Ivr};
use crate::queue::{
    AGENT_RING_RANGE, ANNOUNCE_EVERY_RANGE, MAX_LEN_RANGE, MAX_WAIT_RANGE, MIN_ANNOUNCE_EVERY_S,
    MusicOnHold, Queue, RETRY_RANGE, WRAPUP_RANGE,
};
use crate::ring_group::{RING_SECONDS_RANGE, RingGroup, RingMember, RingStrategy};
use crate::route::{Destination, DestinationKind, OutboundRoute, validate_destination};
use crate::settings::SystemLanguage;
use crate::sound::{Sound, SoundOrigin, sound_dir};
use crate::trunk::Trunk;
use crate::validation::{
    validate_caller_id, validate_cid_prefix, validate_external_number, validate_identifier,
};
use crate::voicemail::{Greeting, VoicemailBox};
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fmt::Write;
use std::path::Path;

/// Salti automatici (IVR, ring group) ammessi in una chiamata.
pub(super) const MAX_HOPS: u32 = 20;
/// Azzera la rete di sicurezza del canale: primo passo di ogni `g…` e di `err`.
const RESET_TIMEOUT: &str = "Set(TIMEOUT(absolute)=0)";
/// Audio di sistema per la scelta non valida se l'IVR non ne ha uno: «That
/// option is invalid. Please try again» (i core sounds non hanno
/// `option-is-invalid`, che sta negli extra sounds).
pub(super) const SYSTEM_INVALID_SOUND: &str = "pm-invalid-option";
/// Audio di sistema della conferma: «premere 1 per accettare questa chiamata,
/// o 2 per rifiutarla».
pub(super) const CONFIRM_SOUND: &str = "followme/options";
/// Attesa fra le cifre della composizione diretta (secondi).
const DIGIT_TIMEOUT_S: u8 = 2;
/// `YGG_XCLASS` per un'uscita con tutte le rotte.
const ALL_ROUTES: &str = "*";
/// Audio di sistema dei codici: operatore entrato e uscito, pausa e ripresa,
/// follow-me acceso e spento, richiesta non permessa. Presenti in `it` ed
/// `en` nel tarball di Asterisk.
const AGENT_IN_SOUND: &str = "agent-loginok";
const AGENT_OUT_SOUND: &str = "agent-loggedoff";
const PAUSED_SOUND: &str = "disabled";
const RESUMED_SOUND: &str = "enabled";
pub(super) const FOLLOW_ME_ON_SOUND: &str = "activated";
pub(super) const FOLLOW_ME_OFF_SOUND: &str = "de-activated";
pub(super) const DENIED_SOUND: &str = "ss-noservice";
/// Secondi in più del `Dial` del follow-me per la conferma di un passo
/// esterno: due ascolti di `followme/options` (circa 4 s) con 5 s per il tasto.
const CONFIRM_MARGIN_S: u32 = 30;
/// Applicazione ARI della registrazione dal telefono (`*77`).
pub const RECORD_APP: &str = "yggdrasil-record";

pub(super) fn ivr_context(slug: &str, name: &str) -> String {
    context_name(format!("tenant-{slug}-ivr_{name}"))
}

pub(super) fn ring_group_context(slug: &str, name: &str) -> String {
    context_name(format!("tenant-{slug}-rg_{name}"))
}

fn answer_context(slug: &str, name: &str) -> String {
    context_name(format!("tenant-{slug}-rga_{name}"))
}

fn sound_context(slug: &str, name: &str) -> String {
    context_name(format!("tenant-{slug}-snd_{name}"))
}

fn hangup_context(slug: &str) -> String {
    format!("tenant-{slug}-sys_hangup")
}

pub(super) fn external_context(slug: &str) -> String {
    format!("tenant-{slug}-ext_out")
}

pub(super) fn queue_context(slug: &str, number: &str) -> String {
    context_name(format!("tenant-{slug}-q_{number}"))
}

fn queue_agents_context(slug: &str, number: &str) -> String {
    context_name(format!("tenant-{slug}-qa_{number}"))
}

fn follow_me_context(slug: &str, number: &str) -> String {
    context_name(format!("tenant-{slug}-fm_{number}"))
}

fn follow_me_answer_context(slug: &str, number: &str) -> String {
    context_name(format!("tenant-{slug}-fma_{number}"))
}

/// Interfaccia di un operatore in coda: un canale `Local` nel context
/// `sys_agent`, che fa squillare tutti i suoi telefoni. `/n` tiene il canale
/// fra coda e telefono, così la coda vede la risposta del telefono.
fn agent_interface(slug: &str, extension: &str) -> String {
    format!("Local/{extension}@tenant-{slug}-sys_agent/n")
}

/// `state_interface` dell'operatore: l'hint del suo exten in `sys_agent`.
/// Il valore, salvato nei membri persistenti, non cambia con la postazione.
/// L'hint unisce il suo endpoint e [`desk_device`]: raggiungibile se lo è
/// almeno uno dei due (provato su Asterisk 22.11).
fn agent_state(slug: &str, extension: &str) -> String {
    format!("hint:{extension}@tenant-{slug}-sys_agent")
}

/// Device `Custom:` che dice se la postazione occupata dall'interno è
/// raggiungibile. Lo slug non contiene `_` né gli interni `-`: un nome per
/// tenant e interno. `extension` può essere una variabile del dialplan.
pub(super) fn desk_device(slug: &str, extension: &str) -> String {
    format!("Custom:yggat-{slug}-{extension}")
}

/// Chiave AstDB della pausa di un operatore in una coda. Asterisk conserva
/// la pausa dei soli membri dinamici: per i fissi si perde al riavvio
/// (provato su 22.11) e torna da qui.
fn pause_key(slug: &str, queue: &str, extension: &str) -> String {
    astdb::key(&astdb::family_qpause(slug, queue), extension)
}

/// Chiave AstDB del follow-me dell'interno (`1` attivo, `0` spento).
fn followme_key(slug: &str, number: &str) -> String {
    astdb::key(&astdb::family_followme(slug), number)
}

/// Chiave AstDB dell'ultimo membro che ha risposto nel ring group `name`.
fn rg_key(slug: &str, name: &str) -> String {
    astdb::key(&astdb::family_rg(slug), name)
}

/// `AddQueueMember` dell'operatore con il suo [`agent_state`]: un operatore
/// al telefono non squilla (`ringinuse = no`).
fn add_member(slug: &str, queue: &str, extension: &str) -> String {
    format!(
        "AddQueueMember({slug}-{queue},{},0,,{extension},{})",
        agent_interface(slug, extension),
        agent_state(slug, extension)
    )
}

/// Il valore se è in `range`, altrimenti `default` con un `warn`.
pub(super) fn in_range<T: PartialOrd + Copy + std::fmt::Display>(
    slug: &str,
    owner: &str,
    what: &str,
    value: T,
    range: &std::ops::RangeInclusive<T>,
    default: T,
) -> T {
    if range.contains(&value) {
        return value;
    }
    tracing::warn!(
        "tenant {slug}: {owner} ha {what} {value}, fuori da {}-{}; vale {default}",
        range.start(),
        range.end()
    );
    default
}

/// Passi che mettono in `YGG_AGENT` l'interno che ha composto un codice:
/// l'occupante se chiama da una postazione occupata (`YGG_CALLER`), altrimenti
/// l'endpoint del canale senza il prefisso del tenant. Un endpoint che non è
/// un interno (un trunk) non trova il suo exten nei context dei codici.
pub(super) fn caller_steps(slug: &str) -> Vec<String> {
    let prefix = slug.len() + 1;
    vec![
        "Set(YGG_EP=${CHANNEL(endpoint)})".to_string(),
        format!(
            "Set(YGG_AGENT=${{FILTER(0-9a-zA-Z_,${{IF($[\"${{YGG_CALLER}}\"!=\"\"]?${{YGG_CALLER}}:${{YGG_EP:{prefix}}})}})}})"
        ),
    ]
}

/// Il `Goto` verso una destinazione già controllata, uguale per rotte in
/// entrata, regole orarie, IVR, ring group, code e follow-me. Interni e
/// code passano dal loro exten nel context interno; `external` dall'exten
/// del numero in `tenant-{slug}-ext_out`, che legge la classe da
/// `YGG_XCLASS` (vedi [`AppTargets::steps`]). La priorità di una
/// destinazione `queue` (`Destination::priority`) non entra qui: la
/// aggiunge [`AppTargets::steps`] con `Set(QUEUE_PRIO=…)` prima del `Goto`.
pub(super) fn destination_goto(slug: &str, destination: &Destination) -> String {
    let number = destination.number.as_str();
    match destination.kind {
        DestinationKind::Extension => format!("Goto(tenant-{slug}-sys_internal,{number},1)"),
        DestinationKind::Queue => format!("Goto({},s,1)", queue_context(slug, number)),
        DestinationKind::Ivr => format!("Goto({},s,1)", ivr_context(slug, number)),
        DestinationKind::RingGroup => format!("Goto({},s,1)", ring_group_context(slug, number)),
        DestinationKind::Sound => format!("Goto({},s,1)", sound_context(slug, number)),
        DestinationKind::Hangup => format!("Goto({},s,1)", hangup_context(slug)),
        DestinationKind::External => format!("Goto({},{number},1)", external_context(slug)),
        DestinationKind::Voicemail => {
            super::vm::box_goto(slug, number, destination.voicemail_greeting())
        }
        DestinationKind::VoicemailMain => format!("Goto({},s,1)", super::vm::main_context(slug)),
        DestinationKind::Conference => format!(
            "Goto({},s,1)",
            super::services::conference_context(slug, number)
        ),
        DestinationKind::Actuator => format!(
            "Goto({},s,1)",
            crate::config_gen_actuators::actuator_context(slug, number)
        ),
        DestinationKind::DynamicRoute => format!(
            "Goto({},s,1)",
            crate::config_gen_dynamic_routes::dynamic_route_context(slug, number)
        ),
    }
}

/// Codice Asterisk della lingua (cartella `sounds/{lingua}`).
pub(super) fn language_code(language: SystemLanguage) -> &'static str {
    match language {
        SystemLanguage::It => "it",
        SystemLanguage::En => "en",
    }
}

/// Passi all'ingresso di un IVR o di un ring group: conta il salto e, oltre
/// [`MAX_HOPS`], chiude con il passaggio. `0${YGG_HOPS}` vale 0 se la
/// variabile manca (provato su Asterisk 22.11: `$[0 + 1]` = 1, `$[012 + 1]`
/// = 13).
fn hop_guard(element: &str, name: &str, number: &str) -> Vec<String> {
    vec![
        "Set(YGG_HOPS=$[0${YGG_HOPS} + 1])".to_string(),
        format!("GotoIf($[${{YGG_HOPS}} <= {MAX_HOPS}]?go)"),
        format!(
            "UserEvent(YggStep,kind: hop_limit,element: {element},name: {name},number: {number},hops: {MAX_HOPS})"
        ),
        DIAL_HANGUP.to_string(),
    ]
}

/// Elementi del tenant che una destinazione può raggiungere, già filtrati
/// (nomi validi, audio con un file), e quello che le destinazioni scritte
/// fin qui richiedono (context di audio, riaggancio e uscite esterne).
pub(super) struct AppTargets<'a> {
    pub slug: &'a str,
    pub language: &'static str,
    pub extension_numbers: &'a HashSet<&'a str>,
    /// Interni con più telefoni: i ring group chiamano ogni contatto.
    pub multi_contact: &'a HashSet<&'a str>,
    /// Interni che possono occupare una postazione (il tenant ne ha): nei
    /// ring group squilla anche la postazione occupata (Ruling 8).
    pub desk_occupants: &'a HashSet<&'a str>,
    /// Interni con il telefono nel browser: squilla dove squilla il
    /// telefono, tranne paging e citofono (spec 12 §9.4).
    pub web_numbers: &'a HashSet<&'a str>,
    /// Interni con il non disturbare (non postazioni, numero
    /// identificatore): le loro gambe nei ring group, nei passi del
    /// follow-me di un altro interno, fra le segretarie e in `sys_agent`
    /// controllano la chiave (vedi `config_gen_dnd.rs`).
    pub dnd_numbers: &'a HashSet<&'a str>,
    pub queue_numbers: &'a HashSet<&'a str>,
    pub queues: &'a [Queue],
    pub ivrs: BTreeMap<&'a str, &'a Ivr>,
    pub ring_groups: BTreeMap<&'a str, &'a RingGroup>,
    /// Audio con un file, e il suo percorso assoluto senza estensione.
    pub sounds: HashMap<&'a str, String>,
    pub classes: HashSet<&'a str>,
    /// Caselle vocali attive e valide, per interno.
    pub boxes: BTreeMap<&'a str, &'a VoicemailBox>,
    /// Sale di conferenza valide, per numero.
    pub rooms: BTreeMap<&'a str, &'a ConferenceRoom>,
    /// Attuatori con un numero valido, per numero.
    pub actuators: BTreeMap<&'a str, &'a Actuator>,
    /// Instradamenti dinamici con un nome valido, per nome.
    pub dynamic_routes: BTreeMap<&'a str, &'a DynamicRoute>,
    /// Registrazioni del tenant (vedi `config_gen_recording.rs`).
    pub recording: &'a super::rec::TenantRecording<'a>,
    /// Quello che le destinazioni scritte chiedono. [`AppTargets::steps`]
    /// lo riempie, [`AppTargets::final_contexts`] lo legge: va chiamata dopo
    /// tutte le destinazioni (`finished` lo controlla nei build di debug).
    used: RefCell<Used>,
    finished: Cell<bool>,
}

#[derive(Default)]
struct Used {
    hangup: bool,
    /// Una destinazione `voicemail_main`: serve il suo context.
    voicemail_main: bool,
    sounds: BTreeSet<String>,
    /// Numero esterno → classi (testo di `YGG_XCLASS`, vuoto = nessuna)
    /// con cui lo si chiede, e chi lo chiede.
    external: BTreeMap<String, BTreeMap<String, BTreeSet<String>>>,
    /// Le stesse richieste quando vengono da un follow-me: se il trunk non
    /// accetta numeri non suoi esce il numero dell'interno (Ruling 7).
    follow_me_external: BTreeMap<String, BTreeMap<String, BTreeSet<String>>>,
    /// Code con lo stesso numero di un interno (dati preesistenti) citate
    /// da una destinazione: il loro context si scrive solo in questo caso.
    shadowed_queues: BTreeSet<String>,
}

/// Percorso assoluto (senza estensione) dei file di un audio, se la
/// cartella dei dati si può scrivere in un argomento del dialplan.
fn sound_path(data_dir: &Path, slug: &str, name: &str) -> Option<String> {
    let path = sound_dir(data_dir, slug).join(name).display().to_string();
    let safe = path.starts_with('/')
        && path
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "/._-".contains(c));
    safe.then_some(path)
}

/// Audio della libreria che il dialplan può suonare: nome valido e un file
/// (gli audio «da registrare» non ne hanno). Con una cartella dei dati che
/// non si può scrivere nel dialplan nessun audio, con un `warn`.
pub(super) fn playable_sounds<'s>(
    slug: &str,
    data_dir: &Path,
    sounds: &'s [Sound],
) -> HashMap<&'s str, String> {
    if sound_path(data_dir, slug, "x").is_none() {
        tracing::warn!(
            "tenant {slug}: la cartella dei dati {} non è un percorso assoluto di soli lettere, cifre e '/._-'; nessun audio della libreria nel dialplan",
            data_dir.display().to_string().escape_debug()
        );
        return HashMap::new();
    }
    sounds
        .iter()
        .filter(|sound| {
            validate_identifier(&sound.name).is_ok() && sound.origin != SoundOrigin::Pending
        })
        .filter_map(|sound| {
            sound_path(data_dir, slug, &sound.name).map(|path| (sound.name.as_str(), path))
        })
        .collect()
}

/// Attuatori con un numero identificatore, per numero; gli altri (documenti
/// modificati a mano) sono ignorati con un `warn`.
pub(super) fn usable_actuators<'r>(
    slug: &str,
    actuators: &'r [Actuator],
) -> BTreeMap<&'r str, &'r Actuator> {
    let mut usable = BTreeMap::new();
    for actuator in actuators {
        let number = actuator.number.as_str();
        if validate_identifier(number).is_err() {
            tracing::warn!(
                "tenant {slug}: l'attuatore {} ha un numero non valido; ignorato",
                number.escape_debug()
            );
            continue;
        }
        usable.insert(number, actuator);
    }
    usable
}

/// Instradamenti dinamici con un nome identificatore, per nome; gli altri
/// (documenti modificati a mano) sono ignorati con un `warn`.
pub(super) fn usable_dynamic_routes<'r>(
    slug: &str,
    routes: &'r [DynamicRoute],
) -> BTreeMap<&'r str, &'r DynamicRoute> {
    let mut usable = BTreeMap::new();
    for route in routes {
        let name = route.name.as_str();
        if validate_identifier(name).is_err() {
            tracing::warn!(
                "tenant {slug}: l'instradamento dinamico {} ha un nome non valido; ignorato",
                name.escape_debug()
            );
            continue;
        }
        usable.insert(name, route);
    }
    usable
}

/// Il numero interno di un IVR o di un ring group, se è un identificatore.
fn element_number(number: Option<&String>) -> &str {
    number
        .map(String::as_str)
        .filter(|number| validate_identifier(number).is_ok())
        .unwrap_or_default()
}

impl<'a> AppTargets<'a> {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn new(
        slug: &'a str,
        language: SystemLanguage,
        extension_numbers: &'a HashSet<&'a str>,
        multi_contact: &'a HashSet<&'a str>,
        desk_occupants: &'a HashSet<&'a str>,
        web_numbers: &'a HashSet<&'a str>,
        dnd_numbers: &'a HashSet<&'a str>,
        queue_numbers: &'a HashSet<&'a str>,
        queues: &'a [Queue],
        ivrs: &'a [Ivr],
        ring_groups: &'a [RingGroup],
        sounds: HashMap<&'a str, String>,
        classes: HashSet<&'a str>,
        boxes: BTreeMap<&'a str, &'a VoicemailBox>,
        rooms: BTreeMap<&'a str, &'a ConferenceRoom>,
        actuators: BTreeMap<&'a str, &'a Actuator>,
        dynamic_routes: BTreeMap<&'a str, &'a DynamicRoute>,
        recording: &'a super::rec::TenantRecording<'a>,
    ) -> Self {
        Self {
            slug,
            language: language_code(language),
            extension_numbers,
            multi_contact,
            desk_occupants,
            web_numbers,
            dnd_numbers,
            queue_numbers,
            queues,
            ivrs: ivrs.iter().map(|ivr| (ivr.name.as_str(), ivr)).collect(),
            ring_groups: ring_groups
                .iter()
                .map(|group| (group.name.as_str(), group))
                .collect(),
            sounds,
            classes,
            boxes,
            rooms,
            actuators,
            dynamic_routes,
            recording,
            used: RefCell::new(Used::default()),
            finished: Cell::new(false),
        }
    }

    /// `true` se la destinazione è valida e il suo elemento c'è.
    pub(super) fn exists(&self, destination: &Destination) -> bool {
        if validate_destination(destination).is_err() {
            return false;
        }
        let number = destination.number.as_str();
        match destination.kind {
            DestinationKind::Extension => self.extension_numbers.contains(number),
            DestinationKind::Queue => self.queue_numbers.contains(number),
            DestinationKind::Ivr => self.ivrs.contains_key(number),
            DestinationKind::RingGroup => self.ring_groups.contains_key(number),
            DestinationKind::Sound => self.sounds.contains_key(number),
            DestinationKind::Hangup | DestinationKind::External => true,
            DestinationKind::Voicemail => self.boxes.contains_key(number),
            DestinationKind::VoicemailMain => true,
            DestinationKind::Conference => self.rooms.contains_key(number),
            DestinationKind::Actuator => self.actuators.contains_key(number),
            DestinationKind::DynamicRoute => self.dynamic_routes.contains_key(number),
        }
    }

    /// `true` se la sala `number` è raggiungibile da trunk; altrimenti un
    /// `warn` per `owner`, che da un context di trunk non la offre (la
    /// scrittura lo rifiuta già: qui si coprono i documenti modificati a mano).
    pub(super) fn room_open_to_trunks(&self, owner: &str, number: &str) -> bool {
        let open = self
            .rooms
            .get(number)
            .is_some_and(|room| room.trunk_reachable);
        if !open {
            tracing::warn!(
                "tenant {}: {owner} porta alla sala {}, non raggiungibile da trunk; saltata",
                self.slug,
                number.escape_debug()
            );
        }
        open
    }

    /// La destinazione `destination` di `owner` (`role`: «l'opzione 1»,
    /// «nessuna scelta»…), o il riaggancio con un `warn` se non esiste.
    pub(super) fn or_hangup(
        &self,
        owner: &str,
        role: &str,
        destination: &Destination,
    ) -> Destination {
        if self.exists(destination) {
            return destination.clone();
        }
        tracing::warn!(
            "tenant {}: {owner}, {role}: {} {} inesistente o non valido; riaggancio",
            self.slug,
            destination.kind.as_storage_str(),
            logged_target(destination)
        );
        Destination::new(DestinationKind::Hangup, "")
    }

    /// `YGG_XCLASS` per le uscite esterne di `owner`: la classe se esiste,
    /// vuoto (uscita rifiutata) se manca o non esiste più, con un `warn`.
    fn exit_class(&self, owner: &str, class: Option<&str>) -> String {
        match class {
            Some(class) if self.classes.contains(class) => class.to_string(),
            Some(class) => {
                tracing::warn!(
                    "tenant {}: {owner} ha la classe per le uscite esterne {}, inesistente; uscite esterne rifiutate",
                    self.slug,
                    class.escape_debug()
                );
                String::new()
            }
            None => String::new(),
        }
    }

    /// Registra un'uscita esterna verso `number` con `class` chiesta da
    /// `owner`, per l'exten di `tenant-{slug}-ext_out`.
    fn want_external(&self, number: &str, class: &str, owner: &str) {
        debug_assert!(
            !self.finished.get(),
            "destinazione scritta dopo final_contexts"
        );
        self.used
            .borrow_mut()
            .external
            .entry(number.to_string())
            .or_default()
            .entry(class.to_string())
            .or_default()
            .insert(owner.to_string());
    }

    /// Passi verso una destinazione esistente ([`AppTargets::exists`]) di
    /// `owner`, la cui classe per le uscite esterne è `class`.
    pub(super) fn steps(
        &self,
        owner: &str,
        destination: &Destination,
        class: Option<&str>,
    ) -> Vec<String> {
        debug_assert!(
            !self.finished.get(),
            "destinazione scritta dopo final_contexts"
        );
        let slug = self.slug;
        match destination.kind {
            DestinationKind::External => {
                let class = self.exit_class(owner, class);
                self.want_external(&destination.number, &class, owner);
                vec![
                    format!("Set(__YGG_XCLASS={class})"),
                    destination_goto(slug, destination),
                ]
            }
            DestinationKind::Hangup => {
                self.used.borrow_mut().hangup = true;
                vec![destination_goto(slug, destination)]
            }
            DestinationKind::VoicemailMain => {
                self.used.borrow_mut().voicemail_main = true;
                vec![destination_goto(slug, destination)]
            }
            DestinationKind::Sound => {
                self.used
                    .borrow_mut()
                    .sounds
                    .insert(destination.number.clone());
                vec![destination_goto(slug, destination)]
            }
            DestinationKind::Queue => {
                let mut steps = Vec::new();
                if let Some(priority) = destination.priority {
                    steps.push(format!("Set(QUEUE_PRIO={priority})"));
                }
                if self.extension_numbers.contains(destination.number.as_str()) {
                    self.used
                        .borrow_mut()
                        .shadowed_queues
                        .insert(destination.number.clone());
                }
                steps.push(destination_goto(slug, destination));
                steps
            }
            _ => vec![destination_goto(slug, destination)],
        }
    }

    /// Come [`AppTargets::steps`], per un'uscita che usa la classe di un
    /// interno (`class`), come il follow-me: senza classe un'uscita esterna
    /// vale per tutte le rotte ([`ALL_ROUTES`]).
    pub(super) fn extension_steps(
        &self,
        owner: &str,
        destination: &Destination,
        class: Option<&str>,
    ) -> Vec<String> {
        if destination.kind != DestinationKind::External || class.is_some() {
            return self.steps(owner, destination, class);
        }
        self.want_external(&destination.number, ALL_ROUTES, owner);
        vec![
            format!("Set(__YGG_XCLASS={ALL_ROUTES})"),
            destination_goto(self.slug, destination),
        ]
    }

    /// Context di un attuatore (spec §7.2, ADR-0007): `s` conta il salto ed
    /// entra in Stasis; `g…` ritorna al dialplan verso una destinazione
    /// distinta dei suoi passi, `goto` e destinazioni dei passi `script`
    /// (spec degli script, §14.2; un exten per destinazione, il nome viene dal
    /// contenuto: [`yggdrasil_heimdall::exten::goto_exten`]); `err` suona
    /// l'audio d'errore e riaggancia; `T` (rete di sicurezza e silenzio del
    /// server) e `i` (exten assente) vanno a `err`. Spento: `s` va subito a
    /// `err`. Ogni `g…` ed `err` azzera `TIMEOUT(absolute)` per primo.
    pub(super) fn actuator_dialplan(&self, actuator: &Actuator) -> String {
        let slug = self.slug;
        let number = actuator.number.as_str();
        let owner = format!("l'attuatore {number}");
        let context = crate::config_gen_actuators::actuator_context(slug, number);
        let mut text = format!("[{context}]\n");

        if actuator.enabled {
            let mut steps = hop_guard("actuator", number, number);
            steps.extend(crate::config_gen_actuators::entry_steps(
                slug,
                &actuator.id.to_hex(),
            ));
            exten_block_into(&mut text, "s", &steps);
        } else {
            exten_block_into(&mut text, "s", &[format!("Goto({ERR_EXTEN},1)")]);
        }

        // Una destinazione distinta per exten, in ordine di nome.
        let mut gotos: BTreeMap<String, &Destination> = BTreeMap::new();
        for destination in actuator.destinations() {
            gotos
                .entry(yggdrasil_heimdall::exten::goto_exten(destination))
                .or_insert(destination);
        }
        for (exten, destination) in gotos {
            let target = self.or_hangup(&owner, "un passo «vai a destinazione»", destination);
            let mut steps = vec![RESET_TIMEOUT.to_string()];
            steps.extend(self.steps(&owner, &target, actuator.external_class.as_deref()));
            exten_block_into(&mut text, &exten, &steps);
        }

        let sound = match actuator.error_sound.as_deref() {
            Some(name) => match self.sounds.get(name) {
                Some(path) => path.clone(),
                None => {
                    tracing::warn!(
                        "tenant {slug}: {owner} ha l'audio d'errore {}, inesistente; vale {DEFAULT_ERROR_SOUND}",
                        name.escape_debug()
                    );
                    DEFAULT_ERROR_SOUND.to_string()
                }
            },
            None => DEFAULT_ERROR_SOUND.to_string(),
        };
        exten_block_into(
            &mut text,
            ERR_EXTEN,
            &[
                RESET_TIMEOUT.to_string(),
                format!("Set(CHANNEL(language)={})", self.language),
                format!("Playback({sound})"),
                "Hangup()".to_string(),
            ],
        );
        for exten in ["T", "i"] {
            exten_block_into(&mut text, exten, &[format!("Goto({ERR_EXTEN},1)")]);
        }
        text.push('\n');
        text
    }

    /// Context di un instradamento dinamico (spec del pezzo 3, §7, ADR-0007):
    /// come quello di un attuatore ([`AppTargets::actuator_dialplan`]), con
    /// `route` negli argomenti di Stasis; `err` porta al ripiego (i passi di
    /// [`AppTargets::steps`], classe esterna compresa) e un ripiego sparito
    /// riaggancia con un `warn`. Spento: `s` va subito a `err`. Ogni `g…` ed
    /// `err` azzera `TIMEOUT(absolute)` per primo. Nessun numero interno.
    pub(super) fn dynamic_route_dialplan(&self, route: &DynamicRoute) -> String {
        let slug = self.slug;
        let name = route.name.as_str();
        let owner = format!("l'instradamento dinamico {name}");
        let context = crate::config_gen_dynamic_routes::dynamic_route_context(slug, name);
        let class = route.external_class.as_deref();
        let mut text = format!("[{context}]\n");

        if route.enabled {
            let mut steps = hop_guard("dynamic_route", name, "");
            steps.extend(crate::config_gen_dynamic_routes::entry_steps(
                slug,
                &route.id.to_hex(),
            ));
            exten_block_into(&mut text, "s", &steps);
        } else {
            exten_block_into(&mut text, "s", &[format!("Goto({ERR_EXTEN},1)")]);
        }

        // Una destinazione distinta per exten, in ordine di nome.
        let mut gotos: BTreeMap<String, &Destination> = BTreeMap::new();
        for destination in route.destinations() {
            gotos
                .entry(yggdrasil_heimdall::exten::goto_exten(destination))
                .or_insert(destination);
        }
        for (exten, destination) in gotos {
            let target = self.or_hangup(&owner, "un passo «vai a destinazione»", destination);
            let mut steps = vec![RESET_TIMEOUT.to_string()];
            steps.extend(self.steps(&owner, &target, class));
            exten_block_into(&mut text, &exten, &steps);
        }

        let fallback = self.or_hangup(&owner, "il ripiego", &route.fallback);
        let mut err = vec![RESET_TIMEOUT.to_string()];
        err.extend(self.steps(&owner, &fallback, class));
        exten_block_into(&mut text, ERR_EXTEN, &err);
        for exten in ["T", "i"] {
            exten_block_into(&mut text, exten, &[format!("Goto({ERR_EXTEN},1)")]);
        }
        text.push('\n');
        text
    }

    /// L'exten del numero dell'attuatore nel context interno: entra nel suo
    /// context; con `allowed_extensions` non vuota solo chi chiama da uno di
    /// quegli interni (`YGG_AGENT`), gli altri vanno a `err`.
    pub(super) fn actuator_exten(&self, actuator: &Actuator) -> String {
        let slug = self.slug;
        let number = actuator.number.as_str();
        let context = crate::config_gen_actuators::actuator_context(slug, number);
        let enter = format!("Goto({context},s,1)");
        let mut text = String::new();
        if actuator.allowed_extensions.is_empty() {
            exten_block_into(&mut text, number, &[enter]);
            return text;
        }
        let mut steps = caller_steps(slug);
        for allowed in actuator
            .allowed_extensions
            .iter()
            .filter(|allowed| validate_identifier(allowed).is_ok())
        {
            steps.push(format!("GotoIf($[\"${{YGG_AGENT}}\"=\"{allowed}\"]?enter)"));
        }
        steps.push(format!("Goto({context},{ERR_EXTEN},1)"));
        steps.push(format!("(enter){enter}"));
        exten_block_into(&mut text, number, &steps);
        text
    }

    /// `warn` per ogni giro di salti automatici (IVR «nessuna scelta», ring
    /// group «nessuna risposta») rimasto nel database: la scrittura li
    /// rifiuta, il dialplan li chiude dopo [`MAX_HOPS`] salti.
    pub(super) fn warn_loops(&self) {
        let next = |node: &(DestinationKind, &str)| -> Option<(DestinationKind, String)> {
            let destination = match node.0 {
                DestinationKind::Ivr => &self.ivrs.get(node.1)?.no_input,
                DestinationKind::RingGroup => &self.ring_groups.get(node.1)?.no_answer,
                _ => return None,
            };
            matches!(
                destination.kind,
                DestinationKind::Ivr | DestinationKind::RingGroup
            )
            .then(|| (destination.kind, destination.number.clone()))
        };
        let starts = self
            .ivrs
            .keys()
            .map(|name| (DestinationKind::Ivr, *name))
            .chain(
                self.ring_groups
                    .keys()
                    .map(|name| (DestinationKind::RingGroup, *name)),
            );
        // Nodi già in un giro segnalato, come `"{tipo} {nome}"`.
        let mut reported: HashSet<String> = HashSet::new();
        for start in starts {
            let mut path: Vec<(DestinationKind, String)> = vec![(start.0, start.1.to_string())];
            while let Some(step) = path
                .last()
                .and_then(|(kind, name)| next(&(*kind, name.as_str())))
            {
                if let Some(index) = path.iter().position(|known| *known == step) {
                    let names: Vec<String> = path[index..]
                        .iter()
                        .chain(std::iter::once(&step))
                        .map(|(kind, name)| format!("{} {name}", kind.as_storage_str()))
                        .collect();
                    if !reported.contains(&names[0]) {
                        reported.extend(names.iter().cloned());
                        tracing::warn!(
                            "tenant {}: giro di destinazioni automatiche {} (documento modificato a mano): le chiamate si chiudono dopo {MAX_HOPS} salti",
                            self.slug,
                            names.join(" → ")
                        );
                    }
                    break;
                }
                path.push(step);
            }
        }
    }

    /// Context di un IVR (vedi il commento del modulo). L'attesa fra le
    /// cifre è [`DIGIT_TIMEOUT_S`]: se un'opzione è l'inizio del numero di un
    /// interno, `WaitExten` aspetta le cifre successive per quel tempo e poi
    /// prende l'opzione (provato su Asterisk 22.11).
    pub(super) fn ivr_dialplan(&self, ivr: &Ivr) -> String {
        let slug = self.slug;
        let name = ivr.name.as_str();
        let owner = format!("l'IVR {name}");
        let number = element_number(ivr.number.as_ref());
        let marker = format!("UserEvent(YggStep,kind: ivr,ivr: {name},number: {number}");
        let class = ivr.external_class.as_deref();
        let checked = |value: u8, range: &std::ops::RangeInclusive<u8>, default: u8, what: &str| {
            if range.contains(&value) {
                value
            } else {
                tracing::warn!(
                    "tenant {slug}: {owner} ha {what} {value}, fuori da {}-{}; vale {default}",
                    range.start(),
                    range.end()
                );
                default
            }
        };
        let timeout = checked(ivr.timeout_s, &IVR_TIMEOUT_RANGE, 5, "il timeout");
        let repeats = checked(ivr.timeout_repeats, &IVR_REPEATS_RANGE, 2, "le ripetizioni");
        let attempts = checked(ivr.invalid_attempts, &IVR_ATTEMPTS_RANGE, 3, "i tentativi");
        let target = |destination: &Destination| {
            format!(
                "destination: {},target: {}",
                destination.kind.as_storage_str(),
                destination.number
            )
        };

        let mut start = hop_guard("ivr", name, number);
        start.push("(go)Answer()".to_string());
        start.push(format!("Set(CHANNEL(language)={})", self.language));
        start.push(format!("Set(TIMEOUT(digit)={DIGIT_TIMEOUT_S})"));
        start.push("Set(YGG_IVR_T=0)".to_string());
        start.push("Set(YGG_IVR_I=0)".to_string());
        start.push(format!("{marker},result: enter)"));
        match self.sounds.get(ivr.greeting.as_str()) {
            Some(path) => start.push(format!("(menu)Background({path})")),
            None => {
                tracing::warn!(
                    "tenant {slug}: {owner} ha l'audio d'apertura {}, inesistente o da registrare; nessun messaggio",
                    ivr.greeting.escape_debug()
                );
                start.push("(menu)NoOp()".to_string());
            }
        }
        start.push(format!("WaitExten({timeout})"));
        let mut text = format!("[{}]\n", ivr_context(slug, name));
        exten_block_into(&mut text, "s", &start);

        let mut keys: HashSet<&str> = HashSet::new();
        for (key, destination) in &ivr.options {
            if !IVR_OPTION_KEYS.contains(&key.as_str()) {
                tracing::warn!(
                    "tenant {slug}: {owner} ha l'opzione {} non valida; tolta",
                    key.escape_debug()
                );
                continue;
            }
            if !self.exists(destination) {
                tracing::warn!(
                    "tenant {slug}: {owner}, opzione {key}: {} {} inesistente o non valido; il tasto diventa non valido",
                    destination.kind.as_storage_str(),
                    logged_target(destination)
                );
                continue;
            }
            keys.insert(key);
            let mut steps = vec![
                format!(
                    "{marker},result: choice,key: {key},{})",
                    target(destination)
                ),
                "Set(YGG_HOPS=0)".to_string(),
            ];
            steps.extend(self.steps(&owner, destination, class));
            exten_block_into(&mut text, key, &steps);
        }
        if ivr.direct_dial {
            let mut numbers: Vec<&str> = self
                .extension_numbers
                .iter()
                .copied()
                .filter(|number| number.bytes().all(|b| b.is_ascii_digit()))
                .filter(|number| !keys.contains(number))
                .collect();
            numbers.sort_unstable();
            for extension in numbers {
                let destination = Destination::new(DestinationKind::Extension, extension);
                let steps = vec![
                    format!(
                        "{marker},result: direct,key: {extension},{})",
                        target(&destination)
                    ),
                    "Set(YGG_HOPS=0)".to_string(),
                    destination_goto(slug, &destination),
                ];
                exten_block_into(&mut text, extension, &steps);
            }
        }

        let no_input = self.or_hangup(&owner, "nessuna scelta", &ivr.no_input);
        let mut steps = vec![
            "Set(YGG_IVR_T=$[${YGG_IVR_T} + 1])".to_string(),
            format!("GotoIf($[${{YGG_IVR_T}} > {repeats}]?out)"),
            "Goto(s,menu)".to_string(),
            format!("(out){marker},result: no_input,{})", target(&no_input)),
        ];
        steps.extend(self.steps(&owner, &no_input, class));
        exten_block_into(&mut text, "t", &steps);

        let invalid_sound = match &ivr.invalid_sound {
            None => SYSTEM_INVALID_SOUND.to_string(),
            Some(sound) => match self.sounds.get(sound.as_str()) {
                Some(path) => path.clone(),
                None => {
                    tracing::warn!(
                        "tenant {slug}: {owner} ha l'audio di scelta non valida {}, inesistente o da registrare; vale quello di sistema",
                        sound.escape_debug()
                    );
                    SYSTEM_INVALID_SOUND.to_string()
                }
            },
        };
        let invalid = self.or_hangup(&owner, "non valida", &ivr.invalid);
        let mut steps = vec![
            "Set(YGG_IVR_I=$[${YGG_IVR_I} + 1])".to_string(),
            format!("Playback({invalid_sound})"),
            format!("GotoIf($[${{YGG_IVR_I}} >= {attempts}]?out)"),
            "Goto(s,menu)".to_string(),
            format!("(out){marker},result: invalid,{})", target(&invalid)),
        ];
        steps.extend(self.steps(&owner, &invalid, class));
        exten_block_into(&mut text, "i", &steps);
        text.push('\n');
        text
    }

    /// Context di un ring group e della sua subroutine di risposta (vedi il
    /// commento del modulo). Ogni membro è un canale `Local/m{n}@…`: così la
    /// subroutine sa chi ha risposto anche con `all`, e la conferma vale
    /// solo per i membri esterni. Il membro interno fa squillare i telefoni
    /// dell'interno e la postazione che occupa (Ruling 8), mai il suo
    /// cellulare né il follow-me; il membro esterno
    /// esce da `tenant-{slug}-ext_out` con la classe del ring group (la
    /// conferma la chiede il canale `Local` verso `ext_out`, dopo la
    /// risposta del numero esterno: provato su Asterisk 22.11).
    pub(super) fn ring_group_dialplan(&self, group: &RingGroup) -> String {
        let slug = self.slug;
        let name = group.name.as_str();
        let owner = format!("il ring group {name}");
        let number = element_number(group.number.as_ref());
        let marker =
            format!("UserEvent(YggStep,kind: ring_group,ring_group: {name},number: {number}");
        let context = ring_group_context(slug, name);
        let answer = answer_context(slug, name);
        let ring = if RING_SECONDS_RANGE.contains(&group.ring_s) {
            group.ring_s
        } else {
            tracing::warn!(
                "tenant {slug}: {owner} ha lo squillo di {} s, fuori da {}-{}; 20 s",
                group.ring_s,
                RING_SECONDS_RANGE.start(),
                RING_SECONDS_RANGE.end()
            );
            20
        };

        let mut members: Vec<Vec<String>> = Vec::new();
        let mut confirms = false;
        for member in &group.members {
            let index = members.len() + 1;
            match member {
                RingMember::Extension(extension)
                    if validate_identifier(extension).is_ok()
                        && self.extension_numbers.contains(extension.as_str()) =>
                {
                    let gosub = format!("U({answer}^{extension}^{index}^0)");
                    members.push(self.guarded_phone_steps(extension, "", "", &gosub));
                }
                RingMember::External(external) if validate_external_number(external).is_ok() => {
                    let class = self.exit_class(&owner, group.external_class.as_deref());
                    self.want_external(external, &class, &owner);
                    let confirm = u8::from(group.confirm_external);
                    confirms |= group.confirm_external;
                    members.push(vec![
                        format!("Set(__YGG_XCLASS={class})"),
                        dial_step(
                            slug,
                            &format!("Local/{external}@{}", external_context(slug)),
                            "",
                            &format!("U({answer}^{external}^{index}^{confirm})"),
                        ),
                        DIAL_HANGUP.to_string(),
                    ]);
                }
                RingMember::Extension(missing) | RingMember::External(missing) => {
                    tracing::warn!(
                        "tenant {slug}: {owner} ha il membro {}, inesistente o non valido; tolto",
                        missing.escape_debug()
                    );
                }
            }
        }

        let mut steps = hop_guard("ring_group", name, number);
        steps.push(format!("(go){marker},result: enter)"));
        let prefix = group.cid_prefix.as_deref().filter(|prefix| {
            let valid = validate_cid_prefix(prefix).is_ok();
            if !valid {
                tracing::warn!(
                    "tenant {slug}: {owner} ha il prefisso del nome {} non valido; ignorato",
                    prefix.escape_debug()
                );
            }
            valid
        });
        if let Some(prefix) = prefix {
            steps.push("Set(YGG_RG_NAME=${CALLERID(name)})".to_string());
            steps.push(format!("Set(CALLERID(name)={prefix}${{CALLERID(name)}})"));
        }
        let count = members.len();
        let local = |index: String| format!("Local/m{index}@{context}");
        if count == 0 {
            tracing::warn!("tenant {slug}: {owner} non ha membri; va subito a «nessuna risposta»");
        } else {
            match group.strategy {
                RingStrategy::All => {
                    let all: Vec<String> =
                        (1..=count).map(|index| local(index.to_string())).collect();
                    steps.push(dial_step(slug, &all.join("&"), &ring.to_string(), ""));
                }
                RingStrategy::Ordered => {
                    for index in 1..=count {
                        steps.push(dial_step(
                            slug,
                            &local(index.to_string()),
                            &ring.to_string(),
                            "",
                        ));
                    }
                }
                RingStrategy::Memory => {
                    // Dal successivo dell'ultimo che ha risposto, in giro.
                    steps.extend([
                        format!(
                            "Set(YGG_RG_S=${{FILTER(0-9,${{DB({})}})}})",
                            rg_key(slug, name)
                        ),
                        "Set(YGG_RG_K=0)".to_string(),
                        format!("(next)GotoIf($[${{YGG_RG_K}} >= {count}]?none)"),
                        format!("Set(YGG_RG_I=$[(0${{YGG_RG_S}} + ${{YGG_RG_K}}) % {count} + 1])"),
                        "Set(YGG_RG_K=$[${YGG_RG_K} + 1])".to_string(),
                        dial_step(
                            slug,
                            &local("${YGG_RG_I}".to_string()),
                            &ring.to_string(),
                            "",
                        ),
                        "Goto(next)".to_string(),
                        "(none)NoOp()".to_string(),
                    ]);
                }
            }
        }
        if prefix.is_some() {
            steps.push("Set(CALLERID(name)=${YGG_RG_NAME})".to_string());
        }
        let no_answer = self.or_hangup(&owner, "nessuna risposta", &group.no_answer);
        steps.push(format!(
            "{marker},result: no_answer,destination: {},target: {})",
            no_answer.kind.as_storage_str(),
            no_answer.number
        ));
        steps.extend(self.steps(&owner, &no_answer, group.external_class.as_deref()));

        let mut text = format!("[{context}]\n");
        exten_block_into(&mut text, "s", &steps);
        for (index, member) in members.iter().enumerate() {
            exten_block_into(&mut text, &format!("m{}", index + 1), member);
        }
        text.push('\n');

        // Subroutine sul canale che risponde: ARG1 chi, ARG2 la posizione,
        // ARG3 1 se serve la conferma.
        let mut answered = Vec::new();
        if confirms {
            answered.extend(self.confirm_steps("ARG3"));
        }
        let label = if confirms { "(ok)" } else { "" };
        answered.push(format!(
            "{label}{marker},result: answered,member: ${{ARG1}})"
        ));
        if group.strategy == RingStrategy::Memory {
            answered.push(format!("Set(DB({})=${{ARG2}})", rg_key(slug, name)));
        }
        answered.push("Return()".to_string());
        let _ = writeln!(text, "[{answer}]");
        exten_block_into(&mut text, "s", &answered);
        text.push('\n');
        text
    }

    /// Passi che fanno squillare i telefoni dell'interno `extension` e la
    /// postazione che occupa (Ruling 8), mai il suo follow-me. `extra` si
    /// aggiunge alle destinazioni del `Dial` (`&…`), `timeout` e `options`
    /// sono i suoi argomenti (vuoti se non servono). Con la regola «in
    /// entrata» dell'interno le opzioni avviano la registrazione sul canale
    /// del chiamato ([`super::rec::TenantRecording::member_options`]).
    pub(super) fn phone_steps(
        &self,
        extension: &str,
        extra: &str,
        timeout: &str,
        options: &str,
    ) -> Vec<String> {
        let options = self.recording.member_options(extension, options);
        self.unrecorded_phone_steps(extension, extra, timeout, &options)
    }

    /// Variante di [`Self::phone_steps`] con il controllo del non
    /// disturbare (spec §6.2 della presenza): se l'interno lo ha, la gamba
    /// chiude con `Hangup(17)` senza squillare; poi la chiusura dopo il
    /// `Dial`. Solo per i membri dei ring group, i passi «interno» del
    /// follow-me di un altro interno e le segretarie: il ritorno dal
    /// parcheggio, i telefoni del follow-me dell'interno stesso e lo squillo
    /// del click-to-call restano senza.
    pub(super) fn guarded_phone_steps(
        &self,
        extension: &str,
        extra: &str,
        timeout: &str,
        options: &str,
    ) -> Vec<String> {
        let guarded = self.dnd_numbers.contains(extension);
        let mut steps = Vec::new();
        if guarded {
            steps.push(super::dnd::dnd_check(self.slug, extension));
        }
        steps.extend(self.phone_steps(extension, extra, timeout, options));
        steps.push(DIAL_HANGUP.to_string());
        if guarded {
            steps.push(super::dnd::dnd_busy_step());
        }
        steps
    }

    /// Come [`Self::phone_steps`], ma con le opzioni `options` così come
    /// sono, senza la registrazione «in entrata» dell'interno: lo squillo
    /// del click-to-call (spec §6.2 dei comandi sulle chiamate), dove
    /// l'interno chiama, non è chiamato.
    pub(super) fn unrecorded_phone_steps(
        &self,
        extension: &str,
        extra: &str,
        timeout: &str,
        options: &str,
    ) -> Vec<String> {
        let slug = self.slug;
        let multi = self.multi_contact.contains(extension);
        let desk = self.desk_occupants.contains(extension);
        let mut steps = Vec::new();
        // Il browser registrato squilla insieme al telefono. Prima di
        // `contacts_steps` e `desk_steps`: `desk_steps` salta all'etichetta
        // `dial` e un `Set` messo dopo non girerebbe (Ruling P14).
        let web = self.web_numbers.contains(extension);
        if web {
            steps.push(web_dial_steps(slug, extension));
        }
        let web = if web { WEB_DIAL } else { "" };
        if multi {
            steps.extend(contacts_steps(slug, extension));
        } else if desk {
            steps.push(format!("Set(YGG_DIAL=PJSIP/{slug}-{extension})"));
        }
        if desk {
            // La postazione occupata, come in `extension_exten`.
            steps.extend(desk_steps(slug, extension));
            steps.push(format!(
                "(dial){}",
                dial_step(
                    slug,
                    &format!("${{YGG_DIAL}}{web}{extra}"),
                    timeout,
                    options
                )
            ));
        } else if multi {
            steps.push(dial_step(
                slug,
                &format!("${{YGG_DIAL}}{web}{extra}"),
                timeout,
                options,
            ));
        } else {
            steps.push(dial_step(
                slug,
                &format!("PJSIP/{slug}-{extension}{web}{extra}"),
                timeout,
                options,
            ));
        }
        steps
    }

    /// Sezione della coda in `queues.conf` e, se la coda suona audio della
    /// libreria, la sua classe `{slug}-{coda}` per `musiconhold-tenants.conf`.
    /// I membri fissi sono i soli elencati: gli operatori entrati con `*45`
    /// li conserva Asterisk (`persistentmembers`), e una rigenerazione non li
    /// tocca. `joinempty` e `leavewhenempty` valgono solo con l'uscita
    /// «nessun operatore»: senza, la chiamata attende come nel pezzo 1.
    pub(super) fn queue_conf(&self, queue: &Queue) -> (String, String) {
        let slug = self.slug;
        let number = queue.number.as_str();
        let owner = format!("la coda {number}");
        let qualified = format!("{slug}-{number}");
        let ring = in_range(
            slug,
            &owner,
            "lo squillo",
            queue.agent_ring_s,
            &AGENT_RING_RANGE,
            15,
        );
        let retry = in_range(slug, &owner, "la pausa", queue.retry_s, &RETRY_RANGE, 5);
        let wrapup = in_range(
            slug,
            &owner,
            "il riordino",
            queue.wrapup_s,
            &WRAPUP_RANGE,
            0,
        );
        let every = in_range(
            slug,
            &owner,
            "gli annunci ogni",
            queue.announce_every_s,
            &ANNOUNCE_EVERY_RANGE,
            60,
        );
        let every = if every != 0 && every < MIN_ANNOUNCE_EVERY_S {
            tracing::warn!(
                "tenant {slug}: {owner} ha gli annunci ogni {every} s, sotto {MIN_ANNOUNCE_EVERY_S}; 60 s"
            );
            60
        } else {
            every
        };

        let mut moh = String::new();
        let mut class = "default".to_string();
        if let MusicOnHold::Sounds { names, random } = &queue.moh {
            let entries: Vec<&String> = names
                .iter()
                .filter_map(|name| {
                    let path = self.sounds.get(name.as_str());
                    if path.is_none() {
                        tracing::warn!(
                            "tenant {slug}: {owner} ha nella musica d'attesa l'audio {}, inesistente o da registrare; saltato",
                            name.escape_debug()
                        );
                    }
                    path
                })
                .collect();
            if entries.is_empty() {
                tracing::warn!(
                    "tenant {slug}: {owner} non ha audio utilizzabili per la musica d'attesa; musica di sistema"
                );
            } else {
                class.clone_from(&qualified);
                moh = format!("[{qualified}]\nmode = playlist\n");
                if *random {
                    moh.push_str("sort = random\n");
                }
                for path in entries {
                    let _ = writeln!(moh, "entry = {path}");
                }
                moh.push('\n');
            }
        }

        let yes_no = |value: bool| if value { "yes" } else { "no" };
        let announces = every != 0 && (queue.announce_position || queue.announce_holdtime);
        let mut text = format!(
            "[{qualified}]\n\
             strategy = {strategy}\n\
             timeout = {ring}\n\
             retry = {retry}\n\
             wrapuptime = {wrapup}\n\
             ringinuse = no\n\
             musicclass = {class}\n\
             announce-frequency = {frequency}\n\
             announce-position = {position}\n\
             announce-holdtime = {holdtime}\n",
            strategy = queue.strategy.as_asterisk_str(),
            frequency = if announces { every } else { 0 },
            position = yes_no(announces && queue.announce_position),
            holdtime = yes_no(announces && queue.announce_holdtime),
        );
        if let Some(sound) = &queue.periodic_sound {
            match self.sounds.get(sound.as_str()) {
                Some(path) if every != 0 => {
                    let _ = writeln!(
                        text,
                        "periodic-announce = {path}\nperiodic-announce-frequency = {every}"
                    );
                }
                Some(_) => {}
                None => tracing::warn!(
                    "tenant {slug}: {owner} ha il messaggio periodico {}, inesistente o da registrare; saltato",
                    sound.escape_debug()
                ),
            }
        }
        if let Some(length) = queue.max_len {
            let length = in_range(
                slug,
                &owner,
                "la lunghezza massima",
                length,
                &MAX_LEN_RANGE,
                1,
            );
            let _ = writeln!(text, "maxlen = {length}");
        }
        if queue.on_no_agents.is_some() {
            text.push_str(
                "joinempty = paused,unavailable,invalid\n\
                 leavewhenempty = paused,unavailable,invalid\n",
            );
        }
        for member in &queue.members {
            if validate_identifier(member).is_ok()
                && self.extension_numbers.contains(member.as_str())
            {
                let _ = writeln!(
                    text,
                    "member => {},0,{member},{}",
                    agent_interface(slug, member),
                    agent_state(slug, member)
                );
            } else {
                tracing::warn!(
                    "tenant {slug}: {owner} ha l'operatore {}, inesistente o non valido; saltato",
                    member.escape_debug()
                );
            }
        }
        text.push('\n');
        (text, moh)
    }

    /// Context `tenant-{slug}-q_{numero}`: marcatore, lingua, messaggio
    /// d'ingresso, `Queue` e le uscite secondo `QUEUESTATUS` (`TIMEOUT`,
    /// `FULL`; `JOINEMPTY`, `LEAVEEMPTY` e le varianti `…UNAVAIL` per
    /// «nessun operatore»). Con il limite d'attesa o di lunghezza e senza
    /// destinazione, l'uscita è il riaggancio. `QUEUE_PRIO` si azzera dopo
    /// `Queue`: non vale per una coda successiva raggiunta da un'uscita.
    ///
    /// Con le registrazioni (Fase 2, pezzo 6) prima di `Queue` la regola
    /// della coda e il tasto di chi chiama (`X`, vedi
    /// `config_gen_recording.rs`).
    pub(super) fn queue_dialplan(
        &self,
        queue: &Queue,
        recording: &super::rec::TenantRecording<'_>,
    ) -> String {
        let slug = self.slug;
        let number = queue.number.as_str();
        let name = dialplan_name(&queue.display_name);
        let owner = format!("la coda {number}");
        let marker = format!("kind: queue,queue: {number},name: {name}");
        let mut steps = hop_guard("queue", name, number);
        steps.push(format!("(go)UserEvent(YggStep,{marker})"));
        steps.push(format!("Set(CHANNEL(language)={})", self.language));
        if let Some(sound) = &queue.join_sound {
            match self.sounds.get(sound.as_str()) {
                Some(path) => {
                    steps.push("Answer()".to_string());
                    steps.push(format!("Playback({path})"));
                }
                None => tracing::warn!(
                    "tenant {slug}: {owner} ha il messaggio d'ingresso {}, inesistente o da registrare; saltato",
                    sound.escape_debug()
                ),
            }
        }
        let max_wait = queue.max_wait_s.map(|seconds| {
            in_range(
                slug,
                &owner,
                "l'attesa massima",
                seconds,
                &MAX_WAIT_RANGE,
                300,
            )
        });
        steps.extend(self.queue_sync_steps(queue));
        steps.extend(recording.queue_steps(queue));
        let options = recording.queue_options();
        steps.push(match max_wait {
            Some(seconds) => format!("Queue({slug}-{number},{options},,,{seconds})"),
            None if options.is_empty() => format!("Queue({slug}-{number})"),
            None => format!("Queue({slug}-{number},{options})"),
        });
        steps.push("Set(QUEUE_PRIO=)".to_string());

        let hangup = Destination::new(DestinationKind::Hangup, "");
        let mut exits: Vec<(&str, &[&str], Destination)> = Vec::new();
        if max_wait.is_some() {
            let exit = queue.on_timeout.as_ref().unwrap_or(&hangup);
            exits.push((
                "timeout",
                &["TIMEOUT"],
                self.or_hangup(&owner, "tempo scaduto", exit),
            ));
        }
        if queue.max_len.is_some() {
            let exit = queue.on_full.as_ref().unwrap_or(&hangup);
            exits.push((
                "full",
                &["FULL"],
                self.or_hangup(&owner, "coda piena", exit),
            ));
        }
        if let Some(exit) = &queue.on_no_agents {
            exits.push((
                "no_agents",
                &["JOINEMPTY", "LEAVEEMPTY", "JOINUNAVAIL", "LEAVEUNAVAIL"],
                self.or_hangup(&owner, "nessun operatore", exit),
            ));
        }
        for (reason, statuses, _) in &exits {
            let any: Vec<String> = statuses
                .iter()
                .map(|status| format!("\"${{QUEUESTATUS}}\"=\"{status}\""))
                .collect();
            steps.push(format!("GotoIf($[{}]?{reason})", any.join(" | ")));
        }
        steps.push(DIAL_HANGUP.to_string());
        for (reason, _, destination) in &exits {
            steps.push(format!(
                "({reason})UserEvent(YggStep,kind: queue_exit,queue: {number},name: {name},reason: {reason},destination: {},target: {})",
                destination.kind.as_storage_str(),
                destination.number
            ));
            steps.extend(self.steps(&owner, destination, None));
        }
        let mut out = format!("[{}]\n", queue_context(slug, number));
        exten_block_into(&mut out, "s", &steps);
        out.push('\n');
        out
    }

    /// Passi prima di `Queue`, così `joinempty` decide sullo stato vero:
    /// - per ogni operatore che può occupare una postazione, [`desk_device`]
    ///   diventa `NOT_INUSE` se la postazione confermata in AstDB è
    ///   raggiungibile, altrimenti `UNAVAILABLE`. Vale anche dopo un riavvio
    ///   e per chi è entrato prima. L'occupato non passa da qui, perché un
    ///   valore scritto ora resterebbe vecchio: lo controlla `sys_agent`;
    /// - per ogni membro fisso, la pausa salvata in AstDB ([`pause_key`]).
    fn queue_sync_steps(&self, queue: &Queue) -> Vec<String> {
        let slug = self.slug;
        let number = queue.number.as_str();
        let known = |agent: &&String| {
            validate_identifier(agent).is_ok() && self.extension_numbers.contains(agent.as_str())
        };
        let agents: BTreeSet<&String> = queue
            .members
            .iter()
            .chain(&queue.dynamic_agents)
            .filter(known)
            .filter(|agent| self.desk_occupants.contains(agent.as_str()))
            .collect();
        let mut steps = Vec::new();
        for (index, agent) in agents.into_iter().enumerate() {
            // `YGG_DS` vale `UNAVAILABLE` subito dopo la lettura di `YGG_AT`,
            // prima dei salti del controllo.
            let mut check = desk_check_steps(slug, agent, &format!("d{index}"));
            check.insert(1, "Set(YGG_DS=UNAVAILABLE)".to_string());
            steps.extend(check);
            steps.extend([
                format!("GotoIf($[! ${{DIALPLAN_EXISTS(tenant-{slug}-desk_${{YGG_AT}})}}]?d{index})"),
                format!("Set(YGG_DS=${{DEVICE_STATE(PJSIP/{slug}-${{YGG_AT}})}})"),
                format!(
                    "(d{index})Set(DEVICE_STATE({})=${{IF($[\"${{YGG_DS}}\"=\"UNAVAILABLE\" | \"${{YGG_DS}}\"=\"INVALID\" | \"${{YGG_DS}}\"=\"UNKNOWN\"]?UNAVAILABLE:NOT_INUSE)}})",
                    desk_device(slug, agent)
                ),
            ]);
        }
        for (index, member) in queue.members.iter().filter(known).enumerate() {
            steps.extend([
                format!(
                    "GotoIf($[\"${{DB({})}}\"!=\"1\"]?r{index})",
                    pause_key(slug, number, member)
                ),
                format!(
                    "PauseQueueMember({slug}-{number},{})",
                    agent_interface(slug, member)
                ),
                format!("(r{index})NoOp()"),
            ]);
        }
        steps
    }

    /// Codici del telefono: restituisce gli `exten` per il context interno e
    /// i context che li eseguono. Ogni codice passa da [`caller_steps`] e
    /// salta all'exten di chi chiama nel context del codice: senza quell'exten
    /// (non autorizzato) sente il rifiuto e non cambia nulla.
    /// - `*45{coda}`: entra se è fuori, esce se è dentro;
    /// - `*45`: se è già in tutte le code autorizzate esce da tutte,
    ///   altrimenti entra in quelle che mancano;
    /// - `*46`: se è in pausa in tutte le code in cui è entrato (fisso o
    ///   autorizzato) riprende, altrimenti va in pausa su tutte;
    /// - `*21`: inverte `ygg/{slug}/followme/{interno}`, per chi ha un
    ///   follow-me;
    /// - `*77{codice}`: 1-4 cifre, per chi ha `can_record_sounds`, entra
    ///   nell'applicazione ARI [`RECORD_APP`] con tenant e codice.
    ///
    /// L'appartenenza si legge con `QUEUE_MEMBER_LIST` e `FIELDNUM`, e solo
    /// per un membro `QUEUE_MEMBER(…,paused,…)`: su un non membro scrive un
    /// errore nel log (provato su Asterisk 22.11).
    pub(super) fn service_codes(
        &self,
        extensions: &[Extension],
        follow_me: &HashMap<&str, &FollowMe>,
    ) -> (String, String) {
        let slug = self.slug;
        let codes = format!("tenant-{slug}-sys_codes");
        let denied = format!("Goto({codes},denied,1)");
        let prologue = || {
            vec![
                "Answer()".to_string(),
                format!("Set(CHANNEL(language)={})", self.language),
            ]
        };
        // Salta all'exten di chi chiama in `context`, oppure al rifiuto.
        let route = |context: &str| {
            let mut steps = caller_steps(slug);
            steps.push(format!(
                "GotoIf($[${{DIALPLAN_EXISTS({context},${{YGG_AGENT}},1)}}]?{context},${{YGG_AGENT}},1)"
            ));
            steps.push(denied.clone());
            steps
        };
        let known = |agent: &&String| {
            validate_identifier(agent).is_ok() && self.extension_numbers.contains(agent.as_str())
        };
        // Per coda, gli autorizzati a entrare: i fissi sono già dentro.
        let authorized: Vec<(&Queue, Vec<&String>)> = self
            .queues
            .iter()
            .map(|queue| {
                let agents = queue
                    .dynamic_agents
                    .iter()
                    .filter(known)
                    .filter(|agent| !queue.members.contains(agent))
                    .collect();
                (queue, agents)
            })
            .collect();
        // Dopo `read_list`: la posizione dell'operatore in `YGG_L`, 0 se è fuori.
        let member_test =
            |agent: &str| format!("${{FIELDNUM(YGG_L,\\,,{})}}", agent_interface(slug, agent));
        let read_list = |queue: &str| format!("Set(YGG_L=${{QUEUE_MEMBER_LIST({slug}-{queue})}})");

        let mut internal = String::new();
        let mut contexts = String::new();
        let mut all: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        let mut everywhere: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        for (queue, agents) in &authorized {
            let number = queue.number.as_str();
            for member in queue.members.iter().filter(known) {
                everywhere.entry(member).or_default().push(number);
            }
            for agent in agents {
                all.entry(agent).or_default().push(number);
                everywhere.entry(agent).or_default().push(number);
            }
            if !number.bytes().all(|b| b.is_ascii_digit()) {
                continue;
            }
            let context = queue_agents_context(slug, number);
            exten_block_into(&mut internal, &format!("*45{number}"), &route(&context));
            let mut text = format!("[{context}]\n");
            for agent in agents {
                let mut steps = prologue();
                steps.push(read_list(number));
                steps.push(format!("GotoIf($[{} > 0]?out)", member_test(agent)));
                steps.push(add_member(slug, number, agent));
                steps.push(format!("Set(DB({})=0)", pause_key(slug, number, agent)));
                steps.push(format!("Playback({AGENT_IN_SOUND})"));
                steps.push(DIAL_HANGUP.to_string());
                steps.push(format!(
                    "(out)RemoveQueueMember({slug}-{number},{})",
                    agent_interface(slug, agent)
                ));
                steps.push(format!("Set(DB({})=0)", pause_key(slug, number, agent)));
                steps.push(format!("Playback({AGENT_OUT_SOUND})"));
                steps.push(DIAL_HANGUP.to_string());
                exten_block_into(&mut text, agent, &steps);
            }
            text.push('\n');
            contexts.push_str(&text);
        }

        if !self.queues.is_empty() {
            let context = format!("tenant-{slug}-sys_qall");
            exten_block_into(&mut internal, "*45", &route(&context));
            let mut text = format!("[{context}]\n");
            for (agent, queues) in &all {
                let mut steps = prologue();
                steps.push("Set(YGG_N=0)".to_string());
                for queue in queues {
                    steps.push(read_list(queue));
                    steps.push(format!(
                        "Set(YGG_N=$[${{YGG_N}} + ({} > 0)])",
                        member_test(agent)
                    ));
                }
                steps.push(format!("GotoIf($[${{YGG_N}} = {}]?out)", queues.len()));
                for (index, queue) in queues.iter().enumerate() {
                    steps.push(read_list(queue));
                    steps.push(format!("GotoIf($[{} > 0]?a{index})", member_test(agent)));
                    steps.push(add_member(slug, queue, agent));
                    steps.push(format!("Set(DB({})=0)", pause_key(slug, queue, agent)));
                    steps.push(format!("(a{index})NoOp()"));
                }
                steps.push(format!("Playback({AGENT_IN_SOUND})"));
                steps.push(DIAL_HANGUP.to_string());
                for (index, queue) in queues.iter().enumerate() {
                    let step = format!(
                        "RemoveQueueMember({slug}-{queue},{})",
                        agent_interface(slug, agent)
                    );
                    steps.push(if index == 0 {
                        format!("(out){step}")
                    } else {
                        step
                    });
                    steps.push(format!("Set(DB({})=0)", pause_key(slug, queue, agent)));
                }
                steps.push(format!("Playback({AGENT_OUT_SOUND})"));
                steps.push(DIAL_HANGUP.to_string());
                exten_block_into(&mut text, agent, &steps);
            }
            text.push('\n');
            contexts.push_str(&text);

            let context = format!("tenant-{slug}-sys_qpause");
            exten_block_into(&mut internal, "*46", &route(&context));
            let mut text = format!("[{context}]\n");
            for (agent, queues) in &everywhere {
                let interface = agent_interface(slug, agent);
                let mut steps = prologue();
                // In quante code è dentro, e in quante non è in pausa.
                steps.push("Set(YGG_T=0)".to_string());
                steps.push("Set(YGG_N=0)".to_string());
                for (index, queue) in queues.iter().enumerate() {
                    steps.push(read_list(queue));
                    steps.push(format!("GotoIf($[{} = 0]?n{index})", member_test(agent)));
                    steps.push("Set(YGG_T=$[${YGG_T} + 1])".to_string());
                    // La pausa di un fisso dopo un riavvio di Asterisk.
                    let key = pause_key(slug, queue, agent);
                    steps.push(format!("GotoIf($[\"${{DB({key})}}\"!=\"1\"]?k{index})"));
                    steps.push(format!("PauseQueueMember({slug}-{queue},{interface})"));
                    steps.push(format!("(k{index})NoOp()"));
                    steps.push(format!(
                        "Set(YGG_N=$[${{YGG_N}} + !${{QUEUE_MEMBER({slug}-{queue},paused,{interface})}}])"
                    ));
                    steps.push(format!("(n{index})NoOp()"));
                }
                steps.push(format!("GotoIf($[${{YGG_T}} = 0]?{codes},denied,1)"));
                steps.push("GotoIf($[${YGG_N} > 0]?pause)".to_string());
                steps.push(format!("UnpauseQueueMember(,{interface})"));
                for queue in queues {
                    steps.push(format!("Set(DB({})=0)", pause_key(slug, queue, agent)));
                }
                steps.push(format!("Playback({RESUMED_SOUND})"));
                steps.push(DIAL_HANGUP.to_string());
                steps.push(format!("(pause)PauseQueueMember(,{interface})"));
                for queue in queues {
                    steps.push(format!("Set(DB({})=1)", pause_key(slug, queue, agent)));
                }
                steps.push(format!("Playback({PAUSED_SOUND})"));
                steps.push(DIAL_HANGUP.to_string());
                exten_block_into(&mut text, agent, &steps);
            }
            text.push('\n');
            contexts.push_str(&text);
        }

        let followers: Vec<&Extension> = extensions
            .iter()
            .filter(|extension| follow_me.contains_key(extension.number.as_str()))
            .collect();
        if !followers.is_empty() {
            let context = format!("tenant-{slug}-sys_fm");
            exten_block_into(&mut internal, "*21", &route(&context));
            let mut text = format!("[{context}]\n");
            for extension in followers {
                let number = extension.number.as_str();
                let key = followme_key(slug, number);
                let mut steps = prologue();
                steps.extend([
                    format!(
                        "GotoIf($[{}]?off)",
                        follow_me_on_test(&key, follow_me[number].active_copy)
                    ),
                    format!("Set(DB({key})=1)"),
                    format!("Playback({FOLLOW_ME_ON_SOUND})"),
                    DIAL_HANGUP.to_string(),
                    format!("(off)Set(DB({key})=0)"),
                    format!("Playback({FOLLOW_ME_OFF_SOUND})"),
                    DIAL_HANGUP.to_string(),
                ]);
                exten_block_into(&mut text, number, &steps);
            }
            text.push('\n');
            contexts.push_str(&text);
        }

        let recorders: Vec<&str> = extensions
            .iter()
            .filter(|extension| {
                extension.can_record_sounds && validate_identifier(&extension.number).is_ok()
            })
            .map(|extension| extension.number.as_str())
            .collect();
        if !recorders.is_empty() {
            let context = format!("tenant-{slug}-sys_rec");
            let mut steps = caller_steps(slug);
            steps.extend([
                "Set(YGG_CODE=${FILTER(0-9,${EXTEN:3})})".to_string(),
                "GotoIf($[${LEN(${YGG_CODE})} > 4]?refuse)".to_string(),
                format!("GotoIf($[${{DIALPLAN_EXISTS({context},${{YGG_AGENT}},1)}}]?record)"),
                format!("(refuse){denied}"),
                format!("(record)Set(CHANNEL(language)={})", self.language),
                format!("Stasis({RECORD_APP},{slug},${{YGG_CODE}})"),
                DIAL_HANGUP.to_string(),
            ]);
            exten_block_into(&mut internal, super::SOUND_RECORD_PATTERN, &steps);
            let mut text = format!("[{context}]\n");
            for number in recorders {
                let _ = writeln!(text, "exten => {number},1,NoOp()");
            }
            text.push('\n');
            contexts.push_str(&text);
        }

        if !internal.is_empty() {
            let mut steps = prologue();
            steps.push(format!("Playback({DENIED_SOUND})"));
            steps.push(DIAL_HANGUP.to_string());
            let _ = writeln!(contexts, "[{codes}]");
            exten_block_into(&mut contexts, "denied", &steps);
            contexts.push('\n');
        }
        (internal, contexts)
    }

    /// Context `tenant-{slug}-sys_agent`: per ogni interno, i suoi telefoni
    /// e la postazione occupata, senza cellulare né follow-me, e l'hint che
    /// la coda legge come stato ([`agent_state`]). Con la postazione al
    /// telefono risponde `Busy`: il device della postazione dice solo se è
    /// raggiungibile. Solo se il tenant ha code.
    pub(super) fn agent_context(&self) -> String {
        if self.queues.is_empty() {
            return String::new();
        }
        let mut numbers: Vec<&str> = self
            .extension_numbers
            .iter()
            .copied()
            .filter(|number| validate_identifier(number).is_ok())
            .collect();
        numbers.sort_unstable();
        let mut text = format!("[tenant-{}-sys_agent]\n", self.slug);
        for number in numbers {
            let guarded = self.dnd_numbers.contains(number);
            let mut steps = Vec::new();
            if guarded {
                // Difesa oltre all'hint: un operatore in non disturbare non
                // squilla (spec §6.2 della presenza).
                steps.push(super::dnd::dnd_check(self.slug, number));
            }
            steps.extend(self.phone_steps(number, "", "", ""));
            let desk = self.desk_occupants.contains(number);
            if desk && let Some(dial) = steps.pop() {
                // Si arriva qui solo con una postazione confermata: gli
                // altri casi saltano all'etichetta `dial`.
                steps.push(format!(
                    "Set(YGG_DS=${{DEVICE_STATE(PJSIP/{}-${{YGG_AT}})}})",
                    self.slug
                ));
                steps.push("GotoIf($[\"${YGG_DS}\"=\"INUSE\" | \"${YGG_DS}\"=\"BUSY\" | \"${YGG_DS}\"=\"ONHOLD\" | \"${YGG_DS}\"=\"RINGINUSE\"]?busy)".to_string());
                steps.push(dial);
            }
            steps.push(DIAL_HANGUP.to_string());
            if desk {
                steps.push("(busy)Busy()".to_string());
            }
            if guarded {
                steps.push(super::dnd::dnd_busy_step());
            }
            exten_block_into(&mut text, number, &steps);
            let mut device = if self.web_numbers.contains(number) {
                format!("&PJSIP/{}", yggdrasil_ari::web_endpoint(self.slug, number))
            } else {
                String::new()
            };
            if desk {
                let _ = write!(device, "&{}", desk_device(self.slug, number));
            }
            if guarded {
                // In non disturbare lo stato combinato è `INUSE`: con
                // `ringinuse = no` la coda salta l'operatore. Spento vale
                // `UNAVAILABLE` e non copre un telefono non registrato:
                // il device della coda, non la spia (`NOT_INUSE` da spenta).
                let _ = write!(device, "&{}", super::dnd_queue_device(self.slug, number));
            }
            let _ = writeln!(
                text,
                "exten => {number},hint,PJSIP/{}-{number}{device}",
                self.slug
            );
        }
        text.push('\n');
        text
    }

    /// Context del follow-me dell'interno (`follow_me` da [`follow_me_of`]).
    ///
    /// Un solo `Dial` da `s` fa squillare insieme i telefoni (`phones`) e un
    /// canale `Local` per ogni passo `extension` o `external` (`x{n}`), che
    /// aspetta con `Wait` il suo turno e squilla per il suo tempo: così i
    /// telefoni dell'interno continuano a squillare durante i passi. Il
    /// `Dial` dura lo squillo iniziale più quelli dei passi; poi un passo
    /// finale (`ring_group`, `queue`) riceve la chiamata, con i telefoni
    /// ormai fermi.
    ///
    /// Il passo `extension` chiama i telefoni dell'altro interno, mai il suo
    /// follow-me: due interni che si coprono non girano in tondo. Il passo
    /// `external` esce da `ext_out` con la classe dell'interno, senza classe
    /// tutte le rotte (Ruling 5), impostata sempre sul canale del passo, e
    /// con `YGG_FM_EXT`/`YGG_FM_OUT`: su un trunk che non accetta numeri non
    /// suoi esce il numero dell'interno (Ruling 7, vedi `external_exten`).
    ///
    /// Senza un passo finale la catena finisce nella casella vocale
    /// dell'interno, con il saluto «non disponibile», se è attiva e se
    /// l'opzione «nessuna risposta» dell'interno è accesa (§8.1).
    pub(super) fn follow_me_dialplan(
        &self,
        extension: &Extension,
        follow_me: &FollowMe,
        mobile_together: Option<&str>,
    ) -> String {
        let slug = self.slug;
        let number = extension.number.as_str();
        let owner = format!("il follow-me dell'interno {number}");
        let context = follow_me_context(slug, number);
        let answer = follow_me_answer_context(slug, number);
        let marker = format!("UserEvent(YggStep,kind: follow_me,extension: {number}");
        let initial = in_range(
            slug,
            &owner,
            "lo squillo iniziale",
            follow_me.initial_ring_s,
            &INITIAL_RING_RANGE,
            15,
        );
        let class = match extension.class_of_service.as_deref() {
            None => ALL_ROUTES.to_string(),
            class => self.exit_class(&owner, class),
        };
        let outbound = extension
            .outbound_caller_id
            .as_deref()
            .filter(|caller_id| validate_caller_id(caller_id).is_ok())
            .unwrap_or_default();

        let mut legs: Vec<(String, Vec<String>)> = Vec::new();
        let mut delay = u32::from(initial);
        let mut final_step: Option<&Destination> = None;
        let mut position = 0;
        for step in &follow_me.steps {
            let destination = &step.destination;
            if matches!(
                destination.kind,
                DestinationKind::RingGroup | DestinationKind::Queue
            ) {
                final_step = Some(destination);
                break;
            }
            // I passi intermedi chiamano un interno o un numero esterno.
            if !matches!(
                destination.kind,
                DestinationKind::Extension | DestinationKind::External
            ) || !self.exists(destination)
                || destination.number == number
            {
                tracing::warn!(
                    "tenant {slug}: {owner}: il passo {} {} è inesistente o non valido; saltato",
                    destination.kind.as_storage_str(),
                    logged_target(destination)
                );
                continue;
            }
            position += 1;
            let ring = in_range(
                slug,
                &owner,
                "lo squillo",
                step.ring_s,
                &STEP_RING_RANGE,
                20,
            );
            let target = destination.number.as_str();
            let mut steps = vec![
                format!("Wait({delay})"),
                format!(
                    "{marker},result: step,step: {position},destination: {},target: {target})",
                    destination.kind.as_storage_str()
                ),
            ];
            if destination.kind == DestinationKind::External {
                self.want_follow_me_external(target, &class, &owner);
                let confirm = u8::from(follow_me.confirm_external);
                steps.extend([
                    format!("Set(__YGG_XCLASS={class})"),
                    format!("Set(__YGG_FM_EXT={number})"),
                    format!("Set(__YGG_FM_OUT={outbound})"),
                    dial_step(
                        slug,
                        &format!("Local/{target}@{}", external_context(slug)),
                        &ring.to_string(),
                        &format!("U({answer}^{position}^{confirm})"),
                    ),
                    DIAL_HANGUP.to_string(),
                ]);
            } else {
                // Il passo «interno» di un altro interno: in non disturbare
                // la sua gamba chiude senza squillare.
                steps.extend(self.guarded_phone_steps(
                    target,
                    "",
                    &ring.to_string(),
                    &format!("U({answer}^{position}^0)"),
                ));
            }
            legs.push((format!("x{position}"), steps));
            delay += u32::from(ring);
        }

        // I telefoni si fermano allo scadere della catena. La subroutine
        // `U()` gira prima che la gamba risulti risposta: il `Dial` esterno
        // resta aperto oltre, per chi risponde agli ultimi secondi e deve
        // ascoltare e confermare, e finisce appena tutte le gambe sono chiuse.
        let mut phones = self.phone_steps(
            number,
            &mobile_together
                .map(|target| format!("&Local/{target}@tenant-{slug}-mob_{number}"))
                .unwrap_or_default(),
            &delay.to_string(),
            &format!("U({answer}^0^0)"),
        );
        phones.push(DIAL_HANGUP.to_string());
        let confirms = follow_me.confirm_external
            && legs
                .iter()
                .any(|(_, leg)| leg.iter().any(|step| step.starts_with("Set(__YGG_FM_EXT=")));
        legs.insert(0, ("phones".to_string(), phones));
        let total = delay + if confirms { CONFIRM_MARGIN_S } else { 0 };

        let mut steps = hop_guard("follow_me", number, number);
        steps.push(format!("(go){marker},result: enter)"));
        let targets: Vec<String> = legs
            .iter()
            .map(|(leg, _)| format!("Local/{leg}@{context}"))
            .collect();
        steps.push(dial_step(slug, &targets.join("&"), &total.to_string(), ""));
        steps.push(format!("{marker},result: no_answer)"));
        match final_step {
            Some(destination) if self.exists(destination) => {
                steps.extend(self.steps(&owner, destination, None));
            }
            Some(destination) => {
                tracing::warn!(
                    "tenant {slug}: {owner}: il passo finale {} {} è inesistente o non valido; saltato",
                    destination.kind.as_storage_str(),
                    logged_target(destination)
                );
                steps.push(DIAL_HANGUP.to_string());
            }
            None if extension.vm_on_no_answer && self.boxes.contains_key(number) => {
                steps.push(super::vm::box_goto(slug, number, Greeting::Unavailable));
            }
            None => steps.push(DIAL_HANGUP.to_string()),
        }

        let mut text = format!("[{context}]\n");
        exten_block_into(&mut text, "s", &steps);
        for (leg, leg_steps) in &legs {
            exten_block_into(&mut text, leg, leg_steps);
        }
        text.push('\n');

        // Subroutine sul canale che risponde: ARG1 il passo, ARG2 1 se serve
        // la conferma.
        let mut answered = self.confirm_steps("ARG2").to_vec();
        answered.extend([
            format!("(ok){marker},result: answered,step: ${{ARG1}})"),
            "Return()".to_string(),
        ]);
        let _ = writeln!(text, "[{answer}]");
        exten_block_into(&mut text, "s", &answered);
        text.push('\n');
        text
    }

    /// Conferma «premi 1» sul canale che risponde (ring group e follow-me):
    /// con `${arg}` diverso da `1` salta a `ok`; altrimenti chiede il tasto e
    /// senza `1` rifiuta la chiamata (`GOSUB_RESULT=ABORT`).
    fn confirm_steps(&self, arg: &str) -> [String; 6] {
        [
            format!("GotoIf($[\"${{{arg}}}\"!=\"1\"]?ok)"),
            format!("Set(CHANNEL(language)={})", self.language),
            format!("Read(YGG_OK,{CONFIRM_SOUND},1,,2,5)"),
            "GotoIf($[\"${YGG_OK}\"=\"1\"]?ok)".to_string(),
            "Set(GOSUB_RESULT=ABORT)".to_string(),
            "Return()".to_string(),
        ]
    }

    /// Come [`AppTargets::want_external`], per un passo di un follow-me.
    fn want_follow_me_external(&self, number: &str, class: &str, owner: &str) {
        self.want_external(number, class, owner);
        self.used
            .borrow_mut()
            .follow_me_external
            .entry(number.to_string())
            .or_default()
            .entry(class.to_string())
            .or_default()
            .insert(owner.to_string());
    }

    /// Context degli audio usati come destinazione, del riaggancio e delle
    /// uscite esterne, dopo che tutte le destinazioni sono state scritte.
    pub(super) fn final_contexts(
        &self,
        routes: &RoutePlan<'_>,
        internal_numbers: &HashSet<&str>,
        trunks: &[Trunk],
        recording: &super::rec::TenantRecording<'_>,
    ) -> String {
        let slug = self.slug;
        // Una coda con il numero di un interno non ha un exten, ma una
        // destinazione può citarla. Le sue uscite possono citarne un'altra.
        let mut text = String::new();
        let mut written: BTreeSet<String> = BTreeSet::new();
        loop {
            let next = self
                .used
                .borrow()
                .shadowed_queues
                .iter()
                .find(|number| !written.contains(*number))
                .cloned();
            let Some(number) = next else {
                break;
            };
            if let Some(queue) = self.queues.iter().find(|queue| queue.number == number) {
                text.push_str(&self.queue_dialplan(queue, recording));
            }
            written.insert(number);
        }
        self.finished.set(true);
        let used = self.used.borrow();
        for name in &used.sounds {
            if let Some(path) = self.sounds.get(name.as_str()) {
                let steps = [
                    format!("UserEvent(YggStep,kind: sound,sound: {name})"),
                    format!("Playback({path})"),
                    DIAL_HANGUP.to_string(),
                ];
                let _ = writeln!(text, "[{}]", sound_context(slug, name));
                exten_block_into(&mut text, "s", &steps);
                text.push('\n');
            }
        }
        if used.voicemail_main {
            text.push_str(&super::vm::main_dialplan(slug, self.language));
        }
        if used.hangup {
            let steps = [
                "UserEvent(YggStep,kind: hangup)".to_string(),
                DIAL_HANGUP.to_string(),
            ];
            let _ = writeln!(text, "[{}]", hangup_context(slug));
            exten_block_into(&mut text, "s", &steps);
            text.push('\n');
        }
        if !used.external.is_empty() {
            let _ = writeln!(text, "[{}]", external_context(slug));
            for (number, requests) in &used.external {
                text.push_str(&self.external_exten(
                    number,
                    requests,
                    used.follow_me_external.get(number),
                    routes,
                    internal_numbers,
                    trunks,
                ));
            }
            text.push('\n');
        }
        text
    }

    /// Exten di `ext_out` per `number`: un ramo per ogni classe del tenant
    /// (e per «tutte le rotte») che lo fa uscire, poi il rifiuto. Un `warn`
    /// per ogni richiesta che finirà nel rifiuto.
    ///
    /// `follow_me`: le richieste, per classe, che vengono da un follow-me.
    /// Su quei rami chi esce è l'interno (`YGG_FM_EXT`, `YGG_FM_OUT`): se il
    /// trunk non accetta numeri non suoi esce il suo CallerID in uscita o,
    /// senza CallerID di rotta o di trunk, il suo numero, come il cellulare
    /// di oggi. Quindi la mancanza di un'identità (Ruling 7) non chiude il
    /// ramo per il follow-me, ma lo chiude a runtime per tutti gli altri.
    fn external_exten(
        &self,
        number: &str,
        requests: &BTreeMap<String, BTreeSet<String>>,
        follow_me: Option<&BTreeMap<String, BTreeSet<String>>>,
        routes: &RoutePlan<'_>,
        internal_numbers: &HashSet<&str>,
        trunks: &[Trunk],
    ) -> String {
        let slug = self.slug;
        let internal = super::is_internal_number(internal_numbers, number);
        let mut sorted: Vec<&str> = self.classes.iter().copied().collect();
        sorted.sort_unstable();
        let from_follow_me =
            |class: &str| follow_me.is_some_and(|classes| classes.contains_key(class));
        let mut branches: Vec<(&str, String, &OutboundRoute, bool, bool)> = Vec::new();
        // Classe → rotta e trunk che la chiudono perché non c'è un'identità
        // ammessa (Ruling 7).
        let mut no_identity: HashMap<&str, (&str, &str)> = HashMap::new();
        if !internal {
            for class in sorted.into_iter().map(Some).chain([None]) {
                let Some(allowed) = allowed_routes(class, routes) else {
                    continue;
                };
                let Some(route) = allowed
                    .iter()
                    .copied()
                    .find(|route| pattern_matches(&route.pattern, number))
                else {
                    continue;
                };
                let key = class.unwrap_or(ALL_ROUTES);
                let (foreign, missing) = match identity(route, trunks) {
                    Identity::Foreign => (true, false),
                    Identity::Fallback => (false, false),
                    Identity::Missing(trunk) => {
                        no_identity.insert(key, (route.name.as_str(), trunk));
                        if !from_follow_me(key) {
                            continue;
                        }
                        (false, true)
                    }
                };
                let context = match class {
                    Some(class) => format!("tenant-{slug}-cos_{class}"),
                    None => format!("tenant-{slug}"),
                };
                branches.push((key, context, route, foreign, missing));
            }
        }
        for (class, owners) in requests {
            let branch = branches.iter().find(|(known, ..)| known == class);
            if branch.is_some_and(|(.., missing)| !missing) {
                continue;
            }
            // Ramo aperto solo per il follow-me: il rifiuto vale per gli altri.
            let excluded = branch.and(follow_me).and_then(|classes| classes.get(class));
            let owners: Vec<&str> = owners
                .iter()
                .filter(|owner| !excluded.is_some_and(|set| set.contains(*owner)))
                .map(String::as_str)
                .collect();
            if owners.is_empty() {
                continue;
            }
            let why = if internal {
                "è un numero interno".to_string()
            } else if let Some((route, trunk)) = no_identity.get(class.as_str()) {
                format!(
                    "il trunk {trunk} della rotta in uscita {route} non accetta numeri non suoi e né la rotta né il trunk hanno un CallerID (uscirebbe il numero di chi chiama)"
                )
            } else if class.is_empty() {
                "manca la classe per le uscite esterne".to_string()
            } else {
                format!("nessuna rotta della classe {class} lo accetta")
            };
            tracing::warn!(
                "tenant {slug}: uscita esterna verso {number} da {} rifiutata: {why}",
                owners.join(", ")
            );
        }
        let mut steps: Vec<String> = branches
            .iter()
            .enumerate()
            .map(|(index, (class, ..))| {
                format!("GotoIf($[\"${{YGG_XCLASS}}\"=\"{class}\"]?c{})", index + 1)
            })
            .collect();
        let label = if branches.iter().any(|(.., missing)| *missing) {
            "(refuse)"
        } else {
            ""
        };
        steps.push(format!(
            "{label}UserEvent(YggStep,kind: external,number: {number},class: ${{FILTER(0-9a-zA-Z_*,${{YGG_XCLASS}})}},status: refused)"
        ));
        steps.push(DIAL_HANGUP.to_string());
        for (index, (class, context, route, foreign, missing)) in branches.iter().enumerate() {
            steps.push(format!(
                "(c{}){}",
                index + 1,
                format_args!(
                    "UserEvent(YggStep,kind: external,number: {number},class: {class},route: {},status: ok)",
                    route.name
                )
            ));
            if *missing {
                steps.push("GotoIf($[\"${YGG_FM_EXT}\"=\"\"]?refuse)".to_string());
            }
            let personal = from_follow_me(class);
            // Chi chiama non è un interno: le regole su chi chiama non
            // valgono, e `CHANNEL(endpoint)` su un canale `Local` è un
            // errore (vedi `outbound_route_context`). Per il follow-me è
            // l'interno.
            steps.push(if personal {
                "Set(YGG_CALLER=${IF($[\"${YGG_FM_EXT}\"!=\"\"]?${YGG_FM_EXT}:-)})".to_string()
            } else {
                "Set(YGG_CALLER=-)".to_string()
            });
            // Con un trunk che accetta numeri non suoi esce chi chiama: il
            // CallerID in uscita dell'interno se c'è (`YGG_OUT_CID` del suo
            // endpoint), altrimenti il numero del chiamante.
            if *foreign {
                steps.push("Set(YGG_OUT_CID=${IF($[\"${YGG_OUT_CID}\"!=\"\"]?${YGG_OUT_CID}:${FILTER(0-9+,${CALLERID(num)})})})".to_string());
            } else if personal {
                // Il ripiego del follow-me: il CallerID dell'interno, poi
                // quello della rotta o del trunk, infine il suo numero.
                steps.push("Set(YGG_OUT_CID=${YGG_FM_OUT})".to_string());
                steps.push("Set(CALLERID(num)=${IF($[\"${YGG_FM_EXT}\"!=\"\"]?${YGG_FM_EXT}:${FILTER(0-9+,${CALLERID(num)})})})".to_string());
            } else {
                steps.push("Set(YGG_OUT_CID=)".to_string());
            }
            steps.push(format!("Goto({context},{number},1)"));
        }
        exten_block(number, &steps)
    }
}

/// Con quale numero esce una chiamata rinviata fuori dalla rotta `route`.
enum Identity<'t> {
    /// Ogni trunk utilizzabile della rotta accetta numeri non suoi: esce il
    /// numero di chi chiama davvero.
    Foreign,
    /// Esce il CallerID di ripiego della rotta (quello della rotta, poi del
    /// trunk); i trunk senza ripiego accettano numeri non loro.
    Fallback,
    /// Il trunk non accetta numeri non suoi e né la rotta né il trunk hanno
    /// un CallerID: il ripiego del pezzo 1 sarebbe il numero di chi chiama,
    /// quindi l'uscita è rifiutata (Ruling 7).
    Missing(&'t str),
}

fn identity<'t>(route: &OutboundRoute, trunks: &'t [Trunk]) -> Identity<'t> {
    let used: Vec<&Trunk> = route
        .fallback
        .trunks
        .iter()
        .chain(route.rules.iter().flat_map(|rule| &rule.group.trunks))
        .filter_map(|name| trunks.iter().find(|trunk| &trunk.name == name))
        .collect();
    if !used.is_empty() && used.iter().all(|trunk| trunk.accepts_foreign_cli) {
        return Identity::Foreign;
    }
    let valid = |caller_id: &Option<String>| {
        caller_id
            .as_deref()
            .is_some_and(|caller_id| validate_caller_id(caller_id).is_ok())
    };
    match used.iter().find(|trunk| {
        !trunk.accepts_foreign_cli && !valid(&route.caller_id) && !valid(&trunk.caller_id)
    }) {
        Some(trunk) => Identity::Missing(trunk.name.as_str()),
        None => Identity::Fallback,
    }
}

/// Coppie (rotta, trunk) su cui una chiamata rinviata fuori da un IVR, un
/// ring group o una rotta in entrata è rifiutata (Ruling 7): il trunk non
/// accetta numeri non suoi e né la rotta né il trunk hanno un CallerID. Il
/// pannello le segnala.
pub fn refused_external_identities(
    routes: &[OutboundRoute],
    trunks: &[Trunk],
) -> Vec<(String, String)> {
    routes
        .iter()
        .filter_map(|route| match identity(route, trunks) {
            Identity::Missing(trunk) => Some((route.name.clone(), trunk.to_string())),
            _ => None,
        })
        .collect()
}

/// La coppia (rotta, trunk) che rifiuta l'uscita esterna verso `number`
/// (Ruling 7), se c'è. Come in `external_exten` conta solo la prima
/// rotta generata, in ordine di priorità (`routes` è ordinata), che
/// corrisponde al numero e che `allowed` permette (`None`: tutte, come un
/// interno senza classe). Il pannello la segnala sul passo interessato.
pub fn refused_exits_for_number(
    number: &str,
    allowed: Option<&[String]>,
    routes: &[OutboundRoute],
    trunks: &[Trunk],
) -> Vec<(String, String)> {
    let usable: Vec<Trunk> = trunks
        .iter()
        .filter(|trunk| super::trunk_skip_reason(trunk).is_none())
        .cloned()
        .collect();
    routes
        .iter()
        .filter(|route| super::route_check(route, &usable).is_ok())
        .filter(|route| allowed.is_none_or(|names| names.contains(&route.name)))
        .find(|route| super::pattern_matches(&route.pattern, number))
        .and_then(|route| match identity(route, trunks) {
            Identity::Missing(trunk) => Some((route.name.clone(), trunk.to_string())),
            _ => None,
        })
        .into_iter()
        .collect()
}

/// Il bersaglio di una destinazione per i log: il numero o il nome
/// dell'elemento, mai un numero esterno (un numero di telefono non va nei
/// log).
pub(super) fn logged_target(destination: &Destination) -> String {
    match destination.kind {
        DestinationKind::External => "(numero esterno)".to_string(),
        _ => destination.number.escape_debug().to_string(),
    }
}

/// Il follow-me di `extension` se la generazione può usarlo: non su una
/// postazione, con un numero e una catena validi. Altrimenti `None` con un
/// `warn`, e l'interno squilla come senza follow-me.
pub(super) fn follow_me_of<'e>(slug: &str, extension: &'e Extension) -> Option<&'e FollowMe> {
    let follow_me = extension.follow_me.as_ref()?;
    let number = extension.number.as_str();
    if extension.hot_desk || validate_identifier(number).is_err() {
        tracing::warn!(
            "tenant {slug}: l'interno {} è una postazione o ha un numero non valido; follow-me ignorato",
            number.escape_debug()
        );
        return None;
    }
    if let Err(error) = validate_follow_me(number, follow_me) {
        tracing::warn!(
            "tenant {slug}: il follow-me dell'interno {number} non è valido ({error}); ignorato"
        );
        return None;
    }
    Some(follow_me)
}

/// Il cellulare «insieme» dell'interno, che squilla con i suoi telefoni
/// anche nel follow-me.
pub(super) fn together_mobile(mobile: Option<(&str, MobileMode)>) -> Option<&str> {
    match mobile {
        Some((target, MobileMode::Together)) => Some(target),
        _ => None,
    }
}

/// Espressione «il follow-me è attivo»: decide la chiave di AstDB (`1` o
/// `0`); a chiave assente vale la copia scritta nel dialplan, così un
/// follow-me migrato funziona anche prima della semina (Ruling R10).
pub(super) fn follow_me_on_test(key: &str, active_copy: bool) -> String {
    if active_copy {
        format!("\"${{DB({key})}}\"!=\"0\"")
    } else {
        format!("\"${{DB({key})}}\"=\"1\"")
    }
}

/// Passo prima del `Dial` dell'interno: con il follow-me attivo (vedi
/// [`follow_me_on_test`]) la chiamata passa al suo context.
pub(super) fn follow_me_check(slug: &str, number: &str, active_copy: bool) -> String {
    format!(
        "GotoIf($[{}]?{},s,1)",
        follow_me_on_test(&followme_key(slug, number), active_copy),
        follow_me_context(slug, number)
    )
}

/// Context `ygg-queue`: operatori e stato delle code per `yggdrasil` via ARI,
/// come `ygg-astdb` (fuori da ogni tenant e mai incluso: ci arriva solo un
/// canale `Local/answer@ygg-queue` creato via ARI, la cui parte `;1` esegue
/// `run` con le variabili). Richiesta: `YGG_REQ`, `YGG_OP` (`add`, `remove`,
/// `pause`, `resume`, `read`), `YGG_SLUG`, `YGG_QUEUE` (numero) e `YGG_EXT`
/// (interno, che deve avere il suo exten in `sys_agent`, tranne per `remove`:
/// un interno cancellato deve poter uscire). Risposta:
/// `UserEvent(YggQueue,req: …,status: ok,result: …)` con l'esito di Asterisk
/// o `status: error`; `read` manda un evento `status: item` per membro
/// (interno, pausa, stato del telefono) e chiude con il conteggio, le
/// chiamate in attesa e `exists` (0 se Asterisk non ha caricato la coda). Un elenco che `Set` troncherebbe (vedi `ygg-astdb`)
/// chiude con `reason: size`.
pub(super) fn queue_control_context() -> String {
    "[ygg-queue]\n\
     exten => answer,1,Answer()\n\
     same => n,Wait(10)\n\
     same => n,Hangup()\n\
     exten => run,1,Set(YGG_R=${FILTER(0-9a-zA-Z,${YGG_REQ})})\n\
     same => n,Set(YGG_S=${FILTER(-0-9a-z,${YGG_SLUG})})\n\
     same => n,Set(YGG_Q=${FILTER(0-9a-zA-Z_,${YGG_QUEUE})})\n\
     same => n,Set(YGG_X=${FILTER(0-9a-zA-Z_,${YGG_EXT})})\n\
     same => n,Set(YGG_O=${FILTER(a-z,${YGG_OP})})\n\
     same => n,GotoIf($[\"${YGG_R}\"=\"\" | \"${YGG_S}\"=\"\" | \"${YGG_Q}\"=\"\"]?bad)\n\
     same => n,GotoIf($[\"${YGG_O}\"=\"read\"]?read)\n\
     same => n,GotoIf($[\"${YGG_X}\"=\"\"]?bad)\n\
     same => n,Set(YGG_I=Local/${YGG_X}@tenant-${YGG_S}-sys_agent/n)\n\
     same => n,GotoIf($[\"${YGG_O}\"=\"remove\"]?remove)\n\
     same => n,GotoIf($[! ${DIALPLAN_EXISTS(tenant-${YGG_S}-sys_agent,${YGG_X},1)}]?bad)\n\
     same => n,GotoIf($[\"${YGG_O}\"=\"add\"]?add)\n\
     same => n,GotoIf($[\"${YGG_O}\"=\"pause\"]?pause)\n\
     same => n,GotoIf($[\"${YGG_O}\"=\"resume\"]?resume)\n\
     same => n(bad),UserEvent(YggQueue,req: ${YGG_R},status: error)\n\
     same => n,Hangup()\n\
     same => n(add),AddQueueMember(${YGG_S}-${YGG_Q},${YGG_I},0,,${YGG_X},hint:${YGG_X}@tenant-${YGG_S}-sys_agent)\n\
     same => n,GotoIf($[\"${AQMSTATUS}\"!=\"ADDED\"]?added)\n\
     same => n,Set(DB(ygg/${YGG_S}/qpause/${YGG_Q}/${YGG_X})=0)\n\
     same => n(added),UserEvent(YggQueue,req: ${YGG_R},status: ok,result: ${AQMSTATUS})\n\
     same => n,Hangup()\n\
     same => n(remove),RemoveQueueMember(${YGG_S}-${YGG_Q},${YGG_I})\n\
     same => n,GotoIf($[\"${RQMSTATUS}\"!=\"REMOVED\"]?removed)\n\
     same => n,Set(DB(ygg/${YGG_S}/qpause/${YGG_Q}/${YGG_X})=0)\n\
     same => n(removed),UserEvent(YggQueue,req: ${YGG_R},status: ok,result: ${RQMSTATUS})\n\
     same => n,Hangup()\n\
     same => n(pause),PauseQueueMember(${YGG_S}-${YGG_Q},${YGG_I})\n\
     same => n,GotoIf($[\"${PQMSTATUS}\"!=\"PAUSED\"]?paused)\n\
     same => n,Set(DB(ygg/${YGG_S}/qpause/${YGG_Q}/${YGG_X})=1)\n\
     same => n(paused),UserEvent(YggQueue,req: ${YGG_R},status: ok,result: ${PQMSTATUS})\n\
     same => n,Hangup()\n\
     same => n(resume),UnpauseQueueMember(${YGG_S}-${YGG_Q},${YGG_I})\n\
     same => n,GotoIf($[\"${UPQMSTATUS}\"!=\"UNPAUSED\"]?resumed)\n\
     same => n,Set(DB(ygg/${YGG_S}/qpause/${YGG_Q}/${YGG_X})=0)\n\
     same => n(resumed),UserEvent(YggQueue,req: ${YGG_R},status: ok,result: ${UPQMSTATUS})\n\
     same => n,Hangup()\n\
     same => n(read),Set(YGG_L=${QUEUE_MEMBER_LIST(${YGG_S}-${YGG_Q})})\n\
     same => n,GotoIf($[${LEN(${YGG_L})} >= 4000]?toolong)\n\
     same => n,Set(YGG_N=1)\n\
     same => n(next),Set(YGG_C=${CUT(YGG_L,\\,,${YGG_N})})\n\
     same => n,GotoIf($[${LEN(${YGG_C})} = 0]?done)\n\
     same => n,Set(YGG_E=${CUT(YGG_C,@,1)})\n\
     same => n,Set(YGG_E=${FILTER(0-9a-zA-Z_,${YGG_E:6})})\n\
     same => n,GotoIf($[\"${DB(ygg/${YGG_S}/qpause/${YGG_Q}/${YGG_E})}\"!=\"1\"]?state)\n\
     same => n,PauseQueueMember(${YGG_S}-${YGG_Q},${YGG_C})\n\
     same => n(state),Set(YGG_T=${EXTENSION_STATE(${YGG_E}@tenant-${YGG_S}-sys_agent)})\n\
     same => n,Set(YGG_A=${FILTER(0-9a-zA-Z_,${DB(ygg/${YGG_S}/at/${YGG_E})})})\n\
     same => n,GotoIf($[\"${YGG_A}\"=\"\"]?item)\n\
     same => n,GotoIf($[\"${FILTER(0-9a-zA-Z_,${DB(ygg/${YGG_S}/hotdesk/${YGG_A})})}\"!=\"${YGG_E}\"]?item)\n\
     same => n,Set(YGG_DS=${DEVICE_STATE(PJSIP/${YGG_S}-${YGG_A})})\n\
     same => n,GotoIf($[\"${YGG_DS}\"=\"INUSE\" | \"${YGG_DS}\"=\"BUSY\" | \"${YGG_DS}\"=\"ONHOLD\" | \"${YGG_DS}\"=\"RINGINUSE\"]?deskbusy)\n\
     same => n,Goto(item)\n\
     same => n(deskbusy),Set(YGG_T=INUSE)\n\
     same => n(item),UserEvent(YggQueue,req: ${YGG_R},status: item,member: ${YGG_E},paused: ${QUEUE_MEMBER(${YGG_S}-${YGG_Q},paused,${YGG_C})},state: ${YGG_T})\n\
     same => n,Set(YGG_N=$[${YGG_N} + 1])\n\
     same => n,Goto(next)\n\
     same => n(done),UserEvent(YggQueue,req: ${YGG_R},status: ok,count: $[${YGG_N} - 1],waiting: ${QUEUE_WAITING_COUNT(${YGG_S}-${YGG_Q})},exists: ${QUEUE_EXISTS(${YGG_S}-${YGG_Q})})\n\
     same => n,Hangup()\n\
     same => n(toolong),UserEvent(YggQueue,req: ${YGG_R},status: error,reason: size)\n\
     same => n,Hangup()\n\n"
        .to_string()
}

/// Context `ygg-followme`: attiva (`YGG_OP=on`), disattiva (`off`) o semina
/// (`seed`: scrive `1` solo se la chiave manca, nella stessa esecuzione) il
/// follow-me dell'interno `YGG_EXT` del tenant `YGG_SLUG` per `yggdrasil`
/// via ARI, come `ygg-astdb`. Risponde con lo stato che resta in AstDB:
/// `UserEvent(YggFollowMe,req: …,status: ok,active: 0|1)` o `status: error`.
pub(super) fn follow_me_control_context() -> String {
    "[ygg-followme]\n\
     exten => answer,1,Answer()\n\
     same => n,Wait(10)\n\
     same => n,Hangup()\n\
     exten => run,1,Set(YGG_R=${FILTER(0-9a-zA-Z,${YGG_REQ})})\n\
     same => n,Set(YGG_S=${FILTER(-0-9a-z,${YGG_SLUG})})\n\
     same => n,Set(YGG_X=${FILTER(0-9a-zA-Z_,${YGG_EXT})})\n\
     same => n,Set(YGG_O=${FILTER(a-z,${YGG_OP})})\n\
     same => n,GotoIf($[\"${YGG_R}\"=\"\" | \"${YGG_S}\"=\"\" | \"${YGG_X}\"=\"\"]?bad)\n\
     same => n,GotoIf($[! ${DIALPLAN_EXISTS(tenant-${YGG_S}-sys_internal,${YGG_X},1)}]?bad)\n\
     same => n,GotoIf($[\"${YGG_O}\"=\"on\"]?on)\n\
     same => n,GotoIf($[\"${YGG_O}\"=\"off\"]?off)\n\
     same => n,GotoIf($[\"${YGG_O}\"=\"seed\"]?seed)\n\
     same => n(bad),UserEvent(YggFollowMe,req: ${YGG_R},status: error)\n\
     same => n,Hangup()\n\
     same => n(on),Set(DB(ygg/${YGG_S}/followme/${YGG_X})=1)\n\
     same => n,UserEvent(YggFollowMe,req: ${YGG_R},status: ok,active: 1)\n\
     same => n,Hangup()\n\
     same => n(off),Set(DB(ygg/${YGG_S}/followme/${YGG_X})=0)\n\
     same => n,UserEvent(YggFollowMe,req: ${YGG_R},status: ok,active: 0)\n\
     same => n,Hangup()\n\
     same => n(seed),GotoIf($[${DB_EXISTS(ygg/${YGG_S}/followme/${YGG_X})}]?seeded)\n\
     same => n,Set(DB(ygg/${YGG_S}/followme/${YGG_X})=1)\n\
     same => n(seeded),UserEvent(YggFollowMe,req: ${YGG_R},status: ok,active: ${DB(ygg/${YGG_S}/followme/${YGG_X})})\n\
     same => n,Hangup()\n\n"
        .to_string()
}
