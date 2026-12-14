//! Pagine degli interni del tenant: elenco con ricerca, ordinamento, stato
//! di registrazione e chiamate in corso; creazione con le credenziali SIP
//! mostrate una sola volta; dettaglio con modifica, rigenerazione della
//! password SIP ed eliminazione.

use crate::components::ui::alert::{Alert, AlertDescription};
use crate::components::ui::alert_dialog::{
    AlertDialog, AlertDialogBody, AlertDialogClose, AlertDialogContent, AlertDialogDescription,
    AlertDialogFooter, AlertDialogHeader, AlertDialogTitle, AlertDialogTrigger,
};
use crate::components::ui::badge::{Badge, BadgeVariant};
use crate::components::ui::button::{Button, ButtonSize, ButtonVariant};
use crate::components::ui::card::{
    Card, CardContent, CardDescription, CardHeader, CardSize, CardTitle,
};
use crate::components::ui::dialog::use_dialog_trigger_id;
use crate::components::ui::field::{
    Field, FieldContent, FieldDescription, FieldError, FieldLabel, FieldVariant,
};
use crate::components::ui::input::InputType;
use crate::components::ui::switch::Switch;
use crate::components::ui::textarea::Textarea;
use crate::components::ui::tooltip::{Tooltip, TooltipContent};
use crate::pages::encryption::EncryptionChoice;
use crate::pages::extension_link::LinkedUserCard;
use crate::pages::follow_me::{FollowMeCard, FollowMeData};
use crate::pages::manage::{
    CheckField, CopyField, CredentialsPanel, DeleteCard, DetailItem, EditPageHeader, EmptyState,
    ErrorAlert, FORM_GRID, GridColumn, InfoNotice, ListGrid, Loading, NewButton, NoScriptNotice,
    Polled, ReadOnlyField, RegistrationBadge, RowEditButton, SearchBox, SectionCard, SelectField,
    Sort, SortColumn, SuccessNotice, TextField, clear_search_href, field_error, general_error,
    grid_sort, link_button_class, matches_search, notice_identifier, polled, shown_label,
    use_hydrated,
};
use crate::pages::presence::{DndBadge, PresenceCard};
use crate::pages::record_option::{RecordKind, RecordOptionCard};
use crate::pages::secretary_filter::{SecretaryFilterCard, SecretaryFilterData};
use crate::pages::voicemail_box::{VoicemailBoxCard, VoicemailBoxData};
use crate::pages::{PageHeader, TenantShell, path_param};
use crate::security::{ENCRYPTION_LABEL, encryption_label};
use crate::server::{
    AccessLevel, CallsAvailability, DeskLogin, DeskLogout, ExtensionChoices, ExtensionClearPin,
    ExtensionCreate, ExtensionDelete, ExtensionDetail, ExtensionDevices, ExtensionList,
    ExtensionRegeneratePassword, ExtensionRow, ExtensionSave, ExtensionSetPin, ExtensionUsage,
    INVALID_WEBRTC, MOBILE_TOGETHER, ManageError, RegistrationState, current_permissions,
    extension_blockers, extension_form_options, extension_get, extensions_list,
};
use crate::server::{
    follow_me_get, follow_me_options, presence_list, secretary_filter_get, voicemail_box_get,
};
use icons::Phone;
use leptos::form::ActionForm;
use leptos::prelude::*;
use leptos_router::hooks::use_query_map;
use std::sync::Arc;

/// Campi del modulo di un interno (per separare gli errori da mostrare in
/// cima da quelli accanto ai campi).
const FIELDS: &[&str] = &["number", "display_name", "outbound_caller_id", "encryption"];

/// Campi del modulo della pagina di un interno esistente: i dati e i
/// dispositivi.
const EDIT_FIELDS: &[&str] = &[
    "display_name",
    "outbound_caller_id",
    "class_of_service",
    "max_devices",
    "mobile_number",
    "mobile_mode",
    "mobile_delay",
    "hot_desk",
    "allowed_networks",
    "encryption",
    "webrtc",
];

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
    // Gli interni in non disturbare, solo con `Presence: Elenco`.
    let presence = (current_permissions().presence >= AccessLevel::Elenco).then(|| {
        let tenant = tenant.clone();
        polled(move || presence_list(tenant.clone()))
    });
    let dnd = Signal::derive(move || {
        let Some(presence) = presence else {
            return Vec::new();
        };
        match presence.resource.get() {
            Some(Ok(rows)) => Some(rows),
            _ => presence.last_valid.get(),
        }
        .map(|rows| {
            rows.into_iter()
                .filter(|row| row.dnd)
                .map(|row| row.extension)
                .collect()
        })
        .unwrap_or_default()
    });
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
                        <ExtensionGrid list=list search=search sort=sort tenant=grid_tenant.clone() dnd=dnd />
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
    /// Interni in non disturbare (vuoto senza `Presence: Elenco`).
    dnd: Signal<Vec<String>>,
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
        GridColumn::new("encryption", ENCRYPTION_LABEL, 140).hideable(),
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
            "number" => {
                let number = row.number.clone();
                let badge = {
                    let number = number.clone();
                    move || {
                        dnd.with(|dnd| dnd.contains(&number))
                            .then(|| view! { <DndBadge /> })
                    }
                };
                view! {
                    <span class="inline-flex flex-wrap items-center gap-2">{number}{badge}</span>
                }
                .into_any()
            }
            "name" => row.display_name.clone().into_any(),
            "caller_id" => row
                .outbound_caller_id
                .clone()
                .unwrap_or_else(|| "—".to_string())
                .into_any(),
            "registration" => view! { <RegistrationBadge state=row.registration /> }.into_any(),
            "encryption" => view! { <EncryptionBadge value=row.encryption.clone() /> }.into_any(),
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

