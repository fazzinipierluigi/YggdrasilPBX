//! Pannello della piattaforma «Approvazioni degli script» (pezzo 4b della
//! Fase 5, spec §16.3, piano P10, P19), dal router della UI con MongoDB:
//! - pagina e server function dichiarate per la sola sessione della
//!   piattaforma (nessun cookie 401, un utente del tenant 403);
//! - elenco per scheda (`pending`, `approved`, `refused` con le revocate) e
//!   conteggio delle richieste in attesa;
//! - dettaglio con il codice completo, i controlli e le impronte
//!   dell'approvazione e di adesso affiancate;
//! - «Approva» non è possibile con un controllo rosso; «Rifiuta» vuole la
//!   nota; «Revoca» riporta lo stato.

use crate::common;
use crate::common::ui::{platform_cookie, signed_cookie};

use axum::http::{StatusCode, header};
use mongodb::bson::DateTime;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tower::ServiceExt;
use yggdrasil_acl::assign_roles;
use yggdrasil_auth::session::{TENANT_SESSIONS_COLLECTION, create_session};
use yggdrasil_db::{TenantDocument, TenantSlug, TenantStatus};
use yggdrasil_heimdall::exec_approvals::SANDBOX_MIGRATIONS;
use yggdrasil_server::auth::SESSION_COOKIE_NAME;
use yggdrasil_server::ui_auth::{UI_PAGES, UI_SERVER_FNS, UiAccess};
use yggdrasil_server::{AppState, ui};
use yggdrasil_ui::platform_scripts as texts;
use yggdrasil_ui::server::is_manage_message;
use yggdrasil_wire::scripts::{ApprovalStatus, ExecApprovalDetail};

const CODE: &str = "function main(vars) { return null; }";
const FUNCTIONS: [&str; 5] = [
    "platform_script_approvals",
    "platform_script_approval",
    "platform_script_approve",
    "platform_script_refuse",
    "platform_script_revoke",
];

struct Fixture {
    _mongo: common::TestMongo,
    _data: tempfile::TempDir,
    router: axum::Router,
    platform: String,
    tenant: String,
}

async fn fixture() -> Fixture {
    let mongo = common::start().await;
    let ctx = yggdrasil_db::MongoContext::connect(&mongo.uri)
        .await
        .unwrap();
    let data = tempfile::tempdir().unwrap();
    let state = AppState {
        asterisk_config_dir: data.path().to_path_buf(),
        asterisk_data_dir: data.path().to_path_buf(),
        ..AppState::for_tests(ctx)
    };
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
    yggdrasil_db::apply_pending(&state.mongo.control(), &SANDBOX_MIGRATIONS)
        .await
        .unwrap();
    let db = state.mongo.tenant(&TenantSlug::parse("acme").unwrap());
    for migrations in [
        &yggdrasil_telephony::TELEPHONY_MIGRATIONS,
        &yggdrasil_acl::SEED_MIGRATIONS,
        &yggdrasil_vault::VAULT_MIGRATIONS,
        &yggdrasil_heimdall::HEIMDALL_MIGRATIONS,
    ] {
        yggdrasil_db::apply_pending(&db, migrations).await.unwrap();
    }
    let slug = TenantSlug::parse("acme").unwrap();
    let user = yggdrasil_auth::user::create_user(&db, "Capo", "capo", None, "password123")
        .await
        .unwrap();
    assign_roles(
        &state.mongo,
        &slug,
        &user.user_id,
        vec!["tenant-admin".to_string()],
    )
    .await
    .unwrap();
    let session = create_session(
        &db,
        TENANT_SESSIONS_COLLECTION,
        &user.user_id,
        std::time::Duration::from_secs(3600),
    )
    .await
    .unwrap();
    let tenant = signed_cookie(&state, SESSION_COOKIE_NAME, session.token);
    let platform = platform_cookie(&state).await;
    let router = ui::router(state.clone());
    Fixture {
        _mongo: mongo,
        _data: data,
        router,
        platform,
        tenant,
    }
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

async fn send(fx: &Fixture, request: axum::http::Request<axum::body::Body>) -> Reply {
    let response = fx.router.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 16 * 1024 * 1024)
        .await
        .unwrap();
    Reply {
        status,
        body: String::from_utf8(bytes.to_vec()).unwrap(),
    }
}

