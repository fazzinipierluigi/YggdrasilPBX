//! Follow-me nel dettaglio dell'interno, come la sua scheda nella web: stato,
//! squillo iniziale, catena di passi e uscite esterne rifiutate.
//!
//! Con `Extensions: Scrittura` ↑↓ sceglie un passo: `g` ne aggiunge uno, `m`
//! modifica quello scelto, `t` lo toglie, `f` cambia squillo iniziale e
//! conferma, `v` attiva o disattiva, `c` toglie il follow-me. Ogni modifica
//! salva la catena intera con `follow_me_save`.

use crossterm::event::{KeyCode, KeyEvent};
use ratatui::text::Line;
use serde_json::Value;

use yggdrasil_ui::call_apps::DestinationContext;
use yggdrasil_ui::pages::follow_me::FOLLOW_ME_DESCRIPTION;
use yggdrasil_ui::server::{
    DestinationChoices, DestinationType, FollowMeForm, FollowMeStepForm, FollowMeView, ManageError,
    RuleDestination,
};

use crate::protocol::Op;
use crate::ui::app::{Effects, FormOverlay, Notice, Overlay, Submit, decode};
use crate::ui::confirm::{Confirm, Then};
use crate::ui::destination::{
    Editor, Slot, number, payload, read_slot, refused_lines, slot_fields, summary, toggle_field,
};
use crate::ui::form::{Field, Form};
use crate::ui::layout::{KeyHint, muted_style};
use crate::ui::manage::{DetailKey, form_overlay, heading, item};

const INITIAL_RING: u8 = 15;
const STEP_RING: u8 = 20;
const CONFIRM_HINT: &str = "Evita che la segreteria del cellulare prenda la chiamata.";
const RING_HINT: &str =
    "Da 5 a 120 secondi. Per un ring group o una coda valgono i loro tempi: va per ultimo.";

const STEP: Slot = Slot {
    kind: "steps",
    target: "step_target",
    priority: "step_priority",
    label: "Destinazione",
    context: Some(DestinationContext::FollowMeStep),
    optional: false,
};

/// Che cosa salva un modulo del follow-me dell'interno `number`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FollowMeSave {
    Settings {
        number: String,
        base: FollowMeForm,
    },
    /// Un passo: `index` quello modificato, `None` uno nuovo in fondo.
    Step {
        number: String,
        base: FollowMeForm,
        index: Option<usize>,
    },
}

fn base_form(view: &FollowMeView) -> FollowMeForm {
    view.form.clone().unwrap_or(FollowMeForm {
        initial_ring_s: INITIAL_RING,
        steps: Vec::new(),
        confirm_external: true,
    })
}

/// La vista letta dalla prima risposta in più del dettaglio.
pub fn view(more: &[Option<Value>]) -> Option<FollowMeView> {
    more.first()?.clone().and_then(|v| decode(v).ok())
}

/// Titolo, stato e avvisi prima dei passi.
pub fn lines(view: Option<&FollowMeView>) -> Vec<Line<'static>> {
    let mut lines = vec![Line::raw(""), heading("Follow-me")];
    lines.push(Line::styled(FOLLOW_ME_DESCRIPTION, muted_style()));
    let Some(view) = view else {
        lines.push(Line::styled("Lettura…", muted_style()));
        return lines;
    };
    let Some(form) = &view.form else {
        lines.push(Line::raw("Nessun follow-me configurato."));
        return lines;
    };
    lines.push(item(
        "Stato",
        if view.active { "Attivo" } else { "Non attivo" },
    ));
    lines.extend(refused_lines(&view.refused));
    lines.push(item(
        "Squillo iniziale",
        format!("{} secondi", form.initial_ring_s),
    ));
    lines.push(item(
        "Conferma sui passi esterni",
        if form.confirm_external { "sì" } else { "no" },
    ));
    lines
}

fn step_text(index: usize, step: &FollowMeStepForm) -> String {
    format!(
        "{}. {} ({} s)",
        index + 1,
        summary(&step.destination),
        step.ring_s
    )
}

pub fn items(view: Option<&FollowMeView>) -> Vec<Line<'static>> {
    view.and_then(|view| view.form.as_ref())
        .map(|form| {
            form.steps
                .iter()
                .enumerate()
                .map(|(index, step)| Line::raw(step_text(index, step)))
                .collect()
        })
        .unwrap_or_default()
}

/// Tasti del follow-me dell'interno `number`.
pub fn key(
    event: KeyEvent,
    number: &str,
    view: &FollowMeView,
    cursor: Option<usize>,
) -> Option<DetailKey> {
    let effects = |effects| Some(DetailKey::Effects(Box::new(effects)));
    let configured = view.form.as_ref();
    match (event.code, configured, cursor) {
        (KeyCode::Char('g'), _, _) | (KeyCode::Char('m'), Some(_), Some(_)) => {
            Some(DetailKey::Fetch {
                code: event.code,
                ops: vec![Op::FollowMeOptions],
            })
        }
        (KeyCode::Char('f'), Some(form), _) => {
            effects(Effects::overlay(settings_overlay(number, form)))
        }
        (KeyCode::Char('v'), Some(_), _) => effects(Effects::command(
            Op::FollowMeSetActive {
                number: number.to_string(),
                active: !view.active,
            },
            if view.active {
                "Follow-me disattivato"
            } else {
                "Follow-me attivato"
            },
        )),
        (KeyCode::Char('c'), Some(_), _) => effects(Effects::overlay(clear_confirm(number))),
        (KeyCode::Char('t'), Some(form), Some(index)) => {
            let step = form.steps.get(index)?;
            if form.steps.len() == 1 {
                // Una catena vuota non è valida: l'ultimo passo se ne va con
                // tutto il follow-me.
                return effects(Effects::overlay(clear_confirm(number)));
            }
            let mut rest = form.clone();
            rest.steps.remove(index);
            effects(Effects::overlay(Overlay::Confirm(Confirm::new(
                format!("Togliere il passo {} del follow-me?", index + 1),
                vec![step_text(index, step)],
                "togli",
                Then::Call {
                    op: Box::new(save_op(number, &rest)),
                    done: format!("Interno {number}: passo tolto dal follow-me"),
                },
            ))))
        }
        _ => None,
    }
}

