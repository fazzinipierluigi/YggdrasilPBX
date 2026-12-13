use crate::login::{self, LoginError};
use crate::tenant::AppState;
use axum::Form;
use axum::extract::{Request, State};
use axum::http::StatusCode;
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum_extra::extract::cookie::{Cookie, CookieJar, SignedCookieJar};
use serde::Deserialize;
use std::time::Duration;
use yggdrasil_auth::platform_admin::find_platform_admin_by_username;
use yggdrasil_auth::session::{
    PLATFORM_SESSIONS_COLLECTION, Session, create_session, delete_session,
};
use yggdrasil_auth::verify_password;

pub const PLATFORM_SESSION_COOKIE_NAME: &str = "ygg_platform_session";
const SESSION_TTL: Duration = Duration::from_secs(24 * 60 * 60);

#[derive(Debug, Clone)]
pub struct PlatformAdminId(pub String);

/// 401 che rimuove il cookie di sessione platform se la richiesta lo portava
/// (sessione scaduta, sconosciuta o cookie con firma non valida).
/// `CookieJar::remove` non emette nulla per un cookie assente.
fn unauthorized_clearing_cookie(raw_jar: CookieJar) -> Response {
    (
        raw_jar.remove(Cookie::build(PLATFORM_SESSION_COOKIE_NAME).path("/")),
        StatusCode::UNAUTHORIZED,
    )
        .into_response()
}

/// Le modifiche (tutto tranne `GET`) senza `ClientAddr` sono rifiutate con
/// 403: senza l'IP il controllo anti-chiusura fuori non si può fare, e `None`
/// vale solo per la TUI.
pub async fn require_client_addr(request: Request, next: Next) -> Response {
    if request.method() != axum::http::Method::GET
        && request.extensions().get::<crate::ClientAddr>().is_none()
    {
        return StatusCode::FORBIDDEN.into_response();
    }
    next.run(request).await
}

pub async fn authenticate_platform_admin(
    State(state): State<AppState>,
    jar: SignedCookieJar,
    raw_jar: CookieJar,
    mut request: Request,
    next: Next,
) -> Result<Response, StatusCode> {
    match crate::ui_auth::authorize_platform(&state, &jar).await {
        Ok(admin) => {
            request.extensions_mut().insert(admin);
            Ok(next.run(request).await)
        }
        Err(crate::ui_auth::UiAuthError::Internal) => Err(StatusCode::INTERNAL_SERVER_ERROR),
        Err(
            crate::ui_auth::UiAuthError::Unauthenticated
            | crate::ui_auth::UiAuthError::Forbidden
            | crate::ui_auth::UiAuthError::PasswordChangeRequired,
        ) => Ok(unauthorized_clearing_cookie(raw_jar)),
    }
}

#[derive(Debug, Deserialize)]
pub struct PlatformLoginForm {
    pub username: String,
    pub password: String,
}

/// Verifica `username`/`password` nella collezione `platform_admins` di
/// `control` (il database di controllo) e, se valide, crea la sessione di
/// piattaforma. Con un amministratore inesistente esegue comunque la
/// verifica fittizia della password, come
/// [`crate::login::create_tenant_session`].
pub async fn create_platform_session(
    control: &mongodb::Database,
    username: &str,
    password: &str,
) -> Result<Session, LoginError> {
    let Some(admin) = find_platform_admin_by_username(control, username)
        .await
        .map_err(login::internal)?
    else {
        // Admin not found: perform dummy password verification to avoid timing-based
        // enumeration attacks. The Argon2 computation takes ~30-50ms, matching the
        // cost when a real admin is found but password is wrong.
        login::dummy_password_verification(password)?;
        return Err(LoginError::InvalidCredentials);
    };

    let valid = verify_password(password, &admin.password_hash).map_err(login::internal)?;
    if !valid {
        return Err(LoginError::InvalidCredentials);
    }

    create_session(
        control,
        PLATFORM_SESSIONS_COLLECTION,
        &admin.admin_id,
        SESSION_TTL,
    )
    .await
    .map_err(login::internal)
}

/// `POST /platform/login` (form, fuori dalla guardia della UI). Un POST da
/// un'altra origine riceve 403 senza cookie (login CSRF), come per le server
/// function ([`crate::ui_auth::cross_site_request`]).
pub async fn platform_login(
    State(state): State<AppState>,
    client: Option<axum::extract::Extension<crate::ClientAddr>>,
    jar: SignedCookieJar,
    headers: axum::http::HeaderMap,
    uri: axum::http::Uri,
    Form(form): Form<PlatformLoginForm>,
) -> Result<Response, StatusCode> {
    if crate::ui_auth::cross_site_headers(&headers, &uri) {
        tracing::warn!("login della piattaforma da un'altra origine: rifiutato");
        return Ok(crate::ui_auth::forbidden_response());
    }
    let session = create_platform_session(&state.mongo.control(), &form.username, &form.password)
        .await
        .map_err(|error| {
            login::report_failure(
                &state,
                error,
                client.map(|axum::extract::Extension(client)| client.0),
            );
            login::status_of(error)
        })?;
    let jar = jar.add(login::session_cookie(
        PLATFORM_SESSION_COOKIE_NAME,
        session.token,
    ));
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

/// Server function `platform_login` della UI: [`create_platform_session`],
/// cookie `ygg_platform_session` firmato con la chiave di `AppState` e
/// redirect a `/platform/`.
pub async fn ui_platform_login(
    username: String,
    password: String,
) -> Result<(), leptos::prelude::ServerFnError> {
    let login = crate::ui_auth::LoginPage::Platform;
    let (state, jar) = crate::ui_auth::server_fn_request(login).await?;
    let session = create_platform_session(&state.mongo.control(), &username, &password)
        .await
        .map_err(|error| {
            login::report_failure(&state, error, login::server_fn_client_ip());
            login::login_failure(error, login)
        })?;
    crate::ui_auth::set_response_cookies(jar.add(login::session_cookie(
        PLATFORM_SESSION_COOKIE_NAME,
        session.token,
    )));
    crate::ui_auth::redirect_after("/platform/");
    Ok(())
}

/// Server function `platform_logout` della UI: richiede la sessione di
/// piattaforma (la verifica anche la guardia), la cancella, rimuove il
/// cookie e rimanda a `/platform/login`.
pub async fn ui_platform_logout() -> Result<(), leptos::prelude::ServerFnError> {
    crate::ui_auth::require_platform().await?;
    let login = crate::ui_auth::LoginPage::Platform;
    let (state, jar) = crate::ui_auth::server_fn_request(login).await?;
    if let Some(cookie) = jar.get(PLATFORM_SESSION_COOKIE_NAME) {
        delete_session(
            &state.mongo.control(),
            PLATFORM_SESSIONS_COLLECTION,
            cookie.value(),
        )
        .await
        .map_err(|error| login::login_failure(login::internal(error), login))?;
    }
    crate::ui_auth::set_response_cookies(
        jar.remove(Cookie::build(PLATFORM_SESSION_COOKIE_NAME).path("/")),
    );
    crate::ui_auth::redirect_after("/platform/login");
    Ok(())
}
