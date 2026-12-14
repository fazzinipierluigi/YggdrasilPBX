//! Presenza degli interni (Fase 4, pezzo 6): non disturbare e stato manuale.
//! Vedi `docs/superpowers/specs/2026-12-10-phase4-presence-dnd-design.md`,
//! §6, §7, §9, §10.4 e §11.
//!
//! - **Fonte**: per il non disturbare fa fede AstDB (`ygg/{slug}/dnd/{n}`),
//!   scritta solo dal dialplan (codici del telefono e control context
//!   `ygg-dnd`, via [`AstDb::dnd`]); la collezione `presence` ne tiene la
//!   copia. Lo stato manuale vive solo in MongoDB.
//! - **Scritture** ([`set_dnd`]): sempre una richiesta a `ygg-dnd`, anche
//!   con lo stesso valore della copia (che può essere indietro); la copia
//!   cambia solo dopo la risposta con il suo `req`. Le scritture di un
//!   tenant passano da un lucchetto (§11.3); i codici dal telefono no (li
//!   serializza Asterisk sulla chiave).
//! - **Copia**: un solo scrittore, [`run_presence_events`], che applica
//!   ogni `YggDnd` (risposta a una richiesta o cambio dal telefono)
//!   nell'ordine della coda con [`apply_dnd`], sotto un lucchetto unico. La
//!   risposta a una richiesta sveglia anche il client che l'aspetta (via
//!   `deliver`, prima della coda): la richiesta aspetta che il task l'abbia
//!   applicata ([`apply_reply`]) e la scrive da sé solo se il task non lo fa
//!   entro [`EVENT_WAIT`]. Un `req` già applicato non si riapplica. Con
//!   `prev` uguale a `dnd` la chiave non è cambiata: se cambia la copia, era
//!   lei indietro (origine `sync`).
//! - **Annunci**: ogni cambio vero della copia o dello stato passa da
//!   [`crate::events::presence::announce`].
//! - **Riallineamento** ([`reconcile_presence`], §6.5): a ogni connessione
//!   ad ARI e ogni [`PERIODIC_RECONCILE`]; la copia segue la chiave, la
//!   chiave mancante si semina dalla copia accesa, le chiavi orfane si
//!   cancellano al secondo giro, le spie delle postazioni si riscrivono.
//!   Le spie degli interni e il device delle code (`Custom:ygg-dndq-…`) li
//!   scrive solo il dialplan: il servizio non li tocca.
//! - **Audit** (§9.6): `presence.dnd` e `presence.status`, solo per i cambi
//!   veri chiesti da v1, pannello e TUI; mai per il telefono.
//!
//! Log: slug, interni e codici; mai numeri esterni né CallerID.

use super::ServiceError;
use super::astdb::{AstDb, AstDbError, DndOp, DndReply, HotDesk};
use super::audit;
use super::call_control::ScopeDenied;
use super::page::{Page, PageRequest};
use crate::api_v1::V1Caller;
use crate::events::EventBus;
use crate::events::presence::announce;
use crate::tenant::{AppState, TenantContext};
use axum::http::StatusCode;
use mongodb::Database;
use mongodb::bson::DateTime;
use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::future::Future;
use std::sync::{Arc, Mutex};
use std::time::Instant;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender};
use yggdrasil_acl::{Level, Module};
use yggdrasil_ari::{AriCallEvent, CallEvent};
use yggdrasil_db::{MongoContext, TenantSlug};
use yggdrasil_telephony::extension::{self as domain, Extension};
use yggdrasil_telephony::presence::{self as store, PresenceDoc, PresenceSource, PresenceStatus};
use yggdrasil_telephony::validation::validate_identifier;

/// `code` della v1 per il 503 del non disturbare.
pub const PRESENCE_UNAVAILABLE: &str = "presence_unavailable";

/// Messaggio del 503: Asterisk non ha risposto (il dettaglio nel log).
pub const PRESENCE_UNAVAILABLE_MESSAGE: &str =
    "Asterisk non risponde: il non disturbare non è stato cambiato. Riprova tra poco.";

/// Riallineamento periodico, oltre a quello a ogni connessione ad ARI.
pub const PERIODIC_RECONCILE: std::time::Duration = std::time::Duration::from_secs(300);

/// Tentativi del riallineamento dopo una connessione ad ARI, a
/// [`RECONCILE_RETRY`] l'uno dall'altro (come le postazioni).
const RECONCILE_ATTEMPTS: u32 = 5;
const RECONCILE_RETRY: std::time::Duration = std::time::Duration::from_secs(2);

/// `req` delle risposte già applicate alla copia che si ricordano.
const APPLIED_MEMORY: usize = 1024;

/// Attesa massima perché il task degli eventi applichi la risposta di una
/// richiesta. Fra `deliver` e il task ci sono solo due canali in memoria e
/// le scritture in coda prima: di solito millisecondi. Con il timeout di
/// `ygg-dnd` (`yggdrasil_ari::ASTDB_TIMEOUT`, 3 s) resta dentro i 5 s della
/// spec §9.5.
const EVENT_WAIT: std::time::Duration = std::time::Duration::from_secs(1);

/// Nome dell'evento del dialplan.
const DND_EVENT: &str = yggdrasil_ari::DND_EVENT;

/// Su quali interni agisce chi chiama (spec §9.2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PresenceScope {
    /// Tutti gli interni del tenant.
    All,
    /// Solo l'interno indicato (pezzi 10 e 11): gli altri sono 404.
    Only(String),
}

