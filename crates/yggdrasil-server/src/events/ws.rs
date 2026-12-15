//! WebSocket degli eventi della v1 (`GET /api/v1/events`, spec §10): la
//! credenziale si controlla prima dell'upgrade (Bearer o sessione, con le
//! risposte HTTP dell'errore unico) oppure arriva nel primo messaggio `auth`;
//! poi un task per connessione legge il socket, il ricevitore del bus, gli
//! avvisi sulle credenziali e i timer (ping, heartbeat, rilettura,
//! scadenza, spegnimento) in un solo `select!`.
//!
//! Le regole (quali tipi può ricevere il chiamante, quale vista dei numeri)
//! stanno in `services::events`: qui si chiede e si consegna. Nessun log di
//! questo modulo riporta token, numeri o nomi; il motivo di una chiusura è
//! sempre e solo il codice in inglese.

use std::collections::{BTreeMap, VecDeque};
use std::net::IpAddr;
use std::sync::Arc;
use std::time::Duration;

use axum::Extension;
use axum::extract::State;
use axum::extract::ws::rejection::WebSocketUpgradeRejection;
use axum::extract::ws::{CloseFrame, Message, WebSocket, WebSocketUpgrade};
use axum::http::{HeaderMap, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};
use tokio::sync::broadcast;
use tokio::sync::broadcast::error::RecvError;
use tokio::time::{Instant, MissedTickBehavior};
use tokio_util::sync::CancellationToken;
use utoipa::ToSchema;

pub use super::bus::ProtocolTimings;
use super::bus::{ConnectionGuard, Envelope, PendingGuard, PublishedEvent, now_ms};
use super::catalog::{self, CATALOG};
use super::model::{CallEventView, EventEnvelope, ExtensionStateData, PresenceStateData};
use super::presence::PRESENCE_CHANGED;
use crate::ClientAddr;
use crate::api_v1::credential::{CredentialBody, credential_body};
use crate::api_v1::{
    ApiError, V1Caller, V1Tenant, authenticate_bearer_value, authenticate_ws_upgrade, bearer_token,
    recheck_credential, tenant_header,
};
use crate::services::events as rules;
use crate::tenant::AppState;

