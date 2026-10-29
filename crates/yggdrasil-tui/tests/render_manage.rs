//! Sezioni di gestione del tenant (interni, code, trunk, rotte) disegnate
//! con `TestBackend`: i test guidano `App` con tasti e risposte, senza
//! socket, e leggono il buffer.

use std::path::PathBuf;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use serde_json::{Value, json};

use yggdrasil_tui::ui::{Action, App, ConnectOutcome, Env, Fetch, Overlay, Purpose, Section};
use yggdrasil_tui::{
    ClientError, Identity, InitSystem, LogPaths, ManageError, Op, Permissions, ServiceMode,
};
use yggdrasil_ui::server::{
    AccessLevel, CallsAvailability, DUPLICATE_EXTENSION, DestinationOption, DestinationType,
    ExtensionDetail, ExtensionInput, ExtensionList, ExtensionRow, ExtensionUsage,
    INVALID_CALLER_ID, INVALID_DID, INVALID_HOST, INVALID_MEMBERS, INVALID_PORT, INVALID_PRIORITY,
    INVALID_STRIP, INVALID_USERNAME, InboundFormOptions, InboundRouteInput, InboundRouteList,
    InboundRouteRow, MemberOption, OutboundFormOptions, OutboundRouteInput, OutboundRouteList,
    OutboundRouteRow, QueueDetail, QueueInput, QueueMember, QueueRow, QueueUsage,
    RegistrationState, RouteTrunkState, SipCredentials, Strategy, TrunkDetail, TrunkInput,
    TrunkList, TrunkMode, TrunkOption, TrunkRow, TrunkStatus, TrunkUsage,
};

// --- Ambiente ---------------------------------------------------------------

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

/// Ultima riga dello schermo: i tasti della sezione.
fn key_bar(app: &App) -> String {
    screen(app).lines().last().unwrap_or_default().to_string()
}

fn press(app: &mut App, code: KeyCode) -> Vec<Action> {
    app.handle_key(KeyEvent::new(code, KeyModifiers::NONE))
}

fn type_text(app: &mut App, text: &str) {
    for c in text.chars() {
        press(app, KeyCode::Char(c));
    }
}

fn tenant(permissions: Permissions) -> App {
    let mut app = App::new(env());
    app.start();
    app.on_connect(ConnectOutcome::Connected(ServiceMode::Normal));
    app.on_login(Ok(Identity::Tenant {
        tenant: "acme".into(),
        username: "mario".into(),
        permissions,
    }));
    app
}

fn writer() -> App {
    tenant(Permissions::all(AccessLevel::Scrittura))
}

/// Apre la voce `label` del menu e porta il fuoco sul contenuto.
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

fn call(section: Section, fetch: Fetch, op: Op) -> Action {
    Action::Call {
        purpose: Purpose::Manage(section, fetch),
        op,
    }
}

fn reply(app: &mut App, section: Section, fetch: Fetch, value: Value) -> Vec<Action> {
    app.on_reply(Purpose::Manage(section, fetch), Ok(value))
}

fn to_json<T: serde::Serialize>(value: &T) -> Value {
    serde_json::to_value(value).expect("json")
}

/// L'unica azione deve essere l'invio del modulo: la sua operazione.
fn submitted(actions: &[Action]) -> Op {
    match actions {
        [
            Action::Call {
                purpose: Purpose::Submit,
                op,
            },
        ] => op.clone(),
        other => panic!("atteso l'invio del modulo, ottenuto {other:?}"),
    }
}

