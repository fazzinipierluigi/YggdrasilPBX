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
//!   «tutte le rotte» (un interno senza classe, per il follow-me).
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
//! - `kind: sound,sound: {nome}`; `kind: hangup`;
//! - `kind: external,number: {numero},class: {classe},route: {rotta},status: ok`
//!   o `…,class: {classe},status: refused`;
//! - `kind: hop_limit,element: {ivr|ring_group},name: {nome},number: {numero},hops: 20`.
//!
//! Salti: `YGG_HOPS` cresce all'ingresso di ogni IVR e ring group; oltre
//! [`MAX_HOPS`] la chiamata si chiude con `kind: hop_limit`. Ogni scelta
//! DTMF (opzione o composizione diretta) lo azzera (Ruling 4): solo i giri
//! che non aspettano un tasto chiudono la chiamata.
//!
//! Riferimenti spariti (documenti modificati a mano, cancellazioni non
//! controllate): un'opzione verso un elemento inesistente è tolta (il tasto
//! diventa non valido), «nessuna scelta», «non valida» e «nessuna risposta»
//! verso un elemento inesistente riagganciano; sempre con un `warn`.

use super::{
    RoutePlan, allowed_routes, contacts_steps, context_name, desk_steps, exten_block,
    pattern_matches,
};
use crate::ivr::{IVR_ATTEMPTS_RANGE, IVR_OPTION_KEYS, IVR_REPEATS_RANGE, IVR_TIMEOUT_RANGE, Ivr};
use crate::ring_group::{RING_SECONDS_RANGE, RingGroup, RingMember, RingStrategy};
use crate::route::{Destination, DestinationKind, OutboundRoute, validate_destination};
use crate::settings::SystemLanguage;
use crate::sound::{Sound, SoundOrigin, sound_dir};
use crate::trunk::Trunk;
use crate::validation::{
    validate_caller_id, validate_cid_prefix, validate_external_number, validate_identifier,
};
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::Path;

/// Salti automatici (IVR, ring group) ammessi in una chiamata.
pub(super) const MAX_HOPS: u32 = 20;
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

