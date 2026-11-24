//! Lotti di parcheggio del tenant: elenco, lettura, creazione, modifica,
//! cancellazione e vista dal vivo degli slot. Validazione, numeri e
//! destinazioni sono del dominio (`yggdrasil_telephony::parking`); qui si
//! attribuisce l'errore al campo e si rigenera la configurazione.

use super::cdr::shown_number;
use super::{ServiceError, non_empty, regenerate_and_reload};
use crate::tenant::{AppState, TenantContext};
use mongodb::bson::DateTime;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use yggdrasil_telephony::TelephonyError;
use yggdrasil_telephony::cdr::number::normalize;
use yggdrasil_telephony::extension::find_extension;
use yggdrasil_telephony::parking::{
    self as domain, ParkState, ParkTimeout, ParkedCall, ParkingLot, occupied_in_removed_range,
};
use yggdrasil_telephony::route::Destination;
use yggdrasil_telephony::settings;
use yggdrasil_telephony::validation::validate_name;

/// Campi di un lotto (il nome è a parte: in modifica non cambia). I campi
/// assenti prendono i predefiniti del dominio (120 s, ritorno a chi ha
/// parcheggiato, annuncio dello slot).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ParkingLotInput {
    pub number: String,
    pub first_slot: u32,
    pub slot_count: u8,
    #[serde(default)]
    pub timeout_s: Option<u32>,
    #[serde(default)]
    pub on_timeout: ParkTimeout,
    pub fallback: Destination,
    #[serde(default)]
    pub music_class: Option<String>,
    #[serde(default)]
    pub announce_slot: Option<bool>,
}

impl ParkingLotInput {
    fn into_lot(self, name: &str) -> ParkingLot {
        let mut lot = ParkingLot::new(
            name,
            &self.number,
            self.first_slot,
            self.slot_count,
            self.fallback,
        );
        lot.timeout_s = self.timeout_s.unwrap_or(lot.timeout_s);
        lot.on_timeout = self.on_timeout;
        lot.music_class = non_empty(self.music_class);
        lot.announce_slot = self.announce_slot.unwrap_or(lot.announce_slot);
        lot
    }
}

/// Slot occupato nella vista dal vivo.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LiveSlot {
    pub slot: u32,
    pub state: ParkState,
    /// Numero di chi chiama: completo con `PersonalData: Lettura`, altrimenti
    /// censurato come nel registro chiamate; un interno resta com'è.
    /// `None` per una consultazione che non ha ancora una chiamata.
    pub caller: Option<String>,
    /// Interno che ha parcheggiato, se noto.
    pub parked_by: Option<String>,
    /// Secondi dal parcheggio.
    pub parked_s: u64,
    /// Secondi alla scadenza: solo per una chiamata in attesa (`Parked`).
    pub remaining_s: Option<u64>,
}

/// Slot occupati di un lotto con il suo timeout, in ordine di slot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ParkingLive {
    pub name: String,
    pub timeout_s: u32,
    pub slots: Vec<LiveSlot>,
}

fn write_error(error: TelephonyError) -> ServiceError {
    match error {
        TelephonyError::AlreadyExists => ServiceError::Duplicate { field: "number" },
        TelephonyError::NotFound(message) => ServiceError::ReferenceMissing {
            field: "fallback",
            message,
        },
        error @ TelephonyError::ExternalClassRequired => {
            ServiceError::from_validation(error, "fallback", false)
        }
        error => ServiceError::from_validation(error, "number", false),
    }
}

/// `InUse` con gli slot occupati (`slot 3`), come per le rotte che bloccano.
fn busy_error(slots: impl IntoIterator<Item = u32>) -> ServiceError {
    let by: Vec<String> = slots
        .into_iter()
        .map(|slot| format!("slot {slot}"))
        .collect();
    if by.is_empty() {
        // Gli slot si sono liberati fra il rifiuto e la lettura.
        ServiceError::Modified
    } else {
        ServiceError::InUse { by }
    }
}

pub async fn list(
    _state: &AppState,
    tenant: &TenantContext,
) -> Result<Vec<ParkingLot>, ServiceError> {
    domain::list_lots(&tenant.db)
        .await
        .map_err(ServiceError::internal)
}

pub async fn get(
    _state: &AppState,
    tenant: &TenantContext,
    name: &str,
) -> Result<ParkingLot, ServiceError> {
    domain::find_lot(&tenant.db, name)
        .await
        .map_err(ServiceError::internal)?
        .ok_or(ServiceError::NotFound)
}

