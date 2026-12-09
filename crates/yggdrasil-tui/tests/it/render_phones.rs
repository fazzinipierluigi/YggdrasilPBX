//! Telefoni e provisioning nella TUI (Fase 3, pezzo 1, Task 10): voce nel
//! menu, elenco con l'avviso «non configurato», dettaglio con l'anteprima
//! mascherata, moduli con i testi condivisi, rotazione dell'URL con lo slug
//! digitato e conferma dell'HTTP in chiaro. Tutto a 100×30.

use std::path::PathBuf;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use serde_json::{Value, json};

use yggdrasil_tui::ui::phones::PhonesCall;
use yggdrasil_tui::ui::{Action, App, ConnectOutcome, Env, Purpose};
use yggdrasil_tui::{Identity, InitSystem, LogPaths, Op, Permissions, ServiceMode};
use yggdrasil_ui::backup::SLUG_MISMATCH;
use yggdrasil_ui::phones::{
    HOW_TO_CONNECT, INVALID_MAC, NO_PHONES, NOT_CONFIGURED, PHONE_SAVED, PLAIN_HTTP_WARNING,
    ROTATE_CONFIRM, ROTATE_IMMEDIATE, WARNING_NEVER_FETCHED,
};
use yggdrasil_ui::server::{AccessLevel, PhoneForm, PlatformProvisioningForm, ProvisioningForm};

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
    let mut terminal = Terminal::new(TestBackend::new(100, 30)).expect("terminale");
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

fn login(identity: Identity) -> App {
    let mut app = App::new(env());
    app.start();
    app.on_connect(ConnectOutcome::Connected(ServiceMode::Normal));
    app.on_login(Ok(identity));
    app
}

fn platform() -> App {
    login(Identity::Platform {
        username: "admin".into(),
    })
}