/// Dimensione massima di un messaggio (e di un frame) del client: oltre,
/// il lettore rifiuta e la connessione chiude con 1009.
pub const MAX_MESSAGE_BYTES: usize = 4096;
/// Messaggi del client al più in [`MESSAGE_WINDOW`]: oltre, 4429
/// `rate_limited`.
pub const MAX_MESSAGES: usize = 20;
/// Finestra del limite di frequenza dei messaggi del client.
pub const MESSAGE_WINDOW: Duration = Duration::from_secs(10);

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
    /// connessione. `presence` (la presenza di tutti gli interni) c'è solo
    /// con `presence.changed` sottoscritto, quindi con `Presence: Elenco`.
    Snapshot {
        available: bool,
        #[schema(value_type = Vec<CallEventView>)]
        calls: Vec<serde_json::Value>,
        extensions: Vec<ExtensionStateData>,
        #[serde(skip_serializing_if = "Option::is_none")]
        presence: Option<Vec<PresenceStateData>>,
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
    /// Messaggio oltre [`MAX_MESSAGE_BYTES`]: i Valori non danno un motivo
    /// per 1009, quindi vuoto.
    pub const MESSAGE_TOO_BIG: Close = Close::new(1009, "");
    pub const INTERNAL: Close = Close::new(1011, "internal");
    pub const INVALID_MESSAGE: Close = Close::new(4400, "invalid_message");
    pub const UNAUTHENTICATED: Close = Close::new(4401, "unauthenticated");
    pub const TOKEN_EXPIRED: Close = Close::new(4401, "token_expired");
    pub const TOKEN_REVOKED: Close = Close::new(4401, "token_revoked");
    pub const APPLICATION_DISABLED: Close = Close::new(4401, "application_disabled");
    pub const USER_DISABLED: Close = Close::new(4401, "user_disabled");
    pub const TOKEN_NOT_ALLOWED: Close = Close::new(4401, "token_not_allowed");
    pub const AUTH_TIMEOUT: Close = Close::new(4408, "auth_timeout");
    pub const HEARTBEAT_TIMEOUT: Close = Close::new(4408, "heartbeat_timeout");
    pub const LAGGED: Close = Close::new(4410, "lagged");
    pub const RATE_LIMITED: Close = Close::new(4429, "rate_limited");
    pub const TOO_MANY_CONNECTIONS: Close = Close::new(4429, "too_many_connections");

    const fn new(code: u16, reason: &'static str) -> Self {
        Self { code, reason }
    }

    /// La chiusura di una credenziale rifiutata, dal codice dell'errore v1.
    /// `password_change_required` (un token personale dell'utente che deve
    /// cambiare la password) chiude come `unauthenticated`, come per la
    /// sessione: la spec §11.5 non gli dà un codice proprio.
    fn of_rejection(error: &ApiError) -> Self {
        match error.code {
            "token_expired" => Self::TOKEN_EXPIRED,
            "token_revoked" => Self::TOKEN_REVOKED,
            "application_disabled" => Self::APPLICATION_DISABLED,
            "user_disabled" => Self::USER_DISABLED,
            "token_not_allowed" => Self::TOKEN_NOT_ALLOWED,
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
pub fn deliverable<'a>(conn: &ConnView<'_>, event: &'a PublishedEvent) -> Option<&'a Envelope> {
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

/// Chiave della credenziale per i limiti delle connessioni: `token:<id>`
/// per un'applicazione, `personal:<token_id>` per un token personale,
/// `user:<user_id>` per la sessione.
fn credential_key(caller: &V1Caller) -> String {
    match caller {
        V1Caller::Application(app) => format!("token:{}", app.token_id),
        V1Caller::Personal(personal) => format!("personal:{}", personal.token_id),
        V1Caller::Session { principal, .. } => format!("user:{}", principal.user_id),
    }
}

/// Istante della scadenza del token (di un'applicazione, se ne ha una; di
/// un token personale, sempre); la sessione non ne ha.
fn expiry_of(caller: &V1Caller) -> Option<Instant> {
    let expires_at = match caller {
        V1Caller::Application(app) => app.expires_at?,
        V1Caller::Personal(personal) => personal.expires_at,
        V1Caller::Session { .. } => return None,
    };
    let left = expires_at.timestamp_millis().saturating_sub(now_ms());
    Some(Instant::now() + Duration::from_millis(u64::try_from(left).unwrap_or(0)))
}

/// `id` di un evento → il suo `seq` (`<boot in esadecimale>-<seq>`).
fn seq_of(id: &str) -> Option<u64> {
    id.rsplit_once('-')?.1.parse().ok()
}

/// La chiusura di un errore di lettura del socket: 1009 per un messaggio
/// oltre il limite del lettore; ogni altro errore vuol dire client andato.
fn read_error(error: axum::Error) -> End {
    match error
        .into_inner()
        .downcast_ref::<tokio_tungstenite::tungstenite::Error>()
    {
        Some(tokio_tungstenite::tungstenite::Error::Capacity(_)) => Some(Close::MESSAGE_TOO_BIG),
        _ => None,
    }
}

/// Apertura del WebSocket: credenziale prima dell'upgrade (risposte HTTP
/// con l'errore unico), posto fra le connessioni (429 o, senza credenziale,
/// 503), poi la connessione nel suo task.
pub async fn events_ws(
    State(state): State<AppState>,
    ws: Result<WebSocketUpgrade, WebSocketUpgradeRejection>,
    headers: HeaderMap,
    uri: Uri,
    client: Option<Extension<ClientAddr>>,
) -> Response {
    let ip = client.map(|Extension(client)| client.0);
    let bus = state.services.events();
    // Prima della credenziale: un avviso che arriva mentre la si legge non
    // va perso.
    let notices = bus.credential_notices();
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
    let (slot, pending) = match &credential {
        Some(tenant) => {
            match bus.try_connect(tenant.ctx.slug.as_str(), &credential_key(&tenant.caller)) {
                Ok(slot) => (Some(slot), None),
                Err(_) => return ApiError::too_many_connections().into_response(),
            }
        }
        None => match bus.try_pending() {
            Some(pending) => (None, Some(pending)),
            None => return ApiError::unavailable().into_response(),
        },
    };
    // Il Bearer dell'apertura serve alla rilettura.
    let token = credential
        .as_ref()
        .and_then(|_| bearer_token(&headers))
        .map(str::to_string);
    let timings = bus.protocol_timings();
    // Il tenant atteso vale anche per il token del messaggio `auth`.
    let expected_tenant = tenant_header(&headers).map(str::to_string);
    ws.max_message_size(MAX_MESSAGE_BYTES)
        .max_frame_size(MAX_MESSAGE_BYTES)
        .on_upgrade(move |socket| async move {
            let mut connection = Connection {
                state,
                ip,
                expected_tenant,
                tenant: None,
                token,
                expires: None,
                subscribed: BTreeMap::new(),
                numbers_visible: false,
                last_seq: 0,
                events: None,
                notices: Some(notices),
                timings,
                slot,
                pending,
                last_frame: Instant::now(),
                recent: VecDeque::new(),
            };
            if let Some(tenant) = credential {
                connection.set_credential(tenant);
            }
            connection.run(socket).await;
        })
}

/// Una connessione. Niente `Debug`: tiene la credenziale e il token.
struct Connection {
    state: AppState,
    ip: Option<IpAddr>,
    /// `Yggdrasil-Tenant` dell'apertura, se c'era.
    expected_tenant: Option<String>,
    tenant: Option<V1Tenant>,
    /// Token del Bearer dell'apertura o del primo messaggio, per rileggere
    /// la credenziale.
    token: Option<String>,
    /// Scadenza del token: chiusura 4401 `token_expired` a quell'istante.
    expires: Option<Instant>,
    /// Tipo sottoscritto → `seq` dell'istantanea mandata quando è entrato
    /// (o dell'evento da cui è ripresa).
    subscribed: BTreeMap<&'static str, u64>,
    numbers_visible: bool,
    last_seq: u64,
    /// Ricevitore del bus, aperto alla prima sottoscrizione.
    events: Option<broadcast::Receiver<Arc<PublishedEvent>>>,
    /// Avvisi sulle credenziali (slug del tenant); `None` se il canale è
    /// chiuso.
    notices: Option<broadcast::Receiver<String>>,
    timings: ProtocolTimings,
    /// Posto fra le connessioni con credenziale (dopo `auth` nel modo 3).
    slot: Option<ConnectionGuard>,
    /// Posto fra quelle in attesa del primo messaggio (solo nel modo 3,
    /// fino ad `auth`).
    pending: Option<PendingGuard>,
    /// Ultimo frame ricevuto dal client (heartbeat).
    last_frame: Instant,
    /// Istanti degli ultimi messaggi del client (limite di frequenza).
    recent: VecDeque<Instant>,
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

/// Prossimo avviso sulle credenziali; mai, a canale chiuso.
async fn next_notice(notices: &mut Option<broadcast::Receiver<String>>) -> Option<String> {
    let Some(receiver) = notices else {
        return std::future::pending().await;
    };
    match receiver.recv().await {
        Ok(tenant) => Some(tenant),
        // Avvisi persi: si rilegge comunque.
        Err(RecvError::Lagged(_)) => None,
        Err(RecvError::Closed) => {
            *notices = None;
            std::future::pending().await
        }
    }
}

/// Fino a `at`; mai, senza scadenza.
async fn until(at: Option<Instant>) {
    match at {
        Some(at) => tokio::time::sleep_until(at).await,
        None => std::future::pending().await,
    }
}

impl Connection {
    fn set_credential(&mut self, tenant: V1Tenant) {
        self.numbers_visible = rules::numbers_visible(&tenant.caller);
        self.expires = expiry_of(&tenant.caller);
        self.tenant = Some(tenant);
    }

    async fn run(mut self, mut socket: WebSocket) {
        if let Err(Some(close)) = self.serve(&mut socket).await {
            let frame = Message::Close(Some(CloseFrame {
                code: close.code,
                reason: close.reason.into(),
            }));
            let _ = write(&mut socket, frame, self.timings.write).await;
        }
        // Qui il task finisce e i posti (guardie) si liberano.
    }

    async fn serve(&mut self, socket: &mut WebSocket) -> Result<(), End> {
        let shutdown = self.state.shutdown.clone();
        if self.tenant.is_none() {
            self.await_auth(socket, &shutdown).await?;
        }
        let start = Instant::now();
        let mut ping = tokio::time::interval_at(start + self.timings.ping, self.timings.ping);
        ping.set_missed_tick_behavior(MissedTickBehavior::Delay);
        let mut recheck =
            tokio::time::interval_at(start + self.timings.recheck, self.timings.recheck);
        recheck.set_missed_tick_behavior(MissedTickBehavior::Delay);
        loop {
            let idle_at = self.last_frame + self.timings.idle;
            // In ordine: spegnimento e credenziale prima di ogni altra cosa
            // (un avviso già arrivato vale prima del messaggio successivo).
            tokio::select! {
                biased;
                () = shutdown.cancelled() => return Err(Some(Close::SHUTTING_DOWN)),
                () = until(self.expires) => return Err(Some(Close::TOKEN_EXPIRED)),
                notice = next_notice(&mut self.notices) => {
                    let ours = self.tenant.as_ref().map(|t| t.ctx.slug.as_str());
                    if notice.is_none() || notice.as_deref() == ours {
                        self.recheck().await?;
                    }
                }
                _ = recheck.tick() => self.recheck().await?,
                () = tokio::time::sleep_until(idle_at) => {
                    return Err(Some(Close::HEARTBEAT_TIMEOUT));
                }
                _ = ping.tick() => {
                    write(socket, Message::Ping(Default::default()), self.timings.write).await?;
                }
                frame = socket.recv() => {
                    if let Some(text) = self.frame(frame)? {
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

    /// Un frame del client: il testo di un messaggio, `None` per i ping e i
    /// pong del protocollo. Ogni frame vale per l'heartbeat; ogni messaggio
    /// e ogni ping del client contano per il limite di frequenza. Un frame binario non è un
    /// messaggio valido; chiusura o errore: il client se n'è andato (1009
    /// se il messaggio supera il limite del lettore).
    fn frame(
        &mut self,
        frame: Option<Result<Message, axum::Error>>,
    ) -> Result<Option<axum::extract::ws::Utf8Bytes>, End> {
        let message = match frame {
            Some(Ok(message)) => message,
            Some(Err(error)) => return Err(read_error(error)),
            None => return Err(None),
        };
        self.last_frame = Instant::now();
        match message {
            Message::Text(text) => {
                self.count_message()?;
                Ok(Some(text))
            }
            // I ping del client contano come messaggi (un client può
            // mandarne a raffica); i pong rispondono ai ping del server.
            Message::Ping(_) => {
                self.count_message()?;
                Ok(None)
            }
            Message::Pong(_) => Ok(None),
            Message::Binary(_) => Err(Some(Close::INVALID_MESSAGE)),
            Message::Close(_) => Err(None),
        }
    }

    /// Al più [`MAX_MESSAGES`] messaggi in [`MESSAGE_WINDOW`].
    fn count_message(&mut self) -> Result<(), End> {
        let now = Instant::now();
        while self
            .recent
            .front()
            .is_some_and(|at| now.duration_since(*at) >= MESSAGE_WINDOW)
        {
            self.recent.pop_front();
        }
        if self.recent.len() >= MAX_MESSAGES {
            return Err(Some(Close::RATE_LIMITED));
        }
        self.recent.push_back(now);
        Ok(())
    }

    /// Modo 3: il primo messaggio deve essere `auth` entro il tempo.
    async fn await_auth(
        &mut self,
        socket: &mut WebSocket,
        shutdown: &CancellationToken,
    ) -> Result<(), End> {
        let deadline = tokio::time::sleep(self.timings.auth);
        tokio::pin!(deadline);
        let text = loop {
            tokio::select! {
                biased;
                () = shutdown.cancelled() => return Err(Some(Close::SHUTTING_DOWN)),
                () = &mut deadline => return Err(Some(Close::AUTH_TIMEOUT)),
                frame = socket.recv() => {
                    match self.frame(frame) {
                        Ok(Some(text)) => break text,
                        Ok(None) => {}
                        Err(Some(Close::MESSAGE_TOO_BIG)) => {
                            return Err(Some(Close::MESSAGE_TOO_BIG));
                        }
                        // Qualunque altro messaggio prima di `auth`.
                        Err(Some(_)) => return Err(Some(Close::UNAUTHENTICATED)),
                        Err(None) => return Err(None),
                    }
                }
            }
        };
        // Il primo messaggio è arrivato: la connessione non è più in attesa.
        self.pending = None;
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
        let slot = self
            .state
            .services
            .events()
            .try_connect(tenant.ctx.slug.as_str(), &credential_key(&tenant.caller))
            .map_err(Some)?;
        let credential = credential_body(&self.state, &tenant)
            .await
            .map_err(|_| Some(Close::INTERNAL))?;
        self.slot = Some(slot);
        self.token = Some(token);
        self.set_credential(tenant);
        send(
            socket,
            &ServerMessage::Authenticated { credential },
            self.timings.write,
        )
        .await
    }

    /// Rilegge la credenziale (§10.6): permessi e vista dei numeri di
    /// adesso; i tipi non più permessi escono dalla sottoscrizione senza
    /// messaggi; una credenziale non più valida chiude con il suo codice.
    async fn recheck(&mut self) -> Result<(), End> {
        let Some(current) = &self.tenant else {
            return Ok(());
        };
        let fresh = recheck_credential(&self.state, current, self.token.as_deref())
            .await
            .map_err(|error| Some(Close::of_rejection(&error)))?;
        let names: Vec<String> = self.subscribed.keys().map(|n| n.to_string()).collect();
        let (allowed, _) =
            rules::subscription(&fresh.caller, &names).map_err(|_| Some(Close::INTERNAL))?;
        self.subscribed.retain(|name, _| allowed.contains(name));
        self.set_credential(fresh);
        Ok(())
    }

    async fn handle(&mut self, socket: &mut WebSocket, text: &str) -> Result<(), End> {
        let message = serde_json::from_str::<ClientMessage>(text)
            .map_err(|_| Some(Close::INVALID_MESSAGE))?;
        match message {
            // Una sola volta e solo senza un'altra credenziale.
            ClientMessage::Auth { .. } => Err(Some(Close::INVALID_MESSAGE)),
            ClientMessage::Subscribe {
                events,
                resume_after,
            } => {
                self.subscribe(socket, &events, resume_after.as_deref())
                    .await
            }
            ClientMessage::Unsubscribe { events } => {
                for pattern in &events {
                    let types = catalog::expand(pattern).ok_or(Some(Close::INVALID_MESSAGE))?;
                    for t in types {
                        self.subscribed.remove(t.name);
                    }
                }
                Ok(())
            }
            ClientMessage::Ping => send(socket, &ServerMessage::Pong, self.timings.write).await,
        }
    }

    async fn subscribe(
        &mut self,
        socket: &mut WebSocket,
        patterns: &[String],
        resume_after: Option<&str>,
    ) -> Result<(), End> {
        let Some(tenant) = &self.tenant else {
            return Err(Some(Close::UNAUTHENTICATED));
        };
        let (allowed, denied) = rules::subscription(&tenant.caller, patterns)
            .map_err(|_| Some(Close::INVALID_MESSAGE))?;
        let slug = tenant.ctx.slug.as_str().to_string();
        let bus = self.state.services.events();
        // Il ricevitore prima dell'istantanea e della finestra di ripresa:
        // nessun evento resta fra le due. Gli eventi già nell'istantanea o
        // già mandati con la ripresa si scartano col `seq`; i tipi già
        // sottoscritti tengono il loro limite e non perdono gli eventi
        // ancora in coda.
        //
        // La ripresa vale solo al primo `subscribe` della connessione (che
        // apre il ricevitore): su un `subscribe` successivo `resume_after`
        // si ignora, perché gli eventi già in coda dei tipi sottoscritti
        // andrebbero persi saltando avanti; si risponde come senza ripresa.
        let first = self.events.is_none();
        if first {
            self.events = Some(bus.subscribe());
        }
        // Ripresa (§10.5): `id` nella finestra del tenant della credenziale.
        let replay = resume_after
            .filter(|_| first)
            .and_then(|id| Some((seq_of(id)?, bus.replay_after(&slug, id)?)));
        let (covered, snapshot) = match &replay {
            Some((from, _)) => (*from, None),
            None => {
                let snapshot = bus.snapshot(&slug);
                (snapshot.seq, Some(snapshot))
            }
        };
        for name in allowed {
            self.subscribed.entry(name).or_insert(covered);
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
            resumed: replay.is_some(),
        };
        send(socket, &subscribed, self.timings.write).await?;
        if let Some((_, missed)) = replay {
            // Con la sottoscrizione, i permessi e la vista di adesso.
            for event in missed {
                self.deliver(socket, &event).await?;
            }
            return Ok(());
        }
        let Some(snapshot) = snapshot else {
            return Ok(());
        };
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
        let presence = self
            .subscribed
            .contains_key(PRESENCE_CHANGED)
            .then_some(snapshot.presence);
        send(
            socket,
            &ServerMessage::Snapshot {
                available: snapshot.available,
                calls,
                extensions,
                presence,
            },
            self.timings.write,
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
        // Il messaggio `{"type": "event", "event": <busta>}` (la forma di
        // [`ServerMessage::Event`]) è già pronto nel bus, uguale per tutte
        // le connessioni.
        let frame = deliverable(&view, event).map(Envelope::frame);
        self.last_seq = self.last_seq.max(event.seq);
        match frame {
            Some(frame) => write(socket, Message::Text(frame), self.timings.write).await,
            None => Ok(()),
        }
    }
}

async fn send(socket: &mut WebSocket, message: &ServerMessage, limit: Duration) -> Result<(), End> {
    let text = serde_json::to_string(message).map_err(|error| {
        tracing::error!("messaggio del WebSocket degli eventi non serializzabile: {error}");
        Some(Close::INTERNAL)
    })?;
    send_text(socket, text, limit).await
}

async fn send_text(socket: &mut WebSocket, text: String, limit: Duration) -> Result<(), End> {
    write(socket, Message::Text(text.into()), limit).await
}

/// Ogni scrittura sul socket ha un tempo massimo: un client che non legge
/// (finestra TCP a zero) non tiene il task fermo per sempre. Allo scadere,
/// o con un errore, la connessione si abbandona senza chiusura (`None`):
/// il task finisce e libera il posto.
async fn write(socket: &mut WebSocket, message: Message, limit: Duration) -> Result<(), End> {
    match tokio::time::timeout(limit, socket.send(message)).await {
        Ok(Ok(())) => Ok(()),
        Ok(Err(_)) => Err(None),
        Err(_) => {
            tracing::debug!("scrittura sul WebSocket degli eventi oltre il tempo: abbandonata");
            Err(None)
        }
    }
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
        assert_eq!(
            deliverable(&conn, &ok).map(|e| &**e),
            Some(r#"{"v":"masked-6"}"#)
        );
        let full = ConnView {
            numbers_visible: true,
            ..conn
        };
        assert_eq!(
            deliverable(&full, &ok).map(|e| &**e),
            Some(r#"{"v":"full-6"}"#)
        );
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
        let framed: serde_json::Value =
            serde_json::from_str(Envelope::from(raw).frame().as_str()).unwrap();
        let typed = serde_json::to_value(ServerMessage::Event { event: envelope }).unwrap();
        assert_eq!(framed, typed);
        assert_eq!(
            serde_json::to_value(ServerMessage::Pong).unwrap(),
            json!({"type": "pong"})
        );
    }

    #[test]
    fn seq_of_event_ids() {
        assert_eq!(seq_of("19a2b3c-42"), Some(42));
        assert_eq!(seq_of("inventato"), None);
        assert_eq!(seq_of("0-x"), None);
    }

    #[test]
    fn close_values() {
        let all = [
            (Close::SHUTTING_DOWN, 1001, "shutting_down"),
            (Close::MESSAGE_TOO_BIG, 1009, ""),
            (Close::INTERNAL, 1011, "internal"),
            (Close::INVALID_MESSAGE, 4400, "invalid_message"),
            (Close::UNAUTHENTICATED, 4401, "unauthenticated"),
            (Close::TOKEN_EXPIRED, 4401, "token_expired"),
            (Close::TOKEN_REVOKED, 4401, "token_revoked"),
            (Close::APPLICATION_DISABLED, 4401, "application_disabled"),
            (Close::USER_DISABLED, 4401, "user_disabled"),
            (Close::TOKEN_NOT_ALLOWED, 4401, "token_not_allowed"),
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
        assert_eq!(timings.write, Duration::from_secs(10));
    }

    #[test]
    fn rejections_of_personal_tokens_close_with_their_code() {
        let cases = [
            (ApiError::token_expired(), Close::TOKEN_EXPIRED),
            (ApiError::token_revoked(), Close::TOKEN_REVOKED),
            (ApiError::user_disabled(), Close::USER_DISABLED),
            (ApiError::token_not_allowed(), Close::TOKEN_NOT_ALLOWED),
            (ApiError::password_change_required(), Close::UNAUTHENTICATED),
            (ApiError::unauthenticated(), Close::UNAUTHENTICATED),
        ];
        for (error, close) in cases {
            assert_eq!(Close::of_rejection(&error), close, "{}", error.code);
        }
    }
}
