//! Caselle vocali e registrazioni nella v1 (Fase 4, pezzo 7b, spec §13-§14): servizi e rotte,
//! Task 4 del piano. Fixture comune: `crate::config_v1`. Lo spool delle caselle è la cartella
//! dei dati della fixture (come in `voicemail_api.rs`), i metadati delle registrazioni si
//! scrivono col dominio (come in `recordings_api.rs`).

use crate::config_v1::{App, Auth, ConfigFx, ReloadCounter, Reply, config_fixture, send};

use axum::Router;
use axum::http::{Request, StatusCode, header};
use mongodb::bson::DateTime;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use tower::ServiceExt;
use yggdrasil_acl::{Level, Module};
use yggdrasil_server::api_v1::ApiError;
use yggdrasil_server::recordings::recordings_root;
use yggdrasil_server::services::ServiceError;
use yggdrasil_server::services::voicemail::{self as voicemail, BoxPatch};
use yggdrasil_server::voicemail::spool::Folder;
use yggdrasil_telephony::recording::{
    RecordingMeta, RecordingOrigin, get_recording, insert_recording,
};
use yggdrasil_telephony::voicemail::{Secret, VoicemailBox, get_box, set_box};

// --- Aiuti ---

const DAY_MS: i64 = 86_400_000;
const EXTERNAL: &str = "+393331234567";
const AUDIO: &[u8] = b"RIFF0123456789abcdef";

/// Risposta grezza (anche non JSON).
struct RawReply {
    status: StatusCode,
    headers: axum::http::HeaderMap,
    bytes: Vec<u8>,
}

impl RawReply {
    fn json(&self) -> Value {
        serde_json::from_slice(&self.bytes).unwrap_or(Value::Null)
    }
}