fn tenant(phones: AccessLevel) -> App {
    login(Identity::Tenant {
        must_change_password: false,
        tenant: "acme".into(),
        username: "mario".into(),
        permissions: Permissions {
            phones,
            ..Permissions::default()
        },
    })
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

fn call(app: &mut App, call: PhonesCall, value: Value) -> Vec<Action> {
    app.on_reply(Purpose::Phones(call), Ok(value))
}

/// Catalogo dei modelli (`PhoneModels`): il modulo del telefono lo prende
/// dal servizio.
fn models_json() -> Value {
    json!([
        {"vendor": "yealink", "model": "T31P", "kind": "desk", "lines": 2, "keys": 0,
         "line_keys": 0, "expansion": null},
        {"vendor": "yealink", "model": "T54W", "kind": "desk", "lines": 16, "keys": 27,
         "line_keys": 27, "expansion": {"name": "EXP50", "keys": 60, "max_modules": 3}}
    ])
}

fn phones_json() -> Value {
    json!([
        {
            "mac": "80:5e:c0:aa:16:01", "vendor": "yealink", "model": "T54W",
            "extension": "190", "label": "Reception",
            "last_fetch_at": "2026-12-04T10:15:30Z", "last_fetch_ip": "192.168.1.50",
            "last_fetch_scheme": "https"
        },
        {
            "mac": "00:04:13:aa:16:02", "vendor": "snom", "model": "D785",
            "extension": null, "label": null,
            "last_fetch_at": null, "last_fetch_ip": null, "last_fetch_scheme": null
        }
    ])
}

fn settings_json(enabled: bool) -> Value {
    json!({
        "url": "https://pbx.example.org/_prov/********/",
        "url_masked": true,
        "enabled": enabled,
        "previous_until": null,
        "sip_host": "sip.example.org",
        "resync_min": 60,
        "language": "it",
        "networks": ["192.168.1.0/24"]
    })
}

fn detail_json() -> Value {
    json!({
        "phone": {
            "mac": "80:5e:c0:aa:16:01", "vendor": "yealink", "model": "T54W",
            "extension": "190", "label": "Reception",
            "last_fetch_at": null, "last_fetch_ip": null, "last_fetch_scheme": null
        },
        "transport": "udp",
        "last_fetch": null,
        "last_refused": null,
        "warnings": ["mai_scaricato"],
        "preview": "account.1.user_name = 190\naccount.1.password = ********\nauto_provision.server.url = https://pbx.example.org/_prov/<token>/"
    })
}

#[test]
fn menu_has_phones_for_tenants_with_the_permission_and_provisioning_for_the_platform() {
    let app = tenant(AccessLevel::Elenco);
    assert!(app.menu_labels().contains(&"Telefoni"));
    let app = tenant(AccessLevel::Nessuno);
    assert!(!app.menu_labels().contains(&"Telefoni"));
    let app = platform();
    assert!(app.menu_labels().contains(&"Provisioning"));
    assert!(!app.menu_labels().contains(&"Telefoni"));
}

#[test]
fn list_shows_the_phones_and_the_not_configured_notice() {
    let mut app = tenant(AccessLevel::Scrittura);
    let actions = open(&mut app, "Telefoni");
    assert!(actions.contains(&Action::Call {
        purpose: Purpose::Phones(PhonesCall::List),
        op: Op::PhonesList,
    }));
    assert!(actions.contains(&Action::Call {
        purpose: Purpose::Phones(PhonesCall::Settings),
        op: Op::ProvisioningGet,
    }));
    call(&mut app, PhonesCall::List, phones_json());
    let out = screen(&app);
    for text in [
        "80:5e:c0:aa:16:01",
        "Yealink T54W",
        "190",
        "Reception",
        "2026-12-04 10:15",
        "00:04:13:aa:16:02",
        "Snom D785",
        "Nessun interno",
        "Mai",
    ] {
        assert!(out.contains(text), "manca «{text}»:\n{out}");
    }
    assert!(!out.contains(NOT_CONFIGURED), "{out}");
    call(&mut app, PhonesCall::Settings, settings_json(false));
    let out = screen(&app);
    assert!(out.contains(NOT_CONFIGURED), "{out}");
}

#[test]
fn empty_list_says_so() {
    let mut app = tenant(AccessLevel::Scrittura);
    open(&mut app, "Telefoni");
    call(&mut app, PhonesCall::List, json!([]));
    assert!(screen(&app).contains(NO_PHONES));
}

#[test]
fn detail_shows_the_masked_preview_and_the_warnings() {
    let mut app = tenant(AccessLevel::Scrittura);
    open(&mut app, "Telefoni");
    call(&mut app, PhonesCall::List, phones_json());
    let actions = press(&mut app, KeyCode::Enter);
    assert_eq!(
        actions,
        vec![Action::Call {
            purpose: Purpose::Phones(PhonesCall::Detail),
            op: Op::PhoneGet {
                mac: "80:5e:c0:aa:16:01".into()
            },
        }]
    );
    call(&mut app, PhonesCall::Detail, detail_json());
    let out = screen(&app);
    for text in [
        "Indirizzo MAC: 80:5e:c0:aa:16:01",
        "Trasporto: UDP",
        "Anteprima della configurazione",
        "account.1.password = ********",
        "<token>",
        WARNING_NEVER_FETCHED,
    ] {
        assert!(out.contains(text), "manca «{text}»:\n{out}");
    }
    // Esc torna all'elenco.
    press(&mut app, KeyCode::Esc);
    assert!(screen(&app).contains("Snom D785"));
}

#[test]
fn create_form_uses_the_shared_validation_and_builds_the_operation() {
    let mut app = tenant(AccessLevel::Scrittura);
    open(&mut app, "Telefoni");
    call(&mut app, PhonesCall::List, json!([]));
    call(&mut app, PhonesCall::Models, models_json());

    // MAC non valido: niente parte e il campo mostra il testo condiviso.
    press(&mut app, KeyCode::Char('n'));
    type_text(&mut app, "non-un-mac");
    assert!(press(&mut app, KeyCode::Enter).is_empty());
    let (start, _) = INVALID_MAC.split_at(30);
    assert!(screen(&app).contains(start), "{}", screen(&app));

    // MAC in un'altra forma: si normalizza.
    for _ in 0.."non-un-mac".len() {
        press(&mut app, KeyCode::Backspace);
    }
    type_text(&mut app, "805EC0AA1601");
    let actions = press(&mut app, KeyCode::Enter);
    let [Action::Call { purpose, op }] = actions.as_slice() else {
        panic!("atteso un solo comando: {actions:?}");
    };
    assert_eq!(*purpose, Purpose::Submit);
    assert_eq!(
        *op,
        Op::PhoneCreate {
            input: PhoneForm {
                mac: "80:5e:c0:aa:16:01".into(),
                vendor: "yealink".into(),
                model: "T31P".into(),
                extension: String::new(),
                transport: "udp".into(),
                label: String::new(),
                ..PhoneForm::default()
            },
        }
    );
    app.on_reply(Purpose::Submit, Ok(Value::Null));
    assert!(screen(&app).contains(&format!("✓ {PHONE_SAVED}")));
}

#[test]
fn unknown_phone_prefills_the_create_form() {
    let mut app = tenant(AccessLevel::Scrittura);
    open(&mut app, "Telefoni");
    call(&mut app, PhonesCall::Models, models_json());
    press(&mut app, KeyCode::Right);
    let now = app.now;
    assert!(app.on_tick(now).contains(&Action::Call {
        purpose: Purpose::Phones(PhonesCall::Unknown),
        op: Op::ProvisioningUnknownList,
    }));
    call(
        &mut app,
        PhonesCall::Unknown,
        json!([{
            "mac": "80:5e:c0:aa:16:09", "vendor_hint": "yealink", "model_hint": "T54W",
            "ip": "192.168.1.77", "user_agent": "Yealink SIP-T54W 96.86.0.10",
            "first_seen": "2026-12-03T08:00:00Z", "last_seen": "2026-12-04T09:30:00Z",
            "count": 3
        }]),
    );
    let out = screen(&app);
    for text in [
        "80:5e:c0:aa:16:09",
        "192.168.1.77",
        "Yealink SIP-T54W",
        "Richieste: 3",
    ] {
        assert!(out.contains(text), "manca «{text}»:\n{out}");
    }
    press(&mut app, KeyCode::Char('a'));
    let actions = press(&mut app, KeyCode::Enter);
    let [Action::Call { op, .. }] = actions.as_slice() else {
        panic!("atteso un solo comando: {actions:?}");
    };
    assert_eq!(
        *op,
        Op::PhoneCreate {
            input: PhoneForm {
                mac: "80:5e:c0:aa:16:09".into(),
                vendor: "yealink".into(),
                model: "T54W".into(),
                extension: String::new(),
                transport: "udp".into(),
                label: String::new(),
                ..PhoneForm::default()
            },
        }
    );
}

#[test]
fn settings_tab_shows_the_url_and_saves_with_shared_checks() {
    let mut app = tenant(AccessLevel::Scrittura);
    open(&mut app, "Telefoni");
    press(&mut app, KeyCode::Right);
    press(&mut app, KeyCode::Right);
    let now = app.now;
    assert!(app.on_tick(now).contains(&Action::Call {
        purpose: Purpose::Phones(PhonesCall::Settings),
        op: Op::ProvisioningGet,
    }));
    call(&mut app, PhonesCall::Settings, settings_json(true));
    let out = screen(&app);
    for text in [
        "https://pbx.example.org/_prov/********/",
        "sip.example.org",
        "192.168.1.0/24",
        "Italiano",
        &HOW_TO_CONNECT[..40],
    ] {
        assert!(out.contains(text), "manca «{text}»:\n{out}");
    }
    press(&mut app, KeyCode::Char('m'));
    let actions = press(&mut app, KeyCode::Enter);
    let [Action::Call { op, .. }] = actions.as_slice() else {
        panic!("atteso un solo comando: {actions:?}");
    };
    assert_eq!(
        *op,
        Op::ProvisioningSet {
            input: ProvisioningForm {
                sip_host: "sip.example.org".into(),
                resync_min: "60".into(),
                language: "it".into(),
                networks: "192.168.1.0/24".into(),
                // Il modulo mostra anche fuso, formato dell'ora e suoneria:
                // partono come li ha letti (un servizio vecchio non li dà).
                timezone: Some(String::new()),
                time_format: Some(String::new()),
                ringtone: Some("default".into()),
            },
        }
    );
}

#[test]
fn rotation_asks_for_the_typed_slug() {
    let mut app = tenant(AccessLevel::Scrittura);
    open(&mut app, "Telefoni");
    press(&mut app, KeyCode::Right);
    press(&mut app, KeyCode::Right);
    call(&mut app, PhonesCall::Settings, settings_json(true));
    press(&mut app, KeyCode::Char('r'));
    let out = screen(&app);
    assert!(out.contains(&ROTATE_CONFIRM[..40]), "{out}");
    assert!(out.contains(ROTATE_IMMEDIATE), "{out}");

    // Senza lo slug, o con uno diverso, non parte nulla.
    assert!(press(&mut app, KeyCode::Enter).is_empty());
    assert!(screen(&app).contains(&SLUG_MISMATCH[..20]));
    press(&mut app, KeyCode::Down);
    type_text(&mut app, "beta");
    assert!(press(&mut app, KeyCode::Enter).is_empty());

    // Con lo slug del tenant, e l'opzione immediata scelta.
    for _ in 0..4 {
        press(&mut app, KeyCode::Backspace);
    }
    type_text(&mut app, "acme");
    press(&mut app, KeyCode::Up);
    press(&mut app, KeyCode::Right);
    let actions = press(&mut app, KeyCode::Enter);
    let [Action::Call { op, .. }] = actions.as_slice() else {
        panic!("atteso un solo comando: {actions:?}");
    };
    assert_eq!(*op, Op::ProvisioningRotate { immediate: true });
}

#[test]
fn platform_plain_http_asks_for_confirmation() {
    let mut app = platform();
    let actions = open(&mut app, "Provisioning");
    assert!(actions.contains(&Action::Call {
        purpose: Purpose::Provisioning,
        op: Op::PlatformProvisioningGet,
    }));
    app.on_reply(
        Purpose::Provisioning,
        Ok(json!({"public_url": null, "sip_host": null, "allow_plain_http": false})),
    );
    let out = screen(&app);
    assert!(out.contains(NOT_CONFIGURED), "{out}");

    press(&mut app, KeyCode::Char('m'));
    type_text(&mut app, "https://pbx.example.org");
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::Right);
    // Attivare l'HTTP in chiaro rilegge prima il server; spento: conferma.
    assert_eq!(press(&mut app, KeyCode::Enter), vec![plain_http_check()]);
    assert!(
        app.on_reply(Purpose::PlainHttpCheck, Ok(plain_http(false)))
            .is_empty()
    );
    let out = screen(&app);
    assert!(out.contains(&PLAIN_HTTP_WARNING[..40]), "{out}");
    // Esc annulla senza inviare; di nuovo e questa volta si conferma.
    assert!(press(&mut app, KeyCode::Esc).is_empty());
    assert!(app.overlays.is_empty());
    press(&mut app, KeyCode::Char('m'));
    type_text(&mut app, "https://pbx.example.org");
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::Right);
    assert_eq!(press(&mut app, KeyCode::Enter), vec![plain_http_check()]);
    assert!(
        app.on_reply(Purpose::PlainHttpCheck, Ok(plain_http(false)))
            .is_empty()
    );
    let actions = press(&mut app, KeyCode::Char('s'));
    let Some(Action::Call { op, .. }) = actions.first() else {
        panic!("attesa una chiamata: {actions:?}");
    };
    assert_eq!(
        *op,
        Op::PlatformProvisioningSet {
            input: PlatformProvisioningForm {
                public_url: "https://pbx.example.org".into(),
                sip_host: String::new(),
                allow_plain_http: "true".into(),
            },
        }
    );
}

