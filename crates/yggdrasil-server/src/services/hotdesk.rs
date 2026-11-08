//! Postazioni condivise (hot desking): stato, accesso e uscita dal pannello,
//! eventi `YggHotDesk` del dialplan e riallineamento da AstDB.
//!
//! AstDB fa fede per l'instradamento (`ygg/{slug}/hotdesk/{postazione}` =
//! interno, `ygg/{slug}/at/{interno}` = postazione). Un'occupazione è valida
//! solo se le due chiavi si incrociano, la postazione è condivisa e
//! l'occupante è un interno di sole cifre che non è una postazione.
//!
//! - Il pannello scrive AstDB via AMI in una sola sessione, con i passaggi
//!   del dialplan di `*11`/`*12` (prima `at`, per ultima `hotdesk`), sotto
//!   [`HotDeskLock`]: le operazioni sulle postazioni non si intrecciano.
//!   Dopo, e anche dopo un errore AMI successivo alla prima scrittura, lo
//!   specchio in MongoDB (`Extension::occupant` della postazione) è
//!   riallineato dal solo tenant letto con `DBGetTree`.
//! - Gli accessi dal telefono arrivano come `UserEvent(YggHotDesk,…)` via
//!   ARI ([`run_hotdesk_events`]) e vanno allo specchio in un task
//!   sequenziale, senza fermare gli eventi del registro chiamate.
//! - A ogni connessione ad ARI (avvio compreso) e ogni
//!   [`PERIODIC_RECONCILE`] tutti i tenant si riallineano da AstDB
//!   ([`reconcile_hotdesk`]), in un solo task; le chiavi orfane sono
//!   cancellate.
//!
//! Vedi `docs/superpowers/specs/2026-11-01-phase2-extensions-design.md`
//! (decisione 3).

use super::ServiceError;
use crate::tenant::{AppState, TenantContext};
use mongodb::bson::{Bson, doc};
use serde::Serialize;
use std::collections::BTreeMap;
use std::sync::Arc;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender};
use yggdrasil_ami::{AmiClient, AmiError, AmiSession};
use yggdrasil_ari::{AriCallEvent, CallEvent};
use yggdrasil_db::{MongoContext, TenantSlug};
use yggdrasil_telephony::extension::{
    self as domain, EXTENSIONS_COLLECTION, Extension, is_numeric_number,
};
use yggdrasil_telephony::validation::validate_identifier;

/// Lucchetto delle operazioni sulle postazioni che usano AMI: uno solo per
/// processo, in `AppState` e nel riallineamento.
pub type HotDeskLock = Arc<tokio::sync::Mutex<()>>;

/// Messaggio restituito quando AMI non risponde (il dettaglio va nel log).
/// Non dice che nulla è cambiato: un errore a metà può aver già scritto in
/// AstDB, e lo stato vero si riallinea da lì.
pub const AMI_UNAVAILABLE: &str =
    "Asterisk non raggiungibile: l'operazione sulle postazioni non è stata completata";

/// Tentativi del riallineamento dopo una connessione ad ARI, a
/// [`RECONCILE_RETRY`] l'uno dall'altro: l'AMI può non essere ancora pronto.
const RECONCILE_ATTEMPTS: u32 = 5;
const RECONCILE_RETRY: std::time::Duration = std::time::Duration::from_secs(2);

/// Riallineamento periodico di tutti i tenant, oltre a quello a ogni
/// connessione ad ARI.
pub const PERIODIC_RECONCILE: std::time::Duration = std::time::Duration::from_secs(300);

/// Tempo massimo per svuotare lo specchio allo spegnimento.
const SHUTDOWN_DRAIN: std::time::Duration = std::time::Duration::from_secs(2);

/// Nome dell'evento del dialplan generato (`config_gen.rs`).
const HOTDESK_EVENT: &str = "YggHotDesk";

/// Stato di una postazione, dallo specchio in MongoDB.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DeskStatus {
    pub desk: String,
    pub display_name: String,
    /// Interno che occupa la postazione.
    pub occupant: Option<String>,
    /// Nome dell'occupante, se l'interno esiste ancora.
    pub occupant_name: Option<String>,
}

/// Evento `YggHotDesk` del dialplan con valori già validati. `denied` (PIN
/// sbagliato) non cambia l'occupazione e non diventa un evento.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HotDeskEvent {
    Login { desk: String, user: String },
    Logout { desk: String, user: String },
}

