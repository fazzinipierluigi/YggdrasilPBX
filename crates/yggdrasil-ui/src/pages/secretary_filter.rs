//! Filtro segretaria nella pagina dell'interno, accanto al follow-me:
//! attivo/non attivo (come *47 dal telefono), segretarie, strategia,
//! numeri e interni che passano, uscita se nessuno risponde.

use crate::call_apps::{
    DestinationContext, FILTER_DEFAULT_RING, FILTER_DESCRIPTION, FILTER_EXITS,
    FILTER_PASS_EXTENSIONS_DESCRIPTION, FILTER_PASS_NUMBERS_DESCRIPTION,
    FILTER_PASS_NUMBERS_HIDDEN, FILTER_SECRETARIES_DESCRIPTION, FILTER_STRATEGIES,
    QUEUE_AGENTS_TEXT_HINT, filter_exit_label, filter_form_errors, filter_strategy_label,
};
use crate::components::ui::badge::{Badge, BadgeVariant};
use crate::components::ui::button::{Button, ButtonSize, ButtonVariant};
use crate::pages::destination::{ChoiceField, DestinationEditor, NumberInput, TextInput};
use crate::pages::ivrs::destination_summary;
use crate::pages::manage::{
    ErrorAlert, FORM_GRID, SectionCard, SuccessNotice, field_error, use_hydrated,
};
use crate::pages::queues::{MEMBER_MISSING, NumberPicker, PickerTexts};
use crate::server::{
    DestinationChoices, DestinationType, ManageError, MemberOption, RuleDestination,
    SecretaryFilterClear, SecretaryFilterForm, SecretaryFilterSave, SecretaryFilterSetActive,
    SecretaryFilterView,
};
use icons::{Plus, Trash2};
use leptos::form::ActionForm;
use leptos::prelude::*;

/// Dati della scheda, letti dalla pagina dell'interno.
#[derive(Debug, Clone)]
pub struct SecretaryFilterData {
    pub view: Result<SecretaryFilterView, ManageError>,
    /// Scelte del modulo (le stesse del follow-me): `Some` solo con
    /// `Extensions: Scrittura`.
    pub choices: Option<Result<DestinationChoices, ManageError>>,
    /// Esito dall'URL dopo il salvataggio.
    pub notice: Option<&'static str>,
}

/// Campi del modulo con l'errore accanto.
const FIELDS: &[&str] = &[
    "secretaries",
    "ring_seconds",
    "pass_numbers",
    "pass_extensions",
    "no_answer",
];

const SECRETARIES_TEXTS: PickerTexts = PickerTexts {
    legend: "Segretarie",
    description: FILTER_SECRETARIES_DESCRIPTION,
    search: "Cerca fra gli interni",
    empty: "Non ci sono altri interni: ",
    empty_link: "crea prima gli interni",
    empty_section: "extensions",
    missing: MEMBER_MISSING,
    none: "Nessuna segretaria scelta",
    one: "1 segretaria scelta",
    many: "segretarie scelte",
};

const PASS_EXTENSIONS_TEXTS: PickerTexts = PickerTexts {
    legend: "Interni che passano",
    description: FILTER_PASS_EXTENSIONS_DESCRIPTION,
    search: "Cerca fra gli interni",
    empty: "Non ci sono altri interni: ",
    empty_link: "crea prima gli interni",
    empty_section: "extensions",
    missing: MEMBER_MISSING,
    none: "Nessun interno",
    one: "1 interno",
    many: "interni",
};

/// Scheda del filtro segretaria.
#[component]
pub fn SecretaryFilterCard(
    data: SecretaryFilterData,
    tenant: String,
    number: String,
) -> impl IntoView {
    let notice = data.notice;
    let body = match (data.view, data.choices) {
        (Ok(view), Some(Ok(choices))) => {
            view! { <SecretaryFilterEditor data=view choices=choices tenant=tenant number=number /> }
                .into_any()
        }
        (Ok(view), None) => view! { <SecretaryFilterRead data=view /> }.into_any(),
        (Err(error), _) | (_, Some(Err(error))) => {
            view! { <ErrorAlert error=error tenant=tenant /> }.into_any()
        }
    };
    view! {
        <div data-name="SecretaryFilterCard" id="filtro-segretaria" class="scroll-mt-16">
            <SectionCard title="Filtro segretaria" description=FILTER_DESCRIPTION>
                <div class="flex flex-col gap-4">
                    {notice.map(|message| view! { <SuccessNotice message=message /> })}
                    {body}
                </div>
            </SectionCard>
        </div>
    }
    .into_any()
}

