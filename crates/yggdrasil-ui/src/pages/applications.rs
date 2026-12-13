//! Applicazioni del tenant e loro token (Fase 4, pezzo 2, spec §13).
//!
//! - `/{t}/admin/applications` (`Applications: Elenco`): griglia con nome,
//!   stato, riassunto dei permessi, token attivi e ultimo uso; ricerca sul
//!   server; sospensione, riattivazione ed eliminazione sulle righe su cui
//!   chi guarda può agire (le altre azioni non compaiono).
//! - `/{t}/admin/applications/{id}` (`Applications: Lettura`): scheda con
//!   nome, descrizione, interruttore «Attiva» ed editor dei permessi (lo
//!   stesso dei ruoli, senza `Users` e `Applications`, livelli sopra i
//!   propri spenti), e i token con revoca e «Nuovo token».
//!
//! Il token nuovo si vede una volta, nel dialogo, solo nel client (dalla
//! risposta della server function: mai nell'HTML della pagina); «Chiudi»
//! ricarica la scheda. Le regole (§6) le decide il servizio: qui arrivano
//! già come `can_write`, `can_act` e `max_level`.

use crate::applications as texts;
use crate::components::ui::alert::{Alert, AlertDescription, AlertTitle};
use crate::components::ui::alert_dialog::{
    AlertDialog, AlertDialogBody, AlertDialogClose, AlertDialogContent, AlertDialogDescription,
    AlertDialogFooter, AlertDialogHeader, AlertDialogTitle, AlertDialogTrigger,
};
use crate::components::ui::badge::{Badge, BadgeVariant};
use crate::components::ui::button::{Button, ButtonSize, ButtonVariant};
use crate::components::ui::dialog::{
    Dialog, DialogBody, DialogClose, DialogContent, DialogDescription, DialogFooter, DialogHeader,
    DialogTitle, DialogTrigger,
};
use crate::components::ui::field::{Field, FieldDescription, FieldError, FieldLabel};
use crate::components::ui::input::Input;
use crate::components::ui::switch::Switch;
use crate::pages::dashboard::format_restart;
use crate::pages::manage::{
    CopyField, DateField, ErrorAlert, GridColumn, InfoNotice, ListGrid, Loading, NoScriptNotice,
    SearchBox, SectionCard, SuccessNotice, encode_query, field_error, general_error,
    link_button_class, use_hydrated,
};
use crate::pages::roles::{GrantsEditor, grant_levels, grants_field};
use crate::pages::users::{RowDialogButton, RowDialogKey, reload_when_closed};
use crate::pages::{PageHeader, TenantShell, path_param};
use crate::server::{
    AccessLevel, ApplicationDetail, ApplicationRow, ApplicationsView, ManageError, ModuleView,
    TokenRow, TokenState, current_permissions, ui_applications_create, ui_applications_delete,
    ui_applications_get, ui_applications_list, ui_applications_set_active,
    ui_applications_token_create, ui_applications_token_revoke, ui_applications_update,
};
use icons::{Ban, Power, PowerOff, Trash2, TriangleAlert};
use leptos::prelude::*;
use leptos_router::hooks::use_query_map;
use std::sync::Arc;

/// Moduli che l'editor non mostra mai: non si concedono a un'applicazione
/// (il server non li manda comunque).
const NOT_GRANTABLE: &[&str] = &["Users", "Applications"];

/// Avviso dell'esito dall'URL (`?esito=…`).
pub fn applications_notice(outcome: Option<String>) -> Option<&'static str> {
    Some(match outcome.as_deref()? {
        "creata" => texts::CREATED,
        "salvata" => texts::SAVED,
        "sospesa" => texts::DISABLED,
        "riattivata" => texts::ENABLED,
        "eliminata" => texts::DELETED,
        "revocato" => texts::TOKEN_REVOKED_DONE,
        "webhook_eliminato" => crate::webhooks::DELETED,
        _ => return None,
    })
}

/// Va alla pagina `path` caricandola dal server.
fn go(path: &str) {
    if let Some(window) = web_sys::window() {
        let _ = window.location().set_href(path);
    }
}

fn list_href(tenant: &str, outcome: &str) -> String {
    format!("/{tenant}/admin/applications?esito={outcome}")
}

fn detail_href(tenant: &str, id: &str) -> String {
    format!("/{tenant}/admin/applications/{id}")
}

/// «Pagina successiva» dell'elenco: conserva la ricerca `q` (vuota:
/// assente).
fn next_page_href(tenant: &str, q: &str, cursor: &str) -> String {
    let q = q.trim();
    let search = if q.is_empty() {
        String::new()
    } else {
        format!("q={}&", encode_query(q))
    };
    format!(
        "/{tenant}/admin/applications?{search}dopo={}",
        encode_query(cursor)
    )
}

/// Data e ora, o «Mai».
fn when(unix: Option<i64>, never: &'static str) -> AnyView {
    match unix {
        Some(unix) => format_restart(unix).into_any(),
        None => view! { <span class="text-muted-foreground">{never}</span> }.into_any(),
    }
}

