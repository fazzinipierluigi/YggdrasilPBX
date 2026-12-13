//! Orari nella v1 (Fase 4, pezzo 7a, spec §13). Le rotte stanno in
//! [`ROUTES`], montate da [`super::all_routes`]; ogni rotta ha la guardia
//! [`super::v1_permission`], la sua `PermissionDeclaration` (con `declare!`,
//! definita in `api_v1/mod.rs` prima dei moduli) e il suo `#[utoipa::path]`
//! in [`Doc`], unito da [`super::openapi`].
//!
//! Elenchi: `super::page::paginate` per `name`.
//!
//! Gli handler sono sottili: regole, festività italiane, controlli d'uso e
//! di circolarità e anteprima sono del servizio del pannello
//! (`services::schedules`); qui si leggono corpi e query, si scrive l'audit
//! della v1 dopo il servizio (`services::config_audit`) e si dà la risorsa
//! (`ScheduleInfo` del servizio, senza la data d'archivio). L'anteprima
//! della v1 ammette fino a 366 giorni (`V1_PREVIEW_DAYS`), il pannello resta
//! col suo limite.

use super::error::ErrorBody;
use super::extract::{V1Json, V1Query, V1Tenant};
use super::page::{ListQuery, ListResponse, paginate};
use super::users::double_option;
use super::{ApiError, V1Route, v1_permission};
use crate::services::ServiceError;
use crate::services::config_audit::{self, ConfigAction};
use crate::services::schedules::{
    self as service, NewSchedule, ScheduleInfo, SchedulePatch, V1_PREVIEW_DAYS,
};
use crate::tenant::AppState;
use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{delete, get, patch, post};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, OpenApi, ToSchema};
use yggdrasil_acl::{Level, Module};
use yggdrasil_telephony::schedule::{ScheduleRule, TimeRange};

/// Rotte del modulo.
pub const ROUTES: &[V1Route] = &[
    V1Route {
        method: "GET",
        path: "/api/v1/schedules",
        handler: || get(list).route_layer(v1_permission(Module::Routes, Level::Elenco)),
    },
    V1Route {
        method: "POST",
        path: "/api/v1/schedules",
        handler: || post(create).route_layer(v1_permission(Module::Routes, Level::Scrittura)),
    },
    // `italian-holidays` non può essere il nome di un orario (gli
    // identificatori non hanno `-`): la rotta fissa non ne nasconde nessuno.
    V1Route {
        method: "POST",
        path: "/api/v1/schedules/italian-holidays",
        handler: || {
            post(create_italian_holidays)
                .route_layer(v1_permission(Module::Routes, Level::Scrittura))
        },
    },
    V1Route {
        method: "GET",
        path: "/api/v1/schedules/{name}",
        handler: || get(get_one).route_layer(v1_permission(Module::Routes, Level::Elenco)),
    },
    V1Route {
        method: "GET",
        path: "/api/v1/schedules/{name}/preview",
        handler: || get(preview).route_layer(v1_permission(Module::Routes, Level::Elenco)),
    },
    V1Route {
        method: "PATCH",
        path: "/api/v1/schedules/{name}",
        handler: || patch(patch_one).route_layer(v1_permission(Module::Routes, Level::Scrittura)),
    },
    V1Route {
        method: "DELETE",
        path: "/api/v1/schedules/{name}",
        handler: || delete(delete_one).route_layer(v1_permission(Module::Routes, Level::Scrittura)),
    },
];

declare!(
    Routes,
    Elenco,
    "api_v1.schedules.list",
    "GET /api/v1/schedules"
);
declare!(
    Routes,
    Scrittura,
    "api_v1.schedules.create",
    "POST /api/v1/schedules"
);
declare!(
    Routes,
    Scrittura,
    "api_v1.schedules.italian_holidays",
    "POST /api/v1/schedules/italian-holidays"
);
declare!(
    Routes,
    Elenco,
    "api_v1.schedules.read",
    "GET /api/v1/schedules/{name}"
);
declare!(
    Routes,
    Elenco,
    "api_v1.schedules.preview",
    "GET /api/v1/schedules/{name}/preview"
);
declare!(
    Routes,
    Scrittura,
    "api_v1.schedules.update",
    "PATCH /api/v1/schedules/{name}"
);
declare!(
    Routes,
    Scrittura,
    "api_v1.schedules.delete",
    "DELETE /api/v1/schedules/{name}"
);

/// Documento OpenAPI del modulo.
#[derive(OpenApi)]
#[openapi(
    paths(
        list,
        create,
        create_italian_holidays,
        get_one,
        preview,
        patch_one,
        delete_one,
    ),
    components(schemas(
        ScheduleInfo,
        ScheduleRule,
        TimeRange,
        NewScheduleBody,
        ItalianHolidaysBody,
        SchedulePatchBody,
        SchedulePreview,
        SchedulePreviewDay,
    ))
)]
pub struct Doc;

/// Giorni dell'anteprima senza `days`.
const DEFAULT_PREVIEW_DAYS: u16 = 7;

