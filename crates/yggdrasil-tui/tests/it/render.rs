//! Schermate della TUI disegnate con `TestBackend`, senza socket: i test
//! guidano `App` con tasti, risposte ed eventi e leggono il buffer.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::Terminal;
use ratatui::backend::TestBackend;

use yggdrasil_tui::ui::{Action, App, ConnectOutcome, Env, Field, Form, Purpose, TOO_SMALL};
use yggdrasil_tui::{
    ClientError, Identity, InitSystem, LogKind, LogPaths, LoginFailure, ManageError, Op,
    Permissions, ServerMsg, ServiceAction, ServiceMode,
};
use yggdrasil_ui::server::{
    AccessLevel, AsteriskState, AsteriskStatus, CallRow, CallsSnapshot, EndpointKind, IpApproval,
    MAX_REASON_CHARS, PlatformTrunkRow, PlatformTrunkTarget, SESSION_MISSING, SystemStatus,
};

fn env(root: bool) -> Env {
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

fn draw(app: &App, width: u16, height: u16) -> String {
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

fn screen(app: &App) -> String {
    draw(app, 80, 24)
}

fn key(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

fn press(app: &mut App, code: KeyCode) -> Vec<Action> {
    app.handle_key(key(code))
}

fn type_text(app: &mut App, text: &str) {
    for c in text.chars() {
        app.handle_key(key(KeyCode::Char(c)));
    }
}

fn connected(root: bool) -> App {
    let mut app = App::new(env(root));
    assert_eq!(app.start(), vec![Action::Connect]);
    app.on_connect(ConnectOutcome::Connected(ServiceMode::Normal));
    app
}

fn platform() -> App {
    let mut app = connected(true);
    app.on_login(Ok(Identity::Platform {
        username: "admin".into(),
    }));
    app
}

fn tenant(permissions: Permissions) -> App {
    let mut app = connected(false);
    app.on_login(Ok(Identity::Tenant {
        must_change_password: false,
        tenant: "acme".into(),
        username: "mario".into(),
        permissions,
    }));
    app
}

fn status(state: AsteriskState) -> serde_json::Value {
    serde_json::to_value(SystemStatus {
        asterisk: AsteriskStatus {
            state,
            restarts: 0,
            last_restart_unix: None,
            last_health_ok: Some(true),
            reloads: 0,
            last_reload: None,
        },
        mongo_ok: true,
    })
    .expect("json")
}

fn call(caller: &str) -> CallRow {
    CallRow {
        channel_id: format!("id-{caller}"),
        channel: format!("PJSIP/acme-100-{caller}"),
        endpoint: "acme-100".into(),
        endpoint_kind: EndpointKind::Extension,
        tenant: Some("acme".into()),
        caller: caller.into(),
        connected: "200".into(),
        state: "Up".into(),
        since_unix: 1_000,
    }
}

fn snapshot(available: bool, calls: Vec<CallRow>) -> serde_json::Value {
    serde_json::to_value(CallsSnapshot {
        available,
        now_unix: 1_065,
        calls,
    })
    .expect("json")
}

/// Apre la voce `label` del menu scendendo con ↓ dalla prima.
fn open_section(app: &mut App, label: &str) -> Vec<Action> {
    let index = app
        .menu_labels()
        .iter()
        .position(|l| *l == label)
        .expect("voce nel menu");
    for _ in 0..index {
        press(app, KeyCode::Down);
    }
    press(app, KeyCode::Enter)
}

#[test]
fn platform_shell_80x24_has_every_section_and_the_status_bar() {
    let mut app = platform();
    app.on_reply(Purpose::SystemStatus, Ok(status(AsteriskState::Running)));
    let out = screen(&app);
    for label in [
        "Stato",
        "Chiamate",
        "Trunk IP",
        "Log Asterisk",
        "Log Yggdrasil",
    ] {
        assert!(out.contains(label), "manca {label}:\n{out}");
    }
    assert!(out.contains("piattaforma (admin)"), "{out}");
    assert!(out.contains("Asterisk ● In esecuzione"), "{out}");
    assert!(out.contains("MongoDB ● Raggiungibile"), "{out}");
    assert!(out.contains("? aiuto"), "{out}");
    assert!(out.contains("q esci"), "{out}");
    assert!(!out.contains(TOO_SMALL));
}

#[test]
fn platform_menu_has_no_cdr() {
    let app = platform();
    assert!(
        !app.menu_labels().contains(&"CDR"),
        "{:?}",
        app.menu_labels()
    );
    assert!(!screen(&app).contains("CDR"));
}

#[test]
fn platform_status_section_loads_status_and_counts() {
    let mut app = connected(true);
    let actions = app.on_login(Ok(Identity::Platform {
        username: "admin".into(),
    }));
    assert!(actions.contains(&Action::Call {
        purpose: Purpose::SystemStatus,
        op: Op::PlatformSystemStatus,
    }));
    assert!(actions.contains(&Action::Call {
        purpose: Purpose::DashboardCounts,
        op: Op::PlatformDashboardCounts,
    }));
}

#[test]
fn tenant_shell_shows_only_the_permitted_sections() {
    let app = tenant(Permissions {
        stato: AccessLevel::Lettura,
        ..Permissions::default()
    });
    assert_eq!(
        app.menu_labels(),
        vec!["Stato", "I miei token", "Cambia password"]
    );
    let out = screen(&app);
    assert!(out.contains("acme (mario)"), "{out}");
    assert!(out.contains("Stato"));
    assert!(!out.contains("Chiamate"), "{out}");
    assert!(!out.contains("Trunk IP"), "{out}");
    assert!(!out.contains("Log Asterisk"), "{out}");

    let app = tenant(Permissions {
        active_calls: AccessLevel::Elenco,
        ..Permissions::default()
    });
    assert_eq!(
        app.menu_labels(),
        vec!["Chiamate", "I miei token", "Cambia password"]
    );
}

#[test]
fn tiny_terminal_shows_the_minimum_size_without_panicking() {
    let app = platform();
    let out = draw(&app, 40, 10);
    assert!(out.contains(TOO_SMALL), "{out}");
    let down = App::new(env(false));
    let out = draw(&down, 79, 24);
    assert!(out.contains("Terminale troppo piccolo"), "{out}");
    // Misure degeneri: nessun panico.
    draw(&app, 1, 1);
    draw(&app, 80, 1);
}

#[test]
fn service_down_as_root_offers_start_then_waits_for_the_socket() {
    let mut app = App::new(env(true));
    app.start();
    app.on_connect(ConnectOutcome::ServiceDown);
    let out = screen(&app);
    assert!(out.contains("non è in esecuzione"), "{out}");
    assert!(out.contains("avvia il servizio"), "{out}");
    assert!(!out.contains("sudo systemctl"), "{out}");

    assert!(press(&mut app, KeyCode::Char('a')).is_empty());
    assert!(screen(&app).contains("Avviare il servizio Yggdrasil?"));
    assert_eq!(
        press(&mut app, KeyCode::Enter),
        vec![Action::Service(ServiceAction::Start)]
    );
    let start = Instant::now();
    app.on_tick(start);
    app.on_service(ServiceAction::Start, Ok(()));
    assert!(screen(&app).contains("In attesa del servizio"));
    assert_eq!(
        app.on_tick(start + Duration::from_millis(500)),
        vec![Action::Connect]
    );
    // Connessione in corso: nessun secondo tentativo sovrapposto.
    assert!(app.on_tick(start + Duration::from_millis(1000)).is_empty());
    app.on_connect(ConnectOutcome::ServiceDown);
    assert_eq!(
        app.on_tick(start + Duration::from_millis(1500)),
        vec![Action::Connect]
    );
    app.on_connect(ConnectOutcome::ServiceDown);
    app.on_tick(start + Duration::from_secs(61));
    assert!(screen(&app).contains("non risponde dopo 60 secondi"));
}

#[test]
fn service_down_without_root_shows_the_sudo_command() {
    let mut app = App::new(env(false));
    app.start();
    app.on_connect(ConnectOutcome::ServiceDown);
    let out = screen(&app);
    assert!(out.contains("sudo systemctl start yggdrasil"), "{out}");
    assert!(!out.contains("avvia il servizio"), "{out}");
    assert!(press(&mut app, KeyCode::Char('a')).is_empty());
    assert!(!screen(&app).contains("Avviare il servizio"));
}

#[test]
fn service_down_reads_logs_from_disk() {
    let dir = tempfile::tempdir().expect("dir");
    let mut env = env(false);
    env.logs.yggdrasil = dir.path().join("yggdrasil.log");
    env.openrc_logs = vec![dir.path().join("openrc.err.log")];
    let mut app = App::new(env.clone());
    app.start();
    app.on_connect(ConnectOutcome::ServiceDown);
    let actions = press(&mut app, KeyCode::Char('l'));
    assert_eq!(
        actions,
        vec![Action::FollowFile(env.logs.yggdrasil.clone())]
    );
    app.on_file(Ok(yggdrasil_tui::LogChunk::Lines {
        lines: vec!["avvio fallito: porta occupata".into()],
        reset: true,
    }));
    let out = screen(&app);
    assert!(out.contains("avvio fallito: porta occupata"), "{out}");
    assert!(out.contains("openrc.err.log"), "{out}");
    assert_eq!(
        press(&mut app, KeyCode::Right),
        vec![Action::FollowFile(env.logs.asterisk.clone())]
    );
    app.on_file(Ok(yggdrasil_tui::LogChunk::Missing));
    assert!(screen(&app).contains("Log non ancora presente"));
    assert_eq!(press(&mut app, KeyCode::Esc), vec![Action::StopFollow]);
}

#[test]
fn login_masks_the_password_and_shows_the_error() {
    let mut app = connected(false);
    let out = screen(&app);
    assert!(out.contains("Tenant"), "{out}");
    assert!(out.contains("Utente"), "{out}");
    assert!(out.contains("Password"), "{out}");
    press(&mut app, KeyCode::Tab);
    type_text(&mut app, "admin");
    press(&mut app, KeyCode::Tab);
    type_text(&mut app, "segreta");
    let out = screen(&app);
    assert!(!out.contains("segreta"), "{out}");
    assert!(out.contains("•••••••"), "{out}");
    let actions = press(&mut app, KeyCode::Enter);
    assert_eq!(
        actions,
        vec![Action::Login {
            tenant: None,
            username: "admin".into(),
            password: "segreta".into(),
        }]
    );
    assert!(!format!("{actions:?}").contains("segreta"));
    app.on_login(Err(LoginFailure::Rejected(
        "Nome utente o password non validi".into(),
    )));
    let out = screen(&app);
    assert!(out.contains("Nome utente o password non validi"), "{out}");
    assert!(!out.contains("•••••••"), "password non svuotata:\n{out}");
}

/// Login senza risposta entro 10 s: la TUI chiude la connessione e si
/// riconnette, così una risposta tardiva (con un'identità che nessuno
/// aspetta più) non viene mai letta. Torna al login con il messaggio e i
/// campi già scritti, password esclusa.
#[test]
fn login_timeout_drops_the_connection_and_reconnects() {
    let mut app = connected(false);
    type_text(&mut app, "acme");
    press(&mut app, KeyCode::Tab);
    type_text(&mut app, "mario");
    press(&mut app, KeyCode::Tab);
    type_text(&mut app, "segreta");
    assert!(matches!(
        press(&mut app, KeyCode::Enter).as_slice(),
        [Action::Login { .. }]
    ));
    let actions = app.on_login(Err(LoginFailure::Timeout));
    assert_eq!(actions, vec![Action::Disconnect, Action::Connect]);
    // Una risposta che arrivasse comunque prima della nuova connessione
    // non porta dentro.
    assert!(
        app.on_login(Ok(Identity::Platform {
            username: "root".into(),
        }))
        .is_empty()
    );
    assert!(app.menu_labels().is_empty());
    app.on_connect(ConnectOutcome::Connected(ServiceMode::Normal));
    let out = screen(&app);
    assert!(
        out.contains(yggdrasil_ui::server::SERVICE_UNAVAILABLE),
        "{out}"
    );
    assert!(out.contains("acme") && out.contains("mario"), "{out}");
    assert!(!out.contains("•••"), "password non svuotata:\n{out}");
    // Il nuovo invio parte sulla nuova connessione.
    press(&mut app, KeyCode::Char('x'));
    assert!(matches!(
        press(&mut app, KeyCode::Enter).as_slice(),
        [Action::Login { .. }]
    ));
}

fn ctrl(c: char) -> KeyEvent {
    KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL)
}

/// Servizio acceso ma login impossibile (MongoDB irraggiungibile): dal
/// login si aprono i log dal disco (decisione 7) con un tasto non testuale,
/// mostrato nella barra dei tasti; Esc torna al modulo.
#[test]
fn login_opens_the_disk_logs_with_ctrl_l() {
    let dir = tempfile::tempdir().expect("dir");
    let mut env = env(true);
    env.logs.yggdrasil = dir.path().join("yggdrasil.log");
    let mut app = App::new(env.clone());
    app.start();
    app.on_connect(ConnectOutcome::Connected(ServiceMode::Normal));
    let out = screen(&app);
    assert!(out.contains("Ctrl+L log dal disco"), "{out}");

    // Una "l" scritta nel modulo resta testo.
    type_text(&mut app, "l");
    assert!(!screen(&app).contains("Log non ancora presente"));

    let actions = app.handle_key(ctrl('l'));
    assert_eq!(
        actions,
        vec![Action::FollowFile(env.logs.yggdrasil.clone())]
    );
    app.on_file(Ok(yggdrasil_tui::LogChunk::Lines {
        lines: vec!["MongoDB irraggiungibile: timeout".into()],
        reset: true,
    }));
    let out = screen(&app);
    assert!(out.contains("MongoDB irraggiungibile: timeout"), "{out}");
    assert!(!out.contains("Password"), "{out}");
    assert_eq!(
        press(&mut app, KeyCode::Right),
        vec![Action::FollowFile(env.logs.asterisk.clone())]
    );
    assert_eq!(press(&mut app, KeyCode::Esc), vec![Action::StopFollow]);
    let out = screen(&app);
    assert!(out.contains("Password"), "{out}");
    assert!(out.contains("Ctrl+L log dal disco"), "{out}");
}

/// Log dal disco non leggibili dal login: lo stesso invito a `sudo` della
/// schermata del servizio fermo.
#[test]
fn login_disk_logs_unreadable_suggest_sudo() {
    let mut app = connected(false);
    assert!(matches!(
        app.handle_key(ctrl('l')).as_slice(),
        [Action::FollowFile(_)]
    ));
    app.on_file(Err(std::io::Error::from(
        std::io::ErrorKind::PermissionDenied,
    )));
    let out = flat(&app);
    assert!(
        out.contains("Permesso negato: rilanciare con sudo yggdrasil tui"),
        "{out}"
    );
}

/// Login riuscito con i log dal disco aperti: si smette di seguire il file.
#[test]
fn login_success_stops_following_the_disk_log() {
    let mut app = connected(true);
    type_text(&mut app, "");
    press(&mut app, KeyCode::Tab);
    type_text(&mut app, "admin");
    press(&mut app, KeyCode::Tab);
    type_text(&mut app, "pw");
    assert!(matches!(
        press(&mut app, KeyCode::Enter).as_slice(),
        [Action::Login { .. }]
    ));
    assert!(matches!(
        app.handle_key(ctrl('l')).as_slice(),
        [Action::FollowFile(_)]
    ));
    let actions = app.on_login(Ok(Identity::Platform {
        username: "admin".into(),
    }));
    assert_eq!(actions.first(), Some(&Action::StopFollow), "{actions:?}");
    assert!(!app.menu_labels().is_empty());
}

#[test]
fn setup_mode_shows_the_setup_message_and_disk_logs_only() {
    let mut app = App::new(env(true));
    app.start();
    app.on_connect(ConnectOutcome::Connected(ServiceMode::Setup));
    let out = screen(&app);
    assert!(out.contains(yggdrasil_ui::server::SETUP_REQUIRED), "{out}");
    assert!(!out.contains("Password"), "{out}");
    assert!(matches!(
        press(&mut app, KeyCode::Char('l')).as_slice(),
        [Action::FollowFile(_)]
    ));
}

#[test]
fn stopping_asterisk_asks_confirmation_with_the_active_calls() {
    let mut app = platform();
    let actions = press(&mut app, KeyCode::Char('s'));
    assert_eq!(
        actions,
        vec![Action::Call {
            purpose: Purpose::StopCount,
            op: Op::PlatformActiveCalls,
        }]
    );
    app.on_reply(
        Purpose::StopCount,
        Ok(snapshot(true, vec![call("301"), call("302"), call("303")])),
    );
    let out = screen(&app);
    assert!(out.contains("Arrestare Asterisk?"), "{out}");
    assert!(
        out.contains("Chiamate attive che verranno interrotte: 3"),
        "{out}"
    );
    assert_eq!(
        command_op(&press(&mut app, KeyCode::Enter)).1,
        Op::AsteriskStop
    );
    assert!(!screen(&app).contains("Arrestare Asterisk?"));
}

#[test]
fn service_stop_key_only_for_root_platform() {
    let mut app = platform();
    assert!(screen(&app).contains("S arresta servizio"));
    press(&mut app, KeyCode::Char('S'));
    assert!(screen(&app).contains("Arrestare il servizio Yggdrasil?"));
    assert_eq!(
        press(&mut app, KeyCode::Enter),
        vec![Action::Service(ServiceAction::Stop)]
    );
    let actions = app.on_service(ServiceAction::Stop, Ok(()));
    assert!(actions.contains(&Action::Disconnect));
    assert!(screen(&app).contains("non è in esecuzione"));

    let mut app = connected(false);
    app.on_login(Ok(Identity::Platform {
        username: "admin".into(),
    }));
    assert!(!screen(&app).contains("arresta servizio"));
    assert!(press(&mut app, KeyCode::Char('S')).is_empty());
}

#[test]
fn calls_unavailable_when_ari_is_down() {
    let mut app = platform();
    let actions = open_section(&mut app, "Chiamate");
    assert!(actions.contains(&Action::Call {
        purpose: Purpose::Calls,
        op: Op::PlatformActiveCalls,
    }));
    app.on_reply(Purpose::Calls, Ok(snapshot(false, Vec::new())));
    assert!(screen(&app).contains("Chiamate attive non disponibili"));

    // Aggiornamento ogni 2 s, mai due richieste insieme.
    let now = Instant::now();
    let poll = Action::Call {
        purpose: Purpose::Calls,
        op: Op::PlatformActiveCalls,
    };
    assert!(app.on_tick(now + Duration::from_secs(3)).contains(&poll));
    assert!(!app.on_tick(now + Duration::from_secs(6)).contains(&poll));
    app.on_reply(
        Purpose::Calls,
        Err(ClientError::Manage(ManageError::general(
            yggdrasil_ui::server::ACCESS_DENIED,
        ))),
    );
    assert!(screen(&app).contains("Accesso negato"));
    assert!(!app.on_tick(now + Duration::from_secs(20)).contains(&poll));
}

#[test]
fn calls_table_shows_state_and_duration() {
    let mut app = platform();
    open_section(&mut app, "Chiamate");
    app.on_reply(Purpose::Calls, Ok(snapshot(true, vec![call("3331234")])));
    let out = screen(&app);
    assert!(out.contains("3331234"), "{out}");
    assert!(out.contains("In conversazione"), "{out}");
    assert!(out.contains("1:05"), "{out}");
    assert!(out.contains("Interno acme-100"), "{out}");
}

fn log_lines(lines: &[&str]) -> ServerMsg {
    ServerMsg::LogLines {
        kind: LogKind::Asterisk,
        lines: lines.iter().map(|l| (*l).to_string()).collect(),
        reset: false,
    }
}

#[test]
fn log_follows_with_pause_and_filter() {
    let mut app = platform();
    let actions = open_section(&mut app, "Log Asterisk");
    assert!(actions.contains(&Action::Subscribe(LogKind::Asterisk)));
    app.on_event(log_lines(&["riga alfa", "errore beta", "riga gamma"]));
    let out = screen(&app);
    assert!(
        out.contains("riga alfa") && out.contains("errore beta"),
        "{out}"
    );

    press(&mut app, KeyCode::Char('/'));
    type_text(&mut app, "errore");
    press(&mut app, KeyCode::Enter);
    let out = screen(&app);
    assert!(out.contains("errore beta"), "{out}");
    assert!(!out.contains("riga alfa"), "{out}");
    press(&mut app, KeyCode::Char('/'));
    press(&mut app, KeyCode::Esc);
    assert!(screen(&app).contains("riga alfa"));

    press(&mut app, KeyCode::Char('p'));
    app.on_event(log_lines(&["riga nuova"]));
    let out = screen(&app);
    assert!(out.contains("IN PAUSA"), "{out}");
    assert!(!out.contains("riga nuova"), "{out}");
    press(&mut app, KeyCode::Char('p'));
    assert!(screen(&app).contains("riga nuova"));

    // Cambiando sezione si smette di seguire il log.
    press(&mut app, KeyCode::Up);
    let actions = press(&mut app, KeyCode::Enter);
    assert!(actions.contains(&Action::Unsubscribe(LogKind::Asterisk)));
}

#[test]
fn log_buffer_keeps_the_last_5000_lines() {
    let mut app = platform();
    open_section(&mut app, "Log Asterisk");
    let lines: Vec<String> = (0..6000).map(|i| format!("riga {i:05}")).collect();
    app.on_event(ServerMsg::LogLines {
        kind: LogKind::Asterisk,
        lines,
        reset: true,
    });
    assert_eq!(app.log_len(), Some(5000));
    assert!(screen(&app).contains("riga 05999"));
}

#[test]
fn session_missing_returns_to_login_without_old_data() {
    let mut app = platform();
    open_section(&mut app, "Chiamate");
    app.on_reply(Purpose::Calls, Ok(snapshot(true, vec![call("3331234")])));
    assert!(screen(&app).contains("3331234"));
    app.on_reply(
        Purpose::Calls,
        Err(ClientError::Manage(ManageError::general(SESSION_MISSING))),
    );
    let out = screen(&app);
    assert!(out.contains(SESSION_MISSING), "{out}");
    assert!(out.contains("Utente"), "{out}");
    assert!(!out.contains("3331234"), "{out}");
    // Una risposta tardiva non riporta i dati.
    app.on_reply(Purpose::Calls, Ok(snapshot(true, vec![call("3331234")])));
    assert!(!screen(&app).contains("3331234"));
}

#[test]
fn disconnected_shows_unreachable_and_retries_every_2_seconds() {
    let mut app = platform();
    let actions = app.on_reply(Purpose::SystemStatus, Err(ClientError::Disconnected));
    assert!(actions.contains(&Action::Disconnect));
    let out = screen(&app);
    assert!(out.contains("Servizio non raggiungibile"), "{out}");
    let now = Instant::now();
    assert_eq!(
        app.on_tick(now + Duration::from_secs(2)),
        vec![Action::Connect]
    );
    app.on_connect(ConnectOutcome::ServiceDown);
    assert!(app.on_tick(now + Duration::from_secs(3)).is_empty());
    assert_eq!(
        app.on_tick(now + Duration::from_secs(4)),
        vec![Action::Connect]
    );
    app.on_connect(ConnectOutcome::Connected(ServiceMode::Normal));
    assert!(screen(&app).contains("Password"));
}

#[test]
fn closed_event_channel_is_a_lost_connection() {
    let mut app = platform();
    let actions = app.on_connection_lost();
    assert!(actions.contains(&Action::Disconnect));
    assert!(screen(&app).contains("Servizio non raggiungibile"));
}

#[test]
fn quit_keys() {
    let mut app = platform();
    assert_eq!(
        press(&mut app, KeyCode::Char('q')),
        vec![Action::Logout, Action::Quit]
    );
    let mut app = connected(false);
    // Nel login `q` è una lettera.
    assert!(press(&mut app, KeyCode::Char('q')).is_empty());
    assert_eq!(
        app.handle_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL)),
        vec![Action::Quit]
    );
}

