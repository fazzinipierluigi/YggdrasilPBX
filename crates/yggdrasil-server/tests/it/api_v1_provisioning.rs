//! Impostazioni, token, directory, sconosciuti, file personalizzati e firmware del tenant nella v1 (pezzo 8a, Task 3).
//!
//! Fixture comune: `crate::config_v1`. I telefoni, i telefoni sconosciuti e le voci della libreria
//! dei firmware si preparano col dominio (mai con le rotte di un altro task). Il rendering dei file
//! personalizzati passa dal binario vero (`CARGO_BIN_EXE_yggdrasil`).

use crate::config_v1::{
    App, Auth, ConfigFx, ReloadCounter, Reply, capture_logs, config_fixture, send, send_raw,
};

use axum::Router;
use axum::http::StatusCode;
use mongodb::bson::DateTime;
use serde_json::{Value, json};
use sha2::Digest;
use std::collections::BTreeSet;
use std::path::PathBuf;
use yggdrasil_acl::{Level, Module};
use yggdrasil_server::provisioning::rebuild_index;
use yggdrasil_telephony::provisioning::firmware_store::{
    insert_firmware, list_firmware, set_default,
};
use yggdrasil_telephony::provisioning::{
    FetchScheme, FirmwareEntry, LastFetch, Mac, PhoneInput, PlatformProvisioning, Transport,
    Vendor, create_phone, find_model, note_unknown, peek_settings, record_fetch, save_platform,
};

const MAC: &str = "80:5e:c0:aa:16:01";
const FILE: &str = "/api/v1/phone-files/yealink/T54W";

/// Testo che una libreria o un servizio interno potrebbe far uscire: nelle risposte non ci deve mai
/// essere.
const MARKER: &str = "segreto-del-file-9f3a";

/// `acme` e `beta`, il rendering dei file dal binario vero, la piattaforma configurata.
async fn fixture() -> ConfigFx {
    let mut cfx = config_fixture().await;
    cfx.fx.state.provisioning.render_binary = Some(PathBuf::from(env!("CARGO_BIN_EXE_yggdrasil")));
    let platform = PlatformProvisioning {
        public_url: Some("https://pbx.example.it".to_string()),
        sip_host: Some("sip.example.it".to_string()),
        allow_plain_http: false,
    };
    save_platform(&cfx.state().mongo.control(), &platform)
        .await
        .unwrap();
    rebuild_index(cfx.state()).await.unwrap();
    cfx
}

fn expect(reply: &Reply, status: StatusCode, what: &str) {
    assert_eq!(reply.status, status, "{what}: {}", reply.body);
}

fn no_store(reply: &Reply, what: &str) {
    assert_eq!(
        reply
            .headers
            .get("cache-control")
            .map(|v| v.to_str().unwrap()),
        Some("no-store"),
        "{what}"
    );
}

/// Applicazione con `Phones` al livello `level`.
async fn app(cfx: &ConfigFx, name: &str, level: Level) -> App {
    cfx.app(name, &[(Module::Phones, level)]).await
}

async fn token(cfx: &ConfigFx) -> String {
    peek_settings(&cfx.acme().db).await.unwrap().unwrap().token
}

async fn add_phone(cfx: &ConfigFx, mac: &str, model: &str) {
    create_phone(
        &cfx.acme().db,
        &PhoneInput {
            mac: mac.to_string(),
            vendor: Vendor::Yealink,
            model: model.to_string(),
            extension: None,
            transport: Transport::Udp,
            label: None,
            extra_lines: None,
            expansion_modules: None,
            overrides: None,
        },
    )
    .await
    .unwrap();
}

/// Voce della libreria (senza file sul disco), con il predefinito di piattaforma se `default`.
async fn library_entry(
    cfx: &ConfigFx,
    vendor: Vendor,
    models: &[&str],
    version: &str,
    default: bool,
) {
    let sha256: String = sha2::Sha256::digest(format!("{vendor:?}{models:?}{version}"))
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let entry = FirmwareEntry {
        short_id: sha256[..16].to_string(),
        sha256,
        vendor,
        models: models.iter().map(|m| m.to_string()).collect(),
        version: version.to_string(),
        file_name: format!("{}.rom", models[0]),
        size: 1024,
        uploaded_at: DateTime::now(),
        uploaded_by: "root".to_string(),
        note: None,
    };
    let control = cfx.state().mongo.control();
    insert_firmware(&control, &entry).await.unwrap();
    if default {
        let library = list_firmware(&control).await.unwrap();
        for model in models {
            set_default(
                &control,
                find_model(vendor, model).unwrap(),
                Some(version),
                &library,
            )
            .await
            .unwrap();
        }
    }
}

async fn unknown(cfx: &ConfigFx, db_of_beta: bool, mac: &str, file: &str, agent: &str, at: i64) {
    let db = if db_of_beta {
        &cfx.beta.db
    } else {
        &cfx.acme().db
    };
    note_unknown(
        db,
        &Mac::parse(mac).unwrap(),
        "192.0.2.9",
        file,
        agent,
        DateTime::from_millis(at),
    )
    .await
    .unwrap();
}

fn keys(value: &Value) -> BTreeSet<String> {
    value.as_object().unwrap().keys().cloned().collect()
}

// --- Permessi ---

/// Metodo, percorso e livello minimo delle 14 rotte.
const MATRIX: [(&str, &str, Level); 14] = [
    ("GET", "/api/v1/provisioning", Level::Lettura),
    ("PATCH", "/api/v1/provisioning", Level::Scrittura),
    ("POST", "/api/v1/provisioning/token", Level::Scrittura),
    ("GET", "/api/v1/provisioning/directory", Level::Lettura),
    ("PATCH", "/api/v1/provisioning/directory", Level::Scrittura),
    ("GET", "/api/v1/provisioning/unknown", Level::Lettura),
    (
        "DELETE",
        "/api/v1/provisioning/unknown/805ec0aa1699",
        Level::Scrittura,
    ),
    ("GET", "/api/v1/phone-files", Level::Lettura),
    ("GET", "/api/v1/phone-files/yealink/T54W", Level::Scrittura),
    ("PUT", "/api/v1/phone-files/yealink/T54W", Level::Scrittura),
    (
        "DELETE",
        "/api/v1/phone-files/yealink/T54W",
        Level::Scrittura,
    ),
    (
        "POST",
        "/api/v1/phone-files/yealink/T54W/preview",
        Level::Scrittura,
    ),
    ("GET", "/api/v1/firmware", Level::Lettura),
    ("PUT", "/api/v1/firmware/yealink/T54W", Level::Scrittura),
];

