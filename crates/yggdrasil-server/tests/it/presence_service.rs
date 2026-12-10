//! Servizio della presenza (`services::presence`, spec della Fase 4, pezzo
//! 6, §6, §9, §11): ambito, non disturbare scritto sempre via `ygg-dnd` e
//! copiato in MongoDB dopo la risposta, stato manuale, eventi `YggDnd` del
//! dialplan, riallineamento da AstDB, postazioni, cancellazione degli
//! interni, audit e catalogo del backup. AstDB è un finto configurabile
//! dietro l'astrazione `AstDb` (in produzione ARI e il context `ygg-dnd`,
//! provato in `yggdrasil-ari/tests/it/astdb.rs`); i cambi annunciati si
//! leggono dall'osservatore di `PresenceShared`.

use crate::common;

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender};
use yggdrasil_ari::CallEvent;
use yggdrasil_db::{TenantDocument, TenantSlug, TenantStatus};
use yggdrasil_server::AppState;
use yggdrasil_server::TenantContext;
use yggdrasil_server::backup::catalog::{Classification, DbKind, classify};
use yggdrasil_server::services::ServiceError;
use yggdrasil_server::services::astdb::{AstDb, AstDbError, AstDbFuture, DndOp, DndReply, HotDesk};
use yggdrasil_server::services::audit;
use yggdrasil_server::services::page::PageRequest;
use yggdrasil_server::services::presence::{self, PresenceChange, PresenceFilter, PresenceScope};
use yggdrasil_telephony::extension as domain;
use yggdrasil_telephony::presence::{self as store, PresenceSource, PresenceStatus};

const ACTOR: &str = "user-1";

/// Una richiesta vista dal finto `ygg-dnd`: operazione, slug, interno (o
/// postazione) e origine.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Request {
    op: &'static str,
    slug: String,
    extension: String,
    source: String,
}

fn op_name(op: DndOp) -> &'static str {
    match op {
        DndOp::On => "on",
        DndOp::Off => "off",
        DndOp::Seed => "seed",
        DndOp::Clear => "clear",
    }
}

/// AstDB finto: le chiavi (`/ygg/acme/dnd/101`) in memoria, le richieste a
/// `ygg-dnd` con le regole del dialplan (`prev` dalla chiave, `seed` solo
/// se manca, `clear` la cancella) e, se c'è un canale degli eventi, il
/// `UserEvent(YggDnd,…)` che il dialplan manda con la risposta.
#[derive(Default)]
struct Fake {
    db: Mutex<BTreeMap<String, String>>,
    requests: Mutex<Vec<Request>>,
    /// Asterisk non risponde: ogni operazione va in timeout.
    down: AtomicBool,
    /// Se presente, `dnd` aspetta un permesso prima di rispondere.
    gate: Mutex<Option<Arc<tokio::sync::Semaphore>>>,
    /// Canale degli eventi ARI: il `YggDnd` della risposta ci passa.
    events: Mutex<Option<UnboundedSender<CallEvent>>>,
    /// Evento mandato subito dopo il `YggDnd` di una risposta (un `*79` dal
    /// telefono un attimo dopo), una volta sola.
    then: Mutex<Option<CallEvent>>,
    /// Ritardo della risposta dopo gli eventi.
    reply_delay: Mutex<Duration>,
    next_req: AtomicUsize,
}

impl Fake {
    fn new() -> Arc<Fake> {
        Arc::new(Fake::default())
    }

    fn key(slug: &str, extension: &str) -> String {
        format!("/ygg/{slug}/dnd/{extension}")
    }

    fn set_key(&self, extension: &str, value: &str) {
        self.db
            .lock()
            .unwrap()
            .insert(Fake::key("acme", extension), value.to_string());
    }

    fn key_of(&self, extension: &str) -> Option<String> {
        self.db
            .lock()
            .unwrap()
            .get(&Fake::key("acme", extension))
            .cloned()
    }

    fn requests(&self) -> Vec<Request> {
        self.requests.lock().unwrap().clone()
    }

    fn dnd_requests(&self) -> Vec<Request> {
        self.requests()
            .into_iter()
            .filter(|request| request.op != "desk")
            .collect()
    }

    fn check(&self) -> Result<(), AstDbError> {
        if self.down.load(Ordering::SeqCst) {
            return Err(AstDbError::Timeout);
        }
        Ok(())
    }
}

impl AstDb for Fake {
    fn get<'a>(&'a self, family: &'a str, key: &'a str) -> AstDbFuture<'a, Option<String>> {
        Box::pin(async move {
            self.check()?;
            Ok(self
                .db
                .lock()
                .unwrap()
                .get(&format!("/{family}/{key}"))
                .cloned())
        })
    }

    fn put<'a>(&'a self, family: &'a str, key: &'a str, value: &'a str) -> AstDbFuture<'a, ()> {
        Box::pin(async move {
            self.check()?;
            self.db
                .lock()
                .unwrap()
                .insert(format!("/{family}/{key}"), value.to_string());
            Ok(())
        })
    }

    fn del<'a>(&'a self, family: &'a str, key: &'a str) -> AstDbFuture<'a, bool> {
        Box::pin(async move {
            self.check()?;
            Ok(self
                .db
                .lock()
                .unwrap()
                .remove(&format!("/{family}/{key}"))
                .is_some())
        })
    }

    fn del_if<'a>(
        &'a self,
        family: &'a str,
        key: &'a str,
        expected: &'a str,
    ) -> AstDbFuture<'a, bool> {
        Box::pin(async move {
            self.check()?;
            let full = format!("/{family}/{key}");
            let mut db = self.db.lock().unwrap();
            if db.get(&full).map(String::as_str) == Some(expected) {
                db.remove(&full);
                Ok(true)
            } else {
                Ok(false)
            }
        })
    }

    fn tree<'a>(&'a self, family: &'a str) -> AstDbFuture<'a, Vec<(String, String)>> {
        Box::pin(async move {
            self.check()?;
            let prefix = format!("/{family}/");
            Ok(self
                .db
                .lock()
                .unwrap()
                .iter()
                .filter_map(|(k, v)| {
                    k.strip_prefix(&prefix)
                        .filter(|rest| !rest.contains('/'))
                        .map(|rest| (rest.to_string(), v.clone()))
                })
                .collect())
        })
    }

    fn dnd<'a>(
        &'a self,
        slug: &'a str,
        extension: &'a str,
        op: DndOp,
        source: &'a str,
    ) -> AstDbFuture<'a, DndReply> {
        Box::pin(async move {
            self.requests.lock().unwrap().push(Request {
                op: op_name(op),
                slug: slug.to_string(),
                extension: extension.to_string(),
                source: source.to_string(),
            });
            self.check()?;
            let gate = self.gate.lock().unwrap().clone();
            if let Some(gate) = gate {
                gate.acquire().await.unwrap().forget();
            }
            let req = format!("r{}", self.next_req.fetch_add(1, Ordering::SeqCst) + 1);
            let key = Fake::key(slug, extension);
            let (dnd, prev, event_source) = {
                let mut db = self.db.lock().unwrap();
                let prev = db.get(&key).map(String::as_str) == Some("1");
                match op {
                    DndOp::On => {
                        db.insert(key, "1".to_string());
                        (true, prev, source)
                    }
                    DndOp::Off => {
                        db.insert(key, "0".to_string());
                        (false, prev, source)
                    }
                    DndOp::Seed => match db.entry(key) {
                        std::collections::btree_map::Entry::Occupied(_) => (prev, prev, "sync"),
                        std::collections::btree_map::Entry::Vacant(slot) => {
                            slot.insert("1".to_string());
                            (true, false, "sync")
                        }
                    },
                    DndOp::Clear => {
                        db.remove(&key);
                        return Ok(DndReply {
                            req,
                            dnd: false,
                            prev: false,
                        });
                    }
                }
            };
            let events = self.events.lock().unwrap().clone();
            if let Some(events) = events {
                let _ = events.send(ygg_dnd(
                    "Local/answer@ygg-dnd-00000001;1",
                    &[
                        ("slug", slug),
                        ("extension", extension),
                        ("dnd", flag(dnd)),
                        ("prev", flag(prev)),
                        ("source", event_source),
                        ("req", &req),
                    ],
                ));
                if let Some(then) = self.then.lock().unwrap().take() {
                    let _ = events.send(then);
                }
            }
            let delay = *self.reply_delay.lock().unwrap();
            if !delay.is_zero() {
                tokio::time::sleep(delay).await;
            }
            Ok(DndReply { req, dnd, prev })
        })
    }

    fn dnd_desk<'a>(&'a self, slug: &'a str, desk: &'a str) -> AstDbFuture<'a, ()> {
        Box::pin(async move {
            self.requests.lock().unwrap().push(Request {
                op: "desk",
                slug: slug.to_string(),
                extension: desk.to_string(),
                source: String::new(),
            });
            self.check()
        })
    }
}

