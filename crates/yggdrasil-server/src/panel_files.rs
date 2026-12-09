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
//!   streaming, oltre 100.000 righe 422, voce d'audit `cdr.export`.
//!
//! Le risposte sono quelle di prima: errori di validazione 422 con `field` e
//! `message`, importazione con errori 422 con il rapporto, oltre il limite
//! 413. Ogni rotta è dichiarata come [`PanelRoute`] accanto alla sua
//! `PermissionDeclaration` o `SelfRoute`.

use crate::auth::TenantUser;
use crate::services::ServiceError;
use crate::services::{cdr, contacts, personal_contacts};
use crate::tenant::{AppState, TenantContext};
use crate::ui_cdr::{DIRECTIONS, OUTCOMES, choice, day_start};
use axum::body::{Body, Bytes};
use axum::extract::{DefaultBodyLimit, Extension, Query, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router, middleware};
use serde::Deserialize;
use serde_json::json;
use yggdrasil_acl::{
    Authorized, EffectiveRoles, Elevated, Level, Module, PanelRoute, PermissionDeclaration,
    RequiredPermission, SelfRoute, check_permission,
};
use yggdrasil_telephony::cdr::store::CdrFilter;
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

fn with_permission(router: Router<AppState>, level: Level) -> Router<AppState> {
    router.route_layer(axum::Extension(RequiredPermission {
        module: Module::Contacts,
        level,
    }))
}

/// Le cinque rotte interne (rubrica, contatti personali, storico), con il
/// prefisso del tenant e l'autenticazione del pannello.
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
    crate::mount_with_tenant_prefix(read.merge(write).merge(personal).merge(history))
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
