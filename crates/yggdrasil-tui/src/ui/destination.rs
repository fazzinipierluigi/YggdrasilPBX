//! Editor della destinazione nei moduli della TUI, con le regole di quello
//! della web (`yggdrasil_ui::pages::destination`): il tipo si sceglie fra
//! quelli ammessi nel punto, l'elemento da un elenco o, per chi non vede il
//! modulo, si scrive. Un valore che qui non si può rappresentare resta
//! com'è finché non se ne sceglie un altro: la TUI non lo riscrive mai.
//!
//! Il modulo è una lista piatta di campi: un [`Slot`] dà i nomi dei campi di
//! una destinazione e [`Editor::sync`] cambia il campo dell'elemento quando
//! cambia il tipo.

use std::str::FromStr;

use ratatui::text::Line;

use yggdrasil_ui::call_apps::{
    DESTINATION_FOREIGN_HINT as FOREIGN_HINT, DESTINATION_NO_ITEMS as NO_ITEMS_HINT,
    DESTINATION_NO_LIST as NO_LIST_HINT, DestinationContext, EXTERNAL_CLASS_HINT as CLASS_HINT,
    SOUND_NO_LIST as NO_SOUNDS_HINT, VOICEMAIL_GREETINGS, destination_kinds, greeting_label,
    refused_exit_text,
};
use yggdrasil_ui::routing::destination_text;
use yggdrasil_ui::server::{
    DestinationChoices, DestinationOption, DestinationType, EXTERNAL_CLASS_REQUIRED,
    INVALID_CALL_APP, ManageError, RefusedExit, RuleDestination,
};

use crate::ui::form::{Field, Form};
use crate::ui::layout::error_style;
use crate::ui::manage::heading;

/// Massima priorità in coda.
const MAX_QUEUE_PRIORITY: u8 = 10;
const FOREIGN_LABEL: &str = "Valore attuale";
const EXTERNAL_LABEL: &str = "Numero esterno";
const PRIORITY_LABEL: &str = "Priorità in coda (0-10)";
const NO_EXIT_LABEL: &str = "Nessuna uscita";
const GREETING_LABEL: &str = "Saluto";

/// L'elemento scelto non c'è più nella copia appena riletta.
pub const ITEM_CHANGED: &str = "Questa voce è cambiata nel frattempo: controlla e riprova.";

/// Valore del tipo di un'uscita facoltativa spenta.
pub const NO_EXIT: &str = "";

/// Campi di una destinazione nel modulo.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Slot {
    /// Campo del tipo: riceve gli errori sulla destinazione.
    pub kind: &'static str,
    /// Campo dell'elemento.
    pub target: &'static str,
    /// Campo della priorità (solo per una coda).
    pub priority: &'static str,
    /// Campo del saluto (solo per una casella); `None` se il modulo non lo
    /// salva (la rotta in entrata: il saluto salvato resta sul server).
    pub greeting: Option<&'static str>,
    pub label: &'static str,
    /// `None`: solo interno o numero esterno (membro di un ring group).
    pub context: Option<DestinationContext>,
    /// Si può spegnere ([`NO_EXIT`]).
    pub optional: bool,
}

fn allowed(slot: &Slot) -> Vec<DestinationType> {
    match slot.context {
        Some(context) => destination_kinds(context),
        None => vec![DestinationType::Extension, DestinationType::External],
    }
}

fn is_allowed(slot: &Slot, kind: &str) -> bool {
    allowed(slot).iter().any(|choice| choice.value() == kind)
}

fn options_of(choices: &DestinationChoices, kind: DestinationType) -> Option<&[DestinationOption]> {
    match kind {
        DestinationType::Extension => choices.extensions.as_deref(),
        DestinationType::Queue => choices.queues.as_deref(),
        DestinationType::Ivr => choices.ivrs.as_deref(),
        DestinationType::RingGroup => choices.ring_groups.as_deref(),
        DestinationType::Sound => choices.sounds.as_deref(),
        DestinationType::Voicemail => choices.voicemail.as_deref(),
        DestinationType::Conference => choices.conferences.as_deref(),
        DestinationType::Actuator => choices.actuators.as_deref(),
        // Il nome, con `DynamicRoutes: Elenco`; senza, si scrive.
        DestinationType::DynamicRoute => choices.dynamic_routes.as_deref(),
        DestinationType::Hangup
        | DestinationType::External
        | DestinationType::VoicemailMain
        | DestinationType::Unsupported => None,
    }
}

