//! Sezione Parcheggio del tenant: elenco dei lotti, dettaglio con lo stato di
//! ogni slot dal vivo (il numero da assegnare al tasto BLF del telefono),
//! creazione, modifica ed eliminazione, come le pagine
//! `/{t}/admin/parking`. Si vede con `Parking: Elenco` e si gestisce con
//! `Parking: Scrittura`.
//!
//! Il chiamante di uno slot arriva già censurato dal server per chi non ha
//! `PersonalData: Lettura`: qui si mostra com'è.

use ratatui::text::Line;
use serde_json::Value;

use yggdrasil_ui::call_apps::{
    CALL_APP_NAME_HINT as NAME_HINT, DestinationContext, LOT_DEFAULT_SLOTS, LOT_DEFAULT_TIMEOUT,
    PARKING_ANNOUNCE_HINT as ANNOUNCE_HINT, PARKING_DELETE_DESCRIPTION as DELETE_DESCRIPTION,
    PARKING_FALLBACK_HINT as FALLBACK_HINT, PARKING_MUSIC_HINT as MUSIC_HINT,
    PARKING_NUMBER_HINT as NUMBER_HINT, PARKING_RETURN_HINT as RETURN_HINT,
    PARKING_SLOTS_DESCRIPTION as SLOTS_DESCRIPTION, PARKING_SLOTS_HINT as SLOTS_HINT,
    PARKING_TIMEOUT_HINT as TIMEOUT_HINT, lot_form_errors, park_state_label, seconds_label,
    slot_range_label,
};
use yggdrasil_ui::pages::ivrs::visible_call_apps;
use yggdrasil_ui::pages::manage::Sort;
use yggdrasil_ui::server::{
    AccessLevel, CallAppRow, DestinationChoices, DestinationType, ManageError, NOT_FOUND,
    ParkingLiveView, ParkingLotForm, ParkingSlotRow, Permissions, RuleDestination,
};

use crate::protocol::Op;
use crate::ui::app::{Ctx, FormOverlay, Submit, decode};
use crate::ui::confirm::Confirm;
use crate::ui::destination::{
    Editor, Slot, dash, payload, read_slot, slot_fields, summary, toggle_field,
};
use crate::ui::form::{Field, Form};
use crate::ui::layout::muted_style;
use crate::ui::manage::{
    DeleteInfo, Kind, Opened, PERIOD, Save, delete_confirm, fit, form_overlay, heading, item,
};
use crate::ui::shell::Section;

#[derive(Debug, Clone)]
pub struct Parking;

const ON_TIMEOUT: Slot = Slot {
    kind: "on_timeout",
    target: "on_timeout_target",
    priority: "on_timeout_priority",
    greeting: Some("on_timeout_greeting"),
    label: "Al timeout va a",
    context: Some(DestinationContext::Parking),
    optional: false,
};
const FALLBACK: Slot = Slot {
    kind: "fallback",
    target: "fallback_target",
    priority: "fallback_priority",
    greeting: Some("fallback_greeting"),
    label: "Destinazione di riserva",
    context: Some(DestinationContext::Parking),
    optional: false,
};

const FIRST_SLOT_HINT: &str =
    "Il numero del primo slot, per esempio 701: è anche il numero del tasto BLF.";
const ON_TIMEOUT_HINT: &str = "Vale solo se la chiamata non torna a chi ha parcheggiato.";

fn hangup() -> RuleDestination {
    RuleDestination::new(DestinationType::Hangup, "")
}

/// Lotto nuovo con i predefiniti del dominio: 10 slot, 120 s, ritorno a chi
/// ha parcheggiato, annuncio dello slot.
fn empty_form() -> ParkingLotForm {
    ParkingLotForm {
        name: String::new(),
        number: String::new(),
        first_slot: 0,
        slot_count: LOT_DEFAULT_SLOTS,
        timeout_s: LOT_DEFAULT_TIMEOUT,
        return_to_parker: true,
        on_timeout: hangup(),
        fallback: hangup(),
        music_class: String::new(),
        announce_slot: true,
    }
}

