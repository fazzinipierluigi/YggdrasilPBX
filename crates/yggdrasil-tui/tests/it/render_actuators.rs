//! Attuatori nella TUI (Fase 5, pezzo 2, spec §19): menu, elenco, scheda,
//! editor dei passi ad albero (rami che si aprono e si chiudono, `a`, `A`,
//! `K`/`J`), righe del 422 per percorso, selettore delle destinazioni con
//! l'attuatore, registro, e l'elenco di chi blocca un'eliminazione.

use crossterm::event::KeyCode;
use serde_json::{Value, json};

use crate::common::{draw, env, open, press, screen, to_json, type_text};
use yggdrasil_tui::ui::actuator_steps::TreeRow;
use yggdrasil_tui::ui::destination::{Slot, slot_fields};
use yggdrasil_tui::ui::{
    Action, App, ConnectOutcome, Fetch, FieldKind, Overlay, Purpose, Section, Submit,
};
use yggdrasil_tui::{ClientError, Identity, Op, Permissions, ServiceMode};
use yggdrasil_ui::actuators as texts;
use yggdrasil_ui::call_apps::DestinationContext;
use yggdrasil_ui::server::{
    AccessLevel, ActuatorDetail, ActuatorEditorView, ActuatorLimits, ActuatorRow, ActuatorsPage,
    DestinationChoices, DestinationOption, FlowRunDetail, ManageError, RuleDestination,
    RunDetailView, RunRow, RunStepRow, RunsPage, SecretChoice,
};
use yggdrasil_wire::Timestamp;
use yggdrasil_wire::actuators::{FlowRunSummary, StepIssueRow};
use yggdrasil_wire::flow::{
    CondOp, Condition, HttpMethod, HttpStep, IfStep, Match, Step, WaitStep,
};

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
        actuators: level,
        ..Permissions::default()
    }
}

fn http(on_error: Vec<Step>) -> Step {
    Step::Http(HttpStep {
        method: HttpMethod::Get,
        url: "https://cancello.example/apri".to_string(),
        headers: Vec::new(),
        auth: None,
        body: None,
        timeout_s: None,
        any_status: false,
        status_var: None,
        extract: Vec::new(),
        on_error,
    })
}

fn branch(then: Vec<Step>, else_: Vec<Step>) -> Step {
    Step::If(IfStep {
        match_: Match::All,
        conditions: vec![Condition {
            var: "stato".to_string(),
            op: CondOp::Eq,
            value: Some("open".to_string()),
        }],
        then,
        else_,
    })
}

/// 0 `http` con un `on_error`, 1 `if` con un passo in «Allora», 2 `hangup`.
pub(crate) fn sample_steps() -> Vec<Step> {
    vec![
        http(vec![Step::Hangup]),
        branch(vec![Step::Wait(WaitStep { seconds: 2 })], Vec::new()),
        Step::Hangup,
    ]
}

fn view(steps: Vec<Step>) -> ActuatorEditorView {
    ActuatorEditorView {
        detail: ActuatorDetail {
            id: "a1".to_string(),
            number: "600".to_string(),
            name: "Cancello".to_string(),
            description: String::new(),
            enabled: true,
            allowed_extensions: vec!["101".to_string()],
            external_class: None,
            error_sound: None,
            limits: ActuatorLimits { total_s: 120 },
            steps,
            problems: vec!["La credenziale «crm» non esiste più".to_string()],
            created_at: None,
            updated_at: None,
        },
        can_write: true,
        can_use_secrets: true,
        secrets: Some(vec![SecretChoice {
            id: "s1".to_string(),
            name: "crm".to_string(),
            kind: "token".to_string(),
        }]),
        choices: DestinationChoices {
            extensions: Some(vec![DestinationOption {
                number: "101".to_string(),
                display_name: "Anna".to_string(),
            }]),
            ..DestinationChoices::default()
        },
    }
}

fn page() -> ActuatorsPage {
    ActuatorsPage {
        items: vec![ActuatorRow {
            id: "a1".to_string(),
            number: "600".to_string(),
            name: "Cancello".to_string(),
            description: String::new(),
            enabled: true,
            steps_count: 3,
            last_outcome: Some("failed".to_string()),
        }],
        next_after: None,
        can_write: true,
    }
}

