//! Postazioni condivise (hot desking): stato, accesso e uscita dal pannello,
//! eventi `YggHotDesk` del dialplan e riallineamento da AstDB.
//!
//! AstDB fa fede per l'instradamento (`ygg/{slug}/hotdesk/{postazione}` =
//! interno, `ygg/{slug}/at/{interno}` = postazione). Il pannello scrive
//! AstDB via AMI con gli stessi passaggi del dialplan di `*11`/`*12`, e solo
//! dopo lo specchio in MongoDB (`Extension::occupant` della postazione): se
//! AMI non risponde l'operazione fallisce con `Unavailable` e lo specchio
//! resta com'era. Gli accessi fatti dal telefono arrivano come
//! `UserEvent(YggHotDesk,…)` via ARI ([`run_hotdesk_events`]); a ogni
//! connessione ad ARI (avvio compreso) lo specchio si riallinea da AstDB
//! ([`reconcile_hotdesk`]). Vedi
//! `docs/superpowers/specs/2026-11-01-phase2-extensions-design.md`
//! (decisione 3).

use super::ServiceError;
use crate::tenant::{AppState, TenantContext};
use mongodb::bson::{Bson, doc};
use serde::Serialize;
use std::collections::BTreeMap;
use std::sync::Arc;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender};
use yggdrasil_ami::AmiClient;
use yggdrasil_ari::{AriCallEvent, CallEvent};
use yggdrasil_db::{MongoContext, TenantSlug};
use yggdrasil_telephony::extension::{
    self as domain, EXTENSIONS_COLLECTION, Extension, is_numeric_number,
};
use yggdrasil_telephony::validation::validate_identifier;

/// Messaggio restituito quando AMI non risponde (il dettaglio va nel log).
pub const AMI_UNAVAILABLE: &str =
    "Asterisk non raggiungibile: l'occupazione delle postazioni non è cambiata";

/// Tentativi del riallineamento dopo una connessione ad ARI, a
/// [`RECONCILE_RETRY`] l'uno dall'altro: l'AMI può non essere ancora pronto.
const RECONCILE_ATTEMPTS: u32 = 5;
const RECONCILE_RETRY: std::time::Duration = std::time::Duration::from_secs(2);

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

/// Errore AMI: il dettaglio nel log, verso il chiamante `Unavailable`.
fn ami_failed(error: yggdrasil_ami::AmiError) -> ServiceError {
    tracing::warn!("AMI: {error}");
    ServiceError::Unavailable {
        message: AMI_UNAVAILABLE.to_string(),
    }
}

