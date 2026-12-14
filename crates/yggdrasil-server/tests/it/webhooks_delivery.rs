//! Motore delle consegne dei webhook: smistamento degli eventi del
//! bus, tentativi con attese, chiusure prima dell'invio, sospensione, ripresa
//! dopo il riavvio, coda piena, prova sincrona e nuovo tentativo a mano.
//!
//! Destinatari axum locali su `127.0.0.1` con la politica dei test (loopback
//! ammesso, anche in chiaro); tempi accorciati con `set_timings`. Nessuna
//! richiesta verso Internet: gli indirizzi pubblici e interni dei casi
//! «definitivi» non vengono mai contattati.

use crate::config_v1::capture_logs;
use crate::users_service::{Fx, actor, add_user, fixture};

use std::collections::{HashMap, VecDeque};
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::Router;
use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::Response;
use hmac::{Hmac, Mac};
use mongodb::bson::{DateTime, Document, doc};
use serde_json::{Value, json};
use sha2::Sha256;
use tokio::task::JoinHandle;
use yggdrasil_acl::{GrantEntry, Level, Module};
use yggdrasil_auth::app_token::{APPLICATIONS_COLLECTION, ApplicationDoc};
use yggdrasil_auth::webhook::{
    AttemptDoc, DeliveryDoc, DeliveryKind, DeliveryStatus, EnvelopeView,
    WEBHOOK_DELIVERIES_COLLECTION, WEBHOOKS_COLLECTION, WebhookDoc,
};
use yggdrasil_server::AppState;
use yggdrasil_server::events::bus::{PublishedEvent, SnapshotChange, TenantEvent};
use yggdrasil_server::services::actor::Actor;
use yggdrasil_server::services::webhooks::{self, WebhookPatch};
use yggdrasil_server::services::{ServiceError, audit};
use yggdrasil_server::webhooks::net::DestinationPolicy;
use yggdrasil_server::webhooks::sign::{generate_secret, secret_key};
use yggdrasil_server::webhooks::worker::QueuedDelivery;
use yggdrasil_server::webhooks::{self as engine, WebhookTimings};

const NUMBER: &str = "+393331234567";

// ---------------------------------------------------------------------------
// Destinatario
// ---------------------------------------------------------------------------

#[derive(Clone, Copy)]
struct Reply {
    status: u16,
    retry_after: Option<&'static str>,
}

const OK: Reply = Reply {
    status: 200,
    retry_after: None,
};

fn status(status: u16) -> Reply {
    Reply {
        status,
        retry_after: None,
    }
}

#[derive(Clone)]
struct Seen {
    headers: HeaderMap,
    body: String,
    path: String,
    at: Instant,
}

impl Seen {
    fn header(&self, name: &str) -> String {
        self.headers
            .get(name)
            .map(|value| value.to_str().unwrap().to_string())
            .unwrap_or_default()
    }
}

#[derive(Default)]
struct ReceiverInner {
    seen: Mutex<Vec<Seen>>,
    script: Mutex<VecDeque<Reply>>,
    fallback: Mutex<Option<Reply>>,
    hold: Mutex<Duration>,
    open: AtomicUsize,
    max_open: AtomicUsize,
    /// Per percorso: (aperte adesso, massimo osservato).
    per_path: Mutex<HashMap<String, (usize, usize)>>,
}

/// Destinatario che registra ogni richiesta e risponde secondo un copione
/// (poi con la risposta di ripiego, 200 se non c'è), tenendo la richiesta
/// aperta per `hold`; misura le richieste contemporanee.
#[derive(Clone, Default)]
struct Receiver(Arc<ReceiverInner>);

impl Receiver {
    fn count(&self) -> usize {
        self.0.seen.lock().unwrap().len()
    }

    fn seen(&self) -> Vec<Seen> {
        self.0.seen.lock().unwrap().clone()
    }

    fn script(&self, replies: &[Reply]) {
        self.0
            .script
            .lock()
            .unwrap()
            .extend(replies.iter().copied());
    }

    fn always(&self, reply: Reply) {
        *self.0.fallback.lock().unwrap() = Some(reply);
    }

    fn hold(&self, hold: Duration) {
        *self.0.hold.lock().unwrap() = hold;
    }

    fn max_open(&self) -> usize {
        self.0.max_open.load(Ordering::SeqCst)
    }

    fn per_path_max(&self) -> HashMap<String, usize> {
        self.0
            .per_path
            .lock()
            .unwrap()
            .iter()
            .map(|(path, (_, max))| (path.clone(), *max))
            .collect()
    }
}

async fn answer(State(receiver): State<Receiver>, request: Request) -> Response {
    let (parts, body) = request.into_parts();
    let bytes = axum::body::to_bytes(body, usize::MAX).await.unwrap();
    let path = parts.uri.path().to_string();
    let inner = &receiver.0;
    let open = inner.open.fetch_add(1, Ordering::SeqCst) + 1;
    inner.max_open.fetch_max(open, Ordering::SeqCst);
    {
        let mut per_path = inner.per_path.lock().unwrap();
        let entry = per_path.entry(path.clone()).or_default();
        entry.0 += 1;
        entry.1 = entry.1.max(entry.0);
    }
    inner.seen.lock().unwrap().push(Seen {
        headers: parts.headers,
        body: String::from_utf8(bytes.to_vec()).unwrap(),
        path: path.clone(),
        at: Instant::now(),
    });
    let hold = *inner.hold.lock().unwrap();
    if !hold.is_zero() {
        tokio::time::sleep(hold).await;
    }
    let reply = inner
        .script
        .lock()
        .unwrap()
        .pop_front()
        .or(*inner.fallback.lock().unwrap())
        .unwrap_or(OK);
    inner.open.fetch_sub(1, Ordering::SeqCst);
    if let Some(entry) = inner.per_path.lock().unwrap().get_mut(&path) {
        entry.0 -= 1;
    }
    let mut response = Response::builder().status(StatusCode::from_u16(reply.status).unwrap());
    if let Some(wait) = reply.retry_after {
        response = response.header("retry-after", wait);
    }
    response.body(Body::from("ok")).unwrap()
}

async fn receiver() -> (SocketAddr, Receiver) {
    let receiver = Receiver::default();
    let app = Router::new().fallback(answer).with_state(receiver.clone());
    let listener = tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .await
        .unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    (addr, receiver)
}

fn hook_url(addr: SocketAddr, path: &str) -> String {
    format!("http://127.0.0.1:{}/{path}?k=f4kquery", addr.port())
}

fn origin_of(addr: SocketAddr) -> String {
    format!("http://127.0.0.1:{}", addr.port())
}

fn hmac_of(secret: &str, id: &str, timestamp: &str, body: &str) -> String {
    use base64::Engine;
    let key = secret_key(secret).unwrap();
    let mut mac = Hmac::<Sha256>::new_from_slice(&key).unwrap();
    mac.update(format!("{id}.{timestamp}.{body}").as_bytes());
    format!(
        "v1,{}",
        base64::engine::general_purpose::STANDARD.encode(mac.finalize().into_bytes())
    )
}

// ---------------------------------------------------------------------------
// Stato, dati e motore
// ---------------------------------------------------------------------------

fn fast() -> WebhookTimings {
    WebhookTimings {
        schedule: [Duration::from_millis(20); 7],
        jitter: 0.0,
        connect: Duration::from_millis(500),
        request: Duration::from_secs(4),
        refresh: Duration::from_millis(300),
        tenant_recheck: Duration::from_millis(200),
        ..WebhookTimings::default()
    }
}

fn prepare(state: &AppState, timings: WebhookTimings) {
    let shared = state.services.webhooks();
    shared.set_policy(DestinationPolicy {
        allow_loopback: true,
        ..Default::default()
    });
    shared.set_timings(timings);
}