#[tokio::test]
async fn permissions_matrix() {
    let cfx = fixture().await;
    let router = cfx.router();
    let reader = app(&cfx, "lettore", Level::Lettura).await;
    let writer = app(&cfx, "scrittore", Level::Scrittura).await;
    let stranger = cfx
        .app("estraneo", &[(Module::Trunks, Level::Scrittura)])
        .await;
    assert_eq!(MATRIX.len(), 14);
    for (method, uri, level) in MATRIX {
        let what = format!("{method} {uri}");
        let reply = send(&router, method, uri, &Auth::None, None).await;
        assert_eq!(reply.status, StatusCode::UNAUTHORIZED, "{what}");
        let reply = send(&router, method, uri, &stranger.auth, None).await;
        assert_eq!(reply.status, StatusCode::FORBIDDEN, "{what}");
        assert_eq!(reply.code(), "forbidden", "{what}");
        let reply = send(&router, method, uri, &reader.auth, None).await;
        if level == Level::Lettura {
            assert!(
                reply.status != StatusCode::FORBIDDEN && reply.status != StatusCode::UNAUTHORIZED,
                "{what} con Lettura: {}",
                reply.body
            );
        } else {
            assert_eq!(reply.status, StatusCode::FORBIDDEN, "{what} con Lettura");
            assert_eq!(reply.code(), "forbidden", "{what}");
        }
        let reply = send(&router, method, uri, &writer.auth, None).await;
        assert!(
            reply.status != StatusCode::FORBIDDEN && reply.status != StatusCode::UNAUTHORIZED,
            "{what} con Scrittura: {}",
            reply.body
        );
    }
}

// --- Impostazioni e token ---

#[tokio::test]
async fn token_only_with_write() {
    let cfx = fixture().await;
    let router = cfx.router();
    let (_, admin) = cfx.admin().await;
    let reader = app(&cfx, "lettore", Level::Lettura).await;
    let writer = send(&router, "GET", "/api/v1/provisioning", &admin, None).await;
    expect(&writer, StatusCode::OK, "scrittura");
    no_store(&writer, "scrittura");
    let token = token(&cfx).await;
    assert_eq!(writer.body["url_masked"], false);
    assert!(writer.body["url"].as_str().unwrap().contains(&token));
    let read = send(&router, "GET", "/api/v1/provisioning", &reader.auth, None).await;
    expect(&read, StatusCode::OK, "lettura");
    no_store(&read, "lettura");
    assert_eq!(read.body["url_masked"], true);
    assert!(read.body["url"].is_string());
    assert!(!read.body.to_string().contains(&token), "{}", read.body);
    let expected = [
        "url",
        "url_masked",
        "tftp_url",
        "dhcp",
        "enabled",
        "previous_until",
        "sip_host",
        "resync_min",
        "language",
        "networks",
        "timezone",
        "time_format",
        "ringtone",
    ];
    assert_eq!(
        keys(&writer.body),
        expected.iter().map(|k| k.to_string()).collect()
    );
}

#[tokio::test]
async fn settings_patch_absent_keeps_null_clears() {
    let cfx = fixture().await;
    let router = cfx.router();
    let (_, admin) = cfx.admin().await;
    let first = send(
        &router,
        "PATCH",
        "/api/v1/provisioning",
        &admin,
        Some(json!({
            "sip_host": "sip.tenant.it", "resync_min": 60, "language": "en",
            "networks": ["10.0.0.0/8"], "timezone": "Europe/Rome",
        })),
    )
    .await;
    expect(&first, StatusCode::OK, "primo");
    no_store(&first, "primo");
    assert!(
        first.body["url"]
            .as_str()
            .unwrap()
            .contains(&token(&cfx).await)
    );
    assert_eq!(first.body["sip_host"], "sip.tenant.it");
    assert_eq!(first.body["timezone"], "Europe/Rome");
    // Tre campi in un corpo: una sola voce d'audit.
    assert_eq!(cfx.audit("provisioning.settings").await.len(), 1);

    let second = send(
        &router,
        "PATCH",
        "/api/v1/provisioning",
        &admin,
        Some(json!({"time_format": "h12", "ringtone": "ring3"})),
    )
    .await;
    expect(&second, StatusCode::OK, "secondo");
    assert_eq!(second.body["time_format"], "h12");
    assert_eq!(second.body["ringtone"], "ring3");
    assert_eq!(second.body["resync_min"], 60);
    assert_eq!(second.body["networks"], json!(["10.0.0.0/8"]));
    assert_eq!(second.body["language"], "en");
    // `null` toglie il formato dell'ora (il file non lo scrive), con una sola voce d'audit.
    let before = cfx.audit("provisioning.settings").await.len();
    let kept = send(
        &router,
        "PATCH",
        "/api/v1/provisioning",
        &admin,
        Some(json!({"time_format": null, "resync_min": 90})),
    )
    .await;
    expect(&kept, StatusCode::OK, "time_format null");
    assert_eq!(kept.body["time_format"], Value::Null);
    assert_eq!(kept.body["resync_min"], 90);
    assert_eq!(cfx.audit("provisioning.settings").await.len(), before + 1);
    let read = send(&router, "GET", "/api/v1/provisioning", &admin, None).await;
    assert_eq!(read.body["time_format"], Value::Null);
    let only = send(
        &router,
        "PATCH",
        "/api/v1/provisioning",
        &admin,
        Some(json!({"time_format": null})),
    )
    .await;
    expect(&only, StatusCode::OK, "solo time_format");
    assert_eq!(cfx.audit("provisioning.settings").await.len(), before + 2);

    let cleared = send(
        &router,
        "PATCH",
        "/api/v1/provisioning",
        &admin,
        Some(json!({"sip_host": null, "timezone": null})),
    )
    .await;
    expect(&cleared, StatusCode::OK, "null");
    assert_eq!(cleared.body["sip_host"], Value::Null);
    assert_eq!(cleared.body["timezone"], Value::Null);
    assert_eq!(cleared.body["resync_min"], 90);
    assert_eq!(cleared.body["networks"], json!(["10.0.0.0/8"]));
    // Senza host del tenant l'URL del TFTP e il resto usano quello della piattaforma.
    let read = send(&router, "GET", "/api/v1/provisioning", &admin, None).await;
    assert_eq!(read.body["sip_host"], Value::Null);
}

