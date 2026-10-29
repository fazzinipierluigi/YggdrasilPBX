//! Pagine dei trunk del tenant: elenco con stato (registrazione letta da
//! Asterisk o approvazione della piattaforma per i trunk per indirizzo IP);
//! modulo con il modo di autenticazione spiegato, la password mai mostrata
//! (vuota = invariata) e la spiegazione dell'approvazione; dettaglio con lo
//! stato, la richiesta di nuova approvazione per i trunk rifiutati, le rotte
//! che usano il trunk e l'eliminazione con conferma.

use crate::components::ui::alert::{Alert, AlertDescription, AlertTitle};
use crate::components::ui::button::{Button, ButtonVariant};
use crate::components::ui::card::{Card, CardContent, CardDescription, CardHeader, CardTitle};
use crate::components::ui::dialog::use_dialog_trigger_id;
use crate::components::ui::input::InputType;
use crate::components::ui::table::{
    Table, TableBody, TableCell, TableHead, TableHeader, TableRow, TableWrapper,
};
use crate::pages::manage::{
    BackLink, DeleteCard, DetailItem, EmptyState, ErrorAlert, InfoNotice, Loading,
    NATIVE_CHECKBOX_CLASS, NoScriptNotice, ReadOnlyField, RegistrationBadge, SearchBox, Sort,
    SortColumn, SortHeader, SuccessNotice, TextField, aria_sort, clear_search_href, detail_link,
    field_error, general_error, matches_search, notice_identifier, polled, shown_label,
    use_hydrated,
};
use crate::pages::{PageHeader, TenantShell, path_param};
use crate::server::{
    AccessLevel, DEFAULT_TRUNK_PORT, ManageError, RegistrationState, TrunkCreate, TrunkDelete,
    TrunkDetail, TrunkList, TrunkMode, TrunkRequestApproval, TrunkRow, TrunkStatus, TrunkUpdate,
    TrunkUsage, current_permissions, trunk_blockers, trunk_get, trunks_list,
};
use leptos::form::ActionForm;
use leptos::prelude::*;
use leptos_router::hooks::use_query_map;

/// Campi del modulo di un trunk.
const FIELDS: &[&str] = &[
    "name",
    "display_name",
    "host",
    "port",
    "auth_mode",
    "username",
    "password",
    "caller_id",
];

pub const NAME_HINT: &str = "Identifica il trunk nelle rotte, per esempio provider_principale: lettere, cifre e _, al massimo 64 caratteri, e diverso da new. Non si potrà cambiare.";
pub const DISPLAY_NAME_HINT: &str = "Un nome per riconoscerlo, per esempio Provider principale.";
pub const HOST_HINT: &str = "Il server SIP del provider: un nome come sip.provider.it oppure un indirizzo IP. Per un trunk per indirizzo IP serve l'indirizzo IP da cui il provider chiama, per esempio 203.0.113.10.";
pub const PORT_HINT: &str = "La porta SIP del provider: di solito 5060.";
pub const USERNAME_HINT: &str = "Il nome utente che il provider ti ha dato per la registrazione.";
pub const PASSWORD_NEW_HINT: &str =
    "La password che il provider ti ha dato. Dopo il salvataggio non verrà più mostrata.";
pub const PASSWORD_SET_HINT: &str = "Password impostata: non viene mai mostrata. Lascia il campo vuoto per mantenerla, oppure scrivine una nuova per sostituirla.";
pub const PASSWORD_UNSET_HINT: &str =
    "Nessuna password salvata: scrivila per usare la registrazione.";
pub const CALLER_ID_HINT: &str = "Il numero presentato a chi riceve le chiamate uscite da questo trunk, se il provider lo consente, per esempio +390212345678 (cifre e +, al massimo 20). Una rotta o un interno possono indicarne un altro.";

/// Perché un trunk per indirizzo IP va approvato e cosa succede intanto.
pub const IP_APPROVAL_EXPLANATION: &str = "Un trunk per indirizzo IP accetta le chiamate che arrivano da quell'indirizzo, senza password: per questo la piattaforma deve approvare il trunk prima che funzioni. Finché è in attesa il trunk non riceve né invia chiamate, e le rotte che lo usano si possono salvare ma non instradano. Se cambi host, porta o modo di autenticazione di un trunk approvato, torna in attesa di approvazione.";

