//! Pagina di piattaforma «Firmware» (`/platform/admin/firmware`, Fase 3,
//! pezzo 3), dal router della UI con MongoDB:
//! - solo l'amministratore di piattaforma, mai un utente del tenant;
//! - libreria con dimensione, SHA-256 abbreviato, «File mancante» e chi usa
//!   ogni voce; occupazione della libreria;
//! - predefiniti per modello dalla pagina;
//! - modifica dei modelli e della nota; cancellazione rifiutata (409) con i
//!   riferimenti mostrati, poi riuscita;
//! - il caricamento dalla pagina va alla rotta REST `POST /platform/firmware`
//!   (stessi controlli e stessi errori della REST).

use crate::common;

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use axum::response::IntoResponse;
use axum_extra::extract::cookie::{Cookie, SignedCookieJar};
use sha2::{Digest, Sha256};
use std::net::IpAddr;
use tower::ServiceExt;
use yggdrasil_acl::{GrantEntry, Level, Module, Role, assign_roles};
use yggdrasil_auth::session::{
    PLATFORM_SESSIONS_COLLECTION, TENANT_SESSIONS_COLLECTION, create_session,
};
use yggdrasil_db::{TenantDocument, TenantSlug, TenantStatus, apply_pending};
use yggdrasil_server::auth::SESSION_COOKIE_NAME;
use yggdrasil_server::platform_auth::PLATFORM_SESSION_COOKIE_NAME;
use yggdrasil_server::{AppState, ClientAddr, ui};
use yggdrasil_telephony::provisioning::{self as prov, FIRMWARE_MIGRATIONS};
use yggdrasil_ui::phones as texts;

const OWN_IP: &str = "203.0.113.9";
const PAGE: &str = "/platform/admin/firmware";

struct Fixture {
    _mongo: common::TestMongo,
    _tmp: tempfile::TempDir,
    dir: std::path::PathBuf,
    state: AppState,
    platform: String,
}

