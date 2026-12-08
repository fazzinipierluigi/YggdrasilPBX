//! Guardia delle pagine della UI (`ui_auth::ui_guard`, montata da
//! `ui::router`): redirect al login senza sessione, 403 temata senza
//! permesso, 200 con il permesso; la sessione di un tenant non vale per un
//! altro tenant né per la piattaforma (Review Focus 2).

use crate::common;

use axum::http::{StatusCode, header};
use axum::response::IntoResponse;
use axum_extra::extract::cookie::{Cookie, SignedCookieJar};
use tower::ServiceExt;
use yggdrasil_acl::{GrantEntry, Level, Module, Role, assign_roles};
use yggdrasil_auth::session::{
    PLATFORM_SESSIONS_COLLECTION, TENANT_SESSIONS_COLLECTION, create_session,
};
use yggdrasil_db::{TenantDocument, TenantSlug, TenantStatus};
use yggdrasil_server::AppState;
use yggdrasil_server::auth::SESSION_COOKIE_NAME;
use yggdrasil_server::platform_auth::PLATFORM_SESSION_COOKIE_NAME;
use yggdrasil_server::ui;

/// Il container resta vivo finché vive il `TestMongo` restituito.
async fn state() -> (common::TestMongo, AppState) {
    let mongo = common::start().await;
    let ctx = yggdrasil_db::MongoContext::connect(&mongo.uri)
        .await
        .unwrap();
    let state = AppState {
        contacts_lookup: Default::default(),
        mongo: std::sync::Arc::new(ctx),
        key: common::test_cookie_key(),
        shutdown: tokio_util::sync::CancellationToken::new(),
        asterisk_reload: std::sync::Arc::new(tokio::sync::Notify::new()),
        asterisk_status: yggdrasil_asterisk_supervisor::status_channel().1,
        active_calls: tokio::sync::watch::channel(yggdrasil_ari::ActiveCalls::Unavailable).1,
        ari: None,
        hotdesk: Default::default(),
        services: Default::default(),
        security: Default::default(),
        backup: Default::default(),
        asterisk_config_dir: std::env::temp_dir(),
        asterisk_data_dir: std::env::temp_dir(),
        asterisk_control: yggdrasil_asterisk_supervisor::control_channel().0,
        sip_tls: Default::default(),
        provisioning: Default::default(),
        tftp: Default::default(),
    };
    (mongo, state)
}