/// L'unica azione deve essere una chiamata: purpose e operazione.
fn only_call(actions: &[Action]) -> (Purpose, Op) {
    match actions {
        [Action::Call { purpose, op }] => (*purpose, op.clone()),
        other => panic!("attesa una chiamata, ottenuto {other:?}"),
    }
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

fn manage_error(field: &str, message: &str) -> Result<Value, ClientError> {
    Err(ClientError::Manage(ManageError::at(field, message)))
}

// --- Dati -------------------------------------------------------------------

fn ext_row(number: &str, name: &str, registration: RegistrationState) -> ExtensionRow {
    ExtensionRow {
        number: number.into(),
        display_name: name.into(),
        outbound_caller_id: None,
        registration,
        active_calls: Some(0),
    }
}

fn ext_list() -> Value {
    to_json(&ExtensionList {
        rows: vec![
            ext_row("100", "Mario Rossi", RegistrationState::Registered),
            ext_row("101", "Anna Bianchi", RegistrationState::NotRegistered),
        ],
        registration_available: true,
        calls: CallsAvailability::Known,
    })
}

fn credentials(number: &str) -> Value {
    to_json(&SipCredentials {
        number: number.into(),
        display_name: "Anna".into(),
        sip_username: format!("acme-{number}"),
        sip_password: "S3gretissima".into(),
        sip_server: None,
        sip_port: 5060,
    })
}

fn queue_list() -> Value {
    to_json(&vec![QueueRow {
        number: "500".into(),
        display_name: "Assistenza".into(),
        strategy: Strategy::RingAll,
        members: vec!["100".into(), "101".into()],
    }])
}

fn trunk_row(name: &str, status: TrunkStatus) -> TrunkRow {
    let auth_mode = match status {
        TrunkStatus::Registration(_) => TrunkMode::Registration,
        _ => TrunkMode::Ip,
    };
    TrunkRow {
        name: name.into(),
        display_name: format!("Trunk {name}"),
        host: "sip.example.com".into(),
        port: 5060,
        auth_mode,
        caller_id: None,
        status,
    }
}

fn trunk_list() -> Value {
    to_json(&TrunkList {
        rows: vec![
            trunk_row(
                "provider",
                TrunkStatus::Registration(RegistrationState::Registered),
            ),
            trunk_row("ipt", TrunkStatus::Pending),
            trunk_row("rifiutato", TrunkStatus::Rejected),
        ],
        registration_available: true,
    })
}

fn outbound_row(name: &str, priority: u32, state: RouteTrunkState) -> OutboundRouteRow {
    OutboundRouteRow {
        name: name.into(),
        priority,
        pattern: "_0X.".into(),
        strip: 1,
        prepend: "39".into(),
        trunk: "sede".into(),
        caller_id: None,
        trunk_state: Some(state),
    }
}

fn outbound_list(rows: Vec<OutboundRouteRow>) -> Value {
    to_json(&OutboundRouteList {
        rows,
        trunks_visible: true,
        extension_numbers: Vec::new(),
        queue_numbers: Vec::new(),
    })
}

fn sede() -> TrunkOption {
    TrunkOption {
        name: "sede".into(),
        display_name: "Sede".into(),
        state: RouteTrunkState::Active,
    }
}

fn inbound_list() -> Value {
    to_json(&InboundRouteList {
        rows: vec![InboundRouteRow {
            name: "principale".into(),
            trunk: "sede".into(),
            did: "any".into(),
            destination_type: DestinationType::Extension,
            destination_number: "100".into(),
            trunk_state: Some(RouteTrunkState::Active),
        }],
        trunks_visible: true,
    })
}

/// Una riga per sezione, per i controlli comuni.
fn sample_list(section: Section) -> Value {
    match section {
        Section::Extensions => ext_list(),
        Section::Queues => queue_list(),
        Section::Trunks => trunk_list(),
        Section::OutboundRoutes => {
            outbound_list(vec![outbound_row("r1", 10, RouteTrunkState::Active)])
        }
        Section::InboundRoutes => inbound_list(),
        other => panic!("non è una sezione di gestione: {other:?}"),
    }
}

const SECTIONS: [(&str, Section); 5] = [
    ("Interni", Section::Extensions),
    ("Code", Section::Queues),
    ("Trunk", Section::Trunks),
    ("Rotte uscita", Section::OutboundRoutes),
    ("Rotte entrata", Section::InboundRoutes),
];

// --- Menu e permessi --------------------------------------------------------

#[test]
fn tenant_menu_has_the_management_sections_in_web_order() {
    let app = writer();
    assert_eq!(
        app.menu_labels(),
        vec![
            "Stato",
            "Interni",
            "Code",
            "Trunk",
            "Rotte uscita",
            "Rotte entrata",
            "Chiamate",
            "CDR"
        ]
    );
    let app = tenant(Permissions {
        queues: AccessLevel::Elenco,
        ..Permissions::default()
    });
    assert_eq!(app.menu_labels(), vec!["Code", "CDR"]);
}

#[test]
fn list_only_users_see_no_detail_or_write_keys() {
    let permissions = Permissions::all(AccessLevel::Elenco);
    for (label, section) in SECTIONS {
        let mut app = tenant(permissions);
        open(&mut app, label);
        reply(&mut app, section, Fetch::List, sample_list(section));
        let keys = key_bar(&app);
        assert!(keys.contains("/ cerca"), "{label}: {keys}");
        for hidden in ["Invio apri", "n nuovo", "e modifica", "d elimina"] {
            assert!(!keys.contains(hidden), "{label}: {hidden} in {keys}");
        }
        for code in [
            KeyCode::Enter,
            KeyCode::Char('n'),
            KeyCode::Char('e'),
            KeyCode::Char('d'),
            KeyCode::Char('r'),
            KeyCode::Char('a'),
            KeyCode::Char('J'),
        ] {
            assert!(press(&mut app, code).is_empty(), "{label}: {code:?}");
            assert!(app.overlays.is_empty(), "{label}: {code:?}");
        }
    }
}

#[test]
fn read_users_open_the_detail_but_cannot_edit() {
    let mut app = tenant(Permissions::all(AccessLevel::Lettura));
    open(&mut app, "Interni");
    reply(&mut app, Section::Extensions, Fetch::List, ext_list());
    let keys = key_bar(&app);
    assert!(keys.contains("Invio apri"), "{keys}");
    assert!(!keys.contains("n nuovo"), "{keys}");
    let (purpose, op) = only_call(&press(&mut app, KeyCode::Enter));
    assert!(matches!(
        purpose,
        Purpose::Manage(Section::Extensions, Fetch::Detail(_))
    ));
    assert_eq!(
        op,
        Op::ExtensionGet {
            number: "100".into()
        }
    );
    app.on_reply(
        purpose,
        Ok(to_json(&Some(ExtensionDetail {
            number: "100".into(),
            display_name: "Mario Rossi".into(),
            sip_username: "acme-100".into(),
            outbound_caller_id: Some("+390212345678".into()),
            registration: RegistrationState::Registered,
            active_calls: Some(1),
            calls: CallsAvailability::Known,
            sip_server: None,
            sip_port: 5060,
        }))),
    );
    let out = screen(&app);
    assert!(out.contains("Interno 100"), "{out}");
    assert!(
        out.contains("Registrazione del telefono: ● Registrato"),
        "{out}"
    );
    assert!(out.contains("Chiamate in corso: 1"), "{out}");
    assert!(out.contains("Password: Non visualizzabile"), "{out}");
    let keys = key_bar(&app);
    assert!(keys.contains("Esc elenco"), "{keys}");
    assert!(!keys.contains("e modifica"), "{keys}");
    assert!(press(&mut app, KeyCode::Char('e')).is_empty());
    // Esc torna all'elenco (non al menu).
    press(&mut app, KeyCode::Esc);
    let out = screen(&app);
    assert!(out.contains("Anna Bianchi"), "{out}");
    assert!(!out.contains("Non visualizzabile"), "{out}");
}

#[test]
fn stale_reply_of_another_section_is_ignored() {
    let mut app = writer();
    open(&mut app, "Code");
    reply(&mut app, Section::Extensions, Fetch::List, ext_list());
    let out = screen(&app);
    assert!(!out.contains("Mario Rossi"), "{out}");
    assert!(out.contains("Lettura…"), "{out}");
}

// --- Interni ----------------------------------------------------------------

#[test]
fn extensions_list_shows_registration_calls_and_search() {
    let mut app = writer();
    let actions = open(&mut app, "Interni");
    assert!(
        actions.contains(&call(Section::Extensions, Fetch::List, Op::ExtensionsList)),
        "{actions:?}"
    );
    reply(&mut app, Section::Extensions, Fetch::List, ext_list());
    let out = screen(&app);
    assert!(out.contains("2 interni"), "{out}");
    assert!(out.contains("1 registrato su 2"), "{out}");
    assert!(out.contains("Mario Rossi"), "{out}");
    assert!(out.contains("● Registrato"), "{out}");
    assert!(out.contains("● Non registrato"), "{out}");
    let keys = key_bar(&app);
    for hint in [
        "/ cerca",
        "Invio apri",
        "n nuovo",
        "e modifica",
        "d elimina",
        "r nuova password SIP",
    ] {
        assert!(keys.contains(hint), "{hint} in {keys}");
    }
    // Ricerca: le lettere sono testo (anche `q`), Esc la cancella.
    press(&mut app, KeyCode::Char('/'));
    type_text(&mut app, "anna");
    let out = screen(&app);
    assert!(out.contains("1 di 2 interni"), "{out}");
    assert!(!out.contains("Mario Rossi"), "{out}");
    press(&mut app, KeyCode::Enter);
    press(&mut app, KeyCode::Esc);
    assert!(screen(&app).contains("Mario Rossi"));
    press(&mut app, KeyCode::Char('/'));
    type_text(&mut app, "zzz");
    let out = screen(&app);
    assert!(out.contains("Nessun interno corrisponde a «zzz»."), "{out}");
}

#[test]
fn empty_extension_list_explains_what_to_do() {
    let mut app = writer();
    open(&mut app, "Interni");
    reply(
        &mut app,
        Section::Extensions,
        Fetch::List,
        to_json(&ExtensionList {
            rows: Vec::new(),
            registration_available: true,
            calls: CallsAvailability::Hidden,
        }),
    );
    let out = screen(&app);
    assert!(out.contains("Nessun interno"), "{out}");
    assert!(out.contains("Crea il primo interno"), "{out}");
}

#[test]
fn creating_an_extension_shows_field_errors_then_the_credentials_once() {
    let mut app = writer();
    open(&mut app, "Interni");
    reply(&mut app, Section::Extensions, Fetch::List, ext_list());
    assert!(press(&mut app, KeyCode::Char('n')).is_empty());
    assert!(screen(&app).contains("Nuovo interno"));
    type_text(&mut app, "100");
    press(&mut app, KeyCode::Tab);
    type_text(&mut app, "Anna");
    let op = submitted(&press(&mut app, KeyCode::Enter));
    assert_eq!(
        op,
        Op::ExtensionCreate {
            input: ExtensionInput {
                number: "100".into(),
                display_name: "Anna".into(),
                outbound_caller_id: String::new(),
            }
        }
    );
    app.on_reply(Purpose::Submit, manage_error("number", DUPLICATE_EXTENSION));
    let out = screen(&app);
    assert!(out.contains("Il numero è già usato"), "{out}");
    assert!(out.contains("Nuovo interno"), "{out}");

    // Corretto e reinviato: le credenziali una volta sola.
    press(&mut app, KeyCode::Backspace);
    type_text(&mut app, "2");
    let op = submitted(&press(&mut app, KeyCode::Enter));
    assert!(matches!(op, Op::ExtensionCreate { input } if input.number == "102"));
    app.on_reply(Purpose::Submit, Ok(credentials("102")));
    let out = screen(&app);
    assert!(out.contains("Credenziali SIP dell'interno 102"), "{out}");
    assert!(out.contains("S3gretissima"), "{out}");
    assert!(out.contains("acme-102"), "{out}");
    assert!(out.contains("Copia ora la password"), "{out}");
    assert!(!out.contains("Nuovo interno"), "{out}");

    // Chiusa la finestra, la password non c'è più né a video né nello stato.
    press(&mut app, KeyCode::Enter);
    let out = screen(&app);
    assert!(!out.contains("S3gretissima"), "{out}");
    assert!(out.contains("✓ Interno 102 creato"), "{out}");
    assert!(
        !app.overlays
            .iter()
            .any(|o| matches!(o, Overlay::Credentials(_)))
    );
    assert!(app.overlays.is_empty());
    // L'elenco si rilegge.
    let now = app.now;
    assert!(
        app.on_tick(now)
            .contains(&call(Section::Extensions, Fetch::List, Op::ExtensionsList))
    );
}

#[test]
fn regenerating_the_sip_password_asks_and_shows_it_once() {
    let mut app = writer();
    open(&mut app, "Interni");
    reply(&mut app, Section::Extensions, Fetch::List, ext_list());
    press(&mut app, KeyCode::Down);
    assert!(press(&mut app, KeyCode::Char('r')).is_empty());
    let out = screen(&app);
    assert!(
        out.contains("Rigenerare la password SIP dell'interno 101?"),
        "{out}"
    );
    let actions = press(&mut app, KeyCode::Enter);
    assert_eq!(
        actions,
        vec![Action::Call {
            purpose: Purpose::Credentials,
            op: Op::ExtensionRegeneratePassword {
                number: "101".into()
            },
        }]
    );
    app.on_reply(Purpose::Credentials, Ok(credentials("101")));
    assert!(screen(&app).contains("S3gretissima"));
    press(&mut app, KeyCode::Esc);
    assert!(!screen(&app).contains("S3gretissima"));
    assert!(app.overlays.is_empty());
}

#[test]
fn credentials_are_dropped_when_the_session_expires() {
    let mut app = writer();
    open(&mut app, "Interni");
    reply(&mut app, Section::Extensions, Fetch::List, ext_list());
    press(&mut app, KeyCode::Char('r'));
    press(&mut app, KeyCode::Enter);
    app.on_reply(Purpose::Credentials, Ok(credentials("100")));
    assert!(screen(&app).contains("S3gretissima"));
    app.on_reply(
        Purpose::Manage(Section::Extensions, Fetch::List),
        Err(ClientError::Manage(ManageError::general(
            yggdrasil_ui::server::SESSION_MISSING,
        ))),
    );
    assert!(app.overlays.is_empty());
    assert!(!screen(&app).contains("S3gretissima"));
}

#[test]
fn deleting_an_extension_lists_the_blockers() {
    let mut app = writer();
    open(&mut app, "Interni");
    reply(&mut app, Section::Extensions, Fetch::List, ext_list());
    let actions = press(&mut app, KeyCode::Char('d'));
    assert_eq!(
        actions,
        vec![call(
            Section::Extensions,
            Fetch::Blockers,
            Op::ExtensionBlockers {
                number: "100".into()
            }
        )]
    );
    reply(
        &mut app,
        Section::Extensions,
        Fetch::Blockers,
        to_json(&ExtensionUsage {
            routes: vec!["entrata_sede".into()],
            queues: Vec::new(),
            hidden_routes: 2,
            hidden_queues: 0,
        }),
    );
    let out = screen(&app);
    assert!(out.contains("Eliminare l'interno 100?"), "{out}");
    assert!(out.contains("Non puoi eliminare l'interno"), "{out}");
    assert!(out.contains("• entrata_sede"), "{out}");
    assert!(out.contains("2 rotte che non puoi vedere"), "{out}");
    assert!(out.contains("Invio chiudi"), "{out}");
    // Bloccata: Invio chiude e basta.
    assert!(press(&mut app, KeyCode::Enter).is_empty());
    assert!(app.overlays.is_empty());

    // Senza blocchi, con l'avviso delle code: conferma ed eliminazione.
    press(&mut app, KeyCode::Char('d'));
    reply(
        &mut app,
        Section::Extensions,
        Fetch::Blockers,
        to_json(&ExtensionUsage {
            queues: vec!["500".into()],
            ..ExtensionUsage::default()
        }),
    );
    let out = screen(&app);
    assert!(out.contains("È membro delle code: 500."), "{out}");
    assert!(out.contains("L'operazione non si può annullare."), "{out}");
    let (purpose, op) = command(&press(&mut app, KeyCode::Enter));
    assert_eq!(
        op,
        Op::ExtensionDelete {
            number: "100".into()
        }
    );
    app.on_reply(purpose, Ok(Value::Null));
    assert!(screen(&app).contains("✓ Interno 100 eliminato"));
}

#[test]
fn deleting_from_the_detail_goes_back_to_the_list() {
    let mut app = writer();
    open(&mut app, "Interni");
    reply(&mut app, Section::Extensions, Fetch::List, ext_list());
    let (purpose, _) = only_call(&press(&mut app, KeyCode::Enter));
    // Il dettaglio non esiste più (eliminato): si torna all'elenco.
    app.on_reply(purpose, Ok(json!(null)));
    let out = screen(&app);
    assert!(out.contains("Anna Bianchi"), "{out}");
}

// --- Code -------------------------------------------------------------------

#[test]
fn queue_form_has_strategy_descriptions_and_searchable_members() {
    let mut app = writer();
    open(&mut app, "Code");
    reply(&mut app, Section::Queues, Fetch::List, queue_list());
    let out = screen(&app);
    assert!(out.contains("Assistenza"), "{out}");
    assert!(out.contains("Squillano tutti"), "{out}");
    assert!(out.contains("2 interni: 100, 101"), "{out}");

    let actions = press(&mut app, KeyCode::Char('n'));
    assert_eq!(
        actions,
        vec![call(
            Section::Queues,
            Fetch::NewForm,
            Op::QueueMemberOptions
        )]
    );
    reply(
        &mut app,
        Section::Queues,
        Fetch::NewForm,
        to_json(&vec![
            MemberOption {
                number: "100".into(),
                display_name: "Mario".into(),
            },
            MemberOption {
                number: "101".into(),
                display_name: "Anna".into(),
            },
            MemberOption {
                number: "102".into(),
                display_name: "Luca".into(),
            },
        ]),
    );
    assert!(screen(&app).contains("Nuova coda"));
    type_text(&mut app, "500");
    press(&mut app, KeyCode::Tab);
    type_text(&mut app, "Assistenza");
    press(&mut app, KeyCode::Tab);
    let out = screen(&app);
    assert!(out.contains("Tutti i membri squillano insieme"), "{out}");
    press(&mut app, KeyCode::Right);
    let out = screen(&app);
    assert!(out.contains("Il meno recente"), "{out}");
    assert!(out.contains("Squilla per primo il membro"), "{out}");
    press(&mut app, KeyCode::Tab);
    // Filtro dei membri: si scrive per cercare, Spazio sceglie.
    type_text(&mut app, "anna");
    let out = screen(&app);
    assert!(out.contains("101 · Anna"), "{out}");
    assert!(!out.contains("102 · Luca"), "{out}");
    press(&mut app, KeyCode::Char(' '));
    for _ in 0.."anna".len() {
        press(&mut app, KeyCode::Backspace);
    }
    let out = screen(&app);
    assert!(out.contains("1 scelti"), "{out}");
    assert!(out.contains("[x] 101 · Anna"), "{out}");
    let op = submitted(&press(&mut app, KeyCode::Enter));
    assert_eq!(
        op,
        Op::QueueCreate {
            input: QueueInput {
                number: "500".into(),
                display_name: "Assistenza".into(),
                strategy: "least_recent".into(),
                members: "101".into(),
            }
        }
    );
    app.on_reply(Purpose::Submit, manage_error("members", INVALID_MEMBERS));
    let out = screen(&app);
    assert!(out.contains("Membri non validi"), "{out}");
}

#[test]
fn queue_edit_keeps_missing_members_and_delete_lists_blockers() {
    let mut app = writer();
    open(&mut app, "Code");
    reply(&mut app, Section::Queues, Fetch::List, queue_list());
    let actions = press(&mut app, KeyCode::Char('e'));
    assert_eq!(
        actions,
        vec![call(
            Section::Queues,
            Fetch::EditForm,
            Op::QueueMemberOptions
        )]
    );
    reply(
        &mut app,
        Section::Queues,
        Fetch::EditForm,
        to_json(&vec![MemberOption {
            number: "100".into(),
            display_name: "Mario".into(),
        }]),
    );
    let out = screen(&app);
    assert!(out.contains("Modifica coda 500"), "{out}");
    assert!(out.contains("2 scelti"), "{out}");
    let op = submitted(&press(&mut app, KeyCode::Enter));
    assert_eq!(
        op,
        Op::QueueUpdate {
            input: QueueInput {
                number: "500".into(),
                display_name: "Assistenza".into(),
                strategy: "ring_all".into(),
                members: "100,101".into(),
            }
        }
    );
    app.on_reply(Purpose::Submit, Ok(Value::Null));
    assert!(screen(&app).contains("✓ Coda 500: modifiche salvate"));

    press(&mut app, KeyCode::Char('d'));
    reply(
        &mut app,
        Section::Queues,
        Fetch::Blockers,
        to_json(&QueueUsage {
            routes: vec!["entrata".into()],
            hidden_routes: 0,
        }),
    );
    let out = screen(&app);
    assert!(out.contains("Eliminare la coda 500?"), "{out}");
    assert!(out.contains("Non puoi eliminare la coda"), "{out}");
    assert!(out.contains("• entrata"), "{out}");
}

// --- Trunk ------------------------------------------------------------------

#[test]
fn trunk_list_shows_registration_and_approval_states() {
    let mut app = writer();
    open(&mut app, "Trunk");
    reply(&mut app, Section::Trunks, Fetch::List, trunk_list());
    let out = screen(&app);
    assert!(out.contains("● Registrato"), "{out}");
    assert!(out.contains("● In attesa di approvazione"), "{out}");
    assert!(out.contains("● Rifiutato"), "{out}");
    assert!(out.contains("sip.example.com:5060"), "{out}");
    assert!(
        out.contains("1 trunk per indirizzo IP è in attesa di approvazione"),
        "{out}"
    );
    // Ordine per nome: ipt, provider, rifiutato. Sul rifiutato la nuova
    // verifica, senza conferma.
    assert!(!key_bar(&app).contains("a nuova verifica"));
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::Down);
    assert!(key_bar(&app).contains("a nuova verifica"));
    let (purpose, op) = command(&press(&mut app, KeyCode::Char('a')));
    assert_eq!(
        op,
        Op::TrunkRequestApproval {
            name: "rifiutato".into()
        }
    );
    app.on_reply(purpose, Ok(Value::Null));
    assert!(screen(&app).contains("✓ Trunk rifiutato: nuova approvazione richiesta"));
}

