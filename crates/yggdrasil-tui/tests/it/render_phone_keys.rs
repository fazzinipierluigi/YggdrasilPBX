//! Tasti, modelli dei tasti, linee in più e impostazioni dei telefoni nella
//! TUI (Fase 3, pezzo 2, Task 14): tasti effettivi con gli avvisi, modulo di
//! un tasto (tipo, valore, etichetta) che rilegge il server prima di
//! salvare, modulo di una base W70B con «Portatile 2», impostazioni con
//! formato dell'ora e suoneria, conferma della cancellazione di un modello
//! dei tasti. Tutto a 100×30, con i testi di `yggdrasil_ui::phones`.

use crossterm::event::KeyCode;
use serde_json::{Value, json};

use crate::common::{draw, env, press, type_text};
use yggdrasil_tui::ui::phones::PhonesCall;
use yggdrasil_tui::ui::{Action, App, ConnectOutcome, Overlay, Purpose};
use yggdrasil_tui::{Identity, Op, Permissions, ServiceMode};
use yggdrasil_ui::phones::{
    DECT_NO_KEYS, EFFECTIVE_KEYS_LABEL, INVALID_SPEED_DIAL, KEY_KIND_LABEL, KEY_LABEL_LABEL,
    KEY_LINE_LABEL, KEY_NUMBER_LABEL, KEY_SERVICE_LABEL, KEYS_CUSTOM, KEYS_SAVED,
    KEYS_SOURCE_LABEL, NOT_MANAGED, RINGTONE_LABEL, TAB_TEMPLATES, TEMPLATE_DELETED,
    TEMPLATE_PHONES_LABEL, TIME_FORMAT_LABEL, TIMEZONE_LABEL, delete_template_question,
    key_warning_text, line_label, position_label,
};
use yggdrasil_ui::server::{
    AccessLevel, ExtraLineRow, KeyRow, KeysForm, OverridesForm, PhoneForm, ProvisioningForm,
};

fn tenant() -> App {
    let mut app = App::new(env(true));
    app.start();
    app.on_connect(ConnectOutcome::Connected(ServiceMode::Normal));
    app.on_login(Ok(Identity::Tenant {
        must_change_password: false,
        tenant: "acme".into(),
        username: "mario".into(),
        permissions: Permissions {
            phones: AccessLevel::Scrittura,
            ..Permissions::default()
        },
    }));
    app
}

/// Apre la sezione Telefoni, dà il fuoco al contenuto e risponde con il
/// catalogo e l'elenco.
fn open_phones(app: &mut App, phones: Value) -> Vec<Action> {
    let index = app
        .menu_labels()
        .iter()
        .position(|l| *l == "Telefoni")
        .expect("voce nel menu");
    for _ in 0..index {
        press(app, KeyCode::Down);
    }
    let actions = press(app, KeyCode::Enter);
    press(app, KeyCode::Tab);
    call(app, PhonesCall::Models, models_json());
    call(app, PhonesCall::List, phones);
    actions
}

fn call(app: &mut App, call: PhonesCall, value: Value) -> Vec<Action> {
    app.on_reply(Purpose::Phones(call), Ok(value))
}

fn models_json() -> Value {
    json!([
        {"vendor": "yealink", "model": "T31P", "kind": "desk", "lines": 2, "keys": 0,
         "line_keys": 0, "expansion": null},
        {"vendor": "yealink", "model": "T54W", "kind": "desk", "lines": 16, "keys": 27,
         "line_keys": 27, "expansion": {"name": "EXP50", "keys": 60, "max_modules": 3}},
        {"vendor": "grandstream", "model": "GRP2614", "kind": "desk", "lines": 4, "keys": 16,
         "line_keys": 4, "expansion": null},
        {"vendor": "yealink", "model": "W70B", "kind": "dect_base", "lines": 10, "keys": 0,
         "line_keys": 0, "expansion": null}
    ])
}

fn phone(mac: &str, model: &str, extension: &str) -> Value {
    json!({
        "mac": mac, "vendor": "yealink", "model": model, "extension": extension,
        "label": null, "last_fetch_at": null, "last_fetch_ip": null, "last_fetch_scheme": null
    })
}

