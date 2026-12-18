//! Instradamenti dinamici nella TUI (Fase 5, pezzo 3, spec §18): menu
//! accanto agli attuatori, elenco, scheda con ripiego, `problems` e
//! `open_ends`, l'editor ad albero comune in modalità instradamento
//! (riquadro dell'avviso del §17.1, rami aperti segnati con `!` e una riga
//! in fondo, metodo che scrive segnato), impostazioni col selettore
//! condiviso per il ripiego, registro con «Ripiego», selettore delle
//! destinazioni e rotte in entrata con le scelte comuni, etichetta del
//! portafoglio.

use crossterm::event::KeyCode;
use serde_json::{Value, json};

use crate::common::{draw, env, open, press, screen, to_json, type_text};
use yggdrasil_tui::ui::actuator_steps::TreeRow;
use yggdrasil_tui::ui::destination::{Slot, slot_fields};
use yggdrasil_tui::ui::flow_steps::FlowMode;
use yggdrasil_tui::ui::{
    Action, App, ConnectOutcome, Fetch, FieldKind, Overlay, Purpose, Section, Submit,
};
use yggdrasil_tui::{Identity, Op, Permissions, ServiceMode};
use yggdrasil_ui::call_apps::DestinationContext;
use yggdrasil_ui::dynamic_routes as texts;
use yggdrasil_ui::server::{
    AccessLevel, DestinationChoices, DestinationOption, DestinationType, DynamicRouteDetail,
    DynamicRouteEditorView, DynamicRouteRow, DynamicRoutesPage, FlowRunDetail, InboundFormOptions,
    InboundRouteList, RuleDestination, RunDetailView, RunRow, RunsPage, SecretChoice,
};
use yggdrasil_wire::actuators::{FlowLimits, FlowRunSummary, HttpRunRow, RunStepRow};
use yggdrasil_wire::destination::{Destination, DestinationKind};
use yggdrasil_wire::flow::{
    CondOp, Condition, GotoStep, HttpMethod, HttpStep, IfStep, Match, Step, WaitStep,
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
        dynamic_routes: level,
        ..Permissions::default()
    }
}

fn option(number: &str, name: &str) -> DestinationOption {
    DestinationOption {
        number: number.to_string(),
        display_name: name.to_string(),
    }
}

fn queue_600() -> Destination {
    Destination::new(DestinationKind::Queue, "600")
}

fn http_post() -> Step {
    Step::Http(HttpStep {
        method: HttpMethod::Post,
        url: "https://crm.example/cerca".to_string(),
        headers: Vec::new(),
        auth: None,
        body: None,
        timeout_s: None,
        any_status: false,
        status_var: None,
        extract: Vec::new(),
        on_error: Vec::new(),
    })
}

fn branch(then: Vec<Step>, else_: Vec<Step>) -> Step {
    Step::If(IfStep {
        match_: Match::All,
        conditions: vec![Condition {
            var: "moroso".to_string(),
            op: CondOp::Eq,
            value: Some("true".to_string()),
        }],
        then,
        else_,
    })
}

fn goto(kind: DestinationKind, number: &str) -> Step {
    Step::Goto(GotoStep {
        destination: Destination::new(kind, number),
    })
}

/// 0 `http` POST, 1 `if` con «Allora» che va all'interno 101 e
/// «Altrimenti» che aspetta: il ramo `1.else` resta aperto.
fn sample_steps() -> Vec<Step> {
    vec![
        http_post(),
        branch(
            vec![goto(DestinationKind::Extension, "101")],
            vec![Step::Wait(WaitStep { seconds: 1 })],
        ),
    ]
}

fn choices() -> DestinationChoices {
    DestinationChoices {
        extensions: Some(vec![option("101", "Anna")]),
        queues: Some(vec![option("600", "Recupero crediti")]),
        dynamic_routes: Some(vec![option("moroso", ""), option("capo", "")]),
        ..DestinationChoices::default()
    }
}

