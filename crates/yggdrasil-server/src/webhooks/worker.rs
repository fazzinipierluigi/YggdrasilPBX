//! Worker dei tentativi di consegna (spec §10.3-§10.6).
//!
//! Una coda in memoria ordinata per scadenza ([`DeliveryQueue`]) e un ciclo
//! che prova le consegne scadute con al più [`MAX_IN_FLIGHT`] tentativi in
//! volo nel processo e [`MAX_IN_FLIGHT_PER_WEBHOOK`] per webhook. Prima di
//! ogni tentativo la consegna si rilegge dal DB (solo se ancora `pending`,
//! ruling P6) e il webhook dalla cache; dopo, il tentativo si scrive con un
//! filtro sullo stato atteso, poi i contatori e l'eventuale sospensione.
//! All'arresto il tentativo in volo si interrompe senza scritture: la
//! consegna resta `pending` e si rifà dopo il riavvio.

use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};
use std::future::Future;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use mongodb::Database;
use mongodb::bson::DateTime;
use tokio::sync::{Notify, OwnedSemaphorePermit, Semaphore};
use tokio::task::JoinSet;
use tokio_util::sync::CancellationToken;
use yggdrasil_auth::webhook::{AttemptDoc, DeliveryDoc, DeliveryKind, EnvelopeView};
use yggdrasil_db::{TenantSlug, TenantStatus};

use super::net::{self, deliver};
use super::policy::{AttemptOutcome, Verdict, should_suspend, verdict};
use super::registry::{
    CachedApp, CachedWebhook, TenantWebhooks, effective_events, numbers_visible,
};
use super::sign::SignedRequest;
use super::store::{self, AttemptNext};
use super::{MAX_IN_FLIGHT, MAX_IN_FLIGHT_PER_WEBHOOK, WebhooksShared};
use crate::services::{ServiceError, audit};
use crate::tenant::AppState;

/// Voce della coda: ordinata per scadenza, poi tenant e consegna.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct QueuedDelivery {
    /// Istante in cui tentare, in millisecondi dall'epoca.
    pub due_ms: i64,
    pub tenant: String,
    pub delivery_id: String,
    pub webhook_id: String,
}

/// Coda delle consegne da tentare, ordinata per scadenza. Una voce non è
/// la verità: il worker rilegge la consegna prima di tentarla.
#[derive(Clone, Default)]
pub struct DeliveryQueue {
    pub(crate) entries: Arc<Mutex<BTreeSet<QueuedDelivery>>>,
    wake: Arc<Notify>,
}

fn now_ms() -> i64 {
    DateTime::now().timestamp_millis()
}

fn after(wait: Duration) -> i64 {
    now_ms().saturating_add(i64::try_from(wait.as_millis()).unwrap_or(i64::MAX))
}

impl DeliveryQueue {
    fn entries(&self) -> MutexGuard<'_, BTreeSet<QueuedDelivery>> {
        self.entries.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Mette in coda (una voce identica non si ripete) e sveglia il worker.
    pub fn push(&self, item: QueuedDelivery) {
        self.entries().insert(item);
        self.wake.notify_one();
    }

    /// La prossima voce scaduta, aspettando la sua scadenza o una voce
    /// nuova; `None` allo spegnimento.
    pub async fn next_due(&self, shutdown: &CancellationToken) -> Option<QueuedDelivery> {
        loop {
            let wake = self.wake.notified();
            let wait = {
                let mut entries = self.entries();
                let now = now_ms();
                match entries.first() {
                    Some(first) if first.due_ms <= now => return entries.pop_first(),
                    Some(first) => Some(Duration::from_millis(
                        u64::try_from(first.due_ms - now).unwrap_or(0),
                    )),
                    None => None,
                }
            };
            tokio::select! {
                biased;
                () = shutdown.cancelled() => return None,
                () = wake => {}
                () = sleep_or_forever(wait) => {}
            }
        }
    }
}

async fn sleep_or_forever(wait: Option<Duration>) {
    match wait {
        Some(wait) => tokio::time::sleep(wait).await,
        None => std::future::pending().await,
    }
}

