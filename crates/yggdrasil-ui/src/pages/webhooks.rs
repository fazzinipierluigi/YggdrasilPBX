//! Webhook delle applicazioni (Fase 4, pezzo 9, spec §20).
//!
//! - Sezione «Webhook» nella scheda dell'applicazione
//!   (`/{t}/admin/applications/{id}`, [`WebhooksSection`]): i webhook con
//!   indirizzo (senza query), eventi, stato e ultima consegna; «Nuovo
//!   webhook» in un dialogo con una casella per tipo di evento; il segreto si
//!   vede una volta, nel dialogo, solo nel client.
//! - Pagina del webhook (`/{t}/admin/applications/{id}/webhooks/{wid}`,
//!   `Applications: Lettura`): impostazioni, segreto con la rotazione e il
//!   registro delle consegne con il dettaglio in un pannello laterale.
//! - Reti interne raggiungibili dai webhook ([`WebhookNetworksSection`], nella
//!   sicurezza della piattaforma).
//! - Indirizzi non pubblici dei database degli script
//!   ([`ScriptDbNetworksSection`], Fase 5, pezzo 6, P12): la scheda
//!   «Database degli script» della sicurezza della piattaforma, con le porte.
//!
//! Le regole (spec §8-§13) le decidono i servizi: qui arrivano già come
//! `can_act`, `allowed` e `can_retry`. Solo componenti e blocchi rust-ui;
//! dopo un esito la pagina si ricarica dal server (`?esito=…`).

use crate::components::ui::alert::{Alert, AlertDescription, AlertTitle};
use crate::components::ui::alert_dialog::{
    AlertDialog, AlertDialogBody, AlertDialogClose, AlertDialogContent, AlertDialogDescription,
    AlertDialogFooter, AlertDialogHeader, AlertDialogTitle, AlertDialogTrigger,
};
use crate::components::ui::badge::{Badge, BadgeVariant};
use crate::components::ui::button::{Button, ButtonSize, ButtonVariant};
use crate::components::ui::checkbox::Checkbox;
use crate::components::ui::dialog::{
    Dialog, DialogBody, DialogClose, DialogContent, DialogDescription, DialogFooter, DialogHeader,
    DialogTitle, DialogTrigger,
};
use crate::components::ui::empty::{Empty, EmptyDescription, EmptyHeader, EmptyTitle};
use crate::components::ui::field::{Field, FieldDescription, FieldError, FieldLabel};
use crate::components::ui::sheet::{
    Sheet, SheetBody, SheetContent, SheetDescription, SheetHeader, SheetTitle, SheetTrigger,
};
use crate::components::ui::switch::Switch;
use crate::components::ui::table::{
    Table, TableBody, TableCell, TableHead, TableHeader, TableRow, TableWrapper,
};
use crate::pages::dashboard::format_restart;
use crate::pages::manage::{
    CopyField, ErrorAlert, GridColumn, InfoNotice, ListGrid, Loading, NoScriptNotice, SectionCard,
    SelectField, SuccessNotice, TextInput, Toast, field_error, general_error, link_button_class,
    notice, use_hydrated, when,
};
use crate::pages::manage::{DestructiveAlert, WarningAlert};
use crate::pages::users::reload_when_closed;
use crate::pages::{ActionError, ConfirmActionDialog, PageHeader, TenantShell, go, path_param};
use crate::server::{
    CreatedSecretView, DeliveriesPage, DeliveryDetailView, DeliveryRow, EventChoice, ManageError,
    PlatformTenantRow, ScriptDbNetworkRow, WebhookDetail, WebhookNetworkRow, WebhookRow,
    WebhooksView, ui_platform_tenants_list, ui_script_db_networks, ui_security_webhook_networks,
    ui_security_webhook_networks_set, ui_set_script_db_networks, ui_webhooks_create,
    ui_webhooks_delete, ui_webhooks_deliveries, ui_webhooks_delivery, ui_webhooks_delivery_retry,
    ui_webhooks_get, ui_webhooks_list, ui_webhooks_ping, ui_webhooks_rotate_secret,
    ui_webhooks_update,
};
use crate::webhooks as texts;
use icons::{Play, Trash2, TriangleAlert};
use leptos::prelude::*;
use leptos_router::hooks::use_query_map;
use std::sync::Arc;

/// Stati del filtro del registro, nell'ordine in cui si mostrano.
const DELIVERY_STATUSES: [&str; 5] = ["pending", "delivered", "failed", "dropped", "cancelled"];

/// Avviso dell'esito dall'URL (`?esito=…`) della pagina del webhook.
pub fn webhook_notice(outcome: Option<String>) -> Option<&'static str> {
    notice(
        outcome,
        &[
            ("salvato", texts::SAVED),
            ("riattivato", texts::REACTIVATED),
            ("segreto", texts::SECRET_ROTATED),
        ],
    )
}

fn app_href(tenant: &str, app_id: &str) -> String {
    format!("/{tenant}/admin/applications/{app_id}")
}

fn webhook_href(tenant: &str, app_id: &str, webhook_id: &str) -> String {
    format!("/{tenant}/admin/applications/{app_id}/webhooks/{webhook_id}")
}

/// Pagina del registro con il filtro `status` (vuoto: tutti) e, se c'è,
/// il cursore `after`.
fn deliveries_href(base: &str, status: &str, after: Option<&str>) -> String {
    let mut parts = Vec::new();
    if !status.is_empty() {
        parts.push(format!("stato={status}"));
    }
    if let Some(after) = after {
        parts.push(format!(
            "dopo={}",
            crate::pages::manage::encode_query(after)
        ));
    }
    if parts.is_empty() {
        base.to_string()
    } else {
        format!("{base}?{}", parts.join("&"))
    }
}

fn status_badge(status: &str) -> AnyView {
    let (variant, class) = match status {
        "active" => (BadgeVariant::Secondary, ""),
        "suspended" => (BadgeVariant::Outline, "border-destructive text-destructive"),
        _ => (BadgeVariant::Outline, ""),
    };
    let label = texts::status_label(status);
    view! { <Badge variant=variant class=class>{label}</Badge> }.into_any()
}

fn delivery_badge(status: &str) -> AnyView {
    let (variant, class) = match status {
        "delivered" => (BadgeVariant::Secondary, ""),
        "failed" | "dropped" => (BadgeVariant::Outline, "border-destructive text-destructive"),
        "pending" => (
            BadgeVariant::Outline,
            "border-amber-500 text-amber-700 dark:text-amber-400",
        ),
        _ => (BadgeVariant::Outline, ""),
    };
    let label = texts::delivery_status_label(status);
    view! { <Badge variant=variant class=class>{label}</Badge> }.into_any()
}

// ------------------------------------------------------ tipi di evento ----

/// Una casella con la sua etichetta (`label for`) e la spiegazione.
#[component]
fn CheckRow(
    #[prop(into)] id: String,
    #[prop(into)] label: String,
    #[prop(optional, into)] description: String,
    #[prop(into)] checked: Signal<bool>,
    #[prop(into)] disabled: Signal<bool>,
    on_change: Callback<bool>,
) -> impl IntoView {
    view! {
        <div class="flex items-start gap-2 rounded-md px-2 py-1">
            <Checkbox
                attr:id=id.clone()
                aria_label=label.clone()
                checked=checked
                disabled=disabled
                on_checked_change=on_change
            />
            <div class="flex min-w-0 flex-col">
                <FieldLabel html_for=id class="font-mono">{label}</FieldLabel>
                {(!description.is_empty())
                    .then(|| view! { <FieldDescription class="text-xs">{description}</FieldDescription> })}
            </div>
        </div>
    }
    .into_any()
}

/// «Tutti gli eventi permessi» e una casella per ogni tipo del catalogo; i
/// tipi che l'applicazione non può avere sono spenti, con la spiegazione.
#[component]
fn EventsPicker(
    #[prop(into)] prefix: String,
    choices: Vec<EventChoice>,
    all: RwSignal<bool>,
    checked: RwSignal<Vec<String>>,
    read_only: bool,
    #[prop(into)] error: Signal<Option<ManageError>>,
) -> impl IntoView {
    let toggle = move |name: String, on: bool| {
        checked.update(|names| {
            names.retain(|chosen| *chosen != name);
            if on {
                names.push(name);
            }
        });
    };
    let list = choices
        .into_iter()
        .map(|choice| {
            let (name, allowed) = (choice.name.clone(), choice.allowed);
            let checked_name = choice.name.clone();
            let toggle_name = choice.name.clone();
            view! {
                <CheckRow
                    id=format!("{prefix}-event-{name}")
                    label=choice.name
                    description=choice.reason.unwrap_or_default()
                    checked=Signal::derive(move || {
                        allowed && (all.get() || checked.with(|names| names.contains(&checked_name)))
                    })
                    disabled=Signal::derive(move || read_only || all.get() || !allowed)
                    on_change=Callback::new(move |on| toggle(toggle_name.clone(), on))
                />
            }
        })
        .collect_view();
    view! {
        <div class="flex flex-col gap-1" data-name="EventsPicker">
            <span class="text-sm font-medium">{texts::FIELD_EVENTS}</span>
            <span class="text-xs text-muted-foreground">{texts::FIELD_EVENTS_HINT}</span>
            {move || {
                field_error(error.get(), "events").map(|message| view! { <FieldError>{message}</FieldError> })
            }}
            <CheckRow
                id=format!("{prefix}-event-all")
                label=texts::ALL_EVENTS
                description=texts::ALL_EVENTS_HINT
                checked=all
                disabled=read_only
                on_change=Callback::new(move |on| all.set(on))
            />
            <div class="flex flex-col rounded-md border p-1">{list}</div>
        </div>
    }
    .into_any()
}

