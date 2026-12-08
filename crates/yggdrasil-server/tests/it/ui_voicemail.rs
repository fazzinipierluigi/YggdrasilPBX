//! Pannello di caselle vocali, conferenze ed email (Fase 2, pezzo 5,
//! Task 9): pagine con il permesso del modulo, sezione della casella nella
//! pagina dell'interno, PIN e password solo in scrittura, lettore solo con
//! `PersonalData` e le destinazioni nuove nel selettore. MongoDB è reale, lo
//! spool è una cartella temporanea.

use crate::common;

use axum::http::{StatusCode, header};
use axum::response::IntoResponse;
use axum_extra::extract::cookie::{Cookie, SignedCookieJar};
use mongodb::bson::DateTime;
use std::path::Path;
use std::sync::Arc;
use tower::ServiceExt;
use yggdrasil_acl::{GrantEntry, Level, Module, Role, assign_roles};
use yggdrasil_auth::session::{TENANT_SESSIONS_COLLECTION, create_session};
use yggdrasil_db::{TenantDocument, TenantSlug, TenantStatus};
use yggdrasil_server::auth::SESSION_COOKIE_NAME;
use yggdrasil_server::services::astdb::HotDesk;
use yggdrasil_server::services::extensions::{NewExtension, create_extension};
use yggdrasil_server::services::{conferences, parking, settings, voicemail};
use yggdrasil_server::{AppState, TenantContext, ui};
use yggdrasil_telephony::route::{Destination, DestinationKind};
use yggdrasil_telephony::voicemail::Greeting;

struct Fixture {
    _mongo: common::TestMongo,
    _dir: tempfile::TempDir,
    state: AppState,
    spool: std::path::PathBuf,
}

