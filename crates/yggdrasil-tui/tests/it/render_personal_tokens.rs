//! Token personali nella TUI (Fase 4, pezzo 10): «I miei token» (elenco,
//! modulo di creazione, valore mostrato una volta, revoca) e «Token
//! personali» dell'amministratore (elenco con filtri, dettaglio, revoca).
//! Tutto a 80×24.

use std::path::PathBuf;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use serde_json::Value;

use yggdrasil_tui::ui::{
    Action, App, ConnectOutcome, Env, Fetch, FieldKind, Overlay, Purpose, Section, Submit,
};
use yggdrasil_tui::{Identity, InitSystem, LogPaths, Op, Permissions, ServiceMode};
use yggdrasil_ui::personal_tokens as texts;
use yggdrasil_ui::server::{
    AccessLevel, CreatedPersonalTokenView, MyTokensPage, PersonalTokenDetailView, PersonalTokenRow,
    PersonalTokensPage, TokenGrantChoice,
};

const VALUE: &str = "yggp_acme_0123456789abcdef_Zq8mWc4LkP2vN7xR1tB9yH3sD6fG0jK5aE8uQ2wZq8m";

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

fn to_json<T: serde::Serialize>(value: &T) -> Value {
    serde_json::to_value(value).expect("json")
}

fn row(id: &str, label: &str, status: &str, can_revoke: bool) -> PersonalTokenRow {
    PersonalTokenRow {
        id: id.to_string(),
        label: Some(label.to_string()),
        prefix: format!("yggp_acme_{id}"),
        user_id: "u1".to_string(),
        username: "mrossi".to_string(),
        display_name: "Mario Rossi".to_string(),
        grants_label: "Tutti i miei permessi".to_string(),
        me_access: true,
        expires_at: 1_800_000_000,
        last_used_at: None,
        status: status.to_string(),
        can_revoke,
    }
}

fn mine(can_create: bool) -> MyTokensPage {
    MyTokensPage {
        items: vec![
            row("0123456789abcdef", "cron", "active", true),
            row("fedcba9876543210", "vecchio", "revoked", true),
        ],
        next_after: None,
        can_create,
        choices: vec![
            TokenGrantChoice {
                module: "Cdr".to_string(),
                label: "CDR".to_string(),
                max_level: "Lettura".to_string(),
            },
            TokenGrantChoice {
                module: "Extensions".to_string(),
                label: "Interni".to_string(),
                max_level: "Scrittura".to_string(),
            },
        ],
    }
}

fn detail(status: &str, can_revoke: bool) -> PersonalTokenDetailView {
    PersonalTokenDetailView {
        row: row("0123456789abcdef", "cron", status, can_revoke),
        usable: status == "active",
        unusable_reason: (status != "active").then(|| "revoked".to_string()),
        permissions: vec![("CDR".to_string(), "Lettura".to_string())],
    }
}

fn reply(app: &mut App, section: Section, fetch: Fetch, value: Value) -> Vec<Action> {
    app.on_reply(Purpose::Manage(section, fetch), Ok(value))
}