fn reply(app: &mut App, fetch: Fetch, value: Value) -> Vec<Action> {
    app.on_reply(Purpose::Manage(Section::Actuators, fetch), Ok(value))
}

/// La scheda dell'attuatore 600 aperta, con i passi `steps`.
pub(crate) fn detail_open(access: AccessLevel, steps: Vec<Step>) -> App {
    let mut app = tenant(level(access));
    open(&mut app, texts::TITLE);
    reply(&mut app, Fetch::List, to_json(&page()));
    let actions = press(&mut app, KeyCode::Enter);
    assert!(
        actions.iter().any(|a| matches!(
            a,
            Action::Call { op: Op::ActuatorGet { id }, .. } if id == "a1"
        )),
        "{actions:?}"
    );
    reply(&mut app, Fetch::Detail(0), to_json(&view(steps)));
    app
}

/// L'editor dei passi aperto con `s`.
fn steps_open(steps: Vec<Step>) -> App {
    let mut app = detail_open(AccessLevel::Scrittura, steps.clone());
    let actions = press(&mut app, KeyCode::Char('s'));
    assert!(
        actions.iter().any(|a| matches!(
            a,
            Action::Call {
                purpose: Purpose::Manage(Section::Actuators, Fetch::DetailForm),
                op: Op::ActuatorGet { id },
            } if id == "a1"
        )),
        "{actions:?}"
    );
    reply(&mut app, Fetch::DetailForm, to_json(&view(steps)));
    assert!(
        matches!(app.overlays.last(), Some(Overlay::ActuatorSteps(_))),
        "{:?}",
        app.overlays
    );
    app
}

fn rows(app: &App) -> Vec<TreeRow> {
    match app.overlays.last() {
        Some(Overlay::ActuatorSteps(screen)) => screen.rows(),
        other => panic!("editor atteso: {other:?}"),
    }
}

fn paths(app: &App) -> Vec<String> {
    rows(app).into_iter().map(|row| row.path).collect()
}

fn steps(app: &App) -> Vec<Step> {
    match app.overlays.last() {
        Some(Overlay::ActuatorSteps(screen)) => screen.steps().to_vec(),
        other => panic!("editor atteso: {other:?}"),
    }
}

fn selected(app: &App) -> String {
    match app.overlays.last() {
        Some(Overlay::ActuatorSteps(screen)) => screen.selected_row().expect("riga").path,
        other => panic!("editor atteso: {other:?}"),
    }
}

fn down(app: &mut App, times: usize) {
    for _ in 0..times {
        press(app, KeyCode::Down);
    }
}

fn then_len(step: &Step) -> usize {
    match step {
        Step::If(branch) => branch.then.len(),
        other => panic!("{other:?}"),
    }
}

/// «Attuatori» c'è solo con `Actuators: Elenco`, dopo «Credenziali».
#[test]
fn actuators_menu_entry_follows_the_vault() {
    let none = tenant(Permissions::default());
    assert!(!none.menu_labels().contains(&texts::TITLE));
    let lister = tenant(level(AccessLevel::Elenco));
    assert!(lister.menu_labels().contains(&texts::TITLE));
    let both = tenant(Permissions {
        actuators: AccessLevel::Elenco,
        vault: AccessLevel::Elenco,
        ..Permissions::default()
    });
    let labels = both.menu_labels();
    let at = |name: &str| labels.iter().position(|l| *l == name).unwrap();
    assert_eq!(at(texts::TITLE), at("Credenziali") + 1);
}

/// La scheda dice impostazioni, `problems` e i passi rientrati.
#[test]
fn actuator_detail_shows_problems_and_indented_steps() {
    let app = detail_open(AccessLevel::Scrittura, sample_steps());
    // Alto abbastanza da vedere tutto: la scheda scorre.
    let out = draw(&app, 100, 50);
    assert!(out.contains("Cancello"), "{out}");
    assert!(out.contains(texts::PROBLEMS_TITLE), "{out}");
    assert!(out.contains("non esiste più"), "{out}");
    assert!(out.contains("Richiesta HTTP"), "{out}");
    assert!(out.contains(texts::BRANCH_ON_ERROR), "{out}");
    assert!(out.contains(texts::BRANCH_THEN), "{out}");
    let keys = out.lines().last().unwrap_or_default().to_string();
    assert!(keys.contains("s passi"), "{keys}");
}

