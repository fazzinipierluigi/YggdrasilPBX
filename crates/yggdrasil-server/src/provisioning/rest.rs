//! REST dei telefoni e del provisioning, in JSON (spec §10.1 e §10.2).
//!
//! Tenant (sessione del tenant, modulo `Phones`):
//! - `GET /{slug}/phones` (`Elenco`) → `[PhoneRow]`;
//! - `GET /{slug}/phones/models` (`Elenco`) → `[ModelRow]`, il catalogo;
//! - `POST /{slug}/phones` (`Scrittura`) `{mac, vendor, model, extension?,
//!   transport?, label?, extra_lines?, expansion_modules?, overrides?}` → 201
//!   con `PhoneDetail`; in `PUT` un campo nuovo assente tiene il salvato;
//! - `GET`/`PUT /{slug}/phones/{mac}/keys` (`Lettura`/`Scrittura`) →
//!   `PhoneKeysView`; corpo `{"mode": "inherit"}` o `{"mode": "custom",
//!   "keys": [...]}`;
//! - `GET /{slug}/phone-templates` (`Lettura`) → `[TemplateRow]`;
//! - `GET`/`PUT`/`DELETE /{slug}/phone-templates/{vendor}/{model}`
//!   (`Lettura`/`Scrittura`): 404 se non c'è, `PUT {"keys": [...]}` → il
//!   modello salvato, `DELETE` → 204;
//! - `GET /{slug}/phones/{mac}` (`Lettura`) → `PhoneDetail`;
//! - `PUT /{slug}/phones/{mac}` (`Scrittura`) → `PhoneDetail` (il `mac` del
//!   corpo è facoltativo e, se c'è, deve essere lo stesso);
//! - `DELETE /{slug}/phones/{mac}` (`Scrittura`) → 204;
//! - `GET /{slug}/phones/{mac}/preview` (`Lettura`) → `text/plain`, password
//!   e token mascherati; il file personalizzato del modello è applicato
//!   solo per `Scrittura` (con `Lettura` il file generato, Ruling 14);
//! - `GET /{slug}/provisioning` (`Lettura`) → `ProvisioningView`, con il
//!   token nell'URL solo per `Scrittura`;
//! - `PUT /{slug}/provisioning` (`Scrittura`) `{sip_host, resync_min,
//!   language, networks}`;
//! - `POST /{slug}/provisioning/token` (`Scrittura`), corpo facoltativo
//!   `{"immediate": bool}`;
//! - `GET /{slug}/provisioning/directory` (`Lettura`) →
//!   `DirectorySettingsView` (directory per i telefoni, pezzo 8), con il
//!   token negli URL d'esempio solo per `Scrittura` (altrimenti `<token>`);
//! - `PUT /{slug}/provisioning/directory` (`Scrittura`) `{enabled,
//!   extensions, shared, personal, max_entries, refresh_min,
//!   outside_prefix}` (sostituzione; un campo assente prende il
//!   predefinito) → `DirectorySettingsView`; 422 `{"field", "message"}`;
//! - `GET /{slug}/provisioning/unknown` (`Lettura`) → `[UnknownRow]`;
//! - `DELETE /{slug}/provisioning/unknown/{mac}` (`Scrittura`) → 204;
//! - `GET /{slug}/phone-files` (`Lettura`) → `[FileTemplateRow]`, senza
//!   sorgente;
//! - `GET`/`PUT`/`DELETE /{slug}/phone-files/{vendor}/{model}` (tutte
//!   `Scrittura`: la sorgente può contenere segreti): `PUT {mode, source}` →
//!   `{template, warnings}`, 422 `{"errors": [{"line", "message"}]}`;
//! - `POST /{slug}/phone-files/{vendor}/{model}/preview` (`Scrittura`)
//!   `{mode, source, mac?}` → `{text, errors, warnings}`;
//! - `GET /{slug}/firmware` (`Lettura`) → `[FirmwareRow]`;
//! - `PUT /{slug}/firmware/{vendor}/{model}` (`Scrittura`) `{"type":
//!   "platform" | "off"}` o `{"type": "version", "version": …}`.
//!
//! Piattaforma (sessione di piattaforma): `GET` e `PUT /platform/tftp` (vedi
//! `tftp::rest`); `GET` e `PUT
//! /platform/provisioning` `{public_url, sip_host, allow_plain_http}`; la
//! libreria dei firmware (spec del pezzo 3, §11.2): `GET /platform/firmware`
//! → `LibraryView`; `POST /platform/firmware?vendor=…&version=…&models=…&
//! file_name=…[&sha256=…][&note=…]` con il corpo grezzo → 201 (unica rotta
//! senza `DefaultBodyLimit`); `POST /platform/firmware/check?…&size=…`
//! senza corpo → 204 o gli stessi 409/413/422/507 del caricamento prima del
//! corpo (la pagina lo chiama prima di inviare il file); `PUT
//! /platform/firmware/{short_id}` `{models,
//! note}`; `DELETE /platform/firmware/{short_id}` → 204 o 409
//! `{"in_use_by": […]}`; `GET /platform/firmware/defaults`; `PUT
//! /platform/firmware/defaults/{vendor}/{model}` `{version | null}`.
//!
//! Codici: 201 creazione, 204 cancellazione, 404 MAC che non c'è, 409 MAC
//! già presente o interno pieno (con il testo), 422 validazione (per i tasti
//! `{"errors": [{"module", "index", "message"}]}`).

