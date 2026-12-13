//! Classi di servizio nella v1 (Fase 4, pezzo 7a, spec §12). Le rotte stanno
//! in [`ROUTES`], montate da [`super::all_routes`]; ogni rotta ha la guardia
//! [`super::v1_permission`], la sua `PermissionDeclaration` (con `declare!`,
//! definita in `api_v1/mod.rs` prima dei moduli) e il suo `#[utoipa::path]`
//! in [`Doc`], unito da [`super::openapi`].
//!
//! Elenchi: `super::page::paginate` per `name`.
//!
//! Gli handler sono sottili: regole e scritture sono del servizio del
//! pannello (`services::classes`); qui si leggono i corpi, si scrive l'audit
//! della v1 dopo il servizio (`services::config_audit`) e si dà la risorsa
//! (`ClassInfo` del servizio, senza la data d'archivio).

use super::error::ErrorBody;
use super::extract::{V1Json, V1Query, V1Tenant};
use super::page::{ListQuery, ListResponse, paginate};
use super::users::double_option;
use super::{ApiError, V1Route, v1_permission};
use crate::services::ServiceError;
use crate::services::classes::{self as service, ClassInfo, ClassPatch, NewClass};
use crate::services::config_audit::{self, ConfigAction};
use crate::tenant::AppState;
use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{delete, get, patch, post};
use serde::Deserialize;
use utoipa::{IntoParams, OpenApi, ToSchema};
use yggdrasil_acl::{Level, Module};

/// Rotte del modulo.
pub const ROUTES: &[V1Route] = &[
    V1Route {
        method: "GET",
        path: "/api/v1/classes-of-service",
        handler: || get(list).route_layer(v1_permission(Module::Routes, Level::Elenco)),
    },
    V1Route {
        method: "POST",
        path: "/api/v1/classes-of-service",
        handler: || post(create).route_layer(v1_permission(Module::Routes, Level::Scrittura)),
    },
    V1Route {
        method: "GET",
        path: "/api/v1/classes-of-service/{name}",
        handler: || get(get_one).route_layer(v1_permission(Module::Routes, Level::Elenco)),
    },
    V1Route {
        method: "PATCH",
        path: "/api/v1/classes-of-service/{name}",
        handler: || patch(patch_one).route_layer(v1_permission(Module::Routes, Level::Scrittura)),
    },
    V1Route {
        method: "DELETE",
        path: "/api/v1/classes-of-service/{name}",
        handler: || delete(delete_one).route_layer(v1_permission(Module::Routes, Level::Scrittura)),
    },
];

declare!(
    Routes,
    Elenco,
    "api_v1.classes_of_service.list",
    "GET /api/v1/classes-of-service"
);
declare!(
    Routes,
    Scrittura,
    "api_v1.classes_of_service.create",
    "POST /api/v1/classes-of-service"
);
declare!(
    Routes,
    Elenco,
    "api_v1.classes_of_service.read",
    "GET /api/v1/classes-of-service/{name}"
);
declare!(
    Routes,
    Scrittura,
    "api_v1.classes_of_service.update",
    "PATCH /api/v1/classes-of-service/{name}"
);
declare!(
    Routes,
    Scrittura,
    "api_v1.classes_of_service.delete",
    "DELETE /api/v1/classes-of-service/{name}"
);

/// Documento OpenAPI del modulo.
#[derive(OpenApi)]
#[openapi(
    paths(list, create, get_one, patch_one, delete_one),
    components(schemas(ClassInfo, NewClassBody, ClassPatchBody))
)]
pub struct Doc;

// --- Corpi e query ---

/// Nuova classe.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct NewClassBody {
    pub name: String,
    /// Facoltativa; vuota equivale ad assente.
    pub description: Option<String>,
    /// Nomi di rotte in uscita esistenti; assente: nessuna.
    #[serde(default)]
    pub allowed_routes: Vec<String>,
}

/// Corpo del `PATCH`: almeno un campo; assente resta, `null` toglie.
#[derive(Debug, Default, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ClassPatchBody {
    /// `null` (o vuota) toglie la descrizione.
    #[serde(default, deserialize_with = "double_option")]
    #[schema(value_type = Option<String>)]
    pub description: Option<Option<String>>,
    /// Sostituisce l'elenco intero; `[]` = nessuna rotta.
    pub allowed_routes: Option<Vec<String>>,
}

/// Query dell'elenco delle classi.
#[derive(Debug, Clone, Default, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct ClassListQuery {
    /// Voci per pagina: da 1 a 200, predefinito 50.
    pub limit: Option<u32>,
    /// Cursore della pagina precedente (`next_cursor`).
    pub cursor: Option<String>,
    /// Sottostringa del nome o della descrizione, senza distinguere
    /// maiuscole.
    pub q: Option<String>,
}