fn detail(mac: &str, model: &str, extension: &str, extra: Value) -> Value {
    json!({
        "phone": phone(mac, model, extension),
        "transport": "udp",
        "last_fetch": null,
        "last_refused": null,
        "warnings": [
            "mai_scaricato",
            {"type": "tasto_orfano", "module": 0, "index": 5, "reason": "interno cancellato"}
        ],
        "preview": "account.1.user_name = 101",
        "extra_lines": extra,
        "expansion_modules": 0,
        "overrides": {"language": "en", "timezone": null, "time_format": "h12", "ringtone": null},
        "effective": {"language": "en", "timezone": "Europe/Rome", "time_format": "h12",
                      "ringtone": "default"},
        "keys_source": "custom",
        "file_template": "none",
        "firmware": {"desired": null, "source": "none", "current": null,
                     "status": "sconosciuto"}
    })
}

const T54W: &str = "80:5e:c0:aa:16:01";
const W70B: &str = "80:5e:c0:aa:16:02";

fn keys_json() -> Value {
    json!({
        "mode": "custom",
        "keys": [
            {"module": 0, "index": 1, "kind": {"type": "blf", "extension": "102"}, "label": null},
            {"module": 0, "index": 2, "kind": {"type": "service", "code": "voicemail"},
             "label": "VM"},
            {"module": 0, "index": 5, "kind": {"type": "blf", "extension": "199"}, "label": null}
        ],
        "effective": [
            {"module": 0, "index": 1, "action": {"type": "blf", "number": "102"},
             "label": "Interno 102"},
            {"module": 0, "index": 2, "action": {"type": "speed_dial", "number": "*97"},
             "label": "VM"}
        ],
        "warnings": [
            {"type": "tasto_orfano", "module": 0, "index": 5, "reason": "interno cancellato"}
        ]
    })
}

/// Dal dettaglio del T54W apre la vista dei tasti con la risposta data.
fn open_keys(app: &mut App, keys: Value) {
    open_phones(app, json!([phone(T54W, "T54W", "101")]));
    press(app, KeyCode::Enter);
    call(
        app,
        PhonesCall::Detail,
        detail(T54W, "T54W", "101", json!([])),
    );
    let actions = press(app, KeyCode::Char('t'));
    assert_eq!(
        actions,
        vec![Action::Call {
            purpose: Purpose::Phones(PhonesCall::Keys),
            op: Op::PhoneKeysGet { mac: T54W.into() },
        }]
    );
    call(app, PhonesCall::Keys, keys);
}

fn row(index: u16, kind: &str, value: &str, label: &str) -> KeyRow {
    KeyRow {
        module: 0,
        index,
        kind: kind.into(),
        value: value.into(),
        label: label.into(),
    }
}

#[test]
fn detail_shows_lines_settings_source_and_key_warnings() {
    let mut app = tenant();
    open_phones(&mut app, json!([phone(W70B, "W70B", "103")]));
    press(&mut app, KeyCode::Enter);
    call(
        &mut app,
        PhonesCall::Detail,
        detail(
            W70B,
            "W70B",
            "103",
            json!([{"line": 2, "extension": "104"}]),
        ),
    );
    let out = draw(&app, 100, 30);
    let orphan = key_warning_text(
        "tasto_orfano",
        Some(0),
        Some(5),
        None,
        Some("interno cancellato"),
    );
    for text in [
        &format!("{}: 104", line_label(true, 2)),
        KEYS_SOURCE_LABEL,
        "Tasti propri del telefono",
        "12 ore",
        "Europe/Rome",
        &orphan[..30],
    ] {
        assert!(out.contains(text), "manca «{text}»:\n{out}");
    }
    // Una base DECT non ha tasti: la vista lo dice e non chiede nulla.
    assert!(press(&mut app, KeyCode::Char('t')).is_empty());
    assert!(
        draw(&app, 100, 30).contains(&DECT_NO_KEYS[..40]),
        "{}",
        draw(&app, 100, 30)
    );
}

