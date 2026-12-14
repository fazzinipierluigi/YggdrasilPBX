//! Backend delle server function dei webhook delle applicazioni
//! (`yggdrasil_ui::server::webhooks`, Fase 4, pezzo 9), per il pannello web e
//! la TUI.
//!
//! Le regole (spec §8-§12) stanno solo in `services::webhooks`: qui la
//! guardia di rotta (`Applications` del tenant), chi agisce
//! (`Actor::tenant` dai ruoli assegnati, mai il breakglass), la conversione
//! dei campi e le viste. Quello che chi guarda può fare lo calcolano i
//! servizi ([`applications::can_act_on`]).
//!
//! Verso il browser vanno solo i messaggi dell'elenco chiuso
//! (`yggdrasil_ui::webhooks`); il segreto esce solo dalle risposte di
//! creazione e rotazione, la busta di una consegna solo a chi può vederla, e
//! mai nel log. La risposta porta l'origine e il percorso accorciato
//! dell'URL, mai la query.

use crate::events::catalog::CATALOG;
use crate::services::ServiceError;
use crate::services::actor::Actor;
use crate::services::applications::{self, ApplicationView};
use crate::services::page::PageRequest;
use crate::services::roles;
use crate::services::webhooks::{
    self, CreatedWebhook, DeliveryDetail, DeliverySummary, NewWebhook, WebhookPatch, WebhookStatus,
    WebhookView,
};
use crate::ui_applications::{APPLICATIONS_LETTURA, APPLICATIONS_SCRITTURA, Subject, manage_error};
use crate::ui_cdr::PERSONAL_DATA_LETTURA;
use crate::ui_manage::{TenantGuard, tenant_guard, with_status};
use crate::webhooks::registry::app_level;
use mongodb::bson::DateTime;
use yggdrasil_acl::{Level, Module};
use yggdrasil_auth::webhook::{AttemptDoc, DeliveryStatus};
use yggdrasil_ui::applications as application_texts;
use yggdrasil_ui::server::{
    AttemptView, CreatedSecretView, DeliveriesPage, DeliveryDetailView, DeliveryRow, EventChoice,
    ManageError, ManageFuture, WebhookDetail, WebhookInput, WebhookRow, WebhookUpdateInput,
    WebhooksBackend, WebhooksView,
};
use yggdrasil_ui::webhooks as texts;

pub const BACKEND: WebhooksBackend = WebhooksBackend {
    ui_webhooks_list,
    ui_webhooks_get,
    ui_webhooks_create,
    ui_webhooks_update,
    ui_webhooks_delete,
    ui_webhooks_rotate_secret,
    ui_webhooks_ping,
    ui_webhooks_deliveries,
    ui_webhooks_delivery,
    ui_webhooks_delivery_retry,
};

/// Voci per pagina del registro delle consegne.
const PAGE_LIMIT: u32 = 50;

// ------------------------------------------------------------- accesso ----

// -------------------------------------------------------------- errori ----

/// Di che cosa parla l'operazione (i testi di «non trovato», dei limiti e
/// dei conflitti).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WebhookSubject {
    /// Elenco dei webhook: «non trovato» è l'applicazione.
    Application,
    /// Scheda, modifica, rotazione, cancellazione, registro.
    Webhook,
    /// Dettaglio di una consegna.
    Delivery,
    /// Webhook nuovo: il limite è quello dei webhook.
    NewWebhook,
    /// Prova.
    Ping,
    /// Nuovo tentativo: il limite è quello delle consegne in coda.
    Retry,
}

