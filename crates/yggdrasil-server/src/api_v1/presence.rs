//! Presenza degli interni nella v1 (Fase 4, pezzo 6, spec §9): handler
//! sottili sopra `services::presence`, con le guardie `Presence` di
//! [`super::V1_ROUTES`].
//!
//! - `GET /api/v1/presence` (`Elenco`): elenco a cursore sul numero, solo
//!   interni che non sono postazioni, filtri `dnd` e `status`.
//! - `GET /api/v1/presence/{extension}` (`Lettura`).
//! - `PATCH /api/v1/presence/{extension}` (`Scrittura`): `{"dnd"?,
//!   "status"?}`, almeno un campo; prima `dnd` (sempre ad Asterisk, 503
//!   `presence_unavailable` senza risposta), poi `status`.
//!
//! `state` è lo stato dell'interno dal tracciatore degli eventi
//! (`EventBus::extension_state`), `null` con ARI non raggiungibile.
//! L'ambito è quello di [`service::scope_of`]: `All`, salvo il `PATCH` con un
//! token personale, solo sul proprio interno (pezzo 10, spec §10.2; 403
//! `extension_required` senza interno legato).

use super::error::ErrorBody;
use super::extract::{V1Json, V1Query, V1Tenant};
use super::page::{ListQuery, ListResponse};
use super::users::rfc3339;
use crate::api_v1::ApiError;
use crate::events::EventBus;
use crate::events::model::ExtensionStatus;
use crate::services::page::Page;
use crate::services::presence::{self as service, PresenceFilter, PresenceScope, PresenceView};
use crate::tenant::{AppState, TenantContext};
use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use yggdrasil_acl::Level;
use yggdrasil_telephony::presence::{PresenceSource, PresenceStatus};

// Rotta che un token personale apre anche con il solo `WebCti: Scrittura`
// (guardia `v1_permission_or_own_extension` in `V1_ROUTES`).
inventory::submit! {
    yggdrasil_acl::OwnExtensionRoute {
        route: "PATCH /api/v1/presence/{extension}",
        reason: "Un token personale con `WebCti: Scrittura` usa anche questa rotta, solo sul proprio interno (spec Fase 4, pezzo 11, §15).",
    }
}

/// Stato manuale dell'interno.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum PresenceStatusBody {
    Available,
    Away,
    Meeting,
    Break,
    OutOfOffice,
}

impl From<PresenceStatus> for PresenceStatusBody {
    fn from(status: PresenceStatus) -> Self {
        match status {
            PresenceStatus::Available => Self::Available,
            PresenceStatus::Away => Self::Away,
            PresenceStatus::Meeting => Self::Meeting,
            PresenceStatus::Break => Self::Break,
            PresenceStatus::OutOfOffice => Self::OutOfOffice,
        }
    }
}

impl From<PresenceStatusBody> for PresenceStatus {
    fn from(status: PresenceStatusBody) -> Self {
        match status {
            PresenceStatusBody::Available => Self::Available,
            PresenceStatusBody::Away => Self::Away,
            PresenceStatusBody::Meeting => Self::Meeting,
            PresenceStatusBody::Break => Self::Break,
            PresenceStatusBody::OutOfOffice => Self::OutOfOffice,
        }
    }
}

/// Stato dell'interno derivato dal centralino, come in `extension.state`
/// senza `extension`, `name` e `dnd`.
#[derive(Debug, Serialize, ToSchema)]
pub struct PresenceState {
    /// L'endpoint dell'interno è `online` per Asterisk.
    pub registered: bool,
    pub status: ExtensionStatus,
    /// Un canale dell'interno squilla.
    pub ringing: bool,
    /// Postazione condivisa occupata dall'interno; `null` senza.
    pub desk: Option<String>,
}

/// Presenza di un interno (spec §9.4).
#[derive(Debug, Serialize, ToSchema)]
pub struct Presence {
    /// Numero dell'interno.
    pub extension: String,
    /// Nome visualizzato.
    pub name: String,
    /// Non disturbare attivo (la copia in MongoDB).
    pub dnd: bool,
    /// Ultimo cambio del non disturbare, RFC 3339; `null` se mai cambiato.
    pub dnd_changed_at: Option<String>,
    pub status: PresenceStatusBody,
    /// Ultimo cambio dello stato manuale, RFC 3339; `null` se mai cambiato.
    pub status_changed_at: Option<String>,
    /// Stato dal centralino; `null` se il tracciatore degli eventi non è
    /// disponibile (ARI scollegato).
    pub state: Option<PresenceState>,
}

impl Presence {
    fn of(view: PresenceView, events: &EventBus, ctx: &TenantContext) -> Self {
        let state = events
            .extension_state(ctx.slug.as_str(), &view.extension)
            .map(|state| PresenceState {
                registered: state.registered,
                status: state.status,
                ringing: state.ringing,
                desk: state.desk,
            });
        Self {
            extension: view.extension,
            name: view.name,
            dnd: view.dnd,
            dnd_changed_at: view.dnd_changed_at.map(rfc3339),
            status: view.status.into(),
            status_changed_at: view.status_changed_at.map(rfc3339),
            state,
        }
    }
}

