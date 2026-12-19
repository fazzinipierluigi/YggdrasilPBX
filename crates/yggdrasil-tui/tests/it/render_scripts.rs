//! Script nella TUI (Fase 5, pezzo 4a, spec degli script §24): voce
//! «Script» subito dopo gli instradamenti dinamici, elenco, scheda (codice in
//! sola lettura che scorre, permessi, `used_by`, `problems`), creazione e
//! modifica col campo multilinea del codice, credenziali in sola lettura
//! senza `Vault: Scrittura`, riquadro dell'isolamento non disponibile, passo
//! `script` nell'editor ad albero comune (mai `on_error: []` per «nessun
//! gestore») ed etichetta del portafoglio.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use serde_json::Value;

use crate::common::{draw, env, open, ops, press, to_json, type_text};
use yggdrasil_tui::ui::flow_steps::RowKind;
use yggdrasil_tui::ui::{
    Action, App, ConnectOutcome, Fetch, Field, Form, FormEvent, Overlay, Purpose, Section,
};
use yggdrasil_tui::{Identity, Op, Permissions, ServiceMode};
use yggdrasil_ui::scripts as texts;
use yggdrasil_ui::server::{
    AccessLevel, DestinationChoices, DynamicRouteDetail, DynamicRouteEditorView, ScriptCheck,
    ScriptEditorView, ScriptRow, ScriptSaved, ScriptsPage, SecretChoice,
};
use yggdrasil_wire::actuators::FlowLimits;
use yggdrasil_wire::destination::{Destination, DestinationKind};
use yggdrasil_wire::flow::{ScriptDestination, ScriptStep, Step};
use yggdrasil_wire::scripts::{
    ArgRule, CredentialGrant, CredentialMode, ExecGrant, ExecGrantView, GrantStatus, NetworkGrant,
    SandboxView, Scheme, ScriptDetail, ScriptLimitsView,
};

const CODE: &str = "function main(vars) {\n  return { vars: { moroso: \"no\" } };\n}";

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

fn level(level: AccessLevel) -> Permissions {
    Permissions {
        scripts: level,
        ..Permissions::default()
    }
}

fn sandbox(available: bool) -> SandboxView {
    SandboxView {
        available,
        landlock_abi: available.then_some(4),
        reason: (!available).then(|| "Landlock non attivo nel kernel".to_string()),
        checked_at: None,
        limits: ScriptLimitsView::default(),
    }
}

fn row() -> ScriptRow {
    ScriptRow {
        id: "s1".to_string(),
        name: "crm_moroso".to_string(),
        description: "Chiede al CRM se il chiamante è moroso".to_string(),
        language: yggdrasil_wire::scripts::Language::Javascript,
        revision: 3,
        network_count: 2,
        credential_count: 1,
        exec_count: 0,
        database_count: 0,
        used_by_count: 1,
    }
}

fn page(available: bool) -> ScriptsPage {
    ScriptsPage {
        items: vec![row()],
        next_after: None,
        can_write: true,
        sandbox: sandbox(available),
    }
}

fn detail() -> ScriptDetail {
    ScriptDetail {
        id: "s1".to_string(),
        name: "crm_moroso".to_string(),
        description: "Chiede al CRM se il chiamante è moroso".to_string(),
        language: Default::default(),
        code: CODE.to_string(),
        code_sha256: "ab".repeat(32),
        revision: 3,
        network: vec![
            NetworkGrant {
                host: "crm.example.com".to_string(),
                scheme: Scheme::Https,
                port: Some(443),
            },
            NetworkGrant {
                host: "192.168.10.5".to_string(),
                scheme: Scheme::Http,
                port: Some(8080),
            },
        ],
        credentials: vec![CredentialGrant {
            name: "crm".to_string(),
            secret_id: "v1".to_string(),
            mode: CredentialMode::Bearer,
            hosts: vec!["crm.example.com".to_string()],
        }],
        exec: Vec::new(),
        databases: Vec::new(),
        used_by: vec!["dynamic_route moroso".to_string()],
        problems: vec!["secret_missing:erp".to_string()],
        created_at: None,
        updated_at: None,
        updated_by: None,
    }
}

fn view(can_use_secrets: bool, available: bool) -> ScriptEditorView {
    ScriptEditorView {
        detail: Some(detail()),
        can_write: true,
        can_use_secrets,
        secrets: Some(vec![SecretChoice {
            id: "v1".to_string(),
            name: "crm_token".to_string(),
            kind: "token".to_string(),
        }]),
        sandbox: sandbox(available),
    }
}

fn reply(app: &mut App, fetch: Fetch, value: Value) -> Vec<Action> {
    app.on_reply(Purpose::Manage(Section::Scripts, fetch), Ok(value))
}

