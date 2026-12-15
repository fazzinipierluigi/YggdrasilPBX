//! Registrazioni delle chiamate nella configurazione di Asterisk (Fase 2,
//! pezzo 6): regole su rotte, code e interni, avviso, tasto in chiamata e
//! `features.conf`. Modulo figlio di `config_gen`, con accesso ai suoi aiuti
//! privati. Vedi `docs/superpowers/specs/2026-11-30-phase2-recordings-design.md`,
//! §1-§3, §5, §11, e la prova del Task 1
//! (`docs/progress/tasks/2026-11-30-prova-registrazioni.md`), da cui vengono
//! le righe.
//!
//! Subroutine di un tenant che registra (solo allora, [`TenantRecording::dialplan`]):
//! - `tenant-{slug}-sys_recstart` (`ARG1` tipo d'origine, `ARG2` oggetto,
//!   `ARG3` modo dell'avviso, `ARG4` audio dell'avviso o vuoto): una regola.
//!   Con `YGG_REC=1` (variabile ereditata) c'è già una registrazione e non fa
//!   nulla. Altrimenti segna `__YGG_REC=1` e `__DYNAMIC_FEATURES=ygg_recdeny`
//!   (da lì `*1` dà il bip d'errore), poi secondo `ARG3`:
//!   - `p`: chiude un tratto a richiesta del canale (`StopMixMonitor`), suona
//!     l'avviso a chi chiama (`Answer` e `Playback`) e avvia `MixMonitor`;
//!   - `a`: come `p`, ma l'avviso lo sente il chiamato alla risposta
//!     (`YGG_REC_DIAL=A(<audio>:beep)` nelle opzioni del `Dial`), il
//!     chiamante sente il bip;
//!   - `c`: la registrazione va sul canale del chiamato, che resta nella
//!     chiamata anche se l'interno trasferisce (§11.2):
//!     `YGG_REC_DIAL=A(<audio>:beep)U(tenant-{slug}-sys_reccallee^…)`.
//! - `tenant-{slug}-sys_reccallee` (`ARG1`, `ARG2`): `MixMonitor` sul
//!   chiamato, dalla `U()` del `Dial`.
//! - `tenant-{slug}-sys_recanswer` (`ARG1` interno, `ARG2` avviso, poi la
//!   subroutine di risposta del membro e i suoi argomenti): la regola «in
//!   entrata» di un interno che risponde da membro di coda, ring group,
//!   follow-me (anche il cellulare insieme ai telefoni), dal ritorno del
//!   parcheggio o dal filtro segretaria, con la `U()` del `Dial` dei suoi
//!   telefoni: `MixMonitor` sul canale del chiamato, l'avviso al chiamato.
//!   Il tasto del chiamante, già acceso con `X` prima del `Dial`, diventa il
//!   bip d'errore: `ygg_recdeny` e `YGG_REC` vanno anche sul canale
//!   principale della chiamata (`MASTER_CHANNEL`), che entra nel bridge dopo
//!   la `U()`, e con `EXPORT` sul `;2` della gamba del server che fa il
//!   `Dial` in Stasis (`YGG_DIALER`). Un tratto a richiesta già aperto si chiude solo se è sul canale
//!   del chiamato (`StopMixMonitor`): uno sul canale del chiamante resta
//!   (limite, scostamento della spec, da provare nel Task 10).
//!   Le postazioni: in uscita valgono regola e tasto dell'occupante (il suo
//!   context `as_` riscrive `YGG_REC_OUT` e `YGG_OD`), in entrata quelli
//!   della postazione.
//! - `tenant-{slug}-sys_rechh` (`ARG1`, `ARG2`): hangup handler della regola,
//!   messo dove parte `MixMonitor`. Emette
//!   `UserEvent(YggStep,kind: recording,origin: <tipo>,subject: <oggetto>,file: <percorso assoluto>,start: <epoch>,end: <epoch>)`.
//!   `start` è l'istante della regola: la durata vera si legge dal WAV.
//! - `tenant-{slug}-sys_odsetup` (`ARG1`: l'interno chiamato se può
//!   registrare a richiesta, o niente): prepara il tasto `*1`
//!   (`automixmon`) solo senza una regola attiva. `X` se chi chiama può
//!   registrare (`YGG_OD`, dal suo endpoint), `x` se lo può il chiamato, mai
//!   tutti e due a chi non è autorizzato: i lati registrano tratti
//!   indipendenti. Le opzioni vanno in `YGG_OD_DIAL`.
//! - `tenant-{slug}-sys_odcallee` (`ARG1`): l'hangup handler del tasto sul
//!   canale del chiamato con `x`.
//! - `tenant-{slug}-sys_odhh` (`ARG1` l'interno): hangup handler del tasto.
//!   Emette
//!   `UserEvent(YggStep,kind: recording,origin: on_demand,subject: <interno>,linkedid: <linkedid>,last: <ultimo file>,end: <epoch>)`:
//!   i tratti sono `<astspooldir>/monitor/<linkedid>-<epoch>-od.wav`
//!   (`automixmon` non scrive fuori da lì, scostamento 2 della spec).
//!
//! Le regole scrivono `<data_dir>/asterisk-var/recordings/<slug>/AAAA/MM/GG/<linkedid>-<epoch>-r.wav`
//! (date in UTC): il nome non contiene numeri di telefono. La cartella del
//! tenant si crea qui con i permessi `0700`.
//!
//! Variabili degli endpoint degli interni (`set_var`): `YGG_REC_OUT` (il
//! numero, se la regola dell'interno registra le chiamate che fa) e `YGG_OD`
//! (il numero, se può registrare a richiesta). Le chiamate dai trunk segnano
//! `__YGG_REC_TRUNK=1`: la regola «in entrata» di un interno suona allora
//! l'avviso a chi chiama, che è esterno (§11.9).