#[test]
fn help_overlay() {
    let mut app = platform();
    press(&mut app, KeyCode::Char('?'));
    let out = screen(&app);
    assert!(out.contains("Aiuto"), "{out}");
    press(&mut app, KeyCode::Esc);
    assert!(!screen(&app).contains("Aiuto"));
}

fn sample_form() -> Form {
    Form::new(
        "Nuovo interno",
        vec![
            Field::text("number", "Numero"),
            Field::text("display_name", "Nome"),
            Field::password("password", "Password"),
        ],
    )
}

#[test]
fn form_apply_error_on_a_known_field() {
    let mut form = sample_form();
    form.apply_error(&ManageError::at("number", "Numero non valido"));
    assert_eq!(
        form.field("number").and_then(|f| f.error.as_deref()),
        Some("Numero non valido")
    );
    assert_eq!(form.error(), None);
    let mut terminal = Terminal::new(TestBackend::new(80, 24)).expect("terminale");
    terminal
        .draw(|frame| form.render(frame, frame.area()))
        .expect("disegno");
    let buffer = terminal.backend().buffer();
    let text: String = buffer.content().iter().map(|c| c.symbol()).collect();
    assert!(text.contains("Numero non valido"), "{text}");
}

#[test]
fn form_apply_error_on_an_unknown_or_missing_field_goes_on_top() {
    let mut form = sample_form();
    form.apply_error(&ManageError::at("nonesiste", "Valore non valido"));
    assert_eq!(form.error(), Some("Valore non valido"));
    assert!(form.fields().iter().all(|f| f.error.is_none()));
    form.apply_error(&ManageError::general("Servizio non disponibile, riprovare"));
    assert_eq!(form.error(), Some("Servizio non disponibile, riprovare"));
}

