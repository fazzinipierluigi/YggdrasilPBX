//! Rotte REST degli IVR (modulo RBAC `Ivr`: `Elenco` vede, `Scrittura`
//! modifica), in JSON perché destinazioni e membri sono annidati. Ogni
//! scrittura rigenera la configurazione.

use crate::services::ServiceError;
use crate::services::ivrs::{self as service, IvrInput};
use crate::tenant::{AppState, TenantContext};
use axum::extract::{Extension, Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use serde::Deserialize;
use yggdrasil_acl::{Authorized, Level, Module, PermissionDeclaration, RequiredPermission};

inventory::submit! {
    PermissionDeclaration { module: Module::Ivr, level: Level::Elenco, operation: "ivrs.list", route: "GET /{tenant}/ivrs" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Ivr, level: Level::Elenco, operation: "ivrs.read", route: "GET /{tenant}/ivrs/{name}" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Ivr, level: Level::Scrittura, operation: "ivrs.create", route: "POST /{tenant}/ivrs" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Ivr, level: Level::Scrittura, operation: "ivrs.update", route: "PUT /{tenant}/ivrs/{name}" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Ivr, level: Level::Scrittura, operation: "ivrs.delete", route: "DELETE /{tenant}/ivrs/{name}" }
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
    input: IvrInput,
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
    Json(input): Json<IvrInput>,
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
        .route("/ivrs", get(list_handler))
        .route("/ivrs/{name}", get(get_handler))
        .route_layer(axum::Extension(RequiredPermission {
            module: Module::Ivr,
            level: Level::Elenco,
        }));
    let write = Router::new()
        .route("/ivrs", post(create_handler))
        .route("/ivrs/{name}", put(update_handler).delete(delete_handler))
        .route_layer(axum::Extension(RequiredPermission {
            module: Module::Ivr,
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
