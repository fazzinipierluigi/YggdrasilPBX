//! Log che scorre in tempo reale, con pausa e filtro: dal servizio (sezioni
//! "Log Asterisk" e "Log Yggdrasil") o dal disco senza login (decisione 7).

use std::collections::VecDeque;
use std::io;
use std::path::PathBuf;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Paragraph, Wrap};

use crate::logtail::LogChunk;
use crate::protocol::LogPaths;
use crate::ui::layout::{KeyHint, muted_style};

/// Righe tenute in memoria per ogni log.
pub const LOG_BUFFER: usize = 5000;
/// Righe saltate da PagSu/PagGiù.
const PAGE: usize = 10;

pub const LOG_MISSING: &str = "Log non ancora presente";

/// Riga di log con la sua forma minuscola, calcolata una volta sola
/// all'arrivo: il filtro la confronta a ogni frame senza allocare.
#[derive(Debug, Clone)]
struct LogLine {
    text: String,
    lower: String,
}

impl From<String> for LogLine {
    fn from(text: String) -> Self {
        let lower = text.to_lowercase();
        Self { text, lower }
    }
}

#[derive(Debug, Clone, Default)]
pub struct LogView {
    lines: VecDeque<LogLine>,
    /// Righe arrivate durante la pausa; con `held_reset` sostituiscono
    /// quelle a video alla ripresa.
    held: VecDeque<LogLine>,
    held_reset: bool,
    paused: bool,
    filter: String,
    editing_filter: bool,
    /// Righe dal fondo (solo in pausa).
    scroll: usize,
    /// "Log non ancora presente" o errore di lettura.
    pub(crate) notice: Option<String>,
}

fn push_capped(buffer: &mut VecDeque<LogLine>, lines: impl IntoIterator<Item = LogLine>) {
    buffer.extend(lines);
    let excess = buffer.len().saturating_sub(LOG_BUFFER);
    buffer.drain(..excess);
}

impl LogView {
    pub fn len(&self) -> usize {
        self.lines.len()
    }

    pub fn is_empty(&self) -> bool {
        self.lines.is_empty()
    }

    /// Righe nuove; con `reset` sostituiscono le precedenti (file ruotato,
    /// troncato o prima lettura).
    pub fn push(&mut self, lines: Vec<String>, reset: bool) {
        self.notice = None;
        if self.paused {
            if reset {
                self.held.clear();
                self.held_reset = true;
            }
            push_capped(&mut self.held, lines.into_iter().map(LogLine::from));
        } else {
            if reset {
                self.lines.clear();
            }
            push_capped(&mut self.lines, lines.into_iter().map(LogLine::from));
        }
    }

