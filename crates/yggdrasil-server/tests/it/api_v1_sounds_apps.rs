//! Audio, IVR, ring group e paging nella v1 (Fase 4, pezzo 7b, spec §7-§10): servizi e rotte,
//! Task 2 del piano. Fixture comune: `crate::config_v1`. Interni e audio delle prove si creano
//! col dominio.

use crate::config_v1::{App, Auth, ConfigFx, ReloadCounter, Reply, config_fixture, send, send_raw};

use axum::Router;
use axum::http::{Request, StatusCode, header};
use serde_json::{Value, json};
use tower::ServiceExt;
use yggdrasil_acl::{Level, Module};
use yggdrasil_server::services::ivrs::{self as ivrs, IvrPatch};
use yggdrasil_server::services::paging::{self as paging, PageGroupPatch};
use yggdrasil_server::services::ring_groups::{self as ring_groups, RingGroupPatch};
use yggdrasil_server::services::sounds::{self as sounds, SoundPatch};
use yggdrasil_telephony::sound::{SoundOrigin, create_sound};
use yggdrasil_telephony::sound_convert::MAX_SOUND_BYTES;

// --- Aiuti ---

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

/// Risposta grezza (anche non JSON) di una richiesta con un corpo binario.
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

/// Richiesta con un corpo binario e le intestazioni `headers` (nessun
/// `Content-Type` se non è fra queste).
async fn send_bytes(
    router: &Router,
    method: &str,
    uri: &str,
    auth: &Auth,
    headers: &[(&str, &str)],
    body: Vec<u8>,
) -> RawReply {
    let mut request = Request::builder().method(method).uri(uri);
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
        .oneshot(request.body(axum::body::Body::from(body)).unwrap())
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

/// Carica un WAV di un secondo nell'audio `name`.
async fn put_wav(router: &Router, auth: &Auth, name: &str) -> RawReply {
    send_bytes(
        router,
        "PUT",
        &format!("/api/v1/sounds/{name}/file"),
        auth,
        &[("content-type", "audio/wav")],
        wav(8000, 8000),
    )
    .await
}

async fn add_extension(cfx: &ConfigFx, number: &str) {
    yggdrasil_telephony::extension::create_extension(
        &cfx.acme().db,
        number,
        number,
        cfx.acme().slug.as_str(),
    )
    .await
    .unwrap();
}

/// Audio `name` caricato (senza file su disco: basta per i riferimenti).
async fn sound(cfx: &ConfigFx, name: &str) {
    create_sound(
        &cfx.acme().db,
        name,
        None,
        SoundOrigin::Uploaded,
        1000,
        None,
    )
    .await
    .unwrap();
}

fn hangup() -> Value {
    json!({"kind": "hangup", "number": ""})
}

fn ivr_json(name: &str) -> Value {
    json!({"name": name, "greeting": "base", "no_input": hangup(), "invalid": hangup()})
}

fn ring_group_json(name: &str) -> Value {
    json!({"name": name, "members": [{"extension": "100"}], "no_answer": hangup()})
}

fn page_group_json(name: &str, number: &str) -> Value {
    json!({"name": name, "number": number, "members": ["100"]})
}

fn names(reply: &Reply) -> Vec<String> {
    reply.body["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["name"].as_str().unwrap().to_string())
        .collect()
}

fn expect(reply: &Reply, status: StatusCode, what: &str) {
    assert_eq!(reply.status, status, "{what}: {}", reply.body);
}

/// Base comune: interno 100, audio `base` caricato e IVR, ring group e
/// gruppo di paging delle rotte concrete della matrice.
async fn seeded(cfx: &ConfigFx) {
    add_extension(cfx, "100").await;
    sound(cfx, "base").await;
    let (state, acme) = (cfx.state(), cfx.acme());
    sounds::upload(state, acme, "base", wav(8000, 8000))
        .await
        .unwrap();
    let ivr: ivrs::IvrInput = serde_json::from_value(ivr_json("menu")).unwrap();
    ivrs::create(state, acme, "menu", ivr).await.unwrap();
    let group: ring_groups::RingGroupInput =
        serde_json::from_value(ring_group_json("vendite")).unwrap();
    ring_groups::create(state, acme, "vendite", group)
        .await
        .unwrap();
    let page: paging::PageGroupInput =
        serde_json::from_value(page_group_json("tutti", "790")).unwrap();
    paging::create(state, acme, "tutti", page).await.unwrap();
}

/// Le 22 rotte: metodo, percorso concreto, modulo e se basta `Elenco`.
const MATRIX: &[(&str, &str, Module, bool)] = &[
    ("GET", "/api/v1/sounds", Module::Sounds, true),
    ("POST", "/api/v1/sounds", Module::Sounds, false),
    ("GET", "/api/v1/sounds/base", Module::Sounds, true),
    ("PATCH", "/api/v1/sounds/base", Module::Sounds, false),
    ("DELETE", "/api/v1/sounds/base", Module::Sounds, false),
    ("GET", "/api/v1/sounds/base/file", Module::Sounds, true),
    ("PUT", "/api/v1/sounds/base/file", Module::Sounds, false),
    ("GET", "/api/v1/ivrs", Module::Ivr, true),
    ("POST", "/api/v1/ivrs", Module::Ivr, false),
    ("GET", "/api/v1/ivrs/menu", Module::Ivr, true),
    ("PATCH", "/api/v1/ivrs/menu", Module::Ivr, false),
    ("DELETE", "/api/v1/ivrs/menu", Module::Ivr, false),
    ("GET", "/api/v1/ring-groups", Module::RingGroups, true),
    ("POST", "/api/v1/ring-groups", Module::RingGroups, false),
    (
        "GET",
        "/api/v1/ring-groups/vendite",
        Module::RingGroups,
        true,
    ),
    (
        "PATCH",
        "/api/v1/ring-groups/vendite",
        Module::RingGroups,
        false,
    ),
    (
        "DELETE",
        "/api/v1/ring-groups/vendite",
        Module::RingGroups,
        false,
    ),
    ("GET", "/api/v1/page-groups", Module::Paging, true),
    ("POST", "/api/v1/page-groups", Module::Paging, false),
    ("GET", "/api/v1/page-groups/tutti", Module::Paging, true),
    ("PATCH", "/api/v1/page-groups/tutti", Module::Paging, false),
    ("DELETE", "/api/v1/page-groups/tutti", Module::Paging, false),
];

const MODULES: [Module; 4] = [
    Module::Sounds,
    Module::Ivr,
    Module::RingGroups,
    Module::Paging,
];

async fn writer(cfx: &ConfigFx, name: &str) -> App {
    let grants: Vec<(Module, Level)> = MODULES
        .iter()
        .map(|module| (*module, Level::Scrittura))
        .collect();
    cfx.app(name, &grants).await
}

/// Giro completo delle 22 rotte con `auth`: tutte 2xx. `n` distingue nomi e
/// numeri dei giri.
async fn full_round(router: &Router, auth: &Auth, n: u32) {
    let sound = format!("audio{n}");
    let r = send(router, "GET", "/api/v1/sounds", auth, None).await;
    expect(&r, StatusCode::OK, "elenco audio");
    let r = send(
        router,
        "POST",
        "/api/v1/sounds",
        auth,
        Some(json!({"name": sound})),
    )
    .await;
    expect(&r, StatusCode::CREATED, "creazione audio");
    let base = format!("/api/v1/sounds/{sound}");
    let r = send(router, "GET", &base, auth, None).await;
    expect(&r, StatusCode::OK, "dettaglio audio");
    let r = send(
        router,
        "PATCH",
        &base,
        auth,
        Some(json!({"description": "Prova"})),
    )
    .await;
    expect(&r, StatusCode::OK, "modifica audio");
    let r = put_wav(router, auth, &sound).await;
    assert_eq!(r.status, StatusCode::OK, "caricamento: {:?}", r.json());
    let r = send_bytes(router, "GET", &format!("{base}/file"), auth, &[], vec![]).await;
    assert_eq!(r.status, StatusCode::OK, "file");
    let r = send(router, "DELETE", &base, auth, None).await;
    expect(&r, StatusCode::NO_CONTENT, "cancellazione audio");

    let families = [
        (
            "ivrs",
            ivr_json(&format!("menu{n}")),
            json!({"timeout_s": 7}),
        ),
        (
            "ring-groups",
            ring_group_json(&format!("gruppo{n}")),
            json!({"ring_s": 30}),
        ),
        (
            "page-groups",
            page_group_json(&format!("annuncio{n}"), &format!("78{n}")),
            json!({"max_seconds": 60}),
        ),
    ];
    for (family, create, change) in families {
        let list = format!("/api/v1/{family}");
        let r = send(router, "GET", &list, auth, None).await;
        expect(&r, StatusCode::OK, &format!("elenco {family}"));
        let r = send(router, "POST", &list, auth, Some(create.clone())).await;
        expect(&r, StatusCode::CREATED, &format!("creazione {family}"));
        let one = format!("{list}/{}", create["name"].as_str().unwrap());
        let r = send(router, "GET", &one, auth, None).await;
        expect(&r, StatusCode::OK, &format!("dettaglio {family}"));
        let r = send(router, "PATCH", &one, auth, Some(change)).await;
        expect(&r, StatusCode::OK, &format!("modifica {family}"));
        let r = send(router, "DELETE", &one, auth, None).await;
        expect(
            &r,
            StatusCode::NO_CONTENT,
            &format!("cancellazione {family}"),
        );
    }
}

// --- Permessi ---

#[tokio::test]
async fn permissions_matrix() {
    let cfx = config_fixture().await;
    seeded(&cfx).await;
    let router = cfx.router();
    assert_eq!(MATRIX.len(), 22);

    let reader_grants: Vec<(Module, Level)> = MODULES
        .iter()
        .map(|module| (*module, Level::Elenco))
        .collect();
    let reader = cfx.app("lettore", &reader_grants).await;
    let stranger = cfx
        .app("estraneo", &[(Module::Trunks, Level::Scrittura)])
        .await;
    for (method, uri, _, list_level) in MATRIX {
        let reply = send(&router, method, uri, &Auth::None, None).await;
        assert_eq!(reply.status, StatusCode::UNAUTHORIZED, "{method} {uri}");
        let reply = send(&router, method, uri, &stranger.auth, None).await;
        assert_eq!(reply.status, StatusCode::FORBIDDEN, "{method} {uri}");
        assert_eq!(reply.code(), "forbidden", "{method} {uri}");
        let reply = send_bytes(&router, method, uri, &reader.auth, &[], vec![]).await;
        if *list_level {
            assert_eq!(reply.status, StatusCode::OK, "{method} {uri}");
        } else {
            assert_eq!(reply.status, StatusCode::FORBIDDEN, "{method} {uri}");
            assert_eq!(reply.json()["error"]["code"], "forbidden", "{method} {uri}");
        }
    }
    // Ogni rotta chiede il suo modulo: Elenco di un altro non basta.
    for (index, (method, uri, module, _)) in MATRIX.iter().filter(|row| row.3).enumerate() {
        let other = MODULES.iter().find(|m| *m != module).unwrap();
        let app = cfx
            .app(&format!("altro-{index}"), &[(*other, Level::Scrittura)])
            .await;
        let reply = send(&router, method, uri, &app.auth, None).await;
        assert_eq!(reply.status, StatusCode::FORBIDDEN, "{method} {uri}");
    }

    let (_, admin) = cfx.admin().await;
    full_round(&router, &admin, 1).await;
    let writer = writer(&cfx, "scrittore").await;
    full_round(&router, &writer.auth, 2).await;
}

// --- Audio ---

#[tokio::test]
async fn create_pending_then_upload() {
    let cfx = config_fixture().await;
    let router = cfx.router();
    let (_, admin) = cfx.admin().await;

    let r = send(
        &router,
        "POST",
        "/api/v1/sounds",
        &admin,
        Some(json!({"name": "saluto", "description": "Saluto", "phone_code": "12"})),
    )
    .await;
    expect(&r, StatusCode::CREATED, "creazione");
    assert_eq!(r.body["origin"], "pending");
    assert_eq!(r.body["duration_ms"], 0);
    assert_eq!(r.body["phone_code"], "12");

    let r = put_wav(&router, &admin, "saluto").await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.json());
    let body = r.json();
    assert_eq!(body["origin"], "uploaded");
    assert!(body["duration_ms"].as_u64().unwrap() > 0, "{body}");
    assert_eq!(body["description"], "Saluto");

    let r = send_bytes(
        &router,
        "GET",
        "/api/v1/sounds/saluto/file",
        &admin,
        &[],
        vec![],
    )
    .await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(r.headers[header::CONTENT_TYPE], "audio/wav");
    assert_eq!(r.headers[header::X_CONTENT_TYPE_OPTIONS], "nosniff");
    assert!(r.bytes.starts_with(b"RIFF"));

    // Il caricamento non crea la voce: la crea il POST.
    let r = put_wav(&router, &admin, "assente").await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    assert_eq!(r.json()["error"]["code"], "not_found");
    let r = send(&router, "GET", "/api/v1/sounds/assente", &admin, None).await;
    expect(&r, StatusCode::NOT_FOUND, "voce non creata");

    // Anche un MP3 è ammesso.
    let mp3: &[u8] =
        include_bytes!("../../../yggdrasil-telephony/tests/fixtures/sounds/tone-44k-stereo-1s.mp3");
    let r = send_bytes(
        &router,
        "PUT",
        "/api/v1/sounds/saluto/file",
        &admin,
        &[("content-type", "audio/mpeg")],
        mp3.to_vec(),
    )
    .await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.json());
}

