//! Rotte interne del pannello (spec Fase 4 §12): i file che il browser apre
//! o carica direttamente, fuori dalla v1. Restano dove erano, con la sola
//! sessione del cookie ([`crate::auth::authenticate_tenant_user`] dopo
//! [`crate::resolve_tenant`]: un Bearer qui non vale mai) e i permessi di
//! prima, sugli stessi servizi della v1:
//!
//! - `GET /{tenant}/contacts/export` e `POST /{tenant}/contacts/import`
//!   (rubrica, `Contacts: Lettura` e `Scrittura`);
//! - `GET /{tenant}/me/contacts/export` e `POST /{tenant}/me/contacts/import`
//!   (contatti personali, solo sui propri dati);
//! - `GET /{tenant}/cdr/export` (storico chiamate, `Cdr: Lettura`), con i
//!   filtri del pannello: `number`, `from` e `to` (`AAAA-MM-GG`, entrambi
//!   compresi), `direction` e `outcome`. Numeri e nomi esterni censurati
//!   come nel pannello (completi solo con `PersonalData: Lettura`), file in
//!   streaming, oltre 100.000 righe 422, voce d'audit `cdr.export`;
//! - `GET` e `PUT /{tenant}/sounds/{name}/file` (lettore e caricamento
//!   multipart della libreria di audio, `Sounds: Elenco` e `Scrittura`; oltre
//!   il limite 413 dal `Content-Length` o appena il corpo lo supera);
//! - `GET /{tenant}/recordings/{id}/audio` e `…/download` (lettore con
//!   `Range` e link «Scarica» delle registrazioni, `CallRecordings:
//!   Lettura`, voce d'audit `recording.listen` o `recording.download`);
//! - `GET /{tenant}/voicemail-boxes/{number}/messages/{folder}/{index}/{id}/audio`
//!   e `…/download` (lettore e link «Scarica» dei messaggi, `Voicemail:
//!   Elenco` più `PersonalData: Lettura`, senza la quale 403; voce d'audit
//!   `voicemail.listen` o `voicemail.download`; se a quell'indice non c'è
//!   più quel messaggio 409).
//!
//! - `POST /platform/firmware` e `POST /platform/firmware/check` (caricamento
//!   con `XmlHttpRequest` e controllo preventivo della pagina dei firmware,
//!   spec Fase 4 pezzo 8a §17): in [`platform_router`], con la sola sessione
//!   della piattaforma e `require_client_addr`, senza `DefaultBodyLimit`;
//! - `GET /platform/backup/file/{nome}` (link «Scarica» della pagina dei
//!   backup, spec Fase 4 pezzo 8b §12): in [`platform_router`], anche senza
//!   `ClientAddr` (audit senza IP), errori in testo semplice; lo streaming è
//!   quello della v1 ([`crate::backup::download`]).
//!
//! Le sei rotte dei file (spec Fase 4, pezzo 7b, §16) venivano dai moduli
//! REST di audio, registrazioni e caselle vocali, tolti: stessi percorsi,
//! permessi e risposte.
//!
//! Le risposte sono quelle di prima: errori di validazione 422 con `field` e
//! `message`, importazione con errori 422 con il rapporto, oltre il limite
//! 413. Ogni rotta è dichiarata come [`PanelRoute`] accanto alla sua
//! `PermissionDeclaration` o `SelfRoute`.

use crate::ClientAddr;
use crate::api_v1::contacts::{ExportQuery, ImportQuery, csv_download, import_rejected};
use crate::auth::TenantUser;
use crate::firmware_upload::{
    FirmwareCheckQuery, FirmwareUploadQuery, check_size, declared_length, upload_params,
};
use crate::platform_auth::PlatformAdminId;
use crate::services::ServiceError;
use crate::services::recordings::RecordingAudio;
use crate::services::security::PlatformCtx;
use crate::services::sounds::too_large;
use crate::services::voicemail::{AudioUse, MessageRef};
use crate::services::{cdr, contacts, firmware, personal_contacts, recordings, sounds, voicemail};
use crate::tenant::{AppState, TenantContext};
use crate::ui_cdr::{DIRECTIONS, OUTCOMES, choice, day_start};
use crate::voicemail::spool::Folder;
use axum::body::{Body, Bytes};
use axum::extract::multipart::{Field, MultipartError};
use axum::extract::{DefaultBodyLimit, Extension, Multipart, Path, Query, State};
use axum::handler::Handler;
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Json, Router, middleware};
use serde::Deserialize;
use serde_json::json;
use yggdrasil_acl::{
    Authorized, EffectiveRoles, Elevated, Level, Module, PanelRoute, PermissionDeclaration,
    RequiredPermission, SelfRoute, check_permission,
};
use yggdrasil_telephony::cdr::store::CdrFilter;
use yggdrasil_telephony::contacts::{MAX_IMPORT_BYTES, MAX_PERSONAL_IMPORT_BYTES};
use yggdrasil_telephony::sound_convert::MAX_SOUND_BYTES;

