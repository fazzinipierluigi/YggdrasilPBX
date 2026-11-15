//! Rotte degli orari (`/{tenant}/schedules`), nel modulo RBAC `Routes`: si
//! vedono (elenco, dettaglio, anteprima) con `Elenco` e si modificano con
//! `Scrittura` (spec `2026-11-09-phase2-routing-design.md`, decisione 6).
//! Ogni scrittura rigenera la configurazione e notifica il reload.
//!
//! Creazione e modifica ricevono JSON (`name`, `description`, `rules` con i
//! campi di `ScheduleRule`): le regole sono annidate e un form urlencoded
//! non le rappresenta. «Crea festività italiane» riceve un form con `name`.
//! L'anteprima accetta `from` (`AAAA-MM-GG`, predefinito oggi nel fuso del
//! tenant) e `days` (predefinito 7).
//!
//! Errori: nome o regole non validi, orario richiamato inesistente,
//! riferimento circolare → 422 con il messaggio di dominio; nome già usato
//! → 409; orario usato da rotte o da altri orari → 409 con
//! `{"in_use_by": [...]}`; orario inesistente → 404.

use crate::services::ServiceError;
use crate::services::schedules::{self as service, NewSchedule, ScheduleChanges};
use crate::tenant::{AppState, TenantContext};
use axum::extract::{Extension, Form, Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use yggdrasil_acl::{Authorized, Level, Module, PermissionDeclaration, RequiredPermission};
use yggdrasil_telephony::schedule::{ScheduleRule, TimeRange};

inventory::submit! {
    PermissionDeclaration { module: Module::Routes, level: Level::Elenco, operation: "schedules.list", route: "GET /{tenant}/schedules" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Routes, level: Level::Elenco, operation: "schedules.read", route: "GET /{tenant}/schedules/{name}" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Routes, level: Level::Elenco, operation: "schedules.preview", route: "GET /{tenant}/schedules/{name}/preview" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Routes, level: Level::Scrittura, operation: "schedules.create", route: "POST /{tenant}/schedules" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Routes, level: Level::Scrittura, operation: "schedules.create_italian_holidays", route: "POST /{tenant}/schedules/italian-holidays" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Routes, level: Level::Scrittura, operation: "schedules.update", route: "PUT /{tenant}/schedules/{name}" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Routes, level: Level::Scrittura, operation: "schedules.delete", route: "DELETE /{tenant}/schedules/{name}" }
}

/// Giorni dell'anteprima senza `days`.
const DEFAULT_PREVIEW_DAYS: u16 = 7;

/// Vedi la nota su `NamePath` in `trunks.rs`.
#[derive(Debug, Deserialize)]
struct NamePath {
    name: String,
}

async fn list_handler(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
) -> Result<Response, ServiceError> {
    Ok(Json(service::list(&state, &tenant_ctx).await?).into_response())
}

async fn get_handler(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
    Path(NamePath { name }): Path<NamePath>,
) -> Result<Response, ServiceError> {
    Ok(Json(service::get(&state, &tenant_ctx, &name).await?).into_response())
}

#[derive(Debug, Deserialize)]
struct PreviewQuery {
    from: Option<String>,
    days: Option<u16>,
}

/// Un giorno dell'anteprima.
#[derive(Debug, Serialize)]
struct PreviewDay {
    /// `AAAA-MM-GG`.
    date: String,
    times: Vec<TimeRange>,
}

async fn preview_handler(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
    Path(NamePath { name }): Path<NamePath>,
    Query(query): Query<PreviewQuery>,
) -> Result<Response, ServiceError> {
    let days = query.days.unwrap_or(DEFAULT_PREVIEW_DAYS);
    let preview = match query.from {
        Some(from) => {
            let from = from
                .parse::<jiff::civil::Date>()
                .map_err(|_| ServiceError::Invalid {
                    field: "from",
                    message: format!("data di inizio non valida: '{from}' (formato AAAA-MM-GG)"),
                })?;
            service::preview_from(&state, &tenant_ctx, &name, from, days).await?
        }
        None => service::preview(&state, &tenant_ctx, &name, days).await?,
    };
    let days: Vec<PreviewDay> = preview
        .into_iter()
        .map(|(date, times)| PreviewDay {
            date: date.to_string(),
            times,
        })
        .collect();
    Ok(Json(days).into_response())
}

#[derive(Debug, Deserialize)]
struct CreateBody {
    name: String,
    description: Option<String>,
    #[serde(default)]
    rules: Vec<ScheduleRule>,
}

async fn create_handler(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
    Json(body): Json<CreateBody>,
) -> Result<Response, ServiceError> {
    let input = NewSchedule {
        name: body.name,
        description: body.description,
        rules: body.rules,
    };
    let created = service::create(&state, &tenant_ctx, input).await?;
    Ok((StatusCode::CREATED, Json(created)).into_response())
}

#[derive(Debug, Deserialize)]
struct HolidaysForm {
    name: String,
}

async fn create_italian_holidays_handler(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
    Form(form): Form<HolidaysForm>,
) -> Result<Response, ServiceError> {
    let created = service::create_italian_holidays(&state, &tenant_ctx, &form.name).await?;
    Ok((StatusCode::CREATED, Json(created)).into_response())
}

#[derive(Debug, Deserialize)]
struct UpdateBody {
    description: Option<String>,
    #[serde(default)]
    rules: Vec<ScheduleRule>,
}

async fn update_handler(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
    Path(NamePath { name }): Path<NamePath>,
    Json(body): Json<UpdateBody>,
) -> Result<Response, ServiceError> {
    let changes = ScheduleChanges {
        description: body.description,
        rules: body.rules,
    };
    service::update(&state, &tenant_ctx, &name, changes).await?;
    Ok(StatusCode::OK.into_response())
}

/// Corpo del 409 di una cancellazione bloccata.
#[derive(Debug, Serialize)]
struct InUseBody {
    in_use_by: Vec<String>,
}

/// A differenza delle altre entità, il 409 porta gli utilizzatori: un
/// orario si usa da più posti (rotte in entrata e in uscita, altri orari) e
/// chi lo cancella deve sapere quali.
async fn delete_handler(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
    Path(NamePath { name }): Path<NamePath>,
) -> Result<Response, ServiceError> {
    match service::delete(&state, &tenant_ctx, &name).await {
        Ok(()) => Ok(StatusCode::NO_CONTENT.into_response()),
        Err(ServiceError::InUse { by }) => {
            Ok((StatusCode::CONFLICT, Json(InUseBody { in_use_by: by })).into_response())
        }
        Err(error) => Err(error),
    }
}

fn with_permission(router: Router<AppState>, level: Level) -> Router<AppState> {
    router.route_layer(axum::Extension(RequiredPermission {
        module: Module::Routes,
        level,
    }))
}

pub fn router(state: AppState) -> Router {
    let read = with_permission(
        Router::new()
            .route("/schedules", get(list_handler))
            .route("/schedules/{name}", get(get_handler))
            .route("/schedules/{name}/preview", get(preview_handler)),
        Level::Elenco,
    );
    // `italian-holidays` non può essere il nome di un orario (gli
    // identificatori non hanno `-`): la rotta fissa non ne nasconde nessuno.
    let write = with_permission(
        Router::new()
            .route("/schedules", post(create_handler))
            .route(
                "/schedules/italian-holidays",
                post(create_italian_holidays_handler),
            )
            .route(
                "/schedules/{name}",
                axum::routing::put(update_handler).delete(delete_handler),
            ),
        Level::Scrittura,
    );

    crate::mount_with_tenant_prefix(read.merge(write))
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            crate::auth::authenticate_tenant_user,
        ))
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            crate::resolve_tenant,
        ))
        .with_state(state)
}
