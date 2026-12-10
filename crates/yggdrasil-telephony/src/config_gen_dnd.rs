//! Non disturbare nel dialplan (Fase 4, pezzo 6; spec
//! `docs/superpowers/specs/2026-12-10-phase4-presence-dnd-design.md`,
//! §6.2-§6.4 e §7), come provato su Asterisk 22.11 nel Task 1
//! (`packaging/test/sipp/spike-presence-dnd/extensions.conf`). Modulo figlio
//! di `config_gen` (file a sé per la dimensione di `config_gen.rs`), con
//! accesso ai suoi aiuti privati.
//!
//! - Il controllo è un `GotoIf` sulla chiave [`super::dnd_key`] verso
//!   l'etichetta `dnd` dello stesso exten: nell'exten dell'interno (dopo il
//!   filtro segretaria, prima del follow-me), nelle gambe dei membri dei
//!   ring group, dei passi «interno» del follow-me di un altro interno,
//!   delle segretarie e in `sys_agent` (vedi `config_gen_apps.rs`).
//! - `tenant-{slug}-sys_dnd`: un exten per interno, raggiunto dai codici
//!   `*76`, `*78`, `*79` e `*76{n}` con `YGG_DND_OP` = `toggle`, `on`,
//!   `off`; scrive con la subroutine `tenant-{slug}-sys_dndset`, che scrive
//!   chiave, spia (anche quella della postazione occupata dall'interno),
//!   device delle code ([`super::dnd_queue_device`], `INUSE`/`UNAVAILABLE`)
//!   e manda `UserEvent(YggDnd,…)`.
//! - `ygg-dnd`: control context per `yggdrasil` via ARI, come
//!   `ygg-followme`, con le operazioni `on`, `off`, `seed`, `desk`, `clear`.
//!
//! Le postazioni non hanno non disturbare: nessun controllo nel loro exten,
//! nessun exten in `sys_dnd`; hanno solo la spia `*76{p}`, copia di quella
//! dell'occupante.

use super::apps::{AppTargets, DENIED_SOUND, caller_steps, follow_me_on_test};
use super::{
    DIAL_HANGUP, DND_CONTROL_CONTEXT, DND_DESK_EVENT, DND_EVENT, DND_OFF_CODE, DND_ON_CODE,
    DND_TOGGLE_CODE, MARKER_DND, STEP_EVENT, dnd_context, dnd_device, dnd_key, dnd_queue_device,
    dnd_set_context, exten_block,
};
use crate::extension::Extension;
use crate::follow_me::FollowMe;
use crate::route::DestinationKind;
use crate::voicemail::Greeting;

/// Etichetta dell'uscita del non disturbare, in ogni exten con il controllo.
const DND_LABEL: &str = "dnd";
/// Etichetta del passo finale del follow-me nell'uscita dell'interno.
const FOLLOW_ME_LABEL: &str = "dndfm";
/// Chiusura «occupato»: il chiamante sente occupato, un trunk riceve 486.
const DND_BUSY: &str = "Hangup(17)";

/// Passo del controllo: con la chiave a `1` salta all'etichetta `dnd`.
pub(super) fn dnd_check(slug: &str, number: &str) -> String {
    format!(
        "GotoIf($[\"${{DB({})}}\"=\"1\"]?{DND_LABEL})",
        dnd_key(slug, number)
    )
}

/// Ultimo passo delle gambe con il controllo: la gamba in non disturbare
/// chiude con 17 senza squillare.
pub(super) fn dnd_busy_step() -> String {
    format!("({DND_LABEL}){DND_BUSY}")
}

