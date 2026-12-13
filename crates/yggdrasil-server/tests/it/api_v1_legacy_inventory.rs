//! Inventario della REST vecchia tolta (Fase 4, pezzo 8b, spec §13.3): le
//! liste delle rotte tolte dai pezzi 7a, 7b e 8a, esposte dai loro moduli,
//! e quella di 8b (allegato A della spec senza la #16, che resta rotta del
//! pannello). Le 187 rotte non rispondono più come API; ogni dichiarazione
//! dell'inventario descrive una rotta che esiste ancora.

use crate::config_v1::{Auth, Reply, config_fixture, send_raw, with_client_layer};
use crate::{api_v1_call_apps_inventory, api_v1_config_inventory, api_v1_provisioning_inventory};

use axum::http::header;
use std::collections::{BTreeSet, HashSet};
use yggdrasil_acl::{PanelRoute, PermissionDeclaration, PublicRoute};
use yggdrasil_server::api_v1::{PlatformRoute, all_routes};
use yggdrasil_server::ui_auth::{UI_PAGES, UI_SERVER_FNS};

/// IP non di loopback per lo strato di `ClientAddr` dei test.
const IP: &str = "198.51.100.7";

/// Le 20 rotte di piattaforma tolte in 8b (spec, allegato A, senza la #16
/// `GET /platform/backup/file/{nome}`, che resta rotta del pannello), con
/// valori concreti.
const PLATFORM_B_GONE: [(&str, &str); 20] = [
    ("GET", "/platform/security/networks"),
    ("POST", "/platform/security/networks"),
    ("DELETE", "/platform/security/networks/192.0.2.0%2F24"),
    ("GET", "/platform/security/access"),
    ("PUT", "/platform/security/access"),
    ("GET", "/platform/security/bans"),
    ("POST", "/platform/security/bans"),
    ("DELETE", "/platform/security/bans/65a1b2c3d4e5f60718293a4b"),
    ("GET", "/platform/security/events"),
    ("GET", "/platform/security/settings"),
    ("PUT", "/platform/security/settings"),
    ("GET", "/platform/security/check"),
    ("GET", "/platform/backup"),
    ("PUT", "/platform/backup/impostazioni"),
    ("POST", "/platform/backup/esegui"),
    (
        "DELETE",
        "/platform/backup/file/yggdrasil-20200101-000000-manuale.yggbak",
    ),
    (
        "POST",
        "/platform/backup/file/yggdrasil-20200101-000000-manuale.yggbak/ripristina",
    ),
    ("GET", "/platform/sip-tls"),
    ("PUT", "/platform/sip-tls"),
    ("POST", "/platform/sip-tls/reload"),
];

/// Le liste esposte hanno le lunghezze delle spec (71, 60, 27 + 9) e,
/// concretizzate con la funzione del loro modulo, nessun doppione.
#[test]
fn old_lists_have_expected_sizes() {
    let config: HashSet<String> = api_v1_config_inventory::OLD_ROUTES
        .iter()
        .map(|route| api_v1_config_inventory::concrete(route))
        .collect();
    assert_eq!(api_v1_config_inventory::OLD_ROUTES.len(), 71);
    assert_eq!(config.len(), 71, "doppioni nella lista di 7a");

    let call_apps: HashSet<String> = api_v1_call_apps_inventory::OLD_ROUTES
        .iter()
        .map(|route| api_v1_call_apps_inventory::concrete(route))
        .collect();
    assert_eq!(api_v1_call_apps_inventory::OLD_ROUTES.len(), 60);
    assert_eq!(call_apps.len(), 60, "doppioni nella lista di 7b");

    let provisioning: HashSet<String> = api_v1_provisioning_inventory::TENANT_GONE
        .iter()
        .chain(api_v1_provisioning_inventory::PLATFORM_GONE.iter())
        .map(|(method, path)| format!("{method} {path}"))
        .collect();
    assert_eq!(api_v1_provisioning_inventory::TENANT_GONE.len(), 27);
    assert_eq!(api_v1_provisioning_inventory::PLATFORM_GONE.len(), 9);
    assert_eq!(provisioning.len(), 36, "doppioni nelle liste di 8a");
}

/// Sessione con cui una rotta vecchia si apriva.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Session {
    Tenant,
    Platform,
}