impl HotDeskEvent {
    /// Evento dai campi di un `ChannelUserevent`; `None` per altri eventi,
    /// per `denied` e per valori che non sono identificatori.
    pub fn from_userevent(eventname: &str, fields: &BTreeMap<String, String>) -> Option<Self> {
        if eventname != HOTDESK_EVENT {
            return None;
        }
        let get = |name: &str| {
            fields
                .get(name)
                .filter(|value| validate_identifier(value).is_ok())
                .cloned()
        };
        let desk = get("desk")?;
        let user = get("user")?;
        match fields.get("action").map(String::as_str) {
            Some("login") => Some(Self::Login { desk, user }),
            Some("logout") => Some(Self::Logout { desk, user }),
            _ => None,
        }
    }
}

fn hotdesk_family(slug: &str) -> String {
    format!("ygg/{slug}/hotdesk")
}

fn at_family(slug: &str) -> String {
    format!("ygg/{slug}/at")
}

fn unavailable() -> ServiceError {
    ServiceError::Unavailable {
        message: AMI_UNAVAILABLE.to_string(),
    }
}

/// Errore AMI: il dettaglio nel log, verso il chiamante `Unavailable`.
fn ami_failed(error: AmiError) -> ServiceError {
    tracing::warn!("AMI: {error}");
    unavailable()
}

fn ami(state: &AppState) -> Result<&AmiClient, ServiceError> {
    state.ami.as_ref().ok_or_else(unavailable)
}

fn collection(db: &mongodb::Database) -> mongodb::Collection<Extension> {
    db.collection::<Extension>(EXTENSIONS_COLLECTION)
}

/// Specchio: `user` occupa `desk` e nessun'altra postazione.
async fn mirror_login(db: &mongodb::Database, desk: &str, user: &str) -> Result<(), ServiceError> {
    collection(db)
        .update_many(
            doc! { "occupant": user, "_id": { "$ne": desk } },
            doc! { "$set": { "occupant": Bson::Null } },
        )
        .await
        .map_err(ServiceError::internal)?;
    collection(db)
        .update_one(
            doc! { "_id": desk, "hot_desk": true },
            doc! { "$set": { "occupant": user } },
        )
        .await
        .map_err(ServiceError::internal)?;
    Ok(())
}

/// Specchio: `desk` libera, se era di `user`.
async fn mirror_logout(db: &mongodb::Database, desk: &str, user: &str) -> Result<(), ServiceError> {
    collection(db)
        .update_one(
            doc! { "_id": desk, "occupant": user },
            doc! { "$set": { "occupant": Bson::Null } },
        )
        .await
        .map_err(ServiceError::internal)?;
    Ok(())
}

pub async fn status(
    _state: &AppState,
    tenant: &TenantContext,
) -> Result<Vec<DeskStatus>, ServiceError> {
    let extensions = domain::list_extensions(&tenant.db)
        .await
        .map_err(ServiceError::internal)?;
    let name_of = |number: &str| {
        extensions
            .iter()
            .find(|extension| extension.number == number)
            .map(|extension| extension.display_name.clone())
    };
    Ok(extensions
        .iter()
        .filter(|extension| extension.hot_desk)
        .map(|desk| DeskStatus {
            desk: desk.number.clone(),
            display_name: desk.display_name.clone(),
            occupant: desk.occupant.clone(),
            occupant_name: desk.occupant.as_deref().and_then(name_of),
        })
        .collect())
}

/// La postazione `desk`: `NotFound` se non esiste, `Malformed` se non è una
/// postazione condivisa.
async fn find_desk(tenant: &TenantContext, desk: &str) -> Result<Extension, ServiceError> {
    let extension = domain::find_extension(&tenant.db, desk)
        .await
        .map_err(ServiceError::internal)?
        .ok_or(ServiceError::NotFound)?;
    if !extension.hot_desk {
        return Err(ServiceError::Malformed {
            field: "desk",
            message: format!("l'interno '{desk}' non è una postazione condivisa"),
        });
    }
    Ok(extension)
}

/// Esito di una sequenza AMI: se fallisce, se aveva già scritto qualcosa.
struct Failed {
    error: AmiError,
    wrote: bool,
}

