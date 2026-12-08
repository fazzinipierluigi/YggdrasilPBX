use axum::{Router, extract::Extension, middleware, response::IntoResponse, routing::get};
use rcgen::{CertifiedKey, generate_simple_self_signed};
use std::io::Write;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tokio::net::TcpListener;
use tracing::level_filters::LevelFilter;
use yggdrasil_server::{
    ClientAddr, ClientInfoConfig, ClientScheme, Config, LoggingConfig, Mode, client_addr_layer, run,
};
use yggdrasil_telephony::security::Cidr;

async fn echo_client_info(
    addr: Option<Extension<ClientAddr>>,
    Extension(scheme): Extension<ClientScheme>,
) -> impl IntoResponse {
    let Some(Extension(addr)) = addr else {
        return "unknown".to_string();
    };
    let scheme_str = match scheme {
        ClientScheme::Http => "http",
        ClientScheme::Https => "https",
    };
    format!("{}:{scheme_str}", addr.0)
}

fn echo_app() -> Router {
    Router::new().route("/", get(echo_client_info))
}

fn cidrs(values: &[&str]) -> Vec<Cidr> {
    values.iter().map(|v| Cidr::parse(v).unwrap()).collect()
}

/// Server con lo strato `client_addr_layer` e i proxy fidati dati; il peer
/// dei test è sempre 127.0.0.1.
async fn start_server(trusted: Vec<Cidr>) -> String {
    let app = echo_app().layer(middleware::from_fn_with_state(
        Arc::new(ClientInfoConfig {
            trusted_proxies: trusted,
            tls_listener: false,
        }),
        client_addr_layer,
    ));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(
            listener,
            app.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .await
        .unwrap();
    });
    format!("http://{addr}")
}

async fn body_for(base_url: &str, headers: &[(&str, &str)]) -> String {
    let mut request = reqwest::Client::new().get(base_url);
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    request.send().await.unwrap().text().await.unwrap()
}

fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

fn config_for(mode: Mode, http_port: u16, trusted_proxies: Vec<Cidr>) -> Config {
    Config {
        mode,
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
        trusted_proxies,
    }
}

#[tokio::test]
async fn uses_forwarded_headers_from_a_trusted_peer() {
    let base_url = start_server(cidrs(&["127.0.0.1/32", "10.0.0.0/8"])).await;

    let body = body_for(
        &base_url,
        &[
            ("X-Forwarded-For", "203.0.113.7, 10.0.0.1"),
            ("X-Forwarded-Proto", "https"),
        ],
    )
    .await;

    assert_eq!(body, "203.0.113.7:https");
}

#[tokio::test]
async fn falls_back_to_peer_address_and_http_when_headers_absent() {
    let base_url = start_server(cidrs(&["127.0.0.1/32"])).await;

    let body = body_for(&base_url, &[]).await;

    assert_eq!(body, "127.0.0.1:http");
}

#[tokio::test]
async fn xff_from_untrusted_peer_is_ignored() {
    // Il peer (127.0.0.1) non è fra i proxy fidati: né l'IP né lo schema
    // dell'header contano.
    let base_url = start_server(cidrs(&["10.0.0.0/8"])).await;

    let body = body_for(
        &base_url,
        &[
            ("X-Forwarded-For", "203.0.113.7"),
            ("X-Forwarded-Proto", "https"),
        ],
    )
    .await;

    assert_eq!(body, "127.0.0.1:http");
}

#[tokio::test]
async fn xff_is_walked_right_to_left_skipping_trusted_proxies() {
    let base_url = start_server(cidrs(&["127.0.0.1/32", "10.0.0.0/8"])).await;

    // 1.1.1.1 l'ha scritto il client; il proxy 10.0.0.2 ha aggiunto
    // 203.0.113.7; l'ultimo 10.0.0.3 è un altro proxy fidato.
    let body = body_for(
        &base_url,
        &[(
            "X-Forwarded-For",
            "1.1.1.1, 203.0.113.7, 10.0.0.2, 10.0.0.3",
        )],
    )
    .await;

    assert_eq!(body, "203.0.113.7:http");
}