#[test]
fn keys_view_lists_saved_and_effective_keys_with_the_warnings() {
    let mut app = tenant();
    open_keys(&mut app, keys_json());
    let out = draw(&app, 100, 30);
    let orphan = key_warning_text(
        "tasto_orfano",
        Some(0),
        Some(5),
        None,
        Some("interno cancellato"),
    );
    for text in [
        KEYS_CUSTOM,
        &position_label(0, 1),
        "BLF interno",
        "102",
        "Segreteria (*97)",
        "VM",
        EFFECTIVE_KEYS_LABEL,
        "Interno 102",
        &orphan[..30],
    ] {
        assert!(out.contains(text), "manca «{text}»:\n{out}");
    }
    // Esc torna al dettaglio del telefono.
    press(&mut app, KeyCode::Esc);
    assert!(
        draw(&app, 100, 30).contains("Indirizzo MAC"),
        "{}",
        draw(&app, 100, 30)
    );
}

/// Un avviso dei tasti con un tipo che questa versione non conosce
/// (servizio più nuovo della TUI) si scarta: la vista mostra i tasti e gli
/// avvisi noti, non un errore di decodifica. `PhoneKeysView` è un corpo
/// della REST (`ToSchema`): la tolleranza è solo il `deserialize_with` degli
/// avvisi, che lo schema non vede.
#[test]
fn key_warning_unknown_kind_is_skipped() {
    let mut app = tenant();
    let mut keys = keys_json();
    keys["warnings"] = json!([
        {"type": "tasto_futuro", "module": 0, "index": 7},
        {"type": "tasto_orfano", "module": 0, "index": 5, "reason": "interno cancellato"}
    ]);
    open_keys(&mut app, keys);
    let out = draw(&app, 100, 30);
    let orphan = key_warning_text(
        "tasto_orfano",
        Some(0),
        Some(5),
        None,
        Some("interno cancellato"),
    );
    for text in [KEYS_CUSTOM, "Interno 102", &orphan[..30]] {
        assert!(out.contains(text), "manca «{text}»:\n{out}");
    }
    assert!(!out.contains("tasto_futuro"), "{out}");
}

#[test]
fn key_form_follows_the_kind_validates_and_rereads_before_saving() {
    let mut app = tenant();
    open_keys(&mut app, keys_json());
    // Modifica del secondo tasto: tipo, valore e etichetta.
    press(&mut app, KeyCode::Down);
    assert!(press(&mut app, KeyCode::Char('m')).is_empty());
    let out = draw(&app, 100, 30);
    for text in [
        &position_label(0, 2),
        KEY_KIND_LABEL,
        KEY_SERVICE_LABEL,
        KEY_LABEL_LABEL,
    ] {
        assert!(out.contains(text), "manca «{text}»:\n{out}");
    }
    // Il valore segue il tipo: «Chiamata rapida» chiede il numero.
    press(&mut app, KeyCode::Left);
    let out = draw(&app, 100, 30);
    assert!(out.contains(KEY_NUMBER_LABEL), "{out}");
    assert!(!out.contains("‹ Segreteria (*97) ›"), "{out}");
    press(&mut app, KeyCode::Down);
    type_text(&mut app, "12a");
    assert!(press(&mut app, KeyCode::Enter).is_empty());
    assert!(draw(&app, 100, 30).contains(&INVALID_SPEED_DIAL[..30]));
    press(&mut app, KeyCode::Backspace);
    // Si salva dopo aver riletto il server: un tasto aggiunto intanto resta.
    let actions = press(&mut app, KeyCode::Enter);
    assert_eq!(
        actions,
        vec![Action::Call {
            purpose: Purpose::KeysReread,
            op: Op::PhoneKeysGet { mac: T54W.into() },
        }]
    );
    let mut fresh = keys_json();
    fresh["keys"]
        .as_array_mut()
        .unwrap()
        .push(json!({"module": 0, "index": 9, "kind": {"type": "line", "line": 2}, "label": null}));
    let actions = app.on_reply(Purpose::KeysReread, Ok(fresh));
    assert_eq!(
        actions,
        vec![Action::Call {
            purpose: Purpose::Submit,
            op: Op::PhoneKeysSet {
                mac: T54W.into(),
                input: KeysForm {
                    mode: "custom".into(),
                    keys: vec![
                        row(1, "blf", "102", ""),
                        row(2, "speed_dial", "12", "VM"),
                        row(5, "blf", "199", ""),
                        row(9, "line", "2", ""),
                    ],
                },
            },
        }]
    );
    app.on_reply(Purpose::Submit, Ok(Value::Null));
    assert!(draw(&app, 100, 30).contains(&format!("✓ {KEYS_SAVED}")));
}

