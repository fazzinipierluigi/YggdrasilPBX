//! Rotte in uscita e in entrata nella v1 (Fase 4, pezzo 7a, spec §10-§11). Le
//! rotte stanno in [`ROUTES`], montate da [`super::all_routes`]; ogni rotta
//! ha la guardia [`super::v1_permission`], la sua `PermissionDeclaration`
//! (con `declare!`, definita in `api_v1/mod.rs` prima dei moduli) e il suo
//! `#[utoipa::path]` in [`Doc`], unito da [`super::openapi`].
//!
//! Elenchi: `super::page::paginate`; uscita per `(priority, name)` con la
//! chiave `format!("{:010}\u{0}{}", priority, name)`, entrata per `name`
//! (riordinate nel handler: il dominio le dà per `(trunk, did)`), identità
//! rifiutate per `route`.
//!
//! Handler sottili sopra `services::routes`: ogni scrittura riuscita lascia
//! la sua voce d'audit (`services::config_audit`, soggetto il nome della
//! rotta). Nessun handler scrive nel log: DID, pattern e CallerID restano
//! fuori.

use super::V1Route;
use super::error::ErrorBody;
use super::extract::{V1Json, V1Query, V1Tenant};
use super::page::{ListQuery, ListResponse, paginate};
use super::users::double_option;
use crate::api_v1::ApiError;
use crate::services::ServiceError;
use crate::services::config_audit::{self, ConfigAction};
use crate::services::routes::{
    self as service, InboundRouteInfo, InboundRoutePatch, NewInboundRoute, NewOutboundRoute,
    OutboundRouteInfo, OutboundRoutePatch, RefusedIdentity,
};
use crate::tenant::AppState;
use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{delete, get, patch, post, put};
use serde::Deserialize;
use utoipa::{IntoParams, OpenApi, ToSchema};
use yggdrasil_acl::{Level, Module};
use yggdrasil_telephony::recording::RecordOption;
use yggdrasil_telephony::route::{
    Destination, DestinationKind, InboundRule, OutboundConditions, OutboundRule, TrunkGroup,
    TrunkStrategy,
};
use yggdrasil_telephony::validation::{validate_did, validate_name};

declare!(
    Routes,
    Elenco,
    "api_v1.outbound_routes.list",
    "GET /api/v1/outbound-routes"
);
declare!(
    Routes,
    Scrittura,
    "api_v1.outbound_routes.create",
    "POST /api/v1/outbound-routes"
);
declare!(
    Routes,
    Lettura,
    "api_v1.outbound_routes.read",
    "GET /api/v1/outbound-routes/{name}"
);
declare!(
    Routes,
    Scrittura,
    "api_v1.outbound_routes.update",
    "PATCH /api/v1/outbound-routes/{name}"
);
declare!(
    Routes,
    Scrittura,
    "api_v1.outbound_routes.delete",
    "DELETE /api/v1/outbound-routes/{name}"
);
declare!(
    Routes,
    Scrittura,
    "api_v1.outbound_routes.rules.set",
    "PUT /api/v1/outbound-routes/{name}/rules"
);
declare!(
    Routes,
    Scrittura,
    "api_v1.outbound_routes.rules.reorder",
    "PUT /api/v1/outbound-routes/{name}/rules/order"
);
declare!(
    Routes,
    Scrittura,
    "api_v1.outbound_routes.fallback.set",
    "PUT /api/v1/outbound-routes/{name}/fallback"
);
declare!(
    Routes,
    Scrittura,
    "api_v1.outbound_routes.record",
    "PUT /api/v1/outbound-routes/{name}/record"
);
declare!(
    Routes,
    Elenco,
    "api_v1.outbound_routes.refused_identity",
    "GET /api/v1/outbound-routes/refused-identity"
);
declare!(
    Routes,
    Elenco,
    "api_v1.inbound_routes.list",
    "GET /api/v1/inbound-routes"
);
declare!(
    Routes,
    Scrittura,
    "api_v1.inbound_routes.create",
    "POST /api/v1/inbound-routes"
);
declare!(
    Routes,
    Lettura,
    "api_v1.inbound_routes.read",
    "GET /api/v1/inbound-routes/{name}"
);
declare!(
    Routes,
    Scrittura,
    "api_v1.inbound_routes.update",
    "PATCH /api/v1/inbound-routes/{name}"
);
declare!(
    Routes,
    Scrittura,
    "api_v1.inbound_routes.delete",
    "DELETE /api/v1/inbound-routes/{name}"
);
declare!(
    Routes,
    Scrittura,
    "api_v1.inbound_routes.rules.set",
    "PUT /api/v1/inbound-routes/{name}/rules"
);
declare!(
    Routes,
    Scrittura,
    "api_v1.inbound_routes.rules.reorder",
    "PUT /api/v1/inbound-routes/{name}/rules/order"
);
declare!(
    Routes,
    Scrittura,
    "api_v1.inbound_routes.record",
    "PUT /api/v1/inbound-routes/{name}/record"
);

