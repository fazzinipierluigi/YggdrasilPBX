//! Rotte v1 degli script (spec degli script, §22): i codici di ogni rotta,
//! i 422 con `field` e `rows`, i 422 dedicati di `mode: read`, `pbx_api` e
//! `fs`, `Vault: Scrittura`, la verifica della sintassi con `muspell` vero
//! (`YGGDRASIL_TEST_MUSPELL`, impostata da `packaging/dev/test.sh`), lo stato
//! dell'isolamento, il 409 della credenziale con `script <nome>` e
//! l'OpenAPI. Con MongoDB: sotto `flock`.

use crate::config_v1::{Auth, ConfigFx, Reply, config_fixture, send};

use std::path::PathBuf;

use axum::Router;
use axum::http::StatusCode;
use mongodb::bson::{DateTime, oid::ObjectId};
use serde_json::{Value, json};
use yggdrasil_acl::{Level, Module};
use yggdrasil_heimdall::scripts::{SCRIPTS_COLLECTION, Script, code_sha256};
use yggdrasil_server::AppState;
use yggdrasil_server::api_v1::openapi;
use yggdrasil_server::scripts::ScriptsShared;
use yggdrasil_server::scripts::limiter::ScriptLimiter;
use yggdrasil_server::scripts::sandbox::SandboxState;
use yggdrasil_server::services::FlowSecretReferences;
use yggdrasil_vault::Vault;
use yggdrasil_wire::scripts::Language;

const LONG: &str = "abcdefghij0123456789";
const CODE: &str = "function main(vars) { return { vars: { moroso: \"no\" } }; }";

pub(crate) struct Env {
    cfx: ConfigFx,
    router: Router,
    admin: Auth,
    _data: tempfile::TempDir,
}

