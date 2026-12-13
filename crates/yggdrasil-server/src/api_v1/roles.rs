//! Ruoli del tenant e catalogo dei moduli (spec Fase 4 §10.2, §8): handler
//! sottili sopra `services::roles`.

use super::error::ErrorBody;
use super::extract::{V1Json, V1Query, V1User};
use super::page::{ListQuery, ListResponse};
use super::users::{double_option, tenant_actor};
use crate::api_v1::ApiError;
use crate::services::roles::{self, ModuleInfo, NewRole, RolePatch, RoleView};
use crate::tenant::AppState;
use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use yggdrasil_acl::{GrantEntry, Level, Module};

/// Livello di un modulo in un ruolo.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct GrantBody {
    /// Modulo (`Users`, `Extensions`, ...): vedi `/api/v1/permissions/modules`.
    #[schema(value_type = String)]
    pub module: Module,
    /// `Nessuno`, `Elenco`, `Lettura` o `Scrittura`.
    #[schema(value_type = String)]
    pub level: Level,
}

impl From<GrantEntry> for GrantBody {
    fn from(entry: GrantEntry) -> Self {
        Self {
            module: entry.module,
            level: entry.level,
        }
    }
}

impl From<GrantBody> for GrantEntry {
    fn from(body: GrantBody) -> Self {
        Self {
            module: body.module,
            level: body.level,
        }
    }
}

/// Ruolo come lo vede l'API.
#[derive(Debug, Serialize, ToSchema)]
pub struct RoleBody {
    pub slug: String,
    pub name: String,
    pub description: Option<String>,
    pub priority: u8,
    /// Un livello per ogni modulo.
    pub grants: Vec<GrantBody>,
    pub is_system: bool,
    /// Utenti a cui è assegnato.
    pub users: u64,
}

impl From<RoleView> for RoleBody {
    fn from(view: RoleView) -> Self {
        Self {
            slug: view.slug,
            name: view.name,
            description: view.description,
            priority: view.priority,
            grants: view.grants.into_iter().map(GrantBody::from).collect(),
            is_system: view.is_system,
            users: view.users,
        }
    }
}

/// Voce del catalogo dei moduli.
#[derive(Debug, Serialize, ToSchema)]
pub struct ModuleBody {
    #[schema(value_type = String)]
    pub module: Module,
    /// Nome italiano.
    pub label: String,
    pub description: String,
    #[schema(value_type = Vec<String>)]
    pub levels: Vec<Level>,
    /// Si può concedere a un'applicazione (falso per `Users`,
    /// `Applications` e `PersonalTokens`).
    pub grantable_to_applications: bool,
    /// Si può concedere a un token personale (falso per `Users`,
    /// `Applications` e `PersonalTokens`).
    pub grantable_to_personal_tokens: bool,
}

