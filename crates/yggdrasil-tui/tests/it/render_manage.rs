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
    ClientError, Identity, InitSystem, LogPaths, ManageError, Op, Permissions, RecordTarget,
    ServiceMode,
};
use yggdrasil_ui::server::{
    AccessLevel, CallsAvailability, DUPLICATE_EXTENSION, DestinationOption, DestinationType,
    ExtensionChoices, ExtensionDetail, ExtensionInput, ExtensionList, ExtensionRow, ExtensionUsage,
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
        must_change_password: false,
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
    // Le letture in più del dettaglio (follow-me, operatori dal vivo, uscite
    // rifiutate) hanno i loro test in `render_call_apps.rs`.
    let calls: Vec<&Action> = actions
        .iter()
        .filter(|action| {
            !matches!(
                action,
                Action::Call {
                    purpose: Purpose::Manage(_, Fetch::More(..)),
                    ..
                }
            )
        })
        .collect();
    match calls.as_slice() {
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
        encryption: "nessuna".into(),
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
            destination_priority: None,
            external_class: None,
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
            // Telefoni dopo Interni, come in `tenant_nav`.
            "Telefoni",
            "Code",
            "Audio",
            "IVR",
            "Ring group",
            "Parcheggio",
            "Paging",
            // Segreteria e conferenze vengono da `Permissions`, come le
            // altre voci.
            "Segreteria",
            "Conferenze",
            "Trunk",
            "Rotte uscita",
            "Rotte entrata",
            "Orari",
            "Classi",
            "Chiamate",
            // La rubrica precede il registro chiamate.
            "Rubrica",
            "CDR",
            "Registrazioni",
            "Impostazioni",
            // Utenti e ruoli con `Users: Elenco`; il cambio password è di tutti.
            "Utenti",
            "Ruoli",
            // Le applicazioni con `Applications: Elenco`.
            "Applicazioni",
            // Token personali: l'elenco con `Users: Elenco`, i propri di tutti.
            "Token personali",
            "I miei token",
            "Cambia password"
        ]
    );
    let app = tenant(Permissions {
        queues: AccessLevel::Elenco,
        ..Permissions::default()
    });
    assert_eq!(
        app.menu_labels(),
        vec!["Code", "I miei token", "Cambia password"]
    );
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
            user: None,
            encryption: "nessuna".into(),
            number: "100".into(),
            display_name: "Mario Rossi".into(),
            sip_username: "acme-100".into(),
            outbound_caller_id: Some("+390212345678".into()),
            registration: RegistrationState::Registered,
            active_calls: Some(1),
            calls: CallsAvailability::Known,
            sip_server: None,
            sip_port: 5060,
            devices: Default::default(),
            webrtc: false,
        }))),
    );
    let out = screen(&app);
    assert!(out.contains("Interno 100"), "{out}");
    assert!(
        out.contains("Registrazione del telefono: ● Registrato"),
        "{out}"
    );
    assert!(out.contains("Chiamate in corso: 1"), "{out}");
    // Le credenziali stanno in fondo: si scorre.
    for _ in 0..30 {
        press(&mut app, KeyCode::Down);
    }
    let out = screen(&app);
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
    // Prima del modulo si chiede se il SIP cifrato è acceso.
    let actions = press(&mut app, KeyCode::Char('n'));
    assert_eq!(
        actions,
        vec![call(
            Section::Extensions,
            Fetch::NewForm,
            Op::ExtensionFormOptions
        )]
    );
    reply(
        &mut app,
        Section::Extensions,
        Fetch::NewForm,
        to_json(&ExtensionChoices::default()),
    );
    assert!(screen(&app).contains("Nuovo interno"));
    type_text(&mut app, "100");
    press(&mut app, KeyCode::Tab);
    type_text(&mut app, "Anna");
    let op = submitted(&press(&mut app, KeyCode::Enter));
    assert_eq!(
        op,
        Op::ExtensionCreate {
            input: ExtensionInput {
                encryption: "nessuna".into(),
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
            apps: Vec::new(),
            hidden_apps: 0,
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
            apps: Vec::new(),
            hidden_apps: 0,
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
        vec![
            call(Section::Queues, Fetch::EditForm, Op::QueueMemberOptions),
            call(
                Section::Queues,
                Fetch::EditForm,
                Op::RecordOptionsGet {
                    target: RecordTarget::Queue,
                    key: "500".into()
                }
            ),
        ]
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
    reply(&mut app, Section::Queues, Fetch::EditForm, Value::Null);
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
            apps: Vec::new(),
            hidden_apps: 0,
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
            transport: "udp".into(),
            encryption: "nessuna".into(),
            accepts_foreign_cli: false,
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
                transport: "udp".into(),
                encryption: "nessuna".into(),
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
        ..InboundFormOptions::default()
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
    assert!(screen(&app).contains("100 · Mario"));
    press(&mut app, KeyCode::Right);
    assert!(screen(&app).contains("500 · Assistenza"));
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
                destination_priority: None,
                external_class: None,
                full_editor: true,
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
    for value in [
        inbound_list()["rows"][0].clone(),
        inbound_options(false),
        json!({
            "rules": [],
            "fallback": {"kind": "extension", "number": "100", "priority": null},
            "missing_schedules": [],
        }),
        Value::Null,
    ] {
        reply(&mut app, Section::InboundRoutes, Fetch::EditForm, value);
    }
    let out = screen(&app);
    assert!(out.contains("Modifica rotta principale"), "{out}");
    assert!(out.contains("Destinazione"), "{out}");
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
                destination_priority: None,
                external_class: None,
                full_editor: true,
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
                encryption: "nessuna".into(),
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
                destination_priority: None,
                external_class: None,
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
            user: None,
            encryption: "nessuna".into(),
            number: number.into(),
            display_name: name.into(),
            sip_username: format!("acme-{number}"),
            outbound_caller_id: None,
            registration: RegistrationState::Registered,
            active_calls: None,
            calls: CallsAvailability::Hidden,
            sip_server: None,
            sip_port: 5060,
            devices: Default::default(),
            webrtc: false,
        }))
    };
    // La risposta tardiva per 100 non riempie né chiude il dettaglio di 101.
    app.on_reply(first, Ok(detail("100", "Mario Rossi")));
    let out = screen(&app);
    assert!(out.contains("Interno 101"), "{out}");
    assert!(!out.contains("Mario Rossi"), "{out}");
    app.on_reply(first, Ok(json!(null)));
    assert!(screen(&app).contains("Interno 101"));
    app.on_reply(second, Ok(detail("101", "Anna Bianchi")));
    assert!(screen(&app).contains("Nome: Anna Bianchi"));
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
            transport: "udp".into(),
            encryption: "nessuna".into(),
            accepts_foreign_cli: false,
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
    reply(
        &mut app,
        Section::Extensions,
        Fetch::EditForm,
        to_json(&Some(ExtensionDetail {
            user: None,
            encryption: "nessuna".into(),
            number: "100".into(),
            display_name: "Mario Rossi".into(),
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
    reply(&mut app, Section::Extensions, Fetch::EditForm, Value::Null);
    reply(&mut app, Section::Extensions, Fetch::EditForm, Value::Null);
    let op = submitted(&press(&mut app, KeyCode::Enter));
    assert!(matches!(op, Op::ExtensionSave { input } if input.number == "100"));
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

// --- Registro chiamate e impostazioni -----------------------------------------

mod cdr {
    use super::*;
    use yggdrasil_ui::server::{
        CdrPage, CdrPartyRow, CdrQuery, CdrRow, CdrStepRow, PathViewChoice, TenantSettingsForm,
        step_columns, step_sentence,
    };

    fn party(number: &str, name: Option<&str>, external: bool) -> CdrPartyRow {
        CdrPartyRow {
            number: number.into(),
            name: name.map(str::to_string),
            external,
            contact: None,
        }
    }

    fn step(offset_ms: i64, kind: &str, subject: &str) -> CdrStepRow {
        CdrStepRow {
            offset_ms,
            kind: kind.into(),
            subject: subject.into(),
            external: false,
            outcome: None,
            duration_ms: None,
            detail: None,
            from: None,
            name: None,
        }
    }

    fn steps() -> Vec<CdrStepRow> {
        vec![
            CdrStepRow {
                detail: Some("0612345678".into()),
                ..step(0, "inbound_trunk", "Telecom")
            },
            step(10, "inbound_route", "Centralino"),
            CdrStepRow {
                outcome: Some("risposto".into()),
                duration_ms: Some(22_000),
                ..step(29_000, "ring", "202")
            },
            CdrStepRow {
                detail: Some("16 Normal Clearing".into()),
                ..step(272_000, "hangup", "chiamante")
            },
        ]
    }

    fn row(id: &str, started: &str, caller: &str) -> CdrRow {
        CdrRow {
            id: id.into(),
            started: started.into(),
            caller: party(caller, Some("Mario Rossi"), true),
            callee: party("202", Some("Luisa"), false),
            country: Some(("IT".into(), "Italia".into())),
            talk_ms: 221_000,
            total_ms: 272_000,
            direction: "Entrata".into(),
            outcome: "Risposta".into(),
            answered_by: Some("202".into()),
            incomplete: false,
            steps: steps(),
        }
    }

    fn page(rows: Vec<CdrRow>, has_more: bool, view: PathViewChoice) -> Value {
        to_json(&CdrPage {
            rows,
            page: 0,
            has_more,
            view,
            numbers_visible: false,
        })
    }

    /// Purpose e operazione della ricerca fra le azioni.
    fn search(actions: &[Action]) -> (Purpose, CdrQuery) {
        actions
            .iter()
            .find_map(|action| match action {
                Action::Call {
                    purpose,
                    op: Op::CdrSearch { query },
                } => Some((*purpose, query.clone())),
                _ => None,
            })
            .expect("una ricerca")
    }

    fn opened(view: PathViewChoice) -> App {
        let mut app = writer();
        let actions = open(&mut app, "CDR");
        let (purpose, query) = search(&actions);
        assert_eq!(query, CdrQuery::default());
        let rows = vec![
            row("1", "2026-10-30 09:15:02", "+39 333 ••• •567"),
            row("2", "2026-10-30 08:01:44", "+39 333 ••• •999"),
        ];
        app.on_reply(purpose, Ok(page(rows, true, view)));
        app
    }

    #[test]
    fn cdr_list_fits_80_columns() {
        let app = opened(PathViewChoice::Timeline);
        let out = screen(&app);
        for line in out.lines() {
            assert!(line.chars().count() <= 80, "{line}");
        }
        for text in ["Inizio", "Da", "Paese", "Durata", "Esito"] {
            assert!(out.contains(text), "manca {text}:\n{out}");
        }
        assert!(out.contains("10-30 09:15:02"), "{out}");
        assert!(out.contains("10-30 08:01:44"), "{out}");
        // Il numero censurato (16 colonne) è tagliato a sinistra con "…":
        // la coda, che distingue i numeri, resta visibile.
        assert!(out.contains("•• •567"), "{out}");
        assert!(out.contains("•• •999"), "{out}");
        assert!(out.contains("3:41"), "{out}");
        assert!(out.contains("Risposta"), "{out}");
        assert!(out.contains("IT"), "{out}");
        // Il numero troppo lungo è tagliato con "…", mai a capo.
        assert!(out.contains('…'), "{out}");
        assert!(out.contains("Pagina 1"), "{out}");
    }

    #[test]
    fn cdr_expanded_timeline() {
        let mut app = opened(PathViewChoice::Timeline);
        press(&mut app, KeyCode::Enter);
        let out = screen(&app);
        for step in steps() {
            let line = format!(
                "{}  {}",
                yggdrasil_ui::server::format_offset(step.offset_ms),
                step_sentence(&step)
            );
            assert!(out.contains(&line), "manca «{line}»:\n{out}");
        }
        // Un secondo Invio chiude la riga.
        press(&mut app, KeyCode::Enter);
        assert!(!screen(&app).contains("Rotta in entrata Centralino"));
    }

    #[test]
    fn cdr_expanded_table_after_v() {
        let mut app = opened(PathViewChoice::Timeline);
        let actions = press(&mut app, KeyCode::Char('v'));
        let [Action::Call { purpose, op }] = actions.as_slice() else {
            panic!("{actions:?}");
        };
        assert_eq!(
            *op,
            Op::CdrSetView {
                view: PathViewChoice::Table
            }
        );
        app.on_reply(*purpose, Ok(Value::Null));
        press(&mut app, KeyCode::Enter);
        let out = screen(&app);
        for header in ["Tempo", "Passaggio", "Oggetto", "Esito", "Durata"] {
            assert!(out.contains(header), "manca {header}:\n{out}");
        }
        for step in steps() {
            // Tempo e passaggio entrano sempre interi; oggetto ed esito
            // sono tagliati con "…" se la riga è stretta.
            let [offset, kind, object, ..] = step_columns(&step);
            for text in [offset, kind] {
                assert!(out.contains(&text), "manca «{text}»:\n{out}");
            }
            let shown: String = object.chars().take(10).collect();
            assert!(out.contains(&shown), "manca «{shown}»:\n{out}");
        }
        assert!(out.contains("risposto"), "{out}");
        for line in out.lines() {
            assert!(line.chars().count() <= 80, "{line}");
        }
    }

    #[test]
    fn cdr_view_choice_from_the_server_is_used() {
        let mut app = opened(PathViewChoice::Table);
        press(&mut app, KeyCode::Enter);
        assert!(screen(&app).contains("Passaggio"));
    }

    /// Passo `dnd`: la frase e le colonne condivise con la web, nella linea
    /// del tempo e nella tabella, mai l'esito grezzo `Success`.
    #[test]
    fn dnd_step_phrase() {
        let mut app = writer();
        let actions = open(&mut app, "CDR");
        let (purpose, _) = search(&actions);
        let mut call = row("1", "2026-12-10 09:15:02", "100");
        call.steps = vec![
            CdrStepRow {
                outcome: Some("Success".into()),
                ..step(0, "dnd", "101")
            },
            CdrStepRow {
                detail: Some("17 User busy".into()),
                ..step(10, "hangup", "chiamante")
            },
        ];
        app.on_reply(
            purpose,
            Ok(page(vec![call], false, PathViewChoice::Timeline)),
        );
        press(&mut app, KeyCode::Enter);
        let out = screen(&app);
        assert!(
            out.contains("+0s  L'interno 101 era in non disturbare"),
            "{out}"
        );
        assert!(!out.contains("Success"), "{out}");

        // Chiusa la riga, la vista a tabella.
        press(&mut app, KeyCode::Enter);
        let actions = press(&mut app, KeyCode::Char('v'));
        let [Action::Call { purpose, .. }] = actions.as_slice() else {
            panic!("{actions:?}");
        };
        app.on_reply(*purpose, Ok(Value::Null));
        press(&mut app, KeyCode::Enter);
        let out = screen(&app);
        for text in ["Non disturbare", "interno 101"] {
            assert!(out.contains(text), "manca {text}:\n{out}");
        }
        assert!(!out.contains("Success"), "{out}");
    }

    #[test]
    fn cdr_filters_pages_and_reload() {
        let mut app = opened(PathViewChoice::Timeline);
        // `/` apre il riquadro; i tasti vanno ai campi, anche `q`.
        press(&mut app, KeyCode::Char('/'));
        assert!(screen(&app).contains("Numero"), "{}", screen(&app));
        type_text(&mut app, "qx12");
        press(&mut app, KeyCode::Tab);
        type_text(&mut app, "2026-10-01");
        let actions = press(&mut app, KeyCode::Enter);
        let (purpose, query) = search(&actions);
        assert_eq!(query.number, "qx12");
        assert_eq!(query.from, "2026-10-01");
        assert_eq!(query.page, 0);
        // Un errore del server resta accanto al campo, il riquadro resta.
        app.on_reply(
            purpose,
            Err(ClientError::Manage(ManageError {
                field: Some("from".into()),
                message: "Data non valida".into(),
            })),
        );
        assert!(screen(&app).contains("Data non valida"));
        let actions = press(&mut app, KeyCode::Enter);
        let (purpose, _) = search(&actions);
        app.on_reply(purpose, Ok(page(vec![], false, PathViewChoice::Timeline)));
        let out = screen(&app);
        assert!(out.contains("Nessuna chiamata"), "{out}");
        // Pagina successiva solo se ce n'è una; `r` ricarica la stessa.
        assert!(!press(&mut app, KeyCode::PageDown).iter().any(|a| matches!(
            a,
            Action::Call {
                op: Op::CdrSearch { .. },
                ..
            }
        )));
        let actions = press(&mut app, KeyCode::Char('r'));
        let (_, query) = search(&actions);
        assert_eq!(query.number, "qx12");
    }

    #[test]
    fn cdr_next_and_previous_page() {
        let mut app = opened(PathViewChoice::Timeline);
        let actions = press(&mut app, KeyCode::PageDown);
        let (purpose, query) = search(&actions);
        assert_eq!(query.page, 1);
        let next = CdrPage {
            rows: vec![row("3", "2026-10-29 10:00:00", "+39 333 ••• •111")],
            page: 1,
            has_more: false,
            view: PathViewChoice::Timeline,
            numbers_visible: false,
        };
        app.on_reply(purpose, Ok(to_json(&next)));
        assert!(screen(&app).contains("Pagina 2"));
        let actions = press(&mut app, KeyCode::PageUp);
        assert_eq!(search(&actions).1.page, 0);
    }

    #[test]
    fn cdr_failed_reload_keeps_the_summary_and_marks_the_list_stale() {
        let mut app = opened(PathViewChoice::Timeline);
        let actions = press(&mut app, KeyCode::Char('r'));
        let (purpose, _) = search(&actions);
        app.on_reply(
            purpose,
            Err(ClientError::Manage(ManageError::general(
                "Servizio non disponibile",
            ))),
        );
        let out = screen(&app);
        assert!(out.contains("Pagina 1"), "{out}");
        assert!(
            out.contains("Elenco non aggiornato: Servizio non disponibile"),
            "{out}"
        );
        assert!(out.contains("10-30 09:15:02"), "{out}");
    }

    #[test]
    fn cdr_error_is_shown_above_the_list() {
        let mut app = writer();
        let actions = open(&mut app, "CDR");
        let (purpose, _) = search(&actions);
        app.on_reply(
            purpose,
            Err(ClientError::Manage(ManageError::general("Accesso negato"))),
        );
        assert!(screen(&app).contains("Accesso negato"));
    }

    /// Come la web (`tenant_nav`): il registro con `Cdr: Lettura`, le
    /// impostazioni solo con `Cdr: Scrittura` (minor della review finale).
    #[test]
    fn cdr_and_settings_follow_the_cdr_permission() {
        let app = tenant(Permissions {
            cdr: AccessLevel::Lettura,
            ..Permissions::default()
        });
        assert_eq!(
            app.menu_labels(),
            vec!["CDR", "I miei token", "Cambia password"]
        );
        let app = tenant(Permissions {
            cdr: AccessLevel::Scrittura,
            ..Permissions::default()
        });
        assert_eq!(
            app.menu_labels(),
            vec!["CDR", "Impostazioni", "I miei token", "Cambia password"]
        );
        let app = tenant(Permissions {
            cdr: AccessLevel::Elenco,
            ..Permissions::default()
        });
        assert_eq!(app.menu_labels(), vec!["I miei token", "Cambia password"]);
    }

    fn settings(retention: u8, mask: bool) -> Value {
        to_json(&TenantSettingsForm {
            retention_months: retention,
            mask_external_names: mask,
            default_country: "IT".into(),
            countries: vec![
                ("DE".into(), "Germania".into()),
                ("IT".into(), "Italia".into()),
            ],
        })
    }

    fn settings_purpose(actions: &[Action]) -> Purpose {
        actions
            .iter()
            .find_map(|a| match a {
                Action::Call {
                    purpose,
                    op: Op::TenantSettingsGet,
                } => Some(*purpose),
                _ => None,
            })
            .expect("lettura delle impostazioni")
    }

    #[test]
    fn settings_form_saves_with_enter() {
        let mut app = writer();
        let actions = open(&mut app, "Impostazioni");
        app.on_reply(settings_purpose(&actions), Ok(settings(12, false)));
        assert!(screen(&app).contains("12 mesi"));
        press(&mut app, KeyCode::Enter);
        let out = screen(&app);
        assert!(out.contains("Conservazione"), "{out}");
        assert!(out.contains("Paese predefinito"), "{out}");
        // Mesi: 12 → 6.
        press(&mut app, KeyCode::Backspace);
        press(&mut app, KeyCode::Backspace);
        type_text(&mut app, "6");
        press(&mut app, KeyCode::Tab);
        press(&mut app, KeyCode::Char(' '));
        press(&mut app, KeyCode::Tab);
        press(&mut app, KeyCode::Left);
        let actions = press(&mut app, KeyCode::Enter);
        assert_eq!(
            submitted(&actions),
            Op::TenantSettingsUpdate {
                input: TenantSettingsForm {
                    retention_months: 6,
                    mask_external_names: true,
                    default_country: "DE".into(),
                    countries: Vec::new(),
                }
            }
        );
    }

    #[test]
    fn settings_form_rejects_a_month_count_that_is_not_a_number() {
        let mut app = writer();
        let actions = open(&mut app, "Impostazioni");
        app.on_reply(settings_purpose(&actions), Ok(settings(12, false)));
        press(&mut app, KeyCode::Enter);
        press(&mut app, KeyCode::Backspace);
        press(&mut app, KeyCode::Backspace);
        type_text(&mut app, "x");
        let actions = press(&mut app, KeyCode::Enter);
        assert!(actions.is_empty(), "{actions:?}");
        assert!(screen(&app).contains("Conservazione non valida"));
    }
}

// --- Classi di servizio, dispositivi e postazioni (Fase 2) -------------------

mod classes_devices {
    use super::*;
    use yggdrasil_ui::server::{
        ASTERISK_DOWN, ClassDetail, ClassInput, ClassRow, ExtensionChoices, ExtensionDevices,
        ExtensionSettingsInput, LinkableUserView, LinkedUserView, Pin, RouteOption,
    };

    fn class_list() -> Value {
        to_json(&vec![
            ClassRow {
                name: "italia".into(),
                description: Some("Solo chiamate in Italia".into()),
                allowed_routes: vec!["nazionali".into(), "cellulari".into()],
            },
            ClassRow {
                name: "interni".into(),
                description: None,
                allowed_routes: Vec::new(),
            },
        ])
    }

    fn route_options() -> Value {
        to_json(&vec![
            RouteOption {
                name: "cellulari".into(),
                pattern: "_3XXXXXXXX".into(),
            },
            RouteOption {
                name: "nazionali".into(),
                pattern: "_0X.".into(),
            },
        ])
    }

    fn detail(number: &str, devices: ExtensionDevices) -> Value {
        to_json(&Some(ExtensionDetail {
            user: None,
            encryption: "nessuna".into(),
            number: number.into(),
            display_name: format!("Interno {number}"),
            sip_username: format!("acme-{number}"),
            outbound_caller_id: None,
            registration: RegistrationState::Registered,
            active_calls: Some(0),
            calls: CallsAvailability::Known,
            sip_server: None,
            sip_port: 5060,
            devices,
            webrtc: false,
        }))
    }

    fn phone_devices() -> ExtensionDevices {
        ExtensionDevices {
            class_of_service: Some("italia".into()),
            max_devices: 2,
            mobile_number: Some("3331234567".into()),
            mobile_delay: Some(10),
            mobile_unreachable: true,
            has_pin: true,
            located_at: Some("103".into()),
            ..ExtensionDevices::default()
        }
    }

    fn desk_devices(occupant: Option<(&str, &str)>) -> ExtensionDevices {
        ExtensionDevices {
            hot_desk: true,
            occupant: occupant.map(|(number, _)| number.to_string()),
            occupant_name: occupant.map(|(_, name)| name.to_string()),
            ..ExtensionDevices::default()
        }
    }

    fn list_with_desk() -> Value {
        to_json(&ExtensionList {
            rows: vec![
                ext_row("100", "Mario Rossi", RegistrationState::Registered),
                ext_row("101", "Anna Bianchi", RegistrationState::NotRegistered),
                ext_row("103", "Postazione", RegistrationState::Registered),
            ],
            registration_available: true,
            calls: CallsAvailability::Known,
        })
    }

    /// Apre il dettaglio della riga `index` degli interni e gli risponde.
    fn open_detail(app: &mut App, index: usize, value: Value) {
        open(app, "Interni");
        reply(app, Section::Extensions, Fetch::List, list_with_desk());
        for _ in 0..index {
            press(app, KeyCode::Down);
        }
        let (purpose, _) = only_call(&press(app, KeyCode::Enter));
        app.on_reply(purpose, Ok(value));
    }

    /// Scorre il dettaglio finché `text` è a video; lo schermo.
    fn scroll_to(app: &mut App, text: &str) -> String {
        for _ in 0..40 {
            let out = screen(app);
            if out.contains(text) {
                return out;
            }
            press(app, KeyCode::Down);
        }
        panic!("«{text}» mai a video:\n{}", screen(app));
    }

    /// Tutti i tasti della sezione, dall'aiuto (la barra in basso si taglia).
    fn help_keys(app: &mut App) -> String {
        press(app, KeyCode::Char('?'));
        let out = screen(app);
        press(app, KeyCode::Esc);
        out
    }

    fn form_value(app: &App, name: &str) -> String {
        app.overlays
            .iter()
            .find_map(|overlay| match overlay {
                Overlay::Form(form) => Some(form.form.value(name).to_string()),
                _ => None,
            })
            .unwrap_or_else(|| panic!("nessun modulo con {name}"))
    }

    // --- Menu e permessi ---

    #[test]
    fn classes_are_in_the_menu_only_with_routes_permission() {
        let app = tenant(Permissions {
            routes: AccessLevel::Elenco,
            ..Permissions::default()
        });
        assert_eq!(
            app.menu_labels(),
            vec![
                "Rotte uscita",
                "Rotte entrata",
                "Orari",
                "Classi",
                "I miei token",
                "Cambia password"
            ]
        );
        let app = tenant(Permissions {
            extensions: AccessLevel::Scrittura,
            ..Permissions::default()
        });
        assert!(!app.menu_labels().contains(&"Classi"));
    }

    #[test]
    fn list_only_routes_users_open_a_class_but_cannot_change_it() {
        let mut app = tenant(Permissions {
            routes: AccessLevel::Elenco,
            ..Permissions::default()
        });
        open(&mut app, "Classi");
        reply(&mut app, Section::Classes, Fetch::List, class_list());
        let keys = key_bar(&app);
        assert!(keys.contains("Invio apri"), "{keys}");
        for hidden in ["n nuovo", "e modifica", "d elimina"] {
            assert!(!keys.contains(hidden), "{hidden} in {keys}");
        }
        let (purpose, op) = only_call(&press(&mut app, KeyCode::Enter));
        assert_eq!(
            op,
            Op::ClassGet {
                name: "interni".into()
            }
        );
        app.on_reply(
            purpose,
            Ok(to_json(&Some(ClassDetail {
                name: "interni".into(),
                description: None,
                allowed_routes: Vec::new(),
                extensions: Vec::new(),
                hidden_extensions: 2,
            }))),
        );
        let out = screen(&app);
        assert!(out.contains("Classe interni"), "{out}");
        assert!(
            out.contains("Nessuna rotta: solo chiamate interne"),
            "{out}"
        );
        assert!(out.contains("2 interni che non puoi vedere."), "{out}");
        for code in [KeyCode::Char('e'), KeyCode::Char('d'), KeyCode::Char('n')] {
            assert!(press(&mut app, code).is_empty(), "{code:?}");
        }
        assert!(app.overlays.is_empty());
    }

    // --- Classi ---

    #[test]
    fn classes_list_detail_create_edit_and_delete() {
        let mut app = writer();
        let actions = open(&mut app, "Classi");
        assert!(
            actions.contains(&call(Section::Classes, Fetch::List, Op::ClassesList)),
            "{actions:?}"
        );
        reply(&mut app, Section::Classes, Fetch::List, class_list());
        let out = screen(&app);
        assert!(out.contains("Classi di servizio"), "{out}");
        assert!(out.contains("2 classi"), "{out}");
        assert!(out.contains("2 rotte: nazionali, cellulari"), "{out}");
        assert!(out.contains("Solo chiamate in …"), "{out}");
        // In ordine di nome: `interni` prima di `italia`.
        press(&mut app, KeyCode::Down);
        let (purpose, op) = only_call(&press(&mut app, KeyCode::Enter));
        assert_eq!(
            op,
            Op::ClassGet {
                name: "italia".into()
            }
        );
        app.on_reply(
            purpose,
            Ok(to_json(&Some(ClassDetail {
                name: "italia".into(),
                description: Some("Solo chiamate in Italia".into()),
                allowed_routes: vec!["nazionali".into(), "cellulari".into()],
                extensions: vec!["100".into(), "101".into()],
                hidden_extensions: 0,
            }))),
        );
        let out = screen(&app);
        assert!(out.contains("Rotte permesse (2)"), "{out}");
        assert!(out.contains("• nazionali"), "{out}");
        assert!(out.contains("Interni con questa classe (2)"), "{out}");
        assert!(out.contains("• 101"), "{out}");
        press(&mut app, KeyCode::Esc);

        // Nuova classe: le rotte da scegliere vengono dal servizio.
        let actions = press(&mut app, KeyCode::Char('n'));
        assert_eq!(
            actions,
            vec![call(
                Section::Classes,
                Fetch::NewForm,
                Op::ClassRouteOptions
            )]
        );
        reply(&mut app, Section::Classes, Fetch::NewForm, route_options());
        let out = screen(&app);
        assert!(out.contains("Nuova classe"), "{out}");
        assert!(out.contains("cellulari · _3XXXXXXXX"), "{out}");
        type_text(&mut app, "estero");
        press(&mut app, KeyCode::Tab);
        type_text(&mut app, "Tutto");
        press(&mut app, KeyCode::Tab);
        press(&mut app, KeyCode::Right);
        press(&mut app, KeyCode::Char(' '));
        let op = submitted(&press(&mut app, KeyCode::Enter));
        assert_eq!(
            op,
            Op::ClassCreate {
                input: ClassInput {
                    name: "estero".into(),
                    description: "Tutto".into(),
                    allowed_routes: "nazionali".into(),
                }
            }
        );
        app.on_reply(
            Purpose::Submit,
            manage_error("name", "Esiste già una classe con questo nome"),
        );
        let out = screen(&app);
        assert!(
            out.contains("Esiste già una classe con questo nome"),
            "{out}"
        );
        app.on_reply(Purpose::Submit, Ok(Value::Null));
        assert!(screen(&app).contains("✓ Classe estero creata"));

        // Modifica: descrizione e rotte, il nome resta.
        let actions = press(&mut app, KeyCode::Char('e'));
        assert_eq!(
            actions,
            vec![call(
                Section::Classes,
                Fetch::EditForm,
                Op::ClassRouteOptions
            )]
        );
        reply(&mut app, Section::Classes, Fetch::EditForm, route_options());
        let out = screen(&app);
        assert!(out.contains("Modifica classe italia"), "{out}");
        assert!(out.contains("2 scelti"), "{out}");
        let op = submitted(&press(&mut app, KeyCode::Enter));
        assert_eq!(
            op,
            Op::ClassUpdate {
                input: ClassInput {
                    name: "italia".into(),
                    description: "Solo chiamate in Italia".into(),
                    allowed_routes: "nazionali,cellulari".into(),
                }
            }
        );
        app.on_reply(Purpose::Submit, Ok(Value::Null));
        assert!(screen(&app).contains("✓ Classe italia: modifiche salvate"));

        // Eliminazione: conferma, poi il rifiuto del servizio se è usata.
        assert!(press(&mut app, KeyCode::Char('d')).is_empty());
        let out = screen(&app);
        assert!(out.contains("Eliminare la classe italia?"), "{out}");
        assert!(
            out.contains("Una classe assegnata a degli interni"),
            "{out}"
        );
        let (purpose, op) = command(&press(&mut app, KeyCode::Enter));
        assert_eq!(
            op,
            Op::ClassDelete {
                name: "italia".into()
            }
        );
        app.on_reply(
            purpose,
            Err(ClientError::Manage(ManageError::general(
                "La classe è usata dagli interni: 100, 101",
            ))),
        );
        assert!(screen(&app).contains("Errore: La classe è usata dagli interni: 100, 101"));
    }

    #[test]
    fn empty_class_list_explains_what_to_do() {
        let mut app = writer();
        open(&mut app, "Classi");
        reply(
            &mut app,
            Section::Classes,
            Fetch::List,
            to_json(&Vec::<ClassRow>::new()),
        );
        let out = screen(&app);
        assert!(out.contains("Nessuna classe di servizio"), "{out}");
        assert!(out.contains("Crea una classe"), "{out}");
    }

    #[test]
    fn class_row_fits_the_content_width_with_long_texts() {
        let mut app = writer();
        open(&mut app, "Classi");
        reply(
            &mut app,
            Section::Classes,
            Fetch::List,
            to_json(&vec![ClassRow {
                name: "c".repeat(64),
                description: Some("Descrizione lunghissima con accenti àèìòù ".repeat(4)),
                allowed_routes: (0..7)
                    .map(|i| format!("rotta_{i}_{}", "r".repeat(30)))
                    .collect(),
            }]),
        );
        assert_row_on_one_line(&screen(&app), "ccccc", "7 rotte");
    }

    // --- Interno: dispositivi, PIN e postazione ---

    #[test]
    fn extension_detail_shows_devices_warning_and_pin_state() {
        let mut app = writer();
        open_detail(&mut app, 0, detail("100", phone_devices()));
        let out = scroll_to(&mut app, "Telefoni: 2 telefoni");
        assert!(out.contains("Classe di servizio: italia"), "{out}");
        let out = scroll_to(&mut app, "Cellulare: 3331234567 (dopo 10 secondi)");
        assert!(!out.contains("PIN: 1"), "{out}");
        scroll_to(&mut app, "Il cellulare 3331234567 non squilla");
        let out = scroll_to(&mut app, "PIN: impostato");
        assert!(out.contains("Postazione condivisa: no"), "{out}");
        scroll_to(&mut app, "Nella postazione 103");
        let help = help_keys(&mut app);
        assert!(help.contains("cambia PIN"), "{help}");
        assert!(help.contains("togli PIN"), "{help}");
        assert!(!help.contains("fai entrare"), "{help}");
    }

    #[test]
    fn pin_is_set_without_ever_showing_it_and_can_be_cleared() {
        let mut app = writer();
        open_detail(&mut app, 0, detail("100", phone_devices()));
        assert!(press(&mut app, KeyCode::Char('p')).is_empty());
        assert!(screen(&app).contains("PIN dell'interno 100"));
        type_text(&mut app, "8642");
        let out = screen(&app);
        assert!(!out.contains("8642"), "{out}");
        assert!(out.contains("••••"), "{out}");
        let actions = press(&mut app, KeyCode::Enter);
        let op = submitted(&actions);
        assert_eq!(
            op,
            Op::ExtensionSetPin {
                number: "100".into(),
                pin: Pin("8642".into()),
            }
        );
        // Né nel `Debug` delle azioni (il log della TUI) né nei frame.
        let debug = format!("{actions:?} {:?}", app.overlays);
        assert!(!debug.contains("8642"), "{debug}");
        // Errore del servizio: il campo torna vuoto.
        app.on_reply(
            Purpose::Submit,
            manage_error("pin", "Il PIN deve avere da 4 a 8 cifre"),
        );
        let out = screen(&app);
        assert!(out.contains("Il PIN deve avere da 4 a 8 cifre"), "{out}");
        assert_eq!(form_value(&app, "pin"), "");
        type_text(&mut app, "97531");
        submitted(&press(&mut app, KeyCode::Enter));
        app.on_reply(Purpose::Submit, Ok(Value::Null));
        let out = screen(&app);
        assert!(out.contains("✓ PIN impostato"), "{out}");
        assert!(!out.contains("97531"), "{out}");
        assert!(app.overlays.is_empty());

        let (purpose, op) = command(&press(&mut app, KeyCode::Char('x')));
        assert_eq!(
            op,
            Op::ExtensionClearPin {
                number: "100".into()
            }
        );
        app.on_reply(purpose, Ok(Value::Null));
        assert!(screen(&app).contains("✓ PIN tolto"));
    }

    #[test]
    fn without_pin_there_is_nothing_to_clear() {
        let mut app = writer();
        open_detail(&mut app, 0, detail("100", ExtensionDevices::default()));
        let out = scroll_to(&mut app, "PIN: non impostato");
        assert!(!out.contains("non squilla"), "{out}");
        assert!(press(&mut app, KeyCode::Char('x')).is_empty());
        let help = help_keys(&mut app);
        assert!(help.contains("imposta PIN"), "{help}");
        assert!(!help.contains("togli PIN"), "{help}");
    }

    #[test]
    fn desk_shows_the_occupant_lets_someone_in_and_frees_it() {
        let mut app = writer();
        open_detail(
            &mut app,
            2,
            detail("103", desk_devices(Some(("101", "Anna Bianchi")))),
        );
        let out = scroll_to(&mut app, "Occupata da 101 · Anna Bianchi");
        assert!(!out.contains("PIN:"), "{out}");
        let help = help_keys(&mut app);
        assert!(help.contains("fai entrare"), "{help}");
        assert!(help.contains("libera"), "{help}");
        assert!(!help.contains("PIN"), "{help}");
        // Nessun PIN su una postazione.
        assert!(press(&mut app, KeyCode::Char('p')).is_empty());
        assert!(app.overlays.is_empty());

        // Fai entrare: chi può entrare lo dice il servizio, mai la postazione.
        let actions = press(&mut app, KeyCode::Char('a'));
        assert_eq!(
            actions,
            vec![call(
                Section::Extensions,
                Fetch::DetailForm,
                Op::ExtensionFormOptions
            )]
        );
        let choices = ExtensionChoices {
            tls_available: false,
            classes: vec!["italia".into()],
            desk_users: vec![
                MemberOption {
                    number: "100".into(),
                    display_name: "Mario Rossi".into(),
                },
                MemberOption {
                    number: "101".into(),
                    display_name: "Anna Bianchi".into(),
                },
                MemberOption {
                    number: "103".into(),
                    display_name: "Postazione".into(),
                },
            ],
        };
        reply(
            &mut app,
            Section::Extensions,
            Fetch::DetailForm,
            to_json(&choices),
        );
        let out = screen(&app);
        assert!(out.contains("Fai entrare nella postazione 103"), "{out}");
        assert!(out.contains("100 · Mario Rossi"), "{out}");
        for _ in 0..3 {
            press(&mut app, KeyCode::Right);
            assert!(!screen(&app).contains("103 · Postazione"));
        }
        let op = submitted(&press(&mut app, KeyCode::Enter));
        assert_eq!(
            op,
            Op::DeskLogin {
                desk: "103".into(),
                user: "101".into(),
            }
        );
        app.on_reply(
            Purpose::Submit,
            Err(ClientError::Manage(ManageError::general(ASTERISK_DOWN))),
        );
        assert!(screen(&app).contains("Asterisk non raggiungibile"));
        submitted(&press(&mut app, KeyCode::Enter));
        app.on_reply(Purpose::Submit, Ok(Value::Null));
        assert!(screen(&app).contains("✓ Interno 101 entrato nella postazione 103"));

        let (purpose, op) = command(&press(&mut app, KeyCode::Char('l')));
        assert_eq!(op, Op::DeskLogout { desk: "103".into() });
        app.on_reply(purpose, Ok(Value::Null));
        assert!(screen(&app).contains("✓ Postazione 103 liberata"));
    }

    #[test]
    fn free_desk_has_nothing_to_free_and_nobody_may_be_missing() {
        let mut app = writer();
        open_detail(&mut app, 2, detail("103", desk_devices(None)));
        scroll_to(&mut app, "Libera: nessuno è entrato");
        assert!(press(&mut app, KeyCode::Char('l')).is_empty());
        press(&mut app, KeyCode::Char('a'));
        reply(
            &mut app,
            Section::Extensions,
            Fetch::DetailForm,
            to_json(&ExtensionChoices {
                tls_available: false,
                classes: Vec::new(),
                desk_users: vec![MemberOption {
                    number: "103".into(),
                    display_name: "Postazione".into(),
                }],
            }),
        );
        assert!(app.overlays.is_empty());
        assert!(screen(&app).contains("nessun interno può entrare"));
    }

    #[test]
    fn desk_commands_need_write_permission() {
        let mut app = tenant(Permissions::all(AccessLevel::Lettura));
        open_detail(
            &mut app,
            2,
            detail("103", desk_devices(Some(("101", "Anna")))),
        );
        scroll_to(&mut app, "Occupata da 101");
        for code in [KeyCode::Char('a'), KeyCode::Char('l'), KeyCode::Char('p')] {
            assert!(press(&mut app, code).is_empty(), "{code:?}");
        }
        let help = help_keys(&mut app);
        assert!(!help.contains("fai entrare"), "{help}");
    }

    // --- Modulo completo dell'interno ---

    /// `e` sull'interno 100: chiede dettaglio e scelte, poi il modulo.
    fn open_edit(app: &mut App, devices: ExtensionDevices) {
        open(app, "Interni");
        reply(app, Section::Extensions, Fetch::List, list_with_desk());
        let actions = press(app, KeyCode::Char('e'));
        assert_eq!(
            actions,
            vec![
                call(
                    Section::Extensions,
                    Fetch::EditForm,
                    Op::ExtensionGet {
                        number: "100".into()
                    }
                ),
                call(
                    Section::Extensions,
                    Fetch::EditForm,
                    Op::ExtensionFormOptions
                ),
                call(
                    Section::Extensions,
                    Fetch::EditForm,
                    Op::RecordOptionsGet {
                        target: RecordTarget::Extension,
                        key: "100".into()
                    }
                ),
                call(
                    Section::Extensions,
                    Fetch::EditForm,
                    Op::ExtensionLinkableUsers
                ),
            ]
        );
        reply(
            app,
            Section::Extensions,
            Fetch::EditForm,
            detail("100", devices),
        );
        reply(
            app,
            Section::Extensions,
            Fetch::EditForm,
            to_json(&ExtensionChoices {
                tls_available: false,
                classes: vec!["italia".into(), "interni".into()],
                desk_users: Vec::new(),
            }),
        );
        // Opzioni «Registra» non lette: il modulo salva come prima (le
        // opzioni hanno i loro test in `render_recordings.rs`).
        reply(app, Section::Extensions, Fetch::EditForm, Value::Null);
        // Senza l'elenco degli utenti il modulo non ha il campo del legame.
        reply(app, Section::Extensions, Fetch::EditForm, Value::Null);
    }

    fn focus(app: &mut App, label: &str) {
        for _ in 0..12 {
            let out = screen(app);
            if out.lines().any(|line| line.contains(&format!("› {label}"))) {
                return;
            }
            press(app, KeyCode::Tab);
        }
        panic!("campo {label} mai col fuoco:\n{}", screen(app));
    }

    #[test]
    fn extension_form_has_the_devices_and_saves_everything_at_once() {
        let mut app = writer();
        open_edit(&mut app, phone_devices());
        let out = screen(&app);
        assert!(out.contains("Modifica interno 100"), "{out}");
        assert!(out.contains("non squilla"), "{out}");
        assert_eq!(form_value(&app, "class_of_service"), "italia");
        assert_eq!(form_value(&app, "max_devices"), "2");
        assert_eq!(form_value(&app, "mobile_number"), "3331234567");
        // Il cellulare squilla solo insieme ai telefoni, come nella web: il
        // ritardo è un passo del follow-me.
        let out = screen(&app);
        assert!(!out.contains("Quando squilla"), "{out}");
        assert!(!out.contains("Dopo un ritardo"), "{out}");
        assert_eq!(form_value(&app, "hot_desk"), "false");
        let op = submitted(&press(&mut app, KeyCode::Enter));
        assert_eq!(
            op,
            Op::ExtensionSave {
                input: Box::new(ExtensionSettingsInput {
                    encryption: "nessuna".into(),
                    number: "100".into(),
                    display_name: "Interno 100".into(),
                    outbound_caller_id: String::new(),
                    class_of_service: "italia".into(),
                    max_devices: "2".into(),
                    mobile_number: "3331234567".into(),
                    mobile_mode: "together".into(),
                    mobile_delay: String::new(),
                    hot_desk: "false".into(),
                    can_record_sounds: "false".to_string(),
                    allowed_networks: Some(String::new()),
                    webrtc: Some(false),
                })
            }
        );
        // L'errore del servizio accanto al suo campo.
        app.on_reply(
            Purpose::Submit,
            manage_error("mobile_number", "Numero di cellulare non valido"),
        );
        let out = screen(&app);
        assert!(out.contains("Numero di cellulare non valido"), "{out}");
        submitted(&press(&mut app, KeyCode::Enter));
        app.on_reply(Purpose::Submit, Ok(Value::Null));
        assert!(screen(&app).contains("✓ Interno 100: modifiche salvate"));
    }

    #[test]
    fn extension_form_edits_allowed_networks() {
        let mut app = writer();
        let devices = ExtensionDevices {
            allowed_networks: vec!["192.168.1.0/24".into(), "10.0.0.0/8".into()],
            ..phone_devices()
        };
        open_edit(&mut app, devices);
        // Precompilato con le reti separate da virgola.
        assert_eq!(
            form_value(&app, "allowed_networks"),
            "192.168.1.0/24, 10.0.0.0/8"
        );
        // Una rete non valida: errore accanto al campo, nessuna operazione.
        focus(&mut app, "Reti ammesse");
        assert!(screen(&app).contains("Reti ammesse"), "{}", screen(&app));
        type_text(&mut app, ", non-una-rete");
        assert!(press(&mut app, KeyCode::Enter).is_empty());
        let out = screen(&app);
        assert!(out.contains("Rete non valida"), "{out}");
        for _ in 0.."non-una-rete".len() + 2 {
            press(&mut app, KeyCode::Backspace);
        }
        // Una rete in più: il salvataggio porta il testo normalizzato.
        type_text(&mut app, ", 172.16.5.9");
        let op = submitted(&press(&mut app, KeyCode::Enter));
        let Op::ExtensionSave { input } = op else {
            panic!("atteso ExtensionSave");
        };
        assert_eq!(
            input.allowed_networks.as_deref(),
            Some("192.168.1.0/24\n10.0.0.0/8\n172.16.5.9/32")
        );
        // Svuotato: il testo vuoto toglie le reti.
        let mut app = writer();
        open_edit(&mut app, phone_devices());
        let op = submitted(&press(&mut app, KeyCode::Enter));
        let Op::ExtensionSave { input } = op else {
            panic!("atteso ExtensionSave");
        };
        assert_eq!(input.allowed_networks.as_deref(), Some(""));
    }

    /// Dopo un errore della prima risposta, la seconda (in ritardo) si
    /// scarta: un nuovo `e` aspetta che arrivi e poi riparte da capo.
    #[test]
    fn late_reply_after_a_failed_edit_fetch_is_discarded() {
        let mut app = writer();
        open(&mut app, "Interni");
        reply(&mut app, Section::Extensions, Fetch::List, list_with_desk());
        assert_eq!(press(&mut app, KeyCode::Char('e')).len(), 4);
        app.on_reply(
            Purpose::Manage(Section::Extensions, Fetch::EditForm),
            Err(ClientError::Manage(ManageError::general(
                "Database non raggiungibile",
            ))),
        );
        assert!(screen(&app).contains("Errore: Database non raggiungibile"));
        // Ancora in attesa della seconda risposta: niente nuove richieste.
        assert!(press(&mut app, KeyCode::Char('e')).is_empty());
        reply(
            &mut app,
            Section::Extensions,
            Fetch::EditForm,
            to_json(&ExtensionChoices::default()),
        );
        reply(&mut app, Section::Extensions, Fetch::EditForm, Value::Null);
        reply(&mut app, Section::Extensions, Fetch::EditForm, Value::Null);
        assert!(app.overlays.is_empty());
        // Ora un nuovo `e` riparte e le sue risposte valgono.
        open_edit_again(&mut app);
        assert!(screen(&app).contains("Modifica interno 100"));
    }

    fn open_edit_again(app: &mut App) {
        assert_eq!(press(app, KeyCode::Char('e')).len(), 4);
        reply(
            app,
            Section::Extensions,
            Fetch::EditForm,
            detail("100", ExtensionDevices::default()),
        );
        reply(
            app,
            Section::Extensions,
            Fetch::EditForm,
            to_json(&ExtensionChoices::default()),
        );
        reply(app, Section::Extensions, Fetch::EditForm, Value::Null);
        reply(app, Section::Extensions, Fetch::EditForm, Value::Null);
    }

    #[test]
    fn detail_scroll_stops_at_the_last_line() {
        let mut app = writer();
        open_detail(&mut app, 0, detail("100", phone_devices()));
        for _ in 0..60 {
            press(&mut app, KeyCode::Down);
        }
        let out = screen(&app);
        assert!(out.contains("rigenerala."), "{out}");
        // Risalire parte subito (lo scorrimento non è andato oltre).
        press(&mut app, KeyCode::Up);
        assert!(screen(&app).contains("rigenerala."));
    }

    #[test]
    fn devices_come_before_the_sip_credentials_and_a_desk_says_so_once() {
        let mut app = writer();
        open_detail(&mut app, 0, detail("100", phone_devices()));
        let out = screen(&app);
        assert!(out.contains("Dispositivi e reperibilità"), "{out}");
        assert!(out.contains("Classe di servizio: italia"), "{out}");
        assert!(!out.contains("Credenziali SIP"), "{out}");
        let mut app = writer();
        open_detail(&mut app, 2, detail("103", desk_devices(None)));
        let out = scroll_to(&mut app, "Libera: nessuno è entrato");
        assert!(!out.contains("Postazione condivisa: sì"), "{out}");
    }

    #[test]
    fn a_desk_sends_only_one_phone_and_no_mobile() {
        let mut app = writer();
        open_edit(&mut app, phone_devices());
        focus(&mut app, "Postazione condivisa");
        press(&mut app, KeyCode::Right);
        let out = screen(&app);
        assert!(
            out.contains("Telefoni e cellulare non si salvano."),
            "{out}"
        );
        let op = submitted(&press(&mut app, KeyCode::Enter));
        let Op::ExtensionSave { input } = op else {
            panic!("atteso extension_save: {op:?}");
        };
        assert_eq!(input.hot_desk, "true");
        assert_eq!(input.max_devices, "1");
        assert_eq!(input.mobile_number, "");
        assert_eq!(input.mobile_mode, "together");
        assert_eq!(input.mobile_delay, "");
        assert_eq!(input.class_of_service, "italia");
    }

    #[test]
    fn the_recording_permission_is_in_the_extension_form() {
        let mut app = writer();
        open_edit(&mut app, ExtensionDevices::default());
        focus(&mut app, "Può registrare audio");
        press(&mut app, KeyCode::Right);
        let op = submitted(&press(&mut app, KeyCode::Enter));
        let Op::ExtensionSave { input } = op else {
            panic!("atteso extension_save: {op:?}");
        };
        assert_eq!(input.can_record_sounds, "true");
    }

    #[test]
    fn class_choices_have_none_and_keep_a_missing_class() {
        let mut app = writer();
        open_edit(
            &mut app,
            ExtensionDevices {
                class_of_service: Some("vecchia".into()),
                ..ExtensionDevices::default()
            },
        );
        focus(&mut app, "Classe di servizio");
        assert!(screen(&app).contains("‹ vecchia ›"));
        press(&mut app, KeyCode::Right);
        assert!(screen(&app).contains("‹ Nessuna: tutte le rotte ›"));
        let op = submitted(&press(&mut app, KeyCode::Enter));
        let Op::ExtensionSave { input } = op else {
            panic!("atteso extension_save: {op:?}");
        };
        assert_eq!(input.class_of_service, "");
    }

    fn linked(id: &str, username: &str, display_name: &str) -> LinkedUserView {
        LinkedUserView {
            id: id.into(),
            username: username.into(),
            display_name: display_name.into(),
        }
    }

    fn linkable(
        id: &str,
        username: &str,
        display_name: &str,
        extension: Option<&str>,
    ) -> LinkableUserView {
        LinkableUserView {
            id: id.into(),
            username: username.into(),
            display_name: display_name.into(),
            extension: extension.map(str::to_string),
        }
    }

    fn detail_with_user(user: Option<LinkedUserView>) -> Value {
        let mut value = detail("100", ExtensionDevices::default());
        value["user"] = to_json(&user);
        value
    }

    /// Apre il modulo dell'interno 100 con l'utente legato `user` e gli
    /// utenti proposti dal server.
    fn open_edit_linked(app: &mut App, user: Option<LinkedUserView>, users: &[LinkableUserView]) {
        open(app, "Interni");
        reply(app, Section::Extensions, Fetch::List, list_with_desk());
        assert_eq!(press(app, KeyCode::Char('e')).len(), 4);
        reply(
            app,
            Section::Extensions,
            Fetch::EditForm,
            detail_with_user(user),
        );
        reply(
            app,
            Section::Extensions,
            Fetch::EditForm,
            to_json(&ExtensionChoices::default()),
        );
        reply(app, Section::Extensions, Fetch::EditForm, Value::Null);
        reply(
            app,
            Section::Extensions,
            Fetch::EditForm,
            to_json(&users.to_vec()),
        );
    }

    #[test]
    fn extension_detail_shows_the_linked_user_or_none() {
        let mut app = writer();
        open_detail(
            &mut app,
            0,
            detail_with_user(Some(linked("u1", "mrossi", "Mario Rossi"))),
        );
        let out = scroll_to(&mut app, "Utente collegato: Mario Rossi (mrossi)");
        assert!(out.contains("Utente collegato"), "{out}");
        let mut app = writer();
        open_detail(&mut app, 0, detail_with_user(None));
        scroll_to(&mut app, "Utente collegato: Nessuno");
    }

    #[test]
    fn extension_form_has_the_linked_user_field_and_saves_the_link() {
        let users = [
            linkable("u1", "mrossi", "Mario Rossi", Some("100")),
            linkable("u2", "abianchi", "Anna Bianchi", None),
            linkable("u3", "gverdi", "Giulia Verdi", Some("101")),
        ];
        let mut app = writer();
        open_edit_linked(
            &mut app,
            Some(linked("u1", "mrossi", "Mario Rossi")),
            &users,
        );
        focus(&mut app, "Utente collegato");
        let out = screen(&app);
        assert!(out.contains("‹ Mario Rossi (mrossi) ›"), "{out}");
        assert!(out.contains("Un utente ha un solo"), "{out}");
        assert_eq!(form_value(&app, "user_id"), "u1");
        // Solo Nessuno, l'utente di questo interno e i liberi: chi è
        // all'interno 101 non si propone.
        press(&mut app, KeyCode::Right);
        assert!(screen(&app).contains("‹ Anna Bianchi (abianchi) ›"));
        press(&mut app, KeyCode::Right);
        assert!(screen(&app).contains("‹ Nessuno ›"), "{}", screen(&app));
        let op = submitted(&press(&mut app, KeyCode::Enter));
        let Op::ExtensionSaveLinked {
            save,
            number,
            user_id,
        } = op
        else {
            panic!("atteso extension_save_linked: {op:?}");
        };
        assert!(matches!(*save, Op::ExtensionSave { .. }));
        assert_eq!((number.as_str(), user_id), ("100", None));
        // Il 409 del server compare accanto al campo.
        app.on_reply(
            Purpose::Submit,
            manage_error("user_id", "Utente già legato all'interno 101"),
        );
        let out = screen(&app);
        assert!(out.contains("Utente già legato all'interno 101"), "{out}");
    }

    #[test]
    fn extension_form_without_a_linked_user_starts_on_none() {
        let users = [linkable("u2", "abianchi", "Anna Bianchi", None)];
        let mut app = writer();
        open_edit_linked(&mut app, None, &users);
        focus(&mut app, "Utente collegato");
        assert!(screen(&app).contains("‹ Nessuno ›"), "{}", screen(&app));
        press(&mut app, KeyCode::Right);
        let op = submitted(&press(&mut app, KeyCode::Enter));
        let Op::ExtensionSaveLinked { user_id, .. } = op else {
            panic!("atteso extension_save_linked: {op:?}");
        };
        assert_eq!(user_id.as_deref(), Some("u2"));
    }
}

// --- Orari, regole delle rotte, listini e fuso orario (Fase 2, pezzo 2) ----

mod routing {
    use super::*;
    use yggdrasil_ui::pages::schedules::DELETE_DESCRIPTION;
    use yggdrasil_ui::routing::{
        INVALID_AMOUNT, INVALID_PREFIXES, INVALID_TARIFF_PREFIX, INVALID_TIMES, group_error,
        inbound_rule_sentence, outbound_rule_sentence, schedule_rule_sentence,
    };
    use yggdrasil_ui::server::{
        Day, HOLIDAYS_NAME, INVALID_MAX_CHANNELS, INVALID_TIMEZONE, InboundRule, InboundRulesView,
        LIST_CHANGED, OutboundConditions, OutboundRouteDetail, OutboundRule, OutboundRulesView,
        PreviewDay, RuleDestination, ScheduleDetail, ScheduleInput, ScheduleRow, ScheduleRule,
        TariffLine, TenantSettingsForm, TimeRange, TrunkGroup, TrunkPricingView, TrunkStrategy,
        WeekdaySpec,
    };

    fn shift(app: &mut App, code: KeyCode) -> Vec<Action> {
        app.handle_key(KeyEvent::new(code, KeyModifiers::SHIFT))
    }

    /// Tutti i tasti della sezione, dall'aiuto (la barra in basso si taglia).
    fn help_keys(app: &mut App) -> String {
        press(app, KeyCode::Char('?'));
        let out = screen(app);
        press(app, KeyCode::Esc);
        out
    }

    fn form_value(app: &App, name: &str) -> String {
        app.overlays
            .iter()
            .find_map(|overlay| match overlay {
                Overlay::Form(form) => Some(form.form.value(name).to_string()),
                _ => None,
            })
            .unwrap_or_else(|| panic!("nessun modulo con {name}"))
    }

    /// Porta il fuoco del modulo sul campo `name`.
    fn focus(app: &mut App, name: &str) {
        if let Some(Overlay::Form(overlay)) = app.overlays.last_mut() {
            overlay.form.focus(name);
        }
    }

    /// Svuota il campo con il fuoco e ci scrive `text`.
    fn retype(app: &mut App, name: &str, text: &str) {
        focus(app, name);
        for _ in 0..form_value(app, name).chars().count() {
            press(app, KeyCode::Backspace);
        }
        type_text(app, text);
    }

    fn field_error(app: &App, name: &str) -> Option<String> {
        app.overlays.iter().find_map(|overlay| match overlay {
            Overlay::Form(form) => form.form.field(name).and_then(|f| f.error.clone()),
            _ => None,
        })
    }

    /// Le chiamate dell'apertura di un dettaglio: dettaglio e dati in più,
    /// con le risposte.
    fn answer_detail(app: &mut App, actions: Vec<Action>, detail: Value, extra: Value) -> Vec<Op> {
        let mut ops = Vec::new();
        for action in actions {
            let Action::Call { purpose, op } = action else {
                panic!("attesa una chiamata, ottenuto {action:?}");
            };
            ops.push(op);
            match purpose {
                Purpose::Manage(_, Fetch::Detail(_)) => app.on_reply(purpose, Ok(detail.clone())),
                Purpose::Manage(_, Fetch::Extra(_)) => app.on_reply(purpose, Ok(extra.clone())),
                // Le uscite rifiutate di una rotta: nessuna.
                Purpose::Manage(_, Fetch::More(..)) => app.on_reply(purpose, Ok(json!([]))),
                other => panic!("risposta inattesa: {other:?}"),
            };
        }
        ops
    }

    /// Risponde alle chiamate (dati di un modulo) nell'ordine.
    fn answer(app: &mut App, actions: Vec<Action>, values: Vec<Value>) -> Vec<Op> {
        assert_eq!(actions.len(), values.len(), "{actions:?}");
        let mut ops = Vec::new();
        for (action, value) in actions.into_iter().zip(values) {
            let Action::Call { purpose, op } = action else {
                panic!("attesa una chiamata, ottenuto {action:?}");
            };
            ops.push(op);
            app.on_reply(purpose, Ok(value));
        }
        ops
    }

    // --- Dati ---

    fn office() -> ScheduleRule {
        ScheduleRule {
            times: vec![TimeRange {
                start: "09:00".into(),
                end: "18:00".into(),
            }],
            weekdays: [Day::Mon, Day::Tue, Day::Wed, Day::Thu, Day::Fri]
                .into_iter()
                .map(|day| WeekdaySpec { ordinal: None, day })
                .collect(),
            ..ScheduleRule::default()
        }
    }

    fn schedule_rows() -> Vec<ScheduleRow> {
        vec![
            ScheduleRow {
                name: "festivita".into(),
                description: Some("Festività nazionali".into()),
                rules: Vec::new(),
            },
            ScheduleRow {
                name: "ufficio".into(),
                description: Some("Lun–ven 9–18".into()),
                rules: vec![office()],
            },
        ]
    }

    fn schedule_detail(used_by: &[&str]) -> Value {
        to_json(&Some(ScheduleDetail {
            name: "ufficio".into(),
            description: Some("Lun–ven 9–18".into()),
            rules: vec![office()],
            used_by: used_by.iter().map(|name| name.to_string()).collect(),
        }))
    }

    /// Due settimane da lunedì 16/11/2026: dalle 9 alle 18 nei giorni
    /// feriali.
    fn preview() -> Value {
        let days = [
            Day::Mon,
            Day::Tue,
            Day::Wed,
            Day::Thu,
            Day::Fri,
            Day::Sat,
            Day::Sun,
        ];
        to_json(
            &(0..14)
                .map(|offset| {
                    let weekday = days[offset % 7];
                    let ranges = if offset % 7 < 5 {
                        vec![TimeRange {
                            start: "09:00".into(),
                            end: "18:00".into(),
                        }]
                    } else {
                        Vec::new()
                    };
                    PreviewDay {
                        date: format!("2026-11-{}", 16 + offset),
                        weekday,
                        ranges,
                    }
                })
                .collect::<Vec<_>>(),
        )
    }

    fn open_schedule(app: &mut App, used_by: &[&str]) -> Vec<Op> {
        open(app, "Orari");
        reply(
            app,
            Section::Schedules,
            Fetch::List,
            to_json(&schedule_rows()),
        );
        press(app, KeyCode::Down);
        let actions = press(app, KeyCode::Enter);
        answer_detail(app, actions, schedule_detail(used_by), preview())
    }

    fn inbound_rule(schedule: &str, kind: DestinationType, number: &str) -> InboundRule {
        InboundRule {
            schedule: schedule.into(),
            destination: RuleDestination::new(kind, number),
        }
    }

    fn inbound_rules() -> Vec<InboundRule> {
        vec![
            inbound_rule("ufficio", DestinationType::Queue, "600"),
            inbound_rule("vecchio", DestinationType::Extension, "101"),
        ]
    }

    fn inbound_view() -> Value {
        to_json(&Some(InboundRulesView {
            rules: inbound_rules(),
            fallback: RuleDestination::new(DestinationType::Extension, "100"),
            missing_schedules: vec!["vecchio".into()],
        }))
    }

    fn inbound_detail() -> Value {
        to_json(&Some(InboundRouteRow {
            destination_priority: None,
            external_class: None,
            name: "principale".into(),
            trunk: "sede".into(),
            did: "any".into(),
            destination_type: DestinationType::Extension,
            destination_number: "100".into(),
            trunk_state: Some(RouteTrunkState::Active),
        }))
    }

    fn open_inbound(app: &mut App) -> Vec<Op> {
        open(app, "Rotte entrata");
        reply(app, Section::InboundRoutes, Fetch::List, inbound_list());
        let actions = press(app, KeyCode::Enter);
        answer_detail(app, actions, inbound_detail(), inbound_view())
    }

    fn outbound_rules() -> Vec<OutboundRule> {
        let group = |trunks: &[&str], strategy| TrunkGroup {
            trunks: trunks.iter().map(|t| t.to_string()).collect(),
            strategy,
        };
        vec![
            OutboundRule {
                conditions: OutboundConditions {
                    prefixes: vec!["3".into()],
                    ..OutboundConditions::default()
                },
                group: group(&["sede", "backup"], TrunkStrategy::Cost),
            },
            OutboundRule {
                conditions: OutboundConditions {
                    schedule: Some("ufficio".into()),
                    ..OutboundConditions::default()
                },
                group: group(&["sede"], TrunkStrategy::Ordered),
            },
        ]
    }

    fn outbound_view() -> Value {
        to_json(&Some(OutboundRulesView {
            rules: outbound_rules(),
            fallback: TrunkGroup {
                trunks: vec!["sede".into()],
                strategy: TrunkStrategy::Ordered,
            },
            missing_schedules: Vec::new(),
            missing_trunks: vec!["backup".into()],
        }))
    }

    fn open_outbound(app: &mut App) -> Vec<Op> {
        open(app, "Rotte uscita");
        let row = outbound_row("r1", 10, RouteTrunkState::Active);
        reply(
            app,
            Section::OutboundRoutes,
            Fetch::List,
            outbound_list(vec![row.clone()]),
        );
        let actions = press(app, KeyCode::Enter);
        let detail = to_json(&Some(OutboundRouteDetail {
            route: row,
            position: 1,
            total: 1,
        }));
        answer_detail(app, actions, detail, outbound_view())
    }

    fn pricing() -> TrunkPricingView {
        TrunkPricingView {
            tariff: vec![
                TariffLine {
                    prefix: "39".into(),
                    per_minute: 150,
                    setup: 0,
                },
                TariffLine {
                    prefix: "393".into(),
                    per_minute: 1000,
                    setup: 500,
                },
            ],
            max_channels: Some(4),
        }
    }

    fn open_trunk(app: &mut App) -> Vec<Op> {
        open(app, "Trunk");
        reply(app, Section::Trunks, Fetch::List, trunk_list());
        // In ordine di nome: ipt, provider, rifiutato.
        press(app, KeyCode::Down);
        let actions = press(app, KeyCode::Enter);
        let detail = to_json(&Some(TrunkDetail {
            transport: "udp".into(),
            encryption: "nessuna".into(),
            accepts_foreign_cli: false,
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
        }));
        answer_detail(app, actions, detail, to_json(&Some(pricing())))
    }

    // --- Menu ---

    #[test]
    fn schedules_are_in_the_menu_only_with_routes_permission() {
        let app = tenant(Permissions {
            routes: AccessLevel::Elenco,
            ..Permissions::default()
        });
        assert_eq!(
            app.menu_labels(),
            vec![
                "Rotte uscita",
                "Rotte entrata",
                "Orari",
                "Classi",
                "I miei token",
                "Cambia password"
            ]
        );
        let app = tenant(Permissions {
            trunks: AccessLevel::Scrittura,
            cdr: AccessLevel::Scrittura,
            ..Permissions::default()
        });
        assert!(!app.menu_labels().contains(&"Orari"));
    }

    // --- Orari ---

    #[test]
    fn schedule_list_and_detail_with_preview_and_rules() {
        let mut app = writer();
        let actions = open(&mut app, "Orari");
        assert!(actions.contains(&call(Section::Schedules, Fetch::List, Op::SchedulesList)));
        reply(
            &mut app,
            Section::Schedules,
            Fetch::List,
            to_json(&schedule_rows()),
        );
        let out = screen(&app);
        assert!(out.contains("2 orari"), "{out}");
        assert!(out.contains("Nessuna regola: non vale mai"), "{out}");
        assert!(out.contains("Lun–ven 9–18"), "{out}");
        assert!(help_keys(&mut app).contains("festività italiane"));

        let ops = open_schedule(&mut writer(), &["centralino"]);
        assert_eq!(
            ops,
            vec![
                Op::ScheduleGet {
                    name: "ufficio".into()
                },
                Op::SchedulePreview {
                    name: "ufficio".into()
                }
            ]
        );
        let mut app = writer();
        open_schedule(&mut app, &["centralino"]);
        let out = screen(&app);
        // La regola scelta è l'ultima: il dettaglio scorre fino in fondo.
        assert!(
            out.contains(&format!("› 1. {}", schedule_rule_sentence(&office()))),
            "{out}"
        );
        assert!(out.contains("Regole (1)"), "{out}");
        assert!(out.contains("sab 21/11  —"), "{out}");
        assert!(out.contains("ven 27/11  09:00–18:00"), "{out}");
        let keys = help_keys(&mut app);
        for hint in ["n nuova regola", "m modifica regola", "x togli regola"] {
            assert!(keys.contains(hint), "{hint}: {keys}");
        }
        // ↑ sulla prima regola scorre fino all'inizio del dettaglio, ↓
        // torna alla regola.
        for _ in 0..30 {
            press(&mut app, KeyCode::Up);
        }
        let out = screen(&app);
        assert!(out.contains("Orario ufficio"), "{out}");
        assert!(out.contains("Usato da (1)"), "{out}");
        assert!(!out.contains("› 1."), "{out}");
        for _ in 0..30 {
            press(&mut app, KeyCode::Down);
        }
        let out = screen(&app);
        assert!(out.contains("› 1."), "{out}");
    }

    #[test]
    fn a_schedule_rule_is_checked_like_the_web_and_saves_the_whole_schedule() {
        let mut app = writer();
        open_schedule(&mut app, &[]);
        let (purpose, op) = only_call(&press(&mut app, KeyCode::Char('n')));
        assert_eq!(
            purpose,
            Purpose::Manage(Section::Schedules, Fetch::DetailForm)
        );
        assert_eq!(op, Op::SchedulesList);
        app.on_reply(purpose, Ok(to_json(&schedule_rows())));
        let out = screen(&app);
        assert!(out.contains("Nuova regola dell'orario ufficio"), "{out}");

        retype(&mut app, "times", "9-13");
        assert!(screen(&app).contains("Correggi i campi segnati"));
        assert!(press(&mut app, KeyCode::Enter).is_empty());
        assert_eq!(field_error(&app, "times").as_deref(), Some(INVALID_TIMES));

        retype(&mut app, "times", "09:00-13:00");
        retype(&mut app, "weekdays", "sab");
        let new_rule = ScheduleRule {
            times: vec![TimeRange {
                start: "09:00".into(),
                end: "13:00".into(),
            }],
            weekdays: vec![WeekdaySpec {
                ordinal: None,
                day: Day::Sat,
            }],
            ..ScheduleRule::default()
        };
        let out = screen(&app);
        assert!(
            out.contains(&format!("Si legge: {}", schedule_rule_sentence(&new_rule))),
            "{out}"
        );
        let expected = Op::ScheduleUpdate {
            input: ScheduleInput {
                name: "ufficio".into(),
                description: "Lun–ven 9–18".into(),
                rules: serde_json::to_string(&vec![office(), new_rule]).unwrap(),
            },
        };
        let actions = press(&mut app, KeyCode::Enter);
        assert_eq!(submitted(&actions), expected);
        app.on_reply(Purpose::Submit, Ok(Value::Null));
        assert!(screen(&app).contains("✓ Regola aggiunta all'orario ufficio"));
    }

    #[test]
    fn removing_a_schedule_rule_asks_and_keeps_the_others() {
        let mut app = writer();
        open_schedule(&mut app, &[]);
        assert!(press(&mut app, KeyCode::Char('x')).is_empty());
        let out = screen(&app);
        assert!(
            out.contains("Togliere la regola 1 dall'orario ufficio?"),
            "{out}"
        );
        let (_, op) = command(&press(&mut app, KeyCode::Char('s')));
        assert_eq!(
            op,
            Op::ScheduleUpdate {
                input: ScheduleInput {
                    name: "ufficio".into(),
                    description: "Lun–ven 9–18".into(),
                    rules: "[]".into(),
                }
            }
        );
    }

    #[test]
    fn italian_holidays_from_the_empty_list() {
        let mut app = writer();
        open(&mut app, "Orari");
        reply(&mut app, Section::Schedules, Fetch::List, json!([]));
        let out = screen(&app);
        assert!(out.contains("Nessun orario"), "{out}");
        assert!(out.contains("festività italiane (tasto f)"), "{out}");
        assert!(press(&mut app, KeyCode::Char('f')).is_empty());
        assert_eq!(form_value(&app, "name"), HOLIDAYS_NAME);
        assert!(screen(&app).contains("Crea festività italiane"));
        assert_eq!(
            submitted(&press(&mut app, KeyCode::Enter)),
            Op::ScheduleCreateHolidays {
                name: HOLIDAYS_NAME.into()
            }
        );
    }

    #[test]
    fn a_used_schedule_is_not_deleted() {
        let mut app = writer();
        open(&mut app, "Orari");
        reply(
            &mut app,
            Section::Schedules,
            Fetch::List,
            to_json(&schedule_rows()),
        );
        press(&mut app, KeyCode::Down);
        let (purpose, op) = only_call(&press(&mut app, KeyCode::Char('d')));
        assert_eq!(
            purpose,
            Purpose::Manage(Section::Schedules, Fetch::Blockers)
        );
        assert_eq!(
            op,
            Op::ScheduleGet {
                name: "ufficio".into()
            }
        );
        app.on_reply(purpose, Ok(schedule_detail(&["centralino"])));
        let out = screen(&app);
        assert!(out.contains("Eliminare l'orario ufficio?"), "{out}");
        assert!(out.contains("• centralino"), "{out}");
        assert!(out.contains(&DELETE_DESCRIPTION[..40]), "{out}");
        // Solo "Chiudi": nessuna eliminazione.
        assert!(press(&mut app, KeyCode::Char('s')).is_empty());
        assert!(press(&mut app, KeyCode::Enter).is_empty());
    }

    #[test]
    fn schedule_edit_and_delete_read_the_schedule_first() {
        let mut app = writer();
        open(&mut app, "Orari");
        reply(
            &mut app,
            Section::Schedules,
            Fetch::List,
            to_json(&schedule_rows()),
        );
        press(&mut app, KeyCode::Down);
        // La descrizione si salva con le regole lette ora, non con quelle
        // dell'elenco.
        let (purpose, op) = only_call(&press(&mut app, KeyCode::Char('e')));
        assert_eq!(
            purpose,
            Purpose::Manage(Section::Schedules, Fetch::EditForm)
        );
        assert_eq!(
            op,
            Op::ScheduleGet {
                name: "ufficio".into()
            }
        );
        let mut newer = office();
        newer.exclude = true;
        app.on_reply(
            purpose,
            Ok(to_json(&Some(ScheduleDetail {
                name: "ufficio".into(),
                description: Some("Lun–ven 9–18".into()),
                rules: vec![newer.clone()],
                used_by: Vec::new(),
            }))),
        );
        assert_eq!(
            submitted(&press(&mut app, KeyCode::Enter)),
            Op::ScheduleUpdate {
                input: ScheduleInput {
                    name: "ufficio".into(),
                    description: "Lun–ven 9–18".into(),
                    rules: serde_json::to_string(&vec![newer]).unwrap(),
                }
            }
        );
        app.on_reply(Purpose::Submit, Ok(Value::Null));
        // Chi usa l'orario non si legge: nessuna conferma che dica «nulla
        // blocca».
        let (purpose, _) = only_call(&press(&mut app, KeyCode::Char('d')));
        app.on_reply(
            purpose,
            Err(ClientError::Manage(ManageError::general(
                "Servizio non disponibile",
            ))),
        );
        let out = screen(&app);
        assert!(out.contains("Non è stato possibile leggere"), "{out}");
        assert!(press(&mut app, KeyCode::Char('s')).is_empty());
    }

    #[test]
    fn list_only_users_see_schedules_but_cannot_change_them() {
        let mut app = tenant(Permissions {
            routes: AccessLevel::Elenco,
            ..Permissions::default()
        });
        open_schedule(&mut app, &[]);
        let out = screen(&app);
        assert!(out.contains("Orario ufficio"), "{out}");
        assert!(!out.contains("› 1."), "{out}");
        for code in [KeyCode::Char('n'), KeyCode::Char('m'), KeyCode::Char('x')] {
            assert!(press(&mut app, code).is_empty(), "{code:?}");
            assert!(app.overlays.is_empty(), "{code:?}");
        }
        let keys = key_bar(&app);
        assert!(keys.contains("↑↓ scorri"), "{keys}");
        assert!(!keys.contains("nuova regola"), "{keys}");
        press(&mut app, KeyCode::Esc);
        assert!(press(&mut app, KeyCode::Char('f')).is_empty());
    }

    // --- Rotte in entrata ---

    #[test]
    fn inbound_detail_shows_the_rules_and_the_missing_schedules() {
        let mut app = writer();
        let ops = open_inbound(&mut app);
        assert_eq!(
            ops,
            vec![
                Op::InboundRouteGet {
                    name: "principale".into()
                },
                Op::InboundRouteRules {
                    name: "principale".into()
                },
                Op::InboundRouteRefused {
                    name: "principale".into(),
                },
            ]
        );
        let out = screen(&app);
        assert!(out.contains("Regole orarie (2)"), "{out}");
        assert!(
            out.contains("Questo orario non esiste più: vecchio"),
            "{out}"
        );
        assert!(
            out.contains(&format!(
                "› 1. {}",
                inbound_rule_sentence(&inbound_rules()[0])
            )),
            "{out}"
        );
        assert!(out.contains("riferimento inesistente"), "{out}");
        assert!(out.contains("Altrimenti → Interno 100"), "{out}");
        let keys = help_keys(&mut app);
        assert!(keys.contains("Maiusc+↑↓ sposta"), "{keys}");
    }

    #[test]
    fn shift_arrows_reorder_inbound_rules_with_the_whole_permutation() {
        let mut app = writer();
        open_inbound(&mut app);
        // La prima non sale.
        assert!(shift(&mut app, KeyCode::Up).is_empty());
        let (purpose, op) = only_call(&shift(&mut app, KeyCode::Down));
        assert!(
            matches!(
                purpose,
                Purpose::Manage(Section::InboundRoutes, Fetch::DetailSave(_))
            ),
            "{purpose:?}"
        );
        let mut swapped = inbound_rules();
        swapped.swap(0, 1);
        assert_eq!(
            op,
            Op::InboundRulesReorder {
                name: "principale".into(),
                rules: serde_json::to_string(&swapped).unwrap(),
            }
        );
        // Un riordino alla volta: il secondo aspetta la risposta.
        assert!(shift(&mut app, KeyCode::Up).is_empty());
        app.on_reply(purpose, Ok(Value::Null));
        assert!(screen(&app).contains("✓ Ordine delle regole salvato"));
        // Dettaglio e regole si rileggono; la regola spostata resta scelta.
        let now = app.now;
        let actions = app.on_tick(now);
        let refreshed = answer_detail(
            &mut app,
            actions
                .into_iter()
                .filter(|action| {
                    matches!(
                        action,
                        Action::Call {
                            purpose: Purpose::Manage(_, Fetch::Detail(_) | Fetch::Extra(_)),
                            ..
                        }
                    )
                })
                .collect(),
            inbound_detail(),
            to_json(&Some(InboundRulesView {
                rules: swapped.clone(),
                fallback: RuleDestination::new(DestinationType::Extension, "100"),
                missing_schedules: Vec::new(),
            })),
        );
        assert!(refreshed.contains(&Op::InboundRouteRules {
            name: "principale".into()
        }));
        let (purpose, op) = only_call(&shift(&mut app, KeyCode::Up));
        assert_eq!(
            op,
            Op::InboundRulesReorder {
                name: "principale".into(),
                rules: serde_json::to_string(&inbound_rules()).unwrap(),
            }
        );
        // Elenco cambiato nel frattempo: l'errore e una nuova lettura.
        app.on_reply(
            purpose,
            Err(ClientError::Manage(ManageError::general(LIST_CHANGED))),
        );
        assert!(screen(&app).contains("Errore: L'elenco è cambiato"));
        let now = app.now;
        assert!(app.on_tick(now).iter().any(|action| matches!(
            action,
            Action::Call {
                op: Op::InboundRouteRules { .. },
                ..
            }
        )));
    }

    /// Dopo un riordino le regole a video sono quelle di prima: nessun
    /// tasto che scrive finché non si rileggono (scriverebbe l'ordine
    /// vecchio, disfacendo il riordino).
    #[test]
    fn rule_writes_wait_for_the_reorder_and_the_re_read() {
        let mut app = writer();
        open_inbound(&mut app);
        let (purpose, _) = only_call(&shift(&mut app, KeyCode::Down));
        for code in [KeyCode::Char('x'), KeyCode::Char('n'), KeyCode::Char('m')] {
            assert!(press(&mut app, code).is_empty(), "{code:?}");
            assert!(app.overlays.is_empty(), "{code:?}");
        }
        app.on_reply(purpose, Ok(Value::Null));
        // Riordino riuscito, regole non ancora rilette.
        assert!(press(&mut app, KeyCode::Char('x')).is_empty());
        assert!(app.overlays.is_empty());
        assert!(press(&mut app, KeyCode::Char('n')).is_empty());
        let mut swapped = inbound_rules();
        swapped.swap(0, 1);
        let now = app.now;
        let actions = app.on_tick(now);
        answer_detail(
            &mut app,
            actions
                .into_iter()
                .filter(|action| {
                    matches!(
                        action,
                        Action::Call {
                            purpose: Purpose::Manage(_, Fetch::Detail(_) | Fetch::Extra(_)),
                            ..
                        }
                    )
                })
                .collect(),
            inbound_detail(),
            to_json(&Some(InboundRulesView {
                rules: swapped.clone(),
                fallback: RuleDestination::new(DestinationType::Extension, "100"),
                missing_schedules: Vec::new(),
            })),
        );
        // Rilette: `x` toglie la regola spostata (ora la seconda), dall'ordine
        // nuovo.
        assert!(press(&mut app, KeyCode::Char('x')).is_empty());
        let (_, op) = command(&press(&mut app, KeyCode::Char('s')));
        assert_eq!(
            op,
            Op::InboundRulesSet {
                name: "principale".into(),
                rules: serde_json::to_string(&swapped[..1]).unwrap(),
            }
        );
    }

    #[test]
    fn a_new_inbound_rule_chooses_schedule_and_destination() {
        let mut app = writer();
        open_inbound(&mut app);
        let actions = press(&mut app, KeyCode::Char('n'));
        let ops = answer(
            &mut app,
            actions,
            vec![to_json(&schedule_rows()), inbound_options(true)],
        );
        assert_eq!(ops, vec![Op::SchedulesList, Op::InboundRouteOptions]);
        let out = screen(&app);
        assert!(out.contains("Nuova regola della rotta principale"), "{out}");
        focus(&mut app, "schedule");
        press(&mut app, KeyCode::Right);
        assert_eq!(form_value(&app, "schedule"), "ufficio");
        let mut rules = inbound_rules();
        rules.push(inbound_rule("ufficio", DestinationType::Extension, "100"));
        assert_eq!(
            submitted(&press(&mut app, KeyCode::Enter)),
            Op::InboundRulesSet {
                name: "principale".into(),
                rules: serde_json::to_string(&rules).unwrap(),
            }
        );
    }

    #[test]
    fn read_users_see_inbound_rules_but_cannot_move_them() {
        let mut app = tenant(Permissions::all(AccessLevel::Lettura));
        open_inbound(&mut app);
        let out = screen(&app);
        assert!(out.contains("Regole orarie (2)"), "{out}");
        assert!(!out.contains("› 1."), "{out}");
        assert!(shift(&mut app, KeyCode::Down).is_empty());
        for code in [KeyCode::Char('n'), KeyCode::Char('m'), KeyCode::Char('x')] {
            assert!(press(&mut app, code).is_empty(), "{code:?}");
        }
        assert!(app.overlays.is_empty());
        assert!(key_bar(&app).contains("↑↓ scorri"));
    }

    // --- Rotte in uscita ---

    #[test]
    fn outbound_detail_has_the_fallback_group_and_the_rules() {
        let mut app = writer();
        let ops = open_outbound(&mut app);
        assert!(ops.contains(&Op::OutboundRouteRules { name: "r1".into() }));
        let out = screen(&app);
        assert!(out.contains("Gruppo «altrimenti»"), "{out}");
        assert!(out.contains("sede (in ordine)"), "{out}");
        assert!(out.contains("Questo trunk non esiste più: backup"), "{out}");
        assert!(
            out.contains(&format!(
                "› 1. {}",
                outbound_rule_sentence(&outbound_rules()[0])
            )),
            "{out}"
        );
        press(&mut app, KeyCode::Down);
        let (_, op) = only_call(&shift(&mut app, KeyCode::Up));
        let mut swapped = outbound_rules();
        swapped.swap(0, 1);
        assert_eq!(
            op,
            Op::OutboundRulesReorder {
                name: "r1".into(),
                rules: serde_json::to_string(&swapped).unwrap(),
            }
        );
    }

    #[test]
    fn the_fallback_group_is_saved_whole_never_through_the_route_trunk() {
        let mut app = writer();
        open_outbound(&mut app);
        let actions = press(&mut app, KeyCode::Char('g'));
        let options = to_json(&OutboundFormOptions {
            trunks: Some(vec![sede()]),
            next_priority: 20,
        });
        assert_eq!(
            answer(&mut app, actions, vec![options]),
            vec![Op::OutboundRouteOptions]
        );
        assert_eq!(form_value(&app, "fallback"), "sede");
        let out = screen(&app);
        assert!(out.contains("Trunk del tenant:"), "{out}");
        retype(&mut app, "fallback", "");
        assert!(press(&mut app, KeyCode::Enter).is_empty());
        assert_eq!(field_error(&app, "fallback"), group_error(&[]));
        retype(&mut app, "fallback", "sede, backup");
        focus(&mut app, "strategy");
        press(&mut app, KeyCode::Right);
        assert!(screen(&app).contains("più economico"));
        assert_eq!(
            submitted(&press(&mut app, KeyCode::Enter)),
            Op::OutboundFallbackSet {
                name: "r1".into(),
                trunks: "sede,backup".into(),
                strategy: "cost".into(),
            }
        );
    }

    #[test]
    fn an_outbound_rule_checks_prefixes_and_group() {
        let mut app = writer();
        open_outbound(&mut app);
        press(&mut app, KeyCode::Down);
        let actions = press(&mut app, KeyCode::Char('m'));
        let options = to_json(&OutboundFormOptions {
            trunks: None,
            next_priority: 20,
        });
        answer(&mut app, actions, vec![to_json(&schedule_rows()), options]);
        assert!(screen(&app).contains("Regola 2 della rotta r1"));
        assert_eq!(form_value(&app, "schedule"), "ufficio");
        assert_eq!(form_value(&app, "trunks"), "sede");
        retype(&mut app, "prefixes", "3x");
        assert!(press(&mut app, KeyCode::Enter).is_empty());
        assert_eq!(
            field_error(&app, "prefixes").as_deref(),
            Some(INVALID_PREFIXES)
        );
        retype(&mut app, "prefixes", "00");
        let mut rules = outbound_rules();
        rules[1].conditions.prefixes = vec!["00".into()];
        assert_eq!(
            submitted(&press(&mut app, KeyCode::Enter)),
            Op::OutboundRulesSet {
                name: "r1".into(),
                rules: serde_json::to_string(&rules).unwrap(),
            }
        );
    }

    // --- Trunk ---

    #[test]
    fn trunk_detail_shows_tariff_and_limit() {
        let mut app = writer();
        let ops = open_trunk(&mut app);
        assert!(ops.contains(&Op::TrunkPricing {
            name: "provider".into()
        }));
        let out = screen(&app);
        assert!(out.contains("Chiamate contemporanee: 4"), "{out}");
        assert!(out.contains("Listino (2)"), "{out}");
        assert!(out.contains("› 39         0,0150     0,0000"), "{out}");
        let keys = help_keys(&mut app);
        for hint in [
            "l limite",
            "n nuova riga",
            "m modifica riga",
            "x togli riga",
        ] {
            assert!(keys.contains(hint), "{hint}: {keys}");
        }
    }

    #[test]
    fn the_trunk_limit_is_checked_like_the_web() {
        let mut app = writer();
        open_trunk(&mut app);
        assert!(press(&mut app, KeyCode::Char('l')).is_empty());
        assert_eq!(form_value(&app, "max_channels"), "4");
        retype(&mut app, "max_channels", "2000");
        assert!(press(&mut app, KeyCode::Enter).is_empty());
        assert_eq!(
            field_error(&app, "max_channels").as_deref(),
            Some(INVALID_MAX_CHANNELS)
        );
        retype(&mut app, "max_channels", "");
        assert_eq!(
            submitted(&press(&mut app, KeyCode::Enter)),
            Op::TrunkLimitSet {
                name: "provider".into(),
                max_channels: String::new(),
            }
        );
    }

    #[test]
    fn a_tariff_line_is_checked_and_the_whole_tariff_saved() {
        let mut app = writer();
        open_trunk(&mut app);
        assert!(press(&mut app, KeyCode::Char('n')).is_empty());
        retype(&mut app, "prefix", "39");
        retype(&mut app, "per_minute", "abc");
        retype(&mut app, "setup", "0");
        assert!(press(&mut app, KeyCode::Enter).is_empty());
        assert_eq!(
            field_error(&app, "per_minute").as_deref(),
            Some(INVALID_AMOUNT)
        );
        retype(&mut app, "per_minute", "0,02");
        assert!(press(&mut app, KeyCode::Enter).is_empty());
        assert_eq!(
            field_error(&app, "prefix").as_deref(),
            Some(INVALID_TARIFF_PREFIX)
        );
        retype(&mut app, "prefix", "44");
        let mut tariff = pricing().tariff;
        tariff.push(TariffLine {
            prefix: "44".into(),
            per_minute: 200,
            setup: 0,
        });
        assert_eq!(
            submitted(&press(&mut app, KeyCode::Enter)),
            Op::TrunkTariffSet {
                name: "provider".into(),
                tariff: serde_json::to_string(&tariff).unwrap(),
            }
        );
    }

    #[test]
    fn trunk_readers_see_the_tariff_without_keys() {
        let mut app = tenant(Permissions::all(AccessLevel::Lettura));
        open_trunk(&mut app);
        // Il dettaglio è più lungo dello schermo: si scorre.
        press(&mut app, KeyCode::Down);
        let out = screen(&app);
        assert!(out.contains("Chiamate contemporanee: 4"), "{out}");
        for code in [KeyCode::Char('l'), KeyCode::Char('n'), KeyCode::Char('x')] {
            assert!(press(&mut app, code).is_empty(), "{code:?}");
        }
        assert!(app.overlays.is_empty());
    }

    // --- Fuso orario ---

    #[test]
    fn the_timezone_is_shown_and_changed_from_the_settings() {
        let mut app = writer();
        let actions = open(&mut app, "Impostazioni");
        let mut asked = Vec::new();
        for action in actions {
            if let Action::Call { purpose, op } = action {
                asked.push(op.clone());
                let value = match purpose {
                    Purpose::Settings => to_json(&TenantSettingsForm {
                        retention_months: 12,
                        mask_external_names: false,
                        default_country: "IT".into(),
                        countries: vec![("IT".into(), "Italia".into())],
                    }),
                    Purpose::Timezone => json!("Europe/Rome"),
                    _ => continue,
                };
                app.on_reply(purpose, Ok(value));
            }
        }
        assert!(asked.contains(&Op::TenantTimezoneGet), "{asked:?}");
        let out = screen(&app);
        assert!(out.contains("Fuso orario: Europe/Rome"), "{out}");
        assert!(key_bar(&app).contains("f fuso orario"));
        assert!(press(&mut app, KeyCode::Char('f')).is_empty());
        retype(&mut app, "timezone", "Marte/Base");
        assert_eq!(
            submitted(&press(&mut app, KeyCode::Enter)),
            Op::TenantTimezoneSet {
                timezone: "Marte/Base".into()
            }
        );
        app.on_reply(Purpose::Submit, manage_error("timezone", INVALID_TIMEZONE));
        assert_eq!(
            field_error(&app, "timezone").as_deref(),
            Some(INVALID_TIMEZONE)
        );
    }
}
