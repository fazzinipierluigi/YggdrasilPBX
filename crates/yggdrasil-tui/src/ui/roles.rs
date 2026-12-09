//! Sezione Ruoli del tenant (Fase 4, pezzo 1): elenco con le priorità,
//! dettaglio con un livello per modulo, creazione, modifica ed
//! eliminazione, come la pagina `/{t}/admin/roles`. Si vedono con
//! `Users: Elenco` e si gestiscono con `Users: Scrittura`. Le regole di
//! concessione le applica il servizio: qui i livelli sopra i propri non si
//! offrono (`ModuleView::max_level`) e le azioni non permesse non partono.

use ratatui::text::Line;
use serde_json::Value;

use yggdrasil_ui::pages::manage::matches_search;
use yggdrasil_ui::server::{
    AccessLevel, GrantView, ManageError, ModuleView, Permissions, RoleInput, RoleRow, RolesView,
};
use yggdrasil_ui::users as text;

use crate::protocol::Op;
use crate::ui::app::{Ctx, FormOverlay, Submit, decode};
use crate::ui::confirm::{Confirm, Then};
use crate::ui::form::{Field, Form};
use crate::ui::manage::{Kind, Opened, Save, fit, form_overlay, heading, item};
use crate::ui::shell::Section;

#[derive(Debug, Clone)]
pub struct Roles;

/// Nomi dei campi dei livelli, uno per modulo del catalogo, nell'ordine del
/// catalogo (i nomi dei campi sono statici).
pub(crate) const GRANT_FIELDS: [&str; 32] = [
    "g00", "g01", "g02", "g03", "g04", "g05", "g06", "g07", "g08", "g09", "g10", "g11", "g12",
    "g13", "g14", "g15", "g16", "g17", "g18", "g19", "g20", "g21", "g22", "g23", "g24", "g25",
    "g26", "g27", "g28", "g29", "g30", "g31",
];

const MAX_SLUG_CHARS: usize = 40;
const MAX_NAME_CHARS: usize = 60;
const MAX_DESCRIPTION_CHARS: usize = 200;

/// Livelli che chi guarda può concedere: dal più basso fino al proprio
/// `max`; quelli sopra non si offrono.
pub fn level_options(max: AccessLevel) -> Vec<(String, String)> {
    text::LEVELS
        .iter()
        .filter(|(level, _)| *level <= max)
        .map(|(_, label)| ((*label).to_string(), (*label).to_string()))
        .collect()
}

/// Un campo a scelta per modulo, con il livello attuale (`current`) o
/// `Nessuno`.
pub(crate) fn grant_fields(modules: &[ModuleView], current: &[GrantView]) -> Vec<Field> {
    modules
        .iter()
        .zip(GRANT_FIELDS)
        .map(|(module, name)| {
            let level = current
                .iter()
                .find(|grant| grant.module == module.module)
                .map_or(AccessLevel::Nessuno, |grant| grant.level);
            let mut hint = module.description.clone();
            if module.max_level < AccessLevel::Scrittura {
                hint = format!("{hint} {}", text::LEVEL_ABOVE_OWN);
            }
            Field::select(name, &module.label, level_options(module.max_level))
                .with_value(text::level_label(level))
                .hint(hint)
        })
        .collect()
}

/// Voci dai campi del modulo, nell'ordine dei moduli; `Nessuno` si omette.
pub(crate) fn grants_of(form: &Form, modules: &[String]) -> Vec<GrantView> {
    modules
        .iter()
        .zip(GRANT_FIELDS)
        .filter_map(|(module, name)| {
            let level = text::level_from_label(form.value(name))?;
            (level != AccessLevel::Nessuno).then(|| GrantView {
                module: module.clone(),
                level,
            })
        })
        .collect()
}

fn rolesview(fetched: Option<Value>) -> Result<RolesView, ManageError> {
    fetched
        .ok_or_else(|| ManageError::general(yggdrasil_ui::server::SERVICE_UNAVAILABLE))
        .and_then(decode)
}

fn module_keys(view: &RolesView) -> Vec<String> {
    view.modules
        .iter()
        .take(GRANT_FIELDS.len())
        .map(|module| module.module.clone())
        .collect()
}

fn priority_hint(view: &RolesView) -> String {
    format!(
        "{} (la tua: {})",
        text::FIELD_ROLE_PRIORITY_HINT,
        view.max_priority
    )
}