inventory::submit! {
    PermissionDeclaration { module: Module::Contacts, level: Level::Lettura, operation: "contacts.export", route: "GET /{tenant}/contacts/export" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Contacts, level: Level::Scrittura, operation: "contacts.import", route: "POST /{tenant}/contacts/import" }
}
inventory::submit! {
    SelfRoute {
        route: "GET /{tenant}/me/contacts/export",
        reason: "utente autenticato del tenant, solo sui propri dati: esporta i propri contatti in CSV dal pannello",
    }
}
inventory::submit! {
    SelfRoute {
        route: "POST /{tenant}/me/contacts/import",
        reason: "utente autenticato del tenant, solo sui propri dati: importa propri contatti da CSV dal pannello",
    }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Cdr, level: Level::Lettura, operation: "cdr.export", route: "GET /{tenant}/cdr/export" }
}
inventory::submit! {
    PanelRoute {
        route: "GET /{tenant}/cdr/export",
        reason: "link «Esporta in CSV» dello storico chiamate: il browser scarica il file con il cookie",
    }
}
inventory::submit! {
    PanelRoute {
        route: "GET /{tenant}/contacts/export",
        reason: "link «Esporta» della rubrica: il browser scarica il file con il cookie",
    }
}
inventory::submit! {
    PanelRoute {
        route: "POST /{tenant}/contacts/import",
        reason: "caricamento del file della rubrica dal pannello",
    }
}
inventory::submit! {
    PanelRoute {
        route: "GET /{tenant}/me/contacts/export",
        reason: "link «Esporta» dei contatti personali: il browser scarica il file con il cookie",
    }
}
inventory::submit! {
    PanelRoute {
        route: "POST /{tenant}/me/contacts/import",
        reason: "caricamento del file dei contatti personali dal pannello",
    }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Sounds, level: Level::Elenco, operation: "sounds.file", route: "GET /{tenant}/sounds/{name}/file" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Sounds, level: Level::Scrittura, operation: "sounds.upload", route: "PUT /{tenant}/sounds/{name}/file" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::CallRecordings, level: Level::Lettura, operation: "recordings.listen", route: "GET /{tenant}/recordings/{id}/audio" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::CallRecordings, level: Level::Lettura, operation: "recordings.download", route: "GET /{tenant}/recordings/{id}/download" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Voicemail, level: Level::Elenco, operation: "voicemail_boxes.messages.listen", route: "GET /{tenant}/voicemail-boxes/{number}/messages/{folder}/{index}/{id}/audio" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Voicemail, level: Level::Elenco, operation: "voicemail_boxes.messages.download", route: "GET /{tenant}/voicemail-boxes/{number}/messages/{folder}/{index}/{id}/download" }
}
inventory::submit! {
    PanelRoute {
        route: "GET /{tenant}/sounds/{name}/file",
        reason: "lettore dell'audio nella libreria: il browser apre il file con il cookie",
    }
}
inventory::submit! {
    PanelRoute {
        route: "PUT /{tenant}/sounds/{name}/file",
        reason: "caricamento multipart del file dell'audio dalla libreria del pannello",
    }
}
inventory::submit! {
    PanelRoute {
        route: "GET /{tenant}/recordings/{id}/audio",
        reason: "lettore delle registrazioni: il browser apre l'audio con il cookie e con Range",
    }
}
inventory::submit! {
    PanelRoute {
        route: "GET /{tenant}/recordings/{id}/download",
        reason: "link «Scarica» delle registrazioni: il browser scarica il file con il cookie",
    }
}
inventory::submit! {
    PanelRoute {
        route: "GET /{tenant}/voicemail-boxes/{number}/messages/{folder}/{index}/{id}/audio",
        reason: "lettore dei messaggi vocali: il browser apre l'audio con il cookie",
    }
}
inventory::submit! {
    PanelRoute {
        route: "GET /{tenant}/voicemail-boxes/{number}/messages/{folder}/{index}/{id}/download",
        reason: "link «Scarica» dei messaggi vocali: il browser scarica il file con il cookie",
    }
}

