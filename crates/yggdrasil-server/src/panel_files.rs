//! Rotte interne del pannello (spec Fase 4 §12): i file che il browser apre
//! o carica direttamente, fuori dalla v1. Restano dove erano, con la sola
//! sessione del cookie ([`crate::auth::authenticate_tenant_user`] dopo
//! [`crate::resolve_tenant`]: un Bearer qui non vale mai) e i permessi di
//! prima, sugli stessi servizi della v1:
//!
//! - `GET /{tenant}/contacts/export` e `POST /{tenant}/contacts/import`
//!   (rubrica, `Contacts: Lettura` e `Scrittura`);
//! - `GET /{tenant}/me/contacts/export` e `POST /{tenant}/me/contacts/import`
//!   (contatti personali, solo sui propri dati).
//!
//! Le risposte sono quelle di prima: errori di validazione 422 con `field` e
//! `message`, importazione con errori 422 con il rapporto, oltre il limite
//! 413. Ogni rotta è dichiarata come [`PanelRoute`] accanto alla sua
//! `PermissionDeclaration` o `SelfRoute`.

use crate::auth::TenantUser;
use crate::services::ServiceError;
use crate::services::{contacts, personal_contacts};
use crate::tenant::{AppState, TenantContext};
use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, Extension, Query, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router, middleware};
use serde::Deserialize;
use serde_json::json;
use yggdrasil_acl::{
    Authorized, Level, Module, PanelRoute, PermissionDeclaration, RequiredPermission, SelfRoute,
};
use yggdrasil_telephony::contacts::{ImportMode, MAX_IMPORT_BYTES, MAX_PERSONAL_IMPORT_BYTES};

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

#[derive(Debug, Deserialize)]
struct ExportQuery {
    #[serde(default)]
    q: String,
}

#[derive(Debug, Deserialize)]
struct ImportQuery {
    mode: ImportMode,
    #[serde(default)]
    dry_run: bool,
}

/// File CSV scaricato dal browser con il nome `filename`.
fn csv_download(filename: String, bytes: Vec<u8>) -> Response {
    (
        [
            (header::CONTENT_TYPE, "text/csv; charset=utf-8".to_string()),
            (
                header::CONTENT_DISPOSITION,
                format!("attachment; filename=\"{filename}\""),
            ),
        ],
        bytes,
    )
        .into_response()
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
    let status = if !dry_run && !report.errors.is_empty() {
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
    let bytes = personal_contacts::export_csv(&state, &tenant, &owner, &query.q).await?;
    Ok(csv_download(personal_export_filename(), bytes))
}

async fn personal_import(
    State(state): State<AppState>,
    Extension(tenant): Extension<TenantContext>,
    Extension(TenantUser(owner)): Extension<TenantUser>,
    Query(query): Query<ImportQuery>,
    body: Bytes,
) -> Result<Response, PanelError> {
    let report =
        personal_contacts::import_csv(&state, &tenant, &owner, &body, query.mode, query.dry_run)
            .await?;
    Ok(import_response(report, query.dry_run))
}

fn with_permission(router: Router<AppState>, level: Level) -> Router<AppState> {
    router.route_layer(axum::Extension(RequiredPermission {
        module: Module::Contacts,
        level,
    }))
}

/// Le quattro rotte interne di rubrica e contatti personali, con il prefisso
/// del tenant e l'autenticazione del pannello.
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
    crate::mount_with_tenant_prefix(read.merge(write).merge(personal))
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