#[tokio::test]
async fn xff_garbage_from_a_trusted_peer_leaves_the_client_unknown() {
    let base_url = start_server(cidrs(&["127.0.0.1/32"])).await;

    for header in [
        "   ",
        ",,",
        "unknown",
        "[2001:db8::1]:443",
        "not an ip, , unknown",
        "203.0.113.7, unknown",
    ] {
        let body = body_for(&base_url, &[("X-Forwarded-For", header)]).await;
        assert_eq!(body, "unknown", "header {header:?}");
    }
}

#[tokio::test]
async fn xff_with_non_ascii_bytes_is_not_dropped() {
    let base_url = start_server(cidrs(&["127.0.0.1/32"])).await;
    let get = |value: &'static [u8]| {
        let base_url = base_url.clone();
        async move {
            reqwest::Client::new()
                .get(&base_url)
                .header(
                    "X-Forwarded-For",
                    reqwest::header::HeaderValue::from_bytes(value).unwrap(),
                )
                .send()
                .await
                .unwrap()
                .text()
                .await
                .unwrap()
        }
    };

    // Il client non diventa il loopback: o l'IP vero a destra, o sconosciuto.
    assert_eq!(get(b"\xff\xfe, 203.0.113.7").await, "203.0.113.7:http");
    assert_eq!(get(b"\xff").await, "unknown");
    assert_eq!(get(b"203.0.113.7, \xff").await, "unknown");
}

#[tokio::test]
async fn two_xff_lines_are_joined_and_the_last_one_wins() {
    let base_url = start_server(cidrs(&["127.0.0.1/32"])).await;

    let body = reqwest::Client::new()
        .get(&base_url)
        .header("X-Forwarded-For", "1.1.1.1")
        .header("X-Forwarded-For", "203.0.113.7")
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();

    assert_eq!(body, "203.0.113.7:http");
}

#[tokio::test]
async fn mapped_v6_peer_is_canonicalized() {
    use tower::ServiceExt;
    // Un listener dual-stack mostra i peer IPv4 come ::ffff:a.b.c.d.
    let app = echo_app().layer(middleware::from_fn_with_state(
        Arc::new(ClientInfoConfig {
            trusted_proxies: cidrs(&["127.0.0.1/32"]),
            tls_listener: false,
        }),
        client_addr_layer,
    ));
    for (peer, forwarded, expected) in [
        ("::ffff:198.51.100.9", None, "198.51.100.9:http"),
        // Un proxy fidato scritto così resta fidato.
        (
            "::ffff:127.0.0.1",
            Some("::ffff:203.0.113.7"),
            "203.0.113.7:http",
        ),
    ] {
        let mut request = axum::http::Request::builder().uri("/");
        if let Some(value) = forwarded {
            request = request.header("x-forwarded-for", value);
        }
        let mut request = request.body(axum::body::Body::empty()).unwrap();
        request
            .extensions_mut()
            .insert(axum::extract::ConnectInfo(SocketAddr::new(
                peer.parse().unwrap(),
                4000,
            )));
        let response = app.clone().oneshot(request).await.unwrap();
        let bytes = axum::body::to_bytes(response.into_body(), 1024)
            .await
            .unwrap();
        assert_eq!(std::str::from_utf8(&bytes).unwrap(), expected);
    }
}