#[test]
fn trunk_edit_never_prefills_the_password_and_checks_the_port() {
    let mut app = writer();
    open(&mut app, "Trunk");
    reply(&mut app, Section::Trunks, Fetch::List, trunk_list());
    press(&mut app, KeyCode::Down);
    let actions = press(&mut app, KeyCode::Char('e'));
    assert_eq!(
        actions,
        vec![call(
            Section::Trunks,
            Fetch::EditForm,
            Op::TrunkGet {
                name: "provider".into()
            }
        )]
    );
    reply(
        &mut app,
        Section::Trunks,
        Fetch::EditForm,
        to_json(&Some(TrunkDetail {
            name: "provider".into(),
            display_name: "Provider".into(),
            host: "sip.example.com".into(),
            port: 5060,
            auth_mode: TrunkMode::Registration,
            username: "u1".into(),
            caller_id: None,
            status: TrunkStatus::Registration(RegistrationState::Registered),
            rejection_reason: None,
            password_set: true,
            used_by: None,
        })),
    );
    let out = screen(&app);
    assert!(out.contains("Modifica trunk provider"), "{out}");
    // Campi: descrizione, autenticazione, host, porta, utente, password.
    for _ in 0..3 {
        press(&mut app, KeyCode::Tab);
    }
    for _ in 0..4 {
        press(&mut app, KeyCode::Backspace);
    }
    type_text(&mut app, "0");
    assert!(press(&mut app, KeyCode::Enter).is_empty());
    let out = screen(&app);
    assert!(out.contains("Porta non valida"), "{out}");
    press(&mut app, KeyCode::Backspace);
    type_text(&mut app, "5061");
    press(&mut app, KeyCode::Tab);
    press(&mut app, KeyCode::Tab);
    let out = screen(&app);
    assert!(
        out.contains("Password impostata: non viene mai mostrata"),
        "{out}"
    );
    let op = submitted(&press(&mut app, KeyCode::Enter));
    assert_eq!(
        op,
        Op::TrunkUpdate {
            input: TrunkInput {
                name: "provider".into(),
                display_name: "Provider".into(),
                host: "sip.example.com".into(),
                port: "5061".into(),
                auth_mode: "registration".into(),
                username: "u1".into(),
                password: String::new(),
                caller_id: String::new(),
            }
        }
    );
    app.on_reply(Purpose::Submit, manage_error("port", INVALID_PORT));
    assert!(screen(&app).contains("Porta non valida"));
}