/// `MyTokens` per ogni utente del tenant (anche senza permessi), dopo le
/// applicazioni e prima del cambio password; `PersonalTokens` solo con
/// `Users: Elenco`; nessuna delle due per la piattaforma e per chi deve
/// cambiare la password.
#[test]
fn menu_has_token_sections() {
    let nothing = tenant(Permissions::default());
    assert_eq!(
        nothing.menu_labels(),
        vec![texts::PAGE_TITLE_MINE, "Cambia password"]
    );
    let lister = tenant(Permissions {
        users: AccessLevel::Elenco,
        ..Permissions::default()
    });
    assert_eq!(
        lister.menu_labels(),
        vec![
            "Utenti",
            "Ruoli",
            texts::PAGE_TITLE_ADMIN,
            texts::PAGE_TITLE_MINE,
            "Cambia password"
        ]
    );
    let apps = tenant(Permissions {
        users: AccessLevel::Elenco,
        applications: AccessLevel::Elenco,
        ..Permissions::default()
    });
    let labels = apps.menu_labels();
    let at = |name: &str| labels.iter().position(|l| *l == name).unwrap();
    assert!(at("Applicazioni") < at(texts::PAGE_TITLE_ADMIN));
    assert!(at(texts::PAGE_TITLE_MINE) < at("Cambia password"));
    // Senza `Users: Elenco` solo le «mie».
    let others = tenant(Permissions {
        users: AccessLevel::Nessuno,
        applications: AccessLevel::Scrittura,
        ..Permissions::default()
    });
    assert!(!others.menu_labels().contains(&texts::PAGE_TITLE_ADMIN));
    assert!(others.menu_labels().contains(&texts::PAGE_TITLE_MINE));
    // Password temporanea: solo il cambio.
    let mut temporary = App::new(env());
    temporary.start();
    temporary.on_connect(ConnectOutcome::Connected(ServiceMode::Normal));
    temporary.on_login(Ok(Identity::Tenant {
        must_change_password: true,
        tenant: "acme".into(),
        username: "mario".into(),
        permissions: Permissions::all(AccessLevel::Scrittura),
    }));
    assert_eq!(temporary.menu_labels(), vec!["Cambia password"]);
    // La piattaforma non ha token personali.
    let mut platform = App::new(env());
    platform.start();
    platform.on_connect(ConnectOutcome::Connected(ServiceMode::Normal));
    platform.on_login(Ok(Identity::Platform {
        username: "root".into(),
    }));
    assert!(!platform.menu_labels().contains(&texts::PAGE_TITLE_MINE));
    assert!(!platform.menu_labels().contains(&texts::PAGE_TITLE_ADMIN));
}

#[test]
fn my_tokens_list_shows_prefix_and_status_without_value() {
    let mut app = tenant(Permissions::default());
    let actions = open(&mut app, texts::PAGE_TITLE_MINE);
    assert!(
        actions.iter().any(|a| matches!(
            a,
            Action::Call { purpose: Purpose::Manage(Section::MyTokens, Fetch::List),
                op: Op::MyTokensList { after } } if after.is_empty()
        )),
        "{actions:?}"
    );
    reply(
        &mut app,
        Section::MyTokens,
        Fetch::List,
        to_json(&mine(true)),
    );
    let out = screen(&app);
    assert!(out.contains("cron"), "{out}");
    assert!(out.contains("yggp_acme_0123456789abcdef"), "{out}");
    assert!(out.contains("Attivo"), "{out}");
    assert!(out.contains("Revocato"), "{out}");
    assert!(!out.contains("Zq8mWc4"), "{out}");
    let keys = out.lines().last().unwrap_or_default().to_string();
    assert!(keys.contains("n nuovo"), "{keys}");
    assert!(keys.contains("d revoca"), "{keys}");
    assert!(!keys.contains("e modifica"), "{keys}");
}

#[test]
fn my_tokens_empty_state_and_missing_permission() {
    let mut app = tenant(Permissions::default());
    open(&mut app, texts::PAGE_TITLE_MINE);
    let empty = MyTokensPage {
        items: Vec::new(),
        ..mine(false)
    };
    reply(&mut app, Section::MyTokens, Fetch::List, to_json(&empty));
    let out = screen(&app);
    assert!(out.contains(texts::NO_TOKENS), "{out}");
    // Senza `PersonalTokens: Scrittura` il tasto `n` non c'è né agisce.
    let keys = screen(&app).lines().last().unwrap_or_default().to_string();
    assert!(!keys.contains("n nuovo"), "{keys}");
    let actions = press(&mut app, KeyCode::Char('n'));
    assert!(actions.is_empty(), "{actions:?}");
    assert!(app.overlays.is_empty());
}

