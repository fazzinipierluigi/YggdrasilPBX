//! Libreria dei firmware della piattaforma (spec §9.1, §9.2, §11.2, §15):
//! caricamento in streaming, limiti e pulizia dei parziali, riferimenti,
//! predefiniti, audit e accesso solo dell'amministratore di piattaforma.

use crate::common;

use axum::Router;
use axum::body::{Body, Bytes, to_bytes};
use axum::http::{Method, Request, StatusCode, header};
use futures::SinkExt;
use mongodb::Database;
use mongodb::bson::{DateTime, Document, doc};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::net::IpAddr;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use tower::ServiceExt;
use yggdrasil_db::{TenantSlug, apply_pending};
use yggdrasil_server::platform_auth::PLATFORM_SESSION_COOKIE_NAME;
use yggdrasil_server::provisioning::FirmwareLimits;
use yggdrasil_server::provisioning::firmware_files::clean_partial;
use yggdrasil_server::services::platform_audit;
use yggdrasil_server::{AppState, ClientAddr};
use yggdrasil_telephony::provisioning::file_templates::set_firmware_choice;
use yggdrasil_telephony::provisioning::{
    FIRMWARE_COLLECTION, FIRMWARE_MIGRATIONS, FirmwareChoice, Vendor, find_model,
};

const OWN_IP: &str = "198.51.100.7";
const MIB: u64 = 1024 * 1024;

