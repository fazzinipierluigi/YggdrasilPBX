//! IVR (`Ivr`) nella v1 (Fase 4, pezzo 7b, spec §8). Le rotte stanno in [`ROUTES`],
//! montate da [`super::all_routes`]; ogni rotta ha la guardia [`super::v1_permission`], la
//! sua `PermissionDeclaration` (con `declare!`) e il suo `#[utoipa::path]` in [`Doc`],
//! unito da [`super::openapi`].
//!
//! Elenchi: `super::page::paginate` per `name`. Il `PATCH` sostituisce il `PUT` di oggi:
//! solo i campi presenti, l'IVR intero validato dal dominio prima di scrivere
//! (`services::ivrs::patch`).

use super::error::ErrorBody;
use super::extract::{V1Json, V1Query, V1Tenant};
use super::page::{ListQuery, ListResponse, paginate};
use super::users::double_option;
use super::{ApiError, V1Route, v1_permission};
use crate::services::ServiceError;
use crate::services::config_audit::{self, ConfigAction};
use crate::services::ivrs::{self as service, IvrInfo, IvrInput, IvrPatch};
use crate::tenant::AppState;
use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{delete, get, patch, post};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use utoipa::{IntoParams, OpenApi, ToSchema};
use yggdrasil_acl::{Level, Module};
use yggdrasil_telephony::route::Destination;

/// Rotte del modulo.
pub const ROUTES: &[V1Route] = &[
    V1Route {
        method: "GET",
        path: "/api/v1/ivrs",
        handler: || get(list).route_layer(v1_permission(Module::Ivr, Level::Elenco)),
    },
    V1Route {
        method: "POST",
        path: "/api/v1/ivrs",
        handler: || post(create).route_layer(v1_permission(Module::Ivr, Level::Scrittura)),
    },
    V1Route {
        method: "GET",
        path: "/api/v1/ivrs/{name}",
        handler: || get(get_one).route_layer(v1_permission(Module::Ivr, Level::Elenco)),
    },
    V1Route {
        method: "PATCH",
        path: "/api/v1/ivrs/{name}",
        handler: || patch(patch_one).route_layer(v1_permission(Module::Ivr, Level::Scrittura)),
    },
    V1Route {
        method: "DELETE",
        path: "/api/v1/ivrs/{name}",
        handler: || delete(delete_one).route_layer(v1_permission(Module::Ivr, Level::Scrittura)),
    },
];

declare!(Ivr, Elenco, "api_v1.ivrs.list", "GET /api/v1/ivrs");
declare!(Ivr, Scrittura, "api_v1.ivrs.create", "POST /api/v1/ivrs");
declare!(Ivr, Elenco, "api_v1.ivrs.read", "GET /api/v1/ivrs/{name}");
declare!(
    Ivr,
    Scrittura,
    "api_v1.ivrs.update",
    "PATCH /api/v1/ivrs/{name}"
);
declare!(
    Ivr,
    Scrittura,
    "api_v1.ivrs.delete",
    "DELETE /api/v1/ivrs/{name}"
);

/// Documento OpenAPI del modulo.
#[derive(OpenApi)]
#[openapi(
    paths(list, create, get_one, patch_one, delete_one),
    components(schemas(IvrView, NewIvrBody, IvrPatchBody))
)]
pub struct Doc;

// --- Risorsa, corpi e query ---

/// IVR del tenant.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct IvrView {
    pub name: String,
    /// Numero interno facoltativo.
    pub number: Option<String>,
    /// Audio d'apertura della libreria.
    pub greeting: String,
    /// Tasto → destinazione.
    pub options: BTreeMap<String, Destination>,
    pub timeout_s: u8,
    pub timeout_repeats: u8,
    /// Destinazione «nessuna scelta».
    pub no_input: Destination,
    /// Audio per l'opzione non valida; assente: quello di sistema.
    pub invalid_sound: Option<String>,
    pub invalid_attempts: u8,
    /// Destinazione «non valida».
    pub invalid: Destination,
    /// Chi chiama può comporre il numero di un interno.
    pub direct_dial: bool,
    /// Classe per le uscite esterne.
    pub external_class: Option<String>,
}

