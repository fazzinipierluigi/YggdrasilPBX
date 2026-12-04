//! Pagine dei telefoni del tenant (`/{t}/admin/phones`, Fase 3, pezzo 1).
//! - **Elenco** con tre schede: «Telefoni» (`Phones: Elenco`),
//!   «Sconosciuti» e «Impostazioni» (`Phones: Lettura`).
//! - **Nuovo telefono** (`Scrittura`), anche precompilato dalla scheda
//!   Sconosciuti (`?mac=…&vendor=…&model=…`).
//! - **Pagina del telefono** (`Lettura`): avvisi, anteprima mascherata,
//!   «Come collegarlo» con l'URL mascherato, modifica ed eliminazione con
//!   `Scrittura`.
//!
//! La password SIP e il token non arrivano mai nell'HTML di queste pagine,
//! salvo l'URL con il token nella scheda Impostazioni per chi ha
//! `Scrittura`. Dopo un'azione riuscita la pagina si ricarica con l'avviso
//! e il toast dell'esito (`?scheda=…&esito=…`).

use crate::components::ui::alert::{Alert, AlertDescription};
use crate::components::ui::alert_dialog::{
    AlertDialog, AlertDialogBody, AlertDialogClose, AlertDialogContent, AlertDialogDescription,
    AlertDialogFooter, AlertDialogHeader, AlertDialogTitle, AlertDialogTrigger,
};
use crate::components::ui::badge::{Badge, BadgeVariant};
use crate::components::ui::button::{Button, ButtonSize, ButtonVariant};
use crate::components::ui::dialog::use_dialog_trigger_id;
use crate::components::ui::field::{Field, FieldDescription, FieldError, FieldLabel};
use crate::components::ui::input::InputType;
use crate::components::ui::tabs::{Tabs, TabsContent, TabsList, TabsTrigger, TabsVariant};
use crate::components::ui::textarea::Textarea;
use crate::pages::dashboard::format_restart;
use crate::pages::extensions::EDIT_LAYOUT;
use crate::pages::manage::{
    CellFn, CheckField, CopyField, DeleteCard, DetailItem, EditPageHeader, EmptyState, ErrorAlert,
    FORM_GRID, GridColumn, ListGrid, Loading, NewButton, NoScriptNotice, ReadOnlyField,
    RowEditButton, RowFn, SectionCard, SelectField, SuccessNotice, TextField, encode_query,
    field_error, general_error, link_button_class, use_hydrated,
};
use crate::pages::{PageHeader, TenantShell, path_param};
use crate::phones::{
    COPY, DESK_MARK, EXTENSION_LABEL, HOW_TO_CONNECT, LABEL_LABEL, LANGUAGE_LABEL, LANGUAGES,
    LAST_FETCH_LABEL, LAST_REFUSED_LABEL, MAC_LABEL, MODEL_LABEL, NETWORKS_LABEL, NEVER,
    NO_EXTENSION, NO_PHONES, NO_UNKNOWN, NOT_CONFIGURED, PAGE_TITLE, PREVIEW_LABEL,
    PREVIOUS_UNTIL_LABEL, RESYNC_LABEL, ROTATE_CONFIRM, ROTATE_IMMEDIATE, ROTATE_IMMEDIATE_WARNING,
    SCHEMES, SIP_HOST_LABEL, TAB_PHONES, TAB_SETTINGS, TAB_UNKNOWN, TRANSPORT_LABEL, TRANSPORTS,
    URL_LABEL, VENDOR_LABEL, VENDORS, format_mac, label_of, models_of, parse_mac, warning_label,
};
use crate::server::{
    AccessLevel, ExtensionSlot, ManageError, PhoneCreate, PhoneDelete, PhoneDetailView,
    PhoneFormOptions, PhoneRow, PhoneUnknownDelete, PhoneUpdate, PhonesView, ProvisioningRotate,
    ProvisioningSettingsSave, ProvisioningSettingsView, UnknownPhoneRow, current_permissions,
    extension_phones, phone_choices, phone_connect_url, phone_get, phones_list, phones_unknown,
    provisioning_settings,
};
use icons::Smartphone;
use leptos::form::ActionForm;
use leptos::prelude::*;
use leptos_router::hooks::use_query_map;
use std::sync::Arc;

/// Campi del modulo del telefono.
const FIELDS: &[&str] = &["mac", "vendor", "model", "extension", "transport", "label"];

/// Campi del modulo delle impostazioni.
const SETTINGS_FIELDS: &[&str] = &["sip_host", "resync_min", "language", "networks"];

/// Id del modulo del telefono (il «Salva» dell'intestazione lo invia).
const FORM: &str = "phone-form";

/// Le schede della pagina: valore dell'URL ed etichetta.
pub const TABS: [(&str, &str); 3] = [
    ("telefoni", TAB_PHONES),
    ("sconosciuti", TAB_UNKNOWN),
    ("impostazioni", TAB_SETTINGS),
];

/// Avviso dell'esito dall'URL (`?esito=…`): solo valori noti, testo fisso.
pub fn phones_notice(outcome: Option<String>) -> Option<&'static str> {
    let text = match outcome.as_deref()? {
        "eliminato" => crate::phones::PHONE_DELETED,
        "sconosciuto_tolto" => crate::phones::UNKNOWN_DELETED,
        "impostazioni_salvate" => crate::phones::SETTINGS_SAVED,
        "url_nuovo" => crate::phones::URL_ROTATED,
        _ => return None,
    };
    Some(text)
}

/// La scheda dall'URL (`?scheda=…`), fra quelle visibili; la prima se manca.
pub fn tab_of(value: Option<String>, with_read: bool) -> &'static str {
    value
        .and_then(|value| {
            TABS.iter()
                .find(|(tab, _)| *tab == value && (with_read || *tab == "telefoni"))
                .map(|(tab, _)| *tab)
        })
        .unwrap_or(TABS[0].0)
}

/// «Yealink T54W».
pub fn model_label(vendor: &str, model: &str) -> String {
    format!("{} {model}", label_of(&VENDORS, vendor))
}

/// Ultimo scaricamento in una riga: «4 dicembre 2026, 10:12 UTC · 192.0.2.7
/// · HTTPS», o «Mai».
pub fn last_fetch_label(row: &PhoneRow) -> String {
    let Some(at) = row.last_fetch_unix else {
        return NEVER.to_string();
    };
    let mut parts = vec![format_restart(at)];
    if let Some(ip) = &row.last_fetch_ip {
        parts.push(ip.clone());
    }
    if let Some(scheme) = &row.last_fetch_scheme {
        parts.push(label_of(&SCHEMES, scheme));
    }
    parts.join(" · ")
}