fn view(steps: Vec<Step>) -> DynamicRouteEditorView {
    DynamicRouteEditorView {
        detail: DynamicRouteDetail {
            id: "r1".to_string(),
            name: "moroso".to_string(),
            description: "Morosi al recupero crediti".to_string(),
            enabled: true,
            fallback: queue_600(),
            external_class: None,
            limits: FlowLimits { total_s: 120 },
            open_ends: texts::open_ends(&steps),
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
        choices: choices(),
    }
}

fn page() -> DynamicRoutesPage {
    DynamicRoutesPage {
        items: vec![DynamicRouteRow {
            id: "r1".to_string(),
            name: "moroso".to_string(),
            description: String::new(),
            enabled: true,
            fallback: queue_600(),
            steps_count: 2,
            last_outcome: Some("failed".to_string()),
        }],
        next_after: None,
        can_write: true,
        choices: Some(choices()),
    }
}

fn reply(app: &mut App, fetch: Fetch, value: Value) -> Vec<Action> {
    app.on_reply(Purpose::Manage(Section::DynamicRoutes, fetch), Ok(value))
}

/// La scheda dell'instradamento `moroso` aperta, con i passi `steps`.
fn detail_open(access: AccessLevel, steps: Vec<Step>) -> App {
    let mut app = tenant(level(access));
    open(&mut app, Section::DynamicRoutes.label());
    reply(&mut app, Fetch::List, to_json(&page()));
    let actions = press(&mut app, KeyCode::Enter);
    assert!(
        actions.iter().any(|a| matches!(
            a,
            Action::Call { op: Op::DynamicRouteGet { id }, .. } if id == "r1"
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
                purpose: Purpose::Manage(Section::DynamicRoutes, Fetch::DetailForm),
                op: Op::DynamicRouteGet { id },
            } if id == "r1"
        )),
        "{actions:?}"
    );
    reply(&mut app, Fetch::DetailForm, to_json(&view(steps)));
    match app.overlays.last() {
        Some(Overlay::ActuatorSteps(screen)) => assert_eq!(screen.mode(), FlowMode::DynamicRoute),
        other => panic!("editor atteso: {other:?}"),
    }
    app
}

fn rows(app: &App) -> Vec<TreeRow> {
    match app.overlays.last() {
        Some(Overlay::ActuatorSteps(screen)) => screen.rows(),
        other => panic!("editor atteso: {other:?}"),
    }
}

fn marked(app: &App) -> Vec<String> {
    rows(app)
        .into_iter()
        .filter(|row| row.open_end)
        .map(|row| row.path)
        .collect()
}

fn form_of(app: &App) -> &yggdrasil_tui::ui::Form {
    match app.overlays.last() {
        Some(Overlay::Form(overlay)) => &overlay.form,
        other => panic!("atteso un modulo, ottenuto {other:?}"),
    }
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
    panic!("il fuoco non arriva a {field}");
}

fn choose(app: &mut App, field: &str, wanted: &str) {
    focus(app, field);
    for _ in 0..64 {
        if form_of(app).value(field) == wanted {
            return;
        }
        press(app, KeyCode::Right);
    }
    panic!("scelta {wanted} assente in {field}");
}

/// Il testo del riquadro dell'avviso a video: le righe fra i due bordi
/// doppi («││»), unite con uno spazio.
fn notice_text(out: &str) -> String {
    out.lines()
        .filter_map(|line| {
            let start = line.find("││")? + "││".len();
            let end = line.rfind("││")?;
            (end > start).then(|| line[start..end].trim().to_string())
        })
        .collect::<Vec<_>>()
        .join(" ")
}

// --------------------------------------------------------------- test ----

/// La voce sta subito dopo «Attuatori», solo con `DynamicRoutes: Elenco`.
#[test]
fn dynamic_routes_menu_entry_follows_actuators() {
    let app = tenant(Permissions {
        actuators: AccessLevel::Elenco,
        dynamic_routes: AccessLevel::Elenco,
        ..Permissions::default()
    });
    let labels = app.menu_labels();
    let actuators = labels
        .iter()
        .position(|label| *label == Section::Actuators.label())
        .expect("attuatori");
    assert_eq!(
        labels.get(actuators + 1),
        Some(&Section::DynamicRoutes.label()),
        "{labels:?}"
    );
    let app = tenant(Permissions {
        actuators: AccessLevel::Elenco,
        ..Permissions::default()
    });
    assert!(!app.menu_labels().contains(&Section::DynamicRoutes.label()));
}

