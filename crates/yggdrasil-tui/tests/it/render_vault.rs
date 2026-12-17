//! Portafoglio credenziali nella TUI (Fase 5, pezzo 1, spec §15): menu,
//! elenco, scheda, moduli con il valore mascherato, sostituzione e
//! cancellazione con conferma. Tutto a 80×24; il valore non compare mai
//! nello schermo né nel `Debug`.

use crossterm::event::KeyCode;
use serde_json::Value;

use crate::common::{env, open, press, screen, to_json, type_text};
use yggdrasil_tui::ui::{
    Action, App, ConnectOutcome, Fetch, FieldKind, Overlay, Purpose, Section, Submit,
};
use yggdrasil_tui::{Identity, Op, Permissions, ServiceMode};
use yggdrasil_ui::server::{AccessLevel, SecretDetailView, SecretRow, SecretUsage, VaultPage};
use yggdrasil_ui::vault as texts;

/// Lungo almeno 16 caratteri, con gli ultimi 4 diversi dal resto.
const MARKER: &str = "marcatore-segreto-UNO-QRST";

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

fn vault_permissions(level: AccessLevel) -> Permissions {
    Permissions {
        vault: level,
        ..Permissions::default()
    }
}

fn row(id: &str, name: &str, kind: &str, decryptable: bool) -> SecretRow {
    SecretRow {
        id: id.to_string(),
        name: name.to_string(),
        description: "Chiave del CRM".to_string(),
        kind: kind.to_string(),
        username: (kind == "basic").then(|| "svc".to_string()),
        value_set: true,
        value_hint: "1234".to_string(),
        value_updated_at: 1_800_000_000,
        created_at: 1_800_000_000,
        updated_at: 1_800_000_000,
        decryptable,
    }
}

fn page(can_write: bool) -> VaultPage {
    VaultPage {
        items: vec![
            row("0123456789abcdef", "crm", "token", true),
            row("fedcba9876543210", "gestionale", "basic", false),
        ],
        next_after: None,
        can_write,
        undecryptable: true,
    }
}

fn detail(decryptable: bool) -> SecretDetailView {
    SecretDetailView {
        row: row("0123456789abcdef", "crm", "token", decryptable),
        used_by: vec![SecretUsage {
            kind: "actuator".to_string(),
            name: "avvisa-crm".to_string(),
        }],
        can_write: true,
    }
}

fn reply(app: &mut App, fetch: Fetch, value: Value) -> Vec<Action> {
    app.on_reply(Purpose::Manage(Section::Vault, fetch), Ok(value))
}

fn opened(level: AccessLevel, can_write: bool) -> App {
    let mut app = tenant(vault_permissions(level));
    open(&mut app, texts::TITLE);
    reply(&mut app, Fetch::List, to_json(&page(can_write)));
    app
}

fn keys_line(app: &App) -> String {
    screen(app).lines().last().unwrap_or_default().to_string()
}

/// La voce c'è solo con `Vault: Elenco`, dopo le applicazioni e prima dei
/// token personali; la piattaforma non la ha.
#[test]
fn vault_menu_entry_needs_vault_list() {
    let none = tenant(Permissions::default());
    assert!(!none.menu_labels().contains(&texts::TITLE));
    let lister = tenant(vault_permissions(AccessLevel::Elenco));
    assert!(lister.menu_labels().contains(&texts::TITLE));
    let all = tenant(Permissions {
        applications: AccessLevel::Elenco,
        users: AccessLevel::Elenco,
        vault: AccessLevel::Elenco,
        ..Permissions::default()
    });
    let labels = all.menu_labels();
    let at = |name: &str| labels.iter().position(|l| *l == name).unwrap();
    assert!(at("Applicazioni") < at(texts::TITLE));
    assert!(at(texts::TITLE) < at("Cambia password"));
    let mut platform = App::new(env(false));
    platform.start();
    platform.on_connect(ConnectOutcome::Connected(ServiceMode::Normal));
    platform.on_login(Ok(Identity::Platform {
        username: "root".into(),
    }));
    assert!(!platform.menu_labels().contains(&texts::TITLE));
}

/// Stato iniziale: la richiesta dell'elenco; poi nome, tipo, indizio e
/// l'avviso del segreto non decifrabile, senza valori.
#[test]
fn vault_list_shows_hint_and_undecryptable_without_value() {
    let mut app = tenant(vault_permissions(AccessLevel::Scrittura));
    let actions = open(&mut app, texts::TITLE);
    assert!(
        actions.iter().any(|a| matches!(
            a,
            Action::Call { purpose: Purpose::Manage(Section::Vault, Fetch::List),
                op: Op::VaultSecretsList { after } } if after.is_empty()
        )),
        "{actions:?}"
    );
    reply(&mut app, Fetch::List, to_json(&page(true)));
    let out = screen(&app);
    assert!(out.contains("crm"), "{out}");
    assert!(out.contains("gestionale"), "{out}");
    assert!(out.contains("Token"), "{out}");
    assert!(out.contains("…1234"), "{out}");
    assert!(out.contains(texts::NOT_DECRYPTABLE), "{out}");
    assert!(out.contains(texts::UNDECRYPTABLE_ALERT_TITLE), "{out}");
    let keys = keys_line(&app);
    assert!(keys.contains("n nuovo"), "{keys}");
    assert!(keys.contains("v sostituisci valore"), "{keys}");
    assert!(keys.contains("d elimina"), "{keys}");
}

