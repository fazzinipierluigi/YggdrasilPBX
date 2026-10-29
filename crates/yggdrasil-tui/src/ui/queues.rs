//! Sezione Code del tenant: elenco, dettaglio con i membri, creazione e
//! modifica (strategia con la sua descrizione, membri a scelta multipla
//! con ricerca) ed eliminazione, come le pagine `/{t}/admin/queues`.

use ratatui::text::Line;
use serde_json::Value;

use yggdrasil_ui::pages::manage::Sort;
use yggdrasil_ui::pages::queues::{
    DELETE_DESCRIPTION, NAME_HINT, NUMBER_HINT, members_preview, visible_queues,
};
use yggdrasil_ui::server::{
    AccessLevel, ManageError, MemberOption, Permissions, QueueDetail, QueueInput, QueueRow,
    QueueUsage, Strategy, join_members,
};

use crate::protocol::Op;
use crate::ui::app::{Ctx, FormOverlay, Submit, decode};
use crate::ui::confirm::Confirm;
use crate::ui::form::{Field, Form};
use crate::ui::manage::{DeleteInfo, Kind, Save, delete_confirm, fit, form_overlay, heading, item};
use crate::ui::shell::Section;

#[derive(Debug, Clone)]
pub struct Queues;

const MEMBERS_HINT: &str = "Gli interni che squillano per le chiamate della coda. Scrivi per filtrare l'elenco, ←→ per scorrerlo, Spazio per scegliere o togliere.";

/// Campo della strategia: scelte con la descrizione di ciascuna.
fn strategy_field(value: Strategy) -> Field {
    Field::select(
        "strategy",
        "Strategia",
        Strategy::ALL
            .iter()
            .map(|s| (s.value().to_string(), s.label().to_string()))
            .collect(),
    )
    .with_value(value.value())
    .option_hints(
        Strategy::ALL
            .iter()
            .map(|s| (s.value().to_string(), s.description().to_string()))
            .collect(),
    )
}

/// Campo dei membri: gli interni del tenant più i membri attuali che non
/// esistono più (segnati come la web).
fn members_field(options: &[MemberOption], chosen: &[String]) -> Field {
    let mut choices: Vec<(String, String)> = options
        .iter()
        .map(|option| {
            let label = if option.display_name.is_empty() {
                option.number.clone()
            } else {
                format!("{} · {}", option.number, option.display_name)
            };
            (option.number.clone(), label)
        })
        .collect();
    for number in chosen {
        if !options.iter().any(|option| option.number == *number) {
            choices.push((number.clone(), format!("{number} · interno inesistente")));
        }
    }
    Field::multi("members", "Membri", choices)
        .with_chosen(chosen.to_vec())
        .hint(MEMBERS_HINT)
}

impl Kind for Queues {
    type List = Vec<QueueRow>;
    type Row = QueueRow;
    type Detail = QueueDetail;

    const SECTION: Section = Section::Queues;
    const NOUN: (&'static str, &'static str) = ("coda", "code");
    const EMPTY_TITLE: &'static str = "Nessuna coda";
    const EMPTY_WRITE: &'static str =
        "Crea la prima coda (tasto n) e scegli quali interni ne fanno parte.";
    const EMPTY_READ: &'static str =
        "Non ci sono ancora code. Chiedi a un amministratore di crearle.";

    fn level(permissions: &Permissions) -> AccessLevel {
        permissions.queues
    }

    fn list_op() -> Op {
        Op::QueuesList
    }

    fn detail_op(key: &str) -> Op {
        Op::QueueGet {
            number: key.to_string(),
        }
    }

    fn rows(list: &Vec<QueueRow>) -> &[QueueRow] {
        list
    }

    fn visible(list: &Vec<QueueRow>, query: &str) -> Vec<QueueRow> {
        visible_queues(list, query, Sort::from_query(None))
    }

    fn key(row: &QueueRow) -> &str {
        &row.number
    }

    fn header(_list: &Vec<QueueRow>) -> String {
        format!(
            "{} {} {} {}",
            fit("Numero", 8),
            fit("Nome", 15),
            fit("Strategia", 15),
            "Membri"
        )
    }

