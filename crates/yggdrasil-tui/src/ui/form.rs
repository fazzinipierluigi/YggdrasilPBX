//! Modulo con i campi uno sotto l'altro e gli errori accanto al campo
//! (decisione 6 della spec). Usato dal login, dai dialoghi con un motivo e
//! dalle sezioni di gestione.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};

use yggdrasil_ui::pages::manage::matches_search;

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
    /// Suggerimento mostrato sotto i campi quando il campo ha il fuoco.
    pub hint: Option<String>,
    /// Suggerimento per opzione di un campo `Select` (chiave, testo), al
    /// posto di `hint` per l'opzione scelta.
    pub option_hints: Vec<(String, String)>,
    /// Opzione evidenziata di un campo `Multi` (fra quelle filtrate).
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
            hint: None,
            option_hints: Vec::new(),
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

    /// Campo a scelta multipla; il valore è il filtro delle opzioni (si
    /// scrive per cercare).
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

    pub fn hint(mut self, hint: impl Into<String>) -> Self {
        self.hint = Some(hint.into());
        self
    }

    pub fn option_hints(mut self, hints: Vec<(String, String)>) -> Self {
        self.option_hints = hints;
        self
    }

    /// Suggerimento da mostrare con il fuoco sul campo.
    pub fn current_hint(&self) -> Option<&str> {
        self.option_hints
            .iter()
            .find(|(key, _)| *key == self.value)
            .map(|(_, hint)| hint.as_str())
            .or(self.hint.as_deref())
    }

    /// Opzioni di un campo `Multi` che corrispondono al filtro.
    fn filtered(&self) -> Vec<(String, String)> {
        match &self.kind {
            FieldKind::Multi(options) => options
                .iter()
                .filter(|(key, label)| matches_search(&self.value, &[key, label]))
                .cloned()
                .collect(),
            _ => Vec::new(),
        }
    }

    fn accepts_text(&self) -> bool {
        matches!(
            self.kind,
            FieldKind::Text | FieldKind::Password | FieldKind::Multi(_)
        )
    }

    /// Valore come appare a video.
    pub(crate) fn shown(&self) -> String {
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
                let filtered = self.filtered();
                let mut out = format!("{} scelti", self.chosen.len());
                if !self.value.is_empty() {
                    out.push_str(&format!(", filtro «{}»", self.value));
                }
                if filtered.is_empty() {
                    out.push_str(": nessuna opzione corrisponde");
                    return out;
                }
                // Una finestra attorno all'opzione evidenziata.
                let cursor = self.cursor.min(filtered.len() - 1);
                let start = cursor.saturating_sub(MULTI_WINDOW / 2);
                let start = start.min(filtered.len().saturating_sub(MULTI_WINDOW));
                let window: Vec<String> = filtered
                    .iter()
                    .enumerate()
                    .skip(start)
                    .take(MULTI_WINDOW)
                    .map(|(index, (key, label))| {
                        let mark = if self.chosen.contains(key) { "x" } else { " " };
                        let pointer = if index == cursor { "›" } else { " " };
                        format!("{pointer}[{mark}] {label}")
                    })
                    .collect();
                let before = if start > 0 { "… " } else { "" };
                let after = if start + MULTI_WINDOW < filtered.len() {
                    " …"
                } else {
                    ""
                };
                format!("{out}: {before}{}{after}", window.join(" "))
            }
        }
    }
}

