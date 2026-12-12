//! Rotte REST delle caselle vocali, in JSON.
//!
//! Permessi (spec `2026-11-25-phase2-voicemail-conferences-design.md`, §6):
//! - configurazione della casella di un interno
//!   (`/{tenant}/extensions/{number}/voicemail`): modulo `Extensions`,
//!   `Lettura` per vederla e `Scrittura` per salvarla, come la sezione della
//!   pagina dell'interno. Il PIN non esce mai (`pin_set`);
//! - elenco delle caselle e dei messaggi: `Voicemail: Elenco`; il chiamante
//!   è censurato senza `PersonalData: Lettura`;
//! - ascolto (`…/audio`) e download (`…/download`): `Voicemail: Elenco` più
//!   `PersonalData: Lettura`; ogni ascolto e ogni download scrive una voce di
//!   audit con l'utente e la casella;
//! - spostamento fra «nuovi» e «vecchi» e cancellazione: `Voicemail:
//!   Scrittura`.
//!
//! Una riga dell'elenco è `{folder}/{index}/{id}`: se a quell'indice non c'è
//! più quel messaggio la risposta è 409.

use crate::auth::TenantUser;
use crate::services::ServiceError;
use crate::services::voicemail::{self as service, AudioUse, BoxInput, MessageRef};
use crate::tenant::{AppState, TenantContext};
use crate::voicemail::spool::Folder;
use axum::extract::{Extension, Path, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, put};
use axum::{Json, Router};
use serde::Deserialize;
use yggdrasil_acl::{
    Authorized, EffectiveRoles, Elevated, Level, Module, PermissionDeclaration, RequiredPermission,
    check_permission,
};

/// Chiamante completo, ascolto e download: lo stesso permesso del registro
/// chiamate.
const PERSONAL_DATA_LETTURA: RequiredPermission = RequiredPermission {
    module: Module::PersonalData,
    level: Level::Lettura,
};

inventory::submit! {
    PermissionDeclaration { module: Module::Extensions, level: Level::Lettura, operation: "extensions.voicemail.read", route: "GET /{tenant}/extensions/{number}/voicemail" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Extensions, level: Level::Scrittura, operation: "extensions.voicemail.update", route: "PUT /{tenant}/extensions/{number}/voicemail" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Voicemail, level: Level::Elenco, operation: "voicemail_boxes.list", route: "GET /{tenant}/voicemail-boxes" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Voicemail, level: Level::Elenco, operation: "voicemail_boxes.messages", route: "GET /{tenant}/voicemail-boxes/{number}/messages" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Voicemail, level: Level::Elenco, operation: "voicemail_boxes.messages.listen", route: "GET /{tenant}/voicemail-boxes/{number}/messages/{folder}/{index}/{id}/audio" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Voicemail, level: Level::Elenco, operation: "voicemail_boxes.messages.download", route: "GET /{tenant}/voicemail-boxes/{number}/messages/{folder}/{index}/{id}/download" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Voicemail, level: Level::Scrittura, operation: "voicemail_boxes.messages.move", route: "PUT /{tenant}/voicemail-boxes/{number}/messages/{folder}/{index}/{id}/folder" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Voicemail, level: Level::Scrittura, operation: "voicemail_boxes.messages.delete", route: "DELETE /{tenant}/voicemail-boxes/{number}/messages/{folder}/{index}/{id}" }
}

/// Vedi la nota su `NumberPath` in `queues.rs`.
#[derive(Debug, Deserialize)]
struct NumberPath {
    number: String,
}

#[derive(Debug, Deserialize)]
struct MessagePath {
    number: String,
    folder: Folder,
    index: u32,
    id: String,
}

impl MessagePath {
    fn split(self) -> (String, MessageRef) {
        (
            self.number,
            MessageRef {
                folder: self.folder,
                index: self.index,
                id: self.id,
            },
        )
    }
}

/// Corpo dello spostamento: la cartella di destinazione.
#[derive(Debug, Deserialize)]
struct MoveBody {
    folder: Folder,
}

fn personal_data(roles: &EffectiveRoles, elevated: Option<Extension<Elevated>>) -> bool {
    let elevated = elevated.is_some_and(|Extension(Elevated(value))| value);
    check_permission(&roles.0, elevated, PERSONAL_DATA_LETTURA).is_ok()
}

async fn get_box(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
    Path(NumberPath { number }): Path<NumberPath>,
) -> Result<Response, ServiceError> {
    Ok(Json(service::get_box(&state, &tenant_ctx, &number).await?).into_response())
}