/// Con la sola lettura si vede e basta: né `n`, né `v`, né `d` agiscono.
#[test]
fn vault_read_only_has_no_write_keys() {
    let mut app = opened(AccessLevel::Lettura, false);
    let keys = keys_line(&app);
    assert!(!keys.contains("n nuovo"), "{keys}");
    assert!(!keys.contains("sostituisci valore"), "{keys}");
    assert!(!keys.contains("d elimina"), "{keys}");
    for key in ['n', 'v', 'd'] {
        let actions = press(&mut app, KeyCode::Char(key));
        assert!(actions.is_empty(), "{key}: {actions:?}");
        assert!(app.overlays.is_empty(), "{key}");
    }
}

/// La scheda dice `decryptable`, `used_by` e l'indizio, mai il valore.
#[test]
fn vault_detail_shows_used_by_and_decryptable() {
    let mut app = opened(AccessLevel::Scrittura, true);
    let actions = press(&mut app, KeyCode::Enter);
    assert!(
        actions.iter().any(|a| matches!(
            a,
            Action::Call { op: Op::VaultSecretGet { id }, .. } if id == "0123456789abcdef"
        )),
        "{actions:?}"
    );
    reply(&mut app, Fetch::Detail(0), to_json(&detail(true)));
    let out = screen(&app);
    assert!(out.contains("crm"), "{out}");
    assert!(out.contains("avvisa-crm"), "{out}");
    assert!(out.contains("impostato"), "{out}");
    assert!(out.contains("…1234"), "{out}");
    assert!(!out.contains(texts::NOT_DECRYPTABLE), "{out}");
    let mut app = opened(AccessLevel::Scrittura, true);
    press(&mut app, KeyCode::Enter);
    reply(&mut app, Fetch::Detail(0), to_json(&detail(false)));
    let out = screen(&app);
    assert!(out.contains(texts::NOT_DECRYPTABLE), "{out}");
}

/// Il suggerimento per il valore segue il tipo scelto: per «Utente e
/// password» parla di password, mai di una chiave PEM.
#[test]
fn vault_create_hint_follows_the_kind() {
    let mut app = opened(AccessLevel::Scrittura, true);
    press(&mut app, KeyCode::Char('n'));
    let Some(Overlay::Form(overlay)) = app.overlays.last_mut() else {
        panic!("modulo atteso: {:?}", app.overlays);
    };
    overlay.form.focus("kind");
    overlay.form.field_mut("kind").unwrap().value = "basic".to_string();
    let hint = overlay.form.focused_hint().expect("suggerimento del tipo");
    assert!(hint.contains("password"), "{hint}");
    assert!(!hint.contains("PEM"), "{hint}");
    overlay.form.field_mut("kind").unwrap().value = "token".to_string();
    assert!(overlay.form.focused_hint().unwrap().contains("PEM"));
    overlay.form.focus("value");
    let neutral = overlay.form.focused_hint().expect("avvertenza");
    assert!(
        !neutral.contains("PEM") && !neutral.contains("postgres"),
        "{neutral}"
    );
}

/// Il valore si scrive in un campo mascherato: lo schermo e il `Debug`
/// non lo mostrano; l'invio porta l'operazione con il valore, che il
/// `Debug` dell'operazione oscura.
#[test]
fn vault_create_masks_the_value() {
    let mut app = opened(AccessLevel::Scrittura, true);
    press(&mut app, KeyCode::Char('n'));
    {
        let Some(Overlay::Form(overlay)) = app.overlays.last_mut() else {
            panic!("modulo atteso: {:?}", app.overlays);
        };
        assert!(matches!(overlay.submit, Submit::Vault(_)));
        let value = overlay.form.field("value").expect("campo del valore");
        assert_eq!(value.kind, FieldKind::Password);
        assert_eq!(overlay.form.value("kind"), "token");
        overlay.form.field_mut("name").unwrap().value = "crm-nuovo".to_string();
        overlay.form.field_mut("value").unwrap().value = MARKER.to_string();
    }
    let out = screen(&app);
    assert!(out.contains(texts::NEW_SECRET), "{out}");
    assert!(out.contains("•"), "{out}");
    assert!(!out.contains(MARKER), "{out}");
    assert!(!out.contains("QRST"), "{out}");
    assert!(!format!("{:?}", app.overlays).contains(MARKER));
    let actions = press(&mut app, KeyCode::Enter);
    let [Action::Call { purpose, op }] = actions.as_slice() else {
        panic!("invio atteso: {actions:?}");
    };
    assert_eq!(*purpose, Purpose::Submit);
    let Op::VaultSecretCreate { input } = op else {
        panic!("{op:?}");
    };
    assert_eq!(input.name, "crm-nuovo");
    assert_eq!(input.kind, "token");
    assert_eq!(input.value, MARKER);
    assert!(!format!("{op:?}").contains(MARKER));
    assert!(!format!("{actions:?}").contains(MARKER));
}