/// Le 187 rotte tolte nella Fase 4, concrete: `(metodo, percorso, sessione)`.
fn legacy_routes() -> Vec<(String, String, Session)> {
    let split = |route: String| {
        let (method, path) = route.split_once(' ').unwrap();
        (method.to_string(), path.to_string())
    };
    let mut routes = Vec::new();
    for route in api_v1_config_inventory::OLD_ROUTES {
        let (method, path) = split(api_v1_config_inventory::concrete(route));
        routes.push((method, path, Session::Tenant));
    }
    for route in api_v1_call_apps_inventory::OLD_ROUTES {
        let (method, path) = split(api_v1_call_apps_inventory::concrete(route));
        routes.push((method, path, Session::Tenant));
    }
    for (method, path) in api_v1_provisioning_inventory::TENANT_GONE {
        routes.push((method.to_string(), path.to_string(), Session::Tenant));
    }
    for (method, path) in api_v1_provisioning_inventory::PLATFORM_GONE
        .iter()
        .chain(PLATFORM_B_GONE.iter())
    {
        routes.push((method.to_string(), path.to_string(), Session::Platform));
    }
    routes
}

/// 71 + 60 + 36 + 20 = 187, nessun doppione fra le quattro liste concrete;
/// la sessione segue il prefisso del percorso.
#[test]
fn legacy_routes_are_187() {
    assert_eq!(PLATFORM_B_GONE.len(), 20);
    let routes = legacy_routes();
    assert_eq!(routes.len(), 71 + 60 + 36 + 20);
    assert_eq!(routes.len(), 187);
    let unique: HashSet<String> = routes
        .iter()
        .map(|(method, path, _)| format!("{method} {path}"))
        .collect();
    assert_eq!(unique.len(), 187, "doppioni fra le liste delle rotte tolte");
    for (method, path, session) in &routes {
        assert_eq!(
            *session == Session::Platform,
            path.starts_with("/platform/"),
            "{method} {path}: sessione {session:?}"
        );
        assert!(!path.contains('{'), "{method} {path}: non concreta");
    }
    // La #16 dell'allegato A resta rotta del pannello: non è fra le tolte.
    assert!(!unique.contains("GET /platform/backup/file/yggdrasil-20200101-000000-manuale.yggbak"));
}

/// Un percorso concreto corrisponde al modello `"METODO /a/{b}/c"`.
fn matches_template(template: &str, method: &str, path: &str) -> bool {
    let Some((template_method, template_path)) = template.split_once(' ') else {
        return false;
    };
    if template_method != method {
        return false;
    }
    let pattern: Vec<&str> = template_path.split('/').collect();
    let concrete: Vec<&str> = path.split('/').collect();
    pattern.len() == concrete.len()
        && pattern
            .iter()
            .zip(&concrete)
            .all(|(segment, value)| segment.starts_with('{') || segment == value)
}

fn content_type(reply: &Reply) -> &str {
    reply
        .headers
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or("")
}

