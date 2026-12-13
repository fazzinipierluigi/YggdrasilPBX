//! Registrazioni e loro impostazioni (`CallRecordings`) nella v1 (Fase 4, pezzo 7b, spec
//! §14). Le rotte stanno in [`ROUTES`], montate da [`super::all_routes`]; ogni rotta ha la
//! guardia [`super::v1_permission`], la sua `PermissionDeclaration` (con `declare!`) e il suo
//! `#[utoipa::path]` in [`Doc`], unito da [`super::openapi`].
//!
//! - L'elenco è a cursore vero, dal più recente (a pari inizio per id), con la ricerca a
//!   cursore del dominio: le registrazioni crescono senza limite e non si paginano in
//!   memoria. Filtri `from`/`to` (RFC 3339, `from` compreso, `to` escluso), `number`,
//!   `extension`, `origin`; un valore non valido è 422 sul campo.
//! - I numeri esterni sono completi solo con `PersonalData: Lettura`.
//! - L'audio si scarica come allegato, con `Range` (206 e 416) dal modulo comune
//!   [`crate::audio_file`]; voce d'audit `recording.download` del servizio con l'attore della
//!   credenziale. La cancellazione scrive `recording.delete`, sempre dal servizio.
//! - Le impostazioni (`/api/v1/settings/recordings`) hanno il `PATCH` e l'anteprima della
//!   conservazione come lettura a parte; `used_bytes` sta qui, non nell'elenco.

use super::error::ErrorBody;
use super::extract::{V1Json, V1Query, V1Tenant};
use super::page::{ListQuery, ListResponse};
use super::users::{double_option, rfc3339};
use super::{ApiError, V1Route, v1_permission};
use crate::services::ServiceError;
use crate::services::config_audit::{self, ConfigAction};
use crate::services::page::Page;
use crate::services::recordings::{
    self as service, RecordingSettings, RecordingView as ServiceRecordingView,
    RecordingsSettingsPatch,
};
use crate::services::voicemail::AudioUse;
use crate::tenant::AppState;
use axum::Json;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::Response;
use axum::routing::{delete, get, patch};
use mongodb::bson::DateTime;
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, OpenApi, ToSchema};
use yggdrasil_acl::{Level, Module};
use yggdrasil_telephony::recording::{RecordingOrigin, RecordingOriginKind, RecordingQuery};

/// Rotte del modulo.
pub const ROUTES: &[V1Route] = &[
    V1Route {
        method: "GET",
        path: "/api/v1/recordings",
        handler: || get(list).route_layer(v1_permission(Module::CallRecordings, Level::Lettura)),
    },
    V1Route {
        method: "GET",
        path: "/api/v1/recordings/{id}",
        handler: || get(get_one).route_layer(v1_permission(Module::CallRecordings, Level::Lettura)),
    },
    V1Route {
        method: "GET",
        path: "/api/v1/recordings/{id}/audio",
        handler: || get(audio).route_layer(v1_permission(Module::CallRecordings, Level::Lettura)),
    },
    V1Route {
        method: "DELETE",
        path: "/api/v1/recordings/{id}",
        handler: || {
            delete(delete_one).route_layer(v1_permission(Module::CallRecordings, Level::Scrittura))
        },
    },
    V1Route {
        method: "GET",
        path: "/api/v1/settings/recordings",
        handler: || {
            get(get_settings).route_layer(v1_permission(Module::CallRecordings, Level::Lettura))
        },
    },
    V1Route {
        method: "PATCH",
        path: "/api/v1/settings/recordings",
        handler: || {
            patch(patch_settings)
                .route_layer(v1_permission(Module::CallRecordings, Level::Scrittura))
        },
    },
    V1Route {
        method: "GET",
        path: "/api/v1/settings/recordings/retention-preview",
        handler: || {
            get(retention_preview)
                .route_layer(v1_permission(Module::CallRecordings, Level::Lettura))
        },
    },
];

