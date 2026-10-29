//! Sezione Rotte in uscita del tenant: elenco in ordine di valutazione con
//! riordino (`K`/`J`), dettaglio, creazione e modifica con l'anteprima di
//! un numero di prova ed eliminazione, come le pagine
//! `/{t}/admin/outbound-routes`.

use crossterm::event::KeyCode;
use ratatui::text::Line;
use serde_json::Value;

use yggdrasil_ui::pages::outbound_routes::{
    CALLER_ID_HINT, DELETE_DESCRIPTION, NAME_HINT, PATTERN_HINT, PREPEND_HINT, PRIORITY_HINT,
    PreviewOutcome, STRIP_HINT, preview_outcome, trunk_choices, visible_outbound_routes,
};
use yggdrasil_ui::route_preview::{MAX_STRIP, describe_pattern, parse_strip, transformation_label};
use yggdrasil_ui::server::{
    AccessLevel, INVALID_PRIORITY, INVALID_STRIP, MOVE_DOWN, MOVE_UP, ManageError,
    OutboundFormOptions, OutboundRouteDetail, OutboundRouteInput, OutboundRouteList,
    OutboundRouteRow, Permissions,
};

use crate::protocol::Op;
use crate::ui::app::{Ctx, Effects, FormOverlay, Submit, decode};
use crate::ui::confirm::Confirm;
use crate::ui::form::{Field, Form};
use crate::ui::layout::{KeyHint, error_style, muted_style};
use crate::ui::manage::{
    DeleteInfo, Kind, Save, delete_confirm, fit, form_overlay, item, trunk_label,
};
use crate::ui::shell::Section;

#[derive(Debug, Clone)]
pub struct OutboundRoutes;

const TRUNK_HINT: &str = "Il trunk da cui escono le chiamate prese da questa rotta.";
const TRUNK_TEXT_HINT: &str = "Non hai accesso all'elenco dei trunk: scrivi il nome del trunk da usare (te lo dice chi gestisce i trunk).";
const TEST_HINT: &str = "Un numero come lo comporrebbe un interno: sotto vedi se la rotta lo prende e che numero esce sul trunk. Non viene salvato.";

/// Campo del trunk: scelta fra i trunk del tenant, o testo senza permesso
/// sui trunk (come la web).
fn trunk_field(trunks: Option<Vec<yggdrasil_ui::server::TrunkOption>>, current: &str) -> Field {
    match trunks {
        Some(trunks) => {
            let (trunks, chosen) = trunk_choices(trunks, current);
            let hint = if trunks.is_empty() {
                "Non ci sono trunk: aggiungi prima un trunk nella sezione Trunk."
            } else {
                TRUNK_HINT
            };
            Field::select(
                "trunk",
                "Trunk",
                trunks.iter().map(|t| (t.name.clone(), t.label())).collect(),
            )
            .with_value(chosen)
            .hint(hint)
        }
        None => Field::text("trunk", "Trunk")
            .with_value(current)
            .max_chars(64)
            .hint(TRUNK_TEXT_HINT),
    }
}

struct Values<'a> {
    pattern: &'a str,
    strip: String,
    prepend: &'a str,
    priority: String,
    trunk: &'a str,
    caller_id: &'a str,
}

fn route_fields(values: Values, options: OutboundFormOptions) -> Vec<Field> {
    vec![
        Field::text("pattern", "Pattern")
            .with_value(values.pattern)
            .max_chars(40)
            .hint(PATTERN_HINT),
        Field::text("strip", "Cifre da togliere")
            .with_value(values.strip)
            .max_chars(2)
            .hint(STRIP_HINT),
        Field::text("prepend", "Prefisso")
            .with_value(values.prepend)
            .max_chars(20)
            .hint(PREPEND_HINT),
        Field::text("test_number", "Numero di prova")
            .max_chars(40)
            .hint(TEST_HINT),
        trunk_field(options.trunks, values.trunk),
        Field::text("priority", "Priorità")
            .with_value(values.priority)
            .max_chars(10)
            .hint(PRIORITY_HINT),
        Field::text("caller_id", "CallerID")
            .with_value(values.caller_id)
            .max_chars(20)
            .hint(CALLER_ID_HINT),
    ]
}

impl Kind for OutboundRoutes {
    type List = OutboundRouteList;
    type Row = OutboundRouteRow;
    type Detail = OutboundRouteDetail;