#[test]
fn form_password_is_masked_and_typing_marks_it_dirty() {
    let mut form = sample_form();
    assert!(!form.is_dirty());
    form.handle_key(key(KeyCode::Char('1')));
    assert!(form.is_dirty());
    assert_eq!(form.value("number"), "1");
    form.handle_key(key(KeyCode::Tab));
    form.handle_key(key(KeyCode::Tab));
    form.handle_key(key(KeyCode::Char('x')));
    form.handle_key(key(KeyCode::Char('y')));
    let mut terminal = Terminal::new(TestBackend::new(80, 24)).expect("terminale");
    terminal
        .draw(|frame| form.render(frame, frame.area()))
        .expect("disegno");
    let text: String = terminal
        .backend()
        .buffer()
        .content()
        .iter()
        .map(|c| c.symbol())
        .collect();
    assert!(text.contains("••"), "{text}");
    assert!(!text.contains("xy"), "{text}");
}

fn trunk_row(name: &str, approval: IpApproval) -> PlatformTrunkRow {
    PlatformTrunkRow {
        tenant: "acme".into(),
        name: name.into(),
        display_name: "Provider".into(),
        host: "10.0.0.1".into(),
        port: 5060,
        approval,
        reason: None,
        created_unix: 1_790_000_000,
        holders: Vec::new(),
    }
}