#[test]
fn creation_form_has_label_expiry_all_permissions_editor_and_me_access() {
    let mut app = tenant(Permissions::default());
    open(&mut app, texts::PAGE_TITLE_MINE);
    reply(
        &mut app,
        Section::MyTokens,
        Fetch::List,
        to_json(&mine(true)),
    );
    press(&mut app, KeyCode::Char('n'));
    reply(
        &mut app,
        Section::MyTokens,
        Fetch::NewForm,
        to_json(&mine(true)),
    );
    let Some(Overlay::Form(overlay)) = app.overlays.last() else {
        panic!("modulo atteso: {:?}", app.overlays);
    };
    let form = &overlay.form;
    for (name, label) in [
        ("label", texts::FIELD_LABEL),
        ("days", texts::FIELD_EXPIRY),
        ("all", texts::FIELD_ALL_PERMISSIONS),
        ("me_access", texts::FIELD_ME_ACCESS),
    ] {
        let field = form.field(name).unwrap_or_else(|| panic!("campo {name}"));
        assert_eq!(field.label, label);
    }
    // Scadenza fra le cinque scelte, 90 giorni predefiniti.
    let FieldKind::Select(options) = &form.field("days").unwrap().kind else {
        panic!("scelta attesa");
    };
    let days: Vec<&str> = options.iter().map(|(value, _)| value.as_str()).collect();
    assert_eq!(days, ["7", "30", "90", "180", "365"]);
    assert_eq!(form.value("days"), "90");
    // Tutti i permessi e accesso ai miei dati accesi di partenza.
    assert_eq!(form.value("all"), "true");
    assert_eq!(form.value("me_access"), "true");
    // Editor: un campo per modulo, fino al livello massimo.
    let FieldKind::Select(levels) = &form.field("g00").unwrap().kind else {
        panic!("scelta attesa");
    };
    let names: Vec<&str> = levels.iter().map(|(value, _)| value.as_str()).collect();
    assert_eq!(names, ["Nessuno", "Elenco", "Lettura"]);
    assert!(matches!(overlay.submit, Submit::PersonalToken(_)));
    let out = screen(&app);
    assert!(out.contains(texts::NEW_TOKEN), "{out}");
}

#[test]
fn creation_sends_the_form_and_shows_the_value_once() {
    let mut app = tenant(Permissions::default());
    open(&mut app, texts::PAGE_TITLE_MINE);
    reply(
        &mut app,
        Section::MyTokens,
        Fetch::List,
        to_json(&mine(true)),
    );
    press(&mut app, KeyCode::Char('n'));
    reply(
        &mut app,
        Section::MyTokens,
        Fetch::NewForm,
        to_json(&mine(true)),
    );
    type_text(&mut app, "ufficio");
    let actions = press(&mut app, KeyCode::Enter);
    let [Action::Call { purpose, op }] = actions.as_slice() else {
        panic!("invio atteso: {actions:?}");
    };
    assert_eq!(*purpose, Purpose::Submit);
    let Op::MyTokenCreate { input } = op else {
        panic!("{op:?}");
    };
    assert_eq!(input.label, "ufficio");
    assert_eq!(input.days, 90);
    assert!(input.all_permissions);
    assert!(input.me_access);
    let created = CreatedPersonalTokenView {
        token: row("0123456789abcdef", "ufficio", "active", true),
        value: VALUE.to_string(),
    };
    app.on_reply(Purpose::Submit, Ok(to_json(&created)));
    let out = screen(&app);
    assert!(out.contains(VALUE), "{out}");
    assert!(out.contains(texts::TOKEN_COPY_NOW), "{out}");
    // Altri tasti non lo chiudono.
    press(&mut app, KeyCode::Char('x'));
    assert!(screen(&app).contains(VALUE));
    press(&mut app, KeyCode::Enter);
    assert!(app.overlays.is_empty());
    assert!(!screen(&app).contains(VALUE));
    assert!(!format!("{:?}", app.overlays).contains("Zq8mWc4"));
}

#[test]
fn creation_with_the_editor_sends_only_chosen_levels() {
    let mut app = tenant(Permissions::default());
    open(&mut app, texts::PAGE_TITLE_MINE);
    reply(
        &mut app,
        Section::MyTokens,
        Fetch::List,
        to_json(&mine(true)),
    );
    press(&mut app, KeyCode::Char('n'));
    reply(
        &mut app,
        Section::MyTokens,
        Fetch::NewForm,
        to_json(&mine(true)),
    );
    let Some(Overlay::Form(overlay)) = app.overlays.last_mut() else {
        panic!("modulo atteso");
    };
    overlay.form.field_mut("all").unwrap().value = "false".to_string();
    overlay.form.field_mut("me_access").unwrap().value = "false".to_string();
    overlay.form.field_mut("days").unwrap().value = "30".to_string();
    overlay.form.field_mut("g00").unwrap().value = "Lettura".to_string();
    let actions = press(&mut app, KeyCode::Enter);
    let [
        Action::Call {
            op: Op::MyTokenCreate { input },
            ..
        },
    ] = actions.as_slice()
    else {
        panic!("invio atteso: {actions:?}");
    };
    assert!(!input.all_permissions);
    assert!(!input.me_access);
    assert_eq!(input.days, 30);
    assert_eq!(
        input.grants,
        vec![("Cdr".to_string(), "Lettura".to_string())]
    );
}

