//! Ingresso della v1: estrattori del chiamante del tenant ([`V1Tenant`],
//! [`V1User`]) e della piattaforma, query con l'errore unico e guardia di
//! rotta [`v1_permission`].
//!
//! Il chiamante del tenant è un [`V1Caller`]: la sessione del pannello
//! (cookie `ygg_session`, valore `<slug>.<token>`), un'applicazione con il
//! suo token (`Authorization: Bearer yggt_…`, spec §9.1) o un utente con un
//! suo token personale (`Bearer yggp_…`, pezzo 10, spec §11). Se la
//! richiesta porta `Authorization` vale solo quella: un Bearer sbagliato è
//! 401 anche con un cookie valido, e il token non si legge mai dalla query
//! string. Le rotte dei dati dell'utente usano [`V1Me`] (sessione o token
//! personale con `me_access`), quelle della sola sessione [`V1User`].

use super::error::ApiError;
use crate::auth::{AuthRejection, SESSION_COOKIE_NAME, TenantPrincipal, password_change_route};
use crate::platform_auth::PlatformAdminId;
use crate::services::applications::{self, AppPrincipal, TokenRejection};
use crate::services::config_audit::{self, ConfigAction};
use crate::services::personal_tokens::{
    self, PersonalPrincipal, PersonalTokenRejection, limit_key,
};
use crate::services::security::PlatformCtx;
use crate::tenant::{AppState, TenantContext};
use axum::extract::{FromRequestParts, MatchedPath, Request};
use axum::http::request::Parts;
use axum::http::{HeaderMap, Method, StatusCode, Uri, header};
use axum::middleware::{Next, from_fn};
use axum::response::Response;
use axum::routing::Route;
use axum_extra::extract::cookie::SignedCookieJar;
use serde::de::DeserializeOwned;
use std::convert::Infallible;
use std::net::IpAddr;
use std::time::Instant;
use tower::{Layer, Service};
use yggdrasil_acl::{Level, Module, effective_level, grantable_to_applications};
use yggdrasil_auth::app_token::TokenKind;
use yggdrasil_auth::session::split_session_cookie;
use yggdrasil_db::{TenantSlug, TenantStatus, get_tenant};

/// Intestazione facoltativa con il tenant atteso.
pub const TENANT_HEADER: &str = "Yggdrasil-Tenant";

/// Chi fa una richiesta v1 del tenant. Niente `Debug`: il token di sessione
/// non deve finire in un log.
#[derive(Clone)]
pub enum V1Caller {
    /// Utente con la sessione del pannello (cookie).
    Session {
        principal: TenantPrincipal,
        token: String,
    },
    /// Applicazione con un token.
    Application(AppPrincipal),
    /// Utente con un suo token personale (pezzo 10): token, utente, ruoli e
    /// interno riletti a ogni richiesta.
    Personal(PersonalPrincipal),
}

impl V1Caller {
    /// Nome d'attore nell'audit: lo `user_id` della sessione,
    /// `applicazione:<id>` o `personale:<user_id>:<token_id>`.
    pub fn audit_name(&self) -> String {
        match self {
            V1Caller::Session { principal, .. } => principal.user_id.clone(),
            V1Caller::Application(app) => crate::services::audit::application_actor(&app.app_id),
            V1Caller::Personal(personal) => {
                crate::services::audit::personal_token_actor(&personal.user_id, &personal.token_id)
            }
        }
    }

    /// Livello del chiamante su `module`: per la sessione quello effettivo
    /// (breakglass compreso, `Scrittura` ovunque), per un'applicazione quello
    /// delle sue voci (`Nessuno` se assente, e sempre `Nessuno` sui moduli
    /// che non si concedono alle applicazioni), per un token personale quello
    /// effettivo del §7.2 (voci del token entro i livelli propri dell'utente
    /// adesso, mai il breakglass).
    pub fn level(&self, module: Module) -> Level {
        match self {
            V1Caller::Session { principal, .. } => {
                if principal.elevated {
                    Level::Scrittura
                } else {
                    effective_level(&principal.roles, module)
                }
            }
            V1Caller::Application(app) => {
                if !grantable_to_applications(module) {
                    return Level::Nessuno;
                }
                app.grants
                    .iter()
                    .filter(|grant| grant.module == module)
                    .map(|grant| grant.level)
                    .max()
                    .unwrap_or(Level::Nessuno)
            }
            V1Caller::Personal(personal) => personal.level(module),
        }
    }

    /// Il chiamante ha almeno `level` su `module`.
    pub fn permits(&self, module: Module, level: Level) -> bool {
        self.level(module) >= level
    }
}

/// Chiamante del tenant: contesto del tenant e chi chiama (sessione o
/// applicazione). Funziona da estrattore e da risultato della guardia di
/// rotta.
#[derive(Clone)]
pub struct V1Tenant {
    pub ctx: TenantContext,
    pub caller: V1Caller,
}

