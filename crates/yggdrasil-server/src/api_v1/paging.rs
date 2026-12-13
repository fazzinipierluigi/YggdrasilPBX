//! Gruppi di paging (`Paging`) nella v1 (Fase 4, pezzo 7b, spec §10). Le rotte stanno in
//! [`ROUTES`], montate da [`super::all_routes`]; ogni rotta ha la guardia
//! [`super::v1_permission`], la sua `PermissionDeclaration` (con `declare!`) e il suo
//! `#[utoipa::path]` in [`Doc`], unito da [`super::openapi`].
//!
//! La risorsa è [`PageGroupView`], mai il documento d'archivio (che ha `_id`). Elenchi:
//! `super::page::paginate` per `name`, filtri `q` e `member`.

use super::error::ErrorBody;
use super::extract::{V1Json, V1Query, V1Tenant};
use super::page::{ListQuery, ListResponse, paginate};
use super::ring_groups::member_filter;
use super::users::double_option;
use super::{ApiError, V1Route, v1_permission};
use crate::services::ServiceError;
use crate::services::config_audit::{self, ConfigAction};
use crate::services::paging::{self as service, PageGroupInput, PageGroupPatch};
use crate::tenant::AppState;
use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{delete, get, patch, post};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, OpenApi, ToSchema};
use yggdrasil_acl::{Level, Module};
use yggdrasil_telephony::page_group::{AutoAnswer, PageGroup, PageMode};

/// Rotte del modulo.
pub const ROUTES: &[V1Route] = &[
    V1Route {
        method: "GET",
        path: "/api/v1/page-groups",
        handler: || get(list).route_layer(v1_permission(Module::Paging, Level::Elenco)),
    },
    V1Route {
        method: "POST",
        path: "/api/v1/page-groups",
        handler: || post(create).route_layer(v1_permission(Module::Paging, Level::Scrittura)),
    },
    V1Route {
        method: "GET",
        path: "/api/v1/page-groups/{name}",
        handler: || get(get_one).route_layer(v1_permission(Module::Paging, Level::Elenco)),
    },
    V1Route {
        method: "PATCH",
        path: "/api/v1/page-groups/{name}",
        handler: || patch(patch_one).route_layer(v1_permission(Module::Paging, Level::Scrittura)),
    },
    V1Route {
        method: "DELETE",
        path: "/api/v1/page-groups/{name}",
        handler: || delete(delete_one).route_layer(v1_permission(Module::Paging, Level::Scrittura)),
    },
];

declare!(
    Paging,
    Elenco,
    "api_v1.page_groups.list",
    "GET /api/v1/page-groups"
);
declare!(
    Paging,
    Scrittura,
    "api_v1.page_groups.create",
    "POST /api/v1/page-groups"
);
declare!(
    Paging,
    Elenco,
    "api_v1.page_groups.read",
    "GET /api/v1/page-groups/{name}"
);
declare!(
    Paging,
    Scrittura,
    "api_v1.page_groups.update",
    "PATCH /api/v1/page-groups/{name}"
);
declare!(
    Paging,
    Scrittura,
    "api_v1.page_groups.delete",
    "DELETE /api/v1/page-groups/{name}"
);

/// Documento OpenAPI del modulo.
#[derive(OpenApi)]
#[openapi(
    paths(list, create, get_one, patch_one, delete_one),
    components(schemas(PageGroupView, NewPageGroupBody, PageGroupPatchBody))
)]
pub struct Doc;

// --- Risorsa, corpi e query ---

/// Gruppo di paging del tenant.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct PageGroupView {
    pub name: String,
    pub number: String,
    /// Interni destinatari dell'annuncio.
    pub members: Vec<String>,
    pub mode: PageMode,
    /// Salta i membri occupati.
    pub skip_busy: bool,
    pub auto_answer: AutoAnswer,
    /// Durata massima dell'annuncio.
    pub max_seconds: u32,
    /// Classi che possono chiamare il gruppo; `[]` = tutte.
    pub allowed_classes: Vec<String>,
}

impl From<PageGroup> for PageGroupView {
    fn from(group: PageGroup) -> Self {
        Self {
            name: group.name,
            number: group.number,
            members: group.members,
            mode: group.mode,
            skip_busy: group.skip_busy,
            auto_answer: group.auto_answer,
            max_seconds: group.max_seconds,
            allowed_classes: group.allowed_classes,
        }
    }
}

/// Nuovo gruppo: obbligatori `name`, `number` e `members`; gli altri con i
/// predefiniti del dominio (a senso unico, occupati saltati, risposta
/// automatica, 120 s, tutte le classi).
#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct NewPageGroupBody {
    pub name: String,
    pub number: String,
    pub members: Vec<String>,
    pub mode: Option<PageMode>,
    pub skip_busy: Option<bool>,
    pub auto_answer: Option<AutoAnswer>,
    pub max_seconds: Option<u32>,
    #[serde(default)]
    pub allowed_classes: Vec<String>,
}

/// Corpo del `PATCH`: almeno un campo; assente resta; `number` è
/// obbligatorio nel gruppo (`null` è 422); `members` e `allowed_classes`
/// sostituiscono l'elenco intero (`[]` di classi = tutte).
#[derive(Debug, Default, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct PageGroupPatchBody {
    #[serde(default, deserialize_with = "double_option")]
    #[schema(value_type = Option<String>)]
    pub number: Option<Option<String>>,
    pub members: Option<Vec<String>>,
    pub mode: Option<PageMode>,
    pub skip_busy: Option<bool>,
    pub auto_answer: Option<AutoAnswer>,
    pub max_seconds: Option<u32>,
    pub allowed_classes: Option<Vec<String>>,
}