/// Ambito di un chiamante della v1 su una rotta che chiede `Presence:
/// needed` (pezzo 10, spec §10.2): `Forbidden` sotto il livello. Un token
/// personale scrive (`write`) solo sul proprio interno (`Only`, gli altri
/// sono 404), `ExtensionRequired` senza interno legato; le letture, e ogni
/// rotta della sessione e delle applicazioni, sono `All`. Con `WebCti:
/// Scrittura` il token personale scrive (e solo scrive) sul proprio interno
/// anche senza `Presence` (pezzo 11, spec §15).
pub fn scope_of(
    caller: &V1Caller,
    needed: Level,
    write: bool,
) -> Result<PresenceScope, ScopeDenied> {
    let web_cti = write
        && matches!(caller, V1Caller::Personal(_))
        && caller.permits(Module::WebCti, Level::Scrittura);
    if !caller.permits(Module::Presence, needed) && !web_cti {
        return Err(ScopeDenied::Forbidden);
    }
    match caller {
        V1Caller::Personal(personal) if write => personal
            .extension
            .clone()
            .map(PresenceScope::Only)
            .ok_or(ScopeDenied::ExtensionRequired),
        V1Caller::Personal(_) | V1Caller::Session { .. } | V1Caller::Application(_) => {
            Ok(PresenceScope::All)
        }
    }
}

/// Presenza di un interno (spec §9.4, senza `state`: lo compone chi ha il
/// tracciatore degli eventi).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PresenceView {
    pub extension: String,
    pub name: String,
    pub dnd: bool,
    pub dnd_changed_at: Option<DateTime>,
    /// Origine dell'ultimo cambio del non disturbare (pannello e TUI).
    pub dnd_source: Option<PresenceSource>,
    pub status: PresenceStatus,
    pub status_changed_at: Option<DateTime>,
}

/// Filtri dell'elenco.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PresenceFilter {
    pub dnd: Option<bool>,
    pub status: Option<PresenceStatus>,
}

/// Un cambio della presenza da annunciare (`presence.changed`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PresenceChange {
    pub tenant: String,
    pub extension: String,
    pub name: String,
    pub dnd: bool,
    pub status: PresenceStatus,
    pub changed: Vec<&'static str>,
    pub source: PresenceSource,
}

/// Stato condiviso della presenza, dentro [`HotDesk`] (che va a tutti i
/// servizi e al ciclo di vita). `Clone` condivide tutto.
#[derive(Clone, Default)]
pub struct PresenceShared {
    /// Lucchetto per tenant delle scritture del non disturbare (§11.3).
    locks: Arc<Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>>,
    /// Lucchetto unico della copia, con i `req` già applicati e le versioni.
    copy: Arc<tokio::sync::Mutex<CopyState>>,
    /// Chiavi orfane (`slug`, interno) viste dall'ultimo riallineamento,
    /// con l'istante della prima volta.
    orphans: Arc<Mutex<HashMap<(String, String), Instant>>>,
    /// Chi osserva i cambi annunciati (prove e diagnostica).
    observer: Arc<Mutex<Option<UnboundedSender<PresenceChange>>>>,
}

#[derive(Default)]
struct CopyState {
    /// `req` delle risposte già applicate, al più [`APPLIED_MEMORY`].
    applied: VecDeque<String>,
    /// Eventi applicati per (`slug`, interno): il riallineamento non
    /// sovrascrive un evento arrivato dopo la sua lettura di AstDB.
    versions: HashMap<(String, String), u64>,
    /// Richieste del servizio che aspettano che il task degli eventi abbia
    /// applicato la loro risposta, per `req`.
    waiting: HashMap<String, tokio::sync::oneshot::Sender<()>>,
}

impl CopyState {
    /// `true` se `req` è già stato applicato.
    fn seen(&self, req: &str) -> bool {
        self.applied.iter().any(|seen| seen == req)
    }

    /// Ricorda `req` come applicato e sveglia chi lo aspetta.
    fn remember(&mut self, req: &str) {
        if !self.seen(req) {
            if self.applied.len() == APPLIED_MEMORY {
                self.applied.pop_front();
            }
            self.applied.push_back(req.to_string());
        }
        if let Some(waiter) = self.waiting.remove(req) {
            let _ = waiter.send(());
        }
    }

    fn bump(&mut self, slug: &str, extension: &str) {
        *self
            .versions
            .entry((slug.to_string(), extension.to_string()))
            .or_default() += 1;
    }

    fn version(&self, slug: &str, extension: &str) -> u64 {
        self.versions
            .get(&(slug.to_string(), extension.to_string()))
            .copied()
            .unwrap_or(0)
    }
}

impl PresenceShared {
    /// Riceve da ora una copia di ogni cambio annunciato. Un solo
    /// osservatore: il nuovo sostituisce il precedente.
    pub fn observe(&self) -> UnboundedReceiver<PresenceChange> {
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        if let Ok(mut observer) = self.observer.lock() {
            *observer = Some(tx);
        }
        rx
    }

    /// Passa il cambio all'osservatore, se c'è.
    pub(crate) fn observed(&self, change: &PresenceChange) {
        if let Ok(observer) = self.observer.lock()
            && let Some(observer) = observer.as_ref()
        {
            let _ = observer.send(change.clone());
        }
    }

    fn tenant_lock(&self, slug: &str) -> Arc<tokio::sync::Mutex<()>> {
        let mut locks = self
            .locks
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        locks.entry(slug.to_string()).or_default().clone()
    }
}

/// Il 503 della presenza (`presence_unavailable`).
fn unavailable() -> ServiceError {
    ServiceError::CallRefused {
        status: StatusCode::SERVICE_UNAVAILABLE,
        code: PRESENCE_UNAVAILABLE,
        message: PRESENCE_UNAVAILABLE_MESSAGE.to_string(),
    }
}

fn dnd_family(slug: &str) -> String {
    format!("ygg/{slug}/dnd")
}

