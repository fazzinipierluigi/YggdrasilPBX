//! Token personali nella TUI (Fase 4, pezzo 10, spec §20): «I miei token»
//! (di ogni utente del tenant: elenco, scheda, token nuovo con scadenza,
//! permessi e accesso ai propri dati, revoca) e «Token personali»
//! dell'amministratore (elenco, scheda e revoca dei token del tenant, con
//! `Users: Elenco`, `Lettura` e `Scrittura`), come le pagine
//! `/{t}/admin/me/tokens` e `/{t}/admin/personal-tokens`.
//!
//! Le regole (§7-§8) le applica il servizio: qui si offrono solo i moduli
//! e i livelli che il server manda (`TokenGrantChoice`), si crea solo con
//! `can_create` e si revoca solo con `can_revoke`. Il filtro per utente,
//! etichetta e stato dell'amministratore è la ricerca (`/`) sulla pagina
//! letta. Il valore di un token nuovo si mostra in un riquadro finché chi
//! legge non lo chiude: poi la TUI non lo ha più.

use ratatui::Frame;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use serde_json::Value;

use yggdrasil_ui::pages::dashboard::format_restart;
use yggdrasil_ui::pages::manage::matches_search;
use yggdrasil_ui::personal_tokens as texts;
use yggdrasil_ui::server::{
    AccessLevel, CreatedPersonalTokenView, ManageError, MyTokensPage, NewPersonalTokenInput,
    Permissions, PersonalTokenDetailView, PersonalTokenRow, PersonalTokensPage,
    SERVICE_UNAVAILABLE, TokenGrantChoice,
};
use yggdrasil_ui::users::{level_from_label, level_label};

use crate::protocol::Op;
use crate::ui::app::{Ctx, FormOverlay, Submit, decode};
use crate::ui::confirm::{Confirm, Then};
use crate::ui::form::{Field, Form};
use crate::ui::layout::{centered, error_style, hint_spans, muted_style, popup, wrapped};
use crate::ui::manage::{Filter, Kind, fit, form_overlay, heading, item};
use crate::ui::roles::{GRANT_FIELDS, grants_of, level_options};
use crate::ui::shell::Section;

/// I propri token.
#[derive(Debug, Clone)]
pub struct MyTokens;

/// I token del tenant (amministratore).
#[derive(Debug, Clone)]
pub struct PersonalTokens;

const MAX_LABEL_CHARS: usize = 60;

// ------------------------------------------------------------- modulo ----

fn yes_no_options() -> Vec<(String, String)> {
    vec![
        ("true".to_string(), texts::YES.to_string()),
        ("false".to_string(), texts::NO.to_string()),
    ]
}

fn expiry_options() -> Vec<(String, String)> {
    texts::EXPIRY_CHOICES
        .iter()
        .map(|days| (days.to_string(), texts::expiry_label(*days)))
        .collect()
}

/// Moduli concedibili, nell'ordine mandato dal server, quanti ne stanno nei
/// campi.
fn grantable(choices: &[TokenGrantChoice]) -> Vec<&TokenGrantChoice> {
    choices.iter().take(GRANT_FIELDS.len()).collect()
}

/// Modulo del token nuovo: etichetta, scadenza (una delle cinque), «tutti i
/// miei permessi» (acceso: i campi dei moduli si ignorano), accesso ai
/// propri dati e un livello per modulo, fino al proprio.
pub fn token_form(choices: &[&TokenGrantChoice]) -> Form {
    let mut fields = vec![
        Field::text("label", texts::FIELD_LABEL)
            .max_chars(MAX_LABEL_CHARS)
            .hint(texts::FIELD_LABEL_HINT),
        Field::select("days", texts::FIELD_EXPIRY, expiry_options())
            .with_value(texts::DEFAULT_EXPIRY_DAYS.to_string())
            .hint(texts::FIELD_EXPIRY_HINT),
        Field::select("all", texts::FIELD_ALL_PERMISSIONS, yes_no_options())
            .with_value("true")
            .hint(texts::FIELD_ALL_PERMISSIONS_HINT),
        Field::select("me_access", texts::FIELD_ME_ACCESS, yes_no_options())
            .with_value("true")
            .hint(texts::FIELD_ME_ACCESS_HINT),
    ];
    fields.extend(choices.iter().zip(GRANT_FIELDS).map(|(choice, name)| {
        let max = level_from_label(&choice.max_level).unwrap_or(AccessLevel::Lettura);
        Field::select(name, &choice.label, level_options(max))
            .with_value(level_label(AccessLevel::Nessuno))
            .hint(texts::FIELD_GRANTS_HINT)
    }));
    Form::new(texts::NEW_TOKEN, fields)
}