impl From<ModuleInfo> for ModuleBody {
    fn from(info: ModuleInfo) -> Self {
        Self {
            module: info.module,
            label: info.label.to_string(),
            description: info.description.to_string(),
            levels: info.levels.to_vec(),
            grantable_to_applications: info.grantable_to_applications,
            grantable_to_personal_tokens: info.grantable_to_personal_tokens,
        }
    }
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct CreateRoleBody {
    pub slug: String,
    pub name: String,
    pub description: Option<String>,
    /// 0-99, predefinito 10.
    pub priority: Option<u8>,
    #[serde(default)]
    pub grants: Vec<GrantBody>,
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct PatchRoleBody {
    pub name: Option<String>,
    /// `null` toglie la descrizione.
    #[serde(default, deserialize_with = "double_option")]
    #[schema(value_type = Option<String>)]
    pub description: Option<Option<String>>,
    pub priority: Option<u8>,
    pub grants: Option<Vec<GrantBody>>,
}

fn grants(list: Vec<GrantBody>) -> Vec<GrantEntry> {
    list.into_iter().map(GrantEntry::from).collect()
}

/// Elenco dei ruoli.
#[utoipa::path(
    get, path = "/api/v1/roles", tag = "roles",
    params(ListQuery),
    responses(
        (status = 200, body = ListResponse<RoleBody>),
        (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("session" = []))
)]
pub async fn list(
    State(state): State<AppState>,
    session: V1User,
    V1Query(query): V1Query<ListQuery>,
) -> Result<Json<ListResponse<RoleBody>>, ApiError> {
    let page = roles::list_roles(&state, &session.ctx, query.to_page_request()?).await?;
    Ok(Json(ListResponse {
        items: page.items.into_iter().map(RoleBody::from).collect(),
        next_cursor: page.next_after.as_deref().map(super::Cursor::encode),
    }))
}

/// Crea un ruolo.
#[utoipa::path(
    post, path = "/api/v1/roles", tag = "roles",
    request_body = CreateRoleBody,
    responses(
        (status = 201, body = RoleBody),
        (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 409, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("session" = []))
)]
pub async fn create(
    State(state): State<AppState>,
    session: V1User,
    V1Json(body): V1Json<CreateRoleBody>,
) -> Result<(StatusCode, Json<RoleBody>), ApiError> {
    let new = NewRole {
        slug: body.slug,
        name: body.name,
        description: body.description,
        priority: body.priority,
        grants: grants(body.grants),
    };
    let view = roles::create_role(&state, &session.ctx, &tenant_actor(&session), new).await?;
    Ok((StatusCode::CREATED, Json(view.into())))
}

/// Dettaglio di un ruolo, con il numero di utenti.
#[utoipa::path(
    get, path = "/api/v1/roles/{slug}", tag = "roles",
    params(("slug" = String, Path, description = "Slug del ruolo")),
    responses(
        (status = 200, body = RoleBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("session" = []))
)]
pub async fn get_one(
    State(state): State<AppState>,
    session: V1User,
    Path(slug): Path<String>,
) -> Result<Json<RoleBody>, ApiError> {
    Ok(Json(
        roles::get_role(&state, &session.ctx, &slug).await?.into(),
    ))
}

/// Modifica nome, descrizione, priorità e livelli.
#[utoipa::path(
    patch, path = "/api/v1/roles/{slug}", tag = "roles",
    params(("slug" = String, Path, description = "Slug del ruolo")),
    request_body = PatchRoleBody,
    responses(
        (status = 200, body = RoleBody),
        (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("session" = []))
)]
pub async fn patch(
    State(state): State<AppState>,
    session: V1User,
    Path(slug): Path<String>,
    V1Json(body): V1Json<PatchRoleBody>,
) -> Result<Json<RoleBody>, ApiError> {
    let patch = RolePatch {
        name: body.name,
        description: body.description,
        priority: body.priority,
        grants: body.grants.map(grants),
    };
    let view =
        roles::update_role(&state, &session.ctx, &tenant_actor(&session), &slug, patch).await?;
    Ok(Json(view.into()))
}

/// Cancella un ruolo non in uso.
#[utoipa::path(
    delete, path = "/api/v1/roles/{slug}", tag = "roles",
    params(("slug" = String, Path, description = "Slug del ruolo")),
    responses(
        (status = 204, description = "Cancellato"),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("session" = []))
)]
pub async fn delete_one(
    State(state): State<AppState>,
    session: V1User,
    Path(slug): Path<String>,
) -> Result<StatusCode, ApiError> {
    roles::delete_role(&state, &session.ctx, &tenant_actor(&session), &slug).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Catalogo dei moduli e dei livelli.
///
/// Per il modulo `WebCti` solo `Scrittura` ha effetto: `Elenco` e `Lettura` non
/// aprono nulla.
#[utoipa::path(
    get, path = "/api/v1/permissions/modules", tag = "roles",
    responses(
        (status = 200, body = ListResponse<ModuleBody>),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("session" = []))
)]
pub async fn modules(_session: V1User) -> Json<ListResponse<ModuleBody>> {
    Json(ListResponse {
        items: roles::module_catalog()
            .into_iter()
            .map(ModuleBody::from)
            .collect(),
        next_cursor: None,
    })
}