inventory::submit! {
    PanelRoute {
        route: "POST /platform/firmware",
        reason: "caricamento con XmlHttpRequest della pagina dei firmware (corpo grezzo, senza limite del corpo): il browser usa il cookie della piattaforma",
    }
}
inventory::submit! {
    PanelRoute {
        route: "GET /platform/backup/file/{nome}",
        reason: "link «Scarica» della pagina dei backup: il browser scarica il file con il cookie della piattaforma",
    }
}
inventory::submit! {
    PanelRoute {
        route: "POST /platform/firmware/check",
        reason: "controllo preventivo del caricamento dalla pagina dei firmware: il browser usa il cookie della piattaforma",
    }
}

/// Errore del servizio come lo legge il pannello: i 422 portano `field` e
/// `message` in JSON, il resto come le altre rotte del pannello.
struct PanelError(ServiceError);

impl From<ServiceError> for PanelError {
    fn from(error: ServiceError) -> Self {
        Self(error)
    }
}

impl IntoResponse for PanelError {
    fn into_response(self) -> Response {
        match self.0 {
            ServiceError::Invalid { field, message } => (
                StatusCode::UNPROCESSABLE_ENTITY,
                Json(json!({ "field": field, "message": message })),
            )
                .into_response(),
            other => other.into_response(),
        }
    }
}

/// Nome del file della rubrica: `rubrica-<slug>-<AAAAMMGG>.csv`.
pub(crate) fn shared_export_filename(tenant: &TenantContext) -> String {
    let date = jiff::Zoned::now().strftime("%Y%m%d");
    format!("rubrica-{}-{date}.csv", tenant.slug.as_str())
}

/// Nome del file dei contatti personali: `contatti-personali-<AAAAMMGG>.csv`.
pub(crate) fn personal_export_filename() -> String {
    let date = jiff::Zoned::now().strftime("%Y%m%d");
    format!("contatti-personali-{date}.csv")
}

/// Esito di un'importazione per il pannello: 422 con il rapporto se ha
/// errori e non è un'anteprima, altrimenti 200.
fn import_response(report: contacts::ImportReport, dry_run: bool) -> Response {
    let status = if import_rejected(&report, dry_run) {
        StatusCode::UNPROCESSABLE_ENTITY
    } else {
        StatusCode::OK
    };
    (status, Json(report)).into_response()
}

async fn shared_export(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant): Extension<TenantContext>,
    Extension(TenantUser(user)): Extension<TenantUser>,
    Query(query): Query<ExportQuery>,
) -> Result<Response, PanelError> {
    let bytes = contacts::export_csv(&state, &tenant, &user, &query.q).await?;
    Ok(csv_download(shared_export_filename(&tenant), bytes))
}

async fn shared_import(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant): Extension<TenantContext>,
    Extension(TenantUser(user)): Extension<TenantUser>,
    Query(query): Query<ImportQuery>,
    body: Bytes,
) -> Result<Response, PanelError> {
    let report =
        contacts::import_csv(&state, &tenant, &user, &body, query.mode, query.dry_run).await?;
    Ok(import_response(report, query.dry_run))
}

async fn personal_export(
    State(state): State<AppState>,
    Extension(tenant): Extension<TenantContext>,
    Extension(TenantUser(owner)): Extension<TenantUser>,
    Query(query): Query<ExportQuery>,
) -> Result<Response, PanelError> {
    let bytes = personal_contacts::export_csv(&state, &tenant, &owner, &owner, &query.q).await?;
    Ok(csv_download(personal_export_filename(), bytes))
}

async fn personal_import(
    State(state): State<AppState>,
    Extension(tenant): Extension<TenantContext>,
    Extension(TenantUser(owner)): Extension<TenantUser>,
    Query(query): Query<ImportQuery>,
    body: Bytes,
) -> Result<Response, PanelError> {
    let report = personal_contacts::import_csv(
        &state,
        &tenant,
        &owner,
        &owner,
        &body,
        query.mode,
        query.dry_run,
    )
    .await?;
    Ok(import_response(report, query.dry_run))
}