fn start(state: &AppState) -> JoinHandle<()> {
    tokio::spawn(engine::run(state.clone()))
}

async fn stop(state: &AppState, handle: JoinHandle<()>) {
    state.shutdown.cancel();
    tokio::time::timeout(Duration::from_secs(15), handle)
        .await
        .expect("il motore si ferma con lo spegnimento")
        .unwrap();
}

fn grant(module: Module, level: Level) -> GrantEntry {
    GrantEntry { module, level }
}

const CALLS: &[(Module, Level)] = &[(Module::ActiveCalls, Level::Elenco)];

async fn insert_app(fx: &Fx, grants: &[(Module, Level)], active: bool) -> String {
    let id = uuid::Uuid::new_v4().to_string();
    fx.tenant
        .db
        .collection::<ApplicationDoc>(APPLICATIONS_COLLECTION)
        .insert_one(ApplicationDoc {
            id: id.clone(),
            name: format!("App {}", &id[..8]),
            description: None,
            grants: grants.iter().map(|(m, l)| grant(*m, *l)).collect(),
            active,
            created_at: DateTime::now(),
            updated_at: DateTime::now(),
            created_by: "prova".to_string(),
        })
        .await
        .unwrap();
    id
}

/// Webhook acceso scritto a mano; restituisce id e segreto.
async fn insert_webhook(fx: &Fx, app_id: &str, url: &str, events: &[&str]) -> (String, String) {
    let id = uuid::Uuid::new_v4().to_string();
    let secret = generate_secret();
    let now = DateTime::now();
    fx.tenant
        .db
        .collection::<WebhookDoc>(WEBHOOKS_COLLECTION)
        .insert_one(WebhookDoc {
            id: id.clone(),
            app_id: app_id.to_string(),
            url: url.to_string(),
            description: None,
            events: events.iter().map(|e| e.to_string()).collect(),
            enabled: true,
            secret: secret.clone(),
            previous_secret: None,
            previous_secret_expires_at: None,
            suspended_at: None,
            consecutive_failures: 0,
            last_success_at: None,
            last_failure_at: None,
            created_at: now,
            created_by: "prova".to_string(),
            updated_at: now,
        })
        .await
        .unwrap();
    (id, secret)
}

async fn set_webhook(fx: &Fx, id: &str, set: Document) {
    fx.tenant
        .db
        .collection::<Document>(WEBHOOKS_COLLECTION)
        .update_one(doc! { "_id": id }, doc! { "$set": set })
        .await
        .unwrap();
    fx.state
        .services
        .webhooks()
        .registry()
        .invalidate(fx.tenant.slug.as_str());
}

async fn set_app(fx: &Fx, id: &str, set: Document) {
    fx.tenant
        .db
        .collection::<Document>(APPLICATIONS_COLLECTION)
        .update_one(doc! { "_id": id }, doc! { "$set": set })
        .await
        .unwrap();
    fx.state
        .services
        .webhooks()
        .registry()
        .invalidate(fx.tenant.slug.as_str());
}

fn later(offset: Duration) -> DateTime {
    DateTime::from_millis(DateTime::now().timestamp_millis() + offset.as_millis() as i64)
}

#[allow(clippy::too_many_arguments)]
fn delivery_doc(
    webhook_id: &str,
    app_id: &str,
    kind: DeliveryKind,
    event_type: &str,
    view: EnvelopeView,
    status: DeliveryStatus,
    next_attempt_at: Option<DateTime>,
) -> DeliveryDoc {
    let id = uuid::Uuid::new_v4().to_string();
    let body = json!({
        "id": "boot-1",
        "type": event_type,
        "at": "2026-12-13T10:00:00Z",
        "tenant": "acme",
        "data": {"call": {"caller": {"number": if view == EnvelopeView::Full {
            NUMBER
        } else {
            "+39333*****67"
        }}}},
    })
    .to_string();
    DeliveryDoc {
        id,
        webhook_id: webhook_id.to_string(),
        app_id: app_id.to_string(),
        kind,
        event_id: (kind == DeliveryKind::Event).then(|| "boot-1".to_string()),
        event_type: event_type.to_string(),
        view,
        body,
        status,
        error: None,
        attempts: Vec::new(),
        schedule_step: 0,
        next_attempt_at,
        created_at: DateTime::now(),
        completed_at: None,
    }
}

async fn insert_docs(fx: &Fx, docs: &[DeliveryDoc]) {
    fx.tenant
        .db
        .collection::<DeliveryDoc>(WEBHOOK_DELIVERIES_COLLECTION)
        .insert_many(docs)
        .await
        .unwrap();
}

/// Consegna `pending` scaduta adesso, con la busta mascherata.
async fn insert_pending(fx: &Fx, webhook_id: &str, app_id: &str) -> String {
    let doc = delivery_doc(
        webhook_id,
        app_id,
        DeliveryKind::Event,
        "call.started",
        EnvelopeView::Masked,
        DeliveryStatus::Pending,
        Some(DateTime::now()),
    );
    insert_docs(fx, std::slice::from_ref(&doc)).await;
    doc.id
}

/// Mette in coda una consegna già scritta (il motore è già partito).
fn enqueue(fx: &Fx, delivery_id: &str, webhook_id: &str) {
    fx.state.services.webhooks().queue().push(QueuedDelivery {
        due_ms: DateTime::now().timestamp_millis(),
        tenant: "acme".to_string(),
        delivery_id: delivery_id.to_string(),
        webhook_id: webhook_id.to_string(),
    });
}

async fn delivery(fx: &Fx, id: &str) -> Option<DeliveryDoc> {
    fx.tenant
        .db
        .collection::<DeliveryDoc>(WEBHOOK_DELIVERIES_COLLECTION)
        .find_one(doc! { "_id": id })
        .await
        .unwrap()
}

async fn deliveries_of(fx: &Fx, webhook_id: &str) -> Vec<DeliveryDoc> {
    use futures::TryStreamExt;
    fx.tenant
        .db
        .collection::<DeliveryDoc>(WEBHOOK_DELIVERIES_COLLECTION)
        .find(doc! { "webhook_id": webhook_id })
        .sort(doc! { "created_at": 1 })
        .await
        .unwrap()
        .try_collect()
        .await
        .unwrap()
}

async fn webhook(fx: &Fx, id: &str) -> Option<WebhookDoc> {
    fx.tenant
        .db
        .collection::<WebhookDoc>(WEBHOOKS_COLLECTION)
        .find_one(doc! { "_id": id })
        .await
        .unwrap()
}

const PATIENCE: Duration = Duration::from_secs(20);

