//! Servizio fermo o irraggiungibile, e setup mode: avvio (da root), attesa
//! del socket, log dal disco senza login (decisione 7).

use std::time::Instant;

use crossterm::event::{KeyCode, KeyEvent};
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout};
use ratatui::style::{Modifier, Style};
use ratatui::text::Line;
use ratatui::widgets::Paragraph;

use yggdrasil_ui::server::SETUP_REQUIRED;

use crate::service::{ServiceAction, service_command};
use crate::ui::app::{Action, Env, RECONNECT_PERIOD, START_POLL, START_TIMEOUT};
use crate::ui::layout::{KeyHint, error_style, muted_style, render_key_line, wrapped};
use crate::ui::logs::DiskLogs;

pub const START_TIMEOUT_TEXT: &str =
    "Il servizio non risponde dopo 60 secondi dall'avvio: controllare i log (tasto l)";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DownReason {
    /// Socket assente o senza nessuno in ascolto.
    Stopped,
    /// Connessione caduta, con il messaggio del servizio se c'era.
    Lost(Option<String>),
}

#[derive(Debug, Clone)]
pub struct ServiceDown {
    pub reason: DownReason,
    pub error: Option<String>,
    waiting_since: Option<Instant>,
    last_attempt: Instant,
    pub disk: Option<DiskLogs>,
}

/// Esito di un tasto nella schermata.
#[derive(Debug)]
pub enum DownKey {
    Actions(Vec<Action>),
    ConfirmStart,
    Help,
    Quit,
}

/// Comando d'avvio del servizio, come lo si scrive.
pub fn start_command(env: &Env) -> String {
    env.init
        .map(|init| service_command(init, ServiceAction::Start).join(" "))
        .unwrap_or_default()
}

fn can_start(env: &Env) -> bool {
    env.is_root && env.init.is_some()
}

/// Tasti dei log dal disco aperti; `None` se il tasto non è loro.
pub(crate) fn disk_key(disk: &mut Option<DiskLogs>, key: KeyEvent) -> Option<Vec<Action>> {
    let logs = disk.as_mut()?;
    if logs.view.editing() {
        logs.view.handle_key(key);
        return Some(Vec::new());
    }
    match key.code {
        KeyCode::Esc => {
            *disk = None;
            Some(vec![Action::StopFollow])
        }
        KeyCode::Left | KeyCode::Right => Some(
            logs.switch(key.code == KeyCode::Right)
                .map(Action::FollowFile)
                .into_iter()
                .collect(),
        ),
        _ if logs.view.handle_key(key) => Some(Vec::new()),
        _ => None,
    }
}

/// Apre i log dal disco (stesse regole ovunque: il file se leggibile,
/// altrimenti l'invito a `sudo` di [`DiskLogs`]).
pub(crate) fn open_disk(disk: &mut Option<DiskLogs>, env: &Env) -> Vec<Action> {
    let logs = DiskLogs::new(&env.logs, &env.openrc_logs, &env.sudo_command);
    let path = logs.path();
    *disk = Some(logs);
    path.map(Action::FollowFile).into_iter().collect()
}

pub(crate) fn render_disk(frame: &mut Frame, title: &str, disk: &DiskLogs) {
    let [top, body, keys] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Fill(1),
        Constraint::Length(1),
    ])
    .areas(frame.area());
    frame.render_widget(
        Paragraph::new(Line::styled(
            title.to_string(),
            Style::new().add_modifier(Modifier::BOLD),
        )),
        top,
    );
    disk.render(frame, body);
    let right: &[KeyHint] = if disk.view.editing() {
        &[]
    } else {
        &[("q", "esci")]
    };
    render_key_line(frame, keys, &disk.keys(), right);
}

impl ServiceDown {
    pub fn new(reason: DownReason, now: Instant) -> Self {
        Self {
            reason,
            error: None,
            waiting_since: None,
            last_attempt: now,
            disk: None,
        }
    }

    pub fn start_waiting(&mut self, now: Instant) {
        self.waiting_since = Some(now);
        self.error = None;
    }

    /// `true` se è ora di riprovare la connessione: ogni 500 ms dopo
    /// l'avvio (fino a 60 s), altrimenti ogni 2 s.
    pub fn tick(&mut self, now: Instant, connecting: bool) -> bool {
        if let Some(since) = self.waiting_since
            && now.saturating_duration_since(since) >= START_TIMEOUT
        {
            self.waiting_since = None;
            self.error = Some(START_TIMEOUT_TEXT.to_string());
        }
        let period = if self.waiting_since.is_some() {
            START_POLL
        } else {
            RECONNECT_PERIOD
        };
        if connecting || now.saturating_duration_since(self.last_attempt) < period {
            return false;
        }
        self.last_attempt = now;
        true
    }