/// L'interno su cui si agisce: esistente nel tenant, non postazione, dentro
/// l'ambito; altrimenti `NotFound` (la sua esistenza non trapela).
async fn target(
    ctx: &TenantContext,
    scope: &PresenceScope,
    extension: &str,
) -> Result<Extension, ServiceError> {
    if let PresenceScope::Only(own) = scope
        && own != extension
    {
        return Err(ServiceError::NotFound);
    }
    if validate_identifier(extension).is_err() {
        return Err(ServiceError::NotFound);
    }
    domain::find_extension(&ctx.db, extension)
        .await
        .map_err(ServiceError::internal)?
        .filter(|found| !found.hot_desk)
        .ok_or(ServiceError::NotFound)
}

fn view(extension: &Extension, doc: PresenceDoc) -> PresenceView {
    PresenceView {
        extension: extension.number.clone(),
        name: extension.display_name.clone(),
        dnd: doc.dnd,
        dnd_changed_at: doc.dnd_changed_at,
        dnd_source: doc.dnd_source,
        status: doc.status,
        status_changed_at: doc.status_changed_at,
    }
}

async fn read_view(
    ctx: &TenantContext,
    extension: &Extension,
) -> Result<PresenceView, ServiceError> {
    let doc = store::get(&ctx.db, &extension.number)
        .await
        .map_err(ServiceError::internal)?;
    Ok(view(extension, doc))
}

/// Presenza di un interno.
pub async fn get(
    _state: &AppState,
    ctx: &TenantContext,
    scope: &PresenceScope,
    extension: &str,
) -> Result<PresenceView, ServiceError> {
    let found = target(ctx, scope, extension).await?;
    read_view(ctx, &found).await
}

/// Elenco a cursore sul numero dell'interno: tutti gli interni del tenant
/// che non sono postazioni, anche senza documento (valori predefiniti),
/// dentro l'ambito e i filtri. `limit` fra 1 e
/// [`crate::api_v1::MAX_LIMIT`].
pub async fn list(
    _state: &AppState,
    ctx: &TenantContext,
    scope: &PresenceScope,
    filter: PresenceFilter,
    page: &PageRequest,
) -> Result<Page<PresenceView>, ServiceError> {
    let limit = page.limit.clamp(1, crate::api_v1::MAX_LIMIT) as usize;
    let mut extensions: Vec<Extension> = domain::list_extensions(&ctx.db)
        .await
        .map_err(ServiceError::internal)?
        .into_iter()
        .filter(|extension| !extension.hot_desk)
        .filter(|extension| match scope {
            PresenceScope::All => true,
            PresenceScope::Only(own) => &extension.number == own,
        })
        .filter(|extension| {
            page.after
                .as_deref()
                .is_none_or(|after| extension.number.as_str() > after)
        })
        .collect();
    extensions.sort_by(|a, b| a.number.cmp(&b.number));
    let docs: HashMap<String, PresenceDoc> = store::list(&ctx.db, page.after.as_deref(), u32::MAX)
        .await
        .map_err(ServiceError::internal)?
        .into_iter()
        .map(|doc| (doc.extension.clone(), doc))
        .collect();
    let mut items = Vec::new();
    let mut more = false;
    for extension in &extensions {
        let doc = docs
            .get(&extension.number)
            .cloned()
            .unwrap_or_else(|| PresenceDoc::new(&extension.number));
        if filter.dnd.is_some_and(|dnd| dnd != doc.dnd)
            || filter.status.is_some_and(|status| status != doc.status)
        {
            continue;
        }
        if items.len() == limit {
            more = true;
            break;
        }
        items.push(view(extension, doc));
    }
    let next_after = if more {
        items
            .last()
            .map(|item: &PresenceView| item.extension.clone())
    } else {
        None
    };
    Ok(Page { items, next_after })
}

/// Origine di una richiesta del servizio: solo v1, pannello e TUI.
fn requested_source(source: PresenceSource) -> Result<PresenceSource, ServiceError> {
    match source {
        PresenceSource::Api | PresenceSource::Panel | PresenceSource::Tui => Ok(source),
        PresenceSource::Phone | PresenceSource::Sync => Err(ServiceError::Invalid {
            field: "source",
            message: "origine non ammessa per una richiesta".to_string(),
        }),
    }
}

/// Scrive la voce di audit dopo un cambio già fatto: un errore resta nel
/// log (il cambio non si può annullare).
async fn record_audit(ctx: &TenantContext, actor: &str, action: &str, subject: &str) {
    if let Err(error) = audit::record(&ctx.db, actor, action, subject).await {
        tracing::warn!(
            tenant = ctx.slug.as_str(),
            "audit della presenza non scritto ({action}): {error:?}"
        );
    }
}

/// Attiva o disattiva il non disturbare: sempre una richiesta a `ygg-dnd`,
/// poi la copia dalla risposta. 503 `presence_unavailable` senza Asterisk o
/// senza risposta, e la copia resta com'era. Audit solo se la chiave è
/// cambiata (`prev` diverso dal valore scritto).
pub async fn set_dnd(
    state: &AppState,
    ctx: &TenantContext,
    actor: &str,
    scope: &PresenceScope,
    extension: &str,
    dnd: bool,
    source: PresenceSource,
) -> Result<PresenceView, ServiceError> {
    let source = requested_source(source)?;
    let found = target(ctx, scope, extension).await?;
    let astdb = state.hotdesk.backend.as_deref().ok_or_else(unavailable)?;
    let presence = &state.hotdesk.presence;
    let slug = ctx.slug.as_str();
    let lock = presence.tenant_lock(slug);
    let _guard = lock.lock().await;
    let op = if dnd { DndOp::On } else { DndOp::Off };
    let reply = astdb
        .dnd(slug, &found.number, op, source.as_str())
        .await
        .map_err(|error| {
            tracing::warn!(tenant = slug, "non disturbare non scritto: {error}");
            unavailable()
        })?;
    apply_reply(
        &ctx.db,
        state.services.events(),
        presence,
        DndUpdate {
            slug,
            extension: &found.number,
            dnd: reply.dnd,
            prev: reply.prev,
            source,
            req: Some(&reply.req),
        },
    )
    .await?;
    if reply.prev != reply.dnd {
        let subject = format!("extension {} dnd {}", found.number, reply.dnd);
        record_audit(ctx, actor, audit::PRESENCE_DND, &subject).await;
    }
    read_view(ctx, &found).await
}