#[test]
fn platform_save_without_plain_http_goes_straight_through() {
    let mut app = platform();
    open(&mut app, "Provisioning");
    app.on_reply(
        Purpose::Provisioning,
        Ok(json!({
            "public_url": "https://pbx.example.org",
            "sip_host": "sip.example.org",
            "allow_plain_http": false
        })),
    );
    press(&mut app, KeyCode::Char('m'));
    let actions = press(&mut app, KeyCode::Enter);
    let [Action::Call { op, .. }] = actions.as_slice() else {
        panic!("atteso un solo comando: {actions:?}");
    };
    assert_eq!(
        *op,
        Op::PlatformProvisioningSet {
            input: PlatformProvisioningForm {
                public_url: "https://pbx.example.org".into(),
                sip_host: "sip.example.org".into(),
                allow_plain_http: "false".into(),
            },
        }
    );
}

fn plain_http_check() -> Action {
    Action::Call {
        purpose: Purpose::PlainHttpCheck,
        op: Op::PlatformProvisioningGet,
    }
}

fn plain_http(on: bool) -> serde_json::Value {
    json!({
        "public_url": "https://pbx.example.org",
        "sip_host": "sip.example.org",
        "allow_plain_http": on
    })
}

#[test]
fn plain_http_confirmation_follows_the_server_not_the_open_form() {
    let mut app = platform();
    open(&mut app, "Provisioning");
    // La sezione lo vede attivo, ma intanto sul server è stato spento.
    app.on_reply(Purpose::Provisioning, Ok(plain_http(true)));
    press(&mut app, KeyCode::Char('m'));
    assert_eq!(press(&mut app, KeyCode::Enter), vec![plain_http_check()]);
    assert!(
        app.on_reply(Purpose::PlainHttpCheck, Ok(plain_http(false)))
            .is_empty()
    );
    let out = screen(&app);
    assert!(out.contains(&PLAIN_HTTP_WARNING[..40]), "{out}");
    let actions = press(&mut app, KeyCode::Char('s'));
    assert!(
        matches!(
            actions.first(),
            Some(Action::Call {
                op: Op::PlatformProvisioningSet { .. },
                ..
            })
        ),
        "{actions:?}"
    );

    // Di nuovo con l'HTTP attivo: la conferma scatta a ogni salvataggio
    // finché il server lo dà spento; già attivo, si salva senza.
    press(&mut app, KeyCode::Char('m'));
    assert_eq!(press(&mut app, KeyCode::Enter), vec![plain_http_check()]);
    let actions = app.on_reply(Purpose::PlainHttpCheck, Ok(plain_http(true)));
    assert_eq!(
        actions,
        vec![Action::Call {
            purpose: Purpose::Submit,
            op: Op::PlatformProvisioningSet {
                input: PlatformProvisioningForm {
                    public_url: "https://pbx.example.org".into(),
                    sip_host: "sip.example.org".into(),
                    allow_plain_http: "true".into(),
                },
            },
        }]
    );
}

