//! Provisioning di piattaforma, TFTP, libreria dei firmware e predefiniti
//! (sessione della piattaforma) nella v1 (Fase 4, pezzo 8a, spec §15 e §16).
//! Le rotte stanno in [`ROUTES`], montate da [`super::all_routes`]; il `Doc`
//! è unito da [`super::openapi`].
//!
//! Tutte le rotte vogliono la sola sessione della piattaforma ([`V1Platform`],
//! nessun 429: niente Bearer). Le scritture costruiscono il `PlatformCtx` con
//! l'IP del client (`V1Platform::ctx_for_write`): senza `ClientAddr` sono 403.
//! Il controllo preventivo del caricamento non scrive e non lo chiede. Le
//! regole e l'audit sono dei servizi di oggi (`services::{phones, tftp,
//! firmware}`); il caricamento passa dal codice comune di
//! [`crate::firmware_upload`].

use super::error::ErrorBody;
use super::extract::{V1Json, V1Platform, V1Query};
use super::page::{ListQuery, ListResponse, paginate};
use super::users::double_option;
use super::{ApiError, V1Route};
use crate::ClientAddr;
use crate::firmware_upload::{
    FirmwareCheckQuery, FirmwareUploadQuery, check_size, declared_length, upload_params,
};
use crate::services::ServiceError;
use crate::services::firmware::{self, EntryRow};
use crate::services::phones::{self as phones, PlatformPatch};
use crate::services::tftp::{self as tftp, TftpView};
use crate::tenant::AppState;
use axum::Json;
use axum::body::Body;
use axum::extract::{DefaultBodyLimit, Extension, Path, State};
use axum::handler::Handler;
use axum::http::{HeaderMap, StatusCode};
use axum::routing::{delete, get, patch, post, put};
use serde::{Deserialize, Deserializer, Serialize};
use utoipa::{IntoParams, OpenApi, ToSchema};
use yggdrasil_telephony::provisioning::firmware_store::FirmwareReference;
use yggdrasil_telephony::provisioning::{PlatformProvisioning, Vendor, find_model, template_id};

/// Rotte del modulo.
pub const ROUTES: &[V1Route] = &[
    V1Route {
        method: "GET",
        path: "/api/v1/platform/provisioning",
        handler: || get(get_provisioning),
    },
    V1Route {
        method: "PATCH",
        path: "/api/v1/platform/provisioning",
        handler: || patch(patch_provisioning),
    },
    V1Route {
        method: "GET",
        path: "/api/v1/platform/tftp",
        handler: || get(get_tftp),
    },
    V1Route {
        method: "PATCH",
        path: "/api/v1/platform/tftp",
        handler: || patch(patch_tftp),
    },
    V1Route {
        method: "GET",
        path: "/api/v1/platform/firmware",
        handler: || get(list_firmware),
    },
    V1Route {
        method: "POST",
        path: "/api/v1/platform/firmware",
        handler: || post(upload_firmware.layer(DefaultBodyLimit::disable())),
    },
    V1Route {
        method: "POST",
        path: "/api/v1/platform/firmware/check",
        handler: || post(check_firmware),
    },
    V1Route {
        method: "GET",
        path: "/api/v1/platform/firmware-storage",
        handler: || get(firmware_storage),
    },
    V1Route {
        method: "GET",
        path: "/api/v1/platform/firmware/{id}",
        handler: || get(get_firmware),
    },
    V1Route {
        method: "PATCH",
        path: "/api/v1/platform/firmware/{id}",
        handler: || patch(patch_firmware),
    },
    V1Route {
        method: "DELETE",
        path: "/api/v1/platform/firmware/{id}",
        handler: || delete(delete_firmware),
    },
    V1Route {
        method: "GET",
        path: "/api/v1/platform/firmware-defaults",
        handler: || get(list_defaults),
    },
    V1Route {
        method: "PUT",
        path: "/api/v1/platform/firmware-defaults/{vendor}/{model}",
        handler: || put(put_default),
    },
];

