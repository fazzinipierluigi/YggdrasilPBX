//! Sezione Orari del tenant: elenco con le regole a parole, dettaglio con
//! chi usa l'orario, l'anteprima dei prossimi giorni e le regole, creazione
//! (nome e descrizione), modifica della descrizione, «Crea festività
//! italiane» ed eliminazione (bloccata se l'orario è usato), come le pagine
//! `/{t}/admin/schedules`. Si vedono con `Routes: Elenco` (dettaglio
//! compreso) e si gestiscono con `Routes: Scrittura`.
//!
//! Nel dettaglio ↑↓ sceglie una regola: `n` ne aggiunge una, `m` modifica
//! quella scelta e `x` la toglie. Ogni modifica salva l'orario intero con
//! `schedule_update`, come il pulsante «Salva» della pagina web; campi,
//! testi e lettura delle regole sono quelli della web
//! (`yggdrasil_ui::routing`).

use crossterm::event::{KeyCode, KeyEvent};
use ratatui::text::Line;
use serde_json::Value;

use yggdrasil_ui::pages::manage::Sort;
use yggdrasil_ui::pages::route_rules::schedule_choices;
use yggdrasil_ui::pages::schedule_rules::RULES_HINT;
use yggdrasil_ui::pages::schedules::{
    DELETE_DESCRIPTION, DESCRIPTION_HINT, HOLIDAYS_HINT, NAME_HINT, preview_day_label,
    rules_summary, visible_schedules,
};
use yggdrasil_ui::routing::{
    EXCLUDE_LABEL, FIX_RULE_FIELDS, NO_SCHEDULE_REF, NO_SCHEDULE_RULES, NO_SCHEDULE_USERS,
    PREVIEW_DESCRIPTION, RULE_FIELD_TEXTS, RULE_SENTENCE_LABEL, RuleDraft, SCHEDULE_REF_HINT,
    SCHEDULE_REF_LABEL, schedule_rule_sentence, times_label, to_json,
};
use yggdrasil_ui::server::{
    AccessLevel, HOLIDAYS_NAME, ManageError, PREVIEW_DAYS, Permissions, PreviewDay, ScheduleDetail,
    ScheduleInput, ScheduleRow, ScheduleRule,
};

use crate::protocol::Op;
use crate::ui::app::{Ctx, Effects, FormOverlay, Overlay, Submit, decode};
use crate::ui::confirm::{Confirm, Then};
use crate::ui::form::{Field, Form};
use crate::ui::layout::{KeyHint, muted_style};
use crate::ui::manage::{
    DeleteInfo, DetailKey, Kind, Opened, clip, delete_confirm, fit, form_overlay, heading, item,
};
use crate::ui::shell::Section;

#[derive(Debug, Clone)]
pub struct Schedules;

/// Che cosa salva un modulo della sezione.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScheduleSave {
    /// Nuovo orario, senza regole.
    Create,
    /// Descrizione dell'orario `name`, con le sue regole invariate.
    Description {
        name: String,
        rules: Vec<ScheduleRule>,
    },
    /// Una regola dell'orario: `index` quella modificata, `None` una nuova
    /// in fondo; le altre restano come sono.
    Rule {
        name: String,
        description: String,
        rules: Vec<ScheduleRule>,
        index: Option<usize>,
    },
    /// «Crea festività italiane».
    Holidays,
}

/// Una regola nel dettaglio: "1. lun-ven · 09:00–18:00".
fn rule_line(index: usize, rule: &ScheduleRule) -> Line<'static> {
    Line::raw(format!("{}. {}", index + 1, schedule_rule_sentence(rule)))
}

/// Larghezza di una colonna dell'anteprima: due stanno nel contenuto a 80
/// colonne.
const PREVIEW_COLUMN: usize = 30;