#[test]
fn new_line_key_needs_a_position_that_accepts_it() {
    let mut app = tenant();
    open_phones(&mut app, json!([phone(T54W, "T54W", "101")]));
    press(&mut app, KeyCode::Enter);
    let mut gs = detail(T54W, "GRP2614", "101", json!([]));
    gs["phone"]["vendor"] = json!("grandstream");
    call(&mut app, PhonesCall::Detail, gs);
    press(&mut app, KeyCode::Char('t'));
    call(
        &mut app,
        PhonesCall::Keys,
        json!({"mode": "custom", "keys": [], "effective": [], "warnings": []}),
    );
    press(&mut app, KeyCode::Char('n'));
    // Posizione 1 (la prima libera) e tipo «Linea»: ammesso.
    let out = draw(&app, 100, 30);
    assert!(out.contains(KEY_LINE_LABEL), "{out}");
    // Posizione 5 su un GRP2614 (linee solo da 1 a 4): rifiutato.
    for _ in 0..4 {
        press(&mut app, KeyCode::Right);
    }
    assert!(press(&mut app, KeyCode::Enter).is_empty());
    assert!(
        draw(&app, 100, 30).contains(&yggdrasil_ui::phones::KEY_LINE_NOT_ALLOWED[..30]),
        "{}",
        draw(&app, 100, 30)
    );
}

#[test]
fn removing_a_key_asks_and_rereads_the_server() {
    let mut app = tenant();
    open_keys(&mut app, keys_json());
    press(&mut app, KeyCode::Char('x'));
    assert!(matches!(app.overlays.last(), Some(Overlay::Confirm(_))));
    let actions = press(&mut app, KeyCode::Char('s'));
    assert_eq!(
        actions,
        vec![Action::Call {
            purpose: Purpose::Phones(PhonesCall::RemoveKey {
                module: 0,
                index: 1
            }),
            op: Op::PhoneKeysGet { mac: T54W.into() },
        }]
    );
    let actions = call(
        &mut app,
        PhonesCall::RemoveKey {
            module: 0,
            index: 1,
        },
        keys_json(),
    );
    let [Action::Call { op, .. }] = actions.as_slice() else {
        panic!("atteso un solo comando: {actions:?}");
    };
    assert_eq!(
        *op,
        Op::PhoneKeysSet {
            mac: T54W.into(),
            input: KeysForm {
                mode: "custom".into(),
                keys: vec![
                    row(2, "service", "voicemail", "VM"),
                    row(5, "blf", "199", "")
                ],
            },
        }
    );
}

