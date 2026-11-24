//! Servizi di chiamata nel dialplan (Fase 2, pezzo 4): parcheggio e paging.
//! Modulo figlio di `config_gen` (file a sé per la dimensione di
//! `config_gen.rs`), con accesso ai suoi aiuti privati e a quelli di
//! `config_gen_apps.rs`. Vedi
//! `docs/superpowers/specs/2026-11-24-phase2-call-services-design.md`, §1-§4.
//!
//! Il dialplan fa solo il passaggio all'applicazione Stasis [`SERVICES_APP`];
//! la logica sta in `yggdrasil` (modulo `call_services` del server). Prima di
//! `Stasis()` ogni ingresso scrive [`SERVICE_FALLBACK_VAR`] (il ramo di
//! riserva del servizio) e, per parcheggio e paging, `TIMEOUT(absolute)`.
//! Se l'applicazione non è connessa (`STASISSTATUS=FAILED`) il dialplan
//! salta al ramo di riserva; se l'applicazione lascia il canale senza
//! `continue`, la chiamata si chiude.
//!
//! Argomenti di `Stasis(yggdrasil-services,…)`, sempre scritti qui e mai
//! presi da dati del chiamante:
//! - `park,{slug},{lotto},` (slot vuoto): chiamata o trasferimento verso il
//!   numero del lotto; una chiamata diretta è la consultazione di un
//!   trasferimento assistito;
//! - `park,{slug},{lotto},{slot}`: trasferimento cieco verso uno slot;
//! - `retrieve,{slug},{lotto},{slot}`: un interno del tenant compone lo slot;
//! - `page,{slug},{gruppo}`: un interno autorizzato chiama il gruppo.
//!
//! `{lotto}` è il nome del lotto (`ParkingLot::name`), `{gruppo}` il nome del
//! gruppo (`PageGroup::name`, l'`_id`).
//!
//! Trasferimento verso uno slot o chiamata dello slot: Asterisk scrive
//! `BLINDTRANSFER` (il nome del canale di chi trasferisce) sul canale
//! trasferito alla cieca prima che esegua il dialplan. Con `BLINDTRANSFER`
//! lo slot parcheggia su quello slot invece di riprendere. La variabile resta sul
//! canale: un canale trasferito alla cieca altrove che arrivasse poi a uno
//! slot parcheggerebbe, ma da IVR, code e ring group gli slot non si
//! raggiungono. Il trasferimento assistito verso uno slot è una chiamata
//! dello slot (ripresa) del telefono che trasferisce.
//!
//! Nomi generati (lo slug non contiene `_`, gli identificatori non
//! contengono `-`; i nomi lunghi passano da [`context_name`]):
//! - `tenant-{slug}-park_{lotto}`: exten `park` (numero del lotto), un exten
//!   per slot e `fallback`, la destinazione di riserva del lotto;
//! - `tenant-{slug}-page_{gruppo}`: exten `s` del gruppo;
//!   `tenant-{slug}-pga_{gruppo}`: un exten per interno autorizzato;
//! - `tenant-{slug}-sys_svc`: `busy` (riserva di ripresa e paging) e `denied`;
//!   `tenant-{slug}-sys_svcint`: un exten per interno del tenant, chi può
//!   riprendere.
//!
//! Nessun context di questo modulo ha l'exten `T`: allo scadere di
//! `TIMEOUT(absolute)` Asterisk la eseguirebbe invece di chiudere (prova su
//! Asterisk reale del Task 1). Gli slot hanno un `hint`
//! `Custom:ygg-{slug}-park-{slot}` nel context interno, incluso dai context
//! degli endpoint degli interni: lo stato lo scrive `yggdrasil` via ARI.
//!
//! I numeri di lotti, slot e gruppi stanno nello spazio dei numeri interni,
//! solo nel context interno: trunk, rotte in entrata e IVR non li
//! raggiungono. Lotti e gruppi scritti a mano con riferimenti spariti o
//! numeri già presi sono saltati con un `warn`.

use super::apps::{AppTargets, DENIED_SOUND, in_range};
use super::{context_name, exten_block};
use crate::extension::Extension;
use crate::page_group::{PAGE_SECONDS_RANGE, PageGroup};
use crate::parking::{MAX_SLOT_NUMBER, PARK_TIMEOUT_RANGE, ParkingLot, SLOT_COUNT_RANGE};
use crate::validation::validate_identifier;
use std::collections::HashSet;

