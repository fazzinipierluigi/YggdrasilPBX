//! Rotte REST vecchie delle applicazioni di chiamata e delle code tolte
//! (Fase 4, pezzo 7b, spec §16, §17 e §21, Task 6 del piano): le 60 rotte
//! sotto `/{tenant}/` di audio, IVR, ring group, paging, parcheggio,
//! conferenze, caselle vocali, registrazioni e code non rispondono più, e
//! nessuna `PermissionDeclaration` ne porta il percorso. Restano le sei rotte
//! interne del pannello (file dell'audio, ascolto e download di registrazioni
//! e messaggi), in `panel_files.rs`, con la sola sessione.

use crate::api_v1_users::cookie_of;
use crate::config_v1::{Auth, ConfigFx, config_fixture};
use crate::users_service::{add_role, add_user};

use axum::Router;
use axum::http::{HeaderMap, Request, StatusCode, header};
use mongodb::bson::DateTime;
use serde_json::Value;
use std::path::Path;
use tower::ServiceExt;
use yggdrasil_acl::{Level, Module, PanelRoute, PermissionDeclaration};
use yggdrasil_server::recordings::recordings_root;
use yggdrasil_telephony::recording::{RecordingMeta, RecordingOrigin, insert_recording};
use yggdrasil_telephony::voicemail::{Secret, VoicemailBox, set_box};

/// Le 60 rotte vecchie tolte (spec §17), con i parametri del percorso.
pub(crate) const OLD_ROUTES: [&str; 60] = [
    // Audio (5; il file resta nel pannello).
    "GET /{tenant}/sounds",
    "POST /{tenant}/sounds",
    "GET /{tenant}/sounds/{name}",
    "PUT /{tenant}/sounds/{name}",
    "DELETE /{tenant}/sounds/{name}",
    // IVR (5).
    "GET /{tenant}/ivrs",
    "POST /{tenant}/ivrs",
    "GET /{tenant}/ivrs/{name}",
    "PUT /{tenant}/ivrs/{name}",
    "DELETE /{tenant}/ivrs/{name}",
    // Ring group (5).
    "GET /{tenant}/ring-groups",
    "POST /{tenant}/ring-groups",
    "GET /{tenant}/ring-groups/{name}",
    "PUT /{tenant}/ring-groups/{name}",
    "DELETE /{tenant}/ring-groups/{name}",
    // Paging (5).
    "GET /{tenant}/page-groups",
    "POST /{tenant}/page-groups",
    "GET /{tenant}/page-groups/{name}",
    "PUT /{tenant}/page-groups/{name}",
    "DELETE /{tenant}/page-groups/{name}",
    // Parcheggio (6).
    "GET /{tenant}/parking-lots",
    "POST /{tenant}/parking-lots",
    "GET /{tenant}/parking-lots/{name}",
    "GET /{tenant}/parking-lots/{name}/live",
    "PUT /{tenant}/parking-lots/{name}",
    "DELETE /{tenant}/parking-lots/{name}",
    // Conferenze (12).
    "GET /{tenant}/conference-rooms",
    "POST /{tenant}/conference-rooms",
    "GET /{tenant}/conference-rooms/{number}",
    "GET /{tenant}/conference-rooms/{number}/live",
    "PUT /{tenant}/conference-rooms/{number}",
    "DELETE /{tenant}/conference-rooms/{number}",
    "POST /{tenant}/conference-rooms/{number}/participants/{channel}/mute",
    "POST /{tenant}/conference-rooms/{number}/participants/{channel}/unmute",
    "POST /{tenant}/conference-rooms/{number}/participants/{channel}/kick",
    "POST /{tenant}/conference-rooms/{number}/lock",
    "POST /{tenant}/conference-rooms/{number}/unlock",
    "POST /{tenant}/conference-rooms/{number}/end",
    // Caselle vocali (6; ascolto e download restano nel pannello).
    "GET /{tenant}/extensions/{number}/voicemail",
    "PUT /{tenant}/extensions/{number}/voicemail",
    "GET /{tenant}/voicemail-boxes",
    "GET /{tenant}/voicemail-boxes/{number}/messages",
    "PUT /{tenant}/voicemail-boxes/{number}/messages/{folder}/{index}/{id}/folder",
    "DELETE /{tenant}/voicemail-boxes/{number}/messages/{folder}/{index}/{id}",
    // Registrazioni (5; ascolto e download restano nel pannello).
    "GET /{tenant}/recordings",
    "GET /{tenant}/recordings/{id}",
    "DELETE /{tenant}/recordings/{id}",
    "GET /{tenant}/settings/recordings",
    "PUT /{tenant}/settings/recordings",
    // Code (11).
    "GET /{tenant}/queues",
    "POST /{tenant}/queues",
    "GET /{tenant}/queues/{number}",
    "PUT /{tenant}/queues/{number}",
    "DELETE /{tenant}/queues/{number}",
    "PUT /{tenant}/queues/{number}/settings",
    "GET /{tenant}/queues/{number}/live",
    "POST /{tenant}/queues/{number}/agents/{extension}/login",
    "POST /{tenant}/queues/{number}/agents/{extension}/logout",
    "POST /{tenant}/queues/{number}/agents/{extension}/pause",
    "POST /{tenant}/queues/{number}/agents/{extension}/resume",
];

