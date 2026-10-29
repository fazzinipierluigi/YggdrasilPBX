//! Sezione Chiamate: canali attivi del tenant o di tutta la piattaforma,
//! aggiornati ogni 2 s come la pagina web.

use std::time::Instant;

use crossterm::event::{KeyCode, KeyEvent};
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::Line;
use ratatui::widgets::{Cell, Paragraph, Row, Table};
use serde_json::Value;

use yggdrasil_ui::pages::calls::{
    call_duration, call_state_label, endpoint_label, format_duration, non_empty, visible_calls,
};
use yggdrasil_ui::pages::manage::count_label;
use yggdrasil_ui::server::{ACCESS_DENIED, CallsSnapshot};

use crate::protocol::{ManageError, Op};
use crate::ui::app::{Action, CALLS_PERIOD, Ctx, Effects, Poll, Purpose, decode};
use crate::ui::layout::{KeyHint, error_style, muted_style, wrapped};

#[derive(Debug, Clone)]
pub struct CallsView {
    /// Ultimo elenco e quando è arrivato (per far scorrere la durata).
    snapshot: Option<(CallsSnapshot, Instant)>,
    error: Option<String>,
    poll: Poll,
    scroll: usize,
}

impl Default for CallsView {
    fn default() -> Self {
        Self::new()
    }
}

impl CallsView {
    pub fn new() -> Self {
        Self {
            snapshot: None,
            error: None,
            poll: Poll::every(CALLS_PERIOD),
            scroll: 0,
        }
    }

    pub fn tick(&mut self, ctx: &Ctx) -> Vec<Action> {
        if !self.poll.due(ctx.now) {
            return Vec::new();
        }
        let op = if ctx.platform() {
            Op::PlatformActiveCalls
        } else {
            Op::ActiveCallsList
        };
        vec![Action::Call {
            purpose: Purpose::Calls,
            op,
        }]
    }

    pub fn refresh(&mut self) {
        self.poll.force();
    }

    /// Un errore non di sessione resta sopra l'ultimo elenco valido e
    /// l'aggiornamento continua; "Accesso negato" lo ferma.
    pub fn on_reply(&mut self, result: Result<Value, ManageError>, now: Instant) {
        self.poll.done();
        match result.and_then(decode::<CallsSnapshot>) {
            Ok(snapshot) => {
                self.snapshot = Some((snapshot, now));
                self.error = None;
            }
            Err(error) => {
                if error.message == ACCESS_DENIED {
                    self.poll.stop();
                    self.snapshot = None;
                }
                self.error = Some(error.message);
            }
        }
    }

    pub fn handle_key(&mut self, key: KeyEvent) -> Effects {
        match key.code {
            KeyCode::Up => self.scroll = self.scroll.saturating_sub(1),
            KeyCode::Down => self.scroll = self.scroll.saturating_add(1),
            _ => {}
        }
        Effects::default()
    }

    pub fn keys(&self) -> Vec<KeyHint> {
        vec![("↑↓", "scorri")]
    }

    pub fn render(&self, frame: &mut Frame, area: Rect, ctx: &Ctx) {
        let message_rows = if self.error.is_some() { 2 } else { 0 };
        let [message, body] =
            Layout::vertical([Constraint::Length(message_rows), Constraint::Fill(1)]).areas(area);
        if let Some(error) = &self.error {
            frame.render_widget(wrapped(Line::styled(error.clone(), error_style())), message);
        }
        let Some((snapshot, received)) = &self.snapshot else {
            if self.error.is_none() {
                frame.render_widget(
                    Paragraph::new(Line::styled("Lettura delle chiamate…", muted_style())),
                    body,
                );
            }
            return;
        };
        if !snapshot.available {
            frame.render_widget(
                wrapped(vec![
                    Line::styled(
                        "Chiamate attive non disponibili",
                        Style::new().add_modifier(Modifier::BOLD),
                    ),
                    Line::raw(
                        "Asterisk non risponde: le chiamate in corso non si possono leggere. Nuovo tentativo ogni 2 secondi.",
                    ),
                ]),
                body,
            );
            return;
        }
        if snapshot.calls.is_empty() {
            frame.render_widget(
                wrapped(vec![
                    Line::styled(
                        "Nessuna chiamata in corso",
                        Style::new().add_modifier(Modifier::BOLD),
                    ),
                    Line::styled(
                        "Quando un interno o un trunk è in chiamata, i suoi canali compaiono qui entro un paio di secondi.",
                        muted_style(),
                    ),
                ]),
                body,
            );
            return;
        }
        let elapsed = i64::try_from(ctx.now.saturating_duration_since(*received).as_secs())
            .unwrap_or(i64::MAX);
        let now = snapshot.now_unix.saturating_add(elapsed);
        let calls = visible_calls(&snapshot.calls, "");
        let talking = calls.iter().filter(|c| c.state == "Up").count();
        let [summary, table] =
            Layout::vertical([Constraint::Length(1), Constraint::Fill(1)]).areas(body);
        frame.render_widget(
            Paragraph::new(Line::styled(
                format!(
                    "{} · {} in conversazione",
                    count_label(calls.len(), "canale attivo", "canali attivi"),
                    count_label(talking, "canale", "canali")
                ),
                muted_style(),
            )),
            summary,
        );
        let visible_rows = usize::from(table.height.saturating_sub(1)).max(1);
        let scroll = self.scroll.min(calls.len().saturating_sub(visible_rows));
        let rows: Vec<Row> = calls
            .iter()
            .skip(scroll)
            .map(|call| {
                Row::new(vec![
                    Cell::from(endpoint_label(call)),
                    Cell::from(non_empty(&call.caller)),
                    Cell::from(non_empty(&call.connected)),
                    Cell::from(call_state_label(&call.state)),
                    Cell::from(format_duration(call_duration(call.since_unix, now))),
                ])
            })
            .collect();
        let header = Row::new(vec!["Endpoint", "Chiamante", "Chiamato", "Stato", "Durata"])
            .style(Style::new().add_modifier(Modifier::BOLD));
        frame.render_widget(
            Table::new(
                rows,
                [
                    Constraint::Fill(1),
                    Constraint::Length(10),
                    Constraint::Length(10),
                    Constraint::Length(16),
                    Constraint::Length(7),
                ],
            )
            .header(header)
            .column_spacing(1),
            table,
        );
    }
}
