//! Attuatori (Fase 5, pezzo 2, spec §18): `/{t}/admin/actuators` (elenco,
//! gruppo «Automazioni», `Actuators: Elenco`) e `/{t}/admin/actuators/{id}`
//! (pagina di un attuatore con le schede «Passi», «Impostazioni» ed
//! «Esecuzioni»).
//!
//! La pagina di un attuatore si apre anche dal numero
//! (`/{t}/admin/actuators/600`, il collegamento dei selettori di
//! destinazione): il server lo risolve nell'identificatore.
//!
//! Le scritture richiedono `Actuators: Scrittura`; i passi con una
//! credenziale anche `Vault: Scrittura` (sceglierla dall'elenco vuole
//! `Vault: Elenco`). Nessuna pagina esegue un passo.

use crate::actuators as texts;
use crate::components::ui::alert_dialog::AlertDialogTrigger;
use crate::components::ui::badge::{Badge, BadgeVariant};
use crate::components::ui::button::{Button, ButtonSize, ButtonVariant};
use crate::components::ui::dialog::{
    Dialog, DialogBody, DialogClose, DialogContent, DialogDescription, DialogFooter, DialogHeader,
    DialogTitle, DialogTrigger,
};
use crate::components::ui::tabs::{Tabs, TabsContent, TabsList, TabsTrigger, TabsVariant};
use crate::pages::actuator_runs::{RunsTab, outcome_filter, run_id_param};
use crate::pages::actuator_steps::{
    AreaRow, ChoiceRow, StepsEditor, SwitchRow, TextRow, with_empty,
};
use crate::pages::manage::{
    EmptyState, ErrorAlert, GridColumn, ListGrid, Loading, NoScriptNotice, SuccessNotice,
    encode_query, field_error, general_error, link_button_class, notice, tab_of, use_hydrated,
};
use crate::pages::users::{RowDialogButton, RowDialogKey};
use crate::pages::{ConfirmActionDialog, PageHeader, TenantShell, go, path_param};
use crate::server::{
    ActuatorEditorView, ActuatorRow, ActuatorsPage, ManageError, ui_actuator_create,
    ui_actuator_delete, ui_actuator_get, ui_actuator_update, ui_actuators_list,
};
use icons::Trash2;
use leptos::prelude::*;
use leptos_router::hooks::use_query_map;
use std::sync::Arc;
use yggdrasil_wire::actuators::{ActuatorLimits, ActuatorPatchInput};

/// Avviso dell'esito dall'URL (`?esito=…`).
pub fn actuators_notice(outcome: Option<String>) -> Option<&'static str> {
    notice(
        outcome,
        &[
            ("creato", texts::CREATED_DONE),
            ("passi", texts::STEPS_SAVED_DONE),
            ("impostazioni", texts::SETTINGS_SAVED_DONE),
            ("eliminato", texts::DELETED_DONE),
        ],
    )
}

fn list_href(tenant: &str) -> String {
    format!("/{tenant}/admin/actuators")
}

fn done_href(tenant: &str, outcome: &str) -> String {
    format!("{}?esito={outcome}", list_href(tenant))
}

fn detail_href(tenant: &str, id: &str, tab: &str, outcome: &str) -> String {
    format!("{}/{id}?scheda={tab}&esito={outcome}", list_href(tenant))
}

/// Pagina dopo `cursor`.
fn next_href(tenant: &str, cursor: &str) -> String {
    format!("{}?dopo={}", list_href(tenant), encode_query(cursor))
}

fn row_key(kind: &str, id: &str) -> String {
    format!("{kind}:{id}")
}

// ---------------------------------------------------------------- elenco ----

