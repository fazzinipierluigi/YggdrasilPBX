//! Rotte REST delle sale di conferenza (modulo RBAC `Conferences`: `Elenco`
//! vede, `Scrittura` modifica e comanda), in JSON. I PIN sono solo in
//! scrittura: le letture portano `user_pin_set` e `admin_pin_set`. Ogni
//! scrittura rigenera la configurazione.
//!
//! `GET …/{number}/live` mostra chi è in sala: i numeri esterni sono
//! completi solo con `PersonalData: Lettura`, altrimenti censurati come nel
//! registro chiamate. I comandi (`…/participants/{channel}/mute|unmute|kick`,
//! `…/lock|unlock|end`) agiscono sulle sale vive dell'applicazione ARI;
//! senza applicazione collegata rispondono 503, con un canale che non è in
//! quella sala del tenant 404.

use crate::services::ServiceError;
use crate::services::conferences::{self as service, ParticipantCommand, RoomCommand, RoomInput};
use crate::tenant::{AppState, TenantContext};
use axum::extract::{Extension, Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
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
    PermissionDeclaration { module: Module::Conferences, level: Level::Elenco, operation: "conference_rooms.list", route: "GET /{tenant}/conference-rooms" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Conferences, level: Level::Elenco, operation: "conference_rooms.read", route: "GET /{tenant}/conference-rooms/{number}" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Conferences, level: Level::Elenco, operation: "conference_rooms.live", route: "GET /{tenant}/conference-rooms/{number}/live" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Conferences, level: Level::Scrittura, operation: "conference_rooms.create", route: "POST /{tenant}/conference-rooms" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Conferences, level: Level::Scrittura, operation: "conference_rooms.update", route: "PUT /{tenant}/conference-rooms/{number}" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Conferences, level: Level::Scrittura, operation: "conference_rooms.delete", route: "DELETE /{tenant}/conference-rooms/{number}" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Conferences, level: Level::Scrittura, operation: "conference_rooms.participants.mute", route: "POST /{tenant}/conference-rooms/{number}/participants/{channel}/mute" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Conferences, level: Level::Scrittura, operation: "conference_rooms.participants.unmute", route: "POST /{tenant}/conference-rooms/{number}/participants/{channel}/unmute" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Conferences, level: Level::Scrittura, operation: "conference_rooms.participants.kick", route: "POST /{tenant}/conference-rooms/{number}/participants/{channel}/kick" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Conferences, level: Level::Scrittura, operation: "conference_rooms.lock", route: "POST /{tenant}/conference-rooms/{number}/lock" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Conferences, level: Level::Scrittura, operation: "conference_rooms.unlock", route: "POST /{tenant}/conference-rooms/{number}/unlock" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Conferences, level: Level::Scrittura, operation: "conference_rooms.end", route: "POST /{tenant}/conference-rooms/{number}/end" }
}

/// Vedi la nota su `NumberPath` in `queues.rs`.
#[derive(Debug, Deserialize)]
struct NumberPath {
    number: String,
}

#[derive(Debug, Deserialize)]
struct ParticipantPath {
    number: String,
    channel: String,
    command: ParticipantCommand,
}

#[derive(Debug, Deserialize)]
struct RoomCommandPath {
    number: String,
    command: RoomCommand,
}

/// Corpo della creazione: il numero e i campi.
#[derive(Debug, Deserialize)]
struct CreateBody {
    number: String,
    #[serde(flatten)]
    input: RoomInput,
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
    Path(NumberPath { number }): Path<NumberPath>,
) -> Result<Response, ServiceError> {
    Ok(Json(service::get(&state, &tenant_ctx, &number).await?).into_response())
}

async fn live_handler(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
    Extension(EffectiveRoles(roles)): Extension<EffectiveRoles>,
    elevated: Option<Extension<Elevated>>,
    Path(NumberPath { number }): Path<NumberPath>,
) -> Result<Response, ServiceError> {
    let elevated = elevated.is_some_and(|Extension(Elevated(value))| value);
    let numbers_visible = check_permission(&roles, elevated, PERSONAL_DATA_LETTURA).is_ok();
    Ok(Json(service::live(&state, &tenant_ctx, &number, numbers_visible).await?).into_response())
}

async fn create_handler(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
    Json(body): Json<CreateBody>,
) -> Result<Response, ServiceError> {
    let room = service::create(&state, &tenant_ctx, &body.number, body.input).await?;
    Ok((StatusCode::CREATED, Json(room)).into_response())
}

async fn update_handler(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
    Path(NumberPath { number }): Path<NumberPath>,
    Json(input): Json<RoomInput>,
) -> Result<Response, ServiceError> {
    Ok(Json(service::update(&state, &tenant_ctx, &number, input).await?).into_response())
}

async fn delete_handler(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
    Path(NumberPath { number }): Path<NumberPath>,
) -> Result<Response, ServiceError> {
    service::delete(&state, &tenant_ctx, &number).await?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

async fn participant_handler(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
    Path(path): Path<ParticipantPath>,
) -> Result<Response, ServiceError> {
    service::participant_command(
        &state,
        &tenant_ctx,
        &path.number,
        &path.channel,
        path.command,
    )
    .await?;
    Ok(StatusCode::OK.into_response())
}

async fn room_command_handler(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
    Path(path): Path<RoomCommandPath>,
) -> Result<Response, ServiceError> {
    service::room_command(&state, &tenant_ctx, &path.number, path.command).await?;
    Ok(StatusCode::OK.into_response())
}

pub fn router(state: AppState) -> Router {
    let read = Router::new()
        .route("/conference-rooms", get(list_handler))
        .route("/conference-rooms/{number}", get(get_handler))
        .route("/conference-rooms/{number}/live", get(live_handler))
        .route_layer(axum::Extension(RequiredPermission {
            module: Module::Conferences,
            level: Level::Elenco,
        }));
    let write = Router::new()
        .route("/conference-rooms", post(create_handler))
        .route(
            "/conference-rooms/{number}",
            axum::routing::put(update_handler).delete(delete_handler),
        )
        .route(
            "/conference-rooms/{number}/participants/{channel}/{command}",
            post(participant_handler),
        )
        .route(
            "/conference-rooms/{number}/{command}",
            post(room_command_handler),
        )
        .route_layer(axum::Extension(RequiredPermission {
            module: Module::Conferences,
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
