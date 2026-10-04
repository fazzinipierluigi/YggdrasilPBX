use crate::tenant::{AppState, TenantContext};
use axum::extract::{Request, State};
use axum::http::StatusCode;
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum_extra::extract::cookie::{Cookie, CookieJar, SignedCookieJar};
use yggdrasil_acl::{EffectiveRoles, Elevated, is_elevated, resolve_effective_roles};
use yggdrasil_auth::session::{TENANT_SESSIONS_COLLECTION, validate_session};

pub const SESSION_COOKIE_NAME: &str = "ygg_session";

#[derive(Debug)]
pub enum AuthRejection {
    /// Risposta 401. Porta il jar non firmato della richiesta: se conteneva il cookie
    /// di sessione (scaduta, sconosciuta o con firma non valida), la risposta
    /// lo rimuove. `CookieJar::remove` non emette nulla per un cookie assente.
    Unauthenticated(CookieJar),
    Internal,
}

impl IntoResponse for AuthRejection {
    fn into_response(self) -> Response {
        match self {
            AuthRejection::Unauthenticated(raw_jar) => (
                raw_jar.remove(Cookie::build(SESSION_COOKIE_NAME).path("/")),
                StatusCode::UNAUTHORIZED,
            )
                .into_response(),
            AuthRejection::Internal => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
        }
    }
}

pub async fn authenticate_tenant_user(
    State(state): State<AppState>,
    jar: SignedCookieJar,
    raw_jar: CookieJar,
    mut request: Request,
    next: Next,
) -> Result<Response, AuthRejection> {
    let Some(cookie) = jar.get(SESSION_COOKIE_NAME) else {
        return Err(AuthRejection::Unauthenticated(raw_jar));
    };
    let Some(tenant_ctx) = request.extensions().get::<TenantContext>().cloned() else {
        tracing::warn!("TenantContext assente: resolve_tenant non montato su questa rotta");
        return Err(AuthRejection::Internal);
    };

    let session = validate_session(&tenant_ctx.db, TENANT_SESSIONS_COLLECTION, cookie.value())
        .await
        .map_err(|error| {
            tracing::error!("errore interno: {error}");
            AuthRejection::Internal
        })?;
    let Some(session) = session else {
        return Err(AuthRejection::Unauthenticated(raw_jar));
    };

    let roles = resolve_effective_roles(&state.mongo, &tenant_ctx.slug, &session.subject_id)
        .await
        .map_err(|error| {
            tracing::error!("errore interno: {error}");
            AuthRejection::Internal
        })?;
    let elevated = is_elevated(&state.mongo, &session.subject_id, &tenant_ctx.slug)
        .await
        .map_err(|error| {
            tracing::error!("errore interno: {error}");
            AuthRejection::Internal
        })?;
    request.extensions_mut().insert(EffectiveRoles(roles));
    request.extensions_mut().insert(Elevated(elevated));

    Ok(next.run(request).await)
}
