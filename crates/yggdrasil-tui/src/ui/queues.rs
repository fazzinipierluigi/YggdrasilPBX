//! Sezione Code del tenant: elenco, dettaglio con i membri, creazione e
//! modifica (strategia con la sua descrizione, membri a scelta multipla
//! con ricerca) ed eliminazione, come le pagine `/{t}/admin/queues`.
//!
//! Nel dettaglio la vista dal vivo degli operatori: ↑↓ ne sceglie uno, `a`
//! lo fa entrare o uscire (non un membro fisso), `p` lo mette in pausa o lo
//! riprende; `o` apre le impostazioni complete (musica, annunci, tempi,
//! operatori autorizzati, uscite).

use crossterm::event::{KeyCode, KeyEvent};
use ratatui::text::Line;
use serde_json::Value;

use yggdrasil_ui::call_apps::{
    DestinationContext, QUEUE_AGENTS_TEXT_HINT as AGENTS_TEXT_HINT,
    QUEUE_EXITS_DESCRIPTION as EXITS_HINT, QUEUE_LIVE_DESCRIPTION as LIVE_DESCRIPTION,
    QUEUE_NO_AGENTS as NO_AGENTS,
};
use yggdrasil_ui::pages::manage::Sort;
use yggdrasil_ui::pages::queue_apps::agent_state_label;
use yggdrasil_ui::pages::queues::{
    DELETE_DESCRIPTION, MEMBER_MISSING, MemberName, NAME_HINT, NUMBER_HINT, members_preview,
    sorted_members, visible_queues,
};
use yggdrasil_ui::server::{
    AccessLevel, DestinationChoices, ManageError, MemberOption, Permissions, QueueAgentRow,
    QueueAppForm, QueueDetail, QueueInput, QueueLiveView, QueueRow, QueueUsage, RuleDestination,
    Strategy, join_members, parse_members,
};

use crate::protocol::{Op, RecordTarget};
use crate::ui::app::{Ctx, Effects, FormOverlay, Notice, Overlay, Submit, decode};
use crate::ui::confirm::Confirm;
use crate::ui::destination::{
    Editor, NO_EXIT, Slot, number, payload, read_optional, slot_fields, sound_field, summary,
    toggle_field,
};
use crate::ui::form::{Field, Form};
use crate::ui::layout::{KeyHint, muted_style};
use crate::ui::manage::{
    DeleteInfo, DetailKey, Kind, Opened, PERIOD, Save, delete_confirm, fit, form_overlay, heading,
    item,
};
use crate::ui::recordings;
use crate::ui::shell::Section;

#[derive(Debug, Clone)]
pub struct Queues;

const MEMBERS_HINT: &str = "Gli interni che squillano per le chiamate della coda. Scrivi per filtrare l'elenco, ←→ per scorrerlo, Spazio per scegliere o togliere.";

const AGENTS_HINT: &str = "Possono entrare e uscire con *45 o da qui. Scrivi per filtrare, ←→ per scorrere, Spazio per scegliere.";
const LIMIT_MISSING: &str = "Imposta questo limite: senza, l'uscita scelta non scatta mai.";

const ON_TIMEOUT: Slot = Slot {
    kind: "on_timeout",
    target: "on_timeout_target",
    priority: "on_timeout_priority",
    greeting: Some("on_timeout_greeting"),
    label: "A tempo scaduto",
    context: Some(DestinationContext::QueueExit),
    optional: true,
};
const ON_FULL: Slot = Slot {
    kind: "on_full",
    target: "on_full_target",
    priority: "on_full_priority",
    greeting: Some("on_full_greeting"),
    label: "A coda piena",
    context: Some(DestinationContext::QueueExit),
    optional: true,
};
const ON_NO_AGENTS: Slot = Slot {
    kind: "on_no_agents",
    target: "on_no_agents_target",
    priority: "on_no_agents_priority",
    greeting: Some("on_no_agents_greeting"),
    label: "Nessun operatore",
    context: Some(DestinationContext::QueueExit),
    optional: true,
};

/// Impostazioni complete della coda `number`; `base` tiene ciò che il modulo
/// non mostra (gli audio di musica oltre il primo).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueueAppSave {
    pub number: String,
    pub base: Box<QueueAppForm>,
}