/// Operazione del modulo (`modules`: i moduli dei campi dei livelli, nell'ordine).
/// Etichetta di al più 60 caratteri; scadenza e permessi li controlla il
/// servizio, che risponde con il testo del pannello.
pub fn op(modules: &[String], form: &Form) -> Result<Op, ManageError> {
    let label = form.value("label").trim().to_string();
    if label.chars().count() > MAX_LABEL_CHARS {
        return Err(ManageError::at("label", texts::INVALID_LABEL));
    }
    let days = form
        .value("days")
        .parse::<u32>()
        .map_err(|_| ManageError::at("days", texts::INVALID_EXPIRES))?;
    let all_permissions = form.value("all") != "false";
    // Con «tutti i miei permessi» i campi dei moduli non contano.
    let grants = if all_permissions {
        Vec::new()
    } else {
        grants_of(form, modules)
            .into_iter()
            .map(|grant| (grant.module, level_label(grant.level).to_string()))
            .collect()
    };
    Ok(Op::MyTokenCreate {
        input: NewPersonalTokenInput {
            label,
            days,
            all_permissions,
            grants,
            me_access: form.value("me_access") != "false",
        },
    })
}

/// Token appena creato da mostrare una volta: solo per l'invio del modulo
/// del token.
pub fn created_token(submit: &Submit, reply: &Value) -> Option<CreatedPersonalTokenView> {
    match submit {
        Submit::PersonalToken(_) => decode(reply.clone()).ok(),
        _ => None,
    }
}

/// Riquadro del token appena creato: resta finché chi legge non lo chiude.
pub fn render_token(frame: &mut Frame, created: &CreatedPersonalTokenView) {
    let bold = Style::new().add_modifier(Modifier::BOLD);
    let label = created.token.label.as_deref().unwrap_or(texts::NO_LABEL);
    let lines = vec![
        Line::styled(texts::TOKEN_SHOWN_TITLE, bold),
        Line::raw(""),
        Line::styled(texts::TOKEN_COPY_NOW, error_style()),
        Line::raw(""),
        Line::from(vec![
            Span::styled(format!("{}: ", texts::COL_LABEL), muted_style()),
            Span::raw(label.to_string()),
        ]),
        Line::styled(format!("{}:", texts::TOKEN_VALUE_LABEL), muted_style()),
        Line::styled(created.value.clone(), bold),
        Line::raw(""),
        Line::styled(texts::TOKEN_USAGE, muted_style()),
        Line::raw(""),
        Line::from(hint_spans(&[(
            "Invio",
            "chiudi (il token non si vedrà più)",
        )])),
    ];
    let area = centered(frame.area(), 100, 16);
    let inner = popup(frame, area, texts::TOKEN_SHOWN_TITLE);
    frame.render_widget(wrapped(lines), inner);
}

// ------------------------------------------------------------- righe ----

/// Giorno della data («15 Jan 2027»).
fn day(unix: i64) -> String {
    let full = format_restart(unix);
    full.split(',').next().unwrap_or(&full).to_string()
}

fn when(unix: Option<i64>) -> String {
    unix.map_or_else(|| texts::NEVER.to_string(), format_restart)
}

fn label_of(row: &PersonalTokenRow) -> &str {
    row.label.as_deref().unwrap_or(texts::NO_LABEL)
}

fn row_line(row: &PersonalTokenRow, admin: bool) -> Line<'static> {
    let text = if admin {
        format!(
            "{} {} {} {}",
            fit(&row.username, 10),
            fit(label_of(row), 12),
            fit(texts::status_label(&row.status), 8),
            day(row.expires_at)
        )
    } else {
        format!(
            "{} {} {} {}",
            fit(label_of(row), 9),
            fit(&row.prefix, 26),
            fit(texts::status_label(&row.status), 8),
            day(row.expires_at)
        )
    };
    let line = Line::raw(text);
    if row.status == "active" {
        line
    } else {
        line.style(muted_style())
    }
}