fn ami(state: &AppState) -> Result<&AmiClient, ServiceError> {
    state.ami.as_ref().ok_or_else(|| ServiceError::Unavailable {
        message: AMI_UNAVAILABLE.to_string(),
    })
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

/// Specchio: `desk` libera (se `user` è indicato, solo se era sua).
async fn mirror_logout(
    db: &mongodb::Database,
    desk: &str,
    user: Option<&str>,
) -> Result<(), ServiceError> {
    let mut filter = doc! { "_id": desk };
    if let Some(user) = user {
        filter.insert("occupant", user);
    }
    collection(db)
        .update_one(filter, doc! { "$set": { "occupant": Bson::Null } })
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

    let ami = ami(state)?;
    let slug = tenant.slug.as_str();
    let hotdesk = hotdesk_family(slug);
    let at = at_family(slug);
    // Stessi passaggi del dialplan di `*11` (`config_gen.rs`).
    let previous_user = ami.db_get(&hotdesk, desk).await.map_err(ami_failed)?;
    let previous_desk = ami.db_get(&at, user).await.map_err(ami_failed)?;
    if let Some(previous) = previous_user.as_deref().filter(|p| *p != user)
        && ami
            .db_get(&at, previous)
            .await
            .map_err(ami_failed)?
            .as_deref()
            == Some(desk)
    {
        ami.db_del(&at, previous).await.map_err(ami_failed)?;
    }
    if let Some(previous) = previous_desk.as_deref().filter(|p| *p != desk)
        && ami
            .db_get(&hotdesk, previous)
            .await
            .map_err(ami_failed)?
            .as_deref()
            == Some(user)
    {
        ami.db_del(&hotdesk, previous).await.map_err(ami_failed)?;
    }
    ami.db_put(&hotdesk, desk, user).await.map_err(ami_failed)?;
    ami.db_put(&at, user, desk).await.map_err(ami_failed)?;

    mirror_login(&tenant.db, desk, user).await
}

/// Libera la postazione `desk` (come `*12`). Una postazione già libera non
/// è un errore.
pub async fn logout(
    state: &AppState,
    tenant: &TenantContext,
    desk: &str,
) -> Result<(), ServiceError> {
    find_desk(tenant, desk).await?;
    free_desk(ami(state)?, tenant.slug.as_str(), desk).await?;
    mirror_logout(&tenant.db, desk, None).await
}

/// AstDB: `desk` libera, e l'occupante non risulta più in `desk`.
async fn free_desk(ami: &AmiClient, slug: &str, desk: &str) -> Result<(), ServiceError> {
    let hotdesk = hotdesk_family(slug);
    let at = at_family(slug);
    let user = ami.db_get(&hotdesk, desk).await.map_err(ami_failed)?;
    ami.db_del(&hotdesk, desk).await.map_err(ami_failed)?;
    if let Some(user) = user
        && ami.db_get(&at, &user).await.map_err(ami_failed)?.as_deref() == Some(desk)
    {
        ami.db_del(&at, &user).await.map_err(ami_failed)?;
    }
    Ok(())
}

/// AstDB: `user` non occupa più nessuna postazione.
async fn free_user(ami: &AmiClient, slug: &str, user: &str) -> Result<(), ServiceError> {
    let hotdesk = hotdesk_family(slug);
    let at = at_family(slug);
    let desk = ami.db_get(&at, user).await.map_err(ami_failed)?;
    if let Some(desk) = desk
        && ami
            .db_get(&hotdesk, &desk)
            .await
            .map_err(ami_failed)?
            .as_deref()
            == Some(user)
    {
        ami.db_del(&hotdesk, &desk).await.map_err(ami_failed)?;
    }
    ami.db_del(&at, user).await.map_err(ami_failed)?;
    Ok(())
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
    let has_desks = collection(&tenant.db)
        .count_documents(doc! { "hot_desk": true })
        .await
        .map_err(ServiceError::internal)?
        > 0;
    if !has_desks && !extension.hot_desk {
        return Ok(());
    }
    let ami = ami(state)?;
    let slug = tenant.slug.as_str();
    free_desk(ami, slug, &extension.number).await?;
    free_user(ami, slug, &extension.number).await?;
    mirror_logout(&tenant.db, &extension.number, None).await?;
    collection(&tenant.db)
        .update_many(
            doc! { "occupant": &extension.number },
            doc! { "$set": { "occupant": Bson::Null } },
        )
        .await
        .map_err(ServiceError::internal)?;
    Ok(())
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
        HotDeskEvent::Logout { desk, user } => mirror_logout(&db, desk, Some(user)).await,
    }
}

/// Occupante valido in AstDB: un interno esistente, non postazione, di sole
/// cifre (gli altri non possono occupare, e il dialplan li ignora).
fn valid_occupant<'a>(extensions: &[Extension], value: Option<&'a str>) -> Option<&'a str> {
    let value = value?;
    extensions
        .iter()
        .any(|extension| {
            extension.number == value && !extension.hot_desk && is_numeric_number(value)
        })
        .then_some(value)
}