/// Applicazione ARI dei servizi di chiamata.
pub const SERVICES_APP: &str = "yggdrasil-services";

/// Variabile di canale scritta dal dialplan prima di `Stasis()`: il ramo di
/// riserva del servizio, nella forma `context,exten,priorità` (come
/// l'argomento di `Goto`), per esempio `tenant-acme-park_auto,fallback,1`.
/// Il runtime la divide alle virgole e manda il canale lì con `continue`;
/// il dialplan stesso ci salta con `STASISSTATUS=FAILED`. Il context non
/// contiene virgole (nomi generati).
pub const SERVICE_FALLBACK_VAR: &str = "YGG_SERVICE_FALLBACK";

/// Secondi aggiunti al timeout del lotto per `TIMEOUT(absolute)` di una
/// chiamata parcheggiata: il limite lato Asterisk se `yggdrasil` non c'è.
pub const PARK_LIMIT_MARGIN_S: u32 = 300;

/// Secondi aggiunti alla durata massima del paging per `TIMEOUT(absolute)`.
pub const PAGE_LIMIT_MARGIN_S: u32 = 30;

/// Timeout del lotto e durata del paging predefiniti, per valori fuori
/// intervallo (documenti scritti a mano).
const DEFAULT_PARK_TIMEOUT_S: u32 = 120;
const DEFAULT_PAGE_SECONDS: u32 = 120;

/// Secondi del tono di occupato prima della chiusura.
const BUSY_TONE_S: u32 = 10;

fn park_context(slug: &str, lot: &str) -> String {
    context_name(format!("tenant-{slug}-park_{lot}"))
}

fn page_context(slug: &str, group: &str) -> String {
    context_name(format!("tenant-{slug}-page_{group}"))
}

fn page_callers_context(slug: &str, group: &str) -> String {
    context_name(format!("tenant-{slug}-pga_{group}"))
}

fn services_context(slug: &str) -> String {
    format!("tenant-{slug}-sys_svc")
}

fn internal_callers_context(slug: &str) -> String {
    format!("tenant-{slug}-sys_svcint")
}

/// Device `Custom:` dello slot, per i tasti BLF.
pub fn slot_device(slug: &str, slot: u32) -> String {
    format!("Custom:ygg-{slug}-park-{slot}")
}

/// Dialplan dei servizi di un tenant: gli `exten` del context interno, i
/// context dei servizi e i numeri presi (da aggiungere ai numeri interni).
pub(super) struct Services {
    pub internal: String,
    pub contexts: String,
    pub numbers: Vec<String>,
}

/// Passi che controllano chi chiama: l'interno (l'occupante se chiama da
/// una postazione occupata, `YGG_CALLER`, altrimenti l'endpoint del canale
/// se è del tenant) deve avere un exten in `allowed`. Poi salta a `label`;
/// altrimenti al rifiuto. Un endpoint di un trunk o di un altro tenant non
/// diventa mai un interno.
fn caller_check(slug: &str, allowed: &str, label: &str) -> Vec<String> {
    let prefix = format!("{slug}-");
    let len = prefix.len();
    vec![
        "Set(YGG_EP=${CHANNEL(endpoint)})".to_string(),
        format!("Set(YGG_AGENT=${{IF($[\"${{YGG_EP:0:{len}}}\"=\"{prefix}\"]?${{YGG_EP:{len}}}:)}})"),
        "Set(YGG_AGENT=${FILTER(0-9a-zA-Z_,${IF($[\"${YGG_CALLER}\"!=\"\"]?${YGG_CALLER}:${YGG_AGENT})})})".to_string(),
        format!("GotoIf($[${{DIALPLAN_EXISTS({allowed},${{YGG_AGENT}},1)}}]?{label})"),
        format!("Goto({},denied,1)", services_context(slug)),
    ]
}

/// Passi d'ingresso nell'applicazione: ramo di riserva, lingua, limite
/// assoluto (se c'è), `Stasis` e il salto alla riserva se l'applicazione
/// non è connessa. `first` è il prefisso del primo passo (un'etichetta).
fn stasis_steps(
    first: &str,
    language: &str,
    fallback: &str,
    limit: Option<u32>,
    args: &str,
) -> Vec<String> {
    let mut steps = vec![
        format!("{first}Set({SERVICE_FALLBACK_VAR}={fallback})"),
        format!("Set(CHANNEL(language)={language})"),
    ];
    if let Some(limit) = limit {
        steps.push(format!("Set(TIMEOUT(absolute)={limit})"));
    }
    steps.extend([
        format!("Stasis({SERVICES_APP},{args})"),
        format!("GotoIf($[\"${{STASISSTATUS}}\"=\"FAILED\"]?${{{SERVICE_FALLBACK_VAR}}})"),
        "Hangup()".to_string(),
    ]);
    steps
}

