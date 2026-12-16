//! Pagine delle code del tenant: elenco con ricerca e ordinamento; modulo
//! con la strategia (e la sua descrizione) e i membri scelti dagli interni
//! con una multi-selezione con ricerca; eliminazione con conferma.

use crate::components::ui::badge::{Badge, BadgeVariant};
use crate::components::ui::button::{Button, ButtonSize, ButtonVariant};
use crate::components::ui::card::{Card, CardSize};
use crate::components::ui::checkbox::Checkbox;
use crate::components::ui::collapsible::{Collapsible, CollapsibleContent, CollapsibleTrigger};
use crate::components::ui::dialog::use_dialog_trigger_id;
use crate::components::ui::field::{
    Field, FieldDescription, FieldError, FieldLabel, FieldLegend, FieldLegendVariant,
};
use crate::components::ui::input::{Input, InputType};
use crate::components::ui::select_native::SelectNative;
use crate::pages::calls::CALLS_POLL_SECONDS;
use crate::pages::manage::{
    DeleteCard, DetailItem, EditPageHeader, EmptyState, ErrorAlert, FORM_GRID, GridColumn,
    ListGrid, Loading, NewButton, NoScriptNotice, ReadOnlyField, RowEditButton, SearchBox,
    SectionCard, Sort, SortColumn, SuccessNotice, TextField, clear_search_href, compare_numbers,
    count_label, field_error, general_error, grid_sort, matches_search, notice_identifier,
    polled_from_every, shown_label, use_hydrated,
};
use crate::pages::queue_apps::{QueueAppData, QueueAppSection};
use crate::pages::record_option::{RecordKind, RecordOptionCard};
use crate::pages::{PageHeader, TenantShell, path_param};
use crate::server::{
    AccessLevel, ManageError, MemberOption, QueueCreate, QueueDelete, QueueDetail, QueueMember,
    QueueRow, QueueUpdate, QueueUsage, Strategy, current_permissions, join_members, queue_app_get,
    queue_app_options, queue_blockers, queue_get, queue_live, queue_member_options, queues_list,
};
use icons::{ChevronRight, ListOrdered, X};
use leptos::form::ActionForm;
use leptos::prelude::*;
use leptos_router::hooks::use_query_map;
use std::sync::Arc;
use std::time::Duration;
/// Campi del modulo di una coda.
const FIELDS: &[&str] = &["number", "display_name", "strategy", "members"];

pub const NUMBER_HINT: &str = "Il numero da comporre (o da usare come destinazione di una rotta in entrata) per raggiungere la coda, per esempio 500: lettere, cifre e _, al massimo 64 caratteri, e diverso da new. Non si potrà cambiare.";
pub const NAME_HINT: &str = "Un nome per riconoscerla, per esempio Assistenza.";

/// Membri mostrati per esteso in una riga dell'elenco; oltre, "…".
const MEMBERS_PREVIEW: usize = 5;

/// Righe da mostrare: quelle che corrispondono alla ricerca (numero, nome,
/// strategia, numeri dei membri), nell'ordine scelto.
pub fn visible_queues(rows: &[QueueRow], query: &str, sort: Sort) -> Vec<QueueRow> {
    let mut visible: Vec<QueueRow> = rows
        .iter()
        .filter(|row| {
            let members = row.members.join(" ");
            matches_search(
                query,
                &[
                    &row.number,
                    &row.display_name,
                    row.strategy.label(),
                    &members,
                ],
            )
        })
        .cloned()
        .collect();
    visible
        .sort_by(|a, b| sort.compare((&a.number, &a.display_name), (&b.number, &b.display_name)));
    visible
}

/// Membro che non è (più) un interno del tenant.
pub const MEMBER_MISSING: &str = "interno inesistente";
/// Nome di un membro che l'utente non vede (senza `Extensions: Elenco`).
pub const MEMBER_NAME_HIDDEN: &str = "nome non visibile";

/// Nome di un membro nel dettaglio della coda.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MemberName {
    Name(String),
    /// L'interno non esiste (più).
    Missing,
    /// I nomi non sono visibili all'utente.
    Hidden,
}

impl MemberName {
    pub fn of(member: &QueueMember, names_visible: bool) -> Self {
        match (names_visible, &member.display_name) {
            (true, Some(name)) => Self::Name(name.clone()),
            (true, None) => Self::Missing,
            (false, _) => Self::Hidden,
        }
    }

    /// Testo mostrato.
    pub fn text(&self) -> &str {
        match self {
            Self::Name(name) => name,
            Self::Missing => MEMBER_MISSING,
            Self::Hidden => MEMBER_NAME_HIDDEN,
        }
    }
}