/// Messaggio dell'elenco chiuso (con il campo) per un esito dei servizi dei
/// webhook: mai il testo del dominio né di reqwest. I casi comuni passano da
/// [`manage_error`] delle applicazioni.
pub(crate) fn webhook_error(error: ServiceError, subject: WebhookSubject) -> ManageError {
    match &error {
        ServiceError::Invalid { field, .. } => match *field {
            "url" => ManageError::at("url", texts::INVALID_URL),
            "events" => ManageError::at("events", texts::INVALID_EVENTS),
            "status" | "type" | "cursor" => ManageError::at("status", texts::INVALID_FILTER),
            "networks" => ManageError::at("networks", texts::INVALID_NETWORKS),
            _ => manage_error(error, Subject::Application),
        },
        ServiceError::NotFound => ManageError::general(match subject {
            WebhookSubject::Application => application_texts::APPLICATION_NOT_FOUND,
            WebhookSubject::Delivery => texts::DELIVERY_NOT_FOUND,
            _ => texts::WEBHOOK_NOT_FOUND,
        }),
        ServiceError::LimitReached { .. } => ManageError::general(match subject {
            WebhookSubject::Retry => texts::LIMIT_PENDING,
            _ => texts::LIMIT_WEBHOOKS,
        }),
        ServiceError::Conflict { field, message } => ManageError::general(match *field {
            "status" => texts::RETRY_NOT_ALLOWED,
            "webhook" if subject == WebhookSubject::Ping => texts::PING_RUNNING,
            "webhook" if message.contains("applicazione") => texts::RETRY_APPLICATION_OFF,
            "webhook" if message.contains("sospeso") => texts::RETRY_WEBHOOK_SUSPENDED,
            "webhook" if message.contains("spento") => texts::RETRY_WEBHOOK_OFF,
            _ => texts::CONFLICT,
        }),
        _ => manage_error(error, Subject::Application),
    }
}

/// [`webhook_error`] con lo stato HTTP sulla risposta.
fn fail(error: ServiceError, subject: WebhookSubject) -> ManageError {
    let status = error.status();
    with_status(status, webhook_error(error, subject))
}

// --------------------------------------------------------------- viste ----

fn unix(at: DateTime) -> i64 {
    at.timestamp_millis().div_euclid(1000)
}

fn status_name(status: WebhookStatus) -> &'static str {
    match status {
        WebhookStatus::Active => "active",
        WebhookStatus::Disabled => "disabled",
        WebhookStatus::Suspended => "suspended",
    }
}

/// Gruppi dei tipi (`call`, `extension`, …), senza doppioni e nell'ordine
/// del catalogo.
fn groups_of(types: &[&str]) -> Vec<String> {
    let mut groups: Vec<String> = Vec::new();
    for name in types {
        let group = texts::group_of(name).to_string();
        if !groups.contains(&group) {
            groups.push(group);
        }
    }
    groups
}

/// Riga di un webhook: mai l'URL intero né il segreto.
pub(crate) fn row_from_view(view: &WebhookView) -> WebhookRow {
    let last = match (view.last_success_at, view.last_failure_at) {
        (Some(ok), Some(failed)) if failed > ok => Some((failed, false)),
        (Some(ok), _) => Some((ok, true)),
        (None, Some(failed)) => Some((failed, false)),
        (None, None) => None,
    };
    WebhookRow {
        id: view.id.clone(),
        url_display: texts::url_display(&view.url),
        events_count: u32::try_from(view.effective_events.len()).unwrap_or(u32::MAX),
        groups: groups_of(&view.effective_events),
        status: status_name(view.status).to_string(),
        last_delivery_at: last.map(|(at, _)| unix(at)),
        last_delivery_ok: last.map(|(_, ok)| ok),
    }
}

/// Tutti i tipi del catalogo, con il permesso che manca alle applicazioni
/// che non li hanno.
pub(crate) fn choices(app: &ApplicationView) -> Vec<EventChoice> {
    CATALOG
        .iter()
        .map(|kind| {
            let allowed = app_level(&app.grants, kind.module) >= kind.level;
            EventChoice {
                name: kind.name.to_string(),
                allowed,
                reason: (!allowed).then(|| not_allowed_reason(kind.module, kind.level)),
            }
        })
        .collect()
}

