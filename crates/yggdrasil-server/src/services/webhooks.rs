//! Servizio dei webhook (spec Fase 4, pezzo 9, §7-§8, §12, §13): creazione,
//! modifica, cancellazione, rotazione del segreto, prova, registro delle
//! consegne, nuovo tentativo e reti interne della piattaforma. Lo usano la
//! v1, il pannello e la TUI.
//!
//! Le scritture dei webhook stanno nel blocco del tenant di `services::users`
//! (`with_admin_lock`), con la regola di scrittura delle applicazioni
//! (`Applications: Scrittura` propria e applicazione entro i propri livelli) e
//! la validazione completa prima di scrivere; dopo ogni scrittura la cache dei
//! webhook del tenant si invalida.
//!
//! Il segreto esce solo in [`CreatedWebhook::secret`]; l'URL intero e il corpo
//! di una consegna non finiscono mai in log, audit o `Debug`: solo l'origine
//! (schema, host e porta).

use super::actor::Actor;
use super::page::{Page, PageRequest};
use super::users::{record_audit, with_admin_lock};
use super::{ServiceError, applications, audit, platform_audit};
use crate::events::catalog;
use crate::tenant::{AppState, TenantContext};
use crate::webhooks::net::{
    AddressClass, DestinationPolicy, OpenNetwork, admitted, classify, origin,
};
use crate::webhooks::policy::{Verdict, verdict};
use crate::webhooks::registry::{app_level, effective_events};
use crate::webhooks::sign::generate_secret;
use crate::webhooks::worker::{QueuedDelivery, active_secrets, send_attempt};
use crate::webhooks::{
    MAX_DESCRIPTION, MAX_EVENTS, MAX_NETWORKS, MAX_PENDING, MAX_PER_APPLICATION, MAX_PER_TENANT,
    MAX_URL_LEN, PING_TYPE, store,
};
use futures::TryStreamExt;
use mongodb::bson::{DateTime, Document, doc};
use serde::Serialize;
use std::collections::HashSet;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::time::SystemTime;
use yggdrasil_acl::GrantEntry;
use yggdrasil_auth::webhook::{
    AttemptDoc, DeliveryDoc, DeliveryKind, DeliveryStatus, EnvelopeView, WebhookDoc,
};
use yggdrasil_telephony::security::Cidr;

/// Stato calcolato di un webhook.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum WebhookStatus {
    Active,
    Disabled,
    Suspended,
}

/// Webhook come lo vedono API, pannello e TUI: mai il segreto.
#[derive(Clone, PartialEq)]
pub struct WebhookView {
    pub id: String,
    pub application_id: String,
    pub url: String,
    pub description: Option<String>,
    pub events: Vec<String>,
    /// I tipi del catalogo indicati da `events` e permessi adesso.
    pub effective_events: Vec<&'static str>,
    pub enabled: bool,
    pub status: WebhookStatus,
    pub suspended_at: Option<DateTime>,
    pub consecutive_failures: u32,
    pub last_success_at: Option<DateTime>,
    pub last_failure_at: Option<DateTime>,
    /// Consegne `pending`.
    pub pending: u64,
    /// Solo finché il segreto precedente vale ancora.
    pub previous_secret_expires_at: Option<DateTime>,
    pub created_at: DateTime,
    pub updated_at: DateTime,
    pub created_by: String,
}

/// Con la sola origine dell'URL (il resto può portare un token).
impl std::fmt::Debug for WebhookView {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WebhookView")
            .field("id", &self.id)
            .field("application_id", &self.application_id)
            .field("origin", &origin_of(&self.url))
            .field("events", &self.events)
            .field("effective_events", &self.effective_events)
            .field("enabled", &self.enabled)
            .field("status", &self.status)
            .field("suspended_at", &self.suspended_at)
            .field("consecutive_failures", &self.consecutive_failures)
            .field("pending", &self.pending)
            .finish_non_exhaustive()
    }
}

/// Esito della creazione e della rotazione: il segreto esce solo qui.
#[derive(Clone, PartialEq)]
pub struct CreatedWebhook {
    pub webhook: WebhookView,
    pub secret: String,
}

/// Senza il segreto.
impl std::fmt::Debug for CreatedWebhook {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CreatedWebhook")
            .field("webhook", &self.webhook)
            .field("secret", &"<omesso>")
            .finish()
    }
}

/// Webhook nuovo.
#[derive(Clone, PartialEq, Eq)]
pub struct NewWebhook {
    pub url: String,
    pub description: Option<String>,
    pub events: Vec<String>,
    /// Predefinito `true`.
    pub enabled: Option<bool>,
}

/// Senza l'URL (può portare un token).
impl std::fmt::Debug for NewWebhook {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NewWebhook")
            .field("url", &"<omesso>")
            .field("description", &self.description)
            .field("events", &self.events)
            .field("enabled", &self.enabled)
            .finish()
    }
}

/// Campi da cambiare (assenti: invariati; `description: Some(None)` la
/// toglie; `events` si sostituisce intero). `enabled: Some(true)` riaccende e
/// toglie la sospensione (spec §8.4).
#[derive(Clone, Default, PartialEq, Eq)]
pub struct WebhookPatch {
    pub url: Option<String>,
    pub description: Option<Option<String>>,
    pub events: Option<Vec<String>>,
    pub enabled: Option<bool>,
}

/// Senza l'URL (può portare un token).
impl std::fmt::Debug for WebhookPatch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WebhookPatch")
            .field("url", &self.url.as_ref().map(|_| "<omesso>"))
            .field("description", &self.description)
            .field("events", &self.events)
            .field("enabled", &self.enabled)
            .finish()
    }
}

/// Voce del registro delle consegne.
#[derive(Debug, Clone, PartialEq)]
pub struct DeliverySummary {
    pub id: String,
    pub webhook_id: String,
    pub kind: DeliveryKind,
    pub event_type: String,
    pub event_id: Option<String>,
    pub status: DeliveryStatus,
    pub view: EnvelopeView,
    pub created_at: DateTime,
    pub next_attempt_at: Option<DateTime>,
    pub completed_at: Option<DateTime>,
    pub attempts_count: u32,
    pub last_attempt: Option<AttemptDoc>,
}

/// Dettaglio di una consegna: la voce, i tentativi, l'errore di chiusura e la
/// busta se chi legge può vederla.
#[derive(Clone, PartialEq)]
pub struct DeliveryDetail {
    pub summary: DeliverySummary,
    pub attempts: Vec<AttemptDoc>,
    pub error: Option<String>,
    /// La busta come JSON: solo se `masked` o con `PersonalData: Lettura`.
    pub payload: Option<serde_json::Value>,
    pub payload_hidden: bool,
}

