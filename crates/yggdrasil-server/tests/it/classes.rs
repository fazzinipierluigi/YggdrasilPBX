//! API delle classi di servizio (`classes::router`): CRUD sotto
//! `/{tenant}/classes-of-service` con i permessi del modulo `Routes`
//! (`Elenco` per vederle, `Scrittura` per modificarle), rigenerazione della
//! configurazione a ogni scrittura. Stesso stile di `tests/call_routes.rs`.

use crate::common;

use axum::Router;
use axum::http::StatusCode;
use tower::ServiceExt;
use yggdrasil_acl::{GrantEntry, Level, Module, PermissionDeclaration, Role, assign_roles};
use yggdrasil_db::{TenantDocument, TenantSlug, TenantStatus};
use yggdrasil_server::AppState;

const FORM: &str = "application/x-www-form-urlencoded";

async fn state(mongo: &common::TestMongo, config_dir: &std::path::Path) -> AppState {
    AppState {
        contacts_lookup: Default::default(),
        mongo: std::sync::Arc::new(
            yggdrasil_db::MongoContext::connect(&mongo.uri)
                .await
                .unwrap(),
        ),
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
        asterisk_config_dir: config_dir.to_path_buf(),
        asterisk_data_dir: config_dir.to_path_buf(),
        asterisk_control: yggdrasil_asterisk_supervisor::control_channel().0,
        sip_tls: Default::default(),
        provisioning: Default::default(),
        tftp: Default::default(),
    }
}

async fn setup_tenant(state: &AppState, tenant: &str, user_id: &str, grants: Vec<GrantEntry>) {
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
    let db = state.mongo.tenant(&slug);
    yggdrasil_db::apply_pending(&db, &yggdrasil_telephony::TELEPHONY_MIGRATIONS)
        .await
        .unwrap();
    db.collection::<Role>("roles")
        .insert_one(Role {
            slug: "test-role".to_string(),
            name: "Test Role".to_string(),
            description: None,
            priority: 10,
            is_system: false,
            grants,
        })
        .await
        .unwrap();
    assign_roles(&state.mongo, &slug, user_id, vec!["test-role".to_string()])
        .await
        .unwrap();
}

fn grant(module: Module, level: Level) -> GrantEntry {
    GrantEntry { module, level }
}

