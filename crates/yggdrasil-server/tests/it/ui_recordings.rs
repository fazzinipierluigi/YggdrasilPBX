//! Pannello delle registrazioni (Fase 2, pezzo 6, Task 8): la pagina con il
//! permesso `CallRecordings`, la voce nel menu, l'elenco con i numeri
//! censurati, il lettore nel dettaglio del registro solo con `CallRecordings:
//! Lettura`, la conservazione con l'anteprima e le opzioni «Registra»
//! cambiate con il permesso dell'oggetto. MongoDB è reale; i file audio non
//! servono (l'ascolto e il download sono delle rotte REST, provate in
//! `recordings_api.rs`).

use crate::common;

use axum::http::{StatusCode, header};
use axum::response::IntoResponse;
use axum_extra::extract::cookie::{Cookie, SignedCookieJar};
use mongodb::bson::DateTime;
use std::sync::Arc;
use tower::ServiceExt;
use yggdrasil_acl::{GrantEntry, Level, Module, Role, assign_roles};
use yggdrasil_auth::session::{TENANT_SESSIONS_COLLECTION, create_session};
use yggdrasil_db::{TenantDocument, TenantSlug, TenantStatus};
use yggdrasil_server::auth::SESSION_COOKIE_NAME;
use yggdrasil_server::services::astdb::HotDesk;
use yggdrasil_server::services::conferences;
use yggdrasil_server::services::extensions::{NewExtension, create_extension};
use yggdrasil_server::{AppState, TenantContext, ui};
use yggdrasil_telephony::cdr::record::{CdrRecord, Direction, OutcomeKind, Party, PartyKind, Step};
use yggdrasil_telephony::cdr::store::insert_record;
use yggdrasil_telephony::recording::{
    ExtensionRecordMode, RecordingMeta, RecordingOrigin, insert_recording,
};
use yggdrasil_ui::recordings::ANNOUNCE_BEEP_WARNING;

const DAY_MS: i64 = 86_400_000;
const EXTERNAL: &str = "+393331234567";

struct Fixture {
    _mongo: common::TestMongo,
    _dir: tempfile::TempDir,
    state: AppState,
}

/// Tenant `acme` con gli interni 100 e 101.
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
    state
        .mongo
        .control()
        .collection::<TenantDocument>("tenants")
        .insert_one(TenantDocument {
            slug: "acme".to_string(),
            display_name: "acme".to_string(),
            status: TenantStatus::Active,
            created_at: DateTime::now(),
        })
        .await
        .unwrap();
    let db = state.mongo.tenant(&TenantSlug::parse("acme").unwrap());
    yggdrasil_db::apply_pending(&db, &yggdrasil_telephony::TELEPHONY_MIGRATIONS)
        .await
        .unwrap();
    let fixture = Fixture {
        _mongo: mongo,
        _dir: dir,
        state,
    };
    for number in ["100", "101"] {
        create_extension(
            &fixture.state,
            &tenant(&fixture.state),
            NewExtension {
                number: number.to_string(),
                display_name: format!("Interno {number}"),
                outbound_caller_id: None,
            },
        )
        .await
        .unwrap();
    }
    fixture
}

fn tenant(state: &AppState) -> TenantContext {
    let slug = TenantSlug::parse("acme").unwrap();
    let db = state.mongo.tenant(&slug);
    TenantContext { slug, db }
}

/// Utente di `acme` con le sole grant indicate; il cookie della sessione.
async fn user_with(state: &AppState, username: &str, grants: &[(Module, Level)]) -> String {
    let slug = TenantSlug::parse("acme").unwrap();
    let db = state.mongo.tenant(&slug);
    let role = format!("ruolo-{username}");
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
    let user = yggdrasil_auth::user::create_user(&db, username, username, None, "password123")
        .await
        .unwrap();
    assign_roles(&state.mongo, &slug, &user.user_id, vec![role])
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
    let response = SignedCookieJar::new(state.key.clone())
        .add(Cookie::new(SESSION_COOKIE_NAME, session.token))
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

struct Reply {
    status: StatusCode,
    body: String,
}

impl Reply {
    fn json(&self) -> serde_json::Value {
        serde_json::from_str(&self.body).unwrap_or_else(|error| panic!("{error}: {}", self.body))
    }
}

async fn send(router: &axum::Router, request: axum::http::Request<axum::body::Body>) -> Reply {
    let response = router.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 16 * 1024 * 1024)
        .await
        .unwrap();
    Reply {
        status,
        body: String::from_utf8(bytes.to_vec()).unwrap(),
    }
}

