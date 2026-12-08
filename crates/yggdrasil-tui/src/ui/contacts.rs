//! Sezione Rubrica del tenant (Fase 3, pezzo 6): elenco con ricerca e
//! pagine, dettaglio, modulo del contatto con i numeri, cancellazione con
//! conferma (anche multipla), importazione dalla cartella
//! `/srv/yggdrasil-import/<slug>/` ed esportazione nella cartella
//! `/var/lib/yggdrasil/exports/<slug>/` (il file non viaggia nel canale),
//! impostazioni del nome del chiamante con lo stato della ricerca e «Prova un
//! numero». Testi, tipi e limiti sono quelli di `yggdrasil_ui::contacts`.
//!
//! Permessi (come la REST): `Elenco` vede nomi, azienda e numeri; `Lettura`
//! aggiunge email, note, dettaglio, esportazione e impostazioni; `Scrittura`
//! modifica, cancella e importa. Il servizio toglie email e note sotto
//! `Lettura`: qui non si nascondono, non arrivano.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::Line;
use ratatui::widgets::Paragraph;
use serde_json::Value;

use yggdrasil_ui::contacts::{
    self as text, CONTACTS_EXPORT_DIR, CallerNameMode, ImportMode, MAX_NUMBERS, NumberType,
    caller_name_label, number_type_label,
};
use yggdrasil_ui::server::{
    AccessLevel, ContactDetail, ContactForm, ContactRow, ContactSettingsView, ContactsView as Page,
    ImportSummary, LookupOutcome, LookupStatsView, ManageError, NumberView, SavedContact,
};

use crate::protocol::{ExportedFile, Identity, Op};
use crate::ui::app::{Action, Effects, Notice, Overlay, Purpose, decode};
use crate::ui::confirm::{Confirm, Then};
use crate::ui::form::{Field, Form, FormEvent};
use crate::ui::layout::{KeyHint, error_style, muted_style, wrapped};
use crate::ui::manage::{clip, fit, heading, item};
use crate::ui::shell::Ctx;

/// Che cosa chiede la sezione (con [`Purpose::Contacts`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContactsCall {
    /// Pagina dell'elenco, con il numero della richiesta: una risposta
    /// superata da una più recente si scarta.
    List(u32),
    /// Dettaglio da mostrare.
    Detail,
    /// Dettaglio per il modulo di modifica.
    Edit,
    Save,
    Settings,
    SettingsSave,
    Lookup,
    /// Anteprima dell'importazione: nulla è scritto.
    Preview,
    Import,
    Export,
}

/// Campi dei numeri del modulo: tipo e numero di ogni riga.
const NUMBER_FIELDS: [(&str, &str); MAX_NUMBERS] = [
    ("n1_type", "n1_number"),
    ("n2_type", "n2_number"),
    ("n3_type", "n3_number"),
    ("n4_type", "n4_number"),
    ("n5_type", "n5_number"),
    ("n6_type", "n6_number"),
    ("n7_type", "n7_number"),
    ("n8_type", "n8_number"),
];

const MAX_NAME_CHARS: usize = 100;
const MAX_COMPANY_CHARS: usize = 150;
const MAX_EMAIL_CHARS: usize = 254;
const MAX_NOTES_CHARS: usize = 2000;
const EXPORTED: &str = "Esportato";
const LAST_FILE: &str = "Ultimo file";
const ADD_NUMBER_KEY: &str = "Ctrl+N";
const EXPORT_KEY: &str = "Ctrl+E";

/// Il modulo del contatto.
#[derive(Debug, Clone)]
struct EditBox {
    id: Option<String>,
    form: Form,
    busy: bool,
}

/// Passo dell'importazione.
#[derive(Debug, Clone)]
enum Step {
    /// Nome del file e modo.
    Form,
    /// Anteprima o esito: il riepilogo del servizio.
    Report { summary: ImportSummary, done: bool },
}

/// Importazione ed esportazione.
#[derive(Debug, Clone)]
struct ImportBox {
    /// Senza `Scrittura` il modulo non c'è: resta l'esportazione.
    form: Option<Form>,
    step: Step,
    busy: bool,
    exported: Option<String>,
}

/// Impostazioni e «Prova un numero».
#[derive(Debug, Clone)]
struct SettingsBox {
    form: Form,
    stats: Option<LookupStatsView>,
    outcome: Option<LookupOutcome>,
    busy: bool,
}

#[derive(Debug, Clone)]
enum Mode {
    List,
    /// Riquadro della ricerca.
    Search(Form),
    Detail(Box<ContactDetail>),
    Edit(Box<EditBox>),
    Import(Box<ImportBox>),
    Settings(Box<SettingsBox>),
}

#[derive(Debug, Clone)]
pub struct ContactsView {
    /// Ricerca applicata all'elenco.
    query: String,
    /// Pagina mostrata (da 0).
    page_no: u64,
    /// Ricerca e pagina della richiesta in volo.
    pending: (String, u64),
    seq: u32,
    page: Option<Page>,
    error: Option<String>,
    load: bool,
    selected: usize,
    /// Contatti segnati per la cancellazione multipla, nell'ordine.
    marked: Vec<String>,
    mode: Mode,
}

impl Default for ContactsView {
    fn default() -> Self {
        Self::new()
    }
}

fn level_of(ctx: &Ctx) -> AccessLevel {
    match ctx.identity {
        Identity::Tenant { permissions, .. } => permissions.contacts,
        Identity::Platform { .. } => AccessLevel::Nessuno,
    }
}

fn tenant_of<'a>(ctx: &'a Ctx) -> &'a str {
    match ctx.identity {
        Identity::Tenant { tenant, .. } => tenant,
        Identity::Platform { .. } => "",
    }
}

