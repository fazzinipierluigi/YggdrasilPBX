//! Inventario delle rotte di 8a: le 36 rotte vecchie del provisioning, dei
//! telefoni e del TFTP non esistono più; le due rotte del pannello per i
//! firmware (spec §17) restano, con la sola sessione della piattaforma; dopo
//! 8a nessuna `PermissionDeclaration` del tenant descrive una REST.

use crate::config_v1::{Auth, ConfigFx, Reply, config_fixture, send_raw, with_client_layer};

use axum::Router;
use axum::body::Body;
use axum::http::{Method, Request, StatusCode, header};
use serde_json::json;
use std::collections::BTreeSet;
use tower::ServiceExt;
use yggdrasil_acl::{Level, Module, PanelRoute, PermissionDeclaration};
use yggdrasil_server::provisioning::FirmwareLimits;
use yggdrasil_telephony::provisioning::FIRMWARE_MIGRATIONS;

const IP: &str = "198.51.100.7";
const MIB: u64 = 1024 * 1024;
const QUERY: &str = "vendor=yealink&version=96.86.0.20&models=T54W&file_name=T54W.rom";
const MAC: &str = "805ec0aa1601";
const SHORT_ID: &str = "0123456789abcdef";

/// Le 27 rotte del tenant tolte (spec, allegato A.1), con valori concreti.
pub(crate) const TENANT_GONE: [(&str, &str); 27] = [
    ("GET", "/acme/phones"),
    ("POST", "/acme/phones"),
    ("GET", "/acme/phones/models"),
    ("GET", "/acme/phones/805ec0aa1601"),
    ("PUT", "/acme/phones/805ec0aa1601"),
    ("DELETE", "/acme/phones/805ec0aa1601"),
    ("GET", "/acme/phones/805ec0aa1601/preview"),
    ("GET", "/acme/phones/805ec0aa1601/keys"),
    ("PUT", "/acme/phones/805ec0aa1601/keys"),
    ("GET", "/acme/phone-templates"),
    ("GET", "/acme/phone-templates/yealink/T54W"),
    ("PUT", "/acme/phone-templates/yealink/T54W"),
    ("DELETE", "/acme/phone-templates/yealink/T54W"),
    ("GET", "/acme/provisioning"),
    ("PUT", "/acme/provisioning"),
    ("POST", "/acme/provisioning/token"),
    ("GET", "/acme/provisioning/directory"),
    ("PUT", "/acme/provisioning/directory"),
    ("GET", "/acme/provisioning/unknown"),
    ("DELETE", "/acme/provisioning/unknown/805ec0aa1601"),
    ("GET", "/acme/phone-files"),
    ("GET", "/acme/phone-files/yealink/T54W"),
    ("PUT", "/acme/phone-files/yealink/T54W"),
    ("DELETE", "/acme/phone-files/yealink/T54W"),
    ("POST", "/acme/phone-files/yealink/T54W/preview"),
    ("GET", "/acme/firmware"),
    ("PUT", "/acme/firmware/yealink/T54W"),
];

/// Le 9 rotte di piattaforma tolte (allegato A.2, senza le due del pannello).
pub(crate) const PLATFORM_GONE: [(&str, &str); 9] = [
    ("GET", "/platform/provisioning"),
    ("PUT", "/platform/provisioning"),
    ("GET", "/platform/firmware"),
    ("GET", "/platform/firmware/defaults"),
    ("PUT", "/platform/firmware/defaults/yealink/T54W"),
    ("PUT", "/platform/firmware/0123456789abcdef"),
    ("DELETE", "/platform/firmware/0123456789abcdef"),
    ("GET", "/platform/tftp"),
    ("PUT", "/platform/tftp"),
];

/// `app_router` con lo strato di `ClientAddr` dei test e la libreria dei
/// firmware in una cartella temporanea.
async fn fixture() -> (ConfigFx, tempfile::TempDir) {
    let mut cfx = config_fixture().await;
    let tmp = tempfile::tempdir().unwrap();
    cfx.fx.state.provisioning.firmware_dir = tmp.path().join("firmware");
    cfx.fx.state.provisioning.firmware_limits = FirmwareLimits {
        max_file: 4 * MIB,
        max_library: 16 * MIB,
        min_free: MIB,
        max_downloads: 2,
    };
    yggdrasil_db::apply_pending(&cfx.state().mongo.control(), &FIRMWARE_MIGRATIONS)
        .await
        .unwrap();
    (cfx, tmp)
}

fn app(cfx: &ConfigFx) -> Router {
    with_client_layer(yggdrasil_server::app_router(cfx.state().clone()))
}

fn is_json(reply: &Reply) -> bool {
    reply
        .headers
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|kind| kind.contains("json"))
}

