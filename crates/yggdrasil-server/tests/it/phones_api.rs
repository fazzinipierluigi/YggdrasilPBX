//! Servizio dei telefoni e REST del provisioning (Fase 3, pezzo 1, Task 8):
//! codici, permessi, avvisi, anteprima mascherata, impostazioni del tenant e
//! di piattaforma, rotazione del token, telefoni sconosciuti e audit.
//! MongoDB con testcontainers: una suite alla volta, sotto `flock`.

use crate::common;

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Method, Request, StatusCode, header};
use mongodb::Database;
use mongodb::bson::{DateTime, Document, doc};
use serde_json::{Value, json};
use std::net::IpAddr;
use std::sync::Arc;
use tower::ServiceExt;
use yggdrasil_acl::{GrantEntry, Level, Module, PermissionDeclaration, Role, assign_roles};
use yggdrasil_db::{TenantSlug, apply_pending};
use yggdrasil_server::platform_auth::PLATFORM_SESSION_COOKIE_NAME;
use yggdrasil_server::provisioning::rebuild_index;
use yggdrasil_server::services::{audit, platform_audit};
use yggdrasil_server::{AppState, ClientAddr, ClientScheme};
use yggdrasil_telephony::TELEPHONY_MIGRATIONS;
use yggdrasil_telephony::TelephonyError;
use yggdrasil_telephony::extension::{create_extension, find_extension, set_allowed_networks};
use yggdrasil_telephony::provisioning::{
    FetchScheme, LastFetch, Mac, PhoneInput, PlatformProvisioning, Transport, create_phone,
    full_message, note_unknown, peek_settings, record_fetch, save_platform,
};

const OWN_IP: &str = "198.51.100.7";
const MAC: &str = "80:5e:c0:aa:16:01";
const MAC_HEX: &str = "805ec0aa1601";

struct Fx {
    _mongo: common::TestMongo,
    state: AppState,
    acme: Database,
    router: Router,
    _dir: tempfile::TempDir,
}

fn cookie_header(state: &AppState, name: &str, token: String) -> String {
    let jar = axum_extra::extract::cookie::SignedCookieJar::new(state.key.clone()).add(
        axum_extra::extract::cookie::Cookie::new(name.to_string(), token),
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

async fn fixture() -> Fx {
    let mongo = common::start().await;
    let dir = tempfile::tempdir().unwrap();
    let state = AppState {
        contacts_lookup: Default::default(),
        mongo: Arc::new(
            yggdrasil_db::MongoContext::connect(&mongo.uri)
                .await
                .unwrap(),
        ),
        key: common::test_cookie_key(),
        shutdown: tokio_util::sync::CancellationToken::new(),
        asterisk_reload: Arc::new(tokio::sync::Notify::new()),
        asterisk_status: yggdrasil_asterisk_supervisor::status_channel().1,
        active_calls: tokio::sync::watch::channel(yggdrasil_ari::ActiveCalls::Unavailable).1,
        ari: None,
        hotdesk: Default::default(),
        services: Default::default(),
        security: Default::default(),
        backup: Default::default(),
        // Il figlio del rendering è il binario vero, non quello dei test.
        sip_tls: Default::default(),
        provisioning: yggdrasil_server::provisioning::ProvisioningShared {
            render_binary: Some(std::path::PathBuf::from(env!("CARGO_BIN_EXE_yggdrasil"))),
            ..Default::default()
        },
        asterisk_config_dir: dir.path().to_path_buf(),
        asterisk_data_dir: dir.path().to_path_buf(),
        asterisk_control: yggdrasil_asterisk_supervisor::control_channel().0,
        tftp: Default::default(),
    };
    state
        .mongo
        .control()
        .collection::<Document>("tenants")
        .insert_one(doc! {
            "_id": "acme",
            "display_name": "acme",
            "status": "active",
            "created_at": DateTime::now(),
        })
        .await
        .unwrap();
    let acme = state.mongo.tenant(&TenantSlug::parse("acme").unwrap());
    apply_pending(&acme, &TELEPHONY_MIGRATIONS).await.unwrap();
    create_extension(&acme, "101", "Mario Rossi", "acme")
        .await
        .unwrap();
    // Il client è `x-test-ip`, come lo metterebbe lo strato di `ClientAddr`.
    let router = yggdrasil_server::api_v1::router(state.clone()).layer(axum::middleware::from_fn(
        |mut request: axum::extract::Request, next: axum::middleware::Next| async move {
            let client = request
                .headers()
                .get("x-test-ip")
                .and_then(|value| value.to_str().ok())
                .and_then(|value| value.parse::<IpAddr>().ok());
            if let Some(client) = client {
                request.extensions_mut().insert(ClientAddr(client));
            }
            next.run(request).await
        },
    ));
    Fx {
        _mongo: mongo,
        state,
        acme,
        router,
        _dir: dir,
    }
}

/// Utente `user` del tenant acme con un ruolo che dà `grants`.
async fn user(fx: &Fx, user: &str, grants: Vec<GrantEntry>) -> String {
    let role = format!("role-{user}");
    fx.acme
        .collection::<Role>("roles")
        .insert_one(Role {
            slug: role.clone(),
            name: role.clone(),
            description: None,
            priority: 10,
            is_system: false,
            grants,
        })
        .await
        .unwrap();
    let slug = TenantSlug::parse("acme").unwrap();
    assign_roles(&fx.state.mongo, &slug, user, vec![role])
        .await
        .unwrap();
    common::ensure_user(&fx.acme, user).await;
    let session = yggdrasil_auth::session::create_session(
        &fx.acme,
        yggdrasil_auth::session::TENANT_SESSIONS_COLLECTION,
        user,
        std::time::Duration::from_secs(3600),
    )
    .await
    .unwrap();
    cookie_header(
        &fx.state,
        yggdrasil_server::auth::SESSION_COOKIE_NAME,
        yggdrasil_auth::session::session_cookie_value(&slug, &session.token),
    )
}

fn phones(level: Level) -> Vec<GrantEntry> {
    vec![GrantEntry {
        module: Module::Phones,
        level,
    }]
}

async fn writer(fx: &Fx) -> String {
    user(fx, "admin", phones(Level::Scrittura)).await
}

async fn platform_cookie(fx: &Fx) -> (String, String) {
    let control = fx.state.mongo.control();
    let admin = yggdrasil_auth::platform_admin::create_platform_admin(
        &control,
        "Root",
        "root",
        None,
        "password123",
    )
    .await
    .unwrap();
    let session =
        yggdrasil_server::platform_auth::create_platform_session(&control, "root", "password123")
            .await
            .unwrap();
    (
        cookie_header(&fx.state, PLATFORM_SESSION_COOKIE_NAME, session.token),
        admin.admin_id,
    )
}

struct Reply {
    status: StatusCode,
    content_type: String,
    cache_control: String,
    body: String,
}

impl Reply {
    fn json(&self) -> Value {
        serde_json::from_str(&self.body).unwrap_or(Value::Null)
    }
}

async fn call(fx: &Fx, method: Method, uri: &str, cookie: &str, body: Option<Value>) -> Reply {
    let request = Request::builder()
        .method(method)
        .uri(uri)
        .header("x-test-ip", OWN_IP)
        .header(header::COOKIE, cookie);
    let request = match body {
        Some(body) => request
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body.to_string())),
        None => request.body(Body::empty()),
    }
    .unwrap();
    let response = fx.router.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let content_type = response
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();
    let cache_control = response
        .headers()
        .get(header::CACHE_CONTROL)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();
    let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    Reply {
        status,
        content_type,
        cache_control,
        body: String::from_utf8_lossy(&bytes).into_owned(),
    }
}

/// Richiesta alla rotta pubblica, in HTTPS da un IP non fidato.
async fn prov_get(fx: &Fx, token: &str, file: &str) -> StatusCode {
    let mut request = Request::builder()
        .uri(format!("/_prov/{token}/{file}"))
        .body(Body::empty())
        .unwrap();
    request
        .extensions_mut()
        .insert(ClientAddr("203.0.113.10".parse::<IpAddr>().unwrap()));
    request.extensions_mut().insert(ClientScheme::Https);
    yggdrasil_server::provisioning::plain_app(fx.state.clone())
        .oneshot(request)
        .await
        .unwrap()
        .status()
}

fn phone_body(mac: &str, model: &str, extension: Option<&str>) -> Value {
    json!({
        "mac": mac,
        "vendor": "yealink",
        "model": model,
        "extension": extension,
        "transport": "udp",
        "label": "Reception",
    })
}

async fn configure_platform(fx: &Fx) {
    let platform = PlatformProvisioning {
        public_url: Some("https://pbx.example.it".to_string()),
        sip_host: Some("sip.example.it".to_string()),
        allow_plain_http: false,
    };
    save_platform(&fx.state.mongo.control(), &platform)
        .await
        .unwrap();
    rebuild_index(&fx.state).await.unwrap();
}

async fn token(fx: &Fx) -> String {
    peek_settings(&fx.acme).await.unwrap().unwrap().token
}

async fn sip_password(fx: &Fx) -> String {
    find_extension(&fx.acme, "101")
        .await
        .unwrap()
        .unwrap()
        .sip_password
}

#[tokio::test]
async fn crud_and_codes() {
    let fx = fixture().await;
    let cookie = writer(&fx).await;

    let created = call(
        &fx,
        Method::POST,
        "/api/v1/phones",
        &cookie,
        Some(phone_body("80:5E:C0:AA:16:01", "T54W", Some("101"))),
    )
    .await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.body);
    assert_eq!(created.json()["mac"], MAC);
    assert_eq!(created.json()["extension"], "101");

    let duplicate = call(
        &fx,
        Method::POST,
        "/api/v1/phones",
        &cookie,
        Some(phone_body("805ec0aa1601", "T54W", None)),
    )
    .await;
    assert_eq!(duplicate.status, StatusCode::CONFLICT);
    assert_eq!(duplicate.json()["error"]["code"], "conflict");

    let full = call(
        &fx,
        Method::POST,
        "/api/v1/phones",
        &cookie,
        Some(phone_body("805ec0aa1602", "T54W", Some("101"))),
    )
    .await;
    assert_eq!(full.status, StatusCode::CONFLICT);
    assert_eq!(full.json()["error"]["message"], full_message("101", 1, 1));

    let wrong_model = call(
        &fx,
        Method::POST,
        "/api/v1/phones",
        &cookie,
        Some(phone_body("805ec0aa1603", "D785", None)),
    )
    .await;
    assert_eq!(wrong_model.status, StatusCode::UNPROCESSABLE_ENTITY);

    let missing = call(
        &fx,
        Method::GET,
        "/api/v1/phones/001122334455",
        &cookie,
        None,
    )
    .await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND);
    let missing = call(
        &fx,
        Method::DELETE,
        "/api/v1/phones/001122334455",
        &cookie,
        None,
    )
    .await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND);

    let list = call(&fx, Method::GET, "/api/v1/phones?limit=200", &cookie, None).await;
    assert_eq!(list.status, StatusCode::OK);
    assert_eq!(list.json()["items"].as_array().unwrap().len(), 1);
    assert_eq!(list.json()["items"][0]["model"], "T54W");

    configure_platform(&fx).await;
    // Le impostazioni (e il token) nascono alla prima lettura, e il token
    // entra subito nell'indice.
    call(&fx, Method::GET, "/api/v1/provisioning", &cookie, None).await;
    let token = token(&fx).await;
    assert_eq!(
        prov_get(&fx, &token, &format!("{MAC_HEX}.cfg")).await,
        StatusCode::OK
    );
    let deleted = call(
        &fx,
        Method::DELETE,
        "/api/v1/phones/80-5E-C0-AA-16-01",
        &cookie,
        None,
    )
    .await;
    assert_eq!(deleted.status, StatusCode::NO_CONTENT);
    assert_eq!(
        prov_get(&fx, &token, &format!("{MAC_HEX}.cfg")).await,
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn mac_is_immutable_on_put() {
    let fx = fixture().await;
    let cookie = writer(&fx).await;
    let created = call(
        &fx,
        Method::POST,
        "/api/v1/phones",
        &cookie,
        Some(phone_body(MAC, "T54W", None)),
    )
    .await;
    assert_eq!(created.status, StatusCode::CREATED);

    // Il MAC nel corpo del `PATCH` è un errore (campo sconosciuto), anche
    // uguale a quello del percorso.
    let other = call(
        &fx,
        Method::PATCH,
        &format!("/api/v1/phones/{MAC_HEX}"),
        &cookie,
        Some(phone_body("805ec0aa1699", "T46U", None)),
    )
    .await;
    assert_eq!(other.status, StatusCode::UNPROCESSABLE_ENTITY);

    // I campi che il `PUT` mandava, senza `mac`.
    let mut body = phone_body(MAC, "T46U", Some("101"));
    body.as_object_mut().unwrap().remove("mac");
    let updated = call(
        &fx,
        Method::PATCH,
        &format!("/api/v1/phones/{MAC_HEX}"),
        &cookie,
        Some(body),
    )
    .await;
    assert_eq!(updated.status, StatusCode::OK, "{}", updated.body);
    assert_eq!(updated.json()["mac"], MAC);
    assert_eq!(updated.json()["model"], "T46U");

    let list = call(&fx, Method::GET, "/api/v1/phones?limit=200", &cookie, None).await;
    let rows = list.json();
    let macs: Vec<&str> = rows["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["mac"].as_str().unwrap())
        .collect();
    assert_eq!(macs, [MAC]);

    let mut body = phone_body("001122334455", "T46U", None);
    body.as_object_mut().unwrap().remove("mac");
    let missing = call(
        &fx,
        Method::PATCH,
        "/api/v1/phones/001122334455",
        &cookie,
        Some(body),
    )
    .await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND);
}

/// Nomi degli avvisi: quelli del pezzo 1 sono stringhe, quelli dei tasti
/// oggetti con `type`.
fn warnings(detail: &Value) -> Vec<String> {
    detail["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|w| {
            w.as_str()
                .or_else(|| w["type"].as_str())
                .unwrap()
                .to_string()
        })
        .collect()
}