async fn page(router: &axum::Router, uri: &str, cookie: &str) -> Reply {
    send(
        router,
        axum::http::Request::builder()
            .uri(uri)
            .header(header::COOKIE, cookie)
            .header(header::HOST, "pbx.example.it")
            .body(axum::body::Body::empty())
            .unwrap(),
    )
    .await
}

/// Chiamata di una server function come la fa il client WASM.
async fn call(router: &axum::Router, function: &str, body: &str, cookie: &str) -> Reply {
    send(
        router,
        axum::http::Request::builder()
            .method("POST")
            .uri(format!("/api/{function}"))
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
            .header(header::COOKIE, cookie)
            .header(header::HOST, "pbx.example.it:8443")
            .body(axum::body::Body::from(body.to_string()))
            .unwrap(),
    )
    .await
}

fn encode(value: &str) -> String {
    value
        .bytes()
        .map(|byte| match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' => {
                (byte as char).to_string()
            }
            _ => format!("%{byte:02X}"),
        })
        .collect()
}

/// Metadati di una registrazione di acme che finisce `age_days` giorni fa.
fn meta(id: &str, origin: RecordingOrigin, age_days: i64, missing: bool) -> RecordingMeta {
    let ended = DateTime::now().timestamp_millis() - age_days * DAY_MS;
    RecordingMeta {
        id: id.to_string(),
        linkedid: format!("call-{id}"),
        origin,
        file: format!("acme/2026/11/30/{id}.wav"),
        started_at: DateTime::from_millis(ended - 95_000),
        ended_at: DateTime::from_millis(ended),
        duration_s: 95,
        size_bytes: 1_500_000,
        caller: EXTERNAL.to_string(),
        called: "100".to_string(),
        extensions: vec!["100".to_string()],
        search_numbers: vec![EXTERNAL.to_string()],
        missing,
    }
}

async fn add_recordings(state: &AppState) {
    let db = tenant(state).db;
    let route = RecordingOrigin::InboundRoute {
        id: "ingresso".to_string(),
        name: "ingresso".to_string(),
    };
    let queue = RecordingOrigin::Queue {
        id: "500".to_string(),
        name: "Vendite".to_string(),
    };
    assert!(
        insert_recording(&db, &meta("r1", route, 1, false))
            .await
            .unwrap()
    );
    assert!(
        insert_recording(&db, &meta("r2", queue, 40, true))
            .await
            .unwrap()
    );
}

fn step(kind: &str, subject: &str, detail: &str, name: &str) -> Step {
    Step {
        offset_ms: 100,
        kind: kind.to_string(),
        subject: subject.to_string(),
        subject_kind: PartyKind::TenantNumber,
        outcome: None,
        duration_ms: None,
        detail: Some(detail.to_string()),
        from: None,
        name: Some(name.to_string()),
    }
}

/// Chiamata `call-r1` con il passo `recording` della rotta «ingresso».
async fn add_recorded_call(state: &AppState) {
    let started = DateTime::now().timestamp_millis() - DAY_MS;
    let record = CdrRecord {
        id: "call-r1".to_string(),
        started_at: DateTime::from_millis(started),
        answered_at: Some(DateTime::from_millis(started + 5_000)),
        ended_at: DateTime::from_millis(started + 100_000),
        total_ms: 100_000,
        talk_ms: 95_000,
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
        steps: vec![step("recording", "ingresso", "regola", "inbound_route")],
        search_numbers: vec![EXTERNAL.to_string()],
        search_extensions: vec!["100".to_string()],
    };
    insert_record(&tenant(state).db, &record).await.unwrap();
}

/// Il ruolo `privacy-admin`: registrazioni e dati personali.
const PRIVACY: [(Module, Level); 2] = [
    (Module::CallRecordings, Level::Scrittura),
    (Module::PersonalData, Level::Scrittura),
];

