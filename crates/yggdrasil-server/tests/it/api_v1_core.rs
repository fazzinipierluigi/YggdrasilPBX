//! Scheletro dell'API v1 (spec Fase 4 §10.1): sessione dal cookie
//! `<slug>.<token>`, tenant dal cookie, intestazione `Yggdrasil-Tenant`,
//! controllo d'origine, permesso di rotta, errore unico, cursore e limite.
//! Si prova con la rotta `GET|POST /api/v1/_probe` (`Users: Elenco`), che
//! esiste solo nel router di prova. Con MongoDB: sotto `flock`.

use crate::common;

use axum::Router;
use axum::http::{Request, StatusCode, header};
use axum::response::IntoResponse;
use axum_extra::extract::cookie::{Cookie, SignedCookieJar};
use serde_json::Value;
use std::sync::Arc;
use tower::ServiceExt;
use yggdrasil_acl::{GrantEntry, Level, Module, Role, assign_roles};
use yggdrasil_db::{TenantDocument, TenantSlug, TenantStatus};
use yggdrasil_server::AppState;
use yggdrasil_server::api_v1::ApiError;
use yggdrasil_server::services::ServiceError;

async fn state(mongo: &common::TestMongo) -> AppState {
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
        asterisk_config_dir: std::env::temp_dir(),
        asterisk_data_dir: std::env::temp_dir(),
        asterisk_control: yggdrasil_asterisk_supervisor::control_channel().0,
        sip_tls: Default::default(),
        provisioning: Default::default(),
    }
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

/// Utente di `acme` con un ruolo che dà `Users: Elenco` (o nessun ruolo).
async fn add_user(state: &AppState, username: &str, with_role: bool) -> String {
    let slug = TenantSlug::parse("acme").unwrap();
    let db = state.mongo.tenant(&slug);
    let user = yggdrasil_auth::user::create_user(&db, username, username, None, "password123")
        .await
        .unwrap();
    if with_role {
        db.collection::<Role>("roles")
            .insert_one(Role {
                slug: "elenco-utenti".to_string(),
                name: "Elenco utenti".to_string(),
                description: None,
                priority: 10,
                is_system: false,
                grants: vec![GrantEntry {
                    module: Module::Users,
                    level: Level::Elenco,
                }],
            })
            .await
            .ok();
        assign_roles(
            &state.mongo,
            &slug,
            &user.user_id,
            vec!["elenco-utenti".into()],
        )
        .await
        .unwrap();
    }
    user.user_id
}