#[tokio::test]
async fn detail_has_warnings() {
    let fx = fixture().await;
    let cookie = writer(&fx).await;
    call(
        &fx,
        Method::POST,
        "/api/v1/phones",
        &cookie,
        Some(phone_body(MAC, "T54W", Some("101"))),
    )
    .await;
    let uri = format!("/api/v1/phones/{MAC_HEX}");

    // Piattaforma non configurata, nessuno scaricamento.
    let detail = call(&fx, Method::GET, &uri, &cookie, None).await;
    assert_eq!(detail.status, StatusCode::OK, "{}", detail.body);
    let found = warnings(&detail.json());
    assert!(
        found.contains(&"provisioning_spento".to_string()),
        "{found:?}"
    );
    assert!(found.contains(&"mai_scaricato".to_string()), "{found:?}");

    // Scaricato in HTTP da un IP fuori dalle «Reti ammesse» dell'interno.
    configure_platform(&fx).await;
    set_allowed_networks(&fx.acme, "101", &["10.0.0.0/8".to_string()])
        .await
        .unwrap();
    record_fetch(
        &fx.acme,
        &Mac::parse(MAC).unwrap(),
        &LastFetch {
            at: DateTime::now(),
            ip: "192.0.2.50".to_string(),
            file: format!("{MAC_HEX}.cfg"),
            user_agent: "Yealink SIP-T54W".to_string(),
            scheme: FetchScheme::Http,
        },
    )
    .await
    .unwrap();
    let detail = call(&fx, Method::GET, &uri, &cookie, None).await.json();
    let found = warnings(&detail);
    assert_eq!(
        found,
        [
            "scaricato_in_http".to_string(),
            "fuori_reti_ammesse".to_string()
        ]
    );
    assert_eq!(detail["last_fetch"]["ip"], "192.0.2.50");
    assert_eq!(detail["last_fetch"]["scheme"], "http");
    assert_eq!(detail["last_fetch_ip"], "192.0.2.50");
    assert_eq!(detail["transport"], "udp");

    // Dentro le reti ammesse e in HTTPS: nessun avviso.
    set_allowed_networks(&fx.acme, "101", &["192.0.2.0/24".to_string()])
        .await
        .unwrap();
    record_fetch(
        &fx.acme,
        &Mac::parse(MAC).unwrap(),
        &LastFetch {
            at: DateTime::now(),
            ip: "192.0.2.50".to_string(),
            file: "y000000000096.cfg".to_string(),
            user_agent: "Yealink SIP-T54W".to_string(),
            scheme: FetchScheme::Https,
        },
    )
    .await
    .unwrap();
    let detail = call(&fx, Method::GET, &uri, &cookie, None).await.json();
    assert!(warnings(&detail).is_empty(), "{detail}");
}

#[tokio::test]
async fn preview_masks_password_and_token() {
    let fx = fixture().await;
    let cookie = writer(&fx).await;
    call(
        &fx,
        Method::POST,
        "/api/v1/phones",
        &cookie,
        Some(phone_body(MAC, "T54W", Some("101"))),
    )
    .await;
    configure_platform(&fx).await;
    // Le impostazioni (e il token) nascono alla prima lettura.
    call(&fx, Method::GET, "/api/v1/provisioning", &cookie, None).await;
    let token = token(&fx).await;
    let password = sip_password(&fx).await;

    let preview = call(
        &fx,
        Method::GET,
        &format!("/api/v1/phones/{MAC_HEX}/preview"),
        &cookie,
        None,
    )
    .await;
    assert_eq!(preview.status, StatusCode::OK);
    assert!(preview.content_type.starts_with("text/plain"));
    assert!(!preview.body.contains(&token));
    assert!(!preview.body.contains(&password));
    assert!(preview.body.contains("********"), "{}", preview.body);
    assert!(preview.body.contains("<token>"), "{}", preview.body);
    assert!(preview.body.contains("sip.example.it"));
}

#[tokio::test]
async fn settings_url_only_with_scrittura() {
    let fx = fixture().await;
    let reader = user(&fx, "reader", phones(Level::Lettura)).await;
    let cookie = writer(&fx).await;

    // Spento: niente URL.
    let off = call(&fx, Method::GET, "/api/v1/provisioning", &cookie, None).await;
    assert_eq!(off.status, StatusCode::OK, "{}", off.body);
    assert_eq!(off.json()["enabled"], false);
    assert_eq!(off.json()["url"], Value::Null);

    configure_platform(&fx).await;
    let token = token(&fx).await;
    let full = call(&fx, Method::GET, "/api/v1/provisioning", &cookie, None).await;
    assert_eq!(full.json()["enabled"], true);
    assert_eq!(full.json()["url_masked"], false);
    assert_eq!(
        full.json()["url"],
        format!("https://pbx.example.it/_prov/{token}/")
    );
    assert_eq!(full.json()["resync_min"], 60);
    assert_eq!(full.json()["language"], "it");

    let masked = call(&fx, Method::GET, "/api/v1/provisioning", &reader, None).await;
    assert_eq!(masked.status, StatusCode::OK);
    assert_eq!(masked.json()["url_masked"], true);
    assert_eq!(
        masked.json()["url"],
        "https://pbx.example.it/_prov/********/"
    );
    assert!(!masked.body.contains(&token));

    // Il lettore non salva.
    let body = json!({"sip_host": null, "resync_min": 30, "language": "en", "networks": []});
    let refused = call(
        &fx,
        Method::PATCH,
        "/api/v1/provisioning",
        &reader,
        Some(body.clone()),
    )
    .await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN);
    let saved = call(
        &fx,
        Method::PATCH,
        "/api/v1/provisioning",
        &cookie,
        Some(body),
    )
    .await;
    assert_eq!(saved.status, StatusCode::OK, "{}", saved.body);
    // La risposta porta l'URL con il token: mai in una cache.
    assert_eq!(saved.cache_control, "no-store");
    assert_eq!(full.cache_control, "no-store");
    assert_eq!(saved.json()["resync_min"], 30);
    assert_eq!(saved.json()["language"], "en");
    let invalid = call(
        &fx,
        Method::PATCH,
        "/api/v1/provisioning",
        &cookie,
        Some(json!({"sip_host": null, "resync_min": 5, "language": "it", "networks": []})),
    )
    .await;
    assert_eq!(invalid.status, StatusCode::UNPROCESSABLE_ENTITY);
}

fn tftp_on(fx: &Fx, port: u16) {
    fx.state
        .tftp
        .config
        .send_replace(yggdrasil_telephony::provisioning::tftp::TftpConfig {
            enabled: true,
            port,
            ..Default::default()
        });
}

fn dhcp_row(view: &Value, option: u64, vendor: &str, tftp: bool) -> Value {
    view["dhcp"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| {
            row["option"] == option
                && row["vendors"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|v| v == vendor)
                && row["value"].as_str().unwrap().starts_with("tftp://") == tftp
        })
        .unwrap_or_else(|| panic!("riga {option} {vendor} tftp={tftp}: {view}"))
        .clone()
}

#[tokio::test]
async fn provisioning_view_has_tftp_url_and_dhcp() {
    let fx = fixture().await;
    configure_platform(&fx).await;
    tftp_on(&fx, 6969);
    let cookie = writer(&fx).await;
    // La prima lettura crea le impostazioni (e il token).
    let reply = call(&fx, Method::GET, "/api/v1/provisioning", &cookie, None).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let token = token(&fx).await;
    let view = reply.json();
    assert_eq!(
        view["tftp_url"],
        format!("tftp://sip.example.it:6969/{token}/")
    );
    let https = format!("https://pbx.example.it/_prov/{token}/");
    let snom = dhcp_row(&view, 66, "snom", false);
    assert_eq!(snom["value"], https);
    assert_eq!(snom["assumption"], false);
    let yealink = dhcp_row(&view, 66, "yealink", true);
    assert_eq!(
        yealink["value"],
        format!("tftp://sip.example.it:6969/{token}/")
    );
    assert_eq!(yealink["assumption"], true);
    let gs = view["dhcp"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["option"] == 66 && row["vendors"] == json!(["grandstream"]))
        .unwrap();
    assert_eq!(gs["value"], format!("sip.example.it/{token}"));
    assert_eq!(dhcp_row(&view, 160, "poly", false)["value"], https);
    // La 43 è solo un esempio, senza produttori.
    let tlv = view["dhcp"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["option"] == 43)
        .unwrap();
    assert_eq!(tlv["vendors"], json!([]));
    assert!(!tlv["value"].as_str().unwrap().contains(&token));

    // Porta cambiata e salvataggio: gli URL seguono.
    tftp_on(&fx, 7070);
    let body =
        json!({"sip_host": "lan.example.it", "resync_min": 60, "language": "it", "networks": []});
    let saved = call(
        &fx,
        Method::PATCH,
        "/api/v1/provisioning",
        &cookie,
        Some(body),
    )
    .await;
    assert_eq!(
        saved.json()["tftp_url"],
        format!("tftp://lan.example.it:7070/{token}/")
    );
}

#[tokio::test]
async fn reader_sees_masked_token() {
    let fx = fixture().await;
    configure_platform(&fx).await;
    tftp_on(&fx, 6969);
    let reader = user(&fx, "reader", phones(Level::Lettura)).await;
    let cookie = writer(&fx).await;
    call(&fx, Method::GET, "/api/v1/provisioning", &cookie, None).await;
    let token = token(&fx).await;
    let reply = call(&fx, Method::GET, "/api/v1/provisioning", &reader, None).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let view = reply.json();
    assert_eq!(view["tftp_url"], "tftp://sip.example.it:6969/********/");
    assert_eq!(
        dhcp_row(&view, 66, "yealink", true)["value"],
        "tftp://sip.example.it:6969/********/"
    );
    assert_eq!(
        dhcp_row(&view, 66, "snom", false)["value"],
        "https://pbx.example.it/_prov/********/"
    );
    assert!(!reply.body.contains(&token), "{}", reply.body);
}

