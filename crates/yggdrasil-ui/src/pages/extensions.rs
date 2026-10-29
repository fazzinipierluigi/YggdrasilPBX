//! Pagine degli interni del tenant: elenco con ricerca, ordinamento, stato
//! di registrazione e chiamate in corso; creazione con le credenziali SIP
//! mostrate una sola volta; dettaglio con modifica, rigenerazione della
//! password SIP ed eliminazione.

use crate::components::ui::alert_dialog::{
    AlertDialog, AlertDialogBody, AlertDialogClose, AlertDialogContent, AlertDialogDescription,
    AlertDialogFooter, AlertDialogHeader, AlertDialogTitle, AlertDialogTrigger,
};
use crate::components::ui::button::{Button, ButtonVariant};
use crate::components::ui::card::{Card, CardContent, CardDescription, CardHeader, CardTitle};
use crate::components::ui::dialog::use_dialog_trigger_id;
use crate::components::ui::table::{
    Table, TableBody, TableCell, TableHead, TableHeader, TableRow, TableWrapper,
};
use crate::pages::manage::{
    BackLink, CopyButton, CredentialsPanel, DeleteCard, DetailItem, EmptyState, ErrorAlert,
    InfoNotice, Loading, NoScriptNotice, ReadOnlyField, RegistrationBadge, SearchBox, Sort,
    SortColumn, SortHeader, SuccessNotice, TextField, aria_sort, clear_search_href, detail_link,
    general_error, matches_search, notice_identifier, polled, shown_label, use_hydrated,
};
use crate::pages::{PageHeader, TenantShell, path_param};
use crate::server::{
    AccessLevel, CallsAvailability, ExtensionCreate, ExtensionDelete, ExtensionDetail,
    ExtensionList, ExtensionRegeneratePassword, ExtensionRow, ExtensionUpdate, ExtensionUsage,
    ManageError, RegistrationState, current_permissions, extension_blockers, extension_get,
    extensions_list,
};
use leptos::form::ActionForm;
use leptos::prelude::*;
use leptos_router::hooks::use_query_map;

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
    let new_href = format!("/{tenant}/admin/extensions/new");
    let actions = can_write.then(|| {
        view! {
            <Button href=new_href.clone() attr:rel="external">
                "Nuovo interno"
            </Button>
        }
        .into_any()
    });
    let table_tenant = tenant.clone();
    view! {
        <TenantShell>
            <div class="flex flex-col gap-6">
                <PageHeader title="Interni" actions=actions />
                <p class="max-w-prose text-sm text-muted-foreground">
                    "Gli interni sono i telefoni del centralino: ognuno ha un numero breve e le credenziali SIP con cui il telefono si registra."
                </p>
                {deleted.map(|number| view! { <SuccessNotice message=format!("Interno {number} eliminato.") /> })}
                <SearchBox search=search sort=sort placeholder="Cerca per numero, nome o CallerID" />
                <Transition fallback=Loading>
                    {move || {
                        let tenant = table_tenant.clone();
                        let new_href = new_href.clone();
                        data.resource
                            .get()
                            .map(|outcome| match outcome {
                                Ok(list) => {
                                    view! {
                                        <ExtensionTable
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
                                Err(error) => {
                                    let previous = data.last_valid.get();
                                    view! {
                                        <div class="flex flex-col gap-4">
                                            <ErrorAlert error=error tenant=tenant.clone() />
                                            {previous
                                                .map(|list| {
                                                    view! {
                                                        <ExtensionTable
                                                            list=list
                                                            search=search
                                                            sort=sort
                                                            tenant=tenant
                                                            new_href=new_href
                                                            can_write=can_write
                                                        />
                                                    }
                                                })}
                                        </div>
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

/// Tabella degli interni (o lo stato vuoto).
#[component]
fn ExtensionTable(
    list: ExtensionList,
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
                    "Nuovo interno"
                </Button>
            }
            .into_any()
        });
        let description = if can_write {
            "Crea il primo interno: riceverai le credenziali SIP da inserire nel telefono."
        } else {
            "Non ci sono ancora interni. Chiedi a un amministratore di crearli."
        };
        return view! { <EmptyState title="Nessun interno" description=description action=action /> }
            .into_any();
    }
    let show_calls = list.calls != CallsAvailability::Hidden;
    let registered = list
        .rows
        .iter()
        .filter(|row| row.registration == RegistrationState::Registered)
        .count();
    let registration_note = if list.registration_available {
        registered_label(registered, total)
    } else {
        "Stato di registrazione non disponibile: Asterisk non risponde. Riprova tra poco."
            .to_string()
    };
    let calls_unavailable = list.calls == CallsAvailability::Unavailable;
    let can_read = current_permissions().extensions >= AccessLevel::Lettura;
    let rows = StoredValue::new(list.rows);
    let visible =
        move || rows.with_value(|rows| visible_extensions(rows, &search.get(), sort.get()));
    let shown = move || shown_label(visible().len(), total, "interno", "interni");
    let body = move || {
        let visible = visible();
        if visible.is_empty() {
            let query = search.get();
            return view! {
                <TableRow>
                    <TableCell attr:colspan=if show_calls { "5" } else { "4" }>
                        <div class="flex flex-col items-start gap-2 text-sm text-muted-foreground">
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
                    </TableCell>
                </TableRow>
            }
            .into_any();
        }
        visible
            .into_iter()
            .map(|row| {
                let href = format!("/{tenant}/admin/extensions/{}", row.number);
                let calls = match (list.calls, row.active_calls) {
                    (CallsAvailability::Known, Some(count)) if count > 0 => count.to_string(),
                    (CallsAvailability::Known, _) => "—".to_string(),
                    _ => "n/d".to_string(),
                };
                let number_attr = row.number.clone();
                view! {
                    <TableRow attr:data-number=number_attr>
                        <TableCell class="font-mono font-medium">
                            {detail_link(can_read, href, row.number.clone())}
                        </TableCell>
                        <TableCell>{row.display_name.clone()}</TableCell>
                        <TableCell class="font-mono">
                            {row.outbound_caller_id.clone().unwrap_or_else(|| "—".to_string())}
                        </TableCell>
                        <TableCell>
                            <RegistrationBadge state=row.registration />
                        </TableCell>
                        {show_calls.then(|| view! { <TableCell class="tabular-nums">{calls}</TableCell> })}
                    </TableRow>
                }
            })
            .collect_view()
            .into_any()
    };
    view! {
        <div class="flex flex-col gap-3">
            <div class="flex flex-wrap items-center gap-x-4 gap-y-1 text-sm text-muted-foreground">
                <span data-name="ListCount">{shown}</span>
                <span data-name="RegistrationSummary">{registration_note}</span>
            </div>
            {calls_unavailable
                .then(|| {
                    view! { <InfoNotice message="Chiamate in corso non disponibili: Asterisk non risponde." /> }
                })}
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
                            <TableHead>"CallerID in uscita"</TableHead>
                            <TableHead>"Registrazione"</TableHead>
                            {show_calls.then(|| view! { <TableHead>"Chiamate in corso"</TableHead> })}
                        </TableRow>
                    </TableHeader>
                    <TableBody>{body}</TableBody>
                </Table>
            </TableWrapper>
        </div>
    }
    .into_any()
}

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
            <div class="flex max-w-2xl flex-col gap-6">
                <BackLink href=list_href.clone() label="Interni" />
                <PageHeader title="Nuovo interno" />
                <NoScriptNotice />
                <div class:hidden=move || created.get().is_some()>
                    <Card>
                        <CardHeader>
                            <CardTitle>"Dati dell'interno"</CardTitle>
                            <CardDescription>
                                "Dopo la creazione vedrai le credenziali SIP per configurare il telefono: la password verrà mostrata una sola volta."
                            </CardDescription>
                        </CardHeader>
                        <CardContent>
                            <ActionForm action=create>
                                <div class="flex flex-col gap-5">
                                    <input type="hidden" name="tenant" value=tenant.clone() />
                                    {move || {
                                        general_error(error.get(), FIELDS)
                                            .map(|error| view! { <ErrorAlert error=error tenant=alert_tenant.clone() /> })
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
                                    <div class="flex flex-wrap gap-2">
                                        <Button attr:r#type="submit" attr:disabled=move || !hydrated.get() || pending.get()>
                                            {move || if pending.get() { "Creazione…" } else { "Crea interno" }}
                                        </Button>
                                        <Button variant=ButtonVariant::Outline href=list_href.clone() attr:rel="external">
                                            "Annulla"
                                        </Button>
                                    </div>
                                </div>
                            </ActionForm>
                        </CardContent>
                    </Card>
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
                                <Card>
                                    <CardHeader>
                                        <CardTitle>{title}</CardTitle>
                                        <CardDescription>
                                            "Inserisci queste credenziali nel telefono o nel softphone dell'interno."
                                        </CardDescription>
                                    </CardHeader>
                                    <CardContent>
                                        <div class="flex flex-col gap-5">
                                            <CredentialsPanel credentials=credentials />
                                            <div class="flex flex-wrap gap-2">
                                                <Button href=detail_href attr:rel="external">
                                                    "Vai all'interno"
                                                </Button>
                                                <Button variant=ButtonVariant::Outline href=again_href attr:rel="external">
                                                    "Crea un altro interno"
                                                </Button>
                                                <Button variant=ButtonVariant::Ghost href=back_href attr:rel="external">
                                                    "Torna all'elenco"
                                                </Button>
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
    let list_href = format!("/{tenant}/admin/extensions");
    view! {
        <TenantShell>
            <div class="flex max-w-3xl flex-col gap-6">
                <BackLink href=list_href label="Interni" />
                <PageHeader title=title />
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
                            match detail {
                                Ok(Some(detail)) => {
                                    view! {
                                        <ExtensionDetailView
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
                                        <EmptyState
                                            title="Interno inesistente"
                                            description=format!(
                                                "L'interno {number} non esiste: potrebbe essere stato eliminato.",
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

/// Contenuto del dettaglio di un interno esistente.
#[component]
fn ExtensionDetailView(
    detail: ExtensionDetail,
    blockers: Option<Result<ExtensionUsage, ManageError>>,
    tenant: String,
    can_write: bool,
    status: crate::pages::manage::Polled<Option<ExtensionDetail>>,
) -> impl IntoView {
    // Il nome sotto il titolo segue l'ultimo salvataggio.
    let name = RwSignal::new(detail.display_name.clone());
    view! {
        {move || {
            let name = name.get();
            (!name.is_empty()).then(|| view! { <p class="-mt-4 text-muted-foreground" data-name="Subtitle">{name}</p> })
        }}
        <StatusCard status=status initial=detail.clone() />
        {if can_write {
            view! { <ExtensionEditCard detail=detail.clone() tenant=tenant.clone() name=name /> }.into_any()
        } else {
            view! { <ExtensionReadCard detail=detail.clone() /> }.into_any()
        }}
        <SipCard detail=detail.clone() tenant=tenant.clone() can_write=can_write />
        {can_write
            .then(|| {
                view! { <ExtensionDeleteCard number=detail.number.clone() tenant=tenant.clone() blockers=blockers /> }
            })}
    }
    .into_any()
}

/// Stato di registrazione e chiamate in corso, aggiornati periodicamente.
#[component]
fn StatusCard(
    status: crate::pages::manage::Polled<Option<ExtensionDetail>>,
    initial: ExtensionDetail,
) -> impl IntoView {
    let current = move || {
        match status.resource.get() {
            Some(Ok(Some(detail))) => Some(detail),
            _ => status.last_valid.get().flatten(),
        }
        .unwrap_or_else(|| initial.clone())
    };
    view! {
        <Card>
            <CardHeader>
                <CardTitle>"Stato"</CardTitle>
                <CardDescription>"Si aggiorna da solo ogni pochi secondi."</CardDescription>
            </CardHeader>
            <CardContent>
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
                            <dl class="grid gap-4 sm:grid-cols-2">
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
            </CardContent>
        </Card>
    }
    .into_any()
}

/// Dati dell'interno in sola lettura (senza `Scrittura`).
#[component]
fn ExtensionReadCard(detail: ExtensionDetail) -> impl IntoView {
    view! {
        <Card>
            <CardHeader>
                <CardTitle>"Dati dell'interno"</CardTitle>
            </CardHeader>
            <CardContent>
                <dl class="grid gap-4 sm:grid-cols-2">
                    <DetailItem label="Numero">
                        <span class="font-mono">{detail.number}</span>
                    </DetailItem>
                    <DetailItem label="Nome">{detail.display_name}</DetailItem>
                    <DetailItem label="CallerID in uscita">
                        <span class="font-mono">{detail.outbound_caller_id.unwrap_or_else(|| "—".to_string())}</span>
                    </DetailItem>
                </dl>
            </CardContent>
        </Card>
    }
    .into_any()
}

/// Modulo di modifica di nome e CallerID.
#[component]
fn ExtensionEditCard(
    detail: ExtensionDetail,
    tenant: String,
    name: RwSignal<String>,
) -> impl IntoView {
    let update = ServerAction::<ExtensionUpdate>::new();
    let hydrated = use_hydrated();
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
        <Card>
            <CardHeader>
                <CardTitle>"Dati dell'interno"</CardTitle>
            </CardHeader>
            <CardContent>
                <ActionForm action=update>
                    <div class="flex flex-col gap-5">
                        <input type="hidden" name="tenant" value=tenant />
                        <input type="hidden" name="number" value=detail.number.clone() />
                        {move || saved().then(|| view! { <SuccessNotice message="Modifiche salvate." /> })}
                        {move || {
                            general_error(error.get(), FIELDS)
                                .map(|error| view! { <ErrorAlert error=error tenant=alert_tenant.clone() /> })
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

/// Credenziali SIP senza la password (che non si rilegge) e, con
/// `Scrittura`, la rigenerazione con conferma.
#[component]
fn SipCard(detail: ExtensionDetail, tenant: String, can_write: bool) -> impl IntoView {
    let server = detail
        .sip_server
        .clone()
        .unwrap_or_else(|| "l'indirizzo di questo server".to_string());
    view! {
        <Card>
            <CardHeader>
                <CardTitle>"Credenziali SIP"</CardTitle>
                <CardDescription>
                    "La password non viene mai mostrata dopo la creazione. Se l'hai persa o vuoi cambiarla, rigenerala."
                </CardDescription>
            </CardHeader>
            <CardContent>
                <div class="flex flex-col gap-5">
                    <dl class="grid gap-4 sm:grid-cols-2">
                        <DetailItem label="Nome utente">
                            <span class="flex flex-wrap items-center gap-2">
                                <span id="sip-username-current" class="font-mono">
                                    {detail.sip_username.clone()}
                                </span>
                                <CopyButton target="sip-username-current" label="Copia" />
                            </span>
                        </DetailItem>
                        <DetailItem label="Server (dominio SIP)">
                            <span class="font-mono">{server}</span>
                        </DetailItem>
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
            </CardContent>
        </Card>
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
        <div class="flex flex-col gap-4">
            <AlertDialog>
                <AlertDialogTrigger>"Rigenera password SIP"</AlertDialogTrigger>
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
