//! Trunk nella v1 (Fase 4, pezzo 7a, spec §9): servizio e rotte, Task 3 del
//! piano. Fixture comune: `crate::config_v1`. Trunk e rotte delle fixture si
//! creano con il dominio (Ruling P10).

use crate::config_v1::{Auth, ConfigFx, ReloadCounter, config_fixture, reload_notified, send};

use axum::Router;
use axum::http::StatusCode;
use serde_json::{Value, json};
use yggdrasil_acl::{Level, Module};
use yggdrasil_telephony::route::TrunkGroup;
use yggdrasil_telephony::trunk::{TrunkAuthMode, TrunkOptions};

const TRUNKS: &str = "/api/v1/trunks";

/// Password dei trunk con registrazione delle fixture: non deve uscire mai.
const SECRET: &str = "SegretoTrunk42";

/// Trunk con registrazione del dominio, host `<name>.provider.test`.
async fn registration(cfx: &ConfigFx, name: &str) {
    yggdrasil_telephony::trunk::create_trunk(
        &cfx.acme().db,
        name,
        "Provider",
        &format!("{name}.provider.test"),
        5060,
        "utente",
        SECRET,
    )
    .await
    .unwrap();
}

/// Trunk `ip` del dominio (in attesa d'approvazione).
async fn ip(cfx: &ConfigFx, name: &str, host: &str) {
    yggdrasil_telephony::trunk::create_trunk_with_options(
        &cfx.acme().db,
        name,
        "Gateway",
        host,
        5060,
        "",
        "",
        &TrunkOptions {
            auth_mode: TrunkAuthMode::Ip,
            caller_id: None,
        },
    )
    .await
    .unwrap();
}

/// Rotta in uscita del dominio sul trunk `trunk_name`.
async fn outbound(cfx: &ConfigFx, name: &str, trunk_name: &str) {
    yggdrasil_telephony::route::create_outbound_route(
        &cfx.acme().db,
        name,
        10,
        "_0X.",
        0,
        "",
        &TrunkGroup::single(trunk_name),
        None,
    )
    .await
    .unwrap();
}

