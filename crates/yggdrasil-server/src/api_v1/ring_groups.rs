//! Ring group (`RingGroups`) nella v1 (Fase 4, pezzo 7b, spec §9). Le rotte stanno in
//! [`ROUTES`], montate da [`super::all_routes`]; ogni rotta ha la guardia
//! [`super::v1_permission`], la sua `PermissionDeclaration` (con `declare!`) e il suo
//! `#[utoipa::path]` in [`Doc`], unito da [`super::openapi`].
//!
//! Elenchi: `super::page::paginate` per `name`, filtri `q` e `member`. Il `PATCH`
//! sostituisce il `PUT` di oggi: solo i campi presenti, il gruppo intero validato dal
//! dominio prima di scrivere (`services::ring_groups::patch`).

use super::error::ErrorBody;
use super::extract::{V1Json, V1Query, V1Tenant};
use super::page::{ListQuery, ListResponse, paginate};
use super::users::double_option;
use super::{ApiError, V1Route, v1_permission};
use crate::services::ServiceError;
use crate::services::config_audit::{self, ConfigAction};
use crate::services::ring_groups::{
    self as service, RingGroupInfo, RingGroupInput, RingGroupPatch,
};
use crate::tenant::AppState;
use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{delete, get, patch, post};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, OpenApi, ToSchema};
use yggdrasil_acl::{Level, Module};
use yggdrasil_telephony::ring_group::{RingMember, RingStrategy};
use yggdrasil_telephony::route::Destination;

/// Rotte del modulo.
pub const ROUTES: &[V1Route] = &[
    V1Route {
        method: "GET",
        path: "/api/v1/ring-groups",
        handler: || get(list).route_layer(v1_permission(Module::RingGroups, Level::Elenco)),
    },
    V1Route {
        method: "POST",
        path: "/api/v1/ring-groups",
        handler: || post(create).route_layer(v1_permission(Module::RingGroups, Level::Scrittura)),
    },
    V1Route {
        method: "GET",
        path: "/api/v1/ring-groups/{name}",
        handler: || get(get_one).route_layer(v1_permission(Module::RingGroups, Level::Elenco)),
    },
    V1Route {
        method: "PATCH",
        path: "/api/v1/ring-groups/{name}",
        handler: || {
            patch(patch_one).route_layer(v1_permission(Module::RingGroups, Level::Scrittura))
        },
    },
    V1Route {
        method: "DELETE",
        path: "/api/v1/ring-groups/{name}",
        handler: || {
            delete(delete_one).route_layer(v1_permission(Module::RingGroups, Level::Scrittura))
        },
    },
];

declare!(
    RingGroups,
    Elenco,
    "api_v1.ring_groups.list",
    "GET /api/v1/ring-groups"
);
declare!(
    RingGroups,
    Scrittura,
    "api_v1.ring_groups.create",
    "POST /api/v1/ring-groups"
);
declare!(
    RingGroups,
    Elenco,
    "api_v1.ring_groups.read",
    "GET /api/v1/ring-groups/{name}"
);
declare!(
    RingGroups,
    Scrittura,
    "api_v1.ring_groups.update",
    "PATCH /api/v1/ring-groups/{name}"
);
declare!(
    RingGroups,
    Scrittura,
    "api_v1.ring_groups.delete",
    "DELETE /api/v1/ring-groups/{name}"
);

/// Documento OpenAPI del modulo.
#[derive(OpenApi)]
#[openapi(
    paths(list, create, get_one, patch_one, delete_one),
    components(schemas(RingGroupView, NewRingGroupBody, RingGroupPatchBody))
)]
pub struct Doc;

// --- Risorsa, corpi e query ---

/// Ring group del tenant.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct RingGroupView {
    pub name: String,
    /// Numero interno facoltativo.
    pub number: Option<String>,
    pub strategy: RingStrategy,
    /// Interni o numeri esterni, nell'ordine.
    pub members: Vec<RingMember>,
    /// Secondi di squillo prima di `no_answer`.
    pub ring_s: u8,
    /// Destinazione se nessuno risponde.
    pub no_answer: Destination,
    /// Prefisso del nome del chiamante.
    pub cid_prefix: Option<String>,
    /// Conferma con un tasto per i membri esterni.
    pub confirm_external: bool,
    /// Classe per le uscite esterne.
    pub external_class: Option<String>,
}

