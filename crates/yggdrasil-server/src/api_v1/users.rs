//! Utenti del tenant (spec Fase 4 §10.2): handler sottili. Le regole di §6
//! stanno in `services::users`; qui solo estrazione, chiamata al servizio e
//! forma JSON.

use super::error::ErrorBody;
use super::extract::{V1Json, V1Query, V1User};
use super::page::{ListQuery, ListResponse};
use crate::api_v1::ApiError;
use crate::services::actor::Actor;
use crate::services::users::{self, NewUser, UserFilter, UserPatch, UserView};
use crate::tenant::AppState;
use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use mongodb::bson::DateTime;
use serde::{Deserialize, Deserializer, Serialize};
use utoipa::{IntoParams, ToSchema};

/// Fonte dell'identità: oggi solo `{"kind": "local"}`.
#[derive(Debug, Serialize, ToSchema)]
pub struct AuthSourceBody {
    pub kind: String,
}

/// Utente come lo vede l'API: mai la password né il suo hash.
#[derive(Debug, Serialize, ToSchema)]
pub struct UserBody {
    pub id: String,
    pub username: String,
    pub display_name: String,
    pub email: Option<String>,
    pub active: bool,
    pub auth_source: AuthSourceBody,
    pub must_change_password: bool,
    /// Slug dei ruoli assegnati.
    pub roles: Vec<String>,
    /// Interno legato all'utente (sola lettura).
    pub extension: Option<String>,
    /// RFC 3339.
    pub created_at: String,
    pub updated_at: Option<String>,
    pub last_login_at: Option<String>,
}

/// Istante in RFC 3339, come lo scrivono le risposte della v1 (e gli eventi
/// e la Web CTI); vuoto se fuori intervallo.
pub(crate) fn rfc3339(date: DateTime) -> String {
    date.try_to_rfc3339_string().unwrap_or_default()
}

impl From<UserView> for UserBody {
    fn from(view: UserView) -> Self {
        let kind = match view.auth_source {
            yggdrasil_auth::user::AuthSource::Local => "local",
        };
        Self {
            id: view.id,
            username: view.username,
            display_name: view.display_name,
            email: view.email,
            active: view.active,
            auth_source: AuthSourceBody {
                kind: kind.to_string(),
            },
            must_change_password: view.must_change_password,
            roles: view.roles,
            extension: view.extension,
            created_at: rfc3339(view.created_at),
            updated_at: view.updated_at.map(rfc3339),
            last_login_at: view.last_login_at.map(rfc3339),
        }
    }
}

/// Risposta di creazione e reimpostazione: la password generata c'è solo
/// quando l'ha generata il server, e solo qui.
#[derive(Serialize, ToSchema)]
pub struct UserWithPassword {
    pub user: UserBody,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub generated_password: Option<String>,
}

/// Senza la password generata.
impl std::fmt::Debug for UserWithPassword {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("UserWithPassword")
            .field("user", &self.user)
            .field(
                "generated_password",
                &self.generated_password.as_ref().map(|_| "***"),
            )
            .finish()
    }
}

/// Parametri dell'elenco degli utenti.
#[derive(Debug, Clone, Default, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct UserListQuery {
    /// Voci per pagina: da 1 a 200, predefinito 50.
    pub limit: Option<u32>,
    /// Cursore della pagina precedente.
    pub cursor: Option<String>,
    /// Testo cercato in nome utente, nome ed email.
    pub q: Option<String>,
    pub active: Option<bool>,
    /// Slug di un ruolo assegnato.
    pub role: Option<String>,
}

impl UserListQuery {
    pub fn into_parts(self) -> (ListQuery, UserFilter) {
        (
            ListQuery::new(self.limit, self.cursor),
            UserFilter {
                q: self.q,
                active: self.active,
                role: self.role,
            },
        )
    }
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct CreateUserBody {
    pub username: String,
    pub display_name: String,
    pub email: Option<String>,
    /// Facoltativa: se manca la genera il server.
    pub password: Option<String>,
    #[serde(default)]
    pub roles: Vec<String>,
}

/// Senza la password.
impl std::fmt::Debug for CreateUserBody {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CreateUserBody")
            .field("username", &self.username)
            .field("display_name", &self.display_name)
            .field("email", &self.email)
            .field("password", &self.password.as_ref().map(|_| "***"))
            .field("roles", &self.roles)
            .finish()
    }
}

impl From<CreateUserBody> for NewUser {
    fn from(body: CreateUserBody) -> Self {
        Self {
            username: body.username,
            display_name: body.display_name,
            email: body.email,
            password: body.password,
            roles: body.roles,
        }
    }
}

/// `null` toglie il valore, assente lo lascia com'è.
pub(super) fn double_option<'de, D, T>(deserializer: D) -> Result<Option<Option<T>>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(deserializer).map(Some)
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct PatchUserBody {
    pub display_name: Option<String>,
    /// `null` toglie l'email.
    #[serde(default, deserialize_with = "double_option")]
    #[schema(value_type = Option<String>)]
    pub email: Option<Option<String>>,
    pub active: Option<bool>,
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct SetRolesBody {
    pub roles: Vec<String>,
}

#[derive(Default, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct PasswordResetBody {
    /// Facoltativa: se manca la genera il server.
    pub password: Option<String>,
}

/// Senza la password.
impl std::fmt::Debug for PasswordResetBody {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PasswordResetBody")
            .field("password", &self.password.as_ref().map(|_| "***"))
            .finish()
    }
}

