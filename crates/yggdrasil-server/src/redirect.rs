use axum::{
    Router,
    extract::Request,
    http::{StatusCode, header},
    response::{IntoResponse, Response},
};
use yggdrasil_telephony::security::Service;

use crate::provisioning::http::{PLAIN_HTTP_REFUSED, text_response};
use crate::security::firewall::service_of;

pub fn redirect_router() -> Router {
    Router::new().fallback(redirect_to_https)
}

/// `fallback` del listener HTTP di `direct_tls`: un percorso `/_prov`
/// che non trova la rotta riceve 403 [`PLAIN_HTTP_REFUSED`] come la rotta
/// stessa (spec §9.2), mai il 301 che metterebbe il token nel `Location` e
/// insegnerebbe al telefono a riprovare; il resto va verso HTTPS.
pub(crate) async fn plain_listener_fallback(request: Request) -> Response {
    if matches!(
        service_of(request.uri().path()),
        Some(Service::Provisioning)
    ) {
        return text_response(StatusCode::FORBIDDEN, PLAIN_HTTP_REFUSED);
    }
    redirect_to_https(request).await
}

/// Risposta 301 verso lo stesso host e percorso in HTTPS, per ciò che sul
/// listener HTTP di `direct_tls` non è `/_prov`.
pub(crate) async fn redirect_to_https(request: Request) -> Response {
    // Senza un Host valido non sappiamo dove redirigere: rispondiamo 400
    // invece di emettere un Location malformato come `https:///path`.
    let Some(host) = request
        .headers()
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
    else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let path_and_query = request
        .uri()
        .path_and_query()
        .map(|pq| pq.as_str())
        .unwrap_or("/");
    let location = format!("https://{host}{path_and_query}");

    (
        StatusCode::MOVED_PERMANENTLY,
        [(header::LOCATION, location)],
    )
        .into_response()
}
