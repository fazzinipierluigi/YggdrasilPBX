//! File personalizzati e firmware del tenant nella sezione Telefoni (Fase
//! 3, pezzo 3): le schede «File personalizzati» e «Firmware» e la vista
//! della sorgente di un file personalizzato.
//!
//! La sorgente si mostra **in sola lettura**, con lo scorrimento e
//! l'anteprima mascherata per il telefono d'esempio o per un telefono del
//! modello: la TUI non la modifica (spec §14, si scrive dal pannello o con
//! la REST). Chi ha solo `Phones: Lettura` vede l'elenco ma non apre la
//! sorgente: la chiamata non parte e il servizio la rifiuterebbe comunque
//! (Ruling 32). Il ritorno al file generato chiede conferma.
//!
//! Testi, etichette e validazioni sono quelli di `yggdrasil_ui::phones`.

use crossterm::event::{KeyCode, KeyEvent};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::Line;
use serde::Deserialize;
use serde_json::Value;

use yggdrasil_ui::phones::{
    CHOICE_LABEL, CHOICE_OFF, CHOICE_PLATFORM, CURRENT_FIRMWARE_LABEL, DESIRED_FIRMWARE_LABEL,
    EFFECTIVE_FIRMWARE_LABEL, ERROR_BADGE, FILE_MODES, FILE_RESET, FILE_TEMPLATE_BADGE,
    FILES_DESCRIPTION, FIRMWARE_CHOICE_SAVED, FIRMWARE_DESCRIPTION, FIRMWARE_LABEL,
    FIRMWARE_SOURCE_LABEL, FIRMWARE_SOURCES, FIRMWARE_STATUS, FIRMWARE_STATUS_LABEL,
    LAST_ERROR_TITLE, MODE_GENERATED, MODE_LABEL, NO_FILES, NO_FIRMWARE_ROWS, NO_FIRMWARE_VENDOR,
    NO_VERSION, OUTDATED_LABEL, PHONES_COUNT_LABEL, PLATFORM_DEFAULT_LABEL, PREVIEW_FOR_LABEL,
    PREVIEW_MASKED_NOTE, READING, RESET_TEMPLATE_DESCRIPTION, SAMPLE_PHONE, SOURCE_LABEL,
    TEMPLATE_ERRORS_TITLE, TUI_SOURCE_READ_ONLY, UPDATED_LABEL, choice_label, choice_value,
    file_editor_title, firmware_missing_text, format_mac, insertion_point, label_of,
    last_error_phone, parse_choice, reset_template_question,
};
use yggdrasil_ui::server::ManageError;

use crate::protocol::{FirmwareChoice, Op};
use crate::ui::app::{Action, Effects, FormOverlay, Purpose, Submit, decode};
use crate::ui::confirm::{Confirm, Then};
use crate::ui::form::{Field, Form};
use crate::ui::layout::{KeyHint, error_style, muted_style};
use crate::ui::manage::form_overlay;
use crate::ui::phones::{PhoneItem, PhonesCall, model_name, when};

// --- Risposte del servizio ---------------------------------------------------

/// Riga di `PhoneFilesList` (la forma della REST): mai la sorgente.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct FileRowItem {
    pub vendor: String,
    pub model: String,
    /// `extra` o `replace`.
    pub mode: String,
    #[serde(default)]
    pub updated_at: Option<String>,
    /// Errore di rendering su un telefono vero.
    #[serde(default)]
    pub error: bool,
    #[serde(default)]
    pub phones: u32,
}

/// Ultimo errore del template su un telefono vero (già ripulito).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct FailureItem {
    #[serde(default)]
    pub at: Option<String>,
    pub mac: String,
    pub message: String,
}

