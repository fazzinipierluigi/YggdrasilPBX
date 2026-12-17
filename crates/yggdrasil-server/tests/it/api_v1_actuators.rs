//! Rotte v1 degli attuatori (Fase 5, pezzo 2, Task 7; spec §17): i codici di
//! ogni rotta, le righe del 422, `Vault: Scrittura`, il 409 `in_use` della
//! credenziale con `users`, il registro con filtri e cursore e la
//! maschera dei numeri senza `PersonalData: Lettura`. Con MongoDB: sotto
//! `flock`.

use crate::config_v1::{Auth, ConfigFx, Reply, config_fixture, send};

use axum::Router;
use axum::http::StatusCode;
use mongodb::bson::{DateTime, oid::ObjectId};
use serde_json::{Value, json};
use yggdrasil_acl::{Level, Module};
use yggdrasil_heimdall::runs::{FlowRef, FlowRun, RunOutcome, start_run};
use yggdrasil_server::AppState;
use yggdrasil_server::api_v1::openapi;
use yggdrasil_server::services::actuators::ActuatorSecretReferences;
use yggdrasil_telephony::actuator::{ACTUATORS_COLLECTION, Actuator, ActuatorLimits};
use yggdrasil_vault::Vault;

const LONG: &str = "abcdefghij0123456789";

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
    .with_secret_references(std::sync::Arc::new(ActuatorSecretReferences));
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

    async fn actuator(&self, number: &str, name: &str, steps: Value) -> Value {
        let reply = self
            .call(
                "POST",
                "/api/v1/actuators",
                Some(json!({"number": number, "name": name, "steps": steps})),
            )
            .await;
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

fn goto_actuator(number: &str) -> Value {
    json!([{"type": "goto", "destination": {"kind": "actuator", "number": number}}])
}

#[tokio::test]
async fn crud_and_codes() {
    let env = env().await;

    // Creazione: 201 con Location e dettaglio.
    let reply = env
        .call(
            "POST",
            "/api/v1/actuators",
            Some(json!({"number": "600", "name": "Cancello", "steps": hangup()})),
        )
        .await;
    assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.body);
    let id = reply.body["id"].as_str().unwrap().to_string();
    assert_eq!(
        reply.headers.get("location").unwrap().to_str().unwrap(),
        format!("/api/v1/actuators/{id}")
    );
    assert_eq!(reply.body["limits"]["total_s"], 120);
    assert_eq!(reply.body["enabled"], true);
    assert_eq!(reply.body["problems"], json!([]));

    // Lettura ed elenco (senza passi).
    let one = env
        .call("GET", &format!("/api/v1/actuators/{id}"), None)
        .await;
    assert_eq!(one.status, StatusCode::OK);
    assert_eq!(one.body["steps"][0]["type"], "hangup");
    let list = env
        .call("GET", "/api/v1/actuators?q=canc&enabled=true", None)
        .await;
    assert_eq!(list.status, StatusCode::OK);
    assert_eq!(list.body["items"][0]["number"], "600");
    assert!(list.body["items"][0].get("steps").is_none());
    assert_eq!(list.body["items"][0]["steps_count"], 1);
    assert!(list.body["next_cursor"].is_null());
    let none = env
        .call("GET", "/api/v1/actuators?enabled=false", None)
        .await;
    assert_eq!(none.body["items"], json!([]));

    // Numero e nome già presi: 409 conflict.
    for body in [
        json!({"number": "600", "name": "Altro", "steps": hangup()}),
        json!({"number": "601", "name": "cancello", "steps": hangup()}),
    ] {
        let reply = env.call("POST", "/api/v1/actuators", Some(body)).await;
        assert_eq!(reply.status, StatusCode::CONFLICT, "{}", reply.body);
        assert_eq!(reply.code(), "conflict");
    }

    // PATCH: il numero non si cambia (422 su `number`), campo vuoto, tipo
    // di passo e campo sconosciuti.
    let uri = format!("/api/v1/actuators/{id}");
    let reply = env
        .call("PATCH", &uri, Some(json!({"number": "601"})))
        .await;
    assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(reply.field(), Some("number"));
    let reply = env.call("PATCH", &uri, Some(json!({}))).await;
    assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
    let reply = env
        .call("PATCH", &uri, Some(json!({"steps": [{"type": "ssh"}]})))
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
            Some(json!({"steps": [{"type": "hangup", "extra": 1}]})),
        )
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
            Some(json!({"description": "apre", "error_sound": null})),
        )
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.body["description"], "apre");

    // 422 con una riga per ogni errore: heimdall e telephony insieme.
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
    assert_eq!(reply.code(), "validation");
    assert_eq!(reply.field(), Some("steps"));
    let rows = reply.body["error"]["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 2, "{rows:?}");
    assert!(
        rows.iter()
            .all(|row| row["path"].is_string() && row["message"].is_string())
    );

    // Giro: 601 va a 600, poi 600 a 601 è 409 `cycle`; 600 citato è `in_use`.
    let other = env.actuator("601", "Secondo", goto_actuator("600")).await;
    let reply = env
        .call("PATCH", &uri, Some(json!({"steps": goto_actuator("601")})))
        .await;
    assert_eq!(reply.status, StatusCode::CONFLICT, "{}", reply.body);
    assert_eq!(reply.code(), "cycle");
    let reply = env.call("DELETE", &uri, None).await;
    assert_eq!(reply.status, StatusCode::CONFLICT);
    assert_eq!(reply.code(), "in_use");
    assert_eq!(reply.users(), vec!["actuator 601".to_string()]);

    // Cancellazione e 404.
    let other_uri = format!("/api/v1/actuators/{}", other["id"].as_str().unwrap());
    assert_eq!(
        env.call("DELETE", &other_uri, None).await.status,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        env.call("DELETE", &uri, None).await.status,
        StatusCode::NO_CONTENT
    );
    for method in ["GET", "DELETE"] {
        let reply = env.call(method, &uri, None).await;
        assert_eq!(reply.status, StatusCode::NOT_FOUND, "{method}");
    }
    let reply = env.call("GET", "/api/v1/actuators/non-un-id", None).await;
    assert_eq!(reply.status, StatusCode::NOT_FOUND);

    // Corpo non valido: campo sconosciuto e passi mancanti.
    let reply = env
        .call(
            "POST",
            "/api/v1/actuators",
            Some(json!({"number": "602", "name": "X", "steps": hangup(), "foo": 1})),
        )
        .await;
    assert_eq!(
        reply.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{}",
        reply.body
    );
}

