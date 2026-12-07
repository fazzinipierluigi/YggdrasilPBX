//! Registro chiamate del tenant (`Cdr: Lettura`): filtri come parametri
//! GET dell'URL (una ricerca è un collegamento condivisibile e funziona
//! anche senza JavaScript), elenco in Data Grid con una riga per chiamata
//! che si apre sul percorso (solo la vista effettiva, vedi [`CdrPath`]) e la
//! paginazione.
//!
//! Le righe si espandono con il `Collapsible` del registro, che richiede
//! JavaScript (idratazione): senza, l'elenco, i filtri e la paginazione
//! funzionano ma le righe non si aprono e il percorso non si vede.
//!
//! La pagina mostra solo ciò che c'è in [`CdrRow`]: la censura dei numeri e
//! dei nomi esterni è già avvenuta sul server.

pub use crate::pages::cdr_path::{CdrPath, GanttScale, call_outcome_badge, gantt_scale};

use crate::components::ui::badge::{Badge, BadgeVariant};
use crate::components::ui::button::{Button, ButtonVariant};
use crate::components::ui::field::{Field, FieldError, FieldLabel};
use crate::components::ui::input::{Input, InputType};
use crate::layout::PathViewMenuState;
use crate::pages::manage::{
    DateField, EmptyState, ErrorAlert, GridColumn, InfoNotice, ListGrid, Loading, PaginationBar,
    SelectField, encode_query, field_error, general_error, link_button_class,
};
use crate::pages::recordings::audio_url;
use crate::pages::sounds::ListenButton;
use crate::pages::{PageHeader, TenantShell, path_param};
use crate::recordings::{DELETED_NOTE, EXPORT_HINT, FILE_MISSING, export_href};
use crate::server::{
    AccessLevel, CdrPage, CdrPartyRow, CdrQuery, CdrRecordingRef, CdrRow, DIRECTIONS, ManageError,
    OUTCOMES, PathViewChoice, cdr_call_recordings, cdr_search, current_permissions,
    format_duration,
};
use icons::{Download, Mic, PhoneCall, Search};
use leptos::prelude::*;
use leptos_router::hooks::use_query_map;
use std::rc::Rc;
use std::sync::Arc;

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

/// Indirizzo dell'esportazione CSV della ricerca corrente (`Cdr: Lettura`):
/// gli stessi filtri della pagina, senza la pagina.
pub fn cdr_export_href(tenant: &str, query: &CdrQuery) -> String {
    export_href(
        tenant,
        &[
            ("number", &query.number),
            ("from", &query.from),
            ("to", &query.to),
            ("direction", &query.direction),
            ("outcome", &query.outcome),
        ],
    )
}

