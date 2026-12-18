use axum::{Router, extract::Extension, routing::get};
use rcgen::{CertifiedKey, generate_simple_self_signed};
use std::io::Write;
use std::net::{IpAddr, Ipv4Addr};
use std::path::PathBuf;
use std::time::Duration;
use tracing::level_filters::LevelFilter;
use yggdrasil_server::{
    ClientAddr, ClientScheme, Config, LoggingConfig, Mode, run, run_with_plain,
};

fn test_app() -> Router {
    Router::new().route("/ping", get(|| async { "pong" }))
}

fn write_self_signed_cert_and_key() -> (tempfile::TempPath, tempfile::TempPath) {
    let CertifiedKey { cert, signing_key } =
        generate_simple_self_signed(vec!["localhost".to_string()]).unwrap();
    let mut cert_file = tempfile::NamedTempFile::new().unwrap();
    cert_file.write_all(cert.pem().as_bytes()).unwrap();
    let mut key_file = tempfile::NamedTempFile::new().unwrap();
    key_file
        .write_all(signing_key.serialize_pem().as_bytes())
        .unwrap();
    (cert_file.into_temp_path(), key_file.into_temp_path())
}

#[tokio::test]
async fn direct_http_serves_the_app_router() {
    let port = yggdrasil_testkit::free_port();
    let config = Config {
        mode: Mode::DirectHttp,
        bind_addr: IpAddr::V4(Ipv4Addr::LOCALHOST),
        http_port: port,
        domain: None,
        logging: LoggingConfig {
            path: PathBuf::from("/tmp/test.log"),
            level: LevelFilter::INFO,
        },
        asterisk_release: None,
        tui_socket: PathBuf::from("/nonexistent/tui.sock"),
        sip_tls: None,
        scripts: Default::default(),
        trusted_proxies: Vec::new(),
    };
    let (shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel();

    let handle = tokio::spawn(run(config, test_app(), async move {
        let _ = shutdown_rx.await;
    }));
    tokio::time::sleep(Duration::from_millis(100)).await;

    let response = reqwest::get(format!("http://127.0.0.1:{port}/ping"))
        .await
        .unwrap();
    assert_eq!(response.text().await.unwrap(), "pong");

    let _ = shutdown_tx.send(());
    tokio::time::timeout(Duration::from_secs(5), handle)
        .await
        .expect("run() did not shut down in time")
        .unwrap()
        .unwrap();
}

#[tokio::test]
async fn direct_tls_serves_https_and_redirects_http() {
    let http_port = yggdrasil_testkit::free_port();
    let https_port = yggdrasil_testkit::free_port();
    let (cert_path, key_path) = write_self_signed_cert_and_key();
    let config = Config {
        mode: Mode::DirectTls {
            https_port,
            cert_path: cert_path.to_path_buf(),
            key_path: key_path.to_path_buf(),
        },
        bind_addr: IpAddr::V4(Ipv4Addr::LOCALHOST),
        http_port,
        domain: None,
        logging: LoggingConfig {
            path: PathBuf::from("/tmp/test.log"),
            level: LevelFilter::INFO,
        },
        asterisk_release: None,
        tui_socket: PathBuf::from("/nonexistent/tui.sock"),
        sip_tls: None,
        scripts: Default::default(),
        trusted_proxies: Vec::new(),
    };
    let (shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel();

    let handle = tokio::spawn(run(config, test_app(), async move {
        let _ = shutdown_rx.await;
    }));
    tokio::time::sleep(Duration::from_millis(100)).await;

    let https_client = reqwest::Client::builder()
        .tls_danger_accept_invalid_certs(true)
        .build()
        .unwrap();
    let https_response = https_client
        .get(format!("https://127.0.0.1:{https_port}/ping"))
        .send()
        .await
        .unwrap();
    assert_eq!(https_response.text().await.unwrap(), "pong");

    let http_client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();
    let http_response = http_client
        .get(format!("http://127.0.0.1:{http_port}/anything"))
        .header("Host", "localhost")
        .send()
        .await
        .unwrap();
    assert_eq!(
        http_response.status(),
        reqwest::StatusCode::MOVED_PERMANENTLY
    );

    let _ = shutdown_tx.send(());
    tokio::time::timeout(Duration::from_secs(5), handle)
        .await
        .expect("run() did not shut down in time")
        .unwrap()
        .unwrap();
}

#[tokio::test]
async fn direct_tls_fails_cleanly_when_https_port_is_already_taken() {
    let http_port = yggdrasil_testkit::free_port();
    let https_port = yggdrasil_testkit::free_port();
    // Occupy the https port before calling run(), forcing a bind failure on
    // that listener while the http listener would otherwise succeed.
    let _blocker = std::net::TcpListener::bind(("127.0.0.1", https_port)).unwrap();
    let (cert_path, key_path) = write_self_signed_cert_and_key();
    let config = Config {
        mode: Mode::DirectTls {
            https_port,
            cert_path: cert_path.to_path_buf(),
            key_path: key_path.to_path_buf(),
        },
        bind_addr: IpAddr::V4(Ipv4Addr::LOCALHOST),
        http_port,
        domain: None,
        logging: LoggingConfig {
            path: PathBuf::from("/tmp/test.log"),
            level: LevelFilter::INFO,
        },
        asterisk_release: None,
        tui_socket: PathBuf::from("/nonexistent/tui.sock"),
        sip_tls: None,
        scripts: Default::default(),
        trusted_proxies: Vec::new(),
    };
    let (_shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel::<()>();

    let result = tokio::time::timeout(
        Duration::from_secs(5),
        run(config, test_app(), async move {
            let _ = shutdown_rx.await;
        }),
    )
    .await
    .expect("run() should fail promptly, not hang");

    assert!(result.is_err());
}

#[tokio::test]
async fn behind_proxy_serves_the_app_router_without_redirect() {
    let port = yggdrasil_testkit::free_port();
    let config = Config {
        mode: Mode::BehindProxy,
        bind_addr: IpAddr::V4(Ipv4Addr::LOCALHOST),
        http_port: port,
        domain: None,
        logging: LoggingConfig {
            path: PathBuf::from("/tmp/test.log"),
            level: LevelFilter::INFO,
        },
        asterisk_release: None,
        tui_socket: PathBuf::from("/nonexistent/tui.sock"),
        sip_tls: None,
        scripts: Default::default(),
        trusted_proxies: Vec::new(),
    };
    let (shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel();

    let handle = tokio::spawn(run(config, test_app(), async move {
        let _ = shutdown_rx.await;
    }));
    tokio::time::sleep(Duration::from_millis(100)).await;

    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();
    let response = client
        .get(format!("http://127.0.0.1:{port}/ping"))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), reqwest::StatusCode::OK);
    assert_eq!(response.text().await.unwrap(), "pong");

    let _ = shutdown_tx.send(());
    tokio::time::timeout(Duration::from_secs(5), handle)
        .await
        .expect("run() did not shut down in time")
        .unwrap()
        .unwrap();
}

/// Rotta del listener HTTP: risponde con il client e lo schema visti dallo
/// strato `client_addr_layer`.
async fn plain_echo(
    addr: Option<Extension<ClientAddr>>,
    scheme: Option<Extension<ClientScheme>>,
) -> String {
    let addr = addr.map_or("none".to_string(), |Extension(addr)| addr.0.to_string());
    let scheme = match scheme {
        Some(Extension(ClientScheme::Http)) => "http",
        Some(Extension(ClientScheme::Https)) => "https",
        None => "none",
    };
    format!("plain:{addr}:{scheme}")
}

#[tokio::test]
async fn direct_tls_plain_listener_serves_plain_app_routes_and_redirects_the_rest() {
    let http_port = yggdrasil_testkit::free_port();
    let https_port = yggdrasil_testkit::free_port();
    let (cert_path, key_path) = write_self_signed_cert_and_key();
    let config = Config {
        mode: Mode::DirectTls {
            https_port,
            cert_path: cert_path.to_path_buf(),
            key_path: key_path.to_path_buf(),
        },
        bind_addr: IpAddr::V4(Ipv4Addr::LOCALHOST),
        http_port,
        domain: None,
        logging: LoggingConfig {
            path: PathBuf::from("/tmp/test.log"),
            level: LevelFilter::INFO,
        },
        asterisk_release: None,
        tui_socket: PathBuf::from("/nonexistent/tui.sock"),
        sip_tls: None,
        scripts: Default::default(),
        trusted_proxies: Vec::new(),
    };
    let plain_app = Router::new().route("/_prov/{token}/{file}", get(plain_echo));
    let (shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel();

    let handle = tokio::spawn(run_with_plain(config, test_app(), plain_app, async move {
        let _ = shutdown_rx.await;
    }));
    tokio::time::sleep(Duration::from_millis(100)).await;

    let http_client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();
    let response = http_client
        .get(format!("http://127.0.0.1:{http_port}/_prov/a/b"))
        // Senza effetto: il peer non è un proxy fidato.
        .header("X-Forwarded-Proto", "https")
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), reqwest::StatusCode::OK);
    assert_eq!(response.text().await.unwrap(), "plain:127.0.0.1:http");

    let response = http_client
        .get(format!("http://127.0.0.1:{http_port}/acme/login"))
        .header("Host", "localhost")
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), reqwest::StatusCode::MOVED_PERMANENTLY);
    assert_eq!(
        response.headers().get("location").unwrap(),
        "https://localhost/acme/login"
    );

    // Un `/_prov` che non trova la rotta riceve 403 e mai un 301 con il
    // token nel `Location` (spec §9.2).
    for path in [
        "/_prov/0123456789abcdef0123456789abcdef/",
        "/_prov/0123456789abcdef0123456789abcdef",
        "/_prov/0123456789abcdef0123456789abcdef/a/b",
        "/_prov/x",
        "/_prov",
    ] {
        let response = http_client
            .get(format!("http://127.0.0.1:{http_port}{path}"))
            .header("Host", "localhost")
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), reqwest::StatusCode::FORBIDDEN, "{path}");
        assert!(response.headers().get("location").is_none(), "{path}");
        assert_eq!(
            response.headers().get("cache-control").unwrap(),
            "no-store",
            "{path}"
        );
        assert_eq!(
            response.headers().get("x-content-type-options").unwrap(),
            "nosniff",
            "{path}"
        );
        assert_eq!(
            response.text().await.unwrap(),
            yggdrasil_server::provisioning::http::PLAIN_HTTP_REFUSED
        );
    }
    // Un tenant che comincia con `_prov` non è il provisioning.
    let response = http_client
        .get(format!("http://127.0.0.1:{http_port}/_provx/login"))
        .header("Host", "localhost")
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), reqwest::StatusCode::MOVED_PERMANENTLY);

    // Le rotte dell'app principale restano solo sul listener HTTPS.
    let response = http_client
        .get(format!("http://127.0.0.1:{http_port}/ping"))
        .header("Host", "localhost")
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), reqwest::StatusCode::MOVED_PERMANENTLY);

    let _ = shutdown_tx.send(());
    tokio::time::timeout(Duration::from_secs(5), handle)
        .await
        .expect("run_with_plain() did not shut down in time")
        .unwrap()
        .unwrap();
}

