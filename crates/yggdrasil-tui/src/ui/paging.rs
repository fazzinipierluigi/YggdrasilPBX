//! Sezione Paging del tenant: elenco dei gruppi, dettaglio con i membri,
//! creazione, modifica ed eliminazione, come le pagine `/{t}/admin/paging`.
//! Si vede con `Paging: Elenco` e si gestisce con `Paging: Scrittura`.
//!
//! I membri si scelgono dall'elenco degli interni; chi non ha
//! `Extensions: Elenco` li scrive separati da virgole.

use ratatui::text::Line;
use serde_json::Value;

use yggdrasil_ui::call_apps::{
    AUTO_ANSWERS, CALL_APP_NAME_HINT as NAME_HINT, PAGE_DEFAULT_SECONDS, PAGE_MODES,
    PAGING_CLASSES_DESCRIPTION as CLASSES_DESCRIPTION,
    PAGING_DELETE_DESCRIPTION as DELETE_DESCRIPTION,
    PAGING_MEMBERS_DESCRIPTION as MEMBERS_DESCRIPTION, PAGING_NUMBER_HINT as NUMBER_HINT,
    PAGING_SECONDS_HINT as SECONDS_HINT, PAGING_SKIP_BUSY_HINT as SKIP_BUSY_HINT,
    auto_answer_label, page_form_errors, page_mode_label,
};
use yggdrasil_ui::pages::ivrs::visible_call_apps;
use yggdrasil_ui::pages::manage::Sort;
use yggdrasil_ui::pages::queues::MEMBER_MISSING;
use yggdrasil_ui::server::{
    AccessLevel, CallAppRow, DestinationOption, ManageError, NOT_FOUND, PageGroupChoices,
    PageGroupForm, Permissions, join_members, parse_members,
};

use crate::protocol::Op;
use crate::ui::app::{Ctx, FormOverlay, Submit, decode};
use crate::ui::confirm::Confirm;
use crate::ui::destination::{dash, payload, toggle_field};
use crate::ui::form::{Field, FieldKind, Form};
use crate::ui::layout::muted_style;
use crate::ui::manage::{DeleteInfo, Kind, Save, delete_confirm, fit, form_overlay, heading, item};
use crate::ui::shell::Section;

#[derive(Debug, Clone)]
pub struct Paging;

const MEMBERS_FIELD_HINT: &str =
    "Scrivi per filtrare l'elenco, ←→ per scorrerlo, Spazio per scegliere o togliere.";
const MEMBERS_TEXT_HINT: &str = "Numeri degli interni separati da virgole.";

fn empty_form() -> PageGroupForm {
    PageGroupForm {
        name: String::new(),
        number: String::new(),
        members: Vec::new(),
        mode: "one_way".to_string(),
        skip_busy: true,
        auto_answer: "auto".to_string(),
        max_seconds: PAGE_DEFAULT_SECONDS,
        allowed_classes: Vec::new(),
    }
}

/// Scelta multipla fra `options`, più i valori scelti che non esistono più
/// (segnati come la web).
fn multi_field(
    name: &'static str,
    label: &str,
    options: Vec<(String, String)>,
    chosen: &[String],
    missing: &str,
    hint: String,
) -> Field {
    let mut options = options;
    for value in chosen {
        if !options.iter().any(|(key, _)| key == value) {
            options.push((value.clone(), format!("{value} · {missing}")));
        }
    }
    Field::multi(name, label, options)
        .with_chosen(chosen.to_vec())
        .hint(hint)
}

fn members_field(extensions: Option<&[DestinationOption]>, chosen: &[String]) -> Field {
    let label = "Membri";
    let Some(extensions) = extensions else {
        return Field::text("members", label)
            .with_value(join_members(chosen).replace(',', ", "))
            .hint(format!("{MEMBERS_DESCRIPTION} {MEMBERS_TEXT_HINT}"));
    };
    multi_field(
        "members",
        label,
        extensions
            .iter()
            .map(|option| (option.number.clone(), option.label()))
            .collect(),
        chosen,
        MEMBER_MISSING,
        format!("{MEMBERS_DESCRIPTION} {MEMBERS_FIELD_HINT}"),
    )
}