/// La chiamata ha almeno un tratto registrato (un passo `recording`).
pub fn is_recorded(row: &CdrRow) -> bool {
    row.steps.iter().any(|step| step.kind == "recording")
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
            <div class="flex flex-col gap-3">
                <PageHeader
                    title="Registro chiamate"
                    description="Le chiamate concluse, dalla più recente. Apri una riga per vedere il percorso della chiamata."
                />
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
                                        <CdrFilters
                                            query=query
                                            tenant=tenant.clone()
                                            numbers_visible=true
                                            error=Some(error)
                                        />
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

/// Filtri, chiamate e paginazione di una pagina già letta. La vista del
/// percorso è quella calcolata dal server (`page.view`) finché l'utente non
/// la cambia dal menu utente in questa pagina: allora segue la scelta del
/// menu ([`PathViewMenuState::effective`]), senza ricaricare.
#[component]
pub fn CdrPanel(page: CdrPage, query: CdrQuery, tenant: String) -> impl IntoView {
    let from_server = page.view;
    let menu = use_context::<PathViewMenuState>().map(PathViewMenuState::effective);
    let view = Signal::derive(move || {
        menu.and_then(|effective| effective.get())
            .unwrap_or(from_server)
    });
    view! {
        <CdrFilters
            query=query.clone()
            tenant=tenant.clone()
            numbers_visible=page.numbers_visible
            error=None
        />
        <CdrResults page=page query=query tenant=tenant view=view />
    }
    .into_any()
}

/// Modulo dei filtri su una riga (da `xl`): GET verso la stessa pagina,
/// quindi senza JavaScript (le date si scelgono dal calendario con
/// JavaScript; il valore resta nei campi nascosti). Un errore del server
/// accanto al campo che lo ha causato.
#[component]
pub fn CdrFilters(
    query: CdrQuery,
    tenant: String,
    /// Senza `PersonalData: Lettura` si cercano solo gli interni.
    numbers_visible: bool,
    error: Option<ManageError>,
) -> impl IntoView {
    let message = |field: &str| field_error(error.clone(), field);
    let placeholder = if numbers_visible { "Numero" } else { "Interno" };
    let choices = |all: &str, table: &[(&str, &str)]| {
        std::iter::once((String::new(), all.to_string()))
            .chain(
                table
                    .iter()
                    .map(|(value, text)| (value.to_string(), text.to_string())),
            )
            .collect::<Vec<_>>()
    };
    let export = cdr_export_href(&tenant, &query);
    let number_error = message("number");
    let number_invalid = if number_error.is_some() {
        "true"
    } else {
        "false"
    };
    view! {
        <form
            method="get"
            data-name="CdrFilters"
            class="grid grid-cols-2 items-start gap-x-3 gap-y-2 lg:grid-cols-3 xl:grid-cols-[minmax(10rem,1.3fr)_repeat(4,minmax(8.5rem,1fr))_auto]"
        >
            <Field class="col-span-2 gap-2 lg:col-span-1" attr:data-invalid=number_invalid>
                <FieldLabel html_for="filter-number">"Numero"</FieldLabel>
                <Input
                    id="filter-number"
                    name="number"
                    r#type=InputType::Search
                    autocomplete="off"
                    attr:value=query.number.clone()
                    attr:placeholder=placeholder
                    attr:aria-invalid=number_invalid
                />
                {number_error.map(|error| view! { <FieldError>{error}</FieldError> })}
            </Field>
            <DateField name="from" label="Dal" value=query.from.clone() error=message("from") />
            <DateField name="to" label="Al" value=query.to.clone() error=message("to") />
            <SelectField
                name="direction"
                label="Direzione"
                options=choices("Tutte", &DIRECTIONS)
                selected=query.direction.clone()
                error=message("direction")
            />
            <SelectField
                name="outcome"
                label="Esito"
                options=choices("Tutti", &OUTCOMES)
                selected=query.outcome.clone()
                error=message("outcome")
            />
            <div class="col-span-2 flex items-center gap-3 lg:col-span-1 lg:pt-7">
                <Button attr:r#type="submit">
                    <Search />
                    "Cerca"
                </Button>
                <a
                    href=format!("/{tenant}/admin/cdr")
                    rel="external"
                    class="text-sm font-medium text-muted-foreground underline-offset-4 hover:text-foreground hover:underline"
                >
                    "Azzera"
                </a>
                <a
                    data-name="CdrExport"
                    class=link_button_class(ButtonVariant::Outline)
                    href=export
                    rel="external"
                    download=""
                    title=EXPORT_HINT
                >
                    <Download />
                    "Esporta"
                </a>
            </div>
        </form>
    }
    .into_any()
}

/// Chi chiama o chi riceve: numero e, se c'è, il nome.
fn party(party: &CdrPartyRow, tenant: &str) -> AnyView {
    // Il link al contatto: l'id arriva solo a chi ha `Contacts: Lettura`.
    let contact = party
        .contact
        .clone()
        .filter(|_| current_permissions().contacts >= AccessLevel::Lettura);
    let name = party.name.clone().map(|name| match contact {
        Some(id) => view! {
            <a
                data-name="CdrContactLink"
                class="ml-2 truncate text-muted-foreground underline-offset-4 hover:underline"
                href=format!("/{tenant}/admin/contacts/{id}")
                rel="external"
                title=crate::contacts::CDR_CONTACT_LINK
            >
                {name}
            </a>
        }
        .into_any(),
        None => {
            view! { <span class="ml-2 truncate text-muted-foreground">{name}</span> }.into_any()
        }
    });
    view! {
        <span class="flex min-w-0 items-center">
            <span class="font-mono">{party.number.clone()}</span>
            {name}
        </span>
    }
    .into_any()
}

/// Chiamate della pagina in Data Grid (righe espandibili sul percorso nella
/// vista `view`), o lo stato vuoto, e la paginazione.
#[component]
pub fn CdrResults(
    page: CdrPage,
    query: CdrQuery,
    tenant: String,
    #[prop(into)] view: Signal<PathViewChoice>,
) -> impl IntoView {
    let href: Rc<dyn Fn(u32) -> String> = {
        let (tenant, query) = (tenant.clone(), query.clone());
        Rc::new(move |index| page_href(&tenant, &query, index))
    };
    let pagination = (page.page > 0 || page.has_more).then(|| {
        view! { <PaginationBar page=page.page has_next=page.has_more href=href /> }
    });
    let list = if page.rows.is_empty() {
        view! {
            <EmptyState
                title="Nessuna chiamata"
                description="Nessuna chiamata corrisponde ai filtri. Le chiamate compaiono qui appena terminano."
                icon=view! { <PhoneCall /> }.into_any()
            />
        }
        .into_any()
    } else {
        let columns = vec![
            GridColumn::new("started", "Inizio", 200).class("font-mono tabular-nums"),
            GridColumn::new("caller", "Da", 180).grow(),
            GridColumn::new("callee", "A", 180).grow(),
            GridColumn::new("country", "Paese", 120),
            GridColumn::new("direction", "Direzione", 100),
            GridColumn::new("talk", "Durata", 80).class("font-mono tabular-nums"),
            GridColumn::new("outcome", "Esito", 130),
            GridColumn::new("recorded", "Registrata", 125).hideable(),
        ];
        let rows = Signal::stored(page.rows);
        let expand_tenant = tenant.clone();
        let cell_tenant = tenant.clone();
        // Il pulsante di ascolto solo a chi ha `CallRecordings: Lettura`.
        let listen_allowed = current_permissions().call_recordings >= AccessLevel::Lettura;
        view! {
            <ListGrid
                label="Registro chiamate"
                columns=columns
                rows=rows
                row_key=Arc::new(|row: &CdrRow| row.id.clone())
                cell=Arc::new(move |row: &CdrRow, key: &'static str| match key {
                    "started" => row.started.clone().into_any(),
                    "caller" => party(&row.caller, &cell_tenant),
                    "callee" => party(&row.callee, &cell_tenant),
                    "country" => {
                        row.country
                            .as_ref()
                            .map_or_else(|| "—".to_string(), |(_, name)| name.clone())
                            .into_any()
                    }
                    "direction" => row.direction.clone().into_any(),
                    "talk" => format_duration(row.talk_ms).into_any(),
                    "recorded" => recorded_mark(is_recorded(row)),
                    _ => call_outcome_badge(&row.outcome, row.outcome.clone()),
                })
                row_href=Arc::new(|_: &CdrRow| None)
                expand=Arc::new(move |row: &CdrRow| {
                    view! {
                        <div class="flex flex-col gap-3 border-t bg-muted/20 px-3 py-3">
                            <CdrRecordings
                                tenant=expand_tenant.clone()
                                call_id=row.id.clone()
                                recorded=is_recorded(row)
                                allowed=listen_allowed
                            />
                            <CdrPath row=row.clone() view=view />
                        </div>
                    }
                        .into_any()
                })
                expand_label="Mostra il percorso"
                unbounded=true
                empty=|| view! { "Nessuna chiamata." }
            />
        }
        .into_any()
    };
    view! {
        <div class="flex flex-col gap-3">
            {list}
            {pagination}
        </div>
    }
    .into_any()
}

