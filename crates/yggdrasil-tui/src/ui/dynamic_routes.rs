//! Instradamenti dinamici nella TUI (Fase 5, pezzo 3, spec §18): la
//! schermata «Instradamenti dinamici», accanto ad «Attuatori» e come la
//! pagina `/{t}/admin/dynamic-routes` del pannello. Elenco, scheda
//! (impostazioni, ripiego, `problems`, rami aperti, passi ad albero),
//! creazione con un solo «Vai a» verso il ripiego, modifica delle
//! impostazioni col selettore di destinazione condiviso per il ripiego,
//! eliminazione con conferma (rifiutata con l'elenco `in_use` se un altro
//! elemento lo cita) e due finestre: l'editor dei passi comune in modalità
//! instradamento (tasto `s`, vedi [`crate::ui::flow_steps`]) e il registro
//! delle esecuzioni con la colonna «Ripiego» (tasto `r`).
//!
//! Le regole (§8-§16) le applica il servizio. Nessuna operazione esegue un
//! passo e il valore di un segreto non c'è mai: un passo porta solo
//! l'identificatore della credenziale.

use crossterm::event::{KeyCode, KeyEvent};
use ratatui::style::{Color, Style};
use ratatui::text::Line;
use serde_json::Value;

use yggdrasil_ui::actuators as step_texts;
use yggdrasil_ui::call_apps::DestinationContext;
use yggdrasil_ui::dynamic_routes as texts;
use yggdrasil_ui::pages::manage::matches_search;
use yggdrasil_ui::routing::destination_text;
use yggdrasil_ui::server::{
    AccessLevel, DestinationChoices, DestinationType, DynamicRouteEditorView, DynamicRouteRow,
    DynamicRoutesPage, ManageError, Permissions, RuleDestination,
};
use yggdrasil_wire::actuators::FlowLimits;
use yggdrasil_wire::destination::Destination;
use yggdrasil_wire::dynamic_routes::{DynamicRouteInput, DynamicRoutePatchInput};
use yggdrasil_wire::flow::{GotoStep, Step};

use crate::protocol::Op;
use crate::ui::actuators::RunsScreen;
use crate::ui::app::{Ctx, Effects, FormOverlay, Notice, Submit, decode};
use crate::ui::confirm::{Confirm, Then};
use crate::ui::destination::{Editor, Slot, read_slot, slot_fields, toggle_field};
use crate::ui::flow_steps::{
    StepsScreen, open_end_lines, route_tree_lines, scripts_page, steps_ops,
};
use crate::ui::form::{Field, Form};
use crate::ui::layout::{KeyHint, error_style, muted_style};
use crate::ui::manage::{DetailKey, Kind, Opened, fit, form_overlay, heading, item};
use crate::ui::shell::Section;

/// Instradamenti dinamici del tenant.
#[derive(Debug, Clone)]
pub struct DynamicRoutes;

const MAX_NAME_CHARS: usize = 64;
const MAX_DESCRIPTION_CHARS: usize = 500;
const RUNS_HINT: &str = "esecuzioni";
const STEPS_HINT: &str = "passi";

/// La destinazione di ripiego nel modulo: il selettore condiviso, con i
/// tipi di una rotta (spec §9, riga 12).
pub const FALLBACK_SLOT: Slot = Slot {
    kind: "fallback_type",
    target: "fallback_number",
    priority: "fallback_priority",
    greeting: Some("fallback_greeting"),
    label: texts::FIELD_FALLBACK,
    context: Some(DestinationContext::Route),
    optional: false,
};

/// Che cosa invia il modulo.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RouteSave {
    Create,
    /// Impostazioni dell'instradamento (l'id).
    Update(String),
}

// ------------------------------------------------------------- moduli ----