/// Rotte del modulo.
pub const ROUTES: &[V1Route] = &[
    V1Route {
        method: "GET",
        path: "/api/v1/outbound-routes",
        handler: || {
            get(list_outbound).route_layer(super::v1_permission(Module::Routes, Level::Elenco))
        },
    },
    V1Route {
        method: "POST",
        path: "/api/v1/outbound-routes",
        handler: || {
            post(create_outbound)
                .route_layer(super::v1_permission(Module::Routes, Level::Scrittura))
        },
    },
    V1Route {
        method: "GET",
        path: "/api/v1/outbound-routes/refused-identity",
        handler: || {
            get(refused_identity).route_layer(super::v1_permission(Module::Routes, Level::Elenco))
        },
    },
    V1Route {
        method: "GET",
        path: "/api/v1/outbound-routes/{name}",
        handler: || {
            get(get_outbound).route_layer(super::v1_permission(Module::Routes, Level::Lettura))
        },
    },
    V1Route {
        method: "PATCH",
        path: "/api/v1/outbound-routes/{name}",
        handler: || {
            patch(patch_outbound)
                .route_layer(super::v1_permission(Module::Routes, Level::Scrittura))
        },
    },
    V1Route {
        method: "DELETE",
        path: "/api/v1/outbound-routes/{name}",
        handler: || {
            delete(delete_outbound)
                .route_layer(super::v1_permission(Module::Routes, Level::Scrittura))
        },
    },
    V1Route {
        method: "PUT",
        path: "/api/v1/outbound-routes/{name}/rules",
        handler: || {
            put(set_outbound_rules)
                .route_layer(super::v1_permission(Module::Routes, Level::Scrittura))
        },
    },
    V1Route {
        method: "PUT",
        path: "/api/v1/outbound-routes/{name}/rules/order",
        handler: || {
            put(reorder_outbound_rules)
                .route_layer(super::v1_permission(Module::Routes, Level::Scrittura))
        },
    },
    V1Route {
        method: "PUT",
        path: "/api/v1/outbound-routes/{name}/fallback",
        handler: || {
            put(set_outbound_fallback)
                .route_layer(super::v1_permission(Module::Routes, Level::Scrittura))
        },
    },
    V1Route {
        method: "PUT",
        path: "/api/v1/outbound-routes/{name}/record",
        handler: || {
            put(set_outbound_record)
                .route_layer(super::v1_permission(Module::Routes, Level::Scrittura))
        },
    },
    V1Route {
        method: "GET",
        path: "/api/v1/inbound-routes",
        handler: || {
            get(list_inbound).route_layer(super::v1_permission(Module::Routes, Level::Elenco))
        },
    },
    V1Route {
        method: "POST",
        path: "/api/v1/inbound-routes",
        handler: || {
            post(create_inbound).route_layer(super::v1_permission(Module::Routes, Level::Scrittura))
        },
    },
    V1Route {
        method: "GET",
        path: "/api/v1/inbound-routes/{name}",
        handler: || {
            get(get_inbound).route_layer(super::v1_permission(Module::Routes, Level::Lettura))
        },
    },
    V1Route {
        method: "PATCH",
        path: "/api/v1/inbound-routes/{name}",
        handler: || {
            patch(patch_inbound).route_layer(super::v1_permission(Module::Routes, Level::Scrittura))
        },
    },
    V1Route {
        method: "DELETE",
        path: "/api/v1/inbound-routes/{name}",
        handler: || {
            delete(delete_inbound)
                .route_layer(super::v1_permission(Module::Routes, Level::Scrittura))
        },
    },
    V1Route {
        method: "PUT",
        path: "/api/v1/inbound-routes/{name}/rules",
        handler: || {
            put(set_inbound_rules)
                .route_layer(super::v1_permission(Module::Routes, Level::Scrittura))
        },
    },
    V1Route {
        method: "PUT",
        path: "/api/v1/inbound-routes/{name}/rules/order",
        handler: || {
            put(reorder_inbound_rules)
                .route_layer(super::v1_permission(Module::Routes, Level::Scrittura))
        },
    },
    V1Route {
        method: "PUT",
        path: "/api/v1/inbound-routes/{name}/record",
        handler: || {
            put(set_inbound_record)
                .route_layer(super::v1_permission(Module::Routes, Level::Scrittura))
        },
    },
];