fn names(body: &Value) -> Vec<String> {
    body["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["name"].as_str().unwrap().to_string())
        .collect()
}

fn pjsip(cfx: &ConfigFx) -> String {
    std::fs::read_to_string(cfx.state().asterisk_config_dir.join("pjsip.conf")).unwrap_or_default()
}

/// Trunk `prov` con registrazione e un amministratore; la notifica di
/// reload lasciata dalla preparazione è consumata.
async fn seeded() -> (ConfigFx, Router, Auth) {
    let cfx = config_fixture().await;
    registration(&cfx, "prov").await;
    let router = cfx.router();
    let (_, admin) = cfx.admin().await;
    let _ = reload_notified(cfx.state()).await;
    (cfx, router, admin)
}

async fn get_trunk(router: &Router, admin: &Auth, name: &str) -> Value {
    let reply = send(router, "GET", &format!("{TRUNKS}/{name}"), admin, None).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    reply.body
}

// --- Permessi ---

/// Le 6 rotte del §9 con il livello che chiedono: un livello sotto è 403
/// `forbidden`, quello giusto passa la guardia (le scritture vanno su un
/// trunk che non c'è, o con un corpo vuoto, per non cambiare nulla).
#[tokio::test]
async fn permissions_matrix() {
    let (cfx, router, _) = seeded().await;
    let routes: [(&str, &str, Level, Option<Value>); 6] = [
        ("GET", TRUNKS, Level::Elenco, None),
        ("POST", TRUNKS, Level::Scrittura, Some(json!({}))),
        ("GET", "/api/v1/trunks/prov", Level::Lettura, None),
        (
            "PATCH",
            "/api/v1/trunks/assente",
            Level::Scrittura,
            Some(json!({"max_channels": 5})),
        ),
        ("DELETE", "/api/v1/trunks/assente", Level::Scrittura, None),
        (
            "PUT",
            "/api/v1/trunks/assente/tariff",
            Level::Scrittura,
            Some(json!({"tariff": []})),
        ),
    ];
    let none = cfx
        .app("nessuno", &[(Module::Routes, Level::Scrittura)])
        .await;
    let list = cfx.app("elenco", &[(Module::Trunks, Level::Elenco)]).await;
    let read = cfx
        .app("lettura", &[(Module::Trunks, Level::Lettura)])
        .await;
    let write = cfx
        .app("scrittura", &[(Module::Trunks, Level::Scrittura)])
        .await;
    let viewer = cfx.session("senza-trunk", &[]).await;
    for (method, uri, level, body) in routes {
        let (below, exact) = match level {
            Level::Elenco => (&none, &list),
            Level::Lettura => (&list, &read),
            _ => (&read, &write),
        };
        let reply = send(&router, method, uri, &below.auth, body.clone()).await;
        assert_eq!(reply.status, StatusCode::FORBIDDEN, "{method} {uri}");
        assert_eq!(reply.code(), "forbidden", "{method} {uri}");
        let reply = send(&router, method, uri, &viewer, body.clone()).await;
        assert_eq!(reply.status, StatusCode::FORBIDDEN, "{method} {uri}");
        let reply = send(&router, method, uri, &Auth::None, body.clone()).await;
        assert_eq!(reply.status, StatusCode::UNAUTHORIZED, "{method} {uri}");
        let reply = send(&router, method, uri, &exact.auth, body).await;
        assert!(
            ![StatusCode::FORBIDDEN, StatusCode::UNAUTHORIZED].contains(&reply.status),
            "{method} {uri}: {} {}",
            reply.status,
            reply.body
        );
        if method == "GET" {
            assert_eq!(reply.status, StatusCode::OK, "{method} {uri}");
        }
    }
}

// --- Creazione ---

/// Registrazione senza password: 422 su `password`, nulla creato. `ip`
/// senza credenziali: 201, in attesa d'approvazione. Una registrazione
/// completa: 201 senza la password nella risposta.
#[tokio::test]
async fn create_rules() {
    let (_cfx, router, admin) = seeded().await;
    let reply = send(
        &router,
        "POST",
        TRUNKS,
        &admin,
        Some(json!({
            "name": "senza", "display_name": "Senza", "host": "sip.example.test",
            "port": 5060, "username": "utente"
        })),
    )
    .await;
    assert_eq!(
        reply.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{}",
        reply.body
    );
    assert_eq!(reply.code(), "validation");
    assert_eq!(reply.field(), Some("password"));
    let reply = send(&router, "GET", &format!("{TRUNKS}/senza"), &admin, None).await;
    assert_eq!(reply.status, StatusCode::NOT_FOUND);

    let reply = send(
        &router,
        "POST",
        TRUNKS,
        &admin,
        Some(json!({
            "name": "gw", "display_name": "Gateway", "host": "192.0.2.10",
            "port": 5060, "auth_mode": "ip"
        })),
    )
    .await;
    assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.body);
    assert_eq!(reply.body["name"], "gw");
    assert_eq!(reply.body["auth_mode"], "ip");
    assert_eq!(reply.body["approval"], "pending");
    assert_eq!(reply.body["username"], "");
    assert_eq!(reply.body["transport"], "udp");
    assert_eq!(reply.body["encryption"], "nessuna");
    assert_eq!(reply.body["max_channels"], Value::Null);
    assert_eq!(reply.body["accepts_foreign_cli"], false);
    assert_eq!(reply.body["tariff"], json!([]));

    let reply = send(
        &router,
        "POST",
        TRUNKS,
        &admin,
        Some(json!({
            "name": "nuovo", "display_name": "Nuovo", "host": "sip.example.test",
            "port": 5060, "username": "utente", "password": SECRET,
            "caller_id": "0612345678"
        })),
    )
    .await;
    assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.body);
    assert_eq!(reply.body["auth_mode"], "registration");
    assert_eq!(reply.body["approval"], Value::Null);
    assert_eq!(reply.body["caller_id"], "0612345678");
    assert!(reply.body.get("password").is_none(), "{}", reply.body);

    // Nome già usato: 409 `duplicate` su `name`; campo sconosciuto: 422.
    let reply = send(
        &router,
        "POST",
        TRUNKS,
        &admin,
        Some(json!({
            "name": "nuovo", "display_name": "Nuovo", "host": "sip.example.test",
            "port": 5060, "username": "utente", "password": SECRET
        })),
    )
    .await;
    assert_eq!(reply.status, StatusCode::CONFLICT, "{}", reply.body);
    assert_eq!(reply.code(), "duplicate");
    assert_eq!(reply.field(), Some("name"));
    let reply = send(
        &router,
        "POST",
        TRUNKS,
        &admin,
        Some(json!({
            "name": "altro", "display_name": "Altro", "host": "192.0.2.11",
            "port": 5060, "auth_mode": "ip", "sconosciuto": 1
        })),
    )
    .await;
    assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(reply.code(), "validation");
}

