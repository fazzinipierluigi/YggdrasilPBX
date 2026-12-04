//! Firewall HTTP: prima dell'autenticazione controlla l'IP del client contro
//! l'istantanea in memoria.

use super::NETWORK_FORBIDDEN;
use crate::health::HEALTH_PATH;
use crate::proxy::ClientAddr;
use crate::tenant::AppState;
use crate::ui::{
    APP_COMPONENTS_PATH_PREFIX, BRAND_PATH_PREFIX, FONTS_PATH_PREFIX, PKG_PATH_PREFIX,
};
use axum::extract::{Request, State};
use axum::http::StatusCode;
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use yggdrasil_telephony::security::Service;

/// Servizio web a cui appartiene `path`. `None` per `/healthz` e per gli
/// asset statici, sempre raggiungibili (anche con «solo fidate»: la prima
/// serve ai controlli locali e non espone dati, i secondi sono pubblici).
pub fn service_of(path: &str) -> Option<Service> {
    if path == HEALTH_PATH
        || [
            PKG_PATH_PREFIX,
            FONTS_PATH_PREFIX,
            APP_COMPONENTS_PATH_PREFIX,
            BRAND_PATH_PREFIX,
        ]
        .iter()
        .any(|prefix| path.starts_with(prefix))
    {
        return None;
    }
    if is_segment(path, "/_prov") {
        return Some(Service::Provisioning);
    }
    if is_segment(path, "/platform")
        || is_segment(path, "/setup")
        || path.starts_with("/api/platform_")
    {
        return Some(Service::WebPlatform);
    }
    Some(Service::WebTenant)
}

/// `path` è `prefix` oppure sta sotto `prefix/` (segmenti interi: un tenant
/// `platformx` non è la piattaforma).
fn is_segment(path: &str, prefix: &str) -> bool {
    path.strip_prefix(prefix)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

/// Rifiuta con 403 e un testo generico le richieste da un IP non ammesso al
/// servizio. Va dentro lo strato di [`ClientAddr`]; senza `ClientAddr`
/// rifiuta (chiude per default).
pub async fn http_firewall(
    State(state): State<AppState>,
    request: Request,
    next: Next,
) -> Response {
    let Some(service) = service_of(request.uri().path()) else {
        return next.run(request).await;
    };
    let admitted = request
        .extensions()
        .get::<ClientAddr>()
        .is_some_and(|addr| state.security.snapshot().web_admitted(addr.0, service));
    if admitted {
        next.run(request).await
    } else {
        (StatusCode::FORBIDDEN, NETWORK_FORBIDDEN).into_response()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn health_and_assets_are_never_limited() {
        for path in [
            "/healthz",
            "/pkg/yggdrasil.wasm",
            "/fonts/a.woff2",
            "/app_components/sonner.js",
            "/brand/logo.svg",
        ] {
            assert_eq!(service_of(path), None, "{path}");
        }
    }

    #[test]
    fn platform_and_setup_paths_are_platform() {
        for path in [
            "/platform/",
            "/platform/login",
            "/platform/admin/trunks",
            "/setup",
            "/setup/api/setup_save_config",
            "/api/platform_login",
            "/api/platform_ip_trunks",
        ] {
            assert_eq!(service_of(path), Some(Service::WebPlatform), "{path}");
        }
    }

    #[test]
    fn prov_paths_are_provisioning() {
        for path in ["/_prov/x/y", "/_prov", "/_prov/"] {
            assert_eq!(service_of(path), Some(Service::Provisioning), "{path}");
        }
        assert_eq!(service_of("/_provx/a"), Some(Service::WebTenant));
    }

    #[test]
    fn everything_else_is_tenant() {
        for path in [
            "/",
            "/acme/login",
            "/login",
            "/acme/extensions",
            "/extensions",
            "/api/dashboard_counts",
            "/healthzx",
            "/platformx/login",
            "/setupfoo",
            "/setupfoo/login",
            "/pkgx/a",
        ] {
            assert_eq!(service_of(path), Some(Service::WebTenant), "{path}");
        }
    }
}
