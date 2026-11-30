//! Rotte REST delle registrazioni delle chiamate, in JSON (Fase 2, pezzo 6,
//! Task 7). Spec `2026-11-30-phase2-recordings-design.md`, §5, §6 e §9.
//!
//! Permessi (modulo `CallRecordings`):
//! - `Lettura`: elenco, dettaglio, ascolto (`…/audio`) e download
//!   (`…/download`), conservazione in lettura (`/settings/recordings`);
//! - `Scrittura`: cancellazione e cambio della conservazione.
//!
//! Numeri e nomi esterni nell'elenco seguono il registro chiamate: completi
//! solo con `PersonalData: Lettura`. Ogni ascolto, download e cancellazione
//! scrive una voce di audit con l'utente e l'id, mai un numero. L'audio è un
//! flusso `audio/wav` con `Range` (il lettore del browser lo usa per
//! spostarsi). Un file sparito dal disco dà 404 con un messaggio. Un id di
//! un altro tenant dà 404.

use crate::auth::TenantUser;
use crate::services::ServiceError;
use crate::services::recordings::{self as service, RecordingAudio};
use crate::services::voicemail::AudioUse;
use crate::tenant::{AppState, TenantContext};
use crate::ui_cdr::day_start;
use axum::body::Body;
use axum::extract::{Extension, Path, Query, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use std::io::SeekFrom;
use tokio::io::{AsyncReadExt, AsyncSeekExt};
use tokio_util::io::ReaderStream;
use yggdrasil_acl::{
    Authorized, EffectiveRoles, Elevated, Level, Module, PermissionDeclaration, RequiredPermission,
    check_permission,
};
use yggdrasil_telephony::recording::{RecordingOriginKind, RecordingQuery};

inventory::submit! {
    PermissionDeclaration { module: Module::CallRecordings, level: Level::Lettura, operation: "recordings.list", route: "GET /{tenant}/recordings" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::CallRecordings, level: Level::Lettura, operation: "recordings.read", route: "GET /{tenant}/recordings/{id}" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::CallRecordings, level: Level::Lettura, operation: "recordings.listen", route: "GET /{tenant}/recordings/{id}/audio" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::CallRecordings, level: Level::Lettura, operation: "recordings.download", route: "GET /{tenant}/recordings/{id}/download" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::CallRecordings, level: Level::Scrittura, operation: "recordings.delete", route: "DELETE /{tenant}/recordings/{id}" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::CallRecordings, level: Level::Lettura, operation: "recordings.settings.read", route: "GET /{tenant}/settings/recordings" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::CallRecordings, level: Level::Scrittura, operation: "recordings.settings.update", route: "PUT /{tenant}/settings/recordings" }
}

/// Numeri esterni completi: lo stesso permesso del registro chiamate.
const PERSONAL_DATA_LETTURA: RequiredPermission = RequiredPermission {
    module: Module::PersonalData,
    level: Level::Lettura,
};

const ORIGINS: [RecordingOriginKind; 6] = [
    RecordingOriginKind::InboundRoute,
    RecordingOriginKind::OutboundRoute,
    RecordingOriginKind::Queue,
    RecordingOriginKind::Extension,
    RecordingOriginKind::OnDemand,
    RecordingOriginKind::Conference,
];

fn personal_data(roles: &EffectiveRoles, elevated: Option<Extension<Elevated>>) -> bool {
    let elevated = elevated.is_some_and(|Extension(Elevated(value))| value);
    check_permission(&roles.0, elevated, PERSONAL_DATA_LETTURA).is_ok()
}

fn invalid(field: &'static str, message: &str) -> ServiceError {
    ServiceError::Invalid {
        field,
        message: message.to_string(),
    }
}

#[derive(Debug, Deserialize)]
struct IdPath {
    id: String,
}

/// Parametri dell'elenco; tutti facoltativi. `from` e `to` sono giorni
/// `AAAA-MM-GG` (entrambi compresi); `origin` è un tipo di origine
/// (`inbound_route`, `outbound_route`, `queue`, `extension`, `on_demand`,
/// `conference`); `page` parte da 0.
#[derive(Debug, Default, Deserialize)]
struct ListQuery {
    #[serde(default)]
    from: String,
    #[serde(default)]
    to: String,
    #[serde(default)]
    number: String,
    #[serde(default)]
    extension: String,
    #[serde(default)]
    origin: String,
    #[serde(default)]
    page: u32,
}

impl ListQuery {
    fn into_query(self) -> Result<(RecordingQuery, u32), ServiceError> {
        let from = day_start(&self.from, false)
            .map_err(|()| invalid("from", "data non valida (AAAA-MM-GG)"))?;
        let to = day_start(&self.to, true)
            .map_err(|()| invalid("to", "data non valida (AAAA-MM-GG)"))?;
        let origin = match self.origin.trim() {
            "" => None,
            value => Some(
                ORIGINS
                    .iter()
                    .copied()
                    .find(|kind| kind.as_storage_str() == value)
                    .ok_or_else(|| invalid("origin", "origine non valida"))?,
            ),
        };
        let text = |value: &str| {
            let value = value.trim();
            (!value.is_empty()).then(|| value.to_string())
        };
        Ok((
            RecordingQuery {
                from,
                to,
                number: text(&self.number),
                numbers_allowed: false,
                default_country: String::new(),
                extension: text(&self.extension),
                origin,
            },
            self.page,
        ))
    }
}

async fn list_handler(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
    Extension(roles): Extension<EffectiveRoles>,
    elevated: Option<Extension<Elevated>>,
    Query(query): Query<ListQuery>,
) -> Result<Response, ServiceError> {
    let visible = personal_data(&roles, elevated);
    let (query, page) = query.into_query()?;
    Ok(Json(service::list(&state, &tenant_ctx, query, page, visible).await?).into_response())
}

async fn get_handler(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
    Extension(roles): Extension<EffectiveRoles>,
    elevated: Option<Extension<Elevated>>,
    Path(IdPath { id }): Path<IdPath>,
) -> Result<Response, ServiceError> {
    let visible = personal_data(&roles, elevated);
    Ok(Json(service::get(&state, &tenant_ctx, &id, visible).await?).into_response())
}

/// Intervallo richiesto con `Range`.
#[derive(Debug, PartialEq, Eq)]
enum ByteRange {
    /// Tutto il file (nessun `Range`, o uno che non si capisce).
    Full,
    /// Da `start` a `end`, entrambi compresi.
    Part { start: u64, end: u64 },
    /// Fuori dal file: 416.
    Unsatisfiable,
}

/// Un solo intervallo `bytes=a-b`, `bytes=a-` o `bytes=-n`; più intervalli
/// o un'unità diversa si servono come file intero.
fn parse_range(value: Option<&HeaderValue>, len: u64) -> ByteRange {
    let Some(text) = value.and_then(|value| value.to_str().ok()) else {
        return ByteRange::Full;
    };
    let Some(spec) = text.trim().strip_prefix("bytes=") else {
        return ByteRange::Full;
    };
    if spec.contains(',') || len == 0 {
        return ByteRange::Full;
    }
    let Some((first, last)) = spec.split_once('-') else {
        return ByteRange::Full;
    };
    let (first, last) = (first.trim(), last.trim());
    if first.is_empty() {
        // Gli ultimi `n` byte.
        return match last.parse::<u64>() {
            Ok(0) => ByteRange::Unsatisfiable,
            Ok(count) => ByteRange::Part {
                start: len.saturating_sub(count),
                end: len - 1,
            },
            Err(_) => ByteRange::Full,
        };
    }
    let Ok(start) = first.parse::<u64>() else {
        return ByteRange::Full;
    };
    let end = if last.is_empty() {
        len - 1
    } else {
        match last.parse::<u64>() {
            Ok(end) => end.min(len - 1),
            Err(_) => return ByteRange::Full,
        }
    };
    if start >= len || start > end {
        ByteRange::Unsatisfiable
    } else {
        ByteRange::Part { start, end }
    }
}

async fn audio_response(
    state: AppState,
    tenant_ctx: TenantContext,
    user: TenantUser,
    id: String,
    headers: HeaderMap,
    usage: AudioUse,
) -> Result<Response, ServiceError> {
    let RecordingAudio {
        mut file,
        len,
        filename,
    } = service::audio(&state, &tenant_ctx, &id, &user.0, usage).await?;
    let range = parse_range(headers.get(header::RANGE), len);
    let mut response_headers = HeaderMap::new();
    response_headers.insert(header::CONTENT_TYPE, HeaderValue::from_static("audio/wav"));
    response_headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response_headers.insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
    if usage == AudioUse::Download {
        let disposition = HeaderValue::from_str(&format!("attachment; filename=\"{filename}\""))
            .map_err(ServiceError::internal)?;
        response_headers.insert(header::CONTENT_DISPOSITION, disposition);
    }
    let (status, body, sent) = match range {
        ByteRange::Unsatisfiable => {
            let mut response = StatusCode::RANGE_NOT_SATISFIABLE.into_response();
            if let Ok(value) = HeaderValue::from_str(&format!("bytes */{len}")) {
                response.headers_mut().insert(header::CONTENT_RANGE, value);
            }
            return Ok(response);
        }
        ByteRange::Full => (
            StatusCode::OK,
            Body::from_stream(ReaderStream::new(file)),
            len,
        ),
        ByteRange::Part { start, end } => {
            file.seek(SeekFrom::Start(start))
                .await
                .map_err(ServiceError::internal)?;
            let count = end - start + 1;
            let content_range = HeaderValue::from_str(&format!("bytes {start}-{end}/{len}"))
                .map_err(ServiceError::internal)?;
            response_headers.insert(header::CONTENT_RANGE, content_range);
            (
                StatusCode::PARTIAL_CONTENT,
                Body::from_stream(ReaderStream::new(file.take(count))),
                count,
            )
        }
    };
    response_headers.insert(header::CONTENT_LENGTH, HeaderValue::from(sent));
    Ok((status, response_headers, body).into_response())
}

async fn listen(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
    Extension(user): Extension<TenantUser>,
    headers: HeaderMap,
    Path(IdPath { id }): Path<IdPath>,
) -> Result<Response, ServiceError> {
    audio_response(state, tenant_ctx, user, id, headers, AudioUse::Listen).await
}

async fn download(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
    Extension(user): Extension<TenantUser>,
    headers: HeaderMap,
    Path(IdPath { id }): Path<IdPath>,
) -> Result<Response, ServiceError> {
    audio_response(state, tenant_ctx, user, id, headers, AudioUse::Download).await
}

async fn delete_handler(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
    Extension(user): Extension<TenantUser>,
    Path(IdPath { id }): Path<IdPath>,
) -> Result<Response, ServiceError> {
    service::delete(&state, &tenant_ctx, &id, &user.0).await?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

async fn settings_get(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
) -> Result<Response, ServiceError> {
    Ok(Json(service::settings_get(&state, &tenant_ctx).await?).into_response())
}

/// Corpo del `PUT …/settings/recordings`. `announce_sound`: assente lascia
/// l'audio com'è, vuoto torna al bip. Con `dry_run` non si salva nulla e la
/// risposta porta `preview`: quante registrazioni il giro successivo del
/// lavoro di pulizia cancellerebbe.
#[derive(Debug, Deserialize)]
struct SettingsBody {
    retention_days: u32,
    #[serde(default)]
    announce_sound: Option<String>,
    #[serde(default)]
    dry_run: bool,
}

#[derive(Debug, Serialize)]
struct SettingsAnswer {
    retention_days: u16,
    announce_sound: Option<String>,
    /// Solo con `dry_run`.
    #[serde(skip_serializing_if = "Option::is_none")]
    preview: Option<u64>,
}

async fn settings_put(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
    Json(body): Json<SettingsBody>,
) -> Result<Response, ServiceError> {
    if body.dry_run {
        let preview = service::retention_preview(&state, &tenant_ctx, body.retention_days).await?;
        let current = service::settings_get(&state, &tenant_ctx).await?;
        return Ok(Json(SettingsAnswer {
            retention_days: u16::try_from(body.retention_days).unwrap_or(current.retention_days),
            announce_sound: current.announce_sound,
            preview: Some(preview),
        })
        .into_response());
    }
    let saved = service::update_settings(
        &state,
        &tenant_ctx,
        body.retention_days,
        body.announce_sound,
    )
    .await?;
    Ok(Json(SettingsAnswer {
        retention_days: saved.retention_days,
        announce_sound: saved.announce_sound,
        preview: None,
    })
    .into_response())
}

fn with_permission(router: Router<AppState>, level: Level) -> Router<AppState> {
    router.route_layer(axum::Extension(RequiredPermission {
        module: Module::CallRecordings,
        level,
    }))
}

pub fn router(state: AppState) -> Router {
    let read = with_permission(
        Router::new()
            .route("/recordings", get(list_handler))
            .route("/recordings/{id}", get(get_handler))
            .route("/recordings/{id}/audio", get(listen))
            .route("/recordings/{id}/download", get(download))
            .route("/settings/recordings", get(settings_get)),
        Level::Lettura,
    );
    let write = with_permission(
        Router::new()
            .route("/recordings/{id}", axum::routing::delete(delete_handler))
            .route("/settings/recordings", axum::routing::put(settings_put)),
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

#[cfg(test)]
mod tests {
    use super::*;

    fn range(text: &str, len: u64) -> ByteRange {
        parse_range(Some(&HeaderValue::from_str(text).unwrap()), len)
    }

    #[test]
    fn byte_ranges_follow_the_http_forms() {
        assert_eq!(parse_range(None, 100), ByteRange::Full);
        assert_eq!(
            range("bytes=0-", 100),
            ByteRange::Part { start: 0, end: 99 }
        );
        assert_eq!(
            range("bytes=10-19", 100),
            ByteRange::Part { start: 10, end: 19 }
        );
        assert_eq!(
            range("bytes=90-500", 100),
            ByteRange::Part { start: 90, end: 99 }
        );
        assert_eq!(
            range("bytes=-10", 100),
            ByteRange::Part { start: 90, end: 99 }
        );
        assert_eq!(range("bytes=100-", 100), ByteRange::Unsatisfiable);
        assert_eq!(range("bytes=20-10", 100), ByteRange::Unsatisfiable);
        assert_eq!(range("bytes=0-1,5-6", 100), ByteRange::Full);
        assert_eq!(range("items=0-1", 100), ByteRange::Full);
    }
}
