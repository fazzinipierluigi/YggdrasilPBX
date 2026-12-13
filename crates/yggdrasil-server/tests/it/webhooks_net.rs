//! Rete in uscita dei webhook: `deliver` contro destinatari axum
//! locali, con la politica dei test (loopback, radice TLS di prova, risolutore
//! a mano). Nessuna richiesta verso Internet.

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::Router;
use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::Response;
use axum_server::tls_rustls::RustlsConfig;
use hmac::{Hmac, Mac};
use rcgen::{BasicConstraints, CertificateParams, IsCa, Issuer, KeyPair};
use sha2::Sha256;
use yggdrasil_server::webhooks::net::{DestinationPolicy, OpenNetwork, deliver};
use yggdrasil_server::webhooks::policy::{AttemptError, AttemptOutcome};
use yggdrasil_server::webhooks::sign::{SignedRequest, generate_secret, secret_key};
use yggdrasil_server::webhooks::{WebhookTimings, WebhooksShared};
use yggdrasil_telephony::security::Cidr;

const BODY: &str = r#"{"id":"evt_1","type":"call.started","at":1,"tenant":"acme","data":{}}"#;

type Lookup = Arc<dyn Fn(&str) -> Option<Vec<IpAddr>> + Send + Sync>;

fn loopback() -> DestinationPolicy {
    DestinationPolicy {
        allow_loopback: true,
        ..Default::default()
    }
}

fn lookup_to(host: &'static str, ips: &[&str]) -> Lookup {
    let ips: Vec<IpAddr> = ips.iter().map(|ip| ip.parse().unwrap()).collect();
    Arc::new(move |name| (name == host).then(|| ips.clone()))
}

fn shared(policy: DestinationPolicy, timings: WebhookTimings) -> WebhooksShared {
    let shared = WebhooksShared::default();
    shared.set_policy(policy);
    shared.set_timings(timings);
    shared
}

fn quick() -> WebhookTimings {
    WebhookTimings {
        connect: Duration::from_millis(500),
        request: Duration::from_secs(2),
        ..WebhookTimings::default()
    }
}

fn url(scheme: &str, host: &str, addr: SocketAddr) -> reqwest::Url {
    reqwest::Url::parse(&format!("{scheme}://{host}:{}/hook?k=segreto", addr.port())).unwrap()
}

fn signed(secret: &str) -> SignedRequest {
    SignedRequest::build(
        "msg_test_1",
        "call.started",
        1,
        1_700_000_000,
        BODY,
        &[secret],
    )
}

async fn send(shared: &WebhooksShared, url: &reqwest::Url) -> AttemptOutcome {
    let request = signed(&generate_secret());
    deliver(shared, "acme", url, &request, BODY).await
}

async fn serve_http(app: Router) -> SocketAddr {
    let listener = tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .await
        .unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    addr
}

/// Ascolta e conta le connessioni accolte senza mai rispondere.
async fn connection_counter() -> (SocketAddr, Arc<AtomicUsize>) {
    let listener = tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .await
        .unwrap();
    let addr = listener.local_addr().unwrap();
    let count = Arc::new(AtomicUsize::new(0));
    let seen = count.clone();
    tokio::spawn(async move {
        let mut held = Vec::new();
        while let Ok((stream, _)) = listener.accept().await {
            seen.fetch_add(1, Ordering::SeqCst);
            held.push(stream);
        }
    });
    (addr, count)
}

#[derive(Clone, Default)]
struct Recorder {
    seen: Arc<Mutex<Vec<(HeaderMap, String)>>>,
}

async fn record(State(recorder): State<Recorder>, request: Request) -> StatusCode {
    let (parts, body) = request.into_parts();
    let bytes = axum::body::to_bytes(body, usize::MAX).await.unwrap();
    recorder
        .seen
        .lock()
        .unwrap()
        .push((parts.headers, String::from_utf8(bytes.to_vec()).unwrap()));
    StatusCode::OK
}

async fn recording_receiver() -> (SocketAddr, Recorder) {
    let recorder = Recorder::default();
    let app = Router::new().fallback(record).with_state(recorder.clone());
    (serve_http(app).await, recorder)
}

