use axum::http::StatusCode;
use tower::ServiceExt;
use yggdrasil_server::{HEALTH_PATH, health_router};

/// Liveness: risponde senza stato, quindi senza Mongo e senza alcun tenant.
#[tokio::test]
async fn healthz_answers_200_ok_without_any_state() {
    let request = axum::http::Request::builder()
        .uri(HEALTH_PATH)
        .body(axum::body::Body::empty())
        .unwrap();

    let response = health_router().oneshot(request).await.unwrap();

    assert_eq!(response.status(), StatusCode::OK);
    let body = axum::body::to_bytes(response.into_body(), 64)
        .await
        .unwrap();
    assert_eq!(&body[..], b"ok");
}
