//! WebSocket degli eventi della v1 (`GET /api/v1/events`, spec §10): la
//! credenziale si controlla prima dell'upgrade (Bearer o sessione, con le
//! risposte HTTP dell'errore unico) oppure arriva nel primo messaggio `auth`;
//! poi un task per connessione legge il socket, il ricevitore del bus e i
//! timer in un solo `select!`.
//!
//! Le regole (quali tipi può ricevere il chiamante, quale vista dei numeri)
//! stanno in `services::events`: qui si chiede e si consegna. Nessun log di
//! questo modulo riporta token, numeri o nomi; il motivo di una chiusura è
//! sempre e solo il codice in inglese.

use std::collections::BTreeMap;
use std::net::IpAddr;
use std::sync::Arc;

use axum::Extension;
use axum::extract::State;
use axum::extract::ws::rejection::WebSocketUpgradeRejection;
use axum::extract::ws::{CloseFrame, Message, WebSocket, WebSocketUpgrade};
use axum::http::{HeaderMap, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};
use tokio::sync::broadcast;
use tokio::sync::broadcast::error::RecvError;
use utoipa::ToSchema;

pub use super::bus::ProtocolTimings;
use super::bus::PublishedEvent;
use super::catalog::{self, CATALOG};
use super::model::{CallEventView, EventEnvelope, ExtensionStateData};
use crate::ClientAddr;
use crate::api_v1::credential::{CredentialBody, credential_body};
use crate::api_v1::{
    ApiError, V1Tenant, authenticate_bearer_value, authenticate_ws_upgrade, tenant_header,
};
use crate::services::events as rules;
use crate::tenant::AppState;

/// Messaggio del client: testo JSON con il campo `type`.
#[derive(Deserialize, ToSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ClientMessage {
    /// Credenziale nel primo messaggio (solo senza un'altra credenziale).
    Auth { token: String },
    /// Aggiunge i tipi (tipo esatto, `call.*`, `extension.*`, `*`) alla
    /// sottoscrizione. `resume_after`: `id` dell'ultimo evento ricevuto.
    Subscribe {
        events: Vec<String>,
        #[serde(default)]
        resume_after: Option<String>,
    },
    /// Toglie i tipi dalla sottoscrizione.
    Unsubscribe { events: Vec<String> },
    /// Risposta `pong`.
    Ping,
}

/// Mai il token: il `Debug` lo nasconde.
impl std::fmt::Debug for ClientMessage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ClientMessage::Auth { .. } => f.write_str("Auth { token: \"***\" }"),
            ClientMessage::Subscribe {
                events,
                resume_after,
            } => f
                .debug_struct("Subscribe")
                .field("events", events)
                .field("resume_after", resume_after)
                .finish(),
            ClientMessage::Unsubscribe { events } => f
                .debug_struct("Unsubscribe")
                .field("events", events)
                .finish(),
            ClientMessage::Ping => f.write_str("Ping"),
        }
    }
}

/// Un tipo chiesto e non permesso.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct DeniedType {
    /// Tipo del catalogo.
    #[serde(rename = "type")]
    pub kind: String,
    /// Sempre `forbidden`.
    pub code: String,
}

/// Messaggio del server: testo JSON con il campo `type`.
#[derive(Debug, Serialize, ToSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ServerMessage {
    /// Dopo un `auth` riuscito: la credenziale, senza segreti.
    Authenticated { credential: CredentialBody },
    /// Dopo ogni `subscribe`: i tipi sottoscritti (tutti, nell'ordine del
    /// catalogo), quelli negati e se la ripresa è riuscita.
    Subscribed {
        events: Vec<String>,
        denied: Vec<DeniedType>,
        resumed: bool,
    },
    /// Dopo un `subscribe` senza ripresa: chiamate aperte e stati degli
    /// interni, solo per i tipi sottoscritti e con la vista dei numeri della
    /// connessione.
    Snapshot {
        available: bool,
        #[schema(value_type = Vec<CallEventView>)]
        calls: Vec<serde_json::Value>,
        extensions: Vec<ExtensionStateData>,
    },
    /// Un evento sottoscritto, in ordine di `id`.
    Event { event: EventEnvelope },
    /// Risposta a `ping`.
    Pong,
}

/// Chiusura del server: codice e motivo (solo il codice in inglese).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Close {
    pub code: u16,
    pub reason: &'static str,
}

