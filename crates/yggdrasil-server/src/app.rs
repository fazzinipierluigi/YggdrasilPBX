//! Router completo dell'applicazione: rotte pubbliche di tenant e
//! piattaforma, REST di dominio, provisioning e UI web, sotto il firewall
//! HTTP. `main` lo passa a `run_with_asterisk`; i test lo costruiscono per
//! intero, così una rotta doppia fra due router (axum va in panic al
//! `merge`) emerge senza avviare il binario.

use crate::AppState;
use axum::Router;

/// Costruisce il router dell'applicazione come lo serve `yggdrasil`, senza
/// lo strato di `ClientAddr` che aggiunge `run`.
pub fn app_router(state: AppState) -> Router {
    let tenant_public = Router::new()
        .route("/login", axum::routing::post(crate::login::tenant_login))
        .route("/logout", axum::routing::post(crate::login::tenant_logout));
    let tenant_routes = crate::mount_with_tenant_prefix(tenant_public).layer(
        axum::middleware::from_fn_with_state(state.clone(), crate::resolve_tenant),
    );

    let platform_routes = Router::new()
        .route(
            "/platform/login",
            axum::routing::post(crate::platform_auth::platform_login),
        )
        .route(
            "/platform/logout",
            axum::routing::post(crate::platform_auth::platform_logout),
        );

    // `extensions::router`/`trunks::router`/`queues::router`/`call_routes::router`/
    // `active_calls::router` chiamano
    // ciascuno `.with_state(state)` internamente e ritornano quindi
    // `Router<()>` già risolto. `tenant_routes`/`platform_routes` sono
    // invece ancora `Router<AppState>` a questo punto: per poterli
    // mergere con i router di dominio bisogna prima risolvere anche loro
    // in `Router<()>` con un `.with_state()` intermedio, poi mergere tutti
    // i pezzi (ormai omogenei in `Router<()>`) tra loro.
    let tenant_and_platform_routes = Router::new()
        .merge(tenant_routes)
        .merge(platform_routes)
        .with_state(state.clone());

    // `/healthz` è montato alla radice, fuori dal layer `resolve_tenant`:
    // la liveness non deve dipendere da MongoDB né dal tenant di default.
    // Così anche la UI web (asset e pagine renderizzate da Leptos).
    tenant_and_platform_routes
        .merge(crate::health_router())
        .merge(crate::extensions::router(state.clone()))
        .merge(crate::trunks::router(state.clone()))
        .merge(crate::queues::router(state.clone()))
        .merge(crate::call_routes::router(state.clone()))
        .merge(crate::classes::router(state.clone()))
        .merge(crate::schedules::router(state.clone()))
        .merge(crate::settings::router(state.clone()))
        .merge(crate::sounds::router(state.clone()))
        .merge(crate::ivrs::router(state.clone()))
        .merge(crate::ring_groups::router(state.clone()))
        .merge(crate::parking::router(state.clone()))
        .merge(crate::paging::router(state.clone()))
        .merge(crate::voicemail::rest::router(state.clone()))
        .merge(crate::conferences::router(state.clone()))
        .merge(crate::active_calls::router(state.clone()))
        .merge(crate::cdr::rest::router(state.clone()))
        .merge(crate::recordings::rest::router(state.clone()))
        .merge(crate::security::rest::router(state.clone()))
        .merge(crate::backup::rest::router(state.clone()))
        .merge(crate::provisioning::rest::router(state.clone()))
        .merge(crate::sip_tls::rest::router(state.clone()))
        // Rotte interne del pannello (export e import dei contatti): solo cookie.
        .merge(crate::panel_files::router(state.clone()))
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
