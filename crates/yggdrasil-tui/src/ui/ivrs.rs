//! Sezione IVR del tenant: elenco, dettaglio con le opzioni, chi lo usa e le
//! uscite esterne rifiutate, creazione, modifica ed eliminazione (bloccata
//! se l'IVR è in uso), come le pagine `/{t}/admin/ivrs`. Si vede con
//! `Ivr: Elenco` e si gestisce con `Ivr: Scrittura`.
//!
//! Nel dettaglio ↑↓ sceglie un'opzione: `n` ne aggiunge una, `m` modifica
//! quella scelta e `x` la toglie. Ogni modifica salva l'IVR intero con
//! `ivr_save`, come il pulsante «Salva» della web.

use crossterm::event::{KeyCode, KeyEvent};
use ratatui::text::Line;
use serde_json::Value;

use yggdrasil_ui::call_apps::{
    CALL_APP_NAME_HINT as NAME_HINT, DestinationContext,
    IVR_DELETE_DESCRIPTION as DELETE_DESCRIPTION, IVR_DIRECT_HINT as DIRECT_HINT,
    IVR_NUMBER_HINT as NUMBER_HINT, IVR_OPTIONS_DESCRIPTION as OPTIONS_DESCRIPTION,
    ivr_digit_overlaps, ivr_duplicate_keys,
};
use yggdrasil_ui::pages::ivrs::{IVR_KEYS, visible_call_apps};
use yggdrasil_ui::pages::manage::Sort;
use yggdrasil_ui::server::{
    AccessLevel, CallAppRow, DUPLICATE_IVR_KEY, DestinationChoices, DestinationType, IvrDetail,
    IvrForm, IvrOptionForm, ManageError, NOT_FOUND, Permissions, RuleDestination,
};

use crate::protocol::Op;
use crate::ui::app::{Ctx, Effects, FormOverlay, Notice, Overlay, Submit, decode};
use crate::ui::confirm::{Confirm, Then};
use crate::ui::destination::{
    Editor, ITEM_CHANGED, Slot, class_field, dash, is_external, number, payload, read_class,
    read_slot, refused_lines, slot_fields, sound_field, summary, toggle_field, used_by_lines,
};
use crate::ui::form::{Field, Form};
use crate::ui::layout::{KeyHint, muted_style};
use crate::ui::manage::{
    DeleteInfo, DetailKey, Kind, Opened, delete_confirm, fit, form_overlay, heading, item,
};
use crate::ui::shell::Section;

#[derive(Debug, Clone)]
pub struct Ivrs;

const BLOCKED_DESCRIPTION: &str = "L'IVR è in uso: togli prima questi riferimenti.";

const NO_INPUT: Slot = Slot {
    kind: "no_input",
    target: "no_input_target",
    priority: "no_input_priority",
    greeting: Some("no_input_greeting"),
    label: "Nessuna scelta",
    context: Some(DestinationContext::Ivr),
    optional: false,
};
const INVALID: Slot = Slot {
    kind: "invalid",
    target: "invalid_target",
    priority: "invalid_priority",
    greeting: Some("invalid_greeting"),
    label: "Opzione non valida",
    context: Some(DestinationContext::Ivr),
    optional: false,
};
const OPTION: Slot = Slot {
    kind: "option_destination",
    target: "option_target",
    priority: "option_priority",
    greeting: Some("option_greeting"),
    label: "Va a",
    context: Some(DestinationContext::Ivr),
    optional: false,
};

/// Che cosa salva un modulo della sezione.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IvrSave {
    /// Dati dell'IVR, con le opzioni di `base`.
    Main { creating: bool, base: Box<IvrForm> },
    /// Un'opzione: `index` quella modificata, `None` una nuova in fondo.
    Option {
        base: Box<IvrForm>,
        index: Option<usize>,
        /// Interni visibili, per l'avviso dei tasti che ne sono l'inizio.
        extensions: Vec<String>,
    },
}

fn hangup() -> RuleDestination {
    RuleDestination::new(DestinationType::Hangup, "")
}

