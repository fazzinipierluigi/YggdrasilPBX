//! Sezione Rotte in entrata del tenant: elenco, dettaglio con le regole
//! orarie (`ui/route_rules.rs`), creazione e modifica (DID o "qualsiasi
//! numero", destinazioni da `inbound_route_options`) ed eliminazione, come
//! le pagine `/{t}/admin/inbound-routes`.

use crossterm::event::{KeyCode, KeyEvent};
use ratatui::text::Line;
use serde_json::Value;

use yggdrasil_ui::pages::inbound_routes::{
    ANY_DID_HINT, DELETE_DESCRIPTION, DID_HINT, NAME_HINT, destination_choices, destination_label,
    did_label, visible_inbound_routes,
};
use yggdrasil_ui::pages::manage::Sort;
use yggdrasil_ui::pages::outbound_routes::trunk_choices;
use yggdrasil_ui::server::{
    ANY_DID, AccessLevel, DestinationType, InboundFormOptions, InboundRouteInput, InboundRouteList,
    InboundRouteRow, InboundRulesView, ManageError, Permissions, TrunkOption,
};

use crate::protocol::Op;
use crate::ui::app::{Ctx, Effects, FormOverlay, Submit, decode};
use crate::ui::confirm::Confirm;
use crate::ui::form::{Field, Form};
use crate::ui::layout::{KeyHint, error_style};
use crate::ui::manage::{
    DeleteInfo, DetailKey, Kind, Opened, Save, delete_confirm, fit, form_overlay, item, trunk_label,
};
use crate::ui::route_rules;
use crate::ui::shell::Section;

#[derive(Debug, Clone)]
pub struct InboundRoutes;

/// Valori del campo "Numero chiamato".
const DID_EXACT: &str = "exact";
const DESTINATION_HINT: &str = "L'interno che squilla o la coda che distribuisce la chiamata.";
const DESTINATION_TEXT_HINT: &str = "Non hai accesso all'elenco degli interni o delle code: scegli il tipo e scrivi il numero della destinazione.";
const TRUNK_HINT: &str = "Il trunk da cui arrivano le chiamate per questo numero.";
const TRUNK_TEXT_HINT: &str = "Non hai accesso all'elenco dei trunk: scrivi il nome del trunk (te lo dice chi gestisce i trunk).";

fn trunk_field(trunks: Option<Vec<TrunkOption>>, current: &str) -> Field {
    match trunks {
        Some(trunks) => {
            let (trunks, chosen) = trunk_choices(trunks, current);
            Field::select(
                "trunk",
                "Trunk",
                trunks.iter().map(|t| (t.name.clone(), t.label())).collect(),
            )
            .with_value(chosen)
            .hint(TRUNK_HINT)
        }
        None => Field::text("trunk", "Trunk")
            .with_value(current)
            .max_chars(64)
            .hint(TRUNK_TEXT_HINT),
    }
}

/// Chiave della destinazione nella scelta unica: "extension:100".
fn destination_key(kind: DestinationType, number: &str) -> String {
    format!("{}:{number}", kind.value())
}

/// Campi della destinazione: con gli elenchi di interni e code una sola
/// scelta ("Interno 100 · Reception", "Coda 500 · Assistenza"), con il
/// numero attuale segnato se non esiste più; senza uno dei due elenchi il
/// tipo e il numero da scrivere, come la web. Servono anche alle regole
/// orarie.
pub(crate) fn destination_fields(
    options: &InboundFormOptions,
    kind: DestinationType,
    number: &str,
) -> Vec<Field> {
    let current = |choice: DestinationType| if choice == kind { number } else { "" };
    let extensions = destination_choices(
        options.extensions.clone(),
        current(DestinationType::Extension),
    );
    let queues = destination_choices(options.queues.clone(), current(DestinationType::Queue));
    let type_options: Vec<(String, String)> = DestinationType::TUI
        .iter()
        .map(|choice| (choice.value().to_string(), choice.label().to_string()))
        .collect();
    match (extensions, queues) {
        (Some(extensions), Some(queues)) => {
            let choices: Vec<(String, String)> = extensions
                .into_iter()
                .map(|(n, label)| (DestinationType::Extension, n, label))
                .chain(
                    queues
                        .into_iter()
                        .map(|(n, label)| (DestinationType::Queue, n, label)),
                )
                .map(|(choice, n, label)| {
                    (
                        destination_key(choice, &n),
                        format!("{} {label}", choice.label()),
                    )
                })
                .collect();
            let hint = if choices.is_empty() {
                "Non ci sono interni né code: creane prima uno."
            } else {
                DESTINATION_HINT
            };
            let mut field = Field::select("destination_number", "Destinazione", choices).hint(hint);
            if !number.is_empty() {
                field = field.with_value(destination_key(kind, number));
            }
            vec![field]
        }
        _ => vec![
            Field::select("destination_type", "Tipo di destinazione", type_options)
                .with_value(kind.value())
                .hint(DESTINATION_TEXT_HINT),
            Field::text("destination_number", "Numero destinazione")
                .with_value(number)
                .max_chars(64)
                .hint(DESTINATION_TEXT_HINT),
        ],
    }
}