/// Tiene conto delle scritture di una sequenza: un errore dopo la prima
/// scrittura (anche durante, perché l'azione può essere stata eseguita)
/// lascia AstDB forse a metà.
struct Steps<'a> {
    session: &'a mut AmiSession,
    wrote: bool,
}

impl Steps<'_> {
    fn fail(&self, error: AmiError) -> Failed {
        Failed {
            error,
            wrote: self.wrote,
        }
    }

    async fn get(&mut self, family: &str, key: &str) -> Result<Option<String>, Failed> {
        match self.session.db_get(family, key).await {
            Ok(value) => Ok(value),
            Err(error) => Err(self.fail(error)),
        }
    }

    async fn put(&mut self, family: &str, key: &str, value: &str) -> Result<(), Failed> {
        self.wrote = true;
        match self.session.db_put(family, key, value).await {
            Ok(()) => Ok(()),
            Err(error) => Err(self.fail(error)),
        }
    }

    async fn del(&mut self, family: &str, key: &str) -> Result<(), Failed> {
        self.wrote = true;
        match self.session.db_del(family, key).await {
            Ok(_) => Ok(()),
            Err(error) => Err(self.fail(error)),
        }
    }
}

/// Passaggi di `*11`: `user` lascia la postazione in cui era, il precedente
/// occupante di `desk` esce, poi `at/{user}` e per ultima `hotdesk/{desk}`
/// (il dialplan instrada da `hotdesk`: finché manca la postazione resta
/// libera).
async fn login_steps(
    steps: &mut Steps<'_>,
    slug: &str,
    desk: &str,
    user: &str,
) -> Result<(), Failed> {
    let hotdesk = hotdesk_family(slug);
    let at = at_family(slug);
    let previous_user = steps.get(&hotdesk, desk).await?;
    let previous_desk = steps.get(&at, user).await?;
    if let Some(previous) = previous_user.as_deref().filter(|p| *p != user)
        && steps.get(&at, previous).await?.as_deref() == Some(desk)
    {
        steps.del(&at, previous).await?;
    }
    if let Some(previous) = previous_desk.as_deref().filter(|p| *p != desk)
        && steps.get(&hotdesk, previous).await?.as_deref() == Some(user)
    {
        steps.del(&hotdesk, previous).await?;
    }
    steps.put(&at, user, desk).await?;
    steps.put(&hotdesk, desk, user).await
}

/// AstDB: `desk` libera, e l'occupante non risulta più in `desk`.
async fn free_desk_steps(steps: &mut Steps<'_>, slug: &str, desk: &str) -> Result<(), Failed> {
    let hotdesk = hotdesk_family(slug);
    let at = at_family(slug);
    let user = steps.get(&hotdesk, desk).await?;
    if user.is_some() {
        steps.del(&hotdesk, desk).await?;
    }
    if let Some(user) = user
        && steps.get(&at, &user).await?.as_deref() == Some(desk)
    {
        steps.del(&at, &user).await?;
    }
    Ok(())
}

/// AstDB: `user` non occupa più nessuna postazione.
async fn free_user_steps(steps: &mut Steps<'_>, slug: &str, user: &str) -> Result<(), Failed> {
    let hotdesk = hotdesk_family(slug);
    let at = at_family(slug);
    let desk = steps.get(&at, user).await?;
    if let Some(desk) = &desk
        && steps.get(&hotdesk, desk).await?.as_deref() == Some(user)
    {
        steps.del(&hotdesk, desk).await?;
    }
    if desk.is_some() {
        steps.del(&at, user).await?;
    }
    Ok(())
}

/// Quale sequenza eseguire su AstDB.
enum Operation<'a> {
    Login {
        desk: &'a str,
        user: &'a str,
    },
    FreeDesk {
        desk: &'a str,
    },
    /// L'interno esce da ogni ruolo: come postazione e come occupante.
    Release {
        number: &'a str,
    },
}

