//! Sezione Interni del tenant: elenco con stato di registrazione e
//! chiamate in corso, dettaglio, creazione e modifica, rigenerazione della
//! password SIP ed eliminazione, come le pagine `/{t}/admin/extensions`.
//! Le credenziali SIP si vedono una sola volta, in una finestra che le
//! dimentica alla chiusura.

use crossterm::event::KeyCode;
use ratatui::Frame;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use serde_json::Value;

use yggdrasil_ui::pages::extensions::{
    CALLER_ID_HINT, DELETE_DESCRIPTION, NAME_HINT, NUMBER_HINT, REGENERATE_DESCRIPTION,
    delete_warning, registered_label, visible_extensions,
};
use yggdrasil_ui::pages::manage::Sort;
use yggdrasil_ui::server::{
    AccessLevel, CallsAvailability, ExtensionDetail, ExtensionInput, ExtensionList, ExtensionRow,
    ExtensionUsage, ManageError, Permissions, SipCredentials,
};

use crate::protocol::Op;
use crate::ui::app::{Ctx, Effects, FormOverlay, Overlay, Submit, decode};
use crate::ui::confirm::{Confirm, Then};
use crate::ui::form::{Field, Form};
use crate::ui::layout::{KeyHint, centered, error_style, hint_spans, muted_style, popup, wrapped};
use crate::ui::manage::{
    DeleteInfo, Kind, PERIOD, Save, delete_confirm, fit, form_overlay, heading, item,
    registration_spans,
};
use crate::ui::shell::Section;

#[derive(Debug, Clone)]
pub struct Extensions;

/// Chiamate in corso nell'elenco, come la colonna della web.
fn calls_cell(calls: CallsAvailability, count: Option<u32>) -> String {
    match (calls, count) {
        (CallsAvailability::Known, Some(count)) if count > 0 => count.to_string(),
        (CallsAvailability::Known, _) => "—".to_string(),
        _ => "n/d".to_string(),
    }
}

impl Kind for Extensions {
    type List = ExtensionList;
    type Row = ExtensionRow;
    type Detail = ExtensionDetail;

    const SECTION: Section = Section::Extensions;
    const LIST_PERIOD: Option<std::time::Duration> = Some(PERIOD);
    const DETAIL_PERIOD: Option<std::time::Duration> = Some(PERIOD);
    const NOUN: (&'static str, &'static str) = ("interno", "interni");
    const EMPTY_TITLE: &'static str = "Nessun interno";
    const EMPTY_WRITE: &'static str =
        "Crea il primo interno (tasto n): riceverai le credenziali SIP da inserire nel telefono.";
    const EMPTY_READ: &'static str =
        "Non ci sono ancora interni. Chiedi a un amministratore di crearli.";

    fn level(permissions: &Permissions) -> AccessLevel {
        permissions.extensions
    }

    fn list_op() -> Op {
        Op::ExtensionsList
    }

    fn detail_op(key: &str) -> Op {
        Op::ExtensionGet {
            number: key.to_string(),
        }
    }

    fn rows(list: &ExtensionList) -> &[ExtensionRow] {
        &list.rows
    }

    fn visible(list: &ExtensionList, query: &str) -> Vec<ExtensionRow> {
        visible_extensions(&list.rows, query, Sort::from_query(None))
    }

    fn key(row: &ExtensionRow) -> &str {
        &row.number
    }