/// `GET` con le intestazioni `headers`, corpo grezzo.
async fn get_raw(router: &Router, uri: &str, auth: &Auth, headers: &[(&str, &str)]) -> RawReply {
    let mut request = Request::builder().method("GET").uri(uri);
    match auth {
        Auth::None => {}
        Auth::Cookie(cookie) => request = request.header(header::COOKIE, cookie),
        Auth::Bearer(token) => {
            request = request.header(header::AUTHORIZATION, format!("Bearer {token}"))
        }
    }
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    let response = router
        .clone()
        .oneshot(request.body(axum::body::Body::empty()).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let headers = response.headers().clone();
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap()
        .to_vec();
    RawReply {
        status,
        headers,
        bytes,
    }
}

fn expect(reply: &Reply, status: StatusCode, what: &str) {
    assert_eq!(reply.status, status, "{what}: {}", reply.body);
}

fn items(reply: &Reply) -> Vec<Value> {
    reply.body["items"]
        .as_array()
        .unwrap_or_else(|| panic!("senza items: {}", reply.body))
        .clone()
}

fn ids(reply: &Reply) -> Vec<String> {
    items(reply)
        .iter()
        .map(|item| item["id"].as_str().unwrap().to_string())
        .collect()
}

fn rfc3339_of(millis: i64) -> String {
    DateTime::from_millis(millis)
        .try_to_rfc3339_string()
        .unwrap()
}

async fn add_extension(db: &mongodb::Database, slug: &str, number: &str) {
    yggdrasil_telephony::extension::create_extension(db, number, number, slug)
        .await
        .unwrap();
}

/// Casella `number` attiva con il PIN 4321 (interno creato qui).
async fn enable_box(db: &mongodb::Database, slug: &str, number: &str) {
    add_extension(db, slug, number).await;
    let mailbox = VoicemailBox {
        enabled: true,
        pin: Secret::new("4321"),
        ..VoicemailBox::new(number)
    };
    set_box(db, &mailbox).await.unwrap();
}

fn spool(cfx: &ConfigFx) -> PathBuf {
    yggdrasil_asterisk_supervisor::voicemail_spool_dir(&cfx.state().asterisk_data_dir)
}

/// Scrive il messaggio `index` della cartella `folder` (`INBOX`, `Old`)
/// nello spool della casella `number` del tenant `slug`.
#[allow(clippy::too_many_arguments)]
fn put_message(
    spool: &Path,
    slug: &str,
    number: &str,
    folder: &str,
    index: u32,
    origtime: i64,
    callerid: &str,
    audio: &[u8],
) {
    let dir = spool
        .join(format!("tenant-{slug}"))
        .join(number)
        .join(folder);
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

/// Metadati di una registrazione di `slug` iniziata a `started_ms`.
fn meta(slug: &str, id: &str, started_ms: i64) -> RecordingMeta {
    RecordingMeta {
        id: id.to_string(),
        linkedid: format!("call-{id}"),
        origin: RecordingOrigin::InboundRoute {
            id: "ingresso".to_string(),
            name: "ingresso".to_string(),
        },
        file: format!("{slug}/2026/06/15/rec-{id}.wav"),
        started_at: DateTime::from_millis(started_ms),
        ended_at: DateTime::from_millis(started_ms + 60_000),
        duration_s: 60,
        size_bytes: AUDIO.len() as u64,
        caller: EXTERNAL.to_string(),
        called: "100".to_string(),
        extensions: vec!["100".to_string()],
        search_numbers: vec![EXTERNAL.to_string()],
        missing: false,
    }
}

/// Scrive file e metadati della registrazione; il percorso del file.
async fn add_recording(
    cfx: &ConfigFx,
    db: &mongodb::Database,
    recording: RecordingMeta,
) -> PathBuf {
    let path = recordings_root(&cfx.state().asterisk_data_dir).join(&recording.file);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, AUDIO).unwrap();
    assert!(insert_recording(db, &recording).await.unwrap());
    path
}

/// Registrazione di acme finita `age_days` giorni fa.
async fn aged_recording(cfx: &ConfigFx, id: &str, age_days: i64) -> PathBuf {
    let started = DateTime::now().timestamp_millis() - age_days * DAY_MS - 60_000;
    add_recording(cfx, &cfx.acme().db, meta("acme", id, started)).await
}

/// Voci per leggere tutto: interni, caselle, registrazioni e dati personali.
fn reader_grants() -> Vec<(Module, Level)> {
    vec![
        (Module::Extensions, Level::Lettura),
        (Module::Voicemail, Level::Elenco),
        (Module::CallRecordings, Level::Lettura),
        (Module::PersonalData, Level::Lettura),
    ]
}

fn writer_grants() -> Vec<(Module, Level)> {
    vec![
        (Module::Extensions, Level::Scrittura),
        (Module::Voicemail, Level::Scrittura),
        (Module::CallRecordings, Level::Scrittura),
        (Module::PersonalData, Level::Lettura),
    ]
}

async fn writer(cfx: &ConfigFx, name: &str) -> App {
    cfx.app(name, &writer_grants()).await
}

/// Id dei messaggi della casella `number` (dal più recente).
async fn message_ids(router: &Router, auth: &Auth, number: &str) -> Vec<String> {
    let reply = send(
        router,
        "GET",
        &format!("/api/v1/voicemail-boxes/{number}/messages"),
        auth,
        None,
    )
    .await;
    expect(&reply, StatusCode::OK, "messaggi");
    ids(&reply)
}

/// Base comune: interno e casella 100 con due messaggi e una
/// registrazione `r1`.
async fn seeded(cfx: &ConfigFx) {
    let acme = cfx.acme();
    enable_box(&acme.db, "acme", "100").await;
    let spool = spool(cfx);
    put_message(
        &spool,
        "acme",
        "100",
        "INBOX",
        0,
        1_795_000_000,
        "\"Rossi\" <3331234567>",
        b"uno",
    );
    put_message(
        &spool,
        "acme",
        "100",
        "INBOX",
        1,
        1_795_000_100,
        "<102>",
        b"due",
    );
    aged_recording(cfx, "r1", 1).await;
}

/// Le 14 rotte: metodo, percorso concreto, corpo, modulo e se è una
/// lettura.
fn matrix(message: &str) -> Vec<(&'static str, String, Option<Value>, Module, bool)> {
    let msg = format!("/api/v1/voicemail-boxes/100/messages/{message}");
    vec![
        (
            "GET",
            "/api/v1/extensions/100/voicemail".into(),
            None,
            Module::Extensions,
            true,
        ),
        (
            "PATCH",
            "/api/v1/extensions/100/voicemail".into(),
            Some(json!({"max_messages": 50})),
            Module::Extensions,
            false,
        ),
        (
            "GET",
            "/api/v1/voicemail-boxes".into(),
            None,
            Module::Voicemail,
            true,
        ),
        (
            "GET",
            "/api/v1/voicemail-boxes/100/messages".into(),
            None,
            Module::Voicemail,
            true,
        ),
        ("GET", format!("{msg}/audio"), None, Module::Voicemail, true),
        (
            "PATCH",
            msg.clone(),
            Some(json!({"folder": "old"})),
            Module::Voicemail,
            false,
        ),
        ("DELETE", msg, None, Module::Voicemail, false),
        (
            "GET",
            "/api/v1/recordings".into(),
            None,
            Module::CallRecordings,
            true,
        ),
        (
            "GET",
            "/api/v1/recordings/r1".into(),
            None,
            Module::CallRecordings,
            true,
        ),
        (
            "GET",
            "/api/v1/recordings/r1/audio".into(),
            None,
            Module::CallRecordings,
            true,
        ),
        (
            "DELETE",
            "/api/v1/recordings/r1".into(),
            None,
            Module::CallRecordings,
            false,
        ),
        (
            "GET",
            "/api/v1/settings/recordings".into(),
            None,
            Module::CallRecordings,
            true,
        ),
        (
            "PATCH",
            "/api/v1/settings/recordings".into(),
            Some(json!({"retention_days": 40})),
            Module::CallRecordings,
            false,
        ),
        (
            "GET",
            "/api/v1/settings/recordings/retention-preview?retention_days=30".into(),
            None,
            Module::CallRecordings,
            true,
        ),
    ]
}

// --- Permessi ---

#[tokio::test]
async fn permissions_matrix() {
    let cfx = config_fixture().await;
    seeded(&cfx).await;
    let router = cfx.router();
    let reader = cfx.app("lettore", &reader_grants()).await;
    let message = message_ids(&router, &reader.auth, "100").await[0].clone();
    let matrix = matrix(&message);
    assert_eq!(matrix.len(), 14);

    let stranger = cfx
        .app("estraneo", &[(Module::Trunks, Level::Scrittura)])
        .await;
    for (method, uri, body, _, read) in &matrix {
        let reply = send(&router, method, uri, &Auth::None, body.clone()).await;
        assert_eq!(reply.status, StatusCode::UNAUTHORIZED, "{method} {uri}");
        let reply = send(&router, method, uri, &stranger.auth, body.clone()).await;
        assert_eq!(reply.status, StatusCode::FORBIDDEN, "{method} {uri}");
        assert_eq!(reply.code(), "forbidden", "{method} {uri}");
        if *read {
            let reply = get_raw(&router, uri, &reader.auth, &[]).await;
            assert_eq!(reply.status, StatusCode::OK, "{method} {uri}");
        } else {
            let reply = send(&router, method, uri, &reader.auth, body.clone()).await;
            assert_eq!(reply.status, StatusCode::FORBIDDEN, "{method} {uri}");
        }
    }
    // Ogni rotta chiede il suo modulo: un altro modulo in scrittura non
    // basta.
    let modules = [
        Module::Extensions,
        Module::Voicemail,
        Module::CallRecordings,
    ];
    for (index, (method, uri, body, module, _)) in matrix.iter().enumerate() {
        let grants: Vec<(Module, Level)> = modules
            .iter()
            .filter(|other| *other != module)
            .map(|other| (*other, Level::Scrittura))
            .chain([(Module::PersonalData, Level::Lettura)])
            .collect();
        let app = cfx.app(&format!("altro-{index}"), &grants).await;
        let reply = send(&router, method, uri, &app.auth, body.clone()).await;
        assert_eq!(reply.status, StatusCode::FORBIDDEN, "{method} {uri}");
    }

    // Lo scrittore passa su tutte, scritture comprese.
    let writer = writer(&cfx, "scrittore").await;
    for (method, uri, body, _, _) in &matrix {
        let reply = send(&router, method, uri, &writer.auth, body.clone()).await;
        assert!(
            reply.status.is_success(),
            "{method} {uri}: {} {}",
            reply.status,
            reply.body
        );
    }
}

// --- Casella dell'interno ---

#[tokio::test]
async fn box_patch_absent_keeps() {
    let cfx = config_fixture().await;
    add_extension(&cfx.acme().db, "acme", "100").await;
    let router = cfx.router();
    let (_, admin) = cfx.admin().await;
    let uri = "/api/v1/extensions/100/voicemail";

    let r = send(&router, "GET", uri, &admin, None).await;
    expect(&r, StatusCode::OK, "casella mai configurata");
    assert_eq!(r.body["enabled"], false);
    assert_eq!(r.body["pin_set"], false);
    assert_eq!(r.body["on_busy"], true);
    assert_eq!(r.body["new"], 0);

    let r = send(
        &router,
        "PATCH",
        uri,
        &admin,
        Some(json!({
            "enabled": true,
            "pin": "4321",
            "email": " mario@example.com ",
            "max_seconds": 300,
            "on_busy": false,
            "ring_seconds": 30,
            "language": "en"
        })),
    )
    .await;
    expect(&r, StatusCode::OK, "prima modifica");
    assert_eq!(r.body["email"], "mario@example.com");

    // Solo `max_messages`: tutto il resto resta (il `PUT` di oggi
    // riaccendeva le opzioni e spegneva la casella).
    let r = send(
        &router,
        "PATCH",
        uri,
        &admin,
        Some(json!({"max_messages": 50})),
    )
    .await;
    expect(&r, StatusCode::OK, "seconda modifica");
    let body = &r.body;
    assert_eq!(body["extension"], "100");
    assert_eq!(body["enabled"], true);
    assert_eq!(body["pin_set"], true);
    assert_eq!(body["email"], "mario@example.com");
    assert_eq!(body["max_seconds"], 300);
    assert_eq!(body["max_messages"], 50);
    assert_eq!(body["on_busy"], false);
    assert_eq!(body["on_no_answer"], true);
    assert_eq!(body["ring_seconds"], 30);
    assert_eq!(body["language"], "en");
    assert_eq!(body["attach"], true);
    assert!(body["greetings"].is_object(), "{body}");
    assert!(body.get("pin").is_none(), "{body}");
    assert!(body.get("mailbox").is_none(), "{body}");

    // `null` toglie email e lingua.
    let r = send(
        &router,
        "PATCH",
        uri,
        &admin,
        Some(json!({"email": null, "language": null})),
    )
    .await;
    expect(&r, StatusCode::OK, "null");
    assert!(r.body["email"].is_null());
    assert!(r.body["language"].is_null());
    assert_eq!(r.body["max_messages"], 50);
    let stored = get_box(&cfx.acme().db, "100").await.unwrap().unwrap();
    assert_eq!(stored.pin.expose(), "4321");
    assert!(stored.enabled);
}

#[tokio::test]
async fn box_pin_set_clear() {
    let cfx = config_fixture().await;
    add_extension(&cfx.acme().db, "acme", "100").await;
    let router = cfx.router();
    let (_, admin) = cfx.admin().await;
    let uri = "/api/v1/extensions/100/voicemail";

    let r = send(&router, "PATCH", uri, &admin, Some(json!({"pin": "4321"}))).await;
    expect(&r, StatusCode::OK, "PIN");
    assert_eq!(r.body["pin_set"], true);
    assert_eq!(r.body["enabled"], false);
    assert!(!r.body.to_string().contains("4321"));
    let r = send(&router, "GET", uri, &admin, None).await;
    assert_eq!(r.body["pin_set"], true);
    assert!(!r.body.to_string().contains("4321"));

    let r = send(&router, "PATCH", uri, &admin, Some(json!({"pin": null}))).await;
    expect(&r, StatusCode::OK, "PIN tolto");
    assert_eq!(r.body["pin_set"], false);
    let stored = get_box(&cfx.acme().db, "100").await.unwrap().unwrap();
    assert!(stored.pin.is_empty());

    // Attiva senza PIN: 422 sul PIN.
    let r = send(
        &router,
        "PATCH",
        uri,
        &admin,
        Some(json!({"enabled": true})),
    )
    .await;
    expect(&r, StatusCode::UNPROCESSABLE_ENTITY, "attiva senza PIN");
    assert_eq!(r.field(), Some("pin"));
    let r = send(&router, "PATCH", uri, &admin, Some(json!({"pin": "12"}))).await;
    expect(&r, StatusCode::UNPROCESSABLE_ENTITY, "PIN corto");
    assert_eq!(r.field(), Some("pin"));
}

#[tokio::test]
async fn box_validates_before_writing() {
    let cfx = config_fixture().await;
    enable_box(&cfx.acme().db, "acme", "100").await;
    let router = cfx.router();
    let (_, admin) = cfx.admin().await;
    let uri = "/api/v1/extensions/100/voicemail";
    let before = get_box(&cfx.acme().db, "100").await.unwrap().unwrap();
    let fallbacks = |cfx: &ConfigFx| {
        let db = cfx.acme().db.clone();
        async move {
            yggdrasil_telephony::extension::find_extension(&db, "100")
                .await
                .unwrap()
                .unwrap()
                .voicemail_fallbacks()
        }
    };
    let fallbacks_before = fallbacks(&cfx).await;

    let counter = ReloadCounter::start(cfx.state()).await;
    for (body, field) in [
        (json!({"pin": "9999", "max_seconds": 5}), "max_seconds"),
        (json!({"pin": "9999", "ring_seconds": 1}), "ring_seconds"),
        (
            json!({"pin": "9999", "on_busy": false, "max_messages": 0}),
            "max_messages",
        ),
        (json!({"pin": "9999", "email": "non valida"}), "email"),
    ] {
        let r = send(&router, "PATCH", uri, &admin, Some(body.clone())).await;
        expect(&r, StatusCode::UNPROCESSABLE_ENTITY, &body.to_string());
        assert_eq!(r.field(), Some(field), "{body}");
    }
    assert_eq!(counter.settled().await, 0);
    assert_eq!(
        get_box(&cfx.acme().db, "100").await.unwrap().unwrap(),
        before
    );
    assert_eq!(fallbacks(&cfx).await, fallbacks_before);
    assert!(cfx.audit("voicemail_box.update").await.is_empty());
    drop(counter);

    // Un `PATCH` valido: una sola rigenerazione.
    let counter = ReloadCounter::start(cfx.state()).await;
    let r = send(
        &router,
        "PATCH",
        uri,
        &admin,
        Some(json!({"pin": "9999", "max_seconds": 60, "on_busy": false})),
    )
    .await;
    expect(&r, StatusCode::OK, "valido");
    assert_eq!(counter.settled().await, 1);
    let after = get_box(&cfx.acme().db, "100").await.unwrap().unwrap();
    assert_eq!(after.pin.expose(), "9999");
    assert_eq!(after.max_seconds, 60);
    assert!(!fallbacks(&cfx).await.on_busy);
}

#[tokio::test]
async fn box_unknown_extension_404() {
    let cfx = config_fixture().await;
    let router = cfx.router();
    let (_, admin) = cfx.admin().await;
    let uri = "/api/v1/extensions/999/voicemail";
    let r = send(&router, "GET", uri, &admin, None).await;
    expect(&r, StatusCode::NOT_FOUND, "GET");
    assert_eq!(r.code(), "not_found");
    let r = send(
        &router,
        "PATCH",
        uri,
        &admin,
        Some(json!({"max_messages": 10})),
    )
    .await;
    expect(&r, StatusCode::NOT_FOUND, "PATCH");
    assert!(get_box(&cfx.acme().db, "999").await.unwrap().is_none());
}

// --- Messaggi ---

#[tokio::test]
async fn messages_order_and_cursor() {
    let cfx = config_fixture().await;
    enable_box(&cfx.acme().db, "acme", "100").await;
    for number in ["101", "102", "103"] {
        add_extension(&cfx.acme().db, "acme", number).await;
    }
    let spool = spool(&cfx);
    put_message(
        &spool,
        "acme",
        "100",
        "INBOX",
        0,
        1_795_000_000,
        "<101>",
        b"a",
    );
    put_message(
        &spool,
        "acme",
        "100",
        "INBOX",
        1,
        1_795_000_300,
        "<102>",
        b"b",
    );
    put_message(
        &spool,
        "acme",
        "100",
        "Old",
        0,
        1_795_000_200,
        "<103>",
        b"c",
    );
    let router = cfx.router();
    let app = cfx.app("lettore", &reader_grants()).await;

    let r = send(
        &router,
        "GET",
        "/api/v1/voicemail-boxes/100/messages",
        &app.auth,
        None,
    )
    .await;
    expect(&r, StatusCode::OK, "elenco");
    let all = items(&r);
    let callers: Vec<&str> = all.iter().map(|m| m["caller"].as_str().unwrap()).collect();
    assert_eq!(callers, ["102", "103", "101"]);
    assert_eq!(all[0]["folder"], "inbox");
    assert_eq!(all[1]["folder"], "old");
    assert_eq!(all[0]["received_at"], rfc3339_of(1_795_000_300_000));
    assert_eq!(all[0]["duration_s"], 12);
    for message in &all {
        assert!(message.get("index").is_none(), "{message}");
        assert!(message.get("received_ms").is_none(), "{message}");
    }
    assert!(r.body["next_cursor"].is_null());

    // Una alla volta: stesso ordine, nessuna ripetuta.
    let mut seen = Vec::new();
    let mut cursor: Option<String> = None;
    for _ in 0..5 {
        let uri = match &cursor {
            Some(cursor) => {
                format!("/api/v1/voicemail-boxes/100/messages?limit=1&cursor={cursor}")
            }
            None => "/api/v1/voicemail-boxes/100/messages?limit=1".to_string(),
        };
        let r = send(&router, "GET", &uri, &app.auth, None).await;
        expect(&r, StatusCode::OK, &uri);
        seen.extend(ids(&r));
        match r.body["next_cursor"].as_str() {
            Some(next) => cursor = Some(next.to_string()),
            None => break,
        }
    }
    let expected: Vec<String> = all
        .iter()
        .map(|m| m["id"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(seen, expected);

    // Filtro della cartella.
    let r = send(
        &router,
        "GET",
        "/api/v1/voicemail-boxes/100/messages?folder=old",
        &app.auth,
        None,
    )
    .await;
    assert_eq!(items(&r).len(), 1);
    assert_eq!(items(&r)[0]["caller"], "103");
    let r = send(
        &router,
        "GET",
        "/api/v1/voicemail-boxes/100/messages?folder=cestino",
        &app.auth,
        None,
    )
    .await;
    expect(&r, StatusCode::UNPROCESSABLE_ENTITY, "cartella sbagliata");
    assert_eq!(r.field(), Some("folder"));
    // Interno senza casella: 404.
    let r = send(
        &router,
        "GET",
        "/api/v1/voicemail-boxes/101/messages",
        &app.auth,
        None,
    )
    .await;
    expect(&r, StatusCode::NOT_FOUND, "senza casella");
}

#[tokio::test]
async fn messages_mask_without_personal_data() {
    let cfx = config_fixture().await;
    enable_box(&cfx.acme().db, "acme", "100").await;
    enable_box(&cfx.acme().db, "acme", "101").await;
    set_box(&cfx.acme().db, &VoicemailBox::new("101"))
        .await
        .unwrap();
    add_extension(&cfx.acme().db, "acme", "102").await;
    let spool = spool(&cfx);
    put_message(
        &spool,
        "acme",
        "100",
        "INBOX",
        0,
        1_795_000_000,
        "\"Rossi\" <3331234567>",
        b"uno",
    );
    put_message(
        &spool,
        "acme",
        "100",
        "INBOX",
        1,
        1_795_000_100,
        "<102>",
        b"due",
    );
    put_message(
        &spool,
        "acme",
        "100",
        "Old",
        0,
        1_794_000_000,
        "\"Bianchi\" <+390612345678>",
        b"tre",
    );
    let router = cfx.router();
    let masked_app = cfx
        .app("censurato", &[(Module::Voicemail, Level::Elenco)])
        .await;
    let full_app = cfx.app("completo", &reader_grants()).await;

    // Caselle con i contatori, per interno, con il filtro `enabled`.
    let r = send(
        &router,
        "GET",
        "/api/v1/voicemail-boxes",
        &masked_app.auth,
        None,
    )
    .await;
    expect(&r, StatusCode::OK, "caselle");
    let boxes = items(&r);
    assert_eq!(boxes.len(), 2);
    assert_eq!(boxes[0]["extension"], "100");
    assert_eq!(boxes[0]["enabled"], true);
    assert_eq!(boxes[0]["new"], 2);
    assert_eq!(boxes[0]["old"], 1);
    assert_eq!(boxes[1]["extension"], "101");
    assert!(!r.body.to_string().contains("4321"));
    let r = send(
        &router,
        "GET",
        "/api/v1/voicemail-boxes?enabled=false",
        &masked_app.auth,
        None,
    )
    .await;
    let boxes = items(&r);
    assert_eq!(boxes.len(), 1);
    assert_eq!(boxes[0]["extension"], "101");
    let r = send(
        &router,
        "GET",
        "/api/v1/voicemail-boxes?limit=1",
        &masked_app.auth,
        None,
    )
    .await;
    assert_eq!(items(&r).len(), 1);
    assert!(r.body["next_cursor"].is_string());
    let r = send(
        &router,
        "GET",
        "/api/v1/voicemail-boxes?enabled=forse",
        &masked_app.auth,
        None,
    )
    .await;
    expect(&r, StatusCode::UNPROCESSABLE_ENTITY, "enabled sbagliato");
    assert_eq!(r.field(), Some("enabled"));

    let r = send(
        &router,
        "GET",
        "/api/v1/voicemail-boxes/100/messages",
        &masked_app.auth,
        None,
    )
    .await;
    expect(&r, StatusCode::OK, "censurati");
    let text = r.body.to_string();
    for raw in ["3331234567", "Rossi", "612345678", "Bianchi"] {
        assert!(!text.contains(raw), "{raw} in {text}");
    }
    let rows = items(&r);
    assert_eq!(rows[0]["caller"], "102");
    assert_eq!(rows[1]["caller"], "+39 333 ••• •567");
    assert!(rows[1]["caller_name"].is_null());

    let r = send(
        &router,
        "GET",
        "/api/v1/voicemail-boxes/100/messages",
        &full_app.auth,
        None,
    )
    .await;
    let rows = items(&r);
    assert_eq!(rows[1]["caller"], "+39 3331234567");
    assert_eq!(rows[1]["caller_name"], "Rossi");
    assert_eq!(rows[2]["caller_name"], "Bianchi");
}

#[tokio::test]
async fn message_by_id_after_renumbering() {
    let cfx = config_fixture().await;
    enable_box(&cfx.acme().db, "acme", "100").await;
    let spool = spool(&cfx);
    put_message(
        &spool,
        "acme",
        "100",
        "INBOX",
        0,
        1_795_000_000,
        "<101>",
        b"zero",
    );
    put_message(
        &spool,
        "acme",
        "100",
        "INBOX",
        1,
        1_795_000_100,
        "<102>",
        b"uno",
    );
    put_message(
        &spool,
        "acme",
        "100",
        "INBOX",
        2,
        1_795_000_200,
        "<103>",
        b"due",
    );
    let router = cfx.router();
    let app = writer(&cfx, "scrittore").await;
    // Dal più recente: msg0002, msg0001, msg0000.
    let ids = message_ids(&router, &app.auth, "100").await;
    let (last, middle, first) = (&ids[0], &ids[1], &ids[2]);

    let r = send(
        &router,
        "DELETE",
        &format!("/api/v1/voicemail-boxes/100/messages/{first}"),
        &app.auth,
        None,
    )
    .await;
    expect(&r, StatusCode::NO_CONTENT, "cancellazione");
    // msg0001 e msg0002 sono diventati msg0000 e msg0001: gli id restano.
    assert!(spool.join("tenant-acme/100/INBOX/msg0000.wav").exists());
    assert!(!spool.join("tenant-acme/100/INBOX/msg0002.wav").exists());
    for (id, audio) in [(last, b"due".as_slice()), (middle, b"uno".as_slice())] {
        let r = get_raw(
            &router,
            &format!("/api/v1/voicemail-boxes/100/messages/{id}/audio"),
            &app.auth,
            &[],
        )
        .await;
        assert_eq!(r.status, StatusCode::OK);
        assert_eq!(r.bytes, audio);
    }
    let r = send(
        &router,
        "PATCH",
        &format!("/api/v1/voicemail-boxes/100/messages/{last}"),
        &app.auth,
        Some(json!({"folder": "old"})),
    )
    .await;
    expect(&r, StatusCode::OK, "spostamento dopo la rinumerazione");
    assert_eq!(r.body["id"], last.as_str());
}

#[tokio::test]
async fn message_audio_needs_personal_data() {
    let cfx = config_fixture().await;
    enable_box(&cfx.acme().db, "acme", "100").await;
    put_message(
        &spool(&cfx),
        "acme",
        "100",
        "INBOX",
        0,
        1_795_000_000,
        "\"Rossi\" <3331234567>",
        b"RIFF-audio",
    );
    let router = cfx.router();
    let without = cfx
        .app("senza", &[(Module::Voicemail, Level::Scrittura)])
        .await;
    let with = cfx.app("con", &reader_grants()).await;
    let id = message_ids(&router, &with.auth, "100").await[0].clone();
    let uri = format!("/api/v1/voicemail-boxes/100/messages/{id}/audio");

    let r = get_raw(&router, &uri, &without.auth, &[]).await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);
    assert_eq!(r.json()["error"]["code"], "forbidden");
    assert!(cfx.audit("voicemail.download").await.is_empty());

    let r = get_raw(&router, &uri, &with.auth, &[]).await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(r.bytes, b"RIFF-audio");
    assert_eq!(r.headers[header::CONTENT_TYPE], "audio/wav");
    assert_eq!(r.headers[header::CACHE_CONTROL], "no-store");
    let disposition = r.headers[header::CONTENT_DISPOSITION].to_str().unwrap();
    assert!(disposition.starts_with("attachment"), "{disposition}");
    assert!(!disposition.contains("3331234567"), "{disposition}");

    let entries = cfx.audit("voicemail.download").await;
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].user, with.actor);
    assert_eq!(entries[0].subject, "100");
    let text = format!("{:?}", cfx.audit_all().await);
    assert!(!text.contains("3331234567") && !text.contains("Rossi"));
    assert!(cfx.audit("voicemail.listen").await.is_empty());

    // Un `id` che non c'è: 404, senza audit.
    let r = get_raw(
        &router,
        &format!(
            "/api/v1/voicemail-boxes/100/messages/{}/audio",
            "0".repeat(64)
        ),
        &with.auth,
        &[],
    )
    .await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    assert_eq!(cfx.audit("voicemail.download").await.len(), 1);
}

