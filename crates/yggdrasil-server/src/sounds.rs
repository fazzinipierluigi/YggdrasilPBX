//! Rotte REST della libreria di audio (modulo RBAC `Sounds`: `Elenco` vede e
//! ascolta, `Scrittura` modifica).
//!
//! `POST /{tenant}/sounds` è multipart: `name`, `description` e `phone_code`
//! facoltativi e `file` (WAV o MP3). Senza `file` crea una voce da registrare
//! dal telefono. `PUT …/{name}/file` sostituisce il contenuto. Il corpo oltre
//! il limite è rifiutato con 413 dal `Content-Length` o appena lo supera,
//! senza leggerlo tutto.

use crate::services::ServiceError;
use crate::services::sounds::{self as service, NewSound, SoundChanges, too_large};
use crate::tenant::{AppState, TenantContext};
use axum::extract::multipart::{Field, MultipartError};
use axum::extract::{DefaultBodyLimit, Extension, Form, Multipart, Path, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use serde::Deserialize;
use yggdrasil_acl::{Authorized, Level, Module, PermissionDeclaration, RequiredPermission};
use yggdrasil_telephony::sound_convert::MAX_SOUND_BYTES;

/// Margine del corpo multipart oltre il file: separatori e campi di testo.
const MULTIPART_OVERHEAD: usize = 64 * 1024;
/// Lunghezza massima di un campo di testo del modulo.
const MAX_TEXT_FIELD: usize = 1024;

inventory::submit! {
    PermissionDeclaration { module: Module::Sounds, level: Level::Elenco, operation: "sounds.list", route: "GET /{tenant}/sounds" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Sounds, level: Level::Elenco, operation: "sounds.read", route: "GET /{tenant}/sounds/{name}" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Sounds, level: Level::Elenco, operation: "sounds.file", route: "GET /{tenant}/sounds/{name}/file" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Sounds, level: Level::Scrittura, operation: "sounds.create", route: "POST /{tenant}/sounds" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Sounds, level: Level::Scrittura, operation: "sounds.update", route: "PUT /{tenant}/sounds/{name}" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Sounds, level: Level::Scrittura, operation: "sounds.upload", route: "PUT /{tenant}/sounds/{name}/file" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Sounds, level: Level::Scrittura, operation: "sounds.delete", route: "DELETE /{tenant}/sounds/{name}" }
}

/// Vedi la nota su `NamePath` in `trunks.rs`.
#[derive(Debug, Deserialize)]
struct NamePath {
    name: String,
}

fn multipart_error(error: MultipartError) -> ServiceError {
    if error.status() == StatusCode::PAYLOAD_TOO_LARGE {
        too_large()
    } else {
        ServiceError::Invalid {
            field: "file",
            message: "modulo multipart non valido".to_string(),
        }
    }
}

/// 413 prima di leggere il corpo, se il `Content-Length` dichiara troppo.
fn check_declared_length(headers: &HeaderMap) -> Result<(), ServiceError> {
    let declared = headers
        .get(header::CONTENT_LENGTH)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<usize>().ok());
    match declared {
        Some(length) if length > MAX_SOUND_BYTES + MULTIPART_OVERHEAD => Err(too_large()),
        _ => Ok(()),
    }
}