async fn wait_status(fx: &Fx, id: &str, status: DeliveryStatus) -> DeliveryDoc {
    let until = Instant::now() + PATIENCE;
    loop {
        let found = delivery(fx, id).await;
        if let Some(found) = &found
            && found.status == status
        {
            return found.clone();
        }
        assert!(
            Instant::now() < until,
            "consegna {id}: attesa {status:?}, trovata {found:?}"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

async fn wait_deliveries(fx: &Fx, webhook_id: &str, count: usize) -> Vec<DeliveryDoc> {
    let until = Instant::now() + PATIENCE;
    loop {
        let found = deliveries_of(fx, webhook_id).await;
        if found.len() >= count {
            return found;
        }
        assert!(
            Instant::now() < until,
            "webhook {webhook_id}: attese {count} consegne, trovate {}",
            found.len()
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

async fn wait_requests(receiver: &Receiver, count: usize) {
    let until = Instant::now() + PATIENCE;
    while receiver.count() < count {
        assert!(
            Instant::now() < until,
            "attese {count} richieste, arrivate {}",
            receiver.count()
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

async fn wait_webhook<F: Fn(&WebhookDoc) -> bool>(
    fx: &Fx,
    id: &str,
    what: &str,
    test: F,
) -> WebhookDoc {
    let until = Instant::now() + PATIENCE;
    loop {
        let found = webhook(fx, id).await.unwrap();
        if test(&found) {
            return found;
        }
        assert!(Instant::now() < until, "webhook {id}: {what}: {found:?}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

fn event(tenant: &str, kind: &'static str) -> TenantEvent {
    TenantEvent {
        tenant: tenant.to_string(),
        kind,
        at_ms: 1_796_000_000_000,
        full: json!({"call": {"id": "1.1", "caller": {"number": NUMBER}}}),
        masked: json!({"call": {"id": "1.1", "caller": {"number": "+39333*****67"}}}),
        snapshot: SnapshotChange::None,
    }
}

fn publish(fx: &Fx, event: TenantEvent) -> Arc<PublishedEvent> {
    fx.state.services.events().publish(event)
}

async fn admin(fx: &Fx) -> Actor {
    let id = add_user(fx, "admin", &["tenant-admin"]).await;
    actor(fx, &id).await
}

async fn audit_of(fx: &Fx, action: &str) -> Vec<audit::AuditEntry> {
    audit::list(&fx.tenant.db)
        .await
        .unwrap()
        .into_iter()
        .filter(|entry| entry.action == action)
        .collect()
}

fn attempt(status_code: Option<u16>, error: Option<&str>) -> AttemptDoc {
    AttemptDoc {
        at: DateTime::now(),
        duration_ms: 5,
        status_code,
        error: error.map(str::to_string),
    }
}

// ---------------------------------------------------------------------------
// Smistamento e consegna
// ---------------------------------------------------------------------------

#[tokio::test]
async fn event_delivered_signed() {
    let fx = fixture().await;
    prepare(&fx.state, fast());
    let (addr, rx) = receiver().await;
    let app = insert_app(&fx, CALLS, true).await;
    let (wh, secret) = insert_webhook(&fx, &app, &hook_url(addr, "hook"), &["call.*"]).await;
    let handle = start(&fx.state);

    let published = publish(&fx, event("acme", "call.started"));
    let list = wait_deliveries(&fx, &wh, 1).await;
    let done = wait_status(&fx, &list[0].id, DeliveryStatus::Delivered).await;
    assert_eq!(rx.count(), 1);
    let seen = &rx.seen()[0];
    // La busta è la stringa del bus, senza trasformazioni.
    assert_eq!(seen.body, &*published.masked);
    assert_eq!(seen.path, "/hook");
    assert_eq!(seen.header("webhook-id"), done.id);
    assert_eq!(seen.header("yggdrasil-attempt"), "1");
    assert_eq!(seen.header("yggdrasil-event"), "call.started");
    assert_eq!(seen.header("content-type"), "application/json");
    let timestamp = seen.header("webhook-timestamp");
    assert_eq!(
        seen.header("webhook-signature"),
        hmac_of(&secret, &done.id, &timestamp, &seen.body)
    );
    assert_eq!(done.kind, DeliveryKind::Event);
    assert_eq!(done.view, EnvelopeView::Masked);
    assert_eq!(done.event_id.as_deref(), Some(published.id.as_str()));
    assert_eq!(done.event_type, "call.started");
    assert_eq!(done.body, &*published.masked);
    assert_eq!(done.attempts.len(), 1);
    assert_eq!(done.attempts[0].status_code, Some(200));
    assert_eq!(done.attempts[0].error, None);
    assert!(done.completed_at.is_some());
    assert!(done.next_attempt_at.is_none());
    // I contatori si scrivono subito dopo il tentativo.
    let after = wait_webhook(&fx, &wh, "riuscita", |w| w.last_success_at.is_some()).await;
    assert_eq!(after.consecutive_failures, 0);
    stop(&fx.state, handle).await;
}

#[tokio::test]
async fn full_view_with_personal_data() {
    let fx = fixture().await;
    prepare(&fx.state, fast());
    let (addr, rx) = receiver().await;
    let app = insert_app(
        &fx,
        &[
            (Module::ActiveCalls, Level::Elenco),
            (Module::PersonalData, Level::Lettura),
        ],
        true,
    )
    .await;
    let (wh, _) = insert_webhook(&fx, &app, &hook_url(addr, "hook"), &["call.*"]).await;
    let handle = start(&fx.state);

    let published = publish(&fx, event("acme", "call.started"));
    let list = wait_deliveries(&fx, &wh, 1).await;
    let done = wait_status(&fx, &list[0].id, DeliveryStatus::Delivered).await;
    assert_eq!(done.view, EnvelopeView::Full);
    assert_eq!(rx.seen()[0].body, &*published.full);
    assert!(rx.seen()[0].body.contains(NUMBER));
    stop(&fx.state, handle).await;
}

#[tokio::test]
async fn other_tenant_never_delivered() {
    let fx = fixture().await;
    prepare(&fx.state, fast());
    let (addr, rx) = receiver().await;
    let app = insert_app(&fx, CALLS, true).await;
    let (wh, _) = insert_webhook(&fx, &app, &hook_url(addr, "hook"), &["call.*"]).await;
    let handle = start(&fx.state);

    publish(&fx, event("beta", "call.started"));
    // Lo smistamento va in ordine: quando arriva l'evento di acme quello di
    // beta è già passato.
    let ours = publish(&fx, event("acme", "call.started"));
    let list = wait_deliveries(&fx, &wh, 1).await;
    wait_status(&fx, &list[0].id, DeliveryStatus::Delivered).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    let list = deliveries_of(&fx, &wh).await;
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].event_id.as_deref(), Some(ours.id.as_str()));
    assert_eq!(rx.count(), 1);
    stop(&fx.state, handle).await;
}

#[tokio::test]
async fn type_not_subscribed_or_not_permitted_creates_nothing() {
    let fx = fixture().await;
    prepare(&fx.state, fast());
    let (addr, rx) = receiver().await;
    let calls = insert_app(&fx, CALLS, true).await;
    let (subscribed, _) = insert_webhook(&fx, &calls, &hook_url(addr, "a"), &["call.*"]).await;
    // Sottoscritto alla presenza ma senza il permesso.
    let no_presence = insert_app(&fx, CALLS, true).await;
    let (presence, _) = insert_webhook(
        &fx,
        &no_presence,
        &hook_url(addr, "b"),
        &["presence.changed"],
    )
    .await;
    // Sottoscritto alle chiamate ma senza `ActiveCalls`.
    let no_calls = insert_app(&fx, &[(Module::Presence, Level::Elenco)], true).await;
    let (calls_denied, _) = insert_webhook(&fx, &no_calls, &hook_url(addr, "c"), &["call.*"]).await;
    let handle = start(&fx.state);

    publish(&fx, event("acme", "presence.changed"));
    publish(&fx, event("acme", "call.started"));
    let list = wait_deliveries(&fx, &subscribed, 1).await;
    wait_status(&fx, &list[0].id, DeliveryStatus::Delivered).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(deliveries_of(&fx, &subscribed).await.len(), 1);
    assert_eq!(list[0].event_type, "call.started");
    assert!(deliveries_of(&fx, &presence).await.is_empty());
    assert!(deliveries_of(&fx, &calls_denied).await.is_empty());
    assert_eq!(rx.count(), 1);
    assert_eq!(rx.seen()[0].path, "/a");
    stop(&fx.state, handle).await;
}

// ---------------------------------------------------------------------------
// Tentativi
// ---------------------------------------------------------------------------

#[tokio::test]
async fn retries_503_then_200() {
    let fx = fixture().await;
    let mut timings = fast();
    // Più di un secondo: la marca temporale (in secondi) cambia.
    timings.schedule[0] = Duration::from_millis(1100);
    prepare(&fx.state, timings);
    let (addr, rx) = receiver().await;
    rx.script(&[status(503)]);
    let app = insert_app(&fx, CALLS, true).await;
    let (wh, secret) = insert_webhook(&fx, &app, &hook_url(addr, "hook"), &["call.*"]).await;
    let handle = start(&fx.state);

    publish(&fx, event("acme", "call.started"));
    let list = wait_deliveries(&fx, &wh, 1).await;
    let done = wait_status(&fx, &list[0].id, DeliveryStatus::Delivered).await;
    let seen = rx.seen();
    assert_eq!(seen.len(), 2);
    for (n, request) in seen.iter().enumerate() {
        assert_eq!(request.header("webhook-id"), done.id);
        assert_eq!(request.header("yggdrasil-attempt"), (n + 1).to_string());
        let timestamp = request.header("webhook-timestamp");
        assert_eq!(
            request.header("webhook-signature"),
            hmac_of(&secret, &done.id, &timestamp, &request.body)
        );
    }
    let first: i64 = seen[0].header("webhook-timestamp").parse().unwrap();
    let second: i64 = seen[1].header("webhook-timestamp").parse().unwrap();
    assert!(second > first, "marca temporale nuova: {first} {second}");
    assert_eq!(done.attempts.len(), 2);
    assert_eq!(done.attempts[0].status_code, Some(503));
    assert_eq!(done.attempts[0].error.as_deref(), Some("http_status"));
    assert_eq!(done.attempts[1].status_code, Some(200));
    assert_eq!(done.attempts[1].error, None);
    stop(&fx.state, handle).await;
}

#[tokio::test]
async fn retry_after_respected() {
    let fx = fixture().await;
    prepare(&fx.state, fast());
    let (addr, rx) = receiver().await;
    rx.script(&[Reply {
        status: 503,
        retry_after: Some("1"),
    }]);
    let app = insert_app(&fx, CALLS, true).await;
    let (wh, _) = insert_webhook(&fx, &app, &hook_url(addr, "hook"), &["call.*"]).await;
    let handle = start(&fx.state);

    publish(&fx, event("acme", "call.started"));
    let list = wait_deliveries(&fx, &wh, 1).await;
    wait_status(&fx, &list[0].id, DeliveryStatus::Delivered).await;
    let seen = rx.seen();
    assert_eq!(seen.len(), 2);
    let gap = seen[1].at - seen[0].at;
    assert!(gap >= Duration::from_millis(950), "attesa {gap:?}");
    stop(&fx.state, handle).await;
}

#[tokio::test]
async fn blocked_and_insecure_are_final() {
    let fx = fixture().await;
    prepare(&fx.state, fast());
    let app = insert_app(&fx, CALLS, true).await;
    // Interno non aperto e pubblico in chiaro: nessuna connessione parte.
    let (blocked, _) =
        insert_webhook(&fx, &app, "https://10.0.0.1/hook?k=f4kquery", &["call.*"]).await;
    let (insecure, _) =
        insert_webhook(&fx, &app, "http://8.8.8.8/hook?k=f4kquery", &["call.*"]).await;
    let blocked_delivery = insert_pending(&fx, &blocked, &app).await;
    let insecure_delivery = insert_pending(&fx, &insecure, &app).await;
    let handle = start(&fx.state);

    for (id, wh, code) in [
        (&blocked_delivery, &blocked, "blocked_address"),
        (&insecure_delivery, &insecure, "insecure_url"),
    ] {
        let done = wait_status(&fx, id, DeliveryStatus::Failed).await;
        assert_eq!(done.attempts.len(), 1, "{code}");
        assert_eq!(done.attempts[0].error.as_deref(), Some(code));
        assert_eq!(done.attempts[0].status_code, None);
        assert!(done.completed_at.is_some());
        let after = wait_webhook(&fx, wh, "fallita", |w| w.last_failure_at.is_some()).await;
        assert_eq!(after.consecutive_failures, 1);
    }
    stop(&fx.state, handle).await;
}

// ---------------------------------------------------------------------------
// Chiusure prima dell'invio
// ---------------------------------------------------------------------------

#[tokio::test]
async fn permission_lost_cancels_forbidden() {
    let fx = fixture().await;
    prepare(&fx.state, fast());
    let (addr, rx) = receiver().await;
    // La consegna `full` è nata quando l'applicazione vedeva i numeri; ora
    // `PersonalData` non c'è più.
    let app = insert_app(&fx, CALLS, true).await;
    let (wh, _) = insert_webhook(&fx, &app, &hook_url(addr, "hook"), &["call.*"]).await;
    let full = delivery_doc(
        &wh,
        &app,
        DeliveryKind::Event,
        "call.started",
        EnvelopeView::Full,
        DeliveryStatus::Pending,
        Some(DateTime::now()),
    );
    // Un tipo non più sottoscritto né permesso.
    let other_type = delivery_doc(
        &wh,
        &app,
        DeliveryKind::Event,
        "presence.changed",
        EnvelopeView::Masked,
        DeliveryStatus::Pending,
        Some(DateTime::now()),
    );
    insert_docs(&fx, &[full.clone(), other_type.clone()]).await;
    let masked = insert_pending(&fx, &wh, &app).await;
    let handle = start(&fx.state);

    for id in [&full.id, &other_type.id] {
        let done = wait_status(&fx, id, DeliveryStatus::Cancelled).await;
        assert_eq!(done.error.as_deref(), Some("forbidden"));
        assert!(done.attempts.is_empty());
        assert!(done.completed_at.is_some());
    }
    wait_status(&fx, &masked, DeliveryStatus::Delivered).await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(rx.count(), 1);
    assert!(!rx.seen()[0].body.contains(NUMBER));
    // Le chiusure non contano.
    let after = webhook(&fx, &wh).await.unwrap();
    assert_eq!(after.consecutive_failures, 0);
    assert!(after.last_failure_at.is_none());
    stop(&fx.state, handle).await;
}

#[tokio::test]
async fn app_suspended_cancels() {
    let fx = fixture().await;
    prepare(&fx.state, fast());
    let (addr, rx) = receiver().await;
    let app = insert_app(&fx, CALLS, false).await;
    let (wh, _) = insert_webhook(&fx, &app, &hook_url(addr, "hook"), &["call.*"]).await;
    let pending = insert_pending(&fx, &wh, &app).await;
    let handle = start(&fx.state);

    let done = wait_status(&fx, &pending, DeliveryStatus::Cancelled).await;
    assert_eq!(done.error.as_deref(), Some("application_disabled"));
    assert!(done.attempts.is_empty());
    // Nessuna consegna nuova per un'applicazione sospesa.
    publish(&fx, event("acme", "call.started"));
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(deliveries_of(&fx, &wh).await.len(), 1);
    assert_eq!(rx.count(), 0);
    stop(&fx.state, handle).await;
}

#[tokio::test]
async fn disabled_and_deleted_webhooks() {
    let fx = fixture().await;
    prepare(&fx.state, fast());
    let (addr, rx) = receiver().await;
    let app = insert_app(&fx, CALLS, true).await;
    let (disabled, _) = insert_webhook(&fx, &app, &hook_url(addr, "spento"), &["call.*"]).await;
    set_webhook(&fx, &disabled, doc! { "enabled": false }).await;
    let (suspended, _) = insert_webhook(&fx, &app, &hook_url(addr, "sospeso"), &["call.*"]).await;
    set_webhook(&fx, &suspended, doc! { "suspended_at": DateTime::now() }).await;
    let (missing, _) = insert_webhook(&fx, &app, &hook_url(addr, "sparito"), &["call.*"]).await;
    let (alive, _) = insert_webhook(&fx, &app, &hook_url(addr, "vivo"), &["call.*"]).await;
    let on_disabled = insert_pending(&fx, &disabled, &app).await;
    let on_suspended = insert_pending(&fx, &suspended, &app).await;
    // Consegna orfana: il webhook non c'è più.
    let orphan = insert_pending(&fx, &missing, &app).await;
    fx.tenant
        .db
        .collection::<Document>(WEBHOOKS_COLLECTION)
        .delete_one(doc! { "_id": &missing })
        .await
        .unwrap();
    // Una consegna già chiusa (spento e riacceso) con una voce rimasta in
    // coda, e una voce di una consegna che non esiste più.
    let mut closed = delivery_doc(
        &alive,
        &app,
        DeliveryKind::Event,
        "call.started",
        EnvelopeView::Masked,
        DeliveryStatus::Cancelled,
        None,
    );
    closed.error = Some("webhook_disabled".to_string());
    let closed_at = DateTime::from_millis(1_700_000_000_000);
    closed.completed_at = Some(closed_at);
    insert_docs(&fx, std::slice::from_ref(&closed)).await;
    let ghost = uuid::Uuid::new_v4().to_string();
    enqueue(&fx, &closed.id, &alive);
    enqueue(&fx, &ghost, &alive);
    let handle = start(&fx.state);

    for (id, code) in [
        (&on_disabled, "webhook_disabled"),
        (&on_suspended, "webhook_suspended"),
        (&orphan, "webhook_missing"),
    ] {
        let done = wait_status(&fx, id, DeliveryStatus::Cancelled).await;
        assert_eq!(done.error.as_deref(), Some(code));
        assert!(done.attempts.is_empty(), "{code}");
    }
    // La consegna viva passa; le due voci stantie si scartano senza scritture.
    let sentinel = insert_pending(&fx, &alive, &app).await;
    enqueue(&fx, &sentinel, &alive);
    wait_status(&fx, &sentinel, DeliveryStatus::Delivered).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(delivery(&fx, &ghost).await.is_none());
    let still = delivery(&fx, &closed.id).await.unwrap();
    assert_eq!(still.status, DeliveryStatus::Cancelled);
    assert_eq!(still.completed_at, Some(closed_at));
    assert!(still.attempts.is_empty());
    assert_eq!(rx.count(), 1);
    assert_eq!(rx.seen()[0].path, "/vivo");
    // Nessun webhook nuovo al posto di quello sparito.
    assert!(webhook(&fx, &missing).await.is_none());
    stop(&fx.state, handle).await;
}

#[tokio::test]
async fn tenant_inactive_waits() {
    let fx = fixture().await;
    prepare(&fx.state, fast());
    let (addr, rx) = receiver().await;
    let app = insert_app(&fx, CALLS, true).await;
    let (wh, _) = insert_webhook(&fx, &app, &hook_url(addr, "hook"), &["call.*"]).await;
    let tenants = fx.state.mongo.control().collection::<Document>("tenants");
    tenants
        .update_one(
            doc! { "_id": "acme" },
            doc! { "$set": { "status": "suspended" } },
        )
        .await
        .unwrap();
    let pending = insert_pending(&fx, &wh, &app).await;
    let handle = start(&fx.state);

    tokio::time::sleep(Duration::from_millis(700)).await;
    assert_eq!(rx.count(), 0);
    let waiting = delivery(&fx, &pending).await.unwrap();
    assert_eq!(waiting.status, DeliveryStatus::Pending);
    assert!(waiting.attempts.is_empty());
    assert_eq!(waiting.schedule_step, 0);

    tenants
        .update_one(
            doc! { "_id": "acme" },
            doc! { "$set": { "status": "active" } },
        )
        .await
        .unwrap();
    let done = wait_status(&fx, &pending, DeliveryStatus::Delivered).await;
    assert_eq!(done.attempts.len(), 1);
    assert_eq!(rx.seen()[0].header("yggdrasil-attempt"), "1");
    stop(&fx.state, handle).await;
}

// ---------------------------------------------------------------------------
// Sospensione
// ---------------------------------------------------------------------------

#[tokio::test]
async fn suspends_after_ten_failures() {
    let fx = fixture().await;
    // Nessuna rilettura periodica durante il test: la cache deve sapere della
    // sospensione dall'`invalidate` dopo la chiusura, non dal giro di
    // `refresh`.
    prepare(
        &fx.state,
        WebhookTimings {
            refresh: Duration::from_secs(600),
            ..fast()
        },
    );
    let admin = admin(&fx).await;
    let (addr, rx) = receiver().await;
    rx.always(status(500));
    let app = insert_app(&fx, CALLS, true).await;
    let (wh, _) = insert_webhook(&fx, &app, &hook_url(addr, "hook"), &["call.*"]).await;
    let handle = start(&fx.state);

    // Nove consegne fallite: non basta.
    let mut first = Vec::new();
    for _ in 0..9 {
        let id = insert_pending(&fx, &wh, &app).await;
        enqueue(&fx, &id, &wh);
        first.push(id);
    }
    for id in &first {
        let done = wait_status(&fx, id, DeliveryStatus::Failed).await;
        assert_eq!(done.attempts.len(), 8);
    }
    let after = wait_webhook(&fx, &wh, "nove fallite", |w| w.consecutive_failures == 9).await;
    assert!(after.suspended_at.is_none());
    assert!(after.last_failure_at.is_some());
    // Una prova fallita non conta.
    let ping = webhooks::ping_webhook(&fx.state, &fx.tenant, &admin, &app, &wh)
        .await
        .unwrap();
    assert_eq!(ping.summary.status, DeliveryStatus::Failed);
    assert_eq!(webhook(&fx, &wh).await.unwrap().consecutive_failures, 9);

    // Una consegnata azzera il conto.
    rx.always(OK);
    let good = insert_pending(&fx, &wh, &app).await;
    enqueue(&fx, &good, &wh);
    wait_status(&fx, &good, DeliveryStatus::Delivered).await;
    let after = wait_webhook(&fx, &wh, "azzerato", |w| w.consecutive_failures == 0).await;
    assert!(after.last_success_at.is_some());

    // Dieci di fila: sospeso, le `pending` cancellate.
    rx.always(status(500));
    let far = delivery_doc(
        &wh,
        &app,
        DeliveryKind::Event,
        "call.started",
        EnvelopeView::Masked,
        DeliveryStatus::Pending,
        Some(later(Duration::from_secs(3600))),
    );
    insert_docs(&fx, std::slice::from_ref(&far)).await;
    let mut second = Vec::new();
    for _ in 0..10 {
        let id = insert_pending(&fx, &wh, &app).await;
        enqueue(&fx, &id, &wh);
        second.push(id);
    }
    let suspended = wait_webhook(&fx, &wh, "sospeso", |w| w.suspended_at.is_some()).await;
    assert_eq!(suspended.consecutive_failures, 10);
    for id in &second {
        wait_status(&fx, id, DeliveryStatus::Failed).await;
    }
    let cancelled = wait_status(&fx, &far.id, DeliveryStatus::Cancelled).await;
    assert_eq!(cancelled.error.as_deref(), Some("webhook_suspended"));
    let entries = audit_of(&fx, audit::WEBHOOK_SUSPEND).await;
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].user, audit::SYSTEM_ACTOR);
    assert!(entries[0].subject.contains(&wh), "{}", entries[0].subject);
    assert!(
        entries[0].subject.contains(&origin_of(addr)),
        "{}",
        entries[0].subject
    );
    assert!(!entries[0].subject.contains("f4kquery"));

    // La cache sa subito della sospensione: nessuna richiesta dopo.
    let requests = rx.count();
    let known = deliveries_of(&fx, &wh).await.len();
    publish(&fx, event("acme", "call.started"));
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(rx.count(), requests);
    assert_eq!(deliveries_of(&fx, &wh).await.len(), known);
    stop(&fx.state, handle).await;
}

// ---------------------------------------------------------------------------
// Riavvio, coda piena
// ---------------------------------------------------------------------------

#[tokio::test]
async fn resume_after_restart() {
    let fx = fixture().await;
    let mut timings = fast();
    timings.schedule[0] = Duration::from_millis(1500);
    prepare(&fx.state, timings);
    let (addr, rx) = receiver().await;
    rx.script(&[status(503)]);
    let app = insert_app(&fx, CALLS, true).await;
    let (wh, _) = insert_webhook(&fx, &app, &hook_url(addr, "hook"), &["call.*"]).await;
    let pending = insert_pending(&fx, &wh, &app).await;
    let first = start(&fx.state);
    wait_requests(&rx, 1).await;
    let until = Instant::now() + PATIENCE;
    while delivery(&fx, &pending).await.unwrap().attempts.is_empty() {
        assert!(Instant::now() < until);
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    stop(&fx.state, first).await;

    // «Riavvio»: stato condiviso nuovo, stesso database.
    let restarted = AppState {
        services: Default::default(),
        shutdown: tokio_util::sync::CancellationToken::new(),
        ..fx.state.clone()
    };
    prepare(&restarted, timings);
    let second = start(&restarted);
    let done = wait_status(&fx, &pending, DeliveryStatus::Delivered).await;
    let seen = rx.seen();
    assert_eq!(seen.len(), 2);
    assert_eq!(seen[1].header("webhook-id"), pending);
    assert_eq!(seen[1].header("yggdrasil-attempt"), "2");
    assert_eq!(done.attempts.len(), 2);
    stop(&restarted, second).await;
}

#[tokio::test]
async fn queue_full_drops() {
    let capture = capture_logs();
    let fx = fixture().await;
    prepare(&fx.state, fast());
    let (addr, rx) = receiver().await;
    let app = insert_app(&fx, CALLS, true).await;
    let (wh, _) = insert_webhook(&fx, &app, &hook_url(addr, "hook"), &["call.*"]).await;
    let backlog: Vec<DeliveryDoc> = (0..1000)
        .map(|_| {
            delivery_doc(
                &wh,
                &app,
                DeliveryKind::Event,
                "call.started",
                EnvelopeView::Masked,
                DeliveryStatus::Pending,
                Some(later(Duration::from_secs(3600))),
            )
        })
        .collect();
    insert_docs(&fx, &backlog).await;
    let handle = start(&fx.state);

    let published = publish(&fx, event("acme", "call.started"));
    let list = wait_deliveries(&fx, &wh, 1001).await;
    let dropped = list
        .iter()
        .find(|d| d.event_id.as_deref() == Some(published.id.as_str()))
        .unwrap();
    assert_eq!(dropped.status, DeliveryStatus::Dropped);
    assert!(dropped.attempts.is_empty());
    assert!(dropped.next_attempt_at.is_none());
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(rx.count(), 0);
    let logs = capture.text();
    assert!(logs.contains(&wh), "avviso con l'id del webhook");
    assert!(!logs.contains("f4kquery"));
    assert!(!logs.contains("+39333"));
    stop(&fx.state, handle).await;
}

// ---------------------------------------------------------------------------
// Prova e nuovo tentativo
// ---------------------------------------------------------------------------

#[tokio::test]
async fn ping_sync() {
    let fx = fixture().await;
    prepare(&fx.state, fast());
    let admin = admin(&fx).await;
    let (addr, rx) = receiver().await;
    let app = insert_app(&fx, CALLS, true).await;
    let (wh, secret) = insert_webhook(&fx, &app, &hook_url(addr, "hook"), &["call.*"]).await;
    // Anche spento.
    set_webhook(&fx, &wh, doc! { "enabled": false }).await;
    let (s, t) = (&fx.state, &fx.tenant);

    let detail = webhooks::ping_webhook(s, t, &admin, &app, &wh)
        .await
        .unwrap();
    assert_eq!(rx.count(), 1, "risposta dopo il tentativo");
    assert_eq!(detail.summary.kind, DeliveryKind::Ping);
    assert_eq!(detail.summary.status, DeliveryStatus::Delivered);
    assert_eq!(detail.summary.event_type, "webhook.ping");
    assert_eq!(detail.summary.view, EnvelopeView::Masked);
    assert_eq!(detail.attempts.len(), 1);
    let payload = detail.payload.clone().unwrap();
    assert_eq!(payload["id"], detail.summary.id.as_str());
    assert_eq!(payload["type"], "webhook.ping");
    assert_eq!(payload["tenant"], "acme");
    assert_eq!(payload["data"]["webhook_id"], wh.as_str());
    assert_eq!(payload["data"]["application_id"], app.as_str());
    assert!(payload["at"].is_string());
    let seen = &rx.seen()[0];
    assert_eq!(serde_json::from_str::<Value>(&seen.body).unwrap(), payload);
    assert_eq!(seen.header("webhook-id"), detail.summary.id);
    assert_eq!(seen.header("yggdrasil-event"), "webhook.ping");
    assert_eq!(seen.header("yggdrasil-attempt"), "1");
    assert_eq!(
        seen.header("webhook-signature"),
        hmac_of(
            &secret,
            &detail.summary.id,
            &seen.header("webhook-timestamp"),
            &seen.body
        )
    );
    let stored = delivery(&fx, &detail.summary.id).await.unwrap();
    assert_eq!(stored.status, DeliveryStatus::Delivered);
    assert!(stored.next_attempt_at.is_none());

    // Una seconda prova mentre la prima è in corso: `Conflict`.
    rx.hold(Duration::from_millis(800));
    let first = webhooks::ping_webhook(s, t, &admin, &app, &wh);
    let second = async {
        wait_requests(&rx, 2).await;
        webhooks::ping_webhook(s, t, &admin, &app, &wh).await
    };
    let (first, second) = tokio::join!(first, second);
    assert!(first.is_ok());
    assert!(
        matches!(second, Err(ServiceError::Conflict { .. })),
        "{second:?}"
    );
    rx.hold(Duration::ZERO);
    // Finita la prima, se ne può fare un'altra; anche fallita.
    rx.always(status(500));
    let failed = webhooks::ping_webhook(s, t, &admin, &app, &wh)
        .await
        .unwrap();
    assert_eq!(failed.summary.status, DeliveryStatus::Failed);
    assert_eq!(failed.attempts[0].status_code, Some(500));
    assert_eq!(rx.count(), 3);

    // Le prove non toccano contatori né `last_*`.
    let after = webhook(&fx, &wh).await.unwrap();
    assert_eq!(after.consecutive_failures, 0);
    assert!(after.last_success_at.is_none());
    assert!(after.last_failure_at.is_none());
    assert_eq!(audit_of(&fx, audit::WEBHOOK_PING).await.len(), 3);
    // Un webhook di un'altra applicazione: `NotFound`.
    let other = insert_app(&fx, CALLS, true).await;
    assert!(matches!(
        webhooks::ping_webhook(s, t, &admin, &other, &wh).await,
        Err(ServiceError::NotFound)
    ));
}

#[tokio::test]
async fn retry_rules() {
    let fx = fixture().await;
    prepare(&fx.state, fast());
    let admin = admin(&fx).await;
    let (addr, rx) = receiver().await;
    let app = insert_app(&fx, CALLS, true).await;
    let (wh, _) = insert_webhook(&fx, &app, &hook_url(addr, "hook"), &["call.*"]).await;
    let (s, t) = (&fx.state, &fx.tenant);
    let make = |status: DeliveryStatus, kind: DeliveryKind, webhook_id: &str| {
        let mut doc = delivery_doc(
            webhook_id,
            &app,
            kind,
            if kind == DeliveryKind::Ping {
                "webhook.ping"
            } else {
                "call.started"
            },
            EnvelopeView::Masked,
            status,
            (status == DeliveryStatus::Pending).then(|| later(Duration::from_secs(3600))),
        );
        if status != DeliveryStatus::Pending {
            doc.attempts = vec![attempt(Some(500), Some("http_status"))];
            doc.schedule_step = 8;
            doc.completed_at = Some(DateTime::now());
        }
        doc
    };
    let pending = make(DeliveryStatus::Pending, DeliveryKind::Event, &wh);
    let delivered = make(DeliveryStatus::Delivered, DeliveryKind::Event, &wh);
    let failed = make(DeliveryStatus::Failed, DeliveryKind::Event, &wh);
    insert_docs(&fx, &[pending.clone(), delivered.clone(), failed.clone()]).await;
    let handle = start(&fx.state);
    let (who, app_id, wh_id) = (&admin, app.as_str(), wh.as_str());
    let retry = |id: String| async move {
        webhooks::retry_delivery(s, t, who, true, app_id, wh_id, &id).await
    };

    for id in [&pending.id, &delivered.id] {
        assert!(
            matches!(retry(id.clone()).await, Err(ServiceError::Conflict { .. })),
            "{id}"
        );
    }
    assert!(matches!(
        retry(uuid::Uuid::new_v4().to_string()).await,
        Err(ServiceError::NotFound)
    ));
    // Webhook spento, sospeso, applicazione sospesa: `Conflict` col motivo.
    set_webhook(&fx, &wh, doc! { "enabled": false }).await;
    assert!(matches!(
        retry(failed.id.clone()).await,
        Err(ServiceError::Conflict { .. })
    ));
    set_webhook(
        &fx,
        &wh,
        doc! { "enabled": true, "suspended_at": DateTime::now() },
    )
    .await;
    assert!(matches!(
        retry(failed.id.clone()).await,
        Err(ServiceError::Conflict { .. })
    ));
    fx.tenant
        .db
        .collection::<Document>(WEBHOOKS_COLLECTION)
        .update_one(
            doc! { "_id": &wh },
            doc! { "$unset": { "suspended_at": "" } },
        )
        .await
        .unwrap();
    set_app(&fx, &app, doc! { "active": false }).await;
    assert!(matches!(
        retry(failed.id.clone()).await,
        Err(ServiceError::Conflict { .. })
    ));
    set_app(&fx, &app, doc! { "active": true }).await;
    assert_eq!(rx.count(), 0);

    // La fallita riparte dal primo gradino, tentativi conservati.
    let again = retry(failed.id.clone()).await.unwrap();
    assert_eq!(again.summary.status, DeliveryStatus::Pending);
    assert_eq!(again.attempts.len(), 1);
    let done = wait_status(&fx, &failed.id, DeliveryStatus::Delivered).await;
    assert_eq!(done.attempts.len(), 2);
    assert_eq!(done.attempts[0].status_code, Some(500));
    assert_eq!(done.error, None);
    assert_eq!(rx.seen()[0].header("webhook-id"), failed.id);
    assert_eq!(rx.seen()[0].header("yggdrasil-attempt"), "1");
    let entries = audit_of(&fx, audit::WEBHOOK_DELIVERY_RETRY).await;
    assert_eq!(entries.len(), 1);
    assert!(
        entries[0].subject.contains(&failed.id),
        "{}",
        entries[0].subject
    );
    assert!(!entries[0].subject.contains("f4kquery"));

    // Una prova fallita si ritenta come una consegna; i contatori restano.
    let (pinged, _) = insert_webhook(&fx, &app, &hook_url(addr, "prova"), &["call.*"]).await;
    let ping = make(DeliveryStatus::Failed, DeliveryKind::Ping, &pinged);
    insert_docs(&fx, std::slice::from_ref(&ping)).await;
    webhooks::retry_delivery(s, t, &admin, true, &app, &pinged, &ping.id)
        .await
        .unwrap();
    let done = wait_status(&fx, &ping.id, DeliveryStatus::Delivered).await;
    assert_eq!(done.kind, DeliveryKind::Ping);
    let counters = webhook(&fx, &pinged).await.unwrap();
    assert_eq!(counters.consecutive_failures, 0);
    assert!(counters.last_success_at.is_none());
    assert!(counters.last_failure_at.is_none());

    // 1000 `pending`: `LimitReached`.
    let (full, _) = insert_webhook(&fx, &app, &hook_url(addr, "piena"), &["call.*"]).await;
    let mut backlog: Vec<DeliveryDoc> = (0..1000)
        .map(|_| make(DeliveryStatus::Pending, DeliveryKind::Event, &full))
        .collect();
    let dropped = make(DeliveryStatus::Dropped, DeliveryKind::Event, &full);
    backlog.push(dropped.clone());
    insert_docs(&fx, &backlog).await;
    assert!(matches!(
        webhooks::retry_delivery(s, t, &admin, true, &app, &full, &dropped.id).await,
        Err(ServiceError::LimitReached { .. })
    ));
    stop(&fx.state, handle).await;
}

#[tokio::test]
async fn retry_hides_numbers_without_personal_data() {
    let fx = fixture().await;
    prepare(&fx.state, fast());
    let admin = admin(&fx).await;
    let (addr, _rx) = receiver().await;
    let app = insert_app(&fx, CALLS, true).await;
    let (wh, _) = insert_webhook(&fx, &app, &hook_url(addr, "hook"), &["call.*"]).await;
    let mut full = delivery_doc(
        &wh,
        &app,
        DeliveryKind::Event,
        "call.started",
        EnvelopeView::Full,
        DeliveryStatus::Failed,
        None,
    );
    full.completed_at = Some(DateTime::now());
    insert_docs(&fx, std::slice::from_ref(&full)).await;
    let detail =
        webhooks::retry_delivery(&fx.state, &fx.tenant, &admin, false, &app, &wh, &full.id)
            .await
            .unwrap();
    assert!(detail.payload.is_none());
    assert!(detail.payload_hidden);
    assert!(!format!("{detail:?}").contains(NUMBER));
}

// ---------------------------------------------------------------------------
// Review Focus 2, 3, 5
// ---------------------------------------------------------------------------

#[tokio::test]
async fn logs_never_carry_query_secret_or_body() {
    let capture = capture_logs();
    let fx = fixture().await;
    let mut timings = fast();
    timings.schedule = [Duration::from_millis(5); 7];
    prepare(&fx.state, timings);
    let (addr, rx) = receiver().await;
    rx.always(status(500));
    // Una porta chiusa: connessione rifiutata.
    let refused = {
        let listener = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        listener.local_addr().unwrap()
    };
    let app = insert_app(&fx, CALLS, true).await;
    let (on_500, secret_500) =
        insert_webhook(&fx, &app, &hook_url(addr, "hook"), &["call.*"]).await;
    let (on_refused, secret_refused) =
        insert_webhook(&fx, &app, &hook_url(refused, "hook"), &["call.*"]).await;
    // HTTPS verso un destinatario in chiaro: errore di TLS.
    let tls_url = format!("https://127.0.0.1:{}/hook?k=f4kquery", addr.port());
    let (on_tls, secret_tls) = insert_webhook(&fx, &app, &tls_url, &["call.*"]).await;
    let mut ids = Vec::new();
    for wh in [&on_500, &on_refused, &on_tls] {
        let doc = delivery_doc(
            wh,
            &app,
            DeliveryKind::Event,
            "call.started",
            EnvelopeView::Masked,
            DeliveryStatus::Pending,
            Some(DateTime::now()),
        );
        insert_docs(&fx, std::slice::from_ref(&doc)).await;
        ids.push(doc.id);
    }
    let handle = start(&fx.state);
    let mut codes = Vec::new();
    for id in &ids {
        let done = wait_status(&fx, id, DeliveryStatus::Failed).await;
        codes.push(done.attempts[0].error.clone().unwrap());
    }
    assert_eq!(codes[0], "http_status");
    assert_eq!(codes[1], "connect");
    assert_eq!(codes[2], "tls");
    stop(&fx.state, handle).await;

    let logs = capture.text();
    // Il log c'è e porta l'origine (la cattura non è vuota)...
    assert!(logs.contains(&origin_of(addr)), "origine nel log");
    assert!(logs.contains(&on_refused), "id del webhook nel log");
    // ...ma mai query, segreto o corpo.
    for hidden in [
        "f4kquery",
        "?k=",
        "whsec_",
        secret_500.as_str(),
        secret_refused.as_str(),
        secret_tls.as_str(),
        NUMBER,
        "+39333",
    ] {
        let at = logs.find(hidden);
        assert!(
            at.is_none(),
            "{hidden} nel log: {}",
            at.map(|at| &logs[at.saturating_sub(200)..(at + 50).min(logs.len())])
                .unwrap_or_default()
        );
    }
}

#[tokio::test]
async fn delete_during_attempt_leaves_nothing() {
    let fx = fixture().await;
    prepare(&fx.state, fast());
    let admin = admin(&fx).await;
    let (addr, rx) = receiver().await;
    rx.hold(Duration::from_millis(1000));
    rx.always(status(500));
    let app = insert_app(&fx, CALLS, true).await;
    let (deleted, _) = insert_webhook(&fx, &app, &hook_url(addr, "via"), &["call.*"]).await;
    let (disabled, _) = insert_webhook(&fx, &app, &hook_url(addr, "spento"), &["call.*"]).await;
    // Al limite della sospensione: un fallimento in più la farebbe scattare.
    for wh in [&deleted, &disabled] {
        set_webhook(&fx, wh, doc! { "consecutive_failures": 9 }).await;
    }
    let mut timings = fast();
    timings.schedule = [Duration::from_millis(5); 7];
    fx.state.services.webhooks().set_timings(timings);
    // Un solo tentativo rimasto: dopo la risposta la consegna sarebbe `failed`.
    let mut docs = Vec::new();
    for wh in [&deleted, &disabled] {
        let mut doc = delivery_doc(
            wh,
            &app,
            DeliveryKind::Event,
            "call.started",
            EnvelopeView::Masked,
            DeliveryStatus::Pending,
            Some(DateTime::now()),
        );
        doc.schedule_step = 7;
        docs.push(doc);
    }
    insert_docs(&fx, &docs).await;
    let handle = start(&fx.state);
    wait_requests(&rx, 2).await;

    webhooks::delete_webhook(&fx.state, &fx.tenant, &admin, &app, &deleted)
        .await
        .unwrap();
    webhooks::update_webhook(
        &fx.state,
        &fx.tenant,
        &admin,
        &app,
        &disabled,
        WebhookPatch {
            enabled: Some(false),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    // Le risposte arrivano dopo.
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert_eq!(rx.count(), 2);
    assert!(webhook(&fx, &deleted).await.is_none());
    assert!(deliveries_of(&fx, &deleted).await.is_empty());
    let after = webhook(&fx, &disabled).await.unwrap();
    assert_eq!(after.consecutive_failures, 9);
    assert!(after.last_failure_at.is_none());
    assert!(after.suspended_at.is_none());
    let closed = delivery(&fx, &docs[1].id).await.unwrap();
    assert_eq!(closed.status, DeliveryStatus::Cancelled);
    assert_eq!(closed.error.as_deref(), Some("webhook_disabled"));
    assert!(closed.attempts.is_empty());
    assert!(audit_of(&fx, audit::WEBHOOK_SUSPEND).await.is_empty());
    stop(&fx.state, handle).await;
}

#[tokio::test]
async fn backlog_respects_concurrency_limits() {
    let fx = fixture().await;
    prepare(&fx.state, fast());
    let (addr, rx) = receiver().await;
    rx.hold(Duration::from_millis(300));
    let mut docs = Vec::new();
    let mut hooks = Vec::new();
    for _ in 0..2 {
        let app = insert_app(&fx, CALLS, true).await;
        for _ in 0..5 {
            let path = format!("hook/{}", hooks.len());
            let (wh, _) = insert_webhook(&fx, &app, &hook_url(addr, &path), &["call.*"]).await;
            for _ in 0..20 {
                docs.push(delivery_doc(
                    &wh,
                    &app,
                    DeliveryKind::Event,
                    "call.started",
                    EnvelopeView::Masked,
                    DeliveryStatus::Pending,
                    Some(DateTime::now()),
                ));
            }
            hooks.push(wh);
        }
    }
    assert_eq!(docs.len(), 200);
    insert_docs(&fx, &docs).await;
    let handle = start(&fx.state);

    for doc in &docs {
        wait_status(&fx, &doc.id, DeliveryStatus::Delivered).await;
    }
    assert_eq!(rx.count(), 200);
    let global = rx.max_open();
    assert!(
        (13..=engine::MAX_IN_FLIGHT).contains(&global),
        "massimo globale {global}"
    );
    let per_hook = rx.per_path_max();
    assert_eq!(per_hook.len(), 10);
    assert!(
        per_hook
            .values()
            .all(|max| *max <= engine::MAX_IN_FLIGHT_PER_WEBHOOK),
        "{per_hook:?}"
    );
    assert!(
        per_hook
            .values()
            .any(|max| *max == engine::MAX_IN_FLIGHT_PER_WEBHOOK),
        "{per_hook:?}"
    );
    stop(&fx.state, handle).await;
}

// ---------------------------------------------------------------------------
// Conteggio delle consegne in attesa
// ---------------------------------------------------------------------------

/// L'aggregazione per più webhook dà gli stessi numeri del conteggio
/// singolo, su 3 webhook con stati misti (uno senza `pending`).
#[tokio::test]
async fn pending_count_matches_per_webhook() {
    let fx = fixture().await;
    let app = insert_app(&fx, CALLS, true).await;
    let mut ids = Vec::new();
    for path in ["a", "b", "c"] {
        let (wh, _) = insert_webhook(
            &fx,
            &app,
            &format!("http://127.0.0.1:9/{path}"),
            &["call.*"],
        )
        .await;
        ids.push(wh);
    }
    let mixed: [(usize, DeliveryStatus, usize); 7] = [
        (0, DeliveryStatus::Pending, 3),
        (0, DeliveryStatus::Delivered, 2),
        (1, DeliveryStatus::Pending, 1),
        (1, DeliveryStatus::Failed, 1),
        (1, DeliveryStatus::Dropped, 1),
        (2, DeliveryStatus::Cancelled, 2),
        (2, DeliveryStatus::Delivered, 1),
    ];
    let mut docs = Vec::new();
    for (index, status, count) in mixed {
        for _ in 0..count {
            docs.push(delivery_doc(
                &ids[index],
                &app,
                DeliveryKind::Event,
                "call.started",
                EnvelopeView::Masked,
                status,
                (status == DeliveryStatus::Pending).then(|| later(Duration::from_secs(3600))),
            ));
        }
    }
    insert_docs(&fx, &docs).await;

    let many = engine::store::count_pending_many(&fx.tenant.db, &ids)
        .await
        .unwrap();
    for id in &ids {
        let single = engine::store::count_pending(&fx.tenant.db, id)
            .await
            .unwrap();
        assert_eq!(many.get(id).copied().unwrap_or(0), single, "webhook {id}");
    }
    assert_eq!(many.get(&ids[0]).copied(), Some(3));
    assert_eq!(many.get(&ids[1]).copied(), Some(1));
    assert_eq!(many.get(&ids[2]).copied().unwrap_or(0), 0);
    assert!(
        engine::store::count_pending_many(&fx.tenant.db, &[])
            .await
            .unwrap()
            .is_empty()
    );
}