/// I nomi da mandare al server per le caselle scelte (spec §8.3).
fn chosen_events(
    original: &[String],
    choices: &[EventChoice],
    all: bool,
    checked: &[String],
) -> Vec<String> {
    let types: Vec<String> = choices.iter().map(|choice| choice.name.clone()).collect();
    let allowed: Vec<String> = checked
        .iter()
        .filter(|name| {
            choices
                .iter()
                .any(|choice| choice.allowed && choice.name == **name)
        })
        .cloned()
        .collect();
    texts::events_to_send(original, &types, all, &allowed)
}

// -------------------------------------------------------------- segreto ----

/// Il segreto appena creato o ruotato, una volta sola, con la copia e
/// l'avviso; «Chiudi» ricarica `close_href`.
#[component]
fn SecretShown(
    created: CreatedSecretView,
    #[prop(into)] close_href: String,
    id: &'static str,
) -> impl IntoView {
    view! {
        <div class="flex flex-col gap-3" data-name="NewWebhookSecret">
            <WarningAlert attr:role="alert">
                <TriangleAlert />
                <AlertTitle>{texts::SECRET_COPY_NOW}</AlertTitle>
                <AlertDescription>{texts::SECRET_USAGE}</AlertDescription>
            </WarningAlert>
            <CopyField label=texts::SECRET_VALUE_LABEL id=id value=created.secret />
        </div>
        <DialogFooter>
            <Button attr:r#type="button" on:click=move |_| go(&close_href)>
                {texts::CLOSE}
            </Button>
        </DialogFooter>
    }
    .into_any()
}

// ------------------------------------------------- sezione dell'applicazione ----

/// Sezione «Webhook» della scheda dell'applicazione.
#[component]
pub fn WebhooksSection(tenant: String, app_id: String, app_name: String) -> impl IntoView {
    let data = {
        let (tenant, app_id) = (tenant.clone(), app_id.clone());
        OnceResource::new(ui_webhooks_list(tenant, app_id))
    };
    view! {
        <SectionCard title=texts::SECTION_TITLE description=texts::SECTION_DESCRIPTION>
            <Suspense fallback=Loading>
                {move || {
                    let (tenant, app_id, app_name) = (tenant.clone(), app_id.clone(), app_name.clone());
                    Suspend::new(async move {
                        match data.await {
                            Ok(view) => {
                                view! { <WebhooksBody view=view tenant=tenant app_id=app_id app_name=app_name /> }
                                    .into_any()
                            }
                            Err(error) => view! { <ErrorAlert error=error tenant=tenant /> }.into_any(),
                        }
                    })
                }}
            </Suspense>
        </SectionCard>
    }
    .into_any()
}

#[component]
fn WebhooksBody(
    view: WebhooksView,
    tenant: String,
    app_id: String,
    app_name: String,
) -> impl IntoView {
    let new_webhook = view.can_act.then(|| {
        view! {
            <div>
                <NewWebhookDialog
                    tenant=tenant.clone()
                    app_id=app_id.clone()
                    app_name=app_name
                    choices=view.choices.clone()
                />
            </div>
        }
    });
    let content = if view.webhooks.is_empty() {
        view! {
            <Empty>
                <EmptyHeader>
                    <EmptyTitle>{texts::NO_WEBHOOKS}</EmptyTitle>
                    <EmptyDescription>{texts::NO_WEBHOOKS_HINT}</EmptyDescription>
                </EmptyHeader>
            </Empty>
        }
        .into_any()
    } else {
        webhooks_grid(view.webhooks, tenant, app_id)
    };
    view! {
        <div class="flex flex-col gap-3" data-name="WebhooksSection">
            {new_webhook}
            {content}
        </div>
    }
    .into_any()
}

/// I webhook dell'applicazione: indirizzo, eventi, stato, ultima consegna e
/// il collegamento «Dettaglio».
fn webhooks_grid(rows: Vec<WebhookRow>, tenant: String, app_id: String) -> AnyView {
    let columns = vec![
        GridColumn::new("url", texts::COL_URL, 280).primary().grow(),
        GridColumn::new("events", texts::COL_EVENTS, 230),
        GridColumn::new("status", texts::COL_STATUS, 110),
        GridColumn::new("last", texts::COL_LAST_DELIVERY, 260).class("tabular-nums"),
    ];
    let cell = Arc::new(|row: &WebhookRow, column: &'static str| match column {
        "url" => {
            let title = row.url_display.clone();
            view! { <span class="truncate font-mono text-xs" title=title>{row.url_display.clone()}</span> }
                .into_any()
        }
        "events" => {
            let groups = row
                .groups
                .clone()
                .into_iter()
                .map(|group| view! { <Badge variant=BadgeVariant::Outline>{group}</Badge> })
                .collect_view();
            view! {
                <span class="flex flex-wrap items-center gap-1">
                    <span>{texts::events_summary(row.events_count)}</span>
                    {groups}
                </span>
            }
            .into_any()
        }
        "status" => status_badge(&row.status),
        _ => {
            let outcome = row
                .last_delivery_ok
                .map(|ok| delivery_badge(if ok { "delivered" } else { "failed" }));
            view! {
                <span class="flex flex-wrap items-center gap-2">
                    {when(row.last_delivery_at, texts::NEVER)}
                    {outcome}
                </span>
            }
            .into_any()
        }
    });
    let href_tenant = tenant.clone();
    let href_app = app_id.clone();
    let row_href =
        Arc::new(move |row: &WebhookRow| Some(webhook_href(&href_tenant, &href_app, &row.id)));
    let actions = Arc::new(move |row: &WebhookRow| {
        view! {
            <a
                href=webhook_href(&tenant, &app_id, &row.id)
                rel="external"
                class=link_button_class(ButtonVariant::Outline)
            >
                {texts::OPEN}
            </a>
        }
        .into_any()
    });
    view! {
        <ListGrid
            label=texts::SECTION_TITLE
            columns=columns
            rows=Signal::stored(rows)
            row_key=Arc::new(|row: &WebhookRow| row.id.clone())
            cell=cell
            row_href=row_href
            actions=actions
            actions_width=120
            empty=|| texts::NO_WEBHOOKS
            unbounded=true
        />
    }
    .into_any()
}