/// Senza la busta, che può portare numeri.
impl std::fmt::Debug for DeliveryDetail {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DeliveryDetail")
            .field("summary", &self.summary)
            .field("attempts", &self.attempts)
            .field("error", &self.error)
            .field("payload", &self.payload.as_ref().map(|_| "<omesso>"))
            .field("payload_hidden", &self.payload_hidden)
            .finish()
    }
}

/// Rete interna aperta, come la vedono API, pannello e TUI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WebhookNetwork {
    pub network: String,
    /// `None`: tutti i tenant.
    pub tenants: Option<Vec<String>>,
}

// ---------------------------------------------------------------------------
// Validazione (spec §8.2, §8.3, §13)
// ---------------------------------------------------------------------------

/// Testo dell'utente accorciato per un messaggio d'errore.
fn shorten(text: &str) -> String {
    const MAX: usize = 64;
    if text.chars().count() <= MAX {
        text.to_string()
    } else {
        let head: String = text.chars().take(MAX).collect();
        format!("{head}…")
    }
}

/// Origine di un URL salvato; `<non valido>` se non si legge.
fn origin_of(url: &str) -> String {
    reqwest::Url::parse(url).map_or_else(|_| "<non valido>".to_string(), |url| origin(&url))
}

/// L'IP letterale è una destinazione ammessa per la scrittura (§8.2): la
/// classe `public`, oppure `internal` dentro una rete aperta per il tenant;
/// `forbidden` mai. Senza politica dei test: il loopback è sempre rifiutato.
fn check_literal_ip(
    ip: IpAddr,
    tenant: &str,
    networks: &[OpenNetwork],
) -> Result<AddressClass, ServiceError> {
    let class = classify(ip);
    if !admitted(ip, tenant, networks, &DestinationPolicy::default()) {
        return Err(match class {
            AddressClass::Forbidden => {
                ServiceError::invalid("url", "indirizzo non ammesso: mai raggiungibile")
            }
            _ => ServiceError::invalid(
                "url",
                "indirizzo di una rete interna che la piattaforma non ha aperto per questo tenant",
            ),
        });
    }
    Ok(class)
}

/// Controlli di §8.2 sull'URL di un webhook per `tenant`, con le reti aperte
/// della piattaforma. Un nome non si risolve qui: il controllo vero è quello
/// di ogni connessione. Restituisce l'URL letto da `reqwest::Url`.
pub fn validate_url(
    raw: &str,
    tenant: &str,
    networks: &[OpenNetwork],
) -> Result<reqwest::Url, ServiceError> {
    if raw.chars().count() > MAX_URL_LEN {
        return Err(ServiceError::invalid("url", "URL di al più 2048 caratteri"));
    }
    let url = reqwest::Url::parse(raw)
        .map_err(|_| ServiceError::invalid("url", "URL non valido: serve un URL assoluto"))?;
    let https = match url.scheme() {
        "https" => true,
        "http" => false,
        _ => {
            return Err(ServiceError::invalid(
                "url",
                "schema non ammesso: https (o http)",
            ));
        }
    };
    if !url.username().is_empty() || url.password().is_some() {
        return Err(ServiceError::invalid(
            "url",
            "l'URL non può contenere utente e password",
        ));
    }
    if url.fragment().is_some() {
        return Err(ServiceError::invalid(
            "url",
            "l'URL non può contenere un frammento (#)",
        ));
    }
    if url.port() == Some(0) {
        return Err(ServiceError::invalid("url", "porta non valida"));
    }
    let Some(host) = url.host_str() else {
        return Err(ServiceError::invalid("url", "manca l'host"));
    };
    // `Url` scrive gli IP in forma canonica (anche `0x7f.1` e `2130706433`);
    // gli IPv6 stanno fra parentesi quadre.
    let literal = match host.trim_matches(['[', ']']).parse::<IpAddr>() {
        Ok(ip) => Some(check_literal_ip(ip, tenant, networks)?),
        Err(_) => {
            let name = host.trim_end_matches('.');
            if name == "localhost" || name.ends_with(".localhost") {
                return Err(ServiceError::invalid(
                    "url",
                    "localhost non è raggiungibile",
                ));
            }
            None
        }
    };
    if !https {
        let open_for_tenant = networks.iter().any(|open| {
            open.tenants
                .as_ref()
                .is_none_or(|list| list.iter().any(|slug| slug == tenant))
        });
        if !open_for_tenant {
            return Err(ServiceError::invalid(
                "url",
                "http:// è ammesso solo se la piattaforma ha aperto una rete interna per questo tenant: usare https://",
            ));
        }
        if literal == Some(AddressClass::Public) {
            return Err(ServiceError::invalid(
                "url",
                "http:// verso un indirizzo pubblico non è ammesso: usare https://",
            ));
        }
    }
    Ok(url)
}

/// Controlli di §8.3 sui tipi di evento: da 1 a 20 nomi senza doppioni, ognuno
/// un tipo del catalogo (`call.started`), una famiglia (`call.*`) o `*`, e
/// ognuno con almeno un tipo che i permessi attuali dell'applicazione
/// concedono. I nomi si salvano come scritti.
pub fn validate_events(
    events: &[String],
    grants: &[GrantEntry],
) -> Result<Vec<String>, ServiceError> {
    if events.is_empty() || events.len() > MAX_EVENTS {
        return Err(ServiceError::invalid("events", "da 1 a 20 tipi di evento"));
    }
    let mut seen = HashSet::new();
    for name in events {
        if !seen.insert(name.as_str()) {
            return Err(ServiceError::invalid(
                "events",
                format!("tipo di evento ripetuto: {}", shorten(name)),
            ));
        }
        let Some(types) = catalog::expand(name) else {
            return Err(ServiceError::invalid(
                "events",
                format!("tipo di evento sconosciuto: {}", shorten(name)),
            ));
        };
        if !types
            .iter()
            .any(|kind| app_level(grants, kind.module) >= kind.level)
        {
            return Err(ServiceError::invalid(
                "events",
                format!("l'applicazione non ha il permesso per {}", shorten(name)),
            ));
        }
    }
    Ok(events.to_vec())
}

/// Descrizione facoltativa (vuota vale assente), al più 200 caratteri.
fn validate_description(description: Option<String>) -> Result<Option<String>, ServiceError> {
    match super::non_empty(description.map(|text| text.trim().to_string())) {
        Some(text) if text.chars().count() > MAX_DESCRIPTION => Err(ServiceError::invalid(
            "description",
            "descrizione di al più 200 caratteri",
        )),
        description => Ok(description),
    }
}

// ---------------------------------------------------------------------------
// Viste
// ---------------------------------------------------------------------------

