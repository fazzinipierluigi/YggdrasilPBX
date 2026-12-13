//! Parcheggio (`Parking`) nella v1 (Fase 4, pezzo 7b, spec §11). Le rotte
//! stanno in [`ROUTES`], montate da [`super::all_routes`]; ogni rotta ha la
//! guardia [`super::v1_permission`], la sua `PermissionDeclaration` (con
//! `declare!`) e il suo `#[utoipa::path]` in [`Doc`], unito da
//! [`super::openapi`].
//!
//! Elenco: `super::page::paginate` per `name`. Gli handler sono sottili:
//! regole, numeri, destinazioni e slot occupati sono del servizio del
//! pannello (`services::parking`); qui si leggono corpi e query, si scrive
//! l'audit della v1 dopo il servizio (`services::config_audit`) e si dà la
//! risorsa v1 ([`ParkingLotView`], senza l'`_id` d'archivio).

use super::error::ErrorBody;
use super::extract::{V1Json, V1Query, V1Tenant};
use super::page::{ListQuery, ListResponse, paginate};
use super::users::double_option;
use super::{ApiError, V1Route, v1_permission};
use crate::services::ServiceError;
use crate::services::config_audit::{self, ConfigAction};
use crate::services::parking::{
    self as service, LiveSlot, ParkingLive, ParkingLotInput, ParkingLotPatch,
};
use crate::tenant::AppState;
use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{delete, get, patch, post};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, OpenApi, ToSchema};
use yggdrasil_acl::{Level, Module};
use yggdrasil_telephony::parking::{ParkState, ParkTimeout, ParkingLot};
use yggdrasil_telephony::route::Destination;

/// Rotte del modulo.
pub const ROUTES: &[V1Route] = &[
    V1Route {
        method: "GET",
        path: "/api/v1/parking-lots",
        handler: || get(list).route_layer(v1_permission(Module::Parking, Level::Elenco)),
    },
    V1Route {
        method: "POST",
        path: "/api/v1/parking-lots",
        handler: || post(create).route_layer(v1_permission(Module::Parking, Level::Scrittura)),
    },
    V1Route {
        method: "GET",
        path: "/api/v1/parking-lots/{name}",
        handler: || get(get_one).route_layer(v1_permission(Module::Parking, Level::Elenco)),
    },
    V1Route {
        method: "GET",
        path: "/api/v1/parking-lots/{name}/live",
        handler: || get(live).route_layer(v1_permission(Module::Parking, Level::Elenco)),
    },
    V1Route {
        method: "PATCH",
        path: "/api/v1/parking-lots/{name}",
        handler: || patch(patch_one).route_layer(v1_permission(Module::Parking, Level::Scrittura)),
    },
    V1Route {
        method: "DELETE",
        path: "/api/v1/parking-lots/{name}",
        handler: || {
            delete(delete_one).route_layer(v1_permission(Module::Parking, Level::Scrittura))
        },
    },
];

declare!(
    Parking,
    Elenco,
    "api_v1.parking_lots.list",
    "GET /api/v1/parking-lots"
);
declare!(
    Parking,
    Scrittura,
    "api_v1.parking_lots.create",
    "POST /api/v1/parking-lots"
);
declare!(
    Parking,
    Elenco,
    "api_v1.parking_lots.read",
    "GET /api/v1/parking-lots/{name}"
);
declare!(
    Parking,
    Elenco,
    "api_v1.parking_lots.live",
    "GET /api/v1/parking-lots/{name}/live"
);
declare!(
    Parking,
    Scrittura,
    "api_v1.parking_lots.update",
    "PATCH /api/v1/parking-lots/{name}"
);
declare!(
    Parking,
    Scrittura,
    "api_v1.parking_lots.delete",
    "DELETE /api/v1/parking-lots/{name}"
);

/// Documento OpenAPI del modulo.
#[derive(OpenApi)]
#[openapi(
    paths(list, create, get_one, live, patch_one, delete_one),
    components(schemas(
        ParkingLotView,
        NewParkingLotBody,
        ParkingLotPatchBody,
        ParkingLive,
        LiveSlot,
        ParkState,
        ParkTimeout,
    ))
)]
pub struct Doc;

// --- Corpi, query e risposte ---

/// Lotto di parcheggio della v1: mai l'`_id` d'archivio.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct ParkingLotView {
    pub name: String,
    /// Numero del lotto: parcheggia sul primo slot libero.
    pub number: String,
    pub first_slot: u32,
    pub slot_count: u8,
    /// Secondi prima che la chiamata parcheggiata scada.
    pub timeout_s: u32,
    pub on_timeout: ParkTimeout,
    /// Destinazione di riserva: lotto pieno o chi ha parcheggiato non
    /// risponde.
    pub fallback: Destination,
    pub music_class: Option<String>,
    /// Annuncia a chi parcheggia il numero dello slot.
    pub announce_slot: bool,
}