/// Perché un lotto non entra nel dialplan, se non ci entra.
fn lot_problem(
    lot: &ParkingLot,
    apps: &AppTargets<'_>,
    taken: &HashSet<&str>,
    used: &HashSet<String>,
) -> Option<&'static str> {
    if validate_identifier(&lot.name).is_err() || validate_identifier(&lot.number).is_err() {
        return Some("nome o numero non validi");
    }
    let last = u64::from(lot.first_slot) + u64::from(lot.slot_count);
    if !SLOT_COUNT_RANGE.contains(&lot.slot_count)
        || lot.first_slot < 1
        || last - 1 > u64::from(MAX_SLOT_NUMBER)
    {
        return Some("slot fuori dai limiti");
    }
    if !apps.exists(&lot.fallback) {
        return Some("destinazione di riserva inesistente o non valida");
    }
    let slots: Vec<String> = lot.slots().map(|slot| slot.to_string()).collect();
    if slots.contains(&lot.number) {
        return Some("il numero del lotto cade fra i suoi slot");
    }
    if std::iter::once(&lot.number)
        .chain(&slots)
        .any(|number| taken.contains(number.as_str()) || used.contains(number))
    {
        return Some("numero o slot già usati");
    }
    None
}

/// Dialplan di parcheggio e paging del tenant (vedi il commento del
/// modulo). `taken`: numeri del context interno già presi (interni, code,
/// IVR, ring group); `classes`: classi di servizio valide. Va chiamata prima
/// di [`AppTargets::final_contexts`].
pub(super) fn services_dialplan(
    apps: &AppTargets<'_>,
    extensions: &[Extension],
    classes: &HashSet<&str>,
    lots: &[ParkingLot],
    groups: &[PageGroup],
    taken: &HashSet<&str>,
) -> Services {
    let slug = apps.slug;
    let language = apps.language;
    let mut out = Services {
        internal: String::new(),
        contexts: String::new(),
        numbers: Vec::new(),
    };
    let mut used: HashSet<String> = HashSet::new();
    let callers: Vec<&Extension> = extensions
        .iter()
        .filter(|extension| validate_identifier(&extension.number).is_ok())
        .collect();
    let services = services_context(slug);
    let busy = format!("{services},busy,1");
    let internal_callers = internal_callers_context(slug);

    for lot in lots {
        if let Some(problem) = lot_problem(lot, apps, taken, &used) {
            tracing::warn!(
                "tenant {slug}: il lotto di parcheggio {}: {problem}; saltato",
                lot.name.escape_debug()
            );
            continue;
        }
        let name = lot.name.as_str();
        let owner = format!("il lotto di parcheggio {name}");
        let timeout = in_range(
            slug,
            &owner,
            "il timeout di secondi",
            lot.timeout_s,
            &PARK_TIMEOUT_RANGE,
            DEFAULT_PARK_TIMEOUT_S,
        );
        let limit = Some(timeout + PARK_LIMIT_MARGIN_S);
        let context = park_context(slug, name);
        let fallback = format!("{context},fallback,1");
        let mut text = format!("[{context}]\n");
        text.push_str(&exten_block(
            "park",
            &stasis_steps(
                "",
                language,
                &fallback,
                limit,
                &format!("park,{slug},{name},"),
            ),
        ));
        out.internal.push_str(&format!(
            "exten => {number},1,Goto({context},park,1)\n",
            number = lot.number
        ));
        out.numbers.push(lot.number.clone());
        used.insert(lot.number.clone());
        for slot in lot.slots() {
            let mut steps = vec!["GotoIf($[\"${BLINDTRANSFER}\"=\"\"]?retrieve)".to_string()];
            steps.extend(stasis_steps(
                "",
                language,
                &fallback,
                limit,
                &format!("park,{slug},{name},{slot}"),
            ));
            let mut check = caller_check(slug, &internal_callers, "take");
            check[0] = format!("(retrieve){}", check[0]);
            steps.extend(check);
            steps.extend(stasis_steps(
                "(take)",
                language,
                &busy,
                None,
                &format!("retrieve,{slug},{name},{slot}"),
            ));
            text.push_str(&exten_block(&slot.to_string(), &steps));
            out.internal.push_str(&format!(
                "exten => {slot},1,Goto({context},{slot},1)\n\
                 exten => {slot},hint,{}\n",
                slot_device(slug, slot)
            ));
            out.numbers.push(slot.to_string());
            used.insert(slot.to_string());
        }
        // La riserva toglie il limite assoluto: chiuderebbe la chiamata
        // alla destinazione di riserva.
        let mut steps = vec!["Set(TIMEOUT(absolute)=0)".to_string()];
        steps.extend(apps.steps(&owner, &lot.fallback, None));
        text.push_str(&exten_block("fallback", &steps));
        text.push('\n');
        out.contexts.push_str(&text);
    }

    for group in groups {
        let name = group.name.as_str();
        let number = group.number.as_str();
        let problem = if validate_identifier(name).is_err() || validate_identifier(number).is_err()
        {
            Some("nome o numero non validi")
        } else if taken.contains(number) || used.contains(number) {
            Some("numero già usato")
        } else {
            None
        };
        if let Some(problem) = problem {
            tracing::warn!(
                "tenant {slug}: il gruppo di paging {}: {problem}; saltato",
                name.escape_debug()
            );
            continue;
        }
        let owner = format!("il gruppo di paging {name}");
        for member in &group.members {
            if !callers.iter().any(|extension| &extension.number == member) {
                tracing::warn!(
                    "tenant {slug}: {owner} ha il membro {}, inesistente; non squilla",
                    member.escape_debug()
                );
            }
        }
        let allowed: Vec<&str> = group
            .allowed_classes
            .iter()
            .filter(|class| {
                let known = classes.contains(class.as_str());
                if !known {
                    tracing::warn!(
                        "tenant {slug}: {owner} autorizza la classe di servizio {}, inesistente; ignorata",
                        class.escape_debug()
                    );
                }
                known
            })
            .map(String::as_str)
            .collect();
        // Elenco vuoto = tutti gli interni; classi tutte sparite = nessuno.
        let everyone = group.allowed_classes.is_empty();
        let seconds = in_range(
            slug,
            &owner,
            "la durata massima di secondi",
            group.max_seconds,
            &PAGE_SECONDS_RANGE,
            DEFAULT_PAGE_SECONDS,
        );
        let context = page_context(slug, name);
        let authorized = page_callers_context(slug, name);
        let mut steps = caller_check(slug, &authorized, "go");
        steps.extend(stasis_steps(
            "(go)",
            language,
            &busy,
            Some(seconds + PAGE_LIMIT_MARGIN_S),
            &format!("page,{slug},{name}"),
        ));
        let mut text = format!("[{context}]\n{}\n", exten_block("s", &steps));
        text.push_str(&format!("[{authorized}]\n"));
        for extension in &callers {
            let class = extension.class_of_service.as_deref();
            if everyone || class.is_some_and(|class| allowed.contains(&class)) {
                text.push_str(&format!("exten => {},1,NoOp()\n", extension.number));
            }
        }
        text.push('\n');
        out.contexts.push_str(&text);
        out.internal
            .push_str(&format!("exten => {number},1,Goto({context},s,1)\n"));
        out.numbers.push(number.to_string());
        used.insert(number.to_string());
    }

    if !out.numbers.is_empty() {
        let mut text = format!("[{services}]\n");
        text.push_str(&exten_block(
            "busy",
            &[
                "Set(TIMEOUT(absolute)=0)".to_string(),
                format!("Busy({BUSY_TONE_S})"),
                "Hangup()".to_string(),
            ],
        ));
        text.push_str(&exten_block(
            "denied",
            &[
                "Answer()".to_string(),
                format!("Set(CHANNEL(language)={language})"),
                format!("Playback({DENIED_SOUND})"),
                "Hangup()".to_string(),
            ],
        ));
        text.push_str(&format!("\n[{internal_callers}]\n"));
        for extension in &callers {
            text.push_str(&format!("exten => {},1,NoOp()\n", extension.number));
        }
        text.push('\n');
        out.contexts.push_str(&text);
    }
    out
}