/// Membri del dettaglio nell'ordine dei numeri ([`compare_numbers`]).
pub fn sorted_members(members: &[QueueMember]) -> Vec<QueueMember> {
    let mut members = members.to_vec();
    members.sort_by(|a, b| compare_numbers(&a.number, &b.number));
    members
}

/// Anteprima dei membri in elenco: "3 interni: 100, 101, 102".
pub fn members_preview(members: &[String]) -> String {
    if members.is_empty() {
        return "Nessun membro".to_string();
    }
    let mut shown: Vec<&str> = members
        .iter()
        .take(MEMBERS_PREVIEW)
        .map(String::as_str)
        .collect();
    if members.len() > MEMBERS_PREVIEW {
        shown.push("…");
    }
    format!(
        "{}: {}",
        count_label(members.len(), "interno", "interni"),
        shown.join(", ")
    )
}

/// Id del modulo di una coda (il pulsante "Salva" dell'intestazione lo
/// invia da fuori).
const FORM: &str = "queue-form";

/// Elenco (`Queues: Elenco`).
#[component]
pub fn QueuesPage() -> impl IntoView {
    let tenant = path_param("tenant");
    let can_write = current_permissions().queues >= AccessLevel::Scrittura;
    let query = use_query_map().read_untracked();
    let search = RwSignal::new(query.get("q").unwrap_or_default());
    let sort = RwSignal::new(Sort::from_query(query.get("ordine").as_deref()));
    let deleted = notice_identifier(query.get("eliminata"));
    // Le code cambiano solo per mano degli utenti: nessun aggiornamento
    // periodico.
    let data = OnceResource::new(queues_list(tenant.clone()));
    let new_href = format!("/{tenant}/admin/queues/new");
    let actions = can_write
        .then(|| view! { <NewButton href=new_href.clone() label="Nuova coda" /> }.into_any());
    let grid_tenant = tenant;
    view! {
        <TenantShell>
            <div class="flex flex-col gap-3">
                <PageHeader
                    title="Code"
                    description="Una coda distribuisce le chiamate fra più interni secondo una strategia, per esempio facendoli squillare tutti insieme."
                    actions=actions
                />
                {deleted.map(|number| view! { <SuccessNotice message=format!("Coda {number} eliminata.") /> })}
                <Transition fallback=Loading>
                    {move || {
                        let tenant = grid_tenant.clone();
                        let new_href = new_href.clone();
                        data
                            .get()
                            .map(|outcome| match outcome {
                                Ok(rows) => {
                                    view! {
                                        <QueueGrid
                                            rows=rows
                                            search=search
                                            sort=sort
                                            tenant=tenant
                                            new_href=new_href
                                            can_write=can_write
                                        />
                                    }
                                        .into_any()
                                }
                                Err(error) => view! { <ErrorAlert error=error tenant=tenant /> }.into_any(),
                            })
                    }}
                </Transition>
            </div>
        </TenantShell>
    }
    .into_any()
}

/// Griglia delle code (o lo stato vuoto con "Nuova coda").
#[component]
pub fn QueueGrid(
    rows: Vec<QueueRow>,
    search: RwSignal<String>,
    sort: RwSignal<Sort>,
    tenant: String,
    new_href: String,
    can_write: bool,
) -> impl IntoView {
    let total = rows.len();
    if total == 0 {
        let action =
            can_write.then(|| view! { <NewButton href=new_href label="Nuova coda" /> }.into_any());
        let description = if can_write {
            "Crea la prima coda e scegli quali interni ne fanno parte."
        } else {
            "Non ci sono ancora code. Chiedi a un amministratore di crearle."
        };
        return view! {
            <EmptyState
                title="Nessuna coda"
                description=description
                icon=view! { <ListOrdered /> }.into_any()
                action=action
            />
        }
        .into_any();
    }
    let can_read = current_permissions().queues >= AccessLevel::Lettura;
    let all = StoredValue::new(rows);
    let rows = Signal::derive(move || {
        all.with_value(|rows| visible_queues(rows, &search.get(), sort.get()))
    });
    let shown = move || shown_label(rows.with(Vec::len), total, "coda", "code");
    let columns = vec![
        GridColumn::new("number", "Numero", 140)
            .primary()
            .pinned()
            .sortable(grid_sort(sort, search, SortColumn::Number))
            .class("font-mono"),
        GridColumn::new("name", "Nome", 200)
            .hideable()
            .sortable(grid_sort(sort, search, SortColumn::Name)),
        GridColumn::new("strategy", "Strategia", 160).hideable(),
        GridColumn::new("members", "Membri", 260)
            .grow()
            .hideable()
            .class("text-muted-foreground"),
    ];
    let cell = Arc::new(|row: &QueueRow, column: &'static str| match column {
        "number" => row.number.clone().into_any(),
        "name" => row.display_name.clone().into_any(),
        "strategy" => {
            view! { <span title=row.strategy.description()>{row.strategy.label()}</span> }
                .into_any()
        }
        _ => members_preview(&row.members).into_any(),
    });
    let detail = move |row: &QueueRow| format!("/{tenant}/admin/queues/{}", row.number);
    let row_href = {
        let detail = detail.clone();
        Arc::new(move |row: &QueueRow| can_read.then(|| detail(row)))
    };
    let toolbar = move || {
        view! {
            <SearchBox search=search sort=sort placeholder="Cerca per numero, nome, strategia o membro" />
            <span data-name="ListCount" class="text-sm text-muted-foreground">{shown}</span>
        }
    };
    let empty = move || {
        let query = search.get();
        view! {
            <div class="flex flex-col items-start gap-2">
                <span>{format!("Nessuna coda corrisponde a «{}».", query.trim())}</span>
                <a
                    href=clear_search_href(sort.get())
                    class="font-medium text-foreground underline underline-offset-4"
                    on:click=move |event| {
                        event.prevent_default();
                        search.set(String::new());
                    }
                >
                    "Cancella la ricerca"
                </a>
            </div>
        }
    };
    let row_key = Arc::new(|row: &QueueRow| row.number.clone());
    if can_read {
        let actions =
            Arc::new(move |row: &QueueRow| view! { <RowEditButton href=detail(row) /> }.into_any());
        view! {
            <ListGrid
                label="Code"
                columns=columns
                rows=rows
                row_key=row_key
                cell=cell
                row_href=row_href
                actions=actions
                toolbar=toolbar
                empty=empty
            />
        }
        .into_any()
    } else {
        view! {
            <ListGrid
                label="Code"
                columns=columns
                rows=rows
                row_key=row_key
                cell=cell
                row_href=row_href
                toolbar=toolbar
                empty=empty
            />
        }
        .into_any()
    }
}