use super::{DIALER_VAR, context_name, exten_block_into};
use crate::extension::Extension;
use crate::queue::Queue;
use crate::recording::{ExtensionRecordMode, RecordOption};
use crate::route::{InboundRoute, OutboundRoute};
use crate::validation::validate_identifier;
use std::collections::{HashMap, HashSet};
use std::fmt::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

/// Nome del file delle funzioni in chiamata nella cartella di configurazione;
/// lo scrive il supervisore con il testo di [`render_features_conf`].
pub const FEATURES_CONF: &str = "features.conf";

/// Testo di `features.conf`: `*1` avvia e ferma la registrazione a richiesta
/// (`automixmon`, acceso solo dalle opzioni `X`/`x` di `Dial` e `Queue`);
/// con una regola attiva lo stesso `*1` è `ygg_recdeny`, che vince e suona il
/// bip d'errore solo a chi preme.
pub fn render_features_conf() -> String {
    "; Generato da yggdrasil: le modifiche a mano vanno perse.\n\
     [general]\n\
     recordingfailsound = beeperr\n\
     \n\
     [featuremap]\n\
     automixmon => *1\n\
     \n\
     [applicationmap]\n\
     ygg_recdeny => *1,self,Playback,beeperr\n"
        .to_string()
}

/// Cartella delle registrazioni del tenant `slug` (vedi il commento del
/// modulo).
pub fn recordings_tenant_dir(data_dir: &Path, slug: &str) -> PathBuf {
    data_dir.join("asterisk-var").join("recordings").join(slug)
}

/// Crea la cartella delle registrazioni `dir` del tenant `slug` con i
/// permessi `0700`; un errore è solo un `warn` (`MixMonitor` crea da sé le
/// cartelle che mancano). Bloccante: la chiama la fase di scrittura della
/// generazione, dentro `spawn_blocking`.
pub(super) fn ensure_dir(dir: &Path, slug: &str) {
    let created = std::fs::create_dir_all(dir)
        .and_then(|()| std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700)));
    if let Err(error) = created {
        tracing::warn!("tenant {slug}: cartella delle registrazioni non creata ({error})");
    }
}

/// Opzioni del `Dial` con le registrazioni: l'avviso e la `U()` delle
/// regole, poi il tasto.
const DIAL_REC: &str = "${YGG_REC_DIAL}";
const DIAL_OD: &str = "${YGG_OD_DIAL}";

