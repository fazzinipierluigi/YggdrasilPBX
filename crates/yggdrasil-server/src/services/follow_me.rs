//! Follow-me dell'interno: la catena sta in MongoDB, lo stato «attivo» in
//! AstDB (`ygg/{slug}/followme/{interno}`: `1` attivo, `0` spento) con una
//! copia in MongoDB. La copia semina la chiave solo dove manca, con
//! l'operazione `seed` di `ygg-followme`: uno `0` scritto da `*21` non si
//! sovrascrive mai. A chiave assente il dialplan usa la copia generata.

use super::astdb::{AstDb, AstDbError};
use super::queue_agents::SyncError;
use super::{ServiceError, regenerate_and_reload};
use crate::tenant::{AppState, TenantContext};
use mongodb::Database;
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};
use yggdrasil_telephony::TelephonyError;
use yggdrasil_telephony::extension as extensions;
use yggdrasil_telephony::follow_me::{self as domain, FollowMe, FollowMeStep};

/// Catena del follow-me come arriva da pannello, REST e TUI: lo stato
/// «attivo» non ne fa parte. I campi assenti prendono i predefiniti.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct FollowMeInput {
    #[serde(default)]
    pub initial_ring_s: Option<u8>,
    pub steps: Vec<FollowMeStep>,
    #[serde(default)]
    pub confirm_external: Option<bool>,
}

fn family(slug: &str) -> String {
    yggdrasil_telephony::astdb::family_followme(slug)
}

fn write_error(error: TelephonyError) -> ServiceError {
    match error {
        TelephonyError::NotFound(message) => ServiceError::ReferenceMissing {
            field: "steps",
            message,
        },
        error => ServiceError::from_validation(error, "steps", false),
    }
}

/// Il follow-me dell'interno; `None` se non ne ha uno.
pub async fn get(
    _state: &AppState,
    tenant: &TenantContext,
    number: &str,
) -> Result<Option<FollowMe>, ServiceError> {
    Ok(extensions::find_extension(&tenant.db, number)
        .await
        .map_err(ServiceError::internal)?
        .ok_or(ServiceError::NotFound)?
        .follow_me)
}

/// Imposta la catena (lo stato «attivo» non cambia) o la toglie con `None`:
/// allora toglie anche la chiave, perché un follow-me nuovo non parta acceso.
/// Una catena nuova toglie prima l'eventuale chiave rimasta da una rimozione
/// fatta con Asterisk giù: se non si può, `Unavailable` e nulla cambia.
pub async fn set(
    state: &AppState,
    tenant: &TenantContext,
    number: &str,
    input: Option<FollowMeInput>,
) -> Result<(), ServiceError> {
    let current = get(state, tenant, number).await?;
    let follow_me = input.map(|input| {
        let mut follow_me = FollowMe::new(input.steps);
        if let Some(initial_ring_s) = input.initial_ring_s {
            follow_me.initial_ring_s = initial_ring_s;
        }
        if let Some(confirm_external) = input.confirm_external {
            follow_me.confirm_external = confirm_external;
        }
        follow_me.active_copy = current.as_ref().is_some_and(|known| known.active_copy);
        follow_me
    });
    let removed = follow_me.is_none();
    if current.is_none()
        && !removed
        && let Some(astdb) = state.hotdesk.backend.as_deref()
    {
        astdb
            .del(&family(tenant.slug.as_str()), number)
            .await
            .map_err(|error| {
                tracing::warn!("chiave del follow-me di {number} non tolta: {error}");
                asterisk_down()
            })?;
    }
    let updated = domain::set_follow_me(&tenant.db, number, follow_me.as_ref())
        .await
        .map_err(write_error)?;
    if !updated {
        return Err(ServiceError::NotFound);
    }
    if removed {
        forget(state, tenant, number).await;
    }
    regenerate_and_reload(state).await
}

/// Attiva o disattiva dal pannello: scrive AstDB, poi la copia. Senza una
/// catena è `Invalid`; con Asterisk irraggiungibile `Unavailable` e nulla
/// cambia.
pub async fn set_active(
    state: &AppState,
    tenant: &TenantContext,
    number: &str,
    active: bool,
) -> Result<(), ServiceError> {
    if get(state, tenant, number).await?.is_none() {
        return Err(ServiceError::Invalid {
            field: "active",
            message: format!("l'interno {number} non ha un follow-me"),
        });
    }
    let astdb = state.hotdesk.backend.as_deref().ok_or_else(asterisk_down)?;
    let written = astdb
        .follow_me(tenant.slug.as_str(), number, active)
        .await
        .map_err(|error| {
            tracing::warn!("follow-me non cambiato: {error}");
            asterisk_down()
        })?;
    domain::set_follow_me_active_copy(&tenant.db, number, written)
        .await
        .map_err(ServiceError::internal)?;
    Ok(())
}