#[tokio::test]
async fn permissions_and_vault_list() {
    let env = env().await;
    // Senza il modulo: 403 su ogni rotta.
    let nobody = env.cfx.session("nessuno", &[]).await;
    for (method, uri) in [
        ("GET", "/api/v1/actuators"),
        ("POST", "/api/v1/actuators"),
        ("GET", "/api/v1/actuators/abc"),
        ("PATCH", "/api/v1/actuators/abc"),
        ("DELETE", "/api/v1/actuators/abc"),
        ("GET", "/api/v1/actuators/abc/runs"),
        ("GET", "/api/v1/actuators/abc/runs/def"),
    ] {
        let reply = env.call_as(&nobody, method, uri, Some(json!({}))).await;
        assert_eq!(reply.status, StatusCode::FORBIDDEN, "{method} {uri}");
    }
    // Una applicazione con `Actuators: Scrittura` ma senza `Vault`
    // scrive passi senza credenziali, non con un `secret_id`.
    let secret = env.secret("tk").await;
    let app = env
        .cfx
        .app("senza-vault", &[(Module::Actuators, Level::Scrittura)])
        .await;
    let with_secret = json!({"number": "600", "name": "Cancello", "steps": [
        {"type": "http", "method": "GET", "url": "https://example.com/x",
         "auth": {"secret_id": secret, "mode": "bearer"}}
    ]});
    let reply = env
        .call_as(
            &app.auth,
            "POST",
            "/api/v1/actuators",
            Some(with_secret.clone()),
        )
        .await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN, "{}", reply.body);
    let reply = env
        .call_as(
            &app.auth,
            "POST",
            "/api/v1/actuators",
            Some(json!({"number": "601", "name": "Semplice", "steps": hangup()})),
        )
        .await;
    assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.body);
    let simple = format!("/api/v1/actuators/{}", reply.body["id"].as_str().unwrap());
    // `Vault: Elenco` non basta (Ruling P6): chi punta una credenziale verso
    // un host suo la legge, quindi serve `Vault: Scrittura`. Né creazione
    // né `PATCH` con i passi.
    let lister = env
        .cfx
        .app(
            "vault-elenco",
            &[
                (Module::Actuators, Level::Scrittura),
                (Module::Vault, Level::Elenco),
            ],
        )
        .await;
    let reply = env
        .call_as(
            &lister.auth,
            "POST",
            "/api/v1/actuators",
            Some(with_secret.clone()),
        )
        .await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN, "{}", reply.body);
    let reply = env
        .call_as(
            &lister.auth,
            "PATCH",
            &simple,
            Some(json!({"steps": with_secret["steps"]})),
        )
        .await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN, "{}", reply.body);
    // Un `PATCH` senza passi resta libero.
    let reply = env
        .call_as(
            &lister.auth,
            "PATCH",
            &simple,
            Some(json!({"description": "senza passi"})),
        )
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    // Con `Vault: Scrittura` si crea.
    let manager = env
        .cfx
        .app(
            "vault-scrittura",
            &[
                (Module::Actuators, Level::Scrittura),
                (Module::Vault, Level::Scrittura),
            ],
        )
        .await;
    let reply = env
        .call_as(
            &manager.auth,
            "POST",
            "/api/v1/actuators",
            Some(with_secret),
        )
        .await;
    assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.body);
}