fn trunk_target(name: &str) -> PlatformTrunkTarget {
    PlatformTrunkTarget {
        tenant: "acme".into(),
        name: name.into(),
        host: "10.0.0.1".into(),
        port: "5060".into(),
    }
}

#[test]
fn platform_trunks_approve_and_reject_with_reason() {
    let mut app = platform();
    let actions = open_section(&mut app, "Trunk IP");
    assert!(actions.contains(&Action::Call {
        purpose: Purpose::PlatformTrunks,
        op: Op::PlatformIpTrunks,
    }));
    app.on_reply(
        Purpose::PlatformTrunks,
        Ok(serde_json::to_value(vec![
            trunk_row("sede", IpApproval::Pending),
            trunk_row("voip", IpApproval::Approved),
        ])
        .expect("json")),
    );
    let out = screen(&app);
    assert!(out.contains("Richieste in attesa (1)"), "{out}");
    assert!(out.contains("acme/sede"), "{out}");

    // Approva: conferma, poi il comando.
    press(&mut app, KeyCode::Char('a'));
    assert!(screen(&app).contains("Approvare il trunk sede di acme?"));
    let (purpose, op) = command_op(&press(&mut app, KeyCode::Enter));
    assert_eq!(
        op,
        Op::PlatformTrunkApprove {
            target: trunk_target("sede"),
        }
    );
    let actions = app.on_reply(purpose, Ok(serde_json::Value::Null));
    assert!(actions.is_empty());
    assert!(screen(&app).contains("✓ Trunk sede di acme approvato"));
    let now = app.now;
    assert!(app.on_tick(now).contains(&Action::Call {
        purpose: Purpose::PlatformTrunks,
        op: Op::PlatformIpTrunks,
    }));

    // Rifiuta: modulo con il motivo; l'errore resta accanto al campo.
    press(&mut app, KeyCode::Char('r'));
    let out = screen(&app);
    assert!(out.contains("┌ Rifiutare il trunk sede di acme?"), "{out}");
    assert!(!out.contains("Conferma"), "{out}");
    type_text(&mut app, "non è del provider");
    // `q` nel campo è una lettera; Ctrl+C con modifiche non salvate chiede conferma.
    assert!(press(&mut app, KeyCode::Char('q')).is_empty());
    assert!(
        app.handle_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL))
            .is_empty()
    );
    assert!(screen(&app).contains("Uscire dalla TUI?"));
    press(&mut app, KeyCode::Esc);
    press(&mut app, KeyCode::Backspace);
    assert_eq!(
        press(&mut app, KeyCode::Enter),
        vec![Action::Call {
            purpose: Purpose::Submit,
            op: Op::PlatformTrunkReject {
                target: trunk_target("sede"),
                reason: "non è del provider".into(),
            },
        }]
    );
    app.on_reply(
        Purpose::Submit,
        Err(ClientError::Manage(ManageError::at(
            "reason",
            "Il motivo supera i 500 caratteri",
        ))),
    );
    let out = screen(&app);
    assert!(out.contains("Il motivo supera i 500 caratteri"), "{out}");
    assert!(out.contains("Rifiutare il trunk"), "{out}");
    press(&mut app, KeyCode::Enter);
    app.on_reply(Purpose::Submit, Ok(serde_json::Value::Null));
    let out = screen(&app);
    assert!(!out.contains("Rifiutare il trunk"), "{out}");
    assert!(out.contains("Trunk sede di acme rifiutato"), "{out}");
}