#[test]
fn detail_shows_the_effective_lines_and_the_secure_sip_warnings() {
    let mut app = tenant(AccessLevel::Scrittura);
    open(&mut app, "Telefoni");
    call(&mut app, PhonesCall::List, phones_json());
    press(&mut app, KeyCode::Enter);
    let mut detail = detail_json();
    detail["transport"] = json!("tls");
    detail["lines"] = json!([
        {"line": 1, "extension": "190", "transport": "tls", "port": 5061, "srtp": "mandatory"},
        {"line": 2, "extension": "191", "transport": "udp", "port": 5060, "srtp": "off"}
    ]);
    detail["last_refused"] = json!({
        "at": null, "ip": "192.168.1.50", "reason": "secure_config_over_http"
    });
    detail["warnings"] = json!(["cifrato_rifiutato_in_chiaro", "certificato_non_copre_host"]);
    call(&mut app, PhonesCall::Detail, detail);
    let out = screen(&app);
    for text in [
        "Trasporto: TLS",
        "Linee effettive",
        "190",
        "5061",
        "Obbligatorio",
        "5060",
        "Spento",
        "Configurazione cifrata richiesta",
        "Il telefono ha chiesto la configurazione cifrata",
    ] {
        assert!(out.contains(text), "manca «{text}»:\n{out}");
    }
}

