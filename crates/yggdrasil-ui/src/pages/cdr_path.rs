//! Percorso di una chiamata del registro, nella sola vista effettiva:
//! linea del tempo con diagramma di Gantt (bozza approvata
//! `docs/superpowers/specs/2026-10-31-cdr-timeline-bozza.html`) o tabella
//! dei passaggi in Data Grid.
//!
//! Linea del tempo: una riga per passaggio che attraversa testo e Gantt
//! (tempo, icona sulla linea verticale, frase con l'oggetto in grassetto e
//! dettagli, poi la corsia), separatore tratteggiato ed evidenziazione al
//! passaggio del mouse comuni. La colonna dei passaggi ha larghezza fissa e il
//! Gantt prende il resto, con un unico sfondo e la griglia della scala. Sotto
//! `md` le corsie vanno sotto l'elenco, a tutta larghezza (stessa struttura:
//! `display: contents` sulle righe e posizioni nella griglia dell'elenco).
//!
//! Solo dati già nel CDR: la conversazione è ricavata da `talk_ms` (finisce
//! con la chiamata), le attese in coda dall'ingresso all'uscita. Colori solo
//! dai token del tema.

use crate::components::ui::badge::{Badge, BadgeVariant};
use crate::pages::manage::{GridColumn, ListGrid};
use crate::server::{
    CdrPartyRow, CdrRow, CdrStepRow, PathViewChoice, format_duration, format_offset,
    queue_leave_detailed, step_columns, step_sentence,
};
use icons::{
    ArrowRightLeft, BellOff, BellRing, Check, ListOrdered, LogOut, MessageSquareText, Mic,
    PhoneIncoming, PhoneOutgoing, Route, Split, Square, X,
};
use leptos::prelude::*;
use std::sync::Arc;

// --- Scala del Gantt --------------------------------------------------------

/// Scala del diagramma: passo della griglia (`minor_ms`), linee marcate ed
/// etichette (`major_ms`) e fine della scala (`end_ms`, multiplo del passo,
/// mai sotto un passo).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GanttScale {
    pub minor_ms: i64,
    pub major_ms: i64,
    pub end_ms: i64,
}

/// Passi possibili della griglia, dal più fitto.
const STEPS_MS: [i64; 18] = [
    1_000, 2_000, 5_000, 10_000, 15_000, 30_000, 60_000, 120_000, 300_000, 600_000, 900_000,
    1_800_000, 3_600_000, 7_200_000, 10_800_000, 21_600_000, 43_200_000, 86_400_000,
];

/// Al massimo tante linee della griglia: più fitte non si leggono.
const MAX_LINES: i64 = 10;

/// Scala per una chiamata lunga `total_ms`: il passo più fitto con al massimo
/// [`MAX_LINES`] intervalli (42 s → 5 s, 8 min → 1 min, 1 h → 10 min), linee
/// marcate ogni due passi.
pub fn gantt_scale(total_ms: i64) -> GanttScale {
    let total = total_ms.max(1);
    let minor = STEPS_MS
        .iter()
        .copied()
        .find(|step| (total + step - 1) / step <= MAX_LINES)
        .unwrap_or(86_400_000);
    let end = ((total + minor - 1) / minor).max(1) * minor;
    GanttScale {
        minor_ms: minor,
        major_ms: minor * 2,
        end_ms: end,
    }
}

/// Etichetta di un punto della scala: `10s` sotto il minuto, `2 min`, poi
/// `h:mm:ss`.
fn scale_label(ms: i64, major_ms: i64) -> String {
    let seconds = ms / 1000;
    if major_ms < 60_000 {
        format!("{seconds}s")
    } else if ms == 0 {
        "0".to_string()
    } else if ms < 3_600_000 && seconds % 60 == 0 {
        format!("{} min", seconds / 60)
    } else {
        format_duration(ms)
    }
}

/// Percentuale di `ms` sulla scala, con due decimali.
fn percent(ms: i64, end_ms: i64) -> f64 {
    ms as f64 * 100.0 / end_ms.max(1) as f64
}

// --- Passaggi ---------------------------------------------------------------

/// Esito di un passaggio: colora icona e `Badge`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tone {
    Ok,
    Ko,
    Neutral,
    /// Chiusura: quadrato pieno.
    End,
}

/// Pezzo dei dettagli sotto la frase.
#[derive(Debug, Clone)]
enum Detail {
    Text(String),
    Badge(String, Tone),
}

