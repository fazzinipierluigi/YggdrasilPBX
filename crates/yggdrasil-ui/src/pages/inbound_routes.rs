//! Pagine delle rotte in entrata del tenant: elenco (Data Grid) con il
//! numero chiamato ("Qualsiasi numero" per `any`), la destinazione e
//! l'avviso sulle rotte il cui trunk non è attivo; pagina di modifica con il
//! trunk, l'interruttore "Qualsiasi numero" e la destinazione scelta fra
//! interni e code.

use crate::components::ui::button::{Button, ButtonVariant};
use crate::components::ui::dialog::use_dialog_trigger_id;
use crate::components::ui::field::{
    Field, FieldContent, FieldDescription, FieldError, FieldLabel, FieldLegend, FieldLegendVariant,
    FieldVariant,
};
use crate::components::ui::input::{Input, InputType};
use crate::components::ui::select_native::SelectNative;
use crate::components::ui::switch::Switch;
use crate::pages::inbound_rules::{InboundRuleChoices, InboundRulesCard};
use crate::pages::manage::{
    DeleteCard, DetailItem, EditPageHeader, EmptyState, ErrorAlert, FORM_GRID, GridColumn,
    InfoNotice, ListGrid, Loading, NewButton, NoScriptNotice, ReadOnlyField, RowEditButton,
    SearchBox, SectionCard, Sort, SortColumn, SuccessNotice, TextField, clear_search_href,
    field_error, general_error, grid_sort, matches_search, notice_identifier, shown_label,
    use_hydrated,
};
use crate::pages::outbound_routes::{
    TrunkField, TrunkWarning, inactive_trunks_notice, trunk_cell, trunk_inactive,
};
use crate::pages::route_rules::{rules_outcome, schedule_names};
use crate::pages::{PageHeader, TenantShell, path_param};
use crate::server::{
    ANY_DID, AccessLevel, DestinationOption, DestinationType, InboundFormOptions,
    InboundRouteCreate, InboundRouteDelete, InboundRouteList, InboundRouteRow, InboundRouteUpdate,
    InboundRulesView, ManageError, Permissions, current_permissions, inbound_route_get,
    inbound_route_options, inbound_route_rules, inbound_routes_list, schedules_list,
};
use icons::PhoneIncoming;
use leptos::form::ActionForm;
use leptos::prelude::*;
use leptos_router::hooks::use_query_map;
use std::sync::Arc;

/// Id del modulo di una rotta in entrata (il pulsante "Salva"
/// dell'intestazione lo invia da fuori).
const FORM: &str = "inbound-route-form";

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
        DestinationType::Unsupported => return false,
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
        DestinationType::Unsupported => String::new(),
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
    let list = Signal::derive(move || data.get().and_then(Result::ok));
    let new_href = format!("/{tenant}/admin/inbound-routes/new");
    let actions = can_write.then(|| {
        view! { <NewButton href=new_href.clone() label="Nuova rotta in entrata" /> }.into_any()
    });
    let (error_tenant, grid_tenant) = (tenant.clone(), tenant.clone());
    view! {
        <TenantShell>
            <div class="flex flex-col gap-3">
                <PageHeader
                    title="Rotte in entrata"
                    description="Una rotta in entrata decide dove va una chiamata che arriva da un trunk: in base al numero chiamato la passa a un interno o a una coda. Su uno stesso trunk un numero preciso ha la precedenza su «Qualsiasi numero»; le chiamate verso un numero senza rotta vengono chiuse."
                    actions=actions
                />
                {deleted.map(|name| view! { <SuccessNotice message=format!("Rotta {name} eliminata.") /> })}
                <Transition fallback=Loading>
                    {move || {
                        data.get()
                            .and_then(Result::err)
                            .map(|error| view! { <ErrorAlert error=error tenant=error_tenant.clone() /> })
                    }}
                    <Show
                        when=move || list.with(|list| list.as_ref().is_some_and(|list| !list.rows.is_empty()))
                        fallback={
                            let new_href = new_href.clone();
                            move || {
                                let loaded = list.with(Option::is_some);
                                loaded.then(|| view! { <NoInboundRoutes new_href=new_href.clone() can_write=can_write /> })
                            }
                        }
                    >
                        <InboundGrid list=list search=search sort=sort tenant=grid_tenant.clone() />
                    </Show>
                </Transition>
            </div>
        </TenantShell>
    }
    .into_any()
}