#[test]
fn trunk_delete_lists_routes_of_both_directions() {
    let mut app = writer();
    open(&mut app, "Trunk");
    reply(&mut app, Section::Trunks, Fetch::List, trunk_list());
    let actions = press(&mut app, KeyCode::Char('d'));
    assert_eq!(
        actions,
        vec![call(
            Section::Trunks,
            Fetch::Blockers,
            Op::TrunkBlockers { name: "ipt".into() }
        )]
    );
    reply(
        &mut app,
        Section::Trunks,
        Fetch::Blockers,
        to_json(&TrunkUsage {
            outbound: vec!["uscita".into()],
            inbound: vec!["entrata".into()],
            hidden_routes: 0,
        }),
    );
    let out = screen(&app);
    assert!(out.contains("Eliminare il trunk ipt?"), "{out}");
    assert!(out.contains("finché lo usano queste rotte"), "{out}");
    assert!(out.contains("• uscita (in uscita)"), "{out}");
    assert!(out.contains("• entrata (in entrata)"), "{out}");
}

// --- Rotte in uscita --------------------------------------------------------

#[test]
fn outbound_routes_reorder_with_k_and_j() {
    let mut app = writer();
    open(&mut app, "Rotte uscita");
    let r1 = outbound_row("r1", 10, RouteTrunkState::Active);
    let r2 = outbound_row("r2", 20, RouteTrunkState::Pending);
    reply(
        &mut app,
        Section::OutboundRoutes,
        Fetch::List,
        outbound_list(vec![r1.clone(), r2.clone()]),
    );
    let out = screen(&app);
    assert!(out.contains("toglie 1 cifra, aggiunge 39"), "{out}");
    assert!(out.contains("sede (in a…"), "{out}");
    assert!(key_bar(&app).contains("K J sposta"));
    // La prima non sale.
    assert!(press(&mut app, KeyCode::Char('K')).is_empty());
    let (purpose, op) = command(&press(&mut app, KeyCode::Char('J')));
    assert_eq!(
        op,
        Op::OutboundRouteMove {
            name: "r1".into(),
            direction: "down".into()
        }
    );
    app.on_reply(purpose, Ok(Value::Null));
    assert!(screen(&app).contains("✓ Rotta r1 spostata più in basso"));
    let now = app.now;
    assert!(app.on_tick(now).contains(&call(
        Section::OutboundRoutes,
        Fetch::List,
        Op::OutboundRoutesList
    )));
    reply(
        &mut app,
        Section::OutboundRoutes,
        Fetch::List,
        outbound_list(vec![r2, r1]),
    );
    // La rotta spostata resta scelta: ora sale.
    let (_, op) = command(&press(&mut app, KeyCode::Char('K')));
    assert_eq!(
        op,
        Op::OutboundRouteMove {
            name: "r1".into(),
            direction: "up".into()
        }
    );
}

