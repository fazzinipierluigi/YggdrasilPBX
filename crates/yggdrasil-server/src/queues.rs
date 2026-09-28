//! Rotte CRUD `Queues`, protette da RBAC (§4.4 kickoff, vedi
//! `crates/yggdrasil-acl`). Simmetrico a `extensions.rs` (Task 10) e
//! `trunks.rs` (Task 11): ogni handler dichiara esplicitamente
//! `(Module, Level)` richiesti tramite `PermissionDeclaration` raccolte via
//! `inventory` e verificate a runtime dall'estrattore
//! [`yggdrasil_acl::Authorized`]. Le mutazioni (create/update/delete)
//! rigenerano la configurazione Asterisk e notificano il reload (vedi
//! `yggdrasil_telephony::config_gen::generate_config` e
//! `AppState::asterisk_reload`).

use crate::tenant::{AppState, TenantContext};
use axum::extract::{Extension, Form, Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use yggdrasil_acl::{Authorized, Level, Module, PermissionDeclaration, RequiredPermission};
use yggdrasil_telephony::queue::{
    QueueStrategy, create_queue, delete_queue, find_queue, list_queues, update_queue,
};

inventory::submit! {
    PermissionDeclaration { module: Module::Queues, level: Level::Elenco, operation: "queues.list", route: "GET /{tenant}/queues" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Queues, level: Level::Lettura, operation: "queues.read", route: "GET /{tenant}/queues/{number}" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Queues, level: Level::Scrittura, operation: "queues.create", route: "POST /{tenant}/queues" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Queues, level: Level::Scrittura, operation: "queues.update", route: "PUT /{tenant}/queues/{number}" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Queues, level: Level::Scrittura, operation: "queues.delete", route: "DELETE /{tenant}/queues/{number}" }
}

fn parse_members(raw: &str) -> Vec<String> {
    raw.split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect()
}

#[derive(Debug, Serialize)]
struct QueueView {
    number: String,
    display_name: String,
    strategy: QueueStrategy,
    members: Vec<String>,
}

impl From<yggdrasil_telephony::queue::Queue> for QueueView {
    fn from(queue: yggdrasil_telephony::queue::Queue) -> Self {
        Self {
            number: queue.number,
            display_name: queue.display_name,
            strategy: queue.strategy,
            members: queue.members,
        }
    }
}

async fn regenerate_and_reload(state: &AppState) -> Result<(), StatusCode> {
    if let Err(error) =
        yggdrasil_telephony::config_gen::generate_config(&state.mongo, &state.asterisk_config_dir)
            .await
    {
        tracing::error!("errore rigenerazione configurazione telefonia: {error}");
        return Err(StatusCode::INTERNAL_SERVER_ERROR);
    }
    state.asterisk_reload.notify_one();
    Ok(())
}

async fn list_handler(
    _auth: Authorized,
    Extension(tenant_ctx): Extension<TenantContext>,
) -> Result<Response, StatusCode> {
    let queues = list_queues(&tenant_ctx.db).await.map_err(|error| {
        tracing::error!("errore interno: {error}");
        StatusCode::INTERNAL_SERVER_ERROR
    })?;
    let views: Vec<QueueView> = queues.into_iter().map(QueueView::from).collect();
    Ok(Json(views).into_response())
}

// Nota: non si può estrarre `Path<String>` qui — la rotta è montata sotto
// `/{tenant}/queues/{number}` (vedi `mount_with_tenant_prefix`), quindi ci
// sono SEMPRE 2 parametri di path catturati (`tenant` e `number`).
// `Path<String>` richiede esattamente 1 parametro e fallisce a runtime con
// 500 ("Wrong number of path arguments"); un piccolo struct con solo il
// campo che serve funziona invece con qualunque numero di parametri extra
// (verificato contro `axum::extract::path::de`, che delega
// `deserialize_struct` a `deserialize_map`, ignorando le chiavi non usate).
#[derive(Debug, Deserialize)]
struct NumberPath {
    number: String,
}

async fn get_handler(
    _auth: Authorized,
    Extension(tenant_ctx): Extension<TenantContext>,
    Path(NumberPath { number }): Path<NumberPath>,
) -> Result<Response, StatusCode> {
    let queue = find_queue(&tenant_ctx.db, &number)
        .await
        .map_err(|error| {
            tracing::error!("errore interno: {error}");
            StatusCode::INTERNAL_SERVER_ERROR
        })?
        .ok_or(StatusCode::NOT_FOUND)?;
    Ok(Json(QueueView::from(queue)).into_response())
}

#[derive(Debug, Deserialize)]
struct QueueForm {
    number: String,
    display_name: String,
    strategy: QueueStrategy,
    members: String,
}

// Vedi nota analoga in `extensions.rs`: `Response` come variante `Err` fa
// scattare `clippy::result_large_err`, soppresso deliberatamente.
#[allow(clippy::result_large_err)]
async fn create_handler(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
    Form(form): Form<QueueForm>,
) -> Result<Response, Response> {
    let queue = match create_queue(
        &tenant_ctx.db,
        &form.number,
        &form.display_name,
        form.strategy,
        parse_members(&form.members),
    )
    .await
    {
        Ok(queue) => queue,
        Err(yggdrasil_telephony::TelephonyError::AlreadyExists) => {
            return Err(StatusCode::CONFLICT.into_response());
        }
        Err(yggdrasil_telephony::TelephonyError::InvalidIdentifier(message)) => {
            return Err((StatusCode::BAD_REQUEST, message).into_response());
        }
        Err(error) => {
            tracing::error!("errore interno: {error}");
            return Err(StatusCode::INTERNAL_SERVER_ERROR.into_response());
        }
    };
    regenerate_and_reload(&state)
        .await
        .map_err(|status| status.into_response())?;
    Ok((StatusCode::CREATED, Json(QueueView::from(queue))).into_response())
}

#[derive(Debug, Deserialize)]
struct UpdateQueueForm {
    display_name: String,
    strategy: QueueStrategy,
    members: String,
}

#[allow(clippy::result_large_err)]
async fn update_handler(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
    Path(NumberPath { number }): Path<NumberPath>,
    Form(form): Form<UpdateQueueForm>,
) -> Result<Response, Response> {
    let updated = match update_queue(
        &tenant_ctx.db,
        &number,
        &form.display_name,
        form.strategy,
        parse_members(&form.members),
    )
    .await
    {
        Ok(updated) => updated,
        Err(yggdrasil_telephony::TelephonyError::InvalidIdentifier(message)) => {
            return Err((StatusCode::BAD_REQUEST, message).into_response());
        }
        Err(error) => {
            tracing::error!("errore interno: {error}");
            return Err(StatusCode::INTERNAL_SERVER_ERROR.into_response());
        }
    };
    if !updated {
        return Err(StatusCode::NOT_FOUND.into_response());
    }
    regenerate_and_reload(&state)
        .await
        .map_err(|status| status.into_response())?;
    Ok(StatusCode::OK.into_response())
}

async fn delete_handler(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
    Path(NumberPath { number }): Path<NumberPath>,
) -> Result<Response, StatusCode> {
    let deleted = delete_queue(&tenant_ctx.db, &number)
        .await
        .map_err(|error| {
            tracing::error!("errore interno: {error}");
            StatusCode::INTERNAL_SERVER_ERROR
        })?;
    if !deleted {
        return Err(StatusCode::NOT_FOUND);
    }
    regenerate_and_reload(&state).await?;
    Ok(StatusCode::OK.into_response())
}

pub fn router(state: AppState) -> Router {
    let list = Router::new()
        .route("/queues", get(list_handler))
        .route_layer(axum::Extension(RequiredPermission {
            module: Module::Queues,
            level: Level::Elenco,
        }));
    let read = Router::new()
        .route("/queues/{number}", get(get_handler))
        .route_layer(axum::Extension(RequiredPermission {
            module: Module::Queues,
            level: Level::Lettura,
        }));
    let write = Router::new()
        .route("/queues", axum::routing::post(create_handler))
        .route(
            "/queues/{number}",
            axum::routing::put(update_handler).delete(delete_handler),
        )
        .route_layer(axum::Extension(RequiredPermission {
            module: Module::Queues,
            level: Level::Scrittura,
        }));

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
