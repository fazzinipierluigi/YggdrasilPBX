//! Backend delle server function delle pagine degli orari
//! (`yggdrasil_ui::server::schedules`): controllo d'accesso sul tenant
//! dell'argomento, poi lo strato di servizio delle API REST
//! ([`crate::services::schedules`]). Gli orari si vedono con
//! `Routes: Elenco` e si gestiscono con `Routes: Scrittura` (spec,
//! decisione 6).
//!
//! Le regole arrivano come JSON nel campo `rules` del modulo e si leggono
//! direttamente nei tipi del dominio: i tipi della UI hanno la stessa forma
//! (lo prova `tests/ui_routing.rs`).

use crate::services::ServiceError;
use crate::services::schedules::{self as service, NewSchedule, ScheduleChanges, ScheduleInfo};
use crate::ui_manage::{Entity, TenantGuard, fail, redirect_to, rejected_field, tenant_guard};
use crate::ui_routes::{ROUTES_ELENCO, ROUTES_SCRITTURA};
use serde::Serialize;
use serde::de::DeserializeOwned;
use yggdrasil_telephony::route::routes_using_schedule;
use yggdrasil_telephony::schedule::{ScheduleRule, schedules_using};
use yggdrasil_ui::server::{
    self as ui, INVALID_SCHEDULE_RULES, ManageError, ManageFuture, PREVIEW_DAYS, PreviewDay,
    ScheduleDetail, ScheduleInput, ScheduleRow,
};

/// Un valore del dominio nel tipo della UI con la stessa forma JSON (e
/// viceversa). Fallisce solo se le forme divergono: un errore interno.
pub fn convert<T: Serialize, U: DeserializeOwned>(value: &T) -> Result<U, ManageError> {
    serde_json::to_value(value)
        .and_then(serde_json::from_value)
        .map_err(|error| {
            tracing::error!("forma JSON diversa fra dominio e UI: {error}");
            ManageError::general(ui::SERVICE_UNAVAILABLE)
        })
}

/// JSON di un campo del modulo nel tipo del dominio; illeggibile, l'errore
/// `message` sul campo `field` (400, come un valore malformato della REST).
pub fn from_form<T: DeserializeOwned>(
    json: &str,
    field: &'static str,
    message: &'static str,
) -> Result<T, ManageError> {
    serde_json::from_str(json).map_err(|_| rejected_field(field, message))
}

fn row(schedule: ScheduleInfo) -> Result<ScheduleRow, ManageError> {
    Ok(ScheduleRow {
        rules: convert(&schedule.rules)?,
        name: schedule.name,
        description: schedule.description,
    })
}

fn rules_from_form(json: &str) -> Result<Vec<ScheduleRule>, ManageError> {
    from_form(json, "rules", INVALID_SCHEDULE_RULES)
}

pub fn schedules_list(tenant: String) -> ManageFuture<Vec<ScheduleRow>> {
    Box::pin(async move {
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = tenant_guard(&tenant, Some(ROUTES_ELENCO)).await?;
        let schedules = service::list(&state, &context)
            .await
            .map_err(|error| fail(error, Entity::Schedule))?;
        schedules.into_iter().map(row).collect()
    })
}

pub fn schedule_get(tenant: String, name: String) -> ManageFuture<Option<ScheduleDetail>> {
    Box::pin(async move {
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = tenant_guard(&tenant, Some(ROUTES_ELENCO)).await?;
        let schedule = match service::get(&state, &context, &name).await {
            Ok(schedule) => schedule,
            Err(ServiceError::NotFound) => return Ok(None),
            Err(error) => return Err(fail(error, Entity::Schedule)),
        };
        // Chi usa l'orario: rotte e orari, dello stesso modulo `Routes`.
        let internal = |error| fail(ServiceError::internal(error), Entity::Schedule);
        let mut used_by = routes_using_schedule(&context.db, &schedule.name)
            .await
            .map_err(internal)?;
        used_by.extend(
            schedules_using(&context.db, &schedule.name)
                .await
                .map_err(internal)?,
        );
        used_by.sort();
        used_by.dedup();
        Ok(Some(ScheduleDetail {
            rules: convert(&schedule.rules)?,
            name: schedule.name,
            description: schedule.description,
            used_by,
        }))
    })
}