/// «Nuovo webhook»: indirizzo, descrizione e tipi di evento; poi il segreto
/// mostrato una volta.
#[component]
fn NewWebhookDialog(
    tenant: String,
    app_id: String,
    app_name: String,
    choices: Vec<EventChoice>,
) -> impl IntoView {
    let hydrated = use_hydrated();
    let url = RwSignal::new(String::new());
    let description = RwSignal::new(String::new());
    let all = RwSignal::new(true);
    let checked = RwSignal::new(Vec::<String>::new());
    let known = StoredValue::new(choices.clone());
    let create = {
        let (tenant, app_id) = (tenant.clone(), app_id.clone());
        Action::new(move |_: &()| {
            let (tenant, app_id) = (tenant.clone(), app_id.clone());
            let (url, description) = (url.get_untracked(), description.get_untracked());
            let events = known.with_value(|choices| {
                chosen_events(&[], choices, all.get_untracked(), &checked.get_untracked())
            });
            async move {
                ui_webhooks_create(
                    tenant,
                    app_id,
                    url,
                    description,
                    crate::server::events_field(&events),
                )
                .await
            }
        })
    };
    let pending = create.pending();
    let error = Signal::derive(move || create.value().get().and_then(Result::err));
    let created = move || create.value().get().and_then(Result::ok);
    let close_href = app_href(&tenant, &app_id);
    let anchor = NodeRef::<leptos::html::Div>::new();
    reload_when_closed(
        anchor,
        Signal::derive(move || matches!(create.value().get(), Some(Ok(_)))),
        close_href.clone(),
    );
    let fields = ["url", "description", "events"];
    let title = format!("{} — {app_name}", texts::NEW_WEBHOOK);
    view! {
        <Dialog>
            <DialogTrigger
                variant=ButtonVariant::Default
                size=ButtonSize::Sm
                attr:data-webhook-action="new"
            >
                {texts::NEW_WEBHOOK}
            </DialogTrigger>
            <DialogContent class="max-w-2xl overflow-y-auto">
                <DialogBody>
                    <div class="flex flex-col gap-4" data-name="NewWebhookDialog" node_ref=anchor>
                        <DialogHeader class="pr-6">
                            <DialogTitle>
                                {move || if created().is_some() { texts::SECRET_SHOWN_TITLE.to_string() } else { title.clone() }}
                            </DialogTitle>
                            <DialogDescription>{texts::SECTION_DESCRIPTION}</DialogDescription>
                        </DialogHeader>
                        {move || {
                            match created() {
                                Some(created) => {
                                    view! { <SecretShown created=created close_href=close_href.clone() id="new-webhook-secret" /> }
                                        .into_any()
                                }
                                None => {
                                    let tenant = tenant.clone();
                                    let choices = choices.clone();
                                    view! {
                                        {move || {
                                            general_error(error.get(), &fields)
                                                .map(|error| view! { <ErrorAlert error=error tenant=tenant.clone() /> })
                                        }}
                                        <TextInput
                                            id="webhook-new-url"
                                            field="url"
                                            label=texts::FIELD_URL
                                            hint=texts::FIELD_URL_HINT
                                            value=url
                                            error=error
                                        />
                                        <TextInput
                                            id="webhook-new-description"
                                            field="description"
                                            label=texts::FIELD_DESCRIPTION
                                            hint=texts::FIELD_DESCRIPTION_HINT
                                            value=description
                                            error=error
                                        />
                                        <EventsPicker
                                            prefix="webhook-new"
                                            choices=choices
                                            all=all
                                            checked=checked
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
                                                {texts::CREATE_WEBHOOK}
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

// ------------------------------------------------- pagina del webhook ----

/// Pagina di un webhook.
#[component]
pub fn WebhookDetailPage() -> impl IntoView {
    let tenant = path_param("tenant");
    let app_id = path_param("id");
    let webhook_id = path_param("webhook_id");
    let query = use_query_map().read_untracked();
    let notice = webhook_notice(query.get("esito"));
    let status = query
        .get("stato")
        .filter(|status| DELIVERY_STATUSES.contains(&status.as_str()))
        .unwrap_or_default();
    let after = query.get("dopo").unwrap_or_default();
    let detail = {
        let (tenant, app_id, webhook_id) = (tenant.clone(), app_id.clone(), webhook_id.clone());
        OnceResource::new(ui_webhooks_get(tenant, app_id, webhook_id))
    };
    let deliveries = {
        let (tenant, app_id, webhook_id) = (tenant.clone(), app_id.clone(), webhook_id);
        let status = status.clone();
        OnceResource::new(ui_webhooks_deliveries(
            tenant, app_id, webhook_id, status, after,
        ))
    };
    view! {
        <TenantShell>
            <div class="flex w-full min-w-0 flex-col gap-3">
                <Suspense fallback=Loading>
                    {move || {
                        let (tenant, app_id, status) = (tenant.clone(), app_id.clone(), status.clone());
                        Suspend::new(async move {
                            let detail = detail.await;
                            let deliveries = deliveries.await;
                            match detail {
                                Ok(detail) => {
                                    view! {
                                        <WebhookBody
                                            detail=detail
                                            deliveries=deliveries
                                            tenant=tenant
                                            app_id=app_id
                                            status=status
                                            notice=notice
                                        />
                                    }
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
fn WebhookBody(
    detail: WebhookDetail,
    deliveries: Result<DeliveriesPage, ManageError>,
    tenant: String,
    app_id: String,
    status: String,
    notice: Option<&'static str>,
) -> impl IntoView {
    let can_act = detail.can_act;
    let webhook_id = detail.row.id.clone();
    let back = view! {
        <a
            href=app_href(&tenant, &app_id)
            rel="external"
            class=link_button_class(ButtonVariant::Outline)
        >
            {texts::BACK}
        </a>
    };
    let actions = view! {
        <div class="flex flex-wrap items-center gap-2">
            {back}
            {can_act
                .then(|| {
                    view! {
                        <PingButton tenant=tenant.clone() app_id=app_id.clone() webhook_id=webhook_id.clone() />
                        <DeleteWebhookDialog tenant=tenant.clone() app_id=app_id.clone() webhook_id=webhook_id.clone() />
                    }
                })}
        </div>
    }
    .into_any();
    let note = (!can_act).then_some(crate::applications::ABOVE_OWN);
    let secret = view! {
        <SecretCard detail=detail.clone() tenant=tenant.clone() app_id=app_id.clone() />
    };
    let settings = view! { <SettingsForm detail=detail.clone() tenant=tenant.clone() app_id=app_id.clone() /> };
    let registry = match deliveries {
        Ok(page) => view! {
            <DeliveriesCard
                page=page
                tenant=tenant
                app_id=app_id
                webhook_id=webhook_id
                status=status
                can_act=can_act
            />
        }
        .into_any(),
        Err(error) => view! { <ErrorAlert error=error tenant=tenant /> }.into_any(),
    };
    view! {
        <PageHeader title=detail.row.url_display description=texts::DETAIL_DESCRIPTION actions=Some(actions) />
        {notice.map(|message| view! { <SuccessNotice message=message /> })}
        {note.map(|message| view! { <InfoNotice message=message /> })}
        <NoScriptNotice />
        <SectionCard title=texts::SETTINGS_TITLE>{settings}</SectionCard>
        <SectionCard title=texts::SECRET_TITLE description=texts::SECRET_DESCRIPTION>{secret}</SectionCard>
        <SectionCard title=texts::DELIVERIES_TITLE description=texts::DELIVERIES_DESCRIPTION>
            {registry}
        </SectionCard>
    }
    .into_any()
}

/// «Prova»: un tentativo sincrono, con l'esito in un toast.
#[component]
fn PingButton(tenant: String, app_id: String, webhook_id: String) -> impl IntoView {
    let hydrated = use_hydrated();
    let ping = {
        let tenant = tenant.clone();
        Action::new(move |_: &()| {
            ui_webhooks_ping(tenant.clone(), app_id.clone(), webhook_id.clone())
        })
    };
    let pending = ping.pending();
    view! {
        <Button
            variant=ButtonVariant::Outline
            size=ButtonSize::Sm
            attr:r#type="button"
            attr:data-webhook-action="ping"
            attr:disabled=move || !hydrated.get() || pending.get()
            on:click=move |_| {
                ping.dispatch(());
            }
        >
            <Play />
            {texts::PING}
        </Button>
        {move || {
            ping.value()
                .get()
                .map(|result| match result {
                    Ok(detail) => {
                        let outcome = texts::attempt_outcome(
                            detail.row.last_status_code,
                            detail.row.last_error.as_deref(),
                        );
                        view! { <Toast message=texts::ping_message(&detail.row.status, &outcome) /> }
                            .into_any()
                    }
                    Err(error) => view! { <ErrorAlert error=error tenant=tenant.clone() /> }.into_any(),
                })
        }}
    }
    .into_any()
}

/// «Elimina» il webhook, con conferma.
#[component]
fn DeleteWebhookDialog(tenant: String, app_id: String, webhook_id: String) -> impl IntoView {
    let delete = {
        let (tenant, app_id) = (tenant.clone(), app_id.clone());
        Action::new(move |_: &()| {
            ui_webhooks_delete(tenant.clone(), app_id.clone(), webhook_id.clone())
        })
    };
    let done_href = format!("{}?esito=webhook_eliminato", app_href(&tenant, &app_id));
    view! {
        <ConfirmActionDialog
            title=format!("{} il webhook?", texts::DELETE)
            description=Some(texts::DELETE_DESCRIPTION)
            action=delete
            done_href=done_href
            tenant=tenant
            confirm=texts::DELETE
        >
            <AlertDialogTrigger
                variant=ButtonVariant::Destructive
                size=ButtonSize::Sm
                attr:data-webhook-action="delete"
            >
                <Trash2 />
                {texts::DELETE}
            </AlertDialogTrigger>
        </ConfirmActionDialog>
    }
    .into_any()
}

/// Indirizzo, descrizione, tipi di evento e interruttore «Acceso», con
/// «Salva»; se il webhook è sospeso l'avviso con «Riattiva».
#[component]
fn SettingsForm(detail: WebhookDetail, tenant: String, app_id: String) -> impl IntoView {
    let hydrated = use_hydrated();
    let read_only = !detail.can_act;
    let webhook_id = detail.row.id.clone();
    let url = RwSignal::new(detail.url.clone());
    let description = RwSignal::new(detail.description.clone().unwrap_or_default());
    let enabled = RwSignal::new(detail.enabled);
    let was_enabled = detail.enabled;
    let types: Vec<String> = detail
        .choices
        .iter()
        .map(|choice| choice.name.clone())
        .collect();
    let (initial_all, initial_checked) = texts::checked_events(&detail.events, &types);
    let all = RwSignal::new(initial_all);
    let checked = RwSignal::new(initial_checked);
    let known = StoredValue::new(detail.choices.clone());
    let original = StoredValue::new(detail.events.clone());
    let save = {
        let (tenant, app_id, webhook_id) = (tenant.clone(), app_id.clone(), webhook_id.clone());
        Action::new(move |_: &()| {
            let (tenant, app_id, webhook_id) = (tenant.clone(), app_id.clone(), webhook_id.clone());
            let (url, description) = (url.get_untracked(), description.get_untracked());
            let events = original.with_value(|original| {
                known.with_value(|choices| {
                    chosen_events(
                        original,
                        choices,
                        all.get_untracked(),
                        &checked.get_untracked(),
                    )
                })
            });
            // L'interruttore parte solo se è cambiato (P13).
            let now = enabled.get_untracked();
            let flag = crate::server::enabled_field((now != was_enabled).then_some(now));
            async move {
                ui_webhooks_update(
                    tenant,
                    app_id,
                    webhook_id,
                    url,
                    description,
                    crate::server::events_field(&events),
                    flag,
                )
                .await
            }
        })
    };
    let pending = save.pending();
    let error = Signal::derive(move || save.value().get().and_then(Result::err));
    let done_base = webhook_href(&tenant, &app_id, &webhook_id);
    {
        let done = format!("{done_base}?esito=salvato");
        Effect::new(move |_| {
            if let Some(Ok(_)) = save.value().get() {
                go(&done);
            }
        });
    }
    let prefix = format!("webhook-{webhook_id}");
    let switch_id = format!("{prefix}-enabled");
    let switch = if read_only {
        view! {
            <Switch
                id=switch_id.clone()
                checked=detail.enabled
                aria_label=texts::FIELD_ENABLED
                attr:disabled=true
            />
        }
        .into_any()
    } else {
        view! {
            <Switch
                id=switch_id.clone()
                checked=detail.enabled
                aria_label=texts::FIELD_ENABLED
                on:click=move |_| enabled.update(|on| *on = !*on)
            />
        }
        .into_any()
    };
    let suspended = (detail.row.status == "suspended").then(|| {
        view! {
            <ReactivateAlert
                tenant=tenant.clone()
                app_id=app_id.clone()
                webhook_id=webhook_id.clone()
                url=detail.url.clone()
                description=detail.description.clone().unwrap_or_default()
                events=detail.events.clone()
                can_act=detail.can_act
            />
        }
    });
    let fields = ["url", "description", "events", "enabled"];
    let error_tenant = tenant;
    let footer = (!read_only).then(|| {
        view! {
            <div class="flex justify-end">
                <Button
                    attr:r#type="button"
                    attr:data-webhook-action="save"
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
    view! {
        <div class="flex flex-col gap-4" data-name="WebhookSettings">
            {suspended}
            {move || {
                general_error(error.get(), &fields)
                    .map(|error| view! { <ErrorAlert error=error tenant=error_tenant.clone() /> })
            }}
            <TextInput
                id=format!("{prefix}-url")
                field="url"
                label=texts::FIELD_URL
                hint=texts::FIELD_URL_HINT
                read_only=read_only
                value=url
                error=error
            />
            <TextInput
                id=format!("{prefix}-description")
                field="description"
                label=texts::FIELD_DESCRIPTION
                hint=texts::FIELD_DESCRIPTION_HINT
                read_only=read_only
                value=description
                error=error
            />
            <Field class="gap-2">
                <div class="flex items-center gap-3">
                    {switch} <FieldLabel html_for=switch_id>{texts::FIELD_ENABLED}</FieldLabel>
                    {status_badge(&detail.row.status)}
                </div>
                <FieldDescription class="text-xs">{texts::FIELD_ENABLED_HINT}</FieldDescription>
            </Field>
            <EventsPicker
                prefix=prefix
                choices=detail.choices
                all=all
                checked=checked
                read_only=read_only
                error=error
            />
            {footer}
        </div>
    }
    .into_any()
}

/// Avviso del webhook sospeso, con «Riattiva» (se chi guarda può agire).
#[component]
fn ReactivateAlert(
    tenant: String,
    app_id: String,
    webhook_id: String,
    url: String,
    description: String,
    events: Vec<String>,
    can_act: bool,
) -> impl IntoView {
    let hydrated = use_hydrated();
    let reactivate = {
        let (tenant, app_id, webhook_id) = (tenant.clone(), app_id.clone(), webhook_id.clone());
        Action::new(move |_: &()| {
            let (tenant, app_id, webhook_id) = (tenant.clone(), app_id.clone(), webhook_id.clone());
            let (url, description) = (url.clone(), description.clone());
            let events = crate::server::events_field(&events);
            // «Riattiva» è il gesto esplicito: `enabled: true` toglie la
            // sospensione (spec §8.4).
            async move {
                ui_webhooks_update(
                    tenant,
                    app_id,
                    webhook_id,
                    url,
                    description,
                    events,
                    "true".to_string(),
                )
                .await
            }
        })
    };
    let pending = reactivate.pending();
    let error = Signal::derive(move || reactivate.value().get().and_then(Result::err));
    let done = format!(
        "{}?esito=riattivato",
        webhook_href(&tenant, &app_id, &webhook_id)
    );
    Effect::new(move |_| {
        if let Some(Ok(_)) = reactivate.value().get() {
            go(&done);
        }
    });
    view! {
        <DestructiveAlert attr:role="alert" attr:data-name="WebhookSuspended">
            <TriangleAlert />
            <AlertTitle>{texts::SUSPENDED_TITLE}</AlertTitle>
            <AlertDescription>
                <span class="flex flex-col gap-2">
                    <span>{texts::SUSPENDED_DESCRIPTION}</span>
                    <ActionError error=error tenant=tenant.clone() />
                    {can_act
                        .then(|| {
                            view! {
                                <span>
                                    <Button
                                        variant=ButtonVariant::Outline
                                        size=ButtonSize::Sm
                                        attr:r#type="button"
                                        attr:data-webhook-action="reactivate"
                                        attr:disabled=move || !hydrated.get() || pending.get()
                                        on:click=move |_| {
                                            reactivate.dispatch(());
                                        }
                                    >
                                        {texts::REACTIVATE}
                                    </Button>
                                </span>
                            }
                        })}
                </span>
            </AlertDescription>
        </DestructiveAlert>
    }
    .into_any()
}

// ------------------------------------------------------------- segreto ----

/// «Segreto»: la rotazione e, se il segreto precedente vale ancora, fino a
/// quando.
#[component]
fn SecretCard(detail: WebhookDetail, tenant: String, app_id: String) -> impl IntoView {
    let previous = detail.previous_secret_expires_at.map(|unix| {
        view! {
            <p class="text-sm text-muted-foreground" data-name="PreviousSecret">
                {format!("Il segreto precedente vale ancora fino al {}.", format_restart(unix))}
            </p>
        }
    });
    let rotate = detail.can_act.then(|| {
        view! {
            <div>
                <RotateSecretDialog tenant=tenant app_id=app_id webhook_id=detail.row.id.clone() />
            </div>
        }
    });
    view! {
        <div class="flex flex-col gap-3">
            <p class="text-sm text-muted-foreground">{texts::SECRET_VALUE_HIDDEN}</p>
            {previous}
            {rotate}
        </div>
    }
    .into_any()
}

/// «Ruota il segreto»: conferma con «Mantieni il segreto precedente per 24
/// ore»; poi il segreto nuovo, mostrato una volta.
#[component]
fn RotateSecretDialog(tenant: String, app_id: String, webhook_id: String) -> impl IntoView {
    let hydrated = use_hydrated();
    let keep = RwSignal::new(true);
    let rotate = {
        let (tenant, app_id, webhook_id) = (tenant.clone(), app_id.clone(), webhook_id.clone());
        Action::new(move |_: &()| {
            let (tenant, app_id, webhook_id) = (tenant.clone(), app_id.clone(), webhook_id.clone());
            let keep = keep.get_untracked();
            async move { ui_webhooks_rotate_secret(tenant, app_id, webhook_id, keep).await }
        })
    };
    let pending = rotate.pending();
    let error = Signal::derive(move || rotate.value().get().and_then(Result::err));
    let rotated = move || rotate.value().get().and_then(Result::ok);
    let close_href = format!(
        "{}?esito=segreto",
        webhook_href(&tenant, &app_id, &webhook_id)
    );
    let anchor = NodeRef::<leptos::html::Div>::new();
    reload_when_closed(
        anchor,
        Signal::derive(move || matches!(rotate.value().get(), Some(Ok(_)))),
        close_href.clone(),
    );
    view! {
        <AlertDialog>
            <AlertDialogTrigger
                variant=ButtonVariant::Outline
                size=ButtonSize::Sm
                attr:data-webhook-action="rotate"
            >
                {texts::ROTATE}
            </AlertDialogTrigger>
            <AlertDialogContent class="max-w-lg">
                <AlertDialogBody>
                    <div class="flex flex-col gap-4" data-name="RotateSecretDialog" node_ref=anchor>
                        {move || match rotated() {
                            Some(created) => {
                                view! {
                                    <AlertDialogHeader>
                                        <AlertDialogTitle>{texts::SECRET_SHOWN_TITLE}</AlertDialogTitle>
                                    </AlertDialogHeader>
                                    <SecretShown created=created close_href=close_href.clone() id="rotated-webhook-secret" />
                                }
                                    .into_any()
                            }
                            None => {
                                let tenant = tenant.clone();
                                view! {
                                    <AlertDialogHeader>
                                        <AlertDialogTitle>{format!("{}?", texts::ROTATE)}</AlertDialogTitle>
                                        <AlertDialogDescription>{texts::ROTATE_DESCRIPTION}</AlertDialogDescription>
                                    </AlertDialogHeader>
                                    <CheckRow
                                        id="webhook-keep-previous"
                                        label=texts::KEEP_PREVIOUS
                                        description=texts::KEEP_PREVIOUS_HINT
                                        checked=keep
                                        disabled=false
                                        on_change=Callback::new(move |on| keep.set(on))
                                    />
                                    <ActionError error=error tenant=tenant />
                                    <AlertDialogFooter>
                                        <AlertDialogClose>{texts::CANCEL}</AlertDialogClose>
                                        <Button
                                            attr:r#type="button"
                                            attr:disabled=move || !hydrated.get() || pending.get()
                                            on:click=move |_| {
                                                rotate.dispatch(());
                                            }
                                        >
                                            {texts::ROTATE}
                                        </Button>
                                    </AlertDialogFooter>
                                }
                                    .into_any()
                            }
                        }}
                    </div>
                </AlertDialogBody>
            </AlertDialogContent>
        </AlertDialog>
    }
    .into_any()
}

// ------------------------------------------------------------ consegne ----

/// Il registro: filtro dello stato, griglia, «Carica altre» e il pannello
/// laterale con il dettaglio di una consegna.
#[component]
fn DeliveriesCard(
    page: DeliveriesPage,
    tenant: String,
    app_id: String,
    webhook_id: String,
    status: String,
    can_act: bool,
) -> impl IntoView {
    let base = webhook_href(&tenant, &app_id, &webhook_id);
    // Il filtro ricarica la pagina con lo stato scelto.
    let filter = RwSignal::new(status.clone());
    {
        let base = base.clone();
        Effect::new(move |previous: Option<String>| {
            let now = filter.get();
            if previous.is_some_and(|previous| previous != now) {
                go(&deliveries_href(&base, &now, None));
            }
            now
        });
    }
    let options: Vec<(String, String)> =
        std::iter::once((String::new(), texts::FILTER_ALL.to_string()))
            .chain(DELIVERY_STATUSES.iter().map(|status| {
                (
                    status.to_string(),
                    texts::delivery_status_label(status).to_string(),
                )
            }))
            .collect();
    let more = page.next_after.clone().map(|cursor| {
        let href = deliveries_href(&base, &status, Some(&cursor));
        view! {
            <div>
                <a href=href rel="external" class=link_button_class(ButtonVariant::Outline)>
                    {texts::LOAD_MORE}
                </a>
            </div>
        }
    });
    let holder = NodeRef::<leptos::html::Div>::new();
    let open = {
        let (tenant, app_id, webhook_id) = (tenant.clone(), app_id.clone(), webhook_id.clone());
        Action::new(move |id: &String| {
            ui_webhooks_delivery(
                tenant.clone(),
                app_id.clone(),
                webhook_id.clone(),
                id.clone(),
            )
        })
    };
    let retry = {
        let (tenant, app_id, webhook_id) = (tenant.clone(), app_id, webhook_id);
        Action::new(move |id: &String| {
            ui_webhooks_delivery_retry(
                tenant.clone(),
                app_id.clone(),
                webhook_id.clone(),
                id.clone(),
            )
        })
    };
    let detail = RwSignal::new(None::<Result<DeliveryDetailView, ManageError>>);
    Effect::new(move |_| {
        if let Some(result) = open.value().get() {
            detail.set(Some(result));
        }
    });
    Effect::new(move |_| {
        if let Some(result) = retry.value().get() {
            detail.set(Some(result));
        }
    });
    // Un pulsante nascosto apre il pannello (lo script del `Sheet` sta nella
    // pagina del server): il clic su una riga lo preme.
    let show = Callback::new(move |id: String| {
        detail.set(None);
        open.dispatch(id);
        use wasm_bindgen::JsCast;
        if let Some(trigger) = holder
            .get_untracked()
            .and_then(|holder| holder.query_selector("[data-sheet-trigger]").ok().flatten())
            .and_then(|trigger| trigger.dyn_into::<web_sys::HtmlElement>().ok())
        {
            trigger.click();
        }
    });
    let columns = vec![
        GridColumn::new("date", texts::COL_DATE, 200).class("tabular-nums"),
        GridColumn::new("event", texts::COL_EVENT, 200)
            .primary()
            .grow(),
        GridColumn::new("status", texts::COL_STATUS, 120),
        GridColumn::new("attempts", texts::COL_ATTEMPTS, 100).class("tabular-nums"),
        GridColumn::new("outcome", texts::COL_OUTCOME, 220),
    ];
    let cell = Arc::new(|row: &DeliveryRow, column: &'static str| match column {
        "date" => format_restart(row.created_at).into_any(),
        "event" => {
            let ping = (row.kind == "ping")
                .then(|| view! { <Badge variant=BadgeVariant::Outline>{texts::PING}</Badge> });
            view! {
                <span class="flex items-center gap-2">
                    <span class="font-mono text-xs">{row.event_type.clone()}</span>
                    {ping}
                </span>
            }
            .into_any()
        }
        "status" => delivery_badge(&row.status),
        "attempts" => row.attempts_count.to_string().into_any(),
        _ => texts::attempt_outcome(row.last_status_code, row.last_error.as_deref()).into_any(),
    });
    let actions = Arc::new(move |row: &DeliveryRow| {
        let id = row.id.clone();
        view! {
            <Button
                variant=ButtonVariant::Outline
                size=ButtonSize::Sm
                attr:r#type="button"
                attr:data-delivery-action="show"
                on:click=move |_| show.run(id.clone())
            >
                {texts::SHOW_DELIVERY}
            </Button>
        }
        .into_any()
    });
    let content = if page.items.is_empty() {
        view! {
            <Empty>
                <EmptyHeader>
                    <EmptyTitle>{texts::NO_DELIVERIES}</EmptyTitle>
                    <EmptyDescription>{texts::NO_DELIVERIES_HINT}</EmptyDescription>
                </EmptyHeader>
            </Empty>
        }
        .into_any()
    } else {
        view! {
            <ListGrid
                label=texts::DELIVERIES_TITLE
                columns=columns
                rows=Signal::stored(page.items)
                row_key=Arc::new(|row: &DeliveryRow| row.id.clone())
                cell=cell
                row_href=Arc::new(|_: &DeliveryRow| None)
                actions=actions
                actions_width=120
                empty=|| texts::NO_DELIVERIES
                unbounded=true
            />
        }
        .into_any()
    };
    let retry_pending = retry.pending();
    let retried = Signal::derive(move || matches!(retry.value().get(), Some(Ok(_))));
    view! {
        <div class="flex flex-col gap-3" data-name="Deliveries">
            <div class="max-w-xs">
                <SelectField name="delivery-status" label=texts::FILTER_STATUS options=options selected=status bind=filter />
            </div>
            {content}
            {more}
        </div>
        <div node_ref=holder data-name="DeliverySheet">
            <Sheet>
                <SheetTrigger class="hidden" attr:tabindex="-1" attr:aria-hidden="true">
                    ""
                </SheetTrigger>
                <SheetContent class="w-full sm:w-[36rem] sm:max-w-full">
                    <SheetBody>
                        <SheetHeader class="p-0 pr-8">
                            <SheetTitle class="text-xl">{texts::DELIVERY_TITLE}</SheetTitle>
                            <SheetDescription>{texts::ATTEMPTS_TITLE}</SheetDescription>
                        </SheetHeader>
                        {move || {
                            retried
                                .get()
                                .then(|| view! { <Toast message=texts::RETRY_QUEUED /> })
                        }}
                        {
                            let tenant = tenant.clone();
                            move || match detail.get() {
                                None => view! { <Loading /> }.into_any(),
                                Some(Err(error)) => {
                                    view! { <ErrorAlert error=error tenant=tenant.clone() /> }.into_any()
                                }
                                Some(Ok(detail)) => {
                                    view! { <DeliveryDetailBody detail=detail can_act=can_act retry=retry pending=retry_pending /> }
                                        .into_any()
                                }
                            }
                        }
                    </SheetBody>
                </SheetContent>
            </Sheet>
        </div>
    }
    .into_any()
}

/// Dettaglio di una consegna: stato, tentativi, corpo (o l'avviso che è
/// nascosto) e «Ritenta».
#[component]
fn DeliveryDetailBody(
    detail: DeliveryDetailView,
    can_act: bool,
    retry: Action<String, Result<DeliveryDetailView, ManageError>>,
    #[prop(into)] pending: Signal<bool>,
) -> impl IntoView {
    let hydrated = use_hydrated();
    let id = detail.row.id.clone();
    let closure = detail.error.clone().map(|error| {
        view! {
            <p class="text-sm text-muted-foreground" data-name="DeliveryClosure">
                {texts::closure_label(&error)}
            </p>
        }
    });
    let attempts = if detail.attempts.is_empty() {
        view! { <p class="text-sm text-muted-foreground">{texts::NO_ATTEMPTS}</p> }.into_any()
    } else {
        let rows = detail
            .attempts
            .clone()
            .into_iter()
            .map(|attempt| {
                let outcome = texts::attempt_outcome(attempt.status_code, attempt.error.as_deref());
                view! {
                    <TableRow>
                        <TableCell class="tabular-nums">{format_restart(attempt.at)}</TableCell>
                        <TableCell class="tabular-nums">{format!("{} ms", attempt.duration_ms)}</TableCell>
                        <TableCell>{outcome}</TableCell>
                    </TableRow>
                }
            })
            .collect_view();
        view! {
            <TableWrapper>
                <Table>
                    <TableHeader>
                        <TableRow>
                            <TableHead>{texts::COL_AT}</TableHead>
                            <TableHead>{texts::COL_DURATION}</TableHead>
                            <TableHead>{texts::COL_RESULT}</TableHead>
                        </TableRow>
                    </TableHeader>
                    <TableBody>{rows}</TableBody>
                </Table>
            </TableWrapper>
        }
        .into_any()
    };
    let payload = match detail.payload {
        Some(payload) => view! {
            <pre
                id="delivery-payload"
                data-name="DeliveryPayload"
                class="max-h-96 overflow-auto rounded-md border bg-muted/40 p-3 font-mono text-xs leading-relaxed whitespace-pre"
            >
                {payload}
            </pre>
        }
        .into_any(),
        None if detail.payload_hidden => view! {
            <Alert attr:role="status" attr:data-name="PayloadHidden">
                <AlertDescription>{texts::PAYLOAD_HIDDEN}</AlertDescription>
            </Alert>
        }
        .into_any(),
        None => ().into_any(),
    };
    let retry_button = (can_act && detail.can_retry).then(|| {
        view! {
            <div>
                <Button
                    attr:r#type="button"
                    attr:data-delivery-action="retry"
                    attr:disabled=move || !hydrated.get() || pending.get()
                    on:click=move |_| {
                        retry.dispatch(id.clone());
                    }
                >
                    {texts::RETRY}
                </Button>
            </div>
        }
    });
    view! {
        <div class="flex flex-col gap-3" data-name="DeliveryDetail">
            <div class="flex flex-wrap items-center gap-2">
                {delivery_badge(&detail.row.status)}
                <span class="font-mono text-xs">{detail.row.event_type.clone()}</span>
                <span class="text-xs text-muted-foreground tabular-nums">
                    {format_restart(detail.row.created_at)}
                </span>
            </div>
            {closure} {retry_button}
            <h3 class="text-sm font-medium">{texts::ATTEMPTS_TITLE}</h3>
            {attempts}
            <h3 class="text-sm font-medium">{texts::PAYLOAD_TITLE}</h3>
            {payload}
        </div>
    }
    .into_any()
}

// ------------------------------------------- reti della piattaforma ----

/// Card «Reti interne raggiungibili dai webhook» della sicurezza della
/// piattaforma.
#[component]
pub fn WebhookNetworksSection() -> impl IntoView {
    let networks = OnceResource::new(ui_security_webhook_networks());
    let tenants = OnceResource::new(ui_platform_tenants_list());
    view! {
        <SectionCard title=texts::NETWORKS_TITLE description=texts::NETWORKS_DESCRIPTION>
            <Suspense fallback=Loading>
                {move || {
                    Suspend::new(async move {
                        let networks = networks.await;
                        let tenants = tenants.await;
                        match (networks, tenants) {
                            (Ok(networks), Ok(tenants)) => {
                                view! { <NetworksBody rows=networks tenants=tenants /> }.into_any()
                            }
                            (Err(error), _) | (_, Err(error)) => {
                                view! { <ErrorAlert error=error tenant="platform" /> }.into_any()
                            }
                        }
                    })
                }}
            </Suspense>
        </SectionCard>
    }
    .into_any()
}

/// Dove si va dopo il salvataggio delle reti.
fn networks_done_href() -> String {
    crate::pages::security::done_path("reti", "reti_webhook")
}

/// Azione che salva l'elenco intero e, riuscita, ricarica la pagina.
fn save_networks_action()
-> Action<Vec<WebhookNetworkRow>, Result<Vec<WebhookNetworkRow>, ManageError>> {
    let save = Action::new(move |rows: &Vec<WebhookNetworkRow>| {
        ui_security_webhook_networks_set(texts::networks_field(rows))
    });
    Effect::new(move |_| {
        if let Some(Ok(_)) = save.value().get() {
            go(&networks_done_href());
        }
    });
    save
}

#[component]
fn NetworksBody(rows: Vec<WebhookNetworkRow>, tenants: Vec<PlatformTenantRow>) -> impl IntoView {
    let columns = vec![
        GridColumn::new("network", texts::COL_NETWORK, 220)
            .primary()
            .class("font-mono"),
        GridColumn::new("tenants", texts::COL_TENANTS, 320).grow(),
    ];
    let cell = Arc::new(
        |row: &WebhookNetworkRow, column: &'static str| match column {
            "network" => row.network.clone().into_any(),
            _ => texts::tenants_label(&row.tenants).into_any(),
        },
    );
    let all_rows = StoredValue::new(rows.clone());
    let actions = Arc::new(move |row: &WebhookNetworkRow| {
        view! { <RemoveNetworkDialog row=row.clone() all=all_rows /> }.into_any()
    });
    let content = if rows.is_empty() {
        view! {
            <Empty>
                <EmptyHeader>
                    <EmptyTitle>{texts::NO_NETWORKS}</EmptyTitle>
                    <EmptyDescription>{texts::NO_NETWORKS_HINT}</EmptyDescription>
                </EmptyHeader>
            </Empty>
        }
        .into_any()
    } else {
        view! {
            <ListGrid
                label=texts::NETWORKS_TITLE
                columns=columns
                rows=Signal::stored(rows)
                row_key=Arc::new(|row: &WebhookNetworkRow| row.network.clone())
                cell=cell
                row_href=Arc::new(|_: &WebhookNetworkRow| None)
                actions=actions
                actions_width=110
                empty=|| texts::NO_NETWORKS
                unbounded=true
            />
        }
        .into_any()
    };
    view! {
        <div class="flex flex-col gap-3" data-name="WebhookNetworks">
            <div>
                <AddNetworkDialog tenants=tenants all=all_rows />
            </div>
            {content}
        </div>
    }
    .into_any()
}

/// «Aggiungi»: la rete (CIDR) e i tenant che la possono usare; salva
/// l'elenco intero con la voce in più.
#[component]
fn AddNetworkDialog(
    tenants: Vec<PlatformTenantRow>,
    all: StoredValue<Vec<WebhookNetworkRow>>,
) -> impl IntoView {
    let hydrated = use_hydrated();
    let network = RwSignal::new(String::new());
    let everyone = RwSignal::new(true);
    let chosen = RwSignal::new(Vec::<String>::new());
    let local_error = RwSignal::new(None::<ManageError>);
    let save = save_networks_action();
    let pending = save.pending();
    let error = Signal::derive(move || {
        local_error
            .get()
            .or_else(|| save.value().get().and_then(Result::err))
    });
    let submit = move |_| {
        let tenants = if everyone.get_untracked() {
            None
        } else {
            let chosen = chosen.get_untracked();
            if chosen.is_empty() {
                local_error.set(Some(ManageError::at("networks", texts::NO_TENANTS_CHOSEN)));
                return;
            }
            Some(chosen)
        };
        local_error.set(None);
        let mut rows = all.get_value();
        rows.push(WebhookNetworkRow {
            network: network.get_untracked().trim().to_string(),
            tenants,
        });
        save.dispatch(rows);
    };
    let list = tenants
        .into_iter()
        .map(|tenant| {
            let slug = tenant.slug.clone();
            let checked_slug = tenant.slug.clone();
            let toggle_slug = tenant.slug.clone();
            view! {
                <CheckRow
                    id=format!("webhook-network-tenant-{slug}")
                    label=tenant.slug
                    description=tenant.display_name
                    checked=Signal::derive(move || chosen.with(|list| list.contains(&checked_slug)))
                    disabled=everyone
                    on_change=Callback::new(move |on| {
                        chosen
                            .update(|list| {
                                list.retain(|slug| *slug != toggle_slug);
                                if on {
                                    list.push(toggle_slug.clone());
                                }
                            });
                    })
                />
            }
        })
        .collect_view();
    view! {
        <Dialog>
            <DialogTrigger variant=ButtonVariant::Default size=ButtonSize::Sm attr:data-webhook-action="add-network">
                {texts::ADD_NETWORK}
            </DialogTrigger>
            <DialogContent class="max-w-lg overflow-y-auto">
                <DialogBody>
                    <div class="flex flex-col gap-4" data-name="AddNetworkDialog">
                        <DialogHeader class="pr-6">
                            <DialogTitle>{texts::NETWORKS_TITLE}</DialogTitle>
                            <DialogDescription>{texts::NETWORKS_DESCRIPTION}</DialogDescription>
                        </DialogHeader>
                        {move || {
                            general_error(error.get(), &["networks"])
                                .map(|error| view! { <ErrorAlert error=error tenant="platform" /> })
                        }}
                        <TextInput
                            id="webhook-network-cidr"
                            field="networks"
                            label=texts::FIELD_NETWORK
                            hint=texts::FIELD_NETWORK_HINT
                            value=network
                            error=error
                        />
                        <div class="flex flex-col gap-1">
                            <span class="text-sm font-medium">{texts::FIELD_NETWORK_TENANTS}</span>
                            <CheckRow
                                id="webhook-network-all"
                                label=texts::ALL_TENANTS
                                checked=everyone
                                disabled=false
                                on_change=Callback::new(move |on| everyone.set(on))
                            />
                            <div class="flex max-h-64 flex-col overflow-y-auto rounded-md border p-1">
                                {list}
                            </div>
                        </div>
                        <DialogFooter>
                            <DialogClose>{texts::CANCEL}</DialogClose>
                            <Button
                                attr:r#type="button"
                                attr:disabled=move || !hydrated.get() || pending.get()
                                on:click=submit
                            >
                                {texts::ADD_NETWORK}
                            </Button>
                        </DialogFooter>
                    </div>
                </DialogBody>
            </DialogContent>
        </Dialog>
    }
    .into_any()
}

/// «Togli» una rete, con conferma: salva l'elenco senza la voce.
#[component]
fn RemoveNetworkDialog(
    row: WebhookNetworkRow,
    all: StoredValue<Vec<WebhookNetworkRow>>,
) -> impl IntoView {
    let hydrated = use_hydrated();
    let save = save_networks_action();
    let pending = save.pending();
    let error = Signal::derive(move || save.value().get().and_then(Result::err));
    let network = row.network.clone();
    let title = format!("Togliere la rete {}?", row.network);
    view! {
        <AlertDialog>
            <AlertDialogTrigger variant=ButtonVariant::Destructive size=ButtonSize::Sm>
                {texts::REMOVE_NETWORK}
            </AlertDialogTrigger>
            <AlertDialogContent class="max-w-lg">
                <AlertDialogBody>
                    <AlertDialogHeader>
                        <AlertDialogTitle>{title}</AlertDialogTitle>
                        <AlertDialogDescription>{texts::REMOVE_NETWORK_DESCRIPTION}</AlertDialogDescription>
                    </AlertDialogHeader>
                    <ActionError error=error tenant="platform".to_string() />
                    <AlertDialogFooter>
                        <AlertDialogClose>{texts::CANCEL}</AlertDialogClose>
                        <Button
                            variant=ButtonVariant::Destructive
                            attr:r#type="button"
                            attr:disabled=move || !hydrated.get() || pending.get()
                            on:click=move |_| {
                                let rows: Vec<WebhookNetworkRow> = all
                                    .get_value()
                                    .into_iter()
                                    .filter(|entry| entry.network != network)
                                    .collect();
                                save.dispatch(rows);
                            }
                        >
                            {texts::REMOVE_NETWORK}
                        </Button>
                    </AlertDialogFooter>
                </AlertDialogBody>
            </AlertDialogContent>
        </AlertDialog>
    }
    .into_any()
}

// ------------------------------- database degli script (pezzo 6) ----

/// Scheda «Database degli script» della sicurezza della piattaforma (P12):
/// la lista degli indirizzi non pubblici ammessi, con le porte e i tenant.
#[component]
pub fn ScriptDbNetworksSection() -> impl IntoView {
    let networks = OnceResource::new(ui_script_db_networks());
    let tenants = OnceResource::new(ui_platform_tenants_list());
    view! {
        <div data-name="ScriptDbNetworks">
            <SectionCard title=texts::DB_NETWORKS_TITLE description=texts::DB_NETWORKS_DESCRIPTION>
                <Suspense fallback=Loading>
                    {move || {
                        Suspend::new(async move {
                            let networks = networks.await;
                            let tenants = tenants.await;
                            match (networks, tenants) {
                                (Ok(networks), Ok(tenants)) => {
                                    view! { <DbNetworksBody rows=networks tenants=tenants /> }
                                        .into_any()
                                }
                                (Err(error), _) | (_, Err(error)) => {
                                    view! { <ErrorAlert error=error tenant="platform" /> }.into_any()
                                }
                            }
                        })
                    }}
                </Suspense>
            </SectionCard>
        </div>
    }
    .into_any()
}

/// Azione che salva la lista intera dei database e, riuscita, ricarica la
/// pagina sulla scheda con l'avviso.
fn save_db_networks_action()
-> Action<Vec<ScriptDbNetworkRow>, Result<Vec<ScriptDbNetworkRow>, ManageError>> {
    let save = Action::new(move |rows: &Vec<ScriptDbNetworkRow>| {
        ui_set_script_db_networks(texts::db_networks_field(rows))
    });
    Effect::new(move |_| {
        if let Some(Ok(_)) = save.value().get() {
            go(&crate::pages::security::done_path(
                "database",
                "reti_database",
            ));
        }
    });
    save
}

/// Le porte scritte nel campo («5432, 1433»); `None` se una non è un
/// numero fra 0 e 65535 (le altre regole le controlla il server).
fn ports_of(text: &str) -> Option<Vec<u16>> {
    text.split(',')
        .map(str::trim)
        .filter(|port| !port.is_empty())
        .map(|port| port.parse::<u16>().ok())
        .collect()
}

fn db_row_key(row: &ScriptDbNetworkRow) -> String {
    format!(
        "{} {} {}",
        row.network,
        texts::ports_label(&row.ports),
        texts::tenants_label(&row.tenants)
    )
}

#[component]
fn DbNetworksBody(rows: Vec<ScriptDbNetworkRow>, tenants: Vec<PlatformTenantRow>) -> impl IntoView {
    let columns = vec![
        GridColumn::new("network", texts::COL_NETWORK, 200)
            .primary()
            .class("font-mono"),
        GridColumn::new("ports", texts::COL_PORTS, 140).class("font-mono"),
        GridColumn::new("tenants", texts::COL_TENANTS, 260).grow(),
    ];
    let cell = Arc::new(
        |row: &ScriptDbNetworkRow, column: &'static str| match column {
            "network" => row.network.clone().into_any(),
            "ports" => texts::ports_label(&row.ports).into_any(),
            _ => texts::tenants_label(&row.tenants).into_any(),
        },
    );
    let all_rows = StoredValue::new(rows.clone());
    let actions = Arc::new(move |row: &ScriptDbNetworkRow| {
        view! { <RemoveDbNetworkDialog row=row.clone() all=all_rows /> }.into_any()
    });
    let content = if rows.is_empty() {
        view! {
            <Empty>
                <EmptyHeader>
                    <EmptyTitle>{texts::NO_DB_NETWORKS}</EmptyTitle>
                    <EmptyDescription>{texts::NO_DB_NETWORKS_HINT}</EmptyDescription>
                </EmptyHeader>
            </Empty>
        }
        .into_any()
    } else {
        view! {
            <ListGrid
                label=texts::DB_NETWORKS_TITLE
                columns=columns
                rows=Signal::stored(rows)
                row_key=Arc::new(db_row_key)
                cell=cell
                row_href=Arc::new(|_: &ScriptDbNetworkRow| None)
                actions=actions
                actions_width=110
                empty=|| texts::NO_DB_NETWORKS
                unbounded=true
            />
        }
        .into_any()
    };
    view! {
        <div class="flex flex-col gap-4" data-name="ScriptDbNetworksBody">
            {content}
            <AddDbNetwork tenants=tenants all=all_rows />
        </div>
    }
    .into_any()
}

/// «Ammetti»: rete, porte e tenant, poi un `AlertDialog` che ripete rete e
/// porte prima di salvare la lista intera con la voce in più.
#[component]
fn AddDbNetwork(
    tenants: Vec<PlatformTenantRow>,
    all: StoredValue<Vec<ScriptDbNetworkRow>>,
) -> impl IntoView {
    let hydrated = use_hydrated();
    let network = RwSignal::new(String::new());
    let ports = RwSignal::new(String::new());
    let everyone = RwSignal::new(true);
    let chosen = RwSignal::new(Vec::<String>::new());
    let local_error = RwSignal::new(None::<ManageError>);
    let save = save_db_networks_action();
    let pending = save.pending();
    let error = Signal::derive(move || {
        local_error
            .get()
            .or_else(|| save.value().get().and_then(Result::err))
    });
    let title = move || {
        let parsed = ports_of(&ports.get()).unwrap_or_default();
        texts::db_network_confirm_title(network.get().trim(), &parsed)
    };
    let submit = move |_| {
        let Some(parsed) = ports_of(&ports.get_untracked()) else {
            local_error.set(Some(ManageError::at(
                "networks",
                texts::DB_NETWORKS_INVALID,
            )));
            return;
        };
        let tenants = if everyone.get_untracked() {
            None
        } else {
            let chosen = chosen.get_untracked();
            if chosen.is_empty() {
                local_error.set(Some(ManageError::at("networks", texts::NO_TENANTS_CHOSEN)));
                return;
            }
            Some(chosen)
        };
        local_error.set(None);
        let mut rows = all.get_value();
        rows.push(ScriptDbNetworkRow {
            network: network.get_untracked().trim().to_string(),
            ports: parsed,
            tenants,
        });
        save.dispatch(rows);
    };
    let list = tenants
        .into_iter()
        .map(|tenant| {
            let slug = tenant.slug.clone();
            let checked_slug = tenant.slug.clone();
            let toggle_slug = tenant.slug.clone();
            view! {
                <CheckRow
                    id=format!("db-network-tenant-{slug}")
                    label=tenant.slug
                    description=tenant.display_name
                    checked=Signal::derive(move || chosen.with(|list| list.contains(&checked_slug)))
                    disabled=everyone
                    on_change=Callback::new(move |on| {
                        chosen
                            .update(|list| {
                                list.retain(|slug| *slug != toggle_slug);
                                if on {
                                    list.push(toggle_slug.clone());
                                }
                            });
                    })
                />
            }
        })
        .collect_view();
    view! {
        <div class="flex flex-col gap-3 rounded-lg border p-3" data-name="AddDbNetwork">
            {move || {
                general_error(error.get(), &["networks"])
                    .map(|error| view! { <ErrorAlert error=error tenant="platform" /> })
            }}
            <div class="grid gap-3 sm:grid-cols-2">
                <TextInput
                    id="db-network-cidr"
                    field="networks"
                    label=texts::FIELD_DB_NETWORK
                    hint=texts::FIELD_DB_NETWORK_HINT
                    value=network
                    error=error
                />
                <TextInput
                    id="db-network-ports"
                    field="ports"
                    label=texts::FIELD_DB_PORTS
                    hint=texts::FIELD_DB_PORTS_HINT
                    value=ports
                    error=error
                />
            </div>
            <div class="flex flex-col gap-1">
                <span class="text-sm font-medium">{texts::FIELD_NETWORK_TENANTS}</span>
                <CheckRow
                    id="db-network-all"
                    label=texts::ALL_TENANTS
                    checked=everyone
                    disabled=false
                    on_change=Callback::new(move |on| everyone.set(on))
                />
                <div class="flex max-h-64 flex-col overflow-y-auto rounded-md border p-1">{list}</div>
            </div>
            <div>
                <AlertDialog>
                    <AlertDialogTrigger
                        variant=ButtonVariant::Default
                        size=ButtonSize::Sm
                        attr:data-webhook-action="add-db-network"
                    >
                        {texts::ADD_DB_NETWORK}
                    </AlertDialogTrigger>
                    <AlertDialogContent class="max-w-lg">
                        <AlertDialogBody>
                            <AlertDialogHeader>
                                <AlertDialogTitle>{title}</AlertDialogTitle>
                                <AlertDialogDescription>
                                    {texts::DB_NETWORK_CONFIRM_DESCRIPTION}
                                </AlertDialogDescription>
                            </AlertDialogHeader>
                            <ActionError error=error tenant="platform".to_string() />
                            <AlertDialogFooter>
                                <AlertDialogClose>{texts::CANCEL}</AlertDialogClose>
                                <Button
                                    attr:r#type="button"
                                    attr:disabled=move || !hydrated.get() || pending.get()
                                    on:click=submit
                                >
                                    {texts::ADD_DB_NETWORK}
                                </Button>
                            </AlertDialogFooter>
                        </AlertDialogBody>
                    </AlertDialogContent>
                </AlertDialog>
            </div>
        </div>
    }
    .into_any()
}

/// «Togli» una voce, con un `AlertDialog` che ripete rete e porte: salva la
/// lista senza la voce.
#[component]
fn RemoveDbNetworkDialog(
    row: ScriptDbNetworkRow,
    all: StoredValue<Vec<ScriptDbNetworkRow>>,
) -> impl IntoView {
    let hydrated = use_hydrated();
    let save = save_db_networks_action();
    let pending = save.pending();
    let error = Signal::derive(move || save.value().get().and_then(Result::err));
    let title = texts::db_network_remove_title(&row.network, &row.ports);
    let removed = StoredValue::new(row);
    view! {
        <AlertDialog>
            <AlertDialogTrigger variant=ButtonVariant::Destructive size=ButtonSize::Sm>
                {texts::REMOVE_NETWORK}
            </AlertDialogTrigger>
            <AlertDialogContent class="max-w-lg">
                <AlertDialogBody>
                    <AlertDialogHeader>
                        <AlertDialogTitle>{title}</AlertDialogTitle>
                        <AlertDialogDescription>{texts::REMOVE_DB_NETWORK_DESCRIPTION}</AlertDialogDescription>
                    </AlertDialogHeader>
                    <ActionError error=error tenant="platform".to_string() />
                    <AlertDialogFooter>
                        <AlertDialogClose>{texts::CANCEL}</AlertDialogClose>
                        <Button
                            variant=ButtonVariant::Destructive
                            attr:r#type="button"
                            attr:disabled=move || !hydrated.get() || pending.get()
                            on:click=move |_| {
                                let removed = removed.get_value();
                                let rows: Vec<ScriptDbNetworkRow> = all
                                    .get_value()
                                    .into_iter()
                                    .filter(|entry| *entry != removed)
                                    .collect();
                                save.dispatch(rows);
                            }
                        >
                            {texts::REMOVE_NETWORK}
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
    fn ports_field_parses_or_refuses() {
        assert_eq!(ports_of(" 5432 , 1433 "), Some(vec![5432, 1433]));
        assert_eq!(ports_of(""), Some(Vec::new()));
        assert_eq!(ports_of("5432, abc"), None);
        assert_eq!(ports_of("70000"), None);
    }

    fn choice(name: &str, allowed: bool) -> EventChoice {
        EventChoice {
            name: name.to_string(),
            allowed,
            reason: None,
        }
    }

    #[test]
    fn deliveries_href_keeps_filter_and_cursor() {
        let base = "/acme/admin/applications/a/webhooks/w";
        assert_eq!(deliveries_href(base, "", None), base);
        assert_eq!(
            deliveries_href(base, "failed", None),
            format!("{base}?stato=failed")
        );
        assert_eq!(
            deliveries_href(base, "failed", Some("a b")),
            format!("{base}?stato=failed&dopo=a%20b")
        );
    }

    #[test]
    fn chosen_events_drops_types_the_application_cannot_have() {
        let choices = vec![
            choice("call.started", true),
            choice("call.ended", true),
            choice("presence.changed", false),
        ];
        let sent = chosen_events(
            &[],
            &choices,
            false,
            &["call.ended".to_string(), "presence.changed".to_string()],
        );
        assert_eq!(sent, ["call.ended"]);
        assert_eq!(chosen_events(&[], &choices, true, &[]), ["*"]);
        // Caselle invariate: i nomi come erano.
        assert_eq!(
            chosen_events(
                &["call.*".to_string()],
                &choices,
                false,
                &["call.started".to_string(), "call.ended".to_string()]
            ),
            ["call.*"]
        );
    }

    #[test]
    fn notices_from_the_url() {
        assert_eq!(
            webhook_notice(Some("riattivato".to_string())),
            Some(texts::REACTIVATED)
        );
        assert_eq!(webhook_notice(Some("altro".to_string())), None);
        assert_eq!(webhook_notice(None), None);
    }
}