platform!("GET /api/v1/platform/provisioning");
platform!("PATCH /api/v1/platform/provisioning");
platform!("GET /api/v1/platform/tftp");
platform!("PATCH /api/v1/platform/tftp");
platform!("GET /api/v1/platform/firmware");
platform!("POST /api/v1/platform/firmware");
platform!("POST /api/v1/platform/firmware/check");
platform!("GET /api/v1/platform/firmware-storage");
platform!("GET /api/v1/platform/firmware/{id}");
platform!("PATCH /api/v1/platform/firmware/{id}");
platform!("DELETE /api/v1/platform/firmware/{id}");
platform!("GET /api/v1/platform/firmware-defaults");
platform!("PUT /api/v1/platform/firmware-defaults/{vendor}/{model}");

/// Documento OpenAPI del modulo.
#[derive(OpenApi)]
#[openapi(
    paths(
        get_provisioning,
        patch_provisioning,
        get_tftp,
        patch_tftp,
        list_firmware,
        upload_firmware,
        check_firmware,
        firmware_storage,
        get_firmware,
        patch_firmware,
        delete_firmware,
        list_defaults,
        put_default
    ),
    components(schemas(
        PlatformProvisioning,
        PlatformPatchBody,
        TftpSettingsView,
        TftpStatusView,
        TftpPatchBody,
        FirmwareEntryView,
        FirmwareUsageView,
        FirmwareStorageView,
        FirmwarePatchBody,
        FirmwareDefaultView,
        FirmwareDefaultBody
    ))
)]
pub struct Doc;

// --- Risorse, corpi e query ---

/// Corpo del `PATCH` del provisioning di piattaforma: almeno un campo; un
/// campo assente resta com'è; `null` toglie `public_url` e `sip_host`.
#[derive(Debug, Default, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct PlatformPatchBody {
    /// URL pubblico del provisioning (`https://…`); `null` lo toglie.
    #[serde(default, deserialize_with = "double_option")]
    #[schema(value_type = Option<String>)]
    pub public_url: Option<Option<String>>,
    /// Host SIP dei telefoni; `null` lo toglie.
    #[serde(default, deserialize_with = "double_option")]
    #[schema(value_type = Option<String>)]
    pub sip_host: Option<Option<String>>,
    /// Ammette il provisioning in HTTP semplice.
    pub allow_plain_http: Option<bool>,
}

/// Stato del listener del TFTP.
#[derive(Debug, Serialize, ToSchema)]
pub struct TftpStatusView {
    /// Il socket è aperto.
    pub listening: bool,
    /// Ultimo errore di ascolto, se c'è.
    pub error: Option<String>,
    /// Da quando vale lo stato (RFC 3339).
    #[schema(value_type = Option<String>, format = DateTime)]
    pub since: Option<String>,
    /// Trasferimenti in corso.
    pub transfers: u64,
    /// Datagrammi scartati perché da un IP non fidato.
    pub refused_untrusted: u64,
}

/// Impostazioni del TFTP integrato e stato del listener.
#[derive(Debug, Serialize, ToSchema)]
pub struct TftpSettingsView {
    pub enabled: bool,
    pub port: u16,
    pub status: TftpStatusView,
}

impl From<TftpView> for TftpSettingsView {
    fn from(view: TftpView) -> Self {
        Self {
            enabled: view.config.enabled,
            port: view.config.port,
            status: TftpStatusView {
                listening: view.listener.listening,
                error: view.listener.error,
                since: view
                    .listener
                    .since
                    .and_then(|at| at.try_to_rfc3339_string().ok()),
                transfers: view.transfers,
                refused_untrusted: view.refused_untrusted,
            },
        }
    }
}

/// Corpo del `PATCH` del TFTP: almeno un campo; un campo assente resta com'è.
#[derive(Debug, Default, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct TftpPatchBody {
    /// Accende o spegne il TFTP.
    pub enabled: Option<bool>,
    /// Porta UDP, da 1024 a 65535 (non 5060 né 5061).
    #[schema(value_type = Option<u16>)]
    pub port: Option<i64>,
}

