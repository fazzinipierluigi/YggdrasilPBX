//! Pannello degli attuatori (Fase 5, pezzo 2, Task 8), dal router della UI
//! con MongoDB:
//! - pagine e server function dichiarate con `Actuators` del tenant; senza
//!   `Actuators: Elenco` la voce «Attuatori» non c'è e tutto risponde 403;
//! - creazione, elenco, dettaglio, modifica dei passi (con un errore: le
//!   righe coi percorsi), impostazioni e cancellazione;
//! - registro con numeri e corpi mascherati senza `PersonalData: Lettura`;
//! - le credenziali da scegliere solo con `Vault: Elenco`, mai il valore;
//!   salvare passi che ne usano una solo con `Vault: Scrittura`.

use crate::common;
use crate::common::ui::signed_cookie;

use axum::http::{StatusCode, header};
use mongodb::bson::DateTime;
use mongodb::bson::oid::ObjectId;
use serde_json::{Value, json};
use std::sync::Arc;
use tower::ServiceExt;
use yggdrasil_acl::{GrantEntry, Level, Module, Role, assign_roles};
use yggdrasil_auth::session::{TENANT_SESSIONS_COLLECTION, create_session};
use yggdrasil_db::{TenantDocument, TenantSlug, TenantStatus};
use yggdrasil_heimdall::runs::{
    FlowRef, FlowRun, HttpRecord, RunOutcome, StepRecord, StepResult, VarRecord, start_run,
};
use yggdrasil_server::auth::SESSION_COOKIE_NAME;
use yggdrasil_server::services::FlowSecretReferences;
use yggdrasil_server::ui_auth::{UI_PAGES, UI_SERVER_FNS, UiAccess};
use yggdrasil_server::{AppState, ui};
use yggdrasil_telephony::sound::{SoundOrigin, create_sound};
use yggdrasil_ui::actuators as texts;
use yggdrasil_ui::server::is_manage_message;
use yggdrasil_vault::{VAULT_MIGRATIONS, Vault};

/// Valore di una credenziale: mai in una risposta né in una pagina.
const MARKER: &str = "marcatore-segreto-UNO-ABCD";
/// Dati personali del registro.
const CALLER: &str = "+393331234567";

struct Fixture {
    _mongo: common::TestMongo,
    _data: tempfile::TempDir,
    _config: tempfile::TempDir,
    state: AppState,
    router: axum::Router,
}

async fn fixture() -> Fixture {
    let mongo = common::start().await;
    let ctx = yggdrasil_db::MongoContext::connect(&mongo.uri)
        .await
        .unwrap();
    let data = tempfile::tempdir().unwrap();
    let config = tempfile::tempdir().unwrap();
    let state = AppState {
        vault: Vault::load(data.path()).unwrap(),
        asterisk_config_dir: config.path().to_path_buf(),
        asterisk_data_dir: config.path().to_path_buf(),
        ..AppState::for_tests(ctx)
    }
    .with_secret_references(Arc::new(FlowSecretReferences));
    state
        .mongo
        .control()
        .collection::<TenantDocument>("tenants")
        .insert_one(TenantDocument {
            slug: "acme".to_string(),
            display_name: "Azienda acme".to_string(),
            status: TenantStatus::Active,
            created_at: DateTime::now(),
        })
        .await
        .unwrap();
    let db = db(&state);
    for migrations in [
        &yggdrasil_telephony::TELEPHONY_MIGRATIONS,
        &yggdrasil_acl::SEED_MIGRATIONS,
        &VAULT_MIGRATIONS,
    ] {
        yggdrasil_db::apply_pending(&db, migrations).await.unwrap();
    }
    let router = ui::router(state.clone());
    Fixture {
        _mongo: mongo,
        _data: data,
        _config: config,
        state,
        router,
    }
}

fn db(state: &AppState) -> mongodb::Database {
    state.mongo.tenant(&TenantSlug::parse("acme").unwrap())
}

