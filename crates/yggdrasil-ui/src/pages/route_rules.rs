//! Parti comuni delle regole delle rotte: l'elenco ordinato che si
//! riordina trascinando (`drag_and_drop` del registro rust-ui), l'avviso dei
//! riferimenti spariti e l'editor di un gruppo di trunk (trunk in ordine e
//! strategia). Le schede delle rotte in entrata e in uscita stanno in
//! [`crate::pages::inbound_rules`] e [`crate::pages::outbound_rules`].
//!
//! Il trascinamento sposta gli elementi nel DOM (lo fa il componente del
//! registro): l'elenco si disegna una volta sola e, al rilascio, l'ordine
//! si legge dagli attributi `data-key`. Le regole intere nel nuovo ordine
//! vanno alla funzione di riordino, che a riordino riuscito ricarica la
//! pagina.

use crate::components::ui::button::{Button, ButtonSize, ButtonVariant};
use crate::components::ui::drag_and_drop::{Draggable, DraggableItem, DraggableZone};
use crate::components::ui::field::{Field, FieldDescription, FieldLabel};
use crate::components::ui::input::Input;
use crate::components::ui::select_native::SelectNative;
use crate::routing::{group_text, parse_names, strategy_description, strategy_label};
use crate::server::{ManageError, NOT_FOUND, ScheduleRow, TrunkGroup, TrunkOption, TrunkStrategy};
use icons::{ArrowDown, ArrowUp, Plus, X};
use leptos::prelude::*;

/// Ordine degli elementi trascinabili dentro la zona su cui è arrivato
/// l'evento: i loro `data-key` (gli indici delle regole come le ha
/// disegnate la pagina).
fn dropped_order(event: &leptos::ev::DragEvent) -> Option<Vec<usize>> {
    use wasm_bindgen::JsCast;
    let zone = event
        .current_target()?
        .dyn_into::<web_sys::Element>()
        .ok()?;
    let items = zone.query_selector_all("[data-name=DraggableItem]").ok()?;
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

/// Elenco delle regole che si riordina trascinando: una frase per regola;
/// rilasciata una regola in un posto nuovo, `on_reorder` riceve gli indici
/// nel nuovo ordine.
#[component]
pub fn RuleOrderList(
    sentences: Vec<String>,
    on_reorder: Callback<Vec<usize>>,
    #[prop(into)] pending: Signal<bool>,
) -> impl IntoView {
    let len = sentences.len();
    let items = sentences
        .into_iter()
        .enumerate()
        .map(|(index, text)| view! { <DraggableItem text=text attr:data-key=index.to_string() /> })
        .collect_view();
    let dropped = move |event: leptos::ev::DragEvent| {
        if let Some(order) = dropped_order(&event)
            && is_new_order(&order, len)
        {
            on_reorder.run(order);
        }
    };
    view! {
        <div data-name="RuleOrderList" class="flex flex-col gap-2">
            <p class="text-xs text-muted-foreground">
                {move || {
                    if pending.get() {
                        "Salvataggio dell'ordine…"
                    } else {
                        "Trascina una regola per cambiarne la posizione: vince la prima che corrisponde. L'ordine si salva al rilascio."
                    }
                }}
            </p>
            <Draggable class="max-w-none gap-0">
                <div on:dragend=dropped>
                    <DraggableZone class="mt-0 flex flex-col gap-2 rounded-md bg-transparent p-0">
                        {items}
                    </DraggableZone>
                </div>
            </Draggable>
        </div>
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
                                    attr:aria-label="Sposta su"
                                    attr:disabled=index == 0
                                    on:click=move |_| shift(index, true)
                                >
                                    <ArrowUp />
                                </Button>
                                <Button
                                    variant=ButtonVariant::Ghost
                                    size=ButtonSize::Icon
                                    attr:r#type="button"
                                    attr:aria-label="Sposta giù"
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
