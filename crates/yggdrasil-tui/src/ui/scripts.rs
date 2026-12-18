//! Script nella TUI (Fase 5, pezzo 4a, spec degli script §24): la
//! schermata «Script», accanto a «Instradamenti dinamici» e come la pagina
//! `/{t}/admin/scripts` del pannello. Elenco (con l'avviso dell'isolamento
//! non disponibile), scheda (codice in sola lettura che scorre, permessi,
//! `used_by`, `problems`), creazione e modifica con il campo multilinea del
//! codice e i permessi come righe di testo, verifica della sintassi del
//! codice salvato (tasto `v`), eliminazione con conferma (rifiutata con
//! l'elenco `in_use` se un passo lo usa).
//!
//! Le regole (§13) le applica il servizio: errori di sintassi («riga R,
//! colonna C: errore di sintassi.») e righe dei permessi tornano come dati
//! e restano nel modulo, accanto al campo. Nessuna operazione esegue uno
//! script e il valore di un segreto non c'è mai: un permesso di credenziale
//! porta solo l'identificatore, mostrato col nome del portafoglio.
//! Senza `Vault: Scrittura` le credenziali, e lo schema, l'host e la porta
//! degli host che citano, si guardano soltanto (§13.3). Niente richieste di
//! programmi (pezzo 4b).

use crossterm::event::{KeyCode, KeyEvent};
use ratatui::style::{Modifier, Style};
use ratatui::text::Line;
use serde_json::Value;

use yggdrasil_ui::pages::manage::matches_search;
use yggdrasil_ui::scripts as texts;
use yggdrasil_ui::server::{
    AccessLevel, ManageError, Permissions, ScriptCheck, ScriptEditorView, ScriptRow, ScriptSaved,
    ScriptsPage, SecretChoice,
};
use yggdrasil_wire::scripts::{
    CredentialGrant, CredentialMode, NetworkGrant, SandboxView, Scheme, ScriptDetail, ScriptInput,
    ScriptPatchInput,
};

use crate::protocol::Op;
use crate::ui::app::{Ctx, Effects, FormOverlay, Notice, Submit, decode};
use crate::ui::confirm::{Confirm, Then};
use crate::ui::form::{Field, Form};
use crate::ui::layout::{KeyHint, error_style, muted_style};
use crate::ui::manage::{DetailKey, Kind, Opened, fit, form_overlay, heading, item};
use crate::ui::shell::Section;

/// Script del tenant.
#[derive(Debug, Clone)]
pub struct Scripts;

const MAX_NAME_CHARS: usize = 64;
const MAX_DESCRIPTION_CHARS: usize = 500;
/// Righe della finestra del codice nel modulo.
const CODE_ROWS: u16 = 12;
const NETWORK_ROWS: u16 = 4;
const CREDENTIAL_ROWS: u16 = 3;
/// L'identificatore che chiede i soli dati dell'editor (script nuovo).
const NEW: &str = "new";
/// Il codice di uno script nuovo.
const NEW_CODE: &str = "function main(vars) {\n  return { vars: {} };\n}\n";

const CHECK_HINT: &str = "verifica";
const CREATED_DONE: &str = "Script creato";
const SAVED_DONE: &str = "Script salvato";
const DELETED_DONE: &str = "Script eliminato";
const REVISION: &str = "Revisione";
const NETWORK_HINT: &str = "Una riga per host: schema (https o http), host e porta facoltativa, per esempio «https crm.example.com 443».";
const CREDENTIALS_HINT: &str = "Una riga per credenziale: nome nello script, credenziale del portafoglio, modalità (bearer, basic, header:Nome-Intestazione, query:parametro) e host separati da virgole, per esempio «crm crm_token bearer crm.example.com».";
const CODE_KEYS_HINT: &str = "Invio va a capo, Tab passa al campo dopo, Ctrl+S salva.";
const PARTIAL_LIST: &str = "Elenco parziale: m apre gli altri script.";

// ------------------------------------------------------------- righe ----

/// Un permesso di rete come riga del modulo: «https crm.example.com 443».
pub fn network_line(grant: &NetworkGrant) -> String {
    let scheme = match grant.scheme {
        Scheme::Https => "https",
        Scheme::Http => "http",
    };
    match grant.port {
        Some(port) => format!("{scheme} {} {port}", grant.host),
        None => format!("{scheme} {}", grant.host),
    }
}

