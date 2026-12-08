//! Pagine dei telefoni del tenant (`/{t}/admin/phones`, Fase 3, pezzi 1 e 2).
//! - **Elenco** con quattro schede: «Telefoni» (`Phones: Elenco`), «Modelli
//!   dei tasti», «Sconosciuti» e «Impostazioni» (`Phones: Lettura`).
//! - **Nuovo telefono** (`Scrittura`), anche precompilato dalla scheda
//!   Sconosciuti (`?mac=…&vendor=…&model=…`).
//! - **Pagina del telefono** (`Lettura`) con le schede «Telefono» (avvisi,
//!   impostazioni effettive, anteprima mascherata, «Come collegarlo»,
//!   modifica con linee in più, moduli e override, eliminazione con
//!   `Scrittura`) e «Tasti» ([`crate::pages::phone_keys::KeysTab`]).
//!
//! Il catalogo dei modelli arriva dal server (`phone_models`).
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
use crate::components::ui::select_native::SelectNative;
use crate::components::ui::table::{
    Table, TableBody, TableCell, TableHead, TableHeader, TableRow, TableWrapper,
};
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
use crate::pages::phone_directory::{DirectoryCard, DirectoryPhoneCard};
use crate::pages::phone_files::{FilesTab, FirmwareTab};
use crate::pages::phone_keys::{KeyWarnings, KeysTab};
use crate::pages::{PageHeader, TenantShell, path_param};
use crate::phones::{
    ADD_LINE, COPY, DESK_MARK, DHCP_GUIDE_DESCRIPTION, DHCP_GUIDE_TITLE, DHCP_NO_GUIDE,
    DHCP_NOTE_LABEL, DHCP_OPTION_LABEL, DHCP_VALUE_LABEL, DHCP_VENDORS_LABEL, EDIT_TEMPLATE,
    EFFECTIVE_LABEL, EXPANSION_HINT, EXPANSION_LABEL, EXTENSION_LABEL, EXTRA_LINES_HINT,
    EXTRA_LINES_LABEL, HOW_TO_CONNECT, INHERIT_FROM_TENANT, KEYS_COUNT_LABEL, LABEL_LABEL,
    LAN_CARD_DESCRIPTION, LAN_CARD_TITLE, LANGUAGE_LABEL, LANGUAGES, LAST_FETCH_LABEL,
    LAST_REFUSED_LABEL, MAC_LABEL, MODEL_LABEL, NETWORKS_LABEL, NEVER, NO_EXTENSION, NO_PHONES,
    NO_TEMPLATES, NO_UNKNOWN, NOT_CONFIGURED, NOT_MANAGED, OVERRIDES_DESCRIPTION, OVERRIDES_LABEL,
    PAGE_TITLE, PHONE_LANGUAGE_LABEL, PHONE_TIMEZONE_LABEL, PREVIEW_LABEL,
    PREVIEW_WITHOUT_TEMPLATE, PREVIOUS_UNTIL_LABEL, RESYNC_LABEL, RINGTONE_LABEL, RINGTONES,
    ROTATE_CONFIRM, ROTATE_IMMEDIATE, ROTATE_IMMEDIATE_WARNING, SCHEMES, SIP_HOST_LABEL, TAB_KEYS,
    TAB_PHONE, TAB_PHONES, TAB_SETTINGS, TAB_TEMPLATES, TAB_UNKNOWN, TEMPLATE_PHONES_LABEL,
    TEMPLATES_DESCRIPTION, TFTP_OFF_NOTE, TFTP_URL_LABEL, TFTP_URL_MASKED_NOTE, TIME_FORMAT_LABEL,
    TIME_FORMATS, TIMEZONE_HINT, TIMEZONE_LABEL, TO_VERIFY, TRANSPORT_LABEL, TRANSPORTS, URL_LABEL,
    VENDOR_LABEL, VENDORS, dhcp_vendors_label, format_mac, label_of, line_label, parse_mac,
    settings_notes, time_format_label, warning_label,
};
use crate::server::{
    AccessLevel, DirectorySettingsView, ExtensionSlot, ExtraLineRow, FileTemplateRowView,
    FirmwareRowView, KeyErrorRow, KeyTemplateRow, KeyWarningRow, ManageError, ModelView,
    OverridesForm, PhoneCreate, PhoneDelete, PhoneDetailView, PhoneFormOptions, PhoneKeysView,
    PhoneRow, PhoneUnknownDelete, PhoneUpdate, PhonesView, ProvisioningRotate,
    ProvisioningSettingsSave, ProvisioningSettingsView, UnknownPhoneRow, current_permissions,
    directory_settings, extension_phones, format_extra_lines, phone_choices, phone_connect_url,
    phone_files, phone_firmware, phone_get, phone_key_templates, phone_keys, phone_models,
    phones_list, phones_unknown, provisioning_settings,
};
use icons::Smartphone;
use leptos::form::ActionForm;
use leptos::prelude::*;
use leptos_router::hooks::use_query_map;
use std::sync::Arc;

/// Campi del modulo del telefono.
const FIELDS: &[&str] = &[
    "mac",
    "vendor",
    "model",
    "extension",
    "transport",
    "label",
    "extra_lines",
    "expansion_modules",
    "overrides",
];

/// Campi del modulo delle impostazioni.
const SETTINGS_FIELDS: &[&str] = &[
    "sip_host",
    "resync_min",
    "language",
    "networks",
    "timezone",
    "time_format",
    "ringtone",
];

/// Fusi orari proposti per i telefoni (IANA); un valore salvato fuori
/// elenco resta fra le scelte.
pub const PHONE_TIMEZONES: &[&str] = &[
    "Europe/Rome",
    "Europe/London",
    "Europe/Dublin",
    "Europe/Lisbon",
    "Europe/Madrid",
    "Europe/Paris",
    "Europe/Brussels",
    "Europe/Amsterdam",
    "Europe/Berlin",
    "Europe/Zurich",
    "Europe/Vienna",
    "Europe/Prague",
    "Europe/Warsaw",
    "Europe/Ljubljana",
    "Europe/Zagreb",
    "Europe/Malta",
    "Europe/Athens",
    "Europe/Bucharest",
    "Europe/Helsinki",
    "Europe/Istanbul",
    "Europe/Moscow",
    "Atlantic/Canary",
    "Africa/Cairo",
    "Asia/Dubai",
    "Asia/Kolkata",
    "Asia/Shanghai",
    "Asia/Tokyo",
    "Australia/Sydney",
    "America/New_York",
    "America/Chicago",
    "America/Denver",
    "America/Los_Angeles",
    "America/Sao_Paulo",
    "UTC",
];