#[tokio::test]
async fn upload_wrong_type_422() {
    let cfx = config_fixture().await;
    let router = cfx.router();
    let (_, admin) = cfx.admin().await;
    sound(&cfx, "base").await;
    for headers in [
        vec![("content-type", "text/plain")],
        vec![("content-type", "multipart/form-data; boundary=x")],
        vec![],
    ] {
        let r = send_bytes(
            &router,
            "PUT",
            "/api/v1/sounds/base/file",
            &admin,
            &headers,
            wav(8000, 800),
        )
        .await;
        assert_eq!(r.status, StatusCode::UNPROCESSABLE_ENTITY, "{headers:?}");
        let body = r.json();
        assert_eq!(body["error"]["code"], "validation");
        assert_eq!(body["error"]["field"], "file");
    }
    // Parametri del tipo ammessi.
    let r = send_bytes(
        &router,
        "PUT",
        "/api/v1/sounds/base/file",
        &admin,
        &[("content-type", "Audio/WAV; charset=binary")],
        wav(8000, 800),
    )
    .await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.json());
}

#[tokio::test]
async fn upload_too_large_413() {
    let cfx = config_fixture().await;
    let router = cfx.router();
    let (_, admin) = cfx.admin().await;
    sound(&cfx, "base").await;
    let declared = (MAX_SOUND_BYTES + 1).to_string();

    // Dal Content-Length dichiarato, prima di leggere.
    let r = send_bytes(
        &router,
        "PUT",
        "/api/v1/sounds/base/file",
        &admin,
        &[("content-type", "audio/wav"), ("content-length", &declared)],
        wav(8000, 800),
    )
    .await;
    assert_eq!(r.status, StatusCode::PAYLOAD_TOO_LARGE);
    let body = r.json();
    assert_eq!(body["error"]["code"], "validation");
    assert_eq!(body["error"]["field"], "file");

    // Da un corpo che supera il limite senza dichiararlo.
    let r = send_bytes(
        &router,
        "PUT",
        "/api/v1/sounds/base/file",
        &admin,
        &[("content-type", "audio/wav")],
        vec![0u8; MAX_SOUND_BYTES + 1],
    )
    .await;
    assert_eq!(r.status, StatusCode::PAYLOAD_TOO_LARGE);
    let body = r.json();
    assert_eq!(body["error"]["code"], "validation");
    assert_eq!(body["error"]["field"], "file");

    // L'audio è rimasto quello di prima.
    let r = send(&router, "GET", "/api/v1/sounds/base", &admin, None).await;
    assert_eq!(r.body["duration_ms"], 1000);
}