async fn fixture() -> Fixture {
    let mongo = common::start().await;
    let ctx = yggdrasil_db::MongoContext::connect(&mongo.uri)
        .await
        .unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("firmware");
    let state = AppState {
        contacts_lookup: Default::default(),
        mongo: std::sync::Arc::new(ctx),
        key: common::test_cookie_key(),
        shutdown: tokio_util::sync::CancellationToken::new(),
        asterisk_reload: std::sync::Arc::new(tokio::sync::Notify::new()),
        asterisk_status: yggdrasil_asterisk_supervisor::status_channel().1,
        active_calls: tokio::sync::watch::channel(yggdrasil_ari::ActiveCalls::Unavailable).1,
        ari: None,
        hotdesk: Default::default(),
        services: Default::default(),
        security: Default::default(),
        backup: Default::default(),
        asterisk_config_dir: tmp.path().to_path_buf(),
        asterisk_data_dir: tmp.path().to_path_buf(),
        asterisk_control: yggdrasil_asterisk_supervisor::control_channel().0,
        tftp: Default::default(),
        sip_tls: Default::default(),
        provisioning: yggdrasil_server::provisioning::ProvisioningShared {
            firmware_dir: dir.clone(),
            free_space_override: Some(u64::MAX / 4),
            ..Default::default()
        },
    };
    apply_pending(&state.mongo.control(), &FIRMWARE_MIGRATIONS)
        .await
        .unwrap();
    state
        .mongo
        .control()
        .collection::<TenantDocument>("tenants")
        .insert_one(TenantDocument {
            slug: "acme".to_string(),
            display_name: "acme".to_string(),
            status: TenantStatus::Active,
            created_at: mongodb::bson::DateTime::now(),
        })
        .await
        .unwrap();
    let db = state.mongo.tenant(&TenantSlug::parse("acme").unwrap());
    apply_pending(&db, &yggdrasil_telephony::TELEPHONY_MIGRATIONS)
        .await
        .unwrap();
    let platform = platform_cookie(&state).await;
    Fixture {
        _mongo: mongo,
        _tmp: tmp,
        dir,
        state,
        platform,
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

async fn platform_cookie(state: &AppState) -> String {
    let admin = yggdrasil_auth::platform_admin::create_platform_admin(
        &state.mongo.control(),
        "Amministratore",
        "root",
        None,
        "password123",
    )
    .await
    .unwrap();
    let session = create_session(
        &state.mongo.control(),
        PLATFORM_SESSIONS_COLLECTION,
        &admin.admin_id,
        std::time::Duration::from_secs(3600),
    )
    .await
    .unwrap();
    signed_cookie(state, PLATFORM_SESSION_COOKIE_NAME, session.token)
}

/// Un amministratore dei telefoni di `acme`.
async fn tenant_cookie(state: &AppState) -> String {
    let slug = TenantSlug::parse("acme").unwrap();
    let db = state.mongo.tenant(&slug);
    db.collection::<Role>("roles")
        .insert_one(Role {
            slug: "telefoni".to_string(),
            name: "telefoni".to_string(),
            description: None,
            priority: 10,
            is_system: false,
            grants: vec![GrantEntry {
                module: Module::Phones,
                level: Level::Scrittura,
            }],
        })
        .await
        .unwrap();
    let user = yggdrasil_auth::user::create_user(&db, "mario", "mario", None, "password123")
        .await
        .unwrap();
    assign_roles(&state.mongo, &slug, &user.user_id, vec!["telefoni".into()])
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
    location: Option<String>,
    body: String,
}

impl Reply {
    fn ok(&self) -> bool {
        self.status.is_success() || self.status.is_redirection()
    }

    fn json(&self) -> serde_json::Value {
        serde_json::from_str(&self.body)
            .unwrap_or_else(|error| panic!("{error}: {} {}", self.status, self.body))
    }
}

fn with_client(router: axum::Router) -> axum::Router {
    router.layer(axum::middleware::from_fn(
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

async fn send(router: axum::Router, request: Request<Body>) -> Reply {
    let response = router.oneshot(request).await.unwrap();
    let status = response.status();
    let location = response
        .headers()
        .get(header::LOCATION)
        .and_then(|value| value.to_str().ok())
        .map(str::to_string);
    let bytes = axum::body::to_bytes(response.into_body(), 16 * 1024 * 1024)
        .await
        .unwrap();
    Reply {
        status,
        location,
        body: String::from_utf8(bytes.to_vec()).unwrap(),
    }
}

async fn page(fx: &Fixture, uri: &str, cookie: &str) -> Reply {
    send(
        with_client(ui::router(fx.state.clone())),
        Request::builder()
            .uri(uri)
            .header(header::COOKIE, cookie)
            .header(header::HOST, "pbx.example.it")
            .header(header::ACCEPT, "text/html")
            .header("x-test-ip", OWN_IP)
            .body(Body::empty())
            .unwrap(),
    )
    .await
}

async fn call_as(fx: &Fixture, function: &str, body: &str, cookie: &str) -> Reply {
    send(
        with_client(ui::router(fx.state.clone())),
        Request::builder()
            .method("POST")
            .uri(format!("/api/{function}"))
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
            .header(header::COOKIE, cookie)
            .header(header::HOST, "pbx.example.it")
            .header("x-test-ip", OWN_IP)
            .body(Body::from(body.to_string()))
            .unwrap(),
    )
    .await
}

/// Il caricamento come lo fa la pagina: il file come corpo della rotta
/// REST, i dati nella query.
async fn upload(fx: &Fixture, query: &str, data: &[u8]) -> Reply {
    send(
        with_client(yggdrasil_server::panel_files::platform_router(
            fx.state.clone(),
        )),
        Request::builder()
            .method("POST")
            .uri(format!("/platform/firmware?{query}"))
            .header(header::COOKIE, &fx.platform)
            .header(header::HOST, "pbx.example.it")
            .header(header::CONTENT_TYPE, "application/octet-stream")
            .header(header::CONTENT_LENGTH, data.len())
            .header("x-test-ip", OWN_IP)
            .body(Body::from(data.to_vec()))
            .unwrap(),
    )
    .await
}

fn sha256_hex(data: &[u8]) -> String {
    Sha256::digest(data)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

#[tokio::test]
async fn page_is_only_for_the_platform_admin() {
    let fx = fixture().await;
    let reply = page(&fx, PAGE, &fx.platform).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    for expected in [
        format!(">{}</h1>", texts::FIRMWARE_PAGE_TITLE),
        texts::UPLOAD_TITLE.to_string(),
        texts::LIBRARY_EMPTY.to_string(),
        texts::DEFAULTS_TITLE.to_string(),
        texts::USAGE_LABEL.to_string(),
        "data-upload-url=\"/platform/firmware\"".to_string(),
        "href=\"/platform/admin/firmware\"".to_string(),
        "data-name=\"FirmwareUpload\"".to_string(),
    ] {
        assert!(reply.body.contains(&expected), "{expected}: {}", reply.body);
    }
    // Fanvil non riceve firmware: non è fra i produttori del caricamento.
    assert!(
        reply.body.contains(texts::NO_FIRMWARE_VENDOR),
        "{}",
        reply.body
    );

    let tenant = tenant_cookie(&fx.state).await;
    let reply = page(&fx, PAGE, &tenant).await;
    assert_ne!(reply.status, StatusCode::OK, "{}", reply.body);
    assert!(!reply.body.contains(texts::UPLOAD_TITLE), "{}", reply.body);
    for (function, body) in [
        ("platform_firmware", ""),
        ("platform_firmware_delete", "short_id=0123456789abcdef"),
        (
            "platform_firmware_update",
            "short_id=0123456789abcdef&models=T54W&note=",
        ),
        (
            "platform_firmware_default",
            "vendor=yealink&model=T54W&version=",
        ),
    ] {
        let reply = call_as(&fx, function, body, &tenant).await;
        assert!(!reply.ok(), "{function}: {} {}", reply.status, reply.body);
    }
}

#[tokio::test]
async fn library_defaults_and_delete_in_use() {
    let fx = fixture().await;
    let one = vec![1u8; 3 * 1024];
    let two = vec![2u8; 2048];
    let reply = upload(
        &fx,
        "vendor=yealink&version=1.0&models=T54W&file_name=T54W-1.0.rom",
        &one,
    )
    .await;
    assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.body);
    let short_one = reply.json()["short_id"].as_str().unwrap().to_string();
    let reply = upload(
        &fx,
        &format!(
            "vendor=yealink&version=2.0&models=T57W&file_name=T57W.rom&sha256={}",
            sha256_hex(&two)
        ),
        &two,
    )
    .await;
    assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.body);
    let short_two = reply.json()["short_id"].as_str().unwrap().to_string();
    // Lo stesso errore della REST per uno SHA-256 sbagliato.
    let reply = upload(
        &fx,
        &format!(
            "vendor=yealink&version=3.0&models=T54W&file_name=x.rom&sha256={}",
            "0".repeat(64)
        ),
        &[3u8; 10],
    )
    .await;
    assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(texts::upload_error(422), texts::UPLOAD_INVALID);
    // Il file della seconda voce sparisce dal disco.
    std::fs::remove_file(fx.dir.join(format!("{}.bin", sha256_hex(&two)))).unwrap();

    let reply = page(&fx, PAGE, &fx.platform).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    for expected in [
        "data-name=\"FirmwareLibrary\"".to_string(),
        "1.0".to_string(),
        "2.0".to_string(),
        texts::firmware_size_label(3 * 1024),
        texts::FILE_MISSING_BADGE.to_string(),
        short_one.clone(),
        texts::library_usage_label(5 * 1024, 8 * 1024 * 1024 * 1024),
    ] {
        assert!(reply.body.contains(&expected), "{expected}: {}", reply.body);
    }
    assert!(!reply.body.contains(texts::LIBRARY_EMPTY), "{}", reply.body);

    // Predefinito per modello dalla pagina.
    let reply = call_as(
        &fx,
        "platform_firmware_default",
        "vendor=yealink&model=T54W&version=1.0",
        &fx.platform,
    )
    .await;
    assert!(reply.ok(), "{} {}", reply.status, reply.body);
    assert_eq!(
        reply.location.as_deref(),
        Some("/platform/admin/firmware?esito=predefinito_salvato")
    );
    let defaults = prov::firmware_store::get_defaults(&fx.state.mongo.control())
        .await
        .unwrap();
    assert_eq!(
        defaults.defaults.get("yealink/T54W").map(String::as_str),
        Some("1.0")
    );
    // Una versione che il modello non ha.
    let reply = call_as(
        &fx,
        "platform_firmware_default",
        "vendor=yealink&model=T54W&version=2.0",
        &fx.platform,
    )
    .await;
    let error = reply.json();
    assert_eq!(error["field"], "version", "{}", reply.body);
    assert_eq!(error["message"], texts::DEFAULT_VERSION_MISSING);
    let reply = page(&fx, PAGE, &fx.platform).await;
    assert!(
        reply
            .body
            .contains(&texts::firmware_reference_text(None, "yealink/T54W")),
        "{}",
        reply.body
    );

    // Modifica dei modelli e della nota.
    let reply = call_as(
        &fx,
        "platform_firmware_update",
        &format!("short_id={short_one}&models=T54W%2CT57W&note=prova+di+nota"),
        &fx.platform,
    )
    .await;
    assert!(reply.ok(), "{} {}", reply.status, reply.body);
    assert_eq!(
        reply.location.as_deref(),
        Some("/platform/admin/firmware?esito=firmware_aggiornato")
    );
    let reply = page(&fx, PAGE, &fx.platform).await;
    assert!(reply.body.contains("prova di nota"), "{}", reply.body);
    // Togliere il modello che il predefinito usa: 409 con i riferimenti.
    let reply = call_as(
        &fx,
        "platform_firmware_update",
        &format!("short_id={short_one}&models=T57W&note="),
        &fx.platform,
    )
    .await;
    assert!(reply.ok(), "{} {}", reply.status, reply.body);
    assert_eq!(
        reply.json(),
        serde_json::json!(["piattaforma yealink/T54W"])
    );

    // Cancellazione rifiutata: i riferimenti tornano alla pagina.
    let reply = call_as(
        &fx,
        "platform_firmware_delete",
        &format!("short_id={short_one}"),
        &fx.platform,
    )
    .await;
    assert!(reply.ok(), "{} {}", reply.status, reply.body);
    assert_eq!(reply.location, None);
    assert_eq!(
        reply.json(),
        serde_json::json!(["piattaforma yealink/T54W"])
    );
    assert_eq!(
        prov::firmware_store::list_firmware(&fx.state.mongo.control())
            .await
            .unwrap()
            .len(),
        2
    );
    // Cancellazione riuscita.
    let reply = call_as(
        &fx,
        "platform_firmware_delete",
        &format!("short_id={short_two}"),
        &fx.platform,
    )
    .await;
    assert!(reply.ok(), "{} {}", reply.status, reply.body);
    assert_eq!(
        reply.location.as_deref(),
        Some("/platform/admin/firmware?esito=firmware_eliminato")
    );
    let reply = call_as(
        &fx,
        "platform_firmware_delete",
        &format!("short_id={short_two}"),
        &fx.platform,
    )
    .await;
    assert_eq!(reply.json()["message"], texts::FIRMWARE_ENTRY_MISSING);
    let reply = page(
        &fx,
        "/platform/admin/firmware?esito=firmware_eliminato",
        &fx.platform,
    )
    .await;
    assert!(
        reply.body.contains(texts::FIRMWARE_DELETED),
        "{}",
        reply.body
    );
    assert!(!reply.body.contains("T57W.rom"), "{}", reply.body);
}
