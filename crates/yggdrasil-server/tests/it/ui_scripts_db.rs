//! Pannello: database degli script (spec `2026-12-19-phase5-db-design.md`
//! §26; Task 11 del piano), dal router della UI con MongoDB:
//! - il `Select` dello schema della rete offre i quattro motori, con le
//!   porte predefinite nel suggerimento;
//! - la card «Database» con nome, segreto (solo quelli `database`) e host
//!   presi dalle righe di rete con lo schema di un database;
//! - sola lettura con una nota senza `Vault: Scrittura`;
//! - i problemi `db_*` in un `Alert` della card;
//! - il `Badge` «Database N» nell'elenco;
//! - la libreria `db` in breve per JavaScript e Python;
//! - la tabella delle operazioni `db` nel dettaglio dell'esecuzione, senza
//!   SQL né messaggio senza `PersonalData: Lettura`;
//! - la scheda «Database degli script» nella sicurezza della piattaforma.
//!
//! Gli script con permessi di database si scrivono direttamente nel
//! database del tenant: il salvataggio dal servizio arriva con il Task 4,
//! nell'altro worktree. Il valore di un segreto non compare mai.

use crate::common;
use crate::common::ui::{platform_cookie, signed_cookie};

use axum::http::{StatusCode, header};
use leptos::prelude::*;
use mongodb::bson::DateTime;
use mongodb::bson::oid::ObjectId;
use serde_json::{Value, json};
use std::net::IpAddr;
use std::sync::Arc;
use tower::ServiceExt;
use yggdrasil_acl::{GrantEntry, Level, Module, Role, assign_roles};
use yggdrasil_auth::session::{TENANT_SESSIONS_COLLECTION, create_session};
use yggdrasil_db::{TenantDocument, TenantSlug, TenantStatus};
use yggdrasil_heimdall::runs::{
    FlowRef, FlowRun, RunOutcome, ScriptDbRecord, ScriptRecord, StepRecord, StepResult, start_run,
};
use yggdrasil_heimdall::scripts::{ScriptDraft, create_script};
use yggdrasil_server::auth::SESSION_COOKIE_NAME;
use yggdrasil_server::scripts::db::own_mongo;
use yggdrasil_server::services::FlowSecretReferences;
use yggdrasil_server::{AppState, ClientAddr, ui};
use yggdrasil_ui::pages::scripts::ScriptEditor;
use yggdrasil_ui::scripts as texts;
use yggdrasil_ui::server::{ScriptEditorView, SecretChoice};
use yggdrasil_ui::webhooks as webhook_texts;
use yggdrasil_vault::store::StoredValue;
use yggdrasil_vault::{VAULT_MIGRATIONS, VAULT_SECRETS_COLLECTION, Vault};
use yggdrasil_wire::scripts::{
    DatabaseGrant, Language, NetworkGrant, SandboxView, Scheme, ScriptDetail, ScriptLimitsView,
};

/// Valore di un segreto `database`: mai in una risposta né in una pagina.
const SECRET_VALUE: &str = "postgres://crm:pw-SEGRETA-7731@db.example.com/crm";
const CODE: &str = "function main(vars) { return { vars: { moroso: \"no\" } }; }";
/// Testo SQL e messaggio del registro: nascosti senza `PersonalData`.
const SQL_TEXT: &str = "SELECT nome FROM clienti WHERE telefono = $1 -- 3331234567";
const DB_MESSAGE: &str = "relazione clienti-3331234567 inesistente";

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
    // Il client è `x-test-ip`, come lo metterebbe lo strato di `ClientAddr`
    // (le scritture della piattaforma lo vogliono).
    let router = ui::router(state.clone()).layer(axum::middleware::from_fn(
        |mut request: axum::extract::Request, next: axum::middleware::Next| async move {
            let client = request
                .headers()
                .get("x-test-ip")
                .and_then(|value| value.to_str().ok())
                .and_then(|value| value.parse::<IpAddr>().ok());
            if let Some(client) = client {
                request.extensions_mut().insert(ClientAddr(client));
            }
            next.run(request).await
        },
    ));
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
            .header("x-test-ip", "203.0.113.9")
            .body(axum::body::Body::from(body.to_string()))
            .unwrap(),
    )
    .await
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