/// Passi dell'etichetta `dnd` nell'exten dell'interno `extension`: il
/// marcatore del registro chiamate, poi l'uscita «nessuna risposta»:
/// 1. il passo finale (ring group o coda) del follow-me `follow_me`, se è
///    attivo (stessa espressione del suo controllo);
/// 2. altrimenti la casella con il saluto «non disponibile», se esiste e
///    `vm_on_no_answer` è acceso;
/// 3. altrimenti occupato.
pub(super) fn dnd_exit(
    apps: &AppTargets<'_>,
    extension: &Extension,
    follow_me: Option<&FollowMe>,
) -> Vec<String> {
    let slug = apps.slug;
    let number = extension.number.as_str();
    let mut steps = vec![format!(
        "({DND_LABEL})UserEvent({STEP_EVENT},kind: {MARKER_DND},extension: {number})"
    )];
    // Il passo finale come lo sceglie il follow-me: il primo ring group o
    // coda della catena, se esiste.
    let final_step = follow_me.and_then(|follow_me| {
        follow_me
            .destinations()
            .find(|destination| {
                matches!(
                    destination.kind,
                    DestinationKind::RingGroup | DestinationKind::Queue
                )
            })
            .filter(|destination| apps.exists(destination))
            .map(|destination| (follow_me.active_copy, destination))
    });
    let mut final_steps = Vec::new();
    if let Some((active_copy, destination)) = final_step {
        let key = format!("ygg/{slug}/followme/{number}");
        steps.push(format!(
            "GotoIf($[{}]?{FOLLOW_ME_LABEL})",
            follow_me_on_test(&key, active_copy)
        ));
        let owner = format!("il follow-me dell'interno {number}");
        final_steps = apps.steps(&owner, destination, None);
        if let Some(first) = final_steps.first_mut() {
            *first = format!("({FOLLOW_ME_LABEL}){first}");
        }
    }
    if extension.vm_on_no_answer && apps.boxes.contains_key(number) {
        steps.push(super::vm::box_goto(slug, number, Greeting::Unavailable));
    } else {
        steps.push(DND_BUSY.to_string());
    }
    steps.extend(final_steps);
    steps
}

/// Passi di rifiuto (etichetta `refuse`) dei codici: come `*21`.
fn refuse_steps(language: &str) -> [String; 4] {
    [
        "(refuse)Answer()".to_string(),
        format!("Set(CHANNEL(language)={language})"),
        format!("Playback({DENIED_SOUND})"),
        DIAL_HANGUP.to_string(),
    ]
}