/// La scheda dello script `crm_moroso` aperta.
fn detail_open(permissions: Permissions, available: bool) -> App {
    let mut app = tenant(permissions);
    open(&mut app, Section::Scripts.label());
    reply(&mut app, Fetch::List, to_json(&page(available)));
    let actions = press(&mut app, KeyCode::Enter);
    assert!(
        ops(&actions).contains(&Op::ScriptGet { id: "s1".into() }),
        "{actions:?}"
    );
    reply(&mut app, Fetch::Detail(0), to_json(&view(true, available)));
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

fn ctrl(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::CONTROL)
}

fn key(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

fn render_form(form: &Form, width: u16, height: u16) -> String {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).expect("terminale");
    terminal
        .draw(|frame| form.render(frame, frame.area()))
        .expect("disegno");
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

// --------------------------------------------------------------- test ----

/// La voce sta subito dopo «Instradamenti dinamici», solo con `Scripts:
/// Elenco`.
#[test]
fn scripts_menu_entry_follows_dynamic_routes() {
    let app = tenant(Permissions {
        dynamic_routes: AccessLevel::Elenco,
        scripts: AccessLevel::Elenco,
        ..Permissions::default()
    });
    let labels = app.menu_labels();
    let routes = labels
        .iter()
        .position(|label| *label == Section::DynamicRoutes.label())
        .expect("instradamenti");
    assert_eq!(
        labels.get(routes + 1),
        Some(&Section::Scripts.label()),
        "{labels:?}"
    );
    assert_eq!(Section::Scripts.label(), texts::TITLE);
    let app = tenant(Permissions {
        dynamic_routes: AccessLevel::Elenco,
        ..Permissions::default()
    });
    assert!(!app.menu_labels().contains(&Section::Scripts.label()));
}

/// Il campo multilinea: `Invio` va a capo, le frecce muovono il cursore
/// fra le righe, la finestra di `rows` righe segue il cursore, `Ctrl+S`
/// invia ed `Esc` esce; `Tab` porta al campo dopo.
#[test]
fn multiline_field_edits_and_scrolls() {
    let mut form = Form::new(
        "Prova",
        vec![
            Field::multiline("code", "Codice", 3).with_value("a\nb\nc\nd\ne"),
            Field::text("name", "Nome"),
        ],
    );
    form.focus("code");
    assert!(form.editing_text());
    // Invio non invia: va a capo dove sta il cursore (in cima).
    assert_eq!(form.handle_key(key(KeyCode::Enter)), FormEvent::None);
    assert_eq!(form.value("code"), "\na\nb\nc\nd\ne");
    for c in "xy".chars() {
        form.handle_key(key(KeyCode::Char(c)));
    }
    assert_eq!(form.value("code"), "\nxya\nb\nc\nd\ne");
    assert!(form.is_dirty());
    // `q` è una lettera, ↓ resta nel campo.
    form.handle_key(key(KeyCode::Char('q')));
    assert_eq!(form.value("code"), "\nxyqa\nb\nc\nd\ne");
    let out = render_form(&form, 60, 8);
    assert!(out.contains("2 │ xyq"), "{out}");
    for _ in 0..4 {
        assert_eq!(form.handle_key(key(KeyCode::Down)), FormEvent::None);
    }
    assert_eq!(form.focused(), Some("code"));
    // In fondo: la finestra è scesa, la prima riga non si vede più.
    let out = render_form(&form, 60, 8);
    assert!(out.contains("6 │ e"), "{out}");
    assert!(!out.contains("xyq"), "{out}");
    // Fine riga, poi un carattere: va sull'ultima riga.
    form.handle_key(key(KeyCode::End));
    form.handle_key(key(KeyCode::Char('!')));
    assert!(
        form.value("code").ends_with("\ne!"),
        "{}",
        form.value("code")
    );
    // Backspace a inizio riga unisce le righe.
    form.handle_key(key(KeyCode::Home));
    form.handle_key(key(KeyCode::Backspace));
    assert!(
        form.value("code").ends_with("\nde!"),
        "{}",
        form.value("code")
    );
    // Su fino in cima: la finestra risale.
    for _ in 0..6 {
        form.handle_key(key(KeyCode::Up));
    }
    let out = render_form(&form, 60, 8);
    assert!(out.contains("2 │ xyq"), "{out}");
    // Una riga lunga resta su una riga sola (scorre di lato col cursore).
    form.handle_key(key(KeyCode::Down));
    for c in std::iter::repeat_n('z', 120) {
        form.handle_key(key(KeyCode::Char(c)));
    }
    let out = render_form(&form, 60, 8);
    assert_eq!(
        out.lines().filter(|line| line.contains("zzz")).count(),
        1,
        "{out}"
    );
    assert!(out.contains("zzz▏"), "{out}");
    // Ctrl+S invia, Esc esce, Tab porta al nome.
    assert_eq!(form.handle_key(ctrl(KeyCode::Char('s'))), FormEvent::Submit);
    assert_eq!(form.handle_key(key(KeyCode::Tab)), FormEvent::None);
    assert_eq!(form.focused(), Some("name"));
    form.focus("code");
    assert_eq!(form.handle_key(key(KeyCode::Esc)), FormEvent::Cancel);
    // Un valore cambiato da fuori non lascia il cursore oltre la fine.
    form.field_mut("code").unwrap().value = "é".to_string();
    form.handle_key(key(KeyCode::Char('x')));
    form.handle_key(key(KeyCode::Backspace));
    form.handle_key(key(KeyCode::Left));
    form.handle_key(key(KeyCode::Right));
    assert!(form.value("code").contains('é'), "{}", form.value("code"));
}

/// Elenco, scheda e moduli dicono che gli script non possono girare quando
/// l'isolamento non c'è; la scheda mostra il codice, i permessi, chi lo usa
/// e le segnalazioni in italiano.
#[test]
fn script_editor_shows_sandbox_notice() {
    let mut app = tenant(level(AccessLevel::Scrittura));
    open(&mut app, Section::Scripts.label());
    reply(&mut app, Fetch::List, to_json(&page(false)));
    let out = draw(&app, 120, 40);
    assert!(out.contains(texts::SANDBOX_TITLE), "{out}");
    assert!(out.contains("crm_moroso"), "{out}");
    assert!(out.contains(&texts::used_by_badge(1)), "{out}");
    // Con l'isolamento l'avviso non c'è.
    reply(&mut app, Fetch::List, to_json(&page(true)));
    assert!(!draw(&app, 120, 40).contains(texts::SANDBOX_TITLE));
    reply(&mut app, Fetch::List, to_json(&page(false)));

    press(&mut app, KeyCode::Enter);
    reply(&mut app, Fetch::Detail(0), to_json(&view(true, false)));
    let out = draw(&app, 140, 70);
    assert!(out.contains(texts::SANDBOX_TITLE), "{out}");
    assert!(out.contains("Landlock non attivo nel kernel"), "{out}");
    assert!(out.contains("https crm.example.com 443"), "{out}");
    assert!(out.contains("Instradamento dinamico moroso"), "{out}");
    assert!(
        out.contains("La credenziale «erp» non c'è più nel portafoglio"),
        "{out}"
    );
    assert!(out.contains("crm_token"), "{out}");
    assert!(out.contains("function main(vars) {"), "{out}");
    assert!(out.contains(texts::NO_PROGRAMS), "{out}");

    // Nuovo script: l'avviso sta sopra i campi.
    press(&mut app, KeyCode::Esc);
    let actions = press(&mut app, KeyCode::Char('n'));
    assert!(
        ops(&actions).contains(&Op::ScriptGet { id: "new".into() }),
        "{actions:?}"
    );
    let mut new_view = view(true, false);
    new_view.detail = None;
    reply(&mut app, Fetch::NewForm, to_json(&new_view));
    assert!(
        intro_of(&app)
            .iter()
            .any(|line| line == texts::SANDBOX_TITLE),
        "{:?}",
        intro_of(&app)
    );
    let out = draw(&app, 120, 50);
    assert!(out.contains(texts::SANDBOX_TITLE), "{out}");
    // Nome e codice, poi l'invio con Ctrl+S dal codice.
    type_text(&mut app, "nuovo");
    set_value(&mut app, "code", "function main() {}");
    set_value(
        &mut app,
        "network",
        "https crm.example.com\nhttp 10.0.0.5 8080",
    );
    set_value(
        &mut app,
        "credentials",
        "crm crm_token header:X-Api-Key crm.example.com",
    );
    let actions = app.handle_key(ctrl(KeyCode::Char('s')));
    let [
        Action::Call {
            purpose: Purpose::Submit,
            op: Op::ScriptCreate { input },
        },
    ] = actions.as_slice()
    else {
        panic!("{actions:?}");
    };
    assert_eq!(input.name, "nuovo");
    assert_eq!(input.code, "function main() {}");
    assert_eq!(
        input.network,
        vec![
            NetworkGrant {
                host: "crm.example.com".to_string(),
                scheme: Scheme::Https,
                port: None,
            },
            NetworkGrant {
                host: "10.0.0.5".to_string(),
                scheme: Scheme::Http,
                port: Some(8080),
            },
        ]
    );
    assert_eq!(
        input.credentials,
        vec![CredentialGrant {
            name: "crm".to_string(),
            secret_id: "v1".to_string(),
            mode: CredentialMode::Header {
                header_name: "X-Api-Key".to_string()
            },
            hosts: vec!["crm.example.com".to_string()],
        }]
    );
    assert!(input.exec.is_empty());
    // Errore di sintassi come dato: il modulo resta aperto col testo.
    app.on_reply(
        Purpose::Submit,
        Ok(to_json(&ScriptSaved {
            id: None,
            rows: Vec::new(),
            code_error: Some("riga 1, colonna 9: errore di sintassi.".to_string()),
        })),
    );
    let code = form_of(&app).field("code").unwrap();
    assert_eq!(
        code.error.as_deref(),
        Some("riga 1, colonna 9: errore di sintassi.")
    );
    assert_eq!(form_of(&app).focused(), Some("code"));
    // Salvato: il modulo si chiude.
    app.handle_key(ctrl(KeyCode::Char('s')));
    app.on_reply(
        Purpose::Submit,
        Ok(to_json(&ScriptSaved {
            id: Some("s2".to_string()),
            rows: Vec::new(),
            code_error: None,
        })),
    );
    assert!(app.overlays.is_empty(), "{:?}", app.overlays);
}

/// Senza `Vault: Scrittura` le credenziali si vedono soltanto: niente
/// campo, una nota, e un host citato da una credenziale non si toglie né
/// cambia; la modifica non manda le credenziali.
#[test]
fn credentials_read_only_without_vault_write() {
    let mut app = detail_open(level(AccessLevel::Scrittura), true);
    let actions = press(&mut app, KeyCode::Char('e'));
    assert!(
        ops(&actions).contains(&Op::ScriptGet { id: "s1".into() }),
        "{actions:?}"
    );
    reply(&mut app, Fetch::EditForm, to_json(&view(false, true)));
    assert!(form_of(&app).field("credentials").is_none());
    assert!(
        intro_of(&app)
            .iter()
            .any(|line| line == texts::CREDENTIALS_READ_ONLY),
        "{:?}",
        intro_of(&app)
    );
    let out = draw(&app, 120, 60);
    assert!(
        out.contains("crm crm_token bearer crm.example.com"),
        "{out}"
    );
    assert_eq!(
        form_of(&app).value("network"),
        "https crm.example.com 443\nhttp 192.168.10.5 8080"
    );
    // Togliere (o cambiare) l'host citato: rifiutato qui, niente invio.
    set_value(&mut app, "network", "http 192.168.10.5 8080");
    let actions = app.handle_key(ctrl(KeyCode::Char('s')));
    assert!(ops(&actions).is_empty(), "{actions:?}");
    assert_eq!(
        form_of(&app).field("network").unwrap().error.as_deref(),
        Some(texts::VAULT_WRITE_REQUIRED)
    );
    set_value(
        &mut app,
        "network",
        "http crm.example.com 443\nhttp 192.168.10.5 8080",
    );
    let actions = app.handle_key(ctrl(KeyCode::Char('s')));
    assert!(ops(&actions).is_empty(), "{actions:?}");
    // Un host nuovo sì: la modifica parte senza credenziali.
    set_value(
        &mut app,
        "network",
        "https crm.example.com 443\nhttp 192.168.10.5 8080\nhttps erp.example.com",
    );
    let actions = app.handle_key(ctrl(KeyCode::Char('s')));
    let [
        Action::Call {
            op: Op::ScriptUpdate { id, patch },
            ..
        },
    ] = actions.as_slice()
    else {
        panic!("{actions:?}");
    };
    assert_eq!(id, "s1");
    assert_eq!(patch.credentials, None);
    assert_eq!(patch.exec, None);
    assert_eq!(patch.network.as_ref().map(Vec::len), Some(3));
    assert_eq!(patch.code.as_deref(), Some(CODE));

    // Con `Vault: Scrittura` il campo c'è e la modifica le manda.
    let mut app = detail_open(level(AccessLevel::Scrittura), true);
    press(&mut app, KeyCode::Char('e'));
    reply(&mut app, Fetch::EditForm, to_json(&view(true, true)));
    assert_eq!(
        form_of(&app).value("credentials"),
        "crm crm_token bearer crm.example.com"
    );
    let actions = app.handle_key(ctrl(KeyCode::Char('s')));
    let [
        Action::Call {
            op: Op::ScriptUpdate { patch, .. },
            ..
        },
    ] = actions.as_slice()
    else {
        panic!("{actions:?}");
    };
    assert_eq!(patch.credentials, Some(detail().credentials));
}

fn programs() -> Vec<ExecGrantView> {
    vec![
        ExecGrantView {
            request: ExecGrant {
                name: "cancello".to_string(),
                path: "/usr/local/bin/apri-varco".to_string(),
                args: vec![
                    ArgRule::Literal("--varco".to_string()),
                    ArgRule::Pattern("[0-9]+ x".to_string()),
                ],
                read_paths: vec!["/etc/varco.conf".to_string()],
                reason: "apre il varco del cortile".to_string(),
            },
            status: GrantStatus::Pending,
            note: None,
        },
        ExecGrantView {
            request: ExecGrant {
                name: "luce".to_string(),
                path: "/usr/bin/luce".to_string(),
                args: Vec::new(),
                read_paths: Vec::new(),
                reason: "accende la luce".to_string(),
            },
            status: GrantStatus::Refused,
            note: Some("serve un programma firmato".to_string()),
        },
    ]
}

fn view_with_programs() -> ScriptEditorView {
    let mut view = view(true, true);
    if let Some(detail) = view.detail.as_mut() {
        detail.exec = programs();
    }
    view
}

const PROGRAM_ROWS: &str = "nome cancello\npercorso /usr/local/bin/apri-varco\nargomento testo --varco\nargomento regola [0-9]+ x\nlettura /etc/varco.conf\nmotivo apre il varco del cortile\n\nnome luce\npercorso /usr/bin/luce\nmotivo accende la luce";

/// Le richieste di programmi sono righe modificabili: la scheda le mostra con
/// stato e nota della piattaforma, il modulo le scrive a blocchi e le rimanda
/// solo se cambiano.
#[test]
fn program_rows_edit() {
    let mut app = detail_open(level(AccessLevel::Scrittura), true);
    reply(&mut app, Fetch::Detail(0), to_json(&view_with_programs()));
    let out = draw(&app, 140, 90);
    assert!(out.contains("cancello"), "{out}");
    assert!(
        out.contains("/usr/local/bin/apri-varco «--varco» /[0-9]+ x/"),
        "{out}"
    );
    assert!(
        out.contains(texts::grant_status_label(GrantStatus::Pending)),
        "{out}"
    );
    assert!(
        out.contains(texts::grant_status_label(GrantStatus::Refused)),
        "{out}"
    );
    assert!(out.contains("serve un programma firmato"), "{out}");
    assert!(out.contains("apre il varco del cortile"), "{out}");

    press(&mut app, KeyCode::Char('e'));
    reply(&mut app, Fetch::EditForm, to_json(&view_with_programs()));
    assert_eq!(form_of(&app).value("exec"), PROGRAM_ROWS);
    // Invariate: la modifica non le manda.
    let actions = app.handle_key(ctrl(KeyCode::Char('s')));
    let [
        Action::Call {
            op: Op::ScriptUpdate { patch, .. },
            ..
        },
    ] = actions.as_slice()
    else {
        panic!("{actions:?}");
    };
    assert_eq!(patch.exec, None);
    // Cambiate: la lista intera.
    app.on_reply(
        Purpose::Submit,
        Ok(to_json(&ScriptSaved {
            id: None,
            rows: Vec::new(),
            code_error: Some("riga 1, colonna 1: errore di sintassi.".to_string()),
        })),
    );
    set_value(
        &mut app,
        "exec",
        "nome cancello\npercorso /usr/bin/true\nargomento testo\nlettura /etc/a\nlettura /etc/b\nmotivo prova",
    );
    let actions = app.handle_key(ctrl(KeyCode::Char('s')));
    let [
        Action::Call {
            op: Op::ScriptUpdate { patch, .. },
            ..
        },
    ] = actions.as_slice()
    else {
        panic!("{actions:?}");
    };
    assert_eq!(
        patch.exec,
        Some(vec![ExecGrant {
            name: "cancello".to_string(),
            path: "/usr/bin/true".to_string(),
            args: vec![ArgRule::Literal(String::new())],
            read_paths: vec!["/etc/a".to_string(), "/etc/b".to_string()],
            reason: "prova".to_string(),
        }])
    );
    // Una riga che non si legge: errore sul campo, niente invio.
    app.on_reply(
        Purpose::Submit,
        Ok(to_json(&ScriptSaved {
            id: None,
            rows: Vec::new(),
            code_error: Some("riga 1, colonna 1: errore di sintassi.".to_string()),
        })),
    );
    set_value(&mut app, "exec", "nome cancello\nargomento forse x");
    let actions = app.handle_key(ctrl(KeyCode::Char('s')));
    assert!(ops(&actions).is_empty(), "{actions:?}");
    let error = form_of(&app).field("exec").unwrap().error.clone();
    assert!(
        error
            .as_deref()
            .is_some_and(|text| text.starts_with("Programma 1, riga 2")),
        "{error:?}"
    );
}

/// `v` verifica il codice salvato: esito in un avviso.
#[test]
fn check_key_verifies_the_saved_code() {
    let mut app = detail_open(level(AccessLevel::Scrittura), true);
    let actions = press(&mut app, KeyCode::Char('v'));
    assert!(
        ops(&actions).contains(&Op::ScriptCheck {
            code: CODE.into(),
            language: Default::default()
        }),
        "{actions:?}"
    );
    reply(
        &mut app,
        Fetch::DetailForm,
        to_json(&ScriptCheck {
            ok: false,
            message: Some("riga 2, colonna 3: errore di sintassi.".to_string()),
        }),
    );
    let out = draw(&app, 140, 50);
    assert!(
        out.contains("riga 2, colonna 3: errore di sintassi."),
        "{out}"
    );
    // Chi legge soltanto non verifica.
    let mut app = detail_open(level(AccessLevel::Lettura), true);
    assert!(ops(&press(&mut app, KeyCode::Char('v'))).is_empty());
}

fn route_view(steps: Vec<Step>) -> DynamicRouteEditorView {
    DynamicRouteEditorView {
        detail: DynamicRouteDetail {
            id: "r1".to_string(),
            name: "moroso".to_string(),
            description: String::new(),
            enabled: true,
            fallback: Destination::new(DestinationKind::Hangup, ""),
            external_class: None,
            limits: FlowLimits { total_s: 120 },
            open_ends: Vec::new(),
            steps,
            problems: Vec::new(),
            created_at: None,
            updated_at: None,
        },
        can_write: true,
        can_use_secrets: true,
        secrets: None,
        choices: DestinationChoices::default(),
    }
}

fn steps_rows(app: &App) -> Vec<yggdrasil_tui::ui::actuator_steps::TreeRow> {
    match app.overlays.last() {
        Some(Overlay::ActuatorSteps(screen)) => screen.rows(),
        other => panic!("editor atteso: {other:?}"),
    }
}

fn steps_of(app: &App) -> Vec<Step> {
    match app.overlays.last() {
        Some(Overlay::ActuatorSteps(screen)) => screen.steps().to_vec(),
        other => panic!("editor atteso: {other:?}"),
    }
}

fn modal_form(app: &mut App) -> &mut Form {
    match app.overlays.last_mut() {
        Some(Overlay::ActuatorSteps(screen)) => screen.modal_form().expect("modulo del passo"),
        other => panic!("editor atteso: {other:?}"),
    }
}

/// Il passo `script` nell'editor ad albero: scelta dello script fra quelli
/// del tenant, variabili, destinazioni; il gestore degli errori spento non
/// manda `on_error`, acceso apre il ramo «In caso di errore»; il riquadro
/// dell'isolamento sta in cima se uno script non può girare.
#[test]
fn flow_tree_edits_script_step() {
    let mut app = tenant(Permissions {
        dynamic_routes: AccessLevel::Scrittura,
        scripts: AccessLevel::Elenco,
        ..Permissions::default()
    });
    open(&mut app, Section::DynamicRoutes.label());
    app.on_reply(
        Purpose::Manage(Section::DynamicRoutes, Fetch::List),
        Ok(to_json(&yggdrasil_ui::server::DynamicRoutesPage {
            items: vec![yggdrasil_ui::server::DynamicRouteRow {
                id: "r1".to_string(),
                name: "moroso".to_string(),
                description: String::new(),
                enabled: true,
                fallback: Destination::new(DestinationKind::Hangup, ""),
                steps_count: 1,
                last_outcome: None,
            }],
            next_after: None,
            can_write: true,
            choices: None,
        })),
    );
    press(&mut app, KeyCode::Enter);
    app.on_reply(
        Purpose::Manage(Section::DynamicRoutes, Fetch::Detail(0)),
        Ok(to_json(&route_view(vec![Step::Hangup]))),
    );
    let actions = press(&mut app, KeyCode::Char('s'));
    let called = ops(&actions);
    assert_eq!(
        called,
        vec![
            Op::DynamicRouteGet { id: "r1".into() },
            Op::ScriptsList {
                after: String::new()
            },
        ]
    );
    app.on_reply(
        Purpose::Manage(Section::DynamicRoutes, Fetch::DetailForm),
        Ok(to_json(&route_view(vec![Step::Hangup]))),
    );
    app.on_reply(
        Purpose::Manage(Section::DynamicRoutes, Fetch::DetailForm),
        Ok(to_json(&page(false))),
    );
    // Senza passi script il riquadro dell'isolamento non c'è.
    assert!(!draw(&app, 120, 50).contains(texts::SANDBOX_TITLE));

    // Un passo script prima del riaggancio.
    press(&mut app, KeyCode::Char('a'));
    for _ in 0..16 {
        if modal_form(&mut app).value("kind") == "script" {
            break;
        }
        press(&mut app, KeyCode::Right);
    }
    press(&mut app, KeyCode::Enter);
    let form = modal_form(&mut app);
    assert!(form.field("script_id").is_some());
    assert_eq!(form.value("handle_errors"), "false");
    for _ in 0..4 {
        if modal_form(&mut app).value("script_id") == "s1" {
            break;
        }
        press(&mut app, KeyCode::Right);
    }
    assert_eq!(modal_form(&mut app).value("script_id"), "s1");
    let form = modal_form(&mut app);
    form.field_mut("outputs").unwrap().value = "moroso nota".to_string();
    form.field_mut("destinations").unwrap().value = "amministrazione extension 201".to_string();
    press(&mut app, KeyCode::Enter);
    let steps = steps_of(&app);
    assert_eq!(
        steps[1],
        Step::Script(ScriptStep {
            script_id: "s1".to_string(),
            timeout_s: 5,
            outputs: vec!["moroso".to_string(), "nota".to_string()],
            destinations: vec![ScriptDestination {
                key: "amministrazione".to_string(),
                destination: Destination::new(DestinationKind::Extension, "201"),
            }],
            on_error: None,
        })
    );
    // Nessun ramo senza gestore; il riquadro dell'isolamento ora c'è.
    assert!(
        steps_rows(&app)
            .iter()
            .all(|row| row.kind != RowKind::Branch),
        "{:?}",
        steps_rows(&app)
    );
    let out = draw(&app, 120, 50);
    assert!(out.contains(texts::SANDBOX_TITLE), "{out}");
    assert!(out.contains("Script crm_moroso"), "{out}");

    // Gestore acceso: ramo vuoto, `on_error: []`.
    press(&mut app, KeyCode::Char('e'));
    for _ in 0..2 {
        if modal_form(&mut app).value("handle_errors") == "true" {
            break;
        }
        modal_form(&mut app).focus("handle_errors");
        press(&mut app, KeyCode::Right);
    }
    press(&mut app, KeyCode::Enter);
    let Step::Script(script) = &steps_of(&app)[1] else {
        panic!("{:?}", steps_of(&app));
    };
    assert_eq!(script.on_error, Some(Vec::new()));
    assert!(
        steps_rows(&app)
            .iter()
            .any(|row| row.kind == RowKind::Branch && row.path == "1.on_error"),
        "{:?}",
        steps_rows(&app)
    );

    // Spento di nuovo: il ramo sparisce, il salvataggio non manda `on_error`.
    press(&mut app, KeyCode::Char('e'));
    modal_form(&mut app).focus("handle_errors");
    press(&mut app, KeyCode::Right);
    assert_eq!(modal_form(&mut app).value("handle_errors"), "false");
    press(&mut app, KeyCode::Enter);
    let actions = press(&mut app, KeyCode::Char('s'));
    let [Action::Call { op, .. }] = actions.as_slice() else {
        panic!("{actions:?}");
    };
    let wire = serde_json::to_value(op).unwrap();
    let step = &wire["patch"]["steps"][1];
    assert_eq!(step["type"], "script", "{wire}");
    assert!(step.get("on_error").is_none(), "{wire}");
}

/// Senza `Scripts: Elenco` l'editor dei passi non chiede gli script e il
/// passo vuole l'identificatore.
#[test]
fn flow_tree_script_step_without_list_takes_the_id() {
    let mut app = tenant(Permissions {
        dynamic_routes: AccessLevel::Scrittura,
        ..Permissions::default()
    });
    open(&mut app, Section::DynamicRoutes.label());
    app.on_reply(
        Purpose::Manage(Section::DynamicRoutes, Fetch::List),
        Ok(to_json(&yggdrasil_ui::server::DynamicRoutesPage {
            items: vec![yggdrasil_ui::server::DynamicRouteRow {
                id: "r1".to_string(),
                name: "moroso".to_string(),
                description: String::new(),
                enabled: true,
                fallback: Destination::new(DestinationKind::Hangup, ""),
                steps_count: 1,
                last_outcome: None,
            }],
            next_after: None,
            can_write: true,
            choices: None,
        })),
    );
    press(&mut app, KeyCode::Enter);
    let step = Step::Script(ScriptStep {
        script_id: "6761".to_string(),
        timeout_s: 7,
        outputs: Vec::new(),
        destinations: Vec::new(),
        on_error: Some(vec![Step::Hangup]),
    });
    app.on_reply(
        Purpose::Manage(Section::DynamicRoutes, Fetch::Detail(0)),
        Ok(to_json(&route_view(vec![step.clone()]))),
    );
    let actions = press(&mut app, KeyCode::Char('s'));
    assert_eq!(ops(&actions), vec![Op::DynamicRouteGet { id: "r1".into() }]);
    app.on_reply(
        Purpose::Manage(Section::DynamicRoutes, Fetch::DetailForm),
        Ok(to_json(&route_view(vec![step.clone()]))),
    );
    press(&mut app, KeyCode::Char('e'));
    let form = modal_form(&mut app);
    assert_eq!(form.value("script_id"), "6761");
    assert_eq!(form.value("timeout_s"), "7");
    assert_eq!(form.value("handle_errors"), "true");
    press(&mut app, KeyCode::Enter);
    // Il gestore esistente resta.
    assert_eq!(steps_of(&app)[0], step);
}

/// Spegnere «Gestisci gli errori» con passi nel ramo chiede conferma
/// prima di toglierli; annullando si torna al modulo e il ramo resta.
#[test]
fn flow_tree_script_step_confirms_dropping_on_error() {
    let mut app = tenant(Permissions {
        dynamic_routes: AccessLevel::Scrittura,
        ..Permissions::default()
    });
    open(&mut app, Section::DynamicRoutes.label());
    app.on_reply(
        Purpose::Manage(Section::DynamicRoutes, Fetch::List),
        Ok(to_json(&yggdrasil_ui::server::DynamicRoutesPage {
            items: vec![yggdrasil_ui::server::DynamicRouteRow {
                id: "r1".to_string(),
                name: "moroso".to_string(),
                description: String::new(),
                enabled: true,
                fallback: Destination::new(DestinationKind::Hangup, ""),
                steps_count: 1,
                last_outcome: None,
            }],
            next_after: None,
            can_write: true,
            choices: None,
        })),
    );
    press(&mut app, KeyCode::Enter);
    let step = Step::Script(ScriptStep {
        script_id: "6761".to_string(),
        timeout_s: 7,
        outputs: Vec::new(),
        destinations: Vec::new(),
        on_error: Some(vec![Step::Hangup, Step::Hangup]),
    });
    app.on_reply(
        Purpose::Manage(Section::DynamicRoutes, Fetch::Detail(0)),
        Ok(to_json(&route_view(vec![step.clone()]))),
    );
    press(&mut app, KeyCode::Char('s'));
    app.on_reply(
        Purpose::Manage(Section::DynamicRoutes, Fetch::DetailForm),
        Ok(to_json(&route_view(vec![step.clone()]))),
    );
    let switch_off = |app: &mut App| {
        press(app, KeyCode::Char('e'));
        modal_form(app).focus("handle_errors");
        press(app, KeyCode::Left);
        assert_eq!(modal_form(app).value("handle_errors"), "false");
        press(app, KeyCode::Enter);
    };
    switch_off(&mut app);
    let out = draw(&app, 120, 50);
    assert!(out.contains(texts::ON_ERROR_DROP_CONFIRM), "{out}");
    assert!(out.contains("2 passi"), "{out}");
    assert_eq!(steps_of(&app)[0], step);
    // Annullato: di nuovo nel modulo, il ramo resta.
    press(&mut app, KeyCode::Esc);
    assert_eq!(modal_form(&mut app).value("handle_errors"), "false");
    press(&mut app, KeyCode::Esc);
    assert_eq!(steps_of(&app)[0], step);
    // Confermato: il ramo sparisce.
    switch_off(&mut app);
    press(&mut app, KeyCode::Enter);
    let Step::Script(script) = &steps_of(&app)[0] else {
        panic!("{:?}", steps_of(&app));
    };
    assert_eq!(script.on_error, None);
}

/// Il portafoglio chiama per nome lo script che usa una credenziale.
#[test]
fn vault_used_by_names_a_script() {
    use yggdrasil_ui::server::{SecretDetailView, SecretRow, SecretUsage, VaultPage};
    let mut app = tenant(Permissions {
        vault: AccessLevel::Lettura,
        ..Permissions::default()
    });
    open(&mut app, Section::Vault.label());
    let row = SecretRow {
        id: "0123456789abcdef".to_string(),
        name: "crm".to_string(),
        description: String::new(),
        kind: "token".to_string(),
        username: None,
        value_set: true,
        value_hint: "1234".to_string(),
        value_updated_at: 1_800_000_000,
        created_at: 1_800_000_000,
        updated_at: 1_800_000_000,
        decryptable: true,
    };
    app.on_reply(
        Purpose::Manage(Section::Vault, Fetch::List),
        Ok(to_json(&VaultPage {
            items: vec![row.clone()],
            next_after: None,
            can_write: false,
            undecryptable: false,
        })),
    );
    press(&mut app, KeyCode::Enter);
    app.on_reply(
        Purpose::Manage(Section::Vault, Fetch::Detail(0)),
        Ok(to_json(&SecretDetailView {
            row,
            used_by: vec![SecretUsage {
                kind: "script".to_string(),
                name: "crm_moroso".to_string(),
            }],
            can_write: false,
        })),
    );
    let out = draw(&app, 80, 24);
    assert!(out.contains("Script crm_moroso"), "{out}");
}