pub fn schedule_preview(tenant: String, name: String) -> ManageFuture<Vec<PreviewDay>> {
    Box::pin(async move {
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = tenant_guard(&tenant, Some(ROUTES_ELENCO)).await?;
        let days = service::preview(&state, &context, &name, PREVIEW_DAYS)
            .await
            .map_err(|error| fail(error, Entity::Schedule))?;
        days.into_iter()
            .map(|(date, ranges)| {
                Ok(PreviewDay {
                    date: date.to_string(),
                    weekday: convert(&weekday(date.weekday()))?,
                    ranges: convert(&ranges)?,
                })
            })
            .collect()
    })
}

/// Giorno della settimana con l'abbreviazione salvata dal dominio.
fn weekday(day: jiff::civil::Weekday) -> &'static str {
    match day {
        jiff::civil::Weekday::Monday => "mon",
        jiff::civil::Weekday::Tuesday => "tue",
        jiff::civil::Weekday::Wednesday => "wed",
        jiff::civil::Weekday::Thursday => "thu",
        jiff::civil::Weekday::Friday => "fri",
        jiff::civil::Weekday::Saturday => "sat",
        jiff::civil::Weekday::Sunday => "sun",
    }
}

pub fn schedule_create(tenant: String, input: ScheduleInput) -> ManageFuture<()> {
    Box::pin(async move {
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = tenant_guard(&tenant, Some(ROUTES_SCRITTURA)).await?;
        let rules = rules_from_form(&input.rules)?;
        let created = service::create(
            &state,
            &context,
            NewSchedule {
                name: input.name,
                description: Some(input.description),
                rules,
            },
        )
        .await
        .map_err(|error| fail(error, Entity::Schedule))?;
        // Nome validato dal dominio: sicuro nell'URL.
        redirect_to(&format!(
            "/{}/admin/schedules/{}?creato=1",
            context.slug.as_str(),
            created.name
        ));
        Ok(())
    })
}

pub fn schedule_update(tenant: String, input: ScheduleInput) -> ManageFuture<()> {
    Box::pin(async move {
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = tenant_guard(&tenant, Some(ROUTES_SCRITTURA)).await?;
        let rules = rules_from_form(&input.rules)?;
        service::update(
            &state,
            &context,
            &input.name,
            ScheduleChanges {
                description: Some(input.description),
                rules,
            },
        )
        .await
        .map_err(|error| fail(error, Entity::Schedule))?;
        // L'orario esiste con questo nome (appena modificato).
        redirect_to(&format!(
            "/{}/admin/schedules/{}?salvato=1",
            context.slug.as_str(),
            input.name
        ));
        Ok(())
    })
}

pub fn schedule_delete(tenant: String, name: String) -> ManageFuture<()> {
    Box::pin(async move {
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = tenant_guard(&tenant, Some(ROUTES_SCRITTURA)).await?;
        service::delete(&state, &context, &name)
            .await
            .map_err(|error| fail(error, Entity::Schedule))?;
        redirect_to(&format!(
            "/{}/admin/schedules?eliminato={name}",
            context.slug.as_str()
        ));
        Ok(())
    })
}

pub fn schedule_create_holidays(tenant: String, name: String) -> ManageFuture<()> {
    Box::pin(async move {
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = tenant_guard(&tenant, Some(ROUTES_SCRITTURA)).await?;
        let created = service::create_italian_holidays(&state, &context, name.trim())
            .await
            .map_err(|error| fail(error, Entity::Schedule))?;
        redirect_to(&format!(
            "/{}/admin/schedules/{}?creato=1",
            context.slug.as_str(),
            created.name
        ));
        Ok(())
    })
}