impl V1Tenant {
    /// Voce d'audit di configurazione di una scrittura riuscita, con chi
    /// chiama come attore ([`V1Caller::audit_name`]).
    pub async fn audit(&self, action: ConfigAction, subject: &str) {
        config_audit::record(&self.ctx, &self.caller.audit_name(), action, subject).await;
    }
}

/// Solo l'utente con la sessione del pannello: cambio della password,
/// utenti, ruoli, applicazioni, webhook, legame utente-interno. Un'applicazione
/// riceve 403 `user_required`, un token personale 403 `session_required`.
/// Niente `Debug`: il token di sessione non deve finire in un log.
#[derive(Clone)]
pub struct V1User {
    pub ctx: TenantContext,
    pub principal: TenantPrincipal,
    pub token: String,
}

/// L'utente dei propri dati (`GET /api/v1/me`, contatti e scelte
/// personali; spec §11.1): la sessione, o un token personale con
/// `me_access`. Un token personale senza `me_access` riceve 403 `forbidden`,
/// un'applicazione 403 `user_required`. `user_id` è il proprietario dei
/// dati; `caller` serve all'attore dell'audit e ai permessi. Niente `Debug`:
/// la sessione porta il suo token.
#[derive(Clone)]
pub struct V1Me {
    pub ctx: TenantContext,
    pub user_id: String,
    pub caller: V1Caller,
}

/// Sessione dell'amministratore della piattaforma.
#[derive(Debug, Clone)]
pub struct V1Platform {
    pub admin_id: String,
}

impl V1Platform {
    /// Contesto di una scrittura della piattaforma: l'amministratore della
    /// sessione e l'IP del client. Senza lo strato di `ClientAddr` (succede
    /// solo nei test) è 403 `forbidden`, come `require_client_addr` della
    /// REST di oggi: l'IP serve all'audit.
    pub fn ctx_for_write(
        &self,
        client: Option<&crate::ClientAddr>,
    ) -> Result<PlatformCtx, ApiError> {
        let client = client.ok_or_else(ApiError::forbidden)?;
        Ok(PlatformCtx {
            admin: PlatformAdminId(self.admin_id.clone()),
            ip: Some(client.0),
        })
    }
}

fn internal(error: impl std::fmt::Display) -> ApiError {
    tracing::error!("errore interno: {error}");
    ApiError::internal()
}

/// Metodi che scrivono: su questi vale il controllo d'origine.
fn is_write(method: &Method) -> bool {
    !matches!(
        *method,
        Method::GET | Method::HEAD | Method::OPTIONS | Method::TRACE
    )
}

/// 403 `forbidden` per una richiesta con il cookie partita da un'altra
/// origine.
fn cross_origin() -> ApiError {
    ApiError::new(
        StatusCode::FORBIDDEN,
        "forbidden",
        "Richiesta da un'altra origine.",
    )
}

fn check_origin(method: &Method, headers: &HeaderMap, uri: &Uri) -> Result<(), ApiError> {
    if is_write(method) && crate::ui_auth::cross_site_headers(headers, uri) {
        return Err(cross_origin());
    }
    Ok(())
}

/// Valore di un `Authorization: Bearer <token>`: `Some(Err(()))` se
/// l'intestazione c'è ma non è un Bearer leggibile (altro schema, byte non
/// validi), `None` se manca.
fn bearer_of(headers: &HeaderMap) -> Option<Result<&str, ()>> {
    let value = headers.get(header::AUTHORIZATION)?;
    let Ok(value) = value.to_str() else {
        return Some(Err(()));
    };
    match value.split_once(' ') {
        Some((scheme, token)) if scheme.eq_ignore_ascii_case("bearer") => Some(Ok(token.trim())),
        _ => Some(Err(())),
    }
}

/// Secondi interi da aspettare, arrotondati per eccesso.
fn ceil_secs(wait: std::time::Duration) -> u64 {
    wait.as_secs() + u64::from(wait.subsec_nanos() > 0)
}

