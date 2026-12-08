//! Sezione Utenti del tenant e utenti dei tenant dalla piattaforma (Fase 4,
//! pezzo 1): elenco con ricerca, dettaglio, creazione, modifica, ruoli,
//! reimpostazione della password ed eliminazione, come la pagina
//! `/{t}/admin/users`. Si vedono con `Users: Elenco` e si gestiscono con
//! `Users: Scrittura`.
//!
//! Le regole di §6 le applica il servizio: qui le azioni che il servizio non
//! accetterebbe non partono (`UserRow::actions`) e i ruoli sopra i propri
//! livelli non si offrono. La password generata si mostra una sola volta, in
//! una finestra che chiude chi legge.

use crossterm::event::{KeyCode, KeyEvent};
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::text::Line;
use serde_json::Value;

use yggdrasil_ui::pages::manage::matches_search;
use yggdrasil_ui::server::{
    AccessLevel, CreatedUserView, ManageError, PasswordResetView, Permissions,
    PlatformTenantUsersView, RoleChoice, UserInput, UserRow, UserUpdateInput, UsersView,
};
use yggdrasil_ui::users as text;

use crate::protocol::{Op, Secret};
use crate::ui::app::{Action, Ctx, Effects, FormOverlay, Notice, Overlay, Purpose, Submit, decode};
use crate::ui::confirm::{Confirm, Then};
use crate::ui::form::{Field, Form};
use crate::ui::layout::{KeyHint, error_style, muted_style, wrapped};
use crate::ui::manage::{Kind, Save, clip, fit, form_overlay, heading, item};
use crate::ui::password::check_password;
use crate::ui::shell::Section;

#[derive(Debug, Clone)]
pub struct Users;

const MAX_DISPLAY_NAME_CHARS: usize = 100;
const MAX_EMAIL_CHARS: usize = 254;
const MAX_USERNAME_CHARS: usize = 64;

/// `^[a-z0-9][a-z0-9._-]{2,63}$`.
pub fn valid_username(username: &str) -> bool {
    let mut chars = username.chars();
    let first = chars
        .next()
        .is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit());
    first
        && (3..=MAX_USERNAME_CHARS).contains(&username.len())
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || "._-".contains(c))
}

/// Password temporanea facoltativa: vuota (la genera il servizio) o di
/// almeno 8 caratteri.
fn optional_password(form: &Form, field: &str) -> Result<String, ManageError> {
    let password = form.value(field);
    if password.is_empty() {
        return Ok(String::new());
    }
    check_password(field, password)?;
    Ok(password.to_string())
}

/// Campo dei ruoli: quelli che chi guarda può concedere e, già assegnati,
/// anche gli altri (il servizio rifiuta di cambiarli).
fn roles_field(choices: &[RoleChoice], chosen: &[String]) -> Field {
    let options = choices
        .iter()
        .filter(|role| role.assignable || chosen.contains(&role.slug))
        .map(|role| {
            let suffix = if role.assignable {
                String::new()
            } else {
                format!(" ({})", text::FIELD_ROLE_NOT_ASSIGNABLE)
            };
            (role.slug.clone(), format!("{}{suffix}", role.name))
        })
        .collect();
    Field::multi("roles", text::FIELD_ROLES, options)
        .with_chosen(chosen.to_vec())
        .hint(format!(
            "{} Scrivi per filtrare, ←→ per scorrere, Spazio per scegliere o togliere.",
            text::FIELD_ROLES_HINT
        ))
}

fn create_form(title: &str, choices: &[RoleChoice]) -> Form {
    Form::new(
        title,
        vec![
            Field::text("username", text::FIELD_USERNAME)
                .max_chars(MAX_USERNAME_CHARS)
                .hint(text::FIELD_USERNAME_HINT),
            Field::text("display_name", text::FIELD_DISPLAY_NAME).max_chars(MAX_DISPLAY_NAME_CHARS),
            Field::text("email", text::FIELD_EMAIL).max_chars(MAX_EMAIL_CHARS),
            Field::password("password", text::FIELD_PASSWORD).hint(text::FIELD_PASSWORD_HINT),
            roles_field(choices, &[]),
        ],
    )
}

