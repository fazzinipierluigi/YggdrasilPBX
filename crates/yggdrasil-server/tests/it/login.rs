//! Login del tenant con la server function `POST /api/tenant_login`: il
//! cookie che emette e la sua validità sulle rotte dietro l'autenticazione
//! comune. Le rotte form `POST /{t}/login|logout` e `/platform/login|logout`
//! non esistono più (decisione 4 della revisione del 2026-12-14).

use crate::common;
use crate::common::ui::{cookie_pair_of, set_cookie_of, tenant_login};

use axum::Router;
use axum::http::StatusCode;
use axum::middleware;
use axum::response::IntoResponse;
use tower::ServiceExt;
use yggdrasil_auth::user::create_user;
use yggdrasil_db::{TenantDocument, TenantSlug, TenantStatus};
use yggdrasil_server::{AppState, ClientAddr, mount_with_tenant_prefix, resolve_tenant};

async fn setup_tenant_with_user(state: &AppState) {
    state
        .mongo
        .control()
        .collection::<TenantDocument>("tenants")
        .insert_one(TenantDocument {
            slug: "acme".to_string(),
            display_name: "Acme".to_string(),
            status: TenantStatus::Active,
            created_at: mongodb::bson::DateTime::now(),
        })
        .await
        .unwrap();
    let tenant_db = state.mongo.tenant(&TenantSlug::parse("acme").unwrap());
    create_user(&tenant_db, "Mario Rossi", "mrossi", None, "password123")
        .await
        .unwrap();
}

#[tokio::test]
async fn login_with_correct_credentials_sets_cookie() {
    let mongo = common::start().await;
    let state = AppState::for_tests(mongo.ctx);
    setup_tenant_with_user(&state).await;

    let response = tenant_login(&state, "acme", "mrossi", "password123").await;

    assert_eq!(response.status(), StatusCode::OK);
    let header_str = set_cookie_of(&response, "ygg_session")
        .expect("il login riuscito deve impostare il cookie di sessione");
    assert!(header_str.contains("HttpOnly"));
    assert!(header_str.contains("Secure"));
    assert!(header_str.contains("SameSite=Strict"));
    assert!(header_str.contains("Path=/"));
}