// --- Corpi, query e risposte ---

/// Nuovo orario: il corpo JSON di oggi.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct NewScheduleBody {
    pub name: String,
    /// Facoltativa; vuota equivale ad assente.
    pub description: Option<String>,
    /// Assente: nessuna regola.
    #[serde(default)]
    pub rules: Vec<ScheduleRule>,
}

/// «Crea festività italiane»: il nome dell'orario.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ItalianHolidaysBody {
    pub name: String,
}

/// Corpo del `PATCH`: almeno un campo; assente resta, `null` toglie.
#[derive(Debug, Default, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct SchedulePatchBody {
    /// `null` (o vuota) toglie la descrizione.
    #[serde(default, deserialize_with = "double_option")]
    #[schema(value_type = Option<String>)]
    pub description: Option<Option<String>>,
    /// Sostituisce le regole intere.
    pub rules: Option<Vec<ScheduleRule>>,
}

/// Query dell'elenco degli orari.
#[derive(Debug, Clone, Default, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct ScheduleListQuery {
    /// Voci per pagina: da 1 a 200, predefinito 50.
    pub limit: Option<u32>,
    /// Cursore della pagina precedente (`next_cursor`).
    pub cursor: Option<String>,
    /// Sottostringa del nome o della descrizione, senza distinguere
    /// maiuscole.
    pub q: Option<String>,
}

/// Query dell'anteprima: testo letto qui, un valore sbagliato è 422
/// `validation` sul suo campo.
#[derive(Debug, Clone, Default, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct PreviewQuery {
    /// Primo giorno, `AAAA-MM-GG` (giorno civile nel fuso del tenant);
    /// predefinito oggi.
    pub from: Option<String>,
    /// Giorni, da 1 a 366; predefinito 7.
    pub days: Option<String>,
}

/// Anteprima di un orario: un oggetto, non una collezione a pagine.
#[derive(Debug, Serialize, ToSchema)]
pub struct SchedulePreview {
    pub days: Vec<SchedulePreviewDay>,
}

/// Un giorno dell'anteprima.
#[derive(Debug, Serialize, ToSchema)]
pub struct SchedulePreviewDay {
    /// `AAAA-MM-GG`.
    pub date: String,
    /// Fasce in cui l'orario corrisponde; una che arriva alla mezzanotte
    /// finisce a `24:00`.
    pub times: Vec<TimeRange>,
}

/// `NotFound` del servizio con il messaggio dell'orario.
fn schedule_not_found(error: ServiceError) -> ApiError {
    match error {
        ServiceError::NotFound => {
            ApiError::new(StatusCode::NOT_FOUND, "not_found", "L'orario non esiste.")
        }
        error => error.into(),
    }
}

// --- Handler ---

