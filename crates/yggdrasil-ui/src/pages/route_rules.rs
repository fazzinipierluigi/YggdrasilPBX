//! Parti comuni delle regole delle rotte: il riordino delle righe
//! dell'editor (pulsanti su/giù e trascinamento col componente
//! `drag_and_drop` del registro rust-ui), l'avviso dei riferimenti spariti,
//! la scelta di un orario e l'editor di un gruppo di trunk (trunk in ordine
//! e strategia). Le schede delle rotte in entrata e in uscita stanno in
//! [`crate::pages::inbound_rules`] e [`crate::pages::outbound_rules`].
//!
//! Il trascinamento sposta le righe nel DOM (lo fa il componente del
//! registro): al rilascio l'ordine si legge dagli attributi `data-key`.
//! Pulsanti e trascinamento mandano le regole salvate nel nuovo ordine alla
//! funzione di riordino, che a riordino riuscito ricarica la pagina; per
//! questo le righe si spostano solo senza modifiche da salvare.

use crate::components::ui::button::{Button, ButtonSize, ButtonVariant};
use crate::components::ui::drag_and_drop::{Draggable, DraggableZone};
use crate::components::ui::field::{Field, FieldDescription, FieldLabel};
use crate::components::ui::input::Input;
use crate::components::ui::select_native::SelectNative;
use crate::routing::{group_text, parse_names, strategy_description, strategy_label};
use crate::server::{
    ManageError, NOT_FOUND, OutboundRule, ScheduleRow, TrunkGroup, TrunkOption, TrunkStrategy,
};
use icons::{ArrowDown, ArrowUp, Plus, X};
use leptos::prelude::*;

/// Ordine delle regole dentro la zona su cui è arrivato l'evento: i
/// `data-key` delle righe trascinabili (gli indici delle regole salvate).
fn dropped_order(event: &leptos::ev::DragEvent) -> Option<Vec<usize>> {
    use wasm_bindgen::JsCast;
    let zone = event
        .current_target()?
        .dyn_into::<web_sys::Element>()
        .ok()?;
    let items = zone.query_selector_all(".draggable[data-key]").ok()?;
    (0..items.length())
        .map(|index| {
            items
                .get(index)?
                .dyn_into::<web_sys::Element>()
                .ok()?
                .get_attribute("data-key")?
                .parse()
                .ok()
        })
        .collect()
}

/// Il nuovo ordine è una permutazione di `0..len` diversa dall'ordine di
/// partenza: solo allora si salva.
pub fn is_new_order(order: &[usize], len: usize) -> bool {
    let mut sorted = order.to_vec();
    sorted.sort_unstable();
    sorted == (0..len).collect::<Vec<_>>() && order.iter().enumerate().any(|(i, at)| i != *at)
}

/// `order` con l'elemento in posizione `index` spostato di un posto (su o
/// giù); `None` se esce dall'elenco.
pub fn moved(order: &[usize], index: usize, up: bool) -> Option<Vec<usize>> {
    let other = if up { index.checked_sub(1)? } else { index + 1 };
    if index >= order.len() || other >= order.len() {
        return None;
    }
    let mut order = order.to_vec();
    order.swap(index, other);
    Some(order)
}

/// Classi di una riga dell'editor delle regole, trascinabile col mouse con
/// il componente `drag_and_drop` (classe `draggable`, opaca mentre si
/// trascina).
pub const RULE_ROW_CLASS: &str =
    "draggable flex flex-col gap-3 rounded-md border bg-card p-3 [&.dragging]:opacity-50";

/// Riordino delle regole salvate, con i pulsanti su/giù o trascinando: le
/// righe si spostano solo se non ci sono modifiche da salvare (`dirty`),
/// e il nuovo ordine (gli id delle righe, cioè gli indici delle regole
/// salvate) va subito alla funzione di riordino.
#[derive(Clone, Copy)]
pub struct Reorder {
    /// Id delle righe nell'ordine mostrato.
    pub ids: Signal<Vec<usize>>,
    pub dirty: Signal<bool>,
    pub pending: Signal<bool>,
    pub run: Callback<Vec<usize>>,
}

