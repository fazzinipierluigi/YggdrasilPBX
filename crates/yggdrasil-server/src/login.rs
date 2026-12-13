use crate::auth::SESSION_COOKIE_NAME;
use crate::tenant::TenantContext;
use axum::Form;
use axum::extract::{Extension, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum_extra::extract::cookie::{Cookie, SignedCookieJar};
use serde::Deserialize;
use std::time::Duration;
use yggdrasil_auth::session::{
    Session, TENANT_SESSIONS_COLLECTION, create_session, delete_session, session_cookie_value,
    split_session_cookie,
};
use yggdrasil_auth::user::{find_user_by_username, set_last_login_at};
use yggdrasil_auth::{DUMMY_PASSWORD_HASH, verify_password};

pub(crate) const SESSION_TTL: Duration = Duration::from_secs(24 * 60 * 60);

#[derive(Debug, Deserialize)]
pub struct TenantLoginForm {
    pub username: String,
    pub password: String,
}

/// Segnala al rilevamento un login fallito per credenziali non valide, con
/// l'IP del client. Gli altri errori non contano. Non attende e non può far
/// fallire il login.
pub(crate) fn report_failure(
    state: &crate::AppState,
    error: LoginError,
    ip: Option<std::net::IpAddr>,
) {
    if error == LoginError::InvalidCredentials {
        crate::security::runner::spawn_login_failure(state, ip);
    }
}

/// IP del client di una richiesta a una server function, letto dalle parti
/// della richiesta nel contesto di Leptos.
pub(crate) fn server_fn_client_ip() -> Option<std::net::IpAddr> {
    leptos::prelude::use_context::<axum::http::request::Parts>()
        .and_then(|parts| parts.extensions.get::<crate::ClientAddr>().map(|c| c.0))
}

/// Esito negativo di [`create_tenant_session`] e
/// [`crate::platform_auth::create_platform_session`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoginError {
    /// Utente inesistente, disattivato o password sbagliata (non distinti,
    /// nessuna enumerazione degli utenti).
    InvalidCredentials,
    /// Errore interno (MongoDB, hash): il dettaglio è già nel log.
    Internal,
}

