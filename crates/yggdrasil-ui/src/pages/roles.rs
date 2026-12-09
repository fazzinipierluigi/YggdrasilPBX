//! Ruoli del tenant (`/{t}/admin/roles`, Fase 4, pezzo 1, spec §11), con
//! `Users: Elenco`: griglia con nome, identificativo, sistema sì o no,
//! numero di utenti e priorità; l'editor ha una riga per modulo (nome,
//! descrizione, scelta del livello) e spegne i livelli sopra i propri, con
//! la spiegazione. I ruoli di sistema e quelli sopra i propri permessi si
//! vedono in sola lettura; le regole (§6.2) le decide il servizio, qui
//! arrivano già come `editable`, `deletable` e `max_level`.

use crate::components::ui::alert_dialog::{
    AlertDialog, AlertDialogBody, AlertDialogClose, AlertDialogContent, AlertDialogDescription,
    AlertDialogFooter, AlertDialogHeader, AlertDialogTitle,
};
use crate::components::ui::badge::{Badge, BadgeVariant};
use crate::components::ui::button::{Button, ButtonSize, ButtonVariant};
use crate::components::ui::dialog::{
    Dialog, DialogBody, DialogClose, DialogContent, DialogDescription, DialogFooter, DialogHeader,
    DialogTitle, DialogTrigger,
};
use crate::components::ui::field::{Field, FieldDescription, FieldError, FieldLabel};
use crate::components::ui::input::{Input, InputType};
use crate::components::ui::select_native::SelectNative;
use crate::pages::manage::{
    ErrorAlert, GridColumn, ListGrid, Loading, NoScriptNotice, SuccessNotice, field_error,
    general_error, use_hydrated,
};
use crate::pages::users::{RowDialogButton, RowDialogKey};
use crate::pages::{PageHeader, TenantShell, path_param};
use crate::server::{
    AccessLevel, GrantView, ManageError, ModuleView, RoleRow, RolesView, ui_roles_create,
    ui_roles_delete, ui_roles_list, ui_roles_update,
};
use crate::users::{self as texts};
use icons::{Eye, Pencil, Trash2};
use leptos::prelude::*;
use leptos_router::hooks::use_query_map;
use std::sync::Arc;

/// Avviso dell'esito dall'URL (`?esito=…`).
pub fn roles_notice(outcome: Option<String>) -> Option<&'static str> {
    Some(match outcome.as_deref()? {
        "creato" => texts::ROLE_CREATED,
        "salvato" => texts::ROLE_SAVED,
        "eliminato" => texts::ROLE_DELETED,
        _ => return None,
    })
}

/// Va alla pagina `path` caricandola dal server.
fn go(path: &str) {
    if let Some(window) = web_sys::window() {
        let _ = window.location().set_href(path);
    }
}