async fn page(fx: &Fixture, uri: &str, cookie: Option<&str>) -> Reply {
    let mut request = axum::http::Request::builder()
        .uri(uri)
        .header(header::HOST, "pbx.example.it:8443")
        .header(header::ACCEPT, "text/html");
    if let Some(cookie) = cookie {
        request = request.header(header::COOKIE, cookie);
    }
    send(fx, request.body(axum::body::Body::empty()).unwrap()).await
}

fn encode(value: &str) -> String {
    let mut out = String::new();
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.~".contains(&byte) {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

fn form(pairs: &[(&str, &str)]) -> String {
    pairs
        .iter()
        .map(|(name, value)| format!("{name}={}", encode(value)))
        .collect::<Vec<_>>()
        .join("&")
}

async fn call(fx: &Fixture, function: &str, body: &str, cookie: Option<&str>) -> Reply {
    let mut request = axum::http::Request::builder()
        .method("POST")
        .uri(format!("/api/{function}"))
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .header(header::HOST, "pbx.example.it:8443");
    if let Some(cookie) = cookie {
        request = request.header(header::COOKIE, cookie);
    }
    send(
        fx,
        request
            .body(axum::body::Body::from(body.to_string()))
            .unwrap(),
    )
    .await
}

/// Uno script del tenant con un solo programma `prog`; la richiesta nasce
/// `pending`.
async fn script(fx: &Fixture, name: &str, path: &str) -> String {
    let payload = json!({
        "name": name, "code": CODE,
        "exec": [{"name": "prog", "path": path,
                  "args": [{"literal": "--varco"}, {"pattern": "[0-9]+"}],
                  "reason": "apre il varco"}]
    });
    let reply = call(
        fx,
        "ui_script_create",
        &form(&[("tenant", "acme"), ("payload", &payload.to_string())]),
        Some(&fx.tenant),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.json()["rows"], json!([]), "{}", reply.body);
    reply.json()["id"].as_str().unwrap().to_string()
}

async fn list(fx: &Fixture, tab: &str) -> Value {
    let reply = call(
        fx,
        "platform_script_approvals",
        &form(&[("tab", tab), ("after", "")]),
        Some(&fx.platform),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    reply.json()
}

/// L'unica richiesta in attesa.
async fn only_pending(fx: &Fixture) -> String {
    let page = list(fx, "pending").await;
    let items = page["items"].as_array().unwrap();
    assert_eq!(items.len(), 1, "{page}");
    items[0]["id"].as_str().unwrap().to_string()
}

async fn detail(fx: &Fixture, id: &str) -> ExecApprovalDetail {
    let reply = call(
        fx,
        "platform_script_approval",
        &form(&[("id", id)]),
        Some(&fx.platform),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    serde_json::from_value(reply.json()).unwrap_or_else(|error| panic!("{error}: {}", reply.body))
}

fn hex_of(path: &str) -> String {
    Sha256::digest(std::fs::read(path).unwrap())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

#[test]
fn ui_platform_scripts_declared_for_the_platform_session() {
    let page = UI_PAGES
        .iter()
        .find(|page| page.path == "/platform/admin/script-approvals")
        .expect("pagina non dichiarata");
    assert!(matches!(page.access, UiAccess::PlatformSession));
    for function in FUNCTIONS {
        let path = format!("/api/{function}");
        let entry = UI_SERVER_FNS
            .iter()
            .find(|entry| entry.path == path)
            .unwrap_or_else(|| panic!("{path} non dichiarata"));
        assert!(
            matches!(entry.access, UiAccess::PlatformSession),
            "{path}: {:?}",
            entry.access
        );
    }
}

#[tokio::test]
async fn ui_platform_scripts_requires_platform_session() {
    let fx = fixture().await;
    script(&fx, "apri", "/usr/bin/echo").await;
    let id = only_pending(&fx).await;
    let bodies = [
        form(&[("tab", "pending"), ("after", "")]),
        form(&[("id", &id)]),
        form(&[("id", &id), ("note", "ok")]),
        form(&[("id", &id), ("note", "no")]),
        form(&[("id", &id), ("note", "")]),
    ];
    for (function, body) in FUNCTIONS.iter().zip(&bodies) {
        let anonymous = call(&fx, function, body, None).await;
        assert!(
            matches!(
                anonymous.status,
                StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN
            ),
            "{function}: {} {}",
            anonymous.status,
            anonymous.body
        );
        let tenant = call(&fx, function, body, Some(&fx.tenant)).await;
        assert!(
            matches!(
                tenant.status,
                StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN
            ),
            "{function}: {}",
            tenant.status
        );
        assert!(!tenant.body.contains("apri"), "{function}: {}", tenant.body);
    }
    // Nessuna decisione è passata.
    assert_eq!(
        list(&fx, "pending").await["items"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    // La pagina: senza sessione della piattaforma non si apre.
    let html = page(&fx, "/platform/admin/script-approvals", Some(&fx.tenant)).await;
    assert!(
        html.status != StatusCode::OK || !html.body.contains(texts::TITLE),
        "{}",
        html.body
    );
    let html = page(&fx, "/platform/admin/script-approvals", Some(&fx.platform)).await;
    assert_eq!(html.status, StatusCode::OK, "{}", html.body);
    for needle in [texts::TITLE, texts::TAB_PENDING, texts::TAB_APPROVED] {
        assert!(html.body.contains(needle), "{needle}: {}", html.body);
    }
}

#[tokio::test]
async fn pending_badge_count() {
    let fx = fixture().await;
    let empty = list(&fx, "pending").await;
    assert_eq!(empty["pending"], json!(0), "{empty}");
    script(&fx, "uno", "/usr/bin/echo").await;
    script(&fx, "due", "/usr/bin/true").await;
    let page_json = list(&fx, "pending").await;
    assert_eq!(page_json["pending"], json!(2), "{page_json}");
    assert_eq!(page_json["items"].as_array().unwrap().len(), 2);
    let row = &page_json["items"][0];
    assert_eq!(row["tenant"], json!("acme"));
    assert_eq!(row["exec_name"], json!("prog"));
    assert_eq!(row["reason"], json!("apre il varco"));
    assert!(row["args"].as_str().unwrap().contains("--varco"), "{row}");
    // Il conteggio resta quello delle sole richieste in attesa su ogni scheda.
    let approved = list(&fx, "approved").await;
    assert_eq!(approved["pending"], json!(2));
    assert_eq!(approved["items"], json!([]));
    // La pagina porta il Badge del numero in attesa.
    let html = page(&fx, "/platform/admin/script-approvals", Some(&fx.platform)).await;
    assert_eq!(html.status, StatusCode::OK, "{}", html.body);
    assert!(
        html.body.contains("data-name=\"PendingBadge\""),
        "{}",
        html.body
    );
    assert!(
        html.body.contains(&texts::pending_badge(2)),
        "{}",
        html.body
    );
    // Dopo una decisione scende.
    let id = page_json["items"][0]["id"].as_str().unwrap().to_string();
    let reply = call(
        &fx,
        "platform_script_refuse",
        &form(&[("id", &id), ("note", "no")]),
        Some(&fx.platform),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(list(&fx, "pending").await["pending"], json!(1));
    // Rifiutate e revocate stanno nella stessa scheda.
    let refused = list(&fx, "refused").await;
    assert_eq!(refused["items"].as_array().unwrap().len(), 1, "{refused}");
    assert_eq!(refused["items"][0]["status"], json!("refused"));
}

#[tokio::test]
async fn approve_button_disabled_with_failed_check() {
    let fx = fixture().await;
    script(&fx, "rotto", "/usr/bin/yggdrasil-programma-che-non-esiste").await;
    let id = only_pending(&fx).await;
    let broken = detail(&fx, &id).await;
    assert_eq!(broken.approval.status, ApprovalStatus::Pending);
    assert!(broken.code_current);
    assert!(broken.checks.iter().any(|check| !check.ok), "{broken:?}");
    assert!(!texts::approve_enabled(&broken));
    // Anche il server rifiuta: 409 con il nostro testo, mai quello del
    // sistema.
    let reply = call(
        &fx,
        "platform_script_approve",
        &form(&[("id", &id), ("note", "")]),
        Some(&fx.platform),
    )
    .await;
    assert_eq!(reply.status, StatusCode::CONFLICT, "{}", reply.body);
    assert_eq!(reply.message(), texts::PROGRAM_INVALID);
    assert!(is_manage_message(&reply.message()));
    assert_eq!(
        detail(&fx, &id).await.approval.status,
        ApprovalStatus::Pending
    );

    // Con tutti i controlli verdi e il codice corrente si può approvare.
    let fx2 = fixture().await;
    script(&fx2, "apri", "/usr/bin/echo").await;
    let id = only_pending(&fx2).await;
    let good = detail(&fx2, &id).await;
    assert!(good.checks.iter().all(|check| check.ok), "{good:?}");
    assert!(texts::approve_enabled(&good));
    // Senza il codice corrente spenta anche con i controlli verdi.
    let mut stale = good.clone();
    stale.code_current = false;
    stale.code = None;
    assert!(!texts::approve_enabled(&stale));
    // Un record già deciso non si approva da qui.
    let mut decided = good;
    decided.approval.status = ApprovalStatus::Approved;
    assert!(!texts::approve_enabled(&decided));
}

#[tokio::test]
async fn detail_shows_both_hashes() {
    let fx = fixture().await;
    script(&fx, "apri", "/usr/bin/echo").await;
    let id = only_pending(&fx).await;
    // Il codice completo e l'impronta di adesso; ancora nessuna approvata.
    let before = detail(&fx, &id).await;
    assert_eq!(before.code.as_deref(), Some(CODE));
    assert!(before.approval.program.is_none());
    let now = before.current.clone().expect("impronta attuale");
    assert_eq!(now.sha256, hex_of("/usr/bin/echo"));
    assert_eq!(texts::hash_pair(&before), (None, Some(now.sha256.clone())));
    let reply = call(
        &fx,
        "platform_script_approve",
        &form(&[("id", &id), ("note", "controllato")]),
        Some(&fx.platform),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let after = detail(&fx, &id).await;
    assert_eq!(after.approval.status, ApprovalStatus::Approved);
    assert_eq!(after.approval.note.as_deref(), Some("controllato"));
    let approved = after.approval.program.clone().expect("programma approvato");
    assert_eq!(approved.sha256_at_approval, hex_of("/usr/bin/echo"));
    // Le due impronte affiancate: la stessa finché il file non cambia.
    let (at_approval, current) = texts::hash_pair(&after);
    assert_eq!(at_approval, Some(approved.sha256_at_approval));
    assert_eq!(current, Some(hex_of("/usr/bin/echo")));
    // L'elenco delle approvate lo mostra; il tenant legge stato e nota.
    let approved_list = list(&fx, "approved").await;
    assert_eq!(approved_list["items"].as_array().unwrap().len(), 1);
    assert_eq!(list(&fx, "pending").await["pending"], json!(0));
}

#[tokio::test]
async fn code_not_current_hides_code_and_blocks_approval() {
    let fx = fixture().await;
    let script_id = script(&fx, "apri", "/usr/bin/echo").await;
    let id = only_pending(&fx).await;
    // Il tenant cambia il codice dopo la richiesta.
    let patch = json!({"code": "function main(vars) { return {}; }"});
    let reply = call(
        &fx,
        "ui_script_update",
        &form(&[
            ("tenant", "acme"),
            ("id", &script_id),
            ("payload", &patch.to_string()),
        ]),
        Some(&fx.tenant),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let stale = detail(&fx, &id).await;
    assert!(!stale.code_current);
    assert_eq!(stale.code, None);
    assert_eq!(stale.approval.status, ApprovalStatus::Superseded);
    assert!(!texts::approve_enabled(&stale));
    let reply = call(
        &fx,
        "platform_script_approve",
        &form(&[("id", &id), ("note", "")]),
        Some(&fx.platform),
    )
    .await;
    assert_eq!(reply.status, StatusCode::CONFLICT, "{}", reply.body);
    assert!(is_manage_message(&reply.message()), "{}", reply.body);
}

#[tokio::test]
async fn refuse_needs_note() {
    let fx = fixture().await;
    script(&fx, "apri", "/usr/bin/echo").await;
    let id = only_pending(&fx).await;
    assert!(!texts::refuse_note_ok(""));
    assert!(!texts::refuse_note_ok("   "));
    assert!(texts::refuse_note_ok("percorso sbagliato"));
    for note in ["", "   "] {
        let reply = call(
            &fx,
            "platform_script_refuse",
            &form(&[("id", &id), ("note", note)]),
            Some(&fx.platform),
        )
        .await;
        assert_eq!(
            reply.status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{}",
            reply.body
        );
        assert_eq!(reply.message(), texts::NOTE_REQUIRED);
        assert_eq!(reply.json()["field"], json!("note"));
        assert!(is_manage_message(&reply.message()));
    }
    assert_eq!(
        detail(&fx, &id).await.approval.status,
        ApprovalStatus::Pending
    );
    let reply = call(
        &fx,
        "platform_script_refuse",
        &form(&[("id", &id), ("note", "percorso sbagliato")]),
        Some(&fx.platform),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let refused = detail(&fx, &id).await;
    assert_eq!(refused.approval.status, ApprovalStatus::Refused);
    assert_eq!(refused.approval.note.as_deref(), Some("percorso sbagliato"));
    // Già deciso: un secondo rifiuto è il conflitto.
    let again = call(
        &fx,
        "platform_script_refuse",
        &form(&[("id", &id), ("note", "ancora")]),
        Some(&fx.platform),
    )
    .await;
    assert_eq!(again.status, StatusCode::CONFLICT, "{}", again.body);
    assert_eq!(again.message(), texts::NOT_PENDING);
}

#[tokio::test]
async fn approve_then_revoke() {
    let fx = fixture().await;
    script(&fx, "apri", "/usr/bin/echo").await;
    let id = only_pending(&fx).await;
    // Revocare chi non è approvato è il conflitto.
    let early = call(
        &fx,
        "platform_script_revoke",
        &form(&[("id", &id), ("note", "")]),
        Some(&fx.platform),
    )
    .await;
    assert_eq!(early.status, StatusCode::CONFLICT, "{}", early.body);
    let reply = call(
        &fx,
        "platform_script_approve",
        &form(&[("id", &id), ("note", "")]),
        Some(&fx.platform),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let reply = call(
        &fx,
        "platform_script_revoke",
        &form(&[("id", &id), ("note", "non serve più")]),
        Some(&fx.platform),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let revoked = detail(&fx, &id).await;
    assert_eq!(revoked.approval.status, ApprovalStatus::Revoked);
    let refused_tab = list(&fx, "refused").await;
    assert_eq!(refused_tab["items"][0]["status"], json!("revoked"));
    // Un identificatore che non esiste: 404 con il nostro testo.
    let missing = call(
        &fx,
        "platform_script_approval",
        &form(&[("id", "000000000000000000000000")]),
        Some(&fx.platform),
    )
    .await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND, "{}", missing.body);
    assert_eq!(missing.message(), texts::NOT_FOUND);
}

/// Il pannello non perde per strada il valore delle richieste: le
/// righe dell'elenco portano i soli testi del tenant (nome, percorso,
/// argomenti, motivo), mai il codice.
#[tokio::test]
async fn list_rows_carry_no_code() {
    let fx = fixture().await;
    script(&fx, "apri", "/usr/bin/echo").await;
    let page_json = list(&fx, "pending").await;
    assert!(
        !page_json.to_string().contains("function main"),
        "{page_json}"
    );
    assert_eq!(page_json["items"][0]["path"], json!("/usr/bin/echo"));
}

#[tokio::test]
async fn approval_detail_shows_language() {
    let fx = fixture().await;
    script(&fx, "apri", "/usr/bin/echo").await;
    let id = only_pending(&fx).await;
    // Il dettaglio porta il linguaggio dello script, con il codice.
    let mut current = detail(&fx, &id).await;
    assert_eq!(
        current.language,
        Some(yggdrasil_wire::scripts::Language::Javascript)
    );
    assert_eq!(texts::language_label(&current), Some("JavaScript"));
    current.language = Some(yggdrasil_wire::scripts::Language::Python);
    assert_eq!(texts::language_label(&current), Some("Python"));
    // Senza il codice corrente nessun `Badge`.
    current.code_current = false;
    assert_eq!(texts::language_label(&current), None);
}
