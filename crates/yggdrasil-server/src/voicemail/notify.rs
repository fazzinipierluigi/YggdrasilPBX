//! Avvisi email dei messaggi vocali: osservatore dello spool, coda
//! persistente e spedizione con i ritentativi. Vedi
//! `docs/superpowers/specs/2026-11-25-phase2-voicemail-conferences-design.md`,
//! §2 e §8.8.
//!
//! # Come funziona
//!
//! - **Scansione.** Per ogni tenant attivo e ogni casella attiva con email,
//!   [`scan_tenant`] legge lo spool solo con [`spool::list`] (Ruling 10) e
//!   accoda un avviso per messaggio con la chiave del messaggio
//!   ([`VmMessage::id`](spool::VmMessage), cioè `message_key`). L'indice unico
//!   sulla chiave rende l'accodamento idempotente: un messaggio già avvisato,
//!   in coda, fallito o «non configurato» non si accoda di nuovo, nemmeno dopo
//!   un riavvio.
//! - **Messaggi già presenti.** Si accodano solo i messaggi con `origtime`
//!   (al secondo) non anteriore a `email_since` della casella, il momento in
//!   cui ha ricevuto l'indirizzo email. Una casella con email salvata prima
//!   che il campo esistesse riceve `email_since` alla prima scansione.
//! - **Osservatore e scansione di sicurezza.** `notify` sulle cartelle
//!   `INBOX` è solo un segnale veloce: ogni evento, dopo una breve attesa
//!   perché `app_voicemail` finisca di spostare i file, scansiona le sole
//!   caselle dei percorsi ricevuti ([`scan_mailbox`]; un percorso che non si
//!   riconosce fa la scansione completa). In più la scansione completa gira
//!   ogni [`SCAN_EVERY`]: un evento perso non perde mai un avviso.
//! - **Accodamento.** Per casella, un solo `find {$in}` sulle chiavi dei
//!   messaggi ([`notified_keys`]) e un insert per i soli messaggi senza
//!   avviso.
//! - **Spedizione.** [`deliver_due`] spedisce gli avvisi dovuti dalla coda
//!   persistente, in un task per tenant: un server SMTP che non risponde
//!   ferma solo gli avvisi del suo tenant. Errore: ritenta dopo
//!   [`RETRY_DELAYS`] (1 min, 5 min, 30 min, 2 h), poi «fallito». Senza server SMTP l'avviso resta «non configurato»,
//!   senza ritentativi. Il messaggio resta sempre nella casella; con
//!   `delete_after_email` si cancella con [`spool::delete`] solo dopo un invio
//!   riuscito con l'audio allegato.
//!
//! Stati dell'avviso: `pending` (da spedire a `next_at`), `sent`, `failed`,
//! `not_configured`.
//!
//! Nei log non compaiono mai il chiamante, il numero della casella,
//! l'indirizzo email né la password SMTP: solo il tenant e il tipo di errore.

use crate::voicemail::mailer::{Attachment, OutgoingMail, resolve_smtp, send_mail};
use crate::voicemail::spool::{self, Mailbox};
use mongodb::Database;
use mongodb::bson::DateTime;
use notify::{RecommendedWatcher, RecursiveMode, Watcher};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;
use yggdrasil_db::{MongoContext, TenantSlug};
use yggdrasil_telephony::TelephonyError;
use yggdrasil_telephony::settings::{EmailMeta, get_email_template, get_settings, render_template};
use yggdrasil_telephony::voicemail::{
    MessageMeta, VoicemailBox, VoicemailNotification, due_notifications, enqueue_notification,
    get_box, init_email_since, list_boxes, mark_failed, mark_not_configured, mark_retry, mark_sent,
    notified_keys,
};

/// Scansione di sicurezza dello spool.
pub const SCAN_EVERY: Duration = Duration::from_secs(60);
/// Attese fra un tentativo fallito e il successivo; finite queste,
/// «fallito».
pub const RETRY_DELAYS: [Duration; 4] = [
    Duration::from_secs(60),
    Duration::from_secs(5 * 60),
    Duration::from_secs(30 * 60),
    Duration::from_secs(2 * 60 * 60),
];
/// Controllo della coda per i ritentativi dovuti.
pub const DELIVER_EVERY: Duration = Duration::from_secs(10);
/// Attesa dopo un evento dello spool prima della scansione.
pub const SETTLE: Duration = Duration::from_secs(1);
/// Allo spegnimento, attesa massima del giro di scansione in corso, e poi dei
/// giri di spedizione. Un invio interrotto prima di essere registrato si ritenta al
/// riavvio (al più un doppione, mai un avviso perso).
pub const SHUTDOWN_GRACE: Duration = Duration::from_secs(2);

