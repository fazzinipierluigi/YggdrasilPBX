//! Audio, IVR, ring group, code, follow-me e destinazioni nella TUI: viste a
//! 80×24, voci di menu, operazioni inviate e regole condivise con la web.

use std::path::PathBuf;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use serde_json::{Value, json};

use yggdrasil_tui::ui::{Action, App, ConnectOutcome, Env, Fetch, Overlay, Purpose, Section};
use yggdrasil_tui::{ClientError, Identity, InitSystem, LogPaths, ManageError, Op, ServiceMode};
use yggdrasil_ui::call_apps::SOUND_IMPORT_UNAVAILABLE;
use yggdrasil_ui::server::{
    AccessLevel, CallAppRow, DESTINATION_CYCLE, DUPLICATE_IVR_KEY, DestinationChoices,
    DestinationOption, DestinationType, EXTERNAL_CLASS_REQUIRED, FollowMeForm, FollowMeStepForm,
    FollowMeView, INVALID_FILTER_RING, INVALID_PAGE_MEMBERS, INVALID_PAGE_SECONDS,
    INVALID_PARK_TIMEOUT, INVALID_SECRETARIES, INVALID_SLOT_COUNT, InboundFormOptions,
    InboundRouteInput, InboundRouteList, InboundRouteRow, InboundRule, InboundRulesView, IvrDetail,
    IvrForm, IvrOptionForm, PageGroupChoices, PageGroupForm, ParkingLiveView, ParkingLotForm,
    ParkingSlotRow, Permissions, QueueAgentRow, QueueAppForm, QueueDetail, QueueLiveView, QueueRow,
    RefusedExit, RingGroupDetail, RingGroupForm, RingMemberForm, RouteTrunkState, RuleDestination,
    SecretaryFilterForm, SecretaryFilterView, SoundRow, SoundState, Strategy, TrunkOption,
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

/// Il testo della colonna del contenuto, senza gli a capo: una frase lunga
/// si legge intera.
fn content(app: &App) -> String {
    screen(app)
        .lines()
        .map(|line| line.chars().skip(17).collect::<String>())
        .collect::<Vec<_>>()
        .join(" ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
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
        recordings: AccessLevel::Nessuno,
    }));
    app
}