/// Righe da mostrare: quelle che corrispondono alla ricerca (nome,
/// descrizione, host, autenticazione, stato, CallerID), nell'ordine scelto
/// (nome o descrizione).
pub fn visible_trunks(rows: &[TrunkRow], query: &str, sort: Sort) -> Vec<TrunkRow> {
    let mut visible: Vec<TrunkRow> = rows
        .iter()
        .filter(|row| {
            let host = format!("{}:{}", row.host, row.port);
            matches_search(
                query,
                &[
                    &row.name,
                    &row.display_name,
                    &host,
                    row.auth_mode.label(),
                    row.status.label(),
                    row.caller_id.as_deref().unwrap_or_default(),
                ],
            )
        })
        .cloned()
        .collect();
    visible.sort_by(|a, b| sort.compare((&a.name, &a.display_name), (&b.name, &b.display_name)));
    visible
}

/// Stato del trunk come pallino colorato più testo.
#[component]
pub fn TrunkStatusBadge(status: TrunkStatus) -> impl IntoView {
    let dot = match status {
        TrunkStatus::Registration(state) => {
            return view! { <RegistrationBadge state=state /> }.into_any();
        }
        TrunkStatus::Pending => "bg-amber-500",
        TrunkStatus::Approved => "bg-green-500",
        TrunkStatus::Rejected => "bg-destructive",
    };
    view! {
        <span data-name="TrunkStatus" class="inline-flex items-center gap-2 text-sm">
            <span class=format!("inline-block size-2 rounded-full {dot}") aria-hidden="true"></span>
            <span>{status.label()}</span>
        </span>
    }
    .into_any()
}