#[test]
fn outbound_form_previews_the_number_and_checks_numbers() {
    let mut app = writer();
    open(&mut app, "Rotte uscita");
    reply(
        &mut app,
        Section::OutboundRoutes,
        Fetch::List,
        outbound_list(Vec::new()),
    );
    assert!(screen(&app).contains("Nessuna rotta in uscita"));
    let actions = press(&mut app, KeyCode::Char('n'));
    assert_eq!(
        actions,
        vec![call(
            Section::OutboundRoutes,
            Fetch::NewForm,
            Op::OutboundRouteOptions
        )]
    );
    reply(
        &mut app,
        Section::OutboundRoutes,
        Fetch::NewForm,
        to_json(&OutboundFormOptions {
            trunks: Some(vec![sede()]),
            next_priority: 30,
        }),
    );
    let out = screen(&app);
    assert!(out.contains("Nuova rotta in uscita"), "{out}");
    assert!(out.contains("Scrivi un numero di prova"), "{out}");
    // Nome, pattern, cifre da togliere, prefisso, numero di prova.
    type_text(&mut app, "cell");
    press(&mut app, KeyCode::Tab);
    type_text(&mut app, "_3X.");
    press(&mut app, KeyCode::Tab);
    press(&mut app, KeyCode::Tab);
    type_text(&mut app, "+39");
    press(&mut app, KeyCode::Tab);
    type_text(&mut app, "333 1234567");
    let out = screen(&app);
    assert!(
        out.contains("La rotta prende 3331234567: sul trunk esce +393331234567."),
        "{out}"
    );
    press(&mut app, KeyCode::Backspace);
    for _ in 0..10 {
        press(&mut app, KeyCode::Backspace);
    }
    type_text(&mut app, "0212345");
    assert!(
        screen(&app).contains("Il pattern non prende 0212345"),
        "{}",
        screen(&app)
    );

    // Priorità non numerica: errore del campo, niente invio.
    press(&mut app, KeyCode::Tab);
    press(&mut app, KeyCode::Tab);
    press(&mut app, KeyCode::Backspace);
    press(&mut app, KeyCode::Backspace);
    type_text(&mut app, "x");
    assert!(press(&mut app, KeyCode::Enter).is_empty());
    assert!(screen(&app).contains(&INVALID_PRIORITY[..20]));
    press(&mut app, KeyCode::Backspace);
    type_text(&mut app, "30");
    // Cifre da togliere oltre 20: errore del campo.
    for _ in 0..4 {
        press(&mut app, KeyCode::BackTab);
    }
    press(&mut app, KeyCode::Backspace);
    type_text(&mut app, "25");
    assert!(press(&mut app, KeyCode::Enter).is_empty());
    assert!(screen(&app).contains(&INVALID_STRIP[..28]));
    press(&mut app, KeyCode::Backspace);
    press(&mut app, KeyCode::Backspace);
    type_text(&mut app, "0");
    let op = submitted(&press(&mut app, KeyCode::Enter));
    assert_eq!(
        op,
        Op::OutboundRouteCreate {
            input: OutboundRouteInput {
                name: "cell".into(),
                priority: "30".into(),
                pattern: "_3X.".into(),
                strip: "0".into(),
                prepend: "+39".into(),
                trunk: "sede".into(),
                caller_id: String::new(),
            }
        }
    );
    app.on_reply(
        Purpose::Submit,
        manage_error("pattern", yggdrasil_ui::server::INVALID_PATTERN),
    );
    assert!(screen(&app).contains("Pattern non valido"));
}