fn flag(value: bool) -> &'static str {
    if value { "1" } else { "0" }
}

/// `UserEvent(YggDnd,…)` dal canale `channel` con i campi dati.
fn ygg_dnd(channel: &str, fields: &[(&str, &str)]) -> CallEvent {
    let channel: yggdrasil_ari::AriChannel = serde_json::from_value(serde_json::json!({
        "id": "1700000000.1",
        "name": channel,
        "state": "Up",
    }))
    .unwrap();
    let userevent = fields
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
    CallEvent::Event {
        at_ms: 1,
        event: yggdrasil_ari::AriCallEvent::ChannelUserevent {
            channel,
            eventname: "YggDnd".to_string(),
            userevent,
        },
    }
}

/// `YggDnd` partito dal telefono dell'interno (`req` presente e vuoto).
fn phone_event(extension: &str, dnd: bool, prev: bool) -> CallEvent {
    ygg_dnd(
        &format!("PJSIP/acme-{extension}-00000010"),
        &[
            ("slug", "acme"),
            ("extension", extension),
            ("dnd", flag(dnd)),
            ("prev", flag(prev)),
            ("source", "phone"),
            ("req", ""),
        ],
    )
}

async fn state(
    mongo: &common::TestMongo,
    config_dir: &std::path::Path,
    astdb: Option<Arc<dyn AstDb>>,
) -> AppState {
    AppState {
        contacts_lookup: Default::default(),
        mongo: Arc::new(
            yggdrasil_db::MongoContext::connect(&mongo.uri)
                .await
                .unwrap(),
        ),
        key: common::test_cookie_key(),
        shutdown: tokio_util::sync::CancellationToken::new(),
        asterisk_reload: Arc::new(tokio::sync::Notify::new()),
        asterisk_status: yggdrasil_asterisk_supervisor::status_channel().1,
        active_calls: tokio::sync::watch::channel(yggdrasil_ari::ActiveCalls::Unavailable).1,
        ari: None,
        hotdesk: HotDesk::new(astdb).with_orphan_min_age(Duration::ZERO),
        services: Default::default(),
        security: Default::default(),
        backup: Default::default(),
        asterisk_config_dir: config_dir.to_path_buf(),
        asterisk_data_dir: config_dir.to_path_buf(),
        asterisk_control: yggdrasil_asterisk_supervisor::control_channel().0,
        sip_tls: Default::default(),
        provisioning: Default::default(),
        tftp: Default::default(),
    }
}

/// Tenant `acme` con gli interni 101 (Mario), 102 (Anna) e la postazione
/// 190.
async fn setup(state: &AppState) -> TenantContext {
    state
        .mongo
        .control()
        .collection::<TenantDocument>("tenants")
        .insert_one(TenantDocument {
            slug: "acme".to_string(),
            display_name: "acme".to_string(),
            status: TenantStatus::Active,
            created_at: mongodb::bson::DateTime::now(),
        })
        .await
        .unwrap();
    let slug = TenantSlug::parse("acme").unwrap();
    let db = state.mongo.tenant(&slug);
    yggdrasil_db::apply_pending(&db, &yggdrasil_telephony::TELEPHONY_MIGRATIONS)
        .await
        .unwrap();
    for (number, name) in [("101", "Mario"), ("102", "Anna"), ("190", "Sala")] {
        domain::create_extension(&db, number, name, "acme")
            .await
            .unwrap();
    }
    domain::set_extension_options(&db, "190", None, 1, None, true)
        .await
        .unwrap();
    TenantContext { slug, db }
}

async fn add_desk(ctx: &TenantContext, number: &str) {
    domain::create_extension(&ctx.db, number, "Sala", "acme")
        .await
        .unwrap();
    domain::set_extension_options(&ctx.db, number, None, 1, None, true)
        .await
        .unwrap();
}

async fn copy(ctx: &TenantContext, extension: &str) -> store::PresenceDoc {
    store::get(&ctx.db, extension).await.unwrap()
}

async fn set_copy(ctx: &TenantContext, extension: &str, dnd: bool) {
    store::set_dnd_copy(
        &ctx.db,
        extension,
        dnd,
        PresenceSource::Phone,
        mongodb::bson::DateTime::now(),
    )
    .await
    .unwrap();
}

async fn audit_entries(ctx: &TenantContext) -> Vec<audit::AuditEntry> {
    audit::list(&ctx.db)
        .await
        .unwrap()
        .into_iter()
        .filter(|entry| entry.action.starts_with("presence."))
        .collect()
}

fn drain(observer: &mut UnboundedReceiver<PresenceChange>) -> Vec<PresenceChange> {
    let mut changes = Vec::new();
    while let Ok(change) = observer.try_recv() {
        changes.push(change);
    }
    changes
}

fn first_page() -> PageRequest {
    PageRequest {
        limit: 50,
        after: None,
    }
}

