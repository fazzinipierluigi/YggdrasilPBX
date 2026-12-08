//! Tasti dei telefoni e modelli dei tasti del tenant (Fase 3, pezzo 2):
//! la vista «Tasti» di un telefono (tasti salvati, tasti scritti nel file e
//! avvisi) e quella di un modello dei tasti, con il modulo di un tasto
//! (posizione, tipo, valore, etichetta).
//!
//! Il servizio salva i tasti tutti insieme: il modulo convalida il tasto
//! con i testi condivisi, poi al salvataggio si rilegge il server e il
//! tasto va sui tasti appena letti (un tasto aggiunto intanto da un altro
//! resta). Lo stesso per togliere un tasto e per «Personalizza partendo dal
//! modello». Testi ed etichette sono quelli di `yggdrasil_ui::phones`.

use crossterm::event::{KeyCode, KeyEvent};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::Line;
use serde::Deserialize;
use serde_json::Value;

use yggdrasil_ui::phones::{
    DECT_NO_KEYS, EFFECTIVE_KEYS_LABEL, KEY_ACTIONS, KEY_DUPLICATE, KEY_EXTENSION_LABEL,
    KEY_KIND_INVALID, KEY_KIND_LABEL, KEY_KINDS, KEY_LABEL_LABEL, KEY_LINE_LABEL, KEY_LINE_MISSING,
    KEY_LINE_NOT_ALLOWED, KEY_NUMBER_LABEL, KEY_POSITION_MISSING, KEY_SERVICE_INVALID,
    KEY_SERVICE_LABEL, KEY_SLOT_LABEL, KEY_SLOT_MISSING, KEY_VALUE_LABEL, KEY_VALUE_MISSING,
    KEYS_COPY_TEMPLATE, KEYS_INHERIT, KEYS_MODE_LABEL, KEYS_MODES, KEYS_NOT_COPIED, KEYS_SAVED,
    LINE_KEYS_NOTE, MAX_KEY_LABEL, NO_KEYS, POSITION_LABEL, READING, SERVICE_CODES, TAB_KEYS,
    TAB_TEMPLATES, TEMPLATE_SAVED, WARNINGS_LABEL, format_mac, key_error_text, key_warning_text,
    label_of, line_label, position_label, service_code_label, validate_key_label,
    validate_speed_dial,
};
use yggdrasil_ui::server::{KeyErrorRow, KeyRow, KeysForm, ManageError};

use crate::protocol::Op;
use crate::ui::app::{Action, Effects, FormOverlay, Notice, Overlay, Purpose, Submit, decode};
use crate::ui::confirm::{Confirm, Then};
use crate::ui::destination::ITEM_CHANGED;
use crate::ui::form::{Field, Form};
use crate::ui::layout::{KeyHint, error_style, muted_style};
use crate::ui::manage::form_overlay;
use crate::ui::phones::{PhonesCall, model_name};

// --- Risposte del servizio ---------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ExpansionItem {
    pub name: String,
    pub keys: u16,
    pub max_modules: u8,
}

/// Modello del catalogo: la forma di `PhoneModels`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ModelItem {
    pub vendor: String,
    pub model: String,
    /// `desk` o `dect_base`.
    pub kind: String,
    pub lines: u8,
    pub keys: u16,
    pub line_keys: u16,
    #[serde(default)]
    pub expansion: Option<ExpansionItem>,
}

impl ModelItem {
    /// Base DECT: linee «Portatile N», nessun tasto.
    pub fn dect(&self) -> bool {
        self.kind == "dect_base"
    }

    pub fn max_modules(&self) -> u8 {
        self.expansion.as_ref().map_or(0, |e| e.max_modules)
    }

    fn keys_on(&self, module: u8) -> u16 {
        if module == 0 {
            self.keys
        } else {
            self.expansion.as_ref().map_or(0, |e| e.keys)
        }
    }

    /// Un tasto «Linea» è ammesso nella posizione (come il servizio).
    fn line_allowed(&self, module: u8, index: u16) -> bool {
        if module == 0 {
            index <= self.line_keys
        } else {
            self.line_keys == self.keys
        }
    }
}

/// Il modello `vendor`/`model` del catalogo.
pub fn find_model<'a>(models: &'a [ModelItem], vendor: &str, model: &str) -> Option<&'a ModelItem> {
    models
        .iter()
        .find(|m| m.vendor == vendor && m.model == model)
}

