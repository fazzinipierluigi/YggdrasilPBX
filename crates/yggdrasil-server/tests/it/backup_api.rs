//! Servizio e REST dei backup di piattaforma (`/platform/backup/…`, §8.2 e
//! §8.5 della spec del backup): stato, impostazioni, esecuzione, download,
//! cancellazione e ripristino di un tenant, con audit di piattaforma. Con
//! MongoDB: uno alla volta, sotto `flock`.

use crate::common;

use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use age::secrecy::ExposeSecret;
use axum::Router;
use axum::http::{Method, StatusCode, header};
use mongodb::bson::{Document, doc};
use serde_json::{Value, json};
use tower::ServiceExt;
use yggdrasil_acl::{GrantEntry, Level, Module, Role, assign_roles};
use yggdrasil_db::{MongoContext, TenantSlug, provision_tenant};
use yggdrasil_server::backup::manifest::BackupKind;
use yggdrasil_server::backup::ops::{BackupCtx, BackupLock, BackupShared, FailPoint, run_backup};
use yggdrasil_server::platform_auth::{PLATFORM_SESSION_COOKIE_NAME, PlatformAdminId};
use yggdrasil_server::services::backup as service;
use yggdrasil_server::services::platform_audit::{self, PlatformAuditEntry};
use yggdrasil_server::services::security::PlatformCtx;
use yggdrasil_server::{AppState, ClientAddr};
use yggdrasil_telephony::extension::create_extension;

const OWN_IP: &str = "198.51.100.7";

const TENANT_SETS: [&yggdrasil_db::MigrationSet; 3] = [
    &yggdrasil_acl::SEED_MIGRATIONS,
    &yggdrasil_telephony::TELEPHONY_MIGRATIONS,
    &yggdrasil_auth::user::USER_MIGRATIONS,
];

struct Fixture {
    _mongo: common::TestMongo,
    _tmp: tempfile::TempDir,
    state: AppState,
    router: Router,
    cookie: String,
    admin_id: String,
    /// Cartella dei backup.
    dir: PathBuf,
    /// Cartella che contiene quella dei backup (per i nomi con `..`).
    root: PathBuf,
}