/// Testo di un interno nel select: «201 · Mario Rossi (1/2)», con la
/// postazione indicata.
pub fn slot_label(slot: &ExtensionSlot) -> String {
    let mut text = format!(
        "{} · {} ({}/{})",
        slot.number, slot.display_name, slot.used, slot.max
    );
    if slot.desk {
        text.push_str(" · ");
        text.push_str(DESK_MARK);
    }
    text
}

/// Stato del provisioning spento: l'avviso.
#[component]
fn NotConfigured() -> impl IntoView {
    view! {
        <Alert class="border-amber-500/60 text-amber-800 dark:text-amber-300" attr:role="status">
            <AlertDescription>{NOT_CONFIGURED}</AlertDescription>
        </Alert>
    }
}

// ----------------------------------------------------------- elenco ----

/// Pagina «Telefoni» (`Phones: Elenco`).
#[component]
pub fn PhonesPage() -> impl IntoView {
    let tenant = path_param("tenant");
    let level = current_permissions().phones;
    let with_read = level >= AccessLevel::Lettura;
    let can_write = level >= AccessLevel::Scrittura;
    let query = use_query_map().read_untracked();
    let notice = phones_notice(query.get("esito"));
    let tab = tab_of(query.get("scheda"), with_read);
    let phones = {
        let tenant = tenant.clone();
        Resource::new(|| (), move |_| phones_list(tenant.clone()))
    };
    let unknown = with_read.then(|| {
        let tenant = tenant.clone();
        Resource::new(|| (), move |_| phones_unknown(tenant.clone()))
    });
    let settings = with_read.then(|| {
        let tenant = tenant.clone();
        Resource::new(|| (), move |_| provisioning_settings(tenant.clone()))
    });
    let actions = can_write.then(|| {
        view! { <NewButton href=format!("/{tenant}/admin/phones/new") label="Nuovo telefono" /> }
            .into_any()
    });
    view! {
        <TenantShell>
            <div class="flex flex-col gap-3">
                <PageHeader
                    title=PAGE_TITLE
                    description="I telefoni fisici del centralino: ognuno scarica la sua configurazione dall'URL del provisioning."
                    actions=actions
                />
                {notice.map(|message| view! { <SuccessNotice message=message /> })}
                <NoScriptNotice />
                <Suspense fallback=Loading>
                    {move || {
                        let tenant = tenant.clone();
                        Suspend::new(async move {
                            let phones = phones.await;
                            let unknown = match unknown {
                                Some(unknown) => Some(unknown.await),
                                None => None,
                            };
                            let settings = match settings {
                                Some(settings) => Some(settings.await),
                                None => None,
                            };
                            view! {
                                <PhonesTabs
                                    tab=tab
                                    tenant=tenant
                                    phones=phones
                                    unknown=unknown
                                    settings=settings
                                    can_write=can_write
                                />
                            }
                        })
                    }}
                </Suspense>
            </div>
        </TenantShell>
    }
    .into_any()
}

/// Le schede, ognuna con i suoi dati o con l'errore di lettura. Senza
/// `Lettura` solo i telefoni, senza schede.
#[component]
pub fn PhonesTabs(
    tab: &'static str,
    tenant: String,
    phones: Result<PhonesView, ManageError>,
    unknown: Option<Result<Vec<UnknownPhoneRow>, ManageError>>,
    settings: Option<Result<ProvisioningSettingsView, ManageError>>,
    can_write: bool,
) -> impl IntoView {
    let phones_view = match phones {
        Ok(view) => {
            view! { <PhonesTab view=view tenant=tenant.clone() can_write=can_write /> }.into_any()
        }
        Err(error) => view! { <ErrorAlert error=error tenant=tenant.clone() /> }.into_any(),
    };
    let (Some(unknown), Some(settings)) = (unknown, settings) else {
        return phones_view;
    };
    let unknown = match unknown {
        Ok(rows) => {
            view! { <UnknownTab rows=rows tenant=tenant.clone() can_write=can_write /> }.into_any()
        }
        Err(error) => view! { <ErrorAlert error=error tenant=tenant.clone() /> }.into_any(),
    };
    let settings = match settings {
        Ok(view) => {
            view! { <SettingsTab view=view tenant=tenant.clone() can_write=can_write /> }.into_any()
        }
        Err(error) => view! { <ErrorAlert error=error tenant=tenant.clone() /> }.into_any(),
    };
    view! {
        <Tabs default_value=tab class="w-full gap-3">
            <TabsList variant=TabsVariant::Line class="w-full flex-wrap justify-start">
                {TABS
                    .iter()
                    .map(|(value, label)| view! { <TabsTrigger value=*value>{*label}</TabsTrigger> })
                    .collect_view()}
            </TabsList>
            <TabsContent value="telefoni" class="w-full">
                {phones_view}
            </TabsContent>
            <TabsContent value="sconosciuti" class="w-full">
                {unknown}
            </TabsContent>
            <TabsContent value="impostazioni" class="w-full">
                {settings}
            </TabsContent>
        </Tabs>
    }
    .into_any()
}

/// Colonne della griglia dei telefoni.
fn phone_columns() -> Vec<GridColumn> {
    vec![
        GridColumn::new("mac", MAC_LABEL, 170)
            .primary()
            .pinned()
            .class("font-mono"),
        GridColumn::new("model", MODEL_LABEL, 150),
        GridColumn::new("extension", EXTENSION_LABEL, 110).class("font-mono"),
        GridColumn::new("label", LABEL_LABEL, 180).grow().hideable(),
        GridColumn::new("fetch", LAST_FETCH_LABEL, 300)
            .grow()
            .hideable()
            .class("text-muted-foreground"),
    ]
}

