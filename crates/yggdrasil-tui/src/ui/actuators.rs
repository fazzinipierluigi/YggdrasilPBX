//! Attuatori nella TUI (Fase 5, pezzo 2, spec §19): la schermata
//! «Attuatori», come la pagina `/{t}/admin/actuators` del pannello. Elenco,
//! scheda (impostazioni, `problems`, passi ad albero rientrato), creazione
//! con il solo riaggancio, modifica delle impostazioni, eliminazione con
//! conferma e due finestre: l'editor dei passi (tasto `s`, vedi
//! [`crate::ui::actuator_steps`]) e il registro delle esecuzioni (tasto
//! `r`) con il dettaglio di ognuna. Il registro serve anche gli
//! instradamenti dinamici (pezzo 3, spec §18), con la colonna «Ripiego».
//!
//! Le regole (§8-§13) le applica il servizio. Nessuna operazione esegue un
//! passo (Ruling 27 della spec) e il valore di un segreto non c'è mai: un
//! passo porta solo l'identificatore della credenziale. Numeri, corpi e
//! valori delle variabili del registro arrivano già mascherati a chi non ha
//! `PersonalData: Lettura`.

use crossterm::event::{KeyCode, KeyEvent};
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::text::Line;
use serde_json::Value;

use yggdrasil_ui::actuators as texts;
use yggdrasil_ui::dynamic_routes as route_texts;
use yggdrasil_ui::pages::dashboard::format_restart;
use yggdrasil_ui::pages::manage::matches_search;
use yggdrasil_ui::routing::destination_text;
use yggdrasil_ui::server::{
    AccessLevel, ActuatorEditorView, ActuatorLimits, ActuatorRow, ActuatorsPage, ManageError,
    Permissions, RunDetailView, RunRow, RunsPage,
};
use yggdrasil_wire::actuators::ActuatorPatchInput;

use crate::protocol::Op;
use crate::ui::actuator_steps::{StepsScreen, tree_lines};
use crate::ui::app::{Action, Ctx, Effects, FormOverlay, Notice, Overlay, Purpose, Submit, decode};
use crate::ui::confirm::{Confirm, Then};
use crate::ui::destination::{sound_field, toggle_field};
use crate::ui::flow_steps::{FlowMode, scripts_page, steps_ops};
use crate::ui::form::{Field, Form};
use crate::ui::layout::{KeyHint, error_style, hint_spans, muted_style, popup, wrapped};
use crate::ui::manage::{DetailKey, Kind, Opened, clip, fit, form_overlay, heading, item};
use crate::ui::shell::Section;

/// Attuatori del tenant.
#[derive(Debug, Clone)]
pub struct Actuators;

const MAX_NAME_CHARS: usize = 64;
const MAX_DESCRIPTION_CHARS: usize = 500;
const MAX_NUMBER_CHARS: usize = 32;
const RUNS_TITLE: &str = "Esecuzioni";
const STEPS_LABEL: &str = "Passi";

/// Risposta attesa dalle finestre di un flusso, attuatore o instradamento
/// dinamico (con [`Purpose::Actuator`]). Il numero lega la risposta alla finestra che l'ha
/// chiesta: una risposta per una finestra già chiusa si scarta.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActuatorCall {
    /// Salvataggio dei passi.
    StepsSaved(u32),
    /// Pagina del registro; `true`: si aggiunge a quelle già lette.
    Runs(u32, bool),
    /// Un'esecuzione con i passi.
    Run(u32),
}

/// Che cosa invia il modulo.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ActuatorSave {
    Create,
    /// Impostazioni dell'attuatore (l'id).
    Update(String),
}

// ------------------------------------------------------------- moduli ----

fn new_form() -> Form {
    Form::new(
        texts::NEW_ACTUATOR,
        vec![
            Field::text("number", texts::FIELD_NUMBER)
                .max_chars(MAX_NUMBER_CHARS)
                .hint(texts::FIELD_NUMBER_HINT),
            Field::text("name", texts::FIELD_NAME)
                .max_chars(MAX_NAME_CHARS)
                .hint(texts::FIELD_NAME_HINT),
            Field::text("description", texts::FIELD_DESCRIPTION).max_chars(MAX_DESCRIPTION_CHARS),
        ],
    )
}

