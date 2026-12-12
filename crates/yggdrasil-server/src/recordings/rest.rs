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
//! spostarsi), servito da [`crate::audio_file`]. Un file sparito dal disco dà 404 con un messaggio. Un id di
//! un altro tenant dà 404.

use crate::auth::TenantUser;
use crate::services::ServiceError;
use crate::services::recordings::{self as service, RecordingAudio};
use crate::services::voicemail::AudioUse;
use crate::tenant::{AppState, TenantContext};
use crate::ui_cdr::day_start;
use axum::extract::{Extension, Path, Query, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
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

async fn audio_response(
    state: AppState,
    tenant_ctx: TenantContext,
    user: TenantUser,
    id: String,
    headers: HeaderMap,
    usage: AudioUse,
) -> Result<Response, ServiceError> {
    let RecordingAudio {
        file,
        len,
        filename,
    } = service::audio(&state, &tenant_ctx, &id, &user.0, usage).await?;
    let attachment = (usage == AudioUse::Download).then_some(filename.as_str());
    crate::audio_file::wav_response(file, len, headers.get(header::RANGE), attachment).await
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