#[tokio::test]
async fn login_with_wrong_password_returns_401() {
    let mongo = common::start().await;
    let state = AppState::for_tests(mongo.ctx);
    setup_tenant_with_user(&state).await;

    let response = tenant_login(&state, "acme", "mrossi", "wrong").await;

    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn login_with_unknown_username_returns_same_401_as_wrong_password() {
    let mongo = common::start().await;
    let state = AppState::for_tests(mongo.ctx);
    setup_tenant_with_user(&state).await;

    let (wrong_status, _, wrong_body) =
        parts(tenant_login(&state, "acme", "mrossi", "wrong").await).await;
    let (status, _, body) =
        parts(tenant_login(&state, "acme", "nonexistent", "whatever").await).await;

    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(status, wrong_status);
    assert_eq!(body, wrong_body);
}

/// Login CSRF: un altro sito che invia il login non riceve il cookie (403,
/// nessun `Set-Cookie`, nessuna sessione); dalla stessa origine il login
/// riesce come sempre.
#[tokio::test]
async fn cross_site_login_post_is_rejected() {
    let mongo = common::start().await;
    let state = AppState::for_tests(mongo.ctx);
    setup_tenant_with_user(&state).await;
    let body = "tenant=acme&username=mrossi&password=password123";

    let response = common::ui::server_fn_post(
        &state,
        "/api/tenant_login",
        body,
        &[("origin", "https://evil.example"), ("host", "localhost")],
    )
    .await;
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    assert!(
        response
            .headers()
            .get(axum::http::header::SET_COOKIE)
            .is_none()
    );
    let tenant_db = state.mongo.tenant(&TenantSlug::parse("acme").unwrap());
    let sessions = tenant_db
        .collection::<mongodb::bson::Document>(yggdrasil_auth::session::TENANT_SESSIONS_COLLECTION)
        .count_documents(mongodb::bson::doc! {})
        .await
        .unwrap();
    assert_eq!(sessions, 0);

    let response = common::ui::server_fn_post(
        &state,
        "/api/tenant_login",
        body,
        &[
            ("origin", "http://localhost"),
            ("host", "localhost"),
            ("sec-fetch-site", "same-origin"),
        ],
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    assert!(set_cookie_of(&response, "ygg_session").is_some());
}

/// Le rotte form di login e logout sono tolte: un POST con credenziali
/// giuste riceve 404 o 405, come qualunque rotta inesistente, senza cookie
/// né sessione.
#[tokio::test]
async fn form_routes_are_gone() {
    let mongo = common::start().await;
    let dir = tempfile::tempdir().unwrap();
    let state = AppState {
        asterisk_config_dir: dir.path().to_path_buf(),
        asterisk_data_dir: dir.path().to_path_buf(),
        ..AppState::for_tests(mongo.ctx)
    };
    setup_tenant_with_user(&state).await;
    yggdrasil_auth::platform_admin::create_platform_admin(
        &state.mongo.control(),
        "Root",
        "root",
        None,
        "password123",
    )
    .await
    .unwrap();
    let app = yggdrasil_server::app_router(state.clone()).layer(axum::middleware::from_fn(
        |mut request: axum::extract::Request, next: axum::middleware::Next| async move {
            request
                .extensions_mut()
                .insert(ClientAddr(std::net::IpAddr::from([127, 0, 0, 1])));
            next.run(request).await
        },
    ));

    for (path, body) in [
        ("/acme/login", "username=mrossi&password=password123"),
        ("/acme/logout", ""),
        ("/platform/login", "username=root&password=password123"),
        ("/platform/logout", ""),
        ("/acme/non-esiste", "username=mrossi&password=password123"),
    ] {
        let request = axum::http::Request::builder()
            .method("POST")
            .uri(path)
            .header(
                axum::http::header::CONTENT_TYPE,
                "application/x-www-form-urlencoded",
            )
            .body(axum::body::Body::from(body))
            .unwrap();
        let response = app.clone().oneshot(request).await.unwrap();
        assert!(
            [StatusCode::NOT_FOUND, StatusCode::METHOD_NOT_ALLOWED].contains(&response.status()),
            "{path}: {}",
            response.status()
        );
        assert!(
            response
                .headers()
                .get(axum::http::header::SET_COOKIE)
                .is_none(),
            "{path}"
        );
    }
    let tenant_db = state.mongo.tenant(&TenantSlug::parse("acme").unwrap());
    let tenant_sessions = tenant_db
        .collection::<mongodb::bson::Document>(yggdrasil_auth::session::TENANT_SESSIONS_COLLECTION)
        .count_documents(mongodb::bson::doc! {})
        .await
        .unwrap();
    let platform_sessions = state
        .mongo
        .control()
        .collection::<mongodb::bson::Document>(
            yggdrasil_auth::session::PLATFORM_SESSIONS_COLLECTION,
        )
        .count_documents(mongodb::bson::doc! {})
        .await
        .unwrap();
    assert_eq!((tenant_sessions, platform_sessions), (0, 0));
}

fn app_state(ctx: yggdrasil_db::MongoContext) -> AppState {
    AppState::for_tests(ctx)
}

/// Una rotta della REST dietro l'autenticazione comune.
fn rest_router(state: AppState) -> Router {
    let protected = mount_with_tenant_prefix(
        Router::new().route("/whoami", axum::routing::get(|| async { "ok" })),
    )
    .layer(middleware::from_fn_with_state(
        state.clone(),
        yggdrasil_server::auth::authenticate_tenant_user,
    ))
    .layer(middleware::from_fn_with_state(
        state.clone(),
        resolve_tenant,
    ));
    protected.with_state(state)
}

async fn send(
    router: Router,
    request: axum::http::Request<axum::body::Body>,
) -> (StatusCode, axum::http::HeaderMap, String) {
    parts(router.oneshot(request).await.unwrap()).await
}

/// Stato, intestazioni e corpo di una risposta.
async fn parts(response: axum::response::Response) -> (StatusCode, axum::http::HeaderMap, String) {
    let status = response.status();
    let headers = response.headers().clone();
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    (status, headers, String::from_utf8_lossy(&body).to_string())
}

/// Valore in chiaro (firma verificata) del cookie di sessione `pair`.
fn session_value(state: &AppState, pair: &str) -> String {
    let mut headers = axum::http::HeaderMap::new();
    headers.insert(axum::http::header::COOKIE, pair.parse().unwrap());
    axum_extra::extract::cookie::SignedCookieJar::from_headers(&headers, state.key.clone())
        .get("ygg_session")
        .expect("cookie firmato con la chiave dell'app")
        .value()
        .to_string()
}

/// Cookie firmato con valore `value`, come lo manderebbe il browser.
fn signed_pair(state: &AppState, value: &str) -> String {
    let response = axum_extra::extract::cookie::SignedCookieJar::new(state.key.clone())
        .add(axum_extra::extract::cookie::Cookie::new(
            "ygg_session",
            value.to_string(),
        ))
        .into_response();
    response
        .headers()
        .get(axum::http::header::SET_COOKIE)
        .unwrap()
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string()
}

fn whoami(tenant: &str, cookie: &str) -> axum::http::Request<axum::body::Body> {
    axum::http::Request::builder()
        .uri(format!("/{tenant}/whoami"))
        .header(axum::http::header::COOKIE, cookie)
        .body(axum::body::Body::empty())
        .unwrap()
}

async fn only_session_token(state: &AppState) -> String {
    let tenant_db = state.mongo.tenant(&TenantSlug::parse("acme").unwrap());
    let sessions: Vec<yggdrasil_auth::session::Session> = futures::TryStreamExt::try_collect(
        tenant_db
            .collection::<yggdrasil_auth::session::Session>(
                yggdrasil_auth::session::TENANT_SESSIONS_COLLECTION,
            )
            .find(mongodb::bson::doc! {})
            .await
            .unwrap(),
    )
    .await
    .unwrap();
    assert_eq!(sessions.len(), 1);
    sessions[0].token.clone()
}

/// Il cookie emesso dal login porta lo slug del tenant: `<slug>.<token>`,
/// e vale sulla REST del tenant.
#[tokio::test]
async fn cookie_carries_slug() {
    let mongo = common::start().await;
    let state = app_state(mongo.ctx);
    setup_tenant_with_user(&state).await;

    let response = tenant_login(&state, "acme", "mrossi", "password123").await;

    assert_eq!(response.status(), StatusCode::OK);
    let pair = cookie_pair_of(&response, "ygg_session");
    let token = only_session_token(&state).await;
    assert_eq!(session_value(&state, &pair), format!("acme.{token}"));
    let (status, _, _) = send(rest_router(state.clone()), whoami("acme", &pair)).await;
    assert_eq!(status, StatusCode::OK);
}

/// Un cookie di prima (solo il token) resta valido sulle rotte di oggi.
#[tokio::test]
async fn legacy_cookie_still_valid_on_rest() {
    let mongo = common::start().await;
    let state = app_state(mongo.ctx);
    setup_tenant_with_user(&state).await;
    tenant_login(&state, "acme", "mrossi", "password123").await;
    let token = only_session_token(&state).await;

    let (status, _, _) = send(
        rest_router(state.clone()),
        whoami("acme", &signed_pair(&state, &token)),
    )
    .await;

    assert_eq!(status, StatusCode::OK);
}

/// Lo slug del cookie deve coincidere con il tenant del percorso: un token
/// valido di `acme` con lo slug di un altro tenant vale 401.
#[tokio::test]
async fn cookie_slug_must_match_path() {
    let mongo = common::start().await;
    let state = app_state(mongo.ctx);
    setup_tenant_with_user(&state).await;
    tenant_login(&state, "acme", "mrossi", "password123").await;
    let token = only_session_token(&state).await;

    let (status, _, _) = send(
        rest_router(state.clone()),
        whoami("acme", &signed_pair(&state, &format!("beta.{token}"))),
    )
    .await;

    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

/// Login di un utente disattivato con la password giusta: stessa risposta
/// (stato e corpo) delle credenziali sbagliate, nessuna sessione.
#[tokio::test]
async fn disabled_user_login_like_wrong_password() {
    let mongo = common::start().await;
    let state = app_state(mongo.ctx);
    setup_tenant_with_user(&state).await;
    let tenant_db = state.mongo.tenant(&TenantSlug::parse("acme").unwrap());
    let (wrong_status, wrong_headers, wrong_body) =
        parts(tenant_login(&state, "acme", "mrossi", "sbagliata").await).await;
    tenant_db
        .collection::<mongodb::bson::Document>("users")
        .update_one(
            mongodb::bson::doc! { "username": "mrossi" },
            mongodb::bson::doc! { "$set": { "active": false } },
        )
        .await
        .unwrap();

    let (status, headers, body) =
        parts(tenant_login(&state, "acme", "mrossi", "password123").await).await;

    assert_eq!(status, wrong_status);
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(body, wrong_body);
    assert!(headers.get(axum::http::header::SET_COOKIE).is_none());
    assert!(wrong_headers.get(axum::http::header::SET_COOKIE).is_none());
    let sessions = tenant_db
        .collection::<mongodb::bson::Document>(yggdrasil_auth::session::TENANT_SESSIONS_COLLECTION)
        .count_documents(mongodb::bson::doc! {})
        .await
        .unwrap();
    assert_eq!(sessions, 0);
}

/// Un login riuscito scrive `last_login_at`.
#[tokio::test]
async fn login_sets_last_login_at() {
    let mongo = common::start().await;
    let state = app_state(mongo.ctx);
    setup_tenant_with_user(&state).await;
    let tenant_db = state.mongo.tenant(&TenantSlug::parse("acme").unwrap());
    let before = yggdrasil_auth::user::find_user_by_username(&tenant_db, "mrossi")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(before.last_login_at, None);

    let status = tenant_login(&state, "acme", "mrossi", "password123")
        .await
        .status();

    assert_eq!(status, StatusCode::OK);
    let after = yggdrasil_auth::user::find_user_by_username(&tenant_db, "mrossi")
        .await
        .unwrap()
        .unwrap();
    let last = after.last_login_at.expect("last_login_at dopo il login");
    assert!(last >= before.created_at);
}