#[test]
fn create_form_accepts_the_tls_transport() {
    let mut app = tenant(AccessLevel::Scrittura);
    open(&mut app, "Telefoni");
    call(&mut app, PhonesCall::List, json!([]));
    call(&mut app, PhonesCall::Models, models_json());
    press(&mut app, KeyCode::Char('n'));
    type_text(&mut app, "805EC0AA1601");
    if let Some(yggdrasil_tui::ui::Overlay::Form(overlay)) = app.overlays.last_mut() {
        overlay.form.focus("transport");
    }
    // UDP → TCP → TLS.
    press(&mut app, KeyCode::Right);
    press(&mut app, KeyCode::Right);
    assert!(screen(&app).contains("TLS"), "{}", screen(&app));
    let actions = press(&mut app, KeyCode::Enter);
    let [Action::Call { op, .. }] = actions.as_slice() else {
        panic!("atteso un solo comando: {actions:?}");
    };
    assert!(matches!(op, Op::PhoneCreate { input } if input.transport == "tls"));
}

// --- Rubrica sui telefoni (pezzo 8) -------------------------------------

fn directory_json(enabled: bool, plain_http: bool) -> Value {
    json!({
        "enabled": enabled,
        "extensions": true,
        "shared": true,
        "personal": false,
        "max_entries": 1000,
        "refresh_min": 60,
        "outside_prefix": "0",
        "updated_unix": null,
        "url_masked": true,
        "formats": [
            {"vendor": "yealink",
             "url": "https://pbx.example.org/_prov/<token>/dir/<mac>/yealink-interni.xml"},
            {"vendor": null,
             "url": "https://pbx.example.org/_prov/<token>/dir/<mac>/directory.json"}
        ],
        "plain_http": plain_http
    })
}