fn overlay(form: ParkingLotForm, creating: bool, choices: DestinationChoices) -> FormOverlay {
    let mut fields = Vec::new();
    if creating {
        fields.push(Field::text("name", "Nome").max_chars(64).hint(NAME_HINT));
    }
    fields.push(
        Field::text("number", "Numero del lotto")
            .with_value(form.number.clone())
            .max_chars(64)
            .hint(NUMBER_HINT),
    );
    fields.push(
        Field::text("first_slot", "Primo slot")
            .with_value(if form.first_slot == 0 {
                String::new()
            } else {
                form.first_slot.to_string()
            })
            .max_chars(6)
            .hint(FIRST_SLOT_HINT),
    );
    fields.push(
        Field::text("slot_count", "Numero di slot")
            .with_value(form.slot_count.to_string())
            .max_chars(3)
            .hint(SLOTS_HINT),
    );
    fields.push(
        Field::text("music_class", "Musica d'attesa (facoltativa)")
            .with_value(form.music_class.clone())
            .max_chars(64)
            .hint(MUSIC_HINT),
    );
    fields.push(toggle_field(
        "announce_slot",
        "Annuncia lo slot",
        form.announce_slot,
        ANNOUNCE_HINT,
    ));
    fields.push(
        Field::text("timeout_s", "Timeout (secondi)")
            .with_value(form.timeout_s.to_string())
            .max_chars(4)
            .hint(TIMEOUT_HINT),
    );
    fields.push(toggle_field(
        "return_to_parker",
        "Torna a chi ha parcheggiato",
        form.return_to_parker,
        RETURN_HINT,
    ));
    fields.extend(slot_fields(&ON_TIMEOUT, &form.on_timeout, &choices));
    fields.extend(slot_fields(&FALLBACK, &form.fallback, &choices));
    let title = if creating {
        "Nuovo lotto di parcheggio".to_string()
    } else {
        format!("Modifica lotto {}", form.name)
    };
    let save = if creating {
        Save::Create
    } else {
        Save::Update(form.name.clone())
    };
    let mut overlay = form_overlay(
        vec![ON_TIMEOUT_HINT.to_string(), FALLBACK_HINT.to_string()],
        Form::new(&title, fields),
        Submit::ParkingLot(save),
    );
    overlay.editor = Some(Box::new(Editor::new(
        choices,
        vec![(ON_TIMEOUT, form.on_timeout), (FALLBACK, form.fallback)],
    )));
    overlay
}

/// Uscita al timeout a parole.
fn timeout_exit(form: &ParkingLotForm) -> String {
    if form.return_to_parker {
        "Torna a chi ha parcheggiato".to_string()
    } else {
        summary(&form.on_timeout)
    }
}

fn live(opened: &Opened<Parking>) -> Option<ParkingLiveView> {
    opened.more.first()?.clone().and_then(|v| decode(v).ok())
}

fn or_dash(value: Option<&str>) -> String {
    value
        .filter(|value| !value.is_empty())
        .unwrap_or("—")
        .to_string()
}

fn slot_line(row: &ParkingSlotRow) -> Line<'static> {
    let remaining = row.remaining_s.map(seconds_label).unwrap_or_default();
    Line::raw(format!(
        "{} {} {} {} {}",
        fit(&row.slot.to_string(), 9),
        fit(park_state_label(&row.state), 10),
        fit(&or_dash(row.caller.as_deref()), 16),
        fit(&or_dash(row.parked_by.as_deref()), 8),
        remaining
    ))
}

impl Kind for Parking {
    type List = Vec<CallAppRow>;
    type Row = CallAppRow;
    type Detail = ParkingLotForm;
    type Extra = ();

    const SECTION: Section = Section::Parking;
    const DETAIL_LEVEL: AccessLevel = AccessLevel::Elenco;
    /// Gli slot occupati cambiano: come la pagina web, ogni pochi secondi.
    const DETAIL_PERIOD: Option<std::time::Duration> = Some(PERIOD);
    const NOUN: (&'static str, &'static str) = ("lotto", "lotti");
    const EMPTY_TITLE: &'static str = "Nessun lotto di parcheggio";
    const EMPTY_WRITE: &'static str = "Crea il primo lotto (tasto n): un numero per parcheggiare e gli slot da cui riprendere le chiamate.";
    const EMPTY_READ: &'static str =
        "Non ci sono ancora lotti di parcheggio. Chiedi a un amministratore di crearli.";

    fn level(permissions: &Permissions) -> AccessLevel {
        permissions.parking
    }

    fn list_op() -> Op {
        Op::ParkingLotsList
    }

    fn detail_op(key: &str) -> Op {
        Op::ParkingLotGet {
            name: key.to_string(),
        }
    }

    fn rows(list: &Vec<CallAppRow>) -> &[CallAppRow] {
        list
    }

    fn visible(list: &Vec<CallAppRow>, query: &str) -> Vec<CallAppRow> {
        visible_call_apps(list, query, Sort::from_query(None))
    }

    fn key(row: &CallAppRow) -> &str {
        &row.name
    }

    fn header(_list: &Vec<CallAppRow>) -> String {
        format!("{} {} Riepilogo", fit("Nome", 16), fit("Numero", 8))
    }