impl Kind for Roles {
    type List = RolesView;
    type Row = RoleRow;
    type Detail = RoleRow;
    type Extra = ();

    const SECTION: Section = Section::Roles;
    const DETAIL_LEVEL: AccessLevel = AccessLevel::Lettura;
    const NOUN: (&'static str, &'static str) = ("ruolo", "ruoli");
    const EMPTY_TITLE: &'static str = "Nessun ruolo";
    const EMPTY_WRITE: &'static str = "Crea un ruolo (tasto n) con un livello per ogni modulo.";
    const EMPTY_READ: &'static str = "Non ci sono ruoli.";

    fn level(permissions: &Permissions) -> AccessLevel {
        permissions.users
    }

    fn list_op() -> Op {
        Op::RolesList
    }

    fn detail_op(key: &str) -> Op {
        Op::RoleGet {
            slug: key.to_string(),
        }
    }

    fn rows(list: &RolesView) -> &[RoleRow] {
        &list.roles
    }

    fn visible(list: &RolesView, query: &str) -> Vec<RoleRow> {
        list.roles
            .iter()
            .filter(|role| matches_search(query, &[&role.slug, &role.name]))
            .cloned()
            .collect()
    }

    fn key(row: &RoleRow) -> &str {
        &row.slug
    }

    fn header(_list: &RolesView) -> String {
        format!(
            "{} {} {} {}",
            fit(text::FIELD_ROLE_SLUG, 20),
            fit(text::COL_NAME, 22),
            fit(text::COL_PRIORITY, 9),
            text::COL_ROLE_USERS
        )
    }

