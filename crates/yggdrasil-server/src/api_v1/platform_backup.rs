//! Backup e ripristino della piattaforma nella v1 (Fase 4, pezzo 8b, spec
//! §9). Le rotte stanno in [`ROUTES`], montate da [`super::all_routes`]; il
//! `Doc` è unito da [`super::openapi`].
//!
//! Tutte le rotte vogliono la sola sessione della piattaforma ([`V1Platform`],
//! nessun 429). Le scritture costruiscono il `PlatformCtx` con l'IP del client
//! (`V1Platform::ctx_for_write`): senza `ClientAddr` sono 403. Il download è
//! una lettura: passa anche senza `ClientAddr` e l'audit `backup.download`
//! resta senza IP. Le regole e l'audit sono quelli di `services::backup`; gli
//! errori del servizio passano da [`backup_error`], che non lascia mai uscire
//! il testo del dominio (archivio, `age`, MongoDB, I/O): quello va nel log.
//! La chiave di recupero non esce mai da qui.

use super::error::ErrorBody;
use super::extract::{V1Json, V1Platform, V1Query};
use super::page::{ListQuery, ListResponse, paginate};
use super::{ApiError, V1Route};
use crate::ClientAddr;
use crate::backup::archive::is_valid_name;
use crate::backup::manifest::BackupKind;
use crate::backup::settings::{BackupSettings, Outcome};
use crate::platform_auth::PlatformAdminId;
use crate::services::ServiceError;
use crate::services::backup::{
    self as service, BackupFile, BackupSettingsPatch, BackupStatus, PlatformCtx, RestoreDone,
};
use crate::tenant::AppState;
use axum::Json;
use axum::body::Bytes;
use axum::extract::{Extension, Path, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, patch, post};
use serde::{Deserialize, Deserializer, Serialize};
use utoipa::{IntoParams, OpenApi, ToSchema};

/// Rotte del modulo.
pub const ROUTES: &[V1Route] = &[
    V1Route {
        method: "GET",
        path: "/api/v1/platform/backup",
        handler: || get(get_status),
    },
    V1Route {
        method: "GET",
        path: "/api/v1/platform/backup/settings",
        handler: || get(get_settings),
    },
    V1Route {
        method: "PATCH",
        path: "/api/v1/platform/backup/settings",
        handler: || patch(patch_settings),
    },
    V1Route {
        method: "POST",
        path: "/api/v1/platform/backup/run",
        handler: || post(run_backup),
    },
    V1Route {
        method: "GET",
        path: "/api/v1/platform/backup/files",
        handler: || get(list_files),
    },
    V1Route {
        method: "GET",
        path: "/api/v1/platform/backup/files/{name}",
        handler: || get(get_file),
    },
    V1Route {
        method: "DELETE",
        path: "/api/v1/platform/backup/files/{name}",
        handler: || axum::routing::delete(delete_file),
    },
    V1Route {
        method: "GET",
        path: "/api/v1/platform/backup/files/{name}/file",
        handler: || get(download_file),
    },
    V1Route {
        method: "POST",
        path: "/api/v1/platform/backup/files/{name}/restore",
        handler: || post(restore_file),
    },
];

platform!("GET /api/v1/platform/backup");
platform!("GET /api/v1/platform/backup/settings");
platform!("PATCH /api/v1/platform/backup/settings");
platform!("POST /api/v1/platform/backup/run");
platform!("GET /api/v1/platform/backup/files");
platform!("GET /api/v1/platform/backup/files/{name}");
platform!("DELETE /api/v1/platform/backup/files/{name}");
platform!("GET /api/v1/platform/backup/files/{name}/file");
platform!("POST /api/v1/platform/backup/files/{name}/restore");