/// I permessi di rete, uno per riga.
pub fn format_network(grants: &[NetworkGrant]) -> String {
    grants
        .iter()
        .map(network_line)
        .collect::<Vec<_>>()
        .join("\n")
}

/// I permessi di rete dalle righe del modulo; l'errore dice la riga.
pub fn parse_network(text: &str) -> Result<Vec<NetworkGrant>, String> {
    let mut grants = Vec::new();
    for (index, line) in numbered_lines(text) {
        let parts: Vec<&str> = line.split_whitespace().collect();
        let (scheme, host, port) = match parts.as_slice() {
            [scheme, host] => (*scheme, *host, None),
            [scheme, host, port] => (*scheme, *host, Some(*port)),
            _ => {
                return Err(format!(
                    "Riga {index}: scrivi schema, host e porta facoltativa"
                ));
            }
        };
        let scheme = match scheme.to_ascii_lowercase().as_str() {
            "https" => Scheme::Https,
            "http" => Scheme::Http,
            _ => return Err(format!("Riga {index}: lo schema è https o http")),
        };
        let port = port
            .map(|port| {
                port.parse::<u16>()
                    .map_err(|_| format!("Riga {index}: la porta è un numero da 1 a 65535"))
            })
            .transpose()?;
        grants.push(NetworkGrant {
            host: host.to_string(),
            scheme,
            port,
        });
    }
    Ok(grants)
}

/// La modalità di una credenziale come nel modulo.
fn mode_text(mode: &CredentialMode) -> String {
    match mode {
        CredentialMode::Bearer => "bearer".to_string(),
        CredentialMode::Basic => "basic".to_string(),
        CredentialMode::Header { header_name } => format!("header:{header_name}"),
        CredentialMode::Query { param } => format!("query:{param}"),
    }
}

/// Il nome della credenziale del portafoglio, o l'identificatore se non è
/// fra quelle elencate.
fn secret_name(id: &str, secrets: Option<&[SecretChoice]>) -> String {
    secrets
        .and_then(|secrets| secrets.iter().find(|secret| secret.id == id))
        .map_or_else(|| id.to_string(), |secret| secret.name.clone())
}

/// Un permesso di credenziale come riga del modulo: «crm crm_token bearer
/// crm.example.com». Mai il valore: solo il nome (o l'identificatore).
pub fn credential_line(grant: &CredentialGrant, secrets: Option<&[SecretChoice]>) -> String {
    format!(
        "{} {} {} {}",
        grant.name,
        secret_name(&grant.secret_id, secrets),
        mode_text(&grant.mode),
        grant.hosts.join(",")
    )
}

/// I permessi di credenziale, uno per riga.
pub fn format_credentials(grants: &[CredentialGrant], secrets: Option<&[SecretChoice]>) -> String {
    grants
        .iter()
        .map(|grant| credential_line(grant, secrets))
        .collect::<Vec<_>>()
        .join("\n")
}

/// I permessi di credenziale dalle righe del modulo: la credenziale si
/// scrive col nome del portafoglio (o con l'identificatore).
pub fn parse_credentials(
    text: &str,
    secrets: Option<&[SecretChoice]>,
) -> Result<Vec<CredentialGrant>, String> {
    let mut grants = Vec::new();
    for (index, line) in numbered_lines(text) {
        let mut parts = line.split_whitespace();
        let (Some(name), Some(secret), Some(mode)) = (parts.next(), parts.next(), parts.next())
        else {
            return Err(format!(
                "Riga {index}: scrivi nome, credenziale, modalità e host"
            ));
        };
        let hosts: Vec<String> = parts
            .flat_map(|part| part.split(','))
            .map(str::trim)
            .filter(|host| !host.is_empty())
            .map(str::to_string)
            .collect();
        let mode = match mode.split_once(':') {
            None if mode.eq_ignore_ascii_case("bearer") => CredentialMode::Bearer,
            None if mode.eq_ignore_ascii_case("basic") => CredentialMode::Basic,
            Some((kind, header_name))
                if kind.eq_ignore_ascii_case("header") && !header_name.is_empty() =>
            {
                CredentialMode::Header {
                    header_name: header_name.to_string(),
                }
            }
            Some((kind, param)) if kind.eq_ignore_ascii_case("query") && !param.is_empty() => {
                CredentialMode::Query {
                    param: param.to_string(),
                }
            }
            _ => {
                return Err(format!(
                    "Riga {index}: la modalità è bearer, basic, header:Nome o query:parametro"
                ));
            }
        };
        let secret_id = secrets
            .and_then(|secrets| secrets.iter().find(|choice| choice.name == secret))
            .map_or_else(|| secret.to_string(), |choice| choice.id.clone());
        grants.push(CredentialGrant {
            name: name.to_string(),
            secret_id,
            mode,
            hosts,
        });
    }
    Ok(grants)
}

