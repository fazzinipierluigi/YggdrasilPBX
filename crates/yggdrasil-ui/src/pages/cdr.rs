//! Registro chiamate del tenant (`Cdr: Lettura`): filtri come parametri
//! GET dell'URL (una ricerca è un collegamento condivisibile e funziona
//! anche senza JavaScript), una riga per chiamata che si apre con il
//! percorso, in linea del tempo o in tabella, e la paginazione.
//!
//! La pagina mostra solo ciò che c'è in [`CdrRow`]: la censura dei numeri e
//! dei nomi esterni è già avvenuta sul server.

use crate::components::ui::button::{Button, ButtonSize, ButtonVariant};
use crate::components::ui::input::{Input, InputType};
use crate::components::ui::label::Label;
use crate::components::ui::table::{
    Table, TableBody, TableCell, TableHead, TableHeader, TableRow, TableWrapper,
};
use crate::pages::manage::{
    EmptyState, ErrorAlert, Loading, NATIVE_SELECT_CLASS, encode_query, field_error, general_error,
};
use crate::pages::{PageHeader, TenantShell, path_param};
use crate::server::{
    CdrPage, CdrPartyRow, CdrQuery, CdrRow, DIRECTIONS, ManageError, OUTCOMES, PathViewChoice,
    cdr_search, cdr_set_view, format_duration, format_offset, step_columns, step_sentence,
};
use leptos::prelude::*;
use leptos_router::hooks::use_query_map;

/// Campi dei filtri che il server può segnalare.
const FIELDS: &[&str] = &["number", "from", "to", "direction", "outcome"];

/// Filtri dai parametri dell'URL (valori mancanti o pagina non numerica:
/// vuoti e 0; la validazione è del server).
fn query_from_url() -> CdrQuery {
    let params = use_query_map().read_untracked();
    let get = |name: &str| params.get(name).unwrap_or_default();
    CdrQuery {
        number: get("number"),
        from: get("from"),
        to: get("to"),
        direction: get("direction"),
        outcome: get("outcome"),
        page: get("page").trim().parse().unwrap_or(0),
    }
}

/// Collegamento alla pagina `page` con gli stessi filtri (solo quelli non
/// vuoti).
pub fn page_href(tenant: &str, query: &CdrQuery, page: u32) -> String {
    let mut parts = Vec::new();
    for (name, value) in [
        ("number", &query.number),
        ("from", &query.from),
        ("to", &query.to),
        ("direction", &query.direction),
        ("outcome", &query.outcome),
    ] {
        if !value.is_empty() {
            parts.push(format!("{name}={}", encode_query(value)));
        }
    }
    if page > 0 {
        parts.push(format!("page={page}"));
    }
    if parts.is_empty() {
        format!("/{tenant}/admin/cdr")
    } else {
        format!("/{tenant}/admin/cdr?{}", parts.join("&"))
    }
}

/// Registro chiamate (`Cdr: Lettura`).
#[component]
pub fn TenantCdrPage() -> impl IntoView {
    let tenant = path_param("tenant");
    let query = query_from_url();
    let data = {
        let (tenant, query) = (tenant.clone(), query.clone());
        Resource::new(
            || (),
            move |_| {
                let query = query.clone();
                cdr_search(
                    tenant.clone(),
                    query.number,
                    query.from,
                    query.to,
                    query.direction,
                    query.outcome,
                    query.page,
                )
            },
        )
    };
    view! {
        <TenantShell>
            <div class="flex flex-col gap-6">
                <PageHeader title="Registro chiamate" />
                <p class="max-w-prose text-sm text-muted-foreground">
                    "Le chiamate concluse, dalla più recente. Apri una riga per vedere il percorso della chiamata nel centralino."
                </p>
                <Transition fallback=Loading>
                    {move || {
                        let tenant = tenant.clone();
                        let query = query.clone();
                        data
                            .get()
                            .map(|outcome| match outcome {
                                Ok(page) => {
                                    view! { <CdrPanel page=page query=query tenant=tenant /> }.into_any()
                                }
                                Err(error) => {
                                    let general = general_error(Some(error.clone()), FIELDS);
                                    view! {
                                        <CdrFilters query=query numbers_visible=true error=Some(error) />
                                        {general
                                            .map(|error| view! { <ErrorAlert error=error tenant=tenant /> })}
                                    }
                                        .into_any()
                                }
                            })
                    }}
                </Transition>
            </div>
        </TenantShell>
    }
    .into_any()
}

