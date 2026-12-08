//! Inventario dell'API v1: l'OpenAPI è pubblico e valido, ogni rotta del
//! router compare nell'OpenAPI e viceversa, ogni rotta dichiara il permesso
//! e nessuna server function sta sotto `/api/v1`. Con MongoDB solo il primo
//! test: sotto `flock`.

use crate::common;

use axum::http::{Request, StatusCode};
use serde_json::Value;
use std::collections::BTreeSet;
use std::sync::Arc;
use tower::ServiceExt;
use yggdrasil_acl::{PermissionDeclaration, PublicRoute, SelfRoute};
use yggdrasil_server::AppState;
use yggdrasil_server::api_v1::{V1_ROUTES, openapi};

/// Rotte che non compaiono nell'OpenAPI per costruzione: il documento stesso.
const NOT_IN_OPENAPI: &str = "/api/v1/openapi.json";

#[tokio::test]
async fn openapi_is_public_and_valid_3_1() {
    let mongo = common::start().await;
    let state = AppState {
        contacts_lookup: Default::default(),
        tftp: Default::default(),
        mongo: Arc::new(
            yggdrasil_db::MongoContext::connect(&mongo.uri)
                .await
                .unwrap(),
        ),
        key: common::test_cookie_key(),
        shutdown: tokio_util::sync::CancellationToken::new(),
        asterisk_reload: Arc::new(tokio::sync::Notify::new()),
        asterisk_status: yggdrasil_asterisk_supervisor::status_channel().1,
        active_calls: tokio::sync::watch::channel(yggdrasil_ari::ActiveCalls::Unavailable).1,
        ari: None,
        hotdesk: Default::default(),
        services: Default::default(),
        security: Default::default(),
        backup: Default::default(),
        asterisk_config_dir: std::env::temp_dir(),
        asterisk_data_dir: std::env::temp_dir(),
        asterisk_control: yggdrasil_asterisk_supervisor::control_channel().0,
        sip_tls: Default::default(),
        provisioning: Default::default(),
    };
    // Dal router completo dell'applicazione, senza sessione.
    let response = yggdrasil_server::app_router(state)
        .layer(axum::middleware::from_fn(
            |mut request: axum::extract::Request, next: axum::middleware::Next| async move {
                request
                    .extensions_mut()
                    .insert(yggdrasil_server::ClientAddr(std::net::IpAddr::from([
                        127, 0, 0, 1,
                    ])));
                next.run(request).await
            },
        ))
        .oneshot(
            Request::builder()
                .uri("/api/v1/openapi.json")
                .body(axum::body::Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let bytes = axum::body::to_bytes(response.into_body(), 1 << 22)
        .await
        .unwrap();
    let document: Value = serde_json::from_slice(&bytes).unwrap();
    assert!(
        document["openapi"].as_str().unwrap().starts_with("3.1"),
        "{}",
        document["openapi"]
    );
    assert_eq!(document["info"]["version"], env!("CARGO_PKG_VERSION"));
    assert!(document["paths"].is_object());
}

#[test]
fn every_v1_route_is_documented_and_vice_versa() {
    let document = serde_json::to_value(openapi()).unwrap();
    let documented: BTreeSet<String> = document["paths"]
        .as_object()
        .unwrap()
        .iter()
        .flat_map(|(path, item)| {
            item.as_object()
                .unwrap()
                .keys()
                .filter(|key| {
                    matches!(
                        key.as_str(),
                        "get" | "post" | "put" | "patch" | "delete" | "head" | "options"
                    )
                })
                .map(move |method| format!("{} {path}", method.to_uppercase()))
                .collect::<Vec<_>>()
        })
        .collect();
    let routed: BTreeSet<String> = V1_ROUTES
        .iter()
        .filter(|route| route.path != NOT_IN_OPENAPI)
        .map(|route| format!("{} {}", route.method, route.path))
        .collect();
    assert_eq!(routed, documented);
    // Il documento stesso è nell'elenco delle rotte, anche se non descritto.
    assert!(V1_ROUTES.iter().any(|route| route.path == NOT_IN_OPENAPI));
}

#[test]
fn every_v1_route_declares_permission() {
    // Riferimento al modulo che dichiara le rotte: il linker tiene il suo
    // oggetto e con lui le voci dell'inventario.
    let _ = yggdrasil_server::api_v1::router;
    let mut declared: BTreeSet<String> = BTreeSet::new();
    declared.extend(
        inventory::iter::<PermissionDeclaration>().map(|declaration| declaration.route.to_string()),
    );
    declared.extend(inventory::iter::<SelfRoute>().map(|route| route.route.to_string()));
    declared.extend(inventory::iter::<PublicRoute>().map(|route| route.route.to_string()));
    for route in V1_ROUTES {
        let key = format!("{} {}", route.method, route.path);
        assert!(declared.contains(&key), "{key} senza dichiarazione");
    }
}

#[test]
fn server_fn_prefix_never_v1() {
    let offending: Vec<&str> = leptos::server_fn::axum::server_fn_paths()
        .map(|(path, _)| path)
        .filter(|path| *path == "/api/v1" || path.starts_with("/api/v1/"))
        .collect();
    assert!(offending.is_empty(), "{offending:?}");
}