#[tokio::test]
async fn recordings_page_renders_for_privacy_admin() {
    let fixture = fixture().await;
    let router = ui::router(fixture.state.clone());
    add_recordings(&fixture.state).await;
    let privacy = user_with(&fixture.state, "privacy", &PRIVACY).await;

    let list = page(&router, "/acme/admin/recordings", &privacy).await;
    assert_eq!(list.status, StatusCode::OK, "{}", list.body);
    for expected in [
        // La voce nel menu, accanto al registro chiamate.
        "href=\"/acme/admin/recordings\"",
        ">Registrazioni</h1>",
        "data-name=\"RecordingsList\"",
        "data-key=\"r1\"",
        "data-key=\"r2\"",
        "Rotta in entrata ingresso",
        "Coda Vendite",
        // Con `PersonalData` il numero esterno è completo (formattato dal servizio).
        "+39 3331234567",
        "1:35",
        // Spazio usato: la somma dei metadati (2 × 1,5 MB).
        "3,0 MB",
        "href=\"/acme/recordings/r1/download\"",
        "File mancante",
        "Cancella",
        "data-name=\"RecordingSettings\"",
        "field-retention-days",
        // Nessun audio dell'avviso scelto: il bip.
        ANNOUNCE_BEEP_WARNING,
    ] {
        assert!(list.body.contains(expected), "{expected}: {}", list.body);
    }
    assert!(
        !list.body.contains("/acme/recordings/r2/download"),
        "{}",
        list.body
    );

    // Il filtro per origine: solo la coda.
    let queue = page(&router, "/acme/admin/recordings?origin=queue", &privacy).await;
    assert_eq!(queue.status, StatusCode::OK, "{}", queue.body);
    assert!(queue.body.contains("data-key=\"r2\""), "{}", queue.body);
    assert!(!queue.body.contains("data-key=\"r1\""), "{}", queue.body);

    // Chi legge soltanto vede i numeri censurati e nessun comando di
    // scrittura; ascolto e download restano.
    let reader = user_with(
        &fixture.state,
        "lettore",
        &[(Module::CallRecordings, Level::Lettura)],
    )
    .await;
    let masked = page(&router, "/acme/admin/recordings", &reader).await;
    assert_eq!(masked.status, StatusCode::OK, "{}", masked.body);
    assert!(!masked.body.contains("3331234567"), "{}", masked.body);
    // «Cancella» compare anche nel selettore delle date: la differenza fra chi
    // scrive e chi legge è un pulsante per ogni riga dell'elenco.
    let rows = list.body.matches("data-slot=\"grid-row\"").count();
    assert!(rows > 0, "{}", list.body);
    assert_eq!(
        list.body.matches(">Cancella<").count(),
        masked.body.matches(">Cancella<").count() + rows,
        "{}",
        masked.body
    );
    assert!(
        masked
            .body
            .contains("href=\"/acme/recordings/r1/download\""),
        "{}",
        masked.body
    );
    assert!(masked.body.contains("placeholder=\"Interno\""));
}

