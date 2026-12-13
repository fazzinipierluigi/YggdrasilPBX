//! Impostazioni del provisioning, token, directory per i telefoni e telefoni
//! sconosciuti (`Phones`) nella v1 (Fase 4, pezzo 8a, spec §10-§12). Le rotte
//! stanno in [`ROUTES`], montate da [`super::all_routes`]; ogni rotta ha la
//! guardia [`super::v1_permission`], la sua `PermissionDeclaration` (con
//! `declare!`) e il suo `#[utoipa::path]` in [`Doc`], unito da
//! [`super::openapi`].
//!
//! Gli handler sono sottili: validazione, unione del `PATCH` con il salvato,
//! indice del provisioning e audit sono dei servizi di `services::phones`
//! (l'attore è `V1Caller::audit_name`). Il token negli URL si vede solo con
//! `Phones: Scrittura` (secondo controllo con `V1Caller::permits`); ogni
//! risposta che lo porta ha `Cache-Control: no-store`. Un servizio che
//! fallisce dentro la libreria dà il testo nostro: il dettaglio resta nel log.

use super::error::ErrorBody;
use super::extract::{V1Json, V1Query, V1Tenant};
use super::page::{ListQuery, ListResponse, paginate};
use super::users::double_option;
use super::{ApiError, V1Route, v1_permission};
use crate::services::phones::{
    self as service, DirectoryFormatExample, DirectorySettingsPatch, DirectorySettingsView,
    ProvisioningView, SettingsPatch, UnknownRow,
};
use crate::tenant::AppState;
use axum::Json;
use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, patch, post};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, OpenApi, ToSchema};
use yggdrasil_acl::{Level, Module};
use yggdrasil_telephony::provisioning::{ProvLanguage, Ringtone, TimeFormat, Vendor};

/// Rotte del modulo.
pub const ROUTES: &[V1Route] = &[
    V1Route {
        method: "GET",
        path: "/api/v1/provisioning",
        handler: || get(read).route_layer(v1_permission(Module::Phones, Level::Lettura)),
    },
    V1Route {
        method: "PATCH",
        path: "/api/v1/provisioning",
        handler: || patch(update).route_layer(v1_permission(Module::Phones, Level::Scrittura)),
    },
    V1Route {
        method: "POST",
        path: "/api/v1/provisioning/token",
        handler: || post(rotate).route_layer(v1_permission(Module::Phones, Level::Scrittura)),
    },
    V1Route {
        method: "GET",
        path: "/api/v1/provisioning/directory",
        handler: || get(read_directory).route_layer(v1_permission(Module::Phones, Level::Lettura)),
    },
    V1Route {
        method: "PATCH",
        path: "/api/v1/provisioning/directory",
        handler: || {
            patch(update_directory).route_layer(v1_permission(Module::Phones, Level::Scrittura))
        },
    },
    V1Route {
        method: "GET",
        path: "/api/v1/provisioning/unknown",
        handler: || get(list_unknown).route_layer(v1_permission(Module::Phones, Level::Lettura)),
    },
    V1Route {
        method: "DELETE",
        path: "/api/v1/provisioning/unknown/{mac}",
        handler: || {
            delete(delete_unknown).route_layer(v1_permission(Module::Phones, Level::Scrittura))
        },
    },
];

declare!(
    Phones,
    Lettura,
    "api_v1.provisioning.read",
    "GET /api/v1/provisioning"
);
declare!(
    Phones,
    Scrittura,
    "api_v1.provisioning.update",
    "PATCH /api/v1/provisioning"
);
declare!(
    Phones,
    Scrittura,
    "api_v1.provisioning.token_rotate",
    "POST /api/v1/provisioning/token"
);
declare!(
    Phones,
    Lettura,
    "api_v1.provisioning.directory_read",
    "GET /api/v1/provisioning/directory"
);
declare!(
    Phones,
    Scrittura,
    "api_v1.provisioning.directory_update",
    "PATCH /api/v1/provisioning/directory"
);
declare!(
    Phones,
    Lettura,
    "api_v1.provisioning.unknown_list",
    "GET /api/v1/provisioning/unknown"
);
declare!(
    Phones,
    Scrittura,
    "api_v1.provisioning.unknown_delete",
    "DELETE /api/v1/provisioning/unknown/{mac}"
);

/// Documento OpenAPI del modulo.
#[derive(OpenApi)]
#[openapi(
    paths(
        read,
        update,
        rotate,
        read_directory,
        update_directory,
        list_unknown,
        delete_unknown
    ),
    components(schemas(
        ProvisioningView,
        ProvisioningPatchBody,
        RotateBody,
        DirectorySettingsView,
        DirectoryPatchBody,
        DirectoryFormatExample,
        UnknownRow,
        ProvLanguage,
        Ringtone,
        TimeFormat,
        Vendor,
    ))
)]
pub struct Doc;

// --- Corpi e query ---