impl Close {
    pub const SHUTTING_DOWN: Close = Close::new(1001, "shutting_down");
    pub const INTERNAL: Close = Close::new(1011, "internal");
    pub const INVALID_MESSAGE: Close = Close::new(4400, "invalid_message");
    pub const UNAUTHENTICATED: Close = Close::new(4401, "unauthenticated");
    pub const TOKEN_EXPIRED: Close = Close::new(4401, "token_expired");
    pub const TOKEN_REVOKED: Close = Close::new(4401, "token_revoked");
    pub const APPLICATION_DISABLED: Close = Close::new(4401, "application_disabled");
    pub const AUTH_TIMEOUT: Close = Close::new(4408, "auth_timeout");
    pub const HEARTBEAT_TIMEOUT: Close = Close::new(4408, "heartbeat_timeout");
    pub const LAGGED: Close = Close::new(4410, "lagged");
    pub const RATE_LIMITED: Close = Close::new(4429, "rate_limited");
    pub const TOO_MANY_CONNECTIONS: Close = Close::new(4429, "too_many_connections");

    const fn new(code: u16, reason: &'static str) -> Self {
        Self { code, reason }
    }

    /// La chiusura di una credenziale rifiutata, dal codice dell'errore v1.
    fn of_rejection(error: &ApiError) -> Self {
        match error.code {
            "token_expired" => Self::TOKEN_EXPIRED,
            "token_revoked" => Self::TOKEN_REVOKED,
            "application_disabled" => Self::APPLICATION_DISABLED,
            "rate_limited" => Self::RATE_LIMITED,
            "internal" => Self::INTERNAL,
            _ => Self::UNAUTHENTICATED,
        }
    }
}

/// Ciò che decide se un evento va a una connessione.
#[derive(Debug, Clone, Copy)]
pub struct ConnView<'a> {
    /// Slug del tenant della credenziale.
    pub tenant: &'a str,
    /// Tipi sottoscritti e permessi, ciascuno con il `seq` già coperto
    /// dall'istantanea mandata quando il tipo è stato aggiunto: un tipo
    /// aggiunto dopo non fa perdere nulla a quelli che c'erano già.
    pub subscribed: &'a BTreeMap<&'static str, u64>,
    /// `PersonalData: Lettura`: vista `full`, altrimenti `masked`.
    pub numbers_visible: bool,
    /// `seq` dell'ultimo evento già esaminato dalla connessione.
    pub last_seq: u64,
}

/// La busta da mandare a `conn`, se l'evento le spetta: stesso tenant (slug
/// uguale, mai un prefisso), tipo sottoscritto, `seq` oltre l'ultimo
/// esaminato e oltre l'istantanea del tipo; vista `full` o `masked` secondo
/// i permessi della connessione.
pub fn deliverable<'a>(conn: &ConnView<'_>, event: &'a PublishedEvent) -> Option<&'a str> {
    let covered = *conn.subscribed.get(event.kind)?;
    if event.tenant != conn.tenant || event.seq <= conn.last_seq.max(covered) {
        return None;
    }
    Some(if conn.numbers_visible {
        &event.full
    } else {
        &event.masked
    })
}