/// Apertura e chiusura dei rami, `a` dopo, `A` dentro un ramo, `K`/`J`
/// nella stessa lista.
#[test]
fn steps_tree_navigation() {
    let mut app = steps_open(sample_steps());
    assert_eq!(
        paths(&app),
        [
            "0",
            "0.on_error",
            "0.on_error.0",
            "1",
            "1.then",
            "1.then.0",
            "1.else",
            "2"
        ]
    );
    // `Invio` su un ramo lo chiude e lo riapre.
    down(&mut app, 4);
    assert_eq!(selected(&app), "1.then");
    press(&mut app, KeyCode::Enter);
    assert!(!paths(&app).contains(&"1.then.0".to_string()));
    assert_eq!(rows(&app)[4].open, Some(false));
    press(&mut app, KeyCode::Enter);
    assert!(paths(&app).contains(&"1.then.0".to_string()));
    // ← chiude i rami di un passo, → li riapre.
    press(&mut app, KeyCode::Up);
    assert_eq!(selected(&app), "1");
    press(&mut app, KeyCode::Left);
    assert_eq!(paths(&app), ["0", "0.on_error", "0.on_error.0", "1", "2"]);
    press(&mut app, KeyCode::Right);
    assert_eq!(paths(&app).len(), 8);

    // `a` aggiunge dopo il passo scelto (nella stessa lista).
    for _ in 0..3 {
        press(&mut app, KeyCode::Up);
    }
    press(&mut app, KeyCode::Up);
    assert_eq!(selected(&app), "0");
    press(&mut app, KeyCode::Char('a'));
    assert!(
        screen(&app).contains(texts::STEP_KINDS[0].1),
        "{}",
        screen(&app)
    );
    press(&mut app, KeyCode::Enter);
    // Il passo nuovo si completa subito: Esc lascia i valori di partenza.
    press(&mut app, KeyCode::Esc);
    let now = steps(&app);
    assert_eq!(now.len(), 4);
    assert!(matches!(now[1], Step::Http(_)));
    assert!(matches!(now[2], Step::If(_)));
    assert_eq!(selected(&app), "1");

    // `A` dentro un ramo: in fondo a «Allora» (ora il passo 2).
    let target = paths(&app)
        .iter()
        .position(|path| path == "2.then")
        .expect("ramo");
    let here = paths(&app)
        .iter()
        .position(|path| *path == selected(&app))
        .unwrap();
    down(&mut app, target - here);
    assert_eq!(selected(&app), "2.then");
    press(&mut app, KeyCode::Char('A'));
    press(&mut app, KeyCode::Enter);
    press(&mut app, KeyCode::Esc);
    assert_eq!(then_len(&steps(&app)[2]), 2);
    assert_eq!(selected(&app), "2.then.1");

    // `K` e `J` restano nella lista del passo: nel ramo non escono.
    press(&mut app, KeyCode::Char('K'));
    assert_eq!(selected(&app), "2.then.0");
    assert!(matches!(
        &steps(&app)[2],
        Step::If(branch) if matches!(branch.then[0], Step::Http(_))
            && matches!(branch.then[1], Step::Wait(_))
    ));
    press(&mut app, KeyCode::Char('K'));
    assert_eq!(selected(&app), "2.then.0");
    press(&mut app, KeyCode::Char('J'));
    press(&mut app, KeyCode::Char('J'));
    assert_eq!(selected(&app), "2.then.1");
    assert_eq!(steps(&app).len(), 4);

    // Nella lista di primo livello `K` sposta il passo su.
    for _ in 0..8 {
        press(&mut app, KeyCode::Up);
    }
    assert_eq!(selected(&app), "0");
    press(&mut app, KeyCode::Char('J'));
    assert_eq!(selected(&app), "1");
    assert!(matches!(steps(&app)[0], Step::Http(_)));
    assert!(matches!(steps(&app)[1], Step::Http(_)));
    press(&mut app, KeyCode::Char('K'));
    assert_eq!(selected(&app), "0");
}