use crate::ClientAddr;
use crate::auth::TenantUser;
use crate::platform_auth::PlatformAdminId;
use crate::services::ServiceError;
use crate::services::firmware;
use crate::services::phones as service;
use crate::services::security::PlatformCtx;
use crate::tenant::{AppState, TenantContext};
use axum::body::{Body, Bytes};
use axum::extract::{DefaultBodyLimit, Extension, Path, Query, State};
use axum::handler::Handler;
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use serde::Deserialize;
use yggdrasil_acl::{
    Authorized, EffectiveRoles, Elevated, Level, Module, PermissionDeclaration, RequiredPermission,
    check_permission,
};
use yggdrasil_telephony::provisioning::{
    ExtraLine, Key, PhoneInput, PhoneOverrides, PlatformProvisioning, SettingsInput, Transport,
    Vendor,
};

inventory::submit! {
    PermissionDeclaration { module: Module::Phones, level: Level::Elenco, operation: "phones.list", route: "GET /{tenant}/phones" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Phones, level: Level::Scrittura, operation: "phones.create", route: "POST /{tenant}/phones" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Phones, level: Level::Elenco, operation: "phones.models", route: "GET /{tenant}/phones/models" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Phones, level: Level::Lettura, operation: "phones.keys.read", route: "GET /{tenant}/phones/{mac}/keys" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Phones, level: Level::Scrittura, operation: "phones.keys.update", route: "PUT /{tenant}/phones/{mac}/keys" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Phones, level: Level::Lettura, operation: "phone_templates.list", route: "GET /{tenant}/phone-templates" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Phones, level: Level::Lettura, operation: "phone_templates.read", route: "GET /{tenant}/phone-templates/{vendor}/{model}" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Phones, level: Level::Scrittura, operation: "phone_templates.update", route: "PUT /{tenant}/phone-templates/{vendor}/{model}" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Phones, level: Level::Scrittura, operation: "phone_templates.delete", route: "DELETE /{tenant}/phone-templates/{vendor}/{model}" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Phones, level: Level::Lettura, operation: "phones.read", route: "GET /{tenant}/phones/{mac}" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Phones, level: Level::Scrittura, operation: "phones.update", route: "PUT /{tenant}/phones/{mac}" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Phones, level: Level::Scrittura, operation: "phones.delete", route: "DELETE /{tenant}/phones/{mac}" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Phones, level: Level::Lettura, operation: "phones.preview", route: "GET /{tenant}/phones/{mac}/preview" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Phones, level: Level::Lettura, operation: "provisioning.read", route: "GET /{tenant}/provisioning" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Phones, level: Level::Scrittura, operation: "provisioning.update", route: "PUT /{tenant}/provisioning" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Phones, level: Level::Scrittura, operation: "provisioning.token.rotate", route: "POST /{tenant}/provisioning/token" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Phones, level: Level::Lettura, operation: "provisioning.directory.read", route: "GET /{tenant}/provisioning/directory" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Phones, level: Level::Scrittura, operation: "provisioning.directory.set", route: "PUT /{tenant}/provisioning/directory" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Phones, level: Level::Lettura, operation: "provisioning.unknown.list", route: "GET /{tenant}/provisioning/unknown" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Phones, level: Level::Scrittura, operation: "provisioning.unknown.delete", route: "DELETE /{tenant}/provisioning/unknown/{mac}" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Phones, level: Level::Lettura, operation: "phone_files.list", route: "GET /{tenant}/phone-files" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Phones, level: Level::Scrittura, operation: "phone_files.read", route: "GET /{tenant}/phone-files/{vendor}/{model}" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Phones, level: Level::Scrittura, operation: "phone_files.update", route: "PUT /{tenant}/phone-files/{vendor}/{model}" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Phones, level: Level::Scrittura, operation: "phone_files.delete", route: "DELETE /{tenant}/phone-files/{vendor}/{model}" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Phones, level: Level::Scrittura, operation: "phone_files.preview", route: "POST /{tenant}/phone-files/{vendor}/{model}/preview" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Phones, level: Level::Lettura, operation: "firmware.list", route: "GET /{tenant}/firmware" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Phones, level: Level::Scrittura, operation: "firmware.choice", route: "PUT /{tenant}/firmware/{vendor}/{model}" }
}

