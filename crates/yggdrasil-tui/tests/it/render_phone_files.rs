//! File personalizzati e firmware nella TUI (Fase 3, pezzo 3, Task 9):
//! schede «File personalizzati» e «Firmware» della sezione Telefoni, la
//! sorgente in sola lettura con lo scorrimento e l'anteprima, il ritorno al
//! file generato con conferma, il firmware nel dettaglio del telefono e la
//! sezione di piattaforma «Firmware» (libreria, predefiniti, cancellazione
//! con conferma). Tutto a 100×30.

use std::path::PathBuf;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use serde_json::{Value, json};

use yggdrasil_tui::ui::phones::PhonesCall;
use yggdrasil_tui::ui::{Action, App, ConnectOutcome, Env, FieldKind, Overlay, Purpose};
use yggdrasil_tui::{FirmwareChoice, Identity, InitSystem, LogPaths, Op, Permissions, ServiceMode};
use yggdrasil_ui::phones::{
    CHOICE_OFF, CHOICE_PLATFORM, DEFAULTS_TITLE, ERROR_BADGE, FILE_MISSING_BADGE,
    FILE_TEMPLATE_BADGE, LAST_ERROR_TITLE, LIBRARY_TITLE, MODE_EXTRA, MODE_GENERATED,
    NO_FIRMWARE_VENDOR, PREVIEW_MASKED_NOTE, PREVIEW_WITHOUT_TEMPLATE, TAB_FILES, TAB_FIRMWARE,
    TEMPLATE_ERRORS_TITLE, TUI_SOURCE_READ_ONLY, TUI_UPLOAD_ELSEWHERE, WARNING_TEMPLATE_INVALID,
    delete_firmware_question, file_editor_title, firmware_missing_text, library_usage_label,
    reset_template_question,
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

/// Il contenuto come testo continuo (senza il menu a sinistra): le righe
/// lunghe vanno a capo.
fn flat(app: &App) -> String {
    screen(app)
        .lines()
        .map(|line| line.split_once('│').map_or(line, |(_, content)| content))
        .collect::<Vec<_>>()
        .join(" ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn shows(app: &App, text: &str) -> bool {
    let wanted = text.split_whitespace().collect::<Vec<_>>().join(" ");
    flat(app).contains(&wanted)
}

fn press(app: &mut App, code: KeyCode) -> Vec<Action> {
    app.handle_key(KeyEvent::new(code, KeyModifiers::NONE))
}

fn tick(app: &mut App) -> Vec<Action> {
    let now = app.now;
    app.on_tick(now)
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

fn phones_json() -> Value {
    json!([
        {
            "mac": "80:5e:c0:aa:16:01", "vendor": "yealink", "model": "T54W",
            "extension": "190", "label": null,
            "last_fetch_at": null, "last_fetch_ip": null, "last_fetch_scheme": null
        },
        {
            "mac": "00:04:13:aa:16:02", "vendor": "snom", "model": "D785",
            "extension": "191", "label": null,
            "last_fetch_at": null, "last_fetch_ip": null, "last_fetch_scheme": null
        }
    ])
}

/// `phone_files_list`: la forma della REST, senza sorgente.
fn files_json() -> Value {
    json!([
        {"vendor": "yealink", "model": "T54W", "mode": "extra",
         "updated_at": "2026-12-04T10:15:00Z", "error": true, "phones": 1}
    ])
}

/// Apre la scheda «File personalizzati» (la quinta) con i dati.
fn files_tab(phones: AccessLevel) -> App {
    let mut app = tenant(phones);
    open(&mut app, "Telefoni");
    let actions = press(&mut app, KeyCode::Char('5'));
    assert!(actions.is_empty(), "{actions:?}");
    tick(&mut app);
    call(&mut app, PhonesCall::Files, files_json());
    call(&mut app, PhonesCall::List, phones_json());
    app
}

fn source_json(lines: usize) -> Value {
    let source: Vec<String> = (1..=lines)
        .map(|n| format!("riga.sorgente.{n} = {n}"))
        .collect();
    json!({
        "vendor": "yealink", "model": "T54W", "mode": "extra",
        "source": source.join("\n"),
        "updated_at": "2026-12-04T10:15:00Z",
        "last_error": {"at": "2026-12-04T11:00:00Z", "mac": "80:5e:c0:aa:16:01",
                       "message": "riga 3: variabile sconosciuta"}
    })
}

#[test]
fn files_tab_lists_models_with_the_error_badge() {
    let mut app = tenant(AccessLevel::Lettura);
    open(&mut app, "Telefoni");
    press(&mut app, KeyCode::Char('5'));
    let actions = tick(&mut app);
    assert!(actions.contains(&Action::Call {
        purpose: Purpose::Phones(PhonesCall::Files),
        op: Op::PhoneFilesList,
    }));
    // I modelli in uso vengono dall'elenco dei telefoni.
    assert!(actions.contains(&Action::Call {
        purpose: Purpose::Phones(PhonesCall::List),
        op: Op::PhonesList,
    }));
    call(&mut app, PhonesCall::Files, files_json());
    call(&mut app, PhonesCall::List, phones_json());
    for text in [
        TAB_FILES,
        "Yealink T54W",
        MODE_EXTRA,
        ERROR_BADGE,
        "2026-12-04 10:15",
        "Snom D785",
        MODE_GENERATED,
    ] {
        assert!(shows(&app, text), "manca «{text}»:\n{}", screen(&app));
    }
}

/// Con solo `Lettura` non si apre la sorgente: non parte nessuna chiamata e
/// non c'è il tasto.
#[test]
fn reader_never_asks_for_the_source() {
    let mut app = files_tab(AccessLevel::Lettura);
    assert!(press(&mut app, KeyCode::Enter).is_empty());
    assert!(press(&mut app, KeyCode::Char('x')).is_empty());
    assert!(app.overlays.is_empty());
    assert!(!shows(&app, "sorgente"), "{}", screen(&app));
}

#[test]
fn source_is_read_only_scrolls_and_previews() {
    let mut app = files_tab(AccessLevel::Scrittura);
    let actions = press(&mut app, KeyCode::Enter);
    assert_eq!(
        actions,
        vec![Action::Call {
            purpose: Purpose::Phones(PhonesCall::FileSource),
            op: Op::PhoneFileGet {
                vendor: "yealink".into(),
                model: "T54W".into(),
            },
        }]
    );
    call(&mut app, PhonesCall::FileSource, source_json(80));
    for text in [
        &file_editor_title("Yealink T54W"),
        MODE_EXTRA,
        TUI_SOURCE_READ_ONLY,
        LAST_ERROR_TITLE,
        "80:5e:c0:aa:16:01",
        "riga.sorgente.1 = 1",
    ] {
        assert!(shows(&app, text), "manca «{text}»:\n{}", screen(&app));
    }
    assert!(!shows(&app, "riga.sorgente.70 = 70"));
    // Niente modifica della sorgente dalla TUI (spec §14).
    assert!(press(&mut app, KeyCode::Char('e')).is_empty());
    assert!(app.overlays.is_empty());
    for _ in 0..4 {
        press(&mut app, KeyCode::PageDown);
    }
    assert!(shows(&app, "riga.sorgente.70 = 70"), "{}", screen(&app));
    assert!(!shows(&app, "riga.sorgente.1 = 1"), "{}", screen(&app));

    // Anteprima per il telefono di esempio, poi per il telefono del modello.
    let actions = press(&mut app, KeyCode::Char('p'));
    assert_eq!(
        actions,
        vec![Action::Call {
            purpose: Purpose::Phones(PhonesCall::FilePreview),
            op: Op::PhoneFilePreview {
                vendor: "yealink".into(),
                model: "T54W".into(),
                mac: None,
            },
        }]
    );
    call(
        &mut app,
        PhonesCall::FilePreview,
        json!({
            "text": "account.1.password = ********\nriga.anteprima = 1",
            "errors": [{"line": 3, "message": "variabile sconosciuta"}],
            "warnings": []
        }),
    );
    for text in [
        PREVIEW_MASKED_NOTE,
        TEMPLATE_ERRORS_TITLE,
        "riga 3: variabile sconosciuta",
        "account.1.password = ********",
    ] {
        assert!(shows(&app, text), "manca «{text}»:\n{}", screen(&app));
    }
    press(&mut app, KeyCode::Char('t'));
    let actions = press(&mut app, KeyCode::Char('p'));
    assert_eq!(
        actions,
        vec![Action::Call {
            purpose: Purpose::Phones(PhonesCall::FilePreview),
            op: Op::PhoneFilePreview {
                vendor: "yealink".into(),
                model: "T54W".into(),
                mac: Some("80:5e:c0:aa:16:01".into()),
            },
        }]
    );
    // Esc torna all'elenco.
    press(&mut app, KeyCode::Esc);
    assert!(shows(&app, "Snom D785"), "{}", screen(&app));
}

#[test]
fn reset_to_the_generated_file_asks_for_confirmation() {
    let mut app = files_tab(AccessLevel::Scrittura);
    // Il modello senza file personalizzato non ha niente da ripristinare.
    press(&mut app, KeyCode::Down);
    assert!(press(&mut app, KeyCode::Char('x')).is_empty());
    assert!(app.overlays.is_empty());
    press(&mut app, KeyCode::Up);
    assert!(press(&mut app, KeyCode::Char('x')).is_empty());
    let Some(Overlay::Confirm(confirm)) = app.overlays.last() else {
        panic!("attesa la conferma");
    };
    assert_eq!(confirm.title, reset_template_question("Yealink T54W"));
    // Esc annulla senza inviare.
    assert!(press(&mut app, KeyCode::Esc).is_empty());
    assert!(app.overlays.is_empty());
    press(&mut app, KeyCode::Char('x'));
    let actions = press(&mut app, KeyCode::Enter);
    let [Action::Call { op, .. }] = actions.as_slice() else {
        panic!("atteso un solo comando: {actions:?}");
    };
    assert_eq!(
        *op,
        Op::PhoneFileDelete {
            vendor: "yealink".into(),
            model: "T54W".into(),
        }
    );
}

fn firmware_json() -> Value {
    json!([
        {"vendor": "yealink", "model": "T54W", "platform_default": "96.86.0.70",
         "choice": {"type": "version", "version": "96.86.0.80"},
         "effective": "96.86.0.80", "source": "tenant", "warning": null,
         "available": ["96.86.0.70", "96.86.0.80"], "phones": 2, "outdated": 1},
        {"vendor": "snom", "model": "D785", "platform_default": null,
         "choice": {"type": "version", "version": "10.1.2"},
         "effective": null, "source": "tenant",
         "warning": {"type": "firmware_mancante", "version": "10.1.2"},
         "available": [], "phones": 1, "outdated": 0}
    ])
}

#[test]
fn firmware_tab_lists_models_with_status_and_sets_the_choice() {
    let mut app = tenant(AccessLevel::Scrittura);
    open(&mut app, "Telefoni");
    press(&mut app, KeyCode::Char('6'));
    let actions = tick(&mut app);
    assert!(actions.contains(&Action::Call {
        purpose: Purpose::Phones(PhonesCall::Firmware),
        op: Op::FirmwareList,
    }));
    call(&mut app, PhonesCall::Firmware, firmware_json());
    for text in [
        TAB_FIRMWARE,
        "Yealink T54W",
        "96.86.0.70",
        "96.86.0.80",
        "Da aggiornare: 1",
        "Snom D785",
        &firmware_missing_text("10.1.2"),
        NO_FIRMWARE_VENDOR,
    ] {
        assert!(shows(&app, text), "manca «{text}»:\n{}", screen(&app));
    }
    // Scelta: dalla versione scelta si torna a «Come la piattaforma».
    assert!(press(&mut app, KeyCode::Char('m')).is_empty());
    let Some(Overlay::Form(form)) = app.overlays.last() else {
        panic!("atteso il modulo della scelta");
    };
    let field = form.form.field("choice").expect("campo della scelta");
    let FieldKind::Select(options) = &field.kind else {
        panic!("attesa una scelta: {field:?}");
    };
    let labels: Vec<&str> = options.iter().map(|(_, label)| label.as_str()).collect();
    assert_eq!(
        labels,
        [CHOICE_PLATFORM, CHOICE_OFF, "96.86.0.70", "96.86.0.80"]
    );
    for _ in 0..3 {
        press(&mut app, KeyCode::Left);
    }
    let actions = press(&mut app, KeyCode::Enter);
    let Some(Action::Call { op, .. }) = actions.first() else {
        panic!("attesa una chiamata: {actions:?}");
    };
    assert_eq!(
        *op,
        Op::FirmwareChoiceSet {
            vendor: "yealink".into(),
            model: "T54W".into(),
            choice: FirmwareChoice::Platform,
        }
    );
}

#[test]
fn firmware_choice_offers_the_library_versions() {
    let mut app = tenant(AccessLevel::Scrittura);
    open(&mut app, "Telefoni");
    press(&mut app, KeyCode::Char('6'));
    tick(&mut app);
    call(&mut app, PhonesCall::Firmware, firmware_json());
    press(&mut app, KeyCode::Char('m'));
    press(&mut app, KeyCode::Left);
    let actions = press(&mut app, KeyCode::Enter);
    let Some(Action::Call { op, .. }) = actions.first() else {
        panic!("attesa una chiamata: {actions:?}");
    };
    assert_eq!(
        *op,
        Op::FirmwareChoiceSet {
            vendor: "yealink".into(),
            model: "T54W".into(),
            choice: FirmwareChoice::Version {
                version: "96.86.0.70".into()
            },
        }
    );
}

#[test]
fn reader_sees_the_firmware_but_cannot_choose() {
    let mut app = tenant(AccessLevel::Lettura);
    open(&mut app, "Telefoni");
    press(&mut app, KeyCode::Char('6'));
    tick(&mut app);
    call(&mut app, PhonesCall::Firmware, firmware_json());
    assert!(shows(&app, "Yealink T54W"));
    assert!(press(&mut app, KeyCode::Char('m')).is_empty());
    assert!(app.overlays.is_empty());
}

#[test]
fn phone_detail_shows_firmware_file_badge_and_new_warnings() {
    let mut app = tenant(AccessLevel::Lettura);
    open(&mut app, "Telefoni");
    call(&mut app, PhonesCall::List, phones_json());
    press(&mut app, KeyCode::Enter);
    call(
        &mut app,
        PhonesCall::Detail,
        json!({
            "phone": {
                "mac": "80:5e:c0:aa:16:01", "vendor": "yealink", "model": "T54W",
                "extension": "190", "label": null,
                "last_fetch_at": null, "last_fetch_ip": null, "last_fetch_scheme": null
            },
            "transport": "udp",
            "last_fetch": null,
            "last_refused": null,
            "warnings": [
                "file_personalizzato_non_valido",
                {"type": "firmware_mancante", "version": "96.86.0.99"}
            ],
            "file_template": "extra",
            "firmware": {"desired": "96.86.0.80", "source": "tenant",
                         "current": "96.86.0.70", "status": "da_aggiornare"},
            "preview": "account.1.password = ********",
            "preview_without_template": true
        }),
    );
    // Solo `Lettura`: l'anteprima senza il file personalizzato, detto con il
    // testo condiviso (revisione finale, I1).
    let note = &PREVIEW_WITHOUT_TEMPLATE[..40];
    for text in [
        note,
        FILE_TEMPLATE_BADGE,
        "96.86.0.80",
        "96.86.0.70",
        "Da aggiornare",
        "Scelta del tenant",
        WARNING_TEMPLATE_INVALID,
        &firmware_missing_text("96.86.0.99"),
    ] {
        assert!(shows(&app, text), "manca «{text}»:\n{}", screen(&app));
    }
}

fn library_json() -> Value {
    json!({
        "entries": [
            {"short_id": "aaaaaaaaaaaaaaaa", "sha256": "a".repeat(64), "vendor": "yealink",
             "models": ["T54W", "T57W"], "version": "96.86.0.70", "file_name": "T54W-96.86.0.70.rom",
             "size": 5 * 1024 * 1024, "uploaded_at": "2026-12-04T09:00:00Z", "note": "stabile",
             "file_present": true,
             "used_by": [{"type": "platform", "model": "yealink/T54W"},
                         {"type": "tenant", "slug": "acme", "model": "yealink/T57W"}]},
            {"short_id": "bbbbbbbbbbbbbbbb", "sha256": "b".repeat(64), "vendor": "snom",
             "models": ["D785"], "version": "10.1.2", "file_name": "snomD785.bin",
             "size": 1024 * 1024, "uploaded_at": "2026-12-04T09:30:00Z", "note": null,
             "file_present": false, "used_by": []}
        ],
        "total_size": 6 * 1024 * 1024,
        "quota": 8u64 * 1024 * 1024 * 1024,
        "defaults": {"yealink/T54W": "96.86.0.70"}
    })
}

fn library_app() -> App {
    let mut app = platform();
    assert!(app.menu_labels().contains(&"Firmware"));
    let actions = open(&mut app, "Firmware");
    assert!(actions.contains(&Action::Call {
        purpose: Purpose::Firmware,
        op: Op::FirmwareLibrary,
    }));
    app.on_reply(Purpose::Firmware, Ok(library_json()));
    app
}

#[test]
fn platform_library_shows_entries_usage_and_defaults() {
    let app = library_app();
    for text in [
        LIBRARY_TITLE,
        "Yealink 96.86.0.70",
        "T54W, T57W",
        "5 MiB",
        "aaaaaaaaaaaaaaaa",
        "piattaforma yealink/T54W",
        "tenant acme (yealink/T57W)",
        "Snom 10.1.2",
        FILE_MISSING_BADGE,
        &library_usage_label(6 * 1024 * 1024, 8 * 1024 * 1024 * 1024),
        DEFAULTS_TITLE,
        TUI_UPLOAD_ELSEWHERE,
    ] {
        assert!(shows(&app, text), "manca «{text}»:\n{}", screen(&app));
    }
    // Nessun firmware della piattaforma è un firmware del tenant.
    let tenant = tenant(AccessLevel::Scrittura);
    assert!(!tenant.menu_labels().contains(&"Firmware"));
}

#[test]
fn platform_delete_asks_for_confirmation() {
    let mut app = library_app();
    assert!(press(&mut app, KeyCode::Char('x')).is_empty());
    let Some(Overlay::Confirm(confirm)) = app.overlays.last() else {
        panic!("attesa la conferma");
    };
    assert_eq!(
        confirm.title,
        delete_firmware_question("Yealink", "96.86.0.70")
    );
    assert!(
        confirm
            .lines
            .iter()
            .any(|l| l.contains("piattaforma yealink/T54W")),
        "{confirm:?}"
    );
    assert!(press(&mut app, KeyCode::Esc).is_empty());
    assert!(app.overlays.is_empty());
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::Char('x'));
    let actions = press(&mut app, KeyCode::Enter);
    let [Action::Call { op, .. }] = actions.as_slice() else {
        panic!("atteso un solo comando: {actions:?}");
    };
    assert_eq!(
        *op,
        Op::FirmwareDelete {
            short_id: "bbbbbbbbbbbbbbbb".into()
        }
    );
}

#[test]
fn platform_default_is_chosen_from_the_library() {
    let mut app = library_app();
    // Le voci, poi i modelli dei predefiniti: Yealink T54W, T57W, Snom D785.
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::Down);
    assert!(press(&mut app, KeyCode::Char('m')).is_empty());
    assert!(matches!(app.overlays.last(), Some(Overlay::Form(_))));
    // Da «96.86.0.70» a «Nessuno».
    press(&mut app, KeyCode::Left);
    let actions = press(&mut app, KeyCode::Enter);
    let Some(Action::Call { op, .. }) = actions.first() else {
        panic!("attesa una chiamata: {actions:?}");
    };
    assert_eq!(
        *op,
        Op::FirmwareDefaultSet {
            vendor: "yealink".into(),
            model: "T54W".into(),
            version: None,
        }
    );
    // Su una voce della libreria «m» non apre niente.
    let mut app = library_app();
    assert!(press(&mut app, KeyCode::Char('m')).is_empty());
    assert!(app.overlays.is_empty());
}