fn clear_confirm(number: &str) -> Overlay {
    Overlay::Confirm(Confirm::new(
        format!("Togliere il follow-me dell'interno {number}?"),
        vec!["La catena di passi viene cancellata.".to_string()],
        "togli",
        Then::Call {
            op: Box::new(Op::FollowMeClear {
                number: number.to_string(),
            }),
            done: format!("Interno {number}: follow-me tolto"),
        },
    ))
}

pub fn hints(view: &FollowMeView, cursor: Option<usize>) -> Vec<KeyHint> {
    let mut hints: Vec<KeyHint> = vec![("g", "nuovo passo")];
    if view.form.is_some() {
        if cursor.is_some() {
            hints.push(("m", "modifica passo"));
            hints.push(("t", "togli passo"));
        }
        hints.push(("f", "squillo e conferma"));
        hints.push((
            "v",
            if view.active {
                "disattiva follow-me"
            } else {
                "attiva follow-me"
            },
        ));
        hints.push(("c", "togli follow-me"));
    }
    hints
}

fn settings_overlay(number: &str, form: &FollowMeForm) -> Overlay {
    Overlay::Form(form_overlay(
        vec![FOLLOW_ME_DESCRIPTION.to_string()],
        Form::new(
            &format!("Follow-me dell'interno {number}"),
            vec![
                Field::text("initial_ring_s", "Squillo iniziale (secondi)")
                    .with_value(form.initial_ring_s.to_string())
                    .max_chars(3),
                toggle_field(
                    "confirm_external",
                    "Conferma sui passi esterni",
                    form.confirm_external,
                    CONFIRM_HINT,
                ),
            ],
        ),
        Submit::FollowMe(FollowMeSave::Settings {
            number: number.to_string(),
            base: form.clone(),
        }),
    ))
}

fn step_overlay(
    number: &str,
    base: FollowMeForm,
    index: Option<usize>,
    choices: DestinationChoices,
) -> FormOverlay {
    let current = index.and_then(|index| base.steps.get(index));
    let destination = current.map_or_else(
        || RuleDestination::new(DestinationType::External, ""),
        |step| step.destination.clone(),
    );
    let ring = current.map_or(STEP_RING, |step| step.ring_s);
    let mut fields = slot_fields(&STEP, &destination, &choices);
    fields.push(
        Field::text("ring_s", "Squillo (secondi)")
            .with_value(ring.to_string())
            .max_chars(3)
            .hint(RING_HINT),
    );
    let title = match index {
        Some(index) => format!("Passo {} del follow-me di {number}", index + 1),
        None => format!("Nuovo passo del follow-me di {number}"),
    };
    let mut overlay = form_overlay(
        Vec::new(),
        Form::new(&title, fields),
        Submit::FollowMe(FollowMeSave::Step {
            number: number.to_string(),
            base,
            index,
        }),
    );
    overlay.editor = Some(Box::new(Editor::new(choices, vec![(STEP, destination)])));
    overlay
}

/// Modulo di un passo (`g` nuovo, `m` quello scelto).
pub fn fetched(
    code: KeyCode,
    number: &str,
    view: &FollowMeView,
    cursor: Option<usize>,
    fetched: Vec<Value>,
) -> Effects {
    let choices = match fetched.into_iter().next().map(decode).transpose() {
        Ok(choices) => choices.unwrap_or_default(),
        Err(error) => return Effects::notice(Notice::error(error.message)),
    };
    let index = (code == KeyCode::Char('m')).then_some(cursor).flatten();
    Effects::overlay(Overlay::Form(step_overlay(
        number,
        base_form(view),
        index,
        choices,
    )))
}

fn save_op(number: &str, form: &FollowMeForm) -> Op {
    Op::FollowMeSave {
        number: number.to_string(),
        payload: payload(form),
    }
}

/// Operazione di un modulo del follow-me.
pub fn op(save: &FollowMeSave, form: &Form) -> Result<Op, ManageError> {
    match save {
        FollowMeSave::Settings { number: ext, base } => {
            let mut next = base.clone();
            next.initial_ring_s = number(form, "initial_ring_s")?;
            next.confirm_external = form.value("confirm_external") == "true";
            Ok(save_op(ext, &next))
        }
        FollowMeSave::Step {
            number: ext,
            base,
            index,
        } => {
            let step = FollowMeStepForm {
                destination: read_slot(form, &STEP)?,
                ring_s: number(form, "ring_s")?,
            };
            let mut next = base.clone();
            match index.and_then(|index| next.steps.get_mut(index)) {
                Some(old) => *old = step,
                None => next.steps.push(step),
            }
            Ok(save_op(ext, &next))
        }
    }
}

pub fn done(save: &FollowMeSave) -> String {
    let (FollowMeSave::Settings { number, .. } | FollowMeSave::Step { number, .. }) = save;
    format!("Interno {number}: follow-me salvato")
}