#[test]
fn reject_reason_is_capped_at_max_reason_chars() {
    let mut app = platform();
    open_section(&mut app, "Trunk IP");
    app.on_reply(
        Purpose::PlatformTrunks,
        Ok(serde_json::to_value(vec![trunk_row("sede", IpApproval::Pending)]).expect("json")),
    );
    press(&mut app, KeyCode::Char('r'));
    type_text(&mut app, &"x".repeat(MAX_REASON_CHARS + 20));
    let actions = press(&mut app, KeyCode::Enter);
    match actions.as_slice() {
        [
            Action::Call {
                op: Op::PlatformTrunkReject { reason, .. },
                ..
            },
        ] => assert_eq!(reason.chars().count(), MAX_REASON_CHARS),
        other => panic!("azioni inattese: {other:?}"),
    }
}

/// Il comando confermato: `(purpose, op)` dell'unica azione.
fn command_op(actions: &[Action]) -> (Purpose, Op) {
    match actions {
        [
            Action::Call {
                purpose: purpose @ Purpose::Command(_),
                op,
            },
        ] => (*purpose, op.clone()),
        other => panic!("atteso un comando, ottenuto {other:?}"),
    }
}

#[test]
fn timeout_keeps_the_session_and_shows_a_notice() {
    let mut app = platform();
    open_section(&mut app, "Chiamate");
    let actions = app.on_reply(Purpose::Calls, Err(ClientError::Timeout));
    assert!(!actions.contains(&Action::Disconnect), "{actions:?}");
    let out = screen(&app);
    assert!(
        out.contains("Errore: Servizio non disponibile, riprovare"),
        "{out}"
    );
    assert!(out.contains("Log Asterisk"), "ancora nel guscio:\n{out}");
    let poll = Action::Call {
        purpose: Purpose::Calls,
        op: Op::PlatformActiveCalls,
    };
    let now = app.now;
    assert!(app.on_tick(now + Duration::from_secs(3)).contains(&poll));
}

