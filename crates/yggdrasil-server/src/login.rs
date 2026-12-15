//! Login e logout del tenant (server function della UI) e le parti comuni
//! con il login della piattaforma: verifica delle credenziali, cookie di
//! sessione, errori.

use crate::auth::SESSION_COOKIE_NAME;
use axum::http::StatusCode;
use axum_extra::extract::cookie::Cookie;
use std::time::Duration;
use yggdrasil_auth::session::{
    Session, TENANT_SESSIONS_COLLECTION, create_session, delete_session, session_cookie_value,
    split_session_cookie,
};
use yggdrasil_auth::user::{find_user_by_username, set_last_login_at};
use yggdrasil_auth::{DUMMY_PASSWORD_HASH, verify_password};
// Messaggio di credenziali non valide (utente inesistente o password
// sbagliata: stesso testo, nessuna enumerazione).
use yggdrasil_ui::server::INVALID_CREDENTIALS;

pub(crate) const SESSION_TTL: Duration = Duration::from_secs(24 * 60 * 60);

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
/// `HttpOnly`, `Secure`, `SameSite=Strict`, `Path=/`. Usato dalle server
/// function di login della UI.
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
    let session = match crate::tenant::active_tenant(&state, &tenant).await {
        Ok(context) => create_tenant_session(&context.db, &username, &password)
            .await
            .map(|session| (context.slug, session)),
        Err(crate::tenant::ActiveTenantError::NotFound) => {
            dummy_password_verification(&password).and(Err(LoginError::InvalidCredentials))
        }
        Err(crate::tenant::ActiveTenantError::Db(error)) => Err(internal(error)),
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
    let (_state, jar, context, _) = crate::ui_auth::tenant_request(&tenant, None).await?;
    end_session(
        &context.db,
        TENANT_SESSIONS_COLLECTION,
        jar,
        SESSION_COOKIE_NAME,
        // Valore `<slug>.<token>` o, di prima, solo il token.
        |value| split_session_cookie(value).1,
        crate::ui_auth::LoginPage::Tenant(&tenant),
        &format!("/{}/login", context.slug.as_str()),
    )
    .await
}

/// Corpo comune dei logout delle server function: cancella da
/// `collection` la sessione del cookie `cookie_name` (il token lo dà
/// `token_of` dal valore), rimuove il cookie e rimanda a `redirect`.
pub(crate) async fn end_session(
    db: &mongodb::Database,
    collection: &str,
    jar: axum_extra::extract::cookie::SignedCookieJar,
    cookie_name: &'static str,
    token_of: fn(&str) -> &str,
    login: crate::ui_auth::LoginPage<'_>,
    redirect: &str,
) -> Result<(), leptos::prelude::ServerFnError> {
    if let Some(cookie) = jar.get(cookie_name) {
        delete_session(db, collection, token_of(cookie.value()))
            .await
            .map_err(|error| login_failure(internal(error), login))?;
    }
    crate::ui_auth::set_response_cookies(jar.remove(Cookie::build(cookie_name).path("/")));
    crate::ui_auth::redirect_after(redirect);
    Ok(())
}