/// Cella di una riga dei telefoni; l'interno è un collegamento con
/// `Extensions: Lettura`.
fn phone_cell(tenant: String) -> CellFn<PhoneRow> {
    let link = current_permissions().extensions >= AccessLevel::Lettura;
    Arc::new(move |row: &PhoneRow, column: &'static str| match column {
        "mac" => format_mac(&row.mac).into_any(),
        "model" => model_label(&row.vendor, &row.model).into_any(),
        "extension" => match &row.extension {
            Some(number) if link => {
                let href = format!("/{tenant}/admin/extensions/{number}");
                view! {
                    <a class="underline-offset-4 hover:underline" href=href rel="external">
                        {number.clone()}
                    </a>
                }
                .into_any()
            }
            Some(number) => number.clone().into_any(),
            None => view! { <span class="text-muted-foreground">"—"</span> }.into_any(),
        },
        "label" => row
            .label
            .clone()
            .unwrap_or_else(|| "—".to_string())
            .into_any(),
        _ => {
            let plain = row.last_fetch_scheme.as_deref() == Some("http");
            let text = last_fetch_label(row);
            if plain {
                view! { <span class="text-amber-700 dark:text-amber-400">{text}</span> }.into_any()
            } else {
                text.into_any()
            }
        }
    })
}

/// Scheda «Telefoni».
#[component]
fn PhonesTab(view: PhonesView, tenant: String, can_write: bool) -> impl IntoView {
    let enabled = view.enabled;
    let notice = (!enabled).then(|| view! { <NotConfigured /> });
    if view.rows.is_empty() {
        let action = can_write.then(|| {
            view! { <NewButton href=format!("/{tenant}/admin/phones/new") label="Nuovo telefono" /> }
                .into_any()
        });
        return view! {
            <div class="flex flex-col gap-3">
                {notice}
                <EmptyState
                    title="Nessun telefono"
                    description=NO_PHONES
                    icon=view! { <Smartphone /> }.into_any()
                    action=action
                />
            </div>
        }
        .into_any();
    }
    let can_open = current_permissions().phones >= AccessLevel::Lettura;
    let detail = {
        let tenant = tenant.clone();
        move |row: &PhoneRow| format!("/{tenant}/admin/phones/{}", format_mac(&row.mac))
    };
    let row_href = {
        let detail = detail.clone();
        Arc::new(move |row: &PhoneRow| can_open.then(|| detail(row)))
    };
    let actions: Option<RowFn<PhoneRow, AnyView>> = can_open.then(|| {
        Arc::new(move |row: &PhoneRow| view! { <RowEditButton href=detail(row) /> }.into_any())
            as RowFn<PhoneRow, AnyView>
    });
    let total = view.rows.len();
    view! {
        <div class="flex flex-col gap-3" data-name="PhonesTab">
            {notice}
            <span data-name="ListCount" class="text-sm text-muted-foreground">
                {if total == 1 { "1 telefono".to_string() } else { format!("{total} telefoni") }}
            </span>
            <ListGrid
                label=PAGE_TITLE
                columns=phone_columns()
                rows=Signal::stored(view.rows)
                row_key=Arc::new(|row: &PhoneRow| row.mac.clone())
                cell=phone_cell(tenant)
                row_href=row_href
                actions=actions.unwrap_or_else(|| Arc::new(|_: &PhoneRow| ().into_any()))
                empty=|| NO_PHONES
                unbounded=true
            />
        </div>
    }
    .into_any()
}

/// Indirizzo del modulo «Nuovo telefono» precompilato da uno sconosciuto.
pub fn add_href(tenant: &str, row: &UnknownPhoneRow) -> String {
    let mut href = format!(
        "/{tenant}/admin/phones/new?mac={}",
        encode_query(&format_mac(&row.mac))
    );
    if let Some(vendor) = &row.vendor_hint {
        href.push_str(&format!("&vendor={}", encode_query(vendor)));
    }
    if let Some(model) = &row.model_hint {
        href.push_str(&format!("&model={}", encode_query(model)));
    }
    href
}

/// Scheda «Sconosciuti»: chi ha chiesto una configurazione senza essere
/// nell'inventario; «Aggiungi» apre il modulo precompilato.
#[component]
fn UnknownTab(rows: Vec<UnknownPhoneRow>, tenant: String, can_write: bool) -> impl IntoView {
    let description = "Telefoni che negli ultimi 7 giorni hanno chiesto una configurazione senza essere nell'elenco. Produttore e modello sono dedotti dalla richiesta: un suggerimento, non una prova.";
    if rows.is_empty() {
        return view! {
            <div class="flex flex-col gap-3">
                <p class="text-sm text-muted-foreground">{description}</p>
                <EmptyState title="Nessun telefono sconosciuto" description=NO_UNKNOWN />
            </div>
        }
        .into_any();
    }
    let columns = vec![
        GridColumn::new("mac", MAC_LABEL, 170)
            .primary()
            .pinned()
            .class("font-mono"),
        GridColumn::new("model", MODEL_LABEL, 150),
        GridColumn::new("ip", crate::phones::IP_LABEL, 140).class("font-mono"),
        GridColumn::new("seen", "Prima e ultima richiesta", 210),
        GridColumn::new("count", crate::phones::COUNT_LABEL, 90),
        GridColumn::new("agent", crate::phones::USER_AGENT_LABEL, 140)
            .grow()
            .hideable()
            .class("text-muted-foreground"),
    ];
    let cell = Arc::new(|row: &UnknownPhoneRow, column: &'static str| match column {
        "mac" => format_mac(&row.mac).into_any(),
        "model" => match (&row.vendor_hint, &row.model_hint) {
            (Some(vendor), Some(model)) => model_label(vendor, model).into_any(),
            (Some(vendor), None) => label_of(&VENDORS, vendor).into_any(),
            _ => view! { <span class="text-muted-foreground">"—"</span> }.into_any(),
        },
        "ip" => row.ip.clone().into_any(),
        "agent" => row.user_agent.clone().into_any(),
        "seen" => {
            let first = row.first_seen_unix.map(format_restart).unwrap_or_default();
            let last = row.last_seen_unix.map(format_restart).unwrap_or_default();
            view! {
                <span class="flex flex-col text-xs leading-tight">
                    <span>{first}</span>
                    <span class="text-muted-foreground">{last}</span>
                </span>
            }
            .into_any()
        }
        _ => row.count.to_string().into_any(),
    });
    let actions = Arc::new(move |row: &UnknownPhoneRow| {
        if can_write {
            view! { <UnknownActions row=row.clone() tenant=tenant.clone() /> }.into_any()
        } else {
            ().into_any()
        }
    });
    view! {
        <div class="flex flex-col gap-3" data-name="UnknownTab">
            <p class="text-sm text-muted-foreground">{description}</p>
            <ListGrid
                label=TAB_UNKNOWN
                columns=columns
                rows=Signal::stored(rows)
                row_key=Arc::new(|row: &UnknownPhoneRow| row.mac.clone())
                cell=cell
                row_href=Arc::new(|_: &UnknownPhoneRow| None)
                actions=actions
                actions_width=190
                empty=|| NO_UNKNOWN
                unbounded=true
            />
        </div>
    }
    .into_any()
}