/// Chiamante di un Bearer (spec §9.1-§9.5 del pezzo 2, §11 del pezzo 10):
/// il prefisso sceglie la collezione (`yggp_` token personali, ogni altro
/// valore token delle applicazioni, che rifiutano ciò che non è `yggt_`);
/// poi token valido, limite di frequenza, tenant atteso, ultimo uso. Solo i
/// rifiuti `unauthenticated` dovuti al token vanno al rilevatore (con l'IP
/// del client, se c'è). Il limite vale per ogni token riconosciuto dal
/// segreto, anche se poi rifiutato (scaduto, revocato, applicazione sospesa,
/// utente disattivato, tenant diverso): a secchiello vuoto la risposta è 429.
/// I token inventati restano fuori, così non riempiono la tabella dei
/// limiti. `tenant_header` è il valore di `Yggdrasil-Tenant`, se c'è. Usata
/// dall'estrattore e dal messaggio `auth` del WebSocket degli eventi.
pub(crate) async fn authenticate_bearer_value(
    state: &AppState,
    raw: &str,
    ip: Option<IpAddr>,
    tenant_header: Option<&str>,
) -> Result<V1Tenant, ApiError> {
    if is_personal(raw) {
        return authenticate_personal_value(state, raw, ip, tenant_header).await;
    }
    let (ctx, app) = match applications::authenticate_token(state, raw).await {
        Ok(found) => found,
        Err(rejection) => {
            return Err(match rejection {
                TokenRejection::Unknown => {
                    crate::security::runner::spawn_api_token_failure(state, ip);
                    ApiError::unauthenticated()
                }
                TokenRejection::Expired { token_id } => {
                    check_limits(state, &token_id)?;
                    ApiError::token_expired()
                }
                TokenRejection::Revoked { token_id } => {
                    check_limits(state, &token_id)?;
                    ApiError::token_revoked()
                }
                TokenRejection::Disabled { token_id } => {
                    check_limits(state, &token_id)?;
                    ApiError::application_disabled()
                }
                TokenRejection::Internal => ApiError::internal(),
            });
        }
    };
    check_limits(state, &app.token_id)?;
    if let Some(wanted) = tenant_header
        && wanted != ctx.slug.as_str()
    {
        return Err(ApiError::tenant_mismatch());
    }
    applications::touch_last_used(state, &ctx, &app.token_id).await;
    Ok(V1Tenant {
        ctx,
        caller: V1Caller::Application(app),
    })
}

/// Il Bearer ha il prefisso dei token personali (`yggp_`).
fn is_personal(raw: &str) -> bool {
    raw.strip_prefix(TokenKind::Personal.prefix())
        .is_some_and(|rest| rest.starts_with('_'))
}

/// Il codice v1 di un token personale rifiutato (spec §11.3), con l'id del
/// token se il segreto era giusto.
fn personal_rejection(rejection: PersonalTokenRejection) -> (ApiError, Option<String>) {
    match rejection {
        PersonalTokenRejection::Unknown => (ApiError::unauthenticated(), None),
        PersonalTokenRejection::Expired { token_id } => (ApiError::token_expired(), Some(token_id)),
        PersonalTokenRejection::Revoked { token_id } => (ApiError::token_revoked(), Some(token_id)),
        PersonalTokenRejection::UserDisabled { token_id } => {
            (ApiError::user_disabled(), Some(token_id))
        }
        PersonalTokenRejection::NotAllowed { token_id } => {
            (ApiError::token_not_allowed(), Some(token_id))
        }
        PersonalTokenRejection::PasswordChangeRequired { token_id } => {
            (ApiError::password_change_required(), Some(token_id))
        }
        PersonalTokenRejection::Internal => (ApiError::internal(), None),
    }
}

/// Un Bearer `yggp_…` (spec §11.2-§11.3): come per le applicazioni, ma con
/// il secchiello e l'ultimo uso sotto [`limit_key`] (`personal:<id>`). I
/// rifiuti con il segreto giusto consumano il secchiello e non vanno al
/// rilevatore; solo `Unknown` ci va.
async fn authenticate_personal_value(
    state: &AppState,
    raw: &str,
    ip: Option<IpAddr>,
    tenant_header: Option<&str>,
) -> Result<V1Tenant, ApiError> {
    let (ctx, personal) = match personal_tokens::authenticate(state, raw).await {
        Ok(found) => found,
        Err(PersonalTokenRejection::Unknown) => {
            crate::security::runner::spawn_api_token_failure(state, ip);
            return Err(ApiError::unauthenticated());
        }
        Err(rejection) => {
            let (error, token_id) = personal_rejection(rejection);
            if let Some(token_id) = token_id {
                check_limits(state, &limit_key(&token_id))?;
            }
            return Err(error);
        }
    };
    check_limits(state, &limit_key(&personal.token_id))?;
    if let Some(wanted) = tenant_header
        && wanted != ctx.slug.as_str()
    {
        return Err(ApiError::tenant_mismatch());
    }
    personal_tokens::touch_last_used(state, &ctx, &personal.token_id).await;
    Ok(V1Tenant {
        ctx,
        caller: V1Caller::Personal(personal),
    })
}

/// Valore di `Yggdrasil-Tenant`: un valore con byte non validi diventa la
/// stringa vuota, che non è mai uno slug (quindi `tenant_mismatch`).
pub(crate) fn tenant_header(headers: &HeaderMap) -> Option<&str> {
    headers
        .get(TENANT_HEADER)
        .map(|value| value.to_str().unwrap_or(""))
}

/// IP del client della richiesta, se lo strato di `ClientAddr` l'ha messo.
fn client_ip(parts: &Parts) -> Option<IpAddr> {
    parts
        .extensions
        .get::<crate::ClientAddr>()
        .map(|client| client.0)
}

/// Una richiesta dal secchiello del token (`key`: l'id nudo per le
/// applicazioni, [`limit_key`] per i token personali): `rate_limited` se è
/// vuoto.
fn check_limits(state: &AppState, key: &str) -> Result<(), ApiError> {
    let allowed =
        crate::util::lock_unpoisoned(&state.security.api_limits).check(key, Instant::now());
    allowed.map_err(|wait| ApiError::rate_limited(ceil_secs(wait)))
}