/// Elenco con il ripiego in italiano; scheda con ripiego, `problems`, rami
/// aperti e passi ad albero col segno `!`.
#[test]
fn route_detail_shows_fallback_problems_and_open_ends() {
    let mut app = tenant(level(AccessLevel::Lettura));
    open(&mut app, Section::DynamicRoutes.label());
    reply(&mut app, Fetch::List, to_json(&page()));
    let out = screen(&app);
    assert!(out.contains("moroso"), "{out}");
    assert!(out.contains("Coda 600"), "{out}");
    assert!(out.contains("Fallita"), "{out}");
    press(&mut app, KeyCode::Enter);
    reply(&mut app, Fetch::Detail(0), to_json(&view(sample_steps())));
    let out = draw(&app, 140, 60);
    assert!(out.contains(texts::FIELD_FALLBACK), "{out}");
    assert!(out.contains("Coda 600"), "{out}");
    assert!(out.contains("non esiste più"), "{out}");
    assert!(out.contains(texts::OPEN_ENDS_TITLE), "{out}");
    assert!(
        out.contains("Passo 2 → Altrimenti: finisce senza destinazione"),
        "{out}"
    );
    assert!(out.contains("! 1. Attesa"), "{out}");
    assert!(out.contains(texts::WRITES_BADGE), "{out}");
}

/// L'editor in modalità instradamento: riquadro dell'avviso in cima, rami
/// aperti col segno `!` e la riga in fondo, ricalcolati a ogni modifica,
/// `Scrive?` sul passo POST; il salvataggio manda la lista intera con
/// l'operazione degli instradamenti.
#[test]
fn route_editor_shows_notice_and_open_ends() {
    let mut app = steps_open(sample_steps());
    let out = draw(&app, 120, 50);
    assert!(out.contains(texts::NOTICE_TITLE), "{out}");
    assert!(out.contains("ogni chiamata in arrivo"), "{out}");
    // L'avviso intero, fino all'ultima frase, a larghezza normale e sul
    // terminale più stretto ammesso (80 colonne) fino a 120: l'altezza del riquadro
    // segue le righe a capo.
    assert!(
        notice_text(&out).contains("servizio esterno che non risponde."),
        "{out}"
    );
    for width in 80..=120 {
        let narrow = draw(&app, width, 40);
        assert!(narrow.contains(texts::NOTICE_TITLE), "{narrow}");
        assert!(
            notice_text(&narrow).contains("servizio esterno che non risponde."),
            "{width} colonne:\n{narrow}"
        );
    }
    assert!(out.contains(texts::WRITES_BADGE), "{out}");
    assert!(
        out.contains("Passo 2 → Altrimenti: finisce senza destinazione"),
        "{out}"
    );
    assert_eq!(marked(&app), vec!["1.else.0".to_string()]);
    // Via l'attesa: il ramo vuoto resta aperto e il segno passa al ramo.
    let paths: Vec<String> = rows(&app).into_iter().map(|row| row.path).collect();
    let index = paths.iter().position(|path| path == "1.else.0").unwrap();
    for _ in 0..index {
        press(&mut app, KeyCode::Down);
    }
    press(&mut app, KeyCode::Char('d'));
    press(&mut app, KeyCode::Enter);
    assert_eq!(marked(&app), vec!["1.else".to_string()]);
    // Salva: la lista intera con l'operazione degli instradamenti.
    let actions = press(&mut app, KeyCode::Char('s'));
    let [
        Action::Call {
            purpose: Purpose::Actuator(call),
            op: Op::DynamicRouteUpdate { id, patch },
        },
    ] = actions.as_slice()
    else {
        panic!("{actions:?}");
    };
    assert_eq!(id, "r1");
    assert_eq!(patch.fallback, None);
    let saved = patch.steps.clone().expect("passi");
    assert_eq!(saved.len(), 2);
    app.on_reply(Purpose::Actuator(*call), Ok(json!([])));
    assert!(screen(&app).contains(texts::STEPS_SAVED_DONE));
}

