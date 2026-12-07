//! Sezione Backup della piattaforma (Fase 2, pezzo 8, §8.4 della spec):
//! stato (ultimo esito, prossimo backup, avviso «chiave non salvata»),
//! impostazioni, elenco dei file, esegui ora, ripristina un tenant e
//! cancella.
//!
//! Niente download e niente chiave di recupero: la TUI è sulla macchina e
//! la chiave si legge con `yggdrasil backup chiave` o dal pannello. Testi,
//! etichette e validazioni sono quelli di `yggdrasil_ui::backup`.

use std::time::Duration;

use crossterm::event::{KeyCode, KeyEvent};
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use serde_json::Value;

use yggdrasil_ui::backup::{
    CONFIRM_RUN, DISABLED_NOTICE, DURATION_LABEL, ERROR_LABEL, KEEP_HINT, KEEP_LABEL, KEPT,
    KEY_HINT_CHOOSE, KEY_HINT_DELETE, KEY_HINT_REFRESH, KEY_HINT_RESTORE, KEY_HINT_RUN,
    KEY_HINT_SETTINGS, KEY_NOT_SAVED, KEY_NOT_SAVED_TUI_HINT, LAST_OUTCOME_LABEL, NEXT_LABEL, NO,
    NO_BACKUPS, NO_NEXT, NO_OUTCOME, OUTCOME_FAILED, OUTCOME_OK, READING, RESTORE_NO_TENANTS,
    RESTORE_SLUG_LABEL, RESTORE_TENANT_LABEL, RUN_NOW, SCHEDULED_LABEL, SCHEDULED_SHORT,
    SETTINGS_SAVED, SLUG_MISMATCH, TAB_SCHEDULE, TABLE_TITLE, TIME_LABEL, VERSION, VOICEMAIL_LABEL,
    VOICEMAIL_SHORT, YES, confirm_delete, confirm_restore, duration_label, kind_label, parse_keep,
    parse_time, restore_confirmed, restored, run_started, safety_backup, size_label, tenants_label,
    voicemail_label,
};
use yggdrasil_ui::pages::dashboard::format_restart;
use yggdrasil_ui::server::{
    BackupFileRow, BackupOutcomeView, BackupSettingsView, BackupStatusView, ManageError,
    RestoreDoneView,
};

use crate::protocol::Op;
use crate::ui::app::{
    Action, Ctx, Effects, FormOverlay, Notice, Overlay, Poll, Purpose, Submit, decode,
};
use crate::ui::confirm::{Confirm, Then};
use crate::ui::form::{Field, Form};
use crate::ui::layout::{KeyHint, error_style, muted_style, ok_style, wrapped};
use crate::ui::manage::form_overlay;

/// Chiamata della sezione: la lettura dello stato o «Esegui ora» (la cui
/// risposta è il nome del file, per l'avviso).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackupCall {
    Status,
    Run,
}

/// Lo stato si rilegge da solo: un backup avviato compare nell'elenco e
/// nell'ultimo esito quando finisce.
const STATUS_PERIOD: Duration = Duration::from_secs(10);

#[derive(Debug, Clone)]
pub struct BackupView {
    status: Option<BackupStatusView>,
    error: Option<String>,
    poll: Poll,
    selected: usize,
}

impl Default for BackupView {
    fn default() -> Self {
        Self::new()
    }
}

impl BackupView {
    pub fn new() -> Self {
        Self {
            status: None,
            error: None,
            poll: Poll::every(STATUS_PERIOD),
            selected: 0,
        }
    }

    pub fn tick(&mut self, ctx: &Ctx) -> Vec<Action> {
        if !self.poll.due(ctx.now) {
            return Vec::new();
        }
        vec![Action::Call {
            purpose: Purpose::Backup(BackupCall::Status),
            op: Op::PlatformBackupStatus,
        }]
    }

    pub fn refresh(&mut self) {
        self.poll.force();
    }

    fn files(&self) -> &[BackupFileRow] {
        self.status.as_ref().map_or(&[], |status| &status.file)
    }

    fn selected_file(&self) -> Option<&BackupFileRow> {
        self.files().get(self.selected)
    }

