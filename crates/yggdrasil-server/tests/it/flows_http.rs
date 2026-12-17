//! Passi HTTP del motore sul server (Task 6): `webhooks::net::send_step`
//! contro destinatari axum sul loopback, con la politica dei test. Le
//! richieste nascono da `heimdall::http::prepare` come nel motore. Nessuna
//! richiesta verso Internet.

use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Router;
use axum::extract::{Request, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use base64::Engine;
use serde_json::{Value, json};
use yggdrasil_heimdall::compile::{CStep, Mode, compile};
use yggdrasil_heimdall::error::StepErrorCode;
use yggdrasil_heimdall::http::{PreparedRequest, prepare};
use yggdrasil_heimdall::vars::{Predefined, Vars};
use yggdrasil_server::webhooks::WebhooksShared;
use yggdrasil_server::webhooks::net::{DestinationPolicy, send_step};
use yggdrasil_vault::SecretKind;
use zeroize::Zeroizing;

const SECRET_ID: &str = "6760a1b2c3d4e5f607182930";
const TIMEOUT: Duration = Duration::from_secs(5);

/// Richieste ricevute: intestazioni (nome in minuscolo) e query.
type Seen = Arc<Mutex<Vec<(HashMap<String, String>, String)>>>;

async fn serve(app: Router) -> SocketAddr {
    let listener = tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .await
        .unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    addr
}

async fn record(State(seen): State<Seen>, request: Request) -> StatusCode {
    let headers = request
        .headers()
        .iter()
        .map(|(name, value)| {
            (
                name.as_str().to_string(),
                value.to_str().unwrap_or_default().to_string(),
            )
        })
        .collect();
    let query = request.uri().query().unwrap_or_default().to_string();
    seen.lock().unwrap().push((headers, query));
    StatusCode::NO_CONTENT
}

fn shared(policy: DestinationPolicy) -> WebhooksShared {
    let shared = WebhooksShared::default();
    shared.set_policy(policy);
    shared
}

/// Loopback ammesso; `svc.test` al loopback, `meta.test` ai metadati,
/// `pub.test` a un indirizzo pubblico.
fn loopback() -> DestinationPolicy {
    DestinationPolicy {
        allow_loopback: true,
        lookup: Some(Arc::new(|name: &str| {
            let ip: IpAddr = match name {
                "svc.test" => "127.0.0.1".parse().unwrap(),
                "meta.test" => "169.254.169.254".parse().unwrap(),
                "pub.test" => "93.184.216.34".parse().unwrap(),
                _ => return None,
            };
            Some(vec![ip])
        })),
        ..DestinationPolicy::default()
    }
}

fn vars() -> Vars {
    Vars::new(Predefined {
        caller_number: "3331234567".into(),
        caller_name: String::new(),
        caller_extension: String::new(),
        dialed: "600".into(),
        call_id: "c1".into(),
        flow_kind: "actuator".into(),
        flow_name: "Cancello".into(),
        flow_number: "600".into(),
        tenant_slug: "acme".into(),
        now: jiff::Zoned::now(),
    })
}

/// Il passo `http` compilato e preparato con il segreto dato.
fn prepared(step: Value, secret: Option<&yggdrasil_vault::SecretValue>) -> PreparedRequest {
    let steps: Vec<yggdrasil_wire::flow::Step> = serde_json::from_value(json!([step])).unwrap();
    let compiled = compile(&steps, Mode::Actuator).unwrap();
    let CStep::Http(http) = &compiled.steps[0] else {
        panic!("non è un passo http");
    };
    prepare(http, &vars(), secret).unwrap()
}

fn token(value: &str) -> yggdrasil_vault::SecretValue {
    yggdrasil_vault::SecretValue {
        kind: SecretKind::Token,
        username: None,
        value: Zeroizing::new(value.to_string()),
    }
}

#[tokio::test]
async fn bearer_basic_header_query_sent() {
    let seen: Seen = Arc::default();
    let addr = serve(Router::new().fallback(record).with_state(seen.clone())).await;
    let url = format!("http://svc.test:{}/apri?varco=1", addr.port());
    let shared = shared(loopback());
    let basic = yggdrasil_vault::SecretValue {
        kind: SecretKind::Basic,
        username: Some("mario".into()),
        value: Zeroizing::new("pw-basic".into()),
    };
    let cases = [
        (
            json!({ "secret_id": SECRET_ID, "mode": "bearer" }),
            token("tok-bearer"),
        ),
        (json!({ "secret_id": SECRET_ID, "mode": "basic" }), basic),
        (
            json!({ "secret_id": SECRET_ID, "mode": "header", "header_name": "X-Api-Key" }),
            token("tok-header"),
        ),
        (
            json!({ "secret_id": SECRET_ID, "mode": "query", "param": "key" }),
            token("tok-query"),
        ),
    ];
    for (auth, secret) in &cases {
        let request = prepared(
            json!({ "type": "http", "method": "POST", "url": url, "auth": auth,
                    "headers": [{ "name": "X-Chiamante", "value": "{{caller.number}}" }],
                    "body": { "kind": "json", "template": "{\"a\":1}" } }),
            Some(secret),
        );
        let reply = send_step(&shared, "acme", &request, TIMEOUT).await.unwrap();
        assert_eq!(reply.status, 204);
    }
    let seen = seen.lock().unwrap().clone();
    assert_eq!(seen.len(), 4);
    let expected_basic = format!(
        "Basic {}",
        base64::engine::general_purpose::STANDARD.encode("mario:pw-basic")
    );
    assert_eq!(seen[0].0["authorization"], "Bearer tok-bearer");
    assert_eq!(seen[1].0["authorization"], expected_basic);
    assert_eq!(seen[2].0["x-api-key"], "tok-header");
    assert!(!seen[2].0.contains_key("authorization"));
    assert_eq!(seen[3].1, "varco=1&key=tok-query");
    for (headers, _) in &seen {
        assert_eq!(headers["x-chiamante"], "3331234567");
        assert_eq!(headers[header::CONTENT_TYPE.as_str()], "application/json");
    }
}

#[tokio::test]
async fn redirect_not_followed() {
    let followed = Arc::new(AtomicUsize::new(0));
    let hits = followed.clone();
    let app = Router::new()
        .route(
            "/da",
            axum::routing::get(|| async {
                Response::builder()
                    .status(StatusCode::FOUND)
                    .header(header::LOCATION, "/a")
                    .body(axum::body::Body::empty())
                    .unwrap()
            }),
        )
        .route(
            "/a",
            axum::routing::get(move || {
                hits.fetch_add(1, Ordering::SeqCst);
                async { "seguito" }
            }),
        );
    let addr = serve(app).await;
    let request = prepared(
        json!({ "type": "http", "method": "GET",
                "url": format!("http://svc.test:{}/da", addr.port()) }),
        None,
    );
    let reply = send_step(&shared(loopback()), "acme", &request, TIMEOUT)
        .await
        .unwrap();
    assert_eq!(reply.status, 302);
    assert_eq!(followed.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn response_too_large() {
    let app = Router::new()
        .route(
            "/grande",
            axum::routing::get(|| async { "x".repeat(300 * 1024) }),
        )
        .route(
            "/giusta",
            axum::routing::get(|| async { "y".repeat(256 * 1024).into_response() }),
        );
    let addr = serve(app).await;
    let shared = shared(loopback());
    let big = prepared(
        json!({ "type": "http", "method": "GET",
                "url": format!("http://svc.test:{}/grande", addr.port()) }),
        None,
    );
    assert_eq!(
        send_step(&shared, "acme", &big, TIMEOUT).await.unwrap_err(),
        StepErrorCode::TooLarge
    );
    let exact = prepared(
        json!({ "type": "http", "method": "GET",
                "url": format!("http://svc.test:{}/giusta", addr.port()) }),
        None,
    );
    let reply = send_step(&shared, "acme", &exact, TIMEOUT).await.unwrap();
    assert_eq!(reply.body.len(), 256 * 1024);
}

#[tokio::test]
async fn plain_http_to_closed_network_insecure() {
    let shared = shared(loopback());
    // Nome che risolve a un indirizzo pubblico, in chiaro: mai una
    // connessione.
    let request = prepared(
        json!({ "type": "http", "method": "GET", "url": "http://pub.test/x" }),
        None,
    );
    assert_eq!(
        send_step(&shared, "acme", &request, TIMEOUT)
            .await
            .unwrap_err(),
        StepErrorCode::Insecure
    );
    // Loopback come rete interna, ma nessuna rete aperta: vietato.
    let closed = shared_closed();
    let request = prepared(
        json!({ "type": "http", "method": "GET", "url": "http://svc.test:9/x" }),
        None,
    );
    assert_eq!(
        send_step(&closed, "acme", &request, TIMEOUT)
            .await
            .unwrap_err(),
        StepErrorCode::Blocked
    );
}

fn shared_closed() -> WebhooksShared {
    shared(DestinationPolicy {
        allow_loopback: false,
        loopback_as_internal: true,
        ..loopback()
    })
}

#[tokio::test]
async fn blocked_address() {
    let shared = shared(loopback());
    let request = prepared(
        json!({ "type": "http", "method": "GET", "url": "https://meta.test/latest" }),
        None,
    );
    assert_eq!(
        send_step(&shared, "acme", &request, TIMEOUT)
            .await
            .unwrap_err(),
        StepErrorCode::Blocked
    );
    // Il loopback senza la politica dei test resta vietato.
    let production = shared_default();
    let request = prepared(
        json!({ "type": "http", "method": "GET", "url": "https://svc.test/x" }),
        None,
    );
    assert_eq!(
        send_step(&production, "acme", &request, TIMEOUT)
            .await
            .unwrap_err(),
        StepErrorCode::Blocked
    );
}

fn shared_default() -> WebhooksShared {
    shared(DestinationPolicy {
        allow_loopback: false,
        ..loopback()
    })
}

#[tokio::test]
async fn step_timeout_honored() {
    let app = Router::new().route(
        "/lenta",
        axum::routing::get(|| async {
            tokio::time::sleep(Duration::from_secs(10)).await;
            "tardi"
        }),
    );
    let addr = serve(app).await;
    let request = prepared(
        json!({ "type": "http", "method": "GET",
                "url": format!("http://svc.test:{}/lenta", addr.port()) }),
        None,
    );
    let started = std::time::Instant::now();
    assert_eq!(
        send_step(
            &shared(loopback()),
            "acme",
            &request,
            Duration::from_millis(300)
        )
        .await
        .unwrap_err(),
        StepErrorCode::Timeout
    );
    assert!(started.elapsed() < Duration::from_secs(3));
}
