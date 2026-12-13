//! REST di piattaforma `/api/v1/platform/tftp` (spec del pezzo 5, §12.1, §16):
//! vista con lo stato del listener, validazione della porta, audit,
//! notifica al listener e accesso solo dell'amministratore di piattaforma.

use crate::common;

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Method, Request, StatusCode, header};
use mongodb::bson::{DateTime, Document, doc};
use serde_json::{Value, json};
use std::net::IpAddr;
use std::sync::Arc;
use std::time::Duration;
use tower::ServiceExt;
use yggdrasil_db::TenantSlug;
use yggdrasil_server::platform_auth::PLATFORM_SESSION_COOKIE_NAME;
use yggdrasil_server::services::platform_audit;
use yggdrasil_server::tftp::ListenerStatus;
use yggdrasil_server::{AppState, ClientAddr};
use yggdrasil_telephony::provisioning::tftp::load_tftp;

const OWN_IP: &str = "198.51.100.7";

struct Fx {
    _mongo: common::TestMongo,
    state: AppState,
    _tmp: tempfile::TempDir,
}

fn cookie_header(state: &AppState, name: &str, token: String) -> String {
    let jar = axum_extra::extract::cookie::SignedCookieJar::new(state.key.clone()).add(
        axum_extra::extract::cookie::Cookie::new(name.to_string(), token),
    );
    use axum::response::IntoResponse;
    jar.into_response()
        .headers()
        .get(header::SET_COOKIE)
        .unwrap()
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string()
}

async fn fixture() -> Fx {
    let mongo = common::start().await;
    let tmp = tempfile::tempdir().unwrap();
    let state = AppState {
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
        sip_tls: Default::default(),
        provisioning: Default::default(),
        asterisk_config_dir: tmp.path().to_path_buf(),
        asterisk_data_dir: tmp.path().to_path_buf(),
        asterisk_control: yggdrasil_asterisk_supervisor::control_channel().0,
        tftp: Default::default(),
        contacts_lookup: Default::default(),
    };
    state
        .mongo
        .control()
        .collection::<Document>("tenants")
        .insert_one(doc! {
            "_id": "acme",
            "display_name": "acme",
            "status": "active",
            "created_at": DateTime::now(),
        })
        .await
        .unwrap();
    Fx {
        _mongo: mongo,
        state,
        _tmp: tmp,
    }
}

fn router(fx: &Fx) -> Router {
    yggdrasil_server::api_v1::router(fx.state.clone()).layer(axum::middleware::from_fn(
        |mut request: axum::extract::Request, next: axum::middleware::Next| async move {
            let client = request
                .headers()
                .get("x-test-ip")
                .and_then(|value| value.to_str().ok())
                .and_then(|value| value.parse::<IpAddr>().ok());
            if let Some(client) = client {
                request.extensions_mut().insert(ClientAddr(client));
            }
            next.run(request).await
        },
    ))
}

async fn platform_cookie(fx: &Fx) -> String {
    let control = fx.state.mongo.control();
    yggdrasil_auth::platform_admin::create_platform_admin(
        &control,
        "Root",
        "root",
        None,
        "password123",
    )
    .await
    .unwrap();
    let session =
        yggdrasil_server::platform_auth::create_platform_session(&control, "root", "password123")
            .await
            .unwrap();
    cookie_header(&fx.state, PLATFORM_SESSION_COOKIE_NAME, session.token)
}

async fn tenant_cookie(fx: &Fx) -> String {
    let acme = fx.state.mongo.tenant(&TenantSlug::parse("acme").unwrap());
    let session = yggdrasil_auth::session::create_session(
        &acme,
        yggdrasil_auth::session::TENANT_SESSIONS_COLLECTION,
        "admin",
        Duration::from_secs(3600),
    )
    .await
    .unwrap();
    cookie_header(
        &fx.state,
        yggdrasil_server::auth::SESSION_COOKIE_NAME,
        session.token,
    )
}

struct Reply {
    status: StatusCode,
    body: String,
}

impl Reply {
    fn json(&self) -> Value {
        serde_json::from_str(&self.body).unwrap_or(Value::Null)
    }
}

async fn call(fx: &Fx, method: Method, uri: &str, cookie: &str, body: Option<Value>) -> Reply {
    let request = Request::builder()
        .method(method)
        .uri(uri)
        .header("x-test-ip", OWN_IP)
        .header(header::COOKIE, cookie);
    let request = match body {
        Some(body) => request
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body.to_string())),
        None => request.body(Body::empty()),
    }
    .unwrap();
    let response = router(fx).oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    Reply {
        status,
        body: String::from_utf8_lossy(&bytes).into_owned(),
    }
}

async fn audit(fx: &Fx) -> Vec<platform_audit::PlatformAuditEntry> {
    platform_audit::list(&fx.state.mongo.control())
        .await
        .unwrap()
}

#[tokio::test]
async fn tftp_set_validates_port() {
    let fx = fixture().await;
    let cookie = platform_cookie(&fx).await;
    for port in [1023u32, 5060, 5061, 65536] {
        let reply = call(
            &fx,
            Method::PATCH,
            "/api/v1/platform/tftp",
            &cookie,
            Some(json!({"enabled": true, "port": port})),
        )
        .await;
        assert_eq!(
            reply.status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{port}: {}",
            reply.body
        );
    }
    // Niente salvato, niente audit, il listener non ha visto nulla.
    assert!(!load_tftp(&fx.state.mongo.control()).await.unwrap().enabled);
    assert!(!fx.state.tftp.config.borrow().enabled);
    assert!(audit(&fx).await.is_empty());
    // I limiti validi passano.
    for port in [1024u32, 65535, 6969] {
        let reply = call(
            &fx,
            Method::PATCH,
            "/api/v1/platform/tftp",
            &cookie,
            Some(json!({"enabled": false, "port": port})),
        )
        .await;
        assert_eq!(reply.status, StatusCode::OK, "{port}: {}", reply.body);
        assert_eq!(reply.json()["port"], json!(port));
    }
}

