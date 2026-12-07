//! Pagine dei trunk del tenant: elenco con stato (registrazione letta da
//! Asterisk o approvazione della piattaforma per i trunk per indirizzo IP);
//! modulo con il modo di autenticazione spiegato, la password mai mostrata
//! (vuota = invariata) e la spiegazione dell'approvazione; dettaglio con lo
//! stato, la richiesta di nuova approvazione per i trunk rifiutati, le rotte
//! che usano il trunk e l'eliminazione con conferma.

use crate::components::ui::alert::{Alert, AlertDescription, AlertTitle};
use crate::components::ui::badge::{Badge, BadgeVariant};
use crate::components::ui::button::{Button, ButtonVariant};
use crate::components::ui::dialog::use_dialog_trigger_id;
use crate::components::ui::field::{
    Field, FieldError, FieldLabel, FieldLegend, FieldLegendVariant,
};
use crate::components::ui::input::InputType;
use crate::components::ui::radio_button::{RadioGroup, RadioGroupItem};
use crate::pages::destination::ToggleField;
use crate::pages::encryption::EncryptionChoice;
use crate::pages::extensions::{EDIT_LAYOUT, EncryptionBadge};
use crate::pages::manage::{
    DeleteCard, DetailItem, EditPageHeader, EmptyState, ErrorAlert, FORM_GRID, GridColumn,
    InfoNotice, ListGrid, Loading, NewButton, NoScriptNotice, ReadOnlyField, RegistrationBadge,
    RowEditButton, SearchBox, SectionCard, SelectField, Sort, SortColumn, SuccessNotice, TextField,
    clear_search_href, field_error, general_error, grid_sort, matches_search, notice_identifier,
    polled, shown_label, use_hydrated,
};
use crate::pages::trunk_pricing::TrunkPricingCards;
use crate::pages::{PageHeader, TenantShell, path_param};
use crate::security::{
    ENCRYPTION_LABEL, SIP_PLAIN_PORT, SIP_TLS_PORT, TLS_OFF_NOTE, TRUNK_TRANSPORT_LABEL,
    TRUNK_TRANSPORTS, label_of,
};
use crate::server::{
    AccessLevel, DEFAULT_TRUNK_PORT, ManageError, RegistrationState, TrunkCreate, TrunkDelete,
    TrunkDetail, TrunkForeignCliSet, TrunkList, TrunkMode, TrunkPricingView, TrunkRequestApproval,
    TrunkRow, TrunkStatus, TrunkUpdate, TrunkUsage, current_permissions, trunk_blockers,
    trunk_form_options, trunk_get, trunk_pricing, trunks_list,
};
use icons::Network;
use leptos::form::ActionForm;
use leptos::prelude::*;
use leptos_router::hooks::use_query_map;
use std::sync::Arc;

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
    "transport",
    "encryption",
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

/// Id del modulo di un trunk (il pulsante "Salva" dell'intestazione lo
/// invia da fuori).
const FORM: &str = "trunk-form";

/// Stato del trunk come `Badge`: la registrazione letta da Asterisk o
/// l'approvazione della piattaforma (in attesa, approvato, rifiutato).
#[component]
pub fn TrunkStatusBadge(status: TrunkStatus) -> impl IntoView {
    let (variant, class) = match status {
        TrunkStatus::Registration(state) => {
            return view! { <RegistrationBadge state=state /> }.into_any();
        }
        TrunkStatus::Pending => (
            BadgeVariant::Outline,
            "font-medium border-amber-500/60 text-amber-700 dark:text-amber-400",
        ),
        TrunkStatus::Approved => (BadgeVariant::Default, "font-medium"),
        TrunkStatus::Rejected => (
            BadgeVariant::Outline,
            "font-medium border-destructive/50 text-destructive",
        ),
    };
    view! { <Badge variant=variant class=class>{status.label()}</Badge> }.into_any()
}

