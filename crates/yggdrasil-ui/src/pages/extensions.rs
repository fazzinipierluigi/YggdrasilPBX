//! Pagine degli interni del tenant: elenco con ricerca, ordinamento, stato
//! di registrazione e chiamate in corso; creazione con le credenziali SIP
//! mostrate una sola volta; dettaglio con modifica, rigenerazione della
//! password SIP ed eliminazione.

use crate::components::ui::alert_dialog::{
    AlertDialog, AlertDialogBody, AlertDialogClose, AlertDialogContent, AlertDialogDescription,
    AlertDialogFooter, AlertDialogHeader, AlertDialogTitle, AlertDialogTrigger,
};
use crate::components::ui::button::{Button, ButtonSize, ButtonVariant};
use crate::components::ui::card::{
    Card, CardContent, CardDescription, CardHeader, CardSize, CardTitle,
};
use crate::components::ui::dialog::use_dialog_trigger_id;
use crate::pages::manage::{
    CopyField, CredentialsPanel, DeleteCard, DetailItem, EditPageHeader, EmptyState, ErrorAlert,
    FORM_GRID, GridColumn, InfoNotice, ListGrid, Loading, NewButton, NoScriptNotice, Polled,
    ReadOnlyField, RegistrationBadge, RowEditButton, SearchBox, SectionCard, Sort, SortColumn,
    SuccessNotice, TextField, clear_search_href, general_error, grid_sort, link_button_class,
    matches_search, notice_identifier, polled, shown_label, use_hydrated,
};
use crate::pages::{PageHeader, TenantShell, path_param};
use crate::server::{
    AccessLevel, CallsAvailability, ExtensionCreate, ExtensionDelete, ExtensionDetail,
    ExtensionList, ExtensionRegeneratePassword, ExtensionRow, ExtensionUpdate, ExtensionUsage,
    ManageError, RegistrationState, current_permissions, extension_blockers, extension_get,
    extensions_list,
};
use icons::Phone;
use leptos::form::ActionForm;
use leptos::prelude::*;
use leptos_router::hooks::use_query_map;
use std::sync::Arc;

/// Campi del modulo di un interno (per separare gli errori da mostrare in
/// cima da quelli accanto ai campi).
const FIELDS: &[&str] = &["number", "display_name", "outbound_caller_id"];

pub const NUMBER_HINT: &str = "Il numero breve da comporre per chiamarlo, per esempio 100: lettere, cifre e _, al massimo 64 caratteri, e diverso da new. Non si potrà cambiare.";
pub const NAME_HINT: &str =
    "Il nome mostrato sugli altri telefoni quando questo interno chiama, per esempio Reception.";
pub const CALLER_ID_HINT: &str = "Il numero presentato a chi riceve le chiamate esterne di questo interno, per esempio +390212345678 (cifre e +, al massimo 20). Se vuoto vale quello della rotta in uscita o del trunk.";

/// Righe da mostrare: quelle che corrispondono alla ricerca (numero, nome,
/// CallerID), nell'ordine scelto.
pub fn visible_extensions(rows: &[ExtensionRow], query: &str, sort: Sort) -> Vec<ExtensionRow> {
    let mut visible: Vec<ExtensionRow> = rows
        .iter()
        .filter(|row| {
            matches_search(
                query,
                &[
                    &row.number,
                    &row.display_name,
                    row.outbound_caller_id.as_deref().unwrap_or_default(),
                ],
            )
        })
        .cloned()
        .collect();
    visible
        .sort_by(|a, b| sort.compare((&a.number, &a.display_name), (&b.number, &b.display_name)));
    visible
}

/// "1 registrato su 3", "2 registrati su 3".
pub fn registered_label(registered: usize, total: usize) -> String {
    let word = if registered == 1 {
        "registrato"
    } else {
        "registrati"
    };
    format!("{registered} {word} su {total}")
}

