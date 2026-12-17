//! Rotte v1 degli instradamenti dinamici (Fase 5, pezzo 3, Task 5; spec
//! §16): i codici di ogni rotta (`conflict`, `in_use`, `limit_reached`,
//! `cycle`, `chain_too_long`, 422 con `rows` e `field: "fallback"`, `name`
//! nel `PATCH`), i permessi (modulo e `Vault: Scrittura`), il registro con
//! filtro `fallback` e cursore, il 409 della credenziale con
//! `dynamic_route <nome>` e l'OpenAPI. Con MongoDB: sotto `flock`.

use crate::config_v1::{Auth, ConfigFx, Reply, config_fixture, send};

use axum::Router;
use axum::http::StatusCode;
use mongodb::bson::{DateTime, oid::ObjectId};
use serde_json::{Value, json};
use yggdrasil_acl::{Level, Module};
use yggdrasil_heimdall::runs::{FlowRef, FlowRun, RunOutcome, start_run};
use yggdrasil_server::AppState;
use yggdrasil_server::api_v1::openapi;
use yggdrasil_server::services::FlowSecretReferences;
use yggdrasil_telephony::dynamic_route::{DYNAMIC_ROUTES_COLLECTION, DynamicRoute, FlowLimits};
use yggdrasil_vault::Vault;
use yggdrasil_wire::destination::{Destination, DestinationKind};

const LONG: &str = "abcdefghij0123456789";
const BASE: &str = "/api/v1/dynamic-routes";

struct Env {
    cfx: ConfigFx,
    router: Router,
    admin: Auth,
    _data: tempfile::TempDir,
}

async fn env() -> Env {
    let cfx = config_fixture().await;
    yggdrasil_db::apply_pending(&cfx.acme().db, &yggdrasil_vault::VAULT_MIGRATIONS)
        .await
        .unwrap();
    let data = tempfile::tempdir().unwrap();
    let state = AppState {
        vault: Vault::load(data.path()).unwrap(),
        ..cfx.state().clone()
    }
    .with_secret_references(std::sync::Arc::new(FlowSecretReferences));
    let router = yggdrasil_server::api_v1::router(state);
    let (_, admin) = cfx.admin().await;
    Env {
        cfx,
        router,
        admin,
        _data: data,
    }
}

impl Env {
    async fn call(&self, method: &str, uri: &str, body: Option<Value>) -> Reply {
        send(&self.router, method, uri, &self.admin, body).await
    }

    async fn call_as(&self, auth: &Auth, method: &str, uri: &str, body: Option<Value>) -> Reply {
        send(&self.router, method, uri, auth, body).await
    }

    async fn route(&self, name: &str, steps: Value) -> Value {
        let reply = self.call("POST", BASE, Some(body(name, steps))).await;
        assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.body);
        reply.body
    }

    async fn secret(&self, name: &str) -> String {
        let reply = self
            .call(
                "POST",
                "/api/v1/vault/secrets",
                Some(json!({"name": name, "kind": "token", "value": LONG})),
            )
            .await;
        assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.body);
        reply.body["id"].as_str().unwrap().to_string()
    }
}

fn hangup() -> Value {
    json!([{"type": "hangup"}])
}

fn body(name: &str, steps: Value) -> Value {
    json!({"name": name, "fallback": {"kind": "hangup", "number": ""}, "steps": steps})
}

fn goto_route(name: &str) -> Value {
    json!([{"type": "goto", "destination": {"kind": "dynamic_route", "number": name}}])
}