/// Elenco (`Trunks: Elenco`).
///
/// La griglia si costruisce una volta: gli aggiornamenti periodici cambiano
/// solo le righe, così le colonne fissate o nascoste restano come sono.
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
    // L'ultimo elenco letto: quello appena arrivato o, se l'aggiornamento è
    // fallito, l'ultimo valido.
    let list = Signal::derive(move || match data.resource.get() {
        Some(Ok(list)) => Some(list),
        _ => data.last_valid.get(),
    });
    let new_href = format!("/{tenant}/admin/trunks/new");
    let actions = can_write
        .then(|| view! { <NewButton href=new_href.clone() label="Nuovo trunk" /> }.into_any());
    let error_tenant = tenant.clone();
    let grid_tenant = tenant.clone();
    view! {
        <TenantShell>
            <div class="flex flex-col gap-3">
                <PageHeader
                    title="Trunk"
                    description="Un trunk collega il centralino a un operatore telefonico (provider SIP): da qui escono le chiamate verso l'esterno ed entrano quelle verso i tuoi numeri."
                    actions=actions
                />
                {deleted.map(|name| view! { <SuccessNotice message=format!("Trunk {name} eliminato.") /> })}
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
                                loaded.then(|| view! { <NoTrunks new_href=new_href.clone() can_write=can_write /> })
                            }
                        }
                    >
                        <TrunkGrid list=list search=search sort=sort tenant=grid_tenant.clone() />
                    </Show>
                </Transition>
            </div>
        </TenantShell>
    }
    .into_any()
}