#[test]
fn w70b_form_has_the_handset_lines_and_keeps_what_it_does_not_show() {
    let mut app = tenant();
    open_phones(&mut app, json!([phone(W70B, "W70B", "103")]));
    // La modifica rilegge il telefono dal server.
    let actions = press(&mut app, KeyCode::Char('e'));
    assert_eq!(
        actions,
        vec![Action::Call {
            purpose: Purpose::Phones(PhonesCall::Edit),
            op: Op::PhoneGet { mac: W70B.into() },
        }]
    );
    call(
        &mut app,
        PhonesCall::Edit,
        detail(
            W70B,
            "W70B",
            "103",
            json!([{"line": 2, "extension": "104"}]),
        ),
    );
    let out = draw(&app, 100, 30);
    for text in [&line_label(true, 2), "104", &line_label(true, 3)] {
        assert!(out.contains(text), "manca «{text}»:\n{out}");
    }
    let actions = press(&mut app, KeyCode::Enter);
    let [Action::Call { op, .. }] = actions.as_slice() else {
        panic!("atteso un solo comando: {actions:?}");
    };
    assert_eq!(
        *op,
        Op::PhoneUpdate {
            mac: W70B.into(),
            input: PhoneForm {
                mac: W70B.into(),
                vendor: "yealink".into(),
                model: "W70B".into(),
                extension: "103".into(),
                transport: "udp".into(),
                label: String::new(),
                extra_lines: Some(vec![ExtraLineRow {
                    line: 2,
                    extension: "104".into(),
                }]),
                expansion_modules: None,
                overrides: Some(Box::new(OverridesForm {
                    language: "en".into(),
                    timezone: String::new(),
                    time_format: "h12".into(),
                    ringtone: String::new(),
                })),
            },
        }
    );
}

fn settings_json() -> Value {
    json!({
        "url": "https://pbx.example.org/_prov/********/",
        "url_masked": true,
        "enabled": true,
        "previous_until": null,
        "sip_host": null,
        "resync_min": 60,
        "language": "it",
        "networks": [],
        "timezone": null,
        "time_format": null,
        "ringtone": "ring2",
        "tftp_url": null,
        "dhcp": []
    })
}

#[test]
fn settings_show_and_save_timezone_time_format_and_ringtone() {
    let mut app = tenant();
    open_phones(&mut app, json!([]));
    press(&mut app, KeyCode::Char('3'));
    call(&mut app, PhonesCall::Settings, settings_json());
    let out = draw(&app, 100, 30);
    for text in [
        TIMEZONE_LABEL,
        TIME_FORMAT_LABEL,
        NOT_MANAGED,
        RINGTONE_LABEL,
        "Suoneria 2",
    ] {
        assert!(out.contains(text), "manca «{text}»:\n{out}");
    }
    press(&mut app, KeyCode::Char('m'));
    // Fuso, formato dell'ora (24 ore) e suoneria (Suoneria 3).
    for _ in 0..4 {
        press(&mut app, KeyCode::Down);
    }
    type_text(&mut app, "Europe/Rome");
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::Right);
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::Right);
    let actions = press(&mut app, KeyCode::Enter);
    let [Action::Call { op, .. }] = actions.as_slice() else {
        panic!("atteso un solo comando: {actions:?}");
    };
    assert_eq!(
        *op,
        Op::ProvisioningSet {
            input: ProvisioningForm {
                sip_host: String::new(),
                resync_min: "60".into(),
                language: "it".into(),
                networks: String::new(),
                timezone: Some("Europe/Rome".into()),
                time_format: Some("h24".into()),
                ringtone: Some("ring3".into()),
            },
        }
    );
}

#[test]
fn templates_tab_lists_the_desk_models_and_asks_before_deleting() {
    let mut app = tenant();
    open_phones(&mut app, json!([]));
    press(&mut app, KeyCode::Char('4'));
    let now = app.now;
    assert!(app.on_tick(now).contains(&Action::Call {
        purpose: Purpose::Phones(PhonesCall::Templates),
        op: Op::PhoneTemplatesList,
    }));
    call(
        &mut app,
        PhonesCall::Templates,
        json!([{"vendor": "yealink", "model": "T54W", "keys": 3, "phones": 2}]),
    );
    let out = draw(&app, 100, 30);
    assert!(out.contains(TAB_TEMPLATES), "{out}");
    assert!(out.contains("Yealink T54W"), "{out}");
    assert!(
        out.contains(&format!("{TEMPLATE_PHONES_LABEL}: 2")),
        "{out}"
    );
    assert!(
        !out.contains("W70B"),
        "una base DECT non ha modelli dei tasti:\n{out}"
    );

    // Il T31P non ha un modello: niente da cancellare.
    assert!(press(&mut app, KeyCode::Char('x')).is_empty());
    assert!(app.overlays.is_empty());
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::Char('x'));
    let out = draw(&app, 100, 30);
    assert!(
        out.contains(&delete_template_question("T54W")[..40]),
        "{out}"
    );
    let actions = press(&mut app, KeyCode::Char('s'));
    let [Action::Call { op, .. }] = actions.as_slice() else {
        panic!("atteso un solo comando: {actions:?}");
    };
    assert_eq!(
        *op,
        Op::PhoneTemplateDelete {
            vendor: "yealink".into(),
            model: "T54W".into(),
        }
    );
    let Some(Action::Call { purpose, .. }) = actions.first() else {
        unreachable!()
    };
    app.on_reply(*purpose, Ok(Value::Null));
    assert!(draw(&app, 100, 30).contains(&format!("✓ {TEMPLATE_DELETED}")));

    // Invio apre il modello dei tasti e lo legge dal server.
    let actions = press(&mut app, KeyCode::Enter);
    assert_eq!(
        actions,
        vec![Action::Call {
            purpose: Purpose::Phones(PhonesCall::Keys),
            op: Op::PhoneTemplateGet {
                vendor: "yealink".into(),
                model: "T54W".into(),
            },
        }]
    );
}