/// Zona delle righe (`Draggable` e `DraggableZone` del registro): al
/// rilascio di una riga in un posto nuovo, il riordino.
#[component]
pub fn RuleZone(reorder: Reorder, children: Children) -> impl IntoView {
    let dropped = move |event: leptos::ev::DragEvent| {
        let len = reorder.ids.with_untracked(Vec::len);
        if let Some(order) = dropped_order(&event)
            && !reorder.dirty.get_untracked()
            && is_new_order(&order, len)
        {
            reorder.run.run(order);
        }
    };
    view! {
        <Draggable class="max-w-none gap-0">
            <div on:dragend=dropped>
                <DraggableZone class="mt-0 flex flex-col gap-3 rounded-md bg-transparent p-0">
                    {children()}
                </DraggableZone>
            </div>
        </Draggable>
    }
    .into_any()
}

/// Spiegazione dell'ordine sopra le righe.
pub fn order_hint(reorder: Reorder) -> impl Fn() -> &'static str + Copy {
    move || {
        if reorder.pending.get() {
            "Salvataggio dell'ordine…"
        } else if reorder.dirty.get() {
            "Salva le modifiche prima di cambiare l'ordine delle regole."
        } else {
            "Cambia l'ordine con le frecce o trascinando una regola: si salva subito."
        }
    }
}

/// Attributo `draggable` di una riga: trascinabile solo senza modifiche da
/// salvare.
pub fn row_draggable(reorder: Reorder) -> impl Fn() -> &'static str + Copy {
    move || if reorder.dirty.get() { "false" } else { "true" }
}

/// «Sposta su» e «Sposta giù» della riga `id`: il primo manca alla prima
/// riga, il secondo all'ultima; disattivati con modifiche da salvare.
#[component]
pub fn MoveButtons(id: usize, reorder: Reorder) -> impl IntoView {
    let position = move || {
        reorder
            .ids
            .with(|ids| ids.iter().position(|other| *other == id))
    };
    let last = move || reorder.ids.with(Vec::len).saturating_sub(1);
    let blocked = move || reorder.dirty.get() || reorder.pending.get();
    let shift = move |up: bool| {
        if let Some(index) = position()
            && let Some(order) = reorder.ids.with_untracked(|ids| moved(ids, index, up))
        {
            reorder.run.run(order);
        }
    };
    view! {
        <span class="flex items-center">
            <Show when=move || position().is_some_and(|index| index > 0)>
                <Button
                    variant=ButtonVariant::Ghost
                    size=ButtonSize::IconSm
                    attr:r#type="button"
                    attr:aria-label="Sposta su"
                    attr:title="Sposta su"
                    attr:disabled=blocked
                    on:click=move |_| shift(true)
                >
                    <ArrowUp />
                </Button>
            </Show>
            <Show when=move || position().is_some_and(|index| index < last())>
                <Button
                    variant=ButtonVariant::Ghost
                    size=ButtonSize::IconSm
                    attr:r#type="button"
                    attr:aria-label="Sposta giù"
                    attr:title="Sposta giù"
                    attr:disabled=blocked
                    on:click=move |_| shift(false)
                >
                    <ArrowDown />
                </Button>
            </Show>
        </span>
    }
    .into_any()
}

