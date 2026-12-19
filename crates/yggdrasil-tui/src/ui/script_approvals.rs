//! Approvazioni degli script nella TUI (Fase 5, pezzo 4b, spec degli script
//! §16.3, piano P10 e P19), solo per la sessione della piattaforma: la
//! schermata «Approvazioni degli script», accanto a «Trunk IP» e come la
//! pagina `/platform/admin/script-approvals` del pannello.
//!
//! Elenco per scheda (`f`: in attesa, approvate, rifiutate con le revocate),
//! dettaglio con la richiesta, i controlli sul file, l'impronta approvata
//! accanto a quella attuale e il codice completo dello script (solo se è
//! ancora quello della richiesta). Tre decisioni: `a` approva (spenta se un
//! controllo è rosso o il codice non è più corrente: il server la rifiuta
//! comunque), `r` rifiuta (la nota è obbligatoria), `v` revoca. Ognuna apre
//! il modulo della nota e poi una conferma che ripete percorso e argomenti.
//! Nessuna operazione esegue un programma e il codice non va mai nel log.

use crossterm::event::{KeyCode, KeyEvent};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};

use yggdrasil_ui::pages::manage::matches_search;
use yggdrasil_ui::platform_scripts as texts;
use yggdrasil_ui::server::{
    AccessLevel, ApprovalRow, ApprovalsPage, ExecApprovalDetail, ManageError, Permissions,
};
use yggdrasil_wire::scripts::ApprovalStatus;

use crate::protocol::Op;
use crate::ui::app::{Ctx, Effects, FormOverlay, Notice, Overlay, Submit};
use crate::ui::confirm::{Confirm, Then};
use crate::ui::form::{Field, Form};
use crate::ui::layout::{KeyHint, error_style, muted_style, ok_style};
use crate::ui::manage::{DetailKey, Filter, Kind, Opened, clip, fit, heading, item};
use crate::ui::phones::when_at;
use crate::ui::shell::Section;

/// Approvazioni degli script della piattaforma.
#[derive(Debug, Clone)]
pub struct ScriptApprovals;

const FILTER_LABEL: &str = "Scheda";
const FILTER_HINT: &str = "scheda";
const NO_CHECKS: &str = "Nessun controllo letto: il programma non si trova o non è leggibile.";
const NOTE_ROWS_HINT: &str = "Al massimo 500 caratteri.";

/// Le tre decisioni.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    Approve,
    Refuse,
    Revoke,
}

/// Che cosa invia il modulo della nota e quello che serve a rileggerlo nella
/// conferma.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecisionSave {
    pub id: String,
    pub decision: Decision,
    pub tenant: String,
    pub script: String,
    pub name: String,
    /// Percorso e argomenti, per la conferma.
    pub request: String,
    /// Percorsi in lettura, per la conferma.
    pub read_paths: Vec<String>,
}

impl DecisionSave {
    fn new(decision: Decision, detail: &ExecApprovalDetail) -> Self {
        let approval = &detail.approval;
        Self {
            id: approval.id.clone(),
            decision,
            tenant: approval.tenant.clone(),
            script: approval.script_name.clone(),
            name: approval.exec_name.clone(),
            request: texts::request_line(&approval.request),
            read_paths: approval.request.read_paths.clone(),
        }
    }

    fn question(&self) -> String {
        match self.decision {
            Decision::Approve => texts::approve_question(&self.tenant, &self.script, &self.name),
            Decision::Refuse => texts::refuse_question(&self.tenant, &self.script, &self.name),
            Decision::Revoke => texts::revoke_question(&self.tenant, &self.script, &self.name),
        }
    }
}

fn outcome(decision: Decision) -> String {
    let key = match decision {
        Decision::Approve => "approvata",
        Decision::Refuse => "rifiutata",
        Decision::Revoke => "revocata",
    };
    texts::decision_notice(Some(key.to_string())).map_or_else(String::new, str::to_string)
}

