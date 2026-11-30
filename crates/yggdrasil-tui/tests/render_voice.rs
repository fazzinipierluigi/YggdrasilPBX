//! Segreteria e conferenze nella TUI: viste a 80×24, chiamante mascherato,
//! permessi dei tasti, operazioni inviate e conferme. Nessun audio.

use std::path::PathBuf;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use serde_json::Value;

use yggdrasil_tui::ui::{Action, App, ConnectOutcome, Env, Fetch, Overlay, Purpose, Section};
use yggdrasil_tui::{
    ClientError, ConferenceLive, ConferenceRoomRow, Identity, InitSystem, LiveParticipant,
    LogPaths, MailFolder, ManageError, MessageRef, Op, ParticipantAction, Permissions, Role,
    RoomAction, ServiceMode, VoicemailBoxRow, VoicemailMessage,
};
use yggdrasil_ui::server::AccessLevel;

fn env() -> Env {
    Env {
        is_root: false,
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

fn tenant(level: AccessLevel) -> App {
    let mut app = App::new(env());
    app.start();
    app.on_connect(ConnectOutcome::Connected(ServiceMode::Normal));
    app.on_login(Ok(Identity::Tenant {
        tenant: "acme".into(),
        username: "mario".into(),
        permissions: Permissions {
            voicemail: level,
            conferences: level,
            ..Permissions::default()
        },
        recordings: AccessLevel::Nessuno,
    }));
    app
}

fn open(app: &mut App, label: &str) {
    let index = app
        .menu_labels()
        .iter()
        .position(|l| *l == label)
        .expect("voce nel menu");
    for _ in 0..index {
        press(app, KeyCode::Down);
    }
    press(app, KeyCode::Enter);
    press(app, KeyCode::Tab);
}

fn reply(app: &mut App, section: Section, fetch: Fetch, value: Value) -> Vec<Action> {
    app.on_reply(Purpose::Manage(section, fetch), Ok(value))
}

fn to_json<T: serde::Serialize>(value: &T) -> Value {
    serde_json::to_value(value).expect("json")
}

fn ops(actions: &[Action]) -> Vec<Op> {
    actions
        .iter()
        .filter_map(|action| match action {
            Action::Call { op, .. } => Some(op.clone()),
            _ => None,
        })
        .collect()
}

// --- Segreteria ---------------------------------------------------------------

fn message(index: u32, folder: MailFolder, caller: &str) -> VoicemailMessage {
    VoicemailMessage {
        id: format!("id-{index}"),
        folder,
        index,
        caller: Some(caller.to_string()),
        caller_name: None,
        received_ms: 1_764_000_000_000,
        duration_s: 42,
    }
}

fn messages() -> Vec<VoicemailMessage> {
    vec![
        message(0, MailFolder::Inbox, "+39 06 \u{2022}\u{2022}\u{2022} 4321"),
        message(0, MailFolder::Old, "102"),
    ]
}

fn box_row(extension: &str, enabled: bool, new: usize, old: usize) -> VoicemailBoxRow {
    VoicemailBoxRow {
        extension: extension.into(),
        enabled,
        new,
        old,
    }
}

fn open_box(app: &mut App) {
    open(app, "Segreteria");
    reply(
        app,
        Section::Voicemail,
        Fetch::List,
        to_json(&vec![
            box_row("101", true, 2, 1),
            box_row("102", false, 0, 0),
        ]),
    );
    press(app, KeyCode::Enter);
    reply(
        app,
        Section::Voicemail,
        Fetch::Detail(0),
        to_json(&Some(messages())),
    );
}

#[test]
fn voicemail_list_renders_masked() {
    let mut app = tenant(AccessLevel::Elenco);
    open(&mut app, "Segreteria");
    reply(
        &mut app,
        Section::Voicemail,
        Fetch::List,
        to_json(&vec![box_row("101", true, 2, 1)]),
    );
    let out = screen(&app);
    assert!(out.contains("101"), "{out}");
    assert!(out.contains("Nuovi"), "{out}");
    press(&mut app, KeyCode::Enter);
    reply(
        &mut app,
        Section::Voicemail,
        Fetch::Detail(0),
        to_json(&Some(messages())),
    );
    let out = screen(&app);
    // Il chiamante arriva già censurato dal server e così resta.
    assert!(out.contains("\u{2022}\u{2022}\u{2022} 4321"), "{out}");
    assert!(out.contains("Nuovo"), "{out}");
    assert!(out.contains("102"), "{out}");
    assert!(out.contains("0:42"), "{out}");
    // Nessun audio e, senza Scrittura, nessun tasto che scrive.
    let lower = out.to_lowercase();
    assert!(!lower.contains("ascolta"), "{out}");
    assert!(!lower.contains("segna letto"), "{out}");
    assert!(!lower.contains("elimina"), "{out}");
}

#[test]
fn delete_message_needs_write() {
    // Con Elenco i tasti non fanno nulla.
    let mut reader = tenant(AccessLevel::Elenco);
    open_box(&mut reader);
    for code in [KeyCode::Char('d'), KeyCode::Char('l')] {
        assert!(press(&mut reader, code).is_empty());
        assert!(reader.overlays.is_empty());
    }

    // Con Scrittura: «segna letto» scrive subito, la cancellazione chiede
    // conferma e agisce sul riferimento (cartella, indice, id).
    let mut app = tenant(AccessLevel::Scrittura);
    open_box(&mut app);
    let reference = MessageRef {
        folder: MailFolder::Inbox,
        index: 0,
        id: "id-0".into(),
    };
    let sent = press(&mut app, KeyCode::Char('l'));
    assert_eq!(
        ops(&sent),
        vec![Op::VoicemailMarkRead {
            number: "101".into(),
            message: reference.clone(),
        }]
    );
    // Un conflitto: il messaggio dice di aggiornare e l'elenco si rilegge.
    app.on_reply(
        Purpose::Manage(Section::Voicemail, Fetch::DetailSave(0)),
        Err(ClientError::Manage(ManageError::general(
            "L'elenco è cambiato: aggiorna",
        ))),
    );
    let out = screen(&app);
    assert!(out.contains("aggiorna"), "{out}");

    assert!(press(&mut app, KeyCode::Char('d')).is_empty());
    assert!(matches!(app.overlays.last(), Some(Overlay::Confirm(_))));
    let out = screen(&app);
    assert!(out.contains("Eliminare"), "{out}");
    let sent = press(&mut app, KeyCode::Enter);
    assert_eq!(
        ops(&sent),
        vec![Op::VoicemailMessageDelete {
            number: "101".into(),
            message: reference,
        }]
    );
    // Annullare non invia nulla.
    press(&mut app, KeyCode::Char('d'));
    assert!(press(&mut app, KeyCode::Esc).is_empty());
    assert!(app.overlays.is_empty());
}

#[test]
fn voicemail_boxes_are_not_edited_from_the_tui() {
    let mut app = tenant(AccessLevel::Scrittura);
    open(&mut app, "Segreteria");
    reply(
        &mut app,
        Section::Voicemail,
        Fetch::List,
        to_json(&vec![box_row("101", true, 0, 0)]),
    );
    for code in [KeyCode::Char('n'), KeyCode::Char('e'), KeyCode::Char('d')] {
        assert!(press(&mut app, code).is_empty());
        assert!(app.overlays.is_empty());
    }
    let lower = screen(&app).to_lowercase();
    assert!(!lower.contains("modifica"), "{lower}");
    assert!(!lower.contains("elimina"), "{lower}");
}

#[test]
fn menu_has_the_voice_sections_only_with_their_access() {
    let app = tenant(AccessLevel::Elenco);
    let labels = app.menu_labels();
    assert!(labels.contains(&"Segreteria"), "{labels:?}");
    assert!(labels.contains(&"Conferenze"), "{labels:?}");
    let app = tenant(AccessLevel::Nessuno);
    let labels = app.menu_labels();
    assert!(!labels.contains(&"Segreteria"), "{labels:?}");
    assert!(!labels.contains(&"Conferenze"), "{labels:?}");
}

// --- Conferenze -----------------------------------------------------------------

fn live(locked: bool) -> ConferenceLive {
    ConferenceLive {
        number: "800".into(),
        name: "riunione".into(),
        locked,
        participants: vec![
            LiveParticipant {
                channel: "PJSIP/101-0001".into(),
                caller: Some("101".into()),
                role: Role::Admin,
                muted: false,
                joined_s: 75,
            },
            LiveParticipant {
                channel: "PJSIP/ext-0002".into(),
                caller: Some("+39 06 \u{2022}\u{2022}\u{2022} 4321".into()),
                role: Role::User,
                muted: true,
                joined_s: 5,
            },
        ],
    }
}

fn open_room(app: &mut App, locked: bool) {
    open(app, "Conferenze");
    reply(
        app,
        Section::Conferences,
        Fetch::List,
        to_json(&vec![ConferenceRoomRow {
            name: "riunione".into(),
            number: "800".into(),
            max_members: 20,
            wait_for_admin: false,
            muted_on_join: false,
        }]),
    );
    press(app, KeyCode::Enter);
    reply(
        app,
        Section::Conferences,
        Fetch::Detail(0),
        to_json(&Some(live(locked))),
    );
}

#[test]
fn conference_live_mute_and_kick() {
    // Chi legge vede la sala dal vivo, ma nessun tasto agisce.
    let mut reader = tenant(AccessLevel::Elenco);
    open_room(&mut reader, false);
    let out = screen(&reader);
    assert!(out.contains("101"), "{out}");
    assert!(out.contains("\u{2022}\u{2022}\u{2022} 4321"), "{out}");
    assert!(out.contains("Moderatore"), "{out}");
    assert!(out.contains("1:15"), "{out}");
    for code in [
        KeyCode::Char('m'),
        KeyCode::Char('u'),
        KeyCode::Char('x'),
        KeyCode::Char('b'),
        KeyCode::Char('c'),
    ] {
        assert!(press(&mut reader, code).is_empty());
        assert!(reader.overlays.is_empty());
    }

    let mut app = tenant(AccessLevel::Scrittura);
    open_room(&mut app, false);
    // Silenzia e riattiva scrivono subito, sul partecipante scelto.
    let sent = press(&mut app, KeyCode::Char('m'));
    assert_eq!(
        ops(&sent),
        vec![Op::ConferenceParticipant {
            number: "800".into(),
            channel: "PJSIP/101-0001".into(),
            action: ParticipantAction::Mute,
        }]
    );
    reply(
        &mut app,
        Section::Conferences,
        Fetch::DetailSave(0),
        Value::Null,
    );
    press(&mut app, KeyCode::Down);
    let sent = press(&mut app, KeyCode::Char('u'));
    assert_eq!(
        ops(&sent),
        vec![Op::ConferenceParticipant {
            number: "800".into(),
            channel: "PJSIP/ext-0002".into(),
            action: ParticipantAction::Unmute,
        }]
    );
    reply(
        &mut app,
        Section::Conferences,
        Fetch::DetailSave(0),
        Value::Null,
    );
    // Espelli chiede conferma.
    assert!(press(&mut app, KeyCode::Char('x')).is_empty());
    assert!(matches!(app.overlays.last(), Some(Overlay::Confirm(_))));
    let sent = press(&mut app, KeyCode::Enter);
    assert_eq!(
        ops(&sent),
        vec![Op::ConferenceParticipant {
            number: "800".into(),
            channel: "PJSIP/ext-0002".into(),
            action: ParticipantAction::Kick,
        }]
    );
    // Blocca (la sala è aperta) e chiudi con conferma.
    let sent = press(&mut app, KeyCode::Char('b'));
    assert_eq!(
        ops(&sent),
        vec![Op::ConferenceRoomAction {
            number: "800".into(),
            action: RoomAction::Lock,
        }]
    );
    reply(
        &mut app,
        Section::Conferences,
        Fetch::DetailSave(0),
        Value::Null,
    );
    assert!(press(&mut app, KeyCode::Char('c')).is_empty());
    let sent = press(&mut app, KeyCode::Enter);
    assert_eq!(
        ops(&sent),
        vec![Op::ConferenceRoomAction {
            number: "800".into(),
            action: RoomAction::End,
        }]
    );
}

#[test]
fn locked_room_offers_unlock_and_runtime_down_shows_the_message() {
    let mut app = tenant(AccessLevel::Scrittura);
    open_room(&mut app, true);
    let out = screen(&app);
    assert!(out.contains("bloccata"), "{out}");
    let sent = press(&mut app, KeyCode::Char('b'));
    assert_eq!(
        ops(&sent),
        vec![Op::ConferenceRoomAction {
            number: "800".into(),
            action: RoomAction::Unlock,
        }]
    );
    let message = "servizi di chiamata non connessi ad Asterisk: riprova fra poco";
    app.on_reply(
        Purpose::Manage(Section::Conferences, Fetch::DetailSave(0)),
        Err(ClientError::Manage(ManageError::general(message))),
    );
    let out = screen(&app);
    assert!(out.contains("non connessi ad Asterisk"), "{out}");
}
