use crate::tenant::{AppState, TenantContext};
use axum::extract::{Request, State};
use axum::http::StatusCode;
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum_extra::extract::cookie::{Cookie, CookieJar, SignedCookieJar};
use yggdrasil_acl::{EffectiveRoles, Elevated, Role, is_elevated, resolve_effective_roles};
use yggdrasil_auth::session::{TENANT_SESSIONS_COLLECTION, validate_session};
use yggdrasil_db::TenantSlug;

pub const SESSION_COOKIE_NAME: &str = "ygg_session";

/// Utente della sessione del tenant (l'id del soggetto della sessione),
/// inserito da [`authenticate_tenant_user`] per chi deve scriverlo
/// nell'audit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TenantUser(pub String);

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

    let Some(principal) =
        tenant_principal(&state, &tenant_ctx.slug, &tenant_ctx.db, cookie.value()).await?
    else {
        return Err(AuthRejection::Unauthenticated(raw_jar));
    };
    request
        .extensions_mut()
        .insert(EffectiveRoles(principal.roles));
    request
        .extensions_mut()
        .insert(Elevated(principal.elevated));
    request
        .extensions_mut()
        .insert(TenantUser(principal.user_id));

    Ok(next.run(request).await)
}

/// Utente di una sessione del tenant, con ruoli effettivi e breakglass.
pub(crate) struct TenantPrincipal {
    pub(crate) user_id: String,
    pub(crate) roles: Vec<Role>,
    pub(crate) elevated: bool,
}

/// Sessione `token` nel database `db` del tenant `slug` → ruoli effettivi e
/// breakglass. `Ok(None)` se la sessione non esiste o è scaduta. Condivisa
/// da [`authenticate_tenant_user`] e da `ui_auth::authorize_tenant`; l'unico
/// errore è [`AuthRejection::Internal`], già registrato nel log.
pub(crate) async fn tenant_principal(
    state: &AppState,
    slug: &TenantSlug,
    db: &mongodb::Database,
    token: &str,
) -> Result<Option<TenantPrincipal>, AuthRejection> {
    let session = validate_session(db, TENANT_SESSIONS_COLLECTION, token)
        .await
        .map_err(|error| {
            tracing::error!("errore interno: {error}");
            AuthRejection::Internal
        })?;
    let Some(session) = session else {
        return Ok(None);
    };

    let roles = resolve_effective_roles(&state.mongo, slug, &session.subject_id)
        .await
        .map_err(|error| {
            tracing::error!("errore interno: {error}");
            AuthRejection::Internal
        })?;
    let elevated = is_elevated(&state.mongo, &session.subject_id, slug)
        .await
        .map_err(|error| {
            tracing::error!("errore interno: {error}");
            AuthRejection::Internal
        })?;
    Ok(Some(TenantPrincipal {
        user_id: session.subject_id,
        roles,
        elevated,
    }))
}