fn type_options() -> Vec<(String, String)> {
    NumberType::ALL
        .into_iter()
        .map(|kind| {
            (
                kind.value().to_string(),
                number_type_label(kind).to_string(),
            )
        })
        .collect()
}

fn number_fields(slot: usize, kind: &str, number: &str) -> [Field; 2] {
    let (type_name, number_name) = NUMBER_FIELDS[slot];
    [
        Field::select(
            type_name,
            &format!("{} {}", text::NUMBER_TYPE, slot + 1),
            type_options(),
        )
        .with_value(kind),
        Field::text(number_name, &format!("{} {}", text::NUMBER, slot + 1))
            .with_value(number)
            .hint(text::NUMBERS_HINT),
    ]
}

/// Il modulo di un contatto: un posto per ogni numero e uno libero.
fn edit_form(title: &str, contact: &ContactForm) -> Form {
    let mut fields = vec![
        Field::text("first_name", text::FIRST_NAME)
            .with_value(contact.first_name.clone())
            .max_chars(MAX_NAME_CHARS)
            .hint(text::NAME_HINT),
        Field::text("last_name", text::LAST_NAME)
            .with_value(contact.last_name.clone())
            .max_chars(MAX_NAME_CHARS)
            .hint(text::NAME_HINT),
        Field::text("company", text::COMPANY)
            .with_value(contact.company.clone())
            .max_chars(MAX_COMPANY_CHARS)
            .hint(text::NAME_HINT),
        Field::text("email", text::EMAIL)
            .with_value(contact.email.clone())
            .max_chars(MAX_EMAIL_CHARS),
        Field::text("notes", text::NOTES)
            .with_value(contact.notes.clone())
            .max_chars(MAX_NOTES_CHARS),
    ];
    let slots = (contact.numbers.len() + 1).clamp(1, MAX_NUMBERS);
    for slot in 0..slots {
        let (kind, number) = contact
            .numbers
            .get(slot)
            .map_or((NumberType::Ufficio.value(), ""), |n| {
                (n.r#type.value(), n.number.as_str())
            });
        fields.extend(number_fields(slot, kind, number));
    }
    Form::new(title, fields)
}

/// Il contatto dai valori del modulo: un numero vuoto si toglie.
fn contact_form(form: &Form) -> ContactForm {
    let numbers = NUMBER_FIELDS
        .iter()
        .filter_map(|(type_name, number_name)| {
            form.field(number_name)?;
            let number = form.value(number_name).trim();
            (!number.is_empty()).then(|| NumberView {
                r#type: NumberType::from_value(form.value(type_name)).unwrap_or(NumberType::Altro),
                number: number.to_string(),
            })
        })
        .collect();
    ContactForm {
        first_name: form.value("first_name").trim().to_string(),
        last_name: form.value("last_name").trim().to_string(),
        company: form.value("company").trim().to_string(),
        email: form.value("email").trim().to_string(),
        notes: form.value("notes").trim().to_string(),
        numbers,
    }
}

fn import_form() -> Form {
    Form::new(
        text::IMPORT_CARD,
        vec![
            Field::text("file", text::IMPORT_FILE).hint(text::IMPORT_FILE_HINT),
            Field::select(
                "mode",
                text::IMPORT_MODE_LABEL,
                vec![
                    (
                        ImportMode::Aggiungi.value().to_string(),
                        text::IMPORT_MODE_ADD.to_string(),
                    ),
                    (
                        ImportMode::Sostituisci.value().to_string(),
                        text::IMPORT_MODE_REPLACE.to_string(),
                    ),
                ],
            )
            .option_hints(vec![
                (
                    ImportMode::Aggiungi.value().to_string(),
                    text::IMPORT_MODE_ADD_HINT.to_string(),
                ),
                (
                    ImportMode::Sostituisci.value().to_string(),
                    text::IMPORT_MODE_REPLACE_HINT.to_string(),
                ),
            ]),
        ],
    )
}

fn settings_form(mode: CallerNameMode) -> Form {
    let options = CallerNameMode::ALL
        .into_iter()
        .map(|mode| {
            (
                mode.value().to_string(),
                caller_name_label(mode).0.to_string(),
            )
        })
        .collect();
    let hints = CallerNameMode::ALL
        .into_iter()
        .map(|mode| {
            (
                mode.value().to_string(),
                caller_name_label(mode).1.to_string(),
            )
        })
        .collect();
    Form::new(
        text::LOOKUP_CARD,
        vec![
            Field::select("caller_name", text::CALLER_NAME_LABEL, options)
                .with_value(mode.value())
                .option_hints(hints),
            Field::text("number", text::LOOKUP_TEST_LABEL)
                .hint(text::LOOKUP_TEST_PLACEHOLDER)
                .max_chars(40),
        ],
    )
}

fn import_mode(form: &Form) -> ImportMode {
    ImportMode::from_value(form.value("mode")).unwrap_or(ImportMode::Aggiungi)
}

fn import_op(form: &Form, dry_run: bool) -> Op {
    Op::ContactsImportPath {
        file: form.value("file").trim().to_string(),
        mode: import_mode(form),
        dry_run,
    }
}

impl ContactsView {
    pub fn new() -> Self {
        Self {
            query: String::new(),
            page_no: 0,
            pending: (String::new(), 0),
            seq: 0,
            page: None,
            error: None,
            load: true,
            selected: 0,
            marked: Vec::new(),
            mode: Mode::List,
        }
    }

    fn request(&mut self, q: String, page: u64) -> Action {
        self.seq = self.seq.wrapping_add(1);
        self.pending = (q.clone(), page);
        Action::Call {
            purpose: Purpose::Contacts(ContactsCall::List(self.seq)),
            op: Op::ContactsList { q, page },
        }
    }

    pub fn tick(&mut self) -> Vec<Action> {
        if !std::mem::take(&mut self.load) {
            return Vec::new();
        }
        let (q, page) = (self.query.clone(), self.page_no);
        vec![self.request(q, page)]
    }

    pub fn refresh(&mut self) {
        self.load = true;
        self.marked.clear();
    }

    /// Un modulo riceve testo: tutti i tasti vanno a lui.
    pub fn captures_input(&self) -> bool {
        !matches!(self.mode, Mode::List | Mode::Detail(_))
    }

    /// `Esc` serve alla sezione: chiude il dettaglio o il modulo, toglie la
    /// ricerca.
    pub fn handles_esc(&self) -> bool {
        !matches!(self.mode, Mode::List) || !self.query.is_empty()
    }

    fn rows(&self) -> &[ContactRow] {
        self.page.as_ref().map_or(&[], |page| page.rows.as_slice())
    }

    fn current(&self) -> Option<&ContactRow> {
        self.rows().get(self.selected)
    }

    // --- Risposte ---------------------------------------------------------

    pub fn on_reply(&mut self, call: ContactsCall, result: Result<Value, ManageError>) -> Effects {
        match call {
            ContactsCall::List(seq) => self.on_list(seq, result),
            ContactsCall::Detail | ContactsCall::Edit => {
                match result.and_then(decode::<ContactDetail>) {
                    Ok(detail) => {
                        self.mode = if call == ContactsCall::Edit {
                            Mode::Edit(Box::new(EditBox {
                                id: Some(detail.id.clone()),
                                form: edit_form(text::EDIT_CONTACT, &detail.form),
                                busy: false,
                            }))
                        } else {
                            Mode::Detail(Box::new(detail))
                        };
                        Effects::default()
                    }
                    Err(error) => Effects::notice(Notice::error(error.message)),
                }
            }
            ContactsCall::Save => self.on_save(result),
            ContactsCall::Settings | ContactsCall::SettingsSave => self.on_settings(call, result),
            ContactsCall::Lookup => {
                let Mode::Settings(settings) = &mut self.mode else {
                    return Effects::default();
                };
                settings.busy = false;
                match result.and_then(decode::<LookupOutcome>) {
                    Ok(outcome) => settings.outcome = Some(outcome),
                    Err(error) => settings.form.apply_error(&ManageError {
                        field: Some("number".to_string()),
                        message: error.message,
                    }),
                }
                Effects::default()
            }
            ContactsCall::Preview | ContactsCall::Import => self.on_import(call, result),
            ContactsCall::Export => {
                if let Mode::Import(import) = &mut self.mode {
                    import.busy = false;
                }
                match result.and_then(decode::<ExportedFile>) {
                    Ok(exported) => {
                        if let Mode::Import(import) = &mut self.mode {
                            import.exported = Some(exported.path.clone());
                        }
                        Effects::notice(Notice::ok(format!("{EXPORTED}: {}", exported.path)))
                    }
                    Err(error) => Effects::notice(Notice::error(error.message)),
                }
            }
        }
    }

    fn on_list(&mut self, seq: u32, result: Result<Value, ManageError>) -> Effects {
        if seq != self.seq {
            return Effects::default();
        }
        match result.and_then(decode::<Page>) {
            Ok(page) => {
                self.query = self.pending.0.clone();
                self.page_no = self.pending.1;
                self.error = None;
                if matches!(self.mode, Mode::Search(_)) {
                    self.mode = Mode::List;
                }
                self.selected = self.selected.min(page.rows.len().saturating_sub(1));
                self.page = Some(page);
            }
            Err(error) => match &mut self.mode {
                Mode::Search(form) => form.apply_error(&ManageError {
                    field: Some("q".to_string()),
                    message: error.message,
                }),
                _ => self.error = Some(error.message),
            },
        }
        Effects::default()
    }

    fn on_save(&mut self, result: Result<Value, ManageError>) -> Effects {
        let Mode::Edit(edit) = &mut self.mode else {
            return Effects::default();
        };
        edit.busy = false;
        match result.and_then(decode::<SavedContact>) {
            Ok(saved) => {
                self.mode = Mode::List;
                self.load = true;
                let mut effects = Effects::notice(Notice::ok(text::CONTACT_SAVED));
                if !saved.duplicates.is_empty() {
                    let labels: Vec<String> = saved
                        .duplicates
                        .iter()
                        .map(|duplicate| duplicate.label.clone())
                        .collect();
                    effects.overlay = Some(Overlay::Confirm(Confirm::notice(
                        text::CONTACT_SAVED,
                        vec![text::DUPLICATES_NOTE.to_string(), labels.join(", ")],
                    )));
                }
                effects
            }
            Err(error) => {
                edit.form.apply_error(&error);
                Effects::default()
            }
        }
    }

    fn on_settings(&mut self, call: ContactsCall, result: Result<Value, ManageError>) -> Effects {
        let Mode::Settings(settings) = &mut self.mode else {
            return Effects::default();
        };
        settings.busy = false;
        match result.and_then(decode::<ContactSettingsView>) {
            Ok(view) => {
                if let Some(field) = settings.form.field_mut("caller_name") {
                    field.value = view.caller_name.value().to_string();
                }
                settings.form.mark_clean();
                settings.stats = Some(view.lookup);
                if call == ContactsCall::SettingsSave {
                    return Effects::notice(Notice::ok(text::SETTINGS_SAVED));
                }
                Effects::default()
            }
            Err(error) => {
                if call == ContactsCall::SettingsSave {
                    settings.form.apply_error(&ManageError {
                        field: Some("caller_name".to_string()),
                        message: error.message,
                    });
                    Effects::default()
                } else {
                    Effects::notice(Notice::error(error.message))
                }
            }
        }
    }

    fn on_import(&mut self, call: ContactsCall, result: Result<Value, ManageError>) -> Effects {
        let Mode::Import(import) = &mut self.mode else {
            return Effects::default();
        };
        import.busy = false;
        match result.and_then(decode::<ImportSummary>) {
            Ok(summary) => {
                // Un'importazione con errori di riga non ha scritto nulla:
                // resta l'anteprima.
                let done = call == ContactsCall::Import && summary.errors.is_empty();
                import.step = Step::Report { summary, done };
                if done {
                    self.load = true;
                    return Effects::notice(Notice::ok(text::IMPORT_DONE));
                }
                Effects::default()
            }
            Err(error) => {
                if let Some(form) = &mut import.form {
                    import.step = Step::Form;
                    form.apply_error(&error);
                }
                Effects::default()
            }
        }
    }

    // --- Tasti --------------------------------------------------------------

    pub fn handle_key(&mut self, key: KeyEvent, ctx: &Ctx) -> Effects {
        let level = level_of(ctx);
        match &self.mode {
            Mode::List => self.list_key(key, level),
            Mode::Search(_) => self.search_key(key),
            Mode::Detail(_) => self.detail_key(key, level),
            Mode::Edit(_) => self.edit_key(key),
            Mode::Import(_) => self.import_key(key, level),
            Mode::Settings(_) => self.settings_key(key, level),
        }
    }

    fn list_key(&mut self, key: KeyEvent, level: AccessLevel) -> Effects {
        let write = level >= AccessLevel::Scrittura;
        let read = level >= AccessLevel::Lettura;
        match key.code {
            KeyCode::Up => self.selected = self.selected.saturating_sub(1),
            KeyCode::Down => {
                if self.selected + 1 < self.rows().len() {
                    self.selected += 1;
                }
            }
            KeyCode::Char(' ') if write => {
                if let Some(id) = self.current().map(|row| row.id.clone()) {
                    match self.marked.iter().position(|marked| *marked == id) {
                        Some(index) => {
                            self.marked.remove(index);
                        }
                        None => self.marked.push(id),
                    }
                }
            }
            KeyCode::Enter if read => {
                if let Some(id) = self.current().map(|row| row.id.clone()) {
                    return Effects::actions(vec![Action::Call {
                        purpose: Purpose::Contacts(ContactsCall::Detail),
                        op: Op::ContactGet { id },
                    }]);
                }
            }
            KeyCode::Char('n') if write => {
                self.mode = Mode::Edit(Box::new(EditBox {
                    id: None,
                    form: edit_form(text::NEW_CONTACT, &ContactForm::default()),
                    busy: false,
                }));
            }
            KeyCode::Char('e') if write => {
                if let Some(id) = self.current().map(|row| row.id.clone()) {
                    return Effects::actions(vec![Action::Call {
                        purpose: Purpose::Contacts(ContactsCall::Edit),
                        op: Op::ContactGet { id },
                    }]);
                }
            }
            KeyCode::Char('d') if write => return self.delete_effects(),
            KeyCode::Char('/') => {
                let form = Form::new(
                    text::SEARCH_LABEL,
                    vec![
                        Field::text("q", text::SEARCH_LABEL)
                            .with_value(self.query.clone())
                            .max_chars(text::MAX_QUERY_CHARS)
                            .hint(text::SEARCH_PLACEHOLDER),
                    ],
                );
                self.mode = Mode::Search(form);
            }
            KeyCode::Esc if !self.query.is_empty() => {
                return Effects::actions(vec![self.request(String::new(), 0)]);
            }
            KeyCode::PageDown => {
                let more = self.page.as_ref().is_some_and(|page| {
                    (page.page + 1).saturating_mul(page.page_size) < page.total
                });
                if more {
                    let (q, page) = (self.query.clone(), self.page_no + 1);
                    self.marked.clear();
                    return Effects::actions(vec![self.request(q, page)]);
                }
            }
            KeyCode::PageUp if self.page_no > 0 => {
                let (q, page) = (self.query.clone(), self.page_no - 1);
                self.marked.clear();
                return Effects::actions(vec![self.request(q, page)]);
            }
            KeyCode::Char('r') => {
                let (q, page) = (self.query.clone(), self.page_no);
                return Effects::actions(vec![self.request(q, page)]);
            }
            KeyCode::Char('i') if read => {
                self.mode = Mode::Import(Box::new(ImportBox {
                    form: write.then(import_form),
                    step: Step::Form,
                    busy: false,
                    exported: None,
                }));
            }
            KeyCode::Char('s') if read => {
                self.mode = Mode::Settings(Box::new(SettingsBox {
                    form: settings_form(CallerNameMode::default()),
                    stats: None,
                    outcome: None,
                    busy: false,
                }));
                return Effects::actions(vec![Action::Call {
                    purpose: Purpose::Contacts(ContactsCall::Settings),
                    op: Op::ContactsSettingsGet,
                }]);
            }
            _ => {}
        }
        Effects::default()
    }

    /// Conferma della cancellazione: i contatti segnati, altrimenti quello
    /// scelto.
    fn delete_effects(&self) -> Effects {
        let confirm = match self.marked.as_slice() {
            [] => {
                let Some(row) = self.current() else {
                    return Effects::default();
                };
                Confirm::new(
                    text::delete_contact_question(&row.label),
                    vec![text::DELETE_DESCRIPTION.to_string()],
                    "cancella",
                    Then::Call {
                        op: Box::new(Op::ContactDelete { id: row.id.clone() }),
                        done: text::CONTACT_DELETED.to_string(),
                    },
                )
            }
            ids => Confirm::new(
                text::delete_selected_question(ids.len()),
                vec![text::DELETE_DESCRIPTION.to_string()],
                "cancella",
                Then::Call {
                    op: Box::new(Op::ContactsDelete { ids: ids.to_vec() }),
                    done: text::deleted_text(ids.len() as u64),
                },
            ),
        };
        Effects::overlay(Overlay::Confirm(confirm))
    }

    fn search_key(&mut self, key: KeyEvent) -> Effects {
        let Mode::Search(form) = &mut self.mode else {
            return Effects::default();
        };
        match form.handle_key(key) {
            FormEvent::None => Effects::default(),
            FormEvent::Cancel => {
                self.mode = Mode::List;
                Effects::default()
            }
            FormEvent::Submit => {
                form.clear_errors();
                let q = form.value("q").trim().to_string();
                Effects::actions(vec![self.request(q, 0)])
            }
        }
    }

    fn detail_key(&mut self, key: KeyEvent, level: AccessLevel) -> Effects {
        let Mode::Detail(detail) = &self.mode else {
            return Effects::default();
        };
        match key.code {
            KeyCode::Esc | KeyCode::Enter => self.mode = Mode::List,
            KeyCode::Char('e') if level >= AccessLevel::Scrittura => {
                self.mode = Mode::Edit(Box::new(EditBox {
                    id: Some(detail.id.clone()),
                    form: edit_form(text::EDIT_CONTACT, &detail.form),
                    busy: false,
                }));
            }
            KeyCode::Char('d') if level >= AccessLevel::Scrittura => {
                return Effects::overlay(Overlay::Confirm(Confirm::new(
                    text::delete_contact_question(&detail.label),
                    vec![text::DELETE_DESCRIPTION.to_string()],
                    "cancella",
                    Then::Call {
                        op: Box::new(Op::ContactDelete {
                            id: detail.id.clone(),
                        }),
                        done: text::CONTACT_DELETED.to_string(),
                    },
                )));
            }
            _ => {}
        }
        Effects::default()
    }

    fn edit_key(&mut self, key: KeyEvent) -> Effects {
        let Mode::Edit(edit) = &mut self.mode else {
            return Effects::default();
        };
        if edit.busy {
            return Effects::default();
        }
        if key.code == KeyCode::Char('n') && key.modifiers.contains(KeyModifiers::CONTROL) {
            add_number_slot(&mut edit.form);
            return Effects::default();
        }
        match edit.form.handle_key(key) {
            FormEvent::None => Effects::default(),
            FormEvent::Cancel => {
                self.mode = Mode::List;
                Effects::default()
            }
            FormEvent::Submit => {
                edit.form.clear_errors();
                let payload = match serde_json::to_string(&contact_form(&edit.form)) {
                    Ok(payload) => payload,
                    Err(_) => {
                        edit.form
                            .apply_error(&ManageError::general(text::INVALID_FORM_PAYLOAD));
                        return Effects::default();
                    }
                };
                edit.busy = true;
                Effects::actions(vec![Action::Call {
                    purpose: Purpose::Contacts(ContactsCall::Save),
                    op: Op::ContactSave {
                        id: edit.id.clone(),
                        payload,
                    },
                }])
            }
        }
    }

    fn import_key(&mut self, key: KeyEvent, level: AccessLevel) -> Effects {
        let Mode::Import(import) = &mut self.mode else {
            return Effects::default();
        };
        if import.busy {
            return Effects::default();
        }
        if key.code == KeyCode::Char('e') && key.modifiers.contains(KeyModifiers::CONTROL) {
            import.busy = true;
            return Effects::actions(vec![Action::Call {
                purpose: Purpose::Contacts(ContactsCall::Export),
                op: Op::ContactsExportPath {
                    q: self.query.clone(),
                },
            }]);
        }
        match &mut import.step {
            Step::Form => {
                let Some(form) = &mut import.form else {
                    if key.code == KeyCode::Esc {
                        self.mode = Mode::List;
                    }
                    return Effects::default();
                };
                match form.handle_key(key) {
                    FormEvent::None => Effects::default(),
                    FormEvent::Cancel => {
                        self.mode = Mode::List;
                        Effects::default()
                    }
                    FormEvent::Submit => {
                        form.clear_errors();
                        if level < AccessLevel::Scrittura {
                            return Effects::default();
                        }
                        if form.value("file").trim().is_empty() {
                            form.apply_error(&ManageError::at("file", text::NO_FILE));
                            return Effects::default();
                        }
                        let op = import_op(form, true);
                        import.busy = true;
                        Effects::actions(vec![Action::Call {
                            purpose: Purpose::Contacts(ContactsCall::Preview),
                            op,
                        }])
                    }
                }
            }
            Step::Report { summary, done } => match key.code {
                KeyCode::Esc => {
                    if *done {
                        self.mode = Mode::List;
                    } else {
                        import.step = Step::Form;
                    }
                    Effects::default()
                }
                KeyCode::Enter if !*done && summary.errors.is_empty() => {
                    let Some(form) = &import.form else {
                        return Effects::default();
                    };
                    let op = import_op(form, false);
                    if import_mode(form) == ImportMode::Sostituisci {
                        return Effects::overlay(Overlay::Confirm(Confirm::new(
                            text::REPLACE_CONFIRM,
                            vec![
                                text::REPLACE_CONFIRM_DESCRIPTION.to_string(),
                                text::replace_removes_text(summary.deleted),
                            ],
                            text::REPLACE_CONFIRM_ACTION,
                            Then::Reply {
                                purpose: Purpose::Contacts(ContactsCall::Import),
                                op: Box::new(op),
                            },
                        )));
                    }
                    import.busy = true;
                    Effects::actions(vec![Action::Call {
                        purpose: Purpose::Contacts(ContactsCall::Import),
                        op,
                    }])
                }
                _ => Effects::default(),
            },
        }
    }

    fn settings_key(&mut self, key: KeyEvent, level: AccessLevel) -> Effects {
        let Mode::Settings(settings) = &mut self.mode else {
            return Effects::default();
        };
        if settings.busy {
            return Effects::default();
        }
        match settings.form.handle_key(key) {
            FormEvent::None => Effects::default(),
            FormEvent::Cancel => {
                self.mode = Mode::List;
                Effects::default()
            }
            FormEvent::Submit => {
                settings.form.clear_errors();
                if settings.form.focused() == Some("number") {
                    let number = settings.form.value("number").trim().to_string();
                    if number.is_empty() {
                        return Effects::default();
                    }
                    settings.busy = true;
                    return Effects::actions(vec![Action::Call {
                        purpose: Purpose::Contacts(ContactsCall::Lookup),
                        op: Op::ContactLookup { number },
                    }]);
                }
                if level < AccessLevel::Scrittura {
                    return Effects::default();
                }
                let Some(caller_name) =
                    CallerNameMode::from_value(settings.form.value("caller_name"))
                else {
                    return Effects::default();
                };
                settings.busy = true;
                Effects::actions(vec![Action::Call {
                    purpose: Purpose::Contacts(ContactsCall::SettingsSave),
                    op: Op::ContactsSettingsSet { caller_name },
                }])
            }
        }
    }

    // --- Tasti mostrati --------------------------------------------------------

    pub fn keys(&self, ctx: &Ctx) -> Vec<KeyHint> {
        let level = level_of(ctx);
        let write = level >= AccessLevel::Scrittura;
        let read = level >= AccessLevel::Lettura;
        match &self.mode {
            Mode::List => {
                let mut keys: Vec<KeyHint> = vec![("↑↓", "scegli")];
                if read {
                    keys.push(("Invio", "dettaglio"));
                }
                if write {
                    keys.extend([
                        ("Spazio", "segna"),
                        ("n", "nuovo"),
                        ("e", "modifica"),
                        ("d", "cancella"),
                    ]);
                }
                keys.extend([("/", "cerca"), ("PgSu PgGiù", "pagina")]);
                if read {
                    keys.extend([("i", "importa/esporta"), ("s", "impostazioni")]);
                }
                keys
            }
            Mode::Search(_) => vec![("Invio", "cerca"), ("Esc", "annulla")],
            Mode::Detail(_) => {
                let mut keys: Vec<KeyHint> = vec![("Esc", "torna")];
                if write {
                    keys.extend([("e", "modifica"), ("d", "cancella")]);
                }
                keys
            }
            Mode::Edit(_) => vec![
                ("Invio", "salva"),
                ("Tab", "campo"),
                (ADD_NUMBER_KEY, "aggiungi numero"),
                ("Esc", "annulla"),
            ],
            Mode::Import(import) => match (&import.step, &import.form) {
                (Step::Form, Some(_)) => vec![
                    ("Invio", "anteprima"),
                    ("Tab", "campo"),
                    (EXPORT_KEY, "esporta"),
                    ("Esc", "indietro"),
                ],
                (Step::Report { summary, done }, _) if !*done && summary.errors.is_empty() => {
                    vec![
                        ("Invio", "importa"),
                        (EXPORT_KEY, "esporta"),
                        ("Esc", "indietro"),
                    ]
                }
                _ => vec![(EXPORT_KEY, "esporta"), ("Esc", "indietro")],
            },
            Mode::Settings(_) => {
                let mut keys: Vec<KeyHint> = vec![("Tab", "campo")];
                if write {
                    keys.push(("Invio", "salva o prova"));
                } else {
                    keys.push(("Invio", "prova"));
                }
                keys.push(("Esc", "indietro"));
                keys
            }
        }
    }

    // --- Disegno -----------------------------------------------------------------

    pub fn render(&self, frame: &mut Frame, area: Rect, ctx: &Ctx) {
        let level = level_of(ctx);
        match &self.mode {
            Mode::List | Mode::Search(_) => self.render_list(frame, area, level),
            Mode::Detail(detail) => render_detail(frame, area, detail),
            Mode::Edit(edit) => render_edit(frame, area, edit),
            Mode::Import(import) => render_import(frame, area, import, ctx),
            Mode::Settings(settings) => render_settings(frame, area, settings),
        }
    }

    fn summary(&self, page: &Page) -> String {
        let mut line = text::total_text(page.total);
        let position = text::page_text(page.page, page.page_size, page.total);
        if !position.is_empty() {
            line.push_str(&format!(" · {position}"));
        }
        if !self.query.is_empty() {
            line.push_str(&format!(" · {}: {}", text::SEARCH_LABEL, self.query));
        }
        if !self.marked.is_empty() {
            line.push_str(&format!(" · {} segnati", self.marked.len()));
        }
        line
    }

    fn render_list(&self, frame: &mut Frame, area: Rect, level: AccessLevel) {
        let stale = self.error.is_some() && self.page.is_some();
        let search_rows = u16::from(matches!(self.mode, Mode::Search(_))) * 3;
        let [top, search, body] = Layout::vertical([
            Constraint::Length(1 + u16::from(stale)),
            Constraint::Length(search_rows),
            Constraint::Fill(1),
        ])
        .areas(area);
        let width = usize::from(area.width);
        let mut head: Vec<Line> = Vec::new();
        if let Some(page) = &self.page {
            head.push(Line::styled(
                clip(&self.summary(page), width),
                muted_style(),
            ));
        } else if self.error.is_none() {
            head.push(Line::styled(text::READING, muted_style()));
        }
        if let Some(error) = &self.error {
            let line = if stale {
                format!("Elenco non aggiornato: {error}")
            } else {
                error.clone()
            };
            head.push(Line::styled(clip(&line, width), error_style()));
        }
        frame.render_widget(Paragraph::new(head), top);
        if let Mode::Search(form) = &self.mode {
            form.render(frame, search);
        }
        let Some(page) = &self.page else {
            return;
        };
        if page.rows.is_empty() {
            let message = if self.query.is_empty() {
                text::NO_CONTACTS
            } else {
                text::NO_RESULTS
            };
            frame.render_widget(wrapped(Line::styled(message, muted_style())), body);
            return;
        }
        let write = level >= AccessLevel::Scrittura;
        let [header_area, list_area] =
            Layout::vertical([Constraint::Length(1), Constraint::Fill(1)]).areas(body);
        let cols = Columns::for_width(width, write);
        let bold = Style::new().add_modifier(Modifier::BOLD);
        frame.render_widget(
            Paragraph::new(Line::styled(
                cols.line(
                    "",
                    [
                        text::COLUMN_NAME,
                        text::COLUMN_COMPANY,
                        text::COLUMN_NUMBERS,
                    ],
                ),
                bold,
            )),
            header_area,
        );
        let selected = self.selected.min(page.rows.len() - 1);
        let lines: Vec<Line> = page
            .rows
            .iter()
            .enumerate()
            .map(|(index, row)| {
                let is_selected = index == selected;
                let marker = if is_selected { "› " } else { "  " };
                let mark = if !write {
                    ""
                } else if self.marked.contains(&row.id) {
                    "[x] "
                } else {
                    "[ ] "
                };
                let numbers: Vec<&str> = row.numbers.iter().map(|n| n.number.as_str()).collect();
                let style = if is_selected {
                    bold.add_modifier(Modifier::REVERSED)
                } else {
                    Style::new()
                };
                Line::styled(
                    cols.line(
                        &format!("{marker}{mark}"),
                        [
                            row.label.as_str(),
                            row.company.as_str(),
                            &numbers.join(", "),
                        ],
                    ),
                    style,
                )
            })
            .collect();
        let height = usize::from(list_area.height);
        let offset = (selected + 1).saturating_sub(height);
        let offset = u16::try_from(offset).unwrap_or(u16::MAX);
        frame.render_widget(Paragraph::new(lines).scroll((offset, 0)), list_area);
    }
}

/// Aggiunge una riga di numero al modulo (fino a [`MAX_NUMBERS`]) e vi porta
/// il fuoco.
fn add_number_slot(form: &mut Form) {
    let used = NUMBER_FIELDS
        .iter()
        .filter(|(_, number)| form.field(number).is_some())
        .count();
    if used >= MAX_NUMBERS {
        return;
    }
    let [kind, number] = number_fields(used, NumberType::Ufficio.value(), "");
    let anchor = form.fields().last().map_or("notes", |field| field.name);
    let (kind_name, number_name) = (kind.name, number.name);
    form.set_after(anchor, kind_name, Some(kind));
    form.set_after(kind_name, number_name, Some(number));
    form.focus(kind_name);
}

/// Larghezze delle colonne dell'elenco: nome, azienda, numeri.
struct Columns([usize; 3]);

impl Columns {
    fn for_width(width: usize, write: bool) -> Self {
        // Segno di scelta (2) e, con `Scrittura`, la casella (4).
        let fixed = 2 + if write { 4 } else { 0 } + 2;
        let rest = width.saturating_sub(fixed);
        let name = (rest * 3 / 10).max(10).min(rest);
        let company = (rest * 25 / 100).max(8).min(rest - name);
        Self([name, company, rest - name - company])
    }

    fn line<S: AsRef<str>>(&self, prefix: &str, cells: [S; 3]) -> String {
        let pad = if prefix.is_empty() { "      " } else { "" };
        let cells: Vec<String> = cells
            .iter()
            .zip(self.0)
            .map(|(cell, width)| fit(cell.as_ref(), width))
            .collect();
        format!("{prefix}{pad}{}", cells.join(" "))
            .trim_end()
            .to_string()
    }
}

fn render_detail(frame: &mut Frame, area: Rect, detail: &ContactDetail) {
    let form = &detail.form;
    let mut lines = vec![
        heading(text::DETAILS_CARD),
        item(text::FIRST_NAME, form.first_name.clone()),
        item(text::LAST_NAME, form.last_name.clone()),
        item(text::COMPANY, form.company.clone()),
        item(text::EMAIL, form.email.clone()),
        item(text::NOTES, form.notes.clone()),
        Line::raw(""),
        heading(text::NUMBERS_CARD),
    ];
    for number in &form.numbers {
        lines.push(item(
            number_type_label(number.r#type),
            number.number.clone(),
        ));
    }
    frame.render_widget(wrapped(lines), area);
}

fn render_edit(frame: &mut Frame, area: Rect, edit: &EditBox) {
    let [title, fields, hint] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Fill(1),
        Constraint::Length(3),
    ])
    .areas(area);
    let name = if edit.id.is_some() {
        text::EDIT_CONTACT
    } else {
        text::NEW_CONTACT
    };
    frame.render_widget(
        Paragraph::new(Line::styled(
            name,
            Style::new().add_modifier(Modifier::BOLD),
        )),
        title,
    );
    edit.form.render(frame, fields);
    let hint_text = edit.form.focused_hint().unwrap_or(text::NUMBERS_HINT);
    frame.render_widget(
        wrapped(Line::styled(hint_text.to_string(), muted_style())),
        hint,
    );
}

