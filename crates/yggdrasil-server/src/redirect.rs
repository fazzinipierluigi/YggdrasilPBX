use axum::{
    Router,
    extract::Request,
    http::{StatusCode, header},
    response::{IntoResponse, Response},
};

pub fn redirect_router() -> Router {
    Router::new().fallback(redirect_to_https)
}

/// Risposta 301 verso lo stesso host e percorso in HTTPS; è il `fallback`
/// del listener HTTP di `direct_tls`.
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
