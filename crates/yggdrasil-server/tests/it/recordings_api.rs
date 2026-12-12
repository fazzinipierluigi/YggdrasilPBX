//! Servizi e REST delle registrazioni (Fase 2, pezzo 6, Task 7): elenco con
//! mascheramento, ascolto e download con audit, cancellazione, conservazione
//! con anteprima e opzioni «registra» degli oggetti esistenti. MongoDB è
//! reale, i file stanno in una cartella temporanea.

use crate::common;

use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use futures::stream::TryStreamExt;
use mongodb::bson::{DateTime, doc};
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tower::ServiceExt;
use yggdrasil_acl::{GrantEntry, Level, Module, Role, assign_roles};
use yggdrasil_db::{TenantDocument, TenantSlug, TenantStatus, apply_pending};
use yggdrasil_server::recordings::recordings_root;
use yggdrasil_server::services::astdb::HotDesk;
use yggdrasil_server::services::audit::{AUDIT_COLLECTION, AuditEntry};
use yggdrasil_server::{AppState, TenantContext};
use yggdrasil_telephony::TELEPHONY_MIGRATIONS;
use yggdrasil_telephony::cdr::record::{
    CDR_COLLECTION, CdrRecord, Direction, OutcomeKind, Party, PartyKind, Step,
};
use yggdrasil_telephony::cdr::store::insert_record;
use yggdrasil_telephony::extension::create_extension;
use yggdrasil_telephony::recording::{
    RECORDINGS_COLLECTION, RecordingMeta, RecordingOrigin, get_recording, insert_recording,
    recording_step,
};

const EXTERNAL: &str = "+393331234567";
/// Contenuto di un file WAV di prova (non serve che sia un WAV vero).
const AUDIO: &[u8] = b"RIFF0123WAVEfmt 0123456789abcdefdata-recorded-audio-bytes";

struct Fixture {
    _mongo: common::TestMongo,
    dir: tempfile::TempDir,
    state: AppState,
    tenant: TenantContext,
    other: TenantContext,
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
            created_at: DateTime::now(),
        })
        .await
        .unwrap();
    let slug = TenantSlug::parse(slug).unwrap();
    let db = state.mongo.tenant(&slug);
    apply_pending(&db, &TELEPHONY_MIGRATIONS).await.unwrap();
    create_extension(&db, "100", "Interno", slug.as_str())
        .await
        .unwrap();
    TenantContext { slug, db }
}

async fn fixture() -> Fixture {
    let mongo = common::start().await;
    let ctx = yggdrasil_db::MongoContext::connect(&mongo.uri)
        .await
        .unwrap();
    let dir = tempfile::tempdir().unwrap();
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
        hotdesk: HotDesk::new(None),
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
    let other = add_tenant(&state, "other").await;
    Fixture {
        _mongo: mongo,
        dir,
        state,
        tenant,
        other,
    }
}

/// La v1 e le rotte del pannello (ascolto e download delle registrazioni).
fn app(state: &AppState) -> Router {
    Router::new()
        .merge(yggdrasil_server::api_v1::router(state.clone()))
        .merge(yggdrasil_server::panel_files::router(state.clone()))
}

/// Cookie di un utente con i soli permessi `grants`.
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
        Duration::from_secs(3600),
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

fn request(method: &str, uri: &str, cookie: &str) -> Request<Body> {
    Request::builder()
        .method(method)
        .uri(uri)
        .header(header::COOKIE, cookie)
        .body(Body::empty())
        .unwrap()
}

fn range_request(uri: &str, cookie: &str, range: &str) -> Request<Body> {
    Request::builder()
        .method("GET")
        .uri(uri)
        .header(header::COOKIE, cookie)
        .header(header::RANGE, range)
        .body(Body::empty())
        .unwrap()
}

fn json_request(method: &str, uri: &str, cookie: &str, body: Value) -> Request<Body> {
    Request::builder()
        .method(method)
        .uri(uri)
        .header(header::COOKIE, cookie)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(body.to_string()))
        .unwrap()
}