/// `A` su un passo senza rami non fa nulla e lo dice; su una condizione
/// aggiunge nel primo ramo.
#[test]
fn steps_add_inside_needs_a_branch() {
    let mut app = steps_open(sample_steps());
    // Il passo 2 è un riaggancio: nessun ramo.
    down(&mut app, 7);
    assert_eq!(selected(&app), "2");
    press(&mut app, KeyCode::Char('A'));
    assert_eq!(steps(&app).len(), 3);
    assert!(
        app.notice
            .as_ref()
            .is_some_and(|n| n.error && n.text.contains("non ha rami")),
        "{:?}",
        app.notice
    );
    // La condizione: dentro «Allora».
    for _ in 0..4 {
        press(&mut app, KeyCode::Up);
    }
    assert_eq!(selected(&app), "1");
    press(&mut app, KeyCode::Char('A'));
    press(&mut app, KeyCode::Enter);
    press(&mut app, KeyCode::Esc);
    assert_eq!(then_len(&steps(&app)[1]), 2);
}

/// `d` chiede conferma e toglie il passo con i suoi rami.
#[test]
fn steps_delete_asks_and_removes() {
    let mut app = steps_open(sample_steps());
    down(&mut app, 3);
    assert_eq!(selected(&app), "1");
    press(&mut app, KeyCode::Char('d'));
    assert_eq!(steps(&app).len(), 3);
    assert!(
        screen(&app).contains(texts::REMOVE_STEP),
        "{}",
        screen(&app)
    );
    press(&mut app, KeyCode::Esc);
    assert_eq!(steps(&app).len(), 3);
    press(&mut app, KeyCode::Char('d'));
    press(&mut app, KeyCode::Enter);
    assert_eq!(steps(&app).len(), 2);
    assert!(matches!(steps(&app)[1], Step::Hangup));
}

/// Il modulo di un tipo: si cambia e si applica; con un valore non valido
/// l'errore sta accanto al campo e il passo non cambia.
#[test]
fn steps_edit_form_applies_or_shows_the_error() {
    let mut app = steps_open(vec![Step::Wait(WaitStep { seconds: 2 })]);
    press(&mut app, KeyCode::Char('e'));
    for _ in 0..3 {
        press(&mut app, KeyCode::Backspace);
    }
    type_text(&mut app, "abc");
    press(&mut app, KeyCode::Enter);
    assert!(matches!(&steps(&app)[0], Step::Wait(wait) if wait.seconds == 2));
    assert!(screen(&app).contains("numero"), "{}", screen(&app));
    for _ in 0..3 {
        press(&mut app, KeyCode::Backspace);
    }
    type_text(&mut app, "9");
    press(&mut app, KeyCode::Enter);
    assert!(matches!(&steps(&app)[0], Step::Wait(wait) if wait.seconds == 9));
}

/// Salvare manda la lista intera; le righe del 422 si leggono per percorso e
/// il passo con il problema è segnato.
#[test]
fn save_shows_rows_by_path() {
    let mut app = steps_open(sample_steps());
    let actions = press(&mut app, KeyCode::Char('s'));
    let [
        Action::Call {
            purpose: Purpose::Actuator(call),
            op: Op::ActuatorUpdate { id, patch },
        },
    ] = actions.as_slice()
    else {
        panic!("salvataggio atteso: {actions:?}");
    };
    assert_eq!(id, "a1");
    assert_eq!(patch.steps.as_ref(), Some(&sample_steps()));
    assert_eq!(patch.name, None);
    assert_eq!(
        serde_json::to_value(patch).unwrap(),
        json!({"steps": serde_json::to_value(sample_steps()).unwrap()})
    );
    // Mentre aspetta la risposta i tasti non fanno nulla.
    assert!(press(&mut app, KeyCode::Char('K')).is_empty());
    let rows = vec![
        StepIssueRow {
            path: "steps.1.then.0.seconds".to_string(),
            message: "da 1 a 60".to_string(),
        },
        StepIssueRow {
            path: "steps.0.url".to_string(),
            message: "URL non valido".to_string(),
        },
    ];
    app.on_reply(Purpose::Actuator(*call), Ok(to_json(&rows)));
    let out = screen(&app);
    assert!(
        out.contains("Passo 2 → Allora → passo 1 (seconds): da 1 a 60"),
        "{out}"
    );
    assert!(out.contains("Passo 1 (url): URL non valido"), "{out}");
    assert!(out.contains(texts::ROWS_DESCRIPTION), "{out}");
    // Salvato: righe e avviso spariscono, i tasti tornano.
    let again = press(&mut app, KeyCode::Char('s'));
    let [
        Action::Call {
            purpose: Purpose::Actuator(call),
            ..
        },
    ] = again.as_slice()
    else {
        panic!("{again:?}");
    };
    app.on_reply(
        Purpose::Actuator(*call),
        Ok(to_json(&Vec::<StepIssueRow>::new())),
    );
    let out = screen(&app);
    assert!(!out.contains("URL non valido"), "{out}");
    assert!(
        app.notice
            .as_ref()
            .is_some_and(|n| n.text == texts::STEPS_SAVED_DONE)
    );
}

