//! REST dei contatti personali (`personal::rest`), legame utente-interno,
//! pulizia e atterraggio del login: ogni utente vede solo i propri dati
//! (anche amministratori e breakglass), un id altrui risponde come uno
//! inesistente, le scritture personali non rigenerano la configurazione, il
//! legame sì, e log e audit non portano mai dati dei contatti. Con
//! MongoDB: sotto `flock`.

use crate::common;

use axum::Router;
use axum::http::{HeaderMap, StatusCode};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use tower::ServiceExt;
use yggdrasil_acl::{GrantEntry, Level, Module, Role, assign_roles};
use yggdrasil_db::{TenantDocument, TenantSlug, TenantStatus};
use yggdrasil_server::services::{audit, cdr, personal_contacts};
use yggdrasil_server::{AppState, TenantContext};
use yggdrasil_telephony::contacts::{ContactStore, PersonalSettings, save_personal_settings};

const JSON: &str = "application/json";
const CSV: &str = "text/csv";

async fn state(mongo: &common::TestMongo, config_dir: &std::path::Path) -> AppState {
    AppState {
        contacts_lookup: Default::default(),
        tftp: Default::default(),
        mongo: Arc::new(
            yggdrasil_db::MongoContext::connect(&mongo.uri)
                .await
                .unwrap(),
        ),
        key: common::test_cookie_key(),
        shutdown: tokio_util::sync::CancellationToken::new(),
        asterisk_reload: Arc::new(tokio::sync::Notify::new()),
        asterisk_status: yggdrasil_asterisk_supervisor::status_channel().1,
        active_calls: tokio::sync::watch::channel(yggdrasil_ari::ActiveCalls::Unavailable).1,
        ari: None,
        hotdesk: Default::default(),
        services: Default::default(),
        security: Default::default(),
        backup: Default::default(),
        asterisk_config_dir: config_dir.to_path_buf(),
        asterisk_data_dir: config_dir.to_path_buf(),
        asterisk_control: yggdrasil_asterisk_supervisor::control_channel().0,
        sip_tls: Default::default(),
        provisioning: Default::default(),
    }
}

async fn setup_tenant(state: &AppState, tenant: &str) {
    state
        .mongo
        .control()
        .collection::<TenantDocument>("tenants")
        .insert_one(TenantDocument {
            slug: tenant.to_string(),
            display_name: tenant.to_string(),
            status: TenantStatus::Active,
            created_at: mongodb::bson::DateTime::now(),
        })
        .await
        .unwrap();
    let slug = TenantSlug::parse(tenant).unwrap();
    yggdrasil_db::apply_pending(
        &state.mongo.tenant(&slug),
        &yggdrasil_telephony::TELEPHONY_MIGRATIONS,
    )
    .await
    .unwrap();
}

struct Person {
    id: String,
    cookie: String,
}

