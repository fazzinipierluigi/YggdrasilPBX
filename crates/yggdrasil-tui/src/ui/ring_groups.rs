//! Sezione Ring group del tenant: elenco, dettaglio con i membri, chi lo usa
//! e le uscite esterne rifiutate, creazione, modifica ed eliminazione
//! (bloccata se è in uso), come le pagine `/{t}/admin/ring-groups`. Si vede
//! con `RingGroups: Elenco` e si gestisce con `RingGroups: Scrittura`.
//!
//! Nel dettaglio ↑↓ sceglie un membro: `n` ne aggiunge uno, `m` modifica
//! quello scelto e `x` lo toglie. Ogni modifica salva il gruppo intero con
//! `ring_group_save`, come il pulsante «Salva» della web.

use crossterm::event::{KeyCode, KeyEvent};
use ratatui::text::Line;
use serde_json::Value;

use yggdrasil_ui::call_apps::{
    CALL_APP_NAME_HINT as NAME_HINT, DestinationContext, RING_CONFIRM_HINT as CONFIRM_HINT,
    RING_DELETE_DESCRIPTION as DELETE_DESCRIPTION, RING_MEMBERS_DESCRIPTION as MEMBERS_DESCRIPTION,
    RING_NUMBER_HINT as NUMBER_HINT, RING_STRATEGIES as STRATEGIES, RING_TIME_HINT as RING_HINT,
    ring_strategy_label,
};
use yggdrasil_ui::pages::ivrs::visible_call_apps;
use yggdrasil_ui::pages::manage::Sort;
use yggdrasil_ui::server::{
    AccessLevel, CallAppRow, DestinationChoices, DestinationType, ManageError, NOT_FOUND,
    Permissions, RingGroupDetail, RingGroupForm, RingMemberForm, RuleDestination,
};

use crate::protocol::Op;
use crate::ui::app::{Ctx, Effects, FormOverlay, Notice, Overlay, Submit, decode};
use crate::ui::confirm::{Confirm, Then};
use crate::ui::destination::{
    Editor, ITEM_CHANGED, Slot, class_field, dash, is_external, number, payload, read_class,
    read_slot, refused_lines, slot_fields, summary, toggle_field, used_by_lines,
};
use crate::ui::form::{Field, Form};
use crate::ui::layout::{KeyHint, muted_style};
use crate::ui::manage::{
    DeleteInfo, DetailKey, Kind, Opened, delete_confirm, fit, form_overlay, heading, item,
};
use crate::ui::shell::Section;

#[derive(Debug, Clone)]
pub struct RingGroups;

const BLOCKED_DESCRIPTION: &str = "Il ring group è in uso: togli prima questi riferimenti.";

const NO_ANSWER: Slot = Slot {
    kind: "no_answer",
    target: "no_answer_target",
    priority: "no_answer_priority",
    greeting: Some("no_answer_greeting"),
    label: "Se nessuno risponde",
    context: Some(DestinationContext::RingGroup),
    optional: false,
};
const MEMBER: Slot = Slot {
    kind: "member_kind",
    target: "members",
    priority: "member_priority",
    greeting: Some("member_greeting"),
    label: "Tipo di membro",
    context: None,
    optional: false,
};

/// Che cosa salva un modulo della sezione.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RingSave {
    /// Dati del gruppo; alla creazione anche il primo membro.
    Main {
        creating: bool,
        base: Box<RingGroupForm>,
    },
    /// Un membro: `index` quello modificato, `None` uno nuovo in fondo.
    Member {
        base: Box<RingGroupForm>,
        index: Option<usize>,
    },
}

fn empty_form() -> RingGroupForm {
    RingGroupForm {
        name: String::new(),
        number: String::new(),
        strategy: "all".to_string(),
        members: Vec::new(),
        ring_s: 20,
        no_answer: RuleDestination::new(DestinationType::Hangup, ""),
        cid_prefix: String::new(),
        confirm_external: false,
        external_class: String::new(),
    }
}

fn member_destination(member: Option<&RingMemberForm>) -> RuleDestination {
    match member {
        Some(member) if member.external => {
            RuleDestination::new(DestinationType::External, &member.number)
        }
        Some(member) => RuleDestination::new(DestinationType::Extension, &member.number),
        None => RuleDestination::new(DestinationType::Extension, ""),
    }
}