/// Un errore del servizio (senza `Vault: Elenco`, per esempio) resta sopra
/// l'albero.
#[test]
fn save_shows_a_service_error() {
    let mut app = steps_open(sample_steps());
    let actions = press(&mut app, KeyCode::Char('s'));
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
        Err(ClientError::Manage(ManageError::general(
            texts::VAULT_WRITE_REQUIRED,
        ))),
    );
    let out = screen(&app);
    assert!(out.contains("Per salvare passi"), "{out}");
    assert!(
        app.notice
            .as_ref()
            .is_some_and(|n| n.error && n.text == texts::VAULT_WRITE_REQUIRED)
    );
}

/// Chiudere con modifiche non salvate chiede conferma.
#[test]
fn steps_close_asks_when_dirty() {
    let mut app = steps_open(sample_steps());
    press(&mut app, KeyCode::Esc);
    assert!(app.overlays.is_empty());
    let mut app = steps_open(sample_steps());
    down(&mut app, 7);
    press(&mut app, KeyCode::Char('d'));
    press(&mut app, KeyCode::Enter);
    press(&mut app, KeyCode::Esc);
    assert!(matches!(
        app.overlays.last(),
        Some(Overlay::ActuatorSteps(_))
    ));
    assert!(screen(&app).contains("senza salvare"), "{}", screen(&app));
    press(&mut app, KeyCode::Enter);
    assert!(app.overlays.is_empty());
}

/// Il selettore delle destinazioni offre «Attuatore» con l'elenco degli
/// attuatori del tenant.
#[test]
fn destination_picker_offers_actuator() {
    const SLOT: Slot = Slot {
        kind: "destination_type",
        target: "destination_number",
        priority: "destination_priority",
        greeting: None,
        label: "Destinazione",
        context: Some(DestinationContext::Route),
        optional: false,
    };
    let choices = DestinationChoices {
        actuators: Some(vec![
            DestinationOption {
                number: "600".to_string(),
                display_name: "Cancello".to_string(),
            },
            DestinationOption {
                number: "601".to_string(),
                display_name: "Garage".to_string(),
            },
        ]),
        ..DestinationChoices::default()
    };
    let value = RuleDestination::new(yggdrasil_ui::server::DestinationType::Actuator, "601");
    let fields = slot_fields(&SLOT, &value, &choices);
    let FieldKind::Select(kinds) = &fields[0].kind else {
        panic!("tipo atteso");
    };
    assert!(
        kinds
            .iter()
            .any(|(key, label)| key == "actuator" && label == "Attuatore"),
        "{kinds:?}"
    );
    assert_eq!(fields[0].value, "actuator");
    let FieldKind::Select(items) = &fields[1].kind else {
        panic!("elenco atteso: {:?}", fields[1]);
    };
    assert_eq!(fields[1].label, "Attuatore");
    assert_eq!(fields[1].value, "601");
    assert!(
        items
            .iter()
            .any(|(key, label)| key == "600" && label.contains("Cancello"))
    );
    // Senza `Actuators: Elenco` il numero si scrive.
    let blind = slot_fields(&SLOT, &value, &DestinationChoices::default());
    assert_eq!(blind[1].kind, FieldKind::Text);
    assert_eq!(blind[1].value, "601");
}

