use crate::common;

use axum::Router;
use axum::http::StatusCode;
use tower::ServiceExt;
use yggdrasil_acl::{GrantEntry, Level, Module, Role, assign_roles};
use yggdrasil_auth::session::{TENANT_SESSIONS_COLLECTION, create_session};
use yggdrasil_auth::user::create_user;
use yggdrasil_db::{TenantDocument, TenantSlug, TenantStatus};
use yggdrasil_server::AppState;

/// `/healthz` alla radice (fuori da `resolve_tenant`), l'API v1 (interni e
/// trunk, pezzo 7a) e la UI, con le server function di login e logout di
/// tenant e piattaforma, in un UNICO router, come in
/// [`yggdrasil_server::app_router`] senza il firewall.
fn full_router(state: AppState) -> Router {
    Router::new()
        .merge(yggdrasil_server::health_router())
        .merge(yggdrasil_server::api_v1::router(state.clone()))
        .merge(yggdrasil_server::ui::router(state))
}

/// POST del form `body` alla server function `path`, come il client WASM.
fn server_fn_request(path: &str, body: &str) -> axum::http::Request<axum::body::Body> {
    axum::http::Request::builder()
        .method("POST")
        .uri(path)
        .header(
            axum::http::header::CONTENT_TYPE,
            "application/x-www-form-urlencoded",
        )
        .header(axum::http::header::ACCEPT, "application/json")
        .body(axum::body::Body::from(body.to_string()))
        .unwrap()
}