/// Cambia lo stato manuale (solo MongoDB, senza Asterisk). Annuncio e
/// audit solo se cambia.
pub async fn set_status(
    state: &AppState,
    ctx: &TenantContext,
    actor: &str,
    scope: &PresenceScope,
    extension: &str,
    status: PresenceStatus,
    source: PresenceSource,
) -> Result<PresenceView, ServiceError> {
    let source = requested_source(source)?;
    let found = target(ctx, scope, extension).await?;
    let changed = store::set_status(&ctx.db, &found.number, status, DateTime::now())
        .await
        .map_err(ServiceError::internal)?;
    if !changed {
        return read_view(ctx, &found).await;
    }
    let subject = format!("extension {} status {}", found.number, status.as_str());
    record_audit(ctx, actor, audit::PRESENCE_STATUS, &subject).await;
    // Sotto il lucchetto della copia: il `dnd` annunciato è quello attuale,
    // non uno sorpassato da un `YggDnd` applicato nel frattempo.
    let copy = state.hotdesk.presence.copy.lock().await;
    let current = read_view(ctx, &found).await?;
    announce(
        state.services.events(),
        &state.hotdesk.presence,
        ctx.slug.as_str(),
        &PresenceChange {
            tenant: ctx.slug.as_str().to_string(),
            extension: current.extension.clone(),
            name: current.name.clone(),
            dnd: current.dnd,
            status: current.status,
            changed: vec!["status"],
            source,
        },
    );
    drop(copy);
    Ok(current)
}

/// Cambia non disturbare e stato insieme: prima `dnd` (un 503 lascia
/// tutto com'era), poi `status`. Senza nessuno dei due restituisce la
/// presenza attuale (il corpo vuoto lo rifiuta chi chiama).
#[allow(clippy::too_many_arguments)]
pub async fn patch(
    state: &AppState,
    ctx: &TenantContext,
    actor: &str,
    scope: &PresenceScope,
    extension: &str,
    dnd: Option<bool>,
    status: Option<PresenceStatus>,
    source: PresenceSource,
) -> Result<PresenceView, ServiceError> {
    let mut current = None;
    if let Some(dnd) = dnd {
        current = Some(set_dnd(state, ctx, actor, scope, extension, dnd, source).await?);
    }
    if let Some(status) = status {
        current = Some(set_status(state, ctx, actor, scope, extension, status, source).await?);
    }
    match current {
        Some(current) => Ok(current),
        None => get(state, ctx, scope, extension).await,
    }
}

/// Un `YggDnd` (o la risposta di una richiesta) da copiare.
struct DndUpdate<'a> {
    slug: &'a str,
    extension: &'a str,
    dnd: bool,
    prev: bool,
    source: PresenceSource,
    /// `req` della richiesta; `None` (o vuoto) dal telefono.
    req: Option<&'a str>,
}

/// Copia un `YggDnd` sotto il lucchetto della copia, una volta sola per
/// `req`, e annuncia se la copia cambia. Un interno che non esiste (o è una
/// postazione) non ha copia. Il `req` si ricorda (e chi lo aspetta si
/// sveglia) solo dopo una scrittura riuscita; se fallisce, chi lo aspetta
/// lo sa subito e lo scrive da sé. `true` se la copia è cambiata.
async fn apply_dnd(
    db: &Database,
    bus: &EventBus,
    presence: &PresenceShared,
    update: DndUpdate<'_>,
) -> Result<bool, ServiceError> {
    let mut copy = presence.copy.lock().await;
    let req = update.req.filter(|req| !req.is_empty());
    if let Some(req) = req
        && copy.seen(req)
    {
        return Ok(false);
    }
    copy.bump(update.slug, update.extension);
    // Chiave invariata: se la copia cambia, era lei indietro.
    let source = if update.prev == update.dnd {
        PresenceSource::Sync
    } else {
        update.source
    };
    let written = write_copy(
        db,
        bus,
        presence,
        update.slug,
        update.extension,
        update.dnd,
        source,
    )
    .await;
    if let Some(req) = req {
        match &written {
            Ok(_) => copy.remember(req),
            // Chi aspetta riceve la chiusura del canale e riprova da sé.
            Err(_) => drop(copy.waiting.remove(req)),
        }
    }
    written
}

/// Copia la risposta di una richiesta del servizio (`set_dnd`, semina).
/// Un solo scrittore: la risposta arriva anche come evento a
/// [`run_presence_events`], che la applica nell'ordine della coda, dopo gli
/// `YggDnd` del telefono arrivati prima. Qui si aspetta che lo faccia, al
/// più [`EVENT_WAIT`]; solo se non succede (task fermo o coda lunga) la
/// copia si scrive da qui.
async fn apply_reply(
    db: &Database,
    bus: &EventBus,
    presence: &PresenceShared,
    update: DndUpdate<'_>,
) -> Result<(), ServiceError> {
    let Some(req) = update.req.filter(|req| !req.is_empty()) else {
        apply_dnd(db, bus, presence, update).await?;
        return Ok(());
    };
    let applied = {
        let mut copy = presence.copy.lock().await;
        if copy.seen(req) {
            None
        } else {
            let (tx, rx) = tokio::sync::oneshot::channel();
            copy.waiting.insert(req.to_string(), tx);
            Some(rx)
        }
    };
    let Some(applied) = applied else {
        return Ok(());
    };
    if let Ok(Ok(())) = tokio::time::timeout(EVENT_WAIT, applied).await {
        return Ok(());
    }
    presence.copy.lock().await.waiting.remove(req);
    tracing::warn!(
        "presenza: risposta non applicata dal task degli eventi, copia scritta dalla richiesta"
    );
    apply_dnd(db, bus, presence, update).await?;
    Ok(())
}