/// L'utente conta solo per «Utente e password».
#[test]
fn vault_create_username_only_for_basic() {
    let mut app = opened(AccessLevel::Scrittura, true);
    press(&mut app, KeyCode::Char('n'));
    let Some(Overlay::Form(overlay)) = app.overlays.last_mut() else {
        panic!("modulo atteso");
    };
    overlay.form.field_mut("name").unwrap().value = "db".to_string();
    overlay.form.field_mut("username").unwrap().value = "svc".to_string();
    overlay.form.field_mut("value").unwrap().value = MARKER.to_string();
    let token = press(&mut app, KeyCode::Enter);
    let [
        Action::Call {
            op: Op::VaultSecretCreate { input },
            ..
        },
    ] = token.as_slice()
    else {
        panic!("{token:?}");
    };
    assert_eq!(input.username, "");
}

/// «Sostituisci valore»: `v`, campo mascherato, operazione con il valore
/// oscurato nel `Debug`.
#[test]
fn vault_set_value_masks_and_sends() {
    let mut app = opened(AccessLevel::Scrittura, true);
    press(&mut app, KeyCode::Char('v'));
    let Some(Overlay::Form(overlay)) = app.overlays.last() else {
        panic!("modulo atteso: {:?}", app.overlays);
    };
    assert_eq!(
        overlay.form.field("value").unwrap().kind,
        FieldKind::Password
    );
    type_text(&mut app, MARKER);
    let out = screen(&app);
    assert!(out.contains(texts::SET_VALUE), "{out}");
    assert!(!out.contains(MARKER), "{out}");
    assert!(!format!("{:?}", app.overlays).contains(MARKER));
    let actions = press(&mut app, KeyCode::Enter);
    let [Action::Call { op, .. }] = actions.as_slice() else {
        panic!("invio atteso: {actions:?}");
    };
    let Op::VaultSecretSetValue { id, value } = op else {
        panic!("{op:?}");
    };
    assert_eq!(id, "0123456789abcdef");
    assert_eq!(value.0, MARKER);
    assert!(!format!("{op:?}").contains(MARKER));
}

/// «Modifica» non ha il valore: nome, descrizione, e l'utente solo per
/// «Utente e password».
#[test]
fn vault_edit_has_no_value_field() {
    let mut app = opened(AccessLevel::Scrittura, true);
    press(&mut app, KeyCode::Char('e'));
    let Some(Overlay::Form(overlay)) = app.overlays.last() else {
        panic!("modulo atteso: {:?}", app.overlays);
    };
    assert!(overlay.form.field("value").is_none());
    assert!(overlay.form.field("username").is_none());
    assert_eq!(overlay.form.value("name"), "crm");
    let actions = press(&mut app, KeyCode::Enter);
    let [
        Action::Call {
            op: Op::VaultSecretUpdate { id, input },
            ..
        },
    ] = actions.as_slice()
    else {
        panic!("invio atteso: {actions:?}");
    };
    assert_eq!(id, "0123456789abcdef");
    assert_eq!(input.name, "crm");
}

/// Cancellazione con conferma.
#[test]
fn vault_delete_asks_confirmation() {
    let mut app = opened(AccessLevel::Scrittura, true);
    press(&mut app, KeyCode::Char('d'));
    let out = screen(&app);
    assert!(out.contains("La credenziale sparisce"), "{out}");
    let actions = press(&mut app, KeyCode::Enter);
    assert!(
        matches!(
            actions.as_slice(),
            [Action::Call { op: Op::VaultSecretDelete { id }, .. }] if id == "0123456789abcdef"
        ),
        "{actions:?}"
    );
}

/// L'eliminazione rifiutata con `in_use` mostra chi usa la credenziale, una
/// riga per voce (`ManageError::users`), non il solo messaggio.
#[test]
fn vault_in_use_error_lists_its_users() {
    let mut app = opened(AccessLevel::Scrittura, true);
    press(&mut app, KeyCode::Char('d'));
    let actions = press(&mut app, KeyCode::Enter);
    let [Action::Call { purpose, .. }] = actions.as_slice() else {
        panic!("{actions:?}");
    };
    let error =
        yggdrasil_ui::server::ManageError::general("La credenziale è in uso").with_users(vec![
            "Attuatore 600 Cancello".to_string(),
            "Webhook crm".to_string(),
        ]);
    app.on_reply(*purpose, Err(yggdrasil_tui::ClientError::Manage(error)));
    let out = screen(&app);
    assert!(out.contains("La credenziale è in uso"), "{out}");
    assert!(out.contains("• Attuatore 600 Cancello"), "{out}");
    assert!(out.contains("• Webhook crm"), "{out}");
}