/// Le sei rotte interne del pannello (spec §16) con il permesso di oggi
/// (modulo, livello, operazione).
const PANEL_ROUTES: [(&str, Module, Level, &str); 6] = [
    (
        "GET /{tenant}/sounds/{name}/file",
        Module::Sounds,
        Level::Elenco,
        "sounds.file",
    ),
    (
        "PUT /{tenant}/sounds/{name}/file",
        Module::Sounds,
        Level::Scrittura,
        "sounds.upload",
    ),
    (
        "GET /{tenant}/recordings/{id}/audio",
        Module::CallRecordings,
        Level::Lettura,
        "recordings.listen",
    ),
    (
        "GET /{tenant}/recordings/{id}/download",
        Module::CallRecordings,
        Level::Lettura,
        "recordings.download",
    ),
    (
        "GET /{tenant}/voicemail-boxes/{number}/messages/{folder}/{index}/{id}/audio",
        Module::Voicemail,
        Level::Elenco,
        "voicemail_boxes.messages.listen",
    ),
    (
        "GET /{tenant}/voicemail-boxes/{number}/messages/{folder}/{index}/{id}/download",
        Module::Voicemail,
        Level::Elenco,
        "voicemail_boxes.messages.download",
    ),
];

/// Prefissi delle famiglie di 7a e di 7b (dopo `/{tenant}`).
const OLD_FAMILIES: [&str; 17] = [
    // 7a.
    "/{tenant}/extensions",
    "/{tenant}/hot-desks",
    "/{tenant}/trunks",
    "/{tenant}/outbound-routes",
    "/{tenant}/inbound-routes",
    "/{tenant}/classes-of-service",
    "/{tenant}/schedules",
    "/{tenant}/settings",
    // 7b.
    "/{tenant}/sounds",
    "/{tenant}/ivrs",
    "/{tenant}/ring-groups",
    "/{tenant}/page-groups",
    "/{tenant}/parking-lots",
    "/{tenant}/conference-rooms",
    "/{tenant}/voicemail-boxes",
    "/{tenant}/recordings",
    "/{tenant}/queues",
];