/// Risposta di `PhoneFileGet`. `Debug` scritto a mano: mai la sorgente.
#[derive(Clone, PartialEq, Eq, Deserialize)]
pub struct FileSourceItem {
    pub vendor: String,
    pub model: String,
    pub mode: String,
    pub source: String,
    #[serde(default)]
    pub updated_at: Option<String>,
    #[serde(default)]
    pub last_error: Option<FailureItem>,
}

impl std::fmt::Debug for FileSourceItem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FileSourceItem")
            .field("vendor", &self.vendor)
            .field("model", &self.model)
            .field("mode", &self.mode)
            .field("source_len", &self.source.len())
            .field("updated_at", &self.updated_at)
            .field("last_error", &self.last_error)
            .finish()
    }
}

/// Errore del template con la riga.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct TemplateErrorItem {
    #[serde(default)]
    pub line: Option<u32>,
    pub message: String,
}

impl TemplateErrorItem {
    fn text(&self) -> String {
        match self.line {
            Some(line) => format!("riga {line}: {}", self.message),
            None => self.message.clone(),
        }
    }
}

/// Risposta di `PhoneFilePreview`: password e token già mascherati.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct PreviewItem {
    pub text: String,
    #[serde(default)]
    pub errors: Vec<TemplateErrorItem>,
    #[serde(default)]
    pub warnings: Vec<String>,
}

/// Avviso `firmware_mancante`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct FirmwareWarningItem {
    #[serde(rename = "type")]
    pub kind: String,
    pub version: String,
}

/// Riga di `FirmwareList` (la forma della REST).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct FirmwareRowItem {
    pub vendor: String,
    pub model: String,
    #[serde(default)]
    pub platform_default: Option<String>,
    pub choice: FirmwareChoice,
    #[serde(default)]
    pub effective: Option<String>,
    pub source: String,
    #[serde(default)]
    pub warning: Option<FirmwareWarningItem>,
    #[serde(default)]
    pub available: Vec<String>,
    #[serde(default)]
    pub phones: u32,
    #[serde(default)]
    pub outdated: u32,
}

/// Firmware del telefono nel dettaglio.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct PhoneFirmwareItem {
    #[serde(default)]
    pub desired: Option<String>,
    pub source: String,
    #[serde(default)]
    pub current: Option<String>,
    pub status: String,
}

// --- Scheda «File personalizzati» --------------------------------------------

/// Riga della scheda: un modello con un file personalizzato o in uso nel
/// tenant (senza file: riceve il file generato).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileLine {
    pub vendor: String,
    pub model: String,
    /// `None`: il file generato.
    pub mode: Option<String>,
    pub updated_at: Option<String>,
    pub error: bool,
    pub phones: u32,
}

/// I modelli con un file personalizzato, poi quelli in uso senza.
pub fn file_lines(files: &[FileRowItem], phones: &[PhoneItem]) -> Vec<FileLine> {
    let mut rows: Vec<FileLine> = files
        .iter()
        .map(|row| FileLine {
            vendor: row.vendor.clone(),
            model: row.model.clone(),
            mode: Some(row.mode.clone()),
            updated_at: row.updated_at.clone(),
            error: row.error,
            phones: row.phones,
        })
        .collect();
    for phone in phones {
        match rows
            .iter_mut()
            .find(|row| row.vendor == phone.vendor && row.model == phone.model)
        {
            Some(row) if row.mode.is_none() => row.phones += 1,
            Some(_) => {}
            None => rows.push(FileLine {
                vendor: phone.vendor.clone(),
                model: phone.model.clone(),
                mode: None,
                updated_at: None,
                error: false,
                phones: 1,
            }),
        }
    }
    rows
}

fn warning_style() -> Style {
    Style::new().fg(Color::Yellow).add_modifier(Modifier::BOLD)
}

