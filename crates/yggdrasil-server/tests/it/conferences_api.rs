//! Servizi e REST delle sale di conferenza (Fase 2, pezzo 5, Task 8): CRUD
//! con i PIN solo in scrittura, vista dal vivo con i numeri mascherati senza
//! `PersonalData`, comandi sulle sale vive (permesso `Conferences` in
//! scrittura, stesso registro delle sale dell'applicazione ARI), isolamento
//! fra tenant e passi del registro chiamate di casella e sala. MongoDB è
//! reale, Asterisk è un finto in memoria.

use crate::common;
use crate::services_fake;

use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use mongodb::bson::DateTime;
use serde_json::{Value, json};
use services_fake::FakeAri;
use std::sync::Arc;
use std::time::Duration;
use tower::ServiceExt;
use yggdrasil_acl::{GrantEntry, Level, Module, Role, assign_roles};
use yggdrasil_ari::{ActiveCall, ActiveCalls, AriCallEvent, AriChannel, CallEvent};
use yggdrasil_db::{TenantDocument, TenantSlug, TenantStatus, apply_pending};
use yggdrasil_server::call_services::{ServicesAri, ServicesContext, run_services};
use yggdrasil_server::cdr::collector::{Collector, StepOutcome};
use yggdrasil_server::services::astdb::HotDesk;
use yggdrasil_server::{AppState, TenantContext};
use yggdrasil_telephony::TELEPHONY_MIGRATIONS;
use yggdrasil_telephony::conference::{Role as RoomRole, join_session, list_sessions};
use yggdrasil_telephony::extension::create_extension;
use yggdrasil_ui::server::cdr::{CdrStepRow, step_columns, step_sentence};