/// Nella modalità attuatore niente segni dei rami aperti: una lista che
/// finisce senza «Vai a» cade sull'audio d'errore, non su un ripiego.
#[test]
fn actuator_editor_has_no_open_end_marks() {
    use yggdrasil_ui::server::{ActuatorDetail, ActuatorEditorView, ActuatorLimits};
    let screen = yggdrasil_tui::ui::flow_steps::StepsScreen::open(ActuatorEditorView {
        detail: ActuatorDetail {
            id: "a1".to_string(),
            number: "600".to_string(),
            name: "Cancello".to_string(),
            description: String::new(),
            enabled: true,
            allowed_extensions: Vec::new(),
            external_class: None,
            error_sound: None,
            limits: ActuatorLimits { total_s: 120 },
            steps: sample_steps(),
            problems: Vec::new(),
            created_at: None,
            updated_at: None,
        },
        can_write: true,
        can_use_secrets: true,
        secrets: None,
        choices: choices(),
    });
    assert_eq!(screen.mode(), FlowMode::Actuator);
    assert!(screen.rows().iter().all(|row| !row.open_end));
    let route = yggdrasil_tui::ui::flow_steps::StepsScreen::open_route(view(sample_steps()));
    assert_eq!(route.mode(), FlowMode::DynamicRoute);
    assert!(route.rows().iter().any(|row| row.open_end));
}

/// Il selettore delle destinazioni offre «Instradamento dinamico» con
/// l'elenco degli instradamenti; senza l'elenco il nome si scrive.
#[test]
fn destination_picker_offers_dynamic_route() {
    const SLOT: Slot = Slot {
        kind: "destination_type",
        target: "destination_number",
        priority: "destination_priority",
        greeting: None,
        label: "Destinazione",
        context: Some(DestinationContext::Route),
        optional: false,
    };
    let value = RuleDestination::new(DestinationType::DynamicRoute, "capo");
    let fields = slot_fields(&SLOT, &value, &choices());
    let FieldKind::Select(kinds) = &fields[0].kind else {
        panic!("tipo atteso");
    };
    assert!(
        kinds
            .iter()
            .any(|(key, label)| key == "dynamic_route" && label == "Instradamento dinamico"),
        "{kinds:?}"
    );
    let FieldKind::Select(items) = &fields[1].kind else {
        panic!("elenco atteso: {:?}", fields[1]);
    };
    assert_eq!(fields[1].value, "capo");
    assert!(items.iter().any(|(key, _)| key == "moroso"), "{items:?}");
    let blind = slot_fields(&SLOT, &value, &DestinationChoices::default());
    assert_eq!(blind[1].kind, FieldKind::Text);
    assert_eq!(blind[1].value, "capo");
}

/// La rotta in entrata usa le scelte comuni: instradamenti e attuatori
/// dall'elenco, e la destinazione scelta parte nell'invio.
#[test]
fn inbound_route_uses_shared_choices() {
    let mut app = tenant(Permissions::all(AccessLevel::Scrittura));
    open(&mut app, "Rotte entrata");
    app.on_reply(
        Purpose::Manage(Section::InboundRoutes, Fetch::List),
        Ok(to_json(&InboundRouteList {
            rows: Vec::new(),
            trunks_visible: true,
        })),
    );
    let actions = press(&mut app, KeyCode::Char('n'));
    assert!(
        actions.iter().any(|a| matches!(
            a,
            Action::Call {
                op: Op::InboundRouteOptions,
                ..
            }
        )),
        "{actions:?}"
    );
    let options = InboundFormOptions {
        trunks: None,
        choices: DestinationChoices {
            actuators: Some(vec![option("690", "Cancello")]),
            ..choices()
        },
    };
    app.on_reply(
        Purpose::Manage(Section::InboundRoutes, Fetch::NewForm),
        Ok(to_json(&options)),
    );
    type_text(&mut app, "principale");
    choose(&mut app, "destination_type", "actuator");
    match form_of(&app).field("destination_number").map(|f| &f.kind) {
        Some(FieldKind::Select(items)) => {
            assert!(items.iter().any(|(key, _)| key == "690"), "{items:?}");
        }
        other => panic!("elenco atteso: {other:?}"),
    }
    choose(&mut app, "destination_type", "dynamic_route");
    match form_of(&app).field("destination_number").map(|f| &f.kind) {
        Some(FieldKind::Select(items)) => {
            assert!(items.iter().any(|(key, _)| key == "moroso"), "{items:?}");
        }
        other => panic!("elenco atteso: {other:?}"),
    }
    choose(&mut app, "destination_number", "capo");
    let actions = press(&mut app, KeyCode::Enter);
    let [
        Action::Call {
            op: Op::InboundRouteCreate { input },
            ..
        },
    ] = actions.as_slice()
    else {
        panic!("{actions:?}");
    };
    assert_eq!(
        (
            input.destination_type.as_str(),
            input.destination_number.as_str()
        ),
        ("dynamic_route", "capo")
    );
}