fn bold() -> Style {
    Style::new().add_modifier(Modifier::BOLD)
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

fn mode_label(mode: Option<&str>) -> String {
    mode.map_or_else(|| MODE_GENERATED.to_string(), |m| label_of(&FILE_MODES, m))
}

pub fn files_lines(
    rows: &[FileLine],
    selected: usize,
    lines: &mut Vec<Line<'static>>,
    selected_line: &mut usize,
) {
    lines.push(Line::styled(FILES_DESCRIPTION, muted_style()));
    lines.push(Line::raw(""));
    if rows.is_empty() {
        lines.push(Line::styled(NO_FILES, muted_style()));
    }
    for (index, row) in rows.iter().enumerate() {
        let is_selected = index == selected;
        if is_selected {
            *selected_line = lines.len();
        }
        let badge = if row.error {
            format!("  [{ERROR_BADGE}]")
        } else {
            String::new()
        };
        lines.push(Line::styled(
            format!(
                "{} {}  {MODE_LABEL}: {}{badge}",
                pointer(is_selected),
                model_name(&row.vendor, &row.model),
                mode_label(row.mode.as_deref()),
            ),
            row_style(is_selected),
        ));
        let updated = row
            .mode
            .as_ref()
            .map(|_| format!("{UPDATED_LABEL}: {} · ", when(row.updated_at.as_deref())))
            .unwrap_or_default();
        lines.push(Line::styled(
            format!("    {updated}{PHONES_COUNT_LABEL}: {}", row.phones),
            muted_style(),
        ));
    }
}

/// Conferma del ritorno al file generato.
pub fn reset_confirm(row: &FileLine) -> Confirm {
    let name = model_name(&row.vendor, &row.model);
    Confirm::new(
        reset_template_question(&name),
        vec![RESET_TEMPLATE_DESCRIPTION.to_string()],
        "ripristina",
        Then::Call {
            done: FILE_RESET.to_string(),
            op: Box::new(Op::PhoneFileDelete {
                vendor: row.vendor.clone(),
                model: row.model.clone(),
            }),
        },
    )
}

// --- Sorgente in sola lettura ------------------------------------------------

/// Righe che `PageUp`/`PageDown` fanno scorrere.
const PAGE: usize = 20;

/// La sorgente di un file personalizzato, in sola lettura, con l'anteprima.
#[derive(Debug, Clone)]
pub struct FileView {
    vendor: String,
    model: String,
    /// MAC dei telefoni del modello (anteprima per un telefono vero).
    phones: Vec<String>,
    /// 0: il telefono d'esempio; `n`: `phones[n - 1]`.
    target: usize,
    item: Option<FileSourceItem>,
    preview: Option<PreviewItem>,
    error: Option<String>,
    preview_error: Option<String>,
    /// Prima riga mostrata.
    scroll: usize,
}

impl FileView {
    pub fn new(vendor: String, model: String, phones: Vec<String>) -> Self {
        Self {
            vendor,
            model,
            phones,
            target: 0,
            item: None,
            preview: None,
            error: None,
            preview_error: None,
            scroll: 0,
        }
    }

    pub fn fetch(&self) -> Action {
        Action::Call {
            purpose: Purpose::Phones(PhonesCall::FileSource),
            op: Op::PhoneFileGet {
                vendor: self.vendor.clone(),
                model: self.model.clone(),
            },
        }
    }

    fn target_mac(&self) -> Option<String> {
        self.target
            .checked_sub(1)
            .and_then(|index| self.phones.get(index).cloned())
    }

    pub fn on_source(&mut self, result: Result<Value, ManageError>) {
        match result.and_then(decode::<FileSourceItem>) {
            Ok(item) if item.vendor == self.vendor && item.model == self.model => {
                self.item = Some(item);
                self.error = None;
            }
            Ok(_) => {}
            Err(error) => self.error = Some(error.message),
        }
    }

    pub fn on_preview(&mut self, result: Result<Value, ManageError>) {
        match result.and_then(decode::<PreviewItem>) {
            Ok(preview) => {
                self.preview = Some(preview);
                self.preview_error = None;
            }
            Err(error) => {
                self.preview = None;
                self.preview_error = Some(error.message);
            }
        }
    }

    /// Riga del modello per la conferma del ripristino.
    fn line(&self) -> FileLine {
        FileLine {
            vendor: self.vendor.clone(),
            model: self.model.clone(),
            mode: self.item.as_ref().map(|item| item.mode.clone()),
            updated_at: None,
            error: false,
            phones: 0,
        }
    }

    pub fn handle_key(&mut self, key: KeyEvent) -> Effects {
        match key.code {
            KeyCode::Up => self.scroll = self.scroll.saturating_sub(1),
            KeyCode::Down => self.scroll += 1,
            KeyCode::PageUp => self.scroll = self.scroll.saturating_sub(PAGE),
            KeyCode::PageDown => self.scroll += PAGE,
            KeyCode::Home => self.scroll = 0,
            KeyCode::Char('t') => {
                self.target = (self.target + 1) % (self.phones.len() + 1);
            }
            KeyCode::Char('p') => {
                return Effects::actions(vec![Action::Call {
                    purpose: Purpose::Phones(PhonesCall::FilePreview),
                    op: Op::PhoneFilePreview {
                        vendor: self.vendor.clone(),
                        model: self.model.clone(),
                        mac: self.target_mac(),
                    },
                }]);
            }
            KeyCode::Char('x') if self.item.is_some() => {
                return Effects::overlay(crate::ui::app::Overlay::Confirm(reset_confirm(
                    &self.line(),
                )));
            }
            _ => {}
        }
        Effects::default()
    }

    pub fn hints(&self) -> Vec<KeyHint> {
        let mut keys = vec![
            ("↑↓ PgGiù", "scorri"),
            ("t", "telefono"),
            ("p", "anteprima"),
        ];
        if self.item.is_some() {
            keys.push(("x", "ripristina"));
        }
        keys.push(("u", "aggiorna"));
        keys.push(("Esc", "elenco"));
        keys
    }

    /// Prima riga mostrata per un'area alta `height`: non oltre l'ultima
    /// pagina.
    pub fn skip(&self, total: usize, height: usize) -> usize {
        self.scroll.min(total.saturating_sub(height))
    }

    pub fn lines(&self, lines: &mut Vec<Line<'static>>) {
        let name = model_name(&self.vendor, &self.model);
        lines.push(Line::styled(file_editor_title(&name), bold()));
        lines.push(Line::styled(TUI_SOURCE_READ_ONLY, muted_style()));
        if let Some(error) = &self.error {
            lines.push(Line::styled(error.clone(), error_style()));
        }
        let Some(item) = &self.item else {
            if self.error.is_none() {
                lines.push(Line::styled(READING, muted_style()));
            }
            return;
        };
        lines.push(Line::raw(format!(
            "{MODE_LABEL}: {} · {UPDATED_LABEL}: {}",
            label_of(&FILE_MODES, &item.mode),
            when(item.updated_at.as_deref())
        )));
        if item.mode == "extra" {
            lines.push(Line::styled(insertion_point(&self.vendor), muted_style()));
        }
        if let Some(failure) = &item.last_error {
            lines.push(Line::styled(
                format!(
                    "! {LAST_ERROR_TITLE}: {} · {}",
                    last_error_phone(&format_mac(&failure.mac)),
                    when(failure.at.as_deref())
                ),
                warning_style(),
            ));
            lines.push(Line::styled(
                format!("  {}", failure.message),
                warning_style(),
            ));
        }
        let target = self
            .target_mac()
            .map_or_else(|| SAMPLE_PHONE.to_string(), |mac| format_mac(&mac));
        lines.push(Line::raw(format!("{PREVIEW_FOR_LABEL}: {target}")));
        lines.push(Line::raw(""));
        lines.push(Line::styled(SOURCE_LABEL, bold()));
        let width = item.source.lines().count().max(1).to_string().len();
        for (index, text) in item.source.lines().enumerate() {
            lines.push(Line::raw(format!("{:>width$} │ {text}", index + 1)));
        }
        if let Some(error) = &self.preview_error {
            lines.push(Line::raw(""));
            lines.push(Line::styled(error.clone(), error_style()));
        }
        if let Some(preview) = &self.preview {
            lines.push(Line::raw(""));
            lines.push(Line::styled(PREVIEW_MASKED_NOTE, bold()));
            if !preview.errors.is_empty() {
                lines.push(Line::styled(TEMPLATE_ERRORS_TITLE, error_style()));
                for error in &preview.errors {
                    lines.push(Line::styled(format!("  {}", error.text()), error_style()));
                }
            }
            for warning in &preview.warnings {
                lines.push(Line::styled(format!("! {warning}"), warning_style()));
            }
            for text in preview.text.lines() {
                lines.push(Line::styled(format!("  {text}"), muted_style()));
            }
        }
    }
}

// --- Scheda «Firmware» ------------------------------------------------------

pub fn firmware_lines(
    rows: &[FirmwareRowItem],
    selected: usize,
    lines: &mut Vec<Line<'static>>,
    selected_line: &mut usize,
) {
    lines.push(Line::styled(FIRMWARE_DESCRIPTION, muted_style()));
    lines.push(Line::raw(""));
    if rows.is_empty() {
        lines.push(Line::styled(NO_FIRMWARE_ROWS, muted_style()));
    }
    let version = |v: &Option<String>| v.clone().unwrap_or_else(|| NO_VERSION.to_string());
    for (index, row) in rows.iter().enumerate() {
        let is_selected = index == selected;
        if is_selected {
            *selected_line = lines.len();
        }
        lines.push(Line::styled(
            format!(
                "{} {}  {CHOICE_LABEL}: {} · {EFFECTIVE_FIRMWARE_LABEL}: {}",
                pointer(is_selected),
                model_name(&row.vendor, &row.model),
                choice_text(&row.choice),
                version(&row.effective),
            ),
            row_style(is_selected),
        ));
        lines.push(Line::styled(
            format!(
                "    {PLATFORM_DEFAULT_LABEL}: {} · {PHONES_COUNT_LABEL}: {} · {OUTDATED_LABEL}: {}",
                version(&row.platform_default),
                row.phones,
                row.outdated
            ),
            muted_style(),
        ));
        if let Some(warning) = &row.warning {
            lines.push(Line::styled(
                format!("    ! {}", firmware_missing_text(&warning.version)),
                warning_style(),
            ));
        }
    }
    lines.push(Line::raw(""));
    lines.push(Line::styled(NO_FIRMWARE_VENDOR, muted_style()));
}

fn choice_text(choice: &FirmwareChoice) -> String {
    match choice {
        FirmwareChoice::Platform => choice_label("platform", None),
        FirmwareChoice::Off => choice_label("off", None),
        FirmwareChoice::Version { version } => choice_label("version", Some(version)),
    }
}

fn choice_select_value(choice: &FirmwareChoice) -> String {
    match choice {
        FirmwareChoice::Platform => choice_value("platform", None),
        FirmwareChoice::Off => choice_value("off", None),
        FirmwareChoice::Version { version } => choice_value("version", Some(version)),
    }
}

/// Modello di cui si sceglie il firmware.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChoiceSave {
    pub vendor: String,
    pub model: String,
}

