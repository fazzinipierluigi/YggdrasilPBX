//! Sicurezza nella TUI (Fase 2, pezzo 7, Task 9): voce solo nel menu di
//! piattaforma, reti e accesso ai servizi, blocchi con sblocco e blocco
//! manuale, eventi in sola lettura, controllo con i livelli e campo «Reti
//! ammesse» nel modulo dell'interno. Tutto a 80×24.

use std::path::PathBuf;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use serde_json::Value;

use yggdrasil_tui::ui::{
    Action, App, ConnectOutcome, Env, Purpose, Section, security::SecurityTab,
};
use yggdrasil_tui::{Identity, InitSystem, LogPaths, Op, Permissions, ServiceMode};
use yggdrasil_ui::security::{CONFIRM_TRUSTED_ONLY, INVALID_NETWORK};
use yggdrasil_ui::server::{
    AccessLevel, AccessView, BanRow, BansView, CheckRow, DetectionSettings, EventView, ImplicitRow,
    NetworkInput, NetworkRow, NetworksView, RuleView,
};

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
    let mut terminal = Terminal::new(TestBackend::new(80, 24)).expect("terminale");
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

fn type_text(app: &mut App, text: &str) {
    for c in text.chars() {
        press(app, KeyCode::Char(c));
    }
}

fn platform() -> App {
    let mut app = App::new(env());
    app.start();
    app.on_connect(ConnectOutcome::Connected(ServiceMode::Normal));
    app.on_login(Ok(Identity::Platform {
        username: "admin".into(),
    }));
    app
}

fn tenant() -> App {
    let mut app = App::new(env());
    app.start();
    app.on_connect(ConnectOutcome::Connected(ServiceMode::Normal));
    app.on_login(Ok(Identity::Tenant {
        tenant: "acme".into(),
        username: "mario".into(),
        permissions: Permissions {
            extensions: AccessLevel::Scrittura,
            ..Permissions::default()
        },
    }));
    app
}

/// Apre la sezione e dà il fuoco al contenuto.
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

fn json<T: serde::Serialize>(value: &T) -> Value {
    serde_json::to_value(value).expect("json")
}

fn reply(app: &mut App, tab: SecurityTab, value: Value) -> Vec<Action> {
    app.on_reply(Purpose::Security(tab), Ok(value))
}

fn only_op(actions: &[Action]) -> Op {
    match actions {
        [Action::Call { op, .. }] => op.clone(),
        other => panic!("atteso un solo comando, ottenuto {other:?}"),
    }
}

fn networks_view() -> NetworksView {
    NetworksView {
        entries: vec![
            NetworkRow {
                network: "192.168.1.0/24".into(),
                zone: "fidata".into(),
                note: "ufficio".into(),
            },
            NetworkRow {
                network: "203.0.113.0/24".into(),
                zone: "bloccata".into(),
                note: "scanner".into(),
            },
        ],
        implicit: vec![ImplicitRow {
            network: "127.0.0.0/8".into(),
            reason: "Loopback".into(),
        }],
        access: AccessView {
            sip: "tutti".into(),
            web_tenant: "tutti".into(),
            web_piattaforma: "solo_fidate".into(),
            provisioning: "tutti".into(),
        },
    }
}

fn rule(enabled: bool, threshold: u32) -> RuleView {
    RuleView {
        enabled,
        threshold,
        window_min: 10,
    }
}

fn settings() -> DetectionSettings {
    DetectionSettings {
        sip_password: rule(true, 5),
        sip_scan: rule(true, 10),
        web_login: rule(false, 8),
        prov_scan: rule(true, 10),
        ban_base_s: 3600,
        ban_max_s: 2_592_000,
        recidive_s: 86_400,
    }
}

fn ban(id: &str, ip: &str, rule: &str, end_unix: i64) -> BanRow {
    BanRow {
        id: id.into(),
        ip: ip.into(),
        rule: rule.into(),
        scope: "tutti".into(),
        start_unix: 1_790_000_000,
        end_unix,
        recidive: 1,
        by: None,
    }
}

