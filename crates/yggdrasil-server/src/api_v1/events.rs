//! Eventi in tempo reale nella v1 (Fase 4, pezzo 3, spec §10): il
//! WebSocket `GET /api/v1/events` e il catalogo leggibile `GET
//! /api/v1/events/types`. Entrambe le rotte accettano qualunque credenziale
//! del tenant (`SelfRoute`): i permessi valgono per tipo di evento e li
//! decide `services::events`.

use super::error::ErrorBody;
use super::extract::V1Tenant;
use super::me::name_of;
use crate::ClientAddr;
use crate::services::events as rules;
use crate::tenant::AppState;
use axum::extract::State;
use axum::extract::ws::WebSocketUpgrade;
use axum::extract::ws::rejection::WebSocketUpgradeRejection;
use axum::http::{HeaderMap, Uri};
use axum::response::Response;
use axum::{Extension, Json};
use serde::Serialize;
use utoipa::ToSchema;

/// Un tipo di evento del catalogo.
#[derive(Debug, Serialize, ToSchema)]
pub struct EventTypeBody {
    /// Nome sul filo, per esempio `call.ringing`.
    #[serde(rename = "type")]
    pub kind: String,
    /// Quando esce l'evento.
    pub description: String,
    /// Modulo del RBAC che protegge il tipo.
    pub module: String,
    /// Livello minimo sul modulo.
    pub level: String,
    /// La credenziale che chiama può sottoscriverlo.
    pub allowed: bool,
}

/// Il catalogo dei tipi di evento.
#[derive(Debug, Serialize, ToSchema)]
pub struct EventTypesBody {
    pub items: Vec<EventTypeBody>,
}

/// Eventi in tempo reale (WebSocket).
///
/// Apertura con `Upgrade: websocket`. Credenziale in uno dei tre modi:
/// `Authorization: Bearer <token>`; il cookie della sessione del pannello
/// (solo dalla stessa origine); oppure nessuna delle due e primo messaggio
/// `{"type": "auth", "token": "…"}` entro 10 secondi. Il token nella query
/// string non si legge mai.
///
/// Messaggi del client (`ClientMessage`, testo JSON, al più 4 KiB e 20 in
/// 10 secondi): `auth`, `subscribe` (`events`: tipo esatto, `call.*`,
/// `extension.*` o `*`; `resume_after` facoltativo), `unsubscribe`, `ping`.
/// Messaggi del server (`ServerMessage`): `authenticated`, `subscribed`,
/// `snapshot`, `event` (con la busta `EventEnvelope`), `pong`.
///
/// Chiusure: 1001 `shutting_down`; 1009; 1011 `internal`; 4400
/// `invalid_message`; 4401 `unauthenticated`, `token_expired`,
/// `token_revoked`, `application_disabled`; 4408 `auth_timeout`,
/// `heartbeat_timeout`; 4410 `lagged`; 4429 `rate_limited`,
/// `too_many_connections`.
#[utoipa::path(
    get, path = "/api/v1/events", tag = "events",
    responses(
        (status = 101, description = "Connessione WebSocket aperta."),
        (status = 400, body = ErrorBody, description = "Richiesta senza upgrade WebSocket."),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody, description = "`tenant_mismatch`, oppure `forbidden` per un cookie da un'altra origine."),
        (status = 429, body = ErrorBody, description = "`rate_limited` o `too_many_connections`."),
        (status = 503, body = ErrorBody, description = "`unavailable`: troppe connessioni in attesa del primo messaggio."),
    ),
    security((), ("session" = []), ("bearer" = []))
)]
pub async fn open(
    state: State<AppState>,
    ws: Result<WebSocketUpgrade, WebSocketUpgradeRejection>,
    headers: HeaderMap,
    uri: Uri,
    client: Option<Extension<ClientAddr>>,
) -> Response {
    crate::events::ws::events_ws(state, ws, headers, uri, client).await
}

/// Catalogo dei tipi di evento, con `allowed` per la credenziale che chiama.
#[utoipa::path(
    get, path = "/api/v1/events/types", tag = "events",
    responses(
        (status = 200, body = EventTypesBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("session" = []), ("bearer" = []))
)]
pub async fn types(caller: V1Tenant) -> Json<EventTypesBody> {
    let items = rules::types_for(&caller.caller)
        .into_iter()
        .map(|t| EventTypeBody {
            kind: t.name.to_string(),
            description: t.description.to_string(),
            module: name_of(&t.module),
            level: name_of(&t.level),
            allowed: t.allowed,
        })
        .collect();
    Json(EventTypesBody { items })
}

const REASON: &str = "qualunque credenziale del tenant; i permessi valgono per tipo di evento";

inventory::submit! {
    yggdrasil_acl::SelfRoute {
        route: "GET /api/v1/events",
        reason: REASON,
    }
}

inventory::submit! {
    yggdrasil_acl::SelfRoute {
        route: "GET /api/v1/events/types",
        reason: REASON,
    }
}
