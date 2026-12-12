//! Servizi e REST di audio, IVR, ring group, operatori delle code e
//! follow-me (Fase 2 pezzo 3, Task 7). Asterisk è un finto in memoria dietro
//! `AstDb` e `RecorderAri`: i context di controllo veri sono provati nei test
//! di `yggdrasil-telephony` e `yggdrasil-ari`.

use crate::common;

use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};
use tower::ServiceExt;
use yggdrasil_acl::{GrantEntry, Level, Module, Role, assign_roles};
use yggdrasil_ari::{QueueMemberState, QueueOp, QueueState, StasisEvent};
use yggdrasil_db::{TenantDocument, TenantSlug, TenantStatus};
use yggdrasil_server::services::astdb::{AstDb, AstDbFuture, HotDesk};
use yggdrasil_server::services::{follow_me, queue_agents, queues, sounds};
use yggdrasil_server::sound_recorder::{self, RecorderAri, RecorderContext};
use yggdrasil_server::{AppState, TenantContext};
use yggdrasil_telephony::extension as extension_domain;
use yggdrasil_telephony::follow_me::{FollowMe, FollowMeStep, set_follow_me};
use yggdrasil_telephony::queue::{self as queue_domain, QueueAgentCopy, QueueStrategy};
use yggdrasil_telephony::route::{Destination, DestinationKind};
use yggdrasil_telephony::sound::{SoundOrigin, create_sound, find_sound};

const MP3: &[u8] =
    include_bytes!("../../../yggdrasil-telephony/tests/fixtures/sounds/tone-44k-stereo-1s.mp3");

/// WAV PCM 16 bit mono da `frames` campioni.
fn wav(rate: u32, frames: usize) -> Vec<u8> {
    let data: Vec<u8> = (0..frames)
        .flat_map(|i| (((i % 64) as i16 - 32) * 256).to_le_bytes())
        .collect();
    let mut out = Vec::new();
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data.len() as u32).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&rate.to_le_bytes());
    out.extend_from_slice(&(rate * 2).to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&(data.len() as u32).to_le_bytes());
    out.extend_from_slice(&data);
    out
}

/// Asterisk finto: AstDB e membri delle code in memoria.
#[derive(Default)]
struct Fake {
    db: Mutex<BTreeMap<String, String>>,
    members: Mutex<BTreeMap<String, BTreeMap<String, bool>>>,
    missing_queues: Mutex<BTreeSet<String>>,
    ops: Mutex<Vec<String>>,
    /// Interni per cui `Remove` fallisce.
    failing_removes: Mutex<BTreeSet<String>>,
    /// Scrittura che avviene subito dopo una lettura di `tree` (un `*21`).
    after_tree: Mutex<Option<(String, String)>>,
    /// `del` fallisce (Asterisk irraggiungibile).
    failing_del: Mutex<bool>,
    /// `follow_me_seed` fallisce (Asterisk irraggiungibile).
    failing_seed: Mutex<bool>,
}

impl Fake {
    fn value(&self, key: &str) -> Option<String> {
        self.db.lock().unwrap().get(key).cloned()
    }

    fn set(&self, key: &str, value: &str) {
        self.db
            .lock()
            .unwrap()
            .insert(key.to_string(), value.to_string());
    }

    fn join(&self, queue: &str, extension: &str, paused: bool) {
        self.members
            .lock()
            .unwrap()
            .entry(queue.to_string())
            .or_default()
            .insert(extension.to_string(), paused);
    }

    fn member(&self, queue: &str, extension: &str) -> Option<bool> {
        self.members
            .lock()
            .unwrap()
            .get(queue)
            .and_then(|members| members.get(extension).copied())
    }

    fn ops(&self) -> Vec<String> {
        self.ops.lock().unwrap().clone()
    }
}

impl AstDb for Fake {
    fn get<'a>(&'a self, family: &'a str, key: &'a str) -> AstDbFuture<'a, Option<String>> {
        Box::pin(async move { Ok(self.value(&format!("{family}/{key}"))) })
    }

    fn put<'a>(&'a self, family: &'a str, key: &'a str, value: &'a str) -> AstDbFuture<'a, ()> {
        Box::pin(async move {
            self.set(&format!("{family}/{key}"), value);
            Ok(())
        })
    }

    fn del<'a>(&'a self, family: &'a str, key: &'a str) -> AstDbFuture<'a, bool> {
        Box::pin(async move {
            if *self.failing_del.lock().unwrap() {
                return Err(yggdrasil_ari::AstDbError::Timeout);
            }
            Ok(self
                .db
                .lock()
                .unwrap()
                .remove(&format!("{family}/{key}"))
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
            let full = format!("{family}/{key}");
            let mut db = self.db.lock().unwrap();
            if db.get(&full).map(String::as_str) == Some(expected) {
                db.remove(&full);
                return Ok(true);
            }
            Ok(false)
        })
    }

    fn tree<'a>(&'a self, family: &'a str) -> AstDbFuture<'a, Vec<(String, String)>> {
        Box::pin(async move {
            let prefix = format!("{family}/");
            let items: Vec<(String, String)> = self
                .db
                .lock()
                .unwrap()
                .iter()
                .filter_map(|(key, value)| {
                    let key = key.strip_prefix(&prefix)?;
                    (!key.contains('/')).then(|| (key.to_string(), value.clone()))
                })
                .collect();
            if let Some((key, value)) = self.after_tree.lock().unwrap().take() {
                self.set(&key, &value);
            }
            Ok(items)
        })
    }

    fn queue_op<'a>(
        &'a self,
        op: QueueOp,
        slug: &'a str,
        queue: &'a str,
        extension: &'a str,
    ) -> AstDbFuture<'a, String> {
        Box::pin(async move {
            if op == QueueOp::Remove && self.failing_removes.lock().unwrap().contains(extension) {
                return Err(yggdrasil_ari::AstDbError::Failed);
            }
            self.ops
                .lock()
                .unwrap()
                .push(format!("{op:?} {queue} {extension}"));
            let pause_key = format!("ygg/{slug}/qpause/{queue}/{extension}");
            let mut members = self.members.lock().unwrap();
            let entry = members.entry(queue.to_string()).or_default();
            let result = match op {
                QueueOp::Add if entry.contains_key(extension) => "MEMBERALREADY",
                QueueOp::Add => {
                    entry.insert(extension.to_string(), false);
                    self.set(&pause_key, "0");
                    "ADDED"
                }
                QueueOp::Remove => {
                    if entry.remove(extension).is_some() {
                        self.set(&pause_key, "0");
                        "REMOVED"
                    } else {
                        "NOTINQUEUE"
                    }
                }
                QueueOp::Pause | QueueOp::Resume => match entry.get_mut(extension) {
                    Some(paused) => {
                        *paused = op == QueueOp::Pause;
                        self.set(&pause_key, if op == QueueOp::Pause { "1" } else { "0" });
                        if op == QueueOp::Pause {
                            "PAUSED"
                        } else {
                            "UNPAUSED"
                        }
                    }
                    None => "NOTFOUND",
                },
            };
            Ok(result.to_string())
        })
    }

    fn queue_read<'a>(&'a self, _slug: &'a str, queue: &'a str) -> AstDbFuture<'a, QueueState> {
        Box::pin(async move {
            let exists = !self.missing_queues.lock().unwrap().contains(queue);
            let members = self
                .members
                .lock()
                .unwrap()
                .get(queue)
                .map(|members| {
                    members
                        .iter()
                        .map(|(extension, paused)| QueueMemberState {
                            extension: extension.clone(),
                            paused: *paused,
                            state: if extension == "102" {
                                "INUSE".to_string()
                            } else {
                                "NOT_INUSE".to_string()
                            },
                        })
                        .collect()
                })
                .unwrap_or_default();
            Ok(QueueState {
                exists,
                members,
                waiting: 2,
            })
        })
    }

    fn follow_me<'a>(
        &'a self,
        slug: &'a str,
        extension: &'a str,
        active: bool,
    ) -> AstDbFuture<'a, bool> {
        Box::pin(async move {
            self.set(
                &format!("ygg/{slug}/followme/{extension}"),
                if active { "1" } else { "0" },
            );
            Ok(active)
        })
    }

    fn follow_me_seed<'a>(&'a self, slug: &'a str, extension: &'a str) -> AstDbFuture<'a, bool> {
        Box::pin(async move {
            if *self.failing_seed.lock().unwrap() {
                return Err(yggdrasil_ari::AstDbError::Timeout);
            }
            let key = format!("ygg/{slug}/followme/{extension}");
            match self.value(&key) {
                Some(value) => Ok(value == "1"),
                None => {
                    self.set(&key, "1");
                    Ok(true)
                }
            }
        })
    }
}

struct Fixture {
    _mongo: common::TestMongo,
    _dir: tempfile::TempDir,
    state: AppState,
    tenant: TenantContext,
    fake: Arc<Fake>,
}

async fn add_tenant(state: &AppState, slug: &str) -> TenantContext {
    state
        .mongo
        .control()
        .collection::<TenantDocument>("tenants")
        .insert_one(TenantDocument {
            slug: slug.to_string(),
            display_name: slug.to_string(),
            status: TenantStatus::Active,
            created_at: mongodb::bson::DateTime::now(),
        })
        .await
        .unwrap();
    let slug = TenantSlug::parse(slug).unwrap();
    let db = state.mongo.tenant(&slug);
    TenantContext { slug, db }
}