fn header(admin: bool) -> String {
    if admin {
        format!(
            "{} {} {} {}",
            fit(texts::COL_USER, 10),
            fit(texts::COL_LABEL, 12),
            fit(texts::COL_STATUS, 8),
            texts::COL_EXPIRES
        )
    } else {
        format!(
            "{} {} {} {}",
            fit(texts::COL_LABEL, 9),
            fit(texts::COL_PREFIX, 26),
            fit(texts::COL_STATUS, 8),
            texts::COL_EXPIRES
        )
    }
}

/// Righe che corrispondono alla ricerca: utente, etichetta, prefisso e
/// stato (il filtro per utente e per stato dell'amministratore).
fn visible(items: &[PersonalTokenRow], query: &str) -> Vec<PersonalTokenRow> {
    items
        .iter()
        .filter(|row| {
            matches_search(
                query,
                &[
                    &row.username,
                    &row.display_name,
                    label_of(row),
                    &row.prefix,
                    texts::status_label(&row.status),
                ],
            )
        })
        .cloned()
        .collect()
}

fn partial(next_after: &Option<String>) -> Vec<Line<'static>> {
    if next_after.is_some() {
        return vec![Line::styled(
            "Elenco parziale: m apre gli altri token.",
            muted_style(),
        )];
    }
    Vec::new()
}

fn detail_lines(detail: &PersonalTokenDetailView) -> Vec<Line<'static>> {
    let row = &detail.row;
    let mut lines = vec![
        item(texts::COL_LABEL, label_of(row).to_string()),
        item(texts::COL_PREFIX, row.prefix.clone()),
        item(
            texts::COL_USER,
            format!("{} ({})", row.display_name, row.username),
        ),
        item(texts::COL_STATUS, texts::status_label(&row.status)),
        item(texts::COL_EXPIRES, format_restart(row.expires_at)),
        item(texts::COL_LAST_USED, when(row.last_used_at)),
        item(texts::COL_GRANTS, row.grants_label.clone()),
        item(texts::COL_ME_ACCESS, texts::yes_no(row.me_access)),
        Line::raw(""),
    ];
    if detail.usable {
        lines.push(heading(texts::DETAIL_USABLE));
    } else {
        lines.push(heading(texts::DETAIL_NOT_USABLE));
        if let Some(reason) = &detail.unusable_reason {
            lines.push(Line::styled(texts::unusable_label(reason), error_style()));
        }
    }
    lines.push(Line::raw(""));
    lines.push(heading(texts::DETAIL_PERMISSIONS));
    if detail.permissions.is_empty() {
        lines.push(Line::styled(
            format!("  {}", texts::DETAIL_NO_PERMISSIONS),
            muted_style(),
        ));
    }
    for (module, level) in &detail.permissions {
        lines.push(Line::raw(format!("  {} {level}", fit(module, 28))));
    }
    lines
}

/// Conferma di revoca (`admin`: il token è di un altro utente). `detail` è
/// la scheda appena letta: senza di lei il server decide comunque.
fn revoke_confirm(key: &str, detail: Option<PersonalTokenDetailView>, admin: bool) -> Confirm {
    let question = match &detail {
        Some(detail) => format!("{} il token {}?", texts::REVOKE, detail.row.prefix),
        None => format!("{} il token?", texts::REVOKE),
    };
    if let Some(detail) = &detail {
        if !detail.row.can_revoke {
            return Confirm::notice(question, vec![texts::FORBIDDEN.to_string()]);
        }
        if detail.row.status == "revoked" {
            return Confirm::notice(question, vec![texts::unusable_label("revoked").to_string()]);
        }
    }
    let mut lines = Vec::new();
    if let Some(detail) = &detail {
        lines.push(format!("{}: {}", texts::COL_LABEL, label_of(&detail.row)));
        if admin {
            lines.push(format!("{}: {}", texts::COL_USER, detail.row.username));
        }
    }
    lines.push(
        if admin {
            texts::REVOKE_ADMIN_DESCRIPTION
        } else {
            texts::REVOKE_DESCRIPTION
        }
        .to_string(),
    );
    let id = key.to_string();
    Confirm::new(
        question,
        lines,
        "revoca",
        Then::Call {
            op: Box::new(if admin {
                Op::PersonalTokenRevoke { id }
            } else {
                Op::MyTokenRevoke { id }
            }),
            done: texts::TOKEN_REVOKED_DONE.to_string(),
        },
    )
}