/// Chiamante del tenant di una richiesta v1: il Bearer se c'è
/// `Authorization`, altrimenti la sessione del cookie.
async fn authenticate_tenant(state: &AppState, parts: &Parts) -> Result<V1Tenant, ApiError> {
    match bearer_of(&parts.headers) {
        Some(Ok(raw)) => {
            return authenticate_bearer_value(
                state,
                raw,
                client_ip(parts),
                tenant_header(&parts.headers),
            )
            .await;
        }
        Some(Err(())) => return Err(ApiError::unauthenticated()),
        None => {}
    }
    authenticate_session(state, parts).await
}

/// Tenant e utente della sessione di una richiesta v1.
async fn authenticate_session(state: &AppState, parts: &Parts) -> Result<V1Tenant, ApiError> {
    check_origin(&parts.method, &parts.headers, &parts.uri)?;
    let jar = SignedCookieJar::from_headers(&parts.headers, state.key.clone());
    let cookie = jar
        .get(SESSION_COOKIE_NAME)
        .ok_or_else(ApiError::unauthenticated)?;
    session_of_cookie(state, &parts.headers, cookie.value(), || {
        parts
            .extensions
            .get::<MatchedPath>()
            .is_some_and(|path| password_change_route(parts.method.as_str(), path.as_str()))
    })
    .await
}

/// Tenant e utente del valore del cookie di sessione (`<slug>.<token>`):
/// tenant atteso (`Yggdrasil-Tenant` in `headers`), tenant attivo, sessione
/// valida. Una sessione limitata (password da cambiare) passa solo se
/// `password_change_allowed` dice che la rotta lo ammette.
async fn session_of_cookie(
    state: &AppState,
    headers: &HeaderMap,
    value: &str,
    password_change_allowed: impl FnOnce() -> bool,
) -> Result<V1Tenant, ApiError> {
    // Il tenant sta nel cookie: un cookie senza slug (formato di prima) non
    // vale sulla v1.
    let (slug, token) = split_session_cookie(value);
    let slug = slug
        .and_then(|slug| TenantSlug::parse(slug).ok())
        .ok_or_else(ApiError::unauthenticated)?;
    if let Some(wanted) = tenant_header(headers)
        && wanted != slug.as_str()
    {
        return Err(ApiError::tenant_mismatch());
    }
    let tenant = get_tenant(&state.mongo, &slug).await.map_err(internal)?;
    if tenant.is_none_or(|tenant| tenant.status != TenantStatus::Active) {
        return Err(ApiError::unauthenticated());
    }
    let db = state.mongo.tenant(&slug);
    let principal = crate::auth::tenant_principal(state, &slug, &db, value)
        .await
        .map_err(|rejection| match rejection {
            AuthRejection::Internal => ApiError::internal(),
            _ => ApiError::unauthenticated(),
        })?
        .ok_or_else(ApiError::unauthenticated)?;
    if principal.must_change_password && !password_change_allowed() {
        return Err(ApiError::password_change_required());
    }
    Ok(V1Tenant {
        ctx: TenantContext { slug, db },
        caller: V1Caller::Session {
            principal,
            token: token.to_string(),
        },
    })
}

/// Credenziale dell'apertura del WebSocket degli eventi (spec §10.1): il
/// Bearer se c'è `Authorization` (vale solo lui), altrimenti la sessione del
/// cookie con il controllo d'origine anche sul `GET` (una pagina di un altro
/// sito non apre il WebSocket con il cookie dell'utente); `Ok(None)` se non
/// c'è né l'una né l'altra (credenziale nel primo messaggio). La query
/// string non si legge mai.
pub(crate) async fn authenticate_ws_upgrade(
    state: &AppState,
    headers: &HeaderMap,
    uri: &Uri,
    ip: Option<IpAddr>,
) -> Result<Option<V1Tenant>, ApiError> {
    match bearer_of(headers) {
        Some(Ok(raw)) => {
            return authenticate_bearer_value(state, raw, ip, tenant_header(headers))
                .await
                .map(Some);
        }
        Some(Err(())) => return Err(ApiError::unauthenticated()),
        None => {}
    }
    let jar = SignedCookieJar::from_headers(headers, state.key.clone());
    let Some(cookie) = jar.get(SESSION_COOKIE_NAME) else {
        return Ok(None);
    };
    if crate::ui_auth::cross_site_headers(headers, uri) {
        return Err(cross_origin());
    }
    // Nessuna rotta del WebSocket serve a cambiare la password.
    session_of_cookie(state, headers, cookie.value(), || false)
        .await
        .map(Some)
}

/// Il valore del Bearer di `Authorization`, se c'è ed è leggibile: serve al
/// WebSocket degli eventi per rileggere la credenziale dell'apertura.
pub(crate) fn bearer_token(headers: &HeaderMap) -> Option<&str> {
    bearer_of(headers).and_then(Result::ok)
}