#[tokio::test]
async fn vault_delete_in_use_has_users() {
    let env = env().await;
    let secret = env.secret("tk").await;
    env.actuator(
        "600",
        "Cancello",
        json!([{"type": "http", "method": "GET", "url": "https://example.com/x",
                "auth": {"secret_id": secret, "mode": "bearer"}}]),
    )
    .await;
    let reply = env
        .call("DELETE", &format!("/api/v1/vault/secrets/{secret}"), None)
        .await;
    assert_eq!(reply.status, StatusCode::CONFLICT, "{}", reply.body);
    assert_eq!(reply.code(), "in_use");
    assert_eq!(reply.users(), vec!["actuator 600 Cancello".to_string()]);
    assert_eq!(
        reply.body["error"]["message"],
        "La credenziale è usata da: 600 Cancello."
    );
    // Il dettaglio del segreto dice chi lo usa.
    let detail = env
        .call("GET", &format!("/api/v1/vault/secrets/{secret}"), None)
        .await;
    assert_eq!(detail.body["used_by"][0]["kind"], "actuator");
    assert_eq!(detail.body["used_by"][0]["name"], "600 Cancello");
}

#[tokio::test]
async fn limit_reached_at_200() {
    let env = env().await;
    let now = DateTime::now();
    let docs: Vec<Actuator> = (0..200)
        .map(|index| Actuator {
            id: ObjectId::new(),
            number: format!("7{index:03}"),
            name: format!("Attuatore {index}"),
            name_lower: format!("attuatore {index}"),
            description: String::new(),
            enabled: true,
            allowed_extensions: Vec::new(),
            external_class: None,
            error_sound: None,
            limits: ActuatorLimits { total_s: 120 },
            steps: serde_json::from_value(hangup()).unwrap(),
            created_at: now,
            updated_at: now,
        })
        .collect();
    env.cfx
        .acme()
        .db
        .collection::<Actuator>(ACTUATORS_COLLECTION)
        .insert_many(docs)
        .await
        .unwrap();
    let reply = env
        .call(
            "POST",
            "/api/v1/actuators",
            Some(json!({"number": "600", "name": "Uno di troppo", "steps": hangup()})),
        )
        .await;
    assert_eq!(reply.status, StatusCode::CONFLICT, "{}", reply.body);
    assert_eq!(reply.code(), "limit_reached");
    // L'elenco a cursore scorre i 200 senza ripetere.
    let mut seen = 0;
    let mut cursor = String::new();
    loop {
        let uri = format!("/api/v1/actuators?limit=100&cursor={cursor}");
        let reply = env.call("GET", &uri, None).await;
        assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
        seen += reply.body["items"].as_array().unwrap().len();
        match reply.body["next_cursor"].as_str() {
            Some(next) => cursor = next.to_string(),
            None => break,
        }
    }
    assert_eq!(seen, 200);
}

fn run_doc(actuator: &Value, started: i64, outcome: RunOutcome) -> FlowRun {
    FlowRun {
        id: ObjectId::new(),
        flow: FlowRef {
            kind: "actuator".to_string(),
            id: ObjectId::parse_str(actuator["id"].as_str().unwrap()).unwrap(),
            number: "600".to_string(),
            name: "Cancello".to_string(),
        },
        call_id: "1700000000.1".to_string(),
        caller_number: "+393331234567".to_string(),
        dialed: "600".to_string(),
        started_at: DateTime::from_millis(started),
        ended_at: Some(DateTime::from_millis(started + 500)),
        duration_ms: Some(500),
        outcome,
        destination: None,
        error: None,
        steps: Vec::new(),
        fallback: false,
    }
}