#[test]
fn outbound_delete_asks_confirmation() {
    let mut app = writer();
    open(&mut app, "Rotte uscita");
    reply(
        &mut app,
        Section::OutboundRoutes,
        Fetch::List,
        outbound_list(vec![outbound_row("r1", 10, RouteTrunkState::Active)]),
    );
    assert!(press(&mut app, KeyCode::Char('d')).is_empty());
    let out = screen(&app);
    assert!(out.contains("Eliminare la rotta r1?"), "{out}");
    assert!(out.contains("passeranno alle rotte successive"), "{out}");
    let (_, op) = command(&press(&mut app, KeyCode::Enter));
    assert_eq!(op, Op::OutboundRouteDelete { name: "r1".into() });
}

// --- Rotte in entrata -------------------------------------------------------

fn inbound_options(lists: bool) -> Value {
    let destinations = |number: &str, name: &str| {
        lists.then(|| {
            vec![DestinationOption {
                number: number.into(),
                display_name: name.into(),
            }]
        })
    };
    to_json(&InboundFormOptions {
        trunks: Some(vec![sede()]),
        extensions: destinations("100", "Mario"),
        queues: destinations("500", "Assistenza"),
    })
}

#[test]
fn inbound_form_with_any_number_and_destinations() {
    let mut app = writer();
    open(&mut app, "Rotte entrata");
    reply(
        &mut app,
        Section::InboundRoutes,
        Fetch::List,
        inbound_list(),
    );
    let out = screen(&app);
    assert!(out.contains("Qualsiasi numero"), "{out}");
    assert!(out.contains("Interno 100"), "{out}");
    let actions = press(&mut app, KeyCode::Char('n'));
    assert_eq!(
        actions,
        vec![call(
            Section::InboundRoutes,
            Fetch::NewForm,
            Op::InboundRouteOptions
        )]
    );
    reply(
        &mut app,
        Section::InboundRoutes,
        Fetch::NewForm,
        inbound_options(true),
    );
    assert!(screen(&app).contains("Nuova rotta in entrata"));
    // Nome, trunk, numero chiamato, DID, destinazione.
    type_text(&mut app, "principale2");
    press(&mut app, KeyCode::Tab);
    press(&mut app, KeyCode::Tab);
    press(&mut app, KeyCode::Right);
    let out = screen(&app);
    assert!(out.contains("Qualsiasi numero"), "{out}");
    assert!(out.contains("Prende tutte le chiamate del trunk"), "{out}");
    press(&mut app, KeyCode::Tab);
    press(&mut app, KeyCode::Tab);
    assert!(screen(&app).contains("Interno 100 · Mario"));
    press(&mut app, KeyCode::Right);
    assert!(screen(&app).contains("Coda 500 · Assistenza"));
    let op = submitted(&press(&mut app, KeyCode::Enter));
    assert_eq!(
        op,
        Op::InboundRouteCreate {
            input: InboundRouteInput {
                name: "principale2".into(),
                trunk: "sede".into(),
                did: "any".into(),
                destination_type: "queue".into(),
                destination_number: "500".into(),
            }
        }
    );
    app.on_reply(Purpose::Submit, manage_error("did", INVALID_DID));
    assert!(screen(&app).contains("Numero chiamato (DID) non valido"));
}

