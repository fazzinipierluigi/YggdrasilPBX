//! Editor dei passi comune agli attuatori (Fase 5, pezzo 2, spec §19) e
//! agli instradamenti dinamici (pezzo 3, spec §18), estratto dall'editor
//! degli attuatori: dalla scheda (tasto `s`) si apre una finestra con la
//! sequenza ad albero rientrato, come l'editor del pannello. I rami di una
//! condizione («Allora», «Altrimenti») e di una richiesta HTTP («In caso di
//! errore») sono righe dell'albero che si aprono e si chiudono.
//!
//! La modalità ([`FlowMode`]) cambia solo ciò che la spec chiede per gli
//! instradamenti: il riquadro dell'avviso del §17.1 in cima, i rami che
//! finiscono senza destinazione segnati con `!` e una riga ciascuno in
//! fondo (la chiamata va al ripiego), il segno «Scrive?» sui passi HTTP con
//! un metodo che non è di sola lettura, la nota del passo «Riaggancia» e
//! l'operazione di salvataggio.
//!
//! Tasti: ↑↓ si muovono (←→ chiudono e aprono un ramo), `Invio` apre o
//! chiude un ramo (su un passo senza rami lo modifica), `a` aggiunge un
//! passo dopo quello scelto, `A` lo aggiunge dentro un ramo, `e` modifica in
//! un modulo del tipo, `d` elimina con conferma, `K`/`J` spostano su e giù
//! nella stessa lista, `s` salva la lista intera. Le righe del 422 si
//! mostrano per percorso («Passo 3 → Allora → passo 1: …») con la stessa
//! traduzione del pannello.
//!
//! Le regole (limiti, nomi, modelli, segreti) le applica il servizio: qui si
//! costruisce la lista e si manda com'è. Nessun passo si esegue da qui
//! (Ruling 27 della spec) e il valore di un segreto non c'è: un passo porta
//! solo l'identificatore della credenziale.
//!
//! I campi a più righe (intestazioni, corpo, estrazioni, condizioni) si
//! scrivono in una riga sola, con `\n` al posto dell'a capo e `\\` per una
//! barra rovesciata vera.
//!
//! Il passo `script` (pezzo 4a, spec degli script §14 e §24) sceglie lo
//! script fra quelli del tenant (con `Scripts: Elenco`; senza, se ne scrive
//! l'identificatore); il ramo «In caso di errore» c'è solo col gestore
//! acceso: spento, `on_error` non parte affatto (mai `[]`, che è un gestore
//! vuoto). Se gli script non possono girare sul server e la sequenza ne ha
//! uno, un riquadro lo dice in cima.

use std::collections::BTreeSet;

use crossterm::event::{KeyCode, KeyEvent};
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::Line;
use serde_json::Value;

use ratatui::style::Color;
use ratatui::widgets::{Block, Borders};
use yggdrasil_ui::actuators::{self as texts, issue_label};
use yggdrasil_ui::call_apps::DestinationContext;
use yggdrasil_ui::dynamic_routes as route_texts;
use yggdrasil_ui::scripts as script_texts;
use yggdrasil_ui::server::{
    AccessLevel, ActuatorEditorView, DestinationChoices, DynamicRouteEditorView, ManageError,
    Permissions, ScriptChoice, ScriptsPage, SecretChoice, StepIssueRow,
};
use yggdrasil_wire::actuators::ActuatorPatchInput;
use yggdrasil_wire::destination::{Destination, DestinationKind};
use yggdrasil_wire::dynamic_routes::DynamicRoutePatchInput;
use yggdrasil_wire::flow::{
    AuthMode, HttpAuth, HttpBody, HttpStep, IfStep, Match, PlayStep, ReadDigitsStep,
    ScriptDestination, ScriptStep, SetStep, Step, Terminator, WaitStep,
};
use yggdrasil_wire::scripts::SandboxView;

use crate::protocol::Op;
use crate::ui::actuators::ActuatorCall;
use crate::ui::app::{Action, Effects, FormOverlay, Notice, Overlay, Purpose, Submit, decode};
use crate::ui::confirm::{Confirm, ConfirmEvent, Then};
use crate::ui::destination::{Editor, Slot, read_slot, slot_fields, sound_field, toggle_field};
use crate::ui::form::{Field, Form, FormEvent};
use crate::ui::layout::{
    KeyHint, error_style, hint_spans, muted_style, popup, render_form_overlay, wrapped,
};
use crate::ui::manage::{clip, form_overlay};

const MAX_URL_CHARS: usize = 2048;
const MAX_TEXT_CHARS: usize = 4096;
/// Corpo e intestazioni: quanto accetta il server (`MAX_BODY_BYTES` di
/// heimdall, 16 KiB); oltre, il 422 lo dice.
const MAX_BODY_CHARS: usize = 16 * 1024;
const MAX_NAME_CHARS: usize = 64;

const NO_BRANCHES: &str =
    "Questo passo non ha rami: scegli una condizione, una richiesta HTTP o un ramo.";
const BRANCH_NOT_EDITABLE: &str =
    "Un ramo non si modifica: scegli un passo, o aggiungine uno con a.";
const BRANCH_NOT_DELETABLE: &str = "Un ramo non si elimina: si svuota togliendo i suoi passi.";
const HANGUP_NO_FIELDS: &str = "Riaggancia la chiamata: nessun campo.";
const NEW_STEP_TITLE: &str = "Aggiungi un passo";
const NEW_STEP_INTRO: &str = "Scegli il tipo: il passo nasce con valori che poi si completano.";
const DISCARD_TITLE: &str = "Chiudere senza salvare?";
const DISCARD_LINE: &str = "Le modifiche ai passi non salvate vanno perse.";
const SAVING: &str = "Salvataggio…";
const VARIABLES_HINT: &str =
    "Variabili: {{caller.number}}, {{caller.name}}, {{dialed}}, {{now.time}} e quelle assegnate.";
const LINES_HINT: &str = "Più righe: scrivi \\n; una barra rovesciata vera è \\\\.";

/// Destinazione di un passo `goto`: gli stessi tipi di una rotta.
const GOTO_SLOT: Slot = Slot {
    kind: "destination_type",
    target: "destination_number",
    priority: "destination_priority",
    greeting: Some("destination_greeting"),
    label: "Destinazione",
    context: Some(DestinationContext::Route),
    optional: false,
};

// ------------------------------------------------------- testo a righe ----

/// Il testo con gli a capo scritti `\n` e le barre rovesciate `\\`, per un
/// campo di una riga.
pub fn pack(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => {}
            other => out.push(other),
        }
    }
    out
}

/// Inverso di [`pack`]: `\n` è un a capo, `\\` una barra; ogni altra barra
/// resta com'è.
pub fn unpack(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.peek() {
            Some('n') => {
                chars.next();
                out.push('\n');
            }
            Some('\\') => {
                chars.next();
                out.push('\\');
            }
            _ => out.push('\\'),
        }
    }
    out
}

// ------------------------------------------------------------ modalità ----

/// Di chi sono i passi: cambia l'avviso, i segni e il salvataggio.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FlowMode {
    Actuator,
    DynamicRoute,
}

/// Stile dei segni d'avviso (rami aperti, «Scrive?», il riquadro).
fn warn_style() -> Style {
    Style::new().fg(Color::Yellow)
}

// -------------------------------------------------------------- albero ----

/// Che riga dell'albero è.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowKind {
    Step,
    /// Una lista figlia di un passo: «Allora», «Altrimenti», «In caso di
    /// errore».
    Branch,
}

/// Una riga dell'albero a video.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreeRow {
    /// Percorso del passo (`2.then.0`) o del ramo (`2.then`).
    pub path: String,
    pub depth: usize,
    pub kind: RowKind,
    pub text: String,
    /// `Some(true)`: ha altro dentro ed è aperta; `Some(false)`: chiusa;
    /// `None`: niente da aprire.
    pub open: Option<bool>,
    /// Solo per gli instradamenti: la riga chiude una lista che finisce
    /// senza destinazione (l'ultimo passo, o il ramo vuoto): segno `!`.
    pub open_end: bool,
    /// Solo per gli instradamenti: un passo HTTP con un metodo che può
    /// scrivere (segno «Scrive?»).
    pub writes: bool,
}

/// I rami di un passo: nome nel percorso, etichetta e passi.
fn branches_of(step: &Step) -> Vec<(&'static str, &'static str, &[Step])> {
    match step {
        Step::If(branch) => vec![
            ("then", texts::BRANCH_THEN, branch.then.as_slice()),
            ("else", texts::BRANCH_ELSE, branch.else_.as_slice()),
        ],
        Step::Http(http) => vec![("on_error", texts::BRANCH_ON_ERROR, http.on_error.as_slice())],
        // Il ramo c'è solo col gestore acceso (anche vuoto).
        Step::Script(script) => script
            .on_error
            .as_deref()
            .map(|on_error| vec![("on_error", texts::BRANCH_ON_ERROR, on_error)])
            .unwrap_or_default(),
        _ => Vec::new(),
    }
}