#[tokio::test]
async fn message_move_and_delete() {
    let cfx = config_fixture().await;
    enable_box(&cfx.acme().db, "acme", "100").await;
    add_extension(&cfx.acme().db, "acme", "101").await;
    put_message(
        &spool(&cfx),
        "acme",
        "100",
        "INBOX",
        0,
        1_795_000_000,
        "<101>",
        b"a",
    );
    let router = cfx.router();
    let app = writer(&cfx, "scrittore").await;
    let id = message_ids(&router, &app.auth, "100").await[0].clone();
    let uri = format!("/api/v1/voicemail-boxes/100/messages/{id}");

    let counter = ReloadCounter::start(cfx.state()).await;
    let r = send(
        &router,
        "PATCH",
        &uri,
        &app.auth,
        Some(json!({"folder": "old"})),
    )
    .await;
    expect(&r, StatusCode::OK, "spostamento");
    assert_eq!(r.body["id"], id.as_str());
    assert_eq!(r.body["folder"], "old");
    assert_eq!(r.body["caller"], "101");
    let r = send(
        &router,
        "GET",
        "/api/v1/voicemail-boxes/100/messages?folder=old",
        &app.auth,
        None,
    )
    .await;
    assert_eq!(ids(&r), std::slice::from_ref(&id));
    // Già nella cartella: 200, nulla cambia.
    let r = send(
        &router,
        "PATCH",
        &uri,
        &app.auth,
        Some(json!({"folder": "old"})),
    )
    .await;
    expect(&r, StatusCode::OK, "stessa cartella");
    let r = send(
        &router,
        "PATCH",
        &uri,
        &app.auth,
        Some(json!({"folder": "cestino"})),
    )
    .await;
    expect(&r, StatusCode::UNPROCESSABLE_ENTITY, "cartella sbagliata");

    let r = send(&router, "DELETE", &uri, &app.auth, None).await;
    expect(&r, StatusCode::NO_CONTENT, "cancellazione");
    assert_eq!(counter.settled().await, 0);
    assert!(message_ids(&router, &app.auth, "100").await.is_empty());
    let r = send(&router, "DELETE", &uri, &app.auth, None).await;
    expect(&r, StatusCode::NOT_FOUND, "di nuovo");
    assert_eq!(r.code(), "not_found");
    let r = send(
        &router,
        "PATCH",
        &uri,
        &app.auth,
        Some(json!({"folder": "inbox"})),
    )
    .await;
    expect(&r, StatusCode::NOT_FOUND, "spostamento di un assente");
    // Casella di un interno che non esiste.
    let r = send(
        &router,
        "DELETE",
        &format!("/api/v1/voicemail-boxes/999/messages/{id}"),
        &app.auth,
        None,
    )
    .await;
    expect(&r, StatusCode::NOT_FOUND, "casella assente");
}

