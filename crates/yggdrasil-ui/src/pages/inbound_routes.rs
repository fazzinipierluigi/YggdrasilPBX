//! Pagine delle rotte in entrata del tenant: elenco con il numero chiamato
//! ("Qualsiasi numero" per `any`), la destinazione e l'avviso sulle rotte il
//! cui trunk non è attivo; modulo con il trunk, la casella "Qualsiasi
//! numero" e la destinazione scelta fra interni e code.

use crate::components::ui::button::{Button, ButtonVariant};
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
    SuccessNotice, TextField, aria_sort, clear_search_href, detail_link, field_error,
    general_error, matches_search, notice_identifier, shown_label, use_hydrated,
};
use crate::pages::outbound_routes::{TrunkField, TrunkWarning};
use crate::pages::{PageHeader, TenantShell, path_param};
use crate::server::{
    ANY_DID, AccessLevel, DestinationOption, DestinationType, InboundFormOptions,
    InboundRouteCreate, InboundRouteDelete, InboundRouteList, InboundRouteRow, InboundRouteUpdate,
    ManageError, Permissions, current_permissions, inbound_route_get, inbound_route_options,
    inbound_routes_list,
};
use leptos::form::ActionForm;
use leptos::prelude::*;
use leptos_router::hooks::use_query_map;

/// Campi del modulo di una rotta in entrata.
const FIELDS: &[&str] = &[
    "name",
    "trunk",
    "did",
    "destination_type",
    "destination_number",
];

pub const NAME_HINT: &str = "Un nome per riconoscerla, per esempio numero_principale: lettere, cifre e _, al massimo 64 caratteri, e diverso da new. Non si potrà cambiare.";
pub const DID_HINT: &str = "Il numero che il provider ti ha assegnato e che le persone compongono per raggiungerti, scritto come lo invia il provider: per esempio +390212345678 oppure 0212345678 (da 1 a 20 cifre, + facoltativo).";

/// Numero chiamato come si legge in pagina.
pub fn did_label(did: &str) -> String {
    if did == ANY_DID {
        "Qualsiasi numero".to_string()
    } else {
        did.to_string()
    }
}

/// "Interno 100", "Coda 500".
pub fn destination_label(kind: DestinationType, number: &str) -> String {
    format!("{} {number}", kind.label())
}

/// La pagina della destinazione si può aprire (almeno `Lettura` sul
/// modulo): altrimenti niente collegamento.
fn can_open(permissions: &Permissions, kind: DestinationType) -> bool {
    let level = match kind {
        DestinationType::Extension => permissions.extensions,
        DestinationType::Queue => permissions.queues,
    };
    level >= AccessLevel::Lettura
}

/// Righe da mostrare: quelle che corrispondono alla ricerca (nome, trunk,
/// numero chiamato, destinazione), ordinate per nome o per trunk.
pub fn visible_inbound_routes(
    rows: &[InboundRouteRow],
    query: &str,
    sort: Sort,
) -> Vec<InboundRouteRow> {
    let mut visible: Vec<InboundRouteRow> = rows
        .iter()
        .filter(|row| {
            let did = did_label(&row.did);
            let destination = destination_label(row.destination_type, &row.destination_number);
            matches_search(query, &[&row.name, &row.trunk, &did, &destination])
        })
        .cloned()
        .collect();
    visible.sort_by(|a, b| sort.compare((&a.name, &a.trunk), (&b.name, &b.trunk)));
    visible
}

/// Numero di destinazione inviato: quello scelto per il tipo `kind` (ogni
/// tipo ha il suo campo), senza spazi attorno.
pub fn destination_value(kind: DestinationType, extension: &str, queue: &str) -> String {
    match kind {
        DestinationType::Extension => extension.trim().to_string(),
        DestinationType::Queue => queue.trim().to_string(),
    }
}

/// Scelte di un tipo di destinazione nel modulo, `(numero, etichetta)`;
/// `None` senza elenco (l'utente non vede il modulo). Il numero attuale
/// `current` (in modifica, per il suo tipo; vuoto altrimenti) c'è sempre,
/// segnato "(non esiste)" se non esiste più, come il trunk mancante di una
/// rotta in uscita.
pub fn destination_choices(
    options: Option<Vec<DestinationOption>>,
    current: &str,
) -> Option<Vec<(String, String)>> {
    let options = options?;
    let missing = !current.is_empty() && !options.iter().any(|option| option.number == current);
    let mut choices: Vec<(String, String)> = options
        .iter()
        .map(|option| (option.number.clone(), option.label()))
        .collect();
    if missing {
        choices.insert(0, (current.to_string(), format!("{current} (non esiste)")));
    }
    Some(choices)
}