fn user_input(form: &Form) -> Result<UserInput, ManageError> {
    let username = form.value("username").trim().to_string();
    if !valid_username(&username) {
        return Err(ManageError::at("username", text::INVALID_USERNAME));
    }
    Ok(UserInput {
        username,
        display_name: form.value("display_name").trim().to_string(),
        email: form.value("email").trim().to_string(),
        password: optional_password(form, "password")?,
        roles: form.chosen("roles"),
    })
}

fn state_options() -> Vec<(String, String)> {
    vec![
        ("true".to_string(), text::STATUS_ACTIVE.to_string()),
        ("false".to_string(), text::STATUS_DISABLED.to_string()),
    ]
}

/// Operazione del modulo di un utente (creazione o modifica).
pub fn op(save: &Save, form: &Form) -> Result<Op, ManageError> {
    match save {
        Save::Create => Ok(Op::UserCreate {
            input: user_input(form)?,
        }),
        Save::Update(id) => Ok(Op::UserUpdate {
            id: id.clone(),
            input: UserUpdateInput {
                display_name: form.value("display_name").trim().to_string(),
                email: form.value("email").trim().to_string(),
                active: form.value("active") != "false",
            },
        }),
    }
}

pub fn done(save: &Save) -> String {
    match save {
        Save::Create => text::USER_CREATED.to_string(),
        Save::Update(_) => text::USER_SAVED.to_string(),
    }
}

pub fn roles_op(id: &str, form: &Form) -> Op {
    Op::UserSetRoles {
        id: id.to_string(),
        roles: form.chosen("roles"),
    }
}

pub fn password_op(id: &str, form: &Form) -> Result<Op, ManageError> {
    Ok(Op::UserResetPassword {
        id: id.to_string(),
        password: Secret(optional_password(form, "password")?),
    })
}

fn platform_create_op(slug: &str, form: &Form) -> Result<Op, ManageError> {
    Ok(Op::PlatformTenantUserCreate {
        slug: slug.to_string(),
        input: user_input(form)?,
    })
}

fn platform_roles_op(slug: &str, id: &str, form: &Form) -> Op {
    Op::PlatformTenantUserSetRoles {
        slug: slug.to_string(),
        id: id.to_string(),
        roles: form.chosen("roles"),
    }
}

fn platform_password_op(slug: &str, id: &str, form: &Form) -> Result<Op, ManageError> {
    Ok(Op::PlatformTenantUserResetPassword {
        slug: slug.to_string(),
        id: id.to_string(),
        password: Secret(optional_password(form, "password")?),
    })
}

/// Operazioni dei moduli della piattaforma.
pub fn platform_op(save: &PlatformSave, form: &Form) -> Result<Op, ManageError> {
    match save {
        PlatformSave::Create(slug) => platform_create_op(slug, form),
        PlatformSave::Roles(slug, id) => Ok(platform_roles_op(slug, id, form)),
        PlatformSave::Password(slug, id) => platform_password_op(slug, id, form),
    }
}

/// Invio dei moduli degli utenti dei tenant (lo slug del tenant e, dove
/// serve, l'id dell'utente).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlatformSave {
    Create(String),
    Roles(String, String),
    Password(String, String),
}

pub fn platform_done(save: &PlatformSave) -> String {
    match save {
        PlatformSave::Create(_) => text::USER_CREATED.to_string(),
        PlatformSave::Roles(..) => text::ROLES_SAVED.to_string(),
        PlatformSave::Password(..) => text::PASSWORD_RESET_DONE.to_string(),
    }
}

/// Finestra con la password generata, da mostrare una sola volta; `None`
/// se la password l'ha scelta chi agisce (o la risposta non ne ha).
pub fn reveal(submit: &Submit, reply: &Value) -> Option<Confirm> {
    let generated_in = |value: &Value| {
        value
            .get("generated_password")
            .and_then(Value::as_str)
            .map(str::to_string)
    };
    let (username, password) = match submit {
        Submit::User(Save::Create) | Submit::PlatformUser(PlatformSave::Create(_)) => {
            let created: CreatedUserView = decode(reply.clone()).ok()?;
            (created.user.username, created.generated_password?)
        }
        Submit::UserPassword(_) | Submit::PlatformUser(PlatformSave::Password(..)) => {
            let reset: PasswordResetView = decode(reply.clone()).ok()?;
            (reset.username, generated_in(reply)?)
        }
        _ => return None,
    };
    Some(Confirm::notice(
        text::GENERATED_PASSWORD_TITLE,
        vec![
            format!("{}: {username}", text::FIELD_USERNAME),
            format!("{}: {password}", text::GENERATED_PASSWORD_LABEL),
            text::GENERATED_PASSWORD_NOTE.to_string(),
        ],
    ))
}