/// «Nuovo instradamento»: nome, descrizione e ripiego col selettore
/// condiviso; nasce con un solo «Vai a» verso il ripiego.
#[test]
fn route_create_sends_name_and_fallback() {
    let mut app = tenant(level(AccessLevel::Scrittura));
    open(&mut app, Section::DynamicRoutes.label());
    reply(&mut app, Fetch::List, to_json(&page()));
    let actions = press(&mut app, KeyCode::Char('n'));
    assert!(
        actions.iter().any(|a| matches!(
            a,
            Action::Call {
                op: Op::DynamicRoutesList { .. },
                ..
            }
        )),
        "{actions:?}"
    );
    reply(&mut app, Fetch::NewForm, to_json(&page()));
    type_text(&mut app, "capo2");
    choose(&mut app, "fallback_type", "queue");
    choose(&mut app, "fallback_number", "600");
    let actions = press(&mut app, KeyCode::Enter);
    let [
        Action::Call {
            purpose: Purpose::Submit,
            op: Op::DynamicRouteCreate { input },
        },
    ] = actions.as_slice()
    else {
        panic!("{actions:?}");
    };
    assert_eq!(input.name, "capo2");
    assert_eq!(input.fallback, queue_600());
    assert_eq!(
        input.steps,
        vec![Step::Goto(GotoStep {
            destination: queue_600()
        })]
    );
}

/// Le impostazioni: ripiego, classe e tempo, senza passi né nome.
#[test]
fn route_edit_sends_settings_without_steps() {
    let mut app = detail_open(AccessLevel::Scrittura, sample_steps());
    let actions = press(&mut app, KeyCode::Char('e'));
    assert!(
        actions.iter().any(|a| matches!(
            a,
            Action::Call {
                op: Op::DynamicRouteGet { .. },
                ..
            }
        )),
        "{actions:?}"
    );
    reply(&mut app, Fetch::EditForm, to_json(&view(sample_steps())));
    let Some(Overlay::Form(overlay)) = app.overlays.last() else {
        panic!("modulo atteso: {:?}", app.overlays);
    };
    assert!(matches!(overlay.submit, Submit::DynamicRoute(_)));
    assert_eq!(overlay.form.value("fallback_type"), "queue");
    assert_eq!(overlay.form.value("fallback_number"), "600");
    assert!(overlay.form.field("name").is_none());
    choose(&mut app, "fallback_type", "extension");
    choose(&mut app, "fallback_number", "101");
    let actions = press(&mut app, KeyCode::Enter);
    let [
        Action::Call {
            purpose: Purpose::Submit,
            op: Op::DynamicRouteUpdate { id, patch },
        },
    ] = actions.as_slice()
    else {
        panic!("invio atteso: {actions:?}");
    };
    assert_eq!(id, "r1");
    assert_eq!(
        patch.fallback,
        Some(Destination::new(DestinationKind::Extension, "101"))
    );
    assert_eq!(patch.steps, None);
    assert_eq!(patch.external_class, Some(None));
    assert_eq!(patch.limits, Some(FlowLimits { total_s: 120 }));
    assert_eq!(
        patch.description.as_deref(),
        Some("Morosi al recupero crediti")
    );
}

fn run_row(id: &str, fallback: bool) -> RunRow {
    RunRow {
        id: id.to_string(),
        started_at: 1_800_000_000,
        duration_ms: Some(1500),
        outcome: "completed".to_string(),
        caller_number: Some("3•••".to_string()),
        dialed: Some("0612000700".to_string()),
        fallback,
    }
}

