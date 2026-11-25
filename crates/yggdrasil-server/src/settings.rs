//! Rotte delle impostazioni del tenant esposte in REST: il fuso orario
//! (`/{tenant}/settings/timezone`) in cui si valutano gli orari, la lingua,
//! il server SMTP degli avvisi dei messaggi vocali (`…/settings/smtp`, la
//! password è solo in scrittura: la lettura porta `password_set`), la sua
//! prova (`POST …/settings/smtp/test`, l'esito senza il testo del server) e
//! il modello dell'email (`…/settings/email-template`). Il
//! permesso è quello che governa le impostazioni del tenant nel pannello
//! (modulo `Cdr`: `Lettura` per vederle, `Scrittura` per cambiarle; spec
//! `2026-11-09-phase2-routing-design.md`, decisione 6). Il cambio rigenera
//! la configurazione e notifica il reload.
//!
//! Errori: fuso sconosciuto → 422 con il messaggio di dominio.

use crate::services::ServiceError;
use crate::services::cdr as service;
use crate::services::settings::{self as email, SmtpInput};
use crate::tenant::{AppState, TenantContext};
use axum::extract::{Extension, Form, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use yggdrasil_acl::{Authorized, Level, Module, PermissionDeclaration, RequiredPermission};
use yggdrasil_telephony::settings::{EmailTemplate, SystemLanguage};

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

inventory::submit! {
    PermissionDeclaration { module: Module::Cdr, level: Level::Lettura, operation: "settings.smtp.read", route: "GET /{tenant}/settings/smtp" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Cdr, level: Level::Scrittura, operation: "settings.smtp.update", route: "PUT /{tenant}/settings/smtp" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Cdr, level: Level::Scrittura, operation: "settings.smtp.delete", route: "DELETE /{tenant}/settings/smtp" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Cdr, level: Level::Scrittura, operation: "settings.smtp.test", route: "POST /{tenant}/settings/smtp/test" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Cdr, level: Level::Lettura, operation: "settings.email_template.read", route: "GET /{tenant}/settings/email-template" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Cdr, level: Level::Scrittura, operation: "settings.email_template.update", route: "PUT /{tenant}/settings/email-template" }
}

async fn get_smtp(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
) -> Result<Response, ServiceError> {
    Ok(Json(email::smtp_get(&state, &tenant_ctx).await?).into_response())
}

async fn put_smtp(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
    Json(input): Json<SmtpInput>,
) -> Result<Response, ServiceError> {
    Ok(Json(email::smtp_set(&state, &tenant_ctx, input).await?).into_response())
}

async fn delete_smtp(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
) -> Result<Response, ServiceError> {
    email::smtp_clear(&state, &tenant_ctx).await?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

async fn test_smtp(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
) -> Result<Response, ServiceError> {
    Ok(Json(email::smtp_test(&state, &tenant_ctx).await?).into_response())
}

async fn get_email_template(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
) -> Result<Response, ServiceError> {
    Ok(Json(email::email_template_get(&state, &tenant_ctx).await?).into_response())
}

async fn put_email_template(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
    Json(template): Json<EmailTemplate>,
) -> Result<Response, ServiceError> {
    email::email_template_set(&state, &tenant_ctx, template).await?;
    Ok(StatusCode::OK.into_response())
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
            .route("/settings/language", get(get_language))
            .route("/settings/smtp", get(get_smtp))
            .route("/settings/email-template", get(get_email_template)),
        Level::Lettura,
    );
    let write = with_permission(
        Router::new()
            .route("/settings/timezone", axum::routing::put(put_timezone))
            .route("/settings/language", axum::routing::put(put_language))
            .route(
                "/settings/smtp",
                axum::routing::put(put_smtp).delete(delete_smtp),
            )
            .route("/settings/smtp/test", post(test_smtp))
            .route(
                "/settings/email-template",
                axum::routing::put(put_email_template),
            ),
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
