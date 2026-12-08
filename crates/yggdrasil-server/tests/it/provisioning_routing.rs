//! Prove preliminari del provisioning (Fase 3, pezzo 1, Task 1).
//!
//! Verificano le ipotesi di instradamento della spec prima di costruire:
//! `/_prov/{token}/{file}` vince sulle rotte con prefisso del tenant e sulle
//! pagine `/{tenant}/admin/{page}`, `HEAD` su una rotta `get` risponde senza
//! corpo, `POST` risponde 405. Fissano anche lo stato di oggi dello schema
//! in `direct_tls` (domanda 7), capovolti dal Task 6: il listener TLS marca
//! le richieste `Https` e il listener HTTP serve `/_prov/` invece del solo
//! redirect.

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::extract::{ConnectInfo, Extension, Path};
use axum::http::{Method, Request, StatusCode, header};
use axum::middleware;
use axum::routing::get;
use std::net::SocketAddr;
use std::sync::Arc;
use tower::ServiceExt;
use yggdrasil_server::{
    AppState, ClientAddr, ClientInfoConfig, ClientScheme, Config, LoggingConfig, Mode,
    client_addr_layer, mount_with_tenant_prefix, run_with_plain,
};

const PROV_PATH: &str = "/_prov/AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA/805ec0aa1601.cfg";

/// `AppState` senza MongoDB: il driver non apre connessioni finché non si
/// esegue un'operazione, e nessuna rotta di questo test ne esegue.
async fn state() -> AppState {
    let mongo = yggdrasil_db::MongoContext::connect("mongodb://127.0.0.1:1")
        .await
        .unwrap();
    AppState {
        contacts_lookup: Default::default(),
        mongo: Arc::new(mongo),
        key: axum_extra::extract::cookie::Key::generate(),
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
        tftp: Default::default(),
    }
}

async fn prov_handler(Path((token, file)): Path<(String, String)>) -> String {
    format!("prov:{token}:{file}")
}

/// Il router dell'app come lo unisce `main.rs`: rotte del tenant montate con
/// `mount_with_tenant_prefix`, pagine Leptos `/{tenant}/admin/{page}` e la
/// rotta pubblica del provisioning, nell'ordine sfavorevole (provisioning per
/// ultimo).
async fn app() -> Router {
    let state = state().await;
    let tenant =
        mount_with_tenant_prefix(Router::new().route("/{x}/{y}", get(|| async { "tenant" })))
            .with_state(state);
    let pages = Router::new().route("/{tenant}/admin/{page}", get(|| async { "admin" }));
    let prov = Router::new().route("/_prov/{token}/{file}", get(prov_handler));
    Router::new().merge(tenant).merge(pages).merge(prov)
}

async fn send(router: Router, method: Method, uri: &str) -> (StatusCode, String) {
    let request = Request::builder()
        .method(method)
        .uri(uri)
        .body(Body::empty())
        .unwrap();
    let response = router.oneshot(request).await.unwrap();
    let status = response.status();
    let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    (status, String::from_utf8(body.to_vec()).unwrap())
}

#[tokio::test]
async fn prov_route_wins_over_tenant_routes() {
    let (status, body) = send(app().await, Method::GET, PROV_PATH).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        body,
        "prov:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA:805ec0aa1601.cfg"
    );

    // Controprova: le altre rotte restano raggiungibili.
    let (_, body) = send(app().await, Method::GET, "/acme/x/y").await;
    assert_eq!(body, "tenant");
    let (_, body) = send(app().await, Method::GET, "/x/y").await;
    assert_eq!(body, "tenant");
    let (_, body) = send(app().await, Method::GET, "/acme/admin/phones").await;
    assert_eq!(body, "admin");
    // Un token uguale a `admin` resta del provisioning: il segmento statico
    // `_prov` decide prima del secondo segmento.
    let (_, body) = send(app().await, Method::GET, "/_prov/admin/phones").await;
    assert_eq!(body, "prov:admin:phones");
}

