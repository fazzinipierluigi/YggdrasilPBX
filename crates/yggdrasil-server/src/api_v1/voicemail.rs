//! Caselle vocali (`Extensions`, `Voicemail`) nella v1 (Fase 4, pezzo 7b, spec §13). Le rotte
//! stanno in [`ROUTES`], montate da [`super::all_routes`]; ogni rotta ha la guardia
//! [`super::v1_permission`], la sua `PermissionDeclaration` (con `declare!`) e il suo
//! `#[utoipa::path]` in [`Doc`], unito da [`super::openapi`].
//!
//! - La casella dell'interno è una sotto-risorsa dell'interno (modulo `Extensions`): il
//!   `PATCH` cambia solo i campi presenti (il `PUT` di oggi sostituiva e riaccendeva le
//!   opzioni assenti), il PIN non esce mai (`pin_set`).
//! - Un messaggio si indica solo con il suo `id`, la chiave stabile dello spool che non cambia
//!   con rinumerazioni e spostamenti; l'indice `msgNNNN` non entra nella v1. Il servizio
//!   `locate` trova la riga, le azioni la controllano: cambiata nel frattempo è 409.
//! - Chiamante completo e audio solo con `PersonalData: Lettura`; ogni audio scaricato scrive
//!   la voce `voicemail.download` del servizio con l'attore della credenziale, la casella come
//!   soggetto e mai il chiamante.
//!
//! Gli handler sono sottili: regole e scritture sono di `services::voicemail`; qui si
//! leggono i corpi, si scrive l'audit della v1 dopo il servizio (`services::config_audit`) e
//! si danno i tipi v1.

use super::error::ErrorBody;
use super::extract::{V1Json, V1Query, V1Tenant};
use super::page::{ListQuery, ListResponse, paginate};
use super::users::{double_option, rfc3339};
use super::{ApiError, V1Route, v1_permission};
use crate::services::ServiceError;
use crate::services::config_audit::{self, ConfigAction};
use crate::services::voicemail::{
    self as service, AudioUse, BoxPatch, BoxStatus, BoxSummary as ServiceBoxSummary, MessageRow,
};
use crate::tenant::AppState;
use crate::voicemail::spool::{Folder, Greetings};
use axum::Json;
use axum::extract::{Path, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, patch};
use mongodb::bson::DateTime;
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, OpenApi, ToSchema};
use yggdrasil_acl::{Level, Module};
use yggdrasil_telephony::voicemail::Language;

/// Rotte del modulo.
pub const ROUTES: &[V1Route] = &[
    V1Route {
        method: "GET",
        path: "/api/v1/extensions/{number}/voicemail",
        handler: || get(get_box).route_layer(v1_permission(Module::Extensions, Level::Lettura)),
    },
    V1Route {
        method: "PATCH",
        path: "/api/v1/extensions/{number}/voicemail",
        handler: || {
            patch(patch_box).route_layer(v1_permission(Module::Extensions, Level::Scrittura))
        },
    },
    V1Route {
        method: "GET",
        path: "/api/v1/voicemail-boxes",
        handler: || get(list_boxes).route_layer(v1_permission(Module::Voicemail, Level::Elenco)),
    },
    V1Route {
        method: "GET",
        path: "/api/v1/voicemail-boxes/{number}/messages",
        handler: || get(list_messages).route_layer(v1_permission(Module::Voicemail, Level::Elenco)),
    },
    V1Route {
        method: "GET",
        path: "/api/v1/voicemail-boxes/{number}/messages/{id}/audio",
        handler: || get(message_audio).route_layer(v1_permission(Module::Voicemail, Level::Elenco)),
    },
    V1Route {
        method: "PATCH",
        path: "/api/v1/voicemail-boxes/{number}/messages/{id}",
        handler: || {
            patch(patch_message).route_layer(v1_permission(Module::Voicemail, Level::Scrittura))
        },
    },
    V1Route {
        method: "DELETE",
        path: "/api/v1/voicemail-boxes/{number}/messages/{id}",
        handler: || {
            delete(delete_message).route_layer(v1_permission(Module::Voicemail, Level::Scrittura))
        },
    },
];