#[tokio::test]
async fn runs_routes_filters_and_cursor() {
    let env = env().await;
    let actuator = env.actuator("600", "Cancello", hangup()).await;
    let id = actuator["id"].as_str().unwrap();
    let mut ids = Vec::new();
    for (at, outcome) in [
        (1_700_000_001_000, RunOutcome::Completed),
        (1_700_000_002_000, RunOutcome::Failed),
        (1_700_000_003_000, RunOutcome::Completed),
    ] {
        let run = run_doc(&actuator, at, outcome);
        start_run(&env.cfx.acme().db, &run).await.unwrap();
        ids.push(run.id.to_hex());
    }
    let base = format!("/api/v1/actuators/{id}/runs");
    let first = env.call("GET", &format!("{base}?limit=2"), None).await;
    assert_eq!(first.status, StatusCode::OK, "{}", first.body);
    assert_eq!(first.body["items"].as_array().unwrap().len(), 2);
    assert_eq!(first.body["items"][0]["id"], ids[2]);
    let cursor = first.body["next_cursor"].as_str().unwrap();
    let second = env
        .call("GET", &format!("{base}?limit=2&cursor={cursor}"), None)
        .await;
    assert_eq!(second.body["items"].as_array().unwrap().len(), 1);
    assert!(second.body["next_cursor"].is_null());
    let failed = env
        .call("GET", &format!("{base}?outcome=failed"), None)
        .await;
    assert_eq!(failed.body["items"].as_array().unwrap().len(), 1);
    let since = env
        .call("GET", &format!("{base}?since=2023-11-14T22:13:22Z"), None)
        .await;
    assert_eq!(
        since.body["items"].as_array().unwrap().len(),
        2,
        "{}",
        since.body
    );
    for bad in ["outcome=boh", "since=ieri", "cursor=!!"] {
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

    // Senza `PersonalData: Lettura` i numeri sono mascherati.
    let masked = &first.body["items"][0]["caller_number"];
    assert_ne!(masked, "+393331234567");
    let reader = env
        .cfx
        .app(
            "lettore",
            &[
                (Module::Actuators, Level::Lettura),
                (Module::PersonalData, Level::Lettura),
            ],
        )
        .await;
    let full = env.call_as(&reader.auth, "GET", &base, None).await;
    assert_eq!(full.body["items"][0]["caller_number"], "+393331234567");

    // Dettaglio dell'esecuzione e 404.
    let one = env.call("GET", &format!("{base}/{}", ids[1]), None).await;
    assert_eq!(one.status, StatusCode::OK, "{}", one.body);
    assert_eq!(one.body["outcome"], "failed");
    assert_eq!(one.body["call_id"], "1700000000.1");
    assert_eq!(one.body["steps"], json!([]));
    let gone = env
        .call("GET", &format!("{base}/{}", ObjectId::new().to_hex()), None)
        .await;
    assert_eq!(gone.status, StatusCode::NOT_FOUND);
    let gone = env
        .call(
            "GET",
            &format!("/api/v1/actuators/{}/runs", ObjectId::new().to_hex()),
            None,
        )
        .await;
    assert_eq!(gone.status, StatusCode::NOT_FOUND);
}

#[test]
fn openapi_documents_the_actuators() {
    let document = serde_json::to_value(openapi()).unwrap();
    for path in [
        "/api/v1/actuators",
        "/api/v1/actuators/{id}",
        "/api/v1/actuators/{id}/runs",
    ] {
        assert!(document["paths"][path].is_object(), "{path}");
    }
    assert!(document["paths"]["/api/v1/actuators/{id}/runs/{run_id}"]["get"].is_object());
    let schemas = &document["components"]["schemas"];
    for name in [
        "Step",
        "ActuatorBody",
        "ActuatorDetailBody",
        "NewActuatorBody",
        "ActuatorPatchBody",
        "FlowRunBody",
        "FlowRunDetailBody",
    ] {
        assert!(schemas[name].is_object(), "schema {name}");
    }
    assert!(
        schemas["DestinationKind"]["enum"]
            .as_array()
            .unwrap()
            .contains(&json!("actuator"))
    );
    let tags = document["tags"].as_array().unwrap();
    assert!(tags.iter().any(|tag| {
        tag["name"] == "actuators"
            && tag["description"]
                .as_str()
                .is_some_and(|text| text.len() > 500)
    }));
}
