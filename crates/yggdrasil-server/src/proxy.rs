use crate::security::{client_ip, is_trusted_proxy};
use axum::{
    extract::{ConnectInfo, Request, State},
    middleware::Next,
    response::Response,
};
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use yggdrasil_telephony::security::Cidr;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClientAddr(pub IpAddr);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClientScheme {
    Http,
    Https,
}

/// Imposta `ClientAddr` e `ClientScheme` su ogni richiesta, in tutti i modi.
///
/// `trusted` sono i proxy di cui ci si fida (vuota fuori da `behind_proxy`):
/// solo se il peer TCP ne fa parte si leggono `X-Forwarded-For` (vedi
/// [`client_ip`]) e `X-Forwarded-Proto`. Negli altri casi `ClientAddr` è il
/// peer e `ClientScheme` è `Http`, comunque gli header siano scritti.
pub async fn client_addr_layer(
    State(trusted): State<Arc<Vec<Cidr>>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    mut request: Request,
    next: Next,
) -> Response {
    let (client_addr, client_scheme) = client_info(&request, peer.ip(), &trusted);

    request.extensions_mut().insert(client_addr);
    request.extensions_mut().insert(client_scheme);

    next.run(request).await
}

/// Parte sincrona di [`client_addr_layer`]: non tiene riferimenti alla
/// richiesta attraverso un `await`.
fn client_info(request: &Request, peer: IpAddr, trusted: &[Cidr]) -> (ClientAddr, ClientScheme) {
    let header = |name: &str| {
        request
            .headers()
            .get(name)
            .and_then(|value| value.to_str().ok())
    };
    let client_addr = ClientAddr(client_ip(peer, header("x-forwarded-for"), trusted));
    let client_scheme = if is_trusted_proxy(peer, trusted)
        && header("x-forwarded-proto")
            .is_some_and(|value| value.trim().eq_ignore_ascii_case("https"))
    {
        ClientScheme::Https
    } else {
        ClientScheme::Http
    };
    (client_addr, client_scheme)
}