/// Ruolo personalizzato `slug` di `acme` con queste voci.
async fn role(state: &AppState, slug: &str, grants: &[(Module, Level)]) {
    db(state)
        .collection::<Role>("roles")
        .insert_one(Role {
            slug: slug.to_string(),
            name: format!("Ruolo {slug}"),
            description: None,
            priority: 10,
            is_system: false,
            grants: grants
                .iter()
                .map(|(module, level)| GrantEntry {
                    module: *module,
                    level: *level,
                })
                .collect(),
        })
        .await
        .unwrap();
}

/// Cookie di sessione di un utente di `acme` con questi ruoli.
async fn person(state: &AppState, username: &str, roles: &[&str]) -> String {
    let slug = TenantSlug::parse("acme").unwrap();
    let user = yggdrasil_auth::user::create_user(
        &db(state),
        &format!("Nome {username}"),
        username,
        None,
        "password123",
    )
    .await
    .unwrap();
    if !roles.is_empty() {
        assign_roles(
            &state.mongo,
            &slug,
            &user.user_id,
            roles.iter().map(|role| role.to_string()).collect(),
        )
        .await
        .unwrap();
    }
    let session = create_session(
        &db(state),
        TENANT_SESSIONS_COLLECTION,
        &user.user_id,
        std::time::Duration::from_secs(3600),
    )
    .await
    .unwrap();
    signed_cookie(state, SESSION_COOKIE_NAME, session.token)
}

struct Reply {
    status: StatusCode,
    body: String,
}

impl Reply {
    fn json(&self) -> Value {
        serde_json::from_str(&self.body).unwrap_or_else(|error| panic!("{error}: {}", self.body))
    }

    fn message(&self) -> String {
        self.json()["message"]
            .as_str()
            .unwrap_or_default()
            .to_string()
    }
}

async fn send(router: &axum::Router, request: axum::http::Request<axum::body::Body>) -> Reply {
    let response = router.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 16 * 1024 * 1024)
        .await
        .unwrap();
    Reply {
        status,
        body: String::from_utf8(bytes.to_vec()).unwrap(),
    }
}

async fn page(fx: &Fixture, uri: &str, cookie: &str) -> Reply {
    send(
        &fx.router,
        axum::http::Request::builder()
            .uri(uri)
            .header(header::COOKIE, cookie)
            .header(header::HOST, "pbx.example.it:8443")
            .header(header::ACCEPT, "text/html")
            .body(axum::body::Body::empty())
            .unwrap(),
    )
    .await
}

async fn call(fx: &Fixture, function: &str, body: &str, cookie: &str) -> Reply {
    send(
        &fx.router,
        axum::http::Request::builder()
            .method("POST")
            .uri(format!("/api/{function}"))
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
            .header(header::COOKIE, cookie)
            .header(header::HOST, "pbx.example.it:8443")
            .body(axum::body::Body::from(body.to_string()))
            .unwrap(),
    )
    .await
}

/// Il corpo di una server function: `tenant`, `id` e il `payload` JSON.
fn form(pairs: &[(&str, &str)]) -> String {
    let mut body = "tenant=acme".to_string();
    for (name, value) in pairs {
        body.push('&');
        body.push_str(name);
        body.push('=');
        for byte in value.bytes() {
            if byte.is_ascii_alphanumeric() || b"-_.~".contains(&byte) {
                body.push(char::from(byte));
            } else {
                body.push_str(&format!("%{byte:02X}"));
            }
        }
    }
    body
}

fn level_of(access: UiAccess) -> Option<Level> {
    match access {
        UiAccess::Tenant(required) if required.module == Module::Actuators => Some(required.level),
        _ => None,
    }
}