/// Il corpo di una server function del tenant: `tenant` e le coppie.
fn form(pairs: &[(&str, &str)]) -> String {
    let mut body = "tenant=acme".to_string();
    for (name, value) in pairs {
        body.push_str(&format!("&{name}={}", encode(value)));
    }
    body
}

/// Il testo come lo scrive l'HTML: i caratteri speciali con le entità.
fn escaped(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#x27;")
}

/// Il testo c'è nell'HTML, scritto com'è o con le entità (testo e
/// attributi le usano in modo diverso).
fn has_text(html: &str, text: &str) -> bool {
    html.contains(text)
        || html.contains(&escaped(text))
        || html.contains(&text.replace('&', "&amp;").replace('<', "&lt;"))
        || html.contains(&escaped(text).replace("&#x27;", "&#39;"))
}

fn assert_text(html: &str, text: &str) {
    assert!(has_text(html, text), "{text}: {html}");
}

/// Il primo elemento con `data-name="{name}"`, fino alla fine dell'HTML.
fn from_marker<'a>(html: &'a str, name: &str) -> &'a str {
    let marker = format!("data-name=\"{name}\"");
    let at = html
        .find(&marker)
        .unwrap_or_else(|| panic!("{marker}: {html}"));
    &html[html[..at].rfind('<').unwrap_or(0)..]
}