fn build_view(
    webhook: WebhookDoc,
    grants: &[GrantEntry],
    pending: u64,
    now: DateTime,
) -> WebhookView {
    let status = if webhook.suspended_at.is_some() {
        WebhookStatus::Suspended
    } else if !webhook.enabled {
        WebhookStatus::Disabled
    } else {
        WebhookStatus::Active
    };
    let previous_secret_expires_at = webhook
        .previous_secret
        .as_ref()
        .and(webhook.previous_secret_expires_at)
        .filter(|expires| *expires > now);
    WebhookView {
        effective_events: effective_events(&webhook.events, grants),
        id: webhook.id,
        application_id: webhook.app_id,
        url: webhook.url,
        description: webhook.description,
        events: webhook.events,
        enabled: webhook.enabled,
        status,
        suspended_at: webhook.suspended_at,
        consecutive_failures: webhook.consecutive_failures,
        last_success_at: webhook.last_success_at,
        last_failure_at: webhook.last_failure_at,
        pending,
        previous_secret_expires_at,
        created_at: webhook.created_at,
        updated_at: webhook.updated_at,
        created_by: webhook.created_by,
    }
}

async fn view_of(
    tenant: &TenantContext,
    webhook: WebhookDoc,
    grants: &[GrantEntry],
) -> Result<WebhookView, ServiceError> {
    let pending = store::count_pending(&tenant.db, &webhook.id).await?;
    Ok(build_view(webhook, grants, pending, DateTime::now()))
}

/// Viste di più webhook, con le consegne in attesa contate in una sola
/// aggregazione.
async fn views_of(
    tenant: &TenantContext,
    webhooks: Vec<WebhookDoc>,
    grants: &[GrantEntry],
) -> Result<Vec<WebhookView>, ServiceError> {
    let ids: Vec<String> = webhooks.iter().map(|webhook| webhook.id.clone()).collect();
    let pending = store::count_pending_many(&tenant.db, &ids).await?;
    let now = DateTime::now();
    Ok(webhooks
        .into_iter()
        .map(|webhook| {
            let count = pending.get(&webhook.id).copied().unwrap_or(0);
            build_view(webhook, grants, count, now)
        })
        .collect())
}

/// Voce del registro per una consegna.
pub fn delivery_summary(delivery: &DeliveryDoc) -> DeliverySummary {
    DeliverySummary {
        id: delivery.id.clone(),
        webhook_id: delivery.webhook_id.clone(),
        kind: delivery.kind,
        event_type: delivery.event_type.clone(),
        event_id: delivery.event_id.clone(),
        status: delivery.status,
        view: delivery.view,
        created_at: delivery.created_at,
        next_attempt_at: delivery.next_attempt_at,
        completed_at: delivery.completed_at,
        attempts_count: u32::try_from(delivery.attempts.len()).unwrap_or(u32::MAX),
        last_attempt: delivery.attempts.last().cloned(),
    }
}

/// Dettaglio di una consegna: la busta solo se `masked` o se chi legge vede i
/// numeri (`numbers_visible`), altrimenti `payload_hidden`.
pub fn delivery_detail(delivery: DeliveryDoc, numbers_visible: bool) -> DeliveryDetail {
    let visible = delivery.view == EnvelopeView::Masked || numbers_visible;
    let payload = if visible {
        serde_json::from_str(&delivery.body).ok()
    } else {
        None
    };
    DeliveryDetail {
        summary: delivery_summary(&delivery),
        attempts: delivery.attempts,
        error: delivery.error,
        payload,
        payload_hidden: !visible,
    }
}

// ---------------------------------------------------------------------------
// Lettura
// ---------------------------------------------------------------------------

async fn find_webhook(
    tenant: &TenantContext,
    app_id: &str,
    webhook_id: &str,
) -> Result<WebhookDoc, ServiceError> {
    store::webhooks(&tenant.db)
        .find_one(doc! { "_id": webhook_id, "app_id": app_id })
        .await
        .map_err(ServiceError::internal)?
        .ok_or(ServiceError::NotFound)
}

/// I webhook dell'applicazione, dal più vecchio.
pub async fn list_webhooks(
    _state: &AppState,
    tenant: &TenantContext,
    app_id: &str,
) -> Result<Vec<WebhookView>, ServiceError> {
    let grants = applications::application_grants(tenant, app_id).await?;
    let docs: Vec<WebhookDoc> = store::webhooks(&tenant.db)
        .find(doc! { "app_id": app_id })
        .sort(doc! { "created_at": 1, "_id": 1 })
        .await
        .map_err(ServiceError::internal)?
        .try_collect()
        .await
        .map_err(ServiceError::internal)?;
    views_of(tenant, docs, &grants).await
}

/// Dettaglio di un webhook dell'applicazione (mai il segreto).
pub async fn get_webhook(
    _state: &AppState,
    tenant: &TenantContext,
    app_id: &str,
    webhook_id: &str,
) -> Result<WebhookView, ServiceError> {
    let grants = applications::application_grants(tenant, app_id).await?;
    let webhook = find_webhook(tenant, app_id, webhook_id).await?;
    view_of(tenant, webhook, &grants).await
}

/// Registro delle consegne, dal più recente. `status` e `event_type` sono
/// testi del filtro: uno sconosciuto è `Invalid` sul campo.
pub async fn list_deliveries(
    _state: &AppState,
    tenant: &TenantContext,
    app_id: &str,
    webhook_id: &str,
    status: Option<String>,
    event_type: Option<String>,
    page: PageRequest,
) -> Result<Page<DeliverySummary>, ServiceError> {
    applications::application_grants(tenant, app_id).await?;
    find_webhook(tenant, app_id, webhook_id).await?;
    let status = status
        .map(|text| {
            DeliveryStatus::parse(&text).ok_or_else(|| {
                ServiceError::invalid(
                    "status",
                    "stato non valido: pending, delivered, failed, dropped o cancelled",
                )
            })
        })
        .transpose()?;
    if let Some(kind) = &event_type
        && kind != PING_TYPE
        && catalog::find(kind).is_none()
    {
        return Err(ServiceError::invalid(
            "type",
            "tipo di evento sconosciuto: un tipo del catalogo o webhook.ping",
        ));
    }
    let page =
        store::list_deliveries(&tenant.db, webhook_id, status, event_type.as_deref(), page).await?;
    Ok(Page {
        items: page.items.iter().map(delivery_summary).collect(),
        next_after: page.next_after,
    })
}

/// Dettaglio di una consegna; la busta solo secondo `numbers_visible`.
pub async fn get_delivery(
    _state: &AppState,
    tenant: &TenantContext,
    numbers_visible: bool,
    app_id: &str,
    webhook_id: &str,
    delivery_id: &str,
) -> Result<DeliveryDetail, ServiceError> {
    applications::application_grants(tenant, app_id).await?;
    find_webhook(tenant, app_id, webhook_id).await?;
    let delivery = store::find_delivery(&tenant.db, webhook_id, delivery_id).await?;
    Ok(delivery_detail(delivery, numbers_visible))
}

