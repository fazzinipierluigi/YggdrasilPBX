use crate::tenant::{AppState, TenantContext};
use axum::extract::{MatchedPath, Request, State};
use axum::http::StatusCode;
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum_extra::extract::cookie::{Cookie, CookieJar, SignedCookieJar};
use yggdrasil_acl::{EffectiveRoles, Elevated, Role, is_elevated, resolve_effective_roles};
use yggdrasil_auth::session::{TENANT_SESSIONS_COLLECTION, split_session_cookie, validate_session};
use yggdrasil_auth::user::find_user_by_id;
use yggdrasil_db::TenantSlug;

pub const SESSION_COOKIE_NAME: &str = "ygg_session";

/// Rotte ammesse con una sessione limitata (utente con
/// `must_change_password`), come `"<METODO> <percorso della rotta>"`: il
/// cambio della propria password (API v1, pagina e server function del
/// pannello), la lettura del proprio profilo e il logout. Tutto il resto
/// risponde 403 (REST, v1, server function) o porta alla pagina del cambio
/// (pannello). Una lista sola, letta da REST, v1, pannello e TUI.
pub const PASSWORD_CHANGE_ROUTES: &[&str] = &[
    "POST /api/v1/me/password",
    "GET /api/v1/me",
    "POST /{tenant}/logout",
    "GET /{tenant}/password",
    "POST /api/ui_change_password",
    "POST /api/tenant_logout",
    // Canale locale della TUI: le chiamate sintetiche sono `POST /tui/<op>`.
    "POST /tui/password_change",
];

/// `method` e `path` (il percorso della rotta, con i parametri come
/// `{tenant}`) sono una delle [`PASSWORD_CHANGE_ROUTES`].
pub fn password_change_route(method: &str, path: &str) -> bool {
    PASSWORD_CHANGE_ROUTES
        .iter()
        .any(|route| route.split_once(' ') == Some((method, path)))
}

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
    /// Sessione limitata (password da cambiare) su una rotta che non è fra
    /// le [`PASSWORD_CHANGE_ROUTES`]: 403 con il corpo vuoto, come le altre
    /// 403 della REST.
    PasswordChangeRequired,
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
            AuthRejection::PasswordChangeRequired => StatusCode::FORBIDDEN.into_response(),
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
    if principal.must_change_password {
        let allowed = request
            .extensions()
            .get::<MatchedPath>()
            .is_some_and(|path| password_change_route(request.method().as_str(), path.as_str()));
        if !allowed {
            return Err(AuthRejection::PasswordChangeRequired);
        }
    }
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
#[derive(Debug, Clone)]
pub struct TenantPrincipal {
    pub user_id: String,
    /// Nome utente, già letto con l'utente: chi mostra o registra chi è
    /// non deve rileggerlo.
    pub username: String,
    pub roles: Vec<Role>,
    pub elevated: bool,
    /// Sessione limitata: l'utente deve cambiare la password e può solo
    /// usare le [`PASSWORD_CHANGE_ROUTES`].
    pub must_change_password: bool,
}

/// Cookie di sessione `cookie_value` (`<slug>.<token>` o, di prima, solo il
/// token) nel database `db` del tenant `slug` → utente, ruoli effettivi e
/// breakglass. `Ok(None)` se lo slug del cookie non è `slug`, se la sessione
/// non esiste o è scaduta, se l'utente non esiste più o è disattivato.
/// Condivisa da [`authenticate_tenant_user`] e da `ui_auth::authorize_tenant`;
/// l'unico errore è [`AuthRejection::Internal`], già registrato nel log.
pub async fn tenant_principal(
    state: &AppState,
    slug: &TenantSlug,
    db: &mongodb::Database,
    cookie_value: &str,
) -> Result<Option<TenantPrincipal>, AuthRejection> {
    let (cookie_slug, token) = split_session_cookie(cookie_value);
    if cookie_slug.is_some_and(|cookie_slug| cookie_slug != slug.as_str()) {
        return Ok(None);
    }
    let session = validate_session(db, TENANT_SESSIONS_COLLECTION, token)
        .await
        .map_err(|error| {
            tracing::error!("errore interno: {error}");
            AuthRejection::Internal
        })?;
    let Some(session) = session else {
        return Ok(None);
    };
    let user = find_user_by_id(db, &session.subject_id)
        .await
        .map_err(|error| {
            tracing::error!("errore interno: {error}");
            AuthRejection::Internal
        })?;
    let Some(user) = user.filter(|user| user.active) else {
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
        username: user.username,
        roles,
        elevated,
        must_change_password: user.must_change_password,
    }))
}

#[cfg(test)]
mod tests {
    use super::password_change_route;

    #[test]
    fn tui_limited_session_reaches_only_password_change() {
        assert!(password_change_route("POST", "/tui/password_change"));
        assert!(!password_change_route("POST", "/tui/users_list"));
        assert!(!password_change_route("GET", "/tui/password_change"));
    }
}