/// Un passo `goto` si modifica con lo stesso selettore.
#[test]
fn steps_goto_form_uses_the_shared_picker() {
    let goto = Step::Goto(yggdrasil_wire::flow::GotoStep {
        destination: yggdrasil_wire::destination::Destination::new(
            yggdrasil_wire::destination::DestinationKind::Extension,
            "101",
        ),
    });
    let mut app = steps_open(vec![goto]);
    press(&mut app, KeyCode::Char('e'));
    let out = screen(&app);
    assert!(out.contains("Destinazione"), "{out}");
    assert!(out.contains("Anna"), "{out}");
    press(&mut app, KeyCode::Enter);
    assert!(matches!(
        &steps(&app)[0],
        Step::Goto(goto) if goto.destination.number == "101"
    ));
}

/// Le impostazioni si modificano senza toccare i passi.
#[test]
fn actuator_edit_sends_settings_without_steps() {
    let mut app = detail_open(AccessLevel::Scrittura, sample_steps());
    let actions = press(&mut app, KeyCode::Char('e'));
    assert!(
        actions.iter().any(|a| matches!(
            a,
            Action::Call {
                op: Op::ActuatorGet { .. },
                ..
            }
        )),
        "{actions:?}"
    );
    reply(&mut app, Fetch::EditForm, to_json(&view(sample_steps())));
    let Some(Overlay::Form(overlay)) = app.overlays.last_mut() else {
        panic!("modulo atteso: {:?}", app.overlays);
    };
    assert!(matches!(overlay.submit, Submit::Actuator(_)));
    assert_eq!(overlay.form.value("name"), "Cancello");
    assert_eq!(overlay.form.value("total_s"), "120");
    overlay.form.field_mut("name").unwrap().value = "Cancello nord".to_string();
    let actions = press(&mut app, KeyCode::Enter);
    let [
        Action::Call {
            purpose,
            op: Op::ActuatorUpdate { id, patch },
        },
    ] = actions.as_slice()
    else {
        panic!("invio atteso: {actions:?}");
    };
    assert_eq!(*purpose, Purpose::Submit);
    assert_eq!(id, "a1");
    assert_eq!(patch.name.as_deref(), Some("Cancello nord"));
    assert_eq!(patch.steps, None);
    assert_eq!(patch.allowed_extensions, Some(vec!["101".to_string()]));
    assert_eq!(patch.external_class, Some(None));
    assert_eq!(patch.error_sound, Some(None));
    assert_eq!(patch.limits, Some(ActuatorLimits { total_s: 120 }));
}

/// «Nuovo attuatore»: numero, nome e descrizione.
#[test]
fn actuator_create_sends_number_name_description() {
    let mut app = tenant(level(AccessLevel::Scrittura));
    open(&mut app, texts::TITLE);
    reply(&mut app, Fetch::List, to_json(&page()));
    press(&mut app, KeyCode::Char('n'));
    type_text(&mut app, "605");
    press(&mut app, KeyCode::Tab);
    type_text(&mut app, "Garage");
    let actions = press(&mut app, KeyCode::Enter);
    let [
        Action::Call {
            op:
                Op::ActuatorCreate {
                    number,
                    name,
                    description,
                },
            ..
        },
    ] = actions.as_slice()
    else {
        panic!("{actions:?}");
    };
    assert_eq!(
        (number.as_str(), name.as_str(), description.as_str()),
        ("605", "Garage", "")
    );
}

/// L'eliminazione rifiutata con `in_use` mostra chi blocca, una riga per
/// voce, per gli attuatori come per le credenziali.
#[test]
fn in_use_error_lists_its_users() {
    let mut app = detail_open(AccessLevel::Scrittura, sample_steps());
    press(&mut app, KeyCode::Char('d'));
    let actions = press(&mut app, KeyCode::Enter);
    let [
        Action::Call {
            purpose,
            op: Op::ActuatorDelete { id },
        },
    ] = actions.as_slice()
    else {
        panic!("{actions:?}");
    };
    assert_eq!(id, "a1");
    let error = ManageError::general("L'attuatore è in uso").with_users(vec![
        "Rotta in entrata sede".to_string(),
        "IVR menu".to_string(),
    ]);
    app.on_reply(*purpose, Err(ClientError::Manage(error)));
    let out = screen(&app);
    assert!(out.contains("L'attuatore è in uso"), "{out}");
    assert!(out.contains("• Rotta in entrata sede"), "{out}");
    assert!(out.contains("• IVR menu"), "{out}");
    press(&mut app, KeyCode::Enter);
    assert!(app.overlays.is_empty());
}