/// Documento OpenAPI del modulo.
#[derive(OpenApi)]
#[openapi(
    paths(
        list_outbound,
        create_outbound,
        refused_identity,
        get_outbound,
        patch_outbound,
        delete_outbound,
        set_outbound_rules,
        reorder_outbound_rules,
        set_outbound_fallback,
        set_outbound_record,
        list_inbound,
        create_inbound,
        get_inbound,
        patch_inbound,
        delete_inbound,
        set_inbound_rules,
        reorder_inbound_rules,
        set_inbound_record,
    ),
    components(schemas(
        OutboundRouteInfo,
        InboundRouteInfo,
        RefusedIdentity,
        CreateOutboundBody,
        PatchOutboundBody,
        CreateInboundBody,
        PatchInboundBody,
        OutboundRulesBody,
        InboundRulesBody,
        FallbackBody,
        RecordBody,
        OutboundRule,
        OutboundConditions,
        InboundRule,
        TrunkGroup,
        TrunkStrategy,
        RecordOption,
        Destination,
        DestinationKind,
    ))
)]
pub struct Doc;

// --- Corpi e query ---

/// Nuova rotta in uscita.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct CreateOutboundBody {
    /// Identificatore della rotta: non cambia più.
    pub name: String,
    /// Ordine di valutazione (più bassa = prima), unica nel tenant.
    pub priority: u32,
    /// Pattern del numero composto (per esempio `_0X.`).
    pub pattern: String,
    /// Cifre tolte in testa, 0-20 (predefinito 0).
    #[serde(default)]
    pub strip: u8,
    /// Cifre aggiunte in testa (predefinito nessuna).
    #[serde(default)]
    pub prepend: String,
    /// Trunk del gruppo «altrimenti».
    pub trunk: String,
    /// CallerID della rotta; assente o vuoto: nessuno.
    pub caller_id: Option<String>,
}

/// Modifica parziale di una rotta in uscita: almeno un campo.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct PatchOutboundBody {
    pub priority: Option<u32>,
    pub pattern: Option<String>,
    pub strip: Option<u8>,
    pub prepend: Option<String>,
    /// Sostituisce solo il primo trunk del gruppo «altrimenti»: gli altri e
    /// la strategia restano (il gruppo intero con `PUT …/fallback`).
    pub trunk: Option<String>,
    /// `null` toglie il CallerID.
    #[serde(default, deserialize_with = "double_option")]
    #[schema(value_type = Option<String>)]
    pub caller_id: Option<Option<String>>,
}

impl PatchOutboundBody {
    fn is_empty(&self) -> bool {
        self.priority.is_none()
            && self.pattern.is_none()
            && self.strip.is_none()
            && self.prepend.is_none()
            && self.trunk.is_none()
            && self.caller_id.is_none()
    }
}

/// Nuova rotta in entrata.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct CreateInboundBody {
    /// Identificatore della rotta: non cambia più.
    pub name: String,
    pub trunk: String,
    /// Numero esatto oppure `any`.
    pub did: String,
    /// Destinazione «altrimenti».
    pub destination: Destination,
    /// Classe per le uscite esterne: obbligatoria con una destinazione
    /// `external`.
    pub external_class: Option<String>,
}

/// Modifica parziale di una rotta in entrata: almeno un campo.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct PatchInboundBody {
    pub trunk: Option<String>,
    pub did: Option<String>,
    /// Destinazione «altrimenti», intera.
    pub destination: Option<Destination>,
    /// `null` toglie la classe (non con una destinazione `external`).
    #[serde(default, deserialize_with = "double_option")]
    #[schema(value_type = Option<String>)]
    pub external_class: Option<Option<String>>,
}