/// Valori iniziali del modulo di una coda.
#[derive(Debug, Clone, PartialEq, Eq)]
struct QueueValues {
    number: String,
    display_name: String,
    strategy: Strategy,
    members: Vec<String>,
}

/// Campi del modulo di una coda (comuni a creazione e modifica): numero e
/// nome affiancati, la strategia, i membri a tutta larghezza. In modifica il
/// numero è di sola lettura e viaggia in un campo nascosto.
#[component]
fn QueueFields(
    values: QueueValues,
    options: Vec<MemberOption>,
    editing: bool,
    tenant: String,
    error: Signal<Option<ManageError>>,
) -> impl IntoView {
    let number = if editing {
        view! {
            <input type="hidden" name="number" value=values.number.clone() />
            <ReadOnlyField
                label="Numero"
                value=values.number.clone()
                hint="Il numero non si può cambiare: per un numero diverso crea una nuova coda."
            />
        }
        .into_any()
    } else {
        view! {
            <TextField
                name="number"
                label="Numero"
                required=true
                autofocus=true
                pattern="[A-Za-z0-9_]{1,64}"
                maxlength=64
                placeholder="500"
                hint=NUMBER_HINT
                error=error
            />
        }
        .into_any()
    };
    view! {
        {number}
        <TextField
            name="display_name"
            label="Nome"
            value=values.display_name
            placeholder="Assistenza"
            hint=NAME_HINT
            error=error
        />
        <StrategyField initial=values.strategy error=error />
        <div class="md:col-span-2">
            <MembersPicker options=options initial=values.members tenant=tenant error=error />
        </div>
    }
    .into_any()
}

/// Strategia: `SelectNative` con la descrizione della scelta corrente sotto
/// e il confronto di tutte a richiesta (`Collapsible`).
#[component]
fn StrategyField(initial: Strategy, error: Signal<Option<ManageError>>) -> impl IntoView {
    let strategy = RwSignal::new(initial);
    let value = RwSignal::new(initial.value().to_string());
    let message = move || field_error(error.get(), "strategy");
    let invalid = move || if message().is_some() { "true" } else { "false" };
    let options = Strategy::ALL
        .into_iter()
        .map(|choice| {
            view! {
                <option value=choice.value() selected=choice == initial>
                    {choice.label()}
                </option>
            }
        })
        .collect_view();
    let all = Strategy::ALL
        .into_iter()
        .map(|choice| {
            view! {
                <li>
                    <span class="font-medium text-foreground">{choice.label()}</span>
                    ": "
                    {choice.description()}
                </li>
            }
        })
        .collect_view();
    let change = Callback::new(move |event: leptos::ev::Event| {
        let chosen = event_target_value(&event);
        if let Some(choice) = Strategy::from_value(&chosen) {
            strategy.set(choice);
        }
        value.set(chosen);
    });
    view! {
        <Field class="gap-2" attr:data-invalid=invalid>
            <FieldLabel html_for="field-strategy">"Strategia"</FieldLabel>
            <SelectNative id="field-strategy" name="strategy" value=value.read_only() on_change=change>
                {options}
            </SelectNative>
            <FieldDescription class="text-xs">{move || strategy.get().description()}</FieldDescription>
            <Collapsible class="text-xs text-muted-foreground">
                <CollapsibleTrigger class="inline-flex items-center gap-1 underline-offset-4 hover:underline data-[state=open]:[&_svg]:rotate-90 [&_svg]:size-3 [&_svg]:transition-transform">
                    <ChevronRight />
                    "Confronta le strategie"
                </CollapsibleTrigger>
                <CollapsibleContent>
                    <ul class="mt-2 flex list-disc flex-col gap-1 pl-5">{all}</ul>
                </CollapsibleContent>
            </Collapsible>
            {move || message().map(|message| view! { <FieldError>{message}</FieldError> })}
        </Field>
    }
    .into_any()
}