/// Un giorno dell'anteprima per riga, "lun 16/11  09:00–18:00", o due per
/// riga se ci stanno.
fn preview_lines(days: &[PreviewDay]) -> Vec<Line<'static>> {
    let cells: Vec<String> = days
        .iter()
        .map(|day| {
            let ranges = if day.ranges.is_empty() {
                "—".to_string()
            } else {
                times_label(&day.ranges)
            };
            format!("{}  {ranges}", preview_day_label(day))
        })
        .collect();
    let narrow = cells
        .iter()
        .all(|cell| cell.chars().count() < PREVIEW_COLUMN);
    if !narrow {
        return cells
            .into_iter()
            .map(|cell| Line::raw(format!("  {cell}")))
            .collect();
    }
    cells
        .chunks(2)
        .map(|pair| match pair {
            [first, second] => Line::raw(format!("  {}{second}", fit(first, PREVIEW_COLUMN))),
            [only] => Line::raw(format!("  {only}")),
            _ => Line::raw(""),
        })
        .collect()
}

/// Testo del campo `field` di una bozza (i nomi di `RULE_FIELD_TEXTS`).
fn draft_text<'a>(draft: &'a RuleDraft, field: &str) -> &'a str {
    match field {
        "times" => &draft.times,
        "weekdays" => &draft.weekdays,
        "monthdays" => &draft.monthdays,
        "months" => &draft.months,
        "date_from" => &draft.date_from,
        "date_to" => &draft.date_to,
        "dates" => &draft.dates,
        "easter_offsets" => &draft.easter_offsets,
        _ => "",
    }
}

/// Bozza della regola dai campi del modulo.
fn draft(form: &Form) -> RuleDraft {
    let text = |field: &str| form.value(field).to_string();
    RuleDraft {
        exclude: form.value("exclude") == "true",
        times: text("times"),
        weekdays: text("weekdays"),
        monthdays: text("monthdays"),
        months: text("months"),
        date_from: text("date_from"),
        date_to: text("date_to"),
        dates: text("dates"),
        easter_offsets: text("easter_offsets"),
        schedule_ref: text("schedule_ref"),
    }
}

/// La regola del modulo, o l'errore sul suo campo. L'errore
/// dell'intervallo va sotto «Al», come nella web.
fn form_rule(form: &Form) -> Result<ScheduleRule, ManageError> {
    draft(form).to_rule().map_err(|(field, message)| {
        let field = if field == "date_range" {
            "date_to"
        } else {
            field
        };
        ManageError::at(field, message)
    })
}

/// Modulo di una regola dell'orario `name`; `others` sono gli altri orari
/// (da richiamare).
fn rule_form(
    name: &str,
    description: &str,
    rules: &[ScheduleRule],
    index: Option<usize>,
    others: &[String],
) -> FormOverlay {
    let current = index
        .and_then(|index| rules.get(index))
        .map(RuleDraft::from_rule)
        .unwrap_or_default();
    let mut fields = vec![
        Field::select(
            "exclude",
            "Esclusione",
            vec![
                ("false".to_string(), "No".to_string()),
                ("true".to_string(), "Sì".to_string()),
            ],
        )
        .with_value(if current.exclude { "true" } else { "false" })
        .hint(EXCLUDE_LABEL),
    ];
    fields.extend(RULE_FIELD_TEXTS.iter().map(|spec| {
        Field::text(spec.field, spec.label)
            .with_value(draft_text(&current, spec.field))
            .max_chars(200)
            .hint(format!("{} Per esempio {}.", spec.hint, spec.example))
    }));
    fields.push(
        Field::select(
            "schedule_ref",
            SCHEDULE_REF_LABEL,
            schedule_choices(others, &current.schedule_ref, Some(NO_SCHEDULE_REF)),
        )
        .with_value(current.schedule_ref.clone())
        .hint(SCHEDULE_REF_HINT),
    );
    let title = match index {
        Some(index) => format!("Regola {} dell'orario {name}", index + 1),
        None => format!("Nuova regola dell'orario {name}"),
    };
    form_overlay(
        vec![RULES_HINT.to_string()],
        Form::new(&title, fields),
        Submit::Schedule(ScheduleSave::Rule {
            name: name.to_string(),
            description: description.to_string(),
            rules: rules.to_vec(),
            index,
        }),
    )
}

/// «Crea festività italiane», con il nome proposto.
fn holidays_form() -> FormOverlay {
    form_overlay(
        vec![HOLIDAYS_HINT.to_string()],
        Form::new(
            "Crea festività italiane",
            vec![
                Field::text("name", "Nome")
                    .with_value(HOLIDAYS_NAME)
                    .max_chars(64)
                    .hint(NAME_HINT),
            ],
        ),
        Submit::Schedule(ScheduleSave::Holidays),
    )
}

