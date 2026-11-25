//! Filtro segretaria dell'interno: la configurazione sta in MongoDB, lo stato
//! «attivo» in AstDB (`ygg/{slug}/secretary/{interno}`: `1` attivo, `0`
//! spento) con una copia in MongoDB, come il follow-me. `*47` dal telefono
//! scrive la chiave nel dialplan; la copia la segue a ogni allineamento
//! ([`sync_tenant`]). A chiave assente il dialplan usa la copia generata.
//!
//! Il dialplan non ha un'operazione di semina atomica per i filtri (come
//! `ygg-followme`): [`sync_tenant`] legge la chiave e la scrive solo se
//! manca ancora.

use super::astdb::{AstDb, AstDbError};
use super::cdr::shown_number;
use super::follow_me::stored_states;
use super::queue_agents::SyncError;
use super::{ServiceError, regenerate_and_reload};
use crate::tenant::{AppState, TenantContext};
use mongodb::Database;
use std::collections::BTreeSet;
use yggdrasil_telephony::TelephonyError;
use yggdrasil_telephony::cdr::number::normalize;
use yggdrasil_telephony::config_gen::filter_key;
use yggdrasil_telephony::secretary_filter::{
    self as domain, FilterExit, FilterStrategy, SecretaryFilter,
};

/// Filtro come arriva da REST e TUI: l'interno viene dal percorso e lo stato
/// «attivo» non ne fa parte. I campi assenti prendono i predefiniti.
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
pub struct SecretaryFilterInput {
    pub secretaries: Vec<String>,
    #[serde(default)]
    pub strategy: FilterStrategy,
    #[serde(default)]
    pub ring_seconds: Option<u8>,
    #[serde(default)]
    pub pass_numbers: Vec<String>,
    #[serde(default)]
    pub pass_extensions: Vec<String>,
    #[serde(default)]
    pub no_answer: FilterExit,
}

impl SecretaryFilterInput {
    /// Il filtro dell'interno `number`, non attivo.
    pub fn into_filter(self, number: &str) -> SecretaryFilter {
        let mut filter = SecretaryFilter::new(number, self.secretaries);
        filter.strategy = self.strategy;
        filter.ring_seconds = self.ring_seconds.unwrap_or(filter.ring_seconds);
        filter.pass_numbers = self.pass_numbers;
        filter.pass_extensions = self.pass_extensions;
        filter.no_answer = self.no_answer;
        filter
    }
}

fn family(slug: &str) -> String {
    // La chiave del dialplan è `ygg/{slug}/secretary/{interno}`.
    let key = filter_key(slug, "");
    key.trim_end_matches('/').to_string()
}

fn asterisk_down() -> ServiceError {
    ServiceError::Unavailable {
        message: "Asterisk non raggiungibile".to_string(),
    }
}

fn write_error(error: TelephonyError) -> ServiceError {
    match error {
        TelephonyError::NotFound(message) => ServiceError::ReferenceMissing {
            field: "secretaries",
            message,
        },
        error => ServiceError::from_validation(error, "secretaries", false),
    }
}

/// Il filtro dell'interno; `None` se non ne ha uno.
pub async fn get(
    _state: &AppState,
    tenant: &TenantContext,
    number: &str,
) -> Result<Option<SecretaryFilter>, ServiceError> {
    if yggdrasil_telephony::extension::find_extension(&tenant.db, number)
        .await
        .map_err(ServiceError::internal)?
        .is_none()
    {
        return Err(ServiceError::NotFound);
    }
    domain::find_filter(&tenant.db, number)
        .await
        .map_err(ServiceError::internal)
}

/// Un pattern dei numeri che passano, nascosto.
pub const MASKED_PATTERN: &str = "pattern nascosto";

/// I numeri che passano come li vede l'utente: completi con
/// `PersonalData: Lettura`, altrimenti censurati come nel registro chiamate.
pub async fn shown_pass_numbers(
    tenant: &TenantContext,
    numbers: &[String],
    visible: bool,
) -> Result<Vec<String>, ServiceError> {
    if visible || numbers.is_empty() {
        return Ok(numbers.to_vec());
    }
    let country = yggdrasil_telephony::settings::get_settings(&tenant.db)
        .await
        .map_err(ServiceError::internal)?
        .default_country;
    Ok(numbers
        .iter()
        .map(|number| {
            // Un pattern (`_0331X.`) non è un numero: censurarlo come tale
            // mostrerebbe cifre inventate.
            if number.starts_with('_') {
                MASKED_PATTERN.to_string()
            } else {
                shown_number(&normalize(number, &country), false)
            }
        })
        .collect())
}

/// Come [`get`], ma con i numeri che passano come li vede chi legge.
pub async fn get_for_viewer(
    state: &AppState,
    tenant: &TenantContext,
    number: &str,
    numbers_visible: bool,
) -> Result<Option<SecretaryFilter>, ServiceError> {
    let Some(mut filter) = get(state, tenant, number).await? else {
        return Ok(None);
    };
    filter.pass_numbers = shown_pass_numbers(tenant, &filter.pass_numbers, numbers_visible).await?;
    Ok(Some(filter))
}