/// Tenant `acme` con gli interni 100-102.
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
    let spool = yggdrasil_asterisk_supervisor::voicemail_spool_dir(dir.path());
    let fixture = Fixture {
        _mongo: mongo,
        _dir: dir,
        state,
        spool,
    };
    for number in ["100", "101", "102"] {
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
    location: Option<String>,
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
    let location = response
        .headers()
        .get(header::LOCATION)
        .map(|value| value.to_str().unwrap().to_string());
    let bytes = axum::body::to_bytes(response.into_body(), 16 * 1024 * 1024)
        .await
        .unwrap();
    Reply {
        status,
        location,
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

fn error_of(reply: &Reply) -> (Option<String>, String) {
    let value = reply.json();
    (
        value["field"].as_str().map(str::to_string),
        value["message"].as_str().unwrap_or_default().to_string(),
    )
}

/// Scrive il messaggio `index` della cartella `folder` (`INBOX`, `Old`)
/// nello spool della casella `number` di acme.
fn put_message(spool: &Path, number: &str, folder: &str, index: u32, callerid: &str) {
    let dir = spool.join("tenant-acme").join(number).join(folder);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join(format!("msg{index:04}.txt")),
        format!(
            ";\n; Message Information file\n;\n[message]\norigmailbox={number}\ncallerid={callerid}\norigtime=1795000000\nduration=12\n"
        ),
    )
    .unwrap();
    std::fs::write(dir.join(format!("msg{index:04}.wav")), b"RIFF").unwrap();
}

/// Casella 100 attiva con il PIN 4321.
async fn enable_box(state: &AppState) {
    let input = serde_json::from_value(serde_json::json!({
        "enabled": true, "pin": { "set": "4321" }
    }))
    .unwrap();
    voicemail::set_box(state, &tenant(state), "100", input)
        .await
        .unwrap();
}

/// Sala 800 «Riunione» con il PIN partecipanti 1111.
async fn add_room(state: &AppState) {
    let input = serde_json::from_value(serde_json::json!({
        "name": "Riunione", "user_pin": { "set": "1111" }
    }))
    .unwrap();
    conferences::create(state, &tenant(state), "800", input)
        .await
        .unwrap();
}

const ADMIN: [(Module, Level); 5] = [
    (Module::Voicemail, Level::Scrittura),
    (Module::Conferences, Level::Scrittura),
    (Module::Extensions, Level::Scrittura),
    (Module::Cdr, Level::Scrittura),
    (Module::PersonalData, Level::Lettura),
];

#[tokio::test]
async fn voicemail_pages_render_for_admin() {
    let fixture = fixture().await;
    let router = ui::router(fixture.state.clone());
    enable_box(&fixture.state).await;
    add_room(&fixture.state).await;
    put_message(&fixture.spool, "100", "INBOX", 0, "<101>");
    put_message(&fixture.spool, "100", "Old", 0, "<102>");
    let admin = user_with(&fixture.state, "admin", &ADMIN).await;

    let list = page(&router, "/acme/admin/voicemail", &admin).await;
    assert_eq!(list.status, StatusCode::OK, "{}", list.body);
    for expected in [
        "href=\"/acme/admin/voicemail\"",
        "href=\"/acme/admin/conferences\"",
        ">Telefonia<",
        ">Caselle vocali</h1>",
        "data-name=\"ListGrid\"",
        "href=\"/acme/admin/voicemail/100\"",
        "1 nuovo",
        "1 vecchio",
    ] {
        assert!(list.body.contains(expected), "{expected}: {}", list.body);
    }
    let messages = page(&router, "/acme/admin/voicemail/100", &admin).await;
    assert_eq!(messages.status, StatusCode::OK, "{}", messages.body);
    for expected in [
        ">Casella 100</h1>",
        "data-name=\"VoicemailMessages\"",
        ">Nuovo<",
        ">Vecchio<",
        "101",
        "Segna letto",
        "Cancella",
    ] {
        assert!(
            messages.body.contains(expected),
            "{expected}: {}",
            messages.body
        );
    }

    let rooms = page(&router, "/acme/admin/conferences", &admin).await;
    assert_eq!(rooms.status, StatusCode::OK, "{}", rooms.body);
    for expected in [
        ">Conferenze</h1>",
        "data-name=\"ListGrid\"",
        "Riunione",
        "href=\"/acme/admin/conferences/800\"",
        "Nuova sala",
    ] {
        assert!(rooms.body.contains(expected), "{expected}: {}", rooms.body);
    }
    let new_room = page(&router, "/acme/admin/conferences/new", &admin).await;
    assert_eq!(new_room.status, StatusCode::OK, "{}", new_room.body);
    assert!(new_room.body.contains(">Nuova sala di conferenza</h1>"));
    assert!(new_room.body.contains("data-name=\"EditPageHeader\""));
    for expected in [
        "&quot;max_members&quot;:50,",
        "&quot;announce_count&quot;:true",
    ] {
        assert!(
            new_room.body.contains(expected),
            "{expected}: {}",
            new_room.body
        );
    }
    let room = page(&router, "/acme/admin/conferences/800", &admin).await;
    assert_eq!(room.status, StatusCode::OK, "{}", room.body);
    for expected in [
        ">Modifica sala 800</h1>",
        "data-name=\"ConferenceLive\"",
        "Nessuno in sala",
        "Chiudi la sala",
    ] {
        assert!(room.body.contains(expected), "{expected}: {}", room.body);
    }
    // Senza l'applicazione ARI collegata i comandi rispondono 503 con un
    // messaggio chiaro.
    let reply = call(
        &router,
        "conference_room_command",
        "tenant=acme&number=800&command=lock",
        &admin,
    )
    .await;
    assert_eq!(
        reply.status,
        StatusCode::SERVICE_UNAVAILABLE,
        "{}",
        reply.body
    );
    assert!(error_of(&reply).1.contains("conferenze"), "{}", reply.body);

    // La sezione della casella nella pagina dell'interno, dopo il filtro.
    let extension = page(&router, "/acme/admin/extensions/100", &admin).await;
    assert_eq!(extension.status, StatusCode::OK, "{}", extension.body);
    let filter = extension
        .body
        .find("data-name=\"SecretaryFilterCard\"")
        .expect("filtro");
    let mailbox = extension
        .body
        .find("data-name=\"VoicemailBoxCard\"")
        .expect("casella");
    assert!(filter < mailbox, "la casella dopo il filtro segretaria");
    let section = &extension.body[mailbox..];
    for expected in ["Casella vocale", "1 nuovo", "1 vecchio", "Saluti"] {
        assert!(section.contains(expected), "{expected}: {section}");
    }

    // La sezione «Email» nelle impostazioni.
    let settings_page = page(&router, "/acme/admin/settings", &admin).await;
    assert_eq!(
        settings_page.status,
        StatusCode::OK,
        "{}",
        settings_page.body
    );
    for expected in [
        "data-name=\"EmailSettings\"",
        "Server SMTP",
        "Modello dell'email",
        "Invia una email di prova",
        "Lingua dei messaggi di sistema",
    ] {
        assert!(
            settings_page.body.contains(expected),
            "{expected}: {}",
            settings_page.body
        );
    }
}

#[tokio::test]
async fn pages_forbidden_without_module() {
    let fixture = fixture().await;
    let router = ui::router(fixture.state.clone());
    enable_box(&fixture.state).await;
    add_room(&fixture.state).await;
    let other = user_with(
        &fixture.state,
        "altro",
        &[(Module::Extensions, Level::Scrittura)],
    )
    .await;
    let extensions = page(&router, "/acme/admin/extensions", &other).await;
    assert_eq!(extensions.status, StatusCode::OK);
    assert!(!extensions.body.contains("href=\"/acme/admin/voicemail\""));
    assert!(!extensions.body.contains("href=\"/acme/admin/conferences\""));
    for uri in [
        "/acme/admin/voicemail",
        "/acme/admin/voicemail/100",
        "/acme/admin/conferences",
        "/acme/admin/conferences/new",
        "/acme/admin/conferences/800",
    ] {
        let reply = page(&router, uri, &other).await;
        assert_eq!(reply.status, StatusCode::FORBIDDEN, "{uri}");
    }
    for (function, body) in [
        ("voicemail_boxes_list", "tenant=acme"),
        ("voicemail_messages", "tenant=acme&number=100"),
        (
            "voicemail_message_move",
            "tenant=acme&number=100&folder=inbox&index=0&id=x&target=old",
        ),
        (
            "voicemail_message_delete",
            "tenant=acme&number=100&folder=inbox&index=0&id=x",
        ),
        ("conference_rooms_list", "tenant=acme"),
        ("conference_live", "tenant=acme&number=800"),
        (
            "conference_room_save",
            "tenant=acme&creating=true&payload=%7B%7D",
        ),
        ("conference_room_delete", "tenant=acme&number=800"),
        (
            "conference_participant_command",
            "tenant=acme&number=800&channel=c1&command=kick",
        ),
        (
            "conference_room_command",
            "tenant=acme&number=800&command=end",
        ),
        ("email_settings_get", "tenant=acme"),
        ("smtp_save", "tenant=acme&payload=%7B%7D"),
        ("smtp_clear", "tenant=acme"),
        ("smtp_test", "tenant=acme"),
        ("email_template_save", "tenant=acme&subject=x&body=y"),
    ] {
        let reply = call(&router, function, body, &other).await;
        assert_eq!(reply.status, StatusCode::FORBIDDEN, "{function}");
    }
    // `Elenco` legge ma non scrive; la casella dell'interno chiede
    // `Extensions: Scrittura` anche al salvataggio.
    let reader = user_with(
        &fixture.state,
        "lettore",
        &[
            (Module::Voicemail, Level::Elenco),
            (Module::Conferences, Level::Elenco),
            (Module::Extensions, Level::Lettura),
            (Module::Cdr, Level::Lettura),
        ],
    )
    .await;
    let reply = page(&router, "/acme/admin/conferences/new", &reader).await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN);
    for (function, body) in [
        (
            "voicemail_message_delete",
            "tenant=acme&number=100&folder=inbox&index=0&id=x",
        ),
        (
            "voicemail_message_move",
            "tenant=acme&number=100&folder=inbox&index=0&id=x&target=old",
        ),
        ("conference_room_delete", "tenant=acme&number=800"),
        (
            "conference_participant_command",
            "tenant=acme&number=800&channel=c1&command=mute",
        ),
        (
            "voicemail_box_save",
            "tenant=acme&number=100&payload=%7B%7D",
        ),
        ("voicemail_box_clear_pin", "tenant=acme&number=100"),
        ("smtp_save", "tenant=acme&payload=%7B%7D"),
        ("smtp_test", "tenant=acme"),
    ] {
        let reply = call(&router, function, body, &reader).await;
        assert_eq!(reply.status, StatusCode::FORBIDDEN, "{function}");
    }
    // Il lettore vede le pagine, senza i comandi di scrittura.
    let rooms = page(&router, "/acme/admin/conferences", &reader).await;
    assert_eq!(rooms.status, StatusCode::OK, "{}", rooms.body);
    assert!(!rooms.body.contains("Nuova sala"), "{}", rooms.body);
    let room = page(&router, "/acme/admin/conferences/800", &reader).await;
    assert_eq!(room.status, StatusCode::OK, "{}", room.body);
    assert!(!room.body.contains("Chiudi la sala"), "{}", room.body);
}