/// Stato vuoto dell'elenco dei trunk.
#[component]
fn NoTrunks(new_href: String, can_write: bool) -> impl IntoView {
    let action =
        can_write.then(|| view! { <NewButton href=new_href label="Nuovo trunk" /> }.into_any());
    let description = if can_write {
        "Aggiungi il trunk del tuo provider SIP: senza un trunk il centralino non può chiamare all'esterno né ricevere chiamate dai tuoi numeri."
    } else {
        "Non ci sono ancora trunk. Chiedi a un amministratore di aggiungerli."
    };
    view! {
        <EmptyState
            title="Nessun trunk"
            description=description
            icon=view! { <Network /> }.into_any()
            action=action
        />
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

/// Griglia dei trunk con ricerca, conteggi, avvisi sugli stati e stato di
/// ciascun trunk.
#[component]
pub fn TrunkGrid(
    list: Signal<Option<TrunkList>>,
    search: RwSignal<String>,
    sort: RwSignal<Sort>,
    tenant: String,
) -> impl IntoView {
    let can_read = current_permissions().trunks >= AccessLevel::Lettura;
    let all_rows = move || {
        list.with(|list| {
            list.as_ref()
                .map(|list| list.rows.clone())
                .unwrap_or_default()
        })
    };
    let rows = Signal::derive(move || visible_trunks(&all_rows(), &search.get(), sort.get()));
    let total = move || list.with(|list| list.as_ref().map_or(0, |list| list.rows.len()));
    let shown = move || shown_label(rows.with(Vec::len), total(), "trunk", "trunk");
    let notices = move || {
        list.with(|list| {
            let Some(list) = list else {
                return Vec::new();
            };
            let count =
                |state: TrunkStatus| list.rows.iter().filter(|row| row.status == state).count();
            let mut notices: Vec<String> = [TrunkStatus::Pending, TrunkStatus::Rejected]
                .into_iter()
                .filter_map(|state| waiting_notice(count(state), state))
                .collect();
            let has_registration = list
                .rows
                .iter()
                .any(|row| row.auth_mode == TrunkMode::Registration);
            if has_registration && !list.registration_available {
                notices.push(crate::pages::manage::REGISTRATION_UNAVAILABLE.to_string());
            }
            notices
        })
    };
    let columns = vec![
        GridColumn::new("name", "Nome", 170)
            .primary()
            .pinned()
            .sortable(grid_sort(sort, search, SortColumn::Number))
            .class("font-mono"),
        GridColumn::new("display_name", "Descrizione", 180)
            .grow()
            .hideable()
            .sortable(grid_sort(sort, search, SortColumn::Name)),
        GridColumn::new("host", "Host", 240)
            .hideable()
            .class("font-mono"),
        GridColumn::new("auth", "Autenticazione", 160).hideable(),
        GridColumn::new("status", "Stato", 210).hideable(),
        GridColumn::new("caller_id", "CallerID", 150)
            .hideable()
            .class("font-mono"),
    ];
    let cell = Arc::new(|row: &TrunkRow, column: &'static str| match column {
        "name" => row.name.clone().into_any(),
        "display_name" => row.display_name.clone().into_any(),
        "host" => format!("{}:{}", row.host, row.port).into_any(),
        "auth" => view! { <span title=row.auth_mode.description()>{row.auth_mode.label()}</span> }
            .into_any(),
        "status" => view! { <TrunkStatusBadge status=row.status /> }.into_any(),
        _ => row
            .caller_id
            .clone()
            .unwrap_or_else(|| "—".to_string())
            .into_any(),
    });
    let detail = move |row: &TrunkRow| format!("/{tenant}/admin/trunks/{}", row.name);
    let row_href = {
        let detail = detail.clone();
        Arc::new(move |row: &TrunkRow| can_read.then(|| detail(row)))
    };
    let toolbar = move || {
        view! {
            <SearchBox search=search sort=sort placeholder="Cerca per nome, host, autenticazione o stato" />
            <span data-name="ListCount" class="text-sm text-muted-foreground">{shown}</span>
        }
    };
    let empty = move || {
        let query = search.get();
        view! {
            <div class="flex flex-col items-start gap-2">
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
        }
    };
    let row_key = Arc::new(|row: &TrunkRow| row.name.clone());
    let grid = if can_read {
        let actions =
            Arc::new(move |row: &TrunkRow| view! { <RowEditButton href=detail(row) /> }.into_any());
        view! {
            <ListGrid
                label="Trunk"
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
                label="Trunk"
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
        <div class="flex flex-col gap-2">
            {move || notices().into_iter().map(|notice| view! { <InfoNotice message=notice /> }).collect_view()}
            {grid}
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
    /// `udp` o `tls`.
    transport: String,
    /// `nessuna`, `preferita` o `obbligatoria`.
    encryption: String,
}

/// Trasporto del modulo: Select «UDP / TLS»; con TLS la porta passa a 5061
/// se era 5060 (e viceversa) e la «Cifratura» si può scegliere.
#[component]
fn TransportField(
    transport: RwSignal<String>,
    tls_available: Signal<bool>,
    error: Signal<Option<ManageError>>,
) -> impl IntoView {
    let options = TRUNK_TRANSPORTS
        .iter()
        .map(|(value, label)| (value.to_string(), label.to_string()))
        .collect();
    let initial = transport.get_untracked();
    // Il campo «Porta» è scritto dal modulo: il suo valore si cambia nel
    // browser quando il trasporto cambia e la porta era quella di prima.
    Effect::new(move |previous: Option<String>| {
        use wasm_bindgen::JsCast;
        let current = transport.get();
        if let Some(previous) = previous.filter(|previous| *previous != current) {
            let (from, to) = if current == "tls" {
                (SIP_PLAIN_PORT, SIP_TLS_PORT)
            } else {
                (SIP_TLS_PORT, SIP_PLAIN_PORT)
            };
            let _ = previous;
            if let Some(input) = document()
                .get_element_by_id("field-port")
                .and_then(|element| element.dyn_into::<web_sys::HtmlInputElement>().ok())
                && input.value() == from.to_string()
            {
                input.set_value(&to.to_string());
            }
        }
        current
    });
    view! {
        <div class="flex flex-col gap-2" data-name="TransportField">
            <SelectField
                name="transport"
                label=TRUNK_TRANSPORT_LABEL
                options=options
                selected=initial
                bind=transport
                error=field_error(error.get_untracked(), "transport")
            />
            <p
                data-name="TransportOffNote"
                class="text-sm text-muted-foreground"
                class:hidden=move || tls_available.get()
            >
                {TLS_OFF_NOTE}
            </p>
        </div>
    }
    .into_any()
}

/// Campi del modulo di un trunk (comuni a creazione e modifica), nella
/// griglia a due colonne del modulo. In modifica il nome è di sola lettura e
/// la password vuota resta invariata.
#[component]
fn TrunkFields(
    values: TrunkValues,
    editing: bool,
    /// In modifica: il trunk ha una password salvata.
    password_set: bool,
    /// In modifica: il trunk è per IP e approvato (cambiare host, porta o
    /// modo lo riporta in attesa).
    approved_ip: bool,
    /// Il SIP cifrato è acceso sulla piattaforma.
    tls_available: Signal<bool>,
    error: Signal<Option<ManageError>>,
) -> impl IntoView {
    let mode = RwSignal::new(values.auth_mode.value().to_string());
    let transport = RwSignal::new(values.transport.clone());
    let tls_chosen = Signal::derive(move || transport.get() == "tls");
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
    let registration = move || mode.get() == TrunkMode::Registration.value();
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
        <div class="md:col-span-2">
            <AuthModeField mode=mode error=error />
        </div>
        <div
            data-name="IpApprovalInfo"
            class="md:col-span-2"
            class:hidden=move || registration() || approved_ip
        >
            <Alert class="border-amber-500/60 text-amber-800 dark:text-amber-300">
                <AlertTitle>"Serve l'approvazione della piattaforma"</AlertTitle>
                <AlertDescription>{IP_APPROVAL_EXPLANATION}</AlertDescription>
            </Alert>
        </div>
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
        // Trunk per IP già approvato: al posto della spiegazione generale un
        // solo avviso, coerente con lo stato (solo nel modo per IP).
        {approved_ip
            .then(|| {
                view! {
                    <div data-name="ApprovedIpNotice" class="md:col-span-2" class:hidden=registration>
                        <InfoNotice message="Il trunk è approvato: cambiare host, porta o modo di autenticazione lo riporta in attesa di approvazione, e intanto non riceve né invia chiamate." />
                    </div>
                }
            })}
        <fieldset class="grid gap-4 rounded-md border p-3 md:col-span-2 md:grid-cols-2" class:hidden=move || !registration()>
            <FieldLegend variant=FieldLegendVariant::Label class="mb-0 px-1">
                "Credenziali della registrazione"
            </FieldLegend>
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
        <TransportField transport=transport tls_available=tls_available error=error />
        <EncryptionChoice
            value=values.encryption
            tls_available=tls_available
            error=error
            needs_transport=tls_chosen
        />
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

/// Modo di autenticazione: `RadioGroup` del registro con le due scelte e la
/// spiegazione di ciascuna; il valore viaggia nel campo nascosto `auth_mode`.
#[component]
fn AuthModeField(mode: RwSignal<String>, error: Signal<Option<ManageError>>) -> impl IntoView {
    let message = move || field_error(error.get(), "auth_mode");
    let initial = mode.get_untracked();
    // Le scelte nascono dentro `RadioGroup`, che fornisce il valore come
    // contesto a `RadioGroupItem`.
    let choices = move || {
        TrunkMode::ALL
        .into_iter()
        .map(|choice| {
            let id = format!("field-auth_mode-{}", choice.value());
            let label_for = id.clone();
            view! {
                <label
                    for=label_for
                    class="flex cursor-pointer items-start gap-3 rounded-md border p-3 hover:bg-accent has-[[data-state=checked]]:border-primary has-[[data-state=checked]]:bg-primary/5"
                >
                    <RadioGroupItem value=choice.value() id=id class="mt-0.5" />
                    <span class="flex flex-col gap-1">
                        <span class="text-sm font-medium">{choice.label()}</span>
                        <span class="text-xs text-muted-foreground">{choice.description()}</span>
                    </span>
                </label>
            }
        })
        .collect_view()
    };
    view! {
        <Field class="gap-2">
            <FieldLabel>"Autenticazione"</FieldLabel>
            <input type="hidden" name="auth_mode" value=initial prop:value=move || mode.get() />
            <RadioGroup value=mode class="grid gap-2 sm:grid-cols-2">
                {choices()}
            </RadioGroup>
            {move || message().map(|message| view! { <FieldError>{message}</FieldError> })}
        </Field>
    }
    .into_any()
}

/// Creazione (`Trunks: Scrittura`); riuscita, porta al dettaglio.
#[component]
pub fn TrunkNewPage() -> impl IntoView {
    let tenant = path_param("tenant");
    let create = ServerAction::<TrunkCreate>::new();
    let hydrated = use_hydrated();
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
        transport: "udp".to_string(),
        encryption: "nessuna".to_string(),
    };
    let choices = {
        let tenant = tenant.clone();
        Resource::new(move || tenant.clone(), trunk_form_options)
    };
    let tls_available = Signal::derive(move || {
        choices
            .get()
            .and_then(Result::ok)
            .is_some_and(|choices| choices.tls_available)
    });
    view! {
        <TenantShell>
            <div class="flex flex-col gap-3">
                <EditPageHeader
                    title="Nuovo trunk"
                    form=FORM
                    cancel_href=list_href
                    pending=create.pending()
                    disabled=Signal::derive(move || !hydrated.get())
                />
                <NoScriptNotice />
                <ActionForm action=create attr:id=FORM>
                    <SectionCard
                        title="Dati del trunk"
                        description="Trovi host, porta e credenziali nei dati che il provider ti ha dato per collegare un centralino."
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
                            <TrunkFields
                                values=values
                                editing=false
                                password_set=false
                                approved_ip=false
                                tls_available=tls_available
                                error=error
                            />
                        </div>
                    </SectionCard>
                </ActionForm>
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
    } else if query.get("listino").is_some() {
        Some("Listino salvato.")
    } else if query.get("limite").is_some() {
        Some("Limite di chiamate salvato.")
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
    let pricing = {
        let (tenant, name) = (tenant.clone(), name.clone());
        Resource::new(|| (), move |_| trunk_pricing(tenant.clone(), name.clone()))
    };
    let choices = can_write.then(|| {
        let tenant = tenant.clone();
        Resource::new(move || tenant.clone(), trunk_form_options)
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
                            let blockers = match blockers {
                                Some(blockers) => Some(blockers.await),
                                None => None,
                            };
                            // Il trunk esiste (dettaglio letto): il listino
                            // di un trunk sparito nel frattempo è vuoto.
                            let pricing = Some(pricing.await.map(Option::unwrap_or_default));
                            let tls_available = match choices {
                                Some(choices) => {
                                    choices.await.map(|choices| choices.tls_available).unwrap_or(false)
                                }
                                None => false,
                            };
                            match detail {
                                Ok(Some(detail)) => {
                                    view! {
                                        <TrunkEditor
                                            detail=detail
                                            blockers=blockers
                                            tenant=tenant
                                            notice=notice
                                            pricing=pricing
                                            tls_available=tls_available
                                        />
                                    }
                                        .into_any()
                                }
                                Ok(None) => {
                                    view! {
                                        <PageHeader title=title />
                                        <EmptyState
                                            title="Trunk inesistente"
                                            description=format!(
                                                "Il trunk {name} non esiste: potrebbe essere stato eliminato.",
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

/// Pagina di un trunk esistente: con `Scrittura` "Modifica trunk …" con
/// Salva e Annulla in alto, i dati e l'eliminazione a sinistra, stato e
/// rotte che lo usano a destra; senza, gli stessi dati in sola lettura.
#[component]
pub fn TrunkEditor(
    detail: TrunkDetail,
    /// `Some` solo con `Scrittura`.
    blockers: Option<Result<TrunkUsage, ManageError>>,
    tenant: String,
    /// Esito dall'URL (creato, salvato, richiesta inviata, listino o limite
    /// salvati).
    #[prop(optional_no_strip)]
    notice: Option<&'static str>,
    /// Listino e limite di chiamate (`trunk_pricing`); senza, le schede non
    /// compaiono.
    #[prop(optional_no_strip)]
    pricing: Option<Result<TrunkPricingView, ManageError>>,
    /// Il SIP cifrato è acceso sulla piattaforma (solo con `Scrittura`).
    #[prop(optional)]
    tls_available: bool,
) -> impl IntoView {
    let can_write = blockers.is_some();
    let pricing = pricing.map(|pricing| match pricing {
        Ok(pricing) => view! {
            <TrunkPricingCards pricing=pricing trunk=detail.name.clone() tenant=tenant.clone() can_write=can_write />
        }
        .into_any(),
        Err(error) => view! { <ErrorAlert error=error tenant=tenant.clone() /> }.into_any(),
    });
    let name = detail.name.clone();
    let usage = detail.used_by.clone().map(|usage| {
        view! { <TrunkUsageCard usage=usage active=detail.status.is_active() tenant=tenant.clone() /> }
    });
    let side = view! {
        <div class="flex flex-col gap-3 xl:col-start-2 xl:row-span-2 xl:row-start-1">
            <TrunkStateCard detail=detail.clone() tenant=tenant.clone() can_write=can_write />
            {usage}
        </div>
    };
    let notice = notice.map(|message| view! { <SuccessNotice message=message /> });
    if !can_write {
        return view! {
            <PageHeader title=format!("Trunk {name}") description=detail.display_name.clone() />
            {notice}
            <div class=EDIT_LAYOUT>
                <TrunkReadCard detail=detail.clone() />
                {side}
                <div class="flex flex-col gap-3 xl:col-start-1">{pricing}</div>
            </div>
        }
        .into_any();
    }
    let update = ServerAction::<TrunkUpdate>::new();
    let hydrated = use_hydrated();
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
        transport: detail.transport.clone(),
        encryption: detail.encryption.clone(),
    };
    let form_tenant = tenant.clone();
    view! {
        <EditPageHeader
            title=format!("Modifica trunk {name}")
            subtitle=Signal::stored(detail.display_name.clone())
            form=FORM
            cancel_href=format!("/{tenant}/admin/trunks")
            pending=update.pending()
            disabled=Signal::derive(move || !hydrated.get())
        />
        {notice}
        <div class=EDIT_LAYOUT>
            <ActionForm action=update attr:id=FORM>
                <SectionCard title="Dati del trunk" description="Le modifiche valgono dopo il salvataggio, dalla prossima chiamata.">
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
                        <TrunkFields
                            values=values
                            editing=true
                            password_set=detail.password_set
                            approved_ip=approved_ip
                            tls_available=Signal::stored(tls_available)
                            error=error
                        />
                    </div>
                </SectionCard>
                <NoScriptNotice />
            </ActionForm>
            {side}
            <div class="flex flex-col gap-3 xl:col-start-1">
                <ForeignCliCard name=name.clone() tenant=tenant.clone() accepts=detail.accepts_foreign_cli />
                {pricing}
                <TrunkDeleteCard name=name.clone() tenant=tenant.clone() blockers=blockers />
            </div>
        </div>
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
                <SectionCard title="Stato">
                    <div class="flex flex-col gap-2">
                        <RegistrationBadge state=state />
                        <p class="text-xs text-muted-foreground">{note}</p>
                    </div>
                </SectionCard>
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
        <div data-name="TrunkUsage">
            <SectionCard title="Rotte che usano il trunk">
                <div class="flex flex-col gap-3">
                    {warning}
                    {if empty {
                        view! { <p class="text-sm text-muted-foreground">"Nessuna rotta usa questo trunk."</p> }
                            .into_any()
                    } else {
                        view! { <dl class="grid grid-cols-2 gap-3">{outbound} {inbound}</dl> }.into_any()
                    }}
                </div>
            </SectionCard>
        </div>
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
        <SectionCard title="Dati del trunk">
                <dl class="grid gap-3 sm:grid-cols-2 xl:grid-cols-3">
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
                    <DetailItem label=TRUNK_TRANSPORT_LABEL>
                        {label_of(&TRUNK_TRANSPORTS, &detail.transport)}
                    </DetailItem>
                    <DetailItem label=ENCRYPTION_LABEL>
                        <EncryptionBadge value=detail.encryption />
                    </DetailItem>
                </dl>
        </SectionCard>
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

/// Spiegazione di «Accetta numeri non miei».
pub const FOREIGN_CLI_HINT: &str = "Sulle chiamate rinviate fuori (IVR, ring group, follow-me) il trunk fa uscire il numero di chi chiama davvero. Attivalo solo se il provider lo permette: altrimenti esce il numero dell'interno o il CallerID della rotta.";

/// Opzione «Accetta numeri non miei» del trunk.
#[component]
fn ForeignCliCard(name: String, tenant: String, accepts: bool) -> impl IntoView {
    let save = ServerAction::<TrunkForeignCliSet>::new();
    let hydrated = use_hydrated();
    let value = RwSignal::new(accepts);
    let saved = move || !save.pending().get() && matches!(save.value().get(), Some(Ok(())));
    let error = move || save.value().get().and_then(Result::err);
    let alert_tenant = tenant.clone();
    view! {
        <div data-name="ForeignCliCard">
            <SectionCard title="Numeri non miei">
                <ActionForm action=save>
                    <div class="flex flex-col gap-3">
                        <input type="hidden" name="tenant" value=tenant />
                        <input type="hidden" name="name" value=name />
                        <input type="hidden" name="accepts" value=accepts.to_string() prop:value=move || value.get().to_string() />
                        {move || saved().then(|| view! { <SuccessNotice message="Opzione salvata." /> })}
                        {move || error().map(|error| view! { <ErrorAlert error=error tenant=alert_tenant.clone() /> })}
                        <ToggleField id="field-foreign-cli" label="Accetta numeri non miei" description=FOREIGN_CLI_HINT value=value />
                        <div>
                            <Button attr:r#type="submit" attr:disabled=move || !hydrated.get() || save.pending().get()>
                                "Salva opzione"
                            </Button>
                        </div>
                    </div>
                </ActionForm>
            </SectionCard>
        </div>
    }
    .into_any()
}