#[tokio::test]
async fn tftp_url_null_when_off() {
    let fx = fixture().await;
    let cookie = writer(&fx).await;
    // TFTP acceso con il provisioning spento: nessun URL, guida vuota.
    tftp_on(&fx, 6969);
    let view = call(&fx, Method::GET, "/api/v1/provisioning", &cookie, None)
        .await
        .json();
    assert_eq!(view["tftp_url"], Value::Null);
    assert_eq!(view["dhcp"], json!([]));
    // TFTP spento con il provisioning acceso: nessun URL e nessuna riga TFTP.
    configure_platform(&fx).await;
    fx.state
        .tftp
        .config
        .send_replace(yggdrasil_telephony::provisioning::tftp::TftpConfig::default());
    let view = call(&fx, Method::GET, "/api/v1/provisioning", &cookie, None)
        .await
        .json();
    assert_eq!(view["tftp_url"], Value::Null);
    let rows = view["dhcp"].as_array().unwrap();
    assert!(!rows.is_empty());
    assert!(
        rows.iter()
            .all(|row| !row["value"].as_str().unwrap().starts_with("tftp://"))
    );
}

#[tokio::test]
async fn rotation_endpoint_with_and_without_immediate() {
    let fx = fixture().await;
    let cookie = writer(&fx).await;
    configure_platform(&fx).await;
    call(&fx, Method::GET, "/api/v1/provisioning", &cookie, None).await;
    let first = token(&fx).await;

    // Senza corpo: periodo di grazia.
    let graced = call(
        &fx,
        Method::POST,
        "/api/v1/provisioning/token",
        &cookie,
        None,
    )
    .await;
    assert_eq!(graced.status, StatusCode::OK, "{}", graced.body);
    assert!(graced.json()["previous_until"].is_string());
    let settings = peek_settings(&fx.acme).await.unwrap().unwrap();
    assert_ne!(settings.token, first);
    assert_eq!(settings.previous_token.as_deref(), Some(first.as_str()));
    assert!(graced.body.contains(&settings.token));

    // Immediata: il precedente sparisce.
    let immediate = call(
        &fx,
        Method::POST,
        "/api/v1/provisioning/token",
        &cookie,
        Some(json!({"immediate": true})),
    )
    .await;
    assert_eq!(immediate.status, StatusCode::OK);
    assert_eq!(immediate.json()["previous_until"], Value::Null);
    let settings = peek_settings(&fx.acme).await.unwrap().unwrap();
    assert_eq!(settings.previous_token, None);
}

/// Subito dopo la rotazione l'indice ha il token nuovo, senza aspettare il
/// giro di 60 s.
#[tokio::test]
async fn rotation_updates_the_index_at_once() {
    let fx = fixture().await;
    let cookie = writer(&fx).await;
    call(
        &fx,
        Method::POST,
        "/api/v1/phones",
        &cookie,
        Some(phone_body(MAC, "T54W", Some("101"))),
    )
    .await;
    configure_platform(&fx).await;
    let rotated = call(
        &fx,
        Method::POST,
        "/api/v1/provisioning/token",
        &cookie,
        Some(json!({"immediate": true})),
    )
    .await;
    assert_eq!(rotated.status, StatusCode::OK);
    let token = token(&fx).await;
    let file = format!("{MAC_HEX}.cfg");
    assert_eq!(prov_get(&fx, &token, &file).await, StatusCode::OK);
    assert_eq!(
        prov_get(&fx, &"Z".repeat(32), &file).await,
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn unknown_list_and_delete() {
    let fx = fixture().await;
    let cookie = writer(&fx).await;
    note_unknown(
        &fx.acme,
        &Mac::parse("805ec0aa1699").unwrap(),
        "192.0.2.9",
        "805ec0aa1699.cfg",
        "Yealink SIP-T46U 66.86.0.15",
        DateTime::now(),
    )
    .await
    .unwrap();
    let list = call(
        &fx,
        Method::GET,
        "/api/v1/provisioning/unknown",
        &cookie,
        None,
    )
    .await;
    assert_eq!(list.status, StatusCode::OK, "{}", list.body);
    let rows = list.json()["items"].clone();
    assert_eq!(rows[0]["mac"], "80:5e:c0:aa:16:99");
    assert_eq!(rows[0]["vendor_hint"], "yealink");
    assert_eq!(rows[0]["model_hint"], "T46U");
    assert_eq!(rows[0]["ip"], "192.0.2.9");
    assert_eq!(rows[0]["count"], 1);

    let deleted = call(
        &fx,
        Method::DELETE,
        "/api/v1/provisioning/unknown/805ec0aa1699",
        &cookie,
        None,
    )
    .await;
    assert_eq!(deleted.status, StatusCode::NO_CONTENT);
    let again = call(
        &fx,
        Method::DELETE,
        "/api/v1/provisioning/unknown/805ec0aa1699",
        &cookie,
        None,
    )
    .await;
    assert_eq!(again.status, StatusCode::NOT_FOUND);
    let list = call(
        &fx,
        Method::GET,
        "/api/v1/provisioning/unknown",
        &cookie,
        None,
    )
    .await;
    assert_eq!(list.json()["items"].as_array().unwrap().len(), 0);
}

const TENANT_ROUTES: [(&str, &str); 25] = [
    ("GET", "/api/v1/phones"),
    ("GET", "/api/v1/phone-models"),
    ("GET", "/api/v1/phones/805ec0aa1601/keys"),
    ("PUT", "/api/v1/phones/805ec0aa1601/keys"),
    ("GET", "/api/v1/phone-templates"),
    ("GET", "/api/v1/phone-templates/yealink/T54W"),
    ("PUT", "/api/v1/phone-templates/yealink/T54W"),
    ("DELETE", "/api/v1/phone-templates/yealink/T54W"),
    ("POST", "/api/v1/phones"),
    ("GET", "/api/v1/phones/805ec0aa1601"),
    ("PATCH", "/api/v1/phones/805ec0aa1601"),
    ("DELETE", "/api/v1/phones/805ec0aa1601"),
    ("GET", "/api/v1/phones/805ec0aa1601/preview"),
    ("GET", "/api/v1/provisioning"),
    ("PATCH", "/api/v1/provisioning"),
    ("POST", "/api/v1/provisioning/token"),
    ("GET", "/api/v1/provisioning/unknown"),
    ("DELETE", "/api/v1/provisioning/unknown/805ec0aa1601"),
    ("GET", "/api/v1/phone-files"),
    ("GET", "/api/v1/phone-files/yealink/T54W"),
    ("PUT", "/api/v1/phone-files/yealink/T54W"),
    ("DELETE", "/api/v1/phone-files/yealink/T54W"),
    ("POST", "/api/v1/phone-files/yealink/T54W/preview"),
    ("GET", "/api/v1/firmware"),
    ("PUT", "/api/v1/firmware/yealink/T54W"),
];

#[tokio::test]
async fn permissions() {
    let fx = fixture().await;
    let none = user(
        &fx,
        "nobody",
        vec![GrantEntry {
            module: Module::Extensions,
            level: Level::Scrittura,
        }],
    )
    .await;
    let list_only = user(&fx, "lister", phones(Level::Elenco)).await;
    for (method, uri) in TENANT_ROUTES {
        let method: Method = method.parse().unwrap();
        let body = (method == Method::POST || method == Method::PUT || method == Method::PATCH)
            .then(|| phone_body(MAC, "T54W", None));
        let reply = call(&fx, method.clone(), uri, &none, body.clone()).await;
        assert_eq!(reply.status, StatusCode::FORBIDDEN, "{method} {uri}");
        let reply = call(&fx, method.clone(), uri, &list_only, body).await;
        if method == Method::GET && (uri == "/api/v1/phones" || uri == "/api/v1/phone-models") {
            assert_eq!(reply.status, StatusCode::OK, "{uri}");
        } else {
            assert_eq!(reply.status, StatusCode::FORBIDDEN, "{method} {uri}");
        }
    }

    // `Lettura`: l'elenco dei file personalizzati e i firmware sì; la
    // sorgente, l'anteprima dei template e le scritture no (spec §12).
    let reader = user(&fx, "reader", phones(Level::Lettura)).await;
    for (method, uri, expected) in [
        (Method::GET, "/api/v1/phone-files", StatusCode::OK),
        (Method::GET, "/api/v1/firmware", StatusCode::OK),
        (
            Method::GET,
            "/api/v1/phone-files/yealink/T54W",
            StatusCode::FORBIDDEN,
        ),
        (
            Method::PUT,
            "/api/v1/phone-files/yealink/T54W",
            StatusCode::FORBIDDEN,
        ),
        (
            Method::DELETE,
            "/api/v1/phone-files/yealink/T54W",
            StatusCode::FORBIDDEN,
        ),
        (
            Method::POST,
            "/api/v1/phone-files/yealink/T54W/preview",
            StatusCode::FORBIDDEN,
        ),
        (
            Method::PUT,
            "/api/v1/firmware/yealink/T54W",
            StatusCode::FORBIDDEN,
        ),
    ] {
        let body = (method == Method::POST || method == Method::PUT)
            .then(|| json!({"mode": "extra", "source": "a.b = 1\n", "type": "off"}));
        let reply = call(&fx, method.clone(), uri, &reader, body).await;
        assert_eq!(reply.status, expected, "{method} {uri}: {}", reply.body);
    }
}

#[tokio::test]
async fn audit_entries_never_contain_tokens_or_passwords() {
    let fx = fixture().await;
    let cookie = writer(&fx).await;
    configure_platform(&fx).await;
    call(
        &fx,
        Method::POST,
        "/api/v1/phones",
        &cookie,
        Some(phone_body(MAC, "T54W", Some("101"))),
    )
    .await;
    let mut body = phone_body(MAC, "T46U", Some("101"));
    body.as_object_mut().unwrap().remove("mac");
    call(
        &fx,
        Method::PATCH,
        &format!("/api/v1/phones/{MAC_HEX}"),
        &cookie,
        Some(body),
    )
    .await;
    call(
        &fx,
        Method::PATCH,
        "/api/v1/provisioning",
        &cookie,
        Some(json!({"sip_host": null, "resync_min": 60, "language": "it", "networks": []})),
    )
    .await;
    let first = token(&fx).await;
    call(
        &fx,
        Method::POST,
        "/api/v1/provisioning/token",
        &cookie,
        None,
    )
    .await;
    let second = token(&fx).await;
    call(
        &fx,
        Method::POST,
        "/api/v1/provisioning/token",
        &cookie,
        Some(json!({"immediate": true})),
    )
    .await;
    let third = token(&fx).await;
    note_unknown(
        &fx.acme,
        &Mac::parse("805ec0aa1699").unwrap(),
        "192.0.2.9",
        "805ec0aa1699.cfg",
        "",
        DateTime::now(),
    )
    .await
    .unwrap();
    call(
        &fx,
        Method::DELETE,
        "/api/v1/provisioning/unknown/805ec0aa1699",
        &cookie,
        None,
    )
    .await;
    call(
        &fx,
        Method::DELETE,
        &format!("/api/v1/phones/{MAC_HEX}"),
        &cookie,
        None,
    )
    .await;
    let password = sip_password(&fx).await;

    let entries = audit::list(&fx.acme).await.unwrap();
    let pairs: Vec<(String, String)> = entries
        .iter()
        .map(|e| (e.action.clone(), e.subject.clone()))
        .collect();
    let expected: Vec<(String, String)> = [
        (audit::PHONE_CREATE, MAC),
        (audit::PHONE_UPDATE, MAC),
        (audit::PROVISIONING_SETTINGS, "impostazioni"),
        (audit::PROVISIONING_TOKEN_ROTATE, "grazia 7 giorni"),
        (audit::PROVISIONING_TOKEN_ROTATE, "immediata"),
        (audit::PROVISIONING_UNKNOWN_DELETE, "80:5e:c0:aa:16:99"),
        (audit::PHONE_DELETE, MAC),
    ]
    .into_iter()
    .map(|(a, s)| (a.to_string(), s.to_string()))
    .collect();
    assert_eq!(pairs, expected);
    assert_eq!(audit::PHONE_CREATE, "phone.create");
    assert_eq!(audit::PHONE_UPDATE, "phone.update");
    assert_eq!(audit::PHONE_DELETE, "phone.delete");
    assert_eq!(audit::PROVISIONING_SETTINGS, "provisioning.settings");
    assert_eq!(
        audit::PROVISIONING_TOKEN_ROTATE,
        "provisioning.token.rotate"
    );
    assert_eq!(
        audit::PROVISIONING_UNKNOWN_DELETE,
        "provisioning.unknown.delete"
    );
    assert!(entries.iter().all(|e| e.user == "admin"));
    let dump = format!("{entries:?}");
    for secret in [&first, &second, &third, &password] {
        assert!(!dump.contains(secret.as_str()));
    }
}

#[tokio::test]
async fn platform_settings_validation_and_audit() {
    let fx = fixture().await;
    let (cookie, admin_id) = platform_cookie(&fx).await;
    let tenant_cookie = writer(&fx).await;

    // Senza sessione di piattaforma: 401.
    let refused = call(
        &fx,
        Method::GET,
        "/api/v1/platform/provisioning",
        &tenant_cookie,
        None,
    )
    .await;
    assert_eq!(refused.status, StatusCode::UNAUTHORIZED);

    let empty = call(
        &fx,
        Method::GET,
        "/api/v1/platform/provisioning",
        &cookie,
        None,
    )
    .await;
    assert_eq!(empty.status, StatusCode::OK, "{}", empty.body);
    assert_eq!(empty.json()["allow_plain_http"], false);
    assert_eq!(empty.json()["public_url"], Value::Null);

    let invalid = call(
        &fx,
        Method::PATCH,
        "/api/v1/platform/provisioning",
        &cookie,
        Some(json!({"public_url": "https://x/percorso", "sip_host": null, "allow_plain_http": false})),
    )
    .await;
    assert_eq!(invalid.status, StatusCode::UNPROCESSABLE_ENTITY);

    let saved = call(
        &fx,
        Method::PATCH,
        "/api/v1/platform/provisioning",
        &cookie,
        Some(json!({
            "public_url": "https://pbx.example.it",
            "sip_host": "sip.example.it",
            "allow_plain_http": false,
        })),
    )
    .await;
    assert_eq!(saved.status, StatusCode::OK, "{}", saved.body);
    assert_eq!(saved.json()["public_url"], "https://pbx.example.it");
    // Il servizio aggiorna subito le impostazioni in memoria.
    assert_eq!(
        fx.state.provisioning.platform().sip_host.as_deref(),
        Some("sip.example.it")
    );

    let entries = platform_audit::list(&fx.state.mongo.control())
        .await
        .unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].action, "provisioning.settings.set");
    assert_eq!(
        platform_audit::PROVISIONING_SETTINGS_SET,
        "provisioning.settings.set"
    );
    assert_eq!(entries[0].subject, "public_url, sip_host");
    assert_eq!(entries[0].user, admin_id);
    assert_eq!(entries[0].ip.as_deref(), Some(OWN_IP));
}