/// «Aggiungi» (modulo precompilato) e «Togli» di uno sconosciuto.
#[component]
fn UnknownActions(row: UnknownPhoneRow, tenant: String) -> impl IntoView {
    let remove = ServerAction::<PhoneUnknownDelete>::new();
    let pending = remove.pending();
    let hydrated = use_hydrated();
    let href = add_href(&tenant, &row);
    view! {
        <div class="flex items-center gap-2">
            <a data-name="AddUnknown" href=href rel="external" class=link_button_class(ButtonVariant::Default)>
                "Aggiungi"
            </a>
            <ActionForm action=remove>
                <input type="hidden" name="tenant" value=tenant />
                <input type="hidden" name="mac" value=row.mac.clone() />
                <Button
                    variant=ButtonVariant::Outline
                    size=ButtonSize::Sm
                    attr:r#type="submit"
                    attr:disabled=move || !hydrated.get() || pending.get()
                >
                    "Togli"
                </Button>
            </ActionForm>
        </div>
    }
    .into_any()
}

// ------------------------------------------------------ impostazioni ----

/// Scheda «Impostazioni»: URL (con «Copia» e la rotazione solo con
/// `Scrittura`), come collegare i telefoni, e le impostazioni.
#[component]
fn SettingsTab(view: ProvisioningSettingsView, tenant: String, can_write: bool) -> impl IntoView {
    let url = match (&view.url, view.enabled) {
        (Some(url), true) if !view.url_masked => {
            view! { <CopyField label=URL_LABEL id="prov-url" value=url.clone() /> }.into_any()
        }
        (Some(url), true) => view! {
            <CopyField label=URL_LABEL id="prov-url" value=url.clone() copy=false />
            <p class="text-xs text-muted-foreground">
                "Il token è nascosto: lo vede solo chi può modificare i telefoni."
            </p>
        }
        .into_any(),
        _ => view! { <NotConfigured /> }.into_any(),
    };
    let previous = view.previous_until_unix.map(|until| {
        view! {
            <p data-name="PreviousUntil" class="text-sm">
                {PREVIOUS_UNTIL_LABEL} " " {format_restart(until)} "."
            </p>
        }
    });
    let rotate =
        (can_write && view.enabled).then(|| view! { <RotateDialog tenant=tenant.clone() /> });
    let form = if can_write {
        view! { <SettingsForm view=view.clone() tenant=tenant.clone() /> }.into_any()
    } else {
        view! { <SettingsRead view=view.clone() /> }.into_any()
    };
    view! {
        <div class="flex flex-col gap-3" data-name="SettingsTab">
            <SectionCard title=URL_LABEL description=HOW_TO_CONNECT>
                <div class="flex flex-col gap-3">
                    {url}
                    {previous}
                    <div>{rotate}</div>
                </div>
            </SectionCard>
            {form}
        </div>
    }
    .into_any()
}

/// Rotazione dell'URL: dialogo con il periodo di grazia e l'opzione
/// immediata.
#[component]
fn RotateDialog(tenant: String) -> impl IntoView {
    let rotate = ServerAction::<ProvisioningRotate>::new();
    let pending = rotate.pending();
    let hydrated = use_hydrated();
    let error = Signal::derive(move || rotate.value().get().and_then(Result::err));
    let alert_tenant = tenant.clone();
    view! {
        <div class="flex flex-col gap-2">
            {move || error.get().map(|error| view! { <ErrorAlert error=error tenant=alert_tenant.clone() /> })}
            <AlertDialog>
                <AlertDialogTrigger variant=ButtonVariant::Outline size=ButtonSize::Sm>
                    {move || if pending.get() { "In corso…" } else { "Crea un URL nuovo…" }}
                </AlertDialogTrigger>
                <AlertDialogContent class="max-w-lg">
                    <AlertDialogBody>
                        <ActionForm action=rotate>
                            <input type="hidden" name="tenant" value=tenant.clone() />
                            <div class="flex flex-col gap-4">
                                <AlertDialogHeader>
                                    <AlertDialogTitle>"Creare un URL nuovo?"</AlertDialogTitle>
                                    <AlertDialogDescription>{ROTATE_CONFIRM}</AlertDialogDescription>
                                </AlertDialogHeader>
                                <CheckField
                                    name="immediate"
                                    label=ROTATE_IMMEDIATE
                                    description=ROTATE_IMMEDIATE_WARNING
                                    checked=false
                                />
                                <AlertDialogFooter>
                                    <AlertDialogClose>"Annulla"</AlertDialogClose>
                                    <Button
                                        attr:r#type="submit"
                                        attr:data-dialog-close=use_dialog_trigger_id()
                                        attr:disabled=move || !hydrated.get() || pending.get()
                                    >
                                        "Crea l'URL nuovo"
                                    </Button>
                                </AlertDialogFooter>
                            </div>
                        </ActionForm>
                    </AlertDialogBody>
                </AlertDialogContent>
            </AlertDialog>
        </div>
    }
    .into_any()
}

/// Impostazioni in sola lettura.
#[component]
fn SettingsRead(view: ProvisioningSettingsView) -> impl IntoView {
    let networks = if view.networks.is_empty() {
        "Tutte".to_string()
    } else {
        view.networks.join(", ")
    };
    view! {
        <SectionCard title="Impostazioni del provisioning">
            <dl class="grid gap-3 sm:grid-cols-2 xl:grid-cols-4">
                <DetailItem label=SIP_HOST_LABEL>
                    {if view.sip_host.is_empty() { "Quello della piattaforma".to_string() } else { view.sip_host.clone() }}
                </DetailItem>
                <DetailItem label=RESYNC_LABEL>{view.resync_min.to_string()}</DetailItem>
                <DetailItem label=LANGUAGE_LABEL>{label_of(&LANGUAGES, &view.language)}</DetailItem>
                <DetailItem label=NETWORKS_LABEL>
                    <span class="font-mono">{networks}</span>
                </DetailItem>
            </dl>
        </SectionCard>
    }
    .into_any()
}