/// Dialplan del non disturbare del tenant: gli exten del context interno
/// (codici, `*76{n}` con la spia) e i context `sys_dnd` e `sys_dndset`.
/// `numbers`: gli interni con il non disturbare, `desks`: le postazioni
/// (numero identificatore). Vuoto senza interni con il non disturbare.
pub(super) fn dnd_dialplan(
    slug: &str,
    language: &str,
    numbers: &[&str],
    desks: &[&str],
) -> (String, String) {
    if numbers.is_empty() {
        return (String::new(), String::new());
    }
    let sys_dnd = dnd_context(slug);
    let sys_dndset = dnd_set_context(slug);
    let mut internal = String::new();

    // `*76`, `*78`, `*79`: chi chiama (l'occupante da una postazione
    // occupata) deve avere il suo exten in `sys_dnd`.
    for (code, op) in [
        (DND_TOGGLE_CODE, "toggle"),
        (DND_ON_CODE, "on"),
        (DND_OFF_CODE, "off"),
    ] {
        let mut steps = vec![format!("Set(YGG_DND_OP={op})")];
        steps.extend(caller_steps(slug));
        steps.push(format!(
            "GotoIf($[! ${{DIALPLAN_EXISTS({sys_dnd},${{YGG_AGENT}},1)}}]?refuse)"
        ));
        steps.push(format!("Goto({sys_dnd},${{YGG_AGENT}},1)"));
        steps.extend(refuse_steps(language));
        internal.push_str(&exten_block(code, &steps));
    }
    // `*76{n}`: solo l'interno `n` stesso (anche da una postazione che
    // occupa); è anche l'exten dell'hint della spia.
    for number in numbers {
        let exten = format!("{DND_TOGGLE_CODE}{number}");
        let mut steps = vec!["Set(YGG_DND_OP=toggle)".to_string()];
        steps.extend(caller_steps(slug));
        steps.push(format!(
            "GotoIf($[\"${{YGG_AGENT}}\"!=\"{number}\"]?refuse)"
        ));
        steps.push(format!("Goto({sys_dnd},{number},1)"));
        steps.extend(refuse_steps(language));
        internal.push_str(&exten_block(&exten, &steps));
        internal.push_str(&format!(
            "exten => {exten},hint,{}\n",
            dnd_device(slug, number)
        ));
    }
    // `*76{p}`: il tasto del telefono della postazione inverte il non
    // disturbare dell'occupante; rifiuto se è libera o se chi chiama non è
    // l'occupante.
    for desk in desks {
        let exten = format!("{DND_TOGGLE_CODE}{desk}");
        let mut steps = vec!["Set(YGG_DND_OP=toggle)".to_string()];
        steps.extend(caller_steps(slug));
        steps.extend([
            format!("Set(YGG_U=${{FILTER(0-9a-zA-Z_,${{DB(ygg/{slug}/hotdesk/{desk})}})}})"),
            "GotoIf($[\"${YGG_U}\"=\"\"]?refuse)".to_string(),
            format!(
                "GotoIf($[\"${{FILTER(0-9a-zA-Z_,${{DB(ygg/{slug}/at/${{YGG_U}})}})}}\"!=\"{desk}\"]?refuse)"
            ),
            "GotoIf($[\"${YGG_AGENT}\"!=\"${YGG_U}\"]?refuse)".to_string(),
            format!("GotoIf($[! ${{DIALPLAN_EXISTS({sys_dnd},${{YGG_U}},1)}}]?refuse)"),
            format!("Goto({sys_dnd},${{YGG_U}},1)"),
        ]);
        steps.extend(refuse_steps(language));
        internal.push_str(&exten_block(&exten, &steps));
        internal.push_str(&format!(
            "exten => {exten},hint,{}\n",
            dnd_device(slug, desk)
        ));
    }

    let mut contexts = format!("[{sys_dnd}]\n");
    for number in numbers {
        let key = dnd_key(slug, number);
        contexts.push_str(&exten_block(
            number,
            &[
                "Answer()".to_string(),
                format!("Set(CHANNEL(language)={language})"),
                format!(
                    "Set(YGG_DND=${{IF($[\"${{YGG_DND_OP}}\"=\"on\"]?1:${{IF($[\"${{YGG_DND_OP}}\"=\"off\"]?0:${{IF($[\"${{DB({key})}}\"=\"1\"]?0:1)}})}})}})"
                ),
                format!("Gosub({sys_dndset},{number},1(${{YGG_DND}},phone,))"),
                "Playback(do-not-disturb&${IF($[${YGG_DND}=1]?activated:de-activated)})"
                    .to_string(),
                "Hangup(16)".to_string(),
            ],
        ));
    }
    contexts.push('\n');

    // Subroutine: `ARG1` il valore, `ARG2` l'origine, `ARG3` il `req`.
    // `YGG_PREV` si legge prima della scrittura; la postazione occupata
    // dall'interno copia la sua spia (§7).
    contexts.push_str(&format!("[{sys_dndset}]\n"));
    for number in numbers {
        let key = dnd_key(slug, number);
        contexts.push_str(&exten_block(
            number,
            &[
                format!("Set(YGG_PREV=${{IF($[\"${{DB({key})}}\"=\"1\"]?1:0)}})"),
                format!("Set(DB({key})=${{ARG1}})"),
                format!(
                    "Set(DEVICE_STATE({})=${{IF($[${{ARG1}}=1]?INUSE:NOT_INUSE)}})",
                    dnd_device(slug, number)
                ),
                // Device delle code: spento `UNAVAILABLE`, così l'hint di
                // `sys_agent` resta irraggiungibile con il telefono non
                // registrato (fix round 1).
                format!(
                    "Set(DEVICE_STATE({})=${{IF($[${{ARG1}}=1]?INUSE:UNAVAILABLE)}})",
                    dnd_queue_device(slug, number)
                ),
                format!("Set(YGG_AT=${{FILTER(0-9a-zA-Z_,${{DB(ygg/{slug}/at/{number})}})}})"),
                "GotoIf($[\"${YGG_AT}\"=\"\"]?done)".to_string(),
                format!(
                    "GotoIf($[\"${{FILTER(0-9a-zA-Z_,${{DB(ygg/{slug}/hotdesk/${{YGG_AT}})}})}}\"!=\"{number}\"]?done)"
                ),
                format!(
                    "Set(DEVICE_STATE({})=${{IF($[${{ARG1}}=1]?INUSE:NOT_INUSE)}})",
                    dnd_device(slug, "${YGG_AT}")
                ),
                format!(
                    "(done)UserEvent({DND_EVENT},slug: {slug},extension: {number},dnd: ${{ARG1}},prev: ${{YGG_PREV}},source: ${{ARG2}},req: ${{ARG3}})"
                ),
                "Return()".to_string(),
            ],
        ));
    }
    contexts.push('\n');
    (internal, contexts)
}