fn status_badge(active: bool) -> AnyView {
    let variant = if active {
        BadgeVariant::Secondary
    } else {
        BadgeVariant::Outline
    };
    view! { <Badge variant=variant>{texts::status_label(active)}</Badge> }.into_any()
}

fn token_badge(state: TokenState) -> AnyView {
    let variant = match state {
        TokenState::Active => BadgeVariant::Secondary,
        TokenState::Expired | TokenState::Revoked => BadgeVariant::Outline,
    };
    view! { <Badge variant=variant>{texts::token_state_label(state)}</Badge> }.into_any()
}

/// Marcatore dell'azione `kind` sull'applicazione o sul token `id` (prove e
/// chiave del dialogo).
fn marker(kind: &str, id: &str) -> String {
    format!("{kind}:{id}")
}

// ------------------------------------------------------------ elenco ----

/// Pagina «Applicazioni» del tenant.
#[component]
pub fn ApplicationsPage() -> impl IntoView {
    let tenant = path_param("tenant");
    let query = use_query_map().read_untracked();
    let notice = applications_notice(query.get("esito"));
    let after = query.get("dopo").unwrap_or_default();
    let q = query.get("q").unwrap_or_default();
    let search = RwSignal::new(q.clone());
    // La scheda chiede `Applications: Lettura`: con il solo `Elenco` il nome
    // non porta a una pagina che risponderebbe «accesso negato».
    let can_read = current_permissions().applications >= AccessLevel::Lettura;
    let data = {
        let tenant = tenant.clone();
        // La ricerca dell'URL va al server: l'elenco è a pagine.
        Resource::new(
            || (),
            move |_| ui_applications_list(tenant.clone(), q.clone(), after.clone()),
        )
    };
    view! {
        <TenantShell>
            <div class="flex w-full min-w-0 flex-col gap-3">
                <Suspense fallback=Loading>
                    {move || {
                        let tenant = tenant.clone();
                        Suspend::new(async move {
                            match data.await {
                                Ok(view) => {
                                    view! {
                                        <ApplicationsBody
                                            view=view
                                            tenant=tenant
                                            notice=notice
                                            search=search
                                            can_read=can_read
                                        />
                                    }
                                        .into_any()
                                }
                                Err(error) => {
                                    view! {
                                        <PageHeader title=texts::TITLE description=texts::DESCRIPTION />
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

#[component]
fn ApplicationsBody(
    view: ApplicationsView,
    tenant: String,
    notice: Option<&'static str>,
    search: RwSignal<String>,
    can_read: bool,
) -> impl IntoView {
    // La documentazione dell'API (dove si usano i token) per tutti, la
    // creazione solo con il permesso di scrittura.
    let new_application = view.can_write.then(|| {
        view! { <NewApplicationDialog tenant=tenant.clone() modules=view.modules.clone() /> }
    });
    let actions = Some(
        view! {
            <div class="flex flex-wrap items-center gap-2">
                <a
                    href=texts::API_DOCS_HREF
                    target="_blank"
                    rel="noopener"
                    class=link_button_class(ButtonVariant::Outline)
                >
                    {texts::API_DOCS}
                </a>
                {new_application}
            </div>
        }
        .into_any(),
    );
    let next = view.next_cursor.clone().map(|cursor| {
        let href = next_page_href(&tenant, &search.get_untracked(), &cursor);
        view! {
            <div>
                <a href=href rel="external" class=link_button_class(ButtonVariant::Outline)>
                    {texts::NEXT_PAGE}
                </a>
            </div>
        }
    });
    let columns = vec![
        GridColumn::new("name", texts::COL_NAME, 240)
            .primary()
            .grow(),
        GridColumn::new("status", texts::COL_STATUS, 110),
        GridColumn::new("grants", texts::COL_GRANTS, 130),
        GridColumn::new("tokens", texts::COL_ACTIVE_TOKENS, 110).class("tabular-nums"),
        GridColumn::new("last_used", texts::COL_LAST_USED, 200).class("tabular-nums"),
    ];
    let cell = Arc::new(|row: &ApplicationRow, column: &'static str| match column {
        "name" => {
            let description = row.description.clone().map(|text| {
                let title = text.clone();
                view! { <span class="truncate text-xs font-normal text-muted-foreground" title=title>{text}</span> }
            });
            view! {
                <span class="flex min-w-0 items-baseline gap-2">
                    <span>{row.name.clone()}</span>
                    {description}
                </span>
            }
            .into_any()
        }
        "status" => status_badge(row.active),
        "grants" => texts::grants_summary(row.granted_modules()).into_any(),
        "tokens" => row.active_tokens.to_string().into_any(),
        _ => when(row.last_used_unix, texts::NEVER),
    });
    let detail_tenant = tenant.clone();
    let row_href = Arc::new(move |row: &ApplicationRow| {
        can_read.then(|| detail_href(&detail_tenant, &row.id))
    });
    let acting = view.can_write && view.applications.iter().any(|row| row.can_act);
    // Prima i dialoghi delle righe (fuori dalla griglia), poi la griglia con
    // i pulsanti che li aprono.
    let dialogs = view
        .applications
        .iter()
        .filter(|row| view.can_write && row.can_act)
        .map(|row| {
            view! {
                <ToggleApplicationDialog row=row.clone() tenant=tenant.clone() />
                <DeleteApplicationDialog row=row.clone() tenant=tenant.clone() in_row=true />
            }
        })
        .collect_view();
    let can_write = view.can_write;
    let row_actions = Arc::new(move |row: &ApplicationRow| {
        if !(can_write && row.can_act) {
            return ().into_any();
        }
        let (kind, title) = if row.active {
            ("disable", texts::DISABLE)
        } else {
            ("enable", texts::ENABLE)
        };
        let icon = if row.active {
            view! { <PowerOff /> }.into_any()
        } else {
            view! { <Power /> }.into_any()
        };
        view! {
            <div class="flex items-center gap-1">
                <RowDialogButton
                    key=marker(kind, &row.id)
                    title=title
                    attr:data-app-action=marker(kind, &row.id)
                >
                    {icon}
                </RowDialogButton>
                <RowDialogButton
                    key=marker("delete", &row.id)
                    title=texts::DELETE
                    variant=ButtonVariant::Destructive
                    attr:data-app-action=marker("delete", &row.id)
                >
                    <Trash2 />
                </RowDialogButton>
            </div>
        }
        .into_any()
    });
    let total = view.applications.len();
    let count = crate::pages::manage::count_label(total, "applicazione", "applicazioni");
    let toolbar = move || {
        view! { <span data-name="ListCount" class="text-sm text-muted-foreground">{count.clone()}</span> }
    };
    let grid = if acting {
        view! {
            <ListGrid
                label=texts::TITLE
                columns=columns
                rows=Signal::stored(view.applications)
                row_key=Arc::new(|row: &ApplicationRow| row.id.clone())
                cell=cell
                row_href=row_href
                actions=row_actions
                actions_width=96
                toolbar=toolbar
                empty=|| texts::NO_APPLICATIONS
                unbounded=true
            />
        }
        .into_any()
    } else {
        view! {
            <ListGrid
                label=texts::TITLE
                columns=columns
                rows=Signal::stored(view.applications)
                row_key=Arc::new(|row: &ApplicationRow| row.id.clone())
                cell=cell
                row_href=row_href
                toolbar=toolbar
                empty=|| texts::NO_APPLICATIONS
                unbounded=true
            />
        }
        .into_any()
    };
    view! {
        <PageHeader title=texts::TITLE description=texts::DESCRIPTION actions=actions />
        {notice.map(|message| view! { <SuccessNotice message=message /> })}
        <NoScriptNotice />
        <SearchBox search=search placeholder=texts::SEARCH submit=true />
        <div class="-mt-3 h-0" data-name="ApplicationDialogs">{dialogs}</div>
        {grid}
        {next}
    }
    .into_any()
}

/// Campo di testo, con l'errore del campo `field` del server.
#[component]
fn TextInput(
    #[prop(into)] id: String,
    field: &'static str,
    label: &'static str,
    #[prop(optional)] hint: Option<&'static str>,
    #[prop(optional)] read_only: bool,
    value: RwSignal<String>,
    #[prop(into)] error: Signal<Option<ManageError>>,
) -> impl IntoView {
    let message = move || field_error(error.get(), field);
    let invalid = move || if message().is_some() { "true" } else { "false" };
    view! {
        <Field class="gap-2" attr:data-invalid=invalid>
            <FieldLabel html_for=id.clone()>{label}</FieldLabel>
            <Input
                id=id
                readonly=read_only
                autocomplete="off"
                bind_value=value
                attr:aria-invalid=invalid
            />
            {hint.map(|hint| view! { <FieldDescription class="text-xs">{hint}</FieldDescription> })}
            {move || message().map(|message| view! { <FieldError>{message}</FieldError> })}
        </Field>
    }
    .into_any()
}

/// Titolo, errore e voci dell'editor dei permessi (anche dei token
/// personali, con il proprio titolo e la propria spiegazione).
#[component]
pub(crate) fn GrantsSection(
    #[prop(into)] prefix: String,
    modules: Vec<ModuleView>,
    levels: crate::pages::roles::GrantLevels,
    read_only: bool,
    #[prop(into)] error: Signal<Option<ManageError>>,
    #[prop(default = texts::FIELD_GRANTS)] title: &'static str,
    #[prop(default = texts::FIELD_GRANTS_HINT)] hint: &'static str,
) -> impl IntoView {
    view! {
        <div class="flex flex-col gap-1">
            <span class="text-sm font-medium">{title}</span>
            <span class="text-xs text-muted-foreground">{hint}</span>
            {move || {
                field_error(error.get(), "grants").map(|message| view! { <FieldError>{message}</FieldError> })
            }}
            <GrantsEditor
                prefix=prefix
                modules=modules
                levels=levels
                read_only=read_only
                hidden=NOT_GRANTABLE
            />
        </div>
    }
    .into_any()
}

/// «Nuova applicazione»: nome, descrizione e permessi; poi la scheda.
#[component]
fn NewApplicationDialog(tenant: String, modules: Vec<ModuleView>) -> impl IntoView {
    let hydrated = use_hydrated();
    let name = RwSignal::new(String::new());
    let description = RwSignal::new(String::new());
    let levels = grant_levels(&modules, &[]);
    let chosen = StoredValue::new(levels.clone());
    let create = {
        let tenant = tenant.clone();
        Action::new(move |_: &()| {
            let tenant = tenant.clone();
            let grants = chosen.with_value(grants_field);
            let (name, description) = (name.get_untracked(), description.get_untracked());
            async move { ui_applications_create(tenant, name, description, grants).await }
        })
    };
    let pending = create.pending();
    let error = Signal::derive(move || create.value().get().and_then(Result::err));
    let done_tenant = tenant.clone();
    Effect::new(move |_| {
        if let Some(Ok(row)) = create.value().get() {
            go(&format!(
                "{}?esito=creata",
                detail_href(&done_tenant, &row.id)
            ));
        }
    });
    let fields = ["name", "description", "grants"];
    let error_tenant = tenant.clone();
    view! {
        <Dialog>
            <DialogTrigger variant=ButtonVariant::Default size=ButtonSize::Sm>
                {texts::NEW_APPLICATION}
            </DialogTrigger>
            <DialogContent class="max-w-2xl overflow-y-auto">
                <DialogBody>
                    <div class="flex flex-col gap-4" data-name="NewApplicationDialog">
                        <DialogHeader class="pr-6">
                            <DialogTitle>{texts::NEW_APPLICATION}</DialogTitle>
                            <DialogDescription>{texts::DESCRIPTION}</DialogDescription>
                        </DialogHeader>
                        {move || {
                            general_error(error.get(), &fields)
                                .map(|error| view! { <ErrorAlert error=error tenant=error_tenant.clone() /> })
                        }}
                        <div class="grid gap-4 sm:grid-cols-2">
                            <TextInput
                                id="app-new-name"
                                field="name"
                                label=texts::FIELD_NAME
                                hint=texts::FIELD_NAME_HINT
                                value=name
                                error=error
                            />
                            <TextInput
                                id="app-new-description"
                                field="description"
                                label=texts::FIELD_DESCRIPTION
                                value=description
                                error=error
                            />
                        </div>
                        <GrantsSection
                            prefix="app-new"
                            modules=modules
                            levels=levels
                            read_only=false
                            error=error
                        />
                        <DialogFooter>
                            <DialogClose>{texts::CANCEL}</DialogClose>
                            <Button
                                attr:r#type="button"
                                attr:disabled=move || !hydrated.get() || pending.get()
                                on:click=move |_| {
                                    create.dispatch(());
                                }
                            >
                                {texts::CREATE_APPLICATION}
                            </Button>
                        </DialogFooter>
                    </div>
                </DialogBody>
            </DialogContent>
        </Dialog>
    }
    .into_any()
}

/// «Sospendi» o «Riattiva» dall'elenco.
#[component]
fn ToggleApplicationDialog(row: ApplicationRow, tenant: String) -> impl IntoView {
    let hydrated = use_hydrated();
    let activate = !row.active;
    let save = {
        let (tenant, row) = (tenant.clone(), row.clone());
        Action::new(move |_: &()| {
            ui_applications_set_active(tenant.clone(), row.id.clone(), activate)
        })
    };
    let pending = save.pending();
    let error = Signal::derive(move || save.value().get().and_then(Result::err));
    let done_href = list_href(&tenant, if activate { "riattivata" } else { "sospesa" });
    Effect::new(move |_| {
        if let Some(Ok(_)) = save.value().get() {
            go(&done_href);
        }
    });
    let (label, kind, description) = if activate {
        (texts::ENABLE, "enable", None)
    } else {
        (texts::DISABLE, "disable", Some(texts::DISABLE_DESCRIPTION))
    };
    let question = format!("{label} {}?", row.name);
    view! {
        <AlertDialog>
            <RowDialogKey key=marker(kind, &row.id) />
            <AlertDialogContent class="max-w-lg">
                <AlertDialogBody>
                    <AlertDialogHeader>
                        <AlertDialogTitle>{question}</AlertDialogTitle>
                        {description.map(|text| view! { <AlertDialogDescription>{text}</AlertDialogDescription> })}
                    </AlertDialogHeader>
                    <ActionError error=error tenant=tenant.clone() />
                    <AlertDialogFooter>
                        <AlertDialogClose>{texts::CANCEL}</AlertDialogClose>
                        <Button
                            variant=if activate { ButtonVariant::Default } else { ButtonVariant::Destructive }
                            attr:r#type="button"
                            attr:disabled=move || !hydrated.get() || pending.get()
                            on:click=move |_| {
                                save.dispatch(());
                            }
                        >
                            {label}
                        </Button>
                    </AlertDialogFooter>
                </AlertDialogBody>
            </AlertDialogContent>
        </AlertDialog>
    }
    .into_any()
}

/// Errore di un'azione confermata, sotto la domanda.
#[component]
fn ActionError(#[prop(into)] error: Signal<Option<ManageError>>, tenant: String) -> impl IntoView {
    move || {
        error
            .get()
            .map(|error| view! { <ErrorAlert error=error tenant=tenant.clone() /> })
    }
}

/// «Elimina» un'applicazione: dalla riga dell'elenco (`in_row`, aperto da
/// [`RowDialogButton`]) o dall'intestazione della scheda.
#[component]
fn DeleteApplicationDialog(row: ApplicationRow, tenant: String, in_row: bool) -> impl IntoView {
    let hydrated = use_hydrated();
    let delete = {
        let (tenant, id) = (tenant.clone(), row.id.clone());
        Action::new(move |_: &()| ui_applications_delete(tenant.clone(), id.clone()))
    };
    let pending = delete.pending();
    let error = Signal::derive(move || delete.value().get().and_then(Result::err));
    let done_href = list_href(&tenant, "eliminata");
    Effect::new(move |_| {
        if let Some(Ok(())) = delete.value().get() {
            go(&done_href);
        }
    });
    let question = format!("{} {}?", texts::DELETE, row.name);
    let id = row.id.clone();
    // Costruito dentro il dialogo: il pulsante ne legge il contesto.
    let trigger = move || {
        if in_row {
            view! { <RowDialogKey key=marker("delete", &id) /> }.into_any()
        } else {
            view! {
                <AlertDialogTrigger
                    variant=ButtonVariant::Destructive
                    size=ButtonSize::Sm
                    attr:data-app-action=marker("delete", &id)
                >
                    <Trash2 />
                    {texts::DELETE}
                </AlertDialogTrigger>
            }
            .into_any()
        }
    };
    view! {
        <AlertDialog>
            {trigger}
            <AlertDialogContent class="max-w-lg">
                <AlertDialogBody>
                    <AlertDialogHeader>
                        <AlertDialogTitle>{question}</AlertDialogTitle>
                        <AlertDialogDescription>{texts::DELETE_DESCRIPTION}</AlertDialogDescription>
                    </AlertDialogHeader>
                    <ActionError error=error tenant=tenant.clone() />
                    <AlertDialogFooter>
                        <AlertDialogClose>{texts::CANCEL}</AlertDialogClose>
                        <Button
                            variant=ButtonVariant::Destructive
                            attr:r#type="button"
                            attr:disabled=move || !hydrated.get() || pending.get()
                            on:click=move |_| {
                                delete.dispatch(());
                            }
                        >
                            {texts::DELETE}
                        </Button>
                    </AlertDialogFooter>
                </AlertDialogBody>
            </AlertDialogContent>
        </AlertDialog>
    }
    .into_any()
}

// ------------------------------------------------------------- scheda ----

/// Scheda di un'applicazione.
#[component]
pub fn ApplicationDetailPage() -> impl IntoView {
    let tenant = path_param("tenant");
    let id = path_param("id");
    let query = use_query_map().read_untracked();
    let notice = applications_notice(query.get("esito"));
    let data = {
        let tenant = tenant.clone();
        Resource::new(
            || (),
            move |_| ui_applications_get(tenant.clone(), id.clone()),
        )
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
                                    view! { <ApplicationBody detail=detail tenant=tenant notice=notice /> }
                                        .into_any()
                                }
                                Err(error) => {
                                    view! {
                                        <PageHeader title=texts::TITLE description=texts::DETAIL_DESCRIPTION />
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

#[component]
fn ApplicationBody(
    detail: ApplicationDetail,
    tenant: String,
    notice: Option<&'static str>,
) -> impl IntoView {
    let app = detail.application.clone();
    let can_act = detail.can_write && app.can_act;
    let note = if !detail.can_write {
        Some(texts::READ_ONLY)
    } else if !app.can_act {
        Some(texts::ABOVE_OWN)
    } else {
        None
    };
    let back = view! {
        <a
            href=format!("/{tenant}/admin/applications")
            rel="external"
            class=link_button_class(ButtonVariant::Outline)
        >
            {texts::BACK}
        </a>
    };
    let delete = can_act.then(|| {
        view! { <DeleteApplicationDialog row=app.clone() tenant=tenant.clone() in_row=false /> }
    });
    let actions =
        view! { <div class="flex flex-wrap items-center gap-2">{back}{delete}</div> }.into_any();
    let new_token = can_act.then(|| {
        view! { <NewTokenDialog app=app.clone() tenant=tenant.clone() /> }
    });
    let settings = view! {
        <SettingsForm
            app=app.clone()
            modules=detail.modules.clone()
            tenant=tenant.clone()
            read_only=!can_act
        />
    };
    let title = app.name.clone();
    let webhooks = view! {
        <crate::pages::webhooks::WebhooksSection
            tenant=tenant.clone()
            app_id=app.id.clone()
            app_name=app.name.clone()
        />
    };
    let tokens = view! { <TokenGrid app=app tokens=detail.tokens tenant=tenant can_act=can_act /> };
    view! {
        <PageHeader title=title description=texts::DETAIL_DESCRIPTION actions=Some(actions) />
        {notice.map(|message| view! { <SuccessNotice message=message /> })}
        {note.map(|message| view! { <InfoNotice message=message /> })}
        <NoScriptNotice />
        <SectionCard title=texts::SETTINGS_TITLE>{settings}</SectionCard>
        <SectionCard title=texts::TOKENS_TITLE description=texts::TOKENS_DESCRIPTION>
            <div class="flex flex-col gap-3">
                {new_token.map(|button| view! { <div>{button}</div> })}
                {tokens}
            </div>
        </SectionCard>
        {webhooks}
    }
    .into_any()
}

/// Nome, descrizione, «Attiva» e permessi, con «Salva» se chi guarda può
/// agire.
#[component]
fn SettingsForm(
    app: ApplicationRow,
    modules: Vec<ModuleView>,
    tenant: String,
    read_only: bool,
) -> impl IntoView {
    let hydrated = use_hydrated();
    let name = RwSignal::new(app.name.clone());
    let description = RwSignal::new(app.description.clone().unwrap_or_default());
    let active = RwSignal::new(app.active);
    let levels = grant_levels(&modules, &app.grants);
    let chosen = StoredValue::new(levels.clone());
    let was_active = app.active;
    let save = {
        let (tenant, id) = (tenant.clone(), app.id.clone());
        Action::new(move |_: &()| {
            let (tenant, id) = (tenant.clone(), id.clone());
            let grants = chosen.with_value(grants_field);
            let (name, description, active) = (
                name.get_untracked(),
                description.get_untracked(),
                active.get_untracked(),
            );
            async move { ui_applications_update(tenant, id, name, description, grants, active).await }
        })
    };
    let pending = save.pending();
    let error = Signal::derive(move || save.value().get().and_then(Result::err));
    let done_base = detail_href(&tenant, &app.id);
    Effect::new(move |_| {
        if let Some(Ok(detail)) = save.value().get() {
            let outcome = match (was_active, detail.application.active) {
                (true, false) => "sospesa",
                (false, true) => "riattivata",
                _ => "salvata",
            };
            go(&format!("{done_base}?esito={outcome}"));
        }
    });
    let prefix = format!("app-{}", app.id);
    let switch_id = format!("{prefix}-active");
    let switch = if read_only {
        view! {
            <Switch
                id=switch_id.clone()
                checked=app.active
                aria_label=texts::FIELD_ACTIVE
                attr:disabled=true
            />
        }
        .into_any()
    } else {
        view! {
            <Switch
                id=switch_id.clone()
                checked=app.active
                aria_label=texts::FIELD_ACTIVE
                on:click=move |_| active.update(|on| *on = !*on)
            />
        }
        .into_any()
    };
    let fields = ["name", "description", "grants"];
    let error_tenant = tenant.clone();
    let footer = (!read_only).then(|| {
        view! {
            <div class="flex justify-end">
                <Button
                    attr:r#type="button"
                    attr:disabled=move || !hydrated.get() || pending.get()
                    attr:data-app-action=marker("save", &app.id)
                    on:click=move |_| {
                        save.dispatch(());
                    }
                >
                    {texts::SAVE}
                </Button>
            </div>
        }
    });
    view! {
        <div class="flex flex-col gap-4" data-name="ApplicationSettings">
            {move || {
                general_error(error.get(), &fields)
                    .map(|error| view! { <ErrorAlert error=error tenant=error_tenant.clone() /> })
            }}
            <div class="grid gap-4 sm:grid-cols-2">
                <TextInput
                    id=format!("{prefix}-name")
                    field="name"
                    label=texts::FIELD_NAME
                    hint=texts::FIELD_NAME_HINT
                    read_only=read_only
                    value=name
                    error=error
                />
                <TextInput
                    id=format!("{prefix}-description")
                    field="description"
                    label=texts::FIELD_DESCRIPTION
                    read_only=read_only
                    value=description
                    error=error
                />
            </div>
            <Field class="gap-2">
                <div class="flex items-center gap-3">
                    {switch}
                    <FieldLabel html_for=switch_id>{texts::FIELD_ACTIVE}</FieldLabel>
                    {status_badge(app.active)}
                </div>
                <FieldDescription class="text-xs">{texts::FIELD_ACTIVE_HINT}</FieldDescription>
            </Field>
            <GrantsSection
                prefix=prefix.clone()
                modules=modules
                levels=levels
                read_only=read_only
                error=error
            />
            {footer}
        </div>
    }
    .into_any()
}

/// Token dell'applicazione, con «Revoca» sui token attivi se chi guarda può
/// agire.
#[component]
fn TokenGrid(
    app: ApplicationRow,
    tokens: Vec<TokenRow>,
    tenant: String,
    can_act: bool,
) -> impl IntoView {
    let columns = vec![
        GridColumn::new("label", texts::COL_LABEL, 150).grow(),
        GridColumn::new("prefix", texts::COL_PREFIX, 250).class("font-mono text-xs"),
        GridColumn::new("state", texts::COL_STATUS, 100),
        GridColumn::new("created", texts::COL_CREATED, 190).class("tabular-nums"),
        GridColumn::new("expires", texts::COL_EXPIRES, 190).class("tabular-nums"),
        GridColumn::new("last_used", texts::COL_LAST_USED, 190).class("tabular-nums"),
    ];
    let cell = Arc::new(|row: &TokenRow, column: &'static str| match column {
        "label" => match row.label.clone() {
            Some(label) => label.into_any(),
            None => {
                view! { <span class="text-muted-foreground">{texts::NO_LABEL}</span> }.into_any()
            }
        },
        "prefix" => row.prefix.clone().into_any(),
        "state" => token_badge(row.state),
        "created" => format_restart(row.created_unix).into_any(),
        "expires" => when(row.expires_unix, texts::NO_EXPIRY),
        _ => when(row.last_used_unix, texts::NEVER),
    });
    let revocable = |row: &TokenRow| row.state == TokenState::Active;
    let dialogs = tokens
        .iter()
        .filter(|row| can_act && revocable(row))
        .map(|row| {
            view! { <RevokeTokenDialog app=app.clone() token=row.clone() tenant=tenant.clone() /> }
        })
        .collect_view();
    let any = can_act && tokens.iter().any(revocable);
    let empty = || texts::NO_TOKENS;
    let row_key = Arc::new(|row: &TokenRow| row.id.clone());
    let row_href = Arc::new(|_: &TokenRow| None);
    let grid = if any {
        let actions = Arc::new(move |row: &TokenRow| {
            if !revocable(row) {
                return ().into_any();
            }
            view! {
                <RowDialogButton
                    key=marker("revoke", &row.id)
                    title=texts::REVOKE
                    variant=ButtonVariant::Destructive
                    attr:data-app-action=marker("revoke", &row.id)
                >
                    <Ban />
                </RowDialogButton>
            }
            .into_any()
        });
        view! {
            <ListGrid
                label=texts::TOKENS_TITLE
                columns=columns
                rows=Signal::stored(tokens)
                row_key=row_key
                cell=cell
                row_href=row_href
                actions=actions
                actions_width=64
                empty=empty
                unbounded=true
            />
        }
        .into_any()
    } else {
        view! {
            <ListGrid
                label=texts::TOKENS_TITLE
                columns=columns
                rows=Signal::stored(tokens)
                row_key=row_key
                cell=cell
                row_href=row_href
                empty=empty
                unbounded=true
            />
        }
        .into_any()
    };
    view! {
        <div class="-mt-3 h-0" data-name="TokenDialogs">{dialogs}</div>
        {grid}
    }
    .into_any()
}

/// «Revoca» di un token, con conferma.
#[component]
fn RevokeTokenDialog(app: ApplicationRow, token: TokenRow, tenant: String) -> impl IntoView {
    let hydrated = use_hydrated();
    let revoke = {
        let (tenant, id, token_id) = (tenant.clone(), app.id.clone(), token.id.clone());
        Action::new(move |_: &()| {
            ui_applications_token_revoke(tenant.clone(), id.clone(), token_id.clone())
        })
    };
    let pending = revoke.pending();
    let error = Signal::derive(move || revoke.value().get().and_then(Result::err));
    let done_href = format!("{}?esito=revocato", detail_href(&tenant, &app.id));
    Effect::new(move |_| {
        if let Some(Ok(())) = revoke.value().get() {
            go(&done_href);
        }
    });
    let name = token.label.clone().unwrap_or_else(|| token.prefix.clone());
    let question = format!("{} {name}?", texts::REVOKE);
    view! {
        <AlertDialog>
            <RowDialogKey key=marker("revoke", &token.id) />
            <AlertDialogContent class="max-w-lg">
                <AlertDialogBody>
                    <AlertDialogHeader>
                        <AlertDialogTitle>{question}</AlertDialogTitle>
                        <AlertDialogDescription>{texts::REVOKE_DESCRIPTION}</AlertDialogDescription>
                    </AlertDialogHeader>
                    <ActionError error=error tenant=tenant.clone() />
                    <AlertDialogFooter>
                        <AlertDialogClose>{texts::CANCEL}</AlertDialogClose>
                        <Button
                            variant=ButtonVariant::Destructive
                            attr:r#type="button"
                            attr:disabled=move || !hydrated.get() || pending.get()
                            on:click=move |_| {
                                revoke.dispatch(());
                            }
                        >
                            {texts::REVOKE}
                        </Button>
                    </AlertDialogFooter>
                </AlertDialogBody>
            </AlertDialogContent>
        </AlertDialog>
    }
    .into_any()
}

/// Il token appena creato (`value`), una volta sola, con la copia e
/// l'avviso; «Chiudi» ricarica la pagina da `close_href`. Lo usano anche i
/// token personali.
#[component]
pub(crate) fn TokenShown(value: String, #[prop(into)] close_href: String) -> impl IntoView {
    view! {
        <div class="flex flex-col gap-3" data-name="NewTokenValue">
            <Alert class="border-amber-500/50 text-amber-800 dark:text-amber-300" attr:role="alert">
                <TriangleAlert />
                <AlertTitle>{texts::TOKEN_COPY_NOW}</AlertTitle>
                <AlertDescription>{texts::TOKEN_USAGE}</AlertDescription>
            </Alert>
            <CopyField label=texts::TOKEN_VALUE_LABEL id="new-token-value" value=value />
        </div>
        <DialogFooter>
            <Button attr:r#type="button" on:click=move |_| go(&close_href)>
                {texts::CLOSE}
            </Button>
        </DialogFooter>
    }
    .into_any()
}

/// «Nuovo token»: etichetta e scadenza facoltative; poi il token mostrato
/// una volta.
#[component]
fn NewTokenDialog(app: ApplicationRow, tenant: String) -> impl IntoView {
    let hydrated = use_hydrated();
    let label = RwSignal::new(String::new());
    let expires = RwSignal::new(String::new());
    let create = {
        let (tenant, id) = (tenant.clone(), app.id.clone());
        Action::new(move |_: &()| {
            let (tenant, id) = (tenant.clone(), id.clone());
            let (label, expires) = (label.get_untracked(), expires.get_untracked());
            async move { ui_applications_token_create(tenant, id, label, expires).await }
        })
    };
    let pending = create.pending();
    let error = Signal::derive(move || create.value().get().and_then(Result::err));
    let created = move || create.value().get().and_then(Result::ok);
    let close_href = detail_href(&tenant, &app.id);
    let anchor = NodeRef::<leptos::html::Div>::new();
    reload_when_closed(
        anchor,
        Signal::derive(move || matches!(create.value().get(), Some(Ok(_)))),
        close_href.clone(),
    );
    let fields = ["label", "expires_at"];
    let title = format!("{} — {}", texts::NEW_TOKEN, app.name);
    view! {
        <Dialog>
            <DialogTrigger
                variant=ButtonVariant::Default
                size=ButtonSize::Sm
                attr:data-app-action=marker("new-token", &app.id)
            >
                {texts::NEW_TOKEN}
            </DialogTrigger>
            <DialogContent class="max-w-lg overflow-y-auto">
                <DialogBody>
                    <div class="flex flex-col gap-4" data-name="NewTokenDialog" node_ref=anchor>
                        <DialogHeader class="pr-6">
                            <DialogTitle>
                                {move || if created().is_some() { texts::TOKEN_SHOWN_TITLE.to_string() } else { title.clone() }}
                            </DialogTitle>
                        </DialogHeader>
                        {move || {
                            match created() {
                                Some(created) => {
                                    view! { <TokenShown value=created.value close_href=close_href.clone() /> }
                                        .into_any()
                                }
                                None => {
                                    let tenant = tenant.clone();
                                    view! {
                                        {move || {
                                            general_error(error.get(), &fields)
                                                .map(|error| view! { <ErrorAlert error=error tenant=tenant.clone() /> })
                                        }}
                                        <TextInput
                                            id="token-new-label"
                                            field="label"
                                            label=texts::FIELD_LABEL
                                            hint=texts::FIELD_LABEL_HINT
                                            value=label
                                            error=error
                                        />
                                        <div class="flex flex-col gap-1">
                                            <DateField
                                                name="token-expires"
                                                label=texts::FIELD_EXPIRES
                                                value=String::new()
                                                bind=expires
                                            />
                                            {move || {
                                                field_error(error.get(), "expires_at")
                                                    .map(|message| view! { <FieldError>{message}</FieldError> })
                                            }}
                                            <span class="text-xs text-muted-foreground">{texts::FIELD_EXPIRES_HINT}</span>
                                        </div>
                                        <DialogFooter>
                                            <DialogClose>{texts::CANCEL}</DialogClose>
                                            <Button
                                                attr:r#type="button"
                                                attr:disabled=move || !hydrated.get() || pending.get()
                                                on:click=move |_| {
                                                    create.dispatch(());
                                                }
                                            >
                                                {texts::CREATE_TOKEN}
                                            </Button>
                                        </DialogFooter>
                                    }
                                        .into_any()
                                }
                            }
                        }}
                    </div>
                </DialogBody>
            </DialogContent>
        </Dialog>
    }
    .into_any()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn next_page_keeps_the_search() {
        assert_eq!(
            next_page_href("acme", "gestionale paghe", "Crm"),
            "/acme/admin/applications?q=gestionale%20paghe&dopo=Crm"
        );
        assert_eq!(
            next_page_href("acme", " ", "Crm"),
            "/acme/admin/applications?dopo=Crm"
        );
    }

    #[test]
    fn notices_from_the_url() {
        assert_eq!(
            applications_notice(Some("revocato".to_string())),
            Some(texts::TOKEN_REVOKED_DONE)
        );
        assert_eq!(applications_notice(Some("altro".to_string())), None);
        assert_eq!(applications_notice(None), None);
    }
}