/// Membri: interni scelti con le `Checkbox` del registro, con ricerca,
/// "Seleziona i visibili", "Deseleziona tutti" e gli scelti come `Badge`
/// (anche quelli che non esistono più, da togliere). Il valore viaggia nel
/// campo nascosto `members` (numeri separati da virgole).
#[component]
fn MembersPicker(
    options: Vec<MemberOption>,
    initial: Vec<String>,
    tenant: String,
    error: Signal<Option<ManageError>>,
) -> impl IntoView {
    let selected = RwSignal::new(initial);
    view! {
        <NumberPicker
            options=options
            selected=selected
            tenant=tenant
            id_prefix="member"
            texts=QUEUE_MEMBERS_TEXTS
            hidden_name="members"
            message=Signal::derive(move || field_error(error.get(), "members"))
        />
    }
}

/// Testi di un [`NumberPicker`].
#[derive(Debug, Clone, Copy)]
pub struct PickerTexts {
    pub legend: &'static str,
    pub description: &'static str,
    /// Segnaposto (ed etichetta) della ricerca.
    pub search: &'static str,
    /// Nessuna scelta: il testo e il collegamento alla sezione `empty_section`
    /// del tenant per crearne.
    pub empty: &'static str,
    pub empty_link: &'static str,
    pub empty_section: &'static str,
    /// Un valore scelto che non è più fra le scelte.
    pub missing: &'static str,
    /// Conteggio: nessuno, uno, molti (`{n} …`).
    pub none: &'static str,
    pub one: &'static str,
    pub many: &'static str,
}

const QUEUE_MEMBERS_TEXTS: PickerTexts = PickerTexts {
    legend: "Membri",
    description: "Gli interni che ricevono le chiamate della coda. Si può salvare una coda senza membri e aggiungerli dopo.",
    search: "Cerca fra gli interni",
    empty: "Non ci sono interni da aggiungere: ",
    empty_link: "crea prima gli interni",
    empty_section: "extensions",
    missing: MEMBER_MISSING,
    none: "Nessun membro scelto",
    one: "1 membro scelto",
    many: "membri scelti",
};

