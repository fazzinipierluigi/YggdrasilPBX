//! Pannello degli script (spec degli script, §23; Task 10), dal router della
//! UI con MongoDB:
//! - pagine e server function dichiarate con `Scripts` del tenant; senza
//!   `Scripts: Elenco` la voce «Script» non c'è e tutto risponde 403;
//! - creazione, elenco, dettaglio, modifica, verifica della sintassi con
//!   `muspell check` vero (`YGGDRASIL_TEST_MUSPELL`, impostata da
//!   `packaging/dev/test.sh`) e cancellazione con chi usa lo script;
//! - credenziali in sola lettura senza `Vault: Scrittura`;
//! - l'avviso dell'isolamento quando gli script non possono girare;
//! - il passo `script` nell'editor comune (`on_error` assente resta assente);
//! - la voce `script` del registro, mascherata senza `PersonalData: Lettura`;
//! - il portafoglio dice «Script {nome}» fra chi usa una credenziale.

use crate::common;
use crate::common::ui::signed_cookie;

use axum::http::{StatusCode, header};
use mongodb::bson::DateTime;
use mongodb::bson::oid::ObjectId;
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::Arc;
use tower::ServiceExt;
use yggdrasil_acl::{GrantEntry, Level, Module, Role, assign_roles};
use yggdrasil_auth::session::{TENANT_SESSIONS_COLLECTION, create_session};
use yggdrasil_db::{TenantDocument, TenantSlug, TenantStatus};
use yggdrasil_heimdall::runs::{
    FlowRef, FlowRun, RunOutcome, ScriptErrorRecord, ScriptHttpRecord, ScriptLogRecord,
    ScriptRecord, StepRecord, StepResult, start_run,
};
use yggdrasil_server::auth::SESSION_COOKIE_NAME;
use yggdrasil_server::scripts::ScriptsShared;
use yggdrasil_server::scripts::limiter::ScriptLimiter;
use yggdrasil_server::scripts::sandbox::SandboxState;
use yggdrasil_server::services::FlowSecretReferences;
use yggdrasil_server::ui_auth::{UI_PAGES, UI_SERVER_FNS, UiAccess};
use yggdrasil_server::{AppState, ui};
use yggdrasil_ui::scripts as texts;
use yggdrasil_ui::server::is_manage_message;
use yggdrasil_vault::{VAULT_MIGRATIONS, Vault};

/// Valore di una credenziale: mai in una risposta né in una pagina.
const MARKER: &str = "marcatore-segreto-SCRIPT-7731";
const CODE: &str = "function main(vars) { return { vars: { moroso: \"no\" } }; }";
/// URL con la query del registro: nascosto senza `PersonalData: Lettura`.
const RUN_URL: &str = "https://crm.example.com/clienti/3331234567";
const LOG_TEXT: &str = "cliente-moroso-3331234567";
const ERROR_TEXT: &str = "fatture-di-3331234567";

struct Fixture {
    _mongo: common::TestMongo,
    _data: tempfile::TempDir,
    _config: tempfile::TempDir,
    state: AppState,
    router: axum::Router,
}

fn muspell() -> PathBuf {
    PathBuf::from(
        std::env::var("YGGDRASIL_TEST_MUSPELL")
            .expect("YGGDRASIL_TEST_MUSPELL mancante: lanciare con packaging/dev/test.sh"),
    )
}