#[tokio::test]
async fn crud_and_codes() {
    let env = env().await;

    // Creazione: 201 con Location, dettaglio con `open_ends`.
    let reply = env
        .call("POST", BASE, Some(body("f5c_moroso", hangup())))
        .await;
    assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.body);
    let id = reply.body["id"].as_str().unwrap().to_string();
    let uri = format!("{BASE}/{id}");
    assert_eq!(
        reply.headers.get("location").unwrap().to_str().unwrap(),
        uri
    );
    assert_eq!(reply.body["limits"]["total_s"], 120);
    assert_eq!(reply.body["enabled"], true);
    assert_eq!(reply.body["problems"], json!([]));
    assert_eq!(reply.body["open_ends"], json!([]));
    assert_eq!(
        reply.body["fallback"],
        json!({"kind": "hangup", "number": ""})
    );

    // Lettura ed elenco (senza passi, segnalazioni né rami aperti).
    let one = env.call("GET", &uri, None).await;
    assert_eq!(one.status, StatusCode::OK);
    assert_eq!(one.body["steps"][0]["type"], "hangup");
    let list = env
        .call("GET", &format!("{BASE}?q=MOROSO&enabled=true"), None)
        .await;
    assert_eq!(list.status, StatusCode::OK, "{}", list.body);
    let item = &list.body["items"][0];
    assert_eq!(item["name"], "f5c_moroso");
    assert_eq!(item["step_count"], 1);
    for absent in ["steps", "problems", "open_ends"] {
        assert!(item.get(absent).is_none(), "{absent}");
    }
    let none = env
        .call("GET", &format!("{BASE}?enabled=false"), None)
        .await;
    assert_eq!(none.body["items"], json!([]));

    // Nome già preso: 409 conflict.
    let reply = env
        .call("POST", BASE, Some(body("f5c_moroso", hangup())))
        .await;
    assert_eq!(reply.status, StatusCode::CONFLICT, "{}", reply.body);
    assert_eq!(reply.code(), "conflict");

    // PATCH: il nome non si cambia, corpo vuoto, campo sconosciuto.
    let reply = env
        .call("PATCH", &uri, Some(json!({"name": "altro"})))
        .await;
    assert_eq!(
        reply.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{}",
        reply.body
    );
    assert_eq!(reply.field(), Some("name"));
    let reply = env.call("PATCH", &uri, Some(json!({}))).await;
    assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
    let reply = env
        .call("PATCH", &uri, Some(json!({"error_sound": "x"})))
        .await;
    assert_eq!(
        reply.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{}",
        reply.body
    );
    let reply = env
        .call(
            "PATCH",
            &uri,
            Some(json!({"description": "morosi", "external_class": null})),
        )
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.body["description"], "morosi");

    // Ripiego inesistente: 422 su `fallback`.
    let reply = env
        .call(
            "PATCH",
            &uri,
            Some(json!({"fallback": {"kind": "extension", "number": "999"}})),
        )
        .await;
    assert_eq!(
        reply.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{}",
        reply.body
    );
    assert_eq!(reply.code(), "validation");
    assert_eq!(reply.field(), Some("fallback"));

    // 422 con una riga per errore.
    let reply = env
        .call(
            "PATCH",
            &uri,
            Some(json!({"steps": [
                {"type": "wait", "seconds": 0},
                {"type": "play", "sound": "manca"},
            ]})),
        )
        .await;
    assert_eq!(
        reply.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{}",
        reply.body
    );
    assert_eq!(reply.field(), Some("steps"));
    let rows = reply.body["error"]["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 2, "{rows:?}");

    // Rami aperti nella risposta del `PATCH`.
    let reply = env
        .call(
            "PATCH",
            &uri,
            Some(json!({"steps": [{"type": "wait", "seconds": 1}]})),
        )
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.body["open_ends"], json!([""]));

    // Giro: il ripiego su sé stesso è 409 `cycle`.
    let reply = env
        .call(
            "PATCH",
            &uri,
            Some(json!({"fallback": {"kind": "dynamic_route", "number": "f5c_moroso"}})),
        )
        .await;
    assert_eq!(reply.status, StatusCode::CONFLICT, "{}", reply.body);
    assert_eq!(reply.code(), "cycle");

    // Catena: b → moroso, c → b, d → c è la quarta: 409 `chain_too_long`.
    let b = env.route("f5c_b", goto_route("f5c_moroso")).await;
    env.route("f5c_c", goto_route("f5c_b")).await;
    let reply = env
        .call("POST", BASE, Some(body("f5c_d", goto_route("f5c_c"))))
        .await;
    assert_eq!(reply.status, StatusCode::CONFLICT, "{}", reply.body);
    assert_eq!(reply.code(), "chain_too_long");
    assert!(
        reply.users().contains(&"dynamic_route f5c_d".to_string()),
        "{}",
        reply.body
    );

    // Citato da un altro instradamento: 409 `in_use` con `users`.
    let reply = env.call("DELETE", &uri, None).await;
    assert_eq!(reply.status, StatusCode::CONFLICT, "{}", reply.body);
    assert_eq!(reply.code(), "in_use");
    assert_eq!(reply.users(), vec!["dynamic_route f5c_b".to_string()]);

    // Cancellazione e 404.
    let c_list = env.call("GET", &format!("{BASE}?q=f5c_c"), None).await;
    let c_uri = format!("{BASE}/{}", c_list.body["items"][0]["id"].as_str().unwrap());
    let b_uri = format!("{BASE}/{}", b["id"].as_str().unwrap());
    for target in [&c_uri, &b_uri, &uri] {
        let reply = env.call("DELETE", target, None).await;
        assert_eq!(reply.status, StatusCode::NO_CONTENT, "{}", reply.body);
    }
    for method in ["GET", "DELETE"] {
        let reply = env.call(method, &uri, None).await;
        assert_eq!(reply.status, StatusCode::NOT_FOUND, "{method}");
        assert_eq!(reply.code(), "not_found");
    }
    let reply = env.call("GET", &format!("{BASE}/non-un-id"), None).await;
    assert_eq!(reply.status, StatusCode::NOT_FOUND);

    // 200 instradamenti: 409 `limit_reached`.
    let now = DateTime::now();
    let docs: Vec<DynamicRoute> = (0..200)
        .map(|index| DynamicRoute {
            id: ObjectId::new(),
            name: format!("r{index:03}"),
            description: String::new(),
            enabled: true,
            fallback: Destination::new(DestinationKind::Hangup, ""),
            external_class: None,
            limits: FlowLimits { total_s: 120 },
            steps: serde_json::from_value(hangup()).unwrap(),
            created_at: now,
            updated_at: now,
        })
        .collect();
    env.cfx
        .acme()
        .db
        .collection::<DynamicRoute>(DYNAMIC_ROUTES_COLLECTION)
        .insert_many(docs)
        .await
        .unwrap();
    let reply = env
        .call("POST", BASE, Some(body("uno_di_troppo", hangup())))
        .await;
    assert_eq!(reply.status, StatusCode::CONFLICT, "{}", reply.body);
    assert_eq!(reply.code(), "limit_reached");
    // L'elenco a cursore scorre i 200 senza ripetere.
    let mut seen = 0;
    let mut cursor = String::new();
    loop {
        let reply = env
            .call("GET", &format!("{BASE}?limit=100&cursor={cursor}"), None)
            .await;
        assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
        seen += reply.body["items"].as_array().unwrap().len();
        match reply.body["next_cursor"].as_str() {
            Some(next) => cursor = next.to_string(),
            None => break,
        }
    }
    assert_eq!(seen, 200);
}

