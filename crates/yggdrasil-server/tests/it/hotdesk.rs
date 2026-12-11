//! Campi avanzati dell'interno (opzioni e PIN) e postazioni condivise:
//! API v1 con i permessi di `Extensions`, accesso e uscita dal pannello che
//! scrivono AstDB e poi lo specchio in MongoDB, eventi `YggHotDesk` di
//! Asterisk e riallineamento da AstDB. AstDB è un backend in memoria dietro
//! l'astrazione `AstDb` (in produzione ARI e il context `ygg-astdb`, provato
//! in `yggdrasil-ari/tests/astdb.rs`).

use crate::common;

use axum::Router;
use axum::http::StatusCode;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use tower::ServiceExt;
use yggdrasil_acl::{GrantEntry, Level, Module, PermissionDeclaration, Role, assign_roles};
use yggdrasil_db::{TenantDocument, TenantSlug, TenantStatus};
use yggdrasil_server::AppState;
use yggdrasil_server::services::astdb::{AstDb, AstDbError, AstDbFuture, HotDesk};
use yggdrasil_server::services::hotdesk::{self, HotDeskEvent};
use yggdrasil_telephony::extension::{self as domain, Extension};

const JSON: &str = "application/json";

/// AstDB in memoria: chiave completa (`/ygg/acme/at/100`) e valore.
type AstDbMap = Arc<Mutex<BTreeMap<String, String>>>;

/// Guasto programmato: alla `n`-esima operazione (da 1) l'operazione
/// fallisce senza essere eseguita, una volta sola. 0: nessun guasto.
#[derive(Clone, Default)]
struct Failure {
    at: Arc<AtomicUsize>,
    seen: Arc<AtomicUsize>,
}

impl Failure {
    fn fail_at(&self, n: usize) {
        self.seen.store(0, Ordering::SeqCst);
        self.at.store(n, Ordering::SeqCst);
    }

    /// `true` se l'operazione corrente deve fallire.
    fn hit(&self) -> bool {
        let at = self.at.load(Ordering::SeqCst);
        if at == 0 {
            return false;
        }
        let seen = self.seen.fetch_add(1, Ordering::SeqCst) + 1;
        if seen == at {
            self.at.store(0, Ordering::SeqCst);
            return true;
        }
        false
    }
}

/// Backend in memoria con le regole del context `ygg-astdb` (chiavi sotto
/// `ygg/`, `tree` del primo livello). `down`: Asterisk non raggiungibile.
struct Memory {
    db: AstDbMap,
    failure: Failure,
    down: bool,
    hooks: Hooks,
}

/// Comportamenti programmati del backend in memoria.
#[derive(Clone, Default)]
struct Hooks {
    /// `tree` delle famiglie che iniziano così fallisce (come un elenco
    /// troncato dal dialplan, che risponde `status: error`).
    tree_fails: Arc<Mutex<Option<String>>>,
    /// Alla prossima `get` o `del_if` di questa chiave completa, prima di
    /// leggerla, il valore diventa questo (un `*11` del telefono nel
    /// frattempo).
    change_on_get: Arc<Mutex<Option<(String, String)>>>,
    /// Famiglie lette con `tree`, nell'ordine.
    trees: Arc<Mutex<Vec<String>>>,
}

impl Hooks {
    fn apply_change(&self, db: &AstDbMap, full: &str) {
        let change = self.change_on_get.lock().unwrap().take();
        match change {
            Some((target, value)) if target == full => {
                db.lock().unwrap().insert(target, value);
            }
            other => *self.change_on_get.lock().unwrap() = other,
        }
    }
}

impl Memory {
    fn check(&self) -> Result<(), AstDbError> {
        if self.down || self.failure.hit() {
            return Err(AstDbError::Timeout);
        }
        Ok(())
    }
}

impl AstDb for Memory {
    fn get<'a>(&'a self, family: &'a str, key: &'a str) -> AstDbFuture<'a, Option<String>> {
        Box::pin(async move {
            self.check()?;
            let full = format!("/{family}/{key}");
            self.hooks.apply_change(&self.db, &full);
            Ok(self.db.lock().unwrap().get(&full).cloned())
        })
    }

    fn put<'a>(&'a self, family: &'a str, key: &'a str, value: &'a str) -> AstDbFuture<'a, ()> {
        Box::pin(async move {
            self.check()?;
            self.db
                .lock()
                .unwrap()
                .insert(format!("/{family}/{key}"), value.to_string());
            Ok(())
        })
    }

    fn del<'a>(&'a self, family: &'a str, key: &'a str) -> AstDbFuture<'a, bool> {
        Box::pin(async move {
            self.check()?;
            Ok(self
                .db
                .lock()
                .unwrap()
                .remove(&format!("/{family}/{key}"))
                .is_some())
        })
    }

    fn del_if<'a>(
        &'a self,
        family: &'a str,
        key: &'a str,
        expected: &'a str,
    ) -> AstDbFuture<'a, bool> {
        Box::pin(async move {
            self.check()?;
            let full = format!("/{family}/{key}");
            self.hooks.apply_change(&self.db, &full);
            let mut db = self.db.lock().unwrap();
            if db.get(&full).map(String::as_str) == Some(expected) {
                db.remove(&full);
                Ok(true)
            } else {
                Ok(false)
            }
        })
    }

    fn tree<'a>(&'a self, family: &'a str) -> AstDbFuture<'a, Vec<(String, String)>> {
        Box::pin(async move {
            self.check()?;
            self.hooks.trees.lock().unwrap().push(family.to_string());
            if let Some(failing) = self.hooks.tree_fails.lock().unwrap().as_deref()
                && family.starts_with(failing)
            {
                return Err(AstDbError::Failed);
            }
            let prefix = format!("/{family}/");
            Ok(self
                .db
                .lock()
                .unwrap()
                .iter()
                .filter_map(|(k, v)| {
                    k.strip_prefix(&prefix)
                        .filter(|rest| !rest.contains('/'))
                        .map(|rest| (rest.to_string(), v.clone()))
                })
                .collect())
        })
    }
}

/// Backend in memoria e il suo AstDB.
async fn start_astdb() -> (Arc<dyn AstDb>, AstDbMap) {
    let (backend, db, _) = start_astdb_with_failure().await;
    (backend, db)
}

async fn start_astdb_with_failure() -> (Arc<dyn AstDb>, AstDbMap, Failure) {
    let (backend, db, failure, _) = start_astdb_with_hooks().await;
    (backend, db, failure)
}

async fn start_astdb_with_hooks() -> (Arc<dyn AstDb>, AstDbMap, Failure, Hooks) {
    let db: AstDbMap = Arc::new(Mutex::new(BTreeMap::new()));
    let failure = Failure::default();
    let hooks = Hooks::default();
    let backend = Memory {
        db: db.clone(),
        failure: failure.clone(),
        down: false,
        hooks: hooks.clone(),
    };
    (Arc::new(backend), db, failure, hooks)
}

/// Asterisk non raggiungibile: ogni operazione fallisce.
fn unreachable_astdb() -> Arc<dyn AstDb> {
    Arc::new(Memory {
        db: Arc::new(Mutex::new(BTreeMap::new())),
        failure: Failure::default(),
        down: true,
        hooks: Hooks::default(),
    })
}

async fn state(
    mongo: &common::TestMongo,
    config_dir: &std::path::Path,
    astdb: Option<Arc<dyn AstDb>>,
) -> AppState {
    AppState {
        contacts_lookup: Default::default(),
        mongo: std::sync::Arc::new(
            yggdrasil_db::MongoContext::connect(&mongo.uri)
                .await
                .unwrap(),
        ),
        key: common::test_cookie_key(),
        shutdown: tokio_util::sync::CancellationToken::new(),
        asterisk_reload: std::sync::Arc::new(tokio::sync::Notify::new()),
        asterisk_status: yggdrasil_asterisk_supervisor::status_channel().1,
        active_calls: tokio::sync::watch::channel(yggdrasil_ari::ActiveCalls::Unavailable).1,
        ari: None,
        // Età minima degli orfani azzerata: i test fanno riallineamenti
        // consecutivi; il valore vero è provato a parte.
        hotdesk: HotDesk::new(astdb).with_orphan_min_age(std::time::Duration::ZERO),
        services: Default::default(),
        security: Default::default(),
        backup: Default::default(),
        asterisk_config_dir: config_dir.to_path_buf(),
        asterisk_data_dir: config_dir.to_path_buf(),
        asterisk_control: yggdrasil_asterisk_supervisor::control_channel().0,
        sip_tls: Default::default(),
        provisioning: Default::default(),
        tftp: Default::default(),
    }
}

async fn setup_tenant(state: &AppState, tenant: &str, user_id: &str, grants: Vec<GrantEntry>) {
    state
        .mongo
        .control()
        .collection::<TenantDocument>("tenants")
        .insert_one(TenantDocument {
            slug: tenant.to_string(),
            display_name: tenant.to_string(),
            status: TenantStatus::Active,
            created_at: mongodb::bson::DateTime::now(),
        })
        .await
        .unwrap();
    let slug = TenantSlug::parse(tenant).unwrap();
    let db = state.mongo.tenant(&slug);
    yggdrasil_db::apply_pending(&db, &yggdrasil_telephony::TELEPHONY_MIGRATIONS)
        .await
        .unwrap();
    db.collection::<Role>("roles")
        .insert_one(Role {
            slug: "test-role".to_string(),
            name: "Test Role".to_string(),
            description: None,
            priority: 10,
            is_system: false,
            grants,
        })
        .await
        .unwrap();
    assign_roles(&state.mongo, &slug, user_id, vec!["test-role".to_string()])
        .await
        .unwrap();
}

