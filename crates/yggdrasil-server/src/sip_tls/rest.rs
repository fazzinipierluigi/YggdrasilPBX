//! REST di piattaforma `/platform/sip-tls` (spec §14.2), con la sessione di
//! piattaforma e `require_client_addr` come le altre rotte di piattaforma:
//! - `GET /platform/sip-tls` → `SipTlsStatus`;
//! - `PUT /platform/sip-tls` `{enabled, restart?}` → 200 con lo stato, 409
//!   (riferimenti dei tenant o riavvio da confermare), 422 (nessuna fonte o
//!   coppia non valida);
//! - `POST /platform/sip-tls/reload` → 200 con lo stato, 422 con l'errore
//!   della coppia.

use axum::extract::{Extension, State};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;

use crate::ClientAddr;
use crate::platform_auth::PlatformAdminId;
use crate::services::ServiceError;
use crate::services::security::PlatformCtx;
use crate::services::sip_tls::{self as service, SipTlsServiceError};
use crate::tenant::AppState;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct SetBody {
    enabled: bool,
    #[serde(default)]
    restart: bool,
}

fn ctx(admin: PlatformAdminId, ip: std::net::IpAddr) -> PlatformCtx {
    PlatformCtx {
        admin,
        ip: Some(ip),
    }
}

async fn get_status(State(state): State<AppState>) -> Result<Response, ServiceError> {
    Ok(Json(service::status(&state).await?).into_response())
}

async fn put_status(
    State(state): State<AppState>,
    Extension(admin): Extension<PlatformAdminId>,
    Extension(ClientAddr(ip)): Extension<ClientAddr>,
    Json(body): Json<SetBody>,
) -> Result<Response, SipTlsServiceError> {
    let status = service::set_enabled(&state, &ctx(admin, ip), body.enabled, body.restart).await?;
    Ok(Json(status).into_response())
}

async fn post_reload(
    State(state): State<AppState>,
    Extension(admin): Extension<PlatformAdminId>,
    Extension(ClientAddr(ip)): Extension<ClientAddr>,
) -> Result<Response, SipTlsServiceError> {
    let status = service::reload(&state, &ctx(admin, ip)).await?;
    Ok(Json(status).into_response())
}

/// Le rotte di piattaforma del SIP cifrato.
pub fn router(state: AppState) -> Router {
    Router::new()
        .route("/platform/sip-tls", get(get_status).put(put_status))
        .route("/platform/sip-tls/reload", post(post_reload))
        .layer(axum::middleware::from_fn(
            crate::security::rest::require_client_addr,
        ))
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            crate::platform_auth::authenticate_platform_admin,
        ))
        .with_state(state)
}