/// Documento OpenAPI del modulo.
#[derive(OpenApi)]
#[openapi(
    paths(
        get_status,
        get_settings,
        patch_settings,
        run_backup,
        list_files,
        get_file,
        delete_file,
        download_file,
        restore_file
    ),
    components(schemas(
        BackupStatusView,
        LastRunView,
        BackupSettingsView,
        BackupSettingsPatchBody,
        BackupFileView,
        BackupRunView,
        RestoreBody,
        RestoreView,
        BackupKind
    ))
)]
pub struct Doc;

/// Messaggio del backup illeggibile (archivio danneggiato o cifrato con
/// un'altra chiave): il testo dell'archivio o di `age` va solo nel log.
pub const UNREADABLE: &str =
    "Il backup non si legge: file danneggiato o cifrato con un'altra chiave.";

/// Messaggio del nome di backup non valido, uguale su ogni rotta.
pub const INVALID_NAME: &str = "Il nome del backup non è valido.";

// --- Risorse, corpi e query ---

/// Esito dell'ultimo backup.
#[derive(Debug, Serialize, ToSchema)]
pub struct LastRunView {
    /// Inizio del backup (RFC 3339).
    #[schema(value_type = String, format = DateTime)]
    pub started_at: String,
    pub succeeded: bool,
    pub duration_ms: u64,
    /// Dimensione del file in byte, se scritto.
    pub size: Option<u64>,
    /// Nome del file, se scritto.
    pub file: Option<String>,
    /// Perché non è riuscito, con lo stesso testo del pannello.
    pub error: Option<String>,
}

impl From<Outcome> for LastRunView {
    fn from(outcome: Outcome) -> Self {
        Self {
            started_at: outcome.at.to_string(),
            succeeded: outcome.riuscito,
            duration_ms: outcome.durata_ms,
            size: outcome.dimensione,
            file: outcome.file,
            error: outcome.errore.as_deref().map(failure_text),
        }
    }
}

/// Stato dei backup. Impostazioni e file hanno le loro rotte.
#[derive(Debug, Serialize, ToSchema)]
pub struct BackupStatusView {
    /// Un amministratore ha confermato di aver salvato la chiave di recupero.
    pub recovery_key_saved: bool,
    /// Ultimo backup eseguito, se c'è.
    pub last_run: Option<LastRunView>,
    /// Prossimo backup pianificato (RFC 3339); `null` se non pianificati.
    #[schema(value_type = Option<String>, format = DateTime)]
    pub next_run_at: Option<String>,
    /// Backup interni disattivati: pianificati spenti e nessun backup.
    pub disabled: bool,
}

impl From<BackupStatus> for BackupStatusView {
    fn from(status: BackupStatus) -> Self {
        Self {
            recovery_key_saved: status.chiave_salvata,
            last_run: status.ultimo_esito.map(Into::into),
            next_run_at: status.prossimo.map(|at| at.to_string()),
            disabled: status.disabled,
        }
    }
}

/// Impostazioni dei backup.
#[derive(Debug, Serialize, ToSchema)]
pub struct BackupSettingsView {
    /// Backup pianificato ogni giorno.
    pub scheduled: bool,
    /// Ora locale del server, `HH:MM`.
    pub time: String,
    /// Backup pianificati da tenere (1-90).
    pub keep: u32,
    /// Messaggi delle segreterie nel backup.
    pub include_voicemail: bool,
}

impl From<BackupSettings> for BackupSettingsView {
    fn from(settings: BackupSettings) -> Self {
        Self {
            scheduled: settings.pianificato,
            time: settings.ora,
            keep: settings.conserva,
            include_voicemail: settings.includi_segreterie,
        }
    }
}

/// Un valore presente: `null` è un errore sul campo, non un campo assente.
fn non_null<'de, D: Deserializer<'de>, T: Deserialize<'de>>(
    deserializer: D,
) -> Result<Option<T>, D::Error> {
    T::deserialize(deserializer).map(Some)
}