/// Elenco (`Extensions: Elenco`).
///
/// La griglia si costruisce una volta: gli aggiornamenti periodici cambiano
/// solo le righe (`rows`), così i menu aperti e le colonne fissate o
/// nascoste restano come sono.
#[component]
pub fn ExtensionsPage() -> impl IntoView {
    let tenant = path_param("tenant");
    let can_write = current_permissions().extensions >= AccessLevel::Scrittura;
    let query = use_query_map().read_untracked();
    let search = RwSignal::new(query.get("q").unwrap_or_default());
    let sort = RwSignal::new(Sort::from_query(query.get("ordine").as_deref()));
    let deleted = notice_identifier(query.get("eliminato"));
    let data = {
        let tenant = tenant.clone();
        polled(move || extensions_list(tenant.clone()))
    };
    // L'ultimo elenco letto: quello appena arrivato o, se l'aggiornamento è
    // fallito, l'ultimo valido.
    let list = Signal::derive(move || match data.resource.get() {
        Some(Ok(list)) => Some(list),
        _ => data.last_valid.get(),
    });
    let new_href = format!("/{tenant}/admin/extensions/new");
    let actions = can_write
        .then(|| view! { <NewButton href=new_href.clone() label="Nuovo interno" /> }.into_any());
    let error_tenant = tenant.clone();
    let grid_tenant = tenant.clone();
    view! {
        <TenantShell>
            <div class="flex flex-col gap-3">
                <PageHeader
                    title="Interni"
                    description="I telefoni del centralino: numero breve e credenziali SIP con cui il telefono si registra."
                    actions=actions
                />
                {deleted.map(|number| view! { <SuccessNotice message=format!("Interno {number} eliminato.") /> })}
                <Transition fallback=Loading>
                    {move || {
                        data.resource
                            .get()
                            .and_then(Result::err)
                            .map(|error| view! { <ErrorAlert error=error tenant=error_tenant.clone() /> })
                    }}
                    <Show
                        when=move || list.with(|list| list.as_ref().is_some_and(|list| !list.rows.is_empty()))
                        fallback={
                            let new_href = new_href.clone();
                            move || {
                                let loaded = list.with(Option::is_some);
                                loaded.then(|| view! { <NoExtensions new_href=new_href.clone() can_write=can_write /> })
                            }
                        }
                    >
                        <ExtensionGrid list=list search=search sort=sort tenant=grid_tenant.clone() />
                    </Show>
                </Transition>
            </div>
        </TenantShell>
    }
    .into_any()
}

/// Stato vuoto dell'elenco degli interni.
#[component]
fn NoExtensions(new_href: String, can_write: bool) -> impl IntoView {
    let action =
        can_write.then(|| view! { <NewButton href=new_href label="Nuovo interno" /> }.into_any());
    let description = if can_write {
        "Crea il primo interno: riceverai le credenziali SIP da inserire nel telefono."
    } else {
        "Non ci sono ancora interni. Chiedi a un amministratore di crearli."
    };
    view! {
        <EmptyState
            title="Nessun interno"
            description=description
            icon=view! { <Phone /> }.into_any()
            action=action
        />
    }
    .into_any()
}