/// Badge della cifratura: spento per «nessuna», avviso per «preferita»,
/// pieno per «obbligatoria».
#[component]
pub fn EncryptionBadge(value: String) -> impl IntoView {
    let label = encryption_label(&value);
    match value.as_str() {
        "obbligatoria" => view! { <Badge variant=BadgeVariant::Success>{label}</Badge> }.into_any(),
        "preferita" => view! { <Badge variant=BadgeVariant::Info>{label}</Badge> }.into_any(),
        _ => view! { <Badge variant=BadgeVariant::Muted>{label}</Badge> }.into_any(),
    }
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
    let choices = {
        let tenant = tenant.clone();
        Resource::new(move || tenant.clone(), extension_form_options)
    };
    let tls_available = Signal::derive(move || {
        choices
            .get()
            .and_then(Result::ok)
            .is_some_and(|choices| choices.tls_available)
    });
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
                                <EncryptionChoice
                                    value="nessuna"
                                    tls_available=tls_available
                                    error=error
                                    prefix="new-encryption"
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
    let form_options = can_write.then(|| {
        let tenant = tenant.clone();
        Resource::new(|| (), move |_| extension_form_options(tenant.clone()))
    });
    let status = {
        let (tenant, number) = (tenant.clone(), number.clone());
        polled(move || extension_get(tenant.clone(), number.clone()))
    };
    let follow_notice = match use_query_map().read_untracked().get("follow_me").as_deref() {
        Some("salvato") => Some("Follow-me salvato."),
        Some("tolto") => Some("Follow-me tolto."),
        _ => None,
    };
    let follow_view = {
        let (tenant, number) = (tenant.clone(), number.clone());
        Resource::new(
            || (),
            move |_| follow_me_get(tenant.clone(), number.clone()),
        )
    };
    let follow_choices = can_write.then(|| {
        let tenant = tenant.clone();
        Resource::new(|| (), move |_| follow_me_options(tenant.clone()))
    });
    let filter_notice = match use_query_map().read_untracked().get("filtro").as_deref() {
        Some("salvato") => Some("Filtro segretaria salvato."),
        Some("tolto") => Some("Filtro segretaria tolto."),
        _ => None,
    };
    let filter_view = {
        let (tenant, number) = (tenant.clone(), number.clone());
        Resource::new(
            || (),
            move |_| secretary_filter_get(tenant.clone(), number.clone()),
        )
    };
    let permissions = current_permissions();
    let box_notice = match use_query_map().read_untracked().get("casella").as_deref() {
        Some("salvata") => Some("Casella vocale salvata."),
        Some("pin") => Some("PIN della casella tolto."),
        _ => None,
    };
    // La casella si legge con `Extensions: Lettura`, come la sua rotta REST.
    let box_view = (permissions.extensions >= AccessLevel::Lettura).then(|| {
        let (tenant, number) = (tenant.clone(), number.clone());
        Resource::new(
            || (),
            move |_| voicemail_box_get(tenant.clone(), number.clone()),
        )
    });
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
                            let form_options = match form_options {
                                Some(options) => Some(options.await),
                                None => None,
                            };
                            // Le scelte delle destinazioni servono a entrambe le
                            // schede: lette una volta.
                            let choices = match follow_choices {
                                Some(choices) => Some(choices.await),
                                None => None,
                            };
                            let follow_me = FollowMeData {
                                notice: follow_notice,
                                view: follow_view.await,
                                choices: choices.clone(),
                            };
                            let secretary = SecretaryFilterData {
                                notice: filter_notice,
                                view: filter_view.await,
                                choices,
                            };
                            let mailbox = match box_view {
                                Some(view) => Some(VoicemailBoxData {
                                    view: view.await,
                                    can_write,
                                    can_open_messages: permissions.voicemail >= AccessLevel::Elenco,
                                    notice: box_notice,
                                }),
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
                                            form_options=form_options
                                            follow_me=follow_me
                                            secretary=secretary
                                            mailbox=mailbox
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
    /// Classi e interni per il modulo: `Some` solo con `Scrittura`.
    #[prop(optional_no_strip)]
    form_options: Option<Result<ExtensionChoices, ManageError>>,
    /// Follow-me dell'interno.
    #[prop(optional)]
    follow_me: Option<FollowMeData>,
    /// Filtro segretaria dell'interno, accanto al follow-me.
    #[prop(optional)]
    secretary: Option<SecretaryFilterData>,
    /// Casella vocale dell'interno, dopo il filtro segretaria.
    #[prop(optional_no_strip)]
    mailbox: Option<VoicemailBoxData>,
) -> impl IntoView {
    let number = detail.number.clone();
    let list_href = format!("/{tenant}/admin/extensions");
    // Stato attuale dei dispositivi (occupante, PIN, avvisi): l'ultimo letto
    // dall'aggiornamento periodico, all'inizio quello della pagina.
    let current = {
        let initial = detail.devices.clone();
        Signal::derive(move || {
            match status.resource.get() {
                Some(Ok(Some(detail))) => Some(detail.devices),
                _ => status
                    .last_valid
                    .get()
                    .flatten()
                    .map(|detail| detail.devices),
            }
            .unwrap_or_else(|| initial.clone())
        })
    };
    let options = form_options.and_then(Result::ok).unwrap_or_default();
    // Postazione o PIN secondo lo stato salvato: dopo un salvataggio che
    // cambia "Postazione condivisa" la colonna si scambia da sola, senza
    // ricaricare la pagina (e senza perdere il toast). Il `Memo` cambia solo
    // con `hot_desk`: gli aggiornamenti periodici non ricreano le schede
    // (e il campo del PIN in cui si sta scrivendo).
    let is_desk = Memo::new(move |_| current.with(|devices| devices.hot_desk));
    let devices_side = {
        let (number, tenant) = (number.clone(), tenant.clone());
        let users = options.desk_users.clone();
        move || {
            if is_desk.get() {
                view! {
                    <DeskCard
                        desk=number.clone()
                        tenant=tenant.clone()
                        can_write=can_write
                        users=users.clone()
                        current=current
                        status=status
                    />
                }
                .into_any()
            } else {
                view! {
                    <PinCard
                        number=number.clone()
                        tenant=tenant.clone()
                        can_write=can_write
                        current=current
                        status=status
                    />
                }
                .into_any()
            }
        }
    };
    // Scheda «Presenza» sotto il follow-me, con `Presence: Lettura` e mai per
    // una postazione (che non ha un non disturbare suo).
    let presence_card = {
        let (number, tenant) = (number.clone(), tenant.clone());
        let visible = current_permissions().presence >= AccessLevel::Lettura;
        move || {
            (visible && !is_desk.get()).then(|| {
                view! {
                    <div class="xl:col-start-1">
                        <PresenceCard tenant=tenant.clone() number=number.clone() />
                    </div>
                }
            })
        }
    };
    let side = view! {
        <div class="flex flex-col gap-3 xl:col-start-2 xl:row-span-2 xl:row-start-1">
            <StatusCard status=status initial=detail.clone() />
            {devices_side}
            <SipCard detail=detail.clone() tenant=tenant.clone() can_write=can_write />
            {(current_permissions().phones >= AccessLevel::Elenco)
                .then(|| {
                    view! {
                        <crate::pages::phones::ExtensionPhonesCard number=number.clone() tenant=tenant.clone() />
                    }
                })}
        </div>
    };
    if !can_write {
        return view! {
            <PageHeader title=format!("Interno {number}") description=detail.display_name.clone() />
            <div class=EDIT_LAYOUT>
                <div class="flex flex-col gap-3">
                    <ExtensionReadCard detail=detail.clone() />
                    <LinkedUserCard
                        user=detail.user.clone()
                        hot_desk=is_desk
                        tenant=tenant.clone()
                        number=number.clone()
                        can_write=false
                    />
                    <DevicesReadCard devices=detail.devices.clone() current=current />
                    {follow_me.clone().map(|data| view! { <FollowMeCard data=data tenant=tenant.clone() number=number.clone() /> })}
                    {presence_card.clone()}
                    {secretary.clone().map(|data| view! { <SecretaryFilterCard data=data tenant=tenant.clone() number=number.clone() /> })}
                    {mailbox.clone().map(|data| view! { <VoicemailBoxCard data=data tenant=tenant.clone() number=number.clone() /> })}
                    <RecordOptionCard kind=RecordKind::Extension tenant=tenant.clone() name=number.clone() can_write=false />
                </div>
                {side}
            </div>
        }
        .into_any();
    }
    let update = ServerAction::<ExtensionSave>::new();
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
            <ExtensionEditCard
                detail=detail.clone()
                tenant=tenant.clone()
                name=name
                update=update
                classes=options.classes
                tls_available=options.tls_available
                current=current
                status=status
            />
            {side}
            <div class="xl:col-start-1">
                <LinkedUserCard
                    user=detail.user.clone()
                    hot_desk=is_desk
                    tenant=tenant.clone()
                    number=number.clone()
                    can_write=true
                />
            </div>
            <div class="xl:col-start-1">
                {follow_me.clone().map(|data| view! { <FollowMeCard data=data tenant=tenant.clone() number=number.clone() /> })}
            </div>
            {presence_card}
            <div class="xl:col-start-1">
                {secretary.clone().map(|data| view! { <SecretaryFilterCard data=data tenant=tenant.clone() number=number.clone() /> })}
            </div>
            <div class="xl:col-start-1">
                {mailbox.clone().map(|data| view! { <VoicemailBoxCard data=data tenant=tenant.clone() number=number.clone() /> })}
            </div>
            <div class="xl:col-start-1">
                <RecordOptionCard kind=RecordKind::Extension tenant=tenant.clone() name=number.clone() can_write=true />
            </div>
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
                <DetailItem label=ENCRYPTION_LABEL>
                    <EncryptionBadge value=detail.encryption />
                </DetailItem>
            </dl>
        </SectionCard>
    }
    .into_any()
}