#[test]
fn my_token_revoke_asks_confirmation_and_only_for_active_ones() {
    let mut app = tenant(Permissions::default());
    open(&mut app, texts::PAGE_TITLE_MINE);
    reply(
        &mut app,
        Section::MyTokens,
        Fetch::List,
        to_json(&mine(true)),
    );
    let actions = press(&mut app, KeyCode::Char('d'));
    assert!(matches!(
        actions.as_slice(),
        [Action::Call { purpose: Purpose::Manage(Section::MyTokens, Fetch::Blockers),
            op: Op::MyTokenGet { id } }] if id == "0123456789abcdef"
    ));
    reply(
        &mut app,
        Section::MyTokens,
        Fetch::Blockers,
        to_json(&detail("active", true)),
    );
    let out = screen(&app);
    assert!(out.contains("yggp_acme_0123456789abcdef"), "{out}");
    assert!(out.contains("smette di funzionare"), "{out}");
    let actions = press(&mut app, KeyCode::Enter);
    assert!(
        matches!(
            actions.as_slice(),
            [Action::Call { op: Op::MyTokenRevoke { id }, .. }] if id == "0123456789abcdef"
        ),
        "{actions:?}"
    );
    // Già revocato: solo un avviso.
    let mut app = tenant(Permissions::default());
    open(&mut app, texts::PAGE_TITLE_MINE);
    reply(
        &mut app,
        Section::MyTokens,
        Fetch::List,
        to_json(&mine(true)),
    );
    press(&mut app, KeyCode::Char('d'));
    reply(
        &mut app,
        Section::MyTokens,
        Fetch::Blockers,
        to_json(&detail("revoked", true)),
    );
    let actions = press(&mut app, KeyCode::Enter);
    assert!(actions.is_empty(), "{actions:?}");
}

#[test]
fn my_token_detail_shows_effective_permissions() {
    let mut app = tenant(Permissions::default());
    open(&mut app, texts::PAGE_TITLE_MINE);
    reply(
        &mut app,
        Section::MyTokens,
        Fetch::List,
        to_json(&mine(true)),
    );
    press(&mut app, KeyCode::Enter);
    reply(
        &mut app,
        Section::MyTokens,
        Fetch::Detail(0),
        to_json(&detail("active", true)),
    );
    let out = screen(&app);
    assert!(out.contains(texts::DETAIL_USABLE), "{out}");
    assert!(out.contains("CDR"), "{out}");
    assert!(out.contains("Lettura"), "{out}");
    assert!(!out.contains("Zq8mWc4"), "{out}");
}

fn admin_page() -> PersonalTokensPage {
    PersonalTokensPage {
        items: vec![
            row("0123456789abcdef", "cron", "active", true),
            PersonalTokenRow {
                username: "lbianchi".to_string(),
                display_name: "Luisa Bianchi".to_string(),
                ..row("1111111111111111", "backup", "expired", false)
            },
        ],
        next_after: Some("cursore".to_string()),
        users: vec![("u1".to_string(), "Mario Rossi (mrossi)".to_string())],
    }
}

