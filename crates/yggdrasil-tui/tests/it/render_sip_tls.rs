//! SIP cifrato nella TUI (Fase 3, pezzo 4, Task 9): la vista di piattaforma
//! (attivo, spento, senza fonte, con errore), la conferma dello spegnimento
//! con i riferimenti, il campo «Cifratura» dell'interno, trasporto e
//! cifratura del trunk e gli avvisi del ripristino. Tutto a 80×24.

use std::path::PathBuf;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use serde_json::Value;

use yggdrasil_tui::ui::{Action, App, ConnectOutcome, Env, Fetch, Purpose, Section};
use yggdrasil_tui::{Identity, InitSystem, LogPaths, Op, Permissions, ServiceMode};
use yggdrasil_ui::security::{
    CONFIRM_DISABLE, CONFIRM_RESTART, DISABLED_TOAST, ENABLED_TOAST, NO_SOURCE, NO_SOURCE_TITLE,
    RELOADED_TOAST, RESTART_PENDING_TITLE, SIP_TLS_IN_USE, SIP_TLS_TITLE, TLS_OFF_NOTE,
};
use yggdrasil_ui::server::{
    AccessLevel, ExtensionChoices, ExtensionDetail, ExtensionDevices, ExtensionList, ExtensionRow,
    ManageError, RegistrationState, RestoreDoneView, SipTlsCertView, SipTlsErrorView, SipTlsUseRow,
    SipTlsView, TrunkDetail, TrunkInput, TrunkList, TrunkMode, TrunkRow, TrunkStatus,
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
        must_change_password: false,
        tenant: "acme".into(),
        username: "mario".into(),
        permissions: Permissions::all(AccessLevel::Scrittura),
    }));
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

fn json<T: serde::Serialize>(value: &T) -> Value {
    serde_json::to_value(value).expect("json")
}

fn status(app: &mut App, view: &SipTlsView) {
    app.on_reply(Purpose::SipTls, Ok(json(view)));
}

