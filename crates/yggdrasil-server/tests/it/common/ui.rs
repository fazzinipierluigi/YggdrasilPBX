//! Fixture condivise dei test di UI e API: cookie di sessione firmati,
//! tenant, utenti con ruoli. Ogni helper è la forma più diffusa delle copie
//! che stavano nei singoli file; le varianti si ottengono con i parametri.
//! I cookie si costruiscono scrivendo la sessione in MongoDB e firmando il
//! valore con la chiave dello stato, senza passare dal login; chi deve
//! provare il login vero usa le server function (`tenant_login`,
//! `platform_login` qui sotto).

// Il modulo è incluso anche dai binari di test separati, che ne usano solo
// una parte.
#![allow(dead_code)]

use axum::http::header;
use axum::response::IntoResponse;
use axum_extra::extract::cookie::{Cookie, SignedCookieJar};
use std::borrow::Borrow;
use tower::ServiceExt;
use yggdrasil_acl::{GrantEntry, Level, Module, Role, assign_roles};
use yggdrasil_auth::session::{
    PLATFORM_SESSIONS_COLLECTION, TENANT_SESSIONS_COLLECTION, create_session, session_cookie_value,
};
use yggdrasil_db::{TenantDocument, TenantSlug, TenantStatus};
use yggdrasil_server::auth::SESSION_COOKIE_NAME;
use yggdrasil_server::platform_auth::PLATFORM_SESSION_COOKIE_NAME;
use yggdrasil_server::{AppState, ui};

/// Coppia `nome=valore` del cookie `name` con `value` firmato dalla chiave
/// dello stato, come la manda il client nell'intestazione `Cookie`.
pub fn signed_cookie(state: &AppState, name: &str, value: String) -> String {
    let response = SignedCookieJar::new(state.key.clone())
        .add(Cookie::new(name.to_string(), value))
        .into_response();
    response
        .headers()
        .get(header::SET_COOKIE)
        .unwrap()
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string()
}

/// Cookie di sessione di un amministratore di piattaforma `root` appena
/// creato.
pub async fn platform_cookie(state: &AppState) -> String {
    let admin = yggdrasil_auth::platform_admin::create_platform_admin(
        &state.mongo.control(),
        "Amministratore",
        "root",
        None,
        "password123",
    )
    .await
    .unwrap();
    let session = create_session(
        &state.mongo.control(),
        PLATFORM_SESSIONS_COLLECTION,
        &admin.admin_id,
        std::time::Duration::from_secs(3600),
    )
    .await
    .unwrap();
    signed_cookie(state, PLATFORM_SESSION_COOKIE_NAME, session.token)
}

/// Il solo documento del tenant in `control.tenants`, senza database.
pub async fn add_tenant_with_status(state: &AppState, slug: &str, status: TenantStatus) {
    state
        .mongo
        .control()
        .collection::<TenantDocument>("tenants")
        .insert_one(TenantDocument {
            slug: slug.to_string(),
            display_name: slug.to_string(),
            status,
            created_at: mongodb::bson::DateTime::now(),
        })
        .await
        .unwrap();
}

/// Tenant attivo con le migrazioni della telefonia.
pub async fn add_tenant(state: &AppState, slug: &str) {
    add_tenant_with_status(state, slug, TenantStatus::Active).await;
    let db = state.mongo.tenant(&TenantSlug::parse(slug).unwrap());
    yggdrasil_db::apply_pending(&db, &yggdrasil_telephony::TELEPHONY_MIGRATIONS)
        .await
        .unwrap();
}

/// [`add_tenant`] che restituisce il database del tenant.
pub async fn add_tenant_db(state: &AppState, slug: &str) -> mongodb::Database {
    add_tenant(state, slug).await;
    tenant_db(state, slug)
}

/// Database del tenant `slug`.
pub fn tenant_db(state: &AppState, slug: &str) -> mongodb::Database {
    state.mongo.tenant(&TenantSlug::parse(slug).unwrap())
}

/// Come [`tenant_db`], su un `MongoContext` senza stato.
pub fn tenant_db_of(mongo: &yggdrasil_db::MongoContext, slug: &str) -> mongodb::Database {
    mongo.tenant(&TenantSlug::parse(slug).unwrap())
}

/// Cookie di sessione dell'utente `user_id` del tenant `tenant_slug` (il
/// documento utente viene creato se manca).
pub async fn login_session_cookie(state: &AppState, tenant_slug: &str, user_id: &str) -> String {
    let slug = TenantSlug::parse(tenant_slug).unwrap();
    let tenant_db = state.mongo.tenant(&slug);
    crate::common::ensure_user(&tenant_db, user_id).await;
    let session = create_session(
        &tenant_db,
        TENANT_SESSIONS_COLLECTION,
        user_id,
        std::time::Duration::from_secs(3600),
    )
    .await
    .unwrap();
    signed_cookie(
        state,
        SESSION_COOKIE_NAME,
        session_cookie_value(&slug, &session.token),
    )
}