/// Le classi per le uscite esterne, con «Nessuna» per svuotare.
fn class_field(current: &str, classes: &[String]) -> Field {
    let mut options = vec![(String::new(), texts::CHOICE_NONE.to_string())];
    options.extend(classes.iter().map(|class| (class.clone(), class.clone())));
    if !current.is_empty() && !classes.iter().any(|class| class == current) {
        options.push((current.to_string(), format!("{current} (non esiste)")));
    }
    Field::select("external_class", texts::FIELD_CLASS, options)
        .with_value(current)
        .hint(texts::FIELD_CLASS_HINT)
}

/// Gli interni ammessi: scelti dall'elenco, o scritti senza `Extensions:
/// Elenco`.
fn extensions_field(view: &ActuatorEditorView) -> Field {
    let current = &view.detail.allowed_extensions;
    match &view.choices.extensions {
        Some(list) => {
            let mut options: Vec<(String, String)> = list
                .iter()
                .map(|option| (option.number.clone(), option.label()))
                .collect();
            for number in current {
                if !options.iter().any(|(key, _)| key == number) {
                    options.push((number.clone(), format!("{number} (non esiste)")));
                }
            }
            Field::multi("allowed_extensions", texts::FIELD_EXTENSIONS, options)
                .with_chosen(current.clone())
                .hint(texts::FIELD_EXTENSIONS_HINT)
        }
        None => Field::text("allowed_extensions", texts::FIELD_EXTENSIONS)
            .with_value(current.join(", "))
            .max_chars(512)
            .hint(texts::FIELD_EXTENSIONS_HINT),
    }
}

fn edit_form(view: &ActuatorEditorView) -> Form {
    let detail = &view.detail;
    Form::new(
        &format!("Modifica {} {}", detail.number, detail.name),
        vec![
            Field::text("name", texts::FIELD_NAME)
                .with_value(detail.name.clone())
                .max_chars(MAX_NAME_CHARS)
                .hint(texts::FIELD_NAME_HINT),
            Field::text("description", texts::FIELD_DESCRIPTION)
                .with_value(detail.description.clone())
                .max_chars(MAX_DESCRIPTION_CHARS),
            toggle_field(
                "enabled",
                texts::FIELD_ENABLED,
                detail.enabled,
                texts::FIELD_ENABLED_HINT,
            ),
            extensions_field(view),
            class_field(
                detail.external_class.as_deref().unwrap_or_default(),
                &view.choices.classes,
            ),
            sound_field(
                "error_sound",
                texts::FIELD_ERROR_SOUND,
                detail.error_sound.as_deref().unwrap_or_default(),
                &view.choices,
                Some(texts::CHOICE_NONE),
            )
            .hint(texts::FIELD_ERROR_SOUND_HINT),
            Field::text("total_s", texts::FIELD_TOTAL)
                .with_value(detail.limits.total_s.to_string())
                .max_chars(3)
                .hint(texts::FIELD_TOTAL_HINT),
        ],
    )
}

fn some(text: &str) -> Option<String> {
    Some(text.trim().to_string()).filter(|value| !value.is_empty())
}

/// Operazione dai valori del modulo; i controlli sono del servizio, che
/// risponde con i testi del pannello.
pub fn op(save: &ActuatorSave, form: &Form) -> Result<Op, ManageError> {
    match save {
        ActuatorSave::Create => Ok(Op::ActuatorCreate {
            number: form.value("number").trim().to_string(),
            name: form.value("name").trim().to_string(),
            description: form.value("description").trim().to_string(),
        }),
        ActuatorSave::Update(id) => {
            let total_s = form
                .value("total_s")
                .trim()
                .parse::<u32>()
                .map_err(|_| ManageError::at("total_s", texts::INVALID_TOTAL))?;
            let allowed = match form.field("allowed_extensions") {
                Some(field) if matches!(field.kind, crate::ui::form::FieldKind::Multi(_)) => {
                    form.chosen("allowed_extensions")
                }
                _ => texts::parse_numbers(form.value("allowed_extensions")),
            };
            Ok(Op::ActuatorUpdate {
                id: id.clone(),
                patch: ActuatorPatchInput {
                    name: Some(form.value("name").trim().to_string()),
                    description: Some(form.value("description").trim().to_string()),
                    enabled: Some(form.value("enabled") == "true"),
                    allowed_extensions: Some(allowed),
                    external_class: Some(some(form.value("external_class"))),
                    error_sound: Some(some(form.value("error_sound"))),
                    limits: Some(ActuatorLimits { total_s }),
                    steps: None,
                },
            })
        }
    }
}