    pub fn on_reply(&mut self, call: BackupCall, result: Result<Value, ManageError>) -> Effects {
        match call {
            BackupCall::Status => {
                self.poll.done();
                match result.and_then(decode::<BackupStatusView>) {
                    Ok(status) => {
                        self.selected = self.selected.min(status.file.len().saturating_sub(1));
                        self.status = Some(status);
                        self.error = None;
                    }
                    Err(error) => self.error = Some(error.message),
                }
                Effects::default()
            }
            BackupCall::Run => match result.and_then(decode::<String>) {
                Ok(name) => {
                    self.poll.force();
                    Effects::notice(Notice::ok(run_started(&name)))
                }
                Err(error) => Effects::notice(Notice::error(error.message)),
            },
        }
    }

    pub fn handle_key(&mut self, key: KeyEvent) -> Effects {
        match key.code {
            KeyCode::Up => self.selected = self.selected.saturating_sub(1),
            KeyCode::Down => {
                if self.selected + 1 < self.files().len() {
                    self.selected += 1;
                }
            }
            KeyCode::Char('u') => self.poll.force(),
            KeyCode::Char('e') => return Effects::overlay(Overlay::Confirm(run_confirm())),
            KeyCode::Char('i') => {
                if let Some(status) = &self.status {
                    return Effects::overlay(Overlay::Form(settings_form(&status.impostazioni)));
                }
            }
            KeyCode::Char('x') => {
                if let Some(file) = self.selected_file() {
                    return Effects::overlay(Overlay::Confirm(delete_confirm(file)));
                }
            }
            KeyCode::Char('r') => {
                if let Some(file) = self.selected_file() {
                    return match restore_form(file) {
                        Some(form) => Effects::overlay(Overlay::Form(form)),
                        None => Effects::notice(Notice::error(RESTORE_NO_TENANTS)),
                    };
                }
            }
            _ => {}
        }
        Effects::default()
    }

    pub fn keys(&self) -> Vec<KeyHint> {
        let mut keys = vec![("↑↓", KEY_HINT_CHOOSE), ("e", KEY_HINT_RUN)];
        if self.status.is_some() {
            keys.push(("i", KEY_HINT_SETTINGS));
        }
        if self.selected_file().is_some() {
            keys.push(("r", KEY_HINT_RESTORE));
            keys.push(("x", KEY_HINT_DELETE));
        }
        keys.push(("u", KEY_HINT_REFRESH));
        keys
    }

    pub fn render(&self, frame: &mut Frame, area: Rect) {
        let mut lines: Vec<Line> = Vec::new();
        if let Some(error) = &self.error {
            lines.push(Line::styled(error.clone(), error_style()));
        }
        let mut selected_line = 0usize;
        match &self.status {
            Some(status) => status_lines(status, self.selected, &mut lines, &mut selected_line),
            None if self.error.is_none() => {
                lines.push(Line::styled(READING, muted_style()));
            }
            None => {}
        }
        // Scorre perché la riga scelta (e la sua seconda riga) resti visibile.
        let height = usize::from(area.height).max(1);
        let skip = (selected_line + 2).saturating_sub(height);
        let lines: Vec<Line> = lines.into_iter().skip(skip).collect();
        frame.render_widget(wrapped(lines), area);
    }
}

fn bold() -> Style {
    Style::new().add_modifier(Modifier::BOLD)
}

fn warning_style() -> Style {
    Style::new().fg(Color::Yellow).add_modifier(Modifier::BOLD)
}

fn row_style(selected: bool) -> Style {
    if selected {
        Style::new().add_modifier(Modifier::REVERSED)
    } else {
        Style::new()
    }
}

fn pointer(selected: bool) -> &'static str {
    if selected { "›" } else { " " }
}