/// Cookie di sessione (tenant o piattaforma) con gli attributi di sempre:
/// `HttpOnly`, `Secure`, `SameSite=Strict`, `Path=/`. Usato dagli handler
/// POST e dalle server function della UI.
pub fn session_cookie(name: &'static str, token: String) -> Cookie<'static> {
    // secure sempre attivo: nessuna modalità DirectHttp in produzione dovrebbe servire login reali.
    Cookie::build((name, token))
        .http_only(true)
        .secure(true)
        .same_site(axum_extra::extract::cookie::SameSite::Strict)
        .path("/")
        .build()
}

/// Verifica `username`/`password` nella collezione `users` di `db` (il
/// database del tenant) e, se valide e l'utente è attivo, crea la sessione
/// del tenant e scrive `last_login_at`.
///
/// Con un utente inesistente esegue comunque una verifica fittizia della
/// password, per non rivelare con i tempi di risposta quali utenti esistono;
/// un utente disattivato è rifiutato dopo la verifica vera, con lo stesso
/// costo e lo stesso esito delle credenziali sbagliate.
pub async fn create_tenant_session(
    db: &mongodb::Database,
    username: &str,
    password: &str,
) -> Result<Session, LoginError> {
    let Some(user) = find_user_by_username(db, username)
        .await
        .map_err(internal)?
    else {
        // User not found: perform dummy password verification to avoid timing-based
        // enumeration attacks. The Argon2 computation takes ~30-50ms, matching the
        // cost when a real user is found but password is wrong.
        dummy_password_verification(password)?;
        return Err(LoginError::InvalidCredentials);
    };

    let valid = verify_password(password, &user.password_hash).map_err(internal)?;
    if !valid || !user.active {
        return Err(LoginError::InvalidCredentials);
    }

    let session = create_session(db, TENANT_SESSIONS_COLLECTION, &user.user_id, SESSION_TTL)
        .await
        .map_err(internal)?;
    // La sessione c'è già: un errore sull'ora dell'ultimo login resta nel
    // log e non fa fallire l'accesso.
    if let Err(error) = set_last_login_at(db, &user.user_id).await {
        tracing::error!("ultimo login non registrato: {error}");
    }
    Ok(session)
}

/// Token della sessione del tenant nel valore del cookie (`<slug>.<token>`
/// o, di prima, solo il token).
fn session_token(cookie_value: &str) -> &str {
    split_session_cookie(cookie_value).1
}

/// Verifica della password contro `DUMMY_PASSWORD_HASH`, con lo stesso costo
/// di una verifica reale; l'esito non conta.
pub(crate) fn dummy_password_verification(password: &str) -> Result<(), LoginError> {
    let _ = verify_password(password, DUMMY_PASSWORD_HASH).map_err(internal)?;
    Ok(())
}

pub(crate) fn internal(error: impl std::fmt::Display) -> LoginError {
    tracing::error!("errore interno: {error}");
    LoginError::Internal
}

/// Stato HTTP degli handler POST esistenti (comportamento invariato).
pub(crate) fn status_of(error: LoginError) -> StatusCode {
    match error {
        LoginError::InvalidCredentials => StatusCode::UNAUTHORIZED,
        LoginError::Internal => StatusCode::INTERNAL_SERVER_ERROR,
    }
}

/// `POST /{tenant}/login` (form, fuori dalla guardia della UI). Un POST da
/// un'altra origine riceve 403 senza cookie: un form di un altro sito non
/// può far entrare il browser con le credenziali dell'attaccante (login
/// CSRF), come per le server function ([`crate::ui_auth::cross_site_request`]).
pub async fn tenant_login(
    State(state): State<crate::AppState>,
    client: Option<Extension<crate::ClientAddr>>,
    Extension(tenant_ctx): Extension<TenantContext>,
    jar: SignedCookieJar,
    headers: axum::http::HeaderMap,
    uri: axum::http::Uri,
    Form(form): Form<TenantLoginForm>,
) -> Result<Response, StatusCode> {
    if crate::ui_auth::cross_site_headers(&headers, &uri) {
        tracing::warn!("login del tenant da un'altra origine: rifiutato");
        return Ok(crate::ui_auth::forbidden_response());
    }
    let session = create_tenant_session(&tenant_ctx.db, &form.username, &form.password)
        .await
        .map_err(|error| {
            report_failure(&state, error, client.map(|Extension(client)| client.0));
            status_of(error)
        })?;
    let value = session_cookie_value(&tenant_ctx.slug, &session.token);
    let jar = jar.add(session_cookie(SESSION_COOKIE_NAME, value));
    Ok((jar, StatusCode::OK).into_response())
}

pub async fn tenant_logout(
    Extension(tenant_ctx): Extension<TenantContext>,
    jar: SignedCookieJar,
) -> Result<Response, StatusCode> {
    if let Some(cookie) = jar.get(SESSION_COOKIE_NAME) {
        delete_session(
            &tenant_ctx.db,
            TENANT_SESSIONS_COLLECTION,
            session_token(cookie.value()),
        )
        .await
        .map_err(|error| {
            tracing::error!("errore interno: {error}");
            StatusCode::INTERNAL_SERVER_ERROR
        })?;
    }
    let jar = jar.remove(Cookie::build(SESSION_COOKIE_NAME).path("/"));
    Ok((jar, StatusCode::OK).into_response())
}

/// Messaggio di credenziali non valide (utente inesistente o password
/// sbagliata: stesso testo, nessuna enumerazione).
pub use yggdrasil_ui::server::INVALID_CREDENTIALS;

/// Errore di login per la UI: 401 con [`INVALID_CREDENTIALS`] o 503 con il
/// messaggio generico; il dettaglio di un errore interno è già nel log.
pub(crate) fn login_failure(
    error: LoginError,
    login: crate::ui_auth::LoginPage<'_>,
) -> leptos::prelude::ServerFnError {
    match error {
        LoginError::InvalidCredentials => {
            crate::ui_auth::server_fn_failure(StatusCode::UNAUTHORIZED, INVALID_CREDENTIALS, login)
        }
        LoginError::Internal => crate::ui_auth::server_fn_failure(
            StatusCode::SERVICE_UNAVAILABLE,
            crate::ui_auth::SERVICE_UNAVAILABLE,
            login,
        ),
    }
}

/// Database del tenant `tenant` se esiste ed è attivo (come
/// [`crate::resolve_tenant`]); `None` per uno slug non valido, un tenant
/// inesistente o non attivo.
pub(crate) async fn active_tenant(
    state: &crate::AppState,
    tenant: &str,
) -> Result<Option<(yggdrasil_db::TenantSlug, mongodb::Database)>, LoginError> {
    let Ok(slug) = yggdrasil_db::TenantSlug::parse(tenant) else {
        return Ok(None);
    };
    match yggdrasil_db::get_tenant(&state.mongo, &slug).await {
        Ok(Some(document)) if document.status == yggdrasil_db::TenantStatus::Active => {
            let db = state.mongo.tenant(&slug);
            Ok(Some((slug, db)))
        }
        Ok(_) => Ok(None),
        Err(error) => Err(internal(error)),
    }
}

/// Server function `tenant_login` della UI: [`create_tenant_session`] nel
/// database del tenant, cookie `ygg_session` firmato con la chiave di
/// `AppState` e redirect alla dashboard `/{tenant}/`.
///
/// Un tenant inesistente o non attivo risponde come un utente inesistente
/// (stessa verifica fittizia della password, stesso messaggio).
pub async fn ui_tenant_login(
    tenant: String,
    username: String,
    password: String,
) -> Result<(), leptos::prelude::ServerFnError> {
    let login = crate::ui_auth::LoginPage::Tenant(&tenant);
    let (state, jar) = crate::ui_auth::server_fn_request(login).await?;
    let session = match active_tenant(&state, &tenant).await {
        Ok(Some((slug, db))) => create_tenant_session(&db, &username, &password)
            .await
            .map(|session| (slug, session)),
        Ok(None) => dummy_password_verification(&password).and(Err(LoginError::InvalidCredentials)),
        Err(error) => Err(error),
    };
    let (slug, session) = session.map_err(|error| {
        report_failure(&state, error, server_fn_client_ip());
        login_failure(error, login)
    })?;
    crate::ui_auth::set_response_cookies(jar.add(session_cookie(
        SESSION_COOKIE_NAME,
        session_cookie_value(&slug, &session.token),
    )));
    let landing = landing_path(&state.mongo, &slug, &session.subject_id).await;
    crate::ui_auth::redirect_after(&landing);
    Ok(())
}

/// Dove atterra l'utente dopo il login: la dashboard `/{t}/` se ha `Stato:
/// Lettura`; altrimenti «Il mio telefono» se ha `WebCti: Scrittura`
/// (pezzo 11); altrimenti «I miei contatti», che ogni utente del tenant può
/// aprire (spec dei contatti personali, §11). Un errore nel leggere i ruoli
/// porta alla dashboard come prima.
pub async fn landing_path(
    mongo: &yggdrasil_db::MongoContext,
    slug: &yggdrasil_db::TenantSlug,
    user_id: &str,
) -> String {
    let dashboard = format!("/{}/", slug.as_str());
    match yggdrasil_acl::resolve_effective_roles(mongo, slug, user_id).await {
        Ok(roles) => {
            let level = |module| yggdrasil_acl::effective_level(&roles, module);
            if level(yggdrasil_acl::Module::Stato) >= yggdrasil_acl::Level::Lettura {
                dashboard
            } else if level(yggdrasil_acl::Module::WebCti) >= yggdrasil_acl::Level::Scrittura {
                format!("/{}/admin/me/phone", slug.as_str())
            } else {
                format!("/{}/admin/me/contacts", slug.as_str())
            }
        }
        Err(error) => {
            tracing::error!("errore interno: {error}");
            dashboard
        }
    }
}

/// Server function `tenant_logout` della UI: richiede una sessione di quel
/// tenant, la cancella, rimuove il cookie e rimanda al login del tenant.
pub async fn ui_tenant_logout(tenant: String) -> Result<(), leptos::prelude::ServerFnError> {
    let user = crate::ui_auth::require_tenant_session(&tenant).await?;
    let login = crate::ui_auth::LoginPage::Tenant(&tenant);
    let (state, jar) = crate::ui_auth::server_fn_request(login).await?;
    if let Some(cookie) = jar.get(SESSION_COOKIE_NAME) {
        delete_session(
            &state.mongo.tenant(&user.tenant),
            TENANT_SESSIONS_COLLECTION,
            session_token(cookie.value()),
        )
        .await
        .map_err(|error| login_failure(internal(error), login))?;
    }
    crate::ui_auth::set_response_cookies(jar.remove(Cookie::build(SESSION_COOKIE_NAME).path("/")));
    crate::ui_auth::redirect_after(&format!("/{}/login", user.tenant.as_str()));
    Ok(())
}