#[tokio::test]
async fn settings_patch_validates_before_writing() {
    let cfx = fixture().await;
    let router = cfx.router();
    let (_, admin) = cfx.admin().await;
    let before = send(&router, "GET", "/api/v1/provisioning", &admin, None).await;
    let reply = send(
        &router,
        "PATCH",
        "/api/v1/provisioning",
        &admin,
        Some(json!({"language": "en", "resync_min": 5})),
    )
    .await;
    expect(&reply, StatusCode::UNPROCESSABLE_ENTITY, "fuori limiti");
    assert_eq!(reply.code(), "validation");
    assert_eq!(reply.field(), Some("resync_min"));
    let after = send(&router, "GET", "/api/v1/provisioning", &admin, None).await;
    assert_eq!(after.body, before.body);
    assert_eq!(after.body["language"], "it");
    assert!(cfx.audit("provisioning.settings").await.is_empty());
}

#[tokio::test]
async fn rotate_grace_and_immediate() {
    let cfx = fixture().await;
    let router = cfx.router();
    let (_, admin) = cfx.admin().await;
    let start = send(&router, "GET", "/api/v1/provisioning", &admin, None).await;
    let old = token(&cfx).await;
    assert_eq!(start.body["previous_until"], Value::Null);
    let graceful = send(&router, "POST", "/api/v1/provisioning/token", &admin, None).await;
    expect(&graceful, StatusCode::OK, "senza corpo");
    no_store(&graceful, "rotazione");
    assert!(graceful.body["previous_until"].is_string());
    assert_ne!(token(&cfx).await, old);
    assert!(
        graceful.body["url"]
            .as_str()
            .unwrap()
            .contains(&token(&cfx).await)
    );
    let immediate = send(
        &router,
        "POST",
        "/api/v1/provisioning/token",
        &admin,
        Some(json!({"immediate": true})),
    )
    .await;
    expect(&immediate, StatusCode::OK, "immediata");
    assert_eq!(immediate.body["previous_until"], Value::Null);
    let explicit = send(
        &router,
        "POST",
        "/api/v1/provisioning/token",
        &admin,
        Some(json!({"immediate": false})),
    )
    .await;
    assert!(explicit.body["previous_until"].is_string());
    for body in [
        Some(json!({"immediate": "sì"})),
        Some(json!({"x": 1})),
        None,
    ] {
        let raw = match &body {
            Some(body) => Some(body.to_string()),
            None => Some("{non json".to_string()),
        };
        let reply = send_raw(
            &router,
            "POST",
            "/api/v1/provisioning/token",
            &admin,
            &[],
            raw,
        )
        .await;
        expect(&reply, StatusCode::UNPROCESSABLE_ENTITY, "corpo sbagliato");
        assert_eq!(reply.code(), "validation");
        assert_eq!(reply.field(), Some("immediate"));
        let message = reply.body["error"]["message"].as_str().unwrap();
        assert!(message.starts_with("Il corpo non è valido"), "{message}");
        assert!(
            !message.contains("expected") && !message.contains("line 1"),
            "{message}"
        );
    }
    assert_eq!(cfx.audit("provisioning.token.rotate").await.len(), 3);
}

// --- Directory ---

#[tokio::test]
async fn directory_masks_for_reader() {
    let cfx = fixture().await;
    let router = cfx.router();
    let (_, admin) = cfx.admin().await;
    let reader = app(&cfx, "lettore", Level::Lettura).await;
    send(&router, "GET", "/api/v1/provisioning", &admin, None).await;
    let token = token(&cfx).await;
    let enabled = send(
        &router,
        "PATCH",
        "/api/v1/provisioning/directory",
        &admin,
        Some(json!({"enabled": true})),
    )
    .await;
    expect(&enabled, StatusCode::OK, "attiva");
    let full = send(
        &router,
        "GET",
        "/api/v1/provisioning/directory",
        &admin,
        None,
    )
    .await;
    expect(&full, StatusCode::OK, "scrittura");
    no_store(&full, "scrittura");
    assert_eq!(full.body["url_masked"], false);
    assert!(
        full.body["json_url_example"]
            .as_str()
            .unwrap()
            .contains(&token)
    );
    let masked = send(
        &router,
        "GET",
        "/api/v1/provisioning/directory",
        &reader.auth,
        None,
    )
    .await;
    expect(&masked, StatusCode::OK, "lettura");
    no_store(&masked, "lettura");
    assert_eq!(masked.body["url_masked"], true);
    assert!(
        masked.body["json_url_example"]
            .as_str()
            .unwrap()
            .contains("<token>")
    );
    assert!(!masked.body.to_string().contains(&token), "{}", masked.body);
}

#[tokio::test]
async fn directory_patch_absent_keeps() {
    let cfx = fixture().await;
    let router = cfx.router();
    let (_, admin) = cfx.admin().await;
    let set = send(
        &router,
        "PATCH",
        "/api/v1/provisioning/directory",
        &admin,
        Some(json!({"max_entries": 300, "refresh_min": 45, "outside_prefix": "0"})),
    )
    .await;
    expect(&set, StatusCode::OK, "valori");
    let reply = send(
        &router,
        "PATCH",
        "/api/v1/provisioning/directory",
        &admin,
        Some(json!({"enabled": true, "personal": false})),
    )
    .await;
    expect(&reply, StatusCode::OK, "parziale");
    no_store(&reply, "parziale");
    assert_eq!(reply.body["enabled"], true);
    assert_eq!(reply.body["personal"], false);
    assert_eq!(reply.body["max_entries"], 300);
    assert_eq!(reply.body["refresh_min"], 45);
    assert_eq!(reply.body["outside_prefix"], "0");
    assert_eq!(cfx.audit("provisioning.directory.set").await.len(), 2);
}

#[tokio::test]
async fn directory_patch_422_field() {
    let cfx = fixture().await;
    let router = cfx.router();
    let (_, admin) = cfx.admin().await;
    let before = send(
        &router,
        "GET",
        "/api/v1/provisioning/directory",
        &admin,
        None,
    )
    .await;
    let reply = send(
        &router,
        "PATCH",
        "/api/v1/provisioning/directory",
        &admin,
        Some(json!({"max_entries": 0, "personal": false})),
    )
    .await;
    expect(&reply, StatusCode::UNPROCESSABLE_ENTITY, "max_entries");
    assert_eq!(reply.code(), "validation");
    assert_eq!(reply.field(), Some("max_entries"));
    let reply = send(
        &router,
        "PATCH",
        "/api/v1/provisioning/directory",
        &admin,
        Some(json!({"outside_prefix": "abc"})),
    )
    .await;
    assert_eq!(reply.field(), Some("outside_prefix"));
    let after = send(
        &router,
        "GET",
        "/api/v1/provisioning/directory",
        &admin,
        None,
    )
    .await;
    assert_eq!(after.body, before.body);
}

