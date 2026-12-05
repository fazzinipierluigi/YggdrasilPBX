//! Sezione di piattaforma «Firmware» (Fase 3, pezzo 3): libreria con
//! l'occupazione, chi usa ogni versione, predefiniti per modello e
//! cancellazione con conferma, con il servizio della REST
//! (`services::firmware`).
//!
//! Il caricamento non c'è (spec §14): il file sta sulla macchina
//! dell'amministratore, si carica dal pannello o con la REST. Dalla TUI non
//! c'è IP: l'audit di piattaforma parte senza. Testi ed etichette sono
//! quelli di `yggdrasil_ui::phones`.

use std::collections::BTreeMap;

use crossterm::event::{KeyCode, KeyEvent};
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::Line;
use serde::Deserialize;
use serde_json::Value;

use yggdrasil_ui::phones::{
    DEFAULT_SAVED, DEFAULTS_DESCRIPTION, DEFAULTS_TITLE, FILE_LABEL, FILE_MISSING_BADGE,
    FIRMWARE_DELETED, FIRMWARE_PAGE_TITLE, LIBRARY_EMPTY, LIBRARY_TITLE, NO_VERSION, NOT_USED,
    NOTE_LABEL, PLATFORM_DEFAULT_LABEL, READING, TUI_UPLOAD_ELSEWHERE, UPLOADED_LABEL, USAGE_LABEL,
    USED_BY_LABEL, VENDORS, VERSION_LABEL, delete_firmware_question, firmware_reference_text,
    firmware_size_label, label_of, library_usage_label,
};
use yggdrasil_ui::server::ManageError;

use crate::protocol::Op;
use crate::ui::app::{Action, Effects, FormOverlay, Overlay, Purpose, Submit, decode};
use crate::ui::confirm::{Confirm, Then};
use crate::ui::form::{Field, Form};
use crate::ui::layout::{KeyHint, error_style, muted_style, wrapped};
use crate::ui::manage::form_overlay;
use crate::ui::phones::{model_name, when};
use crate::ui::poll::Poll;

/// Chi usa una voce: un predefinito di piattaforma o la scelta di un
/// tenant (`model` è `"<vendor>/<modello>"`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ReferenceItem {
    #[serde(default)]
    pub slug: Option<String>,
    pub model: String,
}

impl ReferenceItem {
    fn text(&self) -> String {
        firmware_reference_text(self.slug.as_deref(), &self.model)
    }
}

/// Una voce della libreria (la forma della REST).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct EntryItem {
    pub short_id: String,
    pub vendor: String,
    pub models: Vec<String>,
    pub version: String,
    pub file_name: String,
    pub size: u64,
    #[serde(default)]
    pub uploaded_at: Option<String>,
    #[serde(default)]
    pub note: Option<String>,
    #[serde(default)]
    pub file_present: bool,
    #[serde(default)]
    pub used_by: Vec<ReferenceItem>,
}

/// Risposta di `FirmwareLibrary`: la libreria della REST e i predefiniti.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct LibraryItem {
    pub entries: Vec<EntryItem>,
    pub total_size: u64,
    pub quota: u64,
    #[serde(default)]
    pub defaults: BTreeMap<String, String>,
}

/// Riga dei predefiniti: un modello con firmware nella libreria o con un
/// predefinito.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DefaultLine {
    pub vendor: String,
    pub model: String,
    pub version: Option<String>,
    /// Versioni della libreria per il modello.
    pub available: Vec<String>,
}

impl LibraryItem {
    /// I modelli delle voci nell'ordine della libreria, poi quelli con un
    /// predefinito senza voce.
    pub fn default_lines(&self) -> Vec<DefaultLine> {
        let mut rows: Vec<DefaultLine> = Vec::new();
        let mut add = |vendor: &str, model: &str| {
            if !rows.iter().any(|r| r.vendor == vendor && r.model == model) {
                let key = format!("{vendor}/{model}");
                rows.push(DefaultLine {
                    vendor: vendor.to_string(),
                    model: model.to_string(),
                    version: self.defaults.get(&key).cloned(),
                    available: self
                        .entries
                        .iter()
                        .filter(|e| e.vendor == vendor && e.models.iter().any(|m| m == model))
                        .map(|e| e.version.clone())
                        .collect(),
                });
            }
        };
        for entry in &self.entries {
            for model in &entry.models {
                add(&entry.vendor, model);
            }
        }
        for key in self.defaults.keys() {
            if let Some((vendor, model)) = key.split_once('/') {
                add(vendor, model);
            }
        }
        rows
    }
}