pub async fn create(
    state: &AppState,
    tenant: &TenantContext,
    name: &str,
    input: ParkingLotInput,
) -> Result<ParkingLot, ServiceError> {
    validate_name(name).map_err(|error| ServiceError::from_validation(error, "name", false))?;
    if domain::find_lot(&tenant.db, name)
        .await
        .map_err(ServiceError::internal)?
        .is_some()
    {
        return Err(ServiceError::Duplicate { field: "name" });
    }
    let lot = domain::create_lot(&tenant.db, &input.into_lot(name))
        .await
        .map_err(write_error)?;
    regenerate_and_reload(state).await?;
    Ok(lot)
}

/// `InUse` con gli slot occupati che il lotto nuovo non avrebbe più.
pub async fn update(
    state: &AppState,
    tenant: &TenantContext,
    name: &str,
    input: ParkingLotInput,
) -> Result<(), ServiceError> {
    // Prima l'esistenza: un lotto inesistente è 404 anche con campi non validi.
    let current = get(state, tenant, name).await?;
    let lot = input.into_lot(name);
    match domain::update_lot(&tenant.db, &lot).await {
        Ok(true) => {}
        Ok(false) => return Err(ServiceError::NotFound),
        Err(TelephonyError::Conflict(_)) => {
            let occupied = occupied(tenant, name).await?;
            return Err(busy_error(occupied_in_removed_range(
                &current, &lot, &occupied,
            )));
        }
        Err(error) => return Err(write_error(error)),
    }
    regenerate_and_reload(state).await
}

/// `InUse` con gli slot occupati.
pub async fn delete(
    state: &AppState,
    tenant: &TenantContext,
    name: &str,
) -> Result<(), ServiceError> {
    match domain::delete_lot(&tenant.db, name).await {
        Ok(true) => {}
        Ok(false) => return Err(ServiceError::NotFound),
        Err(TelephonyError::Conflict(_)) => return Err(busy_error(occupied(tenant, name).await?)),
        Err(error) => return Err(ServiceError::from_validation(error, "name", false)),
    }
    regenerate_and_reload(state).await
}

async fn occupied(tenant: &TenantContext, name: &str) -> Result<BTreeSet<u32>, ServiceError> {
    Ok(domain::list_parked(&tenant.db, Some(name))
        .await
        .map_err(ServiceError::internal)?
        .into_iter()
        .map(|call| call.slot)
        .collect())
}

/// Vista dal vivo degli slot occupati. `numbers_visible`: l'utente ha
/// `PersonalData: Lettura`; senza, i numeri esterni sono censurati come nel
/// registro chiamate.
pub async fn live(
    _state: &AppState,
    tenant: &TenantContext,
    name: &str,
    numbers_visible: bool,
) -> Result<ParkingLive, ServiceError> {
    let lot = domain::find_lot(&tenant.db, name)
        .await
        .map_err(ServiceError::internal)?
        .ok_or(ServiceError::NotFound)?;
    let calls = domain::list_parked(&tenant.db, Some(name))
        .await
        .map_err(ServiceError::internal)?;
    let country = settings::get_settings(&tenant.db)
        .await
        .map_err(ServiceError::internal)?
        .default_country;
    let now = DateTime::now();
    let mut slots = Vec::with_capacity(calls.len());
    for call in calls {
        let caller = shown_caller(tenant, &call, &country, numbers_visible).await?;
        slots.push(live_slot(&call, caller, now));
    }
    Ok(ParkingLive {
        name: lot.name,
        timeout_s: lot.timeout_s,
        slots,
    })
}

fn live_slot(call: &ParkedCall, caller: Option<String>, now: DateTime) -> LiveSlot {
    let seconds_between = |from: DateTime, to: DateTime| {
        u64::try_from((to.timestamp_millis() - from.timestamp_millis()).max(0) / 1000).unwrap_or(0)
    };
    LiveSlot {
        slot: call.slot,
        state: call.state,
        caller,
        parked_by: call.parked_by.clone(),
        parked_s: seconds_between(call.parked_at, now),
        remaining_s: (call.state == ParkState::Parked).then(|| seconds_between(now, call.deadline)),
    }
}

/// Il chiamante nella forma per l'utente: un interno del tenant com'è, un
/// numero esterno completo o censurato.
async fn shown_caller(
    tenant: &TenantContext,
    call: &ParkedCall,
    country: &str,
    numbers_visible: bool,
) -> Result<Option<String>, ServiceError> {
    if call.caller.is_empty() {
        return Ok(None);
    }
    let internal = find_extension(&tenant.db, &call.caller)
        .await
        .map_err(ServiceError::internal)?
        .is_some();
    Ok(Some(if internal {
        call.caller.clone()
    } else {
        shown_number(&normalize(&call.caller, country), numbers_visible)
    }))
}
