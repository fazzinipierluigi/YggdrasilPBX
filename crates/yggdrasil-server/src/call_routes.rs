//! Rotte CRUD delle rotte telefoniche (modulo RBAC `Routes`): rotte in
//! uscita (`/{tenant}/outbound-routes`) e in entrata
//! (`/{tenant}/inbound-routes`). Il file non si chiama `routes.rs` per non
//! confondersi con le route HTTP. Stessa struttura di `trunks.rs`: ogni
//! handler ha la sua `PermissionDeclaration` (`Elenco`/`Lettura`/
//! `Scrittura`) e ogni scrittura rigenera la configurazione e notifica il
//! reload. Vedi `docs/superpowers/specs/2026-10-17-phase1-calls-design.md`.
//!
//! Errori: valori non validi e riferimenti mancanti (trunk, interno, coda)
//! → 422 con il messaggio di dominio; nome, priorità o `(trunk, DID)` già
//! usati → 409; rotta inesistente → 404.

use crate::tenant::{AppState, TenantContext};
use crate::trunks::{delete_error_status, regenerate_and_reload};
use axum::extract::{Extension, Form, Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use yggdrasil_acl::{Authorized, Level, Module, PermissionDeclaration, RequiredPermission};
use yggdrasil_telephony::TelephonyError;
use yggdrasil_telephony::route::{
    Destination, DestinationKind, InboundRoute, OutboundRoute, create_inbound_route,
    create_outbound_route, delete_inbound_route, delete_outbound_route, find_inbound_route,
    find_outbound_route, list_inbound_routes, list_outbound_routes, update_inbound_route,
    update_outbound_route,
};

inventory::submit! {
    PermissionDeclaration { module: Module::Routes, level: Level::Elenco, operation: "outbound_routes.list", route: "GET /{tenant}/outbound-routes" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Routes, level: Level::Lettura, operation: "outbound_routes.read", route: "GET /{tenant}/outbound-routes/{name}" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Routes, level: Level::Scrittura, operation: "outbound_routes.create", route: "POST /{tenant}/outbound-routes" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Routes, level: Level::Scrittura, operation: "outbound_routes.update", route: "PUT /{tenant}/outbound-routes/{name}" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Routes, level: Level::Scrittura, operation: "outbound_routes.delete", route: "DELETE /{tenant}/outbound-routes/{name}" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Routes, level: Level::Elenco, operation: "inbound_routes.list", route: "GET /{tenant}/inbound-routes" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Routes, level: Level::Lettura, operation: "inbound_routes.read", route: "GET /{tenant}/inbound-routes/{name}" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Routes, level: Level::Scrittura, operation: "inbound_routes.create", route: "POST /{tenant}/inbound-routes" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Routes, level: Level::Scrittura, operation: "inbound_routes.update", route: "PUT /{tenant}/inbound-routes/{name}" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Routes, level: Level::Scrittura, operation: "inbound_routes.delete", route: "DELETE /{tenant}/inbound-routes/{name}" }
}

#[derive(Debug, Serialize)]
struct OutboundRouteView {
    name: String,
    priority: u32,
    pattern: String,
    strip: u8,
    prepend: String,
    trunk: String,
    caller_id: Option<String>,
}

impl From<OutboundRoute> for OutboundRouteView {
    fn from(route: OutboundRoute) -> Self {
        Self {
            name: route.name,
            priority: route.priority,
            pattern: route.pattern,
            strip: route.strip,
            prepend: route.prepend,
            trunk: route.trunk,
            caller_id: route.caller_id,
        }
    }
}

#[derive(Debug, Serialize)]
struct InboundRouteView {
    name: String,
    trunk: String,
    did: String,
    destination: Destination,
}

impl From<InboundRoute> for InboundRouteView {
    fn from(route: InboundRoute) -> Self {
        Self {
            name: route.name,
            trunk: route.trunk,
            did: route.did,
            destination: route.destination,
        }
    }
}

/// Vedi la nota su `NamePath` in `trunks.rs`: un struct, non `Path<String>`,
/// perché la rotta cattura anche `{tenant}`.
#[derive(Debug, Deserialize)]
struct NamePath {
    name: String,
}

fn internal(error: TelephonyError) -> StatusCode {
    tracing::error!("errore interno: {error}");
    StatusCode::INTERNAL_SERVER_ERROR
}

/// Risposta per un errore di dominio di creazione o modifica di una rotta.
fn write_error_response(error: TelephonyError) -> Response {
    match error {
        TelephonyError::InvalidIdentifier(message)
        | TelephonyError::InvalidValue(message)
        | TelephonyError::NotFound(message) => {
            (StatusCode::UNPROCESSABLE_ENTITY, message).into_response()
        }
        TelephonyError::AlreadyExists => StatusCode::CONFLICT.into_response(),
        TelephonyError::Conflict(message) => (StatusCode::CONFLICT, message).into_response(),
        error => internal(error).into_response(),
    }
}

/// `None` per un CallerID vuoto.
fn non_empty(value: Option<String>) -> Option<String> {
    value.filter(|value| !value.is_empty())
}

// --- Rotte in uscita ---

async fn list_outbound(
    _auth: Authorized,
    Extension(tenant_ctx): Extension<TenantContext>,
) -> Result<Response, StatusCode> {
    let routes = list_outbound_routes(&tenant_ctx.db)
        .await
        .map_err(internal)?;
    let views: Vec<OutboundRouteView> = routes.into_iter().map(Into::into).collect();
    Ok(Json(views).into_response())
}

async fn get_outbound(
    _auth: Authorized,
    Extension(tenant_ctx): Extension<TenantContext>,
    Path(NamePath { name }): Path<NamePath>,
) -> Result<Response, StatusCode> {
    let route = find_outbound_route(&tenant_ctx.db, &name)
        .await
        .map_err(internal)?
        .ok_or(StatusCode::NOT_FOUND)?;
    Ok(Json(OutboundRouteView::from(route)).into_response())
}

#[derive(Debug, Deserialize)]
struct OutboundForm {
    name: String,
    priority: u32,
    pattern: String,
    #[serde(default)]
    strip: u8,
    #[serde(default)]
    prepend: String,
    trunk: String,
    caller_id: Option<String>,
}

#[derive(Debug, Deserialize)]
struct UpdateOutboundForm {
    priority: u32,
    pattern: String,
    #[serde(default)]
    strip: u8,
    #[serde(default)]
    prepend: String,
    trunk: String,
    caller_id: Option<String>,
}

// Vedi la nota su `clippy::result_large_err` in `extensions.rs`.
#[allow(clippy::result_large_err)]
async fn create_outbound(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
    Form(form): Form<OutboundForm>,
) -> Result<Response, Response> {
    let caller_id = non_empty(form.caller_id);
    let route = create_outbound_route(
        &tenant_ctx.db,
        &form.name,
        form.priority,
        &form.pattern,
        form.strip,
        &form.prepend,
        &form.trunk,
        caller_id.as_deref(),
    )
    .await
    .map_err(write_error_response)?;
    regenerate_and_reload(&state)
        .await
        .map_err(IntoResponse::into_response)?;
    Ok((StatusCode::CREATED, Json(OutboundRouteView::from(route))).into_response())
}

// Vedi la nota su `clippy::result_large_err` in `extensions.rs`.
#[allow(clippy::result_large_err)]
async fn update_outbound(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
    Path(NamePath { name }): Path<NamePath>,
    Form(form): Form<UpdateOutboundForm>,
) -> Result<Response, Response> {
    // `update_outbound_route` restituisce `NotFound` anche per il trunk
    // mancante: l'esistenza della rotta si controlla prima, così una rotta
    // inesistente è 404 e un riferimento mancante 422.
    if find_outbound_route(&tenant_ctx.db, &name)
        .await
        .map_err(|error| internal(error).into_response())?
        .is_none()
    {
        return Err(StatusCode::NOT_FOUND.into_response());
    }
    let caller_id = non_empty(form.caller_id);
    let updated = update_outbound_route(
        &tenant_ctx.db,
        &name,
        form.priority,
        &form.pattern,
        form.strip,
        &form.prepend,
        &form.trunk,
        caller_id.as_deref(),
    )
    .await
    .map_err(write_error_response)?;
    if !updated {
        return Err(StatusCode::NOT_FOUND.into_response());
    }
    regenerate_and_reload(&state)
        .await
        .map_err(IntoResponse::into_response)?;
    Ok(StatusCode::OK.into_response())
}

async fn delete_outbound(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
    Path(NamePath { name }): Path<NamePath>,
) -> Result<Response, StatusCode> {
    let deleted = delete_outbound_route(&tenant_ctx.db, &name)
        .await
        .map_err(delete_error_status)?;
    if !deleted {
        return Err(StatusCode::NOT_FOUND);
    }
    regenerate_and_reload(&state).await?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

// --- Rotte in entrata ---

async fn list_inbound(
    _auth: Authorized,
    Extension(tenant_ctx): Extension<TenantContext>,
) -> Result<Response, StatusCode> {
    let routes = list_inbound_routes(&tenant_ctx.db)
        .await
        .map_err(internal)?;
    let views: Vec<InboundRouteView> = routes.into_iter().map(Into::into).collect();
    Ok(Json(views).into_response())
}

async fn get_inbound(
    _auth: Authorized,
    Extension(tenant_ctx): Extension<TenantContext>,
    Path(NamePath { name }): Path<NamePath>,
) -> Result<Response, StatusCode> {
    let route = find_inbound_route(&tenant_ctx.db, &name)
        .await
        .map_err(internal)?
        .ok_or(StatusCode::NOT_FOUND)?;
    Ok(Json(InboundRouteView::from(route)).into_response())
}

/// La destinazione è appiattita nel form (`destination_kind`,
/// `destination_number`): un form urlencoded non ha oggetti annidati.
#[derive(Debug, Deserialize)]
struct InboundForm {
    name: String,
    trunk: String,
    did: String,
    destination_kind: DestinationKind,
    destination_number: String,
}

#[derive(Debug, Deserialize)]
struct UpdateInboundForm {
    trunk: String,
    did: String,
    destination_kind: DestinationKind,
    destination_number: String,
}

// Vedi la nota su `clippy::result_large_err` in `extensions.rs`.
#[allow(clippy::result_large_err)]
async fn create_inbound(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
    Form(form): Form<InboundForm>,
) -> Result<Response, Response> {
    let destination = Destination {
        kind: form.destination_kind,
        number: form.destination_number,
    };
    let route = create_inbound_route(
        &tenant_ctx.db,
        &form.name,
        &form.trunk,
        &form.did,
        &destination,
    )
    .await
    .map_err(write_error_response)?;
    regenerate_and_reload(&state)
        .await
        .map_err(IntoResponse::into_response)?;
    Ok((StatusCode::CREATED, Json(InboundRouteView::from(route))).into_response())
}

// Vedi la nota su `clippy::result_large_err` in `extensions.rs`.
#[allow(clippy::result_large_err)]
async fn update_inbound(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
    Path(NamePath { name }): Path<NamePath>,
    Form(form): Form<UpdateInboundForm>,
) -> Result<Response, Response> {
    // Come per le rotte in uscita: 404 per la rotta, 422 per i riferimenti.
    if find_inbound_route(&tenant_ctx.db, &name)
        .await
        .map_err(|error| internal(error).into_response())?
        .is_none()
    {
        return Err(StatusCode::NOT_FOUND.into_response());
    }
    let destination = Destination {
        kind: form.destination_kind,
        number: form.destination_number,
    };
    let updated = update_inbound_route(&tenant_ctx.db, &name, &form.trunk, &form.did, &destination)
        .await
        .map_err(write_error_response)?;
    if !updated {
        return Err(StatusCode::NOT_FOUND.into_response());
    }
    regenerate_and_reload(&state)
        .await
        .map_err(IntoResponse::into_response)?;
    Ok(StatusCode::OK.into_response())
}

async fn delete_inbound(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
    Path(NamePath { name }): Path<NamePath>,
) -> Result<Response, StatusCode> {
    let deleted = delete_inbound_route(&tenant_ctx.db, &name)
        .await
        .map_err(delete_error_status)?;
    if !deleted {
        return Err(StatusCode::NOT_FOUND);
    }
    regenerate_and_reload(&state).await?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

fn with_permission(router: Router<AppState>, level: Level) -> Router<AppState> {
    router.route_layer(axum::Extension(RequiredPermission {
        module: Module::Routes,
        level,
    }))
}

pub fn router(state: AppState) -> Router {
    let list = with_permission(
        Router::new()
            .route("/outbound-routes", get(list_outbound))
            .route("/inbound-routes", get(list_inbound)),
        Level::Elenco,
    );
    let read = with_permission(
        Router::new()
            .route("/outbound-routes/{name}", get(get_outbound))
            .route("/inbound-routes/{name}", get(get_inbound)),
        Level::Lettura,
    );
    let write = with_permission(
        Router::new()
            .route("/outbound-routes", post(create_outbound))
            .route(
                "/outbound-routes/{name}",
                put(update_outbound).delete(delete_outbound),
            )
            .route("/inbound-routes", post(create_inbound))
            .route(
                "/inbound-routes/{name}",
                put(update_inbound).delete(delete_inbound),
            ),
        Level::Scrittura,
    );

    let routes = list.merge(read).merge(write);
    crate::mount_with_tenant_prefix(routes)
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