/// Operazione dai valori del modulo: la nota obbligatoria per rifiutare, in
/// ogni caso al più 500 caratteri. Gli altri controlli sono del servizio.
pub fn op(save: &DecisionSave, form: &Form) -> Result<Op, ManageError> {
    let note = form.value("note").trim().to_string();
    if note.chars().count() > texts::MAX_NOTE_CHARS {
        return Err(ManageError::at("note", texts::NOTE_TOO_LONG));
    }
    let id = save.id.clone();
    Ok(match save.decision {
        Decision::Approve => Op::PlatformScriptApprove { id, note },
        Decision::Refuse => {
            if !texts::refuse_note_ok(&note) {
                return Err(ManageError::at("note", texts::NOTE_REQUIRED));
            }
            Op::PlatformScriptRefuse { id, note }
        }
        Decision::Revoke => Op::PlatformScriptRevoke { id, note },
    })
}

/// Avviso dopo l'esito riuscito.
pub fn done(save: &DecisionSave) -> String {
    outcome(save.decision)
}

/// La conferma dopo il modulo: ripete percorso e argomenti (e i percorsi in
/// lettura) di quello che si sta decidendo.
pub fn confirm(save: &DecisionSave, op: &Op) -> Confirm {
    let (text, yes) = match save.decision {
        Decision::Approve => (texts::APPROVE_TEXT, "approva"),
        Decision::Refuse => (texts::REFUSE_TEXT, "rifiuta"),
        Decision::Revoke => (texts::REVOKE_TEXT, "revoca"),
    };
    let note = match op {
        Op::PlatformScriptApprove { note, .. }
        | Op::PlatformScriptRefuse { note, .. }
        | Op::PlatformScriptRevoke { note, .. } => note.as_str(),
        _ => "",
    };
    let mut lines = vec![
        format!("{}: {}", texts::FIELD_PATH, save.request),
        format!(
            "{}: {}",
            texts::FIELD_READ_PATHS,
            if save.read_paths.is_empty() {
                texts::NO_READ_PATHS.to_string()
            } else {
                save.read_paths.join(", ")
            }
        ),
        text.to_string(),
    ];
    if !note.is_empty() {
        lines.push(format!("{}: {note}", texts::NOTE_LABEL));
    }
    Confirm::new(
        save.question(),
        lines,
        yes,
        Then::Call {
            op: Box::new(op.clone()),
            done: done(save),
        },
    )
}

/// Il modulo della nota, con la richiesta sopra.
fn note_overlay(save: DecisionSave) -> Overlay {
    let (title, hint) = match save.decision {
        Decision::Approve => (texts::APPROVE, texts::NOTE_HINT),
        Decision::Refuse => (texts::REFUSE, texts::NOTE_HINT),
        Decision::Revoke => (texts::REVOKE, texts::NOTE_HINT),
    };
    let intro = vec![
        save.question(),
        format!("{}: {}", texts::FIELD_PATH, save.request),
        format!("{hint} {NOTE_ROWS_HINT}"),
    ];
    Overlay::Form(FormOverlay {
        intro,
        form: Form::new(
            title,
            vec![Field::text("note", texts::NOTE_LABEL).max_chars(texts::MAX_NOTE_CHARS)],
        ),
        submit: Submit::ScriptDecision(save),
        busy: false,
        editor: None,
    })
}

// ------------------------------------------------------------- righe ----

fn row_line(row: &ApprovalRow) -> Line<'static> {
    Line::raw(format!(
        "{} {} {} {} {}",
        fit(&row.tenant, 12),
        fit(&row.script_name, 16),
        fit(&row.exec_name, 12),
        fit(&row.path, 24),
        texts::status_label(row.status)
    ))
}

/// «Sì» o «no», come i controlli sul file del dettaglio.
fn check_line(
    name: yggdrasil_wire::scripts::FileCheckName,
    ok: bool,
    why: Option<&str>,
) -> Line<'static> {
    let (mark, style) = if ok {
        ("✓", ok_style())
    } else {
        ("✗", error_style())
    };
    let mut spans = vec![
        Span::styled(format!("  {mark} "), style),
        Span::raw(texts::check_label(name).to_string()),
    ];
    if let Some(why) = why.filter(|why| !why.is_empty()) {
        spans.push(Span::styled(format!(" — {why}"), muted_style()));
    }
    Line::from(spans)
}

/// Il codice con i numeri di riga, in sola lettura (scorre con ↑↓).
fn code_lines(code: &str) -> Vec<Line<'static>> {
    crate::ui::scripts::code_lines(code)
}