fn state_badge(active: bool) -> impl IntoView {
    let (variant, text) = if active {
        (BadgeVariant::Default, "Attivo")
    } else {
        (BadgeVariant::Secondary, "Non attivo")
    };
    view! { <span data-name="SecretaryFilterState"><Badge variant=variant>{text}</Badge></span> }
}

/// Numeri che passano censurati: si leggono, non si scrivono.
fn masked_numbers(numbers: &[String]) -> impl IntoView + use<> {
    let empty = numbers.is_empty();
    let items = numbers
        .iter()
        .cloned()
        .map(|number| view! { <li><Badge variant=BadgeVariant::Secondary class="font-mono font-normal">{number}</Badge></li> })
        .collect_view();
    view! {
        <div class="flex flex-col gap-2" data-name="PassNumbersMasked">
            <span class="text-sm font-medium">"Numeri che passano"</span>
            {if empty {
                view! { <p class="text-sm text-muted-foreground">"Nessun numero."</p> }.into_any()
            } else {
                view! { <ul class="flex flex-wrap gap-1.5">{items}</ul> }.into_any()
            }}
            <p class="text-xs text-muted-foreground">{FILTER_PASS_NUMBERS_HIDDEN}</p>
        </div>
    }
}

fn exit_summary(form: &SecretaryFilterForm) -> String {
    if form.no_answer == "destination" {
        destination_summary(&form.destination)
    } else {
        filter_exit_label(&form.no_answer).to_string()
    }
}

fn or_none(values: &[String]) -> String {
    if values.is_empty() {
        "Nessuno".to_string()
    } else {
        values.join(", ")
    }
}

#[component]
fn SecretaryFilterRead(data: SecretaryFilterView) -> impl IntoView {
    let Some(form) = data.form else {
        return view! { <p class="text-sm text-muted-foreground">"Nessun filtro segretaria configurato."</p> }.into_any();
    };
    let numbers = if data.numbers_visible {
        view! { <p>{format!("Numeri che passano: {}", or_none(&form.pass_numbers))}</p> }.into_any()
    } else {
        masked_numbers(&form.pass_numbers).into_any()
    };
    view! {
        <div class="flex flex-col gap-2 text-sm">
            <div>{state_badge(data.active)}</div>
            <p>{format!("Segretarie: {}", form.secretaries.join(", "))}</p>
            <p>{format!("{} · {} secondi", filter_strategy_label(&form.strategy), form.ring_seconds)}</p>
            <p>{format!("Interni che passano: {}", or_none(&form.pass_extensions))}</p>
            {numbers}
            <p>{format!("Se nessuno risponde: {}", exit_summary(&form))}</p>
        </div>
    }
    .into_any()
}

#[derive(Clone, Copy)]
struct PassRow {
    id: usize,
    value: RwSignal<String>,
}

fn label_options(values: &[&str], label: fn(&str) -> &'static str) -> Vec<(String, String)> {
    values
        .iter()
        .map(|value| ((*value).to_string(), label(value).to_string()))
        .collect()
}

/// Valori separati da virgole (per chi non vede l'elenco degli interni).
fn split_list(text: &str) -> Vec<String> {
    text.split(',')
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .collect()
}