/// Corpo del `PATCH` delle impostazioni: almeno un campo; assente resta,
/// `null` torna al livello sopra (`sip_host`: quello della piattaforma;
/// `timezone`: il fuso del tenant). `networks` si sostituisce intera. Il
/// formato dell'ora si cambia o si toglie: `time_format: null` lo toglie (il
/// file non lo scrive).
#[derive(Debug, Default, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ProvisioningPatchBody {
    #[serde(default, deserialize_with = "double_option")]
    #[schema(value_type = Option<String>)]
    pub sip_host: Option<Option<String>>,
    /// Da 15 a 1440 minuti.
    pub resync_min: Option<u32>,
    pub language: Option<ProvLanguage>,
    pub networks: Option<Vec<String>>,
    #[serde(default, deserialize_with = "double_option")]
    #[schema(value_type = Option<String>)]
    pub timezone: Option<Option<String>>,
    #[serde(default, deserialize_with = "double_option")]
    #[schema(value_type = Option<TimeFormat>)]
    pub time_format: Option<Option<TimeFormat>>,
    pub ringtone: Option<Ringtone>,
}

impl From<ProvisioningPatchBody> for SettingsPatch {
    fn from(body: ProvisioningPatchBody) -> Self {
        Self {
            sip_host: body.sip_host,
            resync_min: body.resync_min,
            language: body.language,
            networks: body.networks,
            timezone: body.timezone,
            time_format: body.time_format,
            ringtone: body.ringtone,
        }
    }
}

/// Corpo facoltativo della rotazione: assente o vuoto vale
/// `{"immediate": false}` (il token precedente resta valido per il periodo di
/// grazia).
#[derive(Debug, Default, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct RotateBody {
    /// `true`: il token precedente smette subito di valere.
    pub immediate: Option<bool>,
}

/// Corpo del `PATCH` della directory: almeno un campo; assente resta.
#[derive(Debug, Default, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct DirectoryPatchBody {
    pub enabled: Option<bool>,
    pub extensions: Option<bool>,
    pub shared: Option<bool>,
    pub personal: Option<bool>,
    pub max_entries: Option<u32>,
    pub refresh_min: Option<u32>,
    pub outside_prefix: Option<String>,
}

impl From<DirectoryPatchBody> for DirectorySettingsPatch {
    fn from(body: DirectoryPatchBody) -> Self {
        Self {
            enabled: body.enabled,
            extensions: body.extensions,
            shared: body.shared,
            personal: body.personal,
            max_entries: body.max_entries,
            refresh_min: body.refresh_min,
            outside_prefix: body.outside_prefix,
        }
    }
}

/// Query dell'elenco dei telefoni sconosciuti.
#[derive(Debug, Clone, Default, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct UnknownListQuery {
    /// Voci per pagina: da 1 a 200, predefinito 50.
    pub limit: Option<u32>,
    /// Cursore della pagina precedente (`next_cursor`).
    pub cursor: Option<String>,
    /// Produttore suggerito dal nome del file chiesto.
    pub vendor: Option<String>,
}

// --- Aiuti ---

