//! TFTP integrato e guida DHCP nella TUI (Fase 3, pezzo 5, Task 6): sezione
//! TFTP della vista «Provisioning» di piattaforma (in ascolto, spento,
//! errore, modulo con la convalida condivisa) e guida DHCP del tenant con le
//! righe «Da verificare». Tutto a 100×40.

use std::path::PathBuf;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use serde_json::{Value, json};

use yggdrasil_tui::ui::phones::PhonesCall;
use yggdrasil_tui::ui::{Action, App, ConnectOutcome, Env, Purpose};
use yggdrasil_tui::{Identity, InitSystem, LogPaths, Op, Permissions, ServiceMode};
use yggdrasil_ui::phones::{
    DHCP_GUIDE_TITLE, DHCP_NO_GUIDE, INVALID_TFTP_PORT, LAN_CARD_TITLE, LISTENER_ERROR,
    LISTENER_OFF, LISTENER_ON, TFTP_OFF_NOTE, TFTP_PORT_IS_SIP, TFTP_TITLE, TFTP_URL_MASKED_NOTE,
    TO_VERIFY,
};
use yggdrasil_ui::server::AccessLevel;

fn env() -> Env {
    Env {
        is_root: true,
        init: Some(InitSystem::Systemd),
        logs: LogPaths {
            yggdrasil: PathBuf::from("/var/log/yggdrasil/yggdrasil.log"),
            asterisk: PathBuf::from("/var/log/yggdrasil/asterisk.log"),
        },
        openrc_logs: Vec::new(),
        sudo_command: "sudo yggdrasil tui".to_string(),
    }
}