async fn fixture() -> Fixture {
    let mongo = common::start().await;
    let ctx = yggdrasil_db::MongoContext::connect(&mongo.uri)
        .await
        .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let fake = Arc::new(Fake::default());
    let backend: Arc<dyn AstDb> = fake.clone();
    let config_dir = dir.path().join("config");
    std::fs::create_dir_all(&config_dir).unwrap();
    let state = AppState {
        contacts_lookup: Default::default(),
        mongo: Arc::new(ctx),
        key: common::test_cookie_key(),
        shutdown: tokio_util::sync::CancellationToken::new(),
        asterisk_reload: Arc::new(tokio::sync::Notify::new()),
        asterisk_status: yggdrasil_asterisk_supervisor::status_channel().1,
        active_calls: tokio::sync::watch::channel(yggdrasil_ari::ActiveCalls::Unavailable).1,
        ari: None,
        hotdesk: HotDesk::new(Some(backend)),
        services: Default::default(),
        security: Default::default(),
        backup: Default::default(),
        asterisk_config_dir: config_dir,
        asterisk_data_dir: dir.path().to_path_buf(),
        asterisk_control: yggdrasil_asterisk_supervisor::control_channel().0,
        sip_tls: Default::default(),
        provisioning: Default::default(),
        tftp: Default::default(),
    };
    let tenant = add_tenant(&state, "acme").await;
    Fixture {
        _mongo: mongo,
        _dir: dir,
        state,
        tenant,
        fake,
    }
}

fn app(state: &AppState) -> Router {
    yggdrasil_server::api_v1::router(state.clone())
}

