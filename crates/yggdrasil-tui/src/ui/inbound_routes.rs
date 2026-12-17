//! Sezione Rotte in entrata del tenant: elenco, dettaglio con le regole
//! orarie (`ui/route_rules.rs`), creazione e modifica (DID o "qualsiasi
//! numero", destinazioni da `inbound_route_options`) ed eliminazione, come
//! le pagine `/{t}/admin/inbound-routes`.

use crossterm::event::{KeyCode, KeyEvent};
use ratatui::text::Line;
use serde_json::Value;

use yggdrasil_ui::call_apps::DestinationContext;
use yggdrasil_ui::pages::inbound_routes::{
    ANY_DID_HINT, DELETE_DESCRIPTION, DID_HINT, NAME_HINT, destination_label, did_label,
    visible_inbound_routes,
};
use yggdrasil_ui::pages::manage::Sort;
use yggdrasil_ui::pages::outbound_routes::trunk_choices;
use yggdrasil_ui::server::{
    ANY_DID, AccessLevel, DestinationChoices, DestinationType, EXTERNAL_CLASS_REQUIRED,
    InboundFormOptions, InboundRouteInput, InboundRouteList, InboundRouteRow, InboundRulesView,
    ManageError, NOT_FOUND, Permissions, RefusedExit, RuleDestination, TrunkOption,
    UNSUPPORTED_DESTINATION,
};

use crate::protocol::{Op, RecordTarget};
use crate::ui::app::{Ctx, Effects, FormOverlay, Submit, decode};
use crate::ui::confirm::Confirm;
use crate::ui::destination::{
    Editor, Slot, class_field, is_external, read_class, read_slot, refused_lines, slot_fields,
};
use crate::ui::form::{Field, Form};
use crate::ui::layout::{KeyHint, error_style};
use crate::ui::manage::{
    DeleteInfo, DetailKey, Kind, Opened, Save, delete_confirm, fit, form_overlay, item, trunk_label,
};
use crate::ui::recordings;
use crate::ui::route_rules;
use crate::ui::shell::Section;

#[derive(Debug, Clone)]
pub struct InboundRoutes;

/// Valori del campo "Numero chiamato".
const DID_EXACT: &str = "exact";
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

/// Destinazione di una rotta e delle sue regole orarie.
pub(crate) const DESTINATION_SLOT: Slot = Slot {
    kind: "destination_type",
    target: "destination_number",
    priority: "destination_priority",
    greeting: None,
    label: "Destinazione",
    context: Some(DestinationContext::Route),
    optional: false,
};

/// Gli elenchi delle destinazioni dai dati del modulo.
pub(crate) fn destination_choices(options: &InboundFormOptions) -> DestinationChoices {
    DestinationChoices {
        extensions: options.extensions.clone(),
        queues: options.queues.clone(),
        ivrs: options.ivrs.clone(),
        ring_groups: options.ring_groups.clone(),
        sounds: options.sounds.clone(),
        voicemail: None,
        conferences: None,
        actuators: None,
        classes: options.classes.clone(),
    }
}

/// La destinazione di una rotta, com'è salvata.
fn row_destination(row: &InboundRouteRow) -> RuleDestination {
    RuleDestination {
        kind: row.destination_type.value().to_string(),
        number: row.destination_number.clone(),
        priority: row.destination_priority,
        greeting: None,
    }
}

fn route_fields(
    options: &InboundFormOptions,
    row: Option<&InboundRouteRow>,
    destination: &RuleDestination,
) -> Vec<Field> {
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
    fields.extend(slot_fields(
        &DESTINATION_SLOT,
        destination,
        &destination_choices(options),
    ));
    fields.push(class_field(
        row.and_then(|r| r.external_class.as_deref())
            .unwrap_or_default(),
        &options.classes,
    ));
    fields
}

/// Modulo di una rotta (`row`: quella da modificare).
fn route_overlay(
    title: &str,
    mut fields: Vec<Field>,
    options: &InboundFormOptions,
    row: Option<&InboundRouteRow>,
    rules_external: bool,
) -> FormOverlay {
    let destination = row.map_or_else(
        || RuleDestination::new(DestinationType::Extension, ""),
        row_destination,
    );
    fields.extend(route_fields(options, row, &destination));
    let save = row.map_or(Save::Create, |row| Save::Update(row.name.clone()));
    let mut overlay = form_overlay(
        Vec::new(),
        Form::new(title, fields),
        Submit::InboundRoute(save, rules_external),
    );
    overlay.editor = Some(Box::new(Editor::new(
        destination_choices(options),
        vec![(DESTINATION_SLOT, destination)],
    )));
    overlay
}

impl Kind for InboundRoutes {
    type List = InboundRouteList;
    type Row = InboundRouteRow;
    type Detail = InboundRouteRow;
    /// Regole orarie (`None`: la rotta non esiste più).
    type Extra = Option<InboundRulesView>;