// -------------------------------------------------------- I miei token ----

impl Kind for MyTokens {
    type List = MyTokensPage;
    type Row = PersonalTokenRow;
    type Detail = PersonalTokenDetailView;
    type Extra = ();

    const SECTION: Section = Section::MyTokens;
    const NOUN: (&'static str, &'static str) = ("token", "token");
    const EMPTY_TITLE: &'static str = texts::NO_TOKENS;
    const EMPTY_WRITE: &'static str = texts::NO_TOKENS_MINE;
    const EMPTY_READ: &'static str = texts::NO_TOKENS_MINE;
    /// Si crea e si revoca, non si modifica.
    const MODIFIABLE: bool = false;
    const DELETE_HINT: &'static str = "revoca";

    /// Ogni utente del tenant gestisce i propri token: la guardia vera è del
    /// servizio (`can_create`, proprietario).
    fn level(_permissions: &Permissions) -> AccessLevel {
        AccessLevel::Scrittura
    }

    fn list_op() -> Op {
        Op::MyTokensList {
            after: String::new(),
        }
    }

    fn detail_op(key: &str) -> Op {
        Op::MyTokenGet {
            id: key.to_string(),
        }
    }

    fn list_op_for(after: &str, _filters: &[String]) -> Op {
        Op::MyTokensList {
            after: after.to_string(),
        }
    }

    fn next_after(list: &MyTokensPage) -> Option<String> {
        list.next_after.clone()
    }

    fn can_create(list: &MyTokensPage) -> bool {
        list.can_create
    }

    fn rows(list: &MyTokensPage) -> &[PersonalTokenRow] {
        &list.items
    }

    fn visible(list: &MyTokensPage, query: &str) -> Vec<PersonalTokenRow> {
        visible(&list.items, query)
    }

    fn key(row: &PersonalTokenRow) -> &str {
        &row.id
    }

    fn summary(list: &MyTokensPage) -> Vec<Line<'static>> {
        let mut lines = partial(&list.next_after);
        let hint = if list.can_create {
            texts::MINE_LIMIT_HINT
        } else {
            texts::CREATE_NEEDS_PERMISSION
        };
        lines.push(Line::styled(hint, muted_style()));
        lines
    }

    fn header(_list: &MyTokensPage) -> String {
        header(false)
    }

    fn row_line(row: &PersonalTokenRow, _list: &MyTokensPage) -> Line<'static> {
        row_line(row, false)
    }

    fn detail_title(_key: &str) -> String {
        texts::DETAIL_TITLE.to_string()
    }

    fn detail_lines(detail: &PersonalTokenDetailView, _ctx: &Ctx) -> Vec<Line<'static>> {
        detail_lines(detail)
    }

    /// La scheda: serve il prefisso nella conferma (e se si può revocare).
    fn blockers_op(key: &str) -> Option<Op> {
        Some(Self::detail_op(key))
    }

    fn delete_confirm(key: &str, blockers: Option<Value>) -> Confirm {
        revoke_confirm(key, blockers.and_then(|value| decode(value).ok()), false)
    }

    fn new_fetch() -> Option<Op> {
        Some(Self::list_op())
    }

    fn new_form(fetched: Option<Value>) -> Result<FormOverlay, ManageError> {
        let page: MyTokensPage = fetched
            .ok_or_else(|| ManageError::general(SERVICE_UNAVAILABLE))
            .and_then(decode)?;
        if !page.can_create {
            return Err(ManageError::general(texts::CREATE_NEEDS_PERMISSION));
        }
        let choices = grantable(&page.choices);
        Ok(form_overlay(
            vec![texts::FIELD_GRANTS.to_string()],
            token_form(&choices),
            Submit::PersonalToken(choices.iter().map(|c| c.module.clone()).collect()),
        ))
    }

    fn edit_form(
        _row: &PersonalTokenRow,
        _fetched: Vec<Value>,
    ) -> Result<FormOverlay, ManageError> {
        Err(ManageError::general(SERVICE_UNAVAILABLE))
    }
}