/// Un utente vero del tenant (in `users`), con i permessi di modulo dati e
/// una sessione.
async fn add_user(
    state: &AppState,
    tenant: &str,
    username: &str,
    grants: &[(Module, Level)],
) -> Person {
    let slug = TenantSlug::parse(tenant).unwrap();
    let db = state.mongo.tenant(&slug);
    let user = yggdrasil_auth::user::create_user(
        &db,
        &format!("Nome di {username}"),
        username,
        None,
        "password123",
    )
    .await
    .unwrap();
    if !grants.is_empty() {
        let role = format!("role-{username}");
        db.collection::<Role>("roles")
            .insert_one(Role {
                slug: role.clone(),
                name: role.clone(),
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
        assign_roles(&state.mongo, &slug, &user.user_id, vec![role])
            .await
            .unwrap();
    }
    let session = yggdrasil_auth::session::create_session(
        &db,
        yggdrasil_auth::session::TENANT_SESSIONS_COLLECTION,
        &user.user_id,
        std::time::Duration::from_secs(3600),
    )
    .await
    .unwrap();
    let jar = axum_extra::extract::cookie::SignedCookieJar::new(state.key.clone()).add(
        axum_extra::extract::cookie::Cookie::new(
            yggdrasil_server::auth::SESSION_COOKIE_NAME,
            session.token,
        ),
    );
    use axum::response::IntoResponse;
    let cookie = jar
        .into_response()
        .headers()
        .get(axum::http::header::SET_COOKIE)
        .unwrap()
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string();
    Person {
        id: user.user_id,
        cookie,
    }
}

fn tenant(state: &AppState, slug: &str) -> TenantContext {
    let slug = TenantSlug::parse(slug).unwrap();
    let db = state.mongo.tenant(&slug);
    TenantContext { slug, db }
}

struct Reply {
    status: StatusCode,
    headers: HeaderMap,
    bytes: Vec<u8>,
}

impl Reply {
    fn text(&self) -> String {
        String::from_utf8_lossy(&self.bytes).to_string()
    }
    fn json(&self) -> Value {
        serde_json::from_slice(&self.bytes).unwrap_or(Value::Null)
    }
}

async fn send_raw(
    router: &Router,
    method: &str,
    uri: &str,
    cookie: &str,
    body: Option<(&str, Vec<u8>)>,
) -> Reply {
    let request = axum::http::Request::builder()
        .method(method)
        .uri(uri)
        .header(axum::http::header::COOKIE, cookie);
    let request = match body {
        Some((content_type, body)) => request
            .header(axum::http::header::CONTENT_TYPE, content_type)
            .body(axum::body::Body::from(body)),
        None => request.body(axum::body::Body::empty()),
    }
    .unwrap();
    let response = router.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let headers = response.headers().clone();
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap()
        .to_vec();
    Reply {
        status,
        headers,
        bytes,
    }
}

async fn send(
    router: &Router,
    method: &str,
    uri: &str,
    cookie: &str,
    body: Option<Value>,
) -> Reply {
    send_raw(
        router,
        method,
        uri,
        cookie,
        body.map(|b| (JSON, b.to_string().into_bytes())),
    )
    .await
}

/// Vero se la configurazione è stata rigenerata e ricaricata.
async fn reloaded(state: &AppState) -> bool {
    tokio::time::timeout(
        std::time::Duration::from_millis(200),
        state.asterisk_reload.notified(),
    )
    .await
    .is_ok()
}

struct Fixture {
    _mongo: common::TestMongo,
    _tmp: tempfile::TempDir,
    state: AppState,
    me: Router,
    shared: Router,
    extensions: Router,
    ctx: TenantContext,
}

async fn fixture() -> Fixture {
    let tmp = tempfile::tempdir().unwrap();
    let mongo = common::start().await;
    let state = state(&mongo, tmp.path()).await;
    setup_tenant(&state, "acme").await;
    let ctx = tenant(&state, "acme");
    Fixture {
        _mongo: mongo,
        _tmp: tmp,
        me: yggdrasil_server::personal::rest::router(state.clone()),
        shared: yggdrasil_server::contacts::rest::router(state.clone()),
        extensions: yggdrasil_server::extensions::router(state.clone()),
        state,
        ctx,
    }
}

fn mario() -> Value {
    json!({
        "first_name": "Mario", "last_name": "Rossi", "company": "ACME",
        "email": "mario@acme.it", "notes": "cliente storico",
        "numbers": [{"type": "ufficio", "number": "02 1234 5678"},
                    {"type": "cellulare", "number": "+39 333 1234567"}],
    })
}

async fn create(fx: &Fixture, who: &Person, body: Value) -> Reply {
    send(&fx.me, "POST", "/acme/me/contacts", &who.cookie, Some(body)).await
}

async fn create_id(fx: &Fixture, who: &Person, body: Value) -> String {
    let reply = create(fx, who, body).await;
    assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.text());
    reply.json()["id"].as_str().unwrap().to_string()
}

async fn import(fx: &Fixture, who: &Person, query: &str, body: Vec<u8>) -> Reply {
    send_raw(
        &fx.me,
        "POST",
        &format!("/acme/me/contacts/import?{query}"),
        &who.cookie,
        Some((CSV, body)),
    )
    .await
}

fn admin_grants() -> Vec<(Module, Level)> {
    vec![
        (Module::Contacts, Level::Scrittura),
        (Module::Extensions, Level::Scrittura),
        (Module::PersonalData, Level::Scrittura),
        (Module::Stato, Level::Scrittura),
        (Module::Cdr, Level::Scrittura),
    ]
}

#[tokio::test]
async fn self_routes_work_without_any_module() {
    let fx = fixture().await;
    let nobody = add_user(&fx.state, "acme", "senza-ruoli", &[]).await;
    assert_eq!(
        send(&fx.me, "GET", "/acme/me", &nobody.cookie, None)
            .await
            .status,
        StatusCode::OK
    );
    let id = create_id(&fx, &nobody, mario()).await;
    for (method, uri) in [
        ("GET", "/acme/me/contacts".to_string()),
        ("GET", format!("/acme/me/contacts/{id}")),
        ("GET", "/acme/me/contacts/lookup?number=0212345678".into()),
        ("GET", "/acme/me/contacts/export".to_string()),
    ] {
        let reply = send(&fx.me, method, &uri, &nobody.cookie, None).await;
        assert_eq!(reply.status, StatusCode::OK, "{uri}");
    }
    let put = send(
        &fx.me,
        "PUT",
        "/acme/me/settings",
        &nobody.cookie,
        Some(json!({"caller_name": false})),
    )
    .await;
    assert_eq!(put.status, StatusCode::OK);
}

#[tokio::test]
async fn other_users_contact_is_404_like_missing() {
    let fx = fixture().await;
    let alice = add_user(&fx.state, "acme", "alice", &[]).await;
    let bob = add_user(&fx.state, "acme", "bob", &[]).await;
    let id = create_id(&fx, &alice, mario()).await;
    let missing = mongodb::bson::oid::ObjectId::new().to_hex();
    let uri = |id: &str| format!("/acme/me/contacts/{id}");
    for method in ["GET", "PUT", "DELETE"] {
        let body = (method == "PUT").then(|| json!({"company": "X"}));
        let foreign = send(&fx.me, method, &uri(&id), &bob.cookie, body.clone()).await;
        let absent = send(&fx.me, method, &uri(&missing), &bob.cookie, body.clone()).await;
        let malformed = send(&fx.me, method, &uri("zzz"), &bob.cookie, body).await;
        assert_eq!(foreign.status, StatusCode::NOT_FOUND, "{method}");
        assert_eq!(foreign.status, absent.status, "{method}");
        assert_eq!(foreign.bytes, absent.bytes, "{method}");
        assert_eq!(foreign.status, malformed.status, "{method}");
        assert_eq!(foreign.bytes, malformed.bytes, "{method}");
    }
    // Il contatto di Alice è intatto.
    let still = send(&fx.me, "GET", &uri(&id), &alice.cookie, None).await;
    assert_eq!(still.status, StatusCode::OK);
    assert_eq!(still.json()["company"], "ACME");
}

#[tokio::test]
async fn owner_in_body_or_query_is_ignored() {
    let fx = fixture().await;
    let alice = add_user(&fx.state, "acme", "alice", &[]).await;
    let bob = add_user(&fx.state, "acme", "bob", &[]).await;
    create_id(&fx, &alice, mario()).await;
    let mut body = mario();
    body["owner"] = json!(alice.id);
    body["first_name"] = json!("Bruno");
    let reply = send(
        &fx.me,
        "POST",
        &format!("/acme/me/contacts?owner={}", alice.id),
        &bob.cookie,
        Some(body),
    )
    .await;
    assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.text());
    let list = send(
        &fx.me,
        "GET",
        &format!("/acme/me/contacts?owner={}", alice.id),
        &bob.cookie,
        None,
    )
    .await;
    assert_eq!(list.json()["total"], 1);
    assert_eq!(list.json()["items"][0]["first_name"], "Bruno");
    let alices = send(&fx.me, "GET", "/acme/me/contacts", &alice.cookie, None).await;
    assert_eq!(alices.json()["total"], 1);
    assert_eq!(alices.json()["items"][0]["first_name"], "Mario");
    // Il documento porta il proprietario della sessione.
    let store = ContactStore::personal(&fx.ctx.db, &bob.id);
    assert_eq!(store.count().await.unwrap(), 1);
}