/// L'unica azione deve essere un comando: purpose e operazione.
fn command(actions: &[Action]) -> (Purpose, Op) {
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

fn cert(days_left: i64) -> SipTlsCertView {
    SipTlsCertView {
        short: "a1b2c3d4e5f60718".into(),
        source: "panel".into(),
        subject: "CN=pbx.example.com".into(),
        issuer: "CN=Example CA".into(),
        sans: vec!["pbx.example.com".into(), "203.0.113.10".into()],
        not_before_unix: 1_764_000_000,
        not_after_unix: 1_771_000_000,
        installed_unix: 1_764_100_000,
        days_left,
    }
}

fn active() -> SipTlsView {
    SipTlsView {
        enabled: true,
        source: Some("panel".into()),
        active: Some(cert(80)),
        last_error: None,
        next_check_unix: Some(1_764_200_000),
        ca_bundle: true,
        references: Vec::new(),
        restart_pending: false,
    }
}

fn in_use() -> Vec<SipTlsUseRow> {
    vec![
        SipTlsUseRow {
            tenant: "acme".into(),
            extensions: 3,
            phones: 2,
            trunks: 0,
        },
        SipTlsUseRow {
            tenant: "beta".into(),
            extensions: 0,
            phones: 0,
            trunks: 1,
        },
    ]
}

// --- Vista di piattaforma ---------------------------------------------------

#[test]
fn the_entry_is_only_in_the_platform_menu() {
    assert!(platform().menu_labels().contains(&SIP_TLS_TITLE));
    assert!(!tenant().menu_labels().contains(&SIP_TLS_TITLE));
}

#[test]
fn opening_the_section_asks_for_the_status() {
    let mut app = platform();
    let actions = open(&mut app, SIP_TLS_TITLE);
    assert!(
        actions.iter().any(|action| matches!(
            action,
            Action::Call {
                purpose: Purpose::SipTls,
                op: Op::SipTlsGet
            }
        )),
        "{actions:?}"
    );
}

#[test]
fn the_active_state_shows_the_certificate_and_the_expiry() {
    let mut app = platform();
    open(&mut app, SIP_TLS_TITLE);
    status(&mut app, &active());
    let out = screen(&app);
    assert!(out.contains("Stato: Attivo"), "{out}");
    assert!(out.contains("CN=pbx.example.com"), "{out}");
    assert!(out.contains("203.0.113.10"), "{out}");
    assert!(out.contains("scade fra 80 giorni"), "{out}");
    assert!(out.contains("a1b2c3d4e5f60718"), "{out}");
    assert!(!out.contains("PRIVATE KEY"), "{out}");
}

#[test]
fn the_off_state_with_a_source_can_be_turned_on() {
    let mut app = platform();
    open(&mut app, SIP_TLS_TITLE);
    status(
        &mut app,
        &SipTlsView {
            enabled: false,
            active: None,
            next_check_unix: None,
            ..active()
        },
    );
    let out = screen(&app);
    assert!(out.contains("Stato: Spento"), "{out}");
    assert!(out.contains("Nessun certificato installato"), "{out}");
    // L'accensione non chiede conferma e non riavvia.
    let (purpose, op) = command(&press(&mut app, KeyCode::Char('a')));
    assert_eq!(
        op,
        Op::SipTlsSet {
            enabled: true,
            restart: false
        }
    );
    app.on_reply(purpose, Ok(Value::Null));
    assert!(screen(&app).contains(ENABLED_TOAST), "{}", screen(&app));
}

#[test]
fn without_a_source_the_help_is_shown_and_it_cannot_be_turned_on() {
    let mut app = platform();
    open(&mut app, SIP_TLS_TITLE);
    status(
        &mut app,
        &SipTlsView {
            enabled: false,
            source: None,
            active: None,
            next_check_unix: None,
            ..active()
        },
    );
    let out = screen(&app);
    assert!(out.contains(NO_SOURCE_TITLE), "{out}");
    assert!(out.contains("[sip_tls]"), "{out}");
    assert!(press(&mut app, KeyCode::Char('a')).is_empty());
    assert!(screen(&app).contains(&NO_SOURCE[..30]), "{}", screen(&app));
    // Nemmeno «Ricarica ora».
    assert!(press(&mut app, KeyCode::Char('r')).is_empty());
}

#[test]
fn the_last_error_and_the_pending_restart_are_shown() {
    let mut app = platform();
    open(&mut app, SIP_TLS_TITLE);
    status(
        &mut app,
        &SipTlsView {
            enabled: false,
            active: None,
            last_error: Some(SipTlsErrorView {
                at_unix: 1_764_300_000,
                message: "La chiave non corrisponde al certificato".into(),
            }),
            restart_pending: true,
            ..active()
        },
    );
    let out = screen(&app);
    assert!(out.contains("Ultimo errore"), "{out}");
    assert!(
        out.contains("La chiave non corrisponde al certificato"),
        "{out}"
    );
    assert!(out.contains(RESTART_PENDING_TITLE), "{out}");
}

#[test]
fn reload_now_is_a_command() {
    let mut app = platform();
    open(&mut app, SIP_TLS_TITLE);
    status(&mut app, &active());
    let (purpose, op) = command(&press(&mut app, KeyCode::Char('r')));
    assert_eq!(op, Op::SipTlsReload);
    app.on_reply(purpose, Ok(Value::Null));
    assert!(screen(&app).contains(RELOADED_TOAST), "{}", screen(&app));
}

#[test]
fn a_failed_command_shows_the_service_message() {
    let mut app = platform();
    open(&mut app, SIP_TLS_TITLE);
    status(&mut app, &active());
    press(&mut app, KeyCode::Char('r'));
    app.on_reply(
        Purpose::Command(0),
        Err(yggdrasil_tui::ClientError::Manage(ManageError::general(
            "Ricarica di Asterisk non riuscita",
        ))),
    );
    assert!(screen(&app).contains("Ricarica di Asterisk non riuscita"));
}

// --- Spegnimento ------------------------------------------------------------

#[test]
fn turning_off_needs_the_confirmation_of_the_restart() {
    let mut app = platform();
    open(&mut app, SIP_TLS_TITLE);
    status(&mut app, &active());
    assert!(press(&mut app, KeyCode::Char('a')).is_empty());
    let out = screen(&app);
    assert!(out.contains("Spegnere il SIP cifrato?"), "{out}");
    assert!(out.contains(&CONFIRM_RESTART[..40]), "{out}");
    assert!(out.contains("Spegni e riavvia Asterisk"), "{out}");
    assert!(CONFIRM_DISABLE.starts_with("Spegnere"));
    // Esc annulla senza chiamare nulla.
    assert!(press(&mut app, KeyCode::Esc).is_empty());
    assert!(press(&mut app, KeyCode::Char('a')).is_empty());
    let (purpose, op) = command(&press(&mut app, KeyCode::Enter));
    assert_eq!(
        op,
        Op::SipTlsSet {
            enabled: false,
            restart: true
        }
    );
    app.on_reply(purpose, Ok(Value::Null));
    assert!(screen(&app).contains(DISABLED_TOAST));
}

#[test]
fn turning_off_with_tenants_in_use_lists_them_and_does_not_call() {
    let mut app = platform();
    open(&mut app, SIP_TLS_TITLE);
    status(
        &mut app,
        &SipTlsView {
            references: in_use(),
            ..active()
        },
    );
    assert!(press(&mut app, KeyCode::Char('a')).is_empty());
    let out = screen(&app);
    assert!(out.contains(&SIP_TLS_IN_USE[..40]), "{out}");
    assert!(
        out.contains("acme: 3 interni, 2 telefoni, 0 trunk"),
        "{out}"
    );
    assert!(
        out.contains("beta: 0 interni, 0 telefoni, 1 trunk"),
        "{out}"
    );
    // Solo «chiudi»: nessuna chiamata, nemmeno con Invio.
    assert!(press(&mut app, KeyCode::Enter).is_empty());
    assert!(app.overlays.is_empty());
}

#[test]
fn the_tenants_in_use_are_listed_in_the_view() {
    let mut app = platform();
    open(&mut app, SIP_TLS_TITLE);
    status(
        &mut app,
        &SipTlsView {
            enabled: true,
            active: None,
            next_check_unix: None,
            references: in_use(),
            ..active()
        },
    );
    let out = screen(&app);
    assert!(out.contains("acme: 3 interni"), "{out}");
    assert!(out.contains("beta: 0 interni"), "{out}");
}

// --- Moduli del tenant ------------------------------------------------------

fn open_new_extension(tls_available: bool) -> App {
    let mut app = tenant();
    open(&mut app, "Interni");
    app.on_reply(
        Purpose::Manage(Section::Extensions, Fetch::List),
        Ok(json(&ExtensionList {
            rows: vec![ExtensionRow {
                number: "100".into(),
                display_name: "Anna".into(),
                outbound_caller_id: None,
                registration: RegistrationState::Registered,
                active_calls: None,
                encryption: "nessuna".into(),
            }],
            registration_available: true,
            calls: yggdrasil_ui::server::CallsAvailability::Hidden,
        })),
    );
    press(&mut app, KeyCode::Char('n'));
    app.on_reply(
        Purpose::Manage(Section::Extensions, Fetch::NewForm),
        Ok(json(&ExtensionChoices {
            tls_available,
            ..ExtensionChoices::default()
        })),
    );
    app
}

#[test]
fn the_extension_form_has_the_encryption_field_and_its_note_when_tls_is_off() {
    let app = open_new_extension(false);
    let out = screen(&app);
    assert!(out.contains("Cifratura"), "{out}");
    assert!(out.contains("Nessuna"), "{out}");
    assert!(out.contains(&TLS_OFF_NOTE[..40]), "{out}");
    let app = open_new_extension(true);
    assert!(!screen(&app).contains(&TLS_OFF_NOTE[..40]));
}

#[test]
fn the_chosen_encryption_goes_in_the_create_operation() {
    let mut app = open_new_extension(true);
    for c in "101".chars() {
        press(&mut app, KeyCode::Char(c));
    }
    press(&mut app, KeyCode::Tab);
    for c in "Luca".chars() {
        press(&mut app, KeyCode::Char(c));
    }
    press(&mut app, KeyCode::Tab);
    press(&mut app, KeyCode::Tab);
    // Cifratura: Nessuna → Preferita → Obbligatoria.
    press(&mut app, KeyCode::Right);
    press(&mut app, KeyCode::Right);
    let out = screen(&app);
    assert!(out.contains("Solo TLS e solo SRTP"), "{out}");
    let actions = press(&mut app, KeyCode::Enter);
    let [
        Action::Call {
            purpose: Purpose::Submit,
            op: Op::ExtensionCreate { input },
        },
    ] = actions.as_slice()
    else {
        panic!("atteso l'invio del modulo, ottenuto {actions:?}");
    };
    assert_eq!(input.number, "101");
    assert_eq!(input.encryption, "obbligatoria");
}

#[test]
fn the_extension_detail_shows_the_encryption() {
    let mut app = tenant();
    open(&mut app, "Interni");
    app.on_reply(
        Purpose::Manage(Section::Extensions, Fetch::List),
        Ok(json(&ExtensionList {
            rows: vec![ExtensionRow {
                number: "100".into(),
                display_name: "Anna".into(),
                outbound_caller_id: None,
                registration: RegistrationState::Registered,
                active_calls: None,
                encryption: "preferita".into(),
            }],
            registration_available: true,
            calls: yggdrasil_ui::server::CallsAvailability::Hidden,
        })),
    );
    let opened = press(&mut app, KeyCode::Enter);
    let detail = opened
        .iter()
        .find_map(|action| match action {
            Action::Call {
                purpose: purpose @ Purpose::Manage(Section::Extensions, Fetch::Detail(_)),
                ..
            } => Some(*purpose),
            _ => None,
        })
        .expect("lettura del dettaglio");
    app.on_reply(
        detail,
        Ok(json(&Some(ExtensionDetail {
            user: None,
            number: "100".into(),
            display_name: "Anna".into(),
            sip_username: "acme-100".into(),
            outbound_caller_id: None,
            sip_server: None,
            sip_port: 5060,
            registration: RegistrationState::Registered,
            active_calls: None,
            calls: yggdrasil_ui::server::CallsAvailability::Hidden,
            devices: ExtensionDevices::default(),
            encryption: "preferita".into(),
            webrtc: false,
        }))),
    );
    let out = screen(&app);
    assert!(out.contains("Cifratura: Preferita"), "{out}");
}

fn focus(app: &mut App, name: &str) {
    if let Some(yggdrasil_tui::ui::Overlay::Form(overlay)) = app.overlays.last_mut() {
        overlay.form.focus(name);
    }
}

fn open_trunk_form(edit: bool) -> App {
    let mut app = tenant();
    open(&mut app, "Trunk");
    app.on_reply(
        Purpose::Manage(Section::Trunks, Fetch::List),
        Ok(json(&TrunkList {
            rows: vec![TrunkRow {
                name: "provider".into(),
                display_name: "Provider".into(),
                host: "203.0.113.9".into(),
                port: 5061,
                auth_mode: TrunkMode::Ip,
                caller_id: None,
                status: TrunkStatus::Approved,
            }],
            registration_available: true,
        })),
    );
    if edit {
        press(&mut app, KeyCode::Char('e'));
        app.on_reply(
            Purpose::Manage(Section::Trunks, Fetch::EditForm),
            Ok(json(&Some(TrunkDetail {
                accepts_foreign_cli: false,
                name: "provider".into(),
                display_name: "Provider".into(),
                host: "203.0.113.9".into(),
                port: 5061,
                auth_mode: TrunkMode::Ip,
                username: String::new(),
                caller_id: None,
                status: TrunkStatus::Approved,
                rejection_reason: None,
                password_set: false,
                used_by: None,
                transport: "tls".into(),
                encryption: "preferita".into(),
            }))),
        );
    } else {
        press(&mut app, KeyCode::Char('n'));
    }
    app
}

#[test]
fn the_trunk_form_has_the_transport_and_the_encryption() {
    let app = open_trunk_form(true);
    let mut app = app;
    // I campi nuovi sono in fondo: si scorre fino a loro.
    for _ in 0..8 {
        press(&mut app, KeyCode::Tab);
    }
    let out = screen(&app);
    assert!(out.contains("Trasporto"), "{out}");
    assert!(out.contains("TLS"), "{out}");
    assert!(out.contains("Cifratura"), "{out}");
    assert!(out.contains("Preferita"), "{out}");
    let actions = press(&mut app, KeyCode::Enter);
    let [
        Action::Call {
            purpose: Purpose::Submit,
            op: Op::TrunkUpdate { input },
        },
    ] = actions.as_slice()
    else {
        panic!("atteso l'invio del modulo, ottenuto {actions:?}");
    };
    assert_eq!(input.transport, "tls");
    assert_eq!(input.encryption, "preferita");
    assert_eq!(input.port, "5061");
}

#[test]
fn a_new_trunk_on_tls_moves_the_default_port() {
    let mut app = open_trunk_form(false);
    let typed = |app: &mut App, text: &str| {
        for c in text.chars() {
            press(app, KeyCode::Char(c));
        }
    };
    typed(&mut app, "tlsprov");
    press(&mut app, KeyCode::Tab);
    typed(&mut app, "Provider TLS");
    press(&mut app, KeyCode::Tab);
    // Autenticazione: per IP (non serve la password).
    press(&mut app, KeyCode::Right);
    press(&mut app, KeyCode::Tab);
    typed(&mut app, "203.0.113.20");
    // Trasporto: TLS.
    focus(&mut app, "transport");
    press(&mut app, KeyCode::Right);
    let actions = press(&mut app, KeyCode::Enter);
    let [
        Action::Call {
            purpose: Purpose::Submit,
            op: Op::TrunkCreate { input },
        },
    ] = actions.as_slice()
    else {
        panic!("atteso l'invio del modulo, ottenuto {actions:?}");
    };
    assert_eq!(input.transport, "tls");
    assert_eq!(input.port, "5061");
    assert_eq!(input.encryption, "nessuna");
    let _: &TrunkInput = input;
}

// --- Ripristino -------------------------------------------------------------

#[test]
fn the_restore_warnings_are_shown() {
    use yggdrasil_ui::server::{BackupFileRow, BackupSettingsView, BackupStatusView};
    let mut app = platform();
    open(&mut app, "Backup");
    app.on_reply(
        Purpose::Backup(yggdrasil_tui::ui::backup::BackupCall::Status),
        Ok(json(&BackupStatusView {
            impostazioni: BackupSettingsView {
                pianificato: false,
                ora: "03:15".into(),
                conserva: 7,
                includi_segreterie: false,
            },
            chiave_salvata: true,
            ultimo_esito: None,
            prossimo_unix: None,
            file: vec![BackupFileRow {
                nome: "yggdrasil-20261203-101500-manuale.yggbak".into(),
                dimensione: 1024,
                creato_unix: Some(1_764_756_900),
                tipo: Some("manuale".into()),
                tenants: vec!["acme".into()],
                segreterie: Some(false),
                versione: None,
                leggibile: true,
            }],
            disabled: false,
        })),
    );
    press(&mut app, KeyCode::Char('r'));
    press(&mut app, KeyCode::Tab);
    for c in "acme".chars() {
        press(&mut app, KeyCode::Char(c));
    }
    press(&mut app, KeyCode::Enter);
    app.on_reply(
        Purpose::Submit,
        Ok(json(&RestoreDoneView {
            tenant: "acme".into(),
            nome: "yggdrasil-20261203-101500-manuale.yggbak".into(),
            backup_di_sicurezza: "yggdrasil-20261203-110000-prima_del_ripristino.yggbak".into(),
            avvisi: vec!["Il tenant usa il SIP cifrato ma la piattaforma lo ha spento".into()],
        })),
    );
    let out = screen(&app);
    assert!(out.contains("Tenant acme ripristinato"), "{out}");
    assert!(out.contains("usa il SIP cifrato"), "{out}");
    assert!(out.contains("Ripristino da completare"), "{out}");
}
