//! REST dei telefoni e del provisioning, in JSON (spec §10.1 e §10.2).
//!
//! Tenant (sessione del tenant, modulo `Phones`):
//! - `GET /{slug}/phones` (`Elenco`) → `[PhoneRow]`;
//! - `POST /{slug}/phones` (`Scrittura`) `{mac, vendor, model, extension?,
//!   transport?, label?}` → 201 con `PhoneDetail`;
//! - `GET /{slug}/phones/{mac}` (`Lettura`) → `PhoneDetail`;
//! - `PUT /{slug}/phones/{mac}` (`Scrittura`) → `PhoneDetail` (il `mac` del
//!   corpo è facoltativo e, se c'è, deve essere lo stesso);
//! - `DELETE /{slug}/phones/{mac}` (`Scrittura`) → 204;
//! - `GET /{slug}/phones/{mac}/preview` (`Lettura`) → `text/plain`, password
//!   e token mascherati;
//! - `GET /{slug}/provisioning` (`Lettura`) → `ProvisioningView`, con il
//!   token nell'URL solo per `Scrittura`;
//! - `PUT /{slug}/provisioning` (`Scrittura`) `{sip_host, resync_min,
//!   language, networks}`;
//! - `POST /{slug}/provisioning/token` (`Scrittura`), corpo facoltativo
//!   `{"immediate": bool}`;
//! - `GET /{slug}/provisioning/unknown` (`Lettura`) → `[UnknownRow]`;
//! - `DELETE /{slug}/provisioning/unknown/{mac}` (`Scrittura`) → 204.
//!
//! Piattaforma (sessione di piattaforma): `GET` e `PUT
//! /platform/provisioning` `{public_url, sip_host, allow_plain_http}`.
//!
//! Codici: 201 creazione, 204 cancellazione, 404 MAC che non c'è, 409 MAC
//! già presente o interno pieno (con il testo), 422 validazione.

use crate::ClientAddr;
use crate::auth::TenantUser;
use crate::platform_auth::PlatformAdminId;
use crate::services::ServiceError;
use crate::services::phones as service;
use crate::services::security::PlatformCtx;
use crate::tenant::{AppState, TenantContext};
use axum::body::Bytes;
use axum::extract::{Extension, Path, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use serde::Deserialize;
use yggdrasil_acl::{
    Authorized, EffectiveRoles, Elevated, Level, Module, PermissionDeclaration, RequiredPermission,
    check_permission,
};
use yggdrasil_telephony::provisioning::{
    PhoneInput, PlatformProvisioning, SettingsInput, Transport, Vendor,
};

inventory::submit! {
    PermissionDeclaration { module: Module::Phones, level: Level::Elenco, operation: "phones.list", route: "GET /{tenant}/phones" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Phones, level: Level::Scrittura, operation: "phones.create", route: "POST /{tenant}/phones" }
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
    PermissionDeclaration { module: Module::Phones, level: Level::Lettura, operation: "provisioning.unknown.list", route: "GET /{tenant}/provisioning/unknown" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Phones, level: Level::Scrittura, operation: "provisioning.unknown.delete", route: "DELETE /{tenant}/provisioning/unknown/{mac}" }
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
            extra_lines: None,
            expansion_modules: None,
            overrides: None,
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
    Path(MacPath { mac }): Path<MacPath>,
) -> Result<Response, ServiceError> {
    let text = service::preview(&state, &tenant, &mac).await?;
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

fn tenant_router(state: AppState) -> Router {
    let list = Router::new()
        .route("/phones", get(list_phones))
        .route_layer(axum::Extension(RequiredPermission {
            module: Module::Phones,
            level: Level::Elenco,
        }));
    let read = Router::new()
        .route("/phones/{mac}", get(get_phone))
        .route("/phones/{mac}/preview", get(preview_phone))
        .route("/provisioning", get(get_settings))
        .route("/provisioning/unknown", get(list_unknown))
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
        .route("/provisioning", axum::routing::put(put_settings))
        .route("/provisioning/token", post(rotate_token))
        .route("/provisioning/unknown/{mac}", delete(delete_unknown))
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