#[test]
fn status_timeout_renders_not_available() {
    let mut app = platform();
    app.on_reply(Purpose::SystemStatus, Ok(status(AsteriskState::Running)));
    assert!(screen(&app).contains("Asterisk ● In esecuzione"));
    app.on_reply(Purpose::SystemStatus, Err(ClientError::Timeout));
    let out = screen(&app);
    assert!(out.contains("Stato non disponibile"), "{out}");
    assert!(
        !out.contains("In esecuzione"),
        "stato vecchio a video:\n{out}"
    );
    assert!(out.contains("Log Asterisk"), "{out}");
}

#[test]
fn concurrent_commands_keep_their_own_notice() {
    let mut app = platform();
    press(&mut app, KeyCode::Char('a'));
    let (start, _) = command_op(&press(&mut app, KeyCode::Enter));
    press(&mut app, KeyCode::Char('s'));
    app.on_reply(Purpose::StopCount, Ok(snapshot(true, Vec::new())));
    let (stop, _) = command_op(&press(&mut app, KeyCode::Enter));
    assert_ne!(start, stop);
    app.on_reply(stop, Ok(serde_json::Value::Null));
    assert!(screen(&app).contains("✓ Arresto di Asterisk richiesto"));
    app.on_reply(start, Ok(serde_json::Value::Null));
    assert!(screen(&app).contains("✓ Avvio di Asterisk richiesto"));
}