/// Avviso dopo l'invio riuscito.
pub fn done(save: &ActuatorSave) -> String {
    match save {
        ActuatorSave::Create => texts::CREATED_DONE,
        ActuatorSave::Update(_) => texts::SETTINGS_SAVED_DONE,
    }
    .to_string()
}

// ------------------------------------------------------------- righe ----

fn state_label(enabled: bool) -> &'static str {
    if enabled {
        texts::STATE_ON
    } else {
        texts::STATE_OFF
    }
}

fn row_line(row: &ActuatorRow) -> Line<'static> {
    let last = row
        .last_outcome
        .as_deref()
        .map_or_else(|| texts::NONE.to_string(), texts::outcome_label);
    let bad = row
        .last_outcome
        .as_deref()
        .is_some_and(texts::outcome_is_bad);
    let line = Line::raw(format!(
        "{} {} {} {} {}",
        fit(&row.number, 8),
        fit(&row.name, 20),
        fit(state_label(row.enabled), 7),
        fit(&row.steps_count.to_string(), 5),
        last
    ));
    if bad { line.style(error_style()) } else { line }
}

fn detail_lines(view: &ActuatorEditorView) -> Vec<Line<'static>> {
    let detail = &view.detail;
    let none = |text: &str| {
        if text.is_empty() {
            texts::NONE.to_string()
        } else {
            text.to_string()
        }
    };
    let extensions = if detail.allowed_extensions.is_empty() {
        texts::NONE.to_string()
    } else {
        detail.allowed_extensions.join(", ")
    };
    let mut lines = vec![
        item(texts::COL_NUMBER, detail.number.clone()),
        item(texts::COL_NAME, detail.name.clone()),
        item(texts::FIELD_DESCRIPTION, none(&detail.description)),
        item(texts::COL_STATE, state_label(detail.enabled)),
        item(texts::FIELD_EXTENSIONS, extensions),
        item(
            texts::FIELD_CLASS,
            none(detail.external_class.as_deref().unwrap_or_default()),
        ),
        item(
            texts::FIELD_ERROR_SOUND,
            none(detail.error_sound.as_deref().unwrap_or_default()),
        ),
        item(texts::FIELD_TOTAL, detail.limits.total_s.to_string()),
    ];
    if !detail.problems.is_empty() {
        lines.push(Line::raw(""));
        lines.push(Line::styled(texts::PROBLEMS_TITLE, error_style()));
        lines.extend(
            detail
                .problems
                .iter()
                .map(|problem| Line::styled(format!("  • {problem}"), error_style())),
        );
    }
    lines.push(Line::raw(""));
    lines.push(heading(STEPS_LABEL));
    if detail.steps.is_empty() {
        lines.push(Line::styled(
            format!("  {}", texts::NO_STEPS),
            muted_style(),
        ));
    } else {
        lines.extend(tree_lines(&detail.steps));
    }
    lines
}

fn delete_confirm(key: &str) -> Confirm {
    Confirm::new(
        format!("{}?", texts::DELETE),
        vec![texts::DELETE_DESCRIPTION.to_string()],
        "elimina",
        Then::Call {
            op: Box::new(Op::ActuatorDelete {
                id: key.to_string(),
            }),
            done: texts::DELETED_DONE.to_string(),
        },
    )
}

// -------------------------------------------------------------- sezione ----

impl Kind for Actuators {
    type List = ActuatorsPage;
    type Row = ActuatorRow;
    type Detail = ActuatorEditorView;
    type Extra = ();

    const SECTION: Section = Section::Actuators;
    const NOUN: (&'static str, &'static str) = ("attuatore", "attuatori");
    const EMPTY_TITLE: &'static str = texts::EMPTY_TITLE;
    const EMPTY_WRITE: &'static str = texts::EMPTY_DESCRIPTION;
    const EMPTY_READ: &'static str = texts::EMPTY_DESCRIPTION;

    fn level(permissions: &Permissions) -> AccessLevel {
        permissions.actuators
    }

    fn list_op() -> Op {
        Op::ActuatorsList {
            after: String::new(),
        }
    }

    fn list_op_for(after: &str, _filters: &[String]) -> Op {
        Op::ActuatorsList {
            after: after.to_string(),
        }
    }

    fn next_after(list: &ActuatorsPage) -> Option<String> {
        list.next_after.clone()
    }

    fn can_create(list: &ActuatorsPage) -> bool {
        list.can_write
    }

    fn detail_op(key: &str) -> Op {
        Op::ActuatorGet {
            id: key.to_string(),
        }
    }

    fn rows(list: &ActuatorsPage) -> &[ActuatorRow] {
        &list.items
    }

