//! Webhook nella TUI (Fase 4, pezzo 9, Task 7): l'elenco nella scheda
//! dell'applicazione, la finestra del webhook con stato, registro e filtro,
//! il dettaglio di una consegna con il corpo nascosto, il segreto mostrato
//! una sola volta e le reti interne nella sicurezza della piattaforma. Tutto
//! a 80×24.

use std::path::PathBuf;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use serde_json::Value;

use yggdrasil_tui::ui::webhooks::{WebhookCall, WebhookDone};
use yggdrasil_tui::ui::{
    Action, App, ConnectOutcome, Env, Fetch, Overlay, Purpose, Section, security::SecurityTab,
};
use yggdrasil_tui::{ClientError, Identity, InitSystem, LogPaths, Op, Permissions, ServiceMode};
use yggdrasil_ui::applications as app_texts;
use yggdrasil_ui::server::{
    AccessLevel, ApplicationDetail, ApplicationRow, ApplicationsView, AttemptView,
    CreatedSecretView, DeliveriesPage, DeliveryDetailView, DeliveryRow, EventChoice, GrantView,
    ManageError, ModuleView, WebhookDetail, WebhookNetworkRow, WebhookRow, WebhooksView,
};
use yggdrasil_ui::webhooks as texts;

const SECRET: &str = "whsec_Zq8mWc4LkP2vN7xR1tB9yH3sD6fG0jK5aE8uQ2wZq8mWc4LkP2vN7xR1tB9y";
const QUERY: &str = "token=querysegreta";

