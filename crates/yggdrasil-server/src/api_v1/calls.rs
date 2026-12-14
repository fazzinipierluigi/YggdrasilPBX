//! Chiamate attive nella v1 (spec Fase 4 §11.4): handler sottili sopra
//! `services::active_calls`.
//!
//! - `GET /api/v1/calls/active`: guardia `ActiveCalls: Elenco` di
//!   [`super::V1_ROUTES`], solo i canali del tenant; senza `PersonalData:
//!   Lettura` i numeri esterni escono mascherati (la censura è nel servizio).
//! - `GET /api/v1/platform/calls/active`: sessione della piattaforma, tutti i
//!   canali, ciascuno con il suo tenant (`null` se non riconoscibile), numeri
//!   completi.
//!
//! Risposta `{"available", "items", "next_cursor"}`: con ARI non
//! raggiungibile `available` è `false` e `items` vuoto (non disponibile, non
//! "nessuna chiamata"). Cursore su `channel_id` dell'istantanea.
//!
//! Comandi sulle chiamate (Fase 4, pezzo 5, spec §9): handler sottili sopra
//! `services::call_control`, con le guardie `CallControl` di
//! [`super::V1_ROUTES`]. `POST /api/v1/calls` (click-to-call, 202 con
//! `Location`), `GET /api/v1/calls` e `GET /api/v1/calls/{id}` (chiamate
//! controllabili, `consultation.to` e `call` mascherati senza
//! `PersonalData: Lettura`), `DELETE /api/v1/calls/{id}` (riaggancio), e
//! `hold`, `resume`, `transfer`, `transfer/complete`, `transfer/cancel`.
//! L'ambito è quello di [`control::scope_of`], col livello della rotta:
//! `All` per la sessione e le applicazioni, con `extension` nel corpo per
//! click-to-call, attesa, ripresa e trasferimento; `Only` sul proprio interno
//! per un token personale (pezzo 10, spec §10.1), anche per elenco e
//! dettaglio, e 403 `extension_required` senza interno legato.

