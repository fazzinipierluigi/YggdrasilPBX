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
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
    else {
        return Err(StatusCode::UNAUTHORIZED);
    };

    let valid = verify_password(&form.password, &user.password_hash)
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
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
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let jar = jar.add(Cookie::new(SESSION_COOKIE_NAME, session.token));
    Ok((jar, StatusCode::OK).into_response())
}

pub async fn tenant_logout(
    Extension(tenant_ctx): Extension<TenantContext>,
    jar: SignedCookieJar,
) -> Result<Response, StatusCode> {
    if let Some(cookie) = jar.get(SESSION_COOKIE_NAME) {
        delete_session(&tenant_ctx.db, TENANT_SESSIONS_COLLECTION, cookie.value())
            .await
            .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    }
    let jar = jar.remove(Cookie::from(SESSION_COOKIE_NAME));
    Ok((jar, StatusCode::OK).into_response())
}