/// Le classi per le uscite esterne, con «Nessuna» per svuotare.
fn class_field(current: &str, classes: &[String]) -> Field {
    let mut options = vec![(String::new(), step_texts::CHOICE_NONE.to_string())];
    options.extend(classes.iter().map(|class| (class.clone(), class.clone())));
    if !current.is_empty() && !classes.iter().any(|class| class == current) {
        options.push((current.to_string(), format!("{current} (non esiste)")));
    }
    Field::select("external_class", texts::FIELD_CLASS, options)
        .with_value(current)
        .hint(texts::FIELD_CLASS_HINT)
}

/// Il ripiego com'è salvato, per il selettore.
fn fallback_value(fallback: &Destination) -> RuleDestination {
    step_texts::rule_destination_of(fallback)
}

/// Il modulo con il selettore del ripiego collegato all'editor delle
/// destinazioni (il campo dell'elemento segue il tipo scelto).
fn overlay(
    intro: Vec<String>,
    form: Form,
    save: RouteSave,
    choices: DestinationChoices,
    fallback: RuleDestination,
) -> FormOverlay {
    let mut overlay = form_overlay(intro, form, Submit::DynamicRoute(save));
    overlay.editor = Some(Box::new(Editor::new(
        choices,
        vec![(FALLBACK_SLOT, fallback)],
    )));
    overlay
}

fn new_overlay(choices: DestinationChoices) -> FormOverlay {
    let fallback = RuleDestination::new(DestinationType::Hangup, "");
    let mut fields = vec![
        Field::text("name", texts::FIELD_NAME)
            .max_chars(MAX_NAME_CHARS)
            .hint(texts::FIELD_NAME_HINT),
        Field::text("description", texts::FIELD_DESCRIPTION).max_chars(MAX_DESCRIPTION_CHARS),
    ];
    fields.extend(with_fallback_hint(slot_fields(
        &FALLBACK_SLOT,
        &fallback,
        &choices,
    )));
    overlay(
        vec![texts::NEW_DESCRIPTION.to_string()],
        Form::new(texts::NEW_ROUTE, fields),
        RouteSave::Create,
        choices,
        fallback,
    )
}

/// Il suggerimento del ripiego sul campo del tipo.
fn with_fallback_hint(mut fields: Vec<Field>) -> Vec<Field> {
    if let Some(first) = fields.first_mut() {
        *first = first.clone().hint(texts::FIELD_FALLBACK_HINT);
    }
    fields
}

fn edit_overlay(view: &DynamicRouteEditorView) -> FormOverlay {
    let detail = &view.detail;
    let fallback = fallback_value(&detail.fallback);
    let mut fields = vec![
        Field::text("description", texts::FIELD_DESCRIPTION)
            .with_value(detail.description.clone())
            .max_chars(MAX_DESCRIPTION_CHARS),
        toggle_field(
            "enabled",
            texts::FIELD_ENABLED,
            detail.enabled,
            texts::FIELD_ENABLED_HINT,
        ),
    ];
    fields.extend(with_fallback_hint(slot_fields(
        &FALLBACK_SLOT,
        &fallback,
        &view.choices,
    )));
    fields.push(class_field(
        detail.external_class.as_deref().unwrap_or_default(),
        &view.choices.classes,
    ));
    fields.push(
        Field::text("total_s", texts::FIELD_TOTAL)
            .with_value(detail.limits.total_s.to_string())
            .max_chars(3)
            .hint(texts::FIELD_TOTAL_HINT),
    );
    overlay(
        Vec::new(),
        Form::new(&format!("Modifica {}", detail.name), fields),
        RouteSave::Update(detail.id.clone()),
        view.choices.clone(),
        fallback,
    )
}

fn some(text: &str) -> Option<String> {
    Some(text.trim().to_string()).filter(|value| !value.is_empty())
}