/// Pagina «Ruoli» del tenant.
#[component]
pub fn RolesPage() -> impl IntoView {
    let tenant = path_param("tenant");
    let query = use_query_map().read_untracked();
    let notice = roles_notice(query.get("esito"));
    let data = {
        let tenant = tenant.clone();
        Resource::new(|| (), move |_| ui_roles_list(tenant.clone()))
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
                                    view! { <RolesBody view=view tenant=tenant notice=notice /> }.into_any()
                                }
                                Err(error) => {
                                    view! {
                                        <PageHeader title=texts::ROLES_TITLE description=texts::ROLES_DESCRIPTION />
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

/// Come si apre l'editor.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Editor {
    New,
    Edit(RoleRow),
    /// Sola lettura (ruolo di sistema o sopra i propri permessi, o chi
    /// guarda non scrive).
    View(RoleRow),
}

#[component]
fn RolesBody(view: RolesView, tenant: String, notice: Option<&'static str>) -> impl IntoView {
    let modules = Arc::new(view.modules.clone());
    let max_priority = view.max_priority;
    let actions = view.can_write.then(|| {
        view! {
            <RoleDialog
                editor=Editor::New
                modules=modules.clone()
                max_priority=max_priority
                tenant=tenant.clone()
            />
        }
        .into_any()
    });
    let columns = vec![
        GridColumn::new("name", texts::FIELD_ROLE_NAME, 200).grow(),
        GridColumn::new("slug", texts::FIELD_ROLE_SLUG, 170).class("font-mono"),
        GridColumn::new("system", texts::COL_SYSTEM, 90),
        GridColumn::new("users", texts::COL_ROLE_USERS, 90).class("tabular-nums"),
        GridColumn::new("priority", texts::COL_PRIORITY, 90).class("tabular-nums"),
    ];
    let cell = Arc::new(|row: &RoleRow, column: &'static str| match column {
        "name" => {
            let description = row.description.clone().map(|text| {
                let title = text.clone();
                view! { <span class="truncate text-xs text-muted-foreground" title=title>{text}</span> }
            });
            view! {
                <span class="flex min-w-0 items-baseline gap-2">
                    <span class="font-medium">{row.name.clone()}</span>
                    {description}
                </span>
            }
            .into_any()
        }
        "slug" => row.slug.clone().into_any(),
        "system" => {
            if row.is_system {
                view! { <Badge variant=BadgeVariant::Secondary>{texts::YES}</Badge> }.into_any()
            } else {
                view! { <span class="text-muted-foreground">{texts::NO}</span> }.into_any()
            }
        }
        "users" => row.users.to_string().into_any(),
        _ => row.priority.to_string().into_any(),
    });
    let can_write = view.can_write;
    // Prima i dialoghi delle righe (fuori dalla griglia), poi la griglia con
    // i pulsanti che li aprono.
    let editor_of = move |row: &RoleRow| {
        if can_write && row.editable {
            Editor::Edit(row.clone())
        } else {
            Editor::View(row.clone())
        }
    };
    let dialogs = view
        .roles
        .iter()
        .map(|row| {
            let delete = (can_write && row.deletable)
                .then(|| view! { <DeleteRoleDialog row=row.clone() tenant=tenant.clone() /> });
            view! {
                <RoleDialog
                    editor=editor_of(row)
                    modules=modules.clone()
                    max_priority=max_priority
                    tenant=tenant.clone()
                />
                {delete}
            }
        })
        .collect_view();
    let row_actions = Arc::new(move |row: &RoleRow| {
        let open = match editor_of(row) {
            Editor::Edit(_) => view! {
                <RowDialogButton key=format!("role:{}", row.slug) title=texts::EDIT_ROLE>
                    <Pencil />
                </RowDialogButton>
            }
            .into_any(),
            _ => view! {
                <RowDialogButton key=format!("role:{}", row.slug) title=texts::VIEW_ROLE>
                    <Eye />
                </RowDialogButton>
            }
            .into_any(),
        };
        let delete = (can_write && row.deletable).then(|| {
            view! {
                <RowDialogButton
                    key=format!("delete-role:{}", row.slug)
                    title=texts::DELETE_ROLE
                    variant=ButtonVariant::Destructive
                >
                    <Trash2 />
                </RowDialogButton>
            }
        });
        view! { <div class="flex items-center gap-1">{open}{delete}</div> }.into_any()
    });
    view! {
        <PageHeader title=texts::ROLES_TITLE description=texts::ROLES_DESCRIPTION actions=actions />
        {notice.map(|message| view! { <SuccessNotice message=message /> })}
        <NoScriptNotice />
        <div class="-mt-3 h-0" data-name="RoleDialogs">{dialogs}</div>
        <ListGrid
            label=texts::ROLES_TITLE
            columns=columns
            rows=Signal::stored(view.roles)
            row_key=Arc::new(|row: &RoleRow| row.slug.clone())
            cell=cell
            row_href=Arc::new(|_: &RoleRow| None)
            actions=row_actions
            actions_width=96
            empty=|| texts::NO_ROLES
            unbounded=true
        />
    }
    .into_any()
}

/// Livello di `module` nelle voci (`Nessuno` se assente).
fn level_in(grants: &[GrantView], module: &str) -> AccessLevel {
    grants
        .iter()
        .find(|grant| grant.module == module)
        .map_or(AccessLevel::Nessuno, |grant| grant.level)
}

/// Livello scelto per ogni modulo dell'editor dei permessi, nell'ordine dei
/// moduli.
pub type GrantLevels = Vec<(String, RwSignal<AccessLevel>)>;

/// Livelli iniziali dell'editor: uno per modulo di `modules`, da `grants`.
pub fn grant_levels(modules: &[ModuleView], grants: &[GrantView]) -> GrantLevels {
    modules
        .iter()
        .map(|module| {
            (
                module.module.clone(),
                RwSignal::new(level_in(grants, &module.module)),
            )
        })
        .collect()
}

/// Campo `grants` delle server function dai livelli scelti
/// (`Extensions:Scrittura,Cdr:Lettura`, senza le voci `Nessuno`).
pub fn grants_field(levels: &GrantLevels) -> String {
    texts::join_grants(
        &levels
            .iter()
            .map(|(module, level)| GrantView {
                module: module.clone(),
                level: level.get_untracked(),
            })
            .collect::<Vec<_>>(),
    )
}

/// Editor dei permessi: una riga per modulo (nome, descrizione, scelta del
/// livello), con i livelli sopra i propri spenti e spiegati. Lo usano i
/// ruoli e le applicazioni; `hidden` toglie dei moduli (per nome come
/// nell'API) anche se il server li mandasse.
#[component]
pub fn GrantsEditor(
    #[prop(into)] prefix: String,
    modules: Vec<ModuleView>,
    levels: GrantLevels,
    read_only: bool,
    #[prop(optional)] hidden: &'static [&'static str],
) -> impl IntoView {
    let rows = levels
        .into_iter()
        .zip(modules)
        .filter(|(_, module)| !hidden.contains(&module.module.as_str()))
        .map(|((_, level), module)| {
            view! { <ModuleRow prefix=prefix.clone() module=module level=level read_only=read_only /> }
        })
        .collect_view();
    view! { <ul class="flex flex-col" data-name="GrantsEditor">{rows}</ul> }.into_any()
}

/// Una riga dell'editor: il modulo, la sua descrizione e la scelta del
/// livello; i livelli sopra `max_level` sono spenti (se l'editor si può
/// usare).
#[component]
fn ModuleRow(
    prefix: String,
    module: ModuleView,
    level: RwSignal<AccessLevel>,
    read_only: bool,
) -> impl IntoView {
    let id = format!("{prefix}-level-{}", module.module);
    let value = RwSignal::new(texts::level_label(level.get_untracked()).to_string());
    let options = texts::LEVELS
        .iter()
        .map(|(option, label)| {
            let option = *option;
            let above = !read_only && option > module.max_level;
            let marker = above.then(|| format!("{}:{}", module.module, label));
            let text = if above {
                format!("{label} — {}", texts::LEVEL_ABOVE_OWN)
            } else {
                (*label).to_string()
            };
            view! {
                <option
                    value=*label
                    disabled=above
                    data-above-own=marker
                    selected=move || level.get() == option
                >
                    {text}
                </option>
            }
        })
        .collect_view();
    let select = if read_only {
        view! {
            <Badge variant=BadgeVariant::Outline>{texts::level_label(level.get_untracked())}</Badge>
        }
        .into_any()
    } else {
        view! {
            <div class="w-full sm:w-56">
                <SelectNative
                    id=id.clone()
                    value=value.read_only()
                    on_change=Callback::new(move |event: leptos::ev::Event| {
                        let chosen = event_target_value(&event);
                        if let Some(chosen) = texts::level_from_label(&chosen) {
                            level.set(chosen);
                            value.set(chosen_label(chosen));
                        }
                    })
                >
                    {options}
                </SelectNative>
            </div>
        }
        .into_any()
    };
    view! {
        <li class="flex flex-col gap-2 border-b py-2 last:border-b-0 sm:flex-row sm:items-center sm:justify-between">
            <div class="flex min-w-0 flex-col">
                <label for=id class="text-sm font-medium">{module.label.clone()}</label>
                <span class="text-xs text-muted-foreground">{module.description.clone()}</span>
            </div>
            {select}
        </li>
    }
    .into_any()
}

fn chosen_label(level: AccessLevel) -> String {
    texts::level_label(level).to_string()
}

/// Campo di testo dell'editor, con l'errore del campo `field` del server.
#[component]
fn RoleField(
    #[prop(into)] id: String,
    field: &'static str,
    label: &'static str,
    #[prop(optional)] hint: Option<&'static str>,
    #[prop(optional)] input_type: InputType,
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
                r#type=input_type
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

/// Editor di un ruolo: nuovo, modifica o sola lettura.
#[component]
fn RoleDialog(
    editor: Editor,
    modules: Arc<Vec<ModuleView>>,
    max_priority: u8,
    tenant: String,
) -> impl IntoView {
    let hydrated = use_hydrated();
    let (row, read_only) = match &editor {
        Editor::New => (None, false),
        Editor::Edit(row) => (Some(row.clone()), false),
        Editor::View(row) => (Some(row.clone()), true),
    };
    let is_new = row.is_none();
    let slug = RwSignal::new(row.as_ref().map(|row| row.slug.clone()).unwrap_or_default());
    let name = RwSignal::new(row.as_ref().map(|row| row.name.clone()).unwrap_or_default());
    let description = RwSignal::new(
        row.as_ref()
            .and_then(|row| row.description.clone())
            .unwrap_or_default(),
    );
    let priority = RwSignal::new(
        row.as_ref()
            .map_or_else(|| max_priority.min(10), |row| row.priority)
            .to_string(),
    );
    let grants = row
        .as_ref()
        .map(|row| row.grants.clone())
        .unwrap_or_default();
    let levels = grant_levels(&modules, &grants);
    let chosen = StoredValue::new(levels.clone());
    let save = {
        let tenant = tenant.clone();
        Action::new(move |_: &()| {
            let tenant = tenant.clone();
            let grants = chosen.with_value(grants_field);
            let (slug, name, description, priority) = (
                slug.get_untracked(),
                name.get_untracked(),
                description.get_untracked(),
                priority.get_untracked(),
            );
            async move {
                if is_new {
                    ui_roles_create(tenant, slug, name, description, priority, grants).await
                } else {
                    ui_roles_update(tenant, slug, name, description, priority, grants).await
                }
            }
        })
    };
    let pending = save.pending();
    let error = Signal::derive(move || save.value().get().and_then(Result::err));
    let done_href = format!(
        "/{tenant}/admin/roles?esito={}",
        if is_new { "creato" } else { "salvato" }
    );
    Effect::new(move |_| {
        if let Some(Ok(_)) = save.value().get() {
            go(&done_href);
        }
    });
    let prefix = match &row {
        Some(row) => format!("role-{}", row.slug),
        None => "role-new".to_string(),
    };
    let (trigger, title) = match &editor {
        Editor::New => (texts::NEW_ROLE, texts::NEW_ROLE.to_string()),
        Editor::Edit(row) => (
            texts::EDIT_ROLE,
            format!("{} — {}", texts::EDIT_ROLE, row.name),
        ),
        Editor::View(row) => (texts::VIEW_ROLE, row.name.clone()),
    };
    // I livelli sopra i propri sono spenti nelle scelte, con la
    // spiegazione accanto (`LEVEL_ABOVE_OWN`).
    let note = match &editor {
        Editor::New | Editor::Edit(_) => None,
        Editor::View(row) if row.is_system => Some(texts::SYSTEM_ROLE_READ_ONLY),
        Editor::View(row) if !row.editable => Some(texts::ROLE_ABOVE_OWN),
        Editor::View(_) => None,
    };
    let rows = view! {
        <GrantsEditor
            prefix=prefix.clone()
            modules=modules.to_vec()
            levels=levels
            read_only=read_only
        />
    };
    let fields = ["slug", "name", "description", "priority", "grants"];
    let error_tenant = tenant.clone();
    // Costruiti dentro il dialogo: `DialogClose` ne legge il contesto.
    let footer = move || {
        if read_only {
            view! {
                <DialogFooter>
                    <DialogClose>{texts::CLOSE}</DialogClose>
                </DialogFooter>
            }
            .into_any()
        } else {
            view! {
                <DialogFooter>
                    <DialogClose>{texts::CANCEL}</DialogClose>
                    <Button
                        attr:r#type="button"
                        attr:disabled=move || !hydrated.get() || pending.get()
                        on:click=move |_| {
                            save.dispatch(());
                        }
                    >
                        {if is_new { texts::CREATE_ROLE } else { texts::SAVE_ROLE }}
                    </Button>
                </DialogFooter>
            }
            .into_any()
        }
    };
    let trigger_variant = if is_new {
        ButtonVariant::Default
    } else {
        ButtonVariant::Outline
    };
    view! {
        <Dialog>
            {match &row {
                None => view! {
                    <DialogTrigger variant=trigger_variant size=ButtonSize::Sm>
                        {trigger}
                    </DialogTrigger>
                }
                .into_any(),
                Some(row) => view! { <RowDialogKey key=format!("role:{}", row.slug) /> }.into_any(),
            }}
            <DialogContent class="max-w-2xl overflow-y-auto">
                <DialogBody>
                    <div class="flex flex-col gap-4" data-name="RoleEditor">
                        <DialogHeader>
                            <DialogTitle>{title}</DialogTitle>
                            {note.map(|text| view! { <DialogDescription>{text}</DialogDescription> })}
                        </DialogHeader>
                        {move || {
                            general_error(error.get(), &fields)
                                .map(|error| view! { <ErrorAlert error=error tenant=error_tenant.clone() /> })
                        }}
                        <div class="grid gap-4 sm:grid-cols-2">
                            <RoleField
                                id=format!("{prefix}-slug")
                                field="slug"
                                label=texts::FIELD_ROLE_SLUG
                                hint=texts::FIELD_ROLE_SLUG_HINT
                                read_only=!is_new
                                value=slug
                                error=error
                            />
                            <RoleField
                                id=format!("{prefix}-name")
                                field="name"
                                label=texts::FIELD_ROLE_NAME
                                read_only=read_only
                                value=name
                                error=error
                            />
                            <RoleField
                                id=format!("{prefix}-description")
                                field="description"
                                label=texts::FIELD_ROLE_DESCRIPTION
                                read_only=read_only
                                value=description
                                error=error
                            />
                            <RoleField
                                id=format!("{prefix}-priority")
                                field="priority"
                                label=texts::FIELD_ROLE_PRIORITY
                                hint=texts::FIELD_ROLE_PRIORITY_HINT
                                input_type=InputType::Number
                                read_only=read_only
                                value=priority
                                error=error
                            />
                        </div>
                        <div class="flex flex-col gap-1">
                            <span class="text-sm font-medium">{texts::FIELD_GRANTS}</span>
                            {move || {
                                field_error(error.get(), "grants")
                                    .map(|message| view! { <FieldError>{message}</FieldError> })
                            }}
                            {rows}
                        </div>
                        {footer}
                    </div>
                </DialogBody>
            </DialogContent>
        </Dialog>
    }
    .into_any()
}

/// «Elimina» di un ruolo personalizzato.
#[component]
fn DeleteRoleDialog(row: RoleRow, tenant: String) -> impl IntoView {
    let hydrated = use_hydrated();
    let delete = {
        let (tenant, slug) = (tenant.clone(), row.slug.clone());
        Action::new(move |_: &()| ui_roles_delete(tenant.clone(), slug.clone()))
    };
    let pending = delete.pending();
    let done_href = format!("/{tenant}/admin/roles?esito=eliminato");
    Effect::new(move |_| {
        if let Some(Ok(())) = delete.value().get() {
            go(&done_href);
        }
    });
    let question = format!("{} {}?", texts::DELETE_ROLE, row.name);
    view! {
        <AlertDialog>
            <RowDialogKey key=format!("delete-role:{}", row.slug) />
            <AlertDialogContent class="max-w-lg">
                <AlertDialogBody>
                    <AlertDialogHeader>
                        <AlertDialogTitle>{question}</AlertDialogTitle>
                        <AlertDialogDescription>{texts::DELETE_ROLE_DESCRIPTION}</AlertDialogDescription>
                    </AlertDialogHeader>
                    {move || {
                        delete
                            .value()
                            .get()
                            .and_then(Result::err)
                            .map(|error| view! { <ErrorAlert error=error tenant=tenant.clone() /> })
                    }}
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
                            {texts::DELETE_ROLE}
                        </Button>
                    </AlertDialogFooter>
                </AlertDialogBody>
            </AlertDialogContent>
        </AlertDialog>
    }
    .into_any()
}