fn empty_form() -> IvrForm {
    IvrForm {
        name: String::new(),
        number: String::new(),
        greeting: String::new(),
        options: Vec::new(),
        timeout_s: 5,
        timeout_repeats: 2,
        no_input: hangup(),
        invalid_sound: String::new(),
        invalid_attempts: 3,
        invalid: hangup(),
        direct_dial: false,
        external_class: String::new(),
    }
}

fn main_overlay(form: IvrForm, creating: bool, choices: DestinationChoices) -> FormOverlay {
    let mut fields = Vec::new();
    if creating {
        fields.push(Field::text("name", "Nome").max_chars(64).hint(NAME_HINT));
    }
    fields.push(
        Field::text("number", "Numero interno")
            .with_value(form.number.clone())
            .max_chars(64)
            .hint(NUMBER_HINT),
    );
    fields.push(sound_field(
        "greeting",
        "Audio d'apertura",
        &form.greeting,
        &choices,
        Some("Scegli un audio"),
    ));
    fields.push(toggle_field(
        "direct_dial",
        "Composizione diretta",
        form.direct_dial,
        DIRECT_HINT,
    ));
    fields.push(
        Field::text("timeout_s", "Attesa (secondi)")
            .with_value(form.timeout_s.to_string())
            .max_chars(2),
    );
    fields.push(
        Field::text("timeout_repeats", "Ripetizioni")
            .with_value(form.timeout_repeats.to_string())
            .max_chars(2),
    );
    fields.extend(slot_fields(&NO_INPUT, &form.no_input, &choices));
    fields.push(sound_field(
        "invalid_sound",
        "Messaggio tasto errato",
        &form.invalid_sound,
        &choices,
        Some("Messaggio di sistema"),
    ));
    fields.push(
        Field::text("invalid_attempts", "Tentativi")
            .with_value(form.invalid_attempts.to_string())
            .max_chars(2),
    );
    fields.extend(slot_fields(&INVALID, &form.invalid, &choices));
    fields.push(class_field(&form.external_class, &choices.classes));
    let title = if creating {
        "Nuovo IVR".to_string()
    } else {
        format!("Modifica IVR {}", form.name)
    };
    let slots = vec![
        (NO_INPUT, form.no_input.clone()),
        (INVALID, form.invalid.clone()),
    ];
    let mut overlay = form_overlay(
        Vec::new(),
        Form::new(&title, fields),
        Submit::Ivr(IvrSave::Main {
            creating,
            base: Box::new(form),
        }),
    );
    overlay.editor = Some(Box::new(Editor::new(choices, slots)));
    overlay
}

fn option_overlay(base: &IvrForm, index: Option<usize>, choices: DestinationChoices) -> Overlay {
    let current = index.and_then(|index| base.options.get(index));
    let used: Vec<&str> = base
        .options
        .iter()
        .map(|option| option.key.as_str())
        .collect();
    let key = current.map_or_else(
        || {
            IVR_KEYS
                .iter()
                .find(|key| !used.contains(*key))
                .or(IVR_KEYS.first())
                .map_or_else(String::new, |key| (*key).to_string())
        },
        |option| option.key.clone(),
    );
    let destination = current.map_or_else(hangup, |option| option.destination.clone());
    let keys = IVR_KEYS
        .iter()
        .map(|key| ((*key).to_string(), format!("Tasto {key}")))
        .collect();
    let mut fields = vec![Field::select("options", "Tasto", keys).with_value(key)];
    fields.extend(slot_fields(&OPTION, &destination, &choices));
    fields.push(class_field(&base.external_class, &choices.classes));
    let title = match index {
        Some(index) => format!("Opzione {} dell'IVR {}", index + 1, base.name),
        None => format!("Nuova opzione dell'IVR {}", base.name),
    };
    let extensions = choices
        .extensions
        .iter()
        .flatten()
        .map(|option| option.number.clone())
        .collect();
    let mut overlay = form_overlay(
        vec![OPTIONS_DESCRIPTION.to_string()],
        Form::new(&title, fields),
        Submit::Ivr(IvrSave::Option {
            base: Box::new(base.clone()),
            index,
            extensions,
        }),
    );
    overlay.editor = Some(Box::new(Editor::new(choices, vec![(OPTION, destination)])));
    Overlay::Form(overlay)
}