declare!(
    CallRecordings,
    Lettura,
    "api_v1.recordings.list",
    "GET /api/v1/recordings"
);
declare!(
    CallRecordings,
    Lettura,
    "api_v1.recordings.read",
    "GET /api/v1/recordings/{id}"
);
declare!(
    CallRecordings,
    Lettura,
    "api_v1.recordings.audio",
    "GET /api/v1/recordings/{id}/audio"
);
declare!(
    CallRecordings,
    Scrittura,
    "api_v1.recordings.delete",
    "DELETE /api/v1/recordings/{id}"
);
declare!(
    CallRecordings,
    Lettura,
    "api_v1.settings.recordings.read",
    "GET /api/v1/settings/recordings"
);
declare!(
    CallRecordings,
    Scrittura,
    "api_v1.settings.recordings.update",
    "PATCH /api/v1/settings/recordings"
);
declare!(
    CallRecordings,
    Lettura,
    "api_v1.settings.recordings.retention_preview",
    "GET /api/v1/settings/recordings/retention-preview"
);

/// Documento OpenAPI del modulo.
#[derive(OpenApi)]
#[openapi(
    paths(
        list,
        get_one,
        audio,
        delete_one,
        get_settings,
        patch_settings,
        retention_preview
    ),
    components(schemas(
        RecordingView,
        RecordingOrigin,
        RecordingsSettings,
        RecordingsSettingsPatchBody,
        RetentionPreview
    ))
)]
pub struct Doc;

// --- Risorse, corpi e query ---

/// Un tratto registrato di una chiamata, senza il percorso del file. I numeri esterni sono
/// completi solo con `PersonalData: Lettura`.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct RecordingView {
    pub id: String,
    /// Chiamata dello storico a cui appartiene.
    pub linkedid: String,
    /// Cosa ha avviato la registrazione.
    pub origin: RecordingOrigin,
    /// Inizio, RFC 3339 in UTC.
    pub started_at: String,
    /// Fine, RFC 3339 in UTC.
    pub ended_at: String,
    pub duration_s: u32,
    pub size_bytes: u64,
    pub caller: String,
    pub called: String,
    /// Interni coinvolti.
    pub extensions: Vec<String>,
    /// Il file non c'è più sul disco: resta nell'elenco finché scade.
    pub missing: bool,
}

impl From<ServiceRecordingView> for RecordingView {
    fn from(view: ServiceRecordingView) -> Self {
        Self {
            id: view.id,
            linkedid: view.linkedid,
            origin: view.origin,
            started_at: rfc3339(DateTime::from_millis(view.started_ms)),
            ended_at: rfc3339(DateTime::from_millis(view.ended_ms)),
            duration_s: view.duration_s,
            size_bytes: view.size_bytes,
            caller: view.caller,
            called: view.called,
            extensions: view.extensions,
            missing: view.missing,
        }
    }
}

/// Impostazioni delle registrazioni del tenant.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct RecordingsSettings {
    /// Giorni di conservazione (1-3650).
    pub retention_days: u16,
    /// Audio dell'avviso dalla libreria; `null`: il bip.
    pub announce_sound: Option<String>,
    /// Spazio occupato da tutte le registrazioni del tenant, in byte.
    pub used_bytes: u64,
}

impl RecordingsSettings {
    fn new(settings: RecordingSettings, used_bytes: u64) -> Self {
        Self {
            retention_days: settings.retention_days,
            announce_sound: settings.announce_sound,
            used_bytes,
        }
    }
}

/// Corpo del `PATCH` delle impostazioni: almeno un campo; assente resta,
/// `announce_sound: null` torna al bip.
#[derive(Debug, Default, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct RecordingsSettingsPatchBody {
    /// Giorni di conservazione (1-3650).
    pub retention_days: Option<u32>,
    #[serde(default, deserialize_with = "double_option")]
    #[schema(value_type = Option<String>)]
    pub announce_sound: Option<Option<String>>,
}

/// Anteprima della conservazione: quante registrazioni cancellerebbe il prossimo giro.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct RetentionPreview {
    pub retention_days: u32,
    /// Registrazioni già scadute con quella conservazione.
    pub expired: u64,
}

/// Query dell'elenco delle registrazioni.
#[derive(Debug, Clone, Default, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct RecordingListQuery {
    /// Voci per pagina: da 1 a 200, predefinito 50.
    pub limit: Option<u32>,
    /// Cursore della pagina precedente (`next_cursor`).
    pub cursor: Option<String>,
    /// Istante RFC 3339 da cui cercare (compreso), sull'inizio.
    pub from: Option<String>,
    /// Istante RFC 3339 fino a cui cercare (escluso), sull'inizio.
    pub to: Option<String>,
    /// Numero cercato: un interno, o con `PersonalData: Lettura` anche un numero esterno.
    pub number: Option<String>,
    /// Interno coinvolto.
    pub extension: Option<String>,
    /// `inbound_route`, `outbound_route`, `queue`, `extension`, `on_demand` o `conference`.
    pub origin: Option<String>,
}

