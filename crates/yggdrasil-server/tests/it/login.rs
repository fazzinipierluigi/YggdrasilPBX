use crate::common;

use axum::Router;
use axum::http::StatusCode;
use axum::middleware;
use axum::response::IntoResponse;
use axum::routing::post;
use tower::ServiceExt;
use yggdrasil_auth::user::create_user;
use yggdrasil_db::{TenantDocument, TenantSlug, TenantStatus};
use yggdrasil_server::login::{tenant_login, tenant_logout};
use yggdrasil_server::{AppState, mount_with_tenant_prefix, resolve_tenant};

fn test_router(state: AppState) -> Router {
    let routes = Router::new()
        .route("/login", post(tenant_login))
        .route("/logout", post(tenant_logout));
    mount_with_tenant_prefix(routes)
        .layer(middleware::from_fn_with_state(
            state.clone(),
            resolve_tenant,
        ))
        .with_state(state)
}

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
    let state = AppState {
        contacts_lookup: Default::default(),
        mongo: std::sync::Arc::new(mongo.ctx),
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
    setup_tenant_with_user(&state).await;
    let router = test_router(state);

    let request = axum::http::Request::builder()
        .method("POST")
        .uri("/acme/login")
        .header(
            axum::http::header::CONTENT_TYPE,
            "application/x-www-form-urlencoded",
        )
        .body(axum::body::Body::from(
            "username=mrossi&password=password123",
        ))
        .unwrap();
    let response = router.oneshot(request).await.unwrap();

    assert_eq!(response.status(), StatusCode::OK);
    let header_str = response
        .headers()
        .get(axum::http::header::SET_COOKIE)
        .expect("il login riuscito deve impostare il cookie di sessione")
        .to_str()
        .unwrap();
    assert!(header_str.contains("HttpOnly"));
    assert!(header_str.contains("Secure"));
    assert!(header_str.contains("SameSite=Strict"));
    assert!(header_str.contains("Path=/"));
}