/// Ogni modulo di 7b in scrittura, più i dati personali: con questi
/// permessi una rotta vecchia ancora montata risponderebbe, non darebbe 403.
const ALL_GRANTS: [(Module, Level); 11] = [
    (Module::Sounds, Level::Scrittura),
    (Module::Ivr, Level::Scrittura),
    (Module::RingGroups, Level::Scrittura),
    (Module::Paging, Level::Scrittura),
    (Module::Parking, Level::Scrittura),
    (Module::Conferences, Level::Scrittura),
    (Module::Voicemail, Level::Scrittura),
    (Module::Queues, Level::Scrittura),
    (Module::Extensions, Level::Scrittura),
    (Module::CallRecordings, Level::Scrittura),
    (Module::PersonalData, Level::Scrittura),
];

/// Router completo, come lo serve `run`, con l'indirizzo del client che il
/// firewall si aspetta.
fn full_router(state: &yggdrasil_server::AppState) -> Router {
    yggdrasil_server::app_router(state.clone()).layer(axum::middleware::from_fn(
        |mut request: axum::extract::Request, next: axum::middleware::Next| async move {
            request
                .extensions_mut()
                .insert(yggdrasil_server::ClientAddr(std::net::IpAddr::from([
                    127, 0, 0, 1,
                ])));
            next.run(request).await
        },
    ))
}

/// Percorso concreto: `acme`, numero `101`, nome `prova`, id `r1`, canale
/// `PJSIP-101-1`, interno `102`, messaggio `inbox/0`.
pub(crate) fn concrete(path: &str) -> String {
    path.replace("{tenant}", "acme")
        .replace("{number}", "101")
        .replace("{name}", "prova")
        .replace("{id}", "r1")
        .replace("{channel}", "PJSIP-101-1")
        .replace("{extension}", "102")
        .replace("{folder}", "inbox")
        .replace("{index}", "0")
}

/// Amministratore di `acme` (`tenant-admin` e `privacy-admin`) con in più
/// la scrittura su tutti i moduli di 7b.
async fn admin_session(cfx: &ConfigFx) -> String {
    add_role(&cfx.fx, "amministratore-7b", 10, &ALL_GRANTS).await;
    let Auth::Cookie(cookie) = cfx
        .session(
            "amministratore",
            &["tenant-admin", "privacy-admin", "amministratore-7b"],
        )
        .await
    else {
        panic!("la sessione è un cookie");
    };
    cookie
}

/// Risposta grezza.
struct Raw {
    status: StatusCode,
    headers: HeaderMap,
    bytes: Vec<u8>,
}

impl Raw {
    fn header(&self, name: header::HeaderName) -> &str {
        self.headers
            .get(name)
            .and_then(|value| value.to_str().ok())
            .unwrap_or("")
    }
}

async fn call(router: &Router, request: Request<axum::body::Body>) -> Raw {
    let response = router.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let headers = response.headers().clone();
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap()
        .to_vec();
    Raw {
        status,
        headers,
        bytes,
    }
}

#[test]
fn old_routes_are_the_60_of_the_spec() {
    let mut unique: Vec<&str> = OLD_ROUTES.to_vec();
    unique.sort_unstable();
    unique.dedup();
    assert_eq!(unique.len(), 60, "rotte vecchie ripetute");
    for route in OLD_ROUTES {
        let (_, path) = route.split_once(' ').unwrap();
        assert!(
            OLD_FAMILIES[8..]
                .iter()
                .chain(
                    [
                        "/{tenant}/extensions/{number}/voicemail",
                        "/{tenant}/settings/recordings"
                    ]
                    .iter()
                )
                .any(|family| path.starts_with(family)),
            "{route} non è di una famiglia di 7b"
        );
        assert!(
            !PANEL_ROUTES.iter().any(|(panel, ..)| *panel == route),
            "{route} è una rotta del pannello"
        );
    }
}

