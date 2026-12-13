//! File personalizzati dei telefoni e firmware del tenant (`Phones`) nella v1
//! (Fase 4, pezzo 8a, spec §13 e §14). Le rotte stanno in [`ROUTES`], montate
//! da [`super::all_routes`]; ogni rotta ha la guardia [`super::v1_permission`],
//! la sua `PermissionDeclaration` (con `declare!`) e il suo `#[utoipa::path]`
//! in [`Doc`], unito da [`super::openapi`].
//!
//! La sorgente di un file personalizzato può contenere segreti scritti a
//! mano: solo `Phones: Scrittura` la legge (guardia di rotta), l'elenco non la
//! porta mai, le risposte che la portano hanno `Cache-Control: no-store` e il
//! `Debug` dei corpi non la mostra. Un file non valido è 422 con le righe in
//! `rows`; gli errori di un file in prova sono il risultato dell'anteprima
//! (200 con `errors`), non un errore della richiesta.

use super::error::ErrorBody;
use super::extract::{V1Json, V1Query, V1Tenant};
use super::page::{ListQuery, ListResponse};
use super::phones::filter;
use super::provisioning::{no_store, paginate_in_order};
use super::{ApiError, V1Route, v1_permission};
use crate::services::ServiceError;
use crate::services::phones::{
    self as service, FileTemplateInput, FileTemplateRow, FileTemplateView, FirmwareChoiceInput,
    FirmwareRow, SavedTemplate, TemplatePreview,
};
use crate::tenant::AppState;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::Response;
use axum::routing::{delete, get, post, put};
use serde::Deserialize;
use utoipa::{IntoParams, OpenApi, ToSchema};
use yggdrasil_acl::{Level, Module};
use yggdrasil_telephony::provisioning::custom::TemplateMode;
use yggdrasil_telephony::provisioning::{Mac, Vendor};

/// Rotte del modulo.
pub const ROUTES: &[V1Route] = &[
    V1Route {
        method: "GET",
        path: "/api/v1/phone-files",
        handler: || get(list_files).route_layer(v1_permission(Module::Phones, Level::Lettura)),
    },
    V1Route {
        method: "GET",
        path: "/api/v1/phone-files/{vendor}/{model}",
        handler: || get(read_file).route_layer(v1_permission(Module::Phones, Level::Scrittura)),
    },
    V1Route {
        method: "PUT",
        path: "/api/v1/phone-files/{vendor}/{model}",
        handler: || put(put_file).route_layer(v1_permission(Module::Phones, Level::Scrittura)),
    },
    V1Route {
        method: "DELETE",
        path: "/api/v1/phone-files/{vendor}/{model}",
        handler: || {
            delete(delete_file).route_layer(v1_permission(Module::Phones, Level::Scrittura))
        },
    },
    V1Route {
        method: "POST",
        path: "/api/v1/phone-files/{vendor}/{model}/preview",
        handler: || post(preview_file).route_layer(v1_permission(Module::Phones, Level::Scrittura)),
    },
    V1Route {
        method: "GET",
        path: "/api/v1/firmware",
        handler: || get(list_firmware).route_layer(v1_permission(Module::Phones, Level::Lettura)),
    },
    V1Route {
        method: "PUT",
        path: "/api/v1/firmware/{vendor}/{model}",
        handler: || {
            put(put_firmware_choice).route_layer(v1_permission(Module::Phones, Level::Scrittura))
        },
    },
];

declare!(
    Phones,
    Lettura,
    "api_v1.phone_files.list",
    "GET /api/v1/phone-files"
);
declare!(
    Phones,
    Scrittura,
    "api_v1.phone_files.read",
    "GET /api/v1/phone-files/{vendor}/{model}"
);
declare!(
    Phones,
    Scrittura,
    "api_v1.phone_files.put",
    "PUT /api/v1/phone-files/{vendor}/{model}"
);
declare!(
    Phones,
    Scrittura,
    "api_v1.phone_files.delete",
    "DELETE /api/v1/phone-files/{vendor}/{model}"
);
declare!(
    Phones,
    Scrittura,
    "api_v1.phone_files.preview",
    "POST /api/v1/phone-files/{vendor}/{model}/preview"
);
declare!(
    Phones,
    Lettura,
    "api_v1.firmware.list",
    "GET /api/v1/firmware"
);
declare!(
    Phones,
    Scrittura,
    "api_v1.firmware.choice",
    "PUT /api/v1/firmware/{vendor}/{model}"
);