#[tokio::test]
async fn directory_updated_by_actor() {
    let cfx = fixture().await;
    let router = cfx.router();
    let (id, admin) = cfx.admin().await;
    let writer = app(&cfx, "scrittore", Level::Scrittura).await;
    let by_user = send(
        &router,
        "PATCH",
        "/api/v1/provisioning/directory",
        &admin,
        Some(json!({"refresh_min": 30})),
    )
    .await;
    assert_eq!(by_user.body["updated_by"], id.as_str());
    let by_app = send(
        &router,
        "PATCH",
        "/api/v1/provisioning/directory",
        &writer.auth,
        Some(json!({"refresh_min": 31})),
    )
    .await;
    expect(&by_app, StatusCode::OK, "applicazione");
    assert_eq!(by_app.body["updated_by"], writer.actor.as_str());
    assert!(writer.actor.starts_with("applicazione:"));
}

// --- Telefoni sconosciuti ---

#[tokio::test]
async fn unknown_list_filter_delete() {
    let cfx = fixture().await;
    let router = cfx.router();
    let (_, admin) = cfx.admin().await;
    let t0 = DateTime::now().timestamp_millis();
    unknown(
        &cfx,
        false,
        "805ec0aa1699",
        "805ec0aa1699.cfg",
        "Yealink SIP-T46U 66.86.0.15",
        t0 - 3000,
    )
    .await;
    unknown(
        &cfx,
        false,
        "000b82aa1611",
        "cfg000b82aa1611.xml",
        "Grandstream GRP2614",
        t0 - 1000,
    )
    .await;
    unknown(
        &cfx,
        false,
        "805ec0aa1698",
        "805ec0aa1698.cfg",
        "Yealink SIP-T54W",
        t0 - 2000,
    )
    .await;
    let list = send(&router, "GET", "/api/v1/provisioning/unknown", &admin, None).await;
    expect(&list, StatusCode::OK, "elenco");
    // L'ordine di oggi: dall'ultimo avvistamento.
    let macs: Vec<&str> = list.body["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["mac"].as_str().unwrap())
        .collect();
    assert_eq!(
        macs,
        [
            "00:0b:82:aa:16:11",
            "80:5e:c0:aa:16:98",
            "80:5e:c0:aa:16:99"
        ]
    );
    assert_eq!(list.body["next_cursor"], Value::Null);
    let row = &list.body["items"][2];
    assert_eq!(row["vendor_hint"], "yealink");
    assert_eq!(row["model_hint"], "T46U");
    assert_eq!(row["ip"], "192.0.2.9");
    assert_eq!(row["count"], 1);
    assert!(row["first_seen"].is_string() && row["last_seen"].is_string());
    let filtered = send(
        &router,
        "GET",
        "/api/v1/provisioning/unknown?vendor=yealink",
        &admin,
        None,
    )
    .await;
    let macs: Vec<&str> = filtered.body["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["mac"].as_str().unwrap())
        .collect();
    assert_eq!(macs, ["80:5e:c0:aa:16:98", "80:5e:c0:aa:16:99"]);
    // Pagine nell'ordine di oggi.
    let page = send(
        &router,
        "GET",
        "/api/v1/provisioning/unknown?limit=2",
        &admin,
        None,
    )
    .await;
    assert_eq!(page.body["items"].as_array().unwrap().len(), 2);
    let cursor = page.body["next_cursor"].as_str().unwrap();
    let rest = send(
        &router,
        "GET",
        &format!("/api/v1/provisioning/unknown?limit=2&cursor={cursor}"),
        &admin,
        None,
    )
    .await;
    assert_eq!(rest.body["items"].as_array().unwrap().len(), 1);
    assert_eq!(rest.body["items"][0]["mac"], "80:5e:c0:aa:16:99");
    let bad = send(
        &router,
        "GET",
        "/api/v1/provisioning/unknown?vendor=acme",
        &admin,
        None,
    )
    .await;
    expect(&bad, StatusCode::UNPROCESSABLE_ENTITY, "produttore");
    assert_eq!(bad.field(), Some("vendor"));

    let gone = send(
        &router,
        "DELETE",
        "/api/v1/provisioning/unknown/80-5E-C0-AA-16-99",
        &admin,
        None,
    )
    .await;
    expect(&gone, StatusCode::NO_CONTENT, "cancellazione");
    let again = send(
        &router,
        "DELETE",
        "/api/v1/provisioning/unknown/805ec0aa1699",
        &admin,
        None,
    )
    .await;
    expect(&again, StatusCode::NOT_FOUND, "di nuovo");
    assert_eq!(again.code(), "not_found");
    let bad_mac = send(
        &router,
        "DELETE",
        "/api/v1/provisioning/unknown/non-un-mac",
        &admin,
        None,
    )
    .await;
    expect(&bad_mac, StatusCode::NOT_FOUND, "MAC non valido");
    let left = send(&router, "GET", "/api/v1/provisioning/unknown", &admin, None).await;
    assert_eq!(left.body["items"].as_array().unwrap().len(), 2);
}

// --- File personalizzati ---

async fn put_file(router: &Router, auth: &Auth, source: &str) -> Reply {
    send(
        router,
        "PUT",
        FILE,
        auth,
        Some(json!({"mode": "extra", "source": source})),
    )
    .await
}

#[tokio::test]
async fn files_list_no_source() {
    let cfx = fixture().await;
    let router = cfx.router();
    let (_, admin) = cfx.admin().await;
    let reader = app(&cfx, "lettore", Level::Lettura).await;
    add_phone(&cfx, MAC, "T54W").await;
    let source = format!("# {MARKER}\nfeatures.test = {{{{ lines[0].number }}}}\n");
    expect(
        &put_file(&router, &admin, &source).await,
        StatusCode::OK,
        "creazione",
    );
    let list = send(&router, "GET", "/api/v1/phone-files", &reader.auth, None).await;
    expect(&list, StatusCode::OK, "elenco");
    let rows = list.body["items"].as_array().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["vendor"], "yealink");
    assert_eq!(rows[0]["model"], "T54W");
    assert_eq!(rows[0]["mode"], "extra");
    assert_eq!(rows[0]["error"], false);
    assert_eq!(rows[0]["phones"], 1);
    assert!(rows[0]["updated_at"].is_string());
    assert!(!list.body.to_string().contains(MARKER), "{}", list.body);
    let other = send(
        &router,
        "GET",
        "/api/v1/phone-files?vendor=snom",
        &admin,
        None,
    )
    .await;
    assert!(other.body["items"].as_array().unwrap().is_empty());
}

#[tokio::test]
async fn source_only_with_write() {
    let cfx = fixture().await;
    let router = cfx.router();
    let (_, admin) = cfx.admin().await;
    let reader = app(&cfx, "lettore", Level::Lettura).await;
    let missing = send(&router, "GET", FILE, &admin, None).await;
    expect(&missing, StatusCode::NOT_FOUND, "assente");
    let source = format!("# {MARKER}\nfeatures.test = 1\n");
    expect(
        &put_file(&router, &admin, &source).await,
        StatusCode::OK,
        "creazione",
    );
    let denied = send(&router, "GET", FILE, &reader.auth, None).await;
    expect(&denied, StatusCode::FORBIDDEN, "lettura");
    assert!(!denied.body.to_string().contains(MARKER));
    let full = send(&router, "GET", FILE, &admin, None).await;
    expect(&full, StatusCode::OK, "scrittura");
    no_store(&full, "dettaglio");
    assert_eq!(full.body["source"], source.as_str());
    assert_eq!(full.body["mode"], "extra");
    assert_eq!(full.body["last_error"], Value::Null);
    // Fuori catalogo: 404 sul dettaglio.
    let unknown = send(
        &router,
        "GET",
        "/api/v1/phone-files/yealink/T99X",
        &admin,
        None,
    )
    .await;
    expect(&unknown, StatusCode::NOT_FOUND, "fuori catalogo");
}

#[tokio::test]
async fn file_put_warnings() {
    let cfx = fixture().await;
    let router = cfx.router();
    let (_, admin) = cfx.admin().await;
    add_phone(&cfx, MAC, "T54W").await;
    let ok = put_file(&router, &admin, "# del tenant\nfeatures.test = 1\n").await;
    expect(&ok, StatusCode::OK, "valido");
    no_store(&ok, "put");
    assert_eq!(ok.body["template"]["mode"], "extra");
    assert_eq!(ok.body["template"]["vendor"], "yealink");
    assert_eq!(ok.body["warnings"], json!([]));
    // Funziona sul modello d'esempio ma non sul telefono vero (una sola linea).
    let warned = put_file(&router, &admin, "features.x = {{ lines[1].number }}\n").await;
    expect(&warned, StatusCode::OK, "con avviso");
    let warnings = warned.body["warnings"].as_array().unwrap();
    assert_eq!(warnings.len(), 1, "{}", warned.body);
    assert!(
        warnings[0]
            .as_str()
            .unwrap()
            .starts_with("Il template non funziona per il telefono 80:5e:c0:aa:16:01: ")
    );
    let unknown = send(
        &router,
        "PUT",
        "/api/v1/phone-files/yealink/T99X",
        &admin,
        Some(json!({"mode": "extra", "source": "a.b = 1\n"})),
    )
    .await;
    expect(&unknown, StatusCode::UNPROCESSABLE_ENTITY, "fuori catalogo");
    let big = put_file(&router, &admin, &"#".repeat(64 * 1024 + 1)).await;
    expect(&big, StatusCode::UNPROCESSABLE_ENTITY, "troppo grande");
}

#[tokio::test]
async fn file_put_invalid_rows() {
    let cfx = fixture().await;
    let router = cfx.router();
    let (_, admin) = cfx.admin().await;
    let saved = "# ok\nfeatures.test = 1\n";
    expect(
        &put_file(&router, &admin, saved).await,
        StatusCode::OK,
        "valido",
    );
    let syntax = put_file(&router, &admin, "# ok\n{% if %}\n").await;
    expect(&syntax, StatusCode::UNPROCESSABLE_ENTITY, "sintassi");
    assert_eq!(syntax.code(), "validation");
    assert_eq!(
        syntax.body["error"]["message"],
        "Il file personalizzato non è valido."
    );
    assert_eq!(
        syntax.body["error"]["rows"][0]["line"], 2,
        "{}",
        syntax.body
    );
    assert!(syntax.body["error"]["rows"][0]["message"].is_string());
    let shape = put_file(&router, &admin, "# a\nb.c = 1\nnon una chiave\n").await;
    expect(&shape, StatusCode::UNPROCESSABLE_ENTITY, "forma");
    assert_eq!(shape.body["error"]["rows"][0]["line"], 3, "{}", shape.body);
    // Il salvato non cambia.
    let one = send(&router, "GET", FILE, &admin, None).await;
    assert_eq!(one.body["source"], saved);
}

#[tokio::test]
async fn file_preview_errors_are_result() {
    let cfx = fixture().await;
    let router = cfx.router();
    let (_, admin) = cfx.admin().await;
    add_phone(&cfx, MAC, "T54W").await;
    let uri = format!("{FILE}/preview");
    let ok = send(
        &router,
        "POST",
        &uri,
        &admin,
        Some(json!({"mode": "extra", "source": "a.b = {{ lines[0].password|reverse }}\n", "mac": null})),
    )
    .await;
    expect(&ok, StatusCode::OK, "sul profilo d'esempio");
    no_store(&ok, "anteprima");
    assert_eq!(ok.body["errors"], json!([]));
    assert!(ok.body["text"].as_str().unwrap().contains("a.b = ********"));
    assert!(ok.body["warnings"].is_array());
    for mac in [json!(MAC), json!("805ec0aa1601")] {
        let on_phone = send(
            &router,
            "POST",
            &uri,
            &admin,
            Some(json!({"mode": "extra", "source": "a.b = {{ lines[0].password|int }}\n", "mac": mac})),
        )
        .await;
        expect(&on_phone, StatusCode::OK, "errore nel file");
        assert!(
            !on_phone.body["errors"].as_array().unwrap().is_empty(),
            "{}",
            on_phone.body
        );
    }
    let syntax = send(
        &router,
        "POST",
        &uri,
        &admin,
        Some(json!({"mode": "extra", "source": "# ok\n{% if %}\n"})),
    )
    .await;
    expect(&syntax, StatusCode::OK, "sintassi");
    assert_eq!(syntax.body["errors"][0]["line"], 2);
    // Un MAC di un altro modello è 422 sul MAC; uno che non c'è è 404.
    let wrong = send(
        &router,
        "POST",
        "/api/v1/phone-files/yealink/T46U/preview",
        &admin,
        Some(json!({"mode": "extra", "source": "a.b = 1\n", "mac": MAC})),
    )
    .await;
    expect(&wrong, StatusCode::UNPROCESSABLE_ENTITY, "altro modello");
    assert_eq!(wrong.field(), Some("mac"));
    let absent = send(
        &router,
        "POST",
        &uri,
        &admin,
        Some(json!({"mode": "extra", "source": "a.b = 1\n", "mac": "80:5e:c0:aa:16:99"})),
    )
    .await;
    expect(&absent, StatusCode::NOT_FOUND, "telefono assente");
}

#[tokio::test]
async fn file_preview_bad_mac_422() {
    let cfx = fixture().await;
    let router = cfx.router();
    let (_, admin) = cfx.admin().await;
    let reply = send(
        &router,
        "POST",
        &format!("{FILE}/preview"),
        &admin,
        Some(json!({"mode": "extra", "source": "a.b = 1\n", "mac": "non-un-mac"})),
    )
    .await;
    expect(&reply, StatusCode::UNPROCESSABLE_ENTITY, "MAC");
    assert_eq!(reply.code(), "validation");
    assert_eq!(reply.field(), Some("mac"));
}

#[tokio::test]
async fn file_delete_204() {
    let cfx = fixture().await;
    let router = cfx.router();
    let (_, admin) = cfx.admin().await;
    expect(
        &put_file(&router, &admin, "a.b = 1\n").await,
        StatusCode::OK,
        "creazione",
    );
    let gone = send(&router, "DELETE", FILE, &admin, None).await;
    expect(&gone, StatusCode::NO_CONTENT, "cancellazione");
    let again = send(&router, "DELETE", FILE, &admin, None).await;
    expect(&again, StatusCode::NOT_FOUND, "di nuovo");
    let read = send(&router, "GET", FILE, &admin, None).await;
    expect(&read, StatusCode::NOT_FOUND, "lettura");
}

#[test]
fn body_debug_hides_source() {
    use yggdrasil_server::api_v1::phone_files::{FilePreviewBody, FileTemplateBody};
    let put: FileTemplateBody =
        serde_json::from_value(json!({"mode": "extra", "source": MARKER})).unwrap();
    let preview: FilePreviewBody =
        serde_json::from_value(json!({"mode": "replace", "source": MARKER, "mac": MAC})).unwrap();
    for text in [format!("{put:?}"), format!("{preview:?}")] {
        assert!(!text.contains(MARKER), "{text}");
        assert!(text.contains("source_len"), "{text}");
    }
}

// --- Firmware del tenant ---

#[tokio::test]
async fn firmware_list_filters() {
    let cfx = fixture().await;
    let router = cfx.router();
    let (_, admin) = cfx.admin().await;
    add_phone(&cfx, MAC, "T54W").await;
    library_entry(&cfx, Vendor::Yealink, &["T54W", "T57W"], "96.86.0.70", true).await;
    library_entry(&cfx, Vendor::Yealink, &["T54W"], "96.86.0.80", false).await;
    library_entry(&cfx, Vendor::Grandstream, &["GRP2614"], "1.0.5.1", true).await;
    record_fetch(
        &cfx.acme().db,
        &Mac::parse(MAC).unwrap(),
        &LastFetch {
            at: DateTime::now(),
            ip: "203.0.113.10".to_string(),
            file: "805ec0aa1601.cfg".to_string(),
            user_agent: "Yealink SIP-T54W 96.85.0.5 80:5e:c0:aa:16:01".to_string(),
            scheme: FetchScheme::Https,
        },
    )
    .await
    .unwrap();
    let all = send(&router, "GET", "/api/v1/firmware", &admin, None).await;
    expect(&all, StatusCode::OK, "elenco");
    let models: Vec<String> = all.body["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| {
            format!(
                "{}/{}",
                row["vendor"].as_str().unwrap(),
                row["model"].as_str().unwrap()
            )
        })
        .collect();
    assert_eq!(
        models,
        ["yealink/T54W", "yealink/T57W", "grandstream/GRP2614"]
    );
    let t54 = &all.body["items"][0];
    assert_eq!(t54["platform_default"], "96.86.0.70");
    assert_eq!(t54["choice"], json!({"type": "platform"}));
    assert_eq!(t54["effective"], "96.86.0.70");
    assert_eq!(t54["available"], json!(["96.86.0.70", "96.86.0.80"]));
    assert_eq!(t54["phones"], 1);
    assert_eq!(t54["outdated"], 1);
    let yealink = send(
        &router,
        "GET",
        "/api/v1/firmware?vendor=yealink",
        &admin,
        None,
    )
    .await;
    assert_eq!(yealink.body["items"].as_array().unwrap().len(), 2);
    let outdated = send(
        &router,
        "GET",
        "/api/v1/firmware?outdated=true",
        &admin,
        None,
    )
    .await;
    let rows = outdated.body["items"].as_array().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["model"], "T54W");
    let current = send(
        &router,
        "GET",
        "/api/v1/firmware?outdated=false",
        &admin,
        None,
    )
    .await;
    assert_eq!(current.body["items"].as_array().unwrap().len(), 2);
    let bad = send(
        &router,
        "GET",
        "/api/v1/firmware?outdated=forse",
        &admin,
        None,
    )
    .await;
    expect(&bad, StatusCode::UNPROCESSABLE_ENTITY, "booleano");
    assert_eq!(bad.field(), Some("outdated"));
}