/// Certificato DER e file PEM di una coppia firmata da sé per `localhost`.
fn self_signed_pair() -> (Vec<u8>, tempfile::TempPath, tempfile::TempPath) {
    let CertifiedKey { cert, signing_key } =
        generate_simple_self_signed(vec!["localhost".to_string()]).unwrap();
    let mut cert_file = tempfile::NamedTempFile::new().unwrap();
    cert_file.write_all(cert.pem().as_bytes()).unwrap();
    let mut key_file = tempfile::NamedTempFile::new().unwrap();
    key_file
        .write_all(signing_key.serialize_pem().as_bytes())
        .unwrap();
    (
        cert.der().to_vec(),
        cert_file.into_temp_path(),
        key_file.into_temp_path(),
    )
}

/// Certificato presentato dal listener HTTPS a una connessione nuova.
async fn served_certificate(https_port: u16) -> Vec<u8> {
    let client = reqwest::Client::builder()
        .tls_danger_accept_invalid_certs(true)
        .tls_info(true)
        .pool_max_idle_per_host(0)
        .build()
        .unwrap();
    let response = client
        .get(format!("https://127.0.0.1:{https_port}/ping"))
        .send()
        .await
        .unwrap();
    response
        .extensions()
        .get::<reqwest::tls::TlsInfo>()
        .and_then(|info| info.peer_certificate())
        .unwrap()
        .to_vec()
}