/// Nome dell'allegato audio.
const ATTACHMENT_NAME: &str = "messaggio";

#[derive(Debug, thiserror::Error)]
pub enum NotifyError {
    #[error("errore del database: {0}")]
    Db(#[from] TelephonyError),
    #[error("errore dello spool: {0}")]
    Spool(#[from] spool::SpoolError),
    #[error("errore del server SMTP: {0}")]
    Mail(#[from] crate::voicemail::mailer::MailError),
    #[error("lettura dello spool interrotta")]
    Join,
}

/// Tempi del task. I valori predefiniti sono quelli della spec; i test li
/// accorciano.
#[derive(Debug, Clone)]
pub struct NotifierConfig {
    pub scan_every: Duration,
    pub deliver_every: Duration,
    pub settle: Duration,
    pub retry_delays: Vec<Duration>,
}

impl Default for NotifierConfig {
    fn default() -> Self {
        Self {
            scan_every: SCAN_EVERY,
            deliver_every: DELIVER_EVERY,
            settle: SETTLE,
            retry_delays: RETRY_DELAYS.to_vec(),
        }
    }
}

/// Esegue una funzione sincrona dello spool fuori dal runtime.
async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, spool::SpoolError> + Send + 'static,
) -> Result<T, NotifyError> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|_| NotifyError::Join)?
        .map_err(NotifyError::from)
}

/// Accoda gli avvisi dei messaggi nuovi delle caselle attive con email del
/// tenant. Restituisce quanti avvisi ha accodato.
pub async fn scan_tenant(
    mongo: &MongoContext,
    spool_root: &Path,
    tenant: &TenantSlug,
) -> Result<usize, NotifyError> {
    let db = mongo.tenant(tenant);
    let mut enqueued = 0;
    for mailbox in list_boxes(&db).await? {
        enqueued += scan_box(&db, spool_root, tenant, &mailbox).await?;
    }
    Ok(enqueued)
}

/// Come [`scan_tenant`], per la sola casella `number` del tenant (un evento
/// dello spool la tocca): niente se il tenant non è attivo o la casella non
/// c'è. Restituisce quanti avvisi ha accodato.
pub async fn scan_mailbox(
    mongo: &MongoContext,
    spool_root: &Path,
    tenant: &TenantSlug,
    number: &str,
) -> Result<usize, NotifyError> {
    let active = yggdrasil_db::get_tenant(mongo, tenant)
        .await
        .map_err(|error| NotifyError::Db(TelephonyError::from(error)))?
        .is_some_and(|document| document.status == yggdrasil_db::TenantStatus::Active);
    if !active {
        return Ok(0);
    }
    let db = mongo.tenant(tenant);
    match get_box(&db, number).await? {
        Some(mailbox) => scan_box(&db, spool_root, tenant, &mailbox).await,
        None => Ok(0),
    }
}

/// Accoda gli avvisi dei messaggi nuovi di una casella, se è attiva e ha
/// l'email: un solo `find {$in}` sulle chiavi dei messaggi e un insert per i
/// soli messaggi senza avviso (l'indice unico resta la garanzia contro le
/// corse).
async fn scan_box(
    db: &Database,
    spool_root: &Path,
    tenant: &TenantSlug,
    mailbox: &VoicemailBox,
) -> Result<usize, NotifyError> {
    if !mailbox.enabled || mailbox.email.is_none() {
        return Ok(0);
    }
    let since = match mailbox.email_since {
        Some(since) => since,
        None => {
            let now = DateTime::now();
            init_email_since(db, &mailbox.extension, now).await?;
            now
        }
    };
    let since_s = since.timestamp_millis().div_euclid(1000);
    let Ok(spool_box) = Mailbox::new(spool_root, tenant.as_str(), &mailbox.extension) else {
        // Interno non fatto di sole cifre: non ha spool.
        return Ok(0);
    };
    let messages: Vec<spool::VmMessage> = blocking(move || spool::list(&spool_box))
        .await?
        .into_iter()
        .filter(|message| message.origtime.timestamp_millis().div_euclid(1000) >= since_s)
        .collect();
    let keys: Vec<String> = messages.iter().map(|message| message.id.clone()).collect();
    let known = notified_keys(db, &keys).await?;
    let mut enqueued = 0;
    for message in messages {
        if known.contains(&message.id) {
            continue;
        }
        let meta = MessageMeta {
            origtime: message.origtime.timestamp_millis().div_euclid(1000),
            callerid: message.caller,
            duration_s: message.duration_s,
        };
        if enqueue_notification(db, &message.id, &mailbox.extension, &meta).await? {
            enqueued += 1;
        }
    }
    Ok(enqueued)
}