/// Rilettura della credenziale di una connessione aperta del WebSocket degli
/// eventi (spec §10.6): il token con [`applications::authenticate_token`] o
/// [`personal_tokens::authenticate`] (`raw_token`, senza segnalazione al
/// rilevamento né limite di frequenza: non è una richiesta del client), la
/// sessione con il tenant ancora attivo e
/// [`crate::auth::tenant_principal`]. Errori con i codici del pezzo 2 e del
/// §11.3 del pezzo 10; un token che ora porta a un altro tenant (o a un
/// altro utente) è `unauthenticated`.
pub(crate) async fn recheck_credential(
    state: &AppState,
    current: &V1Tenant,
    raw_token: Option<&str>,
) -> Result<V1Tenant, ApiError> {
    match &current.caller {
        V1Caller::Application(_) => {
            let raw = raw_token.ok_or_else(ApiError::unauthenticated)?;
            let (ctx, app) =
                applications::authenticate_token(state, raw)
                    .await
                    .map_err(|rejection| match rejection {
                        TokenRejection::Unknown => ApiError::unauthenticated(),
                        TokenRejection::Expired { .. } => ApiError::token_expired(),
                        TokenRejection::Revoked { .. } => ApiError::token_revoked(),
                        TokenRejection::Disabled { .. } => ApiError::application_disabled(),
                        TokenRejection::Internal => ApiError::internal(),
                    })?;
            if ctx.slug != current.ctx.slug {
                return Err(ApiError::unauthenticated());
            }
            Ok(V1Tenant {
                ctx,
                caller: V1Caller::Application(app),
            })
        }
        V1Caller::Personal(current_personal) => {
            let raw = raw_token.ok_or_else(ApiError::unauthenticated)?;
            let (ctx, personal) = personal_tokens::authenticate(state, raw)
                .await
                .map_err(|rejection| personal_rejection(rejection).0)?;
            if ctx.slug != current.ctx.slug
                || personal.token_id != current_personal.token_id
                || personal.user_id != current_personal.user_id
            {
                return Err(ApiError::unauthenticated());
            }
            Ok(V1Tenant {
                ctx,
                caller: V1Caller::Personal(personal),
            })
        }
        V1Caller::Session { token, .. } => {
            let slug = &current.ctx.slug;
            let tenant = get_tenant(&state.mongo, slug).await.map_err(internal)?;
            if tenant.is_none_or(|tenant| tenant.status != TenantStatus::Active) {
                return Err(ApiError::unauthenticated());
            }
            let principal = crate::auth::tenant_principal(state, slug, &current.ctx.db, token)
                .await
                .map_err(|_| {
                    tracing::warn!(
                        "rilettura della sessione del WebSocket degli eventi non riuscita (tenant {})",
                        slug.as_str()
                    );
                    ApiError::internal()
                })?
                .filter(|principal| !principal.must_change_password)
                .ok_or_else(ApiError::unauthenticated)?;
            Ok(V1Tenant {
                ctx: current.ctx.clone(),
                caller: V1Caller::Session {
                    principal,
                    token: token.clone(),
                },
            })
        }
    }
}

impl FromRequestParts<AppState> for V1Tenant {
    type Rejection = ApiError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        // Già autenticata dalla guardia di rotta.
        if let Some(session) = parts.extensions.get::<V1Tenant>() {
            return Ok(session.clone());
        }
        authenticate_tenant(state, parts).await
    }
}

impl FromRequestParts<AppState> for V1User {
    type Rejection = ApiError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        let tenant = V1Tenant::from_request_parts(parts, state).await?;
        match tenant.caller {
            V1Caller::Session { principal, token } => Ok(V1User {
                ctx: tenant.ctx,
                principal,
                token,
            }),
            V1Caller::Application(_) => Err(ApiError::user_required()),
            V1Caller::Personal(_) => Err(ApiError::session_required()),
        }
    }
}

impl FromRequestParts<AppState> for V1Me {
    type Rejection = ApiError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        let tenant = V1Tenant::from_request_parts(parts, state).await?;
        let user_id = match &tenant.caller {
            V1Caller::Session { principal, .. } => principal.user_id.clone(),
            V1Caller::Personal(personal) if personal.me_access => personal.user_id.clone(),
            V1Caller::Personal(_) => return Err(ApiError::forbidden()),
            V1Caller::Application(_) => return Err(ApiError::user_required()),
        };
        Ok(V1Me {
            ctx: tenant.ctx,
            user_id,
            caller: tenant.caller,
        })
    }
}

impl FromRequestParts<AppState> for V1Platform {
    type Rejection = ApiError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        // Solo la sessione della piattaforma: un Bearer qui non vale mai.
        if parts.headers.contains_key(header::AUTHORIZATION) {
            return Err(ApiError::unauthenticated());
        }
        check_origin(&parts.method, &parts.headers, &parts.uri)?;
        let jar = SignedCookieJar::from_headers(&parts.headers, state.key.clone());
        match crate::ui_auth::authorize_platform(state, &jar).await {
            Ok(PlatformAdminId(admin_id)) => Ok(V1Platform { admin_id }),
            Err(crate::ui_auth::UiAuthError::Internal) => Err(ApiError::internal()),
            Err(crate::ui_auth::UiAuthError::Forbidden) => Err(ApiError::forbidden()),
            Err(crate::ui_auth::UiAuthError::PasswordChangeRequired) => {
                Err(ApiError::password_change_required())
            }
            Err(crate::ui_auth::UiAuthError::Unauthenticated) => Err(ApiError::unauthenticated()),
        }
    }
}