/// Il `Goto` verso una destinazione già controllata, uguale per rotte in
/// entrata, regole orarie, IVR, ring group, code e follow-me. Interni e
/// code passano dal loro exten nel context interno; `external` dall'exten
/// del numero in `tenant-{slug}-ext_out`, che legge la classe da
/// `YGG_XCLASS` (vedi [`AppTargets::steps`]). La priorità di una
/// destinazione `queue` (`Destination::priority`) non entra qui: la
/// aggiunge il Task 6 con `Set(QUEUE_PRIO=…)` prima del `Goto`.
pub(super) fn destination_goto(slug: &str, destination: &Destination) -> String {
    let number = destination.number.as_str();
    match destination.kind {
        DestinationKind::Extension | DestinationKind::Queue => {
            format!("Goto(tenant-{slug}-sys_internal,{number},1)")
        }
        DestinationKind::Ivr => format!("Goto({},s,1)", ivr_context(slug, number)),
        DestinationKind::RingGroup => format!("Goto({},s,1)", ring_group_context(slug, number)),
        DestinationKind::Sound => format!("Goto({},s,1)", sound_context(slug, number)),
        DestinationKind::Hangup => format!("Goto({},s,1)", hangup_context(slug)),
        DestinationKind::External => format!("Goto({},{number},1)", external_context(slug)),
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
        "Hangup()".to_string(),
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
    pub queue_numbers: &'a HashSet<&'a str>,
    pub ivrs: BTreeMap<&'a str, &'a Ivr>,
    pub ring_groups: BTreeMap<&'a str, &'a RingGroup>,
    /// Audio con un file, e il suo percorso assoluto senza estensione.
    pub sounds: HashMap<&'a str, String>,
    pub classes: HashSet<&'a str>,
    /// Quello che le destinazioni scritte chiedono. [`AppTargets::steps`]
    /// lo riempie, [`AppTargets::final_contexts`] lo legge: va chiamata dopo
    /// tutte le destinazioni (`finished` lo controlla nei build di debug).
    used: RefCell<Used>,
    finished: Cell<bool>,
}

#[derive(Default)]
struct Used {
    hangup: bool,
    sounds: BTreeSet<String>,
    /// Numero esterno → classi (testo di `YGG_XCLASS`, vuoto = nessuna)
    /// con cui lo si chiede, e chi lo chiede.
    external: BTreeMap<String, BTreeMap<String, BTreeSet<String>>>,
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
        queue_numbers: &'a HashSet<&'a str>,
        ivrs: &'a [Ivr],
        ring_groups: &'a [RingGroup],
        sounds: HashMap<&'a str, String>,
        classes: HashSet<&'a str>,
    ) -> Self {
        Self {
            slug,
            language: language_code(language),
            extension_numbers,
            multi_contact,
            desk_occupants,
            queue_numbers,
            ivrs: ivrs.iter().map(|ivr| (ivr.name.as_str(), ivr)).collect(),
            ring_groups: ring_groups
                .iter()
                .map(|group| (group.name.as_str(), group))
                .collect(),
            sounds,
            classes,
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
        }
    }

    /// La destinazione `destination` di `owner` (`role`: «l'opzione 1»,
    /// «nessuna scelta»…), o il riaggancio con un `warn` se non esiste.
    fn or_hangup(&self, owner: &str, role: &str, destination: &Destination) -> Destination {
        if self.exists(destination) {
            return destination.clone();
        }
        tracing::warn!(
            "tenant {}: {owner}, {role}: {} {} inesistente o non valido; riaggancio",
            self.slug,
            destination.kind.as_storage_str(),
            destination.number.escape_debug()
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
            DestinationKind::Sound => {
                self.used
                    .borrow_mut()
                    .sounds
                    .insert(destination.number.clone());
                vec![destination_goto(slug, destination)]
            }
            _ => vec![destination_goto(slug, destination)],
        }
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
        let mut text = format!(
            "[{}]\n{}",
            ivr_context(slug, name),
            exten_block("s", &start)
        );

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
                    destination.number.escape_debug()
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
            text.push_str(&exten_block(key, &steps));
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
                text.push_str(&exten_block(extension, &steps));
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
        text.push_str(&exten_block("t", &steps));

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
        text.push_str(&exten_block("i", &steps));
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
                    let desk = self.desk_occupants.contains(extension.as_str());
                    let mut steps = Vec::new();
                    if self.multi_contact.contains(extension.as_str()) {
                        steps.extend(contacts_steps(slug, extension));
                    } else if desk {
                        steps.push(format!("Set(YGG_DIAL=PJSIP/{slug}-{extension})"));
                    }
                    if desk {
                        // La postazione occupata, come in `extension_exten`
                        // ma senza cellulare né follow-me.
                        steps.extend(desk_steps(slug, extension));
                        steps.push(format!("(dial)Dial(${{YGG_DIAL}},,{gosub})"));
                    } else if self.multi_contact.contains(extension.as_str()) {
                        steps.push(format!("Dial(${{YGG_DIAL}},,{gosub})"));
                    } else {
                        steps.push(format!("Dial(PJSIP/{slug}-{extension},,{gosub})"));
                    }
                    steps.push("Hangup()".to_string());
                    members.push(steps);
                }
                RingMember::External(external) if validate_external_number(external).is_ok() => {
                    let class = self.exit_class(&owner, group.external_class.as_deref());
                    self.want_external(external, &class, &owner);
                    let confirm = u8::from(group.confirm_external);
                    confirms |= group.confirm_external;
                    members.push(vec![
                        format!("Set(__YGG_XCLASS={class})"),
                        format!(
                            "Dial(Local/{external}@{},,U({answer}^{external}^{index}^{confirm}))",
                            external_context(slug)
                        ),
                        "Hangup()".to_string(),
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
                    steps.push(format!("Dial({},{ring})", all.join("&")));
                }
                RingStrategy::Ordered => {
                    for index in 1..=count {
                        steps.push(format!("Dial({},{ring})", local(index.to_string())));
                    }
                }
                RingStrategy::Memory => {
                    // Dal successivo dell'ultimo che ha risposto, in giro.
                    steps.extend([
                        format!("Set(YGG_RG_S=${{FILTER(0-9,${{DB(ygg/{slug}/rg/{name})}})}})"),
                        "Set(YGG_RG_K=0)".to_string(),
                        format!("(next)GotoIf($[${{YGG_RG_K}} >= {count}]?none)"),
                        format!("Set(YGG_RG_I=$[(0${{YGG_RG_S}} + ${{YGG_RG_K}}) % {count} + 1])"),
                        "Set(YGG_RG_K=$[${YGG_RG_K} + 1])".to_string(),
                        format!("Dial({},{ring})", local("${YGG_RG_I}".to_string())),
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

        let mut text = format!("[{context}]\n{}", exten_block("s", &steps));
        for (index, member) in members.iter().enumerate() {
            text.push_str(&exten_block(&format!("m{}", index + 1), member));
        }
        text.push('\n');

        // Subroutine sul canale che risponde: ARG1 chi, ARG2 la posizione,
        // ARG3 1 se serve la conferma.
        let mut answered = Vec::new();
        if confirms {
            answered.extend([
                "GotoIf($[\"${ARG3}\"!=\"1\"]?ok)".to_string(),
                format!("Set(CHANNEL(language)={})", self.language),
                format!("Read(YGG_OK,{CONFIRM_SOUND},1,,2,5)"),
                "GotoIf($[\"${YGG_OK}\"=\"1\"]?ok)".to_string(),
                "Set(GOSUB_RESULT=ABORT)".to_string(),
                "Return()".to_string(),
            ]);
        }
        let label = if confirms { "(ok)" } else { "" };
        answered.push(format!(
            "{label}{marker},result: answered,member: ${{ARG1}})"
        ));
        if group.strategy == RingStrategy::Memory {
            answered.push(format!("Set(DB(ygg/{slug}/rg/{name})=${{ARG2}})"));
        }
        answered.push("Return()".to_string());
        text.push_str(&format!("[{answer}]\n{}\n", exten_block("s", &answered)));
        text
    }

    /// Context degli audio usati come destinazione, del riaggancio e delle
    /// uscite esterne, dopo che tutte le destinazioni sono state scritte.
    pub(super) fn final_contexts(
        &self,
        routes: &RoutePlan<'_>,
        internal_numbers: &HashSet<&str>,
        trunks: &[Trunk],
    ) -> String {
        let slug = self.slug;
        self.finished.set(true);
        let used = self.used.borrow();
        let mut text = String::new();
        for name in &used.sounds {
            if let Some(path) = self.sounds.get(name.as_str()) {
                let steps = [
                    format!("UserEvent(YggStep,kind: sound,sound: {name})"),
                    format!("Playback({path})"),
                    "Hangup()".to_string(),
                ];
                text.push_str(&format!(
                    "[{}]\n{}\n",
                    sound_context(slug, name),
                    exten_block("s", &steps)
                ));
            }
        }
        if used.hangup {
            let steps = [
                "UserEvent(YggStep,kind: hangup)".to_string(),
                "Hangup()".to_string(),
            ];
            text.push_str(&format!(
                "[{}]\n{}\n",
                hangup_context(slug),
                exten_block("s", &steps)
            ));
        }
        if !used.external.is_empty() {
            text.push_str(&format!("[{}]\n", external_context(slug)));
            for (number, requests) in &used.external {
                text.push_str(&self.external_exten(
                    number,
                    requests,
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
    fn external_exten(
        &self,
        number: &str,
        requests: &BTreeMap<String, BTreeSet<String>>,
        routes: &RoutePlan<'_>,
        internal_numbers: &HashSet<&str>,
        trunks: &[Trunk],
    ) -> String {
        let slug = self.slug;
        let internal = internal_numbers.contains(number);
        let mut sorted: Vec<&str> = self.classes.iter().copied().collect();
        sorted.sort_unstable();
        let mut branches: Vec<(&str, String, &OutboundRoute, bool)> = Vec::new();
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
                let foreign = match identity(route, trunks) {
                    Identity::Foreign => true,
                    Identity::Fallback => false,
                    Identity::Missing(trunk) => {
                        no_identity.insert(key, (route.name.as_str(), trunk));
                        continue;
                    }
                };
                let context = match class {
                    Some(class) => format!("tenant-{slug}-cos_{class}"),
                    None => format!("tenant-{slug}"),
                };
                branches.push((key, context, route, foreign));
            }
        }
        for (class, owners) in requests {
            if branches.iter().any(|(known, ..)| known == class) {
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
            let owners: Vec<&str> = owners.iter().map(String::as_str).collect();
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
        steps.push(format!(
            "UserEvent(YggStep,kind: external,number: {number},class: ${{FILTER(0-9a-zA-Z_*,${{YGG_XCLASS}})}},status: refused)"
        ));
        steps.push("Hangup()".to_string());
        for (index, (class, context, route, foreign)) in branches.iter().enumerate() {
            steps.push(format!(
                "(c{}){}",
                index + 1,
                format_args!(
                    "UserEvent(YggStep,kind: external,number: {number},class: {class},route: {},status: ok)",
                    route.name
                )
            ));
            // Chi chiama non è un interno: le regole su chi chiama non
            // valgono, e `CHANNEL(endpoint)` su un canale `Local` è un
            // errore (vedi `outbound_route_context`).
            steps.push("Set(YGG_CALLER=-)".to_string());
            // Con un trunk che accetta numeri non suoi esce chi chiama: il
            // CallerID in uscita dell'interno se c'è (`YGG_OUT_CID` del suo
            // endpoint), altrimenti il numero del chiamante.
            steps.push(if *foreign {
                "Set(YGG_OUT_CID=${IF($[\"${YGG_OUT_CID}\"!=\"\"]?${YGG_OUT_CID}:${FILTER(0-9+,${CALLERID(num)})})})".to_string()
            } else {
                "Set(YGG_OUT_CID=)".to_string()
            });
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