/// Opzioni di un campo `Multi` mostrate insieme.
const MULTI_WINDOW: usize = 6;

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

    /// Suggerimento del campo con il fuoco.
    pub fn focused_hint(&self) -> Option<&str> {
        self.fields.get(self.focus).and_then(Field::current_hint)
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

    /// Mette `field` nel posto del campo `name`, o subito dopo `anchor` se
    /// non c'è; `None` toglie il campo. Il fuoco resta sullo stesso campo.
    pub fn set_after(&mut self, anchor: &str, name: &str, field: Option<Field>) {
        let existing = self.fields.iter().position(|f| f.name == name);
        match (existing, field) {
            (Some(index), Some(field)) => self.fields[index] = field,
            (Some(index), None) => {
                self.fields.remove(index);
                if index < self.focus {
                    self.focus -= 1;
                }
                self.focus = self.focus.min(self.fields.len().saturating_sub(1));
            }
            (None, Some(field)) => {
                let index = self
                    .fields
                    .iter()
                    .position(|f| f.name == anchor)
                    .map_or(self.fields.len(), |index| index + 1);
                self.fields.insert(index, field);
                if index <= self.focus {
                    self.focus += 1;
                }
            }
            (None, None) => {}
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

    /// Campi ed errori; scorre perché il campo con il fuoco e il suo errore
    /// restino visibili. Il suggerimento del campo lo disegna chi chiama
    /// ([`Form::focused_hint`]).
    pub fn render(&self, frame: &mut Frame, area: Rect) {
        let width = usize::from(area.width).max(1);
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
        // Righe a video (a capo compreso) prima e dopo il campo col fuoco.
        let rows = |lines: &[Line]| -> usize {
            lines
                .iter()
                .map(|line| wrapped_rows(&line.to_string(), width))
                .sum()
        };
        let mut focus_rows = (0, 0);
        for (index, field) in self.fields.iter().enumerate() {
            let focused = index == self.focus;
            if focused {
                focus_rows.0 = rows(&lines);
            }
            let pointer = if focused { "› " } else { "  " };
            let label = format!("{pointer}{:<label_width$}  ", field.label);
            let mut value = field.shown();
            if focused && matches!(field.kind, FieldKind::Text | FieldKind::Password) {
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
            if focused {
                focus_rows.1 = rows(&lines);
            }
        }
        let height = usize::from(area.height);
        let offset = focus_rows.1.saturating_sub(height).min(focus_rows.0);
        let offset = u16::try_from(offset).unwrap_or(u16::MAX);
        frame.render_widget(wrapped(lines).scroll((offset, 0)), area);
    }
}

/// Righe di `text` a capo per parole in `width` colonne (come il
/// `Wrap` di ratatui, per decidere quanto scorrere).
pub fn wrapped_rows(text: &str, width: usize) -> usize {
    let width = width.max(1);
    let mut rows = 1;
    let mut used = 0;
    for word in text.split(' ') {
        let len = word.chars().count();
        let needed = if used == 0 { len } else { used + 1 + len };
        if needed <= width {
            used = needed;
        } else if len <= width {
            rows += 1;
            used = len;
        } else {
            // Parola più lunga della riga: a capo e spezzata.
            if used > 0 {
                rows += 1;
            }
            rows += (len - 1) / width;
            used = (len - 1) % width + 1;
        }
    }
    rows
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
        FieldKind::Multi(_) => {
            let filtered = field.filtered();
            let len = filtered.len();
            match key.code {
                // Il filtro non è un valore del modulo: non lo segna come
                // modificato.
                KeyCode::Char(c) if c != ' ' && !key.modifiers.contains(KeyModifiers::CONTROL) => {
                    field.value.push(c);
                    field.cursor = 0;
                    false
                }
                KeyCode::Backspace => {
                    field.value.pop();
                    field.cursor = 0;
                    false
                }
                KeyCode::Right if len > 0 => {
                    field.cursor = (field.cursor.min(len - 1) + 1) % len;
                    false
                }
                KeyCode::Left if len > 0 => {
                    field.cursor = (field.cursor.min(len - 1) + len - 1) % len;
                    false
                }
                KeyCode::Char(' ') => {
                    let Some((key, _)) = filtered.get(field.cursor) else {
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

#[cfg(test)]
mod tests {
    use super::wrapped_rows;

    #[test]
    fn wrapped_rows_counts_word_wrapping() {
        assert_eq!(wrapped_rows("", 10), 1);
        assert_eq!(wrapped_rows("abc def", 7), 1);
        assert_eq!(wrapped_rows("abc defg", 7), 2);
        assert_eq!(wrapped_rows("àèì òùé", 3), 2);
        assert_eq!(wrapped_rows("ab cdefghijklmn", 5), 4);
    }
}