/// Chi usa una voce della libreria.
#[derive(Debug, Serialize, ToSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum FirmwareUsageView {
    /// Il predefinito di piattaforma di un modello (`vendor/modello`).
    Platform { model: String },
    /// La scelta di un tenant per un modello.
    Tenant { slug: String, model: String },
}

impl From<FirmwareReference> for FirmwareUsageView {
    fn from(reference: FirmwareReference) -> Self {
        match reference {
            FirmwareReference::Platform { model } => Self::Platform { model },
            FirmwareReference::Tenant { slug, model } => Self::Tenant { slug, model },
        }
    }
}

/// Una voce della libreria dei firmware.
#[derive(Debug, Serialize, ToSchema)]
pub struct FirmwareEntryView {
    /// Identificativo breve (le prime cifre dello SHA-256).
    pub id: String,
    pub sha256: String,
    pub vendor: Vendor,
    pub models: Vec<String>,
    pub version: String,
    pub file_name: String,
    /// Dimensione in byte.
    pub size: u64,
    /// Data del caricamento (RFC 3339).
    #[schema(value_type = String, format = DateTime)]
    pub uploaded_at: String,
    pub note: Option<String>,
    /// Il file c'è sul disco.
    pub file_present: bool,
    /// Predefiniti e scelte dei tenant che usano la voce.
    pub used_by: Vec<FirmwareUsageView>,
}

impl From<EntryRow> for FirmwareEntryView {
    fn from(row: EntryRow) -> Self {
        Self {
            id: row.short_id,
            sha256: row.sha256,
            vendor: row.vendor,
            models: row.models,
            version: row.version,
            file_name: row.file_name,
            size: row.size,
            uploaded_at: row.uploaded_at,
            note: row.note,
            file_present: row.file_present,
            used_by: row.used_by.into_iter().map(Into::into).collect(),
        }
    }
}

/// Spazio della libreria dei firmware.
#[derive(Debug, Serialize, ToSchema)]
pub struct FirmwareStorageView {
    /// Byte occupati dai firmware.
    pub total_size: u64,
    /// Massimo della libreria, in byte.
    pub quota: u64,
}

/// Corpo del `PATCH` di una voce: almeno un campo; `null` toglie la nota.
#[derive(Debug, Default, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct FirmwarePatchBody {
    /// Modelli ai quali serve, interi e non vuoti.
    pub models: Option<Vec<String>>,
    /// Nota libera; `null` la toglie.
    #[serde(default, deserialize_with = "double_option")]
    #[schema(value_type = Option<String>)]
    pub note: Option<Option<String>>,
}

/// Versione predefinita di un modello.
#[derive(Debug, Serialize, ToSchema)]
pub struct FirmwareDefaultView {
    pub vendor: Vendor,
    pub model: String,
    /// Versione predefinita; `null` se il modello non ne ha.
    pub version: Option<String>,
}

fn required_nullable<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<String>, D::Error> {
    Option::<String>::deserialize(deserializer)
}

/// Corpo del `PUT` di un predefinito: la chiave `version` c'è sempre, con una
/// versione della libreria o `null` che toglie il predefinito.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct FirmwareDefaultBody {
    #[serde(deserialize_with = "required_nullable")]
    #[schema(value_type = Option<String>)]
    pub version: Option<String>,
}

/// Query dell'elenco dei firmware.
#[derive(Debug, Clone, Default, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct FirmwareListQuery {
    /// Voci per pagina: da 1 a 200, predefinito 50.
    pub limit: Option<u32>,
    /// Cursore della pagina precedente (`next_cursor`).
    pub cursor: Option<String>,
    /// `yealink`, `snom`, `grandstream`, `poly` o `gigaset`.
    pub vendor: Option<String>,
    /// Modello del catalogo, per esempio `T54W`.
    pub model: Option<String>,
}

// --- Aiuti ---

fn vendor_of(text: &str) -> Option<Vendor> {
    serde_json::from_value(serde_json::Value::String(text.to_string())).ok()
}

fn vendor_name(vendor: Vendor) -> String {
    match serde_json::to_value(vendor) {
        Ok(serde_json::Value::String(name)) => name,
        _ => format!("{vendor:?}").to_lowercase(),
    }
}