fn overlay(form: PageGroupForm, creating: bool, choices: PageGroupChoices) -> FormOverlay {
    let mut fields = Vec::new();
    if creating {
        fields.push(Field::text("name", "Nome").max_chars(64).hint(NAME_HINT));
    }
    fields.push(
        Field::text("number", "Numero del gruppo")
            .with_value(form.number.clone())
            .max_chars(64)
            .hint(NUMBER_HINT),
    );
    fields.push(
        Field::select(
            "mode",
            "Modalità",
            PAGE_MODES
                .iter()
                .map(|mode| ((*mode).to_string(), page_mode_label(mode).to_string()))
                .collect(),
        )
        .with_value(form.mode.clone()),
    );
    fields.push(
        Field::select(
            "auto_answer",
            "Risposta automatica",
            AUTO_ANSWERS
                .iter()
                .map(|answer| ((*answer).to_string(), auto_answer_label(answer).to_string()))
                .collect(),
        )
        .with_value(form.auto_answer.clone()),
    );
    fields.push(
        Field::text("max_seconds", "Durata massima (secondi)")
            .with_value(form.max_seconds.to_string())
            .max_chars(4)
            .hint(SECONDS_HINT),
    );
    fields.push(toggle_field(
        "skip_busy",
        "Salta chi è già in chiamata",
        form.skip_busy,
        SKIP_BUSY_HINT,
    ));
    fields.push(members_field(choices.extensions.as_deref(), &form.members));
    fields.push(multi_field(
        "allowed_classes",
        "Classi che possono chiamare",
        choices
            .classes
            .iter()
            .map(|class| (class.clone(), class.clone()))
            .collect(),
        &form.allowed_classes,
        "classe inesistente",
        format!("{CLASSES_DESCRIPTION} {MEMBERS_FIELD_HINT}"),
    ));
    let title = if creating {
        "Nuovo gruppo di paging".to_string()
    } else {
        format!("Modifica gruppo {}", form.name)
    };
    let save = if creating {
        Save::Create
    } else {
        Save::Update(form.name)
    };
    form_overlay(
        Vec::new(),
        Form::new(&title, fields),
        Submit::PageGroup(save),
    )
}

impl Kind for Paging {
    type List = Vec<CallAppRow>;
    type Row = CallAppRow;
    type Detail = PageGroupForm;
    type Extra = ();

    const SECTION: Section = Section::Paging;
    const DETAIL_LEVEL: AccessLevel = AccessLevel::Elenco;
    const NOUN: (&'static str, &'static str) = ("gruppo", "gruppi");
    const EMPTY_TITLE: &'static str = "Nessun gruppo di paging";
    const EMPTY_WRITE: &'static str =
        "Crea il primo gruppo (tasto n): un numero che fa parlare dagli altoparlanti dei telefoni.";
    const EMPTY_READ: &'static str =
        "Non ci sono ancora gruppi di paging. Chiedi a un amministratore di crearli.";

    fn level(permissions: &Permissions) -> AccessLevel {
        permissions.paging
    }

    fn list_op() -> Op {
        Op::PageGroupsList
    }