/// Opzioni di un Select con «Come il tenant» (valore vuoto) in testa.
fn with_inherit(table: &[(&str, &str)]) -> Vec<(String, String)> {
    let mut options = vec![(String::new(), INHERIT_FROM_TENANT.to_string())];
    options.extend(
        table
            .iter()
            .map(|(value, label)| (value.to_string(), label.to_string())),
    );
    options
}

/// Opzioni dei fusi, con `first` (vuoto) in testa e il valore salvato
/// fuori elenco.
fn timezone_options(first: &str, current: &str) -> Vec<(String, String)> {
    let mut options = vec![(String::new(), first.to_string())];
    options.extend(
        PHONE_TIMEZONES
            .iter()
            .map(|zone| (zone.to_string(), zone.to_string())),
    );
    if !current.is_empty() && !PHONE_TIMEZONES.contains(&current) {
        options.push((current.to_string(), current.to_string()));
    }
    options
}

fn table_options(table: &[(&str, &str)]) -> Vec<(String, String)> {
    table
        .iter()
        .map(|(value, label)| (value.to_string(), label.to_string()))
        .collect()
}

/// Id del modulo del telefono (il «Salva» dell'intestazione lo invia).
const FORM: &str = "phone-form";

/// Le schede della pagina: valore dell'URL ed etichetta.
pub const TABS: [(&str, &str); 6] = [
    ("telefoni", TAB_PHONES),
    ("modelli", TAB_TEMPLATES),
    ("file", crate::phones::TAB_FILES),
    ("firmware", crate::phones::TAB_FIRMWARE),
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
        "modello_eliminato" => crate::phones::TEMPLATE_DELETED,
        "file_ripristinato" => crate::phones::FILE_RESET,
        "firmware_scelto" => crate::phones::FIRMWARE_CHOICE_SAVED,
        "rubrica_salvata" => crate::phones::DIRECTORY_SAVED,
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
    let templates = with_read.then(|| {
        let tenant = tenant.clone();
        Resource::new(|| (), move |_| phone_key_templates(tenant.clone()))
    });
    let directory = with_read.then(|| {
        let tenant = tenant.clone();
        Resource::new(|| (), move |_| directory_settings(tenant.clone()))
    });
    let files = with_read.then(|| {
        let tenant = tenant.clone();
        Resource::new(|| (), move |_| phone_files(tenant.clone()))
    });
    let firmware = with_read.then(|| {
        let tenant = tenant.clone();
        Resource::new(|| (), move |_| phone_firmware(tenant.clone()))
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
                            let templates = match templates {
                                Some(templates) => Some(templates.await),
                                None => None,
                            };
                            let directory = match directory {
                                Some(directory) => Some(directory.await),
                                None => None,
                            };
                            let extra = match (files, firmware) {
                                (Some(files), Some(firmware)) => Some((files.await, firmware.await)),
                                _ => None,
                            };
                            view! {
                                <PhonesTabs
                                    tab=tab
                                    tenant=tenant
                                    phones=phones
                                    unknown=unknown
                                    settings=settings
                                    templates=templates
                                    extra=extra
                                    directory=directory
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
    templates: Option<Result<Vec<KeyTemplateRow>, ManageError>>,
    /// Schede «File personalizzati» e «Firmware» (Fase 3, pezzo 3).
    extra: Option<PhoneExtraTabs>,
    /// Card «Rubrica sui telefoni» della scheda Impostazioni (pezzo 8).
    directory: Option<Result<DirectorySettingsView, ManageError>>,
    can_write: bool,
) -> impl IntoView {
    let phones_view = match phones {
        Ok(view) => {
            view! { <PhonesTab view=view tenant=tenant.clone() can_write=can_write /> }.into_any()
        }
        Err(error) => view! { <ErrorAlert error=error tenant=tenant.clone() /> }.into_any(),
    };
    let (Some(unknown), Some(settings), Some(templates), Some((files, firmware))) =
        (unknown, settings, templates, extra)
    else {
        return phones_view;
    };
    let files = match files {
        Ok(rows) => {
            view! { <FilesTab rows=rows tenant=tenant.clone() can_write=can_write /> }.into_any()
        }
        Err(error) => view! { <ErrorAlert error=error tenant=tenant.clone() /> }.into_any(),
    };
    let firmware = match firmware {
        Ok(rows) => {
            view! { <FirmwareTab rows=rows tenant=tenant.clone() can_write=can_write /> }.into_any()
        }
        Err(error) => view! { <ErrorAlert error=error tenant=tenant.clone() /> }.into_any(),
    };
    let templates = match templates {
        Ok(rows) => view! { <TemplatesTab rows=rows tenant=tenant.clone() /> }.into_any(),
        Err(error) => view! { <ErrorAlert error=error tenant=tenant.clone() /> }.into_any(),
    };
    let unknown = match unknown {
        Ok(rows) => {
            view! { <UnknownTab rows=rows tenant=tenant.clone() can_write=can_write /> }.into_any()
        }
        Err(error) => view! { <ErrorAlert error=error tenant=tenant.clone() /> }.into_any(),
    };
    let settings = match settings {
        Ok(view) => view! {
            <SettingsTab view=view directory=directory tenant=tenant.clone() can_write=can_write />
        }
        .into_any(),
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
            <TabsContent value="modelli" class="w-full">
                {templates}
            </TabsContent>
            <TabsContent value="file" class="w-full">
                {files}
            </TabsContent>
            <TabsContent value="firmware" class="w-full">
                {firmware}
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

/// Dati delle schede «File personalizzati» e «Firmware».
pub type PhoneExtraTabs = (
    Result<Vec<FileTemplateRowView>, ManageError>,
    Result<Vec<FirmwareRowView>, ManageError>,
);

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

/// Pagina dell'editor del modello dei tasti di `vendor`/`model`.
pub fn template_href(tenant: &str, vendor: &str, model: &str) -> String {
    format!("/{tenant}/admin/phones/templates/{vendor}/{model}")
}

/// Scheda «Modelli dei tasti»: un modello per ogni telefono fisso del
/// catalogo, con i tasti configurati e i telefoni che lo seguono.
#[component]
fn TemplatesTab(rows: Vec<KeyTemplateRow>, tenant: String) -> impl IntoView {
    let columns = vec![
        GridColumn::new("model", MODEL_LABEL, 170)
            .primary()
            .pinned(),
        GridColumn::new("keys", KEYS_COUNT_LABEL, 130).class("tabular-nums"),
        GridColumn::new("phones", TEMPLATE_PHONES_LABEL, 180)
            .grow()
            .class("tabular-nums"),
    ];
    let cell = Arc::new(|row: &KeyTemplateRow, column: &'static str| match column {
        "model" => model_label(&row.vendor, &row.model).into_any(),
        "keys" => row.keys.to_string().into_any(),
        _ => row.phones.to_string().into_any(),
    });
    let href = {
        let tenant = tenant.clone();
        move |row: &KeyTemplateRow| template_href(&tenant, &row.vendor, &row.model)
    };
    let row_href = {
        let href = href.clone();
        Arc::new(move |row: &KeyTemplateRow| Some(href(row)))
    };
    let actions = Arc::new(move |row: &KeyTemplateRow| {
        view! {
            <a href=href(row) rel="external" class=link_button_class(ButtonVariant::Outline)>
                {EDIT_TEMPLATE}
            </a>
        }
        .into_any()
    });
    view! {
        <div class="flex w-full min-w-0 flex-col gap-3" data-name="TemplatesTab">
            <p class="text-sm text-muted-foreground">{TEMPLATES_DESCRIPTION}</p>
            <ListGrid
                label=TAB_TEMPLATES
                columns=columns
                rows=Signal::stored(rows)
                row_key=Arc::new(|row: &KeyTemplateRow| format!("{}/{}", row.vendor, row.model))
                cell=cell
                row_href=row_href
                actions=actions
                actions_width=130
                empty=|| NO_TEMPLATES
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
fn SettingsTab(
    view: ProvisioningSettingsView,
    directory: Option<Result<DirectorySettingsView, ManageError>>,
    tenant: String,
    can_write: bool,
) -> impl IntoView {
    let directory = directory.map(|directory| match directory {
        Ok(directory) => view! {
            <DirectoryCard view=directory tenant=tenant.clone() can_write=can_write />
        }
        .into_any(),
        Err(error) => view! { <ErrorAlert error=error tenant=tenant.clone() /> }.into_any(),
    });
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
            <LanCard view=view.clone() />
            {form}
            {directory}
        </div>
    }
    .into_any()
}

/// Card «Rete locale» (Fase 3, pezzo 5): l'URL TFTP (o la nota a TFTP spento)
/// e la guida DHCP. Il token nell'URL e nelle righe è mascherato senza
/// `Phones: Scrittura` e «Copia» c'è solo con il valore intero.
#[component]
fn LanCard(view: ProvisioningSettingsView) -> impl IntoView {
    let tftp = match &view.tftp_url {
        Some(url) if view.url_masked => view! {
            <CopyField label=TFTP_URL_LABEL id="tftp-url" value=url.clone() copy=false />
            <p class="text-xs text-muted-foreground">{TFTP_URL_MASKED_NOTE}</p>
        }
        .into_any(),
        Some(url) => {
            view! { <CopyField label=TFTP_URL_LABEL id="tftp-url" value=url.clone() /> }.into_any()
        }
        None if view.enabled => view! {
            <Alert attr:role="status" attr:data-name="TftpOffNote">
                <AlertDescription>{TFTP_OFF_NOTE}</AlertDescription>
            </Alert>
        }
        .into_any(),
        None => ().into_any(),
    };
    let copy = !view.url_masked;
    let guide = if view.dhcp.is_empty() {
        view! { <p class="text-sm text-muted-foreground">{DHCP_NO_GUIDE}</p> }.into_any()
    } else {
        let rows = view
            .dhcp
            .clone()
            .into_iter()
            .enumerate()
            .map(|(index, hint)| {
                let id = format!("dhcp-value-{index}");
                let vendors = if hint.vendors.is_empty() {
                    "—".to_string()
                } else {
                    dhcp_vendors_label(&hint.vendors)
                };
                let mark = hint.assumption.then(|| {
                    view! { <Badge variant=BadgeVariant::Warning>{TO_VERIFY}</Badge> }
                });
                let button = copy.then(|| {
                    view! { <crate::pages::manage::CopyButton target=id.clone() label=COPY /> }
                });
                view! {
                    <TableRow attr:data-name="DhcpRow">
                        <TableCell class="align-top font-medium">{hint.option.to_string()}</TableCell>
                        <TableCell class="align-top">{vendors}</TableCell>
                        <TableCell class="align-top">
                            <code id=id class="block break-all font-mono text-xs">{hint.value.clone()}</code>
                        </TableCell>
                        <TableCell class="align-top text-xs text-muted-foreground">
                            <div class="flex flex-col items-start gap-1">
                                {mark}
                                <span>{hint.note.clone()}</span>
                            </div>
                        </TableCell>
                        <TableCell class="align-top text-right">{button}</TableCell>
                    </TableRow>
                }
            })
            .collect_view();
        view! {
            <TableWrapper class="max-h-none">
                <Table class="max-w-none">
                    <TableHeader>
                        <TableRow>
                            <TableHead>{DHCP_OPTION_LABEL}</TableHead>
                            <TableHead>{DHCP_VENDORS_LABEL}</TableHead>
                            <TableHead>{DHCP_VALUE_LABEL}</TableHead>
                            <TableHead>{DHCP_NOTE_LABEL}</TableHead>
                            <TableHead class="text-right">
                                <span class="sr-only">{COPY}</span>
                            </TableHead>
                        </TableRow>
                    </TableHeader>
                    <TableBody>{rows}</TableBody>
                </Table>
            </TableWrapper>
        }
        .into_any()
    };
    view! {
        <SectionCard title=LAN_CARD_TITLE description=LAN_CARD_DESCRIPTION>
            <div class="flex flex-col gap-4" data-name="LanCard">
                {tftp}
                <div class="flex flex-col gap-2" data-name="DhcpGuide">
                    <h3 class="text-sm font-medium">{DHCP_GUIDE_TITLE}</h3>
                    <p class="text-xs text-muted-foreground">{DHCP_GUIDE_DESCRIPTION}</p>
                    {guide}
                </div>
            </div>
        </SectionCard>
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
                <DetailItem label=TIMEZONE_LABEL>
                    {if view.timezone.is_empty() { INHERIT_FROM_TENANT.to_string() } else { view.timezone.clone() }}
                </DetailItem>
                <DetailItem label=TIME_FORMAT_LABEL>{time_format_label(&view.time_format)}</DetailItem>
                <DetailItem label=RINGTONE_LABEL>{label_of(&RINGTONES, &view.ringtone)}</DetailItem>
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
    // Scelte in segnali: un errore del server ridisegna i Select dalla
    // scelta dell'utente, non dal valore salvato.
    let language = RwSignal::new(view.language.clone());
    let timezone = RwSignal::new(view.timezone.clone());
    let time_format = RwSignal::new(view.time_format.clone());
    let ringtone = RwSignal::new(view.ringtone.clone());
    let saved_zone = view.timezone.clone();
    let mut formats = vec![(String::new(), NOT_MANAGED.to_string())];
    formats.extend(table_options(&TIME_FORMATS));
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
                        {move || view! {
                            <SelectField
                                name="language"
                                label=LANGUAGE_LABEL
                                options=table_options(&LANGUAGES)
                                selected=language.get_untracked()
                                bind=language
                                error=field_error(error.get(), "language")
                            />
                        }}
                        {move || view! {
                            <SelectField
                                name="timezone"
                                label=TIMEZONE_LABEL
                                options=timezone_options(INHERIT_FROM_TENANT, &saved_zone)
                                selected=timezone.get_untracked()
                                bind=timezone
                                hint=TIMEZONE_HINT
                                error=field_error(error.get(), "timezone")
                            />
                        }}
                        {move || view! {
                            <SelectField
                                name="time_format"
                                label=TIME_FORMAT_LABEL
                                options=formats.clone()
                                selected=time_format.get_untracked()
                                bind=time_format
                                hint=crate::phones::TIME_FORMAT_HINT
                                error=field_error(error.get(), "time_format")
                            />
                        }}
                        {move || view! {
                            <SelectField
                                name="ringtone"
                                label=RINGTONE_LABEL
                                options=table_options(&RINGTONES)
                                selected=ringtone.get_untracked()
                                bind=ringtone
                                hint=crate::phones::RINGTONE_HINT
                                error=field_error(error.get(), "ringtone")
                            />
                        }}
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
    pub extra_lines: Vec<ExtraLineRow>,
    pub expansion_modules: u8,
    pub overrides: OverridesForm,
}

/// Modelli di `vendor` nel catalogo del server, nell'ordine del dominio.
pub fn models_of<'a>(models: &'a [ModelView], vendor: &'a str) -> impl Iterator<Item = &'a str> {
    models
        .iter()
        .filter(move |m| m.vendor == vendor)
        .map(|m| m.model.as_str())
}

impl PhoneValues {
    /// Valori di un telefono nuovo dalla query (`mac`, `vendor`, `model`
    /// dalla scheda Sconosciuti): solo valori del catalogo.
    pub fn from_query(
        mac: Option<String>,
        vendor: Option<String>,
        model: Option<String>,
        models: &[ModelView],
    ) -> Self {
        let vendor = vendor
            .filter(|vendor| VENDORS.iter().any(|(v, _)| v == vendor))
            .unwrap_or_else(|| VENDORS[0].0.to_string());
        let model = model
            .filter(|model| models_of(models, &vendor).any(|m| m == model))
            .or_else(|| models_of(models, &vendor).next().map(str::to_string))
            .unwrap_or_default();
        Self {
            mac: mac.and_then(|mac| parse_mac(&mac).ok()).unwrap_or_default(),
            vendor,
            model,
            extension: String::new(),
            transport: "udp".to_string(),
            ..Self::default()
        }
    }
}

/// Modello da mostrare quando il select del produttore passa da `shown` a
/// `chosen`: il modello iniziale se si torna al produttore iniziale, il
/// primo del catalogo (`first`) altrimenti. `None` se il produttore non è
/// cambiato (un errore del server ridisegna il select): resta la scelta
/// dell'utente.
fn model_on_vendor_change(
    shown: &str,
    chosen: &str,
    initial_vendor: &str,
    initial_model: &str,
    first: &str,
) -> Option<String> {
    if shown == chosen {
        return None;
    }
    if chosen == initial_vendor {
        return Some(initial_model.to_string());
    }
    Some(first.to_string())
}

/// Select del registro con etichetta visibile e segnale della scelta, per
/// i campi senza `name` (le righe delle linee in più).
fn bound_select(
    id: String,
    label: String,
    options: Vec<(String, String)>,
    bind: RwSignal<String>,
) -> AnyView {
    let selected = bind.get_untracked();
    let change =
        Callback::new(move |event: leptos::ev::Event| bind.set(event_target_value(&event)));
    let options = options
        .into_iter()
        .map(|(value, text)| {
            let chosen = value == selected;
            view! {
                <option value=value selected=chosen>
                    {text}
                </option>
            }
        })
        .collect_view();
    view! {
        <Field class="gap-2">
            <FieldLabel html_for=id.clone()>{label}</FieldLabel>
            <SelectNative id=id value=bind.read_only() on_change=change>
                {options}
            </SelectNative>
        </Field>
    }
    .into_any()
}

/// Linee in più: una riga per linea («Linea N», «Portatile N» per una base
/// DECT) con il Select dell'interno; il campo nascosto `extra_lines`
/// (`2=101,3=102`).
#[component]
fn ExtraLinesField(
    model: ModelView,
    rows: RwSignal<Vec<(u8, RwSignal<String>)>>,
    extensions: Vec<(String, String)>,
    error: Option<String>,
) -> impl IntoView {
    let max = model.lines;
    let dect = model.dect;
    let payload = move || {
        let rows: Vec<ExtraLineRow> = rows
            .get()
            .iter()
            .filter(|(line, _)| *line <= max)
            .map(|(line, extension)| ExtraLineRow {
                line: *line,
                extension: extension.get(),
            })
            .collect();
        format_extra_lines(&rows)
    };
    let initial = payload();
    let add = move |_| {
        rows.update(|rows| {
            if let Some(next) = (2..=max).find(|n| !rows.iter().any(|(line, _)| line == n)) {
                rows.push((next, RwSignal::new(String::new())));
                rows.sort_by_key(|(line, _)| *line);
            }
        })
    };
    let full = move || {
        rows.with(|rows| rows.iter().filter(|(line, _)| *line <= max).count())
            >= usize::from(max.saturating_sub(1))
    };
    view! {
        <div class="flex flex-col gap-3 md:col-span-2" data-name="ExtraLines">
            <input type="hidden" name="extra_lines" value=initial prop:value=payload />
            <div class="flex flex-wrap items-center justify-between gap-2">
                <span class="text-sm font-medium">{EXTRA_LINES_LABEL}</span>
                <Button
                    variant=ButtonVariant::Outline
                    size=ButtonSize::Sm
                    attr:r#type="button"
                    attr:disabled=full
                    on:click=add
                >
                    {ADD_LINE}
                </Button>
            </div>
            <div class="grid gap-3 md:grid-cols-2">
                <For
                    each=move || rows.get().into_iter().filter(move |(line, _)| *line <= max)
                    key=|(line, _)| *line
                    let:row
                >
                    {
                        let (line, extension) = row;
                        let mut options = extensions.clone();
                        let current = extension.get_untracked();
                        if !current.is_empty() && !options.iter().any(|(value, _)| *value == current) {
                            options.push((current.clone(), current));
                        }
                        bound_select(
                            format!("field-extra-line-{line}"),
                            line_label(dect, line),
                            options,
                            extension,
                        )
                    }
                </For>
            </div>
            <p class="text-xs text-muted-foreground">{EXTRA_LINES_HINT}</p>
            {error.map(|error| view! { <FieldError>{error}</FieldError> })}
        </div>
    }
    .into_any()
}

/// Campi del modulo del telefono. In modifica il MAC è di sola lettura.
#[component]
fn PhoneFields(
    values: PhoneValues,
    options: PhoneFormOptions,
    models: Vec<ModelView>,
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
    let expansion_choice = RwSignal::new(values.expansion_modules.to_string());
    let language_choice = RwSignal::new(values.overrides.language.clone());
    let timezone_choice = RwSignal::new(values.overrides.timezone.clone());
    let time_format_choice = RwSignal::new(values.overrides.time_format.clone());
    let ringtone_choice = RwSignal::new(values.overrides.ringtone.clone());
    let line_rows = RwSignal::new(
        values
            .extra_lines
            .iter()
            .map(|row| (row.line, RwSignal::new(row.extension.clone())))
            .collect::<Vec<_>>(),
    );
    let initial_model = values.model.clone();
    let initial_vendor = values.vendor.clone();
    let saved_zone = values.overrides.timezone.clone();
    let vendors: Vec<(String, String)> = table_options(&VENDORS);
    let models = Arc::new(models);
    let chosen_model = {
        let models = models.clone();
        Memo::new(move |_| {
            let (vendor, model) = (vendor.get(), model_choice.get());
            models
                .iter()
                .find(|m| m.vendor == vendor && m.model == model)
                .cloned()
        })
    };
    // Il select del modello segue il produttore scelto: al cambio di
    // produttore riparte dal modello iniziale (stesso produttore) o dal primo
    // della lista; a un errore tiene la scelta.
    let shown_vendor = StoredValue::new(values.vendor.clone());
    let model = {
        let models = models.clone();
        move || {
            let chosen = vendor.get();
            let error = error.get();
            let options: Vec<(String, String)> = models_of(&models, &chosen)
                .map(|model| (model.to_string(), model.to_string()))
                .collect();
            let first = models_of(&models, &chosen).next().unwrap_or_default();
            if let Some(reset) = model_on_vendor_change(
                &shown_vendor.get_value(),
                &chosen,
                &initial_vendor,
                &initial_model,
                first,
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
        }
    };
    let mut extensions = vec![(String::new(), NO_EXTENSION.to_string())];
    extensions.extend(
        options
            .extensions
            .iter()
            .map(|slot| (slot.number.clone(), slot_label(slot))),
    );
    let transports = table_options(&TRANSPORTS);
    let extra_lines = {
        let extensions = extensions.clone();
        move || {
            let model = chosen_model.get().filter(|m| m.lines > 1)?;
            Some(view! {
                <ExtraLinesField
                    model=model
                    rows=line_rows
                    extensions=extensions.clone()
                    error=field_error(error.get(), "extra_lines")
                />
            })
        }
    };
    let expansion = move || {
        let expansion = chosen_model.get()?.expansion?;
        let options: Vec<(String, String)> = (0..=expansion.max_modules)
            .map(|n| (n.to_string(), format!("{n} × {}", expansion.name)))
            .collect();
        if expansion_choice
            .get_untracked()
            .parse::<u8>()
            .map_or(true, |n| n > expansion.max_modules)
        {
            expansion_choice.set("0".to_string());
        }
        Some(view! {
            <SelectField
                name="expansion_modules"
                label=EXPANSION_LABEL
                options=options
                selected=expansion_choice.get_untracked()
                bind=expansion_choice
                hint=EXPANSION_HINT
                error=field_error(error.get(), "expansion_modules")
            />
        })
    };
    let overrides = move || {
        let mut formats = vec![(String::new(), INHERIT_FROM_TENANT.to_string())];
        formats.extend(table_options(&TIME_FORMATS));
        view! {
            <div class="flex flex-col gap-3 md:col-span-2" data-name="PhoneOverrides">
                <div class="flex flex-col gap-1">
                    <span class="text-sm font-medium">{OVERRIDES_LABEL}</span>
                    <span class="text-xs text-muted-foreground">{OVERRIDES_DESCRIPTION}</span>
                </div>
                <div class="grid gap-4 md:grid-cols-2">
                    <SelectField
                        name="override_language"
                        label=PHONE_LANGUAGE_LABEL
                        options=with_inherit(&LANGUAGES)
                        selected=language_choice.get_untracked()
                        bind=language_choice
                    />
                    <SelectField
                        name="override_timezone"
                        label=PHONE_TIMEZONE_LABEL
                        options=timezone_options(INHERIT_FROM_TENANT, &saved_zone)
                        selected=timezone_choice.get_untracked()
                        bind=timezone_choice
                        error=field_error(error.get(), "overrides")
                    />
                    <SelectField
                        name="override_time_format"
                        label=TIME_FORMAT_LABEL
                        options=formats
                        selected=time_format_choice.get_untracked()
                        bind=time_format_choice
                    />
                    <SelectField
                        name="override_ringtone"
                        label=RINGTONE_LABEL
                        options=with_inherit(&RINGTONES)
                        selected=ringtone_choice.get_untracked()
                        bind=ringtone_choice
                    />
                </div>
            </div>
        }
    };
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
        {expansion}
        {extra_lines}
        {overrides}
    }
    .into_any()
}

/// «Nuovo telefono» (`Phones: Scrittura`); riuscito, porta alla sua pagina.
#[component]
pub fn PhoneNewPage() -> impl IntoView {
    let tenant = path_param("tenant");
    let query = use_query_map().read_untracked();
    let (mac, vendor, model) = (query.get("mac"), query.get("vendor"), query.get("model"));
    let options = {
        let tenant = tenant.clone();
        Resource::new(|| (), move |_| phone_choices(tenant.clone(), String::new()))
    };
    let models = {
        let tenant = tenant.clone();
        Resource::new(|| (), move |_| phone_models(tenant.clone()))
    };
    view! {
        <TenantShell>
            <div class="flex flex-col gap-3">
                <Suspense fallback=Loading>
                    {move || {
                        let tenant = tenant.clone();
                        let (mac, vendor, model) = (mac.clone(), vendor.clone(), model.clone());
                        Suspend::new(async move {
                            match (options.await, models.await) {
                                (Ok(options), Ok(models)) => {
                                    let values = PhoneValues::from_query(mac, vendor, model, &models);
                                    view! { <PhoneNewForm values=values options=options models=models tenant=tenant /> }.into_any()
                                }
                                (Err(error), _) | (_, Err(error)) => {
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
    models: Vec<ModelView>,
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
                    <PhoneFields values=values options=options models=models editing=false error=error />
                </div>
            </SectionCard>
        </ActionForm>
    }
    .into_any()
}

// ---------------------------------------------------------- telefono ----

/// Schede della pagina del telefono: valore dell'URL ed etichetta.
pub const PHONE_TABS: [(&str, &str); 2] = [("telefono", TAB_PHONE), ("tasti", TAB_KEYS)];

/// Avviso dell'esito dall'URL della pagina del telefono.
pub fn phone_notice(outcome: Option<String>) -> Option<&'static str> {
    (outcome.as_deref() == Some("tasti_salvati")).then_some(crate::phones::KEYS_SAVED)
}

/// Pagina del telefono (`Phones: Lettura`; modifica ed eliminazione con
/// `Scrittura`).
#[component]
pub fn PhoneDetailPage() -> impl IntoView {
    let tenant = path_param("tenant");
    let mac = path_param("mac");
    let can_write = current_permissions().phones >= AccessLevel::Scrittura;
    let query = use_query_map().read_untracked();
    let created = query.get("creato").is_some();
    let notice = phone_notice(query.get("esito"));
    let skipped = crate::phones::parse_skipped(query.get("non_copiati").as_deref());
    let tab = if query.get("scheda").as_deref() == Some("tasti") {
        "tasti"
    } else {
        "telefono"
    };
    let title = format!("Telefono {}", format_mac(&mac));
    let detail = {
        let (tenant, mac) = (tenant.clone(), mac.clone());
        Resource::new(|| (), move |_| phone_get(tenant.clone(), mac.clone()))
    };
    let url = {
        let tenant = tenant.clone();
        Resource::new(|| (), move |_| phone_connect_url(tenant.clone()))
    };
    let keys = {
        let (tenant, mac) = (tenant.clone(), mac.clone());
        Resource::new(|| (), move |_| phone_keys(tenant.clone(), mac.clone()))
    };
    let options = can_write.then(|| {
        let (tenant, mac) = (tenant.clone(), mac.clone());
        Resource::new(|| (), move |_| phone_choices(tenant.clone(), mac.clone()))
    });
    let models = can_write.then(|| {
        let tenant = tenant.clone();
        Resource::new(|| (), move |_| phone_models(tenant.clone()))
    });
    view! {
        <TenantShell>
            <div class="flex flex-col gap-3">
                <Suspense fallback=Loading>
                    {move || {
                        let tenant = tenant.clone();
                        let title = title.clone();
                        let skipped = skipped.clone();
                        Suspend::new(async move {
                            let detail = detail.await;
                            let url = url.await;
                            let keys = keys.await;
                            let options = match options {
                                Some(options) => Some(options.await),
                                None => None,
                            };
                            let models = match models {
                                Some(models) => Some(models.await),
                                None => None,
                            };
                            // Il form ha bisogno di interni e catalogo insieme.
                            let options = match (options, models) {
                                (Some(Ok(options)), Some(Ok(models))) => Some(Ok((options, models))),
                                (Some(Err(error)), _) | (_, Some(Err(error))) => Some(Err(error)),
                                _ => None,
                            };
                            match detail {
                                Ok(Some(detail)) => {
                                    view! {
                                        <PhoneEditor
                                            detail=detail
                                            url=url.ok().flatten()
                                            options=options
                                            keys=keys
                                            tenant=tenant
                                            created=created
                                            notice=notice
                                            tab=tab
                                            skipped=skipped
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

/// Pagina di un telefono: schede «Telefono» (modulo con `Scrittura`,
/// altrimenti i dati in sola lettura; accanto avvisi, impostazioni
/// effettive, ultimo scaricamento, «Come collegarlo» e anteprima) e «Tasti».
#[component]
pub fn PhoneEditor(
    detail: PhoneDetailView,
    url: Option<String>,
    options: Option<Result<(PhoneFormOptions, Vec<ModelView>), ManageError>>,
    keys: Result<PhoneKeysView, ManageError>,
    tenant: String,
    #[prop(optional)] created: bool,
    #[prop(optional_no_strip)] notice: Option<&'static str>,
    #[prop(default = "telefono")] tab: &'static str,
    /// Tasti del modello non copiati dall'ultima copia (`?non_copiati=`).
    #[prop(optional)]
    skipped: Vec<KeyErrorRow>,
) -> impl IntoView {
    let mac = format_mac(&detail.phone.mac);
    let title = format!("Telefono {mac}");
    let can_write = options.as_ref().is_some_and(Result::is_ok);
    let notice = notice
        .or(created.then_some(crate::phones::PHONE_SAVED))
        .map(|message| view! { <SuccessNotice message=message /> });
    let dect = keys.as_ref().is_ok_and(|keys| keys.model.dect);
    let side = view! {
        <div class="flex min-w-0 flex-col gap-3 xl:col-start-2 xl:row-span-2 xl:row-start-1">
            <WarningsCard
                warnings=detail.warnings.clone()
                key_warnings=detail.key_warnings.clone()
                missing_firmware=detail.missing_firmware.clone()
            />
            <FirmwareCard detail=detail.clone() />
            <LinesCard lines=detail.lines.clone() />
            <EffectiveCard detail=detail.clone() dect=dect />
            <FetchCard detail=detail.clone() />
            <DirectoryPhoneCard
                last=detail.last_directory.clone()
                urls=detail.directory_urls.clone()
            />
            <ConnectCard url=url />
        </div>
    };
    let preview = view! {
        <PreviewCard
            preview=detail.preview.clone()
            without_template=detail.preview_without_template
        />
    };
    let keys_tab = match keys {
        Ok(view) => view! {
            <KeysTab
                view=view
                tenant=tenant.clone()
                mac=detail.phone.mac.clone()
                can_write=can_write
                skipped=skipped
            />
        }
        .into_any(),
        Err(error) => view! { <ErrorAlert error=error tenant=tenant.clone() /> }.into_any(),
    };
    let tabs = move |phone_tab: AnyView, keys_tab: AnyView| {
        view! {
            <Tabs default_value=tab class="w-full gap-3">
                <TabsList variant=TabsVariant::Line class="w-full flex-wrap justify-start">
                    {PHONE_TABS
                        .iter()
                        .map(|(value, label)| view! { <TabsTrigger value=*value>{*label}</TabsTrigger> })
                        .collect_view()}
                </TabsList>
                <TabsContent value="telefono" class="w-full">
                    {phone_tab}
                </TabsContent>
                <TabsContent value="tasti" class="w-full">
                    {keys_tab}
                </TabsContent>
            </Tabs>
        }
    };
    let (options, models) = match options {
        Some(Ok(pair)) => pair,
        other => {
            let error = other.and_then(Result::err);
            let phone_tab = view! {
                {error.map(|error| view! { <ErrorAlert error=error tenant=tenant.clone() /> })}
                <div class=EDIT_LAYOUT>
                    <div class="flex min-w-0 flex-col gap-3">
                        <PhoneReadCard detail=detail.clone() dect=dect />
                        {preview}
                    </div>
                    {side}
                </div>
            }
            .into_any();
            return view! {
                <PageHeader title=title description=detail.phone.label.clone().unwrap_or_default() />
                {notice}
                {tabs(phone_tab, keys_tab)}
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
        extra_lines: detail.extra_lines.clone(),
        expansion_modules: detail.expansion_modules,
        overrides: detail.overrides.clone(),
    };
    let delete_tenant = tenant.clone();
    let cancel_href = format!("/{tenant}/admin/phones");
    let phone_tab = view! {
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
                            <PhoneFields values=values options=options models=models editing=true error=error />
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
    .into_any();
    view! {
        <EditPageHeader
            title=format!("Modifica telefono {mac}")
            form=FORM
            cancel_href=cancel_href
            pending=pending
            disabled=Signal::derive(move || !hydrated.get())
        />
        {notice}
        {tabs(phone_tab, keys_tab)}
    }
    .into_any()
}

/// Dati del telefono in sola lettura.
#[component]
fn PhoneReadCard(detail: PhoneDetailView, dect: bool) -> impl IntoView {
    let phone = detail.phone;
    let lines = detail
        .extra_lines
        .iter()
        .map(|row| {
            view! {
                <DetailItem label=EXTRA_LINES_LABEL>
                    {format!("{}: {}", line_label(dect, row.line), row.extension)}
                </DetailItem>
            }
        })
        .collect_view();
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
                <DetailItem label=EXPANSION_LABEL>{detail.expansion_modules.to_string()}</DetailItem>
                {lines}
            </dl>
        </SectionCard>
    }
    .into_any()
}

/// Linee effettive del telefono: trasporto, porta e SRTP che il file scrive
/// per ogni linea con un interno (SIP cifrato). Senza linee, niente scheda.
#[component]
fn LinesCard(lines: Vec<crate::server::EffectiveLineRow>) -> impl IntoView {
    use crate::phones::{
        EFFECTIVE_LINES_LABEL, LINE_LABEL, LINE_PORT_LABEL, LINE_SRTP_LABEL, SRTP_LEVELS,
    };
    if lines.is_empty() {
        return ().into_any();
    }
    let columns = vec![
        GridColumn::new("line", LINE_LABEL, 90).primary(),
        GridColumn::new("extension", EXTENSION_LABEL, 130).grow(),
        GridColumn::new("transport", TRANSPORT_LABEL, 110),
        GridColumn::new("port", LINE_PORT_LABEL, 90).class("tabular-nums"),
        GridColumn::new("srtp", LINE_SRTP_LABEL, 140),
    ];
    let cell: CellFn<crate::server::EffectiveLineRow> = Arc::new(
        |row: &crate::server::EffectiveLineRow, column: &'static str| match column {
            "line" => row.line.to_string().into_any(),
            "extension" => row.extension.clone().into_any(),
            "transport" => label_of(&TRANSPORTS, &row.transport).into_any(),
            "port" => row.port.to_string().into_any(),
            _ => label_of(&SRTP_LEVELS, &row.srtp).into_any(),
        },
    );
    view! {
        <SectionCard title=EFFECTIVE_LINES_LABEL>
            <div data-name="EffectiveLines" class="w-full min-w-0">
                <ListGrid
                    label=EFFECTIVE_LINES_LABEL
                    columns=columns
                    rows=Signal::stored(lines)
                    row_key=Arc::new(|row: &crate::server::EffectiveLineRow| row.line.to_string())
                    cell=cell
                    row_href=Arc::new(|_: &crate::server::EffectiveLineRow| None)
                    empty=|| ""
                    unbounded=true
                />
            </div>
        </SectionCard>
    }
    .into_any()
}

/// Avvisi del telefono (nessuno: niente riquadro); quelli dei tasti con la
/// posizione.
#[component]
fn WarningsCard(
    warnings: Vec<String>,
    key_warnings: Vec<KeyWarningRow>,
    missing_firmware: Option<String>,
) -> impl IntoView {
    let key_kinds = [
        "tasto_orfano",
        "linea_senza_interno",
        "modulo_non_montato",
        "codice_coda_senza_code",
    ];
    let warnings: Vec<String> = warnings
        .into_iter()
        .filter(|w| !key_kinds.contains(&w.as_str()))
        .collect();
    if warnings.is_empty() && key_warnings.is_empty() {
        return ().into_any();
    }
    let items = warnings
        .into_iter()
        .map(|warning| {
            let serious = warning != "mai_scaricato";
            let text = match (warning.as_str(), &missing_firmware) {
                ("firmware_mancante", Some(version)) => {
                    crate::phones::firmware_missing_text(version)
                }
                _ => warning_label(&warning),
            };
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
    view! {
        <div data-name="PhoneWarnings" class="flex flex-col gap-2">
            {items}
            <KeyWarnings warnings=key_warnings />
        </div>
    }
    .into_any()
}

/// Riga «Firmware» (desiderato, attuale, Badge di stato, origine) e Badge
/// «File personalizzato» se il modello ne ha uno.
#[component]
fn FirmwareCard(detail: PhoneDetailView) -> impl IntoView {
    use crate::phones::{
        CURRENT_FIRMWARE_LABEL, DESIRED_FIRMWARE_LABEL, FILE_MODES, FILE_TEMPLATE_BADGE,
        FIRMWARE_LABEL, FIRMWARE_SOURCE_LABEL, FIRMWARE_SOURCES, FIRMWARE_STATUS,
        FIRMWARE_STATUS_LABEL, NO_VERSION,
    };
    let firmware = detail.firmware;
    let variant = match firmware.status.as_str() {
        "aggiornato" => BadgeVariant::Success,
        "da_aggiornare" => BadgeVariant::Warning,
        _ => BadgeVariant::Muted,
    };
    let template = (detail.file_template != "none").then(|| {
        let mode = label_of(&FILE_MODES, &detail.file_template);
        view! {
            <div class="flex items-center gap-2" data-name="FileTemplateBadge">
                <Badge variant=BadgeVariant::Info>{FILE_TEMPLATE_BADGE}</Badge>
                <span class="text-xs text-muted-foreground">{mode}</span>
            </div>
        }
    });
    view! {
        <SectionCard title=FIRMWARE_LABEL>
            <div class="flex flex-col gap-3" data-name="FirmwareRow">
                {template}
                <dl class="grid gap-3 sm:grid-cols-2">
                    <DetailItem label=DESIRED_FIRMWARE_LABEL>
                        <span class="font-mono">{firmware.desired.clone().unwrap_or_else(|| NO_VERSION.to_string())}</span>
                    </DetailItem>
                    <DetailItem label=CURRENT_FIRMWARE_LABEL>
                        <span class="font-mono">{firmware.current.clone().unwrap_or_else(|| NO_VERSION.to_string())}</span>
                    </DetailItem>
                    <DetailItem label=FIRMWARE_STATUS_LABEL>
                        <Badge variant=variant>{label_of(&FIRMWARE_STATUS, &firmware.status)}</Badge>
                    </DetailItem>
                    <DetailItem label=FIRMWARE_SOURCE_LABEL>{label_of(&FIRMWARE_SOURCES, &firmware.source)}</DetailItem>
                </dl>
            </div>
        </SectionCard>
    }
    .into_any()
}

/// Impostazioni che il file scrive (override, poi tenant, poi predefinito),
/// con quello che il produttore non riceve.
#[component]
fn EffectiveCard(detail: PhoneDetailView, dect: bool) -> impl IntoView {
    let effective = detail.effective;
    let notes = settings_notes(&detail.phone.vendor, dect)
        .into_iter()
        .map(|note| view! { <p class="text-xs text-muted-foreground">{note}</p> })
        .collect_view();
    view! {
        <SectionCard title=EFFECTIVE_LABEL>
            <div class="flex flex-col gap-3" data-name="EffectiveSettings">
                <dl class="grid gap-3 sm:grid-cols-2">
                    <DetailItem label=PHONE_LANGUAGE_LABEL>{label_of(&LANGUAGES, &effective.language)}</DetailItem>
                    <DetailItem label=PHONE_TIMEZONE_LABEL>
                        <span class="font-mono">{effective.timezone.clone()}</span>
                    </DetailItem>
                    <DetailItem label=TIME_FORMAT_LABEL>{time_format_label(&effective.time_format)}</DetailItem>
                    <DetailItem label=RINGTONE_LABEL>{label_of(&RINGTONES, &effective.ringtone)}</DetailItem>
                </dl>
                {notes}
            </div>
        </SectionCard>
    }
    .into_any()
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
                {refused
                    .reason
                    .map(|reason| {
                        view! {
                            <span class="block text-muted-foreground" data-name="LastRefusedReason">
                                {crate::phones::refused_reason_label(&reason)}
                            </span>
                        }
                    })}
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
fn PreviewCard(preview: String, without_template: bool) -> impl IntoView {
    let note = without_template.then(|| {
        view! {
            <Alert attr:role="status" attr:data-name="PreviewWithoutTemplate">
                <AlertDescription>{PREVIEW_WITHOUT_TEMPLATE}</AlertDescription>
            </Alert>
        }
    });
    view! {
        <SectionCard
            title=PREVIEW_LABEL
            description="Il file che il telefono scarica, con la password e il token nascosti."
        >
            <div class="flex flex-col gap-2">
                {note}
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
            model_on_vendor_change("snom", "snom", "yealink", "T54W", "D713"),
            None
        );
        assert_eq!(
            model_on_vendor_change("yealink", "yealink", "yealink", "T54W", "T31P"),
            None
        );
    }

    #[test]
    fn model_follows_a_vendor_change() {
        assert_eq!(
            model_on_vendor_change("yealink", "snom", "yealink", "T54W", "D713").as_deref(),
            Some("D713")
        );
        assert_eq!(
            model_on_vendor_change("snom", "yealink", "yealink", "T54W", "T31P").as_deref(),
            Some("T54W")
        );
    }
}
