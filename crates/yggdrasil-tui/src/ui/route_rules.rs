//! Regole delle rotte nel dettaglio della rotta, come le schede della
//! pagina web: in entrata (orario → destinazione, più la destinazione
//! «altrimenti» dei dati della rotta), in uscita (condizioni → gruppo di
//! trunk, più il gruppo «altrimenti»).
//!
//! Con `Routes: Scrittura` ↑↓ sceglie una regola; Maiusc+↑↓ la sposta e
//! salva subito l'ordine nuovo con le regole intere (`*_rules_reorder`:
//! il servizio lo rifiuta se non sono esattamente quelle salvate, come per
//! il trascinamento della web); `n`, `m` e `x` aggiungono, modificano e
//! tolgono una regola salvando l'elenco intero (`*_rules_set`); `g`
//! sostituisce il gruppo «altrimenti» intero (`outbound_fallback_set`, mai
//! il campo `trunk` della rotta). La TUI non tiene modifiche da salvare:
//! ogni modifica si salva da sola, e un riordino aspetta la risposta del
//! precedente. Testi, frasi e controlli sono quelli della web
//! (`yggdrasil_ui::routing`).

use crossterm::event::{KeyCode, KeyEvent};
use ratatui::style::{Modifier, Style};
use ratatui::text::Line;
use serde::Serialize;
use serde_json::Value;

use yggdrasil_ui::pages::route_rules::{flagged, moved, outbound_rule_dangling, schedule_choices};
use yggdrasil_ui::pages::{inbound_rules, outbound_rules};
use yggdrasil_ui::routing::{
    ANY_SCHEDULE, CONDITION_FIELD_TEXTS, FIX_RULE_FIELDS, INBOUND_RULE_INCOMPLETE,
    NO_OUTBOUND_RULES, RULE_SENTENCE_LABEL, group_error, group_text, inbound_fallback_sentence,
    inbound_rule_sentence, missing_references, outbound_rule_sentence, parse_names, parse_prefixes,
    strategy_description, strategy_label, to_json,
};
use yggdrasil_ui::server::{
    DestinationType, InboundFormOptions, InboundRule, InboundRulesView, ManageError,
    OutboundConditions, OutboundFormOptions, OutboundRule, OutboundRulesView, RuleDestination,
    ScheduleRow, TrunkGroup, TrunkOption, TrunkStrategy,
};

use crate::protocol::Op;
use crate::ui::app::{Effects, Notice, Overlay, Submit, decode};
use crate::ui::confirm::{Confirm, Then};
use crate::ui::form::{Field, Form};
use crate::ui::inbound_routes::{destination_fields, destination_value};
use crate::ui::layout::{KeyHint, error_style, muted_style};
use crate::ui::manage::{DetailKey, form_overlay, heading, shift_move};

/// Che cosa salva un modulo delle regole: `index` è la regola modificata,
/// `None` una nuova in fondo; le altre restano come sono.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RuleSave {
    Inbound {
        route: String,
        rules: Vec<InboundRule>,
        index: Option<usize>,
    },
    Outbound {
        route: String,
        rules: Vec<OutboundRule>,
        index: Option<usize>,
    },
    /// Gruppo «altrimenti» intero della rotta in uscita.
    Fallback { route: String },
}

/// Tasto su una regola: nuova, modifica, togli, sposta.
enum RuleKey {
    New,
    Edit,
    Remove(usize),
    Move { from: usize, up: bool },
}

fn rule_key(key: KeyEvent, cursor: Option<usize>) -> Option<RuleKey> {
    if let Some(up) = shift_move(key) {
        return cursor.map(|from| RuleKey::Move { from, up });
    }
    match (key.code, cursor) {
        (KeyCode::Char('n'), _) => Some(RuleKey::New),
        (KeyCode::Char('m'), Some(_)) => Some(RuleKey::Edit),
        (KeyCode::Char('x'), Some(index)) => Some(RuleKey::Remove(index)),
        _ => None,
    }
}