#[tokio::test]
async fn admin_cannot_reach_personal_contacts() {
    let fx = fixture().await;
    let alice = add_user(&fx.state, "acme", "alice", &[]).await;
    let id = create_id(&fx, &alice, mario()).await;
    let tenant_admin = add_user(&fx.state, "acme", "tenant-admin", &admin_grants()).await;
    let privacy_admin = add_user(
        &fx.state,
        "acme",
        "privacy-admin",
        &[(Module::PersonalData, Level::Scrittura)],
    )
    .await;
    let glass = add_user(&fx.state, "acme", "glass", &[]).await;
    yggdrasil_acl::activate_breakglass(
        &fx.state.mongo,
        yggdrasil_acl::BreakglassGrant {
            activated_by: "operatore".into(),
            elevated_user: glass.id.clone(),
            scope: yggdrasil_acl::BreakglassScope::Tenant(TenantSlug::parse("acme").unwrap()),
            reason: "prova".into(),
            expires_at: mongodb::bson::DateTime::from_millis(
                mongodb::bson::DateTime::now().timestamp_millis() + 3_600_000,
            ),
        },
        false,
    )
    .await
    .unwrap();
    for who in [&tenant_admin, &privacy_admin, &glass] {
        let list = send(&fx.me, "GET", "/acme/me/contacts", &who.cookie, None).await;
        assert_eq!(list.status, StatusCode::OK);
        assert_eq!(list.json()["total"], 0);
        for method in ["GET", "DELETE"] {
            let reply = send(
                &fx.me,
                method,
                &format!("/acme/me/contacts/{id}"),
                &who.cookie,
                None,
            )
            .await;
            assert_eq!(reply.status, StatusCode::NOT_FOUND, "{method}");
        }
        let found = send(
            &fx.me,
            "GET",
            "/acme/me/contacts/lookup?number=0212345678",
            &who.cookie,
            None,
        )
        .await;
        assert!(found.json()["match"].is_null());
        let export = send(&fx.me, "GET", "/acme/me/contacts/export", &who.cookie, None).await;
        assert!(!export.text().contains("Rossi"));
    }
    let still = send(
        &fx.me,
        "GET",
        &format!("/acme/me/contacts/{id}"),
        &alice.cookie,
        None,
    )
    .await;
    assert_eq!(still.status, StatusCode::OK);
}

#[tokio::test]
async fn shared_contacts_never_see_personal() {
    let fx = fixture().await;
    let alice = add_user(&fx.state, "acme", "alice", &[]).await;
    let admin = add_user(&fx.state, "acme", "admin", &admin_grants()).await;
    create_id(&fx, &alice, mario()).await;
    let list = send(
        &fx.shared,
        "GET",
        "/acme/contacts?q=rossi",
        &admin.cookie,
        None,
    )
    .await;
    assert_eq!(list.status, StatusCode::OK);
    assert_eq!(list.json()["total"], 0);
    let export = send(
        &fx.shared,
        "GET",
        "/acme/contacts/export",
        &admin.cookie,
        None,
    )
    .await;
    assert!(!export.text().contains("Rossi"));
    let lookup = send(
        &fx.shared,
        "GET",
        "/acme/contacts/lookup?number=0212345678",
        &admin.cookie,
        None,
    )
    .await;
    assert!(lookup.json()["match"].is_null());
    assert!(lookup.json()["name"].is_null());
    // Il contatto condiviso con lo stesso numero non si mescola.
    send(
        &fx.shared,
        "POST",
        "/acme/contacts",
        &admin.cookie,
        Some(json!({"first_name": "Condiviso", "numbers": [{"type": "ufficio", "number": "0212345678"}]})),
    )
    .await;
    let mine = send(
        &fx.me,
        "GET",
        "/acme/me/contacts/lookup?number=0212345678",
        &alice.cookie,
        None,
    )
    .await;
    assert_eq!(mine.json()["match"]["label"], "Mario Rossi");
}