fn save_op(creating: bool, form: &IvrForm) -> Op {
    Op::IvrSave {
        creating,
        payload: payload(form),
    }
}

impl Kind for Ivrs {
    type List = Vec<CallAppRow>;
    type Row = CallAppRow;
    type Detail = IvrDetail;
    type Extra = ();

    const SECTION: Section = Section::Ivrs;
    const DETAIL_LEVEL: AccessLevel = AccessLevel::Elenco;
    const REREAD_AFTER_FORM: bool = true;
    const NOUN: (&'static str, &'static str) = ("IVR", "IVR");
    const EMPTY_TITLE: &'static str = "Nessun IVR";
    const EMPTY_WRITE: &'static str =
        "Crea il primo IVR (tasto n): un messaggio e un tasto per ogni destinazione.";
    const EMPTY_READ: &'static str =
        "Non ci sono ancora IVR. Chiedi a un amministratore di crearli.";

    fn level(permissions: &Permissions) -> AccessLevel {
        permissions.ivr
    }

    fn list_op() -> Op {
        Op::IvrsList
    }

    fn detail_op(key: &str) -> Op {
        Op::IvrGet {
            name: key.to_string(),
        }
    }

    fn rows(list: &Vec<CallAppRow>) -> &[CallAppRow] {
        list
    }

    fn visible(list: &Vec<CallAppRow>, query: &str) -> Vec<CallAppRow> {
        visible_call_apps(list, query, Sort::from_query(None))
    }

    fn key(row: &CallAppRow) -> &str {
        &row.name
    }

    fn header(_list: &Vec<CallAppRow>) -> String {
        format!("{} {} Riepilogo", fit("Nome", 16), fit("Numero", 8))
    }