/// Tipo del tasto salvato; `Directory` (pezzo 8) non ha valore.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum KindItem {
    Line { line: u8 },
    Blf { extension: String },
    Park { slot: u32 },
    SpeedDial { number: String },
    Service { code: String },
    Directory,
}

/// Tasto salvato, come lo dà il servizio.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct KeyItem {
    module: u8,
    index: u16,
    kind: KindItem,
    #[serde(default)]
    label: Option<String>,
}

impl KeyItem {
    /// Riga del modulo condiviso.
    fn row(&self) -> KeyRow {
        let (kind, value) = match &self.kind {
            KindItem::Line { line } => ("line", line.to_string()),
            KindItem::Blf { extension } => ("blf", extension.clone()),
            KindItem::Park { slot } => ("park", slot.to_string()),
            KindItem::SpeedDial { number } => ("speed_dial", number.clone()),
            KindItem::Service { code } => ("service", code.clone()),
            KindItem::Directory => ("directory", String::new()),
        };
        KeyRow {
            module: self.module,
            index: self.index,
            kind: kind.to_string(),
            value,
            label: self.label.clone().unwrap_or_default(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum ActionItem {
    Line {
        line: u8,
    },
    Blf {
        number: String,
    },
    SpeedDial {
        number: String,
    },
    /// Rubrica del telefono (pezzo 8): nessun valore.
    Directory,
}

/// Tasto che il file scrive.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct EffectiveKeyItem {
    module: u8,
    index: u16,
    action: ActionItem,
    label: String,
}

/// Avviso dei tasti (`type` di `KeyWarning` e i suoi campi).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct KeyWarningItem {
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(default)]
    pub module: Option<u8>,
    #[serde(default)]
    pub index: Option<u16>,
    #[serde(default)]
    pub line: Option<u8>,
    #[serde(default)]
    pub reason: Option<String>,
}

impl KeyWarningItem {
    /// Testo condiviso con la posizione.
    pub fn text(&self) -> String {
        key_warning_text(
            &self.kind,
            self.module,
            self.index,
            self.line,
            self.reason.as_deref(),
        )
    }
}

/// Risposta di `PhoneKeysGet`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
struct PhoneKeysItem {
    mode: String,
    keys: Vec<KeyItem>,
    #[serde(default)]
    effective: Vec<EffectiveKeyItem>,
    #[serde(default)]
    warnings: Vec<KeyWarningItem>,
}

/// Risposta di `PhoneTemplateGet` (`null` se il tenant non ne ha uno).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
struct TemplateItem {
    keys: Vec<KeyItem>,
}

/// Riga di `PhoneTemplatesList`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct TemplateRowItem {
    pub vendor: String,
    pub model: String,
    pub keys: usize,
    pub phones: usize,
}

// --- Testi ---------------------------------------------------------------------

fn value_text(dect: bool, kind: &str, value: &str) -> String {
    match kind {
        "line" => value
            .parse()
            .map_or_else(|_| value.to_string(), |line| line_label(dect, line)),
        "service" => service_code_label(value),
        _ => value.to_string(),
    }
}

fn quoted(label: &str) -> String {
    if label.is_empty() {
        String::new()
    } else {
        format!("  «{label}»")
    }
}

/// Un tasto salvato in una riga: posizione, tipo, valore ed etichetta.
fn key_text(row: &KeyRow) -> String {
    format!(
        "{}  {}  {}{}",
        position_label(row.module, row.index),
        label_of(&KEY_KINDS, &row.kind),
        value_text(false, &row.kind, &row.value),
        quoted(&row.label)
    )
}

fn effective_text(key: &EffectiveKeyItem) -> String {
    let (action, value) = match &key.action {
        ActionItem::Line { line } => ("line", line_label(false, *line)),
        ActionItem::Blf { number } => ("blf", number.clone()),
        ActionItem::SpeedDial { number } => ("speed_dial", number.clone()),
        ActionItem::Directory => ("directory", String::new()),
    };
    format!(
        "{}  {}  {value}{}",
        position_label(key.module, key.index),
        label_of(&KEY_ACTIONS, action),
        quoted(&key.label)
    )
}

fn warning_style() -> Style {
    Style::new().fg(Color::Yellow).add_modifier(Modifier::BOLD)
}

fn bold() -> Style {
    Style::new().add_modifier(Modifier::BOLD)
}