/// Pagina «Attuatori».
#[component]
pub fn ActuatorsPage() -> impl IntoView {
    let tenant = path_param("tenant");
    let query = use_query_map().read_untracked();
    let notice = actuators_notice(query.get("esito"));
    let after = query.get("dopo").unwrap_or_default();
    let data = OnceResource::new(ui_actuators_list(tenant.clone(), after));
    view! {
        <TenantShell>
            <div class="flex w-full min-w-0 flex-col gap-3">
                <Suspense fallback=Loading>
                    {move || {
                        let tenant = tenant.clone();
                        Suspend::new(async move {
                            match data.await {
                                Ok(view) => {
                                    view! { <ActuatorsBody view=view tenant=tenant notice=notice /> }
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
fn ActuatorsBody(
    view: ActuatorsPage,
    tenant: String,
    notice: Option<&'static str>,
) -> impl IntoView {
    let can_write = view.can_write;
    let actions =
        can_write.then(|| view! { <NewActuatorDialog tenant=tenant.clone() /> }.into_any());
    let dialogs = can_write.then(|| {
        view.items
            .iter()
            .map(|row| {
                view! { <DeleteActuatorDialog tenant=tenant.clone() row=row.clone() /> }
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
        GridColumn::new("number", texts::COL_NUMBER, 120)
            .primary()
            .class("font-mono"),
        GridColumn::new("name", texts::COL_NAME, 240).grow(),
        GridColumn::new("state", texts::COL_STATE, 110),
        GridColumn::new("steps", texts::COL_STEPS, 90).class("tabular-nums"),
        GridColumn::new("last", texts::COL_LAST, 230),
    ];
    let cell = Arc::new(|row: &ActuatorRow, column: &'static str| match column {
        "number" => row.number.clone().into_any(),
        "name" => {
            let (name, description) = (row.name.clone(), row.description.clone());
            view! {
                <span class="truncate font-medium" title=description>
                    {name}
                </span>
            }
            .into_any()
        }
        "state" => {
            let (variant, label) = if row.enabled {
                (BadgeVariant::Secondary, texts::STATE_ON)
            } else {
                (BadgeVariant::Outline, texts::STATE_OFF)
            };
            view! { <Badge variant=variant>{label}</Badge> }.into_any()
        }
        "steps" => row.steps_count.to_string().into_any(),
        _ => match &row.last_outcome {
            Some(code) => {
                let variant = if texts::outcome_is_bad(code) {
                    BadgeVariant::Destructive
                } else {
                    BadgeVariant::Secondary
                };
                let label = texts::outcome_label(code);
                view! { <Badge variant=variant>{label}</Badge> }.into_any()
            }
            None => texts::NONE.into_any(),
        },
    });
    let key = Arc::new(|row: &ActuatorRow| row.id.clone());
    let href = {
        let tenant = tenant.clone();
        Arc::new(move |row: &ActuatorRow| Some(format!("{}/{}", list_href(&tenant), row.id)))
    };
    let actions_cell = Arc::new(|row: &ActuatorRow| {
        view! {
            <div class="flex items-center justify-end gap-1">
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
                row_href=href
                actions=actions_cell
                actions_width=70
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
                row_href=href
                empty=|| ()
                unbounded=true
            />
        }
        .into_any()
    };
    view! {
        <PageHeader title=texts::TITLE description=texts::DESCRIPTION actions=actions />
        {notice.map(|message| view! { <SuccessNotice message=message /> })}
        <NoScriptNotice />
        <div class="-mt-3 h-0" data-name="ActuatorDialogs">{dialogs}</div>
        {grid}
        {next}
    }
    .into_any()
}

/// «Nuovo attuatore»: numero, nome e descrizione; poi si apre la sua pagina.
#[component]
fn NewActuatorDialog(tenant: String) -> impl IntoView {
    let hydrated = use_hydrated();
    let number = RwSignal::new(String::new());
    let name = RwSignal::new(String::new());
    let description = RwSignal::new(String::new());
    let create = {
        let tenant = tenant.clone();
        Action::new(move |_: &()| {
            let tenant = tenant.clone();
            let (number, name) = (
                number.get_untracked().trim().to_string(),
                name.get_untracked().trim().to_string(),
            );
            let description = description.get_untracked();
            async move { ui_actuator_create(tenant, number, name, description).await }
        })
    };
    let pending = create.pending();
    let error = Signal::derive(move || create.value().get().and_then(Result::err));
    let created_tenant = tenant.clone();
    Effect::new(move |_| {
        if let Some(Ok(row)) = create.value().get() {
            go(&detail_href(&created_tenant, &row.id, "passi", "creato"));
        }
    });
    let field = move |field: &'static str| Signal::derive(move || field_error(error.get(), field));
    let login = tenant;
    view! {
        <Dialog>
            <DialogTrigger
                variant=ButtonVariant::Default
                size=ButtonSize::Sm
                attr:data-actuator-action="new"
            >
                {texts::NEW_ACTUATOR}
            </DialogTrigger>
            <DialogContent class="max-w-lg overflow-y-auto">
                <DialogBody>
                    <div class="flex flex-col gap-4" data-name="NewActuatorDialog">
                        <DialogHeader class="pr-6">
                            <DialogTitle>{texts::NEW_ACTUATOR}</DialogTitle>
                            <DialogDescription>{texts::NEW_DESCRIPTION}</DialogDescription>
                        </DialogHeader>
                        {move || {
                            general_error(error.get(), &["number", "name", "description"])
                                .map(|error| view! { <ErrorAlert error=error tenant=login.clone() /> })
                        }}
                        <TextRow
                            id="actuator-new-number"
                            label=texts::FIELD_NUMBER
                            hint=texts::FIELD_NUMBER_HINT
                            required=true
                            value=number
                            error=field("number")
                        />
                        <TextRow
                            id="actuator-new-name"
                            label=texts::FIELD_NAME
                            hint=texts::FIELD_NAME_HINT
                            required=true
                            value=name
                            error=field("name")
                        />
                        <TextRow
                            id="actuator-new-description"
                            label=texts::FIELD_DESCRIPTION
                            value=description
                            error=field("description")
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

/// «Elimina» dall'elenco, con conferma.
#[component]
fn DeleteActuatorDialog(tenant: String, row: ActuatorRow) -> impl IntoView {
    let delete = {
        let (tenant, id) = (tenant.clone(), row.id.clone());
        Action::new(move |_: &()| {
            let (tenant, id) = (tenant.clone(), id.clone());
            async move { ui_actuator_delete(tenant, id).await }
        })
    };
    let href = done_href(&tenant, "eliminato");
    let question = format!("{} {} {}?", texts::DELETE, row.number, row.name);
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

// -------------------------------------------------------------- dettaglio ----

/// Pagina di un attuatore: «Passi», «Impostazioni» ed «Esecuzioni».
#[component]
pub fn ActuatorDetailPage() -> impl IntoView {
    let tenant = path_param("tenant");
    let id = path_param("id");
    let query = use_query_map().read_untracked();
    let notice = actuators_notice(query.get("esito"));
    let tab = tab_of(&texts::TABS, query.get("scheda").as_deref(), |_| true);
    let outcome = outcome_filter(query.get("stato"));
    let after = query.get("dopo").unwrap_or_default();
    let run = run_id_param(query.get("esecuzione"));
    let data = OnceResource::new(ui_actuator_get(tenant.clone(), id));
    view! {
        <TenantShell>
            <div class="flex w-full min-w-0 flex-col gap-3">
                <Suspense fallback=Loading>
                    {move || {
                        let (tenant, outcome, after, run) = (
                            tenant.clone(),
                            outcome.clone(),
                            after.clone(),
                            run.clone(),
                        );
                        Suspend::new(async move {
                            match data.await {
                                Ok(view) => {
                                    view! {
                                        <ActuatorDetailBody
                                            view=view
                                            tenant=tenant
                                            tab=tab
                                            notice=notice
                                            outcome=outcome
                                            after=after
                                            run=run
                                        />
                                    }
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
fn ActuatorDetailBody(
    view: ActuatorEditorView,
    tenant: String,
    tab: &'static str,
    notice: Option<&'static str>,
    outcome: String,
    after: String,
    run: Option<String>,
) -> impl IntoView {
    let detail = view.detail.clone();
    let id = detail.id.clone();
    let title = format!("{} {}", detail.number, detail.name);
    let state = if detail.enabled {
        view! { <Badge variant=BadgeVariant::Secondary>{texts::STATE_ON}</Badge> }
    } else {
        view! { <Badge variant=BadgeVariant::Outline>{texts::STATE_OFF}</Badge> }
    };
    let delete = view.can_write.then(|| {
        let action = {
            let (tenant, id) = (tenant.clone(), id.clone());
            Action::new(move |_: &()| {
                let (tenant, id) = (tenant.clone(), id.clone());
                async move { ui_actuator_delete(tenant, id).await }
            })
        };
        view! {
            <ConfirmActionDialog
                title=format!("{} {}?", texts::DELETE, title)
                description=Some(texts::DELETE_DESCRIPTION)
                action=action
                done_href=done_href(&tenant, "eliminato")
                tenant=tenant.clone()
                confirm=texts::DELETE
            >
                <AlertDialogTrigger variant=ButtonVariant::Outline size=ButtonSize::Sm>
                    <Trash2 />
                    {texts::DELETE}
                </AlertDialogTrigger>
            </ConfirmActionDialog>
        }
        .into_any()
    });
    let header_title = format!("{} {}", detail.number, detail.name);
    let description = detail.description.clone();
    let actions =
        Some(view! { <div class="flex items-center gap-2">{state} {delete}</div> }.into_any());
    let (steps_tenant, settings_tenant) = (tenant.clone(), tenant.clone());
    let steps_view = view.clone();
    let steps_done = detail_href(&tenant, &id, "passi", "passi");
    let settings_done = detail_href(&tenant, &id, "impostazioni", "impostazioni");
    view! {
        <PageHeader title=header_title description=description actions=actions />
        {notice.map(|message| view! { <SuccessNotice message=message /> })}
        <NoScriptNotice />
        <Tabs default_value=tab class="w-full gap-3">
            <TabsList variant=TabsVariant::Line class="w-full flex-wrap justify-start">
                {texts::TABS
                    .iter()
                    .map(|(value, label)| view! { <TabsTrigger value=*value>{*label}</TabsTrigger> })
                    .collect_view()}
            </TabsList>
            <TabsContent value="passi" class="w-full">
                <StepsEditor tenant=steps_tenant view=steps_view done_href=steps_done />
            </TabsContent>
            <TabsContent value="impostazioni" class="w-full">
                <SettingsTab tenant=settings_tenant view=view done_href=settings_done />
            </TabsContent>
            <TabsContent value="esecuzioni" class="w-full">
                <RunsTab tenant=tenant id=id outcome=outcome after=after run=run />
            </TabsContent>
        </Tabs>
    }
    .into_any()
}

/// Scheda «Impostazioni»: nome, descrizione, stato, interni ammessi, classe
/// per le uscite esterne, audio d'errore e tempo complessivo.
#[component]
fn SettingsTab(tenant: String, view: ActuatorEditorView, done_href: String) -> impl IntoView {
    let hydrated = use_hydrated();
    let detail = view.detail.clone();
    let can_write = view.can_write;
    let name = RwSignal::new(detail.name.clone());
    let description = RwSignal::new(detail.description.clone());
    let enabled = RwSignal::new(detail.enabled);
    let extensions = RwSignal::new(detail.allowed_extensions.join("\n"));
    let class = RwSignal::new(detail.external_class.clone().unwrap_or_default());
    let sound = RwSignal::new(detail.error_sound.clone().unwrap_or_default());
    let total = RwSignal::new(detail.limits.total_s.to_string());
    let save = {
        let (tenant, id) = (tenant.clone(), detail.id.clone());
        Action::new(move |_: &()| {
            let (tenant, id) = (tenant.clone(), id.clone());
            let total_text = total.get_untracked();
            let limits = total_text
                .trim()
                .parse::<u32>()
                .ok()
                .map(|total_s| ActuatorLimits { total_s });
            let invalid_total = limits.is_none();
            let patch = ActuatorPatchInput {
                name: Some(name.get_untracked().trim().to_string()),
                description: Some(description.get_untracked()),
                enabled: Some(enabled.get_untracked()),
                allowed_extensions: Some(texts::parse_numbers(&extensions.get_untracked())),
                external_class: Some(non_empty(&class.get_untracked())),
                error_sound: Some(non_empty(&sound.get_untracked())),
                limits,
                steps: None,
            };
            // Un `ActuatorPatchInput` si scrive sempre in JSON.
            let payload = serde_json::to_string(&patch).unwrap_or_default();
            async move {
                if invalid_total {
                    return Err(ManageError::at("limits", texts::INVALID_TOTAL));
                }
                ui_actuator_update(tenant, id, payload).await
            }
        })
    };
    let pending = save.pending();
    let error = Signal::derive(move || save.value().get().and_then(Result::err));
    Effect::new(move |_| {
        if let Some(Ok(rows)) = save.value().get()
            && rows.is_empty()
        {
            go(&done_href);
        }
    });
    let field = move |field: &'static str| Signal::derive(move || field_error(error.get(), field));
    let sounds: Vec<(String, String)> = view
        .choices
        .sounds
        .as_ref()
        .map(|sounds| {
            sounds
                .iter()
                .map(|sound| (sound.number.clone(), sound.label()))
                .collect()
        })
        .unwrap_or_default();
    let sound_field = if view.choices.sounds.is_some() {
        view! {
            <ChoiceRow
                id="actuator-error-sound"
                label=texts::FIELD_ERROR_SOUND
                options=with_empty(texts::CHOICE_NONE, sounds, &sound.get_untracked())
                value=sound
                hint=texts::FIELD_ERROR_SOUND_HINT
                error=field("error_sound")
            />
        }
        .into_any()
    } else {
        view! {
            <TextRow
                id="actuator-error-sound"
                label=texts::FIELD_ERROR_SOUND
                value=sound
                hint=texts::FIELD_ERROR_SOUND_HINT
                error=field("error_sound")
            />
        }
        .into_any()
    };
    let classes: Vec<(String, String)> = view
        .choices
        .classes
        .iter()
        .map(|class| (class.clone(), class.clone()))
        .collect();
    let class_options = with_empty(texts::CHOICE_NONE, classes, &class.get_untracked());
    let save_button = can_write.then(|| {
        view! {
            <div class="flex justify-end">
                <Button
                    attr:r#type="button"
                    attr:data-name="SaveSettings"
                    attr:disabled=move || !hydrated.get() || pending.get()
                    on:click=move |_| {
                        save.dispatch(());
                    }
                >
                    {texts::SAVE}
                </Button>
            </div>
        }
    });
    let login = tenant;
    view! {
        <div class="flex max-w-2xl flex-col gap-4" data-name="ActuatorSettings">
            {move || {
                general_error(
                        error.get(),
                        &[
                            "name",
                            "description",
                            "allowed_extensions",
                            "external_class",
                            "error_sound",
                            "limits",
                        ],
                    )
                    .map(|error| view! { <ErrorAlert error=error tenant=login.clone() /> })
            }}
            <TextRow
                id="actuator-name"
                label=texts::FIELD_NAME
                hint=texts::FIELD_NAME_HINT
                required=true
                value=name
                error=field("name")
            />
            <TextRow
                id="actuator-description"
                label=texts::FIELD_DESCRIPTION
                value=description
                error=field("description")
            />
            <SwitchRow
                id="actuator-enabled"
                label=texts::FIELD_ENABLED
                description=texts::FIELD_ENABLED_HINT
                value=enabled
            />
            <AreaRow
                id="actuator-extensions"
                label=texts::FIELD_EXTENSIONS
                hint=texts::FIELD_EXTENSIONS_HINT
                value=extensions
                rows=3
                error=field("allowed_extensions")
            />
            <ChoiceRow
                id="actuator-class"
                label=texts::FIELD_CLASS
                options=class_options
                value=class
                hint=texts::FIELD_CLASS_HINT
                error=field("external_class")
            />
            {sound_field}
            <TextRow
                id="actuator-total"
                label=texts::FIELD_TOTAL
                hint=texts::FIELD_TOTAL_HINT
                kind=crate::components::ui::input::InputType::Number
                value=total
                error=field("limits")
            />
            {save_button}
        </div>
    }
    .into_any()
}

fn non_empty(text: &str) -> Option<String> {
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notices_from_the_url() {
        assert_eq!(
            actuators_notice(Some("creato".to_string())),
            Some(texts::CREATED_DONE)
        );
        assert_eq!(
            actuators_notice(Some("passi".to_string())),
            Some(texts::STEPS_SAVED_DONE)
        );
        assert_eq!(actuators_notice(Some("altro".to_string())), None);
        assert_eq!(actuators_notice(None), None);
    }

    #[test]
    fn links_keep_the_tab() {
        assert_eq!(
            detail_href("acme", "a1", "passi", "creato"),
            "/acme/admin/actuators/a1?scheda=passi&esito=creato"
        );
        assert_eq!(next_href("acme", "a b"), "/acme/admin/actuators?dopo=a%20b");
    }
}