#[tokio::test]
async fn message_row_changed_409() {
    let cfx = config_fixture().await;
    enable_box(&cfx.acme().db, "acme", "100").await;
    let spool = spool(&cfx);
    put_message(
        &spool,
        "acme",
        "100",
        "INBOX",
        0,
        1_795_000_000,
        "<101>",
        b"a",
    );
    let (state, acme) = (cfx.state(), cfx.acme());
    let rows = voicemail::messages(state, acme, "100", true).await.unwrap();
    let id = rows[0].id.clone();

    let found = voicemail::locate(state, acme, "100", &id).await.unwrap();
    assert_eq!(found.folder, Folder::Inbox);
    assert_eq!(found.index, 0);
    assert_eq!(found.id, id);
    // Fra `locate` e l'azione a quell'indice arriva un altro messaggio.
    put_message(
        &spool,
        "acme",
        "100",
        "INBOX",
        0,
        1_795_000_999,
        "<102>",
        b"b",
    );
    let error = voicemail::move_message(state, acme, "100", found.clone(), Folder::Old)
        .await
        .unwrap_err();
    assert!(matches!(error, ServiceError::Modified), "{error:?}");
    let api = ApiError::from(error);
    assert_eq!(api.status, StatusCode::CONFLICT);
    assert_eq!(api.code, "conflict");
    let error = voicemail::delete_message(state, acme, "100", found)
        .await
        .unwrap_err();
    assert!(matches!(error, ServiceError::Modified));

    // Un `id` che non c'è: `NotFound`.
    let error = voicemail::locate(state, acme, "100", &id)
        .await
        .unwrap_err();
    assert!(matches!(error, ServiceError::NotFound), "{error:?}");
}