#[test]
fn inbound_form_without_lists_asks_to_type_the_destination() {
    let mut app = writer();
    open(&mut app, "Rotte entrata");
    reply(
        &mut app,
        Section::InboundRoutes,
        Fetch::List,
        inbound_list(),
    );
    // Modifica: DID "any" e destinazione attuale da scrivere.
    press(&mut app, KeyCode::Char('e'));
    reply(
        &mut app,
        Section::InboundRoutes,
        Fetch::EditForm,
        inbound_options(false),
    );
    let out = screen(&app);
    assert!(out.contains("Modifica rotta principale"), "{out}");
    assert!(out.contains("Tipo di destinazione"), "{out}");
    // Trunk, numero chiamato, DID, tipo, numero: scritto il DID esatto.
    press(&mut app, KeyCode::Tab);
    press(&mut app, KeyCode::Left);
    press(&mut app, KeyCode::Tab);
    type_text(&mut app, "+390212345678");
    let op = submitted(&press(&mut app, KeyCode::Enter));
    assert_eq!(
        op,
        Op::InboundRouteUpdate {
            input: InboundRouteInput {
                name: "principale".into(),
                trunk: "sede".into(),
                did: "+390212345678".into(),
                destination_type: "extension".into(),
                destination_number: "100".into(),
            }
        }
    );
}

#[test]
fn inbound_delete_asks_confirmation() {
    let mut app = writer();
    open(&mut app, "Rotte entrata");
    reply(
        &mut app,
        Section::InboundRoutes,
        Fetch::List,
        inbound_list(),
    );
    press(&mut app, KeyCode::Char('d'));
    let out = screen(&app);
    assert!(out.contains("Eliminare la rotta principale?"), "{out}");
    let (_, op) = command(&press(&mut app, KeyCode::Enter));
    assert_eq!(
        op,
        Op::InboundRouteDelete {
            name: "principale".into()
        }
    );
}

/// La riga scelta (che inizia con `first`) contiene `last` e non va a
/// capo: la riga sotto, nell'area del contenuto, è vuota.
fn assert_row_on_one_line(out: &str, first: &str, last: &str) {
    let lines: Vec<&str> = out.lines().collect();
    let index = lines
        .iter()
        .position(|line| line.contains(&format!("› {first}")))
        .unwrap_or_else(|| panic!("riga scelta assente:\n{out}"));
    assert!(lines[index].contains(last), "{last} non sulla riga:\n{out}");
    let below: String = lines[index + 1].chars().skip(16).collect();
    assert!(below.trim().is_empty(), "la riga va a capo:\n{out}");
}

#[test]
fn every_section_row_fits_the_content_width_with_long_texts() {
    let long = |c: char| c.to_string().repeat(64);
    // Interni.
    let mut app = writer();
    open(&mut app, "Interni");
    reply(
        &mut app,
        Section::Extensions,
        Fetch::List,
        to_json(&ExtensionList {
            rows: vec![ExtensionRow {
                number: long('9'),
                display_name: "Nome lunghissimo con accenti àèìòù ".repeat(3),
                outbound_caller_id: Some("+".repeat(20)),
                registration: RegistrationState::NotRegistered,
                active_calls: Some(9999),
            }],
            registration_available: false,
            calls: CallsAvailability::Known,
        }),
    );
    let out = screen(&app);
    assert!(
        out.contains("Stato di registrazione non disponibile"),
        "{out}"
    );
    assert_row_on_one_line(&out, "99999", "9999 ");
    // Code.
    let mut app = writer();
    open(&mut app, "Code");
    reply(
        &mut app,
        Section::Queues,
        Fetch::List,
        to_json(&vec![QueueRow {
            number: long('5'),
            display_name: long('à'),
            strategy: Strategy::LeastRecent,
            members: (0..7).map(|_| long('1')).collect(),
        }]),
    );
    assert_row_on_one_line(&screen(&app), "55555", "7 interni");
    // Trunk.
    let mut app = writer();
    open(&mut app, "Trunk");
    reply(
        &mut app,
        Section::Trunks,
        Fetch::List,
        to_json(&TrunkList {
            rows: vec![TrunkRow {
                name: long('t'),
                display_name: long('d'),
                host: "h".repeat(253),
                port: 65535,
                auth_mode: TrunkMode::Ip,
                caller_id: None,
                status: TrunkStatus::Pending,
            }],
            registration_available: true,
        }),
    );
    assert_row_on_one_line(&screen(&app), "ttttt", "● In attesa di approvazione");
    // Rotte in uscita: la trasformazione di 28 caratteri.
    let mut app = writer();
    open(&mut app, "Rotte uscita");
    let mut row = outbound_row(&long('r'), 10, RouteTrunkState::Pending);
    row.pattern = "_".repeat(40);
    row.trunk = long('s');
    row.strip = 2;
    row.prepend = "+39".into();
    reply(
        &mut app,
        Section::OutboundRoutes,
        Fetch::List,
        outbound_list(vec![row]),
    );
    assert_row_on_one_line(&screen(&app), "rrrrr", "aggiunge +");
    // Rotte in entrata.
    let mut app = writer();
    open(&mut app, "Rotte entrata");
    reply(
        &mut app,
        Section::InboundRoutes,
        Fetch::List,
        to_json(&InboundRouteList {
            rows: vec![InboundRouteRow {
                name: long('e'),
                trunk: long('s'),
                did: format!("+{}", "1".repeat(20)),
                destination_type: DestinationType::Queue,
                destination_number: long('5'),
                trunk_state: Some(RouteTrunkState::Rejected),
            }],
            trunks_visible: true,
        }),
    );
    assert_row_on_one_line(&screen(&app), "eeeee", "Coda 5");
}

