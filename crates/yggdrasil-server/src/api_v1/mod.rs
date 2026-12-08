//! API REST v1 (spec Fase 4 §10.1): errore unico, paginazione a cursore,
//! estrattori della sessione, guardia di rotta e OpenAPI 3.1.
//!
//! Le rotte stanno in [`V1_ROUTES`], una lista sola da cui nascono il router
//! e i controlli d'inventario (ogni rotta è nell'OpenAPI e dichiara il
//! permesso): aggiungere una rotta v1 vuol dire aggiungere una riga qui, il
//! suo `#[utoipa::path]` in [`ApiDoc`] e la sua `PermissionDeclaration` (o
//! `SelfRoute`).

mod error;
mod extract;
mod page;

pub use error::{ApiError, ErrorBody, ErrorDetail};
pub use extract::{TENANT_HEADER, V1Platform, V1Query, V1Tenant, v1_permission};
pub use page::{Cursor, DEFAULT_LIMIT, ListQuery, ListResponse, MAX_LIMIT};

use crate::tenant::AppState;
use axum::routing::{MethodRouter, get};
use axum::{Extension, Json, Router};
use utoipa::OpenApi;
use utoipa::openapi::security::{ApiKey, ApiKeyValue, SecurityScheme};

/// Una rotta della v1: metodo, percorso completo e costruttore del suo
/// `MethodRouter` (con la guardia di rotta già applicata).
pub struct V1Route {
    pub method: &'static str,
    pub path: &'static str,
    pub handler: fn() -> MethodRouter<AppState>,
}

/// Tutte le rotte della v1.
pub const V1_ROUTES: &[V1Route] = &[V1Route {
    method: "GET",
    path: "/api/v1/openapi.json",
    handler: || get(openapi_json),
}];

inventory::submit! {
    yggdrasil_acl::PublicRoute {
        route: "GET /api/v1/openapi.json",
        reason: "descrizione OpenAPI dell'API v1, senza sessione né tenant",
    }
}

/// Documento OpenAPI dell'API v1.
#[derive(OpenApi)]
#[openapi(
    info(
        title = "Yggdrasil PBX API v1",
        description = "API REST del tenant e della piattaforma. Sessione: cookie `ygg_session`."
    ),
    components(schemas(ErrorBody, ErrorDetail))
)]
struct ApiDoc;

/// OpenAPI 3.1 dell'API v1, con la versione del pacchetto.
pub fn openapi() -> utoipa::openapi::OpenApi {
    let mut document = ApiDoc::openapi();
    document.info.version = env!("CARGO_PKG_VERSION").to_string();
    if let Some(components) = document.components.as_mut() {
        components.add_security_scheme(
            "session",
            SecurityScheme::ApiKey(ApiKey::Cookie(ApiKeyValue::new(
                crate::auth::SESSION_COOKIE_NAME,
            ))),
        );
    }
    document
}

async fn openapi_json() -> Json<utoipa::openapi::OpenApi> {
    Json(openapi())
}

fn mount(router: Router<AppState>, routes: &[V1Route]) -> Router<AppState> {
    routes.iter().fold(router, |router, route| {
        router.route(route.path, (route.handler)())
    })
}

/// Router `/api/v1`, con lo stato già applicato. Montato da
/// [`crate::app_router`] prima del router del pannello.
pub fn router(state: AppState) -> Router {
    mount(Router::new(), V1_ROUTES)
        // La guardia di rotta legge lo stato dalla richiesta.
        .layer(Extension(state.clone()))
        .with_state(state)
}

/// Solo per i test: il router v1 con in più `GET|POST /api/v1/_probe`
/// (`Users: Elenco`), che prova guardia, errore unico, cursore e limite.
/// Non è mai montato dal router di produzione.
#[doc(hidden)]
pub fn probe_router(state: AppState) -> Router {
    use axum::routing::post;
    use yggdrasil_acl::{Level, Module};

    async fn probe_get(
        session: V1Tenant,
        V1Query(query): V1Query<ListQuery>,
    ) -> Result<Json<serde_json::Value>, ApiError> {
        let page = query.to_page_request()?;
        Ok(Json(serde_json::json!({
            "tenant": session.ctx.slug.as_str(),
            "limit": page.limit,
            "after": page.after,
        })))
    }
    async fn probe_post(_session: V1Tenant) -> Json<serde_json::Value> {
        Json(serde_json::json!({}))
    }

    let probe = Router::new()
        .route(
            "/api/v1/_probe",
            get(probe_get)
                .merge(post(probe_post))
                .route_layer(v1_permission(Module::Users, Level::Elenco)),
        )
        .layer(Extension(state.clone()))
        .with_state(state.clone());
    router(state).merge(probe)
}