fn route_fields(options: InboundFormOptions, row: Option<&InboundRouteRow>) -> Vec<Field> {
    let trunk = row.map_or("", |r| r.trunk.as_str());
    let did = row.map_or("", |r| r.did.as_str());
    let any = did == ANY_DID;
    let mut fields = vec![
        trunk_field(options.trunks.clone(), trunk),
        Field::select(
            "did_mode",
            "Numero chiamato",
            vec![
                (DID_EXACT.to_string(), "Numero esatto".to_string()),
                (ANY_DID.to_string(), "Qualsiasi numero".to_string()),
            ],
        )
        .with_value(if any { ANY_DID } else { DID_EXACT })
        .option_hints(vec![
            (DID_EXACT.to_string(), DID_HINT.to_string()),
            (ANY_DID.to_string(), ANY_DID_HINT.to_string()),
        ]),
        Field::text("did", "Numero (DID)")
            .with_value(if any { "" } else { did })
            .max_chars(21)
            .hint(DID_HINT),
    ];
    let (kind, number) = row.map_or((DestinationType::Extension, ""), |r| {
        (r.destination_type, r.destination_number.as_str())
    });
    fields.extend(destination_fields(&options, kind, number));
    fields
}

impl Kind for InboundRoutes {
    type List = InboundRouteList;
    type Row = InboundRouteRow;
    type Detail = InboundRouteRow;
    /// Regole orarie (`None`: la rotta non esiste più).
    type Extra = Option<InboundRulesView>;

    const SECTION: Section = Section::InboundRoutes;
    const NOUN: (&'static str, &'static str) = ("rotta", "rotte");
    const EMPTY_TITLE: &'static str = "Nessuna rotta in entrata";
    const EMPTY_WRITE: &'static str = "Crea la prima rotta (tasto n) per far arrivare le chiamate dei tuoi numeri a un interno o a una coda.";
    const EMPTY_READ: &'static str =
        "Non ci sono ancora rotte in entrata. Chiedi a un amministratore di crearle.";

    fn level(permissions: &Permissions) -> AccessLevel {
        permissions.routes
    }

    fn list_op() -> Op {
        Op::InboundRoutesList
    }

    fn detail_op(key: &str) -> Op {
        Op::InboundRouteGet {
            name: key.to_string(),
        }
    }

    fn rows(list: &InboundRouteList) -> &[InboundRouteRow] {
        &list.rows
    }

    fn visible(list: &InboundRouteList, query: &str) -> Vec<InboundRouteRow> {
        visible_inbound_routes(&list.rows, query, Sort::from_query(None))
    }

    fn key(row: &InboundRouteRow) -> &str {
        &row.name
    }

    fn header(_list: &InboundRouteList) -> String {
        format!(
            "{} {} {} Destinazione",
            fit("Nome", 13),
            fit("Trunk", 11),
            fit("Numero", 16)
        )
    }