/// Corpo del `PATCH` delle impostazioni: almeno un campo; un campo assente
/// resta com'è; `null` non è ammesso.
#[derive(Debug, Default, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct BackupSettingsPatchBody {
    /// Backup pianificato ogni giorno.
    #[serde(default, deserialize_with = "non_null")]
    pub scheduled: Option<bool>,
    /// Ora locale del server, `HH:MM`, da 00:00 a 23:59.
    #[serde(default, deserialize_with = "non_null")]
    pub time: Option<String>,
    /// Backup pianificati da tenere, da 1 a 90.
    #[serde(default, deserialize_with = "non_null")]
    pub keep: Option<u32>,
    /// Messaggi delle segreterie nel backup.
    #[serde(default, deserialize_with = "non_null")]
    pub include_voicemail: Option<bool>,
}

/// Un backup della cartella.
#[derive(Debug, Serialize, ToSchema)]
pub struct BackupFileView {
    pub name: String,
    /// `pianificato`, `manuale` o `prima_del_ripristino`; `null` se il file è
    /// illeggibile.
    pub kind: Option<BackupKind>,
    /// Creazione del backup (RFC 3339); `null` se il file è illeggibile.
    #[schema(value_type = Option<String>, format = DateTime)]
    pub created_at: Option<String>,
    /// Dimensione in byte.
    pub size: u64,
    /// Versione di Yggdrasil che l'ha scritto.
    pub version: Option<String>,
    /// Tenant contenuti.
    pub tenants: Vec<String>,
    /// Il backup contiene i messaggi delle segreterie.
    pub includes_voicemail: Option<bool>,
    /// Falso se il riepilogo manca e il file non si decifra.
    pub readable: bool,
}

impl From<BackupFile> for BackupFileView {
    fn from(file: BackupFile) -> Self {
        Self {
            name: file.nome,
            kind: file.tipo,
            created_at: file.creato.map(|at| at.to_string()),
            size: file.dimensione,
            version: file.versione,
            tenants: file.tenants,
            includes_voicemail: file.segreterie,
            readable: file.leggibile,
        }
    }
}

/// Backup avviato: il file compare in `…/backup/files` quando è scritto.
#[derive(Debug, Serialize, ToSchema)]
pub struct BackupRunView {
    pub name: String,
}

/// Corpo del ripristino di un tenant.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct RestoreBody {
    /// Slug del tenant da ripristinare, presente nel backup.
    pub tenant: String,
}

/// Ripristino riuscito.
#[derive(Debug, Serialize, ToSchema)]
pub struct RestoreView {
    pub tenant: String,
    /// Backup ripristinato.
    pub name: String,
    /// Backup dell'intero sistema fatto prima del ripristino.
    pub safety_backup: String,
    /// Avvisi del ripristino riuscito.
    pub warnings: Vec<String>,
}

impl From<RestoreDone> for RestoreView {
    fn from(done: RestoreDone) -> Self {
        Self {
            tenant: done.tenant,
            name: done.nome,
            safety_backup: done.backup_di_sicurezza,
            warnings: done.avvisi,
        }
    }
}

/// Query dell'elenco dei file.
#[derive(Debug, Clone, Default, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct BackupFilesQuery {
    /// Voci per pagina: da 1 a 200, predefinito 50.
    pub limit: Option<u32>,
    /// Cursore della pagina precedente (`next_cursor`).
    pub cursor: Option<String>,
    /// `pianificato`, `manuale` o `prima_del_ripristino`.
    pub kind: Option<String>,
}

// --- Errori ---

/// Testo del pannello per un `Failed` del servizio dei backup, con il nome
/// del backup di sicurezza al posto di `{}` dove serve.
fn failure_text(domain: &str) -> String {
    match yggdrasil_ui::backup::failure_message(domain) {
        (template, Some(name)) => template.replace("{}", &name),
        (template, None) => template.to_string(),
    }
}

