//! Pannello degli instradamenti dinamici (Fase 5, pezzo 3, Task 6), dal
//! router della UI con MongoDB:
//! - pagine e server function dichiarate con `DynamicRoutes` del tenant;
//!   senza `DynamicRoutes: Elenco` la voce «Instradamenti dinamici» non c'è e
//!   tutto risponde 403;
//! - creazione, elenco, dettaglio (dall'id e dal nome), passi con le righe
//!   d'errore, rami aperti, impostazioni e cancellazione; l'editor mostra
//!   l'avviso del §17.1, i rami aperti e il segno «Scrive?»;
//! - registro con numeri, URL e corpi nascosti senza `PersonalData:
//!   Lettura`, colonna del ripiego e destinazione finale;
//! - il portafoglio dice «Instradamento dinamico {nome}» fra chi usa una
//!   credenziale.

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
use yggdrasil_ui::dynamic_routes as texts;
use yggdrasil_ui::server::is_manage_message;
use yggdrasil_vault::{VAULT_MIGRATIONS, Vault};
use yggdrasil_wire::destination::{Destination, DestinationKind};

/// Valore di una credenziale: mai in una risposta né in una pagina.
const MARKER: &str = "marcatore-segreto-UNO-ABCD";
/// Dati personali del registro.
const CALLER: &str = "+393331234567";
/// URL con la query del registro: nascosto senza `PersonalData: Lettura`.
const RUN_URL: &str = "https://crm.example.com/clienti?numero=3331234567";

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

/// Il corpo di una server function: `tenant` e le coppie, codificate.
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
        UiAccess::Tenant(required) if required.module == Module::DynamicRoutes => {
            Some(required.level)
        }
        _ => None,
    }
}

/// Il corpo di `ui_dynamic_route_create`.
fn create_body(name: &str, steps: &Value) -> String {
    let payload = json!({
        "name": name,
        "description": "Morosi al recupero crediti",
        "fallback": {"kind": "hangup", "number": ""},
        "steps": steps,
    });
    form(&[("payload", &payload.to_string())])
}