    fn row_line(row: &CallAppRow, _list: &Vec<CallAppRow>) -> Line<'static> {
        Line::raw(format!(
            "{} {} {}",
            fit(&row.name, 16),
            fit(&row.number, 8),
            fit(&row.summary, 34),
        ))
    }

    fn detail_title(key: &str) -> String {
        format!("IVR {key}")
    }

    fn detail_lines(detail: &IvrDetail, _ctx: &Ctx) -> Vec<Line<'static>> {
        let form = &detail.form;
        let mut lines = vec![item("Numero", dash(&form.number))];
        lines.push(item("Audio d'apertura", form.greeting.clone()));
        lines.push(item(
            "Attesa",
            format!("{} s, {} ripetizioni", form.timeout_s, form.timeout_repeats),
        ));
        lines.push(item("Nessuna scelta", summary(&form.no_input)));
        lines.push(item("Opzione non valida", summary(&form.invalid)));
        lines.push(item(
            "Composizione diretta",
            if form.direct_dial { "sì" } else { "no" },
        ));
        lines.push(item("Classe uscite esterne", dash(&form.external_class)));
        lines.extend(used_by_lines(&detail.used_by));
        lines.push(Line::raw(""));
        // Vicino agli elementi: con uno scelto il dettaglio mostra il fondo.
        lines.extend(refused_lines(&detail.refused));
        lines.push(heading(&format!("Opzioni ({})", form.options.len())));
        lines.push(Line::styled(OPTIONS_DESCRIPTION, muted_style()));
        lines
    }

    fn items(opened: &Opened<Self>) -> Vec<Line<'static>> {
        opened
            .detail
            .form
            .options
            .iter()
            .map(|option| {
                Line::raw(format!(
                    "Tasto {} → {}",
                    option.key,
                    summary(&option.destination)
                ))
            })
            .collect()
    }

    /// Prima di ogni modifica di un'opzione si rilegge l'IVR: si salva
    /// intero, e la copia aperta può essere vecchia.
    fn detail_key(key: KeyEvent, opened: &Opened<Self>) -> Option<DetailKey> {
        match (key.code, opened.cursor) {
            (KeyCode::Char('n'), _)
            | (KeyCode::Char('m'), Some(_))
            | (KeyCode::Char('x'), Some(_)) => Some(DetailKey::Fetch {
                code: key.code,
                ops: vec![Self::detail_op(opened.key), Op::IvrOptions],
            }),
            _ => None,
        }
    }

    fn detail_hints(opened: &Opened<Self>) -> Vec<KeyHint> {
        let mut hints = vec![("n", "nuova opzione")];
        if opened.cursor.is_some() {
            hints.push(("m", "modifica opzione"));
            hints.push(("x", "togli opzione"));
        }
        hints
    }

    fn detail_fetched(code: KeyCode, opened: &Opened<Self>, fetched: Vec<Value>) -> Effects {
        let mut fetched = fetched.into_iter();
        let fresh = fetched
            .next()
            .map(decode::<Option<IvrDetail>>)
            .transpose()
            .map(Option::flatten);
        let choices = fetched.next().map(decode).transpose();
        let (fresh, choices) = match (fresh, choices) {
            (Ok(Some(detail)), Ok(choices)) => (detail.form, choices.unwrap_or_default()),
            (Ok(None), _) => return Effects::notice(Notice::error(NOT_FOUND)),
            (Err(error), _) | (_, Err(error)) => {
                return Effects::notice(Notice::error(error.message));
            }
        };
        if code == KeyCode::Char('n') {
            return Effects::overlay(option_overlay(&fresh, None, choices));
        }
        // L'opzione scelta, ritrovata per tasto nell'IVR appena letto.
        let chosen = opened
            .cursor
            .and_then(|index| opened.detail.form.options.get(index));
        let Some(index) =
            chosen.and_then(|old| fresh.options.iter().position(|o| o.key == old.key))
        else {
            return Effects::notice(Notice::error(ITEM_CHANGED));
        };
        if code == KeyCode::Char('m') {
            return Effects::overlay(option_overlay(&fresh, Some(index), choices));
        }
        let option = fresh.options[index].clone();
        let mut rest = fresh.clone();
        rest.options.remove(index);
        Effects::overlay(Overlay::Confirm(Confirm::new(
            format!("Togliere il tasto {} dall'IVR {}?", option.key, fresh.name),
            vec![summary(&option.destination)],
            "togli",
            Then::Call {
                op: Box::new(save_op(false, &rest)),
                done: format!("Opzione tolta dall'IVR {}", fresh.name),
            },
        )))
    }

    fn blockers_op(key: &str) -> Option<Op> {
        Some(Self::detail_op(key))
    }

    fn delete_confirm(key: &str, blockers: Option<Value>) -> Confirm {
        let question = format!("Eliminare l'IVR {key}?");
        let detail = match blockers.map(decode::<Option<IvrDetail>>) {
            Some(Ok(Some(detail))) => detail,
            Some(Ok(None)) => {
                return Confirm::notice(question, vec![format!("L'IVR {key} non esiste più.")]);
            }
            Some(Err(error)) => return Confirm::notice(question, vec![error.message]),
            None => {
                return Confirm::notice(
                    question,
                    vec!["Non è stato possibile leggere chi usa l'IVR: riprova.".to_string()],
                );
            }
        };
        delete_confirm(DeleteInfo {
            question,
            description: DELETE_DESCRIPTION,
            subject: "l'IVR",
            inbound: detail.used_by,
            outbound: Vec::new(),
            hidden: 0,
            blocked_description: Some(BLOCKED_DESCRIPTION),
            warning: None,
            op: Op::IvrDelete {
                name: key.to_string(),
            },
            done: format!("IVR {key} eliminato"),
        })
    }

    fn new_fetch() -> Option<Op> {
        Some(Op::IvrOptions)
    }

    fn new_form(fetched: Option<Value>) -> Result<FormOverlay, ManageError> {
        let choices = fetched.map(decode).transpose()?.unwrap_or_default();
        Ok(main_overlay(empty_form(), true, choices))
    }

    /// I dati si rileggono: l'elenco ha solo il riepilogo.
    fn edit_fetch(key: &str) -> Vec<Op> {
        vec![Self::detail_op(key), Op::IvrOptions]
    }

    fn edit_form(_row: &CallAppRow, fetched: Vec<Value>) -> Result<FormOverlay, ManageError> {
        let mut fetched = fetched.into_iter();
        let detail: Option<IvrDetail> = fetched.next().map(decode).transpose()?.flatten();
        let Some(detail) = detail else {
            return Err(ManageError::general(NOT_FOUND));
        };
        let choices = fetched.next().map(decode).transpose()?.unwrap_or_default();
        Ok(main_overlay(detail.form, false, choices))
    }
}