/// "Prende tutte le chiamate…": spiegazione di "qualsiasi numero".
pub const ANY_DID_HINT: &str =
    "Prende tutte le chiamate del trunk che non hanno una rotta per il loro numero preciso.";

/// Conseguenze dell'eliminazione di una rotta in entrata.
pub const DELETE_DESCRIPTION: &str = "Le chiamate verso questo numero non arriveranno più alla destinazione: se nessun'altra rotta le prende, verranno chiuse.";

/// Elenco (`Routes: Elenco`).
#[component]
pub fn InboundRoutesPage() -> impl IntoView {
    let tenant = path_param("tenant");
    let can_write = current_permissions().routes >= AccessLevel::Scrittura;
    let query = use_query_map().read_untracked();
    let search = RwSignal::new(query.get("q").unwrap_or_default());
    let sort = RwSignal::new(Sort::from_query(query.get("ordine").as_deref()));
    let deleted = notice_identifier(query.get("eliminata"));
    let data = {
        let tenant = tenant.clone();
        Resource::new(|| (), move |_| inbound_routes_list(tenant.clone()))
    };
    let new_href = format!("/{tenant}/admin/inbound-routes/new");
    let actions = can_write.then(|| {
        view! {
            <Button href=new_href.clone() attr:rel="external">
                "Nuova rotta in entrata"
            </Button>
        }
        .into_any()
    });
    let table_tenant = tenant.clone();
    view! {
        <TenantShell>
            <div class="flex flex-col gap-4">
                <PageHeader title="Rotte in entrata" actions=actions />
                <p class="max-w-prose text-sm text-muted-foreground">
                    "Una rotta in entrata decide dove va una chiamata che arriva da un trunk: in base al numero chiamato la passa a un interno o a una coda. Su uno stesso trunk un numero preciso ha la precedenza su «Qualsiasi numero»; le chiamate verso un numero senza rotta vengono chiuse."
                </p>
                {deleted.map(|name| view! { <SuccessNotice message=format!("Rotta {name} eliminata.") /> })}
                <SearchBox search=search sort=sort placeholder="Cerca per nome, trunk, numero o destinazione" />
                <Transition fallback=Loading>
                    {move || {
                        let tenant = table_tenant.clone();
                        let new_href = new_href.clone();
                        data.get()
                            .map(|outcome| match outcome {
                                Ok(list) => {
                                    view! {
                                        <InboundTable
                                            list=list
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

/// Tabella delle rotte in entrata (o lo stato vuoto).
#[component]
fn InboundTable(
    list: InboundRouteList,
    search: RwSignal<String>,
    sort: RwSignal<Sort>,
    tenant: String,
    new_href: String,
    can_write: bool,
) -> impl IntoView {
    let total = list.rows.len();
    if total == 0 {
        let action = can_write.then(|| {
            view! {
                <Button href=new_href attr:rel="external">
                    "Nuova rotta in entrata"
                </Button>
            }
            .into_any()
        });
        let description = if can_write {
            "Crea la prima rotta per far arrivare le chiamate dei tuoi numeri a un interno o a una coda."
        } else {
            "Non ci sono ancora rotte in entrata. Chiedi a un amministratore di crearle."
        };
        return view! { <EmptyState title="Nessuna rotta in entrata" description=description action=action /> }
            .into_any();
    }
    let permissions = current_permissions();
    let link_trunks = permissions.trunks >= AccessLevel::Lettura;
    let can_read = permissions.routes >= AccessLevel::Lettura;
    let rows = StoredValue::new(list.rows);
    let visible =
        move || rows.with_value(|rows| visible_inbound_routes(rows, &search.get(), sort.get()));
    let shown = move || shown_label(visible().len(), total, "rotta", "rotte");
    let body = move || {
        let visible = visible();
        if visible.is_empty() {
            let query = search.get();
            return view! {
                <TableRow>
                    <TableCell attr:colspan="4">
                        <div class="flex flex-col items-start gap-2 text-sm text-muted-foreground">
                            <span>{format!("Nessuna rotta corrisponde a «{}».", query.trim())}</span>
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
                let href = format!("/{tenant}/admin/inbound-routes/{}", row.name);
                let trunk = if link_trunks {
                    let href = format!("/{tenant}/admin/trunks/{}", row.trunk);
                    view! {
                        <a class="font-mono underline-offset-4 hover:underline" href=href rel="external">
                            {row.trunk.clone()}
                        </a>
                    }
                    .into_any()
                } else {
                    view! { <span class="font-mono">{row.trunk.clone()}</span> }.into_any()
                };
                let label = destination_label(row.destination_type, &row.destination_number);
                let destination = if can_open(&permissions, row.destination_type) {
                    let href = row.destination_type.href(&tenant, &row.destination_number);
                    view! {
                        <a class="underline-offset-4 hover:underline" href=href rel="external">
                            {label}
                        </a>
                    }
                    .into_any()
                } else {
                    view! { <span>{label}</span> }.into_any()
                };
                let did_class = if row.did == ANY_DID { "italic" } else { "font-mono" };
                let route_attr = row.name.clone();
                view! {
                    <TableRow attr:data-route=route_attr>
                        <TableCell class="font-mono font-medium">
                            {detail_link(can_read, href, row.name.clone())}
                        </TableCell>
                        <TableCell>
                            <div class="flex flex-col gap-1">
                                {trunk}
                                <TrunkWarning state=row.trunk_state trunk=row.trunk.clone() />
                            </div>
                        </TableCell>
                        <TableCell class=did_class>{did_label(&row.did)}</TableCell>
                        <TableCell>{destination}</TableCell>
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
                                <SortHeader label="Nome" column=SortColumn::Number sort=sort search=search />
                            </TableHead>
                            <TableHead attr:aria-sort=aria_sort(sort, SortColumn::Name)>
                                <SortHeader label="Trunk" column=SortColumn::Name sort=sort search=search />
                            </TableHead>
                            <TableHead>"Numero chiamato"</TableHead>
                            <TableHead>"Destinazione"</TableHead>
                        </TableRow>
                    </TableHeader>
                    <TableBody>{body}</TableBody>
                </Table>
            </TableWrapper>
        </div>
    }
    .into_any()
}

/// Valori iniziali del modulo di una rotta in entrata.
#[derive(Debug, Clone, PartialEq, Eq)]
struct InboundValues {
    name: String,
    trunk: String,
    did: String,
    destination_type: DestinationType,
    destination_number: String,
}

/// Numero chiamato: casella "Qualsiasi numero" o numero preciso. Il valore
/// viaggia nel campo nascosto `did` (`any` oppure il numero).
#[component]
fn DidField(initial: String, error: Signal<Option<ManageError>>) -> impl IntoView {
    let any = RwSignal::new(initial == ANY_DID);
    let number = RwSignal::new(if initial == ANY_DID {
        String::new()
    } else {
        initial.clone()
    });
    let value = move || {
        if any.get() {
            ANY_DID.to_string()
        } else {
            number.get().trim().to_string()
        }
    };
    let message = move || field_error(error.get(), "did");
    let invalid = move || if message().is_some() { "true" } else { "false" };
    view! {
        <fieldset class="flex flex-col gap-2">
            <legend class="mb-2 text-sm font-medium">"Numero chiamato (DID)"</legend>
            <input type="hidden" name="did" value=initial.clone() prop:value=value />
            <label for="field-did-any" class="flex cursor-pointer items-center gap-3 text-sm">
                <input
                    id="field-did-any"
                    type="checkbox"
                    class=NATIVE_CHECKBOX_CLASS
                    checked=initial == ANY_DID
                    on:change=move |event| any.set(event_target_checked(&event))
                />
                <span>
                    <span class="font-medium">"Qualsiasi numero"</span>
                    <span class="block text-xs text-muted-foreground">
                        {ANY_DID_HINT}
                    </span>
                </span>
            </label>
            <div class="flex flex-col gap-2" class:hidden=move || any.get()>
                <Label html_for="field-did">"Numero"</Label>
                <Input
                    id="field-did"
                    r#type=InputType::Tel
                    placeholder="+390212345678"
                    autocomplete="off"
                    bind_value=number
                    attr:value=number.get_untracked()
                    attr:pattern="\\+?[0-9]{1,20}"
                    attr:maxlength="21"
                    attr:aria-invalid=invalid
                    attr:aria-describedby="field-did-hint"
                />
                <p id="field-did-hint" class="text-xs text-muted-foreground">
                    {DID_HINT}
                </p>
            </div>
            {move || message().map(|message| view! { <p class="text-sm text-destructive" role="alert">{message}</p> })}
        </fieldset>
    }
    .into_any()
}

/// Destinazione: tipo (interno o coda) e numero scelto dall'elenco del
/// tipo; senza permesso sul modulo un campo di testo. Il numero viaggia nel
/// campo nascosto `destination_number`.
#[component]
fn DestinationField(
    initial_type: DestinationType,
    initial_number: String,
    extensions: Option<Vec<DestinationOption>>,
    queues: Option<Vec<DestinationOption>>,
    tenant: String,
    error: Signal<Option<ManageError>>,
) -> impl IntoView {
    let kind = RwSignal::new(initial_type);
    // Un elenco per tipo; in modifica il numero attuale c'è sempre fra le
    // scelte del suo tipo (vedi `destination_choices`), così il campo mostra
    // ciò che si salva.
    let current_of = |choice: DestinationType| {
        if choice == initial_type {
            initial_number.clone()
        } else {
            String::new()
        }
    };
    let extensions = destination_choices(extensions, &current_of(DestinationType::Extension));
    let queues = destination_choices(queues, &current_of(DestinationType::Queue));
    // Numero iniziale di ogni tipo: quello attuale per il suo tipo,
    // altrimenti il primo dell'elenco (vuoto senza elenco).
    let initial_of = |choice: DestinationType, options: &Option<Vec<(String, String)>>| {
        if choice == initial_type && !initial_number.is_empty() {
            return initial_number.clone();
        }
        options
            .as_ref()
            .and_then(|options| options.first().map(|(number, _)| number.clone()))
            .unwrap_or_default()
    };
    // Un segnale per tipo: cambiare tipo e tornare indietro non perde la
    // scelta, e il campo nascosto segue sempre il tipo scelto.
    let extension_number = RwSignal::new(initial_of(DestinationType::Extension, &extensions));
    let queue_number = RwSignal::new(initial_of(DestinationType::Queue, &queues));
    let signal_of = move |choice: DestinationType| match choice {
        DestinationType::Extension => extension_number,
        DestinationType::Queue => queue_number,
    };
    let sent = move || destination_value(kind.get(), &extension_number.get(), &queue_number.get());
    let initial_sent = destination_value(
        initial_type,
        &extension_number.get_untracked(),
        &queue_number.get_untracked(),
    );
    let extensions = StoredValue::new(extensions);
    let queues = StoredValue::new(queues);
    let options_of = move |kind: DestinationType| match kind {
        DestinationType::Extension => extensions.get_value(),
        DestinationType::Queue => queues.get_value(),
    };
    let type_message = move || field_error(error.get(), "destination_type");
    let number_message = move || field_error(error.get(), "destination_number");
    let type_options = DestinationType::ALL
        .into_iter()
        .map(|choice| {
            view! {
                <option value=choice.value() selected=choice == initial_type>
                    {choice.label()}
                </option>
            }
        })
        .collect_view();
    let choosers = DestinationType::ALL
        .into_iter()
        .map(|choice| {
            let number = signal_of(choice);
            let initial = number.get_untracked();
            let chooser = match options_of(choice) {
                Some(options) if options.is_empty() => {
                    let (what, section) = match choice {
                        DestinationType::Extension => ("interni", "extensions"),
                        DestinationType::Queue => ("code", "queues"),
                    };
                    let href = format!("/{tenant}/admin/{section}/new");
                    view! {
                        <p class="text-sm text-muted-foreground">
                            {format!("Non ci sono {what}: ")}
                            <a class="underline underline-offset-4" href=href rel="external">
                                "creane prima uno"
                            </a>
                            "."
                        </p>
                    }
                    .into_any()
                }
                Some(options) => {
                    let id = format!("field-destination-{}", choice.value());
                    let items = options
                        .iter()
                        .map(|(number, label)| {
                            view! {
                                <option value=number.clone() selected=*number == initial>
                                    {label.clone()}
                                </option>
                            }
                        })
                        .collect_view();
                    view! {
                        <select
                            id=id
                            class=NATIVE_SELECT_CLASS
                            aria-label=format!("{} di destinazione", choice.label())
                            on:change=move |event| number.set(event_target_value(&event))
                        >
                            {items}
                        </select>
                    }
                    .into_any()
                }
                None => {
                    let what = match choice {
                        DestinationType::Extension => "degli interni: scrivi il numero dell'interno",
                        DestinationType::Queue => "delle code: scrivi il numero della coda",
                    };
                    view! {
                        <div class="flex flex-col gap-1">
                            <Input
                                autocomplete="off"
                                placeholder=if choice == DestinationType::Extension { "100" } else { "500" }
                                attr:value=initial
                                attr:aria-label=format!("Numero {}", choice.label().to_lowercase())
                                on:input=move |event| number.set(event_target_value(&event))
                            />
                            <p class="text-xs text-muted-foreground">{format!("Non hai accesso all'elenco {what}.")}</p>
                        </div>
                    }
                    .into_any()
                }
            };
            view! { <div class:hidden=move || kind.get() != choice>{chooser}</div> }
        })
        .collect_view();
    view! {
        <fieldset class="flex flex-col gap-2">
            <legend class="mb-2 text-sm font-medium">"Destinazione"</legend>
            <input type="hidden" name="destination_number" value=initial_sent prop:value=sent />
            <div class="grid gap-3 sm:grid-cols-[12rem_1fr]">
                <select
                    id="field-destination_type"
                    name="destination_type"
                    class=NATIVE_SELECT_CLASS
                    aria-label="Tipo di destinazione"
                    on:change=move |event| {
                        if let Some(choice) = DestinationType::from_value(&event_target_value(&event)) {
                            kind.set(choice);
                        }
                    }
                >
                    {type_options}
                </select>
                <div>{choosers}</div>
            </div>
            <p class="text-xs text-muted-foreground">
                "L'interno che squilla o la coda che distribuisce la chiamata."
            </p>
            {move || type_message().map(|message| view! { <p class="text-sm text-destructive" role="alert">{message}</p> })}
            {move || number_message().map(|message| view! { <p class="text-sm text-destructive" role="alert">{message}</p> })}
        </fieldset>
    }
    .into_any()
}

/// Campi del modulo di una rotta in entrata.
#[component]
fn InboundFields(
    values: InboundValues,
    options: InboundFormOptions,
    editing: bool,
    tenant: String,
    error: Signal<Option<ManageError>>,
) -> impl IntoView {
    let name = if editing {
        view! {
            <input type="hidden" name="name" value=values.name.clone() />
            <ReadOnlyField
                label="Nome"
                value=values.name.clone()
                hint="Il nome non si può cambiare: per un nome diverso crea una nuova rotta."
            />
        }
        .into_any()
    } else {
        view! {
            <TextField
                name="name"
                label="Nome"
                required=true
                autofocus=true
                pattern="[A-Za-z0-9_]{1,64}"
                maxlength=64
                placeholder="numero_principale"
                hint=NAME_HINT
                error=error
            />
        }
        .into_any()
    };
    view! {
        {name}
        <TrunkField trunks=options.trunks initial=values.trunk tenant=tenant.clone() error=error />
        <DidField initial=values.did error=error />
        <DestinationField
            initial_type=values.destination_type
            initial_number=values.destination_number
            extensions=options.extensions
            queues=options.queues
            tenant=tenant
            error=error
        />
    }
    .into_any()
}

/// Creazione (`Routes: Scrittura`); riuscita, porta al dettaglio.
#[component]
pub fn InboundRouteNewPage() -> impl IntoView {
    let tenant = path_param("tenant");
    let options = {
        let tenant = tenant.clone();
        Resource::new(|| (), move |_| inbound_route_options(tenant.clone()))
    };
    let list_href = format!("/{tenant}/admin/inbound-routes");
    let form_list_href = list_href.clone();
    view! {
        <TenantShell>
            <div class="flex max-w-2xl flex-col gap-4">
                <BackLink href=list_href label="Rotte in entrata" />
                <PageHeader title="Nuova rotta in entrata" />
                <NoScriptNotice />
                <Suspense fallback=Loading>
                    {move || {
                        let tenant = tenant.clone();
                        let list_href = form_list_href.clone();
                        Suspend::new(async move {
                            match options.await {
                                Ok(options) => {
                                    view! { <InboundCreateForm options=options tenant=tenant list_href=list_href /> }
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
fn InboundCreateForm(
    options: InboundFormOptions,
    tenant: String,
    list_href: String,
) -> impl IntoView {
    let create = ServerAction::<InboundRouteCreate>::new();
    let hydrated = use_hydrated();
    let pending = create.pending();
    let error = Signal::derive(move || create.value().get().and_then(Result::err));
    let alert_tenant = tenant.clone();
    let values = InboundValues {
        name: String::new(),
        trunk: String::new(),
        did: ANY_DID.to_string(),
        destination_type: DestinationType::Extension,
        destination_number: String::new(),
    };
    view! {
        <Card>
            <CardHeader>
                <CardTitle>"Dati della rotta"</CardTitle>
            </CardHeader>
            <CardContent>
                <ActionForm action=create>
                    <div class="flex flex-col gap-5">
                        <input type="hidden" name="tenant" value=tenant.clone() />
                        {move || {
                            general_error(error.get(), FIELDS)
                                .map(|error| view! { <ErrorAlert error=error tenant=alert_tenant.clone() /> })
                        }}
                        <InboundFields values=values options=options editing=false tenant=tenant error=error />
                        <div class="flex flex-wrap gap-2">
                            <Button attr:r#type="submit" attr:disabled=move || !hydrated.get() || pending.get()>
                                {move || if pending.get() { "Creazione…" } else { "Crea rotta" }}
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

/// Dettaglio e modifica (`Routes: Lettura`; modifica ed eliminazione
/// richiedono `Scrittura`).
#[component]
pub fn InboundRouteDetailPage() -> impl IntoView {
    let tenant = path_param("tenant");
    let name = path_param("name");
    let can_write = current_permissions().routes >= AccessLevel::Scrittura;
    let query = use_query_map().read_untracked();
    let notice = if query.get("creata").is_some() {
        Some("Rotta creata.")
    } else if query.get("salvata").is_some() {
        Some("Modifiche salvate.")
    } else {
        None
    };
    let title = format!("Rotta in entrata {name}");
    let detail = {
        let (tenant, name) = (tenant.clone(), name.clone());
        Resource::new(
            || (),
            move |_| inbound_route_get(tenant.clone(), name.clone()),
        )
    };
    let options = can_write.then(|| {
        let tenant = tenant.clone();
        Resource::new(|| (), move |_| inbound_route_options(tenant.clone()))
    });
    let list_href = format!("/{tenant}/admin/inbound-routes");
    view! {
        <TenantShell>
            <div class="flex max-w-3xl flex-col gap-4">
                <BackLink href=list_href label="Rotte in entrata" />
                <PageHeader title=title />
                {notice.map(|message| view! { <SuccessNotice message=message /> })}
                <Suspense fallback=Loading>
                    {move || {
                        let tenant = tenant.clone();
                        let name = name.clone();
                        Suspend::new(async move {
                            let detail = detail.await;
                            let options = match options {
                                Some(options) => Some(options.await),
                                None => None,
                            };
                            match detail {
                                Ok(Some(route)) => {
                                    view! { <InboundDetailView route=route options=options tenant=tenant /> }
                                        .into_any()
                                }
                                Ok(None) => {
                                    view! {
                                        <EmptyState
                                            title="Rotta inesistente"
                                            description=format!(
                                                "La rotta {name} non esiste: potrebbe essere stata eliminata.",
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
fn InboundDetailView(
    route: InboundRouteRow,
    options: Option<Result<InboundFormOptions, ManageError>>,
    tenant: String,
) -> impl IntoView {
    let can_write = options.is_some();
    let editor = match options {
        Some(Ok(options)) => {
            view! { <InboundEditCard route=route.clone() options=options tenant=tenant.clone() /> }
                .into_any()
        }
        Some(Err(error)) => view! {
            <ErrorAlert error=error tenant=tenant.clone() />
            <InboundReadCard route=route.clone() tenant=tenant.clone() />
        }
        .into_any(),
        None => view! { <InboundReadCard route=route.clone() tenant=tenant.clone() /> }.into_any(),
    };
    view! {
        <TrunkWarning state=route.trunk_state trunk=route.trunk.clone() />
        {editor}
        {can_write
            .then(|| {
                view! { <InboundDeleteCard name=route.name.clone() tenant=tenant.clone() /> }
            })}
    }
    .into_any()
}

/// Rotta in sola lettura.
#[component]
fn InboundReadCard(route: InboundRouteRow, tenant: String) -> impl IntoView {
    let label = destination_label(route.destination_type, &route.destination_number);
    let destination = if can_open(&current_permissions(), route.destination_type) {
        let href = route
            .destination_type
            .href(&tenant, &route.destination_number);
        view! {
            <a class="underline-offset-4 hover:underline" href=href rel="external">
                {label}
            </a>
        }
        .into_any()
    } else {
        view! { <span>{label}</span> }.into_any()
    };
    view! {
        <Card>
            <CardHeader>
                <CardTitle>"Dati della rotta"</CardTitle>
            </CardHeader>
            <CardContent>
                <dl class="grid gap-4 sm:grid-cols-2">
                    <DetailItem label="Trunk">
                        <span class="font-mono">{route.trunk.clone()}</span>
                    </DetailItem>
                    <DetailItem label="Numero chiamato">{did_label(&route.did)}</DetailItem>
                    <DetailItem label="Destinazione">{destination}</DetailItem>
                </dl>
            </CardContent>
        </Card>
    }
    .into_any()
}

/// Modulo di modifica; riuscita, ricarica il dettaglio.
#[component]
fn InboundEditCard(
    route: InboundRouteRow,
    options: InboundFormOptions,
    tenant: String,
) -> impl IntoView {
    let update = ServerAction::<InboundRouteUpdate>::new();
    let hydrated = use_hydrated();
    let pending = update.pending();
    let error = Signal::derive(move || update.value().get().and_then(Result::err));
    let alert_tenant = tenant.clone();
    let values = InboundValues {
        name: route.name.clone(),
        trunk: route.trunk.clone(),
        did: route.did.clone(),
        destination_type: route.destination_type,
        destination_number: route.destination_number.clone(),
    };
    view! {
        <Card>
            <CardHeader>
                <CardTitle>"Dati della rotta"</CardTitle>
                <CardDescription>"Le modifiche valgono dalla prossima chiamata."</CardDescription>
            </CardHeader>
            <CardContent>
                <ActionForm action=update>
                    <div class="flex flex-col gap-5">
                        <input type="hidden" name="tenant" value=tenant.clone() />
                        {move || {
                            general_error(error.get(), FIELDS)
                                .map(|error| view! { <ErrorAlert error=error tenant=alert_tenant.clone() /> })
                        }}
                        <InboundFields values=values options=options editing=true tenant=tenant error=error />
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

/// Eliminazione con conferma (una rotta non è mai bloccata).
#[component]
fn InboundDeleteCard(name: String, tenant: String) -> impl IntoView {
    let delete = ServerAction::<InboundRouteDelete>::new();
    let hydrated = use_hydrated();
    let pending = delete.pending();
    let error = Signal::derive(move || delete.value().get().and_then(Result::err));
    let confirm = {
        let (tenant, name) = (tenant.clone(), name.clone());
        move || {
            view! {
                <ActionForm action=delete>
                    <input type="hidden" name="tenant" value=tenant />
                    <input type="hidden" name="name" value=name />
                    <Button
                        variant=ButtonVariant::Destructive
                        attr:r#type="submit"
                        attr:data-dialog-close=use_dialog_trigger_id()
                        attr:disabled=move || !hydrated.get() || pending.get()
                    >
                        "Elimina rotta"
                    </Button>
                </ActionForm>
            }
        }
    };
    view! {
        <DeleteCard
            title="Elimina rotta"
            description=DELETE_DESCRIPTION
            question=format!("Eliminare la rotta {name}?")
            blockers=Vec::new()
            link_routes=false
            tenant=tenant
            subject="la rotta"
            confirm=confirm
            error=error
        />
    }
    .into_any()
}
