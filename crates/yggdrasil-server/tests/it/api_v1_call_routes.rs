//! Rotte in uscita e in entrata nella v1 (Fase 4, pezzo 7a, spec §10-§11): servizio e rotte, Task 4 del
//! piano. Fixture comune: `crate::config_v1`. Trunk, interni, classi e orari
//! si creano con il dominio (Ruling P10).

use crate::config_v1::{Auth, ConfigFx, ReloadCounter, config_fixture, reload_notified, send};

use axum::Router;
use axum::http::StatusCode;
use serde_json::{Value, json};
use yggdrasil_acl::{Level, Module};
use yggdrasil_telephony::route::TrunkGroup;

const OUT: &str = "/api/v1/outbound-routes";
const IN: &str = "/api/v1/inbound-routes";

/// Trunk del dominio, con un host suo.
async fn trunk(cfx: &ConfigFx, name: &str) {
    yggdrasil_telephony::trunk::create_trunk(
        &cfx.acme().db,
        name,
        "Provider",
        &format!("{name}.provider.test"),
        5060,
        "utente",
        "segreta",
    )
    .await
    .unwrap();
}

/// Rotta in uscita del dominio sul trunk `trunk_name`.
async fn outbound(cfx: &ConfigFx, name: &str, priority: u32, trunk_name: &str) {
    yggdrasil_telephony::route::create_outbound_route(
        &cfx.acme().db,
        name,
        priority,
        "_0X.",
        0,
        "",
        &TrunkGroup::single(trunk_name),
        None,
    )
    .await
    .unwrap();
}

async fn extension(cfx: &ConfigFx, number: &str) {
    yggdrasil_telephony::extension::create_extension(&cfx.acme().db, number, "Interno", "acme")
        .await
        .unwrap();
}