#[tokio::test]
async fn pages_forbidden_without_module() {
    let fixture = fixture().await;
    let router = ui::router(fixture.state.clone());
    add_recordings(&fixture.state).await;
    let other = user_with(
        &fixture.state,
        "altro",
        &[
            (Module::Extensions, Level::Scrittura),
            (Module::Cdr, Level::Lettura),
        ],
    )
    .await;
    // Senza `CallRecordings` la pagina è vietata e il menu non la offre.
    let extensions = page(&router, "/acme/admin/extensions", &other).await;
    assert_eq!(extensions.status, StatusCode::OK);
    assert!(!extensions.body.contains("href=\"/acme/admin/recordings\""));
    let reply = page(&router, "/acme/admin/recordings", &other).await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN);
    for (function, body) in [
        (
            "recordings_list",
            "tenant=acme&number=&from=&to=&extension=&origin=&page=0",
        ),
        ("recording_delete", "tenant=acme&id=r1"),
        ("recording_settings_get", "tenant=acme"),
        ("recording_retention_preview", "tenant=acme&days=10"),
        (
            "recording_settings_save",
            "tenant=acme&days=10&announce_sound=",
        ),
        ("cdr_call_recordings", "tenant=acme&call_id=call-r1"),
        (
            "record_route_get",
            "tenant=acme&direction=inbound&name=ingresso",
        ),
        (
            "record_route_save",
            "tenant=acme&direction=inbound&name=ingresso&payload=%7B%7D",
        ),
        ("record_queue_get", "tenant=acme&number=500"),
        ("record_queue_save", "tenant=acme&number=500&payload=%7B%7D"),
        ("record_room_get", "tenant=acme&number=800"),
        ("record_room_save", "tenant=acme&number=800&payload=%7B%7D"),
    ] {
        let reply = call(&router, function, body, &other).await;
        assert_eq!(reply.status, StatusCode::FORBIDDEN, "{function}");
    }
    // `Lettura` legge e ascolta ma non cancella né cambia la conservazione.
    let reader = user_with(
        &fixture.state,
        "lettore",
        &[(Module::CallRecordings, Level::Lettura)],
    )
    .await;
    for (function, body) in [
        ("recording_delete", "tenant=acme&id=r1"),
        ("recording_retention_preview", "tenant=acme&days=10"),
        (
            "recording_settings_save",
            "tenant=acme&days=10&announce_sound=",
        ),
    ] {
        let reply = call(&router, function, body, &reader).await;
        assert_eq!(reply.status, StatusCode::FORBIDDEN, "{function}");
    }
    let settings = call(&router, "recording_settings_get", "tenant=acme", &reader).await;
    assert_eq!(settings.status, StatusCode::OK, "{}", settings.body);
    assert_eq!(settings.json()["retention_days"], 30);
    // La registrazione è ancora lì.
    let db = tenant(&fixture.state).db;
    assert!(
        yggdrasil_telephony::recording::get_recording(&db, "r1")
            .await
            .unwrap()
            .is_some()
    );
}

#[tokio::test]
async fn player_only_with_call_recordings_read() {
    let fixture = fixture().await;
    let router = ui::router(fixture.state.clone());
    add_recordings(&fixture.state).await;
    add_recorded_call(&fixture.state).await;
    // Solo il registro: il passo `recording` c'è (l'icona «registrata»), ma
    // l'elenco dei tratti da ascoltare è vietato.
    let cdr_only = user_with(&fixture.state, "registro", &[(Module::Cdr, Level::Lettura)]).await;
    let search = call(
        &router,
        "cdr_search",
        "tenant=acme&number=&from=&to=&direction=&outcome=&page=0",
        &cdr_only,
    )
    .await;
    assert_eq!(search.status, StatusCode::OK, "{}", search.body);
    let steps = search.json()["rows"][0]["steps"].clone();
    assert_eq!(steps[0]["kind"], "recording", "{steps}");
    let denied = call(
        &router,
        "cdr_call_recordings",
        "tenant=acme&call_id=call-r1",
        &cdr_only,
    )
    .await;
    assert_eq!(denied.status, StatusCode::FORBIDDEN, "{}", denied.body);
    assert!(!denied.body.contains("r1"), "{}", denied.body);
    // Con `CallRecordings: Lettura`: i tratti della chiamata, senza il
    // percorso del file; un'altra chiamata non ne ha.
    let listener = user_with(
        &fixture.state,
        "ascolto",
        &[
            (Module::Cdr, Level::Lettura),
            (Module::CallRecordings, Level::Lettura),
        ],
    )
    .await;
    let found = call(
        &router,
        "cdr_call_recordings",
        "tenant=acme&call_id=call-r1",
        &listener,
    )
    .await;
    assert_eq!(found.status, StatusCode::OK, "{}", found.body);
    let items = found.json();
    assert_eq!(items.as_array().unwrap().len(), 1, "{items}");
    assert_eq!(items[0]["id"], "r1");
    assert_eq!(items[0]["origin"], "Rotta in entrata ingresso");
    assert_eq!(items[0]["duration_s"], 95);
    assert_eq!(items[0]["missing"], false);
    assert!(!found.body.contains(".wav"), "{}", found.body);
    let none = call(
        &router,
        "cdr_call_recordings",
        "tenant=acme&call_id=call-altra",
        &listener,
    )
    .await;
    assert_eq!(none.json().as_array().unwrap().len(), 0, "{}", none.body);
    // Il registro chiamate mostra la colonna «Registrata» a tutti e il
    // pulsante «Esporta» con i filtri della ricerca.
    let cdr = page(&router, "/acme/admin/cdr?direction=inbound", &cdr_only).await;
    assert_eq!(cdr.status, StatusCode::OK, "{}", cdr.body);
    assert!(
        cdr.body.contains("data-name=\"CdrRecorded\""),
        "{}",
        cdr.body
    );
    assert!(
        cdr.body
            .contains("href=\"/acme/cdr/export?direction=inbound\""),
        "{}",
        cdr.body
    );
}