fn assert_unavailable(error: ServiceError) {
    assert_eq!(
        error.status(),
        axum::http::StatusCode::SERVICE_UNAVAILABLE,
        "{error:?}"
    );
    match error {
        ServiceError::CallRefused { code, .. } => assert_eq!(code, "presence_unavailable"),
        other => panic!("atteso presence_unavailable: {other:?}"),
    }
}

/// Il task degli eventi della presenza, con il suo ingresso e lo
/// spegnimento.
struct EventTask {
    tx: UnboundedSender<CallEvent>,
    stop: tokio_util::sync::CancellationToken,
    task: tokio::task::JoinHandle<()>,
}

impl EventTask {
    fn start(state: &AppState) -> EventTask {
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        let stop = tokio_util::sync::CancellationToken::new();
        let cancelled = stop.clone();
        let task = tokio::spawn(presence::run_presence_events(
            state.mongo.clone(),
            state.hotdesk.clone(),
            state.services.events().clone(),
            rx,
            async move { cancelled.cancelled().await },
        ));
        EventTask { tx, stop, task }
    }

    async fn stop(self) {
        self.stop.cancel();
        self.task.await.unwrap();
    }
}

/// Aspetta che la copia di `extension` valga `dnd`.
async fn wait_copy(ctx: &TenantContext, extension: &str, dnd: bool) {
    for _ in 0..100 {
        if copy(ctx, extension).await.dnd == dnd {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("la copia di {extension} non è arrivata a {dnd}");
}

/// Aspetta che l'osservatore abbia almeno `n` cambi.
async fn wait_changes(
    observer: &mut UnboundedReceiver<PresenceChange>,
    n: usize,
) -> Vec<PresenceChange> {
    let mut changes = Vec::new();
    while changes.len() < n {
        match tokio::time::timeout(Duration::from_secs(5), observer.recv()).await {
            Ok(Some(change)) => changes.push(change),
            _ => panic!("attesi {n} cambi, arrivati {}", changes.len()),
        }
    }
    changes
}

// --- Ambito e letture ---

#[tokio::test]
async fn scope_all_and_only() {
    let tmp = tempfile::tempdir().unwrap();
    let mongo = common::start().await;
    let state = state(&mongo, tmp.path(), None).await;
    let ctx = setup(&state).await;

    let only = PresenceScope::Only("101".to_string());
    let own = presence::get(&state, &ctx, &only, "101").await.unwrap();
    assert_eq!(own.extension, "101");
    assert_eq!(own.name, "Mario");
    assert!(!own.dnd);
    assert_eq!(own.status, PresenceStatus::Available);
    assert_eq!(own.dnd_changed_at, None);
    assert_eq!(own.status_changed_at, None);
    assert_eq!(
        presence::get(&state, &ctx, &only, "102").await,
        Err(ServiceError::NotFound)
    );
    assert_eq!(
        presence::set_status(
            &state,
            &ctx,
            ACTOR,
            &only,
            "102",
            PresenceStatus::Away,
            PresenceSource::Api
        )
        .await,
        Err(ServiceError::NotFound)
    );
    let page = presence::list(
        &state,
        &ctx,
        &only,
        PresenceFilter::default(),
        &first_page(),
    )
    .await
    .unwrap();
    let numbers: Vec<&str> = page.items.iter().map(|v| v.extension.as_str()).collect();
    assert_eq!(numbers, ["101"]);

    // Con `All` tutti gli interni, anche senza documento; mai le postazioni.
    let page = presence::list(
        &state,
        &ctx,
        &PresenceScope::All,
        PresenceFilter::default(),
        &first_page(),
    )
    .await
    .unwrap();
    let numbers: Vec<&str> = page.items.iter().map(|v| v.extension.as_str()).collect();
    assert_eq!(numbers, ["101", "102"]);
    assert_eq!(page.next_after, None);

    // Cursore e filtri.
    set_copy(&ctx, "102", true).await;
    let page = presence::list(
        &state,
        &ctx,
        &PresenceScope::All,
        PresenceFilter::default(),
        &PageRequest {
            limit: 1,
            after: None,
        },
    )
    .await
    .unwrap();
    assert_eq!(page.items.len(), 1);
    assert_eq!(page.next_after.as_deref(), Some("101"));
    let page = presence::list(
        &state,
        &ctx,
        &PresenceScope::All,
        PresenceFilter {
            dnd: Some(true),
            status: None,
        },
        &first_page(),
    )
    .await
    .unwrap();
    let numbers: Vec<&str> = page.items.iter().map(|v| v.extension.as_str()).collect();
    assert_eq!(numbers, ["102"]);
    let page = presence::list(
        &state,
        &ctx,
        &PresenceScope::All,
        PresenceFilter {
            dnd: None,
            status: Some(PresenceStatus::Meeting),
        },
        &first_page(),
    )
    .await
    .unwrap();
    assert!(page.items.is_empty());

    // Il limite massimo dell'elenco.
    let page = presence::list(
        &state,
        &ctx,
        &PresenceScope::All,
        PresenceFilter::default(),
        &PageRequest {
            limit: 100_000,
            after: None,
        },
    )
    .await
    .unwrap();
    assert_eq!(page.items.len(), 2);
}

#[tokio::test]
async fn desk_or_unknown_not_found() {
    let tmp = tempfile::tempdir().unwrap();
    let mongo = common::start().await;
    let fake = Fake::new();
    let state = state(&mongo, tmp.path(), Some(fake.clone())).await;
    let ctx = setup(&state).await;
    let all = PresenceScope::All;
    for number in ["190", "999", "1;2"] {
        assert_eq!(
            presence::get(&state, &ctx, &all, number).await,
            Err(ServiceError::NotFound),
            "{number}"
        );
        assert_eq!(
            presence::set_dnd(&state, &ctx, ACTOR, &all, number, true, PresenceSource::Api).await,
            Err(ServiceError::NotFound),
            "{number}"
        );
        assert_eq!(
            presence::set_status(
                &state,
                &ctx,
                ACTOR,
                &all,
                number,
                PresenceStatus::Away,
                PresenceSource::Api
            )
            .await,
            Err(ServiceError::NotFound),
            "{number}"
        );
    }
    assert!(fake.requests().is_empty());
}

// --- Scritture del non disturbare ---

#[tokio::test]
async fn set_dnd_waits_for_reply() {
    let tmp = tempfile::tempdir().unwrap();
    let mongo = common::start().await;
    let fake = Fake::new();
    let gate = Arc::new(tokio::sync::Semaphore::new(0));
    *fake.gate.lock().unwrap() = Some(gate.clone());
    let state = state(&mongo, tmp.path(), Some(fake.clone())).await;
    let ctx = setup(&state).await;
    let mut observer = state.hotdesk.presence.observe();

    let all = PresenceScope::All;
    let write = presence::set_dnd(&state, &ctx, ACTOR, &all, "101", true, PresenceSource::Api);
    let check = async {
        tokio::time::sleep(Duration::from_millis(200)).await;
        // La richiesta è partita, la copia aspetta la risposta.
        assert_eq!(fake.dnd_requests().len(), 1);
        assert!(!copy(&ctx, "101").await.dnd);
        assert!(drain(&mut observer).is_empty());
        gate.add_permits(1);
    };
    let (view, ()) = tokio::join!(write, check);
    let view = view.unwrap();
    assert!(view.dnd);
    assert!(view.dnd_changed_at.is_some());
    let stored = copy(&ctx, "101").await;
    assert!(stored.dnd);
    assert_eq!(stored.dnd_source, Some(PresenceSource::Api));
    assert_eq!(
        fake.dnd_requests(),
        [Request {
            op: "on",
            slug: "acme".to_string(),
            extension: "101".to_string(),
            source: "api".to_string(),
        }]
    );
    let changes = drain(&mut observer);
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].tenant, "acme");
    assert_eq!(changes[0].extension, "101");
    assert_eq!(changes[0].name, "Mario");
    assert!(changes[0].dnd);
    assert_eq!(changes[0].status, PresenceStatus::Available);
    assert_eq!(changes[0].changed, ["dnd"]);
    assert_eq!(changes[0].source, PresenceSource::Api);
}