/// La v1 con il portafoglio; con `isolated` l'isolamento confermato da una
/// sonda vera di `muspell`, senza lo stato mai verificato.
pub(crate) async fn env(isolated: bool) -> Env {
    let cfx = config_fixture().await;
    yggdrasil_db::apply_pending(&cfx.acme().db, &yggdrasil_vault::VAULT_MIGRATIONS)
        .await
        .unwrap();
    let data = tempfile::tempdir().unwrap();
    let vault = Vault::load(data.path()).unwrap();
    let scripts = if isolated {
        // La sonda prova la chiave maestra (se c'è già) e `/etc/passwd`.
        let key = data.path().join("vault/master.key");
        let muspell = PathBuf::from(
            std::env::var("YGGDRASIL_TEST_MUSPELL")
                .expect("YGGDRASIL_TEST_MUSPELL mancante: lanciare con packaging/dev/test.sh"),
        );
        let sandbox = SandboxState::new(muspell, key);
        assert!(sandbox.probe_now().await.available);
        ScriptsShared {
            sandbox,
            limiter: ScriptLimiter::default(),
            ..Default::default()
        }
    } else {
        ScriptsShared::default()
    };
    let state = AppState {
        vault,
        scripts,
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
    pub(crate) async fn call(&self, method: &str, uri: &str, body: Option<Value>) -> Reply {
        send(&self.router, method, uri, &self.admin, body).await
    }

    async fn call_as(&self, auth: &Auth, method: &str, uri: &str, body: Option<Value>) -> Reply {
        send(&self.router, method, uri, auth, body).await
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

fn rows(reply: &Reply) -> Vec<String> {
    reply.body["error"]["rows"]
        .as_array()
        .map(|rows| {
            rows.iter()
                .filter_map(|row| row["path"].as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

#[tokio::test]
async fn crud_and_codes() {
    let env = env(false).await;

    // Creazione: 201 con Location e dettaglio (senza isolamento la sintassi
    // non si verifica: `sandbox_unavailable`).
    let reply = env
        .call(
            "POST",
            "/api/v1/scripts",
            Some(json!({"name": "crm_moroso", "code": CODE,
                        "network": [{"host": "crm.example.com", "scheme": "https"}]})),
        )
        .await;
    assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.body);
    let id = reply.body["id"].as_str().unwrap().to_string();
    assert_eq!(
        reply.headers.get("location").unwrap().to_str().unwrap(),
        format!("/api/v1/scripts/{id}")
    );
    assert_eq!(reply.body["revision"], 1);
    assert_eq!(reply.body["language"], "javascript");
    assert_eq!(reply.body["code"], CODE);
    assert_eq!(reply.body["code_sha256"], code_sha256(CODE));
    assert_eq!(reply.body["problems"], json!(["sandbox_unavailable"]));
    assert_eq!(reply.body["exec"], json!([]));
    assert!(reply.body["created_at"].is_string());

    // Lettura ed elenco (senza codice).
    let uri = format!("/api/v1/scripts/{id}");
    let one = env.call("GET", &uri, None).await;
    assert_eq!(one.status, StatusCode::OK);
    assert_eq!(one.body["network"][0]["host"], "crm.example.com");
    let list = env.call("GET", "/api/v1/scripts?q=crm", None).await;
    assert_eq!(list.status, StatusCode::OK, "{}", list.body);
    assert_eq!(list.body["items"][0]["name"], "crm_moroso");
    assert!(list.body["items"][0].get("code").is_none());
    assert!(list.body["next_cursor"].is_null());

    // 404.
    for missing in [ObjectId::new().to_hex(), "abc".to_string()] {
        let reply = env
            .call("GET", &format!("/api/v1/scripts/{missing}"), None)
            .await;
        assert_eq!(reply.status, StatusCode::NOT_FOUND);
        assert_eq!(reply.code(), "not_found");
    }

    // Nome già preso: 409 conflict.
    let reply = env
        .call(
            "POST",
            "/api/v1/scripts",
            Some(json!({"name": "crm_moroso", "code": CODE})),
        )
        .await;
    assert_eq!(reply.status, StatusCode::CONFLICT, "{}", reply.body);
    assert_eq!(reply.code(), "conflict");

    // PATCH: codice → revisione 2; corpo vuoto 422.
    let reply = env
        .call("PATCH", &uri, Some(json!({"code": format!("{CODE}\n")})))
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.body["revision"], 2);
    let reply = env.call("PATCH", &uri, Some(json!({}))).await;
    assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);

    // 422 con `field` e `rows`.
    let reply = env
        .call(
            "PATCH",
            &uri,
            Some(
                json!({"network": [{"host": "crm.example.com", "scheme": "https"},
                                    {"host": "*.example.com", "scheme": "https"}]}),
            ),
        )
        .await;
    assert_eq!(
        reply.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{}",
        reply.body
    );
    assert_eq!(reply.code(), "validation");
    assert_eq!(reply.field(), Some("network"));
    assert_eq!(rows(&reply), vec!["network.1.host".to_string()]);
    let reply = env
        .call("PATCH", &uri, Some(json!({"code": "a\u{0}b"})))
        .await;
    assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(reply.field(), Some("code"));

    // 422 dedicati di `mode: read`, `pbx_api` e `fs`.
    let reply = env
        .call(
            "POST",
            "/api/v1/scripts",
            Some(json!({"name": "leggi", "code": CODE,
                        "credentials": [{"name": "c", "secret_id": ObjectId::new().to_hex(),
                                         "mode": "read", "hosts": ["crm.example.com"]}]})),
        )
        .await;
    assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(reply.field(), Some("credentials"));
    assert!(
        reply.body["error"]["message"]
            .as_str()
            .unwrap()
            .contains("non sono leggibili dagli script")
    );
    for (key, text) in [("pbx_api", "Fase 6"), ("fs", "L'accesso ai file")] {
        let reply = env.call("PATCH", &uri, Some(json!({ key: [] }))).await;
        assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(reply.field(), Some(key));
        assert!(
            reply.body["error"]["message"]
                .as_str()
                .unwrap()
                .contains(text),
            "{}",
            reply.body
        );
    }

    // 413: corpo oltre il limite della v1.
    let reply = env
        .call(
            "POST",
            "/api/v1/scripts",
            Some(json!({"name": "enorme", "code": "x".repeat(3 * 1024 * 1024)})),
        )
        .await;
    assert_eq!(reply.status, StatusCode::PAYLOAD_TOO_LARGE);

    // 409 in_use: un attuatore lo usa.
    let reply = env
        .call(
            "POST",
            "/api/v1/actuators",
            Some(json!({"number": "600", "name": "Cancello",
                        "steps": [{"type": "script", "script_id": id}]})),
        )
        .await;
    assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.body);
    let actuator = reply.body["id"].as_str().unwrap().to_string();
    let reply = env.call("DELETE", &uri, None).await;
    assert_eq!(reply.status, StatusCode::CONFLICT, "{}", reply.body);
    assert_eq!(reply.code(), "in_use");
    assert_eq!(reply.users(), vec!["actuator 600 Cancello".to_string()]);
    let one = env.call("GET", &uri, None).await;
    assert_eq!(one.body["used_by"], json!(["actuator 600 Cancello"]));
    env.call("DELETE", &format!("/api/v1/actuators/{actuator}"), None)
        .await;

    // 204, poi 404.
    let reply = env.call("DELETE", &uri, None).await;
    assert_eq!(reply.status, StatusCode::NO_CONTENT, "{}", reply.body);
    let reply = env.call("DELETE", &uri, None).await;
    assert_eq!(reply.status, StatusCode::NOT_FOUND);

    // 403 senza il modulo, su ogni rotta.
    let nobody = env.cfx.session("nessuno", &[]).await;
    for (method, uri) in [
        ("GET", "/api/v1/scripts"),
        ("POST", "/api/v1/scripts"),
        ("GET", "/api/v1/scripts/abc"),
        ("PATCH", "/api/v1/scripts/abc"),
        ("DELETE", "/api/v1/scripts/abc"),
        ("POST", "/api/v1/scripts/check"),
        ("GET", "/api/v1/scripts/sandbox"),
    ] {
        let reply = env.call_as(&nobody, method, uri, Some(json!({}))).await;
        assert_eq!(reply.status, StatusCode::FORBIDDEN, "{method} {uri}");
    }

    // 409 limit_reached a 200 script.
    let now = DateTime::now();
    let docs: Vec<Script> = (0..200)
        .map(|index| Script {
            id: ObjectId::new(),
            name: format!("s{index:03}"),
            description: String::new(),
            language: Language::Javascript,
            code: CODE.to_string(),
            code_sha256: code_sha256(CODE),
            revision: 1,
            network: Vec::new(),
            credentials: Vec::new(),
            exec: Vec::new(),
            databases: vec![],
            unchecked: false,
            created_at: now,
            updated_at: now,
            updated_by: "test".to_string(),
        })
        .collect();
    env.cfx
        .acme()
        .db
        .collection::<Script>(SCRIPTS_COLLECTION)
        .insert_many(docs)
        .await
        .unwrap();
    let reply = env
        .call(
            "POST",
            "/api/v1/scripts",
            Some(json!({"name": "di_troppo", "code": CODE})),
        )
        .await;
    assert_eq!(reply.status, StatusCode::CONFLICT, "{}", reply.body);
    assert_eq!(reply.code(), "limit_reached");
    // L'elenco a cursore scorre i 200 senza ripetere.
    let mut seen = 0;
    let mut cursor = String::new();
    loop {
        let reply = env
            .call(
                "GET",
                &format!("/api/v1/scripts?limit=70&cursor={cursor}"),
                None,
            )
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

/// `Vault: Scrittura` per le credenziali (Ruling P8): un'applicazione con
/// `Scripts: Scrittura` e `Vault: Elenco` cambia il codice, non le
/// credenziali.
#[tokio::test]
async fn vault_write_for_credentials() {
    let env = env(false).await;
    let secret = env.secret("crm").await;
    let body = json!({"name": "crm_moroso", "code": CODE,
        "network": [{"host": "crm.example.com", "scheme": "https"}],
        "credentials": [{"name": "crm", "secret_id": secret, "mode": "bearer",
                         "hosts": ["crm.example.com"]}]});
    let lister = env
        .cfx
        .app(
            "vault-elenco",
            &[
                (Module::Scripts, Level::Scrittura),
                (Module::Vault, Level::Elenco),
            ],
        )
        .await;
    let reply = env
        .call_as(&lister.auth, "POST", "/api/v1/scripts", Some(body.clone()))
        .await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN, "{}", reply.body);
    let reply = env.call("POST", "/api/v1/scripts", Some(body)).await;
    assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.body);
    let uri = format!("/api/v1/scripts/{}", reply.body["id"].as_str().unwrap());
    let reply = env
        .call_as(
            &lister.auth,
            "PATCH",
            &uri,
            Some(json!({"code": "// nuovo"})),
        )
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let reply = env
        .call_as(
            &lister.auth,
            "PATCH",
            &uri,
            Some(json!({"credentials": []})),
        )
        .await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN, "{}", reply.body);
    // L'audit porta il chiamante dell'applicazione.
    let entries = env.cfx.audit("script.update").await;
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].user, lister.actor);
}