/// L'URL con il token solo con `Phones: Scrittura`.
const PHONES_SCRITTURA: RequiredPermission = RequiredPermission {
    module: Module::Phones,
    level: Level::Scrittura,
};

#[derive(Debug, Deserialize)]
struct MacPath {
    mac: String,
}

/// Corpo di creazione e modifica: trasporto `udp` se manca; il MAC può
/// mancare nella modifica (vale quello del percorso).
#[derive(Debug, Deserialize)]
struct PhoneBody {
    #[serde(default)]
    mac: Option<String>,
    vendor: Vendor,
    model: String,
    #[serde(default)]
    extension: Option<String>,
    #[serde(default)]
    transport: Transport,
    #[serde(default)]
    label: Option<String>,
    /// Assenti: in `PUT` tengono il salvato.
    #[serde(default)]
    extra_lines: Option<Vec<ExtraLine>>,
    #[serde(default)]
    expansion_modules: Option<u8>,
    #[serde(default)]
    overrides: Option<PhoneOverrides>,
}

#[derive(Debug, Deserialize)]
struct TemplatePath {
    vendor: String,
    model: String,
}

#[derive(Debug, Deserialize)]
struct TemplateBody {
    keys: Vec<Key>,
}

impl PhoneBody {
    fn into_input(self, path_mac: Option<&str>) -> PhoneInput {
        PhoneInput {
            mac: self
                .mac
                .or_else(|| path_mac.map(str::to_string))
                .unwrap_or_default(),
            vendor: self.vendor,
            model: self.model,
            extension: self.extension,
            transport: self.transport,
            label: self.label,
            extra_lines: self.extra_lines,
            expansion_modules: self.expansion_modules,
            overrides: self.overrides,
        }
    }
}

#[derive(Debug, Default, Deserialize)]
struct RotateBody {
    #[serde(default)]
    immediate: bool,
}

async fn list_phones(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant): Extension<TenantContext>,
) -> Result<Response, ServiceError> {
    Ok(Json(service::list(&state, &tenant).await?).into_response())
}

