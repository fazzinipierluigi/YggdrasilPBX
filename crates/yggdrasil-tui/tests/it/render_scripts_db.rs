//! TUI: permessi di database degli script e scheda della piattaforma (Task 12
//! del piano, spec dei database §27): campo «Database» nel modulo dei
//! permessi (righe nome, segreto, host), schemi dei motori nella rete,
//! permessi e problemi `db_*` nella scheda, operazioni `db` nel dettaglio di
//! un'esecuzione e scheda «Database degli script» della Sicurezza della
//! piattaforma, subito dopo i webhook (P12). Il valore di un segreto non
//! arriva mai alla TUI: i moduli portano solo nomi e identificatori.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use serde_json::Value;

use crate::common::{draw, env, open, ops, press, screen, to_json, type_text};
use yggdrasil_tui::ui::{
    Action, App, ConnectOutcome, Fetch, Form, Overlay, Purpose, Section, security::SecurityTab,
};
use yggdrasil_tui::{Identity, Op, Permissions, ServiceMode};
use yggdrasil_ui::scripts as texts;
use yggdrasil_ui::server::{
    AccessLevel, RunDetailView, RunsPage, ScriptEditorView, ScriptRow, ScriptsPage, SecretChoice,
};
use yggdrasil_ui::webhooks as webhook_texts;
use yggdrasil_wire::actuators::{ScriptDbRow, ScriptRunRow};
use yggdrasil_wire::scripts::{
    CredentialGrant, CredentialMode, DatabaseGrant, NetworkGrant, SandboxView, Scheme,
    ScriptDetail, ScriptLimitsView,
};
use yggdrasil_wire::security::ScriptDbNetworkRow;

const CODE: &str = "function main(vars) {\n  return db.query(\"crm\", \"SELECT 1\");\n}";