#[tokio::test]
async fn direct_http_sets_client_addr_from_the_peer() {
    let port = free_port();
    // Anche con proxy fidati configurati, fuori da behind_proxy non valgono.
    let config = config_for(Mode::DirectHttp, port, cidrs(&["127.0.0.1/32"]));
    let (shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel();
    let handle = tokio::spawn(run(config, echo_app(), async move {
        let _ = shutdown_rx.await;
    }));
    tokio::time::sleep(Duration::from_millis(100)).await;

    let body = body_for(
        &format!("http://127.0.0.1:{port}/"),
        &[
            ("X-Forwarded-For", "203.0.113.7"),
            ("X-Forwarded-Proto", "https"),
        ],
    )
    .await;
    assert_eq!(body, "127.0.0.1:http");

    let _ = shutdown_tx.send(());
    handle.await.unwrap().unwrap();
}

#[tokio::test]
async fn behind_proxy_trusts_the_configured_proxies() {
    let port = free_port();
    let config = config_for(Mode::BehindProxy, port, cidrs(&["127.0.0.1/32"]));
    let (shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel();
    let handle = tokio::spawn(run(config, echo_app(), async move {
        let _ = shutdown_rx.await;
    }));
    tokio::time::sleep(Duration::from_millis(100)).await;

    let body = body_for(
        &format!("http://127.0.0.1:{port}/"),
        &[
            ("X-Forwarded-For", "203.0.113.7"),
            ("X-Forwarded-Proto", "https"),
        ],
    )
    .await;
    assert_eq!(body, "203.0.113.7:https");

    let _ = shutdown_tx.send(());
    handle.await.unwrap().unwrap();
}

#[tokio::test]
async fn direct_tls_sets_client_addr_from_the_peer() {
    let http_port = free_port();
    let https_port = free_port();
    let CertifiedKey { cert, signing_key } =
        generate_simple_self_signed(vec!["localhost".to_string()]).unwrap();
    let mut cert_file = tempfile::NamedTempFile::new().unwrap();
    cert_file.write_all(cert.pem().as_bytes()).unwrap();
    let mut key_file = tempfile::NamedTempFile::new().unwrap();
    key_file
        .write_all(signing_key.serialize_pem().as_bytes())
        .unwrap();
    let config = config_for(
        Mode::DirectTls {
            https_port,
            cert_path: cert_file.path().to_path_buf(),
            key_path: key_file.path().to_path_buf(),
        },
        http_port,
        Vec::new(),
    );
    let (shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel();
    let handle = tokio::spawn(run(config, echo_app(), async move {
        let _ = shutdown_rx.await;
    }));
    tokio::time::sleep(Duration::from_millis(200)).await;

    let client = reqwest::Client::builder()
        .tls_danger_accept_invalid_certs(true)
        .build()
        .unwrap();
    let body = client
        .get(format!("https://127.0.0.1:{https_port}/"))
        .header("X-Forwarded-For", "203.0.113.7")
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    // Il listener TLS sa da sé che la connessione è cifrata.
    assert_eq!(body, "127.0.0.1:https");

    let _ = shutdown_tx.send(());
    handle.await.unwrap().unwrap();
}

/// Corpo di `echo_app` per una richiesta passata dallo strato con la
/// configurazione data, dal peer e con gli header dati.
async fn layered_body(config: ClientInfoConfig, peer: &str, headers: &[(&str, &str)]) -> String {
    use tower::ServiceExt;
    let app = echo_app().layer(middleware::from_fn_with_state(
        Arc::new(config),
        client_addr_layer,
    ));
    let mut request = axum::http::Request::builder().uri("/");
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    let mut request = request.body(axum::body::Body::empty()).unwrap();
    request.extensions_mut().insert(axum::extract::ConnectInfo(
        peer.parse::<SocketAddr>().unwrap(),
    ));
    let response = app.oneshot(request).await.unwrap();
    let bytes = axum::body::to_bytes(response.into_body(), 1024)
        .await
        .unwrap();
    String::from_utf8(bytes.to_vec()).unwrap()
}

#[tokio::test]
async fn tls_listener_marks_https_even_without_forwarded_proto() {
    let config = ClientInfoConfig {
        trusted_proxies: Vec::new(),
        tls_listener: true,
    };
    let body = layered_body(config, "203.0.113.7:5060", &[]).await;
    assert_eq!(body, "203.0.113.7:https");
}

#[tokio::test]
async fn plain_listener_ignores_forwarded_proto_from_untrusted_peer() {
    let config = ClientInfoConfig {
        trusted_proxies: Vec::new(),
        tls_listener: false,
    };
    let body = layered_body(
        config,
        "203.0.113.7:5060",
        &[("X-Forwarded-Proto", "https")],
    )
    .await;
    assert_eq!(body, "203.0.113.7:http");
}
