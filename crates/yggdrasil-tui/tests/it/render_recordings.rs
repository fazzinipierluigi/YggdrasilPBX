//! Registrazioni nella TUI: elenco a 80×24 con i numeri mascherati dal
//! server, cancellazione solo con `Scrittura`, comando REST
//! dell'esportazione del registro, opzioni «Registra» nei moduli di
//! rotte, code e interni (con i valori attuali in ogni salvataggio),
//! tasto della sala e avviso dell'audio mancante. Nessun audio.

use std::path::PathBuf;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use serde_json::{Value, json};

use yggdrasil_tui::ui::{
    Action, App, CdrFetch, ConnectOutcome, Env, Fetch, Overlay, Purpose, Section,
};
use yggdrasil_tui::{
    Identity, InitSystem, LogPaths, Op, Permissions, RecordOptions, RecordOptionsView,
    RecordTarget, RecordingRow, RecordingsOverview, ServiceMode,
};
use yggdrasil_ui::server::{
    AccessLevel, CallsAvailability, ExtensionDetail, ExtensionList, ExtensionRow, QueueRow,
    RegistrationState, Strategy,
};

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

fn tenant(mut permissions: Permissions, recordings: AccessLevel) -> App {
    permissions.call_recordings = recordings;
    let mut app = App::new(env());
    app.start();
    app.on_connect(ConnectOutcome::Connected(ServiceMode::Normal));
    app.on_login(Ok(Identity::Tenant {
        must_change_password: false,
        tenant: "acme".into(),
        username: "mario".into(),
        permissions,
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

fn submitted(actions: &[Action]) -> Op {
    match ops(actions).as_slice() {
        [op] => op.clone(),
        other => panic!("atteso l'invio del modulo, ottenuto {other:?}"),
    }
}

fn row(id: &str, caller: &str, missing: bool) -> RecordingRow {
    RecordingRow {
        id: id.into(),
        linkedid: format!("call-{id}"),
        origin: json!({"kind": "queue", "id": "q1", "name": "Vendite"}),
        started_ms: 1_764_000_000_000,
        ended_ms: 1_764_000_065_000,
        duration_s: 65,
        size_bytes: 1_572_864,
        caller: caller.into(),
        called: "500".into(),
        extensions: vec!["101".into()],
        missing,
    }
}

fn overview(announce_sound: Option<&str>) -> RecordingsOverview {
    RecordingsOverview {
        recordings: vec![
            row("rec-1", "+39 06 \u{2022}\u{2022}\u{2022} 4321", false),
            row("rec-2", "102", true),
        ],
        has_more: false,
        used_bytes: 3_145_728,
        retention_days: 30,
        announce_sound: announce_sound.map(str::to_string),
    }
}

fn open_recording(app: &mut App, announce_sound: Option<&str>) {
    open(app, "Registrazioni");
    reply(
        app,
        Section::Recordings,
        Fetch::List,
        to_json(&overview(announce_sound)),
    );
    press(app, KeyCode::Enter);
    reply(
        app,
        Section::Recordings,
        Fetch::Detail(0),
        to_json(&row("rec-1", "+39 06 \u{2022}\u{2022}\u{2022} 4321", false)),
    );
}

#[test]
fn recordings_list_renders_masked() {
    let mut app = tenant(Permissions::default(), AccessLevel::Lettura);
    open(&mut app, "Registrazioni");
    reply(
        &mut app,
        Section::Recordings,
        Fetch::List,
        to_json(&overview(Some("avviso"))),
    );
    let out = screen(&app);
    assert!(out.contains("Coda Vendite"), "{out}");
    assert!(
        out.contains("+39 06 \u{2022}\u{2022}\u{2022} 4321"),
        "{out}"
    );
    assert!(out.contains("1:05"), "{out}");
    assert!(out.contains("mancante"), "{out}");
    assert!(out.contains("Spazio usato: 3,1 MB"), "{out}");
    assert!(out.contains("30 giorni"), "{out}");
    // La TUI non porta l'audio e non offre scorciatoie per scaricarlo.
    let lower = out.to_lowercase();
    assert!(!lower.contains("scarica"), "{out}");
    assert!(!lower.contains("riproduci"), "{out}");
    // Un lettore senza `CallRecordings` non vede la voce.
    let denied = tenant(
        Permissions::all(AccessLevel::Scrittura),
        AccessLevel::Nessuno,
    );
    assert!(!denied.menu_labels().contains(&"Registrazioni"));
    assert!(app.menu_labels().contains(&"Registrazioni"));
}

#[test]
fn delete_recording_needs_write() {
    // Con Lettura il tasto non fa nulla.
    let mut reader = tenant(Permissions::default(), AccessLevel::Lettura);
    open_recording(&mut reader, Some("avviso"));
    assert!(press(&mut reader, KeyCode::Char('d')).is_empty());
    assert!(reader.overlays.is_empty());
    assert!(!screen(&reader).to_lowercase().contains("elimina"));
    // La dimensione ha il nome del pannello web.
    let detail = screen(&reader);
    assert!(detail.contains("Peso"), "{detail}");
    assert!(!detail.contains("Dimensione"), "{detail}");

    // Con Scrittura chiede conferma e cancella per id.
    let mut app = tenant(Permissions::default(), AccessLevel::Scrittura);
    open_recording(&mut app, Some("avviso"));
    assert!(press(&mut app, KeyCode::Char('d')).is_empty());
    assert!(matches!(app.overlays.last(), Some(Overlay::Confirm(_))));
    let out = screen(&app);
    assert!(out.contains("Eliminare"), "{out}");
    assert!(out.contains("spariscono"), "{out}");
    let sent = press(&mut app, KeyCode::Enter);
    assert_eq!(ops(&sent), vec![Op::RecordingDelete { id: "rec-1".into() }]);
    // Annullare non invia nulla.
    press(&mut app, KeyCode::Char('d'));
    assert!(press(&mut app, KeyCode::Esc).is_empty());
    assert!(app.overlays.is_empty());
}

#[test]
fn cdr_page_shows_the_export_command() {
    let mut app = tenant(Permissions::all(AccessLevel::Lettura), AccessLevel::Nessuno);
    open(&mut app, "CDR");
    let out = screen(&app);
    assert!(out.contains("GET /api/v1/cdr/export"), "{out}");
    // Con i filtri attivi il comando li porta (il «+» del numero codificato)
    // e le date diventano istanti RFC 3339: `to` è escluso, quindi il giorno
    // dopo.
    assert_eq!(
        yggdrasil_tui::ui::cdr::export_command(&yggdrasil_ui::server::CdrQuery {
            number: "+39 06".into(),
            from: "2025-11-01".into(),
            to: String::new(),
            direction: "inbound".into(),
            outcome: String::new(),
            page: 3,
        }),
        "Esporta in CSV (API v1): GET /api/v1/cdr/export?number=%2B39%2006&from=2025-11-01T00:00:00Z&direction=inbound"
    );
    // Il giorno dopo `to`, anche a fine mese e a fine anno bisestile.
    for (to, next) in [
        ("2025-11-30", "2025-12-01"),
        ("2024-02-28", "2024-02-29"),
        ("2024-02-29", "2024-03-01"),
        ("2025-02-28", "2025-03-01"),
        ("2025-12-31", "2026-01-01"),
    ] {
        assert_eq!(
            yggdrasil_tui::ui::cdr::export_command(&yggdrasil_ui::server::CdrQuery {
                to: to.into(),
                ..Default::default()
            }),
            format!("Esporta in CSV (API v1): GET /api/v1/cdr/export?to={next}T00:00:00Z"),
            "{to}"
        );
    }
}

#[test]
fn missing_announce_sound_warning_shows() {
    let mut app = tenant(Permissions::default(), AccessLevel::Lettura);
    open(&mut app, "Registrazioni");
    reply(
        &mut app,
        Section::Recordings,
        Fetch::List,
        to_json(&overview(None)),
    );
    let out = screen(&app);
    assert!(out.contains("Nessun audio scelto per l'avviso"), "{out}");
    assert!(out.contains("bip"), "{out}");

    // Con l'audio scelto l'avviso sparisce.
    let mut chosen = tenant(Permissions::default(), AccessLevel::Lettura);
    open(&mut chosen, "Registrazioni");
    reply(
        &mut chosen,
        Section::Recordings,
        Fetch::List,
        to_json(&overview(Some("avviso"))),
    );
    assert!(!screen(&chosen).contains("Nessun audio scelto per l'avviso"));

    // Anche nel modulo di una coda con l'avviso acceso.
    let mut queues = tenant(
        Permissions::all(AccessLevel::Scrittura),
        AccessLevel::Nessuno,
    );
    open(&mut queues, "Code");
    reply(&mut queues, Section::Queues, Fetch::List, queue_list());
    press(&mut queues, KeyCode::Char('e'));
    reply(&mut queues, Section::Queues, Fetch::EditForm, json!([]));
    reply(
        &mut queues,
        Section::Queues,
        Fetch::EditForm,
        record_reply(true, true, "", true),
    );
    let out = screen(&queues);
    assert!(out.contains("Nessun audio scelto per l'avviso"), "{out}");
}

// --- Moduli ---------------------------------------------------------------

fn queue_list() -> Value {
    to_json(&vec![QueueRow {
        number: "500".into(),
        display_name: "Assistenza".into(),
        strategy: Strategy::RingAll,
        members: vec!["100".into(), "101".into()],
    }])
}

fn record_reply(enabled: bool, announce: bool, sound: &str, missing: bool) -> Value {
    to_json(&RecordOptionsView {
        options: RecordOptions {
            enabled,
            announce,
            announce_sound: sound.into(),
            ..RecordOptions::default()
        },
        announce_missing: missing,
    })
}

/// Porta il fuoco sul campo `name` del modulo aperto.
fn focus(app: &mut App, name: &str) {
    for _ in 0..40 {
        if let Some(Overlay::Form(overlay)) = app.overlays.last()
            && overlay.form.focused() == Some(name_static(name))
        {
            return;
        }
        press(app, KeyCode::Tab);
    }
    panic!("campo {name} non trovato");
}

fn name_static(name: &str) -> &'static str {
    match name {
        "record" => "record",
        "record_mode" => "record_mode",
        "record_on_demand" => "record_on_demand",
        "record_announce_sound" => "record_announce_sound",
        other => panic!("campo di prova sconosciuto: {other}"),
    }
}

fn recorded(op: Op) -> (Box<Op>, RecordTarget, String, RecordOptions) {
    match op {
        Op::RecordedSave {
            save,
            target,
            key,
            options,
        } => (save, target, key, options),
        other => panic!("atteso RecordedSave, ottenuto {other:?}"),
    }
}

#[test]
fn record_options_edit_in_forms() {
    let mut app = tenant(
        Permissions::all(AccessLevel::Scrittura),
        AccessLevel::Nessuno,
    );

    // --- Coda: le opzioni arrivano con la lettura del modulo e si portano
    // nel salvataggio anche senza toccarle.
    open(&mut app, "Code");
    reply(&mut app, Section::Queues, Fetch::List, queue_list());
    let sent = press(&mut app, KeyCode::Char('e'));
    assert_eq!(
        ops(&sent),
        vec![
            Op::QueueMemberOptions,
            Op::RecordOptionsGet {
                target: RecordTarget::Queue,
                key: "500".into()
            }
        ]
    );
    reply(&mut app, Section::Queues, Fetch::EditForm, json!([]));
    reply(
        &mut app,
        Section::Queues,
        Fetch::EditForm,
        record_reply(true, false, "avviso-coda", false),
    );
    let out = screen(&app);
    assert!(out.contains("Registra"), "{out}");
    assert!(out.contains("Avviso della registrazione"), "{out}");
    let (save, target, key, options) = recorded(submitted(&press(&mut app, KeyCode::Enter)));
    assert!(matches!(*save, Op::QueueUpdate { .. }));
    assert_eq!((target, key.as_str()), (RecordTarget::Queue, "500"));
    assert_eq!(
        options,
        RecordOptions {
            enabled: true,
            announce: false,
            announce_sound: "avviso-coda".into(),
            ..RecordOptions::default()
        }
    );
    // Un errore del salvataggio lascia il modulo aperto; Esc lo chiude.
    app.on_reply(
        Purpose::Submit,
        Err(yggdrasil_tui::ClientError::Manage(
            yggdrasil_tui::ManageError::general("errore"),
        )),
    );
    press(&mut app, KeyCode::Esc);

    // Spegnere «Registra» cambia il valore mandato.
    press(&mut app, KeyCode::Char('e'));
    reply(&mut app, Section::Queues, Fetch::EditForm, json!([]));
    reply(
        &mut app,
        Section::Queues,
        Fetch::EditForm,
        record_reply(true, true, "", false),
    );
    focus(&mut app, "record");
    press(&mut app, KeyCode::Right);
    let (_, _, _, options) = recorded(submitted(&press(&mut app, KeyCode::Enter)));
    assert!(!options.enabled);
}

#[test]
fn record_options_for_extensions_and_routes() {
    // --- Interno: regola e «può registrare a richiesta», con la nota.
    let mut app = tenant(
        Permissions::all(AccessLevel::Scrittura),
        AccessLevel::Nessuno,
    );
    open(&mut app, "Interni");
    reply(
        &mut app,
        Section::Extensions,
        Fetch::List,
        to_json(&ExtensionList {
            rows: vec![ExtensionRow {
                encryption: "nessuna".into(),
                number: "100".into(),
                display_name: "Mario".into(),
                outbound_caller_id: None,
                registration: RegistrationState::Registered,
                active_calls: Some(0),
            }],
            registration_available: true,
            calls: CallsAvailability::Known,
        }),
    );
    let sent = press(&mut app, KeyCode::Char('e'));
    assert_eq!(
        ops(&sent).get(2),
        Some(&Op::RecordOptionsGet {
            target: RecordTarget::Extension,
            key: "100".into()
        })
    );
    assert_eq!(ops(&sent).last(), Some(&Op::ExtensionLinkableUsers));
    reply(
        &mut app,
        Section::Extensions,
        Fetch::EditForm,
        to_json(&Some(ExtensionDetail {
            user: None,
            encryption: "nessuna".into(),
            number: "100".into(),
            display_name: "Mario".into(),
            sip_username: "acme-100".into(),
            outbound_caller_id: None,
            registration: RegistrationState::Registered,
            active_calls: Some(0),
            calls: CallsAvailability::Known,
            sip_server: None,
            sip_port: 5060,
            devices: Default::default(),
            webrtc: false,
        })),
    );
    reply(
        &mut app,
        Section::Extensions,
        Fetch::EditForm,
        json!({"classes": [], "desk_users": []}),
    );
    reply(
        &mut app,
        Section::Extensions,
        Fetch::EditForm,
        to_json(&RecordOptionsView {
            options: RecordOptions {
                mode: "outbound".into(),
                on_demand: true,
                ..RecordOptions::default()
            },
            announce_missing: true,
        }),
    );
    // Senza l'elenco degli utenti il modulo non ha il campo del legame.
    reply(&mut app, Section::Extensions, Fetch::EditForm, Value::Null);
    focus(&mut app, "record_on_demand");
    let out = screen(&app);
    assert!(out.contains("Chiamate in uscita"), "{out}");
    assert!(out.contains("*1"), "{out}");
    let (save, target, key, options) = recorded(submitted(&press(&mut app, KeyCode::Enter)));
    assert!(matches!(*save, Op::ExtensionSave { .. }));
    assert_eq!((target, key.as_str()), (RecordTarget::Extension, "100"));
    assert_eq!(options.mode, "outbound");
    assert!(options.on_demand);
}

#[test]
fn room_toggle_sends_the_new_value() {
    let mut app = tenant(
        Permissions::all(AccessLevel::Scrittura),
        AccessLevel::Nessuno,
    );
    open(&mut app, "Conferenze");
    reply(
        &mut app,
        Section::Conferences,
        Fetch::List,
        json!([{
            "name": "Riunione", "number": "800", "max_members": 10,
            "wait_for_admin": false, "muted_on_join": false,
        }]),
    );
    press(&mut app, KeyCode::Enter);
    reply(
        &mut app,
        Section::Conferences,
        Fetch::Detail(0),
        json!({"number": "800", "name": "Riunione", "locked": false, "participants": []}),
    );
    reply(
        &mut app,
        Section::Conferences,
        Fetch::More(0, 0),
        record_reply(false, true, "", false),
    );
    let out = screen(&app);
    assert!(out.contains("Registrazione: spenta"), "{out}");
    let sent = press(&mut app, KeyCode::Char('r'));
    assert_eq!(
        ops(&sent),
        vec![Op::RecordOptionsSet {
            target: RecordTarget::Room,
            key: "800".into(),
            options: RecordOptions {
                enabled: true,
                ..RecordOptions::default()
            },
        }]
    );
}

#[test]
fn failed_options_read_still_opens_the_form_and_saves_only_the_object() {
    let mut app = tenant(
        Permissions::all(AccessLevel::Scrittura),
        AccessLevel::Nessuno,
    );
    open(&mut app, "Code");
    reply(&mut app, Section::Queues, Fetch::List, queue_list());
    press(&mut app, KeyCode::Char('e'));
    reply(&mut app, Section::Queues, Fetch::EditForm, json!([]));
    app.on_reply(
        Purpose::Manage(Section::Queues, Fetch::EditForm),
        Err(yggdrasil_tui::ClientError::Manage(
            yggdrasil_tui::ManageError::general("Database non raggiungibile"),
        )),
    );
    let out = screen(&app);
    assert!(out.contains("Modifica coda 500"), "{out}");
    assert!(
        out.contains("Opzioni di registrazione non disponibili"),
        "{out}"
    );
    assert!(!out.contains("Avviso della registrazione"), "{out}");
    // Il salvataggio è quello dell'oggetto, senza opzioni inventate.
    assert!(matches!(
        submitted(&press(&mut app, KeyCode::Enter)),
        Op::QueueUpdate { .. }
    ));
}

#[test]
fn cdr_list_marks_recorded_calls_and_explains_the_recording_step() {
    use yggdrasil_ui::server::{
        CdrPage, CdrPartyRow, CdrRow, CdrStepRow, PathViewChoice, step_sentence,
    };

    fn row(id: &str, steps: Vec<CdrStepRow>) -> CdrRow {
        CdrRow {
            id: id.into(),
            started: "2026-11-30 09:15:02".into(),
            caller: CdrPartyRow {
                number: "201".into(),
                name: None,
                external: false,
                contact: None,
            },
            callee: CdrPartyRow {
                number: "202".into(),
                name: None,
                external: false,
                contact: None,
            },
            country: None,
            talk_ms: 60_000,
            total_ms: 70_000,
            direction: "Interna".into(),
            outcome: "Risposta".into(),
            answered_by: None,
            incomplete: false,
            steps,
        }
    }
    fn recording(name: Option<&str>, subject: &str, detail: Option<&str>) -> CdrStepRow {
        CdrStepRow {
            offset_ms: 1_000,
            kind: "recording".into(),
            subject: subject.into(),
            external: false,
            outcome: None,
            duration_ms: None,
            detail: detail.map(str::to_string),
            from: None,
            name: name.map(str::to_string),
        }
    }

    let by_rule = recording(Some("queue"), "Vendite", None);
    let by_key = recording(None, "201", Some("tasto"));
    let mut app = tenant(Permissions::all(AccessLevel::Lettura), AccessLevel::Nessuno);
    open(&mut app, "CDR");
    let rows = vec![
        row("1", vec![by_rule.clone()]),
        row("2", vec![by_key.clone()]),
        row("3", Vec::new()),
    ];
    app.on_reply(
        Purpose::Cdr(CdrFetch::Search(1)),
        Ok(to_json(&CdrPage {
            rows,
            page: 0,
            has_more: false,
            view: PathViewChoice::Timeline,
            numbers_visible: true,
        })),
    );
    let out = screen(&app);
    assert!(out.contains("Reg."), "{out}");
    assert_eq!(out.matches('●').count(), 2, "{out}");

    // Il percorso dice l'origine: la regola con il nome, il tasto con l'interno.
    press(&mut app, KeyCode::Enter);
    let out = screen(&app);
    assert!(
        out.contains("Registrazione per regola: Coda Vendite"),
        "{out}"
    );
    assert_eq!(
        step_sentence(&by_rule),
        "Registrazione per regola: Coda Vendite"
    );
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::Enter);
    let out = screen(&app);
    assert!(
        out.contains(&step_sentence(&by_key)) && out.contains("tasto *1 dell'interno 201"),
        "{out}"
    );
}