declare!(
    Extensions,
    Lettura,
    "api_v1.extensions.voicemail.read",
    "GET /api/v1/extensions/{number}/voicemail"
);
declare!(
    Extensions,
    Scrittura,
    "api_v1.extensions.voicemail.update",
    "PATCH /api/v1/extensions/{number}/voicemail"
);
declare!(
    Voicemail,
    Elenco,
    "api_v1.voicemail_boxes.list",
    "GET /api/v1/voicemail-boxes"
);
declare!(
    Voicemail,
    Elenco,
    "api_v1.voicemail_boxes.messages",
    "GET /api/v1/voicemail-boxes/{number}/messages"
);
declare!(
    Voicemail,
    Elenco,
    "api_v1.voicemail_boxes.messages.audio",
    "GET /api/v1/voicemail-boxes/{number}/messages/{id}/audio"
);
declare!(
    Voicemail,
    Scrittura,
    "api_v1.voicemail_boxes.messages.move",
    "PATCH /api/v1/voicemail-boxes/{number}/messages/{id}"
);
declare!(
    Voicemail,
    Scrittura,
    "api_v1.voicemail_boxes.messages.delete",
    "DELETE /api/v1/voicemail-boxes/{number}/messages/{id}"
);

/// Documento OpenAPI del modulo.
#[derive(OpenApi)]
#[openapi(
    paths(
        get_box,
        patch_box,
        list_boxes,
        list_messages,
        message_audio,
        patch_message,
        delete_message
    ),
    components(schemas(
        VoicemailBoxView,
        BoxPatchBody,
        BoxSummary,
        VoicemailMessage,
        MessagePatchBody,
        Folder,
        Greetings
    ))
)]
pub struct Doc;

// --- Risorse, corpi e query ---

/// Casella vocale di un interno: le sue opzioni (mai il PIN, solo `pin_set`), quando la
/// chiamata all'interno ci finisce, i saluti registrati dal telefono e i contatori.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct VoicemailBoxView {
    pub extension: String,
    pub enabled: bool,
    /// Il PIN c'è; il valore non esce mai.
    pub pin_set: bool,
    /// Indirizzo dell'avviso; `null`: nessun avviso.
    pub email: Option<String>,
    /// Allega l'audio all'avviso.
    pub attach: bool,
    /// Cancella il messaggio dopo l'avviso con l'audio allegato.
    pub delete_after_email: bool,
    /// Lingua dei prompt; `null`: quella del tenant.
    pub language: Option<Language>,
    pub max_seconds: u32,
    pub max_messages: u32,
    /// Dal telefono dell'interno non chiede il PIN.
    pub skip_pin_on_own_phone: bool,
    /// Nella casella se non risponde entro `ring_seconds`.
    pub on_no_answer: bool,
    /// Nella casella se è occupato.
    pub on_busy: bool,
    /// Nella casella se non è registrato.
    pub on_unavailable: bool,
    /// Squillo prima della casella, in secondi.
    pub ring_seconds: u32,
    pub greetings: Greetings,
    /// Messaggi nuovi.
    pub new: usize,
    /// Messaggi già ascoltati.
    pub old: usize,
}

impl From<BoxStatus> for VoicemailBoxView {
    fn from(status: BoxStatus) -> Self {
        let mailbox = status.mailbox;
        Self {
            extension: mailbox.extension,
            enabled: mailbox.enabled,
            pin_set: mailbox.pin_set,
            email: mailbox.email,
            attach: mailbox.attach,
            delete_after_email: mailbox.delete_after_email,
            language: mailbox.language,
            max_seconds: mailbox.max_seconds,
            max_messages: mailbox.max_messages,
            skip_pin_on_own_phone: mailbox.skip_pin_on_own_phone,
            on_no_answer: status.fallbacks.on_no_answer,
            on_busy: status.fallbacks.on_busy,
            on_unavailable: status.fallbacks.on_unavailable,
            ring_seconds: status.fallbacks.ring_seconds,
            greetings: status.greetings,
            new: status.new,
            old: status.old,
        }
    }
}