fn asterisk_down() -> ServiceError {
    ServiceError::Unavailable {
        message: "Asterisk non raggiungibile".to_string(),
    }
}

/// Lo stato «attivo»: quello di AstDB; se la chiave manca o Asterisk non
/// risponde, la copia.
pub async fn active(
    state: &AppState,
    tenant: &TenantContext,
    number: &str,
) -> Result<bool, ServiceError> {
    let Some(follow_me) = get(state, tenant, number).await? else {
        return Ok(false);
    };
    let stored = match state.hotdesk.backend.as_deref() {
        Some(astdb) => astdb
            .get(&family(tenant.slug.as_str()), number)
            .await
            .unwrap_or_else(|error| {
                tracing::debug!("follow-me letto dalla copia: {error}");
                None
            }),
        None => None,
    };
    Ok(stored.map_or(follow_me.active_copy, |value| value == "1"))
}

/// Toglie la chiave dell'interno (follow-me tolto o interno cancellato). Con
/// Asterisk irraggiungibile resta: senza catena il dialplan non la legge, e
/// la toglie il primo [`sync_tenant`] o la prossima catena ([`set`]).
pub(crate) async fn forget(state: &AppState, tenant: &TenantContext, number: &str) {
    if let Some(astdb) = state.hotdesk.backend.as_deref()
        && let Err(error) = astdb.del(&family(tenant.slug.as_str()), number).await
    {
        tracing::warn!("chiave del follow-me di {number} non tolta: {error}");
    }
}

/// Stati in AstDB. Oltre il limite di `tree` si leggono gli interni uno a
/// uno.
pub(crate) async fn stored_states(
    astdb: &dyn AstDb,
    family: &str,
    numbers: &[&str],
) -> Result<BTreeMap<String, String>, AstDbError> {
    match astdb.tree(family).await {
        Ok(items) => Ok(items.into_iter().collect()),
        Err(AstDbError::TooLarge { .. }) => {
            let mut states = BTreeMap::new();
            for number in numbers {
                if let Some(value) = astdb.get(family, number).await? {
                    states.insert((*number).to_string(), value);
                }
            }
            Ok(states)
        }
        Err(error) => Err(error),
    }
}

/// Semina la chiave dove manca e la copia è attiva; dove c'è, la copia segue
/// AstDB (mai il contrario).
pub(crate) async fn sync_tenant(
    db: &Database,
    slug: &str,
    astdb: &dyn AstDb,
) -> Result<(), SyncError> {
    let all = extensions::list_extensions(db).await?;
    let with_chain: BTreeSet<String> = all
        .iter()
        .filter(|extension| extension.follow_me.is_some())
        .map(|extension| extension.number.clone())
        .collect();
    let with_follow_me: Vec<_> = all
        .into_iter()
        .filter_map(|extension| {
            let follow_me = extension.follow_me?;
            (!extension.hot_desk).then_some((extension.number, follow_me.active_copy))
        })
        .collect();
    let family = family(slug);
    let numbers: Vec<&str> = with_follow_me
        .iter()
        .map(|(number, _)| number.as_str())
        .collect();
    let states = stored_states(astdb, &family, &numbers).await?;
    // Chiavi senza catena, rimaste da una rimozione con Asterisk giù. Si
    // riguarda l'interno: una catena appena creata può già avere un `*21`.
    for (number, value) in states.iter().filter(|(key, _)| !with_chain.contains(*key)) {
        let chain = extensions::find_extension(db, number)
            .await?
            .and_then(|extension| extension.follow_me);
        if chain.is_none() {
            astdb.del_if(&family, number, value).await?;
        }
    }
    for (number, copy) in &with_follow_me {
        match states.get(number) {
            Some(value) => {
                let active = value == "1";
                if active != *copy {
                    domain::set_follow_me_active_copy(db, number, active).await?;
                }
            }
            // Scrive solo se la chiave manca ancora: un `*21` arrivato dopo
            // la lettura resta. Se l'exten non è ancora caricato ci riprova
            // il prossimo giro, e intanto il dialplan usa la copia.
            None if *copy => match astdb.follow_me_seed(slug, number).await {
                Ok(true) => {}
                Ok(false) => {
                    domain::set_follow_me_active_copy(db, number, false).await?;
                }
                Err(AstDbError::Failed) => {
                    tracing::debug!("tenant {slug}: follow-me di {number} non ancora seminato");
                }
                Err(error) => return Err(error.into()),
            },
            None => {}
        }
    }
    Ok(())
}