fn hmac_of(key: &[u8], id: &str, timestamp: i64, body: &str) -> String {
    use base64::Engine;
    let mut mac = Hmac::<Sha256>::new_from_slice(key).unwrap();
    mac.update(format!("{id}.{timestamp}.{body}").as_bytes());
    base64::engine::general_purpose::STANDARD.encode(mac.finalize().into_bytes())
}

#[tokio::test]
async fn delivers_with_signature() {
    let (addr, recorder) = recording_receiver().await;
    let secret = generate_secret();
    let shared = shared(loopback(), quick());
    let request = signed(&secret);

    let outcome = deliver(
        &shared,
        "acme",
        &url("http", "127.0.0.1", addr),
        &request,
        BODY,
    )
    .await;

    assert_eq!(outcome.status_code, Some(200));
    assert_eq!(outcome.error, None);
    let seen = recorder.seen.lock().unwrap();
    assert_eq!(seen.len(), 1);
    let (headers, body) = &seen[0];
    assert_eq!(body, BODY);
    let value = |name: &str| headers.get(name).unwrap().to_str().unwrap().to_string();
    assert_eq!(value("webhook-id"), "msg_test_1");
    assert_eq!(value("webhook-timestamp"), "1700000000");
    assert_eq!(value("content-type"), "application/json");
    assert_eq!(
        value("user-agent"),
        format!("Yggdrasil-Webhooks/{}", env!("CARGO_PKG_VERSION"))
    );
    assert_eq!(value("yggdrasil-event"), "call.started");
    assert_eq!(value("yggdrasil-attempt"), "1");
    assert!(headers.get("cookie").is_none());
    assert!(headers.get("authorization").is_none());
    let expected = hmac_of(
        &secret_key(&secret).unwrap(),
        "msg_test_1",
        1_700_000_000,
        BODY,
    );
    assert_eq!(value("webhook-signature"), format!("v1,{expected}"));
}

/// CA di prova e foglia per `localhost`, in PEM.
struct TestPki {
    ca_pem: String,
    leaf_pem: String,
    leaf_key_pem: String,
}

fn test_pki() -> TestPki {
    let ca_key = KeyPair::generate().unwrap();
    let mut ca_params = CertificateParams::new(Vec::<String>::new()).unwrap();
    ca_params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    let ca = ca_params.self_signed(&ca_key).unwrap();
    let issuer = Issuer::new(ca_params, ca_key);
    let leaf_key = KeyPair::generate().unwrap();
    let leaf_params = CertificateParams::new(vec!["localhost".to_string()]).unwrap();
    let leaf = leaf_params.signed_by(&leaf_key, &issuer).unwrap();
    TestPki {
        ca_pem: ca.pem(),
        leaf_pem: leaf.pem(),
        leaf_key_pem: leaf_key.serialize_pem(),
    }
}

async fn serve_https(app: Router, pki: &TestPki) -> SocketAddr {
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    let config = RustlsConfig::from_pem(
        pki.leaf_pem.clone().into_bytes(),
        pki.leaf_key_pem.clone().into_bytes(),
    )
    .await
    .unwrap();
    let listener = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    listener.set_nonblocking(true).unwrap();
    let addr = listener.local_addr().unwrap();
    let server = axum_server::from_tcp_rustls(listener, config).unwrap();
    tokio::spawn(async move {
        let _ = server.serve(app.into_make_service()).await;
    });
    addr
}

fn localhost_lookup() -> Lookup {
    lookup_to("localhost", &["127.0.0.1"])
}