/// Numeri esterni completi nell'esportazione dello storico: lo stesso
/// permesso della ricerca del pannello.
const PERSONAL_DATA_LETTURA: RequiredPermission = RequiredPermission {
    module: Module::PersonalData,
    level: Level::Lettura,
};

/// Filtri dell'esportazione dello storico, come nella ricerca del pannello;
/// tutti facoltativi.
#[derive(Debug, Default, Deserialize)]
struct CdrExportQuery {
    #[serde(default)]
    number: String,
    #[serde(default)]
    from: String,
    #[serde(default)]
    to: String,
    #[serde(default)]
    direction: String,
    #[serde(default)]
    outcome: String,
}

fn invalid(field: &'static str, message: &str) -> ServiceError {
    ServiceError::Invalid {
        field,
        message: message.to_string(),
    }
}

/// Filtro dai parametri del pannello; il Paese e il permesso sui numeri li
/// mette il servizio.
fn cdr_filter(query: &CdrExportQuery) -> Result<CdrFilter, ServiceError> {
    let number = query.number.trim();
    let from = day_start(&query.from, false)
        .map_err(|()| invalid("from", "data non valida (AAAA-MM-GG)"))?;
    let to =
        day_start(&query.to, true).map_err(|()| invalid("to", "data non valida (AAAA-MM-GG)"))?;
    let direction = choice(&query.direction, &DIRECTIONS, |d| d.as_storage_str())
        .map_err(|()| invalid("direction", "direzione non valida"))?;
    let outcome = choice(&query.outcome, &OUTCOMES, |o| o.as_storage_str())
        .map_err(|()| invalid("outcome", "esito non valido"))?;
    Ok(CdrFilter {
        number: (!number.is_empty()).then(|| number.to_string()),
        numbers_allowed: false,
        default_country: String::new(),
        from,
        to,
        direction,
        outcome,
        extension: None,
    })
}

/// Nome del file: `registro-chiamate-<tenant>-<da>-<a>.csv`. Una data che il
/// filtro non dà diventa `tutto`; senza nessuna delle due il nome è
/// `registro-chiamate-<tenant>-tutto.csv`.
fn cdr_file_name(tenant: &str, query: &CdrExportQuery) -> String {
    let (from, to) = (query.from.trim(), query.to.trim());
    let range = match (from.is_empty(), to.is_empty()) {
        (true, true) => "tutto".to_string(),
        (true, false) => format!("tutto-{to}"),
        (false, true) => format!("{from}-tutto"),
        (false, false) => format!("{from}-{to}"),
    };
    format!("registro-chiamate-{tenant}-{range}.csv")
}

/// Esportazione CSV dello storico: le risposte d'errore sono quelle del
/// servizio, come prima.
async fn cdr_export(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant): Extension<TenantContext>,
    Extension(roles): Extension<EffectiveRoles>,
    elevated: Option<Extension<Elevated>>,
    Extension(TenantUser(user)): Extension<TenantUser>,
    Query(query): Query<CdrExportQuery>,
) -> Result<Response, ServiceError> {
    let elevated = elevated.is_some_and(|Extension(Elevated(value))| value);
    let numbers_visible = check_permission(&roles.0, elevated, PERSONAL_DATA_LETTURA).is_ok();
    let filter = cdr_filter(&query)?;
    let stream = cdr::export(&state, &tenant, filter, numbers_visible, &user).await?;
    let disposition = format!(
        "attachment; filename=\"{}\"",
        cdr_file_name(tenant.slug.as_str(), &query)
    );
    let disposition = HeaderValue::from_str(&disposition).map_err(ServiceError::internal)?;
    Ok((
        [
            (
                header::CONTENT_TYPE,
                HeaderValue::from_static("text/csv; charset=utf-8"),
            ),
            (header::CONTENT_DISPOSITION, disposition),
        ],
        Body::from_stream(stream),
    )
        .into_response())
}