    fn visible(list: &ActuatorsPage, query: &str) -> Vec<ActuatorRow> {
        list.items
            .iter()
            .filter(|row| matches_search(query, &[&row.number, &row.name, &row.description]))
            .cloned()
            .collect()
    }

    fn key(row: &ActuatorRow) -> &str {
        &row.id
    }

    fn summary(list: &ActuatorsPage) -> Vec<Line<'static>> {
        if list.next_after.is_some() {
            return vec![Line::styled(
                "Elenco parziale: m apre gli altri attuatori.",
                muted_style(),
            )];
        }
        Vec::new()
    }

    fn header(_list: &ActuatorsPage) -> String {
        format!(
            "{} {} {} {} {}",
            fit(texts::COL_NUMBER, 8),
            fit(texts::COL_NAME, 20),
            fit(texts::COL_STATE, 7),
            fit(texts::COL_STEPS, 5),
            texts::COL_LAST
        )
    }

    fn row_line(row: &ActuatorRow, _list: &ActuatorsPage) -> Line<'static> {
        row_line(row)
    }

    fn detail_title(_key: &str) -> String {
        texts::TITLE.to_string()
    }

    fn detail_lines(detail: &ActuatorEditorView, _ctx: &Ctx) -> Vec<Line<'static>> {
        detail_lines(detail)
    }

    /// Un attuatore citato da una rotta, un IVR o altro lo rifiuta il server,
    /// con l'elenco di chi lo cita.
    fn delete_confirm(key: &str, _blockers: Option<Value>) -> Confirm {
        delete_confirm(key)
    }

    fn new_form(_fetched: Option<Value>) -> Result<FormOverlay, ManageError> {
        Ok(form_overlay(
            vec![texts::NEW_DESCRIPTION.to_string()],
            new_form(),
            Submit::Actuator(ActuatorSave::Create),
        ))
    }

    /// Le impostazioni si leggono di nuovo, con gli elenchi delle scelte.
    fn edit_fetch(key: &str) -> Vec<Op> {
        vec![Self::detail_op(key)]
    }

    fn edit_form(row: &ActuatorRow, fetched: Vec<Value>) -> Result<FormOverlay, ManageError> {
        let view: ActuatorEditorView = fetched
            .into_iter()
            .next()
            .map(decode)
            .transpose()?
            .ok_or_else(|| ManageError::general(texts::NOT_FOUND))?;
        Ok(form_overlay(
            Vec::new(),
            edit_form(&view),
            Submit::Actuator(ActuatorSave::Update(row.id.clone())),
        ))
    }

    /// `r`: il registro, e `s`: i passi, a chi legge.
    fn own_detail_key(
        key: KeyEvent,
        opened: &Opened<Self>,
        permissions: &Permissions,
    ) -> Option<DetailKey> {
        match key.code {
            // `s`: l'editor dei passi sui dati appena riletti, in sola
            // lettura senza `Scrittura` (lo dice `can_write` della risposta);
            // con `Scripts: Elenco` anche gli script da scegliere nei passi
            // `script` e lo stato dell'isolamento.
            KeyCode::Char('s') => Some(DetailKey::Fetch {
                code: KeyCode::Char('s'),
                ops: steps_ops(Self::detail_op(opened.key), permissions),
            }),
            KeyCode::Char('r') => Some(DetailKey::Effects(Box::new(RunsScreen::open(
                opened.key,
                &format!(
                    "{} {}",
                    opened.detail.detail.number, opened.detail.detail.name
                ),
            )))),
            _ => None,
        }
    }

    fn own_detail_hints(_opened: &Opened<Self>, _permissions: &Permissions) -> Vec<KeyHint> {
        vec![("r", "esecuzioni"), ("s", "passi")]
    }

    fn detail_fetched(code: KeyCode, _opened: &Opened<Self>, fetched: Vec<Value>) -> Effects {
        if code != KeyCode::Char('s') {
            return Effects::default();
        }
        let mut fetched = fetched.into_iter();
        match fetched.next().map(decode::<ActuatorEditorView>) {
            Some(Ok(view)) => Effects::overlay(
                StepsScreen::open(view)
                    .with_scripts(scripts_page(fetched.next()))
                    .into(),
            ),
            Some(Err(error)) => Effects::notice(Notice::error(error.message)),
            None => Effects::default(),
        }
    }
}

// ------------------------------------------------------------ registro ----

