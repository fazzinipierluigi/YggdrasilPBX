//! Rotta REST del registro chiamate: `GET /{tenant}/cdr/export`, esportazione
//! CSV della ricerca (spec `2026-11-30-phase2-recordings-design.md`, §8).
//!
//! Permesso `Cdr: Lettura`. I parametri sono quelli della ricerca del
//! pannello: `number`, `from` e `to` (`AAAA-MM-GG`, entrambi compresi),
//! `direction` e `outcome` (i valori salvati nei record). I numeri e i nomi esterni sono
//! censurati come nel pannello: completi solo con `PersonalData: Lettura`.
//! Il file si genera in streaming; oltre 100.000 righe la risposta è 422 e
//! non parte nulla. Ogni esportazione scrive una voce di audit.

use crate::auth::TenantUser;
use crate::services::ServiceError;
use crate::services::cdr as service;
use crate::tenant::{AppState, TenantContext};
use crate::ui_cdr::{DIRECTIONS, OUTCOMES, choice, day_start};
use axum::Router;
use axum::body::Body;
use axum::extract::{Extension, Query, State};
use axum::http::{HeaderValue, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use futures::StreamExt;
use serde::Deserialize;
use std::convert::Infallible;
use yggdrasil_acl::{
    Authorized, EffectiveRoles, Elevated, Level, Module, PermissionDeclaration, RequiredPermission,
    check_permission,
};
use yggdrasil_telephony::cdr::store::CdrFilter;

inventory::submit! {
    PermissionDeclaration { module: Module::Cdr, level: Level::Lettura, operation: "cdr.export", route: "GET /{tenant}/cdr/export" }
}

/// Numeri esterni completi: lo stesso permesso della ricerca del pannello.
const PERSONAL_DATA_LETTURA: RequiredPermission = RequiredPermission {
    module: Module::PersonalData,
    level: Level::Lettura,
};

/// Parametri della ricerca; tutti facoltativi.
#[derive(Debug, Default, Deserialize)]
struct ExportQuery {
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

/// Filtro dai parametri; il Paese e il permesso sui numeri li mette il
/// servizio.
fn filter(query: &ExportQuery) -> Result<CdrFilter, ServiceError> {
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
fn file_name(tenant: &str, query: &ExportQuery) -> String {
    let (from, to) = (query.from.trim(), query.to.trim());
    let range = match (from.is_empty(), to.is_empty()) {
        (true, true) => "tutto".to_string(),
        (true, false) => format!("tutto-{to}"),
        (false, true) => format!("{from}-tutto"),
        (false, false) => format!("{from}-{to}"),
    };
    format!("registro-chiamate-{tenant}-{range}.csv")
}

async fn export_handler(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
    Extension(roles): Extension<EffectiveRoles>,
    elevated: Option<Extension<Elevated>>,
    Extension(user): Extension<TenantUser>,
    Query(query): Query<ExportQuery>,
) -> Result<Response, ServiceError> {
    let elevated = elevated.is_some_and(|Extension(Elevated(value))| value);
    let numbers_visible = check_permission(&roles.0, elevated, PERSONAL_DATA_LETTURA).is_ok();
    let filter = filter(&query)?;
    let stream = service::export(&state, &tenant_ctx, filter, numbers_visible, &user.0).await?;
    let disposition = format!(
        "attachment; filename=\"{}\"",
        file_name(tenant_ctx.slug.as_str(), &query)
    );
    let disposition = HeaderValue::from_str(&disposition).map_err(ServiceError::internal)?;
    let body = Body::from_stream(stream.map(Ok::<_, Infallible>));
    Ok((
        [
            (
                header::CONTENT_TYPE,
                HeaderValue::from_static("text/csv; charset=utf-8"),
            ),
            (header::CONTENT_DISPOSITION, disposition),
        ],
        body,
    )
        .into_response())
}

pub fn router(state: AppState) -> Router {
    let read = Router::new()
        .route("/cdr/export", get(export_handler))
        .route_layer(axum::Extension(RequiredPermission {
            module: Module::Cdr,
            level: Level::Lettura,
        }));
    crate::mount_with_tenant_prefix(read)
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