/// Utente `username` del tenant `acme` con un ruolo `ruolo-{username}` che
/// ha le `grants` date; restituisce il suo cookie di sessione. Accetta sia
/// un `Vec<(Module, Level)>` sia una slice di coppie.
pub async fn user_with<G>(state: &AppState, username: &str, grants: G) -> String
where
    G: IntoIterator,
    G::Item: Borrow<(Module, Level)>,
{
    user_with_ids(state, username, grants).await.1
}

/// Come [`user_with`], con anche l'identificatore dell'utente
/// (`(user_id, cookie)`).
pub async fn user_with_ids<G>(state: &AppState, username: &str, grants: G) -> (String, String)
where
    G: IntoIterator,
    G::Item: Borrow<(Module, Level)>,
{
    let slug = TenantSlug::parse("acme").unwrap();
    let db = state.mongo.tenant(&slug);
    let role = format!("ruolo-{username}");
    db.collection::<Role>("roles")
        .insert_one(Role {
            slug: role.clone(),
            name: role.clone(),
            description: None,
            priority: 10,
            is_system: false,
            grants: grants
                .into_iter()
                .map(|grant| {
                    let (module, level) = *grant.borrow();
                    GrantEntry { module, level }
                })
                .collect(),
        })
        .await
        .unwrap();
    let user = yggdrasil_auth::user::create_user(&db, username, username, None, "password123")
        .await
        .unwrap();
    assign_roles(&state.mongo, &slug, &user.user_id, vec![role])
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
    let cookie = signed_cookie(state, SESSION_COOKIE_NAME, session.token);
    (user.user_id, cookie)
}

/// Chiamata della server function `path` (`/api/...`) come la fa il client
/// WASM: POST del form `body`, `Accept: application/json`, attraverso
/// `ui::router`, con le intestazioni in più `extra`.
pub async fn server_fn_post(
    state: &AppState,
    path: &str,
    body: &str,
    extra: &[(&str, &str)],
) -> axum::response::Response {
    let mut request = axum::http::Request::builder()
        .method("POST")
        .uri(path)
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .header(header::ACCEPT, "application/json");
    for (name, value) in extra {
        request = request.header(*name, *value);
    }
    let request = request
        .body(axum::body::Body::from(body.to_string()))
        .unwrap();
    ui::router(state.clone()).oneshot(request).await.unwrap()
}

/// Login del tenant con la server function `POST /api/tenant_login`.
/// Credenziali senza caratteri da codificare.
pub async fn tenant_login(
    state: &AppState,
    tenant: &str,
    username: &str,
    password: &str,
) -> axum::response::Response {
    server_fn_post(
        state,
        "/api/tenant_login",
        &format!("tenant={tenant}&username={username}&password={password}"),
        &[],
    )
    .await
}

/// Login della piattaforma con la server function
/// `POST /api/platform_login`. Credenziali senza caratteri da codificare.
pub async fn platform_login(
    state: &AppState,
    username: &str,
    password: &str,
) -> axum::response::Response {
    server_fn_post(
        state,
        "/api/platform_login",
        &format!("username={username}&password={password}"),
        &[],
    )
    .await
}

/// L'intestazione `Set-Cookie` del cookie `name` nella risposta, intera.
pub fn set_cookie_of(response: &axum::response::Response, name: &str) -> Option<String> {
    response
        .headers()
        .get_all(header::SET_COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .find(|value| value.starts_with(&format!("{name}=")))
        .map(str::to_string)
}

/// Coppia `nome=valore` del cookie `name` impostato dalla risposta, come
/// la rimanda il browser.
pub fn cookie_pair_of(response: &axum::response::Response, name: &str) -> String {
    let set_cookie = set_cookie_of(response, name)
        .unwrap_or_else(|| panic!("nessun Set-Cookie {name}: {:?}", response.headers()));
    set_cookie.split(';').next().unwrap().to_string()
}

/// Cookie di sessione del login riuscito di `username` nel tenant `tenant`
/// ([`tenant_login`]).
pub async fn tenant_login_cookie(
    state: &AppState,
    tenant: &str,
    username: &str,
    password: &str,
) -> String {
    let response = tenant_login(state, tenant, username, password).await;
    assert_eq!(response.status(), axum::http::StatusCode::OK);
    cookie_pair_of(&response, SESSION_COOKIE_NAME)
}

/// Cookie di sessione del login riuscito dell'amministratore di
/// piattaforma `username` ([`platform_login`]).
pub async fn platform_login_cookie(state: &AppState, username: &str, password: &str) -> String {
    let response = platform_login(state, username, password).await;
    assert_eq!(response.status(), axum::http::StatusCode::OK);
    cookie_pair_of(&response, PLATFORM_SESSION_COOKIE_NAME)
}