async fn add_tenant(state: &AppState, slug: &str, status: TenantStatus) {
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

/// Utente reale del tenant (documento in `users`) con i ruoli indicati.
async fn add_user(state: &AppState, tenant: &str, username: &str, roles: Vec<String>) -> String {
    let slug = TenantSlug::parse(tenant).unwrap();
    let user = yggdrasil_auth::user::create_user(
        &state.mongo.tenant(&slug),
        username,
        username,
        None,
        "password123",
    )
    .await
    .unwrap();
    assign_roles(&state.mongo, &slug, &user.user_id, roles)
        .await
        .unwrap();
    user.user_id
}

/// Ruolo non di sistema con una sola grant.
async fn add_role(state: &AppState, tenant: &str, role: &str, module: Module, level: Level) {
    let slug = TenantSlug::parse(tenant).unwrap();
    state
        .mongo
        .tenant(&slug)
        .collection::<Role>("roles")
        .insert_one(Role {
            slug: role.to_string(),
            name: role.to_string(),
            description: None,
            priority: 10,
            is_system: false,
            grants: vec![GrantEntry { module, level }],
        })
        .await
        .unwrap();
}

fn signed_cookie(state: &AppState, name: &str, value: String) -> String {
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

async fn tenant_cookie(state: &AppState, tenant: &str, user_id: &str) -> String {
    let slug = TenantSlug::parse(tenant).unwrap();
    let session = create_session(
        &state.mongo.tenant(&slug),
        TENANT_SESSIONS_COLLECTION,
        user_id,
        std::time::Duration::from_secs(3600),
    )
    .await
    .unwrap();
    signed_cookie(state, SESSION_COOKIE_NAME, session.token)
}

async fn platform_cookie(state: &AppState, admin_id: &str) -> String {
    let session = create_session(
        &state.mongo.control(),
        PLATFORM_SESSIONS_COLLECTION,
        admin_id,
        std::time::Duration::from_secs(3600),
    )
    .await
    .unwrap();
    signed_cookie(state, PLATFORM_SESSION_COOKIE_NAME, session.token)
}

async fn get(state: &AppState, uri: &str, cookie: Option<&str>) -> axum::response::Response {
    let mut request = axum::http::Request::builder().uri(uri);
    if let Some(cookie) = cookie {
        request = request.header(header::COOKIE, cookie);
    }
    ui::router(state.clone())
        .oneshot(request.body(axum::body::Body::empty()).unwrap())
        .await
        .unwrap()
}

async fn html(response: axum::response::Response) -> String {
    let bytes = axum::body::to_bytes(response.into_body(), 16 * 1024 * 1024)
        .await
        .unwrap();
    String::from_utf8(bytes.to_vec()).unwrap()
}

fn location(response: &axum::response::Response) -> &str {
    response
        .headers()
        .get(header::LOCATION)
        .unwrap()
        .to_str()
        .unwrap()
}

fn assert_redirect(response: &axum::response::Response, target: &str) {
    assert_eq!(response.status(), StatusCode::SEE_OTHER);
    assert_eq!(location(response), target);
}

async fn assert_forbidden_page(response: axum::response::Response) {
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    assert!(
        response
            .headers()
            .get(header::CONTENT_TYPE)
            .unwrap()
            .to_str()
            .unwrap()
            .starts_with("text/html")
    );
    let body = html(response).await;
    assert!(body.contains("Accesso negato"), "{body}");
    assert!(body.contains("/pkg/yggdrasil.css"), "{body}");
    assert!(!body.contains(">Dashboard<"), "{body}");
}

#[tokio::test]
async fn tenant_dashboard_without_cookie_redirects_to_login() {
    let (_mongo, state) = state().await;
    add_tenant(&state, "acme", TenantStatus::Active).await;

    let response = get(&state, "/acme/", None).await;

    assert_redirect(&response, "/acme/login");
}

#[tokio::test]
async fn tenant_dashboard_with_stato_lettura_is_rendered() {
    let (_mongo, state) = state().await;
    add_tenant(&state, "acme", TenantStatus::Active).await;
    add_role(&state, "acme", "osservatore", Module::Stato, Level::Lettura).await;
    let user = add_user(&state, "acme", "mrossi", vec!["osservatore".into()]).await;
    let cookie = tenant_cookie(&state, "acme", &user).await;

    let response = get(&state, "/acme/", Some(&cookie)).await;

    assert_eq!(response.status(), StatusCode::OK);
    let body = html(response).await;
    assert!(body.contains(">Dashboard<"), "{body}");
}

#[tokio::test]
async fn tenant_dashboard_without_stato_is_forbidden_with_the_403_page() {
    let (_mongo, state) = state().await;
    add_tenant(&state, "acme", TenantStatus::Active).await;
    // Permessi su altri moduli, anche alti, non contano.
    add_role(
        &state,
        "acme",
        "centralino",
        Module::Extensions,
        Level::Scrittura,
    )
    .await;
    let user = add_user(&state, "acme", "mrossi", vec!["centralino".into()]).await;
    let cookie = tenant_cookie(&state, "acme", &user).await;

    let response = get(&state, "/acme/", Some(&cookie)).await;

    assert_forbidden_page(response).await;
}

#[tokio::test]
async fn tenant_dashboard_with_stato_elenco_is_forbidden() {
    let (_mongo, state) = state().await;
    add_tenant(&state, "acme", TenantStatus::Active).await;
    add_role(&state, "acme", "elenco", Module::Stato, Level::Elenco).await;
    let user = add_user(&state, "acme", "mrossi", vec!["elenco".into()]).await;
    let cookie = tenant_cookie(&state, "acme", &user).await;

    let response = get(&state, "/acme/", Some(&cookie)).await;

    assert_forbidden_page(response).await;
}

/// Ruoli built-in del seed: `tenant-admin` vede la dashboard,
/// `privacy-admin` no.
#[tokio::test]
async fn builtin_roles_from_the_seed() {
    let (_mongo, state) = state().await;
    add_tenant(&state, "acme", TenantStatus::Active).await;
    let slug = TenantSlug::parse("acme").unwrap();
    yggdrasil_db::apply_pending(&state.mongo.tenant(&slug), &yggdrasil_acl::SEED_MIGRATIONS)
        .await
        .unwrap();
    let admin = add_user(&state, "acme", "admin", vec!["tenant-admin".into()]).await;
    let privacy = add_user(&state, "acme", "privacy", vec!["privacy-admin".into()]).await;

    let admin_cookie = tenant_cookie(&state, "acme", &admin).await;
    let response = get(&state, "/acme/", Some(&admin_cookie)).await;
    assert_eq!(response.status(), StatusCode::OK);

    let privacy_cookie = tenant_cookie(&state, "acme", &privacy).await;
    assert_forbidden_page(get(&state, "/acme/", Some(&privacy_cookie)).await).await;
}

/// Breakglass attivo: la stessa valutazione dell'estrattore `Authorized`
/// (livello `Scrittura` su ogni modulo), anche senza ruoli.
#[tokio::test]
async fn breakglass_grants_the_dashboard_without_roles() {
    let (_mongo, state) = state().await;
    add_tenant(&state, "acme", TenantStatus::Active).await;
    let user = add_user(&state, "acme", "mrossi", vec![]).await;
    let cookie = tenant_cookie(&state, "acme", &user).await;
    assert_forbidden_page(get(&state, "/acme/", Some(&cookie)).await).await;

    yggdrasil_acl::activate_breakglass(
        &state.mongo,
        yggdrasil_acl::BreakglassGrant {
            activated_by: "root".to_string(),
            elevated_user: user.clone(),
            scope: yggdrasil_acl::BreakglassScope::Tenant(TenantSlug::parse("acme").unwrap()),
            reason: "test".to_string(),
            expires_at: mongodb::bson::DateTime::from_millis(
                mongodb::bson::DateTime::now().timestamp_millis() + 3_600_000,
            ),
        },
        false,
    )
    .await
    .unwrap();

    let response = get(&state, "/acme/", Some(&cookie)).await;
    assert_eq!(response.status(), StatusCode::OK);
}

/// Review Focus 2: il cookie valido del tenant A non apre la dashboard del
/// tenant B, nemmeno se nel tenant B esiste un utente con lo stesso id e il
/// permesso.
#[tokio::test]
async fn cookie_of_tenant_a_on_tenant_b_redirects_to_b_login() {
    let (_mongo, state) = state().await;
    add_tenant(&state, "acme", TenantStatus::Active).await;
    add_tenant(&state, "beta", TenantStatus::Active).await;
    add_role(&state, "acme", "osservatore", Module::Stato, Level::Lettura).await;
    add_role(&state, "beta", "osservatore", Module::Stato, Level::Lettura).await;
    let user = add_user(&state, "acme", "mrossi", vec!["osservatore".into()]).await;
    assign_roles(
        &state.mongo,
        &TenantSlug::parse("beta").unwrap(),
        &user,
        vec!["osservatore".into()],
    )
    .await
    .unwrap();
    let cookie = tenant_cookie(&state, "acme", &user).await;
    assert_eq!(
        get(&state, "/acme/", Some(&cookie)).await.status(),
        StatusCode::OK
    );

    let response = get(&state, "/beta/", Some(&cookie)).await;

    assert_redirect(&response, "/beta/login");
}

#[tokio::test]
async fn session_of_a_deleted_user_redirects_to_login() {
    let (_mongo, state) = state().await;
    add_tenant(&state, "acme", TenantStatus::Active).await;
    add_role(&state, "acme", "osservatore", Module::Stato, Level::Lettura).await;
    let slug = TenantSlug::parse("acme").unwrap();
    // Sessione e ruoli di un utente senza documento in `users`.
    assign_roles(&state.mongo, &slug, "fantasma", vec!["osservatore".into()])
        .await
        .unwrap();
    let cookie = tenant_cookie(&state, "acme", "fantasma").await;

    let response = get(&state, "/acme/", Some(&cookie)).await;

    assert_redirect(&response, "/acme/login");
}

#[tokio::test]
async fn suspended_tenant_redirects_to_login() {
    let (_mongo, state) = state().await;
    add_tenant(&state, "acme", TenantStatus::Suspended).await;
    add_role(&state, "acme", "osservatore", Module::Stato, Level::Lettura).await;
    let user = add_user(&state, "acme", "mrossi", vec!["osservatore".into()]).await;
    let cookie = tenant_cookie(&state, "acme", &user).await;

    let response = get(&state, "/acme/", Some(&cookie)).await;

    assert_redirect(&response, "/acme/login");
}

/// Uno slug non valido non finisce mai nel `Location`: `%2F%2F` diventerebbe
/// `//host/login`, un redirect verso un altro sito.
#[tokio::test]
async fn invalid_tenant_segment_is_not_found_and_never_redirected() {
    let (_mongo, state) = state().await;

    for uri in [
        "/%2F%2Fevil.example/",
        "/Acme/",
        "/a%2Fb/",
        "/%2F%2Fevil.example/login",
        // Segmento codificato che decodificato sarebbe uno slug valido:
        // il percorso canonico è `/acme/`, questo no.
        "/%61cme/",
        "/%61cme/login",
        // Non UTF-8.
        "/%FF/",
        "/%FF/login",
    ] {
        let response = get(&state, uri, None).await;
        assert!(response.headers().get(header::LOCATION).is_none(), "{uri}");
        assert_not_found_page(response, uri).await;
    }
}

async fn assert_not_found_page(response: axum::response::Response, uri: &str) {
    assert_eq!(response.status(), StatusCode::NOT_FOUND, "{uri}");
    let body = html(response).await;
    assert!(body.contains("Pagina non trovata"), "{uri}: {body}");
    assert!(body.contains("/pkg/yggdrasil.css"), "{uri}: {body}");
    // Documento statico: `App` (e con essa la pagina protetta) non è mai
    // renderizzata dal fallback.
    assert!(!body.contains("yggdrasil.wasm"), "{uri}: {body}");
    assert!(!body.contains(">Dashboard<"), "{uri}: {body}");
}

#[tokio::test]
async fn unknown_paths_get_the_themed_404() {
    let (_mongo, state) = state().await;
    add_tenant(&state, "acme", TenantStatus::Active).await;
    add_role(&state, "acme", "osservatore", Module::Stato, Level::Lettura).await;
    let user = add_user(&state, "acme", "mrossi", vec!["osservatore".into()]).await;
    let cookie = tenant_cookie(&state, "acme", &user).await;

    for uri in [
        "/acme",
        "/acme/sconosciuta",
        "/platform",
        "/qualcosa/di/altro",
    ] {
        assert_not_found_page(get(&state, uri, None).await, uri).await;
        assert_not_found_page(get(&state, uri, Some(&cookie)).await, uri).await;
    }
}

#[tokio::test]
async fn root_redirects_to_the_default_tenant_login() {
    let (_mongo, state) = state().await;

    // Nessun tenant: login della piattaforma.
    assert_redirect(&get(&state, "/", None).await, "/platform/login");

    add_tenant(&state, "primo", TenantStatus::Active).await;
    add_tenant(&state, "secondo", TenantStatus::Active).await;
    assert_redirect(&get(&state, "/", None).await, "/primo/login");
}

/// MongoDB che non risponde: la pagina protetta risponde 503 con la pagina
/// temata, senza dettagli interni. Lo stato punta a una porta chiusa con
/// `serverSelectionTimeoutMS=300` nell'URI (opzione standard del driver),
/// così ogni operazione fallisce in 300 ms invece dei 30 s predefiniti.
#[tokio::test]
async fn unreachable_mongodb_gives_the_themed_503() {
    let ctx =
        yggdrasil_db::MongoContext::connect("mongodb://127.0.0.1:1/?serverSelectionTimeoutMS=300")
            .await
            .unwrap();
    let state = AppState {
        contacts_lookup: Default::default(),
        mongo: std::sync::Arc::new(ctx),
        key: common::test_cookie_key(),
        shutdown: tokio_util::sync::CancellationToken::new(),
        asterisk_reload: std::sync::Arc::new(tokio::sync::Notify::new()),
        asterisk_status: yggdrasil_asterisk_supervisor::status_channel().1,
        active_calls: tokio::sync::watch::channel(yggdrasil_ari::ActiveCalls::Unavailable).1,
        ari: None,
        hotdesk: Default::default(),
        services: Default::default(),
        security: Default::default(),
        backup: Default::default(),
        asterisk_config_dir: std::env::temp_dir(),
        asterisk_data_dir: std::env::temp_dir(),
        asterisk_control: yggdrasil_asterisk_supervisor::control_channel().0,
        sip_tls: Default::default(),
        provisioning: Default::default(),
        tftp: Default::default(),
    };
    let tenant = signed_cookie(&state, SESSION_COOKIE_NAME, "token-qualsiasi".to_string());
    let platform = signed_cookie(
        &state,
        PLATFORM_SESSION_COOKIE_NAME,
        "token-qualsiasi".to_string(),
    );

    for (uri, cookie) in [
        ("/acme/", Some(tenant.as_str())),
        ("/platform/", Some(platform.as_str())),
        ("/", None),
    ] {
        let started = std::time::Instant::now();
        let response = get(&state, uri, cookie).await;
        assert!(
            started.elapsed() < std::time::Duration::from_secs(10),
            "{uri}"
        );
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE, "{uri}");
        let body = html(response).await;
        assert!(body.contains("Servizio non disponibile"), "{uri}: {body}");
        assert!(body.contains("/pkg/yggdrasil.css"), "{uri}: {body}");
        for detail in ["127.0.0.1", "mongodb", "selection", "errore"] {
            assert!(!body.to_lowercase().contains(detail), "{uri}: {body}");
        }
    }
}

#[tokio::test]
async fn platform_dashboard_requires_a_platform_session() {
    let (_mongo, state) = state().await;
    add_tenant(&state, "acme", TenantStatus::Active).await;

    let response = get(&state, "/platform/", None).await;
    assert_redirect(&response, "/platform/login");

    // La sessione di un tenant non è una sessione di piattaforma.
    add_role(&state, "acme", "osservatore", Module::Stato, Level::Lettura).await;
    let user = add_user(&state, "acme", "mrossi", vec!["osservatore".into()]).await;
    let tenant = tenant_cookie(&state, "acme", &user).await;
    let response = get(&state, "/platform/", Some(&tenant)).await;
    assert_redirect(&response, "/platform/login");

    // Sessione di un amministratore esistente: dal fix round 1 del Task 5 la
    // guardia rimanda al login se l'amministratore non c'è più.
    let admin = yggdrasil_auth::platform_admin::create_platform_admin(
        &state.mongo.control(),
        "Amministratore",
        "root",
        None,
        "password123",
    )
    .await
    .unwrap();
    let platform = platform_cookie(&state, &admin.admin_id).await;
    let response = get(&state, "/platform/", Some(&platform)).await;
    assert_eq!(response.status(), StatusCode::OK);
    let body = html(response).await;
    assert!(body.contains("Piattaforma"), "{body}");

    // E la sessione di piattaforma non apre la dashboard di un tenant.
    let response = get(&state, "/acme/", Some(&platform)).await;
    assert_redirect(&response, "/acme/login");
}

#[tokio::test]
async fn login_pages_are_public() {
    let (_mongo, state) = state().await;
    add_tenant(&state, "acme", TenantStatus::Active).await;

    let response = get(&state, "/acme/login", None).await;
    assert_eq!(response.status(), StatusCode::OK);
    assert!(html(response).await.contains("Accedi"));

    let response = get(&state, "/platform/login", None).await;
    assert_eq!(response.status(), StatusCode::OK);
    assert!(html(response).await.contains("Accesso alla piattaforma"));
}

/// Chiamata del client WASM a una server function (`Accept: application/json`).
async fn server_fn(
    state: &AppState,
    path: &str,
    body: &str,
    cookie: &str,
) -> axum::response::Response {
    let request = axum::http::Request::builder()
        .method("POST")
        .uri(path)
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .header(header::ACCEPT, "application/json")
        .header(header::COOKIE, cookie)
        .body(axum::body::Body::from(body.to_string()))
        .unwrap();
    ui::router(state.clone()).oneshot(request).await.unwrap()
}

/// Imposta i campi `set` nel documento dell'utente `user_id` di `tenant`.
async fn set_user_fields(
    state: &AppState,
    tenant: &str,
    user_id: &str,
    set: mongodb::bson::Document,
) {
    state
        .mongo
        .tenant(&TenantSlug::parse(tenant).unwrap())
        .collection::<mongodb::bson::Document>("users")
        .update_one(
            mongodb::bson::doc! { "_id": user_id },
            mongodb::bson::doc! { "$set": set },
        )
        .await
        .unwrap();
}

/// Utente disattivato con una sessione aperta: la pagina rimanda al login,
/// la server function risponde 401, come senza sessione.
#[tokio::test]
async fn ui_disabled_user_unauthenticated() {
    let (_mongo, state) = state().await;
    add_tenant(&state, "acme", TenantStatus::Active).await;
    let user = add_user(&state, "acme", "mrossi", vec!["tenant-admin".into()]).await;
    let cookie = tenant_cookie(&state, "acme", &user).await;
    set_user_fields(
        &state,
        "acme",
        &user,
        mongodb::bson::doc! { "active": false },
    )
    .await;

    assert_redirect(&get(&state, "/acme/", Some(&cookie)).await, "/acme/login");
    let response = server_fn(&state, "/api/tenant_system_status", "tenant=acme", &cookie).await;
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
}

/// Sessione limitata (password da cambiare): una server function qualunque
/// risponde 403 e una pagina porta al cambio della password; il logout
/// resta possibile.
#[tokio::test]
async fn must_change_blocks_server_fn() {
    let (_mongo, state) = state().await;
    add_tenant(&state, "acme", TenantStatus::Active).await;
    add_role(&state, "acme", "osservatore", Module::Stato, Level::Lettura).await;
    let user = add_user(&state, "acme", "mrossi", vec!["osservatore".into()]).await;
    let cookie = tenant_cookie(&state, "acme", &user).await;
    let status = server_fn(&state, "/api/tenant_system_status", "tenant=acme", &cookie).await;
    assert_eq!(status.status(), StatusCode::OK);
    set_user_fields(
        &state,
        "acme",
        &user,
        mongodb::bson::doc! { "must_change_password": true },
    )
    .await;

    let status = server_fn(&state, "/api/tenant_system_status", "tenant=acme", &cookie).await;
    assert_eq!(status.status(), StatusCode::FORBIDDEN);
    assert_redirect(
        &get(&state, "/acme/", Some(&cookie)).await,
        "/acme/password",
    );

    let logout = server_fn(&state, "/api/tenant_logout", "tenant=acme", &cookie).await;
    assert!(logout.status().is_success(), "{}", logout.status());
    let sessions = state
        .mongo
        .tenant(&TenantSlug::parse("acme").unwrap())
        .collection::<mongodb::bson::Document>(TENANT_SESSIONS_COLLECTION)
        .count_documents(mongodb::bson::doc! {})
        .await
        .unwrap();
    assert_eq!(sessions, 0);
}