#[tokio::test]
async fn upload_broken_file_422_no_library_text() {
    let cfx = config_fixture().await;
    let router = cfx.router();
    let (_, admin) = cfx.admin().await;
    sound(&cfx, "base").await;
    let garbage: Vec<u8> = b"questo non e' audio ".repeat(200);
    let r = send_bytes(
        &router,
        "PUT",
        "/api/v1/sounds/base/file",
        &admin,
        &[("content-type", "audio/wav")],
        garbage,
    )
    .await;
    assert_eq!(r.status, StatusCode::UNPROCESSABLE_ENTITY);
    let body = r.json();
    assert_eq!(body["error"]["code"], "validation");
    assert_eq!(body["error"]["field"], "file");
    let message = body["error"]["message"].as_str().unwrap();
    assert_eq!(
        message,
        "File audio non leggibile: sono ammessi WAV PCM 8/16/24 bit e MP3."
    );
    // Nessun testo della libreria di decodifica.
    for library in ["(", "symphonia", "probe", "unsupported", "rubato"] {
        assert!(!message.to_lowercase().contains(library), "{message}");
    }
    let r = send(&router, "GET", "/api/v1/sounds/base", &admin, None).await;
    assert_eq!(r.body["duration_ms"], 1000);
}

#[tokio::test]
async fn file_of_pending_404() {
    let cfx = config_fixture().await;
    let router = cfx.router();
    let (_, admin) = cfx.admin().await;
    let r = send(
        &router,
        "POST",
        "/api/v1/sounds",
        &admin,
        Some(json!({"name": "attesa"})),
    )
    .await;
    expect(&r, StatusCode::CREATED, "creazione");
    let r = send(&router, "GET", "/api/v1/sounds/attesa/file", &admin, None).await;
    expect(&r, StatusCode::NOT_FOUND, "file in attesa");
    assert_eq!(r.code(), "not_found");
    // Caricato ma senza file su disco: 404, non 500.
    sound(&cfx, "senzafile").await;
    let r = send(
        &router,
        "GET",
        "/api/v1/sounds/senzafile/file",
        &admin,
        None,
    )
    .await;
    expect(&r, StatusCode::NOT_FOUND, "file assente");
}

#[tokio::test]
async fn sound_in_use_409() {
    let cfx = config_fixture().await;
    let router = cfx.router();
    let (_, admin) = cfx.admin().await;
    sound(&cfx, "base").await;
    let r = send(
        &router,
        "POST",
        "/api/v1/ivrs",
        &admin,
        Some(ivr_json("menu")),
    )
    .await;
    expect(&r, StatusCode::CREATED, "IVR");
    let r = send(&router, "DELETE", "/api/v1/sounds/base", &admin, None).await;
    expect(&r, StatusCode::CONFLICT, "audio usato");
    assert_eq!(r.code(), "in_use");
    assert_eq!(r.users(), ["ivr menu"]);
    let r = send(&router, "GET", "/api/v1/sounds/base", &admin, None).await;
    assert_eq!(r.body["used_by"], json!(["ivr menu"]));
}

#[tokio::test]
async fn updated_at_rfc3339() {
    let cfx = config_fixture().await;
    let router = cfx.router();
    let (_, admin) = cfx.admin().await;
    sound(&cfx, "base").await;
    let r = send(&router, "GET", "/api/v1/sounds/base", &admin, None).await;
    expect(&r, StatusCode::OK, "dettaglio");
    let updated = r.body["updated_at"].as_str().unwrap();
    assert!(updated.ends_with('Z'), "{updated}");
    mongodb::bson::DateTime::parse_rfc3339_str(updated).unwrap();
    assert!(r.body.get("updated_at_ms").is_none());
    let r = send(&router, "GET", "/api/v1/sounds", &admin, None).await;
    assert!(r.body["items"][0]["updated_at"].is_string());
}

// --- IVR, ring group, paging ---