/// Vista dal vivo e impostazioni lette.
fn live<'a>(opened: &Opened<'a, Queues>) -> Option<QueueLiveView> {
    opened.more.first()?.clone().and_then(|v| decode(v).ok())
}

fn app_form(opened: &Opened<Queues>) -> Option<QueueAppForm> {
    opened
        .more
        .get(1)?
        .clone()
        .and_then(|v| decode::<Option<QueueAppForm>>(v).ok())
        .flatten()
}

fn agent_line(agent: &QueueAgentRow) -> String {
    let fixed = if agent.static_member { " · fisso" } else { "" };
    format!(
        "{} {}{fixed}",
        fit(&agent.extension, 8),
        agent_state_label(agent)
    )
}

fn exit_value(exit: &Option<RuleDestination>) -> RuleDestination {
    exit.clone().unwrap_or(RuleDestination {
        kind: NO_EXIT.to_string(),
        number: String::new(),
        priority: None,
        greeting: None,
    })
}

fn exit_text(exit: &Option<RuleDestination>) -> String {
    exit.as_ref().map_or_else(|| "—".to_string(), summary)
}

fn agents_field(choices: &DestinationChoices, chosen: &[String]) -> Field {
    let label = "Operatori autorizzati";
    let Some(extensions) = &choices.extensions else {
        return Field::text("dynamic_agents", label)
            .with_value(join_members(chosen))
            .hint(AGENTS_TEXT_HINT);
    };
    let mut options: Vec<(String, String)> = extensions
        .iter()
        .map(|option| (option.number.clone(), option.label()))
        .collect();
    for number in chosen {
        if !extensions.iter().any(|option| option.number == *number) {
            options.push((number.clone(), format!("{number} · {MEMBER_MISSING}")));
        }
    }
    Field::multi("dynamic_agents", label, options)
        .with_chosen(chosen.to_vec())
        .hint(AGENTS_HINT)
}

fn app_overlay(number: &str, form: QueueAppForm, choices: DestinationChoices) -> FormOverlay {
    let first_moh = form.moh_sounds.first().cloned().unwrap_or_default();
    let (timeout, full, none) = (
        exit_value(&form.on_timeout),
        exit_value(&form.on_full),
        exit_value(&form.on_no_agents),
    );
    let mut fields = vec![
        sound_field(
            "moh",
            "Musica d'attesa",
            &first_moh,
            &choices,
            Some("Musica d'attesa di sistema"),
        ),
        toggle_field(
            "moh_random",
            "Ordine casuale",
            form.moh_random,
            "Vale con più audio della libreria.",
        ),
        sound_field(
            "join_sound",
            "Messaggio d'ingresso",
            &form.join_sound,
            &choices,
            Some("Nessuno"),
        ),
        sound_field(
            "periodic_sound",
            "Messaggio periodico",
            &form.periodic_sound,
            &choices,
            Some("Nessuno"),
        ),
        Field::text("announce_every_s", "Annuncio ogni (s)")
            .with_value(form.announce_every_s.to_string())
            .max_chars(5)
            .hint("0 = spenti."),
        toggle_field(
            "announce_position",
            "Annuncia la posizione",
            form.announce_position,
            "Con i suoni di sistema.",
        ),
        toggle_field(
            "announce_holdtime",
            "Annuncia l'attesa",
            form.announce_holdtime,
            "Con i suoni di sistema.",
        ),
        Field::text("agent_ring_s", "Squillo (secondi)")
            .with_value(form.agent_ring_s.to_string())
            .max_chars(3),
        Field::text("retry_s", "Pausa fra i tentativi")
            .with_value(form.retry_s.to_string())
            .max_chars(3),
        Field::text("wrapup_s", "Riordino dopo chiamata")
            .with_value(form.wrapup_s.to_string())
            .max_chars(5),
        agents_field(&choices, &form.dynamic_agents),
        Field::text("max_wait_s", "Attesa massima (s)")
            .with_value(form.max_wait_s.clone())
            .max_chars(5)
            .hint("Vuoto: senza limite."),
    ];
    fields.extend(slot_fields(&ON_TIMEOUT, &timeout, &choices));
    fields.push(
        Field::text("max_len", "Massimo in attesa")
            .with_value(form.max_len.clone())
            .max_chars(5)
            .hint("Vuoto: senza limite."),
    );
    fields.extend(slot_fields(&ON_FULL, &full, &choices));
    fields.extend(slot_fields(&ON_NO_AGENTS, &none, &choices));
    let mut overlay = form_overlay(
        vec![EXITS_HINT.to_string()],
        Form::new(&format!("Impostazioni della coda {number}"), fields),
        Submit::QueueApp(QueueAppSave {
            number: number.to_string(),
            base: Box::new(form),
        }),
    );
    overlay.editor = Some(Box::new(Editor::new(
        choices,
        vec![(ON_TIMEOUT, timeout), (ON_FULL, full), (ON_NO_AGENTS, none)],
    )));
    overlay
}