/// Il ripiego scelto nel modulo; un tipo che qui non si legge è rifiutato
/// sul campo del tipo.
fn read_fallback(form: &Form) -> Result<Destination, ManageError> {
    let value = read_slot(form, &FALLBACK_SLOT)?;
    if value.kind == DestinationType::Unsupported.value() {
        return Err(ManageError::at(FALLBACK_SLOT.kind, texts::INVALID_FALLBACK));
    }
    step_texts::destination_of(&value)
        .map_err(|_| ManageError::at(FALLBACK_SLOT.kind, texts::INVALID_FALLBACK))
}

/// Operazione dai valori del modulo; i controlli sono del servizio, che
/// risponde con i testi del pannello.
pub fn op(save: &RouteSave, form: &Form) -> Result<Op, ManageError> {
    let fallback = read_fallback(form)?;
    match save {
        // Come il pannello: un solo passo, «Vai a» verso il ripiego, così
        // nessun ramo resta aperto.
        RouteSave::Create => Ok(Op::DynamicRouteCreate {
            input: DynamicRouteInput {
                name: form.value("name").trim().to_string(),
                description: form.value("description").trim().to_string(),
                enabled: true,
                fallback: fallback.clone(),
                external_class: None,
                limits: None,
                steps: vec![Step::Goto(GotoStep {
                    destination: fallback,
                })],
            },
        }),
        RouteSave::Update(id) => {
            let total_s = form
                .value("total_s")
                .trim()
                .parse::<u32>()
                .map_err(|_| ManageError::at("total_s", texts::INVALID_TOTAL))?;
            Ok(Op::DynamicRouteUpdate {
                id: id.clone(),
                patch: DynamicRoutePatchInput {
                    description: Some(form.value("description").trim().to_string()),
                    enabled: Some(form.value("enabled") == "true"),
                    fallback: Some(fallback),
                    external_class: Some(some(form.value("external_class"))),
                    limits: Some(FlowLimits { total_s }),
                    steps: None,
                },
            })
        }
    }
}

/// Avviso dopo l'invio riuscito.
pub fn done(save: &RouteSave) -> String {
    match save {
        RouteSave::Create => texts::CREATED_DONE,
        RouteSave::Update(_) => texts::SETTINGS_SAVED_DONE,
    }
    .to_string()
}

// ------------------------------------------------------------- righe ----

fn state_label(enabled: bool) -> &'static str {
    if enabled {
        step_texts::STATE_ON
    } else {
        step_texts::STATE_OFF
    }
}

/// «Coda 600», «Riaggancia».
fn fallback_label(fallback: &Destination) -> String {
    destination_text(fallback.kind.as_storage_str(), &fallback.number)
}

fn row_line(row: &DynamicRouteRow) -> Line<'static> {
    let last = row
        .last_outcome
        .as_deref()
        .map_or_else(|| step_texts::NONE.to_string(), step_texts::outcome_label);
    let bad = row
        .last_outcome
        .as_deref()
        .is_some_and(step_texts::outcome_is_bad);
    let line = Line::raw(format!(
        "{} {} {} {} {}",
        fit(&row.name, 20),
        fit(state_label(row.enabled), 7),
        fit(&fallback_label(&row.fallback), 20),
        fit(&row.steps_count.to_string(), 5),
        last
    ));
    if bad { line.style(error_style()) } else { line }
}