#[tokio::test]
async fn put_without_numbers_keeps_them() {
    let fx = fixture().await;
    let alice = add_user(&fx.state, "acme", "alice", &[]).await;
    let id = create_id(&fx, &alice, mario()).await;
    let reply = send(
        &fx.me,
        "PUT",
        &format!("/acme/me/contacts/{id}"),
        &alice.cookie,
        Some(json!({"company": "Nuova"})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text());
    assert_eq!(reply.json()["company"], "Nuova");
    assert_eq!(reply.json()["numbers"].as_array().unwrap().len(), 2);
    assert_eq!(reply.json()["notes"], "cliente storico");
}

#[tokio::test]
async fn validation_errors_carry_the_field() {
    let fx = fixture().await;
    let alice = add_user(&fx.state, "acme", "alice", &[]).await;
    let reply = create(
        &fx,
        &alice,
        json!({"first_name": "A", "numbers": [{"type": "ufficio", "number": "xx"}]}),
    )
    .await;
    assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(reply.json()["field"], "numbers");
    let first = create_id(
        &fx,
        &alice,
        json!({"first_name": "A", "numbers": [{"type": "ufficio", "number": "0212345678"}]}),
    )
    .await;
    // Duplicati solo fra i propri.
    let bob = add_user(&fx.state, "acme", "bob", &[]).await;
    let other = create(
        &fx,
        &bob,
        json!({"first_name": "B", "numbers": [{"type": "ufficio", "number": "0212345678"}]}),
    )
    .await;
    assert!(other.json()["duplicates"].as_array().unwrap().is_empty());
    let same = create(
        &fx,
        &alice,
        json!({"first_name": "C", "numbers": [{"type": "ufficio", "number": "0212345678"}]}),
    )
    .await;
    let duplicates = same.json()["duplicates"].as_array().unwrap().clone();
    assert_eq!(duplicates.len(), 1);
    assert_eq!(duplicates[0]["id"], first);
}

#[tokio::test]
async fn bulk_delete_counts_only_own() {
    let fx = fixture().await;
    let alice = add_user(&fx.state, "acme", "alice", &[]).await;
    let bob = add_user(&fx.state, "acme", "bob", &[]).await;
    let a1 = create_id(&fx, &alice, mario()).await;
    let b1 = create_id(&fx, &bob, mario()).await;
    let b2 = create_id(&fx, &bob, json!({"first_name": "B2"})).await;
    let reply = send(
        &fx.me,
        "POST",
        "/acme/me/contacts/delete",
        &alice.cookie,
        Some(json!({"ids": [a1, b1, b2, "non-valido-xx"]})),
    )
    .await;
    // Un id malformato nell'elenco è un errore di richiesta, non un conteggio.
    assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
    let reply = send(
        &fx.me,
        "POST",
        "/acme/me/contacts/delete",
        &alice.cookie,
        Some(json!({"ids": [a1, b1, b2]})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(reply.json()["deleted"], 1);
    assert_eq!(
        ContactStore::personal(&fx.ctx.db, &bob.id)
            .count()
            .await
            .unwrap(),
        2
    );
    let too_many: Vec<String> = (0..1001)
        .map(|_| mongodb::bson::oid::ObjectId::new().to_hex())
        .collect();
    let reply = send(
        &fx.me,
        "POST",
        "/acme/me/contacts/delete",
        &alice.cookie,
        Some(json!({"ids": too_many})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
}

#[tokio::test]
async fn delete_all_only_own_and_audit() {
    let fx = fixture().await;
    let alice = add_user(&fx.state, "acme", "alice", &[]).await;
    let bob = add_user(&fx.state, "acme", "bob", &[]).await;
    create_id(&fx, &alice, mario()).await;
    create_id(&fx, &alice, json!({"first_name": "Due"})).await;
    create_id(&fx, &bob, mario()).await;
    let refused = send(
        &fx.me,
        "POST",
        "/acme/me/contacts/delete-all",
        &alice.cookie,
        Some(json!({"confirm": false})),
    )
    .await;
    assert_eq!(refused.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(refused.json()["field"], "confirm");
    let reply = send(
        &fx.me,
        "POST",
        "/acme/me/contacts/delete-all",
        &alice.cookie,
        Some(json!({"confirm": true})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(reply.json()["deleted"], 2);
    let store = |owner: &str| ContactStore::personal(&fx.ctx.db, owner);
    assert_eq!(store(&alice.id).count().await.unwrap(), 0);
    assert_eq!(store(&bob.id).count().await.unwrap(), 1);
    let entries = audit::list(&fx.ctx.db).await.unwrap();
    let entry = entries
        .iter()
        .find(|e| e.action == "personal_contacts.delete_all")
        .expect("audit della cancellazione totale");
    assert_eq!(entry.user, alice.id);
    assert_eq!(entry.subject, "2");
}

/// Righe `Nome;Ufficio` con numeri validi e diversi.
fn rows(count: usize) -> Vec<u8> {
    let mut text = String::from("Nome;Cognome;Ufficio\r\n");
    for i in 0..count {
        text.push_str(&format!("N{i};C;+39021{i:07}\r\n"));
    }
    text.into_bytes()
}

#[tokio::test]
async fn personal_import_limits_1_mib_and_2000() {
    let fx = fixture().await;
    let alice = add_user(&fx.state, "acme", "alice", &[]).await;
    // Oltre 1 MiB: 413, senza leggere tutto il corpo.
    let mut big = b"Nome;Note;Ufficio\r\nA;".to_vec();
    big.extend(std::iter::repeat_n(b'x', 1024 * 1024 + 10));
    big.extend_from_slice(b";0212345678\r\n");
    let reply = import(&fx, &alice, "mode=aggiungi", big).await;
    assert_eq!(reply.status, StatusCode::PAYLOAD_TOO_LARGE);
    // Più di 2000 righe: rifiutato per intero.
    let reply = import(&fx, &alice, "mode=aggiungi", rows(2001)).await;
    assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(reply.json()["field"], "file");
    assert_eq!(
        ContactStore::personal(&fx.ctx.db, &alice.id)
            .count()
            .await
            .unwrap(),
        0
    );
    // Esattamente 2000: passa; il 2001° contatto è fuori limite.
    let reply = import(&fx, &alice, "mode=aggiungi", rows(2000)).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text());
    assert_eq!(reply.json()["created"], 2000);
    let full = create(&fx, &alice, json!({"first_name": "Uno in più"})).await;
    assert_eq!(full.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(
        full.json()["message"]
            .as_str()
            .unwrap()
            .contains("Contatti personali pieni: al massimo 2000 contatti")
    );
    // Ma un altro utente ha il suo limite.
    let bob = add_user(&fx.state, "acme", "bob", &[]).await;
    assert_eq!(
        create(&fx, &bob, json!({"first_name": "Bob"})).await.status,
        StatusCode::CREATED
    );
    // L'anteprima non scrive.
    let dry = import(&fx, &bob, "mode=aggiungi&dry_run=true", rows(5)).await;
    assert_eq!(dry.json()["created"], 5);
    assert_eq!(
        ContactStore::personal(&fx.ctx.db, &bob.id)
            .count()
            .await
            .unwrap(),
        1
    );
}

#[tokio::test]
async fn personal_export_filename_and_round_trip() {
    let fx = fixture().await;
    let alice = add_user(&fx.state, "acme", "alice", &[]).await;
    let bob = add_user(&fx.state, "acme", "bob", &[]).await;
    create_id(&fx, &alice, mario()).await;
    create_id(
        &fx,
        &alice,
        json!({"first_name": "Anna", "numbers": [{"type": "casa", "number": "0287654321"}]}),
    )
    .await;
    create_id(&fx, &bob, json!({"first_name": "Solo di Bob"})).await;
    let export = send(
        &fx.me,
        "GET",
        "/acme/me/contacts/export",
        &alice.cookie,
        None,
    )
    .await;
    assert_eq!(export.status, StatusCode::OK);
    let disposition = export.headers[axum::http::header::CONTENT_DISPOSITION]
        .to_str()
        .unwrap();
    let name = disposition
        .strip_prefix("attachment; filename=\"contatti-personali-")
        .and_then(|rest| rest.strip_suffix(".csv\""))
        .unwrap_or_else(|| panic!("intestazione: {disposition}"));
    assert_eq!(name.len(), 8);
    assert!(name.chars().all(|c| c.is_ascii_digit()));
    assert!(export.text().contains("Rossi"));
    assert!(!export.text().contains("Solo di Bob"));
    // Andata e ritorno: stessi ID, quindi aggiornamenti e nessun nuovo.
    let back = import(&fx, &alice, "mode=sostituisci", export.bytes.clone()).await;
    assert_eq!(back.status, StatusCode::OK, "{}", back.text());
    assert_eq!(back.json()["updated"], 2);
    assert_eq!(back.json()["created"], 0);
    assert_eq!(back.json()["deleted"], 0);
    // Un ID altrui dà lo stesso errore di riga di un ID sconosciuto.
    let foreign = import(&fx, &bob, "mode=aggiungi", export.bytes.clone()).await;
    assert_eq!(foreign.status, StatusCode::UNPROCESSABLE_ENTITY);
    let unknown_id = mongodb::bson::oid::ObjectId::new().to_hex();
    let unknown = import(
        &fx,
        &bob,
        "mode=aggiungi",
        format!("ID;Nome\r\n{unknown_id};X\r\n").into_bytes(),
    )
    .await;
    assert_eq!(unknown.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(
        foreign.json()["errors"][0]["message"],
        unknown.json()["errors"][0]["message"]
    );
    assert_eq!(
        foreign.json()["errors"][0]["column"],
        unknown.json()["errors"][0]["column"]
    );
}

#[tokio::test]
async fn lookup_is_personal_only() {
    let fx = fixture().await;
    let alice = add_user(&fx.state, "acme", "alice", &[]).await;
    let bob = add_user(&fx.state, "acme", "bob", &[]).await;
    create_id(&fx, &alice, mario()).await;
    let hit = send(
        &fx.me,
        "GET",
        "/acme/me/contacts/lookup?number=%2B390212345678",
        &alice.cookie,
        None,
    )
    .await;
    assert_eq!(hit.json()["match"]["label"], "Mario Rossi");
    assert!(hit.json()["name"].is_string());
    assert!(!hit.json()["keys"].as_array().unwrap().is_empty());
    let miss = send(
        &fx.me,
        "GET",
        "/acme/me/contacts/lookup?number=%2B390212345678",
        &bob.cookie,
        None,
    )
    .await;
    assert!(miss.json()["match"].is_null());
    assert!(miss.json()["name"].is_null());
}

#[tokio::test]
async fn me_reports_extension_and_settings() {
    let fx = fixture().await;
    let alice = add_user(&fx.state, "acme", "alice", &[]).await;
    let before = send(&fx.me, "GET", "/acme/me", &alice.cookie, None).await;
    assert_eq!(before.json()["id"], alice.id);
    assert_eq!(before.json()["username"], "alice");
    assert_eq!(before.json()["display_name"], "Nome di alice");
    assert!(before.json()["extension"].is_null());
    assert_eq!(before.json()["settings"], json!({"caller_name": true}));
    yggdrasil_telephony::extension::create_extension(&fx.ctx.db, "101", "Alice interno", "acme")
        .await
        .unwrap();
    yggdrasil_telephony::contacts::link_user(&fx.ctx.db, "101", Some(&alice.id))
        .await
        .unwrap();
    let put = send(
        &fx.me,
        "PUT",
        "/acme/me/settings",
        &alice.cookie,
        Some(json!({"caller_name": false})),
    )
    .await;
    assert_eq!(put.json(), json!({"caller_name": false}));
    let after = send(&fx.me, "GET", "/acme/me", &alice.cookie, None).await;
    assert_eq!(
        after.json()["extension"],
        json!({"number": "101", "display_name": "Alice interno"})
    );
    assert_eq!(after.json()["settings"], json!({"caller_name": false}));
    let entries = audit::list(&fx.ctx.db).await.unwrap();
    let entry = entries
        .iter()
        .find(|e| e.action == "personal_settings.update")
        .unwrap();
    assert_eq!(
        (entry.user.as_str(), entry.subject.as_str()),
        (alice.id.as_str(), "false")
    );
}

#[tokio::test]
async fn personal_writes_never_regenerate() {
    let fx = fixture().await;
    let alice = add_user(&fx.state, "acme", "alice", &[]).await;
    yggdrasil_telephony::extension::create_extension(&fx.ctx.db, "101", "Uno", "acme")
        .await
        .unwrap();
    yggdrasil_telephony::contacts::link_user(&fx.ctx.db, "101", Some(&alice.id))
        .await
        .unwrap();
    // Primo contatto, aggiornamento, cancellazioni, importazione, scelta.
    let id = create_id(&fx, &alice, mario()).await;
    send(
        &fx.me,
        "PUT",
        &format!("/acme/me/contacts/{id}"),
        &alice.cookie,
        Some(json!({"company": "Y"})),
    )
    .await;
    import(&fx, &alice, "mode=sostituisci", rows(3)).await;
    send(
        &fx.me,
        "PUT",
        "/acme/me/settings",
        &alice.cookie,
        Some(json!({"caller_name": false})),
    )
    .await;
    send(
        &fx.me,
        "POST",
        "/acme/me/contacts/delete-all",
        &alice.cookie,
        Some(json!({"confirm": true})),
    )
    .await;
    assert!(
        !reloaded(&fx.state).await,
        "una scrittura personale ha rigenerato"
    );
}

async fn extension(fx: &Fixture, number: &str) {
    yggdrasil_telephony::extension::create_extension(&fx.ctx.db, number, number, "acme")
        .await
        .unwrap();
}

#[tokio::test]
async fn link_errors_404_409_422() {
    let fx = fixture().await;
    let admin = add_user(&fx.state, "acme", "admin", &admin_grants()).await;
    let reader = add_user(
        &fx.state,
        "acme",
        "reader",
        &[(Module::Extensions, Level::Lettura)],
    )
    .await;
    let alice = add_user(&fx.state, "acme", "alice", &[]).await;
    extension(&fx, "101").await;
    extension(&fx, "102").await;
    extension(&fx, "103").await;
    yggdrasil_telephony::extension::set_extension_options(&fx.ctx.db, "103", None, 1, None, true)
        .await
        .unwrap();
    let link = |number: &str, user: Value| {
        let uri = format!("/acme/extensions/{number}/user");
        let router = fx.extensions.clone();
        let cookie = admin.cookie.clone();
        async move {
            send(
                &router,
                "PUT",
                &uri,
                &cookie,
                Some(json!({"user_id": user})),
            )
            .await
        }
    };
    assert_eq!(
        link("999", json!(alice.id)).await.status,
        StatusCode::NOT_FOUND
    );
    let unknown = link("101", json!("non-esiste")).await;
    assert_eq!(unknown.status, StatusCode::UNPROCESSABLE_ENTITY);
    let desk = link("103", json!(alice.id)).await;
    assert_eq!(desk.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(link("101", json!(alice.id)).await.status, StatusCode::OK);
    let taken = link("102", json!(alice.id)).await;
    assert_eq!(taken.status, StatusCode::CONFLICT);
    assert!(taken.text().contains("101"), "{}", taken.text());
    // Senza `Extensions: Scrittura`: 403, anche in lettura dell'elenco.
    for (method, uri, body) in [
        (
            "PUT",
            "/acme/extensions/101/user",
            Some(json!({"user_id": null})),
        ),
        ("GET", "/acme/extensions/linkable-users", None),
    ] {
        let reply = send(&fx.extensions, method, uri, &reader.cookie, body.clone()).await;
        assert_eq!(reply.status, StatusCode::FORBIDDEN, "{uri}");
        let reply = send(&fx.extensions, method, uri, &alice.cookie, body).await;
        assert_eq!(reply.status, StatusCode::FORBIDDEN, "{uri}");
    }
    // Nessun testo del database nelle risposte.
    assert!(!unknown.text().contains("mongodb"));
}

/// Un interno già legato a un altro utente: 409, il legame resta e nessun
/// audit né rigenerazione; lo stesso legame rifatto resta un 200.
#[tokio::test]
async fn link_to_a_taken_extension_is_409() {
    let fx = fixture().await;
    let admin = add_user(&fx.state, "acme", "admin", &admin_grants()).await;
    let alice = add_user(&fx.state, "acme", "alice", &[]).await;
    let bruno = add_user(&fx.state, "acme", "bruno", &[]).await;
    extension(&fx, "101").await;
    let put = |user: &str| {
        let router = fx.extensions.clone();
        let cookie = admin.cookie.clone();
        let body = json!({"user_id": user});
        async move {
            send(
                &router,
                "PUT",
                "/acme/extensions/101/user",
                &cookie,
                Some(body),
            )
            .await
        }
    };
    assert_eq!(put(&alice.id).await.status, StatusCode::OK);
    assert!(reloaded(&fx.state).await);
    let audits = audit::list(&fx.ctx.db).await.unwrap().len();

    let taken = put(&bruno.id).await;
    assert_eq!(taken.status, StatusCode::CONFLICT, "{}", taken.text());
    // Nessun dato dell'altro utente nella risposta.
    assert_eq!(taken.text(), "Interno già legato a un altro utente");
    let detail = send(
        &fx.extensions,
        "GET",
        "/acme/extensions/101",
        &admin.cookie,
        None,
    )
    .await;
    assert_eq!(detail.json()["user"]["id"], alice.id);
    assert_eq!(audit::list(&fx.ctx.db).await.unwrap().len(), audits);
    assert!(!reloaded(&fx.state).await, "un rifiuto ha rigenerato");

    // Lo stesso utente di nuovo: idempotente.
    assert_eq!(put(&alice.id).await.status, StatusCode::OK);
    let detail = send(
        &fx.extensions,
        "GET",
        "/acme/extensions/101",
        &admin.cookie,
        None,
    )
    .await;
    assert_eq!(detail.json()["user"]["id"], alice.id);
}

#[tokio::test]
async fn link_and_unlink_regenerate_and_audit() {
    let fx = fixture().await;
    let admin = add_user(&fx.state, "acme", "admin", &admin_grants()).await;
    let alice = add_user(&fx.state, "acme", "alice", &[]).await;
    extension(&fx, "101").await;
    let put = |user: Value| {
        let router = fx.extensions.clone();
        let cookie = admin.cookie.clone();
        async move {
            send(
                &router,
                "PUT",
                "/acme/extensions/101/user",
                &cookie,
                Some(json!({"user_id": user})),
            )
            .await
        }
    };
    assert!(!reloaded(&fx.state).await);
    let linked = put(json!(alice.id)).await;
    assert_eq!(linked.status, StatusCode::OK, "{}", linked.text());
    assert_eq!(linked.json()["user"]["id"], alice.id);
    assert!(reloaded(&fx.state).await, "il legame non ha rigenerato");
    let detail = send(
        &fx.extensions,
        "GET",
        "/acme/extensions/101",
        &admin.cookie,
        None,
    )
    .await;
    assert_eq!(detail.json()["user"]["username"], "alice");
    assert_eq!(detail.json()["user"]["display_name"], "Nome di alice");
    assert_eq!(detail.json()["user"].as_object().unwrap().len(), 3);
    let unlinked = put(Value::Null).await;
    assert_eq!(unlinked.status, StatusCode::OK);
    assert!(unlinked.json()["user"].is_null());
    assert!(
        reloaded(&fx.state).await,
        "lo scollegamento non ha rigenerato"
    );
    let detail = send(
        &fx.extensions,
        "GET",
        "/acme/extensions/101",
        &admin.cookie,
        None,
    )
    .await;
    assert!(detail.json()["user"].is_null());
    let entries = audit::list(&fx.ctx.db).await.unwrap();
    let find = |action: &str| entries.iter().find(|e| e.action == action).unwrap();
    let link = find("extension.user_link");
    assert_eq!(link.user, admin.id);
    assert_eq!(link.subject, format!("101 → {}", alice.id));
    let unlink = find("extension.user_unlink");
    assert_eq!(
        (unlink.user.as_str(), unlink.subject.as_str()),
        (admin.id.as_str(), "101")
    );
}

#[tokio::test]
async fn linkable_users_lists_minimal_fields() {
    let fx = fixture().await;
    let admin = add_user(&fx.state, "acme", "mario", &admin_grants()).await;
    let alice = add_user(&fx.state, "acme", "alice", &[]).await;
    extension(&fx, "101").await;
    yggdrasil_telephony::contacts::link_user(&fx.ctx.db, "101", Some(&alice.id))
        .await
        .unwrap();
    let reply = send(
        &fx.extensions,
        "GET",
        "/acme/extensions/linkable-users",
        &admin.cookie,
        None,
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK);
    let users = reply.json();
    let users = users.as_array().unwrap();
    assert_eq!(users.len(), 2);
    assert_eq!(users[0]["username"], "alice");
    assert_eq!(users[0]["extension"], "101");
    assert_eq!(users[1]["username"], "mario");
    assert!(users[1]["extension"].is_null());
    for user in users {
        let mut keys: Vec<&str> = user
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        keys.sort_unstable();
        assert_eq!(keys, ["display_name", "extension", "id", "username"]);
    }
    assert!(!reply.text().contains("password"));
}

#[tokio::test]
async fn startup_purges_orphans() {
    let fx = fixture().await;
    let alice = add_user(&fx.state, "acme", "alice", &[]).await;
    let bob = add_user(&fx.state, "acme", "bob", &[]).await;
    extension(&fx, "101").await;
    yggdrasil_telephony::contacts::link_user(&fx.ctx.db, "101", Some(&alice.id))
        .await
        .unwrap();
    create_id(&fx, &alice, mario()).await;
    create_id(&fx, &alice, json!({"first_name": "Due"})).await;
    create_id(&fx, &bob, mario()).await;
    save_personal_settings(
        &fx.ctx.db,
        &alice.id,
        &PersonalSettings {
            caller_name: false,
            phone_directory: false,
        },
    )
    .await
    .unwrap();
    fx.ctx
        .db
        .collection::<mongodb::bson::Document>("users")
        .delete_one(mongodb::bson::doc! { "_id": &alice.id })
        .await
        .unwrap();
    let links = personal_contacts::purge_orphans_all(&fx.state).await;
    assert_eq!(links, 1);
    assert_eq!(
        ContactStore::personal(&fx.ctx.db, &alice.id)
            .count()
            .await
            .unwrap(),
        0
    );
    assert_eq!(
        ContactStore::personal(&fx.ctx.db, &bob.id)
            .count()
            .await
            .unwrap(),
        1
    );
    assert!(
        yggdrasil_telephony::extension::find_extension(&fx.ctx.db, "101")
            .await
            .unwrap()
            .unwrap()
            .user_id
            .is_none()
    );
    let entries = audit::list(&fx.ctx.db).await.unwrap();
    let entry = entries
        .iter()
        .find(|e| e.action == "personal_contacts.purge")
        .expect("audit della pulizia");
    assert_eq!(entry.user, "sistema");
    assert!(entry.subject.contains(&alice.id));
    assert!(entry.subject.contains('2'));
    // Una seconda pulizia non trova più nulla.
    assert_eq!(personal_contacts::purge_orphans_all(&fx.state).await, 0);
}

#[tokio::test]
async fn country_change_rekeys_personal_too() {
    let fx = fixture().await;
    let alice = add_user(&fx.state, "acme", "alice", &[]).await;
    let mut settings = cdr::settings_get(&fx.state, &fx.ctx).await.unwrap();
    settings.default_country = "IT".into();
    cdr::settings_update(&fx.state, &fx.ctx, settings.clone())
        .await
        .unwrap();
    let id = create_id(
        &fx,
        &alice,
        json!({"first_name": "A", "numbers": [{"type": "ufficio", "number": "0212345678"}]}),
    )
    .await;
    let store = ContactStore::personal(&fx.ctx.db, &alice.id);
    let oid = mongodb::bson::oid::ObjectId::parse_str(&id).unwrap();
    let key_it = store.get(oid).await.unwrap().unwrap().numbers[0]
        .key
        .clone();
    assert_eq!(key_it, "+390212345678");
    settings.default_country = "GB".into();
    cdr::settings_update(&fx.state, &fx.ctx, settings)
        .await
        .unwrap();
    let key_gb = store.get(oid).await.unwrap().unwrap().numbers[0]
        .key
        .clone();
    assert_eq!(
        key_gb,
        yggdrasil_telephony::contacts::number_key("0212345678", "GB").unwrap()
    );
    assert_ne!(key_gb, key_it);
}

#[tokio::test]
async fn login_lands_on_my_contacts_without_stato() {
    let fx = fixture().await;
    let slug = TenantSlug::parse("acme").unwrap();
    let nobody = add_user(&fx.state, "acme", "nessun-ruolo", &[]).await;
    let contacts_only = add_user(
        &fx.state,
        "acme",
        "solo-rubrica",
        &[(Module::Contacts, Level::Scrittura)],
    )
    .await;
    let elenco = add_user(
        &fx.state,
        "acme",
        "stato-elenco",
        &[(Module::Stato, Level::Elenco)],
    )
    .await;
    let lettura = add_user(
        &fx.state,
        "acme",
        "stato-lettura",
        &[(Module::Stato, Level::Lettura)],
    )
    .await;
    let land = |id: String| {
        let mongo = fx.state.mongo.clone();
        let slug = slug.clone();
        async move { yggdrasil_server::login::landing_path(&mongo, &slug, &id).await }
    };
    assert_eq!(land(nobody.id).await, "/acme/admin/me/contacts");
    assert_eq!(land(contacts_only.id).await, "/acme/admin/me/contacts");
    assert_eq!(land(elenco.id).await, "/acme/admin/me/contacts");
    assert_eq!(land(lettura.id).await, "/acme/");
}

#[tokio::test]
async fn tenant_isolation_of_me() {
    let fx = fixture().await;
    setup_tenant(&fx.state, "beta").await;
    let alice = add_user(&fx.state, "acme", "alice", &[]).await;
    let other = add_user(&fx.state, "beta", "alice", &[]).await;
    create_id(&fx, &alice, mario()).await;
    // Il cookie di un tenant non apre l'altro, su nessuna rotta personale.
    for (method, uri) in [
        ("GET", "/beta/me"),
        ("GET", "/beta/me/contacts"),
        ("POST", "/beta/me/contacts"),
        ("GET", "/beta/me/contacts/export"),
    ] {
        let reply = send(&fx.me, method, uri, &alice.cookie, Some(json!({}))).await;
        assert_eq!(reply.status, StatusCode::UNAUTHORIZED, "{uri}");
    }
    // Un utente omonimo dell'altro tenant ha i suoi dati, vuoti.
    let theirs = send(&fx.me, "GET", "/beta/me/contacts", &other.cookie, None).await;
    assert_eq!(theirs.status, StatusCode::OK);
    assert_eq!(theirs.json()["total"], 0);
    assert_eq!(
        send(&fx.me, "GET", "/acme/me/contacts", &other.cookie, None)
            .await
            .status,
        StatusCode::UNAUTHORIZED
    );
}

#[derive(Clone, Default)]
struct Logs(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for Logs {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for Logs {
    type Writer = Logs;
    fn make_writer(&'a self) -> Self::Writer {
        self.clone()
    }
}

#[tokio::test]
async fn logs_and_audit_carry_no_contact_data() {
    let logs = Logs::default();
    let subscriber = tracing_subscriber::fmt()
        .with_writer(logs.clone())
        .with_ansi(false)
        .without_time()
        .with_max_level(tracing::Level::TRACE)
        .finish();
    tracing::subscriber::set_global_default(subscriber).expect("un solo subscriber globale");
    let fx = fixture().await;
    let alice = add_user(&fx.state, "acme", "alice", &[]).await;
    let body = json!({
        "first_name": "Zorbaqwx", "last_name": "Quuxmarker", "company": "Frobnitz",
        "email": "zorba@qwx-mail.it", "notes": "nota-segretissima",
        "numbers": [{"type": "ufficio", "number": "0287654321"}],
    });
    let id = create_id(&fx, &alice, body.clone()).await;
    create(&fx, &alice, body).await;
    create(&fx, &alice, json!({"first_name": "Zorbaqwx", "email": "zorba@qwx-mail.it", "numbers": [{"type": "ufficio", "number": "xx0287654321"}]})).await;
    send(
        &fx.me,
        "PUT",
        &format!("/acme/me/contacts/{id}"),
        &alice.cookie,
        Some(json!({"last_name": "Quuxmarker2"})),
    )
    .await;
    for uri in [
        "/acme/me/contacts?q=zorbaqwx",
        "/acme/me/contacts/lookup?number=0287654321",
        "/acme/me/contacts/export",
    ] {
        send(&fx.me, "GET", uri, &alice.cookie, None).await;
    }
    import(&fx, &alice, "mode=aggiungi", b"Nome;Cognome;Ufficio\r\nZorbaqwx;Quuxmarker;0287654321x\r\nZorbaqwx;Quuxmarker;0287654321\r\n".to_vec()).await;
    send(
        &fx.me,
        "DELETE",
        &format!("/acme/me/contacts/{id}"),
        &alice.cookie,
        None,
    )
    .await;
    send(
        &fx.me,
        "POST",
        "/acme/me/contacts/delete-all",
        &alice.cookie,
        Some(json!({"confirm": true})),
    )
    .await;
    let log = String::from_utf8_lossy(&logs.0.lock().unwrap()).to_string();
    let entries = audit::list(&fx.ctx.db).await.unwrap();
    assert!(!entries.is_empty());
    let audit_text = format!("{entries:?}");
    for marker in [
        "Zorbaqwx",
        "Quuxmarker",
        "Frobnitz",
        "qwx-mail",
        "nota-segretissima",
        "0287654321",
    ] {
        assert!(!log.contains(marker), "log con {marker}");
        assert!(!audit_text.contains(marker), "audit con {marker}");
    }
}