#[tokio::test]
async fn firmware_choice_put() {
    let cfx = fixture().await;
    let router = cfx.router();
    let (_, admin) = cfx.admin().await;
    library_entry(&cfx, Vendor::Yealink, &["T54W", "T57W"], "96.86.0.70", true).await;
    library_entry(&cfx, Vendor::Yealink, &["T54W"], "96.86.0.80", false).await;
    let uri = "/api/v1/firmware/yealink/T54W";
    let put = |body: Value| send(&router, "PUT", uri, &admin, Some(body));
    let chosen = put(json!({"type": "version", "version": "96.86.0.80"})).await;
    expect(&chosen, StatusCode::OK, "versione");
    assert_eq!(chosen.body["effective"], "96.86.0.80");
    assert_eq!(
        chosen.body["choice"],
        json!({"type": "version", "version": "96.86.0.80"})
    );
    assert_eq!(chosen.body["model"], "T54W");
    let absent = put(json!({"type": "version", "version": "1.2.3"})).await;
    expect(
        &absent,
        StatusCode::UNPROCESSABLE_ENTITY,
        "versione assente",
    );
    assert_eq!(absent.field(), Some("version"));
    let off = put(json!({"type": "off"})).await;
    expect(&off, StatusCode::OK, "off");
    assert_eq!(off.body["effective"], Value::Null);
    assert_eq!(off.body["choice"], json!({"type": "off"}));
    let back = put(json!({"type": "platform"})).await;
    expect(&back, StatusCode::OK, "piattaforma");
    assert_eq!(back.body["effective"], "96.86.0.70");
    let fanvil = send(
        &router,
        "PUT",
        "/api/v1/firmware/fanvil/X4U",
        &admin,
        Some(json!({"type": "off"})),
    )
    .await;
    expect(&fanvil, StatusCode::UNPROCESSABLE_ENTITY, "Fanvil");
    assert_eq!(fanvil.field(), Some("vendor"));
    let unknown = send(
        &router,
        "PUT",
        "/api/v1/firmware/yealink/T99X",
        &admin,
        Some(json!({"type": "off"})),
    )
    .await;
    expect(&unknown, StatusCode::UNPROCESSABLE_ENTITY, "fuori catalogo");
    for body in [
        json!({"type": "boh"}),
        json!({"type": "off", "version": "1"}),
        json!({}),
    ] {
        let reply = put(body).await;
        expect(&reply, StatusCode::UNPROCESSABLE_ENTITY, "corpo");
        assert_eq!(reply.code(), "validation");
    }
}

