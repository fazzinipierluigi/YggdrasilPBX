//! Pagine della rubrica del tenant (`/{t}/admin/contacts`, Fase 3, pezzo 6).
//! - **Elenco** (`Contacts: Elenco`) con tre schede: «Contatti» (ricerca con
//!   attesa di 300 ms, Data Grid, paginazione, selezione multipla e
//!   cancellazione con AlertDialog), «Importa ed esporta» e «Impostazioni»
//!   (`Lettura`; l'importazione e il salvataggio con `Scrittura`).
//! - **Nuovo contatto** (`Scrittura`) e **modifica** (`Lettura`, salvataggio
//!   con `Scrittura`): nome, azienda, email, note e fino a otto numeri.
//!
//! Email e note arrivano dal server solo a chi ha `Lettura`: qui non c'è
//! nessuna scelta da fare, la colonna Email compare solo se la vista le
//! porta. Il file da importare parte dal browser verso la REST
//! (`POST /{t}/contacts/import`) con una richiesta XHR, come il caricamento
//! degli audio; l'esportazione è un link alla REST.

use crate::components::ui::alert::{Alert, AlertDescription};
use crate::components::ui::alert_dialog::{
    AlertDialog, AlertDialogBody, AlertDialogClose, AlertDialogContent, AlertDialogDescription,
    AlertDialogFooter, AlertDialogHeader, AlertDialogTitle, AlertDialogTrigger,
};
use crate::components::ui::badge::{Badge, BadgeVariant};
use crate::components::ui::button::{Button, ButtonSize, ButtonVariant};
use crate::components::ui::checkbox::Checkbox;
use crate::components::ui::dialog::use_dialog_trigger_id;
use crate::components::ui::field::{Field, FieldDescription, FieldError, FieldLabel};
use crate::components::ui::input::{Input, InputType};
use crate::components::ui::progress::Progress;
use crate::components::ui::radio_button::{RadioGroup, RadioGroupItem};
use crate::components::ui::select_native::SelectNative;
use crate::components::ui::table::{
    Table, TableBody, TableCell, TableHead, TableHeader, TableRow, TableWrapper,
};
use crate::components::ui::tabs::{Tabs, TabsContent, TabsList, TabsTrigger, TabsVariant};
use crate::components::ui::textarea::Textarea;
use crate::contacts::{
    self as texts, CallerNameMode, ImportMode, NumberType, caller_name_label, number_type_label,
};
use crate::pages::manage::{
    EditPageHeader, EmptyState, ErrorAlert, FORM_GRID, GridColumn, ListGrid, Loading, NewButton,
    NoScriptNotice, RowEditButton, SectionCard, TextField, Toast, encode_query, field_error,
    general_error, link_button_class, use_hydrated,
};
use crate::pages::{PageHeader, TenantShell, path_param};
use crate::personal_contacts as personal;
use crate::server::{
    AccessLevel, ContactDetail, ContactForm, ContactRow, ContactSettingsView, ContactsSettingsSave,
    ContactsView, ImportSummary, ManageError, NumberView, contact_delete, contact_get,
    contact_lookup, contact_save, contacts_delete, contacts_list, contacts_settings,
    current_permissions, is_manage_message, personal_contact_delete, personal_contact_lookup,
    personal_contact_save, personal_contacts_delete, personal_contacts_delete_all,
    personal_contacts_list,
};
use icons::BookUser;
use leptos::prelude::*;
use leptos_router::hooks::use_query_map;
use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;
use wasm_bindgen::JsCast;
use wasm_bindgen::closure::Closure;

/// Schede della pagina: valore dell'URL ed etichetta.
pub const TABS: [(&str, &str); 3] = [
    ("contatti", texts::TAB_CONTACTS),
    ("importa", texts::TAB_IMPORT_EXPORT),
    ("impostazioni", texts::TAB_SETTINGS),
];

/// Di chi sono i contatti di una pagina: della rubrica condivisa del tenant
/// o personali dell'utente (Fase 3, pezzo 7). Le pagine personali riusano
/// gli stessi componenti con le server function e i percorsi propri.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Scope {
    #[default]
    Shared,
    Personal,
}

impl Scope {
    /// Percorso dell'elenco.
    pub fn list_path(self, tenant: &str) -> String {
        match self {
            Scope::Shared => format!("/{tenant}/admin/contacts"),
            Scope::Personal => format!("/{tenant}/admin/me/contacts"),
        }
    }

    /// Percorso del contatto `id`.
    pub fn detail_path(self, tenant: &str, id: &str) -> String {
        format!("{}/{id}", self.list_path(tenant))
    }

    /// Percorso del modulo nuovo.
    pub fn new_path(self, tenant: &str) -> String {
        format!("{}/new", self.list_path(tenant))
    }

    fn new_label(self) -> &'static str {
        match self {
            Scope::Shared => texts::NEW_CONTACT,
            Scope::Personal => personal::NEW_CONTACT,
        }
    }

    fn back_label(self) -> &'static str {
        match self {
            Scope::Shared => texts::BACK_TO_LIST,
            Scope::Personal => personal::BACK_TO_LIST,
        }
    }

    fn delete_description(self) -> &'static str {
        match self {
            Scope::Shared => texts::DELETE_DESCRIPTION,
            Scope::Personal => personal::DELETE_DESCRIPTION,
        }
    }

    fn no_contacts(self) -> &'static str {
        match self {
            Scope::Shared => texts::NO_CONTACTS,
            Scope::Personal => personal::NO_CONTACTS,
        }
    }

    fn title(self) -> &'static str {
        match self {
            Scope::Shared => texts::PAGE_TITLE,
            Scope::Personal => personal::PAGE_TITLE,
        }
    }

    fn import_file_hint(self) -> &'static str {
        match self {
            Scope::Shared => texts::IMPORT_FILE_HINT,
            Scope::Personal => personal::IMPORT_FILE_HINT,
        }
    }

    fn mode_add_hint(self) -> &'static str {
        match self {
            Scope::Shared => texts::IMPORT_MODE_ADD_HINT,
            Scope::Personal => personal::IMPORT_MODE_ADD_HINT,
        }
    }

    fn mode_replace_hint(self) -> &'static str {
        match self {
            Scope::Shared => texts::IMPORT_MODE_REPLACE_HINT,
            Scope::Personal => personal::IMPORT_MODE_REPLACE_HINT,
        }
    }

    fn export_hint(self) -> &'static str {
        match self {
            Scope::Shared => texts::EXPORT_HINT,
            Scope::Personal => personal::EXPORT_HINT,
        }
    }

    fn replace_confirm(self) -> &'static str {
        match self {
            Scope::Shared => texts::REPLACE_CONFIRM,
            Scope::Personal => personal::REPLACE_CONFIRM,
        }
    }

    fn replace_confirm_description(self) -> &'static str {
        match self {
            Scope::Shared => texts::REPLACE_CONFIRM_DESCRIPTION,
            Scope::Personal => personal::REPLACE_CONFIRM_DESCRIPTION,
        }
    }

    fn replace_removes(self, deleted: u64) -> String {
        match self {
            Scope::Shared => texts::replace_removes_text(deleted),
            Scope::Personal => personal::replace_removes_text(deleted),
        }
    }

    fn file_error(self, size: u64) -> Option<&'static str> {
        match self {
            Scope::Shared => texts::import_file_error(size),
            Scope::Personal => personal::import_file_error(size),
        }
    }

    /// Indirizzo REST dell'esportazione.
    fn export_href(self, tenant: &str, query: &str) -> String {
        match self {
            Scope::Shared => export_href(tenant, query),
            Scope::Personal => personal_export_href(tenant, query),
        }
    }

    /// Indirizzo REST dell'importazione.
    fn import_href(self, tenant: &str, mode: ImportMode, dry_run: bool) -> String {
        match self {
            Scope::Shared => import_href(tenant, mode, dry_run),
            Scope::Personal => personal_import_href(tenant, mode, dry_run),
        }
    }
}