    fn summary(list: &ExtensionList) -> Vec<Line<'static>> {
        let mut lines = Vec::new();
        if list.registration_available {
            let registered = list
                .rows
                .iter()
                .filter(|row| {
                    row.registration == yggdrasil_ui::server::RegistrationState::Registered
                })
                .count();
            lines.push(Line::styled(
                registered_label(registered, list.rows.len()),
                muted_style(),
            ));
        } else {
            lines.push(Line::styled(
                "Stato di registrazione non disponibile: Asterisk non risponde. Riprova tra poco.",
                muted_style(),
            ));
        }
        if list.calls == CallsAvailability::Unavailable {
            lines.push(Line::styled(
                "Chiamate in corso non disponibili: Asterisk non risponde.",
                muted_style(),
            ));
        }
        lines
    }

    fn header(list: &ExtensionList) -> String {
        let mut header = format!(
            "{} {} {} {}",
            fit("Numero", 8),
            fit("Nome", 14),
            fit("CallerID", 13),
            fit("Registrazione", 16)
        );
        if list.calls != CallsAvailability::Hidden {
            header.push_str(" Chiam.");
        }
        header
    }

    fn row_line(row: &ExtensionRow, list: &ExtensionList) -> Line<'static> {
        let mut spans = vec![Span::raw(format!(
            "{} {} {} ",
            fit(&row.number, 8),
            fit(&row.display_name, 14),
            fit(row.outbound_caller_id.as_deref().unwrap_or("—"), 13),
        ))];
        spans.extend(registration_spans(row.registration, 16));
        if list.calls != CallsAvailability::Hidden {
            spans.push(Span::raw(format!(
                " {}",
                calls_cell(list.calls, row.active_calls)
            )));
        }
        Line::from(spans)
    }

    fn detail_title(key: &str) -> String {
        format!("Interno {key}")
    }

    fn detail_lines(detail: &ExtensionDetail, _ctx: &Ctx) -> Vec<Line<'static>> {
        let mut lines = vec![heading("Stato")];
        let mut registration = vec![Span::styled("Registrazione del telefono: ", muted_style())];
        registration.extend(registration_spans(detail.registration, 0));
        lines.push(Line::from(registration));
        match (detail.calls, detail.active_calls) {
            (CallsAvailability::Known, Some(count)) => {
                lines.push(item("Chiamate in corso", count.to_string()));
            }
            (CallsAvailability::Unavailable, _) => lines.push(item(
                "Chiamate in corso",
                "non disponibili (Asterisk non risponde)",
            )),
            _ => {}
        }
        lines.push(Line::raw(""));
        lines.push(heading("Dati dell'interno"));
        lines.push(item("Numero", detail.number.clone()));
        lines.push(item("Nome", detail.display_name.clone()));
        lines.push(item(
            "CallerID in uscita",
            detail
                .outbound_caller_id
                .clone()
                .unwrap_or_else(|| "—".to_string()),
        ));
        lines.push(Line::raw(""));
        lines.push(heading("Credenziali SIP"));
        lines.push(item("Nome utente", detail.sip_username.clone()));
        lines.push(item(
            "Server (dominio SIP)",
            server_label(&detail.sip_server),
        ));
        lines.push(item("Porta", format!("{} (UDP o TCP)", detail.sip_port)));
        lines.push(item("Password", "Non visualizzabile"));
        lines.push(Line::styled(
            "La password non viene mai mostrata dopo la creazione. Se l'hai persa o vuoi cambiarla, rigenerala.",
            muted_style(),
        ));
        lines
    }

    fn blockers_op(key: &str) -> Option<Op> {
        Some(Op::ExtensionBlockers {
            number: key.to_string(),
        })
    }

    fn delete_confirm(key: &str, blockers: Option<Value>) -> Confirm {
        let usage: ExtensionUsage = blockers
            .and_then(|value| decode(value).ok())
            .unwrap_or_default();
        delete_confirm(DeleteInfo {
            question: format!("Eliminare l'interno {key}?"),
            description: DELETE_DESCRIPTION,
            subject: "l'interno",
            warning: delete_warning(&usage),
            inbound: usage.routes,
            outbound: Vec::new(),
            hidden: usage.hidden_routes,
            blocked_description: None,
            op: Op::ExtensionDelete {
                number: key.to_string(),
            },
            done: format!("Interno {key} eliminato"),
        })
    }

    fn new_form(_fetched: Option<Value>) -> Result<FormOverlay, ManageError> {
        Ok(form_overlay(
            vec![
                "Dopo la creazione vedrai le credenziali SIP per configurare il telefono: la password verrà mostrata una sola volta.".to_string(),
            ],
            Form::new(
                "Nuovo interno",
                vec![
                    Field::text("number", "Numero").max_chars(64).hint(NUMBER_HINT),
                    Field::text("display_name", "Nome").hint(NAME_HINT),
                    Field::text("outbound_caller_id", "CallerID in uscita")
                        .max_chars(20)
                        .hint(CALLER_ID_HINT),
                ],
            ),
            Submit::Extension(Save::Create),
        ))
    }

    fn edit_form(row: &ExtensionRow, _fetched: Option<Value>) -> Result<FormOverlay, ManageError> {
        Ok(form_overlay(
            vec![
                "Il numero non si può cambiare: per un numero diverso crea un nuovo interno."
                    .to_string(),
            ],
            Form::new(
                &format!("Modifica interno {}", row.number),
                vec![
                    Field::text("display_name", "Nome")
                        .with_value(row.display_name.clone())
                        .hint(NAME_HINT),
                    Field::text("outbound_caller_id", "CallerID in uscita")
                        .with_value(row.outbound_caller_id.clone().unwrap_or_default())
                        .max_chars(20)
                        .hint(CALLER_ID_HINT),
                ],
            ),
            Submit::Extension(Save::Update(row.number.clone())),
        ))
    }

    fn extra_key(code: KeyCode, row: &ExtensionRow, _list: &ExtensionList) -> Option<Effects> {
        (code == KeyCode::Char('r')).then(|| {
            Effects::overlay(Overlay::Confirm(Confirm::new(
                format!("Rigenerare la password SIP dell'interno {}?", row.number),
                vec![REGENERATE_DESCRIPTION.to_string()],
                "rigenera",
                Then::Credentials(Box::new(Op::ExtensionRegeneratePassword {
                    number: row.number.clone(),
                })),
            )))
        })
    }

    fn extra_hints(_row: &ExtensionRow, _list: &ExtensionList) -> Vec<KeyHint> {
        vec![("r", "nuova password SIP")]
    }
}