fn detail_lines(detail: &ExecApprovalDetail) -> Vec<Line<'static>> {
    let approval = &detail.approval;
    let request = &approval.request;
    let mut lines = vec![
        heading(texts::SECTION_REQUEST),
        item(texts::FIELD_TENANT, approval.tenant.clone()),
        item(texts::FIELD_SCRIPT, approval.script_name.clone()),
        item(texts::FIELD_NAME, approval.exec_name.clone()),
        item(texts::FIELD_PATH, request.path.clone()),
        item(texts::FIELD_ARGS, texts::args_label(&request.args)),
        item(
            texts::FIELD_READ_PATHS,
            if request.read_paths.is_empty() {
                texts::NO_READ_PATHS.to_string()
            } else {
                request.read_paths.join(", ")
            },
        ),
        item(texts::FIELD_REASON, request.reason.clone()),
        item(texts::FIELD_STATUS, texts::status_label(approval.status)),
        item(
            texts::FIELD_REQUESTED_BY,
            format!(
                "{} ({})",
                approval.requested_by,
                when_at(Some(approval.requested_at))
            ),
        ),
    ];
    if let Some(by) = &approval.decided_by {
        lines.push(item(
            texts::FIELD_DECIDED_BY,
            format!("{by} ({})", when_at(approval.decided_at)),
        ));
    }
    if let Some(note) = approval.note.as_deref().filter(|note| !note.is_empty()) {
        lines.push(item(texts::NOTE_LABEL, note.to_string()));
    }
    lines.push(Line::raw(""));
    lines.push(heading(texts::SECTION_CHECKS));
    if detail.checks.is_empty() {
        lines.push(Line::styled(format!("  {NO_CHECKS}"), muted_style()));
    }
    lines.extend(
        detail
            .checks
            .iter()
            .map(|check| check_line(check.name, check.ok, check.detail.as_deref())),
    );
    lines.push(Line::raw(""));
    lines.push(heading(texts::SECTION_HASHES));
    let (approved, now) = texts::hash_pair(detail);
    lines.push(item(
        texts::HASH_AT_APPROVAL,
        approved.unwrap_or_else(|| texts::HASH_NONE.to_string()),
    ));
    lines.push(item(
        texts::HASH_NOW,
        now.unwrap_or_else(|| texts::HASH_UNKNOWN.to_string()),
    ));
    lines.push(Line::styled(texts::HASH_NOTE, muted_style()));
    lines.push(Line::raw(""));
    lines.push(heading(texts::SECTION_CODE));
    if let Some(language) = texts::language_label(detail) {
        lines.push(item(yggdrasil_ui::scripts::COL_LANGUAGE, language));
    }
    match &detail.code {
        Some(code) if detail.code_current => lines.extend(code_lines(code)),
        _ => {
            lines.push(Line::styled(
                texts::CODE_STALE_TITLE,
                error_style().add_modifier(Modifier::BOLD),
            ));
            lines.push(Line::styled(texts::CODE_STALE, error_style()));
        }
    }
    lines
}

fn decision_key(code: KeyCode, detail: &ExecApprovalDetail) -> Option<DetailKey> {
    let status = detail.approval.status;
    let effects = match code {
        KeyCode::Char('a') if status == ApprovalStatus::Pending => {
            if !texts::approve_enabled(detail) {
                Effects::notice(Notice::error(texts::APPROVE_DISABLED))
            } else {
                Effects::overlay(note_overlay(DecisionSave::new(Decision::Approve, detail)))
            }
        }
        KeyCode::Char('r') if status == ApprovalStatus::Pending => {
            Effects::overlay(note_overlay(DecisionSave::new(Decision::Refuse, detail)))
        }
        KeyCode::Char('v') if status == ApprovalStatus::Approved => {
            Effects::overlay(note_overlay(DecisionSave::new(Decision::Revoke, detail)))
        }
        _ => return None,
    };
    Some(DetailKey::Effects(Box::new(effects)))
}

// -------------------------------------------------------------- sezione ----

impl Kind for ScriptApprovals {
    type List = ApprovalsPage;
    type Row = ApprovalRow;
    type Detail = ExecApprovalDetail;
    type Extra = ();

    const SECTION: Section = Section::ScriptApprovals;
    const NOUN: (&'static str, &'static str) = ("richiesta", "richieste");
    const EMPTY_TITLE: &'static str = texts::EMPTY_TITLE;
    const EMPTY_WRITE: &'static str = texts::EMPTY_PENDING;
    const EMPTY_READ: &'static str = texts::EMPTY_PENDING;
    /// Le richieste le crea il tenant: qui si decide soltanto.
    const EDITABLE: bool = false;

