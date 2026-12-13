//! Pagina «Backup» della piattaforma (Fase 2, pezzo 8, Task 7), dal router
//! della UI con MongoDB:
//! - la pagina e le server function sono solo degli amministratori di
//!   piattaforma;
//! - «Esegui ora» crea un file; le impostazioni si validano come la REST;
//! - il ripristino chiede lo slug digitato uguale a quello scelto;
//! - la chiave di recupero esce solo dalla server function dopo la conferma
//!   (audit `backup.key.view`), mai nell'HTML; «Ho salvato la chiave» toglie
//!   l'avviso;
//! - il download è la rotta interna del pannello
//!   (`panel_files::platform_router`, spec 8b §12) con la sessione del
//!   pannello, anche senza `ClientAddr`, con gli errori in testo semplice;
//! - gli errori sono i testi condivisi (`yggdrasil_ui::backup`).

use crate::common;

use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use age::secrecy::ExposeSecret;
use axum::http::{StatusCode, header};
use axum::response::IntoResponse;
use axum_extra::extract::cookie::{Cookie, SignedCookieJar};
use mongodb::bson::{Document, doc};
use tower::ServiceExt;
use yggdrasil_acl::{GrantEntry, Level, Module, Role, assign_roles};
use yggdrasil_auth::session::{TENANT_SESSIONS_COLLECTION, create_session};
use yggdrasil_db::{MongoContext, TenantSlug, provision_tenant};
use yggdrasil_server::auth::SESSION_COOKIE_NAME;
use yggdrasil_server::backup::manifest::BackupKind;
use yggdrasil_server::backup::ops::{BackupCtx, BackupLock, BackupShared, run_backup};
use yggdrasil_server::platform_auth::PLATFORM_SESSION_COOKIE_NAME;
use yggdrasil_server::services::platform_audit::{self, PlatformAuditEntry};
use yggdrasil_server::{AppState, ClientAddr, ui};
use yggdrasil_telephony::extension::create_extension;
use yggdrasil_ui::backup::{
    BUSY, DISABLED_NOTICE, INVALID_KEEP, INVALID_TIME, KEY_NOT_SAVED, SLUG_MISMATCH,
    TENANT_NOT_IN_BACKUP,
};

const OWN_IP: &str = "198.51.100.7";
const PAGE: &str = "/platform/admin/backup";

const TENANT_SETS: [&yggdrasil_db::MigrationSet; 3] = [
    &yggdrasil_acl::SEED_MIGRATIONS,
    &yggdrasil_telephony::TELEPHONY_MIGRATIONS,
    &yggdrasil_auth::user::USER_MIGRATIONS,
];

struct Fixture {
    _mongo: common::TestMongo,
    _tmp: tempfile::TempDir,
    state: AppState,
    router: axum::Router,
    platform: String,
    dir: PathBuf,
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

fn signed_cookie(state: &AppState, name: &str, value: String) -> String {
    let response = SignedCookieJar::new(state.key.clone())
        .add(Cookie::new(name.to_string(), value))
        .into_response();
    response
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
    create_extension(&db, "100", "Mario Rossi", slug)
        .await
        .unwrap();
    let sounds = data_dir.join("sounds").join(slug);
    std::fs::create_dir_all(&sounds).unwrap();
    std::fs::write(sounds.join("benvenuto.wav"), format!("audio di {slug}")).unwrap();
}

async fn fixture() -> Fixture {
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
    control
        .collection::<Document>("platform_config")
        .insert_one(asterisk_document(&data_dir, &config_dir))
        .await
        .unwrap();
    let backup = BackupShared::with_ctx(
        BackupCtx::from_platform(mongo.clone(), dir.clone())
            .await
            .unwrap(),
    );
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
    let platform = signed_cookie(&state, PLATFORM_SESSION_COOKIE_NAME, session.token);
    // Pannello e rotte interne di piattaforma insieme, come in `app.rs`; il
    // client è `x-test-ip`.
    let router = ui::router(state.clone())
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
        platform,
        dir,
    }
}

