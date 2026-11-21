//! Rotte delle impostazioni del tenant esposte in REST: per ora il fuso
//! orario (`/{tenant}/settings/timezone`) in cui si valutano gli orari. Il
//! permesso è quello che governa le impostazioni del tenant nel pannello
//! (modulo `Cdr`: `Lettura` per vederle, `Scrittura` per cambiarle; spec
//! `2026-11-09-phase2-routing-design.md`, decisione 6). Il cambio rigenera
//! la configurazione e notifica il reload.
//!
//! Errori: fuso sconosciuto → 422 con il messaggio di dominio.

use crate::services::ServiceError;
use crate::services::cdr as service;
use crate::tenant::{AppState, TenantContext};
use axum::extract::{Extension, Form, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use yggdrasil_acl::{Authorized, Level, Module, PermissionDeclaration, RequiredPermission};
use yggdrasil_telephony::settings::SystemLanguage;

inventory::submit! {
    PermissionDeclaration { module: Module::Cdr, level: Level::Lettura, operation: "settings.timezone.read", route: "GET /{tenant}/settings/timezone" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Cdr, level: Level::Scrittura, operation: "settings.timezone.update", route: "PUT /{tenant}/settings/timezone" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Cdr, level: Level::Lettura, operation: "settings.language.read", route: "GET /{tenant}/settings/language" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Cdr, level: Level::Scrittura, operation: "settings.language.update", route: "PUT /{tenant}/settings/language" }
}

/// Corpo della lettura e campo del form della modifica: `it` o `en`.
#[derive(Debug, Serialize, Deserialize)]
struct Language {
    language: SystemLanguage,
}

async fn get_language(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
) -> Result<Response, ServiceError> {
    let settings = service::settings_get(&state, &tenant_ctx).await?;
    Ok(Json(Language {
        language: settings.language,
    })
    .into_response())
}

async fn put_language(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
    Form(form): Form<Language>,
) -> Result<Response, ServiceError> {
    service::set_language(&state, &tenant_ctx, form.language).await?;
    Ok(StatusCode::OK.into_response())
}

/// Corpo della lettura e campo del form della modifica: nome IANA.
#[derive(Debug, Serialize, Deserialize)]
struct Timezone {
    timezone: String,
}

async fn get_timezone(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
) -> Result<Response, ServiceError> {
    let settings = service::settings_get(&state, &tenant_ctx).await?;
    Ok(Json(Timezone {
        timezone: settings.timezone,
    })
    .into_response())
}

async fn put_timezone(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
    Form(form): Form<Timezone>,
) -> Result<Response, ServiceError> {
    service::set_timezone(&state, &tenant_ctx, &form.timezone).await?;
    Ok(StatusCode::OK.into_response())
}

fn with_permission(router: Router<AppState>, level: Level) -> Router<AppState> {
    router.route_layer(axum::Extension(RequiredPermission {
        module: Module::Cdr,
        level,
    }))
}

pub fn router(state: AppState) -> Router {
    let read = with_permission(
        Router::new()
            .route("/settings/timezone", get(get_timezone))
            .route("/settings/language", get(get_language)),
        Level::Lettura,
    );
    let write = with_permission(
        Router::new()
            .route("/settings/timezone", axum::routing::put(put_timezone))
            .route("/settings/language", axum::routing::put(put_language)),
        Level::Scrittura,
    );

    crate::mount_with_tenant_prefix(read.merge(write))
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