/// Ognuna delle 60 rotte vecchie, chiesta al router completo con la sessione
/// dell'amministratore, risponde il fallback del pannello: mai un 2xx, mai un
/// corpo JSON.
#[tokio::test]
async fn old_call_apps_routes_gone() {
    let cfx = config_fixture().await;
    let cookie = admin_session(&cfx).await;
    let router = full_router(cfx.state());
    for route in OLD_ROUTES {
        let (method, path) = route.split_once(' ').unwrap();
        let uri = concrete(path);
        let mut request = Request::builder()
            .method(method)
            .uri(&uri)
            .header(header::COOKIE, &cookie);
        let body = if method == "GET" || method == "DELETE" {
            axum::body::Body::empty()
        } else {
            request = request.header(header::CONTENT_TYPE, "application/json");
            axum::body::Body::from("{}")
        };
        let reply = call(&router, request.body(body).unwrap()).await;
        let status = reply.status;
        assert!(
            !status.is_success(),
            "{method} {uri} risponde ancora {status}"
        );
        assert!(
            status.is_client_error() || status.is_redirection(),
            "{method} {uri}: {status}, atteso il fallback del pannello"
        );
        let content_type = reply.header(header::CONTENT_TYPE).to_string();
        assert!(
            !content_type.contains("json"),
            "{method} {uri} risponde JSON ({content_type})"
        );
        assert!(
            serde_json::from_slice::<Value>(&reply.bytes).is_err(),
            "{method} {uri} risponde con un corpo JSON"
        );
    }
}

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

const BOUNDARY: &str = "ygg-test-boundary";

/// Corpo multipart con il solo campo `file`, come lo manda la libreria.
fn multipart(file: &[u8]) -> Vec<u8> {
    let mut body = format!(
        "--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"a.wav\"\r\nContent-Type: audio/wav\r\n\r\n"
    )
    .into_bytes();
    body.extend_from_slice(file);
    body.extend_from_slice(format!("\r\n--{BOUNDARY}--\r\n").as_bytes());
    body
}

const MESSAGE_AUDIO: &[u8] = b"audio-del-messaggio";
const RECORDING_AUDIO: &[u8] = b"RIFF0123456789abcdefWAVEdati-della-registrazione";

/// Messaggio `msg0000` nella cartella `INBOX` della casella 101 di `acme`.
fn put_message(spool: &Path) {
    let dir = spool.join("tenant-acme").join("101").join("INBOX");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("msg0000.txt"),
        ";\n; Message Information file\n;\n[message]\norigmailbox=101\ncallerid=\"Rossi\" <3331234567>\norigtime=1795000000\nduration=12\n",
    )
    .unwrap();
    std::fs::write(dir.join("msg0000.wav"), MESSAGE_AUDIO).unwrap();
}

/// Registrazione `r1` di `acme` con il suo file.
async fn add_recording(cfx: &ConfigFx) {
    let started = DateTime::now().timestamp_millis() - 120_000;
    let recording = RecordingMeta {
        id: "r1".to_string(),
        linkedid: "call-r1".to_string(),
        origin: RecordingOrigin::InboundRoute {
            id: "ingresso".to_string(),
            name: "ingresso".to_string(),
        },
        file: "acme/2026/06/15/rec-r1.wav".to_string(),
        started_at: DateTime::from_millis(started),
        ended_at: DateTime::from_millis(started + 60_000),
        duration_s: 60,
        size_bytes: RECORDING_AUDIO.len() as u64,
        caller: "+393331234567".to_string(),
        called: "101".to_string(),
        extensions: vec!["101".to_string()],
        search_numbers: vec!["+393331234567".to_string()],
        missing: false,
    };
    let path = recordings_root(&cfx.state().asterisk_data_dir).join(&recording.file);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, RECORDING_AUDIO).unwrap();
    assert!(insert_recording(&cfx.acme().db, &recording).await.unwrap());
}