// Nota: non si può estrarre `Path<String>` nelle rotte dei file: sono
// montate sotto `/{tenant}/…` (vedi `mount_with_tenant_prefix`), quindi ci
// sono sempre almeno due parametri di path catturati. `Path<String>` ne
// vuole esattamente uno e fallisce a runtime con 500 ("Wrong number of path
// arguments"); un piccolo struct con i soli campi che servono funziona con
// qualunque numero di parametri in più (`axum::extract::path::de` delega
// `deserialize_struct` a `deserialize_map`, ignorando le chiavi non usate).
#[derive(Debug, Deserialize)]
struct NamePath {
    name: String,
}

#[derive(Debug, Deserialize)]
struct IdPath {
    id: String,
}

/// Riga di un messaggio vocale: `{folder}/{index}/{id}`. Se a quell'indice
/// non c'è più quel messaggio il servizio risponde 409.
#[derive(Debug, Deserialize)]
struct MessagePath {
    number: String,
    folder: Folder,
    index: u32,
    id: String,
}

/// Margine del corpo multipart oltre il file: separatori e campi di testo.
const MULTIPART_OVERHEAD: usize = 64 * 1024;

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

/// Legge il campo `file` a pezzi e si ferma appena supera il limite.
async fn read_file_field(field: &mut Field<'_>) -> Result<Vec<u8>, ServiceError> {
    let mut bytes = Vec::new();
    while let Some(chunk) = field.chunk().await.map_err(multipart_error)? {
        if bytes.len() + chunk.len() > MAX_SOUND_BYTES {
            return Err(too_large());
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

/// Il campo `file` del modulo multipart; gli altri campi si ignorano.
async fn read_upload(mut multipart: Multipart) -> Result<Option<Vec<u8>>, ServiceError> {
    let mut file = None;
    while let Some(mut field) = multipart.next_field().await.map_err(multipart_error)? {
        if field.name() == Some("file") {
            file = Some(read_file_field(&mut field).await?);
        }
    }
    Ok(file)
}

/// Il file WAV dell'audio, per il lettore della libreria.
async fn sound_file(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant): Extension<TenantContext>,
    Path(NamePath { name }): Path<NamePath>,
) -> Result<Response, ServiceError> {
    let bytes = sounds::file(&state, &tenant, &name).await?;
    Ok((
        [
            (header::CONTENT_TYPE, "audio/wav"),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        ],
        bytes,
    )
        .into_response())
}

/// Sostituisce il file dell'audio con quello del modulo multipart (WAV o
/// MP3, convertito dal servizio); risponde con l'audio.
async fn sound_upload(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant): Extension<TenantContext>,
    Path(NamePath { name }): Path<NamePath>,
    headers: HeaderMap,
    multipart: Multipart,
) -> Result<Response, ServiceError> {
    check_declared_length(&headers)?;
    sounds::get(&state, &tenant, &name).await?;
    let file = read_upload(multipart)
        .await?
        .ok_or_else(|| ServiceError::Invalid {
            field: "file",
            message: "manca il file".to_string(),
        })?;
    let sound = sounds::upload(&state, &tenant, &name, file).await?;
    Ok(Json(sound).into_response())
}

/// Audio della registrazione: intero o a pezzi con `Range`; scaricato come
/// allegato. Il servizio scrive l'audit con l'utente.
async fn recording_audio(
    state: AppState,
    tenant: TenantContext,
    user: TenantUser,
    id: String,
    headers: HeaderMap,
    usage: AudioUse,
) -> Result<Response, ServiceError> {
    let RecordingAudio {
        file,
        len,
        filename,
    } = recordings::audio(&state, &tenant, &id, &user.0, usage).await?;
    let attachment = (usage == AudioUse::Download).then_some(filename.as_str());
    crate::audio_file::wav_response(file, len, headers.get(header::RANGE), attachment).await
}

async fn recording_listen(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant): Extension<TenantContext>,
    Extension(user): Extension<TenantUser>,
    headers: HeaderMap,
    Path(IdPath { id }): Path<IdPath>,
) -> Result<Response, ServiceError> {
    recording_audio(state, tenant, user, id, headers, AudioUse::Listen).await
}

async fn recording_download(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant): Extension<TenantContext>,
    Extension(user): Extension<TenantUser>,
    headers: HeaderMap,
    Path(IdPath { id }): Path<IdPath>,
) -> Result<Response, ServiceError> {
    recording_audio(state, tenant, user, id, headers, AudioUse::Download).await
}