fn status_label(row: &UserRow) -> &'static str {
    if !row.active {
        text::STATUS_DISABLED
    } else if row.must_change_password {
        text::STATUS_MUST_CHANGE
    } else {
        text::STATUS_ACTIVE
    }
}

fn user_row_line(row: &UserRow) -> Line<'static> {
    Line::raw(format!(
        "{} {} {} {}",
        fit(&row.username, 16),
        fit(&row.display_name, 20),
        fit(&row.roles.join(", "), 22),
        clip(status_label(row), 20)
    ))
}

fn user_header() -> String {
    format!(
        "{} {} {} {}",
        fit(text::COL_USERNAME, 16),
        fit(text::COL_NAME, 20),
        fit(text::COL_ROLES, 22),
        text::COL_STATUS
    )
}

fn user_lines(row: &UserRow) -> Vec<Line<'static>> {
    let none = || "—".to_string();
    vec![
        item(text::COL_USERNAME, row.username.clone()),
        item(text::COL_NAME, row.display_name.clone()),
        item(text::COL_EMAIL, row.email.clone().unwrap_or_else(none)),
        item(text::COL_STATUS, status_label(row)),
        item(
            text::COL_ROLES,
            if row.roles.is_empty() {
                text::NONE.to_string()
            } else {
                row.roles.join(", ")
            },
        ),
        item(
            text::COL_EXTENSION,
            row.extension.clone().unwrap_or_else(none),
        ),
        item(
            text::COL_LAST_LOGIN,
            row.last_login_unix.map_or_else(
                || text::NEVER.to_string(),
                yggdrasil_ui::pages::dashboard::format_restart,
            ),
        ),
    ]
}

fn forbidden() -> Effects {
    Effects::notice(Notice::error(text::FORBIDDEN))
}

impl Kind for Users {
    type List = UsersView;
    type Row = UserRow;
    type Detail = UserRow;
    type Extra = ();

    const SECTION: Section = Section::Users;
    const NOUN: (&'static str, &'static str) = ("utente", "utenti");
    const EMPTY_TITLE: &'static str = "Nessun utente";
    const EMPTY_WRITE: &'static str =
        "Crea un utente (tasto n): potrà entrare con una password temporanea.";
    const EMPTY_READ: &'static str = "Non ci sono utenti.";

    fn level(permissions: &Permissions) -> AccessLevel {
        permissions.users
    }

    fn list_op() -> Op {
        Op::UsersList {
            q: String::new(),
            after: String::new(),
        }
    }

    fn detail_op(key: &str) -> Op {
        Op::UserGet {
            id: key.to_string(),
        }
    }

    fn rows(list: &UsersView) -> &[UserRow] {
        &list.users
    }

    fn visible(list: &UsersView, query: &str) -> Vec<UserRow> {
        list.users
            .iter()
            .filter(|user| {
                matches_search(
                    query,
                    &[
                        &user.username,
                        &user.display_name,
                        user.email.as_deref().unwrap_or(""),
                    ],
                )
            })
            .cloned()
            .collect()
    }

    fn key(row: &UserRow) -> &str {
        &row.id
    }