/// `NotFound` del servizio con il messaggio della classe.
fn class_not_found(error: ServiceError) -> ApiError {
    match error {
        ServiceError::NotFound => ApiError::new(
            StatusCode::NOT_FOUND,
            "not_found",
            "La classe di servizio non esiste.",
        ),
        error => error.into(),
    }
}

// --- Handler ---

/// Classi del tenant, per nome.
#[utoipa::path(
    get, path = "/api/v1/classes-of-service", tag = "classes-of-service",
    params(ClassListQuery),
    responses(
        (status = 200, body = ListResponse<ClassInfo>),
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
    V1Query(query): V1Query<ClassListQuery>,
) -> Result<Json<ListResponse<ClassInfo>>, ApiError> {
    let needle = query.q.as_deref().map(str::to_lowercase);
    let mut items: Vec<ClassInfo> = service::list(&state, &session.ctx)
        .await?
        .into_iter()
        .filter(|class| {
            needle.as_deref().is_none_or(|needle| {
                class.name.to_lowercase().contains(needle)
                    || class
                        .description
                        .as_deref()
                        .is_some_and(|text| text.to_lowercase().contains(needle))
            })
        })
        .collect();
    items.sort_by(|a, b| a.name.cmp(&b.name));
    let page = ListQuery {
        limit: query.limit,
        cursor: query.cursor,
    };
    Ok(Json(paginate(items, |item| item.name.clone(), page)?))
}

/// Crea una classe: 201 con la classe.
#[utoipa::path(
    post, path = "/api/v1/classes-of-service", tag = "classes-of-service",
    request_body = NewClassBody,
    responses(
        (status = 201, body = ClassInfo),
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
    V1Json(body): V1Json<NewClassBody>,
) -> Result<(StatusCode, Json<ClassInfo>), ApiError> {
    let input = NewClass {
        name: body.name,
        description: body.description,
        allowed_routes: body.allowed_routes,
    };
    let created = service::create(&state, &session.ctx, input).await?;
    config_audit::record(
        &session.ctx,
        &session.caller.audit_name(),
        ConfigAction::ClassOfServiceCreate,
        &created.name,
    )
    .await;
    Ok((StatusCode::CREATED, Json(created)))
}

/// Dettaglio della classe.
#[utoipa::path(
    get, path = "/api/v1/classes-of-service/{name}", tag = "classes-of-service",
    params(("name" = String, Path, description = "Nome della classe")),
    responses(
        (status = 200, body = ClassInfo),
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
) -> Result<Json<ClassInfo>, ApiError> {
    Ok(Json(
        service::get(&state, &session.ctx, &name)
            .await
            .map_err(class_not_found)?,
    ))
}

/// Modifica la classe: solo i campi presenti, validati prima di scrivere,
/// una rigenerazione.
#[utoipa::path(
    patch, path = "/api/v1/classes-of-service/{name}", tag = "classes-of-service",
    params(("name" = String, Path, description = "Nome della classe")),
    request_body = ClassPatchBody,
    responses(
        (status = 200, body = ClassInfo),
        (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 422, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn patch_one(
    State(state): State<AppState>,
    session: V1Tenant,
    Path(name): Path<String>,
    V1Json(body): V1Json<ClassPatchBody>,
) -> Result<Json<ClassInfo>, ApiError> {
    let changes = ClassPatch {
        description: body.description,
        allowed_routes: body.allowed_routes,
    };
    if changes.is_empty() {
        return Err(ApiError::invalid_field(
            "body",
            "Indica almeno un campo da cambiare.",
        ));
    }
    let info = service::patch(&state, &session.ctx, &name, changes)
        .await
        .map_err(class_not_found)?;
    config_audit::record(
        &session.ctx,
        &session.caller.audit_name(),
        ConfigAction::ClassOfServiceUpdate,
        &name,
    )
    .await;
    Ok(Json(info))
}

/// Cancella la classe; 409 `in_use` con `users` se un interno la usa o è la
/// classe per le uscite esterne di qualcosa.
#[utoipa::path(
    delete, path = "/api/v1/classes-of-service/{name}", tag = "classes-of-service",
    params(("name" = String, Path, description = "Nome della classe")),
    responses(
        (status = 204, description = "Classe cancellata"),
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
        .map_err(class_not_found)?;
    config_audit::record(
        &session.ctx,
        &session.caller.audit_name(),
        ConfigAction::ClassOfServiceDelete,
        &name,
    )
    .await;
    Ok(StatusCode::NO_CONTENT)
}