/// Query dell'anteprima della conservazione.
#[derive(Debug, Clone, Default, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct RetentionPreviewQuery {
    /// Giorni di conservazione da provare (1-3650).
    #[param(value_type = u32)]
    pub retention_days: Option<String>,
}

/// Un istante RFC 3339 del filtro, altrimenti 422 sul campo.
fn instant(field: &'static str, value: Option<&str>) -> Result<Option<DateTime>, ApiError> {
    let Some(value) = value else {
        return Ok(None);
    };
    value
        .parse::<jiff::Timestamp>()
        .map(|at| Some(DateTime::from_millis(at.as_millisecond())))
        .map_err(|_| {
            ApiError::invalid_field(
                field,
                format!("Il filtro «{field}» vuole un istante RFC 3339 (per esempio 2026-12-01T00:00:00Z)."),
            )
        })
}

/// Filtro `origin`: un tipo di origine, altrimenti 422 sul campo.
fn origin_filter(value: Option<&str>) -> Result<Option<RecordingOriginKind>, ApiError> {
    let Some(value) = value else {
        return Ok(None);
    };
    serde_json::from_value(serde_json::Value::String(value.to_string()))
        .map(Some)
        .map_err(|_| {
            ApiError::invalid_field(
                "origin",
                "Il filtro «origin» vale «inbound_route», «outbound_route», «queue», «extension», «on_demand» o «conference».",
            )
        })
}