/// Audio `prova`, casella 101 con un messaggio e registrazione `r1`.
async fn seeded(cfx: &ConfigFx) -> String {
    let db = &cfx.acme().db;
    yggdrasil_telephony::sound::create_sound(
        db,
        "prova",
        None,
        yggdrasil_telephony::sound::SoundOrigin::Uploaded,
        0,
        None,
    )
    .await
    .unwrap();
    yggdrasil_telephony::extension::create_extension(db, "101", "101", "acme")
        .await
        .unwrap();
    set_box(
        db,
        &VoicemailBox {
            enabled: true,
            pin: Secret::new("4321"),
            ..VoicemailBox::new("101")
        },
    )
    .await
    .unwrap();
    put_message(&yggdrasil_asterisk_supervisor::voicemail_spool_dir(
        &cfx.state().asterisk_data_dir,
    ));
    add_recording(cfx).await;
    let rows =
        yggdrasil_server::services::voicemail::messages(cfx.state(), cfx.acme(), "101", true)
            .await
            .unwrap();
    assert_eq!(rows.len(), 1);
    rows[0].id.clone()
}

/// Richiesta a una rotta del pannello con la credenziale `credential`:
/// il caricamento è multipart, il resto senza corpo.
fn panel_request(
    route: &str,
    message_id: &str,
    credential: (header::HeaderName, String),
    extra: &[(header::HeaderName, &str)],
    file: &[u8],
) -> Request<axum::body::Body> {
    let (method, path) = route.split_once(' ').unwrap();
    let uri = path
        .replace("{tenant}", "acme")
        .replace("{name}", "prova")
        .replace(
            "{id}",
            if path.contains("{folder}") {
                message_id
            } else {
                "r1"
            },
        )
        .replace("{number}", "101")
        .replace("{folder}", "inbox")
        .replace("{index}", "0");
    let mut builder = Request::builder()
        .method(method)
        .uri(uri)
        .header(credential.0, credential.1);
    for (name, value) in extra {
        builder = builder.header(name, *value);
    }
    if method == "PUT" {
        let body = multipart(file);
        builder
            .header(
                header::CONTENT_TYPE,
                format!("multipart/form-data; boundary={BOUNDARY}"),
            )
            .header(header::CONTENT_LENGTH, body.len())
            .body(axum::body::Body::from(body))
            .unwrap()
    } else {
        builder.body(axum::body::Body::empty()).unwrap()
    }
}

