//! Backup nella TUI (Fase 2, pezzo 8, Task 8): voce solo nel menu di
//! piattaforma, stato con l'avviso «chiave non salvata», elenco dei file,
//! esegui ora, cancella, ripristina un tenant con lo slug digitato e
//! impostazioni. Niente download e niente chiave di recupero. Tutto a 80×24.

use std::path::PathBuf;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use serde_json::Value;

use yggdrasil_tui::ui::{Action, App, ConnectOutcome, Env, Purpose, Section, backup::BackupCall};
use yggdrasil_tui::{
    ClientError, Identity, InitSystem, LogPaths, ManageError, Op, Permissions, ServiceMode,
};
use yggdrasil_ui::backup::{
    BUSY, CONFIRM_RUN, DISABLED_NOTICE, INVALID_KEEP, KEY_NOT_SAVED, RESTORE_NO_TENANTS,
    SLUG_MISMATCH,
};
use yggdrasil_ui::server::{
    AccessLevel, BackupFileRow, BackupOutcomeView, BackupSettingsView, BackupStatusView,
    RestoreDoneView,
};

const MANUAL: &str = "yggdrasil-20261203-101500-manuale.yggbak";
const BROKEN: &str = "yggdrasil-20261202-023000-pianificato.yggbak";
const SAFETY: &str = "yggdrasil-20261203-110000-prima_del_ripristino.yggbak";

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
        must_change_password: false,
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

fn only_call(actions: &[Action]) -> (Purpose, Op) {
    match actions {
        [Action::Call { purpose, op }] => (*purpose, op.clone()),
        other => panic!("attesa una sola chiamata, ottenuto {other:?}"),
    }
}

fn status(key_saved: bool) -> BackupStatusView {
    BackupStatusView {
        impostazioni: BackupSettingsView::default(),
        chiave_salvata: key_saved,
        ultimo_esito: Some(BackupOutcomeView {
            at_unix: 1_796_292_900,
            riuscito: true,
            durata_ms: 12_400,
            dimensione: Some(12_300_000),
            file: Some(MANUAL.into()),
            errore: None,
        }),
        prossimo_unix: Some(1_796_351_400),
        file: vec![
            BackupFileRow {
                nome: MANUAL.into(),
                tipo: Some("manuale".into()),
                creato_unix: Some(1_796_292_900),
                dimensione: 12_300_000,
                versione: Some("0.1.0".into()),
                tenants: vec!["acme".into(), "beta".into()],
                segreterie: Some(true),
                leggibile: true,
            },
            BackupFileRow {
                nome: BROKEN.into(),
                tipo: None,
                creato_unix: None,
                dimensione: 2048,
                versione: None,
                tenants: Vec::new(),
                segreterie: None,
                leggibile: false,
            },
        ],
        disabled: false,
    }
}

/// Apre la sezione Backup e le dà lo stato.
fn opened(key_saved: bool) -> App {
    let mut app = platform();
    let actions = open(&mut app, "Backup");
    assert!(
        actions.contains(&Action::Call {
            purpose: Purpose::Backup(BackupCall::Status),
            op: Op::PlatformBackupStatus,
        }),
        "{actions:?}"
    );
    app.on_reply(
        Purpose::Backup(BackupCall::Status),
        Ok(json(&status(key_saved))),
    );
    app
}

#[test]
fn disabled_status_shows_notice_instead_of_key_warning() {
    let mut app = platform();
    open(&mut app, "Backup");
    let mut view = status(false);
    view.disabled = true;
    view.file.clear();
    app.on_reply(Purpose::Backup(BackupCall::Status), Ok(json(&view)));
    let out = screen(&app);
    let (notice, _) = DISABLED_NOTICE.split_at(30);
    assert!(out.contains(notice), "{out}");
    let (warning, _) = KEY_NOT_SAVED.split_at(30);
    assert!(!out.contains(warning), "{out}");
}

#[test]
fn backup_menu_only_for_platform() {
    let app = platform();
    assert!(
        app.menu_labels().contains(&"Backup"),
        "{:?}",
        app.menu_labels()
    );
    assert_eq!(Section::Backup.label(), "Backup");
    let app = tenant();
    assert!(
        !app.menu_labels().contains(&"Backup"),
        "{:?}",
        app.menu_labels()
    );
}

#[test]
fn status_list_and_key_warning() {
    let app = opened(false);
    let out = screen(&app);
    let (warning, _) = KEY_NOT_SAVED.split_at(30);
    for text in [
        "Ultimo backup",
        "Riuscito",
        "12 s",
        "Prossimo backup",
        warning,
        "Backup (2)",
        "Manuale",
        "acme, beta",
        "Illeggibile",
    ] {
        assert!(out.contains(text), "manca {text}:\n{out}");
    }
    // Niente download né chiave di recupero fra i tasti della TUI (il
    // suggerimento nomina solo dove leggerla).
    let keys = out.lines().last().expect("riga dei tasti");
    assert!(keys.contains("esegui ora"), "{keys}");
    for text in ["scarica", "chiave", "copia"] {
        assert!(!keys.to_lowercase().contains(text), "c'è {text}: {keys}");
    }
    assert!(out.contains("yggdrasil backup chiave"), "{out}");

    let app = opened(true);
    let out = screen(&app);
    assert!(!out.contains(warning), "{out}");
    assert!(out.contains("Manuale"), "{out}");
}

