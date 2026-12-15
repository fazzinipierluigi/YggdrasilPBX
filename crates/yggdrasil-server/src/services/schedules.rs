//! Orari del tenant: elenco, lettura, creazione (anche delle festività
//! italiane), modifica, cancellazione e anteprima. Ogni scrittura rigenera
//! la configurazione. Validazione, riferimenti fra orari e valutazione sono
//! del dominio (`yggdrasil_telephony::schedule`): qui si attribuisce l'errore
//! al campo. Vedi `docs/superpowers/specs/2026-11-09-phase2-routing-design.md`
//! (decisione 1).

use super::{ServiceError, non_empty, regenerate_and_reload};
use crate::tenant::{AppState, TenantContext};
use jiff::civil::Date;
use jiff::tz::TimeZone;
use jiff::{ToSpan, Zoned};
use serde::Serialize;
use std::collections::HashMap;
use std::ops::RangeInclusive;
use utoipa::ToSchema;
use yggdrasil_telephony::TelephonyError;
use yggdrasil_telephony::route::routes_using_schedule;
use yggdrasil_telephony::schedule::{
    self as domain, Schedule, ScheduleRule, TimeRange, italian_holidays, schedule_matches,
};
use yggdrasil_telephony::settings::get_settings;
use yggdrasil_telephony::validation::validate_name;

/// Giorni ammessi in un'anteprima del pannello e della REST di oggi.
pub const PREVIEW_DAYS: RangeInclusive<u16> = 1..=62;

/// Giorni ammessi in un'anteprima della v1 (spec 7a §13): un anno intero.
pub const V1_PREVIEW_DAYS: RangeInclusive<u16> = 1..=366;

/// Descrizione dell'orario creato da «Crea festività italiane».
const HOLIDAYS_DESCRIPTION: &str = "Festività nazionali italiane";

/// Orario come appare in elenco e in dettaglio. È anche la risorsa della v1
/// (schema `ScheduleInfo`, spec 7a §13), senza la data d'archivio.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct ScheduleInfo {
    pub name: String,
    pub description: Option<String>,
    pub rules: Vec<ScheduleRule>,
}