fn read_member(form: &Form) -> Result<RingMemberForm, ManageError> {
    let destination = read_slot(form, &MEMBER)?;
    Ok(RingMemberForm {
        external: is_external(&destination),
        number: destination.number,
    })
}

fn has_external(form: &RingGroupForm) -> bool {
    is_external(&form.no_answer) || form.members.iter().any(|member| member.external)
}

fn main_overlay(form: RingGroupForm, creating: bool, choices: DestinationChoices) -> FormOverlay {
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
    fields.push(
        Field::select(
            "strategy",
            "Strategia",
            STRATEGIES
                .iter()
                .map(|value| ((*value).to_string(), ring_strategy_label(value).to_string()))
                .collect(),
        )
        .with_value(form.strategy.clone()),
    );
    fields.push(
        Field::text("ring_s", "Squillo (secondi)")
            .with_value(form.ring_s.to_string())
            .max_chars(3)
            .hint(RING_HINT),
    );
    fields.push(
        Field::text("cid_prefix", "Prefisso del chiamante")
            .with_value(form.cid_prefix.clone())
            .max_chars(32),
    );
    fields.push(toggle_field(
        "confirm_external",
        "Conferma sugli esterni",
        form.confirm_external,
        CONFIRM_HINT,
    ));
    let mut slots = Vec::new();
    if creating {
        let first = member_destination(None);
        fields.extend(slot_fields(&MEMBER, &first, &choices));
        slots.push((MEMBER, first));
    }
    fields.extend(slot_fields(&NO_ANSWER, &form.no_answer, &choices));
    slots.push((NO_ANSWER, form.no_answer.clone()));
    fields.push(class_field(&form.external_class, &choices.classes));
    let title = if creating {
        "Nuovo ring group".to_string()
    } else {
        format!("Modifica ring group {}", form.name)
    };
    let mut overlay = form_overlay(
        Vec::new(),
        Form::new(&title, fields),
        Submit::RingGroup(RingSave::Main {
            creating,
            base: Box::new(form),
        }),
    );
    overlay.editor = Some(Box::new(Editor::new(choices, slots)));
    overlay
}

fn member_overlay(
    base: &RingGroupForm,
    index: Option<usize>,
    choices: DestinationChoices,
) -> Overlay {
    let current = member_destination(index.and_then(|index| base.members.get(index)));
    let mut fields = slot_fields(&MEMBER, &current, &choices);
    fields.push(class_field(&base.external_class, &choices.classes));
    let title = match index {
        Some(index) => format!("Membro {} del ring group {}", index + 1, base.name),
        None => format!("Nuovo membro del ring group {}", base.name),
    };
    let mut overlay = form_overlay(
        vec![MEMBERS_DESCRIPTION.to_string()],
        Form::new(&title, fields),
        Submit::RingGroup(RingSave::Member {
            base: Box::new(base.clone()),
            index,
        }),
    );
    overlay.editor = Some(Box::new(Editor::new(choices, vec![(MEMBER, current)])));
    Overlay::Form(overlay)
}

fn save_op(creating: bool, form: &RingGroupForm) -> Op {
    Op::RingGroupSave {
        creating,
        payload: payload(form),
    }
}

fn member_text(member: &RingMemberForm) -> String {
    if member.external {
        format!("Numero esterno {}", member.number)
    } else {
        format!("Interno {}", member.number)
    }
}

impl Kind for RingGroups {
    type List = Vec<CallAppRow>;
    type Row = CallAppRow;
    type Detail = RingGroupDetail;
    type Extra = ();

    const SECTION: Section = Section::RingGroups;
    const DETAIL_LEVEL: AccessLevel = AccessLevel::Elenco;
    const REREAD_AFTER_FORM: bool = true;
    const NOUN: (&'static str, &'static str) = ("ring group", "ring group");
    const EMPTY_TITLE: &'static str = "Nessun ring group";
    const EMPTY_WRITE: &'static str =
        "Crea il primo ring group (tasto n): più telefoni squillano per la stessa chiamata.";
    const EMPTY_READ: &'static str =
        "Non ci sono ancora ring group. Chiedi a un amministratore di crearli.";