impl From<ParkingLot> for ParkingLotView {
    fn from(lot: ParkingLot) -> Self {
        Self {
            name: lot.name,
            number: lot.number,
            first_slot: lot.first_slot,
            slot_count: lot.slot_count,
            timeout_s: lot.timeout_s,
            on_timeout: lot.on_timeout,
            fallback: lot.fallback,
            music_class: lot.music_class,
            announce_slot: lot.announce_slot,
        }
    }
}

/// Nuovo lotto: i campi assenti prendono i predefiniti (120 s, ritorno a chi
/// ha parcheggiato, annuncio dello slot).
#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct NewParkingLotBody {
    pub name: String,
    pub number: String,
    pub first_slot: u32,
    pub slot_count: u8,
    pub timeout_s: Option<u32>,
    #[serde(default)]
    pub on_timeout: ParkTimeout,
    pub fallback: Destination,
    /// Vuota equivale ad assente.
    pub music_class: Option<String>,
    pub announce_slot: Option<bool>,
}

/// Corpo del `PATCH`: almeno un campo; assente resta, `null` toglie.
#[derive(Debug, Default, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ParkingLotPatchBody {
    pub number: Option<String>,
    pub first_slot: Option<u32>,
    /// Togliere slot occupati è 409 `in_use` con gli slot (`slot N`).
    pub slot_count: Option<u8>,
    pub timeout_s: Option<u32>,
    pub on_timeout: Option<ParkTimeout>,
    pub fallback: Option<Destination>,
    /// `null` (o vuota) toglie la classe di musica d'attesa.
    #[serde(default, deserialize_with = "double_option")]
    #[schema(value_type = Option<String>)]
    pub music_class: Option<Option<String>>,
    pub announce_slot: Option<bool>,
}

/// Query dell'elenco dei lotti.
#[derive(Debug, Clone, Default, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct ParkingListQuery {
    /// Voci per pagina: da 1 a 200, predefinito 50.
    pub limit: Option<u32>,
    /// Cursore della pagina precedente (`next_cursor`).
    pub cursor: Option<String>,
    /// Sottostringa del nome o del numero, senza distinguere maiuscole.
    pub q: Option<String>,
}

/// `NotFound` del servizio con il messaggio del lotto.
fn lot_not_found(error: ServiceError) -> ApiError {
    match error {
        ServiceError::NotFound => ApiError::new(
            StatusCode::NOT_FOUND,
            "not_found",
            "Il lotto di parcheggio non esiste.",
        ),
        error => error.into(),
    }
}

/// Errore di una scrittura del lotto: come [`lot_not_found`], con il campo
/// giusto per i valori non validi. Il servizio del pannello mette su
/// `number` ogni errore di formato del dominio; qui si riconosce il campo
/// dal messaggio del dominio (`slot da …` per il primo slot, `slot N` per
/// il numero di slot, `timeout …`) o dal valore citato (`'valore': …`) del
/// numero o della classe di musica mandati nel corpo.
fn lot_write_error(
    error: ServiceError,
    number: Option<&str>,
    music_class: Option<&str>,
) -> ApiError {
    let quotes = |value: Option<&str>, message: &str| {
        value.is_some_and(|value| message.starts_with(&format!("'{value}'")))
    };
    match error {
        ServiceError::Invalid {
            field: "number",
            message,
        } => {
            let field = if message.starts_with("slot da ") {
                "first_slot"
            } else if message.starts_with("slot ") {
                "slot_count"
            } else if message.starts_with("timeout") {
                "timeout_s"
            } else if quotes(number, &message) {
                "number"
            } else if quotes(music_class, &message) {
                "music_class"
            } else {
                "number"
            };
            ServiceError::Invalid { field, message }.into()
        }
        error => lot_not_found(error),
    }
}

// --- Handler ---

/// Lotti del tenant, per nome.
#[utoipa::path(
    get, path = "/api/v1/parking-lots", tag = "parking",
    params(ParkingListQuery),
    responses(
        (status = 200, body = ListResponse<ParkingLotView>),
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
    V1Query(query): V1Query<ParkingListQuery>,
) -> Result<Json<ListResponse<ParkingLotView>>, ApiError> {
    let needle = query.q.as_deref().map(str::to_lowercase);
    let mut items: Vec<ParkingLotView> = service::list(&state, &session.ctx)
        .await?
        .into_iter()
        .filter(|lot| {
            needle.as_deref().is_none_or(|needle| {
                lot.name.to_lowercase().contains(needle) || lot.number.contains(needle)
            })
        })
        .map(ParkingLotView::from)
        .collect();
    items.sort_by(|a, b| a.name.cmp(&b.name));
    let page = ListQuery {
        limit: query.limit,
        cursor: query.cursor,
    };
    Ok(Json(paginate(items, |item| item.name.clone(), page)?))
}