/// «Serve Chiamate attive: Elenco» per la `FieldDescription` di un tipo non
/// permesso.
fn not_allowed_reason(module: Module, level: Level) -> String {
    let label = roles::module_catalog()
        .into_iter()
        .find(|info| info.module == module)
        .map_or_else(|| format!("{module:?}"), |info| info.label.to_string());
    format!("Non permesso all'applicazione: serve {label} almeno a livello {level:?}")
}

/// Scheda di un webhook con quello che chi guarda può fare.
pub(crate) fn detail(actor: &Actor, app: &ApplicationView, view: WebhookView) -> WebhookDetail {
    WebhookDetail {
        row: row_from_view(&view),
        application_name: app.name.clone(),
        url: view.url,
        description: view.description,
        events: view.events,
        enabled: view.enabled,
        suspended_at: view.suspended_at.map(unix),
        previous_secret_expires_at: view.previous_secret_expires_at.map(unix),
        choices: choices(app),
        can_act: applications::can_act_on(actor, app),
    }
}

fn delivery_row(summary: &DeliverySummary) -> DeliveryRow {
    DeliveryRow {
        id: summary.id.clone(),
        kind: match summary.kind {
            yggdrasil_auth::webhook::DeliveryKind::Event => "event",
            yggdrasil_auth::webhook::DeliveryKind::Ping => "ping",
        }
        .to_string(),
        event_type: summary.event_type.clone(),
        status: summary.status.as_str().to_string(),
        created_at: unix(summary.created_at),
        next_attempt_at: summary.next_attempt_at.map(unix),
        attempts_count: summary.attempts_count,
        last_status_code: summary
            .last_attempt
            .as_ref()
            .and_then(|attempt| attempt.status_code),
        last_error: summary
            .last_attempt
            .as_ref()
            .and_then(|attempt| attempt.error.clone()),
    }
}

fn attempt_view(attempt: &AttemptDoc) -> AttemptView {
    AttemptView {
        at: unix(attempt.at),
        duration_ms: attempt.duration_ms,
        status_code: attempt.status_code,
        error: attempt.error.clone(),
    }
}

/// Dettaglio di una consegna: la busta a capo solo se il servizio l'ha
/// lasciata; «Ritenta» se chi guarda può agire e lo stato lo ammette.
pub(crate) fn delivery_detail_view(detail: DeliveryDetail, can_act: bool) -> DeliveryDetailView {
    let retryable = matches!(
        detail.summary.status,
        DeliveryStatus::Failed | DeliveryStatus::Dropped | DeliveryStatus::Cancelled
    );
    DeliveryDetailView {
        row: delivery_row(&detail.summary),
        attempts: detail.attempts.iter().map(attempt_view).collect(),
        error: detail.error,
        payload: detail
            .payload
            .and_then(|payload| serde_json::to_string_pretty(&payload).ok()),
        payload_hidden: detail.payload_hidden,
        can_retry: can_act && retryable,
    }
}

