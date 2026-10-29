//! Modulo con i campi uno sotto l'altro e gli errori accanto al campo
//! (decisione 6 della spec). Usato dal login, dai dialoghi con un motivo e
//! dalle sezioni di gestione.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};

use crate::protocol::ManageError;
use crate::ui::layout::{error_style, muted_style, wrapped};

/// Tipo di campo. Per `Select` il valore è la chiave scelta; per `Multi`
/// le chiavi scelte sono in [`Field::chosen`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FieldKind {
    Text,
    /// Mostrato come `•`, mai in chiaro.
    Password,
    /// Opzioni `(chiave, etichetta)`.
    Select(Vec<(String, String)>),
    /// Opzioni `(chiave, etichetta)`, scelta multipla.
    Multi(Vec<(String, String)>),
}

#[derive(Clone, PartialEq, Eq)]
pub struct Field {
    /// Nome del campo come in `ManageError::field`.
    pub name: &'static str,
    pub label: String,
    pub value: String,
    pub kind: FieldKind,
    pub error: Option<String>,
    /// Chiavi scelte di un campo `Multi`.
    pub chosen: Vec<String>,
    /// Massimo di caratteri accettati (`None`: nessun limite).
    pub max_chars: Option<usize>,
    /// Opzione evidenziata di un campo `Multi`.
    cursor: usize,
}

/// Senza il valore: può essere una password.
impl std::fmt::Debug for Field {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Field")
            .field("name", &self.name)
            .field("kind", &self.kind)
            .field("error", &self.error)
            .finish_non_exhaustive()
    }
}

impl Field {
    fn new(name: &'static str, label: &str, kind: FieldKind) -> Self {
        Self {
            name,
            label: label.to_string(),
            value: String::new(),
            kind,
            error: None,
            chosen: Vec::new(),
            max_chars: None,
            cursor: 0,
        }
    }

    pub fn text(name: &'static str, label: &str) -> Self {
        Self::new(name, label, FieldKind::Text)
    }

    pub fn password(name: &'static str, label: &str) -> Self {
        Self::new(name, label, FieldKind::Password)
    }

    /// Campo a scelta singola; il valore iniziale è la prima opzione.
    pub fn select(name: &'static str, label: &str, options: Vec<(String, String)>) -> Self {
        let value = options.first().map(|(k, _)| k.clone()).unwrap_or_default();
        let mut field = Self::new(name, label, FieldKind::Select(options));
        field.value = value;
        field
    }

    pub fn multi(name: &'static str, label: &str, options: Vec<(String, String)>) -> Self {
        Self::new(name, label, FieldKind::Multi(options))
    }

    pub fn with_value(mut self, value: impl Into<String>) -> Self {
        self.value = value.into();
        self
    }

    pub fn with_chosen(mut self, chosen: Vec<String>) -> Self {
        self.chosen = chosen;
        self
    }

    pub fn max_chars(mut self, max: usize) -> Self {
        self.max_chars = Some(max);
        self
    }

    fn accepts_text(&self) -> bool {
        matches!(self.kind, FieldKind::Text | FieldKind::Password)
    }

    /// Valore come appare a video.
    fn shown(&self) -> String {
        match &self.kind {
            FieldKind::Text => self.value.clone(),
            FieldKind::Password => "•".repeat(self.value.chars().count()),
            FieldKind::Select(options) => {
                let label = options
                    .iter()
                    .find(|(key, _)| *key == self.value)
                    .map_or("—", |(_, label)| label.as_str());
                format!("‹ {label} ›")
            }
            FieldKind::Multi(options) => {
                if options.is_empty() {
                    return "nessuna opzione".to_string();
                }
                options
                    .iter()
                    .enumerate()
                    .map(|(index, (key, label))| {
                        let mark = if self.chosen.contains(key) { "x" } else { " " };
                        let pointer = if index == self.cursor { "›" } else { " " };
                        format!("{pointer}[{mark}] {label}")
                    })
                    .collect::<Vec<_>>()
                    .join(" ")
            }
        }
    }
}

/// Esito di un tasto nel modulo.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FormEvent {
    None,
    Submit,
    Cancel,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Form {
    pub title: String,
    pub fields: Vec<Field>,
    /// Errore senza campo (o con un campo che il modulo non ha).
    error: Option<String>,
    focus: usize,
    dirty: bool,
}

impl Form {
    pub fn new(title: &str, fields: Vec<Field>) -> Self {
        Self {
            title: title.to_string(),
            fields,
            error: None,
            focus: 0,
            dirty: false,
        }
    }

    pub fn fields(&self) -> &[Field] {
        &self.fields
    }

    pub fn field(&self, name: &str) -> Option<&Field> {
        self.fields.iter().find(|f| f.name == name)
    }

    pub fn field_mut(&mut self, name: &str) -> Option<&mut Field> {
        self.fields.iter_mut().find(|f| f.name == name)
    }

    /// Valore del campo (`""` se il campo non c'è).
    pub fn value(&self, name: &str) -> &str {
        self.field(name).map_or("", |f| f.value.as_str())
    }

    pub fn chosen(&self, name: &str) -> Vec<String> {
        self.field(name)
            .map(|f| f.chosen.clone())
            .unwrap_or_default()
    }

    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    pub fn set_error(&mut self, message: Option<String>) {
        self.error = message;
    }

    /// Il modulo ha valori inseriti dall'utente e non ancora inviati.
    pub fn is_dirty(&self) -> bool {
        self.dirty
    }

