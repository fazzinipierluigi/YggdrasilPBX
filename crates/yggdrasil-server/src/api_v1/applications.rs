//! Applicazioni del tenant e loro token (spec Fase 4, pezzo 2, §7, §8,
//! §10): handler sottili sopra `services::applications`. Le scritture usano
//! [`V1User`]: una richiesta con un token non arriva mai qui, perché la
//! guardia chiede `Applications`, che non si concede alle applicazioni.

use super::error::ErrorBody;
use super::extract::{V1Json, V1Query, V1User};
use super::page::{ListQuery, ListResponse};
use super::roles::GrantBody;
use super::users::{double_option, rfc3339, tenant_actor};
use crate::api_v1::ApiError;
use crate::services::applications::{
    self, ApplicationFilter, ApplicationPatch, ApplicationView, CreatedToken, NewApplication,
    NewToken, TokenStatus, TokenView,
};
use crate::tenant::AppState;
use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use mongodb::bson::DateTime;
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use yggdrasil_acl::GrantEntry;

/// Token come lo vede l'API: mai il valore né l'hash.
#[derive(Debug, Serialize, ToSchema)]
pub struct TokenBody {
    pub id: String,
    pub label: Option<String>,
    /// Parte pubblica del token, `yggt_<slug>_<id>`.
    pub prefix: String,
    /// RFC 3339.
    pub created_at: String,
    pub created_by: String,
    pub expires_at: Option<String>,
    pub last_used_at: Option<String>,
    pub revoked_at: Option<String>,
    /// `active`, `expired` o `revoked`.
    #[schema(value_type = String)]
    pub status: TokenStatus,
}

impl From<TokenView> for TokenBody {
    fn from(view: TokenView) -> Self {
        Self {
            id: view.id,
            label: view.label,
            prefix: view.prefix,
            created_at: rfc3339(view.created_at),
            created_by: view.created_by,
            expires_at: view.expires_at.map(rfc3339),
            last_used_at: view.last_used_at.map(rfc3339),
            revoked_at: view.revoked_at.map(rfc3339),
            status: view.status,
        }
    }
}

/// Applicazione come la vede l'API.
#[derive(Debug, Serialize, ToSchema)]
pub struct ApplicationBody {
    pub id: String,
    pub name: String,
    pub description: Option<String>,
    /// Un livello per ogni modulo concedibile (mai `Users` né
    /// `Applications`).
    pub grants: Vec<GrantBody>,
    pub active: bool,
    /// RFC 3339.
    pub created_at: String,
    pub updated_at: String,
    pub created_by: String,
    /// Token non revocati e non scaduti.
    pub active_tokens: u32,
    pub last_used_at: Option<String>,
    /// Solo nel dettaglio.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tokens: Option<Vec<TokenBody>>,
}

impl ApplicationBody {
    fn from_view(view: ApplicationView, with_tokens: bool) -> Self {
        Self {
            id: view.id,
            name: view.name,
            description: view.description,
            grants: view.grants.into_iter().map(GrantBody::from).collect(),
            active: view.active,
            created_at: rfc3339(view.created_at),
            updated_at: rfc3339(view.updated_at),
            created_by: view.created_by,
            active_tokens: view.active_tokens,
            last_used_at: view.last_used_at.map(rfc3339),
            tokens: with_tokens.then(|| view.tokens.into_iter().map(TokenBody::from).collect()),
        }
    }
}

/// Token appena creato: la risorsa più `value`, il token intero, presente
/// solo in questa risposta.
#[derive(Serialize, ToSchema)]
pub struct CreatedTokenBody {
    #[serde(flatten)]
    pub token: TokenBody,
    /// Il token da dare all'applicazione: non sarà più visibile.
    pub value: String,
}

/// Senza il valore.
impl std::fmt::Debug for CreatedTokenBody {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CreatedTokenBody")
            .field("token", &self.token)
            .field("value", &"<omesso>")
            .finish()
    }
}

impl From<CreatedToken> for CreatedTokenBody {
    fn from(created: CreatedToken) -> Self {
        Self {
            token: created.token.into(),
            value: created.value,
        }
    }
}