// ---------------------------------------------------------------------------
// Scrittura
// ---------------------------------------------------------------------------

/// Soggetto d'audit: `<nome app>: <id> (<origine>)`.
fn subject_of(app_name: &str, webhook_id: &str, url: &str) -> String {
    format!("{app_name}: {webhook_id} ({})", origin_of(url))
}

/// L'applicazione, se chi scrive può agire su di essa (§7).
async fn writable_app(
    state: &AppState,
    tenant: &TenantContext,
    actor: &Actor,
    app_id: &str,
) -> Result<applications::ApplicationView, ServiceError> {
    let app = applications::get_application(state, tenant, app_id).await?;
    if applications::can_act_on(actor, &app) {
        Ok(app)
    } else {
        Err(ServiceError::Forbidden)
    }
}

/// Audit di una scrittura e una riga di `debug!` con l'azione, l'id del
/// webhook e la sola origine: mai l'URL intero, il segreto né il nome
/// dell'applicazione (testo libero, che sta già nel soggetto dell'audit).
async fn audit_webhook(
    state: &AppState,
    tenant: &TenantContext,
    actor: &Actor,
    action: &str,
    target: (&str, &str),
    subject: &str,
) {
    let (webhook_id, url) = target;
    tracing::debug!(
        tenant = tenant.slug.as_str(),
        action,
        webhook_id,
        origin = origin_of(url),
        "scrittura di un webhook"
    );
    record_audit(state, tenant, actor, action, subject).await;
}

fn written(state: &AppState, tenant: &TenantContext) {
    state
        .services
        .webhooks()
        .registry()
        .invalidate(tenant.slug.as_str());
}

fn limit_reached(message: String) -> ServiceError {
    ServiceError::LimitReached { message }
}

/// Crea un webhook; il segreto esce solo qui. Al più 5 per applicazione e 50
/// per tenant.
pub async fn create_webhook(
    state: &AppState,
    tenant: &TenantContext,
    actor: &Actor,
    app_id: &str,
    new: NewWebhook,
) -> Result<CreatedWebhook, ServiceError> {
    if !applications::can_write(actor) {
        return Err(ServiceError::Forbidden);
    }
    let networks = store::load_networks(&state.mongo.control()).await?;
    let secret = generate_secret();
    let now = DateTime::now();
    let (app, webhook) = with_admin_lock(&tenant.db, async {
        let app = writable_app(state, tenant, actor, app_id).await?;
        let description = validate_description(new.description.clone())?;
        let url = validate_url(&new.url, tenant.slug.as_str(), &networks)?;
        let events = validate_events(&new.events, &app.grants)?;
        let per_app = store::webhooks(&tenant.db)
            .count_documents(doc! { "app_id": app_id })
            .await
            .map_err(ServiceError::internal)?;
        if per_app >= MAX_PER_APPLICATION as u64 {
            return Err(limit_reached(format!(
                "al massimo {MAX_PER_APPLICATION} webhook per applicazione"
            )));
        }
        let per_tenant = store::webhooks(&tenant.db)
            .count_documents(doc! {})
            .await
            .map_err(ServiceError::internal)?;
        if per_tenant >= MAX_PER_TENANT as u64 {
            return Err(limit_reached(format!(
                "al massimo {MAX_PER_TENANT} webhook per tenant"
            )));
        }
        let webhook = WebhookDoc {
            id: uuid::Uuid::new_v4().to_string(),
            app_id: app.id.clone(),
            url: url.to_string(),
            description,
            events,
            enabled: new.enabled.unwrap_or(true),
            secret: secret.clone(),
            previous_secret: None,
            previous_secret_expires_at: None,
            suspended_at: None,
            consecutive_failures: 0,
            last_success_at: None,
            last_failure_at: None,
            created_at: now,
            created_by: actor.audit_name(),
            updated_at: now,
        };
        store::webhooks(&tenant.db)
            .insert_one(&webhook)
            .await
            .map_err(ServiceError::internal)?;
        Ok((app, webhook))
    })
    .await?;
    written(state, tenant);
    let subject = subject_of(&app.name, &webhook.id, &webhook.url);
    audit_webhook(
        state,
        tenant,
        actor,
        audit::WEBHOOK_CREATE,
        (&webhook.id, &webhook.url),
        &subject,
    )
    .await;
    Ok(CreatedWebhook {
        webhook: build_view(webhook, &app.grants, 0, now),
        secret,
    })
}

/// Modifica `url`, `description`, `events` e `enabled`. Audit dei soli campi
/// cambiati; `enabled: Some(true)` toglie anche la sospensione (§8.4) e
/// `enabled: Some(false)` chiude le consegne `pending` come `cancelled`.
pub async fn update_webhook(
    state: &AppState,
    tenant: &TenantContext,
    actor: &Actor,
    app_id: &str,
    webhook_id: &str,
    patch: WebhookPatch,
) -> Result<WebhookView, ServiceError> {
    if !applications::can_write(actor) {
        return Err(ServiceError::Forbidden);
    }
    let networks = store::load_networks(&state.mongo.control()).await?;
    let (app, before, after) = with_admin_lock(&tenant.db, async {
        let app = writable_app(state, tenant, actor, app_id).await?;
        let before = find_webhook(tenant, app_id, webhook_id).await?;
        let description = patch
            .description
            .clone()
            .map(validate_description)
            .transpose()?;
        let mut after = before.clone();
        let mut set = Document::new();
        let mut unset = Document::new();
        if let Some(raw) = &patch.url {
            let url = validate_url(raw, tenant.slug.as_str(), &networks)?;
            after.url = url.to_string();
            set.insert("url", &after.url);
        }
        if let Some(events) = &patch.events {
            after.events = validate_events(events, &app.grants)?;
            set.insert("events", &after.events);
        }
        if let Some(description) = description {
            match &description {
                Some(text) => set.insert("description", text),
                None => unset.insert("description", ""),
            };
            after.description = description;
        }
        if let Some(enabled) = patch.enabled {
            after.enabled = enabled;
            set.insert("enabled", enabled);
            if enabled {
                after.suspended_at = None;
                after.consecutive_failures = 0;
                unset.insert("suspended_at", "");
                set.insert("consecutive_failures", 0_i32);
            }
        }
        after.updated_at = DateTime::now();
        set.insert("updated_at", after.updated_at);
        let mut update = doc! { "$set": set };
        if !unset.is_empty() {
            update.insert("$unset", unset);
        }
        store::webhooks(&tenant.db)
            .update_one(doc! { "_id": webhook_id, "app_id": app_id }, update)
            .await
            .map_err(ServiceError::internal)?;
        if patch.enabled == Some(false) {
            store::cancel_pending(&tenant.db, webhook_id, "webhook_disabled").await?;
        }
        Ok((app, before, after))
    })
    .await?;
    written(state, tenant);

    let mut changed = Vec::new();
    if before.url != after.url {
        changed.push("url");
    }
    if before.description != after.description {
        changed.push("description");
    }
    if before.events != after.events {
        changed.push("events");
    }
    if !changed.is_empty() {
        let mut subject = format!(
            "{}; {}",
            subject_of(&app.name, &after.id, &after.url),
            changed.join(", ")
        );
        if before.url != after.url {
            subject.push_str(&format!(
                "; {} → {}",
                origin_of(&before.url),
                origin_of(&after.url)
            ));
        }
        audit_webhook(
            state,
            tenant,
            actor,
            audit::WEBHOOK_UPDATE,
            (&after.id, &after.url),
            &subject,
        )
        .await;
    }
    let subject = subject_of(&app.name, &after.id, &after.url);
    if patch.enabled == Some(true) && (!before.enabled || before.suspended_at.is_some()) {
        audit_webhook(
            state,
            tenant,
            actor,
            audit::WEBHOOK_ENABLE,
            (&after.id, &after.url),
            &subject,
        )
        .await;
    } else if patch.enabled == Some(false) && before.enabled {
        audit_webhook(
            state,
            tenant,
            actor,
            audit::WEBHOOK_DISABLE,
            (&after.id, &after.url),
            &subject,
        )
        .await;
    }
    let current = find_webhook(tenant, app_id, webhook_id).await?;
    view_of(tenant, current, &app.grants).await
}

