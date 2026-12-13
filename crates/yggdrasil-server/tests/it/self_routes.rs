//! Inventario delle rotte personali: ogni rotta `/{tenant}/me…` servita a un
//! utente autenticato del tenant, senza permesso di modulo e solo sui propri
//! dati, ha una `SelfRoute` con il motivo. Il test fissa l'insieme esatto
//! (spec §10): una rotta personale nuova non passa senza dichiararla qui.
//! Il secondo test prova che ogni rotta chiede una sessione. Con MongoDB:
//! sotto `flock`.

use crate::common;

use axum::http::{Request, StatusCode, header};
use axum::response::IntoResponse;
use std::collections::BTreeSet;
use std::sync::Arc;
use tower::ServiceExt;
use yggdrasil_acl::SelfRoute;
use yggdrasil_db::{TenantDocument, TenantSlug, TenantStatus};
use yggdrasil_server::AppState;

const EXPECTED: [&str; 22] = [
    "DELETE /api/v1/me/contacts/{id}",
    "DELETE /api/v1/me/tokens/{id}",
    "GET /api/v1/credential",
    "GET /api/v1/events",
    "GET /api/v1/events/types",
    "GET /api/v1/me",
    "GET /api/v1/me/contacts",
    "GET /api/v1/me/contacts/export",
    "GET /api/v1/me/contacts/lookup",
    "GET /api/v1/me/contacts/{id}",
    "GET /api/v1/me/settings",
    "GET /api/v1/me/tokens",
    "GET /api/v1/me/tokens/{id}",
    "PATCH /api/v1/me/contacts/{id}",
    "PATCH /api/v1/me/settings",
    "POST /api/v1/me/contacts",
    "POST /api/v1/me/contacts/bulk-delete",
    "POST /api/v1/me/contacts/delete-all",
    "POST /api/v1/me/contacts/import",
    "POST /api/v1/me/password",
    "GET /{tenant}/me/contacts/export",
    "POST /{tenant}/me/contacts/import",
];

/// Le rotte interne del pannello (`panel_files`): quelle di `/api/v1` sono
/// servite dal router v1 e provate da `v1_self_routes_need_a_session`.
fn panel_routes() -> impl Iterator<Item = &'static str> {
    EXPECTED
        .into_iter()
        .filter(|route| !route.contains("/api/v1/"))
}

#[test]
fn self_routes_are_exactly_the_declared_ones() {
    // Riferimento al modulo che dichiara le rotte: il linker tiene il suo
    // oggetto e con lui le voci dell'inventario.
    let _ = yggdrasil_server::panel_files::router;
    let _ = yggdrasil_server::api_v1::router;

    let mut seen = BTreeSet::new();
    for route in inventory::iter::<SelfRoute>() {
        assert!(
            !route.reason.trim().is_empty(),
            "{} senza motivo",
            route.route
        );
        assert!(
            seen.insert(route.route),
            "{} dichiarata due volte",
            route.route
        );
    }
    assert_eq!(seen, BTreeSet::from(EXPECTED));
}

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

/// Percorso e metodo di una rotta dichiarata, con il tenant `acme`.
fn request_for(route: &str, cookie: Option<&str>) -> Request<axum::body::Body> {
    let (method, path) = route.split_once(' ').unwrap();
    let path = path
        .replace("{tenant}", "acme")
        .replace("{id}", "0123456789ab");
    let mut request = Request::builder().method(method).uri(path);
    if let Some(cookie) = cookie {
        request = request.header(header::COOKIE, cookie);
    }
    request.body(axum::body::Body::empty()).unwrap()
}

#[tokio::test]
async fn self_routes_need_a_session() {
    let mongo = common::start().await;
    let dir = tempfile::tempdir().unwrap();
    let state = state(&mongo, dir.path()).await;
    state
        .mongo
        .control()
        .collection::<TenantDocument>("tenants")
        .insert_one(TenantDocument {
            slug: "acme".to_string(),
            display_name: "acme".to_string(),
            status: TenantStatus::Active,
            created_at: mongodb::bson::DateTime::now(),
        })
        .await
        .unwrap();
    let db = state.mongo.tenant(&TenantSlug::parse("acme").unwrap());
    let app = || yggdrasil_server::panel_files::router(state.clone());

    // Senza cookie: 401 su ogni rotta, anche con i gestori ancora stub.
    for route in panel_routes() {
        let response = app().oneshot(request_for(route, None)).await.unwrap();
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED, "{route}");
    }

    // Un utente senza alcun ruolo supera la sessione e non incontra nessun
    // permesso di modulo: mai 401 né 403.
    let user = yggdrasil_auth::user::create_user(&db, "Senza", "senza-ruoli", None, "password123")
        .await
        .unwrap();
    let session = yggdrasil_auth::session::create_session(
        &db,
        yggdrasil_auth::session::TENANT_SESSIONS_COLLECTION,
        &user.user_id,
        std::time::Duration::from_secs(3600),
    )
    .await
    .unwrap();
    let cookie = axum_extra::extract::cookie::SignedCookieJar::new(state.key.clone())
        .add(axum_extra::extract::cookie::Cookie::new(
            yggdrasil_server::auth::SESSION_COOKIE_NAME,
            session.token,
        ))
        .into_response()
        .headers()
        .get(header::SET_COOKIE)
        .unwrap()
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string();
    for route in panel_routes() {
        let response = app()
            .oneshot(request_for(route, Some(&cookie)))
            .await
            .unwrap();
        assert_ne!(response.status(), StatusCode::UNAUTHORIZED, "{route}");
        assert_ne!(response.status(), StatusCode::FORBIDDEN, "{route}");
    }
}

/// Le rotte personali della v1: senza credenziale 401 col corpo unico.
#[tokio::test]
async fn v1_self_routes_need_a_session() {
    let mongo = common::start().await;
    let dir = tempfile::tempdir().unwrap();
    let state = state(&mongo, dir.path()).await;
    for route in EXPECTED
        .into_iter()
        .filter(|route| route.contains("/api/v1/"))
    {
        let response = yggdrasil_server::api_v1::router(state.clone())
            .oneshot(request_for(route, None))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED, "{route}");
    }
}