fn box_payload(pin: &str, email: &str) -> String {
    serde_json::json!({
        "enabled": true, "pin": pin, "email": email, "attach": true,
        "delete_after_email": false, "language": "", "max_seconds": 180,
        "max_messages": 100, "skip_pin_on_own_phone": false
    })
    .to_string()
}

#[tokio::test]
async fn box_options_in_the_extension_page() {
    let fixture = fixture().await;
    let router = ui::router(fixture.state.clone());
    let context = tenant(&fixture.state);
    enable_box(&fixture.state).await;
    let admin = user_with(&fixture.state, "admin", &ADMIN).await;

    // La sezione mostra le opzioni con i valori predefiniti.
    let extension = page(&router, "/acme/admin/extensions/100", &admin).await;
    assert_eq!(extension.status, StatusCode::OK, "{}", extension.body);
    let section = &extension.body[extension
        .body
        .find("data-name=\"VoicemailFallbacks\"")
        .expect("opzioni della casella")..];
    for label in [
        "Se non risponde",
        "Se è occupato",
        "Se non è registrato",
        "Squillo prima della casella",
    ] {
        assert!(section.contains(label), "{label}: {section}");
    }
    assert!(section.contains("id=\"field-vm-ring\""), "{section}");

    // Il salvataggio le porta all'interno.
    let mut payload: serde_json::Value = serde_json::from_str(&box_payload("", "")).unwrap();
    payload["on_busy"] = false.into();
    payload["ring_seconds"] = 40.into();
    let reply = call(
        &router,
        "voicemail_box_save",
        &format!(
            "tenant=acme&number=100&payload={}",
            encode(&payload.to_string())
        ),
        &admin,
    )
    .await;
    assert!(
        reply.status.is_success() || reply.status.is_redirection(),
        "{}",
        reply.body
    );
    let saved = yggdrasil_telephony::extension::find_extension(&context.db, "100")
        .await
        .unwrap()
        .unwrap();
    assert!(saved.vm_on_no_answer && !saved.vm_on_busy && saved.vm_on_unavailable);
    assert_eq!(saved.vm_ring_s, 40);
    let reply = call(
        &router,
        "voicemail_box_get",
        "tenant=acme&number=100",
        &admin,
    )
    .await;
    assert!(reply.body.contains("\"ring_seconds\":40"), "{}", reply.body);

    // Uno squillo fuori regola è rifiutato sul suo campo.
    payload["ring_seconds"] = 200.into();
    let reply = call(
        &router,
        "voicemail_box_save",
        &format!(
            "tenant=acme&number=100&payload={}",
            encode(&payload.to_string())
        ),
        &admin,
    )
    .await;
    assert_eq!(reply.status, StatusCode::BAD_REQUEST, "{}", reply.body);
    assert_eq!(
        error_of(&reply).0.as_deref(),
        Some("ring_seconds"),
        "{}",
        reply.body
    );
}