/// Tipo di segmento del Gantt (colore e voce della legenda).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Segment {
    Wait,
    Ring,
    RingFailed,
    Talk,
    Span,
}

impl Segment {
    fn class(self) -> &'static str {
        match self {
            Self::Wait => "bg-muted-foreground/55 text-background",
            Self::Ring => "bg-(--chart-3) text-primary-foreground",
            Self::RingFailed => "bg-destructive/75 text-primary-foreground",
            Self::Talk => "bg-primary text-primary-foreground",
            Self::Span => "bg-primary/35 text-foreground dark:bg-(--chart-1)/30",
        }
    }
}

/// Cosa mostra la corsia di un passaggio.
#[derive(Debug, Clone, PartialEq)]
enum Bar {
    /// Segmento da `start` a `stop` (ms dall'inizio) con l'etichetta della
    /// durata.
    Segment {
        start: i64,
        stop: i64,
        kind: Segment,
        label: String,
    },
    /// Passaggio istantaneo: rombo, o quadrato per la chiusura.
    Mark { at: i64, end: bool },
}

/// Un passaggio pronto per la vista.
#[derive(Debug, Clone)]
struct Entry {
    offset_ms: i64,
    icon: Icon,
    tone: Tone,
    /// Frase: testo prima dell'oggetto, oggetto (in grassetto), testo dopo.
    before: String,
    object: String,
    after: String,
    details: Vec<Detail>,
    bar: Bar,
    /// Testo breve della corsia sotto `md` (dove la frase non è accanto).
    lane_label: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Icon {
    Incoming,
    Outgoing,
    Route,
    Split,
    Queue,
    QueueLeave,
    Ring,
    Answered,
    Failed,
    Transfer,
    Talk,
    Recording,
    Hangup,
    Dnd,
}

/// Durata breve: `9s` sotto il minuto, altrimenti `m:ss`.
fn short(ms: i64) -> String {
    let seconds = ms.max(0) / 1000;
    if seconds < 60 {
        format!("{seconds}s")
    } else {
        format_duration(ms)
    }
}

/// Esito come `Badge` se c'è.
fn outcome_detail(outcome: Option<&str>, ok: &[&str]) -> Option<Detail> {
    outcome.map(|outcome| {
        let tone = if ok.contains(&outcome) {
            Tone::Ok
        } else {
            Tone::Ko
        };
        Detail::Badge(outcome.to_string(), tone)
    })
}

fn sentence(before: &str, object: impl Into<String>, after: &str) -> (String, String, String) {
    (before.to_string(), object.into(), after.to_string())
}

/// La frase di [`step_sentence`] divisa intorno all'oggetto in grassetto:
/// il nome della coda, il soggetto del passaggio, o la destinazione
/// (`detail`) se il soggetto manca (`Altrimenti → interno 100`).
fn shared_sentence(step: &CdrStepRow) -> (String, String, String) {
    let text = step_sentence(step);
    let object = [
        step.name
            .as_deref()
            .filter(|_| step.kind.starts_with("queue")),
        Some(step.subject.as_str()),
        step.detail.as_deref(),
    ]
    .into_iter()
    .flatten()
    .find(|object| !object.is_empty() && text.contains(*object));
    match object.and_then(|object| text.split_once(object).map(|parts| (object, parts))) {
        Some((object, (before, after))) => sentence(before, object, after),
        None => (text, String::new(), String::new()),
    }
}

/// Frase, icona, esito e corsia di un passaggio. `index` è la sua posizione
/// in `steps` (l'attesa in coda finisce all'uscita dalla stessa coda che
/// segue), `total_ms` la durata della chiamata.
fn entry(steps: &[CdrStepRow], index: usize, total_ms: i64) -> Option<Entry> {
    let step = steps.get(index)?;
    let at = step.offset_ms;
    let subject = step.subject.clone();
    let outcome = step.outcome.as_deref();
    let mark = Bar::Mark { at, end: false };
    let span_to = |stop: i64| Bar::Segment {
        start: at,
        stop,
        kind: Segment::Span,
        label: short(stop - at),
    };
    let mut details = Vec::new();
    let (icon, tone, (before, object, after), bar) = match step.kind.as_str() {
        "inbound_trunk" => {
            if let Some(did) = &step.detail {
                details.push(Detail::Text(format!("DID {did}")));
            }
            let bar = Bar::Segment {
                start: at,
                stop: total_ms,
                kind: Segment::Span,
                label: format_duration((total_ms - at).max(0)),
            };
            (
                Icon::Incoming,
                Tone::Neutral,
                sentence("Entrata dal trunk ", subject, ""),
                bar,
            )
        }
        "inbound_route" => {
            details.extend(step.detail.clone().map(Detail::Text));
            (
                Icon::Split,
                Tone::Neutral,
                sentence("Rotta in entrata ", subject, ""),
                mark,
            )
        }
        "outbound_route" => {
            details.extend(
                step.detail
                    .clone()
                    .map(|rule| Detail::Text(format!("schema {rule}"))),
            );
            (
                Icon::Route,
                Tone::Neutral,
                sentence("Rotta in uscita ", subject, ""),
                mark,
            )
        }
        // Passaggi della Fase 2: la frase è quella condivisa con la TUI.
        "hotdesk" => (Icon::Route, Tone::Neutral, shared_sentence(step), mark),
        "schedule" => (Icon::Split, Tone::Neutral, shared_sentence(step), mark),
        "trunk_try" => (Icon::Outgoing, Tone::Ko, shared_sentence(step), mark),
        "trunk_full" => (Icon::Incoming, Tone::Ko, shared_sentence(step), mark),
        // Applicazioni di chiamata: frase condivisa con la TUI.
        "ivr" => (Icon::Split, Tone::Neutral, shared_sentence(step), mark),
        "ring_group" | "follow_me" => {
            let (icon, tone) = match outcome {
                Some("risposto") => (Icon::Answered, Tone::Ok),
                Some(_) => (Icon::Failed, Tone::Ko),
                None => (Icon::Ring, Tone::Neutral),
            };
            (icon, tone, shared_sentence(step), mark)
        }
        "sound" => (Icon::Talk, Tone::Neutral, shared_sentence(step), mark),
        "external_refused" | "hop_limit" => (Icon::Failed, Tone::Ko, shared_sentence(step), mark),
        // Parcheggio, paging e filtro segretaria: frase condivisa con la TUI.
        "parked" => (Icon::Queue, Tone::Neutral, shared_sentence(step), mark),
        "retrieved" => (Icon::Answered, Tone::Ok, shared_sentence(step), mark),
        "park_timeout" => (Icon::QueueLeave, Tone::Neutral, shared_sentence(step), mark),
        "paging" => (Icon::Talk, Tone::Neutral, shared_sentence(step), mark),
        "screened" => (Icon::Split, Tone::Neutral, shared_sentence(step), mark),
        // Interno in non disturbare: frase condivisa con la TUI.
        "dnd" => (Icon::Dnd, Tone::Neutral, shared_sentence(step), mark),
        // Casella vocale e conferenze: frase condivisa con la TUI.
        "voicemail" => {
            let tone = match outcome {
                Some("messaggio lasciato") => Tone::Ok,
                Some(_) => Tone::Ko,
                None => Tone::Neutral,
            };
            (Icon::Talk, tone, shared_sentence(step), mark)
        }
        "voicemail_access" => (Icon::Route, Tone::Neutral, shared_sentence(step), mark),
        "conference" => (Icon::Talk, Tone::Neutral, shared_sentence(step), mark),
        "recording" => (Icon::Recording, Tone::Neutral, shared_sentence(step), mark),
        "passed_by_secretary" => (Icon::Transfer, Tone::Neutral, shared_sentence(step), mark),
        "outbound_trunk" => {
            let result = outcome_detail(outcome, &["risposto"]);
            let tone = match &result {
                Some(Detail::Badge(_, tone)) => *tone,
                _ => Tone::Neutral,
            };
            details.extend(result);
            if let Some(code) = &step.detail {
                details.push(Detail::Text(format!("causa {code}")));
            }
            let bar = span_to(step.duration_ms.map_or(total_ms, |duration| at + duration));
            (
                Icon::Outgoing,
                tone,
                sentence("Uscita dal trunk ", subject, ""),
                bar,
            )
        }
        "queue_enter" => {
            // L'attesa: fino all'uscita dalla stessa coda, se c'è.
            let leave = steps
                .iter()
                .skip(index + 1)
                .find(|other| other.kind == "queue_leave" && other.subject == step.subject);
            let stop = leave.map_or(total_ms, |leave| leave.offset_ms);
            let wait = leave
                .and_then(|leave| leave.duration_ms)
                .unwrap_or(stop - at);
            details.push(Detail::Badge(
                format!("attesa {}", short(wait)),
                Tone::Neutral,
            ));
            let bar = Bar::Segment {
                start: at,
                stop,
                kind: Segment::Wait,
                label: short(wait),
            };
            let text = if step.name.is_some() {
                shared_sentence(step)
            } else {
                sentence("In coda ", subject, "")
            };
            (Icon::Queue, Tone::Neutral, text, bar)
        }
        "queue_leave" => {
            details.extend(outcome_detail(outcome, &["risposta"]));
            if let Some(wait) = step.duration_ms {
                details.push(Detail::Text(format!("attesa totale {}", short(wait))));
            }
            // Nel formato nuovo l'esito può essere anche un'uscita della coda.
            let detailed = queue_leave_detailed(step);
            let lost = outcome == Some("persa") || (detailed && outcome != Some("risposta"));
            let tone = if lost { Tone::Ko } else { Tone::Neutral };
            let text = if detailed {
                shared_sentence(step)
            } else {
                sentence("Uscita dalla coda ", subject, "")
            };
            (Icon::QueueLeave, tone, text, mark)
        }
        "ring" => {
            let target = if step.external {
                format!("il numero {subject}")
            } else {
                format!("interno {subject}")
            };
            let (icon, tone, kind) = match outcome {
                Some("risposto") => (Icon::Answered, Tone::Ok, Segment::Ring),
                Some(_) => (Icon::Failed, Tone::Ko, Segment::RingFailed),
                None => (Icon::Ring, Tone::Neutral, Segment::Ring),
            };
            details.extend(outcome_detail(outcome, &["risposto"]));
            let bar = match step.duration_ms {
                Some(duration) => {
                    details.push(Detail::Text(format!("dopo {}", short(duration))));
                    Bar::Segment {
                        start: at,
                        stop: at + duration,
                        kind,
                        label: short(duration),
                    }
                }
                None => mark,
            };
            (icon, tone, sentence("Squilla ", target, ""), bar)
        }
        "click_to_call" => {
            // Lo squillo dell'interno che ha chiesto la chiamata: come un
            // `ring`, con la frase condivisa con la tabella e la TUI.
            let (icon, tone, kind) = match outcome {
                Some("risposto") => (Icon::Answered, Tone::Ok, Segment::Ring),
                Some(_) => (Icon::Failed, Tone::Ko, Segment::RingFailed),
                None => (Icon::Ring, Tone::Neutral, Segment::Ring),
            };
            details.extend(outcome_detail(outcome, &["risposto"]));
            let bar = match step.duration_ms {
                Some(duration) => {
                    details.push(Detail::Text(format!("dopo {}", short(duration))));
                    Bar::Segment {
                        start: at,
                        stop: at + duration,
                        kind,
                        label: short(duration),
                    }
                }
                None => mark,
            };
            (
                icon,
                tone,
                sentence("Click-to-call dall'interno ", subject, ""),
                bar,
            )
        }
        "transfer" => {
            let failed = outcome.is_some_and(|outcome| outcome != "Success");
            details.extend(step.detail.clone().map(Detail::Text));
            if failed {
                details.push(Detail::Badge("non riuscito".to_string(), Tone::Ko));
            }
            let before = match &step.from {
                Some(from) => format!("Trasferita da {from} a "),
                None => "Trasferita a ".to_string(),
            };
            let tone = if failed { Tone::Ko } else { Tone::Neutral };
            (Icon::Transfer, tone, (before, subject, String::new()), mark)
        }
        "hangup" => {
            let before = match subject.as_str() {
                "chiamante" | "chiamato" => "Chiusa dal ",
                _ => "Chiusa da ",
            };
            // La causa come nella tabella (`causa 16 "Normal Clearing"`).
            let [_, _, _, cause, _] = step_columns(step);
            if !cause.is_empty() {
                details.push(Detail::Text(cause));
            }
            details
                .extend(outcome.map(|outcome| Detail::Badge(outcome.to_string(), Tone::Neutral)));
            (
                Icon::Hangup,
                Tone::End,
                sentence(before, subject, ""),
                Bar::Mark { at, end: true },
            )
        }
        kind => {
            let bar = match step.duration_ms {
                Some(duration) => span_to(at + duration),
                None => mark,
            };
            (
                Icon::Route,
                Tone::Neutral,
                (format!("{kind}: "), subject, String::new()),
                bar,
            )
        }
    };
    let lane_label = format!("{} {}", format_offset(at), object);
    Some(Entry {
        offset_ms: at,
        icon,
        tone,
        before,
        object,
        after,
        details,
        bar,
        lane_label,
    })
}

/// La conversazione (ricavata da `talk_ms`: finisce con la chiamata) con chi
/// ha risposto.
fn talk_entry(row: &CdrRow) -> Option<Entry> {
    (row.talk_ms > 0).then(|| {
        let start = (row.total_ms - row.talk_ms).max(0);
        let with = row
            .answered_by
            .clone()
            .unwrap_or_else(|| row.callee.number.clone());
        Entry {
            offset_ms: start,
            icon: Icon::Talk,
            tone: Tone::Ok,
            before: "Conversazione con ".to_string(),
            object: with.clone(),
            after: String::new(),
            details: vec![Detail::Text(format!(
                "durata {}",
                format_duration(row.talk_ms)
            ))],
            bar: Bar::Segment {
                start,
                stop: row.total_ms,
                kind: Segment::Talk,
                label: format_duration(row.talk_ms),
            },
            lane_label: format!("{} {with}", format_offset(start)),
        }
    })
}

/// I passaggi del CDR in ordine, con la conversazione inserita al suo
/// inizio (prima dei passaggi che vengono dopo, come la chiusura).
fn entries(row: &CdrRow) -> Vec<Entry> {
    let mut entries: Vec<Entry> = (0..row.steps.len())
        .filter_map(|index| entry(&row.steps, index, row.total_ms))
        .collect();
    if let Some(talk) = talk_entry(row) {
        let at = entries
            .iter()
            .position(|entry| entry.offset_ms > talk.offset_ms)
            .unwrap_or(entries.len());
        entries.insert(at, talk);
    }
    entries
}

// --- Vista ------------------------------------------------------------------

/// Classi del `Badge` per un esito (contorno e sfondo tenui come nella bozza).
fn badge_class(tone: Tone) -> &'static str {
    match tone {
        Tone::Ok => {
            "rounded-full px-2 py-0 font-medium border-primary/30 bg-primary/10 text-primary dark:text-(--chart-1)"
        }
        Tone::Ko => {
            "rounded-full px-2 py-0 font-medium border-destructive/30 bg-destructive/10 text-destructive"
        }
        Tone::Neutral | Tone::End => "rounded-full px-2 py-0 font-medium",
    }
}

