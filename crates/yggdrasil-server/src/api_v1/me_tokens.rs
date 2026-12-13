//! Token personali dell'utente nella v1 (Fase 4, pezzo 10, spec §8, §12): le
//! quattro rotte `me/tokens` stanno in [`ROUTES`], montate da
//! [`super::all_routes`]; il `Doc` è unito da [`super::openapi`]. Solo la
//! sessione ([`V1User`]): un token personale riceve 403 `session_required`
//! (403 `forbidden` dalla guardia sul `POST`, perché il suo livello su
//! `PersonalTokens` è sempre `Nessuno`). I corpi stanno in
//! [`super::personal_tokens`].

use super::error::ErrorBody;
use super::extract::{V1Json, V1Query, V1User};
use super::page::ListResponse;
use super::personal_tokens::{
    NewPersonalTokenBody, PersonalGrantBody, PersonalTokenBody, PersonalTokenCreated,
    PersonalTokenDetailBody, list_response, page_of,
};
use super::users::tenant_actor;
use super::{ApiError, V1Route, v1_permission};
use crate::services::ServiceError;
use crate::services::personal_tokens::{self as service, NewPersonalToken};
use crate::tenant::AppState;
use axum::Json;
use axum::extract::{Path, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use mongodb::bson::DateTime;
use serde::Deserialize;
use utoipa::{IntoParams, OpenApi};
use yggdrasil_acl::{GrantEntry, Level, Module};

/// Rotte del modulo.
pub const ROUTES: &[V1Route] = &[
    V1Route {
        method: "GET",
        path: "/api/v1/me/tokens",
        handler: || get(list),
    },
    V1Route {
        method: "POST",
        path: "/api/v1/me/tokens",
        handler: || {
            post(create).route_layer(v1_permission(Module::PersonalTokens, Level::Scrittura))
        },
    },
    V1Route {
        method: "GET",
        path: "/api/v1/me/tokens/{id}",
        handler: || get(get_one),
    },
    V1Route {
        method: "DELETE",
        path: "/api/v1/me/tokens/{id}",
        handler: || delete(revoke),
    },
];

declare!(
    PersonalTokens,
    Scrittura,
    "api_v1.me.tokens.create",
    "POST /api/v1/me/tokens"
);

macro_rules! self_route {
    ($route:literal, $reason:literal) => {
        inventory::submit! {
            yggdrasil_acl::SelfRoute {
                route: $route,
                reason: concat!("solo la sessione dell'utente, sui propri token: ", $reason),
            }
        }
    };
}

self_route!("GET /api/v1/me/tokens", "elenca i propri token personali");
self_route!(
    "GET /api/v1/me/tokens/{id}",
    "legge un proprio token personale"
);
self_route!(
    "DELETE /api/v1/me/tokens/{id}",
    "revoca un proprio token personale"
);

/// Documento OpenAPI del modulo.
#[derive(OpenApi)]
#[openapi(
    paths(list, create, get_one, revoke),
    components(schemas(
        PersonalTokenBody,
        PersonalTokenDetailBody,
        PersonalTokenCreated,
        NewPersonalTokenBody,
        PersonalGrantBody,
    ))
)]
pub struct Doc;

/// Parametri dell'elenco dei propri token.
#[derive(Debug, Clone, Default, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct MeTokenListQuery {
    /// Voci per pagina: da 1 a 200, predefinito 50.
    pub limit: Option<u32>,
    /// Cursore della pagina precedente.
    pub cursor: Option<String>,
    /// `active`, `expired` o `revoked`.
    pub status: Option<String>,
}

/// Una voce di `grants` letta da stringhe: un nome di modulo o di livello
/// sconosciuto è 422 su `grants`, con un testo nostro.
fn grant_of(body: PersonalGrantBody) -> Result<GrantEntry, ApiError> {
    fn parse<T: serde::de::DeserializeOwned>(text: String) -> Option<T> {
        serde_json::from_value(serde_json::Value::String(text)).ok()
    }
    let module = parse::<Module>(body.module).ok_or_else(|| {
        ApiError::invalid_field(
            "grants",
            "Modulo sconosciuto: vedi /api/v1/permissions/modules.",
        )
    })?;
    let level = parse::<Level>(body.level).ok_or_else(|| {
        ApiError::invalid_field(
            "grants",
            "Livello sconosciuto: Nessuno, Elenco, Lettura o Scrittura.",
        )
    })?;
    Ok(GrantEntry { module, level })
}