async fn put_box(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
    Path(NumberPath { number }): Path<NumberPath>,
    Json(input): Json<BoxInput>,
) -> Result<Response, ServiceError> {
    Ok(Json(service::set_box(&state, &tenant_ctx, &number, input).await?).into_response())
}

async fn list_boxes(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
) -> Result<Response, ServiceError> {
    Ok(Json(service::list_boxes(&state, &tenant_ctx).await?).into_response())
}

async fn list_messages(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
    Extension(roles): Extension<EffectiveRoles>,
    elevated: Option<Extension<Elevated>>,
    Path(NumberPath { number }): Path<NumberPath>,
) -> Result<Response, ServiceError> {
    let visible = personal_data(&roles, elevated);
    Ok(Json(service::messages(&state, &tenant_ctx, &number, visible).await?).into_response())
}

async fn audio_response(
    state: AppState,
    tenant_ctx: TenantContext,
    roles: EffectiveRoles,
    elevated: Option<Extension<Elevated>>,
    user: TenantUser,
    path: MessagePath,
    usage: AudioUse,
) -> Result<Response, ServiceError> {
    if !personal_data(&roles, elevated) {
        return Ok(StatusCode::FORBIDDEN.into_response());
    }
    let (number, message) = path.split();
    let audio = service::audio(&state, &tenant_ctx, &number, message, &user.0, usage).await?;
    let headers = [
        (header::CONTENT_TYPE, audio.content_type.to_string()),
        (header::CACHE_CONTROL, "no-store".to_string()),
    ];
    Ok(match usage {
        AudioUse::Listen => (headers, audio.data).into_response(),
        AudioUse::Download => (
            headers,
            [(
                header::CONTENT_DISPOSITION,
                format!("attachment; filename=\"{}\"", audio.filename),
            )],
            audio.data,
        )
            .into_response(),
    })
}

async fn listen(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
    Extension(roles): Extension<EffectiveRoles>,
    Extension(user): Extension<TenantUser>,
    elevated: Option<Extension<Elevated>>,
    Path(path): Path<MessagePath>,
) -> Result<Response, ServiceError> {
    audio_response(
        state,
        tenant_ctx,
        roles,
        elevated,
        user,
        path,
        AudioUse::Listen,
    )
    .await
}

async fn download(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
    Extension(roles): Extension<EffectiveRoles>,
    Extension(user): Extension<TenantUser>,
    elevated: Option<Extension<Elevated>>,
    Path(path): Path<MessagePath>,
) -> Result<Response, ServiceError> {
    audio_response(
        state,
        tenant_ctx,
        roles,
        elevated,
        user,
        path,
        AudioUse::Download,
    )
    .await
}

async fn move_message(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
    Path(path): Path<MessagePath>,
    Json(body): Json<MoveBody>,
) -> Result<Response, ServiceError> {
    let (number, message) = path.split();
    service::move_message(&state, &tenant_ctx, &number, message, body.folder).await?;
    Ok(StatusCode::OK.into_response())
}

async fn delete_message(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
    Path(path): Path<MessagePath>,
) -> Result<Response, ServiceError> {
    let (number, message) = path.split();
    service::delete_message(&state, &tenant_ctx, &number, message).await?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

fn with_permission(router: Router<AppState>, module: Module, level: Level) -> Router<AppState> {
    router.route_layer(axum::Extension(RequiredPermission { module, level }))
}

const MESSAGE: &str = "/voicemail-boxes/{number}/messages/{folder}/{index}/{id}";

pub fn router(state: AppState) -> Router {
    let box_read = with_permission(
        Router::new().route("/extensions/{number}/voicemail", get(get_box)),
        Module::Extensions,
        Level::Lettura,
    );
    let box_write = with_permission(
        Router::new().route("/extensions/{number}/voicemail", put(put_box)),
        Module::Extensions,
        Level::Scrittura,
    );
    let read = with_permission(
        Router::new()
            .route("/voicemail-boxes", get(list_boxes))
            .route("/voicemail-boxes/{number}/messages", get(list_messages))
            .route(&format!("{MESSAGE}/audio"), get(listen))
            .route(&format!("{MESSAGE}/download"), get(download)),
        Module::Voicemail,
        Level::Elenco,
    );
    let write = with_permission(
        Router::new()
            .route(&format!("{MESSAGE}/folder"), put(move_message))
            .route(MESSAGE, delete(delete_message)),
        Module::Voicemail,
        Level::Scrittura,
    );

    crate::mount_with_tenant_prefix(box_read.merge(box_write).merge(read).merge(write))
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
