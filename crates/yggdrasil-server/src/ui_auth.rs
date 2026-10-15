//! Permessi espliciti della UI web e guardia delle pagine.
//!
//! Ogni pagina di [`yggdrasil_ui::App`] ha una voce in [`UI_PAGES`] e ogni
//! server function una voce in [`UI_SERVER_FNS`], con il loro accesso
//! dichiarato (kickoff §4.4: nessuna inferenza dal nome). Un test
//! (`tests/ui_routes_declared.rs`) fallisce se una pagina o una server
//! function manca, e la guardia [`ui_guard`] rifiuta a runtime ciò che non
//! trova (fail-closed).
//!
//! La valutazione del permesso è quella di `yggdrasil_acl::Authorized`
//! (ruoli effettivi, breakglass), tramite [`yggdrasil_acl::check_permission`];
//! la sessione si risolve come nel middleware [`crate::auth::authenticate_tenant_user`].

use crate::auth::{SESSION_COOKIE_NAME, tenant_principal};
use crate::platform_auth::{PLATFORM_SESSION_COOKIE_NAME, PlatformAdminId};
use crate::tenant::AppState;
use axum::extract::{FromRequestParts, MatchedPath, RawPathParams, Request, State};
use axum::http::{StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Redirect, Response};
use axum_extra::extract::cookie::SignedCookieJar;
use leptos::prelude::{Owner, RenderHtml};
use mongodb::bson::doc;
use yggdrasil_acl::{Level, Module, PermissionDeclaration, RequiredPermission, check_permission};
use yggdrasil_auth::session::{PLATFORM_SESSIONS_COLLECTION, validate_session};
use yggdrasil_auth::user::{USERS_COLLECTION, User};
use yggdrasil_db::{TenantSlug, TenantStatus, get_tenant};

/// Chi può aprire una pagina (o chiamare una server function).
#[derive(Debug, Clone, Copy)]
pub enum UiAccess {
    /// Chiunque, senza sessione (pagine di login).
    Public,
    /// Amministratore della piattaforma con sessione valida.
    PlatformSession,
    /// Utente del tenant del percorso con almeno questo permesso.
    Tenant(RequiredPermission),
}

/// Pagina della UI: percorso nel formato di axum (quello di
/// `leptos_axum::generate_route_list`), accesso e nome dell'operazione.
#[derive(Debug, Clone, Copy)]
pub struct UiPage {
    pub path: &'static str,
    pub access: UiAccess,
    pub operation: &'static str,
}

/// Server function della UI: percorso completo (prefisso compreso, `/api/…`
/// o `/setup/api/…`), accesso dichiarato e nome dell'operazione. La server
/// function stessa verifica l'accesso con [`authorize_tenant`] o
/// [`authorize_platform`]: il tenant è un suo argomento, non un segmento del
/// percorso, quindi la guardia non può farlo al suo posto.
#[derive(Debug, Clone, Copy)]
pub struct UiServerFn {
    pub path: &'static str,
    pub access: UiAccess,
    pub operation: &'static str,
}

/// Permesso della dashboard del tenant.
pub const STATO_LETTURA: RequiredPermission = RequiredPermission {
    module: Module::Stato,
    level: Level::Lettura,
};

pub const UI_PAGES: &[UiPage] = &[
    UiPage {
        path: "/{tenant}/",
        access: UiAccess::Tenant(STATO_LETTURA),
        operation: "ui.tenant_dashboard",
    },
    UiPage {
        path: "/{tenant}/login",
        access: UiAccess::Public,
        operation: "ui.tenant_login",
    },
    UiPage {
        path: "/platform/",
        access: UiAccess::PlatformSession,
        operation: "ui.platform_dashboard",
    },
    UiPage {
        path: "/platform/login",
        access: UiAccess::Public,
        operation: "ui.platform_login",
    },
];

/// Nessuna server function ancora: login, logout, stato e wizard aggiungono
/// qui la propria voce.
pub const UI_SERVER_FNS: &[UiServerFn] = &[];