/// Esegue `operation` sotto il lucchetto in una sessione AMI e poi
/// riallinea lo specchio del tenant da AstDB. Un errore AMI dopo la prima
/// scrittura riallinea comunque il tenant (in una sessione nuova) prima di
/// restituire `Unavailable`.
async fn run_operation(
    state: &AppState,
    tenant: &TenantContext,
    operation: Operation<'_>,
) -> Result<(), ServiceError> {
    let ami = ami(state)?;
    let _guard = state.hotdesk_lock.lock().await;
    let slug = tenant.slug.as_str();
    let mut session = ami.connect().await.map_err(ami_failed)?;
    let mut steps = Steps {
        session: &mut session,
        wrote: false,
    };
    let outcome = match operation {
        Operation::Login { desk, user } => login_steps(&mut steps, slug, desk, user).await,
        Operation::FreeDesk { desk } => free_desk_steps(&mut steps, slug, desk).await,
        Operation::Release { number } => match free_desk_steps(&mut steps, slug, number).await {
            Ok(()) => free_user_steps(&mut steps, slug, number).await,
            Err(failed) => Err(failed),
        },
    };
    match outcome {
        Ok(()) => {
            let reconciled = reconcile_tenant(&tenant.db, slug, &mut session).await;
            session.close().await;
            reconciled
        }
        Err(Failed { error, wrote }) => {
            tracing::warn!("AMI: {error}");
            drop(session);
            if wrote {
                // AstDB può essere a metà: lo specchio segue AstDB, se AMI
                // risponde di nuovo.
                match ami.connect().await {
                    Ok(mut retry) => {
                        if reconcile_tenant(&tenant.db, slug, &mut retry)
                            .await
                            .is_err()
                        {
                            tracing::warn!(
                                "postazioni: riallineamento dopo un errore non riuscito"
                            );
                        }
                        retry.close().await;
                    }
                    Err(error) => tracing::warn!("AMI: {error}"),
                }
            }
            Err(unavailable())
        }
    }
}

/// Fa entrare `user` nella postazione `desk` dal pannello, senza PIN e
/// senza contare i blocchi dei PIN (dal pannello non si digita un PIN). Le
/// regole sono quelle del telefono: `user` esce dalla postazione in cui era
/// e il precedente occupante di `desk` esce.
pub async fn login(
    state: &AppState,
    tenant: &TenantContext,
    desk: &str,
    user: &str,
) -> Result<(), ServiceError> {
    find_desk(tenant, desk).await?;
    if user.is_empty() {
        return Err(ServiceError::Malformed {
            field: "user",
            message: "indicare l'interno che entra nella postazione".to_string(),
        });
    }
    if !is_numeric_number(user) {
        return Err(ServiceError::Malformed {
            field: "user",
            message: "solo un interno con un numero di sole cifre può entrare in una postazione"
                .to_string(),
        });
    }
    let occupant = domain::find_extension(&tenant.db, user)
        .await
        .map_err(ServiceError::internal)?
        .ok_or_else(|| ServiceError::ReferenceMissing {
            field: "user",
            message: format!("l'interno '{user}' non esiste"),
        })?;
    if occupant.hot_desk {
        return Err(ServiceError::Malformed {
            field: "user",
            message: format!(
                "l'interno '{user}' è una postazione condivisa: non può entrare in un'altra postazione"
            ),
        });
    }
    run_operation(state, tenant, Operation::Login { desk, user }).await
}

/// Libera la postazione `desk` (come `*12`). Una postazione già libera non
/// è un errore.
pub async fn logout(
    state: &AppState,
    tenant: &TenantContext,
    desk: &str,
) -> Result<(), ServiceError> {
    find_desk(tenant, desk).await?;
    run_operation(state, tenant, Operation::FreeDesk { desk }).await
}

async fn tenant_has_desks(tenant: &TenantContext) -> Result<bool, ServiceError> {
    Ok(collection(&tenant.db)
        .count_documents(doc! { "hot_desk": true })
        .await
        .map_err(ServiceError::internal)?
        > 0)
}

/// Toglie l'interno da ogni occupazione, come postazione e come occupante,
/// in AstDB e nello specchio: prima di cancellarlo o di cambiarne il ruolo
/// (Review Focus 3). Serve AMI solo se il tenant ha postazioni (o l'interno
/// lo è): altrimenti in AstDB non c'è nulla da liberare.
pub(crate) async fn release_extension(
    state: &AppState,
    tenant: &TenantContext,
    extension: &Extension,
) -> Result<(), ServiceError> {
    if !extension.hot_desk && !tenant_has_desks(tenant).await? {
        return Ok(());
    }
    run_operation(
        state,
        tenant,
        Operation::Release {
            number: &extension.number,
        },
    )
    .await?;
    // Lo specchio dell'interno stesso, che il riallineamento lascia se è
    // ancora una postazione con un occupante valido in AstDB: qui no.
    collection(&tenant.db)
        .update_many(
            doc! { "$or": [ { "_id": &extension.number }, { "occupant": &extension.number } ] },
            doc! { "$set": { "occupant": Bson::Null } },
        )
        .await
        .map_err(ServiceError::internal)?;
    Ok(())
}