fn firmware_not_found() -> ApiError {
    ApiError::new(
        StatusCode::NOT_FOUND,
        "not_found",
        "Il firmware non esiste.",
    )
}

/// Errore del servizio dei firmware: un file oltre il limite è 413 su `file`
/// (il servizio lo scrive su `size`), gli altri esiti restano quelli della
/// mappatura comune. Unico punto per il caricamento e il controllo
/// preventivo.
fn firmware_error(error: ServiceError) -> ApiError {
    match error {
        ServiceError::TooLarge { message, .. } => {
            ApiError::new(StatusCode::PAYLOAD_TOO_LARGE, "validation", message).with_field("file")
        }
        other => other.into(),
    }
}

/// Chiave di ordinamento di una voce, nell'ordine dell'elenco di oggi
/// (produttore, versione, SHA-256); `\0` sta sotto ogni carattere dei campi.
fn entry_key(entry: &EntryRow) -> String {
    format!(
        "{}\0{}\0{}",
        vendor_name(entry.vendor),
        entry.version,
        entry.sha256
    )
}

async fn find_entry(state: &AppState, id: &str) -> Result<EntryRow, ApiError> {
    firmware::library(state)
        .await?
        .entries
        .into_iter()
        .find(|entry| entry.short_id == id)
        .ok_or_else(firmware_not_found)
}

// --- Provisioning di piattaforma ---

/// Impostazioni di provisioning della piattaforma.
#[utoipa::path(
    get, path = "/api/v1/platform/provisioning", tag = "platform",
    responses(
        (status = 200, body = PlatformProvisioning),
        (status = 401, body = ErrorBody),
    ),
    security(("platform_session" = []))
)]
pub async fn get_provisioning(
    State(state): State<AppState>,
    _platform: V1Platform,
) -> Result<Json<PlatformProvisioning>, ApiError> {
    Ok(Json(phones::platform(&state).await?))
}

/// Modifica il provisioning di piattaforma: solo i campi presenti, validati
/// prima di scrivere; una sola voce d'audit.
#[utoipa::path(
    patch, path = "/api/v1/platform/provisioning", tag = "platform",
    request_body = PlatformPatchBody,
    responses(
        (status = 200, body = PlatformProvisioning),
        (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 422, body = ErrorBody),
    ),
    security(("platform_session" = []))
)]
pub async fn patch_provisioning(
    State(state): State<AppState>,
    platform: V1Platform,
    client: Option<Extension<ClientAddr>>,
    V1Json(body): V1Json<PlatformPatchBody>,
) -> Result<Json<PlatformProvisioning>, ApiError> {
    let ctx = platform.ctx_for_write(client.as_ref().map(|client| &client.0))?;
    let changes = PlatformPatch {
        public_url: body.public_url,
        sip_host: body.sip_host,
        allow_plain_http: body.allow_plain_http,
    };
    if changes.is_empty() {
        return Err(ApiError::invalid_field(
            "body",
            "Indica almeno un campo da cambiare.",
        ));
    }
    Ok(Json(phones::patch_platform(&state, &ctx, changes).await?))
}

// --- TFTP ---

/// Impostazioni del TFTP integrato e stato del listener.
#[utoipa::path(
    get, path = "/api/v1/platform/tftp", tag = "platform",
    responses(
        (status = 200, body = TftpSettingsView),
        (status = 401, body = ErrorBody),
    ),
    security(("platform_session" = []))
)]
pub async fn get_tftp(
    State(state): State<AppState>,
    _platform: V1Platform,
) -> Result<Json<TftpSettingsView>, ApiError> {
    Ok(Json(tftp::tftp_get(&state).await?.into()))
}

/// Attesa massima del listener dopo una modifica: la risposta mostra lo
/// stato dopo il riavvio, non quello di prima.
const LISTENER_WAIT: std::time::Duration = std::time::Duration::from_millis(1000);

