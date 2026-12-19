//! Rotte v1 della piattaforma per le approvazioni degli `exec` degli script
//! (pezzo 4b, spec §22): le cinque rotte e i loro codici, i tre 409, il 422
//! sul corpo sconosciuto, e il tenant che non raggiunge nessuna delle cinque
//! né cambia uno stato dalle proprie rotte. Con MongoDB: sotto `flock`.

use crate::config_v1::{Auth, ConfigFx, Reply, TEST_IP, config_fixture, send_raw};

use axum::Router;
use axum::http::StatusCode;
use mongodb::bson::{Document, doc, oid::ObjectId};
use serde_json::{Value, json};
use yggdrasil_acl::{Level, Module};
use yggdrasil_heimdall::exec_approvals::SANDBOX_MIGRATIONS;
use yggdrasil_heimdall::scripts::SCRIPTS_COLLECTION;
use yggdrasil_server::api_v1::all_routes;

const CODE: &str = "function main(vars) { return null; }";
const BASE: &str = "/api/v1/platform/script-approvals";

struct Env {
    cfx: ConfigFx,
    router: Router,
    tenant_admin: Auth,
    platform: Auth,
    admin_id: String,
}

async fn env() -> Env {
    let cfx = config_fixture().await;
    yggdrasil_db::apply_pending(&cfx.state().mongo.control(), &SANDBOX_MIGRATIONS)
        .await
        .unwrap();
    let router = cfx.router_with_client();
    let (_, tenant_admin) = cfx.admin().await;
    let (admin_id, cookie) = cfx.platform_admin().await;
    Env {
        cfx,
        router,
        tenant_admin,
        platform: Auth::Cookie(cookie),
        admin_id,
    }
}

impl Env {
    async fn call_as(&self, auth: &Auth, method: &str, uri: &str, body: Option<Value>) -> Reply {
        send_raw(
            &self.router,
            method,
            uri,
            auth,
            &[("x-test-ip", TEST_IP)],
            body.map(|body| body.to_string()),
        )
        .await
    }

    async fn call(&self, method: &str, uri: &str, body: Option<Value>) -> Reply {
        self.call_as(&self.platform, method, uri, body).await
    }

    /// Crea uno script del tenant con la richiesta `prog` su `path`.
    async fn script(&self, name: &str, path: &str) -> String {
        let reply = self
            .call_as(
                &self.tenant_admin,
                "POST",
                "/api/v1/scripts",
                Some(json!({"name": name, "code": CODE, "exec": [
                    {"name": "prog", "path": path, "args": [{"literal": "--varco"}],
                     "reason": "apre il varco"}]})),
            )
            .await;
        assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.body);
        reply.body["id"].as_str().unwrap().to_string()
    }

    async fn pending_ids(&self) -> Vec<String> {
        let reply = self.call("GET", BASE, None).await;
        assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
        reply.body["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|item| item["id"].as_str().unwrap().to_string())
            .collect()
    }
}