inventory::submit! {
    PermissionDeclaration { module: Module::Stato, level: Level::Lettura, operation: "ui.tenant_dashboard", route: "GET /{tenant}/" }
}

/// Percorsi di `paths` (le pagine dell'app) senza una voce in [`UI_PAGES`].
pub fn undeclared_pages(paths: &[String]) -> Vec<String> {
    paths
        .iter()
        .filter(|path| !UI_PAGES.iter().any(|page| page.path == path.as_str()))
        .cloned()
        .collect()
}

/// Server function registrate (inventario di `server_fn`, lo stesso che
/// `leptos_routes_with_context` monta nel router) senza una voce in
/// [`UI_SERVER_FNS`]. Ordinate per percorso.
pub fn undeclared_server_fns() -> Vec<String> {
    let mut naked: Vec<String> = leptos::server_fn::axum::server_fn_paths()
        .map(|(path, _method)| path)
        .filter(|path| !is_declared_server_fn(path))
        .map(str::to_string)
        .collect();
    naked.sort();
    naked.dedup();
    naked
}

fn is_declared_server_fn(path: &str) -> bool {
    UI_SERVER_FNS.iter().any(|function| function.path == path)
}

/// Esito negativo di un controllo d'accesso della UI.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UiAuthError {
    /// Nessuna sessione valida per quel tenant (o per la piattaforma):
    /// le pagine rimandano al login, le server function rispondono 401.
    Unauthenticated,
    /// Sessione valida senza il permesso richiesto: 403.
    Forbidden,
    /// Errore interno (MongoDB): 500, dettagli solo nel log.
    Internal,
}

/// Utente del tenant autorizzato da [`authorize_tenant`]; la guardia lo
/// aggiunge alle estensioni della richiesta.
#[derive(Debug, Clone)]
pub struct TenantUser {
    pub user_id: String,
    pub username: String,
    pub tenant: TenantSlug,
}

/// Sessione del tenant `tenant` → ruoli effettivi → breakglass → livello.
///
/// La sessione è cercata nel database del tenant indicato: il cookie di un
/// altro tenant non vi esiste e dà `Unauthenticated`, come un tenant
/// inesistente o non attivo e un utente cancellato.
pub async fn authorize_tenant(
    state: &AppState,
    tenant: &str,
    jar: &SignedCookieJar,
    required: RequiredPermission,
) -> Result<TenantUser, UiAuthError> {
    let Ok(slug) = TenantSlug::parse(tenant) else {
        return Err(UiAuthError::Unauthenticated);
    };
    let Some(cookie) = jar.get(SESSION_COOKIE_NAME) else {
        return Err(UiAuthError::Unauthenticated);
    };
    match get_tenant(&state.mongo, &slug).await {
        Ok(Some(document)) if document.status == TenantStatus::Active => {}
        Ok(_) => return Err(UiAuthError::Unauthenticated),
        Err(error) => return Err(internal(error)),
    }
    let db = state.mongo.tenant(&slug);
    let Some(principal) = tenant_principal(state, &slug, &db, cookie.value())
        .await
        .map_err(|_| UiAuthError::Internal)?
    else {
        return Err(UiAuthError::Unauthenticated);
    };
    let Some(user) = db
        .collection::<User>(USERS_COLLECTION)
        .find_one(doc! { "_id": &principal.user_id })
        .await
        .map_err(internal)?
    else {
        return Err(UiAuthError::Unauthenticated);
    };
    check_permission(&principal.roles, principal.elevated, required)
        .map_err(|_| UiAuthError::Forbidden)?;
    Ok(TenantUser {
        user_id: user.user_id,
        username: user.username,
        tenant: slug,
    })
}

