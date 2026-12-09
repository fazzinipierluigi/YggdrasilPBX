//! Utenti del tenant (`/{t}/admin/users`, Fase 4, pezzo 1, spec §11), con
//! `Users: Elenco`: griglia con nome, utente, email, ruoli, stato, interno
//! legato e ultimo accesso, ricerca, e le azioni di ogni riga che il
//! servizio permette (modifica, disattivazione, ruoli, reimpostazione della
//! password, eliminazione): le altre non compaiono.
//!
//! La creazione e la reimpostazione mostrano la password temporanea una
//! volta, nel dialogo, solo nel client (dalla risposta della server
//! function: mai nell'HTML della pagina); «Chiudi» ricarica l'elenco.
//!
//! Gli stessi componenti servono la sezione «Utenti» della pagina dei
//! tenant della piattaforma ([`UsersTarget::Platform`]), che crea utenti,
//! reimposta password e assegna ruoli ma non modifica, disattiva o elimina.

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
use crate::components::ui::field::{Field, FieldDescription, FieldError, FieldLabel};
use crate::components::ui::input::{Input, InputType};
use crate::pages::dashboard::format_restart;
use crate::pages::manage::{
    CopyField, ErrorAlert, GridColumn, ListGrid, Loading, NoScriptNotice, SearchBox, SuccessNotice,
    field_error, general_error, matches_search, shown_label, use_hydrated,
};
use crate::pages::{PageHeader, TenantShell, path_param};
use crate::server::{
    CreatedUserView, ManageError, PasswordResetView, RoleChoice, UserRow, UsersView,
    ui_platform_tenant_users_create, ui_platform_tenant_users_reset_password,
    ui_platform_tenant_users_set_roles, ui_users_create, ui_users_delete, ui_users_list,
    ui_users_reset_password, ui_users_set_roles, ui_users_update,
};
use crate::users::{self as texts};
use icons::{KeyRound, Pencil, ShieldUser, Trash2, UserCheck, UserX};
use leptos::prelude::*;
use leptos_router::hooks::use_query_map;
use std::sync::Arc;

/// Dove agiscono i componenti: il tenant del pannello o un tenant visto
/// dalla piattaforma.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UsersTarget {
    Tenant(String),
    Platform(String),
}

impl UsersTarget {
    /// Slug del tenant su cui si agisce.
    fn slug(&self) -> String {
        match self {
            Self::Tenant(slug) | Self::Platform(slug) => slug.clone(),
        }
    }

    /// Tenant del collegamento «Accedi di nuovo» degli avvisi.
    fn login(&self) -> String {
        match self {
            Self::Tenant(slug) => slug.clone(),
            Self::Platform(_) => "platform".to_string(),
        }
    }

    /// Pagina dell'elenco con l'esito `outcome`.
    fn list_href(&self, outcome: &str) -> String {
        match self {
            Self::Tenant(slug) => format!("/{slug}/admin/users?esito={outcome}"),
            Self::Platform(slug) => {
                format!("/platform/admin/tenants?tenant={slug}&esito={outcome}")
            }
        }
    }
}

/// Avviso dell'esito dall'URL (`?esito=…`).
pub fn users_notice(outcome: Option<String>) -> Option<&'static str> {
    Some(match outcome.as_deref()? {
        "creato" => texts::USER_CREATED,
        "salvato" => texts::USER_SAVED,
        "disattivato" => texts::USER_DISABLED,
        "riattivato" => texts::USER_ENABLED,
        "eliminato" => texts::USER_DELETED,
        "ruoli" => texts::ROLES_SAVED,
        "password" => texts::PASSWORD_RESET_DONE,
        _ => return None,
    })
}

/// Va alla pagina `path` caricandola dal server.
fn go(path: &str) {
    if let Some(window) = web_sys::window() {
        let _ = window.location().set_href(path);
    }
}

/// L'utente corrisponde alla ricerca (nome, utente, email, ruoli).
fn user_matches(row: &UserRow, query: &str) -> bool {
    let roles = row.roles.join(" ");
    matches_search(
        query,
        &[
            &row.display_name,
            &row.username,
            row.email.as_deref().unwrap_or_default(),
            &roles,
        ],
    )
}