/// Le righe non vuote, numerate da 1.
fn numbered_lines(text: &str) -> impl Iterator<Item = (usize, &str)> {
    text.lines()
        .enumerate()
        .map(|(index, line)| (index + 1, line.trim()))
        .filter(|(_, line)| !line.is_empty())
}

/// La porta che vale per un permesso di rete (443 o 80 se manca).
fn effective_port(grant: &NetworkGrant) -> u16 {
    grant.port.unwrap_or(match grant.scheme {
        Scheme::Https => 443,
        Scheme::Http => 80,
    })
}

fn same_host(a: &NetworkGrant, b: &NetworkGrant) -> bool {
    a.scheme == b.scheme && a.host == b.host && effective_port(a) == effective_port(b)
}

/// I permessi di rete che una credenziale cita: senza `Vault: Scrittura`
/// restano come sono.
fn cited_hosts(detail: &ScriptDetail) -> Vec<NetworkGrant> {
    detail
        .network
        .iter()
        .filter(|grant| {
            detail
                .credentials
                .iter()
                .any(|credential| credential.hosts.contains(&grant.host))
        })
        .cloned()
        .collect()
}

// ------------------------------------------------------------ moduli ----

/// Che cosa invia il modulo e quello che serve per leggerlo.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScriptSave {
    /// `None`: script nuovo.
    pub id: Option<String>,
    /// Chi scrive ha `Vault: Scrittura`: solo così le credenziali sono un
    /// campo e partono.
    pub can_use_secrets: bool,
    /// Credenziali del portafoglio, per leggerle per nome.
    secrets: Option<Vec<SecretChoice>>,
    /// Host citati da una credenziale, da lasciare come sono senza `Vault:
    /// Scrittura`.
    cited: Vec<NetworkGrant>,
}

/// Le righe dell'avviso dell'isolamento non disponibile (vuote se c'è).
pub fn sandbox_notice(sandbox: &SandboxView) -> Vec<String> {
    if sandbox.available {
        return Vec::new();
    }
    let mut lines = vec![
        texts::SANDBOX_TITLE.to_string(),
        texts::SANDBOX_TEXT.to_string(),
    ];
    if let Some(reason) = &sandbox.reason {
        lines.push(texts::sandbox_reason(reason));
    }
    lines
}

/// Il modulo di uno script nuovo (`view.detail` vuoto) o di uno esistente.
fn editor_overlay(view: &ScriptEditorView) -> FormOverlay {
    let detail = view.detail.as_ref();
    let secrets = view.secrets.as_deref();
    let mut intro = Vec::new();
    if detail.is_none() {
        intro.push(texts::NEW_DESCRIPTION.to_string());
    }
    intro.extend(sandbox_notice(&view.sandbox));
    let value = |get: fn(&ScriptDetail) -> String| detail.map(get).unwrap_or_default();
    let mut fields = vec![
        Field::text("name", texts::FIELD_NAME)
            .with_value(value(|d| d.name.clone()))
            .max_chars(MAX_NAME_CHARS)
            .hint(texts::FIELD_NAME_HINT),
        Field::text("description", texts::FIELD_DESCRIPTION)
            .with_value(value(|d| d.description.clone()))
            .max_chars(MAX_DESCRIPTION_CHARS),
        Field::multiline("code", texts::FIELD_CODE, CODE_ROWS)
            .with_value(detail.map_or_else(|| NEW_CODE.to_string(), |d| d.code.clone()))
            .hint(format!(
                "{} {} {CODE_KEYS_HINT}",
                texts::FIELD_CODE_HINT,
                texts::CONSOLE_NOTE
            )),
        Field::multiline("network", texts::NETWORK_TITLE, NETWORK_ROWS)
            .with_value(value(|d| format_network(&d.network)))
            .hint(format!("{} {NETWORK_HINT}", texts::NETWORK_DESCRIPTION)),
    ];
    let credentials = detail.map(|d| d.credentials.clone()).unwrap_or_default();
    if view.can_use_secrets {
        fields.push(
            Field::multiline("credentials", texts::CREDENTIALS_TITLE, CREDENTIAL_ROWS)
                .with_value(format_credentials(&credentials, secrets))
                .hint(format!(
                    "{} {CREDENTIALS_HINT}",
                    texts::CREDENTIALS_DESCRIPTION
                )),
        );
    } else {
        // Sola lettura (§13.3): le righe com'erano, con la nota.
        intro.push(texts::CREDENTIALS_READ_ONLY.to_string());
        if credentials.is_empty() {
            intro.push(texts::NO_CREDENTIALS.to_string());
        } else {
            intro.extend(
                credentials
                    .iter()
                    .map(|grant| format!("  {}", credential_line(grant, secrets))),
            );
        }
    }
    let title = detail.map_or_else(
        || texts::NEW_SCRIPT.to_string(),
        |d| format!("Modifica {}", d.name),
    );
    form_overlay(
        intro,
        Form::new(&title, fields),
        Submit::Script(ScriptSave {
            id: detail.map(|d| d.id.clone()),
            can_use_secrets: view.can_use_secrets,
            secrets: view.secrets.clone(),
            cited: detail.map(cited_hosts).unwrap_or_default(),
        }),
    )
}