fn join_path(list: &str, index: usize) -> String {
    if list.is_empty() {
        index.to_string()
    } else {
        format!("{list}.{index}")
    }
}

fn push_list(
    steps: &[Step],
    list: &str,
    depth: usize,
    closed: &BTreeSet<String>,
    out: &mut Vec<TreeRow>,
) {
    for (index, step) in steps.iter().enumerate() {
        let path = join_path(list, index);
        let branches = branches_of(step);
        let is_closed = closed.contains(&path);
        let label = texts::step_kind_label(texts::step_kind(step));
        let summary = texts::step_summary(step);
        out.push(TreeRow {
            path: path.clone(),
            depth,
            kind: RowKind::Step,
            text: if summary == label {
                format!("{}. {label}", index + 1)
            } else {
                format!("{}. {label} · {summary}", index + 1)
            },
            open: (!branches.is_empty()).then_some(!is_closed),
            open_end: false,
            writes: false,
        });
        if is_closed {
            continue;
        }
        for (name, label, children) in branches {
            let branch_path = format!("{path}.{name}");
            let branch_closed = closed.contains(&branch_path);
            let text = if children.is_empty() {
                format!("{label}: {}", texts::NO_BRANCH_STEPS)
            } else {
                label.to_string()
            };
            out.push(TreeRow {
                path: branch_path.clone(),
                depth: depth + 1,
                kind: RowKind::Branch,
                text,
                open: (!children.is_empty()).then_some(!branch_closed),
                open_end: false,
                writes: false,
            });
            if !branch_closed {
                push_list(children, &branch_path, depth + 2, closed, out);
            }
        }
    }
}

/// Le righe dell'albero, senza i rami chiusi in `closed`.
pub fn tree_rows(steps: &[Step], closed: &BTreeSet<String>) -> Vec<TreeRow> {
    let mut out = Vec::new();
    push_list(steps, "", 0, closed, &mut out);
    out
}

/// La lista al percorso `list` (`""` la principale, `"2.then"` un ramo).
fn list_at<'a>(steps: &'a [Step], list: &str) -> Option<&'a [Step]> {
    if list.is_empty() {
        return Some(steps);
    }
    let (step, branch) = list.rsplit_once('.')?;
    let step = texts::step_at(steps, step)?;
    branches_of(step)
        .into_iter()
        .find(|(name, _, _)| *name == branch)
        .map(|(_, _, children)| children)
}

/// Le righe che portano il segno di un ramo aperto: per ogni lista di
/// `open_ends` il suo ultimo passo, o il ramo stesso se è vuoto. La lista
/// principale vuota non ha righe: la dice la riga in fondo.
fn open_end_rows(steps: &[Step], open_ends: &[String]) -> BTreeSet<String> {
    open_ends
        .iter()
        .filter_map(|list| {
            let items = list_at(steps, list)?;
            match items.len() {
                0 if list.is_empty() => None,
                0 => Some(list.clone()),
                len => Some(join_path(list, len - 1)),
            }
        })
        .collect()
}

/// Le righe dell'albero nella modalità `mode`: per gli instradamenti con i
/// segni dei rami aperti (calcolati sulla lista com'è ora) e dei passi che
/// scrivono.
pub fn flow_tree_rows(steps: &[Step], closed: &BTreeSet<String>, mode: FlowMode) -> Vec<TreeRow> {
    let mut rows = tree_rows(steps, closed);
    if mode == FlowMode::DynamicRoute {
        let marks = open_end_rows(steps, &route_texts::open_ends(steps));
        for row in &mut rows {
            row.open_end = marks.contains(&row.path);
            row.writes = row.kind == RowKind::Step
                && texts::step_at(steps, &row.path).is_some_and(route_texts::writes);
        }
    }
    rows
}

/// Il testo di una riga con i segni della modalità instradamento: `!`
/// davanti a un ramo aperto, «Scrive?» dopo un passo che scrive.
fn marked_text(row: &TreeRow) -> String {
    let mut text = if row.open_end {
        format!("! {}", row.text)
    } else {
        row.text.clone()
    };
    if row.writes {
        text.push_str(&format!(" [{}]", route_texts::WRITES_BADGE));
    }
    text
}

/// Righe rientrate di tutta la sequenza, per la scheda dell'attuatore.
pub fn tree_lines(steps: &[Step]) -> Vec<Line<'static>> {
    tree_rows(steps, &BTreeSet::new())
        .into_iter()
        .map(|row| Line::raw(format!("  {}{}", "  ".repeat(row.depth), row.text)))
        .collect()
}

/// Righe rientrate di tutta la sequenza di un instradamento, coi segni dei
/// rami aperti e dei passi che scrivono.
pub fn route_tree_lines(steps: &[Step]) -> Vec<Line<'static>> {
    flow_tree_rows(steps, &BTreeSet::new(), FlowMode::DynamicRoute)
        .into_iter()
        .map(|row| {
            let text = format!("  {}{}", "  ".repeat(row.depth), marked_text(&row));
            if row.open_end || row.writes {
                Line::styled(text, warn_style())
            } else {
                Line::raw(text)
            }
        })
        .collect()
}

/// Le righe in fondo che dicono dove la sequenza finisce senza
/// destinazione; vuote se non ce n'è.
pub fn open_end_lines(open_ends: &[String]) -> Vec<Line<'static>> {
    if open_ends.is_empty() {
        return Vec::new();
    }
    let mut lines = vec![Line::styled(route_texts::OPEN_ENDS_TITLE, warn_style())];
    lines.extend(open_ends.iter().map(|path| {
        Line::styled(
            format!("  ! {}", route_texts::open_end_label(path)),
            warn_style(),
        )
    }));
    lines
}

/// Percorso del passo a cui si riferisce una riga del 422
/// (`steps.2.then.0.url` → `2.then.0`).
fn issue_step_path(path: &str) -> Option<String> {
    let mut parts = path.split('.').filter(|part| !part.is_empty());
    let mut first = parts.next()?;
    if first == "steps" {
        first = parts.next()?;
    }
    first.parse::<usize>().ok()?;
    let mut found = vec![first.to_string()];
    while let Some(branch) = parts.next() {
        let Some(index) = parts.next() else { break };
        if !matches!(branch, "then" | "else" | "on_error") || index.parse::<usize>().is_err() {
            break;
        }
        found.push(branch.to_string());
        found.push(index.to_string());
    }
    Some(found.join("."))
}

/// Il passo sta nella lista `list` a `index`.
fn insert_step(steps: &mut Vec<Step>, list: &str, index: usize, step: Step) -> bool {
    match texts::list_mut(steps, list) {
        Some(items) if index <= items.len() => {
            items.insert(index, step);
            true
        }
        _ => false,
    }
}

fn list_len(steps: &mut Vec<Step>, list: &str) -> usize {
    texts::list_mut(steps, list).map_or(0, |items| items.len())
}

// ------------------------------------------------------------ moduli ----

fn pairs(list: &[(&str, &str)]) -> Vec<(String, String)> {
    list.iter()
        .map(|(code, label)| ((*code).to_string(), (*label).to_string()))
        .collect()
}

fn kind_options() -> Vec<(String, String)> {
    pairs(&texts::STEP_KINDS)
}

/// Il tipo del passo nuovo; negli instradamenti «Riaggancia» dice che
/// chiude la chiamata senza destinazione.
fn kind_field(mode: FlowMode) -> Field {
    let field = Field::select("kind", "Tipo di passo", kind_options()).with_value("http");
    match mode {
        FlowMode::Actuator => field,
        FlowMode::DynamicRoute => field.option_hints(vec![(
            "hangup".to_string(),
            route_texts::HANGUP_NOTE.to_string(),
        )]),
    }
}

fn trimmed(form: &crate::ui::form::Form, name: &str) -> String {
    form.value(name).trim().to_string()
}

fn optional(form: &crate::ui::form::Form, name: &str) -> Option<String> {
    Some(trimmed(form, name)).filter(|value| !value.is_empty())
}

fn number_field(
    form: &crate::ui::form::Form,
    name: &str,
    label: &str,
) -> Result<Option<u8>, ManageError> {
    texts::parse_number_field(form.value(name), label)
        .map_err(|message| ManageError::at(name, &message))
}

fn required_number(
    form: &crate::ui::form::Form,
    name: &str,
    label: &str,
) -> Result<u8, ManageError> {
    number_field(form, name, label)?
        .ok_or_else(|| ManageError::at(name, &format!("{label}: scrivi un numero")))
}

