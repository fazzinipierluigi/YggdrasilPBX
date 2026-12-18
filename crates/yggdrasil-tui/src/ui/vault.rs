//! Portafoglio credenziali nella TUI (Fase 5, pezzo 1, spec §15): la
//! schermata «Credenziali», come la pagina `/{t}/admin/vault` del pannello.
//! Elenco, scheda (con `decryptable` e `used_by`), credenziale nuova,
//! modifica di nome, descrizione e utente, sostituzione del valore e
//! cancellazione con conferma.
//!
//! Le regole (§7-§9) le applica il servizio. Il valore si scrive solo nei
//! campi mascherati del modulo «Nuova credenziale» e «Sostituisci valore»
//! e non torna mai: nessuna risposta lo porta, la scheda mostra solo
//! «impostato» e l'indizio, e l'operazione che lo trasporta lo oscura nel
//! `Debug`. Un token su più righe (una chiave PEM) non si scrive dal
//! terminale: va dal pannello.

use crossterm::event::KeyCode;
use ratatui::text::Line;
use serde_json::Value;

use yggdrasil_ui::pages::dashboard::format_restart;
use yggdrasil_ui::pages::manage::matches_search;
use yggdrasil_ui::server::{
    AccessLevel, ManageError, NewSecretInput, Permissions, SecretDetailView, SecretRow,
    SecretUpdateInput, VaultPage,
};
use yggdrasil_ui::vault as texts;

use crate::protocol::{Op, Secret};
use crate::ui::app::{Ctx, Effects, FormOverlay, Overlay, Submit};
use crate::ui::confirm::{Confirm, Then};
use crate::ui::form::{Field, Form};
use crate::ui::layout::{KeyHint, error_style, muted_style};
use crate::ui::manage::{Kind, fit, form_overlay, heading, item};
use crate::ui::shell::Section;

/// Credenziali del tenant.
#[derive(Debug, Clone)]
pub struct Vault;

const MAX_NAME_CHARS: usize = 64;
const MAX_DESCRIPTION_CHARS: usize = 500;
const MAX_USERNAME_CHARS: usize = 256;
const MAX_VALUE_CHARS: usize = 8192;

const COL_UPDATED: &str = texts::COL_VALUE_UPDATED;
const VALUE_SET: &str = "impostato";
const VALUE_NOT_SET: &str = "non impostato";
const FIELD_NEW_VALUE: &str = "Nuovo valore";
const USED_BY_TITLE: &str = "Usata da";
const USED_BY_NONE: &str = "Nessuno la usa.";
const DESCRIPTION_LABEL: &str = "Descrizione";

/// Che cosa invia il modulo.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VaultSave {
    Create,
    /// Modifica della credenziale (l'id).
    Update(String),
    /// Sostituzione del valore della credenziale (l'id).
    SetValue(String),
}

// ------------------------------------------------------------- moduli ----

/// Avvertenza del campo del valore alla creazione, valida per ogni tipo.
const VALUE_ONCE_HINT: &str = "Il valore non si potrà più rileggere.";

fn kind_options() -> Vec<(String, String)> {
    texts::KINDS
        .iter()
        .map(|(code, label)| ((*code).to_string(), (*label).to_string()))
        .collect()
}

fn value_field(name: &'static str, label: &str, kind: &str) -> Field {
    Field::password(name, label)
        .max_chars(MAX_VALUE_CHARS)
        .hint(texts::value_hint_text(kind))
}

fn new_form() -> Form {
    Form::new(
        texts::NEW_SECRET,
        vec![
            Field::text("name", texts::FIELD_NAME)
                .max_chars(MAX_NAME_CHARS)
                .hint(texts::FIELD_NAME_HINT),
            Field::text("description", texts::FIELD_DESCRIPTION).max_chars(MAX_DESCRIPTION_CHARS),
            // Il suggerimento per il valore segue il tipo scelto: sta sul
            // campo del tipo, che cambia con la scelta; il campo del valore
            // ha solo l'avvertenza valida per tutti.
            Field::select("kind", texts::FIELD_KIND, kind_options())
                .with_value(texts::DEFAULT_KIND)
                .option_hints(
                    texts::KINDS
                        .iter()
                        .map(|(code, _)| {
                            (
                                (*code).to_string(),
                                texts::value_hint_text(code).to_string(),
                            )
                        })
                        .collect(),
                ),
            Field::text("username", texts::FIELD_USERNAME)
                .max_chars(MAX_USERNAME_CHARS)
                .hint(format!(
                    "{} Solo per il tipo «{}».",
                    texts::FIELD_USERNAME_HINT,
                    texts::kind_label(texts::KIND_BASIC)
                )),
            Field::password("value", texts::FIELD_VALUE)
                .max_chars(MAX_VALUE_CHARS)
                .hint(VALUE_ONCE_HINT),
        ],
    )
}

