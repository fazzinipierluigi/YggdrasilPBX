//! Gestore del certificato del SIP cifrato e REST di piattaforma
//! `/platform/sip-tls` (spec del SIP su TLS, §8 e §14.2): accensione,
//! rinnovo preso dal controllo periodico, coppie rotte che non sostituiscono
//! quella attiva, chiave mai fuori da `tls/`, spegnimento con riferimenti e
//! con il riavvio, «Ricarica ora», accesso solo di piattaforma. Con MongoDB:
//! uno alla volta, sotto `flock`.

mod common;

use std::io::Write;
use std::net::IpAddr;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Router;
use axum::http::{Method, StatusCode, header};
use mongodb::bson::{Document, doc};
use serde_json::{Value, json};
use tower::ServiceExt;
use yggdrasil_asterisk_supervisor::AsteriskDesired;
use yggdrasil_db::{MongoContext, TenantSlug, provision_tenant};
use yggdrasil_server::platform_auth::PLATFORM_SESSION_COOKIE_NAME;
use yggdrasil_server::services::platform_audit::{self, PlatformAuditEntry};
use yggdrasil_server::sip_tls::{SipTlsShared, SourcePaths};
use yggdrasil_server::{AppState, ClientAddr};
use yggdrasil_telephony::sip_tls::load_sip_tls;

const OWN_IP: &str = "198.51.100.7";

const TENANT_SETS: [&yggdrasil_db::MigrationSet; 3] = [
    &yggdrasil_acl::SEED_MIGRATIONS,
    &yggdrasil_telephony::TELEPHONY_MIGRATIONS,
    &yggdrasil_auth::user::USER_MIGRATIONS,
];

/// Coppia PEM firmata da sé per `pbx.example`.
struct Pem {
    cert: String,
    key: String,
}

fn new_pair() -> Pem {
    let rcgen::CertifiedKey { cert, signing_key } =
        rcgen::generate_simple_self_signed(vec!["pbx.example".to_string()]).unwrap();
    Pem {
        cert: cert.pem(),
        key: signing_key.serialize_pem(),
    }
}

/// Una riga interna della chiave: se compare da qualche parte, la chiave è
/// uscita.
fn key_marker(pem: &Pem) -> String {
    pem.key.lines().nth(1).unwrap().to_string()
}

struct Fixture {
    _mongo: common::TestMongo,
    _tmp: tempfile::TempDir,
    state: AppState,
    router: Router,
    cookie: String,
    config_dir: PathBuf,
    cert_path: PathBuf,
    key_path: PathBuf,
    control_rx: tokio::sync::watch::Receiver<AsteriskDesired>,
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

/// Scrive la coppia nei file sorgente, `0640`.
fn write_source(fx_cert: &Path, fx_key: &Path, pem: &Pem) {
    for (path, text) in [(fx_cert, &pem.cert), (fx_key, &pem.key)] {
        let mut file = std::fs::File::create(path).unwrap();
        file.write_all(text.as_bytes()).unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o640)).unwrap();
    }
}