#[test]
fn stop_key_ignored_while_the_count_is_in_flight() {
    let mut app = platform();
    assert_eq!(press(&mut app, KeyCode::Char('s')).len(), 1);
    assert!(press(&mut app, KeyCode::Char('s')).is_empty());
    app.on_reply(Purpose::StopCount, Err(ClientError::Timeout));
    assert_eq!(press(&mut app, KeyCode::Char('s')).len(), 1);
}

#[test]
fn submit_reply_reaches_the_form_under_a_quit_confirm() {
    let mut app = platform();
    open_section(&mut app, "Trunk IP");
    app.on_reply(
        Purpose::PlatformTrunks,
        Ok(serde_json::to_value(vec![trunk_row("sede", IpApproval::Pending)]).expect("json")),
    );
    press(&mut app, KeyCode::Char('r'));
    type_text(&mut app, "ab");
    assert_eq!(press(&mut app, KeyCode::Enter).len(), 1);
    app.handle_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL));
    assert!(screen(&app).contains("Uscire dalla TUI?"));
    app.on_reply(
        Purpose::Submit,
        Err(ClientError::Manage(ManageError::at(
            "reason",
            "Motivo non valido",
        ))),
    );
    press(&mut app, KeyCode::Esc);
    let out = screen(&app);
    assert!(out.contains("Motivo non valido"), "{out}");
    // Il modulo non è più in attesa: si può correggere e reinviare.
    press(&mut app, KeyCode::Backspace);
    assert_eq!(press(&mut app, KeyCode::Enter).len(), 1);
}

