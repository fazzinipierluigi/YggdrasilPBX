//! Audio della libreria (`Sounds`) nella v1 (Fase 4, pezzo 7b, spec §7). Le rotte stanno in
//! [`ROUTES`], montate da [`super::all_routes`]; ogni rotta ha la guardia
//! [`super::v1_permission`], la sua `PermissionDeclaration` (con `declare!`) e il suo
//! `#[utoipa::path]` in [`Doc`], unito da [`super::openapi`].
//!
//! La voce nasce in attesa con `POST` (JSON); il file arriva con `PUT …/file` come corpo
//! grezzo `audio/wav` o `audio/mpeg`, niente multipart (spec §6, Ruling 2). Un file che non
//! si decodifica è 422 su `file` con un testo nostro: il testo della libreria va solo nel
//! log (Ruling 14).
//!
//! Gli handler sono sottili: regole e scritture sono di `services::sounds`; qui si leggono
//! i corpi, si scrive l'audit della v1 dopo il servizio (`services::config_audit`) e si dà
//! la risorsa [`SoundView`].

use super::error::ErrorBody;
use super::extract::{V1Json, V1Query, V1Tenant};
use super::page::{ListQuery, ListResponse, paginate};
use super::users::{double_option, rfc3339};
use super::{ApiError, V1Route, v1_permission};
use crate::services::ServiceError;
use crate::services::config_audit::{self, ConfigAction};
use crate::services::sounds::{self as service, NewSound, SoundInfo, SoundPatch, too_large};
use crate::tenant::AppState;
use axum::Json;
use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, FromRequest, Path, Request, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, patch, post, put};
use mongodb::bson::DateTime;
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, OpenApi, ToSchema};
use yggdrasil_acl::{Level, Module};
use yggdrasil_telephony::sound::SoundOrigin;
use yggdrasil_telephony::sound_convert::MAX_SOUND_BYTES;

/// Rotte del modulo.
pub const ROUTES: &[V1Route] = &[
    V1Route {
        method: "GET",
        path: "/api/v1/sounds",
        handler: || get(list).route_layer(v1_permission(Module::Sounds, Level::Elenco)),
    },
    V1Route {
        method: "POST",
        path: "/api/v1/sounds",
        handler: || post(create).route_layer(v1_permission(Module::Sounds, Level::Scrittura)),
    },
    V1Route {
        method: "GET",
        path: "/api/v1/sounds/{name}",
        handler: || get(get_one).route_layer(v1_permission(Module::Sounds, Level::Elenco)),
    },
    V1Route {
        method: "PATCH",
        path: "/api/v1/sounds/{name}",
        handler: || patch(patch_one).route_layer(v1_permission(Module::Sounds, Level::Scrittura)),
    },
    V1Route {
        method: "DELETE",
        path: "/api/v1/sounds/{name}",
        handler: || delete(delete_one).route_layer(v1_permission(Module::Sounds, Level::Scrittura)),
    },
    V1Route {
        method: "GET",
        path: "/api/v1/sounds/{name}/file",
        handler: || get(file).route_layer(v1_permission(Module::Sounds, Level::Elenco)),
    },
    V1Route {
        method: "PUT",
        path: "/api/v1/sounds/{name}/file",
        handler: || {
            put(upload)
                .layer(DefaultBodyLimit::max(MAX_SOUND_BYTES))
                .route_layer(v1_permission(Module::Sounds, Level::Scrittura))
        },
    },
];

declare!(Sounds, Elenco, "api_v1.sounds.list", "GET /api/v1/sounds");
declare!(
    Sounds,
    Scrittura,
    "api_v1.sounds.create",
    "POST /api/v1/sounds"
);
declare!(
    Sounds,
    Elenco,
    "api_v1.sounds.read",
    "GET /api/v1/sounds/{name}"
);
declare!(
    Sounds,
    Scrittura,
    "api_v1.sounds.update",
    "PATCH /api/v1/sounds/{name}"
);
declare!(
    Sounds,
    Scrittura,
    "api_v1.sounds.delete",
    "DELETE /api/v1/sounds/{name}"
);
declare!(
    Sounds,
    Elenco,
    "api_v1.sounds.file",
    "GET /api/v1/sounds/{name}/file"
);
declare!(
    Sounds,
    Scrittura,
    "api_v1.sounds.upload",
    "PUT /api/v1/sounds/{name}/file"
);

