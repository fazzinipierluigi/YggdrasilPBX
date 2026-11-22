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
    FollowMeView, InboundFormOptions, InboundRouteInput, InboundRouteList, InboundRouteRow,
    InboundRule, InboundRulesView, IvrDetail, IvrForm, IvrOptionForm, Permissions, QueueAgentRow,
    QueueAppForm, QueueDetail, QueueLiveView, QueueRow, RefusedExit, RingGroupDetail,
    RingGroupForm, RingMemberForm, RouteTrunkState, RuleDestination, SoundRow, SoundState,
    Strategy, TrunkOption,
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
        classes: vec!["italia".into()],
    }
}

fn destination(kind: DestinationType, number: &str) -> RuleDestination {
    RuleDestination {
        kind: kind.value().to_string(),
        number: number.to_string(),
        priority: None,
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
}

// --- Menu -------------------------------------------------------------------

#[test]
fn menu_has_the_new_sections_only_with_their_permission() {
    let app = writer();
    let labels = app.menu_labels();
    for label in ["Audio", "IVR", "Ring group"] {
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
    assert!(out.contains("Follow-me"), "{out}");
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