fn backup_not_found() -> ApiError {
    ApiError::new(StatusCode::NOT_FOUND, "not_found", "Il backup non esiste.")
}

/// Campo della v1 di un campo del servizio dei backup.
fn v1_field(field: &'static str) -> &'static str {
    match field {
        "nome" => "name",
        "ora" => "time",
        "conserva" => "keep",
        "migrazioni" => "migrations",
        other => other,
    }
}

/// Errore del servizio dei backup nella v1 (spec 8b §17.2): `Failed` col
/// testo del pannello (503 se i backup non sono disponibili, 507 se manca lo
/// spazio, altrimenti 500 `operation_failed`); l'archivio illeggibile
/// (`Invalid` su `nome`, Ruling 5) 422 su `name` col testo fisso; gli altri
/// campi italiani del servizio sui campi della v1. Il resto alla mappatura
/// comune.
fn backup_error(error: ServiceError) -> ApiError {
    match error {
        ServiceError::Failed { message } => {
            let text = failure_text(&message);
            let (template, _) = yggdrasil_ui::backup::failure_message(&message);
            if template == yggdrasil_ui::backup::UNAVAILABLE {
                ApiError::new(StatusCode::SERVICE_UNAVAILABLE, "unavailable", text)
            } else if template == yggdrasil_ui::backup::NO_SPACE {
                ApiError::new(
                    StatusCode::INSUFFICIENT_STORAGE,
                    "insufficient_storage",
                    text,
                )
            } else {
                ApiError::operation_failed(text)
            }
        }
        ServiceError::Invalid {
            field: "nome",
            message,
        } => {
            tracing::warn!("ripristino rifiutato, {message}");
            ApiError::invalid_field("name", UNREADABLE)
        }
        // Nome non valido: lo stesso testo di `check_name` su ogni rotta.
        ServiceError::Malformed { field: "nome", .. } => {
            ApiError::invalid_field("name", INVALID_NAME)
        }
        ServiceError::Invalid { field, message } | ServiceError::Malformed { field, message } => {
            ApiError::invalid_field(v1_field(field), message)
        }
        ServiceError::NotFound => backup_not_found(),
        other => other.into(),
    }
}

/// Nome di backup valido, controllato prima di toccare il disco.
fn check_name(name: &str) -> Result<(), ApiError> {
    if is_valid_name(name) {
        Ok(())
    } else {
        Err(ApiError::invalid_field("name", INVALID_NAME))
    }
}

fn kind_of(text: &str) -> Option<BackupKind> {
    serde_json::from_value(serde_json::Value::String(text.to_string())).ok()
}

/// Chiave d'ordinamento dal più recente: i nomi validi sono ASCII
/// (lettere, cifre, `-`, `_`, `.`) e l'elenco va dal nome più grande al più
/// piccolo, quindi ogni carattere si rovescia (`0xA0 - c`) e `~`, più grande
/// di ogni carattere rovesciato, chiude la chiave (un nome che è l'inizio di
/// un altro viene dopo).
fn newest_first_key(name: &str) -> String {
    let mut key: String = name
        .bytes()
        .map(|byte| char::from(0xA0u8.wrapping_sub(byte)))
        .collect();
    key.push('~');
    key
}

/// Il contesto di una lettura: l'IP solo se c'è (`download`).
fn read_ctx(platform: &V1Platform, client: Option<&ClientAddr>) -> PlatformCtx {
    PlatformCtx {
        admin: PlatformAdminId(platform.admin_id.clone()),
        ip: client.map(|ClientAddr(ip)| *ip),
    }
}

/// Un corpo dove non ne va nessuno: 422.
fn reject_body(body: &Bytes) -> Result<(), ApiError> {
    if body.is_empty() {
        Ok(())
    } else {
        Err(ApiError::invalid_field(
            "body",
            "Questa operazione non vuole un corpo.",
        ))
    }
}

async fn files(state: &AppState) -> Result<Vec<BackupFile>, ApiError> {
    Ok(service::status(state).await.map_err(backup_error)?.file)
}

// --- Stato e impostazioni ---

/// Stato dei backup: chiave salvata, ultimo esito, prossimo pianificato.
#[utoipa::path(
    get, path = "/api/v1/platform/backup", tag = "platform",
    responses(
        (status = 200, body = BackupStatusView),
        (status = 401, body = ErrorBody),
        (status = 503, body = ErrorBody, description = "Backup non disponibili"),
    ),
    security(("platform_session" = []))
)]
pub async fn get_status(
    State(state): State<AppState>,
    _platform: V1Platform,
) -> Result<Json<BackupStatusView>, ApiError> {
    let status = service::status(&state).await.map_err(backup_error)?;
    Ok(Json(status.into()))
}