/// Corpo del `PATCH`: almeno un campo.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct PresencePatch {
    /// Attiva o disattiva il non disturbare (sempre scritto in Asterisk).
    pub dnd: Option<bool>,
    /// Nuovo stato manuale.
    pub status: Option<PresenceStatusBody>,
}

/// Query dell'elenco: paginazione e filtri. I filtri sono testo, letto
/// qui: un valore sbagliato è 422 `validation` sul suo campo.
#[derive(Debug, Clone, Default, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct PresenceListQuery {
    /// Voci per pagina: da 1 a 200, predefinito 50.
    pub limit: Option<u32>,
    /// Cursore della pagina precedente (`next_cursor`).
    pub cursor: Option<String>,
    /// Solo con il non disturbare attivo (`true`) o spento (`false`).
    pub dnd: Option<String>,
    /// Solo con questo stato manuale (`available`, `away`, `meeting`,
    /// `break`, `out_of_office`).
    pub status: Option<String>,
}

fn invalid_filter(field: &'static str, message: &str) -> ApiError {
    ApiError::new(StatusCode::UNPROCESSABLE_ENTITY, "validation", message).with_field(field)
}

impl PresenceListQuery {
    fn filter(&self) -> Result<PresenceFilter, ApiError> {
        let dnd = match self.dnd.as_deref() {
            None => None,
            Some("true") => Some(true),
            Some("false") => Some(false),
            Some(_) => {
                return Err(invalid_filter(
                    "dnd",
                    "Il filtro «dnd» vale «true» o «false».",
                ));
            }
        };
        let status = match self.status.as_deref() {
            None => None,
            Some(text) => Some(
                PresenceStatus::ALL
                    .into_iter()
                    .find(|status| status.as_str() == text)
                    .ok_or_else(|| invalid_filter("status", "Il filtro «status» non è valido."))?,
            ),
        };
        Ok(PresenceFilter { dnd, status })
    }
}

/// Ambito di chi chiama: la guardia ha già chiesto il livello della rotta
/// (`needed`); `write` per il `PATCH`.
fn scope(session: &V1Tenant, needed: Level, write: bool) -> Result<PresenceScope, ApiError> {
    Ok(service::scope_of(&session.caller, needed, write)?)
}

/// Presenza degli interni del tenant, a cursore sul numero.
#[utoipa::path(
    get, path = "/api/v1/presence", tag = "presence",
    params(PresenceListQuery),
    responses(
        (status = 200, body = ListResponse<Presence>),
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
    V1Query(query): V1Query<PresenceListQuery>,
) -> Result<Json<ListResponse<Presence>>, ApiError> {
    let filter = query.filter()?;
    let page = ListQuery {
        limit: query.limit,
        cursor: query.cursor,
    }
    .to_page_request()?;
    let found = service::list(
        &state,
        &session.ctx,
        &scope(&session, Level::Elenco, false)?,
        filter,
        &page,
    )
    .await?;
    let events = state.services.events();
    Ok(Json(ListResponse::from_page(Page {
        items: found
            .items
            .into_iter()
            .map(|view| Presence::of(view, events, &session.ctx))
            .collect(),
        next_after: found.next_after,
    })))
}

/// Presenza di un interno.
#[utoipa::path(
    get, path = "/api/v1/presence/{extension}", tag = "presence",
    params(("extension" = String, Path, description = "Numero dell'interno")),
    responses(
        (status = 200, body = Presence),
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
    Path(extension): Path<String>,
) -> Result<Json<Presence>, ApiError> {
    let view = service::get(
        &state,
        &session.ctx,
        &scope(&session, Level::Lettura, false)?,
        &extension,
    )
    .await?;
    Ok(Json(Presence::of(
        view,
        state.services.events(),
        &session.ctx,
    )))
}

/// Cambia non disturbare e stato manuale: prima `dnd`, poi `status`.
///
/// Con un token personale basta anche `WebCti: Scrittura`, solo sul proprio interno.
#[utoipa::path(
    patch, path = "/api/v1/presence/{extension}", tag = "presence",
    params(("extension" = String, Path, description = "Numero dell'interno")),
    request_body = PresencePatch,
    responses(
        (status = 200, body = Presence),
        (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 422, body = ErrorBody),
        (status = 429, body = ErrorBody),
        (status = 503, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn patch(
    State(state): State<AppState>,
    session: V1Tenant,
    Path(extension): Path<String>,
    V1Json(body): V1Json<PresencePatch>,
) -> Result<Json<Presence>, ApiError> {
    if body.dnd.is_none() && body.status.is_none() {
        return Err(ApiError::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            "validation",
            "Indica almeno uno fra «dnd» e «status».",
        ));
    }
    let view = service::patch(
        &state,
        &session.ctx,
        &session.caller.audit_name(),
        &scope(&session, Level::Scrittura, true)?,
        &extension,
        body.dnd,
        body.status.map(Into::into),
        PresenceSource::Api,
    )
    .await?;
    Ok(Json(Presence::of(
        view,
        state.services.events(),
        &session.ctx,
    )))
}