fn render_import(frame: &mut Frame, area: Rect, import: &ImportBox, ctx: &Ctx) {
    let [upper, lower] = Layout::vertical([Constraint::Fill(1), Constraint::Length(6)]).areas(area);
    match (&import.step, &import.form) {
        (Step::Report { summary, done }, form) => {
            let mode = form.as_ref().map(import_mode);
            render_report(frame, upper, summary, *done, mode);
        }
        (Step::Form, Some(form)) => {
            let hint = form.focused_hint();
            let [title, fields, hint_area] = Layout::vertical([
                Constraint::Length(1),
                Constraint::Length(4),
                Constraint::Fill(1),
            ])
            .areas(upper);
            frame.render_widget(Paragraph::new(heading(text::IMPORT_CARD)), title);
            form.render(frame, fields);
            if let Some(hint) = hint {
                frame.render_widget(
                    wrapped(Line::styled(hint.to_string(), muted_style())),
                    hint_area,
                );
            }
        }
        (Step::Form, None) => {}
    }
    let mut lines = vec![
        heading(text::EXPORT_CARD),
        Line::styled(
            format!(
                "{}  [{EXPORT_KEY}]  {CONTACTS_EXPORT_DIR}/{}/",
                text::EXPORT_HINT,
                tenant_of(ctx)
            ),
            muted_style(),
        ),
        Line::styled(text::EXPORT_RETENTION_HINT, muted_style()),
    ];
    if let Some(file) = &import.exported {
        lines.push(item(LAST_FILE, file.clone()));
    }
    frame.render_widget(wrapped(lines), lower);
}