/// Ogni rotta v1 dei telefoni ha la sua `PermissionDeclaration` del modulo
/// `Phones` con il livello del §10.1 della spec del pezzo 1.
#[test]
fn every_phone_route_declares_its_permission() {
    for (route, level) in [
        ("GET /api/v1/phones", Level::Elenco),
        ("GET /api/v1/phone-models", Level::Elenco),
        ("GET /api/v1/phones/{mac}/keys", Level::Lettura),
        ("PUT /api/v1/phones/{mac}/keys", Level::Scrittura),
        ("GET /api/v1/phone-templates", Level::Lettura),
        (
            "GET /api/v1/phone-templates/{vendor}/{model}",
            Level::Lettura,
        ),
        (
            "PUT /api/v1/phone-templates/{vendor}/{model}",
            Level::Scrittura,
        ),
        (
            "DELETE /api/v1/phone-templates/{vendor}/{model}",
            Level::Scrittura,
        ),
        ("POST /api/v1/phones", Level::Scrittura),
        ("GET /api/v1/phones/{mac}", Level::Lettura),
        ("PATCH /api/v1/phones/{mac}", Level::Scrittura),
        ("DELETE /api/v1/phones/{mac}", Level::Scrittura),
        ("GET /api/v1/phones/{mac}/preview", Level::Lettura),
        ("GET /api/v1/provisioning", Level::Lettura),
        ("PATCH /api/v1/provisioning", Level::Scrittura),
        ("POST /api/v1/provisioning/token", Level::Scrittura),
        ("GET /api/v1/provisioning/unknown", Level::Lettura),
        (
            "DELETE /api/v1/provisioning/unknown/{mac}",
            Level::Scrittura,
        ),
        ("GET /api/v1/phone-files", Level::Lettura),
        ("GET /api/v1/phone-files/{vendor}/{model}", Level::Scrittura),
        ("PUT /api/v1/phone-files/{vendor}/{model}", Level::Scrittura),
        (
            "DELETE /api/v1/phone-files/{vendor}/{model}",
            Level::Scrittura,
        ),
        (
            "POST /api/v1/phone-files/{vendor}/{model}/preview",
            Level::Scrittura,
        ),
        ("GET /api/v1/firmware", Level::Lettura),
        ("PUT /api/v1/firmware/{vendor}/{model}", Level::Scrittura),
    ] {
        let declaration = inventory::iter::<PermissionDeclaration>()
            .find(|declaration| declaration.route == route)
            .unwrap_or_else(|| panic!("nessuna PermissionDeclaration per {route}"));
        assert_eq!(declaration.module, Module::Phones, "{route}");
        assert_eq!(declaration.level, level, "{route}");
    }
}

// ------------------------------------------------ pezzo 2 (Task 12) ----

const W70B_MAC: &str = "80:5e:c0:00:00:70";
const W70B_HEX: &str = "805ec0000070";

async fn more_extensions(fx: &Fx, numbers: &[&str]) {
    for number in numbers {
        create_extension(&fx.acme, number, &format!("Interno {number}"), "acme")
            .await
            .unwrap();
    }
}

async fn reader(fx: &Fx) -> String {
    user(fx, "reader", phones(Level::Lettura)).await
}

fn blf(index: u16, extension: &str) -> Value {
    json!({"module": 0, "index": index, "kind": {"type": "blf", "extension": extension}})
}