// --- Vista ---------------------------------------------------------------------

/// Di chi sono i tasti.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeysTarget {
    Phone { mac: String },
    Template { vendor: String, model: String },
}

impl KeysTarget {
    /// Lettura dei tasti (anche la rilettura prima di salvare).
    pub fn fetch_op(&self) -> Op {
        match self {
            Self::Phone { mac } => Op::PhoneKeysGet { mac: mac.clone() },
            Self::Template { vendor, model } => Op::PhoneTemplateGet {
                vendor: vendor.clone(),
                model: model.clone(),
            },
        }
    }

    /// Salvataggio dei tasti dati (per un telefono: tasti propri).
    fn save_op(&self, keys: Vec<KeyRow>) -> Op {
        match self {
            Self::Phone { mac } => Op::PhoneKeysSet {
                mac: mac.clone(),
                input: KeysForm {
                    mode: "custom".to_string(),
                    keys,
                },
            },
            Self::Template { vendor, model } => Op::PhoneTemplateSet {
                vendor: vendor.clone(),
                model: model.clone(),
                keys,
            },
        }
    }

    fn done(&self) -> String {
        match self {
            Self::Phone { .. } => KEYS_SAVED,
            Self::Template { .. } => TEMPLATE_SAVED,
        }
        .to_string()
    }

    /// Tasti appena letti: il modo (solo per un telefono) e le righe.
    fn fresh(&self, value: Value) -> Result<(Option<String>, Vec<KeyRow>), ManageError> {
        let (mode, keys) = match self {
            Self::Phone { .. } => {
                let item = decode::<PhoneKeysItem>(value)?;
                (Some(item.mode), item.keys)
            }
            Self::Template { .. } => (
                None,
                decode::<Option<TemplateItem>>(value)?.map_or_else(Vec::new, |t| t.keys),
            ),
        };
        Ok((mode, keys.iter().map(KeyItem::row).collect()))
    }
}

#[derive(Debug, Clone)]
pub struct KeysView {
    pub target: KeysTarget,
    /// Modello del telefono o del modello dei tasti (dal catalogo).
    model: Option<ModelItem>,
    /// Moduli utilizzabili: montati sul telefono, tutti per un modello.
    modules: u8,
    /// `inherit` o `custom` (solo per un telefono).
    mode: Option<String>,
    keys: Option<Vec<KeyRow>>,
    effective: Vec<EffectiveKeyItem>,
    warnings: Vec<KeyWarningItem>,
    error: Option<String>,
    selected: usize,
}

impl KeysView {
    pub fn for_phone(mac: String, model: Option<ModelItem>, modules: u8) -> Self {
        Self::new(KeysTarget::Phone { mac }, model, modules)
    }

    pub fn for_template(model: ModelItem) -> Self {
        let modules = model.max_modules();
        Self::new(
            KeysTarget::Template {
                vendor: model.vendor.clone(),
                model: model.model.clone(),
            },
            Some(model),
            modules,
        )
    }

    fn new(target: KeysTarget, model: Option<ModelItem>, modules: u8) -> Self {
        Self {
            target,
            model,
            modules,
            mode: None,
            keys: None,
            effective: Vec::new(),
            warnings: Vec::new(),
            error: None,
            selected: 0,
        }
    }

    fn dect(&self) -> bool {
        self.model.as_ref().is_some_and(ModelItem::dect)
    }

    /// Lettura dei tasti; nessuna per una base DECT.
    pub fn fetch(&self) -> Option<Action> {
        (!self.dect()).then(|| Action::Call {
            purpose: Purpose::Phones(PhonesCall::Keys),
            op: self.target.fetch_op(),
        })
    }

    pub fn on_reply(&mut self, result: Result<Value, ManageError>) {
        match result.and_then(|value| {
            let fresh = match &self.target {
                KeysTarget::Phone { .. } => {
                    let item = decode::<PhoneKeysItem>(value)?;
                    (Some(item.mode), item.keys, item.effective, item.warnings)
                }
                KeysTarget::Template { .. } => (
                    None,
                    decode::<Option<TemplateItem>>(value)?.map_or_else(Vec::new, |t| t.keys),
                    Vec::new(),
                    Vec::new(),
                ),
            };
            Ok(fresh)
        }) {
            Ok((mode, keys, effective, warnings)) => {
                self.mode = mode;
                self.keys = Some(keys.iter().map(KeyItem::row).collect());
                self.effective = effective;
                self.warnings = warnings;
                self.error = None;
                let len = self.keys.as_ref().map_or(0, Vec::len);
                self.selected = self.selected.min(len.saturating_sub(1));
            }
            Err(error) => self.error = Some(error.message),
        }
    }

