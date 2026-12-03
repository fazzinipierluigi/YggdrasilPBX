//! Conferma prima di ogni azione distruttiva o di avvio/arresto
//! (decisione 6 della spec).

use crossterm::event::{KeyCode, KeyEvent};
use ratatui::Frame;
use ratatui::style::{Modifier, Style};
use ratatui::text::Line;

use crate::protocol::Op;
use crate::service::ServiceAction;
use crate::ui::layout::{centered, hint_spans, popup, wrapped};

/// Che cosa fare alla conferma.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Then {
    /// Chiamata al servizio; `done` è l'avviso dopo una risposta riuscita.
    Call {
        op: Box<Op>,
        done: String,
    },
    /// Chiamata la cui risposta va alla sezione aperta (`purpose`), che
    /// sceglie l'avviso dalla risposta (il nome del backup avviato).
    Reply {
        purpose: crate::ui::app::Purpose,
        op: Box<Op>,
    },
    /// Chiamata che risponde con credenziali SIP da mostrare una volta
    /// (rigenerazione della password).
    Credentials(Box<Op>),
    Service(ServiceAction),
    Quit,
    /// Solo un avviso: l'azione non si può fare (per esempio un trunk con
    /// l'host occupato), c'è soltanto "Chiudi".
    Nothing,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Confirm {
    pub title: String,
    pub lines: Vec<String>,
    /// Etichetta del tasto di conferma ("arresta", "approva"…).
    pub yes: &'static str,
    pub then: Then,
}

/// Esito di un tasto nella conferma.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConfirmEvent {
    None,
    Cancel,
    Yes(Then),
}

impl Confirm {
    pub fn new(
        title: impl Into<String>,
        lines: Vec<String>,
        yes: &'static str,
        then: Then,
    ) -> Self {
        Self {
            title: title.into(),
            lines,
            yes,
            then,
        }
    }

    /// Avviso con il solo "Chiudi".
    pub fn notice(title: impl Into<String>, lines: Vec<String>) -> Self {
        Self::new(title, lines, "", Then::Nothing)
    }

    pub fn handle_key(&self, key: KeyEvent) -> ConfirmEvent {
        let blocked = self.then == Then::Nothing;
        match key.code {
            KeyCode::Esc | KeyCode::Char('n') => ConfirmEvent::Cancel,
            KeyCode::Enter if blocked => ConfirmEvent::Cancel,
            KeyCode::Enter | KeyCode::Char('s') if !blocked => ConfirmEvent::Yes(self.then.clone()),
            _ => ConfirmEvent::None,
        }
    }

    pub fn render(&self, frame: &mut Frame) {
        let mut lines: Vec<Line> = vec![Line::styled(
            self.title.clone(),
            Style::new().add_modifier(Modifier::BOLD),
        )];
        lines.push(Line::raw(""));
        for line in &self.lines {
            lines.push(Line::raw(line.clone()));
        }
        lines.push(Line::raw(""));
        let hints = if self.then == Then::Nothing {
            hint_spans(&[("Invio", "chiudi")])
        } else {
            let mut spans = hint_spans(&[("Invio", self.yes)]);
            spans.push(ratatui::text::Span::raw("  "));
            spans.extend(hint_spans(&[("Esc", "annulla")]));
            spans
        };
        lines.push(Line::from(hints));
        // Righe lunghe vanno a capo: un margine per il testo che si allunga.
        let text_rows: usize = self
            .lines
            .iter()
            .map(|l| l.chars().count() / 60 + 1)
            .sum::<usize>()
            + 5;
        let height = u16::try_from(text_rows)
            .unwrap_or(u16::MAX)
            .saturating_add(2);
        let area = centered(frame.area(), 66, height);
        let inner = popup(frame, area, "Conferma");
        frame.render_widget(wrapped(lines), inner);
    }
}