fn detail_lines(view: &DynamicRouteEditorView) -> Vec<Line<'static>> {
    let detail = &view.detail;
    let none = |text: &str| {
        if text.is_empty() {
            step_texts::NONE.to_string()
        } else {
            text.to_string()
        }
    };
    let mut lines = vec![
        item(texts::COL_NAME, detail.name.clone()),
        item(texts::FIELD_DESCRIPTION, none(&detail.description)),
        item(texts::COL_STATE, state_label(detail.enabled)),
        item(texts::FIELD_FALLBACK, fallback_label(&detail.fallback)),
        item(
            texts::FIELD_CLASS,
            none(detail.external_class.as_deref().unwrap_or_default()),
        ),
        item(texts::FIELD_TOTAL, detail.limits.total_s.to_string()),
    ];
    if !detail.problems.is_empty() {
        lines.push(Line::raw(""));
        lines.push(Line::styled(step_texts::PROBLEMS_TITLE, error_style()));
        lines.extend(
            detail
                .problems
                .iter()
                .map(|problem| Line::styled(format!("  • {problem}"), error_style())),
        );
    }
    if !detail.open_ends.is_empty() {
        lines.push(Line::raw(""));
        lines.extend(open_end_lines(&detail.open_ends));
    }
    lines.push(Line::raw(""));
    lines.push(heading(texts::COL_STEPS));
    if detail.steps.is_empty() {
        lines.push(Line::styled(
            format!("  {}", texts::NO_STEPS),
            muted_style(),
        ));
    } else {
        lines.extend(route_tree_lines(&detail.steps));
    }
    if steps_write(&detail.steps) {
        lines.push(Line::styled(
            format!("  {}: {}", texts::WRITES_BADGE, texts::WRITES_BADGE_HINT),
            Style::new().fg(Color::Yellow),
        ));
    }
    lines
}

/// Un passo che scrive, anche dentro un ramo.
fn steps_write(steps: &[Step]) -> bool {
    steps.iter().any(|step| match step {
        Step::If(branch) => steps_write(&branch.then) || steps_write(&branch.else_),
        Step::Http(http) => texts::writes(step) || steps_write(&http.on_error),
        _ => false,
    })
}

fn delete_confirm(key: &str) -> Confirm {
    Confirm::new(
        format!("{}?", step_texts::DELETE),
        vec![texts::DELETE_DESCRIPTION.to_string()],
        "elimina",
        Then::Call {
            op: Box::new(Op::DynamicRouteDelete {
                id: key.to_string(),
            }),
            done: texts::DELETED_DONE.to_string(),
        },
    )
}

// -------------------------------------------------------------- sezione ----

impl Kind for DynamicRoutes {
    type List = DynamicRoutesPage;
    type Row = DynamicRouteRow;
    type Detail = DynamicRouteEditorView;
    type Extra = ();

    const SECTION: Section = Section::DynamicRoutes;
    const NOUN: (&'static str, &'static str) = ("instradamento", "instradamenti");
    const EMPTY_TITLE: &'static str = texts::EMPTY_TITLE;
    const EMPTY_WRITE: &'static str = texts::EMPTY_DESCRIPTION;
    const EMPTY_READ: &'static str = texts::EMPTY_DESCRIPTION;

    fn level(permissions: &Permissions) -> AccessLevel {
        permissions.dynamic_routes
    }

    fn list_op() -> Op {
        Op::DynamicRoutesList {
            after: String::new(),
        }
    }

    fn list_op_for(after: &str, _filters: &[String]) -> Op {
        Op::DynamicRoutesList {
            after: after.to_string(),
        }
    }

    fn next_after(list: &DynamicRoutesPage) -> Option<String> {
        list.next_after.clone()
    }

    fn can_create(list: &DynamicRoutesPage) -> bool {
        list.can_write
    }

    fn detail_op(key: &str) -> Op {
        Op::DynamicRouteGet {
            id: key.to_string(),
        }
    }

    fn rows(list: &DynamicRoutesPage) -> &[DynamicRouteRow] {
        &list.items
    }

    fn visible(list: &DynamicRoutesPage, query: &str) -> Vec<DynamicRouteRow> {
        list.items
            .iter()
            .filter(|row| matches_search(query, &[&row.name, &row.description]))
            .cloned()
            .collect()
    }

    fn key(row: &DynamicRouteRow) -> &str {
        &row.id
    }

