//! Approvazioni degli script nella TUI (Fase 5, pezzo 4b, spec degli script
//! §16.3, piano P10 e P19): voce «Approvazioni» solo per la piattaforma,
//! elenco a schede, dettaglio con il codice completo, controlli sul file,
//! impronte affiancate, nota e conferma che ripete percorso e argomenti.

use std::time::{Duration, Instant};

use crossterm::event::KeyCode;
use serde_json::Value;

use crate::common::{draw, env, open, ops, press, to_json, type_text};
use yggdrasil_tui::ui::{Action, App, ConnectOutcome, Fetch, Overlay, Purpose, Section};
use yggdrasil_tui::{Identity, Op, Permissions, ServiceMode};
use yggdrasil_ui::platform_scripts as texts;
use yggdrasil_ui::server::{AccessLevel, ApprovalRow, ApprovalsPage};
use yggdrasil_wire::Timestamp;
use yggdrasil_wire::scripts::{
    ApprovalStatus, ApprovedProgram, ArgRule, ExecApprovalDetail, ExecApprovalView, ExecGrant,
    FileCheck, FileCheckName, ProgramNow,
};

const CODE: &str = "function main(vars) {\n  exec.run(\"cancello\", [\"--varco\", \"3\"]);\n}";
const REQUEST: &str = "/usr/local/bin/apri-varco «--varco» /[0-9]+/";

fn app_with(identity: Identity) -> App {
    let mut app = App::new(env(false));
    app.start();
    app.on_connect(ConnectOutcome::Connected(ServiceMode::Normal));
    app.on_login(Ok(identity));
    app
}

fn platform() -> App {
    app_with(Identity::Platform {
        username: "admin".into(),
    })
}

fn request() -> ExecGrant {
    ExecGrant {
        name: "cancello".into(),
        path: "/usr/local/bin/apri-varco".into(),
        args: vec![
            ArgRule::Literal("--varco".into()),
            ArgRule::Pattern("[0-9]+".into()),
        ],
        read_paths: vec!["/etc/varco.conf".into()],
        reason: "apre il varco del cortile".into(),
    }
}

fn row(status: ApprovalStatus) -> ApprovalRow {
    ApprovalRow {
        id: "a1".into(),
        tenant: "acme".into(),
        script_name: "apri_varco".into(),
        exec_name: "cancello".into(),
        path: "/usr/local/bin/apri-varco".into(),
        args: "«--varco» /[0-9]+/".into(),
        reason: "apre il varco del cortile".into(),
        requested_unix: 1_700_000_000,
        status,
    }
}

fn page(status: ApprovalStatus) -> ApprovalsPage {
    ApprovalsPage {
        items: vec![row(status)],
        next_after: None,
        pending: 2,
    }
}

fn check(name: FileCheckName, ok: bool) -> FileCheck {
    FileCheck {
        name,
        ok,
        detail: (!ok).then(|| "scrivibile da altri".to_string()),
    }
}

fn detail(status: ApprovalStatus, red: bool, current: bool) -> ExecApprovalDetail {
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
            request: request(),
            status,
            program: (status == ApprovalStatus::Approved).then(|| ApprovedProgram {
                canonical_path: "/usr/local/bin/apri-varco".into(),
                sha256_at_approval: "11".repeat(32),
                size: 10,
                owner_uid: 0,
                mode: 0o755,
                interpreter: None,
                loader: None,
            }),
            requested_at: Timestamp(1_700_000_000_000),
            requested_by: "mario".into(),
            decided_at: None,
            decided_by: None,
            note: None,
        },
        code: current.then(|| CODE.to_string()),
        code_current: current,
        language: current.then_some(yggdrasil_wire::scripts::Language::Javascript),
        checks: vec![
            check(FileCheckName::AllowedDir, true),
            check(FileCheckName::NotWritable, !red),
        ],
        current: Some(ProgramNow {
            canonical_path: "/usr/local/bin/apri-varco".into(),
            sha256: "22".repeat(32),
            size: 10,
            interpreter_sha256: None,
            loader_sha256: None,
        }),
    }
}

