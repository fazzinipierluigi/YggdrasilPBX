mod common;

use axum::Router;
use axum::http::StatusCode;
use tower::ServiceExt;
use yggdrasil_auth::platform_admin::find_platform_admin_by_username;
use yggdrasil_db::TenantSlug;
use yggdrasil_server::AppState;
use yggdrasil_server::setup::wizard_router;

fn test_router(state: AppState) -> Router {
    wizard_router(state)
}

#[tokio::test]
async fn step1_creates_platform_admin() {
    let mongo = common::start().await;
    let state = AppState {
        mongo: std::sync::Arc::new(mongo.ctx),
        key: common::test_cookie_key(),
        shutdown: tokio_util::sync::CancellationToken::new(),
    };
    let router = test_router(state.clone());

    let request = axum::http::Request::builder()
        .method("POST")
        .uri("/setup/platform-admin")
        .header(
            axum::http::header::CONTENT_TYPE,
            "application/x-www-form-urlencoded",
        )
        .body(axum::body::Body::from(
            "display_name=Ops+Root&username=root&password=password123",
        ))
        .unwrap();
    let response = router.oneshot(request).await.unwrap();

    assert_eq!(response.status(), StatusCode::OK);
    let admin = find_platform_admin_by_username(&state.mongo.control(), "root")
        .await
        .unwrap();
    assert!(admin.is_some());
}

#[tokio::test]
async fn step1_twice_fails_the_second_time() {
    let mongo = common::start().await;
    let state = AppState {
        mongo: std::sync::Arc::new(mongo.ctx),
        key: common::test_cookie_key(),
        shutdown: tokio_util::sync::CancellationToken::new(),
    };
    let router = test_router(state.clone());

    let body = "display_name=Ops+Root&username=root&password=password123";
    let first = axum::http::Request::builder()
        .method("POST")
        .uri("/setup/platform-admin")
        .header(
            axum::http::header::CONTENT_TYPE,
            "application/x-www-form-urlencoded",
        )
        .body(axum::body::Body::from(body))
        .unwrap();
    let first_response = router.clone().oneshot(first).await.unwrap();
    assert_eq!(first_response.status(), StatusCode::OK);

    let second = axum::http::Request::builder()
        .method("POST")
        .uri("/setup/platform-admin")
        .header(
            axum::http::header::CONTENT_TYPE,
            "application/x-www-form-urlencoded",
        )
        .body(axum::body::Body::from(body))
        .unwrap();
    let second_response = router.oneshot(second).await.unwrap();

    assert_eq!(second_response.status(), StatusCode::BAD_REQUEST);
    let count = state
        .mongo
        .control()
        .collection::<mongodb::bson::Document>("platform_admins")
        .count_documents(mongodb::bson::doc! {})
        .await
        .unwrap();
    assert_eq!(
        count, 1,
        "il secondo submit non deve creare un secondo platform admin"
    );
}

#[tokio::test]
async fn step2_creates_tenant_admin_with_tenant_admin_role() {
    let mongo = common::start().await;
    let state = AppState {
        mongo: std::sync::Arc::new(mongo.ctx),
        key: common::test_cookie_key(),
        shutdown: tokio_util::sync::CancellationToken::new(),
    };
    let router = test_router(state.clone());

    let request = axum::http::Request::builder()
        .method("POST")
        .uri("/setup/tenant")
        .header(
            axum::http::header::CONTENT_TYPE,
            "application/x-www-form-urlencoded",
        )
        .body(axum::body::Body::from(
            "tenant_slug=acme&tenant_name=Acme&display_name=Mario+Rossi&username=mrossi&password=password123",
        ))
        .unwrap();
    let response = router.oneshot(request).await.unwrap();

    assert_eq!(response.status(), StatusCode::OK);
    let tenant_db = state.mongo.tenant(&TenantSlug::parse("acme").unwrap());
    let user = yggdrasil_auth::user::find_user_by_username(&tenant_db, "mrossi")
        .await
        .unwrap()
        .expect("l'utente admin del tenant deve esistere");
    let roles = yggdrasil_acl::resolve_effective_roles(
        &state.mongo,
        &TenantSlug::parse("acme").unwrap(),
        &user.user_id,
    )
    .await
    .unwrap();
    assert!(roles.iter().any(|role| role.slug == "tenant-admin"));
}