/// Scelta multipla fra numeri o nomi (`MemberOption`) con le `Checkbox` del
/// registro, la ricerca e gli scelti come `Badge`, nell'ordine della scelta.
/// `id_prefix` distingue le caselle di più scelte nella stessa pagina; con
/// `hidden_name` il valore viaggia anche in un campo nascosto (separato da
/// virgole), altrimenti solo in `selected`.
#[component]
pub fn NumberPicker(
    options: Vec<MemberOption>,
    selected: RwSignal<Vec<String>>,
    tenant: String,
    id_prefix: &'static str,
    texts: PickerTexts,
    #[prop(optional)] hidden_name: Option<&'static str>,
    #[prop(optional, into)] message: Signal<Option<String>>,
    #[prop(default = "MembersPicker")] data_name: &'static str,
) -> impl IntoView {
    let initial_value = selected.with_untracked(|members| join_members(members));
    let filter = RwSignal::new(String::new());
    let options = StoredValue::new(options);
    let toggle = move |number: String, on: bool| {
        selected.update(|members| {
            members.retain(|member| *member != number);
            if on {
                members.push(number);
            }
        });
    };
    let name_of = move |number: &str| {
        options.with_value(|options| {
            options
                .iter()
                .find(|option| option.number == number)
                .map(|option| option.display_name.clone())
        })
    };
    let chips = move || {
        selected
            .get()
            .into_iter()
            .map(|number| {
                let name = name_of(&number);
                let missing = name.is_none();
                let text = match name {
                    Some(name) if !name.is_empty() => format!("{number} · {name}"),
                    Some(_) => number.clone(),
                    None => format!("{number} · {}", texts.missing),
                };
                let remove = number.clone();
                let (variant, class) = if missing {
                    (
                        BadgeVariant::Outline,
                        "gap-1 py-0 pr-0.5 font-normal border-destructive/50 text-destructive",
                    )
                } else {
                    (BadgeVariant::Secondary, "gap-1 py-0 pr-0.5 font-normal")
                };
                view! {
                    <li data-name="SelectedMember">
                        <Badge variant=variant class=class>
                            <span>{text}</span>
                            <Button
                                variant=ButtonVariant::Ghost
                                size=ButtonSize::IconXs
                                class="size-5"
                                attr:r#type="button"
                                attr:aria-label=format!("Togli {number}")
                                on:click=move |_| toggle(remove.clone(), false)
                            >
                                <X />
                            </Button>
                        </Badge>
                    </li>
                }
            })
            .collect_view()
    };
    let visible = move |option: &MemberOption| {
        matches_search(&filter.get(), &[&option.number, &option.display_name])
    };
    let list = options.with_value(|options| {
        options
            .iter()
            .map(|option| {
                let id = format!("{id_prefix}-{}", option.number);
                let label_id = id.clone();
                let number = option.number.clone();
                let checked_number = option.number.clone();
                let shown = option.clone();
                let label = format!("{} {}", option.number, option.display_name);
                view! {
                    <li class:hidden=move || !visible(&shown)>
                        <label for=label_id class="flex cursor-pointer items-center gap-2 rounded-md px-2 py-1 hover:bg-accent">
                            <Checkbox
                                attr:id=id
                                aria_label=label
                                checked=Signal::derive(move || selected.with(|members| members.contains(&checked_number)))
                                on_checked_change=Callback::new(move |on: bool| toggle(number.clone(), on))
                            />
                            <span class="font-mono text-sm">{option.number.clone()}</span>
                            <span class="truncate text-sm text-muted-foreground">{option.display_name.clone()}</span>
                        </label>
                    </li>
                }
            })
            .collect_view()
    });
    let has_options = options.with_value(|options| !options.is_empty());
    let select_visible = move |_| {
        let numbers: Vec<String> = options.with_value(|options| {
            options
                .iter()
                .filter(|option| visible(option))
                .map(|option| option.number.clone())
                .collect()
        });
        selected.update(|members| {
            for number in numbers {
                if !members.contains(&number) {
                    members.push(number);
                }
            }
        });
    };
    let count = move || {
        let count = selected.with(Vec::len);
        match count {
            0 => texts.none.to_string(),
            1 => texts.one.to_string(),
            count => format!("{count} {}", texts.many),
        }
    };
    let empty_href = format!("/{tenant}/admin/{}", texts.empty_section);
    let hidden = hidden_name.map(|name| {
        view! {
            <input type="hidden"
                name=name
                value=initial_value
                prop:value=move || selected.with(|members| join_members(members))
            />
        }
    });
    view! {
        <fieldset class="flex min-w-0 flex-col gap-2" data-name=data_name>
            <FieldLegend variant=FieldLegendVariant::Label class="mb-0">{texts.legend}</FieldLegend>
            {hidden}
            <FieldDescription class="text-xs">{texts.description}</FieldDescription>
            <div class="flex flex-wrap items-center gap-2">
                <span class="text-sm" data-name="MembersCount">{count}</span>
                <ul class="flex flex-wrap gap-1.5">{chips}</ul>
            </div>
            {if has_options {
                view! {
                    <Card size=CardSize::Sm class="gap-2 rounded-md p-2 shadow-none">
                        <div class="flex flex-wrap items-center gap-2">
                            <div class="min-w-48 flex-1">
                                <Input
                                    r#type=InputType::Search
                                    placeholder=texts.search
                                    autocomplete="off"
                                    bind_value=filter
                                    attr:aria-label=texts.search
                                />
                            </div>
                            <Button variant=ButtonVariant::Outline size=ButtonSize::Sm attr:r#type="button" on:click=select_visible>
                                "Seleziona i visibili"
                            </Button>
                            <Button
                                variant=ButtonVariant::Ghost
                                size=ButtonSize::Sm
                                attr:r#type="button"
                                on:click=move |_| selected.set(Vec::new())
                            >
                                "Deseleziona tutti"
                            </Button>
                        </div>
                        <ul class="grid max-h-64 overflow-auto sm:grid-cols-2 xl:grid-cols-3">{list}</ul>
                    </Card>
                }
                    .into_any()
            } else {
                view! {
                    <p class="text-sm text-muted-foreground">
                        {texts.empty}
                        <a class="underline underline-offset-4" href=empty_href rel="external">
                            {texts.empty_link}
                        </a>
                        "."
                    </p>
                }
                    .into_any()
            }}
            {move || message.get().map(|message| view! { <FieldError>{message}</FieldError> })}
        </fieldset>
    }
    .into_any()
}

