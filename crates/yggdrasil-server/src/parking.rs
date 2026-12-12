//! Rotte REST dei lotti di parcheggio (modulo RBAC `Parking`: `Elenco` vede,
//! `Scrittura` modifica), in JSON perché le uscite sono annidate. Ogni
//! scrittura rigenera la configurazione. `GET .../{name}/live` mostra gli
//! slot occupati: i numeri esterni sono completi solo con
//! `PersonalData: Lettura`, altrimenti censurati come nel registro chiamate.

use crate::services::ServiceError;
use crate::services::parking::{self as service, ParkingLotInput};
use crate::tenant::{AppState, TenantContext};
use axum::extract::{Extension, Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use serde::Deserialize;
use yggdrasil_acl::{
    Authorized, EffectiveRoles, Elevated, Level, Module, PermissionDeclaration, RequiredPermission,
    check_permission,
};

/// Numeri esterni completi: lo stesso permesso del registro chiamate.
const PERSONAL_DATA_LETTURA: RequiredPermission = RequiredPermission {
    module: Module::PersonalData,
    level: Level::Lettura,
};

inventory::submit! {
    PermissionDeclaration { module: Module::Parking, level: Level::Elenco, operation: "parking_lots.list", route: "GET /{tenant}/parking-lots" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Parking, level: Level::Elenco, operation: "parking_lots.read", route: "GET /{tenant}/parking-lots/{name}" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Parking, level: Level::Elenco, operation: "parking_lots.live", route: "GET /{tenant}/parking-lots/{name}/live" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Parking, level: Level::Scrittura, operation: "parking_lots.create", route: "POST /{tenant}/parking-lots" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Parking, level: Level::Scrittura, operation: "parking_lots.update", route: "PUT /{tenant}/parking-lots/{name}" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Parking, level: Level::Scrittura, operation: "parking_lots.delete", route: "DELETE /{tenant}/parking-lots/{name}" }
}

/// Vedi la nota su `NumberPath` in `queues.rs`.
#[derive(Debug, Deserialize)]
struct NamePath {
    name: String,
}

/// Corpo della creazione: il nome e i campi.
#[derive(Debug, Deserialize)]
struct CreateBody {
    name: String,
    #[serde(flatten)]
    input: ParkingLotInput,
}

async fn list_handler(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
) -> Result<Response, ServiceError> {
    let items = service::list(&state, &tenant_ctx).await?;
    Ok(Json(items).into_response())
}

async fn get_handler(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
    Path(NamePath { name }): Path<NamePath>,
) -> Result<Response, ServiceError> {
    let item = service::get(&state, &tenant_ctx, &name).await?;
    Ok(Json(item).into_response())
}

async fn live_handler(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
    Extension(EffectiveRoles(roles)): Extension<EffectiveRoles>,
    elevated: Option<Extension<Elevated>>,
    Path(NamePath { name }): Path<NamePath>,
) -> Result<Response, ServiceError> {
    let elevated = elevated.is_some_and(|Extension(Elevated(value))| value);
    let numbers_visible = check_permission(&roles, elevated, PERSONAL_DATA_LETTURA).is_ok();
    let live = service::live(&state, &tenant_ctx, &name, numbers_visible).await?;
    Ok(Json(live).into_response())
}

async fn create_handler(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
    Json(body): Json<CreateBody>,
) -> Result<Response, ServiceError> {
    let item = service::create(&state, &tenant_ctx, &body.name, body.input).await?;
    Ok((StatusCode::CREATED, Json(item)).into_response())
}

async fn update_handler(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
    Path(NamePath { name }): Path<NamePath>,
    Json(input): Json<ParkingLotInput>,
) -> Result<Response, ServiceError> {
    service::update(&state, &tenant_ctx, &name, input).await?;
    Ok(StatusCode::OK.into_response())
}

async fn delete_handler(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
    Path(NamePath { name }): Path<NamePath>,
) -> Result<Response, ServiceError> {
    service::delete(&state, &tenant_ctx, &name).await?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

pub fn router(state: AppState) -> Router {
    let read = Router::new()
        .route("/parking-lots", get(list_handler))
        .route("/parking-lots/{name}", get(get_handler))
        .route("/parking-lots/{name}/live", get(live_handler))
        .route_layer(axum::Extension(RequiredPermission {
            module: Module::Parking,
            level: Level::Elenco,
        }));
    let write = Router::new()
        .route("/parking-lots", post(create_handler))
        .route(
            "/parking-lots/{name}",
            put(update_handler).delete(delete_handler),
        )
        .route_layer(axum::Extension(RequiredPermission {
            module: Module::Parking,
            level: Level::Scrittura,
        }));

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
