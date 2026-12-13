//! Telefoni, catalogo e modelli dei tasti nella v1 (pezzo 8a, Task 2): servizio
//! `phones::patch` e le 13 rotte di `api_v1::phones`. Fixture comune:
//! `crate::config_v1`. Nessun test dipende da rotte di altri task: file
//! personalizzati e modelli dei tasti si preparano con i servizi.

use crate::config_v1::{Auth, ConfigFx, ReloadCounter, Reply, capture_logs, config_fixture, send};

use axum::Router;
use axum::http::{HeaderMap, Request, StatusCode, header};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use tower::ServiceExt;
use yggdrasil_acl::{Level, Module};
use yggdrasil_server::provisioning::{MAX_RENDERS, rebuild_index};
use yggdrasil_server::services::phones::{self as service, FileTemplateInput, PhoneWarning};
use yggdrasil_telephony::extension::{create_extension, find_extension};
use yggdrasil_telephony::provisioning::custom::TemplateMode;
use yggdrasil_telephony::provisioning::{
    MODELS, Mac, PhoneInput, PlatformProvisioning, Vendor, create_phone, find_phone, peek_settings,
    save_platform,
};

const MAC: &str = "80:5e:c0:aa:16:01";
const MAC_HEX: &str = "805ec0aa1601";
const TEXT: &str = "Il telefono 80:5e:c0:aa:16:01 è già nell'inventario";

// --- Aiuti ---

/// `acme` con gli interni `101` (Mario Rossi), `102` e `103`, e il binario
/// del rendering dei file personalizzati.
async fn fixture() -> ConfigFx {
    let mut cfx = config_fixture().await;
    cfx.fx.state.provisioning.render_binary =
        Some(std::path::PathBuf::from(env!("CARGO_BIN_EXE_yggdrasil")));
    for (number, name) in [
        ("101", "Mario Rossi"),
        ("102", "Anna Verdi"),
        ("103", "Gino"),
    ] {
        create_extension(&cfx.acme().db, number, name, "acme")
            .await
            .unwrap();
    }
    cfx
}

fn expect(reply: &Reply, status: StatusCode, what: &str) {
    assert_eq!(reply.status, status, "{what}: {}", reply.body);
}

fn phone_body(mac: &str, model: &str, extension: Option<&str>) -> Value {
    json!({
        "mac": mac,
        "vendor": "yealink",
        "model": model,
        "extension": extension,
        "label": "Reception",
    })
}

async fn add_phone(router: &Router, auth: &Auth, body: Value) -> Value {
    let reply = send(router, "POST", "/api/v1/phones", auth, Some(body)).await;
    expect(&reply, StatusCode::CREATED, "creazione");
    reply.body
}

fn blf(index: u16, extension: &str) -> Value {
    json!({"module": 0, "index": index, "kind": {"type": "blf", "extension": extension}})
}