#[tokio::test]
async fn head_is_served_without_body() {
    let (status, body) = send(app().await, Method::HEAD, PROV_PATH).await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.is_empty(), "corpo inatteso: {body:?}");
}

#[tokio::test]
async fn post_is_405() {
    let (status, _) = send(app().await, Method::POST, PROV_PATH).await;
    assert_eq!(status, StatusCode::METHOD_NOT_ALLOWED);
}

/// Domanda 7. In `direct_tls` il listener HTTPS monta `client_addr_layer`
/// con `tls_listener: true`: lo schema è `Https` anche senza
/// `X-Forwarded-Proto` e con la lista dei proxy fidati vuota.
#[tokio::test]
async fn tls_listener_scheme_is_https() {
    let router = Router::new()
        .route(
            "/_prov/{token}/{file}",
            get(|Extension(scheme): Extension<ClientScheme>| async move {
                match scheme {
                    ClientScheme::Http => "http",
                    ClientScheme::Https => "https",
                }
            }),
        )
        .layer(middleware::from_fn_with_state(
            Arc::new(ClientInfoConfig {
                trusted_proxies: Vec::new(),
                tls_listener: true,
            }),
            client_addr_layer,
        ));
    let mut request = Request::builder()
        .uri(PROV_PATH)
        .body(Body::empty())
        .unwrap();
    request.extensions_mut().insert(ConnectInfo(
        "203.0.113.7:5060".parse::<SocketAddr>().unwrap(),
    ));
    let response = router.oneshot(request).await.unwrap();
    let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    assert_eq!(&body[..], b"https");
}

/// Domanda 7, seconda metà: il listener HTTP di `direct_tls` serve le rotte
/// di `plain_app` passando da `client_addr_layer` (`ClientAddr` e schema
/// `Http`), invece di rispondere 301 anche a `/_prov/...`.
#[tokio::test]
async fn http_listener_serves_prov_routes() {
    let free_port = || {
        std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port()
    };
    let http_port = free_port();
    let https_port = free_port();
    let rcgen::CertifiedKey { cert, signing_key } =
        rcgen::generate_simple_self_signed(vec!["localhost".to_string()]).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let cert_path = dir.path().join("cert.pem");
    let key_path = dir.path().join("key.pem");
    std::fs::write(&cert_path, cert.pem()).unwrap();
    std::fs::write(&key_path, signing_key.serialize_pem()).unwrap();
    let config = Config {
        mode: Mode::DirectTls {
            https_port,
            cert_path,
            key_path,
        },
        bind_addr: std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST),
        http_port,
        domain: None,
        logging: LoggingConfig {
            path: std::path::PathBuf::from("/tmp/test.log"),
            level: tracing::level_filters::LevelFilter::INFO,
        },
        asterisk_release: None,
        tui_socket: std::path::PathBuf::from("/nonexistent/tui.sock"),
        sip_tls: None,
        trusted_proxies: Vec::new(),
    };
    let plain_app =
        Router::new().route(
            "/_prov/{token}/{file}",
            get(
                |Extension(addr): Extension<ClientAddr>,
                 Extension(scheme): Extension<ClientScheme>| async move {
                    format!("{}:{scheme:?}", addr.0)
                },
            ),
        );
    let (shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel::<()>();
    let handle = tokio::spawn(run_with_plain(
        config,
        Router::new(),
        plain_app,
        async move {
            let _ = shutdown_rx.await;
        },
    ));
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;

    let response = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap()
        .get(format!("http://127.0.0.1:{http_port}{PROV_PATH}"))
        .header(header::HOST, "pbx.example")
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), reqwest::StatusCode::OK);
    assert_eq!(response.text().await.unwrap(), "127.0.0.1:Http");

    let _ = shutdown_tx.send(());
    tokio::time::timeout(std::time::Duration::from_secs(5), handle)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
}