// --- Comuni ---

#[tokio::test]
async fn unknown_field_and_empty_patch_422() {
    let cfx = fixture().await;
    let router = cfx.router();
    let (_, admin) = cfx.admin().await;
    for (method, uri, body) in [
        ("PATCH", "/api/v1/provisioning", json!({"nuovo": 1})),
        ("PATCH", "/api/v1/provisioning", json!({})),
        (
            "PATCH",
            "/api/v1/provisioning/directory",
            json!({"nuovo": 1}),
        ),
        ("PATCH", "/api/v1/provisioning/directory", json!({})),
        (
            "PUT",
            FILE,
            json!({"mode": "extra", "source": "a.b = 1\n", "nuovo": 1}),
        ),
        (
            "POST",
            "/api/v1/phone-files/yealink/T54W/preview",
            json!({"mode": "extra", "source": "", "nuovo": 1}),
        ),
        (
            "PUT",
            "/api/v1/firmware/yealink/T54W",
            json!({"type": "off", "nuovo": 1}),
        ),
    ] {
        let reply = send(&router, method, uri, &admin, Some(body.clone())).await;
        assert!(
            reply.status == StatusCode::UNPROCESSABLE_ENTITY
                || reply.status == StatusCode::BAD_REQUEST,
            "{method} {uri} {body}: {}",
            reply.body
        );
        assert_eq!(reply.code(), "validation", "{method} {uri} {body}");
    }
    let empty = send(
        &router,
        "PATCH",
        "/api/v1/provisioning",
        &admin,
        Some(json!({})),
    )
    .await;
    assert_eq!(empty.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(empty.field(), Some("body"));
}

/// Ruling T1-b: nessun servizio di 8a rigenera Asterisk, quindi nessuna scrittura notifica.
#[tokio::test]
async fn patch_one_reload() {
    let cfx = fixture().await;
    let router = cfx.router();
    let (_, admin) = cfx.admin().await;
    library_entry(&cfx, Vendor::Yealink, &["T54W"], "96.86.0.70", false).await;
    unknown(
        &cfx,
        false,
        "805ec0aa1699",
        "805ec0aa1699.cfg",
        "Yealink SIP-T46U",
        DateTime::now().timestamp_millis(),
    )
    .await;
    let counter = ReloadCounter::start(cfx.state()).await;
    for (method, uri, body) in [
        (
            "PATCH",
            "/api/v1/provisioning",
            Some(json!({"resync_min": 120, "language": "en"})),
        ),
        ("POST", "/api/v1/provisioning/token", None),
        (
            "PATCH",
            "/api/v1/provisioning/directory",
            Some(json!({"enabled": true})),
        ),
        ("DELETE", "/api/v1/provisioning/unknown/805ec0aa1699", None),
        (
            "PUT",
            FILE,
            Some(json!({"mode": "extra", "source": "a.b = 1\n"})),
        ),
        (
            "POST",
            "/api/v1/phone-files/yealink/T54W/preview",
            Some(json!({"mode": "extra", "source": "a.b = 1\n"})),
        ),
        ("DELETE", FILE, None),
        (
            "PUT",
            "/api/v1/firmware/yealink/T54W",
            Some(json!({"type": "version", "version": "96.86.0.70"})),
        ),
    ] {
        let reply = send(&router, method, uri, &admin, body).await;
        assert!(reply.status.is_success(), "{method} {uri}: {}", reply.body);
    }
    assert_eq!(counter.settled().await, 0);
}

#[tokio::test]
async fn other_tenant_not_found() {
    let cfx = fixture().await;
    let router = cfx.router();
    let (_, admin) = cfx.admin().await;
    // Dati di `beta`: sconosciuto e file personalizzato.
    unknown(
        &cfx,
        true,
        "805ec0aa1699",
        "805ec0aa1699.cfg",
        "Yealink SIP-T46U",
        DateTime::now().timestamp_millis(),
    )
    .await;
    let beta = &cfx.beta;
    yggdrasil_telephony::provisioning::file_templates::put_file_template(
        &beta.db,
        find_model(Vendor::Yealink, "T54W").unwrap(),
        yggdrasil_telephony::provisioning::custom::TemplateMode::Extra,
        "a.b = 1\n",
        "beta-admin",
        DateTime::now(),
    )
    .await
    .unwrap();
    let list = send(&router, "GET", "/api/v1/provisioning/unknown", &admin, None).await;
    assert!(list.body["items"].as_array().unwrap().is_empty());
    let files = send(&router, "GET", "/api/v1/phone-files", &admin, None).await;
    assert!(files.body["items"].as_array().unwrap().is_empty());
    for (method, uri) in [
        ("DELETE", "/api/v1/provisioning/unknown/805ec0aa1699"),
        ("GET", FILE),
        ("DELETE", FILE),
    ] {
        let reply = send(&router, method, uri, &admin, None).await;
        expect(&reply, StatusCode::NOT_FOUND, &format!("{method} {uri}"));
        assert_eq!(reply.code(), "not_found");
    }
    // La riga di `beta` è ancora lì.
    assert_eq!(
        yggdrasil_telephony::provisioning::list_unknown(&beta.db)
            .await
            .unwrap()
            .len(),
        1
    );
}

#[tokio::test]
async fn secrets_never_leak() {
    let logs = capture_logs();
    let cfx = fixture().await;
    let router = cfx.router();
    let (_, admin) = cfx.admin().await;
    send(&router, "GET", "/api/v1/provisioning", &admin, None).await;
    let first = token(&cfx).await;
    send(&router, "POST", "/api/v1/provisioning/token", &admin, None).await;
    let second = token(&cfx).await;
    let source = format!("# {MARKER}\nfeatures.test = 1\n");
    expect(
        &put_file(&router, &admin, &source).await,
        StatusCode::OK,
        "file",
    );
    // Un file con un errore, un'anteprima e un corpo illeggibile lasciano tracce nel log.
    put_file(&router, &admin, &format!("# {MARKER}\n{{% if %}}\n")).await;
    send(
        &router,
        "POST",
        &format!("{FILE}/preview"),
        &admin,
        Some(json!({"mode": "extra", "source": format!("# {MARKER}\n{{% if %}}\n")})),
    )
    .await;
    send_raw(
        &router,
        "POST",
        "/api/v1/provisioning/token",
        &admin,
        &[],
        Some(format!("{{{MARKER}")),
    )
    .await;
    let entries = format!("{:?}", cfx.audit_all().await);
    for secret in [first.as_str(), second.as_str(), MARKER] {
        assert!(!entries.contains(secret), "segreto nell'audit");
        assert!(!logs.text().contains(secret), "segreto nel log");
    }
}

#[tokio::test]
async fn library_text_never_leaks() {
    let logs = capture_logs();
    let mut cfx = fixture().await;
    // Il binario del rendering non si avvia: il servizio dice «occupato» e il dettaglio va nel log.
    cfx.fx.state.provisioning.render_binary = Some(PathBuf::from(
        "/percorso/inesistente/dettaglio-della-libreria",
    ));
    let router = cfx.router();
    let (_, admin) = cfx.admin().await;
    for (method, uri) in [
        ("PUT", FILE),
        ("POST", "/api/v1/phone-files/yealink/T54W/preview"),
    ] {
        let reply = send(
            &router,
            method,
            uri,
            &admin,
            Some(json!({"mode": "extra", "source": "a.b = 1\n"})),
        )
        .await;
        expect(&reply, StatusCode::SERVICE_UNAVAILABLE, method);
        assert_eq!(reply.code(), "unavailable");
        assert_eq!(
            reply.body["error"]["message"],
            "Troppi rendering in corso: riprova fra poco."
        );
        assert_eq!(reply.headers.get("retry-after").unwrap(), "5");
        assert!(
            !reply.body.to_string().contains("dettaglio-della-libreria"),
            "{}",
            reply.body
        );
    }
    assert!(logs.text().contains("processo figlio non avviato"));
    // Corpo della rotazione illeggibile: testo nostro, quello di serde solo nel log.
    let reply = send_raw(
        &router,
        "POST",
        "/api/v1/provisioning/token",
        &admin,
        &[],
        Some("{\"immediate\": 7}".to_string()),
    )
    .await;
    expect(&reply, StatusCode::UNPROCESSABLE_ENTITY, "rotazione");
    let message = reply.body["error"]["message"].as_str().unwrap();
    assert!(!message.contains("invalid type"), "{message}");
}

#[tokio::test]
async fn audit_entries_with_actor() {
    let cfx = fixture().await;
    let router = cfx.router();
    let writer = app(&cfx, "scrittore", Level::Scrittura).await;
    library_entry(&cfx, Vendor::Yealink, &["T54W"], "96.86.0.70", false).await;
    unknown(
        &cfx,
        false,
        "805ec0aa1699",
        "805ec0aa1699.cfg",
        "Yealink SIP-T46U",
        DateTime::now().timestamp_millis(),
    )
    .await;
    for (method, uri, body) in [
        (
            "PATCH",
            "/api/v1/provisioning",
            Some(json!({"resync_min": 100})),
        ),
        ("POST", "/api/v1/provisioning/token", None),
        (
            "PATCH",
            "/api/v1/provisioning/directory",
            Some(json!({"enabled": true})),
        ),
        ("DELETE", "/api/v1/provisioning/unknown/805ec0aa1699", None),
        (
            "PUT",
            FILE,
            Some(json!({"mode": "extra", "source": "a.b = 1\n"})),
        ),
        ("DELETE", FILE, None),
        (
            "PUT",
            "/api/v1/firmware/yealink/T54W",
            Some(json!({"type": "version", "version": "96.86.0.70"})),
        ),
    ] {
        let reply = send(&router, method, uri, &writer.auth, body).await;
        assert!(reply.status.is_success(), "{method} {uri}: {}", reply.body);
    }
    for action in [
        "provisioning.settings",
        "provisioning.token.rotate",
        "provisioning.directory.set",
        "provisioning.unknown.delete",
        "phone_file.set",
        "phone_file.delete",
        "firmware.choice",
    ] {
        let entries = cfx.audit(action).await;
        assert_eq!(entries.len(), 1, "{action}");
        assert_eq!(entries[0].user, writer.actor, "{action}");
    }
}

#[tokio::test]
async fn openapi_lists_routes_and_schemas() {
    let document = serde_json::to_value(yggdrasil_server::api_v1::openapi()).unwrap();
    for (method, uri, _) in MATRIX {
        let path = uri
            .replace("/805ec0aa1699", "/{mac}")
            .replace("/yealink/T54W", "/{vendor}/{model}");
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
    let schemas = &document["components"]["schemas"];
    for name in [
        "ProvisioningView",
        "ProvisioningPatchBody",
        "RotateBody",
        "DirectorySettingsView",
        "DirectoryPatchBody",
        "UnknownRow",
        "FileTemplateRow",
        "FileTemplateView",
        "FileTemplateBody",
        "FilePreviewBody",
        "SavedTemplate",
        "TemplatePreview",
        "FirmwareRow",
        "FirmwareChoiceBody",
    ] {
        assert!(schemas[name].is_object(), "schema {name} assente");
    }
    // Gli schemi d'archivio non entrano nel documento.
    for name in [
        "ProvisioningSettings",
        "SettingsInput",
        "FileTemplate",
        "DirectorySettings",
    ] {
        assert!(schemas.get(name).is_none(), "schema {name} presente");
    }
}