/// Avviso dei riferimenti spariti: orari (la regola si salta) e trunk (si
/// tolgono dal gruppo).
#[component]
pub fn MissingReferences(schedules: Vec<String>, trunks: Vec<String>) -> impl IntoView {
    let mut lines = Vec::new();
    if !schedules.is_empty() {
        lines.push(format!(
            "{} {}: le regole che lo citano vengono saltate.",
            if schedules.len() == 1 {
                "Questo orario non esiste più:"
            } else {
                "Questi orari non esistono più:"
            },
            schedules.join(", ")
        ));
    }
    if !trunks.is_empty() {
        lines.push(format!(
            "{} {}: viene tolto dai gruppi, e una regola rimasta senza trunk viene saltata.",
            if trunks.len() == 1 {
                "Questo trunk non esiste più:"
            } else {
                "Questi trunk non esistono più:"
            },
            trunks.join(", ")
        ));
    }
    (!lines.is_empty()).then(|| {
        let items = lines
            .into_iter()
            .map(|line| view! { <li>{line}</li> })
            .collect_view();
        view! {
            <ul data-name="MissingReferences" class="flex flex-col gap-1 text-sm text-amber-700 dark:text-amber-400">
                {items}
            </ul>
        }
    })
}

/// La regola in uscita cita un orario sparito, oppure tutti i suoi trunk
/// sono spariti: la generazione la salta.
pub fn outbound_rule_dangling(
    rule: &OutboundRule,
    schedules: &[String],
    trunks: &[String],
) -> bool {
    rule.conditions
        .schedule
        .as_ref()
        .is_some_and(|schedule| schedules.contains(schedule))
        || rule.group.trunks.iter().all(|trunk| trunks.contains(trunk))
}

/// Frase di una regola con l'avviso se cita un riferimento sparito.
pub fn flagged(sentence: String, missing: bool) -> String {
    if missing {
        format!("{sentence} — riferimento inesistente: regola saltata")
    } else {
        sentence
    }
}

/// Scelte di un orario: `(valore, etichetta)`, con `none` in testa (vuoto)
/// se c'è, e l'orario attuale segnato "(non esiste)" se non esiste più.
pub fn schedule_choices(
    schedules: &[String],
    current: &str,
    none: Option<&str>,
) -> Vec<(String, String)> {
    let mut choices = Vec::new();
    if let Some(none) = none {
        choices.push((String::new(), none.to_string()));
    }
    if !current.is_empty() && !schedules.iter().any(|name| name == current) {
        choices.push((current.to_string(), format!("{current} (non esiste)")));
    }
    choices.extend(schedules.iter().map(|name| (name.clone(), name.clone())));
    choices
}

/// `SelectNative` con le scelte `(valore, etichetta)` e il segnale del
/// valore scelto.
#[component]
pub fn ChoiceSelect(
    #[prop(into)] id: String,
    choices: Vec<(String, String)>,
    value: RwSignal<String>,
) -> impl IntoView {
    let current = value.get_untracked();
    let options = choices
        .into_iter()
        .map(|(option, label)| {
            let selected = option == current;
            view! { <option value=option selected=selected>{label}</option> }
        })
        .collect_view();
    let shown = RwSignal::new(current);
    let change = Callback::new(move |event: leptos::ev::Event| {
        let chosen = event_target_value(&event);
        value.set(chosen.clone());
        shown.set(chosen);
    });
    view! {
        <SelectNative id=id value=shown.read_only() on_change=change>
            {options}
        </SelectNative>
    }
    .into_any()
}