    /// I tasti si modificano: sempre per un modello, per un telefono solo
    /// con i tasti propri.
    fn editable(&self) -> bool {
        match self.target {
            KeysTarget::Phone { .. } => self.mode.as_deref() == Some("custom"),
            KeysTarget::Template { .. } => true,
        }
    }

    fn selected_key(&self) -> Option<&KeyRow> {
        self.keys.as_ref()?.get(self.selected)
    }

    fn save(&self, position: Option<(u8, u16)>) -> Option<KeySave> {
        Some(KeySave {
            target: self.target.clone(),
            model: self.model.clone()?,
            modules: self.modules,
            position,
            base: self.keys.clone()?,
        })
    }

    pub fn handle_key(&mut self, key: KeyEvent) -> Effects {
        let len = self.keys.as_ref().map_or(0, Vec::len);
        match key.code {
            KeyCode::Up => {
                self.selected = self.selected.saturating_sub(1);
                Effects::default()
            }
            KeyCode::Down => {
                if self.selected + 1 < len {
                    self.selected += 1;
                }
                Effects::default()
            }
            KeyCode::Char('n') if self.editable() => {
                self.save(None).map_or_else(not_loaded, |save| {
                    Effects::overlay(Overlay::Form(key_form(save, None)))
                })
            }
            KeyCode::Char('m') | KeyCode::Enter if self.editable() => {
                let Some(current) = self.selected_key().cloned() else {
                    return Effects::default();
                };
                self.save(Some((current.module, current.index)))
                    .map_or_else(not_loaded, |save| {
                        Effects::overlay(Overlay::Form(key_form(save, Some(&current))))
                    })
            }
            KeyCode::Char('x') if self.editable() => {
                let Some(current) = self.selected_key() else {
                    return Effects::default();
                };
                Effects::overlay(Overlay::Confirm(Confirm::new(
                    position_label(current.module, current.index),
                    vec![key_text(current)],
                    "togli",
                    Then::Reply {
                        purpose: Purpose::Phones(PhonesCall::RemoveKey {
                            module: current.module,
                            index: current.index,
                        }),
                        op: Box::new(self.target.fetch_op()),
                    },
                )))
            }
            // La copia la fa il server (modo `copy`, come il pulsante del
            // web): porta solo i tasti del modello che il telefono usa.
            KeyCode::Char('p') if self.mode.as_deref() == Some("inherit") => {
                let KeysTarget::Phone { mac } = &self.target else {
                    return Effects::default();
                };
                Effects::actions(vec![Action::Call {
                    purpose: Purpose::Phones(PhonesCall::CopyTemplate),
                    op: Op::PhoneKeysSet {
                        mac: mac.clone(),
                        input: KeysForm {
                            mode: "copy".to_string(),
                            keys: Vec::new(),
                        },
                    },
                }])
            }
            KeyCode::Char('i') if self.mode.as_deref() == Some("custom") => {
                let KeysTarget::Phone { mac } = &self.target else {
                    return Effects::default();
                };
                Effects::overlay(Overlay::Confirm(Confirm::new(
                    KEYS_MODE_LABEL,
                    vec![KEYS_INHERIT.to_string()],
                    "conferma",
                    Then::Call {
                        op: Box::new(Op::PhoneKeysSet {
                            mac: mac.clone(),
                            input: KeysForm {
                                mode: "inherit".to_string(),
                                keys: Vec::new(),
                            },
                        }),
                        done: KEYS_SAVED.to_string(),
                    },
                )))
            }
            _ => Effects::default(),
        }
    }