async fn list_models(_auth: Authorized) -> Response {
    Json(service::models()).into_response()
}

async fn get_keys(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant): Extension<TenantContext>,
    Path(MacPath { mac }): Path<MacPath>,
) -> Result<Response, ServiceError> {
    Ok(Json(service::keys(&state, &tenant, &mac).await?).into_response())
}

async fn put_keys(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant): Extension<TenantContext>,
    Extension(TenantUser(user)): Extension<TenantUser>,
    Path(MacPath { mac }): Path<MacPath>,
    Json(input): Json<service::KeysInput>,
) -> Result<Response, ServiceError> {
    Ok(Json(service::set_keys(&state, &tenant, &user, &mac, input).await?).into_response())
}

async fn list_templates(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant): Extension<TenantContext>,
) -> Result<Response, ServiceError> {
    Ok(Json(service::templates(&state, &tenant).await?).into_response())
}

async fn get_template(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant): Extension<TenantContext>,
    Path(TemplatePath { vendor, model }): Path<TemplatePath>,
) -> Result<Response, ServiceError> {
    match service::template(&state, &tenant, &vendor, &model).await? {
        Some(template) => Ok(Json(template).into_response()),
        None => Err(ServiceError::NotFound),
    }
}

async fn put_template(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant): Extension<TenantContext>,
    Extension(TenantUser(user)): Extension<TenantUser>,
    Path(TemplatePath { vendor, model }): Path<TemplatePath>,
    Json(body): Json<TemplateBody>,
) -> Result<Response, ServiceError> {
    let saved = service::put_template(&state, &tenant, &user, &vendor, &model, body.keys).await?;
    Ok(Json(saved).into_response())
}

async fn delete_template(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant): Extension<TenantContext>,
    Extension(TenantUser(user)): Extension<TenantUser>,
    Path(TemplatePath { vendor, model }): Path<TemplatePath>,
) -> Result<Response, ServiceError> {
    service::delete_template(&state, &tenant, &user, &vendor, &model).await?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

async fn create_phone(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant): Extension<TenantContext>,
    Extension(TenantUser(user)): Extension<TenantUser>,
    Json(body): Json<PhoneBody>,
) -> Result<Response, ServiceError> {
    let created = service::create(&state, &tenant, &user, body.into_input(None)).await?;
    Ok((StatusCode::CREATED, Json(created)).into_response())
}

async fn get_phone(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant): Extension<TenantContext>,
    Path(MacPath { mac }): Path<MacPath>,
) -> Result<Response, ServiceError> {
    Ok(Json(service::get(&state, &tenant, &mac).await?).into_response())
}

async fn update_phone(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant): Extension<TenantContext>,
    Extension(TenantUser(user)): Extension<TenantUser>,
    Path(MacPath { mac }): Path<MacPath>,
    Json(body): Json<PhoneBody>,
) -> Result<Response, ServiceError> {
    let input = body.into_input(Some(&mac));
    Ok(Json(service::update(&state, &tenant, &user, &mac, input).await?).into_response())
}

async fn delete_phone(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant): Extension<TenantContext>,
    Extension(TenantUser(user)): Extension<TenantUser>,
    Path(MacPath { mac }): Path<MacPath>,
) -> Result<Response, ServiceError> {
    service::delete(&state, &tenant, &user, &mac).await?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

async fn preview_phone(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant): Extension<TenantContext>,
    Extension(EffectiveRoles(roles)): Extension<EffectiveRoles>,
    elevated: Option<Extension<Elevated>>,
    Path(MacPath { mac }): Path<MacPath>,
) -> Result<Response, ServiceError> {
    // Il file personalizzato solo con `Scrittura` (Ruling 14): può contenere
    // segreti scritti a mano.
    let elevated = elevated.is_some_and(|Extension(Elevated(value))| value);
    let can_write = check_permission(&roles, elevated, PHONES_SCRITTURA).is_ok();
    let text = service::preview(&state, &tenant, &mac, can_write).await?;
    let mut response = text.into_response();
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/plain; charset=utf-8"),
    );
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    Ok(response)
}