/// Corpo del `PATCH` della casella: almeno un campo; assente resta, `null` toglie (`pin`:
/// nessun PIN; `email`: nessun avviso; `language`: lingua del tenant). Il `Debug` non
/// mostra né il PIN né l'indirizzo.
#[derive(Default, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct BoxPatchBody {
    pub enabled: Option<bool>,
    /// Nuovo PIN (4-10 cifre); `null` lo toglie.
    #[serde(default, deserialize_with = "double_option")]
    #[schema(value_type = Option<String>)]
    pub pin: Option<Option<String>>,
    #[serde(default, deserialize_with = "double_option")]
    #[schema(value_type = Option<String>)]
    pub email: Option<Option<String>>,
    pub attach: Option<bool>,
    pub delete_after_email: Option<bool>,
    #[serde(default, deserialize_with = "double_option")]
    #[schema(value_type = Option<Language>)]
    pub language: Option<Option<Language>>,
    pub max_seconds: Option<u32>,
    pub max_messages: Option<u32>,
    pub skip_pin_on_own_phone: Option<bool>,
    pub on_no_answer: Option<bool>,
    pub on_busy: Option<bool>,
    pub on_unavailable: Option<bool>,
    pub ring_seconds: Option<u32>,
}

impl BoxPatchBody {
    /// La modifica del servizio con gli stessi campi.
    fn to_patch(&self) -> BoxPatch {
        BoxPatch {
            enabled: self.enabled,
            pin: self.pin.clone(),
            email: self.email.clone(),
            attach: self.attach,
            delete_after_email: self.delete_after_email,
            language: self.language,
            max_seconds: self.max_seconds,
            max_messages: self.max_messages,
            skip_pin_on_own_phone: self.skip_pin_on_own_phone,
            on_no_answer: self.on_no_answer,
            on_busy: self.on_busy,
            on_unavailable: self.on_unavailable,
            ring_seconds: self.ring_seconds,
        }
    }
}

impl From<BoxPatchBody> for BoxPatch {
    fn from(body: BoxPatchBody) -> Self {
        body.to_patch()
    }
}

/// Lo stesso `Debug` della modifica del servizio, che oscura PIN e indirizzo.
impl std::fmt::Debug for BoxPatchBody {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "BoxPatchBody({:?})", self.to_patch())
    }
}

/// Una casella nell'elenco delle caselle.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct BoxSummary {
    pub extension: String,
    pub enabled: bool,
    /// Messaggi nuovi.
    pub new: usize,
    /// Messaggi già ascoltati.
    pub old: usize,
}

impl From<ServiceBoxSummary> for BoxSummary {
    fn from(summary: ServiceBoxSummary) -> Self {
        Self {
            extension: summary.extension,
            enabled: summary.enabled,
            new: summary.new,
            old: summary.old,
        }
    }
}

/// Un messaggio della casella. Il chiamante esterno è completo solo con `PersonalData:
/// Lettura`, censurato senza; un interno com'è.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct VoicemailMessage {
    /// Chiave stabile del messaggio: non cambia con rinumerazioni e spostamenti.
    pub id: String,
    pub folder: Folder,
    /// Numero di chi ha chiamato; `null` se il messaggio non lo porta.
    pub caller: Option<String>,
    /// Nome di chi ha chiamato; per un numero esterno solo con `PersonalData: Lettura`.
    pub caller_name: Option<String>,
    /// Ricezione, RFC 3339 in UTC.
    pub received_at: String,
    pub duration_s: u32,
}

impl From<MessageRow> for VoicemailMessage {
    fn from(row: MessageRow) -> Self {
        Self {
            id: row.id,
            folder: row.folder,
            caller: row.caller,
            caller_name: row.caller_name,
            received_at: rfc3339(DateTime::from_millis(row.received_ms)),
            duration_s: row.duration_s,
        }
    }
}

