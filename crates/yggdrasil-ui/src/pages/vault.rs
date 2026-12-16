//! Portafoglio credenziali (Fase 5, pezzo 1, spec §14):
//! `/{t}/admin/vault` («Credenziali», gruppo «Automazioni», `Vault:
//! Elenco`).
//!
//! La tabella mostra nome, tipo, utente (solo `basic`), indizio, quando è
//! stato aggiornato il valore e le azioni «Modifica», «Sostituisci valore»
//! ed «Elimina» (con `Vault: Scrittura`); un avviso in cima se qualche
//! credenziale non si decifra.
//!
//! Il valore non esce mai dal server: le righe non hanno un campo per il
//! valore, e dopo ogni salvataggio il campo del dialogo si svuota prima di
//! ricaricare la pagina.

use crate::components::ui::alert::{AlertDescription, AlertTitle};
use crate::components::ui::badge::{Badge, BadgeVariant};
use crate::components::ui::button::{Button, ButtonSize, ButtonVariant};
use crate::components::ui::dialog::{
    Dialog, DialogBody, DialogClose, DialogContent, DialogDescription, DialogFooter, DialogHeader,
    DialogTitle, DialogTrigger,
};
use crate::components::ui::field::{Field, FieldDescription, FieldError, FieldLabel};
use crate::components::ui::input::{Input, InputType};
use crate::components::ui::textarea::Textarea;
use crate::pages::dashboard::format_restart;
use crate::pages::manage::{
    DestructiveAlert, EmptyState, ErrorAlert, GridColumn, ListGrid, Loading, NoScriptNotice,
    SelectField, SuccessNotice, encode_query, field_error, general_error, link_button_class,
    notice, use_hydrated,
};
use crate::pages::users::{RowDialogButton, RowDialogKey};
use crate::pages::{ConfirmActionDialog, PageHeader, TenantShell, go, path_param};
use crate::server::{
    ManageError, SecretRow, VaultPage as VaultView, ui_vault_create, ui_vault_delete,
    ui_vault_list, ui_vault_set_value, ui_vault_update,
};
use crate::vault as texts;
use icons::{KeyRound, Pencil, Trash2};
use leptos::prelude::*;
use leptos_router::hooks::use_query_map;
use std::sync::Arc;

/// Avviso dell'esito dall'URL (`?esito=…`).
pub fn vault_notice(outcome: Option<String>) -> Option<&'static str> {
    notice(
        outcome,
        &[
            ("creata", texts::CREATED_DONE),
            ("salvata", texts::SAVED_DONE),
            ("valore", texts::VALUE_REPLACED_DONE),
            ("eliminata", texts::DELETED_DONE),
        ],
    )
}

fn list_href(tenant: &str) -> String {
    format!("/{tenant}/admin/vault")
}

fn done_href(tenant: &str, outcome: &str) -> String {
    format!("{}?esito={outcome}", list_href(tenant))
}

/// Pagina dopo `cursor`.
fn next_href(tenant: &str, cursor: &str) -> String {
    format!("{}?dopo={}", list_href(tenant), encode_query(cursor))
}

/// Chiave del dialogo `kind` della riga `id` (lettere minuscole e cifre:
/// l'id è esadecimale).
fn row_key(kind: &str, id: &str) -> String {
    format!("{kind}:{id}")
}