/// Modulo della pagina dell'interno (inviato dal pulsante "Salva"
/// dell'intestazione): nome e CallerID, poi dispositivi e reperibilità.
#[component]
fn ExtensionEditCard(
    detail: ExtensionDetail,
    tenant: String,
    name: RwSignal<String>,
    update: ServerAction<ExtensionSave>,
    /// Classi di servizio da proporre.
    classes: Vec<String>,
    tls_available: bool,
    current: Signal<ExtensionDevices>,
    status: Polled<Option<ExtensionDetail>>,
) -> impl IntoView {
    let pending = update.pending();
    // Nome inviato, applicato al sottotitolo quando il salvataggio riesce;
    // lo stato riletto aggiorna avvisi e colonna di destra.
    let sent: StoredValue<Option<String>> = StoredValue::new(None);
    Effect::new(move |_| {
        if let Some(input) = update.input().get() {
            sent.set_value(Some(input.display_name));
        }
    });
    Effect::new(move |_| {
        if matches!(update.value().get(), Some(Ok(()))) {
            if let Some(saved) = sent.get_value() {
                name.set(saved);
            }
            status.resource.refetch();
        }
    });
    let error = Signal::derive(move || update.value().get().and_then(Result::err));
    let saved = move || !pending.get() && matches!(update.value().get(), Some(Ok(())));
    let alert_tenant = tenant.clone();
    let devices = detail.devices.clone();
    let webrtc_allowed = web_allowed(&detail.number, devices.hot_desk);
    view! {
        <ActionForm action=update attr:id=FORM>
            <div class="flex flex-col gap-3">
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
                        general_error(error.get(), EDIT_FIELDS)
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
                    <EncryptionChoice
                        value=detail.encryption.clone()
                        tls_available=Signal::stored(tls_available)
                        error=error
                    />
                </div>
            </SectionCard>
            <DevicesCard
                devices=devices.clone()
                classes=classes
                current=current
                error=error
                webrtc=detail.webrtc
                web_allowed=webrtc_allowed
            />
            <AllowedNetworksCard networks=devices.allowed_networks.clone() error=error />
            </div>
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
            other_blockers=blockers.apps
            hidden_others=blockers.hidden_apps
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

// --- Dispositivi e reperibilità (Fase 2) ---------------------------------------

pub const CLASS_HINT: &str =
    "Quali rotte in uscita può usare l'interno. Senza classe le usa tutte.";
pub const DEVICES_HINT: &str = "Quanti telefoni possono registrarsi insieme con le stesse credenziali SIP: squillano tutti per le chiamate dirette all'interno; nelle code squilla uno solo.";
pub const MOBILE_HINT: &str = "Un numero esterno, per esempio 0331234567: squilla anche lui per le chiamate rivolte all'interno (non per quelle delle code). Esce con le rotte permesse dalla classe e con il CallerID dell'interno.";
/// Solo per la TUI, finché non offre il follow-me (Task 10).
pub const MOBILE_DELAY_HINT: &str =
    "Richiesto con «Dopo un ritardo»: da 5 a 60 secondi. I telefoni squillano subito.";
pub const CAN_RECORD_LABEL: &str = "Può registrare audio";
pub const CAN_RECORD_DESCRIPTION: &str =
    "Con *77 e il codice di un audio, questo interno può sostituirne il contenuto dal telefono.";
pub const HOT_DESK_DESCRIPTION: &str = "Telefono condiviso: un interno con PIN entra con *11, il suo numero e il PIN, ed esce con *12; da qui lo si fa entrare anche senza PIN. Una postazione ha un solo telefono, nessun PIN e nessun cellulare.";

/// Spiegazione del PIN di accesso alle postazioni (pagina web e TUI).
pub const PIN_INTRO: &str = "Con il PIN l'interno entra in una postazione condivisa dal telefono (*11). Il PIN non viene mai mostrato.";
pub const PIN_HINT: &str = "Da 4 a 8 cifre.";
/// "Fai entrare" senza nessun interno ammesso.
pub const NOBODY_MAY_ENTER: &str = "Fai entrare: nessun interno può entrare (serve un numero di sole cifre e non essere una postazione).";

/// Valori dei campi dei dispositivi che una postazione manda sempre: un
/// telefono, nessun cellulare (il modulo web li ha nascosti, la TUI li usa
/// al posto di quelli scritti).
pub const DESK_DEVICES: [(&str, &str); 4] = [
    ("max_devices", "1"),
    ("mobile_number", ""),
    ("mobile_mode", MOBILE_TOGETHER),
    ("mobile_delay", ""),
];

/// Valore fisso del campo `name` per una postazione, se ne ha uno.
pub fn desk_device_value(name: &str) -> Option<&'static str> {
    DESK_DEVICES
        .iter()
        .find(|(field, _)| *field == name)
        .map(|(_, value)| *value)
}

/// Interni che si possono far entrare nella postazione `desk`, come
/// `(numero, "numero · nome")`: mai la postazione stessa (l'elenco può
/// essere stato letto prima che l'interno diventasse postazione).
pub fn desk_login_options(
    users: Vec<crate::server::MemberOption>,
    desk: &str,
) -> Vec<(String, String)> {
    users
        .into_iter()
        .filter(|user| user.number != desk)
        .map(|user| {
            let text = if user.display_name.is_empty() {
                user.number.clone()
            } else {
                format!("{} · {}", user.number, user.display_name)
            };
            (user.number, text)
        })
        .collect()
}

/// "dopo 15 secondi" o "insieme ai telefoni".
pub fn mobile_mode_label(delay: Option<u8>) -> String {
    match delay {
        Some(seconds) => format!("dopo {seconds} secondi"),
        None => "insieme ai telefoni".to_string(),
    }
}

/// Testo dell'avviso del cellulare che non squilla (Review Focus 2), con la
/// causa indicata dal server; `None` se il cellulare squilla (o non c'è).
pub fn mobile_warning(devices: &ExtensionDevices) -> Option<String> {
    let number = devices
        .mobile_number
        .as_ref()
        .filter(|_| devices.mobile_unreachable)?;
    Some(if devices.mobile_internal {
        format!(
            "Il cellulare {number} non squilla: è il numero di un interno, di una coda o di un codice di servizio. Indica un numero esterno."
        )
    } else {
        match &devices.class_of_service {
            Some(class) => format!(
                "Il cellulare {number} non squilla: nessuna rotta in uscita permessa dalla classe {class} raggiunge questo numero. Scegli un'altra classe o aggiungi una rotta alla classe."
            ),
            None => format!(
                "Il cellulare {number} non squilla: nessuna rotta in uscita utilizzabile raggiunge questo numero. Controlla le rotte in uscita e i loro trunk."
            ),
        }
    })
}

/// Avviso del cellulare che non squilla, se serve.
#[component]
fn MobileWarning(current: Signal<ExtensionDevices>) -> impl IntoView {
    move || {
        mobile_warning(&current.get()).map(|text| {
            view! {
                <div data-name="MobileWarning">
                    <Alert class="border-amber-500/60 text-amber-800 dark:text-amber-300" attr:role="alert">
                        <AlertDescription>{text}</AlertDescription>
                    </Alert>
                </div>
            }
        })
    }
}

/// Errore del server accanto a un `SelectField` (che lo riceve solo una
/// volta, al rendering).
fn select_error(error: Signal<Option<ManageError>>, field: &'static str) -> impl IntoView {
    move || {
        field_error(error.get(), field).map(|message| view! { <FieldError>{message}</FieldError> })
    }
}

/// Campi della sezione "Dispositivi e reperibilità", nello stesso modulo
/// dei dati dell'interno: classe, telefoni, cellulare (squilla insieme ai
/// telefoni), postazione condivisa. Per una postazione telefoni e cellulare
/// non si scelgono: viaggiano nascosti con i soli valori ammessi (un
/// telefono, nessun cellulare).
#[component]
fn DevicesCard(
    devices: ExtensionDevices,
    classes: Vec<String>,
    current: Signal<ExtensionDevices>,
    error: Signal<Option<ManageError>>,
    /// Telefono nel browser acceso.
    webrtc: bool,
    /// L'interno può avere il telefono nel browser ([`web_allowed`]).
    web_allowed: bool,
) -> impl IntoView {
    let selected_class = devices.class_of_service.clone().unwrap_or_default();
    let mut class_options = vec![(String::new(), "Nessuna: tutte le rotte".to_string())];
    class_options.extend(classes.iter().map(|class| (class.clone(), class.clone())));
    // Una classe assegnata resta fra le scelte anche se l'elenco non la
    // contiene (non letto).
    if !selected_class.is_empty() && !classes.contains(&selected_class) {
        class_options.push((selected_class.clone(), selected_class.clone()));
    }
    let desk = RwSignal::new(devices.hot_desk);
    let device_options: Vec<(String, String)> = (1..=5u8)
        .map(|count| {
            let text = if count == 1 {
                "1 telefono".to_string()
            } else {
                format!("{count} telefoni")
            };
            (count.to_string(), text)
        })
        .collect();
    // I campi restano montati (quello che si scrive non si perde quando si
    // cambia idea): quelli che non valgono stanno in un `fieldset`
    // disattivato e nascosto, e un controllo disattivato non viaggia con il
    // modulo. Per una postazione viaggiano solo i valori fissi.
    let phones = view! {
        <fieldset
            data-name="DeskDevices"
            class=move || if desk.get() { "contents" } else { "hidden" }
            disabled=move || !desk.get()
        >
            {DESK_DEVICES
                .iter()
                .map(|(name, value)| view! { <input type="hidden" name=*name value=*value /> })
                .collect_view()}
            <p data-name="DeskDevicesNote" class="text-sm text-muted-foreground md:col-span-2">
                "Una postazione ha un solo telefono e nessun cellulare."
            </p>
        </fieldset>
        <fieldset
            data-name="PhoneDevices"
            class=move || if desk.get() { "hidden" } else { "contents" }
            disabled=move || desk.get()
        >
            <div class="flex flex-col gap-2">
                <SelectField
                    name="max_devices"
                    label="Telefoni"
                    options=device_options
                    selected=devices.max_devices.to_string()
                    hint=DEVICES_HINT
                />
                {select_error(error, "max_devices")}
            </div>
            <TextField
                name="mobile_number"
                label="Cellulare"
                value=devices.mobile_number.clone().unwrap_or_default()
                pattern="[0-9*#+]{1,40}"
                maxlength=40
                hint=MOBILE_HINT
                input_type=InputType::Tel
                error=error
            />
            <p class="text-sm text-muted-foreground">
                "Il cellulare squilla insieme ai telefoni. Per farlo squillare dopo, usa il follow-me qui sotto."
            </p>
            <input type="hidden" name="mobile_mode" value=MOBILE_TOGETHER />
            <input type="hidden" name="mobile_delay" value="" />
        </fieldset>
    };
    view! {
        <div data-name="DevicesCard">
            <SectionCard
                title="Dispositivi e reperibilità"
                description="Telefoni, cellulare, classe di servizio e postazione condivisa. Si salvano con «Salva», insieme ai dati."
            >
                <div class="flex flex-col gap-4">
                    <MobileWarning current=current />
                    <div class=FORM_GRID>
                        <div class="flex flex-col gap-2">
                            <SelectField
                                name="class_of_service"
                                label="Classe di servizio"
                                options=class_options
                                selected=selected_class
                                hint=CLASS_HINT
                            />
                            {select_error(error, "class_of_service")}
                        </div>
                        {phones}
                        <div class="flex flex-col gap-2 md:col-span-2">
                            <CheckField
                                name="hot_desk"
                                label="Postazione condivisa"
                                description=HOT_DESK_DESCRIPTION
                                checked=devices.hot_desk
                                bind=desk
                            />
                            {select_error(error, "hot_desk")}
                        </div>
                        <div class="flex flex-col gap-2 md:col-span-2">
                            <CheckField
                                name="can_record_sounds"
                                label=CAN_RECORD_LABEL
                                description=CAN_RECORD_DESCRIPTION
                                checked=devices.can_record_sounds
                            />
                            {select_error(error, "can_record_sounds")}
                        </div>
                        <div class="flex flex-col gap-2 md:col-span-2">
                            <WebRtcField checked=webrtc allowed=web_allowed />
                            {select_error(error, "webrtc")}
                        </div>
                    </div>
                </div>
            </SectionCard>
        </div>
    }
    .into_any()
}

/// Etichetta dello `Switch` del telefono nel browser (spec 12 §8.4).
pub const WEBRTC_LABEL: &str = "Telefono nel browser";
/// Descrizione dello `Switch` del telefono nel browser (spec 12 §8.4).
pub const WEBRTC_DESCRIPTION: &str = "L'utente collegato a questo interno può telefonare dal browser, dalla pagina «Il mio telefono». Squilla insieme ai telefoni dell'interno.";

/// L'interno può avere il telefono nel browser (spec 12 §8.2): numero di
/// sole cifre e non postazione condivisa. Stessa regola di `web_allowed` del
/// dominio, che il server applica.
pub fn web_allowed(number: &str, hot_desk: bool) -> bool {
    !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit()) && !hot_desk
}