#[test]
fn admin_list_filters_and_detail() {
    let mut app = tenant(Permissions {
        users: AccessLevel::Scrittura,
        ..Permissions::default()
    });
    open(&mut app, texts::PAGE_TITLE_ADMIN);
    reply(
        &mut app,
        Section::PersonalTokens,
        Fetch::List,
        to_json(&admin_page()),
    );
    let out = screen(&app);
    assert!(out.contains("mrossi"), "{out}");
    assert!(out.contains("lbianchi"), "{out}");
    assert!(out.contains("Scaduto"), "{out}");
    let keys = out.lines().last().unwrap_or_default().to_string();
    assert!(keys.contains("d revoca"), "{keys}");
    assert!(!keys.contains("n nuovo"), "{keys}");
    // Il filtro per utente e per stato è la ricerca.
    press(&mut app, KeyCode::Char('/'));
    type_text(&mut app, "lbianchi");
    let out = screen(&app);
    assert!(!out.contains("mrossi"), "{out}");
    assert!(out.contains("backup"), "{out}");
    press(&mut app, KeyCode::Esc);
    press(&mut app, KeyCode::Char('/'));
    type_text(&mut app, "attivo");
    let out = screen(&app);
    assert!(out.contains("cron"), "{out}");
    assert!(!out.contains("backup"), "{out}");
    press(&mut app, KeyCode::Esc);
    // Dettaglio e revoca di un token altrui.
    press(&mut app, KeyCode::Enter);
    reply(
        &mut app,
        Section::PersonalTokens,
        Fetch::Detail(0),
        to_json(&detail("active", true)),
    );
    let out = screen(&app);
    assert!(out.contains("mrossi"), "{out}");
    assert!(out.contains(texts::DETAIL_USABLE), "{out}");
    press(&mut app, KeyCode::Esc);
    let actions = press(&mut app, KeyCode::Char('d'));
    assert!(matches!(
        actions.as_slice(),
        [Action::Call {
            op: Op::PersonalTokenGet { .. },
            ..
        }]
    ));
    reply(
        &mut app,
        Section::PersonalTokens,
        Fetch::Blockers,
        to_json(&detail("active", true)),
    );
    assert!(screen(&app).contains("smette di funzionare"));
    let actions = press(&mut app, KeyCode::Enter);
    assert!(matches!(
        actions.as_slice(),
        [Action::Call { op: Op::PersonalTokenRevoke { id }, .. }] if id == "0123456789abcdef"
    ));
}

#[test]
fn admin_cannot_revoke_above_own_levels_and_reads_only_with_elenco() {
    let mut app = tenant(Permissions {
        users: AccessLevel::Scrittura,
        ..Permissions::default()
    });
    open(&mut app, texts::PAGE_TITLE_ADMIN);
    reply(
        &mut app,
        Section::PersonalTokens,
        Fetch::List,
        to_json(&admin_page()),
    );
    press(&mut app, KeyCode::Char('d'));
    reply(
        &mut app,
        Section::PersonalTokens,
        Fetch::Blockers,
        to_json(&detail("active", false)),
    );
    let out = screen(&app);
    assert!(out.contains("permessi più alti"), "{out}");
    let actions = press(&mut app, KeyCode::Enter);
    assert!(actions.is_empty(), "{actions:?}");
    // Solo `Elenco`: niente dettaglio né revoca.
    let mut app = tenant(Permissions {
        users: AccessLevel::Elenco,
        ..Permissions::default()
    });
    open(&mut app, texts::PAGE_TITLE_ADMIN);
    reply(
        &mut app,
        Section::PersonalTokens,
        Fetch::List,
        to_json(&admin_page()),
    );
    let keys = screen(&app).lines().last().unwrap_or_default().to_string();
    assert!(!keys.contains("Invio apri"), "{keys}");
    assert!(!keys.contains("d revoca"), "{keys}");
}

fn tick(app: &mut App) -> Vec<Action> {
    app.on_tick(std::time::Instant::now())
}