/// Documento OpenAPI del modulo.
#[derive(OpenApi)]
#[openapi(
    paths(list, create, get_one, patch_one, delete_one, file, upload),
    components(schemas(SoundView, NewSoundBody, SoundPatchBody))
)]
pub struct Doc;

// --- Risorsa, corpi e query ---

/// Audio della libreria.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct SoundView {
    pub name: String,
    pub description: Option<String>,
    /// Durata del file convertito; 0 per una voce in attesa.
    pub duration_ms: u32,
    pub origin: SoundOrigin,
    /// Codice per registrarlo dal telefono.
    pub phone_code: Option<String>,
    /// Ultima modifica, RFC 3339 in UTC.
    pub updated_at: String,
    /// Chi lo usa (ne blocca la cancellazione).
    pub used_by: Vec<String>,
}

impl From<SoundInfo> for SoundView {
    fn from(info: SoundInfo) -> Self {
        Self {
            name: info.name,
            description: info.description,
            duration_ms: info.duration_ms,
            origin: info.origin,
            phone_code: info.phone_code,
            updated_at: rfc3339(DateTime::from_millis(info.updated_at_ms)),
            used_by: info.used_by,
        }
    }
}

/// Nuova voce, senza file: il file arriva con `PUT /api/v1/sounds/{name}/file`.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct NewSoundBody {
    pub name: String,
    /// Facoltativa; vuota equivale ad assente.
    pub description: Option<String>,
    /// Facoltativo; vuoto equivale ad assente.
    pub phone_code: Option<String>,
}

/// Corpo del `PATCH`: almeno un campo; assente resta, `null` toglie.
#[derive(Debug, Default, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct SoundPatchBody {
    #[serde(default, deserialize_with = "double_option")]
    #[schema(value_type = Option<String>)]
    pub description: Option<Option<String>>,
    #[serde(default, deserialize_with = "double_option")]
    #[schema(value_type = Option<String>)]
    pub phone_code: Option<Option<String>>,
}

/// Query dell'elenco dell'audio.
#[derive(Debug, Clone, Default, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct SoundListQuery {
    /// Voci per pagina: da 1 a 200, predefinito 50.
    pub limit: Option<u32>,
    /// Cursore della pagina precedente (`next_cursor`).
    pub cursor: Option<String>,
    /// Sottostringa del nome o della descrizione, senza distinguere
    /// maiuscole.
    pub q: Option<String>,
    /// `uploaded`, `recorded` o `pending`.
    pub origin: Option<String>,
}

/// Filtro `origin`: un valore di [`SoundOrigin`], altrimenti 422 sul campo.
fn origin_filter(value: Option<&str>) -> Result<Option<SoundOrigin>, ApiError> {
    let Some(value) = value else {
        return Ok(None);
    };
    serde_json::from_value(serde_json::Value::String(value.to_string()))
        .map(Some)
        .map_err(|_| {
            ApiError::invalid_field(
                "origin",
                "Il filtro «origin» vale «uploaded», «recorded» o «pending».",
            )
        })
}

/// `NotFound` del servizio con il messaggio dell'audio.
fn sound_not_found(error: ServiceError) -> ApiError {
    match error {
        ServiceError::NotFound => {
            ApiError::new(StatusCode::NOT_FOUND, "not_found", "L'audio non esiste.")
        }
        error => error.into(),
    }
}

/// Errori del caricamento: come [`sound_not_found`], ma un file che non si
/// decodifica o non si ricampiona dà un testo nostro; quello della libreria
/// va nel log (spec §6, Ruling 14).
fn upload_error(error: ServiceError) -> ApiError {
    match error {
        ServiceError::Invalid {
            field: "file",
            message,
        } if message.starts_with("file audio non leggibile") => {
            tracing::info!("audio caricato dalla v1 non leggibile: {message}");
            ApiError::invalid_field(
                "file",
                "File audio non leggibile: sono ammessi WAV PCM 8/16/24 bit e MP3.",
            )
        }
        ServiceError::Invalid {
            field: "file",
            message,
        } if message.starts_with("ricampionamento non riuscito") => {
            tracing::info!("audio caricato dalla v1 non convertito: {message}");
            ApiError::invalid_field("file", "Il file audio non si può convertire.")
        }
        error => sound_not_found(error),
    }
}