/// Esito della chiamata come `Badge` (riga dell'elenco e intestazione).
pub fn call_outcome_badge(outcome: &str, text: String) -> AnyView {
    let tone = match outcome {
        "Risposta" => Tone::Ok,
        "Interrotta" => Tone::Neutral,
        _ => Tone::Ko,
    };
    let variant = if tone == Tone::Neutral {
        BadgeVariant::Muted
    } else {
        BadgeVariant::Outline
    };
    view! { <Badge variant=variant class=badge_class(tone)>{text}</Badge> }.into_any()
}

fn detail_view(detail: Detail) -> AnyView {
    match detail {
        Detail::Text(text) => view! { <span>{text}</span> }.into_any(),
        Detail::Badge(text, tone) => {
            let variant = if matches!(tone, Tone::Neutral | Tone::End) {
                BadgeVariant::Muted
            } else {
                BadgeVariant::Outline
            };
            view! { <Badge variant=variant class=badge_class(tone)>{text}</Badge> }.into_any()
        }
    }
}

fn icon_view(icon: Icon) -> AnyView {
    match icon {
        Icon::Incoming => view! { <PhoneIncoming /> }.into_any(),
        Icon::Outgoing => view! { <PhoneOutgoing /> }.into_any(),
        Icon::Route => view! { <Route /> }.into_any(),
        Icon::Split => view! { <Split /> }.into_any(),
        Icon::Queue => view! { <ListOrdered /> }.into_any(),
        Icon::QueueLeave => view! { <LogOut /> }.into_any(),
        Icon::Ring => view! { <BellRing /> }.into_any(),
        Icon::Answered => view! { <Check /> }.into_any(),
        Icon::Failed => view! { <X /> }.into_any(),
        Icon::Transfer => view! { <ArrowRightLeft /> }.into_any(),
        Icon::Talk => view! { <MessageSquareText /> }.into_any(),
        Icon::Recording => view! { <Mic /> }.into_any(),
        Icon::Hangup => view! { <Square class="fill-current" /> }.into_any(),
        Icon::Dnd => view! { <BellOff /> }.into_any(),
    }
}