#[tokio::test]
async fn create_and_list_order() {
    let cfx = config_fixture().await;
    add_extension(&cfx, "100").await;
    sound(&cfx, "base").await;
    let router = cfx.router();
    let (_, admin) = cfx.admin().await;
    for (index, name) in ["gamma", "alfa", "beta"].iter().enumerate() {
        let r = send(
            &router,
            "POST",
            "/api/v1/ivrs",
            &admin,
            Some(ivr_json(name)),
        )
        .await;
        expect(&r, StatusCode::CREATED, "IVR");
        let r = send(
            &router,
            "POST",
            "/api/v1/ring-groups",
            &admin,
            Some(ring_group_json(name)),
        )
        .await;
        expect(&r, StatusCode::CREATED, "ring group");
        let r = send(
            &router,
            "POST",
            "/api/v1/page-groups",
            &admin,
            Some(page_group_json(name, &format!("79{index}"))),
        )
        .await;
        expect(&r, StatusCode::CREATED, "paging");
        let r = send(
            &router,
            "POST",
            "/api/v1/sounds",
            &admin,
            Some(json!({"name": name})),
        )
        .await;
        expect(&r, StatusCode::CREATED, "audio");
    }
    for family in ["ivrs", "ring-groups", "page-groups"] {
        let r = send(&router, "GET", &format!("/api/v1/{family}"), &admin, None).await;
        expect(&r, StatusCode::OK, family);
        assert_eq!(names(&r), ["alfa", "beta", "gamma"], "{family}");
        let r = send(
            &router,
            "GET",
            &format!("/api/v1/{family}?limit=1"),
            &admin,
            None,
        )
        .await;
        assert_eq!(names(&r), ["alfa"], "{family}");
        let cursor = r.body["next_cursor"].as_str().unwrap().to_string();
        let r = send(
            &router,
            "GET",
            &format!("/api/v1/{family}?limit=1&cursor={cursor}"),
            &admin,
            None,
        )
        .await;
        assert_eq!(names(&r), ["beta"], "{family}");
    }
    let r = send(&router, "GET", "/api/v1/sounds", &admin, None).await;
    assert_eq!(names(&r), ["alfa", "base", "beta", "gamma"]);
    let r = send(&router, "GET", "/api/v1/sounds?limit=2", &admin, None).await;
    assert_eq!(names(&r), ["alfa", "base"]);
    assert!(r.body["next_cursor"].is_string());
}

#[tokio::test]
async fn filters() {
    let cfx = config_fixture().await;
    add_extension(&cfx, "100").await;
    add_extension(&cfx, "101").await;
    sound(&cfx, "base").await;
    let router = cfx.router();
    let (_, admin) = cfx.admin().await;

    let mut ivr = ivr_json("Principale");
    ivr["number"] = json!("701");
    send(&router, "POST", "/api/v1/ivrs", &admin, Some(ivr)).await;
    send(
        &router,
        "POST",
        "/api/v1/ivrs",
        &admin,
        Some(ivr_json("notte")),
    )
    .await;
    let r = send(&router, "GET", "/api/v1/ivrs?q=princ", &admin, None).await;
    assert_eq!(names(&r), ["Principale"]);
    let r = send(&router, "GET", "/api/v1/ivrs?q=701", &admin, None).await;
    assert_eq!(names(&r), ["Principale"]);

    let mut group = ring_group_json("vendite");
    group["number"] = json!("702");
    send(&router, "POST", "/api/v1/ring-groups", &admin, Some(group)).await;
    let other = json!({"name": "assistenza", "members": [{"extension": "101"}, {"external": "3331234567"}], "no_answer": hangup()});
    let r = send(&router, "POST", "/api/v1/ring-groups", &admin, Some(other)).await;
    expect(&r, StatusCode::UNPROCESSABLE_ENTITY, "esterno senza classe");
    let other =
        json!({"name": "assistenza", "members": [{"extension": "101"}], "no_answer": hangup()});
    send(&router, "POST", "/api/v1/ring-groups", &admin, Some(other)).await;
    let r = send(
        &router,
        "GET",
        "/api/v1/ring-groups?member=101",
        &admin,
        None,
    )
    .await;
    assert_eq!(names(&r), ["assistenza"]);
    let r = send(&router, "GET", "/api/v1/ring-groups?q=702", &admin, None).await;
    assert_eq!(names(&r), ["vendite"]);
    let r = send(&router, "GET", "/api/v1/ring-groups?q=VEND", &admin, None).await;
    assert_eq!(names(&r), ["vendite"]);

    send(
        &router,
        "POST",
        "/api/v1/page-groups",
        &admin,
        Some(page_group_json("tutti", "790")),
    )
    .await;
    send(
        &router,
        "POST",
        "/api/v1/page-groups",
        &admin,
        Some(json!({"name": "solo", "number": "791", "members": ["101"]})),
    )
    .await;
    let r = send(
        &router,
        "GET",
        "/api/v1/page-groups?member=101",
        &admin,
        None,
    )
    .await;
    assert_eq!(names(&r), ["solo"]);
    let r = send(&router, "GET", "/api/v1/page-groups?q=790", &admin, None).await;
    assert_eq!(names(&r), ["tutti"]);

    send(
        &router,
        "POST",
        "/api/v1/sounds",
        &admin,
        Some(json!({"name": "attesa", "description": "Musica d'ATTESA"})),
    )
    .await;
    let r = send(
        &router,
        "GET",
        "/api/v1/sounds?origin=pending",
        &admin,
        None,
    )
    .await;
    assert_eq!(names(&r), ["attesa"]);
    let r = send(
        &router,
        "GET",
        "/api/v1/sounds?origin=uploaded",
        &admin,
        None,
    )
    .await;
    assert_eq!(names(&r), ["base"]);
    let r = send(&router, "GET", "/api/v1/sounds?q=musica", &admin, None).await;
    assert_eq!(names(&r), ["attesa"]);

    // Valori non validi: 422 sul campo.
    for (uri, field) in [
        ("/api/v1/ring-groups?member=abc", "member"),
        ("/api/v1/page-groups?member=1%2A", "member"),
        ("/api/v1/sounds?origin=registrato", "origin"),
    ] {
        let r = send(&router, "GET", uri, &admin, None).await;
        expect(&r, StatusCode::UNPROCESSABLE_ENTITY, uri);
        assert_eq!(r.code(), "validation", "{uri}");
        assert_eq!(r.field(), Some(field), "{uri}");
    }
}

#[tokio::test]
async fn duplicate_number_409() {
    let cfx = config_fixture().await;
    add_extension(&cfx, "100").await;
    sound(&cfx, "base").await;
    let router = cfx.router();
    let (_, admin) = cfx.admin().await;

    let mut ivr = ivr_json("menu");
    ivr["number"] = json!("100");
    let mut group = ring_group_json("vendite");
    group["number"] = json!("100");
    for (family, body) in [
        ("ivrs", ivr),
        ("ring-groups", group),
        ("page-groups", page_group_json("tutti", "100")),
    ] {
        let r = send(
            &router,
            "POST",
            &format!("/api/v1/{family}"),
            &admin,
            Some(body),
        )
        .await;
        expect(&r, StatusCode::CONFLICT, family);
        assert_eq!(r.code(), "duplicate", "{family}");
        assert_eq!(r.field(), Some("number"), "{family}");
    }
    // Nome già usato.
    let r = send(
        &router,
        "POST",
        "/api/v1/ivrs",
        &admin,
        Some(ivr_json("menu")),
    )
    .await;
    expect(&r, StatusCode::CREATED, "IVR");
    let r = send(
        &router,
        "POST",
        "/api/v1/ivrs",
        &admin,
        Some(ivr_json("menu")),
    )
    .await;
    expect(&r, StatusCode::CONFLICT, "nome");
    assert_eq!(r.field(), Some("name"));
    // Il PATCH verso un numero occupato è 409 come la creazione.
    let r = send(
        &router,
        "PATCH",
        "/api/v1/ivrs/menu",
        &admin,
        Some(json!({"number": "100"})),
    )
    .await;
    expect(&r, StatusCode::CONFLICT, "PATCH");
    assert_eq!(r.field(), Some("number"));
}