/// Aspetta, al più [`LISTENER_WAIT`], che il listener sia in ascolto sulla
/// porta (o abbia detto perché non lo è), poi rilegge la vista.
async fn settled_tftp(state: &AppState, view: TftpView) -> Result<TftpView, ServiceError> {
    if view.config.enabled {
        let port = view.config.port;
        let deadline = tokio::time::Instant::now() + LISTENER_WAIT;
        loop {
            let status = state.tftp.status();
            if status.port == port && (status.listening || status.error.is_some()) {
                break;
            }
            if tokio::time::Instant::now() >= deadline {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    }
    tftp::tftp_get(state).await
}

/// Modifica il TFTP: solo i campi presenti. La risposta porta lo stato
/// riletto dopo il riavvio del listener.
#[utoipa::path(
    patch, path = "/api/v1/platform/tftp", tag = "platform",
    request_body = TftpPatchBody,
    responses(
        (status = 200, body = TftpSettingsView),
        (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 422, body = ErrorBody),
    ),
    security(("platform_session" = []))
)]
pub async fn patch_tftp(
    State(state): State<AppState>,
    platform: V1Platform,
    client: Option<Extension<ClientAddr>>,
    V1Json(body): V1Json<TftpPatchBody>,
) -> Result<Json<TftpSettingsView>, ApiError> {
    let ctx = platform.ctx_for_write(client.as_ref().map(|client| &client.0))?;
    if body.enabled.is_none() && body.port.is_none() {
        return Err(ApiError::invalid_field(
            "body",
            "Indica almeno un campo da cambiare.",
        ));
    }
    let port = body
        .port
        .map(|port| {
            u16::try_from(port).map_err(|_| {
                ApiError::invalid_field("port", "La porta deve essere fra 1024 e 65535.")
            })
        })
        .transpose()?;
    let current = tftp::tftp_get(&state).await?;
    let enabled = body.enabled.unwrap_or(current.config.enabled);
    let view = tftp::tftp_set(&state, &ctx, enabled, port).await?;
    Ok(Json(settled_tftp(&state, view).await?.into()))
}

// --- Libreria dei firmware ---

/// Voci della libreria, nell'ordine di produttore e versione.
#[utoipa::path(
    get, path = "/api/v1/platform/firmware", tag = "platform",
    params(FirmwareListQuery),
    responses(
        (status = 200, body = ListResponse<FirmwareEntryView>),
        (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody),
        (status = 422, body = ErrorBody),
    ),
    security(("platform_session" = []))
)]
pub async fn list_firmware(
    State(state): State<AppState>,
    _platform: V1Platform,
    V1Query(query): V1Query<FirmwareListQuery>,
) -> Result<Json<ListResponse<FirmwareEntryView>>, ApiError> {
    let vendor = query
        .vendor
        .as_deref()
        .map(|text| {
            vendor_of(text).ok_or_else(|| {
                ApiError::invalid_field("vendor", "Il valore di «vendor» non è valido.")
            })
        })
        .transpose()?;
    let mut entries: Vec<EntryRow> = firmware::library(&state)
        .await?
        .entries
        .into_iter()
        .filter(|entry| {
            vendor.is_none_or(|vendor| entry.vendor == vendor)
                && query
                    .model
                    .as_deref()
                    .is_none_or(|model| entry.models.iter().any(|m| m == model))
        })
        .collect();
    entries.sort_by_key(entry_key);
    let page = ListQuery {
        limit: query.limit,
        cursor: query.cursor,
    };
    let page = paginate(entries, entry_key, page)?;
    Ok(Json(ListResponse {
        items: page.items.into_iter().map(Into::into).collect(),
        next_cursor: page.next_cursor,
    }))
}

/// Spazio occupato dalla libreria e massimo.
#[utoipa::path(
    get, path = "/api/v1/platform/firmware-storage", tag = "platform",
    responses(
        (status = 200, body = FirmwareStorageView),
        (status = 401, body = ErrorBody),
    ),
    security(("platform_session" = []))
)]
pub async fn firmware_storage(
    State(state): State<AppState>,
    _platform: V1Platform,
) -> Result<Json<FirmwareStorageView>, ApiError> {
    let library = firmware::library(&state).await?;
    Ok(Json(FirmwareStorageView {
        total_size: library.total_size,
        quota: library.quota,
    }))
}