#[tokio::test]
async fn permissions_and_vault_write() {
    let env = env().await;
    let nobody = env.cfx.session("nessuno", &[]).await;
    for (method, uri) in [
        ("GET", BASE.to_string()),
        ("POST", BASE.to_string()),
        ("GET", format!("{BASE}/abc")),
        ("PATCH", format!("{BASE}/abc")),
        ("DELETE", format!("{BASE}/abc")),
        ("GET", format!("{BASE}/abc/runs")),
        ("GET", format!("{BASE}/abc/runs/def")),
    ] {
        let reply = env.call_as(&nobody, method, &uri, Some(json!({}))).await;
        assert_eq!(reply.status, StatusCode::FORBIDDEN, "{method} {uri}");
    }
    let secret = env.secret("tk").await;
    let with_secret = body(
        "f5c_moroso",
        json!([{"type": "http", "method": "GET", "url": "https://example.com/x",
                "auth": {"secret_id": secret, "mode": "bearer"}}]),
    );
    let lister = env
        .cfx
        .app(
            "vault-elenco",
            &[
                (Module::DynamicRoutes, Level::Scrittura),
                (Module::Vault, Level::Elenco),
            ],
        )
        .await;
    let reply = env
        .call_as(&lister.auth, "POST", BASE, Some(with_secret.clone()))
        .await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN, "{}", reply.body);
    let reply = env
        .call_as(
            &lister.auth,
            "POST",
            BASE,
            Some(body("f5c_semplice", hangup())),
        )
        .await;
    assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.body);
    let simple = format!("{BASE}/{}", reply.body["id"].as_str().unwrap());
    let reply = env
        .call_as(
            &lister.auth,
            "PATCH",
            &simple,
            Some(json!({"steps": with_secret["steps"]})),
        )
        .await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN, "{}", reply.body);
    let reply = env
        .call_as(
            &lister.auth,
            "PATCH",
            &simple,
            Some(json!({"description": "senza passi"})),
        )
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let manager = env
        .cfx
        .app(
            "vault-scrittura",
            &[
                (Module::DynamicRoutes, Level::Scrittura),
                (Module::Vault, Level::Scrittura),
            ],
        )
        .await;
    let reply = env
        .call_as(&manager.auth, "POST", BASE, Some(with_secret))
        .await;
    assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.body);
}