/// Parametri dell'elenco delle applicazioni.
#[derive(Debug, Clone, Default, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct ApplicationListQuery {
    /// Voci per pagina: da 1 a 200, predefinito 50.
    pub limit: Option<u32>,
    /// Cursore della pagina precedente.
    pub cursor: Option<String>,
    /// Testo cercato nel nome e nella descrizione.
    pub q: Option<String>,
    pub active: Option<bool>,
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct CreateApplicationBody {
    pub name: String,
    pub description: Option<String>,
    #[serde(default)]
    pub grants: Vec<GrantBody>,
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct PatchApplicationBody {
    pub name: Option<String>,
    /// `null` toglie la descrizione.
    #[serde(default, deserialize_with = "double_option")]
    #[schema(value_type = Option<String>)]
    pub description: Option<Option<String>>,
    pub grants: Option<Vec<GrantBody>>,
    /// `false` sospende tutti i token senza revocarli.
    pub active: Option<bool>,
}

#[derive(Debug, Default, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct CreateTokenBody {
    pub label: Option<String>,
    /// RFC 3339, nel futuro; assente: nessuna scadenza.
    pub expires_at: Option<String>,
}

fn grants(list: Vec<GrantBody>) -> Vec<GrantEntry> {
    list.into_iter().map(GrantEntry::from).collect()
}

/// Corpo della creazione di un token, che può mancare del tutto. Come
/// `V1Json`: JSON sintatticamente rotto 400, dati del tipo sbagliato 422.
fn token_body_of(body: &[u8]) -> Result<CreateTokenBody, ApiError> {
    if body.iter().all(u8::is_ascii_whitespace) {
        return Ok(CreateTokenBody::default());
    }
    serde_json::from_slice::<CreateTokenBody>(body).map_err(|error| {
        let text = error.to_string();
        let field = ["label", "expires_at"]
            .into_iter()
            .find(|field| text.contains(&format!("`{field}`")))
            .unwrap_or("body");
        let status = if error.is_data() {
            StatusCode::UNPROCESSABLE_ENTITY
        } else {
            StatusCode::BAD_REQUEST
        };
        ApiError::new(
            status,
            "validation",
            format!("Il corpo della richiesta non è valido ({field})."),
        )
        .with_field(field)
    })
}

/// Scadenza RFC 3339: un valore illeggibile è `validation` su
/// `expires_at`, come una data passata (che rifiuta il servizio).
fn expires_at_of(value: Option<String>) -> Result<Option<DateTime>, ApiError> {
    value
        .map(|text| {
            DateTime::parse_rfc3339_str(text.trim()).map_err(|_| {
                ApiError::new(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "validation",
                    "La scadenza deve essere una data RFC 3339.",
                )
                .with_field("expires_at")
            })
        })
        .transpose()
}

/// Elenco delle applicazioni, in ordine di nome.
#[utoipa::path(
    get, path = "/api/v1/applications", tag = "applications",
    params(ApplicationListQuery),
    responses(
        (status = 200, body = ListResponse<ApplicationBody>),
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
    V1Query(query): V1Query<ApplicationListQuery>,
) -> Result<Json<ListResponse<ApplicationBody>>, ApiError> {
    let page = ListQuery {
        limit: query.limit,
        cursor: query.cursor,
    }
    .to_page_request()?;
    let filter = ApplicationFilter {
        q: query.q,
        active: query.active,
    };
    let page = applications::list_applications(&state, &session.ctx, filter, page).await?;
    Ok(Json(ListResponse {
        items: page
            .items
            .into_iter()
            .map(|view| ApplicationBody::from_view(view, false))
            .collect(),
        next_cursor: page.next_after.as_deref().map(super::Cursor::encode),
    }))
}

