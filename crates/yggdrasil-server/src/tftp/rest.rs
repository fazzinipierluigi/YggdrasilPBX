//! REST di piattaforma `/platform/tftp` (spec §12.1). Nessuna rotta finché
//! il Task 4 non la scrive.

use crate::tenant::AppState;
use axum::Router;

/// Rotte di piattaforma del TFTP (con la sessione di piattaforma): per ora
/// nessuna.
pub fn platform_router() -> Router<AppState> {
    Router::new()
}