// --- Registrazioni ---

#[tokio::test]
async fn search_cursor_walks_all() {
    let cfx = config_fixture().await;
    let base = 1_790_000_000_000;
    // Tre con lo stesso `started_at`, due con un altro, due sole.
    let starts = [
        ("e", base + 3_000),
        ("b", base + 2_000),
        ("a", base + 2_000),
        ("c", base + 2_000),
        ("g", base + 1_000),
        ("d", base + 1_000),
        ("f", base),
    ];
    for (id, started) in starts {
        add_recording(&cfx, &cfx.acme().db, meta("acme", id, started)).await;
    }
    let router = cfx.router();
    let app = cfx.app("lettore", &reader_grants()).await;

    let r = send(&router, "GET", "/api/v1/recordings", &app.auth, None).await;
    expect(&r, StatusCode::OK, "elenco");
    // Dal più recente, a pari `started_at` per `_id` crescente.
    let expected = ["e", "a", "b", "c", "d", "g", "f"];
    assert_eq!(ids(&r), expected);
    assert!(r.body["next_cursor"].is_null());

    for limit in [1, 2, 3] {
        let mut seen: Vec<String> = Vec::new();
        let mut cursor: Option<String> = None;
        for _ in 0..20 {
            let uri = match &cursor {
                Some(cursor) => format!("/api/v1/recordings?limit={limit}&cursor={cursor}"),
                None => format!("/api/v1/recordings?limit={limit}"),
            };
            let r = send(&router, "GET", &uri, &app.auth, None).await;
            expect(&r, StatusCode::OK, &uri);
            assert!(items(&r).len() <= limit);
            seen.extend(ids(&r));
            match r.body["next_cursor"].as_str() {
                Some(next) => cursor = Some(next.to_string()),
                None => break,
            }
        }
        assert_eq!(seen, expected, "limit {limit}");
    }
    let r = send(
        &router,
        "GET",
        "/api/v1/recordings?cursor=bm9uLXZhbGlkbw",
        &app.auth,
        None,
    )
    .await;
    expect(&r, StatusCode::BAD_REQUEST, "cursore illeggibile");
    assert_eq!(r.field(), Some("cursor"));
    let r = send(
        &router,
        "GET",
        "/api/v1/recordings?limit=0",
        &app.auth,
        None,
    )
    .await;
    assert_eq!(r.field(), Some("limit"));
}

#[tokio::test]
async fn search_filters_rfc3339() {
    let cfx = config_fixture().await;
    let base = 1_790_000_000_000;
    let mut queue = meta("acme", "q", base + 2_000);
    queue.origin = RecordingOrigin::Queue {
        id: "600".into(),
        name: "Vendite".into(),
    };
    queue.extensions = vec!["101".into()];
    queue.called = "101".into();
    for recording in [
        meta("acme", "a", base),
        meta("acme", "b", base + 1_000),
        queue,
    ] {
        add_recording(&cfx, &cfx.acme().db, recording).await;
    }
    let router = cfx.router();
    let app = cfx.app("lettore", &reader_grants()).await;
    let list = |query: String| {
        let router = router.clone();
        let auth = app.auth.clone();
        async move {
            send(
                &router,
                "GET",
                &format!("/api/v1/recordings?{query}"),
                &auth,
                None,
            )
            .await
        }
    };

    let r = list(format!(
        "from={}&to={}",
        rfc3339_of(base + 1_000),
        rfc3339_of(base + 2_000)
    ))
    .await;
    expect(&r, StatusCode::OK, "date");
    assert_eq!(ids(&r), ["b"]);
    let r = list(format!("from={}", rfc3339_of(base + 1_000))).await;
    assert_eq!(ids(&r), ["q", "b"]);
    let r = list("origin=queue".to_string()).await;
    assert_eq!(ids(&r), ["q"]);
    let r = list("extension=101".to_string()).await;
    assert_eq!(ids(&r), ["q"]);
    let r = list(format!("number={}", EXTERNAL.replace('+', "%2B"))).await;
    assert_eq!(ids(&r), ["q", "b", "a"]);

    for (query, field) in [
        ("from=ieri", "from"),
        ("to=2026-13-01", "to"),
        ("from=2026-12-01", "from"),
        ("origin=telefono", "origin"),
    ] {
        let r = list(query.to_string()).await;
        expect(&r, StatusCode::UNPROCESSABLE_ENTITY, query);
        assert_eq!(r.code(), "validation", "{query}");
        assert_eq!(r.field(), Some(field), "{query}");
    }
}