/// Impostazioni dei backup.
#[utoipa::path(
    get, path = "/api/v1/platform/backup/settings", tag = "platform",
    responses(
        (status = 200, body = BackupSettingsView),
        (status = 401, body = ErrorBody),
    ),
    security(("platform_session" = []))
)]
pub async fn get_settings(
    State(state): State<AppState>,
    _platform: V1Platform,
) -> Result<Json<BackupSettingsView>, ApiError> {
    Ok(Json(service::settings(&state).await?.into()))
}

/// Modifica le impostazioni: solo i campi presenti, validati prima di
/// scrivere; una voce d'audit `backup.settings`.
#[utoipa::path(
    patch, path = "/api/v1/platform/backup/settings", tag = "platform",
    request_body = BackupSettingsPatchBody,
    responses(
        (status = 200, body = BackupSettingsView),
        (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 422, body = ErrorBody),
    ),
    security(("platform_session" = []))
)]
pub async fn patch_settings(
    State(state): State<AppState>,
    platform: V1Platform,
    client: Option<Extension<ClientAddr>>,
    V1Json(body): V1Json<BackupSettingsPatchBody>,
) -> Result<Json<BackupSettingsView>, ApiError> {
    let ctx = platform.ctx_for_write(client.as_ref().map(|client| &client.0))?;
    let changes = BackupSettingsPatch {
        pianificato: body.scheduled,
        ora: body.time,
        conserva: body.keep,
        includi_segreterie: body.include_voicemail,
    };
    if changes == BackupSettingsPatch::default() {
        return Err(ApiError::invalid_field(
            "body",
            "Indica almeno un campo da cambiare.",
        ));
    }
    let saved = service::patch_settings(&state, &ctx, changes)
        .await
        .map_err(backup_error)?;
    Ok(Json(saved.into()))
}

/// Avvia un backup manuale, senza corpo: 202 con il nome del file, che
/// compare fra i file quando è scritto. Audit `backup.run`.
#[utoipa::path(
    post, path = "/api/v1/platform/backup/run", tag = "platform",
    responses(
        (status = 202, body = BackupRunView,
            headers(("Location" = String, description = "Il file del backup"))),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "Backup o ripristino già in corso"),
        (status = 422, body = ErrorBody),
        (status = 503, body = ErrorBody, description = "Backup non disponibili"),
    ),
    security(("platform_session" = []))
)]
pub async fn run_backup(
    State(state): State<AppState>,
    platform: V1Platform,
    client: Option<Extension<ClientAddr>>,
    body: Bytes,
) -> Result<Response, ApiError> {
    let ctx = platform.ctx_for_write(client.as_ref().map(|client| &client.0))?;
    reject_body(&body)?;
    let name = service::run_now(&state, &ctx).await.map_err(backup_error)?;
    let location = HeaderValue::from_str(&format!("/api/v1/platform/backup/files/{name}"))
        .map_err(|_| ApiError::internal())?;
    let mut response = (StatusCode::ACCEPTED, Json(BackupRunView { name })).into_response();
    response.headers_mut().insert(header::LOCATION, location);
    Ok(response)
}