/// Creazione (`Queues: Scrittura`); riuscita, porta al dettaglio.
#[component]
pub fn QueueNewPage() -> impl IntoView {
    let tenant = path_param("tenant");
    let options = OnceResource::new(queue_member_options(tenant.clone()));
    view! {
        <TenantShell>
            <div class="flex flex-col gap-3">
                <Suspense fallback=Loading>
                    {move || {
                        let tenant = tenant.clone();
                        Suspend::new(async move {
                            match options.await {
                                Ok(options) => view! { <QueueNewForm options=options tenant=tenant /> }.into_any(),
                                Err(error) => {
                                    view! {
                                        <PageHeader title="Nuova coda" />
                                        <ErrorAlert error=error tenant=tenant />
                                    }
                                        .into_any()
                                }
                            }
                        })
                    }}
                </Suspense>
            </div>
        </TenantShell>
    }
    .into_any()
}

/// Pagina "Nuova coda": intestazione con Salva e Annulla e il modulo.
#[component]
pub fn QueueNewForm(options: Vec<MemberOption>, tenant: String) -> impl IntoView {
    let create = ServerAction::<QueueCreate>::new();
    let hydrated = use_hydrated();
    let error = Signal::derive(move || create.value().get().and_then(Result::err));
    let list_href = format!("/{tenant}/admin/queues");
    let alert_tenant = tenant.clone();
    let values = QueueValues {
        number: String::new(),
        display_name: String::new(),
        strategy: Strategy::RingAll,
        members: Vec::new(),
    };
    view! {
        <EditPageHeader
            title="Nuova coda"
            form=FORM
            cancel_href=list_href
            pending=create.pending()
            disabled=Signal::derive(move || !hydrated.get())
        />
        <NoScriptNotice />
        <ActionForm action=create attr:id=FORM>
            <SectionCard title="Dati della coda">
                <div class=FORM_GRID>
                    <input type="hidden" name="tenant" value=tenant.clone() />
                    {move || {
                        general_error(error.get(), FIELDS)
                            .map(|error| {
                                view! {
                                    <div class="md:col-span-2">
                                        <ErrorAlert error=error tenant=alert_tenant.clone() />
                                    </div>
                                }
                            })
                    }}
                    <QueueFields values=values options=options editing=false tenant=tenant error=error />
                </div>
            </SectionCard>
        </ActionForm>
    }
    .into_any()
}

/// Dettaglio e modifica (`Queues: Lettura`; modifica ed eliminazione
/// richiedono `Scrittura`).
#[component]
pub fn QueueDetailPage() -> impl IntoView {
    let tenant = path_param("tenant");
    let number = path_param("number");
    let can_write = current_permissions().queues >= AccessLevel::Scrittura;
    let created = use_query_map().read_untracked().get("creata").is_some();
    let title = format!("Coda {number}");
    let detail = {
        let (tenant, number) = (tenant.clone(), number.clone());
        OnceResource::new(queue_get(tenant, number))
    };
    let blockers = can_write.then(|| {
        let (tenant, number) = (tenant.clone(), number.clone());
        OnceResource::new(queue_blockers(tenant, number))
    });
    let options = can_write.then(|| OnceResource::new(queue_member_options(tenant.clone())));
    let app_form = {
        let (tenant, number) = (tenant.clone(), number.clone());
        OnceResource::new(queue_app_get(tenant, number))
    };
    // Vista dal vivo: la prima lettura arriva con la pagina e la `Suspend`
    // aspetta solo quella. L'aggiornamento periodico non va atteso lì: ogni
    // giro rifarebbe tutta la pagina (scorrimento in cima, modifiche perse).
    let app_live_first = {
        let (tenant, number) = (tenant.clone(), number.clone());
        OnceResource::new(queue_live(tenant, number))
    };
    let app_live = {
        let (tenant, number) = (tenant.clone(), number.clone());
        polled_from_every(
            move |round| {
                let (tenant, number) = (tenant.clone(), number.clone());
                async move {
                    if round == 0 {
                        app_live_first.await
                    } else {
                        queue_live(tenant, number).await
                    }
                }
            },
            Duration::from_secs(CALLS_POLL_SECONDS),
        )
    };
    let app_choices = can_write.then(|| OnceResource::new(queue_app_options(tenant.clone())));
    view! {
        <TenantShell>
            <div class="flex flex-col gap-3">
                <Suspense fallback=Loading>
                    {move || {
                        let tenant = tenant.clone();
                        let number = number.clone();
                        let title = title.clone();
                        Suspend::new(async move {
                            let detail = detail.await;
                            let blockers = match blockers {
                                Some(blockers) => Some(blockers.await),
                                None => None,
                            };
                            let options = match options {
                                Some(options) => Some(options.await),
                                None => None,
                            };
                            let apps = QueueAppData {
                                form: app_form.await,
                                choices: match app_choices {
                                    Some(choices) => Some(choices.await),
                                    None => None,
                                },
                                live: app_live_first.await,
                                can_write,
                                poll: app_live,
                            };
                            match detail {
                                Ok(Some(detail)) => {
                                    view! {
                                        <QueueEditor
                                            detail=detail
                                            blockers=blockers
                                            options=options
                                            tenant=tenant
                                            created=created
                                            apps=apps
                                        />
                                    }
                                        .into_any()
                                }
                                Ok(None) => {
                                    view! {
                                        <PageHeader title=title />
                                        <EmptyState
                                            title="Coda inesistente"
                                            description=format!(
                                                "La coda {number} non esiste: potrebbe essere stata eliminata.",
                                            )
                                        />
                                    }
                                        .into_any()
                                }
                                Err(error) => {
                                    view! {
                                        <PageHeader title=title />
                                        <ErrorAlert error=error tenant=tenant />
                                    }
                                        .into_any()
                                }
                            }
                        })
                    }}
                </Suspense>
            </div>
        </TenantShell>
    }
    .into_any()
}