/// `PATCH` dell'interno come il `PUT …/options` di prima (spec §23.2): i
/// quattro campi che il form azzerava se assenti ci sono sempre.
fn options_request(uri: &str, cookie: &str, body: Value) -> Request<Body> {
    let mut body = body;
    let fields = body.as_object_mut().unwrap();
    for (name, default) in [
        ("class_of_service", Value::Null),
        ("max_devices", json!(1)),
        ("mobile_number", Value::Null),
        ("hot_desk", json!(false)),
    ] {
        fields.entry(name).or_insert(default);
    }
    json_request("PATCH", uri, cookie, body)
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

/// `PATCH` della sala al posto del `PUT` che la sostituiva (spec §25.1): i
/// campi che il corpo di prima lasciava ai predefiniti per assenza ci sono
/// sempre, espliciti. Registrazione e avviso assenti restavano com'erano.
fn room_patch(uri: &str, cookie: &str, body: Value) -> Request<Body> {
    let mut body = body;
    let fields = body.as_object_mut().unwrap();
    for (name, default) in [
        ("max_members", json!(50)),
        ("wait_for_admin", json!(false)),
        ("end_on_admin_leave", json!(false)),
        ("muted_on_join", json!(false)),
        ("announce_count", json!(true)),
        ("join_leave_sound", json!(false)),
        ("music_class", Value::Null),
        ("trunk_reachable", json!(false)),
    ] {
        fields.entry(name).or_insert(default);
    }
    json_request("PATCH", uri, cookie, body)
}

async fn send_raw(
    app: &Router,
    request: Request<Body>,
) -> (StatusCode, axum::http::HeaderMap, Vec<u8>) {
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let headers = response.headers().clone();
    let body = axum::body::to_bytes(response.into_body(), 8 * 1024 * 1024)
        .await
        .unwrap();
    (status, headers, body.to_vec())
}

async fn send(app: &Router, request: Request<Body>) -> (StatusCode, String) {
    let (status, _, body) = send_raw(app, request).await;
    (status, String::from_utf8_lossy(&body).into_owned())
}

fn json_of(body: &str) -> Value {
    serde_json::from_str(body).unwrap_or_else(|error| panic!("JSON non valido ({error}): {body}"))
}

async fn audit(tenant: &TenantContext) -> Vec<AuditEntry> {
    tenant
        .db
        .collection::<AuditEntry>(AUDIT_COLLECTION)
        .find(doc! {})
        .await
        .unwrap()
        .try_collect()
        .await
        .unwrap()
}

const DAY_MS: i64 = 86_400_000;

/// Metadati di una registrazione di acme che finisce `age_days` giorni fa.
fn meta(id: &str, file: &str, age_days: i64) -> RecordingMeta {
    let ended = DateTime::now().timestamp_millis() - age_days * DAY_MS;
    RecordingMeta {
        id: id.to_string(),
        linkedid: format!("call-{id}"),
        origin: RecordingOrigin::InboundRoute {
            id: "ingresso".to_string(),
            name: "ingresso".to_string(),
        },
        file: file.to_string(),
        started_at: DateTime::from_millis(ended - 60_000),
        ended_at: DateTime::from_millis(ended),
        duration_s: 60,
        size_bytes: AUDIO.len() as u64,
        caller: EXTERNAL.to_string(),
        called: "100".to_string(),
        extensions: vec!["100".to_string()],
        search_numbers: vec![EXTERNAL.to_string()],
        missing: false,
    }
}

/// Scrive il file di `file` (relativo alla radice) con `AUDIO`.
fn put_audio(f: &Fixture, file: &str) -> PathBuf {
    let path = recordings_root(f.dir.path()).join(file);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, AUDIO).unwrap();
    path
}

/// Registrazione con file e metadati.
async fn add_recording(f: &Fixture, id: &str, age_days: i64) -> PathBuf {
    let file = format!("acme/2026/06/15/rec-{id}.wav");
    let path = put_audio(f, &file);
    assert!(
        insert_recording(&f.tenant.db, &meta(id, &file, age_days))
            .await
            .unwrap()
    );
    path
}