#[tokio::test]
async fn login_with_wrong_password_returns_401() {
    let mongo = common::start().await;
    let state = AppState {
        contacts_lookup: Default::default(),
        mongo: std::sync::Arc::new(mongo.ctx),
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
    setup_tenant_with_user(&state).await;
    let router = test_router(state);

    let request = axum::http::Request::builder()
        .method("POST")
        .uri("/acme/login")
        .header(
            axum::http::header::CONTENT_TYPE,
            "application/x-www-form-urlencoded",
        )
        .body(axum::body::Body::from("username=mrossi&password=wrong"))
        .unwrap();
    let response = router.oneshot(request).await.unwrap();

    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn login_with_unknown_username_returns_same_401_as_wrong_password() {
    let mongo = common::start().await;
    let state = AppState {
        contacts_lookup: Default::default(),
        mongo: std::sync::Arc::new(mongo.ctx),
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
    setup_tenant_with_user(&state).await;
    let router = test_router(state);

    let request = axum::http::Request::builder()
        .method("POST")
        .uri("/acme/login")
        .header(
            axum::http::header::CONTENT_TYPE,
            "application/x-www-form-urlencoded",
        )
        .body(axum::body::Body::from(
            "username=nonexistent&password=whatever",
        ))
        .unwrap();
    let response = router.oneshot(request).await.unwrap();

    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
}

/// Intestazioni d'origine di un POST: da un altro sito (CSRF) o dalla stessa
/// origine dell'host `localhost`.
const CROSS_SITE: &[(&str, &str)] = &[("origin", "https://evil.example"), ("host", "localhost")];
const SAME_ORIGIN: &[(&str, &str)] = &[
    ("origin", "http://localhost"),
    ("host", "localhost"),
    ("sec-fetch-site", "same-origin"),
];

fn login_request(headers: &[(&str, &str)]) -> axum::http::Request<axum::body::Body> {
    let mut request = axum::http::Request::builder()
        .method("POST")
        .uri("/acme/login")
        .header(
            axum::http::header::CONTENT_TYPE,
            "application/x-www-form-urlencoded",
        );
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    request
        .body(axum::body::Body::from(
            "username=mrossi&password=password123",
        ))
        .unwrap()
}

/// Login CSRF: il form di un altro sito che invia il login non riceve il
/// cookie (403, nessun `Set-Cookie`, nessuna sessione); dalla stessa origine
/// il login riesce come sempre.
#[tokio::test]
async fn cross_site_login_post_is_rejected() {
    let mongo = common::start().await;
    let state = AppState {
        contacts_lookup: Default::default(),
        mongo: std::sync::Arc::new(mongo.ctx),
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
    setup_tenant_with_user(&state).await;
    let router = test_router(state.clone());

    let response = router
        .clone()
        .oneshot(login_request(CROSS_SITE))
        .await
        .unwrap();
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

    let response = router.oneshot(login_request(SAME_ORIGIN)).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert!(
        response
            .headers()
            .get(axum::http::header::SET_COOKIE)
            .is_some()
    );
}

fn app_state(ctx: yggdrasil_db::MongoContext) -> AppState {
    AppState {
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
    }
}

/// Login e logout (fuori dall'autenticazione, come in `app_router`) più una
/// rotta della REST dietro l'autenticazione comune.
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
    test_router(state.clone()).merge(protected.with_state(state))
}

async fn send(
    router: Router,
    request: axum::http::Request<axum::body::Body>,
) -> (StatusCode, axum::http::HeaderMap, String) {
    let response = router.oneshot(request).await.unwrap();
    let status = response.status();
    let headers = response.headers().clone();
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    (status, headers, String::from_utf8_lossy(&body).to_string())
}

fn login_form(username: &str, password: &str) -> axum::http::Request<axum::body::Body> {
    axum::http::Request::builder()
        .method("POST")
        .uri("/acme/login")
        .header(
            axum::http::header::CONTENT_TYPE,
            "application/x-www-form-urlencoded",
        )
        .body(axum::body::Body::from(format!(
            "username={username}&password={password}"
        )))
        .unwrap()
}

/// Coppia `nome=valore` del `Set-Cookie` di sessione della risposta.
fn session_pair(headers: &axum::http::HeaderMap) -> String {
    headers
        .get_all(axum::http::header::SET_COOKIE)
        .iter()
        .map(|value| value.to_str().unwrap())
        .find(|value| value.starts_with("ygg_session="))
        .expect("il login deve impostare il cookie di sessione")
        .split(';')
        .next()
        .unwrap()
        .to_string()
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

    let (status, headers, _) = send(
        rest_router(state.clone()),
        login_form("mrossi", "password123"),
    )
    .await;

    assert_eq!(status, StatusCode::OK);
    let pair = session_pair(&headers);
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
    send(
        rest_router(state.clone()),
        login_form("mrossi", "password123"),
    )
    .await;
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
    send(
        rest_router(state.clone()),
        login_form("mrossi", "password123"),
    )
    .await;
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
    let (wrong_status, wrong_headers, wrong_body) = send(
        rest_router(state.clone()),
        login_form("mrossi", "sbagliata"),
    )
    .await;
    tenant_db
        .collection::<mongodb::bson::Document>("users")
        .update_one(
            mongodb::bson::doc! { "username": "mrossi" },
            mongodb::bson::doc! { "$set": { "active": false } },
        )
        .await
        .unwrap();

    let (status, headers, body) = send(
        rest_router(state.clone()),
        login_form("mrossi", "password123"),
    )
    .await;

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

    let (status, _, _) = send(
        rest_router(state.clone()),
        login_form("mrossi", "password123"),
    )
    .await;

    assert_eq!(status, StatusCode::OK);
    let after = yggdrasil_auth::user::find_user_by_username(&tenant_db, "mrossi")
        .await
        .unwrap()
        .unwrap();
    let last = after.last_login_at.expect("last_login_at dopo il login");
    assert!(last >= before.created_at);
}