#[tokio::test]
async fn check_route() {
    let env = env(true).await;
    let reply = env
        .call(
            "POST",
            "/api/v1/scripts/check",
            Some(json!({"language": "javascript", "code": CODE})),
        )
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.body, json!({"ok": true}));
    let reply = env
        .call(
            "POST",
            "/api/v1/scripts/check",
            Some(json!({"language": "javascript", "code": "function main( {"})),
        )
        .await;
    assert_eq!(
        reply.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{}",
        reply.body
    );
    assert_eq!(reply.field(), Some("code"));
    assert!(
        reply.body["error"]["message"]
            .as_str()
            .unwrap()
            .starts_with("riga 1, colonna "),
        "{}",
        reply.body
    );
    // Con l'isolamento la creazione verifica: nessun `problems`.
    let reply = env
        .call(
            "POST",
            "/api/v1/scripts",
            Some(json!({"name": "verificato", "code": CODE})),
        )
        .await;
    assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.body);
    assert_eq!(reply.body["problems"], json!([]));

    // Senza isolamento: 503 `sandbox_unavailable`.
    let closed = env_router_without_sandbox(&env);
    let reply = send(
        &closed,
        "POST",
        "/api/v1/scripts/check",
        &env.admin,
        Some(json!({"language": "javascript", "code": CODE})),
    )
    .await;
    assert_eq!(
        reply.status,
        StatusCode::SERVICE_UNAVAILABLE,
        "{}",
        reply.body
    );
    assert_eq!(reply.code(), "sandbox_unavailable");
}