/// Una voce della libreria.
#[utoipa::path(
    get, path = "/api/v1/platform/firmware/{id}", tag = "platform",
    params(("id" = String, Path, description = "Identificativo breve della voce")),
    responses(
        (status = 200, body = FirmwareEntryView),
        (status = 401, body = ErrorBody),
        (status = 404, body = ErrorBody),
    ),
    security(("platform_session" = []))
)]
pub async fn get_firmware(
    State(state): State<AppState>,
    _platform: V1Platform,
    Path(id): Path<String>,
) -> Result<Json<FirmwareEntryView>, ApiError> {
    Ok(Json(find_entry(&state, &id).await?.into()))
}

/// Carica un firmware: corpo grezzo (`application/octet-stream`), dati nella
/// query. Il corpo non si legge se i controlli preliminari falliscono; non c'è
/// il limite di corpo di axum: il limite è del servizio.
#[utoipa::path(
    post, path = "/api/v1/platform/firmware", tag = "platform",
    params(FirmwareUploadQuery),
    request_body(content = Vec<u8>, content_type = "application/octet-stream"),
    responses(
        (status = 201, body = FirmwareEntryView),
        (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 409, body = ErrorBody),
        (status = 413, body = ErrorBody),
        (status = 422, body = ErrorBody),
        (status = 507, body = ErrorBody),
    ),
    security(("platform_session" = []))
)]
pub async fn upload_firmware(
    State(state): State<AppState>,
    platform: V1Platform,
    client: Option<Extension<ClientAddr>>,
    V1Query(query): V1Query<FirmwareUploadQuery>,
    headers: HeaderMap,
    body: Body,
) -> Result<(StatusCode, Json<FirmwareEntryView>), ApiError> {
    let ctx = platform.ctx_for_write(client.as_ref().map(|client| &client.0))?;
    let params = upload_params(query);
    let declared = declared_length(&headers);
    let entry = firmware::upload(&state, &ctx, params, body, declared)
        .await
        .map_err(firmware_error)?;
    Ok((
        StatusCode::CREATED,
        Json(firmware::entry_row(&state, entry).into()),
    ))
}

/// Controllo preventivo del caricamento, senza corpo: 204 o lo stesso esito
/// che il caricamento darebbe prima di leggere il corpo. Non scrive.
#[utoipa::path(
    post, path = "/api/v1/platform/firmware/check", tag = "platform",
    params(FirmwareCheckQuery),
    responses(
        (status = 204, description = "Il caricamento sarebbe accettato"),
        (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody),
        (status = 409, body = ErrorBody),
        (status = 413, body = ErrorBody),
        (status = 422, body = ErrorBody),
        (status = 507, body = ErrorBody),
    ),
    security(("platform_session" = []))
)]
pub async fn check_firmware(
    State(state): State<AppState>,
    _platform: V1Platform,
    V1Query(query): V1Query<FirmwareCheckQuery>,
) -> Result<StatusCode, ApiError> {
    let size = check_size(&query).map_err(firmware_error)?;
    firmware::check_upload(&state, upload_params(query.into_upload()), size)
        .await
        .map_err(firmware_error)?;
    Ok(StatusCode::NO_CONTENT)
}

/// Modifica una voce: solo i campi presenti.
#[utoipa::path(
    patch, path = "/api/v1/platform/firmware/{id}", tag = "platform",
    params(("id" = String, Path, description = "Identificativo breve della voce")),
    request_body = FirmwarePatchBody,
    responses(
        (status = 200, body = FirmwareEntryView),
        (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody),
        (status = 422, body = ErrorBody),
    ),
    security(("platform_session" = []))
)]
pub async fn patch_firmware(
    State(state): State<AppState>,
    platform: V1Platform,
    client: Option<Extension<ClientAddr>>,
    Path(id): Path<String>,
    V1Json(body): V1Json<FirmwarePatchBody>,
) -> Result<Json<FirmwareEntryView>, ApiError> {
    let ctx = platform.ctx_for_write(client.as_ref().map(|client| &client.0))?;
    if body.models.is_none() && body.note.is_none() {
        return Err(ApiError::invalid_field(
            "body",
            "Indica almeno un campo da cambiare.",
        ));
    }
    let current = find_entry(&state, &id).await?;
    let models = body.models.unwrap_or(current.models);
    let note = match body.note {
        Some(note) => note,
        None => current.note,
    };
    firmware::update(&state, &ctx, &id, models, note).await?;
    Ok(Json(find_entry(&state, &id).await?.into()))
}