/// Passi di `sys_hotdesk` all'accesso: la spia della postazione copia il
/// non disturbare dell'occupante (§7).
pub(super) fn hotdesk_login_step(slug: &str) -> String {
    format!(
        "Set(DEVICE_STATE({})=${{IF($[\"${{DB(ygg/{slug}/dnd/${{YGG_USER}})}}\"=\"1\"]?INUSE:NOT_INUSE)}})",
        dnd_device(slug, "${YGG_DESK}")
    )
}

/// Passo di `sys_hotdesk` che spegne la spia della postazione `desk_var`
/// (una variabile del dialplan) lasciata libera.
pub(super) fn hotdesk_free_step(slug: &str, desk_var: &str) -> String {
    format!(
        "Set(DEVICE_STATE({})=NOT_INUSE)",
        dnd_device(slug, &format!("${{{desk_var}}}"))
    )
}

/// Context `ygg-dnd`: non disturbare per `yggdrasil` via ARI, come
/// `ygg-followme` (fuori da ogni tenant e mai incluso: ci arriva solo un
/// canale `Local/answer@ygg-dnd` creato via ARI, la cui parte `;1` esegue
/// `run` con le variabili). Richiesta: `YGG_REQ`, `YGG_SLUG`, `YGG_EXT`,
/// `YGG_OP` (`on`, `off`, `seed`, `desk`, `clear`), `YGG_SRC` (`api`,
/// `panel`, `tui`, `sync`), tutte filtrate.
/// - `on`/`off`/`seed` vogliono l'exten dell'interno in `sys_dndset` e
///   rispondono con il suo `UserEvent(YggDnd,…)` (`seed` scrive `1` solo
///   se la chiave manca, altrimenti un `YggDnd` con lo stato che resta e
///   `source: sync`);
/// - `desk` (una postazione) ricopia sulla sua spia lo stato
///   dell'occupante, `NOT_INUSE` se libera; `clear` cancella la chiave,
///   spegne la spia e mette il device delle code a `UNAVAILABLE` senza
///   controllare che l'interno esista (un interno cancellato deve potersi
///   pulire): rispondono
///   `UserEvent(YggDndDesk,req: …,status: ok)`;
/// - errori: `UserEvent(YggDnd,req: …,status: error)`.
pub(super) fn dnd_control_context() -> String {
    format!(
        "[{DND_CONTROL_CONTEXT}]\n\
         exten => answer,1,Answer()\n\
         same => n,Wait(10)\n\
         same => n,Hangup()\n\
         exten => run,1,Set(YGG_R=${{FILTER(0-9a-zA-Z,${{YGG_REQ}})}})\n\
         same => n,Set(YGG_S=${{FILTER(-0-9a-z,${{YGG_SLUG}})}})\n\
         same => n,Set(YGG_X=${{FILTER(0-9a-zA-Z_,${{YGG_EXT}})}})\n\
         same => n,Set(YGG_O=${{FILTER(a-z,${{YGG_OP}})}})\n\
         same => n,Set(YGG_C=${{FILTER(a-z,${{YGG_SRC}})}})\n\
         same => n,GotoIf($[\"${{YGG_R}}\"=\"\" | \"${{YGG_S}}\"=\"\" | \"${{YGG_X}}\"=\"\"]?bad)\n\
         same => n,GotoIf($[\"${{YGG_O}}\"=\"clear\"]?clear)\n\
         same => n,GotoIf($[\"${{YGG_O}}\"=\"desk\"]?desk)\n\
         same => n,GotoIf($[! ${{DIALPLAN_EXISTS(tenant-${{YGG_S}}-sys_dndset,${{YGG_X}},1)}}]?bad)\n\
         same => n,GotoIf($[\"${{YGG_O}}\"=\"on\"]?on)\n\
         same => n,GotoIf($[\"${{YGG_O}}\"=\"off\"]?off)\n\
         same => n,GotoIf($[\"${{YGG_O}}\"=\"seed\"]?seed)\n\
         same => n(bad),UserEvent({DND_EVENT},req: ${{YGG_R}},status: error)\n\
         same => n,Hangup()\n\
         same => n(on),Gosub(tenant-${{YGG_S}}-sys_dndset,${{YGG_X}},1(1,${{YGG_C}},${{YGG_R}}))\n\
         same => n,Hangup()\n\
         same => n(off),Gosub(tenant-${{YGG_S}}-sys_dndset,${{YGG_X}},1(0,${{YGG_C}},${{YGG_R}}))\n\
         same => n,Hangup()\n\
         same => n(seed),GotoIf($[${{DB_EXISTS(ygg/${{YGG_S}}/dnd/${{YGG_X}})}}]?seeded)\n\
         same => n,Gosub(tenant-${{YGG_S}}-sys_dndset,${{YGG_X}},1(1,sync,${{YGG_R}}))\n\
         same => n,Hangup()\n\
         same => n(seeded),Set(YGG_V=${{IF($[\"${{DB(ygg/${{YGG_S}}/dnd/${{YGG_X}})}}\"=\"1\"]?1:0)}})\n\
         same => n,UserEvent({DND_EVENT},slug: ${{YGG_S}},extension: ${{YGG_X}},dnd: ${{YGG_V}},prev: ${{YGG_V}},source: sync,req: ${{YGG_R}})\n\
         same => n,Hangup()\n\
         same => n(desk),GotoIf($[! ${{DIALPLAN_EXISTS(tenant-${{YGG_S}}-desk_${{YGG_X}})}}]?bad)\n\
         same => n,Set(YGG_V=0)\n\
         same => n,Set(YGG_U=${{FILTER(0-9a-zA-Z_,${{DB(ygg/${{YGG_S}}/hotdesk/${{YGG_X}})}})}})\n\
         same => n,GotoIf($[\"${{YGG_U}}\"=\"\"]?light)\n\
         same => n,GotoIf($[\"${{FILTER(0-9a-zA-Z_,${{DB(ygg/${{YGG_S}}/at/${{YGG_U}})}})}}\"!=\"${{YGG_X}}\"]?light)\n\
         same => n,Set(YGG_V=${{IF($[\"${{DB(ygg/${{YGG_S}}/dnd/${{YGG_U}})}}\"=\"1\"]?1:0)}})\n\
         same => n(light),Set(DEVICE_STATE(Custom:ygg-dnd-${{YGG_S}}-${{YGG_X}})=${{IF($[${{YGG_V}}=1]?INUSE:NOT_INUSE)}})\n\
         same => n,UserEvent({DND_DESK_EVENT},req: ${{YGG_R}},status: ok)\n\
         same => n,Hangup()\n\
         same => n(clear),Set(YGG_N=${{DB_DELETE(ygg/${{YGG_S}}/dnd/${{YGG_X}})}})\n\
         same => n,Set(DEVICE_STATE(Custom:ygg-dnd-${{YGG_S}}-${{YGG_X}})=NOT_INUSE)\n\
         same => n,Set(DEVICE_STATE(Custom:ygg-dndq-${{YGG_S}}-${{YGG_X}})=UNAVAILABLE)\n\
         same => n,UserEvent({DND_DESK_EVENT},req: ${{YGG_R}},status: ok)\n\
         same => n,Hangup()\n\n"
    )
}