/// Esiti del filtro del registro, nell'ordine del tasto `f` (`""`: tutti).
fn outcome_filters() -> Vec<&'static str> {
    std::iter::once("")
        .chain(texts::OUTCOMES.iter().map(|(code, _)| *code))
        .collect()
}

/// «15 gennaio 2027, 08:00»: l'orario è sempre UTC, come nella scheda.
fn short_time(unix: i64) -> String {
    let text = format_restart(unix);
    text.strip_suffix(" UTC")
        .map_or_else(|| text.clone(), str::to_string)
}

fn duration_label(millis: Option<i64>) -> String {
    match millis {
        None => texts::NONE.to_string(),
        Some(millis) if millis < 1000 => format!("{millis} ms"),
        Some(millis) => format!("{:.1} s", millis as f64 / 1000.0),
    }
}

/// L'esecuzione aperta dal registro.
#[derive(Debug, Clone, PartialEq, Eq)]
struct RunOpen {
    detail: Option<RunDetailView>,
    error: Option<String>,
    scroll: u16,
}

/// Il registro delle esecuzioni di un attuatore o di un instradamento.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunsScreen {
    mode: FlowMode,
    /// Identificatore dell'attuatore o dell'instradamento.
    flow_id: String,
    title: String,
    nr: u32,
    rows: Vec<RunRow>,
    next_after: Option<String>,
    personal_data: bool,
    loaded: bool,
    error: Option<String>,
    /// Posizione in [`outcome_filters`].
    filter: usize,
    selected: usize,
    run: Option<RunOpen>,
}

/// Righe scorse con PgUp e PgDn nel dettaglio di un'esecuzione.
const RUN_PAGE: u16 = 8;

impl RunsScreen {
    /// La finestra del registro di un attuatore, con la prima pagina da
    /// leggere.
    pub fn open(actuator_id: &str, title: &str) -> Effects {
        Self::open_for(FlowMode::Actuator, actuator_id, title)
    }

    /// La finestra del registro di un instradamento dinamico.
    pub fn open_route(route_id: &str, title: &str) -> Effects {
        Self::open_for(FlowMode::DynamicRoute, route_id, title)
    }

    fn open_for(mode: FlowMode, flow_id: &str, title: &str) -> Effects {
        let screen = Self {
            mode,
            flow_id: flow_id.to_string(),
            title: title.to_string(),
            nr: 0,
            rows: Vec::new(),
            next_after: None,
            personal_data: false,
            loaded: false,
            error: None,
            filter: 0,
            selected: 0,
            run: None,
        };
        let load = screen.load(false);
        Effects {
            actions: vec![load],
            overlay: Some(Overlay::ActuatorRuns(Box::new(screen))),
            ..Effects::default()
        }
    }