/// Editor di un gruppo di trunk: i trunk in ordine (su, giù, togli), uno da
/// aggiungere fra quelli del tenant e la strategia. Senza l'elenco dei trunk
/// (`Trunks: Elenco` mancante) i nomi si scrivono separati da virgole.
/// `group` segue le modifiche; `id` distingue i campi di più gruppi nella
/// pagina.
#[component]
pub fn TrunkGroupEditor(
    #[prop(into)] id: String,
    group: RwSignal<TrunkGroup>,
    trunks: Option<Vec<TrunkOption>>,
) -> impl IntoView {
    let strategy_id = format!("{id}-strategy");
    let strategy = RwSignal::new(group.get_untracked().strategy.value().to_string());
    Effect::new(move |_| {
        if let Some(chosen) = TrunkStrategy::from_value(&strategy.get()) {
            group.update(|group| group.strategy = chosen);
        }
    });
    let strategy_choices: Vec<(String, String)> = TrunkStrategy::ALL
        .into_iter()
        .map(|choice| {
            (
                choice.value().to_string(),
                strategy_label(choice).to_string(),
            )
        })
        .collect();
    let strategy_hint = move || {
        TrunkStrategy::from_value(&strategy.get())
            .map(strategy_description)
            .unwrap_or_default()
    };
    let list = match trunks {
        None => {
            let text = RwSignal::new(group.get_untracked().trunks.join(", "));
            Effect::new(move |_| {
                let names = parse_names(&text.get());
                group.update(|group| group.trunks = names);
            });
            let text_id = format!("{id}-trunks");
            view! {
                <Field class="gap-1.5">
                    <FieldLabel html_for=text_id.clone()>"Trunk, in ordine"</FieldLabel>
                    <Input id=text_id autocomplete="off" placeholder="sede_a, sede_b" bind_value=text attr:value=text.get_untracked() />
                    <FieldDescription class="text-xs">
                        "Non hai accesso all'elenco dei trunk: scrivi i nomi separati da virgole."
                    </FieldDescription>
                </Field>
            }
            .into_any()
        }
        Some(options) => {
            view! { <TrunkPicker id=id.clone() group=group options=options /> }.into_any()
        }
    };
    view! {
        <div data-name="TrunkGroupEditor" class="flex flex-col gap-3">
            {list}
            <Field class="gap-1.5">
                <FieldLabel html_for=strategy_id.clone()>"Strategia"</FieldLabel>
                <ChoiceSelect id=strategy_id choices=strategy_choices value=strategy />
                <FieldDescription class="text-xs">{strategy_hint}</FieldDescription>
            </Field>
        </div>
    }
    .into_any()
}