fn write_extensions() -> Vec<GrantEntry> {
    vec![GrantEntry {
        module: Module::Extensions,
        level: Level::Scrittura,
    }]
}

async fn login_session_cookie(state: &AppState, tenant: &str, user_id: &str) -> String {
    let slug = TenantSlug::parse(tenant).unwrap();
    common::ensure_user(&state.mongo.tenant(&slug), user_id).await;
    let session = yggdrasil_auth::session::create_session(
        &state.mongo.tenant(&slug),
        yggdrasil_auth::session::TENANT_SESSIONS_COLLECTION,
        user_id,
        std::time::Duration::from_secs(3600),
    )
    .await
    .unwrap();
    let jar = axum_extra::extract::cookie::SignedCookieJar::new(state.key.clone()).add(
        axum_extra::extract::cookie::Cookie::new(
            yggdrasil_server::auth::SESSION_COOKIE_NAME,
            yggdrasil_auth::session::session_cookie_value(&slug, &session.token),
        ),
    );
    use axum::response::IntoResponse;
    jar.into_response()
        .headers()
        .get(axum::http::header::SET_COOKIE)
        .unwrap()
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string()
}

fn app(state: AppState) -> Router {
    yggdrasil_server::api_v1::router(state)
}

/// Corpo del `PATCH` delle opzioni come il `PUT …/options` di prima (spec
/// §23.2): i quattro campi che il form azzerava se assenti ci sono sempre
/// (`class_of_service` e `mobile_number` `null`, `max_devices` 1,
/// `hot_desk` falso), più quelli di `body`.
fn options(body: serde_json::Value) -> String {
    let mut body = body;
    let fields = body.as_object_mut().unwrap();
    for (name, default) in [
        ("class_of_service", serde_json::Value::Null),
        ("max_devices", serde_json::json!(1)),
        ("mobile_number", serde_json::Value::Null),
        ("hot_desk", serde_json::json!(false)),
    ] {
        fields.entry(name).or_insert(default);
    }
    body.to_string()
}

async fn send(
    router: &Router,
    method: &str,
    uri: &str,
    cookie: Option<&str>,
    body: Option<&str>,
) -> (StatusCode, String) {
    let mut request = axum::http::Request::builder().method(method).uri(uri);
    if let Some(cookie) = cookie {
        request = request.header(axum::http::header::COOKIE, cookie);
    }
    let request = match body {
        Some(body) => request
            .header(axum::http::header::CONTENT_TYPE, JSON)
            .body(axum::body::Body::from(body.to_string())),
        None => request.body(axum::body::Body::empty()),
    }
    .unwrap();
    let response = router.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    (status, String::from_utf8_lossy(&bytes).to_string())
}

fn json(body: &str) -> serde_json::Value {
    serde_json::from_str(body).unwrap_or(serde_json::Value::Null)
}

fn tenant_db(state: &AppState) -> mongodb::Database {
    state.mongo.tenant(&TenantSlug::parse("acme").unwrap())
}

/// Postazioni 200 e 201, interni 100 e 101 (sole cifre, possono entrare).
async fn create_desks_and_users(state: &AppState) {
    let db = tenant_db(state);
    for (number, name) in [
        ("100", "Mario"),
        ("101", "Luisa"),
        ("200", "Sala A"),
        ("201", "Sala B"),
    ] {
        domain::create_extension(&db, number, name, "acme")
            .await
            .unwrap();
    }
    for desk in ["200", "201"] {
        assert!(
            domain::set_extension_options(&db, desk, None, 1, None, true)
                .await
                .unwrap()
        );
    }
}

async fn occupant(state: &AppState, desk: &str) -> Option<String> {
    domain::find_extension(&tenant_db(state), desk)
        .await
        .unwrap()
        .and_then(|extension: Extension| extension.occupant)
}

fn astdb(db: &AstDbMap) -> Vec<(String, String)> {
    db.lock()
        .unwrap()
        .iter()
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect()
}

fn entry(key: &str, value: &str) -> (String, String) {
    (key.to_string(), value.to_string())
}

async fn reload_notified(state: &AppState) -> bool {
    tokio::time::timeout(
        std::time::Duration::from_millis(200),
        state.asterisk_reload.notified(),
    )
    .await
    .is_ok()
}

// --- Opzioni e PIN ---