impl From<IvrInfo> for IvrView {
    fn from(info: IvrInfo) -> Self {
        Self {
            name: info.name,
            number: info.number,
            greeting: info.greeting,
            options: info.options,
            timeout_s: info.timeout_s,
            timeout_repeats: info.timeout_repeats,
            no_input: info.no_input,
            invalid_sound: info.invalid_sound,
            invalid_attempts: info.invalid_attempts,
            invalid: info.invalid,
            direct_dial: info.direct_dial,
            external_class: info.external_class,
        }
    }
}

/// Nuovo IVR: obbligatori `name`, `greeting`, `no_input` e `invalid`; gli
/// altri con i predefiniti del dominio.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct NewIvrBody {
    pub name: String,
    pub number: Option<String>,
    pub greeting: String,
    #[serde(default)]
    pub options: BTreeMap<String, Destination>,
    pub timeout_s: Option<u8>,
    pub timeout_repeats: Option<u8>,
    pub no_input: Destination,
    pub invalid_sound: Option<String>,
    pub invalid_attempts: Option<u8>,
    pub invalid: Destination,
    #[serde(default)]
    pub direct_dial: bool,
    pub external_class: Option<String>,
}

/// Corpo del `PATCH`: almeno un campo; assente resta; `null` toglie
/// `number`, `invalid_sound` ed `external_class`; `options` sostituisce la
/// mappa intera.
#[derive(Debug, Default, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct IvrPatchBody {
    #[serde(default, deserialize_with = "double_option")]
    #[schema(value_type = Option<String>)]
    pub number: Option<Option<String>>,
    pub greeting: Option<String>,
    pub options: Option<BTreeMap<String, Destination>>,
    pub timeout_s: Option<u8>,
    pub timeout_repeats: Option<u8>,
    pub no_input: Option<Destination>,
    #[serde(default, deserialize_with = "double_option")]
    #[schema(value_type = Option<String>)]
    pub invalid_sound: Option<Option<String>>,
    pub invalid_attempts: Option<u8>,
    pub invalid: Option<Destination>,
    pub direct_dial: Option<bool>,
    #[serde(default, deserialize_with = "double_option")]
    #[schema(value_type = Option<String>)]
    pub external_class: Option<Option<String>>,
}

/// Query dell'elenco degli IVR.
#[derive(Debug, Clone, Default, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct IvrListQuery {
    /// Voci per pagina: da 1 a 200, predefinito 50.
    pub limit: Option<u32>,
    /// Cursore della pagina precedente (`next_cursor`).
    pub cursor: Option<String>,
    /// Sottostringa del nome o del numero, senza distinguere maiuscole.
    pub q: Option<String>,
}

/// `NotFound` del servizio con il messaggio dell'IVR.
fn ivr_not_found(error: ServiceError) -> ApiError {
    match error {
        ServiceError::NotFound => {
            ApiError::new(StatusCode::NOT_FOUND, "not_found", "L'IVR non esiste.")
        }
        error => error.into(),
    }
}

// --- Handler ---