#[tokio::test]
async fn search_masks_without_personal_data() {
    let cfx = config_fixture().await;
    let started = 1_790_000_000_000;
    add_recording(&cfx, &cfx.acme().db, meta("acme", "r1", started)).await;
    let router = cfx.router();
    let masked = cfx
        .app("censurato", &[(Module::CallRecordings, Level::Lettura)])
        .await;
    let full = cfx.app("completo", &reader_grants()).await;

    for uri in ["/api/v1/recordings", "/api/v1/recordings/r1"] {
        let r = send(&router, "GET", uri, &masked.auth, None).await;
        expect(&r, StatusCode::OK, uri);
        assert!(
            !r.body.to_string().contains("3331234567"),
            "{uri}: {}",
            r.body
        );
    }
    // Senza il permesso la ricerca per numero esterno non trova nulla.
    let r = send(
        &router,
        "GET",
        &format!("/api/v1/recordings?number={}", EXTERNAL.replace('+', "%2B")),
        &masked.auth,
        None,
    )
    .await;
    assert!(ids(&r).is_empty());

    let r = send(&router, "GET", "/api/v1/recordings/r1", &full.auth, None).await;
    expect(&r, StatusCode::OK, "dettaglio");
    let body = &r.body;
    assert_eq!(body["id"], "r1");
    assert_eq!(body["linkedid"], "call-r1");
    assert_eq!(body["caller"], "+39 3331234567");
    assert_eq!(body["called"], "100");
    assert_eq!(body["origin"]["kind"], "inbound_route");
    assert_eq!(body["started_at"], rfc3339_of(started));
    assert_eq!(body["ended_at"], rfc3339_of(started + 60_000));
    assert_eq!(body["duration_s"], 60);
    assert_eq!(body["size_bytes"], AUDIO.len());
    assert_eq!(body["extensions"], json!(["100"]));
    assert_eq!(body["missing"], false);
    for absent in ["started_ms", "ended_ms", "file", "search_numbers", "_id"] {
        assert!(body.get(absent).is_none(), "{absent}");
    }
    let r = send(
        &router,
        "GET",
        "/api/v1/recordings/assente",
        &full.auth,
        None,
    )
    .await;
    expect(&r, StatusCode::NOT_FOUND, "assente");
}

#[tokio::test]
async fn recording_audio_range() {
    let cfx = config_fixture().await;
    aged_recording(&cfx, "r1", 1).await;
    let router = cfx.router();
    let app = cfx.app("lettore", &reader_grants()).await;
    let uri = "/api/v1/recordings/r1/audio";

    let r = get_raw(&router, uri, &app.auth, &[]).await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(r.bytes, AUDIO);
    assert_eq!(r.headers[header::CONTENT_TYPE], "audio/wav");
    assert_eq!(r.headers[header::ACCEPT_RANGES], "bytes");
    let disposition = r.headers[header::CONTENT_DISPOSITION].to_str().unwrap();
    assert!(disposition.starts_with("attachment"), "{disposition}");
    assert!(disposition.contains("r1"), "{disposition}");

    let r = get_raw(&router, uri, &app.auth, &[("range", "bytes=0-3")]).await;
    assert_eq!(r.status, StatusCode::PARTIAL_CONTENT);
    assert_eq!(r.bytes, b"RIFF");
    assert_eq!(
        r.headers[header::CONTENT_RANGE],
        format!("bytes 0-3/{}", AUDIO.len()).as_str()
    );
    let r = get_raw(&router, uri, &app.auth, &[("range", "bytes=999-")]).await;
    assert_eq!(r.status, StatusCode::RANGE_NOT_SATISFIABLE);
    assert!(r.bytes.is_empty());

    let entries = cfx.audit("recording.download").await;
    assert!(!entries.is_empty());
    for entry in &entries {
        assert_eq!(entry.user, app.actor);
        assert_eq!(entry.subject, "r1");
    }
    assert!(cfx.audit("recording.listen").await.is_empty());
    let r = get_raw(&router, "/api/v1/recordings/assente/audio", &app.auth, &[]).await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn recording_file_missing_404() {
    let cfx = config_fixture().await;
    let path = aged_recording(&cfx, "r1", 1).await;
    std::fs::remove_file(&path).unwrap();
    let router = cfx.router();
    let app = cfx.app("lettore", &reader_grants()).await;
    let r = get_raw(&router, "/api/v1/recordings/r1/audio", &app.auth, &[]).await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    let body = r.json();
    assert_eq!(body["error"]["code"], "not_found");
    assert!(
        body["error"]["message"]
            .as_str()
            .unwrap()
            .contains("non c'è più"),
        "{body}"
    );
    assert!(cfx.audit("recording.download").await.is_empty());
    let r = send(&router, "GET", "/api/v1/recordings/r1", &app.auth, None).await;
    assert_eq!(r.body["missing"], true);
}

#[tokio::test]
async fn recording_delete_204_with_audit() {
    let cfx = config_fixture().await;
    let path = aged_recording(&cfx, "r1", 1).await;
    let router = cfx.router();
    let reader = cfx.app("lettore", &reader_grants()).await;
    let app = writer(&cfx, "scrittore").await;
    let uri = "/api/v1/recordings/r1";

    let r = send(&router, "DELETE", uri, &reader.auth, None).await;
    expect(&r, StatusCode::FORBIDDEN, "lettore");
    let counter = ReloadCounter::start(cfx.state()).await;
    let r = send(&router, "DELETE", uri, &app.auth, None).await;
    expect(&r, StatusCode::NO_CONTENT, "cancellazione");
    assert_eq!(counter.settled().await, 0);
    assert!(!path.exists());
    assert!(get_recording(&cfx.acme().db, "r1").await.unwrap().is_none());
    let entries = cfx.audit("recording.delete").await;
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].user, app.actor);
    assert_eq!(entries[0].subject, "r1");
    let r = send(&router, "DELETE", uri, &app.auth, None).await;
    expect(&r, StatusCode::NOT_FOUND, "di nuovo");
    let r = send(&router, "GET", uri, &app.auth, None).await;
    expect(&r, StatusCode::NOT_FOUND, "dettaglio");
}

// --- Impostazioni ---

#[tokio::test]
async fn recordings_settings_get_has_used_bytes() {
    let cfx = config_fixture().await;
    aged_recording(&cfx, "r1", 1).await;
    aged_recording(&cfx, "r2", 2).await;
    let router = cfx.router();
    let app = cfx.app("lettore", &reader_grants()).await;
    let r = send(
        &router,
        "GET",
        "/api/v1/settings/recordings",
        &app.auth,
        None,
    )
    .await;
    expect(&r, StatusCode::OK, "impostazioni");
    assert_eq!(r.body["retention_days"], 30);
    assert!(r.body["announce_sound"].is_null());
    assert_eq!(r.body["used_bytes"], 2 * AUDIO.len());
}

#[tokio::test]
async fn recordings_settings_patch() {
    let cfx = config_fixture().await;
    yggdrasil_telephony::sound::create_sound(
        &cfx.acme().db,
        "avviso",
        None,
        yggdrasil_telephony::sound::SoundOrigin::Uploaded,
        1000,
        None,
    )
    .await
    .unwrap();
    let router = cfx.router();
    let app = writer(&cfx, "scrittore").await;
    let uri = "/api/v1/settings/recordings";

    // Solo la conservazione: nessuna rigenerazione.
    let counter = ReloadCounter::start(cfx.state()).await;
    let r = send(
        &router,
        "PATCH",
        uri,
        &app.auth,
        Some(json!({"retention_days": 60})),
    )
    .await;
    expect(&r, StatusCode::OK, "conservazione");
    assert_eq!(r.body["retention_days"], 60);
    assert!(r.body["announce_sound"].is_null());
    assert_eq!(r.body["used_bytes"], 0);
    assert_eq!(counter.settled().await, 0);
    drop(counter);

    // Cambio dell'audio: una rigenerazione, la conservazione resta.
    let counter = ReloadCounter::start(cfx.state()).await;
    let r = send(
        &router,
        "PATCH",
        uri,
        &app.auth,
        Some(json!({"announce_sound": "avviso"})),
    )
    .await;
    expect(&r, StatusCode::OK, "audio");
    assert_eq!(r.body["announce_sound"], "avviso");
    assert_eq!(r.body["retention_days"], 60);
    assert_eq!(counter.settled().await, 1);
    drop(counter);

    // Lo stesso audio di nuovo: nessuna rigenerazione.
    let counter = ReloadCounter::start(cfx.state()).await;
    let r = send(
        &router,
        "PATCH",
        uri,
        &app.auth,
        Some(json!({"announce_sound": "avviso", "retention_days": 61})),
    )
    .await;
    expect(&r, StatusCode::OK, "stesso audio");
    assert_eq!(counter.settled().await, 0);
    drop(counter);

    // `null`: il bip.
    let counter = ReloadCounter::start(cfx.state()).await;
    crate::config_v1::expect_regeneration(cfx.state());
    let r = send(
        &router,
        "PATCH",
        uri,
        &app.auth,
        Some(json!({"announce_sound": null})),
    )
    .await;
    expect(&r, StatusCode::OK, "bip");
    assert!(r.body["announce_sound"].is_null());
    assert_eq!(counter.settled().await, 1);
    drop(counter);

    let counter = ReloadCounter::start(cfx.state()).await;
    for days in [0, 3651, 70_000] {
        let r = send(
            &router,
            "PATCH",
            uri,
            &app.auth,
            Some(json!({"retention_days": days, "announce_sound": "avviso"})),
        )
        .await;
        expect(&r, StatusCode::UNPROCESSABLE_ENTITY, &days.to_string());
        assert_eq!(r.field(), Some("retention_days"));
    }
    assert_eq!(counter.settled().await, 0);
    let r = send(&router, "GET", uri, &app.auth, None).await;
    assert_eq!(r.body["retention_days"], 61);
    assert!(r.body["announce_sound"].is_null());
}

