//! Rotte interne della Web CTI (Fase 4, pezzo 11, spec §10.1 e §14.2): gli
//! avvisi in tempo reale (WebSocket) e l'audio dei propri messaggi vocali.
//!
//! Le due [`PanelRoute`] con i loro motivi e il [`router`] montato in
//! `app.rs` accanto a `panel_files::router`, fuori dal middleware che rimanda
//! al login: un WebSocket risponde con lo stato HTTP. I controlli del §10.2
//! si fanno qui a mano, nell'ordine della spec e con i codici della spec
//! (tenant assente o non attivo 404, `Authorization` 401, origine 403,
//! sessione del tenant del percorso 401, `WebCti` sotto `Scrittura` 403,
//! tetto di connessioni 429), prima dell'upgrade e prima di leggere
//! qualunque dato. Le risposte d'errore sono testo breve in italiano.
//!
//! I percorsi stanno solo sotto `/{tenant}/cti/…` e non portano mai il numero
//! dell'interno: l'interno viene dalla sessione.

use std::collections::{BTreeSet, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use axum::Router;
use axum::extract::ws::rejection::WebSocketUpgradeRejection;
use axum::extract::ws::{CloseFrame, Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode, Uri, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum_extra::extract::cookie::SignedCookieJar;
use serde_json::{Value, json};
use tokio::sync::broadcast;
use tokio::sync::broadcast::error::RecvError;
use tokio::time::{Instant, MissedTickBehavior};
use yggdrasil_acl::{PanelRoute, check_permission};
use yggdrasil_db::{TenantSlug, TenantStatus, get_tenant};

use crate::auth::{SESSION_COOKIE_NAME, tenant_principal};
use crate::events::bus::PublishedEvent;
use crate::events::ws::Close;
use crate::services::ServiceError;
use crate::services::cti::{self, MAX_WS_PER_USER, topic_of, valid_id};
use crate::services::voicemail::{self, AudioUse};
use crate::tenant::{AppState, TenantContext};
use crate::ui_auth::{WEB_CTI_SCRITTURA, cross_site_headers};

inventory::submit! {
    PanelRoute {
        route: "GET /{tenant}/cti/events",
        reason: "avvisi in tempo reale della Web CTI, solo con la sessione",
    }
}
inventory::submit! {
    PanelRoute {
        route: "GET /{tenant}/cti/voicemail/{id}/audio",
        reason: "audio dei propri messaggi vocali per il lettore della Web CTI, solo con la sessione",
    }
}

/// Controllo di `available` del bus: il bus non avvisa i cambi, la
/// connessione li cerca a questo passo.
const AVAILABLE_POLL: Duration = Duration::from_secs(1);
/// Al più questi id di chiamata «già avvisati» per connessione: oltre, se
/// ne toglie uno per far posto al nuovo (un `call.ended` perso non fa
/// crescere la memoria, e le altre chiamate già avvisate restano note).
const MAX_NOTIFIED: usize = 256;
/// Dimensione massima di un frame del client: ogni messaggio chiude.
const MAX_CLIENT_FRAME: usize = 1024;

const SESSION_ENDED: Close = Close {
    code: 4401,
    reason: "session_ended",
};
const FORBIDDEN: Close = Close {
    code: 4403,
    reason: "forbidden",
};
const POLICY_VIOLATION: Close = Close {
    code: 1008,
    reason: "policy_violation",
};

/// Contatore degli id di connessione, solo per i log.
static CONNECTIONS: AtomicU64 = AtomicU64::new(0);

/// Le rotte interne della Web CTI, solo sotto `/{tenant}/cti/…`: le due del
/// pezzo 11 e il proxy SIP del telefono nel browser ([`crate::webrtc`]).
pub fn router(state: AppState) -> Router {
    Router::new()
        .route("/{tenant}/cti/events", get(events))
        .route("/{tenant}/cti/voicemail/{id}/audio", get(voicemail_audio))
        .with_state(state.clone())
        // Proxy SIP del telefono nel browser (pezzo 12a).
        .merge(crate::webrtc::router(state))
}

/// Rifiuto prima dell'upgrade: testo semplice breve, mai dettagli.
pub(crate) fn refuse(status: StatusCode, text: &'static str) -> Response {
    (status, [(header::CACHE_CONTROL, "no-store")], text).into_response()
}

fn not_found() -> Response {
    refuse(StatusCode::NOT_FOUND, "Non trovato.")
}

fn internal() -> Response {
    refuse(StatusCode::INTERNAL_SERVER_ERROR, "Errore interno.")
}

/// Chi ha superato i controlli del §10.2 (punti 1-5).
pub(crate) struct Access {
    pub(crate) ctx: TenantContext,
    pub(crate) user_id: String,
    /// Valore del cookie di sessione, per rileggere la sessione.
    pub(crate) cookie: String,
}

/// I controlli del §10.2 (punti 1-5) nell'ordine della spec: tenant
/// esistente e attivo (404), `Authorization` presente (401), origine
/// diversa (403), sessione del tenant del percorso senza cambio password da
/// fare (401), `WebCti` almeno `Scrittura` (403).
pub(crate) async fn authorize(
    state: &AppState,
    tenant: &str,
    jar: &SignedCookieJar,
    headers: &HeaderMap,
    uri: &Uri,
) -> Result<Access, Box<Response>> {
    let Ok(slug) = TenantSlug::parse(tenant) else {
        return Err(Box::new(not_found()));
    };
    match get_tenant(&state.mongo, &slug).await {
        Ok(Some(document)) if document.status == TenantStatus::Active => {}
        Ok(_) => return Err(Box::new(not_found())),
        Err(error) => {
            tracing::error!("Web CTI: tenant non leggibile: {error}");
            return Err(Box::new(internal()));
        }
    }
    if headers.contains_key(header::AUTHORIZATION) {
        return Err(Box::new(refuse(
            StatusCode::UNAUTHORIZED,
            "Accesso non autorizzato.",
        )));
    }
    if cross_site_headers(headers, uri) {
        return Err(Box::new(refuse(StatusCode::FORBIDDEN, "Accesso negato.")));
    }
    let Some(cookie) = jar.get(SESSION_COOKIE_NAME) else {
        return Err(Box::new(refuse(
            StatusCode::UNAUTHORIZED,
            "Accesso non autorizzato.",
        )));
    };
    let db = state.mongo.tenant(&slug);
    let principal = match tenant_principal(state, &slug, &db, cookie.value()).await {
        Ok(Some(principal)) if !principal.must_change_password => principal,
        Ok(_) => {
            return Err(Box::new(refuse(
                StatusCode::UNAUTHORIZED,
                "Accesso non autorizzato.",
            )));
        }
        // Già registrato nel log da `tenant_principal`.
        Err(_) => return Err(Box::new(internal())),
    };
    if check_permission(&principal.roles, principal.elevated, WEB_CTI_SCRITTURA).is_err() {
        return Err(Box::new(refuse(StatusCode::FORBIDDEN, "Accesso negato.")));
    }
    Ok(Access {
        ctx: TenantContext { slug, db },
        user_id: principal.user_id,
        cookie: cookie.value().to_string(),
    })
}

// ---------------------------------------------------------------------------
// WebSocket degli avvisi
// ---------------------------------------------------------------------------

/// `GET /{tenant}/cti/events`: controlli del §10.2, posto fra le connessioni
/// (al più [`MAX_WS_PER_USER`] per utente, chiave `cti:<user_id>`), poi la
/// connessione nel suo task.
async fn events(
    State(state): State<AppState>,
    Path(tenant): Path<String>,
    jar: SignedCookieJar,
    headers: HeaderMap,
    uri: Uri,
    ws: Result<WebSocketUpgrade, WebSocketUpgradeRejection>,
) -> Response {
    let bus = state.services.events();
    // Prima dell'accesso: un evento o un avviso che arriva mentre lo si
    // controlla non va perso.
    let events = bus.subscribe();
    let notices = bus.credential_notices();
    let access = match authorize(&state, &tenant, &jar, &headers, &uri).await {
        Ok(access) => access,
        Err(response) => return *response,
    };
    let key = format!("cti:{}", access.user_id);
    let slot = match bus.try_connect_limited(access.ctx.slug.as_str(), &key, MAX_WS_PER_USER) {
        Ok(slot) => slot,
        Err(_) => {
            return refuse(
                StatusCode::TOO_MANY_REQUESTS,
                "Troppe connessioni aperte: chiudine una.",
            );
        }
    };
    let Ok(ws) = ws else {
        return refuse(
            StatusCode::BAD_REQUEST,
            "Questa rotta accetta solo connessioni WebSocket.",
        );
    };
    let timings = bus.protocol_timings();
    let id = CONNECTIONS.fetch_add(1, Ordering::Relaxed) + 1;
    ws.max_message_size(MAX_CLIENT_FRAME)
        .max_frame_size(MAX_CLIENT_FRAME)
        .on_upgrade(move |socket| async move {
            tracing::debug!(
                "Web CTI: connessione {id} aperta (tenant {}, utente {})",
                access.ctx.slug.as_str(),
                access.user_id
            );
            let connection = Connection {
                state,
                ctx: access.ctx,
                user_id: access.user_id,
                cookie: access.cookie,
                id,
                events,
                notices: Some(notices),
                heartbeat: timings.heartbeat,
                coalesce: timings.coalesce,
                recheck: timings.recheck,
                write: timings.write,
                own: None,
                notified: HashSet::new(),
                pending: BTreeSet::new(),
                flush_at: None,
                last_sent: Instant::now(),
                available: false,
                _slot: slot,
            };
            connection.run(socket).await;
        })
}

/// Fine del servizio di una connessione: `Some` con la chiusura da mandare,
/// `None` se il client se n'è già andato.
type End = Option<Close>;

/// Una connessione. Niente `Debug`: tiene il cookie di sessione.
struct Connection {
    state: AppState,
    ctx: TenantContext,
    user_id: String,
    /// Cookie di sessione dell'apertura, per rileggere la sessione.
    cookie: String,
    /// Solo per i log.
    id: u64,
    events: broadcast::Receiver<std::sync::Arc<PublishedEvent>>,
    /// Avvisi sulle credenziali (slug del tenant); `None` a canale chiuso.
    notices: Option<broadcast::Receiver<String>>,
    heartbeat: Duration,
    coalesce: Duration,
    recheck: Duration,
    write: Duration,
    /// Interno legato adesso all'utente.
    own: Option<String>,
    /// Id delle chiamate già avvisate (§10.4): ne arrivano anche il
    /// passaggio di mano e il `call.ended`.
    notified: HashSet<String>,
    /// Argomenti raccolti e non ancora mandati (ordinati per nome).
    pending: BTreeSet<&'static str>,
    /// Quando mandare `changed`: 200 ms dal primo avviso raccolto.
    flush_at: Option<Instant>,
    /// Ultimo messaggio mandato (heartbeat).
    last_sent: Instant,
    /// `available` del bus all'ultimo controllo.
    available: bool,
    /// Posto fra le connessioni (si libera quando il task finisce).
    _slot: crate::events::bus::ConnectionGuard,
}

/// Fino a `at`; mai, senza scadenza.
async fn until(at: Option<Instant>) {
    match at {
        Some(at) => tokio::time::sleep_until(at).await,
        None => std::future::pending().await,
    }
}

/// Prossimo avviso sulle credenziali: `Some(slug)`, oppure `None` se ne
/// sono andati persi (si rilegge comunque); mai a canale chiuso.
async fn next_notice(notices: &mut Option<broadcast::Receiver<String>>) -> Option<String> {
    let Some(receiver) = notices else {
        return std::future::pending().await;
    };
    match receiver.recv().await {
        Ok(tenant) => Some(tenant),
        Err(RecvError::Lagged(_)) => None,
        Err(RecvError::Closed) => {
            *notices = None;
            std::future::pending().await
        }
    }
}

impl Connection {
    async fn run(mut self, mut socket: WebSocket) {
        let end = self.serve(&mut socket).await;
        let code = match &end {
            Err(Some(close)) => close.code,
            _ => 1005,
        };
        if let Err(Some(close)) = end {
            let frame = Message::Close(Some(CloseFrame {
                code: close.code,
                reason: close.reason.into(),
            }));
            let _ = tokio::time::timeout(self.write, socket.send(frame)).await;
        }
        tracing::debug!(
            "Web CTI: connessione {} chiusa, codice {code} (tenant {}, utente {})",
            self.id,
            self.ctx.slug.as_str(),
            self.user_id
        );
    }

    async fn serve(&mut self, socket: &mut WebSocket) -> Result<(), End> {
        let shutdown = self.state.shutdown.clone();
        let bus = self.state.services.events().clone();
        self.available = bus.available();
        self.own = cti::own_extension(&self.ctx, &self.user_id)
            .await
            .map_err(|_| Some(Close::INTERNAL))?
            .map(|own| own.number);
        self.hello(socket).await?;
        let start = Instant::now();
        let mut recheck = tokio::time::interval_at(start + self.recheck, self.recheck);
        recheck.set_missed_tick_behavior(MissedTickBehavior::Delay);
        let mut poll = tokio::time::interval_at(start + AVAILABLE_POLL, AVAILABLE_POLL);
        poll.set_missed_tick_behavior(MissedTickBehavior::Delay);
        loop {
            let heartbeat_at = self.last_sent + self.heartbeat;
            tokio::select! {
                biased;
                () = shutdown.cancelled() => return Err(Some(Close::SHUTTING_DOWN)),
                notice = next_notice(&mut self.notices) => {
                    if notice.is_none_or(|slug| slug == self.ctx.slug.as_str()) {
                        self.reread(socket).await?;
                    }
                }
                _ = recheck.tick() => self.reread(socket).await?,
                () = until(self.flush_at) => self.flush(socket).await?,
                _ = poll.tick() => {
                    let available = bus.available();
                    if available != self.available {
                        self.available = available;
                        self.resync(socket).await?;
                    }
                }
                () = tokio::time::sleep_until(heartbeat_at) => {
                    self.send(socket, json!({"type": "heartbeat"})).await?;
                }
                frame = socket.recv() => match frame {
                    // Solo dal server al client: ogni messaggio chiude.
                    Some(Ok(Message::Text(_) | Message::Binary(_))) => {
                        return Err(Some(POLICY_VIOLATION));
                    }
                    // I ping ricevono il pong dal protocollo.
                    Some(Ok(Message::Ping(_) | Message::Pong(_))) => {}
                    // Un frame oltre `MAX_CLIENT_FRAME` è anch'esso un
                    // messaggio del client: 1008 come gli altri (§10.3).
                    Some(Err(error)) => return Err(read_error(error)),
                    Some(Ok(Message::Close(_))) | None => return Err(None),
                },
                event = self.events.recv() => match event {
                    Ok(event) => self.on_event(&event),
                    Err(RecvError::Lagged(_)) => self.resync(socket).await?,
                    Err(RecvError::Closed) => return Err(Some(Close::INTERNAL)),
                },
            }
        }
    }

    /// Un messaggio JSON di testo, con il tempo massimo di scrittura.
    async fn send(&mut self, socket: &mut WebSocket, message: Value) -> Result<(), End> {
        let text = message.to_string();
        match tokio::time::timeout(self.write, socket.send(Message::Text(text.into()))).await {
            Ok(Ok(())) => {
                self.last_sent = Instant::now();
                Ok(())
            }
            // Client andato o che non legge: il task finisce e libera il posto.
            _ => Err(None),
        }
    }

    async fn hello(&mut self, socket: &mut WebSocket) -> Result<(), End> {
        let message = json!({"type": "hello", "extension": self.own});
        self.send(socket, message).await
    }

    /// `resync`: gli avvisi raccolti non servono più, la pagina rilegge tutto.
    async fn resync(&mut self, socket: &mut WebSocket) -> Result<(), End> {
        self.pending.clear();
        self.flush_at = None;
        self.send(socket, json!({"type": "resync"})).await
    }

    /// `changed` con gli argomenti raccolti nella finestra.
    async fn flush(&mut self, socket: &mut WebSocket) -> Result<(), End> {
        self.flush_at = None;
        let topics: Vec<&str> = std::mem::take(&mut self.pending).into_iter().collect();
        if topics.is_empty() {
            return Ok(());
        }
        self.send(socket, json!({"type": "changed", "topics": topics}))
            .await
    }

    /// Rilegge sessione, livello `WebCti` e interno legato (§10.5).
    async fn reread(&mut self, socket: &mut WebSocket) -> Result<(), End> {
        match get_tenant(&self.state.mongo, &self.ctx.slug).await {
            Ok(Some(document)) if document.status == TenantStatus::Active => {}
            Ok(_) => return Err(Some(SESSION_ENDED)),
            // Errore passeggero: si riprova alla prossima rilettura.
            Err(_) => return Ok(()),
        }
        let principal =
            match tenant_principal(&self.state, &self.ctx.slug, &self.ctx.db, &self.cookie).await {
                Ok(Some(principal)) if !principal.must_change_password => principal,
                Ok(_) => return Err(Some(SESSION_ENDED)),
                Err(_) => return Ok(()),
            };
        if check_permission(&principal.roles, principal.elevated, WEB_CTI_SCRITTURA).is_err() {
            return Err(Some(FORBIDDEN));
        }
        let own = match cti::own_extension(&self.ctx, &principal.user_id).await {
            Ok(own) => own.map(|own| own.number),
            Err(_) => return Ok(()),
        };
        if own != self.own {
            self.own = own;
            self.notified.clear();
            self.pending.clear();
            self.flush_at = None;
            self.hello(socket).await?;
        }
        Ok(())
    }

    /// Un evento del bus: scartato se di un altro tenant o se non riguarda
    /// il proprio interno, altrimenti il suo argomento si raccoglie (§10.4).
    fn on_event(&mut self, event: &PublishedEvent) {
        if event.tenant != self.ctx.slug.as_str() {
            return;
        }
        let Some(own) = self.own.as_deref() else {
            return;
        };
        let Ok(envelope) = serde_json::from_str::<Value>(&event.full) else {
            return;
        };
        let Some(data) = envelope.get("data") else {
            return;
        };
        let call_id = if event.kind.starts_with("call.") {
            data.pointer("/call/id").and_then(Value::as_str)
        } else {
            None
        };
        let known = call_id.is_some_and(|id| self.notified.contains(id));
        let held_by_me = !known
            && call_id.is_some_and(|id| {
                self.state
                    .services
                    .calls()
                    .find(self.ctx.slug.as_str(), id)
                    .is_some_and(|call| call.held_by.as_deref() == Some(own))
            });
        let Some(topic) = topic_of(event.kind, data, own, known, held_by_me) else {
            return;
        };
        if let Some(id) = call_id {
            if event.kind == "call.ended" {
                self.notified.remove(id);
            } else {
                remember(&mut self.notified, id);
            }
        }
        self.pending.insert(topic.as_str());
        if self.flush_at.is_none() {
            self.flush_at = Some(Instant::now() + self.coalesce);
        }
    }
}

// ---------------------------------------------------------------------------
// Audio della segreteria
// ---------------------------------------------------------------------------

/// `GET /{tenant}/cti/voicemail/{id}/audio` (§14.2): controlli del §10.2
/// senza il tetto di connessioni, poi la casella del **proprio** interno
/// dalla sessione; id malformato o assente da quella casella: 404 uniforme.
async fn voicemail_audio(
    State(state): State<AppState>,
    Path((tenant, id)): Path<(String, String)>,
    jar: SignedCookieJar,
    headers: HeaderMap,
    uri: Uri,
) -> Response {
    let access = match authorize(&state, &tenant, &jar, &headers, &uri).await {
        Ok(access) => access,
        Err(response) => return *response,
    };
    let own = match cti::own_extension(&access.ctx, &access.user_id).await {
        Ok(Some(own)) => own.number,
        Ok(None) => return not_found(),
        Err(error) => return audio_error(error),
    };
    if !valid_id(&id) {
        return not_found();
    }
    let message = match voicemail::locate(&state, &access.ctx, &own, &id).await {
        Ok(message) => message,
        Err(error) => return audio_error(error),
    };
    match voicemail::audio(
        &state,
        &access.ctx,
        &own,
        message,
        &access.user_id,
        AudioUse::Listen,
    )
    .await
    {
        Ok(audio) => (
            StatusCode::OK,
            [
                (header::CONTENT_TYPE, audio.content_type),
                (header::CACHE_CONTROL, "no-store"),
                (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
                (header::CONTENT_DISPOSITION, "inline"),
            ],
            audio.data,
        )
            .into_response(),
        Err(error) => audio_error(error),
    }
}

/// Un errore di lettura del WebSocket: il frame del client oltre
/// `MAX_CLIENT_FRAME` (errore di capacità) chiude con 1008 come ogni altro
/// messaggio del client; il resto è un client andato, chiuso senza frame.
fn read_error(error: axum::Error) -> End {
    match error
        .into_inner()
        .downcast_ref::<tokio_tungstenite::tungstenite::Error>()
    {
        Some(tokio_tungstenite::tungstenite::Error::Capacity(_)) => Some(POLICY_VIOLATION),
        _ => None,
    }
}

/// Segna `id` fra le chiamate già avvisate. Al tetto `MAX_NOTIFIED` ne
/// toglie una sola per far posto (mai tutte: le altre perderebbero il loro
/// `call.ended`).
fn remember(notified: &mut HashSet<String>, id: &str) {
    if notified.contains(id) {
        return;
    }
    if notified.len() >= MAX_NOTIFIED
        && let Some(old) = notified.iter().next().cloned()
    {
        notified.remove(&old);
    }
    notified.insert(id.to_string());
}

/// L'errore del servizio come risposta: assente 404 (mai 403), cambiato
/// nel frattempo 409, il resto 500 senza dettagli.
fn audio_error(error: ServiceError) -> Response {
    match error {
        ServiceError::NotFound => not_found(),
        ServiceError::Modified => refuse(
            StatusCode::CONFLICT,
            "Il messaggio è cambiato nel frattempo.",
        ),
        other => {
            // Solo la variante o lo stato: i messaggi di `Invalid`,
            // `Unavailable` e `CallRefused` possono avere numeri o id.
            let kind = match &other {
                ServiceError::CallRefused { code, .. } => format!("rifiuto {code}"),
                ServiceError::Invalid { field, .. } | ServiceError::Malformed { field, .. } => {
                    format!("valore non valido in {field}")
                }
                other => format!("stato {}", other.status().as_u16()),
            };
            tracing::error!("Web CTI: ascolto della segreteria non riuscito: {kind}");
            internal()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    /// Al tetto si toglie una sola chiamata già avvisata, mai tutte: le
    /// altre conservano il loro `call.ended`.
    #[test]
    fn notified_drops_one_at_the_cap() {
        let mut notified = HashSet::new();
        for n in 0..MAX_NOTIFIED {
            remember(&mut notified, &format!("c{n}"));
        }
        assert_eq!(notified.len(), MAX_NOTIFIED);
        // Un id già noto non toglie niente.
        remember(&mut notified, "c0");
        assert_eq!(notified.len(), MAX_NOTIFIED);
        remember(&mut notified, "nuova");
        assert_eq!(notified.len(), MAX_NOTIFIED);
        assert!(notified.contains("nuova"));
        let kept = (0..MAX_NOTIFIED)
            .filter(|n| notified.contains(&format!("c{n}")))
            .count();
        assert_eq!(kept, MAX_NOTIFIED - 1);
    }

    /// `Modified` (il messaggio è cambiato fra la ricerca e la lettura) è
    /// 409; l'assente 404, mai 403; il resto 500 senza dettagli.
    #[test]
    fn audio_errors_map_to_status() {
        let status = |error| audio_error(error).status();
        assert_eq!(status(ServiceError::Modified), StatusCode::CONFLICT);
        assert_eq!(status(ServiceError::NotFound), StatusCode::NOT_FOUND);
        assert_eq!(
            status(ServiceError::Internal),
            StatusCode::INTERNAL_SERVER_ERROR
        );
    }

    /// Le rotte interne sono dichiarate con il loro motivo, e solo quelle
    /// sotto `/{tenant}/cti/`: le due del pezzo 11 e il proxy SIP del pezzo
    /// 12a.
    #[test]
    fn panel_routes_declared() {
        let declared: BTreeMap<&str, &str> = inventory::iter::<PanelRoute>()
            .filter(|route| route.route.contains(" /{tenant}/cti/"))
            .map(|route| (route.route, route.reason))
            .collect();
        assert_eq!(
            declared,
            BTreeMap::from([
                (
                    "GET /{tenant}/cti/events",
                    "avvisi in tempo reale della Web CTI, solo con la sessione"
                ),
                (
                    "GET /{tenant}/cti/voicemail/{id}/audio",
                    "audio dei propri messaggi vocali per il lettore della Web CTI, solo con la sessione"
                ),
                (
                    "GET /{tenant}/cti/sip",
                    "SIP su WebSocket del telefono nel browser, solo con la sessione"
                ),
            ])
        );
    }
}