fn screen(app: &App) -> String {
    let mut terminal = Terminal::new(TestBackend::new(100, 40)).expect("terminale");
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

fn press(app: &mut App, code: KeyCode) -> Vec<Action> {
    app.handle_key(KeyEvent::new(code, KeyModifiers::NONE))
}

fn login(identity: Identity) -> App {
    let mut app = App::new(env());
    app.start();
    app.on_connect(ConnectOutcome::Connected(ServiceMode::Normal));
    app.on_login(Ok(identity));
    app
}

fn open(app: &mut App, label: &str) -> Vec<Action> {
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

fn platform_view() -> App {
    let mut app = login(Identity::Platform {
        username: "admin".into(),
    });
    let actions = open(&mut app, "Provisioning");
    assert!(actions.contains(&Action::Call {
        purpose: Purpose::Tftp,
        op: Op::TftpGet,
    }));
    app.on_reply(
        Purpose::Provisioning,
        Ok(
            json!({"public_url": "https://pbx.example.org", "sip_host": "sip.example.org",
            "allow_plain_http": false}),
        ),
    );
    app
}

fn tftp_json(enabled: bool, port: u16, listening: bool, error: Option<&str>) -> Value {
    json!({"enabled": enabled, "port": port, "status": {
        "listening": listening, "error": error, "since_unix": if listening { json!(1_796_464_800) } else { Value::Null },
        "transfers": 2, "refused_untrusted": 5}})
}

#[test]
fn listening_tftp_shows_state_counters_and_the_port_69_guide() {
    let mut app = platform_view();
    app.on_reply(Purpose::Tftp, Ok(tftp_json(true, 6969, true, None)));
    let out = screen(&app);
    for text in [
        TFTP_TITLE,
        LISTENER_ON,
        "Porta TFTP: 6969",
        "Trasferimenti in corso: 2",
        "Richieste scartate (rete non fidata): 5",
        "nft add table inet ygg_tftp",
    ] {
        assert!(out.contains(text), "manca «{text}»:\n{out}");
    }
}

#[test]
fn stopped_tftp_says_off() {
    let mut app = platform_view();
    app.on_reply(Purpose::Tftp, Ok(tftp_json(false, 6969, false, None)));
    let out = screen(&app);
    assert!(out.contains(LISTENER_OFF), "{out}");
    assert!(!out.contains(LISTENER_ON), "{out}");
}

#[test]
fn failed_listener_shows_the_error() {
    let mut app = platform_view();
    app.on_reply(
        Purpose::Tftp,
        Ok(tftp_json(true, 6969, false, Some("indirizzo già in uso"))),
    );
    let out = screen(&app);
    for text in [LISTENER_ERROR, "indirizzo già in uso"] {
        assert!(out.contains(text), "manca «{text}»:\n{out}");
    }
}

#[test]
fn tftp_form_builds_the_operation_and_checks_the_port() {
    let mut app = platform_view();
    app.on_reply(Purpose::Tftp, Ok(tftp_json(false, 6969, false, None)));
    press(&mut app, KeyCode::Char('t'));
    // Accende (select) e lascia la porta.
    press(&mut app, KeyCode::Right);
    let actions = press(&mut app, KeyCode::Enter);
    let [Action::Call { op, .. }] = actions.as_slice() else {
        panic!("atteso un solo comando: {actions:?}");
    };
    assert_eq!(
        *op,
        Op::TftpSet {
            enabled: true,
            port: Some(6969)
        }
    );

    // Porta fuori regola: nessun invio, messaggio condiviso.
    let mut app = platform_view();
    app.on_reply(Purpose::Tftp, Ok(tftp_json(false, 5060, false, None)));
    press(&mut app, KeyCode::Char('t'));
    assert!(press(&mut app, KeyCode::Enter).is_empty());
    let out = screen(&app);
    assert!(out.contains(&TFTP_PORT_IS_SIP[..30]), "{out}");
    let mut app = platform_view();
    app.on_reply(Purpose::Tftp, Ok(tftp_json(false, 80, false, None)));
    press(&mut app, KeyCode::Char('t'));
    assert!(press(&mut app, KeyCode::Enter).is_empty());
    let out = screen(&app);
    assert!(out.contains(&INVALID_TFTP_PORT[..30]), "{out}");
}

fn tenant_settings(tftp_url: Value, dhcp: Value, masked: bool) -> Value {
    json!({
        "url": "https://pbx.example.org/_prov/********/", "url_masked": masked,
        "enabled": true, "previous_until": null, "sip_host": "sip.example.org",
        "resync_min": 60, "language": "it", "networks": ["192.168.1.0/24"],
        "tftp_url": tftp_url, "dhcp": dhcp
    })
}

fn tenant_view() -> App {
    let mut app = login(Identity::Tenant {
        must_change_password: false,
        tenant: "acme".into(),
        username: "mario".into(),
        permissions: Permissions {
            phones: AccessLevel::Lettura,
            ..Permissions::default()
        },
    });
    open(&mut app, "Telefoni");
    press(&mut app, KeyCode::Right);
    press(&mut app, KeyCode::Right);
    app
}

#[test]
fn tenant_settings_show_the_tftp_url_and_the_dhcp_guide_with_to_verify_rows() {
    let mut app = tenant_view();
    app.on_reply(
        Purpose::Phones(PhonesCall::Settings),
        Ok(tenant_settings(
            json!("tftp://sip.example.org:6969/********/"),
            json!([
                {"option": 66, "vendors": ["yealink", "snom"],
                 "value": "tftp://sip.example.org:6969/********/",
                 "note": "Server TFTP", "assumption": false},
                {"option": 160, "vendors": ["poly"],
                 "value": "https://sip.example.org/_prov/********/",
                 "note": "URL del provisioning", "assumption": true}
            ]),
            true,
        )),
    );
    let out = screen(&app);
    for text in [
        LAN_CARD_TITLE,
        "tftp://sip.example.org:6969/********/",
        TFTP_URL_MASKED_NOTE,
        DHCP_GUIDE_TITLE,
        "Opzione 66",
        "Opzione 160",
        TO_VERIFY,
    ] {
        assert!(out.contains(text), "manca «{text}»:\n{out}");
    }
    assert_eq!(out.matches(TO_VERIFY).count(), 1, "{out}");
}

#[test]
fn tenant_settings_without_tftp_or_guide_say_so() {
    let mut app = tenant_view();
    app.on_reply(
        Purpose::Phones(PhonesCall::Settings),
        Ok(tenant_settings(Value::Null, json!([]), false)),
    );
    let out = screen(&app);
    for text in [TFTP_OFF_NOTE, DHCP_NO_GUIDE] {
        assert!(out.contains(text), "manca «{text}»:\n{out}");
    }
}