#[tokio::test]
async fn pin_field_is_write_only() {
    let fixture = fixture().await;
    let router = ui::router(fixture.state.clone());
    let context = tenant(&fixture.state);
    enable_box(&fixture.state).await;
    add_room(&fixture.state).await;
    let admin = user_with(&fixture.state, "admin", &ADMIN).await;

    // Casella: «impostato», mai il valore, nemmeno nel modulo.
    let extension = page(&router, "/acme/admin/extensions/100", &admin).await;
    assert_eq!(extension.status, StatusCode::OK, "{}", extension.body);
    assert!(!extension.body.contains("4321"), "{}", extension.body);
    let section = &extension.body[extension
        .body
        .find("data-name=\"VoicemailBoxCard\"")
        .expect("casella")..];
    assert!(section.contains("PIN impostato"), "{section}");
    assert!(section.contains("Togli il PIN"), "{section}");
    // Un salvataggio con il campo vuoto non cambia il PIN.
    let reply = call(
        &router,
        "voicemail_box_save",
        &format!(
            "tenant=acme&number=100&payload={}",
            encode(&box_payload("", "anna@example.it"))
        ),
        &admin,
    )
    .await;
    assert!(
        reply.status.is_success() || reply.status.is_redirection(),
        "{}",
        reply.body
    );
    let stored = yggdrasil_telephony::voicemail::get_box(&context.db, "100")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(stored.pin.expose(), "4321");
    assert_eq!(stored.email.as_deref(), Some("anna@example.it"));
    // Un PIN fuori regola è rifiutato sul suo campo.
    let reply = call(
        &router,
        "voicemail_box_save",
        &format!(
            "tenant=acme&number=100&payload={}",
            encode(&box_payload("12", ""))
        ),
        &admin,
    )
    .await;
    assert_eq!(reply.status, StatusCode::BAD_REQUEST, "{}", reply.body);
    assert_eq!(error_of(&reply).0.as_deref(), Some("pin"), "{}", reply.body);
    assert!(!reply.body.contains("12\""), "{}", reply.body);
    // «Togli il PIN» su una casella attiva: rifiutato, serve il PIN.
    let reply = call(
        &router,
        "voicemail_box_clear_pin",
        "tenant=acme&number=100",
        &admin,
    )
    .await;
    assert_eq!(reply.status, StatusCode::BAD_REQUEST, "{}", reply.body);
    // Spenta, il PIN si toglie.
    let input = serde_json::from_value(serde_json::json!({ "enabled": false })).unwrap();
    voicemail::set_box(&fixture.state, &context, "100", input)
        .await
        .unwrap();
    let reply = call(
        &router,
        "voicemail_box_clear_pin",
        "tenant=acme&number=100",
        &admin,
    )
    .await;
    assert!(
        reply.status.is_success() || reply.status.is_redirection(),
        "{}",
        reply.body
    );
    let status = voicemail::get_box(&fixture.state, &context, "100")
        .await
        .unwrap();
    assert!(!status.mailbox.pin_set);

    // Sala: i PIN non escono e restano se il campo è vuoto.
    let room = page(&router, "/acme/admin/conferences/800", &admin).await;
    assert!(!room.body.contains("1111"), "{}", room.body);
    assert!(room.body.contains("PIN impostato"), "{}", room.body);
    let room_payload = |clear_user_pin: bool| {
        serde_json::json!({
            "name": "Riunione", "number": "800", "user_pin": "", "admin_pin": "",
            "clear_user_pin": clear_user_pin, "clear_admin_pin": false,
            "max_members": 50, "wait_for_admin": false, "end_on_admin_leave": false,
            "muted_on_join": false, "announce_count": true, "join_leave_sound": false,
            "music_class": "", "trunk_reachable": false
        })
        .to_string()
    };
    let reply = call(
        &router,
        "conference_room_save",
        &format!(
            "tenant=acme&creating=false&payload={}",
            encode(&room_payload(false))
        ),
        &admin,
    )
    .await;
    assert_eq!(
        reply.location.as_deref(),
        Some("/acme/admin/conferences/800?salvato=1"),
        "{}",
        reply.body
    );
    let saved = conferences::get(&fixture.state, &context, "800")
        .await
        .unwrap();
    assert!(saved.user_pin_set);
    call(
        &router,
        "conference_room_save",
        &format!(
            "tenant=acme&creating=false&payload={}",
            encode(&room_payload(true))
        ),
        &admin,
    )
    .await;
    let saved = conferences::get(&fixture.state, &context, "800")
        .await
        .unwrap();
    assert!(!saved.user_pin_set);

    // SMTP: «impostata», mai la password; il campo vuoto la lascia.
    let smtp = serde_json::from_value(serde_json::json!({
        "host": "smtp.example.it", "port": 587, "user": "avvisi",
        "password": "segreta", "from": "pbx@example.it"
    }))
    .unwrap();
    settings::smtp_set(&fixture.state, &context, smtp)
        .await
        .unwrap();
    let settings_page = page(&router, "/acme/admin/settings", &admin).await;
    assert!(
        !settings_page.body.contains("segreta"),
        "{}",
        settings_page.body
    );
    assert!(
        settings_page.body.contains("Password impostata"),
        "{}",
        settings_page.body
    );
    let reply = call(&router, "email_settings_get", "tenant=acme", &admin).await;
    assert!(!reply.body.contains("segreta"), "{}", reply.body);
    // Stesso server, campo vuoto: la password resta.
    let payload = serde_json::json!({
        "host": "smtp.example.it", "port": 587, "security": "starttls",
        "user": "avvisi", "password": "", "from": "avvisi@example.it"
    })
    .to_string();
    let reply = call(
        &router,
        "smtp_save",
        &format!("tenant=acme&payload={}", encode(&payload)),
        &admin,
    )
    .await;
    assert!(
        reply.status.is_success() || reply.status.is_redirection(),
        "{}",
        reply.body
    );
    let stored = yggdrasil_telephony::settings::get_tenant_smtp(&context.db)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(stored.from, "avvisi@example.it");
    assert_eq!(stored.password.expose(), "segreta");
    // Host cambiato, campo vuoto: rifiutato sul campo della password, il
    // server salvato resta quello di prima.
    let payload = serde_json::json!({
        "host": "smtp2.example.it", "port": 465, "security": "tls",
        "user": "avvisi", "password": "", "from": "pbx@example.it"
    })
    .to_string();
    let reply = call(
        &router,
        "smtp_save",
        &format!("tenant=acme&payload={}", encode(&payload)),
        &admin,
    )
    .await;
    assert_eq!(reply.status.as_u16(), 422, "{}", reply.body);
    assert!(reply.body.contains("password"), "{}", reply.body);
    assert!(
        reply.body.contains("scrivi di nuovo la password"),
        "{}",
        reply.body
    );
    assert!(!reply.body.contains("segreta"), "{}", reply.body);
    let stored = yggdrasil_telephony::settings::get_tenant_smtp(&context.db)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(stored.host, "smtp.example.it");
    assert_eq!(stored.password.expose(), "segreta");
}