fn reply(app: &mut App, fetch: Fetch, value: Value) -> Vec<Action> {
    app.on_reply(Purpose::Manage(Section::ScriptApprovals, fetch), Ok(value))
}

/// La richiesta aperta nel dettaglio.
fn opened(status: ApprovalStatus, red: bool, current: bool) -> App {
    let mut app = platform();
    let actions = open(&mut app, Section::ScriptApprovals.label());
    assert!(
        ops(&actions).contains(&Op::PlatformScriptApprovals {
            tab: "pending".into(),
            after: String::new()
        }),
        "{actions:?}"
    );
    reply(&mut app, Fetch::List, to_json(&page(status)));
    let actions = press(&mut app, KeyCode::Enter);
    assert!(
        ops(&actions).contains(&Op::PlatformScriptApproval { id: "a1".into() }),
        "{actions:?}"
    );
    reply(
        &mut app,
        Fetch::Detail(0),
        to_json(&detail(status, red, current)),
    );
    app
}

fn confirm_lines(app: &App) -> Vec<String> {
    match app.overlays.last() {
        Some(Overlay::Confirm(confirm)) => {
            let mut lines = vec![confirm.title.clone()];
            lines.extend(confirm.lines.clone());
            lines
        }
        other => panic!("attesa una conferma, ottenuto {other:?}"),
    }
}

#[test]
fn approvals_entry_is_platform_only() {
    let platform = platform();
    assert!(
        platform.menu_labels().contains(&"Approvazioni"),
        "{:?}",
        platform.menu_labels()
    );
    let tenant = app_with(Identity::Tenant {
        must_change_password: false,
        tenant: "acme".into(),
        username: "mario".into(),
        permissions: Permissions {
            scripts: AccessLevel::Scrittura,
            ..Permissions::default()
        },
    });
    assert!(!tenant.menu_labels().contains(&"Approvazioni"));
}

#[test]
fn approvals_list_by_tab() {
    let mut app = platform();
    open(&mut app, Section::ScriptApprovals.label());
    reply(
        &mut app,
        Fetch::List,
        to_json(&page(ApprovalStatus::Pending)),
    );
    let out = draw(&app, 120, 30);
    assert!(out.contains("2 in attesa"), "{out}");
    assert!(out.contains("acme"), "{out}");
    assert!(out.contains("apri_varco"), "{out}");
    assert!(out.contains("In attesa"), "{out}");
    press(&mut app, KeyCode::Char('f'));
    let actions = app.on_tick(Instant::now() + Duration::from_secs(60));
    assert!(
        ops(&actions).contains(&Op::PlatformScriptApprovals {
            tab: "approved".into(),
            after: String::new()
        }),
        "{actions:?}"
    );
}

#[test]
fn detail_shows_code_checks_and_both_hashes() {
    let app = opened(ApprovalStatus::Approved, false, true);
    let out = draw(&app, 140, 90);
    assert!(out.contains("function main(vars) {"), "{out}");
    assert!(out.contains("exec.run"), "{out}");
    assert!(out.contains("Cartella ammessa"), "{out}");
    assert!(out.contains(&"11".repeat(32)), "{out}");
    assert!(out.contains(&"22".repeat(32)), "{out}");
    assert!(out.contains("/etc/varco.conf"), "{out}");
    assert!(out.contains("apre il varco del cortile"), "{out}");
}

#[test]
fn stale_code_is_not_shown_and_cannot_be_approved() {
    let mut app = opened(ApprovalStatus::Pending, false, false);
    let out = draw(&app, 140, 90);
    assert!(!out.contains("function main(vars) {"), "{out}");
    assert!(out.contains(texts::CODE_STALE_TITLE), "{out}");
    press(&mut app, KeyCode::Char('a'));
    assert!(app.overlays.is_empty(), "{:?}", app.overlays);
}