/// Cerchio dell'icona: verde riuscito, rosso fallito, neutro, quadrato pieno
/// per la chiusura (sfondo pieno: la linea verticale passa sotto).
fn icon_class(tone: Tone) -> &'static str {
    match tone {
        Tone::Ok => {
            "rounded-full border-primary text-primary bg-[color-mix(in_oklch,var(--primary)_10%,var(--card))] dark:text-(--chart-1)"
        }
        Tone::Ko => {
            "rounded-full border-destructive text-destructive bg-[color-mix(in_oklch,var(--destructive)_8%,var(--card))]"
        }
        Tone::Neutral => "rounded-full border-border text-muted-foreground bg-card",
        Tone::End => "rounded-[4px] border-foreground bg-foreground text-background",
    }
}

/// Chi chiama o chi riceve, con il nome se c'è.
fn party_text(party: &CdrPartyRow) -> String {
    match &party.name {
        Some(name) => format!("{} {name}", party.number),
        None => party.number.clone(),
    }
}

/// Percorso di una chiamata (contenuto della riga aperta): avviso di
/// percorso incompleto, intestazione della chiamata e la sola vista `view`.
#[component]
pub fn CdrPath(row: CdrRow, #[prop(into)] view: Signal<PathViewChoice>) -> impl IntoView {
    let incomplete = row.incomplete.then(|| {
        view! {
            <p
                class="rounded-md border border-amber-500/60 px-3 py-1.5 text-sm text-amber-800 dark:text-amber-300"
                role="status"
                data-name="IncompletePath"
            >
                "Chiamata con percorso incompleto: il servizio ha perso parte degli eventi."
            </p>
        }
    });
    let outcome_text = match &row.answered_by {
        Some(by) if row.outcome == "Risposta" => format!("Risposta da {by}"),
        _ => row.outcome.clone(),
    };
    let mut meta = format!(
        "{} · {} · durata {}",
        row.direction,
        row.started,
        format_duration(row.total_ms)
    );
    if row.talk_ms > 0 {
        meta.push_str(&format!(
            " · conversazione {}",
            format_duration(row.talk_ms)
        ));
    }
    let header = view! {
        <div class="flex flex-wrap items-center gap-x-4 gap-y-1 border-b pb-2">
            <span class="font-semibold">
                <span class="font-mono">{party_text(&row.caller)}</span>
                " → "
                <span class="font-mono">{party_text(&row.callee)}</span>
            </span>
            {call_outcome_badge(&row.outcome, outcome_text)}
            <span class="text-xs text-muted-foreground">{meta}</span>
        </div>
    };
    let row = StoredValue::new(row);
    let body = move || {
        let row = row.get_value();
        match view.get() {
            PathViewChoice::Timeline => view! { <PathTimeline row=row /> }.into_any(),
            PathViewChoice::Table => view! { <PathTable row=row /> }.into_any(),
        }
    };
    view! {
        <div data-name="CdrPath" class="flex flex-col gap-2 text-sm">
            {incomplete}
            {header}
            {body}
        </div>
    }
    .into_any()
}