/// Il router della UI; con `isolated` l'isolamento è confermato da una
/// sonda vera di `muspell`, senza è lo stato mai verificato (gli script non
/// girano).
async fn fixture_with(isolated: bool) -> Fixture {
    let mongo = common::start().await;
    let ctx = yggdrasil_db::MongoContext::connect(&mongo.uri)
        .await
        .unwrap();
    let data = tempfile::tempdir().unwrap();
    let config = tempfile::tempdir().unwrap();
    let scripts = if isolated {
        let sandbox = SandboxState::new(muspell(), data.path().join("vault/master.key"));
        let status = sandbox.probe_now().await;
        assert!(status.available, "sonda non riuscita: {status:?}");
        ScriptsShared {
            sandbox,
            limiter: ScriptLimiter::default(),
            ..Default::default()
        }
    } else {
        ScriptsShared::default()
    };
    let state = AppState {
        vault: Vault::load(data.path()).unwrap(),
        asterisk_config_dir: config.path().to_path_buf(),
        asterisk_data_dir: config.path().to_path_buf(),
        scripts,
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
    yggdrasil_db::apply_pending(
        &state.mongo.control(),
        &yggdrasil_heimdall::exec_approvals::SANDBOX_MIGRATIONS,
    )
    .await
    .unwrap();
    let db = db(&state);
    for migrations in [
        &yggdrasil_telephony::TELEPHONY_MIGRATIONS,
        &yggdrasil_acl::SEED_MIGRATIONS,
        &VAULT_MIGRATIONS,
        &yggdrasil_heimdall::HEIMDALL_MIGRATIONS,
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

async fn fixture() -> Fixture {
    fixture_with(false).await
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
        UiAccess::Tenant(required) if required.module == Module::Scripts => Some(required.level),
        _ => None,
    }
}

fn create_body(payload: &Value) -> String {
    form(&[("payload", &payload.to_string())])
}

fn update_body(id: &str, patch: &Value) -> String {
    form(&[("id", id), ("payload", &patch.to_string())])
}

/// Crea lo script `name` e ne restituisce l'id.
async fn create(fx: &Fixture, cookie: &str, payload: Value) -> String {
    let reply = call(fx, "ui_script_create", &create_body(&payload), cookie).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let body = reply.json();
    assert_eq!(body["rows"], json!([]), "{}", reply.body);
    assert_eq!(body["code_error"], Value::Null, "{}", reply.body);
    body["id"].as_str().unwrap().to_string()
}

fn simple(name: &str) -> Value {
    json!({"name": name, "description": "Chiede al CRM", "code": CODE})
}

/// Una credenziale `crm` del portafoglio con il valore [`MARKER`].
async fn secret(fx: &Fixture, cookie: &str) -> String {
    let reply = call(
        fx,
        "ui_vault_create",
        &form(&[
            ("name", "crm"),
            ("kind", "token"),
            ("description", ""),
            ("username", ""),
            ("value", MARKER),
        ]),
        cookie,
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    reply.json()["id"].as_str().unwrap().to_string()
}

fn with_credential(name: &str, secret_id: &str) -> Value {
    json!({
        "name": name,
        "code": CODE,
        "network": [{"host": "crm.example.com", "scheme": "https"},
                    {"host": "altro.example.com", "scheme": "https"}],
        "credentials": [{"name": "crm", "secret_id": secret_id, "mode": "bearer",
                         "hosts": ["crm.example.com"]}],
    })
}

#[test]
fn ui_scripts_pages_and_functions_declared() {
    for (path, level) in [
        ("/{tenant}/admin/scripts", Level::Elenco),
        ("/{tenant}/admin/scripts/{id}", Level::Lettura),
    ] {
        let page = UI_PAGES
            .iter()
            .find(|page| page.path == path)
            .unwrap_or_else(|| panic!("{path} non dichiarata"));
        assert_eq!(level_of(page.access), Some(level), "{path}");
    }
    for (path, level) in [
        ("/api/ui_scripts_list", Level::Elenco),
        ("/api/ui_script_choices", Level::Elenco),
        ("/api/ui_script_get", Level::Lettura),
        ("/api/ui_script_create", Level::Scrittura),
        ("/api/ui_script_update", Level::Scrittura),
        ("/api/ui_script_delete", Level::Scrittura),
        ("/api/ui_script_check", Level::Scrittura),
    ] {
        let function = UI_SERVER_FNS
            .iter()
            .find(|function| function.path == path)
            .unwrap_or_else(|| panic!("{path} non dichiarata"));
        assert_eq!(level_of(function.access), Some(level), "{path}");
    }
}

#[tokio::test]
async fn ui_scripts_requires_module() {
    let fx = fixture().await;
    let nobody = person(&fx.state, "nessuno", &[]).await;
    role(&fx.state, "lettori", &[(Module::Scripts, Level::Elenco)]).await;
    let reader = person(&fx.state, "lettore", &["lettori"]).await;
    let admin = person(&fx.state, "admin", &["tenant-admin"]).await;
    let id = create(&fx, &admin, simple("crm_moroso")).await;
    let zero = "0123456789abcdef01234567";

    // Senza `Scripts: Elenco`: la voce non c'è, pagine e funzioni 403.
    let html = page(&fx, "/acme/admin/me/tokens", &nobody).await;
    assert_eq!(html.status, StatusCode::OK, "{}", html.body);
    assert!(
        !html.body.contains("href=\"/acme/admin/scripts\""),
        "{}",
        html.body
    );
    for uri in [
        "/acme/admin/scripts",
        &format!("/acme/admin/scripts/{id}"),
        "/acme/admin/scripts/new",
    ] {
        assert_eq!(
            page(&fx, uri, &nobody).await.status,
            StatusCode::FORBIDDEN,
            "{uri}"
        );
    }
    for (function, body) in [
        ("ui_scripts_list", form(&[("after", "")])),
        ("ui_script_choices", form(&[])),
        ("ui_script_get", form(&[("id", zero)])),
        ("ui_script_create", create_body(&simple("altro"))),
        ("ui_script_update", update_body(zero, &json!({}))),
        ("ui_script_delete", form(&[("id", zero)])),
        ("ui_script_check", form(&[("code", CODE)])),
    ] {
        let reply = call(&fx, function, &body, &nobody).await;
        assert_eq!(
            reply.status,
            StatusCode::FORBIDDEN,
            "{function}: {}",
            reply.body
        );
    }

    // Con `Elenco`: voce, pagina, elenco e scelte; senza codice; il
    // dettaglio e le scritture no.
    let html = page(&fx, "/acme/admin/scripts", &reader).await;
    assert_eq!(html.status, StatusCode::OK, "{}", html.body);
    assert!(
        html.body.contains("href=\"/acme/admin/scripts\""),
        "{}",
        html.body
    );
    assert!(html.body.contains("crm_moroso"), "{}", html.body);
    assert!(!html.body.contains(texts::NEW_SCRIPT), "{}", html.body);
    assert!(!html.body.contains("moroso: \\\"no\\\""), "{}", html.body);
    let list = call(&fx, "ui_scripts_list", &form(&[("after", "")]), &reader).await;
    assert_eq!(list.status, StatusCode::OK, "{}", list.body);
    assert_eq!(list.json()["can_write"], json!(false));
    assert!(!list.body.contains("function main"), "{}", list.body);
    let choices = call(&fx, "ui_script_choices", &form(&[]), &reader).await;
    assert_eq!(choices.status, StatusCode::OK, "{}", choices.body);
    assert_eq!(
        choices.json()["scripts"],
        json!([{"id": id, "name": "crm_moroso"}])
    );
    for (function, body) in [
        ("ui_script_get", form(&[("id", &id)])),
        ("ui_script_create", create_body(&simple("altro"))),
        ("ui_script_update", update_body(&id, &json!({"code": CODE}))),
        ("ui_script_delete", form(&[("id", &id)])),
        ("ui_script_check", form(&[("code", CODE)])),
    ] {
        assert_eq!(
            call(&fx, function, &body, &reader).await.status,
            StatusCode::FORBIDDEN,
            "{function}"
        );
    }

    // Il `tenant-admin` ha `Scrittura` (seed 18) e vede il pulsante.
    let html = page(&fx, "/acme/admin/scripts", &admin).await;
    assert_eq!(html.status, StatusCode::OK, "{}", html.body);
    assert!(html.body.contains(texts::NEW_SCRIPT), "{}", html.body);
}

#[tokio::test]
async fn ui_scripts_crud_and_check() {
    let fx = fixture_with(true).await;
    let admin = person(&fx.state, "admin", &["tenant-admin"]).await;

    // Verifica di un codice non salvato: riuscita, poi un errore di
    // sintassi con riga e colonna e mai il testo di QuickJS.
    let ok = call(&fx, "ui_script_check", &form(&[("code", CODE)]), &admin).await;
    assert_eq!(ok.status, StatusCode::OK, "{}", ok.body);
    assert_eq!(ok.json()["ok"], json!(true));
    let bad_code = "function main(vars) {\n  return {;\n}";
    let bad = call(&fx, "ui_script_check", &form(&[("code", bad_code)]), &admin).await;
    assert_eq!(bad.status, StatusCode::OK, "{}", bad.body);
    assert_eq!(bad.json()["ok"], json!(false));
    let message = bad.json()["message"].as_str().unwrap().to_string();
    assert!(
        message.starts_with("riga 2, colonna ") && message.ends_with(": errore di sintassi."),
        "{message}"
    );

    // Creazione con un errore di sintassi: non salva, l'errore torna come
    // dato del campo del codice.
    let reply = call(
        &fx,
        "ui_script_create",
        &create_body(&json!({"name": "rotto", "code": bad_code})),
        &admin,
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.json()["id"], Value::Null);
    assert_eq!(reply.json()["code_error"], json!(message));

    // Righe dei permessi: ognuna al suo percorso.
    let reply = call(
        &fx,
        "ui_script_create",
        &create_body(&json!({"name": "rete", "code": CODE,
                             "network": [{"host": "127.0.0.1", "scheme": "https"}]})),
        &admin,
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.json()["id"], Value::Null);
    assert_eq!(reply.json()["rows"][0]["path"], json!("network.0.host"));

    // Creazione, elenco con i conteggi, dettaglio con il codice.
    let id = create(&fx, &admin, simple("crm_moroso")).await;
    let list = call(&fx, "ui_scripts_list", &form(&[("after", "")]), &admin).await;
    assert_eq!(list.status, StatusCode::OK, "{}", list.body);
    assert_eq!(list.json()["can_write"], json!(true));
    assert_eq!(list.json()["sandbox"]["available"], json!(true));
    let item = &list.json()["items"][0];
    assert_eq!(item["name"], json!("crm_moroso"));
    assert_eq!(item["network_count"], json!(0));
    assert_eq!(item["used_by_count"], json!(0));
    let got = call(&fx, "ui_script_get", &form(&[("id", &id)]), &admin).await;
    assert_eq!(got.status, StatusCode::OK, "{}", got.body);
    assert_eq!(got.json()["detail"]["code"], json!(CODE));
    assert_eq!(got.json()["detail"]["revision"], json!(1));
    assert_eq!(got.json()["can_write"], json!(true));
    assert_eq!(got.json()["can_use_secrets"], json!(true));
    // «new»: nessuno script, i dati dell'editor.
    let new = call(&fx, "ui_script_get", &form(&[("id", "new")]), &admin).await;
    assert_eq!(new.status, StatusCode::OK, "{}", new.body);
    assert_eq!(new.json()["detail"], Value::Null);
    let html = page(&fx, "/acme/admin/scripts/new", &admin).await;
    assert_eq!(html.status, StatusCode::OK, "{}", html.body);
    for needle in ["ScriptEditor", texts::LIBRARY_TITLE, texts::PROGRAMS_TITLE] {
        assert!(html.body.contains(needle), "{needle}: {}", html.body);
    }

    // Pagina dello script: schede, codice, conteggio dei byte.
    let html = page(&fx, &format!("/acme/admin/scripts/{id}"), &admin).await;
    assert_eq!(html.status, StatusCode::OK, "{}", html.body);
    for needle in [
        "crm_moroso",
        texts::TAB_CODE,
        texts::TAB_GRANTS,
        texts::TAB_USAGE,
        texts::CHECK,
        &texts::code_bytes_label(CODE.len()),
    ] {
        assert!(html.body.contains(needle), "{needle}: {}", html.body);
    }
    assert!(!html.body.contains(texts::SANDBOX_TITLE), "{}", html.body);

    // Modifica del codice: revisione 2; un nome doppio è il nostro testo.
    let reply = call(
        &fx,
        "ui_script_update",
        &update_body(&id, &json!({"code": "function main() {}"})),
        &admin,
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.json()["rows"], json!([]));
    let got = call(&fx, "ui_script_get", &form(&[("id", &id)]), &admin).await;
    assert_eq!(got.json()["detail"]["revision"], json!(2));
    create(&fx, &admin, simple("altro")).await;
    let duplicate = call(
        &fx,
        "ui_script_update",
        &update_body(&id, &json!({"name": "altro"})),
        &admin,
    )
    .await;
    assert_eq!(duplicate.status, StatusCode::CONFLICT, "{}", duplicate.body);
    assert_eq!(duplicate.message(), texts::DUPLICATE_NAME);
    assert_eq!(duplicate.json()["field"], json!("name"));
    assert!(is_manage_message(&duplicate.message()));
    let invalid = call(
        &fx,
        "ui_script_create",
        &create_body(&json!({"name": "new", "code": CODE})),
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
    let read = call(
        &fx,
        "ui_script_create",
        &create_body(&json!({"name": "leggi", "code": CODE, "credentials": [
            {"name": "crm", "secret_id": zero_id(), "mode": "read", "hosts": []}]})),
        &admin,
    )
    .await;
    assert_eq!(
        read.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{}",
        read.body
    );
    assert!(is_manage_message(&read.message()), "{}", read.body);

    // Uno script usato da un attuatore non si cancella: chi lo usa.
    let actuator = call(
        &fx,
        "ui_actuator_create",
        &form(&[("number", "600"), ("name", "cancello"), ("description", "")]),
        &admin,
    )
    .await;
    assert_eq!(actuator.status, StatusCode::OK, "{}", actuator.body);
    let actuator_id = actuator.json()["id"].as_str().unwrap().to_string();
    let steps = json!({"steps": [{"type": "script", "script_id": id}, {"type": "hangup"}]});
    let saved = call(
        &fx,
        "ui_actuator_update",
        &update_body(&actuator_id, &steps),
        &admin,
    )
    .await;
    assert_eq!(saved.status, StatusCode::OK, "{}", saved.body);
    assert_eq!(saved.json(), json!([]));
    let reply = call(&fx, "ui_script_delete", &form(&[("id", &id)]), &admin).await;
    assert_eq!(reply.status, StatusCode::CONFLICT, "{}", reply.body);
    assert_eq!(reply.message(), texts::IN_USE);
    assert!(is_manage_message(&reply.message()));
    assert_eq!(reply.json()["users"], json!(["Attuatore 600 cancello"]));
    let html = page(&fx, &format!("/acme/admin/scripts/{id}"), &admin).await;
    assert!(
        html.body.contains("href=\"/acme/admin/actuators/600\""),
        "{}",
        html.body
    );

    // Tolto il passo, la cancellazione riesce.
    let saved = call(
        &fx,
        "ui_actuator_update",
        &update_body(&actuator_id, &json!({"steps": [{"type": "hangup"}]})),
        &admin,
    )
    .await;
    assert_eq!(saved.status, StatusCode::OK, "{}", saved.body);
    let reply = call(&fx, "ui_script_delete", &form(&[("id", &id)]), &admin).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let gone = call(&fx, "ui_script_get", &form(&[("id", &id)]), &admin).await;
    assert_eq!(gone.status, StatusCode::NOT_FOUND, "{}", gone.body);
    assert_eq!(gone.message(), texts::NOT_FOUND);
}

fn zero_id() -> &'static str {
    "0123456789abcdef01234567"
}

#[tokio::test]
async fn credentials_read_only_without_vault_write() {
    let fx = fixture().await;
    let admin = person(&fx.state, "admin", &["tenant-admin"]).await;
    role(
        &fx.state,
        "autori",
        &[
            (Module::Scripts, Level::Scrittura),
            (Module::Vault, Level::Elenco),
        ],
    )
    .await;
    let author = person(&fx.state, "autore", &["autori"]).await;
    let secret_id = secret(&fx, &admin).await;
    let id = create(&fx, &admin, with_credential("crm_moroso", &secret_id)).await;

    // La pagina mostra la credenziale senza controlli e la nota.
    let got = call(&fx, "ui_script_get", &form(&[("id", &id)]), &author).await;
    assert_eq!(got.status, StatusCode::OK, "{}", got.body);
    assert_eq!(got.json()["can_use_secrets"], json!(false));
    assert!(!got.body.contains(MARKER), "{}", got.body);
    let html = page(&fx, &format!("/acme/admin/scripts/{id}"), &author).await;
    assert_eq!(html.status, StatusCode::OK, "{}", html.body);
    assert!(
        html.body.contains(texts::CREDENTIALS_READ_ONLY),
        "{}",
        html.body
    );
    assert!(html.body.contains("CredentialsReadOnly"), "{}", html.body);
    assert!(!html.body.contains(MARKER), "{}", html.body);
    let html = page(&fx, &format!("/acme/admin/scripts/{id}"), &admin).await;
    assert!(
        !html.body.contains(texts::CREDENTIALS_READ_ONLY),
        "{}",
        html.body
    );

    // Il codice e un host non citato si cambiano; le credenziali e gli host
    // che citano no (403 con il nostro testo).
    let reply = call(
        &fx,
        "ui_script_update",
        &update_body(
            &id,
            &json!({"code": "function main() {}",
                    "network": [{"host": "crm.example.com", "scheme": "https"}]}),
        ),
        &author,
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.json()["rows"], json!([]));
    for patch in [
        json!({"credentials": []}),
        json!({"network": [{"host": "crm.example.com", "scheme": "http"}]}),
        json!({"network": [{"host": "crm.example.com", "scheme": "https", "port": 8443}]}),
    ] {
        let reply = call(&fx, "ui_script_update", &update_body(&id, &patch), &author).await;
        assert_eq!(
            reply.status,
            StatusCode::FORBIDDEN,
            "{patch}: {}",
            reply.body
        );
        assert_eq!(reply.message(), texts::VAULT_WRITE_REQUIRED);
        assert!(is_manage_message(&reply.message()));
    }
    let reply = call(
        &fx,
        "ui_script_create",
        &create_body(&with_credential("altro", &secret_id)),
        &author,
    )
    .await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN, "{}", reply.body);
    assert_eq!(reply.message(), texts::VAULT_WRITE_REQUIRED);
}

#[tokio::test]
async fn sandbox_alert_rendered_when_unavailable() {
    let fx = fixture().await;
    let admin = person(&fx.state, "admin", &["tenant-admin"]).await;
    let id = create(&fx, &admin, simple("crm_moroso")).await;

    // Mai verificato: l'avviso in cima all'elenco e alla pagina.
    for uri in [
        "/acme/admin/scripts".to_string(),
        format!("/acme/admin/scripts/{id}"),
        "/acme/admin/scripts/new".to_string(),
    ] {
        let html = page(&fx, &uri, &admin).await;
        assert_eq!(html.status, StatusCode::OK, "{uri}: {}", html.body);
        assert!(html.body.contains("SandboxAlert"), "{uri}: {}", html.body);
        assert!(
            html.body.contains(texts::SANDBOX_TITLE),
            "{uri}: {}",
            html.body
        );
    }
    let list = call(&fx, "ui_scripts_list", &form(&[("after", "")]), &admin).await;
    assert_eq!(list.json()["sandbox"]["available"], json!(false));
    let got = call(&fx, "ui_script_get", &form(&[("id", &id)]), &admin).await;
    assert_eq!(
        got.json()["detail"]["problems"],
        json!(["sandbox_unavailable"])
    );

    // La verifica non parte: 503 con il nostro testo.
    let reply = call(&fx, "ui_script_check", &form(&[("code", CODE)]), &admin).await;
    assert_eq!(
        reply.status,
        StatusCode::SERVICE_UNAVAILABLE,
        "{}",
        reply.body
    );
    assert_eq!(reply.message(), texts::SANDBOX_UNAVAILABLE);
    assert!(is_manage_message(&reply.message()));

    // L'editor di un attuatore con un passo `script` lo dice anche lui.
    let actuator = call(
        &fx,
        "ui_actuator_create",
        &form(&[("number", "600"), ("name", "cancello"), ("description", "")]),
        &admin,
    )
    .await;
    let actuator_id = actuator.json()["id"].as_str().unwrap().to_string();
    let saved = call(
        &fx,
        "ui_actuator_update",
        &update_body(
            &actuator_id,
            &json!({"steps": [{"type": "script", "script_id": id}]}),
        ),
        &admin,
    )
    .await;
    assert_eq!(saved.status, StatusCode::OK, "{}", saved.body);
    let html = page(&fx, &format!("/acme/admin/actuators/{actuator_id}"), &admin).await;
    assert_eq!(html.status, StatusCode::OK, "{}", html.body);
    assert!(html.body.contains("SandboxAlert"), "{}", html.body);
    assert!(html.body.contains(texts::SANDBOX_TITLE), "{}", html.body);
}

#[tokio::test]
async fn script_step_in_editor_roundtrip() {
    let fx = fixture().await;
    let admin = person(&fx.state, "admin", &["tenant-admin"]).await;
    let id = create(&fx, &admin, simple("crm_moroso")).await;
    let route = call(
        &fx,
        "ui_dynamic_route_create",
        &form(&[(
            "payload",
            &json!({"name": "moroso", "fallback": {"kind": "hangup", "number": ""},
                    "steps": [{"type": "hangup"}]})
            .to_string(),
        )]),
        &admin,
    )
    .await;
    assert_eq!(route.status, StatusCode::OK, "{}", route.body);
    let route_id = route.json()["id"].as_str().unwrap().to_string();

    // Il passo come lo scrive l'editor: senza gestore d'errore la chiave
    // `on_error` non c'è (mai `[]` per dire «nessun gestore»).
    let step = yggdrasil_ui::scripts::script_step(
        &id,
        "7",
        "moroso\nnota",
        vec![(
            "amministrazione".to_string(),
            yggdrasil_wire::destination::Destination::new(
                yggdrasil_wire::destination::DestinationKind::Hangup,
                "",
            ),
        )],
        false,
        None,
    )
    .unwrap();
    let steps = vec![step, yggdrasil_wire::flow::Step::Hangup];
    let patch = json!({ "steps": steps });
    assert!(!patch.to_string().contains("on_error"), "{patch}");
    let saved = call(
        &fx,
        "ui_dynamic_route_update",
        &update_body(&route_id, &patch),
        &admin,
    )
    .await;
    assert_eq!(saved.status, StatusCode::OK, "{}", saved.body);
    assert_eq!(saved.json(), json!([]), "{}", saved.body);
    let got = call(
        &fx,
        "ui_dynamic_route_get",
        &form(&[("id", &route_id)]),
        &admin,
    )
    .await;
    let first = &got.json()["detail"]["steps"][0];
    assert_eq!(first["type"], json!("script"));
    assert_eq!(first["script_id"], json!(id));
    assert_eq!(first["timeout_s"], json!(7));
    assert_eq!(first["outputs"], json!(["moroso", "nota"]));
    assert_eq!(first["destinations"][0]["key"], json!("amministrazione"));
    assert!(first.get("on_error").is_none(), "{first}");

    // Con il gestore acceso e nessun passo: `[]`, un gestore presente.
    let handled = yggdrasil_ui::scripts::script_step(&id, "", "", Vec::new(), true, None).unwrap();
    let saved = call(
        &fx,
        "ui_dynamic_route_update",
        &update_body(&route_id, &json!({"steps": [handled]})),
        &admin,
    )
    .await;
    assert_eq!(saved.json(), json!([]), "{}", saved.body);
    let got = call(
        &fx,
        "ui_dynamic_route_get",
        &form(&[("id", &route_id)]),
        &admin,
    )
    .await;
    let first = &got.json()["detail"]["steps"][0];
    assert_eq!(first["on_error"], json!([]));
    assert_eq!(first["timeout_s"], json!(5));

    // L'editor mostra il passo e le scelte degli script.
    let html = page(
        &fx,
        &format!("/acme/admin/dynamic-routes/{route_id}"),
        &admin,
    )
    .await;
    assert_eq!(html.status, StatusCode::OK, "{}", html.body);
    assert!(html.body.contains("data-kind=\"script\""), "{}", html.body);
    // Il gestore acceso apre il ramo «In caso di errore».
    assert!(
        html.body.contains("data-branch=\"In caso di errore\""),
        "{}",
        html.body
    );

    // Lo script ora dice chi lo usa, con il collegamento.
    let html = page(&fx, &format!("/acme/admin/scripts/{id}"), &admin).await;
    assert!(
        html.body
            .contains("href=\"/acme/admin/dynamic-routes/moroso\""),
        "{}",
        html.body
    );
}

fn run_doc(actuator_id: &str, script_id: &str) -> FlowRun {
    FlowRun {
        id: ObjectId::new(),
        flow: FlowRef {
            kind: "actuator".to_string(),
            id: ObjectId::parse_str(actuator_id).unwrap(),
            number: "600".to_string(),
            name: "cancello".to_string(),
        },
        call_id: "1700000000.1".to_string(),
        caller_number: "+393331234567".to_string(),
        dialed: "600".to_string(),
        started_at: DateTime::from_millis(1_700_000_000_000),
        ended_at: Some(DateTime::from_millis(1_700_000_000_500)),
        duration_ms: Some(500),
        outcome: RunOutcome::Failed,
        destination: None,
        error: None,
        steps: vec![StepRecord {
            path: "0".to_string(),
            kind: "script".to_string(),
            started_ms: 0,
            duration_ms: 300,
            result: StepResult::Error,
            error: Some("script".to_string()),
            http: None,
            branch: None,
            condition_results: Vec::new(),
            vars: Vec::new(),
            script: Some(ScriptRecord {
                id: script_id.to_string(),
                name: "crm_moroso".to_string(),
                revision: 3,
                language: yggdrasil_wire::scripts::Language::Javascript,
                sha: "0123456789ab".to_string(),
                db: Vec::new(),
                http: vec![ScriptHttpRecord {
                    method: "GET".to_string(),
                    url: Some(RUN_URL.to_string()),
                    status: Some(200),
                    error: None,
                    bytes: Some(42),
                    duration_ms: 80,
                    credential: Some("crm".to_string()),
                }],
                exec: Vec::new(),
                logs: vec![ScriptLogRecord {
                    level: "warn".to_string(),
                    text: LOG_TEXT.to_string(),
                }],
                error: Some(ScriptErrorRecord {
                    kind: "exception".to_string(),
                    message: Some(ERROR_TEXT.to_string()),
                    line: Some(4),
                }),
            }),
        }],
        fallback: false,
    }
}

#[tokio::test]
async fn run_detail_shows_script_entry_masked_without_personal_data() {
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
    let script_id = create(&fx, &admin, simple("crm_moroso")).await;
    let actuator = call(
        &fx,
        "ui_actuator_create",
        &form(&[("number", "600"), ("name", "cancello"), ("description", "")]),
        &admin,
    )
    .await;
    let actuator_id = actuator.json()["id"].as_str().unwrap().to_string();
    let run = run_doc(&actuator_id, &script_id);
    start_run(&db(&fx.state), &run).await.unwrap();
    let run_id = run.id.to_hex();

    // Senza `PersonalData: Lettura`: URL, righe di log e messaggio tolti;
    // nome, revisione, stato e credenziale restano.
    let detail = call(
        &fx,
        "ui_actuator_run",
        &form(&[("id", &actuator_id), ("run_id", &run_id)]),
        &technician,
    )
    .await;
    assert_eq!(detail.status, StatusCode::OK, "{}", detail.body);
    for hidden in [RUN_URL, LOG_TEXT, ERROR_TEXT] {
        assert!(!detail.body.contains(hidden), "{hidden}: {}", detail.body);
    }
    let script = &detail.json()["run"]["steps"][0]["script"];
    assert_eq!(script["name"], json!("crm_moroso"));
    assert_eq!(script["language"], json!("javascript"));
    assert_eq!(script["http"][0]["url"], Value::Null);
    assert_eq!(script["logs"], Value::Null);
    assert_eq!(script["error"]["message"], Value::Null);
    let uri = format!("/acme/admin/actuators/{actuator_id}?scheda=esecuzioni&esecuzione={run_id}");
    let html = page(&fx, &uri, &technician).await;
    assert_eq!(html.status, StatusCode::OK, "{}", html.body);
    for needle in [
        "ScriptRun",
        &texts::run_script_label("crm_moroso", 3),
        "ScriptLanguage",
        texts::LANGUAGE_JAVASCRIPT,
        &format!("href=\"/acme/admin/scripts/{script_id}\""),
        texts::RUN_LOGS_HIDDEN,
    ] {
        assert!(html.body.contains(needle), "{needle}: {}", html.body);
    }
    for hidden in [RUN_URL, LOG_TEXT, ERROR_TEXT] {
        assert!(!html.body.contains(hidden), "{hidden}: {}", html.body);
    }

    // Con `PersonalData: Lettura`: tutto.
    let html = page(&fx, &uri, &auditor).await;
    assert_eq!(html.status, StatusCode::OK, "{}", html.body);
    for needle in [RUN_URL, LOG_TEXT, ERROR_TEXT] {
        assert!(html.body.contains(needle), "{needle}: {}", html.body);
    }
}

#[tokio::test]
async fn vault_used_by_label_script() {
    let fx = fixture().await;
    let admin = person(&fx.state, "admin", &["tenant-admin"]).await;
    let secret_id = secret(&fx, &admin).await;
    create(&fx, &admin, with_credential("crm_moroso", &secret_id)).await;
    let reply = call(&fx, "ui_vault_delete", &form(&[("id", &secret_id)]), &admin).await;
    assert_eq!(reply.status, StatusCode::CONFLICT, "{}", reply.body);
    assert_eq!(reply.message(), yggdrasil_ui::vault::IN_USE);
    assert_eq!(reply.json()["users"], json!(["Script crm_moroso"]));
    assert_eq!(
        yggdrasil_ui::vault::usage_label("script", "crm_moroso"),
        "Script crm_moroso"
    );
}

/// Le richieste di programmi del tenant: salvate dalla pagina, riviste con
/// lo stato e la nota della piattaforma (P19), righe non valide come dati e
/// la pagina senza più il testo del pezzo 4a.
#[tokio::test]
async fn tenant_program_rows_roundtrip() {
    use yggdrasil_server::platform_auth::PlatformAdminId;
    use yggdrasil_server::services::page::PageRequest;
    use yggdrasil_server::services::script_approvals as approvals;
    use yggdrasil_server::services::security::PlatformCtx;
    use yggdrasil_wire::scripts::ApprovalStatus;

    let fx = fixture().await;
    let admin = person(&fx.state, "admin", &["tenant-admin"]).await;
    let exec = json!([{
        "name": "cancello", "path": "/usr/bin/echo",
        "args": [{"literal": "--varco"}, {"pattern": "[0-9]+"}],
        "read_paths": ["/usr/share"], "reason": "apre il varco"
    }]);
    let id = create(
        &fx,
        &admin,
        json!({"name": "apri", "code": CODE, "exec": exec}),
    )
    .await;
    // La riga torna com'è stata scritta, in attesa e senza nota.
    let got = call(&fx, "ui_script_get", &form(&[("id", &id)]), &admin).await;
    assert_eq!(got.status, StatusCode::OK, "{}", got.body);
    let row = &got.json()["detail"]["exec"][0];
    assert_eq!(row["name"], json!("cancello"));
    assert_eq!(row["path"], json!("/usr/bin/echo"));
    assert_eq!(row["args"], exec[0]["args"]);
    assert_eq!(row["read_paths"], json!(["/usr/share"]));
    assert_eq!(row["reason"], json!("apre il varco"));
    assert_eq!(row["status"], json!("pending"));
    assert_eq!(row["note"], Value::Null);
    let list = call(&fx, "ui_scripts_list", &form(&[("after", "")]), &admin).await;
    assert_eq!(list.json()["items"][0]["exec_count"], json!(1));
    let html = page(&fx, &format!("/acme/admin/scripts/{id}"), &admin).await;
    assert_eq!(html.status, StatusCode::OK, "{}", html.body);
    for needle in [
        "ProgramsCard",
        texts::PROGRAMS_TITLE,
        "cancello",
        "/usr/bin/echo",
    ] {
        assert!(html.body.contains(needle), "{needle}: {}", html.body);
    }
    let gone = "Disponibile con l'approvazione della piattaforma";
    assert!(!html.body.contains(gone), "{gone}: {}", html.body);
    // La libreria spiega `exec.run` e la nota sulle cifre.
    assert!(html.body.contains("exec.run"), "{}", html.body);
    assert!(html.body.contains("\\d"), "{}", html.body);

    // La piattaforma approva con una nota: il tenant la legge.
    let ctx = PlatformCtx {
        admin: PlatformAdminId("root-1".to_string()),
        ip: None,
    };
    let pending = approvals::list(
        &fx.state,
        ApprovalStatus::Pending,
        PageRequest {
            limit: 10,
            after: None,
        },
    )
    .await
    .unwrap();
    assert_eq!(pending.items.len(), 1);
    approvals::approve(
        &fx.state,
        &ctx,
        &pending.items[0].id,
        Some("va bene così".to_string()),
    )
    .await
    .unwrap();
    let got = call(&fx, "ui_script_get", &form(&[("id", &id)]), &admin).await;
    let row = &got.json()["detail"]["exec"][0];
    assert_eq!(row["status"], json!("approved"));
    assert_eq!(row["note"], json!("va bene così"));
    let html = page(&fx, &format!("/acme/admin/scripts/{id}"), &admin).await;
    assert!(html.body.contains("va bene così"), "{}", html.body);

    // Una riga non valida torna come dato al suo percorso.
    let bad = json!([{"name": "fuori", "path": "/tmp/x", "args": [], "reason": "no"}]);
    let reply = call(
        &fx,
        "ui_script_update",
        &update_body(&id, &json!({"exec": bad})),
        &admin,
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.json()["id"], Value::Null, "{}", reply.body);
    assert_eq!(reply.json()["rows"][0]["path"], json!("exec.0.path"));
}

// ------------------------------------------------------------- Python ----

const PYTHON_CODE: &str = "def main(vars):\n    return None\n";

/// Uno script Python scritto direttamente nel database del tenant: la
/// creazione dal servizio arriva con il Task 8.
async fn python_script(fx: &Fixture, name: &str) -> String {
    let draft = yggdrasil_heimdall::scripts::ScriptDraft {
        name: name.to_string(),
        description: "Prova di Python".to_string(),
        language: yggdrasil_wire::scripts::Language::Python,
        code: PYTHON_CODE.to_string(),
        network: Vec::new(),
        credentials: Vec::new(),
        exec: Vec::new(),
        databases: vec![],
        unchecked: false,
    };
    yggdrasil_heimdall::scripts::create_script(&db(&fx.state), &draft, "test")
        .await
        .unwrap()
        .id
        .to_hex()
}

#[tokio::test]
async fn list_shows_python_badge() {
    let fx = fixture().await;
    let admin = person(&fx.state, "admin", &["tenant-admin"]).await;
    create(&fx, &admin, simple("in_js")).await;
    python_script(&fx, "in_python").await;
    let list = call(&fx, "ui_scripts_list", &form(&[("after", "")]), &admin).await;
    assert_eq!(list.status, StatusCode::OK, "{}", list.body);
    let items = list.json()["items"].clone();
    assert_eq!(items[0]["name"], json!("in_js"));
    assert_eq!(items[0]["language"], json!("javascript"));
    assert_eq!(items[1]["name"], json!("in_python"));
    assert_eq!(items[1]["language"], json!("python"));
    let html = page(&fx, "/acme/admin/scripts", &admin).await;
    assert_eq!(html.status, StatusCode::OK, "{}", html.body);
    let python_badges = html
        .body
        .matches(&format!(">{}</", texts::LANGUAGE_PYTHON))
        .count();
    assert!(python_badges >= 1, "{}", html.body);
    assert!(
        html.body
            .contains(&format!(">{}</", texts::LANGUAGE_JAVASCRIPT)),
        "{}",
        html.body
    );
}

#[tokio::test]
async fn new_script_has_language_select() {
    let fx = fixture().await;
    let admin = person(&fx.state, "admin", &["tenant-admin"]).await;
    let html = page(&fx, "/acme/admin/scripts/new", &admin).await;
    assert_eq!(html.status, StatusCode::OK, "{}", html.body);
    let body = &html.body;
    assert!(body.contains("id=\"script-language\""), "{body}");
    assert!(body.contains(texts::LANGUAGE_LABEL), "{body}");
    // Due opzioni, JavaScript scelta in partenza.
    let start = body.find("id=\"script-language\"").unwrap();
    let select = &body[start..body[start..].find("</select>").unwrap() + start];
    assert_eq!(select.matches("<option").count(), 2, "{select}");
    assert!(select.contains("value=\"javascript\""), "{select}");
    assert!(select.contains("value=\"python\""), "{select}");
    let javascript = select.find("value=\"javascript\"").unwrap();
    let selected = select.find("selected").unwrap();
    assert!(
        javascript < selected && !select[javascript..selected].contains("value=\"python\""),
        "{select}"
    );
}

#[tokio::test]
async fn edit_script_language_is_read_only() {
    let fx = fixture().await;
    let admin = person(&fx.state, "admin", &["tenant-admin"]).await;
    let id = python_script(&fx, "in_python").await;
    let got = call(&fx, "ui_script_get", &form(&[("id", &id)]), &admin).await;
    assert_eq!(got.status, StatusCode::OK, "{}", got.body);
    assert_eq!(got.json()["detail"]["language"], json!("python"));
    let html = page(&fx, &format!("/acme/admin/scripts/{id}"), &admin).await;
    assert_eq!(html.status, StatusCode::OK, "{}", html.body);
    let body = &html.body;
    assert!(!body.contains("id=\"script-language\""), "{body}");
    assert!(!body.contains("data-language-switch"), "{body}");
    let badge = body.find("LanguageBadge").expect("LanguageBadge");
    assert!(body[badge..].contains(texts::LANGUAGE_PYTHON), "{body}");
    assert!(body.contains("def main(vars)"), "{body}");
    // Una modifica non porta il linguaggio.
    let patch = call(
        &fx,
        "ui_script_update",
        &update_body(&id, &json!({"language": "javascript"})),
        &admin,
    )
    .await;
    assert_eq!(
        patch.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{}",
        patch.body
    );
}

#[tokio::test]
async fn python_library_card_lists_limits() {
    let fx = fixture().await;
    let admin = person(&fx.state, "admin", &["tenant-admin"]).await;
    let id = python_script(&fx, "in_python").await;
    let html = page(&fx, &format!("/acme/admin/scripts/{id}"), &admin).await;
    assert_eq!(html.status, StatusCode::OK, "{}", html.body);
    let body = &html.body;
    assert!(body.contains(texts::PYTHON_LIMITS_TITLE), "{body}");
    assert!(body.contains("PythonLimits"), "{body}");
    // I 14 moduli sono quelli del server.
    assert_eq!(
        texts::PYTHON_MODULES.to_vec(),
        yggdrasil_heimdall::limits::PYTHON_MODULES.to_vec()
    );
    assert_eq!(texts::PYTHON_MODULES.len(), 14);
    for module in texts::PYTHON_MODULES {
        assert!(body.contains(module), "{module}: {body}");
    }
    assert!(body.contains("Niente estensioni C"), "{body}");
    assert!(
        body.contains("per scrivere nel registro c&#x27;è log.info")
            || body.contains("per scrivere nel registro c'è log.info"),
        "{body}"
    );
    assert!(body.contains("UTC"), "{body}");
    assert!(body.contains("Python 3.14 (RustPython 0.6.0)"), "{body}");
    assert!(body.contains("Memoria 64 MiB"), "{body}");
    // La libreria è quella di Python, non quella di JavaScript.
    assert!(body.contains("http.request(url, method="), "{body}");
    assert!(!body.contains(texts::LIBRARY[2]), "{body}");

    // Uno script JavaScript non mostra i limiti di Python.
    let js = create(&fx, &admin, simple("in_js")).await;
    let html = page(&fx, &format!("/acme/admin/scripts/{js}"), &admin).await;
    assert!(!html.body.contains("PythonLimits"), "{}", html.body);
    assert!(html.body.contains(texts::LIBRARY[2]), "{}", html.body);
}

#[tokio::test]
async fn switch_language_with_edited_code_asks() {
    let fx = fixture().await;
    let admin = person(&fx.state, "admin", &["tenant-admin"]).await;
    let html = page(&fx, "/acme/admin/scripts/new", &admin).await;
    assert_eq!(html.status, StatusCode::OK, "{}", html.body);
    let body = &html.body;
    // Il dialogo c'è già nella pagina, con le due scelte (P11).
    for needle in [
        "data-language-switch",
        texts::SWITCH_TITLE,
        texts::SWITCH_REPLACE,
        texts::SWITCH_KEEP,
        "Il codice scritto resta: non è codice JavaScript",
    ] {
        assert!(body.contains(needle), "{needle}: {body}");
    }
    // I modelli dei due linguaggi: la funzione d'appoggio `quote` e niente
    // urllib in quello Python.
    assert!(texts::TEMPLATE_PYTHON.contains("def quote("));
    assert!(!texts::TEMPLATE_PYTHON.contains("urllib"));
    assert!(texts::TEMPLATE_PYTHON.contains("def main(vars):"));
    assert!(texts::TEMPLATE_JAVASCRIPT.contains("function main(vars)"));
    assert!(
        texts::switch_description(yggdrasil_wire::scripts::Language::Python)
            .contains("Il codice scritto resta: non è codice Python")
    );
    // Verifica con il linguaggio: Python prima del Task 8 è un errore del
    // campo `language`; un valore ignoto è il nostro testo.
    let unknown = call(
        &fx,
        "ui_script_check",
        &form(&[("code", CODE), ("language", "bash")]),
        &admin,
    )
    .await;
    assert_eq!(
        unknown.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{}",
        unknown.body
    );
    assert_eq!(unknown.message(), texts::INVALID_LANGUAGE);
    assert!(is_manage_message(&unknown.message()));
}