#[derive(Debug, Clone)]
pub struct FirmwareView {
    item: Option<LibraryItem>,
    error: Option<String>,
    /// Voci, poi righe dei predefiniti.
    selected: usize,
    poll: Poll,
}

impl Default for FirmwareView {
    fn default() -> Self {
        Self::new()
    }
}

/// Modello di cui si sceglie il predefinito.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DefaultSave {
    pub vendor: String,
    pub model: String,
}

impl FirmwareView {
    pub fn new() -> Self {
        Self {
            item: None,
            error: None,
            selected: 0,
            poll: Poll::once(),
        }
    }

    pub fn tick(&mut self) -> Vec<Action> {
        if !self.poll.due(std::time::Instant::now()) {
            return Vec::new();
        }
        vec![Action::Call {
            purpose: Purpose::Firmware,
            op: Op::FirmwareLibrary,
        }]
    }

    pub fn refresh(&mut self) {
        self.poll.force();
    }

    fn len(&self) -> usize {
        self.item
            .as_ref()
            .map_or(0, |item| item.entries.len() + item.default_lines().len())
    }

    pub fn on_reply(&mut self, result: Result<Value, ManageError>) {
        self.poll.done();
        match result.and_then(decode::<LibraryItem>) {
            Ok(item) => {
                self.item = Some(item);
                self.error = None;
                self.selected = self.selected.min(self.len().saturating_sub(1));
            }
            Err(error) => self.error = Some(error.message),
        }
    }

    fn selected_entry(&self) -> Option<&EntryItem> {
        self.item.as_ref()?.entries.get(self.selected)
    }

    fn selected_default(&self) -> Option<DefaultLine> {
        let item = self.item.as_ref()?;
        let index = self.selected.checked_sub(item.entries.len())?;
        item.default_lines().into_iter().nth(index)
    }

    pub fn handle_key(&mut self, key: KeyEvent) -> Effects {
        match key.code {
            KeyCode::Up => self.selected = self.selected.saturating_sub(1),
            KeyCode::Down => {
                if self.selected + 1 < self.len() {
                    self.selected += 1;
                }
            }
            KeyCode::Char('u') => self.poll.force(),
            KeyCode::Char('x') => {
                if let Some(entry) = self.selected_entry() {
                    return Effects::overlay(Overlay::Confirm(delete_confirm(entry)));
                }
            }
            KeyCode::Char('m') => {
                if let Some(row) = self.selected_default() {
                    return Effects::overlay(Overlay::Form(default_form(&row)));
                }
            }
            _ => {}
        }
        Effects::default()
    }

    pub fn keys(&self) -> Vec<KeyHint> {
        let mut keys = vec![("↑↓", "scegli")];
        if self.selected_entry().is_some() {
            keys.push(("x", "elimina"));
        }
        if self.selected_default().is_some() {
            keys.push(("m", "predefinito"));
        }
        keys.push(("u", "aggiorna"));
        keys
    }