/// Chi agisce: l'utente della sessione con i suoi ruoli (mai il breakglass).
pub(super) fn tenant_actor(session: &V1User) -> Actor {
    Actor::tenant(&session.principal.user_id, &session.principal.roles)
}

/// Elenco degli utenti.
#[utoipa::path(
    get, path = "/api/v1/users", tag = "users",
    params(UserListQuery),
    responses(
        (status = 200, body = ListResponse<UserBody>),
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
    V1Query(query): V1Query<UserListQuery>,
) -> Result<Json<ListResponse<UserBody>>, ApiError> {
    let (page, filter) = query.into_parts();
    let page = users::list_users(&state, &session.ctx, filter, page.to_page_request()?).await?;
    Ok(Json(ListResponse {
        items: page.items.into_iter().map(UserBody::from).collect(),
        next_cursor: page.next_after.as_deref().map(super::Cursor::encode),
    }))
}

/// Crea un utente.
#[utoipa::path(
    post, path = "/api/v1/users", tag = "users",
    request_body = CreateUserBody,
    responses(
        (status = 201, body = UserWithPassword),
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
    V1Json(body): V1Json<CreateUserBody>,
) -> Result<(StatusCode, Json<UserWithPassword>), ApiError> {
    let created =
        users::create_user(&state, &session.ctx, &tenant_actor(&session), body.into()).await?;
    Ok((
        StatusCode::CREATED,
        Json(UserWithPassword {
            user: created.user.into(),
            generated_password: created.generated_password,
        }),
    ))
}

/// Dettaglio di un utente.
#[utoipa::path(
    get, path = "/api/v1/users/{id}", tag = "users",
    params(("id" = String, Path, description = "Id dell'utente")),
    responses(
        (status = 200, body = UserBody),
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
    Path(id): Path<String>,
) -> Result<Json<UserBody>, ApiError> {
    Ok(Json(
        users::get_user(&state, &session.ctx, &id).await?.into(),
    ))
}

/// Modifica nome, email e stato.
#[utoipa::path(
    patch, path = "/api/v1/users/{id}", tag = "users",
    params(("id" = String, Path, description = "Id dell'utente")),
    request_body = PatchUserBody,
    responses(
        (status = 200, body = UserBody),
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
    Path(id): Path<String>,
    V1Json(body): V1Json<PatchUserBody>,
) -> Result<Json<UserBody>, ApiError> {
    let patch = UserPatch {
        display_name: body.display_name,
        email: body.email,
        active: body.active,
    };
    let view =
        users::update_user(&state, &session.ctx, &tenant_actor(&session), &id, patch).await?;
    Ok(Json(view.into()))
}

/// Cancella un utente.
#[utoipa::path(
    delete, path = "/api/v1/users/{id}", tag = "users",
    params(("id" = String, Path, description = "Id dell'utente")),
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
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    users::delete_user(&state, &session.ctx, &tenant_actor(&session), &id).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Sostituisce i ruoli di un utente.
#[utoipa::path(
    put, path = "/api/v1/users/{id}/roles", tag = "users",
    params(("id" = String, Path, description = "Id dell'utente")),
    request_body = SetRolesBody,
    responses(
        (status = 200, body = UserBody),
        (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("session" = []))
)]
pub async fn set_roles(
    State(state): State<AppState>,
    session: V1User,
    Path(id): Path<String>,
    V1Json(body): V1Json<SetRolesBody>,
) -> Result<Json<UserBody>, ApiError> {
    let view = users::set_user_roles(
        &state,
        &session.ctx,
        &tenant_actor(&session),
        &id,
        body.roles,
    )
    .await?;
    Ok(Json(view.into()))
}

/// Reimposta la password: scelta o generata.
#[utoipa::path(
    post, path = "/api/v1/users/{id}/password-reset", tag = "users",
    params(("id" = String, Path, description = "Id dell'utente")),
    request_body(content = PasswordResetBody, description = "Corpo facoltativo"),
    responses(
        (status = 200, body = UserWithPassword),
        (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("session" = []))
)]
pub async fn password_reset(
    State(state): State<AppState>,
    session: V1User,
    Path(id): Path<String>,
    body: axum::body::Bytes,
) -> Result<Json<UserWithPassword>, ApiError> {
    let password = reset_password_of(&body)?;
    reset(&state, &session.ctx, &tenant_actor(&session), &id, password).await
}

/// Password scelta dal corpo, che può mancare del tutto.
pub(super) fn reset_password_of(body: &[u8]) -> Result<Option<String>, ApiError> {
    if body.iter().all(u8::is_ascii_whitespace) {
        return Ok(None);
    }
    serde_json::from_slice::<PasswordResetBody>(body)
        .map(|body| body.password)
        .map_err(|_| ApiError::validation("password", "Il corpo della richiesta non è valido."))
}

/// Reimpostazione e risposta, in comune con la piattaforma.
pub(super) async fn reset(
    state: &AppState,
    tenant: &crate::tenant::TenantContext,
    actor: &Actor,
    id: &str,
    password: Option<String>,
) -> Result<Json<UserWithPassword>, ApiError> {
    let generated_password = users::reset_password(state, tenant, actor, id, password).await?;
    let user = users::get_user(state, tenant, id).await?;
    Ok(Json(UserWithPassword {
        user: user.into(),
        generated_password,
    }))
}