    const SECTION: Section = Section::OutboundRoutes;
    const NOUN: (&'static str, &'static str) = ("rotta", "rotte");
    const EMPTY_TITLE: &'static str = "Nessuna rotta in uscita";
    const EMPTY_WRITE: &'static str =
        "Crea la prima rotta (tasto n) per far uscire le chiamate verso l'esterno da un trunk.";
    const EMPTY_READ: &'static str =
        "Non ci sono ancora rotte in uscita. Chiedi a un amministratore di crearle.";

    fn level(permissions: &Permissions) -> AccessLevel {
        permissions.routes
    }

    fn list_op() -> Op {
        Op::OutboundRoutesList
    }

    fn detail_op(key: &str) -> Op {
        Op::OutboundRouteGet {
            name: key.to_string(),
        }
    }

    fn rows(list: &OutboundRouteList) -> &[OutboundRouteRow] {
        &list.rows
    }

    fn visible(list: &OutboundRouteList, query: &str) -> Vec<OutboundRouteRow> {
        visible_outbound_routes(&list.rows, query)
    }

    fn key(row: &OutboundRouteRow) -> &str {
        &row.name
    }

    fn summary(_list: &OutboundRouteList) -> Vec<Line<'static>> {
        vec![Line::styled(
            "In ordine di valutazione: vince la prima rotta il cui pattern prende il numero.",
            muted_style(),
        )]
    }

    fn header(_list: &OutboundRouteList) -> String {
        format!(
            "{} {} {} Trasformazione",
            fit("Nome", 11),
            fit("Pattern", 9),
            fit("Trunk", 11)
        )
    }

    fn row_line(row: &OutboundRouteRow, _list: &OutboundRouteList) -> Line<'static> {
        Line::raw(format!(
            "{} {} {} {}",
            fit(&row.name, 11),
            fit(&row.pattern, 9),
            fit(&trunk_label(&row.trunk, row.trunk_state), 11),
            fit(&transformation_label(row.strip, &row.prepend), 28),
        ))
    }

    fn detail_title(key: &str) -> String {
        format!("Rotta in uscita {key}")
    }

    fn detail_lines(detail: &OutboundRouteDetail, _ctx: &Ctx) -> Vec<Line<'static>> {
        let route = &detail.route;
        let mut lines = Vec::new();
        if let Some(warning) = route
            .trunk_state
            .and_then(|state| state.warning(&route.trunk))
        {
            lines.push(Line::styled(warning, error_style()));
            lines.push(Line::raw(""));
        }
        lines.push(item(
            "Posizione",
            format!(
                "{} di {} nell'ordine di valutazione",
                detail.position, detail.total
            ),
        ));
        lines.push(item("Priorità", route.priority.to_string()));
        lines.push(item("Pattern", route.pattern.clone()));
        if let Some(description) = describe_pattern(&route.pattern) {
            lines.push(Line::styled(format!("  {description}"), muted_style()));
        }
        lines.push(item(
            "Trasformazione",
            transformation_label(route.strip, &route.prepend),
        ));
        lines.push(item("Trunk", trunk_label(&route.trunk, route.trunk_state)));
        lines.push(item(
            "CallerID",
            route.caller_id.clone().unwrap_or_else(|| "—".to_string()),
        ));
        lines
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
            op: Op::OutboundRouteDelete {
                name: key.to_string(),
            },
            done: format!("Rotta {key} eliminata"),
        })
    }

    fn new_fetch() -> Option<Op> {
        Some(Op::OutboundRouteOptions)
    }

    fn new_form(fetched: Option<Value>) -> Result<FormOverlay, ManageError> {
        let options: OutboundFormOptions = match fetched {
            Some(value) => decode(value)?,
            None => OutboundFormOptions {
                trunks: None,
                next_priority: 0,
            },
        };
        let mut all = vec![Field::text("name", "Nome").max_chars(64).hint(NAME_HINT)];
        all.extend(route_fields(
            Values {
                pattern: "",
                strip: "0".to_string(),
                prepend: "",
                priority: options.next_priority.to_string(),
                trunk: "",
                caller_id: "",
            },
            options,
        ));
        Ok(form_overlay(
            Vec::new(),
            Form::new("Nuova rotta in uscita", all),
            Submit::OutboundRoute(Save::Create),
        ))
    }

    fn edit_fetch(_key: &str) -> Option<Op> {
        Some(Op::OutboundRouteOptions)
    }

    fn edit_form(
        row: &OutboundRouteRow,
        fetched: Option<Value>,
    ) -> Result<FormOverlay, ManageError> {
        let options: OutboundFormOptions = match fetched {
            Some(value) => decode(value)?,
            None => OutboundFormOptions {
                trunks: None,
                next_priority: row.priority,
            },
        };
        Ok(form_overlay(
            Vec::new(),
            Form::new(
                &format!("Modifica rotta {}", row.name),
                route_fields(
                    Values {
                        pattern: &row.pattern,
                        strip: row.strip.to_string(),
                        prepend: &row.prepend,
                        priority: row.priority.to_string(),
                        trunk: &row.trunk,
                        caller_id: row.caller_id.as_deref().unwrap_or_default(),
                    },
                    options,
                ),
            ),
            Submit::OutboundRoute(Save::Update(row.name.clone())),
        ))
    }

    /// `K` più in alto (provata prima), `J` più in basso.
    fn extra_key(
        code: KeyCode,
        row: &OutboundRouteRow,
        list: &OutboundRouteList,
    ) -> Option<Effects> {
        let position = list.rows.iter().position(|r| r.name == row.name)?;
        let (direction, word) = match code {
            KeyCode::Char('K') if position > 0 => (MOVE_UP, "più in alto"),
            KeyCode::Char('J') if position + 1 < list.rows.len() => (MOVE_DOWN, "più in basso"),
            _ => return None,
        };
        Some(Effects::command(
            Op::OutboundRouteMove {
                name: row.name.clone(),
                direction: direction.to_string(),
            },
            format!("Rotta {} spostata {word}", row.name),
        ))
    }

    fn extra_hints(_row: &OutboundRouteRow, _list: &OutboundRouteList) -> Vec<KeyHint> {
        vec![("K J", "sposta")]
    }
}