/// Operazione dai valori del modulo; le regole sono del servizio, che
/// risponde con i testi del pannello (o con gli errori come dati).
pub fn op(save: &ScriptSave, form: &Form) -> Result<Op, ManageError> {
    let network = parse_network(form.value("network"))
        .map_err(|message| ManageError::at("network", &message))?;
    let credentials = if save.can_use_secrets {
        Some(
            parse_credentials(form.value("credentials"), save.secrets.as_deref())
                .map_err(|message| ManageError::at("credentials", &message))?,
        )
    } else {
        // Un host citato da una credenziale non si toglie né cambia.
        if !save
            .cited
            .iter()
            .all(|cited| network.iter().any(|grant| same_host(cited, grant)))
        {
            return Err(ManageError::at("network", texts::VAULT_WRITE_REQUIRED));
        }
        None
    };
    let name = form.value("name").trim().to_string();
    let description = form.value("description").trim().to_string();
    let code = form.value("code").to_string();
    Ok(match &save.id {
        None => Op::ScriptCreate {
            input: ScriptInput {
                name,
                description,
                language: Default::default(),
                code,
                network,
                credentials: credentials.unwrap_or_default(),
                exec: Vec::new(),
            },
        },
        Some(id) => Op::ScriptUpdate {
            id: id.clone(),
            patch: ScriptPatchInput {
                name: Some(name),
                description: Some(description),
                code: Some(code),
                network: Some(network),
                credentials,
                exec: None,
            },
        },
    })
}

/// Avviso dopo l'invio riuscito.
pub fn done(save: &ScriptSave) -> String {
    match save.id {
        None => CREATED_DONE,
        Some(_) => SAVED_DONE,
    }
    .to_string()
}

/// La risposta di un salvataggio non salvato (errore di sintassi, righe
/// dei permessi) come errore del modulo, sul campo; `None` se è salvato.
pub fn rejected(reply: &Value) -> Option<ManageError> {
    let saved: ScriptSaved = decode(reply.clone()).ok()?;
    if saved.id.is_some() {
        return None;
    }
    if let Some(message) = saved.code_error {
        return Some(ManageError::at("code", &message));
    }
    let first = saved.rows.first()?;
    let field = match first.path.split('.').next() {
        Some("credentials") => "credentials",
        Some("network") => "network",
        _ => "payload",
    };
    let labels: Vec<String> = saved
        .rows
        .iter()
        .map(|row| texts::grant_issue_label(&row.path, &row.message))
        .collect();
    Some(ManageError::at(
        field,
        &format!("{}: {}", texts::ROWS_TITLE, labels.join(" · ")),
    ))
}

// ------------------------------------------------------------- scheda ----