/// Query dell'elenco dei gruppi di paging.
#[derive(Debug, Clone, Default, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct PageGroupListQuery {
    /// Voci per pagina: da 1 a 200, predefinito 50.
    pub limit: Option<u32>,
    /// Cursore della pagina precedente (`next_cursor`).
    pub cursor: Option<String>,
    /// Sottostringa del nome o del numero, senza distinguere maiuscole.
    pub q: Option<String>,
    /// Solo i gruppi con questo interno fra i membri.
    pub member: Option<String>,
}

/// `NotFound` del servizio con il messaggio del gruppo.
fn group_not_found(error: ServiceError) -> ApiError {
    match error {
        ServiceError::NotFound => ApiError::new(
            StatusCode::NOT_FOUND,
            "not_found",
            "Il gruppo di paging non esiste.",
        ),
        error => error.into(),
    }
}

// --- Handler ---

/// Gruppi di paging del tenant, per nome.
#[utoipa::path(
    get, path = "/api/v1/page-groups", tag = "page-groups",
    params(PageGroupListQuery),
    responses(
        (status = 200, body = ListResponse<PageGroupView>),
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
    V1Query(query): V1Query<PageGroupListQuery>,
) -> Result<Json<ListResponse<PageGroupView>>, ApiError> {
    let member = member_filter(query.member.as_deref())?;
    let needle = query.q.as_deref().map(str::to_lowercase);
    let mut items: Vec<PageGroupView> = service::list(&state, &session.ctx)
        .await?
        .into_iter()
        .filter(|group| member.is_none_or(|member| group.members.iter().any(|m| m == member)))
        .filter(|group| {
            needle.as_deref().is_none_or(|needle| {
                group.name.to_lowercase().contains(needle) || group.number.contains(needle)
            })
        })
        .map(PageGroupView::from)
        .collect();
    items.sort_by(|a, b| a.name.cmp(&b.name));
    let page = ListQuery {
        limit: query.limit,
        cursor: query.cursor,
    };
    Ok(Json(paginate(items, |item| item.name.clone(), page)?))
}

/// Crea un gruppo di paging: 201 con il gruppo.
#[utoipa::path(
    post, path = "/api/v1/page-groups", tag = "page-groups",
    request_body = NewPageGroupBody,
    responses(
        (status = 201, body = PageGroupView),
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
    V1Json(body): V1Json<NewPageGroupBody>,
) -> Result<(StatusCode, Json<PageGroupView>), ApiError> {
    let input = PageGroupInput {
        number: body.number,
        members: body.members,
        mode: body.mode,
        skip_busy: body.skip_busy,
        auto_answer: body.auto_answer,
        max_seconds: body.max_seconds,
        allowed_classes: body.allowed_classes,
    };
    let created = service::create(&state, &session.ctx, &body.name, input).await?;
    config_audit::record(
        &session.ctx,
        &session.caller.audit_name(),
        ConfigAction::PageGroupCreate,
        &created.name,
    )
    .await;
    Ok((StatusCode::CREATED, Json(created.into())))
}

/// Dettaglio del gruppo di paging.
#[utoipa::path(
    get, path = "/api/v1/page-groups/{name}", tag = "page-groups",
    params(("name" = String, Path, description = "Nome del gruppo")),
    responses(
        (status = 200, body = PageGroupView),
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
) -> Result<Json<PageGroupView>, ApiError> {
    let group = service::get(&state, &session.ctx, &name)
        .await
        .map_err(group_not_found)?;
    Ok(Json(group.into()))
}

/// Modifica il gruppo: solo i campi presenti, validati prima di scrivere,
/// una rigenerazione.
#[utoipa::path(
    patch, path = "/api/v1/page-groups/{name}", tag = "page-groups",
    params(("name" = String, Path, description = "Nome del gruppo")),
    request_body = PageGroupPatchBody,
    responses(
        (status = 200, body = PageGroupView),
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
    V1Json(body): V1Json<PageGroupPatchBody>,
) -> Result<Json<PageGroupView>, ApiError> {
    let number = match body.number {
        Some(None) => {
            return Err(ApiError::invalid_field(
                "number",
                "Il numero del gruppo è obbligatorio: non si può togliere.",
            ));
        }
        Some(Some(number)) => Some(number),
        None => None,
    };
    let changes = PageGroupPatch {
        number,
        members: body.members,
        mode: body.mode,
        skip_busy: body.skip_busy,
        auto_answer: body.auto_answer,
        max_seconds: body.max_seconds,
        allowed_classes: body.allowed_classes,
    };
    if changes.is_empty() {
        return Err(ApiError::invalid_field(
            "body",
            "Indica almeno un campo da cambiare.",
        ));
    }
    let group = service::patch(&state, &session.ctx, &name, changes)
        .await
        .map_err(group_not_found)?;
    config_audit::record(
        &session.ctx,
        &session.caller.audit_name(),
        ConfigAction::PageGroupUpdate,
        &name,
    )
    .await;
    Ok(Json(group.into()))
}

/// Cancella il gruppo di paging.
#[utoipa::path(
    delete, path = "/api/v1/page-groups/{name}", tag = "page-groups",
    params(("name" = String, Path, description = "Nome del gruppo")),
    responses(
        (status = 204, description = "Gruppo cancellato"),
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
        ConfigAction::PageGroupDelete,
        &name,
    )
    .await;
    Ok(StatusCode::NO_CONTENT)
}