/// Tasti delle regole, con la regola scelta o senza.
pub fn rule_hints(cursor: Option<usize>) -> Vec<KeyHint> {
    let mut hints = vec![("n", "nuova regola")];
    if cursor.is_some() {
        hints.extend([
            ("Maiusc+↑↓", "sposta"),
            ("m", "modifica regola"),
            ("x", "togli regola"),
        ]);
    }
    hints
}

/// Le regole con quella in `from` spostata di un posto (la stessa funzione
/// delle frecce della web) e la sua posizione nuova; `None` fuori elenco.
fn reordered<T: Clone>(rules: &[T], from: usize, up: bool) -> Option<(Vec<T>, usize)> {
    let order: Vec<usize> = (0..rules.len()).collect();
    let order = moved(&order, from, up)?;
    let rules = order
        .iter()
        .filter_map(|index| rules.get(*index).cloned())
        .collect();
    Some((rules, if up { from - 1 } else { from + 1 }))
}

const ORDER_SAVED: &str = "Ordine delle regole salvato";

/// Regole di una rotta e come scriverle, per i tasti comuni alle due
/// direzioni.
struct RuleList<'a, T> {
    route: &'a str,
    rules: &'a [T],
    /// Dati da chiedere prima del modulo di una regola.
    forms: Vec<Op>,
    sentence: fn(&T) -> String,
    /// Riordino e sostituzione, dal nome della rotta e dal JSON delle regole.
    reorder: fn(String, String) -> Op,
    set: fn(String, String) -> Op,
}

/// Esito comune di un tasto sulle regole.
fn rules_key<T: Clone + Serialize>(
    key: KeyEvent,
    cursor: Option<usize>,
    list: RuleList<T>,
) -> Option<DetailKey> {
    let route = list.route;
    match rule_key(key, cursor)? {
        RuleKey::New | RuleKey::Edit => Some(DetailKey::Fetch {
            code: key.code,
            ops: list.forms,
        }),
        RuleKey::Remove(index) => {
            let rule = list.rules.get(index)?;
            let mut rest = list.rules.to_vec();
            rest.remove(index);
            Some(DetailKey::Effects(Box::new(Effects::overlay(
                Overlay::Confirm(Confirm::new(
                    format!("Togliere la regola {} dalla rotta {route}?", index + 1),
                    vec![(list.sentence)(rule)],
                    "togli",
                    Then::Call {
                        op: Box::new((list.set)(route.to_string(), to_json(&rest))),
                        done: format!("Regola tolta dalla rotta {route}"),
                    },
                )),
            ))))
        }
        RuleKey::Move { from, up } => {
            let (rules, cursor) = reordered(list.rules, from, up)?;
            Some(DetailKey::Save {
                op: Box::new((list.reorder)(route.to_string(), to_json(&rules))),
                done: ORDER_SAVED.to_string(),
                cursor,
            })
        }
    }
}

/// Regola nell'elenco: "1. Se vale ufficio → Coda 600".
fn numbered(index: usize, sentence: String) -> Line<'static> {
    Line::raw(format!("{}. {sentence}", index + 1))
}

/// Avvisi dei riferimenti spariti.
fn missing_lines(schedules: &[String], trunks: &[String]) -> Vec<Line<'static>> {
    missing_references(schedules, trunks)
        .into_iter()
        .map(|line| Line::styled(line, error_style()))
        .collect()
}

/// Nomi degli orari dalla risposta di `schedules_list`.
fn schedule_names(value: Option<Value>) -> Result<Vec<String>, ManageError> {
    let rows: Vec<ScheduleRow> = value.map(decode).transpose()?.unwrap_or_default();
    Ok(rows.into_iter().map(|row| row.name).collect())
}