/// Un interno nuovo non eredita chiavi rimaste in AstDB con il suo numero
/// (per esempio di un interno cancellato con Asterisk giù). Solo nei tenant
/// con postazioni; un errore resta nel log: la creazione non fallisce, e il
/// riallineamento periodico cancella comunque le chiavi orfane.
pub(crate) async fn forget_number(state: &AppState, tenant: &TenantContext, number: &str) {
    let Some(ami) = state.ami.as_ref() else {
        return;
    };
    match tenant_has_desks(tenant).await {
        Ok(true) => {}
        _ => return,
    }
    let _guard = state.hotdesk_lock.lock().await;
    let slug = tenant.slug.as_str();
    let mut session = match ami.connect().await {
        Ok(session) => session,
        Err(error) => {
            tracing::warn!("AMI: {error}");
            return;
        }
    };
    for family in [at_family(slug), hotdesk_family(slug)] {
        if let Err(error) = session.db_del(&family, number).await {
            tracing::warn!("AMI: {error}");
            break;
        }
    }
    session.close().await;
}

/// Applica allo specchio un evento del dialplan del tenant `slug`.
pub async fn on_event(
    mongo: &MongoContext,
    slug: &TenantSlug,
    event: &HotDeskEvent,
) -> Result<(), ServiceError> {
    let db = mongo.tenant(slug);
    match event {
        HotDeskEvent::Login { desk, user } => mirror_login(&db, desk, user).await,
        HotDeskEvent::Logout { desk, user } => mirror_logout(&db, desk, user).await,
    }
}

/// Occupante ammesso: un interno esistente, non postazione, di sole cifre
/// (gli altri non possono occupare, e il dialplan li ignora).
fn can_occupy(extensions: &[Extension], user: &str) -> bool {
    is_numeric_number(user)
        && extensions
            .iter()
            .any(|extension| extension.number == user && !extension.hot_desk)
}

fn is_desk(extensions: &[Extension], desk: &str) -> bool {
    extensions
        .iter()
        .any(|extension| extension.number == desk && extension.hot_desk)
}

/// Coppia valida: `hotdesk/{desk}` = `user` e `at/{user}` = `desk`.
fn valid_pair(
    extensions: &[Extension],
    desk: &str,
    user: Option<&str>,
    back: Option<&str>,
) -> bool {
    match user {
        Some(user) => {
            is_desk(extensions, desk) && can_occupy(extensions, user) && back == Some(desk)
        }
        None => false,
    }
}