async fn class(cfx: &ConfigFx, name: &str) {
    yggdrasil_telephony::class_of_service::create_class_of_service(&cfx.acme().db, name, None, &[])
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

fn hangup() -> Value {
    json!({"kind": "hangup", "number": ""})
}

/// Una rotta per famiglia: `uscita` (priorità 10, trunk `prov`) e `entrata`
/// (`prov`, DID `0612000001`, riaggancia).
async fn seeded() -> (ConfigFx, Router, Auth) {
    let cfx = config_fixture().await;
    trunk(&cfx, "prov").await;
    outbound(&cfx, "uscita", 10, "prov").await;
    yggdrasil_telephony::route::create_inbound_route(
        &cfx.acme().db,
        "entrata",
        "prov",
        "0612000001",
        &yggdrasil_telephony::route::Destination::new(
            yggdrasil_telephony::route::DestinationKind::Hangup,
            "",
        ),
    )
    .await
    .unwrap();
    let router = cfx.router();
    let (_, admin) = cfx.admin().await;
    (cfx, router, admin)
}

// --- Permessi ---

/// Le 18 rotte del §10 e §11 con il livello che chiedono: un livello sotto
/// è 403 `forbidden`, quello giusto passa la guardia (le scritture vanno
/// su una rotta che non c'è, o con un corpo vuoto, per non cambiare nulla).
#[tokio::test]
async fn permissions_matrix() {
    let (cfx, router, _) = seeded().await;
    let routes: [(&str, &str, Level, Option<Value>); 18] = [
        ("GET", OUT, Level::Elenco, None),
        ("POST", OUT, Level::Scrittura, Some(json!({}))),
        (
            "GET",
            "/api/v1/outbound-routes/uscita",
            Level::Lettura,
            None,
        ),
        (
            "PATCH",
            "/api/v1/outbound-routes/assente",
            Level::Scrittura,
            Some(json!({"strip": 1})),
        ),
        (
            "DELETE",
            "/api/v1/outbound-routes/assente",
            Level::Scrittura,
            None,
        ),
        (
            "PUT",
            "/api/v1/outbound-routes/assente/rules",
            Level::Scrittura,
            Some(json!({"rules": []})),
        ),
        (
            "PUT",
            "/api/v1/outbound-routes/assente/rules/order",
            Level::Scrittura,
            Some(json!({"rules": []})),
        ),
        (
            "PUT",
            "/api/v1/outbound-routes/assente/fallback",
            Level::Scrittura,
            Some(json!({"trunks": ["prov"], "strategy": "ordered"})),
        ),
        (
            "PUT",
            "/api/v1/outbound-routes/assente/record",
            Level::Scrittura,
            Some(json!({"enabled": true})),
        ),
        (
            "GET",
            "/api/v1/outbound-routes/refused-identity",
            Level::Elenco,
            None,
        ),
        ("GET", IN, Level::Elenco, None),
        ("POST", IN, Level::Scrittura, Some(json!({}))),
        (
            "GET",
            "/api/v1/inbound-routes/entrata",
            Level::Lettura,
            None,
        ),
        (
            "PATCH",
            "/api/v1/inbound-routes/assente",
            Level::Scrittura,
            Some(json!({"did": "any"})),
        ),
        (
            "DELETE",
            "/api/v1/inbound-routes/assente",
            Level::Scrittura,
            None,
        ),
        (
            "PUT",
            "/api/v1/inbound-routes/assente/rules",
            Level::Scrittura,
            Some(json!({"rules": []})),
        ),
        (
            "PUT",
            "/api/v1/inbound-routes/assente/rules/order",
            Level::Scrittura,
            Some(json!({"rules": []})),
        ),
        (
            "PUT",
            "/api/v1/inbound-routes/assente/record",
            Level::Scrittura,
            Some(json!({"enabled": true})),
        ),
    ];
    let none = cfx
        .app("nessuno", &[(Module::Trunks, Level::Scrittura)])
        .await;
    let list = cfx.app("elenco", &[(Module::Routes, Level::Elenco)]).await;
    let read = cfx
        .app("lettura", &[(Module::Routes, Level::Lettura)])
        .await;
    let write = cfx
        .app("scrittura", &[(Module::Routes, Level::Scrittura)])
        .await;
    let viewer = cfx.session("senza-rotte", &[]).await;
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

// --- Rotte in uscita ---

/// Elenco per `(priority, name)` (5 prima di 20 prima di 100, non in
/// ordine lessicale), a cursore stabile anche se la voce del cursore
/// sparisce.
#[tokio::test]
async fn create_and_order() {
    let cfx = config_fixture().await;
    trunk(&cfx, "prov").await;
    let router = cfx.router();
    let (_, admin) = cfx.admin().await;
    for (name, priority) in [("cento", 100), ("cinque", 5), ("venti", 20)] {
        let reply = send(
            &router,
            "POST",
            OUT,
            &admin,
            Some(json!({"name": name, "priority": priority, "pattern": "_0X.", "trunk": "prov"})),
        )
        .await;
        assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.body);
        assert_eq!(reply.body["name"], name);
        assert_eq!(reply.body["strip"], 0);
        assert_eq!(reply.body["prepend"], "");
        assert_eq!(reply.body["trunk"], "prov");
        assert_eq!(reply.body["caller_id"], Value::Null);
        assert_eq!(reply.body["fallback"]["trunks"], json!(["prov"]));
        assert_eq!(reply.body["rules"], json!([]));
        assert_eq!(reply.body["record"]["enabled"], false);
    }
    let reply = send(&router, "GET", OUT, &admin, None).await;
    assert_eq!(names(&reply.body), ["cinque", "venti", "cento"]);
    assert_eq!(reply.body["next_cursor"], Value::Null);

    let first = send(&router, "GET", &format!("{OUT}?limit=2"), &admin, None).await;
    assert_eq!(names(&first.body), ["cinque", "venti"]);
    let cursor = first.body["next_cursor"].as_str().unwrap().to_string();
    // La voce del cursore sparisce: la pagina dopo non cambia.
    let reply = send(&router, "DELETE", &format!("{OUT}/venti"), &admin, None).await;
    assert_eq!(reply.status, StatusCode::NO_CONTENT);
    let second = send(
        &router,
        "GET",
        &format!("{OUT}?limit=2&cursor={cursor}"),
        &admin,
        None,
    )
    .await;
    assert_eq!(names(&second.body), ["cento"]);
    assert_eq!(second.body["next_cursor"], Value::Null);

    let reply = send(&router, "GET", &format!("{OUT}/cinque"), &admin, None).await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(reply.body["priority"], 5);
    let reply = send(&router, "GET", &format!("{OUT}?limit=0"), &admin, None).await;
    assert_eq!(reply.status, StatusCode::BAD_REQUEST);
    assert_eq!(reply.field(), Some("limit"));
    let reply = send(
        &router,
        "GET",
        &format!("{OUT}?cursor=%25%25"),
        &admin,
        None,
    )
    .await;
    assert_eq!(reply.status, StatusCode::BAD_REQUEST);
    assert_eq!(reply.field(), Some("cursor"));
}

#[tokio::test]
async fn duplicate_priority_409() {
    let (_cfx, router, admin) = seeded().await;
    let reply = send(
        &router,
        "POST",
        OUT,
        &admin,
        Some(json!({"name": "altra", "priority": 10, "pattern": "_0X.", "trunk": "prov"})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::CONFLICT);
    assert_eq!(reply.code(), "duplicate");
    assert_eq!(reply.field(), Some("priority"));
    let reply = send(
        &router,
        "POST",
        OUT,
        &admin,
        Some(json!({"name": "uscita", "priority": 11, "pattern": "_0X.", "trunk": "prov"})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::CONFLICT);
    assert_eq!(reply.field(), Some("name"));
    let reply = send(
        &router,
        "POST",
        OUT,
        &admin,
        Some(json!({"name": "altra", "priority": 11, "pattern": "_0X.", "trunk": "prov"})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::CREATED);
    let reply = send(
        &router,
        "PATCH",
        &format!("{OUT}/altra"),
        &admin,
        Some(json!({"priority": 10})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::CONFLICT);
    assert_eq!(reply.code(), "duplicate");
    assert_eq!(reply.field(), Some("priority"));
}

/// Un campo assente non cambia, `null` toglie il CallerID.
#[tokio::test]
async fn patch_absent_keeps_null_clears() {
    let (_cfx, router, admin) = seeded().await;
    let reply = send(
        &router,
        "PATCH",
        &format!("{OUT}/uscita"),
        &admin,
        Some(json!({"caller_id": "+390612000000", "strip": 1, "prepend": "0"})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.body["caller_id"], "+390612000000");
    let reply = send(
        &router,
        "PATCH",
        &format!("{OUT}/uscita"),
        &admin,
        Some(json!({"pattern": "_00X."})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.body["pattern"], "_00X.");
    assert_eq!(reply.body["caller_id"], "+390612000000");
    assert_eq!(reply.body["priority"], 10);
    assert_eq!(reply.body["strip"], 1);
    assert_eq!(reply.body["prepend"], "0");
    assert_eq!(reply.body["trunk"], "prov");
    let reply = send(
        &router,
        "PATCH",
        &format!("{OUT}/uscita"),
        &admin,
        Some(json!({"caller_id": null})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(reply.body["caller_id"], Value::Null);
    assert_eq!(reply.body["pattern"], "_00X.");
    let reply = send(&router, "GET", &format!("{OUT}/uscita"), &admin, None).await;
    assert_eq!(reply.body["caller_id"], Value::Null);
    assert_eq!(reply.body["strip"], 1);

    // Un valore non valido è 422 sul campo, rotta invariata.
    let reply = send(
        &router,
        "PATCH",
        &format!("{OUT}/uscita"),
        &admin,
        Some(json!({"pattern": "_0X.", "strip": 99})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(reply.field(), Some("strip"));
    let reply = send(&router, "GET", &format!("{OUT}/uscita"), &admin, None).await;
    assert_eq!(reply.body["pattern"], "_00X.");
    let reply = send(
        &router,
        "PATCH",
        &format!("{OUT}/uscita"),
        &admin,
        Some(json!({"trunk": "assente"})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(reply.field(), Some("trunk"));
    let reply = send(
        &router,
        "PATCH",
        &format!("{OUT}/assente"),
        &admin,
        Some(json!({"strip": 1})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::NOT_FOUND);
}

/// `trunk` del `PATCH` sostituisce solo il primo del gruppo «altrimenti»:
/// gli altri e la strategia restano.
#[tokio::test]
async fn patch_trunk_replaces_first_only() {
    let (cfx, router, admin) = seeded().await;
    trunk(&cfx, "secondo").await;
    trunk(&cfx, "terzo").await;
    let reply = send(
        &router,
        "PUT",
        &format!("{OUT}/uscita/fallback"),
        &admin,
        Some(json!({"trunks": ["prov", "secondo"], "strategy": "cost"})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let reply = send(
        &router,
        "PATCH",
        &format!("{OUT}/uscita"),
        &admin,
        Some(json!({"trunk": "terzo"})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.body["trunk"], "terzo");
    assert_eq!(
        reply.body["fallback"],
        json!({"trunks": ["terzo", "secondo"], "strategy": "cost"})
    );
}

fn outbound_rule(prefix: &str, trunk_name: &str) -> Value {
    json!({
        "conditions": {"prefixes": [prefix]},
        "group": {"trunks": [trunk_name], "strategy": "ordered"},
    })
}

/// Sostituzione e riordino delle regole: 200 con la rotta; un elenco che
/// non ha esattamente le regole salvate è 422; due riordini insieme non si
/// mescolano, quello superato è 409 `conflict`.
#[tokio::test]
async fn rules_put_and_order() {
    let (cfx, router, admin) = seeded().await;
    trunk(&cfx, "secondo").await;
    let rules: Vec<Value> = ["39", "44", "33", "49"]
        .iter()
        .enumerate()
        .map(|(index, prefix)| outbound_rule(prefix, ["prov", "secondo"][index % 2]))
        .collect();
    let uri = format!("{OUT}/uscita/rules");
    let reply = send(&router, "PUT", &uri, &admin, Some(json!({"rules": rules}))).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.body["name"], "uscita");
    assert_eq!(reply.body["rules"].as_array().unwrap().len(), 4);
    assert_eq!(
        reply.body["rules"][0]["conditions"]["prefixes"],
        json!(["39"])
    );

    let reversed: Vec<Value> = rules.iter().rev().cloned().collect();
    let order = format!("{OUT}/uscita/rules/order");
    let reply = send(
        &router,
        "PUT",
        &order,
        &admin,
        Some(json!({"rules": reversed})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(
        reply.body["rules"][0]["conditions"]["prefixes"],
        json!(["49"])
    );

    let reply = send(
        &router,
        "PUT",
        &order,
        &admin,
        Some(json!({"rules": [rules[0].clone()]})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(reply.code(), "validation");
    assert_eq!(reply.field(), Some("rules"));

    let reply = send(
        &router,
        "PUT",
        &uri,
        &admin,
        Some(json!({"rules": [outbound_rule("39", "assente")]})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(reply.field(), Some("rules"));

    let first: Vec<Value> = rules.clone();
    let second: Vec<Value> = [1, 0, 3, 2].map(|index| rules[index].clone()).to_vec();
    // Giri fino al primo riordino superato (al più 200); in ogni giro le
    // regole salvate sono uno dei due ordini, mai un misto.
    let mut conflict = false;
    for _ in 0..200 {
        let (a, b) = tokio::join!(
            send(
                &router,
                "PUT",
                &order,
                &admin,
                Some(json!({"rules": first}))
            ),
            send(
                &router,
                "PUT",
                &order,
                &admin,
                Some(json!({"rules": second}))
            ),
        );
        for reply in [&a, &b] {
            if reply.status == StatusCode::CONFLICT {
                assert_eq!(reply.code(), "conflict");
                conflict = true;
            } else {
                assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
            }
        }
        assert!(a.status == StatusCode::OK || b.status == StatusCode::OK);
        let stored = send(&router, "GET", &format!("{OUT}/uscita"), &admin, None).await;
        let stored: Vec<&str> = stored.body["rules"]
            .as_array()
            .unwrap()
            .iter()
            .map(|rule| rule["conditions"]["prefixes"][0].as_str().unwrap())
            .collect();
        assert!(
            stored == ["39", "44", "33", "49"] || stored == ["44", "39", "49", "33"],
            "ordine misto {stored:?}"
        );
        if conflict {
            break;
        }
    }
    assert!(conflict, "nessun riordino superato in 200 giri");
}

#[tokio::test]
async fn fallback_put() {
    let (cfx, router, admin) = seeded().await;
    trunk(&cfx, "secondo").await;
    let uri = format!("{OUT}/uscita/fallback");
    let reply = send(
        &router,
        "PUT",
        &uri,
        &admin,
        Some(json!({"trunks": ["secondo", "prov"], "strategy": "ordered"})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.body["trunk"], "secondo");
    assert_eq!(reply.body["fallback"]["trunks"], json!(["secondo", "prov"]));
    let reply = send(
        &router,
        "PUT",
        &uri,
        &admin,
        Some(json!({"trunks": [], "strategy": "ordered"})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(reply.field(), Some("fallback"));
    let reply = send(
        &router,
        "PUT",
        &uri,
        &admin,
        Some(json!({"trunks": ["assente"], "strategy": "ordered"})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(reply.field(), Some("fallback"));
    let reply = send(
        &router,
        "PUT",
        &format!("{OUT}/assente/fallback"),
        &admin,
        Some(json!({"trunks": ["prov"], "strategy": "ordered"})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::NOT_FOUND);
}

/// Registrazione di tutte e due le famiglie: 200 con la rotta, l'audio
/// dell'avviso senza spazi ai lati.
#[tokio::test]
async fn record_put() {
    let (_cfx, router, admin) = seeded().await;
    for uri in [
        format!("{OUT}/uscita/record"),
        format!("{IN}/entrata/record"),
    ] {
        let reply = send(
            &router,
            "PUT",
            &uri,
            &admin,
            Some(json!({"enabled": true, "announce": false, "announce_sound": " avviso "})),
        )
        .await;
        assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
        assert_eq!(
            reply.body["record"],
            json!({"enabled": true, "announce": false, "announce_sound": "avviso"})
        );
    }
    let reply = send(
        &router,
        "PUT",
        &format!("{OUT}/assente/record"),
        &admin,
        Some(json!({"enabled": true})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::NOT_FOUND);
}

/// Le rotte che rifiutano le chiamate rinviate fuori, per `route`.
#[tokio::test]
async fn refused_identity_collection() {
    let (cfx, router, admin) = seeded().await;
    outbound(&cfx, "alfa", 20, "prov").await;
    outbound(&cfx, "zeta", 5, "prov").await;
    outbound(&cfx, "conid", 30, "prov").await;
    let reply = send(
        &router,
        "PATCH",
        &format!("{OUT}/conid"),
        &admin,
        Some(json!({"caller_id": "+390612000000"})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK);
    let uri = format!("{OUT}/refused-identity");
    let reply = send(&router, "GET", &uri, &admin, None).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(
        reply.body["items"],
        json!([
            {"route": "alfa", "trunk": "prov"},
            {"route": "uscita", "trunk": "prov"},
            {"route": "zeta", "trunk": "prov"},
        ])
    );
    let first = send(&router, "GET", &format!("{uri}?limit=2"), &admin, None).await;
    assert_eq!(first.body["items"].as_array().unwrap().len(), 2);
    let cursor = first.body["next_cursor"].as_str().unwrap();
    let second = send(
        &router,
        "GET",
        &format!("{uri}?limit=2&cursor={cursor}"),
        &admin,
        None,
    )
    .await;
    assert_eq!(
        second.body["items"],
        json!([{"route": "zeta", "trunk": "prov"}])
    );
}

/// Filtro `trunk`: il trunk nel gruppo «altrimenti» o in una regola.
#[tokio::test]
async fn filter_trunk() {
    let (cfx, router, admin) = seeded().await;
    trunk(&cfx, "secondo").await;
    outbound(&cfx, "solo_secondo", 20, "secondo").await;
    outbound(&cfx, "regola", 30, "prov").await;
    let reply = send(
        &router,
        "PUT",
        &format!("{OUT}/regola/rules"),
        &admin,
        Some(json!({"rules": [outbound_rule("39", "secondo")]})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let reply = send(
        &router,
        "GET",
        &format!("{OUT}?trunk=secondo"),
        &admin,
        None,
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(names(&reply.body), ["solo_secondo", "regola"]);
    let reply = send(&router, "GET", &format!("{OUT}?trunk=prov"), &admin, None).await;
    assert_eq!(names(&reply.body), ["uscita", "regola"]);
    let reply = send(
        &router,
        "GET",
        &format!("{OUT}?trunk=nessuno"),
        &admin,
        None,
    )
    .await;
    assert_eq!(names(&reply.body), Vec::<String>::new());
    let reply = send(&router, "GET", &format!("{OUT}?trunk=%20no"), &admin, None).await;
    assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(reply.code(), "validation");
    assert_eq!(reply.field(), Some("trunk"));
}

// --- Rotte in entrata ---

#[tokio::test]
async fn create_with_destination_object() {
    let (cfx, router, admin) = seeded().await;
    extension(&cfx, "100").await;
    let destination = json!({"kind": "extension", "number": "100"});
    let reply = send(
        &router,
        "POST",
        IN,
        &admin,
        Some(json!({
            "name": "ufficio",
            "trunk": "prov",
            "did": "0612000002",
            "destination": destination,
        })),
    )
    .await;
    assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.body);
    assert_eq!(reply.body["name"], "ufficio");
    assert_eq!(reply.body["trunk"], "prov");
    assert_eq!(reply.body["did"], "0612000002");
    assert_eq!(reply.body["destination"], destination);
    assert_eq!(reply.body["external_class"], Value::Null);
    assert_eq!(reply.body["rules"], json!([]));
    let reply = send(&router, "GET", &format!("{IN}/ufficio"), &admin, None).await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(reply.body["destination"], destination);

    // Una destinazione che non esiste è 422 su `destination`.
    let reply = send(
        &router,
        "POST",
        IN,
        &admin,
        Some(json!({
            "name": "altro",
            "trunk": "prov",
            "did": "0612000003",
            "destination": {"kind": "extension", "number": "999"},
        })),
    )
    .await;
    assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(reply.field(), Some("destination"));
    let reply = send(
        &router,
        "POST",
        IN,
        &admin,
        Some(json!({
            "name": "altro",
            "trunk": "assente",
            "did": "0612000003",
            "destination": hangup(),
        })),
    )
    .await;
    assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(reply.field(), Some("trunk"));
}

#[tokio::test]
async fn duplicate_trunk_did_409() {
    let (_cfx, router, admin) = seeded().await;
    let reply = send(
        &router,
        "POST",
        IN,
        &admin,
        Some(json!({"name": "doppia", "trunk": "prov", "did": "0612000001", "destination": hangup()})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::CONFLICT);
    assert_eq!(reply.code(), "duplicate");
    assert_eq!(reply.field(), Some("did"));
    let reply = send(
        &router,
        "POST",
        IN,
        &admin,
        Some(json!({"name": "entrata", "trunk": "prov", "did": "0612000009", "destination": hangup()})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::CONFLICT);
    assert_eq!(reply.field(), Some("name"));
    let reply = send(
        &router,
        "POST",
        IN,
        &admin,
        Some(json!({"name": "seconda", "trunk": "prov", "did": "0612000009", "destination": hangup()})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::CREATED);
    let reply = send(
        &router,
        "PATCH",
        &format!("{IN}/seconda"),
        &admin,
        Some(json!({"did": "0612000001"})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::CONFLICT);
    assert_eq!(reply.code(), "duplicate");
    assert_eq!(reply.field(), Some("did"));
}

/// Una destinazione `external` chiede la classe per le uscite esterne.
#[tokio::test]
async fn external_destination_needs_class() {
    let (cfx, router, admin) = seeded().await;
    class(&cfx, "tutti").await;
    let external = json!({"kind": "external", "number": "0612999999"});
    let reply = send(
        &router,
        "POST",
        IN,
        &admin,
        Some(
            json!({"name": "fuori", "trunk": "prov", "did": "0612000004", "destination": external}),
        ),
    )
    .await;
    assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(reply.code(), "validation");
    assert_eq!(reply.field(), Some("external_class"));
    // Una classe che non esiste: 422 sulla classe, non sulla destinazione.
    let reply = send(
        &router,
        "POST",
        IN,
        &admin,
        Some(json!({
            "name": "fuori",
            "trunk": "prov",
            "did": "0612000004",
            "destination": external,
            "external_class": "inesistente",
        })),
    )
    .await;
    assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(reply.code(), "validation");
    assert_eq!(reply.field(), Some("external_class"));
    let reply = send(
        &router,
        "POST",
        IN,
        &admin,
        Some(json!({
            "name": "fuori",
            "trunk": "prov",
            "did": "0612000004",
            "destination": external,
            "external_class": "tutti",
        })),
    )
    .await;
    assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.body);
    assert_eq!(reply.body["external_class"], "tutti");
    // Togliere la classe con la destinazione esterna: 422.
    let reply = send(
        &router,
        "PATCH",
        &format!("{IN}/fuori"),
        &admin,
        Some(json!({"external_class": null})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(reply.field(), Some("external_class"));
    // Destinazione interna e classe tolta insieme: va.
    let reply = send(
        &router,
        "PATCH",
        &format!("{IN}/fuori"),
        &admin,
        Some(json!({"destination": hangup(), "external_class": null})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.body["external_class"], Value::Null);
    assert_eq!(reply.body["destination"]["kind"], "hangup");
}

/// Destinazione buona e classe esterna inesistente: 422 su
/// `external_class`, rotta invariata, nessuna notifica di reload.
#[tokio::test]
async fn patch_validates_before_writing() {
    let (cfx, router, admin) = seeded().await;
    extension(&cfx, "100").await;
    let before = send(&router, "GET", &format!("{IN}/entrata"), &admin, None).await;
    reload_notified(cfx.state()).await;
    let reply = send(
        &router,
        "PATCH",
        &format!("{IN}/entrata"),
        &admin,
        Some(json!({
            "did": "0612000005",
            "destination": {"kind": "extension", "number": "100"},
            "external_class": "inesistente",
        })),
    )
    .await;
    assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(reply.code(), "validation");
    assert_eq!(reply.field(), Some("external_class"));
    let after = send(&router, "GET", &format!("{IN}/entrata"), &admin, None).await;
    assert_eq!(after.body, before.body);
    assert!(!reload_notified(cfx.state()).await);

    // DID non valido: 422 sul campo, rotta invariata.
    let reply = send(
        &router,
        "PATCH",
        &format!("{IN}/entrata"),
        &admin,
        Some(json!({"did": "abc", "destination": {"kind": "extension", "number": "100"}})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(reply.field(), Some("did"));
    let after = send(&router, "GET", &format!("{IN}/entrata"), &admin, None).await;
    assert_eq!(after.body, before.body);
    assert!(!reload_notified(cfx.state()).await);
    let reply = send(
        &router,
        "PATCH",
        &format!("{IN}/assente"),
        &admin,
        Some(json!({"did": "any"})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::NOT_FOUND);
}

/// Destinazione e classe insieme: una scrittura, una rigenerazione; i
/// campi assenti restano.
#[tokio::test]
async fn patch_one_reload() {
    let (cfx, router, admin) = seeded().await;
    class(&cfx, "tutti").await;
    let counter = ReloadCounter::start(cfx.state()).await;
    let external = json!({"kind": "external", "number": "0612999999"});
    let reply = send(
        &router,
        "PATCH",
        &format!("{IN}/entrata"),
        &admin,
        Some(json!({"destination": external, "external_class": "tutti"})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(counter.settled().await, 1);
    drop(counter);
    assert_eq!(reply.body["destination"], external);
    assert_eq!(reply.body["external_class"], "tutti");
    assert_eq!(reply.body["trunk"], "prov");
    assert_eq!(reply.body["did"], "0612000001");

    let counter = ReloadCounter::start(cfx.state()).await;
    let reply = send(
        &router,
        "PATCH",
        &format!("{OUT}/uscita"),
        &admin,
        Some(json!({"priority": 15, "pattern": "_00X.", "caller_id": "+390612000000"})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(counter.settled().await, 1);
}

/// Elenco per `name` (il dominio le dà per `(trunk, did)`), filtri `trunk`
/// e `did`.
#[tokio::test]
async fn filters_trunk_did() {
    let (cfx, router, admin) = seeded().await;
    trunk(&cfx, "secondo").await;
    for (name, trunk_name, did) in [
        ("zulu", "prov", "0612000000"),
        ("alfa", "secondo", "0612000001"),
        ("mike", "secondo", "any"),
    ] {
        let reply = send(
            &router,
            "POST",
            IN,
            &admin,
            Some(json!({"name": name, "trunk": trunk_name, "did": did, "destination": hangup()})),
        )
        .await;
        assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.body);
    }
    let reply = send(&router, "GET", IN, &admin, None).await;
    assert_eq!(names(&reply.body), ["alfa", "entrata", "mike", "zulu"]);
    let first = send(&router, "GET", &format!("{IN}?limit=3"), &admin, None).await;
    assert_eq!(names(&first.body), ["alfa", "entrata", "mike"]);
    let cursor = first.body["next_cursor"].as_str().unwrap();
    let second = send(
        &router,
        "GET",
        &format!("{IN}?limit=3&cursor={cursor}"),
        &admin,
        None,
    )
    .await;
    assert_eq!(names(&second.body), ["zulu"]);

    let reply = send(&router, "GET", &format!("{IN}?trunk=secondo"), &admin, None).await;
    assert_eq!(names(&reply.body), ["alfa", "mike"]);
    let reply = send(
        &router,
        "GET",
        &format!("{IN}?did=0612000001"),
        &admin,
        None,
    )
    .await;
    assert_eq!(names(&reply.body), ["alfa", "entrata"]);
    let reply = send(
        &router,
        "GET",
        &format!("{IN}?trunk=prov&did=0612000001"),
        &admin,
        None,
    )
    .await;
    assert_eq!(names(&reply.body), ["entrata"]);
    let reply = send(&router, "GET", &format!("{IN}?did=any"), &admin, None).await;
    assert_eq!(names(&reply.body), ["mike"]);
    let reply = send(&router, "GET", &format!("{IN}?did=abc"), &admin, None).await;
    assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(reply.field(), Some("did"));
    let reply = send(&router, "GET", &format!("{IN}?trunk=%20no"), &admin, None).await;
    assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(reply.field(), Some("trunk"));
}

/// Regole della rotta in entrata: sostituzione e riordino con la rotta in
/// risposta.
#[tokio::test]
async fn inbound_rules_put_and_order() {
    let (cfx, router, admin) = seeded().await;
    extension(&cfx, "100").await;
    extension(&cfx, "101").await;
    yggdrasil_telephony::schedule::create_schedule(&cfx.acme().db, "ufficio", None, &[])
        .await
        .unwrap();
    let rules = json!([
        {"schedule": "ufficio", "destination": {"kind": "extension", "number": "100"}},
        {"schedule": "ufficio", "destination": {"kind": "extension", "number": "101"}},
    ]);
    let reply = send(
        &router,
        "PUT",
        &format!("{IN}/entrata/rules"),
        &admin,
        Some(json!({"rules": rules})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.body["rules"], rules);
    let reversed = json!([rules[1], rules[0]]);
    let reply = send(
        &router,
        "PUT",
        &format!("{IN}/entrata/rules/order"),
        &admin,
        Some(json!({"rules": reversed})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.body["rules"], reversed);
    let reply = send(
        &router,
        "PUT",
        &format!("{IN}/entrata/rules/order"),
        &admin,
        Some(json!({"rules": [rules[0]]})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(reply.field(), Some("rules"));
    let reply = send(
        &router,
        "PUT",
        &format!("{IN}/entrata/rules"),
        &admin,
        Some(json!({"rules": [{"schedule": "assente", "destination": hangup()}]})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(reply.field(), Some("rules"));
}

// --- Comuni ---

#[tokio::test]
async fn delete_204() {
    let (_cfx, router, admin) = seeded().await;
    for uri in [format!("{OUT}/uscita"), format!("{IN}/entrata")] {
        let reply = send(&router, "DELETE", &uri, &admin, None).await;
        assert_eq!(reply.status, StatusCode::NO_CONTENT, "{uri}");
        assert_eq!(reply.body, Value::Null);
        let reply = send(&router, "GET", &uri, &admin, None).await;
        assert_eq!(reply.status, StatusCode::NOT_FOUND, "{uri}");
        assert_eq!(reply.code(), "not_found");
        let reply = send(&router, "DELETE", &uri, &admin, None).await;
        assert_eq!(reply.status, StatusCode::NOT_FOUND, "{uri}");
    }
}

/// Un campo sconosciuto e un `PATCH` vuoto sono 422 `validation` (il
/// `field` del campo sconosciuto non si fissa: Ruling P16); il JSON rotto
/// resta 400.
#[tokio::test]
async fn unknown_field_and_empty_patch_422() {
    let (_cfx, router, admin) = seeded().await;
    for (method, uri) in [
        ("PATCH", format!("{OUT}/uscita")),
        ("PATCH", format!("{IN}/entrata")),
        ("POST", OUT.to_string()),
        ("POST", IN.to_string()),
        ("PUT", format!("{OUT}/uscita/rules")),
        ("PUT", format!("{OUT}/uscita/fallback")),
        ("PUT", format!("{OUT}/uscita/record")),
        ("PUT", format!("{IN}/entrata/record")),
    ] {
        let reply = send(
            &router,
            method,
            &uri,
            &admin,
            Some(json!({"sconosciuto": 1})),
        )
        .await;
        assert_eq!(
            reply.status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{method} {uri}"
        );
        assert_eq!(reply.code(), "validation", "{method} {uri}");
    }
    for uri in [format!("{OUT}/uscita"), format!("{IN}/entrata")] {
        let reply = send(&router, "PATCH", &uri, &admin, Some(json!({}))).await;
        assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY, "{uri}");
        assert_eq!(reply.code(), "validation", "{uri}");
        let reply =
            crate::config_v1::send_raw(&router, "PATCH", &uri, &admin, &[], Some("{".to_string()))
                .await;
        assert_eq!(reply.status, StatusCode::BAD_REQUEST, "{uri}");
        assert_eq!(reply.code(), "validation", "{uri}");
    }
}

/// I corpi di `…/fallback` e `…/record` sono specchi dei tipi del dominio
/// senza campi sconosciuti: un corpo valido con un campo in più è 422 e
/// non cambia nulla.
#[tokio::test]
async fn sub_resource_unknown_field_422() {
    let (_cfx, router, admin) = seeded().await;
    for (uri, body) in [
        (
            format!("{OUT}/uscita/fallback"),
            json!({"trunks": ["prov"], "strategy": "cost", "sconosciuto": 1}),
        ),
        (
            format!("{OUT}/uscita/record"),
            json!({"enabled": true, "sconosciuto": 1}),
        ),
        (
            format!("{IN}/entrata/record"),
            json!({"enabled": true, "sconosciuto": 1}),
        ),
    ] {
        let reply = send(&router, "PUT", &uri, &admin, Some(body)).await;
        assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY, "{uri}");
        assert_eq!(reply.code(), "validation", "{uri}");
    }
    let reply = send(&router, "GET", &format!("{OUT}/uscita"), &admin, None).await;
    assert_eq!(reply.body["fallback"]["strategy"], "ordered");
    assert_eq!(reply.body["record"]["enabled"], false);
    let reply = send(&router, "GET", &format!("{IN}/entrata"), &admin, None).await;
    assert_eq!(reply.body["record"]["enabled"], false);
}

/// Una rotta di `beta` non si vede da `acme`: fuori dall'elenco, 404 su
/// dettaglio, `PATCH` e `DELETE`, e resta com'è.
#[tokio::test]
async fn other_tenant_not_found() {
    let (cfx, router, admin) = seeded().await;
    let beta = &cfx.beta.db;
    yggdrasil_telephony::trunk::create_trunk(
        beta,
        "btrunk",
        "P",
        "beta.provider.test",
        5060,
        "u",
        "p",
    )
    .await
    .unwrap();
    yggdrasil_telephony::route::create_outbound_route(
        beta,
        "solobeta",
        50,
        "_0X.",
        0,
        "",
        &TrunkGroup::single("btrunk"),
        None,
    )
    .await
    .unwrap();
    yggdrasil_telephony::route::create_inbound_route(
        beta,
        "solobeta",
        "btrunk",
        "0612000099",
        &yggdrasil_telephony::route::Destination::new(
            yggdrasil_telephony::route::DestinationKind::Hangup,
            "",
        ),
    )
    .await
    .unwrap();
    for (list, patch) in [(OUT, json!({"strip": 1})), (IN, json!({"did": "any"}))] {
        let reply = send(&router, "GET", list, &admin, None).await;
        assert!(
            !names(&reply.body).contains(&"solobeta".to_string()),
            "{list}"
        );
        let uri = format!("{list}/solobeta");
        let reply = send(&router, "GET", &uri, &admin, None).await;
        assert_eq!(reply.status, StatusCode::NOT_FOUND, "{uri}");
        let reply = send(&router, "PATCH", &uri, &admin, Some(patch)).await;
        assert_eq!(reply.status, StatusCode::NOT_FOUND, "{uri}");
        let reply = send(&router, "DELETE", &uri, &admin, None).await;
        assert_eq!(reply.status, StatusCode::NOT_FOUND, "{uri}");
    }
    let outbound = yggdrasil_telephony::route::find_outbound_route(beta, "solobeta")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(outbound.strip, 0);
    let inbound = yggdrasil_telephony::route::find_inbound_route(beta, "solobeta")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(inbound.did, "0612000099");
}

/// Ogni scrittura riuscita lascia una voce d'audit con l'attore: lo
/// `user_id` della sessione o `applicazione:<id>`.
#[tokio::test]
async fn audit_entries_with_actor() {
    let (cfx, router, _) = seeded().await;
    let (admin_id, admin) = cfx.admin().await;
    let app = cfx
        .app("scrive", &[(Module::Routes, Level::Scrittura)])
        .await;
    let steps: Vec<(&str, String, Option<Value>, &str, &str)> = vec![
        (
            "POST",
            OUT.to_string(),
            Some(json!({"name": "nuova", "priority": 20, "pattern": "_0X.", "trunk": "prov"})),
            "outbound_route.create",
            "nuova",
        ),
        (
            "PATCH",
            format!("{OUT}/nuova"),
            Some(json!({"strip": 1})),
            "outbound_route.update",
            "nuova",
        ),
        (
            "PUT",
            format!("{OUT}/nuova/rules"),
            Some(json!({"rules": [outbound_rule("39", "prov")]})),
            "outbound_route.rules",
            "nuova",
        ),
        (
            "PUT",
            format!("{OUT}/nuova/rules/order"),
            Some(json!({"rules": [outbound_rule("39", "prov")]})),
            "outbound_route.rules_order",
            "nuova",
        ),
        (
            "PUT",
            format!("{OUT}/nuova/fallback"),
            Some(json!({"trunks": ["prov"], "strategy": "cost"})),
            "outbound_route.fallback",
            "nuova",
        ),
        (
            "PUT",
            format!("{OUT}/nuova/record"),
            Some(json!({"enabled": true})),
            "outbound_route.record",
            "nuova",
        ),
        (
            "DELETE",
            format!("{OUT}/nuova"),
            None,
            "outbound_route.delete",
            "nuova",
        ),
        (
            "POST",
            IN.to_string(),
            Some(
                json!({"name": "nuova", "trunk": "prov", "did": "0612000007", "destination": hangup()}),
            ),
            "inbound_route.create",
            "nuova",
        ),
        (
            "PATCH",
            format!("{IN}/nuova"),
            Some(json!({"did": "0612000008"})),
            "inbound_route.update",
            "nuova",
        ),
        (
            "PUT",
            format!("{IN}/nuova/rules"),
            Some(json!({"rules": []})),
            "inbound_route.rules",
            "nuova",
        ),
        (
            "PUT",
            format!("{IN}/nuova/rules/order"),
            Some(json!({"rules": []})),
            "inbound_route.rules_order",
            "nuova",
        ),
        (
            "PUT",
            format!("{IN}/nuova/record"),
            Some(json!({"enabled": true})),
            "inbound_route.record",
            "nuova",
        ),
        (
            "DELETE",
            format!("{IN}/nuova"),
            None,
            "inbound_route.delete",
            "nuova",
        ),
    ];
    for (method, uri, body, action, subject) in steps {
        let reply = send(&router, method, &uri, &admin, body).await;
        assert!(reply.status.is_success(), "{method} {uri}: {}", reply.body);
        let entries = cfx.audit(action).await;
        assert_eq!(entries.len(), 1, "{action}");
        assert_eq!(entries[0].user, admin_id, "{action}");
        assert_eq!(entries[0].subject, subject, "{action}");
    }
    // Una scrittura fallita non lascia voci.
    let reply = send(
        &router,
        "PATCH",
        &format!("{OUT}/uscita"),
        &admin,
        Some(json!({"strip": 99})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(
        cfx.audit("outbound_route.update")
            .await
            .iter()
            .all(|entry| entry.subject != "uscita")
    );
    // L'applicazione: `applicazione:<id>`.
    let reply = send(
        &router,
        "PATCH",
        &format!("{OUT}/uscita"),
        &app.auth,
        Some(json!({"strip": 2})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let entries = cfx.audit("outbound_route.update").await;
    assert_eq!(entries.last().unwrap().user, app.actor);
    assert_eq!(entries.last().unwrap().subject, "uscita");
}

/// Le 18 rotte nell'OpenAPI, con gli schemi dei tipi di dominio dei corpi.
#[tokio::test]
async fn openapi_lists_route_routes() {
    let cfx = config_fixture().await;
    let router = cfx.router();
    let reply = send(&router, "GET", "/api/v1/openapi.json", &Auth::None, None).await;
    assert_eq!(reply.status, StatusCode::OK);
    let paths = &reply.body["paths"];
    for (path, methods) in [
        (OUT, &["get", "post"][..]),
        (
            "/api/v1/outbound-routes/{name}",
            &["get", "patch", "delete"][..],
        ),
        ("/api/v1/outbound-routes/{name}/rules", &["put"][..]),
        ("/api/v1/outbound-routes/{name}/rules/order", &["put"][..]),
        ("/api/v1/outbound-routes/{name}/fallback", &["put"][..]),
        ("/api/v1/outbound-routes/{name}/record", &["put"][..]),
        ("/api/v1/outbound-routes/refused-identity", &["get"][..]),
        (IN, &["get", "post"][..]),
        (
            "/api/v1/inbound-routes/{name}",
            &["get", "patch", "delete"][..],
        ),
        ("/api/v1/inbound-routes/{name}/rules", &["put"][..]),
        ("/api/v1/inbound-routes/{name}/rules/order", &["put"][..]),
        ("/api/v1/inbound-routes/{name}/record", &["put"][..]),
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
    for schema in [
        "InboundRule",
        "OutboundRule",
        "TrunkGroup",
        "RecordOption",
        "Destination",
    ] {
        assert!(schemas[schema].is_object(), "schema {schema} assente");
    }
}