fn schedule_hint(names: &[String], hint: &'static str) -> &'static str {
    if names.is_empty() {
        "Non ci sono orari: creane prima uno nella sezione Orari."
    } else {
        hint
    }
}

/// Esito di un modulo da aprire: la finestra o l'errore.
fn opened(result: Result<Overlay, ManageError>) -> Effects {
    match result {
        Ok(overlay) => Effects::overlay(overlay),
        Err(error) => Effects::notice(Notice::error(error.message)),
    }
}

// --- Rotte in entrata ------------------------------------------------------

/// Titolo, spiegazione e avvisi prima delle regole in entrata.
pub fn inbound_lines(view: Option<&InboundRulesView>) -> Vec<Line<'static>> {
    let mut lines = vec![Line::raw("")];
    let Some(view) = view else {
        lines.push(Line::styled("Lettura delle regole…", muted_style()));
        return lines;
    };
    lines.push(heading(&format!("Regole orarie ({})", view.rules.len())));
    lines.push(Line::styled(
        inbound_rules::RULES_DESCRIPTION,
        muted_style(),
    ));
    lines.extend(missing_lines(&view.missing_schedules, &[]));
    lines
}

pub fn inbound_items(view: Option<&InboundRulesView>) -> Vec<Line<'static>> {
    let Some(view) = view else {
        return Vec::new();
    };
    view.rules
        .iter()
        .enumerate()
        .map(|(index, rule)| {
            let gone = view.missing_schedules.contains(&rule.schedule);
            numbered(index, flagged(inbound_rule_sentence(rule), gone))
        })
        .collect()
}

/// "Altrimenti → …" dopo le regole.
pub fn inbound_after(view: Option<&InboundRulesView>) -> Vec<Line<'static>> {
    view.map(|view| {
        Line::styled(
            inbound_fallback_sentence(&view.fallback),
            Style::new().add_modifier(Modifier::BOLD),
        )
    })
    .into_iter()
    .collect()
}

pub fn inbound_key(
    key: KeyEvent,
    route: &str,
    view: &InboundRulesView,
    cursor: Option<usize>,
) -> Option<DetailKey> {
    rules_key(
        key,
        cursor,
        RuleList {
            route,
            rules: &view.rules,
            forms: vec![Op::SchedulesList, Op::InboundRouteOptions],
            sentence: inbound_rule_sentence,
            reorder: |name, rules| Op::InboundRulesReorder { name, rules },
            set: |name, rules| Op::InboundRulesSet { name, rules },
        },
    )
}

/// Modulo di una regola in entrata: orari e destinazioni da scegliere
/// (`n` nuova, `m` quella scelta).
pub fn inbound_fetched(
    code: KeyCode,
    route: &str,
    view: &InboundRulesView,
    cursor: Option<usize>,
    fetched: Vec<Value>,
) -> Effects {
    opened((|| {
        let mut fetched = fetched.into_iter();
        let names = schedule_names(fetched.next())?;
        let options: InboundFormOptions = match fetched.next() {
            Some(value) => decode(value)?,
            None => InboundFormOptions {
                trunks: None,
                extensions: None,
                queues: None,
            },
        };
        let index = (code == KeyCode::Char('m')).then_some(cursor).flatten();
        let current = index.and_then(|index| view.rules.get(index));
        let schedule = current.map_or("", |rule| rule.schedule.as_str());
        let (kind, number) = current
            .and_then(|rule| {
                rule.destination
                    .kind()
                    .map(|kind| (kind, rule.destination.number.as_str()))
            })
            .unwrap_or((DestinationType::Extension, ""));
        let mut field = Field::select(
            "schedule",
            "Se vale l'orario",
            schedule_choices(&names, schedule, None),
        )
        .hint(schedule_hint(
            &names,
            "L'orario che decide: vince la prima regola il cui orario vale.",
        ));
        // Una regola nuova parte dal primo orario.
        if !schedule.is_empty() {
            field = field.with_value(schedule);
        }
        let mut fields = vec![field];
        fields.extend(destination_fields(&options, kind, number));
        let title = match index {
            Some(index) => format!("Regola {} della rotta {route}", index + 1),
            None => format!("Nuova regola della rotta {route}"),
        };
        Ok(Overlay::Form(form_overlay(
            vec![inbound_rules::RULES_DESCRIPTION.to_string()],
            Form::new(&title, fields),
            Submit::RouteRule(RuleSave::Inbound {
                route: route.to_string(),
                rules: view.rules.clone(),
                index,
            }),
        )))
    })())
}