// ----------------------------------------------------- Token personali ----

impl Kind for PersonalTokens {
    type List = PersonalTokensPage;
    type Row = PersonalTokenRow;
    type Detail = PersonalTokenDetailView;
    type Extra = ();

    const SECTION: Section = Section::PersonalTokens;
    const NOUN: (&'static str, &'static str) = ("token", "token");
    const EMPTY_TITLE: &'static str = texts::NO_TOKENS;
    const EMPTY_WRITE: &'static str = texts::NO_TOKENS_ADMIN;
    const EMPTY_READ: &'static str = texts::NO_TOKENS_ADMIN;
    /// Si vedono e si revocano: i token si creano da «I miei token».
    const CREATABLE: bool = false;
    const MODIFIABLE: bool = false;
    const DELETE_HINT: &'static str = "revoca";

    fn level(permissions: &Permissions) -> AccessLevel {
        permissions.users
    }

    fn list_op() -> Op {
        Op::PersonalTokensList {
            user_id: String::new(),
            status: String::new(),
            after: String::new(),
        }
    }

    fn detail_op(key: &str) -> Op {
        Op::PersonalTokenGet {
            id: key.to_string(),
        }
    }

    /// Utente e stato: li applica il server, la ricerca `/` filtra la pagina.
    fn filters(list: &PersonalTokensPage) -> Vec<Filter> {
        let mut users = vec![(String::new(), texts::FILTER_ALL_USERS.to_string())];
        users.extend(list.users.iter().cloned());
        let mut statuses = vec![(String::new(), texts::FILTER_ALL_STATUSES.to_string())];
        statuses.extend(
            ["active", "expired", "revoked"]
                .map(|status| (status.to_string(), texts::status_label(status).to_string())),
        );
        vec![
            Filter {
                key: "u",
                label: texts::FILTER_USER,
                hint: "utente",
                options: users,
            },
            Filter {
                key: "s",
                label: texts::FILTER_STATUS,
                hint: "stato",
                options: statuses,
            },
        ]
    }

    fn list_op_for(after: &str, filters: &[String]) -> Op {
        Op::PersonalTokensList {
            user_id: filters.first().cloned().unwrap_or_default(),
            status: filters.get(1).cloned().unwrap_or_default(),
            after: after.to_string(),
        }
    }

    fn next_after(list: &PersonalTokensPage) -> Option<String> {
        list.next_after.clone()
    }

    fn rows(list: &PersonalTokensPage) -> &[PersonalTokenRow] {
        &list.items
    }

    fn visible(list: &PersonalTokensPage, query: &str) -> Vec<PersonalTokenRow> {
        visible(&list.items, query)
    }

    fn key(row: &PersonalTokenRow) -> &str {
        &row.id
    }

    fn summary(list: &PersonalTokensPage) -> Vec<Line<'static>> {
        partial(&list.next_after)
    }

    fn header(_list: &PersonalTokensPage) -> String {
        header(true)
    }

    fn row_line(row: &PersonalTokenRow, _list: &PersonalTokensPage) -> Line<'static> {
        row_line(row, true)
    }

    fn detail_title(_key: &str) -> String {
        texts::DETAIL_TITLE.to_string()
    }

    fn detail_lines(detail: &PersonalTokenDetailView, _ctx: &Ctx) -> Vec<Line<'static>> {
        detail_lines(detail)
    }

    fn blockers_op(key: &str) -> Option<Op> {
        Some(Self::detail_op(key))
    }

    fn delete_confirm(key: &str, blockers: Option<Value>) -> Confirm {
        revoke_confirm(key, blockers.and_then(|value| decode(value).ok()), true)
    }

    fn new_form(_fetched: Option<Value>) -> Result<FormOverlay, ManageError> {
        Err(ManageError::general(SERVICE_UNAVAILABLE))
    }

    fn edit_form(
        _row: &PersonalTokenRow,
        _fetched: Vec<Value>,
    ) -> Result<FormOverlay, ManageError> {
        Err(ManageError::general(SERVICE_UNAVAILABLE))
    }
}