/// La scheda dall'URL (`?scheda=…`), fra quelle visibili; la prima se manca.
pub fn tab_of(value: Option<String>, with_read: bool) -> &'static str {
    value
        .and_then(|value| {
            TABS.iter()
                .find(|(tab, _)| *tab == value && (with_read || *tab == "contatti"))
                .map(|(tab, _)| *tab)
        })
        .unwrap_or(TABS[0].0)
}

/// Avviso dell'esito dall'URL (`?esito=…`): solo valori noti, testo fisso.
pub fn contacts_notice(outcome: Option<String>) -> Option<&'static str> {
    match outcome.as_deref()? {
        "salvato" => Some(texts::CONTACT_SAVED),
        "cancellato" => Some(texts::CONTACT_DELETED),
        _ => None,
    }
}

/// Pagina dell'URL (`?pagina=…`, da 1), come indice da 0.
fn page_of(value: Option<String>) -> u64 {
    value
        .and_then(|value| value.parse::<u64>().ok())
        .map_or(0, |page| page.saturating_sub(1))
}

/// Indirizzo REST dell'esportazione, con la ricerca se c'è.
pub fn export_href(tenant: &str, query: &str) -> String {
    let query = query.trim();
    if query.is_empty() {
        format!("/{tenant}/contacts/export")
    } else {
        format!("/{tenant}/contacts/export?q={}", encode_query(query))
    }
}

/// Indirizzo REST dell'importazione.
pub fn import_href(tenant: &str, mode: ImportMode, dry_run: bool) -> String {
    format!(
        "/{tenant}/contacts/import?mode={}&dry_run={dry_run}",
        mode.value()
    )
}

/// Indirizzo REST dell'esportazione dei contatti personali.
pub fn personal_export_href(tenant: &str, query: &str) -> String {
    let query = query.trim();
    if query.is_empty() {
        format!("/{tenant}/me/contacts/export")
    } else {
        format!("/{tenant}/me/contacts/export?q={}", encode_query(query))
    }
}

/// Indirizzo REST dell'importazione dei contatti personali.
pub fn personal_import_href(tenant: &str, mode: ImportMode, dry_run: bool) -> String {
    format!(
        "/{tenant}/me/contacts/import?mode={}&dry_run={dry_run}",
        mode.value()
    )
}

/// Data di una ricerca nella forma `AAAA-MM-GG hh:mm:ss UTC`.
fn last_hit_label(value: &str) -> String {
    match (value.get(..10), value.get(11..19)) {
        (Some(day), Some(time)) => format!("{day} {time} UTC"),
        _ => value.to_string(),
    }
}

// ----------------------------------------------------------- elenco ----

/// Pagina «Rubrica» (`Contacts: Elenco`).
#[component]
pub fn ContactsPage() -> impl IntoView {
    let tenant = path_param("tenant");
    let level = current_permissions().contacts;
    let with_read = level >= AccessLevel::Lettura;
    let can_write = level >= AccessLevel::Scrittura;
    let query = use_query_map().read_untracked();
    let notice = contacts_notice(query.get("esito"));
    let tab = tab_of(query.get("scheda"), with_read);
    let initial_q = query.get("q").unwrap_or_default();
    let initial_page = page_of(query.get("pagina"));
    let settings = with_read.then(|| {
        let tenant = tenant.clone();
        Resource::new(|| (), move |_| contacts_settings(tenant.clone()))
    });
    let actions = can_write.then(|| {
        view! { <NewButton href=format!("/{tenant}/admin/contacts/new") label=texts::NEW_CONTACT /> }
            .into_any()
    });
    let search = RwSignal::new(initial_q.clone());
    let body = match settings {
        None => view! {
            <ContactsTab
                tenant=tenant.clone()
                can_write=can_write
                initial_q=initial_q
                initial_page=initial_page
                search=search
            />
        }
        .into_any(),
        Some(settings) => {
            let tenant = tenant.clone();
            view! {
                <Suspense fallback=Loading>
                    {move || {
                        let (tenant, initial_q) = (tenant.clone(), initial_q.clone());
                        Suspend::new(async move {
                            let settings = settings.await;
                            view! {
                                <ContactsTabs
                                    tab=tab
                                    tenant=tenant
                                    can_write=can_write
                                    initial_q=initial_q
                                    initial_page=initial_page
                                    search=search
                                    settings=settings
                                />
                            }
                        })
                    }}
                </Suspense>
            }
            .into_any()
        }
    };
    view! {
        <TenantShell>
            <div class="flex w-full min-w-0 flex-col gap-3">
                <PageHeader
                    title=texts::PAGE_TITLE
                    description=texts::PAGE_DESCRIPTION
                    actions=actions
                />
                {notice.map(|message| view! { <Toast message=message /> })}
                <NoScriptNotice />
                {body}
            </div>
        </TenantShell>
    }
    .into_any()
}

/// Le tre schede di chi ha `Lettura`.
#[component]
fn ContactsTabs(
    tab: &'static str,
    tenant: String,
    can_write: bool,
    initial_q: String,
    initial_page: u64,
    search: RwSignal<String>,
    settings: Result<ContactSettingsView, ManageError>,
) -> impl IntoView {
    let settings = match settings {
        Ok(view) => {
            view! { <SettingsTab view=view tenant=tenant.clone() can_write=can_write /> }.into_any()
        }
        Err(error) => view! { <ErrorAlert error=error tenant=tenant.clone() /> }.into_any(),
    };
    let import_tenant = tenant.clone();
    view! {
        <Tabs default_value=tab class="w-full gap-3">
            <TabsList variant=TabsVariant::Line class="w-full flex-wrap justify-start">
                {TABS
                    .iter()
                    .map(|(value, label)| view! { <TabsTrigger value=*value>{*label}</TabsTrigger> })
                    .collect_view()}
            </TabsList>
            <TabsContent value="contatti" class="w-full">
                <ContactsTab
                    tenant=tenant.clone()
                    can_write=can_write
                    initial_q=initial_q
                    initial_page=initial_page
                    search=search
                />
            </TabsContent>
            <TabsContent value="importa" class="w-full">
                <ImportExportTab tenant=import_tenant can_write=can_write search=search />
            </TabsContent>
            <TabsContent value="impostazioni" class="w-full">
                {settings}
            </TabsContent>
        </Tabs>
    }
    .into_any()
}

/// Colonne della griglia dei contatti.
fn contact_columns(can_write: bool, details: bool) -> Vec<GridColumn> {
    let mut columns = Vec::new();
    if can_write {
        columns.push(GridColumn::new("select", "", 44));
    }
    columns.push(
        GridColumn::new("name", texts::COLUMN_NAME, 220)
            .primary()
            .pinned(),
    );
    columns.push(GridColumn::new("company", texts::COLUMN_COMPANY, 180).hideable());
    columns.push(GridColumn::new("numbers", texts::COLUMN_NUMBERS, 320).grow());
    if details {
        columns.push(GridColumn::new("email", texts::COLUMN_EMAIL, 220).hideable());
    }
    columns
}

