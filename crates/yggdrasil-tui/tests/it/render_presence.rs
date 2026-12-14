//! Presenza nella sezione Interni della TUI (Fase 4, pezzo 6, spec §13):
//! righe «Non disturbare» e «Stato» nel dettaglio, `d` e `p` con
//! `Presence: Scrittura` (ignorati senza), colonna «DND» nell'elenco con
//! `Presence: Elenco`, mai per una postazione.

use crossterm::event::KeyCode;
use serde_json::{Value, json};

use crate::common::{draw, env, open, ops, press};
use yggdrasil_tui::ui::{Action, App, ConnectOutcome, Fetch, Overlay, Purpose, Section};
use yggdrasil_tui::{Identity, Op, ServiceMode};
use yggdrasil_ui::server::{AccessLevel, Permissions};

/// Il dettaglio intero, scorrendo fino in fondo.
fn whole(app: &mut App) -> String {
    let mut out = String::new();
    for _ in 0..30 {
        out.push_str(&draw(app, 100, 40));
        press(app, KeyCode::Down);
    }
    out
}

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

/// Permessi con `Extensions: Lettura` e il livello `presence`.
fn with_presence(presence: AccessLevel) -> Permissions {
    Permissions {
        extensions: AccessLevel::Lettura,
        presence,
        ..Permissions::default()
    }
}

fn reply(app: &mut App, fetch: Fetch, value: Value) -> Vec<Action> {
    app.on_reply(Purpose::Manage(Section::Extensions, fetch), Ok(value))
}

fn list() -> Value {
    json!({
        "rows": [
            {"number": "101", "display_name": "Anna", "outbound_caller_id": null,
             "registration": "Registered", "active_calls": null},
            {"number": "102", "display_name": "Bruno", "outbound_caller_id": null,
             "registration": "Registered", "active_calls": null}
        ],
        "registration_available": true,
        "calls": "Hidden"
    })
}

fn detail(number: &str, hot_desk: bool) -> Value {
    json!({
        "number": number, "display_name": "Anna", "outbound_caller_id": null,
        "sip_username": format!("acme_{number}"), "sip_server": null, "sip_port": 5060,
        "registration": "Registered", "calls": "Hidden", "active_calls": null,
        "devices": {
            "class_of_service": null, "max_devices": 1, "mobile_number": null,
            "mobile_delay": null, "mobile_unreachable": false, "hot_desk": hot_desk,
            "has_pin": false, "occupant": null, "occupant_name": null, "located_at": null
        }
    })
}

fn presence(dnd: bool) -> Value {
    json!({
        "extension": "101", "dnd": dnd,
        "dnd_changed_at": "2026-12-10 09:15:02", "dnd_source": "phone",
        "status": "meeting", "status_changed_at": null
    })
}

/// Apre il dettaglio del 101; le operazioni chieste all'apertura.
fn open_detail(app: &mut App, hot_desk: bool, presence_value: Option<Value>) -> Vec<Op> {
    open(app, "Interni");
    reply(app, Fetch::List, list());
    let asked = ops(&press(app, KeyCode::Enter));
    reply(app, Fetch::Detail(0), detail("101", hot_desk));
    if let Some(value) = presence_value {
        reply(app, Fetch::More(0, 2), value);
    }
    asked
}

#[test]
fn extensions_presence_rows_in_the_detail() {
    let mut app = tenant(with_presence(AccessLevel::Lettura));
    let asked = open_detail(&mut app, false, Some(presence(true)));
    assert!(
        asked.contains(&Op::PresenceGet {
            number: "101".into()
        }),
        "{asked:?}"
    );
    let out = whole(&mut app);
    assert!(out.contains("Presenza"), "{out}");
    assert!(
        out.contains("Non disturbare: attivo · cambiato il 2026-12-10 09:15:02 dal telefono"),
        "{out}"
    );
    assert!(out.contains("Stato: In riunione"), "{out}");
    assert!(out.contains("*76 inverte"), "{out}");
}

