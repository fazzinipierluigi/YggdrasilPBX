use crate::tenant::AppState;
use axum::Form;
use axum::extract::{Request, State};
use axum::http::StatusCode;
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum_extra::extract::cookie::{Cookie, SignedCookieJar};
use serde::Deserialize;
use std::time::Duration;
use yggdrasil_auth::platform_admin::find_platform_admin_by_username;
use yggdrasil_auth::session::{
    PLATFORM_SESSIONS_COLLECTION, create_session, delete_session, validate_session,
};
use yggdrasil_auth::verify_password;

pub const PLATFORM_SESSION_COOKIE_NAME: &str = "ygg_platform_session";
const SESSION_TTL: Duration = Duration::from_secs(24 * 60 * 60);

/// Dummy password hash (Argon2id, precalculated) used to perform a constant-time
/// password verification when a platform admin is not found. This prevents timing-based
/// enumeration attacks: both "admin not found" and "admin found but wrong password"
/// paths consume comparable CPU time before returning 401.
/// Generated from: yggdrasil_auth::hash_password("dummy-password-for-timing")
const DUMMY_PASSWORD_HASH: &str = "$argon2id$v=19$m=19456,t=2,p=1$Al25+p6PHu7rvG+tgf7xpg$qD5dngLO8KnHmUAPBB5yqF/pI5xwYnZ8VZdh7CVKA/I";

#[derive(Debug, Clone)]
pub struct PlatformAdminId(pub String);

pub async fn authenticate_platform_admin(
    State(state): State<AppState>,
    jar: SignedCookieJar,
    mut request: Request,
    next: Next,
) -> Result<Response, StatusCode> {
    let Some(cookie) = jar.get(PLATFORM_SESSION_COOKIE_NAME) else {
        return Err(StatusCode::UNAUTHORIZED);
    };
    let session = validate_session(
        &state.mongo.control(),
        PLATFORM_SESSIONS_COLLECTION,
        cookie.value(),
    )
    .await
    .map_err(|error| {
        tracing::error!("errore interno: {error}");
        StatusCode::INTERNAL_SERVER_ERROR
    })?;
    let Some(session) = session else {
        return Err(StatusCode::UNAUTHORIZED);
    };
    request
        .extensions_mut()
        .insert(PlatformAdminId(session.subject_id));
    Ok(next.run(request).await)
}

#[derive(Debug, Deserialize)]
pub struct PlatformLoginForm {
    pub username: String,
    pub password: String,
}

pub async fn platform_login(
    State(state): State<AppState>,
    jar: SignedCookieJar,
    Form(form): Form<PlatformLoginForm>,
) -> Result<Response, StatusCode> {
    let Some(admin) = find_platform_admin_by_username(&state.mongo.control(), &form.username)
        .await
        .map_err(|error| {
            tracing::error!("errore interno: {error}");
            StatusCode::INTERNAL_SERVER_ERROR
        })?
    else {
        // Admin not found: perform dummy password verification to avoid timing-based
        // enumeration attacks. The Argon2 computation takes ~30-50ms, matching the
        // cost when a real admin is found but password is wrong.
        let _ = verify_password(&form.password, DUMMY_PASSWORD_HASH).map_err(|error| {
            tracing::error!("errore interno: {error}");
            StatusCode::INTERNAL_SERVER_ERROR
        })?;
        return Err(StatusCode::UNAUTHORIZED);
    };

    let valid = verify_password(&form.password, &admin.password_hash).map_err(|error| {
        tracing::error!("errore interno: {error}");
        StatusCode::INTERNAL_SERVER_ERROR
    })?;
    if !valid {
        return Err(StatusCode::UNAUTHORIZED);
    }

    let session = create_session(
        &state.mongo.control(),
        PLATFORM_SESSIONS_COLLECTION,
        &admin.admin_id,
        SESSION_TTL,
    )
    .await
    .map_err(|error| {
        tracing::error!("errore interno: {error}");
        StatusCode::INTERNAL_SERVER_ERROR
    })?;
    // secure sempre attivo: nessuna modalità DirectHttp in produzione dovrebbe servire login reali.
    let jar = jar.add(
        Cookie::build((PLATFORM_SESSION_COOKIE_NAME, session.token))
            .http_only(true)
            .secure(true)
            .same_site(axum_extra::extract::cookie::SameSite::Strict)
            .path("/"),
    );
    Ok((jar, StatusCode::OK).into_response())
}

pub async fn platform_logout(
    State(state): State<AppState>,
    jar: SignedCookieJar,
) -> Result<Response, StatusCode> {
    if let Some(cookie) = jar.get(PLATFORM_SESSION_COOKIE_NAME) {
        delete_session(
            &state.mongo.control(),
            PLATFORM_SESSIONS_COLLECTION,
            cookie.value(),
        )
        .await
        .map_err(|error| {
            tracing::error!("errore interno: {error}");
            StatusCode::INTERNAL_SERVER_ERROR
        })?;
    }
    let jar = jar.remove(Cookie::build(PLATFORM_SESSION_COOKIE_NAME).path("/"));
    Ok((jar, StatusCode::OK).into_response())
}