/// Filtri, chiamate e paginazione di una pagina già letta.
#[component]
pub fn CdrPanel(page: CdrPage, query: CdrQuery, tenant: String) -> impl IntoView {
    view! {
        <CdrFilters query=query.clone() numbers_visible=page.numbers_visible error=None />
        <CdrResults page=page query=query tenant=tenant />
    }
    .into_any()
}

/// Modulo dei filtri: GET verso la stessa pagina, quindi senza JavaScript.
/// Un errore del server accanto al campo che lo ha causato.
#[component]
pub fn CdrFilters(
    query: CdrQuery,
    /// Senza `PersonalData: Lettura` si cercano solo gli interni.
    numbers_visible: bool,
    error: Option<ManageError>,
) -> impl IntoView {
    let message = |field: &str| field_error(error.clone(), field);
    let placeholder = if numbers_visible { "Numero" } else { "Interno" };
    let text_field = |name: &'static str,
                      label: &'static str,
                      value: String,
                      input_type: InputType,
                      placeholder: Option<&'static str>| {
        let id = format!("filter-{name}");
        let message = message(name);
        view! {
            <div class="flex flex-col gap-2">
                <Label html_for=id.clone()>{label}</Label>
                <Input
                    id=id
                    name=name
                    r#type=input_type
                    autocomplete="off"
                    attr:value=value
                    attr:placeholder=placeholder
                    attr:aria-invalid=if message.is_some() { "true" } else { "false" }
                />
                {message
                    .map(|message| {
                        view! {
                            <p class="text-sm text-destructive" role="alert">
                                {message}
                            </p>
                        }
                    })}
            </div>
        }
    };
    let select = |name: &'static str,
                  label: &'static str,
                  all: &'static str,
                  choices: &'static [(&'static str, &'static str)],
                  selected: String| {
        let id = format!("filter-{name}");
        let message = message(name);
        let options = choices
            .iter()
            .map(|(value, text)| {
                view! {
                    <option value=*value selected=selected == *value>
                        {*text}
                    </option>
                }
            })
            .collect_view();
        view! {
            <div class="flex flex-col gap-2">
                <Label html_for=id.clone()>{label}</Label>
                <select id=id name=name class=NATIVE_SELECT_CLASS>
                    <option value="" selected=selected.is_empty()>
                        {all}
                    </option>
                    {options}
                </select>
                {message
                    .map(|message| {
                        view! {
                            <p class="text-sm text-destructive" role="alert">
                                {message}
                            </p>
                        }
                    })}
            </div>
        }
    };
    view! {
        <form method="get" data-name="CdrFilters" class="grid gap-4 sm:grid-cols-2 lg:grid-cols-5">
            {text_field("number", "Numero", query.number.clone(), InputType::Search, Some(placeholder))}
            {text_field("from", "Dal", query.from.clone(), InputType::Date, None)}
            {text_field("to", "Al", query.to.clone(), InputType::Date, None)}
            {select("direction", "Direzione", "Tutte", &DIRECTIONS, query.direction.clone())}
            {select("outcome", "Esito", "Tutti", &OUTCOMES, query.outcome.clone())}
            <div class="sm:col-span-2 lg:col-span-5">
                <Button attr:r#type="submit">"Cerca"</Button>
            </div>
        </form>
    }
    .into_any()
}