/// I numeri di una riga: il tipo in un Badge e il numero.
fn numbers_cell(row: &ContactRow) -> AnyView {
    if row.numbers.is_empty() {
        return view! { <span class="text-muted-foreground">"—"</span> }.into_any();
    }
    row.numbers
        .clone()
        .into_iter()
        .map(|number| {
            view! {
                <span class="inline-flex items-center gap-1.5">
                    <Badge variant=BadgeVariant::Outline>{number_type_label(number.r#type)}</Badge>
                    <span class="font-mono">{number.number}</span>
                </span>
            }
        })
        .collect_view()
        .into_any()
}

/// Scheda «Contatti».
#[component]
pub fn ContactsTab(
    tenant: String,
    can_write: bool,
    initial_q: String,
    initial_page: u64,
    /// La ricerca applicata (la usa anche l'esportazione).
    search: RwSignal<String>,
    #[prop(default = Scope::Shared)] scope: Scope,
) -> impl IntoView {
    let hydrated = use_hydrated();
    let typed = RwSignal::new(initial_q);
    let page = RwSignal::new(initial_page);
    let reload = RwSignal::new(0u32);
    let selected = RwSignal::new(HashSet::<String>::new());
    let toast = RwSignal::new(None::<String>);
    let delete = Action::new(move |input: &(String, String)| {
        let (tenant, ids) = input.clone();
        async move {
            match scope {
                Scope::Shared => contacts_delete(tenant, ids).await,
                Scope::Personal => personal_contacts_delete(tenant, ids).await,
            }
        }
    });
    let total = RwSignal::new(0u64);
    let timer = StoredValue::new(None::<leptos::leptos_dom::helpers::TimeoutHandle>);
    // Ricerca: si applica 300 ms dopo l'ultimo tasto (solo nel browser).
    Effect::new(move |previous: Option<()>| {
        let value = typed.get();
        if previous.is_none() {
            return;
        }
        if let Some(handle) = timer.get_value() {
            handle.clear();
        }
        let handle = leptos::leptos_dom::helpers::set_timeout_with_handle(
            move || {
                if search.get_untracked() != value {
                    search.set(value.clone());
                    page.set(0);
                    selected.update(HashSet::clear);
                }
            },
            Duration::from_millis(u64::from(texts::SEARCH_DELAY_MS)),
        );
        timer.set_value(handle.ok());
    });
    let data = {
        let tenant = tenant.clone();
        Resource::new(
            move || (search.get(), page.get(), reload.get()),
            move |(q, page, _)| {
                let tenant = tenant.clone();
                async move {
                    match scope {
                        Scope::Shared => contacts_list(tenant, q, page).await,
                        Scope::Personal => personal_contacts_list(tenant, q, page).await,
                    }
                }
            },
        )
    };
    Effect::new(move |_| {
        if let Some(Ok(view)) = data.get() {
            total.set(view.total);
        }
    });
    Effect::new(move |_| {
        if let Some(result) = delete.value().get() {
            match result {
                Ok(count) => {
                    toast.set(Some(texts::deleted_text(count)));
                    selected.update(HashSet::clear);
                    reload.update(|n| *n += 1);
                }
                Err(error) => toast.set(Some(error.sanitized().message)),
            }
        }
    });
    let confirm_tenant = tenant.clone();
    let confirm = move |_| {
        let ids: Vec<String> = selected.with(|ids| ids.iter().cloned().collect());
        delete.dispatch((confirm_tenant.clone(), ids.join(",")));
    };
    let count = move || selected.with(HashSet::len);
    let delete_tool = can_write.then(|| {
        view! {
            <AlertDialog>
                <AlertDialogTrigger variant=ButtonVariant::Outline size=ButtonSize::Sm class="shrink-0">
                    {texts::DELETE_SELECTED}
                    {move || (count() > 0).then(|| format!(" ({})", count()))}
                </AlertDialogTrigger>
                <AlertDialogContent class="max-w-lg">
                    <AlertDialogBody>
                        <AlertDialogHeader>
                            <AlertDialogTitle>
                                {move || {
                                    if count() == 0 {
                                        texts::NO_SELECTION.to_string()
                                    } else {
                                        texts::delete_selected_question(count())
                                    }
                                }}
                            </AlertDialogTitle>
                            <AlertDialogDescription>{scope.delete_description()}</AlertDialogDescription>
                        </AlertDialogHeader>
                        <AlertDialogFooter>
                            <AlertDialogClose>{texts::CANCEL}</AlertDialogClose>
                            <Button
                                variant=ButtonVariant::Destructive
                                attr:data-dialog-close=use_dialog_trigger_id()
                                attr:disabled=move || !hydrated.get() || count() == 0 || delete.pending().get()
                                on:click=confirm.clone()
                            >
                                {texts::DELETE_CONTACT}
                            </Button>
                        </AlertDialogFooter>
                    </AlertDialogBody>
                </AlertDialogContent>
            </AlertDialog>
        }
    });
    let delete_all = Action::new(move |tenant: &String| {
        let tenant = tenant.clone();
        async move { personal_contacts_delete_all(tenant).await }
    });
    Effect::new(move |_| {
        if let Some(result) = delete_all.value().get() {
            match result {
                Ok(count) => {
                    toast.set(Some(personal::delete_all_done(count)));
                    selected.update(HashSet::clear);
                    reload.update(|n| *n += 1);
                }
                Err(error) => toast.set(Some(error.sanitized().message)),
            }
        }
    });
    let delete_all_tenant = tenant.clone();
    let delete_all_tool = (scope == Scope::Personal).then(|| {
        view! {
            <AlertDialog>
                <AlertDialogTrigger variant=ButtonVariant::Outline size=ButtonSize::Sm class="shrink-0">
                    {personal::DELETE_ALL}
                </AlertDialogTrigger>
                <AlertDialogContent class="max-w-lg">
                    <AlertDialogBody>
                        <AlertDialogHeader>
                            <AlertDialogTitle>
                                {move || personal::delete_all_confirm(total.get())}
                            </AlertDialogTitle>
                            <AlertDialogDescription>{personal::DELETE_ALL_DESCRIPTION}</AlertDialogDescription>
                        </AlertDialogHeader>
                        <AlertDialogFooter>
                            <AlertDialogClose>{texts::CANCEL}</AlertDialogClose>
                            <Button
                                variant=ButtonVariant::Destructive
                                attr:data-dialog-close=use_dialog_trigger_id()
                                attr:disabled=move || !hydrated.get() || total.get() == 0 || delete_all.pending().get()
                                on:click=move |_| {
                                    delete_all.dispatch(delete_all_tenant.clone());
                                }
                            >
                                {personal::DELETE_ALL_ACTION}
                            </Button>
                        </AlertDialogFooter>
                    </AlertDialogBody>
                </AlertDialogContent>
            </AlertDialog>
        }
    });
    let grid_tenant = tenant.clone();
    view! {
        <div class="flex w-full min-w-0 flex-col gap-3" data-name="ContactsTab">
            {move || toast.get().map(|message| view! { <Toast message=message /> })}
            <div class="flex flex-wrap items-center gap-2">
                <form
                    method="get"
                    role="search"
                    class="w-full max-w-sm"
                    on:submit=|event| event.prevent_default()
                >
                    <label for="contacts-search" class="sr-only">
                        {texts::SEARCH_LABEL}
                    </label>
                    <Input
                        id="contacts-search"
                        name="q"
                        r#type=InputType::Search
                        placeholder=texts::SEARCH_PLACEHOLDER
                        autocomplete="off"
                        bind_value=typed
                        attr:value=typed.get_untracked()
                        attr:maxlength="100"
                    />
                </form>
                {delete_tool}
                {delete_all_tool}
            </div>
            <Transition fallback=Loading>
                {move || {
                    let tenant = grid_tenant.clone();
                    data.get().map(|result| match result {
                        Ok(view) => {
                            view! {
                                <ContactsList
                                    view=view
                                    tenant=tenant
                                    can_write=can_write
                                    page=page
                                    selected=selected
                                    scope=scope
                                />
                            }
                                .into_any()
                        }
                        Err(error) => view! { <ErrorAlert error=error tenant=tenant /> }.into_any(),
                    })
                }}
            </Transition>
        </div>
    }
    .into_any()
}

/// La griglia di una pagina dell'elenco con la paginazione.
#[component]
fn ContactsList(
    view: ContactsView,
    tenant: String,
    can_write: bool,
    page: RwSignal<u64>,
    selected: RwSignal<HashSet<String>>,
    scope: Scope,
) -> impl IntoView {
    let can_open =
        scope == Scope::Personal || current_permissions().contacts >= AccessLevel::Lettura;
    if view.rows.is_empty() {
        let searching = !view.rows.is_empty() || view.total == 0 && view.page > 0;
        let description = if searching {
            texts::NO_RESULTS
        } else {
            scope.no_contacts()
        };
        let action = can_write.then(|| {
            view! { <NewButton href=scope.new_path(&tenant) label=scope.new_label() /> }.into_any()
        });
        return view! {
            <EmptyState
                title=scope.title()
                description=description
                icon=view! { <BookUser /> }.into_any()
                action=action
            />
        }
        .into_any();
    }
    let ids: Vec<String> = view.rows.iter().map(|row| row.id.clone()).collect();
    let all_selected = {
        let ids = ids.clone();
        Signal::derive(move || selected.with(|chosen| ids.iter().all(|id| chosen.contains(id))))
    };
    let toggle_all = {
        let ids = ids.clone();
        Callback::new(move |on: bool| {
            selected.update(|chosen| {
                for id in &ids {
                    if on {
                        chosen.insert(id.clone());
                    } else {
                        chosen.remove(id);
                    }
                }
            });
        })
    };
    let detail = {
        let tenant = tenant.clone();
        move |row: &ContactRow| scope.detail_path(&tenant, &row.id)
    };
    let row_href = {
        let detail = detail.clone();
        Arc::new(move |row: &ContactRow| can_open.then(|| detail(row)))
    };
    let actions: Option<crate::pages::manage::RowFn<ContactRow, AnyView>> = can_open.then(|| {
        Arc::new(move |row: &ContactRow| view! { <RowEditButton href=detail(row) /> }.into_any())
            as crate::pages::manage::RowFn<ContactRow, AnyView>
    });
    let cell = Arc::new(move |row: &ContactRow, column: &'static str| match column {
        "select" => {
            let id = row.id.clone();
            let checked = {
                let id = id.clone();
                Signal::derive(move || selected.with(|chosen| chosen.contains(&id)))
            };
            let id = row.id.clone();
            view! {
                <Checkbox
                    checked=checked
                    aria_label=format!("Seleziona {}", row.label)
                    on_checked_change=Callback::new(move |on: bool| {
                        selected.update(|chosen| {
                            if on {
                                chosen.insert(id.clone());
                            } else {
                                chosen.remove(&id);
                            }
                        });
                    })
                />
            }
            .into_any()
        }
        "name" => row.label.clone().into_any(),
        "company" => row.company.clone().into_any(),
        "numbers" => numbers_cell(row),
        _ => row.email.clone().into_any(),
    });
    let first = page.get_untracked();
    let has_next = (first + 1) * view.page_size < view.total;
    let summary = texts::page_text(view.page, view.page_size, view.total);
    let total = texts::total_text(view.total);
    view! {
        <div class="flex w-full min-w-0 flex-col gap-3" data-name="ContactsGrid">
            <div class="flex flex-wrap items-center justify-between gap-2 text-sm text-muted-foreground">
                <span data-name="ListCount">{total}</span>
                {can_write
                    .then(|| {
                        view! {
                            <span class="inline-flex items-center gap-2">
                                <Checkbox
                                    checked=all_selected
                                    aria_label=texts::SELECT_ALL
                                    on_checked_change=toggle_all
                                />
                                {texts::SELECT_ALL}
                            </span>
                        }
                    })}
            </div>
            <ListGrid
                label=scope.title()
                columns=contact_columns(can_write, view.details_visible)
                rows=Signal::stored(view.rows)
                row_key=Arc::new(|row: &ContactRow| row.id.clone())
                cell=cell
                row_href=row_href
                actions=actions.unwrap_or_else(|| Arc::new(|_: &ContactRow| ().into_any()))
                empty=|| texts::NO_RESULTS
                unbounded=true
            />
            <div class="flex items-center justify-between gap-2">
                <span class="text-sm text-muted-foreground">{summary}</span>
                <div class="flex gap-2">
                    <Button
                        variant=ButtonVariant::Outline
                        size=ButtonSize::Sm
                        attr:disabled=move || page.get() == 0
                        on:click=move |_| page.update(|page| *page = page.saturating_sub(1))
                    >
                        {texts::PREVIOUS_PAGE}
                    </Button>
                    <Button
                        variant=ButtonVariant::Outline
                        size=ButtonSize::Sm
                        attr:disabled=!has_next
                        on:click=move |_| page.update(|page| *page += 1)
                    >
                        {texts::NEXT_PAGE}
                    </Button>
                </div>
            </div>
        </div>
    }
    .into_any()
}

// -------------------------------------------------- importa ed esporta ----

/// Stato dell'invio del file.
#[derive(Debug, Clone, PartialEq)]
enum Upload {
    Idle,
    Sending,
    Failed(String),
    /// Anteprima riuscita (nulla scritto), con il modo con cui è stata fatta.
    Preview(ImportMode, ImportSummary),
    /// Importazione finita.
    Done(ImportSummary),
}

/// Messaggio per un esito HTTP senza riepilogo.
fn upload_failure(status: u16, body: &str) -> String {
    let known = serde_json::from_str::<serde_json::Value>(body)
        .ok()
        .and_then(|value| value["message"].as_str().map(str::to_string))
        .filter(|message| is_manage_message(message));
    match status {
        413 => known.unwrap_or_else(|| texts::UPLOAD_TOO_LARGE.to_string()),
        401 | 403 => texts::UPLOAD_EXPIRED.to_string(),
        _ => known.unwrap_or_else(|| texts::IMPORT_FAILED.to_string()),
    }
}

/// Invia il file alla REST (corpo CSV) e ne legge il riepilogo.
fn send_import(
    url: String,
    file: web_sys::File,
    dry_run: bool,
    mode: ImportMode,
    state: RwSignal<Upload>,
) {
    let fail = move |text: String| state.set(Upload::Failed(text));
    let Ok(request) = web_sys::XmlHttpRequest::new() else {
        fail(upload_failure(0, ""));
        return;
    };
    if request.open("POST", &url).is_err()
        || request
            .set_request_header("Content-Type", "text/csv")
            .is_err()
    {
        fail(upload_failure(0, ""));
        return;
    }
    let finished = request.clone();
    let on_done = Closure::<dyn FnMut()>::new(move || {
        let status = finished.status().unwrap_or(0);
        let body = finished.response_text().ok().flatten().unwrap_or_default();
        let summary = serde_json::from_str::<ImportSummary>(&body).ok();
        match (status, summary) {
            (200 | 422, Some(summary)) if status == 200 || !summary.errors.is_empty() => {
                if dry_run {
                    state.set(Upload::Preview(mode, summary));
                } else if summary.errors.is_empty() {
                    state.set(Upload::Done(summary));
                } else {
                    state.set(Upload::Preview(mode, summary));
                }
            }
            _ => state.set(Upload::Failed(upload_failure(status, &body))),
        }
    });
    request.set_onloadend(Some(on_done.as_ref().unchecked_ref()));
    on_done.forget();
    state.set(Upload::Sending);
    if request.send_with_opt_blob(Some(&file)).is_err() {
        fail(upload_failure(0, ""));
    }
}

/// Scheda «Importa ed esporta».
#[component]
pub fn ImportExportTab(
    tenant: String,
    can_write: bool,
    search: RwSignal<String>,
    #[prop(default = Scope::Shared)] scope: Scope,
) -> impl IntoView {
    let hydrated = use_hydrated();
    let state = RwSignal::new(Upload::Idle);
    let mode = RwSignal::new(ImportMode::Aggiungi.value().to_string());
    let input = NodeRef::<leptos::html::Input>::new();
    let current_mode =
        move || ImportMode::from_value(&mode.get_untracked()).unwrap_or(ImportMode::Aggiungi);
    // Cambiare il modo invalida l'anteprima fatta con l'altro.
    Effect::new(move |_| {
        let value = mode.get();
        state.update(|state| {
            if let Upload::Preview(done, _) = state
                && done.value() != value
            {
                *state = Upload::Idle;
            }
        });
    });
    let chosen_file = move || -> Option<web_sys::File> {
        let file = input.get()?.files()?.get(0)?;
        if let Some(problem) = scope.file_error(file.size() as u64) {
            state.set(Upload::Failed(problem.to_string()));
            return None;
        }
        Some(file)
    };
    let preview_tenant = tenant.clone();
    let preview = move |_| {
        let Some(file) = chosen_file() else {
            if state.get_untracked() == Upload::Idle {
                state.set(Upload::Failed(texts::NO_FILE.to_string()));
            }
            return;
        };
        let mode = current_mode();
        send_import(
            scope.import_href(&preview_tenant, mode, true),
            file,
            true,
            mode,
            state,
        );
    };
    let import_tenant = tenant.clone();
    let import = move |_| {
        let Some(file) = chosen_file() else {
            return;
        };
        let mode = current_mode();
        send_import(
            scope.import_href(&import_tenant, mode, false),
            file,
            false,
            mode,
            state,
        );
    };
    // Un'anteprima senza errori abilita «Importa».
    let importable = Signal::derive(
        move || matches!(state.get(), Upload::Preview(_, ref summary) if summary.errors.is_empty()),
    );
    let removes = Signal::derive(move || match state.get() {
        Upload::Preview(_, summary) => summary.deleted,
        _ => 0,
    });
    let replacing = Signal::derive(move || mode.get() == ImportMode::Sostituisci.value());
    let sending = Signal::derive(move || state.get() == Upload::Sending);
    let import_card = can_write.then(|| {
        view! {
            <SectionCard title=texts::IMPORT_CARD>
                <div class="flex flex-col gap-4" data-name="ContactsImport">
                    <Field class="gap-2">
                        <FieldLabel html_for="contacts-import-file">{texts::IMPORT_FILE}</FieldLabel>
                        <Input
                            id="contacts-import-file"
                            r#type=InputType::File
                            node_ref=input
                            attr:accept=".csv,.txt,text/csv"
                            on:change=move |_| state.set(Upload::Idle)
                        />
                        <FieldDescription class="text-xs">{scope.import_file_hint()}</FieldDescription>
                    </Field>
                    <Field class="gap-2">
                        <FieldLabel>{texts::IMPORT_MODE_LABEL}</FieldLabel>
                        <RadioGroup value=mode>
                            <label class="flex items-start gap-2 text-sm">
                                <RadioGroupItem value=ImportMode::Aggiungi.value() id="contacts-mode-add" />
                                <span class="flex flex-col">
                                    <span class="font-medium">{texts::IMPORT_MODE_ADD}</span>
                                    <span class="text-xs text-muted-foreground">{scope.mode_add_hint()}</span>
                                </span>
                            </label>
                            <label class="flex items-start gap-2 text-sm">
                                <RadioGroupItem value=ImportMode::Sostituisci.value() id="contacts-mode-replace" />
                                <span class="flex flex-col">
                                    <span class="font-medium">{texts::IMPORT_MODE_REPLACE}</span>
                                    <span class="text-xs text-muted-foreground">{scope.mode_replace_hint()}</span>
                                </span>
                            </label>
                        </RadioGroup>
                    </Field>
                    <div class="flex flex-wrap items-center gap-2">
                        <Button
                            variant=ButtonVariant::Outline
                            attr:disabled=move || !hydrated.get() || sending.get()
                            on:click=preview
                        >
                            {texts::PREVIEW}
                        </Button>
                        {move || {
                            let import_dialog = import.clone();
                            let import_plain = import.clone();
                            if replacing.get() {
                                view! {
                                    <AlertDialog>
                                        <AlertDialogTrigger
                                            variant=ButtonVariant::Default
                                            class=""
                                        >
                                            {texts::IMPORT}
                                        </AlertDialogTrigger>
                                        <AlertDialogContent class="max-w-lg">
                                            <AlertDialogBody>
                                                <AlertDialogHeader>
                                                    <AlertDialogTitle>{scope.replace_confirm()}</AlertDialogTitle>
                                                    <AlertDialogDescription>
                                                        {move || {
                                                            if importable.get() {
                                                                format!(
                                                                    "{} {}",
                                                                    scope.replace_removes(removes.get()),
                                                                    scope.replace_confirm_description(),
                                                                )
                                                            } else {
                                                                texts::PREVIEW_FIRST.to_string()
                                                            }
                                                        }}
                                                    </AlertDialogDescription>
                                                </AlertDialogHeader>
                                                <AlertDialogFooter>
                                                    <AlertDialogClose>{texts::CANCEL}</AlertDialogClose>
                                                    <Button
                                                        variant=ButtonVariant::Destructive
                                                        attr:data-dialog-close=use_dialog_trigger_id()
                                                        attr:disabled=move || !importable.get() || sending.get()
                                                        on:click=import_dialog
                                                    >
                                                        {texts::REPLACE_CONFIRM_ACTION}
                                                    </Button>
                                                </AlertDialogFooter>
                                            </AlertDialogBody>
                                        </AlertDialogContent>
                                    </AlertDialog>
                                }
                                    .into_any()
                            } else {
                                view! {
                                    <Button
                                        attr:disabled=move || !importable.get() || sending.get()
                                        on:click=import_plain
                                    >
                                        {texts::IMPORT}
                                    </Button>
                                }
                                    .into_any()
                            }
                        }}
                    </div>
                    {move || sending.get().then(|| view! {
                        <div class="flex flex-col gap-1">
                            <span class="text-sm text-muted-foreground">{texts::SENDING}</span>
                            <Progress value=Signal::derive(|| 50.0) />
                        </div>
                    })}
                    {move || match state.get() {
                        Upload::Failed(text) => Some(view! { <FieldError>{text}</FieldError> }.into_any()),
                        Upload::Preview(_, summary) => Some(view! { <ImportReport summary=summary dry_run=true /> }.into_any()),
                        Upload::Done(summary) => Some(view! { <ImportReport summary=summary dry_run=false /> }.into_any()),
                        _ => None,
                    }}
                </div>
            </SectionCard>
        }
    });
    let export_tenant = tenant.clone();
    view! {
        <div class="flex w-full min-w-0 flex-col gap-3" data-name="ImportExportTab">
            {import_card}
            <SectionCard title=texts::EXPORT_CARD description=scope.export_hint()>
                <a
                    data-name="ContactsExport"
                    class=link_button_class(ButtonVariant::Outline)
                    href=move || scope.export_href(&export_tenant, &search.get())
                    rel="external"
                    download=""
                >
                    {texts::EXPORT}
                </a>
            </SectionCard>
        </div>
    }
    .into_any()
}

/// Riepilogo di un'anteprima o di un'importazione, con avvisi ed errori.
#[component]
fn ImportReport(summary: ImportSummary, dry_run: bool) -> impl IntoView {
    let has_errors = !summary.errors.is_empty();
    let headline = if has_errors {
        texts::PREVIEW_ERRORS
    } else if dry_run {
        texts::PREVIEW_DONE
    } else {
        texts::IMPORT_DONE
    };
    let counts = texts::report_text(summary.created, summary.updated, summary.deleted);
    let tone = if has_errors {
        "border-destructive/50 text-destructive"
    } else {
        "border-green-600/40 text-green-700 dark:text-green-400"
    };
    let warnings = (!summary.warnings.is_empty()).then(|| {
        let items = summary
            .warnings
            .iter()
            .map(|warning| view! { <li>{warning.clone()}</li> })
            .collect_view();
        view! {
            <Alert class="border-amber-500/60 text-amber-800 dark:text-amber-300" attr:role="status">
                <AlertDescription>
                    <strong>{texts::WARNINGS_TITLE}</strong>
                    <ul class="list-disc pl-5">{items}</ul>
                </AlertDescription>
            </Alert>
        }
    });
    let error_list = summary.errors.clone();
    let more_count = summary.more;
    let errors = has_errors.then(move || {
        let rows = error_list
            .into_iter()
            .map(|error| {
                view! {
                    <TableRow>
                        <TableCell class="w-16 py-2 tabular-nums">
                            {if error.row == 0 { "—".to_string() } else { error.row.to_string() }}
                        </TableCell>
                        <TableCell class="py-2">{error.column}</TableCell>
                        <TableCell class="py-2 whitespace-normal">{error.message}</TableCell>
                    </TableRow>
                }
            })
            .collect_view();
        let more = (more_count > 0).then(|| {
            view! { <p class="text-sm text-muted-foreground">{texts::more_errors_text(more_count)}</p> }
        });
        view! {
            <div class="flex flex-col gap-2" data-name="ImportErrors">
                <h3 class="text-sm font-semibold">{texts::ERRORS_TITLE}</h3>
                <TableWrapper class="max-h-80">
                    <Table class="max-w-none">
                        <TableHeader>
                            <TableRow>
                                <TableHead>{texts::COLUMN_ROW}</TableHead>
                                <TableHead>{texts::COLUMN_FIELD}</TableHead>
                                <TableHead>{texts::COLUMN_PROBLEM}</TableHead>
                            </TableRow>
                        </TableHeader>
                        <TableBody>{rows}</TableBody>
                    </Table>
                </TableWrapper>
                {more}
            </div>
        }
    });
    view! {
        <div class="flex flex-col gap-3" data-name="ImportReport">
            <Alert class=tone attr:role="status">
                <AlertDescription>
                    <strong>{headline}</strong>
                    " — "
                    {counts}
                </AlertDescription>
            </Alert>
            {warnings}
            {errors}
        </div>
    }
    .into_any()
}

// ------------------------------------------------------ impostazioni ----

/// Scheda «Impostazioni».
#[component]
fn SettingsTab(view: ContactSettingsView, tenant: String, can_write: bool) -> impl IntoView {
    let hydrated = use_hydrated();
    let mode = RwSignal::new(view.caller_name.value().to_string());
    let save = ServerAction::<ContactsSettingsSave>::new();
    let toast = RwSignal::new(None::<String>);
    Effect::new(move |_| {
        if let Some(result) = save.value().get() {
            toast.set(Some(match result {
                Ok(_) => texts::SETTINGS_SAVED.to_string(),
                Err(error) => error.sanitized().message,
            }));
        }
    });
    let save_tenant = tenant.clone();
    let on_save = move |_| {
        save.dispatch(ContactsSettingsSave {
            tenant: save_tenant.clone(),
            caller_name: mode.get_untracked(),
        });
    };
    let items = move || {
        CallerNameMode::ALL
        .into_iter()
        .map(|choice| {
            let (label, explanation) = caller_name_label(choice);
            let id = format!("contacts-caller-{}", choice.value());
            view! {
                <label class="flex items-start gap-2 text-sm">
                    <RadioGroupItem value=choice.value() id=id disabled=Signal::stored(!can_write) />
                    <span class="flex flex-col">
                        <span class="font-medium">{label}</span>
                        <span class="text-xs text-muted-foreground">{explanation}</span>
                    </span>
                </label>
            }
        })
        .collect_view()
    };
    let lookup = view.lookup.clone();
    let stats = [
        (texts::LOOKUP_HITS, lookup.hits),
        (texts::LOOKUP_MISSES, lookup.misses),
        (texts::LOOKUP_REFUSED, lookup.refused),
        (texts::LOOKUP_ERRORS, lookup.errors),
    ]
    .into_iter()
    .map(|(label, value)| {
        view! {
            <div class="flex flex-col">
                <dt class="text-xs text-muted-foreground">{label}</dt>
                <dd class="text-lg font-semibold tabular-nums">{value}</dd>
            </div>
        }
    })
    .collect_view();
    let last = lookup
        .last_hit
        .as_deref()
        .map_or_else(|| texts::LOOKUP_NEVER.to_string(), last_hit_label);
    let state_badge = if lookup.active {
        view! { <Badge variant=BadgeVariant::Success>{texts::LOOKUP_ACTIVE}</Badge> }.into_any()
    } else {
        view! { <Badge variant=BadgeVariant::Warning>{texts::LOOKUP_INACTIVE}</Badge> }.into_any()
    };
    let inactive = (!lookup.active).then(|| {
        view! {
            <Alert class="border-amber-500/60 text-amber-800 dark:text-amber-300" attr:role="status">
                <AlertDescription>{texts::LOOKUP_INACTIVE_HINT}</AlertDescription>
            </Alert>
        }
    });
    let save_button = can_write.then(|| {
        view! {
            <Button
                attr:disabled=move || !hydrated.get() || save.pending().get()
                on:click=on_save
            >
                {texts::SAVE}
            </Button>
        }
    });
    view! {
        <div class="flex w-full min-w-0 flex-col gap-3" data-name="SettingsTab">
            {move || toast.get().map(|message| view! { <Toast message=message /> })}
            <SectionCard title=texts::CALLER_NAME_LABEL description=texts::CALLER_NAME_HINT>
                <div class="flex flex-col gap-4">
                    <RadioGroup value=mode>{items()}</RadioGroup>
                    {save_button}
                </div>
            </SectionCard>
            <SectionCard title=texts::LOOKUP_CARD description=texts::LOOKUP_STATS_HINT>
                <div class="flex flex-col gap-3" data-name="LookupStats">
                    <div class="flex items-center gap-2">{state_badge}</div>
                    {inactive}
                    <dl class="grid grid-cols-2 gap-4 md:grid-cols-4">{stats}</dl>
                    <p class="text-sm">
                        <span class="text-muted-foreground">{texts::LOOKUP_LAST}": "</span>
                        {last}
                    </p>
                </div>
            </SectionCard>
            <LookupTest tenant=tenant />
        </div>
    }
    .into_any()
}

/// «Prova un numero»: il nome che avrebbe e il contatto trovato.
#[component]
pub fn LookupTest(tenant: String, #[prop(default = Scope::Shared)] scope: Scope) -> impl IntoView {
    let hydrated = use_hydrated();
    let number = RwSignal::new(String::new());
    let lookup = Action::new(move |input: &(String, String)| {
        let (tenant, number) = input.clone();
        async move {
            match scope {
                Scope::Shared => contact_lookup(tenant, number).await,
                Scope::Personal => personal_contact_lookup(tenant, number).await,
            }
        }
    });
    let can_open =
        scope == Scope::Personal || current_permissions().contacts >= AccessLevel::Lettura;
    let run_tenant = tenant.clone();
    let run = move || {
        lookup.dispatch((run_tenant.clone(), number.get_untracked()));
    };
    let run_submit = run.clone();
    let result = move || {
        lookup.value().get().map(|result| match result {
            Err(error) => view! { <ErrorAlert error=error tenant=tenant.clone() /> }.into_any(),
            Ok(outcome) => {
                let matched = match outcome.matched {
                    None => view! { <span class="text-muted-foreground">{texts::LOOKUP_TEST_NONE}</span> }.into_any(),
                    Some(found) if can_open => view! {
                        <a
                            class="underline underline-offset-4"
                            href=scope.detail_path(&tenant, &found.id)
                            rel="external"
                        >
                            {found.label}
                        </a>
                    }
                    .into_any(),
                    Some(found) => found.label.into_any(),
                };
                let name = outcome.name.unwrap_or_else(|| {
                    if outcome.keys.is_empty() { String::new() } else { "—".to_string() }
                });
                view! {
                    <dl class="grid gap-2 text-sm md:grid-cols-[12rem_1fr]" data-name="LookupResult">
                        <dt class="text-muted-foreground">{texts::LOOKUP_TEST_MATCH}</dt>
                        <dd>{matched}</dd>
                        <dt class="text-muted-foreground">{texts::LOOKUP_TEST_NAME}</dt>
                        <dd class="font-medium">{name}</dd>
                        <dt class="text-muted-foreground">{texts::LOOKUP_TEST_KEYS}</dt>
                        <dd class="font-mono text-xs">{outcome.keys.join(", ")}</dd>
                    </dl>
                }
                .into_any()
            }
        })
    };
    view! {
        <SectionCard title=texts::LOOKUP_TEST_CARD>
            <div class="flex flex-col gap-3" data-name="LookupTest">
                <form
                    class="flex flex-wrap items-end gap-2"
                    on:submit=move |event| {
                        event.prevent_default();
                        run_submit();
                    }
                >
                    <Field class="w-full max-w-sm gap-2">
                        <FieldLabel html_for="contacts-lookup-number">{texts::LOOKUP_TEST_LABEL}</FieldLabel>
                        <Input
                            id="contacts-lookup-number"
                            r#type=InputType::Tel
                            placeholder=texts::LOOKUP_TEST_PLACEHOLDER
                            autocomplete="off"
                            bind_value=number
                        />
                    </Field>
                    <Button
                        attr:r#type="submit"
                        attr:disabled=move || !hydrated.get() || lookup.pending().get()
                    >
                        {texts::LOOKUP_TEST_BUTTON}
                    </Button>
                </form>
                {result}
            </div>
        </SectionCard>
    }
    .into_any()
}

// ----------------------------------------------------------- modulo ----

/// Campi del modulo del contatto.
const FIELDS: &[&str] = &[
    "first_name",
    "last_name",
    "company",
    "email",
    "notes",
    "numbers",
];

const FORM: &str = "contact-form";

/// Una riga dei numeri del modulo.
#[derive(Clone, Copy)]
struct NumberRow {
    key: u32,
    kind: RwSignal<String>,
    number: RwSignal<String>,
}

/// Il modulo dai campi dei segnali.
fn form_of(
    first: RwSignal<String>,
    last: RwSignal<String>,
    company: RwSignal<String>,
    email: RwSignal<String>,
    notes: RwSignal<String>,
    numbers: RwSignal<Vec<NumberRow>>,
) -> ContactForm {
    ContactForm {
        first_name: first.get_untracked(),
        last_name: last.get_untracked(),
        company: company.get_untracked(),
        email: email.get_untracked(),
        notes: notes.get_untracked(),
        numbers: numbers
            .get_untracked()
            .into_iter()
            .filter(|row| !row.number.get_untracked().trim().is_empty())
            .map(|row| NumberView {
                r#type: NumberType::from_value(&row.kind.get_untracked())
                    .unwrap_or(NumberType::Ufficio),
                number: row.number.get_untracked(),
            })
            .collect(),
    }
}

/// Va alla pagina `path` caricandola dal server.
fn go(path: &str) {
    if let Some(window) = web_sys::window() {
        let _ = window.location().set_href(path);
    }
}

/// «Nuovo contatto» (`Contacts: Scrittura`).
#[component]
pub fn ContactNewPage() -> impl IntoView {
    let tenant = path_param("tenant");
    view! {
        <TenantShell>
            <div class="flex w-full min-w-0 flex-col gap-3">
                <ContactFormView tenant=tenant detail=None />
            </div>
        </TenantShell>
    }
    .into_any()
}

/// Pagina del contatto (`Contacts: Lettura`).
#[component]
pub fn ContactDetailPage() -> impl IntoView {
    let tenant = path_param("tenant");
    let id = path_param("id");
    let can_write = current_permissions().contacts >= AccessLevel::Scrittura;
    let data = {
        let (tenant, id) = (tenant.clone(), id.clone());
        Resource::new(|| (), move |_| contact_get(tenant.clone(), id.clone()))
    };
    view! {
        <TenantShell>
            <div class="flex w-full min-w-0 flex-col gap-3">
                <Suspense fallback=Loading>
                    {move || {
                        let tenant = tenant.clone();
                        Suspend::new(async move {
                            match data.await {
                                Ok(detail) => {
                                    view! {
                                        <ContactFormView tenant=tenant detail=Some((detail, can_write))/>
                                    }
                                        .into_any()
                                }
                                Err(error) => {
                                    view! {
                                        <PageHeader title=texts::EDIT_CONTACT />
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

/// Modulo del contatto, nuovo (`detail` assente) o esistente (con
/// `can_write`).
#[component]
pub fn ContactFormView(
    tenant: String,
    detail: Option<(ContactDetail, bool)>,
    #[prop(default = Scope::Shared)] scope: Scope,
) -> impl IntoView {
    let hydrated = use_hydrated();
    let (existing, can_write) = match detail {
        Some((detail, can_write)) => (Some(detail), can_write),
        None => (None, true),
    };
    let form = existing
        .as_ref()
        .map(|d| d.form.clone())
        .unwrap_or_default();
    let id = RwSignal::new(existing.as_ref().map(|d| d.id.clone()).unwrap_or_default());
    let label = existing.as_ref().map(|d| d.label.clone());
    let first = RwSignal::new(form.first_name.clone());
    let last = RwSignal::new(form.last_name.clone());
    let company = RwSignal::new(form.company.clone());
    let email = RwSignal::new(form.email.clone());
    let notes = RwSignal::new(form.notes.clone());
    let next_key = StoredValue::new(0u32);
    let new_row = move |kind: NumberType, number: String| {
        let key = next_key.get_value();
        next_key.set_value(key + 1);
        NumberRow {
            key,
            kind: RwSignal::new(kind.value().to_string()),
            number: RwSignal::new(number),
        }
    };
    let numbers = RwSignal::new(
        form.numbers
            .iter()
            .map(|n| new_row(n.r#type, n.number.clone()))
            .collect::<Vec<_>>(),
    );
    if existing.is_none() {
        numbers.update(|rows| rows.push(new_row(NumberType::Ufficio, String::new())));
    }
    let save = Action::new(move |input: &(String, String, String)| {
        let (tenant, id, payload) = input.clone();
        async move {
            match scope {
                Scope::Shared => contact_save(tenant, id, payload).await,
                Scope::Personal => personal_contact_save(tenant, id, payload).await,
            }
        }
    });
    let delete = Action::new(move |input: &(String, String)| {
        let (tenant, id) = input.clone();
        async move {
            match scope {
                Scope::Shared => contact_delete(tenant, id).await,
                Scope::Personal => personal_contact_delete(tenant, id).await,
            }
        }
    });
    let error = Signal::derive(move || match (save.value().get(), delete.value().get()) {
        (_, Some(Err(error))) | (Some(Err(error)), _) => Some(error),
        _ => None,
    });
    let duplicates = RwSignal::new(Vec::new());
    let saved = RwSignal::new(false);
    let list_path = scope.list_path(&tenant);
    let after_save = list_path.clone();
    Effect::new(move |_| {
        if let Some(Ok(result)) = save.value().get() {
            id.set(result.id);
            if result.duplicates.is_empty() {
                go(&format!("{after_save}?esito=salvato"));
            } else {
                duplicates.set(result.duplicates);
                saved.set(true);
            }
        }
    });
    let after_delete = list_path.clone();
    Effect::new(move |_| {
        if let Some(Ok(())) = delete.value().get() {
            go(&format!("{after_delete}?esito=cancellato"));
        }
    });
    let submit_tenant = tenant.clone();
    let submit = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        let payload = serde_json::to_string(&form_of(first, last, company, email, notes, numbers))
            .unwrap_or_default();
        save.dispatch((submit_tenant.clone(), id.get_untracked(), payload));
    };
    let title = match &label {
        Some(label) => format!("{}: {label}", texts::EDIT_CONTACT),
        None => scope.new_label().to_string(),
    };
    let pending = Signal::derive(move || save.pending().get());
    let disabled = Signal::derive(move || !hydrated.get());
    let header = if can_write {
        view! {
            <EditPageHeader
                title=title
                form=FORM
                cancel_href=list_path.clone()
                pending=pending
                disabled=disabled
            />
        }
        .into_any()
    } else {
        view! { <PageHeader title=title /> }.into_any()
    };
    let error_tenant = tenant.clone();
    let add = move |_| {
        if numbers.with(Vec::len) < texts::MAX_NUMBERS {
            numbers.update(|rows| rows.push(new_row(NumberType::Ufficio, String::new())));
        }
    };
    let numbers_full = move || numbers.with(Vec::len) >= texts::MAX_NUMBERS;
    let rows_view = move || {
        numbers
            .get()
            .into_iter()
            .map(|row| {
                let value = row.kind.read_only();
                let remove = move |_| numbers.update(|rows| rows.retain(|r| r.key != row.key));
                let kind_id = format!("number-type-{}", row.key);
                let number_id = format!("number-value-{}", row.key);
                let options = NumberType::ALL
                    .into_iter()
                    .map(|kind| {
                        view! {
                            <option value=kind.value() selected=move || row.kind.get() == kind.value()>
                                {number_type_label(kind)}
                            </option>
                        }
                    })
                    .collect_view();
                view! {
                    <div class="grid grid-cols-1 items-end gap-2 sm:grid-cols-[10rem_1fr_auto]" data-name="NumberRow">
                        <Field class="gap-2">
                            <FieldLabel html_for=kind_id.clone()>{texts::NUMBER_TYPE}</FieldLabel>
                            <SelectNative
                                id=kind_id
                                value=value
                                on_change=Callback::new(move |event: leptos::ev::Event| {
                                    row.kind.set(event_target_value(&event));
                                })
                            >
                                {options}
                            </SelectNative>
                        </Field>
                        <Field class="gap-2">
                            <FieldLabel html_for=number_id.clone()>{texts::NUMBER}</FieldLabel>
                            <Input
                                id=number_id
                                r#type=InputType::Tel
                                placeholder=texts::NUMBER_PLACEHOLDER
                                autocomplete="off"
                                bind_value=row.number
                                attr:maxlength="40"
                                disabled=!can_write
                            />
                        </Field>
                        {can_write
                            .then(|| {
                                view! {
                                    <Button variant=ButtonVariant::Outline on:click=remove>
                                        {texts::REMOVE_NUMBER}
                                    </Button>
                                }
                            })}
                    </div>
                }
            })
            .collect_view()
    };
    let duplicates_note = {
        let tenant = tenant.clone();
        move || {
            saved.get().then(|| {
                let items = duplicates
                    .get()
                    .into_iter()
                    .map(|other| {
                        view! {
                            <li>
                                <a
                                    class="underline underline-offset-4"
                                    href=scope.detail_path(&tenant, &other.id)
                                    rel="external"
                                >
                                    {other.label}
                                </a>
                            </li>
                        }
                    })
                    .collect_view();
                let back = list_path.clone();
                view! {
                    <Alert class="border-amber-500/60 text-amber-800 dark:text-amber-300" attr:role="status" attr:data-name="Duplicates">
                        <AlertDescription>
                            <p>{texts::DUPLICATES_NOTE}</p>
                            <ul class="list-disc pl-5">{items}</ul>
                            <a class=link_button_class(ButtonVariant::Outline) href=back rel="external">
                                {scope.back_label()}
                            </a>
                        </AlertDescription>
                    </Alert>
                }
            })
        }
    };
    let delete_tool = (can_write && existing.is_some()).then(|| {
        let tenant = tenant.clone();
        let shown = label.clone().unwrap_or_default();
        view! {
            <SectionCard title=texts::DELETE_CONTACT class="border-destructive/40">
                <AlertDialog>
                    <AlertDialogTrigger variant=ButtonVariant::Destructive>
                        {texts::DELETE_CONTACT}
                    </AlertDialogTrigger>
                    <AlertDialogContent class="max-w-lg">
                        <AlertDialogBody>
                            <AlertDialogHeader>
                                <AlertDialogTitle>{texts::delete_contact_question(&shown)}</AlertDialogTitle>
                                <AlertDialogDescription>{scope.delete_description()}</AlertDialogDescription>
                            </AlertDialogHeader>
                            <AlertDialogFooter>
                                <AlertDialogClose>{texts::CANCEL}</AlertDialogClose>
                                <Button
                                    variant=ButtonVariant::Destructive
                                    attr:data-dialog-close=use_dialog_trigger_id()
                                    attr:disabled=move || !hydrated.get() || delete.pending().get()
                                    on:click=move |_| {
                                        delete.dispatch((tenant.clone(), id.get_untracked()));
                                    }
                                >
                                    {texts::DELETE_CONTACT}
                                </Button>
                            </AlertDialogFooter>
                        </AlertDialogBody>
                    </AlertDialogContent>
                </AlertDialog>
            </SectionCard>
        }
    });
    let field_error_of = move |field: &'static str| {
        Signal::derive(move || {
            error
                .get()
                .filter(|e| e.sanitized().field.as_deref() == Some(field))
        })
    };
    view! {
        {header}
        <NoScriptNotice />
        <form id=FORM on:submit=submit class="flex w-full min-w-0 flex-col gap-3">
            {move || {
                general_error(error.get(), FIELDS)
                    .map(|error| view! { <ErrorAlert error=error tenant=error_tenant.clone() /> })
            }}
            {duplicates_note}
            <SectionCard title=texts::DETAILS_CARD description=texts::NAME_HINT>
                <div class=FORM_GRID>
                    <TextField name="first_name" label=texts::FIRST_NAME value=form.first_name.clone() maxlength=100 bind=first error=field_error_of("first_name") required=false />
                    <TextField name="last_name" label=texts::LAST_NAME value=form.last_name.clone() maxlength=100 bind=last error=field_error_of("last_name") />
                    <TextField name="company" label=texts::COMPANY value=form.company.clone() maxlength=150 bind=company error=field_error_of("company") />
                    <TextField name="email" label=texts::EMAIL value=form.email.clone() maxlength=254 bind=email input_type=InputType::Email error=field_error_of("email") />
                    <Field class="gap-2 md:col-span-2">
                        <FieldLabel html_for="field-notes">{texts::NOTES}</FieldLabel>
                        <Textarea id="field-notes" name="notes" rows=4u32 bind_value=notes />
                        {move || field_error(error.get(), "notes").map(|message| view! { <FieldError>{message}</FieldError> })}
                    </Field>
                </div>
            </SectionCard>
            <SectionCard title=texts::NUMBERS_CARD description=texts::NUMBERS_HINT>
                <div class="flex flex-col gap-3">
                    {rows_view}
                    {move || field_error(error.get(), "numbers").map(|message| view! { <FieldError>{message}</FieldError> })}
                    {can_write
                        .then(|| {
                            view! {
                                <Button
                                    variant=ButtonVariant::Outline
                                    attr:disabled=move || !hydrated.get() || numbers_full()
                                    on:click=add
                                >
                                    {texts::ADD_NUMBER}
                                </Button>
                            }
                        })}
                </div>
            </SectionCard>
        </form>
        {delete_tool}
    }
    .into_any()
}