/// La scheda «Rubrica» (7): valori, avvisi, URL d'esempio con il token
/// mascherato; il modulo manda i campi del pannello.
#[test]
fn directory_tab_shows_the_settings_and_saves_them() {
    use yggdrasil_ui::phones::{
        DIRECTORY_CARD, DIRECTORY_ENABLE, DIRECTORY_MAX_ENTRIES, DIRECTORY_PLAIN_HTTP_WARNING,
        DIRECTORY_SAVED, DIRECTORY_SNOM_TBOOK_WARNING,
    };
    use yggdrasil_ui::server::DirectoryForm;

    let mut app = tenant(AccessLevel::Scrittura);
    open(&mut app, "Telefoni");
    press(&mut app, KeyCode::Char('7'));
    let now = app.now;
    assert!(app.on_tick(now).contains(&Action::Call {
        purpose: Purpose::Phones(PhonesCall::Directory),
        op: Op::DirectorySettingsGet,
    }));
    call(
        &mut app,
        PhonesCall::Directory,
        directory_json(false, false),
    );
    let out = screen(&app);
    for text in [
        DIRECTORY_CARD,
        &format!("{DIRECTORY_ENABLE}: No"),
        &format!("{DIRECTORY_MAX_ENTRIES}: 1000"),
        &DIRECTORY_SNOM_TBOOK_WARNING[..30],
        "yealink-interni.xml",
        "<token>",
    ] {
        assert!(out.contains(text), "manca «{text}»:\n{out}");
    }
    assert!(!out.contains(DIRECTORY_PLAIN_HTTP_WARNING), "{out}");
    call(&mut app, PhonesCall::Directory, directory_json(true, true));
    let out = screen(&app);
    assert!(out.contains(&format!("{DIRECTORY_ENABLE}: Sì")), "{out}");
    assert!(out.contains(DIRECTORY_PLAIN_HTTP_WARNING), "{out}");

    press(&mut app, KeyCode::Char('m'));
    let actions = press(&mut app, KeyCode::Enter);
    let [Action::Call { op, .. }] = actions.as_slice() else {
        panic!("atteso un solo comando: {actions:?}");
    };
    assert_eq!(
        *op,
        Op::DirectorySettingsSet {
            settings: DirectoryForm {
                enabled: "true".into(),
                extensions: "true".into(),
                shared: "true".into(),
                personal: "false".into(),
                max_entries: "1000".into(),
                refresh_min: "60".into(),
                outside_prefix: "0".into(),
            },
        }
    );
    app.on_reply(Purpose::Submit, Ok(directory_json(true, true)));
    assert!(screen(&app).contains(DIRECTORY_SAVED), "{}", screen(&app));
}

