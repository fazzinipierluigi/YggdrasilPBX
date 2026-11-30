//! Rotte CRUD delle rotte telefoniche (modulo RBAC `Routes`): rotte in
//! uscita (`/{tenant}/outbound-routes`) e in entrata
//! (`/{tenant}/inbound-routes`). Il file non si chiama `routes.rs` per non
//! confondersi con le route HTTP. Stessa struttura di `trunks.rs`: ogni
//! handler ha la sua `PermissionDeclaration` (`Elenco`/`Lettura`/
//! `Scrittura`) e ogni scrittura rigenera la configurazione e notifica il
//! reload. Vedi `docs/superpowers/specs/2026-10-17-phase1-calls-design.md`.
//!
//! Errori: valori non validi e riferimenti mancanti (trunk, interno, coda)
//! → 422 con il messaggio di dominio; nome, priorità o `(trunk, DID)` già
//! usati → 409; rotta inesistente → 404.
//!
//! Regole ordinate (spec `2026-11-09-phase2-routing-design.md`, decisioni
//! 2, 3 e 6): si vedono nell'elenco e nel dettaglio della rotta e si
//! modificano con `Scrittura` su `…/{name}/rules` (sostituzione) e
//! `…/{name}/rules/order` (riordino), in JSON `{"rules": [...]}` perché le
//! regole sono annidate. Un riordino con un elenco che non contiene
//! esattamente le regole salvate → 422; regole cambiate nel frattempo (un
//! altro riordino) → 409, da rileggere.