#[tokio::test]
async fn player_only_with_personal_data() {
    let fixture = fixture().await;
    let router = ui::router(fixture.state.clone());
    enable_box(&fixture.state).await;
    put_message(&fixture.spool, "100", "INBOX", 0, "\"Rossi\" <3331234567>");
    let rows = voicemail::messages(&fixture.state, &tenant(&fixture.state), "100", true)
        .await
        .unwrap();
    let id = rows[0].id.clone();
    let download = format!("/acme/voicemail-boxes/100/messages/inbox/0/{id}/download");

    let reader = user_with(
        &fixture.state,
        "lettore",
        &[(Module::Voicemail, Level::Elenco)],
    )
    .await;
    let masked = page(&router, "/acme/admin/voicemail/100", &reader).await;
    assert_eq!(masked.status, StatusCode::OK, "{}", masked.body);
    assert!(masked.body.contains("data-name=\"VoicemailMessages\""));
    assert!(
        !masked.body.contains("data-name=\"VoicemailPlayer\""),
        "{}",
        masked.body
    );
    assert!(!masked.body.contains(&download), "{}", masked.body);
    assert!(!masked.body.contains("3331234567"), "{}", masked.body);
    assert!(!masked.body.contains("Rossi"), "{}", masked.body);
    // Senza `Scrittura` niente «Segna letto» né «Cancella».
    assert!(!masked.body.contains("Segna letto"), "{}", masked.body);

    let privacy = user_with(
        &fixture.state,
        "privacy",
        &[
            (Module::Voicemail, Level::Elenco),
            (Module::PersonalData, Level::Lettura),
        ],
    )
    .await;
    let full = page(&router, "/acme/admin/voicemail/100", &privacy).await;
    assert_eq!(full.status, StatusCode::OK, "{}", full.body);
    assert!(
        full.body.contains("data-name=\"VoicemailPlayer\""),
        "{}",
        full.body
    );
    assert!(full.body.contains(&download), "{}", full.body);
    assert!(full.body.contains("Rossi"), "{}", full.body);
    assert!(
        !full.body.contains("<audio"),
        "lettore del registro: {}",
        full.body
    );
}