fn outcome_line(outcome: Option<&BackupOutcomeView>) -> Vec<Line<'static>> {
    let label = Span::styled(format!("{LAST_OUTCOME_LABEL}: "), bold());
    let Some(outcome) = outcome else {
        return vec![Line::from(vec![
            label,
            Span::styled(NO_OUTCOME, muted_style()),
        ])];
    };
    let (text, style) = if outcome.riuscito {
        (OUTCOME_OK, ok_style())
    } else {
        (OUTCOME_FAILED, error_style())
    };
    let mut details = format!(
        " · {} · {DURATION_LABEL} {}",
        format_restart(outcome.at_unix),
        duration_label(outcome.durata_ms)
    );
    if let Some(size) = outcome.dimensione {
        details.push_str(&format!(" · {}", size_label(size)));
    }
    let mut lines = vec![Line::from(vec![
        label,
        Span::styled(text, style),
        Span::raw(details),
    ])];
    if let Some(error) = outcome.errore.as_deref().filter(|e| !e.is_empty()) {
        lines.push(Line::styled(
            format!("  {ERROR_LABEL}: {error}"),
            error_style(),
        ));
    }
    lines
}

fn status_lines(
    status: &BackupStatusView,
    selected: usize,
    lines: &mut Vec<Line<'static>>,
    selected_line: &mut usize,
) {
    lines.extend(outcome_line(status.ultimo_esito.as_ref()));
    let next = status
        .prossimo_unix
        .map_or_else(|| NO_NEXT.to_string(), format_restart);
    lines.push(Line::from(vec![
        Span::styled(format!("{NEXT_LABEL}: "), bold()),
        Span::raw(next),
    ]));
    if status.disabled {
        lines.push(Line::styled(DISABLED_NOTICE, muted_style()));
    } else if !status.chiave_salvata {
        lines.push(Line::styled(KEY_NOT_SAVED, warning_style()));
        lines.push(Line::styled(KEY_NOT_SAVED_TUI_HINT, muted_style()));
    }
    let settings = &status.impostazioni;
    lines.push(Line::styled(TAB_SCHEDULE, bold()));
    let scheduled = if settings.pianificato {
        format!("{YES}, alle {}", settings.ora)
    } else {
        NO.to_string()
    };
    lines.push(Line::raw(format!(
        "  {SCHEDULED_SHORT}: {scheduled} · {KEPT} {} · {VOICEMAIL_SHORT} {}",
        settings.conserva,
        voicemail_label(Some(settings.includi_segreterie))
    )));
    lines.push(Line::raw(""));
    lines.push(Line::styled(
        format!("{TABLE_TITLE} ({})", status.file.len()),
        bold(),
    ));
    if status.file.is_empty() {
        lines.push(Line::styled(format!("  {NO_BACKUPS}"), muted_style()));
    }
    for (index, file) in status.file.iter().enumerate() {
        let is_selected = index == selected;
        if is_selected {
            *selected_line = lines.len();
        }
        let date = file
            .creato_unix
            .map_or_else(|| "—".to_string(), format_restart);
        lines.push(Line::styled(
            format!(
                "{} {date}  {}  {}",
                pointer(is_selected),
                kind_label(file.tipo.as_deref()),
                size_label(file.dimensione)
            ),
            row_style(is_selected),
        ));
        let version = file
            .versione
            .as_deref()
            .map_or(String::new(), |version| format!(" · {VERSION} {version}"));
        lines.push(Line::styled(
            format!(
                "    {} · {VOICEMAIL_SHORT} {}{version} · {}",
                tenants_label(&file.tenants),
                voicemail_label(file.segreterie),
                file.nome
            ),
            muted_style(),
        ));
    }
}

// --- Conferme e moduli ------------------------------------------------------

fn run_confirm() -> Confirm {
    Confirm::new(
        RUN_NOW,
        vec![CONFIRM_RUN.to_string()],
        "esegui",
        Then::Reply {
            purpose: Purpose::Backup(BackupCall::Run),
            op: Box::new(Op::PlatformBackupRun),
        },
    )
}

fn delete_confirm(file: &BackupFileRow) -> Confirm {
    Confirm::new(
        yggdrasil_ui::backup::DELETE,
        vec![confirm_delete(&file.nome)],
        "cancella",
        Then::Call {
            op: Box::new(Op::PlatformBackupDelete {
                name: file.nome.clone(),
            }),
            done: yggdrasil_ui::backup::DELETED.to_string(),
        },
    )
}