/// Stato con MongoDB, il tenant `acme`, un amministratore di piattaforma e
/// una fonte dedicata con `pem` (nessuna fonte con `None`).
async fn fixture(pem: Option<&Pem>) -> Fixture {
    let test_mongo = common::start().await;
    let mongo = Arc::new(MongoContext::connect(&test_mongo.uri).await.unwrap());
    let tmp = tempfile::tempdir().unwrap();
    let config_dir = tmp.path().join("config");
    let data_dir = tmp.path().join("data");
    let source_dir = tmp.path().join("sorgente");
    for dir in [&config_dir, &data_dir, &source_dir] {
        std::fs::create_dir_all(dir).unwrap();
    }
    let cert_path = source_dir.join("fullchain.pem");
    let key_path = source_dir.join("privkey.pem");
    if let Some(pem) = pem {
        write_source(&cert_path, &key_path, pem);
    }
    let control = mongo.control();
    yggdrasil_db::apply_pending(
        &control,
        &yggdrasil_telephony::security::SECURITY_MIGRATIONS,
    )
    .await
    .unwrap();
    provision_tenant(
        &mongo,
        TenantSlug::parse("acme").unwrap(),
        "Tenant acme",
        &yggdrasil_auth::platform_admin::PLATFORM_ADMIN_MIGRATIONS,
        &TENANT_SETS,
    )
    .await
    .unwrap();
    yggdrasil_telephony::extension::create_extension(
        &tenant_db(&mongo, "acme"),
        "100",
        "Mario Rossi",
        "acme",
    )
    .await
    .unwrap();
    let source = pem.map(|_| SourcePaths::Dedicated {
        cert: cert_path.clone(),
        key: key_path.clone(),
    });
    let (control_tx, control_rx) = yggdrasil_asterisk_supervisor::control_channel();
    let state = AppState {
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
        backup: Default::default(),
        asterisk_config_dir: config_dir.clone(),
        asterisk_data_dir: data_dir,
        asterisk_control: control_tx,
        sip_tls: Arc::new(SipTlsShared {
            interval: Duration::from_millis(100),
            ..SipTlsShared::new(source)
        }),
        provisioning: Default::default(),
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
    let cookie = cookie_header(&state, PLATFORM_SESSION_COOKIE_NAME, session.token);
    // Il client è `x-test-ip`, come lo metterebbe lo strato di `ClientAddr`.
    let router =
        yggdrasil_server::sip_tls::rest::router(state.clone()).layer(axum::middleware::from_fn(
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
        config_dir,
        cert_path,
        key_path,
        control_rx,
    }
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
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    Reply {
        status,
        body: String::from_utf8_lossy(&body).into_owned(),
    }
}

async fn send(fx: &Fixture, method: Method, uri: &str, body: Option<Value>) -> Reply {
    let cookie = fx.cookie.clone();
    call(fx, method, uri, Some(&cookie), body).await
}

async fn enable(fx: &Fixture) -> Reply {
    send(
        fx,
        Method::PUT,
        "/platform/sip-tls",
        Some(json!({"enabled": true})),
    )
    .await
}

async fn audit(fx: &Fixture) -> Vec<PlatformAuditEntry> {
    platform_audit::list(&fx.state.mongo.control())
        .await
        .unwrap()
}

fn actions(entries: &[PlatformAuditEntry]) -> Vec<(&str, &str, &str)> {
    entries
        .iter()
        .map(|e| (e.action.as_str(), e.user.as_str(), e.subject.as_str()))
        .collect()
}

fn pjsip(fx: &Fixture) -> String {
    std::fs::read_to_string(fx.config_dir.join("pjsip.conf")).unwrap_or_default()
}

fn mode(path: &Path) -> u32 {
    std::fs::metadata(path).unwrap().permissions().mode() & 0o777
}

async fn active_short(fx: &Fixture) -> Option<String> {
    load_sip_tls(&fx.state.mongo.control())
        .await
        .unwrap()
        .active
        .map(|a| a.short)
}

#[tokio::test]
async fn enable_without_source_is_422() {
    let fx = fixture(None).await;
    let reply = enable(&fx).await;
    assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(reply.body.contains("Nessun certificato"), "{}", reply.body);
    let reload = send(&fx, Method::POST, "/platform/sip-tls/reload", None).await;
    assert_eq!(reload.status, StatusCode::UNPROCESSABLE_ENTITY);
    let status = send(&fx, Method::GET, "/platform/sip-tls", None).await;
    assert_eq!(status.status, StatusCode::OK);
    assert_eq!(status.json()["enabled"], json!(false));
    assert_eq!(status.json()["source"], Value::Null);
    assert!(audit(&fx).await.is_empty());
    assert!(!pjsip(&fx).contains("[transport-tls]"));
}

#[tokio::test]
async fn enable_installs_and_regenerates() {
    let pem = new_pair();
    let fx = fixture(Some(&pem)).await;
    let reply = enable(&fx).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let body = reply.json();
    assert_eq!(body["enabled"], json!(true));
    assert_eq!(body["source"], json!("dedicated"));
    assert_eq!(body["references"], json!([]));
    let short = body["active"]["short"].as_str().unwrap().to_string();
    assert_eq!(short.len(), 16);
    assert_eq!(body["active"]["sans"], json!(["pbx.example"]));
    assert!(body["next_check"].is_string(), "{body}");

    let tls = fx.config_dir.join("tls");
    assert_eq!(mode(&tls), 0o700);
    assert_eq!(mode(&tls.join(format!("sip-{short}.key"))), 0o600);
    assert_eq!(mode(&tls.join(format!("sip-{short}.crt"))), 0o600);
    let conf = pjsip(&fx);
    assert!(conf.contains("[transport-tls]"), "{conf}");
    assert!(conf.contains(&format!("sip-{short}.crt")), "{conf}");
    assert!(conf.contains(&format!("sip-{short}.key")), "{conf}");

    let entries = audit(&fx).await;
    let got = actions(&entries);
    assert_eq!(got.len(), 2, "{got:?}");
    assert_eq!(got[0].0, platform_audit::SIP_TLS_CERT_CHANGED);
    assert!(
        got[0].2.starts_with(&format!("{short} scade il ")),
        "{got:?}"
    );
    assert_eq!(got[1].0, platform_audit::SIP_TLS_ENABLE);
    assert_eq!(got[1].2, short);
    assert!(entries.iter().all(|e| e.ip.as_deref() == Some(OWN_IP)));
    assert_eq!(platform_audit::SIP_TLS_ENABLE, "sip_tls.enable");
    assert_eq!(platform_audit::SIP_TLS_CERT_CHANGED, "sip_tls.cert_changed");

    // Di nuovo: già acceso, nessun cambiamento.
    let again = enable(&fx).await;
    assert_eq!(again.status, StatusCode::OK);
    assert_eq!(audit(&fx).await.len(), 2);
}

#[tokio::test]
async fn renewal_is_picked_up_by_the_watcher() {
    let first = new_pair();
    let fx = fixture(Some(&first)).await;
    assert_eq!(enable(&fx).await.status, StatusCode::OK);
    let old = active_short(&fx).await.unwrap();

    let shutdown = tokio_util::sync::CancellationToken::new();
    let watcher = yggdrasil_server::sip_tls::watch::spawn(fx.state.clone(), shutdown.clone());
    // Il rinnovo di certbot: file nuovi al posto dei vecchi.
    tokio::time::sleep(Duration::from_millis(50)).await;
    let renewed = new_pair();
    write_source(&fx.cert_path, &fx.key_path, &renewed);
    let mut new_short = None;
    for _ in 0..100 {
        tokio::time::sleep(Duration::from_millis(100)).await;
        let short = active_short(&fx).await.unwrap();
        if short != old {
            new_short = Some(short);
            break;
        }
    }
    shutdown.cancel();
    watcher.await.unwrap();
    let new_short = new_short.expect("il rinnovo non è stato preso");
    let conf = pjsip(&fx);
    assert!(conf.contains(&format!("sip-{new_short}.crt")), "{conf}");
    assert!(!conf.contains(&format!("sip-{old}.crt")), "{conf}");
    // La coppia precedente resta accanto all'attiva.
    let tls = fx.config_dir.join("tls");
    assert!(tls.join(format!("sip-{old}.crt")).is_file());
    assert!(tls.join(format!("sip-{new_short}.key")).is_file());
    let entries = audit(&fx).await;
    let changed: Vec<_> = actions(&entries)
        .into_iter()
        .filter(|(action, _, _)| *action == platform_audit::SIP_TLS_CERT_CHANGED)
        .collect();
    assert_eq!(changed.len(), 2, "{changed:?}");
    assert_eq!(changed[1].1, "sistema");
    assert!(changed[1].2.starts_with(&new_short), "{changed:?}");
    let system_entry = entries
        .iter()
        .rfind(|e| e.action == platform_audit::SIP_TLS_CERT_CHANGED)
        .unwrap();
    assert_eq!(system_entry.ip, None);
}

#[tokio::test]
async fn bad_pairs_never_replace_the_active_one() {
    let good = new_pair();
    let fx = fixture(Some(&good)).await;
    assert_eq!(enable(&fx).await.status, StatusCode::OK);
    let short = active_short(&fx).await.unwrap();
    let conf = pjsip(&fx);

    let other = new_pair();
    let broken = [
        (
            Pem {
                cert: other.cert.clone(),
                key: good.key.clone(),
            },
            "La chiave non corrisponde al certificato",
        ),
        (
            Pem {
                cert: other.cert[..other.cert.len() / 2].to_string(),
                key: other.key.clone(),
            },
            "PEM",
        ),
        (
            Pem {
                cert: other.cert.clone(),
                key: "non una chiave".to_string(),
            },
            "La chiave non è un PEM valido",
        ),
    ];
    for (pem, expected) in broken {
        write_source(&fx.cert_path, &fx.key_path, &pem);
        let error = yggdrasil_server::sip_tls::watch::check_now(&fx.state)
            .await
            .unwrap_err();
        assert!(error.0.contains(expected), "{}", error.0);
        let reload = send(&fx, Method::POST, "/platform/sip-tls/reload", None).await;
        assert_eq!(reload.status, StatusCode::UNPROCESSABLE_ENTITY);
        assert!(reload.body.contains(expected), "{}", reload.body);
        assert_eq!(active_short(&fx).await.unwrap(), short);
        assert_eq!(pjsip(&fx), conf);
        let stored = load_sip_tls(&fx.state.mongo.control()).await.unwrap();
        assert!(stored.enabled);
        assert!(
            stored.last_error.unwrap().message.contains(expected),
            "{expected}"
        );
        let status = send(&fx, Method::GET, "/platform/sip-tls", None)
            .await
            .json();
        assert!(
            status["last_error"]["message"]
                .as_str()
                .unwrap()
                .contains(expected)
        );
    }
    // Solo la coppia buona in `tls/`.
    let names: Vec<String> = std::fs::read_dir(fx.config_dir.join("tls"))
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    assert_eq!(names.len(), 2, "{names:?}");
    // I fallimenti non vanno nell'audit.
    assert!(
        audit(&fx).await.iter().all(
            |e| e.action != platform_audit::SIP_TLS_RELOAD || !e.subject.contains("installato")
        )
    );
    // Tornata la coppia buona, l'errore si cancella.
    write_source(&fx.cert_path, &fx.key_path, &good);
    yggdrasil_server::sip_tls::watch::check_now(&fx.state)
        .await
        .unwrap();
    let stored = load_sip_tls(&fx.state.mongo.control()).await.unwrap();
    assert_eq!(stored.last_error, None);
    assert_eq!(stored.active.unwrap().short, short);
}

/// Scrittore dei log in memoria per il test della chiave.
#[derive(Clone, Default)]
struct Captured(Arc<Mutex<Vec<u8>>>);

impl Write for Captured {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for Captured {
    type Writer = Captured;
    fn make_writer(&'a self) -> Self::Writer {
        self.clone()
    }
}

fn files_outside_tls(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            if path.file_name().is_some_and(|n| n == "tls") {
                continue;
            }
            files_outside_tls(&path, out);
        } else {
            out.push(path);
        }
    }
}

#[tokio::test]
async fn key_never_leaves_tls_dir() {
    let pem = new_pair();
    let fx = fixture(Some(&pem)).await;
    let captured = Captured::default();
    let subscriber = tracing_subscriber::fmt()
        .with_writer(captured.clone())
        .with_max_level(tracing::Level::TRACE)
        .finish();
    let _guard = tracing::subscriber::set_default(subscriber);

    let mut texts = Vec::new();
    texts.push(enable(&fx).await.body);
    texts.push(send(&fx, Method::GET, "/platform/sip-tls", None).await.body);
    let renewed = new_pair();
    write_source(&fx.cert_path, &fx.key_path, &renewed);
    texts.push(
        send(&fx, Method::POST, "/platform/sip-tls/reload", None)
            .await
            .body,
    );
    // Coppia rotta: il messaggio d'errore non porta la chiave.
    write_source(
        &fx.cert_path,
        &fx.key_path,
        &Pem {
            cert: pem.cert.clone(),
            key: renewed.key.clone(),
        },
    );
    texts.push(
        send(&fx, Method::POST, "/platform/sip-tls/reload", None)
            .await
            .body,
    );
    for entry in audit(&fx).await {
        texts.push(format!("{entry:?}"));
    }
    let docs: Vec<Document> = {
        use futures::TryStreamExt;
        fx.state
            .mongo
            .control()
            .collection::<Document>("platform_config")
            .find(doc! {})
            .await
            .unwrap()
            .try_collect()
            .await
            .unwrap()
    };
    texts.push(format!("{docs:?}"));
    texts.push(format!("{:?}", fx.state.sip_tls));
    texts.push(String::from_utf8_lossy(&captured.0.lock().unwrap()).into_owned());
    let mut files = Vec::new();
    files_outside_tls(&fx.config_dir, &mut files);
    assert!(!files.is_empty());
    for file in files {
        texts.push(std::fs::read_to_string(file).unwrap_or_default());
    }
    for marker in [key_marker(&pem), key_marker(&renewed)] {
        for text in &texts {
            assert!(!text.contains(&marker), "chiave in: {text}");
            assert!(!text.contains("PRIVATE KEY"), "chiave in: {text}");
        }
    }
    // La chiave c'è solo nei file di `tls/`.
    let short = active_short(&fx).await.unwrap();
    let installed =
        std::fs::read_to_string(fx.config_dir.join("tls").join(format!("sip-{short}.key")))
            .unwrap();
    assert!(installed.contains(&key_marker(&renewed)));
}

#[tokio::test]
async fn disable_with_references_is_409() {
    let pem = new_pair();
    let fx = fixture(Some(&pem)).await;
    assert_eq!(enable(&fx).await.status, StatusCode::OK);
    let db = tenant_db(&fx.state.mongo, "acme");
    db.collection::<Document>("extensions")
        .update_one(
            doc! { "_id": "100" },
            doc! { "$set": { "encryption": "obbligatoria" } },
        )
        .await
        .unwrap();
    db.collection::<Document>("phones")
        .insert_one(doc! { "_id": "001565aabbcc", "transport": "tls" })
        .await
        .unwrap();
    let reply = send(
        &fx,
        Method::PUT,
        "/platform/sip-tls",
        Some(json!({"enabled": false, "restart": true})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::CONFLICT, "{}", reply.body);
    assert_eq!(
        reply.json()["references"],
        json!([{"tenant": "acme", "extensions": 1, "phones": 1, "trunks": 0}])
    );
    assert!(
        load_sip_tls(&fx.state.mongo.control())
            .await
            .unwrap()
            .enabled
    );
    assert!(pjsip(&fx).contains("[transport-tls]"));
    let status = send(&fx, Method::GET, "/platform/sip-tls", None)
        .await
        .json();
    assert_eq!(status["references"][0]["tenant"], json!("acme"));
    assert!(!fx.control_rx.has_changed().unwrap());
}

#[tokio::test]
async fn disable_removes_transport() {
    let pem = new_pair();
    let fx = fixture(Some(&pem)).await;
    assert_eq!(enable(&fx).await.status, StatusCode::OK);
    // Senza la conferma del riavvio: 409, nulla cambia.
    let refused = send(
        &fx,
        Method::PUT,
        "/platform/sip-tls",
        Some(json!({"enabled": false})),
    )
    .await;
    assert_eq!(refused.status, StatusCode::CONFLICT);
    assert!(
        refused.body.contains("Serve il riavvio di Asterisk"),
        "{}",
        refused.body
    );
    assert!(pjsip(&fx).contains("[transport-tls]"));
    assert!(!fx.control_rx.has_changed().unwrap());

    let reply = send(
        &fx,
        Method::PUT,
        "/platform/sip-tls",
        Some(json!({"enabled": false, "restart": true})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.json()["enabled"], json!(false));
    let conf = pjsip(&fx);
    assert!(!conf.contains("[transport-tls]"), "{conf}");
    assert!(conf.contains("[transport-udp]"), "{conf}");
    // La cartella resta; Asterisk riavviato (fermato e fatto ripartire).
    assert!(fx.config_dir.join("tls").is_dir());
    assert!(fx.control_rx.has_changed().unwrap());
    assert_eq!(*fx.control_rx.borrow(), AsteriskDesired::Running);
    let entries = audit(&fx).await;
    let last = entries.last().unwrap();
    assert_eq!(last.action, platform_audit::SIP_TLS_DISABLE);
    assert_eq!(platform_audit::SIP_TLS_DISABLE, "sip_tls.disable");
    // Di nuovo: già spento.
    let again = send(
        &fx,
        Method::PUT,
        "/platform/sip-tls",
        Some(json!({"enabled": false})),
    )
    .await;
    assert_eq!(again.status, StatusCode::OK);
}

#[tokio::test]
async fn manual_reload_is_audited() {
    let pem = new_pair();
    let fx = fixture(Some(&pem)).await;
    assert_eq!(enable(&fx).await.status, StatusCode::OK);
    let short = active_short(&fx).await.unwrap();
    let reply = send(&fx, Method::POST, "/platform/sip-tls/reload", None).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let renewed = new_pair();
    write_source(&fx.cert_path, &fx.key_path, &renewed);
    let reply = send(&fx, Method::POST, "/platform/sip-tls/reload", None).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let new_short = reply.json()["active"]["short"]
        .as_str()
        .unwrap()
        .to_string();
    assert_ne!(new_short, short);
    assert!(pjsip(&fx).contains(&format!("sip-{new_short}.crt")));
    let entries = audit(&fx).await;
    let got = actions(&entries);
    let tail: Vec<_> = got[2..].to_vec();
    assert_eq!(tail.len(), 3, "{got:?}");
    assert_eq!(
        (tail[0].0, tail[0].2),
        (
            platform_audit::SIP_TLS_RELOAD,
            format!("{short} invariato").as_str()
        )
    );
    assert_eq!(tail[1].0, platform_audit::SIP_TLS_CERT_CHANGED);
    assert_ne!(tail[1].1, "sistema");
    assert_eq!(
        (tail[2].0, tail[2].2),
        (
            platform_audit::SIP_TLS_RELOAD,
            format!("{new_short} installato").as_str()
        )
    );
    assert_eq!(platform_audit::SIP_TLS_RELOAD, "sip_tls.reload");
    assert!(entries.iter().all(|e| e.ip.as_deref() == Some(OWN_IP)));
}

#[tokio::test]
async fn tenant_session_cannot_reach_platform_sip_tls() {
    let pem = new_pair();
    let fx = fixture(Some(&pem)).await;
    let session = yggdrasil_auth::session::create_session(
        &tenant_db(&fx.state.mongo, "acme"),
        yggdrasil_auth::session::TENANT_SESSIONS_COLLECTION,
        "admin",
        Duration::from_secs(3600),
    )
    .await
    .unwrap();
    let cookie = cookie_header(
        &fx.state,
        yggdrasil_server::auth::SESSION_COOKIE_NAME,
        session.token,
    );
    for (method, uri, body) in [
        (Method::GET, "/platform/sip-tls", None),
        (
            Method::PUT,
            "/platform/sip-tls",
            Some(json!({"enabled": true})),
        ),
        (Method::POST, "/platform/sip-tls/reload", None),
    ] {
        let reply = call(&fx, method.clone(), uri, Some(&cookie), body).await;
        assert_eq!(reply.status, StatusCode::UNAUTHORIZED, "{method} {uri}");
    }
    assert!(
        !load_sip_tls(&fx.state.mongo.control())
            .await
            .unwrap()
            .enabled
    );
    assert!(audit(&fx).await.is_empty());
}

#[tokio::test]
async fn every_platform_route_requires_admin() {
    let pem = new_pair();
    let fx = fixture(Some(&pem)).await;
    for (method, uri, body) in [
        (Method::GET, "/platform/sip-tls", None),
        (
            Method::PUT,
            "/platform/sip-tls",
            Some(json!({"enabled": true})),
        ),
        (Method::POST, "/platform/sip-tls/reload", None),
    ] {
        let reply = call(&fx, method.clone(), uri, None, body).await;
        assert_eq!(reply.status, StatusCode::UNAUTHORIZED, "{method} {uri}");
    }
    assert!(audit(&fx).await.is_empty());
}
