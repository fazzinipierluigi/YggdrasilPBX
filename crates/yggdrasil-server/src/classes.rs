//! Rotte CRUD delle classi di servizio (`/{tenant}/classes-of-service`),
//! nel modulo RBAC `Routes`: si vedono (elenco e dettaglio) con `Elenco`,
//! perché una classe è solo un elenco di nomi di rotte, e si modificano con
//! `Scrittura` (spec `2026-11-01-phase2-extensions-design.md`, decisione 1).
//! Ogni scrittura rigenera la configurazione e notifica il reload.
//!
//! Il form usa `allowed_routes` con i nomi separati da virgole (vuoto:
//! nessuna rotta). Errori: nome o rotta non validi e rotta inesistente →
//! 422 con il messaggio di dominio; nome già usato → 409; classe usata da
//! interni → 409; classe inesistente → 404.

use crate::services::ServiceError;
use crate::services::classes::{self as service, ClassChanges, NewClass};
use crate::tenant::{AppState, TenantContext};
use axum::extract::{Extension, Form, Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use yggdrasil_acl::{Authorized, Level, Module, PermissionDeclaration, RequiredPermission};

inventory::submit! {
    PermissionDeclaration { module: Module::Routes, level: Level::Elenco, operation: "classes_of_service.list", route: "GET /{tenant}/classes-of-service" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Routes, level: Level::Elenco, operation: "classes_of_service.read", route: "GET /{tenant}/classes-of-service/{name}" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Routes, level: Level::Scrittura, operation: "classes_of_service.create", route: "POST /{tenant}/classes-of-service" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Routes, level: Level::Scrittura, operation: "classes_of_service.update", route: "PUT /{tenant}/classes-of-service/{name}" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Routes, level: Level::Scrittura, operation: "classes_of_service.delete", route: "DELETE /{tenant}/classes-of-service/{name}" }
}

/// Vedi la nota su `NamePath` in `trunks.rs`.
#[derive(Debug, Deserialize)]
struct NamePath {
    name: String,
}

/// Nomi separati da virgole; spazi attorno e voci vuote ignorati.
fn route_list(raw: Option<String>) -> Vec<String> {
    raw.unwrap_or_default()
        .split(',')
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(str::to_string)
        .collect()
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
struct CreateForm {
    name: String,
    description: Option<String>,
    allowed_routes: Option<String>,
}

async fn create_handler(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
    Form(form): Form<CreateForm>,
) -> Result<Response, ServiceError> {
    let input = NewClass {
        name: form.name,
        description: form.description,
        allowed_routes: route_list(form.allowed_routes),
    };
    let created = service::create(&state, &tenant_ctx, input).await?;
    Ok((StatusCode::CREATED, Json(created)).into_response())
}

#[derive(Debug, Deserialize)]
struct UpdateForm {
    description: Option<String>,
    allowed_routes: Option<String>,
}

async fn update_handler(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
    Path(NamePath { name }): Path<NamePath>,
    Form(form): Form<UpdateForm>,
) -> Result<Response, ServiceError> {
    let changes = ClassChanges {
        description: form.description,
        allowed_routes: route_list(form.allowed_routes),
    };
    service::update(&state, &tenant_ctx, &name, changes).await?;
    Ok(StatusCode::OK.into_response())
}

async fn delete_handler(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
    Path(NamePath { name }): Path<NamePath>,
) -> Result<Response, ServiceError> {
    service::delete(&state, &tenant_ctx, &name).await?;
    Ok(StatusCode::OK.into_response())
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
            .route("/classes-of-service", get(list_handler))
            .route("/classes-of-service/{name}", get(get_handler)),
        Level::Elenco,
    );
    let write = with_permission(
        Router::new()
            .route("/classes-of-service", post(create_handler))
            .route(
                "/classes-of-service/{name}",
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