/// Posti per webhook: tentativi in volo, consegne in volo e voci rimandate
/// perché il webhook era al completo (o la stessa consegna già in volo).
#[derive(Default)]
struct Slots {
    per_webhook: HashMap<String, usize>,
    in_flight: HashSet<String>,
    deferred: HashMap<String, VecDeque<QueuedDelivery>>,
}

impl Slots {
    /// Prende un posto per la voce, oppure la rimanda: tornerà in coda quando
    /// un tentativo dello stesso webhook finisce.
    fn take(&mut self, item: &QueuedDelivery) -> bool {
        let busy = self.per_webhook.get(&item.webhook_id).copied().unwrap_or(0);
        if busy >= MAX_IN_FLIGHT_PER_WEBHOOK || self.in_flight.contains(&item.delivery_id) {
            self.deferred
                .entry(item.webhook_id.clone())
                .or_default()
                .push_back(item.clone());
            return false;
        }
        *self.per_webhook.entry(item.webhook_id.clone()).or_default() += 1;
        self.in_flight.insert(item.delivery_id.clone());
        true
    }

    /// Libera il posto; restituisce una voce rimandata dello stesso webhook.
    fn release(&mut self, item: &QueuedDelivery) -> Option<QueuedDelivery> {
        if let Some(busy) = self.per_webhook.get_mut(&item.webhook_id) {
            *busy = busy.saturating_sub(1);
            if *busy == 0 {
                self.per_webhook.remove(&item.webhook_id);
            }
        }
        self.in_flight.remove(&item.delivery_id);
        let waiting = self.deferred.get_mut(&item.webhook_id)?;
        let next = waiting.pop_front();
        if waiting.is_empty() {
            self.deferred.remove(&item.webhook_id);
        }
        next
    }
}

type SharedSlots = Arc<Mutex<Slots>>;

fn slots(shared: &SharedSlots) -> MutexGuard<'_, Slots> {
    shared.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Il worker: rimette in coda le consegne `pending` di ogni tenant, poi
/// prova quelle scadute nei limiti di concorrenza, fino a `state.shutdown`.
pub async fn run_worker(state: AppState) {
    resume(&state).await;
    let shared = state.services.webhooks().clone();
    let global = Arc::new(Semaphore::new(MAX_IN_FLIGHT));
    let taken: SharedSlots = Arc::default();
    let mut tasks = JoinSet::new();
    loop {
        let permit = tokio::select! {
            biased;
            () = state.shutdown.cancelled() => break,
            permit = global.clone().acquire_owned() => match permit {
                Ok(permit) => permit,
                Err(_) => break,
            },
        };
        let Some(item) = shared.queue().next_due(&state.shutdown).await else {
            break;
        };
        if !slots(&taken).take(&item) {
            continue;
        }
        tasks.spawn(attempt_task(state.clone(), item, permit, taken.clone()));
        while tasks.try_join_next().is_some() {}
    }
    // I tentativi in volo si interrompono da soli (guardano lo spegnimento);
    // le scritture già partite finiscono.
    while tasks.join_next().await.is_some() {}
}

/// Le consegne `pending` di ogni tenant registrato tornano in coda con la loro
/// scadenza; quelle di un tenant non attivo aspettano il suo nuovo controllo.
async fn resume(state: &AppState) {
    let slugs = match yggdrasil_db::list_tenant_slugs(&state.mongo).await {
        Ok(slugs) => slugs,
        Err(error) => {
            tracing::warn!("ripresa delle consegne dei webhook: tenant non letti: {error}");
            return;
        }
    };
    let queue = state.services.webhooks().queue();
    for slug in slugs {
        let Ok(parsed) = TenantSlug::parse(&slug) else {
            continue;
        };
        match store::pending_all(&state.mongo.tenant(&parsed)).await {
            Ok(pending) => {
                for (delivery_id, webhook_id, due_ms) in pending {
                    queue.push(QueuedDelivery {
                        due_ms,
                        tenant: slug.clone(),
                        delivery_id,
                        webhook_id,
                    });
                }
            }
            Err(error) => {
                tracing::warn!(
                    tenant = slug,
                    "ripresa delle consegne dei webhook non riuscita: {error:?}"
                );
            }
        }
    }
}

