//! Token personali (Fase 4, pezzo 10, spec §19).
//!
//! - `/{t}/admin/me/tokens` («I miei token», ogni utente del tenant): i
//!   token dell'utente con etichetta, prefisso, permessi, accesso ai dati
//!   personali, scadenza, ultimo uso e stato; «Nuovo token» solo con
//!   `PersonalTokens: Scrittura` dai propri ruoli (altrimenti l'avviso),
//!   «Revoca» con conferma.
//! - `/{t}/admin/personal-tokens` («Token personali», `Users: Elenco`):
//!   i token di tutto il tenant con i filtri per utente e stato, il
//!   dettaglio in un pannello laterale (permessi effettivi e se funzionano
//!   adesso) e «Revoca» solo dove il servizio la accetterebbe.
//!
//! Il token nuovo si vede una volta, nel dialogo, solo nel client (dalla
//! risposta della server function: mai nell'HTML della pagina); «Chiudi»
//! ricarica l'elenco. Le regole (§7, §8) le decide il servizio: qui arrivano
//! già come `can_create`, `can_revoke` e `max_level`.

use crate::components::ui::alert::{Alert, AlertDescription, AlertTitle};
use crate::components::ui::alert_dialog::{
    AlertDialog, AlertDialogBody, AlertDialogClose, AlertDialogContent, AlertDialogDescription,
    AlertDialogFooter, AlertDialogHeader, AlertDialogTitle,
};
use crate::components::ui::badge::{Badge, BadgeVariant};
use crate::components::ui::button::{Button, ButtonSize, ButtonVariant};
use crate::components::ui::checkbox::Checkbox;
use crate::components::ui::dialog::{
    Dialog, DialogBody, DialogClose, DialogContent, DialogDescription, DialogFooter, DialogHeader,
    DialogTitle, DialogTrigger,
};
use crate::components::ui::field::{
    Field, FieldContent, FieldDescription, FieldError, FieldLabel, FieldVariant,
};
use crate::components::ui::input::Input;
use crate::components::ui::sheet::{
    Sheet, SheetBody, SheetContent, SheetDescription, SheetHeader, SheetTitle, SheetTrigger,
};
use crate::pages::applications::{GrantsSection, TokenShown};
use crate::pages::dashboard::format_restart;
use crate::pages::manage::{
    CheckField, EmptyState, ErrorAlert, GridColumn, ListGrid, Loading, NoScriptNotice, SectionCard,
    SelectField, SuccessNotice, encode_query, field_error, general_error, link_button_class,
    use_hydrated,
};
use crate::pages::roles::{grant_levels, grants_field};
use crate::pages::users::{RowDialogButton, RowDialogKey, reload_when_closed};
use crate::pages::{PageHeader, TenantShell, path_param};
use crate::personal_tokens as texts;
use crate::server::{
    AccessLevel, ManageError, ModuleView, MyTokensPage as MyTokensView, PersonalTokenDetailView,
    PersonalTokenRow, PersonalTokensPage as PersonalTokensView, TokenGrantChoice,
    ui_my_token_create, ui_my_token_revoke, ui_my_tokens, ui_personal_token_get,
    ui_personal_token_revoke, ui_personal_tokens,
};
use icons::{Ban, Eye};
use leptos::prelude::*;
use leptos_router::hooks::use_query_map;
use std::sync::Arc;

/// Avviso dell'esito dall'URL (`?esito=…`).
pub fn personal_tokens_notice(outcome: Option<String>) -> Option<&'static str> {
    Some(match outcome.as_deref()? {
        "revocato" => texts::TOKEN_REVOKED_DONE,
        _ => return None,
    })
}

/// Va alla pagina `path` caricandola dal server.
fn go(path: &str) {
    if let Some(window) = web_sys::window() {
        let _ = window.location().set_href(path);
    }
}

fn mine_href(tenant: &str) -> String {
    format!("/{tenant}/admin/me/tokens")
}

fn admin_href(tenant: &str) -> String {
    format!("/{tenant}/admin/personal-tokens")
}