    pub fn render(&self, frame: &mut Frame, area: Rect) {
        let bold = Style::new().add_modifier(Modifier::BOLD);
        let mut lines: Vec<Line> = vec![Line::styled(FIRMWARE_PAGE_TITLE, bold)];
        lines.push(Line::styled(TUI_UPLOAD_ELSEWHERE, muted_style()));
        lines.push(Line::raw(""));
        if let Some(error) = &self.error {
            lines.push(Line::styled(error.clone(), error_style()));
        }
        let mut selected_line = 0usize;
        match &self.item {
            Some(item) => {
                library_lines(item, self.selected, &mut lines, &mut selected_line);
            }
            None if self.error.is_none() => {
                lines.push(Line::styled(READING, muted_style()));
            }
            None => {}
        }
        let height = usize::from(area.height).max(1);
        let skip = (selected_line + 3).saturating_sub(height);
        let lines: Vec<Line> = lines.into_iter().skip(skip).collect();
        frame.render_widget(wrapped(lines), area);
    }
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

fn library_lines(
    item: &LibraryItem,
    selected: usize,
    lines: &mut Vec<Line<'static>>,
    selected_line: &mut usize,
) {
    let bold = Style::new().add_modifier(Modifier::BOLD);
    lines.push(Line::raw(format!(
        "{USAGE_LABEL}: {}",
        library_usage_label(item.total_size, item.quota)
    )));
    lines.push(Line::raw(""));
    lines.push(Line::styled(LIBRARY_TITLE, bold));
    if item.entries.is_empty() {
        lines.push(Line::styled(LIBRARY_EMPTY, muted_style()));
    }
    for (index, entry) in item.entries.iter().enumerate() {
        let is_selected = index == selected;
        if is_selected {
            *selected_line = lines.len();
        }
        let missing = if entry.file_present {
            String::new()
        } else {
            format!("  [{FILE_MISSING_BADGE}]")
        };
        lines.push(Line::styled(
            format!(
                "{} {} {}  {} · {}{missing}",
                pointer(is_selected),
                label_of(&VENDORS, &entry.vendor),
                entry.version,
                entry.models.join(", "),
                firmware_size_label(entry.size),
            ),
            row_style(is_selected),
        ));
        let note = entry
            .note
            .as_ref()
            .map(|note| format!(" · {NOTE_LABEL}: {note}"))
            .unwrap_or_default();
        lines.push(Line::styled(
            format!(
                "    {FILE_LABEL}: {} · {} · {UPLOADED_LABEL}: {}{note}",
                entry.file_name,
                entry.short_id,
                when(entry.uploaded_at.as_deref())
            ),
            muted_style(),
        ));
        let used = if entry.used_by.is_empty() {
            NOT_USED.to_string()
        } else {
            entry
                .used_by
                .iter()
                .map(ReferenceItem::text)
                .collect::<Vec<_>>()
                .join(", ")
        };
        lines.push(Line::styled(
            format!("    {USED_BY_LABEL}: {used}"),
            muted_style(),
        ));
    }
    lines.push(Line::raw(""));
    lines.push(Line::styled(DEFAULTS_TITLE, bold));
    lines.push(Line::styled(DEFAULTS_DESCRIPTION, muted_style()));
    for (offset, row) in item.default_lines().iter().enumerate() {
        let is_selected = item.entries.len() + offset == selected;
        if is_selected {
            *selected_line = lines.len();
        }
        lines.push(Line::styled(
            format!(
                "{} {}  {PLATFORM_DEFAULT_LABEL}: {}",
                pointer(is_selected),
                model_name(&row.vendor, &row.model),
                row.version.as_deref().unwrap_or(NO_VERSION)
            ),
            row_style(is_selected),
        ));
    }
    if item.entries.iter().any(|e| !e.file_present) {
        lines.push(Line::raw(""));
        lines.push(Line::styled(
            format!("! {FILE_MISSING_BADGE}"),
            Style::new().fg(Color::Yellow).add_modifier(Modifier::BOLD),
        ));
    }
}

fn delete_confirm(entry: &EntryItem) -> Confirm {
    let mut details = vec![format!("{FILE_LABEL}: {}", entry.file_name)];
    if !entry.used_by.is_empty() {
        details.push(format!(
            "{USED_BY_LABEL}: {}",
            entry
                .used_by
                .iter()
                .map(ReferenceItem::text)
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    Confirm::new(
        delete_firmware_question(&label_of(&VENDORS, &entry.vendor), &entry.version),
        details,
        "elimina",
        Then::Call {
            done: FIRMWARE_DELETED.to_string(),
            op: Box::new(Op::FirmwareDelete {
                short_id: entry.short_id.clone(),
            }),
        },
    )
}

/// Modulo del predefinito: «Nessuno» o una versione della libreria per il
/// modello.
fn default_form(row: &DefaultLine) -> FormOverlay {
    let mut options = vec![(String::new(), NO_VERSION.to_string())];
    options.extend(row.available.iter().map(|v| (v.clone(), v.clone())));
    let form = Form::new(
        &format!(
            "{PLATFORM_DEFAULT_LABEL}: {}",
            model_name(&row.vendor, &row.model)
        ),
        vec![
            Field::select("version", VERSION_LABEL, options)
                .with_value(row.version.clone().unwrap_or_default()),
        ],
    );
    form_overlay(
        vec![DEFAULTS_DESCRIPTION.to_string()],
        form,
        Submit::FirmwareDefault(DefaultSave {
            vendor: row.vendor.clone(),
            model: row.model.clone(),
        }),
    )
}

pub fn default_op(save: &DefaultSave, form: &Form) -> Op {
    let version = form.value("version").trim();
    Op::FirmwareDefaultSet {
        vendor: save.vendor.clone(),
        model: save.model.clone(),
        version: (!version.is_empty()).then(|| version.to_string()),
    }
}

pub fn default_done() -> String {
    DEFAULT_SAVED.to_string()
}
