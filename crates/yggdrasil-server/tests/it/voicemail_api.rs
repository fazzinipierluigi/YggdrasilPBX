//! Servizi e REST delle caselle vocali e delle impostazioni email (Fase 2,
//! pezzo 5, Task 8): configurazione della casella (permesso `Extensions`),
//! elenco, ascolto, download, spostamento e cancellazione dei messaggi
//! (permesso `Voicemail`, ascolto e download anche `PersonalData` e audit),
//! server SMTP e modello dell'email (permesso delle impostazioni del
//! tenant). MongoDB è reale, lo spool è una cartella temporanea.

use crate::common;

use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use mongodb::bson::{DateTime, doc};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tower::ServiceExt;
use yggdrasil_acl::{GrantEntry, Level, Module, Role, assign_roles};
use yggdrasil_db::{TenantDocument, TenantSlug, TenantStatus, apply_pending};
use yggdrasil_server::services::astdb::HotDesk;
use yggdrasil_server::services::audit::{AUDIT_COLLECTION, AuditEntry};
use yggdrasil_server::{AppState, TenantContext};
use yggdrasil_telephony::TELEPHONY_MIGRATIONS;
use yggdrasil_telephony::extension::create_extension;
use yggdrasil_telephony::settings::get_tenant_smtp;
use yggdrasil_telephony::voicemail::get_box;

struct Fixture {
    _mongo: common::TestMongo,
    _dir: tempfile::TempDir,
    state: AppState,
    tenant: TenantContext,
    spool: PathBuf,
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
    let spool = yggdrasil_asterisk_supervisor::voicemail_spool_dir(dir.path());
    Fixture {
        _mongo: mongo,
        _dir: dir,
        state,
        tenant,
        spool,
    }
}