/// Crea un'applicazione attiva.
#[utoipa::path(
    post, path = "/api/v1/applications", tag = "applications",
    request_body = CreateApplicationBody,
    responses(
        (status = 201, body = ApplicationBody),
        (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 409, body = ErrorBody),
        (status = 422, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("session" = []))
)]
pub async fn create(
    State(state): State<AppState>,
    session: V1User,
    V1Json(body): V1Json<CreateApplicationBody>,
) -> Result<(StatusCode, Json<ApplicationBody>), ApiError> {
    let new = NewApplication {
        name: body.name,
        description: body.description,
        grants: grants(body.grants),
    };
    let view = applications::create_application(&state, &session.ctx, &tenant_actor(&session), new)
        .await?;
    Ok((
        StatusCode::CREATED,
        Json(ApplicationBody::from_view(view, true)),
    ))
}

/// Dettaglio di un'applicazione con i suoi token (senza valori).
#[utoipa::path(
    get, path = "/api/v1/applications/{id}", tag = "applications",
    params(("id" = String, Path, description = "Id dell'applicazione")),
    responses(
        (status = 200, body = ApplicationBody),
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
) -> Result<Json<ApplicationBody>, ApiError> {
    let view = applications::get_application(&state, &session.ctx, &id).await?;
    Ok(Json(ApplicationBody::from_view(view, true)))
}

/// Modifica nome, descrizione, permessi e stato.
#[utoipa::path(
    patch, path = "/api/v1/applications/{id}", tag = "applications",
    params(("id" = String, Path, description = "Id dell'applicazione")),
    request_body = PatchApplicationBody,
    responses(
        (status = 200, body = ApplicationBody),
        (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody),
        (status = 422, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("session" = []))
)]
pub async fn patch(
    State(state): State<AppState>,
    session: V1User,
    Path(id): Path<String>,
    V1Json(body): V1Json<PatchApplicationBody>,
) -> Result<Json<ApplicationBody>, ApiError> {
    let patch = ApplicationPatch {
        name: body.name,
        description: body.description,
        grants: body.grants.map(grants),
        active: body.active,
    };
    let view =
        applications::update_application(&state, &session.ctx, &tenant_actor(&session), &id, patch)
            .await?;
    Ok(Json(ApplicationBody::from_view(view, true)))
}

/// Cancella l'applicazione e tutti i suoi token.
#[utoipa::path(
    delete, path = "/api/v1/applications/{id}", tag = "applications",
    params(("id" = String, Path, description = "Id dell'applicazione")),
    responses(
        (status = 204, description = "Cancellata"),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("session" = []))
)]
pub async fn delete_one(
    State(state): State<AppState>,
    session: V1User,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    applications::delete_application(&state, &session.ctx, &tenant_actor(&session), &id).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Crea un token: il valore esce solo in questa risposta.
#[utoipa::path(
    post, path = "/api/v1/applications/{id}/tokens", tag = "applications",
    params(("id" = String, Path, description = "Id dell'applicazione")),
    request_body(content = CreateTokenBody, description = "Corpo facoltativo"),
    responses(
        (status = 201, body = CreatedTokenBody),
        (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody),
        (status = 422, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("session" = []))
)]
pub async fn create_token(
    State(state): State<AppState>,
    session: V1User,
    Path(id): Path<String>,
    body: axum::body::Bytes,
) -> Result<(StatusCode, Json<CreatedTokenBody>), ApiError> {
    let body = token_body_of(&body)?;
    let new = NewToken {
        label: body.label,
        expires_at: expires_at_of(body.expires_at)?,
    };
    let created =
        applications::create_token(&state, &session.ctx, &tenant_actor(&session), &id, new).await?;
    Ok((StatusCode::CREATED, Json(created.into())))
}

/// Revoca un token; un token già revocato resta com'è.
#[utoipa::path(
    delete, path = "/api/v1/applications/{id}/tokens/{token_id}", tag = "applications",
    params(
        ("id" = String, Path, description = "Id dell'applicazione"),
        ("token_id" = String, Path, description = "Id del token"),
    ),
    responses(
        (status = 204, description = "Revocato"),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("session" = []))
)]
pub async fn revoke_token(
    State(state): State<AppState>,
    session: V1User,
    Path((id, token_id)): Path<(String, String)>,
) -> Result<StatusCode, ApiError> {
    applications::revoke_token(
        &state,
        &session.ctx,
        &tenant_actor(&session),
        &id,
        &token_id,
    )
    .await?;
    Ok(StatusCode::NO_CONTENT)
}