fn input(name: &str, description: &str, rules: &[ScheduleRule]) -> ScheduleInput {
    ScheduleInput {
        name: name.to_string(),
        description: description.to_string(),
        rules: to_json(rules),
    }
}

impl Kind for Schedules {
    type List = Vec<ScheduleRow>;
    type Row = ScheduleRow;
    type Detail = ScheduleDetail;
    type Extra = Vec<PreviewDay>;

    const SECTION: Section = Section::Schedules;
    const DETAIL_LEVEL: AccessLevel = AccessLevel::Elenco;
    const NOUN: (&'static str, &'static str) = ("orario", "orari");
    const EMPTY_TITLE: &'static str = "Nessun orario";
    const EMPTY_WRITE: &'static str = "Crea un orario (tasto n), per esempio quello d'ufficio, o le festività italiane (tasto f): le regole delle rotte lo usano per decidere dove va una chiamata.";
    const EMPTY_READ: &'static str =
        "Non ci sono ancora orari. Chiedi a un amministratore di crearli.";

    fn level(permissions: &Permissions) -> AccessLevel {
        permissions.routes
    }

    fn list_op() -> Op {
        Op::SchedulesList
    }

    fn detail_op(key: &str) -> Op {
        Op::ScheduleGet {
            name: key.to_string(),
        }
    }

    fn extra_op(key: &str) -> Option<Op> {
        Some(Op::SchedulePreview {
            name: key.to_string(),
        })
    }

    fn rows(list: &Vec<ScheduleRow>) -> &[ScheduleRow] {
        list
    }

    fn visible(list: &Vec<ScheduleRow>, query: &str) -> Vec<ScheduleRow> {
        visible_schedules(list, query, Sort::from_query(None))
    }

    fn key(row: &ScheduleRow) -> &str {
        &row.name
    }

    fn header(_list: &Vec<ScheduleRow>) -> String {
        format!("{} {} Regole", fit("Nome", 12), fit("Descrizione", 18))
    }