/// Le 36 rotte vecchie non rispondono più: né 2xx né JSON, con la sessione
/// che le apriva (l'amministratore del tenant o quello della piattaforma).
#[tokio::test]
async fn old_provisioning_routes_gone() {
    assert_eq!(TENANT_GONE.len() + PLATFORM_GONE.len(), 36);
    let (cfx, _tmp) = fixture().await;
    let router = app(&cfx);
    let (_, tenant) = cfx.admin().await;
    let platform = Auth::Cookie(cfx.platform_cookie().await);
    let cases = TENANT_GONE
        .iter()
        .map(|case| (case, &tenant))
        .chain(PLATFORM_GONE.iter().map(|case| (case, &platform)));
    for ((method, path), auth) in cases {
        let body = matches!(*method, "POST" | "PUT").then(|| json!({}).to_string());
        let reply = send_raw(&router, method, path, auth, &[("x-test-ip", IP)], body).await;
        assert!(
            !reply.status.is_success(),
            "{method} {path}: {} {}",
            reply.status,
            reply.body
        );
        assert!(!is_json(&reply), "{method} {path}: risposta JSON");
    }
    // I valori concreti sono quelli del test: il telefono esisterebbe.
    assert!(TENANT_GONE.iter().any(|(_, path)| path.contains(MAC)));
    assert!(
        PLATFORM_GONE
            .iter()
            .any(|(_, path)| path.contains(SHORT_ID))
    );
}

fn upload(path: &str, query: &str, cookie: &str, data: &[u8]) -> Request<Body> {
    Request::builder()
        .method(Method::POST)
        .uri(format!("{path}?{query}"))
        .header("x-test-ip", IP)
        .header(header::COOKIE, cookie)
        .header(header::CONTENT_TYPE, "application/octet-stream")
        .header(header::CONTENT_LENGTH, data.len())
        .body(Body::from(data.to_vec()))
        .unwrap()
}

/// Le due rotte del pannello per i firmware (spec §17): dichiarate come
/// `PanelRoute`, con il cookie della piattaforma rispondono come oggi
/// (caricamento 201, controllo 204), con un Bearer valido 401.
#[tokio::test]
async fn panel_firmware_routes_stay() {
    let _ = yggdrasil_server::panel_files::platform_router;
    let declared: BTreeSet<&str> = inventory::iter::<PanelRoute>()
        .filter(|route| route.route.contains(" /platform/firmware"))
        .map(|route| {
            assert!(
                !route.reason.trim().is_empty(),
                "{} senza motivo",
                route.route
            );
            route.route
        })
        .collect();
    assert_eq!(
        declared,
        BTreeSet::from(["POST /platform/firmware", "POST /platform/firmware/check"])
    );

    let (cfx, _tmp) = fixture().await;
    let router = app(&cfx);
    let cookie = cfx.platform_cookie().await;
    let data = b"firmware di prova";

    let check = format!("{QUERY}&size={}", data.len());
    let request = upload("/platform/firmware/check", &check, &cookie, b"");
    let response = router.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::NO_CONTENT);

    let response = router
        .clone()
        .oneshot(upload("/platform/firmware", QUERY, &cookie, data))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::CREATED);
    let bytes = axum::body::to_bytes(response.into_body(), 1 << 20)
        .await
        .unwrap();
    let entry: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(entry["version"], "96.86.0.20");

    // Un Bearer valido (un'applicazione con ogni permesso) non apre nulla.
    let app = cfx
        .app("Pannello", &[(Module::Phones, Level::Scrittura)])
        .await;
    let Auth::Bearer(token) = app.auth else {
        panic!("l'applicazione ha un Bearer");
    };
    for (path, query) in [
        ("/platform/firmware", QUERY.to_string()),
        ("/platform/firmware/check", check.clone()),
    ] {
        let mut request = upload(path, &query, "", data);
        request.headers_mut().remove(header::COOKIE);
        request.headers_mut().insert(
            header::AUTHORIZATION,
            format!("Bearer {token}").parse().unwrap(),
        );
        let response = router.clone().oneshot(request).await.unwrap();
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED, "{path}");
    }
    // Senza sessione nemmeno.
    let mut request = upload("/platform/firmware", QUERY, "", data);
    request.headers_mut().remove(header::COOKIE);
    let response = router.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
}

/// Dopo 8a nessuna `PermissionDeclaration` del tenant descrive una REST: i
/// percorsi `/{tenant}/…` restano solo come rotte interne del pannello
/// (`PanelRoute`), pagine `/{tenant}/admin/…` e il cruscotto (`ui.…`).
#[test]
fn no_old_tenant_declarations() {
    let _ = yggdrasil_server::api_v1::router;
    let _ = yggdrasil_server::panel_files::router;
    let _ = yggdrasil_server::panel_files::platform_router;
    let _ = yggdrasil_server::ui::router;
    let panel: BTreeSet<&str> = inventory::iter::<PanelRoute>()
        .map(|route| route.route)
        .collect();
    let offending: Vec<&str> = inventory::iter::<PermissionDeclaration>()
        .filter(|declaration| {
            let path = declaration
                .route
                .split_once(' ')
                .map_or("", |(_, path)| path);
            path.starts_with("/{tenant}")
                && !panel.contains(declaration.route)
                && !path.starts_with("/{tenant}/admin/")
                && !declaration.operation.starts_with("ui.")
        })
        .map(|declaration| declaration.route)
        .collect();
    assert!(offending.is_empty(), "dichiarazioni vecchie: {offending:?}");
}