/// Corpo del `PATCH` di un messaggio: la cartella di destinazione.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct MessagePatchBody {
    pub folder: Folder,
}

/// Query dell'elenco delle caselle.
#[derive(Debug, Clone, Default, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct BoxListQuery {
    /// Voci per pagina: da 1 a 200, predefinito 50.
    pub limit: Option<u32>,
    /// Cursore della pagina precedente (`next_cursor`).
    pub cursor: Option<String>,
    /// `true` o `false`: solo le caselle attive o spente.
    #[param(value_type = Option<bool>)]
    pub enabled: Option<String>,
}

/// Query dell'elenco dei messaggi.
#[derive(Debug, Clone, Default, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct MessageListQuery {
    /// Voci per pagina: da 1 a 200, predefinito 50.
    pub limit: Option<u32>,
    /// Cursore della pagina precedente (`next_cursor`).
    pub cursor: Option<String>,
    /// `inbox` o `old`.
    #[param(value_type = Option<String>)]
    pub folder: Option<String>,
}

/// Filtro `enabled`: `true` o `false`, altrimenti 422 sul campo.
fn enabled_filter(value: Option<&str>) -> Result<Option<bool>, ApiError> {
    match value {
        None => Ok(None),
        Some("true") => Ok(Some(true)),
        Some("false") => Ok(Some(false)),
        Some(_) => Err(ApiError::invalid_field(
            "enabled",
            "Il filtro «enabled» vale «true» o «false».",
        )),
    }
}

/// Filtro `folder`: `inbox` o `old`, altrimenti 422 sul campo.
fn folder_filter(value: Option<&str>) -> Result<Option<Folder>, ApiError> {
    match value {
        None => Ok(None),
        Some("inbox") => Ok(Some(Folder::Inbox)),
        Some("old") => Ok(Some(Folder::Old)),
        Some(_) => Err(ApiError::invalid_field(
            "folder",
            "Il filtro «folder» vale «inbox» o «old».",
        )),
    }
}

/// Chiave di paginazione dei messaggi, crescente dal più recente: ricezione al contrario
/// (riempita di zeri), poi `id`.
fn message_key(row: &MessageRow) -> String {
    format!("{:020}\u{0}{}", i64::MAX - row.received_ms.max(0), row.id)
}

/// `PersonalData: Lettura` del chiamante: numeri esterni completi e audio.
fn numbers_visible(session: &V1Tenant) -> bool {
    session.caller.permits(Module::PersonalData, Level::Lettura)
}

fn extension_not_found(error: ServiceError) -> ApiError {
    match error {
        ServiceError::NotFound => {
            ApiError::new(StatusCode::NOT_FOUND, "not_found", "L'interno non esiste.")
        }
        error => error.into(),
    }
}

fn box_not_found(error: ServiceError) -> ApiError {
    match error {
        ServiceError::NotFound => ApiError::new(
            StatusCode::NOT_FOUND,
            "not_found",
            "La casella vocale non esiste.",
        ),
        error => error.into(),
    }
}

fn message_not_found(error: ServiceError) -> ApiError {
    match error {
        ServiceError::NotFound => ApiError::new(
            StatusCode::NOT_FOUND,
            "not_found",
            "Il messaggio non esiste.",
        ),
        error => error.into(),
    }
}

// --- Handler ---