    fn row_line(row: &CallAppRow, _list: &Vec<CallAppRow>) -> Line<'static> {
        Line::raw(format!(
            "{} {} {}",
            fit(&row.name, 16),
            fit(&row.number, 8),
            fit(&row.summary, 34),
        ))
    }

    fn detail_title(key: &str) -> String {
        format!("Lotto {key}")
    }

    fn detail_lines(detail: &ParkingLotForm, _ctx: &Ctx) -> Vec<Line<'static>> {
        vec![
            item("Numero del lotto", dash(&detail.number)),
            item(
                "Slot",
                slot_range_label(detail.first_slot, detail.slot_count),
            ),
            item("Timeout", format!("{} secondi", detail.timeout_s)),
            item("Al timeout", timeout_exit(detail)),
            item("Destinazione di riserva", summary(&detail.fallback)),
            item(
                "Annuncio dello slot",
                if detail.announce_slot { "sì" } else { "no" },
            ),
            item("Musica d'attesa", dash(&detail.music_class)),
        ]
    }

    fn more_ops(key: &str) -> Vec<Op> {
        vec![Op::ParkingLive {
            name: key.to_string(),
        }]
    }

    fn extra_lines(opened: &Opened<Self>, _ctx: &Ctx) -> Vec<Line<'static>> {
        let mut lines = vec![Line::raw(""), heading("Slot e tasti BLF")];
        match live(opened) {
            Some(view) => {
                let busy = view.slots.iter().filter(|row| row.state != "free").count();
                lines.push(Line::raw(format!(
                    "{busy} occupati su {}",
                    view.slots.len()
                )));
                lines.push(Line::styled(
                    format!(
                        "{} {} {} {} Scade fra",
                        fit("Tasto BLF", 9),
                        fit("Stato", 10),
                        fit("Chiamante", 16),
                        fit("Da", 8)
                    ),
                    muted_style(),
                ));
                lines.extend(view.slots.iter().map(slot_line));
            }
            // L'errore della lettura è già sopra.
            None if opened.more_errors.first().is_some_and(Option::is_some) => {}
            None => lines.push(Line::styled("Lettura…", muted_style())),
        }
        lines.push(Line::styled(SLOTS_DESCRIPTION, muted_style()));
        lines
    }

    fn delete_confirm(key: &str, _blockers: Option<Value>) -> Confirm {
        // Gli slot occupati li verifica il servizio al momento di eliminare.
        delete_confirm(DeleteInfo {
            question: format!("Eliminare il lotto {key}?"),
            description: DELETE_DESCRIPTION,
            subject: "il lotto",
            inbound: Vec::new(),
            outbound: Vec::new(),
            hidden: 0,
            blocked_description: None,
            warning: None,
            op: Op::ParkingLotDelete {
                name: key.to_string(),
            },
            done: format!("Lotto {key} eliminato"),
        })
    }

    fn new_fetch() -> Option<Op> {
        Some(Op::ParkingLotOptions)
    }

    fn new_form(fetched: Option<Value>) -> Result<FormOverlay, ManageError> {
        let choices = fetched.map(decode).transpose()?.unwrap_or_default();
        Ok(overlay(empty_form(), true, choices))
    }

    /// I dati si rileggono: l'elenco ha solo il riepilogo.
    fn edit_fetch(key: &str) -> Vec<Op> {
        vec![Self::detail_op(key), Op::ParkingLotOptions]
    }

    fn edit_form(_row: &CallAppRow, fetched: Vec<Value>) -> Result<FormOverlay, ManageError> {
        let mut fetched = fetched.into_iter();
        let detail: Option<ParkingLotForm> = fetched.next().map(decode).transpose()?.flatten();
        let Some(detail) = detail else {
            return Err(ManageError::general(NOT_FOUND));
        };
        let choices = fetched.next().map(decode).transpose()?.unwrap_or_default();
        Ok(overlay(detail, false, choices))
    }
}

/// Numero del campo `name`, `0` se vuoto o non valido: la validazione
/// condivisa con la web dà il messaggio giusto sul campo.
fn count(form: &Form, name: &str) -> u32 {
    form.value(name).trim().parse().unwrap_or(0)
}

/// Operazione del modulo di un lotto.
pub fn op(save: &Save, form: &Form) -> Result<Op, ManageError> {
    let (first_slot, slot_count, timeout_s) = (
        count(form, "first_slot"),
        count(form, "slot_count"),
        count(form, "timeout_s"),
    );
    if let Some((field, message)) = lot_form_errors(first_slot, slot_count, timeout_s)
        .into_iter()
        .next()
    {
        return Err(ManageError::at(field, message));
    }
    let (creating, name) = match save {
        Save::Create => (true, form.value("name").trim().to_string()),
        Save::Update(name) => (false, name.clone()),
    };
    let values = ParkingLotForm {
        name,
        number: form.value("number").trim().to_string(),
        first_slot,
        slot_count,
        timeout_s,
        return_to_parker: form.value("return_to_parker") == "true",
        on_timeout: read_slot(form, &ON_TIMEOUT)?,
        fallback: read_slot(form, &FALLBACK)?,
        music_class: form.value("music_class").trim().to_string(),
        announce_slot: form.value("announce_slot") == "true",
    };
    Ok(Op::ParkingLotSave {
        creating,
        payload: payload(&values),
    })
}

pub fn done(save: &Save, form: &Form) -> String {
    match save {
        Save::Create => format!("Lotto {} creato", form.value("name").trim()),
        Save::Update(name) => format!("Lotto {name}: modifiche salvate"),
    }
}