    fn summary(list: &UsersView) -> Vec<Line<'static>> {
        if list.next_cursor.is_some() {
            return vec![Line::styled(
                "Elenco parziale: gli altri utenti non sono mostrati.",
                muted_style(),
            )];
        }
        Vec::new()
    }

    fn header(_list: &UsersView) -> String {
        user_header()
    }

    fn row_line(row: &UserRow, _list: &UsersView) -> Line<'static> {
        user_row_line(row)
    }

    fn detail_title(_key: &str) -> String {
        text::USERS_TITLE.to_string()
    }

    fn detail_lines(detail: &UserRow, _ctx: &Ctx) -> Vec<Line<'static>> {
        let mut lines = user_lines(detail);
        if !detail.local {
            lines.push(Line::raw(text::UNSUPPORTED_AUTH_SOURCE));
        }
        lines
    }

    /// L'utente stesso: serve il nome nella conferma (e le azioni).
    fn blockers_op(key: &str) -> Option<Op> {
        Some(Op::UserGet {
            id: key.to_string(),
        })
    }

    fn delete_confirm(key: &str, blockers: Option<Value>) -> Confirm {
        let row: Option<UserRow> = blockers.and_then(|value| decode(value).ok());
        let label = row.as_ref().map_or_else(
            || "l'utente".to_string(),
            |row| text::user_label(&row.display_name, &row.username),
        );
        let question = format!("Eliminare {label}?");
        if row.as_ref().is_some_and(|row| !row.actions.delete) {
            return Confirm::notice(question, vec![text::FORBIDDEN.to_string()]);
        }
        Confirm::new(
            question,
            vec![text::DELETE_USER_DESCRIPTION.to_string()],
            "elimina",
            Then::Call {
                op: Box::new(Op::UserDelete {
                    id: key.to_string(),
                }),
                done: text::USER_DELETED.to_string(),
            },
        )
    }

    fn new_fetch() -> Option<Op> {
        Some(Self::list_op())
    }

    fn new_form(fetched: Option<Value>) -> Result<FormOverlay, ManageError> {
        let view: UsersView = fetched
            .ok_or_else(|| ManageError::general(yggdrasil_ui::server::SERVICE_UNAVAILABLE))
            .and_then(decode)?;
        if !view.can_write {
            return Err(ManageError::general(text::FORBIDDEN));
        }
        Ok(form_overlay(
            Vec::new(),
            create_form(text::NEW_USER, &view.roles),
            Submit::User(Save::Create),
        ))
    }

    fn edit_form(row: &UserRow, _fetched: Vec<Value>) -> Result<FormOverlay, ManageError> {
        if !row.actions.edit {
            return Err(ManageError::general(text::FORBIDDEN));
        }
        let mut fields = vec![
            Field::text("display_name", text::FIELD_DISPLAY_NAME)
                .with_value(row.display_name.clone())
                .max_chars(MAX_DISPLAY_NAME_CHARS),
            Field::text("email", text::FIELD_EMAIL)
                .with_value(row.email.clone().unwrap_or_default())
                .max_chars(MAX_EMAIL_CHARS),
        ];
        if row.actions.toggle_active {
            fields.push(
                Field::select("active", text::FIELD_ACTIVE, state_options())
                    .with_value(row.active.to_string())
                    .hint(text::DISABLE_USER_DESCRIPTION),
            );
        }
        Ok(form_overlay(
            vec![format!("{}: {}", text::FIELD_USERNAME, row.username)],
            Form::new(text::EDIT_USER, fields),
            Submit::User(Save::Update(row.id.clone())),
        ))
    }

    /// `r` ruoli, `p` reimposta la password.
    fn extra_key(
        code: KeyCode,
        row: &UserRow,
        list: &UsersView,
        _filtered: bool,
    ) -> Option<Effects> {
        match code {
            KeyCode::Char('r') => {
                if !row.actions.set_roles {
                    return Some(forbidden());
                }
                Some(Effects::overlay(Overlay::Form(form_overlay(
                    vec![format!("{}: {}", text::FIELD_USERNAME, row.username)],
                    Form::new(text::SET_ROLES, vec![roles_field(&list.roles, &row.roles)]),
                    Submit::UserRoles(row.id.clone()),
                ))))
            }
            KeyCode::Char('p') => {
                if !row.actions.reset_password {
                    return Some(forbidden());
                }
                Some(Effects::overlay(Overlay::Form(reset_form(
                    row,
                    Submit::UserPassword(row.id.clone()),
                ))))
            }
            _ => None,
        }
    }

    fn extra_hints(_row: &UserRow, _list: &UsersView, _filtered: bool) -> Vec<KeyHint> {
        vec![("r", "ruoli"), ("p", "reimposta password")]
    }
}

fn reset_form(row: &UserRow, submit: Submit) -> FormOverlay {
    form_overlay(
        vec![
            format!("{}: {}", text::FIELD_USERNAME, row.username),
            text::RESET_PASSWORD_DESCRIPTION.to_string(),
        ],
        Form::new(
            text::RESET_PASSWORD,
            vec![
                Field::password("password", text::FIELD_RESET_PASSWORD)
                    .hint(text::FIELD_PASSWORD_HINT),
            ],
        ),
        submit,
    )
}