/// Modulo della scelta: «Come la piattaforma», «Non gestire» e le versioni
/// della libreria per il modello.
pub fn choice_form(row: &FirmwareRowItem) -> FormOverlay {
    let mut options = vec![
        (choice_value("platform", None), CHOICE_PLATFORM.to_string()),
        (choice_value("off", None), CHOICE_OFF.to_string()),
    ];
    options.extend(
        row.available
            .iter()
            .map(|version| (choice_value("version", Some(version)), version.clone())),
    );
    let form = Form::new(
        &format!("{FIRMWARE_LABEL}: {}", model_name(&row.vendor, &row.model)),
        vec![
            Field::select("choice", CHOICE_LABEL, options)
                .with_value(choice_select_value(&row.choice)),
        ],
    );
    form_overlay(
        vec![FIRMWARE_DESCRIPTION.to_string()],
        form,
        Submit::FirmwareChoice(ChoiceSave {
            vendor: row.vendor.clone(),
            model: row.model.clone(),
        }),
    )
}

pub fn choice_op(save: &ChoiceSave, form: &Form) -> Result<Op, ManageError> {
    let (kind, version) =
        parse_choice(form.value("choice")).map_err(|message| ManageError::at("choice", message))?;
    let choice = match (kind, version) {
        ("off", _) => FirmwareChoice::Off,
        ("version", Some(version)) => FirmwareChoice::Version { version },
        _ => FirmwareChoice::Platform,
    };
    Ok(Op::FirmwareChoiceSet {
        vendor: save.vendor.clone(),
        model: save.model.clone(),
        choice,
    })
}