/// Scrive la copia (già sotto il lucchetto della copia) e annuncia il
/// cambio.
async fn write_copy(
    db: &Database,
    bus: &EventBus,
    presence: &PresenceShared,
    slug: &str,
    extension: &str,
    dnd: bool,
    source: PresenceSource,
) -> Result<bool, ServiceError> {
    let Some(found) = domain::find_extension(db, extension)
        .await
        .map_err(ServiceError::internal)?
        .filter(|found| !found.hot_desk)
    else {
        return Ok(false);
    };
    let changed = store::set_dnd_copy(db, extension, dnd, source, DateTime::now())
        .await
        .map_err(ServiceError::internal)?;
    if changed {
        let doc = store::get(db, extension)
            .await
            .map_err(ServiceError::internal)?;
        announce(
            bus,
            presence,
            slug,
            &PresenceChange {
                tenant: slug.to_string(),
                extension: found.number,
                name: found.display_name,
                dnd: doc.dnd,
                status: doc.status,
                changed: vec!["dnd"],
                source,
            },
        );
    }
    Ok(changed)
}

/// Toglie la presenza di un interno cancellato (o diventato postazione): il
/// documento e, se Asterisk c'è, la chiave e le spie (`clear` di
/// `ygg-dnd`). Un errore resta nel log: la chiave orfana la pulisce il
/// riallineamento.
pub(crate) async fn forget(state: &AppState, tenant: &TenantContext, number: &str) {
    if let Err(error) = store::delete(&tenant.db, number).await {
        tracing::warn!(
            tenant = tenant.slug.as_str(),
            "presenza dell'interno cancellato non tolta: {error}"
        );
    }
    if let Err(error) = clear_key(state, tenant, number).await {
        tracing::warn!(
            tenant = tenant.slug.as_str(),
            "non disturbare dell'interno cancellato non tolto: {error}"
        );
    }
}

/// Un interno nuovo non eredita una chiave `dnd` rimasta in AstDB con il
/// suo numero (per esempio da un `clear` fallito alla cancellazione): la
/// toglie con `clear`. Un errore resta nel log: la creazione non fallisce,
/// e la chiave orfana la pulisce il riallineamento.
pub(crate) async fn forget_number(state: &AppState, tenant: &TenantContext, number: &str) {
    if let Err(error) = clear_key(state, tenant, number).await {
        tracing::warn!(
            tenant = tenant.slug.as_str(),
            "non disturbare rimasto dell'interno nuovo non tolto: {error}"
        );
    }
}

/// `clear` di `ygg-dnd` per `number`, sotto il lucchetto del tenant; niente
/// senza Asterisk o con un numero non valido.
async fn clear_key(
    state: &AppState,
    tenant: &TenantContext,
    number: &str,
) -> Result<(), AstDbError> {
    let Some(astdb) = state.hotdesk.backend.as_deref() else {
        return Ok(());
    };
    if validate_identifier(number).is_err() {
        return Ok(());
    }
    let slug = tenant.slug.as_str();
    let lock = state.hotdesk.presence.tenant_lock(slug);
    let _guard = lock.lock().await;
    astdb
        .dnd(slug, number, DndOp::Clear, "sync")
        .await
        .map(drop)
}

/// Riallinea le spie del non disturbare delle postazioni `desks` dopo un
/// accesso o un'uscita dal pannello (`desk` di `ygg-dnd`). Un errore resta
/// nel log: le riallinea il riallineamento.
pub(crate) async fn refresh_desks(state: &AppState, tenant: &TenantContext, desks: &[String]) {
    let Some(astdb) = state.hotdesk.backend.as_deref() else {
        return;
    };
    let slug = tenant.slug.as_str();
    for desk in desks {
        if let Err(error) = astdb.dnd_desk(slug, desk).await {
            tracing::warn!(
                tenant = slug,
                "spia del non disturbare della postazione non riallineata: {error}"
            );
        }
    }
}

// --- Riallineamento ---

/// Errore del riallineamento di un tenant, con la causa per il log.
#[derive(Debug)]
enum ReconcileError {
    AstDb(AstDbError),
    Service(ServiceError),
}

impl std::fmt::Display for ReconcileError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ReconcileError::AstDb(error) => write!(f, "{error}"),
            ReconcileError::Service(error) => write!(f, "{error:?}"),
        }
    }
}

fn mongo_failed(error: impl std::fmt::Display) -> ReconcileError {
    ReconcileError::Service(ServiceError::internal(error))
}