/// `Switch` «Telefono nel browser» nel modulo dell'interno. Per una
/// postazione o un numero con lettere è disattivato con il `Tooltip` del
/// motivo e il campo non viaggia: il valore salvato resta com'è.
#[component]
fn WebRtcField(checked: bool, allowed: bool) -> impl IntoView {
    if allowed {
        return view! {
            <div data-name="WebRtcField" class="contents">
                <CheckField
                    name="webrtc"
                    label=WEBRTC_LABEL
                    description=WEBRTC_DESCRIPTION
                    checked=checked
                />
            </div>
        }
        .into_any();
    }
    let id = "field-webrtc";
    view! {
        <div data-name="WebRtcField" class="contents">
            <Field variant=FieldVariant::Horizontal class="items-start gap-3">
                <Tooltip attr:data-name="WebRtcNotAllowed" class="my-0 pt-0.5">
                    <Switch id=id checked=checked aria_label=WEBRTC_LABEL attr:disabled=true />
                    <TooltipContent>{INVALID_WEBRTC}</TooltipContent>
                </Tooltip>
                <FieldContent>
                    <FieldLabel html_for=id>{WEBRTC_LABEL}</FieldLabel>
                    <FieldDescription class="text-xs">{WEBRTC_DESCRIPTION}</FieldDescription>
                </FieldContent>
            </Field>
        </div>
    }
    .into_any()
}