    pub fn handle_key(&mut self, key: KeyEvent, env: &Env) -> DownKey {
        if let Some(actions) = disk_key(&mut self.disk, key) {
            return DownKey::Actions(actions);
        }
        match key.code {
            KeyCode::Char('a') if can_start(env) && self.waiting_since.is_none() => {
                DownKey::ConfirmStart
            }
            KeyCode::Char('l') if self.disk.is_none() => {
                DownKey::Actions(open_disk(&mut self.disk, env))
            }
            KeyCode::Char('?') => DownKey::Help,
            KeyCode::Char('q') => DownKey::Quit,
            _ => DownKey::Actions(Vec::new()),
        }
    }

    pub fn keys(&self, env: &Env) -> Vec<KeyHint> {
        if let Some(disk) = &self.disk {
            return disk.keys();
        }
        let mut keys = Vec::new();
        if can_start(env) && self.waiting_since.is_none() {
            keys.push(("a", "avvia il servizio"));
        }
        keys.push(("l", "log dal disco"));
        keys
    }

    pub fn render(&self, frame: &mut Frame, env: &Env, now: Instant) {
        let title = match self.reason {
            DownReason::Stopped => "Servizio fermo",
            DownReason::Lost(_) => "Servizio non raggiungibile",
        };
        if let Some(disk) = &self.disk {
            render_disk(frame, title, disk);
            return;
        }
        let mut lines: Vec<Line> = Vec::new();
        match &self.reason {
            DownReason::Stopped => {
                lines.push(Line::styled(
                    "Il servizio Yggdrasil non è in esecuzione.",
                    Style::new().add_modifier(Modifier::BOLD),
                ));
            }
            DownReason::Lost(message) => {
                lines.push(Line::styled(
                    "Servizio non raggiungibile: la connessione si è interrotta.",
                    Style::new().add_modifier(Modifier::BOLD),
                ));
                if let Some(message) = message {
                    lines.push(Line::raw(format!("Messaggio del servizio: {message}")));
                }
                lines.push(Line::raw("Nuovo tentativo ogni 2 secondi."));
            }
        }
        lines.push(Line::raw(""));
        if let Some(since) = self.waiting_since {
            lines.push(Line::raw(format!(
                "In attesa del servizio… ({} s)",
                now.saturating_duration_since(since).as_secs()
            )));
        } else {
            match env.init {
                Some(_) if env.is_root => {
                    lines.push(Line::raw("Premere a per avviarlo, l per i log dal disco."));
                }
                Some(_) => {
                    lines.push(Line::raw(format!(
                        "Per avviarlo: sudo {}",
                        start_command(env)
                    )));
                    lines.push(Line::styled(
                        format!("Oppure rilanciare la TUI come root: {}", env.sudo_command),
                        muted_style(),
                    ));
                }
                None => lines.push(Line::raw(
                    "Gestore dei servizi non riconosciuto (né systemd né OpenRC): avviare yggdrasil a mano.",
                )),
            }
        }
        if let Some(error) = &self.error {
            lines.push(Line::raw(""));
            lines.push(Line::styled(error.clone(), error_style()));
        }
        render_screen(frame, title, lines, &self.keys(env));
    }
}

/// Schermata semplice: titolo, testo, tasti.
pub fn render_screen(frame: &mut Frame, title: &str, lines: Vec<Line>, keys: &[KeyHint]) {
    let [top, body, bottom] = Layout::vertical([
        Constraint::Length(2),
        Constraint::Fill(1),
        Constraint::Length(1),
    ])
    .areas(frame.area());
    frame.render_widget(
        Paragraph::new(Line::styled(
            format!("Yggdrasil PBX ─ {title}"),
            Style::new().add_modifier(Modifier::BOLD),
        )),
        top,
    );
    let [_, text] = Layout::horizontal([Constraint::Length(2), Constraint::Fill(1)]).areas(body);
    frame.render_widget(wrapped(lines), text);
    render_key_line(frame, bottom, keys, &[("q", "esci")]);
}

/// Setup mode: il login non è possibile, solo i log dal disco.
#[derive(Debug, Clone, Default)]
pub struct SetupScreen {
    pub disk: Option<DiskLogs>,
}

impl SetupScreen {
    /// `None`: uscita.
    pub fn handle_key(&mut self, key: KeyEvent, env: &Env) -> Option<Vec<Action>> {
        if let Some(actions) = disk_key(&mut self.disk, key) {
            return Some(actions);
        }
        match key.code {
            KeyCode::Char('l') if self.disk.is_none() => Some(open_disk(&mut self.disk, env)),
            KeyCode::Char('q') => None,
            _ => Some(Vec::new()),
        }
    }

    pub fn render(&self, frame: &mut Frame) {
        if let Some(disk) = &self.disk {
            render_disk(frame, "Setup mode", disk);
            return;
        }
        let lines = vec![
            Line::styled(
                "Il servizio è in modalità setup.",
                Style::new().add_modifier(Modifier::BOLD),
            ),
            Line::raw(SETUP_REQUIRED),
            Line::raw(""),
            Line::raw("Finché il setup non è completo si possono leggere solo i log dal disco."),
        ];
        render_screen(frame, "Setup mode", lines, &[("l", "log dal disco")]);
    }
}