/// La regola in entrata del modulo: orario e numero scelti.
fn inbound_rule(form: &Form) -> Result<InboundRule, ManageError> {
    let schedule = form.value("schedule").trim().to_string();
    if schedule.is_empty() {
        return Err(ManageError::at("schedule", INBOUND_RULE_INCOMPLETE));
    }
    let (kind, number) = destination_value(form);
    if number.is_empty() {
        return Err(ManageError::at(
            "destination_number",
            INBOUND_RULE_INCOMPLETE,
        ));
    }
    Ok(InboundRule {
        schedule,
        destination: RuleDestination { kind, number },
    })
}

// --- Rotte in uscita -------------------------------------------------------

/// Gruppo «altrimenti», titolo, spiegazione e avvisi prima delle regole in
/// uscita.
pub fn outbound_lines(view: Option<&OutboundRulesView>) -> Vec<Line<'static>> {
    let mut lines = vec![Line::raw("")];
    let Some(view) = view else {
        lines.push(Line::styled("Lettura delle regole…", muted_style()));
        return lines;
    };
    lines.push(heading("Gruppo «altrimenti»"));
    lines.push(Line::styled(
        outbound_rules::FALLBACK_DESCRIPTION,
        muted_style(),
    ));
    lines.push(Line::raw(format!(
        "  {}",
        group_text(&view.fallback.trunks, view.fallback.strategy)
    )));
    lines.push(Line::raw(""));
    lines.push(heading(&format!("Regole ({})", view.rules.len())));
    lines.push(Line::styled(
        outbound_rules::RULES_DESCRIPTION,
        muted_style(),
    ));
    lines.extend(missing_lines(&view.missing_schedules, &view.missing_trunks));
    if view.rules.is_empty() {
        lines.push(Line::raw(NO_OUTBOUND_RULES));
    }
    lines
}

pub fn outbound_items(view: Option<&OutboundRulesView>) -> Vec<Line<'static>> {
    let Some(view) = view else {
        return Vec::new();
    };
    view.rules
        .iter()
        .enumerate()
        .map(|(index, rule)| {
            let gone = outbound_rule_dangling(rule, &view.missing_schedules, &view.missing_trunks);
            numbered(index, flagged(outbound_rule_sentence(rule), gone))
        })
        .collect()
}

/// Come le regole, più `g` per il gruppo «altrimenti».
pub fn outbound_key(
    key: KeyEvent,
    route: &str,
    view: &OutboundRulesView,
    cursor: Option<usize>,
) -> Option<DetailKey> {
    if key.code == KeyCode::Char('g') {
        return Some(DetailKey::Fetch {
            code: key.code,
            ops: vec![Op::OutboundRouteOptions],
        });
    }
    rules_key(
        key,
        cursor,
        RuleList {
            route,
            rules: &view.rules,
            forms: vec![Op::SchedulesList, Op::OutboundRouteOptions],
            sentence: outbound_rule_sentence,
            reorder: |name, rules| Op::OutboundRulesReorder { name, rules },
            set: |name, rules| Op::OutboundRulesSet { name, rules },
        },
    )
}

pub fn outbound_hints(cursor: Option<usize>) -> Vec<KeyHint> {
    let mut hints = vec![("g", "gruppo «altrimenti»")];
    hints.extend(rule_hints(cursor));
    hints
}

