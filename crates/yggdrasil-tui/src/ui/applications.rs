//! Sezione Applicazioni del tenant (Fase 4, pezzo 2): elenco con ricerca,
//! scheda con permessi e token, creazione, modifica (anche sospensione e
//! riattivazione) ed eliminazione, token nuovi e revoca, come le pagine
//! `/{t}/admin/applications`. Si vedono con `Applications: Elenco`, la
//! scheda con `Lettura`, si gestiscono con `Scrittura`.
//!
//! Le regole (§6-§8) le applica il servizio: qui i moduli `Users` e
//! `Applications` non compaiono, i livelli sopra i propri non si offrono
//! (`ModuleView::max_level`) e le azioni che il servizio non accetterebbe
//! (`ApplicationRow::can_act`) non partono. Il valore di un token nuovo si
//! mostra in un riquadro finché chi legge non lo chiude: poi la TUI non lo
//! ha più.

use std::time::{SystemTime, UNIX_EPOCH};

use crossterm::event::{KeyCode, KeyEvent};
use ratatui::Frame;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use serde_json::Value;

use yggdrasil_ui::applications as texts;
use yggdrasil_ui::pages::dashboard::format_restart;
use yggdrasil_ui::pages::manage::{matches_search, parse_iso_date};
use yggdrasil_ui::server::{
    AccessLevel, ApplicationDetail, ApplicationInput, ApplicationRow, ApplicationUpdateInput,
    ApplicationsView, CreatedTokenView, ManageError, ModuleView, Permissions, TokenInput, TokenRow,
    TokenState, WebhooksView,
};
use yggdrasil_ui::webhooks as webhook_texts;

use crate::protocol::Op;
use crate::ui::app::{Ctx, Effects, FormOverlay, Notice, Overlay, Submit, decode};
use crate::ui::confirm::{Confirm, Then};
use crate::ui::form::{Field, Form};
use crate::ui::layout::{KeyHint, centered, error_style, hint_spans, muted_style, popup, wrapped};
use crate::ui::manage::{DetailKey, Kind, Opened, Save, clip, fit, form_overlay, heading, item};
use crate::ui::roles::{GRANT_FIELDS, grant_fields, grants_of};
use crate::ui::shell::Section;
use crate::ui::webhooks::{WebhooksScreen, webhook_line};

#[derive(Debug, Clone)]
pub struct Applications;

pub const MAX_NAME_CHARS: usize = 60;
const MAX_DESCRIPTION_CHARS: usize = 200;
const MAX_LABEL_CHARS: usize = 60;
/// Moduli che non si concedono mai a un'applicazione: il server non li
/// manda, e qui non si offrono comunque.
const NOT_GRANTABLE: [&str; 2] = ["Users", "Applications"];
/// Giorno giuliano del 1970-01-01.
const UNIX_EPOCH_JULIAN_DAY: i64 = 2_440_588;

/// Moduli concedibili a un'applicazione, nell'ordine del catalogo.
pub fn grantable(modules: &[ModuleView]) -> Vec<ModuleView> {
    modules
        .iter()
        .filter(|module| !NOT_GRANTABLE.contains(&module.module.as_str()))
        .take(GRANT_FIELDS.len())
        .cloned()
        .collect()
}

fn module_keys(modules: &[ModuleView]) -> Vec<String> {
    modules.iter().map(|module| module.module.clone()).collect()
}

fn state_options() -> Vec<(String, String)> {
    vec![
        ("true".to_string(), texts::STATUS_ACTIVE.to_string()),
        ("false".to_string(), texts::STATUS_DISABLED.to_string()),
    ]
}

/// Modulo di un'applicazione: nuova (`current` assente) o da modificare,
/// con lo stato e i livelli attuali. Solo i moduli concedibili, con i
/// livelli fino ai propri.
pub fn application_form(
    title: &str,
    modules: &[ModuleView],
    current: Option<&ApplicationRow>,
) -> Form {
    let mut fields = vec![
        Field::text("name", texts::FIELD_NAME)
            .with_value(current.map(|app| app.name.clone()).unwrap_or_default())
            .max_chars(MAX_NAME_CHARS)
            .hint(texts::FIELD_NAME_HINT),
        Field::text("description", texts::FIELD_DESCRIPTION)
            .with_value(
                current
                    .and_then(|app| app.description.clone())
                    .unwrap_or_default(),
            )
            .max_chars(MAX_DESCRIPTION_CHARS),
    ];
    if let Some(app) = current {
        fields.push(
            Field::select("active", texts::FIELD_ACTIVE, state_options())
                .with_value(app.active.to_string())
                .hint(texts::FIELD_ACTIVE_HINT),
        );
    }
    let modules = grantable(modules);
    fields.extend(grant_fields(
        &modules,
        current.map_or(&[][..], |app| app.grants.as_slice()),
    ));
    Form::new(title, fields)
}