// --- Modifica ---

/// Un campo assente resta, `null` toglie `caller_id` e `max_channels`; `{}`
/// è 422.
#[tokio::test]
async fn patch_absent_keeps_null_clears() {
    let (_cfx, router, admin) = seeded().await;
    let uri = format!("{TRUNKS}/prov");
    let reply = send(
        &router,
        "PATCH",
        &uri,
        &admin,
        Some(json!({"caller_id": "0612345678", "max_channels": 5})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.body["caller_id"], "0612345678");
    assert_eq!(reply.body["max_channels"], 5);

    let reply = send(
        &router,
        "PATCH",
        &uri,
        &admin,
        Some(json!({"display_name": "Nuovo nome"})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.body["display_name"], "Nuovo nome");
    assert_eq!(reply.body["caller_id"], "0612345678");
    assert_eq!(reply.body["max_channels"], 5);
    assert_eq!(reply.body["host"], "prov.provider.test");
    assert_eq!(reply.body["username"], "utente");
    assert_eq!(reply.body["accepts_foreign_cli"], false);

    let reply = send(
        &router,
        "PATCH",
        &uri,
        &admin,
        Some(json!({"caller_id": null, "max_channels": null})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.body["caller_id"], Value::Null);
    assert_eq!(reply.body["max_channels"], Value::Null);
    assert_eq!(reply.body["display_name"], "Nuovo nome");
    let stored = get_trunk(&router, &admin, "prov").await;
    assert_eq!(stored, reply.body);

    let reply = send(&router, "PATCH", &uri, &admin, Some(json!({}))).await;
    assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(reply.code(), "validation");
    let reply = send(
        &router,
        "PATCH",
        &uri,
        &admin,
        Some(json!({"sconosciuto": true})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(reply.code(), "validation");
    let reply = send(
        &router,
        "PATCH",
        "/api/v1/trunks/assente",
        &admin,
        Some(json!({"max_channels": 2})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::NOT_FOUND);
}

/// Un `PATCH` senza `password` su un trunk con registrazione tiene quella
/// salvata: nel `pjsip.conf` generato resta la stessa, sia cambiando solo
/// il limite sia cambiando i campi del trunk.
#[tokio::test]
async fn patch_keeps_stored_password() {
    let (cfx, router, admin) = seeded().await;
    let uri = format!("{TRUNKS}/prov");
    let line = format!("password = {SECRET}");
    for body in [
        json!({"max_channels": 4}),
        json!({"display_name": "Altro nome", "host": "sip2.provider.test", "username": "nuovo"}),
    ] {
        let reply = send(&router, "PATCH", &uri, &admin, Some(body.clone())).await;
        assert_eq!(reply.status, StatusCode::OK, "{body}: {}", reply.body);
        let conf = pjsip(&cfx);
        assert!(conf.contains(&line), "{body}: {conf}");
    }
    let trunk = get_trunk(&router, &admin, "prov").await;
    assert_eq!(trunk["max_channels"], 4);
    assert_eq!(trunk["username"], "nuovo");
    assert_eq!(trunk["host"], "sip2.provider.test");
    let stored = yggdrasil_telephony::trunk::find_trunk(&cfx.acme().db, "prov")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(stored.password, SECRET);

    // Con una password nuova si cambia.
    let reply = send(
        &router,
        "PATCH",
        &uri,
        &admin,
        Some(json!({"password": "NuovaPassword9"})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert!(pjsip(&cfx).contains("password = NuovaPassword9"));
    assert!(!pjsip(&cfx).contains(&line));
}

/// Da `ip` a registrazione senza password: 422 su `password`, il trunk
/// resta `ip`. Con la password passa e l'approvazione sparisce.
#[tokio::test]
async fn patch_ip_to_registration_needs_password() {
    let (cfx, router, admin) = seeded().await;
    ip(&cfx, "gw", "192.0.2.10").await;
    let uri = format!("{TRUNKS}/gw");
    let reply = send(
        &router,
        "PATCH",
        &uri,
        &admin,
        Some(json!({"auth_mode": "registration", "username": "utente"})),
    )
    .await;
    assert_eq!(
        reply.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{}",
        reply.body
    );
    assert_eq!(reply.code(), "validation");
    assert_eq!(reply.field(), Some("password"));
    assert!(!reload_notified(cfx.state()).await);
    let trunk = get_trunk(&router, &admin, "gw").await;
    assert_eq!(trunk["auth_mode"], "ip");
    assert_eq!(trunk["approval"], "pending");

    let reply = send(
        &router,
        "PATCH",
        &uri,
        &admin,
        Some(json!({"auth_mode": "registration", "username": "utente", "password": SECRET})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.body["auth_mode"], "registration");
    assert_eq!(reply.body["approval"], Value::Null);
    assert_eq!(reply.body["username"], "utente");
}

/// Ogni campo è controllato prima della prima scrittura: limite valido e
/// host condiviso con un trunk `ip` (409 `conflict`, Ruling P12), nome
/// valido e limite fuori intervallo, CLI estraneo e cifratura senza TLS
/// (422 sul campo). Il trunk non cambia e non c'è notifica di reload.
#[tokio::test]
async fn patch_validates_before_writing() {
    let (cfx, router, admin) = seeded().await;
    ip(&cfx, "gw", "192.0.2.10").await;
    let uri = format!("{TRUNKS}/prov");
    let before = get_trunk(&router, &admin, "prov").await;
    let _ = reload_notified(cfx.state()).await;

    let reply = send(
        &router,
        "PATCH",
        &uri,
        &admin,
        Some(json!({"max_channels": 5, "host": "192.0.2.10"})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::CONFLICT, "{}", reply.body);
    assert_eq!(reply.code(), "conflict");
    assert!(!reload_notified(cfx.state()).await);
    assert_eq!(get_trunk(&router, &admin, "prov").await, before);

    let cases = [
        (
            json!({"display_name": "Cambiato", "max_channels": 0}),
            "max_channels",
        ),
        (
            json!({"accepts_foreign_cli": true, "encryption": "obbligatoria"}),
            "encryption",
        ),
        (
            json!({"max_channels": 3, "caller_id": "non un numero"}),
            "caller_id",
        ),
        (
            json!({"accepts_foreign_cli": true, "host": "host non valido"}),
            "host",
        ),
    ];
    for (body, field) in cases {
        let reply = send(&router, "PATCH", &uri, &admin, Some(body.clone())).await;
        assert_eq!(
            reply.status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{body}: {}",
            reply.body
        );
        assert_eq!(reply.code(), "validation", "{body}");
        assert_eq!(reply.field(), Some(field), "{body}: {}", reply.body);
        assert!(!reload_notified(cfx.state()).await, "{body}");
        assert_eq!(get_trunk(&router, &admin, "prov").await, before, "{body}");
    }
}

/// Limite e CLI estraneo insieme (e con un campo del trunk): una sola
/// rigenerazione.
#[tokio::test]
async fn patch_one_reload() {
    let (cfx, router, admin) = seeded().await;
    let uri = format!("{TRUNKS}/prov");
    for body in [
        json!({"max_channels": 3, "accepts_foreign_cli": true}),
        json!({"display_name": "Altro", "max_channels": 7, "accepts_foreign_cli": false}),
    ] {
        let counter = ReloadCounter::start(cfx.state()).await;
        let reply = send(&router, "PATCH", &uri, &admin, Some(body.clone())).await;
        assert_eq!(reply.status, StatusCode::OK, "{body}: {}", reply.body);
        assert_eq!(counter.settled().await, 1, "{body}");
        assert_eq!(reply.body["max_channels"], body["max_channels"]);
        assert_eq!(
            reply.body["accepts_foreign_cli"],
            body["accepts_foreign_cli"]
        );
    }
}

/// Un trunk `ip` approvato torna in attesa se cambia host; il solo limite
/// non tocca l'approvazione.
#[tokio::test]
async fn ip_trunk_back_to_pending() {
    let (cfx, router, admin) = seeded().await;
    ip(&cfx, "gw", "192.0.2.10").await;
    assert!(
        yggdrasil_telephony::trunk::approve_trunk(&cfx.acme().db, "gw", "192.0.2.10", 5060)
            .await
            .unwrap()
    );
    let uri = format!("{TRUNKS}/gw");
    let reply = send(
        &router,
        "PATCH",
        &uri,
        &admin,
        Some(json!({"max_channels": 2})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.body["approval"], "approved");
    let reply = send(
        &router,
        "PATCH",
        &uri,
        &admin,
        Some(json!({"display_name": "Solo il nome"})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.body["approval"], "approved");

    let reply = send(
        &router,
        "PATCH",
        &uri,
        &admin,
        Some(json!({"host": "192.0.2.20"})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.body["host"], "192.0.2.20");
    assert_eq!(reply.body["approval"], "pending");
    assert_eq!(reply.body["max_channels"], 2);
}

// --- Listino ---

/// `PUT …/tariff`: 200 con il trunk; prefisso non valido 422 su `tariff`;
/// trunk assente 404.
#[tokio::test]
async fn tariff_put() {
    let (_cfx, router, admin) = seeded().await;
    let uri = format!("{TRUNKS}/prov/tariff");
    let tariff = json!([
        {"prefix": "39", "per_minute": 120, "setup": 0},
        {"prefix": "393", "per_minute": 900, "setup": 50}
    ]);
    let reply = send(
        &router,
        "PUT",
        &uri,
        &admin,
        Some(json!({"tariff": tariff})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.body["name"], "prov");
    assert_eq!(reply.body["tariff"], tariff);

    for bad in [
        json!({"tariff": [{"prefix": "abc", "per_minute": 1, "setup": 0}]}),
        json!({"tariff": [
            {"prefix": "39", "per_minute": 1, "setup": 0},
            {"prefix": "39", "per_minute": 2, "setup": 0}
        ]}),
        json!({"tariff": [{"prefix": "39", "per_minute": 99_999_999, "setup": 0}]}),
    ] {
        let reply = send(&router, "PUT", &uri, &admin, Some(bad.clone())).await;
        assert_eq!(
            reply.status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{bad}: {}",
            reply.body
        );
        assert_eq!(reply.code(), "validation");
        assert_eq!(reply.field(), Some("tariff"), "{bad}");
    }
    let reply = send(
        &router,
        "PUT",
        &uri,
        &admin,
        Some(json!({"tariff": [], "altro": 1})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
    let trunk = get_trunk(&router, &admin, "prov").await;
    assert_eq!(trunk["tariff"], tariff);

    let reply = send(&router, "PUT", &uri, &admin, Some(json!({"tariff": []}))).await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(reply.body["tariff"], json!([]));
    let reply = send(
        &router,
        "PUT",
        "/api/v1/trunks/assente/tariff",
        &admin,
        Some(json!({"tariff": []})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::NOT_FOUND);
}

// --- Cancellazione ---

/// 204; un trunk usato da una rotta è 409 `in_use` con la rotta; assente
/// 404.
#[tokio::test]
async fn delete_204_and_in_use() {
    let (cfx, router, admin) = seeded().await;
    registration(&cfx, "libero").await;
    outbound(&cfx, "uscita", "prov").await;
    let reply = send(&router, "DELETE", &format!("{TRUNKS}/prov"), &admin, None).await;
    assert_eq!(reply.status, StatusCode::CONFLICT, "{}", reply.body);
    assert_eq!(reply.code(), "in_use");
    assert_eq!(reply.users(), vec!["uscita".to_string()]);
    get_trunk(&router, &admin, "prov").await;

    let reply = send(&router, "DELETE", &format!("{TRUNKS}/libero"), &admin, None).await;
    assert_eq!(reply.status, StatusCode::NO_CONTENT);
    assert_eq!(reply.body, Value::Null);
    let reply = send(&router, "DELETE", &format!("{TRUNKS}/libero"), &admin, None).await;
    assert_eq!(reply.status, StatusCode::NOT_FOUND);
    assert_eq!(reply.code(), "not_found");
}

// --- Isolamento fra tenant ---

/// Un trunk di `beta` non si vede né si tocca con le credenziali di `acme`:
/// assente dall'elenco, 404 `not_found` su lettura, modifica, cancellazione
/// e tariffa; in `beta` resta com'era.
#[tokio::test]
async fn other_tenant_not_found() {
    let (cfx, router, admin) = seeded().await;
    let beta = &cfx.beta.db;
    yggdrasil_telephony::trunk::create_trunk(
        beta,
        "btrunk",
        "Provider beta",
        "beta.provider.test",
        5060,
        "u",
        SECRET,
    )
    .await
    .unwrap();
    let before = serde_json::to_value(
        yggdrasil_telephony::trunk::find_trunk(beta, "btrunk")
            .await
            .unwrap()
            .unwrap(),
    )
    .unwrap();
    let reply = send(&router, "GET", TRUNKS, &admin, None).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert!(!names(&reply.body).contains(&"btrunk".to_string()));
    let uri = format!("{TRUNKS}/btrunk");
    let tariff = format!("{uri}/tariff");
    for (method, uri, body) in [
        ("GET", uri.as_str(), None),
        (
            "PATCH",
            uri.as_str(),
            Some(json!({"display_name": "Preso da acme"})),
        ),
        ("DELETE", uri.as_str(), None),
        (
            "PUT",
            tariff.as_str(),
            Some(json!({"tariff": [{"prefix": "39", "per_minute": 1, "setup": 0}]})),
        ),
    ] {
        let reply = send(&router, method, uri, &admin, body).await;
        assert_eq!(reply.status, StatusCode::NOT_FOUND, "{method} {uri}");
        assert_eq!(reply.code(), "not_found", "{method} {uri}");
    }
    let after = serde_json::to_value(
        yggdrasil_telephony::trunk::find_trunk(beta, "btrunk")
            .await
            .unwrap()
            .expect("il trunk di beta resta"),
    )
    .unwrap();
    assert_eq!(after, before);
}

// --- Elenco ---

/// Ordine per `name`, filtri `q` (nome o nome visualizzato, senza
/// maiuscole) e `auth_mode`, cursore; filtro non valido 422 sul campo.
#[tokio::test]
async fn list_filters_and_cursor() {
    let (cfx, router, admin) = seeded().await;
    ip(&cfx, "gamma", "192.0.2.30").await;
    yggdrasil_telephony::trunk::create_trunk(
        &cfx.acme().db,
        "alfa",
        "Fornitore Principale",
        "alfa.provider.test",
        5060,
        "utente",
        SECRET,
    )
    .await
    .unwrap();

    let reply = send(&router, "GET", TRUNKS, &admin, None).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(names(&reply.body), ["alfa", "gamma", "prov"]);
    assert_eq!(reply.body["next_cursor"], Value::Null);

    let reply = send(&router, "GET", &format!("{TRUNKS}?q=PRINC"), &admin, None).await;
    assert_eq!(names(&reply.body), ["alfa"]);
    let reply = send(&router, "GET", &format!("{TRUNKS}?q=prov"), &admin, None).await;
    assert_eq!(names(&reply.body), ["prov"]);
    let reply = send(&router, "GET", &format!("{TRUNKS}?q=gate"), &admin, None).await;
    assert_eq!(names(&reply.body), ["gamma"]);
    let reply = send(
        &router,
        "GET",
        &format!("{TRUNKS}?auth_mode=ip"),
        &admin,
        None,
    )
    .await;
    assert_eq!(names(&reply.body), ["gamma"]);
    let reply = send(
        &router,
        "GET",
        &format!("{TRUNKS}?auth_mode=registration"),
        &admin,
        None,
    )
    .await;
    assert_eq!(names(&reply.body), ["alfa", "prov"]);
    let reply = send(
        &router,
        "GET",
        &format!("{TRUNKS}?auth_mode=boh"),
        &admin,
        None,
    )
    .await;
    assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(reply.code(), "validation");
    assert_eq!(reply.field(), Some("auth_mode"));

    let reply = send(&router, "GET", &format!("{TRUNKS}?limit=2"), &admin, None).await;
    assert_eq!(names(&reply.body), ["alfa", "gamma"]);
    let cursor = reply.body["next_cursor"].as_str().unwrap().to_string();
    let reply = send(
        &router,
        "GET",
        &format!("{TRUNKS}?limit=2&cursor={cursor}"),
        &admin,
        None,
    )
    .await;
    assert_eq!(names(&reply.body), ["prov"]);
    assert_eq!(reply.body["next_cursor"], Value::Null);
    let reply = send(&router, "GET", &format!("{TRUNKS}?limit=0"), &admin, None).await;
    assert_eq!(reply.status, StatusCode::BAD_REQUEST);
}

// --- Segreti ---

/// La password del trunk non esce mai: né dalle risposte (creazione,
/// modifica, dettaglio, elenco, listino), né dall'audit, né dal `Debug` dei
/// corpi e del `TrunkPatch`.
#[tokio::test]
async fn secrets_never_leak() {
    let (cfx, router, admin) = seeded().await;
    let other = "AltroSegreto77";
    let mut bodies = Vec::new();
    let reply = send(
        &router,
        "POST",
        TRUNKS,
        &admin,
        Some(json!({
            "name": "nuovo", "display_name": "Nuovo", "host": "sip.example.test",
            "port": 5060, "username": "utente", "password": SECRET
        })),
    )
    .await;
    assert_eq!(reply.status, StatusCode::CREATED);
    bodies.push(reply.body);
    let reply = send(
        &router,
        "PATCH",
        &format!("{TRUNKS}/nuovo"),
        &admin,
        Some(json!({"password": other, "max_channels": 2})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK);
    bodies.push(reply.body);
    let reply = send(
        &router,
        "PUT",
        &format!("{TRUNKS}/nuovo/tariff"),
        &admin,
        Some(json!({"tariff": []})),
    )
    .await;
    bodies.push(reply.body);
    bodies.push(get_trunk(&router, &admin, "nuovo").await);
    bodies.push(get_trunk(&router, &admin, "prov").await);
    bodies.push(send(&router, "GET", TRUNKS, &admin, None).await.body);
    for body in &bodies {
        let text = body.to_string();
        assert!(!text.contains(SECRET), "{text}");
        assert!(!text.contains(other), "{text}");
        assert!(!text.contains("\"password\""), "{text}");
    }
    for entry in cfx.audit_all().await {
        let text = format!("{entry:?}");
        assert!(!text.contains(SECRET), "{text}");
        assert!(!text.contains(other), "{text}");
    }

    let patch = yggdrasil_server::services::trunks::TrunkPatch {
        password: Some(SECRET.to_string()),
        username: Some("utente".to_string()),
        ..Default::default()
    };
    let debug = format!("{patch:?}");
    assert!(!debug.contains(SECRET), "{debug}");
    assert!(debug.contains("utente"), "{debug}");
    let body: yggdrasil_server::api_v1::trunks::PatchTrunkBody =
        serde_json::from_value(json!({"password": SECRET, "username": "utente"})).unwrap();
    let debug = format!("{body:?}");
    assert!(!debug.contains(SECRET), "{debug}");
    assert!(debug.contains("utente"), "{debug}");
    let body: yggdrasil_server::api_v1::trunks::CreateTrunkBody = serde_json::from_value(json!({
        "name": "x", "display_name": "X", "host": "h.test", "port": 5060,
        "username": "utente", "password": SECRET
    }))
    .unwrap();
    let debug = format!("{body:?}");
    assert!(!debug.contains(SECRET), "{debug}");
    assert!(debug.contains("utente"), "{debug}");
}

// --- Audit ---

/// Ogni scrittura riuscita lascia la sua voce, con l'attore (utente o
/// applicazione) e il nome del trunk; un errore non ne lascia.
#[tokio::test]
async fn audit_entries_with_actor() {
    let (cfx, router, _) = seeded().await;
    let (admin_id, admin) = cfx.admin().await;
    let app = cfx
        .app("scrive", &[(Module::Trunks, Level::Scrittura)])
        .await;
    let steps: Vec<(&str, String, Option<Value>, &str)> = vec![
        (
            "POST",
            TRUNKS.to_string(),
            Some(json!({
                "name": "nuovo", "display_name": "Nuovo", "host": "192.0.2.40",
                "port": 5060, "auth_mode": "ip"
            })),
            "trunk.create",
        ),
        (
            "PATCH",
            format!("{TRUNKS}/nuovo"),
            Some(json!({"max_channels": 3})),
            "trunk.update",
        ),
        (
            "PUT",
            format!("{TRUNKS}/nuovo/tariff"),
            Some(json!({"tariff": [{"prefix": "39", "per_minute": 1, "setup": 0}]})),
            "trunk.tariff",
        ),
        ("DELETE", format!("{TRUNKS}/nuovo"), None, "trunk.delete"),
    ];
    for (caller, actor) in [(&app.auth, app.actor.as_str()), (&admin, admin_id.as_str())] {
        for (method, uri, body, action) in &steps {
            let before = cfx.audit(action).await.len();
            let reply = send(&router, method, uri, caller, body.clone()).await;
            assert!(reply.status.is_success(), "{method} {uri}: {}", reply.body);
            let entries = cfx.audit(action).await;
            assert_eq!(entries.len(), before + 1, "{action}");
            let entry = entries.last().unwrap();
            assert_eq!(entry.user, actor, "{action}");
            assert_eq!(entry.subject, "nuovo", "{action}");
        }
    }
    // Un errore non scrive.
    let before = cfx.audit_all().await.len();
    let reply = send(
        &router,
        "PATCH",
        &format!("{TRUNKS}/prov"),
        &admin,
        Some(json!({"max_channels": 0})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(cfx.audit_all().await.len(), before);
}

// --- OpenAPI ---

/// I percorsi dei trunk con 401, 403 e 429; lo schema della risorsa senza
/// la password, i corpi con la password in sola scrittura.
#[tokio::test]
async fn openapi_lists_trunk_routes() {
    let cfx = config_fixture().await;
    let router = cfx.router();
    let reply = send(&router, "GET", "/api/v1/openapi.json", &Auth::None, None).await;
    assert_eq!(reply.status, StatusCode::OK);
    let paths = &reply.body["paths"];
    for (path, methods) in [
        (TRUNKS, &["get", "post"][..]),
        ("/api/v1/trunks/{name}", &["get", "patch", "delete"][..]),
        ("/api/v1/trunks/{name}/tariff", &["put"][..]),
    ] {
        for method in methods {
            let operation = &paths[path][method];
            assert!(operation.is_object(), "{method} {path}");
            for status in ["401", "403", "429"] {
                assert!(
                    operation["responses"][status].is_object(),
                    "{method} {path} senza {status}"
                );
            }
        }
    }
    let schemas = &reply.body["components"]["schemas"];
    let trunk = &schemas["Trunk"]["properties"];
    assert!(trunk.is_object(), "{}", schemas["Trunk"]);
    for field in [
        "name",
        "display_name",
        "host",
        "port",
        "username",
        "auth_mode",
        "caller_id",
        "approval",
        "rejection_reason",
        "tariff",
        "max_channels",
        "accepts_foreign_cli",
        "transport",
        "encryption",
    ] {
        assert!(trunk[field].is_object(), "Trunk senza {field}");
    }
    assert!(trunk.get("password").is_none());
    for body in ["CreateTrunkBody", "PatchTrunkBody"] {
        let password = &schemas[body]["properties"]["password"];
        assert_eq!(password["writeOnly"], true, "{body}: {password}");
    }
    assert!(schemas["TrunkTariffBody"].is_object());
    assert!(schemas["TariffLine"].is_object());
}
