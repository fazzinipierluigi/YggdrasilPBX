//! Sezione Classi di servizio del tenant: elenco con le rotte permesse,
//! dettaglio con gli interni che usano la classe, creazione e modifica
//! (rotte a scelta multipla con ricerca) ed eliminazione, come le pagine
//! `/{t}/admin/classes`. Si vedono con `Routes: Elenco` (dettaglio
//! compreso) e si gestiscono con `Routes: Scrittura`.

use ratatui::text::Line;
use serde_json::Value;

use yggdrasil_ui::pages::classes::{
    DELETE_DESCRIPTION, DESCRIPTION_HINT, NAME_HINT, NO_ROUTES, routes_preview, visible_classes,
};
use yggdrasil_ui::pages::manage::{Sort, count_label};
use yggdrasil_ui::server::{
    AccessLevel, ClassDetail, ClassInfo, ClassInput, ManageError, Permissions, RouteOption,
    join_members,
};

use crate::protocol::Op;
use crate::ui::app::{Ctx, FormOverlay, Submit, decode};
use crate::ui::confirm::Confirm;
use crate::ui::form::{Field, Form};
use crate::ui::manage::{
    DeleteInfo, Kind, Save, clip, delete_confirm, fit, form_overlay, heading, item,
};
use crate::ui::shell::Section;

#[derive(Debug, Clone)]
pub struct Classes;

const ROUTES_HINT: &str = "Le rotte in uscita che gli interni con questa classe possono usare; nessuna: solo chiamate interne. Scrivi per filtrare l'elenco, ←→ per scorrerlo, Spazio per scegliere o togliere.";

/// Campo delle rotte permesse: le rotte in uscita del tenant con il loro
/// pattern.
fn routes_field(options: &[RouteOption], chosen: &[String]) -> Field {
    let choices = options
        .iter()
        .map(|option| {
            (
                option.name.clone(),
                format!("{} · {}", option.name, option.pattern),
            )
        })
        .collect();
    Field::multi("allowed_routes", "Rotte permesse", choices)
        .with_chosen(chosen.to_vec())
        .hint(ROUTES_HINT)
}

fn route_options(fetched: Option<Value>) -> Result<Vec<RouteOption>, ManageError> {
    Ok(fetched.map(decode).transpose()?.unwrap_or_default())
}

impl Kind for Classes {
    type List = Vec<ClassInfo>;
    type Row = ClassInfo;
    type Detail = ClassDetail;
    type Extra = ();

    const SECTION: Section = Section::Classes;
    const DETAIL_LEVEL: AccessLevel = AccessLevel::Elenco;
    const NOUN: (&'static str, &'static str) = ("classe", "classi");
    const EMPTY_TITLE: &'static str = "Nessuna classe di servizio";
    const EMPTY_WRITE: &'static str = "Crea una classe (tasto n) per limitare le rotte in uscita di alcuni interni, per esempio per togliere l'estero.";
    const EMPTY_READ: &'static str =
        "Non ci sono classi di servizio: ogni interno può usare tutte le rotte in uscita.";

    fn level(permissions: &Permissions) -> AccessLevel {
        permissions.routes
    }

    fn list_op() -> Op {
        Op::ClassesList
    }

    fn detail_op(key: &str) -> Op {
        Op::ClassGet {
            name: key.to_string(),
        }
    }

    fn rows(list: &Vec<ClassInfo>) -> &[ClassInfo] {
        list
    }

    fn visible(list: &Vec<ClassInfo>, query: &str) -> Vec<ClassInfo> {
        visible_classes(list, query, Sort::from_query(None))
    }

    fn key(row: &ClassInfo) -> &str {
        &row.name
    }

    fn header(_list: &Vec<ClassInfo>) -> String {
        format!(
            "{} {} {}",
            fit("Nome", 12),
            fit("Descrizione", 18),
            "Rotte permesse"
        )
    }

