//! Rotte interne della Web CTI (Fase 4, pezzo 11, spec §10.1 e §14.2): gli
//! avvisi in tempo reale (WebSocket) e l'audio dei propri messaggi vocali.
//!
//! Il Task 1 fissa il contratto: le due [`PanelRoute`] con i loro motivi e un
//! [`router`] provvisorio montato in `app.rs` accanto a `panel_files::router`,
//! fuori dal middleware che rimanda al login. Le due rotte rispondono 503
//! «non disponibile», senza autenticazione e senza servire alcun dato; il
//! Task 4 le sostituisce con i controlli del §10.2 (tenant, Bearer, origine,
//! sessione, `WebCti`, tetto di connessioni) e con il WebSocket vero.
//!
//! I percorsi stanno solo sotto `/{tenant}/cti/…` e non portano mai il numero
//! dell'interno: l'interno viene dalla sessione.

use crate::tenant::AppState;
use axum::Router;
use axum::http::StatusCode;
use axum::routing::get;
use yggdrasil_acl::PanelRoute;

inventory::submit! {
    PanelRoute {
        route: "GET /{tenant}/cti/events",
        reason: "avvisi in tempo reale della Web CTI, solo con la sessione",
    }
}
inventory::submit! {
    PanelRoute {
        route: "GET /{tenant}/cti/voicemail/{id}/audio",
        reason: "audio dei propri messaggi vocali per il lettore della Web CTI, solo con la sessione",
    }
}

/// Le due rotte interne della Web CTI (provvisorie: 503 «non disponibile»).
pub fn router(state: AppState) -> Router {
    Router::new()
        .route("/{tenant}/cti/events", get(unavailable))
        .route("/{tenant}/cti/voicemail/{id}/audio", get(unavailable))
        .with_state(state)
}

/// Risposta provvisoria di entrambe le rotte.
async fn unavailable() -> (StatusCode, &'static str) {
    (StatusCode::SERVICE_UNAVAILABLE, "non disponibile")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    /// Le due rotte interne sono dichiarate con il loro motivo, e solo
    /// quelle sotto `/{tenant}/cti/`.
    #[test]
    fn panel_routes_declared() {
        let declared: BTreeMap<&str, &str> = inventory::iter::<PanelRoute>()
            .filter(|route| route.route.contains(" /{tenant}/cti/"))
            .map(|route| (route.route, route.reason))
            .collect();
        assert_eq!(
            declared,
            BTreeMap::from([
                (
                    "GET /{tenant}/cti/events",
                    "avvisi in tempo reale della Web CTI, solo con la sessione"
                ),
                (
                    "GET /{tenant}/cti/voicemail/{id}/audio",
                    "audio dei propri messaggi vocali per il lettore della Web CTI, solo con la sessione"
                ),
            ])
        );
    }
}
