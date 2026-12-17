//! Instradamenti dinamici (Fase 5, pezzo 3, spec §17):
//! `/{t}/admin/dynamic-routes` (elenco, gruppo «Automazioni»,
//! `DynamicRoutes: Elenco`) e `/{t}/admin/dynamic-routes/{id}` (pagina di
//! un instradamento con le schede «Passi», «Impostazioni» ed «Esecuzioni»).
//!
//! La pagina di un instradamento si apre anche dal nome
//! (`/{t}/admin/dynamic-routes/cattivi_pagatori`, il collegamento dei
//! selettori di destinazione): il server lo risolve nell'identificatore.
//! «Passi» è l'editor comune degli attuatori in modalità instradamento
//! ([`FlowKind::DynamicRoute`]).
//!
//! Le scritture richiedono `DynamicRoutes: Scrittura`; i passi con una
//! credenziale anche `Vault: Scrittura`. Nessuna pagina esegue un passo.

use crate::actuators as step_texts;
use crate::call_apps::DestinationContext;
use crate::components::ui::alert_dialog::AlertDialogTrigger;
use crate::components::ui::badge::{Badge, BadgeVariant};
use crate::components::ui::button::{Button, ButtonSize, ButtonVariant};
use crate::components::ui::dialog::{
    Dialog, DialogBody, DialogClose, DialogContent, DialogDescription, DialogFooter, DialogHeader,
    DialogTitle, DialogTrigger,
};
use crate::components::ui::input::InputType;
use crate::components::ui::tabs::{Tabs, TabsContent, TabsList, TabsTrigger, TabsVariant};
use crate::dynamic_routes as texts;
use crate::pages::actuator_runs::{outcome_filter, run_id_param};
use crate::pages::destination::DestinationEditor;
use crate::pages::dynamic_route_runs::RouteRunsTab;
use crate::pages::flow_steps::{
    ChoiceRow, FlowKind, FlowStepsEditor, SaveFuture, SwitchRow, TextRow, with_empty,
};
use crate::pages::manage::{
    EmptyState, ErrorAlert, GridColumn, ListGrid, Loading, NoScriptNotice, SuccessNotice,
    encode_query, field_error, general_error, link_button_class, notice, tab_of, use_hydrated,
};
use crate::pages::users::{RowDialogButton, RowDialogKey};
use crate::pages::{ConfirmActionDialog, PageHeader, TenantShell, go, path_param};
use crate::server::{
    DestinationChoices, DestinationType, DynamicRouteEditorView, DynamicRouteRow,
    DynamicRoutesPage, ManageError, RuleDestination, ui_dynamic_route_create,
    ui_dynamic_route_delete, ui_dynamic_route_get, ui_dynamic_route_update, ui_dynamic_routes_list,
};
use icons::Trash2;
use leptos::prelude::*;
use leptos_router::hooks::use_query_map;
use std::sync::Arc;
use yggdrasil_wire::destination::Destination;
use yggdrasil_wire::dynamic_routes::{DynamicRouteInput, DynamicRoutePatchInput, FlowLimits};
use yggdrasil_wire::flow::{GotoStep, Step};

/// Avviso dell'esito dall'URL (`?esito=…`).
pub fn dynamic_routes_notice(outcome: Option<String>) -> Option<&'static str> {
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
    format!("/{tenant}/admin/dynamic-routes")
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

/// Una destinazione in italiano: «Coda 600», «Riaggancia».
pub fn destination_label(destination: &Destination) -> String {
    let code = destination.kind.as_storage_str();
    let label = DestinationType::from_value(code).map_or(code, DestinationType::label);
    if destination.number.is_empty() {
        label.to_string()
    } else {
        format!("{label} {}", destination.number)
    }
}

/// Salva la lista intera dei passi di un instradamento.
fn save_route_steps(tenant: String, id: String, steps: Vec<Step>) -> SaveFuture {
    let patch = DynamicRoutePatchInput {
        steps: Some(steps),
        ..DynamicRoutePatchInput::default()
    };
    // Un `DynamicRoutePatchInput` si scrive sempre in JSON.
    let payload = serde_json::to_string(&patch).unwrap_or_default();
    Box::pin(async move { ui_dynamic_route_update(tenant, id, payload).await })
}

// ---------------------------------------------------------------- elenco ----