pub(crate) fn run_row(id: &str, outcome: &str) -> RunRow {
    RunRow {
        id: id.to_string(),
        started_at: 1_800_000_000,
        duration_ms: Some(1500),
        outcome: outcome.to_string(),
        caller_number: Some("3•••".to_string()),
        dialed: Some("600".to_string()),
        fallback: false,
    }
}

/// Il registro: elenco, filtro per esito, dettaglio con il percorso dei
/// passi; senza `PersonalData` i corpi non compaiono.
#[test]
fn runs_screen_lists_and_opens_a_run() {
    let mut app = detail_open(AccessLevel::Lettura, sample_steps());
    let actions = press(&mut app, KeyCode::Char('r'));
    let [
        Action::Call {
            purpose: Purpose::Actuator(call),
            op: Op::ActuatorRunsList { id, after, outcome },
        },
    ] = actions.as_slice()
    else {
        panic!("{actions:?}");
    };
    assert_eq!(
        (id.as_str(), after.as_str(), outcome.as_str()),
        ("a1", "", "")
    );
    assert!(matches!(
        app.overlays.last(),
        Some(Overlay::ActuatorRuns(_))
    ));
    app.on_reply(
        Purpose::Actuator(*call),
        Ok(to_json(&RunsPage {
            items: vec![run_row("r1", "failed"), run_row("r2", "completed")],
            next_after: None,
            personal_data: false,
        })),
    );
    let out = screen(&app);
    assert!(out.contains("Fallita"), "{out}");
    assert!(out.contains("Completata"), "{out}");
    assert!(out.contains("1.5 s"), "{out}");
    assert!(out.contains("sono nascosti a chi non ha"), "{out}");
    // Filtro per esito: si rilegge con il codice.
    let actions = press(&mut app, KeyCode::Char('f'));
    assert!(
        matches!(
            actions.as_slice(),
            [Action::Call { op: Op::ActuatorRunsList { outcome, .. }, .. }] if outcome == "running"
        ),
        "{actions:?}"
    );
    let [
        Action::Call {
            purpose: Purpose::Actuator(call),
            ..
        },
    ] = actions.as_slice()
    else {
        panic!();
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
            op: Op::ActuatorRunGet { id, run_id },
        },
    ] = actions.as_slice()
    else {
        panic!("{actions:?}");
    };
    assert_eq!((id.as_str(), run_id.as_str()), ("a1", "r1"));
    let run = run_detail(false);
    app.on_reply(
        Purpose::Actuator(*call),
        Ok(to_json(&RunDetailView {
            run,
            personal_data: false,
        })),
    );
    let out = draw(&app, 100, 50);
    assert!(out.contains("Passo 2 → Allora → passo 1"), "{out}");
    assert!(out.contains("→ 500"), "{out}");
    assert!(out.contains("stato = Nascosto"), "{out}");
    assert!(!out.contains("CORPO-RISERVATO"), "{out}");
    // Senza `PersonalData` il server non manda l'URL: la riga lo dice.
    assert!(out.contains("GET (URL nascosto) → 500"), "{out}");
    assert!(!out.contains("cancello.example"), "{out}");
    press(&mut app, KeyCode::Esc);
    assert!(screen(&app).contains("Fallita"));
    press(&mut app, KeyCode::Esc);
    assert!(app.overlays.is_empty());
}

/// Con `PersonalData: Lettura` la scheda mostra URL, corpo e valori.
#[test]
fn run_detail_with_personal_data_shows_url_and_bodies() {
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
            personal_data: true,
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
    app.on_reply(
        Purpose::Actuator(*call),
        Ok(to_json(&RunDetailView {
            run: run_detail(true),
            personal_data: true,
        })),
    );
    let out = draw(&app, 100, 50);
    assert!(
        out.contains("GET https://cancello.example/apri → 500"),
        "{out}"
    );
    assert!(out.contains("CORPO-RISERVATO"), "{out}");
    assert!(out.contains("stato = chiuso"), "{out}");
    assert!(!out.contains("(URL nascosto)"), "{out}");
}

