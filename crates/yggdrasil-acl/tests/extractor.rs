use axum::{
    Extension, Router,
    body::Body,
    http::{Request, StatusCode},
    routing::get,
};
use tower::ServiceExt;
use yggdrasil_acl::{
    Authorized, EffectiveRoles, GrantEntry, Level, Module, RequiredPermission, Role,
};

async fn handler(_auth: Authorized) -> StatusCode {
    StatusCode::OK
}

fn app(roles: Vec<Role>, required: RequiredPermission) -> Router {
    Router::new()
        .route("/protected", get(handler))
        .route_layer(Extension(required))
        .layer(Extension(EffectiveRoles(roles)))
}

fn role_with(module: Module, level: Level) -> Role {
    Role {
        slug: "test-role".to_string(),
        name: "Test Role".to_string(),
        priority: 10,
        is_system: false,
        grants: vec![GrantEntry { module, level }],
    }
}

#[tokio::test]
async fn returns_200_when_level_is_sufficient() {
    let required = RequiredPermission {
        module: Module::Extensions,
        level: Level::Lettura,
    };
    let app = app(
        vec![role_with(Module::Extensions, Level::Scrittura)],
        required,
    );

    let response = app
        .oneshot(
            Request::builder()
                .uri("/protected")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::OK);
}

#[tokio::test]
async fn returns_200_when_level_matches_exactly() {
    let required = RequiredPermission {
        module: Module::Extensions,
        level: Level::Lettura,
    };
    let app = app(
        vec![role_with(Module::Extensions, Level::Lettura)],
        required,
    );

    let response = app
        .oneshot(
            Request::builder()
                .uri("/protected")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::OK);
}

#[tokio::test]
async fn returns_403_when_level_is_insufficient() {
    let required = RequiredPermission {
        module: Module::Extensions,
        level: Level::Scrittura,
    };
    let app = app(
        vec![role_with(Module::Extensions, Level::Lettura)],
        required,
    );

    let response = app
        .oneshot(
            Request::builder()
                .uri("/protected")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn returns_403_when_module_not_granted_at_all() {
    let required = RequiredPermission {
        module: Module::Trunks,
        level: Level::Elenco,
    };
    let app = app(
        vec![role_with(Module::Extensions, Level::Scrittura)],
        required,
    );

    let response = app
        .oneshot(
            Request::builder()
                .uri("/protected")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::FORBIDDEN);
}