async fn get_settings(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant): Extension<TenantContext>,
    Extension(EffectiveRoles(roles)): Extension<EffectiveRoles>,
    elevated: Option<Extension<Elevated>>,
) -> Result<Response, ServiceError> {
    let elevated = elevated.is_some_and(|Extension(Elevated(value))| value);
    let can_write = check_permission(&roles, elevated, PHONES_SCRITTURA).is_ok();
    let mut response = Json(service::settings(&state, &tenant, can_write).await?).into_response();
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    Ok(response)
}

async fn put_settings(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant): Extension<TenantContext>,
    Extension(TenantUser(user)): Extension<TenantUser>,
    Json(input): Json<SettingsInput>,
) -> Result<Response, ServiceError> {
    // La risposta porta l'URL con il token, come GET e la rotazione.
    let mut response =
        Json(service::save_settings(&state, &tenant, &user, input).await?).into_response();
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    Ok(response)
}

/// Corpo facoltativo: assente o vuoto vale `{"immediate": false}`.
async fn rotate_token(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant): Extension<TenantContext>,
    Extension(TenantUser(user)): Extension<TenantUser>,
    body: Bytes,
) -> Result<Response, ServiceError> {
    let body: RotateBody = if body.iter().all(u8::is_ascii_whitespace) {
        RotateBody::default()
    } else {
        serde_json::from_slice(&body).map_err(|error| ServiceError::Invalid {
            field: "immediate",
            message: format!("corpo non valido: {error}"),
        })?
    };
    let mut response =
        Json(service::rotate(&state, &tenant, &user, body.immediate).await?).into_response();
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    Ok(response)
}

async fn get_directory(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant): Extension<TenantContext>,
    Extension(EffectiveRoles(roles)): Extension<EffectiveRoles>,
    elevated: Option<Extension<Elevated>>,
) -> Result<Response, ServiceError> {
    let elevated = elevated.is_some_and(|Extension(Elevated(value))| value);
    let can_write = check_permission(&roles, elevated, PHONES_SCRITTURA).is_ok();
    let view = service::directory_settings(&state, &tenant, can_write).await?;
    let mut response = Json(view).into_response();
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    Ok(response)
}

/// 422 con il campo nel JSON (`{"field", "message"}`), come le altre
/// impostazioni con più campi (spec §13.1 del pezzo 8).
async fn put_directory(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant): Extension<TenantContext>,
    Extension(TenantUser(user)): Extension<TenantUser>,
    Json(input): Json<service::DirectorySettingsInput>,
) -> Response {
    match service::save_directory_settings(&state, &tenant, &user, input).await {
        Ok(view) => {
            let mut response = Json(view).into_response();
            response
                .headers_mut()
                .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
            response
        }
        Err(ServiceError::Invalid { field, message }) => (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(serde_json::json!({ "field": field, "message": message })),
        )
            .into_response(),
        Err(error) => error.into_response(),
    }
}

async fn list_unknown(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant): Extension<TenantContext>,
) -> Result<Response, ServiceError> {
    Ok(Json(service::unknown(&state, &tenant).await?).into_response())
}

