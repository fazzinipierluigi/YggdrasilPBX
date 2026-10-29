//! Pagine delle code del tenant: elenco con ricerca e ordinamento; modulo
//! con la strategia (e la sua descrizione) e i membri scelti dagli interni
//! con una multi-selezione con ricerca; eliminazione con conferma.

use crate::components::ui::button::{Button, ButtonSize, ButtonVariant};
use crate::components::ui::card::{Card, CardContent, CardDescription, CardHeader, CardTitle};
use crate::components::ui::dialog::use_dialog_trigger_id;
use crate::components::ui::input::{Input, InputType};
use crate::components::ui::label::Label;
use crate::components::ui::table::{
    Table, TableBody, TableCell, TableHead, TableHeader, TableRow, TableWrapper,
};
use crate::pages::manage::{
    BackLink, DeleteCard, DetailItem, EmptyState, ErrorAlert, Loading, NATIVE_CHECKBOX_CLASS,
    NATIVE_SELECT_CLASS, NoScriptNotice, ReadOnlyField, SearchBox, Sort, SortColumn, SortHeader,
    SuccessNotice, TextField, aria_sort, clear_search_href, compare_numbers, count_label,
    detail_link, field_error, general_error, matches_search, notice_identifier, shown_label,
    use_hydrated,
};
use crate::pages::{PageHeader, TenantShell, path_param};
use crate::server::{
    AccessLevel, ManageError, MemberOption, QueueCreate, QueueDelete, QueueDetail, QueueMember,
    QueueRow, QueueUpdate, QueueUsage, Strategy, current_permissions, join_members, queue_blockers,
    queue_get, queue_member_options, queues_list,
};
use leptos::form::ActionForm;
use leptos::prelude::*;
use leptos_router::hooks::use_query_map;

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
    let data = {
        let tenant = tenant.clone();
        Resource::new(|| (), move |_| queues_list(tenant.clone()))
    };
    let new_href = format!("/{tenant}/admin/queues/new");
    let actions = can_write.then(|| {
        view! {
            <Button href=new_href.clone() attr:rel="external">
                "Nuova coda"
            </Button>
        }
        .into_any()
    });
    let table_tenant = tenant.clone();
    view! {
        <TenantShell>
            <div class="flex flex-col gap-6">
                <PageHeader title="Code" actions=actions />
                <p class="max-w-prose text-sm text-muted-foreground">
                    "Una coda distribuisce le chiamate fra più interni secondo una strategia, per esempio facendoli squillare tutti insieme."
                </p>
                {deleted.map(|number| view! { <SuccessNotice message=format!("Coda {number} eliminata.") /> })}
                <SearchBox search=search sort=sort placeholder="Cerca per numero, nome, strategia o membro" />
                <Transition fallback=Loading>
                    {move || {
                        let tenant = table_tenant.clone();
                        let new_href = new_href.clone();
                        data
                            .get()
                            .map(|outcome| match outcome {
                                Ok(rows) => {
                                    view! {
                                        <QueueTable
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

/// Tabella delle code (o lo stato vuoto).
#[component]
fn QueueTable(
    rows: Vec<QueueRow>,
    search: RwSignal<String>,
    sort: RwSignal<Sort>,
    tenant: String,
    new_href: String,
    can_write: bool,
) -> impl IntoView {
    let total = rows.len();
    if total == 0 {
        let action = can_write.then(|| {
            view! {
                <Button href=new_href attr:rel="external">
                    "Nuova coda"
                </Button>
            }
            .into_any()
        });
        let description = if can_write {
            "Crea la prima coda e scegli quali interni ne fanno parte."
        } else {
            "Non ci sono ancora code. Chiedi a un amministratore di crearle."
        };
        return view! { <EmptyState title="Nessuna coda" description=description action=action /> }
            .into_any();
    }
    let can_read = current_permissions().queues >= AccessLevel::Lettura;
    let rows = StoredValue::new(rows);
    let visible = move || rows.with_value(|rows| visible_queues(rows, &search.get(), sort.get()));
    let shown = move || shown_label(visible().len(), total, "coda", "code");
    let body = move || {
        let visible = visible();
        if visible.is_empty() {
            let query = search.get();
            return view! {
                <TableRow>
                    <TableCell attr:colspan="4">
                        <div class="flex flex-col items-start gap-2 text-sm text-muted-foreground">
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
                    </TableCell>
                </TableRow>
            }
            .into_any();
        }
        visible
            .into_iter()
            .map(|row| {
                let href = format!("/{tenant}/admin/queues/{}", row.number);
                let number_attr = row.number.clone();
                view! {
                    <TableRow attr:data-number=number_attr>
                        <TableCell class="font-mono font-medium">
                            {detail_link(can_read, href, row.number.clone())}
                        </TableCell>
                        <TableCell>{row.display_name.clone()}</TableCell>
                        <TableCell>
                            <span title=row.strategy.description()>{row.strategy.label()}</span>
                        </TableCell>
                        <TableCell class="text-muted-foreground">{members_preview(&row.members)}</TableCell>
                    </TableRow>
                }
            })
            .collect_view()
            .into_any()
    };
    view! {
        <div class="flex flex-col gap-3">
            <span data-name="ListCount" class="text-sm text-muted-foreground">
                {shown}
            </span>
            <TableWrapper class="max-h-none">
                <Table>
                    <TableHeader>
                        <TableRow>
                            <TableHead attr:aria-sort=aria_sort(sort, SortColumn::Number)>
                                <SortHeader label="Numero" column=SortColumn::Number sort=sort search=search />
                            </TableHead>
                            <TableHead attr:aria-sort=aria_sort(sort, SortColumn::Name)>
                                <SortHeader label="Nome" column=SortColumn::Name sort=sort search=search />
                            </TableHead>
                            <TableHead>"Strategia"</TableHead>
                            <TableHead>"Membri"</TableHead>
                        </TableRow>
                    </TableHeader>
                    <TableBody>{body}</TableBody>
                </Table>
            </TableWrapper>
        </div>
    }
    .into_any()
}

/// Valori iniziali del modulo di una coda.
#[derive(Debug, Clone, PartialEq, Eq)]
struct QueueValues {
    number: String,
    display_name: String,
    strategy: Strategy,
    members: Vec<String>,
}

/// Campi del modulo di una coda (comuni a creazione e modifica): in
/// modifica il numero è di sola lettura e viaggia in un campo nascosto.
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
        <MembersPicker options=options initial=values.members tenant=tenant error=error />
    }
    .into_any()
}

/// Strategia: `<select>` nativo con la descrizione della scelta corrente
/// sotto e il confronto di tutte a richiesta.
#[component]
fn StrategyField(initial: Strategy, error: Signal<Option<ManageError>>) -> impl IntoView {
    let strategy = RwSignal::new(initial);
    let message = move || field_error(error.get(), "strategy");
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
                    <span class="font-medium">{choice.label()}</span>
                    ": "
                    {choice.description()}
                </li>
            }
        })
        .collect_view();
    view! {
        <div class="flex flex-col gap-2">
            <Label html_for="field-strategy">"Strategia"</Label>
            <select
                id="field-strategy"
                name="strategy"
                class=NATIVE_SELECT_CLASS
                aria-describedby="field-strategy-hint"
                on:change=move |event| {
                    if let Some(choice) = Strategy::from_value(&event_target_value(&event)) {
                        strategy.set(choice);
                    }
                }
            >
                {options}
            </select>
            <p id="field-strategy-hint" data-name="StrategyDescription" class="text-xs text-muted-foreground">
                {move || strategy.get().description()}
            </p>
            <details class="text-xs text-muted-foreground">
                <summary class="cursor-pointer">"Confronta le strategie"</summary>
                <ul class="mt-2 flex list-disc flex-col gap-1 pl-5">{all}</ul>
            </details>
            {move || {
                message()
                    .map(|message| {
                        view! {
                            <p class="text-sm text-destructive" role="alert">
                                {message}
                            </p>
                        }
                    })
            }}
        </div>
    }
    .into_any()
}

/// Membri: interni scelti con caselle di spunta, con ricerca, "seleziona i
/// visibili", "deseleziona tutti" e l'elenco degli scelti (anche quelli che
/// non esistono più, da togliere). Il valore viaggia nel campo nascosto
/// `members` (numeri separati da virgole).
#[component]
fn MembersPicker(
    options: Vec<MemberOption>,
    initial: Vec<String>,
    tenant: String,
    error: Signal<Option<ManageError>>,
) -> impl IntoView {
    let initial_value = join_members(&initial);
    let selected = RwSignal::new(initial.clone());
    let filter = RwSignal::new(String::new());
    let options = StoredValue::new(options);
    let message = move || field_error(error.get(), "members");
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
                    None => format!("{number} · {MEMBER_MISSING}"),
                };
                let remove = number.clone();
                let class = if missing {
                    "inline-flex items-center gap-1 rounded-md border border-destructive/50 px-2 py-0.5 text-xs text-destructive"
                } else {
                    "inline-flex items-center gap-1 rounded-md border bg-muted px-2 py-0.5 text-xs"
                };
                view! {
                    <li class=class data-name="SelectedMember">
                        <span>{text}</span>
                        <button
                            type="button"
                            class="rounded px-1 hover:bg-accent"
                            aria-label=format!("Togli {number}")
                            on:click=move |_| toggle(remove.clone(), false)
                        >
                            "×"
                        </button>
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
                let id = format!("member-{}", option.number);
                let label_id = id.clone();
                let number = option.number.clone();
                let checked_number = option.number.clone();
                let initially = initial.contains(&option.number);
                let shown = option.clone();
                view! {
                    <li class:hidden=move || !visible(&shown)>
                        <label for=label_id class="flex cursor-pointer items-center gap-3 rounded-md px-2 py-1.5 hover:bg-accent">
                            <input
                                id=id
                                type="checkbox"
                                class=NATIVE_CHECKBOX_CLASS
                                checked=initially
                                prop:checked=move || selected.with(|members| members.contains(&checked_number))
                                on:change=move |event| toggle(number.clone(), event_target_checked(&event))
                            />
                            <span class="font-mono text-sm">{option.number.clone()}</span>
                            <span class="text-sm text-muted-foreground">{option.display_name.clone()}</span>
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
            0 => "Nessun membro scelto".to_string(),
            1 => "1 membro scelto".to_string(),
            count => format!("{count} membri scelti"),
        }
    };
    let extensions_href = format!("/{tenant}/admin/extensions");
    view! {
        <fieldset class="flex flex-col gap-3" data-name="MembersPicker">
            <legend class="text-sm font-medium">"Membri"</legend>
            <input
                type="hidden"
                name="members"
                value=initial_value
                prop:value=move || selected.with(|members| join_members(members))
            />
            <p class="text-xs text-muted-foreground">
                "Gli interni che ricevono le chiamate della coda. Si può salvare una coda senza membri e aggiungerli dopo."
            </p>
            <div class="flex flex-wrap items-center gap-2">
                <span class="text-sm" data-name="MembersCount">{count}</span>
                <ul class="flex flex-wrap gap-1.5">{chips}</ul>
            </div>
            {if has_options {
                view! {
                    <div class="flex flex-col gap-2 rounded-md border p-3">
                        <div class="flex flex-wrap items-center gap-2">
                            <div class="min-w-48 flex-1">
                                <Input
                                    r#type=InputType::Search
                                    placeholder="Cerca fra gli interni"
                                    autocomplete="off"
                                    bind_value=filter
                                    attr:aria-label="Cerca fra gli interni"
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
                        <ul class="flex max-h-64 flex-col overflow-auto">{list}</ul>
                    </div>
                }
                    .into_any()
            } else {
                view! {
                    <p class="text-sm text-muted-foreground">
                        "Non ci sono interni da aggiungere: "
                        <a class="underline underline-offset-4" href=extensions_href rel="external">
                            "crea prima gli interni"
                        </a>
                        "."
                    </p>
                }
                    .into_any()
            }}
            {move || {
                message()
                    .map(|message| {
                        view! {
                            <p class="text-sm text-destructive" role="alert">
                                {message}
                            </p>
                        }
                    })
            }}
        </fieldset>
    }
    .into_any()
}

/// Creazione (`Queues: Scrittura`); riuscita, porta al dettaglio.
#[component]
pub fn QueueNewPage() -> impl IntoView {
    let tenant = path_param("tenant");
    let options = {
        let tenant = tenant.clone();
        Resource::new(|| (), move |_| queue_member_options(tenant.clone()))
    };
    let list_href = format!("/{tenant}/admin/queues");
    let form_list_href = list_href.clone();
    view! {
        <TenantShell>
            <div class="flex max-w-2xl flex-col gap-6">
                <BackLink href=list_href label="Code" />
                <PageHeader title="Nuova coda" />
                <NoScriptNotice />
                <Suspense fallback=Loading>
                    {move || {
                        let tenant = tenant.clone();
                        let list_href = form_list_href.clone();
                        Suspend::new(async move {
                            match options.await {
                                Ok(options) => {
                                    view! { <QueueCreateForm options=options tenant=tenant list_href=list_href /> }
                                        .into_any()
                                }
                                Err(error) => view! { <ErrorAlert error=error tenant=tenant /> }.into_any(),
                            }
                        })
                    }}
                </Suspense>
            </div>
        </TenantShell>
    }
    .into_any()
}

#[component]
fn QueueCreateForm(options: Vec<MemberOption>, tenant: String, list_href: String) -> impl IntoView {
    let create = ServerAction::<QueueCreate>::new();
    let hydrated = use_hydrated();
    let pending = create.pending();
    let error = Signal::derive(move || create.value().get().and_then(Result::err));
    let alert_tenant = tenant.clone();
    let values = QueueValues {
        number: String::new(),
        display_name: String::new(),
        strategy: Strategy::RingAll,
        members: Vec::new(),
    };
    view! {
        <Card>
            <CardHeader>
                <CardTitle>"Dati della coda"</CardTitle>
            </CardHeader>
            <CardContent>
                <ActionForm action=create>
                    <div class="flex flex-col gap-5">
                        <input type="hidden" name="tenant" value=tenant.clone() />
                        {move || {
                            general_error(error.get(), FIELDS)
                                .map(|error| view! { <ErrorAlert error=error tenant=alert_tenant.clone() /> })
                        }}
                        <QueueFields values=values options=options editing=false tenant=tenant error=error />
                        <div class="flex flex-wrap gap-2">
                            <Button attr:r#type="submit" attr:disabled=move || !hydrated.get() || pending.get()>
                                {move || if pending.get() { "Creazione…" } else { "Crea coda" }}
                            </Button>
                            <Button variant=ButtonVariant::Outline href=list_href attr:rel="external">
                                "Annulla"
                            </Button>
                        </div>
                    </div>
                </ActionForm>
            </CardContent>
        </Card>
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
        Resource::new(|| (), move |_| queue_get(tenant.clone(), number.clone()))
    };
    let blockers = can_write.then(|| {
        let (tenant, number) = (tenant.clone(), number.clone());
        Resource::new(
            || (),
            move |_| queue_blockers(tenant.clone(), number.clone()),
        )
    });
    let options = can_write.then(|| {
        let tenant = tenant.clone();
        Resource::new(|| (), move |_| queue_member_options(tenant.clone()))
    });
    let list_href = format!("/{tenant}/admin/queues");
    view! {
        <TenantShell>
            <div class="flex max-w-3xl flex-col gap-6">
                <BackLink href=list_href label="Code" />
                <PageHeader title=title />
                {created.then(|| view! { <SuccessNotice message="Coda creata." /> })}
                <Suspense fallback=Loading>
                    {move || {
                        let tenant = tenant.clone();
                        let number = number.clone();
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
                            match detail {
                                Ok(Some(detail)) => {
                                    view! {
                                        <QueueDetailView
                                            detail=detail
                                            blockers=blockers
                                            options=options
                                            tenant=tenant
                                        />
                                    }
                                        .into_any()
                                }
                                Ok(None) => {
                                    view! {
                                        <EmptyState
                                            title="Coda inesistente"
                                            description=format!(
                                                "La coda {number} non esiste: potrebbe essere stata eliminata.",
                                            )
                                        />
                                    }
                                        .into_any()
                                }
                                Err(error) => view! { <ErrorAlert error=error tenant=tenant /> }.into_any(),
                            }
                        })
                    }}
                </Suspense>
            </div>
        </TenantShell>
    }
    .into_any()
}