fn render_report(
    frame: &mut Frame,
    area: Rect,
    summary: &ImportSummary,
    done: bool,
    mode: Option<ImportMode>,
) {
    let bold = Style::new().add_modifier(Modifier::BOLD);
    let width = usize::from(area.width);
    let mut lines: Vec<Line> = Vec::new();
    if !summary.errors.is_empty() {
        lines.push(Line::styled(text::PREVIEW_ERRORS, error_style()));
    } else if done {
        lines.push(Line::styled(text::IMPORT_DONE, bold));
    } else {
        lines.push(Line::styled(text::PREVIEW_DONE, bold));
    }
    lines.push(Line::raw(text::report_text(
        summary.created,
        summary.updated,
        summary.deleted,
    )));
    if !done && summary.errors.is_empty() && mode == Some(ImportMode::Sostituisci) {
        lines.push(Line::styled(
            text::replace_removes_text(summary.deleted),
            muted_style(),
        ));
    }
    if !summary.warnings.is_empty() {
        lines.push(heading(text::WARNINGS_TITLE));
        lines.extend(summary.warnings.iter().map(|w| Line::raw(clip(w, width))));
    }
    if !summary.errors.is_empty() {
        lines.push(heading(text::ERRORS_TITLE));
        let columns = ErrorColumns::for_width(width);
        lines.push(Line::styled(
            columns.line([text::COLUMN_ROW, text::COLUMN_FIELD, text::COLUMN_PROBLEM]),
            muted_style(),
        ));
        // Le righe che entrano; il resto si dice con «… e altri N errori».
        let room = usize::from(area.height).saturating_sub(lines.len() + 1);
        let shown = summary.errors.len().min(room);
        for error in &summary.errors[..shown] {
            lines.push(Line::raw(columns.line([
                error.row.to_string().as_str(),
                error.column.as_str(),
                error.message.as_str(),
            ])));
        }
        let hidden = (summary.errors.len() - shown) as u64 + summary.more;
        if hidden > 0 {
            lines.push(Line::styled(text::more_errors_text(hidden), muted_style()));
        }
    }
    frame.render_widget(Paragraph::new(lines), area);
}