/// Tipo dell'allegato dall'estensione del file audio.
pub(crate) fn audio_content_type(path: &Path) -> &'static str {
    match path.extension().and_then(|ext| ext.to_str()) {
        Some("wav" | "WAV") => "audio/wav",
        Some("gsm") => "audio/x-gsm",
        Some("mp3") => "audio/mpeg",
        Some("ogg") => "audio/ogg",
        _ => "application/octet-stream",
    }
}

/// L'audio del messaggio, se c'è ancora.
async fn attachment_for(
    spool_root: &Path,
    tenant: &TenantSlug,
    notification: &VoicemailNotification,
) -> Result<Option<Attachment>, NotifyError> {
    let spool_box = Mailbox::new(spool_root, tenant.as_str(), &notification.mailbox)?;
    let id = notification.key.clone();
    let path = blocking(move || spool::audio_path(&spool_box, &id)).await?;
    let Some(path) = path else {
        return Ok(None);
    };
    let read_path = path.clone();
    let data = tokio::task::spawn_blocking(move || std::fs::read(read_path))
        .await
        .map_err(|_| NotifyError::Join)?;
    match data {
        Ok(data) => {
            let extension = path
                .extension()
                .and_then(|ext| ext.to_str())
                .unwrap_or("wav");
            Ok(Some(Attachment {
                filename: format!("{ATTACHMENT_NAME}.{extension}"),
                content_type: audio_content_type(&path).to_string(),
                data,
            }))
        }
        // Cancellato fra la ricerca e la lettura.
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(NotifyError::Spool(spool::SpoolError::Io(error))),
    }
}

/// Fuso del tenant per `{date}`; Europa/Roma se quello salvato non si trova.
fn tenant_zone(name: &str) -> jiff::tz::TimeZone {
    jiff::tz::TimeZone::get(name)
        .or_else(|_| jiff::tz::TimeZone::get(yggdrasil_telephony::settings::DEFAULT_TIMEZONE))
        .unwrap_or(jiff::tz::TimeZone::UTC)
}