/// IVR del tenant, per nome.
#[utoipa::path(
    get, path = "/api/v1/ivrs", tag = "ivrs",
    params(IvrListQuery),
    responses(
        (status = 200, body = ListResponse<IvrView>),
        (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn list(
    State(state): State<AppState>,
    session: V1Tenant,
    V1Query(query): V1Query<IvrListQuery>,
) -> Result<Json<ListResponse<IvrView>>, ApiError> {
    let needle = query.q.as_deref().map(str::to_lowercase);
    let mut items: Vec<IvrView> = service::list(&state, &session.ctx)
        .await?
        .into_iter()
        .filter(|ivr| {
            needle.as_deref().is_none_or(|needle| {
                ivr.name.to_lowercase().contains(needle)
                    || ivr
                        .number
                        .as_deref()
                        .is_some_and(|number| number.contains(needle))
            })
        })
        .map(IvrView::from)
        .collect();
    items.sort_by(|a, b| a.name.cmp(&b.name));
    let page = ListQuery {
        limit: query.limit,
        cursor: query.cursor,
    };
    Ok(Json(paginate(items, |item| item.name.clone(), page)?))
}

/// Crea un IVR: 201 con l'IVR.
#[utoipa::path(
    post, path = "/api/v1/ivrs", tag = "ivrs",
    request_body = NewIvrBody,
    responses(
        (status = 201, body = IvrView),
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
    V1Json(body): V1Json<NewIvrBody>,
) -> Result<(StatusCode, Json<IvrView>), ApiError> {
    let input = IvrInput {
        number: body.number,
        greeting: body.greeting,
        options: body.options,
        timeout_s: body.timeout_s,
        timeout_repeats: body.timeout_repeats,
        no_input: body.no_input,
        invalid_sound: body.invalid_sound,
        invalid_attempts: body.invalid_attempts,
        invalid: body.invalid,
        direct_dial: body.direct_dial,
        external_class: body.external_class,
    };
    let created = service::create(&state, &session.ctx, &body.name, input).await?;
    config_audit::record(
        &session.ctx,
        &session.caller.audit_name(),
        ConfigAction::IvrCreate,
        &created.name,
    )
    .await;
    Ok((StatusCode::CREATED, Json(created.into())))
}

/// Dettaglio dell'IVR.
#[utoipa::path(
    get, path = "/api/v1/ivrs/{name}", tag = "ivrs",
    params(("name" = String, Path, description = "Nome dell'IVR")),
    responses(
        (status = 200, body = IvrView),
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
) -> Result<Json<IvrView>, ApiError> {
    let info = service::get(&state, &session.ctx, &name)
        .await
        .map_err(ivr_not_found)?;
    Ok(Json(info.into()))
}

/// Modifica l'IVR: solo i campi presenti, validati prima di scrivere, una
/// rigenerazione.
#[utoipa::path(
    patch, path = "/api/v1/ivrs/{name}", tag = "ivrs",
    params(("name" = String, Path, description = "Nome dell'IVR")),
    request_body = IvrPatchBody,
    responses(
        (status = 200, body = IvrView),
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
    V1Json(body): V1Json<IvrPatchBody>,
) -> Result<Json<IvrView>, ApiError> {
    let changes = IvrPatch {
        number: body.number,
        greeting: body.greeting,
        options: body.options,
        timeout_s: body.timeout_s,
        timeout_repeats: body.timeout_repeats,
        no_input: body.no_input,
        invalid_sound: body.invalid_sound,
        invalid_attempts: body.invalid_attempts,
        invalid: body.invalid,
        direct_dial: body.direct_dial,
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
        .map_err(ivr_not_found)?;
    config_audit::record(
        &session.ctx,
        &session.caller.audit_name(),
        ConfigAction::IvrUpdate,
        &name,
    )
    .await;
    Ok(Json(info.into()))
}

/// Cancella l'IVR; 409 `in_use` con `users` se rotte o altre applicazioni
/// lo usano.
#[utoipa::path(
    delete, path = "/api/v1/ivrs/{name}", tag = "ivrs",
    params(("name" = String, Path, description = "Nome dell'IVR")),
    responses(
        (status = 204, description = "IVR cancellato"),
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
        .map_err(ivr_not_found)?;
    config_audit::record(
        &session.ctx,
        &session.caller.audit_name(),
        ConfigAction::IvrDelete,
        &name,
    )
    .await;
    Ok(StatusCode::NO_CONTENT)
}