#[tokio::test]
async fn options_and_pin_are_set_and_never_returned() {
    let tmp = tempfile::tempdir().unwrap();
    let mongo = common::start().await;
    let state = state(&mongo, tmp.path(), None).await;
    setup_tenant(&state, "acme", "user-1", write_extensions()).await;
    domain::create_extension(&tenant_db(&state), "100", "Mario", "acme")
        .await
        .unwrap();
    let cookie = login_session_cookie(&state, "acme", "user-1").await;
    let router = app(state.clone());

    let (status, body) = send(
        &router,
        "PATCH",
        "/api/v1/extensions/100",
        Some(&cookie),
        // `mobile_delay=0` del form era «insieme ai telefoni», l'unico modo
        // della v1: il campo non c'è più.
        Some(&options(serde_json::json!({"class_of_service": null, "max_devices": 3, "mobile_number": "0331234567", "hot_desk": false}))),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(reload_notified(&state).await);

    let (status, pin_reply) = send(
        &router,
        "PUT",
        "/api/v1/extensions/100/pin",
        Some(&cookie),
        Some(r#"{"pin": "97531"}"#),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{pin_reply}");
    // La v1 risponde con l'interno (prima: nessun corpo), mai con il PIN.
    assert_eq!(json(&pin_reply)["has_pin"], true, "{pin_reply}");
    assert!(reload_notified(&state).await);

    let hash = domain::pin_hash("acme", "100", "97531");
    let stored = domain::find_extension(&tenant_db(&state), "100")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(stored.pin_hash.as_deref(), Some(hash.as_str()));

    let (status, detail) = send(
        &router,
        "GET",
        "/api/v1/extensions/100",
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let detail_json = json(&detail);
    assert_eq!(detail_json["max_devices"], 3);
    assert_eq!(detail_json["mobile_number"], "0331234567");
    assert_eq!(detail_json["mobile_delay"], serde_json::Value::Null);
    assert!(detail_json.get("mobile").is_none(), "{detail}");
    assert_eq!(detail_json["has_pin"], true);
    assert_eq!(detail_json["hot_desk"], false);
    assert_eq!(detail_json["class_of_service"], serde_json::Value::Null);

    let (_, list) = send(&router, "GET", "/api/v1/extensions", Some(&cookie), None).await;
    // Review Focus 5: né il PIN né il suo hash in nessuna risposta, e
    // nessun campo `pin` o `pin_hash`.
    for body in [&pin_reply, &detail, &list] {
        assert!(!body.contains("97531"), "{body}");
        assert!(!body.contains(&hash), "{body}");
        assert!(!body.contains("\"pin\""), "{body}");
        assert!(!body.contains("pin_hash"), "{body}");
    }
    assert_eq!(json(&list)["items"][0]["has_pin"], true);

    let (status, _) = send(
        &router,
        "DELETE",
        "/api/v1/extensions/100/pin",
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert!(reload_notified(&state).await);
    let (_, detail) = send(
        &router,
        "GET",
        "/api/v1/extensions/100",
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(json(&detail)["has_pin"], false);

    // Il cellulare squilla insieme ai telefoni (`mobile_delay` non c'è più
    // nella v1); senza numero nessun cellulare.
    let (status, _) = send(
        &router,
        "PATCH",
        "/api/v1/extensions/100",
        Some(&cookie),
        Some(&options(
            serde_json::json!({"max_devices": 1, "mobile_number": "0331234567"}),
        )),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (_, detail) = send(
        &router,
        "GET",
        "/api/v1/extensions/100",
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(json(&detail)["mobile_number"], "0331234567");
    assert_eq!(json(&detail)["mobile_delay"], serde_json::Value::Null);
    let (status, _) = send(
        &router,
        "PATCH",
        "/api/v1/extensions/100",
        Some(&cookie),
        Some(&options(
            serde_json::json!({"max_devices": 1, "mobile_number": null}),
        )),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (_, detail) = send(
        &router,
        "GET",
        "/api/v1/extensions/100",
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(json(&detail)["mobile_number"], serde_json::Value::Null);
    assert_eq!(json(&detail)["mobile_delay"], serde_json::Value::Null);
}

#[tokio::test]
async fn options_and_pin_validation_messages() {
    let tmp = tempfile::tempdir().unwrap();
    let mongo = common::start().await;
    let state = state(&mongo, tmp.path(), None).await;
    setup_tenant(&state, "acme", "user-1", write_extensions()).await;
    let db = tenant_db(&state);
    domain::create_extension(&db, "100", "Mario", "acme")
        .await
        .unwrap();
    domain::create_extension(&db, "200", "Sala", "acme")
        .await
        .unwrap();
    domain::set_extension_options(&db, "200", None, 1, None, true)
        .await
        .unwrap();
    let cookie = login_session_cookie(&state, "acme", "user-1").await;
    let router = app(state.clone());

    for (body, status, needle) in [
        (
            serde_json::json!({"max_devices": 9}),
            StatusCode::UNPROCESSABLE_ENTITY,
            "dispositivi",
        ),
        (
            serde_json::json!({"max_devices": "tanti"}),
            StatusCode::UNPROCESSABLE_ENTITY,
            "max_devices",
        ),
        // Il «dopo» è un follow-me dalla migrazione 8: nella v1
        // `mobile_delay` non esiste più ed è un campo sconosciuto (il `field`
        // dei campi sconosciuti non si asserisce, Ruling P16).
        (
            serde_json::json!({"max_devices": 1, "mobile_number": "0331234567", "mobile_delay": 3}),
            StatusCode::UNPROCESSABLE_ENTITY,
            "non è valido",
        ),
        (
            serde_json::json!({"max_devices": 1, "mobile_number": "0331234567", "mobile_delay": 20}),
            StatusCode::UNPROCESSABLE_ENTITY,
            "non è valido",
        ),
        (
            serde_json::json!({"max_devices": 1, "mobile_number": "0331234567", "mobile_delay": "presto"}),
            StatusCode::UNPROCESSABLE_ENTITY,
            "non è valido",
        ),
        (
            serde_json::json!({"max_devices": 1, "mobile_number": "numero sbagliato"}),
            StatusCode::UNPROCESSABLE_ENTITY,
            "",
        ),
        (
            serde_json::json!({"max_devices": 1, "hot_desk": "forse"}),
            StatusCode::UNPROCESSABLE_ENTITY,
            "hot_desk",
        ),
        (
            serde_json::json!({"max_devices": 1, "class_of_service": "inesistente"}),
            StatusCode::UNPROCESSABLE_ENTITY,
            "inesistente",
        ),
        (
            serde_json::json!({"max_devices": 2, "hot_desk": true}),
            StatusCode::UNPROCESSABLE_ENTITY,
            "postazione condivisa",
        ),
    ] {
        let (got, message) = send(
            &router,
            "PATCH",
            "/api/v1/extensions/100",
            Some(&cookie),
            Some(&options(body.clone())),
        )
        .await;
        assert_eq!(got, status, "{body}: {message}");
        assert!(!message.is_empty(), "{body}: messaggio atteso");
        assert!(message.contains(needle), "{body}: {message}");
    }

    // PIN non valido: il messaggio non riporta il valore.
    let (status, message) = send(
        &router,
        "PUT",
        "/api/v1/extensions/100/pin",
        Some(&cookie),
        Some(r#"{"pin": "12a4"}"#),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(!message.contains("12a4"), "{message}");
    assert!(message.contains("PIN"), "{message}");
    // Postazione: niente PIN.
    let (status, message) = send(
        &router,
        "PUT",
        "/api/v1/extensions/200/pin",
        Some(&cookie),
        Some(r#"{"pin": "1234"}"#),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{message}");
    assert!(message.contains("postazione"), "{message}");
    // Numero con lettere: 422 anche se l'interno non esiste.
    let (status, _) = send(
        &router,
        "PUT",
        "/api/v1/extensions/mario/pin",
        Some(&cookie),
        Some(r#"{"pin": "1234"}"#),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    // Interno inesistente di sole cifre: 404.
    let one_device = options(serde_json::json!({"max_devices": 1}));
    for (method, uri, body) in [
        (
            "PUT",
            "/api/v1/extensions/999/pin",
            Some(r#"{"pin": "1234"}"#),
        ),
        ("DELETE", "/api/v1/extensions/999/pin", None),
        ("PATCH", "/api/v1/extensions/999", Some(one_device.as_str())),
    ] {
        let (status, _) = send(&router, method, uri, Some(&cookie), body).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{method} {uri}");
    }
    // Con il PIN impostato l'interno non diventa postazione.
    let (status, _) = send(
        &router,
        "PUT",
        "/api/v1/extensions/100/pin",
        Some(&cookie),
        Some(r#"{"pin": "1234"}"#),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, message) = send(
        &router,
        "PATCH",
        "/api/v1/extensions/100",
        Some(&cookie),
        Some(&options(
            serde_json::json!({"max_devices": 1, "hot_desk": true}),
        )),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{message}");
    assert!(message.contains("PIN"), "{message}");
}

/// R13: il permesso `*77` dalla REST, con `Extensions: Scrittura`, nel solo
/// tenant della sessione; senza il campo resta com'è.
#[tokio::test]
async fn the_recording_permission_is_set_from_rest() {
    let tmp = tempfile::tempdir().unwrap();
    let mongo = common::start().await;
    let state = state(&mongo, tmp.path(), None).await;
    setup_tenant(&state, "acme", "writer", write_extensions()).await;
    setup_tenant(&state, "beta", "other", write_extensions()).await;
    let acme = TenantSlug::parse("acme").unwrap();
    state
        .mongo
        .tenant(&acme)
        .collection::<Role>("roles")
        .insert_one(Role {
            slug: "reader-role".to_string(),
            name: "Reader".to_string(),
            description: None,
            priority: 10,
            is_system: false,
            grants: vec![GrantEntry {
                module: Module::Extensions,
                level: Level::Lettura,
            }],
        })
        .await
        .unwrap();
    assign_roles(
        &state.mongo,
        &acme,
        "reader",
        vec!["reader-role".to_string()],
    )
    .await
    .unwrap();
    let beta = state.mongo.tenant(&TenantSlug::parse("beta").unwrap());
    domain::create_extension(&tenant_db(&state), "100", "Mario", "acme")
        .await
        .unwrap();
    domain::create_extension(&beta, "100", "Beta", "beta")
        .await
        .unwrap();
    let writer = login_session_cookie(&state, "acme", "writer").await;
    let reader = login_session_cookie(&state, "acme", "reader").await;
    let router = app(state.clone());
    let form = |flag: serde_json::Value| {
        let mut body =
            serde_json::json!({"class_of_service": null, "max_devices": 1, "hot_desk": false});
        if let (Some(fields), Some(flag)) = (body.as_object_mut(), flag.as_object()) {
            fields.extend(flag.clone());
        }
        options(body)
    };
    let allowed = |db: mongodb::Database| async move {
        domain::find_extension(&db, "100")
            .await
            .unwrap()
            .unwrap()
            .can_record_sounds
    };

    let body = form(serde_json::json!({"can_record_sounds": true}));
    let (status, _) = send(
        &router,
        "PATCH",
        "/api/v1/extensions/100",
        Some(&reader),
        Some(&body),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert!(!allowed(tenant_db(&state)).await);
    // Il tenant viene dalla sessione: chiedere beta con la sessione di acme
    // è rifiutato.
    let request = axum::http::Request::builder()
        .method("PATCH")
        .uri("/api/v1/extensions/100")
        .header(axum::http::header::COOKIE, &writer)
        .header("Yggdrasil-Tenant", "beta")
        .header(axum::http::header::CONTENT_TYPE, JSON)
        .body(axum::body::Body::from(body.clone()))
        .unwrap();
    let status = router.clone().oneshot(request).await.unwrap().status();
    assert_ne!(status, StatusCode::OK);
    assert!(!allowed(beta.clone()).await);

    let (status, text) = send(
        &router,
        "PATCH",
        "/api/v1/extensions/100",
        Some(&writer),
        Some(&body),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    assert!(allowed(tenant_db(&state)).await);
    assert!(!allowed(beta.clone()).await);
    let (_, text) = send(
        &router,
        "GET",
        "/api/v1/extensions/100",
        Some(&reader),
        None,
    )
    .await;
    assert_eq!(json(&text)["can_record_sounds"], true);

    let body = form(serde_json::json!({}));
    let (status, _) = send(
        &router,
        "PATCH",
        "/api/v1/extensions/100",
        Some(&writer),
        Some(&body),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(allowed(tenant_db(&state)).await, "senza il campo resta");
    let body = form(serde_json::json!({"can_record_sounds": "forse"}));
    let (status, _) = send(
        &router,
        "PATCH",
        "/api/v1/extensions/100",
        Some(&writer),
        Some(&body),
    )
    .await;
    assert!(status.is_client_error(), "{status}");
    let body = form(serde_json::json!({"can_record_sounds": false}));
    let (status, _) = send(
        &router,
        "PATCH",
        "/api/v1/extensions/100",
        Some(&writer),
        Some(&body),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(!allowed(tenant_db(&state)).await);
}

#[tokio::test]
async fn extension_writes_and_hot_desks_need_extensions_write() {
    let tmp = tempfile::tempdir().unwrap();
    let mongo = common::start().await;
    let state = state(&mongo, tmp.path(), None).await;
    setup_tenant(
        &state,
        "acme",
        "reader",
        vec![GrantEntry {
            module: Module::Extensions,
            level: Level::Lettura,
        }],
    )
    .await;
    create_desks_and_users(&state).await;
    let cookie = login_session_cookie(&state, "acme", "reader").await;
    let router = app(state.clone());

    let (status, _) = send(&router, "GET", "/api/v1/hot-desks", Some(&cookie), None).await;
    assert_eq!(status, StatusCode::OK);
    let two_devices = options(serde_json::json!({"max_devices": 2}));
    for (method, uri, body) in [
        (
            "PATCH",
            "/api/v1/extensions/100",
            Some(two_devices.as_str()),
        ),
        (
            "PUT",
            "/api/v1/extensions/100/pin",
            Some(r#"{"pin": "1234"}"#),
        ),
        ("DELETE", "/api/v1/extensions/100/pin", None),
        (
            "PUT",
            "/api/v1/hot-desks/200/occupant",
            Some(r#"{"extension": "100"}"#),
        ),
        ("DELETE", "/api/v1/hot-desks/200/occupant", None),
    ] {
        let (status, body) = send(&router, method, uri, Some(&cookie), body).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{method} {uri}");
        assert_eq!(
            json(&body)["error"]["code"],
            "forbidden",
            "{method} {uri}: {body}"
        );
    }
    let (status, _) = send(&router, "GET", "/api/v1/hot-desks", None, None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[test]
fn every_new_extension_endpoint_declares_its_permission() {
    for (route, level) in [
        // Le opzioni sono campi del `PATCH` dell'interno.
        ("PATCH /api/v1/extensions/{number}", Level::Scrittura),
        ("PUT /api/v1/extensions/{number}/pin", Level::Scrittura),
        ("DELETE /api/v1/extensions/{number}/pin", Level::Scrittura),
        ("GET /api/v1/hot-desks", Level::Elenco),
        ("PUT /api/v1/hot-desks/{desk}/occupant", Level::Scrittura),
        ("DELETE /api/v1/hot-desks/{desk}/occupant", Level::Scrittura),
    ] {
        let declaration = inventory::iter::<PermissionDeclaration>()
            .find(|declaration| declaration.route == route)
            .unwrap_or_else(|| panic!("nessuna PermissionDeclaration per {route}"));
        assert_eq!(declaration.module, Module::Extensions, "{route}");
        assert_eq!(declaration.level, level, "{route}");
    }
}

// --- Postazioni dal pannello ---

#[tokio::test]
async fn panel_login_writes_astdb_and_the_mirror() {
    let tmp = tempfile::tempdir().unwrap();
    let mongo = common::start().await;
    let (backend, astdb_state) = start_astdb().await;
    let state = state(&mongo, tmp.path(), Some(backend.clone())).await;
    setup_tenant(&state, "acme", "user-1", write_extensions()).await;
    create_desks_and_users(&state).await;
    let cookie = login_session_cookie(&state, "acme", "user-1").await;
    let router = app(state.clone());

    let (status, body) = send(
        &router,
        "PUT",
        "/api/v1/hot-desks/200/occupant",
        Some(&cookie),
        Some(r#"{"extension": "100"}"#),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        astdb(&astdb_state),
        vec![
            entry("/ygg/acme/at/100", "200"),
            entry("/ygg/acme/hotdesk/200", "100"),
        ]
    );
    assert_eq!(occupant(&state, "200").await.as_deref(), Some("100"));

    let (status, body) = send(&router, "GET", "/api/v1/hot-desks", Some(&cookie), None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        json(&body)["items"],
        serde_json::json!([
            {"desk": "200", "display_name": "Sala A", "occupant": "100", "occupant_name": "Mario"},
            {"desk": "201", "display_name": "Sala B", "occupant": null, "occupant_name": null},
        ])
    );

    let (status, _) = send(
        &router,
        "DELETE",
        "/api/v1/hot-desks/200/occupant",
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert_eq!(astdb(&astdb_state), vec![]);
    assert_eq!(occupant(&state, "200").await, None);
    // Liberare una postazione già libera non è un errore.
    let (status, _) = send(
        &router,
        "DELETE",
        "/api/v1/hot-desks/200/occupant",
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
}

/// Review Focus 4: X entra in A e poi in B (A torna libera); Y entra in B
/// occupata da X (X esce). Stato finale coerente in AstDB e MongoDB.
#[tokio::test]
async fn close_logins_move_the_user_and_replace_the_occupant() {
    let tmp = tempfile::tempdir().unwrap();
    let mongo = common::start().await;
    let (backend, astdb_state) = start_astdb().await;
    let state = state(&mongo, tmp.path(), Some(backend.clone())).await;
    setup_tenant(&state, "acme", "user-1", write_extensions()).await;
    create_desks_and_users(&state).await;
    let cookie = login_session_cookie(&state, "acme", "user-1").await;
    let router = app(state.clone());

    for (desk, user) in [("200", "100"), ("201", "100")] {
        let (status, body) = send(
            &router,
            "PUT",
            &format!("/api/v1/hot-desks/{desk}/occupant"),
            Some(&cookie),
            Some(&format!(r#"{{"extension": "{user}"}}"#)),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
    }
    assert_eq!(
        astdb(&astdb_state),
        vec![
            entry("/ygg/acme/at/100", "201"),
            entry("/ygg/acme/hotdesk/201", "100"),
        ]
    );
    assert_eq!(occupant(&state, "200").await, None);
    assert_eq!(occupant(&state, "201").await.as_deref(), Some("100"));

    let (status, _) = send(
        &router,
        "PUT",
        "/api/v1/hot-desks/201/occupant",
        Some(&cookie),
        Some(r#"{"extension": "101"}"#),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        astdb(&astdb_state),
        vec![
            entry("/ygg/acme/at/101", "201"),
            entry("/ygg/acme/hotdesk/201", "101"),
        ]
    );
    assert_eq!(occupant(&state, "200").await, None);
    assert_eq!(occupant(&state, "201").await.as_deref(), Some("101"));
}

#[tokio::test]
async fn panel_login_validation() {
    let tmp = tempfile::tempdir().unwrap();
    let mongo = common::start().await;
    let (backend, astdb_state) = start_astdb().await;
    let state = state(&mongo, tmp.path(), Some(backend.clone())).await;
    setup_tenant(&state, "acme", "user-1", write_extensions()).await;
    create_desks_and_users(&state).await;
    domain::create_extension(&tenant_db(&state), "mario", "Mario", "acme")
        .await
        .unwrap();
    let cookie = login_session_cookie(&state, "acme", "user-1").await;
    let router = app(state.clone());

    for (uri, body, status, needle) in [
        // Non è una postazione.
        (
            "/api/v1/hot-desks/101/occupant",
            r#"{"extension": "100"}"#,
            StatusCode::UNPROCESSABLE_ENTITY,
            "postazione",
        ),
        // Una postazione non entra in un'altra.
        (
            "/api/v1/hot-desks/200/occupant",
            r#"{"extension": "201"}"#,
            StatusCode::UNPROCESSABLE_ENTITY,
            "postazione",
        ),
        // Numero con lettere.
        (
            "/api/v1/hot-desks/200/occupant",
            r#"{"extension": "mario"}"#,
            StatusCode::UNPROCESSABLE_ENTITY,
            "cifre",
        ),
        // Interno inesistente.
        (
            "/api/v1/hot-desks/200/occupant",
            r#"{"extension": "999"}"#,
            StatusCode::UNPROCESSABLE_ENTITY,
            "999",
        ),
        (
            "/api/v1/hot-desks/200/occupant",
            r#"{"extension": ""}"#,
            StatusCode::UNPROCESSABLE_ENTITY,
            "",
        ),
        // Postazione inesistente.
        (
            "/api/v1/hot-desks/999/occupant",
            r#"{"extension": "100"}"#,
            StatusCode::NOT_FOUND,
            "",
        ),
    ] {
        let (got, message) = send(&router, "PUT", uri, Some(&cookie), Some(body)).await;
        assert_eq!(got, status, "{uri} {body}: {message}");
        assert!(message.contains(needle), "{uri} {body}: {message}");
    }
    let (status, _) = send(
        &router,
        "DELETE",
        "/api/v1/hot-desks/101/occupant",
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(astdb(&astdb_state), vec![]);
}

/// Asterisk non raggiungibile (o backend assente): errore chiaro, nessuno
/// stato scritto nello specchio.
#[tokio::test]
async fn unreachable_asterisk_is_a_clear_error_and_leaves_the_mirror_alone() {
    let tmp = tempfile::tempdir().unwrap();
    let mongo = common::start().await;
    let state = state(&mongo, tmp.path(), Some(unreachable_astdb())).await;
    setup_tenant(&state, "acme", "user-1", write_extensions()).await;
    create_desks_and_users(&state).await;
    let cookie = login_session_cookie(&state, "acme", "user-1").await;
    let router = app(state.clone());

    let (status, message) = send(
        &router,
        "PUT",
        "/api/v1/hot-desks/200/occupant",
        Some(&cookie),
        Some(r#"{"extension": "100"}"#),
    )
    .await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert!(message.contains("Asterisk non raggiungibile"), "{message}");
    assert_eq!(occupant(&state, "200").await, None);

    let mut without = state.clone();
    without.hotdesk = HotDesk::default();
    let router = app(without);
    let (status, message) = send(
        &router,
        "PUT",
        "/api/v1/hot-desks/200/occupant",
        Some(&cookie),
        Some(r#"{"extension": "100"}"#),
    )
    .await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert!(message.contains("Asterisk non raggiungibile"), "{message}");
    assert_eq!(occupant(&state, "200").await, None);
}

/// Review Focus 3: cancellare l'interno occupante o la postazione libera
/// l'occupazione in AstDB e nello specchio.
#[tokio::test]
async fn deleting_the_occupant_or_the_desk_frees_the_occupancy() {
    let tmp = tempfile::tempdir().unwrap();
    let mongo = common::start().await;
    let (backend, astdb_state) = start_astdb().await;
    let state = state(&mongo, tmp.path(), Some(backend.clone())).await;
    setup_tenant(&state, "acme", "user-1", write_extensions()).await;
    create_desks_and_users(&state).await;
    let cookie = login_session_cookie(&state, "acme", "user-1").await;
    let router = app(state.clone());

    for (desk, user) in [("200", "100"), ("201", "101")] {
        let (status, _) = send(
            &router,
            "PUT",
            &format!("/api/v1/hot-desks/{desk}/occupant"),
            Some(&cookie),
            Some(&format!(r#"{{"extension": "{user}"}}"#)),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
    }

    let (status, _) = send(
        &router,
        "DELETE",
        "/api/v1/extensions/100",
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert_eq!(
        astdb(&astdb_state),
        vec![
            entry("/ygg/acme/at/101", "201"),
            entry("/ygg/acme/hotdesk/201", "101"),
        ]
    );
    assert_eq!(occupant(&state, "200").await, None);

    let (status, _) = send(
        &router,
        "DELETE",
        "/api/v1/extensions/201",
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert_eq!(astdb(&astdb_state), vec![]);

    // Il dialplan rigenerato non chiama più l'interno cancellato.
    let conf = std::fs::read_to_string(tmp.path().join("extensions.conf")).unwrap();
    assert!(!conf.contains("PJSIP/acme-100"), "{conf}");
    assert!(!conf.contains("PJSIP/acme-201"), "{conf}");
}

/// Una postazione che smette di esserlo viene liberata anche in AstDB; un
/// interno che diventa postazione esce dalla postazione che occupava.
#[tokio::test]
async fn changing_hot_desk_frees_the_occupancy() {
    let tmp = tempfile::tempdir().unwrap();
    let mongo = common::start().await;
    let (backend, astdb_state) = start_astdb().await;
    let state = state(&mongo, tmp.path(), Some(backend.clone())).await;
    setup_tenant(&state, "acme", "user-1", write_extensions()).await;
    create_desks_and_users(&state).await;
    let cookie = login_session_cookie(&state, "acme", "user-1").await;
    let router = app(state.clone());

    for (desk, user) in [("200", "100"), ("201", "101")] {
        let (status, _) = send(
            &router,
            "PUT",
            &format!("/api/v1/hot-desks/{desk}/occupant"),
            Some(&cookie),
            Some(&format!(r#"{{"extension": "{user}"}}"#)),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
    }
    let (status, body) = send(
        &router,
        "PATCH",
        "/api/v1/extensions/200",
        Some(&cookie),
        Some(&options(
            serde_json::json!({"max_devices": 1, "hot_desk": false}),
        )),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, body) = send(
        &router,
        "PATCH",
        "/api/v1/extensions/101",
        Some(&cookie),
        Some(&options(
            serde_json::json!({"max_devices": 1, "hot_desk": true}),
        )),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(astdb(&astdb_state), vec![]);
    assert_eq!(occupant(&state, "200").await, None);
    assert_eq!(occupant(&state, "201").await, None);
}

// --- Eventi di Asterisk e riallineamento ---

fn userevent(channel: &str, action: &str, desk: &str, user: &str) -> yggdrasil_ari::CallEvent {
    let channel: yggdrasil_ari::AriChannel = serde_json::from_value(serde_json::json!({
        "id": "1700000000.1",
        "name": channel,
        "state": "Up",
    }))
    .unwrap();
    let userevent = BTreeMap::from([
        ("action".to_string(), action.to_string()),
        ("desk".to_string(), desk.to_string()),
        ("user".to_string(), user.to_string()),
    ]);
    yggdrasil_ari::CallEvent::Event {
        at_ms: 1,
        event: yggdrasil_ari::AriCallEvent::ChannelUserevent {
            channel,
            eventname: "YggHotDesk".to_string(),
            userevent,
        },
    }
}

/// Gli eventi `YggHotDesk` del dialplan aggiornano lo specchio e arrivano
/// comunque al registro chiamate.
#[tokio::test]
async fn hot_desk_events_update_the_mirror_and_are_forwarded() {
    let tmp = tempfile::tempdir().unwrap();
    let mongo = common::start().await;
    let state = state(&mongo, tmp.path(), None).await;
    setup_tenant(&state, "acme", "user-1", write_extensions()).await;
    create_desks_and_users(&state).await;

    let (events_tx, events_rx) = tokio::sync::mpsc::unbounded_channel();
    let (forward_tx, mut forward_rx) = tokio::sync::mpsc::unbounded_channel();
    let shutdown = tokio_util::sync::CancellationToken::new();
    let stop = shutdown.clone();
    let task = tokio::spawn(hotdesk::run_hotdesk_events(
        state.mongo.clone(),
        HotDesk::default(),
        events_rx,
        forward_tx,
        async move { stop.cancelled().await },
    ));

    // 100 entra in 200, poi in 201 (il dialplan emette prima il logout da
    // 200); 101 entra in 201 (logout di 100); un PIN sbagliato non cambia
    // niente.
    let sequence = [
        ("PJSIP/acme-200-00000001", "login", "200", "100"),
        ("PJSIP/acme-201-00000002", "logout", "200", "100"),
        ("PJSIP/acme-201-00000002", "login", "201", "100"),
        ("PJSIP/acme-201-00000003", "logout", "201", "100"),
        ("PJSIP/acme-201-00000003", "login", "201", "101"),
        ("PJSIP/acme-200-00000004", "denied", "200", "55"),
    ];
    for (channel, action, desk, user) in sequence {
        events_tx
            .send(userevent(channel, action, desk, user))
            .unwrap();
    }
    for _ in sequence {
        let forwarded = tokio::time::timeout(std::time::Duration::from_secs(5), forward_rx.recv())
            .await
            .unwrap()
            .unwrap();
        assert!(matches!(
            forwarded,
            yggdrasil_ari::CallEvent::Event {
                event: yggdrasil_ari::AriCallEvent::ChannelUserevent { .. },
                ..
            }
        ));
    }
    // Lo specchio è aggiornato prima dell'evento successivo: attesa breve
    // per l'ultimo.
    let mut settled = false;
    for _ in 0..50 {
        if occupant(&state, "201").await.as_deref() == Some("101") {
            settled = true;
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert!(settled);
    assert_eq!(occupant(&state, "200").await, None);

    // Logout su 201 da *12.
    events_tx
        .send(userevent("PJSIP/acme-201-00000005", "logout", "201", "101"))
        .unwrap();
    forward_rx.recv().await.unwrap();
    let mut cleared = false;
    for _ in 0..50 {
        if occupant(&state, "201").await.is_none() {
            cleared = true;
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert!(cleared);

    shutdown.cancel();
    task.await.unwrap();
}

#[test]
fn hot_desk_events_are_parsed_and_validated() {
    let fields = |action: &str, desk: &str, user: &str| {
        BTreeMap::from([
            ("action".to_string(), action.to_string()),
            ("desk".to_string(), desk.to_string()),
            ("user".to_string(), user.to_string()),
        ])
    };
    assert_eq!(
        HotDeskEvent::from_userevent("YggHotDesk", &fields("login", "200", "100")),
        Some(HotDeskEvent::Login {
            desk: "200".to_string(),
            user: "100".to_string()
        })
    );
    assert_eq!(
        HotDeskEvent::from_userevent("YggHotDesk", &fields("logout", "200", "100")),
        Some(HotDeskEvent::Logout {
            desk: "200".to_string(),
            user: "100".to_string()
        })
    );
    for (name, action, desk, user) in [
        ("YggHotDesk", "denied", "200", "55"),
        ("YggStep", "login", "200", "100"),
        ("YggHotDesk", "login", "", "100"),
        ("YggHotDesk", "login", "200", ""),
        ("YggHotDesk", "login", "20 0", "100"),
        ("YggHotDesk", "login", "200", "1-00"),
    ] {
        assert_eq!(
            HotDeskEvent::from_userevent(name, &fields(action, desk, user)),
            None,
            "{name} {action} {desk} {user}"
        );
    }
}

/// All'avvio (e a ogni riconnessione ad ARI) lo specchio si riallinea da
/// AstDB: valori non validi o di interni che non possono occupare la
/// postazione contano come postazione libera.
#[tokio::test]
async fn reconcile_rebuilds_the_mirror_from_astdb() {
    let tmp = tempfile::tempdir().unwrap();
    let mongo = common::start().await;
    let (backend, astdb_state) = start_astdb().await;
    let state = state(&mongo, tmp.path(), Some(backend.clone())).await;
    setup_tenant(&state, "acme", "user-1", write_extensions()).await;
    create_desks_and_users(&state).await;
    let db = tenant_db(&state);
    domain::create_extension(&db, "202", "Sala C", "acme")
        .await
        .unwrap();
    domain::set_extension_options(&db, "202", None, 1, None, true)
        .await
        .unwrap();
    // Specchio vecchio: 200 occupata da 100, 201 da 101.
    for (desk, user) in [("200", "100"), ("201", "101")] {
        db.collection::<mongodb::bson::Document>("extensions")
            .update_one(
                mongodb::bson::doc! { "_id": desk },
                mongodb::bson::doc! { "$set": { "occupant": user } },
            )
            .await
            .unwrap();
    }
    {
        let mut astdb = astdb_state.lock().unwrap();
        astdb.insert("/ygg/acme/hotdesk/200".into(), "101".into());
        astdb.insert("/ygg/acme/at/101".into(), "200".into());
        // Occupante inesistente e una postazione come occupante.
        astdb.insert("/ygg/acme/hotdesk/201".into(), "999".into());
        astdb.insert("/ygg/acme/hotdesk/202".into(), "200".into());
        // `at` che non si incrocia con `hotdesk`.
        astdb.insert("/ygg/acme/at/100".into(), "201".into());
    }

    hotdesk::reconcile_hotdesk(&state.mongo, &state.hotdesk)
        .await
        .unwrap();

    assert_eq!(occupant(&state, "200").await.as_deref(), Some("101"));
    assert_eq!(occupant(&state, "201").await, None);
    assert_eq!(occupant(&state, "202").await, None);
    // Al primo riallineamento le chiavi orfane restano (un `*11` potrebbe
    // essere a metà); al secondo, ancora orfane, sono cancellate.
    assert_eq!(astdb(&astdb_state).len(), 5);
    hotdesk::reconcile_hotdesk(&state.mongo, &state.hotdesk)
        .await
        .unwrap();
    assert_eq!(
        astdb(&astdb_state),
        vec![
            entry("/ygg/acme/at/101", "200"),
            entry("/ygg/acme/hotdesk/200", "101"),
        ]
    );

    // Con Asterisk irraggiungibile il riallineamento fallisce senza toccare
    // lo specchio.
    let down = HotDesk::new(Some(unreachable_astdb()));
    assert!(
        hotdesk::reconcile_hotdesk(&state.mongo, &down)
            .await
            .is_err()
    );
    assert_eq!(occupant(&state, "200").await.as_deref(), Some("101"));
}

/// Dubbio 2: una chiave orfana si cancella solo se lo è in due
/// riallineamenti consecutivi con lo stesso valore. Un `*11` che scrive
/// `hotdesk` e poi `at` non viene rotto da un riallineamento caduto fra le
/// due scritture.
#[tokio::test]
async fn orphans_are_deleted_only_when_seen_twice() {
    let tmp = tempfile::tempdir().unwrap();
    let mongo = common::start().await;
    let (backend, astdb_state) = start_astdb().await;
    let state = state(&mongo, tmp.path(), Some(backend.clone())).await;
    setup_tenant(&state, "acme", "user-1", write_extensions()).await;
    create_desks_and_users(&state).await;

    // `*11` di 100 su 200 a metà: `hotdesk` scritto, `at` non ancora.
    astdb_state
        .lock()
        .unwrap()
        .insert("/ygg/acme/hotdesk/200".into(), "100".into());
    hotdesk::reconcile_hotdesk(&state.mongo, &state.hotdesk)
        .await
        .unwrap();
    assert_eq!(
        astdb(&astdb_state),
        vec![entry("/ygg/acme/hotdesk/200", "100")]
    );
    assert_eq!(occupant(&state, "200").await, None);

    // Il dialplan completa l'accesso: al riallineamento seguente la coppia è
    // valida e resta.
    astdb_state
        .lock()
        .unwrap()
        .insert("/ygg/acme/at/100".into(), "200".into());
    hotdesk::reconcile_hotdesk(&state.mongo, &state.hotdesk)
        .await
        .unwrap();
    assert_eq!(astdb(&astdb_state).len(), 2);
    assert_eq!(occupant(&state, "200").await.as_deref(), Some("100"));

    // Un orfano che cambia valore fra due riallineamenti ricomincia da capo.
    {
        let mut astdb = astdb_state.lock().unwrap();
        astdb.clear();
        astdb.insert("/ygg/acme/hotdesk/201".into(), "100".into());
    }
    hotdesk::reconcile_hotdesk(&state.mongo, &state.hotdesk)
        .await
        .unwrap();
    astdb_state
        .lock()
        .unwrap()
        .insert("/ygg/acme/hotdesk/201".into(), "101".into());
    hotdesk::reconcile_hotdesk(&state.mongo, &state.hotdesk)
        .await
        .unwrap();
    assert_eq!(
        astdb(&astdb_state),
        vec![entry("/ygg/acme/hotdesk/201", "101")]
    );
    hotdesk::reconcile_hotdesk(&state.mongo, &state.hotdesk)
        .await
        .unwrap();
    assert_eq!(astdb(&astdb_state), vec![]);
}

/// `ARI Connected` (avvio o riconnessione) fa partire il riallineamento.
#[tokio::test]
async fn ari_connection_triggers_the_reconcile() {
    let tmp = tempfile::tempdir().unwrap();
    let mongo = common::start().await;
    let (backend, astdb_state) = start_astdb().await;
    let state = state(&mongo, tmp.path(), Some(backend.clone())).await;
    setup_tenant(&state, "acme", "user-1", write_extensions()).await;
    create_desks_and_users(&state).await;
    {
        let mut astdb = astdb_state.lock().unwrap();
        astdb.insert("/ygg/acme/hotdesk/201".into(), "100".into());
        astdb.insert("/ygg/acme/at/100".into(), "201".into());
    }

    let (events_tx, events_rx) = tokio::sync::mpsc::unbounded_channel();
    let (forward_tx, mut forward_rx) = tokio::sync::mpsc::unbounded_channel();
    let shutdown = tokio_util::sync::CancellationToken::new();
    let stop = shutdown.clone();
    let task = tokio::spawn(hotdesk::run_hotdesk_events(
        state.mongo.clone(),
        state.hotdesk.clone(),
        events_rx,
        forward_tx,
        async move { stop.cancelled().await },
    ));
    events_tx
        .send(yggdrasil_ari::CallEvent::Connected { channels: vec![] })
        .unwrap();
    assert!(matches!(
        forward_rx.recv().await.unwrap(),
        yggdrasil_ari::CallEvent::Connected { .. }
    ));
    let mut settled = false;
    for _ in 0..50 {
        if occupant(&state, "201").await.as_deref() == Some("100") {
            settled = true;
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert!(settled);
    shutdown.cancel();
    task.await.unwrap();
}

// --- Giro di correzioni: concorrenza, guasti, tenant, inoltro ---

/// I1: due accessi in parallelo di X in A e in B lasciano X in una sola
/// postazione, con `at` e `hotdesk` che si incrociano e lo specchio uguale.
#[tokio::test]
async fn concurrent_logins_of_the_same_user_stay_consistent() {
    let tmp = tempfile::tempdir().unwrap();
    let mongo = common::start().await;
    let (backend, astdb_state) = start_astdb().await;
    let state = state(&mongo, tmp.path(), Some(backend.clone())).await;
    setup_tenant(&state, "acme", "user-1", write_extensions()).await;
    create_desks_and_users(&state).await;
    let cookie = login_session_cookie(&state, "acme", "user-1").await;
    let router = app(state.clone());

    for _ in 0..5 {
        let (a, b) = tokio::join!(
            send(
                &router,
                "PUT",
                "/api/v1/hot-desks/200/occupant",
                Some(&cookie),
                Some(r#"{"extension": "100"}"#)
            ),
            send(
                &router,
                "PUT",
                "/api/v1/hot-desks/201/occupant",
                Some(&cookie),
                Some(r#"{"extension": "100"}"#)
            ),
        );
        assert_eq!(a.0, StatusCode::OK, "{}", a.1);
        assert_eq!(b.0, StatusCode::OK, "{}", b.1);

        let entries = astdb(&astdb_state);
        let desks: Vec<String> = entries
            .iter()
            .filter(|(k, v)| k.starts_with("/ygg/acme/hotdesk/") && v == "100")
            .map(|(k, _)| k.trim_start_matches("/ygg/acme/hotdesk/").to_string())
            .collect();
        assert_eq!(desks.len(), 1, "{entries:?}");
        assert!(
            entries.contains(&entry("/ygg/acme/at/100", &desks[0])),
            "{entries:?}"
        );
        let expected = |desk: &str| (desks[0] == desk).then(|| "100".to_string());
        assert_eq!(occupant(&state, "200").await, expected("200"));
        assert_eq!(occupant(&state, "201").await, expected("201"));
    }
}

/// I2 e M11: Asterisk che non risponde dopo la prima scrittura. L'errore è chiaro e il
/// tenant si riallinea subito da AstDB: nessuna chiave a metà, specchio
/// uguale ad AstDB.
#[tokio::test]
async fn astdb_failing_mid_login_is_reconciled_right_away() {
    let tmp = tempfile::tempdir().unwrap();
    let mongo = common::start().await;
    let (backend, astdb_state, failure) = start_astdb_with_failure().await;
    let state = state(&mongo, tmp.path(), Some(backend.clone())).await;
    setup_tenant(&state, "acme", "user-1", write_extensions()).await;
    create_desks_and_users(&state).await;
    let cookie = login_session_cookie(&state, "acme", "user-1").await;
    let router = app(state.clone());

    let (status, _) = send(
        &router,
        "PUT",
        "/api/v1/hot-desks/200/occupant",
        Some(&cookie),
        Some(r#"{"extension": "101"}"#),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(occupant(&state, "200").await.as_deref(), Some("101"));

    // 100 entra in 200 occupata da 101: 1 DBGet hotdesk/200, 2 DBGet at/100,
    // 3 DBGet at/101, 4 DBDel at/101 (eseguita), 5 DBPut at/100 (fallisce).
    failure.fail_at(5);
    let (status, message) = send(
        &router,
        "PUT",
        "/api/v1/hot-desks/200/occupant",
        Some(&cookie),
        Some(r#"{"extension": "100"}"#),
    )
    .await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert!(message.contains("Asterisk non raggiungibile"), "{message}");
    assert!(!message.contains("non è cambiata"), "{message}");

    // `hotdesk/200=101` senza `at/101` non è un'occupazione valida: il
    // riallineamento subito dopo l'errore libera la postazione nello
    // specchio; la chiave orfana sparisce al riallineamento seguente.
    assert_eq!(occupant(&state, "200").await, None);
    assert_eq!(
        astdb(&astdb_state),
        vec![entry("/ygg/acme/hotdesk/200", "101")]
    );
    hotdesk::reconcile_hotdesk(&state.mongo, &state.hotdesk)
        .await
        .unwrap();
    assert_eq!(astdb(&astdb_state), vec![]);
}

/// M11: due tenant con lo stesso numero di postazione restano separati, dal
/// pannello e dagli eventi.
#[tokio::test]
async fn tenants_with_the_same_desk_number_stay_separate() {
    let tmp = tempfile::tempdir().unwrap();
    let mongo = common::start().await;
    let (backend, astdb_state) = start_astdb().await;
    let state = state(&mongo, tmp.path(), Some(backend.clone())).await;
    setup_tenant(&state, "acme", "user-1", write_extensions()).await;
    create_desks_and_users(&state).await;
    setup_tenant(&state, "acme-two", "user-2", write_extensions()).await;
    let two = state.mongo.tenant(&TenantSlug::parse("acme-two").unwrap());
    for (number, name) in [("100", "Anna"), ("200", "Sala")] {
        domain::create_extension(&two, number, name, "acme-two")
            .await
            .unwrap();
    }
    domain::set_extension_options(&two, "200", None, 1, None, true)
        .await
        .unwrap();
    let occupant_two = || async {
        domain::find_extension(&two, "200")
            .await
            .unwrap()
            .and_then(|extension: Extension| extension.occupant)
    };
    let cookie = login_session_cookie(&state, "acme", "user-1").await;
    let router = app(state.clone());

    let (status, _) = send(
        &router,
        "PUT",
        "/api/v1/hot-desks/200/occupant",
        Some(&cookie),
        Some(r#"{"extension": "100"}"#),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        astdb(&astdb_state),
        vec![
            entry("/ygg/acme/at/100", "200"),
            entry("/ygg/acme/hotdesk/200", "100"),
        ]
    );
    assert_eq!(occupant_two().await, None);

    // Un evento dal telefono di `acme-two` tocca solo `acme-two`.
    let (events_tx, events_rx) = tokio::sync::mpsc::unbounded_channel();
    let (forward_tx, mut forward_rx) = tokio::sync::mpsc::unbounded_channel();
    let shutdown = tokio_util::sync::CancellationToken::new();
    let stop = shutdown.clone();
    let task = tokio::spawn(hotdesk::run_hotdesk_events(
        state.mongo.clone(),
        HotDesk::default(),
        events_rx,
        forward_tx,
        async move { stop.cancelled().await },
    ));
    events_tx
        .send(userevent(
            "PJSIP/acme-two-200-00000001",
            "login",
            "200",
            "100",
        ))
        .unwrap();
    forward_rx.recv().await.unwrap();
    let mut settled = false;
    for _ in 0..50 {
        if occupant_two().await.as_deref() == Some("100") {
            settled = true;
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert!(settled);
    assert_eq!(occupant(&state, "200").await.as_deref(), Some("100"));
    events_tx
        .send(userevent(
            "PJSIP/acme-two-200-00000002",
            "logout",
            "200",
            "100",
        ))
        .unwrap();
    forward_rx.recv().await.unwrap();
    let mut cleared = false;
    for _ in 0..50 {
        if occupant_two().await.is_none() {
            cleared = true;
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert!(cleared);
    assert_eq!(occupant(&state, "200").await.as_deref(), Some("100"));
    shutdown.cancel();
    task.await.unwrap();
}

fn channel_event(id: &str) -> yggdrasil_ari::CallEvent {
    let channel: yggdrasil_ari::AriChannel = serde_json::from_value(serde_json::json!({
        "id": id,
        "name": "PJSIP/acme-100-00000001",
        "state": "Ring",
    }))
    .unwrap();
    yggdrasil_ari::CallEvent::Event {
        at_ms: 1,
        event: yggdrasil_ari::AriCallEvent::ChannelStateChange(channel),
    }
}

fn event_id(event: &yggdrasil_ari::CallEvent) -> String {
    match event {
        yggdrasil_ari::CallEvent::Event {
            event: yggdrasil_ari::AriCallEvent::ChannelStateChange(channel),
            ..
        } => channel.id.clone(),
        yggdrasil_ari::CallEvent::Disconnected => "disconnected".to_string(),
        other => format!("{other:?}"),
    }
}

/// M3 e M11: gli altri eventi arrivano al registro chiamate invariati e in
/// ordine; allo spegnimento quelli rimasti in coda sono inoltrati prima di
/// uscire.
#[tokio::test]
async fn other_events_are_forwarded_in_order_also_at_shutdown() {
    let tmp = tempfile::tempdir().unwrap();
    let mongo = common::start().await;
    let state = state(&mongo, tmp.path(), None).await;

    let (events_tx, events_rx) = tokio::sync::mpsc::unbounded_channel();
    let (forward_tx, mut forward_rx) = tokio::sync::mpsc::unbounded_channel();
    // Spegnimento già chiesto: tutto ciò che è in coda va comunque inoltrato.
    for n in 0..200 {
        events_tx.send(channel_event(&format!("c{n}"))).unwrap();
    }
    events_tx
        .send(yggdrasil_ari::CallEvent::Disconnected)
        .unwrap();
    hotdesk::run_hotdesk_events(
        state.mongo.clone(),
        HotDesk::default(),
        events_rx,
        forward_tx,
        async {},
    )
    .await;

    let mut forwarded = Vec::new();
    while let Ok(event) = forward_rx.try_recv() {
        forwarded.push(event_id(&event));
    }
    let mut expected: Vec<String> = (0..200).map(|n| format!("c{n}")).collect();
    expected.push("disconnected".to_string());
    assert_eq!(forwarded, expected);
}

/// M6: alla creazione di un interno in un tenant con postazioni le chiavi
/// rimaste in AstDB con il suo numero sono cancellate.
#[tokio::test]
async fn creating_an_extension_clears_stale_astdb_keys() {
    let tmp = tempfile::tempdir().unwrap();
    let mongo = common::start().await;
    let (backend, astdb_state) = start_astdb().await;
    let state = state(&mongo, tmp.path(), Some(backend.clone())).await;
    setup_tenant(&state, "acme", "user-1", write_extensions()).await;
    create_desks_and_users(&state).await;
    astdb_state
        .lock()
        .unwrap()
        .insert("/ygg/acme/at/300".into(), "200".into());
    let cookie = login_session_cookie(&state, "acme", "user-1").await;
    let router = app(state.clone());

    let (status, body) = send(
        &router,
        "POST",
        "/api/v1/extensions",
        Some(&cookie),
        Some(r#"{"number": "300", "display_name": "Nuovo"}"#),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert_eq!(astdb(&astdb_state), vec![]);
}

// --- Giro 3: elenchi troncati, rilettura, isteresi, tutti i tenant ---

fn put_keys(db: &AstDbMap, entries: &[(&str, &str)]) {
    let mut db = db.lock().unwrap();
    for (key, value) in entries {
        db.insert((*key).to_string(), (*value).to_string());
    }
}

/// I-1: se un `tree` fallisce (elenco troncato dal dialplan) il
/// riallineamento si ferma senza cancellare nulla, anche le chiavi già viste
/// orfane.
#[tokio::test]
async fn a_failing_tree_never_deletes() {
    let tmp = tempfile::tempdir().unwrap();
    let mongo = common::start().await;
    let (backend, astdb_state, _, hooks) = start_astdb_with_hooks().await;
    let state = state(&mongo, tmp.path(), Some(backend.clone())).await;
    setup_tenant(&state, "acme", "user-1", write_extensions()).await;
    create_desks_and_users(&state).await;
    put_keys(
        &astdb_state,
        &[
            ("/ygg/acme/hotdesk/200", "100"),
            ("/ygg/acme/at/100", "200"),
            ("/ygg/acme/hotdesk/201", "999"),
        ],
    );
    hotdesk::reconcile_hotdesk(&state.mongo, &state.hotdesk)
        .await
        .unwrap();
    assert_eq!(astdb(&astdb_state).len(), 3);
    assert_eq!(occupant(&state, "200").await.as_deref(), Some("100"));

    // Seconda passata con l'elenco di `at` troncato: errore, nulla
    // cancellato, specchio invariato.
    *hooks.tree_fails.lock().unwrap() = Some("ygg/acme/at".to_string());
    assert!(
        hotdesk::reconcile_hotdesk(&state.mongo, &state.hotdesk)
            .await
            .is_err()
    );
    assert_eq!(astdb(&astdb_state).len(), 3);
    assert_eq!(occupant(&state, "200").await.as_deref(), Some("100"));
}

/// M1: prima di cancellare un orfano lo si rilegge; se il valore è cambiato
/// (il telefono l'ha appena scritto) resta.
#[tokio::test]
async fn an_orphan_that_changed_is_not_deleted() {
    let tmp = tempfile::tempdir().unwrap();
    let mongo = common::start().await;
    let (backend, astdb_state, _, hooks) = start_astdb_with_hooks().await;
    let state = state(&mongo, tmp.path(), Some(backend.clone())).await;
    setup_tenant(&state, "acme", "user-1", write_extensions()).await;
    create_desks_and_users(&state).await;
    put_keys(&astdb_state, &[("/ygg/acme/hotdesk/201", "100")]);
    hotdesk::reconcile_hotdesk(&state.mongo, &state.hotdesk)
        .await
        .unwrap();

    *hooks.change_on_get.lock().unwrap() =
        Some(("/ygg/acme/hotdesk/201".to_string(), "101".to_string()));
    hotdesk::reconcile_hotdesk(&state.mongo, &state.hotdesk)
        .await
        .unwrap();
    assert_eq!(
        astdb(&astdb_state),
        vec![entry("/ygg/acme/hotdesk/201", "101")]
    );
}

/// M2: un errore a metà riallineamento non fa perdere gli orfani già visti:
/// la passata seguente li cancella.
#[tokio::test]
async fn an_error_mid_reconcile_keeps_the_seen_orphans() {
    let tmp = tempfile::tempdir().unwrap();
    let mongo = common::start().await;
    let (backend, astdb_state, failure, _) = start_astdb_with_hooks().await;
    let state = state(&mongo, tmp.path(), Some(backend.clone())).await;
    setup_tenant(&state, "acme", "user-1", write_extensions()).await;
    create_desks_and_users(&state).await;
    put_keys(&astdb_state, &[("/ygg/acme/hotdesk/201", "999")]);
    hotdesk::reconcile_hotdesk(&state.mongo, &state.hotdesk)
        .await
        .unwrap();

    // Seconda passata: 1 tree hotdesk, 2 tree at, 3 delif → fallisce.
    failure.fail_at(3);
    assert!(
        hotdesk::reconcile_hotdesk(&state.mongo, &state.hotdesk)
            .await
            .is_err()
    );
    assert_eq!(astdb(&astdb_state).len(), 1);
    hotdesk::reconcile_hotdesk(&state.mongo, &state.hotdesk)
        .await
        .unwrap();
    assert_eq!(astdb(&astdb_state), vec![]);
}

/// M3: un tenant che fallisce non ferma gli altri; le chiavi di un tenant
/// senza postazioni si puliscono con la stessa isteresi; le voci dei tenant
/// che non esistono più escono dalla memoria degli orfani.
#[tokio::test]
async fn every_tenant_is_reconciled_even_after_an_error() {
    let tmp = tempfile::tempdir().unwrap();
    let mongo = common::start().await;
    let (backend, astdb_state, _, hooks) = start_astdb_with_hooks().await;
    let state = state(&mongo, tmp.path(), Some(backend.clone())).await;
    setup_tenant(&state, "acme", "user-1", write_extensions()).await;
    create_desks_and_users(&state).await;
    // `beta`: nessuna postazione, ma chiavi rimaste in AstDB.
    setup_tenant(&state, "beta", "user-2", write_extensions()).await;
    put_keys(
        &astdb_state,
        &[
            ("/ygg/acme/hotdesk/200", "100"),
            ("/ygg/acme/at/100", "200"),
            ("/ygg/beta/hotdesk/300", "100"),
            ("/ygg/beta/at/100", "300"),
        ],
    );

    *hooks.tree_fails.lock().unwrap() = Some("ygg/acme/".to_string());
    for _ in 0..2 {
        assert!(
            hotdesk::reconcile_hotdesk(&state.mongo, &state.hotdesk)
                .await
                .is_err(),
            "l'errore di acme resta nell'esito"
        );
    }
    // `acme` fermo (nessuna cancellazione, specchio non aggiornato), `beta`
    // pulito alla seconda passata.
    assert_eq!(
        astdb(&astdb_state),
        vec![
            entry("/ygg/acme/at/100", "200"),
            entry("/ygg/acme/hotdesk/200", "100"),
        ]
    );
    assert_eq!(occupant(&state, "200").await, None);

    *hooks.tree_fails.lock().unwrap() = None;
    hotdesk::reconcile_hotdesk(&state.mongo, &state.hotdesk)
        .await
        .unwrap();
    assert_eq!(occupant(&state, "200").await.as_deref(), Some("100"));

    // Un tenant che sparisce esce dalla memoria degli orfani.
    put_keys(&astdb_state, &[("/ygg/beta/at/101", "300")]);
    hotdesk::reconcile_hotdesk(&state.mongo, &state.hotdesk)
        .await
        .unwrap();
    assert_eq!(state.hotdesk.remembered_orphans(), 1);
    state
        .mongo
        .control()
        .collection::<TenantDocument>("tenants")
        .delete_one(mongodb::bson::doc! { "_id": "beta" })
        .await
        .unwrap();
    hotdesk::reconcile_hotdesk(&state.mongo, &state.hotdesk)
        .await
        .unwrap();
    assert_eq!(state.hotdesk.remembered_orphans(), 0);
}

// --- Giro 4: età minima degli orfani, tentativi solo per i tenant falliti ---

/// Con l'età minima vera (60 s) due riallineamenti ravvicinati non
/// cancellano un orfano: solo il secondo dopo almeno 60 s lo farebbe.
#[tokio::test]
async fn close_reconciles_do_not_mature_orphans() {
    let tmp = tempfile::tempdir().unwrap();
    let mongo = common::start().await;
    let (backend, astdb_state) = start_astdb().await;
    let mut state = state(&mongo, tmp.path(), Some(backend.clone())).await;
    state.hotdesk = HotDesk::new(Some(backend.clone()));
    assert_eq!(
        state.hotdesk.orphan_min_age,
        std::time::Duration::from_secs(60)
    );
    setup_tenant(&state, "acme", "user-1", write_extensions()).await;
    create_desks_and_users(&state).await;
    put_keys(&astdb_state, &[("/ygg/acme/hotdesk/201", "999")]);
    for _ in 0..3 {
        hotdesk::reconcile_hotdesk(&state.mongo, &state.hotdesk)
            .await
            .unwrap();
    }
    assert_eq!(astdb(&astdb_state).len(), 1);
    assert_eq!(state.hotdesk.remembered_orphans(), 1);
}

/// Dopo una connessione ad ARI i tentativi ripetuti rifanno solo i tenant
/// falliti: gli altri sono letti una volta sola.
#[tokio::test]
async fn retries_after_a_connection_redo_only_the_failed_tenants() {
    let tmp = tempfile::tempdir().unwrap();
    let mongo = common::start().await;
    let (backend, _, _, hooks) = start_astdb_with_hooks().await;
    let state = state(&mongo, tmp.path(), Some(backend.clone())).await;
    setup_tenant(&state, "acme", "user-1", write_extensions()).await;
    create_desks_and_users(&state).await;
    setup_tenant(&state, "beta", "user-2", write_extensions()).await;
    *hooks.tree_fails.lock().unwrap() = Some("ygg/acme/".to_string());

    let (events_tx, events_rx) = tokio::sync::mpsc::unbounded_channel();
    let (forward_tx, mut forward_rx) = tokio::sync::mpsc::unbounded_channel();
    let shutdown = tokio_util::sync::CancellationToken::new();
    let stop = shutdown.clone();
    let task = tokio::spawn(hotdesk::run_hotdesk_events(
        state.mongo.clone(),
        state.hotdesk.clone(),
        events_rx,
        forward_tx,
        async move { stop.cancelled().await },
    ));
    events_tx
        .send(yggdrasil_ari::CallEvent::Connected { channels: vec![] })
        .unwrap();
    forward_rx.recv().await.unwrap();
    // Primo passaggio e un nuovo tentativo dopo 2 s.
    let mut retried = false;
    for _ in 0..80 {
        let acme = hooks
            .trees
            .lock()
            .unwrap()
            .iter()
            .filter(|family| family.starts_with("ygg/acme/"))
            .count();
        if acme >= 2 {
            retried = true;
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert!(retried, "{:?}", hooks.trees.lock().unwrap());
    let trees = hooks.trees.lock().unwrap().clone();
    assert_eq!(
        trees
            .iter()
            .filter(|family| family.starts_with("ygg/beta/"))
            .count(),
        2,
        "beta letto in una sola passata (hotdesk e at): {trees:?}"
    );
    shutdown.cancel();
    task.await.unwrap();
}