/// Scadenza RFC 3339: un valore illeggibile è 422 su `expires_at`, come una
/// data passata o troppo lontana (che giudica il servizio).
fn expires_at_of(text: &str) -> Result<DateTime, ApiError> {
    DateTime::parse_rfc3339_str(text.trim()).map_err(|_| {
        ApiError::invalid_field("expires_at", "La scadenza deve essere una data RFC 3339.")
    })
}

/// I propri token, dal più recente.
#[utoipa::path(
    get, path = "/api/v1/me/tokens", tag = "me",
    params(MeTokenListQuery),
    responses(
        (status = 200, body = ListResponse<PersonalTokenBody>),
        (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 422, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("session" = []))
)]
pub async fn list(
    State(state): State<AppState>,
    session: V1User,
    V1Query(query): V1Query<MeTokenListQuery>,
) -> Result<Json<ListResponse<PersonalTokenBody>>, ApiError> {
    let page = page_of(query.limit, query.cursor)?;
    let page = service::list_own(
        &state,
        &session.ctx,
        &session.principal.user_id,
        query.status,
        page,
    )
    .await?;
    Ok(Json(list_response(page)))
}

/// Crea un token personale: il valore esce solo in questa risposta.
#[utoipa::path(
    post, path = "/api/v1/me/tokens", tag = "me",
    request_body = NewPersonalTokenBody,
    responses(
        (status = 201, body = PersonalTokenCreated,
            headers(("Location" = String, description = "Percorso del token"))),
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
    V1Json(body): V1Json<NewPersonalTokenBody>,
) -> Result<Response, ApiError> {
    let actor = tenant_actor(&session);
    // Il permesso proprio viene prima del corpo (403 prima di 422, spec §8.4).
    if !service::can_create(&actor) {
        return Err(ServiceError::Forbidden.into());
    }
    let expires_at = expires_at_of(&body.expires_at)?;
    let grants = body
        .grants
        .map(|grants| {
            grants
                .into_iter()
                .map(grant_of)
                .collect::<Result<Vec<_>, _>>()
        })
        .transpose()?;
    let new = NewPersonalToken {
        label: body.label,
        expires_at,
        grants,
        me_access: body.me_access.unwrap_or(true),
    };
    let created = service::create_token(&state, &session.ctx, &actor, new).await?;
    let location = format!("/api/v1/me/tokens/{}", created.token.id);
    let mut response = (
        StatusCode::CREATED,
        Json(PersonalTokenCreated::from(created)),
    )
        .into_response();
    if let Ok(value) = HeaderValue::from_str(&location) {
        response.headers_mut().insert(header::LOCATION, value);
    }
    Ok(response)
}

/// Dettaglio di un proprio token: se funzionerebbe adesso e i permessi
/// effettivi.
#[utoipa::path(
    get, path = "/api/v1/me/tokens/{id}", tag = "me",
    params(("id" = String, Path, description = "Id del token")),
    responses(
        (status = 200, body = PersonalTokenDetailBody),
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
) -> Result<Json<PersonalTokenDetailBody>, ApiError> {
    let detail = service::get_own(&state, &session.ctx, &session.principal.user_id, &id).await?;
    Ok(Json(detail.into()))
}

/// Revoca un proprio token; un token già revocato resta com'è.
#[utoipa::path(
    delete, path = "/api/v1/me/tokens/{id}", tag = "me",
    params(("id" = String, Path, description = "Id del token")),
    responses(
        (status = 204, description = "Revocato"),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("session" = []))
)]
pub async fn revoke(
    State(state): State<AppState>,
    session: V1User,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    service::revoke_own(&state, &session.ctx, &tenant_actor(&session), &id).await?;
    Ok(StatusCode::NO_CONTENT)
}