async fn delete_unknown(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant): Extension<TenantContext>,
    Extension(TenantUser(user)): Extension<TenantUser>,
    Path(MacPath { mac }): Path<MacPath>,
) -> Result<Response, ServiceError> {
    service::delete_unknown(&state, &tenant, &user, &mac).await?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

/// Corpo dell'anteprima di un file personalizzato: `mac` assente o nullo =
/// il profilo d'esempio. `Debug` a mano: mai la sorgente.
#[derive(Deserialize)]
struct FilePreviewBody {
    mode: yggdrasil_telephony::provisioning::custom::TemplateMode,
    source: String,
    #[serde(default)]
    mac: Option<String>,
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

/// Risposte con la sorgente o con l'anteprima: mai in cache.
fn no_store(mut response: Response) -> Response {
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

async fn list_file_templates(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant): Extension<TenantContext>,
) -> Result<Response, ServiceError> {
    Ok(Json(service::file_templates(&state, &tenant).await?).into_response())
}

async fn get_file_template(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant): Extension<TenantContext>,
    Path(TemplatePath { vendor, model }): Path<TemplatePath>,
) -> Result<Response, ServiceError> {
    match service::file_template(&state, &tenant, &vendor, &model).await? {
        Some(template) => Ok(no_store(Json(template).into_response())),
        None => Err(ServiceError::NotFound),
    }
}

async fn put_file_template(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant): Extension<TenantContext>,
    Extension(TenantUser(user)): Extension<TenantUser>,
    Path(TemplatePath { vendor, model }): Path<TemplatePath>,
    Json(input): Json<service::FileTemplateInput>,
) -> Result<Response, ServiceError> {
    let saved = service::put_file_template(&state, &tenant, &user, &vendor, &model, input).await?;
    Ok(no_store(Json(saved).into_response()))
}

async fn delete_file_template(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant): Extension<TenantContext>,
    Extension(TenantUser(user)): Extension<TenantUser>,
    Path(TemplatePath { vendor, model }): Path<TemplatePath>,
) -> Result<Response, ServiceError> {
    service::delete_file_template(&state, &tenant, &user, &vendor, &model).await?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

async fn preview_file_template(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant): Extension<TenantContext>,
    Path(TemplatePath { vendor, model }): Path<TemplatePath>,
    Json(body): Json<FilePreviewBody>,
) -> Result<Response, ServiceError> {
    let mac =
        match body.mac.as_deref().map(str::trim).filter(|m| !m.is_empty()) {
            Some(mac) => Some(yggdrasil_telephony::provisioning::Mac::parse(mac).map_err(
                |_| ServiceError::Invalid {
                    field: "mac",
                    message: "MAC non valido".to_string(),
                },
            )?),
            None => None,
        };
    let input = service::FileTemplateInput {
        mode: body.mode,
        source: body.source,
    };
    let preview =
        service::preview_file_template(&state, &tenant, &vendor, &model, input, mac).await?;
    Ok(no_store(Json(preview).into_response()))
}

async fn list_firmware(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant): Extension<TenantContext>,
) -> Result<Response, ServiceError> {
    Ok(Json(service::firmware(&state, &tenant).await?).into_response())
}

async fn put_firmware_choice(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant): Extension<TenantContext>,
    Extension(TenantUser(user)): Extension<TenantUser>,
    Path(TemplatePath { vendor, model }): Path<TemplatePath>,
    Json(input): Json<service::FirmwareChoiceInput>,
) -> Result<Response, ServiceError> {
    let row = service::set_firmware_choice(&state, &tenant, &user, &vendor, &model, input).await?;
    Ok(Json(row).into_response())
}

async fn get_platform(State(state): State<AppState>) -> Result<Response, ServiceError> {
    Ok(Json(service::platform(&state).await?).into_response())
}

async fn put_platform(
    State(state): State<AppState>,
    Extension(admin): Extension<PlatformAdminId>,
    Extension(ClientAddr(ip)): Extension<ClientAddr>,
    Json(input): Json<PlatformProvisioning>,
) -> Result<Response, ServiceError> {
    let ctx = PlatformCtx {
        admin,
        ip: Some(ip),
    };
    service::save_platform(&state, &ctx, input).await?;
    Ok(Json(service::platform(&state).await?).into_response())
}

/// Query di `POST /platform/firmware`: tutto facoltativo qui, la
/// validazione (422) è del servizio.
#[derive(Debug, Default, Deserialize)]
struct FirmwareUploadQuery {
    vendor: Option<String>,
    version: Option<String>,
    models: Option<String>,
    file_name: Option<String>,
    sha256: Option<String>,
    note: Option<String>,
}