#[tokio::test]
async fn set_dnd_same_value_still_written() {
    let tmp = tempfile::tempdir().unwrap();
    let mongo = common::start().await;
    let fake = Fake::new();
    let state = state(&mongo, tmp.path(), Some(fake.clone())).await;
    let ctx = setup(&state).await;
    fake.set_key("101", "1");
    set_copy(&ctx, "101", true).await;
    let mut observer = state.hotdesk.presence.observe();

    let view = presence::set_dnd(
        &state,
        &ctx,
        ACTOR,
        &PresenceScope::All,
        "101",
        true,
        PresenceSource::Panel,
    )
    .await
    .unwrap();
    assert!(view.dnd);
    // La richiesta va sempre ad Asterisk.
    assert_eq!(fake.dnd_requests().len(), 1);
    assert_eq!(fake.dnd_requests()[0].op, "on");
    assert_eq!(fake.dnd_requests()[0].source, "panel");
    // `prev` uguale: nessun audit, nessun annuncio.
    assert!(audit_entries(&ctx).await.is_empty());
    assert!(drain(&mut observer).is_empty());
}

#[tokio::test]
async fn stale_copy_patch_realigns() {
    let tmp = tempfile::tempdir().unwrap();
    let mongo = common::start().await;
    let fake = Fake::new();
    let state = state(&mongo, tmp.path(), Some(fake.clone())).await;
    let ctx = setup(&state).await;
    fake.set_key("101", "1");
    let mut observer = state.hotdesk.presence.observe();

    let view = presence::patch(
        &state,
        &ctx,
        ACTOR,
        &PresenceScope::All,
        "101",
        Some(true),
        None,
        PresenceSource::Api,
    )
    .await
    .unwrap();
    assert!(view.dnd);
    assert_eq!(fake.dnd_requests().len(), 1);
    assert!(copy(&ctx, "101").await.dnd);
    assert_eq!(
        copy(&ctx, "101").await.dnd_source,
        Some(PresenceSource::Sync)
    );
    // La chiave valeva già `1`: nessun audit, annuncio di riallineamento.
    assert!(audit_entries(&ctx).await.is_empty());
    let changes = drain(&mut observer);
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].source, PresenceSource::Sync);
    assert_eq!(changes[0].changed, ["dnd"]);
}

#[tokio::test]
async fn set_dnd_unavailable_changes_nothing() {
    let tmp = tempfile::tempdir().unwrap();
    let mongo = common::start().await;
    let fake = Fake::new();
    fake.down.store(true, Ordering::SeqCst);
    let state = state(&mongo, tmp.path(), Some(fake.clone())).await;
    let ctx = setup(&state).await;
    let mut observer = state.hotdesk.presence.observe();
    let all = PresenceScope::All;

    let error = presence::set_dnd(&state, &ctx, ACTOR, &all, "101", true, PresenceSource::Api)
        .await
        .unwrap_err();
    assert_unavailable(error);
    assert!(!copy(&ctx, "101").await.dnd);
    assert!(audit_entries(&ctx).await.is_empty());
    assert!(drain(&mut observer).is_empty());

    // Senza Asterisk collegato è lo stesso.
    let offline = AppState {
        hotdesk: HotDesk::new(None),
        ..state.clone()
    };
    let error = presence::set_dnd(
        &offline,
        &ctx,
        ACTOR,
        &all,
        "101",
        true,
        PresenceSource::Api,
    )
    .await
    .unwrap_err();
    assert_unavailable(error);
    assert!(!copy(&ctx, "101").await.dnd);
}

#[tokio::test]
async fn status_without_asterisk() {
    let tmp = tempfile::tempdir().unwrap();
    let mongo = common::start().await;
    let state = state(&mongo, tmp.path(), None).await;
    let ctx = setup(&state).await;
    let mut observer = state.hotdesk.presence.observe();

    let view = presence::set_status(
        &state,
        &ctx,
        ACTOR,
        &PresenceScope::All,
        "101",
        PresenceStatus::Meeting,
        PresenceSource::Tui,
    )
    .await
    .unwrap();
    assert_eq!(view.status, PresenceStatus::Meeting);
    assert!(view.status_changed_at.is_some());
    assert!(!view.dnd);
    assert_eq!(copy(&ctx, "101").await.status, PresenceStatus::Meeting);
    let changes = drain(&mut observer);
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].changed, ["status"]);
    assert_eq!(changes[0].source, PresenceSource::Tui);
    assert_eq!(changes[0].status, PresenceStatus::Meeting);
}

#[tokio::test]
async fn patch_both_dnd_first() {
    let tmp = tempfile::tempdir().unwrap();
    let mongo = common::start().await;
    let fake = Fake::new();
    fake.down.store(true, Ordering::SeqCst);
    let state = state(&mongo, tmp.path(), Some(fake.clone())).await;
    let ctx = setup(&state).await;
    let all = PresenceScope::All;

    let error = presence::patch(
        &state,
        &ctx,
        ACTOR,
        &all,
        "101",
        Some(true),
        Some(PresenceStatus::Away),
        PresenceSource::Api,
    )
    .await
    .unwrap_err();
    assert_unavailable(error);
    let stored = copy(&ctx, "101").await;
    assert!(!stored.dnd);
    assert_eq!(stored.status, PresenceStatus::Available);

    // Con Asterisk tutti e due, prima il non disturbare.
    fake.down.store(false, Ordering::SeqCst);
    let view = presence::patch(
        &state,
        &ctx,
        ACTOR,
        &all,
        "101",
        Some(true),
        Some(PresenceStatus::Away),
        PresenceSource::Api,
    )
    .await
    .unwrap();
    assert!(view.dnd);
    assert_eq!(view.status, PresenceStatus::Away);
    let actions: Vec<String> = audit_entries(&ctx)
        .await
        .into_iter()
        .map(|entry| entry.action)
        .collect();
    assert_eq!(actions, ["presence.dnd", "presence.status"]);
}

