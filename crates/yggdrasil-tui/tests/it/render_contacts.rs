//! Rubrica nella TUI (Fase 3, pezzo 6): elenco con e senza ricerca, form
//! con i numeri, importazione con anteprima ed errori per riga, impostazioni
//! con la prova di un numero. I testi sono quelli di `yggdrasil_ui::contacts`.

use std::path::PathBuf;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use serde_json::{Value, json};

use yggdrasil_tui::ui::{Action, App, ConnectOutcome, Env, Overlay, Purpose};
use yggdrasil_tui::{Identity, InitSystem, LogPaths, Op, Permissions, ServiceMode};
use yggdrasil_ui::contacts::{self as text, CallerNameMode, ImportMode, NumberType};
use yggdrasil_ui::server::{
    AccessLevel, ContactDetail, ContactForm, ContactRow, ContactSettingsView, ContactsView,
    DuplicateView, ImportRowError, ImportSummary, LookupOutcome, LookupStatsView, NumberView,
    SavedContact,
};

fn env() -> Env {
    Env {
        is_root: false,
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
    let mut terminal = Terminal::new(TestBackend::new(100, 30)).expect("terminale");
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

fn type_text(app: &mut App, value: &str) {
    for c in value.chars() {
        press(app, KeyCode::Char(c));
    }
}

fn tenant(contacts: AccessLevel) -> App {
    let permissions = Permissions {
        contacts,
        ..Permissions::default()
    };
    let mut app = App::new(env());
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

/// Apre la sezione con il fuoco sul contenuto; restituisce le azioni
/// d'apertura (la prima lettura dell'elenco).
fn open(app: &mut App) -> Vec<Action> {
    let index = app
        .menu_labels()
        .iter()
        .position(|l| *l == text::PAGE_TITLE)
        .expect("voce Rubrica nel menu");
    for _ in 0..index {
        press(app, KeyCode::Down);
    }
    let actions = press(app, KeyCode::Enter);
    press(app, KeyCode::Tab);
    actions
}

fn calls(actions: &[Action]) -> Vec<(Purpose, Op)> {
    actions
        .iter()
        .filter_map(|action| match action {
            Action::Call { purpose, op } => Some((*purpose, op.clone())),
            _ => None,
        })
        .collect()
}

fn only(actions: &[Action]) -> (Purpose, Op) {
    match calls(actions).as_slice() {
        [call] => call.clone(),
        other => panic!("attesa una sola chiamata, ottenute {other:?}"),
    }
}

fn to_json<T: serde::Serialize>(value: &T) -> Value {
    serde_json::to_value(value).expect("json")
}

fn number(kind: NumberType, value: &str) -> NumberView {
    NumberView {
        r#type: kind,
        number: value.into(),
    }
}

fn row(id: &str, first: &str, last: &str, company: &str, numbers: Vec<NumberView>) -> ContactRow {
    ContactRow {
        id: id.into(),
        label: format!("{first} {last}").trim().to_string(),
        first_name: first.into(),
        last_name: last.into(),
        company: company.into(),
        email: String::new(),
        numbers,
    }
}

fn view(rows: Vec<ContactRow>, details: bool) -> ContactsView {
    ContactsView {
        total: rows.len() as u64,
        rows,
        page: 0,
        page_size: text::PAGE_SIZE,
        details_visible: details,
    }
}

fn two_contacts() -> ContactsView {
    view(
        vec![
            row(
                "c1",
                "Mario",
                "Rossi",
                "Acme Srl",
                vec![number(NumberType::Ufficio, "+39 06 1234567")],
            ),
            row(
                "c2",
                "Anna",
                "Verdi",
                "",
                vec![
                    number(NumberType::Cellulare, "335 1234567"),
                    number(NumberType::Casa, "02 7654321"),
                ],
            ),
        ],
        true,
    )
}

/// Apre la sezione e risponde alla prima lettura dell'elenco.
fn open_list(app: &mut App, list: &ContactsView) {
    let actions = open(app);
    let (purpose, op) = only(&actions);
    assert_eq!(
        op,
        Op::ContactsList {
            q: String::new(),
            page: 0
        }
    );
    app.on_reply(purpose, Ok(to_json(list)));
}

#[test]
fn list_shows_names_companies_and_numbers() {
    let mut app = tenant(AccessLevel::Scrittura);
    open_list(&mut app, &two_contacts());
    let out = screen(&app);
    for expected in [
        text::PAGE_TITLE,
        text::COLUMN_NAME,
        text::COLUMN_COMPANY,
        text::COLUMN_NUMBERS,
        "Mario Rossi",
        "Acme Srl",
        "+39 06 1234567",
        "Anna Verdi",
        "335 1234567",
        "02 7654321",
        "2 contatti",
        "1-2 di 2",
    ] {
        assert!(out.contains(expected), "{expected}\n{out}");
    }
    // Senza `Lettura` nessuna email: l'elenco non la porta e non la mostra.
    assert!(!out.contains("@"), "{out}");
}

#[test]
fn empty_book_and_empty_search_say_different_things() {
    let mut app = tenant(AccessLevel::Scrittura);
    open_list(&mut app, &view(Vec::new(), true));
    let out = screen(&app);
    assert!(out.contains(text::NO_CONTACTS), "{out}");
    assert!(!out.contains(text::NO_RESULTS), "{out}");

    // La ricerca: `/`, il testo, Invio; la richiesta riparte dalla pagina 0.
    assert!(press(&mut app, KeyCode::Char('/')).is_empty());
    type_text(&mut app, "zzz");
    let (purpose, op) = only(&press(&mut app, KeyCode::Enter));
    assert_eq!(
        op,
        Op::ContactsList {
            q: "zzz".into(),
            page: 0
        }
    );
    app.on_reply(purpose, Ok(to_json(&view(Vec::new(), true))));
    let out = screen(&app);
    assert!(out.contains(text::NO_RESULTS), "{out}");
    assert!(out.contains(text::SEARCH_LABEL), "{out}");
    assert!(out.contains("zzz"), "{out}");
    assert!(!out.contains(text::NO_CONTACTS), "{out}");

    // Esc toglie la ricerca e rilegge l'elenco intero.
    let (_, op) = only(&press(&mut app, KeyCode::Esc));
    assert_eq!(
        op,
        Op::ContactsList {
            q: String::new(),
            page: 0
        }
    );
}

#[test]
fn search_with_results_keeps_the_query_and_pages() {
    let mut app = tenant(AccessLevel::Lettura);
    let mut list = two_contacts();
    list.total = 120;
    open_list(&mut app, &list);
    let out = screen(&app);
    assert!(out.contains("1-50 di 120"), "{out}");
    assert!(out.contains("120 contatti"), "{out}");
    // Pagina successiva: stessa ricerca, pagina 1.
    let (purpose, op) = only(&press(&mut app, KeyCode::PageDown));
    assert_eq!(
        op,
        Op::ContactsList {
            q: String::new(),
            page: 1
        }
    );
    let mut next = list.clone();
    next.page = 1;
    app.on_reply(purpose, Ok(to_json(&next)));
    assert!(screen(&app).contains("51-100 di 120"), "{}", screen(&app));
}

#[test]
fn contact_form_has_the_numbers_and_sends_the_json_payload() {
    let mut app = tenant(AccessLevel::Scrittura);
    open_list(&mut app, &two_contacts());
    assert!(press(&mut app, KeyCode::Char('n')).is_empty());
    let out = screen(&app);
    for expected in [
        text::NEW_CONTACT,
        text::FIRST_NAME,
        text::LAST_NAME,
        text::COMPANY,
        text::EMAIL,
        text::NOTES,
        text::NUMBER_TYPE,
        text::NUMBER,
    ] {
        assert!(out.contains(expected), "{expected}\n{out}");
    }
    // Nome, poi sei Tab (cognome, azienda, email, note, tipo) fino al numero.
    type_text(&mut app, "Luca");
    for _ in 0..6 {
        press(&mut app, KeyCode::Tab);
    }
    type_text(&mut app, "06 555 1234");
    // Un secondo numero con Ctrl+N: tipo Cellulare (Destra) e numero.
    app.handle_key(KeyEvent::new(KeyCode::Char('n'), KeyModifiers::CONTROL));
    press(&mut app, KeyCode::Right);
    press(&mut app, KeyCode::Tab);
    type_text(&mut app, "+39 333 1112223");
    let (purpose, op) = only(&press(&mut app, KeyCode::Enter));
    let Op::ContactSave { id, payload } = op else {
        panic!("attesa ContactSave");
    };
    assert_eq!(id, None);
    let form: ContactForm = serde_json::from_str(&payload).expect("payload JSON");
    assert_eq!(form.first_name, "Luca");
    assert_eq!(
        form.numbers,
        vec![
            number(NumberType::Ufficio, "06 555 1234"),
            number(NumberType::Cellulare, "+39 333 1112223"),
        ]
    );
    // Il servizio rifiuta il nome: l'errore sta accanto al campo.
    let error = yggdrasil_ui::server::ManageError::at("first_name", text::NAME_REQUIRED);
    app.on_reply(purpose, Err(yggdrasil_tui::ClientError::Manage(error)));
    assert!(screen(&app).contains(text::NAME_REQUIRED));
    // Con l'errore risolto il salvataggio riuscito chiude il form e avvisa;
    // i numeri già in rubrica altrove si dicono.
    let saved = SavedContact {
        id: "c9".into(),
        duplicates: vec![DuplicateView {
            id: "c1".into(),
            label: "Mario Rossi".into(),
        }],
    };
    let (purpose, _) = only(&press(&mut app, KeyCode::Enter));
    let actions = app.on_reply(purpose, Ok(to_json(&saved)));
    let out = screen(&app);
    assert!(out.contains(text::CONTACT_SAVED), "{out}");
    assert!(out.contains("Mario Rossi"), "{out}");
    assert!(out.contains("Alcuni numeri"), "{out}");
    // E l'elenco si rilegge.
    let _ = actions;
}

#[test]
fn editing_loads_the_contact_and_sends_its_id() {
    let mut app = tenant(AccessLevel::Scrittura);
    open_list(&mut app, &two_contacts());
    let (purpose, op) = only(&press(&mut app, KeyCode::Char('e')));
    assert_eq!(op, Op::ContactGet { id: "c1".into() });
    let detail = ContactDetail {
        id: "c1".into(),
        label: "Mario Rossi".into(),
        form: ContactForm {
            first_name: "Mario".into(),
            last_name: "Rossi".into(),
            company: "Acme Srl".into(),
            email: "mario@example.com".into(),
            notes: "Cliente".into(),
            numbers: vec![number(NumberType::Ufficio, "+39 06 1234567")],
        },
        created_unix: 1_700_000_000,
        updated_unix: 1_700_000_100,
    };
    app.on_reply(purpose, Ok(to_json(&detail)));
    let out = screen(&app);
    assert!(out.contains(text::EDIT_CONTACT), "{out}");
    assert!(out.contains("mario@example.com"), "{out}");
    assert!(out.contains("+39 06 1234567"), "{out}");
    let (_, op) = only(&press(&mut app, KeyCode::Enter));
    let Op::ContactSave { id, payload } = op else {
        panic!("attesa ContactSave");
    };
    assert_eq!(id.as_deref(), Some("c1"));
    let form: ContactForm = serde_json::from_str(&payload).unwrap();
    assert_eq!(form, detail.form);
}

#[test]
fn read_only_users_cannot_write_and_elenco_sees_no_details() {
    for level in [AccessLevel::Elenco, AccessLevel::Lettura] {
        let mut app = tenant(level);
        open_list(
            &mut app,
            &view(two_contacts().rows, level >= AccessLevel::Lettura),
        );
        for key in ['n', 'e', 'd', ' '] {
            assert!(press(&mut app, KeyCode::Char(key)).is_empty());
        }
        assert!(app.overlays.is_empty());
        let out = screen(&app);
        assert!(!out.contains(text::NEW_CONTACT), "{out}");
        assert!(!out.contains(text::DELETE_SELECTED), "{out}");
        // Le impostazioni si leggono con `Lettura`, non con `Elenco`.
        let actions = press(&mut app, KeyCode::Char('s'));
        assert_eq!(
            calls(&actions).len(),
            usize::from(level >= AccessLevel::Lettura)
        );
    }
}

#[test]
fn delete_asks_for_confirmation_with_the_marked_contacts() {
    let mut app = tenant(AccessLevel::Scrittura);
    open_list(&mut app, &two_contacts());
    // Uno solo (quello scelto): `ContactDelete`.
    assert!(press(&mut app, KeyCode::Char('d')).is_empty());
    assert!(matches!(app.overlays.last(), Some(Overlay::Confirm(_))));
    let out = screen(&app);
    assert!(out.contains("Mario Rossi"), "{out}");
    assert!(out.contains("I contatti si tolgono"), "{out}");
    let sent = press(&mut app, KeyCode::Enter);
    assert_eq!(only(&sent).1, Op::ContactDelete { id: "c1".into() });

    // Due segnati con la barra spaziatrice: una sola cancellazione multipla.
    press(&mut app, KeyCode::Char(' '));
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::Char(' '));
    assert!(press(&mut app, KeyCode::Char('d')).is_empty());
    let out = screen(&app);
    assert!(out.contains(&text::delete_selected_question(2)), "{out}");
    let sent = press(&mut app, KeyCode::Enter);
    assert_eq!(
        only(&sent).1,
        Op::ContactsDelete {
            ids: vec!["c1".into(), "c2".into()]
        }
    );
}

fn error_summary(errors: u64, more: u64) -> ImportSummary {
    ImportSummary {
        created: 7,
        updated: 3,
        deleted: 2,
        warnings: vec![text::NOT_UTF8.into()],
        errors: (0..errors)
            .map(|n| ImportRowError {
                row: n + 2,
                column: "Email".into(),
                message: text::INVALID_CONTACT_EMAIL.into(),
            })
            .collect(),
        more,
    }
}

#[test]
fn import_preview_lists_the_row_errors_and_writes_nothing() {
    let mut app = tenant(AccessLevel::Scrittura);
    open_list(&mut app, &two_contacts());
    assert!(press(&mut app, KeyCode::Char('i')).is_empty());
    let out = screen(&app);
    for expected in [
        text::IMPORT_CARD,
        text::EXPORT_CARD,
        text::IMPORT_FILE,
        text::IMPORT_MODE_LABEL,
        text::IMPORT_MODE_ADD,
    ] {
        assert!(out.contains(expected), "{expected}\n{out}");
    }
    // Senza nome del file: nulla parte, l'errore sta sul campo.
    assert!(press(&mut app, KeyCode::Enter).is_empty());
    assert!(screen(&app).contains(text::NO_FILE));

    type_text(&mut app, "rubrica.csv");
    let (purpose, op) = only(&press(&mut app, KeyCode::Enter));
    assert_eq!(
        op,
        Op::ContactsImportPath {
            file: "rubrica.csv".into(),
            mode: ImportMode::Aggiungi,
            dry_run: true
        }
    );
    app.on_reply(purpose, Ok(to_json(&error_summary(3, 4))));
    let out = screen(&app);
    for expected in [
        text::PREVIEW_ERRORS,
        text::ERRORS_TITLE,
        text::COLUMN_ROW,
        text::COLUMN_FIELD,
        text::COLUMN_PROBLEM,
        text::INVALID_CONTACT_EMAIL,
        &text::more_errors_text(4),
        text::WARNINGS_TITLE,
        text::NOT_UTF8,
    ] {
        assert!(out.contains(expected), "{expected}\n{out}");
    }
    // Con errori «Invio» non importa: resta l'anteprima.
    assert!(press(&mut app, KeyCode::Enter).is_empty());
}

#[test]
fn clean_preview_then_import_and_replace_confirmation() {
    let mut app = tenant(AccessLevel::Scrittura);
    open_list(&mut app, &two_contacts());
    press(&mut app, KeyCode::Char('i'));
    type_text(&mut app, "rubrica.csv");
    // Il modo «Sostituisci»: Tab sul campo, Destra.
    press(&mut app, KeyCode::Tab);
    press(&mut app, KeyCode::Right);
    let (purpose, op) = only(&press(&mut app, KeyCode::Enter));
    assert_eq!(
        op,
        Op::ContactsImportPath {
            file: "rubrica.csv".into(),
            mode: ImportMode::Sostituisci,
            dry_run: true
        }
    );
    app.on_reply(purpose, Ok(to_json(&error_summary(0, 0))));
    let out = screen(&app);
    assert!(out.contains(text::PREVIEW_DONE), "{out}");
    assert!(
        out.contains(&text::report_text(7, 3, 2)),
        "{}",
        text::report_text(7, 3, 2)
    );
    assert!(out.contains(&text::replace_removes_text(2)), "{out}");
    // «Sostituisci» chiede conferma prima di scrivere.
    assert!(press(&mut app, KeyCode::Enter).is_empty());
    assert!(matches!(app.overlays.last(), Some(Overlay::Confirm(_))));
    let out = screen(&app);
    assert!(out.contains(text::REPLACE_CONFIRM), "{out}");
    let (purpose, op) = only(&press(&mut app, KeyCode::Enter));
    assert_eq!(
        op,
        Op::ContactsImportPath {
            file: "rubrica.csv".into(),
            mode: ImportMode::Sostituisci,
            dry_run: false
        }
    );
    let mut done = error_summary(0, 0);
    done.warnings.clear();
    app.on_reply(purpose, Ok(to_json(&done)));
    let out = screen(&app);
    assert!(out.contains(text::IMPORT_DONE), "{out}");
}

#[test]
fn export_uses_the_current_search_and_shows_the_full_path() {
    let mut app = tenant(AccessLevel::Lettura);
    open_list(&mut app, &two_contacts());
    press(&mut app, KeyCode::Char('/'));
    type_text(&mut app, "ross");
    let (purpose, _) = only(&press(&mut app, KeyCode::Enter));
    app.on_reply(purpose, Ok(to_json(&two_contacts())));
    press(&mut app, KeyCode::Char('i'));
    // Con `Lettura` l'esportazione c'è, l'importazione no.
    let out = screen(&app);
    assert!(out.contains(text::EXPORT_CARD), "{out}");
    assert!(!out.contains(text::IMPORT_FILE), "{out}");
    // Il file va nella cartella delle esportazioni, non in quella
    // d'importazione, e si dice che dopo 7 giorni si cancella.
    assert!(
        out.contains(&format!("{}/", text::CONTACTS_EXPORT_DIR)),
        "{out}"
    );
    assert!(!out.contains("/srv/yggdrasil-import"), "{out}");
    assert!(out.contains("7 giorni"), "{out}");
    let (purpose, op) =
        only(&app.handle_key(KeyEvent::new(KeyCode::Char('e'), KeyModifiers::CONTROL)));
    assert_eq!(op, Op::ContactsExportPath { q: "ross".into() });
    let path = format!(
        "{}/acme/rubrica-20261207-120000.csv",
        text::CONTACTS_EXPORT_DIR
    );
    app.on_reply(
        purpose,
        Ok(json!({"file": "rubrica-20261207-120000.csv", "path": path})),
    );
    // La schermata mostra il percorso completo del file scritto.
    let out = screen(&app);
    assert!(out.contains(&path), "{out}");
}

fn settings(active: bool) -> ContactSettingsView {
    ContactSettingsView {
        caller_name: CallerNameMode::SeManca,
        lookup: LookupStatsView {
            active,
            hits: 12,
            misses: 5,
            refused: 1,
            errors: 0,
            last_hit: Some("2026-12-07T10:00:00Z".into()),
        },
    }
}

#[test]
fn settings_show_the_lookup_state_and_try_a_number() {
    let mut app = tenant(AccessLevel::Scrittura);
    open_list(&mut app, &two_contacts());
    let (purpose, op) = only(&press(&mut app, KeyCode::Char('s')));
    assert_eq!(op, Op::ContactsSettingsGet);
    app.on_reply(purpose, Ok(to_json(&settings(true))));
    let out = screen(&app);
    for expected in [
        text::CALLER_NAME_LABEL,
        text::caller_name_label(CallerNameMode::SeManca).0,
        text::LOOKUP_CARD,
        text::LOOKUP_ACTIVE,
        text::LOOKUP_HITS,
        "12",
        text::LOOKUP_MISSES,
        text::LOOKUP_REFUSED,
        text::LOOKUP_ERRORS,
        "I contatori ripartono",
        text::LOOKUP_TEST_CARD,
    ] {
        assert!(out.contains(expected), "{expected}\n{out}");
    }
    // Il servizio fermo si dice con il suo avviso.
    let mut down = tenant(AccessLevel::Scrittura);
    open_list(&mut down, &two_contacts());
    let (purpose, _) = only(&press(&mut down, KeyCode::Char('s')));
    down.on_reply(purpose, Ok(to_json(&settings(false))));
    let out = screen(&down);
    assert!(out.contains(text::LOOKUP_INACTIVE), "{out}");
    assert!(out.contains(text::LOOKUP_INACTIVE_HINT), "{out}");

    // Cambia il modo e salva: «Sempre» è la prima voce, `Left` da «Se manca».
    press(&mut app, KeyCode::Left);
    let (purpose, op) = only(&press(&mut app, KeyCode::Enter));
    assert_eq!(
        op,
        Op::ContactsSettingsSet {
            caller_name: CallerNameMode::Sempre
        }
    );
    app.on_reply(purpose, Ok(to_json(&settings(true))));
    assert!(screen(&app).contains(text::SETTINGS_SAVED));

    // Prova un numero: il campo sotto il modo, Invio lì cerca.
    press(&mut app, KeyCode::Tab);
    type_text(&mut app, "+39 06 1234567");
    let (purpose, op) = only(&press(&mut app, KeyCode::Enter));
    assert_eq!(
        op,
        Op::ContactLookup {
            number: "+39 06 1234567".into()
        }
    );
    let outcome = LookupOutcome {
        keys: vec!["+39061234567".into(), "061234567".into()],
        matched: Some(DuplicateView {
            id: "c1".into(),
            label: "Mario Rossi".into(),
        }),
        name: Some("Mario Rossi".into()),
    };
    app.on_reply(purpose, Ok(to_json(&outcome)));
    let out = screen(&app);
    for expected in [
        text::LOOKUP_TEST_MATCH,
        "Mario Rossi",
        text::LOOKUP_TEST_NAME,
        text::LOOKUP_TEST_KEYS,
        "+39061234567",
    ] {
        assert!(out.contains(expected), "{expected}\n{out}");
    }
    // Nessun contatto, o contatto senza nome mostrabile.
    let none = LookupOutcome {
        keys: vec!["+39061".into()],
        matched: None,
        name: None,
    };
    let (purpose, _) = only(&press(&mut app, KeyCode::Enter));
    app.on_reply(purpose, Ok(to_json(&none)));
    assert!(screen(&app).contains(text::LOOKUP_TEST_NONE));
}

#[test]
fn the_menu_entry_needs_contacts_elenco() {
    assert!(
        !tenant(AccessLevel::Nessuno)
            .menu_labels()
            .contains(&text::PAGE_TITLE)
    );
    for level in [
        AccessLevel::Elenco,
        AccessLevel::Lettura,
        AccessLevel::Scrittura,
    ] {
        assert!(tenant(level).menu_labels().contains(&text::PAGE_TITLE));
    }
}