/// Testo facoltativo del filtro: vuoto equivale ad assente.
fn text(value: Option<String>) -> Option<String> {
    value
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

/// `PersonalData: Lettura` del chiamante: numeri esterni completi.
fn numbers_visible(session: &V1Tenant) -> bool {
    session.caller.permits(Module::PersonalData, Level::Lettura)
}

fn recording_not_found(error: ServiceError) -> ApiError {
    match error {
        ServiceError::NotFound => ApiError::new(
            StatusCode::NOT_FOUND,
            "not_found",
            "La registrazione non esiste.",
        ),
        error => error.into(),
    }
}

// --- Handler ---

/// Registrazioni dalla più recente, a cursore.
#[utoipa::path(
    get, path = "/api/v1/recordings", tag = "recordings",
    params(RecordingListQuery),
    responses(
        (status = 200, body = ListResponse<RecordingView>),
        (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 422, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn list(
    State(state): State<AppState>,
    session: V1Tenant,
    V1Query(query): V1Query<RecordingListQuery>,
) -> Result<Json<ListResponse<RecordingView>>, ApiError> {
    let filter = RecordingQuery {
        from: instant("from", query.from.as_deref())?,
        to: instant("to", query.to.as_deref())?,
        number: text(query.number),
        numbers_allowed: false,
        default_country: String::new(),
        extension: text(query.extension),
        origin: origin_filter(query.origin.as_deref())?,
    };
    let page = ListQuery {
        limit: query.limit,
        cursor: query.cursor,
    }
    .to_page_request()?;
    let found = service::search(
        &state,
        &session.ctx,
        filter,
        page,
        numbers_visible(&session),
    )
    .await?;
    Ok(Json(ListResponse::from_page(Page {
        items: found.items.into_iter().map(RecordingView::from).collect(),
        next_after: found.next_after,
    })))
}

/// Una registrazione.
#[utoipa::path(
    get, path = "/api/v1/recordings/{id}", tag = "recordings",
    params(("id" = String, Path, description = "Id della registrazione")),
    responses(
        (status = 200, body = RecordingView),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn get_one(
    State(state): State<AppState>,
    session: V1Tenant,
    Path(id): Path<String>,
) -> Result<Json<RecordingView>, ApiError> {
    let view = service::get(&state, &session.ctx, &id, numbers_visible(&session))
        .await
        .map_err(recording_not_found)?;
    Ok(Json(view.into()))
}

/// Il file WAV della registrazione, come allegato, con `Range` (206; 416 fuori dal file).
/// Voce d'audit `recording.download`; un file sparito dal disco è 404 e la registrazione
/// resta, segnata `missing`.
#[utoipa::path(
    get, path = "/api/v1/recordings/{id}/audio", tag = "recordings",
    params(("id" = String, Path, description = "Id della registrazione")),
    responses(
        (status = 200, description = "File WAV", content_type = "audio/wav", body = Vec<u8>),
        (status = 206, description = "Parte del file WAV", content_type = "audio/wav", body = Vec<u8>),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 416, description = "Intervallo fuori dal file"),
        (status = 429, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn audio(
    State(state): State<AppState>,
    session: V1Tenant,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let file = service::audio(
        &state,
        &session.ctx,
        &id,
        &session.caller.audit_name(),
        AudioUse::Download,
    )
    .await
    .map_err(recording_not_found)?;
    Ok(crate::audio_file::wav_response(
        file.file,
        file.len,
        headers.get(header::RANGE),
        Some(&file.filename),
    )
    .await?)
}

/// Cancella file e metadati (lo storico chiamate resta): 204. Voce d'audit
/// `recording.delete`.
#[utoipa::path(
    delete, path = "/api/v1/recordings/{id}", tag = "recordings",
    params(("id" = String, Path, description = "Id della registrazione")),
    responses(
        (status = 204, description = "Registrazione cancellata"),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn delete_one(
    State(state): State<AppState>,
    session: V1Tenant,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    service::delete(&state, &session.ctx, &id, &session.caller.audit_name())
        .await
        .map_err(recording_not_found)?;
    Ok(StatusCode::NO_CONTENT)
}

/// Impostazioni delle registrazioni e spazio occupato.
#[utoipa::path(
    get, path = "/api/v1/settings/recordings", tag = "recordings",
    responses(
        (status = 200, body = RecordingsSettings),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn get_settings(
    State(state): State<AppState>,
    session: V1Tenant,
) -> Result<Json<RecordingsSettings>, ApiError> {
    let settings = service::settings_get(&state, &session.ctx).await?;
    let used = service::used_bytes(&state, &session.ctx).await?;
    Ok(Json(RecordingsSettings::new(settings, used)))
}

/// Modifica conservazione e audio dell'avviso: solo i campi presenti; rigenera solo se
/// cambia l'audio.
#[utoipa::path(
    patch, path = "/api/v1/settings/recordings", tag = "recordings",
    request_body = RecordingsSettingsPatchBody,
    responses(
        (status = 200, body = RecordingsSettings),
        (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 422, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn patch_settings(
    State(state): State<AppState>,
    session: V1Tenant,
    V1Json(body): V1Json<RecordingsSettingsPatchBody>,
) -> Result<Json<RecordingsSettings>, ApiError> {
    let changes = RecordingsSettingsPatch {
        retention_days: body.retention_days,
        announce_sound: body.announce_sound,
    };
    if changes.is_empty() {
        return Err(ApiError::invalid_field(
            "body",
            "Indica almeno un campo da cambiare.",
        ));
    }
    let fields = changes.changed_fields().join(", ");
    let settings = service::patch_settings(&state, &session.ctx, changes).await?;
    config_audit::record(
        &session.ctx,
        &session.caller.audit_name(),
        ConfigAction::SettingsRecordings,
        &fields,
    )
    .await;
    let used = service::used_bytes(&state, &session.ctx).await?;
    Ok(Json(RecordingsSettings::new(settings, used)))
}

/// Quante registrazioni cancellerebbe il prossimo giro con quella conservazione. Non salva
/// nulla.
#[utoipa::path(
    get, path = "/api/v1/settings/recordings/retention-preview", tag = "recordings",
    params(RetentionPreviewQuery),
    responses(
        (status = 200, body = RetentionPreview),
        (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 422, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn retention_preview(
    State(state): State<AppState>,
    session: V1Tenant,
    V1Query(query): V1Query<RetentionPreviewQuery>,
) -> Result<Json<RetentionPreview>, ApiError> {
    let days = query
        .retention_days
        .as_deref()
        .and_then(|value| value.trim().parse::<u32>().ok())
        .ok_or_else(|| {
            ApiError::invalid_field(
                "retention_days",
                "Indica i giorni di conservazione da provare (1-3650).",
            )
        })?;
    let expired = service::retention_preview(&state, &session.ctx, days).await?;
    Ok(Json(RetentionPreview {
        retention_days: days,
        expired,
    }))
}
