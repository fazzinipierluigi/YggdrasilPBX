//! Liveness del servizio. Risponde senza toccare MongoDB né la risoluzione
//! del tenant: un probe (systemd, bilanciatore) deve poter distinguere
//! "processo vivo" da "database o tenant non disponibili".

use axum::Router;
use axum::routing::get;

pub const HEALTH_PATH: &str = "/healthz";

inventory::submit! {
    yggdrasil_acl::PublicRoute {
        route: "GET /healthz",
        reason: "liveness per systemd e bilanciatori, senza sessione né tenant",
    }
}

pub fn health_router() -> Router {
    Router::new().route(HEALTH_PATH, get(|| async { "ok" }))
}