fn yes_no() -> Vec<(String, String)> {
    vec![("true".into(), YES.into()), ("false".into(), NO.into())]
}

fn settings_form(settings: &BackupSettingsView) -> FormOverlay {
    let form = Form::new(
        TAB_SCHEDULE,
        vec![
            Field::select("pianificato", SCHEDULED_LABEL, yes_no())
                .with_value(settings.pianificato.to_string()),
            Field::text("ora", TIME_LABEL).with_value(settings.ora.clone()),
            Field::text("conserva", KEEP_LABEL)
                .with_value(settings.conserva.to_string())
                .hint(KEEP_HINT),
            Field::select("includi_segreterie", VOICEMAIL_LABEL, yes_no())
                .with_value(settings.includi_segreterie.to_string()),
        ],
    );
    form_overlay(Vec::new(), form, Submit::BackupSettings)
}

/// Impostazioni dal modulo, validate con i testi condivisi.
pub fn settings_op(form: &Form) -> Result<Op, ManageError> {
    let ora = parse_time(form.value("ora")).map_err(|message| ManageError::at("ora", message))?;
    let conserva = parse_keep(form.value("conserva"))
        .map_err(|message| ManageError::at("conserva", message))?;
    Ok(Op::PlatformBackupSettingsSet {
        input: BackupSettingsView {
            pianificato: form.value("pianificato") == "true",
            ora,
            conserva,
            includi_segreterie: form.value("includi_segreterie") == "true",
        },
    })
}

pub fn settings_done() -> String {
    SETTINGS_SAVED.to_string()
}

/// Modulo del ripristino: tenant del backup e slug da scrivere. `None` se
/// il backup non ha tenant (o non si legge).
fn restore_form(file: &BackupFileRow) -> Option<FormOverlay> {
    if !file.leggibile || file.tenants.is_empty() {
        return None;
    }
    let tenants = file
        .tenants
        .iter()
        .map(|slug| (slug.clone(), slug.clone()))
        .collect();
    let form = Form::new(
        yggdrasil_ui::backup::RESTORE_TENANT,
        vec![
            Field::select("tenant", RESTORE_TENANT_LABEL, tenants),
            Field::text("slug", RESTORE_SLUG_LABEL),
        ],
    );
    Some(form_overlay(
        vec![file.nome.clone()],
        form,
        Submit::BackupRestore(file.nome.clone()),
    ))
}

/// Il ripristino parte solo con lo slug scritto uguale a quello scelto.
pub fn restore_op(name: &str, form: &Form) -> Result<Op, ManageError> {
    let tenant = form.value("tenant");
    if !restore_confirmed(tenant, form.value("slug")) {
        return Err(ManageError::at("slug", SLUG_MISMATCH));
    }
    Ok(Op::PlatformBackupRestore {
        name: name.to_string(),
        tenant: tenant.to_string(),
    })
}

/// Sotto i campi: che cosa succede al tenant scelto.
pub fn restore_preview(form: &Form) -> Vec<String> {
    vec![confirm_restore(form.value("tenant"))]
}

/// Avviso del ripristino riuscito, con il backup di sicurezza.
pub fn restore_done(form: &Form, reply: &Value) -> String {
    match serde_json::from_value::<RestoreDoneView>(reply.clone()) {
        Ok(done) => format!(
            "{} · {}",
            restored(&done.tenant),
            safety_backup(&done.backup_di_sicurezza)
        ),
        Err(_) => restored(form.value("tenant")),
    }
}

/// Avvisi del ripristino riuscito (per esempio il SIP cifrato spento sulla
/// piattaforma mentre il tenant lo usa): il ripristino è fatto, ma c'è
/// qualcosa da sistemare. Si mostrano in una finestra, perché l'avviso
/// d'esito sta su una riga.
pub fn restore_warnings(reply: &Value) -> Vec<String> {
    serde_json::from_value::<RestoreDoneView>(reply.clone())
        .map(|done| done.avvisi)
        .unwrap_or_default()
}