pub fn choice_done() -> String {
    FIRMWARE_CHOICE_SAVED.to_string()
}

// --- Dettaglio del telefono -------------------------------------------------

/// Righe del dettaglio: file personalizzato del modello e firmware.
pub fn detail_lines(
    file_template: Option<&str>,
    firmware: Option<&PhoneFirmwareItem>,
    lines: &mut Vec<Line<'static>>,
) {
    if let Some(mode) = file_template.filter(|mode| *mode != "none") {
        lines.push(Line::raw(format!(
            "[{FILE_TEMPLATE_BADGE}] {}",
            label_of(&FILE_MODES, mode)
        )));
    }
    let Some(firmware) = firmware else {
        return;
    };
    let version = |v: &Option<String>| v.clone().unwrap_or_else(|| NO_VERSION.to_string());
    lines.push(Line::raw(format!(
        "{FIRMWARE_LABEL}: {CURRENT_FIRMWARE_LABEL} {} · {DESIRED_FIRMWARE_LABEL} {} · {FIRMWARE_STATUS_LABEL}: {}",
        version(&firmware.current),
        version(&firmware.desired),
        label_of(&FIRMWARE_STATUS, &firmware.status)
    )));
    lines.push(Line::styled(
        format!(
            "  {FIRMWARE_SOURCE_LABEL}: {}",
            label_of(&FIRMWARE_SOURCES, &firmware.source)
        ),
        muted_style(),
    ));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn source_item_debug_never_shows_the_source() {
        let item = FileSourceItem {
            vendor: "yealink".into(),
            model: "T54W".into(),
            mode: "extra".into(),
            source: "account.1.password = segretissima".into(),
            updated_at: None,
            last_error: None,
        };
        for text in [format!("{item:?}"), format!("{item:#?}")] {
            assert!(!text.contains("segretissima"), "{text}");
            assert!(text.contains("source_len"), "{text}");
        }
    }

    #[test]
    fn models_in_use_follow_the_custom_files() {
        let phone = |vendor: &str, model: &str| PhoneItem {
            mac: "805ec0aa1601".into(),
            vendor: vendor.into(),
            model: model.into(),
            extension: None,
            label: None,
            last_fetch_at: None,
            last_fetch_ip: None,
            last_fetch_scheme: None,
        };
        let files = vec![FileRowItem {
            vendor: "yealink".into(),
            model: "T54W".into(),
            mode: "replace".into(),
            updated_at: None,
            error: false,
            phones: 1,
        }];
        let rows = file_lines(
            &files,
            &[
                phone("yealink", "T54W"),
                phone("snom", "D785"),
                phone("snom", "D785"),
            ],
        );
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].phones, 1);
        assert_eq!(rows[1].model, "D785");
        assert_eq!(rows[1].mode, None);
        assert_eq!(rows[1].phones, 2);
    }
}