/// Documento OpenAPI del modulo.
#[derive(OpenApi)]
#[openapi(
    paths(
        list_files,
        read_file,
        put_file,
        delete_file,
        preview_file,
        list_firmware,
        put_firmware_choice
    ),
    components(schemas(
        FileTemplateRow,
        FileTemplateView,
        FileTemplateBody,
        FilePreviewBody,
        SavedTemplate,
        TemplatePreview,
        FirmwareRow,
        FirmwareChoiceBody,
        FirmwareChoiceType,
        TemplateMode,
        Vendor,
    ))
)]
pub struct Doc;

// --- Corpi e query ---

/// Corpo del `PUT` di un file personalizzato. `Debug` a mano: mai la
/// sorgente.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct FileTemplateBody {
    /// `extra`: righe in più; `replace`: il file intero.
    pub mode: TemplateMode,
    /// Sorgente del file (fino a 64 KiB).
    pub source: String,
}

impl std::fmt::Debug for FileTemplateBody {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FileTemplateBody")
            .field("mode", &self.mode)
            .field("source_len", &self.source.len())
            .finish()
    }
}

/// Corpo dell'anteprima: `mac` assente o nullo = il profilo d'esempio.
/// `Debug` a mano: mai la sorgente.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct FilePreviewBody {
    pub mode: TemplateMode,
    pub source: String,
    /// Telefono del tenant su cui provare il file, in qualunque forma.
    #[serde(default)]
    pub mac: Option<String>,
}

impl std::fmt::Debug for FilePreviewBody {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FilePreviewBody")
            .field("mode", &self.mode)
            .field("source_len", &self.source.len())
            .field("mac", &self.mac)
            .finish()
    }
}

/// Tipo della scelta del firmware del tenant per un modello.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum FirmwareChoiceType {
    /// Quello della piattaforma.
    Platform,
    /// Nessun firmware.
    Off,
    /// Una versione della libreria (serve `version`).
    Version,
}

/// Scelta del firmware del tenant per un modello: `{"type": "platform"}`,
/// `{"type": "off"}` o `{"type": "version", "version": "…"}`. `version`
/// vale solo con il tipo `version` e lì è obbligatoria.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct FirmwareChoiceBody {
    #[serde(rename = "type")]
    pub kind: FirmwareChoiceType,
    pub version: Option<String>,
}

impl FirmwareChoiceBody {
    /// La scelta del servizio; un `version` che manca o che avanza è 422 su
    /// `version`.
    fn into_input(self) -> Result<FirmwareChoiceInput, ApiError> {
        match (self.kind, self.version) {
            (FirmwareChoiceType::Platform, None) => Ok(FirmwareChoiceInput::Platform),
            (FirmwareChoiceType::Off, None) => Ok(FirmwareChoiceInput::Off),
            (FirmwareChoiceType::Version, Some(version)) => {
                Ok(FirmwareChoiceInput::Version { version })
            }
            (FirmwareChoiceType::Version, None) => Err(ApiError::invalid_field(
                "version",
                "Indica la versione del firmware.",
            )),
            (_, Some(_)) => Err(ApiError::invalid_field(
                "version",
                "La versione si indica solo con il tipo «version».",
            )),
        }
    }
}

/// Query dell'elenco dei file personalizzati.
#[derive(Debug, Clone, Default, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct FileListQuery {
    /// Voci per pagina: da 1 a 200, predefinito 50.
    pub limit: Option<u32>,
    /// Cursore della pagina precedente (`next_cursor`).
    pub cursor: Option<String>,
    pub vendor: Option<String>,
}