fn edit_form(row: &SecretRow) -> Form {
    let mut fields = vec![
        Field::text("name", texts::FIELD_NAME)
            .with_value(row.name.clone())
            .max_chars(MAX_NAME_CHARS)
            .hint(texts::FIELD_NAME_HINT),
        Field::text("description", texts::FIELD_DESCRIPTION)
            .with_value(row.description.clone())
            .max_chars(MAX_DESCRIPTION_CHARS),
    ];
    if texts::has_username(&row.kind) {
        fields.push(
            Field::text("username", texts::FIELD_USERNAME)
                .with_value(row.username.clone().unwrap_or_default())
                .max_chars(MAX_USERNAME_CHARS)
                .hint(texts::FIELD_USERNAME_HINT),
        );
    }
    Form::new(texts::EDIT, fields)
}

fn set_value_form(row: &SecretRow) -> FormOverlay {
    form_overlay(
        vec![
            format!("{}: {}", texts::COL_NAME, row.name),
            texts::SET_VALUE_DESCRIPTION.to_string(),
        ],
        Form::new(
            texts::SET_VALUE,
            vec![value_field("value", FIELD_NEW_VALUE, &row.kind)],
        ),
        Submit::Vault(VaultSave::SetValue(row.id.clone())),
    )
}

/// Operazione dai valori del modulo; i controlli sono del servizio, che
/// risponde con i testi del pannello.
pub fn op(save: &VaultSave, form: &Form) -> Result<Op, ManageError> {
    let name = form.value("name").trim().to_string();
    let description = form.value("description").trim().to_string();
    Ok(match save {
        VaultSave::Create => {
            let kind = form.value("kind").to_string();
            // L'utente vale solo per «Utente e password».
            let username = if texts::has_username(&kind) {
                form.value("username").trim().to_string()
            } else {
                String::new()
            };
            Op::VaultSecretCreate {
                input: NewSecretInput {
                    name,
                    description,
                    kind,
                    username,
                    value: form.value("value").to_string(),
                },
            }
        }
        VaultSave::Update(id) => Op::VaultSecretUpdate {
            id: id.clone(),
            input: SecretUpdateInput {
                name,
                description,
                username: form
                    .field("username")
                    .map(|field| field.value.trim().to_string())
                    .unwrap_or_default(),
            },
        },
        VaultSave::SetValue(id) => Op::VaultSecretSetValue {
            id: id.clone(),
            value: Secret(form.value("value").to_string()),
        },
    })
}

/// Avviso dopo l'invio riuscito.
pub fn done(save: &VaultSave) -> String {
    match save {
        VaultSave::Create => texts::CREATED_DONE,
        VaultSave::Update(_) => texts::SAVED_DONE,
        VaultSave::SetValue(_) => texts::VALUE_REPLACED_DONE,
    }
    .to_string()
}

// ------------------------------------------------------------- righe ----

fn username_of(row: &SecretRow) -> String {
    row.username
        .as_deref()
        .filter(|name| !name.is_empty())
        .unwrap_or(texts::NONE)
        .to_string()
}

fn row_line(row: &SecretRow) -> Line<'static> {
    let text = format!(
        "{} {} {} {}",
        fit(&row.name, 14),
        fit(&texts::kind_label(&row.kind), 17),
        fit(&username_of(row), 8),
        if row.decryptable {
            texts::hint_display(&row.value_hint)
        } else {
            texts::NOT_DECRYPTABLE.to_string()
        }
    );
    let line = Line::raw(text);
    if row.decryptable {
        line
    } else {
        line.style(error_style())
    }
}

fn detail_lines(detail: &SecretDetailView) -> Vec<Line<'static>> {
    let row = &detail.row;
    let mut lines = vec![
        item(texts::COL_NAME, row.name.clone()),
        item(DESCRIPTION_LABEL, {
            if row.description.is_empty() {
                texts::NONE.to_string()
            } else {
                row.description.clone()
            }
        }),
        item(texts::COL_KIND, texts::kind_label(&row.kind)),
    ];
    if texts::has_username(&row.kind) {
        lines.push(item(texts::COL_USERNAME, username_of(row)));
    }
    lines.push(item(
        texts::FIELD_VALUE,
        if row.value_set {
            VALUE_SET
        } else {
            VALUE_NOT_SET
        },
    ));
    lines.push(item(texts::COL_HINT, texts::hint_display(&row.value_hint)));
    lines.push(item(COL_UPDATED, format_restart(row.value_updated_at)));
    if !row.decryptable {
        lines.push(Line::raw(""));
        lines.push(Line::styled(texts::NOT_DECRYPTABLE, error_style()));
        lines.push(Line::styled(texts::UNDECRYPTABLE_ALERT, error_style()));
    }
    lines.push(Line::raw(""));
    lines.push(heading(USED_BY_TITLE));
    if detail.used_by.is_empty() {
        lines.push(Line::styled(format!("  {USED_BY_NONE}"), muted_style()));
    }
    // «Attuatore 600 Cancello», «Instradamento dinamico moroso», «Script
    // crm_moroso»: le etichette del pannello.
    for usage in &detail.used_by {
        lines.push(Line::raw(format!(
            "  {}",
            texts::usage_label(&usage.kind, &usage.name)
        )));
    }
    lines
}