/// Pagina «Utenti» del tenant.
#[component]
pub fn UsersPage() -> impl IntoView {
    let tenant = path_param("tenant");
    let query = use_query_map().read_untracked();
    let notice = users_notice(query.get("esito"));
    let after = query.get("dopo").unwrap_or_default();
    let q = query.get("q").unwrap_or_default();
    let search = RwSignal::new(q.clone());
    let data = {
        let tenant = tenant.clone();
        // La ricerca dell'URL va al server: con più di una pagina di
        // utenti il filtro del client vedrebbe solo quella caricata.
        Resource::new(
            || (),
            move |_| ui_users_list(tenant.clone(), q.clone(), after.clone()),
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
                                        <UsersBody
                                            view=view
                                            target=UsersTarget::Tenant(tenant)
                                            notice=notice
                                            search=search
                                        />
                                    }
                                        .into_any()
                                }
                                Err(error) => {
                                    view! {
                                        <PageHeader title=texts::USERS_TITLE description=texts::USERS_DESCRIPTION />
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

/// Intestazione, avvisi, ricerca e griglia degli utenti del tenant.
#[component]
fn UsersBody(
    view: UsersView,
    target: UsersTarget,
    notice: Option<&'static str>,
    search: RwSignal<String>,
) -> impl IntoView {
    let actions = view.can_write.then(|| {
        view! { <NewUserDialog target=target.clone() roles=view.roles.clone() /> }.into_any()
    });
    let next = view.next_cursor.clone().map(|cursor| {
        let href = next_page_href(&target, &search.get_untracked(), &cursor);
        view! {
            <div>
                <a
                    href=href
                    rel="external"
                    class=crate::pages::manage::link_button_class(ButtonVariant::Outline)
                >
                    {texts::NEXT_PAGE}
                </a>
            </div>
        }
    });
    view! {
        <PageHeader title=texts::USERS_TITLE description=texts::USERS_DESCRIPTION actions=actions />
        {notice.map(|message| view! { <SuccessNotice message=message /> })}
        <NoScriptNotice />
        <SearchBox search=search placeholder=texts::SEARCH_USERS submit=true />
        <UserGrid rows=view.users roles=view.roles target=target search=search />
        {next}
    }
    .into_any()
}

/// «Pagina successiva» dell'elenco degli utenti del tenant: conserva la
/// ricerca `q` (vuota: assente).
fn next_page_href(target: &UsersTarget, q: &str, cursor: &str) -> String {
    let encode = crate::pages::manage::encode_query;
    let q = q.trim();
    let search = if q.is_empty() {
        String::new()
    } else {
        format!("q={}&", encode(q))
    };
    format!(
        "/{}/admin/users?{search}dopo={}",
        target.slug(),
        encode(cursor)
    )
}

/// Nomi dei ruoli dagli slug (lo slug se il ruolo non c'è più).
fn role_names(slugs: &[String], roles: &[RoleChoice]) -> Vec<String> {
    slugs
        .iter()
        .map(|slug| {
            roles
                .iter()
                .find(|role| &role.slug == slug)
                .map_or_else(|| slug.clone(), |role| role.name.clone())
        })
        .collect()
}

/// Griglia degli utenti con le azioni permesse di ogni riga.
#[component]
pub fn UserGrid(
    rows: Vec<UserRow>,
    roles: Vec<RoleChoice>,
    target: UsersTarget,
    search: RwSignal<String>,
) -> impl IntoView {
    let total = rows.len();
    let stored = StoredValue::new(rows.clone());
    let shown = move || {
        let query = search.get();
        stored.with_value(|rows| rows.iter().filter(|row| user_matches(row, &query)).count())
    };
    let count = move || shown_label(shown(), total, "utente", "utenti");
    let columns = vec![
        // L'utente per primo: sugli schermi stretti resta visibile accanto
        // alle azioni.
        // Con le azioni (210) la somma sta nei 1152 px del contenuto a 1440.
        // Lo stato tiene «Attivo» e «Password da cambiare» per intero.
        GridColumn::new("username", texts::COL_USERNAME, 115).class("font-mono font-medium"),
        GridColumn::new("name", texts::COL_NAME, 140).grow(),
        GridColumn::new("email", texts::COL_EMAIL, 120),
        GridColumn::new("roles", texts::COL_ROLES, 110),
        GridColumn::new("status", texts::COL_STATUS, 205),
        GridColumn::new("extension", texts::COL_EXTENSION, 85).class("font-mono tabular-nums"),
        GridColumn::new("last_login", texts::COL_LAST_LOGIN, 165).class("tabular-nums"),
    ];
    let names = Arc::new(roles.clone());
    let cell = Arc::new(move |row: &UserRow, column: &'static str| match column {
        "name" => row.display_name.clone().into_any(),
        "username" => row.username.clone().into_any(),
        "email" => row.email.clone().unwrap_or_default().into_any(),
        "roles" => {
            if row.roles.is_empty() {
                view! { <span class="text-muted-foreground">{texts::NONE}</span> }.into_any()
            } else {
                let text = role_names(&row.roles, &names).join(", ");
                let title = text.clone();
                view! { <span class="truncate" title=title>{text}</span> }.into_any()
            }
        }
        "status" => status_cell(row),
        "extension" => row.extension.clone().unwrap_or_default().into_any(),
        _ => match row.last_login_unix {
            Some(unix) => format_restart(unix).into_any(),
            None => view! { <span class="text-muted-foreground">{texts::NEVER}</span> }.into_any(),
        },
    });
    let any_action = rows.iter().any(|row| {
        let a = row.actions;
        a.edit || a.toggle_active || a.delete || a.reset_password || a.set_roles
    });
    let width = match &target {
        UsersTarget::Tenant(_) => 210,
        UsersTarget::Platform(_) => 100,
    };
    let row_key = Arc::new(|row: &UserRow| row.id.clone());
    let row_href = Arc::new(|_: &UserRow| None);
    let row_hidden = Arc::new(move |row: &UserRow| !user_matches(row, &search.get()));
    let toolbar = move || view! { <span data-name="ListCount" class="text-sm text-muted-foreground">{count}</span> };
    let empty = move || format!("Nessun utente corrisponde a «{}».", search.get().trim());
    if !any_action {
        return view! {
            <ListGrid
                label=texts::USERS_TITLE
                columns=columns
                rows=Signal::stored(rows)
                row_key=row_key
                cell=cell
                row_href=row_href
                row_hidden=row_hidden
                toolbar=toolbar
                empty=empty
                unbounded=true
            />
        }
        .into_any();
    }
    // Prima i dialoghi delle righe, poi la griglia con i pulsanti.
    let tenant_only = matches!(target, UsersTarget::Tenant(_));
    let dialogs = rows
        .iter()
        .map(|row| {
            view! { <RowActionDialogs row=row.clone() roles=roles.clone() target=target.clone() /> }
        })
        .collect_view();
    let actions = Arc::new(move |row: &UserRow| {
        view! { <RowActions row=row.clone() tenant_only=tenant_only /> }.into_any()
    });
    view! {
        <div class="-mt-3 h-0" data-name="UserDialogs">{dialogs}</div>
        <ListGrid
            label=texts::USERS_TITLE
            columns=columns
            rows=Signal::stored(rows)
            row_key=row_key
            cell=cell
            row_href=row_href
            actions=actions
            actions_width=width
            row_hidden=row_hidden
            toolbar=toolbar
            empty=empty
            unbounded=true
        />
    }
    .into_any()
}

fn status_cell(row: &UserRow) -> AnyView {
    let state = if row.active {
        view! { <Badge variant=BadgeVariant::Secondary>{texts::STATUS_ACTIVE}</Badge> }.into_any()
    } else {
        view! { <Badge variant=BadgeVariant::Outline>{texts::STATUS_DISABLED}</Badge> }.into_any()
    };
    let change = row.must_change_password.then(|| {
        view! {
            <span class="whitespace-nowrap text-xs text-amber-700 dark:text-amber-400">
                {texts::STATUS_MUST_CHANGE}
            </span>
        }
    });
    view! { <span class="flex min-w-0 items-center gap-2">{state}{change}</span> }.into_any()
}

/// Dopo l'esito di un dialogo (`done`), ogni chiusura (X, Esc, sfondo,
/// Annulla) fa come «Chiudi»: ricarica l'elenco da `href`. Senza, il valore
/// dell'azione resterebbe e il dialogo riaperto mostrerebbe di nuovo
/// l'esito, con l'elenco non aggiornato. La chiusura la fa lo script del
/// dialogo (`data-state="closed"` sul contenuto, che contiene `anchor`),
/// prima che il clic o il tasto arrivino alla finestra.
pub(crate) fn reload_when_closed(
    anchor: NodeRef<leptos::html::Div>,
    done: Signal<bool>,
    href: String,
) {
    let check = move || {
        if !done.get_untracked() {
            return;
        }
        let closed = anchor
            .get_untracked()
            .and_then(|node| {
                node.closest("[data-target=\"target__dialog\"]")
                    .ok()
                    .flatten()
            })
            .is_some_and(|dialog| dialog.get_attribute("data-state").as_deref() == Some("closed"));
        if closed {
            go(&href);
        }
    };
    let on_click = window_event_listener(leptos::ev::click, {
        let check = check.clone();
        move |_| check()
    });
    let on_key = window_event_listener(leptos::ev::keydown, move |_| check());
    on_cleanup(move || {
        on_click.remove();
        on_key.remove();
    });
}

/// Chiave di un dialogo di riga usabile in un selettore CSS fra virgolette
/// (`kind:username`, `role:slug`): solo lettere minuscole, cifre e `._:-`
/// (gli username e gli slug validi lo sono già).
fn dialog_key(key: &str) -> Option<&str> {
    key.chars()
        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || "._:-".contains(c))
        .then_some(key)
}

/// Il `DialogTrigger` nascosto del dialogo di riga che lo contiene, con la
/// chiave `key` (`data-row-dialog`). I dialoghi delle righe si rendono
/// prima della griglia e li apre [`RowDialogButton`]: dentro una riga, la
/// cella delle azioni (fissa a destra, con il suo `z-index`) li chiuderebbe
/// sotto l'intestazione e le righe seguenti. La chiave e non l'id del
/// dialogo: gli id del registro nascono da un contatore, diverso fra il
/// server e il client che ricrea le righe.
#[component]
pub fn RowDialogKey(#[prop(into)] key: String) -> impl IntoView {
    view! {
        <DialogTrigger
            class="hidden"
            attr:tabindex="-1"
            attr:aria-hidden="true"
            attr:data-row-dialog=key
        >
            ""
        </DialogTrigger>
    }
}

/// Pulsante (icona con il nome per i lettori di schermo) che apre il
/// dialogo di riga con la chiave `key` ([`RowDialogKey`]).
#[component]
pub fn RowDialogButton(
    #[prop(into)] key: String,
    title: &'static str,
    #[prop(default = ButtonVariant::Outline)] variant: ButtonVariant,
    /// Marcatore `data-user-action` (righe degli utenti).
    #[prop(optional, into)]
    user_action: Option<String>,
    children: Children,
) -> impl IntoView {
    // Un gestore e non un `onclick`: le righe che il client ricrea non
    // avrebbero l'attributo.
    let selector = dialog_key(&key).map(|key| format!("[data-row-dialog=\"{key}\"]"));
    let open = move |_| {
        use wasm_bindgen::JsCast;
        let trigger = selector
            .as_deref()
            .zip(web_sys::window().and_then(|window| window.document()))
            .and_then(|(selector, document)| document.query_selector(selector).ok().flatten())
            .and_then(|trigger| trigger.dyn_into::<web_sys::HtmlElement>().ok());
        if let Some(trigger) = trigger {
            trigger.click();
        }
    };
    view! {
        <Button
            variant=variant
            size=ButtonSize::Icon
            attr:r#type="button"
            on:click=open
            attr:title=title
            attr:data-user-action=user_action
        >
            {children()}
            <span class="sr-only">{title}</span>
        </Button>
    }
}

/// Dialoghi delle azioni permesse di una riga (fuori dalla griglia).
#[component]
fn RowActionDialogs(row: UserRow, roles: Vec<RoleChoice>, target: UsersTarget) -> impl IntoView {
    let actions = row.actions;
    let tenant_only = matches!(target, UsersTarget::Tenant(_));
    view! {
        {(actions.edit && tenant_only)
            .then(|| view! { <EditUserDialog row=row.clone() target=target.clone() /> })}
        {actions
            .set_roles
            .then(|| view! { <RolesDialog row=row.clone() roles=roles.clone() target=target.clone() /> })}
        {actions
            .reset_password
            .then(|| view! { <ResetPasswordDialog row=row.clone() target=target.clone() /> })}
        {(actions.toggle_active && tenant_only)
            .then(|| view! { <ToggleActiveDialog row=row.clone() target=target.clone() /> })}
        {(actions.delete && tenant_only)
            .then(|| view! { <DeleteUserDialog row=row.clone() target=target.clone() /> })}
    }
    .into_any()
}

/// Pulsanti delle azioni permesse di una riga, che aprono i dialoghi di
/// [`RowActionDialogs`].
#[component]
fn RowActions(row: UserRow, tenant_only: bool) -> impl IntoView {
    let actions = row.actions;
    let marker = |kind: &str| action_marker(kind, &row);
    let (toggle_kind, toggle_label) = if row.active {
        ("disable", texts::DISABLE_USER)
    } else {
        ("enable", texts::ENABLE_USER)
    };
    let edit = (actions.edit && tenant_only).then(|| {
        view! {
            <RowDialogButton key=marker("edit") user_action=marker("edit") title=texts::EDIT_USER>
                <Pencil />
            </RowDialogButton>
        }
    });
    let roles = actions.set_roles.then(|| {
        view! {
            <RowDialogButton key=marker("roles") user_action=marker("roles") title=texts::SET_ROLES>
                <ShieldUser />
            </RowDialogButton>
        }
    });
    let reset = actions.reset_password.then(|| {
        view! {
            <RowDialogButton key=marker("reset") user_action=marker("reset") title=texts::RESET_PASSWORD>
                <KeyRound />
            </RowDialogButton>
        }
    });
    let active = row.active;
    let toggle = (actions.toggle_active && tenant_only).then(|| {
        view! {
            <RowDialogButton key=marker(toggle_kind) user_action=marker(toggle_kind) title=toggle_label>
                {if active { view! { <UserX /> }.into_any() } else { view! { <UserCheck /> }.into_any() }}
            </RowDialogButton>
        }
    });
    let delete = (actions.delete && tenant_only).then(|| {
        view! {
            <RowDialogButton
                key=marker("delete")
                user_action=marker("delete")
                title=texts::DELETE_USER
                variant=ButtonVariant::Destructive
            >
                <Trash2 />
            </RowDialogButton>
        }
    });
    view! { <div class="flex items-center gap-1">{edit}{roles}{reset}{toggle}{delete}</div> }
        .into_any()
}

/// Marcatore dell'azione `kind` sull'utente della riga (prove e lettori
/// della pagina).
fn action_marker(kind: &str, row: &UserRow) -> String {
    format!("{kind}:{}", row.username)
}

/// Campo di testo di un dialogo, con l'errore del campo `field` del server.
#[component]
fn DialogField(
    #[prop(into)] id: String,
    field: &'static str,
    label: &'static str,
    #[prop(optional)] hint: Option<&'static str>,
    #[prop(optional)] input_type: InputType,
    #[prop(optional)] required: bool,
    #[prop(optional)] autocomplete: Option<&'static str>,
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
                required=required
                autocomplete=autocomplete.unwrap_or("off")
                bind_value=value
                attr:aria-invalid=invalid
            />
            {hint.map(|hint| view! { <FieldDescription class="text-xs">{hint}</FieldDescription> })}
            {move || message().map(|message| view! { <FieldError>{message}</FieldError> })}
        </Field>
    }
    .into_any()
}