/// Operazione del modulo di una rotta in uscita; priorità e cifre da
/// togliere devono essere numeri validi (come i campi della web).
pub fn op(save: &Save, form: &Form) -> Result<Op, ManageError> {
    let priority = form.value("priority").trim();
    if priority.parse::<u32>().is_err() {
        return Err(ManageError::at("priority", INVALID_PRIORITY));
    }
    let Some(strip) = parse_strip(form.value("strip")) else {
        return Err(ManageError::at("strip", INVALID_STRIP));
    };
    let input = |name: String| OutboundRouteInput {
        name,
        priority: priority.to_string(),
        pattern: form.value("pattern").trim().to_string(),
        strip: strip.to_string(),
        prepend: form.value("prepend").trim().to_string(),
        trunk: form.value("trunk").trim().to_string(),
        caller_id: form.value("caller_id").trim().to_string(),
    };
    Ok(match save {
        Save::Create => Op::OutboundRouteCreate {
            input: input(form.value("name").trim().to_string()),
        },
        Save::Update(name) => Op::OutboundRouteUpdate {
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

/// Anteprima del numero di prova con i valori attuali del modulo (stessa
/// regola del dialplan, come la web).
pub fn preview(form: &Form) -> Vec<String> {
    let outcome = preview_outcome(
        form.value("pattern"),
        form.value("strip"),
        form.value("prepend"),
        form.value("test_number"),
    );
    let text = match outcome {
        PreviewOutcome::NoNumber => "Scrivi un numero di prova per vedere se la rotta lo prende e che numero esce sul trunk.".to_string(),
        PreviewOutcome::InvalidStrip => {
            format!("Le cifre da togliere devono essere un numero da 0 a {MAX_STRIP}.")
        }
        PreviewOutcome::NothingLeft(dialed) => format!(
            "La rotta prende {dialed}, ma non resta nessuna cifra da mandare sul trunk: la chiamata fallirebbe. Togli meno cifre o aggiungi un prefisso."
        ),
        PreviewOutcome::Out(dialed, out) => {
            format!("La rotta prende {dialed}: sul trunk esce {out}.")
        }
        PreviewOutcome::NoMatch(dialed) => {
            format!("Il pattern non prende {dialed}: questa rotta lo lascia alle altre.")
        }
    };
    vec![format!("Anteprima: {text}")]
}