    pub fn mark_clean(&mut self) {
        self.dirty = false;
    }

    /// Nome del campo con il fuoco.
    pub fn focused(&self) -> Option<&'static str> {
        self.fields.get(self.focus).map(|f| f.name)
    }

    pub fn focus(&mut self, name: &str) {
        if let Some(index) = self.fields.iter().position(|f| f.name == name) {
            self.focus = index;
        }
    }

    /// Il campo con il fuoco riceve testo: lì `q` è una lettera.
    pub fn editing_text(&self) -> bool {
        self.fields.get(self.focus).is_some_and(Field::accepts_text)
    }

    pub fn clear_errors(&mut self) {
        self.error = None;
        for field in &mut self.fields {
            field.error = None;
        }
    }

    /// Mostra l'errore accanto al campo `error.field`, o in cima se il campo
    /// manca o il modulo non lo ha; sposta il fuoco sul campo.
    pub fn apply_error(&mut self, error: &ManageError) {
        self.clear_errors();
        let index = error
            .field
            .as_deref()
            .and_then(|name| self.fields.iter().position(|f| f.name == name));
        match index.and_then(|i| self.fields.get_mut(i).map(|f| (i, f))) {
            Some((i, field)) => {
                field.error = Some(error.message.clone());
                self.focus = i;
            }
            None => self.error = Some(error.message.clone()),
        }
    }

    pub fn handle_key(&mut self, key: KeyEvent) -> FormEvent {
        let count = self.fields.len();
        match key.code {
            KeyCode::Enter => return FormEvent::Submit,
            KeyCode::Esc => return FormEvent::Cancel,
            KeyCode::Tab | KeyCode::Down if count > 0 => self.focus = (self.focus + 1) % count,
            KeyCode::BackTab | KeyCode::Up if count > 0 => {
                self.focus = (self.focus + count - 1) % count;
            }
            _ => {
                if let Some(field) = self.fields.get_mut(self.focus)
                    && edit_field(field, key)
                {
                    field.error = None;
                    self.dirty = true;
                }
            }
        }
        FormEvent::None
    }

    pub fn render(&self, frame: &mut Frame, area: Rect) {
        let label_width = self
            .fields
            .iter()
            .map(|f| f.label.chars().count())
            .max()
            .unwrap_or(0);
        let mut lines: Vec<Line> = Vec::new();
        if let Some(error) = &self.error {
            lines.push(Line::styled(error.clone(), error_style()));
            lines.push(Line::raw(""));
        }
        for (index, field) in self.fields.iter().enumerate() {
            let focused = index == self.focus;
            let pointer = if focused { "› " } else { "  " };
            let label = format!("{pointer}{:<label_width$}  ", field.label);
            let mut value = field.shown();
            if focused && field.accepts_text() {
                value.push('▏');
            }
            let value_style = if focused {
                Style::new().add_modifier(Modifier::UNDERLINED)
            } else {
                Style::new()
            };
            let mut spans = vec![
                Span::styled(label, Style::new().add_modifier(Modifier::BOLD)),
                Span::styled(value, value_style),
            ];
            if let Some(max) = field.max_chars
                && field.accepts_text()
            {
                spans.push(Span::styled(
                    format!("  {}/{max}", field.value.chars().count()),
                    muted_style(),
                ));
            }
            lines.push(Line::from(spans));
            if let Some(error) = &field.error {
                lines.push(Line::styled(
                    format!("{:width$}↳ {error}", "", width = label_width + 4),
                    error_style(),
                ));
            }
        }
        frame.render_widget(wrapped(lines), area);
    }
}

/// Applica un tasto di modifica al campo; `true` se il valore è cambiato.
fn edit_field(field: &mut Field, key: KeyEvent) -> bool {
    match &field.kind {
        FieldKind::Text | FieldKind::Password => match key.code {
            KeyCode::Char(c) if !key.modifiers.contains(KeyModifiers::CONTROL) => {
                let full = field
                    .max_chars
                    .is_some_and(|max| field.value.chars().count() >= max);
                if full {
                    return false;
                }
                field.value.push(c);
                true
            }
            KeyCode::Backspace => field.value.pop().is_some(),
            _ => false,
        },
        FieldKind::Select(options) => {
            let len = options.len();
            if len == 0 {
                return false;
            }
            let current = options
                .iter()
                .position(|(k, _)| *k == field.value)
                .unwrap_or(0);
            let next = match key.code {
                KeyCode::Right | KeyCode::Char(' ') => (current + 1) % len,
                KeyCode::Left => (current + len - 1) % len,
                _ => return false,
            };
            match options.get(next) {
                Some((value, _)) => {
                    field.value = value.clone();
                    true
                }
                None => false,
            }
        }
        FieldKind::Multi(options) => {
            let len = options.len();
            if len == 0 {
                return false;
            }
            match key.code {
                KeyCode::Right => {
                    field.cursor = (field.cursor + 1) % len;
                    false
                }
                KeyCode::Left => {
                    field.cursor = (field.cursor + len - 1) % len;
                    false
                }
                KeyCode::Char(' ') => {
                    let Some((key, _)) = options.get(field.cursor) else {
                        return false;
                    };
                    let key = key.clone();
                    if let Some(pos) = field.chosen.iter().position(|k| *k == key) {
                        field.chosen.remove(pos);
                    } else {
                        field.chosen.push(key);
                    }
                    true
                }
                _ => false,
            }
        }
    }
}