fn env() -> Env {
    Env {
        is_root: true,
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

fn json<T: serde::Serialize>(value: &T) -> Value {
    serde_json::to_value(value).expect("json")
}

fn tenant(applications: AccessLevel) -> App {
    let mut app = App::new(env());
    app.start();
    app.on_connect(ConnectOutcome::Connected(ServiceMode::Normal));
    app.on_login(Ok(Identity::Tenant {
        must_change_password: false,
        tenant: "acme".into(),
        username: "mario".into(),
        permissions: Permissions {
            applications,
            ..Permissions::default()
        },
    }));
    app
}

fn only_op(actions: &[Action]) -> (Purpose, Op) {
    match actions {
        [Action::Call { purpose, op }] => (*purpose, op.clone()),
        other => panic!("atteso un solo comando, ottenuto {other:?}"),
    }
}

fn application(can_act: bool) -> ApplicationRow {
    ApplicationRow {
        id: "app-1".into(),
        name: "crm".into(),
        description: None,
        active: true,
        grants: vec![GrantView {
            module: "Cdr".into(),
            level: AccessLevel::Lettura,
        }],
        active_tokens: 0,
        last_used_unix: None,
        created_unix: 0,
        updated_unix: 0,
        created_by: "mario".into(),
        can_act,
    }
}

fn modules() -> Vec<ModuleView> {
    vec![ModuleView {
        module: "Cdr".into(),
        label: "Cdr".into(),
        description: String::new(),
        max_level: AccessLevel::Lettura,
    }]
}

fn webhook_row(status: &str) -> WebhookRow {
    WebhookRow {
        id: "w1".into(),
        url_display: "https://crm.example.com/hook".into(),
        events_count: 2,
        groups: vec!["call".into()],
        status: status.into(),
        last_delivery_at: Some(1_765_000_000),
        last_delivery_ok: Some(false),
    }
}

fn choices() -> Vec<EventChoice> {
    vec![
        EventChoice {
            name: "call.ended".into(),
            allowed: true,
            reason: None,
        },
        EventChoice {
            name: "call.started".into(),
            allowed: true,
            reason: None,
        },
        EventChoice {
            name: "cdr.created".into(),
            allowed: false,
            reason: Some("serve Cdr".into()),
        },
    ]
}

fn webhooks_view(can_act: bool, rows: Vec<WebhookRow>) -> WebhooksView {
    WebhooksView {
        webhooks: rows,
        choices: choices(),
        can_act,
    }
}

fn webhook_detail(status: &str, can_act: bool) -> WebhookDetail {
    WebhookDetail {
        row: webhook_row(status),
        application_name: "crm".into(),
        url: format!("https://crm.example.com/hook?{QUERY}"),
        description: Some("Il CRM".into()),
        events: vec!["call.*".into()],
        enabled: status != "disabled",
        suspended_at: (status == "suspended").then_some(1_765_000_000),
        previous_secret_expires_at: Some(1_765_086_400),
        choices: choices(),
        can_act,
    }
}

fn delivery_row(id: &str, status: &str) -> DeliveryRow {
    DeliveryRow {
        id: id.into(),
        kind: "event".into(),
        event_type: "call.ended".into(),
        status: status.into(),
        created_at: 1_765_000_000,
        next_attempt_at: None,
        attempts_count: 3,
        last_status_code: Some(500),
        last_error: Some("http_status".into()),
    }
}

fn delivery_detail(hidden: bool, can_retry: bool) -> DeliveryDetailView {
    DeliveryDetailView {
        row: delivery_row("d1", "failed"),
        attempts: vec![
            AttemptView {
                at: 1_765_000_000,
                duration_ms: 120,
                status_code: Some(500),
                error: Some("http_status".into()),
            },
            AttemptView {
                at: 1_765_000_600,
                duration_ms: 5_000,
                status_code: None,
                error: Some("timeout".into()),
            },
        ],
        error: None,
        payload: (!hidden).then(|| "{\n  \"type\": \"call.ended\"\n}".to_string()),
        payload_hidden: hidden,
        can_retry,
    }
}

/// Entra in Applicazioni, apre la scheda di `crm` con i suoi webhook.
fn open_application(app: &mut App, can_act: bool, view: WebhooksView) {
    let index = app
        .menu_labels()
        .iter()
        .position(|label| *label == app_texts::TITLE)
        .expect("voce nel menu");
    for _ in 0..index {
        press(app, KeyCode::Down);
    }
    press(app, KeyCode::Enter);
    press(app, KeyCode::Tab);
    let section = |fetch| Purpose::Manage(Section::Applications, fetch);
    let list = ApplicationsView {
        applications: vec![application(can_act)],
        next_cursor: None,
        modules: modules(),
        can_write: can_act,
    };
    app.on_reply(section(Fetch::List), Ok(json(&list)));
    let actions = press(app, KeyCode::Enter);
    // La scheda chiede anche i webhook.
    assert!(
        actions.iter().any(|action| matches!(
            action,
            Action::Call { op: Op::WebhooksList { app_id }, .. } if app_id == "app-1"
        )),
        "{actions:?}"
    );
    let detail = ApplicationDetail {
        application: application(can_act),
        tokens: Vec::new(),
        modules: modules(),
        can_write: can_act,
    };
    app.on_reply(section(Fetch::Detail(0)), Ok(json(&detail)));
    app.on_reply(section(Fetch::More(0, 0)), Ok(json(&view)));
    // La scheda è più alta del terminale: la sezione dei webhook è in fondo.
    for _ in 0..12 {
        press(app, KeyCode::Down);
    }
}

/// Apre la finestra dei webhook con `w` e risponde con l'elenco.
fn open_window(app: &mut App, view: &WebhooksView) {
    let actions = press(app, KeyCode::Char('w'));
    let (purpose, op) = only_op(&actions);
    assert_eq!(purpose, Purpose::Webhooks(WebhookCall::List(0)));
    assert_eq!(
        op,
        Op::WebhooksList {
            app_id: "app-1".into()
        }
    );
    app.on_reply(purpose, Ok(json(view)));
}

/// Dalla finestra: apre il webhook e risponde con scheda e registro.
fn open_webhook(app: &mut App, detail: &WebhookDetail, deliveries: Vec<DeliveryRow>) {
    let actions = press(app, KeyCode::Enter);
    assert_eq!(actions.len(), 2, "{actions:?}");
    let Action::Call { purpose, op } = &actions[0] else {
        panic!("{actions:?}");
    };
    assert_eq!(*purpose, Purpose::Webhooks(WebhookCall::Detail(1)));
    assert_eq!(
        *op,
        Op::WebhookGet {
            app_id: "app-1".into(),
            webhook_id: "w1".into()
        }
    );
    app.on_reply(*purpose, Ok(json(detail)));
    let Action::Call { purpose, op } = &actions[1] else {
        panic!("{actions:?}");
    };
    assert_eq!(
        *purpose,
        Purpose::Webhooks(WebhookCall::Deliveries(1, false))
    );
    assert_eq!(
        *op,
        Op::WebhookDeliveries {
            app_id: "app-1".into(),
            webhook_id: "w1".into(),
            status: String::new(),
            after: String::new(),
        }
    );
    app.on_reply(
        *purpose,
        Ok(json(&DeliveriesPage {
            items: deliveries,
            next_after: None,
        })),
    );
}

#[test]
fn application_card_lists_the_webhooks_without_the_query() {
    let mut app = tenant(AccessLevel::Scrittura);
    let mut row = webhook_row("active");
    row.url_display = "https://crm.example.com/hook".into();
    open_application(&mut app, true, webhooks_view(true, vec![row]));
    let out = screen(&app);
    assert!(out.contains(texts::SECTION_TITLE), "{out}");
    assert!(out.contains("https://crm.example.com/hook"), "{out}");
    assert!(out.contains("Attivo"), "{out}");
    assert!(out.contains("2 eventi"), "{out}");
    assert!(!out.contains("querysegreta"), "{out}");
    // Il tasto per aprirli è fra quelli della scheda.
    assert!(out.contains("webhook"), "{out}");
}

#[test]
fn empty_application_card_says_no_webhooks() {
    let mut app = tenant(AccessLevel::Scrittura);
    open_application(&mut app, true, webhooks_view(true, Vec::new()));
    let out = screen(&app);
    assert!(out.contains(texts::NO_WEBHOOKS), "{out}");
}

#[test]
fn window_shows_the_webhook_state_log_and_filter() {
    let mut app = tenant(AccessLevel::Scrittura);
    let view = webhooks_view(true, vec![webhook_row("active")]);
    open_application(&mut app, true, view.clone());
    open_window(&mut app, &view);
    let out = screen(&app);
    assert!(out.contains("https://crm.example.com/hook"), "{out}");
    assert!(out.contains("Attivo"), "{out}");

    open_webhook(
        &mut app,
        &webhook_detail("suspended", true),
        vec![
            delivery_row("d1", "failed"),
            delivery_row("d2", "delivered"),
        ],
    );
    let out = screen(&app);
    assert!(out.contains("Sospeso"), "{out}");
    assert!(out.contains(texts::SUSPENDED_TITLE), "{out}");
    assert!(out.contains("call.ended"), "{out}");
    assert!(out.contains("Fallita"), "{out}");
    assert!(out.contains("Consegnata"), "{out}");
    assert!(out.contains("HTTP 500"), "{out}");
    assert!(out.contains("riattiva"), "{out}");
    // Mai la query dell'URL, né un segreto.
    assert!(!out.contains("querysegreta"), "{out}");
    assert!(!out.contains("whsec_"), "{out}");

    // Il filtro: «f» passa allo stato successivo e rilegge il registro.
    let actions = press(&mut app, KeyCode::Char('f'));
    let (purpose, op) = only_op(&actions);
    assert_eq!(
        purpose,
        Purpose::Webhooks(WebhookCall::Deliveries(2, false))
    );
    assert_eq!(
        op,
        Op::WebhookDeliveries {
            app_id: "app-1".into(),
            webhook_id: "w1".into(),
            status: "pending".into(),
            after: String::new(),
        }
    );
    // Una risposta della lettura di prima si scarta.
    app.on_reply(
        Purpose::Webhooks(WebhookCall::Deliveries(1, false)),
        Ok(json(&DeliveriesPage {
            items: vec![delivery_row("d9", "failed")],
            next_after: None,
        })),
    );
    app.on_reply(
        purpose,
        Ok(json(&DeliveriesPage {
            items: Vec::new(),
            next_after: None,
        })),
    );
    let out = screen(&app);
    assert!(out.contains(texts::NO_DELIVERIES), "{out}");
    assert!(out.contains("In coda"), "{out}");
}

#[test]
fn delivery_detail_hides_the_body_without_personal_data() {
    let mut app = tenant(AccessLevel::Scrittura);
    let view = webhooks_view(true, vec![webhook_row("active")]);
    open_application(&mut app, true, view.clone());
    open_window(&mut app, &view);
    open_webhook(
        &mut app,
        &webhook_detail("active", true),
        vec![delivery_row("d1", "failed")],
    );
    let actions = press(&mut app, KeyCode::Enter);
    let (purpose, op) = only_op(&actions);
    assert_eq!(purpose, Purpose::Webhooks(WebhookCall::Delivery(2)));
    assert_eq!(
        op,
        Op::WebhookDelivery {
            app_id: "app-1".into(),
            webhook_id: "w1".into(),
            delivery_id: "d1".into(),
        }
    );
    app.on_reply(purpose, Ok(json(&delivery_detail(true, true))));
    let out = screen(&app);
    assert!(out.contains(texts::PAYLOAD_HIDDEN), "{out}");
    assert!(!out.contains("\"type\""), "{out}");
    assert!(out.contains("Risposta HTTP 500"), "{out}");
    assert!(out.contains("Tempo scaduto"), "{out}");
    assert!(out.contains("ritenta"), "{out}");

    // «Ritenta»: la consegna torna in coda e la finestra si rilegge.
    let actions = press(&mut app, KeyCode::Char('r'));
    let (purpose, op) = only_op(&actions);
    assert_eq!(
        purpose,
        Purpose::Webhooks(WebhookCall::Done(WebhookDone::Retried))
    );
    assert_eq!(
        op,
        Op::WebhookDeliveryRetry {
            app_id: "app-1".into(),
            webhook_id: "w1".into(),
            delivery_id: "d1".into(),
        }
    );
    let actions = app.on_reply(purpose, Ok(json(&delivery_detail(true, false))));
    assert_eq!(actions.len(), 3, "{actions:?}");
    // Con i dati personali il corpo si vede.
    app.on_reply(
        Purpose::Webhooks(WebhookCall::Delivery(2)),
        Ok(json(&delivery_detail(false, false))),
    );
    let out = screen(&app);
    assert!(out.contains("\"type\""), "{out}");
    assert!(!out.contains(texts::PAYLOAD_HIDDEN), "{out}");
    // Senza «Ritenta» il tasto non fa nulla.
    assert!(press(&mut app, KeyCode::Char('r')).is_empty());
    // Esc torna al webhook.
    press(&mut app, KeyCode::Esc);
    assert!(screen(&app).contains(texts::DELIVERIES_TITLE));
}

#[test]
fn secret_is_shown_once_and_gone_when_the_window_closes() {
    let mut app = tenant(AccessLevel::Scrittura);
    let view = webhooks_view(true, Vec::new());
    open_application(&mut app, true, view.clone());
    open_window(&mut app, &view);
    assert!(screen(&app).contains(texts::NO_WEBHOOKS));

    press(&mut app, KeyCode::Char('n'));
    let out = screen(&app);
    assert!(out.contains(texts::NEW_WEBHOOK), "{out}");
    for c in "https://crm.example.com/hook".chars() {
        press(&mut app, KeyCode::Char(c));
    }
    let actions = press(&mut app, KeyCode::Enter);
    let (purpose, op) = only_op(&actions);
    assert_eq!(purpose, Purpose::Submit);
    let Op::WebhookCreate { app_id, input } = op else {
        panic!("creazione attesa");
    };
    assert_eq!(app_id, "app-1");
    assert_eq!(input.url, "https://crm.example.com/hook");
    assert_eq!(input.events, ["*"]);

    let created = CreatedSecretView {
        webhook: webhook_row("active"),
        secret: SECRET.to_string(),
    };
    let actions = app.on_reply(Purpose::Submit, Ok(json(&created)));
    // L'elenco dei webhook si rilegge.
    assert!(
        actions.iter().any(|action| matches!(
            action,
            Action::Call {
                purpose: Purpose::Webhooks(WebhookCall::List(_)),
                ..
            }
        )),
        "{actions:?}"
    );
    let out = screen(&app);
    assert!(out.contains(SECRET), "{out}");
    assert!(out.contains(texts::SECRET_COPY_NOW), "{out}");
    // Altri tasti non la chiudono.
    press(&mut app, KeyCode::Char('x'));
    assert!(screen(&app).contains(SECRET));
    // Chiusa, il segreto non c'è più: né a video né nello stato.
    press(&mut app, KeyCode::Enter);
    let out = screen(&app);
    assert!(!out.contains(SECRET), "{out}");
    assert!(
        !app.overlays.iter().any(|o| matches!(o, Overlay::Secret(_))),
        "{:?}",
        app.overlays
    );
    assert!(!format!("{:?}", app.overlays).contains("Zq8mWc4"));
}

#[test]
fn rotation_with_keep_previous_shows_the_new_secret_once() {
    let mut app = tenant(AccessLevel::Scrittura);
    let view = webhooks_view(true, vec![webhook_row("active")]);
    open_application(&mut app, true, view.clone());
    open_window(&mut app, &view);
    open_webhook(&mut app, &webhook_detail("active", true), Vec::new());
    press(&mut app, KeyCode::Char('o'));
    let out = screen(&app);
    assert!(out.contains(texts::ROTATE), "{out}");
    assert!(out.contains(texts::KEEP_PREVIOUS), "{out}");
    // La scelta passa a «Sì»: il segreto precedente vale ancora.
    press(&mut app, KeyCode::Right);
    let actions = press(&mut app, KeyCode::Enter);
    let (purpose, op) = only_op(&actions);
    assert_eq!(purpose, Purpose::Submit);
    assert_eq!(
        op,
        Op::WebhookRotateSecret {
            app_id: "app-1".into(),
            webhook_id: "w1".into(),
            keep_previous: true,
        }
    );
    app.on_reply(
        Purpose::Submit,
        Ok(json(&CreatedSecretView {
            webhook: webhook_row("active"),
            secret: SECRET.to_string(),
        })),
    );
    assert!(screen(&app).contains(SECRET));
    press(&mut app, KeyCode::Esc);
    assert!(!screen(&app).contains(SECRET));
}

#[test]
fn delete_asks_for_confirmation_and_ping_shows_the_outcome() {
    let mut app = tenant(AccessLevel::Scrittura);
    let view = webhooks_view(true, vec![webhook_row("active")]);
    open_application(&mut app, true, view.clone());
    open_window(&mut app, &view);
    open_webhook(&mut app, &webhook_detail("active", true), Vec::new());

    // Prova: un tentativo subito, con l'esito nell'avviso.
    let actions = press(&mut app, KeyCode::Char('t'));
    let (purpose, op) = only_op(&actions);
    assert_eq!(
        purpose,
        Purpose::Webhooks(WebhookCall::Done(WebhookDone::Pinged))
    );
    assert_eq!(
        op,
        Op::WebhookPing {
            app_id: "app-1".into(),
            webhook_id: "w1".into(),
        }
    );
    let mut ping = delivery_detail(false, true);
    ping.row.kind = "ping".into();
    ping.row.status = "failed".into();
    ping.row.last_status_code = None;
    ping.row.last_error = Some("dns".into());
    app.on_reply(purpose, Ok(json(&ping)));
    let out = screen(&app);
    assert!(out.contains("Prova: fallita"), "{out}");

    // Eliminazione: prima la conferma.
    press(&mut app, KeyCode::Char('d'));
    let out = screen(&app);
    assert!(out.contains("Eliminare il webhook"), "{out}");
    assert!(
        out.contains("Il webhook e le sue consegne spariscono"),
        "{out}"
    );
    let actions = press(&mut app, KeyCode::Enter);
    let (purpose, op) = only_op(&actions);
    assert_eq!(
        purpose,
        Purpose::Webhooks(WebhookCall::Done(WebhookDone::Deleted))
    );
    assert_eq!(
        op,
        Op::WebhookDelete {
            app_id: "app-1".into(),
            webhook_id: "w1".into(),
        }
    );
    // Eliminato: si torna all'elenco, riletto.
    let actions = app.on_reply(purpose, Ok(Value::Null));
    assert_eq!(actions.len(), 1, "{actions:?}");
    assert!(matches!(
        &actions[0],
        Action::Call {
            op: Op::WebhooksList { .. },
            ..
        }
    ));
}

#[test]
fn reactivate_sends_enabled_true_with_the_current_values() {
    let mut app = tenant(AccessLevel::Scrittura);
    let view = webhooks_view(true, vec![webhook_row("suspended")]);
    open_application(&mut app, true, view.clone());
    open_window(&mut app, &view);
    open_webhook(&mut app, &webhook_detail("suspended", true), Vec::new());
    let actions = press(&mut app, KeyCode::Char('a'));
    let (purpose, op) = only_op(&actions);
    assert_eq!(
        purpose,
        Purpose::Webhooks(WebhookCall::Done(WebhookDone::Reactivated))
    );
    let Op::WebhookUpdate { input, .. } = op else {
        panic!("modifica attesa");
    };
    assert_eq!(input.enabled, Some(true));
    assert_eq!(input.events, ["call.*"]);
    assert_eq!(input.url, format!("https://crm.example.com/hook?{QUERY}"));
}

/// Con `Applications: Lettura`, o su un'applicazione sopra i propri
/// livelli, la finestra si legge ma non offre né fa nessuna azione.
#[test]
fn read_only_window_offers_no_action() {
    let mut app = tenant(AccessLevel::Lettura);
    let view = webhooks_view(false, vec![webhook_row("active")]);
    open_application(&mut app, false, view.clone());
    open_window(&mut app, &view);
    let out = screen(&app);
    assert!(!out.contains("nuovo"), "{out}");
    assert!(press(&mut app, KeyCode::Char('n')).is_empty());
    assert!(press(&mut app, KeyCode::Char('d')).is_empty());
    assert!(!screen(&app).contains("Eliminare"));
    open_webhook(&mut app, &webhook_detail("active", false), Vec::new());
    for key in ['e', 'o', 't', 'd', 'a'] {
        assert!(press(&mut app, KeyCode::Char(key)).is_empty(), "{key}");
    }
    let out = screen(&app);
    assert!(!out.contains("ruota segreto"), "{out}");
    assert!(!out.contains("t prova"), "{out}");
    assert!(!out.contains("modifica"), "{out}");
}

#[test]
fn errors_are_the_service_text() {
    let mut app = tenant(AccessLevel::Scrittura);
    open_application(&mut app, true, webhooks_view(true, Vec::new()));
    let actions = press(&mut app, KeyCode::Char('w'));
    let (purpose, _) = only_op(&actions);
    app.on_reply(
        purpose,
        Err(ClientError::Manage(ManageError::general(
            texts::WEBHOOK_NOT_FOUND,
        ))),
    );
    let out = screen(&app);
    assert!(
        out.contains("Il webhook o l'applicazione non esistono"),
        "{out}"
    );
}

// --- Reti interne nella sicurezza della piattaforma -------------------------

fn platform() -> App {
    let mut app = App::new(env());
    app.start();
    app.on_connect(ConnectOutcome::Connected(ServiceMode::Normal));
    app.on_login(Ok(Identity::Platform {
        username: "admin".into(),
    }));
    app
}

fn networks() -> Vec<WebhookNetworkRow> {
    vec![
        WebhookNetworkRow {
            network: "10.20.0.0/16".into(),
            tenants: None,
        },
        WebhookNetworkRow {
            network: "192.168.50.0/24".into(),
            tenants: Some(vec!["acme".into(), "beta".into()]),
        },
    ]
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

#[test]
fn security_has_the_webhook_networks_tab() {
    let mut app = platform();
    open_security(&mut app);
    let actions = press(&mut app, KeyCode::Char('5'));
    assert!(actions.is_empty());
    let out = screen(&app);
    assert!(out.contains("Webhook"), "{out}");
    app.on_reply(
        Purpose::Security(SecurityTab::WebhookNetworks),
        Ok(json(&networks())),
    );
    let out = screen(&app);
    assert!(out.contains("10.20.0.0/16"), "{out}");
    assert!(out.contains("192.168.50.0/24"), "{out}");
    assert!(out.contains("Tutti"), "{out}");
    assert!(out.contains("acme, beta"), "{out}");

    // Aggiunta: l'elenco com'era con la rete in più, sostituito intero.
    press(&mut app, KeyCode::Char('n'));
    for c in "172.16.5.0/24".chars() {
        press(&mut app, KeyCode::Char(c));
    }
    press(&mut app, KeyCode::Tab);
    for c in "acme".chars() {
        press(&mut app, KeyCode::Char(c));
    }
    let actions = press(&mut app, KeyCode::Enter);
    let (purpose, op) = only_op(&actions);
    assert_eq!(purpose, Purpose::Submit);
    let Op::PlatformWebhookNetworksSet { networks: sent } = op else {
        panic!("sostituzione dell'elenco attesa");
    };
    assert_eq!(sent.len(), 3);
    assert_eq!(sent[2].network, "172.16.5.0/24");
    assert_eq!(sent[2].tenants, Some(vec!["acme".to_string()]));

    // Rimozione: conferma, poi l'elenco senza la rete scelta.
    app.on_reply(Purpose::Submit, Ok(json(&sent)));
    app.on_reply(
        Purpose::Security(SecurityTab::WebhookNetworks),
        Ok(json(&networks())),
    );
    press(&mut app, KeyCode::Char('x'));
    assert!(screen(&app).contains("falliranno dalla connessione"));
    let actions = press(&mut app, KeyCode::Enter);
    let (_, op) = only_op(&actions);
    let Op::PlatformWebhookNetworksSet { networks: left } = op else {
        panic!("sostituzione dell'elenco attesa");
    };
    assert_eq!(left, networks()[1..]);
}

#[test]
fn security_networks_error_is_the_service_text() {
    let mut app = platform();
    open_security(&mut app);
    press(&mut app, KeyCode::Char('5'));
    app.on_reply(
        Purpose::Security(SecurityTab::WebhookNetworks),
        Ok(json(&networks())),
    );
    press(&mut app, KeyCode::Char('n'));
    // Rete vuota: nessuna chiamata, errore sul campo.
    assert!(press(&mut app, KeyCode::Enter).is_empty());
    assert!(screen(&app).contains("Reti non valide"));
}