fn macs(reply: &Reply) -> Vec<String> {
    reply.body["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["mac"].as_str().unwrap().to_string())
        .collect()
}

/// Piattaforma configurata e impostazioni (token) create.
async fn configure_platform(cfx: &ConfigFx) {
    let platform = PlatformProvisioning {
        public_url: Some("https://pbx.example.it".to_string()),
        sip_host: Some("sip.example.it".to_string()),
        allow_plain_http: false,
    };
    save_platform(&cfx.state().mongo.control(), &platform)
        .await
        .unwrap();
    rebuild_index(cfx.state()).await.unwrap();
    service::settings(cfx.state(), cfx.acme(), true)
        .await
        .unwrap();
}

/// Richiesta con risposta di testo: stato, intestazioni e corpo.
async fn send_text(router: &Router, uri: &str, auth: &Auth) -> (StatusCode, HeaderMap, String) {
    let mut request = Request::builder().method("GET").uri(uri);
    match auth {
        Auth::None => {}
        Auth::Cookie(cookie) => request = request.header(header::COOKIE, cookie),
        Auth::Bearer(token) => {
            request = request.header(header::AUTHORIZATION, format!("Bearer {token}"))
        }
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
        .unwrap();
    (
        status,
        headers,
        String::from_utf8_lossy(&bytes).into_owned(),
    )
}

/// Le 13 rotte, con il livello minimo di `Phones`.
const MATRIX: [(&str, &str, Level); 13] = [
    ("GET", "/api/v1/phones", Level::Elenco),
    ("POST", "/api/v1/phones", Level::Scrittura),
    ("GET", "/api/v1/phones/805ec0aa1601", Level::Lettura),
    ("PATCH", "/api/v1/phones/805ec0aa1601", Level::Scrittura),
    ("DELETE", "/api/v1/phones/805ec0aa1601", Level::Scrittura),
    ("GET", "/api/v1/phones/805ec0aa1601/preview", Level::Lettura),
    ("GET", "/api/v1/phones/805ec0aa1601/keys", Level::Lettura),
    ("PUT", "/api/v1/phones/805ec0aa1601/keys", Level::Scrittura),
    ("GET", "/api/v1/phone-models", Level::Elenco),
    ("GET", "/api/v1/phone-templates", Level::Lettura),
    (
        "GET",
        "/api/v1/phone-templates/yealink/T54W",
        Level::Lettura,
    ),
    (
        "PUT",
        "/api/v1/phone-templates/yealink/T54W",
        Level::Scrittura,
    ),
    (
        "DELETE",
        "/api/v1/phone-templates/yealink/T54W",
        Level::Scrittura,
    ),
];

// --- Permessi ---

/// Senza credenziale 401, senza il modulo 403; con `Elenco` passano elenco e
/// catalogo, con `Lettura` anche le letture; le scritture vogliono `Scrittura`.
#[tokio::test]
async fn permissions_matrix() {
    let cfx = fixture().await;
    let router = cfx.router();
    let (_, admin) = cfx.admin().await;
    add_phone(&router, &admin, phone_body(MAC_HEX, "T54W", Some("101"))).await;
    service::put_template(
        cfx.state(),
        cfx.acme(),
        "test",
        "yealink",
        "T54W",
        serde_json::from_value(json!([blf(1, "101")])).unwrap(),
    )
    .await
    .unwrap();
    let lister = cfx.app("elenco", &[(Module::Phones, Level::Elenco)]).await;
    let reader = cfx
        .app("lettore", &[(Module::Phones, Level::Lettura)])
        .await;
    let stranger = cfx
        .app("estraneo", &[(Module::Trunks, Level::Scrittura)])
        .await;
    for (method, uri, level) in MATRIX {
        let what = format!("{method} {uri}");
        let reply = send(&router, method, uri, &Auth::None, None).await;
        assert_eq!(reply.status, StatusCode::UNAUTHORIZED, "{what}");
        let reply = send(&router, method, uri, &stranger.auth, None).await;
        assert_eq!(reply.status, StatusCode::FORBIDDEN, "{what}");
        assert_eq!(reply.code(), "forbidden", "{what}");
        for (app, app_level) in [(&lister, Level::Elenco), (&reader, Level::Lettura)] {
            let reply = send(&router, method, uri, &app.auth, None).await;
            if app_level >= level {
                expect(&reply, StatusCode::OK, &format!("{what} con {app_level:?}"));
            } else {
                assert_eq!(
                    reply.status,
                    StatusCode::FORBIDDEN,
                    "{what} con {app_level:?}: {}",
                    reply.body
                );
                assert_eq!(reply.code(), "forbidden", "{what}");
            }
        }
    }
    // L'amministratore passa ovunque; le cancellazioni per ultime.
    for (method, uri, body, status) in [
        (
            "POST",
            "/api/v1/phones",
            Some(phone_body("805ec0aa1602", "T31G", None)),
            StatusCode::CREATED,
        ),
        ("GET", "/api/v1/phones", None, StatusCode::OK),
        ("GET", "/api/v1/phones/805ec0aa1601", None, StatusCode::OK),
        (
            "PATCH",
            "/api/v1/phones/805ec0aa1601",
            Some(json!({"label": "Nuova"})),
            StatusCode::OK,
        ),
        (
            "GET",
            "/api/v1/phones/805ec0aa1601/preview",
            None,
            StatusCode::OK,
        ),
        (
            "GET",
            "/api/v1/phones/805ec0aa1601/keys",
            None,
            StatusCode::OK,
        ),
        (
            "PUT",
            "/api/v1/phones/805ec0aa1601/keys",
            Some(json!({"mode": "inherit"})),
            StatusCode::OK,
        ),
        ("GET", "/api/v1/phone-models", None, StatusCode::OK),
        ("GET", "/api/v1/phone-templates", None, StatusCode::OK),
        (
            "GET",
            "/api/v1/phone-templates/yealink/T54W",
            None,
            StatusCode::OK,
        ),
        (
            "PUT",
            "/api/v1/phone-templates/yealink/T54W",
            Some(json!({"keys": []})),
            StatusCode::OK,
        ),
        (
            "DELETE",
            "/api/v1/phone-templates/yealink/T54W",
            None,
            StatusCode::NO_CONTENT,
        ),
        (
            "DELETE",
            "/api/v1/phones/805ec0aa1601",
            None,
            StatusCode::NO_CONTENT,
        ),
    ] {
        let what = format!("{method} {uri}");
        if uri.ends_with("/preview") {
            let (status, _, text) = send_text(&router, uri, &admin).await;
            assert_eq!(status, StatusCode::OK, "{what}: {text}");
            continue;
        }
        let reply = send(&router, method, uri, &admin, body).await;
        expect(&reply, status, &what);
    }
}

// --- Telefoni ---

#[tokio::test]
async fn list_order_filters() {
    let cfx = fixture().await;
    let router = cfx.router();
    let (_, admin) = cfx.admin().await;
    // Creati in disordine: l'elenco va per MAC.
    add_phone(
        &router,
        &admin,
        phone_body("805ec0aa1603", "T54W", Some("101")),
    )
    .await;
    let mut snom = phone_body("805ec0aa1601", "D785", Some("102"));
    snom["vendor"] = json!("snom");
    snom["label"] = json!("Magazzino");
    add_phone(&router, &admin, snom).await;
    let mut third = phone_body("805ec0aa1602", "T31G", None);
    third["label"] = Value::Null;
    add_phone(&router, &admin, third).await;

    let all = send(&router, "GET", "/api/v1/phones", &admin, None).await;
    expect(&all, StatusCode::OK, "elenco");
    assert_eq!(
        macs(&all),
        [
            "80:5e:c0:aa:16:01",
            "80:5e:c0:aa:16:02",
            "80:5e:c0:aa:16:03"
        ]
    );
    assert!(all.body["next_cursor"].is_null());
    assert!(all.body["items"][0].get("phone").is_none());
    for (query, expected) in [
        ("q=MAGAZ", vec!["80:5e:c0:aa:16:01"]),
        ("q=reception", vec!["80:5e:c0:aa:16:03"]),
        ("q=AA:16:02", vec!["80:5e:c0:aa:16:02"]),
        ("q=805ec0aa1603", vec![]),
        (
            "vendor=yealink",
            vec!["80:5e:c0:aa:16:02", "80:5e:c0:aa:16:03"],
        ),
        ("vendor=snom", vec!["80:5e:c0:aa:16:01"]),
        ("model=T54W", vec!["80:5e:c0:aa:16:03"]),
        ("extension=102", vec!["80:5e:c0:aa:16:01"]),
        ("vendor=yealink&model=D785", vec![]),
    ] {
        let reply = send(
            &router,
            "GET",
            &format!("/api/v1/phones?{query}"),
            &admin,
            None,
        )
        .await;
        expect(&reply, StatusCode::OK, query);
        assert_eq!(macs(&reply), expected, "{query}");
    }
    let reply = send(&router, "GET", "/api/v1/phones?vendor=xyz", &admin, None).await;
    expect(
        &reply,
        StatusCode::UNPROCESSABLE_ENTITY,
        "vendor sconosciuto",
    );
    assert_eq!(reply.field(), Some("vendor"));
    // Una pagina alla volta.
    let mut seen = Vec::new();
    let mut cursor: Option<String> = None;
    for _ in 0..3 {
        let uri = match &cursor {
            Some(cursor) => format!("/api/v1/phones?limit=1&cursor={cursor}"),
            None => "/api/v1/phones?limit=1".to_string(),
        };
        let page = send(&router, "GET", &uri, &admin, None).await;
        expect(&page, StatusCode::OK, &uri);
        assert_eq!(page.body["items"].as_array().unwrap().len(), 1);
        seen.extend(macs(&page));
        cursor = page.body["next_cursor"].as_str().map(str::to_string);
    }
    assert!(cursor.is_none());
    assert_eq!(seen, macs(&all));
}

#[tokio::test]
async fn create_201_flat_view() {
    let cfx = fixture().await;
    let router = cfx.router();
    let (_, admin) = cfx.admin().await;
    let view = add_phone(
        &router,
        &admin,
        json!({"mac": "80:5E:C0:AA:16:01", "vendor": "yealink", "model": "T54W", "extension": "101"}),
    )
    .await;
    assert!(view.get("phone").is_none(), "{view}");
    for key in [
        "mac",
        "vendor",
        "model",
        "extension",
        "label",
        "last_fetch_at",
        "last_fetch_ip",
        "last_fetch_scheme",
        "last_directory_at",
        "transport",
        "last_fetch",
        "last_refused",
        "warnings",
        "lines",
        "extra_lines",
        "expansion_modules",
        "overrides",
        "effective",
        "keys_source",
        "file_template",
        "firmware",
        "last_directory",
        "directory",
    ] {
        assert!(view.get(key).is_some(), "manca {key}: {view}");
    }
    assert_eq!(view["mac"], MAC);
    assert_eq!(view["extension"], "101");
    assert_eq!(view["transport"], "udp");
    assert_eq!(view["lines"].as_array().unwrap().len(), 1);
    assert_eq!(view["expansion_modules"], 0);
    let got = send(
        &router,
        "GET",
        &format!("/api/v1/phones/{MAC_HEX}"),
        &admin,
        None,
    )
    .await;
    expect(&got, StatusCode::OK, "dettaglio");
    assert_eq!(got.body, view);
}

#[tokio::test]
async fn create_errors() {
    let cfx = fixture().await;
    let router = cfx.router();
    let (_, admin) = cfx.admin().await;
    add_phone(&router, &admin, phone_body(MAC_HEX, "T54W", Some("101"))).await;
    for (body, status, code, field) in [
        (
            phone_body("zz", "T54W", None),
            StatusCode::UNPROCESSABLE_ENTITY,
            "validation",
            Some("mac"),
        ),
        (
            phone_body("805ec0aa1602", "D785", None),
            StatusCode::UNPROCESSABLE_ENTITY,
            "validation",
            Some("model"),
        ),
        (
            phone_body("80-5E-C0-AA-16-01", "T54W", None),
            StatusCode::CONFLICT,
            "conflict",
            None,
        ),
        (
            phone_body("805ec0aa1603", "T54W", Some("101")),
            StatusCode::CONFLICT,
            "conflict",
            None,
        ),
        (
            phone_body("805ec0aa1604", "T54W", Some("999")),
            StatusCode::UNPROCESSABLE_ENTITY,
            "validation",
            Some("extension"),
        ),
    ] {
        let reply = send(
            &router,
            "POST",
            "/api/v1/phones",
            &admin,
            Some(body.clone()),
        )
        .await;
        assert_eq!(reply.status, status, "{body}: {}", reply.body);
        assert_eq!(reply.code(), code, "{body}");
        assert_eq!(reply.field(), field, "{body}");
    }
    let full = send(
        &router,
        "POST",
        "/api/v1/phones",
        &admin,
        Some(phone_body("805ec0aa1603", "T54W", Some("101"))),
    )
    .await;
    assert_eq!(
        full.body["error"]["message"],
        yggdrasil_telephony::provisioning::full_message("101", 1, 1)
    );
    assert_eq!(
        send(&router, "GET", "/api/v1/phones", &admin, None)
            .await
            .body["items"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
}

/// Il doppione nello stesso tenant dà 409 col testo fisso, senza nomi di
/// tenant; lo stesso MAC in un altro tenant è un altro telefono (l'inventario
/// è per tenant: Ruling T1-a).
#[tokio::test]
async fn mac_conflict_text_fixed_inventory_per_tenant() {
    let cfx = fixture().await;
    let router = cfx.router();
    let (_, admin) = cfx.admin().await;
    add_phone(&router, &admin, phone_body(MAC_HEX, "T54W", None)).await;
    let duplicate = send(
        &router,
        "POST",
        "/api/v1/phones",
        &admin,
        Some(phone_body("80:5E:C0:AA:16:01", "T54W", None)),
    )
    .await;
    expect(&duplicate, StatusCode::CONFLICT, "doppione");
    assert_eq!(duplicate.code(), "conflict");
    assert_eq!(duplicate.body["error"]["message"], TEXT);
    assert!(!duplicate.body.to_string().contains("acme"));
    // Lo stesso MAC in beta è un altro telefono (201 nel dominio).
    let mac = Mac::parse(MAC_HEX).unwrap();
    let input = PhoneInput {
        mac: MAC.to_string(),
        vendor: Vendor::Yealink,
        model: "T54W".to_string(),
        extension: None,
        transport: Default::default(),
        label: Some("Di beta".to_string()),
        extra_lines: None,
        expansion_modules: None,
        overrides: None,
    };
    create_phone(&cfx.beta.db, &input).await.unwrap();
    let theirs = find_phone(&cfx.acme().db, &mac).await.unwrap().unwrap();
    assert_eq!(theirs.label.as_deref(), Some("Reception"));
    let listed = send(&router, "GET", "/api/v1/phones", &admin, None).await;
    assert_eq!(macs(&listed), [MAC]);
}

#[tokio::test]
async fn path_mac_forms() {
    let cfx = fixture().await;
    let router = cfx.router();
    let (_, admin) = cfx.admin().await;
    add_phone(&router, &admin, phone_body(MAC_HEX, "T54W", None)).await;
    for form in ["805ec0aa1601", "80:5e:c0:aa:16:01", "80-5E-C0-AA-16-01"] {
        let reply = send(
            &router,
            "GET",
            &format!("/api/v1/phones/{form}"),
            &admin,
            None,
        )
        .await;
        expect(&reply, StatusCode::OK, form);
        assert_eq!(reply.body["mac"], MAC, "{form}");
    }
    for (method, uri) in [
        ("GET", "/api/v1/phones/zz"),
        ("GET", "/api/v1/phones/zz/keys"),
        ("GET", "/api/v1/phones/zz/preview"),
        ("DELETE", "/api/v1/phones/zz"),
        ("GET", "/api/v1/phones/001122334455"),
    ] {
        let reply = send(&router, method, uri, &admin, None).await;
        expect(&reply, StatusCode::NOT_FOUND, uri);
        assert_eq!(reply.code(), "not_found", "{uri}");
    }
    let reply = send(
        &router,
        "PATCH",
        "/api/v1/phones/zz",
        &admin,
        Some(json!({"label": "x"})),
    )
    .await;
    expect(&reply, StatusCode::NOT_FOUND, "patch");
}

#[tokio::test]
async fn patch_absent_keeps_null_clears() {
    let cfx = fixture().await;
    let router = cfx.router();
    let (_, admin) = cfx.admin().await;
    let mut body = phone_body(MAC_HEX, "T54W", Some("101"));
    body["transport"] = json!("tcp");
    body["extra_lines"] = json!([{"line": 2, "extension": "102"}]);
    body["overrides"] = json!({"timezone": "Europe/Rome"});
    add_phone(&router, &admin, body).await;
    let uri = format!("/api/v1/phones/{MAC_HEX}");
    let reply = send(
        &router,
        "PATCH",
        &uri,
        &admin,
        Some(json!({"label": "Sala"})),
    )
    .await;
    expect(&reply, StatusCode::OK, "etichetta");
    assert_eq!(reply.body["label"], "Sala");
    assert_eq!(reply.body["extension"], "101");
    assert_eq!(reply.body["transport"], "tcp");
    assert_eq!(
        reply.body["extra_lines"],
        json!([{"line": 2, "extension": "102"}])
    );
    assert_eq!(reply.body["overrides"]["timezone"], "Europe/Rome");
    let reply = send(
        &router,
        "PATCH",
        &uri,
        &admin,
        Some(json!({"extension": null})),
    )
    .await;
    expect(&reply, StatusCode::OK, "interno tolto");
    assert!(reply.body["extension"].is_null());
    assert_eq!(reply.body["label"], "Sala");
    // Resta la linea in più.
    assert_eq!(reply.body["lines"].as_array().unwrap().len(), 1);
    assert_eq!(reply.body["extra_lines"].as_array().unwrap().len(), 1);
    let reply = send(&router, "PATCH", &uri, &admin, Some(json!({"label": null}))).await;
    expect(&reply, StatusCode::OK, "etichetta tolta");
    assert!(reply.body["label"].is_null());
    // Si rimette l'interno e si cambiano le liste intere.
    let reply = send(
        &router,
        "PATCH",
        &uri,
        &admin,
        Some(json!({"extension": "103", "extra_lines": [], "overrides": {}, "transport": "udp"})),
    )
    .await;
    expect(&reply, StatusCode::OK, "sostituzioni");
    assert_eq!(reply.body["extension"], "103");
    assert_eq!(reply.body["extra_lines"], json!([]));
    assert_eq!(reply.body["transport"], "udp");
    assert!(reply.body["overrides"]["timezone"].is_null());
}

#[tokio::test]
async fn patch_mac_in_body_422() {
    let cfx = fixture().await;
    let router = cfx.router();
    let (_, admin) = cfx.admin().await;
    add_phone(&router, &admin, phone_body(MAC_HEX, "T54W", None)).await;
    let reply = send(
        &router,
        "PATCH",
        &format!("/api/v1/phones/{MAC_HEX}"),
        &admin,
        Some(json!({"mac": "805ec0aa1699", "label": "Altro"})),
    )
    .await;
    expect(&reply, StatusCode::UNPROCESSABLE_ENTITY, "mac nel corpo");
    assert_eq!(reply.field(), Some("mac"));
    let reply = send(
        &router,
        "GET",
        &format!("/api/v1/phones/{MAC_HEX}"),
        &admin,
        None,
    )
    .await;
    assert_eq!(reply.body["label"], "Reception");
}

/// Un campo sbagliato fra quelli del corpo annulla tutto: telefono invariato,
/// nessuna notifica e nessuna voce d'audit.
#[tokio::test]
async fn patch_validates_before_writing() {
    let cfx = fixture().await;
    let router = cfx.router();
    let (_, admin) = cfx.admin().await;
    let mut body = phone_body(MAC_HEX, "T54W", Some("101"));
    body["extra_lines"] = json!([{"line": 5, "extension": "102"}]);
    add_phone(&router, &admin, body).await;
    let uri = format!("/api/v1/phones/{MAC_HEX}");
    let before = send(&router, "GET", &uri, &admin, None).await.body;
    let updates = cfx.audit("phone.update").await.len();
    let counter = ReloadCounter::start(cfx.state()).await;
    for (body, field) in [
        // Un modello con meno linee: la linea 5 salvata non ci sta più.
        (json!({"model": "T31G", "label": "Nuova"}), "extra_lines"),
        (
            json!({"label": "Nuova", "extra_lines": [{"line": 99, "extension": "103"}]}),
            "extra_lines",
        ),
        (json!({"label": "Nuova", "model": "D785"}), "model"),
        (
            json!({"label": "Nuova", "expansion_modules": 9}),
            "expansion_modules",
        ),
        (json!({"label": "Nuova", "extension": "999"}), "extension"),
    ] {
        let reply = send(&router, "PATCH", &uri, &admin, Some(body.clone())).await;
        assert_eq!(
            reply.status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{body}: {}",
            reply.body
        );
        assert!(reply.field().is_some(), "{body}: {}", reply.body);
        let _ = field;
    }
    assert_eq!(send(&router, "GET", &uri, &admin, None).await.body, before);
    assert_eq!(cfx.audit("phone.update").await.len(), updates);
    assert_eq!(counter.settled().await, 0);
}

/// Un `PATCH` riuscito non rigenera Asterisk (Ruling T1-b) e scrive una voce.
#[tokio::test]
async fn patch_one_reload() {
    let cfx = fixture().await;
    let router = cfx.router();
    let (_, admin) = cfx.admin().await;
    add_phone(&router, &admin, phone_body(MAC_HEX, "T54W", Some("101"))).await;
    let counter = ReloadCounter::start(cfx.state()).await;
    let reply = send(
        &router,
        "PATCH",
        &format!("/api/v1/phones/{MAC_HEX}"),
        &admin,
        Some(json!({"label": "Sala", "transport": "tcp", "extension": "102"})),
    )
    .await;
    expect(&reply, StatusCode::OK, "patch");
    assert_eq!(counter.settled().await, 0);
    assert_eq!(cfx.audit("phone.update").await.len(), 1);
}

#[tokio::test]
async fn unknown_field_and_empty_patch_422() {
    let cfx = fixture().await;
    let router = cfx.router();
    let (_, admin) = cfx.admin().await;
    add_phone(&router, &admin, phone_body(MAC_HEX, "T54W", None)).await;
    let uri = format!("/api/v1/phones/{MAC_HEX}");
    for (method, path, body) in [
        ("PATCH", uri.as_str(), json!({})),
        ("PATCH", uri.as_str(), json!({"colore": "rosso"})),
        ("PATCH", uri.as_str(), json!({"_id": "x"})),
        ("PATCH", uri.as_str(), json!({"transport": "quic"})),
        ("PATCH", uri.as_str(), json!({"extra_lines": "no"})),
        (
            "POST",
            "/api/v1/phones",
            json!({"mac": "805ec0aa1602", "vendor": "yealink", "model": "T54W", "colore": "rosso"}),
        ),
        (
            "POST",
            "/api/v1/phones",
            json!({"mac": "805ec0aa1602", "vendor": "yealink"}),
        ),
        (
            "PUT",
            &format!("{uri}/keys"),
            json!({"mode": "inherit", "altro": 1}),
        ),
        (
            "PUT",
            "/api/v1/phone-templates/yealink/T54W",
            json!({"keys": [], "altro": 1}),
        ),
    ] {
        let reply = send(&router, method, path, &admin, Some(body.clone())).await;
        assert_eq!(
            reply.status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{method} {path} {body}: {}",
            reply.body
        );
        assert_eq!(reply.code(), "validation", "{method} {path} {body}");
    }
    assert_eq!(
        send(&router, "GET", "/api/v1/phones", &admin, None)
            .await
            .body["items"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
}

#[tokio::test]
async fn delete_204_then_404() {
    let cfx = fixture().await;
    let router = cfx.router();
    let (_, admin) = cfx.admin().await;
    add_phone(&router, &admin, phone_body(MAC_HEX, "T54W", Some("101"))).await;
    let uri = format!("/api/v1/phones/{MAC_HEX}");
    let reply = send(&router, "DELETE", &uri, &admin, None).await;
    expect(&reply, StatusCode::NO_CONTENT, "cancellazione");
    for method in ["GET", "DELETE"] {
        let reply = send(&router, method, &uri, &admin, None).await;
        expect(&reply, StatusCode::NOT_FOUND, method);
    }
    // L'interno torna libero.
    add_phone(
        &router,
        &admin,
        phone_body("805ec0aa1602", "T54W", Some("101")),
    )
    .await;
}

// --- Anteprima ---

#[tokio::test]
async fn preview_text_masked_no_store() {
    let cfx = fixture().await;
    let router = cfx.router();
    let (_, admin) = cfx.admin().await;
    add_phone(&router, &admin, phone_body(MAC_HEX, "T54W", Some("101"))).await;
    configure_platform(&cfx).await;
    let token = peek_settings(&cfx.acme().db).await.unwrap().unwrap().token;
    let password = find_extension(&cfx.acme().db, "101")
        .await
        .unwrap()
        .unwrap()
        .sip_password;
    let (status, headers, text) = send_text(
        &router,
        &format!("/api/v1/phones/{MAC_HEX}/preview"),
        &admin,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    assert_eq!(
        headers[header::CONTENT_TYPE].to_str().unwrap(),
        "text/plain; charset=utf-8"
    );
    assert_eq!(headers[header::CACHE_CONTROL].to_str().unwrap(), "no-store");
    assert!(!text.contains(&token), "{text}");
    assert!(!text.contains(&password), "{text}");
    assert!(text.contains("********"), "{text}");
    assert!(text.contains("<token>"), "{text}");
    assert!(text.contains("sip.example.it"), "{text}");
}

/// Il file personalizzato (che può contenere segreti scritti a mano) entra
/// solo con `Scrittura`; con `Lettura` c'è il file generato.
#[tokio::test]
async fn preview_custom_file_only_with_write() {
    let cfx = fixture().await;
    let router = cfx.router();
    let (_, admin) = cfx.admin().await;
    add_phone(&router, &admin, phone_body(MAC_HEX, "T54W", Some("101"))).await;
    configure_platform(&cfx).await;
    let marker = "pin-admin-scritto-a-mano-4711";
    service::put_file_template(
        cfx.state(),
        cfx.acme(),
        "test",
        "yealink",
        "T54W",
        FileTemplateInput {
            mode: TemplateMode::Extra,
            source: format!("static.security.user_password = admin:{marker}\n"),
        },
    )
    .await
    .unwrap();
    let writer = cfx
        .app("scrittore", &[(Module::Phones, Level::Scrittura)])
        .await;
    let reader = cfx
        .app("lettore", &[(Module::Phones, Level::Lettura)])
        .await;
    let uri = format!("/api/v1/phones/{MAC_HEX}/preview");
    let (status, _, full) = send_text(&router, &uri, &writer.auth).await;
    assert_eq!(status, StatusCode::OK, "{full}");
    assert!(full.contains(marker), "{full}");
    let (status, _, read) = send_text(&router, &uri, &reader.auth).await;
    assert_eq!(status, StatusCode::OK, "{read}");
    assert!(!read.contains(marker), "{read}");
    assert!(read.contains("********"), "{read}");
    // Con una sessione che ha `Scrittura` (amministratore) come con
    // l'applicazione.
    let (_, text) = {
        let (status, _, text) = send_text(&router, &uri, &admin).await;
        (status, text)
    };
    assert!(text.contains(marker));
}

/// Con tutti i permessi del rendering occupati l'anteprima con il file
/// personalizzato è 503 `unavailable` con `Retry-After: 5`.
#[tokio::test]
async fn preview_render_busy_503() {
    let cfx = fixture().await;
    let router = cfx.router();
    let (_, admin) = cfx.admin().await;
    add_phone(&router, &admin, phone_body(MAC_HEX, "T54W", Some("101"))).await;
    configure_platform(&cfx).await;
    service::put_file_template(
        cfx.state(),
        cfx.acme(),
        "test",
        "yealink",
        "T54W",
        FileTemplateInput {
            mode: TemplateMode::Extra,
            source: "static.security.user_password = admin:occupato\n".to_string(),
        },
    )
    .await
    .unwrap();
    let held = cfx
        .state()
        .provisioning
        .renders
        .clone()
        .acquire_many_owned(MAX_RENDERS as u32)
        .await
        .unwrap();
    let reply = send(
        &router,
        "GET",
        &format!("/api/v1/phones/{MAC_HEX}/preview"),
        &admin,
        None,
    )
    .await;
    assert_eq!(reply.status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(reply.code(), "unavailable");
    assert_eq!(reply.headers[header::RETRY_AFTER], "5");
    drop(held);
    let (status, _, _) = send_text(
        &router,
        &format!("/api/v1/phones/{MAC_HEX}/preview"),
        &admin,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
}

// --- Tasti e modelli ---

#[tokio::test]
async fn keys_inherit_custom() {
    let cfx = fixture().await;
    let router = cfx.router();
    let (_, admin) = cfx.admin().await;
    add_phone(&router, &admin, phone_body(MAC_HEX, "T54W", Some("101"))).await;
    let uri = format!("/api/v1/phones/{MAC_HEX}/keys");
    let view = send(&router, "GET", &uri, &admin, None).await;
    expect(&view, StatusCode::OK, "tasti");
    assert_eq!(
        view.body,
        json!({"mode": "inherit", "keys": [], "effective": [], "warnings": []})
    );
    let custom = send(
        &router,
        "PUT",
        &uri,
        &admin,
        Some(json!({"mode": "custom", "keys": [
            {"module": 0, "index": 2, "kind": {"type": "speed_dial", "number": "333"}, "label": "  Bar  "}
        ]})),
    )
    .await;
    expect(&custom, StatusCode::OK, "custom");
    assert_eq!(custom.body["mode"], "custom");
    assert_eq!(custom.body["keys"][0]["label"], "Bar");
    assert_eq!(custom.body["effective"][0]["index"], 2);
    assert_eq!(
        send(&router, "GET", &uri, &admin, None).await.body,
        custom.body
    );
    let back = send(
        &router,
        "PUT",
        &uri,
        &admin,
        Some(json!({"mode": "inherit"})),
    )
    .await;
    expect(&back, StatusCode::OK, "inherit");
    assert_eq!(back.body["mode"], "inherit");
    assert_eq!(back.body["keys"], json!([]));
    // `custom` senza tasti: 422 su `keys`.
    let reply = send(
        &router,
        "PUT",
        &uri,
        &admin,
        Some(json!({"mode": "custom"})),
    )
    .await;
    expect(&reply, StatusCode::UNPROCESSABLE_ENTITY, "senza tasti");
    assert_eq!(reply.field(), Some("keys"));
}

#[tokio::test]
async fn keys_invalid_rows() {
    let cfx = fixture().await;
    let router = cfx.router();
    let (_, admin) = cfx.admin().await;
    add_phone(&router, &admin, phone_body(MAC_HEX, "T54W", Some("101"))).await;
    let reply = send(
        &router,
        "PUT",
        &format!("/api/v1/phones/{MAC_HEX}/keys"),
        &admin,
        Some(json!({"mode": "custom", "keys": [
            {"module": 0, "index": 99, "kind": {"type": "line", "line": 1}},
            blf(3, "999"),
            {"module": 1, "index": 1, "kind": {"type": "line", "line": 1}},
        ]})),
    )
    .await;
    expect(&reply, StatusCode::UNPROCESSABLE_ENTITY, "tasti non validi");
    assert_eq!(reply.code(), "validation");
    let rows = reply.body["error"]["rows"].as_array().unwrap();
    assert!(!rows.is_empty(), "{}", reply.body);
    for row in rows {
        assert!(row["module"].is_number(), "{row}");
        assert!(row["index"].is_number(), "{row}");
        assert!(row["message"].is_string(), "{row}");
    }
    assert_eq!(rows[0]["module"], 0);
    assert_eq!(rows[0]["index"], 99);
    // Nulla è stato salvato.
    let view = send(
        &router,
        "GET",
        &format!("/api/v1/phones/{MAC_HEX}/keys"),
        &admin,
        None,
    )
    .await;
    assert_eq!(view.body["mode"], "inherit");
}

#[tokio::test]
async fn catalog_filters() {
    let cfx = fixture().await;
    let router = cfx.router();
    let (_, admin) = cfx.admin().await;
    assert!(MODELS.len() <= 200);
    let all = send(
        &router,
        "GET",
        "/api/v1/phone-models?limit=200",
        &admin,
        None,
    )
    .await;
    expect(&all, StatusCode::OK, "catalogo");
    assert!(all.body["next_cursor"].is_null());
    let items = all.body["items"].as_array().unwrap();
    assert_eq!(items.len(), MODELS.len());
    // L'ordine del catalogo.
    let models: Vec<&str> = items.iter().map(|m| m["model"].as_str().unwrap()).collect();
    let expected: Vec<&str> = MODELS.iter().map(|m| m.model).collect();
    assert_eq!(models, expected);
    let vendors: BTreeSet<&str> = items
        .iter()
        .map(|m| m["vendor"].as_str().unwrap())
        .collect();
    assert_eq!(
        vendors,
        BTreeSet::from([
            "yealink",
            "snom",
            "grandstream",
            "fanvil",
            "poly",
            "gigaset"
        ])
    );
    for key in [
        "vendor",
        "model",
        "kind",
        "lines",
        "keys",
        "line_keys",
        "expansion",
    ] {
        assert!(items[0].get(key).is_some(), "manca {key}");
    }
    let snom = send(
        &router,
        "GET",
        "/api/v1/phone-models?vendor=snom",
        &admin,
        None,
    )
    .await;
    let snom = snom.body["items"].as_array().unwrap().clone();
    assert!(!snom.is_empty());
    assert!(snom.iter().all(|m| m["vendor"] == "snom"));
    let dect = send(
        &router,
        "GET",
        "/api/v1/phone-models?kind=dect_base",
        &admin,
        None,
    )
    .await;
    let dect = dect.body["items"].as_array().unwrap().clone();
    assert!(!dect.is_empty());
    assert!(dect.iter().all(|m| m["kind"] == "dect_base"));
    let both = send(
        &router,
        "GET",
        "/api/v1/phone-models?vendor=yealink&kind=dect_base",
        &admin,
        None,
    )
    .await;
    assert!(
        both.body["items"]
            .as_array()
            .unwrap()
            .iter()
            .all(|m| m["vendor"] == "yealink" && m["kind"] == "dect_base")
    );
    for query in ["vendor=xyz", "kind=altro"] {
        let reply = send(
            &router,
            "GET",
            &format!("/api/v1/phone-models?{query}"),
            &admin,
            None,
        )
        .await;
        expect(&reply, StatusCode::UNPROCESSABLE_ENTITY, query);
    }
    // Una pagina alla volta, nello stesso ordine.
    let mut seen = Vec::new();
    let mut cursor: Option<String> = None;
    loop {
        let uri = match &cursor {
            Some(cursor) => format!("/api/v1/phone-models?limit=7&cursor={cursor}"),
            None => "/api/v1/phone-models?limit=7".to_string(),
        };
        let page = send(&router, "GET", &uri, &admin, None).await;
        expect(&page, StatusCode::OK, &uri);
        seen.extend(
            page.body["items"]
                .as_array()
                .unwrap()
                .iter()
                .map(|m| m["model"].as_str().unwrap().to_string()),
        );
        cursor = page.body["next_cursor"].as_str().map(str::to_string);
        if cursor.is_none() {
            break;
        }
    }
    assert_eq!(seen, expected);
}

#[tokio::test]
async fn templates_crud() {
    let cfx = fixture().await;
    let router = cfx.router();
    let (_, admin) = cfx.admin().await;
    add_phone(&router, &admin, phone_body(MAC_HEX, "T54W", Some("101"))).await;
    let base = "/api/v1/phone-templates";
    let empty = send(&router, "GET", base, &admin, None).await;
    expect(&empty, StatusCode::OK, "elenco vuoto");
    assert_eq!(empty.body["items"], json!([]));
    // Fuori catalogo e senza modello: 404.
    for uri in [
        format!("{base}/yealink/ZZZ"),
        format!("{base}/nessuno/T54W"),
        format!("{base}/yealink/T57W"),
    ] {
        let reply = send(&router, "GET", &uri, &admin, None).await;
        expect(&reply, StatusCode::NOT_FOUND, &uri);
        assert_eq!(reply.code(), "not_found");
    }
    let uri = format!("{base}/yealink/T54W");
    let saved = send(
        &router,
        "PUT",
        &uri,
        &admin,
        Some(json!({"keys": [blf(1, "101")]})),
    )
    .await;
    expect(&saved, StatusCode::OK, "PUT");
    assert_eq!(saved.body["vendor"], "yealink");
    assert_eq!(saved.body["model"], "T54W");
    assert_eq!(saved.body["keys"][0]["kind"]["extension"], "101");
    let again = send(&router, "PUT", &uri, &admin, Some(json!({"keys": []}))).await;
    expect(&again, StatusCode::OK, "PUT di nuovo");
    assert_eq!(again.body["keys"], json!([]));
    send(
        &router,
        "PUT",
        &uri,
        &admin,
        Some(json!({"keys": [blf(1, "101"), blf(2, "102")]})),
    )
    .await;
    let list = send(&router, "GET", base, &admin, None).await;
    assert_eq!(
        list.body["items"],
        json!([{"vendor": "yealink", "model": "T54W", "keys": 2, "phones": 1}])
    );
    let filtered = send(&router, "GET", &format!("{base}?vendor=snom"), &admin, None).await;
    assert_eq!(filtered.body["items"], json!([]));
    let one = send(&router, "GET", &uri, &admin, None).await;
    expect(&one, StatusCode::OK, "GET");
    assert_eq!(one.body["keys"].as_array().unwrap().len(), 2);
    // Errori: modello fuori catalogo e base DECT 422 su `model`, tasti 422 con righe.
    for uri in [
        format!("{base}/yealink/ZZZ"),
        format!("{base}/yealink/W70B"),
    ] {
        let reply = send(&router, "PUT", &uri, &admin, Some(json!({"keys": []}))).await;
        expect(&reply, StatusCode::UNPROCESSABLE_ENTITY, &uri);
        assert_eq!(reply.field(), Some("model"), "{uri}");
    }
    let bad = send(
        &router,
        "PUT",
        &uri,
        &admin,
        Some(json!({"keys": [{"module": 0, "index": 99, "kind": {"type": "line", "line": 1}}]})),
    )
    .await;
    expect(&bad, StatusCode::UNPROCESSABLE_ENTITY, "tasti non validi");
    assert!(
        bad.body["error"]["rows"]
            .as_array()
            .is_some_and(|rows| !rows.is_empty())
    );
    let reply = send(&router, "DELETE", &uri, &admin, None).await;
    expect(&reply, StatusCode::NO_CONTENT, "DELETE");
    for method in ["DELETE", "GET"] {
        let reply = send(&router, method, &uri, &admin, None).await;
        expect(&reply, StatusCode::NOT_FOUND, method);
    }
    let reply = send(
        &router,
        "DELETE",
        &format!("{base}/yealink/ZZZ"),
        &admin,
        None,
    )
    .await;
    expect(&reply, StatusCode::NOT_FOUND, "DELETE fuori catalogo");
}

#[tokio::test]
async fn template_shows_in_inherited_keys() {
    let cfx = fixture().await;
    let router = cfx.router();
    let (_, admin) = cfx.admin().await;
    add_phone(&router, &admin, phone_body(MAC_HEX, "T54W", Some("101"))).await;
    service::put_template(
        cfx.state(),
        cfx.acme(),
        "test",
        "yealink",
        "T54W",
        serde_json::from_value(json!([blf(1, "102")])).unwrap(),
    )
    .await
    .unwrap();
    let view = send(
        &router,
        "GET",
        &format!("/api/v1/phones/{MAC_HEX}/keys"),
        &admin,
        None,
    )
    .await;
    expect(&view, StatusCode::OK, "tasti");
    assert_eq!(view.body["mode"], "inherit");
    assert_eq!(view.body["keys"][0]["kind"]["extension"], "102");
    assert_eq!(view.body["effective"][0]["action"]["type"], "blf");
    assert_eq!(view.body["effective"][0]["label"], "Anna Verdi");
    // Con tasti propri il modello non conta.
    let custom = send(
        &router,
        "PUT",
        &format!("/api/v1/phones/{MAC_HEX}/keys"),
        &admin,
        Some(json!({"mode": "custom", "keys": []})),
    )
    .await;
    assert_eq!(custom.body["effective"], json!([]));
}

// --- Comuni ---

/// Un telefono di `beta` non si vede né si tocca con le credenziali di `acme`.
#[tokio::test]
async fn other_tenant_not_found() {
    let cfx = fixture().await;
    let beta = &cfx.beta.db;
    let beta_input = PhoneInput {
        mac: "805ec0aa1699".to_string(),
        vendor: Vendor::Yealink,
        model: "T54W".to_string(),
        extension: None,
        transport: Default::default(),
        label: Some("Di beta".to_string()),
        extra_lines: None,
        expansion_modules: None,
        overrides: None,
    };
    create_phone(beta, &beta_input).await.unwrap();
    let router = cfx.router();
    let (_, admin) = cfx.admin().await;
    let list = send(&router, "GET", "/api/v1/phones", &admin, None).await;
    expect(&list, StatusCode::OK, "elenco");
    assert!(macs(&list).is_empty());
    for (method, uri, body) in [
        ("GET", "/api/v1/phones/805ec0aa1699", None),
        (
            "PATCH",
            "/api/v1/phones/805ec0aa1699",
            Some(json!({"label": "Presa"})),
        ),
        ("DELETE", "/api/v1/phones/805ec0aa1699", None),
        ("GET", "/api/v1/phones/805ec0aa1699/keys", None),
        (
            "PUT",
            "/api/v1/phones/805ec0aa1699/keys",
            Some(json!({"mode": "inherit"})),
        ),
        ("GET", "/api/v1/phones/805ec0aa1699/preview", None),
    ] {
        let reply = send(&router, method, uri, &admin, body).await;
        expect(&reply, StatusCode::NOT_FOUND, &format!("{method} {uri}"));
        assert_eq!(reply.code(), "not_found", "{method} {uri}");
    }
    let mac = Mac::parse("805ec0aa1699").unwrap();
    let kept = find_phone(beta, &mac).await.unwrap().unwrap();
    assert_eq!(kept.label.as_deref(), Some("Di beta"));
    // I modelli dei tasti sono per tenant.
    service::put_template(cfx.state(), &cfx.beta, "test", "yealink", "T54W", vec![])
        .await
        .unwrap();
    let reply = send(
        &router,
        "GET",
        "/api/v1/phone-templates/yealink/T54W",
        &admin,
        None,
    )
    .await;
    expect(&reply, StatusCode::NOT_FOUND, "modello di beta");
}

/// La password SIP e il token non compaiono in risposte, audit, log e `Debug`.
#[tokio::test]
async fn secrets_never_leak() {
    let logs = capture_logs();
    let cfx = fixture().await;
    let router = cfx.router();
    let (_, admin) = cfx.admin().await;
    configure_platform(&cfx).await;
    let token = peek_settings(&cfx.acme().db).await.unwrap().unwrap().token;
    let password = find_extension(&cfx.acme().db, "101")
        .await
        .unwrap()
        .unwrap()
        .sip_password;
    let created = add_phone(&router, &admin, phone_body(MAC_HEX, "T54W", Some("101"))).await;
    let mut seen = vec![created.to_string()];
    let uri = format!("/api/v1/phones/{MAC_HEX}");
    for (method, path, body) in [
        ("GET", uri.clone(), None),
        ("GET", "/api/v1/phones".to_string(), None),
        ("PATCH", uri.clone(), Some(json!({"label": "Sala"}))),
        ("GET", format!("{uri}/keys"), None),
        (
            "PUT",
            format!("{uri}/keys"),
            Some(json!({"mode": "custom", "keys": [blf(1, "102")]})),
        ),
        (
            "PUT",
            "/api/v1/phone-templates/yealink/T54W".to_string(),
            Some(json!({"keys": [blf(1, "103")]})),
        ),
        ("GET", "/api/v1/phone-templates".to_string(), None),
    ] {
        let reply = send(&router, method, &path, &admin, body).await;
        assert!(reply.status.is_success(), "{method} {path}: {}", reply.body);
        seen.push(reply.body.to_string());
    }
    let (_, _, preview) = send_text(&router, &format!("{uri}/preview"), &admin).await;
    seen.push(preview);
    for entry in cfx.audit_all().await {
        seen.push(format!("{entry:?}"));
    }
    let detail = service::get(cfx.state(), cfx.acme(), MAC_HEX)
        .await
        .unwrap();
    seen.push(format!("{detail:?}"));
    seen.push(format!(
        "{:?}",
        yggdrasil_server::api_v1::phones::PhoneView::from(detail)
    ));
    seen.push(logs.text());
    for text in seen {
        assert!(!text.contains(&token), "token in: {text}");
        assert!(!text.contains(&password), "password in: {text}");
    }
}

#[tokio::test]
async fn audit_entries_with_actor() {
    let cfx = fixture().await;
    let router = cfx.router();
    let (admin_id, admin) = cfx.admin().await;
    let app = cfx
        .app("scrittore", &[(Module::Phones, Level::Scrittura)])
        .await;
    for (auth, mac) in [(&admin, "805ec0aa1601"), (&app.auth, "805ec0aa1602")] {
        add_phone(&router, auth, phone_body(mac, "T54W", None)).await;
        let uri = format!("/api/v1/phones/{mac}");
        let r = send(&router, "PATCH", &uri, auth, Some(json!({"label": "Sala"}))).await;
        expect(&r, StatusCode::OK, "patch");
        let r = send(
            &router,
            "PUT",
            &format!("{uri}/keys"),
            auth,
            Some(json!({"mode": "custom", "keys": []})),
        )
        .await;
        expect(&r, StatusCode::OK, "tasti");
        let r = send(&router, "DELETE", &uri, auth, None).await;
        expect(&r, StatusCode::NO_CONTENT, "cancellazione");
    }
    for (auth, model) in [(&admin, "T54W"), (&app.auth, "T57W")] {
        let uri = format!("/api/v1/phone-templates/yealink/{model}");
        let r = send(&router, "PUT", &uri, auth, Some(json!({"keys": []}))).await;
        expect(&r, StatusCode::OK, "modello");
        let r = send(&router, "DELETE", &uri, auth, None).await;
        expect(&r, StatusCode::NO_CONTENT, "modello cancellato");
    }
    let pairs = |entries: Vec<yggdrasil_server::services::audit::AuditEntry>| {
        entries
            .into_iter()
            .map(|entry| (entry.user, entry.subject))
            .collect::<Vec<_>>()
    };
    let both = |first: &str, second: &str| {
        vec![
            (admin_id.clone(), first.to_string()),
            (app.actor.clone(), second.to_string()),
        ]
    };
    for action in ["phone.create", "phone.update", "phone.delete"] {
        assert_eq!(
            pairs(cfx.audit(action).await),
            both("80:5e:c0:aa:16:01", "80:5e:c0:aa:16:02"),
            "{action}"
        );
    }
    assert_eq!(
        pairs(cfx.audit("phone.keys").await),
        both("80:5e:c0:aa:16:01 propri", "80:5e:c0:aa:16:02 propri")
    );
    for action in ["phone_template.set", "phone_template.delete"] {
        assert_eq!(
            pairs(cfx.audit(action).await),
            both("yealink/T54W", "yealink/T57W"),
            "{action}"
        );
    }
}

#[tokio::test]
async fn openapi_lists_routes_and_schemas() {
    let document = serde_json::to_value(yggdrasil_server::api_v1::openapi()).unwrap();
    for (method, uri, _) in MATRIX {
        let path = uri
            .replace("805ec0aa1601", "{mac}")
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
    let preview = &document["paths"]["/api/v1/phones/{mac}/preview"]["get"]["responses"]["200"];
    assert!(
        preview["content"]["text/plain; charset=utf-8"].is_object(),
        "{preview}"
    );
    let schemas = &document["components"]["schemas"];
    for name in [
        "PhoneView",
        "PhoneRow",
        "PhoneWarning",
        "FixedWarning",
        "PhoneCreateBody",
        "PhonePatchBody",
        "KeysBody",
        "TemplateBody",
        "PhoneKeysView",
        "ModelRow",
        "TemplateRow",
        "TemplateView",
    ] {
        assert!(schemas[name].is_object(), "schema {name} assente");
    }
    // `PhoneView` è piatto: i campi della riga stanno allo stesso livello
    // (inline o per `allOf`).
    let view = serde_json::to_string(&schemas["PhoneView"]).unwrap();
    assert!(
        view.contains("last_fetch_at") || view.contains("PhoneRow"),
        "{view}"
    );
    assert!(schemas["PhoneView"]["allOf"][1]["properties"]["warnings"].is_object());
    assert!(schemas.get("PhoneDetail").is_none());
    // Gli avvisi: una stringa fissa oppure gli oggetti dei tasti e del firmware
    // (`untagged`, non `{"Key": …}`).
    let warning = &schemas["PhoneWarning"];
    let variants = warning["oneOf"].as_array().expect("PhoneWarning oneOf");
    assert_eq!(variants.len(), 3, "{warning}");
    let text = warning.to_string();
    assert!(
        !text.contains("\"Key\"") && !text.contains("\"Firmware\""),
        "{text}"
    );
    assert!(
        text.contains("KeyWarning") && text.contains("FirmwareWarning"),
        "{text}"
    );
    let fixed = serde_json::to_string(&schemas["FixedWarning"]).unwrap();
    for warning in [
        PhoneWarning::ProvisioningOff,
        PhoneWarning::FetchedOverHttp,
        PhoneWarning::OutsideAllowedNetworks,
        PhoneWarning::NeverFetched,
        PhoneWarning::TemplateInvalid,
        PhoneWarning::SecureConfigRefused,
        PhoneWarning::CertificateHostMismatch,
        PhoneWarning::DirectoryTruncated,
        PhoneWarning::DirectoryNeverFetched,
    ] {
        // La stringa che il servizio scrive deve stare nello schema.
        let name = serde_json::to_value(&warning).unwrap();
        assert!(
            fixed.contains(name.as_str().unwrap()),
            "{name} non in {fixed}"
        );
    }
    let body = &schemas["PhonePatchBody"];
    assert_eq!(body["additionalProperties"], false);
}