fn lines_error(name: &str, message: String) -> ManageError {
    ManageError::at(name, &message)
}

/// Le credenziali da scegliere in un passo `http`: «nome (tipo)».
fn secret_field(current: &str, secrets: Option<&[SecretChoice]>, can_use: bool) -> Field {
    let mut options = vec![(String::new(), "Scegli una credenziale".to_string())];
    let Some(secrets) = secrets else {
        if !current.is_empty() {
            options.push((current.to_string(), format!("{current} (impostata)")));
        }
        return Field::select("auth_secret", "Credenziale", options)
            .with_value(current)
            .hint(texts::NO_SECRETS_LIST);
    };
    if !current.is_empty() && !secrets.iter().any(|secret| secret.id == current) {
        options.push((
            current.to_string(),
            format!("{current} {}", texts::SECRET_MISSING_MARK),
        ));
    }
    options.extend(secrets.iter().map(|secret| {
        (
            secret.id.clone(),
            format!("{} ({})", secret.name, secret.kind),
        )
    }));
    let mut field = Field::select("auth_secret", "Credenziale", options).with_value(current);
    if secrets.is_empty() {
        field = field.hint(texts::NO_SECRETS);
    } else if !can_use {
        field = field.hint(texts::NO_SECRETS_LIST);
    }
    field
}

/// Contesto che serve ai moduli dei tipi.
struct FormData<'a> {
    choices: &'a DestinationChoices,
    secrets: Option<&'a [SecretChoice]>,
    can_use_secrets: bool,
    /// Script del tenant (`None` senza `Scripts: Elenco`: si scrive
    /// l'identificatore).
    scripts: Option<&'a [ScriptChoice]>,
}

// ------------------------------------------------------- passo script ----

const SCRIPT_ID_LABEL: &str = "Identificatore dello script";
const SCRIPT_ID_HINT: &str = "Senza il permesso di elencare gli script si scrive l'identificatore.";
const OUTPUTS_HINT: &str = "Separate da spazi o virgole: minuscole, cifre e _, che cominciano con una lettera (al più 16).";
const DESTINATIONS_HINT: &str = "«chiave tipo numero», una per riga, per esempio «amministrazione extension 201» (tipi: extension, queue, ivr, ring_group, sound, hangup, external, voicemail, voicemail_main, conference, actuator, dynamic_route).";

/// Lo script da eseguire: un elenco con `Scripts: Elenco`, altrimenti
/// l'identificatore.
fn script_field(current: &str, scripts: Option<&[ScriptChoice]>) -> Field {
    let Some(scripts) = scripts else {
        return Field::text("script_id", SCRIPT_ID_LABEL)
            .with_value(current)
            .max_chars(MAX_NAME_CHARS)
            .hint(SCRIPT_ID_HINT);
    };
    let mut options = vec![(String::new(), script_texts::CHOOSE_SCRIPT.to_string())];
    if !current.is_empty() && !scripts.iter().any(|script| script.id == current) {
        options.push((
            current.to_string(),
            format!("{current} {}", texts::SECRET_MISSING_MARK),
        ));
    }
    options.extend(
        scripts
            .iter()
            .map(|script| (script.id.clone(), script.name.clone())),
    );
    Field::select("script_id", script_texts::FIELD_STEP_SCRIPT, options)
        .with_value(current)
        .hint(script_texts::FIELD_STEP_SCRIPT_HINT)
}

