//! Setup mode: quando la piattaforma non è ancora bootstrapped
//! (`yggdrasil_auth::bootstrap::is_platform_bootstrapped` ritorna `Ok(false)`),
//! `main.rs` monta solo un router minimale con questo middleware, che
//! reindirizza ogni richiesta non diretta a [`SETUP_PATH_PREFIX`] verso il
//! wizard di primo avvio. Le rotte reali del wizard arrivano nei task
//! successivi di questo piano; qui c'è solo l'infrastruttura di redirect.

use axum::extract::Request;
use axum::http::StatusCode;
use axum::middleware::Next;
use axum::response::{IntoResponse, Redirect, Response};

pub const SETUP_PATH_PREFIX: &str = "/setup";

pub async fn setup_mode_redirect(request: Request, next: Next) -> Result<Response, StatusCode> {
    if request.uri().path().starts_with(SETUP_PATH_PREFIX) {
        return Ok(next.run(request).await);
    }
    Ok(Redirect::temporary(SETUP_PATH_PREFIX).into_response())
}