/// Legge il campo a pezzi e si ferma appena supera `limit`.
async fn read_field(
    field: &mut Field<'_>,
    limit: usize,
    too_long: fn() -> ServiceError,
) -> Result<Vec<u8>, ServiceError> {
    let mut bytes = Vec::new();
    while let Some(chunk) = field.chunk().await.map_err(multipart_error)? {
        if bytes.len() + chunk.len() > limit {
            return Err(too_long());
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

fn text_too_long() -> ServiceError {
    ServiceError::Invalid {
        field: "name",
        message: "campo di testo troppo lungo".to_string(),
    }
}

async fn read_text(field: &mut Field<'_>) -> Result<String, ServiceError> {
    let bytes = read_field(field, MAX_TEXT_FIELD, text_too_long).await?;
    String::from_utf8(bytes).map_err(|_| ServiceError::Invalid {
        field: "name",
        message: "campo di testo non valido".to_string(),
    })
}

#[derive(Default)]
struct UploadForm {
    name: Option<String>,
    description: Option<String>,
    phone_code: Option<String>,
    file: Option<Vec<u8>>,
}

async fn read_form(mut multipart: Multipart) -> Result<UploadForm, ServiceError> {
    let mut form = UploadForm::default();
    while let Some(mut field) = multipart.next_field().await.map_err(multipart_error)? {
        match field.name() {
            Some("name") => form.name = Some(read_text(&mut field).await?),
            Some("description") => form.description = Some(read_text(&mut field).await?),
            Some("phone_code") => form.phone_code = Some(read_text(&mut field).await?),
            Some("file") => {
                form.file = Some(read_field(&mut field, MAX_SOUND_BYTES, too_large).await?);
            }
            _ => {}
        }
    }
    Ok(form)
}

async fn list_handler(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
) -> Result<Response, ServiceError> {
    let sounds = service::list(&state, &tenant_ctx).await?;
    Ok(Json(sounds).into_response())
}

async fn get_handler(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
    Path(NamePath { name }): Path<NamePath>,
) -> Result<Response, ServiceError> {
    let sound = service::get(&state, &tenant_ctx, &name).await?;
    Ok(Json(sound).into_response())
}

async fn file_handler(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
    Path(NamePath { name }): Path<NamePath>,
) -> Result<Response, ServiceError> {
    let bytes = service::file(&state, &tenant_ctx, &name).await?;
    Ok((
        [
            (header::CONTENT_TYPE, "audio/wav"),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        ],
        bytes,
    )
        .into_response())
}

async fn create_handler(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
    headers: HeaderMap,
    multipart: Multipart,
) -> Result<Response, ServiceError> {
    check_declared_length(&headers)?;
    let form = read_form(multipart).await?;
    let name = form.name.ok_or_else(|| ServiceError::Invalid {
        field: "name",
        message: "il nome è obbligatorio".to_string(),
    })?;
    let created = service::create_pending(
        &state,
        &tenant_ctx,
        NewSound {
            name: name.clone(),
            description: form.description,
            phone_code: form.phone_code,
        },
    )
    .await?;
    let Some(file) = form.file else {
        return Ok((StatusCode::CREATED, Json(created)).into_response());
    };
    match service::upload(&state, &tenant_ctx, &name, file).await {
        Ok(sound) => Ok((StatusCode::CREATED, Json(sound)).into_response()),
        Err(error) => {
            // Il file non è valido: la voce appena creata non resta a metà.
            if let Err(cleanup) = service::delete(&state, &tenant_ctx, &name).await {
                tracing::warn!("voce dell'audio {name} non tolta: {cleanup:?}");
            }
            Err(error)
        }
    }
}

async fn upload_handler(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
    Path(NamePath { name }): Path<NamePath>,
    headers: HeaderMap,
    multipart: Multipart,
) -> Result<Response, ServiceError> {
    check_declared_length(&headers)?;
    service::get(&state, &tenant_ctx, &name).await?;
    let form = read_form(multipart).await?;
    let file = form.file.ok_or_else(|| ServiceError::Invalid {
        field: "file",
        message: "manca il file".to_string(),
    })?;
    let sound = service::upload(&state, &tenant_ctx, &name, file).await?;
    Ok(Json(sound).into_response())
}

#[derive(Debug, Deserialize)]
struct UpdateForm {
    description: Option<String>,
    phone_code: Option<String>,
}

async fn update_handler(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
    Path(NamePath { name }): Path<NamePath>,
    Form(form): Form<UpdateForm>,
) -> Result<Response, ServiceError> {
    let changes = SoundChanges {
        description: form.description,
        phone_code: form.phone_code,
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
    Ok(StatusCode::NO_CONTENT.into_response())
}

pub fn router(state: AppState) -> Router {
    let read = Router::new()
        .route("/sounds", get(list_handler))
        .route("/sounds/{name}", get(get_handler))
        .route("/sounds/{name}/file", get(file_handler))
        .route_layer(axum::Extension(RequiredPermission {
            module: Module::Sounds,
            level: Level::Elenco,
        }));
    let write = Router::new()
        .route("/sounds", post(create_handler))
        .route("/sounds/{name}", put(update_handler).delete(delete_handler))
        .route("/sounds/{name}/file", put(upload_handler))
        .route_layer(axum::Extension(RequiredPermission {
            module: Module::Sounds,
            level: Level::Scrittura,
        }))
        .layer(DefaultBodyLimit::max(MAX_SOUND_BYTES + MULTIPART_OVERHEAD));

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