    fn detail_op(key: &str) -> Op {
        Op::PageGroupGet {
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
        format!("Gruppo di paging {key}")
    }

    fn detail_lines(detail: &PageGroupForm, _ctx: &Ctx) -> Vec<Line<'static>> {
        let mut lines = vec![
            item("Numero del gruppo", dash(&detail.number)),
            item("Modalità", page_mode_label(&detail.mode)),
            item(
                "Risposta automatica",
                auto_answer_label(&detail.auto_answer),
            ),
            item("Durata massima", format!("{} secondi", detail.max_seconds)),
            item(
                "Salta chi è in chiamata",
                if detail.skip_busy { "sì" } else { "no" },
            ),
            item(
                "Classi che possono chiamare",
                if detail.allowed_classes.is_empty() {
                    "tutti gli interni".to_string()
                } else {
                    detail.allowed_classes.join(", ")
                },
            ),
            Line::raw(""),
            heading(&format!("Membri ({})", detail.members.len())),
            Line::styled(MEMBERS_DESCRIPTION, muted_style()),
        ];
        lines.extend(
            detail
                .members
                .iter()
                .map(|member| Line::raw(format!("  • {member}"))),
        );
        lines
    }

    fn delete_confirm(key: &str, _blockers: Option<Value>) -> Confirm {
        delete_confirm(DeleteInfo {
            question: format!("Eliminare il gruppo di paging {key}?"),
            description: DELETE_DESCRIPTION,
            subject: "il gruppo",
            inbound: Vec::new(),
            outbound: Vec::new(),
            hidden: 0,
            blocked_description: None,
            warning: None,
            op: Op::PageGroupDelete {
                name: key.to_string(),
            },
            done: format!("Gruppo di paging {key} eliminato"),
        })
    }

    fn new_fetch() -> Option<Op> {
        Some(Op::PageGroupOptions)
    }

    fn new_form(fetched: Option<Value>) -> Result<FormOverlay, ManageError> {
        let choices = fetched.map(decode).transpose()?.unwrap_or_default();
        Ok(overlay(empty_form(), true, choices))
    }

    /// I dati si rileggono: l'elenco ha solo il riepilogo.
    fn edit_fetch(key: &str) -> Vec<Op> {
        vec![Self::detail_op(key), Op::PageGroupOptions]
    }

    fn edit_form(_row: &CallAppRow, fetched: Vec<Value>) -> Result<FormOverlay, ManageError> {
        let mut fetched = fetched.into_iter();
        let detail: Option<PageGroupForm> = fetched.next().map(decode).transpose()?.flatten();
        let Some(detail) = detail else {
            return Err(ManageError::general(NOT_FOUND));
        };
        let choices = fetched.next().map(decode).transpose()?.unwrap_or_default();
        Ok(overlay(detail, false, choices))
    }
}

/// Operazione del modulo di un gruppo.
pub fn op(save: &Save, form: &Form) -> Result<Op, ManageError> {
    let members = match form.field("members").map(|field| &field.kind) {
        Some(FieldKind::Multi(_)) => form.chosen("members"),
        _ => parse_members(form.value("members")),
    };
    // Vuoto o non valido vale 0: la validazione condivisa con la web dà il
    // messaggio giusto sul campo.
    let max_seconds = form.value("max_seconds").trim().parse().unwrap_or(0);
    if let Some((field, message)) = page_form_errors(members.len(), max_seconds)
        .into_iter()
        .next()
    {
        return Err(ManageError::at(field, message));
    }
    let (creating, name) = match save {
        Save::Create => (true, form.value("name").trim().to_string()),
        Save::Update(name) => (false, name.clone()),
    };
    let values = PageGroupForm {
        name,
        number: form.value("number").trim().to_string(),
        members,
        mode: form.value("mode").to_string(),
        skip_busy: form.value("skip_busy") == "true",
        auto_answer: form.value("auto_answer").to_string(),
        max_seconds,
        allowed_classes: form.chosen("allowed_classes"),
    };
    Ok(Op::PageGroupSave {
        creating,
        payload: payload(&values),
    })
}

pub fn done(save: &Save, form: &Form) -> String {
    match save {
        Save::Create => format!("Gruppo di paging {} creato", form.value("name").trim()),
        Save::Update(name) => format!("Gruppo di paging {name}: modifiche salvate"),
    }
}