fn server_label(server: &Option<String>) -> String {
    server
        .clone()
        .unwrap_or_else(|| "l'indirizzo di questo server".to_string())
}

/// Operazione del modulo di un interno.
pub fn op(save: &Save, form: &Form) -> Result<Op, ManageError> {
    let input = |number: String| ExtensionInput {
        number,
        display_name: form.value("display_name").trim().to_string(),
        outbound_caller_id: form.value("outbound_caller_id").trim().to_string(),
    };
    Ok(match save {
        Save::Create => Op::ExtensionCreate {
            input: input(form.value("number").trim().to_string()),
        },
        Save::Update(number) => Op::ExtensionUpdate {
            input: input(number.clone()),
        },
    })
}

/// Avviso dopo il salvataggio.
pub fn done(save: &Save, form: &Form) -> String {
    match save {
        Save::Create => format!("Interno {} creato", form.value("number").trim()),
        Save::Update(number) => format!("Interno {number}: modifiche salvate"),
    }
}

/// Credenziali SIP appena create o rigenerate, mostrate una sola volta.
pub fn render_credentials(frame: &mut Frame, credentials: &SipCredentials) {
    let bold = Style::new().add_modifier(Modifier::BOLD);
    let row = |label: &str, value: String| {
        Line::from(vec![
            Span::styled(format!("{label:<22}"), muted_style()),
            Span::styled(value, bold),
        ])
    };
    let lines = vec![
        Line::styled(
            format!(
                "Credenziali SIP dell'interno {} ({})",
                credentials.number, credentials.display_name
            ),
            bold,
        ),
        Line::raw(""),
        Line::styled("Copia ora la password", error_style()),
        Line::raw(
            "La password SIP non verrà più mostrata. Se la perdi dovrai rigenerarla, e il telefono andrà riconfigurato.",
        ),
        Line::raw(""),
        row(
            "Server (dominio SIP)",
            server_label(&credentials.sip_server),
        ),
        row("Porta", format!("{} (UDP o TCP)", credentials.sip_port)),
        row("Nome utente", credentials.sip_username.clone()),
        row("Password", credentials.sip_password.clone()),
        Line::raw(""),
        Line::styled(
            "Nel telefono o nel softphone usa il nome utente anche come utente di autenticazione.",
            muted_style(),
        ),
        Line::raw(""),
        Line::from(hint_spans(&[(
            "Invio",
            "chiudi (le credenziali non si vedranno più)",
        )])),
    ];
    let area = centered(frame.area(), 72, 18);
    let inner = popup(frame, area, "Credenziali SIP");
    frame.render_widget(wrapped(lines), inner);
}
