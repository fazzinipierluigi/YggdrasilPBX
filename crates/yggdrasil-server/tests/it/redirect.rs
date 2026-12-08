use tokio::net::TcpListener;
use yggdrasil_server::redirect_router;

async fn start_redirect_server() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, redirect_router()).await.unwrap();
    });
    format!("http://{addr}")
}

#[tokio::test]
async fn redirects_to_https_preserving_host_path_and_query() {
    let base_url = start_redirect_server().await;
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();

    let response = client
        .get(format!("{base_url}/acme/status?verbose=1"))
        .header("Host", "pbx.azienda.com")
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), reqwest::StatusCode::MOVED_PERMANENTLY);
    let location = response
        .headers()
        .get("location")
        .unwrap()
        .to_str()
        .unwrap();
    assert_eq!(location, "https://pbx.azienda.com/acme/status?verbose=1");
}

#[tokio::test]
async fn request_without_host_gets_400_and_no_location() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let base_url = start_redirect_server().await;
    let addr = base_url.trim_start_matches("http://");
    let mut stream = tokio::net::TcpStream::connect(addr).await.unwrap();
    stream
        .write_all(b"GET /acme HTTP/1.0\r\n\r\n")
        .await
        .unwrap();
    let mut raw = String::new();
    stream.read_to_string(&mut raw).await.unwrap();

    assert!(
        raw.starts_with("HTTP/1.1 400") || raw.starts_with("HTTP/1.0 400"),
        "{raw}"
    );
    assert!(!raw.to_ascii_lowercase().contains("location:"), "{raw}");
}

#[tokio::test]
async fn request_with_non_utf8_host_gets_400_and_no_location() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let base_url = start_redirect_server().await;
    let addr = base_url.trim_start_matches("http://");
    let mut stream = tokio::net::TcpStream::connect(addr).await.unwrap();
    let mut request = b"GET /acme HTTP/1.0\r\nHost: ".to_vec();
    request.extend_from_slice(&[0xff, 0xfe]);
    request.extend_from_slice(b"\r\n\r\n");
    stream.write_all(&request).await.unwrap();
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).await.unwrap();
    let raw = String::from_utf8_lossy(&raw).to_string();

    assert!(
        raw.starts_with("HTTP/1.1 400") || raw.starts_with("HTTP/1.0 400"),
        "{raw}"
    );
    assert!(!raw.to_ascii_lowercase().contains("location:"), "{raw}");
}