/// Risposta JSON che porta un token, una sorgente o un'anteprima: mai in
/// cache.
pub(crate) fn no_store<T: Serialize>(value: T) -> Response {
    let mut response = Json(value).into_response();
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

/// Pagina un elenco già nell'ordine di oggi (non lessicale: l'ultimo
/// avvistamento, il catalogo): la chiave del cursore è la posizione. Se fra
/// due pagine si cancella una voce, la pagina dopo può saltarne una: gli
/// elenchi sono piccoli e l'ordine non è lessicale, quindi si accetta.
pub(crate) fn paginate_in_order<T>(
    items: Vec<T>,
    query: ListQuery,
) -> Result<ListResponse<T>, ApiError> {
    let keyed: Vec<(String, T)> = items
        .into_iter()
        .enumerate()
        .map(|(position, item)| (format!("{position:08}"), item))
        .collect();
    let page = paginate(keyed, |(key, _)| key.clone(), query)?;
    Ok(ListResponse {
        items: page.items.into_iter().map(|(_, item)| item).collect(),
        next_cursor: page.next_cursor,
    })
}

/// Corpo della rotazione: assente o fatto di soli spazi vale il predefinito;
/// illeggibile o con un campo sconosciuto è 422 su `immediate` con un testo
/// nostro (quello di serde non esce).
fn rotate_body(body: &Bytes) -> Result<RotateBody, ApiError> {
    if body.iter().all(u8::is_ascii_whitespace) {
        return Ok(RotateBody::default());
    }
    serde_json::from_slice(body).map_err(|error| {
        tracing::debug!("v1: corpo della rotazione non valido: {error}");
        ApiError::invalid_field(
            "immediate",
            "Il corpo non è valido: usa {\"immediate\": true} o {\"immediate\": false}.",
        )
    })
}

fn empty_patch() -> ApiError {
    ApiError::invalid_field("body", "Indica almeno un campo da cambiare.")
}

// --- Handler ---

/// Impostazioni del provisioning del tenant. L'URL porta il token solo con
/// `Phones: Scrittura`; con `Lettura` è mascherato (`url_masked`).
#[utoipa::path(
    get, path = "/api/v1/provisioning", tag = "provisioning",
    responses(
        (status = 200, body = ProvisioningView),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn read(State(state): State<AppState>, session: V1Tenant) -> Result<Response, ApiError> {
    let can_write = session.caller.permits(Module::Phones, Level::Scrittura);
    let view = service::settings(&state, &session.ctx, can_write).await?;
    Ok(no_store(view))
}

/// Modifica le impostazioni: solo i campi presenti, validati tutti prima di
/// scrivere, una voce d'audit. Risponde con la risorsa, token compreso.
#[utoipa::path(
    patch, path = "/api/v1/provisioning", tag = "provisioning",
    request_body = ProvisioningPatchBody,
    responses(
        (status = 200, body = ProvisioningView),
        (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 422, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn update(
    State(state): State<AppState>,
    session: V1Tenant,
    V1Json(body): V1Json<ProvisioningPatchBody>,
) -> Result<Response, ApiError> {
    let changes = SettingsPatch::from(body);
    if changes.is_empty() {
        return Err(empty_patch());
    }
    let actor = session.caller.audit_name();
    let view = service::patch_settings(&state, &session.ctx, &actor, changes).await?;
    Ok(no_store(view))
}

/// Ruota il token. Corpo facoltativo `{"immediate": bool}`: senza, il token
/// precedente vale ancora per il periodo di grazia (`previous_until`).
#[utoipa::path(
    post, path = "/api/v1/provisioning/token", tag = "provisioning",
    request_body(content = Option<RotateBody>, content_type = "application/json"),
    responses(
        (status = 200, body = ProvisioningView),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 409, body = ErrorBody),
        (status = 422, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn rotate(
    State(state): State<AppState>,
    session: V1Tenant,
    body: Bytes,
) -> Result<Response, ApiError> {
    let body = rotate_body(&body)?;
    let actor = session.caller.audit_name();
    let view = service::rotate(
        &state,
        &session.ctx,
        &actor,
        body.immediate.unwrap_or(false),
    )
    .await?;
    Ok(no_store(view))
}

/// Impostazioni della directory per i telefoni. Gli URL d'esempio portano il
/// token solo con `Phones: Scrittura`.
#[utoipa::path(
    get, path = "/api/v1/provisioning/directory", tag = "provisioning",
    responses(
        (status = 200, body = DirectorySettingsView),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn read_directory(
    State(state): State<AppState>,
    session: V1Tenant,
) -> Result<Response, ApiError> {
    let can_write = session.caller.permits(Module::Phones, Level::Scrittura);
    let view = service::directory_settings(&state, &session.ctx, can_write).await?;
    Ok(no_store(view))
}

/// Modifica la directory: solo i campi presenti (oggi il `PUT` riportava
/// gli altri al predefinito), validati tutti prima di scrivere.
#[utoipa::path(
    patch, path = "/api/v1/provisioning/directory", tag = "provisioning",
    request_body = DirectoryPatchBody,
    responses(
        (status = 200, body = DirectorySettingsView),
        (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 422, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn update_directory(
    State(state): State<AppState>,
    session: V1Tenant,
    V1Json(body): V1Json<DirectoryPatchBody>,
) -> Result<Response, ApiError> {
    let changes = DirectorySettingsPatch::from(body);
    if changes.is_empty() {
        return Err(empty_patch());
    }
    let actor = session.caller.audit_name();
    let view = service::patch_directory_settings(&state, &session.ctx, &actor, changes).await?;
    Ok(no_store(view))
}

/// Telefoni che hanno chiesto la configurazione senza essere nell'inventario,
/// dal più recente; filtro `vendor` sul suggerimento.
#[utoipa::path(
    get, path = "/api/v1/provisioning/unknown", tag = "provisioning",
    params(UnknownListQuery),
    responses(
        (status = 200, body = ListResponse<UnknownRow>),
        (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 422, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn list_unknown(
    State(state): State<AppState>,
    session: V1Tenant,
    V1Query(query): V1Query<UnknownListQuery>,
) -> Result<Json<ListResponse<UnknownRow>>, ApiError> {
    let vendor: Option<Vendor> = super::phones::filter("vendor", query.vendor.as_deref())?;
    let items: Vec<UnknownRow> = service::unknown(&state, &session.ctx)
        .await?
        .into_iter()
        .filter(|row| vendor.is_none_or(|vendor| row.vendor_hint == Some(vendor)))
        .collect();
    let page = ListQuery {
        limit: query.limit,
        cursor: query.cursor,
    };
    Ok(Json(paginate_in_order(items, page)?))
}

/// Toglie un telefono sconosciuto dall'elenco. Un MAC che non si legge è
/// come uno che non c'è: 404.
#[utoipa::path(
    delete, path = "/api/v1/provisioning/unknown/{mac}", tag = "provisioning",
    params(("mac" = String, Path, description = "MAC del telefono, in qualunque forma")),
    responses(
        (status = 204, description = "Telefono tolto dall'elenco"),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn delete_unknown(
    State(state): State<AppState>,
    session: V1Tenant,
    Path(mac): Path<String>,
) -> Result<StatusCode, ApiError> {
    let actor = session.caller.audit_name();
    service::delete_unknown(&state, &session.ctx, &actor, &mac).await?;
    Ok(StatusCode::NO_CONTENT)
}