/// Scelta dei ruoli: una casella per ruolo; quelli che chi agisce non può
/// concedere sono spenti, con la spiegazione.
#[component]
fn RoleChecks(
    #[prop(into)] prefix: String,
    roles: Vec<RoleChoice>,
    selected: RwSignal<Vec<String>>,
    #[prop(into)] error: Signal<Option<ManageError>>,
) -> impl IntoView {
    let list = roles
        .into_iter()
        .map(|role| {
            let id = format!("{prefix}-role-{}", role.slug);
            let slug = role.slug.clone();
            let checked_slug = role.slug.clone();
            let disabled = !role.assignable;
            let note = disabled.then(|| {
                view! { <span class="text-xs text-muted-foreground">{texts::FIELD_ROLE_NOT_ASSIGNABLE}</span> }
            });
            let system = role.is_system.then(|| {
                view! { <Badge variant=BadgeVariant::Outline class="text-[10px]">{texts::COL_SYSTEM}</Badge> }
            });
            let label_for = id.clone();
            view! {
                <li>
                    <label
                        for=label_for
                        class="flex cursor-pointer items-center gap-2 rounded-md px-2 py-1 hover:bg-accent"
                    >
                        <Checkbox
                            attr:id=id
                            aria_label=role.name.clone()
                            disabled=disabled
                            checked=Signal::derive(move || selected.with(|roles| roles.contains(&checked_slug)))
                            on_checked_change=Callback::new(move |on: bool| {
                                selected.update(|roles| {
                                    roles.retain(|known| known != &slug);
                                    if on {
                                        roles.push(slug.clone());
                                    }
                                });
                            })
                        />
                        <span class="text-sm">{role.name.clone()}</span>
                        <span class="font-mono text-xs text-muted-foreground">{role.slug.clone()}</span>
                        {system}
                        {note}
                    </label>
                </li>
            }
        })
        .collect_view();
    view! {
        <Field class="gap-2">
            <span class="text-sm font-medium">{texts::FIELD_ROLES}</span>
            <ul class="flex flex-col gap-0.5" data-name="RoleChecks">{list}</ul>
            <FieldDescription class="text-xs">{texts::FIELD_ROLES_HINT}</FieldDescription>
            {move || {
                field_error(error.get(), "roles").map(|message| view! { <FieldError>{message}</FieldError> })
            }}
        </Field>
    }
    .into_any()
}