/// Le sei rotte del pannello (spec §16): dichiarate con la loro
/// `PermissionDeclaration` di oggi e una `PanelRoute`; con la sessione
/// rispondono come oggi (multipart e 413 del caricamento, `Range` delle
/// registrazioni, audit con l'utente, 403 senza `PersonalData` per i
/// messaggi); con un Bearer valido 401.
#[tokio::test]
async fn panel_routes_stay() {
    let _ = yggdrasil_server::panel_files::router;
    for (route, module, level, operation) in PANEL_ROUTES {
        let panel = inventory::iter::<PanelRoute>()
            .find(|panel| panel.route == route)
            .unwrap_or_else(|| panic!("{route} senza PanelRoute"));
        assert!(!panel.reason.trim().is_empty(), "{route} senza motivo");
        let declared = inventory::iter::<PermissionDeclaration>()
            .find(|declaration| declaration.route == route)
            .unwrap_or_else(|| panic!("{route} senza PermissionDeclaration"));
        assert_eq!(
            (declared.module, declared.level, declared.operation),
            (module, level, operation),
            "{route}"
        );
    }

    let cfx = config_fixture().await;
    let message_id = seeded(&cfx).await;
    add_role(
        &cfx.fx,
        "pannello-file",
        10,
        &[
            (Module::Sounds, Level::Scrittura),
            (Module::CallRecordings, Level::Lettura),
            (Module::Voicemail, Level::Elenco),
            (Module::PersonalData, Level::Lettura),
        ],
    )
    .await;
    let user = add_user(&cfx.fx, "pannello", &["pannello-file"]).await;
    let cookie = cookie_of(&cfx.fx, &user).await;
    let session = || (header::COOKIE, cookie.clone());
    let router = full_router(cfx.state());
    let wav = wav(8000, 8000);

    // Caricamento multipart: 200 con l'audio, poi il file convertito.
    let upload = call(
        &router,
        panel_request(PANEL_ROUTES[1].0, &message_id, session(), &[], &wav),
    )
    .await;
    assert_eq!(upload.status, StatusCode::OK, "{:?}", upload.bytes);
    let sound: Value = serde_json::from_slice(&upload.bytes).unwrap();
    assert_eq!(sound["name"], "prova", "{sound}");
    // Oltre il limite: 413 dal `Content-Length`, senza leggere il corpo.
    let too_large = vec![0u8; yggdrasil_telephony::sound_convert::MAX_SOUND_BYTES + 128 * 1024];
    let refused = call(
        &router,
        panel_request(PANEL_ROUTES[1].0, &message_id, session(), &[], &too_large),
    )
    .await;
    assert_eq!(refused.status, StatusCode::PAYLOAD_TOO_LARGE);
    // Senza `Content-Length` (corpo a pezzi): il campo `file` si legge a
    // pezzi e la lettura si ferma appena supera il limite, sempre 413; il
    // file di prima resta (il GET qui sotto lo rilegge).
    let body = multipart(&vec![
        0u8;
        yggdrasil_telephony::sound_convert::MAX_SOUND_BYTES + 1
    ]);
    let streamed = Request::builder()
        .method("PUT")
        .uri("/acme/sounds/prova/file")
        .header(header::COOKIE, session().1)
        .header(
            header::CONTENT_TYPE,
            format!("multipart/form-data; boundary={BOUNDARY}"),
        )
        .body(axum::body::Body::from(body))
        .unwrap();
    assert!(streamed.headers().get(header::CONTENT_LENGTH).is_none());
    let refused = call(&router, streamed).await;
    assert_eq!(refused.status, StatusCode::PAYLOAD_TOO_LARGE);
    let file = call(
        &router,
        panel_request(PANEL_ROUTES[0].0, &message_id, session(), &[], &[]),
    )
    .await;
    assert_eq!(file.status, StatusCode::OK);
    assert_eq!(file.header(header::CONTENT_TYPE), "audio/wav");
    assert_eq!(file.header(header::X_CONTENT_TYPE_OPTIONS), "nosniff");
    assert!(file.bytes.starts_with(b"RIFF"), "{:?}", &file.bytes[..8]);

    // Registrazione: intera, a pezzi con `Range`, scaricata; audit con l'utente.
    let listen = call(
        &router,
        panel_request(PANEL_ROUTES[2].0, &message_id, session(), &[], &[]),
    )
    .await;
    assert_eq!(listen.status, StatusCode::OK);
    assert_eq!(listen.header(header::CONTENT_TYPE), "audio/wav");
    assert_eq!(listen.bytes, RECORDING_AUDIO);
    let part = call(
        &router,
        panel_request(
            PANEL_ROUTES[2].0,
            &message_id,
            session(),
            &[(header::RANGE, "bytes=0-3")],
            &[],
        ),
    )
    .await;
    assert_eq!(part.status, StatusCode::PARTIAL_CONTENT);
    assert_eq!(part.bytes, b"RIFF");
    let outside = call(
        &router,
        panel_request(
            PANEL_ROUTES[2].0,
            &message_id,
            session(),
            &[(header::RANGE, "bytes=9000-9001")],
            &[],
        ),
    )
    .await;
    assert_eq!(outside.status, StatusCode::RANGE_NOT_SATISFIABLE);
    let download = call(
        &router,
        panel_request(PANEL_ROUTES[3].0, &message_id, session(), &[], &[]),
    )
    .await;
    assert_eq!(download.status, StatusCode::OK);
    assert!(
        download
            .header(header::CONTENT_DISPOSITION)
            .starts_with("attachment"),
        "{}",
        download.header(header::CONTENT_DISPOSITION)
    );
    assert_eq!(download.bytes, RECORDING_AUDIO);

    // Messaggio vocale: ascolto e download con `PersonalData`.
    let listen = call(
        &router,
        panel_request(PANEL_ROUTES[4].0, &message_id, session(), &[], &[]),
    )
    .await;
    assert_eq!(listen.status, StatusCode::OK);
    assert_eq!(listen.bytes, MESSAGE_AUDIO);
    assert_eq!(listen.header(header::CACHE_CONTROL), "no-store");
    let download = call(
        &router,
        panel_request(PANEL_ROUTES[5].0, &message_id, session(), &[], &[]),
    )
    .await;
    assert_eq!(download.status, StatusCode::OK);
    assert!(
        download
            .header(header::CONTENT_DISPOSITION)
            .starts_with("attachment"),
        "{}",
        download.header(header::CONTENT_DISPOSITION)
    );
    assert_eq!(download.bytes, MESSAGE_AUDIO);

    let audit = cfx.audit_all().await;
    for action in [
        "recording.listen",
        "recording.download",
        "voicemail.listen",
        "voicemail.download",
    ] {
        assert!(
            audit
                .iter()
                .any(|entry| entry.action == action && entry.user == user),
            "{action} senza la voce dell'utente: {audit:?}"
        );
    }

    // Senza `PersonalData`: 403 sui messaggi, senza voce d'audit.
    add_role(
        &cfx.fx,
        "senza-dati",
        10,
        &[
            (Module::Voicemail, Level::Elenco),
            (Module::CallRecordings, Level::Lettura),
        ],
    )
    .await;
    let Auth::Cookie(reader) = cfx.session("lettore", &["senza-dati"]).await else {
        panic!("la sessione è un cookie");
    };
    for route in [PANEL_ROUTES[4].0, PANEL_ROUTES[5].0] {
        let refused = call(
            &router,
            panel_request(
                route,
                &message_id,
                (header::COOKIE, reader.clone()),
                &[],
                &[],
            ),
        )
        .await;
        assert_eq!(refused.status, StatusCode::FORBIDDEN, "{route}");
    }
    assert_eq!(
        cfx.audit_all().await.len(),
        audit.len(),
        "un 403 non scrive l'audit"
    );

    // Un Bearer valido, con tutti i permessi, non apre nessuna delle sei.
    let app = cfx.app("pannello", &ALL_GRANTS).await;
    let Auth::Bearer(token) = app.auth else {
        panic!("l'applicazione ha un Bearer");
    };
    for (route, ..) in PANEL_ROUTES {
        let refused = call(
            &router,
            panel_request(
                route,
                &message_id,
                (header::AUTHORIZATION, format!("Bearer {token}")),
                &[],
                &wav,
            ),
        )
        .await;
        assert_eq!(
            refused.status,
            StatusCode::UNAUTHORIZED,
            "{route} con il solo Bearer"
        );
    }
}

/// Nessuna `PermissionDeclaration` porta ancora un percorso `/{tenant}/` delle
/// famiglie di 7a e di 7b, salvo le sei rotte del pannello.
#[test]
fn no_old_tenant_config_declarations() {
    let _ = yggdrasil_server::panel_files::router;
    let mut left = Vec::new();
    let mut kept = Vec::new();
    for declaration in inventory::iter::<PermissionDeclaration>() {
        let Some((_, path)) = declaration.route.split_once(' ') else {
            continue;
        };
        if !OLD_FAMILIES.iter().any(|family| path.starts_with(family)) {
            continue;
        }
        if PANEL_ROUTES
            .iter()
            .any(|(route, ..)| *route == declaration.route)
        {
            kept.push(declaration.route);
        } else {
            left.push(declaration.route);
        }
    }
    assert!(left.is_empty(), "dichiarazioni vecchie rimaste: {left:?}");
    kept.sort_unstable();
    let mut expected: Vec<&str> = PANEL_ROUTES.iter().map(|(route, ..)| *route).collect();
    expected.sort_unstable();
    assert_eq!(kept, expected);
}