fn app(state: &AppState) -> Router {
    Router::new()
        .merge(yggdrasil_server::voicemail::rest::router(state.clone()))
        .merge(yggdrasil_server::api_v1::router(state.clone()))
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

/// Stato, intestazioni e corpo grezzo.
async fn send_raw(
    app: &Router,
    request: Request<Body>,
) -> (StatusCode, axum::http::HeaderMap, Vec<u8>) {
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let headers = response.headers().clone();
    let body = axum::body::to_bytes(response.into_body(), 4 * 1024 * 1024)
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

/// Scrive il messaggio `index` della cartella `folder` (`INBOX`, `Old`)
/// nello spool della casella `number` di acme.
fn put_message(
    spool: &Path,
    number: &str,
    folder: &str,
    index: u32,
    origtime: i64,
    callerid: &str,
    audio: &[u8],
) {
    let dir = spool.join("tenant-acme").join(number).join(folder);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join(format!("msg{index:04}.txt")),
        format!(
            ";\n; Message Information file\n;\n[message]\norigmailbox={number}\ncallerid={callerid}\norigtime={origtime}\nduration=12\n"
        ),
    )
    .unwrap();
    std::fs::write(dir.join(format!("msg{index:04}.wav")), audio).unwrap();
}

/// Casella 100 attiva con il PIN 4321.
async fn enable_box(f: &Fixture, app: &Router) {
    let admin = cookie_for(
        &f.state,
        "acme",
        "box-admin",
        &[(Module::Extensions, Level::Scrittura)],
    )
    .await;
    let (status, text) = send(
        app,
        json_request(
            "PUT",
            "/acme/extensions/100/voicemail",
            &admin,
            json!({ "enabled": true, "pin": { "set": "4321" } }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{text}");
}

async fn audit(f: &Fixture) -> Vec<AuditEntry> {
    use futures::stream::TryStreamExt;
    f.tenant
        .db
        .collection::<AuditEntry>(AUDIT_COLLECTION)
        .find(doc! {})
        .await
        .unwrap()
        .try_collect()
        .await
        .unwrap()
}

#[tokio::test]
async fn box_get_never_returns_the_pin() {
    let f = fixture().await;
    let app = app(&f.state);
    let writer = cookie_for(
        &f.state,
        "acme",
        "w",
        &[(Module::Extensions, Level::Scrittura)],
    )
    .await;
    let voicemail_only = cookie_for(
        &f.state,
        "acme",
        "v",
        &[(Module::Voicemail, Level::Scrittura)],
    )
    .await;

    // Prima della configurazione: la casella spenta predefinita.
    let (status, text) = send(
        &app,
        request("GET", "/acme/extensions/100/voicemail", &writer),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    let view = json_of(&text);
    assert_eq!(view["enabled"], false);
    assert_eq!(view["pin_set"], false);
    assert_eq!(view["max_seconds"], 180);

    let (status, text) = send(
        &app,
        json_request(
            "PUT",
            "/acme/extensions/100/voicemail",
            &writer,
            json!({
                "enabled": true,
                "pin": { "set": "4321" },
                "email": "titolare@example.com",
                "max_seconds": 120,
            }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    assert!(!text.contains("4321"), "{text}");

    let (status, text) = send(
        &app,
        request("GET", "/acme/extensions/100/voicemail", &writer),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(!text.contains("4321"), "{text}");
    let view = json_of(&text);
    assert!(view.get("pin").is_none(), "{text}");
    assert_eq!(view["pin_set"], true);
    assert_eq!(view["enabled"], true);
    assert_eq!(view["max_seconds"], 120);
    assert_eq!(view["email"], "titolare@example.com");

    // Salvare senza PIN lo lascia com'è.
    let (status, _) = send(
        &app,
        json_request(
            "PUT",
            "/acme/extensions/100/voicemail",
            &writer,
            json!({ "enabled": true, "pin": "keep", "max_seconds": 60 }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let stored = get_box(&f.tenant.db, "100").await.unwrap().unwrap();
    assert_eq!(stored.pin.expose(), "4321");
    assert_eq!(stored.max_seconds, 60);

    // Un PIN non valido: 422 senza il valore nel messaggio.
    let (status, text) = send(
        &app,
        json_request(
            "PUT",
            "/acme/extensions/100/voicemail",
            &writer,
            json!({ "enabled": true, "pin": { "set": "12a" } }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(!text.contains("12a"), "{text}");
    // Interno inesistente: 404.
    let (status, _) = send(
        &app,
        request("GET", "/acme/extensions/999/voicemail", &writer),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // La casella si configura con il permesso degli interni, non con
    // `Voicemail`.
    for (method, body) in [("GET", None), ("PUT", Some(json!({ "enabled": false })))] {
        let request = match body {
            Some(body) => json_request(
                method,
                "/acme/extensions/100/voicemail",
                &voicemail_only,
                body,
            ),
            None => request(method, "/acme/extensions/100/voicemail", &voicemail_only),
        };
        let (status, _) = send(&app, request).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{method}");
    }
}

#[tokio::test]
async fn box_options_of_the_extension_are_saved_and_generated() {
    let f = fixture().await;
    let app = app(&f.state);
    let writer = cookie_for(
        &f.state,
        "acme",
        "w",
        &[(Module::Extensions, Level::Scrittura)],
    )
    .await;
    let box_url = "/acme/extensions/100/voicemail";

    // Predefinite: tutte accese, 20 s di squillo.
    let (status, text) = send(&app, request("GET", box_url, &writer)).await;
    assert_eq!(status, StatusCode::OK, "{text}");
    let view = json_of(&text);
    assert_eq!(view["on_no_answer"], true, "{text}");
    assert_eq!(view["on_busy"], true);
    assert_eq!(view["on_unavailable"], true);
    assert_eq!(view["ring_seconds"], 20);

    let (status, text) = send(
        &app,
        json_request(
            "PUT",
            box_url,
            &writer,
            json!({
                "enabled": true,
                "pin": { "set": "4321" },
                "on_busy": false,
                "on_unavailable": false,
                "ring_seconds": 35,
            }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    let view = json_of(&text);
    assert_eq!(view["on_no_answer"], true, "{text}");
    assert_eq!(view["on_busy"], false);
    assert_eq!(view["on_unavailable"], false);
    assert_eq!(view["ring_seconds"], 35);
    let extension = yggdrasil_telephony::extension::find_extension(&f.tenant.db, "100")
        .await
        .unwrap()
        .unwrap();
    assert!(extension.vm_on_no_answer && !extension.vm_on_busy && !extension.vm_on_unavailable);
    assert_eq!(extension.vm_ring_s, 35);
    // Il dialplan generato usa lo squillo salvato e salta i rami spenti.
    let dialplan =
        std::fs::read_to_string(f.state.asterisk_config_dir.join("extensions.conf")).unwrap();
    assert!(
        dialplan.contains("exten => 100,1,GotoIf($[\"${DB(ygg/acme/dnd/100)}\"=\"1\"]?dnd)\nsame => n,Gosub(tenant-acme-sys_dial,s,1(PJSIP/acme-100,35,,${CONTEXT},${EXTEN}))\n"),
        "{dialplan}"
    );
    assert!(
        dialplan.contains("\"=\"NOANSWER\"]?tenant-acme-vm_100,"),
        "{dialplan}"
    );
    assert!(
        !dialplan.contains("\"=\"BUSY\"]?tenant-acme-vm_100,"),
        "{dialplan}"
    );
    assert!(
        !dialplan.contains("\"=\"CHANUNAVAIL\"]?tenant-acme-vm_100,"),
        "{dialplan}"
    );

    // Uno squillo fuori regola: 422 sul campo, e nulla cambia (nemmeno la
    // casella).
    for seconds in [4, 121] {
        let (status, text) = send(
            &app,
            json_request(
                "PUT",
                box_url,
                &writer,
                json!({ "enabled": false, "ring_seconds": seconds }),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{text}");
        assert!(text.contains("squillo"), "{text}");
    }
    let (_, text) = send(&app, request("GET", box_url, &writer)).await;
    let view = json_of(&text);
    assert_eq!(view["enabled"], true, "{text}");
    assert_eq!(view["ring_seconds"], 35);
}

#[tokio::test]
async fn messages_list_masks_caller_without_personal_data() {
    let f = fixture().await;
    let app = app(&f.state);
    enable_box(&f, &app).await;
    put_message(
        &f.spool,
        "100",
        "INBOX",
        0,
        1_795_000_000,
        "\"Rossi\" <3331234567>",
        b"uno",
    );
    put_message(&f.spool, "100", "INBOX", 1, 1_795_000_100, "<102>", b"due");
    put_message(
        &f.spool,
        "100",
        "Old",
        0,
        1_794_000_000,
        "\"Bianchi\" <+390612345678>",
        b"tre",
    );
    let reader = cookie_for(&f.state, "acme", "r", &[(Module::Voicemail, Level::Elenco)]).await;
    let personal = cookie_for(
        &f.state,
        "acme",
        "p",
        &[
            (Module::Voicemail, Level::Elenco),
            (Module::PersonalData, Level::Lettura),
        ],
    )
    .await;
    let nobody = cookie_for(
        &f.state,
        "acme",
        "n",
        &[(Module::Extensions, Level::Scrittura)],
    )
    .await;

    // Elenco delle caselle con i contatori.
    let (status, text) = send(&app, request("GET", "/acme/voicemail-boxes", &reader)).await;
    assert_eq!(status, StatusCode::OK, "{text}");
    let boxes = json_of(&text);
    assert_eq!(boxes.as_array().unwrap().len(), 1, "{text}");
    assert_eq!(boxes[0]["extension"], "100");
    assert_eq!(boxes[0]["enabled"], true);
    assert_eq!(boxes[0]["new"], 2);
    assert_eq!(boxes[0]["old"], 1);
    assert!(!text.contains("4321"), "{text}");

    let (status, masked) = send(
        &app,
        request("GET", "/acme/voicemail-boxes/100/messages", &reader),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{masked}");
    for raw in [
        "3331234567",
        "333 1234 567",
        "Rossi",
        "612345678",
        "Bianchi",
    ] {
        assert!(!masked.contains(raw), "{raw} in {masked}");
    }
    let rows = json_of(&masked);
    let rows = rows.as_array().unwrap();
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[0]["folder"], "inbox");
    assert_eq!(rows[0]["index"], 0);
    assert_eq!(rows[0]["caller"], "+39 333 ••• •567");
    assert_eq!(rows[0]["duration_s"], 12);
    assert!(rows[0]["id"].as_str().unwrap().len() == 64);
    // Un interno non è un dato personale.
    assert_eq!(rows[1]["caller"], "102");
    assert_eq!(rows[2]["folder"], "old");

    let (status, visible) = send(
        &app,
        request("GET", "/acme/voicemail-boxes/100/messages", &personal),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let rows = json_of(&visible);
    assert_eq!(rows[0]["caller"], "+39 3331234567");
    assert_eq!(rows[0]["caller_name"], "Rossi");

    for uri in [
        "/acme/voicemail-boxes",
        "/acme/voicemail-boxes/100/messages",
    ] {
        let (status, _) = send(&app, request("GET", uri, &nobody)).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{uri}");
    }
    // Interno senza casella: 404.
    let (status, _) = send(
        &app,
        request("GET", "/acme/voicemail-boxes/101/messages", &reader),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn listening_needs_personal_data_and_is_audited() {
    let f = fixture().await;
    let app = app(&f.state);
    enable_box(&f, &app).await;
    put_message(
        &f.spool,
        "100",
        "INBOX",
        0,
        1_795_000_000,
        "\"Rossi\" <3331234567>",
        b"RIFF-audio",
    );
    let reader = cookie_for(
        &f.state,
        "acme",
        "r",
        &[(Module::Voicemail, Level::Scrittura)],
    )
    .await;
    let personal = cookie_for(
        &f.state,
        "acme",
        "p",
        &[
            (Module::Voicemail, Level::Elenco),
            (Module::PersonalData, Level::Lettura),
        ],
    )
    .await;
    let (_, text) = send(
        &app,
        request("GET", "/acme/voicemail-boxes/100/messages", &personal),
    )
    .await;
    let id = json_of(&text)[0]["id"].as_str().unwrap().to_string();
    let base = format!("/acme/voicemail-boxes/100/messages/inbox/0/{id}");

    // Senza `PersonalData`: niente audio, niente audit.
    for action in ["audio", "download"] {
        let (status, _) = send(&app, request("GET", &format!("{base}/{action}"), &reader)).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{action}");
    }
    assert!(audit(&f).await.is_empty());

    let (status, headers, body) =
        send_raw(&app, request("GET", &format!("{base}/audio"), &personal)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, b"RIFF-audio");
    assert_eq!(headers[header::CONTENT_TYPE], "audio/wav");
    assert!(headers.get(header::CONTENT_DISPOSITION).is_none());

    let (status, headers, body) =
        send_raw(&app, request("GET", &format!("{base}/download"), &personal)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, b"RIFF-audio");
    let disposition = headers[header::CONTENT_DISPOSITION].to_str().unwrap();
    assert!(disposition.starts_with("attachment"), "{disposition}");
    assert!(!disposition.contains("3331234567"), "{disposition}");

    // Un ascolto e un download: utente e casella, mai il chiamante.
    let entries = audit(&f).await;
    assert_eq!(entries.len(), 2, "{entries:?}");
    let actions: Vec<&str> = entries.iter().map(|e| e.action.as_str()).collect();
    assert_eq!(actions, ["voicemail.listen", "voicemail.download"]);
    for entry in &entries {
        assert_eq!(entry.user, "p");
        assert_eq!(entry.subject, "100");
        let text = format!("{entry:?}");
        assert!(!text.contains("3331234567") && !text.contains("Rossi"));
    }

    // La riga non è più quella: 409, senza audit.
    let stale = format!("/acme/voicemail-boxes/100/messages/inbox/1/{id}/audio");
    let (status, _) = send(&app, request("GET", &stale, &personal)).await;
    assert_eq!(status, StatusCode::CONFLICT);
    let other = format!(
        "/acme/voicemail-boxes/100/messages/inbox/0/{}/audio",
        "0".repeat(64)
    );
    let (status, _) = send(&app, request("GET", &other, &personal)).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(audit(&f).await.len(), 2);
}

#[tokio::test]
async fn delete_needs_write() {
    let f = fixture().await;
    let app = app(&f.state);
    enable_box(&f, &app).await;
    put_message(&f.spool, "100", "INBOX", 0, 1_795_000_000, "<101>", b"uno");
    put_message(&f.spool, "100", "INBOX", 1, 1_795_000_100, "<102>", b"due");
    let reader = cookie_for(
        &f.state,
        "acme",
        "r",
        &[
            (Module::Voicemail, Level::Lettura),
            (Module::PersonalData, Level::Lettura),
        ],
    )
    .await;
    let writer = cookie_for(
        &f.state,
        "acme",
        "w",
        &[(Module::Voicemail, Level::Scrittura)],
    )
    .await;
    let (_, text) = send(
        &app,
        request("GET", "/acme/voicemail-boxes/100/messages", &writer),
    )
    .await;
    let rows = json_of(&text);
    let first = rows[0]["id"].as_str().unwrap().to_string();
    let second = rows[1]["id"].as_str().unwrap().to_string();

    let row = format!("/acme/voicemail-boxes/100/messages/inbox/0/{first}");
    let (status, _) = send(&app, request("DELETE", &row, &reader)).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = send(
        &app,
        json_request(
            "PUT",
            &format!("{row}/folder"),
            &reader,
            json!({ "folder": "old" }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    let (status, _) = send(&app, request("DELETE", &row, &writer)).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    // La riga 0 ora è l'altro messaggio (rinumerato): 409.
    let (status, _) = send(&app, request("DELETE", &row, &writer)).await;
    assert_eq!(status, StatusCode::CONFLICT);

    // «Segna letto»: il secondo, ora all'indice 0, va fra i vecchi.
    let moved = format!("/acme/voicemail-boxes/100/messages/inbox/0/{second}/folder");
    let (status, text) = send(
        &app,
        json_request("PUT", &moved, &writer, json!({ "folder": "old" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    let (_, text) = send(
        &app,
        request("GET", "/acme/voicemail-boxes/100/messages", &writer),
    )
    .await;
    let rows = json_of(&text);
    assert_eq!(rows.as_array().unwrap().len(), 1, "{text}");
    assert_eq!(rows[0]["id"], second.as_str());
    assert_eq!(rows[0]["folder"], "old");
    assert!(!f.spool.join("tenant-acme/100/INBOX/msg0000.txt").exists());
    assert!(f.spool.join("tenant-acme/100/Old/msg0000.wav").exists());
}

#[tokio::test]
async fn smtp_password_is_write_only() {
    let f = fixture().await;
    let app = app(&f.state);
    let admin = cookie_for(&f.state, "acme", "a", &[(Module::Cdr, Level::Scrittura)]).await;
    let reader = cookie_for(&f.state, "acme", "r", &[(Module::Cdr, Level::Lettura)]).await;

    // Senza server: 404 nella v1 (prima 200 con `null`).
    let (status, text) = send(&app, request("GET", "/api/v1/settings/smtp", &reader)).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(json_of(&text)["error"]["code"], "not_found", "{text}");

    let body = json!({
        "host": "smtp.example.com",
        "port": 587,
        "security": "starttls",
        "user": "centralino",
        "password": "segreta-smtp",
        "from": "pbx@example.com",
    });
    let (status, _) = send(
        &app,
        json_request("PUT", "/api/v1/settings/smtp", &reader, body.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, text) = send(
        &app,
        json_request("PUT", "/api/v1/settings/smtp", &admin, body),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    assert!(!text.contains("segreta-smtp"));

    let (status, text) = send(&app, request("GET", "/api/v1/settings/smtp", &reader)).await;
    assert_eq!(status, StatusCode::OK);
    assert!(!text.contains("segreta-smtp"), "{text}");
    let view = json_of(&text);
    assert!(view.get("password").is_none(), "{text}");
    assert_eq!(view["password_set"], true);
    assert_eq!(view["host"], "smtp.example.com");
    assert_eq!(view["security"], "starttls");

    // Un PUT senza password verso lo stesso server non cancella quella
    // salvata.
    let (status, text) = send(
        &app,
        json_request(
            "PUT",
            "/api/v1/settings/smtp",
            &admin,
            json!({
                "host": "smtp.example.com",
                "port": 587,
                "security": "starttls",
                "user": "centralino",
                "from": "avvisi@example.com",
            }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    let stored = get_tenant_smtp(&f.tenant.db).await.unwrap().unwrap();
    assert_eq!(stored.password.expose(), "segreta-smtp");
    assert_eq!(stored.from, "avvisi@example.com");
    // Host, porta, utente o sicurezza cambiati senza password: 422, e la
    // password salvata non va mai al server nuovo (il salvataggio non
    // avviene, la prova userebbe ancora il server di prima).
    for changed in [
        ("host", json!("smtp-mio.example.org")),
        ("port", json!(2525)),
        ("user", json!("altro")),
        ("security", json!("none")),
    ] {
        let mut body = json!({
            "host": "smtp.example.com",
            "port": 587,
            "security": "starttls",
            "user": "centralino",
            "from": "pbx@example.com",
        });
        body[changed.0] = changed.1;
        let (status, text) = send(
            &app,
            json_request("PUT", "/api/v1/settings/smtp", &admin, body),
        )
        .await;
        assert_eq!(
            status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{}: {text}",
            changed.0
        );
        assert!(text.contains("password"), "{text}");
        assert!(!text.contains("segreta-smtp"), "{text}");
        let stored = get_tenant_smtp(&f.tenant.db).await.unwrap().unwrap();
        assert_eq!(stored.host, "smtp.example.com");
        assert_eq!(stored.port, 587);
        assert_eq!(stored.user, "centralino");
        assert_eq!(stored.password.expose(), "segreta-smtp");
    }
    // Con la password scritta di nuovo il server cambia.
    let (status, _) = send(
        &app,
        json_request(
            "PUT",
            "/api/v1/settings/smtp",
            &admin,
            json!({
                "host": "smtp2.example.com",
                "port": 465,
                "security": "tls",
                "user": "centralino",
                "password": "nuova-smtp",
                "from": "pbx@example.com",
            }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let stored = get_tenant_smtp(&f.tenant.db).await.unwrap().unwrap();
    assert_eq!(stored.password.expose(), "nuova-smtp");
    assert_eq!(stored.host, "smtp2.example.com");
    // Un valore non valido: 422.
    let (status, _) = send(
        &app,
        json_request(
            "PUT",
            "/api/v1/settings/smtp",
            &admin,
            json!({ "host": "", "port": 25, "from": "pbx@example.com" }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);

    // La prova verso un server che non risponde: esito senza segreti.
    let (status, _) = send(
        &app,
        json_request(
            "PUT",
            "/api/v1/settings/smtp",
            &admin,
            json!({
                "host": "127.0.0.1",
                "port": 1,
                "security": "none",
                "user": "centralino",
                "password": "nuova-smtp",
                "from": "pbx@example.com",
            }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = send(&app, request("POST", "/api/v1/settings/smtp/test", &reader)).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, text) = send(&app, request("POST", "/api/v1/settings/smtp/test", &admin)).await;
    assert_eq!(status, StatusCode::OK, "{text}");
    let outcome = json_of(&text);
    assert_eq!(outcome["sent"], false, "{text}");
    assert!(outcome["error"].as_str().is_some_and(|e| !e.is_empty()));
    assert!(!text.contains("nuova-smtp") && !text.contains("pbx@example.com"));

    // Modello dell'email: il predefinito, poi quello salvato.
    let (status, text) = send(
        &app,
        request("GET", "/api/v1/settings/email-template", &reader),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        json_of(&text)["subject"]
            .as_str()
            .unwrap()
            .contains("{mailbox}")
    );
    let (status, _) = send(
        &app,
        json_request(
            "PUT",
            "/api/v1/settings/email-template",
            &admin,
            json!({ "subject": "Messaggio per {mailbox}", "body": "Da {caller}" }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (_, text) = send(
        &app,
        request("GET", "/api/v1/settings/email-template", &reader),
    )
    .await;
    assert_eq!(json_of(&text)["subject"], "Messaggio per {mailbox}");

    // Cancellato il server, la lettura torna vuota.
    let (status, _) = send(&app, request("DELETE", "/api/v1/settings/smtp", &admin)).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, _) = send(&app, request("GET", "/api/v1/settings/smtp", &reader)).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[test]
fn every_new_route_declares_its_permission() {
    let declared: std::collections::BTreeSet<&str> =
        inventory::iter::<yggdrasil_acl::PermissionDeclaration>
            .into_iter()
            .map(|declaration| declaration.route)
            .collect();
    for route in [
        "GET /{tenant}/extensions/{number}/voicemail",
        "PUT /{tenant}/extensions/{number}/voicemail",
        "GET /{tenant}/voicemail-boxes",
        "GET /{tenant}/voicemail-boxes/{number}/messages",
        "GET /{tenant}/voicemail-boxes/{number}/messages/{folder}/{index}/{id}/audio",
        "GET /{tenant}/voicemail-boxes/{number}/messages/{folder}/{index}/{id}/download",
        "PUT /{tenant}/voicemail-boxes/{number}/messages/{folder}/{index}/{id}/folder",
        "DELETE /{tenant}/voicemail-boxes/{number}/messages/{folder}/{index}/{id}",
        "GET /api/v1/settings/smtp",
        "PUT /api/v1/settings/smtp",
        "DELETE /api/v1/settings/smtp",
        "POST /api/v1/settings/smtp/test",
        "GET /api/v1/settings/email-template",
        "PUT /api/v1/settings/email-template",
    ] {
        assert!(declared.contains(route), "{route}");
    }
}