/// Riallinea lo specchio di ogni tenant da AstDB (`DBGetTree` di
/// `ygg/{slug}/hotdesk`). Un tenant senza postazioni né occupanti nello
/// specchio non interroga AMI. Con AMI irraggiungibile restituisce
/// `Unavailable` e lascia lo specchio com'era.
pub async fn reconcile_hotdesk(mongo: &MongoContext, ami: &AmiClient) -> Result<(), ServiceError> {
    let slugs = yggdrasil_db::list_tenant_slugs(mongo)
        .await
        .map_err(ServiceError::internal)?;
    for slug in slugs {
        let Ok(slug) = TenantSlug::parse(&slug) else {
            continue;
        };
        let db = mongo.tenant(&slug);
        let extensions = domain::list_extensions(&db)
            .await
            .map_err(ServiceError::internal)?;
        if !extensions
            .iter()
            .any(|extension| extension.hot_desk || extension.occupant.is_some())
        {
            continue;
        }
        let tree: BTreeMap<String, String> = ami
            .db_get_tree(&hotdesk_family(slug.as_str()))
            .await
            .map_err(ami_failed)?
            .into_iter()
            .collect();
        for extension in &extensions {
            let wanted = if extension.hot_desk {
                valid_occupant(&extensions, tree.get(&extension.number).map(String::as_str))
            } else {
                None
            };
            if extension.occupant.as_deref() != wanted {
                collection(&db)
                    .update_one(
                        doc! { "_id": &extension.number },
                        doc! { "$set": { "occupant": wanted } },
                    )
                    .await
                    .map_err(ServiceError::internal)?;
            }
        }
    }
    Ok(())
}

/// Tenant di un evento del dialplan: quello del canale della postazione
/// (`PJSIP/{slug}-{postazione}-…`).
async fn tenant_of_channel(mongo: &MongoContext, channel: &str) -> Option<TenantSlug> {
    let slugs = match yggdrasil_db::list_tenant_slugs(mongo).await {
        Ok(slugs) => slugs,
        Err(error) => {
            tracing::warn!("postazioni: elenco dei tenant non leggibile: {error}");
            return None;
        }
    };
    yggdrasil_ari::tenant_of(channel, &slugs).and_then(|slug| TenantSlug::parse(&slug).ok())
}

/// Sta fra il client degli eventi ARI e il registro chiamate: inoltra ogni
/// evento a `forward` così com'è e, nell'ordine di arrivo, applica allo
/// specchio gli eventi `YggHotDesk`. A ogni `Connected` (avvio e
/// riconnessione ad ARI) riallinea lo specchio da AstDB, se c'è AMI. Non
/// fallisce mai: gli errori vanno nel log.
pub async fn run_hotdesk_events(
    mongo: Arc<MongoContext>,
    ami: Option<AmiClient>,
    mut events: UnboundedReceiver<CallEvent>,
    forward: UnboundedSender<CallEvent>,
    shutdown: impl Future<Output = ()>,
) {
    tokio::pin!(shutdown);
    loop {
        let event = tokio::select! {
            () = &mut shutdown => break,
            received = events.recv() => match received {
                Some(event) => event,
                None => break,
            },
        };
        let hotdesk = match &event {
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
        };
        let connected = matches!(event, CallEvent::Connected { .. });
        // Il registro chiamate riceve l'evento per primo: lo specchio non lo
        // rallenta.
        let _ = forward.send(event);

        if connected && let Some(ami) = &ami {
            // In un task: AMI può essere ancora in avvio, e gli eventi non
            // devono aspettare.
            let mongo = mongo.clone();
            let ami = ami.clone();
            tokio::spawn(async move {
                for attempt in 1..=RECONCILE_ATTEMPTS {
                    if reconcile_hotdesk(&mongo, &ami).await.is_ok() {
                        return;
                    }
                    if attempt < RECONCILE_ATTEMPTS {
                        tokio::time::sleep(RECONCILE_RETRY).await;
                    }
                }
                tracing::warn!("postazioni: riallineamento da AstDB non riuscito");
            });
        }
        if let Some((channel, event)) = hotdesk {
            match tenant_of_channel(&mongo, &channel).await {
                Some(slug) => {
                    if on_event(&mongo, &slug, &event).await.is_err() {
                        tracing::warn!("postazioni: specchio non aggiornato da un evento");
                    }
                }
                None => tracing::warn!("postazioni: evento da un canale senza tenant"),
            }
        }
    }
}