/// «Reti ammesse» dell'interno: una rete per riga, nello stesso modulo.
/// Vuoto: l'interno si registra da qualsiasi indirizzo.
#[component]
fn AllowedNetworksCard(networks: Vec<String>, error: Signal<Option<ManageError>>) -> impl IntoView {
    let saved = if networks.is_empty() {
        "nessuna (qualsiasi indirizzo)".to_string()
    } else {
        networks.join(", ")
    };
    let value = RwSignal::new(networks.join("\n"));
    // Il testo si riempie nel browser (un `textarea` non ha il valore nel
    // codice del server): fino all'idratazione il campo non ha nome e non
    // viaggia con il modulo, così un salvataggio senza JavaScript lascia le
    // reti salvate invece di svuotarle.
    let hydrated = use_hydrated();
    view! {
        <div data-name="AllowedNetworksCard">
            <SectionCard
                title="Reti ammesse"
                description="Da quali reti questo interno può registrarsi e chiamare. Si salvano con «Salva», insieme ai dati."
            >
                <Field class="gap-2">
                    <FieldLabel html_for="field-allowed_networks">
                        "Reti ammesse "
                        <span class="font-normal text-muted-foreground">"(facoltativo)"</span>
                    </FieldLabel>
                    <Textarea
                        id="field-allowed_networks"
                        rows=3u32
                        placeholder="192.168.1.0/24"
                        bind_value=value
                        attr:name=move || hydrated.get().then_some("allowed_networks")
                    />
                    <input type="hidden" value="true" name=move || hydrated.get().then_some("allowed_networks_set") />
                    <FieldDescription class="text-xs">{ALLOWED_NETWORKS_HINT}</FieldDescription>
                    <p data-name="AllowedNetworksSaved" class="text-xs text-muted-foreground">
                        "Salvate: "
                        <span class="font-mono">{saved}</span>
                    </p>
                    {select_error(error, "allowed_networks")}
                </Field>
            </SectionCard>
        </div>
    }
    .into_any()
}