fn tenant(permissions: Permissions) -> App {
    let mut app = App::new(env(false));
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

fn writer() -> Permissions {
    Permissions {
        scripts: AccessLevel::Scrittura,
        ..Permissions::default()
    }
}

fn sandbox() -> SandboxView {
    SandboxView {
        available: true,
        landlock_abi: Some(4),
        reason: None,
        checked_at: None,
        limits: ScriptLimitsView::default(),
    }
}

fn row() -> ScriptRow {
    ScriptRow {
        id: "s1".to_string(),
        name: "anagrafe".to_string(),
        description: "Legge il cliente dal CRM".to_string(),
        language: yggdrasil_wire::scripts::Language::Javascript,
        revision: 2,
        network_count: 2,
        credential_count: 1,
        exec_count: 0,
        database_count: 1,
        used_by_count: 0,
    }
}

fn page() -> ScriptsPage {
    ScriptsPage {
        items: vec![row()],
        next_after: None,
        can_write: true,
        sandbox: sandbox(),
    }
}

fn database() -> DatabaseGrant {
    DatabaseGrant {
        name: "crm".to_string(),
        secret_id: "v2".to_string(),
        hosts: vec!["db.example.com".to_string()],
    }
}

fn detail(problems: Vec<String>) -> ScriptDetail {
    ScriptDetail {
        id: "s1".to_string(),
        name: "anagrafe".to_string(),
        description: "Legge il cliente dal CRM".to_string(),
        language: Default::default(),
        code: CODE.to_string(),
        code_sha256: "ab".repeat(32),
        revision: 2,
        network: vec![
            NetworkGrant {
                host: "crm.example.com".to_string(),
                scheme: Scheme::Https,
                port: None,
            },
            NetworkGrant {
                host: "db.example.com".to_string(),
                scheme: Scheme::Postgres,
                port: Some(5432),
            },
        ],
        credentials: vec![CredentialGrant {
            name: "api".to_string(),
            secret_id: "v1".to_string(),
            mode: CredentialMode::Bearer,
            hosts: vec!["crm.example.com".to_string()],
        }],
        exec: Vec::new(),
        databases: vec![database()],
        used_by: Vec::new(),
        problems,
        created_at: None,
        updated_at: None,
        updated_by: None,
    }
}

fn secrets() -> Vec<SecretChoice> {
    vec![
        SecretChoice {
            id: "v1".to_string(),
            name: "crm_token".to_string(),
            kind: "token".to_string(),
        },
        SecretChoice {
            id: "v2".to_string(),
            name: "crm_db".to_string(),
            kind: "database".to_string(),
        },
        SecretChoice {
            id: "v3".to_string(),
            name: "magazzino_db".to_string(),
            kind: "database".to_string(),
        },
    ]
}

fn view(can_use_secrets: bool, problems: Vec<String>) -> ScriptEditorView {
    ScriptEditorView {
        detail: Some(detail(problems)),
        can_write: true,
        can_use_secrets,
        secrets: Some(secrets()),
        sandbox: sandbox(),
    }
}

fn reply(app: &mut App, fetch: Fetch, value: Value) -> Vec<Action> {
    app.on_reply(Purpose::Manage(Section::Scripts, fetch), Ok(value))
}

/// La scheda dello script `anagrafe` aperta.
fn detail_open(problems: Vec<String>) -> App {
    let mut app = tenant(writer());
    open(&mut app, Section::Scripts.label());
    reply(&mut app, Fetch::List, to_json(&page()));
    let actions = press(&mut app, KeyCode::Enter);
    assert!(
        ops(&actions).contains(&Op::ScriptGet { id: "s1".into() }),
        "{actions:?}"
    );
    reply(&mut app, Fetch::Detail(0), to_json(&view(true, problems)));
    app
}

/// Il modulo di modifica, con o senza `Vault: Scrittura`.
fn edit_open(can_use_secrets: bool) -> App {
    let mut app = detail_open(Vec::new());
    press(&mut app, KeyCode::Char('e'));
    reply(
        &mut app,
        Fetch::EditForm,
        to_json(&view(can_use_secrets, Vec::new())),
    );
    app
}

fn form_of(app: &App) -> &Form {
    match app.overlays.last() {
        Some(Overlay::Form(overlay)) => &overlay.form,
        other => panic!("atteso un modulo, ottenuto {other:?}"),
    }
}

fn intro_of(app: &App) -> Vec<String> {
    match app.overlays.last() {
        Some(Overlay::Form(overlay)) => overlay.intro.clone(),
        other => panic!("atteso un modulo, ottenuto {other:?}"),
    }
}

fn set_value(app: &mut App, field: &str, value: &str) {
    match app.overlays.last_mut() {
        Some(Overlay::Form(overlay)) => {
            overlay
                .form
                .field_mut(field)
                .unwrap_or_else(|| panic!("manca il campo {field}"))
                .value = value.to_string();
        }
        other => panic!("atteso un modulo, ottenuto {other:?}"),
    }
}

fn save(app: &mut App) -> Vec<Action> {
    app.handle_key(KeyEvent::new(KeyCode::Char('s'), KeyModifiers::CONTROL))
}

fn only_op(actions: &[Action]) -> Op {
    match ops(actions).as_slice() {
        [op] => op.clone(),
        other => panic!("atteso un solo comando, ottenuto {other:?}"),
    }
}

// --------------------------------------------------------------- test ----

/// Il campo «Database» del modulo: una riga per permesso (nome, segreto
/// del portafoglio per nome, host separati da virgole), solo con `Vault:
/// Scrittura`; in sola lettura senza, con gli host citati bloccati.
#[test]
fn tui_scripts_db_section() {
    // Modifica con `Vault: Scrittura`: il campo c'è, con il nome del
    // segreto, e i segreti di tipo Database nel suggerimento.
    let mut app = edit_open(true);
    let field = form_of(&app).field("databases").expect("campo Database");
    assert_eq!(field.value, "crm crm_db db.example.com");
    let hint = field.hint.clone().unwrap_or_default();
    assert!(
        hint.contains("crm_db") && hint.contains("magazzino_db"),
        "{hint}"
    );
    assert!(!hint.contains("crm_token"), "{hint}");
    assert!(hint.contains(texts::REPLICA_SET_HINT), "{hint}");
    // Non toccato: la modifica rimanda i permessi com'erano.
    let Op::ScriptUpdate { patch, .. } = only_op(&save(&mut app)) else {
        panic!("modifica attesa");
    };
    assert_eq!(patch.databases, Some(vec![database()]));

    // Un permesso in più, con il segreto scritto per identificatore e due
    // host.
    let mut app = edit_open(true);
    set_value(
        &mut app,
        "network",
        "https crm.example.com\npostgres db.example.com 5432\nmongodb m1.example.com\nmongodb m2.example.com",
    );
    set_value(
        &mut app,
        "databases",
        "crm crm_db db.example.com\nmagazzino v3 m1.example.com, m2.example.com",
    );
    let Op::ScriptUpdate { patch, .. } = only_op(&save(&mut app)) else {
        panic!("modifica attesa");
    };
    assert_eq!(
        patch.databases,
        Some(vec![
            database(),
            DatabaseGrant {
                name: "magazzino".to_string(),
                secret_id: "v3".to_string(),
                hosts: vec!["m1.example.com".to_string(), "m2.example.com".to_string()],
            },
        ])
    );

    // Una riga senza segreto: errore sul campo, nessun invio.
    let mut app = edit_open(true);
    set_value(&mut app, "databases", "crm");
    assert!(ops(&save(&mut app)).is_empty());
    let error = form_of(&app).field("databases").unwrap().error.clone();
    assert!(
        error.as_deref().is_some_and(|e| e.starts_with("Riga 1")),
        "{error:?}"
    );

    // Il servizio rifiuta una riga: l'errore torna sul campo «Database».
    set_value(&mut app, "databases", "crm crm_db altro.example.com");
    let actions = save(&mut app);
    assert_eq!(ops(&actions).len(), 1);
    app.on_reply(
        Purpose::Submit,
        Ok(serde_json::json!({
            "id": null,
            "rows": [{"path": "databases.0.hosts", "message": "un host della stringa di connessione non è fra gli host del permesso"}],
            "code_error": null
        })),
    );
    let error = form_of(&app).field("databases").unwrap().error.clone();
    assert!(
        error
            .as_deref()
            .is_some_and(|e| e.contains("Database, riga 1 (hosts)")),
        "{error:?}"
    );

    // Senza `Vault: Scrittura`: nessun campo, i permessi in sola lettura
    // con la nota, e l'host citato da un database non si toglie.
    let mut app = edit_open(false);
    assert!(form_of(&app).field("databases").is_none());
    let intro = intro_of(&app);
    assert!(
        intro.iter().any(|line| line == texts::DATABASES_READ_ONLY),
        "{intro:?}"
    );
    assert!(
        intro
            .iter()
            .any(|line| line.contains("crm: segreto crm_db, host db.example.com")),
        "{intro:?}"
    );
    set_value(&mut app, "network", "https crm.example.com");
    assert!(ops(&save(&mut app)).is_empty());
    assert_eq!(
        form_of(&app).field("network").unwrap().error.as_deref(),
        Some(texts::VAULT_WRITE_REQUIRED)
    );
    // Con l'host al suo posto la modifica parte, senza i database.
    set_value(
        &mut app,
        "network",
        "https crm.example.com\npostgres db.example.com 5432\nhttps erp.example.com",
    );
    let Op::ScriptUpdate { patch, .. } = only_op(&save(&mut app)) else {
        panic!("modifica attesa");
    };
    assert_eq!(patch.databases, None);
    assert_eq!(patch.credentials, None);

    // Script nuovo: il campo c'è e la creazione porta i permessi.
    let mut app = tenant(writer());
    open(&mut app, Section::Scripts.label());
    reply(&mut app, Fetch::List, to_json(&page()));
    let actions = press(&mut app, KeyCode::Char('n'));
    assert!(
        ops(&actions).contains(&Op::ScriptGet { id: "new".into() }),
        "{actions:?}"
    );
    let mut fresh = view(true, Vec::new());
    fresh.detail = None;
    reply(&mut app, Fetch::NewForm, to_json(&fresh));
    assert_eq!(form_of(&app).value("databases"), "");
    set_value(&mut app, "name", "nuovo");
    set_value(&mut app, "network", "mysql db.example.com");
    set_value(&mut app, "databases", "anagrafe crm_db db.example.com");
    let Op::ScriptCreate { input } = only_op(&save(&mut app)) else {
        panic!("creazione attesa");
    };
    assert_eq!(
        input.databases,
        vec![DatabaseGrant {
            name: "anagrafe".to_string(),
            secret_id: "v2".to_string(),
            hosts: vec!["db.example.com".to_string()],
        }]
    );
    assert_eq!(input.network[0].scheme, Scheme::Mysql);
}

/// Gli schemi dei motori nella rete: si scrivono (anche con i nomi lunghi
/// `postgresql`, `mariadb`, `sqlserver`), si rileggono com'erano e il
/// suggerimento li elenca con le porte proposte.
#[test]
fn tui_db_schemes_in_network() {
    let mut app = edit_open(true);
    let field = form_of(&app).field("network").expect("campo Rete");
    assert_eq!(
        field.value,
        "https crm.example.com\npostgres db.example.com 5432"
    );
    let hint = field.hint.clone().unwrap_or_default();
    for scheme in ["postgres", "mysql", "mssql", "mongodb"] {
        assert!(hint.contains(scheme), "{scheme}: {hint}");
    }
    assert!(hint.contains(texts::FIELD_PORT_HINT), "{hint}");
    // Non toccata: la rete resta com'era, schema e porta compresi.
    let Op::ScriptUpdate { patch, .. } = only_op(&save(&mut app)) else {
        panic!("modifica attesa");
    };
    assert_eq!(patch.network, Some(detail(Vec::new()).network));

    let mut app = edit_open(true);
    set_value(
        &mut app,
        "network",
        "postgresql pg.example.com\nmariadb my.example.com 3307\nsqlserver ms.example.com\nmongodb mo.example.com 27018\nMSSQL ms2.example.com",
    );
    set_value(&mut app, "databases", "");
    let Op::ScriptUpdate { patch, .. } = only_op(&save(&mut app)) else {
        panic!("modifica attesa");
    };
    let network = patch.network.expect("rete");
    let schemes: Vec<(Scheme, Option<u16>)> = network.iter().map(|g| (g.scheme, g.port)).collect();
    assert_eq!(
        schemes,
        vec![
            (Scheme::Postgres, None),
            (Scheme::Mysql, Some(3307)),
            (Scheme::Mssql, None),
            (Scheme::Mongodb, Some(27018)),
            (Scheme::Mssql, None),
        ]
    );
    // Uno schema ignoto: errore sulla riga, nessun invio.
    let mut app = edit_open(true);
    set_value(&mut app, "network", "redis cache.example.com");
    assert!(ops(&save(&mut app)).is_empty());
    let error = form_of(&app).field("network").unwrap().error.clone();
    assert!(
        error
            .as_deref()
            .is_some_and(|e| e.starts_with("Riga 1") && e.contains("mongodb")),
        "{error:?}"
    );

    // L'elenco conta i database.
    let mut app = tenant(writer());
    open(&mut app, Section::Scripts.label());
    reply(&mut app, Fetch::List, to_json(&page()));
    let out = draw(&app, 140, 24);
    assert!(out.contains("DB 1"), "{out}");
}

/// L'elenco sta in 80 colonne anche con i permessi più larghi: «Usato da»
/// resta visibile, intero.
#[test]
fn tui_scripts_list_fits_80_columns() {
    let mut wide = row();
    wide.name = "un_nome_di_script_molto_lungo".to_string();
    wide.network_count = 10;
    wide.credential_count = 10;
    wide.database_count = 4;
    wide.used_by_count = 12;
    let mut list = page();
    list.items = vec![wide];
    let mut app = tenant(writer());
    open(&mut app, Section::Scripts.label());
    reply(&mut app, Fetch::List, to_json(&list));
    let out = draw(&app, 80, 24);
    assert!(out.contains(texts::COL_USED_BY), "{out}");
    assert!(out.contains(&texts::used_by_badge(12)), "{out}");
    assert!(out.contains("DB 4"), "{out}");
}

/// La scheda: i permessi di database (nome, segreto per nome, host) e i
/// problemi `db_*` sotto la sezione, oltre all'elenco generale. Nessun
/// valore di segreto.
#[test]
fn tui_db_problems_in_detail() {
    let app = detail_open(vec![
        "db_secret_missing:crm".to_string(),
        "db_host_not_granted:crm".to_string(),
        "secret_missing:api".to_string(),
    ]);
    let out = draw(&app, 160, 90);
    assert!(out.contains(texts::DATABASES_TITLE), "{out}");
    assert!(
        out.contains("crm: segreto crm_db, host db.example.com"),
        "{out}"
    );
    assert!(out.contains("postgres db.example.com 5432"), "{out}");
    assert!(out.contains(texts::DATABASE_PROBLEMS_TITLE), "{out}");
    let missing = texts::problem_label("db_secret_missing:crm");
    let not_granted = texts::problem_label("db_host_not_granted:crm");
    // Ogni problema `db_*` compare due volte: nell'elenco generale e nella
    // sezione dei database; quello della credenziale una volta sola.
    let head = |text: &str| text.chars().take(60).collect::<String>();
    assert_eq!(out.matches(&head(&missing)).count(), 2, "{out}");
    assert_eq!(out.matches(&head(&not_granted)).count(), 2, "{out}");
    let credential = texts::problem_label("secret_missing:api");
    assert_eq!(out.matches(&head(&credential)).count(), 1, "{out}");
    assert!(!out.contains("postgres://"), "{out}");

    // Senza permessi di database la sezione lo dice.
    let mut app = tenant(writer());
    open(&mut app, Section::Scripts.label());
    reply(&mut app, Fetch::List, to_json(&page()));
    press(&mut app, KeyCode::Enter);
    let mut bare = view(true, Vec::new());
    if let Some(detail) = bare.detail.as_mut() {
        detail.databases.clear();
    }
    reply(&mut app, Fetch::Detail(0), to_json(&bare));
    let out = draw(&app, 160, 90);
    assert!(out.contains(texts::NO_DATABASES), "{out}");
}

fn db_ops(personal_data: bool) -> Vec<ScriptDbRow> {
    let shown = |value: &str| personal_data.then(|| value.to_string());
    vec![
        ScriptDbRow {
            grant: "crm".to_string(),
            engine: "postgres".to_string(),
            op: "query".to_string(),
            verb: "SELECT".to_string(),
            sha: "0123456789ab".to_string(),
            sql: shown("SELECT nome FROM clienti WHERE id = $1"),
            params: 1,
            rows: Some(3),
            affected: None,
            count: None,
            truncated: false,
            bytes: 120,
            duration_ms: 12,
            error: None,
            message: None,
        },
        ScriptDbRow {
            grant: "crm".to_string(),
            engine: "postgres".to_string(),
            op: "execute".to_string(),
            verb: "UPDATE".to_string(),
            sha: "ba9876543210".to_string(),
            sql: shown("UPDATE clienti SET scaduto = true"),
            params: 0,
            rows: None,
            affected: None,
            count: None,
            truncated: false,
            bytes: 0,
            duration_ms: 7,
            error: Some("database".to_string()),
            message: shown("relazione clienti inesistente"),
        },
    ]
}

/// Il dettaglio di un'esecuzione con le operazioni `db` di uno script,
/// aperto dalla scheda di un attuatore.
fn run_screen(personal_data: bool, width: u16) -> String {
    use crate::render_actuators::{detail_open, run_detail, run_row, sample_steps};
    let mut app = detail_open(AccessLevel::Lettura, sample_steps());
    let actions = press(&mut app, KeyCode::Char('r'));
    let [
        Action::Call {
            purpose: Purpose::Actuator(call),
            ..
        },
    ] = actions.as_slice()
    else {
        panic!("{actions:?}");
    };
    app.on_reply(
        Purpose::Actuator(*call),
        Ok(to_json(&RunsPage {
            items: vec![run_row("r1", "failed")],
            next_after: None,
            personal_data,
        })),
    );
    let actions = press(&mut app, KeyCode::Enter);
    let [
        Action::Call {
            purpose: Purpose::Actuator(call),
            ..
        },
    ] = actions.as_slice()
    else {
        panic!("{actions:?}");
    };
    let mut run = run_detail(personal_data);
    run.steps[0].script = Some(ScriptRunRow {
        id: "s1".into(),
        name: "anagrafe".into(),
        revision: 2,
        language: "javascript".into(),
        sha: "abcdef012345".into(),
        http: Vec::new(),
        logs: None,
        error: None,
        db: db_ops(personal_data),
    });
    app.on_reply(
        Purpose::Actuator(*call),
        Ok(to_json(&RunDetailView { run, personal_data })),
    );
    draw(&app, width, 60)
}

/// Le operazioni `db` nel dettaglio: permesso e motore, operazione e verbo,
/// esito senza valori, durata; testo SQL e messaggio solo con
/// `PersonalData: Lettura`, altrimenti la nota.
#[test]
fn tui_run_detail_shows_db_ops() {
    let out = run_screen(false, 160);
    assert!(out.contains(texts::RUN_DB), "{out}");
    assert!(
        out.contains("crm (PostgreSQL) · query SELECT · 3 righe, 120 byte · 12 ms"),
        "{out}"
    );
    assert!(
        out.contains("crm (PostgreSQL) · execute UPDATE · errore database · 7 ms"),
        "{out}"
    );
    assert!(out.contains(&texts::RUN_DB_HIDDEN[..40]), "{out}");
    assert!(!out.contains("SELECT nome FROM clienti"), "{out}");

    let out = run_screen(true, 160);
    assert!(
        out.contains("SELECT nome FROM clienti WHERE id = $1"),
        "{out}"
    );
    assert!(out.contains("relazione clienti inesistente"), "{out}");
    assert!(!out.contains(&texts::RUN_DB_HIDDEN[..40]), "{out}");

    // A 80 colonne la riga va a capo ma resta leggibile.
    let out = run_screen(false, 80);
    assert!(out.contains("crm (PostgreSQL) · query SELECT"), "{out}");
}

fn platform() -> App {
    let mut app = App::new(env(true));
    app.start();
    app.on_connect(ConnectOutcome::Connected(ServiceMode::Normal));
    app.on_login(Ok(Identity::Platform {
        username: "admin".into(),
    }));
    app
}

fn open_security(app: &mut App) {
    let index = app
        .menu_labels()
        .iter()
        .position(|label| *label == "Sicurezza")
        .expect("voce nel menu");
    for _ in 0..index {
        press(app, KeyCode::Down);
    }
    press(app, KeyCode::Enter);
    press(app, KeyCode::Tab);
}

fn db_networks() -> Vec<ScriptDbNetworkRow> {
    vec![
        ScriptDbNetworkRow {
            network: "10.20.0.0/24".into(),
            ports: vec![5432, 1433],
            tenants: None,
        },
        ScriptDbNetworkRow {
            network: "127.0.0.1/32".into(),
            ports: vec![3306],
            tenants: Some(vec!["acme".into(), "beta".into()]),
        },
    ]
}

/// La scheda «Database degli script» subito dopo i webhook: elenco di rete,
/// porte e tenant; «Ammetti» con la conferma che ripete rete e porte;
/// «Togli» con la sua conferma. L'elenco si sostituisce intero.
#[test]
fn tui_platform_script_db_tab() {
    let mut app = platform();
    open_security(&mut app);
    // Dopo «Webhook» (5), la sesta scheda: «Database», breve come
    // «Webhook» perché la barra stia in 80 colonne.
    press(&mut app, KeyCode::Char('5'));
    let actions = press(&mut app, KeyCode::Right);
    assert!(actions.is_empty());
    let actions = app.on_tick(std::time::Instant::now() + std::time::Duration::from_secs(60));
    assert!(
        ops(&actions).contains(&Op::ScriptDbNetworksGet),
        "{actions:?}"
    );
    let out = screen(&app);
    assert!(out.contains(" Webhook   Database "), "{out}");
    app.on_reply(
        Purpose::Security(SecurityTab::ScriptDbNetworks),
        Ok(to_json(&db_networks())),
    );
    let out = draw(&app, 120, 30);
    assert!(out.contains(webhook_texts::DB_NETWORKS_TITLE), "{out}");
    assert!(out.contains("10.20.0.0/24"), "{out}");
    assert!(out.contains("5432, 1433"), "{out}");
    assert!(out.contains("127.0.0.1/32"), "{out}");
    assert!(out.contains("acme, beta"), "{out}");
    assert!(out.contains(webhook_texts::COL_PORTS), "{out}");

    // Porte non valide: errore sul campo, nessuna chiamata.
    press(&mut app, KeyCode::Char('n'));
    type_text(&mut app, "10.30.0.0/24");
    press(&mut app, KeyCode::Tab);
    type_text(&mut app, "5432, abc");
    assert!(press(&mut app, KeyCode::Enter).is_empty());
    let out = draw(&app, 120, 30);
    assert!(out.contains("vuole da 1 a 10 porte"), "{out}");
    match app.overlays.last_mut() {
        Some(Overlay::Form(overlay)) => {
            overlay.form.field_mut("ports").expect("porte").value = "5432".to_string();
            overlay.form.field_mut("tenants").expect("tenant").value = "acme".to_string();
        }
        other => panic!("atteso un modulo, ottenuto {other:?}"),
    }
    // Ammetti: prima la conferma con rete e porte, poi l'elenco intero.
    assert!(press(&mut app, KeyCode::Enter).is_empty());
    let out = draw(&app, 120, 30);
    assert!(
        out.contains(&webhook_texts::db_network_confirm_title(
            "10.30.0.0/24",
            &[5432]
        )),
        "{out}"
    );
    assert!(
        out.contains(&format!("{}: acme", webhook_texts::COL_TENANTS)),
        "{out}"
    );
    let actions = press(&mut app, KeyCode::Enter);
    let Op::ScriptDbNetworksSet { networks: sent } = only_op(&actions) else {
        panic!("sostituzione dell'elenco attesa");
    };
    assert_eq!(sent.len(), 3);
    assert_eq!(sent[..2], db_networks()[..]);
    assert_eq!(
        sent[2],
        ScriptDbNetworkRow {
            network: "10.30.0.0/24".into(),
            ports: vec![5432],
            tenants: Some(vec!["acme".into()]),
        }
    );

    // Togli: la conferma ripete rete e porte, poi l'elenco senza la voce.
    app.on_reply(Purpose::Submit, Ok(to_json(&sent)));
    app.on_reply(
        Purpose::Security(SecurityTab::ScriptDbNetworks),
        Ok(to_json(&db_networks())),
    );
    press(&mut app, KeyCode::Char('x'));
    let out = draw(&app, 120, 30);
    assert!(
        out.contains(&webhook_texts::db_network_remove_title(
            "10.20.0.0/24",
            &[5432, 1433]
        )),
        "{out}"
    );
    let actions = press(&mut app, KeyCode::Enter);
    let Op::ScriptDbNetworksSet { networks: left } = only_op(&actions) else {
        panic!("sostituzione dell'elenco attesa");
    };
    assert_eq!(left, db_networks()[1..]);

    // Il tasto 6 apre la scheda direttamente.
    let mut app = platform();
    open_security(&mut app);
    press(&mut app, KeyCode::Char('6'));
    app.on_reply(
        Purpose::Security(SecurityTab::ScriptDbNetworks),
        Ok(to_json(&Vec::<ScriptDbNetworkRow>::new())),
    );
    let out = draw(&app, 120, 30);
    assert!(out.contains(webhook_texts::NO_DB_NETWORKS), "{out}");
}