/// `Content-Type` del file: `audio/wav` o `audio/mpeg` (parametri ammessi),
/// altrimenti 422 su `file` (Ruling 13).
fn check_content_type(request: &Request) -> Result<(), ApiError> {
    let media = request
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split(';').next())
        .map(|value| value.trim().to_ascii_lowercase());
    match media.as_deref() {
        Some("audio/wav" | "audio/mpeg") => Ok(()),
        _ => Err(ApiError::invalid_field(
            "file",
            "Il file va mandato con Content-Type audio/wav o audio/mpeg.",
        )),
    }
}

/// `Content-Length` dichiarato oltre il limite: 413 prima di leggere.
fn check_declared_length(request: &Request) -> Result<(), ApiError> {
    let declared = request
        .headers()
        .get(header::CONTENT_LENGTH)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.trim().parse::<u64>().ok());
    match declared {
        Some(length) if length > MAX_SOUND_BYTES as u64 => Err(too_large().into()),
        _ => Ok(()),
    }
}

// --- Handler ---

/// Audio del tenant, per nome.
#[utoipa::path(
    get, path = "/api/v1/sounds", tag = "sounds",
    params(SoundListQuery),
    responses(
        (status = 200, body = ListResponse<SoundView>),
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
    V1Query(query): V1Query<SoundListQuery>,
) -> Result<Json<ListResponse<SoundView>>, ApiError> {
    let origin = origin_filter(query.origin.as_deref())?;
    let needle = query.q.as_deref().map(str::to_lowercase);
    let mut items: Vec<SoundView> = service::list(&state, &session.ctx)
        .await?
        .into_iter()
        .filter(|sound| origin.is_none_or(|origin| sound.origin == origin))
        .filter(|sound| {
            needle.as_deref().is_none_or(|needle| {
                sound.name.to_lowercase().contains(needle)
                    || sound
                        .description
                        .as_deref()
                        .is_some_and(|text| text.to_lowercase().contains(needle))
            })
        })
        .map(SoundView::from)
        .collect();
    items.sort_by(|a, b| a.name.cmp(&b.name));
    let page = ListQuery {
        limit: query.limit,
        cursor: query.cursor,
    };
    Ok(Json(paginate(items, |item| item.name.clone(), page)?))
}

