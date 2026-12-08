//! Utenti e ruoli dei tenant dalla piattaforma (spec Fase 4 §10.3): solo con
//! la sessione dell'amministratore (`ygg_platform_session`). Il tenant sta
//! nel percorso. Le regole di §6.6 e le due voci d'audit sono nel servizio:
//! qui si passa `Actor::Platform`.

use super::error::ErrorBody;
use super::extract::{V1Json, V1Platform, V1Query};
use super::page::{ListQuery, ListResponse};
use super::roles::RoleBody;
use super::users::{
    CreateUserBody, SetRolesBody, UserBody, UserListQuery, UserWithPassword, reset,
    reset_password_of,
};
use crate::api_v1::ApiError;
use crate::services::actor::Actor;
use crate::services::{roles, users};
use crate::tenant::{AppState, TenantContext};
use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use yggdrasil_db::{TenantSlug, get_tenant};

fn actor(platform: &V1Platform) -> Actor {
    Actor::Platform {
        admin_id: platform.admin_id.clone(),
    }
}

/// Contesto del tenant del percorso; sconosciuto: 404.
async fn tenant_of(state: &AppState, slug: &str) -> Result<TenantContext, ApiError> {
    let slug = TenantSlug::parse(slug).map_err(|_| tenant_not_found())?;
    let found = get_tenant(&state.mongo, &slug).await.map_err(|error| {
        tracing::error!("errore interno: {error}");
        ApiError::internal()
    })?;
    if found.is_none() {
        return Err(tenant_not_found());
    }
    let db = state.mongo.tenant(&slug);
    Ok(TenantContext { slug, db })
}

fn tenant_not_found() -> ApiError {
    ApiError::new(StatusCode::NOT_FOUND, "not_found", "Tenant non trovato.")
}

/// Elenco degli utenti di un tenant.
#[utoipa::path(
    get, path = "/api/v1/platform/tenants/{slug}/users", tag = "platform",
    params(("slug" = String, Path, description = "Slug del tenant"), UserListQuery),
    responses(
        (status = 200, body = ListResponse<UserBody>),
        (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody),
        (status = 404, body = ErrorBody),
    ),
    security(("platform_session" = []))
)]
pub async fn list_users(
    State(state): State<AppState>,
    _platform: V1Platform,
    Path(slug): Path<String>,
    V1Query(query): V1Query<UserListQuery>,
) -> Result<Json<ListResponse<UserBody>>, ApiError> {
    let tenant = tenant_of(&state, &slug).await?;
    let (page, filter) = query.into_parts();
    let page = users::list_users(&state, &tenant, filter, page.to_page_request()?).await?;
    Ok(Json(ListResponse {
        items: page.items.into_iter().map(UserBody::from).collect(),
        next_cursor: page.next_after.as_deref().map(super::Cursor::encode),
    }))
}

/// Crea un utente in un tenant.
#[utoipa::path(
    post, path = "/api/v1/platform/tenants/{slug}/users", tag = "platform",
    params(("slug" = String, Path, description = "Slug del tenant")),
    request_body = CreateUserBody,
    responses(
        (status = 201, body = UserWithPassword),
        (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody),
    ),
    security(("platform_session" = []))
)]
pub async fn create_user(
    State(state): State<AppState>,
    platform: V1Platform,
    Path(slug): Path<String>,
    V1Json(body): V1Json<CreateUserBody>,
) -> Result<(StatusCode, Json<UserWithPassword>), ApiError> {
    let tenant = tenant_of(&state, &slug).await?;
    let created = users::create_user(&state, &tenant, &actor(&platform), body.into()).await?;
    Ok((
        StatusCode::CREATED,
        Json(UserWithPassword {
            user: created.user.into(),
            generated_password: created.generated_password,
        }),
    ))
}

/// Assegna i ruoli di un utente, senza le regole di scalata del tenant.
#[utoipa::path(
    put, path = "/api/v1/platform/tenants/{slug}/users/{id}/roles", tag = "platform",
    params(
        ("slug" = String, Path, description = "Slug del tenant"),
        ("id" = String, Path, description = "Id dell'utente"),
    ),
    request_body = SetRolesBody,
    responses(
        (status = 200, body = UserBody),
        (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody),
    ),
    security(("platform_session" = []))
)]
pub async fn set_roles(
    State(state): State<AppState>,
    platform: V1Platform,
    Path((slug, id)): Path<(String, String)>,
    V1Json(body): V1Json<SetRolesBody>,
) -> Result<Json<UserBody>, ApiError> {
    let tenant = tenant_of(&state, &slug).await?;
    let view = users::set_user_roles(&state, &tenant, &actor(&platform), &id, body.roles).await?;
    Ok(Json(view.into()))
}

/// Reimposta la password di un utente.
#[utoipa::path(
    post, path = "/api/v1/platform/tenants/{slug}/users/{id}/password-reset", tag = "platform",
    params(
        ("slug" = String, Path, description = "Slug del tenant"),
        ("id" = String, Path, description = "Id dell'utente"),
    ),
    request_body(content = crate::api_v1::users::PasswordResetBody, description = "Corpo facoltativo"),
    responses(
        (status = 200, body = UserWithPassword),
        (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody),
        (status = 404, body = ErrorBody),
    ),
    security(("platform_session" = []))
)]
pub async fn password_reset(
    State(state): State<AppState>,
    platform: V1Platform,
    Path((slug, id)): Path<(String, String)>,
    body: axum::body::Bytes,
) -> Result<Json<UserWithPassword>, ApiError> {
    let tenant = tenant_of(&state, &slug).await?;
    let password = reset_password_of(&body)?;
    reset(&state, &tenant, &actor(&platform), &id, password).await
}

/// Elenco dei ruoli di un tenant, per scegliere cosa assegnare.
#[utoipa::path(
    get, path = "/api/v1/platform/tenants/{slug}/roles", tag = "platform",
    params(("slug" = String, Path, description = "Slug del tenant"), ListQuery),
    responses(
        (status = 200, body = ListResponse<RoleBody>),
        (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody),
        (status = 404, body = ErrorBody),
    ),
    security(("platform_session" = []))
)]
pub async fn list_roles(
    State(state): State<AppState>,
    _platform: V1Platform,
    Path(slug): Path<String>,
    V1Query(query): V1Query<ListQuery>,
) -> Result<Json<ListResponse<RoleBody>>, ApiError> {
    let tenant = tenant_of(&state, &slug).await?;
    let page = roles::list_roles(&state, &tenant, query.to_page_request()?).await?;
    Ok(Json(ListResponse {
        items: page.items.into_iter().map(RoleBody::from).collect(),
        next_cursor: page.next_after.as_deref().map(super::Cursor::encode),
    }))
}