/// Query string con l'errore unico: un valore illeggibile è `validation`
/// sul campo che l'ha causato.
pub struct V1Query<T>(pub T);

/// Nomi dei parametri di query della v1, per attribuire l'errore al campo.
/// Quelli dei pezzi 1-6, poi quelli della configurazione del tenant (pezzo
/// 7a, spec §7-§14: filtri degli elenchi e anteprima degli orari; pezzo 7b,
/// spec §7-§15: filtri e anteprima della conservazione; pezzi 8a e 8b): i nomi
/// nuovi stanno in fondo, così un messaggio che ne cita più d'uno si
/// attribuisce come prima.
const QUERY_FIELDS: &[&str] = &[
    "limit",
    "cursor",
    "q",
    "active",
    "role",
    "number",
    "mode",
    "dry_run",
    "from",
    "to",
    "direction",
    "outcome",
    // Pezzo 7a.
    "hot_desk",
    "class_of_service",
    "occupied",
    "auth_mode",
    "trunk",
    "did",
    "days",
    // Pezzo 7b: filtri degli elenchi e anteprima della conservazione.
    "origin",
    "member",
    "enabled",
    "folder",
    "extension",
    "retention_days",
    // Pezzo 8a: filtri dei telefoni, del catalogo, dei firmware e controllo
    // preventivo del caricamento (`extension` c'è già, dal pezzo 7b).
    "vendor",
    "model",
    "kind",
    "outdated",
    "version",
    "models",
    "file_name",
    "sha256",
    "note",
    "size",
    // Pezzo 8b: filtri delle reti, dei blocchi e degli eventi della
    // sicurezza (`outcome` e `kind` ci sono già).
    "zone",
    "implicit",
    "history",
    "scope",
    "source",
    "ip",
    // Pezzo 9: registro delle consegne dei webhook.
    "status",
    "type",
    // Pezzo 10: elenco dei token personali del tenant (`status` c'è già).
    "user_id",
];

/// Campo a cui attribuire una query illeggibile: quello all'inizio del
/// percorso dell'errore (`query string: from: ...`), altrimenti il primo
/// citato nel testo, altrimenti `query`. Il percorso viene prima: il
/// messaggio di un valore sbagliato può contenere il nome di un altro campo.
fn query_field(text: &str) -> &'static str {
    let from_path = text.split_once("query string: ").and_then(|(_, rest)| {
        QUERY_FIELDS
            .iter()
            .copied()
            .find(|field| rest.starts_with(&format!("{field}: ")))
    });
    from_path
        .or_else(|| {
            QUERY_FIELDS
                .iter()
                .copied()
                .find(|field| text.contains(&format!("{field}: ")))
        })
        .unwrap_or("query")
}

impl<T: DeserializeOwned, S: Send + Sync> FromRequestParts<S> for V1Query<T> {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, _: &S) -> Result<Self, Self::Rejection> {
        match axum::extract::Query::<T>::try_from_uri(&parts.uri) {
            Ok(axum::extract::Query(value)) => Ok(V1Query(value)),
            Err(rejection) => {
                let field = query_field(&rejection.body_text());
                Err(ApiError::validation(
                    field,
                    format!("Il parametro «{field}» non è valido."),
                ))
            }
        }
    }
}

/// Corpo JSON con l'errore unico: un corpo illeggibile o con un campo
/// sbagliato è `validation` sul campo che l'ha causato.
pub struct V1Json<T>(pub T);