    fn row_line(row: &ScheduleRow, _list: &Vec<ScheduleRow>) -> Line<'static> {
        Line::raw(format!(
            "{} {} {}",
            fit(&row.name, 12),
            fit(row.description.as_deref().unwrap_or("—"), 18),
            clip(&rules_summary(row), 29),
        ))
    }

    fn detail_title(key: &str) -> String {
        format!("Orario {key}")
    }

    fn detail_lines(detail: &ScheduleDetail, _ctx: &Ctx) -> Vec<Line<'static>> {
        let mut lines = vec![
            item("Nome", detail.name.clone()),
            item(
                "Descrizione",
                detail
                    .description
                    .clone()
                    .filter(|text| !text.is_empty())
                    .unwrap_or_else(|| "—".to_string()),
            ),
            Line::raw(""),
            heading(&format!("Usato da ({})", detail.used_by.len())),
        ];
        if detail.used_by.is_empty() {
            lines.push(Line::raw(format!("  {NO_SCHEDULE_USERS}")));
        } else {
            lines.push(Line::raw(format!("  {}", detail.used_by.join(", "))));
        }
        lines
    }

    fn extra_lines(opened: &Opened<Self>, _ctx: &Ctx) -> Vec<Line<'static>> {
        let mut lines = vec![
            Line::raw(""),
            heading(&format!("Prossimi {PREVIEW_DAYS} giorni")),
            Line::styled(PREVIEW_DESCRIPTION, muted_style()),
        ];
        match opened.extra {
            Some(days) => lines.extend(preview_lines(days)),
            None => lines.push(Line::styled("Lettura…", muted_style())),
        }
        let rules = &opened.detail.rules;
        lines.push(Line::raw(""));
        lines.push(heading(&format!("Regole ({})", rules.len())));
        lines.push(Line::styled(RULES_HINT, muted_style()));
        if rules.is_empty() {
            lines.push(Line::raw(NO_SCHEDULE_RULES));
        }
        lines
    }

    fn items(opened: &Opened<Self>) -> Vec<Line<'static>> {
        opened
            .detail
            .rules
            .iter()
            .enumerate()
            .map(|(index, rule)| rule_line(index, rule))
            .collect()
    }

    /// I blocchi sono chi usa l'orario (dal dettaglio).
    fn blockers_op(key: &str) -> Option<Op> {
        Some(Self::detail_op(key))
    }

    /// Senza la risposta su chi usa l'orario (errore, orario sparito) niente
    /// conferma: direbbe che nulla blocca l'eliminazione.
    fn delete_confirm(key: &str, blockers: Option<Value>) -> Confirm {
        let question = format!("Eliminare l'orario {key}?");
        let detail = match blockers.map(decode::<Option<ScheduleDetail>>) {
            Some(Ok(Some(detail))) => detail,
            Some(Ok(None)) => {
                return Confirm::notice(question, vec![format!("L'orario {key} non esiste più.")]);
            }
            Some(Err(error)) => return Confirm::notice(question, vec![error.message]),
            None => {
                return Confirm::notice(
                    question,
                    vec!["Non è stato possibile leggere chi usa l'orario: riprova.".to_string()],
                );
            }
        };
        let used_by = detail.used_by;
        delete_confirm(DeleteInfo {
            question,
            description: DELETE_DESCRIPTION,
            subject: "l'orario",
            inbound: used_by,
            outbound: Vec::new(),
            hidden: 0,
            blocked_description: Some(DELETE_DESCRIPTION),
            warning: None,
            op: Op::ScheduleDelete {
                name: key.to_string(),
            },
            done: format!("Orario {key} eliminato"),
        })
    }

    fn new_form(_fetched: Option<Value>) -> Result<FormOverlay, ManageError> {
        Ok(form_overlay(
            vec![
                "Le regole si aggiungono poi dal dettaglio dell'orario (Invio, poi n).".to_string(),
            ],
            Form::new(
                "Nuovo orario",
                vec![
                    Field::text("name", "Nome").max_chars(64).hint(NAME_HINT),
                    Field::text("description", "Descrizione")
                        .max_chars(200)
                        .hint(DESCRIPTION_HINT),
                ],
            ),
            Submit::Schedule(ScheduleSave::Create),
        ))
    }

    /// La descrizione si salva con le regole lette ora (l'elenco può
    /// essere di prima di una modifica delle regole nel dettaglio).
    fn edit_fetch(key: &str) -> Vec<Op> {
        vec![Self::detail_op(key)]
    }

    fn edit_form(row: &ScheduleRow, fetched: Vec<Value>) -> Result<FormOverlay, ManageError> {
        let detail: Option<ScheduleDetail> = fetched
            .into_iter()
            .next()
            .map(decode)
            .transpose()?
            .flatten();
        let Some(detail) = detail else {
            return Err(ManageError::general(yggdrasil_ui::server::NOT_FOUND));
        };
        Ok(form_overlay(
            vec![
                "Il nome non si può cambiare: rotte e orari lo citano per nome. Le regole si cambiano dal dettaglio.".to_string(),
            ],
            Form::new(
                &format!("Modifica orario {}", row.name),
                vec![
                    Field::text("description", "Descrizione")
                        .with_value(detail.description.unwrap_or_default())
                        .max_chars(200)
                        .hint(DESCRIPTION_HINT),
                ],
            ),
            Submit::Schedule(ScheduleSave::Description {
                name: row.name.clone(),
                rules: detail.rules,
            }),
        ))
    }

    fn list_key(code: KeyCode) -> Option<Effects> {
        (code == KeyCode::Char('f')).then(|| Effects::overlay(Overlay::Form(holidays_form())))
    }

    fn list_hints() -> Vec<KeyHint> {
        vec![("f", "festività italiane")]
    }

    /// `n` nuova regola, `m` modifica e `x` toglie quella scelta.
    fn detail_key(key: KeyEvent, opened: &Opened<Self>) -> Option<DetailKey> {
        let detail = opened.detail;
        match (key.code, opened.cursor) {
            (KeyCode::Char('n'), _) | (KeyCode::Char('m'), Some(_)) => Some(DetailKey::Fetch {
                code: key.code,
                ops: vec![Op::SchedulesList],
            }),
            (KeyCode::Char('x'), Some(index)) => {
                let rule = detail.rules.get(index)?;
                let mut rules = detail.rules.clone();
                rules.remove(index);
                let description = detail.description.clone().unwrap_or_default();
                Some(DetailKey::Effects(Box::new(Effects::overlay(
                    Overlay::Confirm(Confirm::new(
                        format!(
                            "Togliere la regola {} dall'orario {}?",
                            index + 1,
                            detail.name
                        ),
                        vec![schedule_rule_sentence(rule)],
                        "togli",
                        Then::Call {
                            op: Box::new(Op::ScheduleUpdate {
                                input: input(&detail.name, &description, &rules),
                            }),
                            done: format!("Regola tolta dall'orario {}", detail.name),
                        },
                    )),
                ))))
            }
            _ => None,
        }
    }

    fn detail_hints(opened: &Opened<Self>) -> Vec<KeyHint> {
        let mut hints = vec![("n", "nuova regola")];
        if opened.cursor.is_some() {
            hints.push(("m", "modifica regola"));
            hints.push(("x", "togli regola"));
        }
        hints
    }

    /// Il modulo della regola, con gli altri orari da richiamare.
    fn detail_fetched(code: KeyCode, opened: &Opened<Self>, fetched: Vec<Value>) -> Effects {
        let rows: Vec<ScheduleRow> = match fetched.into_iter().next().map(decode).transpose() {
            Ok(rows) => rows.unwrap_or_default(),
            Err(error) => {
                return Effects::notice(crate::ui::app::Notice::error(error.message));
            }
        };
        let detail = opened.detail;
        let others: Vec<String> = rows
            .into_iter()
            .map(|row| row.name)
            .filter(|name| *name != detail.name)
            .collect();
        let index = match code {
            KeyCode::Char('m') => opened.cursor,
            _ => None,
        };
        Effects::overlay(Overlay::Form(rule_form(
            &detail.name,
            detail.description.as_deref().unwrap_or_default(),
            &detail.rules,
            index,
            &others,
        )))
    }
}

