use axum::{Router, extract::Extension, middleware, response::IntoResponse, routing::get};
use std::net::SocketAddr;
use tokio::net::TcpListener;
use yggdrasil_server::{ClientAddr, ClientScheme, trust_forwarded_headers};

async fn echo_client_info(
    Extension(addr): Extension<ClientAddr>,
    Extension(scheme): Extension<ClientScheme>,
) -> impl IntoResponse {
    let scheme_str = match scheme {
        ClientScheme::Http => "http",
        ClientScheme::Https => "https",
    };
    format!("{}:{scheme_str}", addr.0)
}

async fn start_server() -> String {
    let app = Router::new()
        .route("/", get(echo_client_info))
        .layer(middleware::from_fn(trust_forwarded_headers));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(
            listener,
            app.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .await
        .unwrap();
    });
    format!("http://{addr}")
}

#[tokio::test]
async fn uses_forwarded_headers_when_present() {
    let base_url = start_server().await;
    let client = reqwest::Client::new();

    let response = client
        .get(&base_url)
        .header("X-Forwarded-For", "203.0.113.7, 10.0.0.1")
        .header("X-Forwarded-Proto", "https")
        .send()
        .await
        .unwrap();

    let body = response.text().await.unwrap();
    assert_eq!(body, "203.0.113.7:https");
}

#[tokio::test]
async fn falls_back_to_peer_address_and_http_when_headers_absent() {
    let base_url = start_server().await;
    let client = reqwest::Client::new();

    let response = client.get(&base_url).send().await.unwrap();

    let body = response.text().await.unwrap();
    assert!(body.starts_with("127.0.0.1:http"));
}