/// Sotto il campo delle reti ammesse.
pub const ALLOWED_NETWORKS_HINT: &str = "Una rete per riga, come indirizzo IP o CIDR (per esempio 192.168.1.0/24), al massimo 20. Lasciato vuoto, l'interno si registra da qualsiasi indirizzo; con una lista, i telefoni fuori dalle reti ricevono un rifiuto anche con la password giusta.";

/// Dispositivi e reperibilità in sola lettura (senza `Scrittura`).
#[component]
fn DevicesReadCard(devices: ExtensionDevices, current: Signal<ExtensionDevices>) -> impl IntoView {
    let mobile = match &devices.mobile_number {
        Some(number) => view! {
            <span class="font-mono">{number.clone()}</span>
            <span class="block text-xs text-muted-foreground">{mobile_mode_label(devices.mobile_delay)}</span>
        }
        .into_any(),
        None => view! { <span class="text-muted-foreground">"Nessuno"</span> }.into_any(),
    };
    let phones = if devices.max_devices == 1 {
        "1 telefono".to_string()
    } else {
        format!("{} telefoni", devices.max_devices)
    };
    let allowed = if devices.allowed_networks.is_empty() {
        "Qualsiasi indirizzo".to_string()
    } else {
        devices.allowed_networks.join(", ")
    };
    view! {
        <SectionCard title="Dispositivi e reperibilità">
            <div class="flex flex-col gap-3">
                <MobileWarning current=current />
                <dl class="grid gap-3 sm:grid-cols-2 xl:grid-cols-4">
                    <DetailItem label="Classe di servizio">
                        {devices.class_of_service.clone().unwrap_or_else(|| "Nessuna: tutte le rotte".to_string())}
                    </DetailItem>
                    <DetailItem label="Telefoni">{phones}</DetailItem>
                    <DetailItem label="Cellulare">{mobile}</DetailItem>
                    <DetailItem label="Postazione condivisa">{if devices.hot_desk { "Sì" } else { "No" }}</DetailItem>
                    <DetailItem label=CAN_RECORD_LABEL>{if devices.can_record_sounds { "Sì" } else { "No" }}</DetailItem>
                    <DetailItem label="Reti ammesse">{allowed}</DetailItem>
                </dl>
            </div>
        </SectionCard>
    }
    .into_any()
}

/// Dove si trova l'interno (la postazione in cui è entrato), se è entrato.
#[component]
fn DeskLocation(current: Signal<ExtensionDevices>, tenant: String) -> impl IntoView {
    let link = current_permissions().extensions >= AccessLevel::Lettura;
    move || {
        current.get().located_at.map(|desk| {
            let href = format!("/{tenant}/admin/extensions/{desk}");
            let desk_view = if link {
                view! {
                    <a class="font-mono underline underline-offset-4" href=href rel="external">{desk.clone()}</a>
                }
                .into_any()
            } else {
                view! { <span class="font-mono">{desk.clone()}</span> }.into_any()
            };
            view! {
                <p data-name="DeskLocation" class="text-sm">
                    "Nella postazione "
                    {desk_view}
                </p>
            }
        })
    }
}