/// Nomi dei campi dei corpi della v1, per attribuire l'errore al campo.
/// Quelli dei pezzi 1-6, poi quelli della configurazione del tenant (pezzo
/// 7a, spec §7-§14; pezzo 7b, spec §7-§15), in fondo per non cambiare
/// l'attribuzione di prima. Un
/// campo sconosciuto (`deny_unknown_fields`) si attribuisce al primo campo
/// noto citato nell'elenco «expected one of» del messaggio: è il limite
/// segnato nel backlog (Ruling P16), i test non ne fissano il `field`.
const BODY_FIELDS: &[&str] = &[
    "username",
    "display_name",
    "email",
    "password",
    "roles",
    "active",
    "slug",
    "name",
    "description",
    "priority",
    "grants",
    "current_password",
    "new_password",
    "level",
    "module",
    "first_name",
    "last_name",
    "company",
    "numbers",
    "notes",
    "ids",
    "caller_name",
    "phone_directory",
    "confirm",
    "extension",
    "to",
    "mode",
    "dnd",
    "status",
    // Pezzo 7a: interni, PIN, legame utente, postazioni (§7-§8).
    "number",
    "outbound_caller_id",
    "encryption",
    "class_of_service",
    "max_devices",
    "mobile_number",
    "hot_desk",
    "can_record_sounds",
    "record_mode",
    "record_on_demand",
    "allowed_networks",
    "pin",
    "user_id",
    // Follow-me e filtro segretaria (§7.6).
    "initial_ring_s",
    "steps",
    "confirm_external",
    "secretaries",
    "strategy",
    "ring_seconds",
    "pass_numbers",
    "pass_extensions",
    "no_answer",
    // Trunk e listino (§9).
    "host",
    "port",
    "auth_mode",
    "caller_id",
    "transport",
    "max_channels",
    "accepts_foreign_cli",
    "tariff",
    // Rotte, regole, gruppo «altrimenti», registrazione (§10-§11).
    "pattern",
    "strip",
    "prepend",
    "trunk",
    "rules",
    "trunks",
    "did",
    "destination",
    "external_class",
    "enabled",
    "announce",
    "announce_sound",
    // Classi e orari (§12-§13).
    "allowed_routes",
    // Impostazioni, SMTP, modello dell'email (§14).
    "timezone",
    "language",
    "default_country",
    "cdr_retention_months",
    "mask_external_names",
    "cdr_default_path_view",
    "security",
    "user",
    "subject",
    "body",
    // Mittente del server SMTP (§14): in fondo, dopo `body`, così un
    // messaggio che cita `body` non cambia attribuzione.
    "from",
    // Pezzo 7b: audio, IVR, ring group, paging (§7-§10).
    "phone_code",
    "file",
    "origin",
    "greeting",
    "options",
    "timeout_s",
    "timeout_repeats",
    "no_input",
    "invalid_sound",
    "invalid_attempts",
    "invalid",
    "direct_dial",
    "members",
    "ring_s",
    "cid_prefix",
    "skip_busy",
    "auto_answer",
    "max_seconds",
    "allowed_classes",
    // Parcheggio e conferenze (§11-§12).
    "first_slot",
    "slot_count",
    "on_timeout",
    "fallback",
    "music_class",
    "announce_slot",
    "user_pin",
    "admin_pin",
    "max_members",
    "wait_for_admin",
    "end_on_admin_leave",
    "muted_on_join",
    "announce_count",
    "join_leave_sound",
    "trunk_reachable",
    "record",
    "record_announce_sound",
    // Caselle vocali e registrazioni (§13-§14).
    "attach",
    "delete_after_email",
    "max_messages",
    "skip_pin_on_own_phone",
    "on_no_answer",
    "on_busy",
    "on_unavailable",
    "folder",
    "retention_days",
    // Code (§15).
    "moh",
    "join_sound",
    "announce_every_s",
    "announce_position",
    "announce_holdtime",
    "periodic_sound",
    "max_wait_s",
    "max_len",
    "on_full",
    "on_no_agents",
    "agent_ring_s",
    "retry_s",
    "wrapup_s",
    "dynamic_agents",
    "member",
    // Pezzo 8a: telefoni, tasti, impostazioni, directory, file personalizzati,
    // firmware, provisioning di piattaforma e TFTP (§8-§16).
    "mac",
    "vendor",
    "model",
    "label",
    "extra_lines",
    "expansion_modules",
    "overrides",
    "keys",
    "source",
    "sip_host",
    "resync_min",
    "networks",
    "time_format",
    "ringtone",
    "immediate",
    "extensions",
    "shared",
    "personal",
    "max_entries",
    "refresh_min",
    "outside_prefix",
    "type",
    "version",
    "public_url",
    "allow_plain_http",
    "models",
    "note",
    // Pezzo 8b: sicurezza, backup e SIP TLS della piattaforma (`note`,
    // `enabled` e `source` ci sono già).
    "network",
    "zone",
    "sip",
    "web_tenant",
    "web_platform",
    "provisioning",
    "ip",
    "duration_s",
    "scope",
    "sip_password",
    "sip_scan",
    "web_login",
    "prov_scan",
    "ban_base_s",
    "ban_max_s",
    "repeat_memory_s",
    "scheduled",
    "time",
    "keep",
    "include_voicemail",
    "tenant",
    "confirm_restart",
    // Pezzo 9: webhook (`description`, `enabled`, `networks` e `network` ci
    // sono già) e reti interne della piattaforma.
    "url",
    "events",
    "keep_previous",
    "tenants",
    // Pezzo 10: creazione di un token personale (`label` e `grants` ci sono
    // già).
    "expires_at",
    "me_access",
    // Fase 5, pezzo 1: portafoglio credenziali (`name`, `description`, `kind`
    // e `username` ci sono già).
    "value",
];