#[tokio::test]
async fn destination_picker_offers_voicemail_and_conference() {
    let fixture = fixture().await;
    let router = ui::router(fixture.state.clone());
    let context = tenant(&fixture.state);
    enable_box(&fixture.state).await;
    add_room(&fixture.state).await;
    let writer = user_with(
        &fixture.state,
        "scrittore",
        &[
            (Module::Ivr, Level::Scrittura),
            (Module::Parking, Level::Scrittura),
            (Module::Extensions, Level::Scrittura),
            (Module::Voicemail, Level::Elenco),
            (Module::Conferences, Level::Elenco),
        ],
    )
    .await;
    let new_ivr = page(&router, "/acme/admin/ivrs/new", &writer).await;
    assert_eq!(new_ivr.status, StatusCode::OK, "{}", new_ivr.body);
    for expected in [
        "value=\"voicemail\"",
        ">Casella vocale<",
        "value=\"voicemail_main\"",
        ">Accesso alla casella<",
        "value=\"conference\"",
        ">Conferenza<",
    ] {
        assert!(
            new_ivr.body.contains(expected),
            "{expected}: {}",
            new_ivr.body
        );
    }
    // Le scelte portano le caselle attive e le sale.
    let options = call(&router, "ivr_options", "tenant=acme", &writer).await;
    assert_eq!(options.status, StatusCode::OK, "{}", options.body);
    let value = options.json();
    assert_eq!(value["voicemail"][0]["number"], "100", "{value}");
    assert_eq!(value["conferences"][0]["number"], "800", "{value}");
    assert_eq!(
        value["conferences"][0]["display_name"], "Riunione",
        "{value}"
    );

    // La riserva di un lotto di parcheggio verso la casella, con il saluto.
    let payload = serde_json::json!({
        "name": "principale", "number": "750", "first_slot": 751,
        "slot_count": 3, "timeout_s": 120, "return_to_parker": true,
        "on_timeout": { "kind": "hangup", "number": "" },
        "fallback": { "kind": "voicemail", "number": "100", "greeting": "busy" },
        "music_class": "", "announce_slot": true
    })
    .to_string();
    let reply = call(
        &router,
        "parking_lot_save",
        &format!("tenant=acme&creating=true&payload={}", encode(&payload)),
        &writer,
    )
    .await;
    assert!(
        reply.status.is_success() || reply.status.is_redirection(),
        "{}",
        reply.body
    );
    let lot = parking::get(&fixture.state, &context, "principale")
        .await
        .unwrap();
    let mut expected = Destination::new(DestinationKind::Voicemail, "100");
    expected.greeting = Some(Greeting::Busy);
    assert_eq!(lot.fallback, expected);
    // La destinazione torna al modulo con il saluto.
    let reply = call(
        &router,
        "parking_lot_get",
        "tenant=acme&name=principale",
        &writer,
    )
    .await;
    let value = reply.json();
    assert_eq!(value["fallback"]["kind"], "voicemail", "{value}");
    assert_eq!(value["fallback"]["greeting"], "busy", "{value}");
}