fn list_ops(actions: &[Action]) -> Vec<Op> {
    actions
        .iter()
        .filter_map(|action| match action {
            Action::Call {
                purpose: Purpose::Manage(_, Fetch::List),
                op,
            } => Some(op.clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn admin_list_loads_more_pages_with_the_cursor() {
    let mut app = tenant(Permissions::all(AccessLevel::Scrittura));
    open(&mut app, texts::PAGE_TITLE_ADMIN);
    reply(
        &mut app,
        Section::PersonalTokens,
        Fetch::List,
        to_json(&admin_page()),
    );
    let keys = screen(&app).lines().last().unwrap_or_default().to_string();
    assert!(keys.contains("m altri"), "{keys}");
    press(&mut app, KeyCode::Char('m'));
    let ops = list_ops(&tick(&mut app));
    assert_eq!(
        ops,
        vec![Op::PersonalTokensList {
            user_id: String::new(),
            status: String::new(),
            after: "cursore".to_string(),
        }]
    );
    // Seconda pagina senza altre: `m` non fa niente, `p` torna alla prima.
    let last = PersonalTokensPage {
        next_after: None,
        ..admin_page()
    };
    reply(
        &mut app,
        Section::PersonalTokens,
        Fetch::List,
        to_json(&last),
    );
    press(&mut app, KeyCode::Char('m'));
    assert!(list_ops(&tick(&mut app)).is_empty());
    press(&mut app, KeyCode::Char('p'));
    let ops = list_ops(&tick(&mut app));
    assert!(matches!(
        ops.as_slice(),
        [Op::PersonalTokensList { after, .. }] if after.is_empty()
    ));
}

#[test]
fn admin_filters_by_user_and_status_go_to_the_server() {
    let mut app = tenant(Permissions::all(AccessLevel::Scrittura));
    open(&mut app, texts::PAGE_TITLE_ADMIN);
    reply(
        &mut app,
        Section::PersonalTokens,
        Fetch::List,
        to_json(&admin_page()),
    );
    let keys = screen(&app).lines().last().unwrap_or_default().to_string();
    assert!(
        keys.contains("u utente") && keys.contains("s stato"),
        "{keys}"
    );
    press(&mut app, KeyCode::Char('u'));
    let out = screen(&app);
    assert!(out.contains("Mario Rossi (mrossi)"), "{out}");
    assert_eq!(
        list_ops(&tick(&mut app)),
        vec![Op::PersonalTokensList {
            user_id: "u1".to_string(),
            status: String::new(),
            after: String::new(),
        }]
    );
    reply(
        &mut app,
        Section::PersonalTokens,
        Fetch::List,
        to_json(&admin_page()),
    );
    press(&mut app, KeyCode::Char('s'));
    assert_eq!(
        list_ops(&tick(&mut app)),
        vec![Op::PersonalTokensList {
            user_id: "u1".to_string(),
            status: "active".to_string(),
            after: String::new(),
        }]
    );
    // Un filtro nuovo riparte dalla prima pagina.
    reply(
        &mut app,
        Section::PersonalTokens,
        Fetch::List,
        to_json(&admin_page()),
    );
    press(&mut app, KeyCode::Char('m'));
    tick(&mut app);
    reply(
        &mut app,
        Section::PersonalTokens,
        Fetch::List,
        to_json(&admin_page()),
    );
    press(&mut app, KeyCode::Char('s'));
    let ops = list_ops(&tick(&mut app));
    assert!(matches!(
        ops.as_slice(),
        [Op::PersonalTokensList { status, after, .. }] if status == "expired" && after.is_empty()
    ));
}

#[test]
fn my_tokens_load_more_with_the_cursor() {
    let mut app = tenant(Permissions::default());
    open(&mut app, texts::PAGE_TITLE_MINE);
    let page = MyTokensPage {
        next_after: Some("c2".to_string()),
        ..mine(true)
    };
    reply(&mut app, Section::MyTokens, Fetch::List, to_json(&page));
    press(&mut app, KeyCode::Char('m'));
    assert_eq!(
        list_ops(&tick(&mut app)),
        vec![Op::MyTokensList {
            after: "c2".to_string()
        }]
    );
}

#[test]
fn all_permissions_sends_no_grants() {
    let mut app = tenant(Permissions::default());
    open(&mut app, texts::PAGE_TITLE_MINE);
    reply(
        &mut app,
        Section::MyTokens,
        Fetch::List,
        to_json(&mine(true)),
    );
    press(&mut app, KeyCode::Char('n'));
    reply(
        &mut app,
        Section::MyTokens,
        Fetch::NewForm,
        to_json(&mine(true)),
    );
    let Some(Overlay::Form(overlay)) = app.overlays.last_mut() else {
        panic!("modulo atteso");
    };
    overlay.form.field_mut("g00").unwrap().value = "Lettura".to_string();
    let actions = press(&mut app, KeyCode::Enter);
    let [
        Action::Call {
            op: Op::MyTokenCreate { input },
            ..
        },
    ] = actions.as_slice()
    else {
        panic!("invio atteso: {actions:?}");
    };
    assert!(input.all_permissions);
    assert!(input.grants.is_empty(), "{:?}", input.grants);
}