#[tokio::test]
async fn models_endpoint_lists_the_catalog() {
    let fx = fixture().await;
    let lister = user(&fx, "lister", phones(Level::Elenco)).await;
    let reply = call(
        &fx,
        Method::GET,
        "/api/v1/phone-models?limit=200",
        &lister,
        None,
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let models = reply.json();
    let models = models["items"].as_array().unwrap();
    assert_eq!(
        models.len(),
        yggdrasil_telephony::provisioning::MODELS.len()
    );
    let t54w = models
        .iter()
        .find(|m| m["vendor"] == "yealink" && m["model"] == "T54W")
        .unwrap();
    assert_eq!(t54w["kind"], "desk");
    assert_eq!(t54w["lines"], 16);
    assert_eq!(t54w["keys"], 27);
    assert_eq!(
        t54w["expansion"],
        json!({"name": "EXP50", "keys": 60, "max_modules": 3})
    );
    let w70b = models.iter().find(|m| m["model"] == "W70B").unwrap();
    assert_eq!(w70b["kind"], "dect_base");
    assert_eq!(w70b["expansion"], Value::Null);
    assert!(models.iter().any(|m| m["vendor"] == "gigaset"));
}

#[tokio::test]
async fn create_with_extra_lines_and_codes() {
    let fx = fixture().await;
    let cookie = writer(&fx).await;
    more_extensions(&fx, &["102", "103"]).await;

    let mut body = phone_body(W70B_MAC, "W70B", Some("101"));
    body["extra_lines"] = json!([{"line": 2, "extension": "102"}]);
    let created = call(&fx, Method::POST, "/api/v1/phones", &cookie, Some(body)).await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.body);
    assert_eq!(
        created.json()["extra_lines"],
        json!([{"line": 2, "extension": "102"}])
    );
    assert_eq!(created.json()["expansion_modules"], 0);

    // 102 è già sulla linea 2 della base: un altro telefono non ci sta.
    let full = call(
        &fx,
        Method::POST,
        "/api/v1/phones",
        &cookie,
        Some(phone_body("805ec0aa1602", "T54W", Some("102"))),
    )
    .await;
    assert_eq!(full.status, StatusCode::CONFLICT);
    assert_eq!(full.json()["error"]["message"], full_message("102", 1, 1));

    // Linea oltre il modello.
    let mut body = phone_body("805ec0aa1603", "T31G", None);
    body["extra_lines"] = json!([{"line": 3, "extension": "103"}]);
    let reply = call(&fx, Method::POST, "/api/v1/phones", &cookie, Some(body)).await;
    assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(reply.body.contains("linea 3"), "{}", reply.body);

    // Moduli oltre il massimo.
    let mut body = phone_body("805ec0aa1604", "T54W", None);
    body["expansion_modules"] = json!(4);
    let reply = call(&fx, Method::POST, "/api/v1/phones", &cookie, Some(body)).await;
    assert_eq!(
        reply.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{}",
        reply.body
    );

    // Tasti su una base DECT.
    let reply = call(
        &fx,
        Method::PUT,
        &format!("/api/v1/phones/{W70B_HEX}/keys"),
        &cookie,
        Some(json!({"mode": "custom", "keys": [blf(1, "103")]})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
    let errors = reply.json()["error"]["rows"].clone();
    assert_eq!(errors[0]["module"], 0);
    assert_eq!(errors[0]["index"], 1);
    assert!(
        errors[0]["message"].as_str().unwrap().contains("DECT"),
        "{errors}"
    );
}

#[tokio::test]
async fn put_without_new_fields_keeps_them() {
    let fx = fixture().await;
    let cookie = writer(&fx).await;
    more_extensions(&fx, &["102"]).await;
    let mut body = phone_body(MAC, "T54W", Some("101"));
    body["extra_lines"] = json!([{"line": 2, "extension": "102"}]);
    body["expansion_modules"] = json!(2);
    body["overrides"] = json!({"time_format": "h12", "ringtone": "ring3"});
    let created = call(&fx, Method::POST, "/api/v1/phones", &cookie, Some(body)).await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.body);

    // `PATCH` con i campi che il `PUT` mandava, senza quelli nuovi.
    let mut body = phone_body(MAC, "T54W", Some("101"));
    body.as_object_mut().unwrap().remove("mac");
    body["label"] = json!("Magazzino");
    let uri = format!("/api/v1/phones/{MAC_HEX}");
    let updated = call(&fx, Method::PATCH, &uri, &cookie, Some(body)).await;
    assert_eq!(updated.status, StatusCode::OK, "{}", updated.body);
    let detail = call(&fx, Method::GET, &uri, &cookie, None).await.json();
    assert_eq!(detail["label"], "Magazzino");
    assert_eq!(
        detail["extra_lines"],
        json!([{"line": 2, "extension": "102"}])
    );
    assert_eq!(detail["expansion_modules"], 2);
    assert_eq!(detail["overrides"]["time_format"], "h12");
    assert_eq!(detail["overrides"]["ringtone"], "ring3");

    // Un campo presente, anche vuoto, sostituisce.
    let mut body = phone_body(MAC, "T54W", Some("101"));
    body.as_object_mut().unwrap().remove("mac");
    body["extra_lines"] = json!([]);
    call(&fx, Method::PATCH, &uri, &cookie, Some(body)).await;
    let detail = call(&fx, Method::GET, &uri, &cookie, None).await.json();
    assert_eq!(detail["extra_lines"], json!([]));
    assert_eq!(detail["expansion_modules"], 2);

    // Impostazioni del tenant.
    let reply = call(
        &fx,
        Method::PATCH,
        "/api/v1/provisioning",
        &cookie,
        Some(
            json!({"sip_host": null, "resync_min": 60, "language": "it", "networks": [],
            "timezone": "Europe/London", "time_format": "h24", "ringtone": "ring2"}),
        ),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.cache_control, "no-store");
    let reply = call(
        &fx,
        Method::PATCH,
        "/api/v1/provisioning",
        &cookie,
        Some(json!({"sip_host": null, "resync_min": 90, "language": "en", "networks": []})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let view = call(&fx, Method::GET, "/api/v1/provisioning", &cookie, None)
        .await
        .json();
    assert_eq!(view["resync_min"], 90);
    assert_eq!(view["timezone"], "Europe/London");
    assert_eq!(view["time_format"], "h24");
    assert_eq!(view["ringtone"], "ring2");
    // Fuso vuoto: torna a quello del tenant.
    call(
        &fx,
        Method::PATCH,
        "/api/v1/provisioning",
        &cookie,
        Some(
            json!({"sip_host": null, "resync_min": 90, "language": "en", "networks": [],
            "timezone": ""}),
        ),
    )
    .await;
    let view = call(&fx, Method::GET, "/api/v1/provisioning", &cookie, None)
        .await
        .json();
    assert_eq!(view["timezone"], Value::Null);
    let reply = call(
        &fx,
        Method::PATCH,
        "/api/v1/provisioning",
        &cookie,
        Some(
            json!({"sip_host": null, "resync_min": 90, "language": "en", "networks": [],
            "timezone": "Marte/Base"}),
        ),
    )
    .await;
    assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
}

#[tokio::test]
async fn keys_inherit_custom_and_validation_errors_by_position() {
    let fx = fixture().await;
    let cookie = writer(&fx).await;
    call(
        &fx,
        Method::POST,
        "/api/v1/phones",
        &cookie,
        Some(phone_body(MAC, "T54W", Some("101"))),
    )
    .await;
    let uri = format!("/api/v1/phones/{MAC_HEX}/keys");

    let view = call(&fx, Method::GET, &uri, &cookie, None).await;
    assert_eq!(view.status, StatusCode::OK, "{}", view.body);
    assert_eq!(
        view.json(),
        json!({"mode": "inherit", "keys": [], "effective": [], "warnings": []})
    );

    let reply = call(
        &fx,
        Method::PUT,
        "/api/v1/phone-templates/yealink/T54W",
        &cookie,
        Some(json!({"keys": [blf(1, "101")]})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let view = call(&fx, Method::GET, &uri, &cookie, None).await.json();
    assert_eq!(view["mode"], "inherit");
    assert_eq!(view["keys"][0]["kind"]["extension"], "101");
    assert_eq!(view["effective"][0]["action"]["type"], "blf");
    assert_eq!(view["effective"][0]["label"], "Mario Rossi");

    let reply = call(
        &fx,
        Method::PUT,
        &uri,
        &cookie,
        Some(json!({"mode": "custom", "keys": [
            {"module": 0, "index": 2, "kind": {"type": "speed_dial", "number": "333"}, "label": "  Bar  "}
        ]})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let view = reply.json();
    assert_eq!(view["mode"], "custom");
    assert_eq!(view["keys"][0]["label"], "Bar");
    assert_eq!(view["effective"].as_array().unwrap().len(), 1);
    assert_eq!(view["effective"][0]["index"], 2);

    let reply = call(
        &fx,
        Method::PUT,
        &uri,
        &cookie,
        Some(json!({"mode": "custom", "keys": [
            {"module": 0, "index": 99, "kind": {"type": "line", "line": 1}},
            blf(3, "999"),
            {"module": 1, "index": 1, "kind": {"type": "line", "line": 1}},
        ]})),
    )
    .await;
    assert_eq!(
        reply.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{}",
        reply.body
    );
    let errors = reply.json()["error"]["rows"].as_array().unwrap().clone();
    let positions: Vec<(u64, u64)> = errors
        .iter()
        .map(|e| (e["module"].as_u64().unwrap(), e["index"].as_u64().unwrap()))
        .collect();
    assert_eq!(positions, [(0, 99), (0, 3), (1, 1)]);
    assert!(errors[1]["message"].as_str().unwrap().contains("999"));
    // I tasti salvati non cambiano.
    let view = call(&fx, Method::GET, &uri, &cookie, None).await.json();
    assert_eq!(view["keys"][0]["index"], 2);

    let reply = call(
        &fx,
        Method::PUT,
        &uri,
        &cookie,
        Some(json!({"mode": "custom"})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);

    let reply = call(
        &fx,
        Method::PUT,
        &uri,
        &cookie,
        Some(json!({"mode": "inherit"})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.json()["mode"], "inherit");
    assert_eq!(reply.json()["keys"][0]["index"], 1);

    let missing = call(
        &fx,
        Method::GET,
        "/api/v1/phones/805ec0aa1699/keys",
        &cookie,
        None,
    )
    .await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn templates_crud_permissions_and_dect_refused() {
    let fx = fixture().await;
    let cookie = writer(&fx).await;
    let reader = reader(&fx).await;
    call(
        &fx,
        Method::POST,
        "/api/v1/phones",
        &cookie,
        Some(phone_body(MAC, "T54W", Some("101"))),
    )
    .await;
    let uri = "/api/v1/phone-templates/yealink/T54W";

    assert_eq!(
        call(&fx, Method::GET, uri, &cookie, None).await.status,
        StatusCode::NOT_FOUND
    );
    let reply = call(
        &fx,
        Method::PUT,
        uri,
        &cookie,
        Some(json!({"keys": [blf(1, "101"), {"module": 3, "index": 60, "kind": {"type": "park", "slot": 1}}]})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(reply.json()["error"]["rows"][0]["module"], 3);

    let reply = call(
        &fx,
        Method::PUT,
        uri,
        &cookie,
        Some(json!({"keys": [blf(1, "101"), {"module": 3, "index": 60, "kind": {"type": "service", "code": "voicemail"}}]})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.json()["keys"].as_array().unwrap().len(), 2);

    let list = call(
        &fx,
        Method::GET,
        "/api/v1/phone-templates?limit=200",
        &reader,
        None,
    )
    .await;
    assert_eq!(list.status, StatusCode::OK, "{}", list.body);
    assert_eq!(
        list.json()["items"],
        json!([{"vendor": "yealink", "model": "T54W", "keys": 2, "phones": 1}])
    );
    let one = call(&fx, Method::GET, uri, &reader, None).await;
    assert_eq!(one.status, StatusCode::OK);
    assert_eq!(one.json()["keys"][1]["kind"]["code"], "voicemail");

    // Lettura non scrive.
    assert_eq!(
        call(&fx, Method::PUT, uri, &reader, Some(json!({"keys": []})))
            .await
            .status,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        call(&fx, Method::DELETE, uri, &reader, None).await.status,
        StatusCode::FORBIDDEN
    );

    // DECT e modelli fuori catalogo.
    for bad in [
        "/api/v1/phone-templates/yealink/W70B",
        "/api/v1/phone-templates/yealink/NOPE",
        "/api/v1/phone-templates/acme/T54W",
    ] {
        let reply = call(&fx, Method::PUT, bad, &cookie, Some(json!({"keys": []}))).await;
        assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY, "{bad}");
    }
    assert_eq!(
        call(
            &fx,
            Method::GET,
            "/api/v1/phone-templates/acme/T54W",
            &cookie,
            None
        )
        .await
        .status,
        StatusCode::NOT_FOUND
    );

    let deleted = call(&fx, Method::DELETE, uri, &cookie, None).await;
    assert_eq!(deleted.status, StatusCode::NO_CONTENT);
    assert_eq!(
        call(&fx, Method::DELETE, uri, &cookie, None).await.status,
        StatusCode::NOT_FOUND
    );
    // Il telefono `inherit` torna senza tasti gestiti.
    let detail = call(
        &fx,
        Method::GET,
        &format!("/api/v1/phones/{MAC_HEX}"),
        &cookie,
        None,
    )
    .await
    .json();
    assert_eq!(detail["keys_source"], "none");
}

#[tokio::test]
async fn detail_shows_effective_settings_source_and_new_warnings() {
    let fx = fixture().await;
    let cookie = writer(&fx).await;
    more_extensions(&fx, &["102"]).await;
    let mut body = phone_body(MAC, "T54W", Some("101"));
    body["overrides"] = json!({"language": "en"});
    call(&fx, Method::POST, "/api/v1/phones", &cookie, Some(body)).await;
    let uri = format!("/api/v1/phones/{MAC_HEX}");

    let detail = call(&fx, Method::GET, &uri, &cookie, None).await.json();
    assert_eq!(detail["keys_source"], "none");
    assert_eq!(detail["effective"]["language"], "en");
    assert_eq!(detail["effective"]["time_format"], Value::Null);
    assert_eq!(detail["effective"]["ringtone"], "default");
    assert!(detail["effective"]["timezone"].is_string(), "{detail}");

    let reply = call(
        &fx,
        Method::PUT,
        &format!("{uri}/keys"),
        &cookie,
        Some(json!({"mode": "custom", "keys": [
            {"module": 0, "index": 1, "kind": {"type": "line", "line": 2}},
            blf(2, "102"),
            {"module": 1, "index": 1, "kind": {"type": "service", "code": "voicemail"}},
            {"module": 0, "index": 3, "kind": {"type": "service", "code": "queue_pause"}},
        ]})),
    )
    .await;
    // Il modulo 1 non è montato: per il telefono è un errore.
    assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
    let reply = call(
        &fx,
        Method::PUT,
        &format!("{uri}/keys"),
        &cookie,
        Some(json!({"mode": "custom", "keys": [
            {"module": 0, "index": 1, "kind": {"type": "line", "line": 2}},
            blf(2, "102"),
            {"module": 0, "index": 3, "kind": {"type": "service", "code": "queue_pause"}},
        ]})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    fx.acme
        .collection::<Document>("extensions")
        .delete_one(doc! { "_id": "102" })
        .await
        .unwrap();

    let detail = call(&fx, Method::GET, &uri, &cookie, None).await.json();
    assert_eq!(detail["keys_source"], "custom");
    let list = detail["warnings"].as_array().unwrap();
    assert!(
        list.contains(&json!({"type": "linea_senza_interno", "index": 1, "line": 2})),
        "{list:?}"
    );
    assert!(
        list.contains(&json!({"type": "codice_coda_senza_code", "index": 3})),
        "{list:?}"
    );
    let orphan = list
        .iter()
        .find(|w| w["type"] == "tasto_orfano")
        .unwrap_or_else(|| panic!("{list:?}"));
    assert_eq!(orphan["module"], 0);
    assert_eq!(orphan["index"], 2);
    assert!(orphan["reason"].is_string());
    // Gli avvisi del pezzo 1 restano stringhe.
    assert!(list.contains(&json!("mai_scaricato")), "{list:?}");
}

#[tokio::test]
async fn audit_has_keys_and_template_actions_without_secrets() {
    let fx = fixture().await;
    let cookie = writer(&fx).await;
    configure_platform(&fx).await;
    call(
        &fx,
        Method::POST,
        "/api/v1/phones",
        &cookie,
        Some(phone_body(MAC, "T54W", Some("101"))),
    )
    .await;
    let keys = format!("/api/v1/phones/{MAC_HEX}/keys");
    let template = "/api/v1/phone-templates/yealink/T54W";
    for (method, uri, body) in [
        (
            Method::PUT,
            keys.as_str(),
            Some(json!({"mode": "custom", "keys": [blf(1, "101")]})),
        ),
        (Method::PUT, keys.as_str(), Some(json!({"mode": "inherit"}))),
        (
            Method::PUT,
            template,
            Some(json!({"keys": [blf(1, "101")]})),
        ),
        (Method::DELETE, template, None),
    ] {
        let reply = call(&fx, method.clone(), uri, &cookie, body).await;
        assert!(reply.status.is_success(), "{method} {uri}: {}", reply.body);
    }
    // Un salvataggio rifiutato non va nell'audit.
    call(
        &fx,
        Method::PUT,
        &keys,
        &cookie,
        Some(json!({"mode": "custom", "keys": [blf(1, "999")]})),
    )
    .await;

    let entries = audit::list(&fx.acme).await.unwrap();
    let pairs: Vec<(String, String)> = entries
        .iter()
        .filter(|e| e.action != audit::PHONE_CREATE)
        .map(|e| (e.action.clone(), e.subject.clone()))
        .collect();
    assert_eq!(
        pairs,
        [
            ("phone.keys".to_string(), format!("{MAC} propri")),
            ("phone.keys".to_string(), format!("{MAC} modello")),
            ("phone_template.set".to_string(), "yealink/T54W".to_string()),
            (
                "phone_template.delete".to_string(),
                "yealink/T54W".to_string()
            ),
        ]
    );
    assert_eq!(audit::PHONE_KEYS, "phone.keys");
    assert_eq!(audit::PHONE_TEMPLATE_SET, "phone_template.set");
    assert_eq!(audit::PHONE_TEMPLATE_DELETE, "phone_template.delete");
    let dump = format!("{entries:?}");
    assert!(!dump.contains(&token(&fx).await));
    assert!(!dump.contains(&sip_password(&fx).await));
}

#[tokio::test]
async fn reader_reads_keys_but_cannot_write_them() {
    let fx = fixture().await;
    let cookie = writer(&fx).await;
    let reader = reader(&fx).await;
    call(
        &fx,
        Method::POST,
        "/api/v1/phones",
        &cookie,
        Some(phone_body(MAC, "T54W", Some("101"))),
    )
    .await;
    let uri = format!("/api/v1/phones/{MAC_HEX}/keys");
    assert_eq!(
        call(&fx, Method::GET, &uri, &reader, None).await.status,
        StatusCode::OK
    );
    assert_eq!(
        call(&fx, Method::GET, "/api/v1/phone-models", &reader, None)
            .await
            .status,
        StatusCode::OK
    );
    assert_eq!(
        call(
            &fx,
            Method::PUT,
            &uri,
            &reader,
            Some(json!({"mode": "inherit"}))
        )
        .await
        .status,
        StatusCode::FORBIDDEN
    );
}

// ------------------------------------------- pezzo 3 (Task 7): tenant ----

use sha2::Digest;
use yggdrasil_telephony::provisioning::file_templates::{
    get_firmware_choices, set_firmware_choice,
};
use yggdrasil_telephony::provisioning::firmware_store::{
    insert_firmware, list_firmware, set_default,
};
use yggdrasil_telephony::provisioning::{FirmwareChoice, FirmwareEntry, Vendor, find_model};

/// Voce della libreria (senza file sul disco), con il predefinito di
/// piattaforma per i suoi modelli se `default`.
async fn library_entry(
    fx: &Fx,
    vendor: Vendor,
    models: &[&str],
    version: &str,
    default: bool,
) -> FirmwareEntry {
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
    let control = fx.state.mongo.control();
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
    entry
}

/// Corpo di un file della rotta pubblica.
async fn prov_body(fx: &Fx, token: &str, file: &str) -> Vec<u8> {
    let mut request = Request::builder()
        .uri(format!("/_prov/{token}/{file}"))
        .body(Body::empty())
        .unwrap();
    request
        .extensions_mut()
        .insert(ClientAddr("203.0.113.10".parse::<IpAddr>().unwrap()));
    request.extensions_mut().insert(ClientScheme::Https);
    let response = yggdrasil_server::provisioning::plain_app(fx.state.clone())
        .oneshot(request)
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK, "{file}");
    to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap()
        .to_vec()
}

/// Telefono T54W con l'interno 101 (una sola linea configurata).
async fn t54w(fx: &Fx, cookie: &str) {
    let created = call(
        fx,
        Method::POST,
        "/api/v1/phones",
        cookie,
        Some(phone_body(MAC, "T54W", Some("101"))),
    )
    .await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.body);
}

const FILE_URI: &str = "/api/v1/phone-files/yealink/T54W";

#[tokio::test]
async fn file_templates_crud_and_validation_errors_with_line() {
    let fx = fixture().await;
    let cookie = writer(&fx).await;
    configure_platform(&fx).await;
    t54w(&fx, &cookie).await;

    let missing = call(&fx, Method::GET, FILE_URI, &cookie, None).await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND);

    let source = "# del tenant\nfeatures.test = {{ lines[0].number }}\n";
    let saved = call(
        &fx,
        Method::PUT,
        FILE_URI,
        &cookie,
        Some(json!({"mode": "extra", "source": source})),
    )
    .await;
    assert_eq!(saved.status, StatusCode::OK, "{}", saved.body);
    assert_eq!(saved.json()["template"]["mode"], "extra");
    assert_eq!(saved.json()["template"]["source"], source);
    assert_eq!(saved.json()["warnings"], json!([]));

    let list = call(
        &fx,
        Method::GET,
        "/api/v1/phone-files?limit=200",
        &cookie,
        None,
    )
    .await;
    assert_eq!(list.status, StatusCode::OK, "{}", list.body);
    let rows = list.json()["items"].clone();
    assert_eq!(rows.as_array().unwrap().len(), 1, "{rows}");
    assert_eq!(rows[0]["vendor"], "yealink");
    assert_eq!(rows[0]["model"], "T54W");
    assert_eq!(rows[0]["mode"], "extra");
    assert_eq!(rows[0]["error"], false);
    assert_eq!(rows[0]["phones"], 1);
    assert!(rows[0]["updated_at"].is_string());
    assert!(!list.body.contains("features.test"), "{}", list.body);

    let one = call(&fx, Method::GET, FILE_URI, &cookie, None).await;
    assert_eq!(one.status, StatusCode::OK);
    assert_eq!(one.json()["source"], source);
    assert_eq!(one.json()["last_error"], Value::Null);

    // Errori con la riga: sintassi (riga 2), forma dell'uscita (riga 3).
    let syntax = call(
        &fx,
        Method::PUT,
        FILE_URI,
        &cookie,
        Some(json!({"mode": "extra", "source": "# ok\n{% if %}\n"})),
    )
    .await;
    assert_eq!(
        syntax.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{}",
        syntax.body
    );
    assert_eq!(
        syntax.json()["error"]["rows"][0]["line"],
        2,
        "{}",
        syntax.body
    );
    assert!(syntax.json()["error"]["rows"][0]["message"].is_string());
    let shape = call(
        &fx,
        Method::PUT,
        FILE_URI,
        &cookie,
        Some(json!({"mode": "extra", "source": "# a\nb.c = 1\nnon una chiave\n"})),
    )
    .await;
    assert_eq!(
        shape.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{}",
        shape.body
    );
    assert_eq!(
        shape.json()["error"]["rows"][0]["line"],
        3,
        "{}",
        shape.body
    );
    // Il salvato non cambia dopo un 422.
    let one = call(&fx, Method::GET, FILE_URI, &cookie, None).await;
    assert_eq!(one.json()["source"], source);
    // Fuori catalogo.
    let unknown = call(
        &fx,
        Method::PUT,
        "/api/v1/phone-files/yealink/T99X",
        &cookie,
        Some(json!({"mode": "extra", "source": "a.b = 1\n"})),
    )
    .await;
    assert_eq!(unknown.status, StatusCode::UNPROCESSABLE_ENTITY);
    // Troppo grande.
    let big = call(
        &fx,
        Method::PUT,
        FILE_URI,
        &cookie,
        Some(json!({"mode": "extra", "source": "#".repeat(64 * 1024 + 1)})),
    )
    .await;
    assert_eq!(big.status, StatusCode::UNPROCESSABLE_ENTITY);

    let deleted = call(&fx, Method::DELETE, FILE_URI, &cookie, None).await;
    assert_eq!(deleted.status, StatusCode::NO_CONTENT);
    let again = call(&fx, Method::DELETE, FILE_URI, &cookie, None).await;
    assert_eq!(again.status, StatusCode::NOT_FOUND);
    let gone = call(&fx, Method::GET, FILE_URI, &cookie, None).await;
    assert_eq!(gone.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn save_warns_for_real_phones_that_fail() {
    let fx = fixture().await;
    let cookie = writer(&fx).await;
    configure_platform(&fx).await;
    t54w(&fx, &cookie).await;
    let saved = call(
        &fx,
        Method::PUT,
        FILE_URI,
        &cookie,
        Some(json!({"mode": "extra", "source": "features.x = {{ lines[1].number }}\n"})),
    )
    .await;
    assert_eq!(saved.status, StatusCode::OK, "{}", saved.body);
    let warnings = saved.json()["warnings"].clone();
    assert_eq!(warnings.as_array().unwrap().len(), 1, "{warnings}");
    assert!(
        warnings[0]
            .as_str()
            .unwrap()
            .starts_with("Il template non funziona per il telefono 80:5e:c0:aa:16:01: "),
        "{warnings}"
    );
    // Il telefono riceve comunque il file generato.
    assert!(
        !prov_body(&fx, &token(&fx).await, &format!("{MAC_HEX}.cfg"))
            .await
            .is_empty()
    );
}

#[tokio::test]
async fn preview_never_shows_passwords() {
    let fx = fixture().await;
    let cookie = writer(&fx).await;
    configure_platform(&fx).await;
    t54w(&fx, &cookie).await;
    let secret = sip_password(&fx).await;
    let tok = token(&fx).await;
    let reversed: String = secret.chars().rev().collect();
    let preview_uri = format!("{FILE_URI}/preview");

    let leaks = |text: &str| {
        text.contains(&secret)
            || text.contains(&reversed)
            || text.contains(&secret.to_uppercase())
            || text.contains(&tok)
    };
    // Trasformazioni e `generated`: vedono solo i valori mascherati.
    for (mode, source) in [
        (
            "extra",
            "a.b = {{ lines[0].password|reverse }}\nc.d = {{ lines[0].password|upper }}\ne.f = {{ provisioning.url }}\n",
        ),
        ("replace", "{{ generated }}"),
    ] {
        for mac in [Value::Null, json!(MAC)] {
            let reply = call(
                &fx,
                Method::POST,
                &preview_uri,
                &cookie,
                Some(json!({"mode": mode, "source": source, "mac": mac})),
            )
            .await;
            assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
            let text = reply.json()["text"].as_str().unwrap().to_string();
            assert!(!leaks(&text), "{text}");
            assert!(!text.contains("campione-1"), "{text}");
            assert_eq!(reply.json()["errors"], json!([]), "{}", reply.body);
            if mode == "extra" {
                assert!(text.contains("a.b = ********"), "{text}");
            }
        }
    }
    // Un errore che citerebbe il valore.
    let reply = call(
        &fx,
        Method::POST,
        &preview_uri,
        &cookie,
        Some(json!({"mode": "extra", "source": "a.b = {{ lines[0].password|int }}\n", "mac": MAC})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert!(
        !reply.json()["errors"].as_array().unwrap().is_empty(),
        "{}",
        reply.body
    );
    assert!(!leaks(&reply.body), "{}", reply.body);

    // L'anteprima del telefono con il template salvato.
    call(
        &fx,
        Method::PUT,
        FILE_URI,
        &cookie,
        Some(json!({"mode": "extra", "source": "a.b = {{ lines[0].password|reverse }}\n"})),
    )
    .await;
    let phone_preview = call(
        &fx,
        Method::GET,
        &format!("/api/v1/phones/{MAC_HEX}/preview"),
        &cookie,
        None,
    )
    .await;
    assert_eq!(phone_preview.status, StatusCode::OK);
    assert!(
        phone_preview.body.contains("a.b = ********"),
        "{}",
        phone_preview.body
    );
    assert!(!leaks(&phone_preview.body), "{}", phone_preview.body);
    // Un MAC che non è di quel modello: 422; che non c'è: 404.
    let wrong = call(
        &fx,
        Method::POST,
        "/api/v1/phone-files/yealink/T46U/preview",
        &cookie,
        Some(json!({"mode": "extra", "source": "a.b = 1\n", "mac": MAC})),
    )
    .await;
    assert_eq!(wrong.status, StatusCode::UNPROCESSABLE_ENTITY);
    let absent = call(
        &fx,
        Method::POST,
        &preview_uri,
        &cookie,
        Some(json!({"mode": "extra", "source": "a.b = 1\n", "mac": "80:5e:c0:aa:16:99"})),
    )
    .await;
    assert_eq!(absent.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn delete_restores_the_generated_file() {
    let fx = fixture().await;
    let cookie = writer(&fx).await;
    configure_platform(&fx).await;
    t54w(&fx, &cookie).await;
    let tok = token(&fx).await;
    let file = format!("{MAC_HEX}.cfg");
    let before = prov_body(&fx, &tok, &file).await;
    let saved = call(
        &fx,
        Method::PUT,
        FILE_URI,
        &cookie,
        Some(json!({"mode": "extra", "source": "features.z = 1\n"})),
    )
    .await;
    assert_eq!(saved.status, StatusCode::OK, "{}", saved.body);
    assert_ne!(prov_body(&fx, &tok, &file).await, before);
    let deleted = call(&fx, Method::DELETE, FILE_URI, &cookie, None).await;
    assert_eq!(deleted.status, StatusCode::NO_CONTENT);
    assert_eq!(prov_body(&fx, &tok, &file).await, before);
}

/// Ruling 14 (revisione finale, I1): l'anteprima del telefono applica il
/// file personalizzato solo per `Scrittura`; con `Lettura` il file generato,
/// senza i segreti scritti a mano nel template.
#[tokio::test]
async fn phone_preview_applies_template_only_for_scrittura() {
    let fx = fixture().await;
    let cookie = writer(&fx).await;
    let reader = reader(&fx).await;
    configure_platform(&fx).await;
    t54w(&fx, &cookie).await;
    let marker = "pin-admin-scritto-a-mano-4711";
    let saved = call(
        &fx,
        Method::PUT,
        FILE_URI,
        &cookie,
        Some(json!({"mode": "extra", "source": format!("static.security.user_password = admin:{marker}\n")})),
    )
    .await;
    assert_eq!(saved.status, StatusCode::OK, "{}", saved.body);
    let uri = format!("/api/v1/phones/{MAC_HEX}/preview");
    let full = call(&fx, Method::GET, &uri, &cookie, None).await;
    assert_eq!(full.status, StatusCode::OK);
    assert!(full.body.contains(marker), "{}", full.body);
    let read = call(&fx, Method::GET, &uri, &reader, None).await;
    assert_eq!(read.status, StatusCode::OK, "{}", read.body);
    assert!(!read.body.contains(marker), "{}", read.body);
    assert!(read.body.contains("********"), "{}", read.body);
    // Il file generato, come senza template.
    call(&fx, Method::DELETE, FILE_URI, &cookie, None).await;
    let plain = call(&fx, Method::GET, &uri, &cookie, None).await;
    assert_eq!(read.body, plain.body);
}

#[tokio::test]
async fn firmware_choices_and_effective_view() {
    let fx = fixture().await;
    let cookie = writer(&fx).await;
    configure_platform(&fx).await;
    t54w(&fx, &cookie).await;
    library_entry(&fx, Vendor::Yealink, &["T54W", "T57W"], "96.86.0.70", true).await;
    library_entry(&fx, Vendor::Yealink, &["T54W"], "96.86.0.80", false).await;

    let row = |rows: &Value, model: &str| -> Value {
        rows.as_array()
            .unwrap()
            .iter()
            .find(|r| r["vendor"] == "yealink" && r["model"] == model)
            .cloned()
            .unwrap_or_else(|| panic!("nessuna riga per {model}: {rows}"))
    };
    let list = call(
        &fx,
        Method::GET,
        "/api/v1/firmware?limit=200",
        &cookie,
        None,
    )
    .await;
    assert_eq!(list.status, StatusCode::OK, "{}", list.body);
    let items = list.json()["items"].clone();
    let t54 = row(&items, "T54W");
    assert_eq!(t54["platform_default"], "96.86.0.70");
    assert_eq!(t54["choice"], json!({"type": "platform"}));
    assert_eq!(t54["effective"], "96.86.0.70");
    assert_eq!(t54["available"], json!(["96.86.0.70", "96.86.0.80"]));
    assert_eq!(t54["phones"], 1);
    assert_eq!(row(&items, "T57W")["phones"], 0);

    let put = |body: Value| {
        call(
            &fx,
            Method::PUT,
            "/api/v1/firmware/yealink/T54W",
            &cookie,
            Some(body),
        )
    };
    let chosen = put(json!({"type": "version", "version": "96.86.0.80"})).await;
    assert_eq!(chosen.status, StatusCode::OK, "{}", chosen.body);
    assert_eq!(chosen.json()["effective"], "96.86.0.80");
    assert_eq!(
        chosen.json()["choice"],
        json!({"type": "version", "version": "96.86.0.80"})
    );
    let absent = put(json!({"type": "version", "version": "1.2.3"})).await;
    assert_eq!(absent.status, StatusCode::UNPROCESSABLE_ENTITY);
    let off = put(json!({"type": "off"})).await;
    assert_eq!(off.status, StatusCode::OK);
    assert_eq!(off.json()["effective"], Value::Null);
    let back = put(json!({"type": "platform"})).await;
    assert_eq!(back.status, StatusCode::OK);
    assert_eq!(back.json()["effective"], "96.86.0.70");
    assert_eq!(
        get_firmware_choices(&fx.acme).await.unwrap().choices.len(),
        0
    );
    // Fanvil non riceve firmware dal provisioning; fuori catalogo: 422.
    let fanvil = call(
        &fx,
        Method::PUT,
        "/api/v1/firmware/fanvil/X4U",
        &cookie,
        Some(json!({"type": "off"})),
    )
    .await;
    assert_eq!(
        fanvil.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{}",
        fanvil.body
    );
    let unknown = call(
        &fx,
        Method::PUT,
        "/api/v1/firmware/yealink/T99X",
        &cookie,
        Some(json!({"type": "off"})),
    )
    .await;
    assert_eq!(unknown.status, StatusCode::UNPROCESSABLE_ENTITY);
}

#[tokio::test]
async fn provisioning_put_keeps_firmware_choices() {
    let fx = fixture().await;
    let cookie = writer(&fx).await;
    configure_platform(&fx).await;
    let t54w = find_model(Vendor::Yealink, "T54W").unwrap();
    set_firmware_choice(&fx.acme, t54w, Some(FirmwareChoice::Off))
        .await
        .unwrap();
    let before = get_firmware_choices(&fx.acme).await.unwrap();
    let saved = call(
        &fx,
        Method::PATCH,
        "/api/v1/provisioning",
        &cookie,
        Some(json!({"sip_host": null, "resync_min": 30, "language": "it", "networks": []})),
    )
    .await;
    assert_eq!(saved.status, StatusCode::OK, "{}", saved.body);
    assert_eq!(get_firmware_choices(&fx.acme).await.unwrap(), before);
    assert_eq!(before.choices.len(), 1);
}

#[tokio::test]
async fn detail_shows_firmware_status_and_new_warnings() {
    let fx = fixture().await;
    let cookie = writer(&fx).await;
    configure_platform(&fx).await;
    t54w(&fx, &cookie).await;
    library_entry(&fx, Vendor::Yealink, &["T54W"], "96.86.0.70", true).await;
    record_fetch(
        &fx.acme,
        &Mac::parse(MAC).unwrap(),
        &LastFetch {
            at: DateTime::now(),
            ip: "203.0.113.10".to_string(),
            file: format!("{MAC_HEX}.cfg"),
            user_agent: "Yealink SIP-T54W 96.85.0.5 80:5e:c0:aa:16:01".to_string(),
            scheme: FetchScheme::Https,
        },
    )
    .await
    .unwrap();
    let detail_uri = format!("/api/v1/phones/{MAC_HEX}");
    let detail = call(&fx, Method::GET, &detail_uri, &cookie, None).await;
    assert_eq!(detail.status, StatusCode::OK, "{}", detail.body);
    let json = detail.json();
    assert_eq!(json["file_template"], "none");
    assert_eq!(
        json["firmware"],
        json!({"desired": "96.86.0.70", "source": "platform", "current": "96.85.0.5", "status": "da_aggiornare"})
    );
    assert!(!warnings(&json).contains(&"firmware_mancante".to_string()));

    // Versione scelta che non è nella libreria: avviso, mai 500.
    set_firmware_choice(
        &fx.acme,
        find_model(Vendor::Yealink, "T54W").unwrap(),
        Some(FirmwareChoice::Version {
            version: "96.99.0.1".to_string(),
        }),
    )
    .await
    .unwrap();
    // Template che fallisce sul telefono vero (una linea).
    call(
        &fx,
        Method::PUT,
        FILE_URI,
        &cookie,
        Some(json!({"mode": "extra", "source": "features.x = {{ lines[1].number }}\n"})),
    )
    .await;
    // Il dettaglio non rende (revisione finale, I2): l'avviso viene da
    // `last_error`, che scrive solo lo scaricamento del telefono.
    let before = call(&fx, Method::GET, &detail_uri, &cookie, None).await;
    assert!(
        !warnings(&before.json()).contains(&"file_personalizzato_non_valido".to_string()),
        "{}",
        before.body
    );
    prov_body(&fx, &token(&fx).await, &format!("{MAC_HEX}.cfg")).await;
    let detail = call(&fx, Method::GET, &detail_uri, &cookie, None).await;
    assert_eq!(detail.status, StatusCode::OK, "{}", detail.body);
    let json = detail.json();
    assert_eq!(json["file_template"], "extra");
    assert_eq!(json["firmware"]["desired"], "96.99.0.1");
    assert_eq!(json["firmware"]["source"], "tenant");
    let names = warnings(&json);
    assert!(
        names.contains(&"firmware_mancante".to_string()),
        "{names:?}"
    );
    assert!(
        names.contains(&"file_personalizzato_non_valido".to_string()),
        "{names:?}"
    );
}

#[tokio::test]
async fn audit_has_file_and_firmware_actions_without_source() {
    let fx = fixture().await;
    let cookie = writer(&fx).await;
    configure_platform(&fx).await;
    library_entry(&fx, Vendor::Yealink, &["T54W"], "96.86.0.70", false).await;
    let marker = "sorgente-segreta-audit";
    let saved = call(
        &fx,
        Method::PUT,
        FILE_URI,
        &cookie,
        Some(json!({"mode": "extra", "source": format!("# {marker}\na.b = 1\n")})),
    )
    .await;
    assert_eq!(saved.status, StatusCode::OK, "{}", saved.body);
    call(&fx, Method::DELETE, FILE_URI, &cookie, None).await;
    let put = |body: Value| {
        call(
            &fx,
            Method::PUT,
            "/api/v1/firmware/yealink/T54W",
            &cookie,
            Some(body),
        )
    };
    put(json!({"type": "version", "version": "96.86.0.70"})).await;
    put(json!({"type": "off"})).await;
    put(json!({"type": "platform"})).await;

    let entries = audit::list(&fx.acme).await.unwrap();
    let pairs: Vec<(String, String)> = entries
        .iter()
        .map(|e| (e.action.clone(), e.subject.clone()))
        .collect();
    let expected: Vec<(String, String)> = [
        (audit::PHONE_FILE_SET, "yealink/T54W extra"),
        (audit::PHONE_FILE_DELETE, "yealink/T54W"),
        (audit::FIRMWARE_CHOICE, "yealink/T54W → 96.86.0.70"),
        (audit::FIRMWARE_CHOICE, "yealink/T54W → nessuno"),
        (audit::FIRMWARE_CHOICE, "yealink/T54W → piattaforma"),
    ]
    .into_iter()
    .map(|(a, s)| (a.to_string(), s.to_string()))
    .collect();
    assert_eq!(pairs, expected);
    assert_eq!(audit::PHONE_FILE_SET, "phone_file.set");
    assert_eq!(audit::PHONE_FILE_DELETE, "phone_file.delete");
    assert_eq!(audit::FIRMWARE_CHOICE, "firmware.choice");
    assert!(!format!("{entries:?}").contains(marker));
}

// --- SIP su TLS e SRTP (Fase 3, pezzo 4, spec §10 e §14.1) ---

/// Accende o spegne il SIP su TLS; con `sans` c'è un certificato attivo con
/// quei SAN.
async fn platform_tls(fx: &Fx, enabled: bool, sans: Option<&[&str]>) {
    use yggdrasil_telephony::sip_tls::{
        ActiveCert, CertSource, SipTlsConfig, load_sip_tls, save_sip_tls,
    };
    let control = fx.state.mongo.control();
    let mut config: SipTlsConfig = load_sip_tls(&control).await.unwrap();
    config.enabled = enabled;
    config.active = sans.map(|sans| ActiveCert {
        fingerprint: "ab".repeat(32),
        short: "ab".repeat(8),
        source: CertSource::Panel,
        subject: "CN=pbx".to_string(),
        issuer: "CN=ca".to_string(),
        sans: sans.iter().map(|s| s.to_string()).collect(),
        not_before: DateTime::now(),
        not_after: DateTime::from_millis(DateTime::now().timestamp_millis() + 86_400_000),
        installed_at: DateTime::now(),
    });
    save_sip_tls(&control, &config).await.unwrap();
}

fn tls_body(mac: &str, extension: Option<&str>) -> Value {
    let mut body = phone_body(mac, "T54W", extension);
    body["transport"] = json!("tls");
    body
}

/// Il corpo di un `PATCH` del telefono: quello del `PUT` di oggi senza `mac`
/// (il MAC sta nel percorso).
fn without_mac(mut body: Value) -> Value {
    body.as_object_mut().unwrap().remove("mac");
    body
}

#[tokio::test]
async fn tls_transport_needs_platform_tls() {
    let fx = fixture().await;
    let cookie = writer(&fx).await;
    let refused = call(
        &fx,
        Method::POST,
        "/api/v1/phones",
        &cookie,
        Some(tls_body(MAC, Some("101"))),
    )
    .await;
    assert_eq!(refused.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(
        refused.body.contains("Il SIP cifrato non è attivo"),
        "{}",
        refused.body
    );
    let missing = call(
        &fx,
        Method::GET,
        &format!("/api/v1/phones/{MAC_HEX}"),
        &cookie,
        None,
    )
    .await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND);

    // Un telefono `udp` che passa a `tls` a TLS spento: 422, resta `udp`.
    let created = call(
        &fx,
        Method::POST,
        "/api/v1/phones",
        &cookie,
        Some(phone_body(MAC, "T54W", Some("101"))),
    )
    .await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.body);
    let uri = format!("/api/v1/phones/{MAC_HEX}");
    let refused = call(
        &fx,
        Method::PATCH,
        &uri,
        &cookie,
        Some(without_mac(tls_body(MAC, Some("101")))),
    )
    .await;
    assert_eq!(refused.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(
        call(&fx, Method::GET, &uri, &cookie, None).await.json()["transport"],
        "udp"
    );

    platform_tls(&fx, true, None).await;
    let saved = call(
        &fx,
        Method::PATCH,
        &uri,
        &cookie,
        Some(without_mac(tls_body(MAC, Some("101")))),
    )
    .await;
    assert_eq!(saved.status, StatusCode::OK, "{}", saved.body);
    assert_eq!(saved.json()["transport"], "tls");

    // TLS spento nel frattempo: modificare il resto tiene `tls`.
    platform_tls(&fx, false, None).await;
    let mut body = without_mac(tls_body(MAC, Some("101")));
    body["label"] = json!("Sala");
    let kept = call(&fx, Method::PATCH, &uri, &cookie, Some(body)).await;
    assert_eq!(kept.status, StatusCode::OK, "{}", kept.body);
    assert_eq!(kept.json()["transport"], "tls");
}

#[tokio::test]
async fn detail_shows_effective_lines() {
    let fx = fixture().await;
    let cookie = writer(&fx).await;
    configure_platform(&fx).await;
    more_extensions(&fx, &["102"]).await;
    platform_tls(&fx, true, Some(&["sip.example.it"])).await;
    yggdrasil_telephony::extension::set_extension_encryption(
        &fx.acme,
        "101",
        Some(yggdrasil_telephony::sip_tls::Encryption::Obbligatoria),
        true,
    )
    .await
    .unwrap();
    let mut body = phone_body(MAC, "T54W", Some("101"));
    body["extra_lines"] = json!([{"line": 2, "extension": "102"}]);
    let created = call(&fx, Method::POST, "/api/v1/phones", &cookie, Some(body)).await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.body);
    let uri = format!("/api/v1/phones/{MAC_HEX}");
    let detail = call(&fx, Method::GET, &uri, &cookie, None).await.json();
    assert_eq!(
        detail["lines"],
        json!([
            {"line": 1, "extension": "101", "transport": "tls", "port": 5061, "srtp": "mandatory"},
            {"line": 2, "extension": "102", "transport": "udp", "port": 5060, "srtp": "off"},
        ]),
        "{detail}"
    );
    assert!(
        !warnings(&detail).contains(&"cifrato_rifiutato_in_chiaro".to_string()),
        "{detail}"
    );

    // Rifiutato in chiaro: l'avviso finché non c'è uno scaricamento HTTPS
    // più recente.
    let mac = Mac::parse(MAC).unwrap();
    yggdrasil_telephony::provisioning::record_refused(
        &fx.acme,
        &mac,
        "192.0.2.50",
        Some(yggdrasil_telephony::provisioning::RefusedReason::SecureConfigOverHttp),
        DateTime::from_millis(DateTime::now().timestamp_millis() - 60_000),
    )
    .await
    .unwrap();
    let detail = call(&fx, Method::GET, &uri, &cookie, None).await.json();
    assert!(
        warnings(&detail).contains(&"cifrato_rifiutato_in_chiaro".to_string()),
        "{detail}"
    );
    assert_eq!(detail["last_refused"]["reason"], "secure_config_over_http");
    record_fetch(
        &fx.acme,
        &mac,
        &LastFetch {
            at: DateTime::now(),
            ip: "192.0.2.50".to_string(),
            file: format!("{MAC_HEX}.cfg"),
            user_agent: "Yealink SIP-T54W".to_string(),
            scheme: FetchScheme::Https,
        },
    )
    .await
    .unwrap();
    let detail = call(&fx, Method::GET, &uri, &cookie, None).await.json();
    assert!(
        !warnings(&detail).contains(&"cifrato_rifiutato_in_chiaro".to_string()),
        "{detail}"
    );
}

#[tokio::test]
async fn detail_warns_when_cert_does_not_cover_host() {
    let fx = fixture().await;
    let cookie = writer(&fx).await;
    configure_platform(&fx).await;
    platform_tls(&fx, true, Some(&["altro.example.it", "*.example.org"])).await;
    let created = call(
        &fx,
        Method::POST,
        "/api/v1/phones",
        &cookie,
        Some(tls_body(MAC, Some("101"))),
    )
    .await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.body);
    let uri = format!("/api/v1/phones/{MAC_HEX}");
    let detail = call(&fx, Method::GET, &uri, &cookie, None).await.json();
    assert!(
        warnings(&detail).contains(&"certificato_non_copre_host".to_string()),
        "{detail}"
    );
    // Un SAN con il carattere jolly che copre l'host: nessun avviso.
    platform_tls(&fx, true, Some(&["*.example.it"])).await;
    let detail = call(&fx, Method::GET, &uri, &cookie, None).await.json();
    assert!(
        !warnings(&detail).contains(&"certificato_non_copre_host".to_string()),
        "{detail}"
    );
    // Un telefono in chiaro non riceve l'avviso.
    platform_tls(&fx, true, Some(&["altro.example.it"])).await;
    let plain = call(
        &fx,
        Method::PATCH,
        &uri,
        &cookie,
        Some(without_mac(phone_body(MAC, "T54W", Some("101")))),
    )
    .await;
    assert_eq!(plain.status, StatusCode::OK, "{}", plain.body);
    assert!(
        !warnings(&plain.json()).contains(&"certificato_non_copre_host".to_string()),
        "{}",
        plain.body
    );
}

/// I permessi del modulo `Phones` non cambiano: `Lettura` legge il
/// dettaglio con le linee, non scrive il trasporto.
#[tokio::test]
async fn permissions_unchanged() {
    let fx = fixture().await;
    let cookie = writer(&fx).await;
    platform_tls(&fx, true, None).await;
    let created = call(
        &fx,
        Method::POST,
        "/api/v1/phones",
        &cookie,
        Some(phone_body(MAC, "T54W", Some("101"))),
    )
    .await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.body);
    let reader = reader(&fx).await;
    let uri = format!("/api/v1/phones/{MAC_HEX}");
    let detail = call(&fx, Method::GET, &uri, &reader, None).await;
    assert_eq!(detail.status, StatusCode::OK);
    assert!(detail.json()["lines"].is_array(), "{}", detail.body);
    for (method, uri, body) in [
        (
            Method::PATCH,
            uri.as_str(),
            without_mac(tls_body(MAC, Some("101"))),
        ),
        (
            Method::POST,
            "/api/v1/phones",
            tls_body("805ec0aa1602", None),
        ),
    ] {
        let reply = call(&fx, method.clone(), uri, &reader, Some(body)).await;
        assert_eq!(reply.status, StatusCode::FORBIDDEN, "{method} {uri}");
    }
    assert_eq!(
        call(&fx, Method::GET, &uri, &cookie, None).await.json()["transport"],
        "udp"
    );
}

/// Pezzo 8a, Task 1 (anti-obiettivo §4): il 409 sul MAC già nell'inventario ha
/// il testo del dominio, uguale in ogni forma del MAC, e non cita altro.
/// L'inventario è per tenant: lo stesso MAC in un altro tenant non è un
/// conflitto (non c'è un 409 «MAC di un altro tenant»), e lì il doppione ha
/// lo stesso testo.
#[tokio::test]
async fn duplicate_mac_text_is_fixed_and_inventory_is_per_tenant() {
    const TEXT: &str = "Il telefono 80:5e:c0:aa:16:01 è già nell'inventario";
    let fx = fixture().await;
    let cookie = writer(&fx).await;
    let created = call(
        &fx,
        Method::POST,
        "/api/v1/phones",
        &cookie,
        Some(phone_body("805ec0aa1601", "T54W", None)),
    )
    .await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.body);
    for form in ["805ec0aa1601", "80:5E:C0:AA:16:01", "80-5e-c0-aa-16-01"] {
        let duplicate = call(
            &fx,
            Method::POST,
            "/api/v1/phones",
            &cookie,
            Some(phone_body(form, "T54W", None)),
        )
        .await;
        assert_eq!(duplicate.status, StatusCode::CONFLICT, "{form}");
        assert_eq!(duplicate.json()["error"]["message"], TEXT, "{form}");
    }
    let beta = fx.state.mongo.tenant(&TenantSlug::parse("beta").unwrap());
    apply_pending(&beta, &TELEPHONY_MIGRATIONS).await.unwrap();
    let input = PhoneInput {
        mac: MAC.to_string(),
        vendor: Vendor::Yealink,
        model: "T54W".to_string(),
        extension: None,
        transport: Transport::Udp,
        label: None,
        extra_lines: None,
        expansion_modules: None,
        overrides: None,
    };
    create_phone(&beta, &input).await.unwrap();
    match create_phone(&beta, &input).await {
        Err(TelephonyError::Conflict(message)) => assert_eq!(message, TEXT),
        other => panic!("atteso Conflict: {other:?}"),
    }
}