/// Sessione di piattaforma valida → id dell'amministratore. Usata anche dal
/// middleware [`crate::platform_auth::authenticate_platform_admin`].
pub async fn authorize_platform(
    state: &AppState,
    jar: &SignedCookieJar,
) -> Result<PlatformAdminId, UiAuthError> {
    let Some(cookie) = jar.get(PLATFORM_SESSION_COOKIE_NAME) else {
        return Err(UiAuthError::Unauthenticated);
    };
    let session = validate_session(
        &state.mongo.control(),
        PLATFORM_SESSIONS_COLLECTION,
        cookie.value(),
    )
    .await
    .map_err(internal)?;
    match session {
        Some(session) => Ok(PlatformAdminId(session.subject_id)),
        None => Err(UiAuthError::Unauthenticated),
    }
}

fn internal(error: impl std::fmt::Display) -> UiAuthError {
    tracing::error!("errore interno: {error}");
    UiAuthError::Internal
}

/// Guardia delle pagine e delle server function della UI, montata con
/// `route_layer` da [`crate::ui::router`]: il percorso della rotta
/// (`MatchedPath`, per esempio `/{tenant}/`) si cerca in [`UI_PAGES`].
///
/// - `Public`: passa.
/// - `PlatformSession`: senza sessione 303 verso `/platform/login`.
/// - `Tenant(..)`: segmento `{tenant}` non valido → 404 (mai nel
///   `Location`); senza sessione per quel tenant 303 verso `/{t}/login`;
///   senza permesso 403 con la pagina "Accesso negato".
/// - Server function dichiarata in [`UI_SERVER_FNS`]: passa, il controllo è
///   nella funzione. Qualunque altro percorso: 403 e un errore nel log.
pub async fn ui_guard(
    State(state): State<AppState>,
    jar: SignedCookieJar,
    request: Request,
    next: Next,
) -> Response {
    let Some(path) = request
        .extensions()
        .get::<MatchedPath>()
        .map(|matched| matched.as_str().to_string())
    else {
        tracing::error!("guardia della UI senza percorso della rotta");
        return forbidden_response();
    };
    let Some(page) = UI_PAGES.iter().find(|page| page.path == path) else {
        if is_declared_server_fn(&path) {
            return next.run(request).await;
        }
        tracing::error!("percorso della UI senza permesso dichiarato: {path}");
        return forbidden_response();
    };

    let (mut parts, body) = request.into_parts();
    let tenant = match RawPathParams::from_request_parts(&mut parts, &state).await {
        Ok(params) => params
            .iter()
            .find(|(name, _)| *name == "tenant")
            .map(|(_, value)| TenantSlug::parse(value)),
        Err(_) => None,
    };
    let mut request = Request::from_parts(parts, body);
    let tenant = match tenant {
        None => None,
        Some(Ok(slug)) => Some(slug),
        Some(Err(_)) => return StatusCode::NOT_FOUND.into_response(),
    };

    match page.access {
        UiAccess::Public => next.run(request).await,
        UiAccess::PlatformSession => match authorize_platform(&state, &jar).await {
            Ok(admin) => {
                request.extensions_mut().insert(admin);
                next.run(request).await
            }
            Err(error) => rejection(error, "/platform/login"),
        },
        UiAccess::Tenant(required) => {
            let Some(slug) = tenant else {
                tracing::error!("pagina del tenant senza segmento {{tenant}}: {path}");
                return forbidden_response();
            };
            match authorize_tenant(&state, slug.as_str(), &jar, required).await {
                Ok(user) => {
                    request.extensions_mut().insert(user);
                    next.run(request).await
                }
                Err(error) => rejection(error, &format!("/{}/login", slug.as_str())),
            }
        }
    }
}

fn rejection(error: UiAuthError, login: &str) -> Response {
    match error {
        UiAuthError::Unauthenticated => Redirect::to(login).into_response(),
        UiAuthError::Forbidden => forbidden_response(),
        UiAuthError::Internal => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

/// 403 con la pagina temata "Accesso negato" ([`yggdrasil_ui::forbidden_document`]).
pub fn forbidden_response() -> Response {
    let html = Owner::new().with(|| yggdrasil_ui::forbidden_document().to_html());
    (
        StatusCode::FORBIDDEN,
        [(header::CONTENT_TYPE, "text/html; charset=utf-8")],
        html,
    )
        .into_response()
}