/// Crea una voce in attesa del file: 201 con l'audio.
#[utoipa::path(
    post, path = "/api/v1/sounds", tag = "sounds",
    request_body = NewSoundBody,
    responses(
        (status = 201, body = SoundView),
        (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 409, body = ErrorBody),
        (status = 422, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn create(
    State(state): State<AppState>,
    session: V1Tenant,
    V1Json(body): V1Json<NewSoundBody>,
) -> Result<(StatusCode, Json<SoundView>), ApiError> {
    let input = NewSound {
        name: body.name,
        description: body.description,
        phone_code: body.phone_code,
    };
    let created = service::create_pending(&state, &session.ctx, input).await?;
    config_audit::record(
        &session.ctx,
        &session.caller.audit_name(),
        ConfigAction::SoundCreate,
        &created.name,
    )
    .await;
    Ok((StatusCode::CREATED, Json(created.into())))
}

/// Dettaglio dell'audio.
#[utoipa::path(
    get, path = "/api/v1/sounds/{name}", tag = "sounds",
    params(("name" = String, Path, description = "Nome dell'audio")),
    responses(
        (status = 200, body = SoundView),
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
    Path(name): Path<String>,
) -> Result<Json<SoundView>, ApiError> {
    let info = service::get(&state, &session.ctx, &name)
        .await
        .map_err(sound_not_found)?;
    Ok(Json(info.into()))
}

/// Modifica descrizione e codice telefono: solo i campi presenti, una
/// rigenerazione.
#[utoipa::path(
    patch, path = "/api/v1/sounds/{name}", tag = "sounds",
    params(("name" = String, Path, description = "Nome dell'audio")),
    request_body = SoundPatchBody,
    responses(
        (status = 200, body = SoundView),
        (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody),
        (status = 422, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn patch_one(
    State(state): State<AppState>,
    session: V1Tenant,
    Path(name): Path<String>,
    V1Json(body): V1Json<SoundPatchBody>,
) -> Result<Json<SoundView>, ApiError> {
    let changes = SoundPatch {
        description: body.description,
        phone_code: body.phone_code,
    };
    if changes.is_empty() {
        return Err(ApiError::invalid_field(
            "body",
            "Indica almeno un campo da cambiare.",
        ));
    }
    let info = service::patch(&state, &session.ctx, &name, changes)
        .await
        .map_err(sound_not_found)?;
    config_audit::record(
        &session.ctx,
        &session.caller.audit_name(),
        ConfigAction::SoundUpdate,
        &name,
    )
    .await;
    Ok(Json(info.into()))
}

/// Cancella l'audio e i suoi file; 409 `in_use` con `users` se qualcosa lo
/// usa.
#[utoipa::path(
    delete, path = "/api/v1/sounds/{name}", tag = "sounds",
    params(("name" = String, Path, description = "Nome dell'audio")),
    responses(
        (status = 204, description = "Audio cancellato"),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn delete_one(
    State(state): State<AppState>,
    session: V1Tenant,
    Path(name): Path<String>,
) -> Result<StatusCode, ApiError> {
    service::delete(&state, &session.ctx, &name)
        .await
        .map_err(sound_not_found)?;
    config_audit::record(
        &session.ctx,
        &session.caller.audit_name(),
        ConfigAction::SoundDelete,
        &name,
    )
    .await;
    Ok(StatusCode::NO_CONTENT)
}

/// Il WAV convertito (8 kHz mono); 404 per una voce in attesa o senza file.
/// Nessuna voce d'audit: l'audio della libreria non è un dato personale.
#[utoipa::path(
    get, path = "/api/v1/sounds/{name}/file", tag = "sounds",
    params(("name" = String, Path, description = "Nome dell'audio")),
    responses(
        (status = 200, description = "File WAV", content_type = "audio/wav", body = Vec<u8>),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn file(
    State(state): State<AppState>,
    session: V1Tenant,
    Path(name): Path<String>,
) -> Result<Response, ApiError> {
    let bytes = service::file(&state, &session.ctx, &name)
        .await
        .map_err(sound_not_found)?;
    Ok((
        [
            (header::CONTENT_TYPE, "audio/wav"),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        ],
        bytes,
    )
        .into_response())
}

/// Carica il file dell'audio (corpo grezzo `audio/wav` o `audio/mpeg`, al
/// più 20 MiB), lo converte e sostituisce quello di prima: 200 con l'audio.
/// Un file non valido lascia il file di prima.
#[utoipa::path(
    put, path = "/api/v1/sounds/{name}/file", tag = "sounds",
    params(("name" = String, Path, description = "Nome dell'audio")),
    request_body(content = Vec<u8>, content_type = "audio/wav"),
    responses(
        (status = 200, body = SoundView),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 413, body = ErrorBody),
        (status = 422, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn upload(
    State(state): State<AppState>,
    session: V1Tenant,
    Path(name): Path<String>,
    request: Request,
) -> Result<Json<SoundView>, ApiError> {
    check_declared_length(&request)?;
    check_content_type(&request)?;
    // La voce deve esistere: la crea il `POST`, mai il caricamento.
    service::get(&state, &session.ctx, &name)
        .await
        .map_err(sound_not_found)?;
    let bytes: Bytes = Bytes::from_request(request, &state)
        .await
        .map_err(|rejection| {
            if rejection.status() == StatusCode::PAYLOAD_TOO_LARGE {
                ApiError::from(too_large())
            } else {
                ApiError::invalid_field("file", "Il file non si può leggere.")
            }
        })?;
    let info = service::upload(&state, &session.ctx, &name, bytes.to_vec())
        .await
        .map_err(upload_error)?;
    config_audit::record(
        &session.ctx,
        &session.caller.audit_name(),
        ConfigAction::SoundUpload,
        &name,
    )
    .await;
    Ok(Json(info.into()))
}