/// Ognuna delle 187 rotte tolte, contro `app_router` con la sessione che la
/// apriva (l'amministratore del tenant per `/{tenant}/…`, quello della
/// piattaforma per `/platform/…`): mai un 2xx, mai JSON, solo il fallback
/// del pannello (404 in HTML, redirect o 405). Eccezioni: una `PanelRoute`
/// con lo stesso metodo e percorso (ha il suo test) e una pagina del
/// pannello che riusa il percorso (2xx `text/html`).
#[tokio::test]
async fn legacy_routes_gone() {
    let _ = yggdrasil_server::panel_files::router;
    let _ = yggdrasil_server::panel_files::platform_router;
    let panel: Vec<&str> = inventory::iter::<PanelRoute>()
        .map(|route| route.route)
        .collect();
    let cfx = config_fixture().await;
    let router = with_client_layer(yggdrasil_server::app_router(cfx.state().clone()));
    let (_, tenant) = cfx.admin().await;
    let platform = Auth::Cookie(cfx.platform_cookie().await);
    let mut checked = 0;
    let mut answering = Vec::new();
    for (method, path, session) in legacy_routes() {
        if panel
            .iter()
            .any(|route| matches_template(route, &method, &path))
        {
            continue;
        }
        let auth = match session {
            Session::Tenant => &tenant,
            Session::Platform => &platform,
        };
        let body = matches!(method.as_str(), "POST" | "PUT" | "PATCH").then(|| "{}".to_string());
        let reply = send_raw(&router, &method, &path, auth, &[("x-test-ip", IP)], body).await;
        let kind = content_type(&reply).to_string();
        let json = kind.contains("json") || !reply.body.is_null();
        let page = reply.status.is_success() && kind.starts_with("text/html");
        // Il fallback del pannello: la pagina 404 in HTML, un redirect al
        // login o il 405 di un percorso che il pannello usa con un altro
        // metodo; mai il 404 o il 422 in testo semplice di un handler.
        let fallback = (reply.status.as_u16() == 404 && kind.starts_with("text/html"))
            || reply.status.as_u16() == 405
            || reply.status.is_redirection();
        if json || !(page || fallback) {
            answering.push(format!("{method} {path}: {} ({kind})", reply.status));
        }
        checked += 1;
    }
    assert!(
        answering.is_empty(),
        "{} rotte tolte rispondono ancora:\n{}",
        answering.len(),
        answering.join("\n")
    );
    // Nessuna delle 187 è oggi una rotta del pannello: le prova tutte.
    assert_eq!(checked, 187);
}

/// Ogni dichiarazione dell'inventario descrive una rotta che esiste: ogni
/// `PermissionDeclaration` è una rotta v1, una pagina del pannello, una
/// server function o una `PanelRoute`; ogni `PlatformRoute` è una rotta v1;
/// ogni `PublicRoute` sotto `/api/v1` è il documento OpenAPI o la pagina
/// della documentazione con i suoi file.
#[test]
fn every_declaration_is_known() {
    let _ = yggdrasil_server::api_v1::router;
    let _ = yggdrasil_server::panel_files::router;
    let _ = yggdrasil_server::panel_files::platform_router;
    let _ = yggdrasil_server::ui::router;

    let v1: BTreeSet<String> = all_routes()
        .map(|route| format!("{} {}", route.method, route.path))
        .collect();
    let pages: BTreeSet<String> = UI_PAGES
        .iter()
        .map(|page| format!("GET {}", page.path))
        .collect();
    let page_operations: BTreeSet<&str> = UI_PAGES.iter().map(|page| page.operation).collect();
    let server_fns: BTreeSet<String> = UI_SERVER_FNS
        .iter()
        .map(|function| format!("POST {}", function.path))
        .collect();
    let server_fn_operations: BTreeSet<&str> = UI_SERVER_FNS
        .iter()
        .map(|function| function.operation)
        .collect();
    let panel: BTreeSet<&str> = inventory::iter::<PanelRoute>()
        .map(|route| route.route)
        .collect();

    let unknown: Vec<&str> = inventory::iter::<PermissionDeclaration>()
        .filter(|declaration| {
            let route = declaration.route;
            !v1.contains(route)
                && !(pages.contains(route) && page_operations.contains(declaration.operation))
                && !(server_fns.contains(route)
                    && server_fn_operations.contains(declaration.operation))
                && !panel.contains(route)
        })
        .map(|declaration| declaration.route)
        .collect();
    assert!(unknown.is_empty(), "dichiarazioni senza rotta: {unknown:?}");

    let platform: Vec<&str> = inventory::iter::<PlatformRoute>()
        .map(|route| route.route)
        .filter(|route| !v1.contains(*route))
        .collect();
    assert!(
        platform.is_empty(),
        "PlatformRoute senza rotta v1: {platform:?}"
    );
    assert!(inventory::iter::<PlatformRoute>().next().is_some());

    let public: Vec<&str> = inventory::iter::<PublicRoute>()
        .map(|route| route.route)
        .filter(|route| {
            let path = route.split_once(' ').map_or(*route, |(_, path)| path);
            (path == "/api/v1" || path.starts_with("/api/v1/"))
                && !matches!(
                    *route,
                    "GET /api/v1/openapi.json" | "GET /api/v1/docs" | "GET /api/v1/docs/{asset}"
                )
        })
        .collect();
    assert!(public.is_empty(), "PublicRoute sotto /api/v1: {public:?}");
}