/// Un'esecuzione fallita sul passo `1.then.0`, come la manda il server:
/// URL, corpo e valori solo con `personal_data`.
pub(crate) fn run_detail(personal_data: bool) -> FlowRunDetail {
    let shown = |value: &str| personal_data.then(|| value.to_string());
    FlowRunDetail {
        summary: FlowRunSummary {
            id: "r1".to_string(),
            started_at: Some(Timestamp(1_800_000_000_000)),
            duration_ms: Some(1500),
            outcome: "failed".to_string(),
            caller_number: Some("3•••".to_string()),
            dialed: Some("600".to_string()),
            fallback: false,
        },
        call_id: "call-1".to_string(),
        ended_at: None,
        destination: None,
        error: Some(yggdrasil_wire::actuators::FlowRunError {
            code: "status".to_string(),
            step: "1.then.0".to_string(),
        }),
        steps: vec![RunStepRow {
            path: "1.then.0".to_string(),
            kind: "http".to_string(),
            started_ms: 0,
            duration_ms: 120,
            result: "error".to_string(),
            error: Some("status".to_string()),
            http: Some(yggdrasil_wire::actuators::HttpRunRow {
                method: "GET".to_string(),
                url: shown("https://cancello.example/apri"),
                status: Some(500),
                bytes: Some(0),
                request_body: None,
                response_body: shown("CORPO-RISERVATO"),
            }),
            branch: None,
            condition_results: Vec::new(),
            vars: vec![yggdrasil_wire::actuators::VarRow {
                name: "stato".to_string(),
                value: shown("chiuso"),
            }],
            script: None,
        }],
    }
}

/// Con `Actuators: Lettura` il tasto `s` apre i passi in sola lettura:
/// si scorrono e si aprono i rami, ma nessun tasto aggiunge, modifica,
/// sposta, elimina o salva; i suggerimenti lo dicono.
#[test]
fn reader_sees_steps_read_only() {
    let mut app = detail_open(AccessLevel::Lettura, sample_steps());
    let out = draw(&app, 120, 30);
    assert!(out.contains("s passi"), "{out}");
    let actions = press(&mut app, KeyCode::Char('s'));
    assert!(
        actions.iter().any(|a| matches!(
            a,
            Action::Call {
                purpose: Purpose::Manage(Section::Actuators, Fetch::DetailForm),
                op: Op::ActuatorGet { id },
            } if id == "a1"
        )),
        "{actions:?}"
    );
    let mut read_only = view(sample_steps());
    read_only.can_write = false;
    reply(&mut app, Fetch::DetailForm, to_json(&read_only));
    assert!(matches!(
        app.overlays.last(),
        Some(Overlay::ActuatorSteps(_))
    ));
    let before = steps(&app);
    let out = draw(&app, 120, 40);
    assert!(out.contains(texts::STEPS_READ_ONLY), "{out}");
    assert!(!out.contains("salva"), "{out}");
    assert!(!out.contains("aggiungi"), "{out}");
    press(&mut app, KeyCode::Down);
    for code in [
        KeyCode::Char('a'),
        KeyCode::Char('A'),
        KeyCode::Char('e'),
        KeyCode::Enter,
        KeyCode::Char('d'),
        KeyCode::Char('K'),
        KeyCode::Char('J'),
        KeyCode::Char('s'),
    ] {
        let actions = press(&mut app, code);
        assert!(actions.is_empty(), "{code:?}: {actions:?}");
        assert!(
            matches!(app.overlays.last(), Some(Overlay::ActuatorSteps(_))),
            "{code:?}"
        );
        let out = draw(&app, 120, 40);
        assert!(!out.contains("conferma"), "{code:?}: {out}");
        assert!(!out.contains("applica"), "{code:?}: {out}");
    }
    assert_eq!(steps(&app), before);
    press(&mut app, KeyCode::Esc);
    assert!(!matches!(
        app.overlays.last(),
        Some(Overlay::ActuatorSteps(_))
    ));
}