/// Pagina di una coda esistente: con `Scrittura` (e gli interni da
/// scegliere) "Modifica coda …" con Salva e Annulla in alto e
/// l'eliminazione in fondo; altrimenti la coda in sola lettura.
#[component]
pub fn QueueEditor(
    detail: QueueDetail,
    blockers: Option<Result<QueueUsage, ManageError>>,
    /// Interni per il modulo: `Some` solo con `Scrittura`.
    options: Option<Result<Vec<MemberOption>, ManageError>>,
    tenant: String,
    /// Appena creata (`?creata`): l'avviso.
    #[prop(optional)]
    created: bool,
    /// Impostazioni complete e vista dal vivo.
    #[prop(optional)]
    apps: Option<QueueAppData>,
) -> impl IntoView {
    let number = detail.number.clone();
    let notice = move || created.then(|| view! { <SuccessNotice message="Coda creata." /> });
    let options = match options {
        Some(Ok(options)) => options,
        other => {
            let error = other.and_then(Result::err);
            return view! {
                <PageHeader title=format!("Coda {number}") description=detail.display_name.clone() />
                {notice()}
                {error.map(|error| view! { <ErrorAlert error=error tenant=tenant.clone() /> })}
                <QueueReadCard detail=detail tenant=tenant.clone() />
                {apps.map(|data| view! { <QueueAppSection data=data tenant=tenant.clone() number=number.clone() /> })}
                <RecordOptionCard kind=RecordKind::Queue tenant=tenant name=number can_write=false />
            }
            .into_any();
        }
    };
    let update = ServerAction::<QueueUpdate>::new();
    let hydrated = use_hydrated();
    let pending = update.pending();
    let error = Signal::derive(move || update.value().get().and_then(Result::err));
    let saved = move || !pending.get() && matches!(update.value().get(), Some(Ok(())));
    let alert_tenant = tenant.clone();
    let list_href = format!("/{tenant}/admin/queues");
    let (fields_tenant, delete_tenant) = (tenant.clone(), tenant.clone());
    let values = QueueValues {
        number: detail.number.clone(),
        display_name: detail.display_name.clone(),
        strategy: detail.strategy,
        members: detail
            .members
            .iter()
            .map(|member| member.number.clone())
            .collect(),
    };
    view! {
        <EditPageHeader
            title=format!("Modifica coda {number}")
            subtitle=Signal::stored(detail.display_name)
            form=FORM
            cancel_href=list_href
            pending=pending
            disabled=Signal::derive(move || !hydrated.get())
        />
        {notice()}
        <ActionForm action=update attr:id=FORM>
            <SectionCard title="Dati della coda" description="Le modifiche valgono dalla prossima chiamata.">
                <div class=FORM_GRID>
                    <input type="hidden" name="tenant" value=tenant.clone() />
                    {move || {
                        saved()
                            .then(|| {
                                view! {
                                    <div class="md:col-span-2">
                                        <SuccessNotice message="Modifiche salvate." />
                                    </div>
                                }
                            })
                    }}
                    {move || {
                        general_error(error.get(), FIELDS)
                            .map(|error| {
                                view! {
                                    <div class="md:col-span-2">
                                        <ErrorAlert error=error tenant=alert_tenant.clone() />
                                    </div>
                                }
                            })
                    }}
                    <QueueFields values=values options=options editing=true tenant=fields_tenant error=error />
                </div>
            </SectionCard>
            <NoScriptNotice />
        </ActionForm>
        {apps.map(|data| view! { <QueueAppSection data=data tenant=delete_tenant.clone() number=number.clone() /> })}
        <RecordOptionCard kind=RecordKind::Queue tenant=delete_tenant.clone() name=number.clone() can_write=true />
        <QueueDeleteCard number=number tenant=delete_tenant blockers=blockers />
    }
    .into_any()
}

