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

use super::error::ErrorBody;
use super::extract::{V1Platform, V1Query, V1Tenant};
use super::page::{Cursor, ListQuery};
use crate::api_v1::ApiError;
use crate::services::active_calls as service;
use crate::services::page::Page;
use crate::tenant::AppState;
use axum::Json;
use axum::extract::State;
use serde::Serialize;
use utoipa::ToSchema;
use yggdrasil_acl::{Level, Module};
use yggdrasil_ari::ActiveCall;

/// Un canale attivo.
#[derive(Debug, Serialize, ToSchema)]
pub struct CallView {
    /// Id ARI del canale.
    pub channel_id: String,
    /// Endpoint del canale (`<tenant>-<interno>` o il trunk).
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
    security(("session" = []), ("bearer" = []))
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
