//! Pagine di gestione della UI (Fase 1, pezzo 2): ogni pagina nuova risponde
//! come dichiarato in `UI_PAGES` (redirect al login senza sessione, 403 con
//! il livello subito inferiore, 200 con il livello dichiarato) e la
//! navigazione mostra solo le voci consentite dai permessi dell'utente,
//! calcolati dalla guardia.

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
use yggdrasil_server::ui_auth::{UI_PAGES, UiAccess};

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

async fn add_tenant(state: &AppState, slug: &str) {
    state
        .mongo
        .control()
        .collection::<TenantDocument>("tenants")
        .insert_one(TenantDocument {
            slug: slug.to_string(),
            display_name: slug.to_string(),
            status: TenantStatus::Active,
            created_at: mongodb::bson::DateTime::now(),
        })
        .await
        .unwrap();
}

/// Ruolo `role` con le grant indicate e un utente che ha solo quel ruolo;
/// restituisce il cookie di sessione dell'utente.
async fn user_with(state: &AppState, username: &str, grants: Vec<(Module, Level)>) -> String {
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
                .map(|(module, level)| GrantEntry { module, level })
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
    signed_cookie(state, SESSION_COOKIE_NAME, session.token)
}

async fn platform_cookie(state: &AppState) -> String {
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

async fn get(router: &axum::Router, uri: &str, cookie: Option<&str>) -> axum::response::Response {
    let mut request = axum::http::Request::builder().uri(uri);
    if let Some(cookie) = cookie {
        request = request.header(header::COOKIE, cookie);
    }
    router
        .clone()
        .oneshot(request.body(axum::body::Body::empty()).unwrap())
        .await
        .unwrap()
}

async fn body(response: axum::response::Response) -> String {
    let bytes = axum::body::to_bytes(response.into_body(), 16 * 1024 * 1024)
        .await
        .unwrap();
    String::from_utf8(bytes.to_vec()).unwrap()
}

fn location(response: &axum::response::Response) -> &str {
    response
        .headers()
        .get(header::LOCATION)
        .map(|value| value.to_str().unwrap())
        .unwrap_or_default()
}

/// Pagine del tenant: percorso di esempio, percorso dichiarato, modulo,
/// livello e titolo.
const TENANT_PAGES: &[(&str, &str, Module, Level, &str)] = &[
    (
        "/acme/admin/extensions",
        "/{tenant}/admin/extensions",
        Module::Extensions,
        Level::Elenco,
        "Interni",
    ),
    (
        "/acme/admin/extensions/new",
        "/{tenant}/admin/extensions/new",
        Module::Extensions,
        Level::Scrittura,
        "Nuovo interno",
    ),
    (
        "/acme/admin/extensions/100",
        "/{tenant}/admin/extensions/{number}",
        Module::Extensions,
        Level::Lettura,
        "Interno 100",
    ),
    (
        "/acme/admin/queues",
        "/{tenant}/admin/queues",
        Module::Queues,
        Level::Elenco,
        "Code",
    ),
    (
        "/acme/admin/queues/new",
        "/{tenant}/admin/queues/new",
        Module::Queues,
        Level::Scrittura,
        "Nuova coda",
    ),
    (
        "/acme/admin/queues/500",
        "/{tenant}/admin/queues/{number}",
        Module::Queues,
        Level::Lettura,
        "Coda 500",
    ),
    (
        "/acme/admin/trunks",
        "/{tenant}/admin/trunks",
        Module::Trunks,
        Level::Elenco,
        "Trunk",
    ),
    (
        "/acme/admin/trunks/new",
        "/{tenant}/admin/trunks/new",
        Module::Trunks,
        Level::Scrittura,
        "Nuovo trunk",
    ),
    (
        "/acme/admin/trunks/sede",
        "/{tenant}/admin/trunks/{name}",
        Module::Trunks,
        Level::Lettura,
        "Trunk sede",
    ),
    (
        "/acme/admin/outbound-routes",
        "/{tenant}/admin/outbound-routes",
        Module::Routes,
        Level::Elenco,
        "Rotte in uscita",
    ),
    (
        "/acme/admin/outbound-routes/new",
        "/{tenant}/admin/outbound-routes/new",
        Module::Routes,
        Level::Scrittura,
        "Nuova rotta in uscita",
    ),
    (
        "/acme/admin/outbound-routes/mobile",
        "/{tenant}/admin/outbound-routes/{name}",
        Module::Routes,
        Level::Lettura,
        "Rotta in uscita mobile",
    ),
    (
        "/acme/admin/inbound-routes",
        "/{tenant}/admin/inbound-routes",
        Module::Routes,
        Level::Elenco,
        "Rotte in entrata",
    ),
    (
        "/acme/admin/inbound-routes/new",
        "/{tenant}/admin/inbound-routes/new",
        Module::Routes,
        Level::Scrittura,
        "Nuova rotta in entrata",
    ),
    (
        "/acme/admin/inbound-routes/sede",
        "/{tenant}/admin/inbound-routes/{name}",
        Module::Routes,
        Level::Lettura,
        "Rotta in entrata sede",
    ),
    (
        "/acme/admin/calls",
        "/{tenant}/admin/calls",
        Module::ActiveCalls,
        Level::Elenco,
        "Chiamate attive",
    ),
    (
        "/acme/admin/cdr",
        "/{tenant}/admin/cdr",
        Module::Cdr,
        Level::Lettura,
        "Registro chiamate",
    ),
    (
        "/acme/admin/settings",
        "/{tenant}/admin/settings",
        Module::Cdr,
        Level::Lettura,
        "Impostazioni",
    ),
];

const PLATFORM_PAGES: &[(&str, &str)] = &[
    ("/platform/admin/trunks", "Trunk IP"),
    ("/platform/admin/calls", "Chiamate attive"),
];

fn below(level: Level) -> Level {
    match level {
        Level::Scrittura => Level::Lettura,
        Level::Lettura => Level::Elenco,
        Level::Elenco | Level::Nessuno => Level::Nessuno,
    }
}

/// La dichiarazione in `UI_PAGES` è quella attesa (modulo e livello
/// espliciti, kickoff §4.4).
#[test]
fn management_pages_are_declared_with_their_permission() {
    for (_, declared, module, level, _) in TENANT_PAGES {
        let page = UI_PAGES
            .iter()
            .find(|page| page.path == *declared)
            .unwrap_or_else(|| panic!("{declared} non dichiarata"));
        let UiAccess::Tenant(required) = page.access else {
            panic!("{declared}: accesso {:?}", page.access);
        };
        assert_eq!(required.module, *module, "{declared}");
        assert_eq!(required.level, *level, "{declared}");
    }
    for declared in ["/platform/admin/trunks", "/platform/admin/calls"] {
        let page = UI_PAGES
            .iter()
            .find(|page| page.path == declared)
            .unwrap_or_else(|| panic!("{declared} non dichiarata"));
        assert!(
            matches!(page.access, UiAccess::PlatformSession),
            "{declared}"
        );
    }
}

#[tokio::test]
async fn tenant_management_pages_answer_as_declared() {
    let (_mongo, state) = state().await;
    add_tenant(&state, "acme").await;
    let router = ui::router(state.clone());

    for (index, (uri, _, module, level, title)) in TENANT_PAGES.iter().enumerate() {
        let response = get(&router, uri, None).await;
        assert_eq!(response.status(), StatusCode::SEE_OTHER, "{uri}");
        assert_eq!(location(&response), "/acme/login", "{uri}");

        // Il livello subito inferiore sullo stesso modulo (e permessi alti
        // su altri moduli) non basta.
        let low = user_with(
            &state,
            &format!("basso{index}"),
            vec![(*module, below(*level)), (Module::Stato, Level::Scrittura)],
        )
        .await;
        let response = get(&router, uri, Some(&low)).await;
        assert_eq!(response.status(), StatusCode::FORBIDDEN, "{uri}");
        let html = body(response).await;
        assert!(html.contains("Accesso negato"), "{uri}: {html}");
        assert!(!html.contains(&format!(">{title}</h1>")), "{uri}: {html}");

        let exact = user_with(&state, &format!("esatto{index}"), vec![(*module, *level)]).await;
        let response = get(&router, uri, Some(&exact)).await;
        assert_eq!(response.status(), StatusCode::OK, "{uri}");
        let html = body(response).await;
        assert!(html.contains(&format!(">{title}</h1>")), "{uri}: {html}");
    }
}

#[tokio::test]
async fn platform_management_pages_require_the_platform_session() {
    let (_mongo, state) = state().await;
    add_tenant(&state, "acme").await;
    let router = ui::router(state.clone());
    let tenant = user_with(&state, "admin", vec![(Module::Trunks, Level::Scrittura)]).await;
    let platform = platform_cookie(&state).await;

    for (uri, title) in PLATFORM_PAGES {
        let response = get(&router, uri, None).await;
        assert_eq!(response.status(), StatusCode::SEE_OTHER, "{uri}");
        assert_eq!(location(&response), "/platform/login", "{uri}");

        // La sessione di un tenant non è una sessione di piattaforma.
        let response = get(&router, uri, Some(&tenant)).await;
        assert_eq!(response.status(), StatusCode::SEE_OTHER, "{uri}");
        assert_eq!(location(&response), "/platform/login", "{uri}");

        let response = get(&router, uri, Some(&platform)).await;
        assert_eq!(response.status(), StatusCode::OK, "{uri}");
        let html = body(response).await;
        assert!(html.contains(&format!(">{title}</h1>")), "{uri}: {html}");
        assert!(html.contains("href=\"/platform/admin/trunks\""), "{uri}");
        assert!(html.contains("href=\"/platform/admin/calls\""), "{uri}");
    }
}

/// La guardia mette nel contesto i livelli dei moduli dell'utente: la
/// navigazione mostra solo le voci che può aprire.
#[tokio::test]
async fn navigation_shows_only_the_entries_the_user_can_open() {
    let (_mongo, state) = state().await;
    add_tenant(&state, "acme").await;
    let router = ui::router(state.clone());

    let limited = user_with(
        &state,
        "limitato",
        vec![
            (Module::Extensions, Level::Elenco),
            (Module::Queues, Level::Lettura),
        ],
    )
    .await;
    let response = get(&router, "/acme/admin/extensions", Some(&limited)).await;
    assert_eq!(response.status(), StatusCode::OK);
    let html = body(response).await;
    assert!(html.contains("href=\"/acme/admin/extensions\""), "{html}");
    assert!(html.contains("href=\"/acme/admin/queues\""), "{html}");
    for absent in [
        "href=\"/acme/\"",
        "href=\"/acme/admin/trunks\"",
        "href=\"/acme/admin/outbound-routes\"",
        "href=\"/acme/admin/inbound-routes\"",
        "href=\"/acme/admin/calls\"",
        "href=\"/acme/admin/cdr\"",
        "href=\"/acme/admin/settings\"",
    ] {
        assert!(!html.contains(absent), "{absent}: {html}");
    }

    let admin = user_with(
        &state,
        "amministratore",
        vec![
            (Module::Stato, Level::Lettura),
            (Module::Extensions, Level::Scrittura),
            (Module::Queues, Level::Scrittura),
            (Module::Trunks, Level::Scrittura),
            (Module::Routes, Level::Scrittura),
            (Module::ActiveCalls, Level::Elenco),
            (Module::Cdr, Level::Scrittura),
        ],
    )
    .await;
    let response = get(&router, "/acme/", Some(&admin)).await;
    assert_eq!(response.status(), StatusCode::OK);
    let html = body(response).await;
    for href in [
        "/acme/",
        "/acme/admin/extensions",
        "/acme/admin/queues",
        "/acme/admin/trunks",
        "/acme/admin/outbound-routes",
        "/acme/admin/inbound-routes",
        "/acme/admin/calls",
        "/acme/admin/cdr",
        "/acme/admin/settings",
    ] {
        assert!(html.contains(&format!("href=\"{href}\"")), "{href}: {html}");
    }

    // Con `Cdr: Lettura` il registro c'è, le impostazioni (da modificare) no.
    let reader = user_with(&state, "lettore", vec![(Module::Cdr, Level::Lettura)]).await;
    let response = get(&router, "/acme/admin/cdr", Some(&reader)).await;
    assert_eq!(response.status(), StatusCode::OK);
    let html = body(response).await;
    assert!(html.contains("href=\"/acme/admin/cdr\""), "{html}");
    assert!(!html.contains("href=\"/acme/admin/settings\""), "{html}");
}