#[component]
fn QueueDetailView(
    detail: QueueDetail,
    blockers: Option<Result<QueueUsage, ManageError>>,
    /// Interni per il modulo: `Some` solo con `Scrittura`.
    options: Option<Result<Vec<MemberOption>, ManageError>>,
    tenant: String,
) -> impl IntoView {
    let subtitle = (!detail.display_name.is_empty()).then(|| detail.display_name.clone());
    let editor = match options {
        Some(Ok(options)) => {
            view! { <QueueEditCard detail=detail.clone() options=options tenant=tenant.clone() /> }
                .into_any()
        }
        Some(Err(error)) => view! {
            <ErrorAlert error=error tenant=tenant.clone() />
            <QueueReadCard detail=detail.clone() tenant=tenant.clone() />
        }
        .into_any(),
        None => view! { <QueueReadCard detail=detail.clone() tenant=tenant.clone() /> }.into_any(),
    };
    let can_write = blockers.is_some();
    view! {
        {subtitle.map(|name| view! { <p class="-mt-4 text-muted-foreground">{name}</p> })}
        {editor}
        {can_write
            .then(|| {
                view! { <QueueDeleteCard number=detail.number.clone() tenant=tenant.clone() blockers=blockers /> }
            })}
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
        <Card>
            <CardHeader>
                <CardTitle>"Dati della coda"</CardTitle>
            </CardHeader>
            <CardContent>
                <dl class="grid gap-4 sm:grid-cols-2">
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
            </CardContent>
        </Card>
    }
    .into_any()
}