impl From<RingGroupInfo> for RingGroupView {
    fn from(info: RingGroupInfo) -> Self {
        Self {
            name: info.name,
            number: info.number,
            strategy: info.strategy,
            members: info.members,
            ring_s: info.ring_s,
            no_answer: info.no_answer,
            cid_prefix: info.cid_prefix,
            confirm_external: info.confirm_external,
            external_class: info.external_class,
        }
    }
}

/// Nuovo ring group: obbligatori `name`, `members` e `no_answer`; gli altri
/// con i predefiniti del dominio.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct NewRingGroupBody {
    pub name: String,
    pub number: Option<String>,
    #[serde(default)]
    pub strategy: RingStrategy,
    pub members: Vec<RingMember>,
    pub ring_s: Option<u8>,
    pub no_answer: Destination,
    pub cid_prefix: Option<String>,
    #[serde(default)]
    pub confirm_external: bool,
    pub external_class: Option<String>,
}

/// Corpo del `PATCH`: almeno un campo; assente resta; `null` toglie
/// `number`, `cid_prefix` ed `external_class`; `members` sostituisce
/// l'elenco intero.
#[derive(Debug, Default, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct RingGroupPatchBody {
    #[serde(default, deserialize_with = "double_option")]
    #[schema(value_type = Option<String>)]
    pub number: Option<Option<String>>,
    pub strategy: Option<RingStrategy>,
    pub members: Option<Vec<RingMember>>,
    pub ring_s: Option<u8>,
    pub no_answer: Option<Destination>,
    #[serde(default, deserialize_with = "double_option")]
    #[schema(value_type = Option<String>)]
    pub cid_prefix: Option<Option<String>>,
    pub confirm_external: Option<bool>,
    #[serde(default, deserialize_with = "double_option")]
    #[schema(value_type = Option<String>)]
    pub external_class: Option<Option<String>>,
}

/// Query dell'elenco dei ring group.
#[derive(Debug, Clone, Default, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct RingGroupListQuery {
    /// Voci per pagina: da 1 a 200, predefinito 50.
    pub limit: Option<u32>,
    /// Cursore della pagina precedente (`next_cursor`).
    pub cursor: Option<String>,
    /// Sottostringa del nome o del numero, senza distinguere maiuscole.
    pub q: Option<String>,
    /// Solo i gruppi con questo interno fra i membri.
    pub member: Option<String>,
}

/// Filtro `member`: un numero d'interno (solo cifre, al più 20), altrimenti
/// 422 sul campo. Lo usa anche il paging.
pub(super) fn member_filter(value: Option<&str>) -> Result<Option<&str>, ApiError> {
    match value {
        None => Ok(None),
        Some(number)
            if !number.is_empty()
                && number.len() <= 20
                && number.bytes().all(|byte| byte.is_ascii_digit()) =>
        {
            Ok(Some(number))
        }
        Some(_) => Err(ApiError::invalid_field(
            "member",
            "Il filtro «member» è il numero di un interno (solo cifre).",
        )),
    }
}

/// `NotFound` del servizio con il messaggio del ring group.
fn group_not_found(error: ServiceError) -> ApiError {
    match error {
        ServiceError::NotFound => ApiError::new(
            StatusCode::NOT_FOUND,
            "not_found",
            "Il ring group non esiste.",
        ),
        error => error.into(),
    }
}

// --- Handler ---