/// Spedisce gli avvisi del tenant dovuti a `now`. `retry_delays` sono le
/// attese dopo ogni tentativo fallito. Restituisce quanti avvisi ha
/// spedito.
pub async fn deliver_due(
    mongo: &MongoContext,
    spool_root: &Path,
    tenant: &TenantSlug,
    now: DateTime,
    retry_delays: &[Duration],
) -> Result<usize, NotifyError> {
    let db = mongo.tenant(tenant);
    let due = due_notifications(&db, now).await?;
    if due.is_empty() {
        return Ok(0);
    }
    let smtp = resolve_smtp(mongo, tenant).await?;
    let template = get_email_template(&db).await?;
    let zone = tenant_zone(&get_settings(&db).await?.timezone);
    let mut sent = 0;
    for notification in due {
        let Some(settings) = &smtp else {
            mark_not_configured(&db, &notification.key).await?;
            tracing::warn!(
                "tenant {}: avviso di un messaggio vocale non spedito, nessun server SMTP configurato",
                tenant.as_str()
            );
            continue;
        };
        let mailbox = get_box(&db, &notification.mailbox).await?;
        let Some((mailbox, to)) = mailbox.and_then(|m| m.email.clone().map(|to| (m, to))) else {
            mark_failed(&db, &notification.key).await?;
            tracing::warn!(
                "tenant {}: avviso di un messaggio vocale non spedito, la casella non ha più un indirizzo email",
                tenant.as_str()
            );
            continue;
        };
        let received = jiff::Timestamp::from_second(notification.meta.origtime)
            .unwrap_or(jiff::Timestamp::UNIX_EPOCH)
            .to_zoned(zone.clone());
        let (subject, body) = render_template(
            &template,
            &EmailMeta {
                mailbox: notification.mailbox.clone(),
                caller: notification.meta.callerid.clone(),
                duration_s: notification.meta.duration_s,
                received,
            },
        );
        let attachment = if mailbox.attach {
            match attachment_for(spool_root, tenant, &notification).await {
                Ok(Some(attachment)) => Some(attachment),
                Ok(None) => {
                    tracing::warn!(
                        "tenant {}: audio del messaggio vocale assente, avviso senza allegato",
                        tenant.as_str()
                    );
                    None
                }
                Err(error) => {
                    tracing::warn!(
                        "tenant {}: audio del messaggio vocale non leggibile, avviso senza allegato: {error}",
                        tenant.as_str()
                    );
                    None
                }
            }
        } else {
            None
        };
        // Si cancella solo un messaggio il cui audio parte con l'email: senza
        // allegato (disattivato, assente o illeggibile) il messaggio resta.
        let audio_attached = attachment.is_some();
        let mail = OutgoingMail {
            to,
            subject,
            body,
            attachment,
        };
        match send_mail(settings, mail).await {
            Ok(()) => {
                mark_sent(&db, &notification.key).await?;
                sent += 1;
                if mailbox.delete_after_email && audio_attached {
                    delete_message(spool_root, tenant, &notification).await;
                }
            }
            Err(error) => {
                let attempt = notification.attempt.saturating_add(1);
                match retry_delays.get(notification.attempt as usize) {
                    Some(delay) => {
                        let delay_ms = i64::try_from(delay.as_millis()).unwrap_or(i64::MAX);
                        let next_at =
                            DateTime::from_millis(now.timestamp_millis().saturating_add(delay_ms));
                        mark_retry(&db, &notification.key, attempt, next_at).await?;
                        tracing::warn!(
                            "tenant {}: avviso di un messaggio vocale non spedito (tentativo {attempt}), nuovo tentativo fra {} s: {error}",
                            tenant.as_str(),
                            delay.as_secs()
                        );
                    }
                    None => {
                        mark_failed(&db, &notification.key).await?;
                        tracing::warn!(
                            "tenant {}: avviso di un messaggio vocale fallito dopo {attempt} tentativi: {error}",
                            tenant.as_str()
                        );
                    }
                }
            }
        }
    }
    Ok(sent)
}

/// `delete_after_email` dopo un invio riuscito con l'audio: un messaggio che non c'è più
/// non è un errore, l'avviso resta spedito.
async fn delete_message(
    spool_root: &Path,
    tenant: &TenantSlug,
    notification: &VoicemailNotification,
) {
    let spool_box = match Mailbox::new(spool_root, tenant.as_str(), &notification.mailbox) {
        Ok(spool_box) => spool_box,
        Err(error) => {
            tracing::warn!(
                "tenant {}: messaggio vocale non cancellato dopo l'avviso: {error}",
                tenant.as_str()
            );
            return;
        }
    };
    let id = notification.key.clone();
    if let Err(error) = blocking(move || spool::delete(&spool_box, &id)).await {
        tracing::warn!(
            "tenant {}: messaggio vocale non cancellato dopo l'avviso: {error}",
            tenant.as_str()
        );
    }
}

/// Scansione di tutti i tenant attivi. Gli errori restano nel log.
async fn scan_all(mongo: &MongoContext, spool_root: &Path) {
    for tenant in active_tenants(mongo).await {
        if let Err(error) = scan_tenant(mongo, spool_root, &tenant).await {
            tracing::warn!(
                "tenant {}: scansione delle caselle vocali per gli avvisi non riuscita: {error}",
                tenant.as_str()
            );
        }
    }
}

/// Giri di spedizione in corso, uno al più per tenant. Ogni tenant spedisce
/// nel suo task: un server SMTP lento o che tace (fino a
/// [`SMTP_TIMEOUT`](crate::voicemail::mailer::SMTP_TIMEOUT) per passo) ferma
/// solo i suoi avvisi, mai quelli degli altri tenant.
#[derive(Default)]
struct Deliveries {
    running: tokio::task::JoinSet<()>,
    /// Tenant con un giro in corso, per id del task.
    busy: std::collections::HashMap<tokio::task::Id, String>,
}