// --- Utenti dei tenant, dalla piattaforma -----------------------------------

/// Che cosa chiede la sezione della piattaforma.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlatformCall {
    List,
}

#[derive(Debug, Clone)]
enum Mode {
    /// Nessun tenant scelto: il modulo con lo slug è aperto o da aprire.
    Pick,
    List,
}

/// Sezione «Tenant» della piattaforma: si sceglie il tenant (lo slug) e se
/// ne vedono gli utenti; si può creare un utente, assegnare i ruoli (anche
/// quelli della privacy) e reimpostare una password. Niente modifica,
/// disattivazione o eliminazione (§6.6): il servizio non le accetta e qui
/// non compaiono.
#[derive(Debug, Clone)]
pub struct PlatformUsersView {
    mode: Mode,
    slug: String,
    /// Slug in scrittura.
    input: String,
    typing: bool,
    view: Option<PlatformTenantUsersView>,
    error: Option<String>,
    load: bool,
    selected: usize,
}

impl Default for PlatformUsersView {
    fn default() -> Self {
        Self::new()
    }
}

impl PlatformUsersView {
    pub fn new() -> Self {
        Self {
            mode: Mode::Pick,
            slug: String::new(),
            input: String::new(),
            typing: false,
            view: None,
            error: None,
            load: false,
            selected: 0,
        }
    }

    pub fn refresh(&mut self) {
        self.load = matches!(self.mode, Mode::List);
    }

    pub fn tick(&mut self) -> Vec<Action> {
        if !std::mem::take(&mut self.load) {
            return Vec::new();
        }
        vec![self.list_action()]
    }

    fn list_action(&self) -> Action {
        Action::Call {
            purpose: Purpose::PlatformUsers(PlatformCall::List),
            op: Op::PlatformTenantUsersList {
                slug: self.slug.clone(),
            },
        }
    }

    pub fn on_reply(&mut self, result: Result<Value, ManageError>) -> Effects {
        match result.and_then(decode::<PlatformTenantUsersView>) {
            Ok(view) if view.tenant == self.slug => {
                self.selected = self.selected.min(view.users.len().saturating_sub(1));
                self.view = Some(view);
                self.error = None;
                self.mode = Mode::List;
            }
            Ok(_) => {}
            Err(error) => {
                // Tenant sconosciuto: si torna alla scelta con l'errore.
                if self.view.is_none() {
                    self.mode = Mode::Pick;
                }
                self.error = Some(error.message);
            }
        }
        Effects::default()
    }

    /// Lo slug del tenant riceve testo: tutti i tasti vanno qui.
    pub fn captures_input(&self) -> bool {
        self.typing
    }

    pub fn handles_esc(&self) -> bool {
        self.typing
    }

    fn typing_key(&mut self, key: KeyEvent) -> Effects {
        match key.code {
            KeyCode::Char(c) if self.input.chars().count() < 64 => self.input.push(c),
            KeyCode::Backspace => {
                self.input.pop();
            }
            KeyCode::Esc => self.typing = false,
            KeyCode::Enter => {
                self.typing = false;
                if !self.input.trim().is_empty() {
                    let input = self.input.clone();
                    return Effects::actions(self.pick(&input));
                }
            }
            _ => {}
        }
        Effects::default()
    }

    pub fn handle_key(&mut self, key: KeyEvent) -> Effects {
        if self.typing {
            return self.typing_key(key);
        }
        match key.code {
            KeyCode::Char('t') | KeyCode::Enter if matches!(self.mode, Mode::Pick) => {
                self.typing = true;
                Effects::default()
            }
            KeyCode::Char('t') => {
                self.typing = true;
                self.input.clear();
                Effects::default()
            }
            KeyCode::Up => {
                self.selected = self.selected.saturating_sub(1);
                Effects::default()
            }
            KeyCode::Down => {
                let len = self.view.as_ref().map_or(0, |view| view.users.len());
                if self.selected + 1 < len {
                    self.selected += 1;
                }
                Effects::default()
            }
            KeyCode::Char('r') if matches!(self.mode, Mode::List) => self.list_action_effects(),
            KeyCode::Char('n') if matches!(self.mode, Mode::List) => {
                let Some(view) = &self.view else {
                    return Effects::default();
                };
                Effects::overlay(Overlay::Form(form_overlay(
                    vec![format!("{}: {}", text::COL_TENANT, view.tenant)],
                    create_form(text::NEW_USER, &view.roles),
                    Submit::PlatformUser(PlatformSave::Create(view.tenant.clone())),
                )))
            }
            KeyCode::Char('g') if matches!(self.mode, Mode::List) => self.roles_effects(),
            KeyCode::Char('p') if matches!(self.mode, Mode::List) => self.password_effects(),
            _ => Effects::default(),
        }
    }