/// Operazione di un modulo della sezione.
pub fn op(save: &ScheduleSave, form: &Form) -> Result<Op, ManageError> {
    let description = || form.value("description").trim().to_string();
    Ok(match save {
        ScheduleSave::Create => Op::ScheduleCreate {
            input: input(form.value("name").trim(), &description(), &[]),
        },
        ScheduleSave::Description { name, rules } => Op::ScheduleUpdate {
            input: input(name, &description(), rules),
        },
        ScheduleSave::Rule {
            name,
            description,
            rules,
            index,
        } => {
            let rule = form_rule(form)?;
            let mut rules = rules.clone();
            match index.and_then(|index| rules.get_mut(index)) {
                Some(old) => *old = rule,
                None => rules.push(rule),
            }
            Op::ScheduleUpdate {
                input: input(name, description, &rules),
            }
        }
        ScheduleSave::Holidays => Op::ScheduleCreateHolidays {
            name: form.value("name").trim().to_string(),
        },
    })
}

pub fn done(save: &ScheduleSave, form: &Form) -> String {
    match save {
        ScheduleSave::Create | ScheduleSave::Holidays => {
            format!("Orario {} creato", form.value("name").trim())
        }
        ScheduleSave::Description { name, .. } => format!("Orario {name}: modifiche salvate"),
        ScheduleSave::Rule {
            name,
            index: Some(index),
            ..
        } => format!("Regola {} dell'orario {name} salvata", index + 1),
        ScheduleSave::Rule { name, .. } => format!("Regola aggiunta all'orario {name}"),
    }
}

/// La regola a parole mentre si scrive (come «Si legge» della web).
pub fn preview(save: &ScheduleSave, form: &Form) -> Vec<String> {
    match save {
        ScheduleSave::Rule { .. } => vec![match form_rule(form) {
            Ok(rule) => format!("{RULE_SENTENCE_LABEL}{}", schedule_rule_sentence(&rule)),
            Err(_) => FIX_RULE_FIELDS.to_string(),
        }],
        _ => Vec::new(),
    }
}