    fn summary(list: &DynamicRoutesPage) -> Vec<Line<'static>> {
        if list.next_after.is_some() {
            return vec![Line::styled(
                "Elenco parziale: m apre gli altri instradamenti.",
                muted_style(),
            )];
        }
        Vec::new()
    }

    fn header(_list: &DynamicRoutesPage) -> String {
        format!(
            "{} {} {} {} {}",
            fit(texts::COL_NAME, 20),
            fit(texts::COL_STATE, 7),
            fit(texts::COL_FALLBACK_DESTINATION, 20),
            fit(texts::COL_STEPS, 5),
            texts::COL_LAST
        )
    }

    fn row_line(row: &DynamicRouteRow, _list: &DynamicRoutesPage) -> Line<'static> {
        row_line(row)
    }

    fn detail_title(_key: &str) -> String {
        texts::TITLE.to_string()
    }

    fn detail_lines(detail: &DynamicRouteEditorView, _ctx: &Ctx) -> Vec<Line<'static>> {
        detail_lines(detail)
    }

    /// Un instradamento citato da una rotta, un IVR o un altro
    /// instradamento lo rifiuta il server, con l'elenco di chi lo cita.
    fn delete_confirm(key: &str, _blockers: Option<Value>) -> Confirm {
        delete_confirm(key)
    }

    /// Le scelte del selettore del ripiego arrivano con l'elenco, a chi
    /// scrive.
    fn new_fetch() -> Option<Op> {
        Some(Self::list_op())
    }

    fn new_form(fetched: Option<Value>) -> Result<FormOverlay, ManageError> {
        let page: Option<DynamicRoutesPage> = fetched.map(decode).transpose()?;
        let choices = page.and_then(|page| page.choices).unwrap_or_default();
        Ok(new_overlay(choices))
    }

    /// Le impostazioni si leggono di nuovo, con gli elenchi delle scelte.
    fn edit_fetch(key: &str) -> Vec<Op> {
        vec![Self::detail_op(key)]
    }

    fn edit_form(_row: &DynamicRouteRow, fetched: Vec<Value>) -> Result<FormOverlay, ManageError> {
        let view: DynamicRouteEditorView = fetched
            .into_iter()
            .next()
            .map(decode)
            .transpose()?
            .ok_or_else(|| ManageError::general(texts::NOT_FOUND))?;
        Ok(edit_overlay(&view))
    }

    /// `r`: il registro, a chi legge.
    fn own_detail_key(
        key: KeyEvent,
        opened: &Opened<Self>,
        permissions: &Permissions,
    ) -> Option<DetailKey> {
        match key.code {
            // `s`: l'editor dei passi (con `Scrittura`), sui dati appena
            // riletti; con `Scripts: Elenco` anche gli script da scegliere
            // nei passi `script` e lo stato dell'isolamento.
            KeyCode::Char('s') if permissions.dynamic_routes >= AccessLevel::Scrittura => {
                Some(DetailKey::Fetch {
                    code: KeyCode::Char('s'),
                    ops: steps_ops(Self::detail_op(opened.key), permissions),
                })
            }
            KeyCode::Char('r') => Some(DetailKey::Effects(Box::new(RunsScreen::open_route(
                opened.key,
                &opened.detail.detail.name,
            )))),
            _ => None,
        }
    }

    fn own_detail_hints(_opened: &Opened<Self>, _permissions: &Permissions) -> Vec<KeyHint> {
        vec![("r", RUNS_HINT)]
    }

    fn detail_hints(_opened: &Opened<Self>) -> Vec<KeyHint> {
        vec![("s", STEPS_HINT)]
    }

    fn detail_fetched(code: KeyCode, _opened: &Opened<Self>, fetched: Vec<Value>) -> Effects {
        if code != KeyCode::Char('s') {
            return Effects::default();
        }
        let mut fetched = fetched.into_iter();
        match fetched.next().map(decode::<DynamicRouteEditorView>) {
            Some(Ok(view)) => Effects::overlay(
                StepsScreen::open_route(view)
                    .with_scripts(scripts_page(fetched.next()))
                    .into(),
            ),
            Some(Err(error)) => Effects::notice(Notice::error(error.message)),
            None => Effects::default(),
        }
    }
}