/// Orari del tenant, per nome.
#[utoipa::path(
    get, path = "/api/v1/schedules", tag = "schedules",
    params(ScheduleListQuery),
    responses(
        (status = 200, body = ListResponse<ScheduleInfo>),
        (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn list(
    State(state): State<AppState>,
    session: V1Tenant,
    V1Query(query): V1Query<ScheduleListQuery>,
) -> Result<Json<ListResponse<ScheduleInfo>>, ApiError> {
    let needle = query.q.as_deref().map(str::to_lowercase);
    let mut items: Vec<ScheduleInfo> = service::list(&state, &session.ctx)
        .await?
        .into_iter()
        .filter(|schedule| {
            needle.as_deref().is_none_or(|needle| {
                schedule.name.to_lowercase().contains(needle)
                    || schedule
                        .description
                        .as_deref()
                        .is_some_and(|text| text.to_lowercase().contains(needle))
            })
        })
        .collect();
    items.sort_by(|a, b| a.name.cmp(&b.name));
    let page = ListQuery {
        limit: query.limit,
        cursor: query.cursor,
    };
    Ok(Json(paginate(items, |item| item.name.clone(), page)?))
}

/// Crea un orario: 201 con l'orario.
#[utoipa::path(
    post, path = "/api/v1/schedules", tag = "schedules",
    request_body = NewScheduleBody,
    responses(
        (status = 201, body = ScheduleInfo),
        (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 409, body = ErrorBody),
        (status = 422, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn create(
    State(state): State<AppState>,
    session: V1Tenant,
    V1Json(body): V1Json<NewScheduleBody>,
) -> Result<(StatusCode, Json<ScheduleInfo>), ApiError> {
    let input = NewSchedule {
        name: body.name,
        description: body.description,
        rules: body.rules,
    };
    let created = service::create(&state, &session.ctx, input).await?;
    record(&session, ConfigAction::ScheduleCreate, &created.name).await;
    Ok((StatusCode::CREATED, Json(created)))
}

/// Crea l'orario `name` con le festività nazionali italiane: 201 con
/// l'orario. Nell'audit è una creazione (`schedule.create`).
#[utoipa::path(
    post, path = "/api/v1/schedules/italian-holidays", tag = "schedules",
    request_body = ItalianHolidaysBody,
    responses(
        (status = 201, body = ScheduleInfo),
        (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 409, body = ErrorBody),
        (status = 422, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn create_italian_holidays(
    State(state): State<AppState>,
    session: V1Tenant,
    V1Json(body): V1Json<ItalianHolidaysBody>,
) -> Result<(StatusCode, Json<ScheduleInfo>), ApiError> {
    let created = service::create_italian_holidays(&state, &session.ctx, &body.name).await?;
    record(&session, ConfigAction::ScheduleCreate, &created.name).await;
    Ok((StatusCode::CREATED, Json(created)))
}

/// Dettaglio dell'orario.
#[utoipa::path(
    get, path = "/api/v1/schedules/{name}", tag = "schedules",
    params(("name" = String, Path, description = "Nome dell'orario")),
    responses(
        (status = 200, body = ScheduleInfo),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn get_one(
    State(state): State<AppState>,
    session: V1Tenant,
    Path(name): Path<String>,
) -> Result<Json<ScheduleInfo>, ApiError> {
    Ok(Json(
        service::get(&state, &session.ctx, &name)
            .await
            .map_err(schedule_not_found)?,
    ))
}

/// Anteprima: per ogni giorno da `from` per `days` giorni, le fasce in cui
/// l'orario corrisponde nell'ora locale del tenant.
#[utoipa::path(
    get, path = "/api/v1/schedules/{name}/preview", tag = "schedules",
    params(("name" = String, Path, description = "Nome dell'orario"), PreviewQuery),
    responses(
        (status = 200, body = SchedulePreview),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 422, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn preview(
    State(state): State<AppState>,
    session: V1Tenant,
    Path(name): Path<String>,
    V1Query(query): V1Query<PreviewQuery>,
) -> Result<Json<SchedulePreview>, ApiError> {
    let days = match query.days.as_deref() {
        None => DEFAULT_PREVIEW_DAYS,
        Some(text) => text.parse::<u16>().map_err(|_| {
            ApiError::invalid_field(
                "days",
                format!(
                    "Giorni dell'anteprima: un numero da {} a {}.",
                    V1_PREVIEW_DAYS.start(),
                    V1_PREVIEW_DAYS.end()
                ),
            )
        })?,
    };
    let from = match query.from.as_deref() {
        None => None,
        Some(text) => Some(text.parse::<jiff::civil::Date>().map_err(|_| {
            ApiError::invalid_field(
                "from",
                format!("Data di inizio non valida: «{text}» (formato AAAA-MM-GG)."),
            )
        })?),
    };
    let preview = service::preview_v1(&state, &session.ctx, &name, from, days)
        .await
        .map_err(schedule_not_found)?;
    Ok(Json(SchedulePreview {
        days: preview
            .into_iter()
            .map(|(date, times)| SchedulePreviewDay {
                date: date.to_string(),
                times,
            })
            .collect(),
    }))
}

/// Modifica l'orario: solo i campi presenti, validati prima di scrivere,
/// una rigenerazione.
#[utoipa::path(
    patch, path = "/api/v1/schedules/{name}", tag = "schedules",
    params(("name" = String, Path, description = "Nome dell'orario")),
    request_body = SchedulePatchBody,
    responses(
        (status = 200, body = ScheduleInfo),
        (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 422, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn patch_one(
    State(state): State<AppState>,
    session: V1Tenant,
    Path(name): Path<String>,
    V1Json(body): V1Json<SchedulePatchBody>,
) -> Result<Json<ScheduleInfo>, ApiError> {
    let changes = SchedulePatch {
        description: body.description,
        rules: body.rules,
    };
    if changes.is_empty() {
        return Err(ApiError::invalid_field(
            "body",
            "Indica almeno un campo da cambiare.",
        ));
    }
    let info = service::patch(&state, &session.ctx, &name, changes)
        .await
        .map_err(schedule_not_found)?;
    record(&session, ConfigAction::ScheduleUpdate, &name).await;
    Ok(Json(info))
}

/// Cancella l'orario; 409 `in_use` con `users` (rotte e altri orari che lo
/// usano, in ordine alfabetico).
#[utoipa::path(
    delete, path = "/api/v1/schedules/{name}", tag = "schedules",
    params(("name" = String, Path, description = "Nome dell'orario")),
    responses(
        (status = 204, description = "Orario cancellato"),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn delete_one(
    State(state): State<AppState>,
    session: V1Tenant,
    Path(name): Path<String>,
) -> Result<StatusCode, ApiError> {
    service::delete(&state, &session.ctx, &name)
        .await
        .map_err(schedule_not_found)?;
    record(&session, ConfigAction::ScheduleDelete, &name).await;
    Ok(StatusCode::NO_CONTENT)
}

async fn record(session: &V1Tenant, action: ConfigAction, subject: &str) {
    config_audit::record(&session.ctx, &session.caller.audit_name(), action, subject).await;
}
