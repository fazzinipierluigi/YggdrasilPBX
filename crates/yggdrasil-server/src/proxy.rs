use axum::{
    extract::{ConnectInfo, Request},
    middleware::Next,
    response::Response,
};
use std::net::{IpAddr, SocketAddr};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClientAddr(pub IpAddr);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClientScheme {
    Http,
    Https,
}

pub async fn trust_forwarded_headers(
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    mut request: Request,
    next: Next,
) -> Response {
    let client_addr = request
        .headers()
        .get("x-forwarded-for")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.split(',').next())
        .and_then(|first| first.trim().parse::<IpAddr>().ok())
        .map(ClientAddr)
        .unwrap_or(ClientAddr(peer.ip()));

    let client_scheme = request
        .headers()
        .get("x-forwarded-proto")
        .and_then(|v| v.to_str().ok())
        .map(|v| {
            if v.eq_ignore_ascii_case("https") {
                ClientScheme::Https
            } else {
                ClientScheme::Http
            }
        })
        .unwrap_or(ClientScheme::Http);

    request.extensions_mut().insert(client_addr);
    request.extensions_mut().insert(client_scheme);

    next.run(request).await
}