struct Fx {
    _mongo: common::TestMongo,
    state: AppState,
    acme: Database,
    dir: PathBuf,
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

/// Limiti piccoli: 4 MiB per file, 16 MiB di libreria, 1 MiB libero.
fn small_limits() -> FirmwareLimits {
    FirmwareLimits {
        max_file: 4 * MIB,
        max_library: 16 * MIB,
        min_free: MIB,
        max_downloads: 2,
    }
}

async fn fixture() -> Fx {
    let mongo = common::start().await;
    let tmp = tempfile::tempdir().unwrap();
    // La cartella dei firmware non esiste: la crea il primo caricamento.
    let dir = tmp.path().join("firmware");
    let provisioning = yggdrasil_server::provisioning::ProvisioningShared {
        firmware_dir: dir.clone(),
        firmware_limits: small_limits(),
        free_space_override: None,
        ..Default::default()
    };
    let state = AppState {
        contacts_lookup: Default::default(),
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
        provisioning,
        asterisk_config_dir: tmp.path().to_path_buf(),
        asterisk_data_dir: tmp.path().to_path_buf(),
        asterisk_control: yggdrasil_asterisk_supervisor::control_channel().0,
        tftp: Default::default(),
    };
    apply_pending(&state.mongo.control(), &FIRMWARE_MIGRATIONS)
        .await
        .unwrap();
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
    let acme = state.mongo.tenant(&TenantSlug::parse("acme").unwrap());
    Fx {
        _mongo: mongo,
        state,
        acme,
        dir,
        _tmp: tmp,
    }
}

/// Router con lo stato attuale di `fx` (i test cambiano i limiti) e il
/// client in `x-test-ip`, come lo metterebbe lo strato di `ClientAddr`.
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

async fn platform_cookie(fx: &Fx) -> (String, String) {
    let control = fx.state.mongo.control();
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
    (
        cookie_header(&fx.state, PLATFORM_SESSION_COOKIE_NAME, session.token),
        admin.admin_id,
    )
}

async fn tenant_cookie(fx: &Fx) -> String {
    let session = yggdrasil_auth::session::create_session(
        &fx.acme,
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

async fn send(fx: &Fx, request: Request<Body>) -> Reply {
    let response = router(fx).oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    Reply {
        status,
        body: String::from_utf8_lossy(&bytes).into_owned(),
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
    send(fx, request).await
}

fn upload_request(query: &str, cookie: &str, length: Option<u64>, body: Body) -> Request<Body> {
    let mut request = Request::builder()
        .method(Method::POST)
        .uri(format!("/api/v1/platform/firmware?{query}"))
        .header("x-test-ip", OWN_IP)
        .header(header::COOKIE, cookie)
        .header(header::CONTENT_TYPE, "application/octet-stream");
    if let Some(length) = length {
        request = request.header(header::CONTENT_LENGTH, length);
    }
    request.body(body).unwrap()
}

/// Caricamento di `data` a pezzi da 64 KiB, con `Content-Length`.
async fn upload(fx: &Fx, cookie: &str, query: &str, data: &[u8]) -> Reply {
    send(
        fx,
        upload_request(
            query,
            cookie,
            Some(data.len() as u64),
            chunked(data.to_vec()),
        ),
    )
    .await
}

fn chunked(data: Vec<u8>) -> Body {
    let chunks: Vec<Result<Bytes, std::io::Error>> = data
        .chunks(64 * 1024)
        .map(|chunk| Ok(Bytes::copy_from_slice(chunk)))
        .collect();
    Body::from_stream(futures::stream::iter(chunks))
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

fn data(size: usize, seed: u8) -> Vec<u8> {
    (0..size)
        .map(|i| (i as u64 * 31 + u64::from(seed)) as u8)
        .collect()
}

fn sha256_hex(data: &[u8]) -> String {
    Sha256::digest(data)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn mode(path: &Path) -> u32 {
    std::fs::metadata(path).unwrap().permissions().mode() & 0o777
}

/// Nomi dei file nella cartella dei firmware, in ordine.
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

async fn entries(fx: &Fx) -> u64 {
    fx.state
        .mongo
        .control()
        .collection::<Document>(FIRMWARE_COLLECTION)
        .count_documents(doc! {})
        .await
        .unwrap()
}

/// Aspetta (al massimo 5 s) che `check` sia vero.
async fn wait_for(mut check: impl FnMut() -> bool) {
    for _ in 0..500 {
        if check() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("condizione mai vera");
}

fn has_part(dir: &Path) -> bool {
    files(dir).iter().any(|name| name.ends_with(".part"))
}

const YEALINK_Q: &str =
    "vendor=yealink&version=96.86.0.70&models=T54W,T57W&file_name=T54W-96.86.0.70.rom";

#[tokio::test]
async fn upload_streams_and_hashes() {
    let fx = fixture().await;
    let (cookie, _) = platform_cookie(&fx).await;
    let payload = data(3 * MIB as usize, 1);
    let sha = sha256_hex(&payload);

    let created = upload(&fx, &cookie, YEALINK_Q, &payload).await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.body);
    let entry = created.json();
    assert_eq!(entry["sha256"], sha);
    assert_eq!(entry["id"], &sha[..16]);
    assert_eq!(entry["vendor"], "yealink");
    assert_eq!(entry["version"], "96.86.0.70");
    assert_eq!(entry["models"], json!(["T54W", "T57W"]));
    assert_eq!(entry["file_name"], "T54W-96.86.0.70.rom");
    assert_eq!(entry["size"], 3 * MIB);
    assert_eq!(entry["file_present"], true);

    assert_eq!(mode(&fx.dir), 0o700);
    let file = fx.dir.join(format!("{sha}.bin"));
    assert_eq!(mode(&file), 0o600);
    assert_eq!(std::fs::read(&file).unwrap(), payload);
    assert_eq!(files(&fx.dir), vec![format!("{sha}.bin")]);

    // Le voci e lo spazio stanno in due rotte (spec §26.2).
    let library = call(
        &fx,
        Method::GET,
        "/api/v1/platform/firmware?limit=200",
        &cookie,
        None,
    )
    .await;
    assert_eq!(library.status, StatusCode::OK, "{}", library.body);
    let library = library.json();
    assert_eq!(library["items"][0]["sha256"], sha);
    assert_eq!(library["items"][0]["file_present"], true);
    assert_eq!(library["items"][0]["used_by"], json!([]));
    let storage = call(
        &fx,
        Method::GET,
        "/api/v1/platform/firmware-storage",
        &cookie,
        None,
    )
    .await;
    assert_eq!(storage.status, StatusCode::OK, "{}", storage.body);
    let storage = storage.json();
    assert_eq!(storage["total_size"], 3 * MIB);
    assert_eq!(storage["quota"], 16 * MIB);
}

#[tokio::test]
async fn upload_limits_and_cleanup() {
    let mut fx = fixture().await;
    let (cookie, _) = platform_cookie(&fx).await;
    fx.state.provisioning.firmware_limits.max_file = MIB;

    // Content-Length oltre il limite: 413 senza leggere il corpo.
    let (body, polled) = watched_body(1024);
    let refused = send(&fx, upload_request(YEALINK_Q, &cookie, Some(2 * MIB), body)).await;
    assert_eq!(
        refused.status,
        StatusCode::PAYLOAD_TOO_LARGE,
        "{}",
        refused.body
    );
    assert!(refused.body.contains("MiB"), "{}", refused.body);
    assert!(!polled.load(Ordering::SeqCst));

    // Corpo in streaming senza lunghezza oltre il limite: 413.
    let refused = send(
        &fx,
        upload_request(YEALINK_Q, &cookie, None, chunked(data(2 * MIB as usize, 2))),
    )
    .await;
    assert_eq!(
        refused.status,
        StatusCode::PAYLOAD_TOO_LARGE,
        "{}",
        refused.body
    );
    assert!(files(&fx.dir).is_empty(), "{:?}", files(&fx.dir));

    // SHA-256 dichiarato sbagliato: 422.
    let payload = data(100_000, 3);
    let wrong = format!("{YEALINK_Q}&sha256={}", "0".repeat(64));
    let refused = upload(&fx, &cookie, &wrong, &payload).await;
    assert_eq!(
        refused.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{}",
        refused.body
    );
    assert!(
        refused.body.contains("SHA-256 non corrisponde"),
        "{}",
        refused.body
    );
    assert!(files(&fx.dir).is_empty(), "{:?}", files(&fx.dir));
    assert_eq!(entries(&fx).await, 0);

    // Giusto (anche in maiuscolo): 201; lo stesso file di nuovo: 409.
    let right = format!("{YEALINK_Q}&sha256={}", sha256_hex(&payload).to_uppercase());
    let created = upload(&fx, &cookie, &right, &payload).await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.body);
    let first_bin = format!("{}.bin", sha256_hex(&payload));
    let again = upload(
        &fx,
        &cookie,
        "vendor=yealink&version=96.86.0.71&models=T53W&file_name=x.rom",
        &payload,
    )
    .await;
    assert_eq!(again.status, StatusCode::CONFLICT, "{}", again.body);
    assert!(again.body.contains("già nella libreria"), "{}", again.body);
    assert_eq!(files(&fx.dir), vec![first_bin.clone()]);
    assert_eq!(entries(&fx).await, 1);

    // Stessa versione su un modello in comune: 422 prima del corpo.
    let (body, polled) = watched_body(1024);
    let refused = send(
        &fx,
        upload_request(
            "vendor=yealink&version=96.86.0.70&models=T57W&file_name=x.rom",
            &cookie,
            Some(1024),
            body,
        ),
    )
    .await;
    assert_eq!(
        refused.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{}",
        refused.body
    );
    assert!(!polled.load(Ordering::SeqCst));

    // Un caricamento in corso: il secondo riceve 409; poi la connessione
    // del primo cade a metà e il parziale sparisce.
    let (mut tx, rx) = futures::channel::mpsc::channel::<Result<Bytes, std::io::Error>>(4);
    let first = {
        let request = upload_request(
            "vendor=yealink&version=1.0&models=T54W&file_name=a.rom",
            &cookie,
            None,
            Body::from_stream(rx),
        );
        let app = router(&fx);
        tokio::spawn(async move { app.oneshot(request).await.unwrap().status() })
    };
    tx.send(Ok(Bytes::from(vec![1u8; 10_000]))).await.unwrap();
    wait_for(|| has_part(&fx.dir)).await;
    assert_eq!(
        mode(
            &fx.dir.join(
                files(&fx.dir)
                    .into_iter()
                    .find(|n| n.ends_with(".part"))
                    .unwrap(),
            )
        ),
        0o600
    );
    let busy = upload(
        &fx,
        &cookie,
        "vendor=yealink&version=1.1&models=T54W&file_name=b.rom",
        &data(1000, 4),
    )
    .await;
    assert_eq!(busy.status, StatusCode::CONFLICT, "{}", busy.body);
    assert!(busy.body.contains("già in corso"), "{}", busy.body);
    tx.send(Err(std::io::Error::other("connessione chiusa")))
        .await
        .unwrap();
    let status = first.await.unwrap();
    assert!(status.is_client_error(), "{status}");
    assert_eq!(files(&fx.dir), vec![first_bin.clone()]);

    // Il client sparisce (la richiesta si abbandona a metà): il parziale
    // sparisce lo stesso e il lucchetto si libera.
    let (mut tx, rx) = futures::channel::mpsc::channel::<Result<Bytes, std::io::Error>>(4);
    let dropped = {
        let request = upload_request(
            "vendor=yealink&version=1.0&models=T54W&file_name=a.rom",
            &cookie,
            Some(500_000),
            Body::from_stream(rx),
        );
        let app = router(&fx);
        tokio::spawn(async move { app.oneshot(request).await.unwrap().status() })
    };
    tx.send(Ok(Bytes::from(vec![1u8; 10_000]))).await.unwrap();
    wait_for(|| has_part(&fx.dir)).await;
    dropped.abort();
    let _ = dropped.await;
    wait_for(|| !has_part(&fx.dir)).await;
    assert_eq!(files(&fx.dir), vec![first_bin.clone()]);
    assert!(fx.state.provisioning.upload_lock.try_lock().is_ok());

    // Libreria piena: 409 prima del corpo con la lunghezza, alla fine senza.
    fx.state.provisioning.firmware_limits.max_library = 150_000;
    let (body, polled) = watched_body(1024);
    let full = send(
        &fx,
        upload_request(
            "vendor=yealink&version=2.0&models=T54W&file_name=c.rom",
            &cookie,
            Some(60_000),
            body,
        ),
    )
    .await;
    assert_eq!(full.status, StatusCode::CONFLICT, "{}", full.body);
    assert!(full.body.contains("piena"), "{}", full.body);
    assert!(!polled.load(Ordering::SeqCst));
    let full = send(
        &fx,
        upload_request(
            "vendor=yealink&version=2.0&models=T54W&file_name=c.rom",
            &cookie,
            None,
            chunked(data(60_000, 5)),
        ),
    )
    .await;
    assert_eq!(full.status, StatusCode::CONFLICT, "{}", full.body);
    assert_eq!(files(&fx.dir), vec![first_bin.clone()]);
    fx.state.provisioning.firmware_limits.max_library = 16 * MIB;

    // Spazio libero insufficiente: 507 prima del corpo.
    fx.state.provisioning.free_space_override = Some(MIB + 1000);
    let (body, polled) = watched_body(1024);
    let no_space = send(
        &fx,
        upload_request(
            "vendor=yealink&version=2.0&models=T54W&file_name=c.rom",
            &cookie,
            Some(60_000),
            body,
        ),
    )
    .await;
    assert_eq!(
        no_space.status,
        StatusCode::INSUFFICIENT_STORAGE,
        "{}",
        no_space.body
    );
    assert!(no_space.body.contains("Spazio libero"), "{}", no_space.body);
    assert!(!polled.load(Ordering::SeqCst));

    assert_eq!(files(&fx.dir), vec![first_bin]);
    assert_eq!(entries(&fx).await, 1);
}

/// `POST /api/v1/platform/firmware/check?{query}` senza corpo.
async fn check(fx: &Fx, cookie: &str, query: &str) -> Reply {
    let request = Request::builder()
        .method(Method::POST)
        .uri(format!("/api/v1/platform/firmware/check?{query}"))
        .header("x-test-ip", OWN_IP)
        .header(header::COOKIE, cookie)
        .body(Body::empty())
        .unwrap();
    send(fx, request).await
}

/// Revisione finale, I4: il controllo preventivo senza corpo dà gli stessi
/// esiti che il caricamento darebbe prima di leggere il corpo (204, 422,
/// 413, 409, 507), senza scrivere nulla.
#[tokio::test]
async fn upload_check_answers_like_the_upload_without_a_body() {
    let mut fx = fixture().await;
    let (cookie, _) = platform_cookie(&fx).await;
    let ok = check(&fx, &cookie, &format!("{YEALINK_Q}&size={}", MIB)).await;
    assert_eq!(ok.status, StatusCode::NO_CONTENT, "{}", ok.body);
    // Parametri non validi o dimensione mancante: 422.
    let bad = check(
        &fx,
        &cookie,
        "vendor=fanvil&version=1.0&models=X4&file_name=a&size=1",
    )
    .await;
    assert_eq!(bad.status, StatusCode::UNPROCESSABLE_ENTITY, "{}", bad.body);
    let no_size = check(&fx, &cookie, YEALINK_Q).await;
    assert_eq!(no_size.status, StatusCode::UNPROCESSABLE_ENTITY);
    // Oltre il limite per file: 413 con il testo del caricamento.
    let big = check(&fx, &cookie, &format!("{YEALINK_Q}&size={}", 4 * MIB + 1)).await;
    assert_eq!(big.status, StatusCode::PAYLOAD_TOO_LARGE, "{}", big.body);
    assert!(big.body.contains("MiB"), "{}", big.body);
    // Versione già presente su un modello in comune: 422.
    let created = upload(&fx, &cookie, YEALINK_Q, &data(100_000, 7)).await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.body);
    let present = check(&fx, &cookie, &format!("{YEALINK_Q}&size=1000")).await;
    assert_eq!(present.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(present.body.contains("c'è già"), "{}", present.body);
    // Un caricamento in corso: 409.
    let other = "vendor=yealink&version=9.9&models=T54W&file_name=z.rom";
    {
        let _held = fx.state.provisioning.upload_lock.lock().await;
        let busy = check(&fx, &cookie, &format!("{other}&size=1000")).await;
        assert_eq!(busy.status, StatusCode::CONFLICT, "{}", busy.body);
        assert!(busy.body.contains("già in corso"), "{}", busy.body);
    }
    // Libreria piena: 409.
    fx.state.provisioning.firmware_limits.max_library = 150_000;
    let full = check(&fx, &cookie, &format!("{other}&size=60000")).await;
    assert_eq!(full.status, StatusCode::CONFLICT, "{}", full.body);
    assert!(full.body.contains("piena"), "{}", full.body);
    fx.state.provisioning.firmware_limits.max_library = 16 * MIB;
    // Spazio libero insufficiente: 507.
    fx.state.provisioning.free_space_override = Some(MIB + 1000);
    let no_space = check(&fx, &cookie, &format!("{other}&size=60000")).await;
    assert_eq!(no_space.status, StatusCode::INSUFFICIENT_STORAGE);
    assert!(no_space.body.contains("Spazio libero"), "{}", no_space.body);
    fx.state.provisioning.free_space_override = None;
    // Nessuna voce né file in più; il lucchetto resta libero.
    assert_eq!(entries(&fx).await, 1);
    assert_eq!(files(&fx.dir).len(), 1);
    assert!(fx.state.provisioning.upload_lock.try_lock().is_ok());
}

#[tokio::test]
async fn bad_params_are_422_before_the_body() {
    let fx = fixture().await;
    let (cookie, _) = platform_cookie(&fx).await;
    let cases = [
        (
            "vendor=acme&version=1.0&models=T54W&file_name=a.rom",
            "produttore",
        ),
        ("version=1.0&models=T54W&file_name=a.rom", "produttore"),
        (
            "vendor=yealink&version=1%200&models=T54W&file_name=a.rom",
            "versione",
        ),
        ("vendor=yealink&models=T54W&file_name=a.rom", "versione"),
        (
            "vendor=yealink&version=1.0&models=&file_name=a.rom",
            "almeno un modello",
        ),
        (
            "vendor=yealink&version=1.0&models=X9&file_name=a.rom",
            "fuori catalogo",
        ),
        (
            "vendor=yealink&version=1.0&models=T54W,T54W&file_name=a.rom",
            "ripetuto",
        ),
        (
            "vendor=fanvil&version=1.0&models=X4U&file_name=a.rom",
            "Fanvil",
        ),
        ("vendor=yealink&version=1.0&models=T54W", "nome del file"),
        (
            "vendor=yealink&version=1.0&models=T54W&file_name=a.rom&sha256=xyz",
            "SHA-256",
        ),
        (
            &format!(
                "vendor=yealink&version=1.0&models=T54W&file_name=a.rom&note={}",
                "n".repeat(201)
            ),
            "nota",
        ),
        (
            "vendor=yealink&version=1.0&models=T54W&file_name=a.rom&note=a%0Ab",
            "nota",
        ),
    ];
    for (query, expected) in cases {
        let (body, polled) = watched_body(1024);
        let reply = send(&fx, upload_request(query, &cookie, Some(1024), body)).await;
        assert_eq!(
            reply.status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{query}: {}",
            reply.body
        );
        assert!(reply.body.contains(expected), "{query}: {}", reply.body);
        assert!(!polled.load(Ordering::SeqCst), "{query}");
    }
    assert!(files(&fx.dir).is_empty());
    assert_eq!(entries(&fx).await, 0);
}

#[tokio::test]
async fn partial_files_are_removed_at_startup() {
    let tmp = tempfile::tempdir().unwrap();
    // Cartella assente: nessun errore.
    clean_partial(&tmp.path().join("assente")).await;
    let bin = format!("{}.bin", "a".repeat(64));
    for name in [
        ".upload-1234.part",
        ".upload-abcd.part",
        bin.as_str(),
        "nota.txt",
    ] {
        std::fs::write(tmp.path().join(name), b"x").unwrap();
    }
    clean_partial(tmp.path()).await;
    assert_eq!(files(tmp.path()), vec![bin, "nota.txt".to_string()]);
}

async fn upload_t54_t57(fx: &Fx, cookie: &str) -> (Value, Vec<u8>) {
    let payload = data(50_000, 9);
    let created = upload(
        fx,
        cookie,
        "vendor=yealink&version=1.0&models=T54W,T57W&file_name=t5x.rom&note=prova",
        &payload,
    )
    .await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.body);
    (created.json(), payload)
}

#[tokio::test]
async fn delete_in_use_is_refused() {
    let fx = fixture().await;
    let (cookie, _) = platform_cookie(&fx).await;
    let (entry, payload) = upload_t54_t57(&fx, &cookie).await;
    let short_id = entry["id"].as_str().unwrap().to_string();
    let file = fx.dir.join(format!("{}.bin", sha256_hex(&payload)));

    let set = call(
        &fx,
        Method::PUT,
        "/api/v1/platform/firmware-defaults/yealink/T54W",
        &cookie,
        Some(json!({"version": "1.0"})),
    )
    .await;
    assert_eq!(set.status, StatusCode::OK, "{}", set.body);
    let t57 = find_model(Vendor::Yealink, "T57W").unwrap();
    set_firmware_choice(
        &fx.acme,
        t57,
        Some(FirmwareChoice::Version {
            version: "1.0".to_string(),
        }),
    )
    .await
    .unwrap();

    let uri = format!("/api/v1/platform/firmware/{short_id}");
    let refused = call(&fx, Method::DELETE, &uri, &cookie, None).await;
    assert_eq!(refused.status, StatusCode::CONFLICT, "{}", refused.body);
    assert_eq!(refused.json()["error"]["code"], "in_use");
    assert_eq!(
        refused.json()["error"]["users"],
        json!(["piattaforma yealink/T54W", "tenant acme (yealink/T57W)"])
    );
    assert!(file.exists());
    assert_eq!(entries(&fx).await, 1);

    let unset = call(
        &fx,
        Method::PUT,
        "/api/v1/platform/firmware-defaults/yealink/T54W",
        &cookie,
        Some(json!({"version": null})),
    )
    .await;
    assert_eq!(unset.status, StatusCode::OK, "{}", unset.body);
    let refused = call(&fx, Method::DELETE, &uri, &cookie, None).await;
    assert_eq!(refused.status, StatusCode::CONFLICT, "{}", refused.body);
    assert_eq!(refused.json()["error"]["code"], "in_use");
    assert_eq!(
        refused.json()["error"]["users"],
        json!(["tenant acme (yealink/T57W)"])
    );
    // La scelta `off` non usa la versione.
    set_firmware_choice(&fx.acme, t57, Some(FirmwareChoice::Off))
        .await
        .unwrap();

    let deleted = call(&fx, Method::DELETE, &uri, &cookie, None).await;
    assert_eq!(deleted.status, StatusCode::NO_CONTENT, "{}", deleted.body);
    assert!(!file.exists());
    assert_eq!(entries(&fx).await, 0);
    let missing = call(&fx, Method::DELETE, &uri, &cookie, None).await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn update_models_in_use_is_refused() {
    let fx = fixture().await;
    let (cookie, _) = platform_cookie(&fx).await;
    let (entry, _) = upload_t54_t57(&fx, &cookie).await;
    let uri = format!(
        "/api/v1/platform/firmware/{}",
        entry["id"].as_str().unwrap()
    );
    let set = call(
        &fx,
        Method::PUT,
        "/api/v1/platform/firmware-defaults/yealink/T57W",
        &cookie,
        Some(json!({"version": "1.0"})),
    )
    .await;
    assert_eq!(set.status, StatusCode::OK, "{}", set.body);

    let refused = call(
        &fx,
        Method::PATCH,
        &uri,
        &cookie,
        Some(json!({"models": ["T54W"], "note": null})),
    )
    .await;
    assert_eq!(refused.status, StatusCode::CONFLICT, "{}", refused.body);
    assert_eq!(refused.json()["error"]["code"], "in_use");
    assert_eq!(
        refused.json()["error"]["users"],
        json!(["piattaforma yealink/T57W"])
    );

    let updated = call(
        &fx,
        Method::PATCH,
        &uri,
        &cookie,
        Some(json!({"models": ["T57W", "T53W"], "note": "  nuova  "})),
    )
    .await;
    assert_eq!(updated.status, StatusCode::OK, "{}", updated.body);
    assert_eq!(updated.json()["models"], json!(["T57W", "T53W"]));
    assert_eq!(updated.json()["note"], "nuova");

    let invalid = call(
        &fx,
        Method::PATCH,
        &uri,
        &cookie,
        Some(json!({"models": ["D785"], "note": null})),
    )
    .await;
    assert_eq!(
        invalid.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{}",
        invalid.body
    );
    let missing = call(
        &fx,
        Method::PATCH,
        "/api/v1/platform/firmware/0123456789abcdef",
        &cookie,
        Some(json!({"models": ["T54W"], "note": null})),
    )
    .await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn defaults_require_library_version() {
    let fx = fixture().await;
    let (cookie, _) = platform_cookie(&fx).await;
    let put = |model: &'static str, version: Value| {
        let fx = &fx;
        let cookie = cookie.clone();
        async move {
            call(
                fx,
                Method::PUT,
                &format!("/api/v1/platform/firmware-defaults/{model}"),
                &cookie,
                Some(json!({ "version": version })),
            )
            .await
        }
    };
    let absent = put("yealink/T54W", json!("1.0")).await;
    assert_eq!(
        absent.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{}",
        absent.body
    );
    assert!(
        absent.body.contains("non è nella libreria"),
        "{}",
        absent.body
    );

    upload_t54_t57(&fx, &cookie).await;
    let set = put("yealink/T54W", json!("1.0")).await;
    assert_eq!(set.status, StatusCode::OK, "{}", set.body);
    assert_eq!(set.json()["vendor"], "yealink");
    assert_eq!(set.json()["model"], "T54W");
    assert_eq!(set.json()["version"], "1.0");
    // Versione della libreria ma non per quel modello.
    let other = put("yealink/T53W", json!("1.0")).await;
    assert_eq!(
        other.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{}",
        other.body
    );
    let unknown = put("yealink/X9", json!("1.0")).await;
    assert_eq!(unknown.status, StatusCode::NOT_FOUND);
    let fanvil = put("fanvil/X4U", json!("1.0")).await;
    assert_eq!(
        fanvil.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{}",
        fanvil.body
    );
    assert!(fanvil.body.contains("Fanvil"), "{}", fanvil.body);

    let got = call(
        &fx,
        Method::GET,
        "/api/v1/platform/firmware-defaults?limit=200",
        &cookie,
        None,
    )
    .await;
    assert_eq!(got.status, StatusCode::OK, "{}", got.body);
    assert_eq!(
        got.json()["items"],
        json!([{"vendor": "yealink", "model": "T54W", "version": "1.0"}])
    );

    let unset = put("yealink/T54W", Value::Null).await;
    assert_eq!(unset.status, StatusCode::OK, "{}", unset.body);
    assert_eq!(unset.json()["version"], Value::Null);
    let got = call(
        &fx,
        Method::GET,
        "/api/v1/platform/firmware-defaults?limit=200",
        &cookie,
        None,
    )
    .await;
    assert_eq!(got.json()["items"], json!([]));
}

#[tokio::test]
async fn library_shows_missing_files_and_usage() {
    let fx = fixture().await;
    let (cookie, _) = platform_cookie(&fx).await;
    let (_, payload) = upload_t54_t57(&fx, &cookie).await;
    let set = call(
        &fx,
        Method::PUT,
        "/api/v1/platform/firmware-defaults/yealink/T54W",
        &cookie,
        Some(json!({"version": "1.0"})),
    )
    .await;
    assert_eq!(set.status, StatusCode::OK, "{}", set.body);
    std::fs::remove_file(fx.dir.join(format!("{}.bin", sha256_hex(&payload)))).unwrap();

    let library = call(
        &fx,
        Method::GET,
        "/api/v1/platform/firmware?limit=200",
        &cookie,
        None,
    )
    .await;
    assert_eq!(library.status, StatusCode::OK, "{}", library.body);
    let row = &library.json()["items"][0];
    assert_eq!(row["file_present"], false);
    assert_eq!(row["note"], "prova");
    assert_eq!(
        row["used_by"],
        json!([{"type": "platform", "model": "yealink/T54W"}])
    );
    assert!(row["uploaded_at"].is_string(), "{row}");
}

#[tokio::test]
async fn platform_audit_has_firmware_actions() {
    let fx = fixture().await;
    let (cookie, admin_id) = platform_cookie(&fx).await;
    let (entry, payload) = upload_t54_t57(&fx, &cookie).await;
    let short_id = entry["id"].as_str().unwrap().to_string();
    let uri = format!("/api/v1/platform/firmware/{short_id}");
    let defaults = "/api/v1/platform/firmware-defaults/yealink/T54W";
    for (method, uri, body) in [
        (
            Method::PATCH,
            uri.as_str(),
            json!({"models": ["T54W"], "note": null}),
        ),
        (Method::PUT, defaults, json!({"version": "1.0"})),
        (Method::PUT, defaults, json!({"version": null})),
    ] {
        let reply = call(&fx, method, uri, &cookie, Some(body)).await;
        assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    }
    let deleted = call(&fx, Method::DELETE, &uri, &cookie, None).await;
    assert_eq!(deleted.status, StatusCode::NO_CONTENT, "{}", deleted.body);

    let audit = platform_audit::list(&fx.state.mongo.control())
        .await
        .unwrap();
    let got: Vec<(&str, &str)> = audit
        .iter()
        .map(|e| (e.action.as_str(), e.subject.as_str()))
        .collect();
    let upload_subject = format!(
        "yealink 1.0 T54W,T57W sha256:{short_id} {} byte",
        payload.len()
    );
    assert_eq!(
        got,
        vec![
            (platform_audit::FIRMWARE_UPLOAD, upload_subject.as_str()),
            (platform_audit::FIRMWARE_UPDATE, "yealink 1.0"),
            (platform_audit::FIRMWARE_DEFAULT, "yealink/T54W → 1.0"),
            (platform_audit::FIRMWARE_DEFAULT, "yealink/T54W → nessuno"),
            (platform_audit::FIRMWARE_DELETE, "yealink 1.0"),
        ]
    );
    assert_eq!(platform_audit::FIRMWARE_UPLOAD, "firmware.upload");
    assert_eq!(platform_audit::FIRMWARE_UPDATE, "firmware.update");
    assert_eq!(platform_audit::FIRMWARE_DELETE, "firmware.delete");
    assert_eq!(platform_audit::FIRMWARE_DEFAULT, "firmware.default");
    assert!(audit.iter().all(|e| e.user == admin_id));
    assert!(audit.iter().all(|e| e.ip.as_deref() == Some(OWN_IP)));
}

#[tokio::test]
async fn tenant_session_cannot_reach_platform_firmware() {
    let fx = fixture().await;
    let cookie = tenant_cookie(&fx).await;
    let list = call(&fx, Method::GET, "/api/v1/platform/firmware", &cookie, None).await;
    assert_eq!(list.status, StatusCode::UNAUTHORIZED);
    let (body, polled) = watched_body(1024);
    let refused = send(&fx, upload_request(YEALINK_Q, &cookie, Some(1024), body)).await;
    assert_eq!(refused.status, StatusCode::UNAUTHORIZED);
    assert!(!polled.load(Ordering::SeqCst));
    assert!(files(&fx.dir).is_empty());
    assert_eq!(entries(&fx).await, 0);
}

#[tokio::test]
async fn every_platform_route_requires_admin() {
    let fx = fixture().await;
    let routes = [
        (Method::GET, "/api/v1/platform/firmware"),
        (Method::POST, "/api/v1/platform/firmware?vendor=yealink"),
        (
            Method::POST,
            "/api/v1/platform/firmware/check?vendor=yealink&size=1",
        ),
        (Method::GET, "/api/v1/platform/firmware-storage"),
        (Method::GET, "/api/v1/platform/firmware/0123456789abcdef"),
        (Method::PATCH, "/api/v1/platform/firmware/0123456789abcdef"),
        (Method::DELETE, "/api/v1/platform/firmware/0123456789abcdef"),
        (Method::GET, "/api/v1/platform/firmware-defaults"),
        (
            Method::PUT,
            "/api/v1/platform/firmware-defaults/yealink/T54W",
        ),
    ];
    for (method, uri) in routes {
        let reply = call(&fx, method.clone(), uri, "", None).await;
        assert_eq!(reply.status, StatusCode::UNAUTHORIZED, "{method} {uri}");
    }
}
