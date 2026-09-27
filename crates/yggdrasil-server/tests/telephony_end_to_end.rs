mod common;

use axum::Router;
use axum::http::StatusCode;
use tower::ServiceExt;
use yggdrasil_acl::{GrantEntry, Level, Module, Role, assign_roles};
use yggdrasil_auth::session::{TENANT_SESSIONS_COLLECTION, create_session};
use yggdrasil_db::{TenantDocument, TenantSlug, TenantStatus};
use yggdrasil_server::AppState;

#[tokio::test]
async fn create_two_extensions_generates_config_for_a_call_between_them() {
    let mongo = common::start().await;
    let tmp = tempfile::tempdir().unwrap();
    let state = AppState {
        mongo: std::sync::Arc::new(mongo.ctx),
        key: common::test_cookie_key(),
        shutdown: tokio_util::sync::CancellationToken::new(),
        asterisk_reload: std::sync::Arc::new(tokio::sync::Notify::new()),
        asterisk_config_dir: tmp.path().to_path_buf(),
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

    let router: Router = yggdrasil_server::extensions::router(state.clone());

    let create_100 = axum::http::Request::builder()
        .method("POST")
        .uri("/acme/extensions")
        .header(axum::http::header::COOKIE, cookie.clone())
        .header(
            axum::http::header::CONTENT_TYPE,
            "application/x-www-form-urlencoded",
        )
        .body(axum::body::Body::from("number=100&display_name=Uno"))
        .unwrap();
    assert_eq!(
        router.clone().oneshot(create_100).await.unwrap().status(),
        StatusCode::CREATED
    );

    let create_101 = axum::http::Request::builder()
        .method("POST")
        .uri("/acme/extensions")
        .header(axum::http::header::COOKIE, cookie)
        .header(
            axum::http::header::CONTENT_TYPE,
            "application/x-www-form-urlencoded",
        )
        .body(axum::body::Body::from("number=101&display_name=Due"))
        .unwrap();
    assert_eq!(
        router.oneshot(create_101).await.unwrap().status(),
        StatusCode::CREATED
    );

    let pjsip = std::fs::read_to_string(tmp.path().join("pjsip.conf")).unwrap();
    assert!(pjsip.contains("[acme-100]"));
    assert!(pjsip.contains("[acme-101]"));

    let dialplan = std::fs::read_to_string(tmp.path().join("extensions.conf")).unwrap();
    assert!(dialplan.contains("exten => 100,1,Dial(PJSIP/acme-100)"));
    assert!(dialplan.contains("exten => 101,1,Dial(PJSIP/acme-101)"));
}