// --- Comando suggerito con sudo ---------------------------------------------

const INSTALLED: &str =
    "sudo /var/lib/yggdrasil/current/yggdrasil tui --config /etc/yggdrasil/config.toml";

fn env_installed(root: bool) -> Env {
    Env {
        sudo_command: INSTALLED.to_string(),
        ..env(root)
    }
}

/// Lo schermo come una riga sola, spazi e a capo compressi: il comando può
/// andare a capo fra le parole.
fn flat(app: &App) -> String {
    screen(app).split_whitespace().collect::<Vec<_>>().join(" ")
}

#[test]
fn permission_denied_shows_the_invocation_with_its_full_path() {
    let mut app = App::new(env_installed(false));
    app.start();
    app.on_connect(ConnectOutcome::PermissionDenied);
    let out = flat(&app);
    assert!(
        out.contains(&format!("Serve root o l'utente yggdrasil: {INSTALLED}")),
        "{out}"
    );
}

#[test]
fn service_down_without_root_suggests_the_invocation_with_its_full_path() {
    let mut app = App::new(env_installed(false));
    app.start();
    app.on_connect(ConnectOutcome::ServiceDown);
    let out = flat(&app);
    assert!(
        out.contains(&format!("Oppure rilanciare la TUI come root: {INSTALLED}")),
        "{out}"
    );
}
