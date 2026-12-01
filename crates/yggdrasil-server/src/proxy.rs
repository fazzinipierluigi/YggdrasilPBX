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

    // Client sconosciuto (voce di `X-Forwarded-For` illeggibile da un proxy
    // fidato): niente `ClientAddr`, il firewall rifiuta.
    if let Some(client_addr) = client_addr {
        request.extensions_mut().insert(client_addr);
    }
    request.extensions_mut().insert(client_scheme);

    next.run(request).await
}

/// Parte sincrona di [`client_addr_layer`]: non tiene riferimenti alla
/// richiesta attraverso un `await`.
fn client_info(
    request: &Request,
    peer: IpAddr,
    trusted: &[Cidr],
) -> (Option<ClientAddr>, ClientScheme) {
    let lines: Vec<&[u8]> = request
        .headers()
        .get_all("x-forwarded-for")
        .iter()
        .map(|value| value.as_bytes())
        .collect();
    let client_addr = client_ip(peer, &lines, trusted).map(ClientAddr);
    let https = request
        .headers()
        .get("x-forwarded-proto")
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.trim().eq_ignore_ascii_case("https"));
    let client_scheme = if https && is_trusted_proxy(peer, trusted) {
        ClientScheme::Https
    } else {
        ClientScheme::Http
    };
    (client_addr, client_scheme)
}