/// Ring group del tenant, per nome.
#[utoipa::path(
    get, path = "/api/v1/ring-groups", tag = "ring-groups",
    params(RingGroupListQuery),
    responses(
        (status = 200, body = ListResponse<RingGroupView>),
        (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 422, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn list(
    State(state): State<AppState>,
    session: V1Tenant,
    V1Query(query): V1Query<RingGroupListQuery>,
) -> Result<Json<ListResponse<RingGroupView>>, ApiError> {
    let member = member_filter(query.member.as_deref())?;
    let needle = query.q.as_deref().map(str::to_lowercase);
    let mut items: Vec<RingGroupView> = service::list(&state, &session.ctx)
        .await?
        .into_iter()
        .filter(|group| {
            member.is_none_or(|member| {
                group
                    .members
                    .iter()
                    .any(|m| matches!(m, RingMember::Extension(number) if number == member))
            })
        })
        .filter(|group| {
            needle.as_deref().is_none_or(|needle| {
                group.name.to_lowercase().contains(needle)
                    || group
                        .number
                        .as_deref()
                        .is_some_and(|number| number.contains(needle))
            })
        })
        .map(RingGroupView::from)
        .collect();
    items.sort_by(|a, b| a.name.cmp(&b.name));
    let page = ListQuery {
        limit: query.limit,
        cursor: query.cursor,
    };
    Ok(Json(paginate(items, |item| item.name.clone(), page)?))
}

/// Crea un ring group: 201 con il gruppo.
#[utoipa::path(
    post, path = "/api/v1/ring-groups", tag = "ring-groups",
    request_body = NewRingGroupBody,
    responses(
        (status = 201, body = RingGroupView),
        (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 409, body = ErrorBody),
        (status = 422, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn create(
    State(state): State<AppState>,
    session: V1Tenant,
    V1Json(body): V1Json<NewRingGroupBody>,
) -> Result<(StatusCode, Json<RingGroupView>), ApiError> {
    let input = RingGroupInput {
        number: body.number,
        strategy: body.strategy,
        members: body.members,
        ring_s: body.ring_s,
        no_answer: body.no_answer,
        cid_prefix: body.cid_prefix,
        confirm_external: body.confirm_external,
        external_class: body.external_class,
    };
    let created = service::create(&state, &session.ctx, &body.name, input).await?;
    config_audit::record(
        &session.ctx,
        &session.caller.audit_name(),
        ConfigAction::RingGroupCreate,
        &created.name,
    )
    .await;
    Ok((StatusCode::CREATED, Json(created.into())))
}

/// Dettaglio del ring group.
#[utoipa::path(
    get, path = "/api/v1/ring-groups/{name}", tag = "ring-groups",
    params(("name" = String, Path, description = "Nome del ring group")),
    responses(
        (status = 200, body = RingGroupView),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn get_one(
    State(state): State<AppState>,
    session: V1Tenant,
    Path(name): Path<String>,
) -> Result<Json<RingGroupView>, ApiError> {
    let info = service::get(&state, &session.ctx, &name)
        .await
        .map_err(group_not_found)?;
    Ok(Json(info.into()))
}

/// Modifica il ring group: solo i campi presenti, validati prima di
/// scrivere, una rigenerazione.
#[utoipa::path(
    patch, path = "/api/v1/ring-groups/{name}", tag = "ring-groups",
    params(("name" = String, Path, description = "Nome del ring group")),
    request_body = RingGroupPatchBody,
    responses(
        (status = 200, body = RingGroupView),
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
pub async fn patch_one(
    State(state): State<AppState>,
    session: V1Tenant,
    Path(name): Path<String>,
    V1Json(body): V1Json<RingGroupPatchBody>,
) -> Result<Json<RingGroupView>, ApiError> {
    let changes = RingGroupPatch {
        number: body.number,
        strategy: body.strategy,
        members: body.members,
        ring_s: body.ring_s,
        no_answer: body.no_answer,
        cid_prefix: body.cid_prefix,
        confirm_external: body.confirm_external,
        external_class: body.external_class,
    };
    if changes.is_empty() {
        return Err(ApiError::invalid_field(
            "body",
            "Indica almeno un campo da cambiare.",
        ));
    }
    let info = service::patch(&state, &session.ctx, &name, changes)
        .await
        .map_err(group_not_found)?;
    config_audit::record(
        &session.ctx,
        &session.caller.audit_name(),
        ConfigAction::RingGroupUpdate,
        &name,
    )
    .await;
    Ok(Json(info.into()))
}

/// Cancella il ring group; 409 `in_use` con `users` se qualcosa lo ha come
/// destinazione.
#[utoipa::path(
    delete, path = "/api/v1/ring-groups/{name}", tag = "ring-groups",
    params(("name" = String, Path, description = "Nome del ring group")),
    responses(
        (status = 204, description = "Ring group cancellato"),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn delete_one(
    State(state): State<AppState>,
    session: V1Tenant,
    Path(name): Path<String>,
) -> Result<StatusCode, ApiError> {
    service::delete(&state, &session.ctx, &name)
        .await
        .map_err(group_not_found)?;
    config_audit::record(
        &session.ctx,
        &session.caller.audit_name(),
        ConfigAction::RingGroupDelete,
        &name,
    )
    .await;
    Ok(StatusCode::NO_CONTENT)
}