/// Imposta il filtro (lo stato «attivo» non cambia) o lo toglie con `None`:
/// allora toglie anche la chiave, perché un filtro nuovo non parta acceso.
/// Un filtro nuovo toglie prima l'eventuale chiave rimasta da una rimozione
/// fatta con Asterisk giù: se non si può, `Unavailable` e nulla cambia.
pub async fn set(
    state: &AppState,
    tenant: &TenantContext,
    number: &str,
    input: Option<SecretaryFilter>,
) -> Result<(), ServiceError> {
    let current = get(state, tenant, number).await?;
    match input {
        Some(input) => {
            let filter = SecretaryFilter {
                extension: number.to_string(),
                active_copy: current.as_ref().is_some_and(|known| known.active_copy),
                ..input
            };
            if current.is_none() {
                let astdb = state.hotdesk.backend.as_deref().ok_or_else(asterisk_down)?;
                astdb
                    .del(&family(tenant.slug.as_str()), number)
                    .await
                    .map_err(|error| {
                        tracing::warn!("filtro segretaria: chiave non tolta: {error}");
                        asterisk_down()
                    })?;
                domain::create_filter(&tenant.db, &filter)
                    .await
                    .map_err(write_error)?;
            } else if !domain::update_filter(&tenant.db, &filter)
                .await
                .map_err(write_error)?
            {
                return Err(ServiceError::NotFound);
            }
        }
        None => {
            if current.is_none() {
                return Err(ServiceError::NotFound);
            }
            domain::delete_filter(&tenant.db, number)
                .await
                .map_err(ServiceError::internal)?;
            forget(state, tenant, number).await;
        }
    }
    regenerate_and_reload(state).await
}

/// Attiva o disattiva dal pannello: scrive AstDB, poi la copia. Senza un
/// filtro è `Invalid`; con Asterisk irraggiungibile `Unavailable` e nulla
/// cambia.
pub async fn toggle(
    state: &AppState,
    tenant: &TenantContext,
    number: &str,
    active: bool,
) -> Result<(), ServiceError> {
    if get(state, tenant, number).await?.is_none() {
        return Err(ServiceError::Invalid {
            field: "active",
            message: format!("l'interno {number} non ha un filtro segretaria"),
        });
    }
    let astdb = state.hotdesk.backend.as_deref().ok_or_else(asterisk_down)?;
    astdb
        .put(
            &family(tenant.slug.as_str()),
            number,
            if active { "1" } else { "0" },
        )
        .await
        .map_err(|error| {
            tracing::warn!("filtro segretaria non cambiato: {error}");
            asterisk_down()
        })?;
    domain::set_filter_active_copy(&tenant.db, number, active)
        .await
        .map_err(ServiceError::internal)?;
    Ok(())
}

/// Toglie la chiave dell'interno (filtro tolto). Con Asterisk
/// irraggiungibile resta: senza filtro il dialplan non la legge, e la toglie
/// il primo [`sync_tenant`] o il prossimo filtro ([`set`]).
async fn forget(state: &AppState, tenant: &TenantContext, number: &str) {
    if let Some(astdb) = state.hotdesk.backend.as_deref()
        && let Err(error) = astdb.del(&family(tenant.slug.as_str()), number).await
    {
        tracing::warn!("filtro segretaria: chiave non tolta: {error}");
    }
}

/// Semina la chiave dove manca e la copia è attiva; dove c'è, la copia segue
/// AstDB (mai il contrario). Toglie le chiavi senza filtro.
pub(crate) async fn sync_tenant(
    db: &Database,
    slug: &str,
    astdb: &dyn AstDb,
) -> Result<(), SyncError> {
    let filters = domain::list_filters(db).await?;
    let with_filter: BTreeSet<&str> = filters
        .iter()
        .map(|filter| filter.extension.as_str())
        .collect();
    let family = family(slug);
    let numbers: Vec<&str> = with_filter.iter().copied().collect();
    let states = stored_states(astdb, &family, &numbers).await?;
    // Chiavi senza filtro (filtro o interno cancellato con Asterisk giù).
    // Si riguarda: un filtro appena creato può già avere un `*47`.
    for (number, value) in states
        .iter()
        .filter(|(key, _)| !with_filter.contains(key.as_str()))
    {
        if domain::find_filter(db, number).await?.is_none() {
            astdb.del_if(&family, number, value).await?;
        }
    }
    for filter in &filters {
        let number = filter.extension.as_str();
        match states.get(number) {
            Some(value) => {
                let active = value == "1";
                if active != filter.active_copy {
                    domain::set_filter_active_copy(db, number, active).await?;
                }
            }
            // Scrive solo se la chiave manca ancora: un `*47` arrivato dopo
            // la lettura resta.
            None if filter.active_copy => seed(db, astdb, &family, number).await?,
            None => {}
        }
    }
    Ok(())
}

async fn seed(
    db: &Database,
    astdb: &dyn AstDb,
    family: &str,
    number: &str,
) -> Result<(), SyncError> {
    match astdb.get(family, number).await {
        Ok(Some(value)) => {
            domain::set_filter_active_copy(db, number, value == "1").await?;
            Ok(())
        }
        Ok(None) => match astdb.put(family, number, "1").await {
            Ok(()) => Ok(()),
            Err(AstDbError::Failed) => {
                tracing::debug!("filtro segretaria non ancora seminato");
                Ok(())
            }
            Err(error) => Err(error.into()),
        },
        Err(AstDbError::Failed) => Ok(()),
        Err(error) => Err(error.into()),
    }
}
