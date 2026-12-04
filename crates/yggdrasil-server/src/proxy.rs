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

/// Configurazione di [`client_addr_layer`] per un listener.
///
/// `trusted_proxies` sono i proxy di cui ci si fida (vuota fuori da
/// `behind_proxy`). `tls_listener` vale `true` sul listener HTTPS di
/// `direct_tls`: la connessione è cifrata dal server stesso, quindi lo
/// schema è `Https` senza guardare gli header.
#[derive(Debug, Clone, Default)]
pub struct ClientInfoConfig {
    pub trusted_proxies: Vec<Cidr>,
    pub tls_listener: bool,
}

/// Imposta `ClientAddr` e `ClientScheme` su ogni richiesta, in tutti i modi.
///
/// Solo se il peer TCP è in `trusted_proxies` si leggono `X-Forwarded-For`
/// (vedi [`client_ip`]) e `X-Forwarded-Proto`. Negli altri casi `ClientAddr`
/// è il peer e `ClientScheme` è `Http`, comunque gli header siano scritti,
/// tranne sul listener TLS (`tls_listener`), dove è sempre `Https`.
pub async fn client_addr_layer(
    State(config): State<Arc<ClientInfoConfig>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    mut request: Request,
    next: Next,
) -> Response {
    let (client_addr, client_scheme) = client_info(&request, peer.ip(), &config);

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
    config: &ClientInfoConfig,
) -> (Option<ClientAddr>, ClientScheme) {
    let trusted = config.trusted_proxies.as_slice();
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
    let client_scheme = if config.tls_listener || (https && is_trusted_proxy(peer, trusted)) {
        ClientScheme::Https
    } else {
        ClientScheme::Http
    };
    (client_addr, client_scheme)
}