fn bans_view() -> BansView {
    BansView {
        active: vec![
            ban("aaa111", "198.51.100.7", "sip_password", 1_790_003_600),
            ban("bbb222", "198.51.100.8", "manuale", 1_790_090_000),
        ],
        history: vec![ban("ccc333", "198.51.100.9", "web_login", 1_789_000_000)],
        settings: settings(),
    }
}

#[test]
fn security_menu_only_for_platform() {
    let app = platform();
    assert!(
        app.menu_labels().contains(&"Sicurezza"),
        "{:?}",
        app.menu_labels()
    );
    assert!(screen(&app).contains("Sicurezza"));
    assert_eq!(Section::Security.label(), "Sicurezza");
    let app = tenant();
    assert!(
        !app.menu_labels().contains(&"Sicurezza"),
        "{:?}",
        app.menu_labels()
    );
}

#[test]
fn networks_list_and_add_remove() {
    let mut app = platform();
    let actions = open(&mut app, "Sicurezza");
    assert!(actions.contains(&Action::Call {
        purpose: Purpose::Security(SecurityTab::Networks),
        op: Op::PlatformSecurityNetworks,
    }));
    reply(&mut app, SecurityTab::Networks, json(&networks_view()));
    let out = screen(&app);
    for text in [
        "Reti",
        "192.168.1.0/24",
        "Fidata",
        "ufficio",
        "203.0.113.0/24",
        "Bloccata",
        "127.0.0.0/8",
        "Loopback",
        "Telefoni (SIP)",
        "Solo reti fidate",
    ] {
        assert!(out.contains(text), "manca {text}:\n{out}");
    }

    // Aggiunta: l'IP singolo si normalizza, la zona è la prima, nota libera.
    press(&mut app, KeyCode::Char('n'));
    type_text(&mut app, "10.0.0.5");
    press(&mut app, KeyCode::Tab);
    press(&mut app, KeyCode::Tab);
    type_text(&mut app, "casa");
    let op = only_op(&press(&mut app, KeyCode::Enter));
    assert_eq!(
        op,
        Op::PlatformSecurityNetworkAdd {
            entry: NetworkInput {
                network: "10.0.0.5/32".into(),
                zone: "fidata".into(),
                note: "casa".into(),
            },
        }
    );
    let actions = app.on_reply(Purpose::Submit, Ok(Value::Null));
    assert!(actions.is_empty());
    assert!(screen(&app).contains("✓ Rete 10.0.0.5/32 aggiunta"));

    // Una rete non valida non parte e il campo mostra il testo condiviso.
    press(&mut app, KeyCode::Char('n'));
    type_text(&mut app, "non-una-rete");
    assert!(press(&mut app, KeyCode::Enter).is_empty());
    // Il testo condiviso va a capo nella finestra: ne basta l'inizio.
    let (start, _) = INVALID_NETWORK.split_at(30);
    assert!(screen(&app).contains(start), "{}", screen(&app));
    press(&mut app, KeyCode::Esc);

    // Rimozione con conferma, della seconda voce (le implicite non si scelgono).
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::Char('x'));
    let out = screen(&app);
    assert!(out.contains("Togliere la rete 203.0.113.0/24?"), "{out}");
    let actions = press(&mut app, KeyCode::Enter);
    let [Action::Call { purpose, op }] = actions.as_slice() else {
        panic!("atteso il comando: {actions:?}");
    };
    assert!(matches!(purpose, Purpose::Command(_)));
    assert_eq!(
        *op,
        Op::PlatformSecurityNetworkRemove {
            network: "203.0.113.0/24".into(),
        }
    );
    app.on_reply(*purpose, Ok(Value::Null));
    assert!(screen(&app).contains("Rete 203.0.113.0/24 tolta"));

    // Accesso ai servizi: un servizio che passa a «solo fidate» chiede una
    // conferma esplicita, con il testo della web; Esc annulla senza inviare.
    press(&mut app, KeyCode::Char('a'));
    press(&mut app, KeyCode::Right);
    assert!(press(&mut app, KeyCode::Enter).is_empty());
    let out = screen(&app);
    assert!(out.contains("Limitare l'accesso"), "{out}");
    assert!(out.contains("Con «solo fidate»"), "{out}");
    assert!(CONFIRM_TRUSTED_ONLY.starts_with("Con «solo fidate»"));
    assert!(press(&mut app, KeyCode::Esc).is_empty());
    assert!(app.overlays.is_empty());
    // Di nuovo, e questa volta si conferma: parte l'operazione.
    press(&mut app, KeyCode::Char('a'));
    press(&mut app, KeyCode::Right);
    press(&mut app, KeyCode::Enter);
    let actions = press(&mut app, KeyCode::Char('s'));
    let Some(Action::Call { op, .. }) = actions.first() else {
        panic!("attesa una chiamata: {actions:?}");
    };
    assert_eq!(
        *op,
        Op::PlatformSecurityAccessSet {
            access: AccessView {
                sip: "solo_fidate".into(),
                web_tenant: "tutti".into(),
                web_piattaforma: "solo_fidate".into(),
                // La TUI non lo mostra: vuoto, resta com'è.
                provisioning: String::new(),
            },
        }
    );
}