/// Un segreto del portafoglio; restituisce l'id.
async fn secret(fx: &Fixture, cookie: &str, name: &str, kind: &str, value: &str) -> String {
    let reply = call(
        fx,
        "ui_vault_create",
        &form(&[
            ("name", name),
            ("kind", kind),
            ("description", ""),
            ("username", ""),
            ("value", value),
        ]),
        cookie,
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    reply.json()["id"].as_str().unwrap().to_string()
}

fn network(host: &str, scheme: Scheme) -> NetworkGrant {
    NetworkGrant {
        host: host.to_string(),
        scheme,
        port: None,
    }
}

/// Uno script scritto direttamente nel database del tenant (il servizio
/// rifiuta i permessi di database fino al Task 4).
async fn insert_script(
    fx: &Fixture,
    name: &str,
    language: Language,
    network: Vec<NetworkGrant>,
    databases: Vec<DatabaseGrant>,
) -> String {
    let code = match language {
        Language::Javascript => CODE.to_string(),
        Language::Python => "def main(vars):\n    return None\n".to_string(),
    };
    let draft = ScriptDraft {
        name: name.to_string(),
        description: "Legge l'anagrafe".to_string(),
        language,
        code,
        network,
        credentials: Vec::new(),
        exec: Vec::new(),
        databases,
        unchecked: false,
    };
    create_script(&db(&fx.state), &draft, "test")
        .await
        .unwrap()
        .id
        .to_hex()
}

/// Uno script con la rete `https://crm.example.com` e
/// `postgres://db.example.com` e il permesso di database `crm`.
async fn db_script(fx: &Fixture, secret_id: &str) -> String {
    insert_script(
        fx,
        "anagrafe",
        Language::Javascript,
        vec![
            network("crm.example.com", Scheme::Https),
            network("db.example.com", Scheme::Postgres),
        ],
        vec![DatabaseGrant {
            name: "crm".to_string(),
            secret_id: secret_id.to_string(),
            hosts: vec!["db.example.com".to_string()],
        }],
    )
    .await
}

#[tokio::test]
async fn network_select_has_db_schemes() {
    let fx = fixture().await;
    let admin = person(&fx.state, "admin", &["tenant-admin"]).await;
    let id = insert_script(
        &fx,
        "rete",
        Language::Javascript,
        vec![network("db.example.com", Scheme::Postgres)],
        Vec::new(),
    )
    .await;
    let html = page(&fx, &format!("/acme/admin/scripts/{id}"), &admin).await;
    assert_eq!(html.status, StatusCode::OK, "{}", html.body);
    let body = &html.body;
    let start = body
        .find("id=\"script-network-0-scheme\"")
        .unwrap_or_else(|| panic!("select dello schema: {body}"));
    let select = &body[start..start + body[start..].find("</select>").unwrap()];
    assert_eq!(select.matches("<option").count(), 6, "{select}");
    for (code, label) in texts::SCHEMES {
        assert!(
            select.contains(&format!("value=\"{code}\"")),
            "{code}: {select}"
        );
        assert_text(select, label);
    }
    for label in ["PostgreSQL", "MySQL/MariaDB", "SQL Server", "MongoDB"] {
        assert_text(select, label);
    }
    // Lo schema salvato resta scelto.
    let postgres = select.find("value=\"postgres\"").unwrap();
    let selected = select[postgres..].find('>').unwrap() + postgres;
    assert!(select[postgres..selected].contains("selected"), "{select}");
    // La porta proposta: nel segnaposto della riga e nel suggerimento.
    assert!(body.contains("placeholder=\"5432\""), "{body}");
    for port in ["5432", "3306", "1433", "27017"] {
        assert!(texts::FIELD_PORT_HINT.contains(port), "{port}");
    }
    assert_text(body, texts::FIELD_PORT_HINT);
    assert_eq!(texts::scheme_port(Scheme::Mssql), "1433");
}

#[tokio::test]
async fn database_card_rows() {
    let fx = fixture().await;
    let admin = person(&fx.state, "admin", &["tenant-admin"]).await;
    let database = secret(&fx, &admin, "anagrafe_pg", "database", SECRET_VALUE).await;
    let token = secret(&fx, &admin, "crm_token", "token", "token-SEGRETO-1").await;
    let id = db_script(&fx, &database).await;

    // Il dettaglio porta i permessi di database, senza valori.
    let got = call(&fx, "ui_script_get", &form(&[("id", &id)]), &admin).await;
    assert_eq!(got.status, StatusCode::OK, "{}", got.body);
    assert_eq!(
        got.json()["detail"]["databases"],
        json!([{"name": "crm", "secret_id": database, "hosts": ["db.example.com"]}])
    );
    assert!(!got.body.contains("pw-SEGRETA-7731"), "{}", got.body);

    let html = page(&fx, &format!("/acme/admin/scripts/{id}"), &admin).await;
    assert_eq!(html.status, StatusCode::OK, "{}", html.body);
    let body = &html.body;
    assert!(!body.contains("pw-SEGRETA-7731"), "{body}");
    assert!(!body.contains("token-SEGRETO-1"), "{body}");
    let card = from_marker(body, "DatabasesCard");
    assert_text(card, texts::DATABASES_TITLE);
    let row = from_marker(card, "DatabaseRow");
    // Nome nello script (il valore lo mette l'idratazione: qui il campo).
    assert!(row.contains("id=\"script-database-2-name\""), "{row}");
    assert_text(row, texts::FIELD_DATABASE_NAME_HINT);
    // Il segreto: solo quelli di tipo `database`, scelto quello salvato.
    let start = row.find("<select").unwrap();
    let select = &row[start..start + row[start..].find("</select>").unwrap()];
    assert!(
        select.contains(&format!("value=\"{database}\"")),
        "{select}"
    );
    assert!(select.contains("anagrafe_pg"), "{select}");
    assert!(!select.contains(&token), "{select}");
    assert!(!select.contains("crm_token"), "{select}");
    // Gli host: solo quelli di rete con lo schema di un database.
    let hosts_end = row.find("data-name=\"DatabaseHosts\"").unwrap();
    let hosts = &row[hosts_end..];
    let hosts = &hosts[..hosts.find("</div>").unwrap_or(hosts.len())];
    assert!(hosts.contains("db.example.com"), "{hosts}");
    assert!(!hosts.contains("crm.example.com"), "{hosts}");
    assert!(row.contains("aria-label=\"db.example.com\""), "{row}");
    assert!(!row.contains("aria-label=\"crm.example.com\""), "{row}");
    // Il consiglio sul replica set e il pulsante per aggiungere.
    assert_text(card, texts::REPLICA_SET_HINT);
    assert_text(card, texts::ADD_DATABASE);
    assert!(!body.contains(texts::DATABASES_READ_ONLY), "{body}");
}

#[tokio::test]
async fn database_card_read_only_without_vault_write() {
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
    let database = secret(&fx, &admin, "anagrafe_pg", "database", SECRET_VALUE).await;
    let id = db_script(&fx, &database).await;

    let got = call(&fx, "ui_script_get", &form(&[("id", &id)]), &author).await;
    assert_eq!(got.status, StatusCode::OK, "{}", got.body);
    assert_eq!(got.json()["can_use_secrets"], json!(false));
    let html = page(&fx, &format!("/acme/admin/scripts/{id}"), &author).await;
    assert_eq!(html.status, StatusCode::OK, "{}", html.body);
    let body = &html.body;
    assert!(!body.contains("pw-SEGRETA-7731"), "{body}");
    let card = from_marker(body, "DatabasesReadOnly");
    assert_text(card, texts::DATABASES_READ_ONLY);
    // Il permesso si legge col nome del segreto, senza controlli.
    assert_text(card, "crm: segreto anagrafe_pg, host db.example.com");
    assert!(!body.contains("data-name=\"DatabaseRow\""), "{body}");
    assert!(!body.contains("data-name=\"DatabasesCard\""), "{body}");
    // L'host citato dal database non si cambia; l'altro sì.
    let locked = from_marker(body, "NetworkRowReadOnly");
    assert!(locked.contains("postgres://db.example.com"), "{locked}");
    assert_text(&locked[..locked.find("</p>").unwrap()], texts::HOST_LOCKED);
    assert!(body.contains("id=\"script-network-0-scheme\""), "{body}");

    // Con `Vault: Scrittura` la nota non c'è.
    let html = page(&fx, &format!("/acme/admin/scripts/{id}"), &admin).await;
    assert!(
        !html.body.contains(texts::DATABASES_READ_ONLY),
        "{}",
        html.body
    );
}

fn sandbox() -> SandboxView {
    SandboxView {
        available: true,
        landlock_abi: Some(4),
        reason: None,
        checked_at: None,
        limits: ScriptLimitsView::default(),
    }
}

fn detail(problems: Vec<String>) -> ScriptDetail {
    ScriptDetail {
        id: "6760a1b2c3d4e5f607182930".to_string(),
        name: "anagrafe".to_string(),
        description: String::new(),
        language: Language::Javascript,
        code: CODE.to_string(),
        code_sha256: String::new(),
        revision: 1,
        network: vec![
            network("db.example.com", Scheme::Postgres),
            network("m1.example.com", Scheme::Mongodb),
        ],
        credentials: Vec::new(),
        exec: Vec::new(),
        databases: vec![
            DatabaseGrant {
                name: "crm".to_string(),
                secret_id: "6760a1b2c3d4e5f607182931".to_string(),
                hosts: vec!["db.example.com".to_string()],
            },
            DatabaseGrant {
                name: "erp".to_string(),
                secret_id: "6760a1b2c3d4e5f607182932".to_string(),
                hosts: vec!["m1.example.com".to_string()],
            },
        ],
        used_by: Vec::new(),
        problems,
        created_at: None,
        updated_at: None,
        updated_by: None,
    }
}

/// L'editor renderizzato con dati già pronti: i problemi `db_*` li calcola
/// il servizio (Task 4), qui arrivano come li darebbe il dettaglio.
fn render_editor(problems: Vec<String>, can_use_secrets: bool) -> String {
    let view = ScriptEditorView {
        detail: Some(detail(problems)),
        can_write: true,
        can_use_secrets,
        secrets: Some(vec![
            SecretChoice {
                id: "6760a1b2c3d4e5f607182931".to_string(),
                name: "anagrafe_pg".to_string(),
                kind: "database".to_string(),
            },
            SecretChoice {
                id: "6760a1b2c3d4e5f607182933".to_string(),
                name: "crm_token".to_string(),
                kind: "token".to_string(),
            },
        ]),
        sandbox: sandbox(),
    };
    yggdrasil_ui::render_ssr(move || {
        view! { <ScriptEditor view=view tenant="acme".to_string() tab="permessi" notice=None /> }
            .to_html()
    })
}

#[tokio::test]
async fn database_card_shows_problems() {
    let problems = vec![
        "db_secret_missing:crm".to_string(),
        "db_secret_invalid:erp".to_string(),
        "db_host_not_granted:crm".to_string(),
        "secret_missing:altro".to_string(),
    ];
    for can_use_secrets in [true, false] {
        let html = render_editor(problems.clone(), can_use_secrets);
        let name = if can_use_secrets {
            "DatabasesCard"
        } else {
            "DatabasesReadOnly"
        };
        let card = from_marker(&html, name);
        let alert = from_marker(card, "DatabaseProblems");
        assert!(alert.contains("role=\"alert\""), "{alert}");
        for problem in &problems[..3] {
            assert_text(alert, &texts::problem_label(problem));
        }
        // Una segnalazione che non è di un database resta fuori dalla card.
        let alert_end = alert.find("</ul>").unwrap();
        assert!(
            !has_text(
                &alert[..alert_end],
                &texts::problem_label("secret_missing:altro")
            ),
            "{alert}"
        );
    }
    assert_eq!(
        texts::problem_label("db_host_not_granted:crm"),
        "Il database «crm»: un host della stringa di connessione non è fra gli host del permesso."
    );
    // Senza problemi l'avviso della card non c'è.
    let html = render_editor(Vec::new(), true);
    assert!(!html.contains("DatabaseProblems"), "{html}");
    // I segreti proposti sono solo quelli di tipo `database`.
    let card = from_marker(&html, "DatabasesCard");
    assert!(card.contains("anagrafe_pg"), "{card}");
    let end = card
        .find("data-name=\"ProgramsCard\"")
        .unwrap_or(card.len());
    assert!(!card[..end].contains("crm_token"), "{card}");
}

/// I problemi `db_*` dal servizio fino alla pagina, passando dal router:
/// un segreto cancellato, un valore non valido scritto direttamente nel
/// database del tenant e un host della stringa fuori dal permesso.
#[tokio::test]
async fn database_problems_from_the_router() {
    let fx = fixture().await;
    let admin = person(&fx.state, "admin", &["tenant-admin"]).await;
    let grant = |secret_id: &str| DatabaseGrant {
        name: "crm".to_string(),
        secret_id: secret_id.to_string(),
        hosts: vec!["db.example.com".to_string()],
    };
    let rete = || vec![network("db.example.com", Scheme::Postgres)];

    // Segreto cancellato: l'id non c'è più nel portafoglio.
    let missing = insert_script(
        &fx,
        "sparito",
        Language::Javascript,
        rete(),
        vec![grant("6760a1b2c3d4e5f6071829ff")],
    )
    .await;

    // Valore non valido salvato senza passare dal servizio.
    let invalid_secret = secret(&fx, &admin, "rotto_pg", "database", SECRET_VALUE).await;
    let sealed = fx
        .state
        .vault
        .seal("acme", &invalid_secret, b"non-una-stringa")
        .unwrap();
    let stored = mongodb::bson::to_bson(&StoredValue::from_sealed(&sealed)).unwrap();
    db(&fx.state)
        .collection::<mongodb::bson::Document>(VAULT_SECRETS_COLLECTION)
        .update_one(
            mongodb::bson::doc! {"_id": ObjectId::parse_str(&invalid_secret).unwrap()},
            mongodb::bson::doc! {"$set": {"value": stored}},
        )
        .await
        .unwrap();
    let invalid = insert_script(
        &fx,
        "rotto",
        Language::Javascript,
        rete(),
        vec![grant(&invalid_secret)],
    )
    .await;

    // L'host della stringa non è fra gli host del permesso.
    let other_secret = secret(
        &fx,
        &admin,
        "altro_pg",
        "database",
        "postgres://crm:pw-SEGRETA-7731@altro.example.com/crm",
    )
    .await;
    let other = insert_script(
        &fx,
        "altrove",
        Language::Javascript,
        rete(),
        vec![grant(&other_secret)],
    )
    .await;

    for (id, problem) in [
        (missing, "db_secret_missing:crm"),
        (invalid, "db_secret_invalid:crm"),
        (other, "db_host_not_granted:crm"),
    ] {
        let html = page(&fx, &format!("/acme/admin/scripts/{id}"), &admin).await;
        assert_eq!(html.status, StatusCode::OK, "{}", html.body);
        assert!(!html.body.contains("pw-SEGRETA-7731"), "{}", html.body);
        let card = from_marker(&html.body, "DatabasesCard");
        let alert = from_marker(card, "DatabaseProblems");
        assert!(alert.contains("role=\"alert\""), "{alert}");
        let alert = &alert[..alert.find("</ul>").unwrap()];
        assert_text(alert, &texts::problem_label(problem));
        for other in [
            "db_secret_missing:crm",
            "db_secret_invalid:crm",
            "db_host_not_granted:crm",
        ] {
            if other != problem {
                assert!(
                    !has_text(alert, &texts::problem_label(other)),
                    "{other}: {alert}"
                );
            }
        }
    }
}

#[tokio::test]
async fn list_shows_database_badge() {
    let fx = fixture().await;
    let admin = person(&fx.state, "admin", &["tenant-admin"]).await;
    let grant = |name: &str| DatabaseGrant {
        name: name.to_string(),
        secret_id: "6760a1b2c3d4e5f607182931".to_string(),
        hosts: vec!["db.example.com".to_string()],
    };
    insert_script(
        &fx,
        "anagrafe",
        Language::Javascript,
        vec![network("db.example.com", Scheme::Postgres)],
        vec![grant("crm"), grant("erp")],
    )
    .await;
    insert_script(&fx, "senza", Language::Javascript, Vec::new(), Vec::new()).await;
    let list = call(&fx, "ui_scripts_list", &form(&[("after", "")]), &admin).await;
    assert_eq!(list.status, StatusCode::OK, "{}", list.body);
    let items = list.json()["items"].clone();
    assert_eq!(items[0]["name"], json!("anagrafe"));
    assert_eq!(items[0]["database_count"], json!(2));
    assert_eq!(items[1]["database_count"], json!(0));
    let html = page(&fx, "/acme/admin/scripts", &admin).await;
    assert_eq!(html.status, StatusCode::OK, "{}", html.body);
    assert_eq!(texts::databases_badge(2), "Database 2");
    assert!(
        html.body
            .contains(&format!(">{}</", texts::databases_badge(2))),
        "{}",
        html.body
    );
    assert!(
        html.body
            .contains(&format!(">{}</", texts::databases_badge(0))),
        "{}",
        html.body
    );
}

#[tokio::test]
async fn library_card_documents_db() {
    let fx = fixture().await;
    let admin = person(&fx.state, "admin", &["tenant-admin"]).await;
    let common = [
        texts::DB_PLACEHOLDERS,
        texts::DB_QUERY_READ_ONLY,
        texts::DB_NO_INTERPOLATION,
        texts::REPLICA_SET_HINT,
        texts::DB_TYPES_TITLE,
        texts::DB_TYPES_NOTE,
    ];
    for (language, name) in [
        (Language::Javascript, "in_js"),
        (Language::Python, "in_python"),
    ] {
        let id = insert_script(&fx, name, language, Vec::new(), Vec::new()).await;
        let html = page(&fx, &format!("/acme/admin/scripts/{id}"), &admin).await;
        assert_eq!(html.status, StatusCode::OK, "{}", html.body);
        let library = from_marker(&html.body, "LibraryDb");
        let (lines, example, other): (&[&str], &str, &str) = match language {
            Language::Javascript => (
                &texts::DB_LIBRARY,
                texts::DB_EXAMPLE_JAVASCRIPT,
                texts::PYTHON_DB_LIBRARY[0],
            ),
            Language::Python => (
                &texts::PYTHON_DB_LIBRARY,
                texts::DB_EXAMPLE_PYTHON,
                texts::DB_LIBRARY[0],
            ),
        };
        for line in lines.iter().chain(common.iter()) {
            assert_text(library, line);
        }
        for line in texts::DB_TYPES {
            assert_text(library, line);
        }
        // L'esempio della §16.2, nel linguaggio dello script.
        for example_line in example.lines().filter(|line| !line.trim().is_empty()) {
            assert_text(library, example_line);
        }
        assert!(!has_text(&html.body, other), "{other}");
        // I segnaposto dei quattro motori.
        for placeholder in ["$1", "?", "@P1"] {
            assert!(
                texts::DB_PLACEHOLDERS.contains(placeholder),
                "{placeholder}"
            );
        }
    }
    assert!(texts::DB_EXAMPLE_JAVASCRIPT.contains("db.query(\"crm\""));
    assert!(texts::DB_EXAMPLE_PYTHON.contains("max_rows=1"));
}

fn db_record(sql: Option<&str>, message: Option<&str>) -> Vec<ScriptDbRecord> {
    vec![
        ScriptDbRecord {
            grant: "crm".to_string(),
            engine: "postgres".to_string(),
            op: "query".to_string(),
            verb: "SELECT".to_string(),
            sha: "0123456789ab".to_string(),
            sql: sql.map(str::to_string),
            params: 1,
            rows: Some(1),
            affected: None,
            count: None,
            truncated: false,
            bytes: 64,
            duration_ms: 12,
            error: None,
            message: None,
        },
        ScriptDbRecord {
            grant: "crm".to_string(),
            engine: "postgres".to_string(),
            op: "execute".to_string(),
            verb: "INSERT".to_string(),
            sha: "abcdef012345".to_string(),
            sql: sql.map(str::to_string),
            params: 1,
            rows: None,
            affected: None,
            count: None,
            truncated: false,
            bytes: 0,
            duration_ms: 7,
            error: Some("database".to_string()),
            message: message.map(str::to_string),
        },
    ]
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
                name: "anagrafe".to_string(),
                revision: 1,
                language: Language::Javascript,
                sha: "0123456789ab".to_string(),
                http: Vec::new(),
                exec: Vec::new(),
                logs: Vec::new(),
                error: None,
                db: db_record(Some(SQL_TEXT), Some(DB_MESSAGE)),
            }),
        }],
        fallback: false,
    }
}