#[tokio::test]
async fn retention_preview() {
    let cfx = config_fixture().await;
    aged_recording(&cfx, "recente", 10).await;
    aged_recording(&cfx, "vecchia", 40).await;
    aged_recording(&cfx, "antica", 100).await;
    let router = cfx.router();
    let app = cfx.app("lettore", &reader_grants()).await;
    let counter = ReloadCounter::start(cfx.state()).await;
    for (days, expected) in [(30, 2), (5, 3), (200, 0)] {
        let r = send(
            &router,
            "GET",
            &format!("/api/v1/settings/recordings/retention-preview?retention_days={days}"),
            &app.auth,
            None,
        )
        .await;
        expect(&r, StatusCode::OK, &days.to_string());
        assert_eq!(r.body["retention_days"], days);
        assert_eq!(r.body["expired"], expected, "{days}");
    }
    for query in [
        "retention_days=0",
        "retention_days=3651",
        "retention_days=tanti",
        "",
    ] {
        let r = send(
            &router,
            "GET",
            &format!("/api/v1/settings/recordings/retention-preview?{query}"),
            &app.auth,
            None,
        )
        .await;
        expect(&r, StatusCode::UNPROCESSABLE_ENTITY, query);
        assert_eq!(r.field(), Some("retention_days"), "{query}");
    }
    // Nessuna scrittura.
    assert_eq!(counter.settled().await, 0);
    let r = send(
        &router,
        "GET",
        "/api/v1/settings/recordings",
        &app.auth,
        None,
    )
    .await;
    assert_eq!(r.body["retention_days"], 30);
    assert_eq!(
        ids(&send(&router, "GET", "/api/v1/recordings", &app.auth, None).await).len(),
        3
    );
    assert!(
        cfx.audit_all()
            .await
            .iter()
            .all(|e| !e.action.starts_with("settings"))
    );
}

#[tokio::test]
async fn openapi_settings_recordings_present() {
    let document = serde_json::to_value(yggdrasil_server::api_v1::openapi()).unwrap();
    let paths = &document["paths"];
    assert!(paths["/api/v1/settings/recordings"]["get"].is_object());
    assert!(paths["/api/v1/settings/recordings"]["patch"].is_object());
    assert!(paths["/api/v1/settings/recordings/retention-preview"]["get"].is_object());
    assert!(paths["/api/v1/settings/recordings"]["put"].is_null());
    let schemas = &document["components"]["schemas"];
    let settings = &schemas["RecordingsSettings"]["properties"];
    for field in ["retention_days", "announce_sound", "used_bytes"] {
        assert!(settings[field].is_object(), "{field}");
    }
    assert!(schemas["RetentionPreview"]["properties"]["expired"].is_object());
}

// --- Comuni ---

#[tokio::test]
async fn unknown_field_and_empty_patch_422() {
    let cfx = config_fixture().await;
    seeded(&cfx).await;
    let router = cfx.router();
    let app = writer(&cfx, "scrittore").await;
    let id = message_ids(&router, &app.auth, "100").await[0].clone();
    let message = format!("/api/v1/voicemail-boxes/100/messages/{id}");
    for (uri, bodies) in [
        (
            "/api/v1/extensions/100/voicemail",
            vec![
                json!({}),
                json!({"pippo": 1}),
                json!({"extension": "101"}),
                json!({"pin_set": true}),
                json!({"pin": {"set": "4321"}}),
            ],
        ),
        (
            message.as_str(),
            vec![json!({}), json!({"folder": "old", "index": 0})],
        ),
        (
            "/api/v1/settings/recordings",
            vec![
                json!({}),
                json!({"used_bytes": 5}),
                json!({"dry_run": true}),
            ],
        ),
    ] {
        for body in bodies {
            let r = send(&router, "PATCH", uri, &app.auth, Some(body.clone())).await;
            expect(
                &r,
                StatusCode::UNPROCESSABLE_ENTITY,
                &format!("{uri} {body}"),
            );
            assert_eq!(r.code(), "validation", "{uri} {body}");
        }
    }
    // Nulla è cambiato.
    let stored = get_box(&cfx.acme().db, "100").await.unwrap().unwrap();
    assert_eq!(stored.pin.expose(), "4321");
    assert_eq!(message_ids(&router, &app.auth, "100").await.len(), 2);
    assert!(
        cfx.audit_all()
            .await
            .iter()
            .all(|e| { !e.action.starts_with("voicemail") && !e.action.starts_with("settings") })
    );
}

#[tokio::test]
async fn other_tenant_not_found() {
    let cfx = config_fixture().await;
    let beta = &cfx.beta;
    enable_box(&beta.db, "beta", "100").await;
    put_message(
        &spool(&cfx),
        "beta",
        "100",
        "INBOX",
        0,
        1_795_000_000,
        "<101>",
        b"beta",
    );
    let beta_path = add_recording(&cfx, &beta.db, meta("beta", "rb", 1_790_000_000_000)).await;
    let beta_rows = voicemail::messages(cfx.state(), beta, "100", true)
        .await
        .unwrap();
    let id = beta_rows[0].id.clone();

    let router = cfx.router();
    let app = writer(&cfx, "scrittore").await;
    let message = format!("/api/v1/voicemail-boxes/100/messages/{id}");
    for uri in [
        "/api/v1/extensions/100/voicemail".to_string(),
        "/api/v1/voicemail-boxes/100/messages".to_string(),
        format!("{message}/audio"),
        "/api/v1/recordings/rb".to_string(),
        "/api/v1/recordings/rb/audio".to_string(),
    ] {
        let r = send(&router, "GET", &uri, &app.auth, None).await;
        expect(&r, StatusCode::NOT_FOUND, &uri);
        assert_eq!(r.code(), "not_found", "{uri}");
    }
    for (method, uri, body) in [
        ("PATCH", message.clone(), Some(json!({"folder": "old"}))),
        ("DELETE", message.clone(), None),
        ("DELETE", "/api/v1/recordings/rb".to_string(), None),
        (
            "PATCH",
            "/api/v1/extensions/100/voicemail".to_string(),
            Some(json!({"max_messages": 5})),
        ),
    ] {
        let r = send(&router, method, &uri, &app.auth, body).await;
        expect(&r, StatusCode::NOT_FOUND, &uri);
    }
    for uri in ["/api/v1/voicemail-boxes", "/api/v1/recordings"] {
        let r = send(&router, "GET", uri, &app.auth, None).await;
        assert!(items(&r).is_empty(), "{uri}");
    }
    // In beta tutto è rimasto.
    assert!(beta_path.exists());
    assert!(get_recording(&beta.db, "rb").await.unwrap().is_some());
    let rows = voicemail::messages(cfx.state(), beta, "100", true)
        .await
        .unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].folder, Folder::Inbox);
    assert!(
        get_box(&beta.db, "100")
            .await
            .unwrap()
            .unwrap()
            .max_messages
            != 5
    );
}