/// Audio del messaggio vocale, solo con `PersonalData: Lettura` (403 senza
/// corpo altrimenti). Il servizio scrive l'audit con l'utente.
async fn message_audio(
    state: AppState,
    tenant: TenantContext,
    roles: EffectiveRoles,
    elevated: Option<Extension<Elevated>>,
    user: TenantUser,
    path: MessagePath,
    usage: AudioUse,
) -> Result<Response, ServiceError> {
    let elevated = elevated.is_some_and(|Extension(Elevated(value))| value);
    if check_permission(&roles.0, elevated, PERSONAL_DATA_LETTURA).is_err() {
        return Ok(StatusCode::FORBIDDEN.into_response());
    }
    let MessagePath {
        number,
        folder,
        index,
        id,
    } = path;
    let message = MessageRef { folder, index, id };
    let audio = voicemail::audio(&state, &tenant, &number, message, &user.0, usage).await?;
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

async fn message_listen(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant): Extension<TenantContext>,
    Extension(roles): Extension<EffectiveRoles>,
    Extension(user): Extension<TenantUser>,
    elevated: Option<Extension<Elevated>>,
    Path(path): Path<MessagePath>,
) -> Result<Response, ServiceError> {
    message_audio(state, tenant, roles, elevated, user, path, AudioUse::Listen).await
}

async fn message_download(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant): Extension<TenantContext>,
    Extension(roles): Extension<EffectiveRoles>,
    Extension(user): Extension<TenantUser>,
    elevated: Option<Extension<Elevated>>,
    Path(path): Path<MessagePath>,
) -> Result<Response, ServiceError> {
    message_audio(
        state,
        tenant,
        roles,
        elevated,
        user,
        path,
        AudioUse::Download,
    )
    .await
}

fn requiring(router: Router<AppState>, module: Module, level: Level) -> Router<AppState> {
    router.route_layer(axum::Extension(RequiredPermission { module, level }))
}

const MESSAGE: &str = "/voicemail-boxes/{number}/messages/{folder}/{index}/{id}";

/// Le sei rotte dei file di audio, registrazioni e messaggi vocali.
fn file_routes() -> Router<AppState> {
    let sound_read = requiring(
        Router::new().route("/sounds/{name}/file", get(sound_file)),
        Module::Sounds,
        Level::Elenco,
    );
    let sound_write = requiring(
        Router::new().route(
            "/sounds/{name}/file",
            put(sound_upload).layer(DefaultBodyLimit::max(MAX_SOUND_BYTES + MULTIPART_OVERHEAD)),
        ),
        Module::Sounds,
        Level::Scrittura,
    );
    let recordings = requiring(
        Router::new()
            .route("/recordings/{id}/audio", get(recording_listen))
            .route("/recordings/{id}/download", get(recording_download)),
        Module::CallRecordings,
        Level::Lettura,
    );
    let messages = requiring(
        Router::new()
            .route(&format!("{MESSAGE}/audio"), get(message_listen))
            .route(&format!("{MESSAGE}/download"), get(message_download)),
        Module::Voicemail,
        Level::Elenco,
    );
    sound_read
        .merge(sound_write)
        .merge(recordings)
        .merge(messages)
}

fn with_permission(router: Router<AppState>, level: Level) -> Router<AppState> {
    router.route_layer(axum::Extension(RequiredPermission {
        module: Module::Contacts,
        level,
    }))
}

/// Le undici rotte interne (rubrica, contatti personali, storico, file di
/// audio, registrazioni e messaggi vocali), con il prefisso del tenant e
/// l'autenticazione del pannello.
pub fn router(state: AppState) -> Router {
    let read = with_permission(
        Router::new().route("/contacts/export", get(shared_export)),
        Level::Lettura,
    );
    let write = with_permission(
        Router::new().route(
            "/contacts/import",
            post(shared_import).layer(DefaultBodyLimit::max(MAX_IMPORT_BYTES)),
        ),
        Level::Scrittura,
    );
    let personal = Router::new()
        .route("/me/contacts/export", get(personal_export))
        .route(
            "/me/contacts/import",
            post(personal_import).layer(DefaultBodyLimit::max(MAX_PERSONAL_IMPORT_BYTES)),
        );
    let history = Router::new()
        .route("/cdr/export", get(cdr_export))
        .route_layer(axum::Extension(RequiredPermission {
            module: Module::Cdr,
            level: Level::Lettura,
        }));
    crate::mount_with_tenant_prefix(
        read.merge(write)
            .merge(personal)
            .merge(history)
            .merge(file_routes()),
    )
    .layer(middleware::from_fn_with_state(
        state.clone(),
        crate::auth::authenticate_tenant_user,
    ))
    .layer(middleware::from_fn_with_state(
        state.clone(),
        crate::resolve_tenant,
    ))
    .with_state(state)
}

