//! Servizio e v1 dei backup di piattaforma (`/api/v1/platform/backup…`, spec
//! 8b §9 e §17.2; §8.2 e §8.5 della spec del backup): stato, impostazioni,
//! esecuzione, file, download (anche dalla rotta interna del pannello),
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
/// dopo il setup) e il contesto dei backup si costruisce subito, con lo
/// spazio libero `free` se dato (disco pieno simulato).
async fn fixture_with(asterisk: bool) -> Fixture {
    fixture_full(asterisk, None).await
}

async fn fixture_full(asterisk: bool, free: Option<u64>) -> Fixture {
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
        let mut ctx = BackupCtx::from_platform(mongo.clone(), dir.clone())
            .await
            .unwrap();
        ctx.free_space_override = free;
        BackupShared::with_ctx(ctx)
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
    // La v1 e le rotte interne di piattaforma del pannello, come in
    // `app.rs`; il client è `x-test-ip`, come lo metterebbe lo strato di
    // `ClientAddr`.
    let router = yggdrasil_server::api_v1::router(state.clone())
        .merge(yggdrasil_server::panel_files::platform_router(
            state.clone(),
        ))
        .layer(axum::middleware::from_fn(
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

    /// `error.code`, o `""`.
    fn code(&self) -> String {
        self.json()["error"]["code"]
            .as_str()
            .unwrap_or_default()
            .to_string()
    }

    /// `error.field`, se c'è.
    fn field(&self) -> Option<String> {
        self.json()["error"]["field"].as_str().map(str::to_string)
    }

    /// `error.message`, o `""`.
    fn message(&self) -> String {
        self.json()["error"]["message"]
            .as_str()
            .unwrap_or_default()
            .to_string()
    }
}

async fn call(
    fx: &Fixture,
    method: Method,
    uri: &str,
    cookie: Option<&str>,
    body: Option<Value>,
) -> Reply {
    call_raw(
        fx,
        method,
        uri,
        cookie,
        Some(OWN_IP),
        body.map(|body| body.to_string()),
    )
    .await
}

/// Come [`call`], con l'IP del client facoltativo (senza: nessun
/// `ClientAddr`) e il corpo così com'è.
async fn call_raw(
    fx: &Fixture,
    method: Method,
    uri: &str,
    cookie: Option<&str>,
    ip: Option<&str>,
    body: Option<String>,
) -> Reply {
    let mut request = axum::http::Request::builder().method(method).uri(uri);
    if let Some(ip) = ip {
        request = request.header("x-test-ip", ip);
    }
    if let Some(cookie) = cookie {
        request = request.header(header::COOKIE, cookie);
    }
    let request = match body {
        Some(body) => request
            .header(header::CONTENT_TYPE, "application/json")
            .body(axum::body::Body::from(body)),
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

/// Un backup scritto con un contesto nuovo sulla stessa cartella (stesse
/// chiavi, senza il disco pieno simulato del contesto della fixture).
async fn backup_with_fresh_ctx(fx: &Fixture) -> String {
    let ctx = BackupCtx::from_platform(fx.state.mongo.clone(), fx.dir.clone())
        .await
        .unwrap();
    run_backup(&ctx, BackupKind::Manual).await.unwrap().name
}

/// Un backup cifrato con un'altra chiave, copiato nella cartella senza
/// riepilogo: illeggibile per la piattaforma.
async fn backup_of_another_key(fx: &Fixture) -> String {
    let other = fx.root.join("altra-cartella");
    let ctx = BackupCtx::from_platform(fx.state.mongo.clone(), other.clone())
        .await
        .unwrap();
    let foreign = run_backup(&ctx, BackupKind::Manual).await.unwrap().name;
    let name = "yggdrasil-20200101-000000-manuale.yggbak";
    std::fs::copy(other.join(&foreign), fx.dir.join(name)).unwrap();
    name.to_string()
}

/// Aspetta che nessun backup giri più (lucchetto libero).
async fn wait_lock_free(dir: &Path) {
    for _ in 0..600 {
        if BackupLock::try_acquire(dir).is_ok() {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    panic!("il lucchetto dei backup non si libera");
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

const STATUS: &str = "/api/v1/platform/backup";
const SETTINGS: &str = "/api/v1/platform/backup/settings";
const RUN: &str = "/api/v1/platform/backup/run";
const FILES: &str = "/api/v1/platform/backup/files";

fn file_uri(name: &str) -> String {
    format!("{FILES}/{name}")
}

fn download_uri(name: &str) -> String {
    format!("{FILES}/{name}/file")
}

fn restore_uri(name: &str) -> String {
    format!("{FILES}/{name}/restore")
}

/// Le nove rotte della v1, con un nome valido dove serve: le prime cinque
/// senza nome, le ultime quattro con.
fn all_routes(name: &str) -> Vec<(Method, String, Option<Value>)> {
    vec![
        (Method::GET, STATUS.to_string(), None),
        (Method::GET, SETTINGS.to_string(), None),
        (
            Method::PATCH,
            SETTINGS.to_string(),
            Some(json!({"keep": 7})),
        ),
        (Method::POST, RUN.to_string(), None),
        (Method::GET, FILES.to_string(), None),
        (Method::GET, file_uri(name), None),
        (Method::GET, download_uri(name), None),
        (Method::DELETE, file_uri(name), None),
        (
            Method::POST,
            restore_uri(name),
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
    let reply = send(&fx, Method::GET, STATUS, None).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text());
    let body = reply.json();
    assert_eq!(body["recovery_key_saved"], json!(false));
    assert_eq!(body["disabled"], json!(false));
    assert_eq!(body["last_run"]["succeeded"], json!(true));
    assert_eq!(body["last_run"]["file"], json!(name));
    assert!(body["next_run_at"].is_string(), "{body}");
    let settings = send(&fx, Method::GET, SETTINGS, None).await;
    assert_eq!(settings.status, StatusCode::OK, "{}", settings.text());
    assert_eq!(
        settings.json(),
        json!({"scheduled": true, "time": "02:30", "keep": 7, "include_voicemail": true})
    );
    let reply = send(&fx, Method::GET, FILES, None).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text());
    let page = reply.json();
    assert_eq!(page["next_cursor"], Value::Null);
    let files = page["items"].as_array().unwrap();
    assert_eq!(files.len(), 1, "{page}");
    let file = &files[0];
    assert_eq!(file["name"], json!(name));
    assert_eq!(file["kind"], json!("manuale"));
    assert_eq!(file["tenants"], json!(["acme"]));
    assert_eq!(file["includes_voicemail"], json!(true));
    assert_eq!(file["readable"], json!(true));
    assert_eq!(file["version"], json!(env!("CARGO_PKG_VERSION")));
    assert!(file["created_at"].is_string());
    assert_eq!(
        file["size"].as_u64().unwrap(),
        std::fs::metadata(fx.dir.join(&name)).unwrap().len()
    );
    // Leggere stato, impostazioni e file non scrive audit.
    assert!(audit(&fx).await.is_empty());
}

/// Lo stato in inglese: le quattro chiavi, `last_run` con `started_at` RFC
/// 3339, nessun campo che porti la chiave di recupero (solo
/// `recovery_key_saved`); senza contesto dei backup 503 `unavailable`.
#[tokio::test]
async fn status_view_no_key() {
    let fx = fixture().await;
    let name = backup_now(&fx).await;
    let reply = send(&fx, Method::GET, STATUS, None).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text());
    let body = reply.json();
    let keys: std::collections::BTreeSet<&str> = body
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(
        keys,
        std::collections::BTreeSet::from([
            "recovery_key_saved",
            "last_run",
            "next_run_at",
            "disabled"
        ])
    );
    let last: std::collections::BTreeSet<&str> = body["last_run"]
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(
        last,
        std::collections::BTreeSet::from([
            "started_at",
            "succeeded",
            "duration_ms",
            "size",
            "file",
            "error"
        ])
    );
    let started = body["last_run"]["started_at"].as_str().unwrap();
    assert!(started.parse::<jiff::Timestamp>().is_ok(), "{started}");
    assert!(started.ends_with('Z'), "{started}");
    assert_eq!(body["last_run"]["file"], json!(name));
    assert_eq!(body["last_run"]["error"], Value::Null);
    assert_eq!(
        body["last_run"]["size"].as_u64().unwrap(),
        std::fs::metadata(fx.dir.join(&name)).unwrap().len()
    );
    let ctx = fx.state.backup.ctx(&fx.state.mongo).await.unwrap();
    let secret = ctx.keys.primary_secret().expose_secret().to_string();
    assert!(!reply.text().contains(&secret));
    assert!(!reply.text().contains("AGE-SECRET-KEY"));

    // Contesto che non si costruisce (nessuna configurazione di Asterisk) con
    // la pianificazione accesa: 503 col testo del pannello.
    drop(fx);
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
    let reply = send(&fx, Method::GET, STATUS, None).await;
    assert_eq!(
        reply.status,
        StatusCode::SERVICE_UNAVAILABLE,
        "{}",
        reply.text()
    );
    assert_eq!(reply.code(), "unavailable");
    assert_eq!(reply.message(), yggdrasil_ui::backup::UNAVAILABLE);
    // Le impostazioni si leggono anche così.
    let reply = send(&fx, Method::GET, SETTINGS, None).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text());
    assert_eq!(reply.json()["scheduled"], json!(true));
}

#[tokio::test]
async fn settings_validation_returns_422() {
    let fx = fixture().await;
    let base = json!({"scheduled": false, "time": "04:15", "keep": 3, "include_voicemail": false});
    for (field, value) in [
        ("time", json!("25:00")),
        ("time", json!("4:15")),
        ("keep", json!(0)),
        ("keep", json!(91)),
    ] {
        let mut body = base.clone();
        body[field] = value.clone();
        let reply = send(&fx, Method::PATCH, SETTINGS, Some(body)).await;
        assert_eq!(
            reply.status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{field} = {value}: {}",
            reply.text()
        );
        assert_eq!(reply.code(), "validation");
        assert_eq!(reply.field().as_deref(), Some(field), "{field} = {value}");
    }
    assert!(audit(&fx).await.is_empty(), "nessun audit sui rifiuti");

    let reply = send(&fx, Method::PATCH, SETTINGS, Some(base.clone())).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text());
    assert_eq!(reply.json(), base);
    let settings = send(&fx, Method::GET, SETTINGS, None).await.json();
    assert_eq!(settings, base);
    let status = send(&fx, Method::GET, STATUS, None).await.json();
    assert!(status["next_run_at"].is_null(), "non pianificato: {status}");
    // `recovery_key_saved` non si cambia dalle impostazioni: campo
    // sconosciuto, 422.
    let mut sneaky = base.clone();
    sneaky["recovery_key_saved"] = json!(true);
    let reply = send(&fx, Method::PATCH, SETTINGS, Some(sneaky)).await;
    assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
    let status = send(&fx, Method::GET, STATUS, None).await.json();
    assert_eq!(status["recovery_key_saved"], json!(false));

    let entries = audit(&fx).await;
    assert_eq!(actions(&entries), [("backup.settings", "impostazioni")]);
    assert_eq!(entries[0].user, fx.admin_id);
    assert_eq!(entries[0].ip.as_deref(), Some(OWN_IP));
}

/// `PATCH` parziale: i campi assenti restano quelli salvati (il `PUT` di
/// prima li rimetteva ai predefiniti); valori fuori dai limiti, `{}` e
/// `null` sono 422 e non scrivono; una voce d'audit per modifica.
#[tokio::test]
async fn backup_settings_patch_keeps_absent() {
    let fx = fixture().await;
    let saved = json!({"scheduled": true, "time": "04:15", "keep": 3, "include_voicemail": false});
    let reply = send(&fx, Method::PATCH, SETTINGS, Some(saved.clone())).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text());

    let reply = send(&fx, Method::PATCH, SETTINGS, Some(json!({"keep": 5}))).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text());
    let mut expected = saved.clone();
    expected["keep"] = json!(5);
    assert_eq!(reply.json(), expected);
    assert_eq!(
        send(&fx, Method::GET, SETTINGS, None).await.json(),
        expected
    );

    for (body, field) in [
        (json!({"time": "25:00"}), "time"),
        (json!({"keep": 0}), "keep"),
        (json!({"keep": 91}), "keep"),
        (json!({"keep": -1}), "keep"),
        (json!({"keep": null}), "keep"),
        (json!({"time": null}), "time"),
        (json!({"scheduled": null}), "scheduled"),
        (json!({"include_voicemail": null}), "include_voicemail"),
        (json!({"scheduled": "sì"}), "scheduled"),
        (json!({}), "body"),
    ] {
        let reply = send(&fx, Method::PATCH, SETTINGS, Some(body.clone())).await;
        assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
        assert_eq!(reply.code(), "validation", "{body}");
        assert_eq!(reply.field().as_deref(), Some(field), "{body}");
    }
    // Il corpo `null`: 422.
    let reply = call_raw(
        &fx,
        Method::PATCH,
        SETTINGS,
        Some(&fx.cookie),
        Some(OWN_IP),
        Some("null".to_string()),
    )
    .await;
    assert_eq!(
        reply.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{}",
        reply.text()
    );
    assert_eq!(reply.code(), "validation");
    assert_eq!(
        send(&fx, Method::GET, SETTINGS, None).await.json(),
        expected
    );
    let entries = audit(&fx).await;
    assert_eq!(
        actions(&entries),
        [
            ("backup.settings", "impostazioni"),
            ("backup.settings", "impostazioni")
        ]
    );
}

// --------------------------------------------------------------- esecuzione

#[tokio::test]
async fn run_now_returns_202_and_the_file_appears() {
    let fx = fixture().await;
    let reply = send(&fx, Method::POST, RUN, None).await;
    assert_eq!(reply.status, StatusCode::ACCEPTED, "{}", reply.text());
    let name = reply.json()["name"].as_str().unwrap().to_string();
    assert!(name.ends_with("-manuale.yggbak"), "{name}");
    wait_for_file(&fx.dir, &name).await;
    let files = send(&fx, Method::GET, FILES, None).await.json();
    assert_eq!(files["items"][0]["name"], json!(name));
    let status = send(&fx, Method::GET, STATUS, None).await.json();
    assert_eq!(status["last_run"]["file"], json!(name));
    let entries = audit(&fx).await;
    assert_eq!(actions(&entries), [("backup.run", name.as_str())]);
    assert_eq!(entries[0].user, fx.admin_id);
    assert_eq!(entries[0].ip.as_deref(), Some(OWN_IP));
}

/// 202 con `name` e `Location`; un corpo è 422; un secondo `run` mentre il
/// primo gira è 409 `conflict`.
#[tokio::test]
async fn run_202_location() {
    let fx = fixture().await;
    let reply = send(&fx, Method::POST, RUN, Some(json!({"x": 1}))).await;
    assert_eq!(
        reply.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{}",
        reply.text()
    );
    assert_eq!(reply.code(), "validation");
    assert!(audit(&fx).await.is_empty());

    let reply = send(&fx, Method::POST, RUN, None).await;
    assert_eq!(reply.status, StatusCode::ACCEPTED, "{}", reply.text());
    let name = reply.json()["name"].as_str().unwrap().to_string();
    assert_eq!(
        reply.headers[header::LOCATION].to_str().unwrap(),
        format!("/api/v1/platform/backup/files/{name}")
    );
    wait_for_file(&fx.dir, &name).await;
    // Un backup in corso (lucchetto tenuto a mano): il secondo `run` è 409.
    let lock = BackupLock::try_acquire(&fx.dir).unwrap();
    let second = send(&fx, Method::POST, RUN, None).await;
    assert_eq!(second.status, StatusCode::CONFLICT, "{}", second.text());
    assert_eq!(second.code(), "conflict");
    drop(lock);
    let reply = send(&fx, Method::GET, &file_uri(&name), None).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text());
    assert_eq!(actions(&audit(&fx).await), [("backup.run", name.as_str())]);
}

#[tokio::test]
async fn run_now_while_busy_is_409() {
    let fx = fixture().await;
    let lock = BackupLock::try_acquire(&fx.dir).unwrap();
    let reply = send(&fx, Method::POST, RUN, None).await;
    assert_eq!(reply.status, StatusCode::CONFLICT, "{}", reply.text());
    assert_eq!(reply.code(), "conflict");
    assert!(reply.message().contains("già in corso"), "{}", reply.text());
    // Anche cancellazione e ripristino aspettano il lucchetto.
    drop(lock);
    let name = backup_now(&fx).await;
    let _lock = BackupLock::try_acquire(&fx.dir).unwrap();
    let reply = send(&fx, Method::DELETE, &file_uri(&name), None).await;
    assert_eq!(reply.status, StatusCode::CONFLICT);
    assert_eq!(reply.code(), "conflict");
    let reply = send(
        &fx,
        Method::POST,
        &restore_uri(&name),
        Some(json!({"tenant": "acme"})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::CONFLICT);
    assert_eq!(reply.code(), "conflict");
    assert!(fx.dir.join(&name).is_file());
    assert!(audit(&fx).await.is_empty());
}

// --------------------------------------------------------------------- file

/// Elenco dal più recente, a pagine, con il filtro `kind`; un file
/// illeggibile ha `kind: null` e `readable: false`; il singolo file 200 o
/// 404; un nome non valido 422 su `name`.
#[tokio::test]
async fn files_collection_and_get() {
    let fx = fixture().await;
    let name = backup_now(&fx).await;
    let bytes = std::fs::read(fx.dir.join(&name)).unwrap();
    // Una copia più vecchia, senza riepilogo (si decifra) e una troncata
    // più recente (illeggibile).
    let older = "yggdrasil-20200101-000000-manuale.yggbak";
    std::fs::write(fx.dir.join(older), &bytes).unwrap();
    let broken = "yggdrasil-29990101-000000-manuale.yggbak";
    std::fs::write(fx.dir.join(broken), &bytes[..bytes.len() / 2]).unwrap();

    let page = send(&fx, Method::GET, FILES, None).await.json();
    let names: Vec<&str> = page["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|file| file["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, [broken, name.as_str(), older]);
    assert_eq!(page["items"][0]["kind"], Value::Null);
    assert_eq!(page["items"][0]["readable"], json!(false));
    assert_eq!(page["items"][0]["created_at"], Value::Null);
    assert_eq!(page["items"][1]["kind"], json!("manuale"));
    assert_eq!(page["items"][2]["kind"], json!("manuale"));
    assert_eq!(page["items"][2]["readable"], json!(true));

    // A pagine di uno: stesso ordine.
    let mut walked = Vec::new();
    let mut uri = format!("{FILES}?limit=1");
    for _ in 0..5 {
        let page = send(&fx, Method::GET, &uri, None).await.json();
        assert_eq!(page["items"].as_array().unwrap().len(), 1, "{page}");
        walked.push(page["items"][0]["name"].as_str().unwrap().to_string());
        match page["next_cursor"].as_str() {
            Some(cursor) => uri = format!("{FILES}?limit=1&cursor={cursor}"),
            None => break,
        }
    }
    assert_eq!(walked, [broken, name.as_str(), older]);

    let page = send(&fx, Method::GET, &format!("{FILES}?kind=manuale"), None)
        .await
        .json();
    assert_eq!(page["items"].as_array().unwrap().len(), 2, "{page}");
    let page = send(&fx, Method::GET, &format!("{FILES}?kind=pianificato"), None)
        .await
        .json();
    assert_eq!(page["items"], json!([]));
    let reply = send(&fx, Method::GET, &format!("{FILES}?kind=boh"), None).await;
    assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(reply.code(), "validation");
    assert_eq!(reply.field().as_deref(), Some("kind"));

    let reply = send(&fx, Method::GET, &file_uri(&name), None).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text());
    assert_eq!(reply.json()["name"], json!(name));
    assert_eq!(reply.json()["kind"], json!("manuale"));
    let reply = send(
        &fx,
        Method::GET,
        &file_uri("yggdrasil-20300101-000000-manuale.yggbak"),
        None,
    )
    .await;
    assert_eq!(reply.status, StatusCode::NOT_FOUND);
    assert_eq!(reply.code(), "not_found");
    let reply = send(&fx, Method::GET, &file_uri("nome%20sbagliato"), None).await;
    assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(reply.code(), "validation");
    assert_eq!(reply.field().as_deref(), Some("name"));
    assert!(audit(&fx).await.is_empty());
}

// ------------------------------------------------------------------ download

#[tokio::test]
async fn download_streams_the_file_and_audits() {
    let fx = fixture().await;
    let name = backup_now(&fx).await;
    // La v1 e la rotta del pannello danno lo stesso file.
    for uri in [download_uri(&name), format!("/platform/backup/file/{name}")] {
        let reply = send(&fx, Method::GET, &uri, None).await;
        assert_eq!(reply.status, StatusCode::OK, "{uri}");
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
    }
    let entries = audit(&fx).await;
    assert_eq!(
        actions(&entries),
        [
            ("backup.download", name.as_str()),
            ("backup.download", name.as_str())
        ]
    );
    assert!(entries.iter().all(|e| e.ip.as_deref() == Some(OWN_IP)));

    // Un nome valido che non c'è: 404, senza audit; JSON nella v1, testo
    // nel pannello.
    let missing = "yggdrasil-20200101-000000-manuale.yggbak";
    let reply = send(&fx, Method::GET, &download_uri(missing), None).await;
    assert_eq!(reply.status, StatusCode::NOT_FOUND);
    assert_eq!(reply.code(), "not_found");
    let reply = send(
        &fx,
        Method::GET,
        &format!("/platform/backup/file/{missing}"),
        None,
    )
    .await;
    assert_eq!(reply.status, StatusCode::NOT_FOUND);
    assert_eq!(reply.json(), Value::Null);
    assert_eq!(audit(&fx).await.len(), 2);
}

/// Intestazioni del download della v1: `Content-Length` uguale a `size`
/// dell'elenco, `Content-Disposition`, `no-store`; audit con l'IP; senza
/// `ClientAddr` (una lettura) l'audit resta senza IP.
#[tokio::test]
async fn download_v1_headers() {
    let fx = fixture().await;
    let name = backup_now(&fx).await;
    let view = send(&fx, Method::GET, &file_uri(&name), None).await.json();
    let reply = send(&fx, Method::GET, &download_uri(&name), None).await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(
        reply.headers[header::CONTENT_LENGTH].to_str().unwrap(),
        view["size"].as_u64().unwrap().to_string()
    );
    assert_eq!(
        reply.headers[header::CONTENT_DISPOSITION].to_str().unwrap(),
        format!("attachment; filename=\"{name}\"")
    );
    assert_eq!(
        reply.headers[header::CACHE_CONTROL].to_str().unwrap(),
        "no-store"
    );
    let reply = call_raw(
        &fx,
        Method::GET,
        &download_uri(&name),
        Some(&fx.cookie),
        None,
        None,
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK);
    let entries = audit(&fx).await;
    assert_eq!(
        actions(&entries),
        [
            ("backup.download", name.as_str()),
            ("backup.download", name.as_str())
        ]
    );
    assert_eq!(entries[0].user, fx.admin_id);
    assert_eq!(entries[0].ip.as_deref(), Some(OWN_IP));
    assert_eq!(entries[1].ip, None);
}

#[tokio::test]
async fn bad_names_are_422_and_never_touch_the_disk() {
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
        for (method, uri, body) in all_routes(bad).into_iter().skip(5) {
            let reply = send(&fx, method.clone(), &uri, body).await;
            assert_eq!(
                reply.status,
                StatusCode::UNPROCESSABLE_ENTITY,
                "{method} {uri}: {}",
                reply.text()
            );
            assert_eq!(reply.code(), "validation", "{method} {uri}");
            assert_eq!(reply.field().as_deref(), Some("name"), "{method} {uri}");
            // Lo stesso testo su ogni rotta (file, download, `DELETE`,
            // ripristino).
            assert_eq!(
                reply.message(),
                yggdrasil_server::api_v1::platform_backup::INVALID_NAME,
                "{method} {uri}"
            );
        }
        // La rotta del pannello resta com'era: 400 in testo semplice.
        let reply = send(
            &fx,
            Method::GET,
            &format!("/platform/backup/file/{bad}"),
            None,
        )
        .await;
        assert_eq!(reply.status, StatusCode::BAD_REQUEST, "{bad}");
        assert_eq!(reply.json(), Value::Null, "{bad}");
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
    let reply = send(&fx, Method::DELETE, &file_uri(&name), None).await;
    assert_eq!(reply.status, StatusCode::NO_CONTENT, "{}", reply.text());
    assert!(!fx.dir.join(&name).exists());
    assert!(!summary.exists());
    let entries = audit(&fx).await;
    assert_eq!(actions(&entries), [("backup.delete", name.as_str())]);
    assert_eq!(entries[0].user, fx.admin_id);
    // Una seconda volta: 404, senza audit.
    let reply = send(&fx, Method::DELETE, &file_uri(&name), None).await;
    assert_eq!(reply.status, StatusCode::NOT_FOUND);
    assert_eq!(audit(&fx).await.len(), 1);
    let files = send(&fx, Method::GET, FILES, None).await.json();
    assert_eq!(files["items"], json!([]));
}

/// `DELETE`: 204, poi 404 `not_found`; con un backup o un ripristino in
/// corso 409 `conflict` e il file resta.
#[tokio::test]
async fn delete_204_404_409() {
    let fx = fixture().await;
    let first = backup_now(&fx).await;
    let second = backup_now(&fx).await;
    let lock = BackupLock::try_acquire(&fx.dir).unwrap();
    let reply = send(&fx, Method::DELETE, &file_uri(&first), None).await;
    assert_eq!(reply.status, StatusCode::CONFLICT, "{}", reply.text());
    assert_eq!(reply.code(), "conflict");
    assert!(fx.dir.join(&first).is_file());
    drop(lock);
    let reply = send(&fx, Method::DELETE, &file_uri(&first), None).await;
    assert_eq!(reply.status, StatusCode::NO_CONTENT, "{}", reply.text());
    assert!(reply.body.is_empty());
    let reply = send(&fx, Method::DELETE, &file_uri(&first), None).await;
    assert_eq!(reply.status, StatusCode::NOT_FOUND);
    assert_eq!(reply.code(), "not_found");
    let reply = send(&fx, Method::GET, &file_uri(&first), None).await;
    assert_eq!(reply.status, StatusCode::NOT_FOUND);
    assert!(fx.dir.join(&second).is_file());
    assert_eq!(
        actions(&audit(&fx).await),
        [("backup.delete", first.as_str())]
    );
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

    // Tenant non valido o assente dal backup: 422 su `tenant`, nulla toccato.
    for tenant in ["Non Valido", "beta"] {
        let reply = send(
            &fx,
            Method::POST,
            &restore_uri(&name),
            Some(json!({"tenant": tenant})),
        )
        .await;
        assert_eq!(
            reply.status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{tenant}: {}",
            reply.text()
        );
        assert_eq!(reply.field().as_deref(), Some("tenant"), "{tenant}");
    }
    // Backup che non c'è: 404.
    let reply = send(
        &fx,
        Method::POST,
        &restore_uri("yggdrasil-20200101-000000-manuale.yggbak"),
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
        &restore_uri(&name),
        Some(json!({"tenant": "acme"})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text());
    let body = reply.json();
    assert_eq!(body["tenant"], json!("acme"));
    assert_eq!(body["name"], json!(name));
    let safety = body["safety_backup"].as_str().unwrap();
    assert!(safety.ends_with("-prima_del_ripristino.yggbak"), "{safety}");
    assert_eq!(body["warnings"], json!([]));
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

/// La vista del ripristino riuscito: le quattro chiavi, `safety_backup` col
/// nome del backup di sicurezza (che compare fra i file come
/// `prima_del_ripristino`).
#[tokio::test]
async fn restore_200_view() {
    let fx = fixture().await;
    let name = backup_now(&fx).await;
    let reply = send(
        &fx,
        Method::POST,
        &restore_uri(&name),
        Some(json!({"tenant": "acme"})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text());
    let body = reply.json();
    let keys: std::collections::BTreeSet<&str> = body
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(
        keys,
        std::collections::BTreeSet::from(["tenant", "name", "safety_backup", "warnings"])
    );
    let safety = body["safety_backup"].as_str().unwrap().to_string();
    let view = send(&fx, Method::GET, &file_uri(&safety), None).await;
    assert_eq!(view.status, StatusCode::OK, "{}", view.text());
    assert_eq!(view.json()["kind"], json!("prima_del_ripristino"));
    // Il corpo vuole solo `tenant`.
    let reply = send(
        &fx,
        Method::POST,
        &restore_uri(&name),
        Some(json!({"tenant": "acme", "force": true})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
    let reply = send(&fx, Method::POST, &restore_uri(&name), Some(json!({}))).await;
    assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(reply.field().as_deref(), Some("tenant"));
}

/// Errori del ripristino (spec 8b §17): tenant assente 422 su `tenant`,
/// migrazioni sconosciute 422 su `migrations` con i nomi, archivio di
/// un'altra chiave 422 su `name` col testo fisso, spazio insufficiente 507.
#[tokio::test]
async fn restore_errors() {
    // Disco pieno simulato nel contesto della fixture: i backup del test si
    // scrivono con un contesto nuovo.
    let fx = fixture_full(true, Some(1024)).await;
    let name = backup_with_fresh_ctx(&fx).await;

    let reply = send(
        &fx,
        Method::POST,
        &restore_uri(&name),
        Some(json!({"tenant": "beta"})),
    )
    .await;
    assert_eq!(
        reply.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{}",
        reply.text()
    );
    assert_eq!(reply.code(), "validation");
    assert_eq!(reply.field().as_deref(), Some("tenant"));

    tenant_db(&fx.state.mongo, "acme")
        .collection::<Document>("_schema_migrations")
        .insert_one(doc! { "_id": "telephony:9999", "applied_at": mongodb::bson::DateTime::now() })
        .await
        .unwrap();
    let newer = backup_with_fresh_ctx(&fx).await;
    tenant_db(&fx.state.mongo, "acme")
        .collection::<Document>("_schema_migrations")
        .delete_one(doc! { "_id": "telephony:9999" })
        .await
        .unwrap();
    let reply = send(
        &fx,
        Method::POST,
        &restore_uri(&newer),
        Some(json!({"tenant": "acme"})),
    )
    .await;
    assert_eq!(
        reply.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{}",
        reply.text()
    );
    assert_eq!(reply.field().as_deref(), Some("migrations"));
    assert!(
        reply.message().contains("telephony:9999"),
        "{}",
        reply.text()
    );

    let foreign = backup_of_another_key(&fx).await;
    let reply = send(
        &fx,
        Method::POST,
        &restore_uri(&foreign),
        Some(json!({"tenant": "acme"})),
    )
    .await;
    assert_eq!(
        reply.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{}",
        reply.text()
    );
    assert_eq!(reply.code(), "validation");
    assert_eq!(reply.field().as_deref(), Some("name"));
    assert_eq!(
        reply.message(),
        "Il backup non si legge: file danneggiato o cifrato con un'altra chiave."
    );

    let reply = send(
        &fx,
        Method::POST,
        &restore_uri(&name),
        Some(json!({"tenant": "acme"})),
    )
    .await;
    assert_eq!(
        reply.status,
        StatusCode::INSUFFICIENT_STORAGE,
        "{}",
        reply.text()
    );
    assert_eq!(reply.code(), "insufficient_storage");
    assert_eq!(reply.message(), yggdrasil_ui::backup::NO_SPACE);
    assert!(audit(&fx).await.is_empty());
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
        &restore_uri(&name),
        Some(json!({"tenant": "acme"})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text());
    assert_eq!(
        reply.json()["warnings"],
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
        &restore_uri(&name),
        Some(json!({"tenant": "acme"})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text());
    assert_eq!(reply.json()["warnings"], json!([]));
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
        &restore_uri(&name),
        Some(json!({"tenant": "acme"})),
    )
    .await;
    assert_eq!(
        reply.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{}",
        reply.text()
    );
    assert_eq!(reply.field().as_deref(), Some("migrations"));
    assert!(
        reply.message().contains("telephony:9999"),
        "{}",
        reply.text()
    );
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
        &restore_uri(&name),
        Some(json!({"tenant": "acme"})),
    )
    .await;
    assert_eq!(
        reply.status,
        StatusCode::INTERNAL_SERVER_ERROR,
        "{}",
        reply.text()
    );
    assert_eq!(reply.code(), "operation_failed");
    // Il testo del pannello, col nome del backup di sicurezza.
    let message = reply.message();
    assert!(message.contains("tornato com'era"), "{message}");
    let safety = message.rsplit(' ').next().unwrap();
    assert!(
        safety.ends_with("-prima_del_ripristino.yggbak"),
        "{message}"
    );
    assert_eq!(
        message,
        yggdrasil_ui::backup::RESTORE_ROLLED_BACK.replace("{}", safety)
    );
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
        .uri(restore_uri(&name))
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

// ---------------------------------------------------- testi della libreria

/// Gli errori dei backup non portano mai il testo del dominio, di `age`, di
/// MongoDB o dell'I/O: la risposta ha il testo nostro, il log l'originale.
#[tokio::test]
async fn library_text_never_leaks() {
    let capture = crate::config_v1::capture_logs();
    let fx = fixture_full(true, Some(1024)).await;
    let name = backup_with_fresh_ctx(&fx).await;
    let foreign = backup_of_another_key(&fx).await;
    let mut bodies = Vec::new();

    // Archivio di un'altra chiave.
    let reply = send(
        &fx,
        Method::POST,
        &restore_uri(&foreign),
        Some(json!({"tenant": "acme"})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
    bodies.push(reply.text());
    // Spazio insufficiente per il backup di sicurezza.
    let reply = send(
        &fx,
        Method::POST,
        &restore_uri(&name),
        Some(json!({"tenant": "acme"})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::INSUFFICIENT_STORAGE);
    bodies.push(reply.text());
    // Backup su un disco pieno: 202, poi l'esito con il testo del pannello.
    let reply = send(&fx, Method::POST, RUN, None).await;
    assert_eq!(reply.status, StatusCode::ACCEPTED, "{}", reply.text());
    wait_lock_free(&fx.dir).await;
    let reply = send(&fx, Method::GET, STATUS, None).await;
    assert_eq!(reply.json()["last_run"]["succeeded"], json!(false));
    assert_eq!(
        reply.json()["last_run"]["error"],
        json!(yggdrasil_ui::backup::NO_SPACE)
    );
    bodies.push(reply.text());
    // Ripristino fallito a metà (contesto senza disco pieno).
    drop(fx);
    let fx = fixture().await;
    let name = backup_now(&fx).await;
    let ctx = fx.state.backup.ctx(&fx.state.mongo).await.unwrap();
    *ctx.fail_at.lock().unwrap() = Some(FailPoint::CollectionSwap(1));
    let reply = send(
        &fx,
        Method::POST,
        &restore_uri(&name),
        Some(json!({"tenant": "acme"})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::INTERNAL_SERVER_ERROR);
    bodies.push(reply.text());
    // Backup non disponibili.
    drop(fx);
    let fx = fixture_with(false).await;
    let reply = send(&fx, Method::POST, RUN, None).await;
    assert_eq!(
        reply.status,
        StatusCode::SERVICE_UNAVAILABLE,
        "{}",
        reply.text()
    );
    bodies.push(reply.text());

    for body in &bodies {
        for domain in [
            "backup illeggibile",
            "spazio insufficiente per",
            "servono",
            "byte liberi",
            "ripristino non riuscito (",
            "backup non disponibili:",
            "MongoDB",
            // Testi di `age` e dell'archivio (non la parola «message»).
            "age::",
            "decrypt",
            "No matching keys",
            "errore di I/O",
        ] {
            assert!(!body.contains(domain), "«{domain}» in {body}");
        }
    }
    let log = capture.text();
    for original in [
        "backup illeggibile",
        "spazio insufficiente per il backup di sicurezza",
        "tornato com'era con il backup",
        "backup non disponibili",
    ] {
        assert!(log.contains(original), "«{original}» assente dal log");
    }
}

// ------------------------------------------------------------------ chiave

/// La chiave di recupero non esce da nessuna rotta della v1 (né da una
/// rotta della chiave, che non esiste) né dall'audit.
#[tokio::test]
async fn recovery_key_never_in_v1() {
    let fx = fixture().await;
    let ctx = fx.state.backup.ctx(&fx.state.mongo).await.unwrap();
    let secret = ctx.keys.primary_secret().expose_secret().to_string();
    assert!(secret.starts_with("AGE-SECRET-KEY"));
    let name = backup_now(&fx).await;
    let mut bodies = Vec::new();
    for (method, uri, body) in all_routes(&name) {
        let reply = send(&fx, method, &uri, body).await;
        bodies.push((uri, reply.status, reply.body));
        wait_lock_free(&fx.dir).await;
    }
    // Anche le rotte che non esistono (nessuna rotta della chiave): 404 JSON.
    for uri in [
        "/api/v1/platform/backup/key",
        "/api/v1/platform/backup/recovery-key",
    ] {
        let reply = send(&fx, Method::GET, uri, None).await;
        assert_eq!(reply.status, StatusCode::NOT_FOUND, "{uri}");
        assert_eq!(reply.code(), "not_found", "{uri}");
        bodies.push((uri.to_string(), reply.status, reply.body));
    }
    for (uri, status, body) in bodies {
        let text = String::from_utf8_lossy(&body);
        assert!(!text.contains("AGE-SECRET-KEY"), "{uri} ({status})");
        assert!(!text.contains(&secret), "{uri} ({status})");
    }
    for entry in audit(&fx).await {
        assert!(!entry.subject.contains("AGE-SECRET-KEY"), "{entry:?}");
        assert!(!entry.subject.contains(&secret), "{entry:?}");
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
    let reply = send(&fx, Method::GET, STATUS, None).await;
    assert_eq!(reply.json()["recovery_key_saved"], json!(true));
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

/// Le nove rotte: senza sessione, con la sessione di un tenant o con un
/// Bearer 401 `unauthenticated`; nulla cambia.
#[tokio::test]
async fn platform_session_only() {
    let fx = fixture().await;
    let name = backup_now(&fx).await;
    // Senza sessione: 401.
    for (method, uri, body) in all_routes(&name) {
        let reply = call(&fx, method.clone(), &uri, None, body).await;
        assert_eq!(reply.status, StatusCode::UNAUTHORIZED, "{method} {uri}");
        assert_eq!(reply.code(), "unauthenticated", "{method} {uri}");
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
        assert_eq!(reply.code(), "unauthenticated", "{method} {uri}");
    }
    // Con un Bearer: 401 (la v1 della piattaforma non lo legge).
    for (method, uri, body) in all_routes(&name) {
        let mut request = axum::http::Request::builder()
            .method(method.clone())
            .uri(&uri)
            .header("x-test-ip", OWN_IP)
            .header(header::AUTHORIZATION, "Bearer ygg_qualunque");
        let request = match body {
            Some(body) => {
                request = request.header(header::CONTENT_TYPE, "application/json");
                request.body(axum::body::Body::from(body.to_string()))
            }
            None => request.body(axum::body::Body::empty()),
        }
        .unwrap();
        let response = fx.router.clone().oneshot(request).await.unwrap();
        assert_eq!(
            response.status(),
            StatusCode::UNAUTHORIZED,
            "{method} {uri}"
        );
    }
    assert!(fx.dir.join(&name).is_file());
    assert!(audit(&fx).await.is_empty());
}

/// Le scritture senza l'IP del client: 403 `forbidden` in JSON; le letture
/// (download compreso) passano.
#[tokio::test]
async fn write_without_client_addr_403() {
    let fx = fixture().await;
    let name = backup_now(&fx).await;
    let cookie = fx.cookie.clone();
    for (method, uri, body) in all_routes(&name) {
        let reply = call_raw(
            &fx,
            method.clone(),
            &uri,
            Some(&cookie),
            None,
            body.map(|body| body.to_string()),
        )
        .await;
        if method == Method::GET {
            assert_eq!(reply.status, StatusCode::OK, "{method} {uri}");
        } else {
            assert_eq!(reply.status, StatusCode::FORBIDDEN, "{method} {uri}");
            assert_eq!(reply.code(), "forbidden", "{method} {uri}");
        }
    }
    assert!(fx.dir.join(&name).is_file());
    // Solo il download, senza IP.
    let entries = audit(&fx).await;
    assert_eq!(actions(&entries), [("backup.download", name.as_str())]);
    assert_eq!(entries[0].ip, None);
}

// ---------------------------------------------------------------- audit

/// Le voci d'audit della v1: `backup.settings`, `backup.run`,
/// `backup.download`, `backup.delete`, `backup.restore.tenant`, una per
/// operazione, con l'amministratore e l'IP della richiesta.
#[tokio::test]
async fn audit_platform_entries() {
    let fx = fixture().await;
    let reply = send(&fx, Method::PATCH, SETTINGS, Some(json!({"keep": 5}))).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text());
    let reply = send(&fx, Method::POST, RUN, None).await;
    assert_eq!(reply.status, StatusCode::ACCEPTED, "{}", reply.text());
    let name = reply.json()["name"].as_str().unwrap().to_string();
    wait_for_file(&fx.dir, &name).await;
    let reply = send(&fx, Method::GET, &download_uri(&name), None).await;
    assert_eq!(reply.status, StatusCode::OK);
    let reply = send(
        &fx,
        Method::POST,
        &restore_uri(&name),
        Some(json!({"tenant": "acme"})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text());
    let safety = reply.json()["safety_backup"].as_str().unwrap().to_string();
    let reply = send(&fx, Method::DELETE, &file_uri(&safety), None).await;
    assert_eq!(reply.status, StatusCode::NO_CONTENT, "{}", reply.text());
    let entries = audit(&fx).await;
    let restored = format!("acme da {name}");
    assert_eq!(
        actions(&entries),
        [
            ("backup.settings", "impostazioni"),
            ("backup.run", name.as_str()),
            ("backup.download", name.as_str()),
            ("backup.restore.tenant", restored.as_str()),
            ("backup.delete", safety.as_str()),
        ]
    );
    for entry in &entries {
        assert_eq!(entry.user, fx.admin_id, "{entry:?}");
        assert_eq!(entry.ip.as_deref(), Some(OWN_IP), "{entry:?}");
    }
}

// --------------------------------------------------------------- OpenAPI

/// Le nove rotte nel documento: tag `platform`, 401 su tutte, 403 sulle
/// scritture, nessun 429; download `application/octet-stream`; 507 e 503
/// documentati; gli schemi delle viste.
#[tokio::test]
async fn openapi_lists_routes_and_schemas() {
    let document = serde_json::to_value(yggdrasil_server::api_v1::openapi()).unwrap();
    let routes = [
        ("get", "/api/v1/platform/backup"),
        ("get", "/api/v1/platform/backup/settings"),
        ("patch", "/api/v1/platform/backup/settings"),
        ("post", "/api/v1/platform/backup/run"),
        ("get", "/api/v1/platform/backup/files"),
        ("get", "/api/v1/platform/backup/files/{name}"),
        ("get", "/api/v1/platform/backup/files/{name}/file"),
        ("delete", "/api/v1/platform/backup/files/{name}"),
        ("post", "/api/v1/platform/backup/files/{name}/restore"),
    ];
    for (method, path) in routes {
        let operation = &document["paths"][path][method];
        assert!(operation.is_object(), "{method} {path} assente");
        assert_eq!(operation["tags"], json!(["platform"]), "{method} {path}");
        assert_eq!(
            operation["security"],
            json!([{"platform_session": []}]),
            "{method} {path}"
        );
        let responses = operation["responses"].as_object().unwrap();
        assert!(responses.contains_key("401"), "{method} {path}");
        assert_eq!(
            responses.contains_key("403"),
            method != "get",
            "{method} {path}"
        );
        assert!(!responses.contains_key("429"), "{method} {path}");
    }
    let download = &document["paths"]["/api/v1/platform/backup/files/{name}/file"]["get"];
    assert!(
        download["responses"]["200"]["content"]["application/octet-stream"].is_object(),
        "{download}"
    );
    let restore = &document["paths"]["/api/v1/platform/backup/files/{name}/restore"]["post"];
    for status in ["507", "503", "500", "409", "422"] {
        assert!(
            restore["responses"][status].is_object(),
            "ripristino senza {status}"
        );
    }
    let status = &document["paths"]["/api/v1/platform/backup"]["get"];
    assert!(status["responses"]["503"].is_object());
    let schemas = &document["components"]["schemas"];
    for name in [
        "BackupStatusView",
        "BackupSettingsView",
        "BackupSettingsPatchBody",
        "BackupFileView",
        "BackupRunView",
        "RestoreBody",
        "RestoreView",
        "BackupKind",
    ] {
        assert!(schemas[name].is_object(), "schema {name} assente");
    }
    // Lo schema dello stato non ha la chiave di recupero.
    let properties = schemas["BackupStatusView"]["properties"]
        .as_object()
        .unwrap();
    assert!(
        properties
            .keys()
            .all(|key| !key.contains("key") || key == "recovery_key_saved")
    );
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
    let reply = send(&fx, Method::GET, STATUS, None).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text());
    let body = reply.json();
    assert_eq!(body["disabled"], json!(true), "{body}");
    assert!(body["next_run_at"].is_null(), "{body}");
    let settings = send(&fx, Method::GET, SETTINGS, None).await.json();
    assert_eq!(settings["scheduled"], json!(false), "{settings}");
    let reply = send(&fx, Method::GET, FILES, None).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text());
    assert_eq!(reply.json()["items"], json!([]));
    // Leggere stato ed elenco da spenti non crea cartella né chiave.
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
    let reply = send(&fx, Method::GET, STATUS, None).await;
    assert_eq!(
        reply.status,
        StatusCode::SERVICE_UNAVAILABLE,
        "{}",
        reply.text()
    );
    assert_eq!(reply.code(), "unavailable");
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
    let reply = send(&fx, Method::GET, STATUS, None).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text());
    assert!(fx.dir.join("chiavi.age-identity").is_file());
    let reply = send(&fx, Method::POST, RUN, None).await;
    assert_eq!(reply.status, StatusCode::ACCEPTED, "{}", reply.text());
    let name = reply.json()["name"].as_str().unwrap().to_string();
    wait_for_file(&fx.dir, &name).await;
}