#[tokio::test]
async fn run_detail_shows_db_table() {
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
    let script_id = insert_script(
        &fx,
        "anagrafe",
        Language::Javascript,
        Vec::new(),
        Vec::new(),
    )
    .await;
    let actuator = call(
        &fx,
        "ui_actuator_create",
        &form(&[("number", "600"), ("name", "cancello"), ("description", "")]),
        &admin,
    )
    .await;
    assert_eq!(actuator.status, StatusCode::OK, "{}", actuator.body);
    let actuator_id = actuator.json()["id"].as_str().unwrap().to_string();
    let run = run_doc(&actuator_id, &script_id);
    start_run(&db(&fx.state), &run).await.unwrap();
    let run_id = run.id.to_hex();

    // Senza `PersonalData: Lettura`: niente SQL né messaggio.
    let detail = call(
        &fx,
        "ui_actuator_run",
        &form(&[("id", &actuator_id), ("run_id", &run_id)]),
        &technician,
    )
    .await;
    assert_eq!(detail.status, StatusCode::OK, "{}", detail.body);
    for hidden in [SQL_TEXT, DB_MESSAGE] {
        assert!(!detail.body.contains(hidden), "{hidden}: {}", detail.body);
    }
    let ops = &detail.json()["run"]["steps"][0]["script"]["db"];
    assert_eq!(ops[0]["grant"], json!("crm"));
    assert_eq!(ops[0]["op"], json!("query"));
    assert_eq!(ops[0]["rows"], json!(1));
    assert_eq!(ops[0]["sql"], Value::Null);
    assert_eq!(ops[1]["error"], json!("database"));
    assert_eq!(ops[1]["message"], Value::Null);
    let uri = format!("/acme/admin/actuators/{actuator_id}?scheda=esecuzioni&esecuzione={run_id}");
    let html = page(&fx, &uri, &technician).await;
    assert_eq!(html.status, StatusCode::OK, "{}", html.body);
    let table = from_marker(&html.body, "ScriptDbOps");
    for needle in [
        texts::RUN_DB,
        texts::COL_DB_GRANT,
        texts::COL_DB_OPERATION,
        texts::COL_DB_RESULT,
        "crm",
        "PostgreSQL",
        "query SELECT",
        "execute INSERT",
        &texts::db_result_label(&yggdrasil_wire::actuators::ScriptDbRow {
            grant: "crm".to_string(),
            engine: "postgres".to_string(),
            op: "query".to_string(),
            verb: "SELECT".to_string(),
            sha: "0123456789ab".to_string(),
            sql: None,
            params: 1,
            rows: Some(1),
            affected: None,
            count: None,
            truncated: false,
            bytes: 64,
            duration_ms: 12,
            error: None,
            message: None,
        }),
        texts::RUN_DB_HIDDEN,
    ] {
        assert_text(table, needle);
    }
    for hidden in [SQL_TEXT, DB_MESSAGE] {
        assert!(!has_text(&html.body, hidden), "{hidden}: {}", html.body);
    }

    // Con `PersonalData: Lettura`: testo SQL e messaggio.
    let html = page(&fx, &uri, &auditor).await;
    assert_eq!(html.status, StatusCode::OK, "{}", html.body);
    let table = from_marker(&html.body, "ScriptDbOps");
    for needle in [SQL_TEXT, DB_MESSAGE] {
        assert_text(table, needle);
    }
    assert!(!has_text(table, texts::RUN_DB_HIDDEN), "{table}");
}