/// Le destinazioni di un passo `script`, una per riga: «chiave tipo
/// numero».
fn format_destinations(destinations: &[ScriptDestination]) -> String {
    destinations
        .iter()
        .map(|item| {
            let kind = item.destination.kind.as_storage_str();
            if item.destination.number.is_empty() {
                format!("{} {kind}", item.key)
            } else {
                format!("{} {kind} {}", item.key, item.destination.number)
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Le destinazioni dalle righe del modulo; una destinazione rimasta uguale
/// tiene priorità e saluto che aveva.
fn parse_destinations(
    text: &str,
    original: &[ScriptDestination],
) -> Result<Vec<(String, Destination)>, String> {
    let mut out = Vec::new();
    for (index, line) in text.lines().enumerate() {
        let parts: Vec<&str> = line.split_whitespace().collect();
        let (key, kind, number) = match parts.as_slice() {
            [] => continue,
            [key, kind] => (*key, *kind, ""),
            [key, kind, number] => (*key, *kind, *number),
            _ => {
                return Err(format!(
                    "Destinazioni, riga {}: scrivi chiave, tipo e numero",
                    index + 1
                ));
            }
        };
        let kind: DestinationKind = serde_json::from_value(Value::String(kind.to_string()))
            .map_err(|_| {
                format!(
                    "Destinazioni, riga {}: tipo «{kind}» sconosciuto",
                    index + 1
                )
            })?;
        let destination = original
            .iter()
            .find(|item| {
                item.key == key
                    && item.destination.kind == kind
                    && item.destination.number == number
            })
            .map_or_else(
                || Destination::new(kind, number),
                |item| item.destination.clone(),
            );
        out.push((key.to_string(), destination));
    }
    Ok(out)
}

fn script_form(step: &ScriptStep, data: &FormData<'_>) -> Vec<Field> {
    vec![
        script_field(&step.script_id, data.scripts),
        Field::text("timeout_s", script_texts::FIELD_STEP_TIMEOUT)
            .with_value(step.timeout_s.to_string())
            .max_chars(3)
            .hint(script_texts::FIELD_STEP_TIMEOUT_HINT),
        Field::text("outputs", script_texts::FIELD_STEP_OUTPUTS)
            .with_value(step.outputs.join(" "))
            .max_chars(MAX_TEXT_CHARS)
            .hint(OUTPUTS_HINT),
        Field::text("destinations", script_texts::FIELD_STEP_DESTINATIONS)
            .with_value(pack(&format_destinations(&step.destinations)))
            .max_chars(MAX_TEXT_CHARS)
            .hint(format!(
                "{} {DESTINATIONS_HINT} {LINES_HINT}",
                script_texts::FIELD_STEP_DESTINATIONS_HINT
            )),
        toggle_field(
            "handle_errors",
            script_texts::FIELD_STEP_ON_ERROR,
            step.on_error.is_some(),
            script_texts::FIELD_STEP_ON_ERROR_HINT,
        ),
    ]
}

/// L'avviso se `step` spegne il gestore degli errori di un passo `script`
/// che ha passi nel ramo (si perderebbero).
fn dropped_on_error(original: &Step, step: &Step) -> Option<String> {
    match (original, step) {
        (
            Step::Script(ScriptStep {
                on_error: Some(branch),
                ..
            }),
            Step::Script(ScriptStep { on_error: None, .. }),
        ) => script_texts::on_error_drop_warning(branch.len()),
        _ => None,
    }
}

/// Il passo `script` dal modulo, con la regola comune del pannello
/// ([`script_texts::script_step`]): gestore spento, nessun `on_error`.
fn read_script(original: &ScriptStep, form: &Form) -> Result<Step, ManageError> {
    let outputs = form
        .value("outputs")
        .split(|c: char| c.is_whitespace() || c == ',')
        .filter(|name| !name.is_empty())
        .collect::<Vec<_>>()
        .join("\n");
    let destinations =
        parse_destinations(&unpack(form.value("destinations")), &original.destinations)
            .map_err(|message| ManageError::at("destinations", &message))?;
    script_texts::script_step(
        form.value("script_id"),
        form.value("timeout_s"),
        &outputs,
        destinations,
        form.value("handle_errors") == "true",
        original.on_error.clone(),
    )
    .map_err(|message| {
        let field = if message.starts_with("Tempo") {
            "timeout_s"
        } else if message.starts_with("Ogni destinazione") {
            "destinations"
        } else {
            "script_id"
        };
        ManageError::at(field, &message)
    })
}

/// Le letture che aprono l'editor dei passi: il flusso (`detail`) e, con
/// `Scripts: Elenco`, gli script del tenant con lo stato dell'isolamento.
pub fn steps_ops(detail: Op, permissions: &Permissions) -> Vec<Op> {
    let mut ops = vec![detail];
    if permissions.scripts >= AccessLevel::Elenco {
        ops.push(Op::ScriptsList {
            after: String::new(),
        });
    }
    ops
}

/// La risposta degli script di [`steps_ops`], se c'è e si legge.
pub fn scripts_page(fetched: Option<Value>) -> Option<ScriptsPage> {
    fetched.and_then(|value| decode(value).ok())
}

/// La sequenza ha un passo `script`, anche dentro un ramo.
fn has_script(steps: &[Step]) -> bool {
    let mut found = false;
    yggdrasil_wire::flow::walk_steps(steps, &mut |_, step| {
        found |= matches!(step, Step::Script(_));
    });
    found
}

fn http_form(step: &HttpStep, data: &FormData<'_>) -> Vec<Field> {
    let (body_kind, body_text, content_type) = match &step.body {
        None => (String::new(), String::new(), String::new()),
        Some(HttpBody::Json { template }) => ("json".to_string(), template.clone(), String::new()),
        Some(HttpBody::Form { fields }) => (
            "form".to_string(),
            texts::format_fields(fields),
            String::new(),
        ),
        Some(HttpBody::Text {
            content_type,
            template,
        }) => ("text".to_string(), template.clone(), content_type.clone()),
    };
    let (mode, secret, name) = match &step.auth {
        None => (String::new(), String::new(), String::new()),
        Some(auth) => (
            texts::auth_mode_code(auth.mode).to_string(),
            auth.secret_id.clone(),
            auth.header_name
                .clone()
                .or_else(|| auth.param.clone())
                .unwrap_or_default(),
        ),
    };
    let methods = texts::METHODS
        .iter()
        .map(|method| ((*method).to_string(), (*method).to_string()))
        .collect();
    vec![
        Field::select("method", "Metodo", methods).with_value(texts::method_name(step.method)),
        Field::text("url", "URL")
            .with_value(step.url.clone())
            .max_chars(MAX_URL_CHARS)
            .hint(
                "Solo https (o http verso reti ammesse). Percorso e query possono contenere variabili, per esempio {{caller.number}}.",
            ),
        Field::text("headers", "Intestazioni")
            .with_value(pack(&texts::format_headers(&step.headers)))
            .max_chars(MAX_BODY_CHARS)
            .hint(format!("«Nome: valore», una per riga. {LINES_HINT}")),
        Field::select("auth_mode", "Autenticazione", pairs(&texts::AUTH_MODES))
            .with_value(mode)
            .hint("La credenziale viene dal portafoglio e non compare mai qui."),
        secret_field(&secret, data.secrets, data.can_use_secrets),
        Field::text("auth_name", "Nome intestazione o parametro")
            .with_value(name)
            .max_chars(MAX_NAME_CHARS)
            .hint("Solo per «Intestazione a scelta» e «Parametro dell'URL»."),
        Field::select("body_kind", "Corpo", pairs(&texts::BODY_KINDS)).with_value(body_kind),
        Field::text("content_type", "Content-Type del corpo di testo")
            .with_value(content_type)
            .max_chars(MAX_NAME_CHARS),
        Field::text("body", "Contenuto del corpo")
            .with_value(pack(&body_text))
            .max_chars(MAX_BODY_CHARS)
            .hint(format!(
                "Per «Modulo»: «nome=valore», uno per riga. {VARIABLES_HINT} {LINES_HINT}"
            )),
        Field::text("timeout_s", "Tempo massimo (secondi)")
            .with_value(step.timeout_s.map(|value| value.to_string()).unwrap_or_default())
            .max_chars(3)
            .hint("Da 1 a 30; vuoto: 5."),
        toggle_field(
            "any_status",
            "Accetta ogni codice di risposta",
            step.any_status,
            "Spento, un codice d'errore (4xx, 5xx) fa fallire il passo.",
        ),
        Field::text("status_var", "Variabile del codice di risposta")
            .with_value(step.status_var.clone().unwrap_or_default())
            .max_chars(MAX_NAME_CHARS)
            .hint("Facoltativa: nome di una variabile, per esempio codice_http."),
        Field::text("extract", "Valori dalla risposta JSON")
            .with_value(pack(&texts::format_extracts(&step.extract)))
            .max_chars(MAX_TEXT_CHARS)
            .hint(format!(
                "«variabile = /puntatore» (JSON Pointer), uno per riga. {LINES_HINT}"
            )),
    ]
}

fn read_http(original: &HttpStep, form: &crate::ui::form::Form) -> Result<HttpStep, ManageError> {
    let method = texts::parse_method(form.value("method"))
        .ok_or_else(|| ManageError::at("method", "Metodo non valido"))?;
    let auth = match texts::parse_auth_mode(form.value("auth_mode")) {
        None => None,
        Some(mode) => {
            let secret = trimmed(form, "auth_secret");
            if secret.is_empty() {
                return Err(ManageError::at(
                    "auth_secret",
                    "Scegli la credenziale dell'autenticazione",
                ));
            }
            let name = optional(form, "auth_name");
            Some(HttpAuth {
                secret_id: secret,
                mode,
                header_name: name.clone().filter(|_| mode == AuthMode::Header),
                param: name.filter(|_| mode == AuthMode::Query),
            })
        }
    };
    let text = unpack(form.value("body"));
    let body = match form.value("body_kind") {
        "json" => Some(HttpBody::Json { template: text }),
        "text" => Some(HttpBody::Text {
            content_type: trimmed(form, "content_type"),
            template: text,
        }),
        "form" => {
            let fields =
                texts::parse_fields(&text).map_err(|message| lines_error("body", message))?;
            if let Some(name) = texts::form_name_with_equals(&fields) {
                return Err(ManageError::at(
                    "body",
                    &format!("Il campo «{name}» ha un «=» nel nome: toglilo o usa l'API"),
                ));
            }
            Some(HttpBody::Form { fields })
        }
        _ => None,
    };
    Ok(HttpStep {
        method,
        url: trimmed(form, "url"),
        headers: texts::parse_headers(&unpack(form.value("headers")))
            .map_err(|message| lines_error("headers", message))?,
        auth,
        body,
        timeout_s: number_field(form, "timeout_s", "Tempo massimo")?,
        any_status: form.value("any_status") == "true",
        status_var: optional(form, "status_var"),
        extract: texts::parse_extracts(&unpack(form.value("extract")))
            .map_err(|message| lines_error("extract", message))?,
        on_error: original.on_error.clone(),
    })
}

fn if_form(step: &IfStep) -> Vec<Field> {
    vec![
        Field::select(
            "match",
            "Condizioni",
            vec![
                ("all".to_string(), "Tutte devono essere vere".to_string()),
                ("any".to_string(), "Basta una vera".to_string()),
            ],
        )
        .with_value(match step.match_ {
            Match::All => "all",
            Match::Any => "any",
        }),
        Field::text("conditions", "Elenco delle condizioni")
            .with_value(pack(&texts::format_conditions(&step.conditions)))
            .max_chars(MAX_TEXT_CHARS)
            .hint(format!(
                "«variabile operatore valore», una per riga (exists senza valore). Operatori: eq, ne, contains, gt, ge, lt, le, exists, regex. Per esempio: stato eq open. {LINES_HINT}"
            )),
    ]
}

fn read_if(original: &IfStep, form: &crate::ui::form::Form) -> Result<IfStep, ManageError> {
    let conditions = texts::parse_conditions(&unpack(form.value("conditions")))
        .map_err(|message| lines_error("conditions", message))?;
    if conditions.is_empty() {
        return Err(ManageError::at(
            "conditions",
            "Scrivi almeno una condizione",
        ));
    }
    Ok(IfStep {
        match_: if form.value("match") == "any" {
            Match::Any
        } else {
            Match::All
        },
        conditions,
        then: original.then.clone(),
        else_: original.else_.clone(),
    })
}

fn step_fields(step: &Step, data: &FormData<'_>) -> Vec<Field> {
    match step {
        Step::Http(http) => http_form(http, data),
        Step::If(branch) => if_form(branch),
        Step::Set(set) => vec![
            Field::text("var", "Variabile")
                .with_value(set.var.clone())
                .max_chars(32)
                .hint(
                    "Minuscole, cifre e _, che comincia con una lettera (al massimo 32 caratteri).",
                ),
            Field::text("value", "Valore")
                .with_value(set.value.clone())
                .max_chars(MAX_TEXT_CHARS)
                .hint(VARIABLES_HINT),
        ],
        Step::Wait(wait) => vec![
            Field::text("seconds", "Secondi")
                .with_value(wait.seconds.to_string())
                .max_chars(2)
                .hint("Da 1 a 60."),
        ],
        Step::Play(play) => vec![
            sound_field(
                "sound",
                "Audio",
                &play.sound,
                data.choices,
                Some("Scegli un audio"),
            )
            .hint("Un audio della libreria del tenant."),
        ],
        Step::ReadDigits(digits) => vec![
            Field::text("var", "Variabile che riceve le cifre")
                .with_value(digits.var.clone())
                .max_chars(32),
            sound_field(
                "prompt",
                "Audio da riprodurre (facoltativo)",
                digits.prompt.as_deref().unwrap_or_default(),
                data.choices,
                Some("Nessuno"),
            )
            .hint("Si interrompe alla prima cifra."),
            Field::text("max_digits", "Cifre al massimo")
                .with_value(digits.max_digits.to_string())
                .max_chars(2)
                .hint("Da 1 a 32."),
            Field::text("timeout_s", "Tempo massimo per cifra (secondi)")
                .with_value(digits.timeout_s.to_string())
                .max_chars(2)
                .hint("Da 1 a 60."),
            Field::select(
                "terminator",
                "Tasto che termina",
                vec![
                    (String::new(), "Nessuno".to_string()),
                    ("#".to_string(), "Cancelletto (#)".to_string()),
                    ("*".to_string(), "Asterisco (*)".to_string()),
                ],
            )
            .with_value(match digits.terminator {
                None => "",
                Some(Terminator::Hash) => "#",
                Some(Terminator::Star) => "*",
            }),
        ],
        Step::Goto(goto) => slot_fields(
            &GOTO_SLOT,
            &texts::rule_destination_of(&goto.destination),
            data.choices,
        ),
        Step::Hangup => Vec::new(),
        Step::Script(script) => script_form(script, data),
    }
}

fn read_step(original: &Step, form: &crate::ui::form::Form) -> Result<Step, ManageError> {
    Ok(match original {
        Step::Http(http) => Step::Http(read_http(http, form)?),
        Step::If(branch) => Step::If(read_if(branch, form)?),
        Step::Set(_) => Step::Set(SetStep {
            var: trimmed(form, "var"),
            value: form.value("value").to_string(),
        }),
        Step::Wait(_) => Step::Wait(WaitStep {
            seconds: required_number(form, "seconds", "Secondi")?,
        }),
        Step::Play(_) => {
            let sound = trimmed(form, "sound");
            if sound.is_empty() {
                return Err(ManageError::at("sound", "Scegli l'audio da riprodurre"));
            }
            Step::Play(PlayStep { sound })
        }
        Step::ReadDigits(_) => Step::ReadDigits(ReadDigitsStep {
            var: trimmed(form, "var"),
            prompt: optional(form, "prompt"),
            max_digits: required_number(form, "max_digits", "Cifre al massimo")?,
            timeout_s: required_number(form, "timeout_s", "Tempo massimo")?,
            terminator: match form.value("terminator") {
                "#" => Some(Terminator::Hash),
                "*" => Some(Terminator::Star),
                _ => None,
            },
        }),
        Step::Goto(_) => {
            let value = read_slot(form, &GOTO_SLOT)?;
            let destination = texts::destination_of(&value)
                .map_err(|message| ManageError::at(GOTO_SLOT.kind, &message))?;
            Step::Goto(yggdrasil_wire::flow::GotoStep { destination })
        }
        Step::Hangup => Step::Hangup,
        Step::Script(script) => read_script(script, form)?,
    })
}

// ------------------------------------------------------------ schermata ----

/// Una finestra aperta sopra l'albero: il modulo di un tipo o la scelta del
/// tipo di un passo nuovo.
#[derive(Debug, Clone, PartialEq, Eq)]
enum ModalKind {
    Add { list: String, index: usize },
    Edit { path: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Modal {
    overlay: FormOverlay,
    kind: ModalKind,
}

/// Che cosa conferma la finestra di conferma.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Ask {
    Delete(String),
    Discard,
    /// Il passo `script` col gestore degli errori spento: il ramo con passi
    /// si toglie solo dopo la conferma.
    DropOnError(String, Box<Step>),
}

/// La finestra dei passi di un attuatore o di un instradamento.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StepsScreen {
    mode: FlowMode,
    /// Identificatore dell'attuatore o dell'instradamento.
    flow_id: String,
    title: String,
    steps: Vec<Step>,
    /// I passi come sono sul servizio: la differenza è «non salvato».
    saved: Vec<Step>,
    closed: BTreeSet<String>,
    selected: usize,
    choices: DestinationChoices,
    secrets: Option<Vec<SecretChoice>>,
    can_use_secrets: bool,
    /// Script del tenant (`None` senza `Scripts: Elenco`).
    scripts: Option<Vec<ScriptChoice>>,
    /// Stato dell'isolamento, letto con gli script.
    sandbox: Option<SandboxView>,
    issues: Vec<StepIssueRow>,
    error: Option<String>,
    /// Numero del salvataggio in corso (`None`: nessuno).
    saving: Option<u32>,
    nr: u32,
    modal: Option<Modal>,
    ask: Option<(Confirm, Ask)>,
    /// Chi guarda non ha `Scrittura`: si scorre e si aprono i rami, nulla
    /// si cambia.
    read_only: bool,
}

impl StepsScreen {
    /// La finestra dei passi di un attuatore, con i dati dell'editor letti
    /// dal servizio.
    pub fn open(view: ActuatorEditorView) -> Self {
        let read_only = !view.can_write;
        Self::new(
            FlowMode::Actuator,
            view.detail.id,
            format!("{} {}", view.detail.number, view.detail.name),
            view.detail.steps,
            view.choices,
            view.secrets,
            view.can_use_secrets,
        )
        .with_read_only(read_only)
    }

    /// La finestra dei passi di un instradamento dinamico.
    pub fn open_route(view: DynamicRouteEditorView) -> Self {
        let read_only = !view.can_write;
        Self::new(
            FlowMode::DynamicRoute,
            view.detail.id,
            view.detail.name,
            view.detail.steps,
            view.choices,
            view.secrets,
            view.can_use_secrets,
        )
        .with_read_only(read_only)
    }

    fn with_read_only(mut self, read_only: bool) -> Self {
        self.read_only = read_only;
        self
    }

    fn new(
        mode: FlowMode,
        flow_id: String,
        title: String,
        steps: Vec<Step>,
        choices: DestinationChoices,
        secrets: Option<Vec<SecretChoice>>,
        can_use_secrets: bool,
    ) -> Self {
        Self {
            mode,
            flow_id,
            title,
            saved: steps.clone(),
            steps,
            closed: BTreeSet::new(),
            selected: 0,
            choices,
            secrets,
            can_use_secrets,
            scripts: None,
            sandbox: None,
            issues: Vec::new(),
            error: None,
            saving: None,
            nr: 0,
            modal: None,
            ask: None,
            read_only: false,
        }
    }

    /// Gli script del tenant da scegliere nei passi `script` e lo stato
    /// dell'isolamento (`None`: senza `Scripts: Elenco`).
    pub fn with_scripts(mut self, page: Option<ScriptsPage>) -> Self {
        if let Some(page) = page {
            self.scripts = Some(
                page.items
                    .into_iter()
                    .map(|row| ScriptChoice {
                        id: row.id,
                        name: row.name,
                    })
                    .collect(),
            );
            self.sandbox = Some(page.sandbox);
        }
        self
    }

    /// Il modulo aperto sopra l'albero (un passo o la scelta del tipo).
    pub fn modal_form(&mut self) -> Option<&mut Form> {
        self.modal.as_mut().map(|modal| &mut modal.overlay.form)
    }

    /// Di chi sono i passi.
    pub fn mode(&self) -> FlowMode {
        self.mode
    }

    /// Le righe dell'albero ora (con i segni della modalità); un passo
    /// `script` dice il nome dello script, se è fra quelli elencati.
    pub fn rows(&self) -> Vec<TreeRow> {
        let mut rows = flow_tree_rows(&self.steps, &self.closed, self.mode);
        let Some(scripts) = &self.scripts else {
            return rows;
        };
        for row in &mut rows {
            if row.kind != RowKind::Step {
                continue;
            }
            if let Some(Step::Script(step)) = texts::step_at(&self.steps, &row.path)
                && let Some(script) = scripts.iter().find(|script| script.id == step.script_id)
            {
                row.text = row.text.replace(
                    &format!("Script {}", step.script_id),
                    &format!("Script {}", script.name),
                );
            }
        }
        rows
    }

    /// Gli script non possono girare sul server e la sequenza ne usa uno:
    /// il riquadro dell'isolamento sta in cima.
    fn sandbox_warning(&self) -> bool {
        self.sandbox
            .as_ref()
            .is_some_and(|sandbox| !sandbox.available)
            && has_script(&self.steps)
    }

    /// Le liste che finiscono senza destinazione, ricalcolate sulla lista
    /// com'è ora (vuoto per un attuatore).
    pub fn open_ends(&self) -> Vec<String> {
        match self.mode {
            FlowMode::Actuator => Vec::new(),
            FlowMode::DynamicRoute => route_texts::open_ends(&self.steps),
        }
    }

    /// I passi com'è la lista adesso.
    pub fn steps(&self) -> &[Step] {
        &self.steps
    }

    /// La riga scelta.
    pub fn selected_row(&self) -> Option<TreeRow> {
        self.rows().into_iter().nth(self.selected)
    }

    /// Ci sono modifiche non salvate.
    pub fn is_dirty(&self) -> bool {
        self.steps != self.saved
    }

    fn select_path(&mut self, path: &str) {
        if let Some(index) = self.rows().iter().position(|row| row.path == path) {
            self.selected = index;
        }
    }

    fn clamp(&mut self) {
        let len = self.rows().len();
        self.selected = self.selected.min(len.saturating_sub(1));
    }

    fn data(&self) -> FormData<'_> {
        FormData {
            choices: &self.choices,
            secrets: self.secrets.as_deref(),
            can_use_secrets: self.can_use_secrets,
            scripts: self.scripts.as_deref(),
        }
    }

    // ---- modifiche della lista ----

    /// Rinumera i rami chiusi dopo l'inserimento (`delta` 1) o la
    /// cancellazione (`delta` -1) del passo `index` della lista `list`.
    fn shift_closed(&mut self, list: &str, index: usize, delta: isize) {
        let prefix = if list.is_empty() {
            String::new()
        } else {
            format!("{list}.")
        };
        let mut next = BTreeSet::new();
        for path in std::mem::take(&mut self.closed) {
            let Some(rest) = path.strip_prefix(&prefix) else {
                next.insert(path);
                continue;
            };
            let (head, tail) = match rest.split_once('.') {
                Some((head, tail)) => (head, Some(tail)),
                None => (rest, None),
            };
            let Ok(position) = head.parse::<usize>() else {
                next.insert(path);
                continue;
            };
            if position < index {
                next.insert(path);
                continue;
            }
            if delta < 0 && position == index {
                continue;
            }
            let moved = position.saturating_add_signed(delta);
            let mut text = format!("{prefix}{moved}");
            if let Some(tail) = tail {
                text.push('.');
                text.push_str(tail);
            }
            next.insert(text);
        }
        self.closed = next;
    }

    /// Scambia i rami chiusi di due passi vicini (`a` e `b` sono percorsi).
    fn swap_closed(&mut self, a: &str, b: &str) {
        let rename = |path: &str| -> String {
            for (from, to) in [(a, b), (b, a)] {
                if path == from {
                    return to.to_string();
                }
                if let Some(tail) = path.strip_prefix(&format!("{from}.")) {
                    return format!("{to}.{tail}");
                }
            }
            path.to_string()
        };
        self.closed = self.closed.iter().map(|path| rename(path)).collect();
    }

    fn add(&mut self, list: &str, index: usize, kind: &str) -> Option<String> {
        let step = texts::new_step(kind)?;
        if !insert_step(&mut self.steps, list, index, step) {
            return None;
        }
        self.shift_closed(list, index, 1);
        let path = join_path(list, index);
        // Il ramo che riceve il passo si apre.
        self.closed.remove(list);
        self.select_path(&path);
        Some(path)
    }

    fn remove(&mut self, path: &str) {
        let Some((list, index)) = texts::split_path(path) else {
            return;
        };
        if texts::remove_step(&mut self.steps, path) {
            self.shift_closed(&list, index, -1);
            self.clamp();
        }
    }

    fn move_selected(&mut self, path: &str, up: bool) {
        if !texts::move_step(&mut self.steps, path, up) {
            return;
        }
        let Some((list, index)) = texts::split_path(path) else {
            return;
        };
        let other = if up {
            index.saturating_sub(1)
        } else {
            index + 1
        };
        let target = join_path(&list, other);
        self.swap_closed(path, &target);
        self.select_path(&target);
    }

    // ---- moduli ----

    fn add_modal(&self, list: String, index: usize) -> Modal {
        let fields = vec![kind_field(self.mode)];
        let overlay = form_overlay(
            vec![NEW_STEP_INTRO.to_string()],
            crate::ui::form::Form::new(NEW_STEP_TITLE, fields),
            Submit::ActuatorStep,
        );
        Modal {
            overlay,
            kind: ModalKind::Add { list, index },
        }
    }

    fn edit_modal(&self, path: &str) -> Result<Modal, ManageError> {
        let step = texts::step_at(&self.steps, path)
            .ok_or_else(|| ManageError::general("Il passo non c'è più"))?;
        let kind = texts::step_kind(step);
        let fields = step_fields(step, &self.data());
        if fields.is_empty() {
            return Err(ManageError::general(HANGUP_NO_FIELDS));
        }
        let title = format!("{} · {}", texts::EDIT_STEP, texts::step_kind_label(kind));
        let mut overlay = form_overlay(
            Vec::new(),
            crate::ui::form::Form::new(&title, fields),
            Submit::ActuatorStep,
        );
        if let Step::Goto(goto) = step {
            overlay.editor = Some(Box::new(Editor::new(
                self.choices.clone(),
                vec![(GOTO_SLOT, texts::rule_destination_of(&goto.destination))],
            )));
        }
        Ok(Modal {
            overlay,
            kind: ModalKind::Edit {
                path: path.to_string(),
            },
        })
    }

    /// Avviso (errore) di un tasto che non si può eseguire.
    fn refuse(message: &str) -> Effects {
        Effects::notice(Notice::error(message))
    }

    // ---- tasti ----

    /// Un tasto; `None` chiude la finestra.
    pub fn handle_key(&mut self, key: KeyEvent) -> Option<Effects> {
        if self.saving.is_some() {
            return Some(Effects::default());
        }
        if self.ask.is_some() {
            return self.ask_key(key);
        }
        if self.modal.is_some() {
            return Some(self.modal_key(key));
        }
        self.tree_key(key)
    }

    fn ask_key(&mut self, key: KeyEvent) -> Option<Effects> {
        let Some((confirm, ask)) = self.ask.clone() else {
            return Some(Effects::default());
        };
        match confirm.handle_key(key) {
            ConfirmEvent::None => {}
            ConfirmEvent::Cancel => self.ask = None,
            ConfirmEvent::Yes(_) => {
                self.ask = None;
                match ask {
                    Ask::Discard => return None,
                    Ask::Delete(path) => self.remove(&path),
                    Ask::DropOnError(path, step) => {
                        texts::replace_step(&mut self.steps, &path, *step);
                        self.modal = None;
                    }
                }
            }
        }
        Some(Effects::default())
    }

    fn modal_key(&mut self, key: KeyEvent) -> Effects {
        let Some(modal) = self.modal.as_mut() else {
            return Effects::default();
        };
        match modal.overlay.form.handle_key(key) {
            FormEvent::None => {
                if let Some(editor) = &modal.overlay.editor {
                    editor.sync(&mut modal.overlay.form);
                }
                Effects::default()
            }
            FormEvent::Cancel => {
                self.modal = None;
                Effects::default()
            }
            FormEvent::Submit => self.submit_modal(),
        }
    }

    fn submit_modal(&mut self) -> Effects {
        let Some(modal) = self.modal.clone() else {
            return Effects::default();
        };
        match modal.kind {
            ModalKind::Add { list, index } => {
                let kind = modal.overlay.form.value("kind").to_string();
                self.modal = None;
                let Some(path) = self.add(&list, index, &kind) else {
                    return Self::refuse("Il passo non si può aggiungere qui");
                };
                // Un passo nuovo si completa subito (il riaggancio non ha campi).
                if let Ok(modal) = self.edit_modal(&path) {
                    self.modal = Some(modal);
                }
                Effects::default()
            }
            ModalKind::Edit { path } => {
                let Some(original) = texts::step_at(&self.steps, &path).cloned() else {
                    self.modal = None;
                    return Self::refuse("Il passo non c'è più");
                };
                match read_step(&original, &modal.overlay.form) {
                    Ok(step) => {
                        if let Some(warning) = dropped_on_error(&original, &step) {
                            self.ask = Some((
                                Confirm::new(
                                    script_texts::ON_ERROR_DROP_CONFIRM,
                                    vec![warning],
                                    "spegni",
                                    Then::Quit,
                                ),
                                Ask::DropOnError(path, Box::new(step)),
                            ));
                            return Effects::default();
                        }
                        texts::replace_step(&mut self.steps, &path, step);
                        self.modal = None;
                        Effects::default()
                    }
                    Err(error) => {
                        if let Some(open) = self.modal.as_mut() {
                            open.overlay.form.apply_error(&error);
                        }
                        Effects::default()
                    }
                }
            }
        }
    }

    fn tree_key(&mut self, key: KeyEvent) -> Option<Effects> {
        let rows = self.rows();
        let row = rows.get(self.selected).cloned();
        match key.code {
            KeyCode::Esc | KeyCode::Char('q') => {
                if self.is_dirty() {
                    self.ask = Some((
                        Confirm::new(
                            DISCARD_TITLE,
                            vec![DISCARD_LINE.to_string()],
                            "chiudi",
                            Then::Quit,
                        ),
                        Ask::Discard,
                    ));
                    return Some(Effects::default());
                }
                return None;
            }
            KeyCode::Up => self.selected = self.selected.saturating_sub(1),
            KeyCode::Down => {
                if self.selected + 1 < rows.len() {
                    self.selected += 1;
                }
            }
            KeyCode::Left | KeyCode::Right => {
                if let Some(row) = &row
                    && row.open == Some(key.code == KeyCode::Left)
                {
                    self.toggle(&row.path);
                }
            }
            // Sola lettura: oltre a scorrere e aprire i rami, nessun tasto.
            KeyCode::Enter if self.read_only => {
                if let Some(row) = &row
                    && row.open.is_some()
                {
                    self.toggle(&row.path);
                }
            }
            _ if self.read_only => {}
            KeyCode::Enter => {
                let Some(row) = row else {
                    return Some(Effects::default());
                };
                return Some(match (row.kind, row.open) {
                    (_, Some(_)) => {
                        self.toggle(&row.path);
                        Effects::default()
                    }
                    (RowKind::Branch, None) => Effects::default(),
                    (RowKind::Step, None) => self.edit_selected(&row),
                });
            }
            KeyCode::Char('e') => {
                let Some(row) = row else {
                    return Some(Effects::default());
                };
                return Some(self.edit_selected(&row));
            }
            KeyCode::Char('a') => return Some(self.open_add(row.as_ref(), false)),
            KeyCode::Char('A') => return Some(self.open_add(row.as_ref(), true)),
            KeyCode::Char('d') => {
                return Some(match row {
                    Some(row) if row.kind == RowKind::Step => {
                        self.ask = Some((
                            Confirm::new(
                                format!("{}?", texts::REMOVE_STEP),
                                vec![
                                    row.text.clone(),
                                    "I passi dei suoi rami spariscono con lui.".to_string(),
                                ],
                                "elimina",
                                Then::Quit,
                            ),
                            Ask::Delete(row.path),
                        ));
                        Effects::default()
                    }
                    Some(_) => Self::refuse(BRANCH_NOT_DELETABLE),
                    None => Effects::default(),
                });
            }
            KeyCode::Char(c @ ('K' | 'J')) => {
                if let Some(row) = row
                    && row.kind == RowKind::Step
                {
                    self.move_selected(&row.path, c == 'K');
                }
            }
            KeyCode::Char('s') => return Some(self.save()),
            _ => {}
        }
        Some(Effects::default())
    }

    fn toggle(&mut self, path: &str) {
        if !self.closed.remove(path) {
            self.closed.insert(path.to_string());
        }
        self.clamp();
    }

    fn edit_selected(&mut self, row: &TreeRow) -> Effects {
        if row.kind == RowKind::Branch {
            return Self::refuse(BRANCH_NOT_EDITABLE);
        }
        match self.edit_modal(&row.path) {
            Ok(modal) => {
                self.modal = Some(modal);
                Effects::default()
            }
            Err(error) => Self::refuse(&error.message),
        }
    }

    /// `a` (`inside`: falso) aggiunge dopo la riga scelta; `A` dentro un
    /// ramo: quello scelto o il primo del passo scelto.
    fn open_add(&mut self, row: Option<&TreeRow>, inside: bool) -> Effects {
        let (list, index) = match row {
            None => (String::new(), self.steps.len()),
            Some(row) => match (row.kind, inside) {
                (RowKind::Step, false) => match texts::split_path(&row.path) {
                    Some((list, index)) => (list, index + 1),
                    None => return Effects::default(),
                },
                (RowKind::Branch, _) => {
                    let len = list_len(&mut self.steps, &row.path);
                    (row.path.clone(), len)
                }
                (RowKind::Step, true) => {
                    let Some(step) = texts::step_at(&self.steps, &row.path) else {
                        return Effects::default();
                    };
                    let Some((name, _, _)) = branches_of(step).into_iter().next() else {
                        return Self::refuse(NO_BRANCHES);
                    };
                    let branch = format!("{}.{name}", row.path);
                    let len = list_len(&mut self.steps, &branch);
                    (branch, len)
                }
            },
        };
        self.modal = Some(self.add_modal(list, index));
        Effects::default()
    }

    fn save(&mut self) -> Effects {
        self.nr = self.nr.wrapping_add(1);
        self.saving = Some(self.nr);
        self.error = None;
        let op = match self.mode {
            FlowMode::Actuator => Op::ActuatorUpdate {
                id: self.flow_id.clone(),
                patch: ActuatorPatchInput {
                    steps: Some(self.steps.clone()),
                    ..ActuatorPatchInput::default()
                },
            },
            FlowMode::DynamicRoute => Op::DynamicRouteUpdate {
                id: self.flow_id.clone(),
                patch: DynamicRoutePatchInput {
                    steps: Some(self.steps.clone()),
                    ..DynamicRoutePatchInput::default()
                },
            },
        };
        Effects::actions(vec![Action::Call {
            purpose: Purpose::Actuator(ActuatorCall::StepsSaved(self.nr)),
            op,
        }])
    }

    /// La risposta del salvataggio: righe vuote, salvato; altrimenti le
    /// righe del 422 restano sopra l'albero.
    pub fn on_saved(&mut self, nr: u32, result: Result<Value, ManageError>) -> Effects {
        if self.saving != Some(nr) {
            return Effects::default();
        }
        self.saving = None;
        match result.and_then(decode::<Vec<StepIssueRow>>) {
            Ok(rows) if rows.is_empty() => {
                self.saved = self.steps.clone();
                self.issues.clear();
                self.error = None;
                Effects::notice(Notice::ok(texts::STEPS_SAVED_DONE))
            }
            Ok(rows) => {
                self.issues = rows;
                self.error = Some(texts::INVALID_STEPS.to_string());
                Effects::notice(Notice::error(texts::INVALID_STEPS))
            }
            Err(error) => {
                self.error = Some(error.message.clone());
                Effects::notice(Notice::error(error.message))
            }
        }
    }

    // ---- disegno ----

    fn keys(&self) -> Vec<KeyHint> {
        if self.ask.is_some() {
            return vec![("Invio", "conferma"), ("Esc", "annulla")];
        }
        if self.modal.is_some() {
            return vec![("Invio", "applica"), ("Esc", "annulla")];
        }
        if self.read_only {
            return vec![
                ("Esc", "chiudi"),
                ("↑↓", "scegli"),
                ("Invio", "apri/chiudi"),
            ];
        }
        vec![
            ("Esc", "chiudi"),
            ("↑↓", "scegli"),
            ("Invio", "apri/chiudi"),
            ("a", "aggiungi dopo"),
            ("A", "aggiungi nel ramo"),
            ("e", "modifica"),
            ("d", "elimina"),
            ("K/J", "sposta"),
            ("s", "salva"),
        ]
    }

    pub fn render(&self, frame: &mut Frame) {
        let screen = frame.area();
        let width = screen.width.min(110);
        let area = Rect {
            x: screen.x + (screen.width - width) / 2,
            y: screen.y + 1,
            width,
            height: screen.height.saturating_sub(4).min(34),
        };
        let title = format!("{} · {}", texts::STEPS_TITLE, self.title);
        let inner = popup(frame, area, &title);
        let [notice, sandbox, body, ends, keys] = Layout::vertical([
            Constraint::Length(self.notice_height(inner.width)),
            Constraint::Length(self.sandbox_height(inner.width)),
            Constraint::Fill(1),
            Constraint::Length(self.open_end_height()),
            Constraint::Length(2),
        ])
        .areas(inner);
        if self.mode == FlowMode::DynamicRoute {
            // Il riquadro dell'avviso (spec §17.1): sempre in vista.
            let block = Block::default()
                .borders(Borders::ALL)
                .border_style(warn_style())
                .title(route_texts::NOTICE_TITLE);
            frame.render_widget(wrapped(route_texts::NOTICE_TEXT).block(block), notice);
            frame.render_widget(wrapped(open_end_lines(&self.open_ends())), ends);
        }
        if self.sandbox_warning() {
            // Il riquadro dell'isolamento (spec degli script §10.6).
            let block = Block::default()
                .borders(Borders::ALL)
                .border_style(error_style())
                .title(script_texts::SANDBOX_TITLE);
            frame.render_widget(wrapped(self.sandbox_text()).block(block), sandbox);
        }
        let mut lines: Vec<Line<'static>> = Vec::new();
        if let Some(error) = &self.error {
            lines.push(Line::styled(error.clone(), error_style()));
        }
        if self.saving.is_some() {
            lines.push(Line::styled(SAVING, muted_style()));
        }
        if !self.issues.is_empty() {
            lines.push(Line::styled(texts::ROWS_DESCRIPTION, muted_style()));
            for issue in &self.issues {
                lines.push(Line::styled(
                    format!("• {}", issue_label(&issue.path, &issue.message)),
                    error_style(),
                ));
            }
        }
        if self.is_dirty() {
            lines.push(Line::styled(
                "Modifiche non salvate: s salva.",
                muted_style(),
            ));
        }
        if self.read_only {
            lines.push(Line::styled(texts::STEPS_READ_ONLY, muted_style()));
        }
        if lines.is_empty() {
            lines.push(Line::styled(texts::STEPS_DESCRIPTION, muted_style()));
        }
        lines.push(Line::raw(""));
        let rows = self.rows();
        let bad: BTreeSet<String> = self
            .issues
            .iter()
            .filter_map(|issue| issue_step_path(&issue.path))
            .collect();
        let head = lines.len();
        if rows.is_empty() {
            let empty = match self.mode {
                FlowMode::Actuator => texts::NO_STEPS,
                FlowMode::DynamicRoute => route_texts::NO_STEPS,
            };
            lines.push(Line::styled(empty, muted_style()));
        }
        let wide = usize::from(body.width).saturating_sub(4);
        for (index, row) in rows.iter().enumerate() {
            let mark = match row.open {
                Some(true) => "▾ ",
                Some(false) => "▸ ",
                None => "  ",
            };
            let text = clip(
                &format!("{}{mark}{}", "  ".repeat(row.depth), marked_text(row)),
                wide,
            );
            let selected = index == self.selected;
            let mut line = Line::raw(format!("{}{text}", if selected { "› " } else { "  " }));
            if bad.contains(&row.path) {
                line = line.style(error_style());
            } else if row.open_end || row.writes {
                line = line.style(warn_style());
            } else if row.kind == RowKind::Branch {
                line = line.style(muted_style());
            }
            if selected {
                line = line.style(Style::new().add_modifier(Modifier::REVERSED));
            }
            lines.push(line);
        }
        let height = usize::from(body.height).max(1);
        let chosen = head + self.selected;
        let skip = (chosen + 1).saturating_sub(height).min(chosen);
        // Le righe di avviso restano in cima finché c'è posto.
        let skip = if rows.is_empty() { 0 } else { skip };
        let lines: Vec<Line<'static>> = lines.into_iter().skip(skip).collect();
        frame.render_widget(wrapped(lines), body);
        frame.render_widget(wrapped(Line::from(hint_spans(&self.keys()))), keys);
        if let Some((confirm, _)) = &self.ask {
            confirm.render(frame);
        } else if let Some(modal) = &self.modal {
            render_form_overlay(frame, &modal.overlay);
        }
    }
}

impl StepsScreen {
    /// Righe del riquadro dell'avviso (bordi compresi) a larghezza `width`;
    /// zero per un attuatore.
    fn notice_height(&self, width: u16) -> u16 {
        if self.mode != FlowMode::DynamicRoute {
            return 0;
        }
        // Le righe a capo per parole come le disegna il `Paragraph`
        // (`wrapped`), dentro i due bordi.
        let inside = usize::from(width.saturating_sub(2));
        let lines = crate::ui::form::wrapped_rows(route_texts::NOTICE_TEXT, inside);
        u16::try_from(lines + 2).unwrap_or(u16::MAX)
    }

    /// Il testo del riquadro dell'isolamento, col motivo dell'ultima sonda.
    fn sandbox_text(&self) -> String {
        let reason = self
            .sandbox
            .as_ref()
            .and_then(|sandbox| sandbox.reason.as_deref())
            .map(|reason| format!(" {}", script_texts::sandbox_reason(reason)))
            .unwrap_or_default();
        format!("{}{reason}", script_texts::SANDBOX_TEXT)
    }

    /// Righe del riquadro dell'isolamento (bordi compresi) a larghezza
    /// `width`, contate a capo per parole come le disegna il `Paragraph`;
    /// zero se non serve.
    fn sandbox_height(&self, width: u16) -> u16 {
        if !self.sandbox_warning() {
            return 0;
        }
        let inside = usize::from(width.saturating_sub(2));
        let lines = crate::ui::form::wrapped_rows(&self.sandbox_text(), inside);
        u16::try_from(lines + 2).unwrap_or(u16::MAX)
    }

    /// Righe in fondo per i rami aperti (titolo e una per ramo).
    fn open_end_height(&self) -> u16 {
        match self.open_ends().len() {
            0 => 0,
            count => u16::try_from(count + 1).unwrap_or(u16::MAX),
        }
    }
}

impl From<StepsScreen> for Overlay {
    fn from(screen: StepsScreen) -> Self {
        Overlay::ActuatorSteps(Box::new(screen))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Il riquadro dell'avviso è alto quanto le righe a capo del testo più
    /// i due bordi, a ogni larghezza: nessuna riga tagliata né vuota.
    #[test]
    fn notice_height_follows_the_wrapped_lines() {
        let screen = StepsScreen::new(
            FlowMode::DynamicRoute,
            "r1".to_string(),
            "moroso".to_string(),
            Vec::new(),
            DestinationChoices::default(),
            None,
            false,
        );
        for width in [40_u16, 60, 78, 80, 100, 108, 120] {
            let rows =
                crate::ui::form::wrapped_rows(route_texts::NOTICE_TEXT, usize::from(width - 2));
            assert_eq!(
                usize::from(screen.notice_height(width)),
                rows + 2,
                "{width}"
            );
        }
        let actuator = StepsScreen::new(
            FlowMode::Actuator,
            "a1".to_string(),
            "600".to_string(),
            Vec::new(),
            DestinationChoices::default(),
            None,
            false,
        );
        assert_eq!(actuator.notice_height(100), 0);
    }
    use yggdrasil_wire::flow::{HttpMethod, HttpStep};

    /// Il riquadro dell'isolamento c'è solo con un passo `script` e gli
    /// script che non possono girare; è alto quanto le righe a capo del
    /// testo (motivo compreso) più i due bordi, a ogni larghezza.
    #[test]
    fn sandbox_height_follows_the_wrapped_lines() {
        let script = Step::Script(ScriptStep {
            script_id: "s1".to_string(),
            timeout_s: 5,
            outputs: Vec::new(),
            destinations: Vec::new(),
            on_error: None,
        });
        let page = |available: bool| ScriptsPage {
            items: Vec::new(),
            next_after: None,
            can_write: false,
            sandbox: SandboxView {
                available,
                landlock_abi: None,
                reason: Some("Landlock non attivo nel kernel".to_string()),
                checked_at: None,
                limits: Default::default(),
            },
        };
        let screen = |steps: Vec<Step>, available: bool| {
            StepsScreen::new(
                FlowMode::Actuator,
                "a1".to_string(),
                "600".to_string(),
                steps,
                DestinationChoices::default(),
                None,
                false,
            )
            .with_scripts(Some(page(available)))
        };
        let warned = screen(
            vec![Step::If(IfStep {
                match_: Match::All,
                conditions: Vec::new(),
                then: vec![script.clone()],
                else_: Vec::new(),
            })],
            false,
        );
        for width in [40_u16, 60, 78, 80, 100, 108, 120] {
            let rows =
                crate::ui::form::wrapped_rows(&warned.sandbox_text(), usize::from(width - 2));
            assert_eq!(
                usize::from(warned.sandbox_height(width)),
                rows + 2,
                "{width}"
            );
        }
        assert!(
            warned
                .sandbox_text()
                .contains("Landlock non attivo nel kernel")
        );
        assert_eq!(screen(vec![script], true).sandbox_height(100), 0);
        assert_eq!(screen(vec![Step::Hangup], false).sandbox_height(100), 0);
    }

    /// Corpo e intestazioni accettano quanto il server (16 KiB): un corpo
    /// lungo scritto dalla v1 si apre intero e si allunga ancora.
    #[test]
    fn body_and_headers_take_the_server_limit() {
        let long = "x".repeat(10_000);
        let step = HttpStep {
            method: HttpMethod::Post,
            url: "https://h.example/".to_string(),
            headers: Vec::new(),
            auth: None,
            body: Some(HttpBody::Json {
                template: long.clone(),
            }),
            timeout_s: None,
            any_status: false,
            status_var: None,
            extract: Vec::new(),
            on_error: Vec::new(),
        };
        let choices = DestinationChoices::default();
        let data = FormData {
            choices: &choices,
            secrets: None,
            can_use_secrets: false,
            scripts: None,
        };
        let fields = http_form(&step, &data);
        for name in ["body", "headers"] {
            let field = fields.iter().find(|field| field.name == name).unwrap();
            assert_eq!(field.max_chars, Some(16 * 1024), "{name}");
        }
        let body = fields.iter().find(|field| field.name == "body").unwrap();
        assert_eq!(body.value.chars().count(), 10_000);
    }
}