async fn attempt_task(
    state: AppState,
    item: QueuedDelivery,
    permit: OwnedSemaphorePermit,
    taken: SharedSlots,
) {
    let shared = state.services.webhooks().clone();
    if let Err(error) = process(&state, &item).await {
        tracing::warn!(
            tenant = item.tenant,
            webhook = item.webhook_id,
            delivery = item.delivery_id,
            "tentativo di webhook non eseguito: {error:?}"
        );
        requeue(&shared, &item, shared.timings().tenant_recheck);
    }
    let next = slots(&taken).release(&item);
    drop(permit);
    if let Some(next) = next {
        shared.queue().push(next);
    }
}

fn requeue(shared: &WebhooksShared, item: &QueuedDelivery, wait: Duration) {
    shared.queue().push(QueuedDelivery {
        due_ms: after(wait),
        ..item.clone()
    });
}

/// Perché una consegna si chiude senza inviarla (§10.3); `None` se si può
/// tentare.
fn closing_reason(
    delivery: &DeliveryDoc,
    webhook: &CachedWebhook,
    app: Option<&CachedApp>,
) -> Option<&'static str> {
    if !webhook.enabled {
        return Some("webhook_disabled");
    }
    if webhook.suspended {
        return Some("webhook_suspended");
    }
    let app = match app {
        Some(app) if app.active => app,
        _ => return Some("application_disabled"),
    };
    // Una prova non ha tipo del catalogo né numeri (ruling P9).
    if delivery.kind == DeliveryKind::Ping {
        return None;
    }
    let permitted =
        effective_events(&webhook.events, &app.grants).contains(&delivery.event_type.as_str());
    let view_allowed = delivery.view == EnvelopeView::Masked || numbers_visible(app);
    (!permitted || !view_allowed).then_some("forbidden")
}

fn lookup(cache: &TenantWebhooks, id: &str) -> Option<(CachedWebhook, Option<CachedApp>)> {
    cache
        .webhook(id)
        .map(|(webhook, app)| (webhook.clone(), app.cloned()))
}

/// Il webhook dalla cache; se manca (cache di prima della creazione) dalla
/// rilettura appena fatta, quella restituita: non dalla cache, dove un
/// `invalidate` arrivato nel frattempo l'avrebbe tolta (e la consegna di un
/// webhook vivo si chiuderebbe `webhook_missing`).
async fn locate<F, Fut>(
    cache: &TenantWebhooks,
    id: &str,
    reload: F,
) -> Result<Option<(CachedWebhook, Option<CachedApp>)>, ServiceError>
where
    F: FnOnce() -> Fut,
    Fut: Future<Output = Result<Arc<TenantWebhooks>, ServiceError>>,
{
    if let Some(found) = lookup(cache, id) {
        return Ok(Some(found));
    }
    let fresh = reload().await?;
    Ok(lookup(&fresh, id))
}