/// Il caricamento dei firmware e il controllo preventivo della pagina dei
/// firmware (spec 8a §17). Gli errori sono quelli del servizio, come prima.
fn upload_query(
    query: Result<Query<FirmwareUploadQuery>, axum::extract::rejection::QueryRejection>,
) -> Result<FirmwareUploadQuery, ServiceError> {
    query
        .map(|Query(query)| query)
        .map_err(|_| ServiceError::Malformed {
            field: "query",
            message: "parametri del caricamento non leggibili".to_string(),
        })
}

/// Controllo preventivo del caricamento, senza corpo: 204 o lo stesso stato
/// e lo stesso testo che il caricamento darebbe prima di leggere il corpo.
async fn firmware_check(
    State(state): State<AppState>,
    query: Result<Query<FirmwareCheckQuery>, axum::extract::rejection::QueryRejection>,
) -> Result<Response, ServiceError> {
    let Query(query) = query.map_err(|_| ServiceError::Malformed {
        field: "query",
        message: "parametri del caricamento non leggibili".to_string(),
    })?;
    let size = check_size(&query)?;
    firmware::check_upload(&state, upload_params(query.into_upload()), size).await?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

/// Corpo grezzo in streaming, dati nella query; il corpo non si legge se i
/// controlli preliminari falliscono (la pagina chiede prima
/// `POST /platform/firmware/check`).
async fn firmware_upload(
    State(state): State<AppState>,
    Extension(admin): Extension<PlatformAdminId>,
    Extension(ClientAddr(ip)): Extension<ClientAddr>,
    query: Result<Query<FirmwareUploadQuery>, axum::extract::rejection::QueryRejection>,
    headers: HeaderMap,
    body: Body,
) -> Result<Response, ServiceError> {
    let params = upload_params(upload_query(query)?);
    let declared = declared_length(&headers);
    let ctx = PlatformCtx {
        admin,
        ip: Some(ip),
    };
    let entry = firmware::upload(&state, &ctx, params, body, declared).await?;
    Ok((
        StatusCode::CREATED,
        Json(firmware::entry_row(&state, entry)),
    )
        .into_response())
}

/// Link «Scarica» della pagina dei backup (spec 8b §12): il file in
/// streaming, con gli errori in testo semplice come prima. Un `GET` passa
/// anche senza `ClientAddr`: l'audit `backup.download` resta senza IP.
async fn backup_download(
    State(state): State<AppState>,
    Extension(admin): Extension<PlatformAdminId>,
    client: Option<Extension<ClientAddr>>,
    Path(name): Path<String>,
) -> Result<Response, ServiceError> {
    let ctx = PlatformCtx {
        admin,
        ip: client.map(|Extension(ClientAddr(ip))| ip),
    };
    crate::backup::download::stream_backup(&state, &ctx, &name).await
}

/// Le rotte interne di piattaforma (caricamento e controllo dei firmware,
/// download dei backup), con la sessione della piattaforma e l'indirizzo
/// del client come le altre scritture di piattaforma (`require_client_addr`
/// lascia passare i `GET`). Il caricamento non ha `DefaultBodyLimit`: il
/// limite lo applica il servizio mentre legge.
pub fn platform_router(state: AppState) -> Router {
    Router::new()
        .route(
            "/platform/firmware",
            post(firmware_upload.layer(DefaultBodyLimit::disable())),
        )
        .route("/platform/firmware/check", post(firmware_check))
        .route("/platform/backup/file/{nome}", get(backup_download))
        .layer(middleware::from_fn(
            crate::platform_auth::require_client_addr,
        ))
        .layer(middleware::from_fn_with_state(
            state.clone(),
            crate::platform_auth::authenticate_platform_admin,
        ))
        .with_state(state)
}