fn delete_confirm(key: &str) -> Confirm {
    Confirm::new(
        format!("{}?", texts::DELETE),
        vec![texts::DELETE_DESCRIPTION.to_string()],
        "elimina",
        Then::Call {
            op: Box::new(Op::VaultSecretDelete {
                id: key.to_string(),
            }),
            done: texts::DELETED_DONE.to_string(),
        },
    )
}

// -------------------------------------------------------------- sezione ----

impl Kind for Vault {
    type List = VaultPage;
    type Row = SecretRow;
    type Detail = SecretDetailView;
    type Extra = ();

    const SECTION: Section = Section::Vault;
    const NOUN: (&'static str, &'static str) = ("credenziale", "credenziali");
    const EMPTY_TITLE: &'static str = texts::EMPTY_TITLE;
    const EMPTY_WRITE: &'static str = texts::EMPTY_DESCRIPTION;
    const EMPTY_READ: &'static str = texts::EMPTY_DESCRIPTION;

    fn level(permissions: &Permissions) -> AccessLevel {
        permissions.vault
    }

    fn list_op() -> Op {
        Op::VaultSecretsList {
            after: String::new(),
        }
    }

    fn list_op_for(after: &str, _filters: &[String]) -> Op {
        Op::VaultSecretsList {
            after: after.to_string(),
        }
    }

    fn next_after(list: &VaultPage) -> Option<String> {
        list.next_after.clone()
    }

    fn can_create(list: &VaultPage) -> bool {
        list.can_write
    }

    fn detail_op(key: &str) -> Op {
        Op::VaultSecretGet {
            id: key.to_string(),
        }
    }

    fn rows(list: &VaultPage) -> &[SecretRow] {
        &list.items
    }

    fn visible(list: &VaultPage, query: &str) -> Vec<SecretRow> {
        list.items
            .iter()
            .filter(|row| {
                matches_search(
                    query,
                    &[
                        &row.name,
                        &row.description,
                        &texts::kind_label(&row.kind),
                        row.username.as_deref().unwrap_or_default(),
                    ],
                )
            })
            .cloned()
            .collect()
    }

    fn key(row: &SecretRow) -> &str {
        &row.id
    }

    fn summary(list: &VaultPage) -> Vec<Line<'static>> {
        let mut lines = Vec::new();
        if list.undecryptable {
            lines.push(Line::styled(
                texts::UNDECRYPTABLE_ALERT_TITLE,
                error_style(),
            ));
        }
        if list.next_after.is_some() {
            lines.push(Line::styled(
                "Elenco parziale: m apre le altre credenziali.",
                muted_style(),
            ));
        }
        lines
    }

    fn header(_list: &VaultPage) -> String {
        format!(
            "{} {} {} {}",
            fit(texts::COL_NAME, 14),
            fit(texts::COL_KIND, 17),
            fit(texts::COL_USERNAME, 8),
            texts::COL_HINT
        )
    }

    fn row_line(row: &SecretRow, _list: &VaultPage) -> Line<'static> {
        row_line(row)
    }

    fn detail_title(_key: &str) -> String {
        texts::TITLE.to_string()
    }

    fn detail_lines(detail: &SecretDetailView, _ctx: &Ctx) -> Vec<Line<'static>> {
        detail_lines(detail)
    }

    /// L'eliminazione di una credenziale usata la rifiuta il server, con
    /// l'elenco di chi la usa.
    fn delete_confirm(key: &str, _blockers: Option<Value>) -> Confirm {
        delete_confirm(key)
    }

    fn new_form(_fetched: Option<Value>) -> Result<FormOverlay, ManageError> {
        Ok(form_overlay(
            vec![texts::NEW_DESCRIPTION.to_string()],
            new_form(),
            Submit::Vault(VaultSave::Create),
        ))
    }

    fn edit_form(row: &SecretRow, _fetched: Vec<Value>) -> Result<FormOverlay, ManageError> {
        Ok(form_overlay(
            vec![texts::EDIT_DESCRIPTION.to_string()],
            edit_form(row),
            Submit::Vault(VaultSave::Update(row.id.clone())),
        ))
    }

    /// `v` sostituisce il valore.
    fn extra_key(
        code: KeyCode,
        row: &SecretRow,
        _list: &VaultPage,
        _filtered: bool,
    ) -> Option<Effects> {
        match code {
            KeyCode::Char('v') => Some(Effects::overlay(Overlay::Form(set_value_form(row)))),
            _ => None,
        }
    }

    fn extra_hints(_row: &SecretRow, _list: &VaultPage, _filtered: bool) -> Vec<KeyHint> {
        vec![("v", "sostituisci valore")]
    }
}