/// La casella dell'interno; quella spenta predefinita se non è mai stata configurata.
#[utoipa::path(
    get, path = "/api/v1/extensions/{number}/voicemail", tag = "voicemail",
    params(("number" = String, Path, description = "Numero dell'interno")),
    responses(
        (status = 200, body = VoicemailBoxView),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn get_box(
    State(state): State<AppState>,
    session: V1Tenant,
    Path(number): Path<String>,
) -> Result<Json<VoicemailBoxView>, ApiError> {
    let status = service::get_box(&state, &session.ctx, &number)
        .await
        .map_err(extension_not_found)?;
    Ok(Json(status.into()))
}

/// Modifica la casella e le sue opzioni: solo i campi presenti, tutto validato prima di
/// scrivere, una rigenerazione.
#[utoipa::path(
    patch, path = "/api/v1/extensions/{number}/voicemail", tag = "voicemail",
    params(("number" = String, Path, description = "Numero dell'interno")),
    request_body = BoxPatchBody,
    responses(
        (status = 200, body = VoicemailBoxView),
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
pub async fn patch_box(
    State(state): State<AppState>,
    session: V1Tenant,
    Path(number): Path<String>,
    V1Json(body): V1Json<BoxPatchBody>,
) -> Result<Json<VoicemailBoxView>, ApiError> {
    let changes = BoxPatch::from(body);
    if changes.is_empty() {
        return Err(ApiError::invalid_field(
            "body",
            "Indica almeno un campo da cambiare.",
        ));
    }
    let status = service::patch_box(&state, &session.ctx, &number, changes)
        .await
        .map_err(extension_not_found)?;
    config_audit::record(
        &session.ctx,
        &session.caller.audit_name(),
        ConfigAction::VoicemailBoxUpdate,
        &number,
    )
    .await;
    Ok(Json(status.into()))
}

/// Caselle configurate, per interno, con i contatori dei messaggi.
#[utoipa::path(
    get, path = "/api/v1/voicemail-boxes", tag = "voicemail",
    params(BoxListQuery),
    responses(
        (status = 200, body = ListResponse<BoxSummary>),
        (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 422, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn list_boxes(
    State(state): State<AppState>,
    session: V1Tenant,
    V1Query(query): V1Query<BoxListQuery>,
) -> Result<Json<ListResponse<BoxSummary>>, ApiError> {
    let enabled = enabled_filter(query.enabled.as_deref())?;
    let mut items: Vec<BoxSummary> = service::list_boxes(&state, &session.ctx)
        .await?
        .into_iter()
        .filter(|summary| enabled.is_none_or(|enabled| summary.enabled == enabled))
        .map(BoxSummary::from)
        .collect();
    items.sort_by(|a, b| a.extension.cmp(&b.extension));
    let page = ListQuery {
        limit: query.limit,
        cursor: query.cursor,
    };
    Ok(Json(paginate(items, |item| item.extension.clone(), page)?))
}

/// Messaggi della casella, dal più recente; il chiamante esterno completo solo con
/// `PersonalData: Lettura`.
#[utoipa::path(
    get, path = "/api/v1/voicemail-boxes/{number}/messages", tag = "voicemail",
    params(
        ("number" = String, Path, description = "Numero dell'interno"),
        MessageListQuery
    ),
    responses(
        (status = 200, body = ListResponse<VoicemailMessage>),
        (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 422, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn list_messages(
    State(state): State<AppState>,
    session: V1Tenant,
    Path(number): Path<String>,
    V1Query(query): V1Query<MessageListQuery>,
) -> Result<Json<ListResponse<VoicemailMessage>>, ApiError> {
    let folder = folder_filter(query.folder.as_deref())?;
    let mut rows: Vec<MessageRow> =
        service::messages(&state, &session.ctx, &number, numbers_visible(&session))
            .await
            .map_err(box_not_found)?
            .into_iter()
            .filter(|row| folder.is_none_or(|folder| row.folder == folder))
            .collect();
    rows.sort_by_key(message_key);
    let page = ListQuery {
        limit: query.limit,
        cursor: query.cursor,
    };
    let page = paginate(rows, message_key, page)?;
    Ok(Json(ListResponse {
        items: page.items.into_iter().map(VoicemailMessage::from).collect(),
        next_cursor: page.next_cursor,
    }))
}

/// L'audio del messaggio, come allegato. Serve anche `PersonalData: Lettura` (403
/// `forbidden` senza); voce d'audit `voicemail.download` con la casella, mai il chiamante.
#[utoipa::path(
    get, path = "/api/v1/voicemail-boxes/{number}/messages/{id}/audio", tag = "voicemail",
    params(
        ("number" = String, Path, description = "Numero dell'interno"),
        ("id" = String, Path, description = "Id del messaggio")
    ),
    responses(
        (status = 200, description = "File audio del messaggio", content_type = "audio/wav", body = Vec<u8>),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn message_audio(
    State(state): State<AppState>,
    session: V1Tenant,
    Path((number, id)): Path<(String, String)>,
) -> Result<Response, ApiError> {
    if !numbers_visible(&session) {
        return Err(ApiError::forbidden());
    }
    let row = service::locate(&state, &session.ctx, &number, &id)
        .await
        .map_err(message_not_found)?;
    let audio = service::audio(
        &state,
        &session.ctx,
        &number,
        row,
        &session.caller.audit_name(),
        AudioUse::Download,
    )
    .await
    .map_err(message_not_found)?;
    let disposition =
        HeaderValue::from_str(&format!("attachment; filename=\"{}\"", audio.filename))
            .map_err(ServiceError::internal)?;
    Ok((
        [
            (
                header::CONTENT_TYPE,
                HeaderValue::from_static(audio.content_type),
            ),
            (header::CACHE_CONTROL, HeaderValue::from_static("no-store")),
            (header::CONTENT_DISPOSITION, disposition),
        ],
        audio.data,
    )
        .into_response())
}

/// Sposta il messaggio fra nuovi (`inbox`) e già ascoltati (`old`): 200 con il messaggio
/// riletto. L'`id` non cambia.
#[utoipa::path(
    patch, path = "/api/v1/voicemail-boxes/{number}/messages/{id}", tag = "voicemail",
    params(
        ("number" = String, Path, description = "Numero dell'interno"),
        ("id" = String, Path, description = "Id del messaggio")
    ),
    request_body = MessagePatchBody,
    responses(
        (status = 200, body = VoicemailMessage),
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
pub async fn patch_message(
    State(state): State<AppState>,
    session: V1Tenant,
    Path((number, id)): Path<(String, String)>,
    V1Json(body): V1Json<MessagePatchBody>,
) -> Result<Json<VoicemailMessage>, ApiError> {
    let row = service::locate(&state, &session.ctx, &number, &id)
        .await
        .map_err(message_not_found)?;
    service::move_message(&state, &session.ctx, &number, row, body.folder)
        .await
        .map_err(message_not_found)?;
    config_audit::record(
        &session.ctx,
        &session.caller.audit_name(),
        ConfigAction::VoicemailMessageMove,
        &number,
    )
    .await;
    let message = service::messages(&state, &session.ctx, &number, numbers_visible(&session))
        .await
        .map_err(message_not_found)?
        .into_iter()
        .find(|row| row.id == id)
        .ok_or_else(|| message_not_found(ServiceError::NotFound))?;
    Ok(Json(message.into()))
}

/// Cancella il messaggio: 204.
#[utoipa::path(
    delete, path = "/api/v1/voicemail-boxes/{number}/messages/{id}", tag = "voicemail",
    params(
        ("number" = String, Path, description = "Numero dell'interno"),
        ("id" = String, Path, description = "Id del messaggio")
    ),
    responses(
        (status = 204, description = "Messaggio cancellato"),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn delete_message(
    State(state): State<AppState>,
    session: V1Tenant,
    Path((number, id)): Path<(String, String)>,
) -> Result<StatusCode, ApiError> {
    let row = service::locate(&state, &session.ctx, &number, &id)
        .await
        .map_err(message_not_found)?;
    service::delete_message(&state, &session.ctx, &number, row)
        .await
        .map_err(message_not_found)?;
    config_audit::record(
        &session.ctx,
        &session.caller.audit_name(),
        ConfigAction::VoicemailMessageDelete,
        &number,
    )
    .await;
    Ok(StatusCode::NO_CONTENT)
}