// --- Eventi del dialplan ---

#[tokio::test]
async fn phone_event_updates_copy_and_publishes() {
    let tmp = tempfile::tempdir().unwrap();
    let mongo = common::start().await;
    let fake = Fake::new();
    let state = state(&mongo, tmp.path(), Some(fake.clone())).await;
    let ctx = setup(&state).await;
    let mut observer = state.hotdesk.presence.observe();
    let task = EventTask::start(&state);

    task.tx.send(phone_event("101", true, false)).unwrap();
    let changes = wait_changes(&mut observer, 1).await;
    assert_eq!(changes[0].extension, "101");
    assert!(changes[0].dnd);
    assert_eq!(changes[0].source, PresenceSource::Phone);
    assert_eq!(changes[0].changed, ["dnd"]);
    let stored = copy(&ctx, "101").await;
    assert!(stored.dnd);
    assert_eq!(stored.dnd_source, Some(PresenceSource::Phone));
    // Dal telefono nessun audit e nessuna richiesta ad Asterisk.
    assert!(audit_entries(&ctx).await.is_empty());
    assert!(fake.requests().is_empty());

    task.stop().await;
}

#[tokio::test]
async fn duplicate_req_not_republished() {
    let tmp = tempfile::tempdir().unwrap();
    let mongo = common::start().await;
    let fake = Fake::new();
    let state = state(&mongo, tmp.path(), Some(fake.clone())).await;
    let ctx = setup(&state).await;
    let mut observer = state.hotdesk.presence.observe();
    let task = EventTask::start(&state);

    // Lo stesso `req` due volte: una sola copia e un solo annuncio.
    let reply = || {
        ygg_dnd(
            "Local/answer@ygg-dnd-00000007;1",
            &[
                ("slug", "acme"),
                ("extension", "102"),
                ("dnd", "1"),
                ("prev", "0"),
                ("source", "api"),
                ("req", "abc123"),
            ],
        )
    };
    task.tx.send(reply()).unwrap();
    task.tx.send(reply()).unwrap();
    // Un cambio dal telefono dopo fa da segnale di fine.
    task.tx.send(phone_event("101", true, false)).unwrap();
    let changes = wait_changes(&mut observer, 2).await;
    assert_eq!(changes[0].extension, "102");
    assert_eq!(changes[1].extension, "101");
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(drain(&mut observer).is_empty());

    // La risposta a una richiesta del servizio arriva anche come evento:
    // copiata una volta sola, da chi la vede per primo.
    *fake.events.lock().unwrap() = Some(task.tx.clone());
    presence::set_dnd(
        &state,
        &ctx,
        ACTOR,
        &PresenceScope::All,
        "101",
        false,
        PresenceSource::Api,
    )
    .await
    .unwrap();
    wait_copy(&ctx, "101", false).await;
    task.tx.send(phone_event("102", false, true)).unwrap();
    let changes = wait_changes(&mut observer, 2).await;
    assert_eq!(changes[0].extension, "101");
    assert!(!changes[0].dnd);
    assert_eq!(changes[1].extension, "102");
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(drain(&mut observer).is_empty());

    task.stop().await;
}

#[tokio::test]
async fn concurrent_api_and_phone_ordered() {
    let tmp = tempfile::tempdir().unwrap();
    let mongo = common::start().await;
    let fake = Fake::new();
    let state = state(&mongo, tmp.path(), Some(fake.clone())).await;
    let ctx = setup(&state).await;
    let mut observer = state.hotdesk.presence.observe();
    let task = EventTask::start(&state);

    // La richiesta accende; un `*79` dal telefono spegne subito dopo, e la
    // risposta arriva al servizio quando il task ha già visto tutti e due.
    *fake.events.lock().unwrap() = Some(task.tx.clone());
    *fake.then.lock().unwrap() = Some(phone_event("101", false, true));
    *fake.reply_delay.lock().unwrap() = Duration::from_millis(300);
    presence::set_dnd(
        &state,
        &ctx,
        ACTOR,
        &PresenceScope::All,
        "101",
        true,
        PresenceSource::Api,
    )
    .await
    .unwrap();
    let changes = wait_changes(&mut observer, 2).await;
    assert!(changes[0].dnd);
    assert_eq!(changes[0].source, PresenceSource::Api);
    assert!(!changes[1].dnd);
    assert_eq!(changes[1].source, PresenceSource::Phone);
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(drain(&mut observer).is_empty());
    // La copia segue l'ordine degli eventi: l'ultimo è il telefono.
    assert!(!copy(&ctx, "101").await.dnd);

    task.stop().await;
}

/// Un solo scrittore: un `*78` del telefono (E1) è già in coda quando
/// arriva la risposta di un `PATCH` che spegne (R2). La risposta sveglia la
/// richiesta prima che il task abbia applicato E1, ma la copia segue l'ordine
/// della coda: prima E1, poi R2. Chiave e copia finiscono spente, l'ultimo
/// annuncio è `dnd: false` e una `GET` dopo il 200 dice lo stesso.
#[tokio::test]
async fn reply_waits_for_earlier_phone_event() {
    let tmp = tempfile::tempdir().unwrap();
    let mongo = common::start().await;
    let fake = Fake::new();
    let state = state(&mongo, tmp.path(), Some(fake.clone())).await;
    let ctx = setup(&state).await;
    let mut observer = state.hotdesk.presence.observe();

    // Il task degli eventi parte dopo: E1 e R2 restano in coda.
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    *fake.events.lock().unwrap() = Some(tx.clone());
    fake.set_key("101", "1");
    tx.send(phone_event("101", true, false)).unwrap();
    let stop = tokio_util::sync::CancellationToken::new();
    let cancelled = stop.clone();
    let task_state = state.clone();
    let start_later = async move {
        tokio::time::sleep(Duration::from_millis(300)).await;
        // In un `Option`: il blocco non restituisce direttamente un futuro.
        Some(tokio::spawn(presence::run_presence_events(
            task_state.mongo.clone(),
            task_state.hotdesk.clone(),
            task_state.services.events().clone(),
            rx,
            async move { cancelled.cancelled().await },
        )))
    };
    let write = presence::patch(
        &state,
        &ctx,
        ACTOR,
        &PresenceScope::All,
        "101",
        Some(false),
        None,
        PresenceSource::Api,
    );
    let (view, task) = tokio::join!(write, start_later);
    let view = view.unwrap();
    assert!(!view.dnd);
    assert_eq!(fake.key_of("101").as_deref(), Some("0"));
    let changes = wait_changes(&mut observer, 2).await;
    assert!(changes[0].dnd);
    assert_eq!(changes[0].source, PresenceSource::Phone);
    assert!(!changes[1].dnd);
    assert_eq!(changes[1].source, PresenceSource::Api);
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(drain(&mut observer).is_empty());
    assert!(!copy(&ctx, "101").await.dnd);
    let read = presence::get(&state, &ctx, &PresenceScope::All, "101")
        .await
        .unwrap();
    assert_eq!(read.dnd, view.dnd);

    stop.cancel();
    task.unwrap().await.unwrap();
}