/// Un errore del server sul campo resta nel modulo, con il testo condiviso.
#[test]
fn directory_form_shows_the_server_error() {
    use yggdrasil_ui::phones::DIRECTORY_NO_LISTS;

    let mut app = tenant(AccessLevel::Scrittura);
    open(&mut app, "Telefoni");
    press(&mut app, KeyCode::Char('7'));
    call(&mut app, PhonesCall::Directory, directory_json(true, false));
    press(&mut app, KeyCode::Char('m'));
    press(&mut app, KeyCode::Enter);
    app.on_reply(
        Purpose::Submit,
        Err(yggdrasil_tui::ClientError::Manage(
            yggdrasil_tui::ManageError::at("enabled", DIRECTORY_NO_LISTS),
        )),
    );
    assert!(
        screen(&app).contains(DIRECTORY_NO_LISTS),
        "{}",
        screen(&app)
    );
}

/// Dettaglio del telefono: «Mai scaricata» con l'avviso, poi l'ultimo
/// scaricamento con «tagliata» e «ricerca» e l'avviso della rubrica
/// tagliata.
#[test]
fn detail_shows_the_last_directory_fetch() {
    use yggdrasil_ui::phones::{
        DIRECTORY_LAST, DIRECTORY_NEVER, DIRECTORY_NEVER_WARNING, DIRECTORY_SEARCH,
        DIRECTORY_TRUNCATED, DIRECTORY_TRUNCATED_WARNING,
    };

    let mut app = tenant(AccessLevel::Lettura);
    open(&mut app, "Telefoni");
    call(&mut app, PhonesCall::List, phones_json());
    press(&mut app, KeyCode::Enter);
    let mut detail = detail_json();
    detail["warnings"] = json!(["rubrica_mai_scaricata"]);
    detail["directory"] = json!({"formats": [
        {"name": "yealink-interni.xml",
         "url": "https://pbx.example.org/_prov/<token>/dir/805ec0aa1601/yealink-interni.xml"}
    ]});
    call(&mut app, PhonesCall::Detail, detail.clone());
    let out = screen(&app);
    assert!(
        out.contains(&format!("{DIRECTORY_LAST}: {DIRECTORY_NEVER}")),
        "{out}"
    );
    assert!(out.contains(&DIRECTORY_NEVER_WARNING[..40]), "{out}");

    detail["warnings"] = json!(["rubrica_tagliata"]);
    detail["last_directory"] = json!({
        "at": "2026-12-07T10:42:00Z", "ip": "192.0.2.10", "format": "yealink",
        "scheme": "https", "entries": 1000, "truncated": true, "search": true,
        "unchanged": false
    });
    call(&mut app, PhonesCall::Detail, detail);
    let out = screen(&app);
    for text in [
        "2026-12-07 10:42",
        "192.0.2.10",
        "Yealink",
        "1000 voci",
        DIRECTORY_TRUNCATED,
        DIRECTORY_SEARCH,
        &DIRECTORY_TRUNCATED_WARNING[..40],
    ] {
        assert!(out.contains(text), "manca «{text}»:\n{out}");
    }
}