/// Crea l'attuatore `number` come `cookie` e ne restituisce l'id.
async fn create(fx: &Fixture, cookie: &str, number: &str, name: &str) -> String {
    let reply = call(
        fx,
        "ui_actuator_create",
        &form(&[
            ("number", number),
            ("name", name),
            ("description", "Apre il cancello"),
        ]),
        cookie,
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    reply.json()["id"].as_str().unwrap().to_string()
}

fn update(id: &str, patch: &Value) -> String {
    form(&[("id", id), ("payload", &patch.to_string())])
}

/// Le righe `(percorso, testo letto dall'editor)` di una risposta.
fn rows(reply: &Reply) -> Vec<(String, String)> {
    reply
        .json()
        .as_array()
        .unwrap()
        .iter()
        .map(|row| {
            let path = row["path"].as_str().unwrap();
            (
                path.to_string(),
                texts::issue_label(path, row["message"].as_str().unwrap()),
            )
        })
        .collect()
}

#[test]
fn pages_and_functions_declared() {
    for (path, level) in [
        ("/{tenant}/admin/actuators", Level::Elenco),
        ("/{tenant}/admin/actuators/{id}", Level::Lettura),
    ] {
        let page = UI_PAGES
            .iter()
            .find(|page| page.path == path)
            .unwrap_or_else(|| panic!("{path} non dichiarata"));
        assert_eq!(level_of(page.access), Some(level), "{path}");
    }
    for (path, level) in [
        ("/api/ui_actuators_list", Level::Elenco),
        ("/api/ui_actuator_get", Level::Lettura),
        ("/api/ui_actuator_create", Level::Scrittura),
        ("/api/ui_actuator_update", Level::Scrittura),
        ("/api/ui_actuator_delete", Level::Scrittura),
        ("/api/ui_actuator_runs", Level::Lettura),
        ("/api/ui_actuator_run", Level::Lettura),
    ] {
        let function = UI_SERVER_FNS
            .iter()
            .find(|function| function.path == path)
            .unwrap_or_else(|| panic!("{path} non dichiarata"));
        assert_eq!(level_of(function.access), Some(level), "{path}");
    }
}

#[tokio::test]
async fn ui_actuators_requires_module() {
    let fx = fixture().await;
    let nobody = person(&fx.state, "nessuno", &[]).await;
    role(&fx.state, "lettori", &[(Module::Actuators, Level::Elenco)]).await;
    let reader = person(&fx.state, "lettore", &["lettori"]).await;
    let admin = person(&fx.state, "admin", &["tenant-admin"]).await;
    let id = create(&fx, &admin, "600", "Cancello").await;
    let zero = "0123456789abcdef01234567";

    // Senza `Actuators: Elenco`: la voce non c'è, pagine e funzioni 403.
    let html = page(&fx, "/acme/admin/me/tokens", &nobody).await;
    assert_eq!(html.status, StatusCode::OK, "{}", html.body);
    assert!(
        !html.body.contains("href=\"/acme/admin/actuators\""),
        "{}",
        html.body
    );
    for uri in [
        "/acme/admin/actuators",
        &format!("/acme/admin/actuators/{id}"),
    ] {
        assert_eq!(
            page(&fx, uri, &nobody).await.status,
            StatusCode::FORBIDDEN,
            "{uri}"
        );
    }
    for (function, body) in [
        ("ui_actuators_list", form(&[("after", "")])),
        ("ui_actuator_get", form(&[("id", zero)])),
        (
            "ui_actuator_create",
            form(&[("number", "601"), ("name", "Altro"), ("description", "")]),
        ),
        ("ui_actuator_update", update(zero, &json!({}))),
        ("ui_actuator_delete", form(&[("id", zero)])),
        (
            "ui_actuator_runs",
            form(&[("id", zero), ("after", ""), ("outcome", "")]),
        ),
        ("ui_actuator_run", form(&[("id", zero), ("run_id", zero)])),
    ] {
        let reply = call(&fx, function, &body, &nobody).await;
        assert_eq!(
            reply.status,
            StatusCode::FORBIDDEN,
            "{function}: {}",
            reply.body
        );
    }

    // Con `Elenco`: voce, pagina ed elenco; il dettaglio e le scritture no.
    let html = page(&fx, "/acme/admin/actuators", &reader).await;
    assert_eq!(html.status, StatusCode::OK, "{}", html.body);
    assert!(
        html.body.contains("href=\"/acme/admin/actuators\""),
        "{}",
        html.body
    );
    assert!(html.body.contains(texts::TITLE), "{}", html.body);
    // Chi non scrive non vede «Nuovo attuatore».
    assert!(!html.body.contains(texts::NEW_ACTUATOR), "{}", html.body);
    assert_eq!(
        call(&fx, "ui_actuators_list", &form(&[("after", "")]), &reader)
            .await
            .status,
        StatusCode::OK
    );
    for (function, body) in [
        ("ui_actuator_get", form(&[("id", &id)])),
        (
            "ui_actuator_create",
            form(&[("number", "601"), ("name", "Altro"), ("description", "")]),
        ),
        (
            "ui_actuator_update",
            update(&id, &json!({"enabled": false})),
        ),
        ("ui_actuator_delete", form(&[("id", &id)])),
    ] {
        assert_eq!(
            call(&fx, function, &body, &reader).await.status,
            StatusCode::FORBIDDEN,
            "{function}"
        );
    }

    // Il `tenant-admin` ha `Scrittura` (seed 16) e vede il pulsante.
    let html = page(&fx, "/acme/admin/actuators", &admin).await;
    assert_eq!(html.status, StatusCode::OK, "{}", html.body);
    assert!(html.body.contains(texts::NEW_ACTUATOR), "{}", html.body);
    assert!(html.body.contains("Cancello"), "{}", html.body);
}

#[tokio::test]
async fn ui_actuators_crud_and_rows() {
    let fx = fixture().await;
    let admin = person(&fx.state, "admin", &["tenant-admin"]).await;
    create_sound(
        &db(&fx.state),
        "cancello_ok",
        None,
        SoundOrigin::Uploaded,
        0,
        None,
    )
    .await
    .unwrap();
    let id = create(&fx, &admin, "600", "Cancello").await;

    // Elenco: un solo passo (il riaggancio), nessun esito ancora.
    let list = call(&fx, "ui_actuators_list", &form(&[("after", "")]), &admin).await;
    assert_eq!(list.status, StatusCode::OK, "{}", list.body);
    assert_eq!(list.json()["can_write"], json!(true));
    let item = &list.json()["items"][0];
    assert_eq!(item["number"], json!("600"));
    assert_eq!(item["steps_count"], json!(1));
    assert_eq!(item["last_outcome"], Value::Null);

    // Dettaglio dall'id e dal numero (il collegamento dei selettori).
    for key in [id.as_str(), "600"] {
        let got = call(&fx, "ui_actuator_get", &form(&[("id", key)]), &admin).await;
        assert_eq!(got.status, StatusCode::OK, "{key}: {}", got.body);
        assert_eq!(got.json()["detail"]["id"], json!(id));
        assert_eq!(got.json()["detail"]["steps"], json!([{"type": "hangup"}]));
        assert_eq!(got.json()["can_write"], json!(true));
        // Gli audio e le classi per i campi dell'editor.
        assert_eq!(
            got.json()["choices"]["sounds"][0]["number"],
            json!("cancello_ok")
        );
    }

    // Un nome o un numero doppi: i messaggi nostri sul campo.
    let duplicate = call(
        &fx,
        "ui_actuator_create",
        &form(&[("number", "601"), ("name", "CANCELLO"), ("description", "")]),
        &admin,
    )
    .await;
    assert_eq!(duplicate.status, StatusCode::CONFLICT, "{}", duplicate.body);
    assert_eq!(duplicate.message(), texts::DUPLICATE_NAME);
    assert_eq!(duplicate.json()["field"], json!("name"));
    assert!(is_manage_message(&duplicate.message()));

    // Passi con un errore dentro un ramo: le righe, ognuna al suo percorso.
    let bad = json!({"steps": [
        {"type": "hangup"},
        {"type": "if", "match": "all",
         "conditions": [{"var": "caller.number", "op": "eq", "value": "1"}],
         "then": [{"type": "play", "sound": "manca_davvero"}]}
    ]});
    let reply = call(&fx, "ui_actuator_update", &update(&id, &bad), &admin).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let found = rows(&reply);
    assert!(!found.is_empty(), "{}", reply.body);
    assert!(
        found
            .iter()
            .any(|(path, text)| path.starts_with("steps.1.then.0")
                && text.starts_with("Passo 2 → Allora → passo 1")),
        "{found:?}"
    );
    // Nulla è stato salvato.
    let got = call(&fx, "ui_actuator_get", &form(&[("id", &id)]), &admin).await;
    assert_eq!(got.json()["detail"]["steps"], json!([{"type": "hangup"}]));

    // Passi validi: nessuna riga, salvati.
    let good = json!({"steps": [
        {"type": "play", "sound": "cancello_ok"},
        {"type": "if", "match": "all",
         "conditions": [{"var": "caller.number", "op": "eq", "value": "1"}],
         "then": [{"type": "wait", "seconds": 2}],
         "else": [{"type": "hangup"}]}
    ]});
    let reply = call(&fx, "ui_actuator_update", &update(&id, &good), &admin).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.json(), json!([]));
    let got = call(&fx, "ui_actuator_get", &form(&[("id", &id)]), &admin).await;
    assert_eq!(got.json()["detail"]["steps"].as_array().unwrap().len(), 2);

    // Un corpo che non si legge: errore del campo, mai il testo di serde.
    let reply = call(
        &fx,
        "ui_actuator_update",
        &form(&[
            ("id", &id),
            ("payload", "{\"steps\": [{\"type\": \"script\"}]}"),
        ]),
        &admin,
    )
    .await;
    assert_eq!(
        reply.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{}",
        reply.body
    );
    assert_eq!(reply.message(), texts::INVALID_PAYLOAD);
    assert!(is_manage_message(&reply.message()));

    // Impostazioni.
    let reply = call(
        &fx,
        "ui_actuator_update",
        &update(
            &id,
            &json!({"name": "Cancello nord", "enabled": false, "limits": {"total_s": 30},
                    "error_sound": "cancello_ok"}),
        ),
        &admin,
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let got = call(&fx, "ui_actuator_get", &form(&[("id", &id)]), &admin).await;
    let detail = &got.json()["detail"];
    assert_eq!(detail["name"], json!("Cancello nord"));
    assert_eq!(detail["enabled"], json!(false));
    assert_eq!(detail["limits"]["total_s"], json!(30));
    let reply = call(
        &fx,
        "ui_actuator_update",
        &update(&id, &json!({"limits": {"total_s": 1}})),
        &admin,
    )
    .await;
    assert_eq!(
        reply.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{}",
        reply.body
    );
    assert_eq!(reply.message(), texts::INVALID_TOTAL);
    assert_eq!(reply.json()["field"], json!("limits"));

    // Le pagine: elenco e dettaglio (dall'id e dal numero) con l'editor.
    let html = page(&fx, &format!("/acme/admin/actuators/{id}"), &admin).await;
    assert_eq!(html.status, StatusCode::OK, "{}", html.body);
    for needle in [
        "StepsEditor",
        "StepList",
        "Cancello nord",
        texts::STEPS_TITLE,
    ] {
        assert!(html.body.contains(needle), "{needle}: {}", html.body);
    }
    assert!(!html.body.contains("type=\"checkbox\""), "{}", html.body);
    assert!(!html.body.contains("type=\"radio\""), "{}", html.body);
    let by_number = page(&fx, "/acme/admin/actuators/600", &admin).await;
    assert_eq!(by_number.status, StatusCode::OK, "{}", by_number.body);
    assert!(by_number.body.contains("StepsEditor"), "{}", by_number.body);

    // Il selettore condiviso offre gli attuatori.
    let options = call(&fx, "ivr_options", "tenant=acme", &admin).await;
    assert_eq!(options.status, StatusCode::OK, "{}", options.body);
    assert_eq!(options.json()["actuators"][0]["number"], json!("600"));

    // Cancellazione.
    let reply = call(&fx, "ui_actuator_delete", &form(&[("id", &id)]), &admin).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let gone = call(&fx, "ui_actuator_get", &form(&[("id", &id)]), &admin).await;
    assert_eq!(gone.status, StatusCode::NOT_FOUND, "{}", gone.body);
    assert_eq!(gone.message(), texts::NOT_FOUND);
}

fn run_doc(id: &str, started: i64) -> FlowRun {
    FlowRun {
        id: ObjectId::new(),
        flow: FlowRef {
            kind: "actuator".to_string(),
            id: ObjectId::parse_str(id).unwrap(),
            number: "600".to_string(),
            name: "Cancello".to_string(),
        },
        call_id: "1700000000.1".to_string(),
        caller_number: CALLER.to_string(),
        dialed: "600".to_string(),
        started_at: DateTime::from_millis(started),
        ended_at: Some(DateTime::from_millis(started + 500)),
        duration_ms: Some(500),
        outcome: RunOutcome::Completed,
        destination: None,
        error: None,
        steps: vec![StepRecord {
            path: "0".to_string(),
            kind: "http".to_string(),
            started_ms: 0,
            duration_ms: 100,
            result: StepResult::Ok,
            error: None,
            http: Some(HttpRecord {
                method: "POST".to_string(),
                url: "https://example.com/x".to_string(),
                status: Some(200),
                bytes: Some(12),
                request_body: Some("corpo-della-richiesta".to_string()),
                response_body: Some("corpo-della-risposta".to_string()),
            }),
            branch: None,
            condition_results: Vec::new(),
            vars: vec![VarRecord {
                name: "caller.number".to_string(),
                value: CALLER.to_string(),
            }],
            script: None,
        }],
        fallback: false,
    }
}

#[tokio::test]
async fn ui_runs_masked_without_personal_data() {
    let fx = fixture().await;
    let admin = person(&fx.state, "admin", &["tenant-admin"]).await;
    role(&fx.state, "tecnici", &[(Module::Actuators, Level::Lettura)]).await;
    let technician = person(&fx.state, "tecnico", &["tecnici"]).await;
    role(
        &fx.state,
        "auditor",
        &[
            (Module::Actuators, Level::Lettura),
            (Module::PersonalData, Level::Lettura),
        ],
    )
    .await;
    let auditor = person(&fx.state, "auditor", &["auditor"]).await;
    let id = create(&fx, &admin, "600", "Cancello").await;
    let run = run_doc(&id, 1_700_000_000_000);
    start_run(&db(&fx.state), &run).await.unwrap();
    let run_id = run.id.to_hex();

    // Senza `PersonalData: Lettura`: numeri mascherati, corpi e valori tolti.
    let runs = call(
        &fx,
        "ui_actuator_runs",
        &form(&[("id", &id), ("after", ""), ("outcome", "")]),
        &technician,
    )
    .await;
    assert_eq!(runs.status, StatusCode::OK, "{}", runs.body);
    assert_eq!(runs.json()["personal_data"], json!(false));
    let caller = runs.json()["items"][0]["caller_number"]
        .as_str()
        .unwrap()
        .to_string();
    assert_ne!(caller, CALLER);
    assert!(!caller.contains("1234567"), "{caller}");
    assert_eq!(runs.json()["items"][0]["dialed"], json!("600"));
    assert_eq!(runs.json()["items"][0]["outcome"], json!("completed"));
    let detail = call(
        &fx,
        "ui_actuator_run",
        &form(&[("id", &id), ("run_id", &run_id)]),
        &technician,
    )
    .await;
    assert_eq!(detail.status, StatusCode::OK, "{}", detail.body);
    for hidden in [CALLER, "corpo-della-richiesta", "corpo-della-risposta"] {
        assert!(!detail.body.contains(hidden), "{hidden}: {}", detail.body);
    }
    let step = &detail.json()["run"]["steps"][0];
    assert_eq!(step["http"]["status"], json!(200));
    assert_eq!(step["http"]["request_body"], Value::Null);
    assert_eq!(step["vars"][0]["value"], Value::Null);
    // La pagina del registro dice che i dati sono nascosti.
    let html = page(
        &fx,
        &format!("/acme/admin/actuators/{id}?scheda=esecuzioni&esecuzione={run_id}"),
        &technician,
    )
    .await;
    assert_eq!(html.status, StatusCode::OK, "{}", html.body);
    assert!(html.body.contains("RunsMasked"), "{}", html.body);
    assert!(html.body.contains("RunDetail"), "{}", html.body);
    for hidden in [CALLER, "corpo-della-richiesta"] {
        assert!(!html.body.contains(hidden), "{hidden}: {}", html.body);
    }

    // Con `PersonalData: Lettura`: tutto.
    let detail = call(
        &fx,
        "ui_actuator_run",
        &form(&[("id", &id), ("run_id", &run_id)]),
        &auditor,
    )
    .await;
    assert_eq!(detail.json()["personal_data"], json!(true));
    assert_eq!(detail.json()["run"]["caller_number"], json!(CALLER));
    let step = &detail.json()["run"]["steps"][0];
    assert_eq!(step["http"]["request_body"], json!("corpo-della-richiesta"));
    assert_eq!(step["vars"][0]["value"], json!(CALLER));

    // Filtro per esito: un codice sconosciuto è un errore del campo.
    let reply = call(
        &fx,
        "ui_actuator_runs",
        &form(&[("id", &id), ("after", ""), ("outcome", "failed")]),
        &auditor,
    )
    .await;
    assert_eq!(reply.json()["items"], json!([]));
    let reply = call(
        &fx,
        "ui_actuator_runs",
        &form(&[("id", &id), ("after", ""), ("outcome", "inventato")]),
        &auditor,
    )
    .await;
    assert_eq!(
        reply.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{}",
        reply.body
    );
    // L'elenco riporta l'esito dell'ultima esecuzione.
    let list = call(&fx, "ui_actuators_list", &form(&[("after", "")]), &auditor).await;
    assert_eq!(list.json()["items"][0]["last_outcome"], json!("completed"));
}

#[tokio::test]
async fn ui_credentials_select_needs_vault_list() {
    let fx = fixture().await;
    let admin = person(&fx.state, "admin", &["tenant-admin"]).await;
    role(
        &fx.state,
        "senza-credenziali",
        &[(Module::Actuators, Level::Scrittura)],
    )
    .await;
    let writer = person(&fx.state, "scrittore", &["senza-credenziali"]).await;
    let created = call(
        &fx,
        "ui_vault_create",
        &form(&[
            ("name", "crm"),
            ("description", ""),
            ("kind", "token"),
            ("username", ""),
            ("value", MARKER),
        ]),
        &admin,
    )
    .await;
    assert_eq!(created.status, StatusCode::OK, "{}", created.body);
    let secret_id = created.json()["id"].as_str().unwrap().to_string();
    let id = create(&fx, &writer, "600", "Cancello").await;

    // Con `Vault: Scrittura` (l'amministratore): nome e tipo delle
    // credenziali, mai il valore, e i passi con una credenziale si salvano.
    let got = call(&fx, "ui_actuator_get", &form(&[("id", &id)]), &admin).await;
    assert_eq!(got.status, StatusCode::OK, "{}", got.body);
    assert_eq!(got.json()["can_use_secrets"], json!(true));
    assert_eq!(
        got.json()["secrets"],
        json!([{"id": secret_id, "name": "crm", "kind": "token"}])
    );
    assert!(!got.body.contains(MARKER), "{}", got.body);

    // Senza: nessun elenco, e i passi con una credenziale sono rifiutati.
    let got = call(&fx, "ui_actuator_get", &form(&[("id", &id)]), &writer).await;
    assert_eq!(got.status, StatusCode::OK, "{}", got.body);
    assert_eq!(got.json()["can_use_secrets"], json!(false));
    assert_eq!(got.json()["secrets"], Value::Null);
    let with_auth = json!({"steps": [{"type": "http", "method": "GET",
        "url": "https://example.com/x",
        "auth": {"secret_id": secret_id, "mode": "bearer"}}]});
    let reply = call(&fx, "ui_actuator_update", &update(&id, &with_auth), &writer).await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN, "{}", reply.body);
    assert_eq!(reply.message(), texts::VAULT_WRITE_REQUIRED);
    assert!(is_manage_message(&reply.message()));
    // Un passo senza credenziale lo salva comunque.
    let reply = call(
        &fx,
        "ui_actuator_update",
        &update(&id, &json!({"steps": [{"type": "wait", "seconds": 1}]})),
        &writer,
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);

    // Con `Vault: Elenco` ma senza `Vault: Scrittura`: le credenziali si
    // vedono nel selettore, ma i passi che ne usano una non si salvano
    // (Ruling P6: chi punta una credenziale verso un host suo la legge).
    role(
        &fx.state,
        "elenco-credenziali",
        &[
            (Module::Actuators, Level::Scrittura),
            (Module::Vault, Level::Elenco),
        ],
    )
    .await;
    let lister = person(&fx.state, "elencatore", &["elenco-credenziali"]).await;
    let got = call(&fx, "ui_actuator_get", &form(&[("id", &id)]), &lister).await;
    assert_eq!(got.status, StatusCode::OK, "{}", got.body);
    assert_eq!(got.json()["can_use_secrets"], json!(false));
    assert_eq!(
        got.json()["secrets"],
        json!([{"id": secret_id, "name": "crm", "kind": "token"}])
    );
    let reply = call(&fx, "ui_actuator_update", &update(&id, &with_auth), &lister).await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN, "{}", reply.body);
    assert_eq!(reply.message(), texts::VAULT_WRITE_REQUIRED);
    // La pagina lo dice prima del salvataggio.
    let html = page(&fx, &format!("/acme/admin/actuators/{id}"), &lister).await;
    assert_eq!(html.status, StatusCode::OK, "{}", html.body);
    assert!(html.body.contains("NoSecretsList"), "{}", html.body);

    // Con `Vault: Scrittura` salva, e la pagina non porta il valore.
    let reply = call(&fx, "ui_actuator_update", &update(&id, &with_auth), &admin).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.json(), json!([]));
    let html = page(&fx, &format!("/acme/admin/actuators/{id}"), &admin).await;
    assert_eq!(html.status, StatusCode::OK, "{}", html.body);
    assert!(!html.body.contains(MARKER), "{}", html.body);
    assert!(!html.body.contains("NoSecretsList"), "{}", html.body);

    // Il segreto in uso non si cancella: l'elenco strutturato di chi lo usa,
    // anche con uno spazio nel nome («600 Cancello»).
    let reply = call(&fx, "ui_vault_delete", &form(&[("id", &secret_id)]), &admin).await;
    assert_eq!(reply.status, StatusCode::CONFLICT, "{}", reply.body);
    assert_eq!(reply.json()["users"], json!(["Attuatore 600 Cancello"]));
}