/// Elenco (`Trunks: Elenco`).
#[component]
pub fn TrunksPage() -> impl IntoView {
    let tenant = path_param("tenant");
    let can_write = current_permissions().trunks >= AccessLevel::Scrittura;
    let query = use_query_map().read_untracked();
    let search = RwSignal::new(query.get("q").unwrap_or_default());
    let sort = RwSignal::new(Sort::from_query(query.get("ordine").as_deref()));
    let deleted = notice_identifier(query.get("eliminato"));
    let data = {
        let tenant = tenant.clone();
        polled(move || trunks_list(tenant.clone()))
    };
    let new_href = format!("/{tenant}/admin/trunks/new");
    let actions = can_write.then(|| {
        view! {
            <Button href=new_href.clone() attr:rel="external">
                "Nuovo trunk"
            </Button>
        }
        .into_any()
    });
    let table_tenant = tenant.clone();
    view! {
        <TenantShell>
            <div class="flex flex-col gap-6">
                <PageHeader title="Trunk" actions=actions />
                <p class="max-w-prose text-sm text-muted-foreground">
                    "Un trunk collega il centralino a un operatore telefonico (provider SIP): da qui escono le chiamate verso l'esterno ed entrano quelle verso i tuoi numeri."
                </p>
                {deleted.map(|name| view! { <SuccessNotice message=format!("Trunk {name} eliminato.") /> })}
                <SearchBox search=search sort=sort placeholder="Cerca per nome, host, autenticazione o stato" />
                <Transition fallback=Loading>
                    {move || {
                        let tenant = table_tenant.clone();
                        let new_href = new_href.clone();
                        data.resource
                            .get()
                            .map(|outcome| match outcome {
                                Ok(list) => {
                                    view! {
                                        <TrunkTable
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
                                                        <TrunkTable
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

/// Avviso sui trunk per IP in attesa o rifiutati dell'elenco.
pub fn waiting_notice(count: usize, state: TrunkStatus) -> Option<String> {
    let text = match (count, state) {
        (0, _) => return None,
        (1, TrunkStatus::Pending) => "1 trunk per indirizzo IP è in attesa di approvazione della piattaforma: finché non è approvato non riceve né invia chiamate.".to_string(),
        (count, TrunkStatus::Pending) => format!(
            "{count} trunk per indirizzo IP sono in attesa di approvazione della piattaforma: finché non sono approvati non ricevono né inviano chiamate."
        ),
        (1, TrunkStatus::Rejected) => "1 trunk per indirizzo IP è stato rifiutato dalla piattaforma: apri il trunk per leggere il motivo e chiedere una nuova verifica.".to_string(),
        (count, TrunkStatus::Rejected) => format!(
            "{count} trunk per indirizzo IP sono stati rifiutati dalla piattaforma: apri ciascun trunk per leggere il motivo e chiedere una nuova verifica."
        ),
        _ => return None,
    };
    Some(text)
}

/// Tabella dei trunk (o lo stato vuoto).
#[component]
fn TrunkTable(
    list: TrunkList,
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
                    "Nuovo trunk"
                </Button>
            }
            .into_any()
        });
        let description = if can_write {
            "Aggiungi il trunk del tuo provider SIP: senza un trunk il centralino non può chiamare all'esterno né ricevere chiamate dai tuoi numeri."
        } else {
            "Non ci sono ancora trunk. Chiedi a un amministratore di aggiungerli."
        };
        return view! { <EmptyState title="Nessun trunk" description=description action=action /> }
            .into_any();
    }
    let count = |state: TrunkStatus| list.rows.iter().filter(|row| row.status == state).count();
    let notices: Vec<String> = [TrunkStatus::Pending, TrunkStatus::Rejected]
        .into_iter()
        .filter_map(|state| waiting_notice(count(state), state))
        .collect();
    let has_registration = list
        .rows
        .iter()
        .any(|row| row.auth_mode == TrunkMode::Registration);
    let registration_unavailable = has_registration && !list.registration_available;
    let can_read = current_permissions().trunks >= AccessLevel::Lettura;
    let rows = StoredValue::new(list.rows);
    let visible = move || rows.with_value(|rows| visible_trunks(rows, &search.get(), sort.get()));
    let shown = move || shown_label(visible().len(), total, "trunk", "trunk");
    let body = move || {
        let visible = visible();
        if visible.is_empty() {
            let query = search.get();
            return view! {
                <TableRow>
                    <TableCell attr:colspan="6">
                        <div class="flex flex-col items-start gap-2 text-sm text-muted-foreground">
                            <span>{format!("Nessun trunk corrisponde a «{}».", query.trim())}</span>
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
                let href = format!("/{tenant}/admin/trunks/{}", row.name);
                let name_attr = row.name.clone();
                view! {
                    <TableRow attr:data-trunk=name_attr>
                        <TableCell class="font-mono font-medium">
                            {detail_link(can_read, href, row.name.clone())}
                        </TableCell>
                        <TableCell>{row.display_name.clone()}</TableCell>
                        <TableCell class="font-mono">{format!("{}:{}", row.host, row.port)}</TableCell>
                        <TableCell>
                            <span title=row.auth_mode.description()>{row.auth_mode.label()}</span>
                        </TableCell>
                        <TableCell>
                            <TrunkStatusBadge status=row.status />
                        </TableCell>
                        <TableCell class="font-mono">
                            {row.caller_id.clone().unwrap_or_else(|| "—".to_string())}
                        </TableCell>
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
            {notices.into_iter().map(|notice| view! { <InfoNotice message=notice /> }).collect_view()}
            {registration_unavailable
                .then(|| {
                    view! {
                        <InfoNotice message="Stato di registrazione non disponibile: Asterisk non risponde. Riprova tra poco." />
                    }
                })}
            <TableWrapper class="max-h-none">
                <Table>
                    <TableHeader>
                        <TableRow>
                            <TableHead attr:aria-sort=aria_sort(sort, SortColumn::Number)>
                                <SortHeader label="Nome" column=SortColumn::Number sort=sort search=search />
                            </TableHead>
                            <TableHead attr:aria-sort=aria_sort(sort, SortColumn::Name)>
                                <SortHeader label="Descrizione" column=SortColumn::Name sort=sort search=search />
                            </TableHead>
                            <TableHead>"Host"</TableHead>
                            <TableHead>"Autenticazione"</TableHead>
                            <TableHead>"Stato"</TableHead>
                            <TableHead>"CallerID"</TableHead>
                        </TableRow>
                    </TableHeader>
                    <TableBody>{body}</TableBody>
                </Table>
            </TableWrapper>
        </div>
    }
    .into_any()
}

/// Valori iniziali del modulo di un trunk.
#[derive(Debug, Clone, PartialEq, Eq)]
struct TrunkValues {
    name: String,
    display_name: String,
    host: String,
    port: u16,
    auth_mode: TrunkMode,
    username: String,
    caller_id: String,
}

/// Campi del modulo di un trunk (comuni a creazione e modifica). In
/// modifica il nome è di sola lettura e la password vuota resta invariata.
#[component]
fn TrunkFields(
    values: TrunkValues,
    editing: bool,
    /// In modifica: il trunk ha una password salvata.
    password_set: bool,
    /// In modifica: il trunk è per IP e approvato (cambiare host, porta o
    /// modo lo riporta in attesa).
    approved_ip: bool,
    error: Signal<Option<ManageError>>,
) -> impl IntoView {
    let mode = RwSignal::new(values.auth_mode);
    let name = if editing {
        view! {
            <input type="hidden" name="name" value=values.name.clone() />
            <ReadOnlyField
                label="Nome"
                value=values.name.clone()
                hint="Il nome non si può cambiare: è il riferimento usato dalle rotte."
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
                placeholder="provider_principale"
                hint=NAME_HINT
                error=error
            />
        }
        .into_any()
    };
    let registration = move || mode.get() == TrunkMode::Registration;
    let password_hint = match (editing, password_set) {
        (false, _) => PASSWORD_NEW_HINT,
        (true, true) => PASSWORD_SET_HINT,
        (true, false) => PASSWORD_UNSET_HINT,
    };
    view! {
        {name}
        <TextField
            name="display_name"
            label="Descrizione"
            value=values.display_name
            placeholder="Provider principale"
            hint=DISPLAY_NAME_HINT
            error=error
        />
        <AuthModeField mode=mode error=error />
        <div
            data-name="IpApprovalInfo"
            class="rounded-md border border-amber-500/50 px-4 py-3 text-sm text-amber-800 dark:text-amber-300"
            class:hidden=move || registration() || approved_ip
        >
            <p class="font-medium">"Serve l'approvazione della piattaforma"</p>
            <p class="mt-1">{IP_APPROVAL_EXPLANATION}</p>
        </div>
        <div class="grid gap-5 sm:grid-cols-[1fr_10rem]">
            <TextField
                name="host"
                label="Host"
                required=true
                value=values.host
                maxlength=253
                placeholder="sip.provider.it"
                hint=HOST_HINT
                error=error
            />
            <TextField
                name="port"
                label="Porta"
                required=true
                input_type=InputType::Number
                min="1"
                max="65535"
                value=values.port.to_string()
                hint=PORT_HINT
                error=error
            />
        </div>
        // Trunk per IP già approvato: al posto della spiegazione generale un
        // solo avviso, coerente con lo stato (solo nel modo per IP).
        {approved_ip
            .then(|| {
                view! {
                    <div data-name="ApprovedIpNotice" class:hidden=registration>
                        <InfoNotice message="Il trunk è approvato: cambiare host, porta o modo di autenticazione lo riporta in attesa di approvazione, e intanto non riceve né invia chiamate." />
                    </div>
                }
            })}
        <fieldset class="flex flex-col gap-5 rounded-md border p-4" class:hidden=move || !registration()>
            <legend class="px-1 text-sm font-medium">"Credenziali della registrazione"</legend>
            <TextField
                name="username"
                label="Nome utente"
                value=values.username
                required=Signal::derive(registration)
                autocomplete="off"
                hint=USERNAME_HINT
                error=error
            />
            <TextField
                name="password"
                label="Password"
                input_type=InputType::Password
                autocomplete="new-password"
                required=Signal::derive(move || registration() && !editing)
                placeholder=if editing { "Lascia vuoto per non cambiarla" } else { "" }
                hint=password_hint
                error=error
            />
        </fieldset>
        <TextField
            name="caller_id"
            label="CallerID"
            value=values.caller_id
            pattern="[0-9+]{1,20}"
            maxlength=20
            placeholder="+390212345678"
            hint=CALLER_ID_HINT
            error=error
        />
    }
    .into_any()
}

/// Modo di autenticazione: due scelte native (`<input type="radio">`) con
/// la spiegazione di ciascuna.
#[component]
fn AuthModeField(mode: RwSignal<TrunkMode>, error: Signal<Option<ManageError>>) -> impl IntoView {
    let message = move || field_error(error.get(), "auth_mode");
    let initial = mode.get_untracked();
    let choices = TrunkMode::ALL
        .into_iter()
        .map(|choice| {
            let id = format!("field-auth_mode-{}", choice.value());
            let label_for = id.clone();
            view! {
                <label
                    for=label_for
                    class="flex cursor-pointer items-start gap-3 rounded-md border p-3 hover:bg-accent has-[:checked]:border-primary"
                >
                    <input
                        id=id
                        type="radio"
                        name="auth_mode"
                        value=choice.value()
                        class=format!("mt-0.5 {NATIVE_CHECKBOX_CLASS}")
                        checked=choice == initial
                        on:change=move |_| mode.set(choice)
                    />
                    <span class="flex flex-col gap-1">
                        <span class="text-sm font-medium">{choice.label()}</span>
                        <span class="text-xs text-muted-foreground">{choice.description()}</span>
                    </span>
                </label>
            }
        })
        .collect_view();
    view! {
        <fieldset class="flex flex-col gap-2">
            <legend class="mb-2 text-sm font-medium">"Autenticazione"</legend>
            <div class="grid gap-2 sm:grid-cols-2">{choices}</div>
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

/// Creazione (`Trunks: Scrittura`); riuscita, porta al dettaglio.
#[component]
pub fn TrunkNewPage() -> impl IntoView {
    let tenant = path_param("tenant");
    let create = ServerAction::<TrunkCreate>::new();
    let hydrated = use_hydrated();
    let pending = create.pending();
    let error = Signal::derive(move || create.value().get().and_then(Result::err));
    let list_href = format!("/{tenant}/admin/trunks");
    let alert_tenant = tenant.clone();
    let values = TrunkValues {
        name: String::new(),
        display_name: String::new(),
        host: String::new(),
        port: DEFAULT_TRUNK_PORT,
        auth_mode: TrunkMode::Registration,
        username: String::new(),
        caller_id: String::new(),
    };
    view! {
        <TenantShell>
            <div class="flex max-w-2xl flex-col gap-6">
                <BackLink href=list_href.clone() label="Trunk" />
                <PageHeader title="Nuovo trunk" />
                <NoScriptNotice />
                <Card>
                    <CardHeader>
                        <CardTitle>"Dati del trunk"</CardTitle>
                        <CardDescription>
                            "Trovi host, porta e credenziali nei dati che il provider ti ha dato per collegare un centralino."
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
                                <TrunkFields values=values editing=false password_set=false approved_ip=false error=error />
                                <div class="flex flex-wrap gap-2">
                                    <Button attr:r#type="submit" attr:disabled=move || !hydrated.get() || pending.get()>
                                        {move || if pending.get() { "Creazione…" } else { "Crea trunk" }}
                                    </Button>
                                    <Button variant=ButtonVariant::Outline href=list_href attr:rel="external">
                                        "Annulla"
                                    </Button>
                                </div>
                            </div>
                        </ActionForm>
                    </CardContent>
                </Card>
            </div>
        </TenantShell>
    }
    .into_any()
}

/// Dettaglio e modifica (`Trunks: Lettura`; modifica, richiesta di
/// approvazione ed eliminazione richiedono `Scrittura`).
#[component]
pub fn TrunkDetailPage() -> impl IntoView {
    let tenant = path_param("tenant");
    let name = path_param("name");
    let can_write = current_permissions().trunks >= AccessLevel::Scrittura;
    let query = use_query_map().read_untracked();
    let notice = if query.get("creato").is_some() {
        Some("Trunk creato.")
    } else if query.get("salvato").is_some() {
        Some("Modifiche salvate.")
    } else if query.get("richiesta").is_some() {
        Some("Richiesta inviata: il trunk è di nuovo in attesa di approvazione.")
    } else {
        None
    };
    let title = format!("Trunk {name}");
    let detail = {
        let (tenant, name) = (tenant.clone(), name.clone());
        Resource::new(|| (), move |_| trunk_get(tenant.clone(), name.clone()))
    };
    let blockers = can_write.then(|| {
        let (tenant, name) = (tenant.clone(), name.clone());
        Resource::new(|| (), move |_| trunk_blockers(tenant.clone(), name.clone()))
    });
    let list_href = format!("/{tenant}/admin/trunks");
    view! {
        <TenantShell>
            <div class="flex max-w-3xl flex-col gap-6">
                <BackLink href=list_href label="Trunk" />
                <PageHeader title=title />
                {notice.map(|message| view! { <SuccessNotice message=message /> })}
                <Suspense fallback=Loading>
                    {move || {
                        let tenant = tenant.clone();
                        let name = name.clone();
                        Suspend::new(async move {
                            let detail = detail.await;
                            let blockers = match blockers {
                                Some(blockers) => Some(blockers.await),
                                None => None,
                            };
                            match detail {
                                Ok(Some(detail)) => {
                                    view! { <TrunkDetailView detail=detail blockers=blockers tenant=tenant /> }
                                        .into_any()
                                }
                                Ok(None) => {
                                    view! {
                                        <EmptyState
                                            title="Trunk inesistente"
                                            description=format!(
                                                "Il trunk {name} non esiste: potrebbe essere stato eliminato.",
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
fn TrunkDetailView(
    detail: TrunkDetail,
    /// `Some` solo con `Scrittura`.
    blockers: Option<Result<TrunkUsage, ManageError>>,
    tenant: String,
) -> impl IntoView {
    let can_write = blockers.is_some();
    let subtitle = (!detail.display_name.is_empty()).then(|| detail.display_name.clone());
    let editor = if can_write {
        view! { <TrunkEditCard detail=detail.clone() tenant=tenant.clone() /> }.into_any()
    } else {
        view! { <TrunkReadCard detail=detail.clone() /> }.into_any()
    };
    let usage = detail.used_by.clone().map(|usage| {
        view! { <TrunkUsageCard usage=usage active=detail.status.is_active() tenant=tenant.clone() /> }
    });
    view! {
        {subtitle.map(|name| view! { <p class="-mt-4 text-muted-foreground">{name}</p> })}
        <TrunkStateCard detail=detail.clone() tenant=tenant.clone() can_write=can_write />
        {usage}
        {editor}
        {can_write
            .then(|| {
                view! { <TrunkDeleteCard name=detail.name.clone() tenant=tenant.clone() blockers=blockers /> }
            })}
    }
    .into_any()
}

/// Stato del trunk: registrazione letta da Asterisk, oppure approvazione
/// della piattaforma spiegata (con il motivo del rifiuto e la richiesta di
/// nuova approvazione).
#[component]
fn TrunkStateCard(detail: TrunkDetail, tenant: String, can_write: bool) -> impl IntoView {
    match detail.status {
        TrunkStatus::Registration(state) => {
            let note = if state == RegistrationState::Unavailable {
                "Asterisk non risponde: lo stato non si può leggere. Riprova tra poco."
            } else {
                "Stato del trunk letto da Asterisk al caricamento della pagina: ricarica la pagina per aggiornarlo."
            };
            view! {
                <Card>
                    <CardHeader>
                        <CardTitle>"Stato"</CardTitle>
                    </CardHeader>
                    <CardContent>
                        <div class="flex flex-col gap-2">
                            <RegistrationBadge state=state />
                            <p class="text-xs text-muted-foreground">{note}</p>
                        </div>
                    </CardContent>
                </Card>
            }
            .into_any()
        }
        TrunkStatus::Pending => view! {
            <Alert
                attr:data-name="ApprovalState"
                class="border-amber-500/60 text-amber-800 dark:text-amber-300"
                attr:role="status"
            >
                <AlertTitle>"In attesa di approvazione"</AlertTitle>
                <AlertDescription>
                    "La piattaforma deve approvare questo trunk prima che riceva o invii chiamate: finché è in attesa, le rotte che lo usano non instradano. Non serve fare altro: quando sarà approvato, lo stato cambierà qui."
                </AlertDescription>
            </Alert>
        }
        .into_any(),
        TrunkStatus::Approved => view! {
            <Alert
                attr:data-name="ApprovalState"
                class="border-green-600/40 text-green-700 dark:text-green-400"
                attr:role="status"
            >
                <AlertTitle>"Approvato"</AlertTitle>
                <AlertDescription>
                    "La piattaforma ha approvato il trunk: è attivo. Se cambi host, porta o modo di autenticazione tornerà in attesa di approvazione."
                </AlertDescription>
            </Alert>
        }
        .into_any(),
        TrunkStatus::Rejected => {
            let reason = match detail.rejection_reason {
                Some(reason) => view! {
                    <p>
                        <span class="font-medium">"Motivo: "</span>
                        <span data-name="RejectionReason" class="whitespace-pre-line">{reason}</span>
                    </p>
                }
                .into_any(),
                None => view! { <p>"La piattaforma non ha indicato un motivo."</p> }.into_any(),
            };
            let request = can_write.then(|| {
                view! { <RequestApprovalForm name=detail.name.clone() tenant=tenant.clone() /> }
            });
            view! {
                <Alert attr:data-name="ApprovalState" class="border-destructive/50 text-destructive" attr:role="status">
                    <AlertTitle>"Rifiutato"</AlertTitle>
                    <div class="flex flex-col gap-2 text-sm">
                        {reason}
                        <p>
                            "Finché è rifiutato il trunk non riceve né invia chiamate, e le rotte che lo usano non instradano."
                        </p>
                        {request}
                    </div>
                </Alert>
            }
            .into_any()
        }
    }
}

/// "Richiedi di nuovo l'approvazione" (trunk rifiutato, `Scrittura`).
#[component]
fn RequestApprovalForm(name: String, tenant: String) -> impl IntoView {
    let request = ServerAction::<TrunkRequestApproval>::new();
    let hydrated = use_hydrated();
    let pending = request.pending();
    let error = move || request.value().get().and_then(Result::err);
    let alert_tenant = tenant.clone();
    view! {
        <div class="flex flex-col gap-2 text-foreground">
            <p class="text-muted-foreground">
                "Se hai corretto i dati del trunk (per esempio l'host), chiedi alla piattaforma di verificarlo di nuovo: tornerà in attesa di approvazione."
            </p>
            {move || error().map(|error| view! { <ErrorAlert error=error tenant=alert_tenant.clone() /> })}
            <ActionForm action=request>
                <input type="hidden" name="tenant" value=tenant />
                <input type="hidden" name="name" value=name />
                <Button attr:r#type="submit" attr:disabled=move || !hydrated.get() || pending.get()>
                    {move || if pending.get() { "Invio…" } else { "Richiedi di nuovo l'approvazione" }}
                </Button>
            </ActionForm>
        </div>
    }
    .into_any()
}

/// Rotte che usano il trunk (solo a chi vede le rotte), con l'avviso se il
/// trunk non è attivo.
#[component]
fn TrunkUsageCard(usage: TrunkUsage, active: bool, tenant: String) -> impl IntoView {
    let link = current_permissions().routes >= AccessLevel::Lettura;
    let list = move |routes: Vec<String>, section: &'static str| {
        routes
            .into_iter()
            .map(|route| {
                let href = format!("/{tenant}/admin/{section}/{route}");
                let item = if link {
                    view! {
                        <a class="font-mono underline-offset-4 hover:underline" href=href rel="external">
                            {route}
                        </a>
                    }
                    .into_any()
                } else {
                    view! { <span class="font-mono">{route}</span> }.into_any()
                };
                view! { <li>{item}</li> }
            })
            .collect_view()
    };
    let empty = usage.is_empty();
    let warning = (!active && !empty).then(|| {
        view! {
            <p data-name="TrunkWarning" class="text-sm text-amber-700 dark:text-amber-400">
                "Finché il trunk non è attivo queste rotte non instradano chiamate."
            </p>
        }
    });
    let outbound = (!usage.outbound.is_empty()).then(|| {
        let items = list(usage.outbound.clone(), "outbound-routes");
        view! {
            <DetailItem label="In uscita">
                <ul class="flex flex-col gap-1">{items}</ul>
            </DetailItem>
        }
    });
    let inbound = (!usage.inbound.is_empty()).then(|| {
        let items = list(usage.inbound.clone(), "inbound-routes");
        view! {
            <DetailItem label="In entrata">
                <ul class="flex flex-col gap-1">{items}</ul>
            </DetailItem>
        }
    });
    view! {
        <Card attr:data-name="TrunkUsage">
            <CardHeader>
                <CardTitle>"Rotte che usano il trunk"</CardTitle>
            </CardHeader>
            <CardContent>
                <div class="flex flex-col gap-3">
                    {warning}
                    {if empty {
                        view! { <p class="text-sm text-muted-foreground">"Nessuna rotta usa questo trunk."</p> }
                            .into_any()
                    } else {
                        view! { <dl class="grid gap-4 sm:grid-cols-2">{outbound} {inbound}</dl> }.into_any()
                    }}
                </div>
            </CardContent>
        </Card>
    }
    .into_any()
}

/// Trunk in sola lettura.
#[component]
fn TrunkReadCard(detail: TrunkDetail) -> impl IntoView {
    let registration = detail.auth_mode == TrunkMode::Registration;
    let password = if detail.password_set {
        "Impostata (non visualizzabile)"
    } else {
        "Non impostata"
    };
    view! {
        <Card>
            <CardHeader>
                <CardTitle>"Dati del trunk"</CardTitle>
            </CardHeader>
            <CardContent>
                <dl class="grid gap-4 sm:grid-cols-2">
                    <DetailItem label="Nome">
                        <span class="font-mono">{detail.name}</span>
                    </DetailItem>
                    <DetailItem label="Descrizione">{detail.display_name}</DetailItem>
                    <DetailItem label="Host">
                        <span class="font-mono">{format!("{}:{}", detail.host, detail.port)}</span>
                    </DetailItem>
                    <DetailItem label="Autenticazione">
                        <span class="font-medium">{detail.auth_mode.label()}</span>
                        <span class="block text-xs text-muted-foreground">{detail.auth_mode.description()}</span>
                    </DetailItem>
                    {registration
                        .then(|| {
                            view! {
                                <DetailItem label="Nome utente">
                                    <span class="font-mono">{detail.username.clone()}</span>
                                </DetailItem>
                                <DetailItem label="Password">{password}</DetailItem>
                            }
                        })}
                    <DetailItem label="CallerID">
                        <span class="font-mono">{detail.caller_id.unwrap_or_else(|| "—".to_string())}</span>
                    </DetailItem>
                </dl>
            </CardContent>
        </Card>
    }
    .into_any()
}

/// Modulo di modifica del trunk; riuscita, ricarica il dettaglio (lo stato
/// può cambiare).
#[component]
fn TrunkEditCard(detail: TrunkDetail, tenant: String) -> impl IntoView {
    let update = ServerAction::<TrunkUpdate>::new();
    let hydrated = use_hydrated();
    let pending = update.pending();
    let error = Signal::derive(move || update.value().get().and_then(Result::err));
    let alert_tenant = tenant.clone();
    let approved_ip = detail.status == TrunkStatus::Approved;
    let values = TrunkValues {
        name: detail.name.clone(),
        display_name: detail.display_name.clone(),
        host: detail.host.clone(),
        port: detail.port,
        auth_mode: detail.auth_mode,
        username: detail.username.clone(),
        caller_id: detail.caller_id.clone().unwrap_or_default(),
    };
    view! {
        <Card>
            <CardHeader>
                <CardTitle>"Dati del trunk"</CardTitle>
                <CardDescription>"Le modifiche valgono dopo il salvataggio, dalla prossima chiamata."</CardDescription>
            </CardHeader>
            <CardContent>
                <ActionForm action=update>
                    <div class="flex flex-col gap-5">
                        <input type="hidden" name="tenant" value=tenant.clone() />
                        {move || {
                            general_error(error.get(), FIELDS)
                                .map(|error| view! { <ErrorAlert error=error tenant=alert_tenant.clone() /> })
                        }}
                        <TrunkFields
                            values=values
                            editing=true
                            password_set=detail.password_set
                            approved_ip=approved_ip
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

/// Conseguenze dell'eliminazione di un trunk.
pub const DELETE_DESCRIPTION: &str = "Il centralino smetterà di usare questo provider. Si può eliminare solo un trunk che nessuna rotta usa.";

/// Spiegazione dell'eliminazione bloccata di un trunk.
pub const BLOCKED_DESCRIPTION: &str = "Non puoi eliminare il trunk finché lo usano queste rotte: assegna loro un altro trunk o eliminale.";

/// Eliminazione con conferma ed elenco delle rotte che la bloccano.
#[component]
fn TrunkDeleteCard(
    name: String,
    tenant: String,
    blockers: Option<Result<TrunkUsage, ManageError>>,
) -> impl IntoView {
    let delete = ServerAction::<TrunkDelete>::new();
    let hydrated = use_hydrated();
    let pending = delete.pending();
    let error = Signal::derive(move || delete.value().get().and_then(Result::err));
    let usage = blockers.and_then(Result::ok).unwrap_or_default();
    let link_routes = current_permissions().routes >= AccessLevel::Lettura;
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
                        "Elimina trunk"
                    </Button>
                </ActionForm>
            }
        }
    };
    view! {
        <DeleteCard
            title="Elimina trunk"
            description=DELETE_DESCRIPTION
            question=format!("Eliminare il trunk {name}?")
            blockers=usage.inbound
            outbound_blockers=usage.outbound
            hidden_blockers=usage.hidden_routes
            blocked_description=Some(BLOCKED_DESCRIPTION.to_string())
            link_routes=link_routes
            tenant=tenant
            subject="il trunk"
            confirm=confirm
            error=error
        />
    }
    .into_any()
}