/// Le righe dell'avviso dell'isolamento, in evidenza.
fn sandbox_lines(sandbox: &SandboxView) -> Vec<Line<'static>> {
    let notice = sandbox_notice(sandbox);
    let mut lines: Vec<Line<'static>> = notice
        .into_iter()
        .enumerate()
        .map(|(index, text)| {
            if index == 0 {
                Line::styled(text, error_style().add_modifier(Modifier::BOLD))
            } else {
                Line::styled(text, error_style())
            }
        })
        .collect();
    if !lines.is_empty() {
        lines.push(Line::raw(""));
    }
    lines
}

fn grants_line(row: &ScriptRow) -> String {
    format!(
        "{} · {}",
        texts::network_badge(row.network_count),
        texts::credentials_badge(row.credential_count)
    )
}

fn row_line(row: &ScriptRow) -> Line<'static> {
    Line::raw(format!(
        "{} {} {} {}",
        fit(&row.name, 24),
        fit(texts::LANGUAGE_JAVASCRIPT, 10),
        fit(&grants_line(row), 26),
        texts::used_by_badge(row.used_by_count)
    ))
}

/// Il codice con i numeri di riga, in sola lettura.
fn code_lines(code: &str) -> Vec<Line<'static>> {
    let lines: Vec<&str> = code.split('\n').collect();
    let width = lines.len().to_string().len().max(3);
    lines
        .into_iter()
        .enumerate()
        .map(|(index, text)| {
            let text: String = text
                .chars()
                .map(|c| if c == '\t' || c.is_control() { ' ' } else { c })
                .collect();
            Line::from(vec![
                ratatui::text::Span::styled(format!("  {:>width$} │ ", index + 1), muted_style()),
                ratatui::text::Span::raw(text),
            ])
        })
        .collect()
}

fn detail_lines(view: &ScriptEditorView) -> Vec<Line<'static>> {
    let mut lines = sandbox_lines(&view.sandbox);
    let Some(detail) = &view.detail else {
        lines.push(Line::styled(texts::NOT_FOUND, muted_style()));
        return lines;
    };
    let secrets = view.secrets.as_deref();
    let none = |text: &str| {
        if text.is_empty() {
            yggdrasil_ui::actuators::NONE.to_string()
        } else {
            text.to_string()
        }
    };
    lines.extend([
        item(texts::COL_NAME, detail.name.clone()),
        item(texts::FIELD_DESCRIPTION, none(&detail.description)),
        item(texts::COL_LANGUAGE, texts::LANGUAGE_JAVASCRIPT),
        item(REVISION, detail.revision.to_string()),
    ]);
    if !detail.problems.is_empty() {
        lines.push(Line::raw(""));
        lines.push(Line::styled(texts::PROBLEMS_TITLE, error_style()));
        lines.extend(detail.problems.iter().map(|problem| {
            Line::styled(
                format!("  • {}", texts::problem_label(problem)),
                error_style(),
            )
        }));
    }
    lines.push(Line::raw(""));
    lines.push(heading(texts::NETWORK_TITLE));
    if detail.network.is_empty() {
        lines.push(Line::styled(
            format!("  {}", texts::NO_HOSTS),
            muted_style(),
        ));
    }
    lines.extend(
        detail
            .network
            .iter()
            .map(|grant| Line::raw(format!("  {}", network_line(grant)))),
    );
    lines.push(heading(texts::CREDENTIALS_TITLE));
    if detail.credentials.is_empty() {
        lines.push(Line::styled(
            format!("  {}", texts::NO_CREDENTIALS),
            muted_style(),
        ));
    }
    lines.extend(
        detail
            .credentials
            .iter()
            .map(|grant| Line::raw(format!("  {}", credential_line(grant, secrets)))),
    );
    lines.push(heading(texts::PROGRAMS_TITLE));
    lines.push(Line::styled(
        format!("  {}", texts::PROGRAMS_IN_PANEL),
        muted_style(),
    ));
    lines.push(Line::styled(
        format!("  {}", texts::OTHER_GRANTS),
        muted_style(),
    ));
    lines.push(heading(texts::USAGE_TITLE));
    if detail.used_by.is_empty() {
        lines.push(Line::styled(
            format!("  {}", texts::NO_USERS),
            muted_style(),
        ));
    }
    lines.extend(detail.used_by.iter().map(|raw| {
        Line::raw(format!(
            "  • {}",
            yggdrasil_ui::dynamic_routes::in_use_label(raw)
        ))
    }));
    lines.push(Line::raw(""));
    lines.push(Line::from(vec![
        ratatui::text::Span::styled(
            texts::FIELD_CODE.to_string(),
            Style::new().add_modifier(Modifier::BOLD),
        ),
        ratatui::text::Span::styled(
            format!(" ({})", texts::code_bytes_label(detail.code.len())),
            muted_style(),
        ),
    ]));
    lines.extend(code_lines(&detail.code));
    lines
}