/// Pagina «Instradamenti dinamici».
#[component]
pub fn DynamicRoutesPage() -> impl IntoView {
    let tenant = path_param("tenant");
    let query = use_query_map().read_untracked();
    let notice = dynamic_routes_notice(query.get("esito"));
    let after = query.get("dopo").unwrap_or_default();
    let data = OnceResource::new(ui_dynamic_routes_list(tenant.clone(), after));
    view! {
        <TenantShell>
            <div class="flex w-full min-w-0 flex-col gap-3">
                <Suspense fallback=Loading>
                    {move || {
                        let tenant = tenant.clone();
                        Suspend::new(async move {
                            match data.await {
                                Ok(view) => {
                                    view! { <DynamicRoutesBody view=view tenant=tenant notice=notice /> }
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
fn DynamicRoutesBody(
    view: DynamicRoutesPage,
    tenant: String,
    notice: Option<&'static str>,
) -> impl IntoView {
    let can_write = view.can_write;
    let actions = match (can_write, view.choices.clone()) {
        (true, Some(choices)) => {
            Some(view! { <NewRouteDialog tenant=tenant.clone() choices=choices /> }.into_any())
        }
        _ => None,
    };
    let dialogs = can_write.then(|| {
        view.items
            .iter()
            .map(|row| view! { <DeleteRouteDialog tenant=tenant.clone() row=row.clone() /> })
            .collect_view()
    });
    let next = view.next_after.clone().map(|cursor| {
        let href = next_href(&tenant, &cursor);
        view! {
            <div>
                <a href=href rel="external" class=link_button_class(ButtonVariant::Outline)>
                    {step_texts::LOAD_MORE}
                </a>
            </div>
        }
    });
    let columns = vec![
        GridColumn::new("name", texts::COL_NAME, 240)
            .primary()
            .class("font-mono")
            .grow(),
        GridColumn::new("state", texts::COL_STATE, 110),
        GridColumn::new("fallback", texts::COL_FALLBACK_DESTINATION, 200),
        GridColumn::new("steps", texts::COL_STEPS, 90).class("tabular-nums"),
        GridColumn::new("last", texts::COL_LAST, 230),
    ];
    let cell = Arc::new(|row: &DynamicRouteRow, column: &'static str| match column {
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
                (BadgeVariant::Secondary, step_texts::STATE_ON)
            } else {
                (BadgeVariant::Outline, step_texts::STATE_OFF)
            };
            view! { <Badge variant=variant>{label}</Badge> }.into_any()
        }
        "fallback" => destination_label(&row.fallback).into_any(),
        "steps" => row.steps_count.to_string().into_any(),
        _ => match &row.last_outcome {
            Some(code) => {
                let variant = if step_texts::outcome_is_bad(code) {
                    BadgeVariant::Destructive
                } else {
                    BadgeVariant::Secondary
                };
                let label = step_texts::outcome_label(code);
                view! { <Badge variant=variant>{label}</Badge> }.into_any()
            }
            None => step_texts::NONE.into_any(),
        },
    });
    let key = Arc::new(|row: &DynamicRouteRow| row.id.clone());
    let href = {
        let tenant = tenant.clone();
        Arc::new(move |row: &DynamicRouteRow| Some(format!("{}/{}", list_href(&tenant), row.id)))
    };
    let actions_cell = Arc::new(|row: &DynamicRouteRow| {
        view! {
            <div class="flex items-center justify-end gap-1">
                <RowDialogButton
                    key=row_key("delete", &row.id)
                    title=step_texts::DELETE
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
        <div class="-mt-3 h-0" data-name="DynamicRouteDialogs">{dialogs}</div>
        {grid}
        {next}
    }
    .into_any()
}

/// «Nuovo instradamento»: nome, descrizione e ripiego; un solo passo, «Vai
/// a» verso il ripiego (nessun ramo aperto). Poi si apre la sua pagina.
#[component]
fn NewRouteDialog(tenant: String, choices: DestinationChoices) -> impl IntoView {
    let hydrated = use_hydrated();
    let name = RwSignal::new(String::new());
    let description = RwSignal::new(String::new());
    let fallback = RwSignal::new(RuleDestination::new(DestinationType::Hangup, ""));
    let choices = StoredValue::new(choices);
    let create = {
        let tenant = tenant.clone();
        Action::new(move |_: &()| {
            let tenant = tenant.clone();
            let fallback = step_texts::destination_of(&fallback.get_untracked());
            let payload = fallback.as_ref().ok().map(|fallback| {
                let input = DynamicRouteInput {
                    name: name.get_untracked().trim().to_string(),
                    description: description.get_untracked(),
                    enabled: true,
                    fallback: fallback.clone(),
                    external_class: None,
                    limits: None,
                    steps: vec![Step::Goto(GotoStep {
                        destination: fallback.clone(),
                    })],
                };
                // Un `DynamicRouteInput` si scrive sempre in JSON.
                serde_json::to_string(&input).unwrap_or_default()
            });
            async move {
                match payload {
                    Some(payload) => ui_dynamic_route_create(tenant, payload).await,
                    None => Err(ManageError::at("fallback", texts::INVALID_FALLBACK)),
                }
            }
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
                attr:data-dynamic-route-action="new"
            >
                {texts::NEW_ROUTE}
            </DialogTrigger>
            <DialogContent class="max-w-lg overflow-y-auto">
                <DialogBody>
                    <div class="flex flex-col gap-4" data-name="NewDynamicRouteDialog">
                        <DialogHeader class="pr-6">
                            <DialogTitle>{texts::NEW_ROUTE}</DialogTitle>
                            <DialogDescription>{texts::NEW_DESCRIPTION}</DialogDescription>
                        </DialogHeader>
                        {move || {
                            general_error(
                                    error.get(),
                                    &["name", "description", "fallback", "external_class"],
                                )
                                .map(|error| view! { <ErrorAlert error=error tenant=login.clone() /> })
                        }}
                        <TextRow
                            id="dynamic-route-new-name"
                            label=texts::FIELD_NAME
                            hint=texts::FIELD_NAME_HINT
                            required=true
                            value=name
                            error=field("name")
                        />
                        <TextRow
                            id="dynamic-route-new-description"
                            label=texts::FIELD_DESCRIPTION
                            value=description
                            error=field("description")
                        />
                        <DestinationEditor
                            id="dynamic-route-new-fallback"
                            label=texts::FIELD_FALLBACK
                            context=DestinationContext::Route
                            value=fallback
                            choices=choices
                            message=field("fallback")
                        />
                        <DialogFooter>
                            <DialogClose>{step_texts::CANCEL}</DialogClose>
                            <Button
                                attr:r#type="button"
                                attr:disabled=move || !hydrated.get() || pending.get()
                                on:click=move |_| {
                                    create.dispatch(());
                                }
                            >
                                {step_texts::CREATE}
                            </Button>
                        </DialogFooter>
                    </div>
                </DialogBody>
            </DialogContent>
        </Dialog>
    }
    .into_any()
}

/// «Elimina» dall'elenco, con conferma; chi cita l'instradamento arriva
/// nell'avviso come elenco.
#[component]
fn DeleteRouteDialog(tenant: String, row: DynamicRouteRow) -> impl IntoView {
    let delete = {
        let (tenant, id) = (tenant.clone(), row.id.clone());
        Action::new(move |_: &()| {
            let (tenant, id) = (tenant.clone(), id.clone());
            async move { ui_dynamic_route_delete(tenant, id).await }
        })
    };
    let href = done_href(&tenant, "eliminato");
    let question = format!("{} {}?", step_texts::DELETE, row.name);
    view! {
        <ConfirmActionDialog
            title=question
            description=Some(texts::DELETE_DESCRIPTION)
            action=delete
            done_href=href
            tenant=tenant
            confirm=step_texts::DELETE
        >
            <RowDialogKey key=row_key("delete", &row.id) />
        </ConfirmActionDialog>
    }
    .into_any()
}

// -------------------------------------------------------------- dettaglio ----

/// Pagina di un instradamento: «Passi», «Impostazioni» ed «Esecuzioni».
#[component]
pub fn DynamicRouteDetailPage() -> impl IntoView {
    let tenant = path_param("tenant");
    let id = path_param("id");
    let query = use_query_map().read_untracked();
    let notice = dynamic_routes_notice(query.get("esito"));
    let tab = tab_of(&step_texts::TABS, query.get("scheda").as_deref(), |_| true);
    let outcome = outcome_filter(query.get("stato"));
    let after = query.get("dopo").unwrap_or_default();
    let run = run_id_param(query.get("esecuzione"));
    let data = OnceResource::new(ui_dynamic_route_get(tenant.clone(), id));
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
                                        <DynamicRouteDetailBody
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
fn DynamicRouteDetailBody(
    view: DynamicRouteEditorView,
    tenant: String,
    tab: &'static str,
    notice: Option<&'static str>,
    outcome: String,
    after: String,
    run: Option<String>,
) -> impl IntoView {
    let detail = view.detail.clone();
    let id = detail.id.clone();
    let state = if detail.enabled {
        view! { <Badge variant=BadgeVariant::Secondary>{step_texts::STATE_ON}</Badge> }
    } else {
        view! { <Badge variant=BadgeVariant::Outline>{step_texts::STATE_OFF}</Badge> }
    };
    let delete = view.can_write.then(|| {
        let action = {
            let (tenant, id) = (tenant.clone(), id.clone());
            Action::new(move |_: &()| {
                let (tenant, id) = (tenant.clone(), id.clone());
                async move { ui_dynamic_route_delete(tenant, id).await }
            })
        };
        view! {
            <ConfirmActionDialog
                title=format!("{} {}?", step_texts::DELETE, detail.name)
                description=Some(texts::DELETE_DESCRIPTION)
                action=action
                done_href=done_href(&tenant, "eliminato")
                tenant=tenant.clone()
                confirm=step_texts::DELETE
            >
                <AlertDialogTrigger variant=ButtonVariant::Outline size=ButtonSize::Sm>
                    <Trash2 />
                    {step_texts::DELETE}
                </AlertDialogTrigger>
            </ConfirmActionDialog>
        }
        .into_any()
    });
    let header_title = detail.name.clone();
    let description = detail.description.clone();
    let actions =
        Some(view! { <div class="flex items-center gap-2">{state} {delete}</div> }.into_any());
    let settings_tenant = tenant.clone();
    let steps_done = detail_href(&tenant, &id, "passi", "passi");
    let settings_done = detail_href(&tenant, &id, "impostazioni", "impostazioni");
    let steps_editor = {
        let view = view.clone();
        view! {
            <FlowStepsEditor
                tenant=tenant.clone()
                id=view.detail.id
                steps=view.detail.steps
                problems=view.detail.problems
                can_write=view.can_write
                can_use_secrets=view.can_use_secrets
                secrets=view.secrets
                choices=view.choices
                kind=FlowKind::DynamicRoute
                save=save_route_steps
                done_href=steps_done
            />
        }
    };
    view! {
        <PageHeader title=header_title description=description actions=actions />
        {notice.map(|message| view! { <SuccessNotice message=message /> })}
        <NoScriptNotice />
        <Tabs default_value=tab class="w-full gap-3">
            <TabsList variant=TabsVariant::Line class="w-full flex-wrap justify-start">
                {step_texts::TABS
                    .iter()
                    .map(|(value, label)| view! { <TabsTrigger value=*value>{*label}</TabsTrigger> })
                    .collect_view()}
            </TabsList>
            <TabsContent value="passi" class="w-full">
                {steps_editor}
            </TabsContent>
            <TabsContent value="impostazioni" class="w-full">
                <SettingsTab tenant=settings_tenant view=view done_href=settings_done />
            </TabsContent>
            <TabsContent value="esecuzioni" class="w-full">
                <RouteRunsTab tenant=tenant id=id outcome=outcome after=after run=run />
            </TabsContent>
        </Tabs>
    }
    .into_any()
}

/// Scheda «Impostazioni» (il nome si sceglie solo alla creazione e sta nel
/// titolo della pagina): descrizione, stato, ripiego
/// col selettore condiviso, classe per le uscite esterne e tempo
/// complessivo.
#[component]
fn SettingsTab(tenant: String, view: DynamicRouteEditorView, done_href: String) -> impl IntoView {
    let hydrated = use_hydrated();
    let detail = view.detail.clone();
    let can_write = view.can_write;
    let description = RwSignal::new(detail.description.clone());
    let enabled = RwSignal::new(detail.enabled);
    let fallback = RwSignal::new(step_texts::rule_destination_of(&detail.fallback));
    let class = RwSignal::new(detail.external_class.clone().unwrap_or_default());
    let total = RwSignal::new(detail.limits.total_s.to_string());
    let choices = StoredValue::new(view.choices.clone());
    let save = {
        let (tenant, id) = (tenant.clone(), detail.id.clone());
        Action::new(move |_: &()| {
            let (tenant, id) = (tenant.clone(), id.clone());
            let limits = total
                .get_untracked()
                .trim()
                .parse::<u32>()
                .ok()
                .map(|total_s| FlowLimits { total_s });
            let invalid_total = limits.is_none();
            let fallback = step_texts::destination_of(&fallback.get_untracked()).ok();
            let invalid_fallback = fallback.is_none();
            let patch = DynamicRoutePatchInput {
                description: Some(description.get_untracked()),
                enabled: Some(enabled.get_untracked()),
                fallback,
                external_class: Some(non_empty(&class.get_untracked())),
                limits,
                steps: None,
            };
            // Un `DynamicRoutePatchInput` si scrive sempre in JSON.
            let payload = serde_json::to_string(&patch).unwrap_or_default();
            async move {
                if invalid_total {
                    return Err(ManageError::at("limits", texts::INVALID_TOTAL));
                }
                if invalid_fallback {
                    return Err(ManageError::at("fallback", texts::INVALID_FALLBACK));
                }
                ui_dynamic_route_update(tenant, id, payload).await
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
    let classes: Vec<(String, String)> = view
        .choices
        .classes
        .iter()
        .map(|class| (class.clone(), class.clone()))
        .collect();
    let class_options = with_empty(step_texts::CHOICE_NONE, classes, &class.get_untracked());
    let class_missing = Signal::derive(move || {
        fallback.with(|d| d.kind == DestinationType::External.value())
            && class.with(String::is_empty)
    });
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
                    {step_texts::SAVE}
                </Button>
            </div>
        }
    });
    let login = tenant;
    view! {
        <div class="flex max-w-2xl flex-col gap-4" data-name="DynamicRouteSettings">
            {move || {
                general_error(
                        error.get(),
                        &["description", "fallback", "external_class", "limits"],
                    )
                    .map(|error| view! { <ErrorAlert error=error tenant=login.clone() /> })
            }}
            <TextRow
                id="dynamic-route-description"
                label=texts::FIELD_DESCRIPTION
                value=description
                error=field("description")
            />
            <SwitchRow
                id="dynamic-route-enabled"
                label=texts::FIELD_ENABLED
                description=texts::FIELD_ENABLED_HINT
                value=enabled
            />
            <div class="flex flex-col gap-1" data-name="FallbackField">
                <DestinationEditor
                    id="dynamic-route-fallback"
                    label=texts::FIELD_FALLBACK
                    context=DestinationContext::Route
                    value=fallback
                    choices=choices
                    message=field("fallback")
                    class_missing=class_missing
                />
                <p class="text-xs text-muted-foreground">{texts::FIELD_FALLBACK_HINT}</p>
            </div>
            <ChoiceRow
                id="dynamic-route-class"
                label=texts::FIELD_CLASS
                options=class_options
                value=class
                hint=texts::FIELD_CLASS_HINT
                error=field("external_class")
            />
            <TextRow
                id="dynamic-route-total"
                label=texts::FIELD_TOTAL
                hint=texts::FIELD_TOTAL_HINT
                kind=InputType::Number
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
    use yggdrasil_wire::destination::DestinationKind;

    #[test]
    fn notices_from_the_url() {
        assert_eq!(
            dynamic_routes_notice(Some("creato".to_string())),
            Some(texts::CREATED_DONE)
        );
        assert_eq!(dynamic_routes_notice(Some("altro".to_string())), None);
        assert_eq!(dynamic_routes_notice(None), None);
    }

    #[test]
    fn links_keep_the_tab() {
        assert_eq!(
            detail_href("acme", "r1", "passi", "creato"),
            "/acme/admin/dynamic-routes/r1?scheda=passi&esito=creato"
        );
        assert_eq!(
            next_href("acme", "a b"),
            "/acme/admin/dynamic-routes?dopo=a%20b"
        );
    }

    #[test]
    fn fallback_reads_in_italian() {
        assert_eq!(
            destination_label(&Destination::new(DestinationKind::Queue, "600")),
            "Coda 600"
        );
        assert_eq!(
            destination_label(&Destination::new(DestinationKind::Hangup, "")),
            "Riaggancia"
        );
    }
}