/// Il registro dell'instradamento: colonna «Ripiego», e nel dettaglio il
/// ripiego e la destinazione in italiano; URL nascosto senza
/// `PersonalData`.
#[test]
fn route_runs_show_the_fallback() {
    let mut app = detail_open(AccessLevel::Lettura, sample_steps());
    let actions = press(&mut app, KeyCode::Char('r'));
    let [
        Action::Call {
            purpose: Purpose::Actuator(call),
            op: Op::DynamicRouteRunsList { id, .. },
        },
    ] = actions.as_slice()
    else {
        panic!("{actions:?}");
    };
    assert_eq!(id, "r1");
    app.on_reply(
        Purpose::Actuator(*call),
        Ok(to_json(&RunsPage {
            items: vec![run_row("x1", true), run_row("x2", false)],
            next_after: None,
            personal_data: false,
        })),
    );
    let out = draw(&app, 120, 40);
    assert!(out.contains(texts::COL_FALLBACK), "{out}");
    assert!(out.contains(texts::FALLBACK_YES), "{out}");
    let actions = press(&mut app, KeyCode::Enter);
    let [
        Action::Call {
            purpose: Purpose::Actuator(call),
            op: Op::DynamicRouteRunGet { run_id, .. },
        },
    ] = actions.as_slice()
    else {
        panic!("{actions:?}");
    };
    assert_eq!(run_id, "x1");
    let detail = RunDetailView {
        run: FlowRunDetail {
            summary: FlowRunSummary {
                id: "x1".to_string(),
                outcome: "completed".to_string(),
                started_at: None,
                duration_ms: Some(1500),
                caller_number: None,
                dialed: None,
                fallback: true,
            },
            call_id: "1700000000.1".to_string(),
            ended_at: None,
            destination: Some(queue_600()),
            error: None,
            steps: vec![RunStepRow {
                path: "0".to_string(),
                kind: "http".to_string(),
                started_ms: 0,
                result: "ok".to_string(),
                duration_ms: 100,
                error: None,
                branch: None,
                condition_results: Vec::new(),
                http: Some(HttpRunRow {
                    method: "POST".to_string(),
                    url: None,
                    status: Some(200),
                    bytes: Some(12),
                    request_body: None,
                    response_body: None,
                }),
                vars: Vec::new(),
                script: None,
            }],
        },
        personal_data: false,
    };
    app.on_reply(Purpose::Actuator(*call), Ok(to_json(&detail)));
    let out = draw(&app, 120, 40);
    assert!(out.contains("Coda 600"), "{out}");
    assert!(out.contains(texts::COL_FALLBACK), "{out}");
    assert!(
        out.contains(yggdrasil_ui::actuators::RUN_URL_HIDDEN),
        "{out}"
    );
}

/// Il portafoglio chiama per nome chi usa una credenziale.
#[test]
fn vault_used_by_names_a_dynamic_route() {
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
                kind: "dynamic_route".to_string(),
                name: "moroso".to_string(),
            }],
            can_write: false,
        })),
    );
    let out = screen(&app);
    assert!(out.contains("Instradamento dinamico moroso"), "{out}");
}

/// Con `DynamicRoutes: Lettura` il tasto `s` apre i passi in sola lettura.
#[test]
fn route_reader_sees_steps_read_only() {
    let mut app = detail_open(AccessLevel::Lettura, sample_steps());
    let actions = press(&mut app, KeyCode::Char('s'));
    assert!(
        actions.iter().any(|a| matches!(
            a,
            Action::Call {
                purpose: Purpose::Manage(Section::DynamicRoutes, Fetch::DetailForm),
                op: Op::DynamicRouteGet { id },
            } if id == "r1"
        )),
        "{actions:?}"
    );
    let mut read_only = view(sample_steps());
    read_only.can_write = false;
    reply(&mut app, Fetch::DetailForm, to_json(&read_only));
    let out = draw(&app, 120, 40);
    assert!(
        out.contains(yggdrasil_ui::actuators::STEPS_READ_ONLY),
        "{out}"
    );
    for code in [KeyCode::Char('a'), KeyCode::Char('d'), KeyCode::Char('s')] {
        assert!(press(&mut app, code).is_empty(), "{code:?}");
    }
    let out = draw(&app, 120, 40);
    assert!(!out.contains("conferma"), "{out}");
    assert!(!rows(&app).is_empty());
}