/// Riallinea il tenant `slug` da AstDB: legge `hotdesk` e `at`, cancella le
/// chiavi orfane (ricontrollate subito prima di cancellarle, per non
/// togliere un accesso del telefono a metà) e porta lo specchio sulle coppie
/// valide. Lo specchio cambia solo se vale ancora quanto letto all'inizio:
/// un evento arrivato nel frattempo non è sovrascritto.
async fn reconcile_tenant(
    db: &mongodb::Database,
    slug: &str,
    session: &mut AmiSession,
) -> Result<(), ServiceError> {
    let extensions = domain::list_extensions(db)
        .await
        .map_err(ServiceError::internal)?;
    let hotdesk = hotdesk_family(slug);
    let at = at_family(slug);
    let desks: BTreeMap<String, String> = session
        .db_get_tree(&hotdesk)
        .await
        .map_err(ami_failed)?
        .into_iter()
        .collect();
    let users: BTreeMap<String, String> = session
        .db_get_tree(&at)
        .await
        .map_err(ami_failed)?
        .into_iter()
        .collect();

    let mut valid: BTreeMap<String, String> = BTreeMap::new();
    for (desk, user) in &desks {
        let back = users.get(user).map(String::as_str);
        if valid_pair(&extensions, desk, Some(user), back) {
            valid.insert(desk.clone(), user.clone());
            continue;
        }
        // Ricontrollo sui valori attuali prima di cancellare.
        let user = session.db_get(&hotdesk, desk).await.map_err(ami_failed)?;
        let back = match &user {
            Some(user) => session.db_get(&at, user).await.map_err(ami_failed)?,
            None => None,
        };
        if valid_pair(&extensions, desk, user.as_deref(), back.as_deref()) {
            if let Some(user) = user {
                valid.insert(desk.clone(), user);
            }
        } else if user.is_some() {
            session.db_del(&hotdesk, desk).await.map_err(ami_failed)?;
        }
    }
    for (user, desk) in &users {
        if valid.get(desk) == Some(user) {
            continue;
        }
        let desk = session.db_get(&at, user).await.map_err(ami_failed)?;
        let forward = match &desk {
            Some(desk) => session.db_get(&hotdesk, desk).await.map_err(ami_failed)?,
            None => None,
        };
        let crossing = desk.as_deref().is_some_and(|desk| {
            valid_pair(&extensions, desk, forward.as_deref(), Some(desk))
                && forward.as_deref() == Some(user.as_str())
        });
        if crossing {
            if let Some(desk) = desk {
                valid.insert(desk, user.clone());
            }
        } else if desk.is_some() {
            session.db_del(&at, user).await.map_err(ami_failed)?;
        }
    }

    for extension in &extensions {
        let wanted = if extension.hot_desk {
            valid.get(&extension.number).map(String::as_str)
        } else {
            None
        };
        if extension.occupant.as_deref() != wanted {
            collection(db)
                .update_one(
                    doc! { "_id": &extension.number, "occupant": extension.occupant.as_deref() },
                    doc! { "$set": { "occupant": wanted } },
                )
                .await
                .map_err(ServiceError::internal)?;
        }
    }
    Ok(())
}

/// Riallinea lo specchio di ogni tenant da AstDB, sotto `lock`, in una
/// sessione AMI aperta solo se serve. Un tenant senza postazioni né
/// occupanti nello specchio non interroga AMI. Con AMI irraggiungibile
/// restituisce `Unavailable` e lascia lo specchio com'era.
pub async fn reconcile_hotdesk(
    mongo: &MongoContext,
    ami: &AmiClient,
    lock: &HotDeskLock,
) -> Result<(), ServiceError> {
    let _guard = lock.lock().await;
    let slugs = yggdrasil_db::list_tenant_slugs(mongo)
        .await
        .map_err(ServiceError::internal)?;
    let mut session: Option<AmiSession> = None;
    let mut result = Ok(());
    for slug in slugs {
        let Ok(slug) = TenantSlug::parse(&slug) else {
            continue;
        };
        let db = mongo.tenant(&slug);
        let extensions = match domain::list_extensions(&db).await {
            Ok(extensions) => extensions,
            Err(error) => {
                result = Err(ServiceError::internal(error));
                break;
            }
        };
        if !extensions
            .iter()
            .any(|extension| extension.hot_desk || extension.occupant.is_some())
        {
            continue;
        }
        if session.is_none() {
            match ami.connect().await {
                Ok(opened) => session = Some(opened),
                Err(error) => {
                    result = Err(ami_failed(error));
                    break;
                }
            }
        }
        let Some(open) = session.as_mut() else {
            break;
        };
        if let Err(error) = reconcile_tenant(&db, slug.as_str(), open).await {
            result = Err(error);
            break;
        }
    }
    if let Some(session) = session {
        session.close().await;
    }
    result
}

/// Slug dei tenant in cache per attribuire gli eventi: riletti solo quando
/// un canale non corrisponde a nessuno di quelli noti.
struct TenantCache {
    slugs: Vec<String>,
}

impl TenantCache {
    async fn tenant_of(&mut self, mongo: &MongoContext, channel: &str) -> Option<TenantSlug> {
        if yggdrasil_ari::tenant_of(channel, &self.slugs).is_none() {
            match yggdrasil_db::list_tenant_slugs(mongo).await {
                Ok(slugs) => self.slugs = slugs,
                Err(error) => {
                    tracing::warn!("postazioni: elenco dei tenant non leggibile: {error}");
                    return None;
                }
            }
        }
        yggdrasil_ari::tenant_of(channel, &self.slugs)
            .and_then(|slug| TenantSlug::parse(&slug).ok())
    }
}