/// Riallinea il tenant `slug` (§6.5), sotto il lucchetto del tenant.
async fn reconcile_tenant(
    db: &Database,
    slug: &str,
    astdb: &dyn AstDb,
    hotdesk: &HotDesk,
    bus: &EventBus,
) -> Result<(), ReconcileError> {
    let presence = &hotdesk.presence;
    // Il lucchetto del tenant solo attorno a `seed` e `clear`: le letture e
    // le spie delle postazioni non fanno aspettare le richieste (§9.5).
    let lock = presence.tenant_lock(slug);
    let extensions = domain::list_extensions(db).await.map_err(mongo_failed)?;
    let users: BTreeSet<&str> = extensions
        .iter()
        .filter(|extension| !extension.hot_desk && validate_identifier(&extension.number).is_ok())
        .map(|extension| extension.number.as_str())
        .collect();
    let desks: Vec<&str> = extensions
        .iter()
        .filter(|extension| extension.hot_desk && validate_identifier(&extension.number).is_ok())
        .map(|extension| extension.number.as_str())
        .collect();
    // Versioni prima della lettura: un evento arrivato dopo vince.
    let before: HashMap<&str, u64> = {
        let copy = presence.copy.lock().await;
        users
            .iter()
            .map(|number| (*number, copy.version(slug, number)))
            .collect()
    };
    let numbers: Vec<&str> = users.iter().copied().collect();
    let family = dnd_family(slug);
    let keys: BTreeMap<String, String> = match astdb.tree(&family).await {
        Ok(items) => items.into_iter().collect(),
        Err(AstDbError::TooLarge { .. }) => {
            // Oltre il limite di `tree` si leggono gli interni uno a uno:
            // le chiavi orfane non si vedono e restano.
            tracing::warn!(
                tenant = slug,
                interni = numbers.len(),
                "presenza: troppe chiavi del non disturbare per leggerle insieme, chiavi orfane non controllate"
            );
            super::follow_me::stored_states(astdb, &family, &numbers)
                .await
                .map_err(ReconcileError::AstDb)?
        }
        Err(error) => return Err(ReconcileError::AstDb(error)),
    };
    let docs: HashMap<String, PresenceDoc> = store::list(db, None, u32::MAX)
        .await
        .map_err(mongo_failed)?
        .into_iter()
        .map(|doc| (doc.extension.clone(), doc))
        .collect();

    for number in &users {
        let copy_on = docs.get(*number).is_some_and(|doc| doc.dnd);
        match keys.get(*number) {
            // La chiave c'è: la copia la segue.
            Some(value) => {
                let key_on = value == "1";
                if key_on != copy_on {
                    let copy = presence.copy.lock().await;
                    if copy.version(slug, number) == before.get(number).copied().unwrap_or(0) {
                        write_copy(
                            db,
                            bus,
                            presence,
                            slug,
                            number,
                            key_on,
                            PresenceSource::Sync,
                        )
                        .await
                        .map_err(ReconcileError::Service)?;
                    }
                }
            }
            // Chiave assente e copia accesa (backup ripristinato su un
            // Asterisk vuoto): si semina dalla copia.
            None if copy_on => {
                let _guard = lock.lock().await;
                let DndReply { req, dnd, prev } = astdb
                    .dnd(slug, number, DndOp::Seed, "sync")
                    .await
                    .map_err(ReconcileError::AstDb)?;
                apply_reply(
                    db,
                    bus,
                    presence,
                    DndUpdate {
                        slug,
                        extension: number,
                        dnd,
                        prev,
                        source: PresenceSource::Sync,
                        req: Some(&req),
                    },
                )
                .await
                .map_err(ReconcileError::Service)?;
            }
            None => {}
        }
    }

    // Documenti di interni che non ci sono più (o diventati postazioni).
    for number in docs.keys() {
        if !users.contains(number.as_str()) {
            store::delete(db, number).await.map_err(mongo_failed)?;
        }
    }

    // Chiavi orfane: si cancellano se lo erano già al giro precedente, da
    // almeno `orphan_min_age`.
    let now = Instant::now();
    let previous: HashMap<String, Instant> = match presence.orphans.lock() {
        Ok(seen) => seen
            .iter()
            .filter(|((s, _), _)| s == slug)
            .map(|((_, number), at)| (number.clone(), *at))
            .collect(),
        Err(_) => HashMap::new(),
    };
    let mut remember = Vec::new();
    for number in keys.keys() {
        if users.contains(number.as_str()) {
            continue;
        }
        if validate_identifier(number).is_err() {
            tracing::warn!(
                tenant = slug,
                "chiave del non disturbare con un nome non valido"
            );
            continue;
        }
        match previous.get(number) {
            Some(first) if now.duration_since(*first) >= hotdesk.orphan_min_age => {
                let _guard = lock.lock().await;
                astdb
                    .dnd(slug, number, DndOp::Clear, "sync")
                    .await
                    .map_err(ReconcileError::AstDb)?;
            }
            Some(first) => remember.push(((slug.to_string(), number.clone()), *first)),
            None => remember.push(((slug.to_string(), number.clone()), now)),
        }
    }
    if let Ok(mut seen) = presence.orphans.lock() {
        seen.retain(|(s, _), _| s != slug);
        seen.extend(remember);
    }

    // Spie delle postazioni: seguono l'occupante.
    let mut failed = None;
    for desk in desks {
        if let Err(error) = astdb.dnd_desk(slug, desk).await {
            failed = Some(error);
        }
    }
    match failed {
        Some(error) => Err(ReconcileError::AstDb(error)),
        None => Ok(()),
    }
}

/// Riallinea i tenant indicati (tutti con `None`) e restituisce quelli
/// falliti. Un tenant che fallisce va nel log e non ferma gli altri.
async fn reconcile_tenants(
    mongo: &MongoContext,
    hotdesk: &HotDesk,
    bus: &EventBus,
    only: Option<&BTreeSet<String>>,
) -> Result<BTreeSet<String>, ServiceError> {
    let astdb = hotdesk.backend.as_deref().ok_or_else(unavailable)?;
    let slugs = yggdrasil_db::list_tenant_slugs(mongo)
        .await
        .map_err(ServiceError::internal)?;
    let mut failed = BTreeSet::new();
    for slug in &slugs {
        if only.is_some_and(|only| !only.contains(slug)) {
            continue;
        }
        let Ok(parsed) = TenantSlug::parse(slug) else {
            continue;
        };
        let db = mongo.tenant(&parsed);
        if let Err(error) = reconcile_tenant(&db, slug, astdb, hotdesk, bus).await {
            tracing::warn!("presenza: riallineamento del tenant {slug} non riuscito: {error}");
            failed.insert(slug.clone());
        }
    }
    if only.is_none()
        && let Ok(mut seen) = hotdesk.presence.orphans.lock()
    {
        seen.retain(|(slug, _), _| slugs.contains(slug));
    }
    Ok(failed)
}