async fn process(state: &AppState, item: &QueuedDelivery) -> Result<(), ServiceError> {
    let shared = state.services.webhooks();
    let Ok(slug) = TenantSlug::parse(&item.tenant) else {
        return Ok(());
    };
    let db = state.mongo.tenant(&slug);
    // Ruling P6: solo se ancora `pending`; altrimenti la voce si scarta.
    let Some(delivery) = store::find_pending(&db, &item.delivery_id).await? else {
        return Ok(());
    };
    // Una voce rimasta indietro: la consegna ha già un'altra scadenza.
    if let Some(due) = delivery.next_attempt_at
        && due.timestamp_millis() > now_ms()
    {
        shared.queue().push(QueuedDelivery {
            due_ms: due.timestamp_millis(),
            ..item.clone()
        });
        return Ok(());
    }
    let tenant = yggdrasil_db::get_tenant(&state.mongo, &slug)
        .await
        .map_err(ServiceError::internal)?;
    if !tenant.is_some_and(|tenant| matches!(tenant.status, TenantStatus::Active)) {
        // Il tentativo non conta: si riprova dopo il nuovo controllo.
        requeue(shared, item, shared.timings().tenant_recheck);
        return Ok(());
    }
    let registry = shared.registry();
    let Some(cache) = registry.ensure(state, slug.as_str()).await else {
        requeue(shared, item, shared.timings().tenant_recheck);
        return Ok(());
    };
    let found = locate(&cache, &delivery.webhook_id, || {
        registry.reload_snapshot(state, slug.as_str())
    })
    .await?;
    let Some((webhook, app)) = found else {
        store::cancel_delivery(&db, &delivery.id, "webhook_missing").await?;
        return Ok(());
    };
    if let Some(reason) = closing_reason(&delivery, &webhook, app.as_ref()) {
        store::cancel_delivery(&db, &delivery.id, reason).await?;
        return Ok(());
    }

    let attempt_number = delivery.schedule_step.saturating_add(1);
    let secrets = active_secrets(&webhook.secret, webhook.previous_secret.as_ref());
    let sent = tokio::select! {
        biased;
        () = state.shutdown.cancelled() => None,
        sent = send_attempt(
            shared,
            slug.as_str(),
            &webhook.id,
            &webhook.url,
            &secrets,
            &delivery,
            attempt_number,
        ) => Some(sent),
    };
    // Spegnimento durante il tentativo: nessuna scrittura, resta `pending`.
    let Some((attempt, outcome)) = sent else {
        return Ok(());
    };
    let timings = shared.timings();
    let next = match verdict(&outcome, attempt_number, &timings, jitter()) {
        Verdict::Delivered => AttemptNext::Delivered,
        Verdict::Retry(wait) => AttemptNext::Retry {
            at: DateTime::from_millis(after(wait)),
            step: attempt_number,
        },
        Verdict::Failed => AttemptNext::Failed,
    };
    // `false`: chiusa (spenta, cancellata) mentre il tentativo era in volo.
    if !store::record_attempt(&db, &delivery.id, attempt, next).await? {
        return Ok(());
    }
    match next {
        AttemptNext::Retry { at, .. } => {
            shared.queue().push(QueuedDelivery {
                due_ms: at.timestamp_millis(),
                ..item.clone()
            });
        }
        AttemptNext::Delivered | AttemptNext::Failed if delivery.kind == DeliveryKind::Event => {
            let delivered = next == AttemptNext::Delivered;
            after_closed(state, &db, slug.as_str(), &webhook, app.as_ref(), delivered).await?;
        }
        _ => {}
    }
    Ok(())
}

/// Contatori dopo una consegna chiusa (mai per le prove) e sospensione alla
/// soglia: le `pending` cancellate, la cache invalidata (ruling P7), audit
/// di `sistema` e un avviso con id e origine.
async fn after_closed(
    state: &AppState,
    db: &Database,
    slug: &str,
    webhook: &CachedWebhook,
    app: Option<&CachedApp>,
    delivered: bool,
) -> Result<(), ServiceError> {
    let shared = state.services.webhooks();
    let Some(failures) = store::record_result(db, &webhook.id, delivered).await? else {
        return Ok(());
    };
    if delivered || !should_suspend(failures, &shared.timings()) {
        return Ok(());
    }
    if !store::suspend(db, &webhook.id).await? {
        return Ok(());
    }
    shared.registry().invalidate(slug);
    store::cancel_pending(db, &webhook.id, "webhook_suspended").await?;
    let origin = net::origin(&webhook.url);
    tracing::warn!(
        tenant = slug,
        webhook = webhook.id,
        origin,
        "webhook sospeso dopo {failures} consegne fallite di fila"
    );
    let app_name = app.map(|app| app.name.as_str()).unwrap_or_default();
    let subject = format!("{app_name}: {} ({origin})", webhook.id);
    if let Err(error) =
        audit::record(db, audit::SYSTEM_ACTOR, audit::WEBHOOK_SUSPEND, &subject).await
    {
        tracing::warn!(
            tenant = slug,
            webhook = webhook.id,
            "audit della sospensione non scritto: {error:?}"
        );
    }
    Ok(())
}