/// Cookie di un utente del tenant con tutte le grant di scrittura.
async fn tenant_user(state: &AppState, slug: &str) -> String {
    let tenant = TenantSlug::parse(slug).unwrap();
    let db = state.mongo.tenant(&tenant);
    db.collection::<Role>("roles")
        .insert_one(Role {
            slug: "tutto".to_string(),
            name: "tutto".to_string(),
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
    let user = yggdrasil_auth::user::create_user(&db, "mario", "mario", None, "password123")
        .await
        .unwrap();
    assign_roles(&state.mongo, &tenant, &user.user_id, vec!["tutto".into()])
        .await
        .unwrap();
    let session = create_session(
        &db,
        TENANT_SESSIONS_COLLECTION,
        &user.user_id,
        std::time::Duration::from_secs(3600),
    )
    .await
    .unwrap();
    signed_cookie(state, SESSION_COOKIE_NAME, session.token)
}

struct Reply {
    status: StatusCode,
    body: Vec<u8>,
}

impl Reply {
    fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }

    fn json(&self) -> serde_json::Value {
        serde_json::from_slice(&self.body)
            .unwrap_or_else(|error| panic!("{error}: {}", self.text()))
    }

    /// Campo e messaggio di un errore di server function.
    fn error(&self) -> (Option<String>, String) {
        let value = self.json();
        (
            value["field"].as_str().map(str::to_string),
            value["message"].as_str().unwrap_or_default().to_string(),
        )
    }
}

async fn send(fx: &Fixture, request: axum::http::Request<axum::body::Body>) -> Reply {
    let response = fx.router.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap()
        .to_vec();
    Reply { status, body }
}

async fn get(fx: &Fixture, uri: &str, cookie: &str) -> Reply {
    send(
        fx,
        axum::http::Request::builder()
            .uri(uri)
            .header(header::COOKIE, cookie)
            .header(header::HOST, "pbx.example.it")
            .header("x-test-ip", OWN_IP)
            .body(axum::body::Body::empty())
            .unwrap(),
    )
    .await
}

async fn call_as(fx: &Fixture, function: &str, body: &str, cookie: &str) -> Reply {
    send(
        fx,
        axum::http::Request::builder()
            .method("POST")
            .uri(format!("/api/{function}"))
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
            .header(header::COOKIE, cookie)
            .header(header::HOST, "pbx.example.it")
            .header("x-test-ip", OWN_IP)
            .body(axum::body::Body::from(body.to_string()))
            .unwrap(),
    )
    .await
}

async fn call(fx: &Fixture, function: &str, body: &str) -> Reply {
    call_as(fx, function, body, &fx.platform).await
}

async fn audit(fx: &Fixture) -> Vec<PlatformAuditEntry> {
    platform_audit::list(&fx.state.mongo.control())
        .await
        .unwrap()
}

fn actions(entries: &[PlatformAuditEntry]) -> Vec<String> {
    entries.iter().map(|entry| entry.action.clone()).collect()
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

async fn extension_name(fx: &Fixture, number: &str) -> Option<String> {
    tenant_db(&fx.state.mongo, "acme")
        .collection::<Document>("extensions")
        .find_one(doc! { "_id": number })
        .await
        .unwrap()
        .and_then(|d| d.get_str("display_name").ok().map(str::to_string))
}

const FUNCTIONS: [(&str, &str); 7] = [
    ("platform_backup_status", ""),
    (
        "platform_backup_settings_save",
        "pianificato=true&ora=02%3A30&conserva=7&includi_segreterie=true",
    ),
    ("platform_backup_run", ""),
    (
        "platform_backup_delete",
        "nome=yggdrasil-20200101-000000-manuale.yggbak",
    ),
    (
        "platform_backup_restore",
        "nome=yggdrasil-20200101-000000-manuale.yggbak&tenant=acme&conferma=acme",
    ),
    ("platform_backup_key_saved", "salvata=true"),
    ("platform_backup_reveal_key", "conferma=mostra"),
];

// ---------------------------------------------------------------- pagina ----

#[tokio::test]
async fn page_is_only_for_platform_admins() {
    let fx = fixture().await;
    let name = backup_now(&fx).await;
    let reply = get(&fx, PAGE, &fx.platform).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text());
    let html = reply.text();
    for expected in [
        ">Backup</h1>",
        ">Stato<",
        ">Pianificazione<",
        "Esegui ora",
        "Mostra chiave di recupero",
        "Ripristina un tenant",
        "Cancella",
        "Scarica",
        KEY_NOT_SAVED,
        name.as_str(),
        "href=\"/platform/admin/backup\"",
    ] {
        assert!(html.contains(expected), "{expected}: {html}");
    }
    // Il ripristino avvisa che le chiamate possono cadere.
    assert!(html.contains("chiamate in corso del tenant"), "{html}");
    // La chiave non è mai nella pagina.
    assert!(!html.contains("AGE-SECRET-KEY"), "{html}");

    // Nessuna sessione o una sessione di tenant: niente pagina, niente dati.
    let anonymous = get(&fx, PAGE, "").await;
    assert_ne!(anonymous.status, StatusCode::OK);
    let tenant = tenant_user(&fx.state, "acme").await;
    let reply = get(&fx, PAGE, &tenant).await;
    assert_ne!(reply.status, StatusCode::OK, "{}", reply.text());
    assert!(!reply.text().contains(&name));
    for (function, body) in FUNCTIONS {
        let reply = call_as(&fx, function, body, &tenant).await;
        assert!(
            reply.status == StatusCode::UNAUTHORIZED || reply.status == StatusCode::FORBIDDEN,
            "{function}: {} {}",
            reply.status,
            reply.text()
        );
        assert!(!reply.text().contains("AGE-SECRET-KEY"));
    }
    assert!(audit(&fx).await.is_empty());
}

#[tokio::test]
async fn status_function_lists_the_files() {
    let fx = fixture().await;
    let name = backup_now(&fx).await;
    let reply = call(&fx, "platform_backup_status", "").await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text());
    let status = reply.json();
    assert_eq!(status["impostazioni"]["ora"], "02:30");
    assert_eq!(status["chiave_salvata"], false);
    assert_eq!(status["file"][0]["nome"], name.as_str());
    assert_eq!(status["file"][0]["tipo"], "manuale");
    assert_eq!(status["file"][0]["tenants"][0], "acme");
    assert!(status["file"][0]["creato_unix"].is_i64());
}