#[tokio::test]
async fn foreign_slug_ignored() {
    let tmp = tempfile::tempdir().unwrap();
    let mongo = common::start().await;
    let state = state(&mongo, tmp.path(), None).await;
    let ctx = setup(&state).await;
    let mut observer = state.hotdesk.presence.observe();
    let task = EventTask::start(&state);

    let fields = |slug: &'static str| {
        [
            ("slug", slug),
            ("extension", "101"),
            ("dnd", "1"),
            ("prev", "0"),
            ("source", "phone"),
            ("req", ""),
        ]
    };
    // Tenant sconosciuto.
    task.tx
        .send(ygg_dnd("PJSIP/acme-1-101-00000001", &fields("acme-1")))
        .unwrap();
    // Slug di `acme` da un telefono di un altro tenant.
    task.tx
        .send(ygg_dnd("PJSIP/acme-1-101-00000002", &fields("acme")))
        .unwrap();
    task.tx.send(phone_event("102", true, false)).unwrap();
    let changes = wait_changes(&mut observer, 1).await;
    assert_eq!(changes[0].extension, "102");
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(drain(&mut observer).is_empty());
    assert!(!copy(&ctx, "101").await.dnd);

    task.stop().await;
}

#[tokio::test]
async fn invalid_values_ignored() {
    let tmp = tempfile::tempdir().unwrap();
    let mongo = common::start().await;
    let state = state(&mongo, tmp.path(), None).await;
    let ctx = setup(&state).await;
    let mut observer = state.hotdesk.presence.observe();
    let task = EventTask::start(&state);

    let channel = "PJSIP/acme-101-00000001";
    let invalid: [&[(&str, &str)]; 7] = [
        &[
            ("slug", "acme"),
            ("extension", "101"),
            ("dnd", "2"),
            ("prev", "0"),
            ("source", "phone"),
            ("req", ""),
        ],
        &[
            ("slug", "acme"),
            ("extension", "1;01"),
            ("dnd", "1"),
            ("prev", "0"),
            ("source", "phone"),
            ("req", ""),
        ],
        &[
            ("slug", "acme"),
            ("extension", "101"),
            ("dnd", "1"),
            ("prev", "0"),
            ("source", "fax"),
            ("req", ""),
        ],
        &[
            ("slug", "acme"),
            ("extension", "101"),
            ("dnd", "1"),
            ("source", "phone"),
            ("req", ""),
        ],
        &[
            ("slug", "ACME"),
            ("extension", "101"),
            ("dnd", "1"),
            ("prev", "0"),
            ("source", "phone"),
            ("req", ""),
        ],
        &[("req", "r9"), ("status", "error")],
        // Una postazione non ha non disturbare.
        &[
            ("slug", "acme"),
            ("extension", "190"),
            ("dnd", "1"),
            ("prev", "0"),
            ("source", "phone"),
            ("req", ""),
        ],
    ];
    for fields in invalid {
        task.tx.send(ygg_dnd(channel, fields)).unwrap();
    }
    task.tx.send(phone_event("102", true, false)).unwrap();
    let changes = wait_changes(&mut observer, 1).await;
    assert_eq!(changes[0].extension, "102");
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(drain(&mut observer).is_empty());
    assert!(!copy(&ctx, "101").await.dnd);
    assert!(!copy(&ctx, "190").await.dnd);

    task.stop().await;
}

// --- Riallineamento ---

async fn reconcile(state: &AppState) {
    presence::reconcile_presence(&state.mongo, &state.hotdesk, state.services.events())
        .await
        .unwrap();
}

#[tokio::test]
async fn reconcile_follow_key() {
    let tmp = tempfile::tempdir().unwrap();
    let mongo = common::start().await;
    let fake = Fake::new();
    let state = state(&mongo, tmp.path(), Some(fake.clone())).await;
    let ctx = setup(&state).await;
    fake.set_key("101", "1");
    fake.set_key("102", "0");
    set_copy(&ctx, "102", true).await;
    let mut observer = state.hotdesk.presence.observe();

    reconcile(&state).await;
    assert!(copy(&ctx, "101").await.dnd);
    assert!(!copy(&ctx, "102").await.dnd);
    assert_eq!(
        copy(&ctx, "101").await.dnd_source,
        Some(PresenceSource::Sync)
    );
    let changes = drain(&mut observer);
    assert_eq!(changes.len(), 2);
    assert!(
        changes
            .iter()
            .all(|change| change.source == PresenceSource::Sync)
    );
    // La chiave c'è: nessuna semina né pulizia.
    assert!(fake.dnd_requests().is_empty());
    // Già allineato: un secondo giro non annuncia nulla.
    reconcile(&state).await;
    assert!(drain(&mut observer).is_empty());
}

#[tokio::test]
async fn reconcile_seed_from_copy() {
    let tmp = tempfile::tempdir().unwrap();
    let mongo = common::start().await;
    let fake = Fake::new();
    let state = state(&mongo, tmp.path(), Some(fake.clone())).await;
    let ctx = setup(&state).await;
    // Backup ripristinato su un Asterisk vuoto: la copia dice acceso.
    set_copy(&ctx, "101", true).await;
    let mut observer = state.hotdesk.presence.observe();

    reconcile(&state).await;
    assert_eq!(
        fake.dnd_requests(),
        [Request {
            op: "seed",
            slug: "acme".to_string(),
            extension: "101".to_string(),
            source: "sync".to_string(),
        }]
    );
    assert_eq!(fake.key_of("101").as_deref(), Some("1"));
    assert!(copy(&ctx, "101").await.dnd);
    assert!(drain(&mut observer).is_empty());
    // Una copia spenta senza chiave non si semina.
    assert_eq!(fake.key_of("102"), None);
}

#[tokio::test]
async fn reconcile_orphan_two_rounds() {
    let tmp = tempfile::tempdir().unwrap();
    let mongo = common::start().await;
    let fake = Fake::new();
    let state = state(&mongo, tmp.path(), Some(fake.clone())).await;
    let _ctx = setup(&state).await;
    // Chiavi di un interno che non esiste e di una postazione.
    fake.set_key("999", "1");
    fake.set_key("190", "1");
    fake.set_key("101", "0");

    reconcile(&state).await;
    assert!(fake.dnd_requests().is_empty());
    assert_eq!(fake.key_of("999").as_deref(), Some("1"));

    reconcile(&state).await;
    let mut cleared: Vec<String> = fake
        .dnd_requests()
        .into_iter()
        .filter(|request| request.op == "clear")
        .map(|request| request.extension)
        .collect();
    cleared.sort();
    assert_eq!(cleared, ["190", "999"]);
    assert_eq!(fake.key_of("999"), None);
    assert_eq!(fake.key_of("101").as_deref(), Some("0"));

    // Una chiave orfana in un solo giro non si cancella: l'interno è
    // tornato prima del secondo.
    fake.set_key("998", "1");
    reconcile(&state).await;
    fake.db.lock().unwrap().remove(&Fake::key("acme", "998"));
    reconcile(&state).await;
    fake.set_key("998", "1");
    reconcile(&state).await;
    assert_eq!(fake.key_of("998").as_deref(), Some("1"));
}