/// Etichetta del campo dell'elemento per il tipo `kind`; `None` se il tipo
/// non ha un elemento.
fn target_label(slot: &Slot, kind: &str) -> Option<&'static str> {
    if slot.optional && kind == NO_EXIT {
        return None;
    }
    if !is_allowed(slot, kind) {
        return Some(FOREIGN_LABEL);
    }
    match DestinationType::from_value(kind) {
        Some(DestinationType::Hangup) => None,
        Some(DestinationType::External) => Some(EXTERNAL_LABEL),
        Some(DestinationType::Sound) => Some("Audio"),
        Some(other) => Some(other.label()),
        None => Some(FOREIGN_LABEL),
    }
}

/// Campo dell'elemento per il tipo `kind`.
fn target_field(
    slot: &Slot,
    kind: &str,
    number: &str,
    choices: &DestinationChoices,
) -> Option<Field> {
    let label = target_label(slot, kind)?;
    if label == FOREIGN_LABEL {
        let shown = if number.is_empty() { "—" } else { number };
        return Some(
            Field::select(
                slot.target,
                label,
                vec![(number.to_string(), shown.to_string())],
            )
            .hint(FOREIGN_HINT),
        );
    }
    let parsed = DestinationType::from_value(kind)?;
    if parsed == DestinationType::External {
        return Some(
            Field::text(slot.target, label)
                .with_value(number)
                .max_chars(32),
        );
    }
    let Some(options) = options_of(choices, parsed) else {
        return Some(
            Field::text(slot.target, label)
                .with_value(number)
                .max_chars(64)
                .hint(NO_LIST_HINT),
        );
    };
    let mut list: Vec<(String, String)> = options
        .iter()
        .map(|option| (option.number.clone(), option.label()))
        .collect();
    if !number.is_empty() && !options.iter().any(|option| option.number == number) {
        list.insert(0, (number.to_string(), format!("{number} (non esiste)")));
    }
    let empty = list.is_empty();
    let mut field = Field::select(slot.target, label, list);
    if !number.is_empty() {
        field = field.with_value(number);
    }
    if empty {
        field = field.hint(NO_ITEMS_HINT);
    }
    Some(field)
}

/// Scelta del saluto di una casella; senza valore, «non disponibile».
fn greeting_field(name: &'static str, greeting: Option<&str>) -> Field {
    let options = VOICEMAIL_GREETINGS
        .iter()
        .map(|value| ((*value).to_string(), greeting_label(value).to_string()))
        .collect();
    Field::select(name, GREETING_LABEL, options)
        .with_value(greeting.unwrap_or(VOICEMAIL_GREETINGS[0]))
}

fn priority_field(slot: &Slot, priority: Option<u8>) -> Field {
    Field::text(slot.priority, PRIORITY_LABEL)
        .with_value(priority.map(|p| p.to_string()).unwrap_or_default())
        .max_chars(2)
}

/// Campi di una destinazione con il valore `value`.
pub fn slot_fields(
    slot: &Slot,
    value: &RuleDestination,
    choices: &DestinationChoices,
) -> Vec<Field> {
    let mut options: Vec<(String, String)> = Vec::new();
    if slot.optional {
        options.push((NO_EXIT.to_string(), NO_EXIT_LABEL.to_string()));
    }
    options.extend(
        allowed(slot)
            .iter()
            .map(|kind| (kind.value().to_string(), kind.label().to_string())),
    );
    if !options.iter().any(|(key, _)| *key == value.kind) {
        let text = DestinationType::from_value(&value.kind).map_or_else(
            || DestinationType::Unsupported.label().to_string(),
            |kind| format!("{} (qui non ammesso)", kind.label()),
        );
        options.insert(0, (value.kind.clone(), text));
    }
    let mut fields = vec![Field::select(slot.kind, slot.label, options).with_value(&value.kind)];
    fields.extend(target_field(slot, &value.kind, &value.number, choices));
    if value.kind == DestinationType::Queue.value() {
        fields.push(priority_field(slot, value.priority));
    }
    if let Some(name) = slot.greeting
        && value.kind == DestinationType::Voicemail.value()
    {
        fields.push(greeting_field(name, value.greeting.as_deref()));
    }
    fields
}