    fn level(permissions: &Permissions) -> AccessLevel {
        permissions.ring_groups
    }

    fn list_op() -> Op {
        Op::RingGroupsList
    }

    fn detail_op(key: &str) -> Op {
        Op::RingGroupGet {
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
        format!("Ring group {key}")
    }

    fn detail_lines(detail: &RingGroupDetail, _ctx: &Ctx) -> Vec<Line<'static>> {
        let form = &detail.form;
        let mut lines = vec![item("Numero", dash(&form.number))];
        lines.push(item("Strategia", ring_strategy_label(&form.strategy)));
        lines.push(item("Squillo", format!("{} secondi", form.ring_s)));
        lines.push(item("Se nessuno risponde", summary(&form.no_answer)));
        lines.push(item("Prefisso del chiamante", dash(&form.cid_prefix)));
        lines.push(item(
            "Conferma sugli esterni",
            if form.confirm_external { "sì" } else { "no" },
        ));
        lines.push(item("Classe uscite esterne", dash(&form.external_class)));
        lines.extend(used_by_lines(&detail.used_by));
        lines.push(Line::raw(""));
        // Vicino agli elementi: con uno scelto il dettaglio mostra il fondo.
        lines.extend(refused_lines(&detail.refused));
        lines.push(heading(&format!("Membri ({})", form.members.len())));
        lines.push(Line::styled(MEMBERS_DESCRIPTION, muted_style()));
        lines
    }

    fn items(opened: &Opened<Self>) -> Vec<Line<'static>> {
        opened
            .detail
            .form
            .members
            .iter()
            .map(|member| Line::raw(member_text(member)))
            .collect()
    }

    /// Prima di ogni modifica di un membro si rilegge il gruppo: si salva
    /// intero, e la copia aperta può essere vecchia.
    fn detail_key(key: KeyEvent, opened: &Opened<Self>) -> Option<DetailKey> {
        match (key.code, opened.cursor) {
            (KeyCode::Char('n'), _)
            | (KeyCode::Char('m'), Some(_))
            | (KeyCode::Char('x'), Some(_)) => Some(DetailKey::Fetch {
                code: key.code,
                ops: vec![Self::detail_op(opened.key), Op::RingGroupOptions],
            }),
            _ => None,
        }
    }

    fn detail_hints(opened: &Opened<Self>) -> Vec<KeyHint> {
        let mut hints = vec![("n", "nuovo membro")];
        if opened.cursor.is_some() {
            hints.push(("m", "modifica membro"));
            hints.push(("x", "togli membro"));
        }
        hints
    }

    fn detail_fetched(code: KeyCode, opened: &Opened<Self>, fetched: Vec<Value>) -> Effects {
        let mut fetched = fetched.into_iter();
        let fresh = fetched
            .next()
            .map(decode::<Option<RingGroupDetail>>)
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
            return Effects::overlay(member_overlay(&fresh, None, choices));
        }
        // Il membro scelto, ritrovato nel gruppo appena letto.
        let chosen = opened
            .cursor
            .and_then(|index| opened.detail.form.members.get(index));
        let Some(index) = chosen.and_then(|old| fresh.members.iter().position(|m| m == old)) else {
            return Effects::notice(Notice::error(ITEM_CHANGED));
        };
        if code == KeyCode::Char('m') {
            return Effects::overlay(member_overlay(&fresh, Some(index), choices));
        }
        let member = fresh.members[index].clone();
        let mut rest = fresh.clone();
        rest.members.remove(index);
        Effects::overlay(Overlay::Confirm(Confirm::new(
            format!("Togliere il membro dal ring group {}?", fresh.name),
            vec![member_text(&member)],
            "togli",
            Then::Call {
                op: Box::new(save_op(false, &rest)),
                done: format!("Membro tolto dal ring group {}", fresh.name),
            },
        )))
    }

    fn blockers_op(key: &str) -> Option<Op> {
        Some(Self::detail_op(key))
    }

    fn delete_confirm(key: &str, blockers: Option<Value>) -> Confirm {
        let question = format!("Eliminare il ring group {key}?");
        let detail = match blockers.map(decode::<Option<RingGroupDetail>>) {
            Some(Ok(Some(detail))) => detail,
            Some(Ok(None)) => {
                return Confirm::notice(
                    question,
                    vec![format!("Il ring group {key} non esiste più.")],
                );
            }
            Some(Err(error)) => return Confirm::notice(question, vec![error.message]),
            None => {
                return Confirm::notice(
                    question,
                    vec!["Non è stato possibile leggere chi usa il ring group: riprova.".into()],
                );
            }
        };
        delete_confirm(DeleteInfo {
            question,
            description: DELETE_DESCRIPTION,
            subject: "il ring group",
            inbound: detail.used_by,
            outbound: Vec::new(),
            hidden: 0,
            blocked_description: Some(BLOCKED_DESCRIPTION),
            warning: None,
            op: Op::RingGroupDelete {
                name: key.to_string(),
            },
            done: format!("Ring group {key} eliminato"),
        })
    }

    fn new_fetch() -> Option<Op> {
        Some(Op::RingGroupOptions)
    }

    fn new_form(fetched: Option<Value>) -> Result<FormOverlay, ManageError> {
        let choices = fetched.map(decode).transpose()?.unwrap_or_default();
        Ok(main_overlay(empty_form(), true, choices))
    }

    /// I dati si rileggono: l'elenco ha solo il riepilogo.
    fn edit_fetch(key: &str) -> Vec<Op> {
        vec![Self::detail_op(key), Op::RingGroupOptions]
    }

    fn edit_form(_row: &CallAppRow, fetched: Vec<Value>) -> Result<FormOverlay, ManageError> {
        let mut fetched = fetched.into_iter();
        let detail: Option<RingGroupDetail> = fetched.next().map(decode).transpose()?.flatten();
        let Some(detail) = detail else {
            return Err(ManageError::general(NOT_FOUND));
        };
        let choices = fetched.next().map(decode).transpose()?.unwrap_or_default();
        Ok(main_overlay(detail.form, false, choices))
    }
}