#[derive(Debug, Deserialize)]
struct FirmwarePath {
    short_id: String,
}

#[derive(Debug, Deserialize)]
struct FirmwareUpdateBody {
    models: Vec<String>,
    #[serde(default)]
    note: Option<String>,
}

#[derive(Debug, Deserialize)]
struct FirmwareDefaultBody {
    #[serde(default)]
    version: Option<String>,
}

fn platform_ctx(admin: PlatformAdminId, ip: std::net::IpAddr) -> PlatformCtx {
    PlatformCtx {
        admin,
        ip: Some(ip),
    }
}

async fn firmware_library(State(state): State<AppState>) -> Result<Response, ServiceError> {
    Ok(Json(firmware::library(&state).await?).into_response())
}

fn upload_params(query: FirmwareUploadQuery) -> firmware::UploadParams {
    firmware::UploadParams {
        vendor: query.vendor.unwrap_or_default(),
        version: query.version.unwrap_or_default(),
        models: query
            .models
            .unwrap_or_default()
            .split(',')
            .map(str::to_string)
            .collect(),
        file_name: query.file_name.unwrap_or_default(),
        sha256: query.sha256,
        note: query.note,
    }
}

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

/// Query di `POST /platform/firmware/check`: quella del caricamento più la
/// dimensione del file.
#[derive(Debug, Default, Deserialize)]
struct FirmwareCheckQuery {
    #[serde(flatten)]
    upload: FirmwareUploadQuery,
    size: Option<String>,
}

/// Controllo preventivo del caricamento, senza corpo (revisione finale,
/// I4): 204 o lo stesso stato e lo stesso testo che il caricamento
/// darebbe prima di leggere il corpo.
async fn firmware_check(
    State(state): State<AppState>,
    query: Result<Query<FirmwareCheckQuery>, axum::extract::rejection::QueryRejection>,
) -> Result<Response, ServiceError> {
    let Query(query) = query.map_err(|_| ServiceError::Malformed {
        field: "query",
        message: "parametri del caricamento non leggibili".to_string(),
    })?;
    let size = query
        .size
        .as_deref()
        .and_then(|size| size.trim().parse::<u64>().ok())
        .ok_or_else(|| ServiceError::Invalid {
            field: "size",
            message: "serve la dimensione del file in byte".to_string(),
        })?;
    firmware::check_upload(&state, upload_params(query.upload), size).await?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

/// Corpo grezzo in streaming, dati nella query (spec §9.1); il corpo non si
/// legge se i controlli preliminari falliscono (la pagina chiede prima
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
    let declared = headers
        .get(header::CONTENT_LENGTH)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<u64>().ok());
    let ctx = platform_ctx(admin, ip);
    let entry = firmware::upload(&state, &ctx, params, body, declared).await?;
    Ok((
        StatusCode::CREATED,
        Json(firmware::entry_row(&state, entry)),
    )
        .into_response())
}

async fn firmware_update(
    State(state): State<AppState>,
    Extension(admin): Extension<PlatformAdminId>,
    Extension(ClientAddr(ip)): Extension<ClientAddr>,
    Path(FirmwarePath { short_id }): Path<FirmwarePath>,
    Json(body): Json<FirmwareUpdateBody>,
) -> Result<Response, ServiceError> {
    let ctx = platform_ctx(admin, ip);
    let entry = firmware::update(&state, &ctx, &short_id, body.models, body.note).await?;
    Ok(Json(firmware::entry_row(&state, entry)).into_response())
}