    const SECTION: Section = Section::InboundRoutes;
    const EDIT_LAST_OPTIONAL: bool = true;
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
        lines.push(item(
            "Classe uscite esterne",
            route.external_class.as_deref().unwrap_or("—"),
        ));
        lines
    }

    fn extra_op(key: &str) -> Option<Op> {
        Some(Op::InboundRouteRules {
            name: key.to_string(),
        })
    }

    fn more_ops(key: &str) -> Vec<Op> {
        vec![Op::InboundRouteRefused {
            name: key.to_string(),
        }]
    }

    fn extra_lines(opened: &Opened<Self>, _ctx: &Ctx) -> Vec<Line<'static>> {
        let mut lines = Vec::new();
        let route = opened.detail;
        let external =
            is_external(&row_destination(route)) || rules(opened).is_some_and(rules_go_outside);
        if external && route.external_class.is_none() {
            lines.push(Line::raw(""));
            lines.push(Line::styled(EXTERNAL_CLASS_REQUIRED, error_style()));
        }
        let refused: Vec<RefusedExit> = opened
            .more
            .first()
            .cloned()
            .flatten()
            .and_then(|value| decode(value).ok())
            .unwrap_or_default();
        if !refused.is_empty() {
            lines.push(Line::raw(""));
            lines.extend(refused_lines(&refused));
        }
        lines.extend(route_rules::inbound_lines(rules(opened)));
        lines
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
                let class_saved = opened.detail.external_class.is_some();
                route_rules::inbound_fetched(
                    code,
                    opened.key,
                    view,
                    class_saved,
                    opened.cursor,
                    fetched,
                )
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
        let name = vec![Field::text("name", "Nome").max_chars(64).hint(NAME_HINT)];
        Ok(route_overlay(
            "Nuova rotta in entrata",
            name,
            &options,
            None,
            false,
        ))
    }

    /// Dati freschi, elenchi e regole: una regola esterna rende obbligatoria
    /// la classe anche con una destinazione interna.
    fn edit_fetch(key: &str) -> Vec<Op> {
        vec![
            Self::detail_op(key),
            Op::InboundRouteOptions,
            Op::InboundRouteRules {
                name: key.to_string(),
            },
            recordings::options_op(RecordTarget::InboundRoute, key),
        ]
    }

    fn edit_form(row: &InboundRouteRow, fetched: Vec<Value>) -> Result<FormOverlay, ManageError> {
        let mut fetched = fetched.into_iter();
        let fresh: Option<InboundRouteRow> = fetched.next().map(decode).transpose()?.flatten();
        let Some(fresh) = fresh else {
            return Err(ManageError::general(NOT_FOUND));
        };
        let options = options(fetched.next())?;
        let view: Option<InboundRulesView> = fetched.next().map(decode).transpose()?.flatten();
        let record = recordings::view(fetched.next());
        let mut overlay = route_overlay(
            &format!("Modifica rotta {}", row.name),
            Vec::new(),
            &options,
            Some(&fresh),
            view.as_ref().is_some_and(rules_go_outside),
        );
        recordings::extend_overlay(&mut overlay, RecordTarget::InboundRoute, record.as_ref());
        Ok(overlay)
    }
}

/// Una regola oraria esce verso un numero esterno.
fn rules_go_outside(view: &InboundRulesView) -> bool {
    view.rules.iter().any(|rule| is_external(&rule.destination))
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

/// Operazione del modulo di una rotta in entrata: destinazione e classe
/// insieme (`full_editor`), così un rifiuto non lascia la classe cambiata.
/// La classe serve se esce verso un numero esterno la destinazione o una
/// regola oraria (`rules_external`). Una destinazione che il pannello non
/// sa leggere non si riscrive.
pub fn op(save: &Save, rules_external: bool, form: &Form) -> Result<Op, ManageError> {
    let did = if form.value("did_mode") == ANY_DID {
        ANY_DID.to_string()
    } else {
        form.value("did").trim().to_string()
    };
    let destination = read_slot(form, &DESTINATION_SLOT)?;
    if destination.kind == DestinationType::Unsupported.value() {
        return Err(ManageError::at(
            DESTINATION_SLOT.kind,
            UNSUPPORTED_DESTINATION,
        ));
    }
    let class = read_class(form, is_external(&destination) || rules_external)?;
    let input = |name: String| InboundRouteInput {
        name,
        trunk: form.value("trunk").trim().to_string(),
        did: did.clone(),
        destination_type: destination.kind.clone(),
        destination_number: destination.number.clone(),
        destination_priority: destination.priority.map(|p| p.to_string()),
        external_class: (!class.is_empty()).then(|| class.clone()),
        full_editor: true,
    };
    Ok(match save {
        Save::Create => Op::InboundRouteCreate {
            input: input(form.value("name").trim().to_string()),
        },
        Save::Update(name) => recordings::with_options(
            Op::InboundRouteUpdate {
                input: input(name.clone()),
            },
            RecordTarget::InboundRoute,
            name,
            form,
        ),
    })
}

pub fn done(save: &Save, form: &Form) -> String {
    match save {
        Save::Create => format!("Rotta {} creata", form.value("name").trim()),
        Save::Update(name) => format!("Rotta {name}: modifiche salvate"),
    }
}
