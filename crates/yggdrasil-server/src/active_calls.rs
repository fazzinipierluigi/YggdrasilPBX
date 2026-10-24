//! API delle chiamate attive osservate via ARI (`AppState.active_calls`,
//! pubblicato da [`yggdrasil_ari::run_events`]):
//! - `GET /{tenant}/calls/active`: permesso `ActiveCalls: Elenco`, solo i
//!   canali del tenant;
//! - `GET /platform/calls/active`: sessione di piattaforma, tutti i canali,
//!   ciascuno con il suo tenant (`null` se non riconoscibile).
//!
//! Il tenant di un canale si ricava a ogni richiesta con
//! [`yggdrasil_ari::tenant_of`] e l'elenco aggiornato di TUTTI i tenant
//! registrati, qualunque stato (un tenant sospeso può avere ancora chiamate
//! in corso, che la piattaforma deve vedere con il loro tenant). Lo slug è
//! la parte dell'endpoint prima dell'ultimo `-`, accettata solo se uguale a
//! uno slug noto (vedi `tenant_of`).
//! Risposta `{"available": bool, "calls": [...]}`: con ARI non raggiungibile
//! `available` è `false` e `calls` vuoto (non disponibile, non "nessuna
//! chiamata"). Vedi `docs/superpowers/specs/2026-10-17-phase1-calls-design.md`.

use crate::tenant::{AppState, TenantContext};
use axum::extract::{Extension, State};
use axum::http::StatusCode;
use axum::routing::get;
use axum::{Json, Router};
use serde::Serialize;
use yggdrasil_acl::{Authorized, Level, Module, PermissionDeclaration, RequiredPermission};
use yggdrasil_ari::{ActiveCall, ActiveCalls, tenant_of};

inventory::submit! {
    PermissionDeclaration { module: Module::ActiveCalls, level: Level::Elenco, operation: "active_calls.list", route: "GET /{tenant}/calls/active" }
}

#[derive(Debug, Serialize)]
struct CallsResponse<T> {
    available: bool,
    calls: Vec<T>,
}

impl<T> CallsResponse<T> {
    fn unavailable() -> Self {
        Self {
            available: false,
            calls: Vec::new(),
        }
    }

    fn known(calls: Vec<T>) -> Self {
        Self {
            available: true,
            calls,
        }
    }
}

/// Elemento della vista di piattaforma: il canale più il suo tenant.
#[derive(Debug, Serialize)]
struct PlatformCallView {
    #[serde(flatten)]
    call: ActiveCall,
    tenant: Option<String>,
}

/// Copia dello stato corrente: il riferimento del `watch` non attraversa
/// gli `await`.
fn snapshot(state: &AppState) -> ActiveCalls {
    state.active_calls.borrow().clone()
}

async fn known_slugs(state: &AppState) -> Result<Vec<String>, StatusCode> {
    yggdrasil_db::list_tenant_slugs(&state.mongo)
        .await
        .map_err(|error| {
            tracing::error!("errore interno: {error}");
            StatusCode::INTERNAL_SERVER_ERROR
        })
}

/// Canali del tenant `tenant`: quelli il cui tenant, secondo
/// [`tenant_of`] sugli slug di tutti i tenant `slugs`, è esattamente
/// `tenant`. La stessa regola per le API REST e per la UI.
pub fn calls_of_tenant(calls: Vec<ActiveCall>, slugs: &[String], tenant: &str) -> Vec<ActiveCall> {
    calls
        .into_iter()
        .filter(|call| tenant_of(&call.name, slugs).as_deref() == Some(tenant))
        .collect()
}

/// Ogni canale con il suo tenant ([`tenant_of`] sugli slug di tutti i
/// tenant `slugs`; `None` se non riconoscibile), per la piattaforma.
pub fn calls_with_tenants(
    calls: Vec<ActiveCall>,
    slugs: &[String],
) -> Vec<(ActiveCall, Option<String>)> {
    calls
        .into_iter()
        .map(|call| {
            let tenant = tenant_of(&call.name, slugs);
            (call, tenant)
        })
        .collect()
}

async fn tenant_calls(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
) -> Result<Json<CallsResponse<ActiveCall>>, StatusCode> {
    let ActiveCalls::Known(calls) = snapshot(&state) else {
        return Ok(Json(CallsResponse::unavailable()));
    };
    let slugs = known_slugs(&state).await?;
    let own = calls_of_tenant(calls, &slugs, tenant_ctx.slug.as_str());
    Ok(Json(CallsResponse::known(own)))
}

async fn platform_calls(
    State(state): State<AppState>,
) -> Result<Json<CallsResponse<PlatformCallView>>, StatusCode> {
    let ActiveCalls::Known(calls) = snapshot(&state) else {
        return Ok(Json(CallsResponse::unavailable()));
    };
    let slugs = known_slugs(&state).await?;
    let views = calls_with_tenants(calls, &slugs)
        .into_iter()
        .map(|(call, tenant)| PlatformCallView { call, tenant })
        .collect();
    Ok(Json(CallsResponse::known(views)))
}

pub fn router(state: AppState) -> Router {
    let tenant_routes = Router::new()
        .route("/calls/active", get(tenant_calls))
        .route_layer(axum::Extension(RequiredPermission {
            module: Module::ActiveCalls,
            level: Level::Elenco,
        }));
    let tenant_routes = crate::mount_with_tenant_prefix(tenant_routes)
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            crate::auth::authenticate_tenant_user,
        ))
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            crate::resolve_tenant,
        ));

    let platform_routes = Router::new()
        .route("/platform/calls/active", get(platform_calls))
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            crate::platform_auth::authenticate_platform_admin,
        ));

    tenant_routes.merge(platform_routes).with_state(state)
}