#[tokio::test]
async fn ui_edit_without_vault_list_keeps_the_secret() {
    let fx = fixture().await;
    let admin = person(&fx.state, "admin", &["tenant-admin"]).await;
    role(
        &fx.state,
        "senza-credenziali",
        &[(Module::Actuators, Level::Scrittura)],
    )
    .await;
    let writer = person(&fx.state, "scrittore", &["senza-credenziali"]).await;
    let created = call(
        &fx,
        "ui_vault_create",
        &form(&[
            ("name", "crm"),
            ("description", ""),
            ("kind", "token"),
            ("username", ""),
            ("value", MARKER),
        ]),
        &admin,
    )
    .await;
    let secret_id = created.json()["id"].as_str().unwrap().to_string();
    let id = create(&fx, &admin, "600", "Cancello").await;
    let steps = json!([{"type": "http", "method": "GET", "url": "https://example.com/x",
        "auth": {"secret_id": secret_id, "mode": "bearer"}}]);
    let reply = call(
        &fx,
        "ui_actuator_update",
        &update(&id, &json!({ "steps": steps })),
        &admin,
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);

    // Impostazioni (senza `steps` nel corpo): salvate, la credenziale resta.
    let reply = call(
        &fx,
        "ui_actuator_update",
        &update(&id, &json!({"name": "Cancello nord", "enabled": false})),
        &writer,
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let got = call(&fx, "ui_actuator_get", &form(&[("id", &id)]), &writer).await;
    assert_eq!(got.status, StatusCode::OK, "{}", got.body);
    let detail = &got.json()["detail"];
    assert_eq!(detail["name"], json!("Cancello nord"));
    assert_eq!(detail["steps"][0]["auth"], steps[0]["auth"]);
    assert_eq!(got.json()["secrets"], Value::Null);

    // Rimandare i passi con la credenziale di prima senza `Vault: Scrittura` è
    // un 403 (Ruling P6) col messaggio chiaro; nulla cambia.
    let reply = call(
        &fx,
        "ui_actuator_update",
        &update(&id, &json!({ "steps": steps })),
        &writer,
    )
    .await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN, "{}", reply.body);
    assert_eq!(reply.message(), texts::VAULT_WRITE_REQUIRED);
    let got = call(&fx, "ui_actuator_get", &form(&[("id", &id)]), &admin).await;
    assert_eq!(got.json()["detail"]["steps"][0]["auth"], steps[0]["auth"]);
}
