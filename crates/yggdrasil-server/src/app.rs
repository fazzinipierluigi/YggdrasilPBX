//! Router completo dell'applicazione: `/healthz`, rotte interne del
//! pannello, provisioning dei telefoni, API v1 e UI web (con il login e il
//! logout di tenant e piattaforma, server function), sotto il firewall HTTP
//! (spec 8b §13.1).
//! Nessun'altra REST: sicurezza, backup e SIP TLS stanno nella v1. `main`
//! lo passa a `run_with_asterisk`; i test lo costruiscono per intero, così
//! una rotta doppia fra due router (axum va in panic al `merge`) emerge
//! senza avviare il binario.

use crate::AppState;
use axum::Router;

/// Costruisce il router dell'applicazione come lo serve `yggdrasil`, senza
/// lo strato di `ClientAddr` che aggiunge `run`.
pub fn app_router(state: AppState) -> Router {
    // I router (pannello, provisioning, v1, UI) chiamano ciascuno
    // `.with_state(state)` internamente e ritornano quindi `Router<()>` già
    // risolto. Tutta la REST di tenant e piattaforma sta nella v1
    // (`api_v1::router`); login e logout sono server function della UI.
    // `/healthz` è montato alla radice, fuori dal layer `resolve_tenant`:
    // la liveness non deve dipendere da MongoDB né dal tenant di default.
    // Così anche la UI web (asset e pagine renderizzate da Leptos).
    Router::new()
        .merge(crate::health_router())
        // Rotte interne del pannello (export e import dei contatti, export
        // dello storico, file di audio, registrazioni e messaggi vocali,
        // caricamento e controllo dei firmware, download dei backup): solo
        // cookie.
        .merge(crate::panel_files::router(state.clone()))
        .merge(crate::panel_files::platform_router(state.clone()))
        // Rotte interne della Web CTI (avvisi in tempo reale e audio della
        // segreteria): solo cookie, rispondono con lo stato HTTP.
        .merge(crate::cti_routes::router(state.clone()))
        // Rotta pubblica dei telefoni: anche lei sotto il firewall.
        .merge(crate::provisioning::router(state.clone()))
        // L'API v1 prima del pannello: `/api/v1/...` non è una server function.
        .merge(crate::api_v1::router(state.clone()))
        .merge(crate::ui::router(state.clone()))
        // Il firewall sta dentro lo strato di `ClientAddr` (aggiunto da
        // `run`, quindi più esterno): vede l'IP del client e rifiuta prima
        // dell'autenticazione e di qualunque handler.
        .layer(axum::middleware::from_fn_with_state(
            state,
            crate::security::http_firewall,
        ))
}
