//! REST di piattaforma `/platform/sip-tls` (spec §14). Stub: nessuna rotta
//! (Task 7).

use axum::Router;

use crate::tenant::AppState;

pub fn platform_router() -> Router<AppState> {
    Router::new()
}