/// Audio del bip, al posto dell'avviso non scelto.
const BEEP: &str = "beep";

/// Le registrazioni di un tenant, con i valori già controllati.
pub(super) struct TenantRecording<'a> {
    slug: &'a str,
    /// Cartella delle registrazioni, se si può scrivere in un argomento
    /// del dialplan; senza, nessuna regola.
    root: Option<String>,
    /// Audio della libreria che il dialplan può suonare.
    sounds: &'a HashMap<&'a str, String>,
    /// Audio dell'avviso del tenant, se scelto.
    tenant_sound: Option<&'a str>,
    /// Qualche interno registra le chiamate che riceve.
    extension_in: bool,
    /// Gli interni che registrano le chiamate che ricevono.
    inbound_numbers: HashSet<String>,
    /// Qualche interno registra le chiamate che fa.
    extension_out: bool,
    /// Qualche interno può registrare a richiesta.
    on_demand: bool,
    /// Qualche rotta o coda registra.
    rules: bool,
}

/// `true` se l'interno ha un numero che può entrare negli argomenti.
fn usable_number(extension: &Extension) -> bool {
    validate_identifier(&extension.number).is_ok()
}

impl<'a> TenantRecording<'a> {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn new(
        slug: &'a str,
        data_dir: &Path,
        sounds: &'a HashMap<&'a str, String>,
        tenant_sound: Option<&'a str>,
        extensions: &[Extension],
        inbound_routes: &[InboundRoute],
        outbound_routes: &[OutboundRoute],
        queues: &[Queue],
    ) -> Self {
        let rules = inbound_routes.iter().any(|route| route.record.enabled)
            || outbound_routes.iter().any(|route| route.record.enabled)
            || queues.iter().any(|queue| queue.record.enabled);
        let mode = |modes: &[ExtensionRecordMode]| {
            extensions
                .iter()
                .any(|extension| usable_number(extension) && modes.contains(&extension.record_mode))
        };
        let extension_in = mode(&[ExtensionRecordMode::Inbound, ExtensionRecordMode::All]);
        let extension_out = mode(&[ExtensionRecordMode::Outbound, ExtensionRecordMode::All]);
        let path = recordings_tenant_dir(data_dir, slug).display().to_string();
        let safe = path.starts_with('/')
            && path
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "/._-".contains(c));
        let root = safe.then_some(path);
        if root.is_none() && (rules || extension_in || extension_out) {
            tracing::warn!(
                "tenant {slug}: la cartella dei dati {} non è un percorso assoluto di soli lettere, cifre e '/._-'; nessuna registrazione per regola",
                data_dir.display().to_string().escape_debug()
            );
        }
        let has_root = root.is_some();
        let inbound_numbers = extensions
            .iter()
            .filter(|extension| {
                has_root
                    && usable_number(extension)
                    && matches!(
                        extension.record_mode,
                        ExtensionRecordMode::Inbound | ExtensionRecordMode::All
                    )
            })
            .map(|extension| extension.number.clone())
            .collect();
        Self {
            slug,
            root,
            sounds,
            tenant_sound,
            inbound_numbers,
            extension_in: extension_in && has_root,
            extension_out: extension_out && has_root,
            on_demand: extensions
                .iter()
                .any(|extension| extension.record_on_demand && usable_number(extension)),
            rules: rules && has_root,
        }
    }

    /// `true` se il tenant registra qualcosa: servono le subroutine.
    pub(super) fn used(&self) -> bool {
        self.rules || self.extension_in || self.extension_out || self.on_demand
    }

    fn context(&self, name: &str) -> String {
        context_name(format!("tenant-{}-sys_{name}", self.slug))
    }

    /// Audio dell'avviso di una regola: vuoto con l'avviso spento; il bip se
    /// l'audio non è scelto o non si può suonare (con un `warn`).
    fn announce(&self, owner: &str, option: Option<&RecordOption>) -> String {
        if option.is_some_and(|option| !option.announce) {
            return String::new();
        }
        let chosen = option
            .and_then(|option| option.announce_sound.as_deref())
            .or(self.tenant_sound);
        let Some(name) = chosen else {
            return BEEP.to_string();
        };
        match self.sounds.get(name) {
            Some(path) => path.clone(),
            None => {
                tracing::warn!(
                    "tenant {}: {owner} ha l'avviso di registrazione {}, inesistente o da registrare; al suo posto il bip",
                    self.slug,
                    name.escape_debug()
                );
                BEEP.to_string()
            }
        }
    }

    /// `Gosub` della regola `kind` di `subject`, con il modo dell'avviso
    /// `how` e il suo audio `sound`.
    fn start(&self, kind: &str, subject: &str, how: &str, sound: &str) -> String {
        format!(
            "Gosub({},s,1({kind},{subject},{how},{sound}))",
            self.context("recstart")
        )
    }

    /// `Gosub` che prepara il tasto; `callee` è il chiamato autorizzato.
    fn on_demand_setup(&self, callee: Option<&str>) -> String {
        match callee {
            Some(number) => format!("Gosub({},s,1({number}))", self.context("odsetup")),
            None => format!("Gosub({},s,1)", self.context("odsetup")),
        }
    }

    /// Passi all'ingresso di una rotta in entrata, dopo il suo marcatore.
    pub(super) fn inbound_route_steps(&self, route: &InboundRoute) -> Vec<String> {
        let mut steps = Vec::new();
        if self.extension_in {
            steps.push("Set(__YGG_REC_TRUNK=1)".to_string());
        }
        if self.rules && route.record.enabled {
            let owner = format!("la rotta in entrata {}", route.name);
            let sound = self.announce(&owner, Some(&route.record));
            steps.push(self.start("inbound_route", &route.name, "p", &sound));
        }
        steps
    }

    /// Passi prima di `Queue`.
    pub(super) fn queue_steps(&self, queue: &Queue) -> Vec<String> {
        let mut steps = Vec::new();
        if self.rules && queue.record.enabled && validate_identifier(&queue.number).is_ok() {
            let owner = format!("la coda {}", queue.number);
            let sound = self.announce(&owner, Some(&queue.record));
            steps.push(self.start("queue", &queue.number, "p", &sound));
        }
        if self.on_demand {
            steps.push(self.on_demand_setup(None));
        }
        steps
    }

    /// Opzioni di `Queue`: il tasto di chi chiama.
    pub(super) fn queue_options(&self) -> &'static str {
        if self.on_demand { DIAL_OD } else { "" }
    }

    /// Passi prima dei `Dial` di una rotta in uscita, dopo il suo marcatore.
    pub(super) fn outbound_route_steps(&self, route: &OutboundRoute) -> Vec<String> {
        let mut steps = Vec::new();
        if self.rules && route.record.enabled {
            let owner = format!("la rotta in uscita {}", route.name);
            let sound = self.announce(&owner, Some(&route.record));
            steps.push(self.start("outbound_route", &route.name, "c", &sound));
        }
        if self.extension_out {
            steps.push(self.caller_rule("c"));
        }
        if self.on_demand {
            steps.push(self.on_demand_setup(None));
        }
        steps
    }

    /// La regola dell'interno che chiama, se ne ha una per le chiamate che
    /// fa (`YGG_REC_OUT`).
    fn caller_rule(&self, how: &str) -> String {
        let sound = self.announce("un interno", None);
        format!(
            "GosubIf($[\"${{YGG_REC_OUT}}\"!=\"\"]?{},s,1(extension,${{YGG_REC_OUT}},{how},{sound}))",
            self.context("recstart")
        )
    }

    /// Passi prima del `Dial` di un interno (`extension`, il chiamato).
    pub(super) fn extension_steps(&self, extension: &Extension) -> Vec<String> {
        let mut steps = Vec::new();
        if !usable_number(extension) {
            return steps;
        }
        let number = extension.number.as_str();
        if self.extension_in
            && matches!(
                extension.record_mode,
                ExtensionRecordMode::Inbound | ExtensionRecordMode::All
            )
        {
            let owner = format!("l'interno {number}");
            let sound = self.announce(&owner, None);
            steps.push(self.start(
                "extension",
                number,
                "${IF($[\"${YGG_REC_TRUNK}\"=\"1\"]?p:a)}",
                &sound,
            ));
        }
        if self.extension_out {
            steps.push(self.caller_rule("a"));
        }
        if self.on_demand {
            steps.push(self.on_demand_setup(extension.record_on_demand.then_some(number)));
        }
        steps
    }

    /// Opzioni del `Dial` che fa squillare i telefoni dell'interno `number`
    /// come membro (coda, ring group, follow-me, ritorno dal parcheggio,
    /// filtro segretaria): con la regola «in entrata» dell'interno la
    /// subroutine `sys_recanswer` sul canale del chiamato, che prima esegue
    /// quella già in `options` (una `U()`, la risposta del membro) e registra
    /// solo se il membro non l'ha rifiutata. Altrimenti `options`.
    pub(super) fn member_options(&self, number: &str, options: &str) -> String {
        if !self.inbound_numbers.contains(number) {
            return options.to_string();
        }
        let sound = self.announce(&format!("l'interno {number}"), None);
        let routine = self.context("recanswer");
        if options.is_empty() {
            return format!("U({routine}^{number}^{sound})");
        }
        match options.strip_prefix("U(").and_then(|o| o.strip_suffix(')')) {
            Some(inner) if !inner.contains('(') => {
                format!("U({routine}^{number}^{sound}^{inner})")
            }
            _ => {
                tracing::warn!(
                    "tenant {}: opzioni del Dial dell'interno {number} non combinabili con la registrazione; non registrato come membro",
                    self.slug
                );
                options.to_string()
            }
        }
    }

    /// Passi del context dell'occupante di una postazione: in uscita valgono
    /// la regola e il tasto dell'occupante, non quelli della postazione
    /// (variabili del suo endpoint).
    pub(super) fn occupant_steps(&self, extension: &Extension) -> Vec<String> {
        let mut steps = Vec::new();
        let usable = usable_number(extension);
        if self.extension_out {
            let out = usable
                && matches!(
                    extension.record_mode,
                    ExtensionRecordMode::Outbound | ExtensionRecordMode::All
                );
            let value = if out { extension.number.as_str() } else { "" };
            steps.push(format!("Set(YGG_REC_OUT={value})"));
        }
        if self.on_demand {
            let value = if usable && extension.record_on_demand {
                extension.number.as_str()
            } else {
                ""
            };
            steps.push(format!("Set(YGG_OD={value})"));
        }
        steps
    }

    /// Opzioni del `Dial` dopo i passi `steps` (vuote senza passi).
    pub(super) fn dial_options(&self, steps: &[String]) -> String {
        if steps.is_empty() {
            return String::new();
        }
        // `YGG_REC_DIAL` è vuota se nessuna regola l'ha impostata.
        let mut options = DIAL_REC.to_string();
        if self.on_demand {
            options.push_str(DIAL_OD);
        }
        options
    }

    /// Righe `set_var` dell'endpoint dell'interno.
    pub(super) fn endpoint_vars(&self, extension: &Extension) -> String {
        let mut vars = String::new();
        if !usable_number(extension) {
            return vars;
        }
        if self.extension_out
            && matches!(
                extension.record_mode,
                ExtensionRecordMode::Outbound | ExtensionRecordMode::All
            )
        {
            let _ = writeln!(vars, "set_var = YGG_REC_OUT={}", extension.number);
        }
        if extension.record_on_demand {
            let _ = writeln!(vars, "set_var = YGG_OD={}", extension.number);
        }
        vars
    }

    /// La cartella delle registrazioni del tenant da creare con
    /// [`ensure_dir`], se il tenant registra qualcosa.
    pub(super) fn dir_to_create(&self, data_dir: &Path) -> Option<PathBuf> {
        (self.rules || self.extension_in || self.extension_out)
            .then(|| recordings_tenant_dir(data_dir, self.slug))
    }

    /// Le subroutine del tenant (vedi il commento del modulo); vuoto se non
    /// registra nulla.
    pub(super) fn dialplan(&self) -> String {
        if !self.used() {
            return String::new();
        }
        let mut text = String::new();
        let hh = self.context("rechh");
        if let Some(root) = &self.root {
            let mixmonitor = mixmonitor_line(root);
            let push = format!("Set(CHANNEL(hangup_handler_push)={hh},s,1(${{ARG1}},${{ARG2}}))");
            let callee = self.context("reccallee");
            let _ = writeln!(text, "[{}]", self.context("recstart"));
            exten_block_into(
                &mut text,
                "s",
                &[
                    "GotoIf($[\"${YGG_REC}\"=\"1\"]?done)".to_string(),
                    "Set(__YGG_REC=1)".to_string(),
                    "Set(__DYNAMIC_FEATURES=ygg_recdeny)".to_string(),
                    "Set(YGG_REC_DIAL=)".to_string(),
                    "GotoIf($[\"${ARG3}\"=\"c\"]?callee)".to_string(),
                    "StopMixMonitor()".to_string(),
                    "GotoIf($[\"${ARG4}\"=\"\"]?start)".to_string(),
                    "GotoIf($[\"${ARG3}\"=\"a\"]?announce)".to_string(),
                    "Answer()".to_string(),
                    "Playback(${ARG4})".to_string(),
                    "Goto(start)".to_string(),
                    "(announce)Set(YGG_REC_DIAL=A(${ARG4}:beep))".to_string(),
                    "(start)Set(YGG_REC_START=${EPOCH})".to_string(),
                    mixmonitor.clone(),
                    "Set(YGG_REC_FILE=${MIXMONITOR_FILENAME})".to_string(),
                    push.clone(),
                    "Return()".to_string(),
                    "(callee)GotoIf($[\"${ARG4}\"=\"\"]?calleeu)".to_string(),
                    "Set(YGG_REC_DIAL=A(${ARG4}:beep))".to_string(),
                    format!(
                        "(calleeu)Set(YGG_REC_DIAL=${{YGG_REC_DIAL}}U({callee}^${{ARG1}}^${{ARG2}}))"
                    ),
                    "(done)Return()".to_string(),
                ],
            );
            let _ = writeln!(text, "\n[{callee}]");
            exten_block_into(
                &mut text,
                "s",
                &[
                    "Set(YGG_REC_START=${EPOCH})".to_string(),
                    mixmonitor,
                    "Set(YGG_REC_FILE=${MIXMONITOR_FILENAME})".to_string(),
                    push,
                    "Return()".to_string(),
                ],
            );
            if self.extension_in {
                // Regola «in entrata» di un interno che risponde da membro
                // (`ARG1` l'interno, `ARG2` l'avviso, poi la subroutine di
                // risposta del membro e i suoi argomenti).
                let _ = writeln!(text, "\n[{}]", self.context("recanswer"));
                exten_block_into(
                    &mut text,
                    "s",
                    &[
                        "GotoIf($[\"${ARG3}\"=\"\"]?rec)".to_string(),
                        "Gosub(${ARG3},s,1(${ARG4},${ARG5},${ARG6}))".to_string(),
                        "GotoIf($[\"${GOSUB_RESULT}\"=\"ABORT\"]?done)".to_string(),
                        "(rec)GotoIf($[\"${YGG_REC}\"=\"1\"]?done)".to_string(),
                        "Set(__YGG_REC=1)".to_string(),
                        "Set(__DYNAMIC_FEATURES=ygg_recdeny)".to_string(),
                        // Il chiamante non è ancora nel bridge (la `U()` gira
                        // prima): il suo `*1` diventa il bip d'errore e una
                        // regola successiva sul suo canale non riparte.
                        // `MASTER_CHANNEL` è il canale il cui `uniqueid` è il
                        // `linkedid` della chiamata.
                        "Set(MASTER_CHANNEL(__YGG_REC)=1)".to_string(),
                        "Set(MASTER_CHANNEL(__DYNAMIC_FEATURES)=ygg_recdeny)".to_string(),
                        // In Stasis il `Dial(…,X)` di chi chiama gira sul
                        // `;2` della gamba del server: i tasti valgono lì.
                        format!("GotoIf($[\"${{{DIALER_VAR}}}\"=\"\"]?stop)"),
                        format!("Set(EXPORT(${{{DIALER_VAR}}},__YGG_REC)=1)"),
                        format!("Set(EXPORT(${{{DIALER_VAR}}},__DYNAMIC_FEATURES)=ygg_recdeny)"),
                        "(stop)StopMixMonitor()".to_string(),
                        "GotoIf($[\"${ARG2}\"=\"\"]?start)".to_string(),
                        "Playback(${ARG2})".to_string(),
                        "(start)Set(YGG_REC_START=${EPOCH})".to_string(),
                        mixmonitor_line(root),
                        "Set(YGG_REC_FILE=${MIXMONITOR_FILENAME})".to_string(),
                        format!("Set(CHANNEL(hangup_handler_push)={hh},s,1(extension,${{ARG1}}))"),
                        "(done)Return()".to_string(),
                    ],
                );
            }
            let _ = writeln!(text, "\n[{hh}]");
            exten_block_into(&mut text, "s",
                &[
                    "UserEvent(YggStep,kind: recording,origin: ${ARG1},subject: ${ARG2},file: ${YGG_REC_FILE},start: ${YGG_REC_START},end: ${EPOCH})".to_string(),
                    "Return()".to_string(),
                ]);
            text.push('\n');
        }
        if self.on_demand {
            let od_hh = self.context("odhh");
            let od_callee = self.context("odcallee");
            let _ = writeln!(text, "[{}]", self.context("odsetup"));
            exten_block_into(
                &mut text,
                "s",
                &[
                    "Set(YGG_OD_DIAL=)".to_string(),
                    "GotoIf($[\"${YGG_REC}\"=\"1\"]?done)".to_string(),
                    "GotoIf($[\"${YGG_OD}${ARG1}\"=\"\"]?done)".to_string(),
                    "Set(__TOUCH_MIXMONITOR_PREFIX=${CHANNEL(linkedid)})".to_string(),
                    "Set(__TOUCH_MIXMONITOR=od)".to_string(),
                    "Set(__TOUCH_MIXMONITOR_FORMAT=wav)".to_string(),
                    "Set(__TOUCH_MIXMONITOR_MESSAGE_START=beep)".to_string(),
                    "Set(__TOUCH_MIXMONITOR_MESSAGE_STOP=beep)".to_string(),
                    "GotoIf($[\"${YGG_OD}\"=\"\"]?callee)".to_string(),
                    "Set(YGG_OD_DIAL=X)".to_string(),
                    format!("Set(CHANNEL(hangup_handler_push)={od_hh},s,1(${{YGG_OD}}))"),
                    "(callee)GotoIf($[\"${ARG1}\"=\"\"]?done)".to_string(),
                    format!("Set(YGG_OD_DIAL=${{YGG_OD_DIAL}}xU({od_callee}^${{ARG1}}))"),
                    "(done)Return()".to_string(),
                ],
            );
            let _ = writeln!(text, "\n[{od_callee}]");
            exten_block_into(
                &mut text,
                "s",
                &[
                    format!("Set(CHANNEL(hangup_handler_push)={od_hh},s,1(${{ARG1}}))"),
                    "Return()".to_string(),
                ],
            );
            let _ = writeln!(text, "\n[{od_hh}]");
            exten_block_into(&mut text, "s",
                &[
                    "UserEvent(YggStep,kind: recording,origin: on_demand,subject: ${ARG1},linkedid: ${TOUCH_MIXMONITOR_PREFIX},last: ${TOUCH_MIXMONITOR_OUTPUT},end: ${EPOCH})".to_string(),
                    "Return()".to_string(),
                ]);
            text.push('\n');
        }
        text
    }
}

/// `MixMonitor` di una regola nella cartella `root` del tenant: il nome ha
/// il `linkedid` e l'istante, mai numeri di telefono.
fn mixmonitor_line(root: &str) -> String {
    format!(
        "MixMonitor({root}/${{STRFTIME(${{YGG_REC_START}},UTC,%Y/%m/%d)}}/${{CHANNEL(linkedid)}}-${{YGG_REC_START}}-r.wav,bi(YGG_REC_ID))"
    )
}