/// Modulo delle impostazioni.
#[component]
fn SettingsForm(view: ProvisioningSettingsView, tenant: String) -> impl IntoView {
    let save = ServerAction::<ProvisioningSettingsSave>::new();
    let pending = save.pending();
    let hydrated = use_hydrated();
    let error = Signal::derive(move || save.value().get().and_then(Result::err));
    let alert_tenant = tenant.clone();
    let networks = RwSignal::new(view.networks.join("\n"));
    let languages: Vec<(String, String)> = LANGUAGES
        .iter()
        .map(|(value, label)| (value.to_string(), label.to_string()))
        .collect();
    view! {
        <SectionCard
            title="Impostazioni del provisioning"
            description="Valgono per tutti i telefoni del centralino, dal prossimo scaricamento."
        >
            <ActionForm action=save>
                <input type="hidden" name="tenant" value=tenant.clone() />
                <div class="flex flex-col gap-4">
                    {move || {
                        general_error(error.get(), SETTINGS_FIELDS)
                            .map(|error| view! { <ErrorAlert error=error tenant=alert_tenant.clone() /> })
                    }}
                    <div class=FORM_GRID>
                        <TextField
                            name="sip_host"
                            label=SIP_HOST_LABEL
                            value=view.sip_host.clone()
                            placeholder="pbx.example.it"
                            hint="Il nome o l'IP a cui i telefoni si registrano; vuoto: quello della piattaforma."
                            error=error
                        />
                        <TextField
                            name="resync_min"
                            label=RESYNC_LABEL
                            value=view.resync_min.to_string()
                            required=true
                            input_type=InputType::Number
                            min="15"
                            max="1440"
                            hint="Ogni quanti minuti i telefoni ricontrollano la configurazione, da 15 a 1440."
                            error=error
                        />
                        <SelectField
                            name="language"
                            label=LANGUAGE_LABEL
                            options=languages
                            selected=view.language.clone()
                            error=field_error(error.get_untracked(), "language")
                        />
                        <Field class="gap-2">
                            <FieldLabel html_for="field-networks">
                                {NETWORKS_LABEL}
                                " "
                                <span class="font-normal text-muted-foreground">"(facoltativo)"</span>
                            </FieldLabel>
                            <Textarea
                                id="field-networks"
                                rows=3u32
                                placeholder="192.168.1.0/24"
                                bind_value=networks
                                attr:name="networks"
                            />
                            <FieldDescription class="text-xs">
                                "Da quali reti i telefoni possono scaricare la configurazione, una per riga, al massimo 20; vuoto: da tutte."
                            </FieldDescription>
                            {move || field_error(error.get(), "networks").map(|message| view! { <FieldError>{message}</FieldError> })}
                        </Field>
                    </div>
                    <div>
                        <Button attr:r#type="submit" size=ButtonSize::Sm attr:disabled=move || !hydrated.get() || pending.get()>
                            {move || if pending.get() { "Salvataggio…" } else { "Salva le impostazioni" }}
                        </Button>
                    </div>
                </div>
            </ActionForm>
        </SectionCard>
    }
    .into_any()
}

// ------------------------------------------------------------ modulo ----

/// Valori iniziali del modulo del telefono.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PhoneValues {
    pub mac: String,
    pub vendor: String,
    pub model: String,
    pub extension: String,
    pub transport: String,
    pub label: String,
}

impl PhoneValues {
    /// Valori di un telefono nuovo dalla query (`mac`, `vendor`, `model`
    /// dalla scheda Sconosciuti): solo valori del catalogo.
    pub fn from_query(mac: Option<String>, vendor: Option<String>, model: Option<String>) -> Self {
        let vendor = vendor
            .filter(|vendor| VENDORS.iter().any(|(v, _)| v == vendor))
            .unwrap_or_else(|| VENDORS[0].0.to_string());
        let model = model
            .filter(|model| crate::phones::is_known_model(&vendor, model))
            .or_else(|| models_of(&vendor).next().map(str::to_string))
            .unwrap_or_default();
        Self {
            mac: mac.and_then(|mac| parse_mac(&mac).ok()).unwrap_or_default(),
            vendor,
            model,
            extension: String::new(),
            transport: "udp".to_string(),
            label: String::new(),
        }
    }
}

/// Modello da mostrare quando il select del produttore passa da `shown` a
/// `chosen`: il modello iniziale se si torna al produttore iniziale, il
/// primo del catalogo altrimenti. `None` se il produttore non è cambiato (un
/// errore del server ridisegna il select): resta la scelta dell'utente.
fn model_on_vendor_change(
    shown: &str,
    chosen: &str,
    initial_vendor: &str,
    initial_model: &str,
) -> Option<String> {
    if shown == chosen {
        return None;
    }
    if chosen == initial_vendor {
        return Some(initial_model.to_string());
    }
    Some(models_of(chosen).next().unwrap_or_default().to_string())
}