impl Deliveries {
    /// Toglie i giri finiti: il loro tenant può ripartire.
    fn reap(&mut self) {
        while let Some(done) = self.running.try_join_next_with_id() {
            let id = match done {
                Ok((id, ())) => id,
                Err(error) => {
                    if error.is_panic() {
                        tracing::warn!("giro di spedizione degli avvisi vocali interrotto");
                    }
                    error.id()
                }
            };
            self.busy.remove(&id);
        }
    }

    /// Avvia un giro di spedizione per ogni tenant attivo che non ne ha già
    /// uno in corso. Gli errori restano nel log.
    async fn start(
        &mut self,
        mongo: &Arc<MongoContext>,
        spool_root: &Path,
        retry_delays: &Arc<[Duration]>,
    ) {
        self.reap();
        for tenant in active_tenants(mongo).await {
            if self.busy.values().any(|slug| slug == tenant.as_str()) {
                continue;
            }
            let slug = tenant.as_str().to_string();
            let (mongo, spool_root, retry_delays) = (
                mongo.clone(),
                spool_root.to_path_buf(),
                retry_delays.clone(),
            );
            let handle = self.running.spawn(async move {
                if let Err(error) =
                    deliver_due(&mongo, &spool_root, &tenant, DateTime::now(), &retry_delays).await
                {
                    tracing::warn!(
                        "tenant {}: spedizione degli avvisi dei messaggi vocali non riuscita: {error}",
                        tenant.as_str()
                    );
                }
            });
            self.busy.insert(handle.id(), slug);
        }
    }

    /// Allo spegnimento: i giri in corso hanno [`SHUTDOWN_GRACE`] per
    /// registrare l'esito, poi si interrompono. Un invio interrotto prima di
    /// essere registrato resta in coda e si ritenta al riavvio.
    async fn shutdown(mut self) {
        let _ = tokio::time::timeout(SHUTDOWN_GRACE, async {
            while self.running.join_next().await.is_some() {}
        })
        .await;
        self.running.abort_all();
    }
}

/// Caselle toccate dagli eventi dello spool dall'ultima scansione mirata.
#[derive(Default)]
struct Touched {
    /// (slug, numero della casella).
    boxes: std::collections::BTreeSet<(String, String)>,
    /// Un evento con un percorso che non si riconosce: scansione completa.
    unknown: bool,
}

/// Slug e numero della casella da un percorso dello spool
/// (`<radice>/tenant-<slug>/<numero>/INBOX/...`).
fn mailbox_of(spool_root: &Path, path: &Path) -> Option<(String, String)> {
    let mut parts = path.strip_prefix(spool_root).ok()?.components();
    let Some(Component::Normal(tenant)) = parts.next() else {
        return None;
    };
    let Some(Component::Normal(number)) = parts.next() else {
        return None;
    };
    let slug = tenant.to_str()?.strip_prefix("tenant-")?;
    Some((slug.to_string(), number.to_str()?.to_string()))
}

/// Scansione delle sole caselle toccate. Gli errori restano nel log.
async fn scan_touched(mongo: &MongoContext, spool_root: &Path, boxes: Vec<(String, String)>) {
    for (slug, number) in boxes {
        let Ok(tenant) = TenantSlug::parse(&slug) else {
            continue;
        };
        if let Err(error) = scan_mailbox(mongo, spool_root, &tenant, &number).await {
            tracing::warn!(
                "tenant {}: scansione della casella vocale per gli avvisi non riuscita: {error}",
                tenant.as_str()
            );
        }
    }
}

async fn active_tenants(mongo: &MongoContext) -> Vec<TenantSlug> {
    match yggdrasil_db::list_active_tenants(mongo).await {
        Ok(tenants) => tenants
            .into_iter()
            .filter_map(|tenant| TenantSlug::parse(&tenant.slug).ok())
            .collect(),
        Err(error) => {
            tracing::warn!("avvisi dei messaggi vocali: elenco dei tenant non leggibile: {error}");
            Vec::new()
        }
    }
}

/// `true` per un cambiamento in una cartella `INBOX`: file creato, scritto,
/// rinominato o tolto. Aperture, letture, chiusure e metadati no: sono anche
/// le letture della scansione stessa (`spool::list`, l'audio dell'allegato),
/// e sveglierebbero un'altra scansione a ogni giro.
fn touches_inbox(event: &notify::Event) -> bool {
    use notify::EventKind;
    use notify::event::ModifyKind;
    let change = match &event.kind {
        EventKind::Create(_) | EventKind::Remove(_) => true,
        EventKind::Modify(kind) => !matches!(kind, ModifyKind::Metadata(_)),
        EventKind::Access(_) | EventKind::Any | EventKind::Other => false,
    };
    change
        && event.paths.iter().any(|path| {
            path.components()
                .any(|component| component == Component::Normal("INBOX".as_ref()))
        })
}