#[tokio::test]
async fn missing_destination_422() {
    let cfx = config_fixture().await;
    add_extension(&cfx, "100").await;
    sound(&cfx, "base").await;
    let router = cfx.router();
    let (_, admin) = cfx.admin().await;

    let mut ivr = ivr_json("menu");
    ivr["options"] = json!({"1": {"kind": "ring_group", "number": "inesistente"}});
    let r = send(&router, "POST", "/api/v1/ivrs", &admin, Some(ivr)).await;
    expect(&r, StatusCode::UNPROCESSABLE_ENTITY, "IVR");
    assert_eq!(r.code(), "validation");
    assert_eq!(r.field(), Some("destinations"));

    let mut ivr = ivr_json("menu");
    ivr["no_input"] = json!({"kind": "external", "number": "3331234567"});
    let r = send(&router, "POST", "/api/v1/ivrs", &admin, Some(ivr)).await;
    expect(&r, StatusCode::UNPROCESSABLE_ENTITY, "classe esterna");
    assert_eq!(r.field(), Some("external_class"));

    let group =
        json!({"name": "vendite", "members": [{"extension": "999"}], "no_answer": hangup()});
    let r = send(&router, "POST", "/api/v1/ring-groups", &admin, Some(group)).await;
    expect(&r, StatusCode::UNPROCESSABLE_ENTITY, "ring group");
    assert_eq!(r.field(), Some("members"));

    let page = json!({"name": "tutti", "number": "790", "members": ["999"]});
    let r = send(&router, "POST", "/api/v1/page-groups", &admin, Some(page)).await;
    expect(&r, StatusCode::UNPROCESSABLE_ENTITY, "paging");
    assert_eq!(r.field(), Some("members"));

    // Campo obbligatorio mancante.
    let r = send(
        &router,
        "POST",
        "/api/v1/ivrs",
        &admin,
        Some(json!({"name": "x", "greeting": "base"})),
    )
    .await;
    expect(&r, StatusCode::UNPROCESSABLE_ENTITY, "no_input mancante");
}

#[tokio::test]
async fn delete_204_and_in_use_409() {
    let cfx = config_fixture().await;
    add_extension(&cfx, "100").await;
    sound(&cfx, "base").await;
    let router = cfx.router();
    let (_, admin) = cfx.admin().await;

    send(
        &router,
        "POST",
        "/api/v1/ring-groups",
        &admin,
        Some(ring_group_json("vendite")),
    )
    .await;
    let mut ivr = ivr_json("menu");
    ivr["options"] = json!({"1": {"kind": "ring_group", "number": "vendite"}});
    let r = send(&router, "POST", "/api/v1/ivrs", &admin, Some(ivr)).await;
    expect(&r, StatusCode::CREATED, "IVR");
    let mut outer = ivr_json("primo");
    outer["options"] = json!({"2": {"kind": "ivr", "number": "menu"}});
    let r = send(&router, "POST", "/api/v1/ivrs", &admin, Some(outer)).await;
    expect(&r, StatusCode::CREATED, "IVR esterno");

    let r = send(
        &router,
        "DELETE",
        "/api/v1/ring-groups/vendite",
        &admin,
        None,
    )
    .await;
    expect(&r, StatusCode::CONFLICT, "ring group usato");
    assert_eq!(r.code(), "in_use");
    assert_eq!(r.users(), ["ivr menu"]);
    let r = send(&router, "DELETE", "/api/v1/ivrs/menu", &admin, None).await;
    expect(&r, StatusCode::CONFLICT, "IVR usato");
    assert_eq!(r.users(), ["ivr primo"]);

    for uri in [
        "/api/v1/ivrs/primo",
        "/api/v1/ivrs/menu",
        "/api/v1/ring-groups/vendite",
    ] {
        let r = send(&router, "DELETE", uri, &admin, None).await;
        expect(&r, StatusCode::NO_CONTENT, uri);
        assert_eq!(r.body, Value::Null);
        let r = send(&router, "GET", uri, &admin, None).await;
        expect(&r, StatusCode::NOT_FOUND, uri);
        let r = send(&router, "DELETE", uri, &admin, None).await;
        expect(&r, StatusCode::NOT_FOUND, uri);
    }
    send(
        &router,
        "POST",
        "/api/v1/page-groups",
        &admin,
        Some(page_group_json("tutti", "790")),
    )
    .await;
    let r = send(&router, "DELETE", "/api/v1/page-groups/tutti", &admin, None).await;
    expect(&r, StatusCode::NO_CONTENT, "paging");
    let r = send(&router, "DELETE", "/api/v1/page-groups/tutti", &admin, None).await;
    expect(&r, StatusCode::NOT_FOUND, "paging assente");
}

#[tokio::test]
async fn page_group_has_no_id() {
    let cfx = config_fixture().await;
    add_extension(&cfx, "100").await;
    let router = cfx.router();
    let (_, admin) = cfx.admin().await;
    let r = send(
        &router,
        "POST",
        "/api/v1/page-groups",
        &admin,
        Some(page_group_json("tutti", "790")),
    )
    .await;
    expect(&r, StatusCode::CREATED, "creazione");
    let check = |item: &Value| {
        assert!(item.get("_id").is_none(), "{item}");
        assert_eq!(item["name"], "tutti");
        assert_eq!(item["number"], "790");
        assert_eq!(item["mode"], "one_way");
        assert_eq!(item["auto_answer"], "auto");
        assert_eq!(item["skip_busy"], true);
        assert_eq!(item["max_seconds"], 120);
        assert_eq!(item["allowed_classes"], json!([]));
    };
    check(&r.body);
    let r = send(&router, "GET", "/api/v1/page-groups/tutti", &admin, None).await;
    check(&r.body);
    let r = send(&router, "GET", "/api/v1/page-groups", &admin, None).await;
    check(&r.body["items"][0]);
    let r = send(
        &router,
        "PATCH",
        "/api/v1/page-groups/tutti",
        &admin,
        Some(json!({"skip_busy": true})),
    )
    .await;
    check(&r.body);
}

// --- Comuni ---