/// Colonne della riga: una sola definizione per intestazione e righe.
const GRID: &str = "grid grid-cols-2 items-center gap-x-4 gap-y-1 px-3 py-2 md:grid-cols-[1.4fr_1.5fr_1.5fr_1fr_0.7fr_1fr]";

/// Chiamate della pagina (o lo stato vuoto) e paginazione.
#[component]
pub fn CdrResults(page: CdrPage, query: CdrQuery, tenant: String) -> impl IntoView {
    let newer = (page.page > 0).then(|| page_href(&tenant, &query, page.page - 1));
    let older = page
        .has_more
        .then(|| page_href(&tenant, &query, page.page + 1));
    let view_choice = RwSignal::new(page.view);
    let save_tenant = tenant.clone();
    let save =
        Action::new(move |choice: &PathViewChoice| cdr_set_view(save_tenant.clone(), *choice));
    let save_error = move || save.value().get().and_then(Result::err);
    let choose = Callback::new(move |choice: PathViewChoice| {
        view_choice.set(choice);
        save.dispatch(choice);
    });
    let list = if page.rows.is_empty() {
        view! {
            <EmptyState
                title="Nessuna chiamata"
                description="Nessuna chiamata corrisponde ai filtri. Le chiamate compaiono qui appena terminano."
            />
        }
        .into_any()
    } else {
        let rows = page
            .rows
            .into_iter()
            .map(|row| view! { <CdrRowView row=row view_choice=view_choice choose=choose /> })
            .collect_view();
        view! {
            <div role="table" data-name="CdrList" class="rounded-md border">
                <div role="row" class=format!("{GRID} hidden border-b bg-muted/40 text-sm font-medium md:grid")>
                    <span role="columnheader" class="pl-5">"Inizio"</span>
                    <span role="columnheader">"Da"</span>
                    <span role="columnheader">"A"</span>
                    <span role="columnheader">"Paese"</span>
                    <span role="columnheader">"Durata"</span>
                    <span role="columnheader">"Esito"</span>
                </div>
                {rows}
            </div>
        }
        .into_any()
    };
    view! {
        <div class="flex flex-col gap-3">
            {list}
            {move || {
                save_error()
                    .map(|error| view! { <ErrorAlert error=error tenant=String::new() /> })
            }}
            <nav aria-label="Pagine" class="flex items-center justify-between gap-3 text-sm">
                <span>
                    {newer
                        .map(|href| {
                            view! {
                                <a class="font-medium underline underline-offset-4" href=href rel="external">
                                    "Più recenti"
                                </a>
                            }
                        })}
                </span>
                <span class="text-muted-foreground">{format!("Pagina {}", page.page + 1)}</span>
                <span>
                    {older
                        .map(|href| {
                            view! {
                                <a class="font-medium underline underline-offset-4" href=href rel="external">
                                    "Più vecchie"
                                </a>
                            }
                        })}
                </span>
            </nav>
        </div>
    }
    .into_any()
}

/// Chi chiama o chi riceve: numero e, se c'è, il nome.
fn party(party: &CdrPartyRow) -> impl IntoView + use<> {
    let name = party.name.clone().map(|name| {
        view! { <span class="ml-2 text-muted-foreground">{name}</span> }
    });
    view! {
        <span class="font-mono">{party.number.clone()}</span>
        {name}
    }
}