#[tokio::test]
async fn reconcile_desk_lights() {
    let tmp = tempfile::tempdir().unwrap();
    let mongo = common::start().await;
    let fake = Fake::new();
    let state = state(&mongo, tmp.path(), Some(fake.clone())).await;
    let ctx = setup(&state).await;
    add_desk(&ctx, "191").await;

    reconcile(&state).await;
    let mut desks: Vec<String> = fake
        .requests()
        .into_iter()
        .filter(|request| request.op == "desk")
        .map(|request| request.extension)
        .collect();
    desks.sort();
    assert_eq!(desks, ["190", "191"]);
}

#[tokio::test]
async fn missed_phone_event_recovered() {
    let tmp = tempfile::tempdir().unwrap();
    let mongo = common::start().await;
    let fake = Fake::new();
    let state = state(&mongo, tmp.path(), Some(fake.clone())).await;
    let ctx = setup(&state).await;
    let mut observer = state.hotdesk.presence.observe();

    // `*76` dal telefono con il server fermo: la chiave cambia, nessun
    // evento arriva.
    fake.set_key("101", "1");
    assert!(!copy(&ctx, "101").await.dnd);
    reconcile(&state).await;
    assert!(copy(&ctx, "101").await.dnd);
    let changes = drain(&mut observer);
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].extension, "101");
    assert_eq!(changes[0].source, PresenceSource::Sync);
}

// --- Postazioni e cancellazione ---

#[tokio::test]
async fn desk_login_from_panel_refreshes_light() {
    let tmp = tempfile::tempdir().unwrap();
    let mongo = common::start().await;
    let fake = Fake::new();
    let state = state(&mongo, tmp.path(), Some(fake.clone())).await;
    let ctx = setup(&state).await;
    add_desk(&ctx, "191").await;
    let desks = |fake: &Fake| -> Vec<String> {
        fake.requests()
            .into_iter()
            .filter(|request| request.op == "desk")
            .map(|request| request.extension)
            .collect()
    };

    yggdrasil_server::services::hotdesk::login(&state, &ctx, "190", "101")
        .await
        .unwrap();
    assert_eq!(desks(&fake), ["190"]);
    // Da 190 a 191: si riallineano tutte e due le spie.
    yggdrasil_server::services::hotdesk::login(&state, &ctx, "191", "101")
        .await
        .unwrap();
    let mut seen = desks(&fake)[1..].to_vec();
    seen.sort();
    assert_eq!(seen, ["190", "191"]);
    yggdrasil_server::services::hotdesk::logout(&state, &ctx, "191")
        .await
        .unwrap();
    assert_eq!(desks(&fake).last().map(String::as_str), Some("191"));
}

#[tokio::test]
async fn delete_extension_clears() {
    let tmp = tempfile::tempdir().unwrap();
    let mongo = common::start().await;
    let fake = Fake::new();
    let state = state(&mongo, tmp.path(), Some(fake.clone())).await;
    let ctx = setup(&state).await;
    fake.set_key("101", "1");
    set_copy(&ctx, "101", true).await;

    yggdrasil_server::services::extensions::delete_extension(&state, &ctx, "101")
        .await
        .unwrap();
    assert!(
        ctx.db
            .collection::<mongodb::bson::Document>(store::PRESENCE_COLLECTION)
            .find_one(mongodb::bson::doc! { "_id": "101" })
            .await
            .unwrap()
            .is_none()
    );
    assert_eq!(
        fake.dnd_requests(),
        [Request {
            op: "clear",
            slug: "acme".to_string(),
            extension: "101".to_string(),
            source: "sync".to_string(),
        }]
    );
    assert_eq!(fake.key_of("101"), None);

    // Un interno che diventa postazione perde il documento e la chiave.
    set_copy(&ctx, "102", true).await;
    fake.set_key("102", "1");
    let options = yggdrasil_server::services::extensions::ExtensionOptions {
        class_of_service: None,
        max_devices: 1,
        mobile: None,
        hot_desk: true,
        can_record_sounds: None,
        record_mode: None,
        record_on_demand: None,
        allowed_networks: None,
    };
    yggdrasil_server::services::extensions::set_options(&state, &ctx, "102", options)
        .await
        .unwrap();
    assert!(!copy(&ctx, "102").await.dnd);
    assert_eq!(fake.key_of("102"), None);
}

/// Opzioni di un interno con il solo ruolo di postazione deciso.
fn desk_options(hot_desk: bool) -> yggdrasil_server::services::extensions::ExtensionOptions {
    yggdrasil_server::services::extensions::ExtensionOptions {
        class_of_service: None,
        max_devices: 1,
        mobile: None,
        hot_desk,
        can_record_sounds: None,
        record_mode: None,
        record_on_demand: None,
        allowed_networks: None,
    }
}

fn desk_requests(fake: &Fake) -> Vec<String> {
    fake.requests()
        .into_iter()
        .filter(|request| request.op == "desk")
        .map(|request| request.extension)
        .collect()
}

/// Una postazione occupata da chi è in non disturbare che torna interno:
/// `clear` rimette la sua spia a libera.
#[tokio::test]
async fn desk_back_to_extension_clears_light() {
    let tmp = tempfile::tempdir().unwrap();
    let mongo = common::start().await;
    let fake = Fake::new();
    let state = state(&mongo, tmp.path(), Some(fake.clone())).await;
    let ctx = setup(&state).await;
    fake.set_key("101", "1");
    yggdrasil_server::services::hotdesk::login(&state, &ctx, "190", "101")
        .await
        .unwrap();

    yggdrasil_server::services::extensions::set_options(&state, &ctx, "190", desk_options(false))
        .await
        .unwrap();
    assert_eq!(
        fake.dnd_requests(),
        [Request {
            op: "clear",
            slug: "acme".to_string(),
            extension: "190".to_string(),
            source: "sync".to_string(),
        }]
    );
    // Il non disturbare dell'occupante resta suo.
    assert_eq!(fake.key_of("101").as_deref(), Some("1"));
}

/// Un interno seduto a una postazione e poi cancellato: la postazione si
/// libera e la sua spia si riallinea (`desk`).
#[tokio::test]
async fn delete_seated_extension_refreshes_desk() {
    let tmp = tempfile::tempdir().unwrap();
    let mongo = common::start().await;
    let fake = Fake::new();
    let state = state(&mongo, tmp.path(), Some(fake.clone())).await;
    let ctx = setup(&state).await;
    add_desk(&ctx, "191").await;
    fake.set_key("101", "1");
    yggdrasil_server::services::hotdesk::login(&state, &ctx, "190", "101")
        .await
        .unwrap();
    assert_eq!(desk_requests(&fake), ["190"]);

    yggdrasil_server::services::extensions::delete_extension(&state, &ctx, "101")
        .await
        .unwrap();
    // Solo la postazione occupata, non 191.
    assert_eq!(desk_requests(&fake), ["190", "190"]);
}