    /// Una sola sessione vede la schermata, quella della piattaforma: la
    /// decide il canale, che rifiuta le operazioni a una sessione di tenant.
    fn level(_permissions: &Permissions) -> AccessLevel {
        AccessLevel::Scrittura
    }

    fn access(_ctx: &Ctx) -> AccessLevel {
        AccessLevel::Scrittura
    }

    fn list_op() -> Op {
        Self::list_op_for("", &[])
    }

    fn filters(_list: &ApprovalsPage) -> Vec<Filter> {
        vec![Filter {
            key: "f",
            label: FILTER_LABEL,
            hint: FILTER_HINT,
            options: texts::TABS
                .iter()
                .map(|(value, label)| (value.to_string(), label.to_string()))
                .collect(),
        }]
    }

    fn list_op_for(after: &str, filters: &[String]) -> Op {
        let tab = texts::tab_value(filters.first().map(String::as_str));
        Op::PlatformScriptApprovals {
            tab: tab.to_string(),
            after: after.to_string(),
        }
    }

    fn next_after(list: &ApprovalsPage) -> Option<String> {
        list.next_after.clone()
    }

    fn detail_op(key: &str) -> Op {
        Op::PlatformScriptApproval {
            id: key.to_string(),
        }
    }

    fn rows(list: &ApprovalsPage) -> &[ApprovalRow] {
        &list.items
    }

    fn visible(list: &ApprovalsPage, query: &str) -> Vec<ApprovalRow> {
        list.items
            .iter()
            .filter(|row| {
                matches_search(
                    query,
                    &[
                        &row.tenant,
                        &row.script_name,
                        &row.exec_name,
                        &row.path,
                        &row.reason,
                    ],
                )
            })
            .cloned()
            .collect()
    }

    fn key(row: &ApprovalRow) -> &str {
        &row.id
    }

    fn summary(list: &ApprovalsPage) -> Vec<Line<'static>> {
        vec![Line::styled(
            texts::pending_badge(list.pending),
            Style::new().add_modifier(Modifier::BOLD),
        )]
    }

    fn header(_list: &ApprovalsPage) -> String {
        format!(
            "{} {} {} {} {}",
            fit(texts::COL_TENANT, 12),
            fit(texts::COL_SCRIPT, 16),
            fit(texts::COL_NAME, 12),
            fit(texts::COL_PATH, 24),
            texts::COL_STATUS
        )
    }

    fn row_line(row: &ApprovalRow, _list: &ApprovalsPage) -> Line<'static> {
        row_line(row)
    }

    fn detail_title(key: &str) -> String {
        format!("{} {}", texts::DETAIL_TITLE, clip(key, 8))
    }

    fn detail_lines(detail: &ExecApprovalDetail, _ctx: &Ctx) -> Vec<Line<'static>> {
        detail_lines(detail)
    }

    /// Nessuna eliminazione: `d` non fa nulla (la sezione non è modificabile).
    fn delete_confirm(_key: &str, _blockers: Option<serde_json::Value>) -> Confirm {
        Confirm::notice(texts::TITLE, Vec::new())
    }

    fn new_form(_fetched: Option<serde_json::Value>) -> Result<FormOverlay, ManageError> {
        Err(ManageError::general(texts::NOT_FOUND))
    }

    fn edit_form(
        _row: &ApprovalRow,
        _fetched: Vec<serde_json::Value>,
    ) -> Result<FormOverlay, ManageError> {
        Err(ManageError::general(texts::NOT_FOUND))
    }

    fn detail_key(key: KeyEvent, opened: &Opened<Self>) -> Option<DetailKey> {
        decision_key(key.code, opened.detail)
    }

    fn detail_hints(opened: &Opened<Self>) -> Vec<KeyHint> {
        let detail = opened.detail;
        match detail.approval.status {
            ApprovalStatus::Pending => {
                let mut keys = Vec::new();
                if texts::approve_enabled(detail) {
                    keys.push(("a", "approva"));
                }
                keys.push(("r", "rifiuta"));
                keys
            }
            ApprovalStatus::Approved => vec![("v", "revoca")],
            _ => Vec::new(),
        }
    }
}