impl PatchInboundBody {
    fn is_empty(&self) -> bool {
        self.trunk.is_none()
            && self.did.is_none()
            && self.destination.is_none()
            && self.external_class.is_none()
    }
}

/// Regole di una rotta in uscita, in ordine di valutazione.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct OutboundRulesBody {
    pub rules: Vec<OutboundRule>,
}

/// Regole di una rotta in entrata, in ordine di valutazione.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct InboundRulesBody {
    pub rules: Vec<InboundRule>,
}

/// Gruppo «altrimenti» intero: lo stesso JSON di [`TrunkGroup`], senza campi
/// sconosciuti (il tipo del dominio li tollera perché si legge anche da
/// MongoDB).
#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct FallbackBody {
    /// Trunk in ordine, da 1 a 20, senza ripetizioni.
    pub trunks: Vec<String>,
    /// `ordered` o `cost`.
    pub strategy: TrunkStrategy,
}

impl From<FallbackBody> for TrunkGroup {
    fn from(body: FallbackBody) -> Self {
        Self {
            trunks: body.trunks,
            strategy: body.strategy,
        }
    }
}

/// Opzione «Registra»: lo stesso JSON di [`RecordOption`] (un campo assente
/// prende il valore predefinito: spento, con l'avviso), senza campi
/// sconosciuti.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(default, deny_unknown_fields)]
pub struct RecordBody {
    pub enabled: bool,
    pub announce: bool,
    /// Audio dell'avviso; assente o vuoto: quello del tenant, o il bip.
    pub announce_sound: Option<String>,
}

impl Default for RecordBody {
    fn default() -> Self {
        let record = RecordOption::default();
        Self {
            enabled: record.enabled,
            announce: record.announce,
            announce_sound: record.announce_sound,
        }
    }
}

impl From<RecordBody> for RecordOption {
    fn from(body: RecordBody) -> Self {
        Self {
            enabled: body.enabled,
            announce: body.announce,
            announce_sound: body.announce_sound,
        }
    }
}

/// Query dell'elenco delle rotte in uscita.
#[derive(Debug, Clone, Default, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct OutboundListQuery {
    /// Voci per pagina: da 1 a 200, predefinito 50.
    pub limit: Option<u32>,
    /// Cursore della pagina precedente (`next_cursor`).
    pub cursor: Option<String>,
    /// Solo le rotte che usano questo trunk, nel gruppo «altrimenti» o in
    /// una regola.
    pub trunk: Option<String>,
}

/// Query dell'elenco delle rotte in entrata.
#[derive(Debug, Clone, Default, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct InboundListQuery {
    /// Voci per pagina: da 1 a 200, predefinito 50.
    pub limit: Option<u32>,
    /// Cursore della pagina precedente (`next_cursor`).
    pub cursor: Option<String>,
    /// Solo le rotte di questo trunk.
    pub trunk: Option<String>,
    /// Solo le rotte con questo DID (numero esatto oppure `any`).
    pub did: Option<String>,
}

/// Filtro `trunk`: un nome di trunk valido, altrimenti 422 sul campo.
fn trunk_filter(trunk: Option<String>) -> Result<Option<String>, ApiError> {
    if let Some(trunk) = &trunk {
        validate_name(trunk).map_err(|_| {
            ApiError::invalid_field("trunk", "Il filtro «trunk» non è un nome di trunk valido.")
        })?;
    }
    Ok(trunk)
}

fn empty_patch() -> ApiError {
    ApiError::invalid_field("body", "Indica almeno un campo da cambiare.")
}

/// Errore di una rotta in entrata: il servizio attribuisce la destinazione
/// al campo del form del pannello (`destination_number`), nella v1 il campo
/// è `destination`.
fn inbound_error(error: ServiceError) -> ApiError {
    match error {
        ServiceError::Invalid {
            field: "destination_number",
            message,
        } => ServiceError::Invalid {
            field: "destination",
            message,
        },
        ServiceError::ReferenceMissing {
            field: "destination_number",
            message,
        } => ServiceError::ReferenceMissing {
            field: "destination",
            message,
        },
        error => error,
    }
    .into()
}

// --- Rotte in uscita ---