/// Pagina dopo `cursor` di «I miei token».
fn mine_next_href(tenant: &str, cursor: &str) -> String {
    format!("{}?dopo={}", mine_href(tenant), encode_query(cursor))
}

/// Pagina dopo `cursor` di «Token personali», con i filtri.
fn admin_next_href(tenant: &str, user: &str, status: &str, cursor: &str) -> String {
    let mut query = String::new();
    if !user.is_empty() {
        query.push_str(&format!("utente={}&", encode_query(user)));
    }
    if !status.is_empty() {
        query.push_str(&format!("stato={}&", encode_query(status)));
    }
    format!(
        "{}?{query}dopo={}",
        admin_href(tenant),
        encode_query(cursor)
    )
}

/// Data e ora, o «Mai».
fn when(unix: Option<i64>) -> AnyView {
    match unix {
        Some(unix) => format_restart(unix).into_any(),
        None => view! { <span class="text-muted-foreground">{texts::NEVER}</span> }.into_any(),
    }
}

fn status_badge(status: &str) -> AnyView {
    let variant = if status == "active" {
        BadgeVariant::Secondary
    } else {
        BadgeVariant::Outline
    };
    let text = texts::status_label(status);
    view! { <Badge variant=variant>{text}</Badge> }.into_any()
}

fn label_cell(label: &Option<String>) -> AnyView {
    match label.clone() {
        Some(label) => label.into_any(),
        None => view! { <span class="text-muted-foreground">{texts::NO_LABEL}</span> }.into_any(),
    }
}

fn prefix_cell(prefix: String) -> AnyView {
    view! { <Badge variant=BadgeVariant::Outline class="font-mono text-xs">{prefix}</Badge> }
        .into_any()
}

/// Chiave del dialogo di revoca del token `id`.
fn revoke_key(id: &str) -> String {
    format!("revoke:{id}")
}

/// Un token si revoca se non lo è già e chi guarda può.
fn revocable(row: &PersonalTokenRow) -> bool {
    row.can_revoke && row.status != "revoked"
}

// ------------------------------------------------------ «I miei token» ----