#[tokio::test]
async fn patch_absent_keeps_null_clears() {
    let cfx = config_fixture().await;
    add_extension(&cfx, "100").await;
    sound(&cfx, "base").await;
    sound(&cfx, "errore").await;
    let router = cfx.router();
    let (_, admin) = cfx.admin().await;

    // Audio.
    send(
        &router,
        "POST",
        "/api/v1/sounds",
        &admin,
        Some(json!({"name": "saluto", "description": "Saluto", "phone_code": "12"})),
    )
    .await;
    let r = send(
        &router,
        "PATCH",
        "/api/v1/sounds/saluto",
        &admin,
        Some(json!({"description": "Nuovo"})),
    )
    .await;
    expect(&r, StatusCode::OK, "audio");
    assert_eq!(r.body["description"], "Nuovo");
    assert_eq!(r.body["phone_code"], "12");
    let r = send(
        &router,
        "PATCH",
        "/api/v1/sounds/saluto",
        &admin,
        Some(json!({"phone_code": null})),
    )
    .await;
    assert_eq!(r.body["phone_code"], Value::Null);
    assert_eq!(r.body["description"], "Nuovo");

    // IVR.
    let mut ivr = ivr_json("menu");
    ivr["number"] = json!("701");
    ivr["invalid_sound"] = json!("errore");
    send(&router, "POST", "/api/v1/ivrs", &admin, Some(ivr)).await;
    let r = send(
        &router,
        "PATCH",
        "/api/v1/ivrs/menu",
        &admin,
        Some(json!({"timeout_s": 7})),
    )
    .await;
    expect(&r, StatusCode::OK, "IVR");
    assert_eq!(r.body["timeout_s"], 7);
    assert_eq!(r.body["number"], "701");
    assert_eq!(r.body["invalid_sound"], "errore");
    let r = send(
        &router,
        "PATCH",
        "/api/v1/ivrs/menu",
        &admin,
        Some(json!({"number": null, "invalid_sound": null})),
    )
    .await;
    assert_eq!(r.body["number"], Value::Null);
    assert_eq!(r.body["invalid_sound"], Value::Null);
    assert_eq!(r.body["timeout_s"], 7);
    assert_eq!(r.body["greeting"], "base");

    // Ring group.
    let mut group = ring_group_json("vendite");
    group["number"] = json!("702");
    group["cid_prefix"] = json!("VE");
    send(&router, "POST", "/api/v1/ring-groups", &admin, Some(group)).await;
    let r = send(
        &router,
        "PATCH",
        "/api/v1/ring-groups/vendite",
        &admin,
        Some(json!({"strategy": "ordered"})),
    )
    .await;
    expect(&r, StatusCode::OK, "ring group");
    assert_eq!(r.body["strategy"], "ordered");
    assert_eq!(r.body["number"], "702");
    assert_eq!(r.body["cid_prefix"], "VE");
    let r = send(
        &router,
        "PATCH",
        "/api/v1/ring-groups/vendite",
        &admin,
        Some(json!({"number": null})),
    )
    .await;
    assert_eq!(r.body["number"], Value::Null);
    assert_eq!(r.body["cid_prefix"], "VE");
    assert_eq!(r.body["strategy"], "ordered");
    assert_eq!(r.body["members"], json!([{"extension": "100"}]));

    // Paging: il numero è obbligatorio, `null` non lo toglie.
    send(
        &router,
        "POST",
        "/api/v1/page-groups",
        &admin,
        Some(page_group_json("tutti", "790")),
    )
    .await;
    let r = send(
        &router,
        "PATCH",
        "/api/v1/page-groups/tutti",
        &admin,
        Some(json!({"max_seconds": 60})),
    )
    .await;
    expect(&r, StatusCode::OK, "paging");
    assert_eq!(r.body["max_seconds"], 60);
    assert_eq!(r.body["number"], "790");
    assert_eq!(r.body["members"], json!(["100"]));
    let r = send(
        &router,
        "PATCH",
        "/api/v1/page-groups/tutti",
        &admin,
        Some(json!({"number": null})),
    )
    .await;
    expect(&r, StatusCode::UNPROCESSABLE_ENTITY, "numero del paging");
    assert_eq!(r.field(), Some("number"));
    let r = send(&router, "GET", "/api/v1/page-groups/tutti", &admin, None).await;
    assert_eq!(r.body["number"], "790");
}

#[tokio::test]
async fn patch_validates_before_writing() {
    let cfx = config_fixture().await;
    add_extension(&cfx, "100").await;
    sound(&cfx, "base").await;
    sound(&cfx, "altro").await;
    let router = cfx.router();
    let (_, admin) = cfx.admin().await;
    let r = send(
        &router,
        "POST",
        "/api/v1/ivrs",
        &admin,
        Some(ivr_json("menu")),
    )
    .await;
    expect(&r, StatusCode::CREATED, "IVR");
    let before = send(&router, "GET", "/api/v1/ivrs/menu", &admin, None)
        .await
        .body;

    let counter = ReloadCounter::start(cfx.state()).await;
    let r = send(
        &router,
        "PATCH",
        "/api/v1/ivrs/menu",
        &admin,
        Some(json!({
            "greeting": "altro",
            "options": {"1": {"kind": "ring_group", "number": "inesistente"}},
        })),
    )
    .await;
    expect(
        &r,
        StatusCode::UNPROCESSABLE_ENTITY,
        "tasto senza destinazione",
    );
    assert_eq!(r.field(), Some("destinations"));
    // Ring group verso un interno inesistente, paging verso una classe
    // inesistente: stessa regola.
    send(
        &router,
        "POST",
        "/api/v1/ring-groups",
        &admin,
        Some(ring_group_json("vendite")),
    )
    .await;
    send(
        &router,
        "POST",
        "/api/v1/page-groups",
        &admin,
        Some(page_group_json("tutti", "790")),
    )
    .await;
    drop(counter);
    let counter = ReloadCounter::start(cfx.state()).await;
    let r = send(
        &router,
        "PATCH",
        "/api/v1/ring-groups/vendite",
        &admin,
        Some(json!({"ring_s": 40, "members": [{"extension": "999"}]})),
    )
    .await;
    expect(&r, StatusCode::UNPROCESSABLE_ENTITY, "membro inesistente");
    let r = send(
        &router,
        "PATCH",
        "/api/v1/page-groups/tutti",
        &admin,
        Some(json!({"max_seconds": 30, "allowed_classes": ["nessuna"]})),
    )
    .await;
    expect(&r, StatusCode::UNPROCESSABLE_ENTITY, "classe inesistente");
    let r = send(
        &router,
        "PATCH",
        "/api/v1/sounds/base",
        &admin,
        Some(json!({"description": "Nuova", "phone_code": "abc"})),
    )
    .await;
    expect(&r, StatusCode::UNPROCESSABLE_ENTITY, "codice non valido");
    assert_eq!(counter.settled().await, 0);

    let after = send(&router, "GET", "/api/v1/ivrs/menu", &admin, None)
        .await
        .body;
    assert_eq!(after, before);
    assert_eq!(after["greeting"], "base");
    let r = send(&router, "GET", "/api/v1/ring-groups/vendite", &admin, None).await;
    assert_eq!(r.body["ring_s"], 20);
    let r = send(&router, "GET", "/api/v1/page-groups/tutti", &admin, None).await;
    assert_eq!(r.body["max_seconds"], 120);
    let r = send(&router, "GET", "/api/v1/sounds/base", &admin, None).await;
    assert_eq!(r.body["description"], Value::Null);
    // Nessuna voce d'audit per una modifica rifiutata.
    assert!(cfx.audit("ivr.update").await.is_empty());
}