    /// Risposta di «Personalizza partendo dal modello»: la vista dei tasti
    /// salvati, e l'esito con i tasti del modello non copiati (`skipped`).
    pub fn on_copied(&mut self, result: Result<Value, ManageError>) -> Effects {
        let value = match result {
            Ok(value) => value,
            Err(error) => return Effects::notice(Notice::error(error.message)),
        };
        let skipped = value
            .get("skipped")
            .cloned()
            .map(decode::<Vec<KeyErrorRow>>)
            .transpose();
        let skipped = match skipped {
            Ok(skipped) => skipped.unwrap_or_default(),
            Err(error) => return Effects::notice(Notice::error(error.message)),
        };
        self.on_reply(Ok(value));
        if skipped.is_empty() {
            return Effects::notice(Notice::ok(KEYS_SAVED));
        }
        let list = skipped
            .iter()
            .map(|row| key_error_text(row.module, row.index, &row.message))
            .collect::<Vec<_>>()
            .join("; ");
        // Salvati comunque (✓): l'avviso dice solo cosa manca.
        Effects::notice(Notice::ok(format!("{KEYS_NOT_COPIED} ({list})")))
    }

    /// Risposta della rilettura che precede «togli»: il salvataggio parte
    /// dai tasti appena letti.
    pub fn on_fresh(&self, call: PhonesCall, result: Result<Value, ManageError>) -> Effects {
        let (mode, rows) = match result.and_then(|value| self.target.fresh(value)) {
            Ok(fresh) => fresh,
            Err(error) => return Effects::notice(Notice::error(error.message)),
        };
        match call {
            PhonesCall::RemoveKey { module, index } => {
                if mode.as_deref().is_some_and(|mode| mode != "custom") {
                    return Effects::notice(Notice::error(ITEM_CHANGED));
                }
                let rest: Vec<KeyRow> = rows
                    .into_iter()
                    .filter(|row| (row.module, row.index) != (module, index))
                    .collect();
                Effects::command(self.target.save_op(rest), self.target.done())
            }
            _ => Effects::notice(Notice::error(ITEM_CHANGED)),
        }
    }

    pub fn hints(&self) -> Vec<KeyHint> {
        let mut hints = vec![("↑↓", "scegli")];
        if self.editable() {
            hints.push(("n", "nuovo tasto"));
            if self.selected_key().is_some() {
                hints.push(("m", "modifica"));
                hints.push(("x", "togli"));
            }
        }
        match self.mode.as_deref() {
            Some("inherit") => hints.push(("p", KEYS_COPY_TEMPLATE)),
            Some("custom") => hints.push(("i", KEYS_INHERIT)),
            _ => {}
        }
        hints.push(("u", "aggiorna"));
        hints.push(("Esc", "indietro"));
        hints
    }

    pub fn lines(&self, lines: &mut Vec<Line<'static>>, selected_line: &mut usize) {
        let name = self
            .model
            .as_ref()
            .map_or_else(String::new, |m| model_name(&m.vendor, &m.model));
        let title = match &self.target {
            KeysTarget::Phone { mac } => format!("{TAB_KEYS}: {name} · {}", format_mac(mac)),
            KeysTarget::Template { .. } => format!("{TAB_TEMPLATES}: {name}"),
        };
        lines.push(Line::styled(title, bold()));
        if self.dect() {
            lines.push(Line::styled(DECT_NO_KEYS, muted_style()));
            return;
        }
        if let Some(error) = &self.error {
            lines.push(Line::styled(error.clone(), error_style()));
        }
        let Some(keys) = &self.keys else {
            if self.error.is_none() {
                lines.push(Line::styled(READING, muted_style()));
            }
            return;
        };
        if let Some(mode) = &self.mode {
            lines.push(Line::raw(format!(
                "{KEYS_MODE_LABEL}: {}",
                label_of(&KEYS_MODES, mode)
            )));
        }
        if let Some(model) = &self.model
            && model.line_keys < model.keys
        {
            lines.push(Line::styled(LINE_KEYS_NOTE, muted_style()));
        }
        lines.push(Line::raw(""));
        if keys.is_empty() {
            lines.push(Line::styled(NO_KEYS, muted_style()));
        }
        for (index, key) in keys.iter().enumerate() {
            let selected = index == self.selected;
            if selected {
                *selected_line = lines.len();
            }
            let style = if selected {
                Style::new().add_modifier(Modifier::REVERSED)
            } else {
                Style::new()
            };
            let pointer = if selected { "›" } else { " " };
            lines.push(Line::styled(format!("{pointer} {}", key_text(key)), style));
        }
        if let KeysTarget::Phone { .. } = self.target {
            lines.push(Line::raw(""));
            lines.push(Line::styled(EFFECTIVE_KEYS_LABEL, bold()));
            if self.effective.is_empty() {
                lines.push(Line::styled(NO_KEYS, muted_style()));
            }
            for key in &self.effective {
                lines.push(Line::raw(format!("  {}", effective_text(key))));
            }
        }
        if !self.warnings.is_empty() {
            lines.push(Line::raw(""));
            lines.push(Line::styled(WARNINGS_LABEL, bold()));
            for warning in &self.warnings {
                lines.push(Line::styled(
                    format!("! {}", warning.text()),
                    warning_style(),
                ));
            }
        }
    }
}