/// PIN di accesso alle postazioni: se è impostato (mai il valore), dove si
/// trova l'interno e, con `Scrittura`, "Imposta PIN" (o "Cambia PIN") e
/// "Togli PIN". Il campo del PIN è sempre vuoto e si svuota dopo il
/// salvataggio.
#[component]
fn PinCard(
    number: String,
    tenant: String,
    can_write: bool,
    current: Signal<ExtensionDevices>,
    status: Polled<Option<ExtensionDetail>>,
) -> impl IntoView {
    let has_pin = Signal::derive(move || current.get().has_pin);
    let badge = move || {
        if has_pin.get() {
            view! { <Badge variant=BadgeVariant::Default class="font-medium">"PIN impostato"</Badge> }
                .into_any()
        } else {
            view! { <Badge variant=BadgeVariant::Muted class="font-medium">"Nessun PIN"</Badge> }
                .into_any()
        }
    };
    let commands = can_write.then(|| {
        view! { <PinCommands number=number.clone() tenant=tenant.clone() has_pin=has_pin status=status /> }
    });
    view! {
        <div data-name="PinCard">
            <SectionCard
                title="Accesso alle postazioni"
                description=PIN_INTRO
            >
                <div class="flex flex-col gap-3">
                    <div class="flex flex-wrap items-center gap-3">
                        {badge}
                        <DeskLocation current=current tenant=tenant.clone() />
                    </div>
                    {commands}
                </div>
            </SectionCard>
        </div>
    }
    .into_any()
}

/// Comandi del PIN.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PinCommand {
    Set,
    Clear,
}

/// Comandi della postazione.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DeskCommand {
    Login,
    Logout,
}

/// Modulo del PIN e "Togli PIN" (con `Scrittura`).
#[component]
fn PinCommands(
    number: String,
    tenant: String,
    has_pin: Signal<bool>,
    status: Polled<Option<ExtensionDetail>>,
) -> impl IntoView {
    let set = ServerAction::<ExtensionSetPin>::new();
    let clear = ServerAction::<ExtensionClearPin>::new();
    let hydrated = use_hydrated();
    let form = NodeRef::<leptos::html::Form>::new();
    // Ultimo comando inviato (dal clic sul suo pulsante): l'avviso (e il
    // toast) è il suo, derivato dall'esito dell'azione.
    let last = RwSignal::new(PinCommand::Set);
    Effect::new(move |_| {
        if matches!(set.value().get(), Some(Ok(()))) {
            // Il PIN non resta nel campo.
            if let Some(form) = form.get() {
                form.reset();
            }
            status.resource.refetch();
        }
    });
    Effect::new(move |_| {
        if matches!(clear.value().get(), Some(Ok(()))) {
            status.resource.refetch();
        }
    });
    let done = move || match last.get() {
        PinCommand::Set => (!set.pending().get() && matches!(set.value().get(), Some(Ok(()))))
            .then_some("PIN impostato."),
        PinCommand::Clear => (!clear.pending().get()
            && matches!(clear.value().get(), Some(Ok(()))))
        .then_some("PIN tolto."),
    };
    let set_error = Signal::derive(move || set.value().get().and_then(Result::err));
    let clear_error = move || clear.value().get().and_then(Result::err);
    let busy = move || !hydrated.get() || set.pending().get() || clear.pending().get();
    let (clear_tenant, clear_number) = (tenant.clone(), number.clone());
    let alert_tenant = tenant.clone();
    view! {
        <div class="flex flex-col gap-3">
            {move || done().map(|message| view! { <SuccessNotice message=message /> })}
            <ActionForm action=set node_ref=form>
                <input type="hidden" name="tenant" value=tenant.clone() />
                <input type="hidden" name="number" value=number.clone() />
                <div class="flex flex-col gap-2">
                    <TextField
                        name="pin"
                        label="Nuovo PIN"
                        required=true
                        input_type=InputType::Password
                        autocomplete="new-password"
                        pattern="[0-9]{4,8}"
                        maxlength=8
                        hint=PIN_HINT
                        error=set_error
                    />
                    <Button
                        size=ButtonSize::Sm
                        class="w-fit"
                        attr:r#type="submit"
                        attr:disabled=busy
                        on:click=move |_| last.set(PinCommand::Set)
                    >
                        {move || if has_pin.get() { "Cambia PIN" } else { "Imposta PIN" }}
                    </Button>
                </div>
            </ActionForm>
            {move || {
                has_pin
                    .get()
                    .then(|| {
                        let (tenant, number) = (clear_tenant.clone(), clear_number.clone());
                        view! {
                            <ActionForm action=clear>
                                <input type="hidden" name="tenant" value=tenant />
                                <input type="hidden" name="number" value=number />
                                <Button
                                    variant=ButtonVariant::Outline
                                    size=ButtonSize::Sm
                                    class="w-fit"
                                    attr:r#type="submit"
                                    attr:disabled=busy
                                    on:click=move |_| last.set(PinCommand::Clear)
                                >
                                    "Togli PIN"
                                </Button>
                            </ActionForm>
                        }
                    })
            }}
            {move || {
                general_error(set_error.get(), &["pin"])
                    .or_else(clear_error)
                    .map(|error| view! { <ErrorAlert error=error tenant=alert_tenant.clone() /> })
            }}
        </div>
    }
    .into_any()
}