/// Crea un lotto: 201 con il lotto.
#[utoipa::path(
    post, path = "/api/v1/parking-lots", tag = "parking",
    request_body = NewParkingLotBody,
    responses(
        (status = 201, body = ParkingLotView),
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
    V1Json(body): V1Json<NewParkingLotBody>,
) -> Result<(StatusCode, Json<ParkingLotView>), ApiError> {
    let number = body.number.clone();
    let music_class = body.music_class.clone();
    let input = ParkingLotInput {
        number: body.number,
        first_slot: body.first_slot,
        slot_count: body.slot_count,
        timeout_s: body.timeout_s,
        on_timeout: body.on_timeout,
        fallback: body.fallback,
        music_class: body.music_class,
        announce_slot: body.announce_slot,
    };
    let created = service::create(&state, &session.ctx, &body.name, input)
        .await
        .map_err(|error| lot_write_error(error, Some(&number), music_class.as_deref()))?;
    record(&session, ConfigAction::ParkingLotCreate, &created.name).await;
    Ok((StatusCode::CREATED, Json(created.into())))
}

/// Dettaglio del lotto.
#[utoipa::path(
    get, path = "/api/v1/parking-lots/{name}", tag = "parking",
    params(("name" = String, Path, description = "Nome del lotto")),
    responses(
        (status = 200, body = ParkingLotView),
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
) -> Result<Json<ParkingLotView>, ApiError> {
    let lot = service::get(&state, &session.ctx, &name)
        .await
        .map_err(lot_not_found)?;
    Ok(Json(lot.into()))
}

/// Slot occupati del lotto, in ordine di slot: un oggetto, non una
/// collezione a pagine. `caller` completo solo con `PersonalData: Lettura`,
/// censurato senza; un interno resta com'è.
#[utoipa::path(
    get, path = "/api/v1/parking-lots/{name}/live", tag = "parking",
    params(("name" = String, Path, description = "Nome del lotto")),
    responses(
        (status = 200, body = ParkingLive),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn live(
    State(state): State<AppState>,
    session: V1Tenant,
    Path(name): Path<String>,
) -> Result<Json<ParkingLive>, ApiError> {
    let numbers_visible = session.caller.permits(Module::PersonalData, Level::Lettura);
    Ok(Json(
        service::live(&state, &session.ctx, &name, numbers_visible)
            .await
            .map_err(lot_not_found)?,
    ))
}

/// Modifica il lotto: solo i campi presenti, validati prima di scrivere,
/// una rigenerazione. Togliere slot occupati è 409 `in_use` con `users`
/// (`slot N`).
#[utoipa::path(
    patch, path = "/api/v1/parking-lots/{name}", tag = "parking",
    params(("name" = String, Path, description = "Nome del lotto")),
    request_body = ParkingLotPatchBody,
    responses(
        (status = 200, body = ParkingLotView),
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
    V1Json(body): V1Json<ParkingLotPatchBody>,
) -> Result<Json<ParkingLotView>, ApiError> {
    let number = body.number.clone();
    let music_class = body.music_class.clone().flatten();
    let changes = ParkingLotPatch {
        number: body.number,
        first_slot: body.first_slot,
        slot_count: body.slot_count,
        timeout_s: body.timeout_s,
        on_timeout: body.on_timeout,
        fallback: body.fallback,
        music_class: body.music_class,
        announce_slot: body.announce_slot,
    };
    if changes.is_empty() {
        return Err(ApiError::invalid_field(
            "body",
            "Indica almeno un campo da cambiare.",
        ));
    }
    let lot = service::patch(&state, &session.ctx, &name, changes)
        .await
        .map_err(|error| lot_write_error(error, number.as_deref(), music_class.as_deref()))?;
    record(&session, ConfigAction::ParkingLotUpdate, &name).await;
    Ok(Json(lot.into()))
}

/// Cancella il lotto; 409 `in_use` con gli slot occupati.
#[utoipa::path(
    delete, path = "/api/v1/parking-lots/{name}", tag = "parking",
    params(("name" = String, Path, description = "Nome del lotto")),
    responses(
        (status = 204, description = "Lotto cancellato"),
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
        .map_err(lot_not_found)?;
    record(&session, ConfigAction::ParkingLotDelete, &name).await;
    Ok(StatusCode::NO_CONTENT)
}

async fn record(session: &V1Tenant, action: ConfigAction, subject: &str) {
    config_audit::record(&session.ctx, &session.caller.audit_name(), action, subject).await;
}