/// Operazione delle impostazioni complete. Un'uscita che dipende da un
/// limite vuoto non scatterebbe mai: è un errore sul limite, non si scarta.
pub fn app_op(save: &QueueAppSave, form: &Form) -> Result<Op, ManageError> {
    let on_timeout = read_optional(form, &ON_TIMEOUT)?;
    let on_full = read_optional(form, &ON_FULL)?;
    let on_no_agents = read_optional(form, &ON_NO_AGENTS)?;
    let max_wait_s = form.value("max_wait_s").trim().to_string();
    let max_len = form.value("max_len").trim().to_string();
    if on_timeout.is_some() && max_wait_s.is_empty() {
        return Err(ManageError::at("max_wait_s", LIMIT_MISSING));
    }
    if on_full.is_some() && max_len.is_empty() {
        return Err(ManageError::at("max_len", LIMIT_MISSING));
    }
    let mut moh_sounds = Vec::new();
    let moh = form.value("moh").trim();
    if !moh.is_empty() {
        moh_sounds.push(moh.to_string());
        moh_sounds.extend(save.base.moh_sounds.iter().skip(1).cloned());
    }
    let dynamic_agents = match form.field("dynamic_agents").map(|field| &field.kind) {
        Some(crate::ui::form::FieldKind::Multi(_)) => form.chosen("dynamic_agents"),
        _ => parse_members(form.value("dynamic_agents")),
    };
    let values = QueueAppForm {
        moh_sounds,
        moh_random: form.value("moh_random") == "true",
        join_sound: form.value("join_sound").trim().to_string(),
        announce_every_s: number(form, "announce_every_s")?,
        announce_position: form.value("announce_position") == "true",
        announce_holdtime: form.value("announce_holdtime") == "true",
        periodic_sound: form.value("periodic_sound").trim().to_string(),
        max_wait_s,
        on_timeout,
        max_len,
        on_full,
        on_no_agents,
        agent_ring_s: number(form, "agent_ring_s")?,
        retry_s: number(form, "retry_s")?,
        wrapup_s: number(form, "wrapup_s")?,
        dynamic_agents,
    };
    Ok(Op::QueueAppSave {
        number: save.number.clone(),
        payload: payload(&values),
    })
}