/// Cancella il webhook e le sue consegne, anche `pending`.
pub async fn delete_webhook(
    state: &AppState,
    tenant: &TenantContext,
    actor: &Actor,
    app_id: &str,
    webhook_id: &str,
) -> Result<(), ServiceError> {
    if !applications::can_write(actor) {
        return Err(ServiceError::Forbidden);
    }
    let deleted = with_admin_lock(&tenant.db, async {
        let app = writable_app(state, tenant, actor, app_id).await?;
        let webhook = find_webhook(tenant, app_id, webhook_id).await?;
        // Prima il webhook: un tentativo in coda trova `webhook_missing`.
        store::webhooks(&tenant.db)
            .delete_one(doc! { "_id": webhook_id })
            .await
            .map_err(ServiceError::internal)?;
        store::delete_for_webhook(&tenant.db, webhook_id).await?;
        Ok((
            subject_of(&app.name, &webhook.id, &webhook.url),
            webhook.url,
        ))
    })
    .await?;
    let (subject, url) = deleted;
    written(state, tenant);
    audit_webhook(
        state,
        tenant,
        actor,
        audit::WEBHOOK_DELETE,
        (webhook_id, &url),
        &subject,
    )
    .await;
    Ok(())
}

/// Ruota il segreto: con `keep_previous` il vecchio vale ancora per il tempo
/// di `WebhookTimings::previous_secret`; una seconda rotazione sostituisce il
/// precedente con il segreto corrente di quel momento. Il nuovo segreto esce
/// solo qui.
pub async fn rotate_secret(
    state: &AppState,
    tenant: &TenantContext,
    actor: &Actor,
    app_id: &str,
    webhook_id: &str,
    keep_previous: bool,
) -> Result<CreatedWebhook, ServiceError> {
    if !applications::can_write(actor) {
        return Err(ServiceError::Forbidden);
    }
    let secret = generate_secret();
    let keep_for = state.services.webhooks().timings().previous_secret;
    let (app, webhook) = with_admin_lock(&tenant.db, async {
        let app = writable_app(state, tenant, actor, app_id).await?;
        let before = find_webhook(tenant, app_id, webhook_id).await?;
        let now = DateTime::now();
        let mut after = before.clone();
        after.secret = secret.clone();
        after.updated_at = now;
        let update = if keep_previous {
            let expires = DateTime::from_system_time(SystemTime::now() + keep_for);
            after.previous_secret = Some(before.secret);
            after.previous_secret_expires_at = Some(expires);
            doc! { "$set": {
                "secret": &secret,
                "previous_secret": after.previous_secret.as_deref(),
                "previous_secret_expires_at": expires,
                "updated_at": now,
            } }
        } else {
            after.previous_secret = None;
            after.previous_secret_expires_at = None;
            doc! {
                "$set": { "secret": &secret, "updated_at": now },
                "$unset": { "previous_secret": "", "previous_secret_expires_at": "" },
            }
        };
        store::webhooks(&tenant.db)
            .update_one(doc! { "_id": webhook_id, "app_id": app_id }, update)
            .await
            .map_err(ServiceError::internal)?;
        Ok((app, after))
    })
    .await?;
    written(state, tenant);
    let subject = format!(
        "{}; keep_previous: {keep_previous}",
        subject_of(&app.name, &webhook.id, &webhook.url)
    );
    audit_webhook(
        state,
        tenant,
        actor,
        audit::WEBHOOK_SECRET_ROTATE,
        (&webhook.id, &webhook.url),
        &subject,
    )
    .await;
    let webhook = view_of(tenant, webhook, &app.grants).await?;
    Ok(CreatedWebhook { webhook, secret })
}

// ---------------------------------------------------------------------------
// Prova e nuovo tentativo (spec §9.5, §12.8)
// ---------------------------------------------------------------------------

fn conflict(field: &'static str, message: &str) -> ServiceError {
    ServiceError::Conflict {
        field,
        message: message.to_string(),
    }
}