/// Una chiamata: riga di sintesi e, aperta, il percorso.
#[component]
fn CdrRowView(
    row: CdrRow,
    view_choice: RwSignal<PathViewChoice>,
    choose: Callback<PathViewChoice>,
) -> impl IntoView {
    let country = row
        .country
        .as_ref()
        .map_or_else(|| "—".to_string(), |(_, name)| name.clone());
    let total = format_duration(row.total_ms);
    let incomplete = row.incomplete.then(|| {
        view! {
            <p
                class="rounded-md border border-amber-500/60 px-3 py-2 text-sm text-amber-800 dark:text-amber-300"
                role="status"
                data-name="IncompletePath"
            >
                "Chiamata con percorso incompleto: il servizio ha perso parte degli eventi."
            </p>
        }
    });
    let steps = StoredValue::new(row.steps.clone());
    let path = move || {
        let steps = steps.get_value();
        match view_choice.get() {
            PathViewChoice::Timeline => view! {
                <ol data-name="PathTimeline" class="flex flex-col gap-1 text-sm">
                    {steps
                        .into_iter()
                        .map(|step| {
                            view! {
                                <li class="flex gap-3">
                                    <span class="w-14 shrink-0 font-mono text-muted-foreground">
                                        {format_offset(step.offset_ms)}
                                    </span>
                                    <span>{step_sentence(&step)}</span>
                                </li>
                            }
                        })
                        .collect_view()}
                </ol>
            }
            .into_any(),
            PathViewChoice::Table => view! {
                <TableWrapper class="max-h-none">
                    <Table attr:data-name="PathTable">
                        <TableHeader>
                            <TableRow>
                                <TableHead>"Tempo"</TableHead>
                                <TableHead>"Passaggio"</TableHead>
                                <TableHead>"Oggetto"</TableHead>
                                <TableHead>"Esito"</TableHead>
                                <TableHead>"Durata"</TableHead>
                            </TableRow>
                        </TableHeader>
                        <TableBody>
                            {steps
                                .into_iter()
                                .map(|step| {
                                    let [time, kind, object, result, duration] = step_columns(&step);
                                    view! {
                                        <TableRow>
                                            <TableCell class="font-mono">{time}</TableCell>
                                            <TableCell>{kind}</TableCell>
                                            <TableCell class="font-mono">{object}</TableCell>
                                            <TableCell>{result}</TableCell>
                                            <TableCell class="font-mono">{duration}</TableCell>
                                        </TableRow>
                                    }
                                })
                                .collect_view()}
                        </TableBody>
                    </Table>
                </TableWrapper>
            }
            .into_any(),
        }
    };
    let toggle = move |choice: PathViewChoice, label: &'static str| {
        view! {
            <Button
                variant=ButtonVariant::Outline
                size=ButtonSize::Sm
                class="aria-pressed:bg-primary aria-pressed:text-primary-foreground"

                attr:r#type="button"
                attr:aria-pressed=move || (view_choice.get() == choice).to_string()
                on:click=move |_| choose.run(choice)
            >
                {label}
            </Button>
        }
    };
    view! {
        <details role="rowgroup" class="group border-b last:border-b-0" data-call=row.id.clone()>
            <summary role="row" class=format!("{GRID} cursor-pointer list-none text-sm hover:bg-muted/40")>
                <span role="cell" class="flex items-center gap-2 font-mono tabular-nums">
                    <span aria-hidden="true" class="w-3 group-open:hidden">
                        "▸"
                    </span>
                    <span aria-hidden="true" class="hidden w-3 group-open:inline">
                        "▾"
                    </span>
                    {row.started.clone()}
                </span>
                <span role="cell">{party(&row.caller)}</span>
                <span role="cell">{party(&row.callee)}</span>
                <span role="cell">{country}</span>
                <span role="cell" class="font-mono tabular-nums">
                    {format_duration(row.talk_ms)}
                </span>
                <span role="cell">
                    {row.direction.clone()}
                    " · "
                    {row.outcome.clone()}
                </span>
            </summary>
            <div class="flex flex-col gap-3 border-t bg-muted/20 px-3 py-3 md:pl-8">
                {incomplete}
                <p class="text-sm">
                    <span class="text-muted-foreground">"Durata totale "</span>
                    <span class="font-mono tabular-nums">{total}</span>
                </p>
                <div class="flex flex-wrap gap-2" role="group" aria-label="Vista del percorso">
                    {toggle(PathViewChoice::Timeline, "Linea del tempo")}
                    {toggle(PathViewChoice::Table, "Tabella")}
                </div>
                {path}
            </div>
        </details>
    }
    .into_any()
}