#[test]
fn approve_disabled_with_failed_check() {
    let mut app = opened(ApprovalStatus::Pending, true, true);
    let out = draw(&app, 140, 90);
    assert!(out.contains("scrivibile da altri"), "{out}");
    assert!(!out.contains("a approva "), "{out}");
    assert!(out.contains("r rifiuta"), "{out}");
    let actions = press(&mut app, KeyCode::Char('a'));
    assert!(ops(&actions).is_empty(), "{actions:?}");
    assert!(app.overlays.is_empty(), "{:?}", app.overlays);
    assert!(draw(&app, 140, 40).contains(texts::APPROVE_DISABLED));
}

#[test]
fn confirm_repeats_path_and_args() {
    let mut app = opened(ApprovalStatus::Pending, false, true);
    assert!(draw(&app, 140, 90).contains("a approva "));
    press(&mut app, KeyCode::Char('a'));
    assert!(matches!(app.overlays.last(), Some(Overlay::Form(_))));
    type_text(&mut app, "ok per il varco");
    // Il modulo non invia: apre la conferma, che ripete la richiesta.
    let actions = press(&mut app, KeyCode::Enter);
    assert!(ops(&actions).is_empty(), "{actions:?}");
    let lines = confirm_lines(&app);
    assert!(lines.iter().any(|line| line.contains(REQUEST)), "{lines:?}");
    assert!(
        lines.iter().any(|line| line.contains("/etc/varco.conf")),
        "{lines:?}"
    );
    assert!(lines[0].contains("cancello") && lines[0].contains("acme"));
    // Annullare non manda nulla.
    press(&mut app, KeyCode::Esc);
    assert!(app.overlays.is_empty());
    // Confermare manda l'approvazione con la nota.
    press(&mut app, KeyCode::Char('a'));
    type_text(&mut app, "ok");
    press(&mut app, KeyCode::Enter);
    let actions = press(&mut app, KeyCode::Enter);
    assert_eq!(
        ops(&actions),
        vec![Op::PlatformScriptApprove {
            id: "a1".into(),
            note: "ok".into()
        }]
    );
}

#[test]
fn refuse_needs_a_note_and_confirms() {
    let mut app = opened(ApprovalStatus::Pending, true, true);
    press(&mut app, KeyCode::Char('r'));
    // Senza nota il modulo resta aperto con l'errore.
    let actions = press(&mut app, KeyCode::Enter);
    assert!(ops(&actions).is_empty(), "{actions:?}");
    assert!(matches!(app.overlays.last(), Some(Overlay::Form(_))));
    assert!(draw(&app, 140, 40).contains(texts::NOTE_REQUIRED));
    type_text(&mut app, "percorso sbagliato");
    press(&mut app, KeyCode::Enter);
    assert!(
        confirm_lines(&app)
            .iter()
            .any(|line| line.contains(REQUEST))
    );
    let actions = press(&mut app, KeyCode::Enter);
    assert_eq!(
        ops(&actions),
        vec![Op::PlatformScriptRefuse {
            id: "a1".into(),
            note: "percorso sbagliato".into()
        }]
    );
}

#[test]
fn revoke_asks_confirmation_with_optional_note() {
    let mut app = opened(ApprovalStatus::Approved, false, true);
    // Approvata: «a» e «r» non fanno nulla, «v» revoca.
    press(&mut app, KeyCode::Char('a'));
    assert!(app.overlays.is_empty());
    press(&mut app, KeyCode::Char('v'));
    press(&mut app, KeyCode::Enter);
    assert!(
        confirm_lines(&app)
            .iter()
            .any(|line| line.contains(REQUEST))
    );
    let actions = press(&mut app, KeyCode::Enter);
    assert_eq!(
        ops(&actions),
        vec![Op::PlatformScriptRevoke {
            id: "a1".into(),
            note: String::new()
        }]
    );
}