#[tokio::test]
async fn step2_twice_fails_the_second_time() {
    let mongo = common::start().await;
    let state = AppState {
        mongo: std::sync::Arc::new(mongo.ctx),
        key: common::test_cookie_key(),
        shutdown: tokio_util::sync::CancellationToken::new(),
    };
    let router = test_router(state.clone());

    let body = "tenant_slug=acme&tenant_name=Acme&display_name=Mario+Rossi&username=mrossi&password=password123";
    let first = axum::http::Request::builder()
        .method("POST")
        .uri("/setup/tenant")
        .header(
            axum::http::header::CONTENT_TYPE,
            "application/x-www-form-urlencoded",
        )
        .body(axum::body::Body::from(body))
        .unwrap();
    let first_response = router.clone().oneshot(first).await.unwrap();
    assert_eq!(first_response.status(), StatusCode::OK);

    let second = axum::http::Request::builder()
        .method("POST")
        .uri("/setup/tenant")
        .header(
            axum::http::header::CONTENT_TYPE,
            "application/x-www-form-urlencoded",
        )
        .body(axum::body::Body::from(body))
        .unwrap();
    let second_response = router.oneshot(second).await.unwrap();

    assert_eq!(second_response.status(), StatusCode::BAD_REQUEST);
    let tenant_db = state.mongo.tenant(&TenantSlug::parse("acme").unwrap());
    let count = tenant_db
        .collection::<mongodb::bson::Document>("users")
        .count_documents(mongodb::bson::doc! {})
        .await
        .unwrap();
    assert_eq!(
        count, 1,
        "il secondo submit non deve creare un secondo utente admin del tenant"
    );
}

#[tokio::test]
async fn get_setup_resumes_at_step2_when_step1_already_done() {
    let mongo = common::start().await;
    let state = AppState {
        mongo: std::sync::Arc::new(mongo.ctx),
        key: common::test_cookie_key(),
        shutdown: tokio_util::sync::CancellationToken::new(),
    };
    yggdrasil_auth::platform_admin::create_platform_admin(
        &state.mongo.control(),
        "Ops Root",
        "root",
        None,
        "password123",
    )
    .await
    .unwrap();
    let router = test_router(state);

    let request = axum::http::Request::builder()
        .uri("/setup")
        .body(axum::body::Body::empty())
        .unwrap();
    let response = router.oneshot(request).await.unwrap();

    assert_eq!(response.status(), StatusCode::OK);
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let body_text = String::from_utf8(body.to_vec()).unwrap();
    assert!(
        body_text.contains("/setup/tenant"),
        "con il platform admin già creato, il wizard deve mostrare lo step del tenant, non quello del platform admin"
    );
}

#[tokio::test]
async fn step3_writes_placeholder_platform_config_and_cancels_shutdown_token() {
    let mongo = common::start().await;
    let shutdown = tokio_util::sync::CancellationToken::new();
    let state = AppState {
        mongo: std::sync::Arc::new(mongo.ctx),
        key: common::test_cookie_key(),
        shutdown: shutdown.clone(),
    };
    let router = wizard_router(state.clone());

    let request = axum::http::Request::builder()
        .method("POST")
        .uri("/setup/config")
        .body(axum::body::Body::empty())
        .unwrap();
    let response = router.oneshot(request).await.unwrap();

    assert_eq!(response.status(), StatusCode::OK);
    let doc = state
        .mongo
        .control()
        .collection::<mongodb::bson::Document>("platform_config")
        .find_one(mongodb::bson::doc! { "_id": "asterisk" })
        .await
        .unwrap()
        .expect("il documento platform_config deve esistere dopo lo step 3");
    assert_eq!(doc.get_str("download_url").unwrap(), "");
    assert!(
        shutdown.is_cancelled(),
        "lo step 3 deve cancellare il token di shutdown condiviso"
    );
}