/// Le destinazioni di un modulo aperto, con gli elenchi e i valori iniziali.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Editor {
    choices: DestinationChoices,
    slots: Vec<(Slot, RuleDestination)>,
}

impl Editor {
    pub fn new(choices: DestinationChoices, slots: Vec<(Slot, RuleDestination)>) -> Self {
        Self { choices, slots }
    }

    /// Porta i campi dell'elemento e della priorità sul tipo scelto. Tornando
    /// al tipo iniziale torna anche il valore iniziale.
    pub fn sync(&self, form: &mut Form) {
        for (slot, initial) in &self.slots {
            let kind = form.value(slot.kind).to_string();
            let same = initial.kind == kind;
            let wanted = target_label(slot, &kind);
            let shown = form.field(slot.target).map(|field| field.label.as_str());
            if wanted != shown {
                let number = if same { initial.number.as_str() } else { "" };
                let field = target_field(slot, &kind, number, &self.choices);
                form.set_after(slot.kind, slot.target, field);
            }
            let queue = kind == DestinationType::Queue.value();
            let has_priority = form.field(slot.priority).is_some();
            if queue != has_priority {
                let anchor = if form.field(slot.target).is_some() {
                    slot.target
                } else {
                    slot.kind
                };
                let priority = initial.priority.filter(|_| same);
                let field = queue.then(|| priority_field(slot, priority));
                form.set_after(anchor, slot.priority, field);
            }
            if let Some(name) = slot.greeting {
                let voicemail = kind == DestinationType::Voicemail.value();
                if voicemail != form.field(name).is_some() {
                    let anchor = if form.field(slot.target).is_some() {
                        slot.target
                    } else {
                        slot.kind
                    };
                    let greeting = initial.greeting.as_deref().filter(|_| same);
                    let field = voicemail.then(|| greeting_field(name, greeting));
                    form.set_after(anchor, name, field);
                }
            }
        }
    }
}

/// La destinazione scritta nel modulo; una priorità non valida è l'errore
/// del suo campo.
pub fn read_slot(form: &Form, slot: &Slot) -> Result<RuleDestination, ManageError> {
    let kind = form.value(slot.kind).to_string();
    let priority = if kind == DestinationType::Queue.value() {
        let text = form.value(slot.priority).trim();
        if text.is_empty() {
            None
        } else {
            match text.parse::<u8>() {
                Ok(value) if value <= MAX_QUEUE_PRIORITY => Some(value),
                _ => return Err(ManageError::at(slot.priority, INVALID_CALL_APP)),
            }
        }
    } else {
        None
    };
    // Il saluto solo per una casella, e solo dove il modulo lo salva.
    let greeting = slot
        .greeting
        .filter(|_| kind == DestinationType::Voicemail.value())
        .map(|name| form.value(name).to_string())
        .filter(|value| !value.is_empty());
    Ok(RuleDestination {
        kind,
        number: form.value(slot.target).trim().to_string(),
        priority,
        greeting,
    })
}

/// L'uscita facoltativa del modulo (`None` se spenta).
pub fn read_optional(form: &Form, slot: &Slot) -> Result<Option<RuleDestination>, ManageError> {
    if form.value(slot.kind) == NO_EXIT {
        return Ok(None);
    }
    read_slot(form, slot).map(Some)
}

pub fn is_external(destination: &RuleDestination) -> bool {
    destination.kind == DestinationType::External.value()
}