fn asterisk_document(data_dir: &Path, config_dir: &Path) -> Document {
    let key_b64 = base64::Engine::encode(&base64::engine::general_purpose::STANDARD, [0u8; 32]);
    doc! {
        "_id": "asterisk",
        "data_dir": data_dir.to_str().unwrap(),
        "config_dir": config_dir.to_str().unwrap(),
        "download_url": "https://example.invalid/asterisk.tar.gz",
        "public_keys": [key_b64],
        "version": "22.0.1",
        "ari_port": 8088i32,
        "ari_username": "yggdrasil",
        "ari_password": "changeme",
        "health_check_interval_secs": 5i64,
        "max_consecutive_health_check_failures": 3i32,
        "restart_backoff": {
            "initial_delay_secs": 1i64,
            "max_delay_secs": 30i64,
            "multiplier": 2.0,
        },
    }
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

fn tenant_db(mongo: &MongoContext, slug: &str) -> mongodb::Database {
    mongo.tenant(&TenantSlug::parse(slug).unwrap())
}

/// Tenant con migrazioni vere, interni 100 e 101 e un audio.
async fn add_tenant(mongo: &MongoContext, data_dir: &Path, slug: &str) {
    provision_tenant(
        mongo,
        TenantSlug::parse(slug).unwrap(),
        &format!("Tenant {slug}"),
        &yggdrasil_auth::platform_admin::PLATFORM_ADMIN_MIGRATIONS,
        &TENANT_SETS,
    )
    .await
    .unwrap();
    let db = tenant_db(mongo, slug);
    for number in ["100", "101"] {
        create_extension(&db, number, "Mario Rossi", slug)
            .await
            .unwrap();
    }
    let sounds = data_dir.join("sounds").join(slug);
    std::fs::create_dir_all(&sounds).unwrap();
    std::fs::write(sounds.join("benvenuto.wav"), format!("audio di {slug}")).unwrap();
}

/// Stato con MongoDB, cartelle e un amministratore di piattaforma. Con
/// `asterisk` il documento della configurazione di Asterisk c'è già (come
/// dopo il setup) e il contesto dei backup si costruisce subito.
async fn fixture_with(asterisk: bool) -> Fixture {
    let test_mongo = common::start().await;
    let mongo = Arc::new(MongoContext::connect(&test_mongo.uri).await.unwrap());
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().to_path_buf();
    let data_dir = root.join("data");
    let config_dir = root.join("config");
    std::fs::create_dir_all(&data_dir).unwrap();
    std::fs::create_dir_all(&config_dir).unwrap();
    let dir = root.join("backups");
    let control = mongo.control();
    yggdrasil_db::apply_pending(
        &control,
        &yggdrasil_telephony::security::SECURITY_MIGRATIONS,
    )
    .await
    .unwrap();
    yggdrasil_db::apply_pending(
        &control,
        &yggdrasil_telephony::provisioning::FIRMWARE_MIGRATIONS,
    )
    .await
    .unwrap();
    add_tenant(&mongo, &data_dir, "acme").await;
    let backup = if asterisk {
        control
            .collection::<Document>("platform_config")
            .insert_one(asterisk_document(&data_dir, &config_dir))
            .await
            .unwrap();
        BackupShared::with_ctx(
            BackupCtx::from_platform(mongo.clone(), dir.clone())
                .await
                .unwrap(),
        )
    } else {
        BackupShared::new(dir.clone())
    };
    let state = AppState {
        contacts_lookup: Default::default(),
        mongo,
        key: common::test_cookie_key(),
        shutdown: tokio_util::sync::CancellationToken::new(),
        asterisk_reload: Arc::new(tokio::sync::Notify::new()),
        asterisk_status: yggdrasil_asterisk_supervisor::status_channel().1,
        active_calls: tokio::sync::watch::channel(yggdrasil_ari::ActiveCalls::Unavailable).1,
        ari: None,
        hotdesk: Default::default(),
        services: Default::default(),
        security: Default::default(),
        backup,
        asterisk_config_dir: config_dir,
        asterisk_data_dir: data_dir,
        asterisk_control: yggdrasil_asterisk_supervisor::control_channel().0,
        sip_tls: Default::default(),
        provisioning: Default::default(),
        tftp: Default::default(),
    };
    let admin = yggdrasil_auth::platform_admin::create_platform_admin(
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
    let cookie = cookie_header(&state, PLATFORM_SESSION_COOKIE_NAME, session.token);
    // Il client è `x-test-ip`, come lo metterebbe lo strato di `ClientAddr`.
    let router =
        yggdrasil_server::backup::rest::router(state.clone()).layer(axum::middleware::from_fn(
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
        ));
    Fixture {
        _mongo: test_mongo,
        _tmp: tmp,
        state,
        router,
        cookie,
        admin_id: admin.admin_id,
        dir,
        root,
    }
}

async fn fixture() -> Fixture {
    fixture_with(true).await
}

struct Reply {
    status: StatusCode,
    headers: axum::http::HeaderMap,
    body: Vec<u8>,
}

impl Reply {
    fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }

    fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap_or(Value::Null)
    }
}

async fn call(
    fx: &Fixture,
    method: Method,
    uri: &str,
    cookie: Option<&str>,
    body: Option<Value>,
) -> Reply {
    let mut request = axum::http::Request::builder()
        .method(method)
        .uri(uri)
        .header("x-test-ip", OWN_IP);
    if let Some(cookie) = cookie {
        request = request.header(header::COOKIE, cookie);
    }
    let request = match body {
        Some(body) => request
            .header(header::CONTENT_TYPE, "application/json")
            .body(axum::body::Body::from(body.to_string())),
        None => request.body(axum::body::Body::empty()),
    }
    .unwrap();
    let response = fx.router.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let headers = response.headers().clone();
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap()
        .to_vec();
    Reply {
        status,
        headers,
        body,
    }
}

async fn send(fx: &Fixture, method: Method, uri: &str, body: Option<Value>) -> Reply {
    let cookie = fx.cookie.clone();
    call(fx, method, uri, Some(&cookie), body).await
}

async fn audit(fx: &Fixture) -> Vec<PlatformAuditEntry> {
    platform_audit::list(&fx.state.mongo.control())
        .await
        .unwrap()
}

fn actions(entries: &[PlatformAuditEntry]) -> Vec<(&str, &str)> {
    entries
        .iter()
        .map(|e| (e.action.as_str(), e.subject.as_str()))
        .collect()
}

fn ctx(fx: &Fixture) -> PlatformCtx {
    PlatformCtx {
        admin: PlatformAdminId(fx.admin_id.clone()),
        ip: Some(OWN_IP.parse().unwrap()),
    }
}

async fn backup_now(fx: &Fixture) -> String {
    let ctx = fx.state.backup.ctx(&fx.state.mongo).await.unwrap();
    run_backup(&ctx, BackupKind::Manual).await.unwrap().name
}