#[test]
fn late_detail_reply_of_another_item_is_dropped() {
    let mut app = writer();
    open(&mut app, "Interni");
    reply(&mut app, Section::Extensions, Fetch::List, ext_list());
    let (first, _) = only_call(&press(&mut app, KeyCode::Enter));
    press(&mut app, KeyCode::Esc);
    press(&mut app, KeyCode::Down);
    let (second, op) = only_call(&press(&mut app, KeyCode::Enter));
    assert_eq!(
        op,
        Op::ExtensionGet {
            number: "101".into()
        }
    );
    assert_ne!(first, second);
    let detail = |number: &str, name: &str| {
        to_json(&Some(ExtensionDetail {
            number: number.into(),
            display_name: name.into(),
            sip_username: format!("acme-{number}"),
            outbound_caller_id: None,
            registration: RegistrationState::Registered,
            active_calls: None,
            calls: CallsAvailability::Hidden,
            sip_server: None,
            sip_port: 5060,
        }))
    };
    // La risposta tardiva per 100 non riempie né chiude il dettaglio di 101.
    app.on_reply(first, Ok(detail("100", "Mario Rossi")));
    let out = screen(&app);
    assert!(out.contains("Interno 101"), "{out}");
    assert!(!out.contains("acme-100"), "{out}");
    app.on_reply(first, Ok(json!(null)));
    assert!(screen(&app).contains("Interno 101"));
    app.on_reply(second, Ok(detail("101", "Anna Bianchi")));
    assert!(screen(&app).contains("acme-101"));
}

#[test]
fn queue_detail_sorts_members_and_labels_them_like_the_web() {
    let member = |number: &str, name: Option<&str>| QueueMember {
        number: number.into(),
        display_name: name.map(str::to_string),
    };
    let detail = |names_visible: bool| {
        to_json(&Some(QueueDetail {
            number: "500".into(),
            display_name: "Assistenza".into(),
            strategy: Strategy::RingAll,
            members: vec![
                member("102", Some("Luca")),
                member("9", None),
                member("100", Some("Mario")),
            ],
            names_visible,
        }))
    };
    let mut app = tenant(Permissions::all(AccessLevel::Lettura));
    open(&mut app, "Code");
    reply(&mut app, Section::Queues, Fetch::List, queue_list());
    let (purpose, _) = only_call(&press(&mut app, KeyCode::Enter));
    app.on_reply(purpose, Ok(detail(true)));
    let out = screen(&app);
    let at = |text: &str| out.find(text).unwrap_or_else(|| panic!("{text}:\n{out}"));
    assert!(at("9 · interno inesistente") < at("100 · Mario"));
    assert!(at("100 · Mario") < at("102 · Luca"));
    app.on_reply(purpose, Ok(detail(false)));
    let out = screen(&app);
    assert!(out.contains("100 · nome non visibile"), "{out}");
}

#[test]
fn tall_trunk_form_scrolls_to_the_focused_field() {
    let mut app = writer();
    open(&mut app, "Trunk");
    reply(&mut app, Section::Trunks, Fetch::List, trunk_list());
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::Char('e'));
    reply(
        &mut app,
        Section::Trunks,
        Fetch::EditForm,
        to_json(&Some(TrunkDetail {
            name: "provider".into(),
            display_name: "Provider".into(),
            host: "sip.example.com".into(),
            port: 5060,
            auth_mode: TrunkMode::Registration,
            username: "u1".into(),
            caller_id: None,
            status: TrunkStatus::Registration(RegistrationState::Registered),
            rejection_reason: None,
            password_set: true,
            used_by: None,
        })),
    );
    // Quattro errori di campo insieme.
    let Some(Overlay::Form(overlay)) = app.overlays.last_mut() else {
        panic!("modulo assente");
    };
    for (field, message) in [
        ("host", INVALID_HOST),
        ("port", INVALID_PORT),
        ("username", INVALID_USERNAME),
        ("caller_id", INVALID_CALLER_ID),
    ] {
        if let Some(f) = overlay.form.field_mut(field) {
            f.error = Some(message.to_string());
        }
    }
    // Modo per IP: il suggerimento più lungo.
    press(&mut app, KeyCode::Tab);
    press(&mut app, KeyCode::Right);
    let out = screen(&app);
    assert!(out.contains("› Autenticazione"), "{out}");
    assert!(out.contains("Il provider riconosce"), "{out}");
    assert!(out.contains("torna in attesa di approvazione."), "{out}");
    assert!(out.contains("Invio conferma"), "{out}");
    // Fino all'ultimo campo: campo ed errore visibili.
    for _ in 0..5 {
        press(&mut app, KeyCode::Tab);
    }
    let out = screen(&app);
    assert!(out.contains("› CallerID"), "{out}");
    assert!(out.contains("Numero presentato non valido"), "{out}");
    assert!(out.contains("Invio conferma"), "{out}");
}

#[test]
fn reordering_is_disabled_while_searching() {
    let mut app = writer();
    open(&mut app, "Rotte uscita");
    reply(
        &mut app,
        Section::OutboundRoutes,
        Fetch::List,
        outbound_list(vec![
            outbound_row("r1", 10, RouteTrunkState::Active),
            outbound_row("r2", 20, RouteTrunkState::Active),
            outbound_row("r3", 30, RouteTrunkState::Active),
        ]),
    );
    press(&mut app, KeyCode::Char('/'));
    type_text(&mut app, "r3");
    press(&mut app, KeyCode::Enter);
    assert!(!key_bar(&app).contains("K J"), "{}", key_bar(&app));
    assert!(press(&mut app, KeyCode::Char('K')).is_empty());
    assert!(press(&mut app, KeyCode::Char('J')).is_empty());
    // Senza filtro torna.
    press(&mut app, KeyCode::Esc);
    assert!(key_bar(&app).contains("K J sposta"));
}

#[test]
fn form_errors_without_a_field_go_on_top() {
    let mut app = writer();
    open(&mut app, "Interni");
    reply(&mut app, Section::Extensions, Fetch::List, ext_list());
    press(&mut app, KeyCode::Char('e'));
    let op = submitted(&press(&mut app, KeyCode::Enter));
    assert!(matches!(op, Op::ExtensionUpdate { input } if input.number == "100"));
    app.on_reply(
        Purpose::Submit,
        Err(ClientError::Manage(ManageError::general(
            yggdrasil_ui::server::MODIFIED,
        ))),
    );
    let out = screen(&app);
    assert!(out.contains("L'elemento è stato modificato"), "{out}");
    assert!(out.contains("Modifica interno 100"), "{out}");
}