/// Cookie di un utente con il solo permesso `module: level`.
async fn cookie_for(
    state: &AppState,
    slug: &str,
    user: &str,
    grants: &[(Module, Level)],
) -> String {
    let tenant = TenantSlug::parse(slug).unwrap();
    let db = state.mongo.tenant(&tenant);
    let role = format!("role-{user}");
    db.collection::<Role>("roles")
        .insert_one(Role {
            slug: role.clone(),
            name: role.clone(),
            description: None,
            priority: 10,
            is_system: false,
            grants: grants
                .iter()
                .map(|(module, level)| GrantEntry {
                    module: *module,
                    level: *level,
                })
                .collect(),
        })
        .await
        .unwrap();
    assign_roles(&state.mongo, &tenant, user, vec![role])
        .await
        .unwrap();
    common::ensure_user(&db, user).await;
    let session = yggdrasil_auth::session::create_session(
        &db,
        yggdrasil_auth::session::TENANT_SESSIONS_COLLECTION,
        user,
        std::time::Duration::from_secs(3600),
    )
    .await
    .unwrap();
    let jar = axum_extra::extract::cookie::SignedCookieJar::new(state.key.clone()).add(
        axum_extra::extract::cookie::Cookie::new(
            yggdrasil_server::auth::SESSION_COOKIE_NAME,
            yggdrasil_auth::session::session_cookie_value(&tenant, &session.token),
        ),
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

/// Richiesta con un file grezzo, come lo vuole `PUT /api/v1/sounds/{name}/file`.
fn file_request(uri: &str, cookie: &str, content_type: &str, body: Vec<u8>) -> Request<Body> {
    Request::builder()
        .method("PUT")
        .uri(uri)
        .header(header::COOKIE, cookie)
        .header(header::CONTENT_TYPE, content_type)
        .header(header::CONTENT_LENGTH, body.len())
        .body(Body::from(body))
        .unwrap()
}

/// Nuovo audio nella v1: la voce in JSON, poi il file grezzo (al posto della
/// creazione multipart con il file). Gli stati delle due richieste.
async fn create_sound_with_file(
    app: &Router,
    cookie: &str,
    body: serde_json::Value,
    content_type: &str,
    file: Vec<u8>,
) -> (StatusCode, StatusCode) {
    let name = body["name"].as_str().unwrap().to_string();
    let created = app
        .clone()
        .oneshot(json_request("POST", "/api/v1/sounds", cookie, body))
        .await
        .unwrap()
        .status();
    let uploaded = app
        .clone()
        .oneshot(file_request(
            &format!("/api/v1/sounds/{name}/file"),
            cookie,
            content_type,
            file,
        ))
        .await
        .unwrap()
        .status();
    (created, uploaded)
}

fn request(method: &str, uri: &str, cookie: &str) -> Request<Body> {
    Request::builder()
        .method(method)
        .uri(uri)
        .header(header::COOKIE, cookie)
        .body(Body::empty())
        .unwrap()
}

/// Come [`request`], con il tenant atteso in `Yggdrasil-Tenant`.
fn tenant_request(method: &str, uri: &str, cookie: &str, tenant: &str) -> Request<Body> {
    Request::builder()
        .method(method)
        .uri(uri)
        .header(header::COOKIE, cookie)
        .header("Yggdrasil-Tenant", tenant)
        .body(Body::empty())
        .unwrap()
}

fn json_request(method: &str, uri: &str, cookie: &str, body: serde_json::Value) -> Request<Body> {
    Request::builder()
        .method(method)
        .uri(uri)
        .header(header::COOKIE, cookie)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(body.to_string()))
        .unwrap()
}

async fn body_bytes(response: axum::response::Response) -> Vec<u8> {
    axum::body::to_bytes(response.into_body(), 64 * 1024 * 1024)
        .await
        .unwrap()
        .to_vec()
}

async fn body_json(response: axum::response::Response) -> serde_json::Value {
    serde_json::from_slice(&body_bytes(response).await).unwrap()
}

async fn add_extension(tenant: &TenantContext, number: &str) {
    extension_domain::create_extension(&tenant.db, number, number, tenant.slug.as_str())
        .await
        .unwrap();
}

fn external_follow_me(active: bool) -> FollowMe {
    FollowMe {
        active_copy: active,
        ..FollowMe::new(vec![FollowMeStep {
            destination: Destination::new(DestinationKind::External, "3331234567"),
            ring_s: 20,
        }])
    }
}

// --- Permessi ---

#[tokio::test]
async fn new_endpoints_follow_their_module_and_tenant() {
    let f = fixture().await;
    create_sound(&f.tenant.db, "base", None, SoundOrigin::Pending, 0, None)
        .await
        .unwrap();
    add_tenant(&f.state, "other").await;
    let reader = cookie_for(
        &f.state,
        "acme",
        "reader",
        &[
            (Module::Sounds, Level::Elenco),
            (Module::Ivr, Level::Elenco),
            (Module::RingGroups, Level::Elenco),
            (Module::Queues, Level::Elenco),
        ],
    )
    .await;
    let stranger = cookie_for(
        &f.state,
        "acme",
        "stranger",
        &[(Module::Cdr, Level::Lettura)],
    )
    .await;
    let app = app(&f.state);

    for uri in ["/api/v1/sounds", "/api/v1/ivrs", "/api/v1/ring-groups"] {
        let ok = app
            .clone()
            .oneshot(request("GET", uri, &reader))
            .await
            .unwrap();
        assert_eq!(ok.status(), StatusCode::OK, "{uri}");
        let denied = app
            .clone()
            .oneshot(request("GET", uri, &stranger))
            .await
            .unwrap();
        assert_eq!(denied.status(), StatusCode::FORBIDDEN, "{uri}");
        // Sessione di `acme` su un altro tenant: nessun accesso.
        let foreign = app
            .clone()
            .oneshot(tenant_request("GET", uri, &reader, "other"))
            .await
            .unwrap();
        assert!(
            matches!(
                foreign.status(),
                StatusCode::NOT_FOUND | StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN
            ),
            "{uri} su other: {}",
            foreign.status()
        );
        // Un tenant che non esiste: nella v1 il tenant atteso diverso da
        // quello della sessione è 403 `tenant_mismatch` (prima 404).
        let missing = app
            .clone()
            .oneshot(tenant_request("GET", uri, &reader, "assente"))
            .await
            .unwrap();
        assert_eq!(missing.status(), StatusCode::FORBIDDEN, "{uri}");
    }
    // Elenco non scrive.
    for (method, uri) in [
        ("DELETE", "/api/v1/sounds/base"),
        ("DELETE", "/api/v1/ivrs/menu"),
        ("DELETE", "/api/v1/ring-groups/vendite"),
        ("POST", "/api/v1/queues/600/agents/100/login"),
    ] {
        let denied = app
            .clone()
            .oneshot(request(method, uri, &reader))
            .await
            .unwrap();
        assert_eq!(denied.status(), StatusCode::FORBIDDEN, "{method} {uri}");
    }
}

#[test]
fn every_new_route_declares_its_permission() {
    let declared: BTreeSet<&str> = inventory::iter::<yggdrasil_acl::PermissionDeclaration>
        .into_iter()
        .map(|declaration| declaration.route)
        .collect();
    for route in [
        // Pezzo 7b: audio, IVR, ring group e operatori delle code nella v1;
        // le impostazioni della coda sono il suo `PATCH`.
        "GET /api/v1/sounds",
        "GET /api/v1/sounds/{name}",
        "GET /api/v1/sounds/{name}/file",
        "POST /api/v1/sounds",
        "PATCH /api/v1/sounds/{name}",
        "PUT /api/v1/sounds/{name}/file",
        "DELETE /api/v1/sounds/{name}",
        "GET /api/v1/ivrs",
        "GET /api/v1/ivrs/{name}",
        "POST /api/v1/ivrs",
        "PATCH /api/v1/ivrs/{name}",
        "DELETE /api/v1/ivrs/{name}",
        "GET /api/v1/ring-groups",
        "GET /api/v1/ring-groups/{name}",
        "POST /api/v1/ring-groups",
        "PATCH /api/v1/ring-groups/{name}",
        "DELETE /api/v1/ring-groups/{name}",
        "PATCH /api/v1/queues/{number}",
        "GET /api/v1/queues/{number}/live",
        "POST /api/v1/queues/{number}/agents/{extension}/login",
        "POST /api/v1/queues/{number}/agents/{extension}/logout",
        "POST /api/v1/queues/{number}/agents/{extension}/pause",
        "POST /api/v1/queues/{number}/agents/{extension}/resume",
        // Pezzo 7a: le rotte di configurazione stanno nella v1; lo stato
        // attivo del follow-me è il suo `PATCH`, l'identità esterna del
        // trunk e la classe esterna della rotta sono campi dei `PATCH`.
        "GET /api/v1/extensions/{number}/follow-me",
        "PUT /api/v1/extensions/{number}/follow-me",
        "PATCH /api/v1/extensions/{number}/follow-me",
        "DELETE /api/v1/extensions/{number}/follow-me",
        "PATCH /api/v1/trunks/{name}",
        "GET /api/v1/outbound-routes/refused-identity",
        "PATCH /api/v1/inbound-routes/{name}",
        "GET /api/v1/settings",
        "PATCH /api/v1/settings",
    ] {
        assert!(declared.contains(route), "manca la dichiarazione: {route}");
    }
}

// --- Audio ---

#[tokio::test]
async fn upload_wav_and_mp3_converts_and_saves_the_duration() {
    let f = fixture().await;
    let writer = cookie_for(&f.state, "acme", "w", &[(Module::Sounds, Level::Scrittura)]).await;
    let app = app(&f.state);

    for (name, bytes, content_type, expected) in [
        ("uno", wav(16_000, 16_000), "audio/wav", 1000),
        ("due", MP3.to_vec(), "audio/mpeg", 1000),
    ] {
        let (created, uploaded) = create_sound_with_file(
            &app,
            &writer,
            serde_json::json!({ "name": name, "description": "prova" }),
            content_type,
            bytes,
        )
        .await;
        assert_eq!(created, StatusCode::CREATED, "{name}");
        assert_eq!(uploaded, StatusCode::OK, "{name}");
        let sound = find_sound(&f.tenant.db, name).await.unwrap().unwrap();
        assert_eq!(sound.origin, SoundOrigin::Uploaded);
        assert!(
            sound.duration_ms.abs_diff(expected) < 150,
            "{name}: {}",
            sound.duration_ms
        );
        let dir = f.state.asterisk_data_dir.join("sounds/acme");
        assert!(dir.join(format!("{name}.wav")).is_file(), "{name}");
        assert!(dir.join(format!("{name}.sln16")).is_file(), "{name}");
    }
}

#[tokio::test]
async fn an_invalid_upload_is_422_and_keeps_the_previous_file() {
    let f = fixture().await;
    let writer = cookie_for(&f.state, "acme", "w", &[(Module::Sounds, Level::Scrittura)]).await;
    let app = app(&f.state);
    let (created, uploaded) = create_sound_with_file(
        &app,
        &writer,
        serde_json::json!({ "name": "base" }),
        "audio/wav",
        wav(8000, 8000),
    )
    .await;
    assert_eq!(created, StatusCode::CREATED);
    assert_eq!(uploaded, StatusCode::OK);
    let path = f.state.asterisk_data_dir.join("sounds/acme/base.wav");
    let before = std::fs::read(&path).unwrap();

    let response = app
        .clone()
        .oneshot(file_request(
            "/api/v1/sounds/base/file",
            &writer,
            "audio/wav",
            b"non sono un audio".to_vec(),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(std::fs::read(&path).unwrap(), before);

    // Caricamento fallito su una voce nuova: la voce resta da registrare,
    // senza file (nella v1 voce e file sono due richieste).
    let (created, failed) = create_sound_with_file(
        &app,
        &writer,
        serde_json::json!({ "name": "rotto" }),
        "audio/wav",
        b"non sono un audio".to_vec(),
    )
    .await;
    assert_eq!(created, StatusCode::CREATED);
    assert_eq!(failed, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(
        find_sound(&f.tenant.db, "rotto")
            .await
            .unwrap()
            .map(|sound| sound.origin),
        Some(SoundOrigin::Pending)
    );
}

#[tokio::test]
async fn an_oversize_upload_is_413() {
    let f = fixture().await;
    let writer = cookie_for(&f.state, "acme", "w", &[(Module::Sounds, Level::Scrittura)]).await;
    let app = app(&f.state);
    let created = app
        .clone()
        .oneshot(json_request(
            "POST",
            "/api/v1/sounds",
            &writer,
            serde_json::json!({ "name": "grande" }),
        ))
        .await
        .unwrap();
    assert_eq!(created.status(), StatusCode::CREATED);

    // Content-Length oltre il limite: rifiutato senza leggere il corpo.
    let declared = Request::builder()
        .method("PUT")
        .uri("/api/v1/sounds/grande/file")
        .header(header::COOKIE, &writer)
        .header(header::CONTENT_TYPE, "audio/wav")
        .header(header::CONTENT_LENGTH, 64 * 1024 * 1024)
        .body(Body::empty())
        .unwrap();
    let response = app.clone().oneshot(declared).await.unwrap();
    assert_eq!(response.status(), StatusCode::PAYLOAD_TOO_LARGE);

    // Il file oltre 20 MB.
    let big = vec![0u8; yggdrasil_telephony::sound_convert::MAX_SOUND_BYTES + 1];
    let response = app
        .clone()
        .oneshot(file_request(
            "/api/v1/sounds/grande/file",
            &writer,
            "audio/wav",
            big,
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(
        find_sound(&f.tenant.db, "grande")
            .await
            .unwrap()
            .map(|sound| sound.origin),
        Some(SoundOrigin::Pending)
    );
}

#[tokio::test]
async fn the_file_is_the_converted_wav_of_the_right_tenant() {
    let f = fixture().await;
    let other = add_tenant(&f.state, "other").await;
    let writer = cookie_for(&f.state, "acme", "w", &[(Module::Sounds, Level::Scrittura)]).await;
    let app = app(&f.state);
    let (created, uploaded) = create_sound_with_file(
        &app,
        &writer,
        serde_json::json!({ "name": "base" }),
        "audio/wav",
        wav(16_000, 8000),
    )
    .await;
    assert_eq!(created, StatusCode::CREATED);
    assert_eq!(uploaded, StatusCode::OK);

    let response = app
        .clone()
        .oneshot(request("GET", "/api/v1/sounds/base/file", &writer))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response.headers().get(header::CONTENT_TYPE).unwrap(),
        "audio/wav"
    );
    let bytes = body_bytes(response).await;
    assert_eq!(&bytes[..4], b"RIFF");
    assert_eq!(u32::from_le_bytes(bytes[24..28].try_into().unwrap()), 8000);

    // Stesso nome in un altro tenant, senza file suo: mai il file di `acme`.
    create_sound(&other.db, "base", None, SoundOrigin::Uploaded, 10, None)
        .await
        .unwrap();
    assert_eq!(
        sounds::file(&f.state, &other, "base").await,
        Err(yggdrasil_server::services::ServiceError::NotFound)
    );
    // Un nome che esce dalla cartella non è un audio.
    let traversal = app
        .clone()
        .oneshot(request("GET", "/api/v1/sounds/..%2Fother/file", &writer))
        .await
        .unwrap();
    assert_ne!(traversal.status(), StatusCode::OK);
    // Una voce da registrare non ha file.
    create_sound(&f.tenant.db, "attesa", None, SoundOrigin::Pending, 0, None)
        .await
        .unwrap();
    let pending = app
        .clone()
        .oneshot(request("GET", "/api/v1/sounds/attesa/file", &writer))
        .await
        .unwrap();
    assert_eq!(pending.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn deleting_a_used_sound_is_409_with_the_list() {
    let f = fixture().await;
    create_sound(
        &f.tenant.db,
        "benvenuto",
        None,
        SoundOrigin::Uploaded,
        1000,
        None,
    )
    .await
    .unwrap();
    let writer = cookie_for(
        &f.state,
        "acme",
        "w",
        &[
            (Module::Sounds, Level::Scrittura),
            (Module::Ivr, Level::Scrittura),
        ],
    )
    .await;
    let app = app(&f.state);
    let created = app
        .clone()
        .oneshot(json_request(
            "POST",
            "/api/v1/ivrs",
            &writer,
            serde_json::json!({
                "name": "menu",
                "greeting": "benvenuto",
                "no_input": { "kind": "hangup", "number": "" },
                "invalid": { "kind": "hangup", "number": "" },
            }),
        ))
        .await
        .unwrap();
    assert_eq!(created.status(), StatusCode::CREATED);

    let response = app
        .clone()
        .oneshot(request("DELETE", "/api/v1/sounds/benvenuto", &writer))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::CONFLICT);
    let body = body_json(response).await;
    assert_eq!(body["error"]["users"], serde_json::json!(["ivr menu"]));
}

// --- IVR e ring group ---

#[tokio::test]
async fn ivr_and_ring_group_crud() {
    let f = fixture().await;
    create_sound(
        &f.tenant.db,
        "benvenuto",
        None,
        SoundOrigin::Uploaded,
        1000,
        None,
    )
    .await
    .unwrap();
    add_extension(&f.tenant, "100").await;
    let writer = cookie_for(
        &f.state,
        "acme",
        "w",
        &[
            (Module::Ivr, Level::Scrittura),
            (Module::RingGroups, Level::Scrittura),
        ],
    )
    .await;
    let app = app(&f.state);

    let group = app
        .clone()
        .oneshot(json_request(
            "POST",
            "/api/v1/ring-groups",
            &writer,
            serde_json::json!({
                "name": "vendite",
                "number": "700",
                "members": [{ "extension": "100" }],
                "no_answer": { "kind": "hangup", "number": "" },
            }),
        ))
        .await
        .unwrap();
    assert_eq!(group.status(), StatusCode::CREATED);

    let ivr = serde_json::json!({
        "name": "menu",
        "greeting": "benvenuto",
        "options": { "1": { "kind": "ring_group", "number": "vendite" } },
        "no_input": { "kind": "hangup", "number": "" },
        "invalid": { "kind": "hangup", "number": "" },
    });
    let created = app
        .clone()
        .oneshot(json_request("POST", "/api/v1/ivrs", &writer, ivr.clone()))
        .await
        .unwrap();
    assert_eq!(created.status(), StatusCode::CREATED);
    let duplicate = app
        .clone()
        .oneshot(json_request("POST", "/api/v1/ivrs", &writer, ivr))
        .await
        .unwrap();
    assert_eq!(duplicate.status(), StatusCode::CONFLICT);

    // Il numero del ring group è nello spazio degli interni. Il `PUT` di
    // prima sostituiva l'IVR: il `PATCH` porta anche i tasti che il corpo
    // toglieva per assenza.
    let taken = app
        .clone()
        .oneshot(json_request(
            "PATCH",
            "/api/v1/ivrs/menu",
            &writer,
            serde_json::json!({
                "number": "700",
                "greeting": "benvenuto",
                "options": {},
                "no_input": { "kind": "hangup", "number": "" },
                "invalid": { "kind": "hangup", "number": "" },
            }),
        ))
        .await
        .unwrap();
    assert_eq!(taken.status(), StatusCode::CONFLICT);

    // Un'uscita esterna senza classe è rifiutata.
    let no_class = app
        .clone()
        .oneshot(json_request(
            "PATCH",
            "/api/v1/ivrs/menu",
            &writer,
            serde_json::json!({
                "number": null,
                "greeting": "benvenuto",
                "options": {},
                "no_input": { "kind": "external", "number": "3331234567" },
                "invalid": { "kind": "hangup", "number": "" },
            }),
        ))
        .await
        .unwrap();
    assert_eq!(no_class.status(), StatusCode::UNPROCESSABLE_ENTITY);

    let in_use = app
        .clone()
        .oneshot(request("DELETE", "/api/v1/ring-groups/vendite", &writer))
        .await
        .unwrap();
    assert_eq!(in_use.status(), StatusCode::CONFLICT);
    assert_eq!(
        body_json(in_use).await["error"]["users"],
        serde_json::json!(["ivr menu"])
    );

    for uri in ["/api/v1/ivrs/menu", "/api/v1/ring-groups/vendite"] {
        let deleted = app
            .clone()
            .oneshot(request("DELETE", uri, &writer))
            .await
            .unwrap();
        assert_eq!(deleted.status(), StatusCode::NO_CONTENT, "{uri}");
    }
}

// --- Destinazioni, trunk, lingua ---

#[tokio::test]
async fn inbound_routes_accept_the_new_destinations() {
    let f = fixture().await;
    create_sound(
        &f.tenant.db,
        "chiusura",
        None,
        SoundOrigin::Uploaded,
        1000,
        None,
    )
    .await
    .unwrap();
    yggdrasil_telephony::trunk::create_trunk(&f.tenant.db, "t1", "T", "sip.test", 5060, "u", "p")
        .await
        .unwrap();
    yggdrasil_telephony::class_of_service::create_class_of_service(
        &f.tenant.db,
        "tutti",
        None,
        &[],
    )
    .await
    .unwrap();
    let writer = cookie_for(&f.state, "acme", "w", &[(Module::Routes, Level::Scrittura)]).await;
    let app = app(&f.state);
    let form = |name: &str, did: &str, kind: &str, number: &str, class: &str| {
        let mut body = serde_json::json!({
            "name": name,
            "trunk": "t1",
            "did": did,
            "destination": { "kind": kind, "number": number },
        });
        // Classe vuota del form: assente.
        if !class.is_empty() {
            body["external_class"] = serde_json::json!(class);
        }
        json_request("POST", "/api/v1/inbound-routes", &writer, body)
    };

    let sound = app
        .clone()
        .oneshot(form("audio", "0611", "sound", "chiusura", ""))
        .await
        .unwrap();
    assert_eq!(sound.status(), StatusCode::CREATED);
    let hangup = app
        .clone()
        .oneshot(form("giu", "0612", "hangup", "", ""))
        .await
        .unwrap();
    assert_eq!(hangup.status(), StatusCode::CREATED);
    let no_class = app
        .clone()
        .oneshot(form("fuori", "0613", "external", "3331234567", ""))
        .await
        .unwrap();
    assert_eq!(no_class.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let external = app
        .clone()
        .oneshot(form("fuori", "0613", "external", "3331234567", "tutti"))
        .await
        .unwrap();
    assert_eq!(external.status(), StatusCode::CREATED);
    let body = body_json(external).await;
    assert_eq!(body["external_class"], "tutti");
}

#[tokio::test]
async fn a_refused_external_identity_is_exposed() {
    let f = fixture().await;
    yggdrasil_telephony::trunk::create_trunk(&f.tenant.db, "t1", "T", "sip.test", 5060, "u", "p")
        .await
        .unwrap();
    yggdrasil_telephony::route::create_outbound_route(
        &f.tenant.db,
        "uscita",
        10,
        "_X.",
        0,
        "",
        &yggdrasil_telephony::route::TrunkGroup::single("t1"),
        None,
    )
    .await
    .unwrap();
    let writer = cookie_for(
        &f.state,
        "acme",
        "w",
        &[
            (Module::Routes, Level::Elenco),
            (Module::Trunks, Level::Scrittura),
        ],
    )
    .await;
    let app = app(&f.state);
    let read = |app: Router, cookie: String| async move {
        let response = app
            .oneshot(request(
                "GET",
                "/api/v1/outbound-routes/refused-identity",
                &cookie,
            ))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        body_json(response).await["items"].clone()
    };
    assert_eq!(
        read(app.clone(), writer.clone()).await,
        serde_json::json!([{ "route": "uscita", "trunk": "t1" }])
    );

    let set = app
        .clone()
        .oneshot(json_request(
            "PATCH",
            "/api/v1/trunks/t1",
            &writer,
            serde_json::json!({ "accepts_foreign_cli": true }),
        ))
        .await
        .unwrap();
    assert_eq!(set.status(), StatusCode::OK);
    assert_eq!(read(app, writer).await, serde_json::json!([]));
}

#[tokio::test]
async fn the_language_is_read_and_changed_with_the_settings_permission() {
    let f = fixture().await;
    let writer = cookie_for(&f.state, "acme", "w", &[(Module::Cdr, Level::Scrittura)]).await;
    let app = app(&f.state);
    let change = json_request(
        "PATCH",
        "/api/v1/settings",
        &writer,
        serde_json::json!({ "language": "en" }),
    );
    assert_eq!(
        app.clone().oneshot(change).await.unwrap().status(),
        StatusCode::OK
    );
    let read = app
        .clone()
        .oneshot(request("GET", "/api/v1/settings", &writer))
        .await
        .unwrap();
    assert_eq!(body_json(read).await["language"], "en");
}

// --- Operatori ---

async fn queue_with_agents(f: &Fixture) {
    for number in ["100", "101", "102"] {
        add_extension(&f.tenant, number).await;
    }
    let mut queue = queue_domain::Queue::new(
        "600",
        "Vendite",
        QueueStrategy::RingAll,
        vec!["100".to_string()],
    );
    queue.dynamic_agents = vec!["101".to_string(), "102".to_string()];
    queue_domain::insert_queue(&f.tenant.db, &queue)
        .await
        .unwrap();
}

#[tokio::test]
async fn agents_log_in_pause_resume_and_out_through_the_control_channel() {
    let f = fixture().await;
    queue_with_agents(&f).await;

    queues::agent_login(&f.state, &f.tenant, "600", "101")
        .await
        .unwrap();
    assert_eq!(f.fake.member("600", "101"), Some(false));
    let copies = queue_domain::list_queue_agent_copies(&f.tenant.db)
        .await
        .unwrap();
    assert_eq!(
        copies,
        vec![QueueAgentCopy {
            queue: "600".to_string(),
            extension: "101".to_string(),
            paused: false
        }]
    );

    queues::agent_pause(&f.state, &f.tenant, "600", "101")
        .await
        .unwrap();
    assert_eq!(f.fake.member("600", "101"), Some(true));
    assert!(
        queue_domain::list_queue_agent_copies(&f.tenant.db)
            .await
            .unwrap()[0]
            .paused
    );

    queues::agent_resume(&f.state, &f.tenant, "600", "101")
        .await
        .unwrap();
    assert_eq!(f.fake.member("600", "101"), Some(false));

    queues::agent_logout(&f.state, &f.tenant, "600", "101")
        .await
        .unwrap();
    assert_eq!(f.fake.member("600", "101"), None);
    assert!(
        queue_domain::list_queue_agent_copies(&f.tenant.db)
            .await
            .unwrap()
            .is_empty()
    );

    // Non autorizzato: rifiutato senza toccare Asterisk.
    add_extension(&f.tenant, "999").await;
    let before = f.fake.ops().len();
    let refused = queues::agent_login(&f.state, &f.tenant, "600", "999").await;
    assert_eq!(
        refused.map_err(|error| error.status()),
        Err(StatusCode::UNPROCESSABLE_ENTITY)
    );
    // Un operatore fisso non si fa uscire.
    let fixed = queues::agent_logout(&f.state, &f.tenant, "600", "100").await;
    assert_eq!(
        fixed.map_err(|error| error.status()),
        Err(StatusCode::UNPROCESSABLE_ENTITY)
    );
    assert_eq!(f.fake.ops().len(), before);
}

#[tokio::test]
async fn without_asterisk_agent_actions_are_503() {
    let mut f = fixture().await;
    queue_with_agents(&f).await;
    f.state.hotdesk = HotDesk::new(None);
    let result = queues::agent_login(&f.state, &f.tenant, "600", "101").await;
    assert_eq!(
        result.map_err(|error| error.status()),
        Err(StatusCode::SERVICE_UNAVAILABLE)
    );
}

#[tokio::test]
async fn live_reads_the_state_of_the_queue() {
    let f = fixture().await;
    queue_with_agents(&f).await;
    f.fake.join("600", "100", true);
    f.fake.join("600", "102", false);

    let live = queues::live(&f.state, &f.tenant, "600").await.unwrap();
    assert_eq!(live.waiting, 2);
    let by_number: BTreeMap<&str, &queue_agents::AgentLive> = live
        .agents
        .iter()
        .map(|agent| (agent.extension.as_str(), agent))
        .collect();
    let fixed = by_number["100"];
    assert!(fixed.static_member && fixed.logged_in && fixed.paused && !fixed.in_call);
    let out = by_number["101"];
    assert!(!out.static_member && !out.logged_in && !out.paused);
    let busy = by_number["102"];
    assert!(!busy.static_member && busy.logged_in && busy.in_call);
}

#[tokio::test]
async fn revoking_an_agent_removes_him_from_the_queue() {
    let f = fixture().await;
    queue_with_agents(&f).await;
    queues::agent_login(&f.state, &f.tenant, "600", "101")
        .await
        .unwrap();

    let current = queue_domain::find_queue(&f.tenant.db, "600")
        .await
        .unwrap()
        .unwrap();
    let mut settings = queues::QueueSettings::from(current);
    settings.dynamic_agents = vec!["102".to_string()];
    queues::update_queue_settings(&f.state, &f.tenant, "600", settings)
        .await
        .unwrap();

    assert_eq!(f.fake.member("600", "101"), None);
    assert!(
        queue_domain::list_queue_agent_copies(&f.tenant.db)
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn sync_seeds_a_missing_agent_and_trusts_asterisk_otherwise() {
    let f = fixture().await;
    queue_with_agents(&f).await;
    let copy = |extension: &str, paused| QueueAgentCopy {
        queue: "600".to_string(),
        extension: extension.to_string(),
        paused,
    };
    // 101: nessuna chiave (ripristino) e copia in pausa → seminato.
    queue_domain::save_queue_agent_copy(&f.tenant.db, &copy("101", true))
        .await
        .unwrap();
    // 102: la chiave c'è ed è fuori dalla coda (uscito dal telefono) → la
    // copia sparisce, mai rimesso dentro.
    queue_domain::save_queue_agent_copy(&f.tenant.db, &copy("102", false))
        .await
        .unwrap();
    f.fake.set("ygg/acme/qpause/600/102", "0");

    queue_agents::sync_tenant(&f.tenant.db, f.tenant.slug.as_str(), f.fake.as_ref())
        .await
        .unwrap();

    assert_eq!(f.fake.member("600", "101"), Some(true));
    assert_eq!(f.fake.member("600", "102"), None);
    let copies = queue_domain::list_queue_agent_copies(&f.tenant.db)
        .await
        .unwrap();
    assert_eq!(copies, vec![copy("101", true)]);

    // Pausa tolta dal telefono: la copia segue Asterisk.
    f.fake.join("600", "101", false);
    queue_agents::sync_tenant(&f.tenant.db, f.tenant.slug.as_str(), f.fake.as_ref())
        .await
        .unwrap();
    let copies = queue_domain::list_queue_agent_copies(&f.tenant.db)
        .await
        .unwrap();
    assert_eq!(copies, vec![copy("101", false)]);
}

#[tokio::test]
async fn sync_keeps_the_copies_of_a_queue_asterisk_has_not_loaded() {
    let f = fixture().await;
    queue_with_agents(&f).await;
    let copy = QueueAgentCopy {
        queue: "600".to_string(),
        extension: "101".to_string(),
        paused: false,
    };
    queue_domain::save_queue_agent_copy(&f.tenant.db, &copy)
        .await
        .unwrap();
    f.fake.set("ygg/acme/qpause/600/101", "0");
    f.fake
        .missing_queues
        .lock()
        .unwrap()
        .insert("600".to_string());

    queue_agents::sync_tenant(&f.tenant.db, f.tenant.slug.as_str(), f.fake.as_ref())
        .await
        .unwrap();

    assert_eq!(
        queue_domain::list_queue_agent_copies(&f.tenant.db)
            .await
            .unwrap(),
        vec![copy]
    );
}

#[tokio::test]
async fn sync_removes_unauthorized_agents_and_clears_stale_pauses() {
    let f = fixture().await;
    queue_with_agents(&f).await;
    // Entrato e poi tolto dagli autorizzati mentre Asterisk era giù.
    add_extension(&f.tenant, "103").await;
    f.fake.join("600", "103", false);
    // Fisso tolto dalla configurazione, con la pausa rimasta in AstDB.
    f.fake.set("ygg/acme/qpause/600/104", "1");
    // Pausa di un fisso ancora in coda: resta.
    f.fake.set("ygg/acme/qpause/600/100", "1");

    queue_agents::sync_tenant(&f.tenant.db, f.tenant.slug.as_str(), f.fake.as_ref())
        .await
        .unwrap();

    assert_eq!(f.fake.member("600", "103"), None);
    assert_eq!(f.fake.value("ygg/acme/qpause/600/104"), None);
    assert_eq!(
        f.fake.value("ygg/acme/qpause/600/100").as_deref(),
        Some("1")
    );
}

// --- Follow-me ---

#[tokio::test]
async fn sync_seeds_the_follow_me_only_where_the_key_is_missing() {
    let f = fixture().await;
    for number in ["100", "101", "102", "103"] {
        add_extension(&f.tenant, number).await;
    }
    // 100: copia attiva, chiave assente → seminata.
    set_follow_me(&f.tenant.db, "100", Some(&external_follow_me(true)))
        .await
        .unwrap();
    // 101: copia attiva, AstDB dice 0 (spento da *21) → resta 0, copia spenta.
    set_follow_me(&f.tenant.db, "101", Some(&external_follow_me(true)))
        .await
        .unwrap();
    f.fake.set("ygg/acme/followme/101", "0");
    // 102: copia spenta, AstDB dice 1 → copia accesa.
    set_follow_me(&f.tenant.db, "102", Some(&external_follow_me(false)))
        .await
        .unwrap();
    f.fake.set("ygg/acme/followme/102", "1");
    // 103: nessuna copia attiva e nessuna chiave → niente chiave.
    set_follow_me(&f.tenant.db, "103", Some(&external_follow_me(false)))
        .await
        .unwrap();

    queue_agents::sync_tenant(&f.tenant.db, f.tenant.slug.as_str(), f.fake.as_ref())
        .await
        .unwrap();

    assert_eq!(f.fake.value("ygg/acme/followme/100").as_deref(), Some("1"));
    assert_eq!(f.fake.value("ygg/acme/followme/101").as_deref(), Some("0"));
    assert_eq!(f.fake.value("ygg/acme/followme/102").as_deref(), Some("1"));
    assert_eq!(f.fake.value("ygg/acme/followme/103"), None);
    let active = |number: &'static str| {
        let db = f.tenant.db.clone();
        async move {
            extension_domain::find_extension(&db, number)
                .await
                .unwrap()
                .unwrap()
                .follow_me
                .unwrap()
                .active_copy
        }
    };
    assert!(active("100").await);
    assert!(!active("101").await);
    assert!(active("102").await);
    assert!(!active("103").await);
}

#[tokio::test]
async fn deleting_a_queue_clears_its_operators_and_pauses_in_asterisk() {
    let f = fixture().await;
    queue_with_agents(&f).await;
    f.fake.join("600", "100", true);
    f.fake.set("ygg/acme/qpause/600/100", "1");
    f.fake.join("600", "101", true);
    f.fake.set("ygg/acme/qpause/600/101", "1");

    queues::delete_queue(&f.state, &f.tenant, "600")
        .await
        .unwrap();

    assert_eq!(f.fake.member("600", "101"), None, "operatore dinamico");
    assert!(
        !f.fake.ops().contains(&"Remove 600 100".to_string()),
        "un membro fisso non si toglie con Remove"
    );
    assert_eq!(f.fake.value("ygg/acme/qpause/600/100"), None);
    assert_eq!(f.fake.value("ygg/acme/qpause/600/101"), None);
}

#[tokio::test]
async fn sync_removes_the_key_of_a_follow_me_that_no_longer_exists() {
    let f = fixture().await;
    queue_with_agents(&f).await;
    f.fake.set("ygg/acme/followme/100", "1");

    queue_agents::sync_tenant(&f.tenant.db, f.tenant.slug.as_str(), f.fake.as_ref())
        .await
        .unwrap();

    assert_eq!(f.fake.value("ygg/acme/followme/100"), None);
}

#[tokio::test]
async fn a_new_follow_me_never_inherits_a_stale_key() {
    let f = fixture().await;
    queue_with_agents(&f).await;
    f.fake.set("ygg/acme/followme/100", "1");
    let input = || follow_me::FollowMeInput {
        initial_ring_s: None,
        steps: external_follow_me(false).steps,
        confirm_external: None,
    };

    // Asterisk giù: la chiave non si può togliere, la catena non si salva.
    *f.fake.failing_del.lock().unwrap() = true;
    let refused = follow_me::set(&f.state, &f.tenant, "100", Some(input())).await;
    assert!(matches!(
        refused,
        Err(yggdrasil_server::services::ServiceError::Unavailable { .. })
    ));
    assert_eq!(
        follow_me::get(&f.state, &f.tenant, "100").await.unwrap(),
        None
    );

    *f.fake.failing_del.lock().unwrap() = false;
    follow_me::set(&f.state, &f.tenant, "100", Some(input()))
        .await
        .unwrap();
    assert_eq!(f.fake.value("ygg/acme/followme/100"), None);
    assert!(!follow_me::active(&f.state, &f.tenant, "100").await.unwrap());
}

#[tokio::test]
async fn a_follow_me_sync_error_does_not_stop_the_queues() {
    let f = fixture().await;
    queue_with_agents(&f).await;
    set_follow_me(&f.tenant.db, "100", Some(&external_follow_me(true)))
        .await
        .unwrap();
    queue_domain::save_queue_agent_copy(
        &f.tenant.db,
        &QueueAgentCopy {
            queue: "600".to_string(),
            extension: "101".to_string(),
            paused: false,
        },
    )
    .await
    .unwrap();
    *f.fake.failing_seed.lock().unwrap() = true;

    let synced =
        queue_agents::sync_tenant(&f.tenant.db, f.tenant.slug.as_str(), f.fake.as_ref()).await;

    assert!(synced.is_err(), "l'errore del follow-me va riportato");
    assert_eq!(f.fake.member("600", "101"), Some(false));
}

#[tokio::test]
async fn the_follow_me_is_set_and_toggled_through_the_api() {
    let f = fixture().await;
    add_extension(&f.tenant, "100").await;
    let writer = cookie_for(
        &f.state,
        "acme",
        "w",
        &[(Module::Extensions, Level::Scrittura)],
    )
    .await;
    let app = app(&f.state);

    let toggle = |active: bool| {
        json_request(
            "PATCH",
            "/api/v1/extensions/100/follow-me",
            &writer,
            serde_json::json!({ "active": active }),
        )
    };
    // Senza catena non si attiva: nella v1 il follow-me non c'è, 404 (prima
    // 422).
    let refused = app.clone().oneshot(toggle(true)).await.unwrap();
    assert_eq!(refused.status(), StatusCode::NOT_FOUND);

    let set = app
        .clone()
        .oneshot(json_request(
            "PUT",
            "/api/v1/extensions/100/follow-me",
            &writer,
            serde_json::json!({
                "initial_ring_s": 10,
                "confirm_external": true,
                "steps": [{
                    "destination": { "kind": "external", "number": "3331234567" },
                    "ring_s": 20,
                }],
            }),
        ))
        .await
        .unwrap();
    assert_eq!(set.status(), StatusCode::OK);

    let on = app.clone().oneshot(toggle(true)).await.unwrap();
    assert_eq!(on.status(), StatusCode::OK);
    assert_eq!(f.fake.value("ygg/acme/followme/100").as_deref(), Some("1"));
    assert!(follow_me::active(&f.state, &f.tenant, "100").await.unwrap());
    let read = app
        .clone()
        .oneshot(request("GET", "/api/v1/extensions/100/follow-me", &writer))
        .await
        .unwrap();
    assert_eq!(body_json(read).await["active"], true);

    // Una modifica della catena non cambia lo stato attivo.
    let unchanged = app
        .clone()
        .oneshot(json_request(
            "PUT",
            "/api/v1/extensions/100/follow-me",
            &writer,
            serde_json::json!({
                "initial_ring_s": 25,
                "steps": [{
                    "destination": { "kind": "external", "number": "3339999999" },
                    "ring_s": 20,
                }],
            }),
        ))
        .await
        .unwrap();
    assert_eq!(unchanged.status(), StatusCode::OK);
    let stored = follow_me::get(&f.state, &f.tenant, "100")
        .await
        .unwrap()
        .unwrap();
    assert!(stored.active_copy);
    assert_eq!(stored.initial_ring_s, 25);

    // Toglierlo cancella la chiave: un follow-me nuovo non parte acceso.
    let removed = app
        .clone()
        .oneshot(request(
            "DELETE",
            "/api/v1/extensions/100/follow-me",
            &writer,
        ))
        .await
        .unwrap();
    assert_eq!(removed.status(), StatusCode::NO_CONTENT);
    assert_eq!(f.fake.value("ygg/acme/followme/100"), None);
}

/// Fix round 1, I5: un `*21` arrivato fra la lettura e la semina non si
/// sovrascrive.
#[tokio::test]
async fn the_seed_never_overwrites_a_key_written_meanwhile() {
    let f = fixture().await;
    add_extension(&f.tenant, "100").await;
    set_follow_me(&f.tenant.db, "100", Some(&external_follow_me(true)))
        .await
        .unwrap();
    *f.fake.after_tree.lock().unwrap() =
        Some(("ygg/acme/followme/100".to_string(), "0".to_string()));

    queue_agents::sync_tenant(&f.tenant.db, f.tenant.slug.as_str(), f.fake.as_ref())
        .await
        .unwrap();

    assert_eq!(f.fake.value("ygg/acme/followme/100").as_deref(), Some("0"));
    let stored = follow_me::get(&f.state, &f.tenant, "100")
        .await
        .unwrap()
        .unwrap();
    assert!(!stored.active_copy);
}

/// Fix round 1, I6 (Ruling R9): il follow-me si legge con `Extensions: Elenco`.
#[tokio::test]
async fn the_follow_me_is_readable_with_elenco() {
    let f = fixture().await;
    add_extension(&f.tenant, "100").await;
    let reader = cookie_for(
        &f.state,
        "acme",
        "r",
        &[(Module::Extensions, Level::Elenco)],
    )
    .await;
    // Nella v1 un interno senza follow-me dà 404 e lo stato attivo è un
    // campo della lettura: serve una catena salvata.
    set_follow_me(&f.tenant.db, "100", Some(&external_follow_me(false)))
        .await
        .unwrap();
    let app = app(&f.state);
    let uri = "/api/v1/extensions/100/follow-me";
    let response = app
        .clone()
        .oneshot(request("GET", uri, &reader))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK, "{uri}");
    assert_eq!(body_json(response).await["active"], false, "{uri}");
}

/// Fix round 1, I1: un client che chiude durante il caricamento non lascia
/// file scritti con MongoDB fermo alla voce precedente.
#[tokio::test(flavor = "multi_thread")]
async fn an_upload_finishes_after_the_client_disconnects() {
    let f = fixture().await;
    create_sound(&f.tenant.db, "base", None, SoundOrigin::Pending, 0, None)
        .await
        .unwrap();
    let dropped = tokio::time::timeout(
        std::time::Duration::ZERO,
        sounds::upload(&f.state, &f.tenant, "base", wav(8000, 8000)),
    )
    .await;
    assert!(dropped.is_err());
    let created = tokio::time::timeout(
        std::time::Duration::ZERO,
        sounds::create_with_file(
            &f.state,
            &f.tenant,
            sounds::NewSound {
                name: "nuovo".to_string(),
                description: None,
                phone_code: None,
            },
            wav(8000, 8000),
        ),
    )
    .await;
    assert!(created.is_err());
    for _ in 0..500 {
        let base = find_sound(&f.tenant.db, "base").await.unwrap().unwrap();
        let new = find_sound(&f.tenant.db, "nuovo").await.unwrap();
        if base.origin == SoundOrigin::Uploaded
            && new.is_some_and(|sound| sound.origin == SoundOrigin::Uploaded)
        {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    panic!("caricamento interrotto dalla chiusura del client");
}

/// La voce è già sparita: se la rigenerazione fallisce i file vanno tolti lo
/// stesso, o nessuno potrebbe più cancellarli.
#[tokio::test]
async fn a_deleted_sound_leaves_no_files_when_regeneration_fails() {
    let f = fixture().await;
    sounds::create_with_file(
        &f.state,
        &f.tenant,
        sounds::NewSound {
            name: "messaggio".to_string(),
            description: None,
            phone_code: None,
        },
        wav(8000, 8000),
    )
    .await
    .unwrap();
    let dir = f.state.asterisk_data_dir.join("sounds").join("acme");
    assert!(dir.join("messaggio.wav").exists());
    // Una cartella di configurazione che non si può scrivere.
    std::fs::remove_dir_all(&f.state.asterisk_config_dir).unwrap();
    std::fs::write(&f.state.asterisk_config_dir, b"").unwrap();

    let deleted = sounds::delete(&f.state, &f.tenant, "messaggio").await;

    assert!(deleted.is_err(), "l'errore di generazione va riportato");
    assert!(!dir.join("messaggio.wav").exists());
    assert!(!dir.join("messaggio.sln16").exists());
}

/// Fix round 1, I2: l'interno cancellato esce da code e autorizzati.
#[tokio::test]
async fn deleting_an_extension_removes_it_from_the_queues() {
    let f = fixture().await;
    queue_with_agents(&f).await;
    queues::agent_login(&f.state, &f.tenant, "600", "101")
        .await
        .unwrap();

    for number in ["100", "101"] {
        yggdrasil_server::services::extensions::delete_extension(&f.state, &f.tenant, number)
            .await
            .unwrap();
    }

    let queue = queue_domain::find_queue(&f.tenant.db, "600")
        .await
        .unwrap()
        .unwrap();
    assert!(queue.members.is_empty());
    assert_eq!(queue.dynamic_agents, ["102"]);
    assert_eq!(f.fake.member("600", "101"), None);
}

/// Fix round 1, I2: un `Remove` fallito non ferma il resto della coda.
#[tokio::test]
async fn a_failed_remove_does_not_stop_the_queue_sync() {
    let f = fixture().await;
    queue_with_agents(&f).await;
    f.fake.join("600", "103", false);
    f.fake.join("600", "104", false);
    f.fake
        .failing_removes
        .lock()
        .unwrap()
        .insert("103".to_string());
    f.fake.set("ygg/acme/qpause/600/105", "1");

    queue_agents::sync_tenant(&f.tenant.db, f.tenant.slug.as_str(), f.fake.as_ref())
        .await
        .unwrap();

    assert_eq!(f.fake.member("600", "103"), Some(false));
    assert_eq!(f.fake.member("600", "104"), None);
    assert_eq!(f.fake.value("ygg/acme/qpause/600/105"), None);
}

/// Fix round 1, I3: la registrazione si ferma prima del limite di `convert`.
#[tokio::test]
async fn the_recording_stops_before_the_conversion_limit() {
    let seen: Arc<Mutex<Option<String>>> = Arc::default();
    let captured = seen.clone();
    let server = Router::new().route(
        "/ari/channels/{id}/record",
        axum::routing::post(
            move |axum::extract::RawQuery(query): axum::extract::RawQuery| {
                let captured = captured.clone();
                async move {
                    *captured.lock().unwrap() = query;
                    StatusCode::CREATED
                }
            },
        ),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, server).await });
    let client = yggdrasil_ari::AriClient::new(format!("http://{address}/ari"), "u", "p");

    RecorderAri::record(&client, "c1", "r1").await.unwrap();

    let query = seen.lock().unwrap().clone().unwrap();
    let seconds: u32 = query
        .split('&')
        .find_map(|pair| pair.strip_prefix("maxDurationSeconds="))
        .unwrap()
        .parse()
        .unwrap();
    let limit = yggdrasil_telephony::sound_convert::MAX_SOUND_MS / 1000;
    assert_eq!(seconds, limit - 2);
}

// --- Registrazione dal telefono ---

/// ARI finta del registratore: registra le azioni e risponde agli eventi
/// che il test mette in coda.
#[derive(Default)]
struct FakeRecorder {
    actions: Mutex<Vec<String>>,
    wav: Vec<u8>,
    deleted: Mutex<Vec<String>>,
}

impl FakeRecorder {
    fn actions(&self) -> Vec<String> {
        self.actions.lock().unwrap().clone()
    }

    fn log(&self, action: String) {
        self.actions.lock().unwrap().push(action);
    }
}

impl RecorderAri for FakeRecorder {
    fn answer<'a>(&'a self, channel: &'a str) -> sound_recorder::AriFuture<'a, ()> {
        Box::pin(async move {
            self.log(format!("answer {channel}"));
            Ok(())
        })
    }

    fn play<'a>(
        &'a self,
        channel: &'a str,
        id: &'a str,
        media: &'a [String],
    ) -> sound_recorder::AriFuture<'a, ()> {
        Box::pin(async move {
            self.log(format!("play {channel} {id} {}", media.join(",")));
            Ok(())
        })
    }

    fn stop_playback<'a>(&'a self, id: &'a str) -> sound_recorder::AriFuture<'a, ()> {
        Box::pin(async move {
            self.log(format!("stop {id}"));
            Ok(())
        })
    }

    fn record<'a>(&'a self, channel: &'a str, name: &'a str) -> sound_recorder::AriFuture<'a, ()> {
        Box::pin(async move {
            self.log(format!("record {channel} {name}"));
            Ok(())
        })
    }

    fn recording<'a>(&'a self, name: &'a str) -> sound_recorder::AriFuture<'a, Vec<u8>> {
        Box::pin(async move {
            self.log(format!("fetch {name}"));
            Ok(self.wav.clone())
        })
    }

    fn delete_recording<'a>(&'a self, name: &'a str) -> sound_recorder::AriFuture<'a, ()> {
        Box::pin(async move {
            self.deleted.lock().unwrap().push(name.to_string());
            Ok(())
        })
    }

    fn hangup<'a>(&'a self, channel: &'a str) -> sound_recorder::AriFuture<'a, ()> {
        Box::pin(async move {
            self.log(format!("hangup {channel}"));
            Ok(())
        })
    }
}

fn recorder_context(f: &Fixture) -> RecorderContext {
    RecorderContext {
        mongo: f.state.mongo.clone(),
        config_dir: f.state.asterisk_config_dir.clone(),
        data_dir: f.state.asterisk_data_dir.clone(),
        reload: f.state.asterisk_reload.clone(),
    }
}

/// Aspetta l'azione che comincia con `prefix` e restituisce la sua ultima
/// parola (l'id della riproduzione o il nome della registrazione).
async fn wait_action(recorder: &FakeRecorder, prefix: &str, skip: usize) -> String {
    for _ in 0..500 {
        let found: Vec<String> = recorder
            .actions()
            .into_iter()
            .filter(|action| action.starts_with(prefix))
            .collect();
        if let Some(action) = found.get(skip) {
            return action.clone();
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    panic!("azione {prefix} non arrivata: {:?}", recorder.actions());
}

fn word(action: &str, index: usize) -> String {
    action.split(' ').nth(index).unwrap().to_string()
}

#[tokio::test]
async fn recording_from_the_phone_saves_after_confirmation() {
    let f = fixture().await;
    create_sound(
        &f.tenant.db,
        "annuncio",
        None,
        SoundOrigin::Pending,
        0,
        Some("12"),
    )
    .await
    .unwrap();
    let ari = Arc::new(FakeRecorder {
        wav: wav(8000, 16_000),
        ..FakeRecorder::default()
    });
    let (events, receiver) = tokio::sync::mpsc::unbounded_channel();
    let session = tokio::spawn({
        let ari = ari.clone();
        let context = recorder_context(&f);
        async move {
            sound_recorder::record_session(
                &context,
                ari.as_ref(),
                "chan1",
                &["acme".to_string(), "12".to_string()],
                receiver,
            )
            .await;
        }
    });

    // Prima registrazione, poi 2: si ripete.
    let first = word(&wait_action(&ari, "record", 0).await, 2);
    events
        .send(StasisEvent::RecordingFinished {
            name: first.clone(),
        })
        .unwrap();
    let review = wait_action(&ari, "play", 0).await;
    assert!(review.contains(&format!("recording:{first}")), "{review}");
    events
        .send(StasisEvent::Dtmf {
            channel: "chan1".to_string(),
            digit: "2".to_string(),
        })
        .unwrap();

    // Seconda registrazione, poi 1: si salva.
    let second = word(&wait_action(&ari, "record", 1).await, 2);
    assert_ne!(first, second);
    events
        .send(StasisEvent::RecordingFinished {
            name: second.clone(),
        })
        .unwrap();
    wait_action(&ari, "play", 1).await;
    events
        .send(StasisEvent::Dtmf {
            channel: "chan1".to_string(),
            digit: "1".to_string(),
        })
        .unwrap();
    let saved = wait_action(&ari, "play", 2).await;
    assert!(saved.contains("sound:vm-msgsaved"), "{saved}");
    events
        .send(StasisEvent::PlaybackFinished {
            id: word(&saved, 2),
        })
        .unwrap();
    session.await.unwrap();

    let sound = find_sound(&f.tenant.db, "annuncio").await.unwrap().unwrap();
    assert_eq!(sound.origin, SoundOrigin::Recorded);
    assert!(
        sound.duration_ms.abs_diff(2000) < 150,
        "{}",
        sound.duration_ms
    );
    assert_eq!(sound.phone_code.as_deref(), Some("12"));
    let dir = f.state.asterisk_data_dir.join("sounds/acme");
    assert!(dir.join("annuncio.wav").is_file());
    assert!(dir.join("annuncio.sln16").is_file());
    let deleted = ari.deleted.lock().unwrap().clone();
    assert!(
        deleted.contains(&first) && deleted.contains(&second),
        "{deleted:?}"
    );
    assert!(ari.actions().contains(&"hangup chan1".to_string()));
}

/// Gli eventi del client ARI aggiunti per i servizi di chiamata (risposta,
/// distruzione, trasferimento, riconnessione) non alterano una sessione di
/// registrazione.
#[tokio::test]
async fn recorder_ignores_new_events() {
    let f = fixture().await;
    create_sound(
        &f.tenant.db,
        "annuncio",
        None,
        SoundOrigin::Pending,
        0,
        Some("12"),
    )
    .await
    .unwrap();
    let ari = Arc::new(FakeRecorder {
        wav: wav(8000, 16_000),
        ..FakeRecorder::default()
    });
    let (events, receiver) = tokio::sync::mpsc::unbounded_channel();
    let session = tokio::spawn({
        let ari = ari.clone();
        let context = recorder_context(&f);
        async move {
            sound_recorder::record_session(
                &context,
                ari.as_ref(),
                "chan1",
                &["acme".to_string(), "12".to_string()],
                receiver,
            )
            .await;
        }
    });

    let first = word(&wait_action(&ari, "record", 0).await, 2);
    for event in [
        StasisEvent::Connected,
        StasisEvent::Answered {
            channel: "chan1".to_string(),
        },
        StasisEvent::Transfer {
            channel: "chan1".to_string(),
            replaced: Some("altro".to_string()),
        },
    ] {
        events.send(event).unwrap();
    }
    events
        .send(StasisEvent::RecordingFinished { name: first })
        .unwrap();
    wait_action(&ari, "play", 0).await;
    events
        .send(StasisEvent::Dtmf {
            channel: "chan1".to_string(),
            digit: "1".to_string(),
        })
        .unwrap();
    let saved = wait_action(&ari, "play", 1).await;
    assert!(saved.contains("sound:vm-msgsaved"), "{saved}");
    events
        .send(StasisEvent::PlaybackFinished {
            id: word(&saved, 2),
        })
        .unwrap();
    session.await.unwrap();
    let sound = find_sound(&f.tenant.db, "annuncio").await.unwrap().unwrap();
    assert_eq!(sound.origin, SoundOrigin::Recorded);
}

#[tokio::test]
async fn an_unknown_code_plays_a_message_and_hangs_up() {
    let f = fixture().await;
    let ari = Arc::new(FakeRecorder::default());
    let (events, receiver) = tokio::sync::mpsc::unbounded_channel();
    let session = tokio::spawn({
        let ari = ari.clone();
        let context = recorder_context(&f);
        async move {
            sound_recorder::record_session(
                &context,
                ari.as_ref(),
                "chan1",
                &["acme".to_string(), "99".to_string()],
                receiver,
            )
            .await;
        }
    });

    let message = wait_action(&ari, "play", 0).await;
    assert!(message.contains("sound:ss-noservice"), "{message}");
    events
        .send(StasisEvent::PlaybackFinished {
            id: word(&message, 2),
        })
        .unwrap();
    session.await.unwrap();
    assert!(ari.actions().contains(&"hangup chan1".to_string()));
    assert!(
        !ari.actions()
            .iter()
            .any(|action| action.starts_with("record"))
    );
}

/// Fix round 1, I7: un audio cancellato durante la chiamata non è «salvato».
#[tokio::test]
async fn a_sound_deleted_during_the_call_is_not_saved() {
    let f = fixture().await;
    create_sound(
        &f.tenant.db,
        "annuncio",
        None,
        SoundOrigin::Pending,
        0,
        Some("12"),
    )
    .await
    .unwrap();
    let ari = Arc::new(FakeRecorder {
        wav: wav(8000, 16_000),
        ..FakeRecorder::default()
    });
    let (events, receiver) = tokio::sync::mpsc::unbounded_channel();
    let session = tokio::spawn({
        let ari = ari.clone();
        let context = recorder_context(&f);
        async move {
            sound_recorder::record_session(
                &context,
                ari.as_ref(),
                "chan1",
                &["acme".to_string(), "12".to_string()],
                receiver,
            )
            .await;
        }
    });
    let name = word(&wait_action(&ari, "record", 0).await, 2);
    events
        .send(StasisEvent::RecordingFinished { name })
        .unwrap();
    wait_action(&ari, "play", 0).await;
    yggdrasil_telephony::sound::delete_sound(&f.tenant.db, "annuncio")
        .await
        .unwrap();
    events
        .send(StasisEvent::Dtmf {
            channel: "chan1".to_string(),
            digit: "1".to_string(),
        })
        .unwrap();
    let message = wait_action(&ari, "play", 1).await;
    assert!(message.contains("sound:ss-noservice"), "{message}");
    events
        .send(StasisEvent::PlaybackFinished {
            id: word(&message, 2),
        })
        .unwrap();
    session.await.unwrap();
    let dir = f.state.asterisk_data_dir.join("sounds/acme");
    assert!(!dir.join("annuncio.wav").exists());
    assert!(!dir.join("annuncio.sln16").exists());
}

/// Ruling R11: `vm-savemessage` annuncia «o 9 per salvare», quindi `9` salva
/// come `1`.
#[tokio::test]
async fn the_nine_key_saves_the_recording() {
    let f = fixture().await;
    create_sound(
        &f.tenant.db,
        "annuncio",
        None,
        SoundOrigin::Pending,
        0,
        Some("12"),
    )
    .await
    .unwrap();
    let ari = Arc::new(FakeRecorder {
        wav: wav(8000, 16_000),
        ..FakeRecorder::default()
    });
    let (events, receiver) = tokio::sync::mpsc::unbounded_channel();
    let session = tokio::spawn({
        let ari = ari.clone();
        let context = recorder_context(&f);
        async move {
            sound_recorder::record_session(
                &context,
                ari.as_ref(),
                "chan1",
                &["acme".to_string(), "12".to_string()],
                receiver,
            )
            .await;
        }
    });
    let name = word(&wait_action(&ari, "record", 0).await, 2);
    events
        .send(StasisEvent::RecordingFinished { name })
        .unwrap();
    wait_action(&ari, "play", 0).await;
    events
        .send(StasisEvent::Dtmf {
            channel: "chan1".to_string(),
            digit: "9".to_string(),
        })
        .unwrap();
    let saved = wait_action(&ari, "play", 1).await;
    assert!(saved.contains("sound:vm-msgsaved"), "{saved}");
    events
        .send(StasisEvent::PlaybackFinished {
            id: word(&saved, 2),
        })
        .unwrap();
    session.await.unwrap();
    let sound = find_sound(&f.tenant.db, "annuncio").await.unwrap().unwrap();
    assert_eq!(sound.origin, SoundOrigin::Recorded);
}

#[tokio::test]
async fn hanging_up_during_the_review_discards_the_recording() {
    let f = fixture().await;
    create_sound(
        &f.tenant.db,
        "annuncio",
        None,
        SoundOrigin::Pending,
        0,
        Some("12"),
    )
    .await
    .unwrap();
    let ari = Arc::new(FakeRecorder::default());
    let (events, receiver) = tokio::sync::mpsc::unbounded_channel();
    let session = tokio::spawn({
        let ari = ari.clone();
        let context = recorder_context(&f);
        async move {
            sound_recorder::record_session(
                &context,
                ari.as_ref(),
                "chan1",
                &["acme".to_string(), "12".to_string()],
                receiver,
            )
            .await;
        }
    });

    let name = word(&wait_action(&ari, "record", 0).await, 2);
    events
        .send(StasisEvent::RecordingFinished { name: name.clone() })
        .unwrap();
    wait_action(&ari, "play", 0).await;
    events
        .send(StasisEvent::End {
            channel: "chan1".to_string(),
        })
        .unwrap();
    session.await.unwrap();

    let sound = find_sound(&f.tenant.db, "annuncio").await.unwrap().unwrap();
    assert_eq!(sound.origin, SoundOrigin::Pending);
    assert!(ari.deleted.lock().unwrap().contains(&name));
}