    fn row_line(row: &QueueRow, _list: &Vec<QueueRow>) -> Line<'static> {
        Line::raw(format!(
            "{} {} {} {}",
            fit(&row.number, 8),
            fit(&row.display_name, 15),
            fit(row.strategy.label(), 15),
            fit(&members_preview(&row.members), 20),
        ))
    }

    fn detail_title(key: &str) -> String {
        format!("Coda {key}")
    }

    fn detail_lines(detail: &QueueDetail, _ctx: &Ctx) -> Vec<Line<'static>> {
        let mut lines = vec![
            item("Numero", detail.number.clone()),
            item("Nome", detail.display_name.clone()),
            item("Strategia", detail.strategy.label()),
            Line::raw(format!("  {}", detail.strategy.description())),
            Line::raw(""),
            heading(&format!("Membri ({})", detail.members.len())),
        ];
        if detail.members.is_empty() {
            lines.push(Line::raw("  Nessun membro"));
        }
        for member in &detail.members {
            let text = match (&member.display_name, detail.names_visible) {
                (Some(name), _) if !name.is_empty() => format!("{} · {name}", member.number),
                (None, true) => format!("{} · interno inesistente", member.number),
                _ => member.number.clone(),
            };
            lines.push(Line::raw(format!("  • {text}")));
        }
        lines
    }

    fn blockers_op(key: &str) -> Option<Op> {
        Some(Op::QueueBlockers {
            number: key.to_string(),
        })
    }

    fn delete_confirm(key: &str, blockers: Option<Value>) -> Confirm {
        let usage: QueueUsage = blockers
            .and_then(|value| decode(value).ok())
            .unwrap_or_default();
        delete_confirm(DeleteInfo {
            question: format!("Eliminare la coda {key}?"),
            description: DELETE_DESCRIPTION,
            subject: "la coda",
            inbound: usage.routes,
            outbound: Vec::new(),
            hidden: usage.hidden_routes,
            blocked_description: None,
            warning: None,
            op: Op::QueueDelete {
                number: key.to_string(),
            },
            done: format!("Coda {key} eliminata"),
        })
    }

    fn new_fetch() -> Option<Op> {
        Some(Op::QueueMemberOptions)
    }

    fn new_form(fetched: Option<Value>) -> Result<FormOverlay, ManageError> {
        let options: Vec<MemberOption> = fetched.map(decode).transpose()?.unwrap_or_default();
        Ok(form_overlay(
            Vec::new(),
            Form::new(
                "Nuova coda",
                vec![
                    Field::text("number", "Numero")
                        .max_chars(64)
                        .hint(NUMBER_HINT),
                    Field::text("display_name", "Nome").hint(NAME_HINT),
                    strategy_field(Strategy::RingAll),
                    members_field(&options, &[]),
                ],
            ),
            Submit::Queue(Save::Create),
        ))
    }

    fn edit_fetch(_key: &str) -> Option<Op> {
        Some(Op::QueueMemberOptions)
    }

    fn edit_form(row: &QueueRow, fetched: Option<Value>) -> Result<FormOverlay, ManageError> {
        let options: Vec<MemberOption> = fetched.map(decode).transpose()?.unwrap_or_default();
        Ok(form_overlay(
            Vec::new(),
            Form::new(
                &format!("Modifica coda {}", row.number),
                vec![
                    Field::text("display_name", "Nome")
                        .with_value(row.display_name.clone())
                        .hint(NAME_HINT),
                    strategy_field(row.strategy),
                    members_field(&options, &row.members),
                ],
            ),
            Submit::Queue(Save::Update(row.number.clone())),
        ))
    }
}

/// Operazione del modulo di una coda.
pub fn op(save: &Save, form: &Form) -> Result<Op, ManageError> {
    let input = |number: String| QueueInput {
        number,
        display_name: form.value("display_name").trim().to_string(),
        strategy: form.value("strategy").to_string(),
        members: join_members(&form.chosen("members")),
    };
    Ok(match save {
        Save::Create => Op::QueueCreate {
            input: input(form.value("number").trim().to_string()),
        },
        Save::Update(number) => Op::QueueUpdate {
            input: input(number.clone()),
        },
    })
}

pub fn done(save: &Save, form: &Form) -> String {
    match save {
        Save::Create => format!("Coda {} creata", form.value("number").trim()),
        Save::Update(number) => format!("Coda {number}: modifiche salvate"),
    }
}