// ------------------------------------------------------------- esecuzione ----

#[tokio::test]
async fn run_now_creates_a_file_and_busy_has_its_text() {
    let fx = fixture().await;
    let reply = call(&fx, "platform_backup_run", "").await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text());
    let name: String = reply.json().as_str().unwrap().to_string();
    assert!(name.ends_with("-manuale.yggbak"), "{name}");
    wait_for_file(&fx.dir, &name).await;
    assert_eq!(actions(&audit(&fx).await), ["backup.run"]);

    // Con il lucchetto preso: 409 con il testo condiviso.
    let lock = BackupLock::try_acquire(&fx.dir).unwrap();
    let reply = call(&fx, "platform_backup_run", "").await;
    assert_eq!(reply.status, StatusCode::CONFLICT, "{}", reply.text());
    assert_eq!(reply.error(), (None, BUSY.to_string()));
    drop(lock);
}

// ------------------------------------------------------------ impostazioni ----

#[tokio::test]
async fn settings_are_validated_like_the_rest() {
    let fx = fixture().await;
    for (body, field, message) in [
        (
            "pianificato=true&ora=24%3A00&conserva=7&includi_segreterie=true",
            "ora",
            INVALID_TIME,
        ),
        (
            "pianificato=true&ora=2%3A30&conserva=7&includi_segreterie=true",
            "ora",
            INVALID_TIME,
        ),
        (
            "pianificato=true&ora=02%3A30&conserva=0&includi_segreterie=true",
            "conserva",
            INVALID_KEEP,
        ),
        (
            "pianificato=true&ora=02%3A30&conserva=91&includi_segreterie=true",
            "conserva",
            INVALID_KEEP,
        ),
    ] {
        let reply = call(&fx, "platform_backup_settings_save", body).await;
        assert!(reply.status.is_client_error(), "{body}: {}", reply.text());
        assert_eq!(
            reply.error(),
            (Some(field.to_string()), message.to_string()),
            "{body}"
        );
    }
    assert!(audit(&fx).await.is_empty());

    let reply = call(
        &fx,
        "platform_backup_settings_save",
        "pianificato=false&ora=03%3A15&conserva=12&includi_segreterie=false",
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text());
    let status = call(&fx, "platform_backup_status", "").await.json();
    assert_eq!(
        status["impostazioni"],
        serde_json::json!({
            "pianificato": false,
            "ora": "03:15",
            "conserva": 12,
            "includi_segreterie": false,
        })
    );
    assert_eq!(status["prossimo_unix"], serde_json::Value::Null);
    assert_eq!(actions(&audit(&fx).await), ["backup.settings"]);
}