/// Rotte in uscita per `(priority, name)`, a cursore.
#[utoipa::path(
    get, path = "/api/v1/outbound-routes", tag = "routes",
    params(OutboundListQuery),
    responses(
        (status = 200, body = ListResponse<OutboundRouteInfo>),
        (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 422, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn list_outbound(
    State(state): State<AppState>,
    session: V1Tenant,
    V1Query(query): V1Query<OutboundListQuery>,
) -> Result<Json<ListResponse<OutboundRouteInfo>>, ApiError> {
    let trunk = trunk_filter(query.trunk)?;
    let mut routes = service::list_outbound_routes(&state, &session.ctx).await?;
    if let Some(trunk) = trunk {
        routes.retain(|route| {
            route.fallback.trunks.contains(&trunk)
                || route
                    .rules
                    .iter()
                    .any(|rule| rule.group.trunks.contains(&trunk))
        });
    }
    routes.sort_by(|a, b| (a.priority, &a.name).cmp(&(b.priority, &b.name)));
    let page = paginate(
        routes,
        |route| format!("{:010}\u{0}{}", route.priority, route.name),
        ListQuery {
            limit: query.limit,
            cursor: query.cursor,
        },
    )?;
    Ok(Json(page))
}

/// Crea una rotta in uscita con un solo trunk nel gruppo «altrimenti».
#[utoipa::path(
    post, path = "/api/v1/outbound-routes", tag = "routes",
    request_body = CreateOutboundBody,
    responses(
        (status = 201, body = OutboundRouteInfo),
        (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 409, body = ErrorBody),
        (status = 422, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn create_outbound(
    State(state): State<AppState>,
    session: V1Tenant,
    V1Json(body): V1Json<CreateOutboundBody>,
) -> Result<(StatusCode, Json<OutboundRouteInfo>), ApiError> {
    let input = NewOutboundRoute {
        name: body.name,
        priority: body.priority,
        pattern: body.pattern,
        strip: body.strip,
        prepend: body.prepend,
        trunk: body.trunk,
        caller_id: body.caller_id,
    };
    let route = service::create_outbound_route(&state, &session.ctx, input).await?;
    audit(&session, ConfigAction::OutboundRouteCreate, &route.name).await;
    Ok((StatusCode::CREATED, Json(route)))
}

/// Rotte in uscita da cui le chiamate rinviate fuori (da IVR, ring group,
/// rotte in entrata) sono rifiutate per mancanza di un'identità, per
/// `route`.
#[utoipa::path(
    get, path = "/api/v1/outbound-routes/refused-identity", tag = "routes",
    params(ListQuery),
    responses(
        (status = 200, body = ListResponse<RefusedIdentity>),
        (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn refused_identity(
    State(state): State<AppState>,
    session: V1Tenant,
    V1Query(query): V1Query<ListQuery>,
) -> Result<Json<ListResponse<RefusedIdentity>>, ApiError> {
    let mut refused = service::refused_identities(&state, &session.ctx).await?;
    refused.sort_by(|a, b| a.route.cmp(&b.route));
    Ok(Json(paginate(refused, |item| item.route.clone(), query)?))
}

/// Dettaglio di una rotta in uscita.
#[utoipa::path(
    get, path = "/api/v1/outbound-routes/{name}", tag = "routes",
    params(("name" = String, Path, description = "Nome della rotta")),
    responses(
        (status = 200, body = OutboundRouteInfo),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn get_outbound(
    State(state): State<AppState>,
    session: V1Tenant,
    Path(name): Path<String>,
) -> Result<Json<OutboundRouteInfo>, ApiError> {
    Ok(Json(
        service::get_outbound_route(&state, &session.ctx, &name).await?,
    ))
}

/// Modifica parziale: un campo assente resta, `null` toglie il CallerID.
#[utoipa::path(
    patch, path = "/api/v1/outbound-routes/{name}", tag = "routes",
    params(("name" = String, Path, description = "Nome della rotta")),
    request_body = PatchOutboundBody,
    responses(
        (status = 200, body = OutboundRouteInfo),
        (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody),
        (status = 422, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn patch_outbound(
    State(state): State<AppState>,
    session: V1Tenant,
    Path(name): Path<String>,
    V1Json(body): V1Json<PatchOutboundBody>,
) -> Result<Json<OutboundRouteInfo>, ApiError> {
    if body.is_empty() {
        return Err(empty_patch());
    }
    let patch = OutboundRoutePatch {
        priority: body.priority,
        pattern: body.pattern,
        strip: body.strip,
        prepend: body.prepend,
        trunk: body.trunk,
        caller_id: body.caller_id,
    };
    let route = service::patch_outbound(&state, &session.ctx, &name, patch).await?;
    audit(&session, ConfigAction::OutboundRouteUpdate, &name).await;
    Ok(Json(route))
}

/// Cancella una rotta in uscita.
#[utoipa::path(
    delete, path = "/api/v1/outbound-routes/{name}", tag = "routes",
    params(("name" = String, Path, description = "Nome della rotta")),
    responses(
        (status = 204, description = "Cancellata"),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn delete_outbound(
    State(state): State<AppState>,
    session: V1Tenant,
    Path(name): Path<String>,
) -> Result<StatusCode, ApiError> {
    service::delete_outbound_route(&state, &session.ctx, &name).await?;
    audit(&session, ConfigAction::OutboundRouteDelete, &name).await;
    Ok(StatusCode::NO_CONTENT)
}

/// Sostituisce le regole (il gruppo «altrimenti» non cambia).
#[utoipa::path(
    put, path = "/api/v1/outbound-routes/{name}/rules", tag = "routes",
    params(("name" = String, Path, description = "Nome della rotta")),
    request_body = OutboundRulesBody,
    responses(
        (status = 200, body = OutboundRouteInfo),
        (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 422, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn set_outbound_rules(
    State(state): State<AppState>,
    session: V1Tenant,
    Path(name): Path<String>,
    V1Json(body): V1Json<OutboundRulesBody>,
) -> Result<Json<OutboundRouteInfo>, ApiError> {
    service::set_outbound_rules(&state, &session.ctx, &name, &body.rules).await?;
    audit(&session, ConfigAction::OutboundRouteRules, &name).await;
    outbound_reply(&state, &session, &name).await
}

/// Riordina le regole: l'elenco ha esattamente le regole salvate (422
/// altrimenti); regole cambiate nel frattempo 409 `conflict`.
#[utoipa::path(
    put, path = "/api/v1/outbound-routes/{name}/rules/order", tag = "routes",
    params(("name" = String, Path, description = "Nome della rotta")),
    request_body = OutboundRulesBody,
    responses(
        (status = 200, body = OutboundRouteInfo),
        (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody),
        (status = 422, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn reorder_outbound_rules(
    State(state): State<AppState>,
    session: V1Tenant,
    Path(name): Path<String>,
    V1Json(body): V1Json<OutboundRulesBody>,
) -> Result<Json<OutboundRouteInfo>, ApiError> {
    service::reorder_outbound_rules(&state, &session.ctx, &name, &body.rules).await?;
    audit(&session, ConfigAction::OutboundRouteRulesOrder, &name).await;
    outbound_reply(&state, &session, &name).await
}

/// Sostituisce il gruppo «altrimenti» intero (trunk e strategia).
#[utoipa::path(
    put, path = "/api/v1/outbound-routes/{name}/fallback", tag = "routes",
    params(("name" = String, Path, description = "Nome della rotta")),
    request_body = FallbackBody,
    responses(
        (status = 200, body = OutboundRouteInfo),
        (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 422, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn set_outbound_fallback(
    State(state): State<AppState>,
    session: V1Tenant,
    Path(name): Path<String>,
    V1Json(body): V1Json<FallbackBody>,
) -> Result<Json<OutboundRouteInfo>, ApiError> {
    service::set_outbound_fallback(&state, &session.ctx, &name, &body.into()).await?;
    audit(&session, ConfigAction::OutboundRouteFallback, &name).await;
    outbound_reply(&state, &session, &name).await
}

/// Opzione «Registra» della rotta; un campo assente prende il valore
/// predefinito (spento, con l'avviso).
#[utoipa::path(
    put, path = "/api/v1/outbound-routes/{name}/record", tag = "routes",
    params(("name" = String, Path, description = "Nome della rotta")),
    request_body = RecordBody,
    responses(
        (status = 200, body = OutboundRouteInfo),
        (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 422, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn set_outbound_record(
    State(state): State<AppState>,
    session: V1Tenant,
    Path(name): Path<String>,
    V1Json(record): V1Json<RecordBody>,
) -> Result<Json<OutboundRouteInfo>, ApiError> {
    service::set_outbound_record(&state, &session.ctx, &name, record.into()).await?;
    audit(&session, ConfigAction::OutboundRouteRecord, &name).await;
    outbound_reply(&state, &session, &name).await
}

/// La rotta riletta dopo la scrittura di una sotto-risorsa.
async fn outbound_reply(
    state: &AppState,
    session: &V1Tenant,
    name: &str,
) -> Result<Json<OutboundRouteInfo>, ApiError> {
    Ok(Json(
        service::get_outbound_route(state, &session.ctx, name).await?,
    ))
}

// --- Rotte in entrata ---

/// Rotte in entrata per `name`, a cursore.
#[utoipa::path(
    get, path = "/api/v1/inbound-routes", tag = "routes",
    params(InboundListQuery),
    responses(
        (status = 200, body = ListResponse<InboundRouteInfo>),
        (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 422, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn list_inbound(
    State(state): State<AppState>,
    session: V1Tenant,
    V1Query(query): V1Query<InboundListQuery>,
) -> Result<Json<ListResponse<InboundRouteInfo>>, ApiError> {
    let trunk = trunk_filter(query.trunk)?;
    if let Some(did) = &query.did {
        validate_did(did)
            .map_err(|_| ApiError::invalid_field("did", "Il filtro «did» non è un DID valido."))?;
    }
    let mut routes = service::list_inbound_routes(&state, &session.ctx).await?;
    routes.retain(|route| {
        trunk.as_ref().is_none_or(|trunk| &route.trunk == trunk)
            && query.did.as_ref().is_none_or(|did| &route.did == did)
    });
    // Il dominio le dà per `(trunk, did)`: la v1 le ordina per nome (P6).
    routes.sort_by(|a, b| a.name.cmp(&b.name));
    let page = paginate(
        routes,
        |route| route.name.clone(),
        ListQuery {
            limit: query.limit,
            cursor: query.cursor,
        },
    )?;
    Ok(Json(page))
}

/// Crea una rotta in entrata.
#[utoipa::path(
    post, path = "/api/v1/inbound-routes", tag = "routes",
    request_body = CreateInboundBody,
    responses(
        (status = 201, body = InboundRouteInfo),
        (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 409, body = ErrorBody),
        (status = 422, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn create_inbound(
    State(state): State<AppState>,
    session: V1Tenant,
    V1Json(body): V1Json<CreateInboundBody>,
) -> Result<(StatusCode, Json<InboundRouteInfo>), ApiError> {
    // La classe prima della scrittura: il servizio del pannello attribuisce
    // una classe mancante alla destinazione.
    service::check_external_class(
        &session.ctx,
        body.external_class
            .as_deref()
            .filter(|class| !class.is_empty()),
    )
    .await?;
    let input = NewInboundRoute {
        name: body.name,
        trunk: body.trunk,
        did: body.did,
        destination: body.destination,
        external_class: body.external_class,
    };
    let route = service::create_inbound_route(&state, &session.ctx, input)
        .await
        .map_err(inbound_error)?;
    audit(&session, ConfigAction::InboundRouteCreate, &route.name).await;
    Ok((StatusCode::CREATED, Json(route)))
}

/// Dettaglio di una rotta in entrata.
#[utoipa::path(
    get, path = "/api/v1/inbound-routes/{name}", tag = "routes",
    params(("name" = String, Path, description = "Nome della rotta")),
    responses(
        (status = 200, body = InboundRouteInfo),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn get_inbound(
    State(state): State<AppState>,
    session: V1Tenant,
    Path(name): Path<String>,
) -> Result<Json<InboundRouteInfo>, ApiError> {
    Ok(Json(
        service::get_inbound_route(&state, &session.ctx, &name).await?,
    ))
}

/// Modifica parziale, classe per le uscite esterne compresa: tutto è
/// controllato prima dell'unica scrittura; `null` toglie la classe.
#[utoipa::path(
    patch, path = "/api/v1/inbound-routes/{name}", tag = "routes",
    params(("name" = String, Path, description = "Nome della rotta")),
    request_body = PatchInboundBody,
    responses(
        (status = 200, body = InboundRouteInfo),
        (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody),
        (status = 422, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn patch_inbound(
    State(state): State<AppState>,
    session: V1Tenant,
    Path(name): Path<String>,
    V1Json(body): V1Json<PatchInboundBody>,
) -> Result<Json<InboundRouteInfo>, ApiError> {
    if body.is_empty() {
        return Err(empty_patch());
    }
    let patch = InboundRoutePatch {
        trunk: body.trunk,
        did: body.did,
        destination: body.destination,
        external_class: body.external_class,
    };
    let route = service::patch_inbound(&state, &session.ctx, &name, patch)
        .await
        .map_err(inbound_error)?;
    audit(&session, ConfigAction::InboundRouteUpdate, &name).await;
    Ok(Json(route))
}

/// Cancella una rotta in entrata.
#[utoipa::path(
    delete, path = "/api/v1/inbound-routes/{name}", tag = "routes",
    params(("name" = String, Path, description = "Nome della rotta")),
    responses(
        (status = 204, description = "Cancellata"),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn delete_inbound(
    State(state): State<AppState>,
    session: V1Tenant,
    Path(name): Path<String>,
) -> Result<StatusCode, ApiError> {
    service::delete_inbound_route(&state, &session.ctx, &name).await?;
    audit(&session, ConfigAction::InboundRouteDelete, &name).await;
    Ok(StatusCode::NO_CONTENT)
}

/// Sostituisce le regole (la destinazione «altrimenti» non cambia).
#[utoipa::path(
    put, path = "/api/v1/inbound-routes/{name}/rules", tag = "routes",
    params(("name" = String, Path, description = "Nome della rotta")),
    request_body = InboundRulesBody,
    responses(
        (status = 200, body = InboundRouteInfo),
        (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 422, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn set_inbound_rules(
    State(state): State<AppState>,
    session: V1Tenant,
    Path(name): Path<String>,
    V1Json(body): V1Json<InboundRulesBody>,
) -> Result<Json<InboundRouteInfo>, ApiError> {
    service::set_inbound_rules(&state, &session.ctx, &name, &body.rules).await?;
    audit(&session, ConfigAction::InboundRouteRules, &name).await;
    inbound_reply(&state, &session, &name).await
}

/// Riordina le regole: l'elenco ha esattamente le regole salvate (422
/// altrimenti); regole cambiate nel frattempo 409 `conflict`.
#[utoipa::path(
    put, path = "/api/v1/inbound-routes/{name}/rules/order", tag = "routes",
    params(("name" = String, Path, description = "Nome della rotta")),
    request_body = InboundRulesBody,
    responses(
        (status = 200, body = InboundRouteInfo),
        (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody),
        (status = 422, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn reorder_inbound_rules(
    State(state): State<AppState>,
    session: V1Tenant,
    Path(name): Path<String>,
    V1Json(body): V1Json<InboundRulesBody>,
) -> Result<Json<InboundRouteInfo>, ApiError> {
    service::reorder_inbound_rules(&state, &session.ctx, &name, &body.rules).await?;
    audit(&session, ConfigAction::InboundRouteRulesOrder, &name).await;
    inbound_reply(&state, &session, &name).await
}

/// Opzione «Registra» della rotta; un campo assente prende il valore
/// predefinito (spento, con l'avviso).
#[utoipa::path(
    put, path = "/api/v1/inbound-routes/{name}/record", tag = "routes",
    params(("name" = String, Path, description = "Nome della rotta")),
    request_body = RecordBody,
    responses(
        (status = 200, body = InboundRouteInfo),
        (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 422, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn set_inbound_record(
    State(state): State<AppState>,
    session: V1Tenant,
    Path(name): Path<String>,
    V1Json(record): V1Json<RecordBody>,
) -> Result<Json<InboundRouteInfo>, ApiError> {
    service::set_inbound_record(&state, &session.ctx, &name, record.into()).await?;
    audit(&session, ConfigAction::InboundRouteRecord, &name).await;
    inbound_reply(&state, &session, &name).await
}

/// La rotta riletta dopo la scrittura di una sotto-risorsa.
async fn inbound_reply(
    state: &AppState,
    session: &V1Tenant,
    name: &str,
) -> Result<Json<InboundRouteInfo>, ApiError> {
    Ok(Json(
        service::get_inbound_route(state, &session.ctx, name).await?,
    ))
}

/// Voce d'audit di una scrittura riuscita, soggetto il nome della rotta.
async fn audit(session: &V1Tenant, action: ConfigAction, name: &str) {
    config_audit::record(&session.ctx, &session.caller.audit_name(), action, name).await;
}