fn non_empty(value: String) -> Option<String> {
    let trimmed = value.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

fn new_webhook(input: WebhookInput) -> NewWebhook {
    NewWebhook {
        url: input.url,
        description: non_empty(input.description),
        events: input.events,
        enabled: None,
    }
}

/// Modifica completa dai campi del modulo: l'interruttore solo se la pagina
/// lo manda (P13).
fn webhook_patch(input: WebhookUpdateInput) -> WebhookPatch {
    WebhookPatch {
        url: Some(input.url),
        description: Some(non_empty(input.description)),
        events: Some(input.events),
        enabled: input.enabled,
    }
}

fn created_view(created: CreatedWebhook) -> CreatedSecretView {
    CreatedSecretView {
        webhook: row_from_view(&created.webhook),
        secret: created.secret,
    }
}

// ----------------------------------------------------------- funzioni ----

fn ui_webhooks_list(tenant: String, app_id: String) -> ManageFuture<WebhooksView> {
    Box::pin(async move {
        let guard = tenant_guard(&tenant, Some(APPLICATIONS_LETTURA)).await?;
        let actor = guard.actor();
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = guard;
        let app = applications::get_application(&state, &context, &app_id)
            .await
            .map_err(|error| fail(error, WebhookSubject::Application))?;
        let views = webhooks::list_webhooks(&state, &context, &app_id)
            .await
            .map_err(|error| fail(error, WebhookSubject::Application))?;
        Ok(WebhooksView {
            webhooks: views.iter().map(row_from_view).collect(),
            choices: choices(&app),
            can_act: applications::can_act_on(&actor, &app),
        })
    })
}

fn ui_webhooks_get(
    tenant: String,
    app_id: String,
    webhook_id: String,
) -> ManageFuture<WebhookDetail> {
    Box::pin(async move {
        let guard = tenant_guard(&tenant, Some(APPLICATIONS_LETTURA)).await?;
        let actor = guard.actor();
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = guard;
        let app = applications::get_application(&state, &context, &app_id)
            .await
            .map_err(|error| fail(error, WebhookSubject::Application))?;
        let view = webhooks::get_webhook(&state, &context, &app_id, &webhook_id)
            .await
            .map_err(|error| fail(error, WebhookSubject::Webhook))?;
        Ok(detail(&actor, &app, view))
    })
}

fn ui_webhooks_create(
    tenant: String,
    app_id: String,
    input: WebhookInput,
) -> ManageFuture<CreatedSecretView> {
    Box::pin(async move {
        let guard = tenant_guard(&tenant, Some(APPLICATIONS_SCRITTURA)).await?;
        let actor = guard.actor();
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = guard;
        let created =
            webhooks::create_webhook(&state, &context, &actor, &app_id, new_webhook(input))
                .await
                .map_err(|error| fail(error, WebhookSubject::NewWebhook))?;
        Ok(created_view(created))
    })
}

fn ui_webhooks_update(
    tenant: String,
    app_id: String,
    webhook_id: String,
    input: WebhookUpdateInput,
) -> ManageFuture<WebhookDetail> {
    Box::pin(async move {
        let guard = tenant_guard(&tenant, Some(APPLICATIONS_SCRITTURA)).await?;
        let actor = guard.actor();
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = guard;
        let view = webhooks::update_webhook(
            &state,
            &context,
            &actor,
            &app_id,
            &webhook_id,
            webhook_patch(input),
        )
        .await
        .map_err(|error| fail(error, WebhookSubject::Webhook))?;
        let app = applications::get_application(&state, &context, &app_id)
            .await
            .map_err(|error| fail(error, WebhookSubject::Application))?;
        Ok(detail(&actor, &app, view))
    })
}

fn ui_webhooks_delete(tenant: String, app_id: String, webhook_id: String) -> ManageFuture<()> {
    Box::pin(async move {
        let guard = tenant_guard(&tenant, Some(APPLICATIONS_SCRITTURA)).await?;
        let actor = guard.actor();
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = guard;
        webhooks::delete_webhook(&state, &context, &actor, &app_id, &webhook_id)
            .await
            .map_err(|error| fail(error, WebhookSubject::Webhook))
    })
}

fn ui_webhooks_rotate_secret(
    tenant: String,
    app_id: String,
    webhook_id: String,
    keep_previous: bool,
) -> ManageFuture<CreatedSecretView> {
    Box::pin(async move {
        let guard = tenant_guard(&tenant, Some(APPLICATIONS_SCRITTURA)).await?;
        let actor = guard.actor();
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = guard;
        let created = webhooks::rotate_secret(
            &state,
            &context,
            &actor,
            &app_id,
            &webhook_id,
            keep_previous,
        )
        .await
        .map_err(|error| fail(error, WebhookSubject::Webhook))?;
        Ok(created_view(created))
    })
}

fn ui_webhooks_ping(
    tenant: String,
    app_id: String,
    webhook_id: String,
) -> ManageFuture<DeliveryDetailView> {
    Box::pin(async move {
        let guard = tenant_guard(&tenant, Some(APPLICATIONS_SCRITTURA)).await?;
        let actor = guard.actor();
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = guard;
        let detail = webhooks::ping_webhook(&state, &context, &actor, &app_id, &webhook_id)
            .await
            .map_err(|error| fail(error, WebhookSubject::Ping))?;
        Ok(delivery_detail_view(detail, true))
    })
}

fn ui_webhooks_deliveries(
    tenant: String,
    app_id: String,
    webhook_id: String,
    status: String,
    after: String,
) -> ManageFuture<DeliveriesPage> {
    Box::pin(async move {
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = tenant_guard(&tenant, Some(APPLICATIONS_LETTURA)).await?;
        let page = webhooks::list_deliveries(
            &state,
            &context,
            &app_id,
            &webhook_id,
            non_empty(status),
            None,
            PageRequest {
                limit: PAGE_LIMIT,
                after: non_empty(after),
            },
        )
        .await
        .map_err(|error| fail(error, WebhookSubject::Webhook))?;
        Ok(DeliveriesPage {
            items: page.items.iter().map(delivery_row).collect(),
            next_after: page.next_after,
        })
    })
}

fn ui_webhooks_delivery(
    tenant: String,
    app_id: String,
    webhook_id: String,
    delivery_id: String,
) -> ManageFuture<DeliveryDetailView> {
    Box::pin(async move {
        let guard = tenant_guard(&tenant, Some(APPLICATIONS_LETTURA)).await?;
        let actor = guard.actor();
        let (state, context) = (&guard.state, &guard.ctx);
        let numbers_visible = personal_data(&guard);
        let app = applications::get_application(state, context, &app_id)
            .await
            .map_err(|error| fail(error, WebhookSubject::Application))?;
        let detail = webhooks::get_delivery(
            state,
            context,
            numbers_visible,
            &app_id,
            &webhook_id,
            &delivery_id,
        )
        .await
        .map_err(|error| fail(error, WebhookSubject::Delivery))?;
        Ok(delivery_detail_view(
            detail,
            applications::can_act_on(&actor, &app),
        ))
    })
}

fn ui_webhooks_delivery_retry(
    tenant: String,
    app_id: String,
    webhook_id: String,
    delivery_id: String,
) -> ManageFuture<DeliveryDetailView> {
    Box::pin(async move {
        let guard = tenant_guard(&tenant, Some(APPLICATIONS_SCRITTURA)).await?;
        let actor = guard.actor();
        let (state, context) = (&guard.state, &guard.ctx);
        let numbers_visible = personal_data(&guard);
        let detail = webhooks::retry_delivery(
            state,
            context,
            &actor,
            numbers_visible,
            &app_id,
            &webhook_id,
            &delivery_id,
        )
        .await
        .map_err(|error| fail(error, WebhookSubject::Retry))?;
        Ok(delivery_detail_view(detail, true))
    })
}

/// Chi guarda ha `PersonalData: Lettura` (livello effettivo, come le altre
/// pagine): senza, la busta `full` resta nascosta.
fn personal_data(guard: &TenantGuard) -> bool {
    guard.allowed(PERSONAL_DATA_LETTURA)
}

// Accessi dichiarati delle pagine e delle server function qui sopra.
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Applications, level: Level::Lettura, operation: "ui.application_webhook", route: "GET /{tenant}/admin/applications/{id}/webhooks/{webhook_id}" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Applications, level: Level::Lettura, operation: "ui.manage.webhooks_list", route: "POST /api/ui_webhooks_list" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Applications, level: Level::Lettura, operation: "ui.manage.webhooks_get", route: "POST /api/ui_webhooks_get" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Applications, level: Level::Scrittura, operation: "ui.manage.webhooks_create", route: "POST /api/ui_webhooks_create" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Applications, level: Level::Scrittura, operation: "ui.manage.webhooks_update", route: "POST /api/ui_webhooks_update" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Applications, level: Level::Scrittura, operation: "ui.manage.webhooks_delete", route: "POST /api/ui_webhooks_delete" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Applications, level: Level::Scrittura, operation: "ui.manage.webhooks_rotate_secret", route: "POST /api/ui_webhooks_rotate_secret" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Applications, level: Level::Scrittura, operation: "ui.manage.webhooks_ping", route: "POST /api/ui_webhooks_ping" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Applications, level: Level::Lettura, operation: "ui.manage.webhooks_deliveries", route: "POST /api/ui_webhooks_deliveries" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Applications, level: Level::Lettura, operation: "ui.manage.webhooks_delivery", route: "POST /api/ui_webhooks_delivery" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Applications, level: Level::Scrittura, operation: "ui.manage.webhooks_delivery_retry", route: "POST /api/ui_webhooks_delivery_retry" }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::webhooks::registry::numbers_visible;
    use std::collections::BTreeMap;
    use yggdrasil_acl::GrantEntry;
    use yggdrasil_auth::webhook::{DeliveryKind, EnvelopeView};

    fn at(seconds: i64) -> DateTime {
        DateTime::from_millis(seconds * 1000)
    }

    fn view() -> WebhookView {
        WebhookView {
            id: "w1".to_string(),
            application_id: "a1".to_string(),
            url: "https://u:p@crm.example.com/hooks/pbx?k=segreto".to_string(),
            description: Some("CRM".to_string()),
            events: vec!["call.*".to_string()],
            effective_events: vec!["call.started", "call.ended", "extension.state"],
            enabled: true,
            status: WebhookStatus::Active,
            suspended_at: None,
            consecutive_failures: 0,
            last_success_at: Some(at(100)),
            last_failure_at: Some(at(200)),
            pending: 0,
            previous_secret_expires_at: None,
            created_at: at(1),
            updated_at: at(2),
            created_by: "u1".to_string(),
        }
    }

    fn app(grants: &[(Module, Level)]) -> ApplicationView {
        ApplicationView {
            id: "a1".to_string(),
            name: "Gestionale".to_string(),
            description: None,
            grants: grants
                .iter()
                .map(|(module, level)| GrantEntry {
                    module: *module,
                    level: *level,
                })
                .collect(),
            active: true,
            created_at: at(1),
            updated_at: at(1),
            created_by: "u1".to_string(),
            active_tokens: 0,
            last_used_at: None,
            tokens: Vec::new(),
        }
    }

    fn actor(own: &[(Module, Level)]) -> Actor {
        Actor::Tenant {
            user_id: "u1".to_string(),
            own: own.iter().copied().collect::<BTreeMap<_, _>>(),
            priority: 50,
        }
    }

    #[test]
    fn row_from_view() {
        let row = super::row_from_view(&view());
        assert_eq!(row.id, "w1");
        // Mai la query né le credenziali.
        assert_eq!(row.url_display, "https://crm.example.com/hooks/pbx");
        assert_eq!(row.events_count, 3);
        assert_eq!(row.groups, ["call", "extension"]);
        assert_eq!(row.status, "active");
        // Il fallimento è più recente del successo.
        assert_eq!(row.last_delivery_at, Some(200));
        assert_eq!(row.last_delivery_ok, Some(false));
        let mut quiet = view();
        quiet.last_failure_at = None;
        quiet.status = WebhookStatus::Suspended;
        let row = super::row_from_view(&quiet);
        assert_eq!(row.last_delivery_ok, Some(true));
        assert_eq!(row.status, "suspended");
        quiet.last_success_at = None;
        assert_eq!(super::row_from_view(&quiet).last_delivery_at, None);
    }

    #[test]
    fn choices_disable_types_not_permitted() {
        let list = choices(&app(&[(Module::ActiveCalls, Level::Elenco)]));
        assert_eq!(list.len(), CATALOG.len());
        let find = |name: &str| list.iter().find(|choice| choice.name == name).unwrap();
        assert!(find("call.started").allowed);
        assert_eq!(find("call.started").reason, None);
        let presence = find("presence.changed");
        assert!(!presence.allowed);
        let reason = presence.reason.as_deref().unwrap();
        assert!(reason.contains("serve"), "{reason}");
        assert!(reason.contains("Elenco"), "{reason}");
        // Un livello più basso del richiesto non basta.
        let weak = choices(&app(&[(Module::Extensions, Level::Nessuno)]));
        assert!(
            !weak
                .iter()
                .find(|choice| choice.name == "extension.state")
                .unwrap()
                .allowed
        );
    }

    #[test]
    fn detail_can_act_follows_can_act_on() {
        let grants = [(Module::ActiveCalls, Level::Elenco)];
        let strong = actor(&[
            (Module::Applications, Level::Scrittura),
            (Module::ActiveCalls, Level::Lettura),
        ]);
        let reader = actor(&[(Module::Applications, Level::Lettura)]);
        let weak = actor(&[(Module::Applications, Level::Scrittura)]);
        let application = app(&grants);
        assert!(detail(&strong, &application, view()).can_act);
        // Senza `Applications: Scrittura` propria.
        assert!(!detail(&reader, &application, view()).can_act);
        // Applicazione più forte di chi scrive.
        assert!(!detail(&weak, &application, view()).can_act);
        let shown = detail(&strong, &application, view());
        assert_eq!(shown.application_name, "Gestionale");
        // La scheda porta l'URL intero, la riga no.
        assert!(shown.url.contains("k=segreto"));
        assert!(!shown.row.url_display.contains("segreto"));
        assert_eq!(shown.events, ["call.*"]);
    }

    fn delivery(status: DeliveryStatus, payload: Option<serde_json::Value>) -> DeliveryDetail {
        DeliveryDetail {
            summary: DeliverySummary {
                id: "d1".to_string(),
                webhook_id: "w1".to_string(),
                kind: DeliveryKind::Event,
                event_type: "call.started".to_string(),
                event_id: Some("e1".to_string()),
                status,
                view: EnvelopeView::Full,
                created_at: at(10),
                next_attempt_at: None,
                completed_at: Some(at(11)),
                attempts_count: 1,
                last_attempt: Some(AttemptDoc {
                    at: at(11),
                    duration_ms: 42,
                    status_code: Some(500),
                    error: Some("http_status".to_string()),
                }),
            },
            attempts: vec![AttemptDoc {
                at: at(11),
                duration_ms: 42,
                status_code: Some(500),
                error: Some("http_status".to_string()),
            }],
            error: None,
            payload_hidden: payload.is_none(),
            payload,
        }
    }

    #[test]
    fn delivery_detail_hides_payload() {
        let hidden = delivery_detail_view(delivery(DeliveryStatus::Failed, None), true);
        assert_eq!(hidden.payload, None);
        assert!(hidden.payload_hidden);
        assert!(hidden.can_retry);
        assert_eq!(hidden.row.last_status_code, Some(500));
        assert_eq!(hidden.attempts.len(), 1);
        let shown = delivery_detail_view(
            delivery(
                DeliveryStatus::Failed,
                Some(serde_json::json!({"type": "call.started"})),
            ),
            true,
        );
        assert!(shown.payload.as_deref().unwrap().contains("call.started"));
        assert!(!shown.payload_hidden);
        // Ritenta solo le consegne chiuse male e solo a chi può agire.
        assert!(!delivery_detail_view(delivery(DeliveryStatus::Failed, None), false).can_retry);
        for status in [DeliveryStatus::Pending, DeliveryStatus::Delivered] {
            assert!(!delivery_detail_view(delivery(status, None), true).can_retry);
        }
        for status in [DeliveryStatus::Dropped, DeliveryStatus::Cancelled] {
            assert!(delivery_detail_view(delivery(status, None), true).can_retry);
        }
        // Il corpo non esce dal `Debug` della vista.
        let debug = format!("{shown:?}");
        assert!(!debug.contains("call.started\"}"), "{debug}");
    }

    #[test]
    fn patch_sends_enabled_only_when_the_page_does() {
        let input = |enabled| WebhookUpdateInput {
            url: "https://crm.example.com/".to_string(),
            description: "  ".to_string(),
            events: vec!["*".to_string()],
            enabled,
        };
        assert_eq!(webhook_patch(input(None)).enabled, None);
        assert_eq!(webhook_patch(input(Some(true))).enabled, Some(true));
        // Descrizione vuota: la toglie.
        assert_eq!(webhook_patch(input(None)).description, Some(None));
    }

    #[test]
    fn errors_are_our_text_from_the_closed_list() {
        let conflict = |field, message: &str| ServiceError::Conflict {
            field,
            message: message.to_string(),
        };
        let cases = [
            (
                ServiceError::NotFound,
                WebhookSubject::Application,
                application_texts::APPLICATION_NOT_FOUND,
            ),
            (
                ServiceError::NotFound,
                WebhookSubject::Webhook,
                texts::WEBHOOK_NOT_FOUND,
            ),
            (
                ServiceError::NotFound,
                WebhookSubject::Delivery,
                texts::DELIVERY_NOT_FOUND,
            ),
            (
                ServiceError::LimitReached {
                    message: "x".to_string(),
                },
                WebhookSubject::NewWebhook,
                texts::LIMIT_WEBHOOKS,
            ),
            (
                ServiceError::LimitReached {
                    message: "x".to_string(),
                },
                WebhookSubject::Retry,
                texts::LIMIT_PENDING,
            ),
            (
                conflict("webhook", "una prova di questo webhook è già in corso"),
                WebhookSubject::Ping,
                texts::PING_RUNNING,
            ),
            (
                conflict("webhook", "il webhook è spento"),
                WebhookSubject::Retry,
                texts::RETRY_WEBHOOK_OFF,
            ),
            (
                conflict("webhook", "il webhook è sospeso: va riattivato"),
                WebhookSubject::Retry,
                texts::RETRY_WEBHOOK_SUSPENDED,
            ),
            (
                conflict("webhook", "l'applicazione è sospesa"),
                WebhookSubject::Retry,
                texts::RETRY_APPLICATION_OFF,
            ),
            (
                conflict("status", "la consegna è delivered"),
                WebhookSubject::Retry,
                texts::RETRY_NOT_ALLOWED,
            ),
            (
                ServiceError::Forbidden,
                WebhookSubject::Webhook,
                application_texts::FORBIDDEN,
            ),
        ];
        for (error, subject, expected) in cases {
            let shown = webhook_error(error, subject);
            assert_eq!(shown.message, expected);
            assert!(yggdrasil_ui::server::is_manage_message(&shown.message));
        }
        for (field, expected) in [
            ("url", texts::INVALID_URL),
            ("events", texts::INVALID_EVENTS),
            ("status", texts::INVALID_FILTER),
            ("type", texts::INVALID_FILTER),
            (
                "description",
                yggdrasil_ui::applications::INVALID_DESCRIPTION,
            ),
        ] {
            let shown = webhook_error(
                ServiceError::Invalid {
                    field,
                    message: "testo del dominio con k=segreto".to_string(),
                },
                WebhookSubject::Webhook,
            );
            assert_eq!(shown.message, expected, "{field}");
            assert!(!shown.message.contains("segreto"));
        }
    }

    #[test]
    fn rows_never_carry_the_query_in_debug_or_json() {
        let row = super::row_from_view(&view());
        let json = serde_json::to_string(&row).unwrap();
        assert!(!json.contains("segreto"), "{json}");
        assert!(!json.contains("u:p"), "{json}");
        // L'applicazione che non vede i numeri non rende `full` visibile.
        assert!(!numbers_visible(&crate::webhooks::registry::CachedApp {
            name: "n".to_string(),
            active: true,
            grants: Vec::new(),
        }));
    }
}