/// Colonne della riga di un passaggio da `md`: tempo, icona, frase (larghezza
/// fissa), corsia del Gantt (il resto). La corsia parte a 56+28+340 px.
const ROW_COLUMNS: &str = "md:grid md:grid-cols-[56px_28px_340px_minmax(0,1fr)]";

/// Linea del tempo con il diagramma di Gantt.
#[component]
fn PathTimeline(row: CdrRow) -> impl IntoView {
    let scale = gantt_scale(row.total_ms);
    let end = scale.end_ms;
    let entries = entries(&row);
    let count = entries.len();
    // Passo e linee marcate in percentuale della corsia (sfondo ripetuto).
    let grid_style = format!(
        "--gantt-minor:{:.4}%;--gantt-major:{:.4}%;",
        percent(scale.minor_ms, end),
        percent(scale.major_ms, end)
    );
    let ticks = || {
        (0..=end / scale.major_ms)
            .map(|index| {
                let at = index * scale.major_ms;
                // La prima etichetta parte dall'inizio, quella sulla fine
                // della scala finisce lì: nessuna esce dal pannello.
                let class = if index == 0 {
                    "absolute whitespace-nowrap"
                } else if at == end {
                    "absolute -translate-x-full whitespace-nowrap"
                } else {
                    "absolute -translate-x-1/2 whitespace-nowrap"
                };
                view! {
                    <span class=class style=format!("left:{:.2}%", percent(at, end))>
                        {scale_label(at, scale.major_ms)}
                    </span>
                }
            })
            .collect_view()
    };
    let rows = entries
        .into_iter()
        .enumerate()
        .map(|(index, entry)| {
            // Sotto `md` le righe spariscono (`contents`): testo nelle righe
            // 1..n della griglia dell'elenco, corsie dalla n+2 (dopo la scala).
            let style = format!("--path-row:{};--lane-row:{};", index + 1, count + index + 2);
            let rail = match (index == 0, index + 1 == count) {
                (true, true) => "before:hidden",
                (true, false) => "before:top-4",
                (false, true) => "before:bottom-[calc(100%-16px)]",
                (false, false) => "",
            };
            let separator = if index == 0 {
                ""
            } else {
                "md:border-t md:border-dashed"
            };
            let details = (!entry.details.is_empty()).then(|| {
                view! {
                    <div class="mt-0.5 flex flex-wrap items-center gap-1.5 text-xs text-muted-foreground">
                        {entry.details.into_iter().map(detail_view).collect_view()}
                    </div>
                }
            });
            let lane = match entry.bar {
                Bar::Segment { start, stop, kind, label } => {
                    let start = start.clamp(0, end);
                    let stop = stop.clamp(start, end);
                    let width = percent(stop - start, end);
                    let style = format!("left:{:.2}%;width:{:.2}%", percent(start, end), width);
                    // L'etichetta solo dove ci sta.
                    let label = (width >= 6.0).then_some(label);
                    view! {
                        <span
                            data-name="GanttSegment"
                            class=format!(
                                "absolute top-3.5 flex h-3 items-center justify-end overflow-hidden whitespace-nowrap rounded-[3px] px-1 text-[10.5px] font-semibold md:top-2 md:h-[18px] group-hover/step:outline-2 group-hover/step:outline-offset-1 group-hover/step:outline-primary/45 {}",
                                kind.class(),
                            )
                            style=style
                        >
                            {label}
                        </span>
                    }
                    .into_any()
                }
                Bar::Mark { at, end: closing } => {
                    let shape = if closing { "" } else { "rotate-45" };
                    view! {
                        <span
                            data-name="GanttMark"
                            class=format!(
                                "absolute top-3.5 size-2.5 -translate-x-1/2 rounded-[2px] bg-foreground md:top-3 group-hover/step:outline-2 group-hover/step:outline-offset-1 group-hover/step:outline-primary/45 {shape}",
                            )
                            style=format!("left:{:.2}%", percent(at.clamp(0, end), end))
                        ></span>
                    }
                    .into_any()
                }
            };
            view! {
                <li
                    data-name="PathStep"
                    style=style
                    class=format!(
                        "group/step relative max-md:contents md:hover:bg-primary/7 {ROW_COLUMNS} {separator}",
                    )
                >
                    <span class="pt-2 font-mono text-xs tabular-nums text-muted-foreground max-md:col-start-1 max-md:row-start-(--path-row) md:pt-[11px]">
                        {format_offset(entry.offset_ms)}
                    </span>
                    <span class=format!(
                        "relative flex justify-center self-stretch before:absolute before:inset-y-0 before:w-0.5 before:bg-border max-md:col-start-2 max-md:row-start-(--path-row) {rail}",
                    )>
                        <span
                            data-name="PathIcon"
                            class=format!(
                                "relative z-[1] mt-1.5 grid size-6 place-items-center border-2 [&_svg]:size-3.5 {}",
                                icon_class(entry.tone),
                            )
                        >
                            {icon_view(entry.icon)}
                        </span>
                    </span>
                    <div class="min-w-0 px-3 pt-2 pb-2.5 max-md:col-start-3 max-md:row-start-(--path-row)">
                        <div class="font-medium">
                            {entry.before}
                            <strong class="font-semibold">{entry.object}</strong>
                            {entry.after}
                        </div>
                        {details}
                    </div>
                    <div
                        data-name="GanttLane"
                        class="relative z-[1] min-h-8 self-stretch max-md:col-span-3 max-md:row-start-(--lane-row) max-md:border-x max-md:border-b max-md:border-dashed max-md:bg-muted/60 max-md:bg-[repeating-linear-gradient(to_right,var(--border)_0_1px,transparent_1px_var(--gantt-minor))] md:min-h-10"
                    >
                        <span class="absolute top-0 left-1 text-[10px] leading-3.5 text-muted-foreground md:hidden">
                            {entry.lane_label}
                        </span>
                        {lane}
                    </div>
                </li>
            }
        })
        .collect_view();
    let legend = [
        ("bg-muted-foreground/55", "attesa"),
        ("bg-(--chart-3)", "squillo"),
        ("bg-destructive/75", "squillo senza risposta"),
        ("bg-primary", "conversazione"),
        ("bg-primary/35 dark:bg-(--chart-1)/30", "chiamata"),
    ]
    .into_iter()
    .map(|(color, text)| {
        view! {
            <span class="inline-flex items-center gap-1">
                <i class=format!("inline-block size-2.5 rounded-[2px] {color}")></i>
                {text}
            </span>
        }
    })
    .collect_view();
    view! {
        <div data-name="PathTimeline" class="flex flex-col" style=grid_style>
            // Scala da `md`: sopra le corsie, allineata alla colonna del Gantt.
            <div aria-hidden="true" class=format!("hidden text-[11px] text-muted-foreground {ROW_COLUMNS}")>
                <div class="relative col-start-4 h-4 tabular-nums">{ticks()}</div>
            </div>
            <ol class="relative grid grid-cols-[48px_28px_minmax(0,1fr)] md:block">
                // Sfondo unico del Gantt da `md`: griglia ogni passo, linee
                // più marcate ogni due.
                <li
                    data-name="PathGantt"
                    aria-hidden="true"
                    class="pointer-events-none absolute inset-y-0 right-0 left-[424px] hidden rounded-md border bg-muted/60 bg-[repeating-linear-gradient(to_right,color-mix(in_oklch,var(--muted-foreground)_35%,transparent)_0_1px,transparent_1px_var(--gantt-major)),repeating-linear-gradient(to_right,var(--border)_0_1px,transparent_1px_var(--gantt-minor))] md:block"
                ></li>
                {rows}
                // Scala sotto `md`: fra l'elenco e le corsie.
                <li
                    aria-hidden="true"
                    class="relative col-span-3 mt-2 h-4 text-[11px] tabular-nums text-muted-foreground md:hidden"
                    style=format!("grid-row:{}", count + 1)
                >
                    {ticks()}
                </li>
            </ol>
            <div class="mt-2 flex flex-wrap gap-x-3.5 gap-y-1 text-xs text-muted-foreground">{legend}</div>
        </div>
    }
    .into_any()
}

