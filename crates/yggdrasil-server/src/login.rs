use crate::auth::SESSION_COOKIE_NAME;
use crate::tenant::TenantContext;
use axum::Form;
use axum::extract::Extension;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum_extra::extract::cookie::{Cookie, SignedCookieJar};
use serde::Deserialize;
use std::time::Duration;
use yggdrasil_auth::session::{TENANT_SESSIONS_COLLECTION, create_session, delete_session};
use yggdrasil_auth::user::find_user_by_username;
use yggdrasil_auth::verify_password;

const SESSION_TTL: Duration = Duration::from_secs(24 * 60 * 60);

/// Dummy password hash (Argon2id, precalculated) used to perform a constant-time
/// password verification when a user is not found. This prevents timing-based
/// enumeration attacks: both "user not found" and "user found but wrong password"
/// paths consume comparable CPU time before returning 401.
/// Generated from: yggdrasil_auth::hash_password("dummy-password-for-timing")
const DUMMY_PASSWORD_HASH: &str = "$argon2id$v=19$m=19456,t=2,p=1$Al25+p6PHu7rvG+tgf7xpg$qD5dngLO8KnHmUAPBB5yqF/pI5xwYnZ8VZdh7CVKA/I";

#[derive(Debug, Deserialize)]
pub struct TenantLoginForm {
    pub username: String,
    pub password: String,
}

pub async fn tenant_login(
    Extension(tenant_ctx): Extension<TenantContext>,
    jar: SignedCookieJar,
    Form(form): Form<TenantLoginForm>,
) -> Result<Response, StatusCode> {
    let Some(user) = find_user_by_username(&tenant_ctx.db, &form.username)
        .await
        .map_err(|error| {
            tracing::error!("errore interno: {error}");
            StatusCode::INTERNAL_SERVER_ERROR
        })?
    else {
        // User not found: perform dummy password verification to avoid timing-based
        // enumeration attacks. The Argon2 computation takes ~30-50ms, matching the
        // cost when a real user is found but password is wrong.
        let _ = verify_password(&form.password, DUMMY_PASSWORD_HASH).map_err(|error| {
            tracing::error!("errore interno: {error}");
            StatusCode::INTERNAL_SERVER_ERROR
        })?;
        return Err(StatusCode::UNAUTHORIZED);
    };

    let valid = verify_password(&form.password, &user.password_hash).map_err(|error| {
        tracing::error!("errore interno: {error}");
        StatusCode::INTERNAL_SERVER_ERROR
    })?;
    if !valid {
        return Err(StatusCode::UNAUTHORIZED);
    }

    let session = create_session(
        &tenant_ctx.db,
        TENANT_SESSIONS_COLLECTION,
        &user.user_id,
        SESSION_TTL,
    )
    .await
    .map_err(|error| {
        tracing::error!("errore interno: {error}");
        StatusCode::INTERNAL_SERVER_ERROR
    })?;
    // secure sempre attivo: nessuna modalità DirectHttp in produzione dovrebbe servire login reali.
    let jar = jar.add(
        Cookie::build((SESSION_COOKIE_NAME, session.token))
            .http_only(true)
            .secure(true)
            .same_site(axum_extra::extract::cookie::SameSite::Strict)
            .path("/"),
    );
    Ok((jar, StatusCode::OK).into_response())
}

pub async fn tenant_logout(
    Extension(tenant_ctx): Extension<TenantContext>,
    jar: SignedCookieJar,
) -> Result<Response, StatusCode> {
    if let Some(cookie) = jar.get(SESSION_COOKIE_NAME) {
        delete_session(&tenant_ctx.db, TENANT_SESSIONS_COLLECTION, cookie.value())
            .await
            .map_err(|error| {
                tracing::error!("errore interno: {error}");
                StatusCode::INTERNAL_SERVER_ERROR
            })?;
    }
    let jar = jar.remove(Cookie::build(SESSION_COOKIE_NAME).path("/"));
    Ok((jar, StatusCode::OK).into_response())
}