/// I segreti che firmano adesso: il corrente e, se non è scaduto, il
/// precedente (dopo).
pub(crate) fn active_secrets<'a>(
    secret: &'a str,
    previous: Option<&'a (String, DateTime)>,
) -> Vec<&'a str> {
    let now = DateTime::now();
    let mut secrets = vec![secret];
    if let Some((previous, expires)) = previous
        && *expires > now
    {
        secrets.push(previous);
    }
    secrets
}

/// Scarto casuale delle attese, in [-1, 1].
fn jitter() -> f64 {
    use rand::Rng;
    rand::thread_rng().gen_range(-1.0..=1.0)
}

/// Un tentativo: intestazioni firmate nuove (marca temporale di adesso),
/// invio, e la voce per `attempts`. Nel log solo id, origine e codici.
pub(crate) async fn send_attempt(
    shared: &WebhooksShared,
    tenant: &str,
    webhook_id: &str,
    url: &reqwest::Url,
    secrets: &[&str],
    delivery: &DeliveryDoc,
    attempt_number: u32,
) -> (AttemptDoc, AttemptOutcome) {
    let started = DateTime::now();
    let request = SignedRequest::build(
        &delivery.id,
        &delivery.event_type,
        attempt_number,
        started.timestamp_millis() / 1000,
        &delivery.body,
        secrets,
    );
    let outcome = deliver(shared, tenant, url, &request, &delivery.body).await;
    let code = outcome.error.map(|error| error.code());
    if let Some(code) = code {
        tracing::debug!(
            tenant,
            webhook = webhook_id,
            delivery = delivery.id,
            origin = net::origin(url),
            attempt = attempt_number,
            code,
            status = outcome.status_code,
            "tentativo di webhook non riuscito"
        );
    }
    let attempt = AttemptDoc {
        at: started,
        duration_ms: u64::try_from(outcome.duration.as_millis()).unwrap_or(u64::MAX),
        status_code: outcome.status_code,
        error: code.map(str::to_string),
    };
    (attempt, outcome)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(due_ms: i64, id: &str, webhook: &str) -> QueuedDelivery {
        QueuedDelivery {
            due_ms,
            tenant: "acme".to_string(),
            delivery_id: id.to_string(),
            webhook_id: webhook.to_string(),
        }
    }

    /// Prima le scadute, in ordine; una futura si aspetta; lo spegnimento
    /// sveglia l'attesa con `None`.
    #[tokio::test]
    async fn queue_orders_by_due_and_stops_on_shutdown() {
        let queue = DeliveryQueue::default();
        let shutdown = CancellationToken::new();
        let now = now_ms();
        queue.push(item(now - 10, "b", "w"));
        queue.push(item(now - 20, "a", "w"));
        queue.push(item(now + 150, "c", "w"));
        // Una voce identica non si ripete.
        queue.push(item(now - 10, "b", "w"));
        assert_eq!(queue.next_due(&shutdown).await.unwrap().delivery_id, "a");
        assert_eq!(queue.next_due(&shutdown).await.unwrap().delivery_id, "b");
        let started = std::time::Instant::now();
        assert_eq!(queue.next_due(&shutdown).await.unwrap().delivery_id, "c");
        assert!(started.elapsed() >= Duration::from_millis(100));
        // Coda vuota: una voce nuova sveglia l'attesa.
        let pusher = queue.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(50)).await;
            pusher.push(item(now_ms(), "d", "w"));
        });
        assert_eq!(queue.next_due(&shutdown).await.unwrap().delivery_id, "d");
        let stopper = shutdown.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(50)).await;
            stopper.cancel();
        });
        assert!(queue.next_due(&shutdown).await.is_none());
    }

    /// Quattro per webhook; la quinta voce aspetta e torna alla prima
    /// liberazione; la stessa consegna non va in volo due volte.
    #[test]
    fn slots_limit_per_webhook_and_defer() {
        let mut slots = Slots::default();
        let items: Vec<_> = (0..5).map(|n| item(0, &format!("d{n}"), "w1")).collect();
        for queued in &items[..4] {
            assert!(slots.take(queued));
        }
        assert!(!slots.take(&items[4]));
        assert!(slots.take(&item(0, "x", "w2")));
        assert!(!slots.take(&item(0, "x", "w2")));
        assert_eq!(slots.release(&items[0]), Some(items[4].clone()));
        assert!(slots.take(&items[4]));
        assert_eq!(slots.release(&item(0, "x", "w2")), Some(item(0, "x", "w2")));
        assert_eq!(slots.release(&items[1]), None);
    }

    /// Webhook assente dalla cache vecchia: la rilettura lo trova, e un
    /// `invalidate` arrivato durante la rilettura (che perciò non si
    /// installa) non lo fa sembrare sparito.
    #[tokio::test]
    async fn missing_webhook_found_in_fresh_read_despite_invalidate() {
        use mongodb::bson::DateTime;
        use yggdrasil_acl::{GrantEntry, Level, Module};
        use yggdrasil_auth::app_token::ApplicationDoc;
        use yggdrasil_auth::webhook::WebhookDoc;

        let now = DateTime::now();
        let webhook = WebhookDoc {
            id: "w1".to_string(),
            app_id: "a1".to_string(),
            url: "https://crm.example.com/hook".to_string(),
            description: None,
            events: vec!["call.*".to_string()],
            enabled: true,
            secret: "whsec_corrente".to_string(),
            previous_secret: None,
            previous_secret_expires_at: None,
            suspended_at: None,
            consecutive_failures: 0,
            last_success_at: None,
            last_failure_at: None,
            created_at: now,
            created_by: "u1".to_string(),
            updated_at: now,
        };
        let app = ApplicationDoc {
            id: "a1".to_string(),
            name: "Gestionale".to_string(),
            description: None,
            grants: vec![GrantEntry {
                module: Module::ActiveCalls,
                level: Level::Elenco,
            }],
            active: true,
            created_at: now,
            updated_at: now,
            created_by: "u1".to_string(),
        };
        let registry = super::super::registry::WebhookRegistry::default();
        let stale = TenantWebhooks::default();
        let fresh = Arc::new(TenantWebhooks::build(vec![webhook], vec![app], now));
        let found = locate(&stale, "w1", || async {
            // La rilettura ha letto; prima di installare arriva un
            // `invalidate` (una scrittura, un `credentials_changed`).
            let generation = registry.generation("acme");
            registry.invalidate("acme");
            assert!(!registry.install("acme", generation, fresh.clone()));
            Ok(fresh.clone())
        })
        .await
        .unwrap();
        let (webhook, app) = found.expect("il webhook c'è nella rilettura");
        assert_eq!(webhook.id, "w1");
        assert_eq!(app.unwrap().name, "Gestionale");
        // Un webhook davvero assente resta assente.
        let none = locate(&stale, "w2", || async { Ok(fresh.clone()) })
            .await
            .unwrap();
        assert!(none.is_none());
    }

    #[test]
    fn previous_secret_only_until_it_expires() {
        let future = DateTime::from_millis(now_ms() + 60_000);
        let past = DateTime::from_millis(now_ms() - 1);
        let live = ("whsec_vecchio".to_string(), future);
        let expired = ("whsec_vecchio".to_string(), past);
        assert_eq!(
            active_secrets("whsec_nuovo", Some(&live)),
            vec!["whsec_nuovo", "whsec_vecchio"]
        );
        assert_eq!(
            active_secrets("whsec_nuovo", Some(&expired)),
            vec!["whsec_nuovo"]
        );
        assert_eq!(active_secrets("whsec_nuovo", None), vec!["whsec_nuovo"]);
    }
}