/// Query dell'elenco dei firmware del tenant.
#[derive(Debug, Clone, Default, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct FirmwareListQuery {
    /// Voci per pagina: da 1 a 200, predefinito 50.
    pub limit: Option<u32>,
    /// Cursore della pagina precedente (`next_cursor`).
    pub cursor: Option<String>,
    pub vendor: Option<String>,
    /// `true`: solo i modelli con telefoni da aggiornare; `false`: solo gli
    /// altri. Altri valori sono 422.
    pub outdated: Option<String>,
}

// --- Handler ---

/// File personalizzati del tenant, senza sorgente, in ordine d'archivio.
#[utoipa::path(
    get, path = "/api/v1/phone-files", tag = "phone-files",
    params(FileListQuery),
    responses(
        (status = 200, body = ListResponse<FileTemplateRow>),
        (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 422, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn list_files(
    State(state): State<AppState>,
    session: V1Tenant,
    V1Query(query): V1Query<FileListQuery>,
) -> Result<axum::Json<ListResponse<FileTemplateRow>>, ApiError> {
    let vendor: Option<Vendor> = filter("vendor", query.vendor.as_deref())?;
    let items: Vec<FileTemplateRow> = service::file_templates(&state, &session.ctx)
        .await?
        .into_iter()
        .filter(|row| vendor.is_none_or(|vendor| row.vendor == vendor))
        .collect();
    let page = ListQuery {
        limit: query.limit,
        cursor: query.cursor,
    };
    Ok(axum::Json(paginate_in_order(items, page)?))
}

/// File personalizzato di un modello, con la sorgente: solo con
/// `Phones: Scrittura`.
#[utoipa::path(
    get, path = "/api/v1/phone-files/{vendor}/{model}", tag = "phone-files",
    params(
        ("vendor" = String, Path, description = "Produttore, per esempio `yealink`"),
        ("model" = String, Path, description = "Modello, per esempio `T54W`"),
    ),
    responses(
        (status = 200, body = FileTemplateView),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn read_file(
    State(state): State<AppState>,
    session: V1Tenant,
    Path((vendor, model)): Path<(String, String)>,
) -> Result<Response, ApiError> {
    match service::file_template(&state, &session.ctx, &vendor, &model).await? {
        Some(template) => Ok(no_store(template)),
        None => Err(ServiceError::NotFound.into()),
    }
}

/// Crea o sostituisce il file personalizzato: 200 con `{template, warnings}`.
/// Un file non valido è 422 `validation` con `rows` `[{line, message}]` e il
/// salvato non cambia.
#[utoipa::path(
    put, path = "/api/v1/phone-files/{vendor}/{model}", tag = "phone-files",
    params(
        ("vendor" = String, Path, description = "Produttore, per esempio `yealink`"),
        ("model" = String, Path, description = "Modello, per esempio `T54W`"),
    ),
    request_body = FileTemplateBody,
    responses(
        (status = 200, body = SavedTemplate),
        (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 422, body = ErrorBody),
        (status = 429, body = ErrorBody),
        (status = 503, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn put_file(
    State(state): State<AppState>,
    session: V1Tenant,
    Path((vendor, model)): Path<(String, String)>,
    V1Json(body): V1Json<FileTemplateBody>,
) -> Result<Response, ApiError> {
    let actor = session.caller.audit_name();
    let input = FileTemplateInput {
        mode: body.mode,
        source: body.source,
    };
    let saved =
        service::put_file_template(&state, &session.ctx, &actor, &vendor, &model, input).await?;
    Ok(no_store(saved))
}

/// Toglie il file personalizzato: da subito i telefoni ricevono il file
/// generato.
#[utoipa::path(
    delete, path = "/api/v1/phone-files/{vendor}/{model}", tag = "phone-files",
    params(
        ("vendor" = String, Path, description = "Produttore, per esempio `yealink`"),
        ("model" = String, Path, description = "Modello, per esempio `T54W`"),
    ),
    responses(
        (status = 204, description = "File tolto"),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn delete_file(
    State(state): State<AppState>,
    session: V1Tenant,
    Path((vendor, model)): Path<(String, String)>,
) -> Result<StatusCode, ApiError> {
    let actor = session.caller.audit_name();
    service::delete_file_template(&state, &session.ctx, &actor, &vendor, &model).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Anteprima di un file non salvato, con password e token mascherati: 200
/// `{text, errors, warnings}`. Gli errori del file sono il risultato, non un
/// errore della richiesta; `mac` non valido è 422 su `mac`; un rendering
/// occupato è 503 con `Retry-After: 5`.
#[utoipa::path(
    post, path = "/api/v1/phone-files/{vendor}/{model}/preview", tag = "phone-files",
    params(
        ("vendor" = String, Path, description = "Produttore, per esempio `yealink`"),
        ("model" = String, Path, description = "Modello, per esempio `T54W`"),
    ),
    request_body = FilePreviewBody,
    responses(
        (status = 200, body = TemplatePreview),
        (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 422, body = ErrorBody),
        (status = 429, body = ErrorBody),
        (status = 503, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn preview_file(
    State(state): State<AppState>,
    session: V1Tenant,
    Path((vendor, model)): Path<(String, String)>,
    V1Json(body): V1Json<FilePreviewBody>,
) -> Result<Response, ApiError> {
    let mac = match body
        .mac
        .as_deref()
        .map(str::trim)
        .filter(|mac| !mac.is_empty())
    {
        Some(mac) => Some(
            Mac::parse(mac).map_err(|_| ApiError::invalid_field("mac", "Il MAC non è valido."))?,
        ),
        None => None,
    };
    let input = FileTemplateInput {
        mode: body.mode,
        source: body.source,
    };
    let preview =
        service::preview_file_template(&state, &session.ctx, &vendor, &model, input, mac).await?;
    Ok(no_store(preview))
}

/// Firmware del tenant per modello, nell'ordine del catalogo: quello
/// effettivo, la scelta e i telefoni da aggiornare.
#[utoipa::path(
    get, path = "/api/v1/firmware", tag = "firmware",
    params(FirmwareListQuery),
    responses(
        (status = 200, body = ListResponse<FirmwareRow>),
        (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 422, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn list_firmware(
    State(state): State<AppState>,
    session: V1Tenant,
    V1Query(query): V1Query<FirmwareListQuery>,
) -> Result<axum::Json<ListResponse<FirmwareRow>>, ApiError> {
    let vendor: Option<Vendor> = filter("vendor", query.vendor.as_deref())?;
    let outdated = match query.outdated.as_deref() {
        None => None,
        Some("true") => Some(true),
        Some("false") => Some(false),
        Some(_) => {
            return Err(ApiError::invalid_field(
                "outdated",
                "Il valore di «outdated» non è valido: usa true o false.",
            ));
        }
    };
    let items: Vec<FirmwareRow> = service::firmware(&state, &session.ctx)
        .await?
        .into_iter()
        .filter(|row| vendor.is_none_or(|vendor| row.vendor == vendor))
        .filter(|row| outdated.is_none_or(|outdated| (row.outdated > 0) == outdated))
        .collect();
    let page = ListQuery {
        limit: query.limit,
        cursor: query.cursor,
    };
    Ok(axum::Json(paginate_in_order(items, page)?))
}

/// Sceglie il firmware del tenant per un modello: 200 con la riga. Una
/// versione che non è nella libreria per il modello è 422 su `version`;
/// Fanvil è 422 su `vendor` (si aggiorna dalla pagina web del telefono).
#[utoipa::path(
    put, path = "/api/v1/firmware/{vendor}/{model}", tag = "firmware",
    params(
        ("vendor" = String, Path, description = "Produttore, per esempio `yealink`"),
        ("model" = String, Path, description = "Modello, per esempio `T54W`"),
    ),
    request_body = FirmwareChoiceBody,
    responses(
        (status = 200, body = FirmwareRow),
        (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 422, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn put_firmware_choice(
    State(state): State<AppState>,
    session: V1Tenant,
    Path((vendor, model)): Path<(String, String)>,
    V1Json(body): V1Json<FirmwareChoiceBody>,
) -> Result<axum::Json<FirmwareRow>, ApiError> {
    let input = body.into_input()?;
    let actor = session.caller.audit_name();
    let row =
        service::set_firmware_choice(&state, &session.ctx, &actor, &vendor, &model, input).await?;
    Ok(axum::Json(row))
}