/// Il server rifiuta i tasti con gli errori per posizione del pannello web
/// («Tasto N: messaggio»): il modulo resta aperto e li mostra; dopo
/// «togli» li mostra l'avviso.
#[test]
fn server_key_errors_are_shown_with_their_positions() {
    use yggdrasil_ui::phones::{KEY_EXTENSION_MISSING, KEY_SLOT_MISSING};
    use yggdrasil_ui::server::ManageError;
    let message = format!(
        "{}: {KEY_EXTENSION_MISSING}; {}: {KEY_SLOT_MISSING}",
        position_label(0, 1),
        position_label(0, 5)
    );
    let mut app = tenant();
    open_keys(&mut app, keys_json());
    press(&mut app, KeyCode::Char('m'));
    press(&mut app, KeyCode::Enter);
    app.on_reply(Purpose::KeysReread, Ok(keys_json()));
    app.on_reply(
        Purpose::Submit,
        Err(yggdrasil_tui::ClientError::Manage(ManageError::at(
            "keys", &message,
        ))),
    );
    assert!(matches!(app.overlays.last(), Some(Overlay::Form(_))));
    let out = draw(&app, 100, 30);
    let first = format!("{}: {}", position_label(0, 1), &KEY_EXTENSION_MISSING[..20]);
    assert!(out.contains(&first), "manca «{first}»:\n{out}");
    assert!(!out.contains(&format!("✓ {KEYS_SAVED}")), "{out}");

    // «Togli»: l'errore arriva al comando e va nell'avviso.
    let mut app = tenant();
    open_keys(&mut app, keys_json());
    press(&mut app, KeyCode::Char('x'));
    press(&mut app, KeyCode::Char('s'));
    let actions = call(
        &mut app,
        PhonesCall::RemoveKey {
            module: 0,
            index: 1,
        },
        keys_json(),
    );
    let [Action::Call { purpose, .. }] = actions.as_slice() else {
        panic!("atteso un solo comando: {actions:?}");
    };
    app.on_reply(
        *purpose,
        Err(yggdrasil_tui::ClientError::Manage(ManageError::at(
            "keys", &message,
        ))),
    );
    let out = draw(&app, 100, 30);
    assert!(out.contains(&first), "manca «{first}»:\n{out}");
}

/// Un modello dei tasti aperto prima che i tasti arrivino: «n» non apre
/// il modulo e lo dice, invece di non fare niente.
#[test]
fn new_key_before_the_keys_arrive_says_it_is_reading() {
    use yggdrasil_ui::phones::READING;
    let mut app = tenant();
    open_phones(&mut app, json!([]));
    press(&mut app, KeyCode::Char('4'));
    call(&mut app, PhonesCall::Templates, json!([]));
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::Enter);
    assert!(press(&mut app, KeyCode::Char('n')).is_empty());
    assert!(app.overlays.is_empty());
    let out = draw(&app, 100, 30);
    assert!(out.contains(READING), "{out}");
    // Non solo la riga «Lettura in corso…» della vista: anche l'avviso.
    assert!(out.matches(READING).count() >= 2, "{out}");
}