/// Riallinea la presenza di tutti i tenant da AstDB (§6.5): 503
/// `presence_unavailable` senza Asterisk o se almeno un tenant è fallito.
pub async fn reconcile_presence(
    mongo: &MongoContext,
    hotdesk: &HotDesk,
    bus: &EventBus,
) -> Result<(), ServiceError> {
    let failed = reconcile_tenants(mongo, hotdesk, bus, None).await?;
    if failed.is_empty() {
        Ok(())
    } else {
        Err(unavailable())
    }
}

/// Unico task del riallineamento: a ogni connessione ad ARI (con i
/// tentativi) e ogni [`PERIODIC_RECONCILE`].
async fn reconcile_loop(
    mongo: Arc<MongoContext>,
    hotdesk: HotDesk,
    bus: EventBus,
    requested: Arc<tokio::sync::Notify>,
) {
    let mut periodic = tokio::time::interval_at(
        tokio::time::Instant::now() + PERIODIC_RECONCILE,
        PERIODIC_RECONCILE,
    );
    periodic.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        let retry = tokio::select! {
            () = requested.notified() => true,
            _ = periodic.tick() => false,
        };
        let attempts = if retry { RECONCILE_ATTEMPTS } else { 1 };
        let mut pending: Option<BTreeSet<String>> = None;
        for attempt in 1..=attempts {
            match reconcile_tenants(&mongo, &hotdesk, &bus, pending.as_ref()).await {
                Ok(failed) if failed.is_empty() => {
                    pending = Some(failed);
                    break;
                }
                Ok(failed) => pending = Some(failed),
                Err(error) => {
                    tracing::warn!("presenza: riallineamento non riuscito: {error:?}");
                }
            }
            if attempt < attempts {
                tokio::time::sleep(RECONCILE_RETRY).await;
            }
        }
        if pending.as_ref().is_none_or(|failed| !failed.is_empty()) {
            tracing::warn!("presenza: riallineamento da AstDB non riuscito");
        }
    }
}

// --- Eventi del dialplan ---

/// `YggDnd` con valori validati.
#[derive(Debug, Clone, PartialEq, Eq)]
struct DndEvent {
    slug: String,
    extension: String,
    dnd: bool,
    prev: bool,
    source: PresenceSource,
    req: Option<String>,
}

impl DndEvent {
    /// L'evento dai campi di un `ChannelUserevent`; `None` per altri
    /// eventi, per gli errori (`status`) e per valori non validi.
    fn parse(channel: &str, eventname: &str, fields: &BTreeMap<String, String>) -> Option<Self> {
        if eventname != DND_EVENT || fields.contains_key("status") {
            return None;
        }
        let flag = |name: &str| match fields.get(name).map(String::as_str) {
            Some("1") => Some(true),
            Some("0") => Some(false),
            _ => None,
        };
        let slug = fields.get("slug")?;
        TenantSlug::parse(slug).ok()?;
        let extension = fields.get("extension")?;
        validate_identifier(extension).ok()?;
        let source = PresenceSource::parse(fields.get("source")?)?;
        // Da un telefono: l'endpoint deve essere del tenant dell'evento.
        if channel.starts_with("PJSIP/")
            && yggdrasil_ari::tenant_of(channel, std::slice::from_ref(slug)).is_none()
        {
            return None;
        }
        Some(Self {
            slug: slug.clone(),
            extension: extension.clone(),
            dnd: flag("dnd")?,
            prev: flag("prev")?,
            source,
            req: fields.get("req").filter(|req| !req.is_empty()).cloned(),
        })
    }
}

/// Tenant noti, riletti solo quando un evento ne nomina uno sconosciuto.
struct KnownTenants {
    slugs: Vec<String>,
}

impl KnownTenants {
    async fn contains(&mut self, mongo: &MongoContext, slug: &str) -> bool {
        if !self.slugs.iter().any(|known| known == slug) {
            match yggdrasil_db::list_tenant_slugs(mongo).await {
                Ok(slugs) => self.slugs = slugs,
                Err(error) => {
                    tracing::warn!("presenza: elenco dei tenant non leggibile: {error}");
                    return false;
                }
            }
        }
        self.slugs.iter().any(|known| known == slug)
    }
}