/// Colonne della tabella degli errori: riga, colonna, problema.
struct ErrorColumns([usize; 3]);

impl ErrorColumns {
    fn for_width(width: usize) -> Self {
        let rest = width.saturating_sub(2);
        let column = 12.min(rest / 4);
        Self([6, column, rest.saturating_sub(6 + column + 2)])
    }

    fn line<S: AsRef<str>>(&self, cells: [S; 3]) -> String {
        let cells: Vec<String> = cells
            .iter()
            .zip(self.0)
            .map(|(cell, width)| fit(cell.as_ref(), width))
            .collect();
        cells.join(" ").trim_end().to_string()
    }
}

fn render_settings(frame: &mut Frame, area: Rect, settings: &SettingsBox) {
    let [fields, rest] = Layout::vertical([Constraint::Length(4), Constraint::Fill(1)]).areas(area);
    settings.form.render(frame, fields);
    let mut lines: Vec<Line> = Vec::new();
    if let Some(hint) = settings.form.focused_hint() {
        lines.push(Line::styled(hint.to_string(), muted_style()));
        lines.push(Line::raw(""));
    }
    lines.push(heading(text::LOOKUP_CARD));
    match &settings.stats {
        None => lines.push(Line::styled(text::READING, muted_style())),
        Some(stats) => {
            if stats.active {
                lines.push(Line::raw(text::LOOKUP_ACTIVE));
            } else {
                lines.push(Line::styled(text::LOOKUP_INACTIVE, error_style()));
                lines.push(Line::styled(text::LOOKUP_INACTIVE_HINT, error_style()));
            }
            lines.push(Line::raw(format!(
                "{} {} · {} {} · {} {} · {} {}",
                text::LOOKUP_HITS,
                stats.hits,
                text::LOOKUP_MISSES,
                stats.misses,
                text::LOOKUP_REFUSED,
                stats.refused,
                text::LOOKUP_ERRORS,
                stats.errors
            )));
            lines.push(item(
                text::LOOKUP_LAST,
                stats
                    .last_hit
                    .clone()
                    .unwrap_or_else(|| text::LOOKUP_NEVER.to_string()),
            ));
            lines.push(Line::styled(text::LOOKUP_STATS_HINT, muted_style()));
        }
    }
    lines.push(Line::raw(""));
    lines.push(heading(text::LOOKUP_TEST_CARD));
    if let Some(outcome) = &settings.outcome {
        match (&outcome.matched, &outcome.name) {
            (Some(found), name) => {
                lines.push(item(text::LOOKUP_TEST_MATCH, found.label.clone()));
                match name {
                    Some(name) => lines.push(item(text::LOOKUP_TEST_NAME, name.clone())),
                    None => lines.push(Line::styled(text::LOOKUP_TEST_NO_NAME, muted_style())),
                }
            }
            (None, _) => lines.push(Line::styled(text::LOOKUP_TEST_NONE, muted_style())),
        }
        lines.push(item(text::LOOKUP_TEST_KEYS, outcome.keys.join(", ")));
    }
    frame.render_widget(wrapped(lines), rest);
}