/// Campi del modulo del telefono. In modifica il MAC è di sola lettura.
#[component]
fn PhoneFields(
    values: PhoneValues,
    options: PhoneFormOptions,
    editing: bool,
    error: Signal<Option<ManageError>>,
) -> impl IntoView {
    let mac = if editing {
        view! {
            <input type="hidden" name="mac" value=values.mac.clone() />
            <ReadOnlyField
                label=MAC_LABEL
                value=format_mac(&values.mac)
                hint="Il MAC non si cambia: per un altro telefono creane uno nuovo."
            />
        }
        .into_any()
    } else {
        view! {
            <TextField
                name="mac"
                label=MAC_LABEL
                value=values.mac.clone()
                required=true
                autofocus=values.mac.is_empty()
                maxlength=17
                placeholder="80:5e:c0:aa:16:01"
                hint="Sull'etichetta del telefono: 12 cifre esadecimali, con o senza i due punti."
                error=error
            />
        }
        .into_any()
    };
    // Ogni scelta vive in un segnale (`bind`): quando un errore del server
    // ridisegna un select, riparte dalla scelta dell'utente e non dal valore
    // iniziale, così un secondo invio non salva dati che l'utente non ha
    // scelto.
    let vendor = RwSignal::new(values.vendor.clone());
    let model_choice = RwSignal::new(values.model.clone());
    let extension_choice = RwSignal::new(values.extension.clone());
    let transport_choice = RwSignal::new(values.transport.clone());
    let initial_model = values.model.clone();
    let initial_vendor = values.vendor.clone();
    let vendors: Vec<(String, String)> = VENDORS
        .iter()
        .map(|(value, label)| (value.to_string(), label.to_string()))
        .collect();
    // Il select del modello segue il produttore scelto: al cambio di
    // produttore riparte dal modello iniziale (stesso produttore) o dal primo
    // della lista; a un errore tiene la scelta.
    let shown_vendor = StoredValue::new(values.vendor.clone());
    let model = move || {
        let chosen = vendor.get();
        let error = error.get();
        let options: Vec<(String, String)> = models_of(&chosen)
            .map(|model| (model.to_string(), model.to_string()))
            .collect();
        if let Some(reset) = model_on_vendor_change(
            &shown_vendor.get_value(),
            &chosen,
            &initial_vendor,
            &initial_model,
        ) {
            shown_vendor.set_value(chosen.clone());
            model_choice.set(reset);
        }
        view! {
            <SelectField
                name="model"
                label=MODEL_LABEL
                options=options
                selected=model_choice.get_untracked()
                bind=model_choice
                error=field_error(error, "model")
            />
        }
    };
    let mut extensions = vec![(String::new(), NO_EXTENSION.to_string())];
    extensions.extend(
        options
            .extensions
            .iter()
            .map(|slot| (slot.number.clone(), slot_label(slot))),
    );
    let transports: Vec<(String, String)> = TRANSPORTS
        .iter()
        .map(|(value, label)| (value.to_string(), label.to_string()))
        .collect();
    view! {
        {mac}
        <SelectField
            name="vendor"
            label=VENDOR_LABEL
            options=vendors
            selected=values.vendor.clone()
            bind=vendor
            error=field_error(error.get_untracked(), "vendor")
        />
        {model}
        <div data-name="ExtensionSelect">
            {move || {
                view! {
                    <SelectField
                        name="extension"
                        label=EXTENSION_LABEL
                        options=extensions.clone()
                        selected=extension_choice.get_untracked()
                        bind=extension_choice
                        hint="Solo gli interni con posti liberi in «Telefoni registrabili»."
                        error=field_error(error.get(), "extension")
                    />
                }
            }}
        </div>
        {move || {
            view! {
                <SelectField
                    name="transport"
                    label=TRANSPORT_LABEL
                    options=transports.clone()
                    selected=transport_choice.get_untracked()
                    bind=transport_choice
                    error=field_error(error.get(), "transport")
                />
            }
        }}
        <TextField
            name="label"
            label=LABEL_LABEL
            value=values.label.clone()
            maxlength=100
            placeholder="Reception"
            hint="Dove sta o di chi è, al massimo 100 caratteri."
            error=error
        />
    }
    .into_any()
}