fn delete_confirm(key: &str) -> Confirm {
    Confirm::new(
        format!("{}?", yggdrasil_ui::actuators::DELETE),
        vec![texts::DELETE_DESCRIPTION.to_string()],
        "elimina",
        Then::Call {
            op: Box::new(Op::ScriptDelete {
                id: key.to_string(),
            }),
            done: DELETED_DONE.to_string(),
        },
    )
}

/// Il modulo dai dati dell'editor letti.
fn form_from(fetched: Option<Value>) -> Result<FormOverlay, ManageError> {
    let view: ScriptEditorView = fetched
        .map(decode)
        .transpose()?
        .ok_or_else(|| ManageError::general(texts::NOT_FOUND))?;
    Ok(editor_overlay(&view))
}

// -------------------------------------------------------------- sezione ----

impl Kind for Scripts {
    type List = ScriptsPage;
    type Row = ScriptRow;
    type Detail = ScriptEditorView;
    type Extra = ();

    const SECTION: Section = Section::Scripts;
    const NOUN: (&'static str, &'static str) = ("script", "script");
    const EMPTY_TITLE: &'static str = texts::EMPTY_TITLE;
    const EMPTY_WRITE: &'static str = texts::EMPTY_DESCRIPTION;
    const EMPTY_READ: &'static str = texts::EMPTY_DESCRIPTION;

    fn level(permissions: &Permissions) -> AccessLevel {
        permissions.scripts
    }

    fn list_op() -> Op {
        Op::ScriptsList {
            after: String::new(),
        }
    }

    fn list_op_for(after: &str, _filters: &[String]) -> Op {
        Op::ScriptsList {
            after: after.to_string(),
        }
    }

    fn next_after(list: &ScriptsPage) -> Option<String> {
        list.next_after.clone()
    }

    fn can_create(list: &ScriptsPage) -> bool {
        list.can_write
    }

    fn detail_op(key: &str) -> Op {
        Op::ScriptGet {
            id: key.to_string(),
        }
    }

    fn rows(list: &ScriptsPage) -> &[ScriptRow] {
        &list.items
    }

    fn visible(list: &ScriptsPage, query: &str) -> Vec<ScriptRow> {
        list.items
            .iter()
            .filter(|row| matches_search(query, &[&row.name, &row.description]))
            .cloned()
            .collect()
    }

    fn key(row: &ScriptRow) -> &str {
        &row.id
    }