/// Griglia degli interni con ricerca, conteggi e stato di registrazione.
#[component]
fn ExtensionGrid(
    list: Signal<Option<ExtensionList>>,
    search: RwSignal<String>,
    sort: RwSignal<Sort>,
    tenant: String,
) -> impl IntoView {
    let initial = list.get_untracked();
    let show_calls = initial
        .as_ref()
        .is_some_and(|list| list.calls != CallsAvailability::Hidden);
    let can_read = current_permissions().extensions >= AccessLevel::Lettura;
    let all_rows = move || {
        list.with(|list| {
            list.as_ref()
                .map(|list| list.rows.clone())
                .unwrap_or_default()
        })
    };
    let rows = Signal::derive(move || visible_extensions(&all_rows(), &search.get(), sort.get()));
    let total = move || list.with(|list| list.as_ref().map_or(0, |list| list.rows.len()));
    let shown = move || shown_label(rows.with(Vec::len), total(), "interno", "interni");
    let registration_note = move || {
        list.with(|list| match list {
            Some(list) if list.registration_available => {
                let registered = list
                    .rows
                    .iter()
                    .filter(|row| row.registration == RegistrationState::Registered)
                    .count();
                registered_label(registered, list.rows.len())
            }
            _ => crate::pages::manage::REGISTRATION_UNAVAILABLE.to_string(),
        })
    };
    let calls_state = move || list.with(|list| list.as_ref().map(|list| list.calls));
    let calls_unavailable = move || calls_state() == Some(CallsAvailability::Unavailable);

    let mut columns = vec![
        GridColumn::new("number", "Numero", 130)
            .primary()
            .pinned()
            .sortable(grid_sort(sort, search, SortColumn::Number))
            .class("font-mono"),
        GridColumn::new("name", "Nome", 200)
            .grow()
            .hideable()
            .sortable(grid_sort(sort, search, SortColumn::Name)),
        GridColumn::new("caller_id", "CallerID in uscita", 180)
            .hideable()
            .class("font-mono"),
        GridColumn::new("registration", "Registrazione", 170).hideable(),
    ];
    if show_calls {
        columns.push(
            GridColumn::new("calls", "Chiamate in corso", 190)
                .hideable()
                .class("tabular-nums"),
        );
    }
    let cell = Arc::new(
        move |row: &ExtensionRow, column: &'static str| match column {
            "number" => row.number.clone().into_any(),
            "name" => row.display_name.clone().into_any(),
            "caller_id" => row
                .outbound_caller_id
                .clone()
                .unwrap_or_else(|| "—".to_string())
                .into_any(),
            "registration" => view! { <RegistrationBadge state=row.registration /> }.into_any(),
            _ => match (calls_state(), row.active_calls) {
                (Some(CallsAvailability::Known), Some(count)) if count > 0 => count.to_string(),
                (Some(CallsAvailability::Known), _) => "—".to_string(),
                _ => "n/d".to_string(),
            }
            .into_any(),
        },
    );
    let detail = {
        let tenant = tenant.clone();
        move |row: &ExtensionRow| format!("/{tenant}/admin/extensions/{}", row.number)
    };
    let row_href = {
        let detail = detail.clone();
        Arc::new(move |row: &ExtensionRow| can_read.then(|| detail(row)))
    };
    let row_actions =
        Arc::new(move |row: &ExtensionRow| view! { <RowEditButton href=detail(row) /> }.into_any());
    let toolbar = move || {
        view! {
            <SearchBox search=search sort=sort placeholder="Cerca per numero, nome o CallerID" />
            <span data-name="ListCount" class="text-sm text-muted-foreground">{shown}</span>
            <span data-name="RegistrationSummary" class="text-sm text-muted-foreground">
                {registration_note}
            </span>
        }
    };
    let empty = move || {
        let query = search.get();
        view! {
            <div class="flex flex-col items-start gap-2">
                <span>{format!("Nessun interno corrisponde a «{}».", query.trim())}</span>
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
    view! {
        <div class="flex flex-col gap-2">
            {move || {
                calls_unavailable()
                    .then(|| {
                        view! { <InfoNotice message="Chiamate in corso non disponibili: Asterisk non risponde." /> }
                    })
            }}
            {if can_read {
                view! {
                    <ListGrid
                        label="Interni"
                        columns=columns
                        rows=rows
                        row_key=Arc::new(|row: &ExtensionRow| row.number.clone())
                        cell=cell
                        row_href=row_href
                        actions=row_actions
                        toolbar=toolbar
                        empty=empty
                    />
                }
                    .into_any()
            } else {
                view! {
                    <ListGrid
                        label="Interni"
                        columns=columns
                        rows=rows
                        row_key=Arc::new(|row: &ExtensionRow| row.number.clone())
                        cell=cell
                        row_href=row_href
                        toolbar=toolbar
                        empty=empty
                    />
                }
                    .into_any()
            }}
        </div>
    }
    .into_any()
}

/// Id del modulo di un interno (il pulsante "Salva" dell'intestazione lo
/// invia da fuori).
const FORM: &str = "extension-form";

/// Disposizione delle pagine di un interno: dati (ed eliminazione sotto) a
/// sinistra, stato e credenziali in una colonna stretta a destra sugli
/// schermi larghi; una colonna sola su quelli stretti.
///
/// La seconda riga (eliminazione) prende lo spazio che la colonna di destra,
/// più alta, aggiunge: così l'eliminazione resta attaccata ai dati.
pub const EDIT_LAYOUT: &str =
    "grid items-start gap-3 xl:grid-cols-[minmax(0,1fr)_24rem] xl:grid-rows-[auto_1fr]";

/// Creazione (`Extensions: Scrittura`): dopo il salvataggio la pagina
/// mostra le credenziali SIP una sola volta.
#[component]
pub fn ExtensionNewPage() -> impl IntoView {
    let tenant = path_param("tenant");
    let create = ServerAction::<ExtensionCreate>::new();
    let hydrated = use_hydrated();
    let pending = create.pending();
    let error = Signal::derive(move || create.value().get().and_then(Result::err));
    let created = Signal::derive(move || create.value().get().and_then(Result::ok));
    let list_href = format!("/{tenant}/admin/extensions");
    let new_href = format!("/{tenant}/admin/extensions/new");
    let alert_tenant = tenant.clone();
    let done_tenant = tenant.clone();
    view! {
        <TenantShell>
            <div class="flex flex-col gap-3">
                <EditPageHeader
                    title="Nuovo interno"
                    form=FORM
                    cancel_href=list_href.clone()
                    pending=pending
                    disabled=Signal::derive(move || !hydrated.get())
                    done=Signal::derive(move || created.get().is_some())
                />
                <NoScriptNotice />
                <div class:hidden=move || created.get().is_some()>
                    <ActionForm action=create attr:id=FORM>
                        <SectionCard
                            title="Dati dell'interno"
                            description="Dopo la creazione vedrai le credenziali SIP per configurare il telefono: la password verrà mostrata una sola volta."
                        >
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
                                <TextField
                                    name="number"
                                    label="Numero"
                                    required=true
                                    autofocus=true
                                    pattern="[A-Za-z0-9_]{1,64}"
                                    maxlength=64
                                    placeholder="100"
                                    hint=NUMBER_HINT
                                    error=error
                                />
                                <TextField
                                    name="display_name"
                                    label="Nome"
                                    placeholder="Reception"
                                    hint=NAME_HINT
                                    error=error
                                />
                                <TextField
                                    name="outbound_caller_id"
                                    label="CallerID in uscita"
                                    pattern="[0-9+]{1,20}"
                                    maxlength=20
                                    placeholder="+390212345678"
                                    hint=CALLER_ID_HINT
                                    error=error
                                />
                            </div>
                        </SectionCard>
                    </ActionForm>
                </div>
                {move || {
                    created
                        .get()
                        .map(|credentials| {
                            let detail_href = format!(
                                "/{}/admin/extensions/{}",
                                done_tenant,
                                credentials.number,
                            );
                            let title = format!("Interno {} creato", credentials.number);
                            let back_href = format!("/{done_tenant}/admin/extensions");
                            let again_href = new_href.clone();
                            view! {
                                <Card size=CardSize::Sm>
                                    <CardHeader>
                                        <CardTitle>{title}</CardTitle>
                                        <CardDescription>
                                            "Inserisci queste credenziali nel telefono o nel softphone dell'interno."
                                        </CardDescription>
                                    </CardHeader>
                                    <CardContent>
                                        <div class="flex flex-col gap-4">
                                            <CredentialsPanel credentials=credentials />
                                            <div class="flex flex-wrap gap-2">
                                                <a href=detail_href rel="external" class=link_button_class(ButtonVariant::Default)>
                                                    "Vai all'interno"
                                                </a>
                                                <a href=again_href rel="external" class=link_button_class(ButtonVariant::Outline)>
                                                    "Crea un altro interno"
                                                </a>
                                                <a href=back_href rel="external" class=link_button_class(ButtonVariant::Ghost)>
                                                    "Torna all'elenco"
                                                </a>
                                            </div>
                                        </div>
                                    </CardContent>
                                </Card>
                            }
                        })
                }}
            </div>
        </TenantShell>
    }
    .into_any()
}

/// Dettaglio e modifica (`Extensions: Lettura`; modifica, rigenerazione
/// della password ed eliminazione richiedono `Scrittura`).
#[component]
pub fn ExtensionDetailPage() -> impl IntoView {
    let tenant = path_param("tenant");
    let number = path_param("number");
    let can_write = current_permissions().extensions >= AccessLevel::Scrittura;
    let title = format!("Interno {number}");
    let detail = {
        let (tenant, number) = (tenant.clone(), number.clone());
        Resource::new(
            || (),
            move |_| extension_get(tenant.clone(), number.clone()),
        )
    };
    let blockers = can_write.then(|| {
        let (tenant, number) = (tenant.clone(), number.clone());
        Resource::new(
            || (),
            move |_| extension_blockers(tenant.clone(), number.clone()),
        )
    });
    let status = {
        let (tenant, number) = (tenant.clone(), number.clone());
        polled(move || extension_get(tenant.clone(), number.clone()))
    };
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
                            match detail {
                                Ok(Some(detail)) => {
                                    view! {
                                        <ExtensionEditor
                                            detail=detail
                                            blockers=blockers
                                            tenant=tenant
                                            can_write=can_write
                                            status=status
                                        />
                                    }
                                        .into_any()
                                }
                                Ok(None) => {
                                    view! {
                                        <PageHeader title=title />
                                        <EmptyState
                                            title="Interno inesistente"
                                            description=format!(
                                                "L'interno {number} non esiste: potrebbe essere stato eliminato.",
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

/// Pagina di un interno esistente: con `Scrittura` "Modifica interno …"
/// con Salva e Annulla in alto, i dati, lo stato, le credenziali SIP e
/// l'eliminazione in fondo; senza, gli stessi dati in sola lettura.
#[component]
pub fn ExtensionEditor(
    detail: ExtensionDetail,
    blockers: Option<Result<ExtensionUsage, ManageError>>,
    tenant: String,
    can_write: bool,
    status: Polled<Option<ExtensionDetail>>,
) -> impl IntoView {
    let number = detail.number.clone();
    let list_href = format!("/{tenant}/admin/extensions");
    let side = view! {
        <div class="flex flex-col gap-3 xl:col-start-2 xl:row-span-2 xl:row-start-1">
            <StatusCard status=status initial=detail.clone() />
            <SipCard detail=detail.clone() tenant=tenant.clone() can_write=can_write />
        </div>
    };
    if !can_write {
        return view! {
            <PageHeader title=format!("Interno {number}") description=detail.display_name.clone() />
            <div class=EDIT_LAYOUT>
                <ExtensionReadCard detail=detail.clone() />
                {side}
            </div>
        }
        .into_any();
    }
    let update = ServerAction::<ExtensionUpdate>::new();
    let hydrated = use_hydrated();
    // Il nome accanto al titolo segue l'ultimo salvataggio.
    let name = RwSignal::new(detail.display_name.clone());
    view! {
        <EditPageHeader
            title=format!("Modifica interno {number}")
            subtitle=Signal::derive(move || name.get())
            form=FORM
            cancel_href=list_href
            pending=update.pending()
            disabled=Signal::derive(move || !hydrated.get())
        />
        <div class=EDIT_LAYOUT>
            <ExtensionEditCard detail=detail.clone() tenant=tenant.clone() name=name update=update />
            {side}
            <div class="xl:col-start-1">
                <ExtensionDeleteCard number=number.clone() tenant=tenant.clone() blockers=blockers />
            </div>
        </div>
    }
    .into_any()
}

/// Stato di registrazione e chiamate in corso, aggiornati periodicamente.
#[component]
fn StatusCard(status: Polled<Option<ExtensionDetail>>, initial: ExtensionDetail) -> impl IntoView {
    let current = move || {
        match status.resource.get() {
            Some(Ok(Some(detail))) => Some(detail),
            _ => status.last_valid.get().flatten(),
        }
        .unwrap_or_else(|| initial.clone())
    };
    view! {
        <SectionCard title="Stato" description="Si aggiorna da solo ogni pochi secondi.">
            <Transition fallback=Loading>
                {move || {
                    let detail = current();
                    let calls = match (detail.calls, detail.active_calls) {
                        (CallsAvailability::Known, Some(count)) => Some(count.to_string()),
                        (CallsAvailability::Unavailable, _) => {
                            Some("non disponibili (Asterisk non risponde)".to_string())
                        }
                        _ => None,
                    };
                    view! {
                        <dl class="grid grid-cols-2 gap-3">
                            <DetailItem label="Registrazione del telefono">
                                <RegistrationBadge state=detail.registration />
                            </DetailItem>
                            {calls
                                .map(|calls| {
                                    view! {
                                        <DetailItem label="Chiamate in corso">
                                            <span data-name="ActiveCalls">{calls}</span>
                                        </DetailItem>
                                    }
                                })}
                        </dl>
                    }
                }}
            </Transition>
        </SectionCard>
    }
    .into_any()
}

/// Dati dell'interno in sola lettura (senza `Scrittura`).
#[component]
fn ExtensionReadCard(detail: ExtensionDetail) -> impl IntoView {
    view! {
        <SectionCard title="Dati dell'interno">
            <dl class="grid gap-3 sm:grid-cols-3">
                <DetailItem label="Numero">
                    <span class="font-mono">{detail.number}</span>
                </DetailItem>
                <DetailItem label="Nome">{detail.display_name}</DetailItem>
                <DetailItem label="CallerID in uscita">
                    <span class="font-mono">{detail.outbound_caller_id.unwrap_or_else(|| "—".to_string())}</span>
                </DetailItem>
            </dl>
        </SectionCard>
    }
    .into_any()
}

/// Modulo di modifica di nome e CallerID (inviato dal pulsante "Salva"
/// dell'intestazione).
#[component]
fn ExtensionEditCard(
    detail: ExtensionDetail,
    tenant: String,
    name: RwSignal<String>,
    update: ServerAction<ExtensionUpdate>,
) -> impl IntoView {
    let pending = update.pending();
    // Nome inviato, applicato al sottotitolo quando il salvataggio riesce.
    let sent: StoredValue<Option<String>> = StoredValue::new(None);
    Effect::new(move |_| {
        if let Some(input) = update.input().get() {
            sent.set_value(Some(input.display_name));
        }
    });
    Effect::new(move |_| {
        if matches!(update.value().get(), Some(Ok(())))
            && let Some(saved) = sent.get_value()
        {
            name.set(saved);
        }
    });
    let error = Signal::derive(move || update.value().get().and_then(Result::err));
    let saved = move || !pending.get() && matches!(update.value().get(), Some(Ok(())));
    let alert_tenant = tenant.clone();
    view! {
        <ActionForm action=update attr:id=FORM>
            <SectionCard title="Dati dell'interno">
                <div class=FORM_GRID>
                    <input type="hidden" name="tenant" value=tenant />
                    <input type="hidden" name="number" value=detail.number.clone() />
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
                    <ReadOnlyField
                        label="Numero"
                        value=detail.number.clone()
                        hint="Il numero non si può cambiare: per un numero diverso crea un nuovo interno."
                    />
                    <TextField
                        name="display_name"
                        label="Nome"
                        value=detail.display_name.clone()
                        hint=NAME_HINT
                        error=error
                    />
                    <TextField
                        name="outbound_caller_id"
                        label="CallerID in uscita"
                        value=detail.outbound_caller_id.clone().unwrap_or_default()
                        pattern="[0-9+]{1,20}"
                        maxlength=20
                        placeholder="+390212345678"
                        hint=CALLER_ID_HINT
                        error=error
                    />
                </div>
            </SectionCard>
            <NoScriptNotice />
        </ActionForm>
    }
    .into_any()
}

/// Credenziali SIP senza la password (che non si rilegge) e, con
/// `Scrittura`, la rigenerazione con conferma.
#[component]
fn SipCard(detail: ExtensionDetail, tenant: String, can_write: bool) -> impl IntoView {
    let server = detail
        .sip_server
        .clone()
        .unwrap_or_else(|| "l'indirizzo di questo server".to_string());
    view! {
        <SectionCard
            title="Credenziali SIP"
            description="La password non viene mai mostrata dopo la creazione. Se l'hai persa o vuoi cambiarla, rigenerala."
        >
            <div class="flex flex-col gap-3">
                <CopyField label="Nome utente" id="sip-username-current" value=detail.sip_username.clone() />
                <CopyField
                    label="Server (dominio SIP)"
                    id="sip-server-current"
                    value=server
                    copy=detail.sip_server.is_some()
                />
                <dl class="grid grid-cols-2 gap-3">
                    <DetailItem label="Porta">
                        <span class="font-mono">{format!("{} (UDP o TCP)", detail.sip_port)}</span>
                    </DetailItem>
                    <DetailItem label="Password">
                        <span class="text-muted-foreground">"Non visualizzabile"</span>
                    </DetailItem>
                </dl>
                {can_write
                    .then(|| view! { <RegeneratePassword number=detail.number.clone() tenant=tenant.clone() /> })}
            </div>
        </SectionCard>
    }
    .into_any()
}

/// Pulsante "Rigenera password SIP" con la conferma e, dopo, le nuove
/// credenziali (una sola volta).
#[component]
fn RegeneratePassword(number: String, tenant: String) -> impl IntoView {
    let regenerate = ServerAction::<ExtensionRegeneratePassword>::new();
    let hydrated = use_hydrated();
    let pending = regenerate.pending();
    let fresh = move || regenerate.value().get().and_then(Result::ok);
    let error = move || regenerate.value().get().and_then(Result::err);
    let question = format!("Rigenerare la password SIP dell'interno {number}?");
    let alert_tenant = tenant.clone();
    view! {
        <div class="flex flex-col gap-3">
            <AlertDialog>
                <AlertDialogTrigger variant=ButtonVariant::Outline size=ButtonSize::Sm class="w-fit">
                    "Rigenera password SIP"
                </AlertDialogTrigger>
                <AlertDialogContent class="max-w-lg">
                    <AlertDialogBody>
                        <AlertDialogHeader>
                            <AlertDialogTitle>{question}</AlertDialogTitle>
                            <AlertDialogDescription>{REGENERATE_DESCRIPTION}</AlertDialogDescription>
                        </AlertDialogHeader>
                        <AlertDialogFooter>
                            <AlertDialogClose>"Annulla"</AlertDialogClose>
                            <ActionForm action=regenerate>
                                <input type="hidden" name="tenant" value=tenant />
                                <input type="hidden" name="number" value=number />
                                <Button
                                    attr:r#type="submit"
                                    attr:data-dialog-close=use_dialog_trigger_id()
                                    attr:disabled=move || !hydrated.get() || pending.get()
                                >
                                    "Rigenera password"
                                </Button>
                            </ActionForm>
                        </AlertDialogFooter>
                    </AlertDialogBody>
                </AlertDialogContent>
            </AlertDialog>
            {move || pending.get().then(|| view! { <InfoNotice message="Rigenerazione in corso…" /> })}
            {move || error().map(|error| view! { <ErrorAlert error=error tenant=alert_tenant.clone() /> })}
            {move || fresh().map(|credentials| view! { <CredentialsPanel credentials=credentials /> })}
        </div>
    }
    .into_any()
}

/// Conseguenze dell'eliminazione di un interno.
pub const DELETE_DESCRIPTION: &str = "Eliminare l'interno cancella le sue credenziali: il telefono non potrà più registrarsi né chiamare.";

/// Conseguenze della rigenerazione della password SIP.
pub const REGENERATE_DESCRIPTION: &str = "Il telefono configurato con la password attuale smetterà di registrarsi finché non inserisci quella nuova. La nuova password verrà mostrata una sola volta.";

/// Avviso (che non blocca) della conferma d'eliminazione: le code di cui
/// l'interno è membro. Le code si nominano solo a chi le vede
/// (`Queues: Elenco`), agli altri quante sono.
pub fn delete_warning(blockers: &ExtensionUsage) -> Option<String> {
    if !blockers.queues.is_empty() {
        Some(format!(
            "È membro delle code: {}. Nelle code resterà come interno inesistente finché non lo togli.",
            blockers.queues.join(", ")
        ))
    } else if blockers.hidden_queues > 0 {
        let queues = if blockers.hidden_queues == 1 {
            "una coda che non puoi vedere".to_string()
        } else {
            format!("{} code che non puoi vedere", blockers.hidden_queues)
        };
        Some(format!(
            "È membro di {queues}. Nelle code resterà come interno inesistente finché non lo togli."
        ))
    } else {
        None
    }
}

/// Eliminazione con conferma ed elenco delle rotte che la bloccano.
#[component]
fn ExtensionDeleteCard(
    number: String,
    tenant: String,
    blockers: Option<Result<ExtensionUsage, ManageError>>,
) -> impl IntoView {
    let delete = ServerAction::<ExtensionDelete>::new();
    let hydrated = use_hydrated();
    let pending = delete.pending();
    let error = Signal::derive(move || delete.value().get().and_then(Result::err));
    // Rotte non lette: il dialogo chiede conferma e il server rifiuta
    // comunque l'eliminazione bloccata, con l'elenco.
    let blockers = blockers.and_then(Result::ok).unwrap_or_default();
    let warning = delete_warning(&blockers);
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
                        "Elimina interno"
                    </Button>
                </ActionForm>
            }
        }
    };
    view! {
        <DeleteCard
            title="Elimina interno"
            description=DELETE_DESCRIPTION
            question=format!("Eliminare l'interno {number}?")
            blockers=blockers.routes
            hidden_blockers=blockers.hidden_routes
            link_routes=link_routes
            warning=warning
            tenant=tenant
            subject="l'interno"
            confirm=confirm
            error=error
        />
    }
    .into_any()
}