#[test]
fn bans_list_and_unban() {
    let mut app = platform();
    open(&mut app, "Sicurezza");
    reply(&mut app, SecurityTab::Networks, json(&networks_view()));
    let actions = press(&mut app, KeyCode::Right);
    assert!(actions.is_empty());
    let now = app.now;
    assert!(app.on_tick(now).contains(&Action::Call {
        purpose: Purpose::Security(SecurityTab::Bans),
        op: Op::PlatformSecurityBans { history: true },
    }));
    reply(&mut app, SecurityTab::Bans, json(&bans_view()));
    let out = screen(&app);
    for text in [
        "Blocchi",
        "198.51.100.7",
        "Password SIP sbagliate",
        "198.51.100.8",
        "Blocco manuale",
        "Storico",
        "198.51.100.9",
        "Accessi web falliti",
    ] {
        assert!(out.contains(text), "manca {text}:\n{out}");
    }

    // Sblocco con conferma, del secondo blocco attivo.
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::Char('s'));
    assert!(
        screen(&app).contains("Sbloccare 198.51.100.8?"),
        "{}",
        screen(&app)
    );
    let actions = press(&mut app, KeyCode::Enter);
    let [Action::Call { purpose, op }] = actions.as_slice() else {
        panic!("atteso il comando: {actions:?}");
    };
    assert_eq!(
        *op,
        Op::PlatformSecurityBanRemove {
            id: "bbb222".into()
        }
    );
    app.on_reply(*purpose, Ok(Value::Null));
    assert!(screen(&app).contains("198.51.100.8 sbloccato"));

    // Lo storico non si sblocca: il tasto non fa nulla.
    for _ in 0..5 {
        press(&mut app, KeyCode::Down);
    }
    assert!(press(&mut app, KeyCode::Char('s')).is_empty());
    assert!(app.overlays.is_empty());

    // Blocco manuale: IP, durata in secondi e ambito.
    press(&mut app, KeyCode::Char('b'));
    type_text(&mut app, "192.0.2.1");
    press(&mut app, KeyCode::Tab);
    for _ in 0..4 {
        press(&mut app, KeyCode::Backspace);
    }
    type_text(&mut app, "7200");
    press(&mut app, KeyCode::Tab);
    press(&mut app, KeyCode::Left);
    let op = only_op(&press(&mut app, KeyCode::Enter));
    assert_eq!(
        op,
        Op::PlatformSecurityBanAdd {
            ip: "192.0.2.1".into(),
            duration_s: 7200,
            scope: "web".into(),
        }
    );
    app.on_reply(Purpose::Submit, Ok(Value::Null));

    // Durata fuori dai limiti e IP non valido restano nel modulo.
    press(&mut app, KeyCode::Char('b'));
    type_text(&mut app, "non-un-ip");
    assert!(press(&mut app, KeyCode::Enter).is_empty());
    let out = screen(&app);
    assert!(out.contains("Indirizzo IP non valido"), "{out}");
    press(&mut app, KeyCode::Esc);

    // Impostazioni del rilevamento: valori attuali, un valore cambiato.
    press(&mut app, KeyCode::Char('i'));
    let out = screen(&app);
    assert!(out.contains("Password SIP sbagliate"), "{out}");
    for _ in 0..4 {
        press(&mut app, KeyCode::Down);
    }
    type_text(&mut app, "0");
    let op = only_op(&press(&mut app, KeyCode::Enter));
    let Op::PlatformSecuritySettingsSet { input } = op else {
        panic!("atteso PlatformSecuritySettingsSet");
    };
    assert_eq!(input.sip_scan.threshold, 100);
    assert_eq!(input.sip_password, rule(true, 5));
    assert!(!input.web_login.enabled);
    assert_eq!(input.ban_base_s, 3600);
}