async fn firmware_delete(
    State(state): State<AppState>,
    Extension(admin): Extension<PlatformAdminId>,
    Extension(ClientAddr(ip)): Extension<ClientAddr>,
    Path(FirmwarePath { short_id }): Path<FirmwarePath>,
) -> Result<Response, ServiceError> {
    firmware::delete(&state, &platform_ctx(admin, ip), &short_id).await?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

async fn firmware_defaults(State(state): State<AppState>) -> Result<Response, ServiceError> {
    Ok(Json(firmware::defaults(&state).await?).into_response())
}

async fn firmware_set_default(
    State(state): State<AppState>,
    Extension(admin): Extension<PlatformAdminId>,
    Extension(ClientAddr(ip)): Extension<ClientAddr>,
    Path(TemplatePath { vendor, model }): Path<TemplatePath>,
    Json(body): Json<FirmwareDefaultBody>,
) -> Result<Response, ServiceError> {
    let ctx = platform_ctx(admin, ip);
    let defaults = firmware::set_default(&state, &ctx, &vendor, &model, body.version).await?;
    Ok(Json(defaults).into_response())
}

fn tenant_router(state: AppState) -> Router {
    let list = Router::new()
        .route("/phones", get(list_phones))
        .route("/phones/models", get(list_models))
        .route_layer(axum::Extension(RequiredPermission {
            module: Module::Phones,
            level: Level::Elenco,
        }));
    let read = Router::new()
        .route("/phones/{mac}", get(get_phone))
        .route("/phones/{mac}/preview", get(preview_phone))
        .route("/phones/{mac}/keys", get(get_keys))
        .route("/phone-templates", get(list_templates))
        .route("/phone-templates/{vendor}/{model}", get(get_template))
        .route("/provisioning", get(get_settings))
        .route("/provisioning/unknown", get(list_unknown))
        .route("/provisioning/directory", get(get_directory))
        .route("/phone-files", get(list_file_templates))
        .route("/firmware", get(list_firmware))
        .route_layer(axum::Extension(RequiredPermission {
            module: Module::Phones,
            level: Level::Lettura,
        }));
    let write = Router::new()
        .route("/phones", post(create_phone))
        .route(
            "/phones/{mac}",
            axum::routing::put(update_phone).delete(delete_phone),
        )
        .route("/phones/{mac}/keys", axum::routing::put(put_keys))
        .route(
            "/phone-templates/{vendor}/{model}",
            axum::routing::put(put_template).delete(delete_template),
        )
        .route("/provisioning", axum::routing::put(put_settings))
        .route("/provisioning/token", post(rotate_token))
        .route("/provisioning/directory", axum::routing::put(put_directory))
        .route("/provisioning/unknown/{mac}", delete(delete_unknown))
        .route(
            "/phone-files/{vendor}/{model}",
            get(get_file_template)
                .put(put_file_template)
                .delete(delete_file_template),
        )
        .route(
            "/phone-files/{vendor}/{model}/preview",
            post(preview_file_template),
        )
        .route(
            "/firmware/{vendor}/{model}",
            axum::routing::put(put_firmware_choice),
        )
        .route_layer(axum::Extension(PHONES_SCRITTURA));
    crate::mount_with_tenant_prefix(list.merge(read).merge(write))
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

fn platform_router(state: AppState) -> Router {
    Router::new()
        .route(
            "/platform/provisioning",
            get(get_platform).put(put_platform),
        )
        .route(
            "/platform/firmware",
            get(firmware_library).post(firmware_upload.layer(DefaultBodyLimit::disable())),
        )
        .route("/platform/firmware/check", post(firmware_check))
        .route("/platform/firmware/defaults", get(firmware_defaults))
        .route(
            "/platform/firmware/defaults/{vendor}/{model}",
            axum::routing::put(firmware_set_default),
        )
        .route(
            "/platform/firmware/{short_id}",
            axum::routing::put(firmware_update).delete(firmware_delete),
        )
        .merge(crate::tftp::rest::platform_router())
        .layer(axum::middleware::from_fn(
            crate::security::rest::require_client_addr,
        ))
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            crate::platform_auth::authenticate_platform_admin,
        ))
        .with_state(state)
}

/// Le rotte del tenant e di piattaforma.
pub fn router(state: AppState) -> Router {
    tenant_router(state.clone()).merge(platform_router(state))
}