/// Task sequenziale dello specchio: applica gli eventi nell'ordine di
/// arrivo, finché il canale resta aperto.
async fn apply_events(
    mongo: Arc<MongoContext>,
    mut events: UnboundedReceiver<(String, HotDeskEvent)>,
) {
    let mut cache = TenantCache { slugs: Vec::new() };
    while let Some((channel, event)) = events.recv().await {
        match cache.tenant_of(&mongo, &channel).await {
            Some(slug) => {
                if on_event(&mongo, &slug, &event).await.is_err() {
                    tracing::warn!("postazioni: specchio non aggiornato da un evento");
                }
            }
            None => tracing::warn!("postazioni: evento da un canale senza tenant"),
        }
    }
}

/// Unico task del riallineamento: a ogni richiesta (connessione ad ARI) e
/// ogni [`PERIODIC_RECONCILE`]. Le richieste ravvicinate si fondono.
async fn reconcile_loop(
    mongo: Arc<MongoContext>,
    ami: AmiClient,
    lock: HotDeskLock,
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
        let mut done = false;
        for attempt in 1..=attempts {
            if reconcile_hotdesk(&mongo, &ami, &lock).await.is_ok() {
                done = true;
                break;
            }
            if attempt < attempts {
                tokio::time::sleep(RECONCILE_RETRY).await;
            }
        }
        if !done {
            tracing::warn!("postazioni: riallineamento da AstDB non riuscito");
        }
    }
}

/// Evento delle postazioni contenuto in un evento ARI, con il canale.
fn hotdesk_event(event: &CallEvent) -> Option<(String, HotDeskEvent)> {
    match event {
        CallEvent::Event {
            event:
                AriCallEvent::ChannelUserevent {
                    channel,
                    eventname,
                    userevent,
                },
            ..
        } => HotDeskEvent::from_userevent(eventname, userevent)
            .map(|parsed| (channel.name.clone(), parsed)),
        _ => None,
    }
}

/// Sta fra il client degli eventi ARI e il registro chiamate: inoltra ogni
/// evento a `forward` così com'è e nello stesso ordine, senza aspettare
/// MongoDB; gli eventi `YggHotDesk` vanno anche al task dello specchio. A
/// ogni `Connected` chiede il riallineamento (se c'è AMI), che gira anche
/// ogni [`PERIODIC_RECONCILE`]. Allo spegnimento inoltra gli eventi rimasti
/// in coda. Non fallisce mai: gli errori vanno nel log.
pub async fn run_hotdesk_events(
    mongo: Arc<MongoContext>,
    ami: Option<AmiClient>,
    lock: HotDeskLock,
    mut events: UnboundedReceiver<CallEvent>,
    forward: UnboundedSender<CallEvent>,
    shutdown: impl Future<Output = ()>,
) {
    let (mirror_tx, mirror_rx) = tokio::sync::mpsc::unbounded_channel();
    let mirror = tokio::spawn(apply_events(mongo.clone(), mirror_rx));
    let requested = Arc::new(tokio::sync::Notify::new());
    let reconciler =
        ami.map(|ami| tokio::spawn(reconcile_loop(mongo.clone(), ami, lock, requested.clone())));

    let dispatch = |event: CallEvent| {
        let hotdesk = hotdesk_event(&event);
        if matches!(event, CallEvent::Connected { .. }) {
            requested.notify_one();
        }
        // Il registro chiamate riceve l'evento per primo.
        let _ = forward.send(event);
        if let Some(hotdesk) = hotdesk {
            let _ = mirror_tx.send(hotdesk);
        }
    };

    tokio::pin!(shutdown);
    loop {
        tokio::select! {
            biased;
            () = &mut shutdown => break,
            received = events.recv() => match received {
                Some(event) => dispatch(event),
                None => break,
            },
        }
    }
    // Eventi già in coda allo spegnimento: al registro chiamate comunque.
    while let Ok(event) = events.try_recv() {
        dispatch(event);
    }

    if let Some(reconciler) = reconciler {
        reconciler.abort();
    }
    drop(mirror_tx);
    if tokio::time::timeout(SHUTDOWN_DRAIN, mirror).await.is_err() {
        tracing::warn!("postazioni: specchio non svuotato allo spegnimento");
    }
}