/// Un interno creato toglie una chiave `dnd` rimasta con il suo numero; con
/// Asterisk giù la creazione riesce lo stesso.
#[tokio::test]
async fn create_extension_clears_leftover_key() {
    let tmp = tempfile::tempdir().unwrap();
    let mongo = common::start().await;
    let fake = Fake::new();
    let state = state(&mongo, tmp.path(), Some(fake.clone())).await;
    let ctx = setup(&state).await;
    fake.set_key("103", "1");

    yggdrasil_server::services::extensions::create_extension(
        &state,
        &ctx,
        yggdrasil_server::services::extensions::NewExtension {
            number: "103".to_string(),
            display_name: "Luca".to_string(),
            outbound_caller_id: None,
        },
    )
    .await
    .unwrap();
    assert_eq!(
        fake.dnd_requests(),
        [Request {
            op: "clear",
            slug: "acme".to_string(),
            extension: "103".to_string(),
            source: "sync".to_string(),
        }]
    );
    assert_eq!(fake.key_of("103"), None);

    fake.down.store(true, Ordering::SeqCst);
    yggdrasil_server::services::extensions::create_extension(
        &state,
        &ctx,
        yggdrasil_server::services::extensions::NewExtension {
            number: "104".to_string(),
            display_name: "Sara".to_string(),
            outbound_caller_id: None,
        },
    )
    .await
    .unwrap();
    assert!(
        domain::find_extension(&ctx.db, "104")
            .await
            .unwrap()
            .is_some()
    );
}

// --- Audit e backup ---

#[tokio::test]
async fn audit_only_real_changes() {
    let tmp = tempfile::tempdir().unwrap();
    let mongo = common::start().await;
    let fake = Fake::new();
    let state = state(&mongo, tmp.path(), Some(fake.clone())).await;
    let ctx = setup(&state).await;
    let all = PresenceScope::All;
    let task = EventTask::start(&state);
    let mut observer = state.hotdesk.presence.observe();

    presence::set_dnd(&state, &ctx, ACTOR, &all, "101", true, PresenceSource::Api)
        .await
        .unwrap();
    presence::set_dnd(&state, &ctx, ACTOR, &all, "101", true, PresenceSource::Api)
        .await
        .unwrap();
    presence::set_status(
        &state,
        &ctx,
        "applicazione:crm",
        &all,
        "101",
        PresenceStatus::Meeting,
        PresenceSource::Api,
    )
    .await
    .unwrap();
    presence::set_status(
        &state,
        &ctx,
        "applicazione:crm",
        &all,
        "101",
        PresenceStatus::Meeting,
        PresenceSource::Api,
    )
    .await
    .unwrap();
    // Dal telefono: nessuna voce.
    task.tx.send(phone_event("102", true, false)).unwrap();
    wait_copy(&ctx, "102", true).await;
    let _ = wait_changes(&mut observer, 3).await;

    let entries = audit_entries(&ctx).await;
    let seen: Vec<(&str, &str, &str)> = entries
        .iter()
        .map(|entry| {
            (
                entry.user.as_str(),
                entry.action.as_str(),
                entry.subject.as_str(),
            )
        })
        .collect();
    assert_eq!(
        seen,
        [
            ("user-1", "presence.dnd", "extension 101 dnd true"),
            (
                "applicazione:crm",
                "presence.status",
                "extension 101 status meeting"
            ),
        ]
    );

    task.stop().await;
}

#[test]
fn backup_catalog_has_presence() {
    assert_eq!(
        classify(DbKind::Tenant, store::PRESENCE_COLLECTION),
        Classification::Included
    );
    assert_eq!(
        classify(DbKind::Tenant, "presence"),
        Classification::Included
    );
}

/// Endpoint ARI finti per il tracciatore degli interni: nessuno.
struct NoEndpoints;

impl yggdrasil_server::events::pipeline::EndpointSource for NoEndpoints {
    fn endpoints(
        &self,
    ) -> futures::future::BoxFuture<
        '_,
        Result<Vec<yggdrasil_ari::AriEndpoint>, yggdrasil_ari::AriError>,
    > {
        Box::pin(async { Ok(Vec::new()) })
    }
}

/// Interni nell'istantanea della presenza di `acme`.
fn presence_numbers(state: &AppState) -> Vec<String> {
    state
        .services
        .events()
        .snapshot("acme")
        .presence
        .into_iter()
        .map(|p| p.extension)
        .collect()
}

/// Aspetta (al più 5 s, meno della rilettura periodica di 60 s) che
/// l'istantanea della presenza abbia esattamente `numbers`.
async fn wait_presence_numbers(state: &AppState, numbers: &[&str]) {
    let result = tokio::time::timeout(Duration::from_secs(5), async {
        while presence_numbers(state) != numbers {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
    assert!(
        result.is_ok(),
        "istantanea della presenza {:?}, attesa {numbers:?}",
        presence_numbers(state)
    );
}

/// Il cambio di ruolo dal pannello (interno che diventa postazione e
/// viceversa) arriva subito al tracciatore degli interni: l'istantanea della
/// presenza perde la postazione nuova e prende l'interno nuovo senza
/// aspettare la rilettura periodica. Trovato dalla f4f nel giro completo: la
/// rilettura chiesta da `release_extension` partiva prima della scrittura del
/// ruolo e leggeva ancora il ruolo vecchio.
#[tokio::test]
async fn role_change_reaches_presence_snapshot() {
    let tmp = tempfile::tempdir().unwrap();
    let mongo = common::start().await;
    let fake = Fake::new();
    let state = state(&mongo, tmp.path(), Some(fake.clone())).await;
    let ctx = setup(&state).await;
    let (_calls, calls_rx) = tokio::sync::watch::channel(yggdrasil_ari::ActiveCalls::Unavailable);
    let (events, events_rx) = tokio::sync::mpsc::unbounded_channel();
    tokio::spawn(yggdrasil_server::events::pipeline::run_extension_states(
        state.mongo.clone(),
        state.services.events().clone(),
        Arc::new(NoEndpoints),
        calls_rx,
        events_rx,
        std::future::pending::<()>(),
    ));
    events
        .send(CallEvent::Connected {
            channels: Vec::new(),
        })
        .unwrap();
    wait_presence_numbers(&state, &["101", "102"]).await;

    yggdrasil_server::services::extensions::set_options(&state, &ctx, "102", desk_options(true))
        .await
        .unwrap();
    wait_presence_numbers(&state, &["101"]).await;

    yggdrasil_server::services::extensions::set_options(&state, &ctx, "190", desk_options(false))
        .await
        .unwrap();
    wait_presence_numbers(&state, &["101", "190"]).await;
}