/// Pagina «I miei token».
#[component]
pub fn MyTokensPage() -> impl IntoView {
    let tenant = path_param("tenant");
    let query = use_query_map().read_untracked();
    let notice = personal_tokens_notice(query.get("esito"));
    let after = query.get("dopo").unwrap_or_default();
    let data = {
        let tenant = tenant.clone();
        Resource::new(|| (), move |_| ui_my_tokens(tenant.clone(), after.clone()))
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
                                    view! { <MyTokensBody view=view tenant=tenant notice=notice /> }
                                        .into_any()
                                }
                                Err(error) => {
                                    view! {
                                        <PageHeader
                                            title=texts::PAGE_TITLE_MINE
                                            description=texts::MINE_DESCRIPTION
                                        />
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
fn MyTokensBody(view: MyTokensView, tenant: String, notice: Option<&'static str>) -> impl IntoView {
    let actions = view.can_create.then(|| {
        view! { <NewTokenDialog tenant=tenant.clone() choices=view.choices.clone() /> }.into_any()
    });
    let no_permission = (!view.can_create).then(|| {
        view! {
            <Alert attr:role="status">
                <AlertDescription>{texts::CREATE_NEEDS_PERMISSION}</AlertDescription>
            </Alert>
        }
    });
    let next = view.next_after.clone().map(|cursor| {
        let href = mine_next_href(&tenant, &cursor);
        view! {
            <div>
                <a href=href rel="external" class=link_button_class(ButtonVariant::Outline)>
                    {texts::LOAD_MORE}
                </a>
            </div>
        }
    });
    let dialogs = view
        .items
        .iter()
        .filter(|row| revocable(row))
        .map(|row| {
            view! { <RevokeTokenDialog token=row.clone() tenant=tenant.clone() admin=false /> }
        })
        .collect_view();
    let columns = vec![
        GridColumn::new("label", texts::COL_LABEL, 150).grow(),
        GridColumn::new("prefix", texts::COL_PREFIX, 270),
        GridColumn::new("grants", texts::COL_GRANTS, 170),
        GridColumn::new("me_access", texts::COL_ME_ACCESS, 100),
        GridColumn::new("expires", texts::COL_EXPIRES, 190).class("tabular-nums"),
        GridColumn::new("last_used", texts::COL_LAST_USED, 190).class("tabular-nums"),
        GridColumn::new("status", texts::COL_STATUS, 100),
    ];
    let cell = Arc::new(
        |row: &PersonalTokenRow, column: &'static str| match column {
            "label" => label_cell(&row.label),
            "prefix" => prefix_cell(row.prefix.clone()),
            "grants" => row.grants_label.clone().into_any(),
            "me_access" => texts::yes_no(row.me_access).into_any(),
            "expires" => format_restart(row.expires_at).into_any(),
            "last_used" => when(row.last_used_at),
            _ => status_badge(&row.status),
        },
    );
    let any = view.items.iter().any(revocable);
    let row_key = Arc::new(|row: &PersonalTokenRow| row.id.clone());
    let row_href = Arc::new(|_: &PersonalTokenRow| None);
    let actions_cell = Arc::new(|row: &PersonalTokenRow| {
        if !revocable(row) {
            return ().into_any();
        }
        view! {
            <RowDialogButton
                key=revoke_key(&row.id)
                title=texts::REVOKE
                variant=ButtonVariant::Destructive
                user_action=format!("revoke:{}", row.id)
            >
                <Ban />
            </RowDialogButton>
        }
        .into_any()
    });
    let grid = if view.items.is_empty() {
        view! { <EmptyState title=texts::NO_TOKENS description=texts::NO_TOKENS_MINE /> }.into_any()
    } else if any {
        view! {
            <ListGrid
                label=texts::PAGE_TITLE_MINE
                columns=columns
                rows=Signal::stored(view.items)
                row_key=row_key
                cell=cell
                row_href=row_href
                actions=actions_cell
                actions_width=64
                empty=|| ()
                unbounded=true
            />
        }
        .into_any()
    } else {
        view! {
            <ListGrid
                label=texts::PAGE_TITLE_MINE
                columns=columns
                rows=Signal::stored(view.items)
                row_key=row_key
                cell=cell
                row_href=row_href
                empty=|| ()
                unbounded=true
            />
        }
        .into_any()
    };
    view! {
        <PageHeader
            title=texts::PAGE_TITLE_MINE
            description=texts::MINE_DESCRIPTION
            actions=actions
        />
        {notice.map(|message| view! { <SuccessNotice message=message /> })}
        {no_permission}
        <NoScriptNotice />
        <div class="-mt-3 h-0" data-name="TokenDialogs">{dialogs}</div>
        {grid}
        <p class="text-xs text-muted-foreground">{texts::MINE_LIMIT_HINT}</p>
        {next}
    }
    .into_any()
}

/// «Revoca» di un token, con conferma: dall'elenco dell'utente o da quello
/// dell'amministratore.
#[component]
fn RevokeTokenDialog(token: PersonalTokenRow, tenant: String, admin: bool) -> impl IntoView {
    let hydrated = use_hydrated();
    let revoke = {
        let (tenant, id) = (tenant.clone(), token.id.clone());
        Action::new(move |_: &()| {
            let (tenant, id) = (tenant.clone(), id.clone());
            async move {
                if admin {
                    ui_personal_token_revoke(tenant, id).await
                } else {
                    ui_my_token_revoke(tenant, id).await
                }
            }
        })
    };
    let pending = revoke.pending();
    let error = Signal::derive(move || revoke.value().get().and_then(Result::err));
    let base = if admin {
        admin_href(&tenant)
    } else {
        mine_href(&tenant)
    };
    let done_href = format!("{base}?esito=revocato");
    Effect::new(move |_| {
        if let Some(Ok(())) = revoke.value().get() {
            go(&done_href);
        }
    });
    let name = token.label.clone().unwrap_or_else(|| token.prefix.clone());
    let question = format!("{} {name}?", texts::REVOKE);
    let description = if admin {
        texts::REVOKE_ADMIN_DESCRIPTION
    } else {
        texts::REVOKE_DESCRIPTION
    };
    let error_tenant = tenant.clone();
    view! {
        <AlertDialog>
            <RowDialogKey key=revoke_key(&token.id) />
            <AlertDialogContent class="max-w-lg">
                <AlertDialogBody>
                    <AlertDialogHeader>
                        <AlertDialogTitle>{question}</AlertDialogTitle>
                        <AlertDialogDescription>{description}</AlertDialogDescription>
                    </AlertDialogHeader>
                    {move || {
                        error
                            .get()
                            .map(|error| view! { <ErrorAlert error=error tenant=error_tenant.clone() /> })
                    }}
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

/// I moduli scelti per l'editor dei permessi: il livello massimo è il
/// proprio, i livelli sopra sono spenti con la spiegazione.
fn module_views(choices: &[TokenGrantChoice]) -> Vec<ModuleView> {
    choices
        .iter()
        .map(|choice| ModuleView {
            module: choice.module.clone(),
            label: choice.label.clone(),
            description: String::new(),
            max_level: crate::users::level_from_label(&choice.max_level)
                .unwrap_or(AccessLevel::Nessuno),
        })
        .collect()
}

/// «Nuovo token»: etichetta, scadenza, permessi e accesso ai dati
/// personali; poi il token mostrato una volta.
#[component]
fn NewTokenDialog(tenant: String, choices: Vec<TokenGrantChoice>) -> impl IntoView {
    let hydrated = use_hydrated();
    let label = RwSignal::new(String::new());
    let days = RwSignal::new(texts::DEFAULT_EXPIRY_DAYS.to_string());
    let all_permissions = RwSignal::new(true);
    let me_access = RwSignal::new(true);
    let modules = module_views(&choices);
    let levels = grant_levels(&modules, &[]);
    let chosen = StoredValue::new(levels.clone());
    let create = {
        let tenant = tenant.clone();
        Action::new(move |_: &()| {
            let tenant = tenant.clone();
            let all = all_permissions.get_untracked();
            let grants = if all {
                String::new()
            } else {
                chosen.with_value(grants_field)
            };
            let label = label.get_untracked();
            let days = days.get_untracked().parse::<u32>().unwrap_or(0);
            let me_access = me_access.get_untracked();
            async move { ui_my_token_create(tenant, label, days, all, grants, me_access).await }
        })
    };
    let pending = create.pending();
    let error = Signal::derive(move || create.value().get().and_then(Result::err));
    let created = move || create.value().get().and_then(Result::ok);
    let close_href = mine_href(&tenant);
    let anchor = NodeRef::<leptos::html::Div>::new();
    reload_when_closed(
        anchor,
        Signal::derive(move || matches!(create.value().get(), Some(Ok(_)))),
        close_href.clone(),
    );
    let fields = ["label", "expires_at", "grants"];
    let day_options: Vec<(String, String)> = texts::EXPIRY_CHOICES
        .iter()
        .map(|days| (days.to_string(), texts::expiry_label(*days)))
        .collect();
    view! {
        <Dialog>
            <DialogTrigger
                variant=ButtonVariant::Default
                size=ButtonSize::Sm
                attr:data-token-action="new"
            >
                {texts::NEW_TOKEN}
            </DialogTrigger>
            <DialogContent class="max-w-2xl overflow-y-auto">
                <DialogBody>
                    <div class="flex flex-col gap-4" data-name="NewTokenDialog" node_ref=anchor>
                        <DialogHeader class="pr-6">
                            <DialogTitle>
                                {move || {
                                    if created().is_some() {
                                        texts::TOKEN_SHOWN_TITLE
                                    } else {
                                        texts::NEW_TOKEN
                                    }
                                }}
                            </DialogTitle>
                            <DialogDescription>{texts::MINE_DESCRIPTION}</DialogDescription>
                        </DialogHeader>
                        {move || match created() {
                            Some(created) => {
                                view! { <TokenShown value=created.value close_href=close_href.clone() /> }
                                    .into_any()
                            }
                            None => {
                                view! {
                                    <NewTokenForm
                                        tenant=tenant.clone()
                                        label=label
                                        days=days
                                        day_options=day_options.clone()
                                        all_permissions=all_permissions
                                        me_access=me_access
                                        modules=modules.clone()
                                        levels=levels.clone()
                                        error=error
                                        fields=fields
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
                                            {texts::CREATE_TOKEN}
                                        </Button>
                                    </DialogFooter>
                                }
                                    .into_any()
                            }
                        }}
                    </div>
                </DialogBody>
            </DialogContent>
        </Dialog>
    }
    .into_any()
}

/// I campi del dialogo «Nuovo token».
#[component]
fn NewTokenForm(
    tenant: String,
    label: RwSignal<String>,
    days: RwSignal<String>,
    day_options: Vec<(String, String)>,
    all_permissions: RwSignal<bool>,
    me_access: RwSignal<bool>,
    modules: Vec<ModuleView>,
    levels: crate::pages::roles::GrantLevels,
    #[prop(into)] error: Signal<Option<ManageError>>,
    fields: [&'static str; 3],
) -> impl IntoView {
    let label_error = move || field_error(error.get(), "label");
    let label_invalid = move || {
        if label_error().is_some() {
            "true"
        } else {
            "false"
        }
    };
    let expiry = Signal::derive(move || field_error(error.get(), "expires_at"));
    let editor = move || {
        (!all_permissions.get()).then(|| {
            view! {
                <GrantsSection
                    prefix="token-new"
                    modules=modules.clone()
                    levels=levels.clone()
                    read_only=false
                    error=error
                    title=texts::FIELD_GRANTS
                    hint=texts::FIELD_GRANTS_HINT
                />
            }
        })
    };
    view! {
        {move || {
            general_error(error.get(), &fields)
                .map(|error| view! { <ErrorAlert error=error tenant=tenant.clone() /> })
        }}
        <Field class="gap-2" attr:data-invalid=label_invalid>
            <FieldLabel html_for="token-new-label">{texts::FIELD_LABEL}</FieldLabel>
            <Input
                id="token-new-label"
                autocomplete="off"
                bind_value=label
                attr:aria-invalid=label_invalid
            />
            <FieldDescription class="text-xs">{texts::FIELD_LABEL_HINT}</FieldDescription>
            {move || label_error().map(|message| view! { <FieldError>{message}</FieldError> })}
        </Field>
        <div class="flex flex-col gap-1">
            <SelectField
                name="days"
                label=texts::FIELD_EXPIRY
                options=day_options
                selected=texts::DEFAULT_EXPIRY_DAYS.to_string()
                hint=texts::FIELD_EXPIRY_HINT
                bind=days
            />
            {move || expiry.get().map(|message| view! { <FieldError>{message}</FieldError> })}
        </div>
        <CheckField
            name="all_permissions"
            label=texts::FIELD_ALL_PERMISSIONS
            description=texts::FIELD_ALL_PERMISSIONS_HINT
            checked=true
            bind=all_permissions
        />
        {editor}
        <Field variant=FieldVariant::Horizontal class="items-start gap-3">
            <Checkbox
                attr:id="token-new-me-access"
                checked=me_access
                on_checked_change=Callback::new(move |on: bool| me_access.set(on))
                aria_label=texts::FIELD_ME_ACCESS
            />
            <FieldContent>
                <FieldLabel html_for="token-new-me-access">{texts::FIELD_ME_ACCESS}</FieldLabel>
                <FieldDescription class="text-xs">{texts::FIELD_ME_ACCESS_HINT}</FieldDescription>
            </FieldContent>
        </Field>
    }
    .into_any()
}

// ------------------------------------------------ «Token personali» ----

/// Pagina «Token personali» dell'amministratore.
#[component]
pub fn PersonalTokensPage() -> impl IntoView {
    let tenant = path_param("tenant");
    let query = use_query_map().read_untracked();
    let notice = personal_tokens_notice(query.get("esito"));
    let after = query.get("dopo").unwrap_or_default();
    let user = query.get("utente").unwrap_or_default();
    let status = query.get("stato").unwrap_or_default();
    let filters = (user.clone(), status.clone());
    let data = {
        let tenant = tenant.clone();
        Resource::new(
            || (),
            move |_| {
                ui_personal_tokens(tenant.clone(), user.clone(), status.clone(), after.clone())
            },
        )
    };
    view! {
        <TenantShell>
            <div class="flex w-full min-w-0 flex-col gap-3">
                <Suspense fallback=Loading>
                    {move || {
                        let tenant = tenant.clone();
                        let filters = filters.clone();
                        Suspend::new(async move {
                            match data.await {
                                Ok(view) => {
                                    view! {
                                        <PersonalTokensBody
                                            view=view
                                            tenant=tenant
                                            notice=notice
                                            filters=filters
                                        />
                                    }
                                        .into_any()
                                }
                                Err(error) => {
                                    view! {
                                        <PageHeader
                                            title=texts::PAGE_TITLE_ADMIN
                                            description=texts::ADMIN_DESCRIPTION
                                        />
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

/// Scelte dei filtri: «tutti» e poi una per voce.
fn with_all(
    all: &str,
    options: impl IntoIterator<Item = (String, String)>,
) -> Vec<(String, String)> {
    std::iter::once((String::new(), all.to_string()))
        .chain(options)
        .collect()
}

#[component]
fn PersonalTokensBody(
    view: PersonalTokensView,
    tenant: String,
    notice: Option<&'static str>,
    filters: (String, String),
) -> impl IntoView {
    let (user, status) = filters;
    let filtered = !user.is_empty() || !status.is_empty();
    let detail = Action::new({
        let tenant = tenant.clone();
        move |id: &String| {
            let (tenant, id) = (tenant.clone(), id.clone());
            async move { ui_personal_token_get(tenant, id).await }
        }
    });
    let next = view.next_after.clone().map(|cursor| {
        let href = admin_next_href(&tenant, &user, &status, &cursor);
        view! {
            <div>
                <a href=href rel="external" class=link_button_class(ButtonVariant::Outline)>
                    {texts::LOAD_MORE}
                </a>
            </div>
        }
    });
    let dialogs = view
        .items
        .iter()
        .filter(|row| revocable(row))
        .map(|row| {
            view! { <RevokeTokenDialog token=row.clone() tenant=tenant.clone() admin=true /> }
        })
        .collect_view();
    let columns = vec![
        GridColumn::new("user", texts::COL_USER, 200).grow(),
        GridColumn::new("label", texts::COL_LABEL, 150),
        GridColumn::new("prefix", texts::COL_PREFIX, 270),
        GridColumn::new("status", texts::COL_STATUS, 100),
        GridColumn::new("expires", texts::COL_EXPIRES, 190).class("tabular-nums"),
        GridColumn::new("last_used", texts::COL_LAST_USED, 190).class("tabular-nums"),
    ];
    let cell = Arc::new(
        |row: &PersonalTokenRow, column: &'static str| match column {
            "user" => crate::users::user_label(&row.display_name, &row.username).into_any(),
            "label" => label_cell(&row.label),
            "prefix" => prefix_cell(row.prefix.clone()),
            "status" => status_badge(&row.status),
            "expires" => format_restart(row.expires_at).into_any(),
            _ => when(row.last_used_at),
        },
    );
    let row_key = Arc::new(|row: &PersonalTokenRow| row.id.clone());
    let row_href = Arc::new(|_: &PersonalTokenRow| None);
    let actions_cell = Arc::new(move |row: &PersonalTokenRow| {
        let id = row.id.clone();
        let revoke = revocable(row).then(|| {
            view! {
                <RowDialogButton
                    key=revoke_key(&row.id)
                    title=texts::REVOKE
                    variant=ButtonVariant::Destructive
                    user_action=format!("revoke:{}", row.id)
                >
                    <Ban />
                </RowDialogButton>
            }
        });
        view! {
            <div class="flex items-center gap-1">
                <RowDialogButton
                    key=TOKEN_SHEET_KEY
                    title=texts::DETAILS
                    user_action=format!("detail:{}", row.id)
                    on:click=move |_| {
                        detail.dispatch(id.clone());
                    }
                >
                    <Eye />
                </RowDialogButton>
                {revoke}
            </div>
        }
        .into_any()
    });
    let user_options = with_all(texts::FILTER_ALL_USERS, view.users.clone());
    let status_options = with_all(
        texts::FILTER_ALL_STATUSES,
        ["active", "expired", "revoked"]
            .into_iter()
            .map(|status| (status.to_string(), texts::status_label(status).to_string())),
    );
    view! {
        <PageHeader title=texts::PAGE_TITLE_ADMIN description=texts::ADMIN_DESCRIPTION />
        {notice.map(|message| view! { <SuccessNotice message=message /> })}
        <NoScriptNotice />
        <form method="get" class="flex flex-wrap items-end gap-3" data-name="TokenFilters">
            <div class="w-full sm:w-72">
                <SelectField
                    name="utente"
                    label=texts::FILTER_USER
                    options=user_options
                    selected=user
                />
            </div>
            <div class="w-full sm:w-48">
                <SelectField
                    name="stato"
                    label=texts::FILTER_STATUS
                    options=status_options
                    selected=status
                />
            </div>
            <Button attr:r#type="submit" variant=ButtonVariant::Outline size=ButtonSize::Sm>
                {texts::APPLY_FILTERS}
            </Button>
        </form>
        <div class="-mt-3 h-0" data-name="TokenDialogs">{dialogs}</div>
        <TokenSheet tenant=tenant.clone() detail=detail />
        {if view.items.is_empty() {
            let description = if !filtered {
                texts::NO_TOKENS_ADMIN
            } else {
                texts::NO_TOKENS_FILTERED
            };
            view! { <EmptyState title=texts::NO_TOKENS description=description /> }.into_any()
        } else {
            view! {
                <ListGrid
                    label=texts::PAGE_TITLE_ADMIN
                    columns=columns
                    rows=Signal::stored(view.items)
                    row_key=row_key
                    cell=cell
                    row_href=row_href
                    actions=actions_cell
                    actions_width=96
                    empty=|| ()
                    unbounded=true
                />
            }
            .into_any()
        }}
        {next}
    }
    .into_any()
}

/// Chiave del pannello laterale del dettaglio, aperto da «Dettagli» di ogni
/// riga (un solo pannello, fuori dalla griglia).
const TOKEN_SHEET_KEY: &str = "sheet:token";

/// Pannello laterale del dettaglio di un token: carica il token scelto da
/// `detail` (permessi effettivi, se funziona adesso e perché no).
#[component]
fn TokenSheet(
    tenant: String,
    detail: Action<String, Result<PersonalTokenDetailView, ManageError>>,
) -> impl IntoView {
    let pending = detail.pending();
    view! {
        <Sheet>
            <SheetTrigger
                class="hidden"
                attr:tabindex="-1"
                attr:aria-hidden="true"
                attr:data-row-dialog=TOKEN_SHEET_KEY
            >
                ""
            </SheetTrigger>
            <SheetContent class="w-full max-w-md">
                <SheetHeader class="px-0 pt-0">
                    <SheetTitle>{texts::DETAIL_TITLE}</SheetTitle>
                    <SheetDescription>{texts::DETAIL_DESCRIPTION}</SheetDescription>
                </SheetHeader>
                <SheetBody>
                    {move || {
                        if pending.get() {
                            return view! { <Loading /> }.into_any();
                        }
                        match detail.value().get() {
                            Some(Ok(view)) => view! { <TokenDetail view=view /> }.into_any(),
                            Some(Err(error)) => {
                                view! { <ErrorAlert error=error tenant=tenant.clone() /> }.into_any()
                            }
                            None => ().into_any(),
                        }
                    }}
                </SheetBody>
            </SheetContent>
        </Sheet>
    }
    .into_any()
}

/// Una voce di sola lettura del dettaglio: nome e valore in un `Field`.
#[component]
fn DetailField(label: &'static str, children: Children) -> impl IntoView {
    view! {
        <Field class="gap-1">
            <FieldLabel class="text-xs font-normal text-muted-foreground">{label}</FieldLabel>
            <FieldDescription class="text-sm text-foreground">{children()}</FieldDescription>
        </Field>
    }
    .into_any()
}

/// Il contenuto del pannello: dati del token, se funziona adesso e
/// permessi effettivi, in tre schede.
#[component]
fn TokenDetail(view: PersonalTokenDetailView) -> impl IntoView {
    let row = view.row;
    let permissions = if view.permissions.is_empty() {
        view! { <EmptyState title=texts::DETAIL_PERMISSIONS description=texts::DETAIL_NO_PERMISSIONS /> }
            .into_any()
    } else {
        let items = view
            .permissions
            .into_iter()
            .map(|(module, level)| {
                view! { <Badge variant=BadgeVariant::Outline>{format!("{module}: {level}")}</Badge> }
            })
            .collect_view();
        view! { <div class="flex flex-wrap gap-2" data-name="EffectivePermissions">{items}</div> }
            .into_any()
    };
    let usable = if view.usable {
        view! { <Badge variant=BadgeVariant::Secondary>{texts::DETAIL_USABLE}</Badge> }.into_any()
    } else {
        let reason = view
            .unusable_reason
            .as_deref()
            .map(texts::unusable_label)
            .unwrap_or_default();
        view! {
            <Alert attr:role="status" attr:data-name="UnusableReason">
                <AlertTitle>{texts::DETAIL_NOT_USABLE}</AlertTitle>
                <AlertDescription>{reason}</AlertDescription>
            </Alert>
        }
        .into_any()
    };
    view! {
        <div class="flex flex-col gap-4" data-name="TokenDetail">
            <SectionCard title=texts::DETAIL_TITLE>
                <div class="flex flex-col gap-3">
                    <DetailField label=texts::COL_USER>
                        {crate::users::user_label(&row.display_name, &row.username)}
                    </DetailField>
                    <DetailField label=texts::COL_LABEL>{label_cell(&row.label)}</DetailField>
                    <DetailField label=texts::COL_PREFIX>{prefix_cell(row.prefix.clone())}</DetailField>
                    <DetailField label=texts::COL_STATUS>{status_badge(&row.status)}</DetailField>
                    <DetailField label=texts::COL_GRANTS>{row.grants_label.clone()}</DetailField>
                    <DetailField label=texts::COL_ME_ACCESS>{texts::yes_no(row.me_access)}</DetailField>
                    <DetailField label=texts::COL_EXPIRES>{format_restart(row.expires_at)}</DetailField>
                    <DetailField label=texts::COL_LAST_USED>{when(row.last_used_at)}</DetailField>
                </div>
            </SectionCard>
            <SectionCard title=texts::DETAIL_USABLE>{usable}</SectionCard>
            <SectionCard title=texts::DETAIL_PERMISSIONS>{permissions}</SectionCard>
        </div>
    }
    .into_any()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn next_page_keeps_the_filters() {
        assert_eq!(
            mine_next_href("acme", "a b"),
            "/acme/admin/me/tokens?dopo=a%20b"
        );
        assert_eq!(
            admin_next_href("acme", "u1", "revoked", "c1"),
            "/acme/admin/personal-tokens?utente=u1&stato=revoked&dopo=c1"
        );
        assert_eq!(
            admin_next_href("acme", "", "", "c1"),
            "/acme/admin/personal-tokens?dopo=c1"
        );
    }

    #[test]
    fn notices_from_the_url() {
        assert_eq!(
            personal_tokens_notice(Some("revocato".to_string())),
            Some(texts::TOKEN_REVOKED_DONE)
        );
        assert_eq!(personal_tokens_notice(Some("altro".to_string())), None);
        assert_eq!(personal_tokens_notice(None), None);
    }

    #[test]
    fn choices_become_editor_modules() {
        let modules = module_views(&[TokenGrantChoice {
            module: "Cdr".to_string(),
            label: "Registro chiamate".to_string(),
            max_level: "Lettura".to_string(),
        }]);
        assert_eq!(modules[0].max_level, AccessLevel::Lettura);
    }
}