/// Coda in sola lettura.
#[component]
fn QueueReadCard(detail: QueueDetail, tenant: String) -> impl IntoView {
    let names_visible = detail.names_visible;
    // Il nome si vede con `Extensions: Elenco`; il dettaglio dell'interno
    // richiede `Lettura` (altrimenti "Accesso negato").
    let link_members = current_permissions().extensions >= AccessLevel::Lettura;
    let members = sorted_members(&detail.members);
    let members_view = if members.is_empty() {
        view! { <span class="text-muted-foreground">"Nessun membro"</span> }.into_any()
    } else {
        let items = members
            .into_iter()
            .map(|member| {
                let href = format!("/{tenant}/admin/extensions/{}", member.number);
                let name = match MemberName::of(&member, names_visible) {
                    MemberName::Name(name) => view! { <span class="text-muted-foreground">{name}</span> }.into_any(),
                    MemberName::Missing => view! { <span class="text-destructive">{MEMBER_MISSING}</span> }.into_any(),
                    MemberName::Hidden => view! { <span class="text-muted-foreground italic">{MEMBER_NAME_HIDDEN}</span> }.into_any(),
                };
                // Senza `Extensions: Lettura` il collegamento porterebbe a
                // "Accesso negato".
                if !link_members {
                    return view! {
                        <li class="flex gap-2">
                            <span class="font-mono">{member.number}</span>
                            {name}
                        </li>
                    }
                    .into_any();
                }
                view! {
                    <li class="flex gap-2">
                        <a class="font-mono underline-offset-4 hover:underline" href=href rel="external">
                            {member.number}
                        </a>
                        {name}
                    </li>
                }
                .into_any()
            })
            .collect_view();
        view! { <ul class="flex flex-col gap-1" data-name="QueueMembers">{items}</ul> }.into_any()
    };
    view! {
        <SectionCard title="Dati della coda">
            <dl class="grid gap-3 sm:grid-cols-2 xl:grid-cols-4">
                <DetailItem label="Numero">
                    <span class="font-mono">{detail.number}</span>
                </DetailItem>
                <DetailItem label="Nome">{detail.display_name}</DetailItem>
                <DetailItem label="Strategia">
                    <span class="font-medium">{detail.strategy.label()}</span>
                    <span class="block text-xs text-muted-foreground">{detail.strategy.description()}</span>
                </DetailItem>
                <DetailItem label="Membri">{members_view}</DetailItem>
            </dl>
        </SectionCard>
    }
    .into_any()
}

/// Conseguenze dell'eliminazione di una coda.
pub const DELETE_DESCRIPTION: &str =
    "Chi compone il numero della coda non raggiungerà più nessuno; gli interni membri restano.";

/// Eliminazione con conferma ed elenco delle rotte che la bloccano.
#[component]
fn QueueDeleteCard(
    number: String,
    tenant: String,
    blockers: Option<Result<QueueUsage, ManageError>>,
) -> impl IntoView {
    let delete = ServerAction::<QueueDelete>::new();
    let hydrated = use_hydrated();
    let pending = delete.pending();
    let error = Signal::derive(move || delete.value().get().and_then(Result::err));
    let blockers = blockers.and_then(Result::ok).unwrap_or_default();
    let link_routes = current_permissions().routes >= AccessLevel::Lettura;
    let confirm = {
        let (tenant, number) = (tenant.clone(), number.clone());
        move || {
            view! {
                <ActionForm action=delete>
                    <input type="hidden" name="tenant" value=tenant />
                    <input type="hidden" name="number" value=number />
                    <Button
                        variant=ButtonVariant::Destructive
                        attr:r#type="submit"
                        attr:data-dialog-close=use_dialog_trigger_id()
                        attr:disabled=move || !hydrated.get() || pending.get()
                    >
                        "Elimina coda"
                    </Button>
                </ActionForm>
            }
        }
    };
    view! {
        <DeleteCard
            title="Elimina coda"
            description=DELETE_DESCRIPTION
            question=format!("Eliminare la coda {number}?")
            blockers=blockers.routes
            hidden_blockers=blockers.hidden_routes
            other_blockers=blockers.apps
            hidden_others=blockers.hidden_apps
            link_routes=link_routes
            tenant=tenant
            subject="la coda"
            confirm=confirm
            error=error
        />
    }
    .into_any()
}