/// Stato vuoto dell'elenco delle rotte in entrata.
#[component]
fn NoInboundRoutes(new_href: String, can_write: bool) -> impl IntoView {
    let action = can_write
        .then(|| view! { <NewButton href=new_href label="Nuova rotta in entrata" /> }.into_any());
    let description = if can_write {
        "Crea la prima rotta per far arrivare le chiamate dei tuoi numeri a un interno o a una coda."
    } else {
        "Non ci sono ancora rotte in entrata. Chiedi a un amministratore di crearle."
    };
    view! {
        <EmptyState
            title="Nessuna rotta in entrata"
            description=description
            icon=view! { <PhoneIncoming /> }.into_any()
            action=action
        />
    }
    .into_any()
}

/// Destinazione di una riga: collegamento alla sua pagina se l'utente può
/// aprirla, altrimenti testo.
fn destination_cell(tenant: &str, row: &InboundRouteRow, link: bool) -> AnyView {
    let label = destination_label(row.destination_type, &row.destination_number);
    if link {
        let href = row.destination_type.href(tenant, &row.destination_number);
        view! {
            <a class="underline-offset-4 hover:underline" href=href rel="external">
                {label}
            </a>
        }
        .into_any()
    } else {
        view! { <span>{label}</span> }.into_any()
    }
}