/// Il catalogo dei modelli (o i tasti) non è ancora arrivato: il modulo
/// non si apre, e lo si dice invece di non fare niente.
fn not_loaded() -> Effects {
    Effects::notice(Notice::error(READING))
}

// --- Modulo di un tasto ----------------------------------------------------------

/// Modulo di un tasto: di chi sono i tasti, il modello, la posizione (nella
/// modifica) e i tasti letti all'apertura (solo per convalidare: si salva
/// sui tasti riletti).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeySave {
    pub target: KeysTarget,
    pub model: ModelItem,
    pub modules: u8,
    pub position: Option<(u8, u16)>,
    pub base: Vec<KeyRow>,
}

fn position_value(module: u8, index: u16) -> String {
    format!("{module}:{index}")
}

fn parse_position(text: &str) -> Option<(u8, u16)> {
    let (module, index) = text.split_once(':')?;
    Some((module.parse().ok()?, index.parse().ok()?))
}

/// Campo del valore per il tipo di tasto: la linea e il codice di servizio
/// si scelgono, il resto si scrive.
fn value_field(model: &ModelItem, kind: &str, value: &str) -> Field {
    let field = match kind {
        "line" => Field::select(
            "value",
            KEY_LINE_LABEL,
            (1..=model.lines)
                .map(|line| (line.to_string(), line_label(model.dect(), line)))
                .collect(),
        ),
        "blf" => Field::text("value", KEY_EXTENSION_LABEL),
        "park" => Field::text("value", KEY_SLOT_LABEL),
        "speed_dial" => Field::text("value", KEY_NUMBER_LABEL),
        // La rubrica non ha valore (pezzo 8).
        "directory" => Field::select(
            "value",
            KEY_VALUE_LABEL,
            vec![(String::new(), "—".to_string())],
        ),
        _ => Field::select(
            "value",
            KEY_SERVICE_LABEL,
            SERVICE_CODES
                .iter()
                .map(|(value, _, _)| ((*value).to_string(), service_code_label(value)))
                .collect(),
        ),
    };
    if value.is_empty() {
        field
    } else {
        field.with_value(value)
    }
}

/// Modulo di un tasto nuovo (`current` `None`) o del tasto `current`.
fn key_form(save: KeySave, current: Option<&KeyRow>) -> FormOverlay {
    let mut fields = Vec::new();
    let mut intro = Vec::new();
    match current {
        Some(key) => intro.push(format!(
            "{POSITION_LABEL}: {}",
            position_label(key.module, key.index)
        )),
        None => {
            let used: Vec<(u8, u16)> = save.base.iter().map(|k| (k.module, k.index)).collect();
            let free = (0..=save.modules)
                .flat_map(|module| (1..=save.model.keys_on(module)).map(move |i| (module, i)))
                .filter(|position| !used.contains(position))
                .map(|(module, index)| {
                    (position_value(module, index), position_label(module, index))
                })
                .collect();
            fields.push(Field::select("position", POSITION_LABEL, free));
        }
    }
    let kind = current.map_or("line", |key| key.kind.as_str());
    fields.push(
        Field::select(
            "kind",
            KEY_KIND_LABEL,
            KEY_KINDS
                .iter()
                .map(|(value, label)| ((*value).to_string(), (*label).to_string()))
                .collect(),
        )
        .with_value(kind),
    );
    fields.push(value_field(
        &save.model,
        kind,
        current.map_or("", |key| key.value.as_str()),
    ));
    fields.push(
        Field::text("label", KEY_LABEL_LABEL)
            .with_value(current.map_or("", |key| key.label.as_str()))
            .max_chars(MAX_KEY_LABEL),
    );
    let title = match &save.target {
        KeysTarget::Phone { .. } => TAB_KEYS,
        KeysTarget::Template { .. } => TAB_TEMPLATES,
    };
    let title = format!(
        "{title}: {}",
        model_name(&save.model.vendor, &save.model.model)
    );
    form_overlay(
        intro,
        Form::new(&title, fields),
        Submit::Key(Box::new(save)),
    )
}

