//! Provisioning di piattaforma, TFTP, libreria e predefiniti dei firmware nella v1 (pezzo 8a, Task 4):
//! `services::phones::patch_platform` e le 13 rotte di `api_v1::platform_provisioning`. Fixture comune:
//! `crate::config_v1`; la libreria usa limiti piccoli e una cartella temporanea. Nessun servizio di 8a
//! rigenera Asterisk (Ruling T1-b): dove serve si asserisce `settled() == 0`.

use crate::config_v1::{Auth, ConfigFx, ReloadCounter, Reply, capture_logs, config_fixture, send};

use axum::Router;
use axum::body::{Body, Bytes, to_bytes};
use axum::http::{Method, Request, StatusCode, header};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use tower::ServiceExt;
use yggdrasil_acl::{Level, Module};
use yggdrasil_db::apply_pending;
use yggdrasil_server::provisioning::FirmwareLimits;
use yggdrasil_server::services::platform_audit;
use yggdrasil_telephony::provisioning::tftp::{TftpConfig, load_tftp};
use yggdrasil_telephony::provisioning::{
    FIRMWARE_MIGRATIONS, MODELS, PlatformProvisioning, Vendor, load_platform, save_platform,
};

const IP: &str = "198.51.100.7";
const MIB: u64 = 1024 * 1024;
const YEALINK_Q: &str = "vendor=yealink&version=96.86.0.20&models=T54W,T46U&file_name=T54W.rom";

// --- Aiuti ---

struct Fx {
    cfx: ConfigFx,
    admin_id: String,
    cookie: String,
    dir: PathBuf,
    _tmp: tempfile::TempDir,
}

/// Piattaforma con la libreria in una cartella temporanea (non c'è: la crea il
/// primo caricamento) e limiti piccoli: 4 MiB per file, 16 MiB in tutto, 1 MiB
/// libero.
async fn fixture() -> Fx {
    let mut cfx = config_fixture().await;
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("firmware");
    cfx.fx.state.provisioning.firmware_dir = dir.clone();
    cfx.fx.state.provisioning.firmware_limits = FirmwareLimits {
        max_file: 4 * MIB,
        max_library: 16 * MIB,
        min_free: MIB,
        max_downloads: 2,
    };
    apply_pending(&cfx.state().mongo.control(), &FIRMWARE_MIGRATIONS)
        .await
        .unwrap();
    let (admin_id, cookie) = cfx.platform_admin().await;
    Fx {
        cfx,
        admin_id,
        cookie,
        dir,
        _tmp: tmp,
    }
}

impl Fx {
    fn router(&self) -> Router {
        self.cfx.router_with_client()
    }

    fn auth(&self) -> Auth {
        Auth::Cookie(self.cookie.clone())
    }

    /// Richiesta JSON con il cookie della piattaforma e l'IP del client.
    async fn call(&self, method: &str, uri: &str, body: Option<Value>) -> Reply {
        crate::config_v1::send_raw(
            &self.router(),
            method,
            uri,
            &self.auth(),
            &[("x-test-ip", IP)],
            body.map(|body| body.to_string()),
        )
        .await
    }

    async fn upload(&self, query: &str, data: &[u8]) -> Reply {
        let request = upload_request(
            query,
            &self.cookie,
            Some(data.len() as u64),
            Body::from(data.to_vec()),
        );
        raw(&self.router(), request).await
    }

    async fn check(&self, query: &str) -> Reply {
        let request = Request::builder()
            .method(Method::POST)
            .uri(format!("/api/v1/platform/firmware/check?{query}"))
            .header("x-test-ip", IP)
            .header(header::COOKIE, &self.cookie)
            .body(Body::empty())
            .unwrap();
        raw(&self.router(), request).await
    }

    async fn audit(&self) -> Vec<platform_audit::PlatformAuditEntry> {
        platform_audit::list(&self.cfx.state().mongo.control())
            .await
            .unwrap()
    }

    async fn audit_of(&self, action: &str) -> Vec<platform_audit::PlatformAuditEntry> {
        self.audit()
            .await
            .into_iter()
            .filter(|entry| entry.action == action)
            .collect()
    }
}

fn upload_request(query: &str, cookie: &str, length: Option<u64>, body: Body) -> Request<Body> {
    let mut request = Request::builder()
        .method(Method::POST)
        .uri(format!("/api/v1/platform/firmware?{query}"))
        .header("x-test-ip", IP)
        .header(header::COOKIE, cookie)
        .header(header::CONTENT_TYPE, "application/octet-stream");
    if let Some(length) = length {
        request = request.header(header::CONTENT_LENGTH, length);
    }
    request.body(body).unwrap()
}

async fn raw(router: &Router, request: Request<Body>) -> Reply {
    let response = router.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let headers = response.headers().clone();
    let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    Reply {
        status,
        headers,
        body: serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    }
}

fn expect(reply: &Reply, status: StatusCode, what: &str) {
    assert_eq!(reply.status, status, "{what}: {}", reply.body);
}

fn data(size: usize, seed: u8) -> Vec<u8> {
    (0..size)
        .map(|i| (i as u64 * 31 + u64::from(seed)) as u8)
        .collect()
}

/// Corpo che segna se qualcuno l'ha letto.
fn watched_body(size: usize) -> (Body, Arc<AtomicBool>) {
    let polled = Arc::new(AtomicBool::new(false));
    let flag = polled.clone();
    let mut sent = false;
    let stream = futures::stream::poll_fn(move |_| {
        flag.store(true, Ordering::SeqCst);
        if sent {
            std::task::Poll::Ready(None)
        } else {
            sent = true;
            std::task::Poll::Ready(Some(Ok::<_, std::io::Error>(Bytes::from(vec![7u8; size]))))
        }
    });
    (Body::from_stream(stream), polled)
}

fn first_model(vendor: Vendor) -> &'static str {
    MODELS.iter().find(|m| m.vendor == vendor).unwrap().model
}