use crate::services::ServiceError;
use crate::services::routes::{
    self as service, InboundRouteChanges, NewInboundRoute, NewOutboundRoute, OutboundRouteChanges,
};
use crate::tenant::{AppState, TenantContext};
use axum::extract::{Extension, Form, Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use serde::Deserialize;
use yggdrasil_acl::{Authorized, Level, Module, PermissionDeclaration, RequiredPermission};
use yggdrasil_telephony::recording::RecordOption;
use yggdrasil_telephony::route::{
    Destination, DestinationKind, InboundRule, OutboundRule, TrunkGroup,
};

inventory::submit! {
    PermissionDeclaration { module: Module::Routes, level: Level::Elenco, operation: "outbound_routes.list", route: "GET /{tenant}/outbound-routes" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Routes, level: Level::Lettura, operation: "outbound_routes.read", route: "GET /{tenant}/outbound-routes/{name}" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Routes, level: Level::Scrittura, operation: "outbound_routes.create", route: "POST /{tenant}/outbound-routes" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Routes, level: Level::Scrittura, operation: "outbound_routes.update", route: "PUT /{tenant}/outbound-routes/{name}" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Routes, level: Level::Scrittura, operation: "outbound_routes.delete", route: "DELETE /{tenant}/outbound-routes/{name}" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Routes, level: Level::Scrittura, operation: "outbound_routes.record", route: "PUT /{tenant}/outbound-routes/{name}/record" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Routes, level: Level::Scrittura, operation: "inbound_routes.record", route: "PUT /{tenant}/inbound-routes/{name}/record" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Routes, level: Level::Elenco, operation: "inbound_routes.list", route: "GET /{tenant}/inbound-routes" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Routes, level: Level::Lettura, operation: "inbound_routes.read", route: "GET /{tenant}/inbound-routes/{name}" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Routes, level: Level::Scrittura, operation: "inbound_routes.create", route: "POST /{tenant}/inbound-routes" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Routes, level: Level::Scrittura, operation: "inbound_routes.update", route: "PUT /{tenant}/inbound-routes/{name}" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Routes, level: Level::Scrittura, operation: "inbound_routes.delete", route: "DELETE /{tenant}/inbound-routes/{name}" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Routes, level: Level::Scrittura, operation: "inbound_routes.rules.set", route: "PUT /{tenant}/inbound-routes/{name}/rules" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Routes, level: Level::Scrittura, operation: "inbound_routes.rules.reorder", route: "PUT /{tenant}/inbound-routes/{name}/rules/order" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Routes, level: Level::Scrittura, operation: "outbound_routes.rules.set", route: "PUT /{tenant}/outbound-routes/{name}/rules" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Routes, level: Level::Scrittura, operation: "outbound_routes.fallback.set", route: "PUT /{tenant}/outbound-routes/{name}/fallback" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Routes, level: Level::Scrittura, operation: "outbound_routes.rules.reorder", route: "PUT /{tenant}/outbound-routes/{name}/rules/order" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Routes, level: Level::Elenco, operation: "outbound_routes.refused_identity", route: "GET /{tenant}/outbound-routes-refused-identity" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Routes, level: Level::Scrittura, operation: "inbound_routes.external_class.set", route: "PUT /{tenant}/inbound-routes/{name}/external-class" }
}

// Gli handler sono adattatori sottili su `services::routes` (vedi la nota
// in `extensions.rs`).

/// Vedi la nota su `NamePath` in `trunks.rs`: un struct, non `Path<String>`,
/// perché la rotta cattura anche `{tenant}`.
#[derive(Debug, Deserialize)]
struct NamePath {
    name: String,
}

// --- Rotte in uscita ---

async fn list_outbound(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
) -> Result<Response, ServiceError> {
    let routes = service::list_outbound_routes(&state, &tenant_ctx).await?;
    Ok(Json(routes).into_response())
}

async fn get_outbound(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
    Path(NamePath { name }): Path<NamePath>,
) -> Result<Response, ServiceError> {
    let route = service::get_outbound_route(&state, &tenant_ctx, &name).await?;
    Ok(Json(route).into_response())
}

#[derive(Debug, Deserialize)]
struct OutboundForm {
    name: String,
    priority: u32,
    pattern: String,
    #[serde(default)]
    strip: u8,
    #[serde(default)]
    prepend: String,
    trunk: String,
    caller_id: Option<String>,
}

#[derive(Debug, Deserialize)]
struct UpdateOutboundForm {
    priority: u32,
    pattern: String,
    #[serde(default)]
    strip: u8,
    #[serde(default)]
    prepend: String,
    trunk: String,
    caller_id: Option<String>,
}

async fn create_outbound(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
    Form(form): Form<OutboundForm>,
) -> Result<Response, ServiceError> {
    let input = NewOutboundRoute {
        name: form.name,
        priority: form.priority,
        pattern: form.pattern,
        strip: form.strip,
        prepend: form.prepend,
        trunk: form.trunk,
        caller_id: form.caller_id,
    };
    let route = service::create_outbound_route(&state, &tenant_ctx, input).await?;
    Ok((StatusCode::CREATED, Json(route)).into_response())
}

async fn update_outbound(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
    Path(NamePath { name }): Path<NamePath>,
    Form(form): Form<UpdateOutboundForm>,
) -> Result<Response, ServiceError> {
    let changes = OutboundRouteChanges {
        priority: form.priority,
        pattern: form.pattern,
        strip: form.strip,
        prepend: form.prepend,
        trunk: form.trunk,
        caller_id: form.caller_id,
    };
    service::update_outbound_route(&state, &tenant_ctx, &name, changes).await?;
    Ok(StatusCode::OK.into_response())
}

async fn delete_outbound(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
    Path(NamePath { name }): Path<NamePath>,
) -> Result<Response, ServiceError> {
    service::delete_outbound_route(&state, &tenant_ctx, &name).await?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

// --- Rotte in entrata ---

async fn list_inbound(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
) -> Result<Response, ServiceError> {
    let routes = service::list_inbound_routes(&state, &tenant_ctx).await?;
    Ok(Json(routes).into_response())
}

async fn get_inbound(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
    Path(NamePath { name }): Path<NamePath>,
) -> Result<Response, ServiceError> {
    let route = service::get_inbound_route(&state, &tenant_ctx, &name).await?;
    Ok(Json(route).into_response())
}

/// La destinazione è appiattita nel form (`destination_kind`,
/// `destination_number`): un form urlencoded non ha oggetti annidati.
#[derive(Debug, Deserialize)]
struct InboundForm {
    name: String,
    trunk: String,
    did: String,
    destination_kind: DestinationKind,
    /// Vuoto per `hangup`.
    #[serde(default)]
    destination_number: String,
    /// Solo per una coda.
    destination_priority: Option<u8>,
    /// Obbligatoria con una destinazione `external`.
    external_class: Option<String>,
}

#[derive(Debug, Deserialize)]
struct UpdateInboundForm {
    trunk: String,
    did: String,
    destination_kind: DestinationKind,
    /// Vuoto per `hangup`.
    #[serde(default)]
    destination_number: String,
    /// Solo per una coda.
    destination_priority: Option<u8>,
}

async fn create_inbound(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
    Form(form): Form<InboundForm>,
) -> Result<Response, ServiceError> {
    let input = NewInboundRoute {
        name: form.name,
        trunk: form.trunk,
        did: form.did,
        destination: Destination {
            kind: form.destination_kind,
            number: form.destination_number,
            priority: form.destination_priority,
            greeting: None,
        },
        external_class: form.external_class,
    };
    let route = service::create_inbound_route(&state, &tenant_ctx, input).await?;
    Ok((StatusCode::CREATED, Json(route)).into_response())
}

async fn update_inbound(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
    Path(NamePath { name }): Path<NamePath>,
    Form(form): Form<UpdateInboundForm>,
) -> Result<Response, ServiceError> {
    let changes = InboundRouteChanges {
        trunk: form.trunk,
        did: form.did,
        destination: Destination {
            kind: form.destination_kind,
            number: form.destination_number,
            priority: form.destination_priority,
            greeting: None,
        },
    };
    service::update_inbound_route(&state, &tenant_ctx, &name, changes).await?;
    Ok(StatusCode::OK.into_response())
}

async fn delete_inbound(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
    Path(NamePath { name }): Path<NamePath>,
) -> Result<Response, ServiceError> {
    service::delete_inbound_route(&state, &tenant_ctx, &name).await?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

/// Opzione «Registra» della rotta (`PUT …/{name}/record`, in JSON):
/// `{"enabled": bool, "announce": bool, "announce_sound": "nome"|null}`; un
/// campo assente prende il valore predefinito (spento, con l'avviso).
async fn set_inbound_record(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
    Path(NamePath { name }): Path<NamePath>,
    Json(record): Json<RecordOption>,
) -> Result<Response, ServiceError> {
    service::set_inbound_record(&state, &tenant_ctx, &name, record).await?;
    Ok(StatusCode::OK.into_response())
}

async fn set_outbound_record(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
    Path(NamePath { name }): Path<NamePath>,
    Json(record): Json<RecordOption>,
) -> Result<Response, ServiceError> {
    service::set_outbound_record(&state, &tenant_ctx, &name, record).await?;
    Ok(StatusCode::OK.into_response())
}

#[derive(Debug, Deserialize)]
struct ExternalClassForm {
    external_class: Option<String>,
}

/// Classe per le uscite esterne della rotta; vuota o assente la toglie.
async fn set_inbound_external_class(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
    Path(NamePath { name }): Path<NamePath>,
    Form(form): Form<ExternalClassForm>,
) -> Result<Response, ServiceError> {
    service::set_inbound_external_class(&state, &tenant_ctx, &name, form.external_class).await?;
    Ok(StatusCode::OK.into_response())
}

/// Rotte in uscita da cui le chiamate rinviate fuori sono rifiutate per
/// mancanza di un'identità (Ruling 7).
async fn refused_identities(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
) -> Result<Response, ServiceError> {
    let refused = service::refused_identities(&state, &tenant_ctx).await?;
    Ok(Json(refused).into_response())
}

// --- Regole ---

/// Corpo JSON di sostituzione e riordino delle regole.
#[derive(Debug, Deserialize)]
struct RulesBody<Rule> {
    rules: Vec<Rule>,
}

async fn set_inbound_rules(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
    Path(NamePath { name }): Path<NamePath>,
    Json(body): Json<RulesBody<InboundRule>>,
) -> Result<Response, ServiceError> {
    service::set_inbound_rules(&state, &tenant_ctx, &name, &body.rules).await?;
    Ok(StatusCode::OK.into_response())
}

async fn reorder_inbound_rules(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
    Path(NamePath { name }): Path<NamePath>,
    Json(body): Json<RulesBody<InboundRule>>,
) -> Result<Response, ServiceError> {
    service::reorder_inbound_rules(&state, &tenant_ctx, &name, &body.rules).await?;
    Ok(StatusCode::OK.into_response())
}

async fn set_outbound_rules(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
    Path(NamePath { name }): Path<NamePath>,
    Json(body): Json<RulesBody<OutboundRule>>,
) -> Result<Response, ServiceError> {
    service::set_outbound_rules(&state, &tenant_ctx, &name, &body.rules).await?;
    Ok(StatusCode::OK.into_response())
}

async fn reorder_outbound_rules(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
    Path(NamePath { name }): Path<NamePath>,
    Json(body): Json<RulesBody<OutboundRule>>,
) -> Result<Response, ServiceError> {
    service::reorder_outbound_rules(&state, &tenant_ctx, &name, &body.rules).await?;
    Ok(StatusCode::OK.into_response())
}

/// Gruppo «altrimenti» intero in JSON: `{"trunks": [...], "strategy":
/// "ordered" | "cost"}`. Il `trunk` del form di modifica della rotta ne
/// sostituisce solo il primo.
async fn set_outbound_fallback(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
    Path(NamePath { name }): Path<NamePath>,
    Json(group): Json<TrunkGroup>,
) -> Result<Response, ServiceError> {
    service::set_outbound_fallback(&state, &tenant_ctx, &name, &group).await?;
    Ok(StatusCode::OK.into_response())
}

fn with_permission(router: Router<AppState>, level: Level) -> Router<AppState> {
    router.route_layer(axum::Extension(RequiredPermission {
        module: Module::Routes,
        level,
    }))
}

pub fn router(state: AppState) -> Router {
    let list = with_permission(
        Router::new()
            .route("/outbound-routes", get(list_outbound))
            .route("/outbound-routes-refused-identity", get(refused_identities))
            .route("/inbound-routes", get(list_inbound)),
        Level::Elenco,
    );
    let read = with_permission(
        Router::new()
            .route("/outbound-routes/{name}", get(get_outbound))
            .route("/inbound-routes/{name}", get(get_inbound)),
        Level::Lettura,
    );
    let write = with_permission(
        Router::new()
            .route("/outbound-routes", post(create_outbound))
            .route(
                "/outbound-routes/{name}",
                put(update_outbound).delete(delete_outbound),
            )
            .route("/inbound-routes", post(create_inbound))
            .route(
                "/inbound-routes/{name}",
                put(update_inbound).delete(delete_inbound),
            )
            .route("/outbound-routes/{name}/rules", put(set_outbound_rules))
            .route(
                "/outbound-routes/{name}/fallback",
                put(set_outbound_fallback),
            )
            .route(
                "/outbound-routes/{name}/rules/order",
                put(reorder_outbound_rules),
            )
            .route(
                "/inbound-routes/{name}/external-class",
                put(set_inbound_external_class),
            )
            .route("/inbound-routes/{name}/record", put(set_inbound_record))
            .route("/outbound-routes/{name}/record", put(set_outbound_record))
            .route("/inbound-routes/{name}/rules", put(set_inbound_rules))
            .route(
                "/inbound-routes/{name}/rules/order",
                put(reorder_inbound_rules),
            ),
        Level::Scrittura,
    );

    let routes = list.merge(read).merge(write);
    crate::mount_with_tenant_prefix(routes)
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            crate::auth::authenticate_tenant_user,
        ))
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            crate::resolve_tenant,
        ))
        .with_state(state)
}