    fn filter_code(&self) -> &'static str {
        outcome_filters().get(self.filter).copied().unwrap_or("")
    }

    /// Pagina del registro; `append`: dopo l'ultima letta.
    fn load(&self, append: bool) -> Action {
        let after = if append {
            self.next_after.clone().unwrap_or_default()
        } else {
            String::new()
        };
        let id = self.flow_id.clone();
        let outcome = self.filter_code().to_string();
        let op = match self.mode {
            FlowMode::Actuator => Op::ActuatorRunsList { id, after, outcome },
            FlowMode::DynamicRoute => Op::DynamicRouteRunsList { id, after, outcome },
        };
        Action::Call {
            purpose: Purpose::Actuator(ActuatorCall::Runs(self.nr, append)),
            op,
        }
    }

    /// Un tasto; `None` chiude la finestra.
    pub fn handle_key(&mut self, key: KeyEvent) -> Option<Effects> {
        if let Some(run) = self.run.as_mut() {
            match key.code {
                KeyCode::Esc | KeyCode::Char('q') => self.run = None,
                KeyCode::Up => run.scroll = run.scroll.saturating_sub(1),
                KeyCode::Down => run.scroll = run.scroll.saturating_add(1),
                KeyCode::PageUp => run.scroll = run.scroll.saturating_sub(RUN_PAGE),
                KeyCode::PageDown => run.scroll = run.scroll.saturating_add(RUN_PAGE),
                _ => {}
            }
            return Some(Effects::default());
        }
        match key.code {
            KeyCode::Esc | KeyCode::Char('q') => return None,
            KeyCode::Up => self.selected = self.selected.saturating_sub(1),
            KeyCode::Down => {
                if self.selected + 1 < self.rows.len() {
                    self.selected += 1;
                }
            }
            KeyCode::Enter => {
                let Some(row) = self.rows.get(self.selected) else {
                    return Some(Effects::default());
                };
                let id = self.flow_id.clone();
                let run_id = row.id.clone();
                let op = match self.mode {
                    FlowMode::Actuator => Op::ActuatorRunGet { id, run_id },
                    FlowMode::DynamicRoute => Op::DynamicRouteRunGet { id, run_id },
                };
                self.nr = self.nr.wrapping_add(1);
                self.run = Some(RunOpen {
                    detail: None,
                    error: None,
                    scroll: 0,
                });
                return Some(Effects::actions(vec![Action::Call {
                    purpose: Purpose::Actuator(ActuatorCall::Run(self.nr)),
                    op,
                }]));
            }
            KeyCode::Char('f') => {
                self.filter = (self.filter + 1) % outcome_filters().len();
                self.nr = self.nr.wrapping_add(1);
                self.selected = 0;
                return Some(Effects::actions(vec![self.load(false)]));
            }
            KeyCode::Char('m') if self.next_after.is_some() => {
                return Some(Effects::actions(vec![self.load(true)]));
            }
            KeyCode::Char('u') => {
                self.nr = self.nr.wrapping_add(1);
                return Some(Effects::actions(vec![self.load(false)]));
            }
            _ => {}
        }
        Some(Effects::default())
    }

    /// La risposta di una chiamata della finestra.
    pub fn on_reply(&mut self, call: ActuatorCall, result: Result<Value, ManageError>) -> Effects {
        match call {
            ActuatorCall::StepsSaved(_) => {}
            ActuatorCall::Runs(nr, append) => {
                if nr != self.nr {
                    return Effects::default();
                }
                match result.and_then(decode::<RunsPage>) {
                    Ok(page) => {
                        if append {
                            self.rows.extend(page.items);
                        } else {
                            self.rows = page.items;
                        }
                        self.next_after = page.next_after;
                        self.personal_data = page.personal_data;
                        self.loaded = true;
                        self.error = None;
                        self.selected = self.selected.min(self.rows.len().saturating_sub(1));
                    }
                    Err(error) => self.error = Some(error.message),
                }
            }
            ActuatorCall::Run(nr) => {
                if nr != self.nr {
                    return Effects::default();
                }
                if let Some(run) = self.run.as_mut() {
                    match result.and_then(decode::<RunDetailView>) {
                        Ok(detail) => {
                            run.detail = Some(detail);
                            run.error = None;
                        }
                        Err(error) => run.error = Some(error.message),
                    }
                }
            }
        }
        Effects::default()
    }

    fn keys(&self) -> Vec<KeyHint> {
        if self.run.is_some() {
            return vec![("Esc", "indietro"), ("↑↓ PgUp PgDn", "scorri")];
        }
        let mut keys = vec![("Esc", "chiudi"), ("↑↓", "scegli")];
        if !self.rows.is_empty() {
            keys.push(("Invio", "apri"));
        }
        keys.push(("f", "esito"));
        if self.next_after.is_some() {
            keys.push(("m", "altre"));
        }
        keys.push(("u", "aggiorna"));
        keys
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
        let title = format!("{RUNS_TITLE} · {}", self.title);
        let inner = popup(frame, area, &title);
        let [body, keys] =
            Layout::vertical([Constraint::Fill(1), Constraint::Length(2)]).areas(inner);
        let (lines, scroll) = match &self.run {
            Some(run) => (run_lines(run, self.mode), run.scroll),
            None => (self.list_lines(usize::from(body.height)), 0),
        };
        let max = u16::try_from(lines.len().saturating_sub(1)).unwrap_or(u16::MAX);
        frame.render_widget(wrapped(lines).scroll((scroll.min(max), 0)), body);
        frame.render_widget(wrapped(Line::from(hint_spans(&self.keys()))), keys);
    }

    fn list_lines(&self, height: usize) -> Vec<Line<'static>> {
        let mut lines = Vec::new();
        if let Some(error) = &self.error {
            lines.push(Line::styled(error.clone(), error_style()));
        }
        let filter = match self.filter_code() {
            "" => texts::RUN_FILTER_ALL.to_string(),
            code => texts::outcome_label(code),
        };
        lines.push(Line::styled(format!("Esito: {filter}"), muted_style()));
        if !self.personal_data && self.loaded {
            lines.push(Line::styled(texts::RUN_PERSONAL_NOTE, muted_style()));
        }
        if self.rows.is_empty() {
            lines.push(Line::raw(""));
            if self.loaded {
                lines.push(heading(texts::NO_RUNS_TITLE));
                lines.push(Line::raw(texts::NO_RUNS_DESCRIPTION));
            } else if self.error.is_none() {
                lines.push(Line::styled("Lettura…", muted_style()));
            }
            return lines;
        }
        let routes = self.mode == FlowMode::DynamicRoute;
        let fallback_head = if routes {
            format!(" {}", fit(route_texts::COL_FALLBACK, 7))
        } else {
            String::new()
        };
        lines.push(heading(&format!(
            "  {} {} {}{fallback_head} {} {}",
            fit(texts::COL_STARTED, 22),
            fit(texts::COL_DURATION, 7),
            fit(texts::COL_OUTCOME, 20),
            fit(texts::COL_CALLER, 10),
            texts::COL_DIALED
        )));
        let top = lines.len();
        for (index, row) in self.rows.iter().enumerate() {
            let selected = index == self.selected;
            let fallback = match (routes, row.fallback) {
                (false, _) => String::new(),
                (true, true) => format!(" {}", fit(route_texts::FALLBACK_YES, 7)),
                (true, false) => format!(" {}", fit(texts::NONE, 7)),
            };
            let text = format!(
                "{}{} {} {}{fallback} {} {}",
                if selected { "› " } else { "  " },
                fit(&short_time(row.started_at), 22),
                fit(&duration_label(row.duration_ms), 7),
                fit(&texts::outcome_label(&row.outcome), 20),
                fit(row.caller_number.as_deref().unwrap_or(texts::NONE), 10),
                row.dialed.as_deref().unwrap_or(texts::NONE)
            );
            let mut line = Line::raw(text);
            if texts::outcome_is_bad(&row.outcome) {
                line = line.style(error_style());
            }
            if selected {
                line = line.style(
                    ratatui::style::Style::new().add_modifier(ratatui::style::Modifier::REVERSED),
                );
            }
            lines.push(line);
        }
        if self.next_after.is_some() {
            lines.push(Line::styled("  m: altre esecuzioni", muted_style()));
        }
        // Scorre perché la riga scelta resti in vista.
        let skip = (top + self.selected + 1).saturating_sub(height.max(1));
        lines.into_iter().skip(skip.min(self.selected)).collect()
    }
}