#[tokio::test]
async fn patch_one_reload() {
    let cfx = config_fixture().await;
    add_extension(&cfx, "100").await;
    sound(&cfx, "base").await;
    let (state, acme) = (cfx.state(), cfx.acme());
    let router = cfx.router();
    let (_, admin) = cfx.admin().await;
    send(
        &router,
        "POST",
        "/api/v1/ivrs",
        &admin,
        Some(ivr_json("menu")),
    )
    .await;
    send(
        &router,
        "POST",
        "/api/v1/ring-groups",
        &admin,
        Some(ring_group_json("vendite")),
    )
    .await;
    send(
        &router,
        "POST",
        "/api/v1/page-groups",
        &admin,
        Some(page_group_json("tutti", "790")),
    )
    .await;

    let counter = ReloadCounter::start(state).await;
    crate::config_v1::expect_regeneration(state);
    let info = sounds::patch(
        state,
        acme,
        "base",
        SoundPatch {
            description: Some(Some("Base".to_string())),
            phone_code: Some(Some("15".to_string())),
        },
    )
    .await
    .unwrap();
    assert_eq!(counter.settled().await, 1);
    assert_eq!(info.description.as_deref(), Some("Base"));
    assert_eq!(info.phone_code.as_deref(), Some("15"));
    drop(counter);

    let counter = ReloadCounter::start(state).await;
    let info = ivrs::patch(
        state,
        acme,
        "menu",
        IvrPatch {
            number: Some(Some("701".to_string())),
            timeout_s: Some(9),
            direct_dial: Some(true),
            ..IvrPatch::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(counter.settled().await, 1);
    assert_eq!(info.number.as_deref(), Some("701"));
    assert_eq!(info.timeout_s, 9);
    assert!(info.direct_dial);
    drop(counter);

    let counter = ReloadCounter::start(state).await;
    let info = ring_groups::patch(
        state,
        acme,
        "vendite",
        RingGroupPatch {
            ring_s: Some(25),
            cid_prefix: Some(Some("VE".to_string())),
            ..RingGroupPatch::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(counter.settled().await, 1);
    assert_eq!(info.ring_s, 25);
    assert_eq!(info.cid_prefix.as_deref(), Some("VE"));
    drop(counter);

    let counter = ReloadCounter::start(state).await;
    let group = paging::patch(
        state,
        acme,
        "tutti",
        PageGroupPatch {
            number: Some("791".to_string()),
            max_seconds: Some(45),
            ..PageGroupPatch::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(counter.settled().await, 1);
    assert_eq!(group.number, "791");
    assert_eq!(group.max_seconds, 45);
    drop(counter);

    // Dalla v1: una sola notifica anche con più campi.
    let counter = ReloadCounter::start(state).await;
    let r = send(
        &router,
        "PATCH",
        "/api/v1/ivrs/menu",
        &admin,
        Some(json!({"timeout_s": 4, "invalid_attempts": 2, "number": null})),
    )
    .await;
    expect(&r, StatusCode::OK, "PATCH");
    assert_eq!(counter.settled().await, 1);
}

#[tokio::test]
async fn unknown_field_and_empty_patch_422() {
    let cfx = config_fixture().await;
    add_extension(&cfx, "100").await;
    sound(&cfx, "base").await;
    let router = cfx.router();
    let (_, admin) = cfx.admin().await;
    send(
        &router,
        "POST",
        "/api/v1/ivrs",
        &admin,
        Some(ivr_json("menu")),
    )
    .await;
    send(
        &router,
        "POST",
        "/api/v1/ring-groups",
        &admin,
        Some(ring_group_json("vendite")),
    )
    .await;
    send(
        &router,
        "POST",
        "/api/v1/page-groups",
        &admin,
        Some(page_group_json("tutti", "790")),
    )
    .await;

    let mut ivr = ivr_json("altro");
    ivr["sconosciuto"] = json!(1);
    let mut group = ring_group_json("altro");
    group["_id"] = json!("x");
    let mut page = page_group_json("altro", "795");
    page["extra"] = json!(true);
    let creations = [
        ("/api/v1/sounds", json!({"name": "x", "file": "abc"})),
        ("/api/v1/ivrs", ivr),
        ("/api/v1/ring-groups", group),
        ("/api/v1/page-groups", page),
    ];
    for (uri, body) in creations {
        let r = send(&router, "POST", uri, &admin, Some(body)).await;
        expect(&r, StatusCode::UNPROCESSABLE_ENTITY, uri);
        assert_eq!(r.code(), "validation", "{uri}");
    }
    for uri in [
        "/api/v1/sounds/base",
        "/api/v1/ivrs/menu",
        "/api/v1/ring-groups/vendite",
        "/api/v1/page-groups/tutti",
    ] {
        let r = send(&router, "PATCH", uri, &admin, Some(json!({}))).await;
        expect(&r, StatusCode::UNPROCESSABLE_ENTITY, uri);
        assert_eq!(r.code(), "validation", "{uri}");
        let r = send(
            &router,
            "PATCH",
            uri,
            &admin,
            Some(json!({"name": "nuovo"})),
        )
        .await;
        expect(&r, StatusCode::UNPROCESSABLE_ENTITY, uri);
        let r = send(&router, "PATCH", uri, &admin, Some(json!({"pippo": 1}))).await;
        expect(&r, StatusCode::UNPROCESSABLE_ENTITY, uri);
    }
    // Un PATCH valido su una risorsa assente è 404.
    for (uri, body) in [
        ("/api/v1/sounds/assente", json!({"description": "x"})),
        ("/api/v1/ivrs/assente", json!({"timeout_s": 3})),
        ("/api/v1/ring-groups/assente", json!({"ring_s": 30})),
        ("/api/v1/page-groups/assente", json!({"max_seconds": 30})),
    ] {
        let r = send(&router, "PATCH", uri, &admin, Some(body)).await;
        expect(&r, StatusCode::NOT_FOUND, uri);
        assert_eq!(r.code(), "not_found", "{uri}");
    }
    // JSON rotto.
    let r = send_raw(
        &router,
        "POST",
        "/api/v1/ivrs",
        &admin,
        &[],
        Some("{rotto".to_string()),
    )
    .await;
    assert!(r.status.is_client_error());
}

#[tokio::test]
async fn other_tenant_not_found() {
    let cfx = config_fixture().await;
    let beta = &cfx.beta;
    create_sound(&beta.db, "base", None, SoundOrigin::Uploaded, 1000, None)
        .await
        .unwrap();
    yggdrasil_telephony::extension::create_extension(&beta.db, "100", "100", "beta")
        .await
        .unwrap();
    let ivr: ivrs::IvrInput = serde_json::from_value(ivr_json("menu")).unwrap();
    ivrs::create(cfx.state(), beta, "menu", ivr).await.unwrap();
    let group: ring_groups::RingGroupInput =
        serde_json::from_value(ring_group_json("vendite")).unwrap();
    ring_groups::create(cfx.state(), beta, "vendite", group)
        .await
        .unwrap();
    let page: paging::PageGroupInput =
        serde_json::from_value(page_group_json("tutti", "790")).unwrap();
    paging::create(cfx.state(), beta, "tutti", page)
        .await
        .unwrap();

    let router = cfx.router();
    let (_, admin) = cfx.admin().await;
    for uri in [
        "/api/v1/sounds/base",
        "/api/v1/sounds/base/file",
        "/api/v1/ivrs/menu",
        "/api/v1/ring-groups/vendite",
        "/api/v1/page-groups/tutti",
    ] {
        let r = send(&router, "GET", uri, &admin, None).await;
        expect(&r, StatusCode::NOT_FOUND, uri);
        assert_eq!(r.code(), "not_found", "{uri}");
    }
    for uri in [
        "/api/v1/sounds/base",
        "/api/v1/ivrs/menu",
        "/api/v1/ring-groups/vendite",
        "/api/v1/page-groups/tutti",
    ] {
        let r = send(&router, "DELETE", uri, &admin, None).await;
        expect(&r, StatusCode::NOT_FOUND, uri);
    }
    let r = send(
        &router,
        "PATCH",
        "/api/v1/ivrs/menu",
        &admin,
        Some(json!({"timeout_s": 9})),
    )
    .await;
    expect(&r, StatusCode::NOT_FOUND, "PATCH IVR");
    let r = put_wav(&router, &admin, "base").await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    for family in ["sounds", "ivrs", "ring-groups", "page-groups"] {
        let r = send(&router, "GET", &format!("/api/v1/{family}"), &admin, None).await;
        assert!(names(&r).is_empty(), "{family}");
    }
    // In beta tutto è rimasto.
    assert!(
        ivrs::get(cfx.state(), beta, "menu")
            .await
            .unwrap()
            .timeout_s
            != 9
    );
    ring_groups::get(cfx.state(), beta, "vendite")
        .await
        .unwrap();
    paging::get(cfx.state(), beta, "tutti").await.unwrap();
    sounds::get(cfx.state(), beta, "base").await.unwrap();
}

#[tokio::test]
async fn audit_entries_with_actor() {
    let cfx = config_fixture().await;
    add_extension(&cfx, "100").await;
    sound(&cfx, "base").await;
    let router = cfx.router();
    let (admin_id, admin) = cfx.admin().await;
    let app = writer(&cfx, "scrittore").await;

    send(
        &router,
        "POST",
        "/api/v1/sounds",
        &admin,
        Some(json!({"name": "saluto"})),
    )
    .await;
    let r = put_wav(&router, &admin, "saluto").await;
    assert_eq!(r.status, StatusCode::OK);
    send(
        &router,
        "POST",
        "/api/v1/ivrs",
        &admin,
        Some(ivr_json("menu")),
    )
    .await;
    let r = send(
        &router,
        "PATCH",
        "/api/v1/ivrs/menu",
        &app.auth,
        Some(json!({"timeout_s": 8})),
    )
    .await;
    expect(&r, StatusCode::OK, "PATCH");
    send(
        &router,
        "POST",
        "/api/v1/ring-groups",
        &app.auth,
        Some(ring_group_json("vendite")),
    )
    .await;
    let r = send(
        &router,
        "DELETE",
        "/api/v1/ring-groups/vendite",
        &admin,
        None,
    )
    .await;
    expect(&r, StatusCode::NO_CONTENT, "DELETE");
    let r = send(
        &router,
        "POST",
        "/api/v1/page-groups",
        &app.auth,
        Some(page_group_json("tutti", "790")),
    )
    .await;
    expect(&r, StatusCode::CREATED, "paging");

    for (action, actor, subject) in [
        ("sound.create", admin_id.as_str(), "saluto"),
        ("sound.upload", admin_id.as_str(), "saluto"),
        ("ivr.update", app.actor.as_str(), "menu"),
        ("ring_group.create", app.actor.as_str(), "vendite"),
        ("ring_group.delete", admin_id.as_str(), "vendite"),
        ("page_group.create", app.actor.as_str(), "tutti"),
    ] {
        let entries = cfx.audit(action).await;
        assert_eq!(entries.len(), 1, "{action}");
        assert_eq!(entries[0].user, actor, "{action}");
        assert_eq!(entries[0].subject, subject, "{action}");
    }
    // Una scrittura rifiutata non lascia voci.
    let r = send(
        &router,
        "POST",
        "/api/v1/ivrs",
        &admin,
        Some(ivr_json("menu")),
    )
    .await;
    expect(&r, StatusCode::CONFLICT, "doppione");
    assert_eq!(cfx.audit("ivr.create").await.len(), 1);
    // La lettura del file non è nell'audit.
    let before = cfx.audit_all().await.len();
    let r = send_bytes(
        &router,
        "GET",
        "/api/v1/sounds/saluto/file",
        &admin,
        &[],
        vec![],
    )
    .await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(cfx.audit_all().await.len(), before);
}

#[tokio::test]
async fn openapi_lists_routes_and_schemas() {
    let document = serde_json::to_value(yggdrasil_server::api_v1::openapi()).unwrap();
    for (method, uri, _, _) in MATRIX {
        let path = uri
            .replace("/sounds/base", "/sounds/{name}")
            .replace("/ivrs/menu", "/ivrs/{name}")
            .replace("/ring-groups/vendite", "/ring-groups/{name}")
            .replace("/page-groups/tutti", "/page-groups/{name}");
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
    // Il file: corpo grezzo, risposta audio/wav, 413.
    let upload = &document["paths"]["/api/v1/sounds/{name}/file"]["put"];
    assert!(upload["requestBody"]["content"]["audio/wav"].is_object());
    assert!(upload["responses"]["413"].is_object());
    let file = &document["paths"]["/api/v1/sounds/{name}/file"]["get"];
    assert!(file["responses"]["200"]["content"]["audio/wav"].is_object());

    let schemas = &document["components"]["schemas"];
    for name in [
        "SoundView",
        "IvrView",
        "RingGroupView",
        "PageGroupView",
        "NewSoundBody",
        "SoundPatchBody",
        "NewIvrBody",
        "IvrPatchBody",
        "NewRingGroupBody",
        "RingGroupPatchBody",
        "NewPageGroupBody",
        "PageGroupPatchBody",
        "SoundOrigin",
        "RingMember",
        "RingStrategy",
        "PageMode",
        "AutoAnswer",
        "Destination",
    ] {
        assert!(schemas[name].is_object(), "schema {name} assente");
    }
    for name in ["SoundView", "IvrView", "RingGroupView", "PageGroupView"] {
        let properties = &schemas[name]["properties"];
        assert!(properties["name"].is_object(), "{name}");
        assert!(properties.get("_id").is_none(), "{name}");
        assert!(properties.get("created_at").is_none(), "{name}");
    }
    assert!(schemas["SoundView"]["properties"]["updated_at"].is_object());
    assert!(
        schemas["SoundView"]["properties"]
            .get("updated_at_ms")
            .is_none()
    );
    // Gli schemi d'archivio e del servizio non entrano nel documento.
    for name in [
        "Sound",
        "Ivr",
        "RingGroup",
        "PageGroup",
        "SoundInfo",
        "IvrInfo",
        "RingGroupInfo",
    ] {
        assert!(schemas.get(name).is_none(), "schema {name} presente");
    }
}