/// Pagina «Credenziali».
#[component]
pub fn VaultPage() -> impl IntoView {
    let tenant = path_param("tenant");
    let query = use_query_map().read_untracked();
    let notice = vault_notice(query.get("esito"));
    let after = query.get("dopo").unwrap_or_default();
    let data = OnceResource::new(ui_vault_list(tenant.clone(), after));
    view! {
        <TenantShell>
            <div class="flex w-full min-w-0 flex-col gap-3">
                <Suspense fallback=Loading>
                    {move || {
                        let tenant = tenant.clone();
                        Suspend::new(async move {
                            match data.await {
                                Ok(view) => {
                                    view! { <VaultBody view=view tenant=tenant notice=notice /> }
                                        .into_any()
                                }
                                Err(error) => {
                                    view! {
                                        <PageHeader
                                            title=texts::TITLE
                                            description=texts::DESCRIPTION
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
fn VaultBody(view: VaultView, tenant: String, notice: Option<&'static str>) -> impl IntoView {
    let can_write = view.can_write;
    let actions = can_write.then(|| view! { <NewSecretDialog tenant=tenant.clone() /> }.into_any());
    let alert = view.undecryptable.then(|| {
        view! {
            <DestructiveAlert attr:role="alert">
                <AlertTitle>{texts::UNDECRYPTABLE_ALERT_TITLE}</AlertTitle>
                <AlertDescription>{texts::UNDECRYPTABLE_ALERT}</AlertDescription>
            </DestructiveAlert>
        }
    });
    let dialogs = can_write.then(|| {
        view.items
            .iter()
            .map(|row| {
                view! {
                    <EditSecretDialog tenant=tenant.clone() row=row.clone() />
                    <SetValueDialog tenant=tenant.clone() row=row.clone() />
                    <DeleteSecretDialog tenant=tenant.clone() row=row.clone() />
                }
            })
            .collect_view()
    });
    let next = view.next_after.clone().map(|cursor| {
        let href = next_href(&tenant, &cursor);
        view! {
            <div>
                <a href=href rel="external" class=link_button_class(ButtonVariant::Outline)>
                    {texts::LOAD_MORE}
                </a>
            </div>
        }
    });
    let columns = vec![
        GridColumn::new("name", texts::COL_NAME, 220).grow(),
        GridColumn::new("kind", texts::COL_KIND, 150),
        GridColumn::new("username", texts::COL_USERNAME, 160),
        GridColumn::new("hint", texts::COL_HINT, 110).class("font-mono"),
        GridColumn::new("updated", texts::COL_VALUE_UPDATED, 200).class("tabular-nums"),
    ];
    let cell = Arc::new(|row: &SecretRow, column: &'static str| match column {
        "name" => name_cell(row),
        "kind" => {
            let label = texts::kind_label(&row.kind);
            view! { <Badge variant=BadgeVariant::Secondary>{label}</Badge> }.into_any()
        }
        "username" => row
            .username
            .clone()
            .filter(|_| texts::has_username(&row.kind))
            .unwrap_or_else(|| texts::NONE.to_string())
            .into_any(),
        "hint" => texts::hint_display(&row.value_hint).into_any(),
        _ => format_restart(row.value_updated_at).into_any(),
    });
    let key = Arc::new(|row: &SecretRow| row.id.clone());
    let no_href = Arc::new(|_: &SecretRow| None);
    let actions_cell = Arc::new(|row: &SecretRow| {
        view! {
            <div class="flex items-center justify-end gap-1">
                <RowDialogButton key=row_key("edit", &row.id) title=texts::EDIT>
                    <Pencil />
                </RowDialogButton>
                <RowDialogButton key=row_key("value", &row.id) title=texts::SET_VALUE>
                    <KeyRound />
                </RowDialogButton>
                <RowDialogButton
                    key=row_key("delete", &row.id)
                    title=texts::DELETE
                    variant=ButtonVariant::Destructive
                >
                    <Trash2 />
                </RowDialogButton>
            </div>
        }
        .into_any()
    });
    let grid = if view.items.is_empty() {
        view! { <EmptyState title=texts::EMPTY_TITLE description=texts::EMPTY_DESCRIPTION /> }
            .into_any()
    } else if can_write {
        view! {
            <ListGrid
                label=texts::TITLE
                columns=columns
                rows=Signal::stored(view.items)
                row_key=key
                cell=cell
                row_href=no_href
                actions=actions_cell
                actions_width=150
                empty=|| ()
                unbounded=true
            />
        }
        .into_any()
    } else {
        view! {
            <ListGrid
                label=texts::TITLE
                columns=columns
                rows=Signal::stored(view.items)
                row_key=key
                cell=cell
                row_href=no_href
                empty=|| ()
                unbounded=true
            />
        }
        .into_any()
    };
    view! {
        <PageHeader title=texts::TITLE description=texts::DESCRIPTION actions=actions />
        {notice.map(|message| view! { <SuccessNotice message=message /> })}
        {alert}
        <NoScriptNotice />
        <div class="-mt-3 h-0" data-name="VaultDialogs">{dialogs}</div>
        {grid}
        {next}
    }
    .into_any()
}

/// Nome con il badge «Non decifrabile» se il valore non si decifra.
fn name_cell(row: &SecretRow) -> AnyView {
    let badge = (!row.decryptable).then(|| {
        view! {
            <Badge variant=BadgeVariant::Destructive>{texts::NOT_DECRYPTABLE}</Badge>
        }
    });
    view! {
        <span class="flex min-w-0 items-center gap-2">
            <span class="truncate font-medium" title=row.description.clone()>
                {row.name.clone()}
            </span>
            {badge}
        </span>
    }
    .into_any()
}

/// Campo di testo di un dialogo, con l'errore del campo `field` del server.
#[component]
fn SecretField(
    #[prop(into)] id: String,
    field: &'static str,
    label: &'static str,
    #[prop(optional)] hint: Option<&'static str>,
    #[prop(optional)] required: bool,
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
                required=required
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

/// Campo del valore: `Textarea` per i token (anche su più righe), altrimenti
/// `Input` di tipo password. Mai riempito dal server.
#[component]
fn ValueField(
    #[prop(into)] id: String,
    #[prop(into)] kind: Signal<String>,
    value: RwSignal<String>,
    #[prop(into)] error: Signal<Option<ManageError>>,
) -> impl IntoView {
    let message = move || field_error(error.get(), "value");
    let invalid = move || if message().is_some() { "true" } else { "false" };
    let control = {
        let id = id.clone();
        move || {
            if texts::is_multiline(&kind.get()) {
                view! { <Textarea id=id.clone() rows=4u32 bind_value=value /> }.into_any()
            } else {
                view! {
                    <Input
                        id=id.clone()
                        r#type=InputType::Password
                        autocomplete="new-password"
                        bind_value=value
                        attr:aria-invalid=invalid
                    />
                }
                .into_any()
            }
        }
    };
    view! {
        <Field class="gap-2" attr:data-invalid=invalid>
            <FieldLabel html_for=id.clone()>{texts::FIELD_VALUE}</FieldLabel>
            {control}
            <FieldDescription class="text-xs">
                {move || texts::value_hint_text(&kind.get())}
            </FieldDescription>
            {move || message().map(|message| view! { <FieldError>{message}</FieldError> })}
        </Field>
    }
    .into_any()
}

/// «Nuova credenziale»: nome, descrizione, tipo, utente e valore.
#[component]
fn NewSecretDialog(tenant: String) -> impl IntoView {
    let hydrated = use_hydrated();
    let name = RwSignal::new(String::new());
    let description = RwSignal::new(String::new());
    let kind = RwSignal::new(texts::DEFAULT_KIND.to_string());
    let username = RwSignal::new(String::new());
    let value = RwSignal::new(String::new());
    let create = {
        let tenant = tenant.clone();
        Action::new(move |_: &()| {
            let tenant = tenant.clone();
            let (name, description) = (name.get_untracked(), description.get_untracked());
            let kind = kind.get_untracked();
            let username = if texts::has_username(&kind) {
                username.get_untracked()
            } else {
                String::new()
            };
            let secret = value.get_untracked();
            async move { ui_vault_create(tenant, name, description, kind, username, secret).await }
        })
    };
    let pending = create.pending();
    let error = Signal::derive(move || create.value().get().and_then(Result::err));
    let href = done_href(&tenant, "creata");
    Effect::new(move |_| {
        if let Some(Ok(_)) = create.value().get() {
            // Il valore non resta nel client: si svuota prima di ricaricare.
            value.set(String::new());
            go(&href);
        }
    });
    let kinds: Vec<(String, String)> = texts::KINDS
        .iter()
        .map(|(code, label)| ((*code).to_string(), (*label).to_string()))
        .collect();
    let login = tenant.clone();
    view! {
        <Dialog>
            <DialogTrigger
                variant=ButtonVariant::Default
                size=ButtonSize::Sm
                attr:data-vault-action="new"
            >
                {texts::NEW_SECRET}
            </DialogTrigger>
            <DialogContent class="max-w-xl overflow-y-auto">
                <DialogBody>
                    <div class="flex flex-col gap-4" data-name="NewSecretDialog">
                        <DialogHeader class="pr-6">
                            <DialogTitle>{texts::NEW_SECRET}</DialogTitle>
                            <DialogDescription>{texts::NEW_DESCRIPTION}</DialogDescription>
                        </DialogHeader>
                        {move || {
                            general_error(
                                    error.get(),
                                    &["name", "description", "kind", "username", "value"],
                                )
                                .map(|error| view! { <ErrorAlert error=error tenant=login.clone() /> })
                        }}
                        <SecretField
                            id="vault-new-name"
                            field="name"
                            label=texts::FIELD_NAME
                            hint=texts::FIELD_NAME_HINT
                            required=true
                            value=name
                            error=error
                        />
                        <SecretField
                            id="vault-new-description"
                            field="description"
                            label=texts::FIELD_DESCRIPTION
                            value=description
                            error=error
                        />
                        <SelectField
                            name="kind"
                            label=texts::FIELD_KIND
                            options=kinds
                            selected=texts::DEFAULT_KIND.to_string()
                            bind=kind
                        />
                        {move || {
                            texts::has_username(&kind.get())
                                .then(|| {
                                    view! {
                                        <SecretField
                                            id="vault-new-username"
                                            field="username"
                                            label=texts::FIELD_USERNAME
                                            hint=texts::FIELD_USERNAME_HINT
                                            value=username
                                            error=error
                                        />
                                    }
                                })
                        }}
                        <ValueField id="vault-new-value" kind=kind value=value error=error />
                        <DialogFooter>
                            <DialogClose>{texts::CANCEL}</DialogClose>
                            <Button
                                attr:r#type="button"
                                attr:disabled=move || !hydrated.get() || pending.get()
                                on:click=move |_| {
                                    create.dispatch(());
                                }
                            >
                                {texts::CREATE}
                            </Button>
                        </DialogFooter>
                    </div>
                </DialogBody>
            </DialogContent>
        </Dialog>
    }
    .into_any()
}

/// «Modifica»: nome, descrizione e utente; mai il tipo né il valore.
#[component]
fn EditSecretDialog(tenant: String, row: SecretRow) -> impl IntoView {
    let hydrated = use_hydrated();
    let name = RwSignal::new(row.name.clone());
    let description = RwSignal::new(row.description.clone());
    let username = RwSignal::new(row.username.clone().unwrap_or_default());
    let with_username = texts::has_username(&row.kind);
    let save = {
        let (tenant, id) = (tenant.clone(), row.id.clone());
        Action::new(move |_: &()| {
            let (tenant, id) = (tenant.clone(), id.clone());
            let (name, description) = (name.get_untracked(), description.get_untracked());
            let username = if with_username {
                username.get_untracked()
            } else {
                String::new()
            };
            async move { ui_vault_update(tenant, id, name, description, username).await }
        })
    };
    let pending = save.pending();
    let error = Signal::derive(move || save.value().get().and_then(Result::err));
    let href = done_href(&tenant, "salvata");
    Effect::new(move |_| {
        if let Some(Ok(_)) = save.value().get() {
            go(&href);
        }
    });
    let prefix = format!("vault-edit-{}", row.id);
    let title = format!("{} — {}", texts::EDIT, row.name);
    let login = tenant;
    view! {
        <Dialog>
            <RowDialogKey key=row_key("edit", &row.id) />
            <DialogContent class="max-w-lg">
                <DialogBody>
                    <div class="flex flex-col gap-4">
                        <DialogHeader class="pr-6">
                            <DialogTitle>{title}</DialogTitle>
                            <DialogDescription>{texts::EDIT_DESCRIPTION}</DialogDescription>
                        </DialogHeader>
                        {move || {
                            general_error(error.get(), &["name", "description", "username"])
                                .map(|error| view! { <ErrorAlert error=error tenant=login.clone() /> })
                        }}
                        <SecretField
                            id=format!("{prefix}-name")
                            field="name"
                            label=texts::FIELD_NAME
                            hint=texts::FIELD_NAME_HINT
                            required=true
                            value=name
                            error=error
                        />
                        <SecretField
                            id=format!("{prefix}-description")
                            field="description"
                            label=texts::FIELD_DESCRIPTION
                            value=description
                            error=error
                        />
                        {with_username
                            .then(|| {
                                view! {
                                    <SecretField
                                        id=format!("{prefix}-username")
                                        field="username"
                                        label=texts::FIELD_USERNAME
                                        hint=texts::FIELD_USERNAME_HINT
                                        value=username
                                        error=error
                                    />
                                }
                            })}
                        <DialogFooter>
                            <DialogClose>{texts::CANCEL}</DialogClose>
                            <Button
                                attr:r#type="button"
                                attr:disabled=move || !hydrated.get() || pending.get()
                                on:click=move |_| {
                                    save.dispatch(());
                                }
                            >
                                {texts::SAVE}
                            </Button>
                        </DialogFooter>
                    </div>
                </DialogBody>
            </DialogContent>
        </Dialog>
    }
    .into_any()
}

/// «Sostituisci valore»: il nuovo valore prende il posto del vecchio.
#[component]
fn SetValueDialog(tenant: String, row: SecretRow) -> impl IntoView {
    let hydrated = use_hydrated();
    let value = RwSignal::new(String::new());
    let kind = RwSignal::new(row.kind.clone());
    let replace = {
        let (tenant, id) = (tenant.clone(), row.id.clone());
        Action::new(move |_: &()| {
            let (tenant, id) = (tenant.clone(), id.clone());
            let secret = value.get_untracked();
            async move { ui_vault_set_value(tenant, id, secret).await }
        })
    };
    let pending = replace.pending();
    let error = Signal::derive(move || replace.value().get().and_then(Result::err));
    let href = done_href(&tenant, "valore");
    Effect::new(move |_| {
        if let Some(Ok(_)) = replace.value().get() {
            // Il valore non resta nel client: si svuota prima di ricaricare.
            value.set(String::new());
            go(&href);
        }
    });
    let title = format!("{} — {}", texts::SET_VALUE, row.name);
    let id = format!("vault-value-{}", row.id);
    let login = tenant;
    view! {
        <Dialog>
            <RowDialogKey key=row_key("value", &row.id) />
            <DialogContent class="max-w-lg">
                <DialogBody>
                    <div class="flex flex-col gap-4">
                        <DialogHeader class="pr-6">
                            <DialogTitle>{title}</DialogTitle>
                            <DialogDescription>{texts::SET_VALUE_DESCRIPTION}</DialogDescription>
                        </DialogHeader>
                        {move || {
                            general_error(error.get(), &["value"])
                                .map(|error| view! { <ErrorAlert error=error tenant=login.clone() /> })
                        }}
                        <ValueField id=id kind=kind value=value error=error />
                        <DialogFooter>
                            <DialogClose>{texts::CANCEL}</DialogClose>
                            <Button
                                attr:r#type="button"
                                attr:disabled=move || !hydrated.get() || pending.get()
                                on:click=move |_| {
                                    replace.dispatch(());
                                }
                            >
                                {texts::REPLACE}
                            </Button>
                        </DialogFooter>
                    </div>
                </DialogBody>
            </DialogContent>
        </Dialog>
    }
    .into_any()
}

/// «Elimina», con conferma (`AlertDialog`): con la credenziale in uso il
/// messaggio del server dice da chi.
#[component]
fn DeleteSecretDialog(tenant: String, row: SecretRow) -> impl IntoView {
    let delete = {
        let (tenant, id) = (tenant.clone(), row.id.clone());
        Action::new(move |_: &()| {
            let (tenant, id) = (tenant.clone(), id.clone());
            async move { ui_vault_delete(tenant, id).await }
        })
    };
    let href = done_href(&tenant, "eliminata");
    let question = format!("{} {}?", texts::DELETE, row.name);
    view! {
        <ConfirmActionDialog
            title=question
            description=Some(texts::DELETE_DESCRIPTION)
            action=delete
            done_href=href
            tenant=tenant
            confirm=texts::DELETE
        >
            <RowDialogKey key=row_key("delete", &row.id) />
        </ConfirmActionDialog>
    }
    .into_any()
}