fn main_values(
    base: &RingGroupForm,
    creating: bool,
    form: &Form,
) -> Result<RingGroupForm, ManageError> {
    let mut members = base.members.clone();
    if creating {
        members.push(read_member(form)?);
    }
    let mut next = RingGroupForm {
        name: if creating {
            form.value("name").trim().to_string()
        } else {
            base.name.clone()
        },
        number: form.value("number").trim().to_string(),
        strategy: form.value("strategy").to_string(),
        members,
        ring_s: number(form, "ring_s")?,
        no_answer: read_slot(form, &NO_ANSWER)?,
        cid_prefix: form.value("cid_prefix").to_string(),
        confirm_external: form.value("confirm_external") == "true",
        external_class: String::new(),
    };
    next.external_class = read_class(form, has_external(&next))?;
    Ok(next)
}

fn with_member(
    base: &RingGroupForm,
    index: Option<usize>,
    form: &Form,
) -> Result<RingGroupForm, ManageError> {
    let member = read_member(form)?;
    let mut next = base.clone();
    match index.and_then(|index| next.members.get_mut(index)) {
        Some(old) => *old = member,
        None => next.members.push(member),
    }
    next.external_class = read_class(form, has_external(&next))?;
    Ok(next)
}

/// Operazione di un modulo della sezione.
pub fn op(save: &RingSave, form: &Form) -> Result<Op, ManageError> {
    Ok(match save {
        RingSave::Main { creating, base } => {
            save_op(*creating, &main_values(base, *creating, form)?)
        }
        RingSave::Member { base, index } => save_op(false, &with_member(base, *index, form)?),
    })
}

pub fn done(save: &RingSave, form: &Form) -> String {
    match save {
        RingSave::Main { creating: true, .. } => {
            format!("Ring group {} creato", form.value("name").trim())
        }
        RingSave::Main { base, .. } => format!("Ring group {}: modifiche salvate", base.name),
        RingSave::Member { base, .. } => format!("Ring group {}: membro salvato", base.name),
    }
}