fn signed(state: &AppState, name: &str, value: String) -> String {
    SignedCookieJar::new(state.key.clone())
        .add(Cookie::new(name.to_string(), value))
        .into_response()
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

/// Cookie `<slug>.<token>` di una sessione del tenant `acme`.
async fn session_cookie(state: &AppState, user_id: &str) -> String {
    let slug = TenantSlug::parse("acme").unwrap();
    let session = yggdrasil_auth::session::create_session(
        &state.mongo.tenant(&slug),
        yggdrasil_auth::session::TENANT_SESSIONS_COLLECTION,
        user_id,
        std::time::Duration::from_secs(3600),
    )
    .await
    .unwrap();
    signed(
        state,
        yggdrasil_server::auth::SESSION_COOKIE_NAME,
        yggdrasil_auth::session::session_cookie_value(&slug, &session.token),
    )
}

fn app(state: &AppState) -> Router {
    yggdrasil_server::api_v1::probe_router(state.clone())
}

async fn send(
    state: &AppState,
    method: &str,
    uri: &str,
    cookie: Option<&str>,
    headers: &[(&str, &str)],
) -> (StatusCode, Value) {
    let mut request = Request::builder().method(method).uri(uri);
    if let Some(cookie) = cookie {
        request = request.header(header::COOKIE, cookie);
    }
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    let response = app(state)
        .oneshot(request.body(axum::body::Body::empty()).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 1 << 20)
        .await
        .unwrap();
    let body = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (status, body)
}

fn code(body: &Value) -> &str {
    body["error"]["code"].as_str().unwrap_or("")
}

/// Stato con il tenant `acme` attivo e un utente con `Users: Elenco`, più il
/// suo cookie.
async fn ready() -> (common::TestMongo, AppState, String) {
    let mongo = common::start().await;
    let state = state(&mongo).await;
    add_tenant(&state, "acme", TenantStatus::Active).await;
    let user = add_user(&state, "mrossi", true).await;
    let cookie = session_cookie(&state, &user).await;
    (mongo, state, cookie)
}

#[tokio::test]
async fn no_cookie_401_body() {
    let (_mongo, state, _) = ready().await;
    let (status, body) = send(&state, "GET", "/api/v1/_probe", None, &[]).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(code(&body), "unauthenticated");
    assert!(
        body["error"]["message"]
            .as_str()
            .is_some_and(|m| !m.is_empty())
    );
}

#[tokio::test]
async fn legacy_cookie_401_on_v1() {
    let mongo = common::start().await;
    let state = state(&mongo).await;
    add_tenant(&state, "acme", TenantStatus::Active).await;
    let user = add_user(&state, "mrossi", true).await;
    let slug = TenantSlug::parse("acme").unwrap();
    let session = yggdrasil_auth::session::create_session(
        &state.mongo.tenant(&slug),
        yggdrasil_auth::session::TENANT_SESSIONS_COLLECTION,
        &user,
        std::time::Duration::from_secs(3600),
    )
    .await
    .unwrap();
    // Il cookie di prima: solo il token, senza lo slug.
    let legacy = signed(
        &state,
        yggdrasil_server::auth::SESSION_COOKIE_NAME,
        session.token,
    );
    let (status, body) = send(&state, "GET", "/api/v1/_probe", Some(&legacy), &[]).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(code(&body), "unauthenticated");
}

#[tokio::test]
async fn suspended_tenant_401() {
    let (_mongo, state, cookie) = ready().await;
    state
        .mongo
        .control()
        .collection::<TenantDocument>("tenants")
        .update_one(
            mongodb::bson::doc! { "_id": "acme" },
            mongodb::bson::doc! { "$set": { "status": "suspended" } },
        )
        .await
        .unwrap();
    let (status, body) = send(&state, "GET", "/api/v1/_probe", Some(&cookie), &[]).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(code(&body), "unauthenticated");
}

#[tokio::test]
async fn tenant_header_mismatch_403() {
    let (_mongo, state, cookie) = ready().await;
    let (status, body) = send(
        &state,
        "GET",
        "/api/v1/_probe",
        Some(&cookie),
        &[("Yggdrasil-Tenant", "beta")],
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(code(&body), "tenant_mismatch");
}

#[tokio::test]
async fn tenant_header_match_ok() {
    let (_mongo, state, cookie) = ready().await;
    let (status, _) = send(
        &state,
        "GET",
        "/api/v1/_probe",
        Some(&cookie),
        &[("Yggdrasil-Tenant", "acme")],
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = send(&state, "GET", "/api/v1/_probe", Some(&cookie), &[]).await;
    assert_eq!(status, StatusCode::OK);
}

#[tokio::test]
async fn forbidden_body() {
    let mongo = common::start().await;
    let state = state(&mongo).await;
    add_tenant(&state, "acme", TenantStatus::Active).await;
    let user = add_user(&state, "senza-ruoli", false).await;
    let cookie = session_cookie(&state, &user).await;
    let (status, body) = send(&state, "GET", "/api/v1/_probe", Some(&cookie), &[]).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(code(&body), "forbidden");
    assert!(body["error"].get("field").is_none());
}

#[tokio::test]
async fn limited_session_403_password_change_required() {
    let (_mongo, state, cookie) = ready().await;
    state
        .mongo
        .tenant(&TenantSlug::parse("acme").unwrap())
        .collection::<mongodb::bson::Document>("users")
        .update_many(
            mongodb::bson::doc! {},
            mongodb::bson::doc! { "$set": { "must_change_password": true } },
        )
        .await
        .unwrap();
    let (status, body) = send(&state, "GET", "/api/v1/_probe", Some(&cookie), &[]).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(code(&body), "password_change_required");
}

#[tokio::test]
async fn platform_cookie_not_tenant() {
    let (_mongo, state, _) = ready().await;
    let control = state.mongo.control();
    let session = yggdrasil_auth::session::create_session(
        &control,
        yggdrasil_auth::session::PLATFORM_SESSIONS_COLLECTION,
        "admin-1",
        std::time::Duration::from_secs(3600),
    )
    .await
    .unwrap();
    let cookie = signed(
        &state,
        yggdrasil_server::platform_auth::PLATFORM_SESSION_COOKIE_NAME,
        session.token,
    );
    let (status, body) = send(&state, "GET", "/api/v1/_probe", Some(&cookie), &[]).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(code(&body), "unauthenticated");
}

#[tokio::test]
async fn cross_site_write_refused() {
    let (_mongo, state, cookie) = ready().await;
    let (status, body) = send(
        &state,
        "POST",
        "/api/v1/_probe",
        Some(&cookie),
        &[("Sec-Fetch-Site", "cross-site")],
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(code(&body), "forbidden");
    // Senza intestazioni d'origine (client che non è un browser) passa.
    let (status, _) = send(&state, "POST", "/api/v1/_probe", Some(&cookie), &[]).await;
    assert_eq!(status, StatusCode::OK);
    // Le letture non sono controllate.
    let (status, _) = send(
        &state,
        "GET",
        "/api/v1/_probe",
        Some(&cookie),
        &[("Sec-Fetch-Site", "cross-site")],
    )
    .await;
    assert_eq!(status, StatusCode::OK);
}

#[tokio::test]
async fn cursor_roundtrip_and_garbage() {
    let (_mongo, state, cookie) = ready().await;
    let cursor = yggdrasil_server::api_v1::Cursor::encode("mrossi");
    assert!(!cursor.contains('='));
    assert_eq!(
        yggdrasil_server::api_v1::Cursor::decode(&cursor).unwrap(),
        "mrossi"
    );
    let (status, body) = send(
        &state,
        "GET",
        &format!("/api/v1/_probe?cursor={cursor}&limit=7"),
        Some(&cookie),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["after"], "mrossi");
    assert_eq!(body["limit"], 7);

    let (status, body) = send(
        &state,
        "GET",
        "/api/v1/_probe?cursor=!!non-un-cursore!!",
        Some(&cookie),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(code(&body), "validation");
    assert_eq!(body["error"]["field"], "cursor");
}

#[tokio::test]
async fn limit_over_200_is_400() {
    let (_mongo, state, cookie) = ready().await;
    let (status, body) = send(&state, "GET", "/api/v1/_probe", Some(&cookie), &[]).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["limit"], 50);
    let (status, body) = send(
        &state,
        "GET",
        "/api/v1/_probe?limit=200",
        Some(&cookie),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["limit"], 200);
    for bad in ["201", "0", "abc"] {
        let (status, body) = send(
            &state,
            "GET",
            &format!("/api/v1/_probe?limit={bad}"),
            Some(&cookie),
            &[],
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "limit={bad}");
        assert_eq!(code(&body), "validation");
        assert_eq!(body["error"]["field"], "limit");
    }
}

/// Ogni variante di `ServiceError` ha il suo codice (un solo punto di
/// traduzione). Non serve MongoDB.
#[tokio::test]
async fn service_error_mapping() {
    use yggdrasil_telephony::provisioning::KeyError;
    use yggdrasil_telephony::provisioning::custom::TemplateError;

    let s = |text: &str| text.to_string();
    let cases: Vec<(ServiceError, StatusCode, &str)> = vec![
        (
            ServiceError::Invalid {
                field: "email",
                message: s("x"),
            },
            StatusCode::UNPROCESSABLE_ENTITY,
            "validation",
        ),
        (
            // Pezzo 7a (spec §6.4): 422 come ogni errore dei dati.
            ServiceError::Malformed {
                field: "slug",
                message: s("x"),
            },
            StatusCode::UNPROCESSABLE_ENTITY,
            "validation",
        ),
        (ServiceError::NotFound, StatusCode::NOT_FOUND, "not_found"),
        (
            ServiceError::ReferenceMissing {
                field: "roles",
                message: s("x"),
            },
            StatusCode::UNPROCESSABLE_ENTITY,
            "validation",
        ),
        (
            ServiceError::Duplicate { field: "username" },
            StatusCode::CONFLICT,
            "duplicate",
        ),
        (
            ServiceError::Conflict {
                field: "mac",
                message: s("x"),
            },
            StatusCode::CONFLICT,
            "conflict",
        ),
        (
            ServiceError::InUse {
                by: vec![s("mrossi")],
            },
            StatusCode::CONFLICT,
            "in_use",
        ),
        (
            ServiceError::HostUnavailable { message: s("x") },
            StatusCode::CONFLICT,
            "conflict",
        ),
        (
            ServiceError::HostHeld { by: vec![] },
            StatusCode::CONFLICT,
            "conflict",
        ),
        (ServiceError::Modified, StatusCode::CONFLICT, "conflict"),
        (
            // Pezzo 7a (spec §6.4): `unavailable` con il messaggio.
            ServiceError::Unavailable { message: s("x") },
            StatusCode::SERVICE_UNAVAILABLE,
            "unavailable",
        ),
        (
            ServiceError::TooLarge {
                field: "file",
                message: s("x"),
            },
            StatusCode::PAYLOAD_TOO_LARGE,
            "validation",
        ),
        (
            ServiceError::NoSpace { message: s("x") },
            StatusCode::INSUFFICIENT_STORAGE,
            "insufficient_storage",
        ),
        (
            ServiceError::TooMany { message: s("x") },
            StatusCode::UNPROCESSABLE_ENTITY,
            "validation",
        ),
        (
            ServiceError::FileMissing { message: s("x") },
            StatusCode::NOT_FOUND,
            "not_found",
        ),
        (
            ServiceError::LockOut { ip: s("10.0.0.1") },
            StatusCode::CONFLICT,
            "conflict",
        ),
        (
            ServiceError::Busy { message: s("x") },
            StatusCode::CONFLICT,
            "conflict",
        ),
        (
            ServiceError::Failed { message: s("x") },
            StatusCode::INTERNAL_SERVER_ERROR,
            "internal",
        ),
        (
            ServiceError::KeyErrors(vec![KeyError {
                module: 0,
                index: 1,
                message: s("x"),
            }]),
            StatusCode::UNPROCESSABLE_ENTITY,
            "validation",
        ),
        (
            ServiceError::TemplateErrors(vec![TemplateError {
                line: Some(1),
                message: s("x"),
            }]),
            StatusCode::UNPROCESSABLE_ENTITY,
            "validation",
        ),
        (
            ServiceError::RenderBusy,
            StatusCode::SERVICE_UNAVAILABLE,
            "unavailable",
        ),
        (ServiceError::Forbidden, StatusCode::FORBIDDEN, "forbidden"),
        (
            ServiceError::LastUserManager,
            StatusCode::CONFLICT,
            "last_user_manager",
        ),
        (
            ServiceError::PasswordChangeRequired,
            StatusCode::FORBIDDEN,
            "password_change_required",
        ),
        (
            ServiceError::UnsupportedAuthSource,
            StatusCode::CONFLICT,
            "unsupported_auth_source",
        ),
        (
            ServiceError::Internal,
            StatusCode::INTERNAL_SERVER_ERROR,
            "internal",
        ),
    ];
    for (error, status, expected) in cases {
        let label = format!("{error:?}");
        let response = ApiError::from(error).into_response();
        assert_eq!(response.status(), status, "{label}");
        let bytes = axum::body::to_bytes(response.into_body(), 1 << 20)
            .await
            .unwrap();
        let body: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(body["error"]["code"], expected, "{label}");
        assert!(
            body["error"]["message"]
                .as_str()
                .is_some_and(|m| !m.is_empty()),
            "{label}"
        );
    }

    // `field` solo per gli errori di validazione e di duplicato; `users` solo
    // per `in_use`.
    let value = |error: ServiceError| async move {
        let response = ApiError::from(error).into_response();
        let bytes = axum::body::to_bytes(response.into_body(), 1 << 20)
            .await
            .unwrap();
        serde_json::from_slice::<Value>(&bytes).unwrap()
    };
    let body = value(ServiceError::Duplicate { field: "username" }).await;
    assert_eq!(body["error"]["field"], "username");
    let body = value(ServiceError::InUse {
        by: vec![s("a"), s("b")],
    })
    .await;
    assert_eq!(body["error"]["users"], serde_json::json!(["a", "b"]));
    assert!(body["error"].get("field").is_none());
    let body = value(ServiceError::Malformed {
        field: "number",
        message: s("x"),
    })
    .await;
    assert_eq!(body["error"]["field"], "number");
    let body = value(ServiceError::Unavailable {
        message: s("Asterisk non raggiungibile"),
    })
    .await;
    assert_eq!(body["error"]["message"], "Asterisk non raggiungibile");
    let body = value(ServiceError::NotFound).await;
    assert!(body["error"].get("field").is_none());
    assert!(body["error"].get("users").is_none());

    // Pezzo 8a (spec §19): righe dei tasti e del file personalizzato in
    // `rows`, spazio esaurito 507 col messaggio del servizio, render
    // occupato 503 con `Retry-After: 5`.
    let body = value(ServiceError::KeyErrors(vec![KeyError {
        module: 1,
        index: 3,
        message: s("numero non valido"),
    }]))
    .await;
    assert_eq!(body["error"]["code"], "validation");
    assert_eq!(body["error"]["message"], "Alcuni tasti non sono validi.");
    assert_eq!(
        body["error"]["rows"],
        serde_json::json!([{"module": 1, "index": 3, "message": "numero non valido"}])
    );
    let body = value(ServiceError::TemplateErrors(vec![
        TemplateError {
            line: Some(2),
            message: s("riga non valida"),
        },
        TemplateError {
            line: None,
            message: s("file vuoto"),
        },
    ]))
    .await;
    assert_eq!(
        body["error"]["rows"],
        serde_json::json!([
            {"line": 2, "message": "riga non valida"},
            {"line": null, "message": "file vuoto"}
        ])
    );
    let body = value(ServiceError::NoSpace {
        message: s("Servono 10 MiB, ne restano 2."),
    })
    .await;
    assert_eq!(body["error"]["code"], "insufficient_storage");
    assert_eq!(body["error"]["message"], "Servono 10 MiB, ne restano 2.");
    let response = ApiError::from(ServiceError::RenderBusy).into_response();
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(
        response
            .headers()
            .get("retry-after")
            .and_then(|v| v.to_str().ok()),
        Some("5")
    );

    // Pezzo 8b (spec §17.1): l'anti-chiusura dice quale indirizzo resterebbe
    // fuori; codici nuovi `operation_failed` (500) e `restart_required` (409).
    let body = value(ServiceError::LockOut {
        ip: s("198.51.100.7"),
    })
    .await;
    assert_eq!(body["error"]["code"], "conflict");
    assert_eq!(
        body["error"]["message"],
        "Il salvataggio escluderebbe il tuo indirizzo 198.51.100.7 dal pannello della piattaforma."
    );
    let response = ApiError::operation_failed("Backup non riuscito.").into_response();
    assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
    let bytes = axum::body::to_bytes(response.into_body(), 1 << 20)
        .await
        .unwrap();
    let body: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(body["error"]["code"], "operation_failed");
    assert_eq!(body["error"]["message"], "Backup non riuscito.");
    let response =
        ApiError::restart_required("confirm_restart", "Serve il riavvio.").into_response();
    assert_eq!(response.status(), StatusCode::CONFLICT);
    let bytes = axum::body::to_bytes(response.into_body(), 1 << 20)
        .await
        .unwrap();
    let body: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(body["error"]["code"], "restart_required");
    assert_eq!(body["error"]["field"], "confirm_restart");
}

/// Il cookie del pannello dà un chiamante `Session`, con l'utente come nome
/// d'audit (rotta di prova).
#[tokio::test]
async fn cookie_session_is_session_caller() {
    let mongo = common::start().await;
    let state = state(&mongo).await;
    add_tenant(&state, "acme", TenantStatus::Active).await;
    let user = add_user(&state, "mrossi", true).await;
    let cookie = session_cookie(&state, &user).await;
    let (status, body) = send(&state, "GET", "/api/v1/_probe", Some(&cookie), &[]).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["caller"], "session");
    assert_eq!(body["audit_name"], user.as_str());
}

/// Ogni 401 porta `WWW-Authenticate: Bearer`; un 403 no.
#[tokio::test]
async fn unauthenticated_has_www_authenticate() {
    let (_mongo, state, _) = ready().await;
    let response = app(&state)
        .oneshot(
            Request::builder()
                .uri("/api/v1/_probe")
                .body(axum::body::Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(
        response.headers().get(header::WWW_AUTHENTICATE).unwrap(),
        "Bearer"
    );
    for error in [
        ApiError::unauthenticated(),
        ApiError::token_expired(),
        ApiError::token_revoked(),
        ApiError::application_disabled(),
    ] {
        let response = error.into_response();
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
        assert_eq!(
            response.headers().get(header::WWW_AUTHENTICATE).unwrap(),
            "Bearer"
        );
    }
    let response = ApiError::user_required().into_response();
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    assert!(response.headers().get(header::WWW_AUTHENTICATE).is_none());
    let response = ApiError::forbidden().into_response();
    assert!(response.headers().get(header::WWW_AUTHENTICATE).is_none());
}

/// Codici nuovi dell'errore unico: `rate_limited` con `Retry-After`,
/// `import_rejected` con le righe dentro `error`, `limit_reached` dal
/// servizio.
#[tokio::test]
async fn new_error_codes() {
    let response = ApiError::rate_limited(3).into_response();
    assert_eq!(response.status(), StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(response.headers().get(header::RETRY_AFTER).unwrap(), "3");
    let response = ApiError::rate_limited(0).into_response();
    assert_eq!(response.headers().get(header::RETRY_AFTER).unwrap(), "1");
    let bytes = axum::body::to_bytes(response.into_body(), 1 << 20)
        .await
        .unwrap();
    let body: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(code(&body), "rate_limited");

    let rows = vec![serde_json::json!({ "row": 2, "message": "x" })];
    let response = ApiError::import_rejected(rows.clone()).into_response();
    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let bytes = axum::body::to_bytes(response.into_body(), 1 << 20)
        .await
        .unwrap();
    let body: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(code(&body), "import_rejected");
    assert_eq!(body["error"]["rows"], Value::Array(rows));

    let api = ApiError::from(ServiceError::LimitReached {
        message: "troppi".to_string(),
    });
    assert_eq!(api.status, StatusCode::CONFLICT);
    assert_eq!(api.code, "limit_reached");
    assert_eq!(api.message, "troppi");
    assert_eq!(ApiError::user_required().code, "user_required");
    assert_eq!(ApiError::token_expired().code, "token_expired");
    assert_eq!(ApiError::token_revoked().code, "token_revoked");
    assert_eq!(
        ApiError::application_disabled().code,
        "application_disabled"
    );
}