async fn login_session_cookie(state: &AppState, tenant: &str, user_id: &str) -> String {
    let slug = TenantSlug::parse(tenant).unwrap();
    common::ensure_user(&state.mongo.tenant(&slug), user_id).await;
    let session = yggdrasil_auth::session::create_session(
        &state.mongo.tenant(&slug),
        yggdrasil_auth::session::TENANT_SESSIONS_COLLECTION,
        user_id,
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
    jar.into_response()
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

fn app(state: AppState) -> Router {
    Router::new()
        .merge(yggdrasil_server::classes::router(state.clone()))
        .merge(yggdrasil_server::call_routes::router(state.clone()))
        .merge(yggdrasil_server::extensions::router(state))
}

async fn send(
    router: &Router,
    method: &str,
    uri: &str,
    cookie: Option<&str>,
    body: Option<&str>,
) -> (StatusCode, String) {
    let mut request = axum::http::Request::builder().method(method).uri(uri);
    if let Some(cookie) = cookie {
        request = request.header(axum::http::header::COOKIE, cookie);
    }
    let request = match body {
        Some(body) => request
            .header(axum::http::header::CONTENT_TYPE, FORM)
            .body(axum::body::Body::from(body.to_string())),
        None => request.body(axum::body::Body::empty()),
    }
    .unwrap();
    let response = router.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    (status, String::from_utf8_lossy(&bytes).to_string())
}

fn json(body: &str) -> serde_json::Value {
    serde_json::from_str(body).unwrap_or(serde_json::Value::Null)
}

async fn create_routes(db: &mongodb::Database, names: &[(&str, u32, &str)]) {
    yggdrasil_telephony::trunk::create_trunk(db, "prov", "P", "sip.provider.test", 5060, "u", "p")
        .await
        .unwrap();
    for (name, priority, pattern) in names {
        yggdrasil_telephony::route::create_outbound_route(
            db,
            name,
            *priority,
            pattern,
            0,
            "",
            &yggdrasil_telephony::route::TrunkGroup::single("prov"),
            None,
        )
        .await
        .unwrap();
    }
}

async fn reload_notified(state: &AppState) -> bool {
    tokio::time::timeout(
        std::time::Duration::from_millis(200),
        state.asterisk_reload.notified(),
    )
    .await
    .is_ok()
}

#[tokio::test]
async fn class_crud_regenerates_the_config() {
    let tmp = tempfile::tempdir().unwrap();
    let mongo = common::start().await;
    let state = state(&mongo, tmp.path()).await;
    setup_tenant(
        &state,
        "acme",
        "user-1",
        vec![
            grant(Module::Routes, Level::Scrittura),
            grant(Module::Extensions, Level::Scrittura),
        ],
    )
    .await;
    let db = state.mongo.tenant(&TenantSlug::parse("acme").unwrap());
    create_routes(&db, &[("nazionali", 10, "_0X."), ("internaz", 5, "_00X.")]).await;
    let cookie = login_session_cookie(&state, "acme", "user-1").await;
    let router = app(state.clone());

    let (status, body) = send(
        &router,
        "POST",
        "/acme/classes-of-service",
        Some(&cookie),
        Some("name=base&description=Solo+nazionali&allowed_routes=nazionali"),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert_eq!(
        json(&body),
        serde_json::json!({
            "name": "base",
            "description": "Solo nazionali",
            "allowed_routes": ["nazionali"],
        })
    );
    assert!(reload_notified(&state).await);
    let conf = std::fs::read_to_string(tmp.path().join("extensions.conf")).unwrap();
    assert!(conf.contains("[tenant-acme-cos_base]"), "{conf}");

    let (status, body) = send(
        &router,
        "PUT",
        "/acme/classes-of-service/base",
        Some(&cookie),
        Some("description=&allowed_routes=nazionali,internaz"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(reload_notified(&state).await);

    let (status, body) = send(
        &router,
        "GET",
        "/acme/classes-of-service",
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        json(&body),
        serde_json::json!([{
            "name": "base",
            "description": null,
            "allowed_routes": ["nazionali", "internaz"],
        }])
    );

    let (status, _) = send(
        &router,
        "DELETE",
        "/acme/classes-of-service/base",
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(reload_notified(&state).await);
    let (status, _) = send(
        &router,
        "GET",
        "/acme/classes-of-service/base",
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

/// Una rotta cancellata sparisce dalla classe mostrata (Review Focus 1):
/// l'elenco e il dettaglio riportano solo le rotte che esistono ancora.
#[tokio::test]
async fn deleted_route_disappears_from_the_class() {
    let tmp = tempfile::tempdir().unwrap();
    let mongo = common::start().await;
    let state = state(&mongo, tmp.path()).await;
    setup_tenant(
        &state,
        "acme",
        "user-1",
        vec![grant(Module::Routes, Level::Scrittura)],
    )
    .await;
    let db = state.mongo.tenant(&TenantSlug::parse("acme").unwrap());
    create_routes(&db, &[("nazionali", 10, "_0X."), ("internaz", 5, "_00X.")]).await;
    let cookie = login_session_cookie(&state, "acme", "user-1").await;
    let router = app(state.clone());

    let (status, _) = send(
        &router,
        "POST",
        "/acme/classes-of-service",
        Some(&cookie),
        Some("name=base&allowed_routes=nazionali,internaz"),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let (status, _) = send(
        &router,
        "DELETE",
        "/acme/outbound-routes/internaz",
        Some(&cookie),
        None,
    )
    .await;
    // Le rotte rispondono 204 alla cancellazione (comportamento esistente).
    assert_eq!(status, StatusCode::NO_CONTENT);

    let (status, body) = send(
        &router,
        "GET",
        "/acme/classes-of-service/base",
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        json(&body)["allowed_routes"],
        serde_json::json!(["nazionali"])
    );
}

#[tokio::test]
async fn class_validation_and_conflicts() {
    let tmp = tempfile::tempdir().unwrap();
    let mongo = common::start().await;
    let state = state(&mongo, tmp.path()).await;
    setup_tenant(
        &state,
        "acme",
        "user-1",
        vec![
            grant(Module::Routes, Level::Scrittura),
            grant(Module::Extensions, Level::Scrittura),
        ],
    )
    .await;
    let db = state.mongo.tenant(&TenantSlug::parse("acme").unwrap());
    create_routes(&db, &[("nazionali", 10, "_0X.")]).await;
    let cookie = login_session_cookie(&state, "acme", "user-1").await;
    let router = app(state.clone());

    // Nome non valido, rotta inesistente, rotta con un nome impossibile.
    for (body, expected) in [
        ("name=a+b&allowed_routes=", StatusCode::UNPROCESSABLE_ENTITY),
        (
            "name=base&allowed_routes=inesistente",
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
        (
            "name=base&allowed_routes=rotta+con+spazi",
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
    ] {
        let (status, message) = send(
            &router,
            "POST",
            "/acme/classes-of-service",
            Some(&cookie),
            Some(body),
        )
        .await;
        assert_eq!(status, expected, "{body}: {message}");
        assert!(!message.is_empty(), "{body}: messaggio in italiano atteso");
    }
    let (_, message) = send(
        &router,
        "POST",
        "/acme/classes-of-service",
        Some(&cookie),
        Some("name=base&allowed_routes=inesistente"),
    )
    .await;
    assert!(message.contains("inesistente"), "{message}");

    let (status, _) = send(
        &router,
        "POST",
        "/acme/classes-of-service",
        Some(&cookie),
        Some("name=base&allowed_routes=nazionali"),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let (status, _) = send(
        &router,
        "POST",
        "/acme/classes-of-service",
        Some(&cookie),
        Some("name=base&allowed_routes="),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);

    // Una classe usata da un interno non si cancella.
    yggdrasil_telephony::extension::create_extension(&db, "100", "Mario", "acme")
        .await
        .unwrap();
    let (status, body) = send(
        &router,
        "PUT",
        "/acme/extensions/100/options",
        Some(&cookie),
        Some("class_of_service=base&max_devices=1"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, _) = send(
        &router,
        "DELETE",
        "/acme/classes-of-service/base",
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);

    // M12: classe inesistente è 404 anche con rotte non valide.
    for body in ["allowed_routes=", "allowed_routes=inesistente"] {
        let (status, _) = send(
            &router,
            "PUT",
            "/acme/classes-of-service/inesistente",
            Some(&cookie),
            Some(body),
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    }
}

/// `Routes: Elenco` vede le classi (elenco e dettaglio) ma non le modifica;
/// senza `Routes` nemmeno le vede. Il 403 è quello di sempre, senza corpo.
#[tokio::test]
async fn class_permissions_follow_the_routes_module() {
    let tmp = tempfile::tempdir().unwrap();
    let mongo = common::start().await;
    let state = state(&mongo, tmp.path()).await;
    setup_tenant(
        &state,
        "acme",
        "viewer",
        vec![grant(Module::Routes, Level::Elenco)],
    )
    .await;
    let slug = TenantSlug::parse("acme").unwrap();
    let db = state.mongo.tenant(&slug);
    yggdrasil_telephony::class_of_service::create_class_of_service(&db, "base", None, &[])
        .await
        .unwrap();
    db.collection::<Role>("roles")
        .insert_one(Role {
            slug: "ext-role".to_string(),
            name: "Ext".to_string(),
            description: None,
            priority: 10,
            is_system: false,
            grants: vec![grant(Module::Extensions, Level::Scrittura)],
        })
        .await
        .unwrap();
    assign_roles(
        &state.mongo,
        &slug,
        "outsider",
        vec!["ext-role".to_string()],
    )
    .await
    .unwrap();
    let viewer = login_session_cookie(&state, "acme", "viewer").await;
    let outsider = login_session_cookie(&state, "acme", "outsider").await;
    let router = app(state.clone());

    for uri in ["/acme/classes-of-service", "/acme/classes-of-service/base"] {
        let (status, _) = send(&router, "GET", uri, Some(&viewer), None).await;
        assert_eq!(status, StatusCode::OK, "{uri}");
        let (status, body) = send(&router, "GET", uri, Some(&outsider), None).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{uri}");
        assert!(body.is_empty(), "{uri}: {body}");
    }
    for (method, uri, body) in [
        (
            "POST",
            "/acme/classes-of-service",
            Some("name=altra&allowed_routes="),
        ),
        (
            "PUT",
            "/acme/classes-of-service/base",
            Some("allowed_routes="),
        ),
        ("DELETE", "/acme/classes-of-service/base", None),
    ] {
        let (status, _) = send(&router, method, uri, Some(&viewer), body).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{method} {uri}");
    }
    let (status, _) = send(&router, "GET", "/acme/classes-of-service", None, None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[test]
fn every_class_endpoint_declares_its_permission() {
    for (route, level) in [
        ("GET /{tenant}/classes-of-service", Level::Elenco),
        ("GET /{tenant}/classes-of-service/{name}", Level::Elenco),
        ("POST /{tenant}/classes-of-service", Level::Scrittura),
        ("PUT /{tenant}/classes-of-service/{name}", Level::Scrittura),
        (
            "DELETE /{tenant}/classes-of-service/{name}",
            Level::Scrittura,
        ),
    ] {
        let declaration = inventory::iter::<PermissionDeclaration>()
            .find(|declaration| declaration.route == route)
            .unwrap_or_else(|| panic!("nessuna PermissionDeclaration per {route}"));
        assert_eq!(declaration.module, Module::Routes, "{route}");
        assert_eq!(declaration.level, level, "{route}");
    }
}