    fn list_action_effects(&mut self) -> Effects {
        Effects::actions(vec![self.list_action()])
    }

    fn current(&self) -> Option<(&PlatformTenantUsersView, &UserRow)> {
        let view = self.view.as_ref()?;
        view.users.get(self.selected).map(|row| (view, row))
    }

    fn roles_effects(&self) -> Effects {
        let Some((view, row)) = self.current() else {
            return Effects::default();
        };
        Effects::overlay(Overlay::Form(form_overlay(
            vec![format!("{}: {}", text::FIELD_USERNAME, row.username)],
            Form::new(text::SET_ROLES, vec![roles_field(&view.roles, &row.roles)]),
            Submit::PlatformUser(PlatformSave::Roles(view.tenant.clone(), row.id.clone())),
        )))
    }

    fn password_effects(&self) -> Effects {
        let Some((view, row)) = self.current() else {
            return Effects::default();
        };
        Effects::overlay(Overlay::Form(reset_form(
            row,
            Submit::PlatformUser(PlatformSave::Password(view.tenant.clone(), row.id.clone())),
        )))
    }

    pub fn keys(&self) -> Vec<KeyHint> {
        match self.mode {
            Mode::Pick if self.typing => vec![("Invio", "apri"), ("Esc", "annulla")],
            Mode::Pick => vec![("Invio", "scegli il tenant")],
            Mode::List => vec![
                ("↑↓", "scegli"),
                ("n", "nuovo utente"),
                ("g", "ruoli"),
                ("p", "reimposta password"),
                ("t", "altro tenant"),
                ("r", "rileggi"),
            ],
        }
    }

    pub fn render(&self, frame: &mut Frame, area: Rect) {
        let mut lines = vec![
            heading(text::PLATFORM_TENANTS_TITLE),
            Line::styled(text::PLATFORM_TENANTS_DESCRIPTION, muted_style()),
            Line::raw(""),
        ];
        if let Some(error) = &self.error {
            lines.push(Line::styled(error.clone(), error_style()));
        }
        match (&self.mode, &self.view) {
            (Mode::List, Some(view)) => {
                lines.push(Line::raw(format!(
                    "{}: {} · {}",
                    text::COL_TENANT,
                    view.tenant,
                    yggdrasil_ui::pages::manage::count_label(view.users.len(), "utente", "utenti")
                )));
                lines.push(Line::styled(
                    format!("  {}", user_header()),
                    ratatui::style::Style::new().add_modifier(ratatui::style::Modifier::BOLD),
                ));
                for (index, row) in view.users.iter().enumerate() {
                    let selected = index == self.selected;
                    let mut spans = vec![ratatui::text::Span::raw(if selected {
                        "› "
                    } else {
                        "  "
                    })];
                    spans.extend(user_row_line(row).spans);
                    let mut line = Line::from(spans);
                    if selected {
                        line = line.style(
                            ratatui::style::Style::new()
                                .add_modifier(ratatui::style::Modifier::REVERSED),
                        );
                    }
                    lines.push(line);
                }
            }
            _ => {
                let cursor = if self.typing { "▏" } else { "" };
                lines.push(Line::raw(format!(
                    "{}: {}{cursor}",
                    text::COL_TENANT,
                    self.input
                )));
                lines.push(Line::styled(
                    "Invio per scrivere lo slug del tenant.",
                    muted_style(),
                ));
            }
        }
        frame.render_widget(wrapped(lines), area);
    }