#[tokio::test]
async fn inbound_route_keeps_the_voicemail_greeting() {
    use yggdrasil_server::services::routes::{
        NewInboundRoute, create_inbound_route, get_inbound_route,
    };
    use yggdrasil_server::services::trunks::{NewTrunk, create_trunk};
    let fixture = fixture().await;
    let router = ui::router(fixture.state.clone());
    let context = tenant(&fixture.state);
    enable_box(&fixture.state).await;
    create_trunk(
        &fixture.state,
        &context,
        NewTrunk {
            name: "sede".to_string(),
            display_name: "Sede".to_string(),
            host: "sip.example.it".to_string(),
            port: 5060,
            username: Some("utente".to_string()),
            password: Some("segreto".to_string()),
            auth_mode: None,
            caller_id: None,
        },
    )
    .await
    .unwrap();
    // Il saluto «occupato» scritto da REST.
    let mut destination = Destination::new(DestinationKind::Voicemail, "100");
    destination.greeting = Some(Greeting::Busy);
    create_inbound_route(
        &fixture.state,
        &context,
        NewInboundRoute {
            name: "segreteria".to_string(),
            trunk: "sede".to_string(),
            did: "0212345678".to_string(),
            destination: destination.clone(),
            external_class: None,
        },
    )
    .await
    .unwrap();
    let writer = user_with(
        &fixture.state,
        "rotte",
        &[
            (Module::Routes, Level::Scrittura),
            (Module::Trunks, Level::Elenco),
            (Module::Voicemail, Level::Elenco),
        ],
    )
    .await;
    // La pagina non offre una scelta del saluto che non verrebbe salvata.
    let detail = page(&router, "/acme/admin/inbound-routes/segreteria", &writer).await;
    assert_eq!(detail.status, StatusCode::OK, "{}", detail.body);
    assert!(
        detail.body.contains("data-name=\"GreetingKept\""),
        "{}",
        detail.body
    );
    // Salvata dal pannello senza cambiare nulla: il saluto resta.
    let saved = call(
        &router,
        "inbound_route_update",
        "tenant=acme&name=segreteria&trunk=sede&did=0212345678&destination_type=voicemail&destination_number=100&destination_priority=&external_class=&full_editor=true",
        &writer,
    )
    .await;
    assert!(
        saved.status.is_redirection() || saved.status.is_success(),
        "{}",
        saved.body
    );
    let route = get_inbound_route(&fixture.state, &context, "segreteria")
        .await
        .unwrap();
    assert_eq!(route.destination, destination);
    // Come la TUI: modulo completo senza priorità né saluto, con un altro
    // numero chiamato. Il saluto resta.
    let saved = call(
        &router,
        "inbound_route_update",
        "tenant=acme&name=segreteria&trunk=sede&did=0212345679&destination_type=voicemail&destination_number=100&full_editor=true",
        &writer,
    )
    .await;
    assert!(
        saved.status.is_redirection() || saved.status.is_success(),
        "{}",
        saved.body
    );
    let route = get_inbound_route(&fixture.state, &context, "segreteria")
        .await
        .unwrap();
    assert_eq!(route.did, "0212345679");
    assert_eq!(route.destination.greeting, Some(Greeting::Busy));
}