struct Fixture {
    _mongo: common::TestMongo,
    dir: tempfile::TempDir,
    state: AppState,
    tenant: TenantContext,
    calls: tokio::sync::watch::Sender<ActiveCalls>,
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
    for number in ["100", "101", "102", "103"] {
        create_extension(&db, number, "Interno", slug.as_str())
            .await
            .unwrap();
    }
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
    let (calls, active_calls) = tokio::sync::watch::channel(ActiveCalls::Unavailable);
    let state = AppState {
        contacts_lookup: Default::default(),
        mongo: Arc::new(ctx),
        key: common::test_cookie_key(),
        shutdown: tokio_util::sync::CancellationToken::new(),
        asterisk_reload: Arc::new(tokio::sync::Notify::new()),
        asterisk_status: yggdrasil_asterisk_supervisor::status_channel().1,
        active_calls,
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
    Fixture {
        _mongo: mongo,
        dir,
        state,
        tenant,
        calls,
    }
}

/// La v1 e, per l'ascolto dei messaggi vocali, le rotte del pannello.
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

fn json_request(method: &str, uri: &str, cookie: &str, body: Value) -> Request<Body> {
    Request::builder()
        .method(method)
        .uri(uri)
        .header(header::COOKIE, cookie)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(body.to_string()))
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

/// `PATCH` della v1 al posto del `PUT` che sostituiva la sala (spec §25.1):
/// i campi che il corpo di prima lasciava ai predefiniti per assenza ci
/// sono sempre, espliciti. PIN, registrazione e avviso assenti restavano
/// com'erano anche prima.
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

async fn send(app: &Router, request: Request<Body>) -> (StatusCode, String) {
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let body = axum::body::to_bytes(response.into_body(), 1024 * 1024)
        .await
        .unwrap();
    (status, String::from_utf8_lossy(&body).into_owned())
}

fn json_of(body: &str) -> Value {
    serde_json::from_str(body).unwrap_or_else(|error| panic!("JSON non valido ({error}): {body}"))
}

fn room_body(name: &str, number: &str) -> Value {
    json!({
        "name": name,
        "number": number,
        "user_pin": "1111",
        "admin_pin": "2222",
        "max_members": 10,
    })
}

async fn writer(f: &Fixture) -> String {
    cookie_for(
        &f.state,
        "acme",
        "w",
        &[(Module::Conferences, Level::Scrittura)],
    )
    .await
}

async fn create(app: &Router, cookie: &str, name: &str, number: &str) {
    let (status, text) = send(
        app,
        json_request(
            "POST",
            "/api/v1/conference-rooms",
            cookie,
            room_body(name, number),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{text}");
}

fn active(channel: &str, caller: &str) -> ActiveCall {
    ActiveCall {
        channel_id: channel.to_string(),
        name: format!("PJSIP/acme-trunk-{channel}"),
        endpoint: "acme-trunk".to_string(),
        caller: caller.to_string(),
        connected: String::new(),
        state: "Up".to_string(),
        since_unix: 0,
    }
}

#[tokio::test]
async fn room_get_never_returns_pins() {
    let f = fixture().await;
    let app = app(&f.state);
    let writer = writer(&f).await;
    let reader = cookie_for(
        &f.state,
        "acme",
        "r",
        &[(Module::Conferences, Level::Elenco)],
    )
    .await;
    create(&app, &writer, "Riunione", "850").await;

    for uri in ["/api/v1/conference-rooms", "/api/v1/conference-rooms/850"] {
        let (status, text) = send(&app, request("GET", uri, &reader)).await;
        assert_eq!(status, StatusCode::OK, "{uri}: {text}");
        assert!(!text.contains("1111") && !text.contains("2222"), "{text}");
        assert!(!text.contains("\"user_pin\""), "{text}");
    }
    let (_, text) = send(
        &app,
        request("GET", "/api/v1/conference-rooms/850", &reader),
    )
    .await;
    let view = json_of(&text);
    assert_eq!(view["user_pin_set"], true);
    assert_eq!(view["admin_pin_set"], true);
    assert_eq!(view["max_members"], 10);

    // Modifica senza PIN: restano; `null` toglie quello dei moderatori
    // (prima `{"set": ""}`).
    let (status, text) = send(
        &app,
        room_patch(
            "/api/v1/conference-rooms/850",
            &writer,
            json!({ "name": "Riunione grande", "max_members": 20, "admin_pin": null }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    let stored = yggdrasil_telephony::conference::find_room(&f.tenant.db, "850")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(stored.user_pin.as_ref().map(|p| p.expose()), Some("1111"));
    assert!(stored.admin_pin.is_none());
    assert_eq!(stored.name, "Riunione grande");

    // Permessi: la sola lettura non scrive.
    let (status, _) = send(
        &app,
        json_request(
            "POST",
            "/api/v1/conference-rooms",
            &reader,
            room_body("Altra", "851"),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = send(
        &app,
        request("DELETE", "/api/v1/conference-rooms/850", &reader),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    // PIN non valido: 422 senza il valore.
    let mut bad = room_body("Altra", "851");
    bad["user_pin"] = json!("12x");
    let (status, text) = send(
        &app,
        json_request("POST", "/api/v1/conference-rooms", &writer, bad),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(!text.contains("12x"));
    // Numero già usato da un interno: 409.
    let (status, _) = send(
        &app,
        json_request(
            "POST",
            "/api/v1/conference-rooms",
            &writer,
            room_body("Doppia", "100"),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    let (status, _) = send(
        &app,
        request("DELETE", "/api/v1/conference-rooms/850", &writer),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, _) = send(
        &app,
        request("GET", "/api/v1/conference-rooms/850", &reader),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn live_view_masks_numbers() {
    let f = fixture().await;
    let app = app(&f.state);
    let writer = writer(&f).await;
    let reader = cookie_for(
        &f.state,
        "acme",
        "r",
        &[(Module::Conferences, Level::Elenco)],
    )
    .await;
    let personal = cookie_for(
        &f.state,
        "acme",
        "p",
        &[
            (Module::Conferences, Level::Elenco),
            (Module::PersonalData, Level::Lettura),
        ],
    )
    .await;
    create(&app, &writer, "Riunione", "850").await;
    join_session(&f.tenant.db, "850", "c1", RoomRole::Admin)
        .await
        .unwrap();
    join_session(&f.tenant.db, "850", "c2", RoomRole::User)
        .await
        .unwrap();
    yggdrasil_telephony::conference::set_muted(&f.tenant.db, "c2", true)
        .await
        .unwrap();
    f.calls
        .send(ActiveCalls::Known(vec![
            active("c1", "3331234567"),
            active("c2", "101"),
        ]))
        .unwrap();

    let (status, masked) = send(
        &app,
        request("GET", "/api/v1/conference-rooms/850/live", &reader),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{masked}");
    for raw in ["3331234567", "333 1234 567"] {
        assert!(!masked.contains(raw), "{raw} in {masked}");
    }
    let live = json_of(&masked);
    assert_eq!(live["number"], "850");
    assert_eq!(live["name"], "Riunione");
    assert_eq!(live["locked"], false);
    let members = live["participants"].as_array().unwrap();
    assert_eq!(members.len(), 2, "{masked}");
    assert_eq!(members[0]["channel"], "c1");
    assert_eq!(members[0]["caller"], "+39 333 ••• •567");
    assert_eq!(members[0]["role"], "admin");
    assert_eq!(members[0]["muted"], false);
    assert!(members[0]["joined_s"].as_u64().is_some());
    // Un interno resta com'è.
    assert_eq!(members[1]["caller"], "101");
    assert_eq!(members[1]["role"], "user");
    assert_eq!(members[1]["muted"], true);

    let (_, visible) = send(
        &app,
        request("GET", "/api/v1/conference-rooms/850/live", &personal),
    )
    .await;
    assert_eq!(
        json_of(&visible)["participants"][0]["caller"],
        "+39 3331234567"
    );

    // Canale senza chiamata nota: nessun numero.
    f.calls.send(ActiveCalls::Unavailable).unwrap();
    let (_, text) = send(
        &app,
        request("GET", "/api/v1/conference-rooms/850/live", &personal),
    )
    .await;
    assert_eq!(json_of(&text)["participants"][0]["caller"], Value::Null);
    let (status, _) = send(
        &app,
        request("GET", "/api/v1/conference-rooms/851/live", &personal),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn mute_kick_need_write() {
    let f = fixture().await;
    let app = app(&f.state);
    let writer = writer(&f).await;
    let reader = cookie_for(
        &f.state,
        "acme",
        "r",
        &[
            (Module::Conferences, Level::Lettura),
            (Module::PersonalData, Level::Lettura),
        ],
    )
    .await;
    create(&app, &writer, "Riunione", "850").await;
    join_session(&f.tenant.db, "850", "c1", RoomRole::User)
        .await
        .unwrap();
    let base = "/api/v1/conference-rooms/850";

    // Senza l'applicazione ARI connessa: 503 con un messaggio.
    let (status, text) = send(
        &app,
        request("POST", &format!("{base}/participants/c1/mute"), &writer),
    )
    .await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert!(!text.is_empty());

    // Il dispatcher, connesso, condivide lo stesso registro delle sale.
    let ari = Arc::new(FakeAri::default());
    let services: Arc<dyn ServicesAri> = ari.clone();
    let (events, receiver) = tokio::sync::mpsc::unbounded_channel();
    let context = ServicesContext::with_shared(f.state.mongo.clone(), &f.state.services);
    let dispatcher = tokio::spawn(run_services(services, context, receiver));
    events
        .send(yggdrasil_ari::StasisMessage {
            channel: String::new(),
            event: yggdrasil_ari::StasisEvent::Connected,
        })
        .unwrap();
    tokio::time::timeout(Duration::from_secs(5), async {
        while !f.state.services.is_attached() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("applicazione collegata");
    // La riconciliazione dopo `Connected` toglie le sessioni senza canale
    // vivo: si aspetta che lo faccia, poi si rimette in sala il canale.
    tokio::time::timeout(Duration::from_secs(10), async {
        while !list_sessions(&f.tenant.db, Some("850"))
            .await
            .unwrap()
            .is_empty()
        {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("riconciliazione dopo la connessione");
    tokio::time::sleep(Duration::from_millis(100)).await;
    join_session(&f.tenant.db, "850", "c1", RoomRole::User)
        .await
        .unwrap();

    for command in ["mute", "unmute", "kick"] {
        let (status, _) = send(
            &app,
            request(
                "POST",
                &format!("{base}/participants/c1/{command}"),
                &reader,
            ),
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{command}");
    }
    for command in ["lock", "unlock", "end"] {
        let (status, _) = send(&app, request("POST", &format!("{base}/{command}"), &reader)).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{command}");
    }
    assert!(!ari.has("mute c1 In") && !ari.has("hangup c1"));

    let (status, text) = send(
        &app,
        request("POST", &format!("{base}/participants/c1/mute"), &writer),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{text}");
    assert!(ari.has("mute c1 In"));
    let sessions = list_sessions(&f.tenant.db, Some("850")).await.unwrap();
    assert!(sessions[0].muted);
    let (status, _) = send(
        &app,
        request("POST", &format!("{base}/participants/c1/unmute"), &writer),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert!(ari.has("unmute c1 In"));

    // Canale che non è in questa sala: 404, nessuna azione.
    let (status, _) = send(
        &app,
        request("POST", &format!("{base}/participants/zz/kick"), &writer),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert!(!ari.has("hangup zz"));
    // Sala non aperta in memoria: il blocco è 404.
    let (status, _) = send(&app, request("POST", &format!("{base}/lock"), &writer)).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let (status, _) = send(
        &app,
        request("POST", &format!("{base}/participants/c1/kick"), &writer),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert!(ari.has("hangup c1"));
    let (status, _) = send(&app, request("POST", &format!("{base}/end"), &writer)).await;
    assert_eq!(status, StatusCode::NO_CONTENT);

    // Fermato il dispatcher, i comandi tornano a 503.
    drop(events);
    tokio::time::timeout(Duration::from_secs(5), dispatcher)
        .await
        .expect("dispatcher fermato")
        .unwrap();
    assert!(!f.state.services.is_attached());
    let (status, _) = send(
        &app,
        request("POST", &format!("{base}/participants/c1/mute"), &writer),
    )
    .await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
}

#[tokio::test]
async fn cross_tenant_is_404() {
    let f = fixture().await;
    let _other = add_tenant(&f.state, "other").await;
    let app = app(&f.state);
    let acme = writer(&f).await;
    let outsider = cookie_for(
        &f.state,
        "other",
        "o",
        &[
            (Module::Conferences, Level::Scrittura),
            (Module::Voicemail, Level::Scrittura),
            (Module::Extensions, Level::Scrittura),
            (Module::PersonalData, Level::Lettura),
        ],
    )
    .await;
    create(&app, &acme, "Riunione", "850").await;
    join_session(&f.tenant.db, "850", "c1", RoomRole::User)
        .await
        .unwrap();
    f.state
        .services
        .attach(Arc::new(FakeAri::default()) as Arc<dyn ServicesAri>);
    // Casella e messaggio di acme.
    yggdrasil_telephony::voicemail::set_box(&f.tenant.db, &{
        let mut mailbox = yggdrasil_telephony::voicemail::VoicemailBox::new("100");
        mailbox.enabled = true;
        mailbox.pin = yggdrasil_telephony::voicemail::Secret::new("4321");
        mailbox
    })
    .await
    .unwrap();
    let inbox = yggdrasil_asterisk_supervisor::voicemail_spool_dir(f.dir.path())
        .join("tenant-acme/100/INBOX");
    std::fs::create_dir_all(&inbox).unwrap();
    std::fs::write(
        inbox.join("msg0000.txt"),
        "[message]\ncallerid=<3331234567>\norigtime=1795000000\nduration=3\n",
    )
    .unwrap();
    std::fs::write(inbox.join("msg0000.wav"), b"audio").unwrap();
    let id = yggdrasil_telephony::voicemail::message_key("100", 1_795_000_000, "<3331234567>", 3);

    for uri in [
        "/api/v1/conference-rooms/850",
        "/api/v1/conference-rooms/850/live",
        "/api/v1/voicemail-boxes/100/messages",
        // Ascolto: la rotta del pannello e quella della v1.
        &format!("/other/voicemail-boxes/100/messages/inbox/0/{id}/audio"),
        &format!("/api/v1/voicemail-boxes/100/messages/{id}/audio"),
    ] {
        let (status, _) = send(&app, request("GET", uri, &outsider)).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{uri}");
    }
    for uri in [
        "/api/v1/conference-rooms/850/participants/c1/mute",
        "/api/v1/conference-rooms/850/participants/c1/kick",
        "/api/v1/conference-rooms/850/end",
    ] {
        let (status, _) = send(&app, request("POST", uri, &outsider)).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{uri}");
    }
    let (status, _) = send(
        &app,
        room_patch(
            "/api/v1/conference-rooms/850",
            &outsider,
            json!({ "name": "Presa" }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = send(
        &app,
        request("DELETE", "/api/v1/conference-rooms/850", &outsider),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = send(
        &app,
        request(
            "DELETE",
            &format!("/api/v1/voicemail-boxes/100/messages/{id}"),
            &outsider,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (_, text) = send(&app, request("GET", "/api/v1/conference-rooms", &outsider)).await;
    assert_eq!(json_of(&text)["items"], json!([]));
    let (_, text) = send(&app, request("GET", "/api/v1/voicemail-boxes", &outsider)).await;
    assert_eq!(json_of(&text)["items"], json!([]));
    // Niente è cambiato in acme.
    assert_eq!(
        list_sessions(&f.tenant.db, Some("850"))
            .await
            .unwrap()
            .len(),
        1
    );
    assert!(inbox.join("msg0000.wav").exists());
    // La sessione di un tenant non vale sull'altro: nella v1 il tenant
    // atteso va in `Yggdrasil-Tenant`.
    let (status, _) = send(
        &app,
        tenant_request("GET", "/api/v1/conference-rooms", &outsider, "acme"),
    )
    .await;
    assert!(
        matches!(
            status,
            StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN | StatusCode::NOT_FOUND
        ),
        "{status}"
    );
}

fn channel(id: &str, name: &str) -> AriChannel {
    serde_json::from_value(json!({
        "id": id,
        "name": name,
        "state": "Up",
        "caller": {"name": "", "number": "100"},
        "connected": {"name": "", "number": ""},
        "dialplan": {"context": "tenant-acme", "exten": "s", "priority": 1, "app_name": "", "app_data": ""},
        "creationtime": "2026-11-25T10:00:00.000+0100",
        "channelvars": {"CHANNEL(linkedid)": id}
    }))
    .unwrap()
}

const T0: i64 = 1_795_000_000_000;

fn at(offset_ms: i64, event: AriCallEvent) -> CallEvent {
    CallEvent::Event {
        at_ms: T0 + offset_ms,
        event,
    }
}

fn marker(offset_ms: i64, channel: &AriChannel, fields: &[(&str, &str)]) -> CallEvent {
    at(
        offset_ms,
        AriCallEvent::ChannelUserevent {
            channel: channel.clone(),
            eventname: "YggStep".to_string(),
            userevent: fields
                .iter()
                .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
                .collect(),
        },
    )
}

fn call(id: &str, steps: Vec<CallEvent>) -> Vec<CallEvent> {
    let channel = channel(id, &format!("PJSIP/acme-100-{id}"));
    let mut events = vec![at(0, AriCallEvent::ChannelCreated(channel.clone()))];
    events.extend(steps);
    events.push(at(
        60_000,
        AriCallEvent::ChannelHangupRequest {
            channel: channel.clone(),
            cause: Some(16),
        },
    ));
    events.push(at(
        60_010,
        AriCallEvent::ChannelDestroyed {
            channel,
            cause: 16,
            cause_txt: "Normal Clearing".to_string(),
        },
    ));
    events
}

fn rows(events: Vec<CallEvent>) -> Vec<CdrStepRow> {
    let mut collector = Collector::new();
    let done: Vec<_> = events
        .into_iter()
        .flat_map(|event| collector.apply(event))
        .collect();
    assert_eq!(done.len(), 1, "{done:#?}");
    let start = done[0].steps.first().map_or(T0, |step| step.at_ms);
    done[0]
        .steps
        .iter()
        .map(|step| CdrStepRow {
            offset_ms: step.at_ms - start,
            kind: step.kind.as_str().to_string(),
            subject: step.subject.clone(),
            external: step.subject_external,
            outcome: step.outcome.as_ref().map(StepOutcome::to_text),
            duration_ms: step.duration_ms,
            detail: step.detail.clone(),
            from: step.from.clone(),
            name: step.name.clone(),
        })
        .collect()
}

fn find<'a>(rows: &'a [CdrStepRow], kind: &str) -> &'a CdrStepRow {
    rows.iter()
        .find(|row| row.kind == kind)
        .unwrap_or_else(|| panic!("passo {kind} mancante: {rows:?}"))
}

#[tokio::test]
async fn cdr_shows_voicemail_and_conference_steps() {
    // Il dialplan generato porta i marcatori dei tre passi.
    let f = fixture().await;
    let app = app(&f.state);
    let writer = writer(&f).await;
    yggdrasil_telephony::voicemail::set_box(&f.tenant.db, &{
        let mut mailbox = yggdrasil_telephony::voicemail::VoicemailBox::new("100");
        mailbox.enabled = true;
        mailbox.pin = yggdrasil_telephony::voicemail::Secret::new("4321");
        mailbox
    })
    .await
    .unwrap();
    create(&app, &writer, "Riunione", "850").await;
    let dialplan = std::fs::read_to_string(f.dir.path().join("config/extensions.conf")).unwrap();
    for expected in [
        "UserEvent(YggStep,kind: voicemail,mailbox: 100)",
        "UserEvent(YggStep,kind: voicemail_end,status: ${VMSTATUS})",
        "UserEvent(YggStep,kind: voicemail_access,mailbox: 100)",
        "UserEvent(YggStep,kind: voicemail_access,mailbox: )",
        "UserEvent(YggStep,kind: conference,room: 850)",
    ] {
        assert!(dialplan.contains(expected), "{expected} manca");
    }

    // Messaggio lasciato: 25 s nella casella.
    let left = rows(call(
        "a1",
        vec![
            marker(
                5_000,
                &channel("a1", "PJSIP/acme-100-a1"),
                &[("kind", "voicemail"), ("mailbox", "101")],
            ),
            marker(
                30_000,
                &channel("a1", "PJSIP/acme-100-a1"),
                &[("kind", "voicemail_end"), ("status", "SUCCESS")],
            ),
        ],
    ));
    let step = find(&left, "voicemail");
    assert_eq!(step.subject, "101");
    assert_eq!(step.outcome.as_deref(), Some("messaggio lasciato"));
    assert_eq!(step.duration_ms, Some(25_000));
    assert_eq!(
        step_sentence(step),
        "Casella vocale 101 → messaggio lasciato (0:25)"
    );
    assert_eq!(
        step_columns(step),
        [
            "+0s",
            "Casella vocale",
            "casella 101",
            "messaggio lasciato",
            "0:25"
        ]
        .map(str::to_string)
    );

    // Riaggancio prima del bip: nessun messaggio.
    let hung_up = rows(call(
        "b1",
        vec![
            marker(
                5_000,
                &channel("b1", "PJSIP/acme-100-b1"),
                &[("kind", "voicemail"), ("mailbox", "101")],
            ),
            marker(
                8_000,
                &channel("b1", "PJSIP/acme-100-b1"),
                &[("kind", "voicemail_end"), ("status", "FAILED")],
            ),
        ],
    ));
    let step = find(&hung_up, "voicemail");
    assert_eq!(step.outcome.as_deref(), Some("nessun messaggio"));
    assert_eq!(step.duration_ms, Some(3_000));
    assert_eq!(step_columns(step)[3], "nessun messaggio");

    // Accesso alla casella e conferenza.
    let access = rows(call(
        "c1",
        vec![marker(
            1_000,
            &channel("c1", "PJSIP/acme-100-c1"),
            &[("kind", "voicemail_access"), ("mailbox", "100")],
        )],
    ));
    let step = find(&access, "voicemail_access");
    assert_eq!(step.subject, "100");
    assert_eq!(step_sentence(step), "Accesso alla casella 100");
    assert_eq!(step_columns(step)[1], "Accesso alla casella");
    let any_box = rows(call(
        "d1",
        vec![marker(
            1_000,
            &channel("d1", "PJSIP/acme-100-d1"),
            &[("kind", "voicemail_access"), ("mailbox", "")],
        )],
    ));
    assert_eq!(
        step_sentence(find(&any_box, "voicemail_access")),
        "Accesso alla casella"
    );

    let conference = rows(call(
        "e1",
        vec![marker(
            1_000,
            &channel("e1", "PJSIP/acme-100-e1"),
            &[("kind", "conference"), ("room", "850")],
        )],
    ));
    let step = find(&conference, "conference");
    assert_eq!(step.subject, "850");
    assert_eq!(step_sentence(step), "Conferenza nella sala 850");
    assert_eq!(
        step_columns(step)[..3],
        ["+0s", "Conferenza", "sala 850"].map(str::to_string)
    );
}

#[test]
fn every_new_route_declares_its_permission() {
    let declared: std::collections::BTreeSet<&str> =
        inventory::iter::<yggdrasil_acl::PermissionDeclaration>
            .into_iter()
            .map(|declaration| declaration.route)
            .collect();
    for route in [
        // Pezzo 7b: le sale nella v1, il `PUT` è un `PATCH`.
        "GET /api/v1/conference-rooms",
        "GET /api/v1/conference-rooms/{number}",
        "GET /api/v1/conference-rooms/{number}/live",
        "POST /api/v1/conference-rooms",
        "PATCH /api/v1/conference-rooms/{number}",
        "DELETE /api/v1/conference-rooms/{number}",
        "POST /api/v1/conference-rooms/{number}/participants/{channel}/mute",
        "POST /api/v1/conference-rooms/{number}/participants/{channel}/unmute",
        "POST /api/v1/conference-rooms/{number}/participants/{channel}/kick",
        "POST /api/v1/conference-rooms/{number}/lock",
        "POST /api/v1/conference-rooms/{number}/unlock",
        "POST /api/v1/conference-rooms/{number}/end",
    ] {
        assert!(declared.contains(route), "{route}");
    }
}