/// Task sequenziale degli eventi `YggDnd` (§10.4), accanto a
/// `run_hotdesk_events`: riceve dalla diramazione ogni evento ARI, anche le
/// risposte già consegnate al client che le aspettava, e copia ciascun
/// `YggDnd` nell'ordine di arrivo. A ogni `Connected` (se c'è un backend)
/// chiede il riallineamento, che gira anche ogni [`PERIODIC_RECONCILE`].
/// Non fallisce mai: gli errori vanno nel log.
pub async fn run_presence_events<E: crate::events::pipeline::SharedCallEvent>(
    mongo: Arc<MongoContext>,
    hotdesk: HotDesk,
    bus: EventBus,
    mut events: UnboundedReceiver<E>,
    shutdown: impl Future<Output = ()>,
) {
    let requested = Arc::new(tokio::sync::Notify::new());
    let reconciler = hotdesk.backend.is_some().then(|| {
        tokio::spawn(reconcile_loop(
            mongo.clone(),
            hotdesk.clone(),
            bus.clone(),
            requested.clone(),
        ))
    });
    let mut known = KnownTenants { slugs: Vec::new() };
    tokio::pin!(shutdown);
    loop {
        let event = tokio::select! {
            biased;
            () = &mut shutdown => break,
            received = events.recv() => match received {
                Some(event) => event,
                None => break,
            },
        };
        let parsed = match event.event() {
            CallEvent::Connected { .. } => {
                requested.notify_one();
                None
            }
            CallEvent::Event {
                event:
                    AriCallEvent::ChannelUserevent {
                        channel,
                        eventname,
                        userevent,
                    },
                ..
            } if eventname == DND_EVENT => {
                let parsed = DndEvent::parse(&channel.name, eventname, userevent);
                if parsed.is_none() && !userevent.contains_key("status") {
                    tracing::warn!("presenza: evento YggDnd con valori non validi, ignorato");
                }
                parsed
            }
            _ => None,
        };
        let Some(parsed) = parsed else {
            continue;
        };
        if !known.contains(&mongo, &parsed.slug).await {
            tracing::warn!("presenza: evento YggDnd di un tenant sconosciuto, ignorato");
            continue;
        }
        let Ok(slug) = TenantSlug::parse(&parsed.slug) else {
            continue;
        };
        let db = mongo.tenant(&slug);
        if let Err(error) = apply_dnd(
            &db,
            &bus,
            &hotdesk.presence,
            DndUpdate {
                slug: &parsed.slug,
                extension: &parsed.extension,
                dnd: parsed.dnd,
                prev: parsed.prev,
                source: parsed.source,
                req: parsed.req.as_deref(),
            },
        )
        .await
        {
            tracing::warn!(
                tenant = parsed.slug.as_str(),
                "presenza: copia non aggiornata da un evento: {error:?}"
            );
        }
    }
    if let Some(reconciler) = reconciler {
        reconciler.abort();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fields(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    #[test]
    fn phone_event_has_no_req() {
        let parsed = DndEvent::parse(
            "PJSIP/acme-101-00000001",
            "YggDnd",
            &fields(&[
                ("slug", "acme"),
                ("extension", "101"),
                ("dnd", "1"),
                ("prev", "0"),
                ("source", "phone"),
                ("req", ""),
            ]),
        );
        assert_eq!(
            parsed,
            Some(DndEvent {
                slug: "acme".to_string(),
                extension: "101".to_string(),
                dnd: true,
                prev: false,
                source: PresenceSource::Phone,
                req: None,
            })
        );
    }

    #[test]
    fn applied_memory_is_bounded() {
        let mut copy = CopyState::default();
        for n in 0..=APPLIED_MEMORY {
            assert!(!copy.seen(&format!("r{n}")));
            copy.remember(&format!("r{n}"));
        }
        assert_eq!(copy.applied.len(), APPLIED_MEMORY);
        assert!(copy.seen(&format!("r{APPLIED_MEMORY}")));
        // Il più vecchio è stato dimenticato.
        assert!(!copy.seen("r0"));
    }

    /// Token personale (pezzo 10, spec §10.2): la scrittura solo sul proprio
    /// interno (`ExtensionRequired` senza), le letture su tutti; sotto il
    /// livello `Forbidden`. Sessione e applicazione restano `All`.
    #[test]
    fn presence_scope_for_personal() {
        use crate::services::call_control::tests::{application, personal, session};
        let writer = [(Module::Presence, Level::Scrittura)];
        let own = personal(&writer, Some("101"));
        assert_eq!(
            scope_of(&own, Level::Scrittura, true),
            Ok(PresenceScope::Only("101".to_string()))
        );
        assert_eq!(scope_of(&own, Level::Elenco, false), Ok(PresenceScope::All));
        assert_eq!(
            scope_of(&own, Level::Lettura, false),
            Ok(PresenceScope::All)
        );
        let unlinked = personal(&writer, None);
        assert_eq!(
            scope_of(&unlinked, Level::Scrittura, true),
            Err(ScopeDenied::ExtensionRequired)
        );
        assert_eq!(
            scope_of(&unlinked, Level::Lettura, false),
            Ok(PresenceScope::All)
        );
        let reader = personal(&[(Module::Presence, Level::Elenco)], Some("101"));
        assert_eq!(
            scope_of(&reader, Level::Elenco, false),
            Ok(PresenceScope::All)
        );
        assert_eq!(
            scope_of(&reader, Level::Lettura, false),
            Err(ScopeDenied::Forbidden)
        );
        assert_eq!(
            scope_of(&reader, Level::Scrittura, true),
            Err(ScopeDenied::Forbidden)
        );

        assert_eq!(
            scope_of(&session(true), Level::Scrittura, true),
            Ok(PresenceScope::All)
        );
        assert_eq!(
            scope_of(&session(false), Level::Elenco, false),
            Err(ScopeDenied::Forbidden)
        );
        let app = application(&[(Module::Presence, Level::Scrittura)]);
        assert_eq!(
            scope_of(&app, Level::Scrittura, true),
            Ok(PresenceScope::All)
        );
        assert_eq!(
            scope_of(&application(&[]), Level::Elenco, false),
            Err(ScopeDenied::Forbidden)
        );
    }

    /// `WebCti: Scrittura` (pezzo 11, spec §15): vale solo per la scrittura
    /// sul proprio interno; le letture restano chiuse senza `Presence`.
    #[test]
    fn presence_scope_web_cti_write_only() {
        use crate::services::call_control::tests::{application, personal, session};
        let web = personal(&[(Module::WebCti, Level::Scrittura)], Some("101"));
        assert_eq!(
            scope_of(&web, Level::Scrittura, true),
            Ok(PresenceScope::Only("101".to_string()))
        );
        for needed in [Level::Elenco, Level::Lettura] {
            assert_eq!(
                scope_of(&web, needed, false),
                Err(ScopeDenied::Forbidden),
                "{needed:?}"
            );
        }
        assert_eq!(
            scope_of(
                &personal(&[(Module::WebCti, Level::Scrittura)], None),
                Level::Scrittura,
                true
            ),
            Err(ScopeDenied::ExtensionRequired)
        );
        let reader = personal(&[(Module::WebCti, Level::Lettura)], Some("101"));
        assert_eq!(
            scope_of(&reader, Level::Scrittura, true),
            Err(ScopeDenied::Forbidden)
        );
        assert_eq!(
            scope_of(&session(false), Level::Scrittura, true),
            Err(ScopeDenied::Forbidden)
        );
        let app = application(&[(Module::WebCti, Level::Scrittura)]);
        assert_eq!(
            scope_of(&app, Level::Scrittura, true),
            Err(ScopeDenied::Forbidden)
        );
    }
}