    /// Il tenant scelto dal modulo: si apre l'elenco.
    pub fn pick(&mut self, slug: &str) -> Vec<Action> {
        self.slug = slug.trim().to_string();
        self.view = None;
        self.error = None;
        self.selected = 0;
        self.mode = Mode::Pick;
        vec![self.list_action()]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::password::MIN_PASSWORD_CHARS;

    fn choice(slug: &str, assignable: bool) -> RoleChoice {
        RoleChoice {
            slug: slug.to_string(),
            name: slug.to_string(),
            is_system: false,
            assignable,
        }
    }

    fn filled(username: &str, password: &str) -> Form {
        let mut form = create_form("Nuovo", &[choice("operatore", true)]);
        for (name, value) in [
            ("username", username),
            ("display_name", "Mario Rossi"),
            ("password", password),
        ] {
            if let Some(field) = form.field_mut(name) {
                field.value = value.to_string();
            }
        }
        form
    }

    #[test]
    fn username_follows_the_rule() {
        for good in ["mrossi", "m.rossi-2", "0abc", "a_b"] {
            assert!(valid_username(good), "{good}");
        }
        for bad in ["ab", "Mrossi", ".abc", "m rossi", "-abc", "è.rossi"] {
            assert!(!valid_username(bad), "{bad}");
        }
        assert!(valid_username(&"a".repeat(64)));
        assert!(!valid_username(&"a".repeat(65)));
        assert_eq!(
            op(&Save::Create, &filled("A", "")).unwrap_err(),
            ManageError::at("username", text::INVALID_USERNAME)
        );
    }

    #[test]
    fn chosen_password_needs_eight_characters() {
        let short = "x".repeat(MIN_PASSWORD_CHARS - 1);
        assert_eq!(
            op(&Save::Create, &filled("mrossi", &short)).unwrap_err(),
            ManageError::at("password", text::WEAK_PASSWORD)
        );
        let enough = "x".repeat(MIN_PASSWORD_CHARS);
        assert!(op(&Save::Create, &filled("mrossi", &enough)).is_ok());
        // Vuota: la genera il servizio.
        match op(&Save::Create, &filled("mrossi", "")) {
            Ok(Op::UserCreate { input }) => assert!(input.password.is_empty()),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn role_choices_above_own_levels_are_not_selectable() {
        let choices = [choice("operatore", true), choice("privacy", false)];
        let new_user = roles_field(&choices, &[]);
        let crate::ui::form::FieldKind::Multi(options) = &new_user.kind else {
            panic!("campo a scelta multipla atteso");
        };
        assert_eq!(options.len(), 1);
        assert_eq!(options[0].0, "operatore");
        // Un ruolo già assegnato resta visibile, segnato.
        let held = roles_field(&choices, &["privacy".to_string()]);
        let crate::ui::form::FieldKind::Multi(options) = &held.kind else {
            panic!("campo a scelta multipla atteso");
        };
        assert!(
            options.iter().any(|(slug, label)| slug == "privacy"
                && label.contains(text::FIELD_ROLE_NOT_ASSIGNABLE))
        );
        // Livelli di un ruolo: mai sopra il proprio.
        let options = crate::ui::roles::level_options(AccessLevel::Lettura);
        let keys: Vec<&str> = options.iter().map(|(key, _)| key.as_str()).collect();
        assert_eq!(keys, ["Nessuno", "Elenco", "Lettura"]);
        assert_eq!(
            crate::ui::roles::level_options(AccessLevel::Nessuno).len(),
            1
        );
    }

    #[test]
    fn generated_password_is_revealed_once_and_never_in_debug() {
        let created = serde_json::json!({
            "user": {
                "id": "u1", "username": "mrossi", "display_name": "Mario",
                "email": null, "active": true, "must_change_password": true,
                "local": true, "roles": [], "extension": null,
                "last_login_unix": null,
                "actions": {"edit": true, "toggle_active": true, "delete": true,
                    "reset_password": true, "set_roles": true}
            },
            "generated_password": "AbcdEfgh2345"
        });
        let confirm = reveal(&Submit::User(Save::Create), &created).unwrap();
        assert!(
            confirm
                .lines
                .iter()
                .any(|line| line.contains("AbcdEfgh2345"))
        );
        let chosen = serde_json::json!({
            "user": created["user"].clone(), "generated_password": null
        });
        assert!(reveal(&Submit::User(Save::Create), &chosen).is_none());
        let debug = format!(
            "{:?}",
            Op::UserResetPassword {
                id: "u1".into(),
                password: Secret("segreta-123".into())
            }
        );
        assert!(!debug.contains("segreta-123"), "{debug}");
    }
}
