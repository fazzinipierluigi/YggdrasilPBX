//! Pannello degli script Python nella TUI (Fase 5, pezzo 5, spec §24):
//! colonna «Linguaggio», scelta alla creazione, sola lettura in modifica,
//! limiti di Python nel dettaglio, linguaggio nelle approvazioni della
//! piattaforma e nella scheda di una corsa.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use serde_json::Value;

use crate::common::{draw, env, open, ops, press, to_json, type_text};
use yggdrasil_tui::ui::{Action, App, ConnectOutcome, Fetch, FieldKind, Overlay, Purpose, Section};
use yggdrasil_tui::{Identity, Op, Permissions, ServiceMode};
use yggdrasil_ui::scripts as texts;
use yggdrasil_ui::server::{
    AccessLevel, RunDetailView, RunsPage, ScriptEditorView, ScriptRow, ScriptsPage,
};
use yggdrasil_wire::actuators::ScriptRunRow;
use yggdrasil_wire::scripts::{
    ApprovalStatus, ExecApprovalDetail, ExecApprovalView, ExecGrant, Language, SandboxView,
    ScriptDetail, ScriptLimitsView,
};

const PY_CODE: &str = "def main(vars):\n    return {\"vars\": {\"moroso\": \"no\"}}\n";

fn tenant() -> App {
    let mut app = App::new(env(false));
    app.start();
    app.on_connect(ConnectOutcome::Connected(ServiceMode::Normal));
    app.on_login(Ok(Identity::Tenant {
        must_change_password: false,
        tenant: "acme".into(),
        username: "mario".into(),
        permissions: Permissions {
            scripts: AccessLevel::Scrittura,
            ..Permissions::default()
        },
    }));
    app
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

fn row(language: Language) -> ScriptRow {
    ScriptRow {
        id: "s1".to_string(),
        name: "crm_moroso".to_string(),
        description: String::new(),
        language,
        revision: 1,
        network_count: 0,
        credential_count: 0,
        exec_count: 0,
        database_count: 0,
        used_by_count: 0,
    }
}

fn detail(language: Language, code: &str) -> ScriptDetail {
    ScriptDetail {
        id: "s1".to_string(),
        name: "crm_moroso".to_string(),
        description: String::new(),
        language,
        code: code.to_string(),
        code_sha256: "ab".repeat(32),
        revision: 1,
        network: Vec::new(),
        credentials: Vec::new(),
        exec: Vec::new(),
        databases: Vec::new(),
        used_by: Vec::new(),
        problems: Vec::new(),
        created_at: None,
        updated_at: None,
        updated_by: None,
    }
}

fn view(detail: Option<ScriptDetail>) -> ScriptEditorView {
    ScriptEditorView {
        detail,
        can_write: true,
        can_use_secrets: true,
        secrets: Some(Vec::new()),
        sandbox: sandbox(),
    }
}

fn reply(app: &mut App, fetch: Fetch, value: Value) -> Vec<Action> {
    app.on_reply(Purpose::Manage(Section::Scripts, fetch), Ok(value))
}

fn list_open(language: Language) -> App {
    let mut app = tenant();
    open(&mut app, Section::Scripts.label());
    reply(
        &mut app,
        Fetch::List,
        to_json(&ScriptsPage {
            items: vec![row(language)],
            next_after: None,
            can_write: true,
            sandbox: sandbox(),
        }),
    );
    app
}

fn detail_open(language: Language, code: &str) -> App {
    let mut app = list_open(language);
    press(&mut app, KeyCode::Enter);
    reply(
        &mut app,
        Fetch::Detail(0),
        to_json(&view(Some(detail(language, code)))),
    );
    app
}

fn form_of(app: &App) -> &yggdrasil_tui::ui::Form {
    match app.overlays.last() {
        Some(Overlay::Form(overlay)) => &overlay.form,
        other => panic!("atteso un modulo, ottenuto {other:?}"),
    }
}

#[test]
fn tui_list_shows_python() {
    let app = list_open(Language::Python);
    let out = draw(&app, 120, 30);
    assert!(out.contains(texts::COL_LANGUAGE), "{out}");
    assert!(out.contains("Python"), "{out}");
    assert!(!out.contains("JavaScript"), "{out}");
    let app = list_open(Language::Javascript);
    assert!(draw(&app, 120, 30).contains("JavaScript"));
}

#[test]
fn tui_create_has_language_choice() {
    let mut app = list_open(Language::Javascript);
    press(&mut app, KeyCode::Char('n'));
    reply(&mut app, Fetch::NewForm, to_json(&view(None)));
    let field = form_of(&app).field("language").expect("campo linguaggio");
    assert_eq!(field.label, texts::LANGUAGE_LABEL);
    assert_eq!(field.value, "javascript");
    let FieldKind::Select(options) = &field.kind else {
        panic!("atteso un campo a scelta");
    };
    assert_eq!(
        options,
        &vec![
            ("javascript".to_string(), "JavaScript".to_string()),
            ("python".to_string(), "Python".to_string()),
        ]
    );
    assert_eq!(form_of(&app).value("code"), texts::TEMPLATE_JAVASCRIPT);
    // Name, description, then the language: Right picks Python and the
    // untouched template follows the choice.
    press(&mut app, KeyCode::Tab);
    press(&mut app, KeyCode::Tab);
    assert_eq!(form_of(&app).focused(), Some("language"));
    press(&mut app, KeyCode::Right);
    assert_eq!(form_of(&app).value("language"), "python");
    assert_eq!(form_of(&app).value("code"), texts::TEMPLATE_PYTHON);
    // Back to JavaScript restores its template.
    press(&mut app, KeyCode::Left);
    assert_eq!(form_of(&app).value("code"), texts::TEMPLATE_JAVASCRIPT);
    press(&mut app, KeyCode::Right);
    // The language travels in the creation.
    press(&mut app, KeyCode::BackTab);
    press(&mut app, KeyCode::BackTab);
    type_text(&mut app, "nuovo");
    let actions = app.handle_key(KeyEvent::new(KeyCode::Char('s'), KeyModifiers::CONTROL));
    let [
        Action::Call {
            op: Op::ScriptCreate { input },
            ..
        },
    ] = actions.as_slice()
    else {
        panic!("{actions:?}");
    };
    assert_eq!(input.language, Language::Python);
    assert_eq!(input.code, texts::TEMPLATE_PYTHON);
}

#[test]
fn tui_create_keeps_edited_code_on_language_change() {
    let mut app = list_open(Language::Javascript);
    press(&mut app, KeyCode::Char('n'));
    reply(&mut app, Fetch::NewForm, to_json(&view(None)));
    match app.overlays.last_mut() {
        Some(Overlay::Form(overlay)) => {
            overlay.form.field_mut("code").unwrap().value = "function main() {}".to_string();
        }
        other => panic!("{other:?}"),
    }
    press(&mut app, KeyCode::Tab);
    press(&mut app, KeyCode::Tab);
    press(&mut app, KeyCode::Right);
    assert_eq!(form_of(&app).value("language"), "python");
    assert_eq!(form_of(&app).value("code"), "function main() {}");
}

#[test]
fn tui_edit_language_read_only() {
    let mut app = detail_open(Language::Python, PY_CODE);
    press(&mut app, KeyCode::Char('e'));
    reply(
        &mut app,
        Fetch::EditForm,
        to_json(&view(Some(detail(Language::Python, PY_CODE)))),
    );
    assert!(form_of(&app).field("language").is_none());
    let out = draw(&app, 120, 50);
    assert!(
        out.contains(&format!("{}: Python", texts::LANGUAGE_LABEL)),
        "{out}"
    );
    // Saving never sends a language: the patch has none.
    let actions = app.handle_key(KeyEvent::new(KeyCode::Char('s'), KeyModifiers::CONTROL));
    assert!(
        matches!(
            actions.as_slice(),
            [Action::Call {
                op: Op::ScriptUpdate { .. },
                ..
            }]
        ),
        "{actions:?}"
    );
}

#[test]
fn tui_python_detail_shows_limits() {
    let app = detail_open(Language::Python, PY_CODE);
    let out = draw(&app, 160, 90);
    assert!(out.contains("Python"), "{out}");
    assert!(out.contains(texts::PYTHON_LIMITS_TITLE), "{out}");
    assert!(out.contains("RustPython 0.6.0"), "{out}");
    assert!(out.contains("Memoria 64 MiB"), "{out}");
    let app = detail_open(Language::Javascript, "function main() {}");
    let out = draw(&app, 160, 90);
    assert!(!out.contains(texts::PYTHON_LIMITS_TITLE), "{out}");
}

#[test]
fn tui_check_sends_the_language() {
    let mut app = detail_open(Language::Python, PY_CODE);
    let actions = press(&mut app, KeyCode::Char('v'));
    assert!(
        ops(&actions).contains(&Op::ScriptCheck {
            code: PY_CODE.into(),
            language: Language::Python,
        }),
        "{actions:?}"
    );
}

fn approval(language: Option<Language>, current: bool) -> ExecApprovalDetail {
    ExecApprovalDetail {
        approval: ExecApprovalView {
            id: "a1".into(),
            tenant: "acme".into(),
            script_id: "s1".into(),
            script_name: "apri_varco".into(),
            exec_name: "cancello".into(),
            revision: 2,
            code_sha256: "aa".repeat(32),
            request_sha256: "bb".repeat(32),
            request: ExecGrant {
                name: "cancello".into(),
                path: "/usr/local/bin/apri-varco".into(),
                args: Vec::new(),
                read_paths: Vec::new(),
                reason: "apre il varco".into(),
            },
            status: ApprovalStatus::Pending,
            program: None,
            requested_at: yggdrasil_wire::Timestamp(1_700_000_000_000),
            requested_by: "mario".into(),
            decided_at: None,
            decided_by: None,
            note: None,
        },
        code: current.then(|| PY_CODE.to_string()),
        code_current: current,
        language,
        checks: Vec::new(),
        current: None,
    }
}

fn approval_screen(detail: &ExecApprovalDetail) -> String {
    let mut app = App::new(env(false));
    app.start();
    app.on_connect(ConnectOutcome::Connected(ServiceMode::Normal));
    app.on_login(Ok(Identity::Platform {
        username: "admin".into(),
    }));
    open(&mut app, Section::ScriptApprovals.label());
    app.on_reply(
        Purpose::Manage(Section::ScriptApprovals, Fetch::List),
        Ok(to_json(&yggdrasil_ui::server::ApprovalsPage {
            items: vec![yggdrasil_ui::server::ApprovalRow {
                id: "a1".into(),
                tenant: "acme".into(),
                script_name: "apri_varco".into(),
                exec_name: "cancello".into(),
                path: "/usr/local/bin/apri-varco".into(),
                args: String::new(),
                reason: "apre il varco".into(),
                requested_unix: 1_700_000_000,
                status: ApprovalStatus::Pending,
            }],
            next_after: None,
            pending: 1,
        })),
    );
    press(&mut app, KeyCode::Enter);
    app.on_reply(
        Purpose::Manage(Section::ScriptApprovals, Fetch::Detail(0)),
        Ok(to_json(detail)),
    );
    draw(&app, 120, 70)
}

#[test]
fn tui_approval_shows_language() {
    let out = approval_screen(&approval(Some(Language::Python), true));
    assert!(out.contains("Linguaggio"), "{out}");
    assert!(out.contains("Python"), "{out}");
    let out = approval_screen(&approval(Some(Language::Javascript), true));
    assert!(out.contains("JavaScript"), "{out}");
    // Code changed since the request: no code, no language.
    let out = approval_screen(&approval(None, false));
    assert!(!out.contains("Python"), "{out}");
    assert!(!out.contains("JavaScript"), "{out}");
}

#[test]
fn tui_run_detail_shows_language() {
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
            personal_data: false,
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
    let mut run = run_detail(false);
    run.steps[0].script = Some(ScriptRunRow {
        id: "s1".into(),
        name: "crm_moroso".into(),
        revision: 3,
        language: "python".into(),
        sha: "abcdef012345".into(),
        http: Vec::new(),
        logs: None,
        error: None,
        db: Vec::new(),
    });
    app.on_reply(
        Purpose::Actuator(*call),
        Ok(to_json(&RunDetailView {
            run,
            personal_data: false,
        })),
    );
    let out = draw(&app, 120, 50);
    assert!(out.contains("Script crm_moroso, revisione 3"), "{out}");
    assert!(out.contains("Python"), "{out}");
}