    pub fn set_notice(&mut self, notice: Option<String>) {
        self.notice = notice;
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// Il filtro sta ricevendo testo: tutti i tasti vanno al log.
    pub fn editing(&self) -> bool {
        self.editing_filter
    }

    fn resume(&mut self) {
        self.paused = false;
        self.scroll = 0;
        if std::mem::take(&mut self.held_reset) {
            self.lines.clear();
        }
        let held = std::mem::take(&mut self.held);
        push_capped(&mut self.lines, held);
    }

    /// `true` se il tasto è del log.
    pub fn handle_key(&mut self, key: KeyEvent) -> bool {
        if self.editing_filter {
            match key.code {
                KeyCode::Enter => self.editing_filter = false,
                KeyCode::Esc => {
                    self.editing_filter = false;
                    self.filter.clear();
                }
                KeyCode::Backspace => {
                    self.filter.pop();
                }
                KeyCode::Char(c) if !key.modifiers.contains(KeyModifiers::CONTROL) => {
                    self.filter.push(c);
                }
                _ => {}
            }
            return true;
        }
        match key.code {
            KeyCode::Char('p') => {
                if self.paused {
                    self.resume();
                } else {
                    self.paused = true;
                }
            }
            KeyCode::Char('/') => self.editing_filter = true,
            KeyCode::Up if self.paused => self.scroll = self.scroll.saturating_add(1),
            KeyCode::Down if self.paused => self.scroll = self.scroll.saturating_sub(1),
            KeyCode::PageUp if self.paused => self.scroll = self.scroll.saturating_add(PAGE),
            KeyCode::PageDown if self.paused => self.scroll = self.scroll.saturating_sub(PAGE),
            _ => return false,
        }
        true
    }

    pub fn keys(&self) -> Vec<KeyHint> {
        if self.editing_filter {
            return vec![("Invio", "applica il filtro"), ("Esc", "togli il filtro")];
        }
        let mut keys = vec![
            ("p", if self.paused { "riprendi" } else { "pausa" }),
            ("/", "filtro"),
        ];
        if self.paused {
            keys.push(("↑↓ PagSu PagGiù", "scorri"));
        }
        keys
    }

    pub fn render(&self, frame: &mut Frame, area: Rect) {
        let [header, body] =
            Layout::vertical([Constraint::Length(1), Constraint::Fill(1)]).areas(area);
        let mut spans = Vec::new();
        if self.paused {
            spans.push(Span::styled(
                format!("IN PAUSA ({} righe nuove)", self.held.len()),
                Style::new().add_modifier(Modifier::BOLD | Modifier::REVERSED),
            ));
        } else {
            spans.push(Span::styled("In tempo reale", muted_style()));
        }
        if self.editing_filter || !self.filter.is_empty() {
            spans.push(Span::raw("   Filtro: "));
            let mut filter = self.filter.clone();
            if self.editing_filter {
                filter.push('▏');
            }
            spans.push(Span::styled(
                filter,
                Style::new().add_modifier(Modifier::UNDERLINED),
            ));
        }
        frame.render_widget(Paragraph::new(Line::from(spans)), header);

        if let Some(notice) = &self.notice {
            frame.render_widget(
                Paragraph::new(Line::styled(notice.clone(), muted_style()))
                    .wrap(Wrap { trim: false }),
                body,
            );
            return;
        }
        let needle = self.filter.to_lowercase();
        let visible: Vec<&String> = self
            .lines
            .iter()
            .filter(|line| needle.is_empty() || line.lower.contains(&needle))
            .map(|line| &line.text)
            .collect();
        if visible.is_empty() {
            let text = if self.lines.is_empty() {
                "Nessuna riga"
            } else {
                "Nessuna riga corrisponde al filtro"
            };
            frame.render_widget(Paragraph::new(Line::styled(text, muted_style())), body);
            return;
        }
        let height = usize::from(body.height);
        let scroll = self.scroll.min(visible.len().saturating_sub(height));
        let end = visible.len().saturating_sub(scroll);
        let start = end.saturating_sub(height);
        let lines: Vec<Line> = visible
            .get(start..end)
            .unwrap_or_default()
            .iter()
            .map(|line| Line::raw(line.as_str()))
            .collect();
        frame.render_widget(Paragraph::new(lines), body);
    }
}

/// Log letti dal disco senza login: Yggdrasil, Asterisk e i log di OpenRC
/// presenti. Il ciclo segue il file scelto con un `LogFollower`.
#[derive(Debug, Clone)]
pub struct DiskLogs {
    files: Vec<(String, PathBuf)>,
    /// Comando da suggerire con `sudo` se un log non è leggibile.
    sudo_command: String,
    current: usize,
    pub view: LogView,
}

impl DiskLogs {
    pub fn new(logs: &LogPaths, openrc_logs: &[PathBuf], sudo_command: &str) -> Self {
        let mut files = vec![
            ("Yggdrasil".to_string(), logs.yggdrasil.clone()),
            ("Asterisk".to_string(), logs.asterisk.clone()),
        ];
        for path in openrc_logs {
            let name = path.file_name().map_or_else(
                || path.display().to_string(),
                |n| n.to_string_lossy().into_owned(),
            );
            files.push((name, path.clone()));
        }
        Self {
            files,
            sudo_command: sudo_command.to_string(),
            current: 0,
            view: LogView::default(),
        }
    }

    pub fn path(&self) -> Option<PathBuf> {
        self.files.get(self.current).map(|(_, p)| p.clone())
    }

    /// ←/→ cambiano file: restituisce il nuovo percorso da seguire.
    pub fn switch(&mut self, forward: bool) -> Option<PathBuf> {
        let len = self.files.len();
        if len < 2 {
            return None;
        }
        self.current = if forward {
            (self.current + 1) % len
        } else {
            (self.current + len - 1) % len
        };
        self.view.clear();
        self.path()
    }