#[component]
fn SecretaryFilterEditor(
    data: SecretaryFilterView,
    choices: DestinationChoices,
    tenant: String,
    number: String,
) -> impl IntoView {
    let save = ServerAction::<SecretaryFilterSave>::new();
    let clear = ServerAction::<SecretaryFilterClear>::new();
    let activate = ServerAction::<SecretaryFilterSetActive>::new();
    let hydrated = use_hydrated();
    let configured = data.form.is_some();
    let numbers_visible = data.numbers_visible;
    let active = RwSignal::new(data.active);
    Effect::new(move |_| {
        if matches!(activate.value().get(), Some(Ok(()))) {
            active.update(|on| *on = !*on);
        }
    });
    let error = Signal::derive(move || {
        save.value()
            .get()
            .and_then(Result::err)
            .or_else(|| activate.value().get().and_then(Result::err))
            .or_else(|| clear.value().get().and_then(Result::err))
    });
    let form = data.form.clone().unwrap_or(SecretaryFilterForm {
        secretaries: Vec::new(),
        strategy: "ring_all".to_string(),
        ring_seconds: FILTER_DEFAULT_RING,
        pass_numbers: Vec::new(),
        pass_extensions: Vec::new(),
        no_answer: "ring_target".to_string(),
        destination: RuleDestination::new(DestinationType::Extension, ""),
    });
    // L'interno filtrato non è fra le scelte: non può essere segretaria di
    // sé stesso, e passa comunque.
    let others: Option<Vec<MemberOption>> = choices.extensions.as_ref().map(|list| {
        list.iter()
            .filter(|option| option.number != number)
            .map(|option| MemberOption {
                number: option.number.clone(),
                display_name: option.display_name.clone(),
            })
            .collect()
    });
    let typed = others.is_none();
    let choices = StoredValue::new(choices);
    let secretaries = RwSignal::new(form.secretaries.clone());
    let secretaries_text = RwSignal::new(form.secretaries.join(", "));
    let pass_extensions = RwSignal::new(form.pass_extensions.clone());
    let pass_extensions_text = RwSignal::new(form.pass_extensions.join(", "));
    let strategy = RwSignal::new(form.strategy.clone());
    let ring = RwSignal::new(form.ring_seconds.to_string());
    let no_answer = RwSignal::new(form.no_answer.clone());
    let destination = RwSignal::new(form.destination.clone());
    let next = StoredValue::new(form.pass_numbers.len());
    let rows = RwSignal::new(
        form.pass_numbers
            .iter()
            .enumerate()
            .map(|(id, value)| PassRow {
                id,
                value: RwSignal::new(value.clone()),
            })
            .collect::<Vec<_>>(),
    );
    let chosen_secretaries = move || {
        if typed {
            secretaries_text.with(|text| split_list(text))
        } else {
            secretaries.get()
        }
    };
    let chosen_pass_extensions = move || {
        if typed {
            pass_extensions_text.with(|text| split_list(text))
        } else {
            pass_extensions.get()
        }
    };
    let ring_n = move || ring.get().trim().parse::<u32>().unwrap_or(0);
    let at = move |field: &'static str| {
        Signal::derive(move || {
            field_error(error.get(), field).or_else(|| {
                filter_form_errors(chosen_secretaries().len(), ring_n())
                    .into_iter()
                    .find(|(name, _)| *name == field)
                    // Una scelta ancora vuota non è un errore da mostrare: lo dice
                    // il server al salvataggio.
                    .filter(|_| {
                        hydrated.get()
                            && !(field == "secretaries" && chosen_secretaries().is_empty())
                    })
                    .map(|(_, message)| message.to_string())
            })
        })
    };
    let payload = move || {
        serde_json::to_string(&SecretaryFilterForm {
            secretaries: chosen_secretaries(),
            strategy: strategy.get(),
            ring_seconds: ring_n(),
            pass_numbers: rows.with(|rows| {
                rows.iter()
                    .map(|row| row.value.get().trim().to_string())
                    .filter(|value| !value.is_empty())
                    .collect()
            }),
            pass_extensions: chosen_pass_extensions(),
            no_answer: no_answer.get(),
            destination: destination.get(),
        })
        .unwrap_or_default()
    };
    let initial = serde_json::to_string(&form).unwrap_or_default();
    let add = move |_| {
        let id = next.get_value();
        next.set_value(id + 1);
        rows.update(|rows| {
            rows.push(PassRow {
                id,
                value: RwSignal::new(String::new()),
            })
        });
    };
    let (activate_tenant, activate_number) = (tenant.clone(), number.clone());
    let (clear_tenant, clear_number) = (tenant.clone(), number.clone());
    let alert_tenant = tenant.clone();
    let toggle_active = move || {
        let on = active.get();
        let (tenant, number) = (activate_tenant.clone(), activate_number.clone());
        configured.then(move || view! {
            <ActionForm action=activate>
                <input type="hidden" name="tenant" value=tenant />
                <input type="hidden" name="number" value=number />
                <input type="hidden" name="active" value=(!on).to_string() />
                <Button variant=ButtonVariant::Outline size=ButtonSize::Sm attr:r#type="submit" attr:disabled=move || !hydrated.get() || activate.pending().get()>
                    {if on { "Disattiva" } else { "Attiva" }}
                </Button>
            </ActionForm>
        })
    };
    let remove_all = move || {
        let (tenant, number) = (clear_tenant.clone(), clear_number.clone());
        configured.then(move || view! {
            <ActionForm action=clear>
                <input type="hidden" name="tenant" value=tenant />
                <input type="hidden" name="number" value=number />
                <Button variant=ButtonVariant::Ghost size=ButtonSize::Sm attr:r#type="submit" attr:disabled=move || !hydrated.get() || clear.pending().get()>
                    "Togli il filtro"
                </Button>
            </ActionForm>
        })
    };
    let general = move || {
        error.get().filter(|error| {
            error
                .field
                .as_deref()
                .is_none_or(|field| !FIELDS.contains(&field))
        })
    };
    let secretaries_message = at("secretaries");
    let ring_message = at("ring_seconds");
    let (secretaries_field, pass_extensions_field) = match others {
        Some(others) => (
            view! {
                <NumberPicker options=others.clone() selected=secretaries tenant=tenant.clone() id_prefix="filter-secretary"
                    texts=SECRETARIES_TEXTS data_name="SecretariesPicker" message=secretaries_message />
            }
            .into_any(),
            view! {
                <NumberPicker options=others selected=pass_extensions tenant=tenant.clone() id_prefix="filter-pass-extension"
                    texts=PASS_EXTENSIONS_TEXTS data_name="PassExtensionsPicker"
                    message=Signal::derive(move || field_error(error.get(), "pass_extensions")) />
            }
            .into_any(),
        ),
        None => (
            view! {
                <TextInput id="field-filter-secretaries" label="Segretarie" value=secretaries_text placeholder="101, 102"
                    hint=QUEUE_AGENTS_TEXT_HINT message=secretaries_message />
            }
            .into_any(),
            view! {
                <TextInput id="field-filter-pass-extensions" label="Interni che passano" value=pass_extensions_text placeholder="103"
                    hint=QUEUE_AGENTS_TEXT_HINT message=Signal::derive(move || field_error(error.get(), "pass_extensions")) />
            }
            .into_any(),
        ),
    };
    let pass_numbers_field = if numbers_visible {
        view! {
            <div class="flex flex-col gap-2" data-name="PassNumbers">
                <span class="text-sm font-medium">"Numeri che passano"</span>
                <p class="text-xs text-muted-foreground">{FILTER_PASS_NUMBERS_DESCRIPTION}</p>
                <For each=move || rows.get() key=|row| row.id let:row>
                    <PassNumberRow row=row rows=rows />
                </For>
                {move || field_error(error.get(), "pass_numbers").map(|text| view! { <p class="text-sm text-destructive">{text}</p> })}
                <div>
                    <Button variant=ButtonVariant::Outline size=ButtonSize::Sm attr:r#type="button" on:click=add>
                        <Plus />
                        "Aggiungi numero"
                    </Button>
                </div>
            </div>
        }
        .into_any()
    } else {
        masked_numbers(&form.pass_numbers).into_any()
    };
    view! {
        <div class="flex flex-col gap-4">
            <div class="flex flex-wrap items-center gap-2">
                {move || state_badge(active.get())}
                {toggle_active}
                {remove_all}
            </div>
            {move || general().map(|error| view! { <ErrorAlert error=error tenant=alert_tenant.clone() /> })}
            <ActionForm action=save>
                <input type="hidden" name="tenant" value=tenant.clone() />
                <input type="hidden" name="number" value=number.clone() />
                <input type="hidden" name="payload" value=initial prop:value=payload />
                <div class="flex flex-col gap-4">
                    {secretaries_field}
                    <div class=FORM_GRID>
                        <ChoiceField id="field-filter-strategy" label="Strategia" value=strategy
                            options=label_options(&FILTER_STRATEGIES, filter_strategy_label) />
                        <div class="flex flex-col gap-1">
                            <NumberInput id="field-filter-ring" label="Squillo di ogni segretaria (secondi)" value=ring min="5" max="120" />
                            {move || ring_message.get().map(|text| view! { <p class="text-sm text-destructive">{text}</p> })}
                        </div>
                        <ChoiceField id="field-filter-no-answer" label="Se nessuna segretaria risponde" value=no_answer
                            options=label_options(&FILTER_EXITS, filter_exit_label)
                            message=Signal::derive(move || field_error(error.get(), "no_answer")) />
                    </div>
                    <Show when=move || no_answer.get() == "destination">
                        <DestinationEditor id="field-filter-destination" label="Destinazione" context=DestinationContext::SecretaryFilter value=destination choices=choices />
                    </Show>
                    {pass_extensions_field}
                    {pass_numbers_field}
                    <div>
                        <Button size=ButtonSize::Sm attr:r#type="submit" attr:disabled=move || !hydrated.get() || save.pending().get()>
                            "Salva filtro"
                        </Button>
                    </div>
                </div>
            </ActionForm>
        </div>
    }
    .into_any()
}

#[component]
fn PassNumberRow(row: PassRow, rows: RwSignal<Vec<PassRow>>) -> impl IntoView {
    let id = row.id;
    let remove = move |_| rows.update(|rows| rows.retain(|other| other.id != id));
    view! {
        <div class="grid items-end gap-3 sm:grid-cols-[minmax(0,1fr)_auto]" data-name="PassNumberRow">
            <TextInput id=format!("filter-pass-{id}") label="Numero o pattern" value=row.value placeholder="0212345678" />
            <Button variant=ButtonVariant::Ghost size=ButtonSize::Sm attr:r#type="button" on:click=remove>
                <Trash2 />
                "Rimuovi"
            </Button>
        </div>
    }
}