/// Le operazioni `db` di uno script (pezzo 6, spec dei database §22):
/// permesso e motore, operazione e verbo, esito senza valori e durata; il
/// testo mascherato e il messaggio del database arrivano solo con
/// `PersonalData: Lettura`, altrimenti la nota lo dice.
fn db_lines(ops: &[yggdrasil_wire::actuators::ScriptDbRow]) -> Vec<Line<'static>> {
    use yggdrasil_ui::scripts as script_texts;
    if ops.is_empty() {
        return Vec::new();
    }
    let mut lines = vec![Line::raw(format!("      {}", script_texts::RUN_DB))];
    for op in ops {
        let head = format!(
            "        {} ({}) · {} {} · {} · {} ms",
            op.grant,
            script_texts::engine_name(&op.engine),
            op.op,
            op.verb,
            script_texts::db_result_label(op),
            op.duration_ms
        );
        lines.push(if op.error.is_some() {
            Line::styled(head, error_style())
        } else {
            Line::raw(head)
        });
        for text in [&op.sql, &op.message].into_iter().flatten() {
            lines.push(Line::styled(
                format!("          {}", clip(text, 400)),
                muted_style(),
            ));
        }
    }
    if ops
        .iter()
        .all(|op| op.sql.is_none() && op.message.is_none())
    {
        lines.push(Line::styled(
            format!("        {}", script_texts::RUN_DB_HIDDEN),
            muted_style(),
        ));
    }
    lines
}