/// Tabella dei passaggi in Data Grid, in sola lettura (colonne di
/// [`step_columns`], come la TUI).
#[component]
fn PathTable(row: CdrRow) -> impl IntoView {
    let columns = vec![
        GridColumn::new("time", "Tempo", 80).class("font-mono tabular-nums"),
        GridColumn::new("kind", "Passaggio", 170),
        GridColumn::new("object", "Oggetto", 240)
            .grow()
            .class("font-mono"),
        GridColumn::new("result", "Esito", 200),
        GridColumn::new("duration", "Durata", 90).class("font-mono tabular-nums"),
    ];
    let rows: Vec<(usize, [String; 5])> = row.steps.iter().map(step_columns).enumerate().collect();
    view! {
        <div data-name="PathTable">
            <ListGrid
                label="Passaggi"
                columns=columns
                rows=Signal::stored(rows)
                row_key=Arc::new(|row: &(usize, [String; 5])| row.0.to_string())
                cell=Arc::new(|row: &(usize, [String; 5]), key: &'static str| {
                    let index = match key {
                        "time" => 0,
                        "kind" => 1,
                        "object" => 2,
                        "result" => 3,
                        _ => 4,
                    };
                    row.1.get(index).cloned().unwrap_or_default().into_any()
                })
                row_href=Arc::new(|_: &(usize, [String; 5])| None)
                empty=|| view! { "Nessun passaggio registrato." }
            />
        </div>
    }
    .into_any()
}