#[test]
fn run_now_confirms_and_reports_the_name() {
    let mut app = opened(true);
    assert!(press(&mut app, KeyCode::Char('e')).is_empty());
    let (start, _) = CONFIRM_RUN.split_at(30);
    assert!(screen(&app).contains(start), "{}", screen(&app));
    let (purpose, op) = only_call(&press(&mut app, KeyCode::Enter));
    assert_eq!(purpose, Purpose::Backup(BackupCall::Run));
    assert_eq!(op, Op::PlatformBackupRun);
    app.on_reply(purpose, Ok(Value::String(MANUAL.into())));
    let out = screen(&app);
    assert!(
        out.contains(&format!("✓ Backup avviato: {MANUAL}")),
        "{out}"
    );

    // Un backup già in corso: il testo condiviso.
    press(&mut app, KeyCode::Char('e'));
    let (purpose, _) = only_call(&press(&mut app, KeyCode::Enter));
    app.on_reply(
        purpose,
        Err(ClientError::Manage(ManageError::general(BUSY))),
    );
    let (busy, _) = BUSY.split_at(30);
    assert!(screen(&app).contains(busy), "{}", screen(&app));
}

#[test]
fn delete_asks_and_calls_the_service() {
    let mut app = opened(true);
    assert!(press(&mut app, KeyCode::Char('x')).is_empty());
    let out = screen(&app);
    assert!(out.contains("Cancellare il backup"), "{out}");
    let (purpose, op) = only_call(&press(&mut app, KeyCode::Enter));
    assert!(matches!(purpose, Purpose::Command(_)), "{purpose:?}");
    assert_eq!(
        op,
        Op::PlatformBackupDelete {
            name: MANUAL.into()
        }
    );
    app.on_reply(purpose, Ok(Value::Null));
    assert!(screen(&app).contains("✓ Backup cancellato"));
}

#[test]
fn restore_needs_the_typed_slug() {
    let mut app = opened(true);
    assert!(press(&mut app, KeyCode::Char('r')).is_empty());
    let out = screen(&app);
    assert!(out.contains("Ripristinare il tenant acme"), "{out}");
    // Il secondo tenant del backup.
    press(&mut app, KeyCode::Right);
    assert!(
        screen(&app).contains("Ripristinare il tenant beta"),
        "{}",
        screen(&app)
    );
    press(&mut app, KeyCode::Tab);
    type_text(&mut app, "acme");
    assert!(press(&mut app, KeyCode::Enter).is_empty());
    // Il testo condiviso va a capo nella finestra: ne basta l'inizio.
    let (mismatch, _) = SLUG_MISMATCH.split_at(20);
    assert!(screen(&app).contains(mismatch), "{}", screen(&app));
    for _ in 0..4 {
        press(&mut app, KeyCode::Backspace);
    }
    type_text(&mut app, " beta ");
    let (purpose, op) = only_call(&press(&mut app, KeyCode::Enter));
    assert_eq!(purpose, Purpose::Submit);
    assert_eq!(
        op,
        Op::PlatformBackupRestore {
            name: MANUAL.into(),
            tenant: "beta".into(),
        }
    );
    app.on_reply(
        Purpose::Submit,
        Ok(json(&RestoreDoneView {
            tenant: "beta".into(),
            nome: MANUAL.into(),
            backup_di_sicurezza: SAFETY.into(),
            avvisi: Vec::new(),
        })),
    );
    let out = screen(&app);
    assert!(out.contains("✓ Tenant beta ripristinato"), "{out}");
    assert!(app.overlays.is_empty());

    // Un file senza tenant (illeggibile): niente da ripristinare.
    press(&mut app, KeyCode::Down);
    assert!(press(&mut app, KeyCode::Char('r')).is_empty());
    assert!(app.overlays.is_empty());
    let (none, _) = RESTORE_NO_TENANTS.split_at(30);
    assert!(screen(&app).contains(none), "{}", screen(&app));
}

#[test]
fn settings_are_validated_with_the_shared_texts() {
    let mut app = opened(true);
    assert!(press(&mut app, KeyCode::Char('i')).is_empty());
    // Pianificato, ora, conserva.
    press(&mut app, KeyCode::Tab);
    press(&mut app, KeyCode::Tab);
    press(&mut app, KeyCode::Backspace);
    type_text(&mut app, "0");
    assert!(press(&mut app, KeyCode::Enter).is_empty());
    let (keep, _) = INVALID_KEEP.split_at(25);
    assert!(screen(&app).contains(keep), "{}", screen(&app));
    press(&mut app, KeyCode::Backspace);
    type_text(&mut app, "14");
    let (purpose, op) = only_call(&press(&mut app, KeyCode::Enter));
    assert_eq!(purpose, Purpose::Submit);
    assert_eq!(
        op,
        Op::PlatformBackupSettingsSet {
            input: BackupSettingsView {
                conserva: 14,
                ..BackupSettingsView::default()
            },
        }
    );
    app.on_reply(Purpose::Submit, Ok(Value::Null));
    assert!(screen(&app).contains("✓ Impostazioni dei backup salvate"));
}