// --- File ---

/// I file della cartella dei backup, dal più recente.
#[utoipa::path(
    get, path = "/api/v1/platform/backup/files", tag = "platform",
    params(BackupFilesQuery),
    responses(
        (status = 200, body = ListResponse<BackupFileView>),
        (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody),
        (status = 422, body = ErrorBody),
        (status = 503, body = ErrorBody, description = "Backup non disponibili"),
    ),
    security(("platform_session" = []))
)]
pub async fn list_files(
    State(state): State<AppState>,
    _platform: V1Platform,
    V1Query(query): V1Query<BackupFilesQuery>,
) -> Result<Json<ListResponse<BackupFileView>>, ApiError> {
    let kind = query
        .kind
        .as_deref()
        .map(|text| {
            kind_of(text)
                .ok_or_else(|| ApiError::invalid_field("kind", "Il valore di «kind» non è valido."))
        })
        .transpose()?;
    let mut rows: Vec<BackupFile> = files(&state)
        .await?
        .into_iter()
        .filter(|file| kind.is_none_or(|kind| file.tipo == Some(kind)))
        .collect();
    rows.sort_by_key(|file| newest_first_key(&file.nome));
    let page = ListQuery {
        limit: query.limit,
        cursor: query.cursor,
    };
    let page = paginate(rows, |file| newest_first_key(&file.nome), page)?;
    Ok(Json(ListResponse {
        items: page.items.into_iter().map(Into::into).collect(),
        next_cursor: page.next_cursor,
    }))
}

/// Un file della cartella dei backup.
#[utoipa::path(
    get, path = "/api/v1/platform/backup/files/{name}", tag = "platform",
    params(("name" = String, Path, description = "Nome del file del backup")),
    responses(
        (status = 200, body = BackupFileView),
        (status = 401, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 422, body = ErrorBody),
        (status = 503, body = ErrorBody, description = "Backup non disponibili"),
    ),
    security(("platform_session" = []))
)]
pub async fn get_file(
    State(state): State<AppState>,
    _platform: V1Platform,
    Path(name): Path<String>,
) -> Result<Json<BackupFileView>, ApiError> {
    check_name(&name)?;
    files(&state)
        .await?
        .into_iter()
        .find(|file| file.nome == name)
        .map(|file| Json(file.into()))
        .ok_or_else(backup_not_found)
}

/// Scarica un backup: il file cifrato in streaming, come allegato. Audit
/// `backup.download` (con l'IP se c'è).
#[utoipa::path(
    get, path = "/api/v1/platform/backup/files/{name}/file", tag = "platform",
    params(("name" = String, Path, description = "Nome del file del backup")),
    responses(
        (status = 200, description = "Il file del backup, cifrato",
            content_type = "application/octet-stream", body = Vec<u8>),
        (status = 401, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 422, body = ErrorBody),
        (status = 503, body = ErrorBody, description = "Backup non disponibili"),
    ),
    security(("platform_session" = []))
)]
pub async fn download_file(
    State(state): State<AppState>,
    platform: V1Platform,
    client: Option<Extension<ClientAddr>>,
    Path(name): Path<String>,
) -> Result<Response, ApiError> {
    let ctx = read_ctx(&platform, client.as_ref().map(|client| &client.0));
    crate::backup::download::stream_backup(&state, &ctx, &name)
        .await
        .map_err(backup_error)
}