#[derive(Clone, Default)]
struct Logs(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for Logs {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for Logs {
    type Writer = Logs;

    fn make_writer(&'a self) -> Self::Writer {
        self.clone()
    }
}

#[tokio::test]
async fn secrets_never_leak() {
    let logs = Logs::default();
    let subscriber = tracing_subscriber::fmt()
        .with_writer(logs.clone())
        .with_ansi(false)
        .with_max_level(tracing::Level::TRACE)
        .finish();
    // Globale: raccoglie anche i compiti avviati dal router (nextest dà un
    // processo a ogni test).
    tracing::subscriber::set_global_default(subscriber).expect("un solo subscriber globale");

    let cfx = config_fixture().await;
    seeded(&cfx).await;
    let router = cfx.router();
    let (_, admin) = cfx.admin().await;
    let app = writer(&cfx, "scrittore").await;
    let uri = "/api/v1/extensions/100/voicemail";
    let r = send(
        &router,
        "PATCH",
        uri,
        &admin,
        Some(json!({"pin": "86420", "email": "segreta@example.com"})),
    )
    .await;
    expect(&r, StatusCode::OK, "PIN");
    let r = send(&router, "PATCH", uri, &admin, Some(json!({"pin": "13"}))).await;
    expect(&r, StatusCode::UNPROCESSABLE_ENTITY, "PIN corto");
    for id in message_ids(&router, &app.auth, "100").await {
        let message = format!("/api/v1/voicemail-boxes/100/messages/{id}");
        let r = get_raw(&router, &format!("{message}/audio"), &app.auth, &[]).await;
        assert_eq!(r.status, StatusCode::OK);
        let r = send(
            &router,
            "PATCH",
            &message,
            &app.auth,
            Some(json!({"folder": "old"})),
        )
        .await;
        expect(&r, StatusCode::OK, "spostamento");
        let r = send(&router, "DELETE", &message, &app.auth, None).await;
        expect(&r, StatusCode::NO_CONTENT, "cancellazione");
    }
    let r = get_raw(&router, "/api/v1/recordings/r1/audio", &app.auth, &[]).await;
    assert_eq!(r.status, StatusCode::OK);
    let r = send(&router, "DELETE", "/api/v1/recordings/r1", &app.auth, None).await;
    expect(&r, StatusCode::NO_CONTENT, "registrazione");

    let audit = format!("{:?}", cfx.audit_all().await);
    let logs = String::from_utf8(logs.0.lock().unwrap().clone()).unwrap();
    for secret in [
        "86420",
        "4321",
        "segreta@example.com",
        "3331234567",
        "Rossi",
    ] {
        assert!(!audit.contains(secret), "{secret} nell'audit");
        assert!(!logs.contains(secret), "{secret} nei log");
    }
    assert!(!cfx.audit("voicemail_box.update").await.is_empty());

    use yggdrasil_server::api_v1::voicemail::BoxPatchBody;
    let body: BoxPatchBody =
        serde_json::from_value(json!({"pin": "86420", "email": "segreta@example.com"})).unwrap();
    let debug = format!("{body:?}");
    assert!(!debug.contains("86420"), "{debug}");
    let patch = BoxPatch::from(body);
    let debug = format!("{patch:?}");
    assert!(!debug.contains("86420"), "{debug}");
}

#[tokio::test]
async fn audit_entries_with_actor() {
    let cfx = config_fixture().await;
    seeded(&cfx).await;
    let router = cfx.router();
    let (admin_id, admin) = cfx.admin().await;
    let app = writer(&cfx, "scrittore").await;
    let ids = message_ids(&router, &app.auth, "100").await;

    let r = send(
        &router,
        "PATCH",
        "/api/v1/extensions/100/voicemail",
        &admin,
        Some(json!({"pin": "8642", "email": "mario@example.com"})),
    )
    .await;
    expect(&r, StatusCode::OK, "casella");
    let r = send(
        &router,
        "PATCH",
        &format!("/api/v1/voicemail-boxes/100/messages/{}", ids[0]),
        &app.auth,
        Some(json!({"folder": "old"})),
    )
    .await;
    expect(&r, StatusCode::OK, "spostamento");
    let r = send(
        &router,
        "DELETE",
        &format!("/api/v1/voicemail-boxes/100/messages/{}", ids[1]),
        &app.auth,
        None,
    )
    .await;
    expect(&r, StatusCode::NO_CONTENT, "cancellazione");
    let r = send(
        &router,
        "PATCH",
        "/api/v1/settings/recordings",
        &app.auth,
        Some(json!({"retention_days": 90, "announce_sound": null})),
    )
    .await;
    expect(&r, StatusCode::OK, "impostazioni");
    let r = send(&router, "DELETE", "/api/v1/recordings/r1", &app.auth, None).await;
    expect(&r, StatusCode::NO_CONTENT, "registrazione");

    for (action, actor, subject) in [
        ("voicemail_box.update", admin_id.as_str(), "100"),
        ("voicemail.message_move", app.actor.as_str(), "100"),
        ("voicemail.message_delete", app.actor.as_str(), "100"),
        (
            "settings.recordings",
            app.actor.as_str(),
            "retention_days, announce_sound",
        ),
        ("recording.delete", app.actor.as_str(), "r1"),
    ] {
        let entries = cfx.audit(action).await;
        assert_eq!(entries.len(), 1, "{action}");
        assert_eq!(entries[0].user, actor, "{action}");
        assert_eq!(entries[0].subject, subject, "{action}");
    }
    let audit = format!("{:?}", cfx.audit_all().await);
    assert!(!audit.contains("8642") && !audit.contains("mario@example.com"));

    // Una scrittura rifiutata non lascia voci.
    let r = send(
        &router,
        "PATCH",
        "/api/v1/extensions/100/voicemail",
        &admin,
        Some(json!({"max_seconds": 1})),
    )
    .await;
    expect(&r, StatusCode::UNPROCESSABLE_ENTITY, "rifiutata");
    assert_eq!(cfx.audit("voicemail_box.update").await.len(), 1);
}

#[tokio::test]
async fn openapi_lists_routes_and_schemas() {
    let document = serde_json::to_value(yggdrasil_server::api_v1::openapi()).unwrap();
    for (method, uri, _, _, _) in matrix("x") {
        let path = uri
            .split('?')
            .next()
            .unwrap()
            .replace("/extensions/100/", "/extensions/{number}/")
            .replace("/voicemail-boxes/100/", "/voicemail-boxes/{number}/")
            .replace("/messages/x", "/messages/{id}")
            .replace("/recordings/r1", "/recordings/{id}");
        let operation = &document["paths"][&path][method.to_lowercase()];
        assert!(operation.is_object(), "{method} {path} assente");
        let responses = operation["responses"].as_object().unwrap();
        for status in ["401", "403", "429"] {
            assert!(
                responses.contains_key(status),
                "{method} {path} senza {status}"
            );
        }
    }
    let audio = &document["paths"]["/api/v1/recordings/{id}/audio"]["get"]["responses"];
    assert!(audio["200"]["content"]["audio/wav"].is_object());
    assert!(audio["206"].is_object());
    assert!(audio["416"].is_object());
    let message = &document["paths"]["/api/v1/voicemail-boxes/{number}/messages/{id}/audio"]["get"]
        ["responses"];
    assert!(message["200"].is_object());

    let schemas = &document["components"]["schemas"];
    for name in [
        "VoicemailBoxView",
        "BoxSummary",
        "VoicemailMessage",
        "RecordingView",
        "RecordingsSettings",
        "RetentionPreview",
        "BoxPatchBody",
        "MessagePatchBody",
        "RecordingsSettingsPatchBody",
        "Folder",
        "Greetings",
        "RecordingOrigin",
    ] {
        assert!(schemas[name].is_object(), "schema {name} assente");
    }
    let view = &schemas["VoicemailBoxView"]["properties"];
    for field in [
        "extension",
        "enabled",
        "pin_set",
        "email",
        "language",
        "on_no_answer",
        "ring_seconds",
        "greetings",
        "new",
        "old",
    ] {
        assert!(view[field].is_object(), "VoicemailBoxView.{field}");
    }
    assert!(view.get("pin").is_none());
    let message = &schemas["VoicemailMessage"]["properties"];
    assert!(message["received_at"].is_object());
    assert!(message.get("index").is_none());
    assert!(message.get("received_ms").is_none());
    let recording = &schemas["RecordingView"]["properties"];
    assert!(recording["started_at"].is_object());
    assert!(recording.get("started_ms").is_none());
    assert!(recording.get("file").is_none());
    for name in [
        "BoxStatus",
        "MessageRow",
        "RecordingMeta",
        "RecordingsPage",
        "RecordingSettings",
        "VoicemailBox",
        "BoxInput",
    ] {
        assert!(schemas.get(name).is_none(), "schema {name} presente");
    }
}