/// «Nuovo telefono» (`Phones: Scrittura`); riuscito, porta alla sua pagina.
#[component]
pub fn PhoneNewPage() -> impl IntoView {
    let tenant = path_param("tenant");
    let query = use_query_map().read_untracked();
    let values = PhoneValues::from_query(query.get("mac"), query.get("vendor"), query.get("model"));
    let options = {
        let tenant = tenant.clone();
        Resource::new(|| (), move |_| phone_choices(tenant.clone(), String::new()))
    };
    view! {
        <TenantShell>
            <div class="flex flex-col gap-3">
                <Suspense fallback=Loading>
                    {move || {
                        let tenant = tenant.clone();
                        let values = values.clone();
                        Suspend::new(async move {
                            match options.await {
                                Ok(options) => {
                                    view! { <PhoneNewForm values=values options=options tenant=tenant /> }.into_any()
                                }
                                Err(error) => {
                                    view! {
                                        <PageHeader title="Nuovo telefono" />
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

/// Modulo «Nuovo telefono».
#[component]
pub fn PhoneNewForm(
    values: PhoneValues,
    options: PhoneFormOptions,
    tenant: String,
) -> impl IntoView {
    let create = ServerAction::<PhoneCreate>::new();
    let hydrated = use_hydrated();
    let error = Signal::derive(move || create.value().get().and_then(Result::err));
    let alert_tenant = tenant.clone();
    view! {
        <EditPageHeader
            title="Nuovo telefono"
            form=FORM
            cancel_href=format!("/{tenant}/admin/phones")
            pending=create.pending()
            disabled=Signal::derive(move || !hydrated.get())
        />
        <NoScriptNotice />
        <ActionForm action=create attr:id=FORM>
            <SectionCard title="Dati del telefono">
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
                    <PhoneFields values=values options=options editing=false error=error />
                </div>
            </SectionCard>
        </ActionForm>
    }
    .into_any()
}

// ---------------------------------------------------------- telefono ----

/// Pagina del telefono (`Phones: Lettura`; modifica ed eliminazione con
/// `Scrittura`).
#[component]
pub fn PhoneDetailPage() -> impl IntoView {
    let tenant = path_param("tenant");
    let mac = path_param("mac");
    let can_write = current_permissions().phones >= AccessLevel::Scrittura;
    let created = use_query_map().read_untracked().get("creato").is_some();
    let title = format!("Telefono {}", format_mac(&mac));
    let detail = {
        let (tenant, mac) = (tenant.clone(), mac.clone());
        Resource::new(|| (), move |_| phone_get(tenant.clone(), mac.clone()))
    };
    let url = {
        let tenant = tenant.clone();
        Resource::new(|| (), move |_| phone_connect_url(tenant.clone()))
    };
    let options = can_write.then(|| {
        let (tenant, mac) = (tenant.clone(), mac.clone());
        Resource::new(|| (), move |_| phone_choices(tenant.clone(), mac.clone()))
    });
    view! {
        <TenantShell>
            <div class="flex flex-col gap-3">
                <Suspense fallback=Loading>
                    {move || {
                        let tenant = tenant.clone();
                        let title = title.clone();
                        Suspend::new(async move {
                            let detail = detail.await;
                            let url = url.await;
                            let options = match options {
                                Some(options) => Some(options.await),
                                None => None,
                            };
                            match detail {
                                Ok(Some(detail)) => {
                                    view! {
                                        <PhoneEditor
                                            detail=detail
                                            url=url.ok().flatten()
                                            options=options
                                            tenant=tenant
                                            created=created
                                        />
                                    }
                                        .into_any()
                                }
                                Ok(None) => {
                                    view! {
                                        <PageHeader title=title />
                                        <EmptyState
                                            title="Telefono inesistente"
                                            description="Il telefono non è nell'elenco: potrebbe essere stato eliminato."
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

/// Pagina di un telefono: modulo con `Scrittura`, altrimenti i dati in sola
/// lettura; accanto avvisi, ultimo scaricamento, «Come collegarlo» e
/// anteprima.
#[component]
pub fn PhoneEditor(
    detail: PhoneDetailView,
    url: Option<String>,
    options: Option<Result<PhoneFormOptions, ManageError>>,
    tenant: String,
    #[prop(optional)] created: bool,
) -> impl IntoView {
    let mac = format_mac(&detail.phone.mac);
    let title = format!("Telefono {mac}");
    let notice = created.then(|| view! { <SuccessNotice message=crate::phones::PHONE_SAVED /> });
    let side = view! {
        <div class="flex min-w-0 flex-col gap-3 xl:col-start-2 xl:row-span-2 xl:row-start-1">
            <WarningsCard warnings=detail.warnings.clone() />
            <FetchCard detail=detail.clone() />
            <ConnectCard url=url />
        </div>
    };
    let preview = view! { <PreviewCard preview=detail.preview.clone() /> };
    let options = match options {
        Some(Ok(options)) => options,
        other => {
            let error = other.and_then(Result::err);
            return view! {
                <PageHeader title=title description=detail.phone.label.clone().unwrap_or_default() />
                {notice}
                {error.map(|error| view! { <ErrorAlert error=error tenant=tenant.clone() /> })}
                <div class=EDIT_LAYOUT>
                    <div class="flex min-w-0 flex-col gap-3">
                        <PhoneReadCard detail=detail.clone() />
                        {preview}
                    </div>
                    {side}
                </div>
            }
            .into_any();
        }
    };
    let update = ServerAction::<PhoneUpdate>::new();
    let hydrated = use_hydrated();
    let pending = update.pending();
    let error = Signal::derive(move || update.value().get().and_then(Result::err));
    let saved = move || !pending.get() && matches!(update.value().get(), Some(Ok(())));
    let alert_tenant = tenant.clone();
    let values = PhoneValues {
        mac: detail.phone.mac.clone(),
        vendor: detail.phone.vendor.clone(),
        model: detail.phone.model.clone(),
        extension: detail.phone.extension.clone().unwrap_or_default(),
        transport: detail.transport.clone(),
        label: detail.phone.label.clone().unwrap_or_default(),
    };
    let delete_tenant = tenant.clone();
    view! {
        <EditPageHeader
            title=format!("Modifica telefono {mac}")
            form=FORM
            cancel_href=format!("/{tenant}/admin/phones")
            pending=pending
            disabled=Signal::derive(move || !hydrated.get())
        />
        {notice}
        <div class=EDIT_LAYOUT>
            <div class="flex min-w-0 flex-col gap-3">
                <ActionForm action=update attr:id=FORM>
                    <SectionCard title="Dati del telefono" description="Le modifiche valgono dal prossimo scaricamento del telefono.">
                        <div class=FORM_GRID>
                            <input type="hidden" name="tenant" value=tenant.clone() />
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
                            <PhoneFields values=values options=options editing=true error=error />
                        </div>
                    </SectionCard>
                    <NoScriptNotice />
                </ActionForm>
                {preview}
            </div>
            {side}
            <div class="xl:col-start-1">
                <PhoneDeleteCard mac=detail.phone.mac.clone() tenant=delete_tenant />
            </div>
        </div>
    }
    .into_any()
}

/// Dati del telefono in sola lettura.
#[component]
fn PhoneReadCard(detail: PhoneDetailView) -> impl IntoView {
    let phone = detail.phone;
    view! {
        <SectionCard title="Dati del telefono">
            <dl class="grid gap-3 sm:grid-cols-2 xl:grid-cols-3">
                <DetailItem label=MAC_LABEL>
                    <span class="font-mono">{format_mac(&phone.mac)}</span>
                </DetailItem>
                <DetailItem label=MODEL_LABEL>{model_label(&phone.vendor, &phone.model)}</DetailItem>
                <DetailItem label=EXTENSION_LABEL>
                    {phone.extension.clone().unwrap_or_else(|| NO_EXTENSION.to_string())}
                </DetailItem>
                <DetailItem label=TRANSPORT_LABEL>{label_of(&TRANSPORTS, &detail.transport)}</DetailItem>
                <DetailItem label=LABEL_LABEL>{phone.label.clone().unwrap_or_else(|| "—".to_string())}</DetailItem>
            </dl>
        </SectionCard>
    }
    .into_any()
}

/// Avvisi del telefono (nessuno: niente riquadro).
#[component]
fn WarningsCard(warnings: Vec<String>) -> impl IntoView {
    if warnings.is_empty() {
        return ().into_any();
    }
    let items = warnings
        .into_iter()
        .map(|warning| {
            let serious = warning != "mai_scaricato";
            let text = warning_label(&warning);
            let class = if serious {
                "border-amber-500/60 text-amber-800 dark:text-amber-300"
            } else {
                "text-muted-foreground"
            };
            view! {
                <Alert class=class attr:role="status" attr:data-warning=warning.clone()>
                    <AlertDescription>{text}</AlertDescription>
                </Alert>
            }
        })
        .collect_view();
    view! { <div data-name="PhoneWarnings" class="flex flex-col gap-2">{items}</div> }.into_any()
}

/// Ultimo scaricamento e ultima richiesta rifiutata.
#[component]
fn FetchCard(detail: PhoneDetailView) -> impl IntoView {
    let fetch = match detail.last_fetch {
        Some(fetch) => {
            let scheme = label_of(&SCHEMES, &fetch.scheme);
            let (variant, class) = if fetch.scheme == "http" {
                (
                    BadgeVariant::Outline,
                    "border-amber-500 text-amber-700 dark:text-amber-400",
                )
            } else {
                (BadgeVariant::Secondary, "")
            };
            view! {
                <dl class="grid gap-3">
                    <DetailItem label="Quando">{format_restart(fetch.at_unix)}</DetailItem>
                    <DetailItem label="Da">
                        <span class="font-mono">{fetch.ip}</span>
                        " "
                        <Badge variant=variant class=class>{scheme}</Badge>
                    </DetailItem>
                    <DetailItem label="File">
                        <span class="break-all font-mono text-xs">{fetch.file}</span>
                    </DetailItem>
                    <DetailItem label=crate::phones::USER_AGENT_LABEL>
                        <span class="break-all text-xs">{fetch.user_agent}</span>
                    </DetailItem>
                </dl>
            }
            .into_any()
        }
        None => view! { <p class="text-sm text-muted-foreground">{NEVER}</p> }.into_any(),
    };
    let refused = detail.last_refused.map(|refused| {
        view! {
            <p class="text-sm" data-name="LastRefused">
                {LAST_REFUSED_LABEL}
                ": "
                <span class="font-mono">{refused.ip}</span>
                ", "
                {format_restart(refused.at_unix)}
                "."
            </p>
        }
    });
    view! {
        <SectionCard title=LAST_FETCH_LABEL>
            <div class="flex flex-col gap-3">{fetch} {refused}</div>
        </SectionCard>
    }
    .into_any()
}

/// «Come collegarlo»: l'URL (con il token mascherato) da scrivere
/// nell'opzione 66 del DHCP o nel telefono.
#[component]
fn ConnectCard(url: Option<String>) -> impl IntoView {
    let content = match url {
        Some(url) => view! {
            <div class="flex flex-col gap-2">
                <p class="break-all rounded-md bg-muted px-3 py-2 font-mono text-xs">{url}</p>
                <p class="text-xs text-muted-foreground">
                    "Il token è nascosto: l'URL completo, da copiare, è nella scheda Impostazioni della pagina Telefoni."
                </p>
            </div>
        }
        .into_any(),
        None => view! { <NotConfigured /> }.into_any(),
    };
    view! {
        <SectionCard title="Come collegarlo" description=HOW_TO_CONNECT>
            <div data-name="ConnectCard">{content}</div>
        </SectionCard>
    }
    .into_any()
}

/// Anteprima della configurazione, mascherata, in un blocco di codice.
#[component]
fn PreviewCard(preview: String) -> impl IntoView {
    view! {
        <SectionCard
            title=PREVIEW_LABEL
            description="Il file che il telefono scarica, con la password e il token nascosti."
        >
            <div class="flex flex-col gap-2">
                <pre
                    id="phone-preview"
                    data-name="PhonePreview"
                    class="max-h-96 overflow-auto rounded-md border bg-muted/40 p-3 font-mono text-xs leading-relaxed whitespace-pre"
                >
                    {preview}
                </pre>
                <div>
                    <crate::pages::manage::CopyButton target="phone-preview" label=COPY />
                </div>
            </div>
        </SectionCard>
    }
    .into_any()
}

/// Eliminazione con conferma.
#[component]
fn PhoneDeleteCard(mac: String, tenant: String) -> impl IntoView {
    let delete = ServerAction::<PhoneDelete>::new();
    let hydrated = use_hydrated();
    let pending = delete.pending();
    let error = Signal::derive(move || delete.value().get().and_then(Result::err));
    let shown = format_mac(&mac);
    let confirm = {
        let (tenant, mac) = (tenant.clone(), mac.clone());
        move || {
            view! {
                <ActionForm action=delete>
                    <input type="hidden" name="tenant" value=tenant.clone() />
                    <input type="hidden" name="mac" value=mac.clone() />
                    <Button
                        variant=ButtonVariant::Destructive
                        attr:r#type="submit"
                        attr:data-dialog-close=use_dialog_trigger_id()
                        attr:disabled=move || !hydrated.get() || pending.get()
                    >
                        "Elimina telefono"
                    </Button>
                </ActionForm>
            }
        }
    };
    view! {
        <DeleteCard
            title="Elimina telefono"
            description="Il telefono non scaricherà più la configurazione. Se è ancora collegato e chiede il file, comparirà fra gli sconosciuti."
            question=crate::phones::delete_phone_question(&shown)
            blockers=Vec::new()
            link_routes=false
            tenant=tenant
            subject="il telefono"
            confirm=confirm
            error=error
        />
    }
    .into_any()
}

// ------------------------------------------------- pagina dell'interno ----

/// Telefoni assegnati all'interno, in sola lettura (`Phones: Elenco`).
#[component]
pub fn ExtensionPhonesCard(number: String, tenant: String) -> impl IntoView {
    let can_open = current_permissions().phones >= AccessLevel::Lettura;
    let phones = {
        let (tenant, number) = (tenant.clone(), number.clone());
        Resource::new(
            || (),
            move |_| extension_phones(tenant.clone(), number.clone()),
        )
    };
    view! {
        <SectionCard
            title="Telefoni assegnati"
            description="I telefoni fisici di questo interno; si assegnano dalla pagina Telefoni."
        >
            <div data-name="ExtensionPhones">
                <Suspense fallback=Loading>
                    {move || {
                        let tenant = tenant.clone();
                        Suspend::new(async move {
                            match phones.await {
                                Ok(rows) if rows.is_empty() => {
                                    view! { <p class="text-sm text-muted-foreground">"Nessun telefono assegnato."</p> }
                                        .into_any()
                                }
                                Ok(rows) => {
                                    let items = rows
                                        .into_iter()
                                        .map(|row| {
                                            let mac = format_mac(&row.mac);
                                            let model = model_label(&row.vendor, &row.model);
                                            let name = if can_open {
                                                let href = format!("/{tenant}/admin/phones/{mac}");
                                                view! {
                                                    <a class="font-mono underline-offset-4 hover:underline" href=href rel="external">
                                                        {mac}
                                                    </a>
                                                }
                                                    .into_any()
                                            } else {
                                                view! { <span class="font-mono">{mac}</span> }.into_any()
                                            };
                                            view! {
                                                <li class="flex flex-wrap items-baseline gap-x-2">
                                                    {name}
                                                    <span class="text-sm text-muted-foreground">{model}</span>
                                                </li>
                                            }
                                        })
                                        .collect_view();
                                    view! { <ul class="flex flex-col gap-1 text-sm">{items}</ul> }.into_any()
                                }
                                Err(error) => view! { <ErrorAlert error=error tenant=tenant /> }.into_any(),
                            }
                        })
                    }}
                </Suspense>
            </div>
        </SectionCard>
    }
    .into_any()
}

#[cfg(test)]
mod tests {
    use super::model_on_vendor_change;

    #[test]
    fn model_choice_survives_a_redraw_without_vendor_change() {
        // Un errore del server ridisegna il select: la scelta resta.
        assert_eq!(
            model_on_vendor_change("snom", "snom", "yealink", "T54W"),
            None
        );
        assert_eq!(
            model_on_vendor_change("yealink", "yealink", "yealink", "T54W"),
            None
        );
    }

    #[test]
    fn model_follows_a_vendor_change() {
        assert_eq!(
            model_on_vendor_change("yealink", "snom", "yealink", "T54W").as_deref(),
            crate::phones::models_of("snom").next()
        );
        assert_eq!(
            model_on_vendor_change("snom", "yealink", "yealink", "T54W").as_deref(),
            Some("T54W")
        );
    }
}