    fn row_line(row: &ClassInfo, _list: &Vec<ClassInfo>) -> Line<'static> {
        Line::raw(format!(
            "{} {} {}",
            fit(&row.name, 12),
            fit(row.description.as_deref().unwrap_or("—"), 18),
            clip(&routes_preview(&row.allowed_routes), 29),
        ))
    }

    fn detail_title(key: &str) -> String {
        format!("Classe {key}")
    }

    fn detail_lines(detail: &ClassDetail, _ctx: &Ctx) -> Vec<Line<'static>> {
        let mut lines = vec![
            item("Nome", detail.name.clone()),
            item(
                "Descrizione",
                detail
                    .description
                    .clone()
                    .unwrap_or_else(|| "—".to_string()),
            ),
            Line::raw(""),
            heading(&format!("Rotte permesse ({})", detail.allowed_routes.len())),
        ];
        if detail.allowed_routes.is_empty() {
            lines.push(Line::raw(format!("  {NO_ROUTES}")));
        }
        lines.extend(
            detail
                .allowed_routes
                .iter()
                .map(|route| Line::raw(format!("  • {route}"))),
        );
        lines.push(Line::raw(""));
        let total = detail.extensions.len() + detail.hidden_extensions as usize;
        lines.push(heading(&format!("Interni con questa classe ({total})")));
        if !detail.extensions.is_empty() {
            lines.extend(
                detail
                    .extensions
                    .iter()
                    .map(|number| Line::raw(format!("  • {number}"))),
            );
        } else if detail.hidden_extensions > 0 {
            lines.push(Line::raw(format!(
                "  {} che non puoi vedere.",
                count_label(detail.hidden_extensions as usize, "interno", "interni")
            )));
        } else {
            lines.push(Line::raw("  Nessun interno usa questa classe."));
        }
        lines.push(Line::raw(""));
        lines.push(Line::raw(
            "La classe si assegna dal modulo dell'interno (sezione Interni, tasto e).",
        ));
        lines
    }

    fn delete_confirm(key: &str, _blockers: Option<Value>) -> Confirm {
        delete_confirm(DeleteInfo {
            question: format!("Eliminare la classe {key}?"),
            description: DELETE_DESCRIPTION,
            subject: "la classe",
            inbound: Vec::new(),
            outbound: Vec::new(),
            hidden: 0,
            blocked_description: None,
            warning: None,
            op: Op::ClassDelete {
                name: key.to_string(),
            },
            done: format!("Classe {key} eliminata"),
        })
    }

    fn new_fetch() -> Option<Op> {
        Some(Op::ClassRouteOptions)
    }

    fn new_form(fetched: Option<Value>) -> Result<FormOverlay, ManageError> {
        let options = route_options(fetched)?;
        Ok(form_overlay(
            Vec::new(),
            Form::new(
                "Nuova classe",
                vec![
                    Field::text("name", "Nome").max_chars(64).hint(NAME_HINT),
                    Field::text("description", "Descrizione").hint(DESCRIPTION_HINT),
                    routes_field(&options, &[]),
                ],
            ),
            Submit::Class(Save::Create),
        ))
    }

    fn edit_fetch(_key: &str) -> Vec<Op> {
        vec![Op::ClassRouteOptions]
    }

    fn edit_form(row: &ClassInfo, fetched: Vec<Value>) -> Result<FormOverlay, ManageError> {
        let options = route_options(fetched.into_iter().next())?;
        Ok(form_overlay(
            vec!["Il nome non si può cambiare: gli interni citano la classe per nome.".to_string()],
            Form::new(
                &format!("Modifica classe {}", row.name),
                vec![
                    Field::text("description", "Descrizione")
                        .with_value(row.description.clone().unwrap_or_default())
                        .hint(DESCRIPTION_HINT),
                    routes_field(&options, &row.allowed_routes),
                ],
            ),
            Submit::Class(Save::Update(row.name.clone())),
        ))
    }
}

/// Operazione del modulo di una classe.
pub fn op(save: &Save, form: &Form) -> Result<Op, ManageError> {
    let input = |name: String| ClassInput {
        name,
        description: form.value("description").trim().to_string(),
        allowed_routes: join_members(&form.chosen("allowed_routes")),
    };
    Ok(match save {
        Save::Create => Op::ClassCreate {
            input: input(form.value("name").trim().to_string()),
        },
        Save::Update(name) => Op::ClassUpdate {
            input: input(name.clone()),
        },
    })
}

pub fn done(save: &Save, form: &Form) -> String {
    match save {
        Save::Create => format!("Classe {} creata", form.value("name").trim()),
        Save::Update(name) => format!("Classe {name}: modifiche salvate"),
    }
}