/// Aspetta che `name` compaia nella cartella (il backup gira in un task).
async fn wait_for_file(dir: &Path, name: &str) {
    for _ in 0..600 {
        if dir.join(name).is_file() && BackupLock::try_acquire(dir).is_ok() {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    panic!("il backup {name} non è comparso");
}

async fn extension_name(mongo: &MongoContext, slug: &str, number: &str) -> Option<String> {
    tenant_db(mongo, slug)
        .collection::<Document>("extensions")
        .find_one(doc! { "_id": number })
        .await
        .unwrap()
        .and_then(|d| d.get_str("display_name").ok().map(str::to_string))
}

/// Tutte le rotte, con un nome valido dove serve.
fn all_routes(name: &str) -> Vec<(Method, String, Option<Value>)> {
    vec![
        (Method::GET, "/platform/backup".to_string(), None),
        (
            Method::PUT,
            "/platform/backup/impostazioni".to_string(),
            Some(
                json!({"pianificato": true, "ora": "02:30", "conserva": 7, "includi_segreterie": true}),
            ),
        ),
        (Method::POST, "/platform/backup/esegui".to_string(), None),
        (Method::GET, format!("/platform/backup/file/{name}"), None),
        (
            Method::DELETE,
            format!("/platform/backup/file/{name}"),
            None,
        ),
        (
            Method::POST,
            format!("/platform/backup/file/{name}/ripristina"),
            Some(json!({"tenant": "acme"})),
        ),
    ]
}

// ------------------------------------------------------------------ stato

#[tokio::test]
async fn status_lists_backups_and_settings() {
    let fx = fixture().await;
    // Di default i backup interni sono spenti: qui si accendono.
    yggdrasil_server::backup::settings::save_settings(
        &fx.state.mongo.control(),
        &yggdrasil_server::backup::settings::BackupSettings {
            pianificato: true,
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let name = backup_now(&fx).await;
    let reply = send(&fx, Method::GET, "/platform/backup", None).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text());
    let body = reply.json();
    assert_eq!(
        body["impostazioni"],
        json!({"pianificato": true, "ora": "02:30", "conserva": 7, "includi_segreterie": true})
    );
    assert_eq!(body["chiave_salvata"], json!(false));
    assert_eq!(body["ultimo_esito"]["riuscito"], json!(true));
    assert_eq!(body["ultimo_esito"]["file"], json!(name));
    assert!(body["prossimo"].is_string(), "{body}");
    let files = body["file"].as_array().unwrap();
    assert_eq!(files.len(), 1, "{body}");
    let file = &files[0];
    assert_eq!(file["nome"], json!(name));
    assert_eq!(file["tipo"], json!("manuale"));
    assert_eq!(file["tenants"], json!(["acme"]));
    assert_eq!(file["segreterie"], json!(true));
    assert_eq!(file["leggibile"], json!(true));
    assert_eq!(file["versione"], json!(env!("CARGO_PKG_VERSION")));
    assert!(file["creato"].is_string());
    assert_eq!(
        file["dimensione"].as_u64().unwrap(),
        std::fs::metadata(fx.dir.join(&name)).unwrap().len()
    );
    // Leggere lo stato non scrive audit.
    assert!(audit(&fx).await.is_empty());
}

#[tokio::test]
async fn settings_validation_returns_422() {
    let fx = fixture().await;
    let base =
        json!({"pianificato": false, "ora": "04:15", "conserva": 3, "includi_segreterie": false});
    for (field, value) in [
        ("ora", json!("25:00")),
        ("ora", json!("4:15")),
        ("conserva", json!(0)),
        ("conserva", json!(91)),
    ] {
        let mut body = base.clone();
        body[field] = value.clone();
        let reply = send(
            &fx,
            Method::PUT,
            "/platform/backup/impostazioni",
            Some(body),
        )
        .await;
        assert_eq!(
            reply.status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{field} = {value}: {}",
            reply.text()
        );
    }
    assert!(audit(&fx).await.is_empty(), "nessun audit sui rifiuti");

    let reply = send(
        &fx,
        Method::PUT,
        "/platform/backup/impostazioni",
        Some(base.clone()),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text());
    assert_eq!(reply.json(), base);
    let status = send(&fx, Method::GET, "/platform/backup", None)
        .await
        .json();
    assert_eq!(status["impostazioni"], base);
    assert!(status["prossimo"].is_null(), "non pianificato: {status}");
    // `chiave_salvata` non si cambia dalle impostazioni.
    let mut sneaky = base.clone();
    sneaky["chiave_salvata"] = json!(true);
    let reply = send(
        &fx,
        Method::PUT,
        "/platform/backup/impostazioni",
        Some(sneaky),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK);
    let status = send(&fx, Method::GET, "/platform/backup", None)
        .await
        .json();
    assert_eq!(status["chiave_salvata"], json!(false));

    let entries = audit(&fx).await;
    assert_eq!(
        actions(&entries),
        [
            ("backup.settings", "impostazioni"),
            ("backup.settings", "impostazioni")
        ]
    );
    assert_eq!(entries[0].user, fx.admin_id);
    assert_eq!(entries[0].ip.as_deref(), Some(OWN_IP));
}

// --------------------------------------------------------------- esecuzione

#[tokio::test]
async fn run_now_returns_202_and_the_file_appears() {
    let fx = fixture().await;
    let reply = send(&fx, Method::POST, "/platform/backup/esegui", None).await;
    assert_eq!(reply.status, StatusCode::ACCEPTED, "{}", reply.text());
    let name = reply.json()["nome"].as_str().unwrap().to_string();
    assert!(name.ends_with("-manuale.yggbak"), "{name}");
    wait_for_file(&fx.dir, &name).await;
    let status = send(&fx, Method::GET, "/platform/backup", None)
        .await
        .json();
    assert_eq!(status["file"][0]["nome"], json!(name));
    assert_eq!(status["ultimo_esito"]["file"], json!(name));
    let entries = audit(&fx).await;
    assert_eq!(actions(&entries), [("backup.run", name.as_str())]);
    assert_eq!(entries[0].user, fx.admin_id);
    assert_eq!(entries[0].ip.as_deref(), Some(OWN_IP));
}

#[tokio::test]
async fn run_now_while_busy_is_409() {
    let fx = fixture().await;
    let lock = BackupLock::try_acquire(&fx.dir).unwrap();
    let reply = send(&fx, Method::POST, "/platform/backup/esegui", None).await;
    assert_eq!(reply.status, StatusCode::CONFLICT, "{}", reply.text());
    assert!(reply.text().contains("già in corso"), "{}", reply.text());
    // Anche cancellazione e ripristino aspettano il lucchetto.
    drop(lock);
    let name = backup_now(&fx).await;
    let _lock = BackupLock::try_acquire(&fx.dir).unwrap();
    let reply = send(
        &fx,
        Method::DELETE,
        &format!("/platform/backup/file/{name}"),
        None,
    )
    .await;
    assert_eq!(reply.status, StatusCode::CONFLICT);
    let reply = send(
        &fx,
        Method::POST,
        &format!("/platform/backup/file/{name}/ripristina"),
        Some(json!({"tenant": "acme"})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::CONFLICT);
    assert!(fx.dir.join(&name).is_file());
    assert!(audit(&fx).await.is_empty());
}

// ------------------------------------------------------------------ download

#[tokio::test]
async fn download_streams_the_file_and_audits() {
    let fx = fixture().await;
    let name = backup_now(&fx).await;
    let reply = send(
        &fx,
        Method::GET,
        &format!("/platform/backup/file/{name}"),
        None,
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(reply.body, std::fs::read(fx.dir.join(&name)).unwrap());
    let disposition = reply.headers[header::CONTENT_DISPOSITION].to_str().unwrap();
    assert_eq!(disposition, format!("attachment; filename=\"{name}\""));
    assert_eq!(
        reply.headers[header::CONTENT_TYPE].to_str().unwrap(),
        "application/octet-stream"
    );
    assert_eq!(
        reply.headers[header::CONTENT_LENGTH].to_str().unwrap(),
        reply.body.len().to_string()
    );
    let entries = audit(&fx).await;
    assert_eq!(actions(&entries), [("backup.download", name.as_str())]);
    assert_eq!(entries[0].ip.as_deref(), Some(OWN_IP));

    // Un nome valido che non c'è: 404, senza audit.
    let missing = "yggdrasil-20200101-000000-manuale.yggbak";
    let reply = send(
        &fx,
        Method::GET,
        &format!("/platform/backup/file/{missing}"),
        None,
    )
    .await;
    assert_eq!(reply.status, StatusCode::NOT_FOUND);
    assert_eq!(audit(&fx).await.len(), 1);
}

#[tokio::test]
async fn bad_names_are_400_and_never_touch_the_disk() {
    let fx = fixture().await;
    // Un file fuori dalla cartella dei backup, raggiungibile con `..`.
    std::fs::write(fx.root.join("x"), "fuori").unwrap();
    let name = backup_now(&fx).await;
    let mut entries_before = std::fs::read_dir(&fx.dir)
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect::<Vec<_>>();
    entries_before.sort();
    for bad in [
        "..%2Fx",
        "%2Fetc%2Fpasswd",
        "..",
        "chiavi.age-identity",
        ".lock",
        "yggdrasil-x.yggbak",
        "yggdrasil-20261202-010000-manuale.yggbak.json",
    ] {
        for (method, uri, body) in all_routes(bad).into_iter().skip(3) {
            let reply = send(&fx, method.clone(), &uri, body).await;
            assert_eq!(
                reply.status,
                StatusCode::BAD_REQUEST,
                "{method} {uri}: {}",
                reply.text()
            );
        }
    }
    assert_eq!(std::fs::read_to_string(fx.root.join("x")).unwrap(), "fuori");
    let mut entries_after = std::fs::read_dir(&fx.dir)
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect::<Vec<_>>();
    entries_after.sort();
    assert_eq!(entries_after, entries_before);
    assert!(fx.dir.join(&name).is_file());
    assert!(audit(&fx).await.is_empty());
}

// ------------------------------------------------------------ cancellazione

#[tokio::test]
async fn delete_audits_and_removes_summary() {
    let fx = fixture().await;
    let name = backup_now(&fx).await;
    let summary = fx.dir.join(format!("{name}.json"));
    assert!(summary.is_file());
    let reply = send(
        &fx,
        Method::DELETE,
        &format!("/platform/backup/file/{name}"),
        None,
    )
    .await;
    assert_eq!(reply.status, StatusCode::NO_CONTENT, "{}", reply.text());
    assert!(!fx.dir.join(&name).exists());
    assert!(!summary.exists());
    let entries = audit(&fx).await;
    assert_eq!(actions(&entries), [("backup.delete", name.as_str())]);
    assert_eq!(entries[0].user, fx.admin_id);
    // Una seconda volta: 404, senza audit.
    let reply = send(
        &fx,
        Method::DELETE,
        &format!("/platform/backup/file/{name}"),
        None,
    )
    .await;
    assert_eq!(reply.status, StatusCode::NOT_FOUND);
    assert_eq!(audit(&fx).await.len(), 1);
    let status = send(&fx, Method::GET, "/platform/backup", None)
        .await
        .json();
    assert_eq!(status["file"], json!([]));
}

// --------------------------------------------------------------- ripristino

#[tokio::test]
async fn restore_endpoint_restores_and_audits() {
    let fx = fixture().await;
    let name = backup_now(&fx).await;
    let db = tenant_db(&fx.state.mongo, "acme");
    db.collection::<Document>("extensions")
        .update_one(
            doc! { "_id": "100" },
            doc! { "$set": { "display_name": "Cambiato" } },
        )
        .await
        .unwrap();

    // Tenant non valido o assente dal backup: 422, nulla toccato.
    for tenant in ["Non Valido", "beta"] {
        let reply = send(
            &fx,
            Method::POST,
            &format!("/platform/backup/file/{name}/ripristina"),
            Some(json!({"tenant": tenant})),
        )
        .await;
        assert_eq!(
            reply.status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{tenant}: {}",
            reply.text()
        );
    }
    // Backup che non c'è: 404.
    let reply = send(
        &fx,
        Method::POST,
        "/platform/backup/file/yggdrasil-20200101-000000-manuale.yggbak/ripristina",
        Some(json!({"tenant": "acme"})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::NOT_FOUND);
    assert_eq!(
        extension_name(&fx.state.mongo, "acme", "100")
            .await
            .as_deref(),
        Some("Cambiato")
    );
    assert!(audit(&fx).await.is_empty());

    let reply = send(
        &fx,
        Method::POST,
        &format!("/platform/backup/file/{name}/ripristina"),
        Some(json!({"tenant": "acme"})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text());
    let body = reply.json();
    assert_eq!(body["tenant"], json!("acme"));
    assert_eq!(body["nome"], json!(name));
    let safety = body["backup_di_sicurezza"].as_str().unwrap();
    assert!(safety.ends_with("-prima_del_ripristino.yggbak"), "{safety}");
    assert_eq!(body["avvisi"], json!([]));
    assert!(fx.dir.join(safety).is_file());
    assert_eq!(
        extension_name(&fx.state.mongo, "acme", "100")
            .await
            .as_deref(),
        Some("Mario Rossi")
    );
    let entries = audit(&fx).await;
    let subject = format!("acme da {name}");
    assert_eq!(
        actions(&entries),
        [("backup.restore.tenant", subject.as_str())]
    );
    assert_eq!(entries[0].ip.as_deref(), Some(OWN_IP));
}

/// Un tenant con interni cifrati ripristinato su una piattaforma con il SIP
/// cifrato spento: il ripristino riesce con l'avviso (spec del SIP su TLS,
/// §7.6).
#[tokio::test]
async fn restore_of_encrypted_tenant_with_tls_off_warns() {
    let fx = fixture().await;
    tenant_db(&fx.state.mongo, "acme")
        .collection::<Document>("extensions")
        .update_one(
            doc! { "_id": "100" },
            doc! { "$set": { "encryption": "obbligatoria" } },
        )
        .await
        .unwrap();
    let name = backup_now(&fx).await;
    let reply = send(
        &fx,
        Method::POST,
        &format!("/platform/backup/file/{name}/ripristina"),
        Some(json!({"tenant": "acme"})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text());
    assert_eq!(
        reply.json()["avvisi"],
        json!([yggdrasil_server::backup::ops::TLS_OFF_WARNING])
    );
    assert_eq!(
        yggdrasil_server::backup::ops::TLS_OFF_WARNING,
        "Il tenant usa il SIP cifrato ma la piattaforma lo ha spento"
    );
    // Con il TLS acceso nessun avviso.
    yggdrasil_telephony::sip_tls::save_sip_tls(
        &fx.state.mongo.control(),
        &yggdrasil_telephony::sip_tls::SipTlsConfig {
            enabled: true,
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let reply = send(
        &fx,
        Method::POST,
        &format!("/platform/backup/file/{name}/ripristina"),
        Some(json!({"tenant": "acme"})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text());
    assert_eq!(reply.json()["avvisi"], json!([]));
}

#[tokio::test]
async fn restore_with_unknown_migrations_is_422_with_the_names() {
    let fx = fixture().await;
    // Una migrazione che questa versione non conosce, nel backup.
    tenant_db(&fx.state.mongo, "acme")
        .collection::<Document>("_schema_migrations")
        .insert_one(doc! { "_id": "telephony:9999", "applied_at": mongodb::bson::DateTime::now() })
        .await
        .unwrap();
    let name = backup_now(&fx).await;
    tenant_db(&fx.state.mongo, "acme")
        .collection::<Document>("_schema_migrations")
        .delete_one(doc! { "_id": "telephony:9999" })
        .await
        .unwrap();
    let reply = send(
        &fx,
        Method::POST,
        &format!("/platform/backup/file/{name}/ripristina"),
        Some(json!({"tenant": "acme"})),
    )
    .await;
    assert_eq!(
        reply.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{}",
        reply.text()
    );
    assert!(reply.text().contains("telephony:9999"), "{}", reply.text());
    assert!(audit(&fx).await.is_empty());
}

#[tokio::test]
async fn failed_restore_after_start_is_audited_with_the_outcome() {
    let fx = fixture().await;
    let name = backup_now(&fx).await;
    // Guasto a metà dello scambio delle collezioni: si torna indietro.
    let ctx = fx.state.backup.ctx(&fx.state.mongo).await.unwrap();
    *ctx.fail_at.lock().unwrap() = Some(FailPoint::CollectionSwap(1));
    let reply = send(
        &fx,
        Method::POST,
        &format!("/platform/backup/file/{name}/ripristina"),
        Some(json!({"tenant": "acme"})),
    )
    .await;
    assert_eq!(
        reply.status,
        StatusCode::INTERNAL_SERVER_ERROR,
        "{}",
        reply.text()
    );
    assert!(reply.text().contains("tornato com'era"), "{}", reply.text());
    let entries = audit(&fx).await;
    let subject = format!("acme da {name}: non riuscito, tornato com'era");
    assert_eq!(
        actions(&entries),
        [("backup.restore.tenant", subject.as_str())]
    );
    assert_eq!(entries[0].user, fx.admin_id);
    assert_eq!(entries[0].ip.as_deref(), Some(OWN_IP));
}

#[tokio::test]
async fn restore_audit_is_written_even_if_the_client_goes_away() {
    let fx = fixture().await;
    let name = backup_now(&fx).await;
    let request = axum::http::Request::builder()
        .method(Method::POST)
        .uri(format!("/platform/backup/file/{name}/ripristina"))
        .header("x-test-ip", OWN_IP)
        .header(header::COOKIE, &fx.cookie)
        .header(header::CONTENT_TYPE, "application/json")
        .body(axum::body::Body::from(
            json!({"tenant": "acme"}).to_string(),
        ))
        .unwrap();
    let client = tokio::spawn(fx.router.clone().oneshot(request));
    // Il ripristino è partito: il backup di sicurezza si sta scrivendo.
    let started = async {
        loop {
            let writing = std::fs::read_dir(&fx.dir).unwrap().any(|entry| {
                let name = entry.unwrap().file_name().to_string_lossy().into_owned();
                name.contains("prima_del_ripristino")
            });
            if writing {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    };
    tokio::time::timeout(std::time::Duration::from_secs(60), started)
        .await
        .expect("il ripristino non è partito");
    // Il client se ne va: la richiesta (e il gestore) viene scartata.
    client.abort();
    assert!(client.await.unwrap_err().is_cancelled());
    let subject = format!("acme da {name}");
    let mut found = false;
    for _ in 0..600 {
        let entries = audit(&fx).await;
        if actions(&entries) == [("backup.restore.tenant", subject.as_str())] {
            found = true;
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    assert!(
        found,
        "audit del ripristino assente: {:?}",
        audit(&fx).await
    );
    // Il ripristino è arrivato alla fine: lucchetto libero, dati del backup.
    assert!(BackupLock::try_acquire(&fx.dir).is_ok());
    assert_eq!(
        extension_name(&fx.state.mongo, "acme", "100")
            .await
            .as_deref(),
        Some("Mario Rossi")
    );
}

// ------------------------------------------------------------------ chiave

#[tokio::test]
async fn rest_never_returns_the_key() {
    let fx = fixture().await;
    let ctx = fx.state.backup.ctx(&fx.state.mongo).await.unwrap();
    let secret = ctx.keys.primary_secret().expose_secret().to_string();
    assert!(secret.starts_with("AGE-SECRET-KEY"));
    let name = backup_now(&fx).await;
    let mut bodies = Vec::new();
    for (method, uri, body) in all_routes(&name) {
        let reply = send(&fx, method, &uri, body).await;
        bodies.push((uri, reply.status, reply.body));
    }
    // Anche le rotte che non esistono (nessuna rotta della chiave).
    for uri in ["/platform/backup/chiave", "/platform/backup/key"] {
        let reply = send(&fx, Method::GET, uri, None).await;
        assert_eq!(reply.status, StatusCode::NOT_FOUND, "{uri}");
        bodies.push((uri.to_string(), reply.status, reply.body));
    }
    for (uri, status, body) in bodies {
        let text = String::from_utf8_lossy(&body);
        assert!(!text.contains("AGE-SECRET-KEY"), "{uri} ({status})");
        assert!(!text.contains(&secret), "{uri} ({status})");
    }
    for entry in audit(&fx).await {
        assert!(!entry.subject.contains("AGE-SECRET-KEY"), "{entry:?}");
    }
}

#[tokio::test]
async fn reveal_key_and_key_saved_are_audited() {
    let fx = fixture().await;
    let ctx = fx.state.backup.ctx(&fx.state.mongo).await.unwrap();
    let key = service::reveal_key(&fx.state, &self::ctx(&fx))
        .await
        .unwrap();
    assert_eq!(
        key.expose_secret(),
        ctx.keys.primary_secret().expose_secret()
    );
    service::mark_key_saved(&fx.state, &self::ctx(&fx), true)
        .await
        .unwrap();
    let status = service::status(&fx.state).await.unwrap();
    assert!(status.chiave_salvata);
    let entries = audit(&fx).await;
    assert_eq!(
        actions(&entries),
        [
            ("backup.key.view", "chiave di recupero"),
            ("backup.settings", "chiave_salvata")
        ]
    );
    for entry in &entries {
        assert!(!entry.subject.contains("AGE-SECRET-KEY"));
    }
}

// --------------------------------------------------------- autenticazione

#[tokio::test]
async fn non_platform_user_gets_401_or_403() {
    let fx = fixture().await;
    let name = backup_now(&fx).await;
    // Senza sessione: 401.
    for (method, uri, body) in all_routes(&name) {
        let reply = call(&fx, method.clone(), &uri, None, body).await;
        assert_eq!(reply.status, StatusCode::UNAUTHORIZED, "{method} {uri}");
    }
    // Con la sessione di un utente di tenant: 401.
    let slug = TenantSlug::parse("acme").unwrap();
    let db = fx.state.mongo.tenant(&slug);
    db.collection::<Role>("roles")
        .insert_one(Role {
            slug: "test-role".to_string(),
            name: "Test Role".to_string(),
            description: None,
            priority: 10,
            is_system: false,
            grants: vec![GrantEntry {
                module: Module::Extensions,
                level: Level::Scrittura,
            }],
        })
        .await
        .unwrap();
    assign_roles(
        &fx.state.mongo,
        &slug,
        "user-1",
        vec!["test-role".to_string()],
    )
    .await
    .unwrap();
    let session = yggdrasil_auth::session::create_session(
        &db,
        yggdrasil_auth::session::TENANT_SESSIONS_COLLECTION,
        "user-1",
        std::time::Duration::from_secs(3600),
    )
    .await
    .unwrap();
    let cookie = cookie_header(
        &fx.state,
        yggdrasil_server::auth::SESSION_COOKIE_NAME,
        session.token,
    );
    for (method, uri, body) in all_routes(&name) {
        let reply = call(&fx, method.clone(), &uri, Some(&cookie), body).await;
        assert_eq!(reply.status, StatusCode::UNAUTHORIZED, "{method} {uri}");
    }
    // Le modifiche senza l'IP del client: 403.
    for (method, uri, body) in all_routes(&name) {
        if method == Method::GET {
            continue;
        }
        let mut request = axum::http::Request::builder()
            .method(method.clone())
            .uri(&uri)
            .header(header::COOKIE, &fx.cookie);
        let request = match body {
            Some(body) => request
                .header(header::CONTENT_TYPE, "application/json")
                .body(axum::body::Body::from(body.to_string())),
            None => {
                request = request.header(header::CONTENT_LENGTH, "0");
                request.body(axum::body::Body::empty())
            }
        }
        .unwrap();
        let response = fx.router.clone().oneshot(request).await.unwrap();
        assert_eq!(response.status(), StatusCode::FORBIDDEN, "{method} {uri}");
    }
    assert!(fx.dir.join(&name).is_file());
    assert!(audit(&fx).await.is_empty());
}

// ------------------------------------------- backup interni disattivati

#[tokio::test]
async fn disabled_status_builds_no_context_folder_or_key() {
    // Come in produzione dopo il setup: configurazione di Asterisk presente,
    // contesto dei backup non ancora costruito.
    let fx = fixture_with(false).await;
    fx.state
        .mongo
        .control()
        .collection::<Document>("platform_config")
        .insert_one(asterisk_document(
            &fx.state.asterisk_data_dir,
            &fx.state.asterisk_config_dir,
        ))
        .await
        .unwrap();
    assert!(!fx.dir.exists());
    let reply = send(&fx, Method::GET, "/platform/backup", None).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text());
    let body = reply.json();
    assert_eq!(body["impostazioni"]["pianificato"], json!(false), "{body}");
    assert_eq!(body["file"], json!([]), "{body}");
    assert!(body["prossimo"].is_null(), "{body}");
    // Leggere lo stato da spenti non crea cartella né chiave.
    assert!(!fx.dir.exists());
    // «Esegui ora» resta disponibile e costruisce il contesto.
    let name = backup_now(&fx).await;
    assert!(fx.dir.join("chiavi.age-identity").is_file());
    wait_for_file(&fx.dir, &name).await;
    // Ora c'è un backup: non più disattivati, anche con la pianificazione spenta.
    let status = service::status(&fx.state).await.unwrap();
    assert!(!status.disabled);
    assert_eq!(status.file.len(), 1);
}

#[tokio::test]
async fn disabled_flag_is_true_only_without_schedule_and_backups() {
    let fx = fixture().await;
    let status = service::status(&fx.state).await.unwrap();
    assert!(status.disabled);
    yggdrasil_server::backup::settings::save_settings(
        &fx.state.mongo.control(),
        &yggdrasil_server::backup::settings::BackupSettings {
            pianificato: true,
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let status = service::status(&fx.state).await.unwrap();
    assert!(!status.disabled);
    assert!(status.prossimo.is_some());
}

// ------------------------------------------------- contesto al primo uso

#[tokio::test]
async fn context_is_built_on_first_use_after_setup() {
    // Primo avvio: la configurazione di Asterisk non c'è ancora. Con i
    // backup interni spenti (predefinito) lo stato non costruisce il
    // contesto: si accendono, così lo stato ne ha bisogno.
    let fx = fixture_with(false).await;
    yggdrasil_server::backup::settings::save_settings(
        &fx.state.mongo.control(),
        &yggdrasil_server::backup::settings::BackupSettings {
            pianificato: true,
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let reply = send(&fx, Method::GET, "/platform/backup", None).await;
    assert_eq!(
        reply.status,
        StatusCode::INTERNAL_SERVER_ERROR,
        "{}",
        reply.text()
    );
    assert!(!fx.dir.exists());
    // Dopo il setup, senza riavvio: la cartella e le chiavi si creano.
    fx.state
        .mongo
        .control()
        .collection::<Document>("platform_config")
        .insert_one(asterisk_document(
            &fx.state.asterisk_data_dir,
            &fx.state.asterisk_config_dir,
        ))
        .await
        .unwrap();
    let reply = send(&fx, Method::GET, "/platform/backup", None).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text());
    assert!(fx.dir.join("chiavi.age-identity").is_file());
    let reply = send(&fx, Method::POST, "/platform/backup/esegui", None).await;
    assert_eq!(reply.status, StatusCode::ACCEPTED, "{}", reply.text());
    let name = reply.json()["nome"].as_str().unwrap().to_string();
    wait_for_file(&fx.dir, &name).await;
}