/// Operazione del modulo di un'applicazione (`modules`: i moduli dei campi
/// dei livelli, nell'ordine). Nome di 1-60 caratteri e descrizione di al
/// più 200, come nel servizio.
pub fn op(save: &Save, modules: &[String], form: &Form) -> Result<Op, ManageError> {
    let name = form.value("name").trim().to_string();
    if !(1..=MAX_NAME_CHARS).contains(&name.chars().count()) {
        return Err(ManageError::at("name", texts::INVALID_NAME));
    }
    let description = form.value("description").trim().to_string();
    if description.chars().count() > MAX_DESCRIPTION_CHARS {
        return Err(ManageError::at("description", texts::INVALID_DESCRIPTION));
    }
    let grants = grants_of(form, modules);
    Ok(match save {
        Save::Create => Op::ApplicationCreate {
            input: ApplicationInput {
                name,
                description,
                grants,
            },
        },
        Save::Update(id) => Op::ApplicationUpdate {
            id: id.clone(),
            input: ApplicationUpdateInput {
                name,
                description,
                grants,
                active: form.value("active") != "false",
            },
        },
    })
}

pub fn done(save: &Save) -> String {
    match save {
        Save::Create => texts::CREATED.to_string(),
        Save::Update(_) => texts::SAVED.to_string(),
    }
}

/// Modulo del token nuovo dell'applicazione `app`.
pub fn token_form(app: &ApplicationRow) -> FormOverlay {
    form_overlay(
        vec![
            item_text(texts::COL_NAME, &app.name),
            texts::TOKENS_DESCRIPTION.to_string(),
        ],
        Form::new(
            texts::NEW_TOKEN,
            vec![
                Field::text("label", texts::FIELD_LABEL)
                    .max_chars(MAX_LABEL_CHARS)
                    .hint(texts::FIELD_LABEL_HINT),
                Field::text("expires_at", texts::FIELD_EXPIRES)
                    .max_chars(10)
                    .hint(format!("{} Formato AAAA-MM-GG.", texts::FIELD_EXPIRES_HINT)),
            ],
        ),
        Submit::ApplicationToken(app.id.clone()),
    )
}

fn item_text(label: &str, value: &str) -> String {
    format!("{label}: {value}")
}

/// Oggi (UTC), in giorni dal 1970-01-01.
pub fn today_days() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|elapsed| i64::try_from(elapsed.as_secs() / 86_400).ok())
        .unwrap_or(0)
}

/// Operazione del token nuovo dell'applicazione `app_id`: etichetta di al
/// più 60 caratteri; ultimo giorno `AAAA-MM-GG` facoltativo, da oggi
/// (`today`, giorni dal 1970-01-01) in poi. Il servizio controlla di
/// nuovo, nel fuso del centralino.
pub fn token_op(app_id: &str, form: &Form, today: i64) -> Result<Op, ManageError> {
    let label = form.value("label").trim().to_string();
    if label.chars().count() > MAX_LABEL_CHARS {
        return Err(ManageError::at("label", texts::INVALID_LABEL));
    }
    let expires_on = form.value("expires_at").trim().to_string();
    if !expires_on.is_empty() {
        let invalid = || ManageError::at("expires_at", texts::INVALID_EXPIRES);
        let date = parse_iso_date(&expires_on).ok_or_else(invalid)?;
        if i64::from(date.to_julian_day()) - UNIX_EPOCH_JULIAN_DAY < today {
            return Err(invalid());
        }
    }
    Ok(Op::ApplicationTokenCreate {
        id: app_id.to_string(),
        input: TokenInput { label, expires_on },
    })
}

/// Token appena creato da mostrare una volta: solo per l'invio del modulo
/// di un token.
pub fn created_token(submit: &Submit, reply: &Value) -> Option<CreatedTokenView> {
    match submit {
        Submit::ApplicationToken(_) => decode(reply.clone()).ok(),
        _ => None,
    }
}