pub fn app_done(save: &QueueAppSave) -> String {
    format!("Coda {}: impostazioni salvate", save.number)
}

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
            choices.push((number.clone(), format!("{number} · {MEMBER_MISSING}")));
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
    type Extra = ();

    const SECTION: Section = Section::Queues;
    const DETAIL_PERIOD: Option<std::time::Duration> = Some(PERIOD);
    const EDIT_LAST_OPTIONAL: bool = true;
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
        for member in sorted_members(&detail.members) {
            let name = MemberName::of(&member, detail.names_visible);
            lines.push(Line::raw(format!(
                "  • {} · {}",
                member.number,
                name.text()
            )));
        }
        lines
    }

    fn more_ops(key: &str) -> Vec<Op> {
        vec![
            Op::QueueLive {
                number: key.to_string(),
            },
            Op::QueueAppGet {
                number: key.to_string(),
            },
        ]
    }

    fn extra_lines(opened: &Opened<Self>, _ctx: &Ctx) -> Vec<Line<'static>> {
        let mut lines = Vec::new();
        if let Some(form) = app_form(opened) {
            lines.push(Line::raw(""));
            lines.push(heading("Uscite"));
            lines.push(item("A tempo scaduto", exit_text(&form.on_timeout)));
            lines.push(item("A coda piena", exit_text(&form.on_full)));
            lines.push(item("Nessun operatore", exit_text(&form.on_no_agents)));
        }
        lines.push(Line::raw(""));
        lines.push(heading("Operatori dal vivo"));
        lines.push(Line::styled(LIVE_DESCRIPTION, muted_style()));
        match live(opened) {
            Some(view) => {
                lines.push(Line::raw(format!("Chiamate in attesa: {}", view.waiting)));
                if view.agents.is_empty() {
                    lines.push(Line::raw(NO_AGENTS));
                }
            }
            // L'errore della lettura è già sopra.
            None if opened.more_errors.first().is_some_and(Option::is_some) => {}
            None => lines.push(Line::styled("Lettura…", muted_style())),
        }
        lines
    }

    fn items(opened: &Opened<Self>) -> Vec<Line<'static>> {
        live(opened)
            .map(|view| {
                view.agents
                    .iter()
                    .map(|agent| Line::raw(agent_line(agent)))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// `a` entra o esce, `p` pausa o riprende (come i pulsanti della web);
    /// `o` le impostazioni complete.
    fn detail_key(key: KeyEvent, opened: &Opened<Self>) -> Option<DetailKey> {
        if key.code == KeyCode::Char('o') {
            return Some(DetailKey::Fetch {
                code: key.code,
                ops: vec![Op::QueueAppOptions],
            });
        }
        let view = live(opened)?;
        let agent = view.agents.get(opened.cursor?)?;
        let action = match key.code {
            KeyCode::Char('a') if !agent.static_member => {
                if agent.logged_in {
                    "logout"
                } else {
                    "login"
                }
            }
            KeyCode::Char('p') if agent.logged_in => {
                if agent.paused {
                    "resume"
                } else {
                    "pause"
                }
            }
            _ => return None,
        };
        let done = match action {
            "login" => "entrato",
            "logout" => "uscito",
            "pause" => "in pausa",
            _ => "ripreso",
        };
        Some(DetailKey::Effects(Box::new(Effects::command(
            Op::QueueAgentAction {
                number: opened.key.to_string(),
                extension: agent.extension.clone(),
                action: action.to_string(),
            },
            format!("Operatore {} {done}", agent.extension),
        ))))
    }

    fn detail_hints(opened: &Opened<Self>) -> Vec<KeyHint> {
        let mut hints: Vec<KeyHint> = Vec::new();
        if let Some(view) = live(opened)
            && let Some(agent) = opened.cursor.and_then(|index| view.agents.get(index))
        {
            if !agent.static_member {
                hints.push(("a", if agent.logged_in { "esci" } else { "entra" }));
            }
            if agent.logged_in {
                hints.push(("p", if agent.paused { "riprendi" } else { "pausa" }));
            }
        }
        hints.push(("o", "impostazioni"));
        hints
    }

    fn detail_fetched(_code: KeyCode, opened: &Opened<Self>, fetched: Vec<Value>) -> Effects {
        let choices: DestinationChoices = match fetched.into_iter().next().map(decode).transpose() {
            Ok(choices) => choices.unwrap_or_default(),
            Err(error) => return Effects::notice(Notice::error(error.message)),
        };
        match app_form(opened) {
            Some(form) => Effects::overlay(Overlay::Form(app_overlay(opened.key, form, choices))),
            None => Effects::notice(Notice::error(yggdrasil_ui::server::NOT_FOUND)),
        }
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

    fn edit_fetch(key: &str) -> Vec<Op> {
        vec![
            Op::QueueMemberOptions,
            recordings::options_op(RecordTarget::Queue, key),
        ]
    }

    fn edit_form(row: &QueueRow, fetched: Vec<Value>) -> Result<FormOverlay, ManageError> {
        let mut fetched = fetched.into_iter();
        let options: Vec<MemberOption> =
            fetched.next().map(decode).transpose()?.unwrap_or_default();
        let record = recordings::view(fetched.next());
        let mut overlay = form_overlay(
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
        );
        recordings::extend_overlay(&mut overlay, RecordTarget::Queue, record.as_ref());
        Ok(overlay)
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
        Save::Update(number) => recordings::with_options(
            Op::QueueUpdate {
                input: input(number.clone()),
            },
            RecordTarget::Queue,
            number,
            form,
        ),
    })
}

pub fn done(save: &Save, form: &Form) -> String {
    match save {
        Save::Create => format!("Coda {} creata", form.value("number").trim()),
        Save::Update(number) => format!("Coda {number}: modifiche salvate"),
    }
}