fn env_router_without_sandbox(env: &Env) -> Router {
    let state = AppState {
        scripts: ScriptsShared::default(),
        ..env.cfx.state().clone()
    };
    yggdrasil_server::api_v1::router(state)
}

#[tokio::test]
async fn sandbox_route() {
    let env = env(false).await;
    let reply = env.call("GET", "/api/v1/scripts/sandbox", None).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.body["available"], false);
    assert!(reply.body["landlock_abi"].is_null());
    assert!(reply.body["reason"].is_string());
    let limits = &reply.body["limits"];
    assert_eq!(limits["max_code_bytes"], 65_536);
    assert_eq!(limits["max_scripts"], 200);
    assert_eq!(limits["timeout_s_default"], 5);
    assert_eq!(limits["max_processes_platform"], 32);
    // `Scripts: Elenco` basta.
    let app = env
        .cfx
        .app("elenco", &[(Module::Scripts, Level::Elenco)])
        .await;
    let reply = env
        .call_as(&app.auth, "GET", "/api/v1/scripts/sandbox", None)
        .await;
    assert_eq!(reply.status, StatusCode::OK);
    let reply = env
        .call_as(
            &app.auth,
            "POST",
            "/api/v1/scripts/check",
            Some(json!({"code": CODE})),
        )
        .await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn vault_delete_in_use_has_script() {
    let env = env(false).await;
    let secret = env.secret("f5d-crm").await;
    let reply = env
        .call(
            "POST",
            "/api/v1/scripts",
            Some(json!({"name": "f5d_moroso", "code": CODE,
                "network": [{"host": "crm.example.com", "scheme": "https"}],
                "credentials": [{"name": "crm", "secret_id": secret, "mode": "bearer",
                                 "hosts": ["crm.example.com"]}]})),
        )
        .await;
    assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.body);
    let reply = env
        .call("DELETE", &format!("/api/v1/vault/secrets/{secret}"), None)
        .await;
    assert_eq!(reply.status, StatusCode::CONFLICT, "{}", reply.body);
    assert_eq!(reply.code(), "in_use");
    assert_eq!(reply.users(), vec!["script f5d_moroso".to_string()]);
    let detail = env
        .call("GET", &format!("/api/v1/vault/secrets/{secret}"), None)
        .await;
    assert_eq!(detail.body["used_by"][0]["kind"], "script");
    assert_eq!(detail.body["used_by"][0]["name"], "f5d_moroso");
}

#[test]
fn openapi_documents_the_scripts() {
    let document = serde_json::to_value(openapi()).unwrap();
    for path in [
        "/api/v1/scripts",
        "/api/v1/scripts/{id}",
        "/api/v1/scripts/check",
        "/api/v1/scripts/sandbox",
    ] {
        assert!(document["paths"][path].is_object(), "{path}");
    }
    let schemas = &document["components"]["schemas"];
    for name in [
        "ScriptBody",
        "ScriptDetailBody",
        "NewScriptBody",
        "ScriptPatchBody",
        "ScriptCheckBody",
        "SandboxBody",
        "ScriptStep",
    ] {
        assert!(schemas[name].is_object(), "schema {name}");
    }
    let tags = document["tags"].as_array().unwrap();
    let scripts = tags
        .iter()
        .find(|tag| tag["name"] == "scripts")
        .expect("tag scripts");
    let text = scripts["description"].as_str().unwrap();
    assert!(text.len() > 1000, "{text}");
    for needle in [
        "Landlock",
        "seccomp",
        "http.request",
        "log.info",
        "Vault: Scrittura",
    ] {
        assert!(text.contains(needle), "{needle}");
    }
}