/// Osservatore ricorsivo della radice dello spool; `None` se la radice non
/// c'è ancora (la crea Asterisk) o l'osservatore non parte.
fn start_watcher(
    spool_root: &Path,
    wake: Arc<tokio::sync::Notify>,
    touched: Arc<std::sync::Mutex<Touched>>,
) -> Option<RecommendedWatcher> {
    if !spool_root.is_dir() {
        return None;
    }
    let root = spool_root.to_path_buf();
    let handler = move |event: notify::Result<notify::Event>| {
        // Un errore dell'osservatore non perde avvisi: c'è la scansione.
        let Ok(event) = event else {
            return;
        };
        if !touches_inbox(&event) {
            return;
        }
        // Un lucchetto avvelenato (mai: nessun panico lo tiene) diventa una
        // scansione completa dal lato del task.
        if let Ok(mut touched) = touched.lock() {
            for path in &event.paths {
                match mailbox_of(&root, path) {
                    Some(mailbox) => {
                        touched.boxes.insert(mailbox);
                    }
                    None => touched.unknown = true,
                }
            }
        }
        wake.notify_one();
    };
    // Solo creazioni, modifiche e rimozioni: il predefinito di notify 9
    // aggiunge aperture e chiusure.
    let config = notify::Config::default().with_event_kinds(notify::EventKindMask::CORE);
    let watcher = RecommendedWatcher::new(handler, config).and_then(|mut w| {
        w.watch(spool_root, RecursiveMode::Recursive)?;
        Ok(w)
    });
    match watcher {
        Ok(watcher) => Some(watcher),
        Err(error) => {
            tracing::warn!(
                "osservatore dello spool delle caselle non attivo, resta la scansione ogni {} s: {error}",
                SCAN_EVERY.as_secs()
            );
            None
        }
    }
}