fn files(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .map(|entries| {
            entries
                .filter_map(|e| e.ok()?.file_name().into_string().ok())
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    names
}

fn ids(reply: &Reply) -> Vec<String> {
    reply.body["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["id"].as_str().unwrap().to_string())
        .collect()
}

/// Piattaforma configurata a mano.
async fn configure(fx: &Fx) {
    save_platform(
        &fx.cfx.state().mongo.control(),
        &PlatformProvisioning {
            public_url: Some("https://pbx.example.it".to_string()),
            sip_host: Some("sip.example.it".to_string()),
            allow_plain_http: false,
        },
    )
    .await
    .unwrap();
}

// --- Accesso ---

/// Le 13 rotte, con un corpo d'esempio.
fn matrix(id: &str) -> Vec<(&'static str, String, Option<Value>)> {
    vec![
        ("GET", "/api/v1/platform/provisioning".into(), None),
        (
            "PATCH",
            "/api/v1/platform/provisioning".into(),
            Some(json!({"allow_plain_http": true})),
        ),
        ("GET", "/api/v1/platform/tftp".into(), None),
        (
            "PATCH",
            "/api/v1/platform/tftp".into(),
            Some(json!({"enabled": false})),
        ),
        ("GET", "/api/v1/platform/firmware".into(), None),
        ("POST", format!("/api/v1/platform/firmware?{YEALINK_Q}"), None),
        (
            "POST",
            "/api/v1/platform/firmware/check?vendor=yealink&version=77.0&models=T54W&file_name=c.rom&size=10"
                .to_string(),
            None,
        ),
        ("GET", "/api/v1/platform/firmware-storage".into(), None),
        ("GET", format!("/api/v1/platform/firmware/{id}"), None),
        (
            "PATCH",
            format!("/api/v1/platform/firmware/{id}"),
            Some(json!({"note": "ok"})),
        ),
        ("GET", "/api/v1/platform/firmware-defaults".into(), None),
        (
            "PUT",
            "/api/v1/platform/firmware-defaults/yealink/T54W".into(),
            Some(json!({"version": null})),
        ),
        ("DELETE", format!("/api/v1/platform/firmware/{id}"), None),
    ]
}

#[tokio::test]
async fn platform_session_only() {
    let fx = fixture().await;
    let tenant = fx.cfx.admin().await.1;
    let app = fx
        .cfx
        .app("bot", &[(Module::Phones, Level::Scrittura)])
        .await
        .auth;
    let created = fx.upload(YEALINK_Q, &data(1000, 1)).await;
    expect(&created, StatusCode::CREATED, "primo firmware");
    let id = created.body["id"].as_str().unwrap().to_string();
    let rows = matrix(&id);
    assert_eq!(rows.len(), 13);
    for (method, uri, body) in &rows {
        for (what, auth) in [
            ("senza credenziali", Auth::None),
            ("col Bearer di un'applicazione", app.clone()),
            ("con la sessione di un tenant", tenant.clone()),
        ] {
            let reply = send(&fx.router(), method, uri, &auth, body.clone()).await;
            expect(
                &reply,
                StatusCode::UNAUTHORIZED,
                &format!("{method} {uri} {what}"),
            );
            assert_eq!(reply.code(), "unauthenticated", "{method} {uri} {what}");
        }
    }
    // Con il cookie della piattaforma rispondono tutte (nuovo caricamento al
    // posto del primo; la cancellazione per ultima).
    let second = "vendor=yealink&version=96.86.0.30&models=T54W&file_name=B.rom";
    for (method, uri, body) in &rows {
        let reply = if *method == "POST" && !uri.contains("/check") {
            fx.upload(second, &data(2000, 2)).await
        } else {
            fx.call(method, uri, body.clone()).await
        };
        assert!(
            reply.status.is_success(),
            "{method} {uri}: {} {}",
            reply.status,
            reply.body
        );
    }
}

#[tokio::test]
async fn write_without_client_addr_403() {
    let fx = fixture().await;
    let router = fx.cfx.router();
    let reply = send(
        &router,
        "PATCH",
        "/api/v1/platform/tftp",
        &fx.auth(),
        Some(json!({"enabled": true, "port": 7070})),
    )
    .await;
    expect(&reply, StatusCode::FORBIDDEN, "senza ClientAddr");
    assert_eq!(reply.code(), "forbidden");
    assert!(!fx.cfx.state().tftp.config.borrow().enabled);
    assert!(
        !load_tftp(&fx.cfx.state().mongo.control())
            .await
            .unwrap()
            .enabled
    );
    assert!(fx.audit().await.is_empty());
    // Le letture non lo chiedono.
    let read = send(&router, "GET", "/api/v1/platform/tftp", &fx.auth(), None).await;
    expect(&read, StatusCode::OK, "lettura");
}

/// Ruling 9: il controllo preventivo non scrive e non chiede `ClientAddr`.
#[tokio::test]
async fn check_works_without_client_addr() {
    let fx = fixture().await;
    let request = Request::builder()
        .method(Method::POST)
        .uri(format!(
            "/api/v1/platform/firmware/check?{YEALINK_Q}&size=100"
        ))
        .header(header::COOKIE, &fx.cookie)
        .body(Body::empty())
        .unwrap();
    let reply = raw(&fx.cfx.router(), request).await;
    expect(&reply, StatusCode::NO_CONTENT, "senza ClientAddr");
}

// --- Provisioning di piattaforma ---

#[tokio::test]
async fn platform_provisioning_patch_keeps_absent() {
    let fx = fixture().await;
    configure(&fx).await;
    let read = fx.call("GET", "/api/v1/platform/provisioning", None).await;
    expect(&read, StatusCode::OK, "lettura");
    assert_eq!(read.body["public_url"], "https://pbx.example.it");

    let patched = fx
        .call(
            "PATCH",
            "/api/v1/platform/provisioning",
            Some(json!({"allow_plain_http": true})),
        )
        .await;
    expect(&patched, StatusCode::OK, "solo allow_plain_http");
    assert_eq!(patched.body["allow_plain_http"], true);
    assert_eq!(patched.body["public_url"], "https://pbx.example.it");
    assert_eq!(patched.body["sip_host"], "sip.example.it");

    let cleared = fx
        .call(
            "PATCH",
            "/api/v1/platform/provisioning",
            Some(json!({"public_url": null})),
        )
        .await;
    expect(&cleared, StatusCode::OK, "public_url null");
    assert_eq!(cleared.body["public_url"], Value::Null);
    assert_eq!(cleared.body["sip_host"], "sip.example.it");
    assert_eq!(cleared.body["allow_plain_http"], true);

    let empty = fx
        .call("PATCH", "/api/v1/platform/provisioning", Some(json!({})))
        .await;
    expect(&empty, StatusCode::UNPROCESSABLE_ENTITY, "corpo vuoto");
    assert_eq!(empty.field(), Some("body"));
    let stored = load_platform(&fx.cfx.state().mongo.control())
        .await
        .unwrap();
    assert_eq!(stored.public_url, None);
    assert_eq!(stored.sip_host.as_deref(), Some("sip.example.it"));
}

#[tokio::test]
async fn platform_provisioning_invalid_422() {
    let fx = fixture().await;
    configure(&fx).await;
    let bad_url = fx
        .call(
            "PATCH",
            "/api/v1/platform/provisioning",
            Some(json!({"public_url": "non è un indirizzo"})),
        )
        .await;
    expect(&bad_url, StatusCode::UNPROCESSABLE_ENTITY, "URL non valido");
    assert_eq!(bad_url.field(), Some("public_url"));
    assert_eq!(bad_url.code(), "validation");
    let bad_host = fx
        .call(
            "PATCH",
            "/api/v1/platform/provisioning",
            Some(json!({"sip_host": "host con spazi"})),
        )
        .await;
    expect(
        &bad_host,
        StatusCode::UNPROCESSABLE_ENTITY,
        "host non valido",
    );
    assert_eq!(bad_host.field(), Some("sip_host"));
    let unknown = fx
        .call(
            "PATCH",
            "/api/v1/platform/provisioning",
            Some(json!({"altro": 1})),
        )
        .await;
    assert!(unknown.status.is_client_error(), "{}", unknown.body);
}

/// Il `PATCH` valida tutto prima di scrivere: un campo sbagliato non lascia
/// passare quelli buoni dello stesso corpo.
#[tokio::test]
async fn platform_provisioning_patch_validates_before_writing() {
    let fx = fixture().await;
    configure(&fx).await;
    let reply = fx
        .call(
            "PATCH",
            "/api/v1/platform/provisioning",
            Some(json!({"public_url": "non è un indirizzo", "allow_plain_http": true})),
        )
        .await;
    expect(&reply, StatusCode::UNPROCESSABLE_ENTITY, "campo sbagliato");
    assert_eq!(reply.field(), Some("public_url"));
    let stored = load_platform(&fx.cfx.state().mongo.control())
        .await
        .unwrap();
    assert!(!stored.allow_plain_http);
    assert_eq!(stored.public_url.as_deref(), Some("https://pbx.example.it"));
    assert!(fx.audit().await.is_empty());
}

#[tokio::test]
async fn platform_patch_one_audit() {
    let fx = fixture().await;
    let reloads = ReloadCounter::start(fx.cfx.state()).await;
    let reply = fx
        .call(
            "PATCH",
            "/api/v1/platform/provisioning",
            Some(json!({
                "public_url": "https://pbx.example.it",
                "sip_host": "sip.example.it",
                "allow_plain_http": true,
            })),
        )
        .await;
    expect(&reply, StatusCode::OK, "tre campi");
    let entries = fx.audit_of("provisioning.settings.set").await;
    assert_eq!(entries.len(), 1, "{entries:?}");
    assert_eq!(entries[0].user, fx.admin_id);
    assert_eq!(entries[0].ip.as_deref(), Some(IP));
    for field in ["public_url", "sip_host", "allow_plain_http"] {
        assert!(entries[0].subject.contains(field), "{}", entries[0].subject);
    }
    assert_eq!(fx.audit().await.len(), 1);
    assert_eq!(reloads.settled().await, 0);
}

// --- TFTP ---

#[tokio::test]
async fn tftp_patch_port_rules() {
    let fx = fixture().await;
    for port in [80, 5060, 5061, 70000] {
        let reply = fx
            .call(
                "PATCH",
                "/api/v1/platform/tftp",
                Some(json!({"enabled": true, "port": port})),
            )
            .await;
        expect(
            &reply,
            StatusCode::UNPROCESSABLE_ENTITY,
            &format!("porta {port}"),
        );
        assert_eq!(reply.field(), Some("port"), "porta {port}");
    }
    let state = fx.cfx.state();
    assert!(!load_tftp(&state.mongo.control()).await.unwrap().enabled);
    assert!(!state.tftp.config.borrow().enabled);
    assert!(fx.audit().await.is_empty());
}

#[tokio::test]
async fn tftp_patch_keeps_absent() {
    let fx = fixture().await;
    let state = fx.cfx.state();
    let first = fx
        .call(
            "PATCH",
            "/api/v1/platform/tftp",
            Some(json!({"enabled": false, "port": 7070})),
        )
        .await;
    expect(&first, StatusCode::OK, "porta e spento");
    assert_eq!(first.body["port"], 7070);
    // Solo la porta: `enabled` resta com'è (acceso, senza listener in ascolto).
    state.tftp.config.send_replace(TftpConfig {
        enabled: true,
        port: 7070,
        ..TftpConfig::default()
    });
    let only_port = fx
        .call(
            "PATCH",
            "/api/v1/platform/tftp",
            Some(json!({"port": 7071})),
        )
        .await;
    expect(&only_port, StatusCode::OK, "solo la porta");
    assert_eq!(only_port.body["enabled"], true);
    assert_eq!(only_port.body["port"], 7071);
    // Solo `enabled`: la porta resta.
    let only_enabled = fx
        .call(
            "PATCH",
            "/api/v1/platform/tftp",
            Some(json!({"enabled": false})),
        )
        .await;
    expect(&only_enabled, StatusCode::OK, "solo enabled");
    assert_eq!(only_enabled.body["enabled"], false);
    assert_eq!(only_enabled.body["port"], 7071);
    let empty = fx
        .call("PATCH", "/api/v1/platform/tftp", Some(json!({})))
        .await;
    expect(&empty, StatusCode::UNPROCESSABLE_ENTITY, "corpo vuoto");
    assert_eq!(empty.field(), Some("body"));
    assert_eq!(fx.audit_of("tftp.settings.set").await.len(), 3);
}

fn free_udp_port() -> u16 {
    std::net::UdpSocket::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

#[tokio::test]
async fn tftp_patch_returns_status_after_restart() {
    let fx = fixture().await;
    let state = fx.cfx.state().clone();
    let runner = tokio::spawn(yggdrasil_server::tftp::run(
        state.clone(),
        state.shutdown.clone(),
    ));
    // Il listener ha letto il documento (spento): da qui la configurazione è nostra.
    for _ in 0..250 {
        if state.tftp.status().port != 0 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    let port = free_udp_port();
    let reply = fx
        .call(
            "PATCH",
            "/api/v1/platform/tftp",
            Some(json!({"enabled": true, "port": port})),
        )
        .await;
    expect(&reply, StatusCode::OK, "accensione");
    assert_eq!(reply.body["enabled"], true);
    assert_eq!(reply.body["port"], port);
    assert_eq!(reply.body["status"]["listening"], true, "{}", reply.body);
    assert_eq!(reply.body["status"]["error"], Value::Null);
    assert!(reply.body["status"]["since"].is_string());
    state.shutdown.cancel();
    runner.await.unwrap();
}

#[tokio::test]
async fn tftp_since_rfc3339() {
    let fx = fixture().await;
    fx.cfx
        .state()
        .tftp
        .set_status(yggdrasil_server::tftp::ListenerStatus {
            listening: true,
            error: None,
            since: Some(mongodb::bson::DateTime::now()),
            port: 6969,
        });
    let reply = fx.call("GET", "/api/v1/platform/tftp", None).await;
    expect(&reply, StatusCode::OK, "lettura");
    let since = reply.body["status"]["since"].as_str().unwrap();
    assert!(
        mongodb::bson::DateTime::parse_rfc3339_str(since).is_ok(),
        "{since}"
    );
    assert_eq!(reply.body["status"]["transfers"], 0);
    assert_eq!(reply.body["status"]["refused_untrusted"], 0);
}

// --- Libreria ---

#[tokio::test]
async fn upload_raw_201() {
    let fx = fixture().await;
    let payload = data(100_000, 3);
    let reply = fx
        .upload(
            "vendor=yealink&version=96.86.0.20&models=T54W,T46U&file_name=T54W.rom&note=prova",
            &payload,
        )
        .await;
    expect(&reply, StatusCode::CREATED, "caricamento");
    let body = &reply.body;
    assert_eq!(body["size"], 100_000);
    assert_eq!(body["vendor"], "yealink");
    assert_eq!(body["version"], "96.86.0.20");
    assert_eq!(body["models"], json!(["T54W", "T46U"]));
    assert_eq!(body["file_name"], "T54W.rom");
    assert_eq!(body["note"], "prova");
    assert_eq!(body["file_present"], true);
    assert!(body["id"].as_str().unwrap().len() >= 8);
    assert!(
        body["sha256"]
            .as_str()
            .unwrap()
            .starts_with(body["id"].as_str().unwrap())
    );
    let at = body["uploaded_at"].as_str().unwrap();
    assert!(
        mongodb::bson::DateTime::parse_rfc3339_str(at).is_ok(),
        "{at}"
    );
    assert_eq!(files(&fx.dir).len(), 1);
}

#[tokio::test]
async fn upload_errors() {
    let mut fx = fixture().await;
    // Dati non validi: 422 sul campo.
    for (query, field) in [
        ("vendor=nokia&version=1.0&models=T54W&file_name=a", "vendor"),
        (
            "vendor=yealink&version=a%20b&models=T54W&file_name=a",
            "version",
        ),
        (
            "vendor=yealink&version=1.0&models=XX99&file_name=a",
            "models",
        ),
        (
            "vendor=yealink&version=1.0&models=T54W&file_name=",
            "file_name",
        ),
    ] {
        let reply = fx.upload(query, &data(100, 1)).await;
        expect(&reply, StatusCode::UNPROCESSABLE_ENTITY, query);
        assert_eq!(reply.field(), Some(field), "{query}");
    }
    // Content-Length oltre il limite: 413 su `file`, il corpo non si legge.
    let (body, polled) = watched_body(1024);
    let big = raw(
        &fx.router(),
        upload_request(YEALINK_Q, &fx.cookie, Some(5 * MIB), body),
    )
    .await;
    expect(&big, StatusCode::PAYLOAD_TOO_LARGE, "oltre il limite");
    assert_eq!(big.field(), Some("file"));
    assert_eq!(big.code(), "validation");
    assert!(!polled.load(Ordering::SeqCst));
    // Il primo passa; la stessa versione sullo stesso modello è 422 su `version`
    // (Ruling 4), lo stesso file con un'altra versione 409.
    let payload = data(50_000, 4);
    expect(
        &fx.upload(YEALINK_Q, &payload).await,
        StatusCode::CREATED,
        "primo",
    );
    let again = fx.upload(YEALINK_Q, &data(50_000, 5)).await;
    expect(
        &again,
        StatusCode::UNPROCESSABLE_ENTITY,
        "versione già presente",
    );
    assert_eq!(again.field(), Some("version"));
    let same_file = fx
        .upload(
            "vendor=yealink&version=1.1&models=T54W&file_name=x.rom",
            &payload,
        )
        .await;
    expect(&same_file, StatusCode::CONFLICT, "stesso file");
    assert_eq!(same_file.code(), "conflict");
    // SHA-256 diverso: 422 su `sha256`.
    let wrong = fx
        .upload(
            &format!(
                "vendor=yealink&version=2.0&models=T54W&file_name=c.rom&sha256={}",
                "0".repeat(64)
            ),
            &data(10_000, 6),
        )
        .await;
    expect(&wrong, StatusCode::UNPROCESSABLE_ENTITY, "sha256");
    assert_eq!(wrong.field(), Some("sha256"));
    // Un caricamento in corso: 409.
    {
        let _held = fx.cfx.state().provisioning.upload_lock.lock().await;
        let busy = fx
            .upload(
                "vendor=yealink&version=3.0&models=T54W&file_name=d.rom",
                &data(1000, 7),
            )
            .await;
        expect(&busy, StatusCode::CONFLICT, "in corso");
        assert_eq!(busy.code(), "conflict");
    }
    // Libreria piena: 409.
    fx.cfx.fx.state.provisioning.firmware_limits.max_library = 60_000;
    let full = fx
        .upload(
            "vendor=yealink&version=4.0&models=T54W&file_name=e.rom",
            &data(30_000, 8),
        )
        .await;
    expect(&full, StatusCode::CONFLICT, "libreria piena");
    assert!(
        full.body["error"]["message"]
            .as_str()
            .unwrap()
            .contains("piena")
    );
    // Query illeggibile (chiave ripetuta): errore sul campo della query.
    let dup = fx
        .upload(
            "vendor=yealink&vendor=snom&version=1&models=T54W&file_name=a",
            &[1],
        )
        .await;
    // `V1Query` risponde 400 `validation` (come ogni query della v1); per una
    // chiave ripetuta il campo non si legge dal messaggio e resta `query`.
    expect(&dup, StatusCode::BAD_REQUEST, "query illeggibile");
    assert_eq!(dup.code(), "validation");
    assert_eq!(dup.field(), Some("query"));
    assert_eq!(files(&fx.dir).len(), 1);
}

#[tokio::test]
async fn upload_no_space_507() {
    let mut fx = fixture().await;
    fx.cfx.fx.state.provisioning.free_space_override = Some(MIB + 1000);
    let (body, polled) = watched_body(1024);
    let reply = raw(
        &fx.router(),
        upload_request(YEALINK_Q, &fx.cookie, Some(60_000), body),
    )
    .await;
    expect(&reply, StatusCode::INSUFFICIENT_STORAGE, "senza spazio");
    assert_eq!(reply.code(), "insufficient_storage");
    let message = reply.body["error"]["message"].as_str().unwrap();
    assert!(message.contains("Spazio libero"), "{message}");
    assert!(message.contains("MiB"), "{message}");
    assert!(!message.contains(fx.dir.to_str().unwrap()), "{message}");
    assert!(!polled.load(Ordering::SeqCst));
    assert!(files(&fx.dir).is_empty());
}

#[tokio::test]
async fn check_204_and_same_errors() {
    let mut fx = fixture().await;
    let ok = fx.check(&format!("{YEALINK_Q}&size={MIB}")).await;
    expect(&ok, StatusCode::NO_CONTENT, "controllo");
    let no_size = fx.check(YEALINK_Q).await;
    expect(&no_size, StatusCode::UNPROCESSABLE_ENTITY, "senza size");
    assert_eq!(no_size.field(), Some("size"));
    let bad = fx
        .check("vendor=nokia&version=1&models=T54W&file_name=a&size=1")
        .await;
    expect(&bad, StatusCode::UNPROCESSABLE_ENTITY, "dati non validi");
    assert_eq!(bad.field(), Some("vendor"));
    let big = fx.check(&format!("{YEALINK_Q}&size={}", 4 * MIB + 1)).await;
    expect(&big, StatusCode::PAYLOAD_TOO_LARGE, "oltre il limite");
    assert_eq!(big.field(), Some("file"));
    expect(
        &fx.upload(YEALINK_Q, &data(100_000, 7)).await,
        StatusCode::CREATED,
        "caricamento",
    );
    let present = fx.check(&format!("{YEALINK_Q}&size=1000")).await;
    expect(
        &present,
        StatusCode::UNPROCESSABLE_ENTITY,
        "versione presente",
    );
    assert_eq!(present.field(), Some("version"));
    let other = "vendor=yealink&version=9.9&models=T54W&file_name=z.rom";
    {
        let _held = fx.cfx.state().provisioning.upload_lock.lock().await;
        let busy = fx.check(&format!("{other}&size=1000")).await;
        expect(&busy, StatusCode::CONFLICT, "in corso");
    }
    fx.cfx.fx.state.provisioning.firmware_limits.max_library = 150_000;
    let full = fx.check(&format!("{other}&size=60000")).await;
    expect(&full, StatusCode::CONFLICT, "libreria piena");
    fx.cfx.fx.state.provisioning.firmware_limits.max_library = 16 * MIB;
    // Con `size` oltre la quota di spazio, lo stesso 507 del caricamento.
    fx.cfx.fx.state.provisioning.free_space_override = Some(MIB + 1000);
    let no_space = fx.check(&format!("{other}&size=60000")).await;
    expect(&no_space, StatusCode::INSUFFICIENT_STORAGE, "senza spazio");
    assert_eq!(no_space.code(), "insufficient_storage");
    // Nessun file in più; il lucchetto resta libero.
    assert_eq!(files(&fx.dir).len(), 1);
    assert!(fx.cfx.state().provisioning.upload_lock.try_lock().is_ok());
}

#[tokio::test]
async fn list_get_by_id() {
    let fx = fixture().await;
    let snom_model = first_model(Vendor::Snom);
    let y1 = fx.upload(YEALINK_Q, &data(1000, 1)).await;
    let y2 = fx
        .upload(
            "vendor=yealink&version=96.86.0.30&models=T54W&file_name=b.rom",
            &data(1000, 2),
        )
        .await;
    let s1 = fx
        .upload(
            &format!("vendor=snom&version=10.1&models={snom_model}&file_name=s.bin"),
            &data(1000, 3),
        )
        .await;
    for reply in [&y1, &y2, &s1] {
        expect(reply, StatusCode::CREATED, "caricamento");
    }
    let id = |reply: &Reply| reply.body["id"].as_str().unwrap().to_string();
    // Ordine di oggi: produttore, poi versione.
    let all = fx.call("GET", "/api/v1/platform/firmware", None).await;
    expect(&all, StatusCode::OK, "elenco");
    assert_eq!(ids(&all), vec![id(&s1), id(&y1), id(&y2)]);
    assert_eq!(all.body["next_cursor"], Value::Null);
    let yealink = fx
        .call("GET", "/api/v1/platform/firmware?vendor=yealink", None)
        .await;
    assert_eq!(ids(&yealink), vec![id(&y1), id(&y2)]);
    let by_model = fx
        .call("GET", "/api/v1/platform/firmware?model=T46U", None)
        .await;
    assert_eq!(ids(&by_model), vec![id(&y1)]);
    let bad = fx
        .call("GET", "/api/v1/platform/firmware?vendor=nokia", None)
        .await;
    expect(
        &bad,
        StatusCode::UNPROCESSABLE_ENTITY,
        "produttore sconosciuto",
    );
    assert_eq!(bad.field(), Some("vendor"));
    // Pagine.
    let mut seen = Vec::new();
    let mut cursor: Option<String> = None;
    for _ in 0..5 {
        let uri = match &cursor {
            Some(cursor) => format!("/api/v1/platform/firmware?limit=2&cursor={cursor}"),
            None => "/api/v1/platform/firmware?limit=2".to_string(),
        };
        let page = fx.call("GET", &uri, None).await;
        seen.extend(ids(&page));
        match page.body["next_cursor"].as_str() {
            Some(next) => cursor = Some(next.to_string()),
            None => break,
        }
    }
    assert_eq!(seen, vec![id(&s1), id(&y1), id(&y2)]);
    // Per identificativo.
    let one = fx
        .call(
            "GET",
            &format!("/api/v1/platform/firmware/{}", id(&y2)),
            None,
        )
        .await;
    expect(&one, StatusCode::OK, "voce");
    assert_eq!(one.body["version"], "96.86.0.30");
    assert_eq!(one.body["used_by"], json!([]));
    let missing = fx
        .call("GET", "/api/v1/platform/firmware/00000000", None)
        .await;
    expect(&missing, StatusCode::NOT_FOUND, "voce che non c'è");
    assert_eq!(missing.code(), "not_found");
}

#[tokio::test]
async fn storage_totals() {
    let fx = fixture().await;
    let before = fx
        .call("GET", "/api/v1/platform/firmware-storage", None)
        .await;
    expect(&before, StatusCode::OK, "spazio");
    assert_eq!(before.body["total_size"], 0);
    assert_eq!(before.body["quota"], 16 * MIB);
    expect(
        &fx.upload(YEALINK_Q, &data(100_000, 1)).await,
        StatusCode::CREATED,
        "caricamento",
    );
    let after = fx
        .call("GET", "/api/v1/platform/firmware-storage", None)
        .await;
    assert_eq!(after.body["total_size"], 100_000);
}

#[tokio::test]
async fn patch_models_note() {
    let fx = fixture().await;
    let created = fx
        .upload(&format!("{YEALINK_Q}&note=iniziale"), &data(1000, 1))
        .await;
    let uri = format!(
        "/api/v1/platform/firmware/{}",
        created.body["id"].as_str().unwrap()
    );
    let models = fx
        .call("PATCH", &uri, Some(json!({"models": ["T54W"]})))
        .await;
    expect(&models, StatusCode::OK, "modelli");
    assert_eq!(models.body["models"], json!(["T54W"]));
    assert_eq!(models.body["note"], "iniziale");
    let note = fx.call("PATCH", &uri, Some(json!({"note": null}))).await;
    expect(&note, StatusCode::OK, "nota null");
    assert_eq!(note.body["note"], Value::Null);
    assert_eq!(note.body["models"], json!(["T54W"]));
    let empty_models = fx.call("PATCH", &uri, Some(json!({"models": []}))).await;
    expect(
        &empty_models,
        StatusCode::UNPROCESSABLE_ENTITY,
        "modelli vuoti",
    );
    assert_eq!(empty_models.field(), Some("models"));
    let empty = fx.call("PATCH", &uri, Some(json!({}))).await;
    expect(&empty, StatusCode::UNPROCESSABLE_ENTITY, "corpo vuoto");
    assert_eq!(empty.field(), Some("body"));
    let missing = fx
        .call(
            "PATCH",
            "/api/v1/platform/firmware/00000000",
            Some(json!({"note": "x"})),
        )
        .await;
    expect(&missing, StatusCode::NOT_FOUND, "voce che non c'è");
}

#[tokio::test]
async fn delete_in_use_409_users() {
    let fx = fixture().await;
    let created = fx.upload(YEALINK_Q, &data(1000, 1)).await;
    let uri = format!(
        "/api/v1/platform/firmware/{}",
        created.body["id"].as_str().unwrap()
    );
    let set = fx
        .call(
            "PUT",
            "/api/v1/platform/firmware-defaults/yealink/T54W",
            Some(json!({"version": "96.86.0.20"})),
        )
        .await;
    expect(&set, StatusCode::OK, "predefinito");
    let in_use = fx.call("DELETE", &uri, None).await;
    expect(&in_use, StatusCode::CONFLICT, "voce usata");
    assert_eq!(in_use.code(), "in_use");
    assert_eq!(in_use.users(), vec!["piattaforma yealink/T54W".to_string()]);
    assert_eq!(files(&fx.dir).len(), 1);
    expect(
        &fx.call(
            "PUT",
            "/api/v1/platform/firmware-defaults/yealink/T54W",
            Some(json!({"version": null})),
        )
        .await,
        StatusCode::OK,
        "predefinito tolto",
    );
    let gone = fx.call("DELETE", &uri, None).await;
    expect(&gone, StatusCode::NO_CONTENT, "cancellazione");
    assert!(files(&fx.dir).is_empty());
    let again = fx.call("DELETE", &uri, None).await;
    expect(&again, StatusCode::NOT_FOUND, "già cancellata");
}

#[tokio::test]
async fn delete_file_missing_ok() {
    let fx = fixture().await;
    let created = fx.upload(YEALINK_Q, &data(1000, 1)).await;
    for name in files(&fx.dir) {
        std::fs::remove_file(fx.dir.join(name)).unwrap();
    }
    let uri = format!(
        "/api/v1/platform/firmware/{}",
        created.body["id"].as_str().unwrap()
    );
    let listed = fx.call("GET", &uri, None).await;
    assert_eq!(listed.body["file_present"], false);
    let gone = fx.call("DELETE", &uri, None).await;
    expect(&gone, StatusCode::NO_CONTENT, "file sparito dal disco");
}

async fn put_default(fx: &Fx, vendor: &str, model: &str, version: Value) -> Reply {
    fx.call(
        "PUT",
        &format!("/api/v1/platform/firmware-defaults/{vendor}/{model}"),
        Some(json!({"version": version})),
    )
    .await
}

#[tokio::test]
async fn defaults_collection() {
    let fx = fixture().await;
    let snom_model = first_model(Vendor::Snom);
    expect(
        &fx.upload(YEALINK_Q, &data(1000, 1)).await,
        StatusCode::CREATED,
        "yealink",
    );
    expect(
        &fx.upload(
            &format!("vendor=snom&version=10.1&models={snom_model}&file_name=s.bin"),
            &data(1000, 2),
        )
        .await,
        StatusCode::CREATED,
        "snom",
    );
    let empty = fx
        .call("GET", "/api/v1/platform/firmware-defaults", None)
        .await;
    assert_eq!(empty.body["items"], json!([]));
    for (vendor, model, version) in [
        ("yealink", "T54W", "96.86.0.20"),
        ("snom", snom_model, "10.1"),
        ("yealink", "T46U", "96.86.0.20"),
    ] {
        let reply = put_default(&fx, vendor, model, json!(version)).await;
        expect(&reply, StatusCode::OK, "predefinito");
        assert_eq!(
            reply.body,
            json!({"vendor": vendor, "model": model, "version": version})
        );
    }
    let all = fx
        .call("GET", "/api/v1/platform/firmware-defaults", None)
        .await;
    expect(&all, StatusCode::OK, "elenco");
    assert_eq!(
        all.body["items"],
        json!([
            {"vendor": "snom", "model": snom_model, "version": "10.1"},
            {"vendor": "yealink", "model": "T46U", "version": "96.86.0.20"},
            {"vendor": "yealink", "model": "T54W", "version": "96.86.0.20"},
        ])
    );
    let page = fx
        .call("GET", "/api/v1/platform/firmware-defaults?limit=2", None)
        .await;
    assert_eq!(page.body["items"].as_array().unwrap().len(), 2);
    assert!(page.body["next_cursor"].is_string());
}

#[tokio::test]
async fn put_default_null_clears() {
    let fx = fixture().await;
    expect(
        &fx.upload(YEALINK_Q, &data(1000, 1)).await,
        StatusCode::CREATED,
        "caricamento",
    );
    expect(
        &put_default(&fx, "yealink", "T54W", json!("96.86.0.20")).await,
        StatusCode::OK,
        "predefinito",
    );
    let cleared = put_default(&fx, "yealink", "T54W", Value::Null).await;
    expect(&cleared, StatusCode::OK, "tolto");
    assert_eq!(
        cleared.body,
        json!({"vendor": "yealink", "model": "T54W", "version": null})
    );
    let all = fx
        .call("GET", "/api/v1/platform/firmware-defaults", None)
        .await;
    assert_eq!(all.body["items"], json!([]));
}

#[tokio::test]
async fn default_errors() {
    let fx = fixture().await;
    expect(
        &fx.upload(YEALINK_Q, &data(1000, 1)).await,
        StatusCode::CREATED,
        "caricamento",
    );
    let outside = put_default(&fx, "yealink", "NOPE1", json!("96.86.0.20")).await;
    expect(&outside, StatusCode::NOT_FOUND, "modello fuori catalogo");
    let fanvil = put_default(&fx, "fanvil", first_model(Vendor::Fanvil), json!("1.0")).await;
    expect(&fanvil, StatusCode::UNPROCESSABLE_ENTITY, "Fanvil");
    let no_version = fx
        .call(
            "PUT",
            "/api/v1/platform/firmware-defaults/yealink/T54W",
            Some(json!({})),
        )
        .await;
    expect(
        &no_version,
        StatusCode::UNPROCESSABLE_ENTITY,
        "versione assente",
    );
    assert_eq!(no_version.field(), Some("version"));
    let unknown = put_default(&fx, "yealink", "T54W", json!("0.0.0")).await;
    expect(
        &unknown,
        StatusCode::UNPROCESSABLE_ENTITY,
        "versione fuori libreria",
    );
    assert_eq!(unknown.field(), Some("version"));
    assert!(fx.audit_of("firmware.default").await.is_empty());
}

// --- Comuni ---

/// Il testo che esce è sempre il nostro; il dettaglio resta nel log.
#[tokio::test]
async fn library_text_never_leaks() {
    let logs = capture_logs();
    let mut fx = fixture().await;
    // Un corpo che si interrompe a metà.
    let stream = futures::stream::iter(vec![
        Ok(Bytes::from(vec![1u8; 1000])),
        Err(std::io::Error::other(
            "segreto-del-disco /srv/firmware/interno",
        )),
    ]);
    let cut = raw(
        &fx.router(),
        upload_request(YEALINK_Q, &fx.cookie, Some(5000), Body::from_stream(stream)),
    )
    .await;
    expect(&cut, StatusCode::UNPROCESSABLE_ENTITY, "corpo interrotto");
    assert_eq!(cut.field(), Some("file"));
    let text = cut.body.to_string();
    assert!(text.contains("Caricamento interrotto"), "{text}");
    assert!(
        !text.contains("segreto-del-disco") && !text.contains("/srv"),
        "{text}"
    );
    assert!(files(&fx.dir).iter().all(|name| !name.ends_with(".part")));
    // Un errore del disco: 500 con il testo fisso, il dettaglio nel log.
    let blocked = fx._tmp.path().join("file-al-posto-della-cartella");
    std::fs::write(&blocked, b"x").unwrap();
    fx.cfx.fx.state.provisioning.firmware_dir = blocked.clone();
    let broken = fx.upload(YEALINK_Q, &data(1000, 1)).await;
    expect(
        &broken,
        StatusCode::INTERNAL_SERVER_ERROR,
        "errore del disco",
    );
    assert_eq!(broken.code(), "internal");
    let text = broken.body.to_string();
    assert!(
        !text.contains("os error") && !text.contains(blocked.to_str().unwrap()),
        "{text}"
    );
    assert!(logs.text().contains("errore interno"), "{}", logs.text());
}

#[tokio::test]
async fn audit_platform_entries() {
    let fx = fixture().await;
    expect(
        &fx.call(
            "PATCH",
            "/api/v1/platform/provisioning",
            Some(json!({"public_url": "https://pbx.example.it"})),
        )
        .await,
        StatusCode::OK,
        "provisioning",
    );
    expect(
        &fx.call(
            "PATCH",
            "/api/v1/platform/tftp",
            Some(json!({"enabled": false, "port": 7070})),
        )
        .await,
        StatusCode::OK,
        "tftp",
    );
    let created = fx.upload(YEALINK_Q, &data(1000, 1)).await;
    expect(&created, StatusCode::CREATED, "caricamento");
    let uri = format!(
        "/api/v1/platform/firmware/{}",
        created.body["id"].as_str().unwrap()
    );
    expect(
        &fx.call("PATCH", &uri, Some(json!({"note": "n"}))).await,
        StatusCode::OK,
        "modifica",
    );
    expect(
        &put_default(&fx, "yealink", "T54W", json!("96.86.0.20")).await,
        StatusCode::OK,
        "predefinito",
    );
    expect(
        &put_default(&fx, "yealink", "T54W", Value::Null).await,
        StatusCode::OK,
        "predefinito tolto",
    );
    expect(
        &fx.call("DELETE", &uri, None).await,
        StatusCode::NO_CONTENT,
        "cancellazione",
    );
    let entries = fx.audit().await;
    for (action, count) in [
        ("provisioning.settings.set", 1),
        ("tftp.settings.set", 1),
        ("firmware.upload", 1),
        ("firmware.update", 1),
        ("firmware.default", 2),
        ("firmware.delete", 1),
    ] {
        let of: Vec<_> = entries.iter().filter(|e| e.action == action).collect();
        assert_eq!(of.len(), count, "{action}: {entries:?}");
        for entry in of {
            assert_eq!(entry.user, fx.admin_id, "{action}");
            assert_eq!(entry.ip.as_deref(), Some(IP), "{action}");
        }
    }
    assert_eq!(entries.len(), 7);
    // Mai il contenuto del firmware né il percorso.
    for entry in &entries {
        assert!(!entry.subject.contains("/tmp"), "{}", entry.subject);
    }
}

#[test]
fn openapi_lists_routes_and_schemas() {
    let document = serde_json::to_value(yggdrasil_server::api_v1::openapi()).unwrap();
    let paths = document["paths"].as_object().unwrap();
    let routes = [
        ("get", "/api/v1/platform/provisioning"),
        ("patch", "/api/v1/platform/provisioning"),
        ("get", "/api/v1/platform/tftp"),
        ("patch", "/api/v1/platform/tftp"),
        ("get", "/api/v1/platform/firmware"),
        ("post", "/api/v1/platform/firmware"),
        ("post", "/api/v1/platform/firmware/check"),
        ("get", "/api/v1/platform/firmware-storage"),
        ("get", "/api/v1/platform/firmware/{id}"),
        ("patch", "/api/v1/platform/firmware/{id}"),
        ("delete", "/api/v1/platform/firmware/{id}"),
        ("get", "/api/v1/platform/firmware-defaults"),
        ("put", "/api/v1/platform/firmware-defaults/{vendor}/{model}"),
    ];
    for (method, path) in routes {
        let operation = &paths[path][method];
        assert!(operation.is_object(), "{method} {path} assente");
        assert!(
            operation["responses"].get("429").is_none(),
            "{method} {path} con 429"
        );
        assert!(
            operation["responses"].get("401").is_some(),
            "{method} {path} senza 401"
        );
    }
    let upload = &paths["/api/v1/platform/firmware"]["post"];
    assert!(
        upload["requestBody"]["content"]
            .get("application/octet-stream")
            .is_some(),
        "{upload}"
    );
    let schemas = document["components"]["schemas"].as_object().unwrap();
    for name in [
        "PlatformProvisioning",
        "PlatformPatchBody",
        "TftpSettingsView",
        "TftpPatchBody",
        "FirmwareEntryView",
        "FirmwareStorageView",
        "FirmwarePatchBody",
        "FirmwareDefaultView",
        "FirmwareDefaultBody",
    ] {
        assert!(schemas.contains_key(name), "schema {name} assente");
    }
}
