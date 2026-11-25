//! Filtro segretaria nel dettaglio dell'interno, come la sua scheda nella
//! web: stato, segretarie, tempi, uscita se nessuna risponde e numeri che
//! passano direttamente.
//!
//! Con `Extensions: Scrittura`: `s` imposta o modifica il filtro, `w` lo
//! attiva o lo disattiva (come il `*47` del telefono), `k` lo toglie.
//!
//! I numeri che passano si vedono e si modificano solo con `PersonalData:
//! Lettura`. Senza, arrivano censurati dal server: si mostrano sola
//! lettura e, salvando, il server lascia quelli che aveva.

use crossterm::event::{KeyCode, KeyEvent};
use ratatui::text::Line;
use serde_json::Value;

use yggdrasil_ui::call_apps::{
    DestinationContext, FILTER_DEFAULT_RING, FILTER_DESCRIPTION, FILTER_EXITS,
    FILTER_PASS_EXTENSIONS_DESCRIPTION, FILTER_PASS_NUMBERS_DESCRIPTION,
    FILTER_PASS_NUMBERS_HIDDEN, FILTER_SECRETARIES_DESCRIPTION, FILTER_STRATEGIES,
    filter_exit_label, filter_form_errors, filter_strategy_label,
};
use yggdrasil_ui::pages::queues::MEMBER_MISSING;
use yggdrasil_ui::server::{
    DestinationChoices, DestinationOption, DestinationType, ManageError, RuleDestination,
    SecretaryFilterForm, SecretaryFilterView, parse_members,
};

use crate::protocol::Op;
use crate::ui::app::{Effects, Notice, Overlay, Submit, decode};
use crate::ui::confirm::{Confirm, Then};
use crate::ui::destination::{Editor, Slot, payload, read_slot, slot_fields, summary};
use crate::ui::form::{Field, FieldKind, Form};
use crate::ui::layout::{KeyHint, muted_style};
use crate::ui::manage::{DetailKey, form_overlay, heading, item};

const DESTINATION: Slot = Slot {
    kind: "destination",
    target: "destination_target",
    priority: "destination_priority",
    greeting: Some("destination_greeting"),
    label: "Destinazione se nessuno risponde",
    context: Some(DestinationContext::SecretaryFilter),
    optional: false,
};

const PICK_HINT: &str =
    "Scrivi per filtrare l'elenco, ←→ per scorrerlo, Spazio per scegliere o togliere.";
const TYPE_HINT: &str = "Numeri degli interni separati da virgole.";
const DESTINATION_HINT: &str = "Vale solo con «Va a una destinazione».";
const RING_LABEL: &str = "Squillo di ogni segretaria (secondi)";

/// Che cosa salva il modulo del filtro dell'interno `number`: `base` tiene
/// ciò che il modulo non mostra (i numeri censurati).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FilterSave {
    pub number: String,
    pub base: Box<SecretaryFilterForm>,
}

/// La vista letta dalla seconda risposta in più del dettaglio dell'interno
/// (la prima è il follow-me).
pub fn view(more: &[Option<Value>]) -> Option<SecretaryFilterView> {
    more.get(1)?.clone().and_then(|v| decode(v).ok())
}

fn empty_form() -> SecretaryFilterForm {
    SecretaryFilterForm {
        secretaries: Vec::new(),
        strategy: "ring_all".to_string(),
        ring_seconds: FILTER_DEFAULT_RING,
        pass_numbers: Vec::new(),
        pass_extensions: Vec::new(),
        no_answer: "ring_target".to_string(),
        destination: RuleDestination::new(DestinationType::Hangup, ""),
    }
}

fn list_or_dash(values: &[String]) -> String {
    if values.is_empty() {
        "—".to_string()
    } else {
        values.join(", ")
    }
}