#[tokio::test]
async fn routes_and_codes() {
    let env = env().await;
    let script = env.script("apri", "/usr/bin/echo").await;
    env.script("rotto", "/usr/bin/yggdrasil-non-esiste").await;

    // Elenco: `pending` per predefinito, a cursore, date in RFC 3339.
    let reply = env.call("GET", BASE, None).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.body["items"].as_array().unwrap().len(), 2);
    assert!(reply.body["next_cursor"].is_null());
    let first = &reply.body["items"][0];
    assert_eq!(first["status"], "pending");
    assert_eq!(first["tenant"], "acme");
    assert_eq!(first["exec_name"], "prog");
    assert!(first["requested_at"].as_str().unwrap().contains('T'));
    assert_eq!(first["request"]["args"], json!([{"literal": "--varco"}]));
    let page = env.call("GET", &format!("{BASE}?limit=1"), None).await;
    assert_eq!(page.body["items"].as_array().unwrap().len(), 1);
    let cursor = page.body["next_cursor"].as_str().unwrap().to_string();
    let next = env
        .call("GET", &format!("{BASE}?limit=1&cursor={cursor}"), None)
        .await;
    assert_eq!(next.body["items"].as_array().unwrap().len(), 1);
    assert!(next.body["next_cursor"].is_null());
    let none = env
        .call("GET", &format!("{BASE}?status=approved"), None)
        .await;
    assert_eq!(none.body["items"], json!([]));
    let bad = env.call("GET", &format!("{BASE}?status=zzz"), None).await;
    assert_eq!(bad.status, StatusCode::BAD_REQUEST, "{}", bad.body);
    assert_eq!(bad.code(), "validation");
    assert_eq!(bad.field(), Some("status"));
    let worse = env.call("GET", &format!("{BASE}?limit=0"), None).await;
    assert_eq!(worse.status, StatusCode::BAD_REQUEST);
    let worse = env.call("GET", &format!("{BASE}?cursor=!!!"), None).await;
    assert_eq!(worse.status, StatusCode::BAD_REQUEST);

    let ids = env.pending_ids().await;
    let mut good = String::new();
    for id in &ids {
        let reply = env.call("GET", &format!("{BASE}/{id}"), None).await;
        if reply.body["approval"]["script_id"] == script.as_str() {
            good = id.clone();
        }
    }
    assert!(!good.is_empty());
    let bad_one = ids.iter().find(|id| **id != good).unwrap().clone();

    // Dettaglio: codice completo, nove controlli, impronta attuale.
    let detail = env.call("GET", &format!("{BASE}/{good}"), None).await;
    assert_eq!(detail.status, StatusCode::OK, "{}", detail.body);
    assert_eq!(detail.body["code"], CODE);
    assert_eq!(detail.body["code_current"], true);
    // Chi approva sa in che linguaggio è il codice (§14.1).
    assert_eq!(detail.body["language"], "javascript");
    assert_eq!(detail.body["checks"].as_array().unwrap().len(), 9);
    assert_eq!(detail.body["checks"][0]["name"], "allowed_dir");
    assert_eq!(detail.body["current"]["sha256"].as_str().unwrap().len(), 64);
    assert_eq!(detail.body["approval"]["id"], good.as_str());
    for missing in [ObjectId::new().to_hex(), "non-un-id".to_string()] {
        let reply = env.call("GET", &format!("{BASE}/{missing}"), None).await;
        assert_eq!(reply.status, StatusCode::NOT_FOUND, "{missing}");
        assert_eq!(reply.code(), "not_found");
    }

    // 409 `program_invalid`: il file non c'è.
    let reply = env
        .call(
            "POST",
            &format!("{BASE}/{bad_one}/approve"),
            Some(json!({})),
        )
        .await;
    assert_eq!(reply.status, StatusCode::CONFLICT, "{}", reply.body);
    assert_eq!(reply.code(), "program_invalid");
    assert!(
        reply.body["error"]["message"]
            .as_str()
            .unwrap()
            .contains("regular_file")
    );

    // 409 `superseded`: il codice cambia dietro le spalle del dettaglio.
    let new_code = "function main(vars) { return { vars: {} }; }";
    env.cfx
        .acme()
        .db
        .collection::<Document>(SCRIPTS_COLLECTION)
        .update_one(
            doc! { "_id": ObjectId::parse_str(&script).unwrap() },
            doc! { "$set": { "code": new_code,
            "code_sha256": yggdrasil_heimdall::scripts::code_sha256(new_code) } },
        )
        .await
        .unwrap();
    let reply = env
        .call("POST", &format!("{BASE}/{good}/approve"), Some(json!({})))
        .await;
    assert_eq!(reply.status, StatusCode::CONFLICT, "{}", reply.body);
    assert_eq!(reply.code(), "superseded");
    let listed = env
        .call("GET", &format!("{BASE}?status=superseded"), None)
        .await;
    assert_eq!(listed.body["items"].as_array().unwrap().len(), 1);
    // Codice cambiato: né codice né linguaggio.
    let stale = env.call("GET", &format!("{BASE}/{good}"), None).await;
    assert_eq!(stale.body["code_current"], false, "{}", stale.body);
    assert!(stale.body["code"].is_null());
    assert!(stale.body["language"].is_null(), "{}", stale.body);

    // Approva, rifiuta, revoca su uno script nuovo.
    env.script("nuovo", "/usr/bin/true").await;
    let fresh = env
        .pending_ids()
        .await
        .into_iter()
        .find(|id| *id != bad_one)
        .unwrap();
    let approved = env
        .call(
            "POST",
            &format!("{BASE}/{fresh}/approve"),
            Some(json!({"note": "ok"})),
        )
        .await;
    assert_eq!(approved.status, StatusCode::OK, "{}", approved.body);
    assert_eq!(approved.body["status"], "approved");
    assert_eq!(approved.body["note"], "ok");
    assert_eq!(approved.body["decided_by"], env.admin_id.as_str());
    assert_eq!(
        approved.body["program"]["sha256_at_approval"]
            .as_str()
            .unwrap()
            .len(),
        64
    );
    let again = env
        .call("POST", &format!("{BASE}/{fresh}/approve"), Some(json!({})))
        .await;
    assert_eq!(again.status, StatusCode::CONFLICT);
    assert_eq!(again.code(), "not_pending");
    let revoked = env
        .call("POST", &format!("{BASE}/{fresh}/revoke"), Some(json!({})))
        .await;
    assert_eq!(revoked.status, StatusCode::OK, "{}", revoked.body);
    assert_eq!(revoked.body["status"], "revoked");
    let revoked_again = env
        .call("POST", &format!("{BASE}/{fresh}/revoke"), Some(json!({})))
        .await;
    assert_eq!(revoked_again.code(), "not_pending");

    // `refuse` vuole una nota.
    let no_note = env
        .call("POST", &format!("{BASE}/{bad_one}/refuse"), Some(json!({})))
        .await;
    assert_eq!(
        no_note.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{}",
        no_note.body
    );
    assert_eq!(no_note.code(), "validation");
    assert_eq!(no_note.field(), Some("note"));
    let refused = env
        .call(
            "POST",
            &format!("{BASE}/{bad_one}/refuse"),
            Some(json!({"note": "non serve"})),
        )
        .await;
    assert_eq!(refused.status, StatusCode::OK, "{}", refused.body);
    assert_eq!(refused.body["status"], "refused");

    // 422 con un corpo sconosciuto, 400 con JSON rotto, 404 su un id che non c'è.
    for action in ["approve", "refuse", "revoke"] {
        let reply = env
            .call(
                "POST",
                &format!("{BASE}/{bad_one}/{action}"),
                Some(json!({"note": "x", "status": "approved"})),
            )
            .await;
        assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY, "{action}");
        let missing = env
            .call(
                "POST",
                &format!("{BASE}/{}/{action}", ObjectId::new().to_hex()),
                Some(json!({"note": "x"})),
            )
            .await;
        assert_eq!(missing.status, StatusCode::NOT_FOUND, "{action}");
    }
    let broken = send_raw(
        &env.router,
        "POST",
        &format!("{BASE}/{bad_one}/approve"),
        &env.platform,
        &[("x-test-ip", TEST_IP), ("content-type", "application/json")],
        Some("{".to_string()),
    )
    .await;
    assert!(
        broken.status == StatusCode::BAD_REQUEST
            || broken.status == StatusCode::UNPROCESSABLE_ENTITY,
        "{}",
        broken.status
    );

    // Nessun testo di serde, di MongoDB o di regex nei messaggi.
    let text = format!("{}{}{}", no_note.body, bad.body, reply_text(&again));
    for forbidden in ["unknown field", "expected", "mongodb", "BSON"] {
        assert!(!text.contains(forbidden), "{forbidden} in {text}");
    }
}