/// Riquadro del token appena creato: resta finché chi legge non lo chiude.
pub fn render_token(frame: &mut Frame, created: &CreatedTokenView) {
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

fn when(unix: Option<i64>, none: &str) -> String {
    unix.map_or_else(|| none.to_string(), format_restart)
}

fn header() -> String {
    format!(
        "{} {} {} {} {}",
        fit(texts::COL_NAME, 24),
        fit(texts::COL_STATUS, 8),
        fit(texts::COL_GRANTS, 10),
        fit(texts::COL_ACTIVE_TOKENS, 12),
        texts::COL_LAST_USED
    )
}

fn row_line(row: &ApplicationRow) -> Line<'static> {
    Line::raw(format!(
        "{} {} {} {} {}",
        fit(&row.name, 24),
        fit(texts::status_label(row.active), 8),
        fit(&texts::grants_summary(row.granted_modules()), 10),
        fit(&row.active_tokens.to_string(), 12),
        clip(&when(row.last_used_unix, texts::NEVER), 24)
    ))
}

/// Sezione «Webhook» della scheda: i webhook letti con la scheda (l'elenco
/// breve, mai l'URL intero) e il tasto per aprirli.
fn webhook_lines(opened: &Opened<Applications>) -> Vec<Line<'static>> {
    let mut lines = vec![Line::raw(""), heading(webhook_texts::SECTION_TITLE)];
    if let Some(Some(error)) = opened.more_errors.first() {
        lines.push(Line::styled(error.clone(), error_style()));
    }
    let view = opened
        .more
        .first()
        .and_then(Option::as_ref)
        .and_then(|value| decode::<WebhooksView>(value.clone()).ok());
    match view {
        None => lines.push(Line::styled("Lettura in corso…", muted_style())),
        Some(view) if view.webhooks.is_empty() => {
            lines.push(Line::styled(webhook_texts::NO_WEBHOOKS, muted_style()));
        }
        Some(view) => lines.extend(view.webhooks.iter().map(|row| webhook_line(row, false))),
    }
    lines
}

fn token_line(token: &TokenRow) -> Line<'static> {
    let label = token.label.as_deref().unwrap_or(texts::NO_LABEL);
    let line = Line::raw(format!(
        "{} {} {} {}: {}",
        fit(label, 16),
        fit(&token.prefix, 30),
        fit(texts::token_state_label(token.state), 9),
        texts::COL_EXPIRES,
        when(token.expires_unix, texts::NO_EXPIRY)
    ));
    if token.state == TokenState::Active {
        line
    } else {
        line.style(muted_style())
    }
}

/// Perché non si può agire sull'applicazione (`None`: si può).
fn refusal(detail: &ApplicationDetail) -> Option<&'static str> {
    if !detail.can_write {
        Some(texts::READ_ONLY)
    } else if !detail.application.can_act {
        Some(texts::ABOVE_OWN)
    } else {
        None
    }
}

fn refused(message: &'static str) -> Option<DetailKey> {
    Some(DetailKey::Effects(Box::new(Effects::notice(
        Notice::error(message),
    ))))
}

fn revoke_confirm(app_id: &str, token: &TokenRow) -> Confirm {
    let label = token.label.as_deref().unwrap_or(texts::NO_LABEL);
    Confirm::new(
        format!("{} il token {}?", texts::REVOKE, token.prefix),
        vec![
            item_text(texts::COL_LABEL, label),
            texts::REVOKE_DESCRIPTION.to_string(),
        ],
        "revoca",
        Then::Call {
            op: Box::new(Op::ApplicationTokenRevoke {
                id: app_id.to_string(),
                token_id: token.id.clone(),
            }),
            done: texts::TOKEN_REVOKED_DONE.to_string(),
        },
    )
}

impl Kind for Applications {
    type List = ApplicationsView;
    type Row = ApplicationRow;
    type Detail = ApplicationDetail;
    type Extra = ();

    const SECTION: Section = Section::Applications;
    const NOUN: (&'static str, &'static str) = ("applicazione", "applicazioni");
    const EMPTY_TITLE: &'static str = "Nessuna applicazione";
    const EMPTY_WRITE: &'static str =
        "Crea un'applicazione (tasto n), poi un suo token per collegare il programma.";
    const EMPTY_READ: &'static str = "Non ci sono applicazioni.";

    fn level(permissions: &Permissions) -> AccessLevel {
        permissions.applications
    }

    fn list_op() -> Op {
        Op::ApplicationsList {
            q: String::new(),
            after: String::new(),
        }
    }

    fn detail_op(key: &str) -> Op {
        Op::ApplicationGet {
            id: key.to_string(),
        }
    }

    fn rows(list: &ApplicationsView) -> &[ApplicationRow] {
        &list.applications
    }

    fn visible(list: &ApplicationsView, query: &str) -> Vec<ApplicationRow> {
        list.applications
            .iter()
            .filter(|app| {
                matches_search(
                    query,
                    &[&app.name, app.description.as_deref().unwrap_or("")],
                )
            })
            .cloned()
            .collect()
    }