/// Trunk scelti in ordine con i pulsanti per spostarli o toglierli, più la
/// scelta di uno da aggiungere.
#[component]
fn TrunkPicker(
    id: String,
    group: RwSignal<TrunkGroup>,
    options: Vec<TrunkOption>,
) -> impl IntoView {
    let options = StoredValue::new(options);
    let label_of = move |name: &str| {
        options.with_value(|options| {
            options
                .iter()
                .find(|option| option.name == name)
                .map_or_else(|| format!("{name} (non esiste)"), TrunkOption::label)
        })
    };
    let shift = move |index: usize, up: bool| {
        group.update(|group| {
            let other = if up {
                index.checked_sub(1)
            } else {
                Some(index + 1).filter(|next| *next < group.trunks.len())
            };
            if let Some(other) = other {
                group.trunks.swap(index, other);
            }
        });
    };
    let chosen = move || {
        group.with(|current| {
            current
                .trunks
                .iter()
                .enumerate()
                .map(|(index, name)| {
                    let last = index + 1 == current.trunks.len();
                    let label = label_of(name);
                    let remove_name = name.clone();
                    view! {
                        <li class="flex items-center justify-between gap-2 rounded-md border px-2 py-1">
                            <span class="w-0 flex-1 truncate text-sm">
                                <span class="text-muted-foreground">{format!("{}. ", index + 1)}</span>
                                <span class="font-mono">{label}</span>
                            </span>
                            <span class="flex shrink-0 items-center">
                                <Button
                                    variant=ButtonVariant::Ghost
                                    size=ButtonSize::Icon
                                    attr:r#type="button"
                                    attr:aria-label="Sposta il trunk su"
                                    attr:disabled=index == 0
                                    on:click=move |_| shift(index, true)
                                >
                                    <ArrowUp />
                                </Button>
                                <Button
                                    variant=ButtonVariant::Ghost
                                    size=ButtonSize::Icon
                                    attr:r#type="button"
                                    attr:aria-label="Sposta il trunk giù"
                                    attr:disabled=last
                                    on:click=move |_| shift(index, false)
                                >
                                    <ArrowDown />
                                </Button>
                                <Button
                                    variant=ButtonVariant::Ghost
                                    size=ButtonSize::Icon
                                    attr:r#type="button"
                                    attr:aria-label="Togli dal gruppo"
                                    on:click=move |_| {
                                        let name = remove_name.clone();
                                        group.update(|group| group.trunks.retain(|trunk| *trunk != name));
                                    }
                                >
                                    <X />
                                </Button>
                            </span>
                        </li>
                    }
                })
                .collect_view()
        })
    };
    let empty = move || group.with(|group| group.trunks.is_empty());
    let addable = move || {
        let used = group.with(|group| group.trunks.clone());
        options.with_value(|options| {
            options
                .iter()
                .filter(|option| !used.contains(&option.name))
                .map(|option| (option.name.clone(), option.label()))
                .collect::<Vec<_>>()
        })
    };
    let to_add = RwSignal::new(String::new());
    let add_id = format!("{id}-add");
    let add = move |_| {
        let name = to_add.get_untracked();
        let name = if name.is_empty() {
            addable()
                .first()
                .map(|(name, _)| name.clone())
                .unwrap_or_default()
        } else {
            name
        };
        if !name.is_empty() {
            group.update(|group| {
                if !group.trunks.contains(&name) {
                    group.trunks.push(name);
                }
            });
            to_add.set(String::new());
        }
    };
    view! {
        <div class="flex flex-col gap-2">
            <span class="text-sm font-medium">"Trunk, in ordine"</span>
            <Show when=empty>
                <p class="text-sm text-muted-foreground">"Nessun trunk: aggiungine almeno uno."</p>
            </Show>
            <ol class="flex flex-col gap-1">{chosen}</ol>
            {move || {
                let choices = addable();
                let add_id = add_id.clone();
                // La scelta mostrata è quella che «Aggiungi» aggiunge.
                if !choices.iter().any(|(name, _)| *name == to_add.get_untracked())
                    && let Some((first, _)) = choices.first()
                {
                    to_add.set(first.clone());
                }
                (!choices.is_empty())
                    .then(move || {
                        view! {
                            <div class="flex items-end gap-2">
                                <Field class="min-w-0 flex-1 gap-1.5">
                                    <FieldLabel html_for=add_id.clone()>"Trunk da aggiungere"</FieldLabel>
                                    <ChoiceSelect id=add_id choices=choices value=to_add />
                                </Field>
                                <Button variant=ButtonVariant::Outline size=ButtonSize::Sm attr:r#type="button" on:click=add>
                                    <Plus />
                                    "Aggiungi"
                                </Button>
                            </div>
                        }
                    })
            }}
        </div>
    }
    .into_any()
}

/// Gruppo in sola lettura: "a, b (in ordine)".
#[component]
pub fn GroupText(group: TrunkGroup) -> impl IntoView {
    view! { <span class="font-mono">{group_text(&group.trunks, group.strategy)}</span> }
}

/// Regole di una rotta dall'esito di `inbound_route_rules` /
/// `outbound_route_rules`: una rotta sparita nel frattempo è l'errore
/// «non esiste».
pub fn rules_outcome<T>(outcome: Result<Option<T>, ManageError>) -> Option<Result<T, ManageError>> {
    Some(outcome.and_then(|rules| rules.ok_or_else(|| ManageError::general(NOT_FOUND))))
}

/// Nomi degli orari da proporre nelle regole; `None` se non si leggono
/// (l'editor non compare, le regole restano in sola lettura).
pub fn schedule_names(outcome: Result<Vec<ScheduleRow>, ManageError>) -> Option<Vec<String>> {
    outcome
        .ok()
        .map(|rows| rows.into_iter().map(|row| row.name).collect())
}