/// Prova sincrona (§9.5): un tentativo solo con la busta `webhook.ping`,
/// anche a webhook spento o sospeso, stessa rete e stessa firma delle
/// consegne; risponde dopo il tentativo con la consegna (`kind: ping`,
/// `view: masked`, ruling P8). Una prova alla volta per webhook
/// (`Conflict`). Non tocca contatori né `last_*` (ruling P9).
pub async fn ping_webhook(
    state: &AppState,
    tenant: &TenantContext,
    actor: &Actor,
    app_id: &str,
    webhook_id: &str,
) -> Result<DeliveryDetail, ServiceError> {
    if !applications::can_write(actor) {
        return Err(ServiceError::Forbidden);
    }
    let app = writable_app(state, tenant, actor, app_id).await?;
    let webhook = find_webhook(tenant, app_id, webhook_id).await?;
    let shared = state.services.webhooks();
    let Some(_running) = shared.try_begin_ping(webhook_id) else {
        return Err(conflict(
            "webhook",
            "una prova di questo webhook è già in corso",
        ));
    };
    let url = reqwest::Url::parse(&webhook.url)
        .map_err(|_| ServiceError::invalid("url", "l'URL salvato del webhook non è leggibile"))?;
    let now = DateTime::now();
    let id = uuid::Uuid::new_v4().to_string();
    let body = serde_json::json!({
        "id": id,
        "type": PING_TYPE,
        "at": now.try_to_rfc3339_string().unwrap_or_default(),
        "tenant": tenant.slug.as_str(),
        "data": {
            "webhook_id": webhook.id,
            "application_id": webhook.app_id,
        },
    })
    .to_string();
    let mut delivery = DeliveryDoc {
        id,
        webhook_id: webhook.id.clone(),
        app_id: webhook.app_id.clone(),
        kind: DeliveryKind::Ping,
        event_id: None,
        event_type: PING_TYPE.to_string(),
        view: EnvelopeView::Masked,
        body,
        status: DeliveryStatus::Pending,
        error: None,
        attempts: Vec::new(),
        schedule_step: 0,
        next_attempt_at: None,
        created_at: now,
        completed_at: None,
    };
    let previous = webhook
        .previous_secret
        .clone()
        .zip(webhook.previous_secret_expires_at);
    let secrets = active_secrets(&webhook.secret, previous.as_ref());
    let (attempt, outcome) = send_attempt(
        shared,
        tenant.slug.as_str(),
        &webhook.id,
        &url,
        &secrets,
        &delivery,
        1,
    )
    .await;
    let delivered = verdict(&outcome, 1, &shared.timings(), 0.0) == Verdict::Delivered;
    delivery.status = if delivered {
        DeliveryStatus::Delivered
    } else {
        DeliveryStatus::Failed
    };
    delivery.attempts = vec![attempt];
    delivery.schedule_step = 1;
    delivery.completed_at = Some(DateTime::now());
    // Il registro la riceve dopo il tentativo: nessuna prova `pending` da
    // riprendere dopo un riavvio.
    store::insert_deliveries(&tenant.db, std::slice::from_ref(&delivery)).await?;
    let still_there = store::webhooks(&tenant.db)
        .count_documents(doc! { "_id": webhook_id })
        .await
        .map_err(ServiceError::internal)?;
    if still_there == 0 {
        // Cancellato durante la prova: niente consegne orfane.
        store::delete_for_webhook(&tenant.db, webhook_id).await?;
        return Err(ServiceError::NotFound);
    }
    let subject = subject_of(&app.name, &webhook.id, &webhook.url);
    audit_webhook(
        state,
        tenant,
        actor,
        audit::WEBHOOK_PING,
        (&webhook.id, &webhook.url),
        &subject,
    )
    .await;
    Ok(delivery_detail(delivery, true))
}

/// Nuovo tentativo a mano (§12.8) di una consegna `failed`, `dropped` o
/// `cancelled` (anche una prova): `pending` dal primo gradino, tentativi
/// conservati, subito in coda. Webhook acceso e non sospeso e applicazione
/// attiva, altrimenti `Conflict` col motivo; `LimitReached` con
/// [`MAX_PENDING`] consegne già in attesa. Il permesso del tipo e della vista
/// si ricontrolla al tentativo. La busta solo secondo `numbers_visible`.
pub async fn retry_delivery(
    state: &AppState,
    tenant: &TenantContext,
    actor: &Actor,
    numbers_visible: bool,
    app_id: &str,
    webhook_id: &str,
    delivery_id: &str,
) -> Result<DeliveryDetail, ServiceError> {
    if !applications::can_write(actor) {
        return Err(ServiceError::Forbidden);
    }
    let (app, webhook, delivery) = with_admin_lock(&tenant.db, async {
        let app = writable_app(state, tenant, actor, app_id).await?;
        let webhook = find_webhook(tenant, app_id, webhook_id).await?;
        let delivery = store::find_delivery(&tenant.db, webhook_id, delivery_id).await?;
        if !matches!(
            delivery.status,
            DeliveryStatus::Failed | DeliveryStatus::Dropped | DeliveryStatus::Cancelled
        ) {
            return Err(conflict(
                "status",
                "si ritenta solo una consegna failed, dropped o cancelled",
            ));
        }
        if !webhook.enabled {
            return Err(conflict("webhook", "il webhook è spento"));
        }
        if webhook.suspended_at.is_some() {
            return Err(conflict("webhook", "il webhook è sospeso: va riattivato"));
        }
        if !app.active {
            return Err(conflict("webhook", "l'applicazione è sospesa"));
        }
        if store::count_pending(&tenant.db, webhook_id).await? >= MAX_PENDING as u64 {
            return Err(limit_reached(format!(
                "il webhook ha già {MAX_PENDING} consegne in attesa"
            )));
        }
        let delivery = store::reset_for_retry(&tenant.db, delivery_id).await?;
        Ok((app, webhook, delivery))
    })
    .await?;
    state.services.webhooks().queue().push(QueuedDelivery {
        due_ms: DateTime::now().timestamp_millis(),
        tenant: tenant.slug.as_str().to_string(),
        delivery_id: delivery.id.clone(),
        webhook_id: delivery.webhook_id.clone(),
    });
    let subject = format!(
        "{}; consegna {}",
        subject_of(&app.name, &webhook.id, &webhook.url),
        delivery.id
    );
    audit_webhook(
        state,
        tenant,
        actor,
        audit::WEBHOOK_DELIVERY_RETRY,
        (&webhook.id, &webhook.url),
        &subject,
    )
    .await;
    Ok(delivery_detail(delivery, numbers_visible))
}

// ---------------------------------------------------------------------------
// Reti interne della piattaforma (spec §13)
// ---------------------------------------------------------------------------

/// Reti interne aperte dalla piattaforma.
pub async fn webhook_networks(state: &AppState) -> Result<Vec<WebhookNetwork>, ServiceError> {
    Ok(store::load_networks(&state.mongo.control())
        .await?
        .into_iter()
        .map(|open| WebhookNetwork {
            network: open.network.to_string(),
            tenants: open.tenants,
        })
        .collect())
}

/// Ultimo indirizzo della rete.
fn last_address(network: &Cidr) -> IpAddr {
    match network.addr() {
        IpAddr::V4(addr) => {
            let host = u32::MAX
                .checked_shr(u32::from(network.prefix()))
                .unwrap_or(0);
            IpAddr::V4(Ipv4Addr::from(u32::from(addr) | host))
        }
        IpAddr::V6(addr) => {
            let host = u128::MAX
                .checked_shr(u32::from(network.prefix()))
                .unwrap_or(0);
            IpAddr::V6(Ipv6Addr::from(u128::from(addr) | host))
        }
    }
}

/// La rete sta tutta nella classe `internal` (§11.1): primo e ultimo indirizzo
/// di un blocco allineato bastano, perché le classi sono blocchi allineati.
fn check_internal(network: &Cidr) -> Result<(), ServiceError> {
    let classes = [classify(network.addr()), classify(last_address(network))];
    if classes.contains(&AddressClass::Forbidden) {
        Err(ServiceError::invalid(
            "networks",
            format!("la rete {network} non si apre mai"),
        ))
    } else if classes.contains(&AddressClass::Public) {
        Err(ServiceError::invalid(
            "networks",
            format!(
                "la rete {network} è pubblica o la tocca: una rete pubblica è già raggiungibile"
            ),
        ))
    } else {
        Ok(())
    }
}