use super::error::ErrorBody;
use super::extract::{V1Json, V1Platform, V1Query, V1Tenant};
use super::page::{Cursor, ListQuery, ListResponse};
use crate::api_v1::ApiError;
use crate::calls::{CallOrigin, ControlState, TransferMode};
use crate::services::active_calls as service;
use crate::services::call_control::{
    self as control, CallScope, ConsultationView, ControlledCallView,
};
use crate::services::page::Page;
use crate::tenant::AppState;
use axum::Json;
use axum::extract::{Path, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use yggdrasil_acl::{Level, Module};
use yggdrasil_ari::ActiveCall;

// Rotte che un token personale apre anche con il solo `WebCti: Scrittura`
// (guardia `v1_permission_or_own_extension` in `V1_ROUTES`).
inventory::submit! {
    yggdrasil_acl::OwnExtensionRoute {
        route: "POST /api/v1/calls",
        reason: "Un token personale con `WebCti: Scrittura` usa anche questa rotta, solo sul proprio interno (spec Fase 4, pezzo 11, §15).",
    }
}
inventory::submit! {
    yggdrasil_acl::OwnExtensionRoute {
        route: "GET /api/v1/calls",
        reason: "Un token personale con `WebCti: Scrittura` usa anche questa rotta, solo sul proprio interno (spec Fase 4, pezzo 11, §15).",
    }
}
inventory::submit! {
    yggdrasil_acl::OwnExtensionRoute {
        route: "GET /api/v1/calls/{id}",
        reason: "Un token personale con `WebCti: Scrittura` usa anche questa rotta, solo sul proprio interno (spec Fase 4, pezzo 11, §15).",
    }
}
inventory::submit! {
    yggdrasil_acl::OwnExtensionRoute {
        route: "DELETE /api/v1/calls/{id}",
        reason: "Un token personale con `WebCti: Scrittura` usa anche questa rotta, solo sul proprio interno (spec Fase 4, pezzo 11, §15).",
    }
}
inventory::submit! {
    yggdrasil_acl::OwnExtensionRoute {
        route: "POST /api/v1/calls/{id}/hold",
        reason: "Un token personale con `WebCti: Scrittura` usa anche questa rotta, solo sul proprio interno (spec Fase 4, pezzo 11, §15).",
    }
}
inventory::submit! {
    yggdrasil_acl::OwnExtensionRoute {
        route: "POST /api/v1/calls/{id}/resume",
        reason: "Un token personale con `WebCti: Scrittura` usa anche questa rotta, solo sul proprio interno (spec Fase 4, pezzo 11, §15).",
    }
}
inventory::submit! {
    yggdrasil_acl::OwnExtensionRoute {
        route: "POST /api/v1/calls/{id}/transfer",
        reason: "Un token personale con `WebCti: Scrittura` usa anche questa rotta, solo sul proprio interno (spec Fase 4, pezzo 11, §15).",
    }
}
inventory::submit! {
    yggdrasil_acl::OwnExtensionRoute {
        route: "POST /api/v1/calls/{id}/transfer/complete",
        reason: "Un token personale con `WebCti: Scrittura` usa anche questa rotta, solo sul proprio interno (spec Fase 4, pezzo 11, §15).",
    }
}
inventory::submit! {
    yggdrasil_acl::OwnExtensionRoute {
        route: "POST /api/v1/calls/{id}/transfer/cancel",
        reason: "Un token personale con `WebCti: Scrittura` usa anche questa rotta, solo sul proprio interno (spec Fase 4, pezzo 11, §15).",
    }
}

/// Un canale attivo.
#[derive(Debug, Serialize, ToSchema)]
pub struct CallView {
    /// Id ARI del canale.
    pub channel_id: String,
    /// Endpoint del canale (`<tenant>-<interno>`, `<tenant>-<interno>.web` per il
    /// telefono nel browser, o il trunk).
    pub endpoint: String,
    /// Numero (o nome) del chiamante; un numero esterno è mascherato senza
    /// `PersonalData: Lettura`.
    pub caller: String,
    /// Numero (o nome) della linea connessa, con la stessa censura.
    pub connected: String,
    /// Stato ARI del canale (`Down`, `Ring`, `Ringing`, `Up`, ...).
    pub state: String,
    /// Creazione del canale, RFC 3339; `null` se l'istante di Asterisk è
    /// fuori dall'intervallo rappresentabile.
    pub started_at: Option<String>,
}

impl From<ActiveCall> for CallView {
    fn from(call: ActiveCall) -> Self {
        Self {
            started_at: jiff::Timestamp::from_second(call.since_unix)
                .ok()
                .map(|at| at.to_string()),
            channel_id: call.channel_id,
            endpoint: call.endpoint,
            caller: call.caller,
            connected: call.connected,
            state: call.state,
        }
    }
}

/// Un canale attivo con il suo tenant, per la piattaforma.
#[derive(Debug, Serialize, ToSchema)]
pub struct PlatformCallView {
    #[serde(flatten)]
    pub call: CallView,
    /// Slug del tenant del canale; `null` se non riconoscibile.
    pub tenant: Option<String>,
}

/// Pagina delle chiamate attive.
#[derive(Debug, Serialize, ToSchema)]
pub struct CallsPage<T> {
    /// Falso con ARI non raggiungibile: lo stato non è noto.
    pub available: bool,
    pub items: Vec<T>,
    /// Cursore della pagina successiva; `null` in fondo.
    pub next_cursor: Option<String>,
}

impl<T> CallsPage<T> {
    fn unavailable() -> Self {
        Self {
            available: false,
            items: Vec::new(),
            next_cursor: None,
        }
    }

    fn known(page: Page<T>) -> Self {
        Self {
            available: true,
            items: page.items,
            next_cursor: page.next_after.as_deref().map(Cursor::encode),
        }
    }
}

/// Canali del tenant della credenziale.
#[utoipa::path(
    get, path = "/api/v1/calls/active", tag = "calls",
    params(ListQuery),
    responses(
        (status = 200, body = CallsPage<CallView>),
        (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn tenant_active(
    State(state): State<AppState>,
    session: V1Tenant,
    V1Query(query): V1Query<ListQuery>,
) -> Result<Json<CallsPage<CallView>>, ApiError> {
    let page = query.to_page_request()?;
    let numbers_visible = session.caller.permits(Module::PersonalData, Level::Lettura);
    let Some(calls) = service::tenant_calls(&state, &session.ctx, numbers_visible).await? else {
        return Ok(Json(CallsPage::unavailable()));
    };
    let found = service::page_by_channel(calls, |call| call.channel_id.as_str(), &page);
    Ok(Json(CallsPage::known(Page {
        items: found.items.into_iter().map(CallView::from).collect(),
        next_after: found.next_after,
    })))
}

/// Tutti i canali, ciascuno con il suo tenant.
#[utoipa::path(
    get, path = "/api/v1/platform/calls/active", tag = "platform",
    params(ListQuery),
    responses(
        (status = 200, body = CallsPage<PlatformCallView>),
        (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody),
    ),
    security(("platform_session" = []))
)]
pub async fn platform_active(
    State(state): State<AppState>,
    _platform: V1Platform,
    V1Query(query): V1Query<ListQuery>,
) -> Result<Json<CallsPage<PlatformCallView>>, ApiError> {
    let page = query.to_page_request()?;
    let Some(calls) = service::platform_calls(&state).await? else {
        return Ok(Json(CallsPage::unavailable()));
    };
    let found = service::page_by_channel(calls, |(call, _)| call.channel_id.as_str(), &page);
    Ok(Json(CallsPage::known(Page {
        items: found
            .items
            .into_iter()
            .map(|(call, tenant)| PlatformCallView {
                call: call.into(),
                tenant,
            })
            .collect(),
        next_after: found.next_after,
    })))
}

/// Consultazione in corso di un trasferimento assistito.
#[derive(Debug, Serialize, ToSchema)]
pub struct ConsultationBody {
    /// Destinazione; un numero esterno è mascherato senza `PersonalData:
    /// Lettura`.
    pub to: String,
    pub answered: bool,
}

/// Una chiamata controllabile (spec §9.4 dei comandi sulle chiamate).
#[derive(Debug, Serialize, ToSchema)]
pub struct ControlledCall {
    /// `linkedid`: l'`id` degli eventi e dello storico.
    pub id: String,
    /// `phone` o `click_to_call`.
    pub origin: String,
    /// `ringing`, `talking`, `consulting` o `transferring`.
    pub state: String,
    /// Interno che ha messo in attesa; `null` senza attesa.
    pub held_by: Option<String>,
    /// Solo in `consulting`.
    pub consultation: Option<ConsultationBody>,
    /// La chiamata come la vede l'istantanea degli eventi (`data.call`),
    /// con gli stessi mascheramenti; `null` se non la conosce ancora.
    #[schema(value_type = Option<crate::events::model::CallEventView>)]
    pub call: Option<serde_json::Value>,
}

impl From<ControlledCallView> for ControlledCall {
    fn from(view: ControlledCallView) -> Self {
        Self {
            id: view.id,
            origin: match view.origin {
                CallOrigin::Phone => "phone",
                CallOrigin::ClickToCall => "click_to_call",
            }
            .to_string(),
            state: match view.state {
                ControlState::Ringing => "ringing",
                ControlState::Talking => "talking",
                ControlState::Consulting => "consulting",
                ControlState::Transferring => "transferring",
            }
            .to_string(),
            held_by: view.held_by,
            consultation: view
                .consultation
                .map(|ConsultationView { to, answered }| ConsultationBody { to, answered }),
            call: view.call,
        }
    }
}

/// Corpo del click-to-call.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ClickToCallBody {
    /// Interno che chiama (obbligatorio per un'applicazione o un utente con
    /// la sessione).
    pub extension: Option<String>,
    /// Numero da chiamare: `^\+?[0-9*#]{1,32}$`.
    pub to: String,
}