/// «p» (Personalizza partendo dal modello) chiede la copia al server (modo
/// `copy`, come il pulsante del web): il server copia solo i tasti che il
/// telefono usa e la TUI mostra quelli non copiati con il motivo.
#[test]
fn copy_from_template_shows_the_keys_not_copied() {
    use yggdrasil_ui::phones::{KEY_POSITION_MISSING, KEYS_NOT_COPIED, key_error_text};
    let mut app = tenant();
    let mut inherit = keys_json();
    inherit["mode"] = json!("inherit");
    open_keys(&mut app, inherit);
    let actions = press(&mut app, KeyCode::Char('p'));
    assert_eq!(
        actions,
        vec![Action::Call {
            purpose: Purpose::Phones(PhonesCall::CopyTemplate),
            op: Op::PhoneKeysSet {
                mac: T54W.into(),
                input: KeysForm {
                    mode: "copy".into(),
                    keys: Vec::new(),
                },
            },
        }]
    );
    let mut copied = keys_json();
    copied["skipped"] = json!([{"module": 1, "index": 3, "message": KEY_POSITION_MISSING}]);
    assert!(call(&mut app, PhonesCall::CopyTemplate, copied).is_empty());
    let out = draw(&app, 100, 30);
    assert!(
        out.contains(&format!(
            "✓ {KEYS_NOT_COPIED} ({}",
            &key_error_text(1, 3, KEY_POSITION_MISSING)[..18]
        )),
        "{out}"
    );
    // La vista è già quella dei tasti propri salvati.
    assert!(out.contains(KEYS_CUSTOM), "{out}");
    // Senza tasti saltati: solo l'esito.
    let mut app = tenant();
    let mut inherit = keys_json();
    inherit["mode"] = json!("inherit");
    open_keys(&mut app, inherit);
    press(&mut app, KeyCode::Char('p'));
    call(&mut app, PhonesCall::CopyTemplate, keys_json());
    let out = draw(&app, 100, 30);
    assert!(out.contains(&format!("✓ {KEYS_SAVED}")), "{out}");
    assert!(!out.contains(KEYS_NOT_COPIED), "{out}");
}

/// Pezzo 8: un tasto «Rubrica» salvato e scritto nel file si legge e si
/// mostra; il modulo lo propone senza valore e lo salva così.
#[test]
fn directory_key_is_shown_and_saved_without_a_value() {
    use yggdrasil_ui::phones::KEY_DIRECTORY;

    let mut app = tenant();
    let keys = json!({
        "mode": "custom",
        "keys": [
            {"module": 0, "index": 3, "kind": {"type": "directory"}, "label": null}
        ],
        "effective": [
            {"module": 0, "index": 3, "action": {"type": "directory"}, "label": "Rubrica"}
        ],
        "warnings": []
    });
    open_keys(&mut app, keys.clone());
    let out = draw(&app, 100, 30);
    assert!(out.contains(&position_label(0, 3)), "{out}");
    assert!(out.contains(KEY_DIRECTORY), "{out}");
    assert!(out.contains(EFFECTIVE_KEYS_LABEL), "{out}");
    // Modifica: «Rubrica» non chiede valori; si salva dopo aver riletto.
    assert!(press(&mut app, KeyCode::Char('m')).is_empty());
    let actions = press(&mut app, KeyCode::Enter);
    assert_eq!(
        actions,
        vec![Action::Call {
            purpose: Purpose::KeysReread,
            op: Op::PhoneKeysGet { mac: T54W.into() },
        }]
    );
    let actions = app.on_reply(Purpose::KeysReread, Ok(keys));
    assert_eq!(
        actions,
        vec![Action::Call {
            purpose: Purpose::Submit,
            op: Op::PhoneKeysSet {
                mac: T54W.into(),
                input: KeysForm {
                    mode: "custom".into(),
                    keys: vec![row(3, "directory", "", "")],
                },
            },
        }]
    );
}
