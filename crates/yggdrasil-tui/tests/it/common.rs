//! Aiuti comuni dei test di schermata della TUI: tasti, ambiente, disegno
//! su `TestBackend`, apertura di una voce del menu, login di prova e lettura
//! delle richieste. Le varianti di dimensione o di ruolo sono parametri.

use std::path::PathBuf;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use serde_json::Value;

use yggdrasil_tui::ui::{Action, App, ConnectOutcome, Env};
use yggdrasil_tui::{Identity, InitSystem, LogPaths, Op, ServiceMode};

/// Preme `code` senza modificatori e restituisce le azioni dell'app.
pub fn press(app: &mut App, code: KeyCode) -> Vec<Action> {
    app.handle_key(KeyEvent::new(code, KeyModifiers::NONE))
}

/// Digita `text` un carattere alla volta.
pub fn type_text(app: &mut App, text: &str) {
    for c in text.chars() {
        press(app, KeyCode::Char(c));
    }
}

/// Ambiente di prova: systemd, `root` dice se il processo è root.
pub fn env(root: bool) -> Env {
    Env {
        is_root: root,
        init: Some(InitSystem::Systemd),
        logs: LogPaths {
            yggdrasil: PathBuf::from("/var/log/yggdrasil/yggdrasil.log"),
            asterisk: PathBuf::from("/var/log/yggdrasil/asterisk.log"),
        },
        openrc_logs: Vec::new(),
        sudo_command: "sudo yggdrasil tui".to_string(),
    }
}

/// Schermata dell'app su un terminale `width`×`height`, una riga per riga.
pub fn draw(app: &App, width: u16, height: u16) -> String {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).expect("terminale");
    terminal.draw(|frame| app.render(frame)).expect("disegno");
    let buffer = terminal.backend().buffer();
    let mut out = String::new();
    for y in 0..buffer.area.height {
        for x in 0..buffer.area.width {
            out.push_str(buffer[(x, y)].symbol());
        }
        out.push('\n');
    }
    out
}

/// [`draw`] a 80×24.
pub fn screen(app: &App) -> String {
    draw(app, 80, 24)
}

/// Seleziona la voce `label` del menu, la apre e passa il fuoco al
/// contenuto; restituisce le azioni dell'apertura.
pub fn open(app: &mut App, label: &str) -> Vec<Action> {
    let index = app
        .menu_labels()
        .iter()
        .position(|l| *l == label)
        .expect("voce nel menu");
    for _ in 0..index {
        press(app, KeyCode::Down);
    }
    let actions = press(app, KeyCode::Enter);
    press(app, KeyCode::Tab);
    actions
}

/// App connessa in modo normale e con l'accesso di `identity`, ambiente root.
pub fn login(identity: Identity) -> App {
    let mut app = App::new(env(true));
    app.start();
    app.on_connect(ConnectOutcome::Connected(ServiceMode::Normal));
    app.on_login(Ok(identity));
    app
}

pub fn to_json<T: serde::Serialize>(value: &T) -> Value {
    serde_json::to_value(value).expect("json")
}

/// Le operazioni delle sole azioni `Call`.
pub fn ops(actions: &[Action]) -> Vec<Op> {
    actions
        .iter()
        .filter_map(|action| match action {
            Action::Call { op, .. } => Some(op.clone()),
            _ => None,
        })
        .collect()
}