#[tokio::test]
async fn retention_change_asks_confirmation_with_count() {
    let fixture = fixture().await;
    let router = ui::router(fixture.state.clone());
    add_recordings(&fixture.state).await;
    let privacy = user_with(&fixture.state, "privacy", &PRIVACY).await;
    // r2 è finita 40 giorni fa, r1 ieri: con 30 giorni (il predefinito) ne
    // scade una, con 365 nessuna, con 1 giorno ne scade una (r1 è di ieri
    // e finisce 24 ore prima di adesso: oltre il limite).
    let preview = |days: u32| format!("tenant=acme&days={days}");
    let thirty = call(
        &router,
        "recording_retention_preview",
        &preview(30),
        &privacy,
    )
    .await;
    assert_eq!(thirty.status, StatusCode::OK, "{}", thirty.body);
    assert_eq!(thirty.json(), 1);
    let year = call(
        &router,
        "recording_retention_preview",
        &preview(365),
        &privacy,
    )
    .await;
    assert_eq!(year.json(), 0);
    // L'anteprima non salva nulla.
    let settings = call(&router, "recording_settings_get", "tenant=acme", &privacy).await;
    assert_eq!(settings.json()["retention_days"], 30);
    // Fuori da 1-3650: il testo condiviso, sul campo.
    for days in [0, 3651] {
        let wrong = call(
            &router,
            "recording_retention_preview",
            &preview(days),
            &privacy,
        )
        .await;
        assert_eq!(wrong.status, StatusCode::BAD_REQUEST, "{days}");
        assert_eq!(wrong.json()["field"], "retention_days");
        assert_eq!(
            wrong.json()["message"],
            yggdrasil_ui::recordings::INVALID_RETENTION_DAYS
        );
    }
    // Il salvataggio vale e un audio che non esiste è rifiutato.
    let missing = call(
        &router,
        "recording_settings_save",
        "tenant=acme&days=7&announce_sound=assente",
        &privacy,
    )
    .await;
    assert_eq!(missing.status, StatusCode::BAD_REQUEST, "{}", missing.body);
    assert_eq!(missing.json()["field"], "announce_sound");
    let saved = call(
        &router,
        "recording_settings_save",
        &format!("tenant=acme&days=7&announce_sound={}", encode("")),
        &privacy,
    )
    .await;
    assert_eq!(saved.status, StatusCode::OK, "{}", saved.body);
    let settings = call(&router, "recording_settings_get", "tenant=acme", &privacy).await;
    assert_eq!(settings.json()["retention_days"], 7);
}