/// Il `RustlsConfig` del listener HTTPS di `direct_tls` è quello tenuto in
/// `SipTlsShared::https`: ricaricarlo cambia il certificato delle
/// connessioni nuove senza riavviare il listener (spec del SIP su TLS, §8.3).
#[tokio::test]
async fn https_listener_reloads_the_panel_certificate() {
    let http_port = yggdrasil_testkit::free_port();
    let https_port = yggdrasil_testkit::free_port();
    let (first_der, cert_path, key_path) = self_signed_pair();
    let (second_der, second_cert, second_key) = self_signed_pair();
    let config = Config {
        mode: Mode::DirectTls {
            https_port,
            cert_path: cert_path.to_path_buf(),
            key_path: key_path.to_path_buf(),
        },
        bind_addr: IpAddr::V4(Ipv4Addr::LOCALHOST),
        http_port,
        domain: None,
        logging: LoggingConfig {
            path: PathBuf::from("/tmp/test.log"),
            level: LevelFilter::INFO,
        },
        asterisk_release: None,
        tui_socket: PathBuf::from("/nonexistent/tui.sock"),
        sip_tls: None,
        scripts: Default::default(),
        trusted_proxies: Vec::new(),
    };
    let tls_config = yggdrasil_server::tls::load_tls_config(&cert_path, &key_path)
        .await
        .unwrap();
    let shared = yggdrasil_server::sip_tls::SipTlsShared::new(None);
    shared.set_https(tls_config.clone());
    let (shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel();
    let handle = tokio::spawn(yggdrasil_server::run_with_plain_tls(
        config,
        test_app(),
        Router::new(),
        Some(tls_config),
        async move {
            let _ = shutdown_rx.await;
        },
    ));
    tokio::time::sleep(Duration::from_millis(100)).await;

    assert_eq!(served_certificate(https_port).await, first_der);
    shared
        .https()
        .unwrap()
        .reload_from_pem_file(&second_cert, &second_key)
        .await
        .unwrap();
    assert_eq!(served_certificate(https_port).await, second_der);
    // Una coppia rotta non cambia nulla.
    assert!(
        shared
            .https()
            .unwrap()
            .reload_from_pem_file(&second_cert, &key_path)
            .await
            .is_err()
    );
    assert_eq!(served_certificate(https_port).await, second_der);

    let _ = shutdown_tx.send(());
    tokio::time::timeout(Duration::from_secs(5), handle)
        .await
        .expect("run_with_plain_tls() did not shut down in time")
        .unwrap()
        .unwrap();
}