/// Postazione condivisa: chi la occupa (aggiornato periodicamente) e, con
/// `Scrittura`, "Fai entrare" un interno e "Libera postazione", con l'esito
/// in un toast. Con Asterisk giù l'errore lo dice.
#[component]
fn DeskCard(
    desk: String,
    tenant: String,
    can_write: bool,
    /// Interni che possono entrare.
    users: Vec<crate::server::MemberOption>,
    current: Signal<ExtensionDevices>,
    status: Polled<Option<ExtensionDetail>>,
) -> impl IntoView {
    let occupied = Signal::derive(move || current.get().occupant.is_some());
    let link = current_permissions().extensions >= AccessLevel::Lettura;
    let occupant_tenant = tenant.clone();
    let occupant = move || {
        let devices = current.get();
        match devices.occupant {
            Some(number) => {
                let href = format!("/{occupant_tenant}/admin/extensions/{number}");
                let number_view = if link {
                    view! {
                        <a class="font-mono underline underline-offset-4" href=href rel="external">{number.clone()}</a>
                    }
                    .into_any()
                } else {
                    view! { <span class="font-mono">{number.clone()}</span> }.into_any()
                };
                view! {
                    <Badge variant=BadgeVariant::Default class="font-medium">"Occupata"</Badge>
                    <p data-name="DeskOccupant" class="text-sm">
                        "Occupata da "
                        {number_view}
                        {devices.occupant_name.map(|name| view! { <span class="text-muted-foreground">{format!(" · {name}")}</span> })}
                    </p>
                }
                .into_any()
            }
            None => view! {
                <Badge variant=BadgeVariant::Muted class="font-medium">"Libera"</Badge>
                <p class="text-sm text-muted-foreground">"Nessuno è entrato in questa postazione."</p>
            }
            .into_any(),
        }
    };
    let commands = can_write.then(|| {
        view! { <DeskCommands desk=desk.clone() tenant=tenant.clone() users=users occupied=occupied status=status /> }
    });
    view! {
        <div data-name="DeskCard">
            <SectionCard
                title="Postazione condivisa"
                description="Chi è dentro la postazione: le sue chiamate squillano qui e quelle fatte da qui escono come sue. Si aggiorna da solo."
            >
                <div class="flex flex-col gap-3">
                    <div class="flex flex-wrap items-center gap-2">{occupant}</div>
                    {commands}
                </div>
            </SectionCard>
        </div>
    }
    .into_any()
}

/// "Fai entrare" e "Libera postazione" (con `Scrittura`).
#[component]
fn DeskCommands(
    desk: String,
    tenant: String,
    users: Vec<crate::server::MemberOption>,
    occupied: Signal<bool>,
    status: Polled<Option<ExtensionDetail>>,
) -> impl IntoView {
    let login = ServerAction::<DeskLogin>::new();
    let logout = ServerAction::<DeskLogout>::new();
    let hydrated = use_hydrated();
    let last = RwSignal::new(DeskCommand::Login);
    let entering: StoredValue<Option<String>> = StoredValue::new(None);
    Effect::new(move |_| {
        if let Some(input) = login.input().get() {
            entering.set_value(Some(input.user));
        }
    });
    Effect::new(move |_| {
        if matches!(login.value().get(), Some(Ok(()))) {
            status.resource.refetch();
        }
    });
    Effect::new(move |_| {
        if matches!(logout.value().get(), Some(Ok(()))) {
            status.resource.refetch();
        }
    });
    // L'avviso (e il toast) dell'ultimo comando, derivato dal suo esito.
    let done_desk = desk.clone();
    let done = move || match last.get() {
        DeskCommand::Login => {
            (!login.pending().get() && matches!(login.value().get(), Some(Ok(())))).then(|| {
                let user = entering.get_value().unwrap_or_default();
                format!("Interno {user} entrato nella postazione {done_desk}.")
            })
        }
        DeskCommand::Logout => (!logout.pending().get()
            && matches!(logout.value().get(), Some(Ok(()))))
        .then(|| format!("Postazione {done_desk} liberata.")),
    };
    let login_error = Signal::derive(move || login.value().get().and_then(Result::err));
    let logout_error = move || logout.value().get().and_then(Result::err);
    let busy = move || !hydrated.get() || login.pending().get() || logout.pending().get();
    let options = desk_login_options(users, &desk);
    let first = options
        .first()
        .map(|(number, _)| number.clone())
        .unwrap_or_default();
    let has_users = !options.is_empty();
    let (logout_tenant, logout_desk) = (tenant.clone(), desk.clone());
    let alert_tenant = tenant.clone();
    view! {
        <div class="flex flex-col gap-3">
            {move || done().map(|message| view! { <SuccessNotice message=message /> })}
            {if has_users {
                view! {
                    <ActionForm action=login>
                        <input type="hidden" name="tenant" value=tenant.clone() />
                        <input type="hidden" name="desk" value=desk.clone() />
                        <div class="flex flex-col gap-2">
                            <SelectField
                                name="user"
                                label="Fai entrare"
                                options=options
                                selected=first
                                hint="L'interno entra senza PIN; chi era dentro esce."
                            />
                            {select_error(login_error, "user")}
                            <Button
                                size=ButtonSize::Sm
                                class="w-fit"
                                attr:r#type="submit"
                                attr:disabled=busy
                                on:click=move |_| last.set(DeskCommand::Login)
                            >
                                "Fai entrare"
                            </Button>
                        </div>
                    </ActionForm>
                }
                    .into_any()
            } else {
                view! {
                    <p class="text-sm text-muted-foreground">{NOBODY_MAY_ENTER}</p>
                }
                    .into_any()
            }}
            {move || {
                occupied
                    .get()
                    .then(|| {
                        let (tenant, desk) = (logout_tenant.clone(), logout_desk.clone());
                        view! {
                            <ActionForm action=logout>
                                <input type="hidden" name="tenant" value=tenant />
                                <input type="hidden" name="desk" value=desk />
                                <Button
                                    variant=ButtonVariant::Outline
                                    size=ButtonSize::Sm
                                    class="w-fit"
                                    attr:r#type="submit"
                                    attr:disabled=busy
                                    on:click=move |_| last.set(DeskCommand::Logout)
                                >
                                    "Libera postazione"
                                </Button>
                            </ActionForm>
                        }
                    })
            }}
            {move || {
                general_error(login_error.get(), &["user"])
                    .or_else(logout_error)
                    .map(|error| view! { <ErrorAlert error=error tenant=alert_tenant.clone() /> })
            }}
        </div>
    }
    .into_any()
}