/// Campo a cui attribuire un corpo illeggibile: il primo segmento del
/// percorso dell'errore (`numbers[0].type: ...` → `numbers`), altrimenti il
/// campo citato fra apici inversi (`missing field `name``), altrimenti
/// `body`.
fn body_field(text: &str) -> &'static str {
    let from_path = text
        .split_once("target type: ")
        .and_then(|(_, rest)| rest.split_once(": "))
        .and_then(|(path, _)| path.split(['.', '[']).next())
        .and_then(|top| BODY_FIELDS.iter().copied().find(|field| *field == top));
    from_path
        .or_else(|| {
            BODY_FIELDS
                .iter()
                .copied()
                .find(|field| text.contains(&format!("`{field}`")))
        })
        .unwrap_or("body")
}

impl<T: DeserializeOwned, S: Send + Sync> axum::extract::FromRequest<S> for V1Json<T> {
    type Rejection = ApiError;

    async fn from_request(request: Request, state: &S) -> Result<Self, Self::Rejection> {
        match axum::Json::<T>::from_request(request, state).await {
            Ok(axum::Json(value)) => Ok(V1Json(value)),
            // Oltre il limite del corpo (2 MiB salvo rotte con il proprio):
            // 413, non un errore di forma.
            Err(rejection) if rejection.status() == StatusCode::PAYLOAD_TOO_LARGE => {
                Err(ApiError::new(
                    StatusCode::PAYLOAD_TOO_LARGE,
                    "validation",
                    "Il corpo della richiesta è troppo grande.",
                )
                .with_field("body"))
            }
            Err(rejection) => {
                let field = body_field(&rejection.body_text());
                let status = if matches!(
                    rejection,
                    axum::extract::rejection::JsonRejection::JsonDataError(_)
                ) {
                    StatusCode::UNPROCESSABLE_ENTITY
                } else {
                    StatusCode::BAD_REQUEST
                };
                Err(ApiError::new(
                    status,
                    "validation",
                    format!("Il corpo della richiesta non è valido ({field})."),
                )
                .with_field(field))
            }
        }
    }
}

async fn permission_middleware(
    module: Module,
    level: Level,
    own_extension: bool,
    request: Request,
    next: Next,
) -> Result<Response, ApiError> {
    let state = request
        .extensions()
        .get::<AppState>()
        .cloned()
        .ok_or_else(|| internal("stato dell'applicazione assente dalla rotta v1"))?;
    let (mut parts, body) = request.into_parts();
    let tenant = authenticate_tenant(&state, &parts).await?;
    // Un token personale con `WebCti: Scrittura` passa anche senza il livello
    // del modulo: il servizio limita poi l'ambito al proprio interno.
    let web_cti = own_extension
        && matches!(tenant.caller, V1Caller::Personal(_))
        && tenant.caller.permits(Module::WebCti, Level::Scrittura);
    if !tenant.caller.permits(module, level) && !web_cti {
        return Err(ApiError::forbidden());
    }
    parts.extensions.insert(tenant);
    Ok(next.run(Request::from_parts(parts, body)).await)
}

/// Guardia di rotta: chiamante del tenant e permesso `module: level` chiesto
/// a [`V1Caller::permits`], con il corpo d'errore unico (401, 403). Da applicare con `route_layer`; il
/// router v1 mette lo stato dell'applicazione nelle richieste.
pub fn v1_permission(
    module: Module,
    level: Level,
) -> impl Layer<
    Route,
    Service: Service<Request, Response = Response, Error = Infallible, Future: Send + 'static>
                 + Clone
                 + Send
                 + Sync
                 + 'static,
> + Clone
+ Send
+ Sync
+ 'static {
    from_fn(move |request: Request, next: Next| {
        permission_middleware(module, level, false, request, next)
    })
}

/// Come [`v1_permission`], ma passa anche un token personale con `WebCti:
/// Scrittura` (pezzo 11, spec §15): per le rotte `OwnExtensionRoute`, dove
/// il servizio riduce poi l'ambito al solo interno legato all'utente.
/// Sessione e applicazioni passano solo con `module: level`.
pub fn v1_permission_or_own_extension(
    module: Module,
    level: Level,
) -> impl Layer<
    Route,
    Service: Service<Request, Response = Response, Error = Infallible, Future: Send + 'static>
                 + Clone
                 + Send
                 + Sync
                 + 'static,
> + Clone
+ Send
+ Sync
+ 'static {
    from_fn(move |request: Request, next: Next| {
        permission_middleware(module, level, true, request, next)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::Ipv4Addr;

    #[test]
    fn ctx_for_write_needs_client_addr() {
        let platform = V1Platform {
            admin_id: "admin-1".to_string(),
        };
        let refused = platform.ctx_for_write(None).expect_err("senza ClientAddr");
        assert_eq!(refused.status, StatusCode::FORBIDDEN);
        assert_eq!(refused.code, "forbidden");
        let client = crate::ClientAddr(IpAddr::V4(Ipv4Addr::new(192, 0, 2, 7)));
        let ctx = platform.ctx_for_write(Some(&client)).expect("contesto");
        assert_eq!(ctx.admin.0, "admin-1");
        assert_eq!(ctx.ip, Some(IpAddr::V4(Ipv4Addr::new(192, 0, 2, 7))));
    }
}
