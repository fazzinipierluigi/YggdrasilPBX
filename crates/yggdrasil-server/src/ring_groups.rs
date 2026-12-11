//! Rotte REST dei ring group (modulo RBAC `RingGroups`: `Elenco` vede, `Scrittura`
//! modifica), in JSON perché destinazioni e membri sono annidati. Ogni
//! scrittura rigenera la configurazione.

use crate::services::ServiceError;
use crate::services::ring_groups::{self as service, RingGroupInput};
use crate::tenant::{AppState, TenantContext};
use axum::extract::{Extension, Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use serde::Deserialize;
use yggdrasil_acl::{Authorized, Level, Module, PermissionDeclaration, RequiredPermission};

inventory::submit! {
    PermissionDeclaration { module: Module::RingGroups, level: Level::Elenco, operation: "ring_groups.list", route: "GET /{tenant}/ring-groups" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::RingGroups, level: Level::Elenco, operation: "ring_groups.read", route: "GET /{tenant}/ring-groups/{name}" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::RingGroups, level: Level::Scrittura, operation: "ring_groups.create", route: "POST /{tenant}/ring-groups" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::RingGroups, level: Level::Scrittura, operation: "ring_groups.update", route: "PUT /{tenant}/ring-groups/{name}" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::RingGroups, level: Level::Scrittura, operation: "ring_groups.delete", route: "DELETE /{tenant}/ring-groups/{name}" }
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
    input: RingGroupInput,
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
    Json(input): Json<RingGroupInput>,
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
        .route("/ring-groups", get(list_handler))
        .route("/ring-groups/{name}", get(get_handler))
        .route_layer(axum::Extension(RequiredPermission {
            module: Module::RingGroups,
            level: Level::Elenco,
        }));
    let write = Router::new()
        .route("/ring-groups", post(create_handler))
        .route(
            "/ring-groups/{name}",
            put(update_handler).delete(delete_handler),
        )
        .route_layer(axum::Extension(RequiredPermission {
            module: Module::RingGroups,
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