fn option_keys(form: &IvrForm) -> Vec<String> {
    form.options.iter().map(|o| o.key.clone()).collect()
}

/// L'IVR con l'opzione del modulo al suo posto (o in fondo).
fn with_option(base: &IvrForm, index: Option<usize>, form: &Form) -> Result<IvrForm, ManageError> {
    let option = IvrOptionForm {
        key: form.value("options").to_string(),
        destination: read_slot(form, &OPTION)?,
    };
    let mut next = base.clone();
    match index.and_then(|index| next.options.get_mut(index)) {
        Some(old) => *old = option,
        None => next.options.push(option),
    }
    if !ivr_duplicate_keys(&option_keys(&next)).is_empty() {
        return Err(ManageError::at("options", DUPLICATE_IVR_KEY));
    }
    let external = next
        .options
        .iter()
        .any(|option| is_external(&option.destination))
        || is_external(&next.no_input)
        || is_external(&next.invalid);
    next.external_class = read_class(form, external)?;
    Ok(next)
}

fn main_values(base: &IvrForm, creating: bool, form: &Form) -> Result<IvrForm, ManageError> {
    let no_input = read_slot(form, &NO_INPUT)?;
    let invalid = read_slot(form, &INVALID)?;
    let external = is_external(&no_input)
        || is_external(&invalid)
        || base
            .options
            .iter()
            .any(|option| is_external(&option.destination));
    Ok(IvrForm {
        name: if creating {
            form.value("name").trim().to_string()
        } else {
            base.name.clone()
        },
        number: form.value("number").trim().to_string(),
        greeting: form.value("greeting").trim().to_string(),
        options: base.options.clone(),
        timeout_s: number(form, "timeout_s")?,
        timeout_repeats: number(form, "timeout_repeats")?,
        no_input,
        invalid_sound: form.value("invalid_sound").trim().to_string(),
        invalid_attempts: number(form, "invalid_attempts")?,
        invalid,
        direct_dial: form.value("direct_dial") == "true",
        external_class: read_class(form, external)?,
    })
}

/// Operazione di un modulo della sezione.
pub fn op(save: &IvrSave, form: &Form) -> Result<Op, ManageError> {
    Ok(match save {
        IvrSave::Main { creating, base } => {
            save_op(*creating, &main_values(base, *creating, form)?)
        }
        IvrSave::Option { base, index, .. } => save_op(false, &with_option(base, *index, form)?),
    })
}

pub fn done(save: &IvrSave, form: &Form) -> String {
    match save {
        IvrSave::Main { creating: true, .. } => {
            format!("IVR {} creato", form.value("name").trim())
        }
        IvrSave::Main { base, .. } => format!("IVR {}: modifiche salvate", base.name),
        IvrSave::Option { base, .. } => format!("IVR {}: opzione salvata", base.name),
    }
}

/// Avviso dei tasti che sono l'inizio di un interno, con la composizione
/// diretta.
pub fn preview(save: &IvrSave, form: &Form) -> Vec<String> {
    let IvrSave::Option {
        base,
        index,
        extensions,
    } = save
    else {
        return Vec::new();
    };
    let mut keys = option_keys(base);
    let key = form.value("options").to_string();
    match index.and_then(|index| keys.get_mut(index)) {
        Some(old) => *old = key,
        None => keys.push(key),
    }
    let warnings = ivr_digit_overlaps(&keys, extensions, base.direct_dial);
    if warnings.is_empty() {
        return Vec::new();
    }
    vec![format!(
        "{}: l'IVR aspetterà le cifre successive prima di decidere.",
        warnings.join("; ")
    )]
}