#[tokio::test]
async fn https_with_test_root() {
    let pki = test_pki();
    let (_, recorder) = recording_receiver().await;
    let app = Router::new().fallback(record).with_state(recorder.clone());
    let addr = serve_https(app, &pki).await;
    let policy = DestinationPolicy {
        allow_loopback: true,
        extra_root_pem: Some(Arc::new(pki.ca_pem.clone().into_bytes())),
        lookup: Some(localhost_lookup()),
        ..Default::default()
    };
    let shared = shared(policy, quick());

    let outcome = send(&shared, &url("https", "localhost", addr)).await;

    assert_eq!(outcome.error, None, "{outcome:?}");
    assert_eq!(outcome.status_code, Some(200));
    assert_eq!(recorder.seen.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn https_without_root_is_tls() {
    let pki = test_pki();
    let (_, recorder) = recording_receiver().await;
    let app = Router::new().fallback(record).with_state(recorder.clone());
    let addr = serve_https(app, &pki).await;
    let policy = DestinationPolicy {
        allow_loopback: true,
        extra_root_pem: None,
        lookup: Some(localhost_lookup()),
        ..Default::default()
    };
    let shared = shared(policy, quick());

    let outcome = send(&shared, &url("https", "localhost", addr)).await;

    assert_eq!(outcome.error, Some(AttemptError::Tls), "{outcome:?}");
    assert_eq!(outcome.status_code, None);
    assert!(recorder.seen.lock().unwrap().is_empty());
}

#[tokio::test]
async fn redirect_not_followed() {
    let (target, target_count) = connection_counter().await;
    let location = format!("http://127.0.0.1:{}/dove", target.port());
    let app = Router::new().fallback(move || {
        let location = location.clone();
        async move {
            Response::builder()
                .status(StatusCode::FOUND)
                .header(header::LOCATION, location)
                .body(Body::empty())
                .unwrap()
        }
    });
    let addr = serve_http(app).await;
    let shared = shared(loopback(), quick());

    let outcome = send(&shared, &url("http", "127.0.0.1", addr)).await;

    assert_eq!(outcome.status_code, Some(302));
    assert_eq!(outcome.error, Some(AttemptError::Redirect));
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(target_count.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn http_status_and_retry_after() {
    let app = Router::new().fallback(|| async {
        Response::builder()
            .status(StatusCode::SERVICE_UNAVAILABLE)
            .header(header::RETRY_AFTER, "7")
            .body(Body::empty())
            .unwrap()
    });
    let addr = serve_http(app).await;
    let shared = shared(loopback(), quick());

    let outcome = send(&shared, &url("http", "127.0.0.1", addr)).await;

    assert_eq!(outcome.status_code, Some(503));
    assert_eq!(outcome.error, Some(AttemptError::HttpStatus));
    assert_eq!(outcome.retry_after, Some(Duration::from_secs(7)));
}

#[tokio::test]
async fn timeout_is_timeout() {
    let app = Router::new().fallback(|| async {
        tokio::time::sleep(Duration::from_secs(5)).await;
        StatusCode::OK
    });
    let addr = serve_http(app).await;
    let timings = WebhookTimings {
        request: Duration::from_millis(300),
        ..quick()
    };
    let shared = shared(loopback(), timings);

    let outcome = send(&shared, &url("http", "127.0.0.1", addr)).await;

    assert_eq!(outcome.error, Some(AttemptError::Timeout), "{outcome:?}");
    assert!(outcome.duration < Duration::from_secs(2));
}

#[tokio::test]
async fn trickling_body_times_out() {
    let app = Router::new().fallback(|| async {
        let stream = futures::stream::unfold((), |()| async {
            tokio::time::sleep(Duration::from_millis(100)).await;
            Some((
                Ok::<_, std::io::Error>(axum::body::Bytes::from_static(b"x")),
                (),
            ))
        });
        Body::from_stream(stream)
    });
    let addr = serve_http(app).await;
    let timings = WebhookTimings {
        request: Duration::from_millis(600),
        ..quick()
    };
    let shared = shared(loopback(), timings);
    let started = Instant::now();

    let outcome = send(&shared, &url("http", "127.0.0.1", addr)).await;

    assert_eq!(outcome.error, Some(AttemptError::Timeout), "{outcome:?}");
    assert!(started.elapsed() < Duration::from_secs(3));
}

#[tokio::test]
async fn huge_body_reads_at_most_4k() {
    let sent = Arc::new(AtomicUsize::new(0));
    let counter = sent.clone();
    let app = Router::new().fallback(move || {
        let counter = counter.clone();
        async move {
            // 50 MiB a pezzi da 64 KiB, uno ogni 5 ms (4 s in tutto).
            let stream = futures::stream::unfold(0usize, move |sent_chunks| {
                let counter = counter.clone();
                async move {
                    if sent_chunks >= 800 {
                        return None;
                    }
                    tokio::time::sleep(Duration::from_millis(5)).await;
                    counter.fetch_add(1, Ordering::SeqCst);
                    Some((
                        Ok::<_, std::io::Error>(axum::body::Bytes::from(vec![b'x'; 65_536])),
                        sent_chunks + 1,
                    ))
                }
            });
            Body::from_stream(stream)
        }
    });
    let addr = serve_http(app).await;
    let shared = shared(loopback(), quick());

    let outcome = send(&shared, &url("http", "127.0.0.1", addr)).await;

    assert_eq!(outcome.status_code, Some(200));
    assert_eq!(outcome.error, None, "{outcome:?}");
    assert!(outcome.duration < Duration::from_secs(1), "{outcome:?}");
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(
        sent.load(Ordering::SeqCst) < 200,
        "il destinatario ha potuto mandare {} pezzi",
        sent.load(Ordering::SeqCst)
    );
}

#[tokio::test]
async fn resolver_blocks_forbidden_answer() {
    let (addr, count) = connection_counter().await;
    let policy = DestinationPolicy {
        allow_loopback: false,
        extra_root_pem: None,
        lookup: Some(lookup_to("vietato.test", &["127.0.0.1"])),
        ..Default::default()
    };
    let shared = shared(policy, quick());

    let outcome = send(&shared, &url("https", "vietato.test", addr)).await;

    assert_eq!(outcome.error, Some(AttemptError::BlockedAddress));
    assert_eq!(count.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn resolver_rejects_mixed_answer() {
    let (addr, count) = connection_counter().await;
    let policy = DestinationPolicy {
        lookup: Some(lookup_to("misto.test", &["8.8.8.8", "10.0.0.1"])),
        ..Default::default()
    };
    let shared = shared(policy, quick());

    let outcome = send(&shared, &url("https", "misto.test", addr)).await;

    assert_eq!(outcome.error, Some(AttemptError::BlockedAddress));
    assert_eq!(count.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn unresolvable_name_is_dns() {
    let (addr, count) = connection_counter().await;
    // Il risolutore di prova risponde «non risolto»: nessuna query DNS esce
    // dall'host.
    let policy = DestinationPolicy {
        lookup: Some(lookup_to("nome-che-non-esiste.test", &[])),
        ..Default::default()
    };
    let shared = shared(policy, quick());
    let target = reqwest::Url::parse(&format!(
        "https://nome-che-non-esiste.test:{}/",
        addr.port()
    ))
    .unwrap();

    let outcome = send(&shared, &target).await;

    assert_eq!(outcome.error, Some(AttemptError::Dns), "{outcome:?}");
    assert_eq!(count.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn refused_connection_is_connect() {
    let free = {
        let listener = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        listener.local_addr().unwrap()
    };
    let shared = shared(loopback(), quick());

    let outcome = send(&shared, &url("http", "127.0.0.1", free)).await;

    assert_eq!(outcome.error, Some(AttemptError::Connect), "{outcome:?}");
}

#[tokio::test]
async fn literal_ip_checked_without_resolver() {
    let (addr, count) = connection_counter().await;
    let shared = shared(DestinationPolicy::default(), quick());

    let outcome = send(&shared, &url("http", "127.0.0.1", addr)).await;

    assert_eq!(outcome.error, Some(AttemptError::BlockedAddress));
    assert_eq!(count.load(Ordering::SeqCst), 0);
}

/// Credenziali nell'URL: nessun invio (niente `Authorization` implicita),
/// anche verso una destinazione ammessa.
#[tokio::test]
async fn credentials_in_url_never_sent() {
    let (addr, count) = connection_counter().await;
    let shared = shared(loopback(), quick());
    for raw in [
        format!("http://utente:parola@127.0.0.1:{}/hook", addr.port()),
        format!("http://utente@127.0.0.1:{}/hook", addr.port()),
    ] {
        let target = reqwest::Url::parse(&raw).unwrap();
        let outcome = send(&shared, &target).await;
        assert_eq!(outcome.error, Some(AttemptError::Internal), "{raw}");
        assert_eq!(outcome.status_code, None);
    }
    assert_eq!(count.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn plain_http_to_public_is_insecure() {
    let policy = DestinationPolicy {
        lookup: Some(lookup_to("pubblico.test", &["8.8.8.8"])),
        ..Default::default()
    };
    let shared = shared(policy, quick());
    let target = reqwest::Url::parse("http://pubblico.test/hook").unwrap();

    let outcome = send(&shared, &target).await;

    assert_eq!(outcome.error, Some(AttemptError::InsecureUrl));
    assert_eq!(outcome.status_code, None);
}

#[tokio::test]
async fn env_proxy_ignored() {
    let (proxy, proxy_count) = connection_counter().await;
    // SAFETY: un solo test per processo (nextest, `packaging/dev/test.sh`):
    // nessun altro thread legge l'ambiente mentre lo si cambia.
    unsafe {
        std::env::set_var("HTTP_PROXY", format!("http://{proxy}"));
        std::env::set_var("HTTPS_PROXY", format!("http://{proxy}"));
        std::env::set_var("ALL_PROXY", format!("http://{proxy}"));
        std::env::remove_var("NO_PROXY");
        std::env::remove_var("no_proxy");
    }
    let (addr, recorder) = recording_receiver().await;
    let shared = shared(loopback(), quick());

    let outcome = send(&shared, &url("http", "127.0.0.1", addr)).await;

    assert_eq!(outcome.error, None, "{outcome:?}");
    assert_eq!(recorder.seen.lock().unwrap().len(), 1);
    assert_eq!(proxy_count.load(Ordering::SeqCst), 0);
}

/// Politica dei test in cui il loopback è `internal`: `interno.test` vi
/// risolve e passa solo con `127.0.0.0/8` aperta per il tenant.
fn loopback_internal() -> DestinationPolicy {
    DestinationPolicy {
        loopback_as_internal: true,
        lookup: Some(lookup_to("interno.test", &["127.0.0.1"])),
        ..Default::default()
    }
}

fn loopback_network() -> OpenNetwork {
    OpenNetwork {
        network: Cidr::parse("127.0.0.0/8").unwrap(),
        tenants: Some(vec!["acme".to_string()]),
    }
}

#[tokio::test]
async fn client_per_tenant_reads_networks_live() {
    let (addr, count) = connection_counter().await;
    let timings = WebhookTimings {
        connect: Duration::from_millis(300),
        request: Duration::from_millis(600),
        ..WebhookTimings::default()
    };
    let shared = shared(loopback_internal(), timings);
    let target = url("http", "interno.test", addr);

    let closed = send(&shared, &target).await;
    assert_eq!(closed.error, Some(AttemptError::BlockedAddress));
    assert_eq!(count.load(Ordering::SeqCst), 0);

    shared.set_networks(vec![loopback_network()]);
    // La rete aperta vale dalla connessione successiva. Il destinatario non
    // risponde, ma l'errore non è più il blocco.
    let open = send(&shared, &target).await;
    assert_eq!(open.error, Some(AttemptError::Timeout), "{open:?}");
    assert_eq!(count.load(Ordering::SeqCst), 1);

    // Un altro tenant non vede la rete.
    let request = signed(&generate_secret());
    let other = deliver(&shared, "beta", &target, &request, BODY).await;
    assert_eq!(other.error, Some(AttemptError::BlockedAddress));
    assert_eq!(count.load(Ordering::SeqCst), 1);
}

/// Chiudere una rete ferma anche le connessioni keep-alive già nel pool del
/// client del tenant: il tentativo successivo passa dal risolutore e trova
/// la rete chiusa.
#[tokio::test]
async fn closing_network_drops_pooled_connections() {
    let (addr, recorder) = recording_receiver().await;
    let shared = shared(loopback_internal(), quick());
    let target = url("http", "interno.test", addr);
    shared.set_networks(vec![loopback_network()]);

    // Due invii: il secondo riusa la connessione del primo.
    for _ in 0..2 {
        let outcome = send(&shared, &target).await;
        assert_eq!(outcome.error, None, "{outcome:?}");
        assert_eq!(outcome.status_code, Some(200));
    }

    shared.set_networks(Vec::new());
    let closed = send(&shared, &target).await;

    assert_eq!(
        closed.error,
        Some(AttemptError::BlockedAddress),
        "{closed:?}"
    );
    assert_eq!(recorder.seen.lock().unwrap().len(), 2);
}