/// Crea l'instradamento `name` (un solo passo, il riaggancio) e ne
/// restituisce l'id.
async fn create(fx: &Fixture, cookie: &str, name: &str) -> String {
    let reply = call(
        fx,
        "ui_dynamic_route_create",
        &create_body(name, &json!([{"type": "hangup"}])),
        cookie,
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    reply.json()["id"].as_str().unwrap().to_string()
}

fn update(id: &str, patch: &Value) -> String {
    form(&[("id", id), ("payload", &patch.to_string())])
}

#[test]
fn pages_and_functions_declared() {
    for (path, level) in [
        ("/{tenant}/admin/dynamic-routes", Level::Elenco),
        ("/{tenant}/admin/dynamic-routes/{id}", Level::Lettura),
    ] {
        let page = UI_PAGES
            .iter()
            .find(|page| page.path == path)
            .unwrap_or_else(|| panic!("{path} non dichiarata"));
        assert_eq!(level_of(page.access), Some(level), "{path}");
    }
    for (path, level) in [
        ("/api/ui_dynamic_routes_list", Level::Elenco),
        ("/api/ui_dynamic_route_get", Level::Lettura),
        ("/api/ui_dynamic_route_create", Level::Scrittura),
        ("/api/ui_dynamic_route_update", Level::Scrittura),
        ("/api/ui_dynamic_route_delete", Level::Scrittura),
        ("/api/ui_dynamic_route_runs", Level::Lettura),
        ("/api/ui_dynamic_route_run", Level::Lettura),
    ] {
        let function = UI_SERVER_FNS
            .iter()
            .find(|function| function.path == path)
            .unwrap_or_else(|| panic!("{path} non dichiarata"));
        assert_eq!(level_of(function.access), Some(level), "{path}");
    }
}

#[tokio::test]
async fn ui_dynamic_routes_requires_module() {
    let fx = fixture().await;
    let nobody = person(&fx.state, "nessuno", &[]).await;
    role(
        &fx.state,
        "lettori",
        &[(Module::DynamicRoutes, Level::Elenco)],
    )
    .await;
    let reader = person(&fx.state, "lettore", &["lettori"]).await;
    let admin = person(&fx.state, "admin", &["tenant-admin"]).await;
    let id = create(&fx, &admin, "f5c_moroso").await;
    let zero = "0123456789abcdef01234567";

    // Senza `DynamicRoutes: Elenco`: la voce non c'è, pagine e funzioni 403.
    let html = page(&fx, "/acme/admin/me/tokens", &nobody).await;
    assert_eq!(html.status, StatusCode::OK, "{}", html.body);
    assert!(
        !html.body.contains("href=\"/acme/admin/dynamic-routes\""),
        "{}",
        html.body
    );
    for uri in [
        "/acme/admin/dynamic-routes",
        &format!("/acme/admin/dynamic-routes/{id}"),
    ] {
        assert_eq!(
            page(&fx, uri, &nobody).await.status,
            StatusCode::FORBIDDEN,
            "{uri}"
        );
    }
    for (function, body) in [
        ("ui_dynamic_routes_list", form(&[("after", "")])),
        ("ui_dynamic_route_get", form(&[("id", zero)])),
        (
            "ui_dynamic_route_create",
            create_body("altro", &json!([{"type": "hangup"}])),
        ),
        ("ui_dynamic_route_update", update(zero, &json!({}))),
        ("ui_dynamic_route_delete", form(&[("id", zero)])),
        (
            "ui_dynamic_route_runs",
            form(&[("id", zero), ("after", ""), ("outcome", "")]),
        ),
        (
            "ui_dynamic_route_run",
            form(&[("id", zero), ("run_id", zero)]),
        ),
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
    let html = page(&fx, "/acme/admin/dynamic-routes", &reader).await;
    assert_eq!(html.status, StatusCode::OK, "{}", html.body);
    assert!(
        html.body.contains("href=\"/acme/admin/dynamic-routes\""),
        "{}",
        html.body
    );
    assert!(html.body.contains(texts::TITLE), "{}", html.body);
    assert!(html.body.contains("f5c_moroso"), "{}", html.body);
    // Chi non scrive non vede «Nuovo instradamento».
    assert!(!html.body.contains(texts::NEW_ROUTE), "{}", html.body);
    let list = call(
        &fx,
        "ui_dynamic_routes_list",
        &form(&[("after", "")]),
        &reader,
    )
    .await;
    assert_eq!(list.status, StatusCode::OK, "{}", list.body);
    assert_eq!(list.json()["can_write"], json!(false));
    assert_eq!(list.json()["choices"], Value::Null);
    for (function, body) in [
        ("ui_dynamic_route_get", form(&[("id", &id)])),
        (
            "ui_dynamic_route_create",
            create_body("altro", &json!([{"type": "hangup"}])),
        ),
        (
            "ui_dynamic_route_update",
            update(&id, &json!({"enabled": false})),
        ),
        ("ui_dynamic_route_delete", form(&[("id", &id)])),
    ] {
        assert_eq!(
            call(&fx, function, &body, &reader).await.status,
            StatusCode::FORBIDDEN,
            "{function}"
        );
    }

    // Il `tenant-admin` ha `Scrittura` (seed 17) e vede il pulsante.
    let html = page(&fx, "/acme/admin/dynamic-routes", &admin).await;
    assert_eq!(html.status, StatusCode::OK, "{}", html.body);
    assert!(html.body.contains(texts::NEW_ROUTE), "{}", html.body);
}

#[tokio::test]
async fn ui_dynamic_routes_crud_rows_and_open_ends() {
    let fx = fixture().await;
    let admin = person(&fx.state, "admin", &["tenant-admin"]).await;
    let id = create(&fx, &admin, "f5c_moroso").await;

    // Elenco: un solo passo, il ripiego, nessun esito ancora; chi scrive
    // riceve le scelte del selettore per «Nuovo instradamento».
    let list = call(
        &fx,
        "ui_dynamic_routes_list",
        &form(&[("after", "")]),
        &admin,
    )
    .await;
    assert_eq!(list.status, StatusCode::OK, "{}", list.body);
    assert_eq!(list.json()["can_write"], json!(true));
    assert!(list.json()["choices"].is_object(), "{}", list.body);
    let item = &list.json()["items"][0];
    assert_eq!(item["name"], json!("f5c_moroso"));
    assert_eq!(item["steps_count"], json!(1));
    assert_eq!(item["fallback"], json!({"kind": "hangup", "number": ""}));
    assert_eq!(item["last_outcome"], Value::Null);

    // Dettaglio dall'id e dal nome (il collegamento dei selettori).
    for key in [id.as_str(), "f5c_moroso"] {
        let got = call(&fx, "ui_dynamic_route_get", &form(&[("id", key)]), &admin).await;
        assert_eq!(got.status, StatusCode::OK, "{key}: {}", got.body);
        assert_eq!(got.json()["detail"]["id"], json!(id));
        assert_eq!(got.json()["detail"]["steps"], json!([{"type": "hangup"}]));
        assert_eq!(got.json()["detail"]["open_ends"], json!([]));
        assert_eq!(got.json()["can_write"], json!(true));
    }

    // Un nome doppio o non valido: i messaggi nostri sul campo.
    let duplicate = call(
        &fx,
        "ui_dynamic_route_create",
        &create_body("f5c_moroso", &json!([{"type": "hangup"}])),
        &admin,
    )
    .await;
    assert_eq!(duplicate.status, StatusCode::CONFLICT, "{}", duplicate.body);
    assert_eq!(duplicate.message(), texts::DUPLICATE_NAME);
    assert_eq!(duplicate.json()["field"], json!("name"));
    assert!(is_manage_message(&duplicate.message()));
    let invalid = call(
        &fx,
        "ui_dynamic_route_create",
        &create_body("new", &json!([{"type": "hangup"}])),
        &admin,
    )
    .await;
    assert_eq!(
        invalid.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{}",
        invalid.body
    );
    assert_eq!(invalid.message(), texts::INVALID_NAME);
    assert_eq!(invalid.json()["field"], json!("name"));

    // Passi con un errore dentro un ramo: le righe, ognuna al suo percorso.
    let bad = json!({"steps": [
        {"type": "if", "match": "all",
         "conditions": [{"var": "caller.number", "op": "eq", "value": "1"}],
         "then": [{"type": "play", "sound": "manca_davvero"}],
         "else": [{"type": "hangup"}]}
    ]});
    let reply = call(&fx, "ui_dynamic_route_update", &update(&id, &bad), &admin).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let rows = reply.json();
    assert!(
        rows.as_array().unwrap().iter().any(|row| {
            let path = row["path"].as_str().unwrap();
            path.starts_with("steps.0.then.0")
                && yggdrasil_ui::actuators::issue_label(path, row["message"].as_str().unwrap())
                    .starts_with("Passo 1 → Allora → passo 1")
        }),
        "{rows}"
    );
    let got = call(&fx, "ui_dynamic_route_get", &form(&[("id", &id)]), &admin).await;
    assert_eq!(got.json()["detail"]["steps"], json!([{"type": "hangup"}]));

    // Rami aperti: si salvano (Ruling 4) e il dettaglio li elenca; un
    // `POST` è segnato «Scrive?».
    let open = json!({"steps": [
        {"type": "http", "method": "POST", "url": "https://crm.example.com/cerca",
         "on_error": []},
        {"type": "if", "match": "all",
         "conditions": [{"var": "caller.number", "op": "eq", "value": "1"}],
         "then": [{"type": "goto", "destination": {"kind": "hangup", "number": ""}}],
         "else": []}
    ]});
    let reply = call(&fx, "ui_dynamic_route_update", &update(&id, &open), &admin).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.json(), json!([]));
    let got = call(&fx, "ui_dynamic_route_get", &form(&[("id", &id)]), &admin).await;
    assert_eq!(got.json()["detail"]["open_ends"], json!(["1.else"]));
    let html = page(&fx, &format!("/acme/admin/dynamic-routes/{id}"), &admin).await;
    assert_eq!(html.status, StatusCode::OK, "{}", html.body);
    for needle in [
        "StepsEditor",
        "RouteNotice",
        texts::NOTICE_TITLE,
        texts::NOTICE_TEXT,
        "OpenEnds",
        &texts::open_end_label("1.else"),
        "data-open-end=\"true\"",
        texts::WRITES_BADGE,
        "f5c_moroso",
    ] {
        assert!(html.body.contains(needle), "{needle}: {}", html.body);
    }
    assert_eq!(
        texts::open_end_label("1.else"),
        "Passo 2 → Altrimenti: finisce senza destinazione, la chiamata va al ripiego"
    );
    assert!(!html.body.contains("type=\"checkbox\""), "{}", html.body);
    assert!(!html.body.contains("type=\"radio\""), "{}", html.body);
    let by_name = page(&fx, "/acme/admin/dynamic-routes/f5c_moroso", &admin).await;
    assert_eq!(by_name.status, StatusCode::OK, "{}", by_name.body);
    assert!(by_name.body.contains("StepsEditor"), "{}", by_name.body);

    // Impostazioni: il nome non si cambia, il tempo complessivo sì.
    let reply = call(
        &fx,
        "ui_dynamic_route_update",
        &update(
            &id,
            &json!({"description": "Altro testo", "enabled": false, "limits": {"total_s": 30}}),
        ),
        &admin,
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let got = call(&fx, "ui_dynamic_route_get", &form(&[("id", &id)]), &admin).await;
    let detail = &got.json()["detail"];
    assert_eq!(detail["description"], json!("Altro testo"));
    assert_eq!(detail["enabled"], json!(false));
    assert_eq!(detail["limits"]["total_s"], json!(30));
    let reply = call(
        &fx,
        "ui_dynamic_route_update",
        &update(&id, &json!({"name": "altro"})),
        &admin,
    )
    .await;
    assert_eq!(
        reply.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{}",
        reply.body
    );
    assert_eq!(
        reply.message(),
        yggdrasil_ui::actuators::INVALID_PAYLOAD,
        "{}",
        reply.body
    );

    // Il selettore condiviso offre gli instradamenti; un ripiego verso sé
    // stesso chiude un giro.
    let options = call(&fx, "ivr_options", "tenant=acme", &admin).await;
    assert_eq!(options.status, StatusCode::OK, "{}", options.body);
    assert_eq!(
        options.json()["dynamic_routes"][0]["number"],
        json!("f5c_moroso")
    );
    let reply = call(
        &fx,
        "ui_dynamic_route_update",
        &update(
            &id,
            &json!({"fallback": {"kind": "dynamic_route", "number": "f5c_moroso"}}),
        ),
        &admin,
    )
    .await;
    assert_eq!(reply.status, StatusCode::CONFLICT, "{}", reply.body);
    assert!(is_manage_message(&reply.message()), "{}", reply.body);

    // Un instradamento citato da un altro non si cancella: chi lo cita.
    let other = call(
        &fx,
        "ui_dynamic_route_create",
        &form(&[(
            "payload",
            &json!({
                "name": "f5c_capo",
                "fallback": {"kind": "dynamic_route", "number": "f5c_moroso"},
                "steps": [{"type": "hangup"}],
            })
            .to_string(),
        )]),
        &admin,
    )
    .await;
    assert_eq!(other.status, StatusCode::OK, "{}", other.body);
    let other_id = other.json()["id"].as_str().unwrap().to_string();
    let reply = call(
        &fx,
        "ui_dynamic_route_delete",
        &form(&[("id", &id)]),
        &admin,
    )
    .await;
    assert_eq!(reply.status, StatusCode::CONFLICT, "{}", reply.body);
    assert_eq!(reply.message(), texts::IN_USE);
    assert!(is_manage_message(&reply.message()));
    assert_eq!(
        reply.json()["users"],
        json!(["Instradamento dinamico f5c_capo"])
    );

    // Cancellazione.
    for target in [&other_id, &id] {
        let reply = call(
            &fx,
            "ui_dynamic_route_delete",
            &form(&[("id", target)]),
            &admin,
        )
        .await;
        assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    }
    let gone = call(&fx, "ui_dynamic_route_get", &form(&[("id", &id)]), &admin).await;
    assert_eq!(gone.status, StatusCode::NOT_FOUND, "{}", gone.body);
    assert_eq!(gone.message(), texts::NOT_FOUND);
}

fn run_doc(id: &str, started: i64) -> FlowRun {
    FlowRun {
        id: ObjectId::new(),
        flow: FlowRef {
            kind: "dynamic_route".to_string(),
            id: ObjectId::parse_str(id).unwrap(),
            number: String::new(),
            name: "f5c_moroso".to_string(),
        },
        call_id: "1700000000.1".to_string(),
        caller_number: CALLER.to_string(),
        dialed: "0612000700".to_string(),
        started_at: DateTime::from_millis(started),
        ended_at: Some(DateTime::from_millis(started + 500)),
        duration_ms: Some(500),
        outcome: RunOutcome::Completed,
        destination: Some(Destination::new(DestinationKind::Queue, "600")),
        error: None,
        steps: vec![StepRecord {
            path: "0".to_string(),
            kind: "http".to_string(),
            started_ms: 0,
            duration_ms: 100,
            result: StepResult::Ok,
            error: None,
            http: Some(HttpRecord {
                method: "GET".to_string(),
                url: RUN_URL.to_string(),
                status: Some(200),
                bytes: Some(12),
                request_body: None,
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
        fallback: true,
    }
}

#[tokio::test]
async fn ui_runs_masked_without_personal_data() {
    let fx = fixture().await;
    let admin = person(&fx.state, "admin", &["tenant-admin"]).await;
    role(
        &fx.state,
        "tecnici",
        &[(Module::DynamicRoutes, Level::Lettura)],
    )
    .await;
    let technician = person(&fx.state, "tecnico", &["tecnici"]).await;
    role(
        &fx.state,
        "auditor",
        &[
            (Module::DynamicRoutes, Level::Lettura),
            (Module::PersonalData, Level::Lettura),
        ],
    )
    .await;
    let auditor = person(&fx.state, "auditor", &["auditor"]).await;
    let id = create(&fx, &admin, "f5c_moroso").await;
    let run = run_doc(&id, 1_700_000_000_000);
    start_run(&db(&fx.state), &run).await.unwrap();
    let run_id = run.id.to_hex();

    // Senza `PersonalData: Lettura`: numeri mascherati, URL, corpi e valori
    // tolti; il ripiego e la destinazione finale restano.
    let runs = call(
        &fx,
        "ui_dynamic_route_runs",
        &form(&[("id", &id), ("after", ""), ("outcome", "")]),
        &technician,
    )
    .await;
    assert_eq!(runs.status, StatusCode::OK, "{}", runs.body);
    assert_eq!(runs.json()["personal_data"], json!(false));
    let item = &runs.json()["items"][0];
    let caller = item["caller_number"].as_str().unwrap().to_string();
    assert_ne!(caller, CALLER);
    assert!(!caller.contains("1234567"), "{caller}");
    assert_eq!(item["outcome"], json!("completed"));
    assert_eq!(item["fallback"], json!(true));
    let detail = call(
        &fx,
        "ui_dynamic_route_run",
        &form(&[("id", &id), ("run_id", &run_id)]),
        &technician,
    )
    .await;
    assert_eq!(detail.status, StatusCode::OK, "{}", detail.body);
    for hidden in [CALLER, RUN_URL, "corpo-della-risposta"] {
        assert!(!detail.body.contains(hidden), "{hidden}: {}", detail.body);
    }
    let body = detail.json();
    assert_eq!(body["run"]["steps"][0]["http"]["url"], Value::Null);
    assert_eq!(body["run"]["steps"][0]["vars"][0]["value"], Value::Null);
    assert_eq!(
        body["run"]["destination"],
        json!({"kind": "queue", "number": "600"})
    );
    // La pagina del registro: colonna del ripiego, dati nascosti, URL
    // nascosto e destinazione finale.
    let html = page(
        &fx,
        &format!("/acme/admin/dynamic-routes/{id}?scheda=esecuzioni&esecuzione={run_id}"),
        &technician,
    )
    .await;
    assert_eq!(html.status, StatusCode::OK, "{}", html.body);
    for needle in [
        "RunsMasked",
        "RunDetail",
        texts::COL_FALLBACK,
        texts::FALLBACK_YES,
        yggdrasil_ui::actuators::RUN_URL_HIDDEN,
        "Coda 600",
    ] {
        assert!(html.body.contains(needle), "{needle}: {}", html.body);
    }
    for hidden in [CALLER, RUN_URL] {
        assert!(!html.body.contains(hidden), "{hidden}: {}", html.body);
    }

    // Con `PersonalData: Lettura`: tutto.
    let detail = call(
        &fx,
        "ui_dynamic_route_run",
        &form(&[("id", &id), ("run_id", &run_id)]),
        &auditor,
    )
    .await;
    assert_eq!(detail.json()["personal_data"], json!(true));
    assert_eq!(detail.json()["run"]["caller_number"], json!(CALLER));
    assert_eq!(
        detail.json()["run"]["steps"][0]["http"]["url"],
        json!(RUN_URL)
    );

    // Filtro per esito; un codice sconosciuto è un errore del campo.
    let reply = call(
        &fx,
        "ui_dynamic_route_runs",
        &form(&[("id", &id), ("after", ""), ("outcome", "failed")]),
        &auditor,
    )
    .await;
    assert_eq!(reply.json()["items"], json!([]));
    let reply = call(
        &fx,
        "ui_dynamic_route_runs",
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
    let list = call(
        &fx,
        "ui_dynamic_routes_list",
        &form(&[("after", "")]),
        &auditor,
    )
    .await;
    assert_eq!(list.json()["items"][0]["last_outcome"], json!("completed"));
}

/// Il numero di un ripiego esterno: nell'elenco di pannello e TUI (stessa
/// server function) si vede solo con `PersonalData: Lettura`.
#[tokio::test]
async fn ui_list_masks_external_fallback_without_personal_data() {
    use yggdrasil_telephony::dynamic_route::{DYNAMIC_ROUTES_COLLECTION, DynamicRoute, FlowLimits};
    const EXTERNAL: &str = "0612345678";
    let fx = fixture().await;
    let now = DateTime::now();
    db(&fx.state)
        .collection::<DynamicRoute>(DYNAMIC_ROUTES_COLLECTION)
        .insert_one(DynamicRoute {
            id: ObjectId::new(),
            name: "f5c_esterno".to_string(),
            description: String::new(),
            enabled: true,
            fallback: Destination::new(DestinationKind::External, EXTERNAL),
            external_class: None,
            limits: FlowLimits { total_s: 120 },
            steps: serde_json::from_value(json!([{"type": "hangup"}])).unwrap(),
            created_at: now,
            updated_at: now,
        })
        .await
        .unwrap();
    role(
        &fx.state,
        "elenco",
        &[(Module::DynamicRoutes, Level::Elenco)],
    )
    .await;
    let lister = person(&fx.state, "elenco", &["elenco"]).await;
    role(
        &fx.state,
        "privacy",
        &[
            (Module::DynamicRoutes, Level::Elenco),
            (Module::PersonalData, Level::Lettura),
        ],
    )
    .await;
    let auditor = person(&fx.state, "privacy", &["privacy"]).await;

    let list = call(
        &fx,
        "ui_dynamic_routes_list",
        &form(&[("after", "")]),
        &lister,
    )
    .await;
    assert_eq!(list.status, StatusCode::OK, "{}", list.body);
    let fallback = &list.json()["items"][0]["fallback"];
    assert_eq!(fallback["kind"], json!("external"));
    let shown = fallback["number"].as_str().unwrap().to_string();
    assert!(!shown.is_empty());
    assert!(!shown.contains("2345678"), "{shown}");
    assert!(!list.body.contains(EXTERNAL), "{}", list.body);
    let html = page(&fx, "/acme/admin/dynamic-routes", &lister).await;
    assert_eq!(html.status, StatusCode::OK, "{}", html.body);
    assert!(!html.body.contains(EXTERNAL), "{}", html.body);

    let list = call(
        &fx,
        "ui_dynamic_routes_list",
        &form(&[("after", "")]),
        &auditor,
    )
    .await;
    assert_eq!(
        list.json()["items"][0]["fallback"]["number"],
        json!(EXTERNAL)
    );
}

#[tokio::test]
async fn vault_used_by_label_dynamic_route() {
    let fx = fixture().await;
    let admin = person(&fx.state, "admin", &["tenant-admin"]).await;
    role(
        &fx.state,
        "senza-credenziali",
        &[(Module::DynamicRoutes, Level::Scrittura)],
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
    let id = create(&fx, &admin, "f5c_moroso").await;
    let with_auth = json!({"steps": [
        {"type": "http", "method": "GET", "url": "https://crm.example.com/x",
         "auth": {"secret_id": secret_id, "mode": "bearer"}},
        {"type": "hangup"}
    ]});

    // Senza `Vault: Scrittura` i passi con una credenziale non si salvano.
    let reply = call(
        &fx,
        "ui_dynamic_route_update",
        &update(&id, &with_auth),
        &writer,
    )
    .await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN, "{}", reply.body);
    assert_eq!(
        reply.message(),
        yggdrasil_ui::actuators::VAULT_WRITE_REQUIRED
    );
    let got = call(&fx, "ui_dynamic_route_get", &form(&[("id", &id)]), &writer).await;
    assert_eq!(got.json()["can_use_secrets"], json!(false));
    assert_eq!(got.json()["secrets"], Value::Null);

    // Con: salvati, e il portafoglio dice chi la usa.
    let reply = call(
        &fx,
        "ui_dynamic_route_update",
        &update(&id, &with_auth),
        &admin,
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.json(), json!([]));
    let got = call(&fx, "ui_dynamic_route_get", &form(&[("id", &id)]), &admin).await;
    assert_eq!(
        got.json()["secrets"],
        json!([{"id": secret_id, "name": "crm", "kind": "token"}])
    );
    assert!(!got.body.contains(MARKER), "{}", got.body);
    let reply = call(&fx, "ui_vault_delete", &form(&[("id", &secret_id)]), &admin).await;
    assert_eq!(reply.status, StatusCode::CONFLICT, "{}", reply.body);
    assert_eq!(
        reply.json()["users"],
        json!(["Instradamento dinamico f5c_moroso"])
    );
    assert_eq!(
        yggdrasil_ui::vault::usage_label("dynamic_route", "f5c_moroso"),
        "Instradamento dinamico f5c_moroso"
    );
}