#[test]
fn shared_ranges_match_the_domain() {
    use yggdrasil_telephony::{conference, voicemail as vm};
    use yggdrasil_ui::call_apps::{
        ROOM_DEFAULT_MEMBERS, ROOM_MEMBERS_RANGE, VM_DEFAULT_MESSAGES, VM_DEFAULT_SECONDS,
        VM_MESSAGES_RANGE, VM_PIN_DIGITS, VM_SECONDS_RANGE,
    };
    assert_eq!(
        VM_SECONDS_RANGE,
        (*vm::MAX_SECONDS_RANGE.start(), *vm::MAX_SECONDS_RANGE.end())
    );
    assert_eq!(
        VM_MESSAGES_RANGE,
        (
            *vm::MAX_MESSAGES_RANGE.start(),
            *vm::MAX_MESSAGES_RANGE.end()
        )
    );
    assert_eq!(
        VM_PIN_DIGITS,
        (*vm::PIN_DIGITS.start(), *vm::PIN_DIGITS.end())
    );
    let defaults = vm::VoicemailBox::new("100");
    assert_eq!(VM_DEFAULT_SECONDS, defaults.max_seconds);
    assert_eq!(VM_DEFAULT_MESSAGES, defaults.max_messages);
    assert_eq!(
        yggdrasil_ui::call_apps::VM_RING_RANGE,
        yggdrasil_telephony::extension::VOICEMAIL_RING_RANGE_S
    );
    assert_eq!(
        yggdrasil_ui::call_apps::VM_DEFAULT_RING,
        yggdrasil_telephony::extension::VOICEMAIL_RING_DEFAULT_S
    );
    assert_eq!(
        ROOM_MEMBERS_RANGE,
        (
            *conference::MAX_MEMBERS_RANGE.start(),
            *conference::MAX_MEMBERS_RANGE.end()
        )
    );
    assert_eq!(
        ROOM_DEFAULT_MEMBERS,
        conference::ConferenceRoom::new("x", "800").max_members
    );
}