    fn row_line(row: &InboundRouteRow, _list: &InboundRouteList) -> Line<'static> {
        Line::raw(format!(
            "{} {} {} {}",
            fit(&row.name, 13),
            fit(&trunk_label(&row.trunk, row.trunk_state), 11),
            fit(&did_label(&row.did), 16),
            fit(
                &destination_label(row.destination_type, &row.destination_number),
                18
            ),
        ))
    }

    fn detail_title(key: &str) -> String {
        format!("Rotta in entrata {key}")
    }

    fn detail_lines(route: &InboundRouteRow, _ctx: &Ctx) -> Vec<Line<'static>> {
        let mut lines = Vec::new();
        if let Some(warning) = route
            .trunk_state
            .and_then(|state| state.warning(&route.trunk))
        {
            lines.push(Line::styled(warning, error_style()));
            lines.push(Line::raw(""));
        }
        lines.push(item("Nome", route.name.clone()));
        lines.push(item("Trunk", trunk_label(&route.trunk, route.trunk_state)));
        lines.push(item("Numero chiamato", did_label(&route.did)));
        lines.push(item(
            "Destinazione",
            destination_label(route.destination_type, &route.destination_number),
        ));
        lines
    }

    fn extra_op(key: &str) -> Option<Op> {
        Some(Op::InboundRouteRules {
            name: key.to_string(),
        })
    }

    fn extra_lines(opened: &Opened<Self>, _ctx: &Ctx) -> Vec<Line<'static>> {
        route_rules::inbound_lines(rules(opened))
    }

    fn items(opened: &Opened<Self>) -> Vec<Line<'static>> {
        route_rules::inbound_items(rules(opened))
    }

    fn after_items(opened: &Opened<Self>, _ctx: &Ctx) -> Vec<Line<'static>> {
        route_rules::inbound_after(rules(opened))
    }

    fn detail_key(key: KeyEvent, opened: &Opened<Self>) -> Option<DetailKey> {
        route_rules::inbound_key(key, opened.key, rules(opened)?, opened.cursor)
    }

    fn detail_hints(opened: &Opened<Self>) -> Vec<KeyHint> {
        if rules(opened).is_some() {
            route_rules::rule_hints(opened.cursor)
        } else {
            Vec::new()
        }
    }

    fn detail_fetched(code: KeyCode, opened: &Opened<Self>, fetched: Vec<Value>) -> Effects {
        match rules(opened) {
            Some(view) => {
                route_rules::inbound_fetched(code, opened.key, view, opened.cursor, fetched)
            }
            None => Effects::default(),
        }
    }

    fn delete_confirm(key: &str, _blockers: Option<Value>) -> Confirm {
        delete_confirm(DeleteInfo {
            question: format!("Eliminare la rotta {key}?"),
            description: DELETE_DESCRIPTION,
            subject: "la rotta",
            inbound: Vec::new(),
            outbound: Vec::new(),
            hidden: 0,
            blocked_description: None,
            warning: None,
            op: Op::InboundRouteDelete {
                name: key.to_string(),
            },
            done: format!("Rotta {key} eliminata"),
        })
    }

    fn new_fetch() -> Option<Op> {
        Some(Op::InboundRouteOptions)
    }

    fn new_form(fetched: Option<Value>) -> Result<FormOverlay, ManageError> {
        let options = options(fetched)?;
        let mut all = vec![Field::text("name", "Nome").max_chars(64).hint(NAME_HINT)];
        all.extend(route_fields(options, None));
        Ok(form_overlay(
            Vec::new(),
            Form::new("Nuova rotta in entrata", all),
            Submit::InboundRoute(Save::Create),
        ))
    }

    fn edit_fetch(_key: &str) -> Vec<Op> {
        vec![Op::InboundRouteOptions]
    }

    fn edit_form(row: &InboundRouteRow, fetched: Vec<Value>) -> Result<FormOverlay, ManageError> {
        let fetched = fetched.into_iter().next();
        let options = options(fetched)?;
        Ok(form_overlay(
            Vec::new(),
            Form::new(
                &format!("Modifica rotta {}", row.name),
                route_fields(options, Some(row)),
            ),
            Submit::InboundRoute(Save::Update(row.name.clone())),
        ))
    }
}

/// Regole orarie lette.
fn rules<'a>(opened: &Opened<'a, InboundRoutes>) -> Option<&'a InboundRulesView> {
    opened.extra.and_then(Option::as_ref)
}

fn options(fetched: Option<Value>) -> Result<InboundFormOptions, ManageError> {
    match fetched {
        Some(value) => decode(value),
        None => Ok(InboundFormOptions {
            ..InboundFormOptions::default()
        }),
    }
}

/// Tipo e numero della destinazione dei campi di [`destination_fields`]:
/// con la scelta unica "tipo:numero", altrimenti tipo e numero scritto.
pub(crate) fn destination_value(form: &Form) -> (String, String) {
    match form.field("destination_type") {
        Some(_) => (
            form.value("destination_type").to_string(),
            form.value("destination_number").trim().to_string(),
        ),
        None => match form.value("destination_number").split_once(':') {
            Some((kind, number)) => (kind.to_string(), number.to_string()),
            None => (
                DestinationType::Extension.value().to_string(),
                String::new(),
            ),
        },
    }
}

/// Operazione del modulo di una rotta in entrata.
pub fn op(save: &Save, form: &Form) -> Result<Op, ManageError> {
    let did = if form.value("did_mode") == ANY_DID {
        ANY_DID.to_string()
    } else {
        form.value("did").trim().to_string()
    };
    let (destination_type, destination_number) = destination_value(form);
    let input = |name: String| InboundRouteInput {
        name,
        trunk: form.value("trunk").trim().to_string(),
        did: did.clone(),
        destination_type: destination_type.clone(),
        destination_number: destination_number.clone(),
        destination_priority: None,
        external_class: None,
        full_editor: false,
    };
    Ok(match save {
        Save::Create => Op::InboundRouteCreate {
            input: input(form.value("name").trim().to_string()),
        },
        Save::Update(name) => Op::InboundRouteUpdate {
            input: input(name.clone()),
        },
    })
}

pub fn done(save: &Save, form: &Form) -> String {
    match save {
        Save::Create => format!("Rotta {} creata", form.value("name").trim()),
        Save::Update(name) => format!("Rotta {name}: modifiche salvate"),
    }
}