/// Campo della classe per le uscite esterne: senza valore predefinito.
pub fn class_field(current: &str, classes: &[String]) -> Field {
    let mut options = vec![(String::new(), "Scegli una classe".to_string())];
    options.extend(classes.iter().map(|class| (class.clone(), class.clone())));
    if !current.is_empty() && !classes.iter().any(|class| class == current) {
        options.push((current.to_string(), format!("{current} (non esiste)")));
    }
    Field::select("external_class", "Classe uscite esterne", options)
        .with_value(current)
        .hint(CLASS_HINT)
}

/// La classe del modulo; con un'uscita esterna è obbligatoria.
pub fn read_class(form: &Form, external: bool) -> Result<String, ManageError> {
    let class = form.value("external_class").trim().to_string();
    if external && class.is_empty() {
        return Err(ManageError::at("external_class", EXTERNAL_CLASS_REQUIRED));
    }
    Ok(class)
}

/// Un audio della libreria: dall'elenco o, senza `Sounds: Elenco`, scritto.
pub fn sound_field(
    name: &'static str,
    label: &str,
    current: &str,
    choices: &DestinationChoices,
    none: Option<&str>,
) -> Field {
    let Some(sounds) = &choices.sounds else {
        return Field::text(name, label)
            .with_value(current)
            .max_chars(64)
            .hint(NO_SOUNDS_HINT);
    };
    let mut options: Vec<(String, String)> = none
        .map(|text| (String::new(), text.to_string()))
        .into_iter()
        .collect();
    options.extend(
        sounds
            .iter()
            .map(|option| (option.number.clone(), option.label())),
    );
    if !current.is_empty() && !sounds.iter().any(|option| option.number == current) {
        options.insert(0, (current.to_string(), format!("{current} (non esiste)")));
    }
    let mut field = Field::select(name, label, options);
    if !current.is_empty() {
        field = field.with_value(current);
    }
    field
}

/// Scelta sì/no.
pub fn toggle_field(name: &'static str, label: &str, on: bool, hint: &str) -> Field {
    Field::select(
        name,
        label,
        vec![
            ("false".to_string(), "No".to_string()),
            ("true".to_string(), "Sì".to_string()),
        ],
    )
    .with_value(if on { "true" } else { "false" })
    .hint(hint)
}

/// Numero del campo `name`, o l'errore sul campo.
pub fn number<T: FromStr>(form: &Form, name: &str) -> Result<T, ManageError> {
    form.value(name)
        .trim()
        .parse()
        .map_err(|_| ManageError::at(name, INVALID_CALL_APP))
}

/// Modulo come JSON nel campo `payload` delle server function. Non
/// serializzabile (non succede con questi tipi): vuoto, e il servizio lo
/// rifiuta.
pub fn payload<T: serde::Serialize>(form: &T) -> String {
    serde_json::to_string(form).unwrap_or_default()
}

/// Valore di un dettaglio, «—» se vuoto.
pub fn dash(value: &str) -> String {
    if value.is_empty() {
        "—".to_string()
    } else {
        value.to_string()
    }
}

/// Destinazione a parole.
pub fn summary(destination: &RuleDestination) -> String {
    destination_text(&destination.kind, &destination.number)
}

/// Avviso delle uscite esterne che verrebbero rifiutate (Ruling 7).
pub fn refused_lines(refused: &[RefusedExit]) -> Vec<Line<'static>> {
    if refused.is_empty() {
        return Vec::new();
    }
    let mut lines = vec![Line::styled(
        "Uscite esterne che verranno rifiutate",
        error_style(),
    )];
    lines.extend(
        refused
            .iter()
            .map(|exit| Line::styled(format!("• {}", refused_exit_text(exit)), error_style())),
    );
    lines.push(Line::raw(""));
    lines
}

/// «Usato da», già in italiano e filtrato dal servizio.
pub fn used_by_lines(names: &[String]) -> Vec<Line<'static>> {
    if names.is_empty() {
        return Vec::new();
    }
    let mut lines = vec![Line::raw(""), heading("Usato da")];
    lines.extend(names.iter().map(|name| Line::raw(format!("  • {name}"))));
    lines
}
