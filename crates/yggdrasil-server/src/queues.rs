//! Rotte CRUD `Queues`, protette da RBAC (§4.4 kickoff, vedi
//! `crates/yggdrasil-acl`). Come erano le rotte REST di interni e trunk,
//! passate alla v1 nel pezzo 7a: ogni handler dichiara esplicitamente
//! `(Module, Level)` richiesti tramite `PermissionDeclaration` raccolte via
//! `inventory` e verificate a runtime dall'estrattore
//! [`yggdrasil_acl::Authorized`]. Le mutazioni (create/update/delete)
//! rigenerano la configurazione Asterisk e notificano il reload (vedi
//! `yggdrasil_telephony::config_gen::generate_config` e
//! `AppState::asterisk_reload`).

use crate::services::ServiceError;
use crate::services::queues::{self as service, NewQueue, QueueChanges};
use crate::tenant::{AppState, TenantContext};
use axum::extract::{Extension, Form, Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use serde::Deserialize;
use yggdrasil_acl::{Authorized, Level, Module, PermissionDeclaration, RequiredPermission};
use yggdrasil_telephony::queue::QueueStrategy;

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

inventory::submit! {
    PermissionDeclaration { module: Module::Queues, level: Level::Scrittura, operation: "queues.settings.update", route: "PUT /{tenant}/queues/{number}/settings" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Queues, level: Level::Elenco, operation: "queues.live", route: "GET /{tenant}/queues/{number}/live" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Queues, level: Level::Scrittura, operation: "queues.agents.login", route: "POST /{tenant}/queues/{number}/agents/{extension}/login" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Queues, level: Level::Scrittura, operation: "queues.agents.logout", route: "POST /{tenant}/queues/{number}/agents/{extension}/logout" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Queues, level: Level::Scrittura, operation: "queues.agents.pause", route: "POST /{tenant}/queues/{number}/agents/{extension}/pause" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Queues, level: Level::Scrittura, operation: "queues.agents.resume", route: "POST /{tenant}/queues/{number}/agents/{extension}/resume" }
}

fn parse_members(raw: &str) -> Vec<String> {
    raw.split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect()
}

// Gli handler sono adattatori sottili su `services::queues`: estraggono il
// form e traducono l'esito; regole, codici e corpi sono dello strato di
// servizio (`ServiceError` implementa `IntoResponse`).

async fn list_handler(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
) -> Result<Response, ServiceError> {
    let queues = service::list_queues(&state, &tenant_ctx).await?;
    Ok(Json(queues).into_response())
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
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
    Path(NumberPath { number }): Path<NumberPath>,
) -> Result<Response, ServiceError> {
    let queue = service::get_queue(&state, &tenant_ctx, &number).await?;
    Ok(Json(queue).into_response())
}

#[derive(Debug, Deserialize)]
struct QueueForm {
    number: String,
    display_name: String,
    strategy: QueueStrategy,
    members: String,
}

async fn create_handler(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
    Form(form): Form<QueueForm>,
) -> Result<Response, ServiceError> {
    let input = NewQueue {
        number: form.number,
        display_name: form.display_name,
        strategy: form.strategy,
        members: parse_members(&form.members),
    };
    let queue = service::create_queue(&state, &tenant_ctx, input).await?;
    Ok((StatusCode::CREATED, Json(queue)).into_response())
}

#[derive(Debug, Deserialize)]
struct UpdateQueueForm {
    display_name: String,
    strategy: QueueStrategy,
    members: String,
}

async fn update_handler(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
    Path(NumberPath { number }): Path<NumberPath>,
    Form(form): Form<UpdateQueueForm>,
) -> Result<Response, ServiceError> {
    let changes = QueueChanges {
        display_name: form.display_name,
        strategy: form.strategy,
        members: parse_members(&form.members),
    };
    service::update_queue(&state, &tenant_ctx, &number, changes).await?;
    Ok(StatusCode::OK.into_response())
}

async fn delete_handler(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
    Path(NumberPath { number }): Path<NumberPath>,
) -> Result<Response, ServiceError> {
    service::delete_queue(&state, &tenant_ctx, &number).await?;
    Ok(StatusCode::OK.into_response())
}

async fn settings_handler(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
    Path(NumberPath { number }): Path<NumberPath>,
    Json(settings): Json<service::QueueSettings>,
) -> Result<Response, ServiceError> {
    service::update_queue_settings(&state, &tenant_ctx, &number, settings).await?;
    Ok(StatusCode::OK.into_response())
}

async fn live_handler(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
    Path(NumberPath { number }): Path<NumberPath>,
) -> Result<Response, ServiceError> {
    let live = service::live(&state, &tenant_ctx, &number).await?;
    Ok(Json(live).into_response())
}

#[derive(Debug, Deserialize)]
struct AgentPath {
    number: String,
    extension: String,
}

async fn login_handler(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
    Path(AgentPath { number, extension }): Path<AgentPath>,
) -> Result<Response, ServiceError> {
    service::agent_login(&state, &tenant_ctx, &number, &extension).await?;
    Ok(StatusCode::OK.into_response())
}

async fn logout_handler(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
    Path(AgentPath { number, extension }): Path<AgentPath>,
) -> Result<Response, ServiceError> {
    service::agent_logout(&state, &tenant_ctx, &number, &extension).await?;
    Ok(StatusCode::OK.into_response())
}

async fn pause_handler(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
    Path(AgentPath { number, extension }): Path<AgentPath>,
) -> Result<Response, ServiceError> {
    service::agent_pause(&state, &tenant_ctx, &number, &extension).await?;
    Ok(StatusCode::OK.into_response())
}

async fn resume_handler(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
    Path(AgentPath { number, extension }): Path<AgentPath>,
) -> Result<Response, ServiceError> {
    service::agent_resume(&state, &tenant_ctx, &number, &extension).await?;
    Ok(StatusCode::OK.into_response())
}

pub fn router(state: AppState) -> Router {
    let list = Router::new()
        .route("/queues", get(list_handler))
        .route("/queues/{number}/live", get(live_handler))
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
        .route(
            "/queues/{number}/settings",
            axum::routing::put(settings_handler),
        )
        .route(
            "/queues/{number}/agents/{extension}/login",
            axum::routing::post(login_handler),
        )
        .route(
            "/queues/{number}/agents/{extension}/logout",
            axum::routing::post(logout_handler),
        )
        .route(
            "/queues/{number}/agents/{extension}/pause",
            axum::routing::post(pause_handler),
        )
        .route(
            "/queues/{number}/agents/{extension}/resume",
            axum::routing::post(resume_handler),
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