impl From<Schedule> for ScheduleInfo {
    fn from(schedule: Schedule) -> Self {
        Self {
            name: schedule.name,
            description: schedule.description,
            rules: schedule.rules,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewSchedule {
    pub name: String,
    /// Facoltativa; vuota equivale ad assente.
    pub description: Option<String>,
    pub rules: Vec<ScheduleRule>,
}

/// Modifica di un orario: il nome non cambia (rotte e altri orari lo
/// citano per nome).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScheduleChanges {
    /// Vuota o assente: tolta.
    pub description: Option<String>,
    pub rules: Vec<ScheduleRule>,
}

/// Modifica parziale della v1 (spec 7a §13): un campo assente resta com'è.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SchedulePatch {
    /// `Some(None)` (o vuota) toglie la descrizione.
    pub description: Option<Option<String>>,
    /// Sostituisce le regole intere.
    pub rules: Option<Vec<ScheduleRule>>,
}

impl SchedulePatch {
    /// Nessun campo da cambiare.
    pub fn is_empty(&self) -> bool {
        self.description.is_none() && self.rules.is_none()
    }
}

/// Errore di scrittura del dominio dopo il controllo del nome: formato
/// delle regole, orario richiamato inesistente e riferimento circolare sono
/// del campo `rules` (422), il nome già usato è `Duplicate`.
fn write_error(error: TelephonyError) -> ServiceError {
    match error {
        TelephonyError::AlreadyExists => ServiceError::Duplicate { field: "name" },
        TelephonyError::NotFound(message) => ServiceError::ReferenceMissing {
            field: "rules",
            message,
        },
        error @ TelephonyError::ScheduleCycle(_) => ServiceError::Invalid {
            field: "rules",
            message: error.to_string(),
        },
        error => ServiceError::from_validation(error, "rules", false),
    }
}

pub async fn list(
    _state: &AppState,
    tenant: &TenantContext,
) -> Result<Vec<ScheduleInfo>, ServiceError> {
    let schedules = domain::list_schedules(&tenant.db)
        .await
        .map_err(ServiceError::internal)?;
    Ok(schedules.into_iter().map(ScheduleInfo::from).collect())
}

pub async fn get(
    _state: &AppState,
    tenant: &TenantContext,
    name: &str,
) -> Result<ScheduleInfo, ServiceError> {
    domain::find_schedule(&tenant.db, name)
        .await
        .map_err(ServiceError::internal)?
        .map(ScheduleInfo::from)
        .ok_or(ServiceError::NotFound)
}

pub async fn create(
    state: &AppState,
    tenant: &TenantContext,
    input: NewSchedule,
) -> Result<ScheduleInfo, ServiceError> {
    validate_name(&input.name)
        .map_err(|error| ServiceError::from_validation(error, "name", false))?;
    let description = non_empty(input.description);
    let schedule = domain::create_schedule(
        &tenant.db,
        &input.name,
        description.as_deref(),
        &input.rules,
    )
    .await
    .map_err(write_error)?;
    regenerate_and_reload(state).await?;
    Ok(ScheduleInfo::from(schedule))
}

/// «Crea festività italiane»: un orario `name` con le festività nazionali
/// del dominio ([`italian_holidays`]). Un nome già usato è `Duplicate`.
pub async fn create_italian_holidays(
    state: &AppState,
    tenant: &TenantContext,
    name: &str,
) -> Result<ScheduleInfo, ServiceError> {
    create(
        state,
        tenant,
        NewSchedule {
            name: name.to_string(),
            description: Some(HOLIDAYS_DESCRIPTION.to_string()),
            rules: italian_holidays(),
        },
    )
    .await
}

pub async fn update(
    state: &AppState,
    tenant: &TenantContext,
    name: &str,
    changes: ScheduleChanges,
) -> Result<(), ServiceError> {
    // Prima l'esistenza: un orario inesistente è 404 anche con regole non
    // valide.
    domain::find_schedule(&tenant.db, name)
        .await
        .map_err(ServiceError::internal)?
        .ok_or(ServiceError::NotFound)?;
    let description = non_empty(changes.description);
    let updated = domain::update_schedule(&tenant.db, name, description.as_deref(), &changes.rules)
        .await
        .map_err(write_error)?;
    if !updated {
        return Err(ServiceError::NotFound);
    }
    regenerate_and_reload(state).await
}

/// `PATCH` della v1: legge l'orario (404 se manca), applica i campi
/// presenti e scrive con una sola modifica di dominio, che valida formato
/// delle regole, orari richiamati e circolarità prima di scrivere
/// ([`domain::update_schedule`]); poi rigenera una volta. Le funzioni del
/// pannello ([`update`]) non cambiano.
pub async fn patch(
    state: &AppState,
    tenant: &TenantContext,
    name: &str,
    changes: SchedulePatch,
) -> Result<ScheduleInfo, ServiceError> {
    let current = domain::find_schedule(&tenant.db, name)
        .await
        .map_err(ServiceError::internal)?
        .ok_or(ServiceError::NotFound)?;
    let description = match changes.description {
        Some(description) => non_empty(description),
        None => current.description,
    };
    let rules = changes.rules.unwrap_or(current.rules);
    let updated = domain::update_schedule(&tenant.db, name, description.as_deref(), &rules)
        .await
        .map_err(write_error)?;
    if !updated {
        return Err(ServiceError::NotFound);
    }
    regenerate_and_reload(state).await?;
    // Il dominio scrive descrizione e regole così come sono: niente
    // rilettura.
    Ok(ScheduleInfo::from(Schedule {
        description,
        rules,
        ..current
    }))
}

/// `InUse` con i nomi (in ordine alfabetico) delle rotte con una regola che
/// usa l'orario e degli altri orari che lo richiamano. Una rotta che lo
/// cita fra il controllo e la cancellazione resta con un riferimento
/// sparito: la generazione salta quella regola con un `warn`.
pub async fn delete(
    state: &AppState,
    tenant: &TenantContext,
    name: &str,
) -> Result<(), ServiceError> {
    let mut by = routes_using_schedule(&tenant.db, name)
        .await
        .map_err(ServiceError::internal)?;
    by.extend(
        domain::schedules_using(&tenant.db, name)
            .await
            .map_err(ServiceError::internal)?,
    );
    if !by.is_empty() {
        by.sort();
        by.dedup();
        return Err(ServiceError::InUse { by });
    }
    let deleted = domain::delete_schedule(&tenant.db, name)
        .await
        .map_err(|error| match error {
            TelephonyError::ScheduleInUse(by) => ServiceError::InUse { by },
            error => ServiceError::internal(error),
        })?;
    if !deleted {
        return Err(ServiceError::NotFound);
    }
    regenerate_and_reload(state).await
}

/// Anteprima di `days` giorni da oggi, nel fuso del tenant (vedi
/// [`preview_from`]).
pub async fn preview(
    state: &AppState,
    tenant: &TenantContext,
    name: &str,
    days: u16,
) -> Result<Vec<(Date, Vec<TimeRange>)>, ServiceError> {
    let zone = tenant_zone(tenant).await?;
    let today = Zoned::now().with_time_zone(zone).date();
    preview_from(state, tenant, name, today, days).await
}

/// Per ogni giorno da `from` (compreso) per `days` giorni, le fasce in cui
/// l'orario corrisponde nell'ora locale del tenant, decise dalla stessa
/// funzione del dominio usata nei test di confronto col dialplan
/// ([`schedule_matches`]). Una fascia che arriva alla mezzanotte finisce a
/// `24:00`. Nel giorno del cambio d'ora le ore saltate non compaiono e
/// quelle ripetute contano una volta. `Invalid` sul campo `days` fuori da
/// [`PREVIEW_DAYS`].
pub async fn preview_from(
    _state: &AppState,
    tenant: &TenantContext,
    name: &str,
    from: Date,
    days: u16,
) -> Result<Vec<(Date, Vec<TimeRange>)>, ServiceError> {
    check_days(days, &PREVIEW_DAYS)?;
    preview_days(tenant, name, from, days).await
}

/// Anteprima della v1 (spec 7a §13): `from` assente vale oggi nel fuso del
/// tenant, `days` nell'intervallo [`V1_PREVIEW_DAYS`] (`Invalid` su `days`
/// fuori). Stesso calcolo di [`preview_from`].
pub async fn preview_v1(
    _state: &AppState,
    tenant: &TenantContext,
    name: &str,
    from: Option<Date>,
    days: u16,
) -> Result<Vec<(Date, Vec<TimeRange>)>, ServiceError> {
    check_days(days, &V1_PREVIEW_DAYS)?;
    let from = match from {
        Some(from) => from,
        None => {
            let zone = tenant_zone(tenant).await?;
            Zoned::now().with_time_zone(zone).date()
        }
    };
    preview_days(tenant, name, from, days).await
}

fn check_days(days: u16, range: &RangeInclusive<u16>) -> Result<(), ServiceError> {
    if !range.contains(&days) {
        return Err(ServiceError::Invalid {
            field: "days",
            message: format!(
                "giorni dell'anteprima: da {} a {}",
                range.start(),
                range.end()
            ),
        });
    }
    Ok(())
}

/// Calcolo dell'anteprima, dopo il controllo di `days`.
async fn preview_days(
    tenant: &TenantContext,
    name: &str,
    from: Date,
    days: u16,
) -> Result<Vec<(Date, Vec<TimeRange>)>, ServiceError> {
    let all: HashMap<String, Schedule> = domain::list_schedules(&tenant.db)
        .await
        .map_err(ServiceError::internal)?
        .into_iter()
        .map(|schedule| (schedule.name.clone(), schedule))
        .collect();
    if !all.contains_key(name) {
        return Err(ServiceError::NotFound);
    }
    let zone = tenant_zone(tenant).await?;
    let mut result = Vec::with_capacity(usize::from(days));
    let mut date = from;
    for _ in 0..days {
        result.push((date, day_ranges(name, &all, date, &zone)?));
        date = date.tomorrow().map_err(ServiceError::internal)?;
    }
    Ok(result)
}

/// Fuso del tenant; uno non valido (documento modificato a mano) vale come
/// nella generazione, con un `warn`: [`DEFAULT_TIMEZONE`].
///
/// [`DEFAULT_TIMEZONE`]: yggdrasil_telephony::settings::DEFAULT_TIMEZONE
async fn tenant_zone(tenant: &TenantContext) -> Result<TimeZone, ServiceError> {
    let settings = get_settings(&tenant.db)
        .await
        .map_err(ServiceError::internal)?;
    match TimeZone::get(&settings.timezone) {
        Ok(zone) => Ok(zone),
        Err(error) => {
            tracing::warn!(
                "tenant {}: fuso orario {} non valido ({error}); anteprima nel fuso {}",
                tenant.slug.as_str(),
                settings.timezone,
                yggdrasil_telephony::settings::DEFAULT_TIMEZONE
            );
            TimeZone::get(yggdrasil_telephony::settings::DEFAULT_TIMEZONE)
                .map_err(ServiceError::internal)
        }
    }
}

/// Fasce del giorno `date` in cui l'orario corrisponde: si valuta ogni
/// minuto realmente trascorso fra l'inizio del giorno e quello del giorno
/// dopo, segnando il minuto dell'ora locale.
fn day_ranges(
    name: &str,
    all: &HashMap<String, Schedule>,
    date: Date,
    zone: &TimeZone,
) -> Result<Vec<TimeRange>, ServiceError> {
    const MINUTES: usize = 24 * 60;
    let mut matching = [false; MINUTES];
    let mut at = date
        .to_zoned(zone.clone())
        .map_err(ServiceError::internal)?;
    let end = date
        .tomorrow()
        .and_then(|next| next.to_zoned(zone.clone()))
        .map_err(ServiceError::internal)?;
    while at < end {
        let minute =
            usize::from(at.hour().unsigned_abs()) * 60 + usize::from(at.minute().unsigned_abs());
        if minute < MINUTES && !matching[minute] && schedule_matches(name, all, at.clone()) {
            matching[minute] = true;
        }
        at = at.checked_add(1.minute()).map_err(ServiceError::internal)?;
    }
    let hhmm = |minute: usize| format!("{:02}:{:02}", minute / 60, minute % 60);
    let mut ranges = Vec::new();
    let mut start = None;
    // Un minuto spento in più chiude l'ultima fascia a `24:00`.
    for (minute, &on) in matching.iter().chain([&false]).enumerate() {
        match (on, start) {
            (true, None) => start = Some(minute),
            (false, Some(first)) => {
                ranges.push(TimeRange {
                    start: hhmm(first),
                    end: hhmm(minute),
                });
                start = None;
            }
            _ => {}
        }
    }
    Ok(ranges)
}