/// La password temporanea appena generata (o la nota della password
/// scelta), con «Chiudi» che ricarica l'elenco.
#[component]
fn PasswordShown(password: Option<String>, #[prop(into)] close_href: String) -> impl IntoView {
    let shown = match password {
        Some(password) => view! {
            <div class="flex flex-col gap-2" data-name="GeneratedPassword">
                <CopyField
                    label=texts::GENERATED_PASSWORD_LABEL
                    id="generated-password"
                    value=password
                />
                <p class="text-sm text-muted-foreground">{texts::GENERATED_PASSWORD_NOTE}</p>
            </div>
        }
        .into_any(),
        None => view! { <p class="text-sm">{texts::CHOSEN_PASSWORD_NOTE}</p> }.into_any(),
    };
    view! {
        {shown}
        <DialogFooter>
            <Button attr:r#type="button" on:click=move |_| go(&close_href)>
                {texts::CLOSE}
            </Button>
        </DialogFooter>
    }
    .into_any()
}

/// «Nuovo utente»: nome utente, nome, email, password temporanea
/// facoltativa e ruoli; poi la password mostrata una volta.
#[component]
pub fn NewUserDialog(target: UsersTarget, roles: Vec<RoleChoice>) -> impl IntoView {
    let hydrated = use_hydrated();
    let username = RwSignal::new(String::new());
    let display_name = RwSignal::new(String::new());
    let email = RwSignal::new(String::new());
    let password = RwSignal::new(String::new());
    let selected = RwSignal::new(Vec::<String>::new());
    let create = {
        let target = target.clone();
        Action::new(move |_: &()| {
            let target = target.clone();
            let (username, display_name, email, password) = (
                username.get_untracked(),
                display_name.get_untracked(),
                email.get_untracked(),
                password.get_untracked(),
            );
            let roles = texts::join_roles(&selected.get_untracked());
            async move {
                match target {
                    UsersTarget::Tenant(tenant) => {
                        ui_users_create(
                            tenant,
                            username,
                            display_name,
                            email,
                            password.into(),
                            roles,
                        )
                        .await
                    }
                    UsersTarget::Platform(slug) => {
                        ui_platform_tenant_users_create(
                            slug,
                            username,
                            display_name,
                            email,
                            password.into(),
                            roles,
                        )
                        .await
                    }
                }
            }
        })
    };
    let pending = create.pending();
    let error = Signal::derive(move || create.value().get().and_then(Result::err));
    let created = move || create.value().get().and_then(Result::ok);
    let fields = ["username", "display_name", "email", "password", "roles"];
    let login = target.login();
    let close_href = target.list_href("creato");
    let anchor = NodeRef::<leptos::html::Div>::new();
    reload_when_closed(
        anchor,
        Signal::derive(move || matches!(create.value().get(), Some(Ok(_)))),
        close_href.clone(),
    );
    let prefix = format!("new-user-{}", target.slug());
    view! {
        <Dialog>
            <DialogTrigger variant=ButtonVariant::Default size=ButtonSize::Sm>
                {texts::NEW_USER}
            </DialogTrigger>
            <DialogContent class="max-w-lg overflow-y-auto">
                <DialogBody>
                    <div class="flex flex-col gap-4" data-name="NewUserDialog" node_ref=anchor>
                        <DialogHeader class="pr-6">
                            <DialogTitle>{texts::NEW_USER}</DialogTitle>
                            <DialogDescription>{texts::FIELD_PASSWORD_HINT}</DialogDescription>
                        </DialogHeader>
                        {move || {
                            match created() {
                                Some(CreatedUserView { generated_password, .. }) => {
                                    view! {
                                        <PasswordShown
                                            password=generated_password
                                            close_href=close_href.clone()
                                        />
                                    }
                                        .into_any()
                                }
                                None => {
                                    let prefix = prefix.clone();
                                    let login = login.clone();
                                    view! {
                                        {move || {
                                            general_error(error.get(), &fields)
                                                .map(|error| view! { <ErrorAlert error=error tenant=login.clone() /> })
                                        }}
                                        <DialogField
                                            id=format!("{prefix}-username")
                                            field="username"
                                            label=texts::FIELD_USERNAME
                                            hint=texts::FIELD_USERNAME_HINT
                                            required=true
                                            value=username
                                            error=error
                                        />
                                        <DialogField
                                            id=format!("{prefix}-display-name")
                                            field="display_name"
                                            label=texts::FIELD_DISPLAY_NAME
                                            required=true
                                            value=display_name
                                            error=error
                                        />
                                        <DialogField
                                            id=format!("{prefix}-email")
                                            field="email"
                                            label=texts::FIELD_EMAIL
                                            input_type=InputType::Email
                                            value=email
                                            error=error
                                        />
                                        <DialogField
                                            id=format!("{prefix}-password")
                                            field="password"
                                            label=texts::FIELD_PASSWORD
                                            input_type=InputType::Password
                                            autocomplete="new-password"
                                            value=password
                                            error=error
                                        />
                                        <RoleChecks
                                            prefix=prefix.clone()
                                            roles=roles.clone()
                                            selected=selected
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
                                                {texts::CREATE_USER}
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

/// «Reimposta password»: password scelta facoltativa; poi quella generata
/// mostrata una volta.
#[component]
fn ResetPasswordDialog(row: UserRow, target: UsersTarget) -> impl IntoView {
    let hydrated = use_hydrated();
    let password = RwSignal::new(String::new());
    let reset = {
        let (target, id) = (target.clone(), row.id.clone());
        Action::new(move |_: &()| {
            let (target, id, password) = (target.clone(), id.clone(), password.get_untracked());
            async move {
                match target {
                    UsersTarget::Tenant(tenant) => {
                        ui_users_reset_password(tenant, id, password.into()).await
                    }
                    UsersTarget::Platform(slug) => {
                        ui_platform_tenant_users_reset_password(slug, id, password.into()).await
                    }
                }
            }
        })
    };
    let pending = reset.pending();
    let error = Signal::derive(move || reset.value().get().and_then(Result::err));
    let done = move || reset.value().get().and_then(Result::ok);
    let login = target.login();
    let close_href = target.list_href("password");
    let anchor = NodeRef::<leptos::html::Div>::new();
    reload_when_closed(
        anchor,
        Signal::derive(move || matches!(reset.value().get(), Some(Ok(_)))),
        close_href.clone(),
    );
    let id = format!("reset-{}", row.id);
    let question = format!(
        "{} — {}",
        texts::RESET_PASSWORD,
        texts::user_label(&row.display_name, &row.username)
    );
    view! {
        <Dialog>
            <RowDialogKey key=action_marker("reset", &row) />
            <DialogContent class="max-w-lg">
                <DialogBody>
                    <div class="flex flex-col gap-4" node_ref=anchor>
                        <DialogHeader class="pr-6">
                            <DialogTitle>{question}</DialogTitle>
                            <DialogDescription>{texts::RESET_PASSWORD_DESCRIPTION}</DialogDescription>
                        </DialogHeader>
                        {move || match done() {
                            Some(PasswordResetView { generated_password, .. }) => {
                                view! { <PasswordShown password=generated_password close_href=close_href.clone() /> }
                                    .into_any()
                            }
                            None => {
                                let login = login.clone();
                                view! {
                                    {move || {
                                        general_error(error.get(), &["password"])
                                            .map(|error| view! { <ErrorAlert error=error tenant=login.clone() /> })
                                    }}
                                    <DialogField
                                        id=id.clone()
                                        field="password"
                                        label=texts::FIELD_RESET_PASSWORD
                                        hint=texts::FIELD_PASSWORD_HINT
                                        input_type=InputType::Password
                                        autocomplete="new-password"
                                        value=password
                                        error=error
                                    />
                                    <DialogFooter>
                                        <DialogClose>{texts::CANCEL}</DialogClose>
                                        <Button
                                            attr:r#type="button"
                                            attr:disabled=move || !hydrated.get() || pending.get()
                                            on:click=move |_| {
                                                reset.dispatch(());
                                            }
                                        >
                                            {texts::RESET_PASSWORD}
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

/// «Ruoli»: le caselle dei ruoli dell'utente.
#[component]
fn RolesDialog(row: UserRow, roles: Vec<RoleChoice>, target: UsersTarget) -> impl IntoView {
    let hydrated = use_hydrated();
    let selected = RwSignal::new(row.roles.clone());
    let save = {
        let (target, id) = (target.clone(), row.id.clone());
        Action::new(move |_: &()| {
            let (target, id) = (target.clone(), id.clone());
            let roles = texts::join_roles(&selected.get_untracked());
            async move {
                match target {
                    UsersTarget::Tenant(tenant) => ui_users_set_roles(tenant, id, roles).await,
                    UsersTarget::Platform(slug) => {
                        ui_platform_tenant_users_set_roles(slug, id, roles).await
                    }
                }
            }
        })
    };
    let pending = save.pending();
    let error = Signal::derive(move || save.value().get().and_then(Result::err));
    // Riuscito: alla pagina dell'elenco con l'esito (anche se il server
    // non ha già fatto navigare il client).
    let done_href = target.list_href("ruoli");
    Effect::new(move |_| {
        if let Some(Ok(_)) = save.value().get() {
            go(&done_href);
        }
    });
    let login = target.login();
    let prefix = format!("roles-{}", row.id);
    let title = format!(
        "{} — {}",
        texts::SET_ROLES,
        texts::user_label(&row.display_name, &row.username)
    );
    view! {
        <Dialog>
            <RowDialogKey key=action_marker("roles", &row) />
            <DialogContent class="max-w-lg overflow-y-auto">
                <DialogBody>
                    <div class="flex flex-col gap-4">
                        <DialogHeader class="pr-6">
                            <DialogTitle>{title}</DialogTitle>
                        </DialogHeader>
                        {move || {
                            general_error(error.get(), &["roles"])
                                .map(|error| view! { <ErrorAlert error=error tenant=login.clone() /> })
                        }}
                        <RoleChecks prefix=prefix roles=roles selected=selected error=error />
                        <DialogFooter>
                            <DialogClose>{texts::CANCEL}</DialogClose>
                            <Button
                                attr:r#type="button"
                                attr:disabled=move || !hydrated.get() || pending.get()
                                on:click=move |_| {
                                    save.dispatch(());
                                }
                            >
                                {texts::SAVE_ROLES}
                            </Button>
                        </DialogFooter>
                    </div>
                </DialogBody>
            </DialogContent>
        </Dialog>
    }
    .into_any()
}

/// Salva nome, email e stato di un utente del tenant.
async fn update(
    target: UsersTarget,
    id: String,
    display_name: String,
    email: String,
    active: bool,
) -> Result<UserRow, ManageError> {
    ui_users_update(target.slug(), id, display_name, email, active).await
}

/// «Modifica»: nome ed email.
#[component]
fn EditUserDialog(row: UserRow, target: UsersTarget) -> impl IntoView {
    let hydrated = use_hydrated();
    let display_name = RwSignal::new(row.display_name.clone());
    let email = RwSignal::new(row.email.clone().unwrap_or_default());
    let active = row.active;
    let save = {
        let (target, id) = (target.clone(), row.id.clone());
        Action::new(move |_: &()| {
            update(
                target.clone(),
                id.clone(),
                display_name.get_untracked(),
                email.get_untracked(),
                active,
            )
        })
    };
    let pending = save.pending();
    let error = Signal::derive(move || save.value().get().and_then(Result::err));
    let done_href = target.list_href("salvato");
    Effect::new(move |_| {
        if let Some(Ok(_)) = save.value().get() {
            go(&done_href);
        }
    });
    let login = target.login();
    let prefix = format!("edit-{}", row.id);
    let title = format!("{} — {}", texts::EDIT_USER, row.username);
    view! {
        <Dialog>
            <RowDialogKey key=action_marker("edit", &row) />
            <DialogContent class="max-w-lg">
                <DialogBody>
                    <div class="flex flex-col gap-4">
                        <DialogHeader class="pr-6">
                            <DialogTitle>{title}</DialogTitle>
                        </DialogHeader>
                        {move || {
                            general_error(error.get(), &["display_name", "email"])
                                .map(|error| view! { <ErrorAlert error=error tenant=login.clone() /> })
                        }}
                        <DialogField
                            id=format!("{prefix}-display-name")
                            field="display_name"
                            label=texts::FIELD_DISPLAY_NAME
                            required=true
                            value=display_name
                            error=error
                        />
                        <DialogField
                            id=format!("{prefix}-email")
                            field="email"
                            label=texts::FIELD_EMAIL
                            input_type=InputType::Email
                            value=email
                            error=error
                        />
                        <DialogFooter>
                            <DialogClose>{texts::CANCEL}</DialogClose>
                            <Button
                                attr:r#type="button"
                                attr:disabled=move || !hydrated.get() || pending.get()
                                on:click=move |_| {
                                    save.dispatch(());
                                }
                            >
                                {texts::SAVE_USER}
                            </Button>
                        </DialogFooter>
                    </div>
                </DialogBody>
            </DialogContent>
        </Dialog>
    }
    .into_any()
}

/// Errore di un'azione confermata in un `AlertDialog`, sotto le domande.
#[component]
fn ActionError(#[prop(into)] error: Signal<Option<ManageError>>, login: String) -> impl IntoView {
    move || {
        error
            .get()
            .map(|error| view! { <ErrorAlert error=error tenant=login.clone() /> })
    }
}

/// «Disattiva» o «Riattiva».
#[component]
fn ToggleActiveDialog(row: UserRow, target: UsersTarget) -> impl IntoView {
    let hydrated = use_hydrated();
    let activate = !row.active;
    let save = {
        let (target, row) = (target.clone(), row.clone());
        Action::new(move |_: &()| {
            update(
                target.clone(),
                row.id.clone(),
                row.display_name.clone(),
                row.email.clone().unwrap_or_default(),
                activate,
            )
        })
    };
    let pending = save.pending();
    let error = Signal::derive(move || save.value().get().and_then(Result::err));
    let done_href = target.list_href(if activate {
        "riattivato"
    } else {
        "disattivato"
    });
    Effect::new(move |_| {
        if let Some(Ok(_)) = save.value().get() {
            go(&done_href);
        }
    });
    let (label, kind, description) = if activate {
        (texts::ENABLE_USER, "enable", None)
    } else {
        (
            texts::DISABLE_USER,
            "disable",
            Some(texts::DISABLE_USER_DESCRIPTION),
        )
    };
    let question = format!(
        "{label} {}?",
        texts::user_label(&row.display_name, &row.username)
    );
    view! {
        <AlertDialog>
            <RowDialogKey key=action_marker(kind, &row) />
            <AlertDialogContent class="max-w-lg">
                <AlertDialogBody>
                    <AlertDialogHeader>
                        <AlertDialogTitle>{question}</AlertDialogTitle>
                        {description.map(|text| view! { <AlertDialogDescription>{text}</AlertDialogDescription> })}
                    </AlertDialogHeader>
                    <ActionError error=error login=target.login() />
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

/// «Elimina».
#[component]
fn DeleteUserDialog(row: UserRow, target: UsersTarget) -> impl IntoView {
    let hydrated = use_hydrated();
    let delete = {
        let (tenant, id) = (target.slug(), row.id.clone());
        Action::new(move |_: &()| ui_users_delete(tenant.clone(), id.clone()))
    };
    let pending = delete.pending();
    let error = Signal::derive(move || delete.value().get().and_then(Result::err));
    let done_href = target.list_href("eliminato");
    Effect::new(move |_| {
        if let Some(Ok(())) = delete.value().get() {
            go(&done_href);
        }
    });
    let question = format!(
        "{} {}?",
        texts::DELETE_USER,
        texts::user_label(&row.display_name, &row.username)
    );
    view! {
        <AlertDialog>
            <RowDialogKey key=action_marker("delete", &row) />
            <AlertDialogContent class="max-w-lg">
                <AlertDialogBody>
                    <AlertDialogHeader>
                        <AlertDialogTitle>{question}</AlertDialogTitle>
                        <AlertDialogDescription>{texts::DELETE_USER_DESCRIPTION}</AlertDialogDescription>
                    </AlertDialogHeader>
                    <ActionError error=error login=target.login() />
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
                            {texts::DELETE_USER}
                        </Button>
                    </AlertDialogFooter>
                </AlertDialogBody>
            </AlertDialogContent>
        </AlertDialog>
    }
    .into_any()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn next_page_keeps_the_search() {
        let tenant = UsersTarget::Tenant("acme".to_string());
        assert_eq!(
            next_page_href(&tenant, "mario rossi", "abc"),
            "/acme/admin/users?q=mario%20rossi&dopo=abc"
        );
        assert_eq!(
            next_page_href(&tenant, " ", "abc"),
            "/acme/admin/users?dopo=abc"
        );
    }
}