/// Titolo, stato e dati del filtro.
/// `failed`: la lettura è fallita (l'errore è già mostrato sopra).
pub fn lines(view: Option<&SecretaryFilterView>, failed: bool) -> Vec<Line<'static>> {
    let mut lines = vec![Line::raw(""), heading("Filtro segretaria")];
    lines.push(Line::styled(FILTER_DESCRIPTION, muted_style()));
    let Some(view) = view else {
        if !failed {
            lines.push(Line::styled("Lettura…", muted_style()));
        }
        return lines;
    };
    let Some(form) = &view.form else {
        lines.push(Line::raw("Nessun filtro configurato."));
        return lines;
    };
    lines.push(item(
        "Stato",
        if view.active { "Attivo" } else { "Non attivo" },
    ));
    lines.push(item("Segretarie", list_or_dash(&form.secretaries)));
    lines.push(item("Strategia", filter_strategy_label(&form.strategy)));
    lines.push(item("Squillo", format!("{} secondi", form.ring_seconds)));
    let exit = if form.no_answer == "destination" {
        format!(
            "{}: {}",
            filter_exit_label(&form.no_answer),
            summary(&form.destination)
        )
    } else {
        filter_exit_label(&form.no_answer).to_string()
    };
    lines.push(item("Se nessuna risponde", exit));
    lines.push(item(
        "Interni che passano",
        list_or_dash(&form.pass_extensions),
    ));
    lines.push(item("Numeri che passano", list_or_dash(&form.pass_numbers)));
    if !view.numbers_visible && !form.pass_numbers.is_empty() {
        lines.push(Line::styled(FILTER_PASS_NUMBERS_HIDDEN, muted_style()));
    }
    lines
}

/// Tasti del filtro dell'interno `number`.
pub fn key(event: KeyEvent, number: &str, view: &SecretaryFilterView) -> Option<DetailKey> {
    let effects = |effects| Some(DetailKey::Effects(Box::new(effects)));
    match (event.code, view.form.is_some()) {
        (KeyCode::Char('s'), _) => Some(DetailKey::Fetch {
            code: event.code,
            ops: vec![Op::FollowMeOptions],
        }),
        (KeyCode::Char('w'), true) => effects(Effects::command(
            Op::SecretaryFilterSetActive {
                number: number.to_string(),
                active: !view.active,
            },
            if view.active {
                "Filtro segretaria disattivato"
            } else {
                "Filtro segretaria attivato"
            },
        )),
        (KeyCode::Char('k'), true) => effects(Effects::overlay(Overlay::Confirm(Confirm::new(
            format!("Togliere il filtro segretaria dell'interno {number}?"),
            vec!["Le chiamate tornano a squillare direttamente sull'interno.".to_string()],
            "togli",
            Then::Call {
                op: Box::new(Op::SecretaryFilterClear {
                    number: number.to_string(),
                }),
                done: format!("Interno {number}: filtro segretaria tolto"),
            },
        )))),
        _ => None,
    }
}

pub fn hints(view: &SecretaryFilterView) -> Vec<KeyHint> {
    let mut hints: Vec<KeyHint> = vec![(
        "s",
        if view.form.is_some() {
            "modifica filtro"
        } else {
            "imposta filtro"
        },
    )];
    if view.form.is_some() {
        hints.push((
            "w",
            if view.active {
                "disattiva filtro"
            } else {
                "attiva filtro"
            },
        ));
        hints.push(("k", "togli filtro"));
    }
    hints
}

/// Scelta multipla fra gli interni, più i valori scelti che non esistono
/// più; senza elenco (`Extensions: Elenco` mancante) si scrivono.
fn extensions_field(
    name: &'static str,
    label: &str,
    description: &str,
    extensions: Option<&[DestinationOption]>,
    chosen: &[String],
    skip: Option<&str>,
) -> Field {
    let Some(extensions) = extensions else {
        return Field::text(name, label)
            .with_value(chosen.join(", "))
            .hint(format!("{description} {TYPE_HINT}"));
    };
    let mut options: Vec<(String, String)> = extensions
        .iter()
        .filter(|option| Some(option.number.as_str()) != skip)
        .map(|option| (option.number.clone(), option.label()))
        .collect();
    for number in chosen {
        if !options.iter().any(|(key, _)| key == number) {
            options.push((number.clone(), format!("{number} · {MEMBER_MISSING}")));
        }
    }
    Field::multi(name, label, options)
        .with_chosen(chosen.to_vec())
        .hint(format!("{description} {PICK_HINT}"))
}