#[test]
fn extensions_presence_keys_need_scrittura() {
    // Con `Lettura`: `d` e `p` non fanno nulla.
    let mut app = tenant(with_presence(AccessLevel::Lettura));
    open_detail(&mut app, false, Some(presence(false)));
    for code in [KeyCode::Char('d'), KeyCode::Char('p')] {
        assert!(press(&mut app, code).is_empty(), "{code:?}");
        assert!(app.overlays.is_empty(), "{code:?}");
    }
    assert!(
        !draw(&app, 100, 40).contains("non disturbare"),
        "{}",
        draw(&app, 100, 40)
    );

    // Con `Scrittura` (anche senza `Extensions: Scrittura`).
    let mut app = tenant(with_presence(AccessLevel::Scrittura));
    open_detail(&mut app, false, Some(presence(false)));
    let bar = draw(&app, 100, 40);
    assert!(bar.contains("d non disturbare"), "{bar}");
    assert!(bar.contains("p stato"), "{bar}");
    let actions = press(&mut app, KeyCode::Char('d'));
    assert_eq!(
        actions,
        vec![Action::Call {
            purpose: Purpose::Manage(Section::Extensions, Fetch::DetailSave(0)),
            op: Op::PresenceSetDnd {
                number: "101".into(),
                dnd: true,
            },
        }]
    );
    // Una scrittura alla volta.
    assert!(press(&mut app, KeyCode::Char('d')).is_empty());
    reply(&mut app, Fetch::DetailSave(0), Value::Null);
    reply(&mut app, Fetch::More(0, 2), presence(true));

    // `p`: la scelta dello stato, con quello attuale.
    assert!(press(&mut app, KeyCode::Char('p')).is_empty());
    let form = app
        .overlays
        .iter()
        .find_map(|overlay| match overlay {
            Overlay::Form(form) => Some(form.clone()),
            _ => None,
        })
        .expect("modulo dello stato");
    assert_eq!(form.form.value("status"), "meeting");
    press(&mut app, KeyCode::Right);
    let actions = press(&mut app, KeyCode::Enter);
    assert_eq!(
        actions,
        vec![Action::Call {
            purpose: Purpose::Submit,
            op: Op::PresenceSetStatus {
                number: "101".into(),
                status: "break".into(),
            },
        }]
    );
}

#[test]
fn extensions_presence_never_for_a_desk_nor_without_permission() {
    // Senza `Presence` la presenza non si chiede.
    let mut app = tenant(with_presence(AccessLevel::Nessuno));
    let asked = open_detail(&mut app, false, None);
    assert!(
        !asked
            .iter()
            .any(|op| matches!(op, Op::PresenceGet { .. } | Op::PresenceList)),
        "{asked:?}"
    );
    assert!(!whole(&mut app).contains("Presenza"));

    // Una postazione: nessuna riga e nessun tasto, anche con `Scrittura`.
    let mut app = tenant(with_presence(AccessLevel::Scrittura));
    open_detail(&mut app, true, Some(Value::Null));
    assert!(press(&mut app, KeyCode::Char('d')).is_empty());
    assert!(!whole(&mut app).contains("Non disturbare:"));
}

#[test]
fn extensions_dnd_column_with_elenco() {
    let mut app = tenant(Permissions {
        extensions: AccessLevel::Elenco,
        presence: AccessLevel::Elenco,
        ..Permissions::default()
    });
    let asked = ops(&open(&mut app, "Interni"));
    assert!(asked.contains(&Op::PresenceList), "{asked:?}");
    reply(&mut app, Fetch::List, list());
    reply(
        &mut app,
        Fetch::ListMore,
        json!([
            {"extension": "101", "dnd": false, "status": "available"},
            {"extension": "102", "dnd": true, "status": "away"}
        ]),
    );
    let out = draw(&app, 100, 40);
    assert!(out.contains("DND"), "{out}");
    let row = out
        .lines()
        .find(|line| line.contains("102"))
        .expect("riga del 102");
    assert!(row.contains("sì"), "{row}");
    let row = out
        .lines()
        .find(|line| line.contains("101"))
        .expect("riga del 101");
    assert!(!row.contains("sì"), "{row}");

    // Senza `Presence: Elenco` nessuna colonna e nessuna lettura.
    let mut app = tenant(Permissions {
        extensions: AccessLevel::Elenco,
        ..Permissions::default()
    });
    let asked = ops(&open(&mut app, "Interni"));
    assert!(!asked.contains(&Op::PresenceList), "{asked:?}");
    reply(&mut app, Fetch::List, list());
    assert!(!draw(&app, 100, 40).contains("DND"));
}
