//! REST di piattaforma `/platform/tftp` (spec §12.1), con la sessione di
//! piattaforma e `require_client_addr` come `/platform/provisioning` (i due
//! strati li mette il router che le monta):
//! - `GET /platform/tftp` → `{enabled, port, status: {listening, error,
//!   since, transfers, refused_untrusted}}`;
//! - `PUT /platform/tftp` `{enabled, port?}` → 200 con la stessa vista, 422
//!   (porta fuori da 1024-65535, 5060 o 5061).

use crate::ClientAddr;
use crate::platform_auth::PlatformAdminId;
use crate::services::ServiceError;
use crate::services::security::PlatformCtx;
use crate::services::tftp as service;
use crate::tenant::AppState;
use axum::extract::{Extension, State};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use serde::Deserialize;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct SetBody {
    enabled: bool,
    #[serde(default)]
    port: Option<u16>,
}

async fn get_tftp(State(state): State<AppState>) -> Result<Response, ServiceError> {
    Ok(Json(service::tftp_get(&state).await?).into_response())
}

async fn put_tftp(
    State(state): State<AppState>,
    Extension(admin): Extension<PlatformAdminId>,
    Extension(ClientAddr(ip)): Extension<ClientAddr>,
    Json(body): Json<SetBody>,
) -> Result<Response, ServiceError> {
    let ctx = PlatformCtx {
        admin,
        ip: Some(ip),
    };
    let view = service::tftp_set(&state, &ctx, body.enabled, body.port).await?;
    Ok(Json(view).into_response())
}

/// Rotte di piattaforma del TFTP: senza gli strati di accesso, che le dà chi
/// le monta (sessione di piattaforma e indirizzo del client).
pub fn platform_router() -> Router<AppState> {
    Router::new().route("/platform/tftp", get(get_tftp).put(put_tftp))
}