fn overlay(number: &str, view: &SecretaryFilterView, choices: DestinationChoices) -> Overlay {
    let form = view.form.clone().unwrap_or_else(empty_form);
    let extensions = choices.extensions.as_deref();
    let mut fields = vec![
        extensions_field(
            "secretaries",
            "Segretarie",
            FILTER_SECRETARIES_DESCRIPTION,
            extensions,
            &form.secretaries,
            // L'interno filtrato non è mai la sua stessa segretaria.
            Some(number),
        ),
        Field::select(
            "strategy",
            "Strategia",
            FILTER_STRATEGIES
                .iter()
                .map(|value| {
                    (
                        (*value).to_string(),
                        filter_strategy_label(value).to_string(),
                    )
                })
                .collect(),
        )
        .with_value(form.strategy.clone()),
        Field::text("ring_seconds", RING_LABEL)
            .with_value(form.ring_seconds.to_string())
            .max_chars(3),
        Field::select(
            "no_answer",
            "Se nessuna risponde",
            FILTER_EXITS
                .iter()
                .map(|value| ((*value).to_string(), filter_exit_label(value).to_string()))
                .collect(),
        )
        .with_value(form.no_answer.clone()),
    ];
    fields.extend(slot_fields(&DESTINATION, &form.destination, &choices));
    fields.push(extensions_field(
        "pass_extensions",
        "Interni che passano",
        FILTER_PASS_EXTENSIONS_DESCRIPTION,
        extensions,
        &form.pass_extensions,
        None,
    ));
    let mut intro = vec![DESTINATION_HINT.to_string()];
    if view.numbers_visible {
        fields.push(
            Field::text("pass_numbers", "Numeri che passano")
                .with_value(form.pass_numbers.join(", "))
                .hint(format!(
                    "{FILTER_PASS_NUMBERS_DESCRIPTION} Separati da virgole."
                )),
        );
    } else {
        intro.push(FILTER_PASS_NUMBERS_HIDDEN.to_string());
    }
    let mut overlay = form_overlay(
        intro,
        Form::new(&format!("Filtro segretaria dell'interno {number}"), fields),
        Submit::SecretaryFilter(FilterSave {
            number: number.to_string(),
            base: Box::new(form.clone()),
        }),
    );
    overlay.editor = Some(Box::new(Editor::new(
        choices,
        vec![(DESTINATION, form.destination)],
    )));
    Overlay::Form(overlay)
}

/// Modulo del filtro (`s`), con gli elenchi appena letti.
pub fn fetched(number: &str, view: &SecretaryFilterView, fetched: Vec<Value>) -> Effects {
    let choices = match fetched.into_iter().next().map(decode).transpose() {
        Ok(choices) => choices.unwrap_or_default(),
        Err(error) => return Effects::notice(Notice::error(error.message)),
    };
    Effects::overlay(overlay(number, view, choices))
}

/// Operazione del modulo del filtro.
pub fn op(save: &FilterSave, form: &Form) -> Result<Op, ManageError> {
    let list = |name: &str| match form.field(name).map(|field| &field.kind) {
        Some(FieldKind::Multi(_)) => form.chosen(name),
        _ => parse_members(form.value(name)),
    };
    let secretaries = list("secretaries");
    // Vuoto o non valido vale 0: la validazione condivisa con la web dà il
    // messaggio giusto sul campo.
    let ring_seconds = form.value("ring_seconds").trim().parse().unwrap_or(0);
    if let Some((field, message)) = filter_form_errors(secretaries.len(), ring_seconds)
        .into_iter()
        .next()
    {
        return Err(ManageError::at(field, message));
    }
    let no_answer = form.value("no_answer").to_string();
    let destination = if no_answer == "destination" {
        read_slot(form, &DESTINATION)?
    } else {
        RuleDestination::new(DestinationType::Hangup, "")
    };
    // Senza il campo (numeri censurati) viaggiano come arrivati: il server
    // non li riscrive.
    let pass_numbers = if form.field("pass_numbers").is_some() {
        parse_members(form.value("pass_numbers"))
    } else {
        save.base.pass_numbers.clone()
    };
    let values = SecretaryFilterForm {
        secretaries,
        strategy: form.value("strategy").to_string(),
        ring_seconds,
        pass_numbers,
        pass_extensions: list("pass_extensions"),
        no_answer,
        destination,
    };
    Ok(Op::SecretaryFilterSave {
        number: save.number.clone(),
        payload: payload(&values),
    })
}

pub fn done(save: &FilterSave) -> String {
    format!("Interno {}: filtro segretaria salvato", save.number)
}