/// Il numero di un ripiego esterno, scritto direttamente (nessuna classe da
/// preparare): nell'elenco si vede solo con `PersonalData: Lettura`.
const EXTERNAL: &str = "0612345678";

#[tokio::test]
async fn list_masks_external_fallback_without_personal_data() {
    let env = env().await;
    let now = DateTime::now();
    env.cfx
        .acme()
        .db
        .collection::<DynamicRoute>(DYNAMIC_ROUTES_COLLECTION)
        .insert_one(DynamicRoute {
            id: ObjectId::new(),
            name: "f5c_esterno".to_string(),
            description: String::new(),
            enabled: true,
            fallback: Destination::new(DestinationKind::External, EXTERNAL),
            external_class: None,
            limits: FlowLimits { total_s: 120 },
            steps: serde_json::from_value(hangup()).unwrap(),
            created_at: now,
            updated_at: now,
        })
        .await
        .unwrap();
    let lister = env
        .cfx
        .app("elenco", &[(Module::DynamicRoutes, Level::Elenco)])
        .await;
    let reply = env.call_as(&lister.auth, "GET", BASE, None).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let fallback = &reply.body["items"][0]["fallback"];
    assert_eq!(fallback["kind"], "external");
    let shown = fallback["number"].as_str().unwrap();
    assert!(!shown.is_empty());
    assert!(!shown.contains("2345678"), "{shown}");
    assert!(!reply.body.to_string().contains(EXTERNAL), "{}", reply.body);

    let auditor = env
        .cfx
        .app(
            "dati-personali",
            &[
                (Module::DynamicRoutes, Level::Elenco),
                (Module::PersonalData, Level::Lettura),
            ],
        )
        .await;
    let reply = env.call_as(&auditor.auth, "GET", BASE, None).await;
    assert_eq!(reply.body["items"][0]["fallback"]["number"], EXTERNAL);
}

#[tokio::test]
async fn vault_delete_in_use_has_dynamic_route() {
    let env = env().await;
    let secret = env.secret("tk").await;
    env.route(
        "f5c_moroso",
        json!([{"type": "http", "method": "GET", "url": "https://example.com/x",
                "auth": {"secret_id": secret, "mode": "bearer"}}]),
    )
    .await;
    let reply = env
        .call("DELETE", &format!("/api/v1/vault/secrets/{secret}"), None)
        .await;
    assert_eq!(reply.status, StatusCode::CONFLICT, "{}", reply.body);
    assert_eq!(reply.code(), "in_use");
    assert_eq!(reply.users(), vec!["dynamic_route f5c_moroso".to_string()]);
    let detail = env
        .call("GET", &format!("/api/v1/vault/secrets/{secret}"), None)
        .await;
    assert_eq!(detail.body["used_by"][0]["kind"], "dynamic_route");
    assert_eq!(detail.body["used_by"][0]["name"], "f5c_moroso");
}

fn run_doc(route: &Value, started: i64, outcome: RunOutcome, fallback: bool) -> FlowRun {
    FlowRun {
        id: ObjectId::new(),
        flow: FlowRef {
            kind: "dynamic_route".to_string(),
            id: ObjectId::parse_str(route["id"].as_str().unwrap()).unwrap(),
            number: String::new(),
            name: "f5c_moroso".to_string(),
        },
        call_id: "1700000000.1".to_string(),
        caller_number: "+393331234567".to_string(),
        dialed: "0612000700".to_string(),
        started_at: DateTime::from_millis(started),
        ended_at: Some(DateTime::from_millis(started + 500)),
        duration_ms: Some(500),
        outcome,
        destination: fallback.then(|| Destination::new(DestinationKind::Hangup, "")),
        error: None,
        steps: Vec::new(),
        fallback,
    }
}