#[tokio::test]
async fn record_options_follow_the_object_permission() {
    let fixture = fixture().await;
    let router = ui::router(fixture.state.clone());
    let db = tenant(&fixture.state).db;
    yggdrasil_telephony::queue::create_queue(
        &db,
        "500",
        "Assistenza",
        yggdrasil_telephony::queue::QueueStrategy::RingAll,
        vec!["100".to_string()],
    )
    .await
    .unwrap();
    let room = serde_json::from_value(serde_json::json!({
        "name": "Riunione", "user_pin": { "set": "1111" }, "max_members": 10,
        "wait_for_admin": true, "muted_on_join": true, "announce_count": false,
        "join_leave_sound": true
    }))
    .unwrap();
    conferences::create(&fixture.state, &tenant(&fixture.state), "800", room)
        .await
        .unwrap();
    // Chi può modificare solo la coda cambia la sua opzione, senza alcun
    // accesso alle registrazioni.
    let queues = user_with(
        &fixture.state,
        "code",
        &[(Module::Queues, Level::Scrittura)],
    )
    .await;
    let option = |enabled: bool| {
        encode(
            &serde_json::json!({
                "enabled": enabled, "announce": true, "announce_sound": "",
                "mode": "none", "on_demand": false
            })
            .to_string(),
        )
    };
    let saved = call(
        &router,
        "record_queue_save",
        &format!("tenant=acme&number=500&payload={}", option(true)),
        &queues,
    )
    .await;
    assert_eq!(saved.status, StatusCode::OK, "{}", saved.body);
    let read = call(
        &router,
        "record_queue_get",
        "tenant=acme&number=500",
        &queues,
    )
    .await;
    assert_eq!(read.json()["form"]["enabled"], true, "{}", read.body);
    assert_eq!(read.json()["tenant_sound_set"], false);
    // Il resto della coda resta quello salvato.
    let queue = yggdrasil_telephony::queue::find_queue(&db, "500")
        .await
        .unwrap()
        .unwrap();
    assert!(queue.record.enabled);
    assert_eq!(queue.members, vec!["100".to_string()]);
    let listing = call(
        &router,
        "recordings_list",
        "tenant=acme&number=&from=&to=&extension=&origin=&page=0",
        &queues,
    )
    .await;
    assert_eq!(listing.status, StatusCode::FORBIDDEN);

    // Interno: regola e tasto.
    let extensions = user_with(
        &fixture.state,
        "interni",
        &[(Module::Extensions, Level::Scrittura)],
    )
    .await;
    // Un'opzione dell'interno che il pannello delle registrazioni non tocca.
    yggdrasil_server::services::extensions::set_options(
        &fixture.state,
        &tenant(&fixture.state),
        "101",
        yggdrasil_server::services::extensions::ExtensionOptions {
            class_of_service: None,
            max_devices: 3,
            mobile: None,
            hot_desk: false,
            can_record_sounds: Some(true),
            record_mode: None,
            record_on_demand: None,
            allowed_networks: None,
        },
    )
    .await
    .unwrap();
    let payload = encode(
        &serde_json::json!({
            "enabled": false, "announce": true, "announce_sound": "",
            "mode": "all", "on_demand": true
        })
        .to_string(),
    );
    let saved = call(
        &router,
        "record_extension_save",
        &format!("tenant=acme&number=101&payload={payload}"),
        &extensions,
    )
    .await;
    assert_eq!(saved.status, StatusCode::OK, "{}", saved.body);
    let extension = yggdrasil_telephony::extension::find_extension(&db, "101")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(extension.record_mode, ExtensionRecordMode::All);
    assert!(extension.record_on_demand);
    // Passa dal servizio: gli altri campi restano quelli salvati.
    assert_eq!(extension.max_devices, 3);
    assert!(extension.can_record_sounds);
    // Un valore della regola che non esiste è rifiutato.
    let wrong = encode(
        &serde_json::json!({
            "enabled": false, "announce": true, "announce_sound": "",
            "mode": "sempre", "on_demand": false
        })
        .to_string(),
    );
    let refused = call(
        &router,
        "record_extension_save",
        &format!("tenant=acme&number=101&payload={wrong}"),
        &extensions,
    )
    .await;
    assert_eq!(refused.status, StatusCode::BAD_REQUEST, "{}", refused.body);
    assert_eq!(refused.json()["field"], "mode");

    // Sala: registra e il resto della sala resta (PIN compresi).
    let rooms = user_with(
        &fixture.state,
        "sale",
        &[(Module::Conferences, Level::Scrittura)],
    )
    .await;
    let saved = call(
        &router,
        "record_room_save",
        &format!("tenant=acme&number=800&payload={}", option(true)),
        &rooms,
    )
    .await;
    assert_eq!(saved.status, StatusCode::OK, "{}", saved.body);
    let stored = yggdrasil_telephony::conference::find_room(&db, "800")
        .await
        .unwrap()
        .unwrap();
    assert!(stored.record);
    // Passa dal servizio: il resto della sala, PIN compreso, resta intatto.
    assert_eq!(stored.name, "Riunione");
    assert_eq!(stored.max_members, 10);
    assert!(stored.wait_for_admin && stored.muted_on_join && stored.join_leave_sound);
    assert!(!stored.announce_count);
    assert!(stored.user_pin.is_some());
}