/// Spiegazione del campo dei trunk, con quelli del tenant se si vedono.
fn trunks_hint(trunks: Option<&[TrunkOption]>) -> String {
    match trunks {
        Some([]) => "Non ci sono trunk: aggiungi prima un trunk nella sezione Trunk.".to_string(),
        Some(trunks) => format!(
            "I trunk da provare in ordine, separati da virgole. Trunk del tenant: {}.",
            trunks
                .iter()
                .map(|trunk| trunk.name.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        ),
        None => "I trunk da provare in ordine, separati da virgole. Non hai accesso all'elenco dei trunk: chiedi i nomi a chi li gestisce.".to_string(),
    }
}

/// Campi del gruppo: trunk in ordine (`trunks_field` è il nome del campo,
/// `fallback` per il gruppo «altrimenti» come l'errore del servizio) e
/// strategia con la sua spiegazione.
fn group_fields(
    trunks_field: &'static str,
    group: &TrunkGroup,
    trunks: Option<&[TrunkOption]>,
) -> Vec<Field> {
    vec![
        Field::text(trunks_field, "Trunk in ordine")
            .with_value(group.trunks.join(", "))
            .max_chars(400)
            .hint(trunks_hint(trunks)),
        Field::select(
            "strategy",
            "Strategia",
            TrunkStrategy::ALL
                .iter()
                .map(|strategy| {
                    (
                        strategy.value().to_string(),
                        strategy_label(*strategy).to_string(),
                    )
                })
                .collect(),
        )
        .with_value(group.strategy.value())
        .option_hints(
            TrunkStrategy::ALL
                .iter()
                .map(|strategy| {
                    (
                        strategy.value().to_string(),
                        strategy_description(*strategy).to_string(),
                    )
                })
                .collect(),
        ),
    ]
}

/// Modulo di una regola in uscita (`n`, `m`) o del gruppo «altrimenti»
/// (`g`).
pub fn outbound_fetched(
    code: KeyCode,
    route: &str,
    view: &OutboundRulesView,
    cursor: Option<usize>,
    fetched: Vec<Value>,
) -> Effects {
    opened((|| {
        if code == KeyCode::Char('g') {
            let options: Option<OutboundFormOptions> =
                fetched.into_iter().next().map(decode).transpose()?;
            let trunks = options.and_then(|options| options.trunks);
            return Ok(Overlay::Form(form_overlay(
                vec![outbound_rules::FALLBACK_DESCRIPTION.to_string()],
                Form::new(
                    &format!("Gruppo «altrimenti» della rotta {route}"),
                    group_fields("fallback", &view.fallback, trunks.as_deref()),
                ),
                Submit::RouteRule(RuleSave::Fallback {
                    route: route.to_string(),
                }),
            )));
        }
        let mut fetched = fetched.into_iter();
        let names = schedule_names(fetched.next())?;
        let options: Option<OutboundFormOptions> = fetched.next().map(decode).transpose()?;
        let trunks = options.and_then(|options| options.trunks);
        let index = (code == KeyCode::Char('m')).then_some(cursor).flatten();
        let current = index
            .and_then(|index| view.rules.get(index))
            .cloned()
            .unwrap_or_default();
        let conditions = &current.conditions;
        let schedule = conditions.schedule.as_deref().unwrap_or_default();
        let mut fields = vec![
            Field::select(
                "schedule",
                "Orario",
                schedule_choices(&names, schedule, Some(ANY_SCHEDULE)),
            )
            .with_value(schedule)
            .hint(schedule_hint(
                &names,
                "La regola vale solo quando vale l'orario; tutte le condizioni compilate valgono insieme.",
            )),
        ];
        fields.extend(CONDITION_FIELD_TEXTS.iter().map(|spec| {
            let values = match spec.field {
                "classes" => &conditions.classes,
                "extensions" => &conditions.extensions,
                _ => &conditions.prefixes,
            };
            Field::text(spec.field, spec.label)
                .with_value(values.join(", "))
                .max_chars(400)
                .hint(format!("{} Per esempio {}.", spec.hint, spec.example))
        }));
        fields.extend(group_fields("trunks", &current.group, trunks.as_deref()));
        let title = match index {
            Some(index) => format!("Regola {} della rotta {route}", index + 1),
            None => format!("Nuova regola della rotta {route}"),
        };
        Ok(Overlay::Form(form_overlay(
            vec![outbound_rules::RULES_DESCRIPTION.to_string()],
            Form::new(&title, fields),
            Submit::RouteRule(RuleSave::Outbound {
                route: route.to_string(),
                rules: view.rules.clone(),
                index,
            }),
        )))
    })())
}

/// Gruppo del modulo, con l'errore sul campo dei trunk.
fn form_group(form: &Form, trunks_field: &str) -> Result<TrunkGroup, ManageError> {
    let trunks = parse_names(form.value(trunks_field));
    if let Some(message) = group_error(&trunks) {
        return Err(ManageError::at(trunks_field, &message));
    }
    Ok(TrunkGroup {
        trunks,
        strategy: TrunkStrategy::from_value(form.value("strategy")).unwrap_or_default(),
    })
}

/// La regola in uscita del modulo.
fn outbound_rule(form: &Form) -> Result<OutboundRule, ManageError> {
    let schedule = form.value("schedule").trim();
    let prefixes = parse_prefixes(form.value("prefixes"))
        .map_err(|message| ManageError::at("prefixes", message))?;
    Ok(OutboundRule {
        conditions: OutboundConditions {
            schedule: (!schedule.is_empty()).then(|| schedule.to_string()),
            classes: parse_names(form.value("classes")),
            extensions: parse_names(form.value("extensions")),
            prefixes,
        },
        group: form_group(form, "trunks")?,
    })
}

/// `rules` con `rule` al posto di quella in `index` (o in fondo).
fn with_rule<T: Clone>(rules: &[T], index: Option<usize>, rule: T) -> Vec<T> {
    let mut rules = rules.to_vec();
    match index.and_then(|index| rules.get_mut(index)) {
        Some(old) => *old = rule,
        None => rules.push(rule),
    }
    rules
}

// --- Moduli ----------------------------------------------------------------

pub fn op(save: &RuleSave, form: &Form) -> Result<Op, ManageError> {
    Ok(match save {
        RuleSave::Inbound {
            route,
            rules,
            index,
        } => Op::InboundRulesSet {
            name: route.clone(),
            rules: to_json(&with_rule(rules, *index, inbound_rule(form)?)),
        },
        RuleSave::Outbound {
            route,
            rules,
            index,
        } => Op::OutboundRulesSet {
            name: route.clone(),
            rules: to_json(&with_rule(rules, *index, outbound_rule(form)?)),
        },
        RuleSave::Fallback { route } => {
            let group = form_group(form, "fallback")?;
            Op::OutboundFallbackSet {
                name: route.clone(),
                trunks: group.trunks.join(","),
                strategy: group.strategy.value().to_string(),
            }
        }
    })
}

pub fn done(save: &RuleSave) -> String {
    match save {
        RuleSave::Inbound {
            route,
            index: Some(index),
            ..
        }
        | RuleSave::Outbound {
            route,
            index: Some(index),
            ..
        } => format!("Regola {} della rotta {route} salvata", index + 1),
        RuleSave::Inbound { route, .. } | RuleSave::Outbound { route, .. } => {
            format!("Regola aggiunta alla rotta {route}")
        }
        RuleSave::Fallback { route } => format!("Rotta {route}: gruppo «altrimenti» salvato"),
    }
}

/// La regola a parole mentre si scrive (come «Si legge» della web).
pub fn preview(save: &RuleSave, form: &Form) -> Vec<String> {
    let sentence = match save {
        RuleSave::Inbound { .. } => match inbound_rule(form) {
            Ok(rule) => inbound_rule_sentence(&rule),
            Err(_) => INBOUND_RULE_INCOMPLETE.to_string(),
        },
        RuleSave::Outbound { .. } => match outbound_rule(form) {
            Ok(rule) => outbound_rule_sentence(&rule),
            Err(_) => return vec![FIX_RULE_FIELDS.to_string()],
        },
        RuleSave::Fallback { .. } => match form_group(form, "fallback") {
            Ok(group) => group_text(&group.trunks, group.strategy),
            Err(_) => return Vec::new(),
        },
    };
    vec![format!("{RULE_SENTENCE_LABEL}{sentence}")]
}