/// Modulo di modifica della coda.
#[component]
fn QueueEditCard(detail: QueueDetail, options: Vec<MemberOption>, tenant: String) -> impl IntoView {
    let update = ServerAction::<QueueUpdate>::new();
    let hydrated = use_hydrated();
    let pending = update.pending();
    let error = Signal::derive(move || update.value().get().and_then(Result::err));
    let saved = move || !pending.get() && matches!(update.value().get(), Some(Ok(())));
    let alert_tenant = tenant.clone();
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
        <Card>
            <CardHeader>
                <CardTitle>"Dati della coda"</CardTitle>
                <CardDescription>"Le modifiche valgono dalla prossima chiamata."</CardDescription>
            </CardHeader>
            <CardContent>
                <ActionForm action=update>
                    <div class="flex flex-col gap-5">
                        <input type="hidden" name="tenant" value=tenant.clone() />
                        {move || saved().then(|| view! { <SuccessNotice message="Modifiche salvate." /> })}
                        {move || {
                            general_error(error.get(), FIELDS)
                                .map(|error| view! { <ErrorAlert error=error tenant=alert_tenant.clone() /> })
                        }}
                        <QueueFields values=values options=options editing=true tenant=tenant error=error />
                        <NoScriptNotice />
                        <Button attr:r#type="submit" attr:disabled=move || !hydrated.get() || pending.get()>
                            {move || if pending.get() { "Salvataggio…" } else { "Salva modifiche" }}
                        </Button>
                    </div>
                </ActionForm>
            </CardContent>
        </Card>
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
            link_routes=link_routes
            tenant=tenant
            subject="la coda"
            confirm=confirm
            error=error
        />
    }
    .into_any()
}