#[tokio::test]
async fn tftp_set_is_audited_and_notifies_listener() {
    let fx = fixture().await;
    let cookie = platform_cookie(&fx).await;
    let mut rx = fx.state.tftp.config.subscribe();
    rx.borrow_and_update();

    let reply = call(
        &fx,
        Method::PATCH,
        "/api/v1/platform/tftp",
        &cookie,
        Some(json!({"enabled": true, "port": 7070})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let body = reply.json();
    assert_eq!(body["enabled"], json!(true));
    assert_eq!(body["port"], json!(7070));
    // Il listener è stato avvisato, con il documento salvato.
    assert!(rx.has_changed().unwrap());
    let seen = rx.borrow_and_update().clone();
    assert!(seen.enabled);
    assert_eq!(seen.port, 7070);
    let stored = load_tftp(&fx.state.mongo.control()).await.unwrap();
    assert_eq!(stored, seen);
    assert!(stored.updated_at.is_some());
    assert!(stored.updated_by.is_some());
    let entries = audit(&fx).await;
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].action, platform_audit::TFTP_SETTINGS_SET);
    assert_eq!(entries[0].action, "tftp.settings.set");
    assert_eq!(entries[0].subject, "acceso, porta 7070");
    assert_eq!(entries[0].ip.as_deref(), Some(OWN_IP));

    // Porta assente: resta quella corrente; spento: soggetto «spento».
    let reply = call(
        &fx,
        Method::PATCH,
        "/api/v1/platform/tftp",
        &cookie,
        Some(json!({"enabled": false})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.json()["port"], json!(7070));
    assert!(rx.has_changed().unwrap());
    assert!(!rx.borrow_and_update().enabled);
    let entries = audit(&fx).await;
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[1].subject, "spento");
    // Il documento sopravvive a un nuovo GET.
    let get = call(&fx, Method::GET, "/api/v1/platform/tftp", &cookie, None).await;
    assert_eq!(get.json()["enabled"], json!(false));
    // Nessun segreto nell'audit.
    for entry in audit(&fx).await {
        assert!(!entry.subject.contains("tftp://") && !entry.subject.contains("_prov"));
    }
}

#[tokio::test]
async fn tftp_get_shows_listener_status() {
    let fx = fixture().await;
    let cookie = platform_cookie(&fx).await;
    let get = call(&fx, Method::GET, "/api/v1/platform/tftp", &cookie, None).await;
    assert_eq!(get.status, StatusCode::OK, "{}", get.body);
    let body = get.json();
    assert_eq!(body["enabled"], json!(false));
    assert_eq!(body["port"], json!(6969));
    let status = &body["status"];
    assert_eq!(status["listening"], json!(false));
    assert_eq!(status["error"], Value::Null);
    assert_eq!(status["since"], Value::Null);
    assert_eq!(status["transfers"], json!(0));
    assert_eq!(status["refused_untrusted"], json!(0));

    // Stato, errore e contatori del listener.
    fx.state.tftp.set_status(ListenerStatus {
        listening: false,
        error: Some("Address already in use (os error 98)".to_string()),
        since: Some(DateTime::now()),
        port: 6969,
    });
    fx.state
        .tftp
        .refused_untrusted
        .store(5, std::sync::atomic::Ordering::Relaxed);
    let _permit = fx.state.tftp.transfers.clone().try_acquire_owned().unwrap();
    let body = call(&fx, Method::GET, "/api/v1/platform/tftp", &cookie, None)
        .await
        .json();
    let status = &body["status"];
    assert_eq!(
        status["error"],
        json!("Address already in use (os error 98)")
    );
    assert!(status["since"].as_str().is_some_and(|s| s.contains('T')));
    assert_eq!(status["refused_untrusted"], json!(5));
    assert_eq!(status["transfers"], json!(1));

    fx.state.tftp.set_status(ListenerStatus {
        listening: true,
        error: None,
        since: Some(DateTime::now()),
        port: 6969,
    });
    let body = call(&fx, Method::GET, "/api/v1/platform/tftp", &cookie, None)
        .await
        .json();
    assert_eq!(body["status"]["listening"], json!(true));
    assert_eq!(body["status"]["error"], Value::Null);
}

#[tokio::test]
async fn tenant_session_cannot_reach_platform_tftp() {
    let fx = fixture().await;
    let cookie = tenant_cookie(&fx).await;
    for (method, body) in [
        (Method::GET, None),
        (Method::PATCH, Some(json!({"enabled": true}))),
    ] {
        let reply = call(&fx, method.clone(), "/api/v1/platform/tftp", &cookie, body).await;
        assert_eq!(reply.status, StatusCode::UNAUTHORIZED, "{method}");
    }
    assert!(!load_tftp(&fx.state.mongo.control()).await.unwrap().enabled);
    assert!(!fx.state.tftp.config.borrow().enabled);
    assert!(audit(&fx).await.is_empty());
}

#[tokio::test]
async fn every_platform_route_requires_admin() {
    let fx = fixture().await;
    for (method, body) in [
        (Method::GET, None),
        (Method::PATCH, Some(json!({"enabled": true}))),
    ] {
        let reply = call(&fx, method.clone(), "/api/v1/platform/tftp", "", body).await;
        assert_eq!(reply.status, StatusCode::UNAUTHORIZED, "{method}");
    }
    assert!(audit(&fx).await.is_empty());
}