/// Soggetto d'audit delle reti: `<rete> [<tenant>, …]` o `[tutti]`, separate
/// da `; `; `nessuna` per l'elenco vuoto.
fn networks_subject(networks: &[OpenNetwork]) -> String {
    if networks.is_empty() {
        return "nessuna".to_string();
    }
    networks
        .iter()
        .map(|open| match &open.tenants {
            Some(list) => format!("{} [{}]", open.network, list.join(", ")),
            None => format!("{} [tutti]", open.network),
        })
        .collect::<Vec<_>>()
        .join("; ")
}

/// Serializza le scritture delle reti: salvataggio e cache restano coerenti.
static NETWORKS_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Sostituisce l'elenco intero delle reti interne aperte (al più 50), valido
/// dalla connessione successiva. Ogni rete sta tutta nella classe `internal`,
/// senza doppioni; `tenants` non vuoto di slug esistenti, o `None` per tutti.
/// I bit dell'host si azzerano come per le reti della sicurezza.
pub async fn set_webhook_networks(
    state: &AppState,
    ctx: &super::security::PlatformCtx,
    networks: Vec<WebhookNetwork>,
) -> Result<Vec<WebhookNetwork>, ServiceError> {
    if networks.len() > MAX_NETWORKS {
        return Err(ServiceError::invalid("networks", "al più 50 reti"));
    }
    let known = yggdrasil_db::list_tenant_slugs(&state.mongo)
        .await
        .map_err(ServiceError::internal)?;
    let mut open_networks = Vec::with_capacity(networks.len());
    let mut seen = HashSet::new();
    for entry in networks {
        let network = Cidr::parse(entry.network.trim()).map_err(|_| {
            ServiceError::invalid(
                "networks",
                format!("rete non valida: {}", shorten(&entry.network)),
            )
        })?;
        check_internal(&network)?;
        if !seen.insert(network) {
            return Err(ServiceError::invalid(
                "networks",
                format!("rete ripetuta: {network}"),
            ));
        }
        let tenants = match entry.tenants {
            None => None,
            Some(list) if list.is_empty() => {
                return Err(ServiceError::invalid(
                    "networks",
                    format!("la rete {network} ha un elenco di tenant vuoto: usare null per tutti"),
                ));
            }
            Some(list) => {
                let mut slugs: Vec<String> = Vec::with_capacity(list.len());
                for slug in list {
                    if !known.contains(&slug) {
                        return Err(ServiceError::invalid(
                            "networks",
                            format!(
                                "la rete {network} nomina un tenant sconosciuto: {}",
                                shorten(&slug)
                            ),
                        ));
                    }
                    if !slugs.contains(&slug) {
                        slugs.push(slug);
                    }
                }
                Some(slugs)
            }
        };
        open_networks.push(OpenNetwork { network, tenants });
    }
    {
        let _guard = NETWORKS_LOCK.lock().await;
        store::save_networks(&state.mongo.control(), &open_networks).await?;
        state
            .services
            .webhooks()
            .set_networks(open_networks.clone());
    }
    if let Err(error) = platform_audit::record(
        &state.mongo.control(),
        &ctx.admin.0,
        platform_audit::WEBHOOKS_NETWORKS_SET,
        &networks_subject(&open_networks),
        ctx.ip,
    )
    .await
    {
        tracing::warn!(
            "audit di piattaforma non scritto ({}, utente {}): {error:?}",
            platform_audit::WEBHOOKS_NETWORKS_SET,
            ctx.admin.0
        );
    }
    webhook_networks(state).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use yggdrasil_acl::{Level, Module};

    const TENANT: &str = "acme";

    fn grant(module: Module, level: Level) -> GrantEntry {
        GrantEntry { module, level }
    }

    fn open(cidr: &str, tenants: Option<&[&str]>) -> OpenNetwork {
        OpenNetwork {
            network: Cidr::parse(cidr).unwrap(),
            tenants: tenants.map(|list| list.iter().map(|slug| slug.to_string()).collect()),
        }
    }

    fn url_error(raw: &str, networks: &[OpenNetwork]) -> String {
        match validate_url(raw, TENANT, networks) {
            Err(ServiceError::Invalid { field, message }) => {
                assert_eq!(field, "url", "{raw}");
                assert!(!message.is_empty());
                message
            }
            other => panic!("{raw}: atteso Invalid su url, trovato {other:?}"),
        }
    }

    fn events_error(events: &[&str], grants: &[GrantEntry]) -> String {
        let events: Vec<String> = events.iter().map(|name| name.to_string()).collect();
        match validate_events(&events, grants) {
            Err(ServiceError::Invalid { field, message }) => {
                assert_eq!(field, "events");
                message
            }
            other => panic!("atteso Invalid su events, trovato {other:?}"),
        }
    }

    #[test]
    fn url_rules() {
        let long = format!("https://x.example/{}", "a".repeat(2048));
        let messages = [
            url_error("/hooks/pbx", &[]),
            url_error("ftp://x.example/", &[]),
            url_error(&long, &[]),
            url_error("https://u:p@x.example/", &[]),
            url_error("https://x.example/#f", &[]),
            url_error("https://x.example:0/", &[]),
        ];
        // Un testo nostro per ciascuno, tutti diversi e mai la libreria.
        let distinct: HashSet<&String> = messages.iter().collect();
        assert_eq!(distinct.len(), messages.len(), "{messages:?}");
        assert!(messages[2].contains("2048"));
        assert!(messages[3].contains("utente e password"));
        assert!(messages[4].contains("frammento"));
        assert!(messages[5].contains("porta"));
        for message in &messages {
            assert!(!message.contains("relative"), "{message}");
        }
        let ok = validate_url("https://crm.example.com/hooks/pbx?k=1", TENANT, &[]).unwrap();
        assert_eq!(ok.as_str(), "https://crm.example.com/hooks/pbx?k=1");
        // Un IP pubblico letterale va bene in HTTPS.
        validate_url("https://8.8.8.8:8443/hook", TENANT, &[]).unwrap();
    }

    #[test]
    fn url_rejects_disguised_loopback() {
        for raw in [
            "https://localhost/",
            "https://LOCALHOST/",
            "https://localhost./",
            "https://foo.localhost/",
            "https://foo.localhost./hook",
            "https://127.0.0.1/",
            "https://[::1]/",
            "https://[::ffff:127.0.0.1]/",
            "https://[::ffff:a9fe:a9fe]/",
            "https://[64:ff9b::7f00:1]/",
            "https://0x7f.1/",
            "https://2130706433/",
            "https://169.254.169.254/latest/meta-data",
            "https://[fe80::1]/",
            "https://224.0.0.1/",
        ] {
            url_error(raw, &[]);
        }
        // Nemmeno con una rete aperta che sembrerebbe coprirli.
        let everything = [open("10.0.0.0/8", None)];
        for raw in ["https://127.0.0.1/", "https://[::ffff:127.0.0.1]/"] {
            url_error(raw, &everything);
        }
    }

    #[test]
    fn plain_http_rules() {
        // Senza reti aperte: mai in chiaro.
        for raw in [
            "http://crm.example.com/",
            "http://8.8.8.8/",
            "http://10.0.0.5/",
        ] {
            url_error(raw, &[]);
        }
        // Una rete aperta per un altro tenant non conta.
        url_error(
            "http://crm.example.com/",
            &[open("10.0.0.0/8", Some(&["beta"]))],
        );
        let networks = [open("10.0.0.0/8", Some(&["acme"]))];
        // Un nome: la regola vera è alla connessione.
        validate_url("http://crm.example.com/hook", TENANT, &networks).unwrap();
        // IP letterale: dentro la rete sì, fuori no, pubblico no.
        validate_url("http://10.1.2.3:8080/hook", TENANT, &networks).unwrap();
        url_error("http://192.168.1.5/", &networks);
        url_error("http://8.8.8.8/", &networks);
        // HTTPS verso una rete interna non aperta: no; aperta: sì.
        url_error("https://10.0.0.5/", &[]);
        url_error("https://192.168.1.5/", &networks);
        validate_url("https://10.0.0.5/", TENANT, &networks).unwrap();
        let all = [open("10.0.0.0/8", None)];
        validate_url("http://10.0.0.5/", TENANT, &all).unwrap();
    }

    #[test]
    fn events_unknown_duplicate_count_and_permission() {
        let calls = [grant(Module::ActiveCalls, Level::Elenco)];
        assert!(
            events_error(&["call.nope"], &calls)
                .starts_with("tipo di evento sconosciuto: call.nope")
        );
        assert!(events_error(&[""], &calls).starts_with("tipo di evento sconosciuto"));
        assert!(events_error(&["call.*", "call.*"], &calls).contains("ripetuto"));
        assert!(events_error(&[], &calls).contains("da 1 a 20"));
        let many: Vec<String> = (0..21).map(|n| format!("call.nope{n}")).collect();
        let many_refs: Vec<&str> = many.iter().map(String::as_str).collect();
        assert!(events_error(&many_refs, &calls).contains("da 1 a 20"));
        // Senza ActiveCalls: la famiglia e il tipo esatto non sono permessi.
        let presence = [grant(Module::Presence, Level::Elenco)];
        assert!(
            events_error(&["call.*"], &presence)
                .starts_with("l'applicazione non ha il permesso per call.*")
        );
        assert!(events_error(&["call.ended"], &[]).contains("permesso"));
        // `*` con un solo modulo permesso va bene, come scritto.
        let ok = validate_events(&["*".to_string()], &presence).unwrap();
        assert_eq!(ok, ["*"]);
        let twenty: Vec<String> = ["call.started", "call.*", "*"]
            .iter()
            .map(|n| n.to_string())
            .collect();
        assert_eq!(validate_events(&twenty, &calls).unwrap(), twenty);
    }

    #[test]
    fn view_status_and_previous_secret() {
        let now = DateTime::now();
        let later = DateTime::from_millis(now.timestamp_millis() + 60_000);
        let earlier = DateTime::from_millis(now.timestamp_millis() - 60_000);
        let doc = |enabled: bool, suspended: bool, prev: Option<DateTime>| WebhookDoc {
            id: "w".to_string(),
            app_id: "a".to_string(),
            url: "https://crm.example.com/h?k=1".to_string(),
            description: None,
            events: vec!["call.*".to_string()],
            enabled,
            secret: "whsec_x".to_string(),
            previous_secret: prev.map(|_| "whsec_y".to_string()),
            previous_secret_expires_at: prev,
            suspended_at: suspended.then_some(now),
            consecutive_failures: 0,
            last_success_at: None,
            last_failure_at: None,
            created_at: now,
            created_by: "u".to_string(),
            updated_at: now,
        };
        let calls = [grant(Module::ActiveCalls, Level::Elenco)];
        let view = |d| build_view(d, &calls, 3, now);
        assert_eq!(view(doc(true, false, None)).status, WebhookStatus::Active);
        assert_eq!(
            view(doc(false, false, None)).status,
            WebhookStatus::Disabled
        );
        // Sospeso vince su spento.
        assert_eq!(
            view(doc(false, true, None)).status,
            WebhookStatus::Suspended
        );
        assert_eq!(view(doc(true, true, None)).status, WebhookStatus::Suspended);
        assert_eq!(view(doc(true, false, None)).pending, 3);
        assert_eq!(
            view(doc(true, false, Some(later))).previous_secret_expires_at,
            Some(later)
        );
        assert_eq!(
            view(doc(true, false, Some(earlier))).previous_secret_expires_at,
            None
        );
        // Il `Debug` ha l'origine e non il resto dell'URL.
        let text = format!("{:?}", view(doc(true, false, None)));
        assert!(text.contains("https://crm.example.com"), "{text}");
        assert!(!text.contains("k=1"), "{text}");
    }

    #[test]
    fn networks_must_be_fully_internal() {
        let ok = |text: &str| check_internal(&Cidr::parse(text).unwrap());
        for text in [
            "10.0.0.0/8",
            "192.168.10.0/24",
            "172.16.0.0/12",
            "100.64.0.0/10",
            "fd00::/8",
            "10.1.2.3",
            "240.0.0.0/5",
        ] {
            ok(text).unwrap_or_else(|error| panic!("{text}: {error:?}"));
        }
        for text in [
            "127.0.0.0/8",
            "169.254.0.0/16",
            "0.0.0.0/0",
            "8.8.8.0/24",
            "10.0.0.0/7",
            "172.0.0.0/8",
            "240.0.0.0/4",
            "fe80::/10",
            "2001:4860::/32",
        ] {
            assert!(
                matches!(
                    ok(text),
                    Err(ServiceError::Invalid {
                        field: "networks",
                        ..
                    })
                ),
                "{text}"
            );
        }
    }

    #[test]
    fn networks_audit_subject() {
        assert_eq!(networks_subject(&[]), "nessuna");
        assert_eq!(
            networks_subject(&[
                open("10.0.0.0/8", Some(&["acme", "beta"])),
                open("192.168.0.0/16", None)
            ]),
            "10.0.0.0/8 [acme, beta]; 192.168.0.0/16 [tutti]"
        );
    }
}