#[tokio::test]
async fn runs_filter_fallback_and_cursor() {
    let env = env().await;
    let route = env.route("f5c_moroso", hangup()).await;
    let id = route["id"].as_str().unwrap();
    let mut ids = Vec::new();
    for (at, outcome, fallback) in [
        (1_700_000_001_000, RunOutcome::Completed, true),
        (1_700_000_002_000, RunOutcome::Goto, false),
        (1_700_000_003_000, RunOutcome::Failed, true),
    ] {
        let run = run_doc(&route, at, outcome, fallback);
        start_run(&env.cfx.acme().db, &run).await.unwrap();
        ids.push(run.id.to_hex());
    }
    let base = format!("{BASE}/{id}/runs");
    let first = env.call("GET", &format!("{base}?limit=2"), None).await;
    assert_eq!(first.status, StatusCode::OK, "{}", first.body);
    assert_eq!(first.body["items"].as_array().unwrap().len(), 2);
    assert_eq!(first.body["items"][0]["id"], ids[2]);
    assert_eq!(first.body["items"][0]["fallback"], true);
    assert_eq!(first.body["items"][1]["fallback"], false);
    let cursor = first.body["next_cursor"].as_str().unwrap();
    let second = env
        .call("GET", &format!("{base}?limit=2&cursor={cursor}"), None)
        .await;
    assert_eq!(second.body["items"].as_array().unwrap().len(), 1);
    assert!(second.body["next_cursor"].is_null());

    let only = env
        .call("GET", &format!("{base}?fallback=true"), None)
        .await;
    assert_eq!(only.status, StatusCode::OK, "{}", only.body);
    assert_eq!(only.body["items"].as_array().unwrap().len(), 2);
    let not = env
        .call("GET", &format!("{base}?fallback=false"), None)
        .await;
    assert_eq!(not.body["items"].as_array().unwrap().len(), 1);
    assert_eq!(not.body["items"][0]["id"], ids[1]);
    let both = env
        .call("GET", &format!("{base}?fallback=true&outcome=failed"), None)
        .await;
    assert_eq!(both.body["items"].as_array().unwrap().len(), 1);
    for bad in ["fallback=forse", "outcome=boh", "since=ieri", "cursor=!!"] {
        let reply = env.call("GET", &format!("{base}?{bad}"), None).await;
        assert!(
            matches!(
                reply.status,
                StatusCode::UNPROCESSABLE_ENTITY | StatusCode::BAD_REQUEST
            ),
            "{bad}: {}",
            reply.body
        );
    }

    // Dettaglio: `fallback` e la destinazione del ripiego.
    let one = env.call("GET", &format!("{base}/{}", ids[0]), None).await;
    assert_eq!(one.status, StatusCode::OK, "{}", one.body);
    assert_eq!(one.body["fallback"], true);
    assert_eq!(
        one.body["destination"],
        json!({"kind": "hangup", "number": ""})
    );
    assert_ne!(one.body["caller_number"], "+393331234567");
    let gone = env
        .call("GET", &format!("{base}/{}", ObjectId::new().to_hex()), None)
        .await;
    assert_eq!(gone.status, StatusCode::NOT_FOUND);

    // Con `PersonalData: Lettura` i numeri sono interi.
    let reader = env
        .cfx
        .app(
            "lettore",
            &[
                (Module::DynamicRoutes, Level::Lettura),
                (Module::PersonalData, Level::Lettura),
            ],
        )
        .await;
    let full = env.call_as(&reader.auth, "GET", &base, None).await;
    assert_eq!(full.body["items"][0]["caller_number"], "+393331234567");
}

#[test]
fn openapi_documents_the_dynamic_routes() {
    let document = serde_json::to_value(openapi()).unwrap();
    for path in [
        BASE,
        "/api/v1/dynamic-routes/{id}",
        "/api/v1/dynamic-routes/{id}/runs",
    ] {
        assert!(document["paths"][path].is_object(), "{path}");
    }
    assert!(document["paths"]["/api/v1/dynamic-routes/{id}/runs/{run_id}"]["get"].is_object());
    let schemas = &document["components"]["schemas"];
    for name in [
        "DynamicRouteBody",
        "DynamicRouteDetailBody",
        "NewDynamicRouteBody",
        "DynamicRoutePatchBody",
        "FlowRunBody",
        "FlowRunDetailBody",
    ] {
        assert!(schemas[name].is_object(), "schema {name}");
    }
    assert!(schemas["FlowRunBody"]["properties"]["fallback"].is_object());
    assert!(
        schemas["DestinationKind"]["enum"]
            .as_array()
            .unwrap()
            .contains(&json!("dynamic_route"))
    );
    let tags = document["tags"].as_array().unwrap();
    let tag = tags
        .iter()
        .find(|tag| tag["name"] == "dynamic-routes")
        .expect("tag dynamic-routes");
    let text = tag["description"].as_str().unwrap();
    assert!(
        text.contains("Solo per decidere dove va la chiamata"),
        "{text}"
    );
    assert!(text.contains("a ogni chiamata in arrivo"), "{text}");
    assert!(text.contains("actuators"), "{text}");
}