    fn key(row: &ApplicationRow) -> &str {
        &row.id
    }

    fn summary(list: &ApplicationsView) -> Vec<Line<'static>> {
        if list.next_cursor.is_some() {
            return vec![Line::styled(
                "Elenco parziale: le altre applicazioni non sono mostrate.",
                muted_style(),
            )];
        }
        Vec::new()
    }

    fn header(_list: &ApplicationsView) -> String {
        header()
    }

    fn row_line(row: &ApplicationRow, _list: &ApplicationsView) -> Line<'static> {
        row_line(row)
    }

    fn detail_title(_key: &str) -> String {
        "Applicazione".to_string()
    }

    fn detail_lines(detail: &ApplicationDetail, _ctx: &Ctx) -> Vec<Line<'static>> {
        let app = &detail.application;
        let mut lines = vec![
            item(texts::COL_NAME, app.name.clone()),
            item(
                texts::FIELD_DESCRIPTION,
                app.description.clone().unwrap_or_else(|| "—".to_string()),
            ),
            item(texts::COL_STATUS, texts::status_label(app.active)),
            item(texts::COL_ACTIVE_TOKENS, app.active_tokens.to_string()),
            item(texts::COL_LAST_USED, when(app.last_used_unix, texts::NEVER)),
            item(texts::COL_CREATED, format_restart(app.created_unix)),
        ];
        if let Some(reason) = refusal(detail) {
            lines.push(Line::raw(reason));
        }
        lines.push(Line::raw(""));
        lines.push(heading(texts::FIELD_GRANTS));
        let granted: Vec<_> = app
            .grants
            .iter()
            .filter(|grant| grant.level != AccessLevel::Nessuno)
            .collect();
        if granted.is_empty() {
            lines.push(Line::styled(
                format!("  {}", texts::grants_summary(0)),
                muted_style(),
            ));
        }
        for grant in granted {
            let label = detail
                .modules
                .iter()
                .find(|module| module.module == grant.module)
                .map_or(grant.module.as_str(), |module| module.label.as_str());
            lines.push(Line::raw(format!(
                "  {} {}",
                fit(label, 28),
                yggdrasil_ui::users::level_label(grant.level)
            )));
        }
        lines.push(Line::raw(""));
        lines.push(heading(texts::TOKENS_TITLE));
        lines.push(Line::styled(texts::TOKENS_DESCRIPTION, muted_style()));
        lines
    }

    fn items(opened: &Opened<Self>) -> Vec<Line<'static>> {
        opened.detail.tokens.iter().map(token_line).collect()
    }

    fn after_items(opened: &Opened<Self>, _ctx: &Ctx) -> Vec<Line<'static>> {
        let mut lines = Vec::new();
        if opened.detail.tokens.is_empty() {
            lines.push(Line::styled(texts::NO_TOKENS, muted_style()));
        }
        lines.extend(webhook_lines(opened));
        lines
    }

    /// I webhook dell'applicazione, per la sezione della scheda.
    fn more_ops(key: &str) -> Vec<Op> {
        vec![Op::WebhooksList {
            app_id: key.to_string(),
        }]
    }

    /// `w` apre i webhook: si leggono con `Applications: Lettura`, come la
    /// scheda; le azioni dentro la finestra seguono `can_act`.
    fn own_detail_key(
        key: KeyEvent,
        opened: &Opened<Self>,
        permissions: &Permissions,
    ) -> Option<DetailKey> {
        if key.code != KeyCode::Char('w') || permissions.applications < AccessLevel::Lettura {
            return None;
        }
        let app = &opened.detail.application;
        Some(DetailKey::Effects(Box::new(WebhooksScreen::open(
            &app.id, &app.name,
        ))))
    }

    fn own_detail_hints(_opened: &Opened<Self>, permissions: &Permissions) -> Vec<KeyHint> {
        if permissions.applications < AccessLevel::Lettura {
            return Vec::new();
        }
        vec![("w", "webhook")]
    }

    /// `t` token nuovo, `x` revoca il token scelto (solo se attivo).
    fn detail_key(key: KeyEvent, opened: &Opened<Self>) -> Option<DetailKey> {
        let detail = opened.detail;
        match (key.code, opened.cursor) {
            (KeyCode::Char('t'), _) => match refusal(detail) {
                Some(reason) => refused(reason),
                None => Some(DetailKey::Effects(Box::new(Effects::overlay(
                    Overlay::Form(token_form(&detail.application)),
                )))),
            },
            (KeyCode::Char('x'), Some(index)) => {
                let token = detail.tokens.get(index)?;
                if token.state != TokenState::Active {
                    return None;
                }
                match refusal(detail) {
                    Some(reason) => refused(reason),
                    None => Some(DetailKey::Effects(Box::new(Effects::overlay(
                        Overlay::Confirm(revoke_confirm(&detail.application.id, token)),
                    )))),
                }
            }
            _ => None,
        }
    }

    fn detail_hints(opened: &Opened<Self>) -> Vec<KeyHint> {
        if refusal(opened.detail).is_some() {
            return Vec::new();
        }
        let mut hints = vec![("t", "nuovo token")];
        let active = opened
            .cursor
            .and_then(|index| opened.detail.tokens.get(index))
            .is_some_and(|token| token.state == TokenState::Active);
        if active {
            hints.push(("x", "revoca token"));
        }
        hints
    }

    /// La scheda: serve il nome nella conferma (e se si può agire).
    fn blockers_op(key: &str) -> Option<Op> {
        Some(Self::detail_op(key))
    }

    fn delete_confirm(key: &str, blockers: Option<Value>) -> Confirm {
        let detail: Option<ApplicationDetail> = blockers.and_then(|value| decode(value).ok());
        let question = match &detail {
            Some(detail) => format!("Eliminare l'applicazione {}?", detail.application.name),
            None => "Eliminare l'applicazione?".to_string(),
        };
        if let Some(reason) = detail.as_ref().and_then(refusal) {
            return Confirm::notice(question, vec![reason.to_string()]);
        }
        Confirm::new(
            question,
            vec![texts::DELETE_DESCRIPTION.to_string()],
            "elimina",
            Then::Call {
                op: Box::new(Op::ApplicationDelete {
                    id: key.to_string(),
                }),
                done: texts::DELETED.to_string(),
            },
        )
    }

    fn new_fetch() -> Option<Op> {
        Some(Self::list_op())
    }

    fn new_form(fetched: Option<Value>) -> Result<FormOverlay, ManageError> {
        let view: ApplicationsView = fetched
            .ok_or_else(|| ManageError::general(yggdrasil_ui::server::SERVICE_UNAVAILABLE))
            .and_then(decode)?;
        if !view.can_write {
            return Err(ManageError::general(texts::READ_ONLY));
        }
        let modules = grantable(&view.modules);
        Ok(form_overlay(
            vec![texts::FIELD_GRANTS_HINT.to_string()],
            application_form(texts::NEW_APPLICATION, &modules, None),
            Submit::Application(Save::Create, module_keys(&modules)),
        ))
    }

    /// La scheda appena letta: stato, permessi e moduli aggiornati.
    fn edit_fetch(key: &str) -> Vec<Op> {
        vec![Self::detail_op(key)]
    }

    fn edit_form(_row: &ApplicationRow, fetched: Vec<Value>) -> Result<FormOverlay, ManageError> {
        let detail: ApplicationDetail = fetched
            .into_iter()
            .next()
            .ok_or_else(|| ManageError::general(yggdrasil_ui::server::SERVICE_UNAVAILABLE))
            .and_then(decode)?;
        if let Some(reason) = refusal(&detail) {
            return Err(ManageError::general(reason));
        }
        let modules = grantable(&detail.modules);
        let app = &detail.application;
        Ok(form_overlay(
            vec![texts::FIELD_GRANTS_HINT.to_string()],
            application_form(&format!("Applicazione {}", app.name), &modules, Some(app)),
            Submit::Application(Save::Update(app.id.clone()), module_keys(&modules)),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::form::FieldKind;
    use yggdrasil_ui::server::GrantView;

    fn module(key: &str, max: AccessLevel) -> ModuleView {
        ModuleView {
            module: key.to_string(),
            label: key.to_string(),
            description: String::new(),
            max_level: max,
        }
    }

    fn catalog() -> Vec<ModuleView> {
        vec![
            module("Extensions", AccessLevel::Scrittura),
            module("Users", AccessLevel::Scrittura),
            module("Cdr", AccessLevel::Lettura),
            module("Applications", AccessLevel::Scrittura),
        ]
    }

    fn row(can_act: bool) -> ApplicationRow {
        ApplicationRow {
            id: "app-1".to_string(),
            name: "crm".to_string(),
            description: None,
            active: true,
            grants: vec![GrantView {
                module: "Cdr".to_string(),
                level: AccessLevel::Lettura,
            }],
            active_tokens: 1,
            last_used_unix: None,
            created_unix: 0,
            updated_unix: 0,
            created_by: "mario".to_string(),
            can_act,
        }
    }

    fn token(state: TokenState) -> TokenRow {
        TokenRow {
            id: "0123456789abcdef".to_string(),
            label: Some("produzione".to_string()),
            prefix: "yggt_acme_0123456789abcdef".to_string(),
            state,
            created_unix: 0,
            created_by: "mario".to_string(),
            expires_unix: None,
            last_used_unix: None,
            revoked_unix: None,
        }
    }

    fn set(form: &mut Form, name: &str, value: &str) {
        if let Some(field) = form.field_mut(name) {
            field.value = value.to_string();
        }
    }

    fn keys(modules: &[ModuleView]) -> Vec<String> {
        module_keys(&grantable(modules))
    }

    #[test]
    fn name_from_one_to_sixty_characters() {
        let mut form = application_form("Nuova", &catalog(), None);
        let modules = keys(&catalog());
        for bad in ["", "   ", &"x".repeat(61)] {
            set(&mut form, "name", bad);
            assert_eq!(
                op(&Save::Create, &modules, &form).unwrap_err(),
                ManageError::at("name", texts::INVALID_NAME),
                "{bad:?}"
            );
        }
        for good in ["a", &"è".repeat(60)] {
            set(&mut form, "name", good);
            assert!(op(&Save::Create, &modules, &form).is_ok(), "{good:?}");
        }
        set(&mut form, "description", &"d".repeat(201));
        assert_eq!(
            op(&Save::Create, &modules, &form).unwrap_err(),
            ManageError::at("description", texts::INVALID_DESCRIPTION)
        );
        // Il campo non accetta oltre 60 caratteri.
        assert_eq!(
            form.field("name").and_then(|field| field.max_chars),
            Some(MAX_NAME_CHARS)
        );
    }

    #[test]
    fn users_and_applications_are_never_offered() {
        let form = application_form("Nuova", &catalog(), Some(&row(true)));
        let labels: Vec<&str> = form
            .fields
            .iter()
            .map(|field| field.label.as_str())
            .collect();
        assert!(labels.contains(&"Extensions"), "{labels:?}");
        assert!(labels.contains(&"Cdr"), "{labels:?}");
        assert!(!labels.contains(&"Users"), "{labels:?}");
        assert!(!labels.contains(&"Applications"), "{labels:?}");
        assert_eq!(keys(&catalog()), vec!["Extensions", "Cdr"]);
        // Anche se il server li mandasse, non partono nelle voci.
        let view = ApplicationsView {
            applications: Vec::new(),
            next_cursor: None,
            modules: catalog(),
            can_write: true,
        };
        let overlay = Applications::new_form(Some(serde_json::to_value(view).unwrap())).unwrap();
        let Submit::Application(Save::Create, modules) = &overlay.submit else {
            panic!("invio di un'applicazione atteso");
        };
        assert_eq!(modules, &["Extensions", "Cdr"]);
    }

    #[test]
    fn levels_above_own_are_not_selectable() {
        let mut form = application_form("Nuova", &catalog(), None);
        let cdr = form
            .fields
            .iter()
            .find(|field| field.label == "Cdr")
            .unwrap();
        let FieldKind::Select(options) = &cdr.kind else {
            panic!("campo a scelta atteso");
        };
        let offered: Vec<&str> = options.iter().map(|(key, _)| key.as_str()).collect();
        assert_eq!(offered, ["Nessuno", "Elenco", "Lettura"]);
        // Il livello scelto parte nelle voci, nell'ordine dei moduli.
        set(&mut form, "name", "crm");
        let cdr_name = form
            .fields
            .iter()
            .find(|field| field.label == "Cdr")
            .unwrap()
            .name;
        set(&mut form, cdr_name, "Lettura");
        let Ok(Op::ApplicationCreate { input }) = op(&Save::Create, &keys(&catalog()), &form)
        else {
            panic!("creazione attesa");
        };
        assert_eq!(
            input.grants,
            vec![GrantView {
                module: "Cdr".to_string(),
                level: AccessLevel::Lettura,
            }]
        );
    }

    #[test]
    fn edit_keeps_state_and_needs_can_act() {
        let detail = |can_act: bool, can_write: bool| {
            serde_json::to_value(ApplicationDetail {
                application: row(can_act),
                tokens: Vec::new(),
                modules: catalog(),
                can_write,
            })
            .unwrap()
        };
        assert_eq!(
            Applications::edit_form(&row(false), vec![detail(false, true)]).unwrap_err(),
            ManageError::general(texts::ABOVE_OWN)
        );
        assert_eq!(
            Applications::edit_form(&row(false), vec![detail(false, false)]).unwrap_err(),
            ManageError::general(texts::READ_ONLY)
        );
        let overlay = Applications::edit_form(&row(true), vec![detail(true, true)]).unwrap();
        let mut form = overlay.form;
        assert_eq!(form.value("name"), "crm");
        assert_eq!(form.value("active"), "true");
        set(&mut form, "active", "false");
        let Submit::Application(save, modules) = &overlay.submit else {
            panic!("invio di un'applicazione atteso");
        };
        let Ok(Op::ApplicationUpdate { id, input }) = op(save, modules, &form) else {
            panic!("modifica attesa");
        };
        assert_eq!(id, "app-1");
        assert!(!input.active);
        assert_eq!(input.grants.len(), 1);
    }

    #[test]
    fn expiry_in_the_past_is_refused() {
        let overlay = token_form(&row(true));
        let mut form = overlay.form;
        // 2026-12-09 = 20_796 giorni dal 1970-01-01.
        let today = 20_796;
        for (value, ok) in [
            ("", true),
            ("2026-12-09", true),
            ("2027-01-31", true),
            ("2026-12-08", false),
            ("2000-01-01", false),
            ("domani", false),
            ("2026-02-30", false),
        ] {
            set(&mut form, "expires_at", value);
            let result = token_op("app-1", &form, today);
            if ok {
                assert!(result.is_ok(), "{value}");
            } else {
                assert_eq!(
                    result.unwrap_err(),
                    ManageError::at("expires_at", texts::INVALID_EXPIRES),
                    "{value}"
                );
            }
        }
        set(&mut form, "expires_at", "2026-12-31");
        set(&mut form, "label", &"e".repeat(61));
        assert_eq!(
            token_op("app-1", &form, today).unwrap_err(),
            ManageError::at("label", texts::INVALID_LABEL)
        );
        set(&mut form, "label", " ufficio ");
        assert_eq!(
            token_op("app-1", &form, today).unwrap(),
            Op::ApplicationTokenCreate {
                id: "app-1".to_string(),
                input: TokenInput {
                    label: "ufficio".to_string(),
                    expires_on: "2026-12-31".to_string(),
                },
            }
        );
        assert!(today_days() > today - 1);
    }

    #[test]
    fn token_value_only_from_the_create_reply_and_never_in_debug() {
        let reply = serde_json::to_value(CreatedTokenView {
            token: token(TokenState::Active),
            value: "yggt_acme_0123456789abcdef_SEGRETOsegretoSEGRETOsegretoSEGRETOsegr".to_string(),
        })
        .unwrap();
        let created = created_token(&Submit::ApplicationToken("app-1".into()), &reply).unwrap();
        assert!(created.value.ends_with("SEGRETOsegr"));
        let debug = format!("{:?}", Overlay::Token(created));
        assert!(!debug.contains("SEGRETO"), "{debug}");
        // Le altre risposte non aprono il riquadro.
        assert!(created_token(&Submit::Application(Save::Create, Vec::new()), &reply).is_none());
    }

    /// Dal dettaglio: `t`, il modulo, l'invio; il valore nel riquadro
    /// finché non si chiude, poi né a video né nello stato.
    #[test]
    fn new_token_is_shown_until_closed_then_gone() {
        use crate::protocol::{Identity, LogPaths, ServiceMode};
        use crate::service::InitSystem;
        use crate::ui::app::{Action, App, ConnectOutcome, Env, Purpose};
        use crate::ui::manage::Fetch;
        use crossterm::event::KeyModifiers;
        use ratatui::Terminal;
        use ratatui::backend::TestBackend;

        const VALUE: &str = "yggt_acme_0123456789abcdef_Zq8mWc4LkP2vN7xR1tB9yH3sD6fG0jK5aE8uQ2w";
        let screen = |app: &App| {
            let mut terminal = Terminal::new(TestBackend::new(120, 32)).unwrap();
            terminal.draw(|frame| app.render(frame)).unwrap();
            let buffer = terminal.backend().buffer();
            let mut out = String::new();
            for y in 0..buffer.area.height {
                for x in 0..buffer.area.width {
                    out.push_str(buffer[(x, y)].symbol());
                }
                out.push('\n');
            }
            out
        };
        let press =
            |app: &mut App, code: KeyCode| app.handle_key(KeyEvent::new(code, KeyModifiers::NONE));
        let mut app = App::new(Env {
            is_root: false,
            init: Some(InitSystem::Systemd),
            logs: LogPaths {
                yggdrasil: "/var/log/yggdrasil/yggdrasil.log".into(),
                asterisk: "/var/log/yggdrasil/asterisk.log".into(),
            },
            openrc_logs: Vec::new(),
            sudo_command: "sudo yggdrasil tui".to_string(),
        });
        app.start();
        app.on_connect(ConnectOutcome::Connected(ServiceMode::Normal));
        app.on_login(Ok(Identity::Tenant {
            must_change_password: false,
            tenant: "acme".into(),
            username: "mario".into(),
            permissions: Permissions::all(AccessLevel::Scrittura),
        }));
        let index = app
            .menu_labels()
            .iter()
            .position(|label| *label == texts::TITLE)
            .unwrap();
        for _ in 0..index {
            press(&mut app, KeyCode::Down);
        }
        press(&mut app, KeyCode::Enter);
        press(&mut app, KeyCode::Tab);
        let section = |fetch| Purpose::Manage(Section::Applications, fetch);
        let list = ApplicationsView {
            applications: vec![row(true)],
            next_cursor: None,
            modules: catalog(),
            can_write: true,
        };
        app.on_reply(
            section(Fetch::List),
            Ok(serde_json::to_value(list).unwrap()),
        );
        assert!(screen(&app).contains("crm"));
        press(&mut app, KeyCode::Enter);
        let detail = ApplicationDetail {
            application: row(true),
            tokens: Vec::new(),
            modules: catalog(),
            can_write: true,
        };
        app.on_reply(
            section(Fetch::Detail(0)),
            Ok(serde_json::to_value(detail).unwrap()),
        );
        assert!(screen(&app).contains(texts::NO_TOKENS), "{}", screen(&app));

        press(&mut app, KeyCode::Char('t'));
        assert!(screen(&app).contains(texts::NEW_TOKEN), "{}", screen(&app));
        for c in "ufficio".chars() {
            press(&mut app, KeyCode::Char(c));
        }
        let actions = press(&mut app, KeyCode::Enter);
        let [Action::Call { purpose, op }] = actions.as_slice() else {
            panic!("invio atteso: {actions:?}");
        };
        assert_eq!(*purpose, Purpose::Submit);
        assert!(
            matches!(op, Op::ApplicationTokenCreate { id, input } if id == "app-1" && input.label == "ufficio"),
            "{op:?}"
        );
        let created = CreatedTokenView {
            token: token(TokenState::Active),
            value: VALUE.to_string(),
        };
        app.on_reply(Purpose::Submit, Ok(serde_json::to_value(created).unwrap()));
        let out = screen(&app);
        assert!(out.contains(VALUE), "{out}");
        assert!(out.contains(texts::TOKEN_COPY_NOW), "{out}");
        // Altri tasti non lo chiudono.
        press(&mut app, KeyCode::Char('x'));
        assert!(screen(&app).contains(VALUE));

        press(&mut app, KeyCode::Enter);
        assert!(app.overlays.is_empty());
        assert!(!screen(&app).contains(VALUE));
        assert!(!format!("{:?}", app.overlays).contains("Zq8mWc4"));
    }

    #[test]
    fn revoke_only_active_tokens_of_applications_one_can_act_on() {
        let detail = ApplicationDetail {
            application: row(true),
            tokens: vec![token(TokenState::Active), token(TokenState::Revoked)],
            modules: catalog(),
            can_write: true,
        };
        let opened = |detail: &ApplicationDetail, cursor| {
            let key = KeyEvent::from(KeyCode::Char('x'));
            let opened = Opened {
                key: "app-1",
                detail,
                extra: None,
                more: &[],
                more_errors: &[],
                cursor: Some(cursor),
            };
            Applications::detail_key(key, &opened)
        };
        match opened(&detail, 0) {
            Some(DetailKey::Effects(effects)) => match effects.overlay {
                Some(Overlay::Confirm(confirm)) => assert_eq!(
                    confirm.then,
                    Then::Call {
                        op: Box::new(Op::ApplicationTokenRevoke {
                            id: "app-1".to_string(),
                            token_id: "0123456789abcdef".to_string(),
                        }),
                        done: texts::TOKEN_REVOKED_DONE.to_string(),
                    }
                ),
                other => panic!("conferma attesa: {other:?}"),
            },
            _ => panic!("conferma attesa"),
        }
        assert!(opened(&detail, 1).is_none());
        let above = ApplicationDetail {
            application: row(false),
            ..detail
        };
        match opened(&above, 0) {
            Some(DetailKey::Effects(effects)) => {
                assert_eq!(effects.notice, Some(Notice::error(texts::ABOVE_OWN)))
            }
            _ => panic!("avviso atteso"),
        }
    }
}