fn writer() -> App {
    tenant(Permissions::all(AccessLevel::Scrittura))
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

fn command(actions: &[Action]) -> Op {
    match actions {
        [
            Action::Call {
                purpose: Purpose::Command(_),
                op,
            },
        ] => op.clone(),
        other => panic!("atteso un comando, ottenuto {other:?}"),
    }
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

fn form_of(app: &App) -> &yggdrasil_tui::ui::Form {
    match app.overlays.last() {
        Some(Overlay::Form(overlay)) => &overlay.form,
        other => panic!("atteso un modulo, ottenuto {other:?}"),
    }
}

fn value(app: &App, field: &str) -> String {
    form_of(app).value(field).to_string()
}

fn field_error(app: &App, field: &str) -> Option<String> {
    form_of(app).field(field).and_then(|f| f.error.clone())
}

fn focus(app: &mut App, field: &str) {
    assert!(
        form_of(app).field(field).is_some(),
        "manca il campo {field}"
    );
    for _ in 0..form_of(app).fields().len() {
        if form_of(app).focused() == Some(field) {
            return;
        }
        press(app, KeyCode::Tab);
    }
    panic!("campo {field} non raggiunto");
}

fn set_text(app: &mut App, field: &str, text: &str) {
    focus(app, field);
    for _ in 0..value(app, field).chars().count() {
        press(app, KeyCode::Backspace);
    }
    type_text(app, text);
}

fn choose(app: &mut App, field: &str, wanted: &str) {
    focus(app, field);
    for _ in 0..64 {
        if value(app, field) == wanted {
            return;
        }
        press(app, KeyCode::Right);
    }
    panic!("scelta {wanted} assente in {field}");
}

fn option_keys(app: &App, field: &str) -> Vec<String> {
    match form_of(app).field(field).map(|f| f.kind.clone()) {
        Some(yggdrasil_tui::ui::FieldKind::Select(options)) => {
            options.into_iter().map(|(key, _)| key).collect()
        }
        other => panic!("{field} non è una scelta: {other:?}"),
    }
}

fn is_text(app: &App, field: &str) -> bool {
    matches!(
        form_of(app).field(field).map(|f| f.kind.clone()),
        Some(yggdrasil_tui::ui::FieldKind::Text)
    )
}

// --- Dati -------------------------------------------------------------------

fn option(number: &str, name: &str) -> DestinationOption {
    DestinationOption {
        number: number.into(),
        display_name: name.into(),
    }
}

fn choices() -> DestinationChoices {
    DestinationChoices {
        extensions: Some(vec![option("101", "Anna"), option("102", "Bruno")]),
        queues: Some(vec![option("500", "Assistenza")]),
        ivrs: Some(vec![option("menu", "")]),
        ring_groups: Some(vec![option("vendite", "")]),
        sounds: Some(vec![option("benvenuto", "Saluto")]),
        voicemail: None,
        conferences: None,
        classes: vec!["italia".into()],
    }
}

fn destination(kind: DestinationType, number: &str) -> RuleDestination {
    RuleDestination {
        kind: kind.value().to_string(),
        number: number.to_string(),
        priority: None,
        greeting: None,
    }
}

fn hangup() -> RuleDestination {
    destination(DestinationType::Hangup, "")
}

fn sound(name: &str) -> SoundRow {
    SoundRow {
        name: name.into(),
        description: "Saluto".into(),
        duration_ms: 65_000,
        state: SoundState::Uploaded,
        phone_code: "12".into(),
        used_by: vec!["IVR menu".into()],
    }
}

fn ivr_form() -> IvrForm {
    IvrForm {
        name: "menu".into(),
        number: "700".into(),
        greeting: "benvenuto".into(),
        options: vec![IvrOptionForm {
            key: "1".into(),
            destination: destination(DestinationType::Extension, "101"),
        }],
        timeout_s: 5,
        timeout_repeats: 2,
        no_input: hangup(),
        invalid_sound: String::new(),
        invalid_attempts: 3,
        invalid: hangup(),
        direct_dial: false,
        external_class: String::new(),
    }
}

fn refused(route: Option<&str>, trunk: Option<&str>) -> RefusedExit {
    RefusedExit {
        step: "opzione 2".into(),
        number: "0212345678".into(),
        route: route.map(str::to_string),
        trunk: trunk.map(str::to_string),
    }
}

fn group_form() -> RingGroupForm {
    RingGroupForm {
        name: "vendite".into(),
        number: "800".into(),
        strategy: "all".into(),
        members: vec![RingMemberForm {
            external: false,
            number: "101".into(),
        }],
        ring_s: 20,
        no_answer: hangup(),
        cid_prefix: String::new(),
        confirm_external: true,
        external_class: String::new(),
    }
}

fn queue_row() -> QueueRow {
    QueueRow {
        number: "500".into(),
        display_name: "Assistenza".into(),
        strategy: Strategy::RingAll,
        members: vec!["101".into()],
    }
}

fn queue_detail() -> QueueDetail {
    serde_json::from_value(json!({
        "number": "500",
        "display_name": "Assistenza",
        "strategy": to_json(&Strategy::RingAll),
        "members": [],
        "names_visible": true,
    }))
    .expect("dettaglio della coda")
}

fn queue_app() -> QueueAppForm {
    QueueAppForm {
        moh_sounds: Vec::new(),
        moh_random: false,
        join_sound: String::new(),
        announce_every_s: 0,
        announce_position: false,
        announce_holdtime: false,
        periodic_sound: String::new(),
        max_wait_s: String::new(),
        on_timeout: None,
        max_len: String::new(),
        on_full: None,
        on_no_agents: None,
        agent_ring_s: 15,
        retry_s: 5,
        wrapup_s: 0,
        dynamic_agents: vec!["102".into()],
    }
}

fn live() -> QueueLiveView {
    QueueLiveView {
        agents: vec![
            QueueAgentRow {
                extension: "101".into(),
                logged_in: true,
                paused: false,
                in_call: false,
                static_member: true,
            },
            QueueAgentRow {
                extension: "102".into(),
                logged_in: false,
                paused: false,
                in_call: false,
                static_member: false,
            },
        ],
        waiting: 3,
    }
}

fn route_row(kind: DestinationType, number: &str, class: Option<&str>) -> InboundRouteRow {
    InboundRouteRow {
        name: "centralino".into(),
        trunk: "sede".into(),
        did: "0212345678".into(),
        destination_type: kind,
        destination_number: number.into(),
        destination_priority: None,
        external_class: class.map(str::to_string),
        trunk_state: Some(RouteTrunkState::Active),
    }
}

fn route_options() -> InboundFormOptions {
    InboundFormOptions {
        trunks: Some(vec![TrunkOption {
            name: "sede".into(),
            display_name: "Sede".into(),
            state: RouteTrunkState::Active,
        }]),
        extensions: Some(vec![option("101", "Anna")]),
        queues: Some(vec![option("500", "Assistenza")]),
        ivrs: Some(vec![option("menu", "")]),
        ring_groups: Some(vec![option("vendite", "")]),
        sounds: Some(vec![option("benvenuto", "")]),
        classes: vec!["italia".into()],
    }
}

fn rules_view(rules: Vec<InboundRule>) -> InboundRulesView {
    InboundRulesView {
        rules,
        fallback: destination(DestinationType::Extension, "101"),
        missing_schedules: Vec::new(),
    }
}

fn external_rule() -> InboundRule {
    InboundRule {
        schedule: "ufficio".into(),
        destination: destination(DestinationType::External, "0212345678"),
    }
}

// --- Aperture ---------------------------------------------------------------

fn open_ivr(app: &mut App, detail: IvrDetail) {
    open(app, "IVR");
    reply(
        app,
        Section::Ivrs,
        Fetch::List,
        to_json(&vec![CallAppRow {
            name: "menu".into(),
            number: "700".into(),
            summary: "Audio benvenuto · 1 opzione".into(),
        }]),
    );
    press(app, KeyCode::Enter);
    reply(app, Section::Ivrs, Fetch::Detail(0), to_json(&Some(detail)));
}

fn ivr_detail(form: IvrForm) -> IvrDetail {
    IvrDetail {
        form,
        used_by: vec!["Rotta in entrata centralino".into()],
        refused: Vec::new(),
    }
}

fn open_queue(app: &mut App) {
    open(app, "Code");
    reply(
        app,
        Section::Queues,
        Fetch::List,
        to_json(&vec![queue_row()]),
    );
    press(app, KeyCode::Enter);
    reply(
        app,
        Section::Queues,
        Fetch::Detail(0),
        to_json(&Some(queue_detail())),
    );
    reply(app, Section::Queues, Fetch::More(0, 0), to_json(&live()));
    reply(
        app,
        Section::Queues,
        Fetch::More(0, 1),
        to_json(&Some(queue_app())),
    );
}

fn open_route(app: &mut App, row: InboundRouteRow, rules: Vec<InboundRule>, out: Vec<RefusedExit>) {
    open(app, "Rotte entrata");
    reply(
        app,
        Section::InboundRoutes,
        Fetch::List,
        to_json(&InboundRouteList {
            rows: vec![row.clone()],
            trunks_visible: true,
        }),
    );
    press(app, KeyCode::Enter);
    reply(
        app,
        Section::InboundRoutes,
        Fetch::Detail(0),
        to_json(&Some(row)),
    );
    reply(
        app,
        Section::InboundRoutes,
        Fetch::Extra(0),
        to_json(&Some(rules_view(rules))),
    );
    reply(
        app,
        Section::InboundRoutes,
        Fetch::More(0, 0),
        to_json(&out),
    );
}

fn edit_route(app: &mut App, row: &InboundRouteRow, rules: Vec<InboundRule>) {
    press(app, KeyCode::Char('e'));
    reply(
        app,
        Section::InboundRoutes,
        Fetch::EditForm,
        to_json(&Some(row.clone())),
    );
    reply(
        app,
        Section::InboundRoutes,
        Fetch::EditForm,
        to_json(&route_options()),
    );
    reply(
        app,
        Section::InboundRoutes,
        Fetch::EditForm,
        to_json(&Some(rules_view(rules))),
    );
    // Opzioni «Registra» non lette: il modulo salva come prima.
    reply(app, Section::InboundRoutes, Fetch::EditForm, Value::Null);
}

// --- Menu -------------------------------------------------------------------

#[test]
fn menu_has_the_new_sections_only_with_their_permission() {
    let app = writer();
    let labels = app.menu_labels();
    for label in ["Audio", "IVR", "Ring group", "Parcheggio", "Paging"] {
        assert!(labels.contains(&label), "{labels:?}");
    }
    let app = tenant(Permissions {
        sounds: AccessLevel::Elenco,
        ..Permissions::default()
    });
    let labels = app.menu_labels();
    assert!(labels.contains(&"Audio"), "{labels:?}");
    assert!(!labels.contains(&"IVR"), "{labels:?}");
    assert!(!labels.contains(&"Ring group"), "{labels:?}");
    assert!(!labels.contains(&"Parcheggio"), "{labels:?}");
    assert!(!labels.contains(&"Paging"), "{labels:?}");
    let app = tenant(Permissions {
        parking: AccessLevel::Elenco,
        ..Permissions::default()
    });
    let labels = app.menu_labels();
    assert!(labels.contains(&"Parcheggio"), "{labels:?}");
    assert!(!labels.contains(&"Paging"), "{labels:?}");
    let app = tenant(Permissions {
        ivr: AccessLevel::Elenco,
        ring_groups: AccessLevel::Elenco,
        ..Permissions::default()
    });
    let labels = app.menu_labels();
    assert!(!labels.contains(&"Audio"), "{labels:?}");
    assert!(labels.contains(&"IVR"), "{labels:?}");
    assert!(labels.contains(&"Ring group"), "{labels:?}");
}

// --- Audio ------------------------------------------------------------------

#[test]
fn sounds_list_and_detail_fit_without_playback() {
    let mut app = writer();
    open(&mut app, "Audio");
    reply(
        &mut app,
        Section::Sounds,
        Fetch::List,
        to_json(&vec![sound("benvenuto")]),
    );
    let out = screen(&app);
    assert!(out.contains("benvenuto"), "{out}");
    assert!(out.contains("1:05"), "{out}");
    press(&mut app, KeyCode::Enter);
    reply(
        &mut app,
        Section::Sounds,
        Fetch::Detail(0),
        to_json(&Some(sound("benvenuto"))),
    );
    let out = screen(&app);
    assert!(out.contains("IVR menu"), "{out}");
    assert!(out.contains("*7712"), "{out}");
    assert!(!out.contains("Ascolta"), "{out}");
    // Il caricamento si apre anche dal dettaglio, con un solo tasto a video.
    assert_eq!(out.matches("carica il file").count(), 1, "{out}");
    press(&mut app, KeyCode::Char('c'));
    assert!(form_of(&app).field("path").is_some());
}

#[test]
fn upload_from_a_path_checks_it_on_the_field() {
    let mut app = writer();
    open(&mut app, "Audio");
    reply(
        &mut app,
        Section::Sounds,
        Fetch::List,
        to_json(&vec![sound("benvenuto")]),
    );
    press(&mut app, KeyCode::Char('c'));
    set_text(&mut app, "path", "nota.txt");
    let actions = press(&mut app, KeyCode::Enter);
    assert!(actions.is_empty(), "{actions:?}");
    assert!(field_error(&app, "path").is_some());
    // Solo un nome: un percorso non parte nemmeno.
    for wrong in ["/srv/altro/saluto.mp3", "../beta/saluto.mp3"] {
        set_text(&mut app, "path", wrong);
        assert!(press(&mut app, KeyCode::Enter).is_empty(), "{wrong}");
        assert_eq!(
            field_error(&app, "path").as_deref(),
            Some(SOUND_IMPORT_UNAVAILABLE)
        );
    }

    set_text(&mut app, "path", "saluto.mp3");
    let op = submitted(&press(&mut app, KeyCode::Enter));
    assert_eq!(
        op,
        Op::SoundUploadPath {
            name: "benvenuto".into(),
            file: "saluto.mp3".into(),
        }
    );
    // Il file non esiste sul server: l'errore torna sul campo.
    app.on_reply(
        Purpose::Submit,
        Err(ClientError::Manage(ManageError::at(
            "path",
            SOUND_IMPORT_UNAVAILABLE,
        ))),
    );
    assert_eq!(
        field_error(&app, "path").as_deref(),
        Some(SOUND_IMPORT_UNAVAILABLE)
    );
}

#[test]
fn sound_in_use_shows_who_blocks_the_delete() {
    let mut app = writer();
    open(&mut app, "Audio");
    reply(
        &mut app,
        Section::Sounds,
        Fetch::List,
        to_json(&vec![sound("benvenuto")]),
    );
    let actions = press(&mut app, KeyCode::Char('d'));
    assert_eq!(
        ops(&actions),
        vec![Op::SoundGet {
            name: "benvenuto".into()
        }]
    );
    reply(
        &mut app,
        Section::Sounds,
        Fetch::Blockers,
        to_json(&Some(sound("benvenuto"))),
    );
    let out = screen(&app);
    assert!(out.contains("IVR menu"), "{out}");
    assert!(out.contains("Invio chiudi"), "{out}");
}

// --- IVR --------------------------------------------------------------------

#[test]
fn ivr_detail_flags_refused_exits_with_neutral_names() {
    let mut app = writer();
    let mut detail = ivr_detail(ivr_form());
    detail.refused = vec![refused(None, None)];
    open_ivr(&mut app, detail);
    let out = content(&app);
    assert!(out.contains("su una rotta in uscita"), "{out}");
    assert!(out.contains("il suo trunk"), "{out}");
    assert!(out.contains("Tasto 1"), "{out}");
}

#[test]
fn duplicate_ivr_keys_are_refused_on_the_options_field() {
    let mut app = writer();
    let mut form = ivr_form();
    form.options.push(IvrOptionForm {
        key: "2".into(),
        destination: hangup(),
    });
    open_ivr(&mut app, ivr_detail(form.clone()));
    press(&mut app, KeyCode::Char('m'));
    answer_ivr_form(&mut app, form);
    choose(&mut app, "options", "2");
    let actions = press(&mut app, KeyCode::Enter);
    assert!(actions.is_empty(), "{actions:?}");
    assert_eq!(
        field_error(&app, "options").as_deref(),
        Some(DUPLICATE_IVR_KEY)
    );
}

#[test]
fn an_external_option_needs_the_class_and_saves_it_with_the_ivr() {
    let mut app = writer();
    open_ivr(&mut app, ivr_detail(ivr_form()));
    press(&mut app, KeyCode::Char('n'));
    answer_ivr_form(&mut app, ivr_form());
    let kinds = option_keys(&app, "option_destination");
    for kind in DestinationType::ALL {
        assert!(kinds.contains(&kind.value().to_string()), "{kinds:?}");
    }
    choose(&mut app, "option_destination", "external");
    assert!(is_text(&app, "option_target"));
    set_text(&mut app, "option_target", "0212345678");
    let actions = press(&mut app, KeyCode::Enter);
    assert!(actions.is_empty(), "{actions:?}");
    assert_eq!(
        field_error(&app, "external_class").as_deref(),
        Some(EXTERNAL_CLASS_REQUIRED)
    );
    choose(&mut app, "external_class", "italia");
    let Op::IvrSave { creating, payload } = submitted(&press(&mut app, KeyCode::Enter)) else {
        panic!("atteso ivr_save");
    };
    assert!(!creating);
    let saved: IvrForm = serde_json::from_str(&payload).expect("modulo");
    assert_eq!(saved.external_class, "italia");
    assert_eq!(saved.options.len(), 2);
    assert_eq!(saved.options[1].destination.kind, "external");
}

#[test]
fn an_automatic_cycle_comes_back_on_its_field() {
    let mut app = writer();
    open_ivr(&mut app, ivr_detail(ivr_form()));
    press(&mut app, KeyCode::Char('e'));
    reply(
        &mut app,
        Section::Ivrs,
        Fetch::EditForm,
        to_json(&Some(ivr_detail(ivr_form()))),
    );
    reply(
        &mut app,
        Section::Ivrs,
        Fetch::EditForm,
        to_json(&choices()),
    );
    press(&mut app, KeyCode::Enter);
    app.on_reply(
        Purpose::Submit,
        Err(ClientError::Manage(ManageError::at(
            "no_input",
            DESTINATION_CYCLE,
        ))),
    );
    assert_eq!(
        field_error(&app, "no_input").as_deref(),
        Some(DESTINATION_CYCLE)
    );
}

/// Una casella come uscita dell'IVR con il saluto «occupato»: salvando dalla
/// TUI senza toccarla il saluto resta, e si può cambiare.
#[test]
fn a_voicemail_exit_keeps_its_greeting_when_the_ivr_is_saved() {
    let mut app = writer();
    let mut form = ivr_form();
    form.no_input = RuleDestination {
        greeting: Some("busy".into()),
        ..destination(DestinationType::Voicemail, "100")
    };
    open_ivr(&mut app, ivr_detail(form.clone()));
    press(&mut app, KeyCode::Char('e'));
    reply(
        &mut app,
        Section::Ivrs,
        Fetch::EditForm,
        to_json(&Some(ivr_detail(form))),
    );
    reply(
        &mut app,
        Section::Ivrs,
        Fetch::EditForm,
        to_json(&choices()),
    );
    let Op::IvrSave { payload, .. } = submitted(&press(&mut app, KeyCode::Enter)) else {
        panic!("atteso ivr_save");
    };
    let saved: IvrForm = serde_json::from_str(&payload).expect("modulo");
    assert_eq!(saved.no_input.kind, "voicemail");
    assert_eq!(saved.no_input.number, "100");
    assert_eq!(saved.no_input.greeting.as_deref(), Some("busy"));
    assert_eq!(saved.invalid.greeting, None);
}

#[test]
fn a_writer_without_a_list_types_the_value() {
    let mut app = writer();
    open_ivr(&mut app, ivr_detail(ivr_form()));
    press(&mut app, KeyCode::Char('e'));
    let hidden = DestinationChoices {
        sounds: None,
        extensions: None,
        ..choices()
    };
    reply(
        &mut app,
        Section::Ivrs,
        Fetch::EditForm,
        to_json(&Some(ivr_detail(ivr_form()))),
    );
    reply(&mut app, Section::Ivrs, Fetch::EditForm, to_json(&hidden));
    assert!(is_text(&app, "greeting"));
    assert_eq!(value(&app, "greeting"), "benvenuto");
    choose(&mut app, "no_input", "extension");
    assert!(is_text(&app, "no_input_target"));
    let out = screen(&app);
    assert!(!out.contains("non esiste"), "{out}");
}

// --- Ring group -------------------------------------------------------------

#[test]
fn ring_group_detail_and_external_member_need_the_class() {
    let mut app = writer();
    open(&mut app, "Ring group");
    reply(
        &mut app,
        Section::RingGroups,
        Fetch::List,
        to_json(&vec![CallAppRow {
            name: "vendite".into(),
            number: "800".into(),
            summary: "Tutti insieme · 1 membro".into(),
        }]),
    );
    press(&mut app, KeyCode::Enter);
    reply(
        &mut app,
        Section::RingGroups,
        Fetch::Detail(0),
        to_json(&Some(RingGroupDetail {
            form: group_form(),
            used_by: Vec::new(),
            refused: Vec::new(),
        })),
    );
    let out = screen(&app);
    assert!(out.contains("Tutti insieme"), "{out}");
    assert!(out.contains("101"), "{out}");
    press(&mut app, KeyCode::Char('n'));
    reply(
        &mut app,
        Section::RingGroups,
        Fetch::DetailForm,
        to_json(&Some(RingGroupDetail {
            form: group_form(),
            used_by: Vec::new(),
            refused: Vec::new(),
        })),
    );
    reply(
        &mut app,
        Section::RingGroups,
        Fetch::DetailForm,
        to_json(&choices()),
    );
    choose(&mut app, "member_kind", "external");
    set_text(&mut app, "members", "0331234567");
    assert!(press(&mut app, KeyCode::Enter).is_empty());
    assert_eq!(
        field_error(&app, "external_class").as_deref(),
        Some(EXTERNAL_CLASS_REQUIRED)
    );
    choose(&mut app, "external_class", "italia");
    let Op::RingGroupSave { payload, .. } = submitted(&press(&mut app, KeyCode::Enter)) else {
        panic!("atteso ring_group_save");
    };
    let saved: RingGroupForm = serde_json::from_str(&payload).expect("modulo");
    assert_eq!(saved.members.len(), 2);
    assert!(saved.members[1].external);
    assert_eq!(saved.external_class, "italia");
}

// --- Code -------------------------------------------------------------------

#[test]
fn queue_live_view_sends_the_right_agent_actions() {
    let mut app = writer();
    open_queue(&mut app);
    let out = screen(&app);
    assert!(out.contains("Chiamate in attesa: 3"), "{out}");
    assert!(out.contains("Disponibile"), "{out}");
    // 101: fisso, entrato: niente «esci», sì la pausa.
    assert!(press(&mut app, KeyCode::Char('a')).is_empty());
    assert_eq!(
        command(&press(&mut app, KeyCode::Char('p'))),
        Op::QueueAgentAction {
            number: "500".into(),
            extension: "101".into(),
            action: "pause".into(),
        }
    );
    // 102: fuori: entra, ma non può andare in pausa.
    press(&mut app, KeyCode::Down);
    assert!(press(&mut app, KeyCode::Char('p')).is_empty());
    assert_eq!(
        command(&press(&mut app, KeyCode::Char('a'))),
        Op::QueueAgentAction {
            number: "500".into(),
            extension: "102".into(),
            action: "login".into(),
        }
    );
}

#[test]
fn queue_exits_never_offer_external() {
    let mut app = writer();
    open_queue(&mut app);
    let actions = press(&mut app, KeyCode::Char('o'));
    assert_eq!(ops(&actions), vec![Op::QueueAppOptions]);
    reply(
        &mut app,
        Section::Queues,
        Fetch::DetailForm,
        to_json(&choices()),
    );
    for slot in ["on_timeout", "on_full", "on_no_agents"] {
        let kinds = option_keys(&app, slot);
        assert!(!kinds.contains(&"external".to_string()), "{kinds:?}");
        assert!(kinds.contains(&"ivr".to_string()), "{kinds:?}");
    }
}

// --- Follow-me --------------------------------------------------------------

#[test]
fn follow_me_form_of_a_step_saves_the_whole_chain() {
    let form = FollowMeForm {
        initial_ring_s: 15,
        steps: vec![FollowMeStepForm {
            destination: destination(DestinationType::External, "0331234567"),
            ring_s: 20,
        }],
        confirm_external: true,
    };
    let view = FollowMeView {
        form: Some(form),
        active: true,
        refused: vec![refused(Some("uscita"), Some("sede"))],
    };
    let mut app = writer();
    open(&mut app, "Interni");
    let list = json!({
        "rows": [{
            "number": "101", "display_name": "Anna", "outbound_caller_id": null,
            "registration": "Registered", "active_calls": null
        }],
        "registration_available": true,
        "calls": "Hidden"
    });
    reply(&mut app, Section::Extensions, Fetch::List, list);
    press(&mut app, KeyCode::Enter);
    let detail = json!({
        "number": "101", "display_name": "Anna", "outbound_caller_id": null,
        "sip_username": "acme_101", "sip_server": null, "sip_port": 5060,
        "registration": "Registered", "calls": "Hidden", "active_calls": null,
        "devices": {
            "class_of_service": null, "max_devices": 1, "mobile_number": null,
            "mobile_delay": null, "mobile_unreachable": false, "hot_desk": false,
            "has_pin": false, "occupant": null, "occupant_name": null, "located_at": null
        }
    });
    reply(&mut app, Section::Extensions, Fetch::Detail(0), detail);
    reply(
        &mut app,
        Section::Extensions,
        Fetch::More(0, 0),
        to_json(&view),
    );
    let out = content(&app);
    // Il dettaglio scorre fino al passo scelto: il titolo può essere sopra.
    assert!(out.contains("Squillo iniziale: 15 secondi"), "{out}");
    assert!(out.contains("Attivo"), "{out}");
    assert_eq!(
        command(&press(&mut app, KeyCode::Char('v'))),
        Op::FollowMeSetActive {
            number: "101".into(),
            active: false,
        }
    );
    press(&mut app, KeyCode::Char('g'));
    reply(
        &mut app,
        Section::Extensions,
        Fetch::DetailForm,
        to_json(&choices()),
    );
    let kinds = option_keys(&app, "steps");
    assert_eq!(kinds, ["extension", "external", "ring_group", "queue"]);
    choose(&mut app, "steps", "extension");
    choose(&mut app, "step_target", "102");
    let Op::FollowMeSave { number, payload } = submitted(&press(&mut app, KeyCode::Enter)) else {
        panic!("atteso follow_me_save");
    };
    assert_eq!(number, "101");
    let saved: FollowMeForm = serde_json::from_str(&payload).expect("modulo");
    assert_eq!(saved.steps.len(), 2);
    assert_eq!(saved.steps[1].destination.number, "102");
}

// --- Rotte in entrata -------------------------------------------------------

#[test]
fn route_save_sends_destination_and_class_together() {
    let row = route_row(DestinationType::Extension, "101", None);
    let mut app = writer();
    open_route(&mut app, row.clone(), Vec::new(), Vec::new());
    edit_route(&mut app, &row, Vec::new());
    let kinds = option_keys(&app, "destination_type");
    for kind in DestinationType::ALL {
        assert!(kinds.contains(&kind.value().to_string()), "{kinds:?}");
    }
    choose(&mut app, "destination_type", "external");
    set_text(&mut app, "destination_number", "0212345678");
    assert!(press(&mut app, KeyCode::Enter).is_empty());
    assert_eq!(
        field_error(&app, "external_class").as_deref(),
        Some(EXTERNAL_CLASS_REQUIRED)
    );
    choose(&mut app, "external_class", "italia");
    assert_eq!(
        submitted(&press(&mut app, KeyCode::Enter)),
        Op::InboundRouteUpdate {
            input: InboundRouteInput {
                name: "centralino".into(),
                trunk: "sede".into(),
                did: "0212345678".into(),
                destination_type: "external".into(),
                destination_number: "0212345678".into(),
                destination_priority: None,
                external_class: Some("italia".into()),
                full_editor: true,
            }
        }
    );
}

#[test]
fn an_external_rule_requires_the_class_even_with_an_internal_destination() {
    let row = route_row(DestinationType::Extension, "101", None);
    let mut app = writer();
    open_route(&mut app, row.clone(), vec![external_rule()], Vec::new());
    let out = content(&app);
    assert!(out.contains(EXTERNAL_CLASS_REQUIRED), "{out}");
    edit_route(&mut app, &row, vec![external_rule()]);
    assert!(press(&mut app, KeyCode::Enter).is_empty());
    assert_eq!(
        field_error(&app, "external_class").as_deref(),
        Some(EXTERNAL_CLASS_REQUIRED)
    );
    // Non è un vicolo cieco: scelta la classe si salva.
    choose(&mut app, "external_class", "italia");
    let Op::InboundRouteUpdate { input } = submitted(&press(&mut app, KeyCode::Enter)) else {
        panic!("atteso inbound_route_update");
    };
    assert_eq!(input.external_class.as_deref(), Some("italia"));
}

#[test]
fn a_new_external_rule_without_a_saved_class_is_refused_on_the_rule() {
    let row = route_row(DestinationType::Extension, "101", None);
    let mut app = writer();
    open_route(&mut app, row, Vec::new(), Vec::new());
    press(&mut app, KeyCode::Char('n'));
    reply(
        &mut app,
        Section::InboundRoutes,
        Fetch::DetailForm,
        json!([{"name": "ufficio", "description": null, "rules": []}]),
    );
    reply(
        &mut app,
        Section::InboundRoutes,
        Fetch::DetailForm,
        to_json(&route_options()),
    );
    choose(&mut app, "destination_type", "external");
    set_text(&mut app, "destination_number", "0212345678");
    assert!(press(&mut app, KeyCode::Enter).is_empty());
    assert_eq!(
        field_error(&app, "destination_type").as_deref(),
        Some(EXTERNAL_CLASS_REQUIRED)
    );
}

#[test]
fn refused_exits_of_a_route_are_flagged() {
    let row = route_row(DestinationType::External, "0212345678", Some("italia"));
    let mut app = writer();
    open_route(
        &mut app,
        row,
        Vec::new(),
        vec![refused(Some("uscita"), Some("sede"))],
    );
    let out = content(&app);
    assert!(out.contains("sulla rotta uscita"), "{out}");
}

#[test]
fn an_unsupported_destination_is_never_rewritten() {
    let row = route_row(DestinationType::Unsupported, "x", None);
    let mut app = writer();
    open_route(&mut app, row.clone(), Vec::new(), Vec::new());
    edit_route(&mut app, &row, Vec::new());
    assert_eq!(value(&app, "destination_type"), "unsupported");
    assert!(press(&mut app, KeyCode::Enter).is_empty());
    assert!(field_error(&app, "destination_type").is_some());
}

// --- Impostazioni e cellulare -----------------------------------------------

#[test]
fn settings_change_the_system_language() {
    let mut app = writer();
    open(&mut app, "Impostazioni");
    app.on_reply(
        Purpose::Settings,
        Ok(json!({
            "retention_months": 12, "mask_external_names": false,
            "default_country": "IT", "countries": [["IT", "Italia"]]
        })),
    );
    app.on_reply(Purpose::Language, Ok(json!("it")));
    assert!(screen(&app).contains("Italiano"));
    press(&mut app, KeyCode::Char('l'));
    choose(&mut app, "language", "en");
    assert_eq!(
        submitted(&press(&mut app, KeyCode::Enter)),
        Op::TenantLanguageSet {
            language: "en".into()
        }
    );
}

// --- Fix round 1: stato dal vivo e salvataggi freschi -----------------------

#[test]
fn a_failed_live_read_is_shown_and_old_agents_cannot_be_acted_on() {
    let mut app = writer();
    open_queue(&mut app);
    assert!(content(&app).contains("Disponibile"));
    press(&mut app, KeyCode::Esc);
    press(&mut app, KeyCode::Enter);
    reply(
        &mut app,
        Section::Queues,
        Fetch::Detail(1),
        to_json(&Some(queue_detail())),
    );
    reply(
        &mut app,
        Section::Queues,
        Fetch::More(1, 0),
        to_json(&live()),
    );
    // Asterisk cade: la vista fallisce, le impostazioni si leggono ancora.
    app.on_reply(
        Purpose::Manage(Section::Queues, Fetch::More(1, 0)),
        Err(ClientError::Manage(ManageError::general(
            "Asterisk non raggiungibile",
        ))),
    );
    reply(
        &mut app,
        Section::Queues,
        Fetch::More(1, 1),
        to_json(&Some(queue_app())),
    );
    let out = content(&app);
    assert!(out.contains("Asterisk non raggiungibile"), "{out}");
    assert!(!out.contains("Disponibile"), "{out}");
    assert!(!out.contains("Lettura…"), "{out}");
    assert!(press(&mut app, KeyCode::Char('p')).is_empty());
    assert!(press(&mut app, KeyCode::Char('a')).is_empty());
    // Tornata la lettura, l'errore sparisce.
    reply(
        &mut app,
        Section::Queues,
        Fetch::More(1, 0),
        to_json(&live()),
    );
    let out = content(&app);
    assert!(!out.contains("Asterisk non raggiungibile"), "{out}");
    assert!(out.contains("Disponibile"), "{out}");
}

#[test]
fn an_ivr_option_is_saved_on_the_fresh_ivr() {
    let mut app = writer();
    open_ivr(&mut app, ivr_detail(ivr_form()));
    let actions = press(&mut app, KeyCode::Char('m'));
    assert_eq!(
        ops(&actions),
        vec![
            Op::IvrGet {
                name: "menu".into()
            },
            Op::IvrOptions
        ]
    );
    // Nel frattempo qualcuno ha cambiato classe e uscita.
    let mut fresh = ivr_form();
    fresh.external_class = "italia".into();
    fresh.no_input = destination(DestinationType::External, "0212345678");
    answer_ivr_form(&mut app, fresh);
    choose(&mut app, "option_destination", "queue");
    let Op::IvrSave { payload, .. } = submitted(&press(&mut app, KeyCode::Enter)) else {
        panic!("atteso ivr_save");
    };
    let saved: IvrForm = serde_json::from_str(&payload).expect("modulo");
    assert_eq!(saved.external_class, "italia");
    assert_eq!(saved.no_input.kind, "external");
    assert_eq!(saved.options[0].destination.kind, "queue");
}

#[test]
fn removing_an_ivr_option_rereads_and_confirms_the_fresh_ivr() {
    let mut app = writer();
    let mut form = ivr_form();
    form.options.push(IvrOptionForm {
        key: "2".into(),
        destination: hangup(),
    });
    open_ivr(&mut app, ivr_detail(form.clone()));
    let actions = press(&mut app, KeyCode::Char('x'));
    assert_eq!(ops(&actions).len(), 2, "{actions:?}");
    form.external_class = "italia".into();
    answer_ivr_form(&mut app, form);
    let Op::IvrSave { payload, .. } = command(&press(&mut app, KeyCode::Char('s'))) else {
        panic!("atteso ivr_save");
    };
    let saved: IvrForm = serde_json::from_str(&payload).expect("modulo");
    assert_eq!(saved.external_class, "italia");
    assert_eq!(saved.options.len(), 1);
    assert_eq!(saved.options[0].key, "2");
}

#[test]
fn an_option_gone_in_the_meantime_is_not_overwritten() {
    let mut app = writer();
    open_ivr(&mut app, ivr_detail(ivr_form()));
    press(&mut app, KeyCode::Char('m'));
    let mut fresh = ivr_form();
    fresh.options[0].key = "9".into();
    answer_ivr_form(&mut app, fresh);
    assert!(app.overlays.is_empty());
    assert!(screen(&app).contains("Errore:"), "{}", screen(&app));
}

#[test]
fn a_ring_member_is_saved_on_the_fresh_group() {
    let mut app = writer();
    open(&mut app, "Ring group");
    reply(
        &mut app,
        Section::RingGroups,
        Fetch::List,
        to_json(&vec![CallAppRow {
            name: "vendite".into(),
            number: "800".into(),
            summary: String::new(),
        }]),
    );
    press(&mut app, KeyCode::Enter);
    let detail = |form| RingGroupDetail {
        form,
        used_by: Vec::new(),
        refused: Vec::new(),
    };
    reply(
        &mut app,
        Section::RingGroups,
        Fetch::Detail(0),
        to_json(&Some(detail(group_form()))),
    );
    let actions = press(&mut app, KeyCode::Char('n'));
    assert_eq!(
        ops(&actions),
        vec![
            Op::RingGroupGet {
                name: "vendite".into()
            },
            Op::RingGroupOptions
        ]
    );
    let mut fresh = group_form();
    fresh.external_class = "italia".into();
    fresh.members.push(RingMemberForm {
        external: true,
        number: "0331234567".into(),
    });
    reply(
        &mut app,
        Section::RingGroups,
        Fetch::DetailForm,
        to_json(&Some(detail(fresh))),
    );
    reply(
        &mut app,
        Section::RingGroups,
        Fetch::DetailForm,
        to_json(&choices()),
    );
    choose(&mut app, "members", "102");
    let Op::RingGroupSave { payload, .. } = submitted(&press(&mut app, KeyCode::Enter)) else {
        panic!("atteso ring_group_save");
    };
    let saved: RingGroupForm = serde_json::from_str(&payload).expect("modulo");
    assert_eq!(saved.external_class, "italia");
    assert_eq!(saved.members.len(), 3);
    assert!(saved.members[1].external);
}

/// Risponde alla rilettura dell'IVR e agli elenchi del modulo.
fn answer_ivr_form(app: &mut App, fresh: IvrForm) {
    reply(
        app,
        Section::Ivrs,
        Fetch::DetailForm,
        to_json(&Some(ivr_detail(fresh))),
    );
    reply(app, Section::Ivrs, Fetch::DetailForm, to_json(&choices()));
}

// --- Parcheggio, paging e filtro segretaria (Fase 2, pezzo 4) -----------------

fn lot_row() -> CallAppRow {
    CallAppRow {
        name: "principale".into(),
        number: "750".into(),
        summary: "Slot 751-753 · timeout 90 s".into(),
    }
}

fn lot_form() -> ParkingLotForm {
    ParkingLotForm {
        name: "principale".into(),
        number: "750".into(),
        first_slot: 751,
        slot_count: 3,
        timeout_s: 90,
        return_to_parker: false,
        on_timeout: destination(DestinationType::Extension, "102"),
        fallback: destination(DestinationType::Extension, "101"),
        music_class: String::new(),
        announce_slot: true,
    }
}

fn slot_row(slot: u32, state: &str, caller: Option<&str>) -> ParkingSlotRow {
    ParkingSlotRow {
        slot,
        state: state.into(),
        caller: caller.map(str::to_string),
        parked_by: caller.map(|_| "101".to_string()),
        parked_s: if caller.is_some() { 45 } else { 0 },
        remaining_s: (state == "parked").then_some(65),
    }
}

fn parked_view() -> ParkingLiveView {
    ParkingLiveView {
        timeout_s: 90,
        slots: vec![
            slot_row(751, "free", None),
            slot_row(752, "parked", Some("+39 06 \u{2022}\u{2022}\u{2022} 4321")),
            slot_row(753, "reserved", Some("102")),
        ],
    }
}

fn open_lot(app: &mut App) {
    open(app, "Parcheggio");
    reply(
        app,
        Section::Parking,
        Fetch::List,
        to_json(&vec![lot_row()]),
    );
    press(app, KeyCode::Enter);
    reply(
        app,
        Section::Parking,
        Fetch::Detail(0),
        to_json(&Some(lot_form())),
    );
    reply(
        app,
        Section::Parking,
        Fetch::More(0, 0),
        to_json(&parked_view()),
    );
}

#[test]
fn parking_list_and_live_render() {
    let mut app = writer();
    open(&mut app, "Parcheggio");
    reply(
        &mut app,
        Section::Parking,
        Fetch::List,
        to_json(&vec![lot_row()]),
    );
    let out = screen(&app);
    assert!(out.contains("principale"), "{out}");
    assert!(out.contains("Slot 751-753"), "{out}");
    press(&mut app, KeyCode::Enter);
    reply(
        &mut app,
        Section::Parking,
        Fetch::Detail(0),
        to_json(&Some(lot_form())),
    );
    // La vista dal vivo si chiede con il dettaglio e si rilegge con lui.
    reply(
        &mut app,
        Section::Parking,
        Fetch::More(0, 0),
        to_json(&parked_view()),
    );
    let out = content(&app);
    assert!(out.contains("Slot: 751-753"), "{out}");
    assert!(out.contains("Tasto BLF"), "{out}");
    // Ogni slot, liberi compresi, con lo stato e il numero da mettere sul tasto.
    for expected in ["751 Libero", "752 In attesa", "753 Prenotato"] {
        assert!(out.contains(expected), "{expected}: {out}");
    }
    // Il chiamante arriva già censurato dal server e così resta.
    assert!(out.contains("\u{2022}\u{2022}\u{2022} 4321"), "{out}");
    assert!(out.contains("1:05"), "{out}");
}

#[test]
fn parking_lot_form_checks_the_shared_ranges_and_saves() {
    let mut app = writer();
    open(&mut app, "Parcheggio");
    reply(
        &mut app,
        Section::Parking,
        Fetch::List,
        to_json(&vec![lot_row()]),
    );
    let actions = press(&mut app, KeyCode::Char('e'));
    assert_eq!(
        ops(&actions),
        vec![
            Op::ParkingLotGet {
                name: "principale".into()
            },
            Op::ParkingLotOptions
        ]
    );
    reply(
        &mut app,
        Section::Parking,
        Fetch::EditForm,
        to_json(&Some(lot_form())),
    );
    reply(
        &mut app,
        Section::Parking,
        Fetch::EditForm,
        to_json(&choices()),
    );
    assert_eq!(value(&app, "slot_count"), "3");
    assert_eq!(value(&app, "timeout_s"), "90");
    // Timeout fuori intervallo: l'errore è quello della web, sul campo.
    set_text(&mut app, "timeout_s", "5");
    assert!(press(&mut app, KeyCode::Enter).is_empty());
    assert_eq!(
        field_error(&app, "timeout_s").as_deref(),
        Some(INVALID_PARK_TIMEOUT)
    );
    set_text(&mut app, "slot_count", "101");
    assert!(press(&mut app, KeyCode::Enter).is_empty());
    assert_eq!(
        field_error(&app, "slot_count").as_deref(),
        Some(INVALID_SLOT_COUNT)
    );
    set_text(&mut app, "slot_count", "5");
    set_text(&mut app, "timeout_s", "300");
    choose(&mut app, "return_to_parker", "true");
    let Op::ParkingLotSave { creating, payload } = submitted(&press(&mut app, KeyCode::Enter))
    else {
        panic!("atteso parking_lot_save");
    };
    assert!(!creating);
    let saved: ParkingLotForm = serde_json::from_str(&payload).expect("modulo");
    assert_eq!((saved.slot_count, saved.timeout_s), (5, 300));
    assert!(saved.return_to_parker);
    assert_eq!(saved.name, "principale");
    assert_eq!(saved.first_slot, 751);
    assert_eq!(saved.fallback.number, "101");
}

#[test]
fn a_new_parking_lot_starts_from_the_domain_defaults() {
    let mut app = writer();
    open(&mut app, "Parcheggio");
    reply(
        &mut app,
        Section::Parking,
        Fetch::List,
        to_json(&Vec::<CallAppRow>::new()),
    );
    assert_eq!(
        ops(&press(&mut app, KeyCode::Char('n'))),
        vec![Op::ParkingLotOptions]
    );
    reply(
        &mut app,
        Section::Parking,
        Fetch::NewForm,
        to_json(&choices()),
    );
    assert_eq!(value(&app, "slot_count"), "10");
    assert_eq!(value(&app, "timeout_s"), "120");
    // La destinazione di riserva non offre mai un numero esterno.
    assert!(!option_keys(&app, "fallback").contains(&"external".to_string()));
    set_text(&mut app, "name", "principale");
    set_text(&mut app, "number", "750");
    set_text(&mut app, "first_slot", "751");
    choose(&mut app, "fallback", "extension");
    choose(&mut app, "fallback_target", "101");
    let Op::ParkingLotSave { creating, payload } = submitted(&press(&mut app, KeyCode::Enter))
    else {
        panic!("atteso parking_lot_save");
    };
    assert!(creating);
    let saved: ParkingLotForm = serde_json::from_str(&payload).expect("modulo");
    assert_eq!(saved.name, "principale");
    assert_eq!(
        (saved.first_slot, saved.slot_count, saved.timeout_s),
        (751, 10, 120)
    );
}

#[test]
fn deleting_a_lot_asks_first() {
    let mut app = writer();
    open_lot(&mut app);
    press(&mut app, KeyCode::Esc);
    let actions = press(&mut app, KeyCode::Char('d'));
    assert!(actions.is_empty(), "{actions:?}");
    let Some(Overlay::Confirm(_)) = app.overlays.last() else {
        panic!("attesa la conferma, ottenuto {:?}", app.overlays.last());
    };
    let out = screen(&app);
    assert!(out.contains("Eliminare il lotto principale"), "{out}");
    assert!(out.contains("Gli slot spariscono"), "{out}");
}

fn page_form() -> PageGroupForm {
    PageGroupForm {
        name: "tutti".into(),
        number: "790".into(),
        members: vec!["101".into()],
        mode: "one_way".into(),
        skip_busy: true,
        auto_answer: "auto".into(),
        max_seconds: 120,
        allowed_classes: Vec::new(),
    }
}

fn page_choices(extensions: bool) -> PageGroupChoices {
    PageGroupChoices {
        extensions: extensions.then(|| vec![option("101", "Anna"), option("102", "Bruno")]),
        classes: vec!["italia".into()],
    }
}

/// Sceglie nel campo a scelta multipla l'opzione che contiene `filter`.
fn pick(app: &mut App, field: &str, filter: &str) {
    focus(app, field);
    type_text(app, filter);
    press(app, KeyCode::Char(' '));
    for _ in 0..filter.len() {
        press(app, KeyCode::Backspace);
    }
}

#[test]
fn paging_form_edits_members() {
    let mut app = writer();
    open(&mut app, "Paging");
    reply(
        &mut app,
        Section::Paging,
        Fetch::List,
        to_json(&vec![CallAppRow {
            name: "tutti".into(),
            number: "790".into(),
            summary: "1 membro".into(),
        }]),
    );
    let actions = press(&mut app, KeyCode::Char('e'));
    assert_eq!(
        ops(&actions),
        vec![
            Op::PageGroupGet {
                name: "tutti".into()
            },
            Op::PageGroupOptions
        ]
    );
    reply(
        &mut app,
        Section::Paging,
        Fetch::EditForm,
        to_json(&Some(page_form())),
    );
    reply(
        &mut app,
        Section::Paging,
        Fetch::EditForm,
        to_json(&page_choices(true)),
    );
    assert_eq!(form_of(&app).chosen("members"), ["101"]);
    assert_eq!(value(&app, "max_seconds"), "120");
    // Senza membri la web rifiuta: lo stesso messaggio, sul campo.
    pick(&mut app, "members", "anna");
    assert!(press(&mut app, KeyCode::Enter).is_empty());
    assert_eq!(
        field_error(&app, "members").as_deref(),
        Some(INVALID_PAGE_MEMBERS)
    );
    pick(&mut app, "members", "bruno");
    pick(&mut app, "allowed_classes", "italia");
    choose(&mut app, "mode", "two_way");
    choose(&mut app, "skip_busy", "false");
    set_text(&mut app, "max_seconds", "5");
    assert!(press(&mut app, KeyCode::Enter).is_empty());
    assert_eq!(
        field_error(&app, "max_seconds").as_deref(),
        Some(INVALID_PAGE_SECONDS)
    );
    set_text(&mut app, "max_seconds", "60");
    let Op::PageGroupSave { creating, payload } = submitted(&press(&mut app, KeyCode::Enter))
    else {
        panic!("atteso page_group_save");
    };
    assert!(!creating);
    let saved: PageGroupForm = serde_json::from_str(&payload).expect("modulo");
    assert_eq!(saved.members, ["102"]);
    assert_eq!(saved.allowed_classes, ["italia"]);
    assert_eq!(saved.mode, "two_way");
    assert!(!saved.skip_busy);
    assert_eq!(saved.max_seconds, 60);
    assert_eq!(saved.name, "tutti");
}

#[test]
fn paging_members_are_typed_without_the_extension_list() {
    let mut app = writer();
    open(&mut app, "Paging");
    reply(
        &mut app,
        Section::Paging,
        Fetch::List,
        to_json(&Vec::<CallAppRow>::new()),
    );
    assert_eq!(
        ops(&press(&mut app, KeyCode::Char('n'))),
        vec![Op::PageGroupOptions]
    );
    reply(
        &mut app,
        Section::Paging,
        Fetch::NewForm,
        to_json(&page_choices(false)),
    );
    assert!(is_text(&app, "members"));
    assert_eq!(value(&app, "max_seconds"), "120");
    set_text(&mut app, "name", "tutti");
    set_text(&mut app, "number", "790");
    set_text(&mut app, "members", "101, 102,101");
    let Op::PageGroupSave { creating, payload } = submitted(&press(&mut app, KeyCode::Enter))
    else {
        panic!("atteso page_group_save");
    };
    assert!(creating);
    let saved: PageGroupForm = serde_json::from_str(&payload).expect("modulo");
    assert_eq!(saved.members, ["101", "102"]);
}

fn filter_form() -> SecretaryFilterForm {
    SecretaryFilterForm {
        secretaries: vec!["102".into()],
        strategy: "ring_all".into(),
        ring_seconds: 20,
        pass_numbers: vec!["0698765432".into(), "_0331XXXXXX".into()],
        pass_extensions: Vec::new(),
        no_answer: "ring_target".into(),
        destination: hangup(),
    }
}

/// Scorre il dettaglio fino in fondo, dove sta il filtro.
fn scroll_to_the_end(app: &mut App) {
    for _ in 0..40 {
        press(app, KeyCode::Down);
    }
}

fn open_filtered(app: &mut App, view: &SecretaryFilterView) {
    open(app, "Interni");
    let list = json!({
        "rows": [{
            "number": "101", "display_name": "Anna", "outbound_caller_id": null,
            "registration": "Registered", "active_calls": null
        }],
        "registration_available": true,
        "calls": "Hidden"
    });
    reply(app, Section::Extensions, Fetch::List, list);
    press(app, KeyCode::Enter);
    let detail = json!({
        "number": "101", "display_name": "Anna", "outbound_caller_id": null,
        "sip_username": "acme_101", "sip_server": null, "sip_port": 5060,
        "registration": "Registered", "calls": "Hidden", "active_calls": null,
        "devices": {
            "class_of_service": null, "max_devices": 1, "mobile_number": null,
            "mobile_delay": null, "mobile_unreachable": false, "hot_desk": false,
            "has_pin": false, "occupant": null, "occupant_name": null, "located_at": null
        }
    });
    reply(app, Section::Extensions, Fetch::Detail(0), detail);
    reply(
        app,
        Section::Extensions,
        Fetch::More(0, 0),
        to_json(&FollowMeView::default()),
    );
    reply(app, Section::Extensions, Fetch::More(0, 1), to_json(view));
    scroll_to_the_end(app);
}

#[test]
fn filter_form_saves() {
    let view = SecretaryFilterView {
        form: Some(filter_form()),
        active: true,
        numbers_visible: true,
    };
    let mut app = writer();
    open_filtered(&mut app, &view);
    let out = content(&app);
    assert!(out.contains("Filtro segretaria"), "{out}");
    assert!(out.contains("Stato: Attivo"), "{out}");
    assert!(out.contains("0698765432"), "{out}");
    // Attiva/disattiva è un comando a sé, come il *47 del telefono.
    assert_eq!(
        command(&press(&mut app, KeyCode::Char('w'))),
        Op::SecretaryFilterSetActive {
            number: "101".into(),
            active: false,
        }
    );
    assert_eq!(
        ops(&press(&mut app, KeyCode::Char('s'))),
        vec![Op::FollowMeOptions]
    );
    reply(
        &mut app,
        Section::Extensions,
        Fetch::DetailForm,
        to_json(&choices()),
    );
    // Le segretarie non offrono l'interno stesso.
    assert_eq!(form_of(&app).chosen("secretaries"), ["102"]);
    assert_eq!(value(&app, "ring_seconds"), "20");
    assert_eq!(value(&app, "pass_numbers"), "0698765432, _0331XXXXXX");
    set_text(&mut app, "ring_seconds", "3");
    assert!(press(&mut app, KeyCode::Enter).is_empty());
    assert_eq!(
        field_error(&app, "ring_seconds").as_deref(),
        Some(INVALID_FILTER_RING)
    );
    pick(&mut app, "secretaries", "102");
    assert!(press(&mut app, KeyCode::Enter).is_empty());
    assert_eq!(
        field_error(&app, "secretaries").as_deref(),
        Some(INVALID_SECRETARIES)
    );
    pick(&mut app, "secretaries", "bruno");
    set_text(&mut app, "ring_seconds", "30");
    choose(&mut app, "strategy", "ordered");
    set_text(&mut app, "pass_numbers", "0612345678");
    choose(&mut app, "no_answer", "destination");
    choose(&mut app, "destination", "extension");
    choose(&mut app, "destination_target", "102");
    let Op::SecretaryFilterSave { number, payload } = submitted(&press(&mut app, KeyCode::Enter))
    else {
        panic!("atteso secretary_filter_save");
    };
    assert_eq!(number, "101");
    let saved: SecretaryFilterForm = serde_json::from_str(&payload).expect("modulo");
    assert_eq!(saved.secretaries, ["102"]);
    assert_eq!(
        (saved.strategy.as_str(), saved.ring_seconds),
        ("ordered", 30)
    );
    assert_eq!(saved.pass_numbers, ["0612345678"]);
    assert_eq!(saved.no_answer, "destination");
    assert_eq!(saved.destination.number, "102");
}

#[test]
fn masked_pass_numbers_are_shown_read_only_and_kept_on_save() {
    let mut masked = filter_form();
    masked.pass_numbers = vec![
        "+39 06 \u{2022}\u{2022}\u{2022} 5432".into(),
        "pattern nascosto".into(),
    ];
    let view = SecretaryFilterView {
        form: Some(masked.clone()),
        active: false,
        numbers_visible: false,
    };
    let mut app = writer();
    open_filtered(&mut app, &view);
    let out = content(&app);
    assert!(out.contains("Non attivo"), "{out}");
    assert!(out.contains("5432"), "{out}");
    assert!(!out.contains("0698765432"), "{out}");
    assert_eq!(
        ops(&press(&mut app, KeyCode::Char('s'))),
        vec![Op::FollowMeOptions]
    );
    reply(
        &mut app,
        Section::Extensions,
        Fetch::DetailForm,
        to_json(&choices()),
    );
    // I numeri censurati non si possono modificare: nessun campo.
    assert!(form_of(&app).field("pass_numbers").is_none());
    set_text(&mut app, "ring_seconds", "25");
    let Op::SecretaryFilterSave { payload, .. } = submitted(&press(&mut app, KeyCode::Enter))
    else {
        panic!("atteso secretary_filter_save");
    };
    let saved: SecretaryFilterForm = serde_json::from_str(&payload).expect("modulo");
    assert_eq!(saved.ring_seconds, 25);
    // Il server lascia com'erano i numeri salvati: qui viaggiano come arrivati.
    assert_eq!(saved.pass_numbers, masked.pass_numbers);
}

#[test]
fn a_new_filter_starts_from_the_domain_defaults_and_can_be_removed() {
    let mut app = writer();
    open_filtered(
        &mut app,
        &SecretaryFilterView {
            form: None,
            active: false,
            numbers_visible: true,
        },
    );
    let out = content(&app);
    assert!(out.contains("Nessun filtro"), "{out}");
    // Senza filtro non c'è nulla da attivare né da togliere.
    assert!(press(&mut app, KeyCode::Char('w')).is_empty());
    assert!(press(&mut app, KeyCode::Char('k')).is_empty());
    press(&mut app, KeyCode::Char('s'));
    reply(
        &mut app,
        Section::Extensions,
        Fetch::DetailForm,
        to_json(&choices()),
    );
    assert_eq!(value(&app, "ring_seconds"), "20");
    pick(&mut app, "secretaries", "bruno");
    let Op::SecretaryFilterSave { payload, .. } = submitted(&press(&mut app, KeyCode::Enter))
    else {
        panic!("atteso secretary_filter_save");
    };
    let saved: SecretaryFilterForm = serde_json::from_str(&payload).expect("modulo");
    assert_eq!(saved.secretaries, ["102"]);
    assert_eq!(saved.no_answer, "ring_target");
    // Con il filtro, `k` chiede conferma e poi lo toglie.
    let mut app = writer();
    open_filtered(
        &mut app,
        &SecretaryFilterView {
            form: Some(filter_form()),
            active: true,
            numbers_visible: true,
        },
    );
    assert!(press(&mut app, KeyCode::Char('k')).is_empty());
    let Some(Overlay::Confirm(_)) = app.overlays.last() else {
        panic!("attesa la conferma, ottenuto {:?}", app.overlays.last());
    };
    let actions = press(&mut app, KeyCode::Enter);
    assert_eq!(
        command(&actions),
        Op::SecretaryFilterClear {
            number: "101".into()
        }
    );
}

#[test]
fn filter_read_failure_is_shown_not_loading_forever() {
    let view = SecretaryFilterView {
        form: None,
        active: false,
        numbers_visible: true,
    };
    let mut app = writer();
    open_filtered(&mut app, &view);
    // Rilettura del filtro che fallisce: nessuna vista, l'errore resta.
    app.on_reply(
        Purpose::Manage(Section::Extensions, Fetch::More(0, 1)),
        Err(ClientError::Manage(ManageError::general(
            "Asterisk non raggiungibile",
        ))),
    );
    scroll_to_the_end(&mut app);
    let out = content(&app);
    assert!(out.contains("Asterisk non raggiungibile"), "{out}");
    assert!(out.contains("Filtro segretaria"), "{out}");
    assert!(!out.contains("Lettura…"), "{out}");
}