    pub fn on_chunk(&mut self, chunk: io::Result<LogChunk>) {
        match chunk {
            Ok(LogChunk::Missing) => {
                self.view.clear_lines();
                self.view.set_notice(Some(LOG_MISSING.to_string()));
            }
            Ok(LogChunk::Lines { lines, reset }) => {
                if reset || !lines.is_empty() {
                    self.view.push(lines, reset);
                }
            }
            Err(error) => {
                let message = if error.kind() == io::ErrorKind::PermissionDenied {
                    format!("Permesso negato: rilanciare con {}", self.sudo_command)
                } else {
                    format!("Impossibile leggere il log: {error}")
                };
                self.view.set_notice(Some(message));
            }
        }
    }

    pub fn keys(&self) -> Vec<KeyHint> {
        let mut keys = Vec::new();
        if !self.view.editing() {
            keys.push(("←→", "file"));
        }
        keys.extend(self.view.keys());
        if !self.view.editing() {
            keys.push(("Esc", "chiudi"));
        }
        keys
    }

    pub fn render(&self, frame: &mut Frame, area: Rect) {
        let [tabs, path, body] = Layout::vertical([
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Fill(1),
        ])
        .areas(area);
        let mut spans = vec![Span::raw("Log dal disco: ")];
        for (index, (name, _)) in self.files.iter().enumerate() {
            if index > 0 {
                spans.push(Span::raw("  "));
            }
            let style = if index == self.current {
                Style::new().add_modifier(Modifier::BOLD | Modifier::REVERSED)
            } else {
                Style::new()
            };
            spans.push(Span::styled(format!(" {name} "), style));
        }
        frame.render_widget(Paragraph::new(Line::from(spans)), tabs);
        let shown = self
            .path()
            .map(|p| p.display().to_string())
            .unwrap_or_default();
        frame.render_widget(Paragraph::new(Line::styled(shown, muted_style())), path);
        self.view.render(frame, body);
    }
}

impl LogView {
    fn clear_lines(&mut self) {
        self.lines.clear();
        self.held.clear();
        self.held_reset = false;
    }
}

#[cfg(test)]
mod tests {
    use std::io;
    use std::path::PathBuf;

    use super::DiskLogs;
    use crate::protocol::LogPaths;

    #[test]
    fn unreadable_disk_log_suggests_the_invocation() {
        let logs = LogPaths {
            yggdrasil: PathBuf::from("/var/log/yggdrasil/yggdrasil.log"),
            asterisk: PathBuf::from("/var/log/yggdrasil/asterisk.log"),
        };
        let mut disk = DiskLogs::new(&logs, &[], "sudo /opt/ygg/yggdrasil tui");
        disk.on_chunk(Err(io::Error::from(io::ErrorKind::PermissionDenied)));
        assert_eq!(
            disk.view.notice.as_deref(),
            Some("Permesso negato: rilanciare con sudo /opt/ygg/yggdrasil tui")
        );
    }

    /// Il filtro ignora maiuscole e minuscole anche sulle righe arrivate
    /// in pausa, che passano nel buffer alla ripresa.
    #[test]
    fn filter_ignores_case_also_on_lines_held_while_paused() {
        use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
        use ratatui::Terminal;
        use ratatui::backend::TestBackend;

        use super::LogView;

        let key = |code| KeyEvent::new(code, KeyModifiers::NONE);
        let mut view = LogView::default();
        view.push(
            vec!["Errore SIP 408".into(), "registrazione ok".into()],
            true,
        );
        view.handle_key(key(KeyCode::Char('p')));
        view.push(vec!["ERRORE trunk giù".into()], false);
        view.handle_key(key(KeyCode::Char('p')));
        view.handle_key(key(KeyCode::Char('/')));
        for c in "errore".chars() {
            view.handle_key(key(KeyCode::Char(c)));
        }
        view.handle_key(key(KeyCode::Enter));

        let mut terminal = Terminal::new(TestBackend::new(40, 5)).unwrap();
        terminal
            .draw(|frame| view.render(frame, frame.area()))
            .unwrap();
        let screen: String = terminal
            .backend()
            .buffer()
            .content()
            .iter()
            .map(|cell| cell.symbol())
            .collect();
        assert!(screen.contains("Errore SIP 408"), "{screen}");
        assert!(screen.contains("ERRORE trunk giù"), "{screen}");
        assert!(!screen.contains("registrazione ok"), "{screen}");
    }
}