#[test]
fn events_are_read_only() {
    let mut app = platform();
    open(&mut app, "Sicurezza");
    press(&mut app, KeyCode::Right);
    press(&mut app, KeyCode::Right);
    let now = app.now;
    assert!(app.on_tick(now).contains(&Action::Call {
        purpose: Purpose::Security(SecurityTab::Events),
        op: Op::PlatformSecurityEvents,
    }));
    let events = vec![
        EventView {
            at_unix: 1_790_000_000,
            source: "sip".into(),
            rule: Some("sip_password".into()),
            ip: "198.51.100.7".into(),
            outcome: "contato".into(),
            detail: None,
        },
        EventView {
            at_unix: 1_790_000_060,
            source: "web".into(),
            rule: Some("web_login".into()),
            ip: "198.51.100.8".into(),
            outcome: "ignorato_fidato".into(),
            detail: None,
        },
        EventView {
            at_unix: 1_790_000_120,
            source: "sip".into(),
            rule: None,
            ip: "198.51.100.9".into(),
            outcome: "blocco".into(),
            detail: None,
        },
    ];
    reply(&mut app, SecurityTab::Events, json(&events));
    let out = screen(&app);
    for text in [
        "Eventi",
        "198.51.100.7",
        "Contato",
        "Ignorato: rete fidata",
        "Blocco",
    ] {
        assert!(out.contains(text), "manca {text}:\n{out}");
    }
    // Nessuna modifica: i tasti delle altre schede non fanno nulla e la
    // riga dei tasti non li offre.
    for code in ['n', 'x', 'a', 's', 'b', 'i'] {
        assert!(press(&mut app, KeyCode::Char(code)).is_empty(), "{code}");
        assert!(app.overlays.is_empty(), "{code}");
    }
    assert!(!out.contains("sblocca"), "{out}");
    assert!(!out.contains("aggiungi"), "{out}");
}

#[test]
fn check_renders_levels() {
    let mut app = platform();
    open(&mut app, "Sicurezza");
    for _ in 0..3 {
        press(&mut app, KeyCode::Right);
    }
    let now = app.now;
    assert!(app.on_tick(now).contains(&Action::Call {
        purpose: Purpose::Security(SecurityTab::Check),
        op: Op::PlatformSecurityCheck,
    }));
    let rows = vec![
        CheckRow {
            id: 1,
            level: "errore".into(),
            title: "Esposizione del pannello web".into(),
            remedy: "Metti il pannello dietro un proxy HTTPS".into(),
        },
        CheckRow {
            id: 2,
            level: "avviso".into(),
            title: "ARI raggiungibile solo dal loopback".into(),
            remedy: "Imposta bindaddr = 127.0.0.1".into(),
        },
        CheckRow {
            id: 3,
            level: "ok".into(),
            title: "AMI spento".into(),
            remedy: String::new(),
        },
    ];
    reply(&mut app, SecurityTab::Check, json(&rows));
    let out = screen(&app);
    for text in [
        "Controllo",
        "Errore",
        "Esposizione del pannello web",
        "Metti il pannello dietro un proxy HTTPS",
        "Avviso",
        "ARI raggiungibile solo dal loopback",
        "Ok",
        "AMI spento",
    ] {
        assert!(out.contains(text), "manca {text}:\n{out}");
    }
    // «Ricontrolla» rilegge il controllo.
    let actions = press(&mut app, KeyCode::Char('u'));
    assert!(actions.is_empty());
    let now = app.now;
    assert!(app.on_tick(now).contains(&Action::Call {
        purpose: Purpose::Security(SecurityTab::Check),
        op: Op::PlatformSecurityCheck,
    }));
}