/// Il campo del valore segue il tipo scelto.
pub fn sync(save: &KeySave, form: &mut Form) {
    let kind = form.value("kind").to_string();
    let expected = value_field(&save.model, &kind, "");
    if form.field("value").map(|f| f.label.as_str()) != Some(expected.label.as_str()) {
        form.set_after("kind", "value", Some(expected));
    }
}

/// Il tasto del modulo, convalidato con i testi condivisi.
fn read_key(save: &KeySave, form: &Form) -> Result<KeyRow, ManageError> {
    let at = ManageError::at;
    let (module, index) = match save.position {
        Some(position) => position,
        None => parse_position(form.value("position"))
            .ok_or_else(|| at("position", KEY_POSITION_MISSING))?,
    };
    let kind = form.value("kind");
    if !KEY_KINDS.iter().any(|(value, _)| *value == kind) {
        return Err(at("kind", KEY_KIND_INVALID));
    }
    let raw = form.value("value").trim();
    let model = &save.model;
    let value = match kind {
        "line" => {
            let line = raw
                .parse::<u8>()
                .ok()
                .filter(|line| (1..=model.lines).contains(line))
                .ok_or_else(|| at("value", KEY_LINE_MISSING))?;
            if !model.line_allowed(module, index) {
                return Err(at("kind", KEY_LINE_NOT_ALLOWED));
            }
            line.to_string()
        }
        "blf" if raw.is_empty() => return Err(at("value", KEY_VALUE_MISSING)),
        "blf" => raw.to_string(),
        "park" if raw.is_empty() => return Err(at("value", KEY_VALUE_MISSING)),
        "park" => raw
            .parse::<u32>()
            .map_err(|_| at("value", KEY_SLOT_MISSING))?
            .to_string(),
        "speed_dial" => validate_speed_dial(raw).map_err(|message| at("value", message))?,
        "directory" => String::new(),
        _ if SERVICE_CODES.iter().any(|(value, _, _)| *value == raw) => raw.to_string(),
        _ => return Err(at("value", KEY_SERVICE_INVALID)),
    };
    let label = validate_key_label(form.value("label"))
        .map_err(|message| at("label", message))?
        .unwrap_or_default();
    Ok(KeyRow {
        module,
        index,
        kind: kind.to_string(),
        value,
        label,
    })
}

/// I tasti `keys` con `key` al suo posto (e senza il tasto modificato).
fn with_key(keys: Vec<KeyRow>, old: Option<(u8, u16)>, key: KeyRow) -> Vec<KeyRow> {
    let mut keys: Vec<KeyRow> = keys
        .into_iter()
        .filter(|k| {
            let position = Some((k.module, k.index));
            position != old && (k.module, k.index) != (key.module, key.index)
        })
        .collect();
    keys.push(key);
    keys.sort_by_key(|k| (k.module, k.index));
    keys
}

/// Operazione dal modulo, sui tasti letti all'apertura: serve a convalidare.
/// Si invia quella di [`fresh_op`], sui tasti riletti.
pub fn key_op(save: &KeySave, form: &Form) -> Result<Op, ManageError> {
    let key = read_key(save, form)?;
    Ok(save
        .target
        .save_op(with_key(save.base.clone(), save.position, key)))
}

/// Rilettura prima del salvataggio.
pub fn reread(save: &KeySave) -> Op {
    save.target.fetch_op()
}

/// Operazione da inviare: il tasto del modulo sui tasti appena riletti.
pub fn fresh_op(
    save: &KeySave,
    form: &Form,
    result: Result<Value, ManageError>,
) -> Result<Op, ManageError> {
    let key = read_key(save, form)?;
    let (mode, keys) = save.target.fresh(result?)?;
    if mode.as_deref().is_some_and(|mode| mode != "custom") {
        return Err(ManageError::general(ITEM_CHANGED));
    }
    if save.position.is_none()
        && keys
            .iter()
            .any(|k| (k.module, k.index) == (key.module, key.index))
    {
        return Err(ManageError::at("position", KEY_DUPLICATE));
    }
    Ok(save.target.save_op(with_key(keys, save.position, key)))
}

pub fn done(save: &KeySave) -> String {
    save.target.done()
}