// ------------------------------------------------------------- ripristino ----

#[tokio::test]
async fn restore_needs_the_typed_slug() {
    let fx = fixture().await;
    let name = backup_now(&fx).await;
    tenant_db(&fx.state.mongo, "acme")
        .collection::<Document>("extensions")
        .update_one(
            doc! { "_id": "100" },
            doc! { "$set": { "display_name": "Cambiato" } },
        )
        .await
        .unwrap();

    // Slug digitato diverso: rifiutato prima di toccare qualunque cosa.
    for typed in ["", "acm", "ACME"] {
        let reply = call(
            &fx,
            "platform_backup_restore",
            &format!("nome={name}&tenant=acme&conferma={typed}"),
        )
        .await;
        assert!(reply.status.is_client_error(), "{typed}: {}", reply.text());
        assert_eq!(
            reply.error(),
            (Some("conferma".to_string()), SLUG_MISMATCH.to_string())
        );
    }
    // Tenant che non è nel backup: il testo condiviso.
    let reply = call(
        &fx,
        "platform_backup_restore",
        &format!("nome={name}&tenant=beta&conferma=beta"),
    )
    .await;
    assert_eq!(
        reply.error(),
        (Some("tenant".to_string()), TENANT_NOT_IN_BACKUP.to_string())
    );
    assert_eq!(
        extension_name(&fx, "100").await.as_deref(),
        Some("Cambiato")
    );
    assert!(audit(&fx).await.is_empty());
    // Nessun backup di sicurezza: il ripristino non è partito.
    assert!(!std::fs::read_dir(&fx.dir).unwrap().any(|entry| {
        entry
            .unwrap()
            .file_name()
            .to_string_lossy()
            .contains("prima_del_ripristino")
    }));

    let reply = call(
        &fx,
        "platform_backup_restore",
        &format!("nome={name}&tenant=acme&conferma=acme"),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text());
    let done = reply.json();
    assert_eq!(done["tenant"], "acme");
    assert_eq!(done["nome"], name.as_str());
    assert!(
        done["backup_di_sicurezza"]
            .as_str()
            .unwrap()
            .ends_with("-prima_del_ripristino.yggbak")
    );
    assert_eq!(
        extension_name(&fx, "100").await.as_deref(),
        Some("Mario Rossi")
    );
    assert_eq!(actions(&audit(&fx).await), ["backup.restore.tenant"]);
}

// --------------------------------------------------------------- chiave ----

#[tokio::test]
async fn the_key_comes_out_only_after_the_confirmation() {
    let fx = fixture().await;
    let ctx = fx.state.backup.ctx(&fx.state.mongo).await.unwrap();
    let secret = ctx.keys.primary_secret().expose_secret().to_string();

    // Senza conferma: niente chiave, niente audit.
    for body in ["", "conferma=", "conferma=si"] {
        let reply = call(&fx, "platform_backup_reveal_key", body).await;
        // Senza il campo è un errore degli argomenti (messaggio generico).
        assert_ne!(reply.status, StatusCode::OK, "{body}: {}", reply.text());
        assert!(reply.json()["chiave"].is_null(), "{body}: {}", reply.text());
        assert!(!reply.text().contains(&secret));
    }
    assert!(audit(&fx).await.is_empty());

    let reply = call(&fx, "platform_backup_reveal_key", "conferma=mostra").await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text());
    assert_eq!(reply.json()["chiave"], secret.as_str());
    let entries = audit(&fx).await;
    assert_eq!(actions(&entries), ["backup.key.view"]);
    assert_eq!(entries[0].ip.as_deref(), Some(OWN_IP));
}

#[tokio::test]
async fn key_saved_removes_the_warning() {
    let fx = fixture().await;
    // Con un backup nella cartella i backup interni non sono «disattivati»:
    // compare l'avviso sulla chiave.
    backup_now(&fx).await;
    assert!(
        get(&fx, PAGE, &fx.platform)
            .await
            .text()
            .contains(KEY_NOT_SAVED)
    );
    let reply = call(&fx, "platform_backup_key_saved", "salvata=true").await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text());
    let html = get(&fx, PAGE, &fx.platform).await.text();
    assert!(!html.contains(KEY_NOT_SAVED), "{html}");
    assert_eq!(actions(&audit(&fx).await), ["backup.settings"]);
}

// ------------------------------------------------- download e cancellazione ----