#[tokio::test]
async fn platform_security_has_script_db_tab() {
    let fx = fixture().await;
    // MongoDB del centralino risolto (vuoto): senza, la lista non accetta
    // voci.
    own_mongo::set(&fx.state.scripts, Vec::new());
    let platform = platform_cookie(&fx.state).await;
    let reply = page(&fx, "/platform/admin/security?scheda=database", &platform).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let html = &reply.body;
    // La scheda è subito dopo «Reti» (dove stanno le reti dei webhook).
    let reti = html.find(">Reti<").unwrap_or_else(|| panic!("{html}"));
    let database = html
        .find(&format!(">{}<", webhook_texts::DB_NETWORKS_TAB))
        .unwrap_or_else(|| panic!("{html}"));
    let blocchi = html.find(">Blocchi<").unwrap_or_else(|| panic!("{html}"));
    assert!(reti < database && database < blocchi, "{html}");
    let section = from_marker(html, "ScriptDbNetworks");
    assert_text(section, webhook_texts::DB_NETWORKS_DESCRIPTION);
    assert!(webhook_texts::DB_NETWORKS_DESCRIPTION.contains("webhook"));
    assert!(webhook_texts::DB_NETWORKS_DESCRIPTION.contains("MongoDB del centralino"));
    assert_text(section, webhook_texts::NO_DB_NETWORKS);
    assert_text(section, webhook_texts::FIELD_DB_PORTS);

    // Con una voce: la riga con rete, porte e tenant, e la conferma della
    // rimozione che ripete rete e porte.
    let saved = call(
        &fx,
        "ui_set_script_db_networks",
        &format!("networks={}", encode("10.20.0.0/24 5432,1433=acme")),
        &platform,
    )
    .await;
    assert_eq!(saved.status, StatusCode::OK, "{}", saved.body);
    let reply = page(&fx, "/platform/admin/security?scheda=database", &platform).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let section = from_marker(&reply.body, "ScriptDbNetworks");
    for needle in ["10.20.0.0/24", "5432, 1433", "acme"] {
        assert_text(section, needle);
    }
    assert_text(
        section,
        &webhook_texts::db_network_remove_title("10.20.0.0/24", &[5432, 1433]),
    );
    assert_eq!(
        webhook_texts::db_network_confirm_title("127.0.0.1/32", &[3306]),
        "Ammettere 127.0.0.1/32 sulle porte 3306?"
    );
    // L'avviso dopo il salvataggio.
    let reply = page(
        &fx,
        "/platform/admin/security?scheda=database&esito=reti_database",
        &platform,
    )
    .await;
    assert_text(&reply.body, webhook_texts::DB_NETWORKS_SAVED);
}