/// Dati generali e passi eseguiti di un'esecuzione.
fn run_lines(open: &RunOpen, mode: FlowMode) -> Vec<Line<'static>> {
    let mut lines = Vec::new();
    if let Some(error) = &open.error {
        lines.push(Line::styled(error.clone(), error_style()));
    }
    let Some(view) = &open.detail else {
        if open.error.is_none() {
            lines.push(Line::styled("Lettura…", muted_style()));
        }
        return lines;
    };
    let run = &view.run;
    let summary = &run.summary;
    let at = |stamp: Option<yggdrasil_wire::Timestamp>| {
        stamp.map_or_else(
            || texts::NONE.to_string(),
            |at| format_restart(at.0.div_euclid(1000)),
        )
    };
    lines.push(heading(texts::RUN_TITLE));
    lines.push(item(
        texts::COL_OUTCOME,
        texts::outcome_label(&summary.outcome),
    ));
    lines.push(item(texts::COL_STARTED, at(summary.started_at)));
    lines.push(item(texts::RUN_ENDED, at(run.ended_at)));
    lines.push(item(
        texts::COL_DURATION,
        duration_label(summary.duration_ms),
    ));
    lines.push(item(
        texts::COL_CALLER,
        summary
            .caller_number
            .clone()
            .unwrap_or_else(|| texts::NONE.to_string()),
    ));
    lines.push(item(
        texts::COL_DIALED,
        summary
            .dialed
            .clone()
            .unwrap_or_else(|| texts::NONE.to_string()),
    ));
    lines.push(item(texts::RUN_CALL_ID, run.call_id.clone()));
    if mode == FlowMode::DynamicRoute {
        lines.push(item(
            route_texts::COL_FALLBACK,
            if summary.fallback {
                route_texts::FALLBACK_YES
            } else {
                texts::NONE
            },
        ));
    }
    if let Some(destination) = &run.destination {
        lines.push(item(
            texts::RUN_DESTINATION,
            destination_text(destination.kind.as_storage_str(), &destination.number),
        ));
    }
    if let Some(error) = &run.error {
        lines.push(Line::styled(
            format!(
                "{}: {} ({})",
                texts::RUN_ERROR,
                texts::error_label(&error.code),
                texts::step_path_label(&error.step)
            ),
            error_style(),
        ));
    }
    if !view.personal_data {
        lines.push(Line::styled(texts::RUN_PERSONAL_NOTE, muted_style()));
    }
    lines.push(Line::raw(""));
    lines.push(heading(texts::RUN_STEPS_TITLE));
    if run.steps.is_empty() {
        lines.push(Line::styled(
            format!("  {}", texts::RUN_NO_STEPS),
            muted_style(),
        ));
    }
    for step in &run.steps {
        let head = format!(
            "  {} · {} · {} · {}",
            texts::step_path_label(&step.path),
            texts::step_kind_label(&step.kind),
            texts::result_label(&step.result),
            duration_label(Some(step.duration_ms))
        );
        let bad = matches!(step.result.as_str(), "error");
        lines.push(if bad {
            Line::styled(head, error_style())
        } else {
            Line::raw(head)
        });
        if let Some(error) = &step.error {
            lines.push(Line::styled(
                format!("      {}", texts::error_label(error)),
                error_style(),
            ));
        }
        if let Some(branch) = &step.branch {
            let label = if branch == "then" {
                texts::BRANCH_THEN
            } else {
                texts::BRANCH_ELSE
            };
            let results = step
                .condition_results
                .iter()
                .map(|ok| if *ok { "vera" } else { "falsa" })
                .collect::<Vec<_>>()
                .join(", ");
            lines.push(Line::raw(format!(
                "      {}: {label} ({results})",
                texts::RUN_BRANCH
            )));
        }
        if let Some(http) = &step.http {
            let status = http
                .status
                .map_or_else(String::new, |status| format!(" → {status}"));
            let bytes = http
                .bytes
                .map_or_else(String::new, |bytes| format!(", {bytes} byte"));
            lines.push(Line::raw(format!(
                "      {} {}{status}{bytes}",
                http.method,
                http.url.as_deref().unwrap_or(texts::RUN_URL_HIDDEN)
            )));
            if view.personal_data {
                for (title, body) in [
                    (texts::RUN_REQUEST, &http.request_body),
                    (texts::RUN_RESPONSE, &http.response_body),
                ] {
                    if let Some(body) = body {
                        lines.push(Line::raw(format!("      {title}: {}", clip(body, 400))));
                    }
                }
            }
        }
        if let Some(script) = &step.script {
            lines.push(Line::raw(format!(
                "      {} · {}",
                yggdrasil_ui::scripts::run_script_label(&script.name, script.revision),
                yggdrasil_ui::scripts::run_language_label(&script.language)
            )));
            lines.extend(db_lines(&script.db));
        }
        if !step.vars.is_empty() {
            let vars = step
                .vars
                .iter()
                .map(|var| {
                    format!(
                        "{} = {}",
                        var.name,
                        var.value
                            .clone()
                            .unwrap_or_else(|| texts::MASKED.to_string())
                    )
                })
                .collect::<Vec<_>>()
                .join(", ");
            lines.push(Line::raw(format!("      {}: {vars}", texts::RUN_VARS)));
        }
    }
    lines
}