/// Il messaggio `{"type": "event", "event": <busta>}` dalla busta già
/// serializzata dal bus (la stessa forma di [`ServerMessage::Event`]).
fn event_frame(envelope: &str) -> String {
    format!(r#"{{"type":"event","event":{envelope}}}"#)
}

/// Apertura del WebSocket: credenziale prima dell'upgrade (risposte HTTP
/// con l'errore unico), poi la connessione nel suo task.
pub async fn events_ws(
    State(state): State<AppState>,
    ws: Result<WebSocketUpgrade, WebSocketUpgradeRejection>,
    headers: HeaderMap,
    uri: Uri,
    client: Option<Extension<ClientAddr>>,
) -> Response {
    let ip = client.map(|Extension(client)| client.0);
    let credential = match authenticate_ws_upgrade(&state, &headers, &uri, ip).await {
        Ok(credential) => credential,
        Err(error) => return error.into_response(),
    };
    let Ok(ws) = ws else {
        // Non è un'apertura WebSocket: senza credenziale vale il 401 delle
        // altre rotte.
        return match credential {
            None => ApiError::unauthenticated(),
            Some(_) => ApiError::new(
                StatusCode::BAD_REQUEST,
                "validation",
                "Questa rotta accetta solo connessioni WebSocket.",
            ),
        }
        .into_response();
    };
    let timings = state.services.events().protocol_timings();
    // Il tenant atteso vale anche per il token del messaggio `auth`.
    let expected_tenant = tenant_header(&headers).map(str::to_string);
    ws.on_upgrade(move |socket| async move {
        let mut connection = Connection {
            state,
            ip,
            expected_tenant,
            tenant: None,
            token: None,
            subscribed: BTreeMap::new(),
            numbers_visible: false,
            last_seq: 0,
            events: None,
            timings,
        };
        if let Some(tenant) = credential {
            connection.set_credential(tenant);
        }
        connection.run(socket).await;
    })
}

/// Una connessione. Niente `Debug`: tiene la credenziale (e il token del
/// primo messaggio).
struct Connection {
    state: AppState,
    ip: Option<IpAddr>,
    /// `Yggdrasil-Tenant` dell'apertura, se c'era.
    expected_tenant: Option<String>,
    tenant: Option<V1Tenant>,
    /// Token del primo messaggio, per rileggere la credenziale.
    #[allow(dead_code)]
    token: Option<String>,
    /// Tipo sottoscritto → `seq` dell'istantanea mandata quando è entrato.
    subscribed: BTreeMap<&'static str, u64>,
    numbers_visible: bool,
    last_seq: u64,
    /// Ricevitore del bus, aperto alla prima sottoscrizione.
    events: Option<broadcast::Receiver<Arc<PublishedEvent>>>,
    timings: ProtocolTimings,
}

/// Fine del servizio di una connessione: `Some` con la chiusura da mandare,
/// `None` se il client se n'è già andato.
type End = Option<Close>;

/// Prossimo evento del bus; mai, finché il ricevitore non è aperto.
async fn next_event(
    events: &mut Option<broadcast::Receiver<Arc<PublishedEvent>>>,
) -> Result<Arc<PublishedEvent>, RecvError> {
    match events {
        Some(events) => events.recv().await,
        None => std::future::pending().await,
    }
}

impl Connection {
    fn set_credential(&mut self, tenant: V1Tenant) {
        self.numbers_visible = rules::numbers_visible(&tenant.caller);
        self.tenant = Some(tenant);
    }

    async fn run(mut self, mut socket: WebSocket) {
        if let Err(Some(close)) = self.serve(&mut socket).await {
            let _ = socket
                .send(Message::Close(Some(CloseFrame {
                    code: close.code,
                    reason: close.reason.into(),
                })))
                .await;
        }
    }

    async fn serve(&mut self, socket: &mut WebSocket) -> Result<(), End> {
        if self.tenant.is_none() {
            self.await_auth(socket).await?;
        }
        loop {
            tokio::select! {
                frame = socket.recv() => {
                    let text = Self::text_of(frame)?;
                    if let Some(text) = text {
                        self.handle(socket, &text).await?;
                    }
                }
                event = next_event(&mut self.events) => match event {
                    Ok(event) => self.deliver(socket, &event).await?,
                    Err(RecvError::Lagged(_)) => return Err(Some(Close::LAGGED)),
                    Err(RecvError::Closed) => return Err(Some(Close::INTERNAL)),
                },
            }
        }
    }

    /// Il testo di un frame del client: `None` per i ping e i pong del
    /// protocollo; un frame binario non è un messaggio valido; chiusura o
    /// errore: il client se n'è andato.
    fn text_of(
        frame: Option<Result<Message, axum::Error>>,
    ) -> Result<Option<axum::extract::ws::Utf8Bytes>, End> {
        match frame {
            Some(Ok(Message::Text(text))) => Ok(Some(text)),
            Some(Ok(Message::Ping(_) | Message::Pong(_))) => Ok(None),
            Some(Ok(Message::Binary(_))) => Err(Some(Close::INVALID_MESSAGE)),
            Some(Ok(Message::Close(_)) | Err(_)) | None => Err(None),
        }
    }

    /// Modo 3: il primo messaggio deve essere `auth` entro il tempo.
    async fn await_auth(&mut self, socket: &mut WebSocket) -> Result<(), End> {
        let deadline = tokio::time::sleep(self.timings.auth);
        tokio::pin!(deadline);
        let text = loop {
            tokio::select! {
                () = &mut deadline => return Err(Some(Close::AUTH_TIMEOUT)),
                frame = socket.recv() => {
                    match Self::text_of(frame) {
                        Ok(Some(text)) => break text,
                        Ok(None) => {}
                        // Qualunque altro messaggio prima di `auth`.
                        Err(Some(_)) => return Err(Some(Close::UNAUTHENTICATED)),
                        Err(None) => return Err(None),
                    }
                }
            }
        };
        let Ok(ClientMessage::Auth { token }) = serde_json::from_str::<ClientMessage>(&text) else {
            return Err(Some(Close::UNAUTHENTICATED));
        };
        let tenant = authenticate_bearer_value(
            &self.state,
            &token,
            self.ip,
            self.expected_tenant.as_deref(),
        )
        .await
        .map_err(|error| Some(Close::of_rejection(&error)))?;
        let credential = credential_body(&self.state, &tenant)
            .await
            .map_err(|_| Some(Close::INTERNAL))?;
        self.token = Some(token);
        self.set_credential(tenant);
        send(socket, &ServerMessage::Authenticated { credential }).await
    }

    async fn handle(&mut self, socket: &mut WebSocket, text: &str) -> Result<(), End> {
        let message = serde_json::from_str::<ClientMessage>(text)
            .map_err(|_| Some(Close::INVALID_MESSAGE))?;
        match message {
            // Una sola volta e solo senza un'altra credenziale.
            ClientMessage::Auth { .. } => Err(Some(Close::INVALID_MESSAGE)),
            ClientMessage::Subscribe { events, .. } => self.subscribe(socket, &events).await,
            ClientMessage::Unsubscribe { events } => {
                for pattern in &events {
                    let types = catalog::expand(pattern).ok_or(Some(Close::INVALID_MESSAGE))?;
                    for t in types {
                        self.subscribed.remove(t.name);
                    }
                }
                Ok(())
            }
            ClientMessage::Ping => send(socket, &ServerMessage::Pong).await,
        }
    }

    async fn subscribe(&mut self, socket: &mut WebSocket, patterns: &[String]) -> Result<(), End> {
        let Some(tenant) = &self.tenant else {
            return Err(Some(Close::UNAUTHENTICATED));
        };
        let (allowed, denied) = rules::subscription(&tenant.caller, patterns)
            .map_err(|_| Some(Close::INVALID_MESSAGE))?;
        let slug = tenant.ctx.slug.as_str().to_string();
        let bus = self.state.services.events();
        // Il ricevitore prima dell'istantanea: nessun evento resta fra le
        // due. Per i tipi nuovi gli eventi già nell'istantanea si scartano
        // col `seq`; i tipi già sottoscritti tengono il loro limite e non
        // perdono gli eventi ancora in coda.
        if self.events.is_none() {
            self.events = Some(bus.subscribe());
        }
        let snapshot = bus.snapshot(&slug);
        for name in allowed {
            self.subscribed.entry(name).or_insert(snapshot.seq);
        }
        let subscribed = ServerMessage::Subscribed {
            events: CATALOG
                .iter()
                .filter(|t| self.subscribed.contains_key(t.name))
                .map(|t| t.name.to_string())
                .collect(),
            denied: denied
                .into_iter()
                .map(|name| DeniedType {
                    kind: name.to_string(),
                    code: "forbidden".to_string(),
                })
                .collect(),
            resumed: false,
        };
        send(socket, &subscribed).await?;
        let calls = if self.subscribed.keys().any(|t| t.starts_with("call.")) {
            snapshot
                .calls
                .into_iter()
                .map(|(full, masked)| if self.numbers_visible { full } else { masked })
                .collect()
        } else {
            Vec::new()
        };
        let extensions = if self.subscribed.contains_key("extension.state") {
            snapshot.extensions
        } else {
            Vec::new()
        };
        send(
            socket,
            &ServerMessage::Snapshot {
                available: snapshot.available,
                calls,
                extensions,
            },
        )
        .await
    }

    async fn deliver(&mut self, socket: &mut WebSocket, event: &PublishedEvent) -> Result<(), End> {
        let Some(tenant) = &self.tenant else {
            return Ok(());
        };
        let view = ConnView {
            tenant: tenant.ctx.slug.as_str(),
            subscribed: &self.subscribed,
            numbers_visible: self.numbers_visible,
            last_seq: self.last_seq,
        };
        let frame = deliverable(&view, event).map(event_frame);
        self.last_seq = self.last_seq.max(event.seq);
        match frame {
            Some(frame) => send_text(socket, frame).await,
            None => Ok(()),
        }
    }
}

async fn send(socket: &mut WebSocket, message: &ServerMessage) -> Result<(), End> {
    let text = serde_json::to_string(message).map_err(|error| {
        tracing::error!("messaggio del WebSocket degli eventi non serializzabile: {error}");
        Some(Close::INTERNAL)
    })?;
    send_text(socket, text).await
}

async fn send_text(socket: &mut WebSocket, text: String) -> Result<(), End> {
    socket
        .send(Message::Text(text.into()))
        .await
        .map_err(|_| None)
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use serde_json::json;

    use super::*;

    fn event(seq: u64, tenant: &str, kind: &'static str) -> PublishedEvent {
        PublishedEvent {
            seq,
            id: format!("b-{seq}"),
            tenant: tenant.to_string(),
            kind,
            full: format!(r#"{{"v":"full-{seq}"}}"#).into(),
            masked: format!(r#"{{"v":"masked-{seq}"}}"#).into(),
        }
    }

    #[test]
    fn deliverable_filters_tenant_type_seq_and_view() {
        let subscribed = BTreeMap::from([("call.started", 0), ("call.ended", 9)]);
        let conn = ConnView {
            tenant: "acme",
            subscribed: &subscribed,
            numbers_visible: false,
            last_seq: 5,
        };
        let ok = event(6, "acme", "call.started");
        assert_eq!(deliverable(&conn, &ok), Some(r#"{"v":"masked-6"}"#));
        let full = ConnView {
            numbers_visible: true,
            ..conn
        };
        assert_eq!(deliverable(&full, &ok), Some(r#"{"v":"full-6"}"#));
        for other in ["acme-100", "acm", "ACME", ""] {
            assert_eq!(deliverable(&conn, &event(7, other, "call.started")), None);
        }
        assert_eq!(deliverable(&conn, &event(7, "acme", "call.held")), None);
        // Oltre l'ultimo esaminato ma dentro l'istantanea del tipo.
        assert_eq!(deliverable(&conn, &event(9, "acme", "call.ended")), None);
        assert!(deliverable(&conn, &event(10, "acme", "call.ended")).is_some());
        assert_eq!(deliverable(&conn, &event(5, "acme", "call.started")), None);
        assert_eq!(deliverable(&conn, &event(1, "acme", "call.started")), None);
    }

    #[test]
    fn client_messages_parse_and_hide_the_token() {
        let auth: ClientMessage =
            serde_json::from_str(r#"{"type":"auth","token":"yggt_acme_x_segreto"}"#).unwrap();
        assert!(!format!("{auth:?}").contains("segreto"));
        let sub: ClientMessage =
            serde_json::from_str(r#"{"type":"subscribe","events":["call.*"]}"#).unwrap();
        assert!(matches!(
            sub,
            ClientMessage::Subscribe { ref events, resume_after: None } if events == &["call.*"]
        ));
        assert!(serde_json::from_str::<ClientMessage>(r#"{"type":"pong"}"#).is_err());
        assert!(serde_json::from_str::<ClientMessage>(r#"{"type":"ping"}"#).is_ok());
    }

    #[test]
    fn event_frame_matches_server_message() {
        let envelope = EventEnvelope {
            id: "b-1".to_string(),
            kind: "call.started".to_string(),
            at: "2026-12-10T09:15:00Z".to_string(),
            tenant: "acme".to_string(),
            data: json!({"call": {"id": "1.1"}}),
        };
        let raw = serde_json::to_string(&envelope).unwrap();
        let framed: serde_json::Value = serde_json::from_str(&event_frame(&raw)).unwrap();
        let typed = serde_json::to_value(ServerMessage::Event { event: envelope }).unwrap();
        assert_eq!(framed, typed);
        assert_eq!(
            serde_json::to_value(ServerMessage::Pong).unwrap(),
            json!({"type": "pong"})
        );
    }

    #[test]
    fn close_values() {
        let all = [
            (Close::SHUTTING_DOWN, 1001, "shutting_down"),
            (Close::INTERNAL, 1011, "internal"),
            (Close::INVALID_MESSAGE, 4400, "invalid_message"),
            (Close::UNAUTHENTICATED, 4401, "unauthenticated"),
            (Close::TOKEN_EXPIRED, 4401, "token_expired"),
            (Close::TOKEN_REVOKED, 4401, "token_revoked"),
            (Close::APPLICATION_DISABLED, 4401, "application_disabled"),
            (Close::AUTH_TIMEOUT, 4408, "auth_timeout"),
            (Close::HEARTBEAT_TIMEOUT, 4408, "heartbeat_timeout"),
            (Close::LAGGED, 4410, "lagged"),
            (Close::RATE_LIMITED, 4429, "rate_limited"),
            (Close::TOO_MANY_CONNECTIONS, 4429, "too_many_connections"),
        ];
        for (close, code, reason) in all {
            assert_eq!((close.code, close.reason), (code, reason));
        }
        let timings = ProtocolTimings::default();
        assert_eq!(timings.auth, Duration::from_secs(10));
        assert_eq!(timings.ping, Duration::from_secs(30));
        assert_eq!(timings.idle, Duration::from_secs(75));
        assert_eq!(timings.recheck, Duration::from_secs(30));
    }
}