/// Task degli avvisi email: osservatore dello spool più scansione ogni
/// `config.scan_every`, accodamento e spedizione con i ritentativi. Non
/// blocca l'avvio (MongoDB o SMTP giù sono solo log) e si ferma con
/// `shutdown`.
pub async fn run_voicemail_notifier(
    mongo: Arc<MongoContext>,
    spool_root: PathBuf,
    config: NotifierConfig,
    shutdown: CancellationToken,
) {
    let wake = Arc::new(tokio::sync::Notify::new());
    let touched = Arc::new(std::sync::Mutex::new(Touched::default()));
    let retry_delays: Arc<[Duration]> = config.retry_delays.clone().into();
    let mut deliveries = Deliveries::default();
    let mut watcher: Option<RecommendedWatcher> = None;
    let mut watcher_failed = false;
    let mut next_scan = Instant::now();
    let mut next_deliver = Instant::now();
    // Caselle da scansionare al prossimo giro, dagli eventi dello spool.
    let mut mailboxes: Vec<(String, String)> = Vec::new();
    loop {
        if watcher.is_none() && !watcher_failed && spool_root.is_dir() {
            watcher = start_watcher(&spool_root, wake.clone(), touched.clone());
            // Un osservatore che non parte non si riprova a ogni giro: il
            // log lo ha detto una volta, la scansione resta.
            watcher_failed = watcher.is_none();
        }
        let now = Instant::now();
        let scan = now >= next_scan;
        if scan || now >= next_deliver {
            let boxes = std::mem::take(&mut mailboxes);
            let stopped = {
                let work = async {
                    if scan {
                        scan_all(&mongo, &spool_root).await;
                    } else if !boxes.is_empty() {
                        scan_touched(&mongo, &spool_root, boxes).await;
                    }
                    deliveries.start(&mongo, &spool_root, &retry_delays).await;
                };
                tokio::pin!(work);
                tokio::select! {
                    () = &mut work => false,
                    () = shutdown.cancelled() => {
                        // MongoDB irraggiungibile non trattiene lo spegnimento.
                        let _ = tokio::time::timeout(SHUTDOWN_GRACE, &mut work).await;
                        true
                    }
                }
            };
            if stopped {
                deliveries.shutdown().await;
                return;
            }
            if scan {
                next_scan = Instant::now() + config.scan_every;
            }
            next_deliver = Instant::now() + config.deliver_every;
        }
        let deadline = next_scan.min(next_deliver);
        let stopped = tokio::select! {
            () = shutdown.cancelled() => true,
            () = tokio::time::sleep_until(deadline) => false,
            () = wake.notified() => {
                let stopped = tokio::select! {
                    () = shutdown.cancelled() => true,
                    () = tokio::time::sleep(config.settle) => false,
                };
                // Le caselle toccate fino a qui (anche durante l'attesa).
                let taken = match touched.lock() {
                    Ok(mut touched) => std::mem::take(&mut *touched),
                    Err(_) => Touched {
                        unknown: true,
                        ..Touched::default()
                    },
                };
                if taken.unknown {
                    next_scan = Instant::now();
                } else {
                    mailboxes.extend(taken.boxes);
                    next_deliver = Instant::now();
                }
                stopped
            }
        };
        if stopped {
            deliveries.shutdown().await;
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{audio_content_type, mailbox_of, touches_inbox};
    use std::path::{Path, PathBuf};

    #[test]
    fn only_inbox_changes_wake_the_scan() {
        use notify::EventKind;
        use notify::event::{
            AccessKind, AccessMode, CreateKind, DataChange, MetadataKind, ModifyKind, RemoveKind,
            RenameMode,
        };
        let event =
            |kind: EventKind, path: &str| notify::Event::new(kind).add_path(PathBuf::from(path));
        let txt = "/s/tenant-acme/100/INBOX/msg0000.txt";
        let created = EventKind::Create(CreateKind::File);
        // Un file nuovo, scritto, rinominato o tolto in INBOX sveglia la
        // scansione.
        assert!(touches_inbox(&event(created, txt)));
        assert!(touches_inbox(&event(
            EventKind::Modify(ModifyKind::Name(RenameMode::To)),
            txt
        )));
        assert!(touches_inbox(&event(
            EventKind::Modify(ModifyKind::Data(DataChange::Any)),
            txt
        )));
        assert!(touches_inbox(&event(
            EventKind::Remove(RemoveKind::File),
            txt
        )));
        assert!(touches_inbox(&event(created, "/s/tenant-acme/100/INBOX")));
        // Le letture del task stesso no: aperture, chiusure, accessi e
        // metadati.
        for kind in [
            EventKind::Access(AccessKind::Open(AccessMode::Any)),
            EventKind::Access(AccessKind::Close(AccessMode::Read)),
            EventKind::Access(AccessKind::Read),
            EventKind::Modify(ModifyKind::Metadata(MetadataKind::AccessTime)),
            EventKind::Any,
        ] {
            assert!(!touches_inbox(&event(kind, txt)), "{kind:?}");
        }
        // Fuori da INBOX no.
        assert!(!touches_inbox(&event(
            created,
            "/s/tenant-acme/100/tmp/abc.wav"
        )));
        assert!(!touches_inbox(&event(
            created,
            "/s/tenant-acme/100/Old/msg0000.txt"
        )));
    }

    #[test]
    fn event_path_gives_the_mailbox() {
        let root = Path::new("/s");
        assert_eq!(
            mailbox_of(root, Path::new("/s/tenant-acme/100/INBOX/msg0000.txt")),
            Some(("acme".to_string(), "100".to_string()))
        );
        assert_eq!(
            mailbox_of(root, Path::new("/s/tenant-acme/100/INBOX")),
            Some(("acme".to_string(), "100".to_string()))
        );
        assert_eq!(mailbox_of(root, Path::new("/s/altro/100/INBOX")), None);
        assert_eq!(
            mailbox_of(root, Path::new("/x/tenant-acme/100/INBOX")),
            None
        );
        assert_eq!(mailbox_of(root, Path::new("/s/tenant-acme")), None);
    }

    #[test]
    fn attachment_type_follows_the_extension() {
        assert_eq!(audio_content_type(Path::new("msg0000.wav")), "audio/wav");
        assert_eq!(audio_content_type(Path::new("msg0000.gsm")), "audio/x-gsm");
        assert_eq!(
            audio_content_type(Path::new("msg0000.xyz")),
            "application/octet-stream"
        );
    }
}