    /// L'avviso dell'isolamento non disponibile, sempre sopra l'elenco.
    fn summary(list: &ScriptsPage) -> Vec<Line<'static>> {
        let mut lines = sandbox_lines(&list.sandbox);
        if list.next_after.is_some() {
            lines.push(Line::styled(PARTIAL_LIST, muted_style()));
        }
        lines
    }

    fn header(_list: &ScriptsPage) -> String {
        format!(
            "{} {} {} {}",
            fit(texts::COL_NAME, 24),
            fit(texts::COL_LANGUAGE, 10),
            fit(texts::COL_GRANTS, 26),
            texts::COL_USED_BY
        )
    }

    fn row_line(row: &ScriptRow, _list: &ScriptsPage) -> Line<'static> {
        row_line(row)
    }

    fn detail_title(_key: &str) -> String {
        texts::TITLE.to_string()
    }

    fn detail_lines(detail: &ScriptEditorView, _ctx: &Ctx) -> Vec<Line<'static>> {
        detail_lines(detail)
    }

    /// Uno script usato da un passo lo rifiuta il server, con l'elenco di
    /// chi lo usa.
    fn delete_confirm(key: &str, _blockers: Option<Value>) -> Confirm {
        delete_confirm(key)
    }

    /// Credenziali del portafoglio, permessi e stato dell'isolamento.
    fn new_fetch() -> Option<Op> {
        Some(Self::detail_op(NEW))
    }

    fn new_form(fetched: Option<Value>) -> Result<FormOverlay, ManageError> {
        form_from(fetched)
    }

    /// Lo script si rilegge, con i dati dell'editor.
    fn edit_fetch(key: &str) -> Vec<Op> {
        vec![Self::detail_op(key)]
    }

    fn edit_form(_row: &ScriptRow, fetched: Vec<Value>) -> Result<FormOverlay, ManageError> {
        form_from(fetched.into_iter().next())
    }

    /// `v`: verifica la sintassi del codice salvato (compila senza
    /// eseguire).
    fn detail_key(key: KeyEvent, opened: &Opened<Self>) -> Option<DetailKey> {
        match key.code {
            KeyCode::Char('v') => {
                let code = opened.detail.detail.as_ref()?.code.clone();
                Some(DetailKey::Fetch {
                    code: KeyCode::Char('v'),
                    ops: vec![Op::ScriptCheck { code }],
                })
            }
            _ => None,
        }
    }

    fn detail_hints(_opened: &Opened<Self>) -> Vec<KeyHint> {
        vec![("v", CHECK_HINT)]
    }

    fn detail_fetched(code: KeyCode, _opened: &Opened<Self>, fetched: Vec<Value>) -> Effects {
        if code != KeyCode::Char('v') {
            return Effects::default();
        }
        match fetched.into_iter().next().map(decode::<ScriptCheck>) {
            Some(Ok(check)) if check.ok => Effects::notice(Notice::ok(texts::CHECK_OK)),
            Some(Ok(check)) => Effects::notice(Notice::error(format!(
                "{}: {}",
                texts::CHECK_FAILED_TITLE,
                check.message.unwrap_or_default()
            ))),
            Some(Err(error)) => Effects::notice(Notice::error(error.message)),
            None => Effects::default(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn network_lines_roundtrip() {
        let grants = vec![
            NetworkGrant {
                host: "crm.example.com".to_string(),
                scheme: Scheme::Https,
                port: None,
            },
            NetworkGrant {
                host: "10.0.0.5".to_string(),
                scheme: Scheme::Http,
                port: Some(8080),
            },
        ];
        let text = format_network(&grants);
        assert_eq!(text, "https crm.example.com\nhttp 10.0.0.5 8080");
        assert_eq!(parse_network(&format!("\n{text}\n\n")).unwrap(), grants);
        assert!(parse_network("ftp x").unwrap_err().starts_with("Riga 1"));
        assert!(parse_network("https x 99999").is_err());
        assert!(parse_network("https").is_err());
    }

    #[test]
    fn credential_lines_use_the_wallet_name() {
        let secrets = vec![SecretChoice {
            id: "v1".to_string(),
            name: "crm_token".to_string(),
            kind: "token".to_string(),
        }];
        let grants = vec![
            CredentialGrant {
                name: "crm".to_string(),
                secret_id: "v1".to_string(),
                mode: CredentialMode::Query {
                    param: "key".to_string(),
                },
                hosts: vec!["a.example".to_string(), "b.example".to_string()],
            },
            CredentialGrant {
                name: "erp".to_string(),
                secret_id: "ignoto".to_string(),
                mode: CredentialMode::Basic,
                hosts: vec!["a.example".to_string()],
            },
        ];
        let text = format_credentials(&grants, Some(&secrets));
        assert_eq!(
            text,
            "crm crm_token query:key a.example,b.example\nerp ignoto basic a.example"
        );
        assert_eq!(parse_credentials(&text, Some(&secrets)).unwrap(), grants);
        assert!(parse_credentials("crm x read a.example", None).is_err());
        assert!(parse_credentials("crm x header: a", None).is_err());
        assert!(parse_credentials("crm x", None).is_err());
    }

    #[test]
    fn rejected_reads_code_errors_and_rows() {
        let reply = serde_json::json!({"id": null, "rows": [], "code_error": "riga 1, colonna 2: errore di sintassi."});
        let error = rejected(&reply).unwrap();
        assert_eq!(error.field.as_deref(), Some("code"));
        assert_eq!(error.message, "riga 1, colonna 2: errore di sintassi.");
        let reply = serde_json::json!({"id": null, "rows": [{"path": "network.0.host", "message": "host vietato"}], "code_error": null});
        let error = rejected(&reply).unwrap();
        assert_eq!(error.field.as_deref(), Some("network"));
        assert!(error.message.contains("Rete, riga 1 (host): host vietato"));
        let reply = serde_json::json!({"id": "s1", "rows": [], "code_error": null});
        assert!(rejected(&reply).is_none());
    }
}