/// Segno «registrata» di una riga: l'icona del microfono con il testo per i
/// lettori di schermo; «—» se la chiamata non è registrata.
fn recorded_mark(recorded: bool) -> AnyView {
    if recorded {
        view! {
            <span data-name="CdrRecorded" class="inline-flex items-center gap-1.5">
                <Mic class="size-4" />
                <span>"Sì"</span>
            </span>
        }
        .into_any()
    } else {
        "—".into_any()
    }
}

/// Registrazioni di una chiamata nel suo dettaglio, con ascolto e download.
/// Compare solo con `CallRecordings: Lettura` (`allowed`) e per una chiamata
/// registrata: senza il permesso la pagina non chiede nemmeno l'elenco.
#[component]
pub fn CdrRecordings(
    tenant: String,
    call_id: String,
    recorded: bool,
    allowed: bool,
) -> impl IntoView {
    if !recorded || !allowed {
        return ().into_any();
    }
    let data = {
        let tenant = tenant.clone();
        Resource::new(
            || (),
            move |_| cdr_call_recordings(tenant.clone(), call_id.clone()),
        )
    };
    view! {
        <Transition fallback=|| ()>
            {move || {
                let tenant = tenant.clone();
                data.get()
                    .map(|outcome| match outcome {
                        Ok(items) => view! { <CdrRecordingList tenant=tenant items=items /> }.into_any(),
                        Err(error) => view! { <ErrorAlert error=error tenant=tenant /> }.into_any(),
                    })
            }}
        </Transition>
    }
    .into_any()
}

/// Un tratto registrato per riga: origine, durata e, se il file c'è,
/// «Ascolta» e «Scarica»; se non ce n'è nessuno, la registrazione è stata
/// cancellata o è scaduta.
#[component]
pub fn CdrRecordingList(tenant: String, items: Vec<CdrRecordingRef>) -> impl IntoView {
    if items.is_empty() {
        return view! {
            <div data-name="CdrRecordings">
                <InfoNotice message=DELETED_NOTE />
            </div>
        }
        .into_any();
    }
    let rows = items
        .into_iter()
        .map(|item| {
            let player = if item.missing {
                view! { <Badge variant=BadgeVariant::Secondary>{FILE_MISSING}</Badge> }.into_any()
            } else {
                let listen = audio_url(&tenant, &item.id, "audio");
                let download = audio_url(&tenant, &item.id, "download");
                view! {
                    <span data-name="RecordingPlayer" class="contents">
                        <ListenButton url=listen />
                        <a class=link_button_class(ButtonVariant::Outline) href=download rel="external" download="">
                            <Download />
                            "Scarica"
                        </a>
                    </span>
                }
                .into_any()
            };
            view! {
                <li class="flex flex-wrap items-center gap-2 text-sm">
                    <Mic class="size-4 text-muted-foreground" />
                    <span>{item.origin}</span>
                    <span class="font-mono text-muted-foreground">
                        {format_duration(i64::from(item.duration_s) * 1000)}
                    </span>
                    {player}
                </li>
            }
        })
        .collect_view();
    view! {
        <div data-name="CdrRecordings" class="flex flex-col gap-2">
            <span class="text-sm font-medium">"Registrazioni"</span>
            <ul class="flex flex-col gap-1.5">{rows}</ul>
        </div>
    }
    .into_any()
}