#[tokio::test]
async fn download_uses_the_panel_route_with_the_panel_session() {
    let fx = fixture().await;
    let name = backup_now(&fx).await;
    let href = format!("/platform/backup/file/{name}");
    let html = get(&fx, PAGE, &fx.platform).await.text();
    assert!(html.contains(&format!("href=\"{href}\"")), "{html}");
    let reply = get(&fx, &href, &fx.platform).await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(reply.body, std::fs::read(fx.dir.join(&name)).unwrap());
    assert_eq!(actions(&audit(&fx).await), ["backup.download"]);
    assert_eq!(audit(&fx).await[0].ip.as_deref(), Some(OWN_IP));
    // Senza sessione, niente file.
    let reply = get(&fx, &href, "").await;
    assert_eq!(reply.status, StatusCode::UNAUTHORIZED);
}

/// La rotta del pannello è un `GET`: passa anche senza `ClientAddr`, con
/// l'audit senza IP.
#[tokio::test]
async fn panel_download_without_client_addr_audits_without_ip() {
    let fx = fixture().await;
    let name = backup_now(&fx).await;
    let reply = send(
        &fx,
        axum::http::Request::builder()
            .uri(format!("/platform/backup/file/{name}"))
            .header(header::COOKIE, &fx.platform)
            .body(axum::body::Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text());
    assert_eq!(reply.body, std::fs::read(fx.dir.join(&name)).unwrap());
    let entries = audit(&fx).await;
    assert_eq!(actions(&entries), ["backup.download"]);
    assert_eq!(entries[0].ip, None);
}

/// Gli errori della rotta del pannello restano quelli di prima, in testo
/// semplice (il browser apre il link): nome non valido 400, file assente
/// 404; nessuna voce d'audit.
#[tokio::test]
async fn panel_download_errors_are_plain_text() {
    let fx = fixture().await;
    for (uri, status) in [
        ("/platform/backup/file/..", StatusCode::BAD_REQUEST),
        (
            "/platform/backup/file/chiavi.age-identity",
            StatusCode::BAD_REQUEST,
        ),
        (
            "/platform/backup/file/yggdrasil-20200101-000000-manuale.yggbak",
            StatusCode::NOT_FOUND,
        ),
    ] {
        let response = fx
            .router
            .clone()
            .oneshot(
                axum::http::Request::builder()
                    .uri(uri)
                    .header(header::COOKIE, &fx.platform)
                    .header("x-test-ip", OWN_IP)
                    .body(axum::body::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), status, "{uri}");
        let kind = response
            .headers()
            .get(header::CONTENT_TYPE)
            .map(|value| value.to_str().unwrap().to_string())
            .unwrap_or_default();
        assert!(!kind.contains("json"), "{uri}: {kind}");
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let text = String::from_utf8_lossy(&body);
        assert!(
            serde_json::from_str::<serde_json::Value>(&text).is_err(),
            "{uri}: {text}"
        );
    }
    assert!(audit(&fx).await.is_empty());
}

#[tokio::test]
async fn delete_removes_the_file() {
    let fx = fixture().await;
    let name = backup_now(&fx).await;
    let reply = call(&fx, "platform_backup_delete", &format!("nome={name}")).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text());
    assert!(!fx.dir.join(&name).exists());
    assert_eq!(actions(&audit(&fx).await), ["backup.delete"]);
}

#[tokio::test]
async fn disabled_backups_show_their_notice_instead_of_the_key_warning() {
    let fx = fixture().await;
    // Predefinito: pianificati spenti; nessun backup nella cartella.
    let html = get(&fx, PAGE, &fx.platform).await.text();
    assert!(html.contains(DISABLED_NOTICE), "{html}");
    assert!(!html.contains(KEY_NOT_SAVED), "{html}");
    let status = call(&fx, "platform_backup_status", "").await.json();
    assert_eq!(status["disabled"], true);
    assert_eq!(status["impostazioni"]["pianificato"], false);

    // Con i pianificati accesi l'avviso sulla chiave torna.
    let reply = call(
        &fx,
        "platform_backup_settings_save",
        "pianificato=true&ora=02%3A30&conserva=7&includi_segreterie=true",
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text());
    let html = get(&fx, PAGE, &fx.platform).await.text();
    assert!(!html.contains(DISABLED_NOTICE), "{html}");
    assert!(html.contains(KEY_NOT_SAVED), "{html}");
}