fn reply_text(reply: &Reply) -> String {
    reply.body.to_string()
}

#[tokio::test]
async fn tenant_token_cannot_reach() {
    let env = env().await;
    let script = env.script("apri", "/usr/bin/echo").await;
    let id = env.pending_ids().await.remove(0);
    let app = env
        .cfx
        .app(
            "tutto",
            &[
                (Module::Scripts, Level::Scrittura),
                (Module::Vault, Level::Scrittura),
            ],
        )
        .await;
    let routes: Vec<_> = all_routes()
        .filter(|route| route.path.starts_with(BASE))
        .collect();
    assert_eq!(routes.len(), 5);
    for auth in [&env.tenant_admin, &app.auth, &Auth::None] {
        for route in &routes {
            let path = route.path.replace("{id}", &id);
            let reply = env
                .call_as(auth, route.method, &path, Some(json!({"note": "x"})))
                .await;
            assert!(
                reply.status == StatusCode::UNAUTHORIZED || reply.status == StatusCode::FORBIDDEN,
                "{} {path}: {}",
                route.method,
                reply.status
            );
        }
    }
    // Il record non si è mosso.
    assert_eq!(env.pending_ids().await, vec![id]);

    // Nessuna rotta del tenant cambia uno stato: un campo `status` è 422,
    // anche dentro una richiesta.
    let reply = env
        .call_as(
            &env.tenant_admin,
            "PATCH",
            &format!("/api/v1/scripts/{script}"),
            Some(json!({"status": "approved"})),
        )
        .await;
    assert_eq!(
        reply.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{}",
        reply.body
    );
    let reply = env
        .call_as(
            &env.tenant_admin,
            "PATCH",
            &format!("/api/v1/scripts/{script}"),
            Some(
                json!({"exec": [{"name": "prog", "path": "/usr/bin/echo", "args": [],
                                   "reason": "x", "status": "approved"}]}),
            ),
        )
        .await;
    assert_eq!(
        reply.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{}",
        reply.body
    );
    let detail = env
        .call_as(
            &env.tenant_admin,
            "GET",
            &format!("/api/v1/scripts/{script}"),
            None,
        )
        .await;
    assert_eq!(detail.body["exec"][0]["status"], "pending");
}