#[tokio::test]
async fn create_two_extensions_generates_config_for_a_call_between_them() {
    let mongo = common::start().await;
    let tmp = tempfile::tempdir().unwrap();
    let state = AppState {
        asterisk_config_dir: tmp.path().to_path_buf(),
        asterisk_data_dir: tmp.path().to_path_buf(),
        ..AppState::for_tests(mongo.ctx)
    };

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
    let slug = TenantSlug::parse("acme").unwrap();
    let tenant_db = state.mongo.tenant(&slug);
    tenant_db
        .collection::<Role>("roles")
        .insert_one(Role {
            slug: "test-role".to_string(),
            name: "Test Role".to_string(),
            description: None,
            priority: 10,
            is_system: false,
            grants: vec![GrantEntry {
                module: Module::Extensions,
                level: Level::Scrittura,
            }],
        })
        .await
        .unwrap();
    assign_roles(&state.mongo, &slug, "user-1", vec!["test-role".to_string()])
        .await
        .unwrap();
    common::ensure_user(&tenant_db, "user-1").await;
    let session = create_session(
        &tenant_db,
        TENANT_SESSIONS_COLLECTION,
        "user-1",
        std::time::Duration::from_secs(3600),
    )
    .await
    .unwrap();
    let jar = axum_extra::extract::cookie::SignedCookieJar::new(state.key.clone()).add(
        axum_extra::extract::cookie::Cookie::new(
            yggdrasil_server::auth::SESSION_COOKIE_NAME,
            yggdrasil_auth::session::session_cookie_value(&slug, &session.token),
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

    let router: Router = yggdrasil_server::api_v1::router(state.clone());

    let create_100 = axum::http::Request::builder()
        .method("POST")
        .uri("/api/v1/extensions")
        .header(axum::http::header::COOKIE, cookie.clone())
        .header(axum::http::header::CONTENT_TYPE, "application/json")
        .body(axum::body::Body::from(
            r#"{"number":"100","display_name":"Uno"}"#,
        ))
        .unwrap();
    assert_eq!(
        router.clone().oneshot(create_100).await.unwrap().status(),
        StatusCode::CREATED
    );

    let create_101 = axum::http::Request::builder()
        .method("POST")
        .uri("/api/v1/extensions")
        .header(axum::http::header::COOKIE, cookie)
        .header(axum::http::header::CONTENT_TYPE, "application/json")
        .body(axum::body::Body::from(
            r#"{"number":"101","display_name":"Due"}"#,
        ))
        .unwrap();
    assert_eq!(
        router.oneshot(create_101).await.unwrap().status(),
        StatusCode::CREATED
    );

    let pjsip = std::fs::read_to_string(tmp.path().join("pjsip.conf")).unwrap();
    assert!(pjsip.contains("[acme-100]"));
    assert!(pjsip.contains("[acme-101]"));

    let dialplan = std::fs::read_to_string(tmp.path().join("extensions.conf")).unwrap();
    assert!(dialplan.contains(
        "exten => 100,1,GotoIf($[\"${DB(ygg/acme/dnd/100)}\"=\"1\"]?dnd)\nsame => n,Gosub(tenant-acme-sys_dial,s,1(PJSIP/acme-100,,,${CONTEXT},${EXTEN}))"
    ));
    assert!(dialplan.contains(
        "exten => 101,1,GotoIf($[\"${DB(ygg/acme/dnd/101)}\"=\"1\"]?dnd)\nsame => n,Gosub(tenant-acme-sys_dial,s,1(PJSIP/acme-101,,,${CONTEXT},${EXTEN}))"
    ));
}

/// Copre il rischio principale del Task 13: che il merge delle famiglie di
/// rotte reali (health, login di tenant e piattaforma, API v1) continui a
/// funzionare come un unico router coerente, e non solo
/// `extensions::router` isolato come nel test sopra.
#[tokio::test]
async fn full_router_serves_health_login_and_extension_creation_together() {
    let mongo = common::start().await;
    let tmp = tempfile::tempdir().unwrap();
    let state = AppState {
        asterisk_config_dir: tmp.path().to_path_buf(),
        asterisk_data_dir: tmp.path().to_path_buf(),
        ..AppState::for_tests(mongo.ctx)
    };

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
    let slug = TenantSlug::parse("acme").unwrap();
    let tenant_db = state.mongo.tenant(&slug);
    tenant_db
        .collection::<Role>("roles")
        .insert_one(Role {
            slug: "test-role".to_string(),
            name: "Test Role".to_string(),
            description: None,
            priority: 10,
            is_system: false,
            grants: vec![GrantEntry {
                module: Module::Extensions,
                level: Level::Scrittura,
            }],
        })
        .await
        .unwrap();
    let user = create_user(&tenant_db, "Mario Rossi", "mrossi", None, "password123")
        .await
        .unwrap();
    assign_roles(
        &state.mongo,
        &slug,
        &user.user_id,
        vec!["test-role".to_string()],
    )
    .await
    .unwrap();

    let router = full_router(state.clone());

    // 1. /healthz raggiungibile alla radice, fuori dalla risoluzione tenant.
    let healthz = axum::http::Request::builder()
        .uri("/healthz")
        .body(axum::body::Body::empty())
        .unwrap();
    assert_eq!(
        router.clone().oneshot(healthz).await.unwrap().status(),
        StatusCode::OK
    );

    // 2. Login HTTP reale: il cookie usato più sotto viene dalla risposta di
    // /api/tenant_login, non costruito a mano con create_session.
    let login = server_fn_request(
        "/api/tenant_login",
        "tenant=acme&username=mrossi&password=password123",
    );
    let login_response = router.clone().oneshot(login).await.unwrap();
    assert_eq!(login_response.status(), StatusCode::OK);
    let cookie = common::ui::cookie_pair_of(
        &login_response,
        yggdrasil_server::auth::SESSION_COOKIE_NAME,
    );

    // 3. Due creazioni di interni reali, autenticate con il cookie del login.
    let create_100 = axum::http::Request::builder()
        .method("POST")
        .uri("/api/v1/extensions")
        .header(axum::http::header::COOKIE, cookie.clone())
        .header(axum::http::header::CONTENT_TYPE, "application/json")
        .body(axum::body::Body::from(
            r#"{"number":"100","display_name":"Uno"}"#,
        ))
        .unwrap();
    assert_eq!(
        router.clone().oneshot(create_100).await.unwrap().status(),
        StatusCode::CREATED
    );

    let create_101 = axum::http::Request::builder()
        .method("POST")
        .uri("/api/v1/extensions")
        .header(axum::http::header::COOKIE, cookie)
        .header(axum::http::header::CONTENT_TYPE, "application/json")
        .body(axum::body::Body::from(
            r#"{"number":"101","display_name":"Due"}"#,
        ))
        .unwrap();
    assert_eq!(
        router.clone().oneshot(create_101).await.unwrap().status(),
        StatusCode::CREATED
    );

    // 4. Config Asterisk rigenerata correttamente per entrambi gli interni.
    let pjsip = std::fs::read_to_string(tmp.path().join("pjsip.conf")).unwrap();
    assert!(pjsip.contains("[acme-100]"));
    assert!(pjsip.contains("[acme-101]"));

    let dialplan = std::fs::read_to_string(tmp.path().join("extensions.conf")).unwrap();
    assert!(dialplan.contains(
        "exten => 100,1,GotoIf($[\"${DB(ygg/acme/dnd/100)}\"=\"1\"]?dnd)\nsame => n,Gosub(tenant-acme-sys_dial,s,1(PJSIP/acme-100,,,${CONTEXT},${EXTEN}))"
    ));
    assert!(dialplan.contains(
        "exten => 101,1,GotoIf($[\"${DB(ygg/acme/dnd/101)}\"=\"1\"]?dnd)\nsame => n,Gosub(tenant-acme-sys_dial,s,1(PJSIP/acme-101,,,${CONTEXT},${EXTEN}))"
    ));

    // 5. Le rotte di piattaforma coesistono nello stesso router: credenziali
    // sbagliate raggiungono comunque l'handler (401, non 404).
    let platform_login =
        server_fn_request("/api/platform_login", "username=nonexistent&password=wrong");
    assert_eq!(
        router.oneshot(platform_login).await.unwrap().status(),
        StatusCode::UNAUTHORIZED
    );
}
