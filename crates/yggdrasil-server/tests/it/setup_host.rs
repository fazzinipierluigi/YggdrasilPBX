//! In modalità setup (wizard aperto a chiunque raggiunga la porta) le
//! richieste con un `Host` che è un nome DNS diverso da `localhost` ricevono
//! 403: difesa dal DNS rebinding (una pagina di un altro sito che risolve il
//! proprio nome verso l'indirizzo del server, con `Origin` e `Host` entrambi
//! dell'attaccante, passerebbe il controllo d'origine). Passano gli IP
//! letterali (IPv4, IPv6 tra parentesi quadre) e `localhost`, con o senza
//! porta.

use axum::http::{StatusCode, header};
use tower::ServiceExt;

async fn state() -> yggdrasil_server::AppState {
    // Nessuna richiesta di questi test tocca MongoDB (`/healthz`).
    let mongo = yggdrasil_db::MongoContext::connect("mongodb://127.0.0.1:1/")
        .await
        .unwrap();
    yggdrasil_server::AppState {
        contacts_lookup: Default::default(),
        mongo: std::sync::Arc::new(mongo),
        key: axum_extra::extract::cookie::Key::generate(),
        shutdown: tokio_util::sync::CancellationToken::new(),
        asterisk_reload: std::sync::Arc::new(tokio::sync::Notify::new()),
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

async fn get_with_host(uri: &str, host: Option<&str>) -> (StatusCode, String) {
    let app = yggdrasil_server::setup::setup_app(state().await, None);
    let mut request = axum::http::Request::builder().uri(uri);
    if let Some(host) = host {
        request = request.header(header::HOST, host);
    }
    let response = app
        .oneshot(request.body(axum::body::Body::empty()).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let body = axum::body::to_bytes(response.into_body(), 1024 * 1024)
        .await
        .unwrap();
    (status, String::from_utf8_lossy(&body).to_string())
}

#[tokio::test]
async fn foreign_dns_names_are_rejected_in_setup_mode() {
    for host in [
        "evil.example",
        "evil.example:8080",
        "localhost.evil.example",
        "pbx.azienda.it:443",
        "::1",
    ] {
        for uri in ["/healthz", "/setup", "/setup/api/setup_save_config"] {
            let (status, body) = get_with_host(uri, Some(host)).await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{host} {uri}");
            assert!(body.contains("Accesso negato"), "{host} {uri}: {body}");
        }
    }
}

/// Con HTTP/2 l'host arriva come `:authority` e non c'è un header `Host`:
/// la guardia controlla l'authority dell'URI.
#[tokio::test]
async fn foreign_authority_without_host_header_is_rejected() {
    for uri in [
        "http://evil.example/healthz",
        "https://evil.example:8443/setup",
    ] {
        let (status, body) = get_with_host(uri, None).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{uri}");
        assert!(body.contains("Accesso negato"), "{uri}: {body}");
    }
    for uri in [
        "http://127.0.0.1:8080/healthz",
        "https://[::1]:8443/healthz",
    ] {
        let (status, body) = get_with_host(uri, None).await;
        assert_eq!(status, StatusCode::OK, "{uri}: {body}");
    }
}

#[tokio::test]
async fn ip_literals_and_localhost_pass_in_setup_mode() {
    for host in [
        "localhost",
        "LocalHost:8080",
        "127.0.0.1",
        "127.0.0.1:8080",
        "[::1]",
        "[::1]:8443",
        "192.168.1.10",
        "192.168.1.10:80",
        "[fd00::1]:8080",
    ] {
        let (status, body) = get_with_host("/healthz", Some(host)).await;
        assert_eq!(status, StatusCode::OK, "{host}: {body}");
        assert_eq!(body, "ok", "{host}");
    }
    // Senza `Host` (HTTP/1.0, client locali): passa.
    let (status, _) = get_with_host("/healthz", None).await;
    assert_eq!(status, StatusCode::OK);
}