async fn reader(f: &Fixture) -> String {
    cookie_for(
        &f.state,
        "acme",
        "reader",
        &[(Module::CallRecordings, Level::Lettura)],
    )
    .await
}

#[tokio::test]
async fn list_needs_call_recordings_read() {
    let f = fixture().await;
    let app = app(&f.state);
    add_recording(&f, "r1", 1).await;
    let nobody = cookie_for(
        &f.state,
        "acme",
        "cdr-only",
        &[(Module::Cdr, Level::Lettura)],
    )
    .await;
    for uri in [
        "/api/v1/recordings",
        "/api/v1/recordings/r1",
        "/api/v1/recordings/r1/audio",
        // Ascolto e download del pannello.
        "/acme/recordings/r1/audio",
        "/acme/recordings/r1/download",
        "/api/v1/settings/recordings",
    ] {
        let (status, _) = send(&app, request("GET", uri, &nobody)).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{uri}");
    }
    let reader = reader(&f).await;
    let (status, text) = send(&app, request("GET", "/api/v1/recordings", &reader)).await;
    assert_eq!(status, StatusCode::OK, "{text}");
    let page = json_of(&text);
    assert_eq!(page["items"].as_array().unwrap().len(), 1);
    assert!(page["next_cursor"].is_null(), "{text}");
    // Lo spazio usato sta nelle impostazioni delle registrazioni della v1.
    let (_, settings) = send(&app, request("GET", "/api/v1/settings/recordings", &reader)).await;
    assert_eq!(json_of(&settings)["used_bytes"], AUDIO.len());
    // Il percorso del file non esce.
    assert!(!text.contains("rec-r1.wav"), "{text}");
    // Lettura non cancella né cambia la conservazione.
    let (status, _) = send(&app, request("DELETE", "/api/v1/recordings/r1", &reader)).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = send(
        &app,
        json_request(
            "PATCH",
            "/api/v1/settings/recordings",
            &reader,
            json!({ "retention_days": 10 }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn list_masks_numbers_without_personal_data() {
    let f = fixture().await;
    let app = app(&f.state);
    add_recording(&f, "r1", 1).await;
    let plain = reader(&f).await;
    let (_, text) = send(&app, request("GET", "/api/v1/recordings", &plain)).await;
    assert!(!text.contains("3331234567"), "{text}");
    assert!(text.contains("+39 333"), "{text}");
    let row = &json_of(&text)["items"][0];
    assert_eq!(row["called"], "100");
    assert_eq!(row["extensions"], json!(["100"]));
    // Senza il permesso la ricerca per numero esterno non trova nulla (niente
    // oracolo); per interno sì.
    let (_, text) = send(
        &app,
        request("GET", "/api/v1/recordings?number=%2B393331234567", &plain),
    )
    .await;
    assert!(
        json_of(&text)["items"].as_array().unwrap().is_empty(),
        "{text}"
    );
    let (_, text) = send(
        &app,
        request("GET", "/api/v1/recordings?number=100", &plain),
    )
    .await;
    assert_eq!(json_of(&text)["items"].as_array().unwrap().len(), 1);
    let (_, text) = send(&app, request("GET", "/api/v1/recordings/r1", &plain)).await;
    assert!(!text.contains("3331234567"), "{text}");

    let personal = cookie_for(
        &f.state,
        "acme",
        "personal",
        &[
            (Module::CallRecordings, Level::Lettura),
            (Module::PersonalData, Level::Lettura),
        ],
    )
    .await;
    let (_, text) = send(&app, request("GET", "/api/v1/recordings", &personal)).await;
    assert_eq!(
        json_of(&text)["items"][0]["caller"],
        "+39 3331234567",
        "{text}"
    );
    let (_, text) = send(
        &app,
        request(
            "GET",
            "/api/v1/recordings?number=%2B393331234567",
            &personal,
        ),
    )
    .await;
    assert_eq!(json_of(&text)["items"].as_array().unwrap().len(), 1);
    // Filtro per origine non valido: 422.
    let (status, _) = send(
        &app,
        request("GET", "/api/v1/recordings?origin=boh", &plain),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
}

#[tokio::test]
async fn listening_is_audited_without_numbers() {
    let f = fixture().await;
    let app = app(&f.state);
    add_recording(&f, "r1", 1).await;
    let reader = reader(&f).await;

    let (status, headers, body) =
        send_raw(&app, request("GET", "/acme/recordings/r1/audio", &reader)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(headers.get(header::CONTENT_TYPE).unwrap(), "audio/wav");
    assert_eq!(body, AUDIO);
    assert!(headers.get(header::CONTENT_DISPOSITION).is_none());

    // Un pezzo, per il lettore del browser.
    let (status, headers, body) = send_raw(
        &app,
        range_request("/acme/recordings/r1/audio", &reader, "bytes=4-7"),
    )
    .await;
    assert_eq!(status, StatusCode::PARTIAL_CONTENT);
    assert_eq!(body, &AUDIO[4..8]);
    assert_eq!(
        headers
            .get(header::CONTENT_RANGE)
            .unwrap()
            .to_str()
            .unwrap(),
        format!("bytes 4-7/{}", AUDIO.len())
    );
    let (status, _, _) = send_raw(
        &app,
        range_request("/acme/recordings/r1/audio", &reader, "bytes=900-"),
    )
    .await;
    assert_eq!(status, StatusCode::RANGE_NOT_SATISFIABLE);

    let (status, headers, body) = send_raw(
        &app,
        request("GET", "/acme/recordings/r1/download", &reader),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, AUDIO);
    let disposition = headers
        .get(header::CONTENT_DISPOSITION)
        .unwrap()
        .to_str()
        .unwrap();
    assert!(disposition.starts_with("attachment; filename=\"registrazione-"));
    assert!(!disposition.contains("3331234567"), "{disposition}");

    let entries = audit(&f.tenant).await;
    let actions: Vec<&str> = entries.iter().map(|e| e.action.as_str()).collect();
    assert!(actions.contains(&"recording.listen"), "{actions:?}");
    assert!(actions.contains(&"recording.download"), "{actions:?}");
    for entry in &entries {
        assert_eq!(entry.user, "reader");
        assert_eq!(entry.subject, "r1");
        assert!(!format!("{entry:?}").contains("3331234567"));
    }
}

#[tokio::test]
async fn delete_needs_write_and_keeps_the_cdr_step() {
    let f = fixture().await;
    let app = app(&f.state);
    let path = add_recording(&f, "r1", 1).await;
    // Il registro ha il passo `recording` della chiamata.
    let step = recording_step(
        1_000,
        &RecordingOrigin::InboundRoute {
            id: "ingresso".to_string(),
            name: "ingresso".to_string(),
        },
    );
    let call = CdrRecord {
        id: "call-r1".to_string(),
        started_at: DateTime::now(),
        answered_at: None,
        ended_at: DateTime::now(),
        total_ms: 60_000,
        talk_ms: 0,
        direction: Direction::Inbound,
        caller: Party {
            kind: PartyKind::External,
            number: EXTERNAL.to_string(),
            name: None,
            e164: Some(EXTERNAL.to_string()),
            country: Some("IT".to_string()),
            contact: None,
        },
        callee: Party {
            kind: PartyKind::Extension,
            number: "100".to_string(),
            name: None,
            e164: None,
            country: None,
            contact: None,
        },
        outcome: OutcomeKind::Answered,
        answered_by: Some("100".to_string()),
        incomplete: false,
        steps: vec![step],
        search_numbers: vec![EXTERNAL.to_string()],
        search_extensions: vec!["100".to_string()],
    };
    insert_record(&f.tenant.db, &call).await.unwrap();

    let reader = reader(&f).await;
    let (status, _) = send(&app, request("DELETE", "/api/v1/recordings/r1", &reader)).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert!(path.exists());

    let writer = cookie_for(
        &f.state,
        "acme",
        "writer",
        &[
            (Module::CallRecordings, Level::Lettura),
            (Module::CallRecordings, Level::Scrittura),
        ],
    )
    .await;
    let (status, text) = send(&app, request("DELETE", "/api/v1/recordings/r1", &writer)).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{text}");
    assert!(!path.exists());
    assert!(get_recording(&f.tenant.db, "r1").await.unwrap().is_none());
    let (status, _) = send(&app, request("GET", "/api/v1/recordings/r1", &writer)).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = send(&app, request("DELETE", "/api/v1/recordings/r1", &writer)).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // Il passo del registro è rimasto.
    let stored = f
        .tenant
        .db
        .collection::<CdrRecord>(CDR_COLLECTION)
        .find_one(doc! { "_id": "call-r1" })
        .await
        .unwrap()
        .unwrap();
    assert!(stored.steps.iter().any(|s: &Step| s.kind == "recording"));
    // Chi e quando, nell'audit.
    let entries = audit(&f.tenant).await;
    assert!(
        entries
            .iter()
            .any(|e| e.action == "recording.delete" && e.user == "writer" && e.subject == "r1"),
        "{entries:?}"
    );
}

#[tokio::test]
async fn missing_file_gives_404_not_500() {
    let f = fixture().await;
    let app = app(&f.state);
    let path = add_recording(&f, "r1", 1).await;
    std::fs::remove_file(&path).unwrap();
    let reader = reader(&f).await;
    for uri in ["/acme/recordings/r1/audio", "/acme/recordings/r1/download"] {
        let (status, text) = send(&app, request("GET", uri, &reader)).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{uri}: {text}");
        assert!(text.contains("non c'è più"), "{text}");
    }
    // Resta nell'elenco, segnata «mancante»; nessun ascolto è stato audito.
    let (_, text) = send(&app, request("GET", "/api/v1/recordings", &reader)).await;
    assert_eq!(json_of(&text)["items"][0]["missing"], true, "{text}");
    assert!(audit(&f.tenant).await.is_empty());
    // Un percorso che esce dal tenant non si serve mai: 404.
    let outside = f.dir.path().join("segreto.wav");
    std::fs::write(&outside, b"segreto").unwrap();
    let mut escape = meta("r2", "acme/../../segreto.wav", 1);
    escape.file = "acme/../../segreto.wav".to_string();
    f.tenant
        .db
        .collection::<RecordingMeta>(RECORDINGS_COLLECTION)
        .insert_one(&escape)
        .await
        .unwrap();
    let (status, body) = send(&app, request("GET", "/acme/recordings/r2/audio", &reader)).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert!(!body.contains("segreto"));
}

#[tokio::test]
async fn retention_preview_counts_what_will_be_deleted() {
    let f = fixture().await;
    let app = app(&f.state);
    add_recording(&f, "recent", 10).await;
    add_recording(&f, "old", 40).await;
    add_recording(&f, "older", 100).await;
    let writer = cookie_for(
        &f.state,
        "acme",
        "writer",
        &[
            (Module::CallRecordings, Level::Lettura),
            (Module::CallRecordings, Level::Scrittura),
        ],
    )
    .await;
    let (status, text) = send(&app, request("GET", "/api/v1/settings/recordings", &writer)).await;
    assert_eq!(status, StatusCode::OK, "{text}");
    assert_eq!(json_of(&text)["retention_days"], 30);

    for (days, expected) in [(30, 2), (5, 3), (200, 0)] {
        let (status, text) = send(
            &app,
            request(
                "GET",
                &format!("/api/v1/settings/recordings/retention-preview?retention_days={days}"),
                &writer,
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{text}");
        assert_eq!(json_of(&text)["expired"], expected, "{days}: {text}");
    }
    // L'anteprima (prima `dry_run`) non salva nulla.
    let (_, text) = send(&app, request("GET", "/api/v1/settings/recordings", &writer)).await;
    assert_eq!(json_of(&text)["retention_days"], 30);

    for days in [0, 3651, 70_000] {
        for dry_run in [true, false] {
            let attempt = if dry_run {
                request(
                    "GET",
                    &format!("/api/v1/settings/recordings/retention-preview?retention_days={days}"),
                    &writer,
                )
            } else {
                json_request(
                    "PATCH",
                    "/api/v1/settings/recordings",
                    &writer,
                    json!({ "retention_days": days }),
                )
            };
            let (status, text) = send(&app, attempt).await;
            assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{days}: {text}");
            assert!(text.contains("1-3650"), "{text}");
        }
    }

    let (status, text) = send(
        &app,
        json_request(
            "PATCH",
            "/api/v1/settings/recordings",
            &writer,
            json!({ "retention_days": 60 }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    let saved = json_of(&text);
    assert_eq!(saved["retention_days"], 60);
    assert!(saved.get("preview").is_none());
    let (_, text) = send(&app, request("GET", "/api/v1/settings/recordings", &writer)).await;
    assert_eq!(json_of(&text)["retention_days"], 60);
    // Le registrazioni non si cancellano al salvataggio: lo fa il lavoro.
    let (_, text) = send(&app, request("GET", "/api/v1/recordings", &writer)).await;
    assert_eq!(json_of(&text)["items"].as_array().unwrap().len(), 3);
}

#[tokio::test]
async fn options_follow_the_object_permission() {
    let f = fixture().await;
    let app = app(&f.state);
    let db = &f.tenant.db;
    yggdrasil_telephony::trunk::create_trunk(
        db,
        "linea",
        "Linea",
        "sip.example.com",
        5060,
        "u",
        "p",
    )
    .await
    .unwrap();
    yggdrasil_telephony::route::create_outbound_route(
        db,
        "uscita",
        10,
        "_0X.",
        0,
        "",
        &yggdrasil_telephony::route::TrunkGroup::single("linea"),
        None,
    )
    .await
    .unwrap();
    yggdrasil_telephony::route::create_inbound_route(
        db,
        "ingresso",
        "linea",
        "any",
        &yggdrasil_telephony::route::Destination::new(
            yggdrasil_telephony::route::DestinationKind::Extension,
            "100",
        ),
    )
    .await
    .unwrap();
    yggdrasil_telephony::queue::create_queue(
        db,
        "500",
        "Assistenza",
        yggdrasil_telephony::queue::QueueStrategy::RingAll,
        vec!["100".to_string()],
    )
    .await
    .unwrap();
    yggdrasil_telephony::conference::create_room(
        db,
        &yggdrasil_telephony::conference::ConferenceRoom::new("Riunione", "700"),
    )
    .await
    .unwrap();

    let on = json!({ "enabled": true, "announce": false, "announce_sound": " avviso " });
    let routes = cookie_for(
        &f.state,
        "acme",
        "routes",
        &[
            (Module::Routes, Level::Lettura),
            (Module::Routes, Level::Scrittura),
        ],
    )
    .await;
    // Chi può modificare la rotta decide di registrare...
    for kind in ["inbound", "outbound"] {
        let uri = format!(
            "/api/v1/{kind}-routes/{}/record",
            if kind == "inbound" {
                "ingresso"
            } else {
                "uscita"
            }
        );
        let (status, text) = send(&app, json_request("PUT", &uri, &routes, on.clone())).await;
        assert_eq!(status, StatusCode::OK, "{kind}: {text}");
    }
    let (_, text) = send(
        &app,
        request("GET", "/api/v1/inbound-routes/ingresso", &routes),
    )
    .await;
    let route = json_of(&text);
    assert_eq!(route["record"]["enabled"], true, "{text}");
    assert_eq!(route["record"]["announce"], false);
    assert_eq!(route["record"]["announce_sound"], "avviso");
    let (_, text) = send(
        &app,
        request("GET", "/api/v1/outbound-routes/uscita", &routes),
    )
    .await;
    assert_eq!(json_of(&text)["record"]["enabled"], true, "{text}");
    // ...e un salvataggio della rotta che non manda l'opzione non la spegne.
    let (status, text) = send(
        &app,
        json_request(
            "PATCH",
            "/api/v1/outbound-routes/uscita",
            &routes,
            json!({
                "priority": 10,
                "pattern": "_0X.",
                "strip": 0,
                "prepend": "",
                "trunk": "linea",
                "caller_id": null,
            }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    let (_, text) = send(
        &app,
        request("GET", "/api/v1/outbound-routes/uscita", &routes),
    )
    .await;
    assert_eq!(json_of(&text)["record"]["enabled"], true, "{text}");
    // ...ma non ottiene l'accesso ai file.
    let (status, _) = send(&app, request("GET", "/api/v1/recordings", &routes)).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    // Chi ha solo i permessi sulle registrazioni non cambia l'opzione.
    let only_recordings = cookie_for(
        &f.state,
        "acme",
        "rec-admin",
        &[
            (Module::CallRecordings, Level::Lettura),
            (Module::CallRecordings, Level::Scrittura),
        ],
    )
    .await;
    let (status, _) = send(
        &app,
        json_request(
            "PUT",
            "/api/v1/inbound-routes/ingresso/record",
            &only_recordings,
            on.clone(),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    // Coda: `Queues`.
    let queues = cookie_for(
        &f.state,
        "acme",
        "queues",
        &[
            (Module::Queues, Level::Lettura),
            (Module::Queues, Level::Scrittura),
        ],
    )
    .await;
    let (_, text) = send(&app, request("GET", "/api/v1/queues/500", &queues)).await;
    assert_eq!(json_of(&text)["record"]["enabled"], false, "{text}");
    let mut settings = json!({
        "display_name": "Assistenza",
        "strategy": "ring_all",
        "members": ["100"],
        "announce_every_s": 30,
        "agent_ring_s": 15,
        "retry_s": 5,
        "record": { "enabled": true }
    });
    let (status, text) = send(
        &app,
        json_request("PATCH", "/api/v1/queues/500", &queues, settings.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    let (_, text) = send(&app, request("GET", "/api/v1/queues/500", &queues)).await;
    assert_eq!(json_of(&text)["record"]["enabled"], true, "{text}");
    assert_eq!(json_of(&text)["record"]["announce"], true);
    // Un `PATCH` senza `record` (prima un replace) non lo azzera.
    settings.as_object_mut().unwrap().remove("record");
    let (status, text) = send(
        &app,
        json_request("PATCH", "/api/v1/queues/500", &queues, settings),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    let (_, text) = send(&app, request("GET", "/api/v1/queues/500", &queues)).await;
    assert_eq!(json_of(&text)["record"]["enabled"], true, "{text}");

    // Interno: `Extensions`.
    let extensions = cookie_for(
        &f.state,
        "acme",
        "extensions",
        &[
            (Module::Extensions, Level::Lettura),
            (Module::Extensions, Level::Scrittura),
        ],
    )
    .await;
    let (status, text) = send(
        &app,
        options_request(
            "/api/v1/extensions/100",
            &extensions,
            json!({"max_devices": 1, "record_mode": "outbound", "record_on_demand": true}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    let (_, text) = send(&app, request("GET", "/api/v1/extensions/100", &extensions)).await;
    assert_eq!(json_of(&text)["record_mode"], "outbound", "{text}");
    assert_eq!(json_of(&text)["record_on_demand"], true);
    // Le opzioni avanzate senza i campi `record*` non li azzerano.
    let (status, text) = send(
        &app,
        options_request(
            "/api/v1/extensions/100",
            &extensions,
            json!({"max_devices": 2}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    let (_, text) = send(&app, request("GET", "/api/v1/extensions/100", &extensions)).await;
    assert_eq!(json_of(&text)["record_mode"], "outbound", "{text}");
    assert_eq!(json_of(&text)["record_on_demand"], true);
    let (status, _) = send(
        &app,
        options_request(
            "/api/v1/extensions/100",
            &extensions,
            json!({"record_mode": "tutto"}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);

    // Sala: `Conferences`.
    let rooms = cookie_for(
        &f.state,
        "acme",
        "rooms",
        &[
            (Module::Conferences, Level::Lettura),
            (Module::Conferences, Level::Scrittura),
        ],
    )
    .await;
    let (status, text) = send(
        &app,
        room_patch(
            "/api/v1/conference-rooms/700",
            &rooms,
            json!({ "name": "Riunione", "record": true, "record_announce_sound": "benvenuto" }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    assert_eq!(json_of(&text)["record"], true);
    assert_eq!(json_of(&text)["record_announce_sound"], "benvenuto");
    // Un replace senza `record` non lo azzera.
    let (status, text) = send(
        &app,
        room_patch(
            "/api/v1/conference-rooms/700",
            &rooms,
            json!({ "name": "Riunione 2" }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    let (_, text) = send(&app, request("GET", "/api/v1/conference-rooms/700", &rooms)).await;
    assert_eq!(json_of(&text)["record"], true, "{text}");
    assert_eq!(json_of(&text)["record_announce_sound"], "benvenuto");
    // Vuoto toglie l'audio dell'avviso, `record: false` spegne.
    let (_, text) = send(
        &app,
        room_patch(
            "/api/v1/conference-rooms/700",
            &rooms,
            json!({ "name": "Riunione 2", "record": false, "record_announce_sound": "" }),
        ),
    )
    .await;
    assert_eq!(json_of(&text)["record"], false, "{text}");
    assert!(json_of(&text)["record_announce_sound"].is_null());
}

#[tokio::test]
async fn cross_tenant_is_404() {
    let f = fixture().await;
    let app = app(&f.state);
    let path = add_recording(&f, "r1", 1).await;
    // La stessa riga, nel database dell'altro tenant, punta al file di acme.
    f.other
        .db
        .collection::<RecordingMeta>(RECORDINGS_COLLECTION)
        .insert_one(meta("x1", "acme/2026/06/15/rec-r1.wav", 1))
        .await
        .unwrap();
    let outsider = cookie_for(
        &f.state,
        "other",
        "outsider",
        &[
            (Module::CallRecordings, Level::Lettura),
            (Module::CallRecordings, Level::Scrittura),
        ],
    )
    .await;
    // L'id di acme non esiste per `other`, in nessuna operazione.
    for (method, uri) in [
        ("GET", "/api/v1/recordings/r1"),
        ("GET", "/api/v1/recordings/r1/audio"),
        // Ascolto e download del pannello.
        ("GET", "/other/recordings/r1/audio"),
        ("GET", "/other/recordings/r1/download"),
        ("DELETE", "/api/v1/recordings/r1"),
    ] {
        let (status, _) = send(&app, request(method, uri, &outsider)).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{method} {uri}");
    }
    // Nemmeno con metadati che puntano al file di un altro tenant.
    for uri in [
        "/api/v1/recordings/x1/audio",
        "/other/recordings/x1/audio",
        "/other/recordings/x1/download",
    ] {
        let (status, _) = send(&app, request("GET", uri, &outsider)).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{uri}");
    }
    let (status, _) = send(&app, request("DELETE", "/api/v1/recordings/x1", &outsider)).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert!(path.exists(), "il file di acme non va toccato");
    // L'elenco di `other` non vede quello di acme.
    let (_, text) = send(&app, request("GET", "/api/v1/recordings", &outsider)).await;
    assert!(json_of(&text)["items"].as_array().unwrap().is_empty());
    // Un utente di `other` non entra nelle rotte di acme: né nella v1 (il
    // tenant atteso va in `Yggdrasil-Tenant`) né nel pannello.
    let (status, _) = send(
        &app,
        tenant_request("GET", "/api/v1/recordings/r1", &outsider, "acme"),
    )
    .await;
    assert_ne!(status, StatusCode::OK);
    let (status, _) = send(&app, request("GET", "/acme/recordings/r1/audio", &outsider)).await;
    assert_ne!(status, StatusCode::OK);
    assert!(audit(&f.tenant).await.is_empty());
}