/// Griglia delle rotte in entrata con ricerca, conteggio, ordinamento del
/// server (nome o trunk) e avviso sui trunk non attivi.
#[component]
pub fn InboundGrid(
    list: Signal<Option<InboundRouteList>>,
    search: RwSignal<String>,
    sort: RwSignal<Sort>,
    tenant: String,
) -> impl IntoView {
    let permissions = current_permissions();
    let can_read = permissions.routes >= AccessLevel::Lettura;
    let link_trunks = permissions.trunks >= AccessLevel::Lettura;
    let all_rows = Signal::derive(move || {
        list.with(|list| {
            list.as_ref()
                .map(|list| list.rows.clone())
                .unwrap_or_default()
        })
    });
    let rows =
        Signal::derive(move || visible_inbound_routes(&all_rows.get(), &search.get(), sort.get()));
    let total = move || all_rows.with(Vec::len);
    let shown = move || shown_label(rows.with(Vec::len), total(), "rotta", "rotte");
    let notice = move || {
        let count = all_rows.with(|rows| {
            rows.iter()
                .filter(|row| trunk_inactive(row.trunk_state))
                .count()
        });
        inactive_trunks_notice(count).map(|message| view! { <InfoNotice message=message /> })
    };
    let columns = vec![
        GridColumn::new("name", "Nome", 180)
            .primary()
            .pinned()
            .sortable(grid_sort(sort, search, SortColumn::Number))
            .class("font-mono"),
        GridColumn::new("trunk", "Trunk", 200)
            .hideable()
            .sortable(grid_sort(sort, search, SortColumn::Name)),
        GridColumn::new("did", "Numero chiamato", 200).hideable(),
        GridColumn::new("destination", "Destinazione", 200)
            .grow()
            .hideable(),
    ];
    let cell = {
        let tenant = tenant.clone();
        Arc::new(
            move |row: &InboundRouteRow, column: &'static str| match column {
                "name" => row.name.clone().into_any(),
                "trunk" => trunk_cell(&tenant, &row.trunk, row.trunk_state, link_trunks),
                "did" => {
                    let class = if row.did == ANY_DID {
                        "italic"
                    } else {
                        "font-mono"
                    };
                    view! { <span class=class>{did_label(&row.did)}</span> }.into_any()
                }
                _ => destination_cell(&tenant, row, can_open(&permissions, row.destination_type)),
            },
        )
    };
    let detail =
        move |row: &InboundRouteRow| format!("/{tenant}/admin/inbound-routes/{}", row.name);
    let row_href = {
        let detail = detail.clone();
        Arc::new(move |row: &InboundRouteRow| can_read.then(|| detail(row)))
    };
    let toolbar = move || {
        view! {
            <SearchBox search=search sort=sort placeholder="Cerca per nome, trunk, numero o destinazione" />
            <span data-name="ListCount" class="text-sm text-muted-foreground">{shown}</span>
        }
    };
    let empty = move || {
        let query = search.get();
        view! {
            <div class="flex flex-col items-start gap-2">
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
        }
    };
    let row_key = Arc::new(|row: &InboundRouteRow| row.name.clone());
    let grid = if can_read {
        let actions = Arc::new(move |row: &InboundRouteRow| {
            view! { <RowEditButton href=detail(row) /> }.into_any()
        });
        view! {
            <ListGrid
                label="Rotte in entrata"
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
                label="Rotte in entrata"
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
    };
    view! {
        <div class="flex flex-col gap-3">
            {notice}
            {grid}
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

/// Numero chiamato: interruttore "Qualsiasi numero" (`Switch`) o numero
/// preciso. Il valore viaggia nel campo nascosto `did` (`any` oppure il
/// numero).
#[component]
fn DidField(initial: String, error: Signal<Option<ManageError>>) -> impl IntoView {
    let initially_any = initial == ANY_DID;
    let any = RwSignal::new(initially_any);
    let number = RwSignal::new(if initially_any {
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
    // Il clic sull'etichetta arriva al pulsante dello Switch e da lì a questo
    // contenitore: un solo cambio per clic (come `CheckField`).
    view! {
        <fieldset class="flex flex-col gap-3" data-name="DidField">
            <FieldLegend variant=FieldLegendVariant::Label class="mb-1">"Numero chiamato (DID)"</FieldLegend>
            <input type="hidden" name="did" value=initial.clone() prop:value=value />
            <Field variant=FieldVariant::Horizontal class="items-start gap-3">
                <span class="flex pt-0.5" on:click=move |_| any.update(|any| *any = !*any)>
                    <Switch id="field-did-any" checked=initially_any aria_label="Qualsiasi numero" />
                </span>
                <FieldContent>
                    <FieldLabel html_for="field-did-any">"Qualsiasi numero"</FieldLabel>
                    <FieldDescription class="text-xs">{ANY_DID_HINT}</FieldDescription>
                </FieldContent>
            </Field>
            <div class:hidden=move || any.get()>
                <Field class="gap-2" attr:data-invalid=invalid>
                    <FieldLabel html_for="field-did">"Numero"</FieldLabel>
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
                    <FieldDescription attr:id="field-did-hint" class="text-xs">
                        {DID_HINT}
                    </FieldDescription>
                </Field>
            </div>
            {move || message().map(|message| view! { <FieldError>{message}</FieldError> })}
        </fieldset>
    }
    .into_any()
}

/// Id del campo del numero di destinazione di un tipo.
fn destination_field_id(kind: DestinationType) -> &'static str {
    match kind {
        DestinationType::Extension => "field-destination-extension",
        DestinationType::Queue => "field-destination-queue",
        DestinationType::Unsupported => "field-destination-unsupported",
    }
}

/// Destinazione: tipo (interno o coda) e numero scelto dall'elenco del
/// tipo, entrambi con `SelectNative`; senza permesso sul modulo un campo di
/// testo. Il numero viaggia nel campo nascosto `destination_number`.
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
    let kind_value = RwSignal::new(initial_type.value().to_string());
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
        DestinationType::Queue => queue_number,
        DestinationType::Extension | DestinationType::Unsupported => extension_number,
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
        DestinationType::Unsupported => None,
    };
    let type_message = move || field_error(error.get(), "destination_type");
    let number_message = move || field_error(error.get(), "destination_number");
    let invalid = move || {
        if type_message().is_some() || number_message().is_some() {
            "true"
        } else {
            "false"
        }
    };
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
    let change_type = Callback::new(move |event: leptos::ev::Event| {
        let chosen = event_target_value(&event);
        if let Some(choice) = DestinationType::from_value(&chosen) {
            kind.set(choice);
        }
        kind_value.set(chosen);
    });
    let choosers = DestinationType::ALL
        .into_iter()
        .map(|choice| {
            let number = signal_of(choice);
            let initial = number.get_untracked();
            let id = destination_field_id(choice);
            let chooser = match options_of(choice) {
                Some(options) if options.is_empty() => {
                    let (what, section) = match choice {
                        DestinationType::Queue => ("code", "queues"),
                        DestinationType::Extension | DestinationType::Unsupported => {
                            ("interni", "extensions")
                        }
                    };
                    let href = format!("/{tenant}/admin/{section}/new");
                    view! {
                        <Field class="gap-2">
                            <FieldLabel>{choice.label()}</FieldLabel>
                            <p class="flex min-h-9 items-center text-sm text-muted-foreground">
                                {format!("Non ci sono {what}: ")}
                                <a class="ml-1 underline underline-offset-4" href=href rel="external">
                                    "creane prima uno"
                                </a>
                                "."
                            </p>
                        </Field>
                    }
                    .into_any()
                }
                Some(options) => {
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
                    let value = RwSignal::new(initial.clone());
                    let change = Callback::new(move |event: leptos::ev::Event| {
                        let chosen = event_target_value(&event);
                        number.set(chosen.clone());
                        value.set(chosen);
                    });
                    view! {
                        <Field class="gap-2">
                            <FieldLabel html_for=id>{choice.label()}</FieldLabel>
                            <SelectNative id=id value=value.read_only() on_change=change>
                                {items}
                            </SelectNative>
                        </Field>
                    }
                    .into_any()
                }
                None => {
                    let what = match choice {
                        DestinationType::Queue => "delle code: scrivi il numero della coda",
                        DestinationType::Extension | DestinationType::Unsupported => {
                            "degli interni: scrivi il numero dell'interno"
                        }
                    };
                    view! {
                        <Field class="gap-2">
                            <FieldLabel html_for=id>{format!("Numero {}", choice.label().to_lowercase())}</FieldLabel>
                            <Input
                                id=id
                                autocomplete="off"
                                placeholder=if choice == DestinationType::Extension { "100" } else { "500" }
                                attr:value=initial
                                on:input=move |event| number.set(event_target_value(&event))
                            />
                            <FieldDescription class="text-xs">
                                {format!("Non hai accesso all'elenco {what}.")}
                            </FieldDescription>
                        </Field>
                    }
                    .into_any()
                }
            };
            view! { <div class:hidden=move || kind.get() != choice>{chooser}</div> }
        })
        .collect_view();
    view! {
        <fieldset class="flex flex-col gap-3" data-name="DestinationField" data-invalid=invalid>
            <FieldLegend variant=FieldLegendVariant::Label class="mb-1">"Destinazione"</FieldLegend>
            <input type="hidden" name="destination_number" value=initial_sent prop:value=sent />
            <div class="grid gap-3 sm:grid-cols-[9rem_minmax(0,1fr)]">
                <Field class="gap-2">
                    <FieldLabel html_for="field-destination_type">"Tipo"</FieldLabel>
                    <SelectNative
                        id="field-destination_type"
                        name="destination_type"
                        value=kind_value.read_only()
                        on_change=change_type
                    >
                        {type_options}
                    </SelectNative>
                </Field>
                <div>{choosers}</div>
            </div>
            <FieldDescription class="text-xs">
                "L'interno che squilla o la coda che distribuisce la chiamata."
            </FieldDescription>
            {move || type_message().map(|message| view! { <FieldError>{message}</FieldError> })}
            {move || number_message().map(|message| view! { <FieldError>{message}</FieldError> })}
        </fieldset>
    }
    .into_any()
}

/// Campi del modulo di una rotta in entrata, nella griglia a due colonne.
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
    view! {
        <TenantShell>
            <div class="flex flex-col gap-3">
                <Suspense fallback=Loading>
                    {move || {
                        let tenant = tenant.clone();
                        Suspend::new(async move {
                            match options.await {
                                Ok(options) => {
                                    view! { <InboundRouteNewForm options=options tenant=tenant /> }.into_any()
                                }
                                Err(error) => {
                                    view! {
                                        <PageHeader title="Nuova rotta in entrata" />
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

/// Pagina "Nuova rotta in entrata": intestazione con Salva e Annulla e il
/// modulo.
#[component]
pub fn InboundRouteNewForm(options: InboundFormOptions, tenant: String) -> impl IntoView {
    let create = ServerAction::<InboundRouteCreate>::new();
    let hydrated = use_hydrated();
    let error = Signal::derive(move || create.value().get().and_then(Result::err));
    let list_href = format!("/{tenant}/admin/inbound-routes");
    let alert_tenant = tenant.clone();
    let values = InboundValues {
        name: String::new(),
        trunk: String::new(),
        did: ANY_DID.to_string(),
        destination_type: DestinationType::Extension,
        destination_number: String::new(),
    };
    view! {
        <EditPageHeader
            title="Nuova rotta in entrata"
            form=FORM
            cancel_href=list_href
            pending=create.pending()
            disabled=Signal::derive(move || !hydrated.get())
        />
        <NoScriptNotice />
        <ActionForm action=create attr:id=FORM>
            <SectionCard title="Dati della rotta">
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
                    <InboundFields values=values options=options editing=false tenant=tenant error=error />
                </div>
            </SectionCard>
        </ActionForm>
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
    } else if query.get("regole").is_some() {
        Some("Regole salvate.")
    } else if query.get("ordine").is_some() {
        Some("Ordine delle regole salvato.")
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
    let rules = {
        let (tenant, name) = (tenant.clone(), name.clone());
        Resource::new(
            || (),
            move |_| inbound_route_rules(tenant.clone(), name.clone()),
        )
    };
    let schedules = can_write.then(|| {
        let tenant = tenant.clone();
        Resource::new(|| (), move |_| schedules_list(tenant.clone()))
    });
    view! {
        <TenantShell>
            <div class="flex flex-col gap-3">
                <Suspense fallback=Loading>
                    {move || {
                        let tenant = tenant.clone();
                        let name = name.clone();
                        let title = title.clone();
                        Suspend::new(async move {
                            let detail = detail.await;
                            let options = match options {
                                Some(options) => Some(options.await),
                                None => None,
                            };
                            let rules = rules_outcome(rules.await);
                            let schedules = match schedules {
                                Some(schedules) => schedule_names(schedules.await),
                                None => None,
                            };
                            match detail {
                                Ok(Some(route)) => {
                                    view! {
                                        <InboundRouteEditor
                                            route=route
                                            options=options
                                            tenant=tenant
                                            notice=notice
                                            rules=rules
                                            schedules=schedules
                                        />
                                    }
                                        .into_any()
                                }
                                Ok(None) => {
                                    view! {
                                        <PageHeader title=title />
                                        <EmptyState
                                            title="Rotta inesistente"
                                            description=format!(
                                                "La rotta {name} non esiste: potrebbe essere stata eliminata.",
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

/// Pagina di una rotta esistente: con `Scrittura` "Modifica rotta in
/// entrata …" con Salva e Annulla in alto, il modulo e l'eliminazione
/// sotto; senza, gli stessi dati in sola lettura.
#[component]
pub fn InboundRouteEditor(
    route: InboundRouteRow,
    /// Opzioni del modulo: `Some` solo con `Scrittura`.
    options: Option<Result<InboundFormOptions, ManageError>>,
    tenant: String,
    /// Esito dall'URL (creata, salvata, regole salvate, ordine salvato).
    #[prop(optional_no_strip)]
    notice: Option<&'static str>,
    /// Regole orarie (`inbound_route_rules`); senza, la scheda non compare.
    #[prop(optional_no_strip)]
    rules: Option<Result<InboundRulesView, ManageError>>,
    /// Orari da scegliere nelle regole: solo con `Scrittura`.
    #[prop(optional_no_strip)]
    schedules: Option<Vec<String>>,
) -> impl IntoView {
    let name = route.name.clone();
    let notice = notice.map(|message| view! { <SuccessNotice message=message /> });
    let warning = view! { <TrunkWarning state=route.trunk_state trunk=route.trunk.clone() /> };
    let rules_card = move |choices: Option<InboundRuleChoices>, tenant: String, route: String| {
        rules.map(|rules| match rules {
            Ok(rules) => {
                view! { <InboundRulesCard rules=rules route=route tenant=tenant choices=choices /> }
                    .into_any()
            }
            Err(error) => view! { <ErrorAlert error=error tenant=tenant /> }.into_any(),
        })
    };
    let options = match options {
        Some(Ok(options)) => options,
        other => {
            let error = other.and_then(Result::err);
            return view! {
                <PageHeader title=format!("Rotta in entrata {name}") />
                {notice}
                {error.map(|error| view! { <ErrorAlert error=error tenant=tenant.clone() /> })}
                {warning}
                <InboundReadCard route=route.clone() tenant=tenant.clone() />
                {rules_card(None, tenant.clone(), name.clone())}
            }
            .into_any();
        }
    };
    let choices = schedules.map(|schedules| InboundRuleChoices {
        schedules,
        extensions: options.extensions.clone(),
        queues: options.queues.clone(),
    });
    let rules_card = rules_card(choices, tenant.clone(), name.clone());
    let update = ServerAction::<InboundRouteUpdate>::new();
    let hydrated = use_hydrated();
    let error = Signal::derive(move || update.value().get().and_then(Result::err));
    let alert_tenant = tenant.clone();
    let values = InboundValues {
        name: route.name.clone(),
        trunk: route.trunk.clone(),
        did: route.did.clone(),
        destination_type: route.destination_type,
        destination_number: route.destination_number.clone(),
    };
    let (form_tenant, fields_tenant) = (tenant.clone(), tenant.clone());
    view! {
        <EditPageHeader
            title=format!("Modifica rotta in entrata {name}")
            form=FORM
            cancel_href=format!("/{tenant}/admin/inbound-routes")
            pending=update.pending()
            disabled=Signal::derive(move || !hydrated.get())
        />
        {notice}
        {warning}
        <ActionForm action=update attr:id=FORM>
            <SectionCard title="Dati della rotta" description="Le modifiche valgono dopo il salvataggio, dalla prossima chiamata.">
                <div class=FORM_GRID>
                    <input type="hidden" name="tenant" value=form_tenant />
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
                    <InboundFields values=values options=options editing=true tenant=fields_tenant error=error />
                </div>
            </SectionCard>
            <NoScriptNotice />
        </ActionForm>
        {rules_card}
        <InboundDeleteCard name=name.clone() tenant=tenant.clone() />
    }
    .into_any()
}

/// Rotta in sola lettura.
#[component]
fn InboundReadCard(route: InboundRouteRow, tenant: String) -> impl IntoView {
    let link = can_open(&current_permissions(), route.destination_type);
    let destination = destination_cell(&tenant, &route, link);
    view! {
        <SectionCard title="Dati della rotta">
            <dl class="grid gap-3 sm:grid-cols-3">
                <DetailItem label="Trunk">
                    <span class="font-mono">{route.trunk.clone()}</span>
                </DetailItem>
                <DetailItem label="Numero chiamato">{did_label(&route.did)}</DetailItem>
                <DetailItem label="Destinazione">{destination}</DetailItem>
            </dl>
        </SectionCard>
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