    fn row_line(row: &RoleRow, _list: &RolesView) -> Line<'static> {
        let system = if row.is_system { " (sistema)" } else { "" };
        Line::raw(format!(
            "{} {} {} {}",
            fit(&row.slug, 20),
            fit(&format!("{}{system}", row.name), 22),
            fit(&row.priority.to_string(), 9),
            row.users
        ))
    }

    fn detail_title(key: &str) -> String {
        format!("Ruolo {key}")
    }

    fn more_ops(_key: &str) -> Vec<Op> {
        vec![Op::ModuleCatalog]
    }

    fn detail_lines(detail: &RoleRow, _ctx: &Ctx) -> Vec<Line<'static>> {
        let mut lines = vec![
            item(text::FIELD_ROLE_SLUG, detail.slug.clone()),
            item(text::FIELD_ROLE_NAME, detail.name.clone()),
            item(
                text::FIELD_ROLE_DESCRIPTION,
                detail
                    .description
                    .clone()
                    .unwrap_or_else(|| "—".to_string()),
            ),
            item(text::FIELD_ROLE_PRIORITY, detail.priority.to_string()),
            item(text::COL_ROLE_USERS, detail.users.to_string()),
        ];
        if detail.is_system {
            lines.push(Line::raw(text::SYSTEM_ROLE_READ_ONLY));
        } else if !detail.editable {
            lines.push(Line::raw(text::ROLE_ABOVE_OWN));
        }
        lines.push(Line::raw(""));
        lines.push(heading(text::FIELD_GRANTS));
        lines
    }

    fn extra_lines(opened: &Opened<Self>, _ctx: &Ctx) -> Vec<Line<'static>> {
        let labels: Vec<ModuleView> = opened
            .more
            .first()
            .cloned()
            .flatten()
            .and_then(|value| decode(value).ok())
            .unwrap_or_default();
        let mut lines = Vec::new();
        for grant in &opened.detail.grants {
            let label = labels
                .iter()
                .find(|module| module.module == grant.module)
                .map_or(grant.module.as_str(), |module| module.label.as_str());
            lines.push(Line::raw(format!(
                "  {} {}",
                fit(label, 28),
                text::level_label(grant.level)
            )));
        }
        lines
    }

    fn blockers_op(key: &str) -> Option<Op> {
        Some(Op::RoleGet {
            slug: key.to_string(),
        })
    }

    fn delete_confirm(key: &str, blockers: Option<Value>) -> Confirm {
        let role: Option<RoleRow> = blockers.and_then(|value| decode(value).ok());
        let question = format!("Eliminare il ruolo {key}?");
        match role {
            Some(role) if !role.deletable => {
                let reason = if role.is_system {
                    text::SYSTEM_ROLE_READ_ONLY
                } else {
                    text::FORBIDDEN
                };
                Confirm::notice(question, vec![reason.to_string()])
            }
            _ => Confirm::new(
                question,
                vec![text::DELETE_ROLE_DESCRIPTION.to_string()],
                "elimina",
                Then::Call {
                    op: Box::new(Op::RoleDelete {
                        slug: key.to_string(),
                    }),
                    done: text::ROLE_DELETED.to_string(),
                },
            ),
        }
    }

    fn new_fetch() -> Option<Op> {
        Some(Op::RolesList)
    }

    fn new_form(fetched: Option<Value>) -> Result<FormOverlay, ManageError> {
        let view = rolesview(fetched)?;
        if !view.can_write {
            return Err(ManageError::general(text::FORBIDDEN));
        }
        let mut fields = vec![
            Field::text("slug", text::FIELD_ROLE_SLUG)
                .max_chars(MAX_SLUG_CHARS)
                .hint(text::FIELD_ROLE_SLUG_HINT),
            Field::text("name", text::FIELD_ROLE_NAME).max_chars(MAX_NAME_CHARS),
            Field::text("description", text::FIELD_ROLE_DESCRIPTION)
                .max_chars(MAX_DESCRIPTION_CHARS),
            Field::text("priority", text::FIELD_ROLE_PRIORITY)
                .with_value("10")
                .max_chars(2)
                .hint(priority_hint(&view)),
        ];
        fields.extend(grant_fields(&view.modules, &[]));
        Ok(form_overlay(
            Vec::new(),
            Form::new(text::NEW_ROLE, fields),
            Submit::Role(Save::Create, module_keys(&view)),
        ))
    }

    fn edit_fetch(_key: &str) -> Vec<Op> {
        vec![Op::RolesList]
    }

    fn edit_form(row: &RoleRow, fetched: Vec<Value>) -> Result<FormOverlay, ManageError> {
        if row.is_system {
            return Err(ManageError::general(text::SYSTEM_ROLE_READ_ONLY));
        }
        if !row.editable {
            return Err(ManageError::general(text::ROLE_ABOVE_OWN));
        }
        let view = rolesview(fetched.into_iter().next())?;
        let mut fields = vec![
            Field::text("name", text::FIELD_ROLE_NAME)
                .with_value(row.name.clone())
                .max_chars(MAX_NAME_CHARS),
            Field::text("description", text::FIELD_ROLE_DESCRIPTION)
                .with_value(row.description.clone().unwrap_or_default())
                .max_chars(MAX_DESCRIPTION_CHARS),
            Field::text("priority", text::FIELD_ROLE_PRIORITY)
                .with_value(row.priority.to_string())
                .max_chars(2)
                .hint(priority_hint(&view)),
        ];
        fields.extend(grant_fields(&view.modules, &row.grants));
        Ok(form_overlay(
            vec![format!(
                "L'identificativo ({}) non si può cambiare.",
                row.slug
            )],
            Form::new(&format!("{} {}", text::EDIT_ROLE, row.slug), fields),
            Submit::Role(Save::Update(row.slug.clone()), module_keys(&view)),
        ))
    }
}

/// Operazione del modulo di un ruolo (`modules`: i moduli dei campi dei
/// livelli, nell'ordine).
pub fn op(save: &Save, modules: &[String], form: &Form) -> Result<Op, ManageError> {
    let priority = form
        .value("priority")
        .trim()
        .parse::<u8>()
        .map_err(|_| ManageError::at("priority", text::INVALID_ROLE_PRIORITY))?;
    let slug = match save {
        Save::Create => form.value("slug").trim().to_string(),
        Save::Update(slug) => slug.clone(),
    };
    let input = RoleInput {
        slug,
        name: form.value("name").trim().to_string(),
        description: form.value("description").trim().to_string(),
        priority,
        grants: grants_of(form, modules),
    };
    Ok(match save {
        Save::Create => Op::RoleCreate { input },
        Save::Update(_) => Op::RoleUpdate { input },
    })
}

pub fn done(save: &Save) -> String {
    match save {
        Save::Create => text::ROLE_CREATED.to_string(),
        Save::Update(_) => text::ROLE_SAVED.to_string(),
    }
}