/// Corpo di attesa e ripresa.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct PartyBody {
    /// Interno per conto di cui si agisce.
    pub extension: Option<String>,
}

/// Modo del trasferimento.
#[derive(Debug, Clone, Copy, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum TransferModeBody {
    Blind,
    Attended,
}

impl From<TransferModeBody> for TransferMode {
    fn from(mode: TransferModeBody) -> Self {
        match mode {
            TransferModeBody::Blind => TransferMode::Blind,
            TransferModeBody::Attended => TransferMode::Attended,
        }
    }
}

/// Corpo del trasferimento.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct TransferBody {
    /// Interno che trasferisce.
    pub extension: Option<String>,
    /// Destinazione: `^\+?[0-9*#]{1,32}$`.
    pub to: String,
    pub mode: TransferModeBody,
}

/// Ambito di chi chiama per i comandi: la guardia ha già chiesto
/// `CallControl: Scrittura`.
fn write_scope(session: &V1Tenant) -> Result<CallScope, ApiError> {
    Ok(control::scope_of(&session.caller, Level::Scrittura)?)
}

fn numbers_visible(session: &V1Tenant) -> bool {
    crate::services::events::numbers_visible(&session.caller)
}

/// Click-to-call: fa squillare l'interno e, alla risposta, chiama `to`.
///
/// Con un token personale basta anche `WebCti: Scrittura`, solo sul proprio interno.
#[utoipa::path(
    post, path = "/api/v1/calls", tag = "calls",
    request_body = ClickToCallBody,
    responses(
        (status = 202, body = ControlledCall, headers(("Location" = String))),
        (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 409, body = ErrorBody),
        (status = 422, body = ErrorBody),
        (status = 429, body = ErrorBody),
        (status = 503, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn click_to_call(
    State(state): State<AppState>,
    session: V1Tenant,
    V1Json(body): V1Json<ClickToCallBody>,
) -> Result<Response, ApiError> {
    let scope = write_scope(&session)?;
    let view = control::click_to_call(
        &state,
        &session.ctx,
        &session.caller.audit_name(),
        &scope,
        body.extension.as_deref(),
        &body.to,
        numbers_visible(&session),
    )
    .await?;
    let location = format!("/api/v1/calls/{}", view.id);
    Ok((
        StatusCode::ACCEPTED,
        [(header::LOCATION, location)],
        Json(ControlledCall::from(view)),
    )
        .into_response())
}

/// Chiamate controllabili del tenant, a cursore sull'`id`.
///
/// Con un token personale basta anche `WebCti: Scrittura`, solo sul proprio interno.
#[utoipa::path(
    get, path = "/api/v1/calls", tag = "calls",
    params(ListQuery),
    responses(
        (status = 200, body = ListResponse<ControlledCall>),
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
    V1Query(query): V1Query<ListQuery>,
) -> Result<Json<ListResponse<ControlledCall>>, ApiError> {
    let scope = control::scope_of(&session.caller, Level::Elenco)?;
    let page = query.to_page_request()?;
    let found = control::list(
        &state,
        &session.ctx,
        &scope,
        numbers_visible(&session),
        &page,
    )
    .await?;
    Ok(Json(ListResponse::from_page(Page {
        items: found.items.into_iter().map(ControlledCall::from).collect(),
        next_after: found.next_after,
    })))
}

/// Una chiamata controllabile.
///
/// Con un token personale basta anche `WebCti: Scrittura`, solo sul proprio interno.
#[utoipa::path(
    get, path = "/api/v1/calls/{id}", tag = "calls",
    params(("id" = String, Path, description = "Id della chiamata (`linkedid`)")),
    responses(
        (status = 200, body = ControlledCall),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn get_one(
    State(state): State<AppState>,
    session: V1Tenant,
    Path(id): Path<String>,
) -> Result<Json<ControlledCall>, ApiError> {
    let scope = control::scope_of(&session.caller, Level::Lettura)?;
    let view = control::get(&state, &session.ctx, &scope, &id, numbers_visible(&session)).await?;
    Ok(Json(view.into()))
}

/// Riaggancio: chiude la chiamata intera, anche mentre squilla.
///
/// Con un token personale basta anche `WebCti: Scrittura`, solo sul proprio interno.
#[utoipa::path(
    delete, path = "/api/v1/calls/{id}", tag = "calls",
    params(("id" = String, Path, description = "Id della chiamata (`linkedid`)")),
    responses(
        (status = 204),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody),
        (status = 429, body = ErrorBody),
        (status = 503, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn hangup(
    State(state): State<AppState>,
    session: V1Tenant,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    let scope = write_scope(&session)?;
    control::hangup(
        &state,
        &session.ctx,
        &session.caller.audit_name(),
        &scope,
        &id,
    )
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Attesa: il lato opposto a `extension` sente la musica d'attesa.
///
/// Con un token personale basta anche `WebCti: Scrittura`, solo sul proprio interno.
#[utoipa::path(
    post, path = "/api/v1/calls/{id}/hold", tag = "calls",
    params(("id" = String, Path, description = "Id della chiamata (`linkedid`)")),
    request_body = PartyBody,
    responses(
        (status = 200, body = ControlledCall),
        (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody),
        (status = 422, body = ErrorBody),
        (status = 429, body = ErrorBody),
        (status = 503, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn hold(
    State(state): State<AppState>,
    session: V1Tenant,
    Path(id): Path<String>,
    V1Json(body): V1Json<PartyBody>,
) -> Result<Json<ControlledCall>, ApiError> {
    let scope = write_scope(&session)?;
    let view = control::hold(
        &state,
        &session.ctx,
        &session.caller.audit_name(),
        &scope,
        body.extension.as_deref(),
        &id,
        numbers_visible(&session),
    )
    .await?;
    Ok(Json(view.into()))
}

/// Ripresa dall'attesa.
///
/// Con un token personale basta anche `WebCti: Scrittura`, solo sul proprio interno.
#[utoipa::path(
    post, path = "/api/v1/calls/{id}/resume", tag = "calls",
    params(("id" = String, Path, description = "Id della chiamata (`linkedid`)")),
    request_body = PartyBody,
    responses(
        (status = 200, body = ControlledCall),
        (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody),
        (status = 422, body = ErrorBody),
        (status = 429, body = ErrorBody),
        (status = 503, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn resume(
    State(state): State<AppState>,
    session: V1Tenant,
    Path(id): Path<String>,
    V1Json(body): V1Json<PartyBody>,
) -> Result<Json<ControlledCall>, ApiError> {
    let scope = write_scope(&session)?;
    let view = control::resume(
        &state,
        &session.ctx,
        &session.caller.audit_name(),
        &scope,
        body.extension.as_deref(),
        &id,
        numbers_visible(&session),
    )
    .await?;
    Ok(Json(view.into()))
}

/// Trasferimento cieco o assistito per conto di `extension`.
///
/// Con un token personale basta anche `WebCti: Scrittura`, solo sul proprio interno.
#[utoipa::path(
    post, path = "/api/v1/calls/{id}/transfer", tag = "calls",
    params(("id" = String, Path, description = "Id della chiamata (`linkedid`)")),
    request_body = TransferBody,
    responses(
        (status = 202, body = ControlledCall),
        (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody),
        (status = 422, body = ErrorBody),
        (status = 429, body = ErrorBody),
        (status = 503, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn transfer(
    State(state): State<AppState>,
    session: V1Tenant,
    Path(id): Path<String>,
    V1Json(body): V1Json<TransferBody>,
) -> Result<(StatusCode, Json<ControlledCall>), ApiError> {
    let scope = write_scope(&session)?;
    let view = control::transfer(
        &state,
        &session.ctx,
        &session.caller.audit_name(),
        &scope,
        body.extension.as_deref(),
        &id,
        &body.to,
        body.mode.into(),
        numbers_visible(&session),
    )
    .await?;
    Ok((StatusCode::ACCEPTED, Json(view.into())))
}

/// Completa il trasferimento assistito, per conto di chi ha aperto la
/// consultazione.
///
/// Con un token personale basta anche `WebCti: Scrittura`, solo sul proprio interno.
#[utoipa::path(
    post, path = "/api/v1/calls/{id}/transfer/complete", tag = "calls",
    params(("id" = String, Path, description = "Id della chiamata (`linkedid`)")),
    responses(
        (status = 200, body = ControlledCall),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody),
        (status = 429, body = ErrorBody),
        (status = 503, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn transfer_complete(
    State(state): State<AppState>,
    session: V1Tenant,
    Path(id): Path<String>,
) -> Result<Json<ControlledCall>, ApiError> {
    let scope = write_scope(&session)?;
    let view = control::complete(
        &state,
        &session.ctx,
        &session.caller.audit_name(),
        &scope,
        &id,
        numbers_visible(&session),
    )
    .await?;
    Ok(Json(view.into()))
}

/// Annulla il trasferimento assistito: chiude la consultazione e riprende
/// la chiamata.
///
/// Con un token personale basta anche `WebCti: Scrittura`, solo sul proprio interno.
#[utoipa::path(
    post, path = "/api/v1/calls/{id}/transfer/cancel", tag = "calls",
    params(("id" = String, Path, description = "Id della chiamata (`linkedid`)")),
    responses(
        (status = 200, body = ControlledCall),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody),
        (status = 429, body = ErrorBody),
        (status = 503, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn transfer_cancel(
    State(state): State<AppState>,
    session: V1Tenant,
    Path(id): Path<String>,
) -> Result<Json<ControlledCall>, ApiError> {
    let scope = write_scope(&session)?;
    let view = control::cancel(
        &state,
        &session.ctx,
        &session.caller.audit_name(),
        &scope,
        &id,
        numbers_visible(&session),
    )
    .await?;
    Ok(Json(view.into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Un istante fuori dall'intervallo di `jiff` diventa `null`, non una
    /// stringa vuota.
    #[test]
    fn started_at_out_of_range_is_null() {
        let call = |since_unix| ActiveCall {
            channel_id: "1.1".to_string(),
            name: "PJSIP/acme-100-00000001".to_string(),
            endpoint: "acme-100".to_string(),
            caller: "100".to_string(),
            connected: String::new(),
            state: "Up".to_string(),
            since_unix,
        };
        assert_eq!(CallView::from(call(i64::MAX)).started_at, None);
        assert_eq!(
            CallView::from(call(1_760_000_000)).started_at.as_deref(),
            Some("2025-10-09T08:53:20Z")
        );
    }
}