/// Cancella una voce e il suo file; se la usa un predefinito o un tenant è
/// 409 `in_use` con chi la usa.
#[utoipa::path(
    delete, path = "/api/v1/platform/firmware/{id}", tag = "platform",
    params(("id" = String, Path, description = "Identificativo breve della voce")),
    responses(
        (status = 204, description = "Voce cancellata"),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody),
    ),
    security(("platform_session" = []))
)]
pub async fn delete_firmware(
    State(state): State<AppState>,
    platform: V1Platform,
    client: Option<Extension<ClientAddr>>,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    let ctx = platform.ctx_for_write(client.as_ref().map(|client| &client.0))?;
    match firmware::delete(&state, &ctx, &id).await {
        Err(ServiceError::NotFound) => Err(firmware_not_found()),
        other => other.map(|()| StatusCode::NO_CONTENT).map_err(Into::into),
    }
}

// --- Predefiniti ---

/// Versioni predefinite: solo i modelli che ne hanno una, per produttore e
/// modello.
#[utoipa::path(
    get, path = "/api/v1/platform/firmware-defaults", tag = "platform",
    params(ListQuery),
    responses(
        (status = 200, body = ListResponse<FirmwareDefaultView>),
        (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody),
    ),
    security(("platform_session" = []))
)]
pub async fn list_defaults(
    State(state): State<AppState>,
    _platform: V1Platform,
    V1Query(query): V1Query<ListQuery>,
) -> Result<Json<ListResponse<FirmwareDefaultView>>, ApiError> {
    let defaults = firmware::defaults(&state).await?;
    let rows: Vec<(String, FirmwareDefaultView)> = defaults
        .defaults
        .into_iter()
        .filter_map(|(key, version)| {
            let (vendor, model) = key.split_once('/')?;
            let view = FirmwareDefaultView {
                vendor: vendor_of(vendor)?,
                model: model.to_string(),
                version: Some(version),
            };
            Some((key.clone(), view))
        })
        .collect();
    let page = paginate(rows, |(key, _)| key.clone(), query)?;
    Ok(Json(ListResponse {
        items: page.items.into_iter().map(|(_, view)| view).collect(),
        next_cursor: page.next_cursor,
    }))
}

/// Imposta (o toglie, con `null`) la versione predefinita di un modello.
#[utoipa::path(
    put, path = "/api/v1/platform/firmware-defaults/{vendor}/{model}", tag = "platform",
    params(
        ("vendor" = String, Path, description = "Produttore"),
        ("model" = String, Path, description = "Modello del catalogo"),
    ),
    request_body = FirmwareDefaultBody,
    responses(
        (status = 200, body = FirmwareDefaultView),
        (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 422, body = ErrorBody),
    ),
    security(("platform_session" = []))
)]
pub async fn put_default(
    State(state): State<AppState>,
    platform: V1Platform,
    client: Option<Extension<ClientAddr>>,
    Path((vendor, model)): Path<(String, String)>,
    V1Json(body): V1Json<FirmwareDefaultBody>,
) -> Result<Json<FirmwareDefaultView>, ApiError> {
    let ctx = platform.ctx_for_write(client.as_ref().map(|client| &client.0))?;
    let after = firmware::set_default(&state, &ctx, &vendor, &model, body.version).await?;
    // Il servizio ha già accettato produttore e modello: stanno nel catalogo.
    let info = vendor_of(&vendor)
        .and_then(|vendor| find_model(vendor, &model))
        .ok_or_else(ApiError::internal)?;
    let key = template_id(info.vendor, info.model);
    Ok(Json(FirmwareDefaultView {
        vendor: info.vendor,
        model: info.model.to_string(),
        version: after.defaults.get(&key).cloned(),
    }))
}