/// Cancella un backup e il suo riepilogo. Audit `backup.delete`.
#[utoipa::path(
    delete, path = "/api/v1/platform/backup/files/{name}", tag = "platform",
    params(("name" = String, Path, description = "Nome del file del backup")),
    responses(
        (status = 204, description = "Backup cancellato"),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "Backup o ripristino già in corso"),
        (status = 422, body = ErrorBody),
        (status = 503, body = ErrorBody, description = "Backup non disponibili"),
    ),
    security(("platform_session" = []))
)]
pub async fn delete_file(
    State(state): State<AppState>,
    platform: V1Platform,
    client: Option<Extension<ClientAddr>>,
    Path(name): Path<String>,
) -> Result<StatusCode, ApiError> {
    let ctx = platform.ctx_for_write(client.as_ref().map(|client| &client.0))?;
    service::delete(&state, &ctx, &name)
        .await
        .map_err(backup_error)?;
    Ok(StatusCode::NO_CONTENT)
}

/// Ripristina un tenant dal backup. Prima si fa un backup di sicurezza
/// dell'intero sistema; la richiesta resta aperta per tutto il ripristino,
/// che arriva in fondo (o torna indietro) anche se il client chiude. Audit
/// `backup.restore.tenant`.
#[utoipa::path(
    post, path = "/api/v1/platform/backup/files/{name}/restore", tag = "platform",
    params(("name" = String, Path, description = "Nome del file del backup")),
    request_body = RestoreBody,
    responses(
        (status = 200, body = RestoreView),
        (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "Backup o ripristino già in corso"),
        (status = 422, body = ErrorBody),
        (status = 500, body = ErrorBody, description = "Ripristino non riuscito (`operation_failed`)"),
        (status = 503, body = ErrorBody, description = "Backup non disponibili"),
        (status = 507, body = ErrorBody, description = "Spazio insufficiente per il backup di sicurezza"),
    ),
    security(("platform_session" = []))
)]
pub async fn restore_file(
    State(state): State<AppState>,
    platform: V1Platform,
    client: Option<Extension<ClientAddr>>,
    Path(name): Path<String>,
    V1Json(body): V1Json<RestoreBody>,
) -> Result<Json<RestoreView>, ApiError> {
    let ctx = platform.ctx_for_write(client.as_ref().map(|client| &client.0))?;
    let done = service::restore_tenant(&state, &ctx, &name, &body.tenant)
        .await
        .map_err(backup_error)?;
    Ok(Json(done.into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn newest_first_key_reverses_the_names() {
        let mut names = vec![
            "yggdrasil-20200101-000000-manuale.yggbak",
            "yggdrasil-29990101-000000-manuale.yggbak",
            "yggdrasil-20261213-101010-prima_del_ripristino.yggbak",
            "yggdrasil-20261213-101010-manuale.yggbak",
        ];
        names.sort_by_key(|name| newest_first_key(name));
        let mut expected = names.clone();
        expected.sort_unstable_by(|a, b| b.cmp(a));
        assert_eq!(names, expected);
        // Un nome che è l'inizio di un altro viene dopo.
        assert!(newest_first_key("abc") < newest_first_key("ab"));
    }

    #[test]
    fn backup_error_never_shows_the_domain_text() {
        let error = backup_error(ServiceError::Invalid {
            field: "nome",
            message: "backup illeggibile: no matching keys found".to_string(),
        });
        assert_eq!(error.status, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(error.field, Some("name"));
        assert_eq!(error.message, UNREADABLE);
        let error = backup_error(ServiceError::Failed {
            message: "spazio insufficiente per il backup di sicurezza: servono 1 byte".to_string(),
        });
        assert_eq!(error.status, StatusCode::INSUFFICIENT_STORAGE);
        assert_eq!(error.code, "insufficient_storage");
        assert_eq!(error.message, yggdrasil_ui::backup::NO_SPACE);
        let error = backup_error(ServiceError::Failed {
            message: "backup non disponibili: errore di MongoDB".to_string(),
        });
        assert_eq!(error.status, StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(error.code, "unavailable");
        let error = backup_error(ServiceError::Failed {
            message: "errore di I/O: permesso negato".to_string(),
        });
        assert_eq!(error.code, "operation_failed");
        assert_eq!(error.message, yggdrasil_ui::backup::FAILED);
    }
}
