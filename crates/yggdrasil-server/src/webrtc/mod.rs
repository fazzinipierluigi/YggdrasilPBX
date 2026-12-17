//! Proxy SIP su WebSocket del telefono nel browser (Fase 4, pezzo 12a,
//! spec §11-§12): rotta `GET /{tenant}/cti/sip`, montata da
//! [`crate::cti_routes::router`] accanto alle rotte della Web CTI, fuori dal
//! middleware che rimanda al login.
//!
//! L'apertura fa i controlli del §11.2 nell'ordine della spec (i punti 1-5
//! con [`crate::cti_routes::authorize`], come il pezzo 11), poi una
//! connessione verso il trasporto WebSocket di Asterisk per ogni connessione
//! del browser. Dal browser ad Asterisk ogni messaggio passa dalle regole di
//! [`sip`] e, se porta un digest, dalla firma di [`digest`] con la password
//! letta da MongoDB in quel momento; da Asterisk al browser l'inoltro è
//! senza modifiche. Il browser non conosce mai la password.
//!
//! Nei log solo id di connessione, slug, `user_id`, codici di chiusura,
//! conteggi e motivi (§11.9): mai messaggi SIP, numeri chiamati, `nonce`,
//! `response`, password, SDP.

pub mod digest;
pub mod sip;

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;

use axum::extract::ws::rejection::WebSocketUpgradeRejection;
use axum::extract::ws::{CloseFrame, Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode, Uri, header};
use axum::response::Response;
use axum::routing::get;
use axum::{Extension, Router};
use axum_extra::extract::cookie::SignedCookieJar;
use futures::{SinkExt, StreamExt};
use tokio::net::TcpStream;
use tokio::sync::broadcast;
use tokio::sync::broadcast::error::RecvError;
use tokio::time::{Instant, MissedTickBehavior};
use tokio_tungstenite::tungstenite;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};
use tokio_util::sync::CancellationToken;
use yggdrasil_acl::{PanelRoute, check_permission};
use yggdrasil_db::{TenantStatus, get_tenant};
use yggdrasil_telephony::extension::{find_extension, web_active};
use yggdrasil_telephony::security::{Cidr, canonical_ip};

use crate::auth::tenant_principal;
use crate::cti_routes::{authorize, refuse};
use crate::events::bus::ConnectionGuard;
use crate::events::ws::Close;
use crate::proxy::{ClientAddr, ClientScheme};
use crate::services::audit::{self, WEBRTC_CONNECT, WEBRTC_REFUSED};
use crate::services::cti;
use crate::tenant::{AppState, TenantContext};
use crate::ui_auth::WEB_CTI_SCRITTURA;
use sip::{DeviceId, RateLimiter, Rewrite, Violation};

inventory::submit! {
    PanelRoute {
        route: "GET /{tenant}/cti/sip",
        reason: "SIP su WebSocket del telefono nel browser, solo con la sessione",
    }
}

/// Frame più lungo accettato dal browser (§11.4): oltre, chiusura 1009.
pub const MAX_FRAME: usize = 16 * 1024;
/// Intestazioni al più in un messaggio SIP (§11.5): oltre, `malformed`.
pub const MAX_HEADERS: usize = 100;
/// Finestra della frequenza delle richieste, in secondi (§11.5).
pub const RATE_WINDOW_S: u64 = 10;
/// Richieste al più per connessione in [`RATE_WINDOW_S`] (§11.5).
pub const RATE_MAX: usize = 30;
/// `INVITE` iniziali al più al minuto per connessione (§11.5).
pub const INVITES_PER_MIN: usize = 10;
/// Aperture al più al minuto per utente (§11.2 punto 10).
pub const OPENS_PER_MIN: usize = 10;
/// Connessioni SIP aperte al più per utente, chiave `sip:<user_id>` (§11.2
/// punto 10).
pub const MAX_SIP_PER_USER: usize = 5;
/// Ping WebSocket verso il browser e verso Asterisk, in secondi (§11.4).
pub const PING_S: u64 = 25;
/// Nessun frame dal browser per tanto, in secondi: chiusura 1001 (§11.4).
pub const IDLE_S: u64 = 90;
/// Attesa massima della connessione verso Asterisk, in secondi (§11.3).
pub const UPSTREAM_TIMEOUT_S: u64 = 5;
/// Passo della rilettura di sessione, permesso e interno, in secondi
/// (§11.8).
pub const RECHECK_S: u64 = 30;

/// Richiesta senza il sottoprotocollo `sip` (§11.2 punto 6).
pub const BAD_REQUEST: &str = "Richiesta non valida.";
/// Richiesta non in TLS e non da loopback (§11.2 punto 7).
pub const NOT_SECURE: &str = "Serve il pannello in HTTPS.";
/// Richiesta che non è un upgrade WebSocket (§11.2 punto 11).
pub const ONLY_WEBSOCKET: &str = "Questa rotta accetta solo connessioni WebSocket.";
/// Chiusura per una connessione più recente dello stesso utente (§11.7).
/// 4401 e 4403 sono quelli del pezzo 11.
pub const CLOSE_REPLACED: u16 = 4409;
/// Chiusura per interno scollegato, browser spento o postazione (§11.8).
pub const CLOSE_DEVICE_GONE: u16 = 4410;

/// Chiusure della connessione (§11.8).
const SESSION_ENDED: Close = Close {
    code: 4401,
    reason: "session_ended",
};
const FORBIDDEN: Close = Close {
    code: 4403,
    reason: "forbidden",
};
const REPLACED: Close = Close {
    code: CLOSE_REPLACED,
    reason: "replaced",
};
const DEVICE_GONE: Close = Close {
    code: CLOSE_DEVICE_GONE,
    reason: "device_gone",
};
const POLICY_VIOLATION: Close = Close {
    code: 1008,
    reason: "policy_violation",
};
const UPSTREAM_UNAVAILABLE: Close = Close {
    code: 1011,
    reason: "upstream_unavailable",
};
const IDLE: Close = Close {
    code: 1001,
    reason: "idle",
};

/// Finestra delle aperture per utente (§11.2 punto 10).
const OPEN_WINDOW: Duration = Duration::from_secs(60);

/// Contatore degli id di connessione, solo per i log.
static CONNECTIONS: AtomicU64 = AtomicU64::new(0);

/// Chiave di un utente: slug del tenant e `user_id`.
type UserKey = (String, String);

/// La connessione attiva di un utente (§11.7): id e il segnale che la
/// chiude con 4409 quando un'altra prende il suo posto.
struct Active {
    id: u64,
    replaced: CancellationToken,
}

/// Registro in memoria delle connessioni attive, una per utente.
static ACTIVE: LazyLock<Mutex<HashMap<UserKey, Active>>> = LazyLock::new(Default::default);

/// Voci di [`OPENS`] oltre le quali un'apertura pulisce anche quelle degli
/// altri utenti.
const OPENS_SWEEP_AT: usize = 4096;

/// Aperture recenti per utente, per il tetto al minuto.
static OPENS: LazyLock<Mutex<HashMap<UserKey, VecDeque<Instant>>>> =
    LazyLock::new(Default::default);

/// La rotta del proxy, solo sotto `/{tenant}/cti/sip`.
pub fn router(state: AppState) -> Router {
    Router::new()
        .route("/{tenant}/cti/sip", get(open))
        .with_state(state)
}

/// Un'apertura in più per l'utente adesso: `false` oltre [`OPENS_PER_MIN`]
/// nell'ultimo minuto (l'apertura non conta).
fn allow_open(key: &UserKey, now: Instant) -> bool {
    let mut opens = crate::util::lock_unpoisoned(&OPENS);
    // Si pulisce solo la voce dell'utente; le altre solo quando le voci sono
    // tante (utenti che non riaprono più).
    if opens.len() >= OPENS_SWEEP_AT {
        opens.retain(|_, times| {
            sip::prune(times, now, OPEN_WINDOW);
            !times.is_empty()
        });
    }
    let times = opens.entry(key.clone()).or_default();
    sip::prune(times, now, OPEN_WINDOW);
    if times.len() >= OPENS_PER_MIN {
        return false;
    }
    times.push_back(now);
    true
}

/// La connessione `id` diventa quella attiva dell'utente. Restituisce il
/// segnale della propria chiusura e la connessione precedente, **non**
/// ancora chiusa: la chiude [`Claim::confirm`], la rimette al suo posto
/// [`Claim::undo`].
fn claim(key: &UserKey, id: u64) -> Claim {
    let replaced = CancellationToken::new();
    let previous = crate::util::lock_unpoisoned(&ACTIVE).insert(
        key.clone(),
        Active {
            id,
            replaced: replaced.clone(),
        },
    );
    Claim { replaced, previous }
}

/// Turni delle prese in carico per utente: claim, audit e conferma (o
/// ritiro) di un'apertura non si intrecciano con quelli di un'altra apertura
/// dello stesso utente. La voce sparisce quando nessuno la usa.
static TURNS: LazyLock<Mutex<HashMap<UserKey, Arc<tokio::sync::Mutex<()>>>>> =
    LazyLock::new(Default::default);

/// La presa in carico della connessione `id`, nel turno dell'utente:
/// `claim`, poi `record(took_over)` (l'audit), poi la conferma che chiude la
/// precedente con 4409 o, se `record` dà `false`, il ritiro che la rimette
/// al suo posto. Restituisce il segnale della propria chiusura; `None` se
/// l'audit non è stato scritto.
async fn take_over(
    key: &UserKey,
    id: u64,
    record: impl AsyncFnOnce(bool) -> bool,
) -> Option<CancellationToken> {
    let turn = crate::util::lock_unpoisoned(&TURNS)
        .entry(key.clone())
        .or_default()
        .clone();
    let token = {
        let _turn = turn.lock().await;
        let claim = claim(key, id);
        if record(claim.took_over()).await {
            Some(claim.confirm())
        } else {
            claim.undo(key, id);
            None
        }
    };
    let mut turns = crate::util::lock_unpoisoned(&TURNS);
    // Solo la mappa e questa apertura lo tengono: nessuno aspetta il turno.
    if Arc::strong_count(&turn) == 2 {
        turns.remove(key);
    }
    token
}

/// Una presa in carico in attesa dell'audit.
struct Claim {
    replaced: CancellationToken,
    previous: Option<Active>,
}

impl Claim {
    /// Prende il posto di un'altra connessione.
    fn took_over(&self) -> bool {
        self.previous.is_some()
    }

    /// Audit scritto: la precedente chiude con 4409.
    fn confirm(self) -> CancellationToken {
        if let Some(previous) = self.previous {
            previous.replaced.cancel();
        }
        self.replaced
    }

    /// Audit non scritto: la precedente torna la connessione attiva (se
    /// nel frattempo non ne è arrivata un'altra).
    fn undo(self, key: &UserKey, id: u64) {
        let mut active = crate::util::lock_unpoisoned(&ACTIVE);
        if active.get(key).is_some_and(|active| active.id == id) {
            match self.previous {
                Some(previous) => {
                    active.insert(key.clone(), previous);
                }
                None => {
                    active.remove(key);
                }
            }
        }
    }
}

/// Toglie la connessione `id` dal registro, se è ancora quella attiva.
fn release(key: &UserKey, id: u64) {
    let mut active = crate::util::lock_unpoisoned(&ACTIVE);
    if active.get(key).is_some_and(|active| active.id == id) {
        active.remove(key);
    }
}

/// `Sec-WebSocket-Protocol` contiene `sip` (§11.2 punto 6).
fn wants_sip(headers: &HeaderMap) -> bool {
    headers
        .get_all(header::SEC_WEBSOCKET_PROTOCOL)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(','))
        .any(|protocol| protocol.trim() == "sip")
}

/// Trasporto sicuro (§11.2 punto 7): TLS (diretto o da un proxy fidato) o
/// client in loopback. Senza le estensioni della richiesta: non sicuro. La
/// usa anche `ui_webrtc_config` (spec 12 §17.2).
pub(crate) fn secure(addr: Option<ClientAddr>, scheme: Option<ClientScheme>) -> bool {
    scheme == Some(ClientScheme::Https)
        || addr.is_some_and(|ClientAddr(ip)| canonical_ip(ip).is_loopback())
}

/// Il client è in una delle «Reti ammesse» (vuote: da qualsiasi indirizzo).
/// Una rete illeggibile non ammette nessuno; un client sconosciuto nemmeno.
pub(crate) fn network_allowed(networks: &[String], addr: Option<ClientAddr>) -> bool {
    if networks.is_empty() {
        return true;
    }
    let Some(ClientAddr(ip)) = addr else {
        return false;
    };
    let ip = canonical_ip(ip);
    networks
        .iter()
        .filter_map(|network| Cidr::parse(network).ok())
        .any(|network| network.contains(ip))
}

/// `GET /{tenant}/cti/sip`: i controlli del §11.2 nell'ordine della spec,
/// poi la connessione nel suo task.
#[allow(clippy::too_many_arguments)]
async fn open(
    State(state): State<AppState>,
    Path(tenant): Path<String>,
    jar: SignedCookieJar,
    headers: HeaderMap,
    uri: Uri,
    client_addr: Option<Extension<ClientAddr>>,
    client_scheme: Option<Extension<ClientScheme>>,
    ws: Result<WebSocketUpgrade, WebSocketUpgradeRejection>,
) -> Response {
    let bus = state.services.events().clone();
    // Prima dell'accesso: un avviso che arriva mentre lo si controlla non va
    // perso.
    let notices = bus.credential_notices();
    // 1-5.
    let access = match authorize(&state, &tenant, &jar, &headers, &uri).await {
        Ok(access) => access,
        Err(response) => return *response,
    };
    // 6.
    if !wants_sip(&headers) {
        return refuse(StatusCode::BAD_REQUEST, BAD_REQUEST);
    }
    // 7.
    let client_addr = client_addr.map(|Extension(addr)| addr);
    let client_scheme = client_scheme.map(|Extension(scheme)| scheme);
    if !secure(client_addr, client_scheme) {
        return refuse(StatusCode::FORBIDDEN, NOT_SECURE);
    }
    // 8.
    let own = match cti::own_extension(&access.ctx, &access.user_id).await {
        Ok(Some(own)) if own.browser_enabled() => own,
        Ok(_) => return refuse(StatusCode::FORBIDDEN, "Accesso negato."),
        Err(_) => {
            tracing::error!(
                "SIP del browser: interno dell'utente non leggibile (tenant {})",
                access.ctx.slug.as_str()
            );
            return refuse(StatusCode::INTERNAL_SERVER_ERROR, "Errore interno.");
        }
    };
    // 9.
    if !network_allowed(&own.allowed_networks, client_addr) {
        return refuse(StatusCode::FORBIDDEN, "Accesso negato.");
    }
    // 10.
    let too_many = || {
        refuse(
            StatusCode::TOO_MANY_REQUESTS,
            "Troppe connessioni aperte: chiudine una.",
        )
    };
    let slug = access.ctx.slug.as_str().to_string();
    let Ok(slot) =
        bus.try_connect_limited(&slug, &format!("sip:{}", access.user_id), MAX_SIP_PER_USER)
    else {
        return too_many();
    };
    let key = (slug.clone(), access.user_id.clone());
    if !allow_open(&key, Instant::now()) {
        return too_many();
    }
    // 11.
    let Ok(ws) = ws else {
        return refuse(StatusCode::BAD_REQUEST, ONLY_WEBSOCKET);
    };
    let id = CONNECTIONS.fetch_add(1, Ordering::Relaxed) + 1;
    let device = DeviceId {
        user: yggdrasil_ari::web_endpoint(&slug, &own.number),
    };
    let ip = client_addr.map_or_else(
        || "sconosciuto".to_string(),
        |ClientAddr(ip)| canonical_ip(ip).to_string(),
    );
    let write = bus.protocol_timings().write;
    ws.protocols(["sip"])
        .max_message_size(MAX_FRAME)
        .max_frame_size(MAX_FRAME)
        .on_upgrade(move |socket| async move {
            let connection = Connection {
                state,
                ctx: access.ctx,
                user_id: access.user_id,
                cookie: access.cookie,
                key,
                id,
                number: own.number,
                device,
                ip,
                notices: Some(notices),
                write,
                rate: RateLimiter::default(),
                from_browser: 0,
                from_asterisk: 0,
                _slot: slot,
            };
            connection.run(socket).await;
        })
}

/// Connessione verso il trasporto WebSocket di Asterisk.
type Upstream = WebSocketStream<MaybeTlsStream<TcpStream>>;

/// Fine del servizio: `Some` con la chiusura da mandare al browser, `None`
/// se il browser se n'è già andato.
type End = Option<Close>;

/// Una connessione del proxy. Niente `Debug`: tiene il cookie di sessione.
struct Connection {
    state: AppState,
    ctx: TenantContext,
    user_id: String,
    /// Cookie di sessione dell'apertura, per rileggere la sessione.
    cookie: String,
    key: UserKey,
    /// Solo per i log.
    id: u64,
    /// Interno legato all'apertura.
    number: String,
    device: DeviceId,
    /// IP del client per l'audit.
    ip: String,
    /// Avvisi sulle credenziali (slug del tenant); `None` a canale chiuso.
    notices: Option<broadcast::Receiver<String>>,
    /// Tempo massimo di una scrittura.
    write: Duration,
    rate: RateLimiter,
    /// Messaggi inoltrati per verso, per i log.
    from_browser: u64,
    from_asterisk: u64,
    /// Posto fra le connessioni (si libera quando il task finisce).
    _slot: ConnectionGuard,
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
    async fn run(mut self, mut browser: WebSocket) {
        tracing::debug!(
            "SIP del browser: connessione {} aperta (tenant {}, utente {})",
            self.id,
            self.ctx.slug.as_str(),
            self.user_id
        );
        let mut upstream = None;
        let end = self.serve(&mut browser, &mut upstream).await;
        release(&self.key, self.id);
        if let Some(mut upstream) = upstream {
            // Chiusura completa: dopo il Close si leggono le risposte ancora in
            // arrivo fino al Close di Asterisk. Un socket chiuso con dati non
            // letti manda un RST, e il RST fa scartare ad Asterisk i frame
            // inoltrati poco prima e non ancora letti (visto in CI su
            // `violations_close_1008_with_audit`).
            let _ = tokio::time::timeout(self.write, async {
                let _ = upstream.close(None).await;
                while let Some(Ok(_)) = upstream.next().await {}
            })
            .await;
        }
        let code = match &end {
            Err(Some(close)) => close.code,
            _ => 1005,
        };
        if let Err(Some(close)) = end {
            let frame = Message::Close(Some(CloseFrame {
                code: close.code,
                reason: close.reason.into(),
            }));
            let _ = tokio::time::timeout(self.write, browser.send(frame)).await;
        }
        tracing::debug!(
            "SIP del browser: connessione {} chiusa, codice {code} (tenant {}, utente {}, \
             messaggi dal browser {}, da Asterisk {})",
            self.id,
            self.ctx.slug.as_str(),
            self.user_id,
            self.from_browser,
            self.from_asterisk
        );
    }

    async fn serve(
        &mut self,
        browser: &mut WebSocket,
        slot: &mut Option<Upstream>,
    ) -> Result<(), End> {
        let upstream = slot.insert(self.connect().await?);
        // La presa in carico si prepara, l'audit si scrive, e solo dopo la
        // finestra precedente chiude con 4409: se l'audit non si scrive la
        // precedente resta la connessione attiva.
        let (db, user_id, number, ip) = (&self.ctx.db, &self.user_id, &self.number, &self.ip);
        let recorded = take_over(&self.key, self.id, async |took_over| {
            let subject = format!("extension {number} ip {ip} replaced {took_over}");
            audit::record(db, user_id, WEBRTC_CONNECT, &subject)
                .await
                .is_ok()
        })
        .await;
        let Some(replaced) = recorded else {
            tracing::error!(
                "SIP del browser: connessione {}: audit dell'apertura non scritto",
                self.id
            );
            // Come un Asterisk che non risponde: il client ritenta.
            return Err(Some(UPSTREAM_UNAVAILABLE));
        };
        let shutdown = self.state.shutdown.clone();
        let start = Instant::now();
        let mut last_frame = start;
        let recheck_every = Duration::from_secs(RECHECK_S);
        let mut recheck = tokio::time::interval_at(start + recheck_every, recheck_every);
        recheck.set_missed_tick_behavior(MissedTickBehavior::Delay);
        let ping_every = Duration::from_secs(PING_S);
        let mut ping = tokio::time::interval_at(start + ping_every, ping_every);
        ping.set_missed_tick_behavior(MissedTickBehavior::Delay);
        loop {
            let idle_at = last_frame + Duration::from_secs(IDLE_S);
            tokio::select! {
                biased;
                () = shutdown.cancelled() => return Err(Some(Close::SHUTTING_DOWN)),
                () = replaced.cancelled() => return Err(Some(REPLACED)),
                () = tokio::time::sleep_until(idle_at) => return Err(Some(IDLE)),
                notice = next_notice(&mut self.notices) => {
                    if notice.is_none_or(|slug| slug == self.ctx.slug.as_str()) {
                        self.reread().await?;
                    }
                }
                _ = recheck.tick() => self.reread().await?,
                _ = ping.tick() => {
                    self.send_browser(browser, Message::Ping(Default::default())).await?;
                    self.send_upstream(upstream, tungstenite::Message::Ping(Default::default()))
                        .await?;
                }
                frame = browser.recv() => match frame {
                    Some(Ok(Message::Text(text))) => {
                        last_frame = Instant::now();
                        self.forward_from_browser(upstream, text.as_str()).await?;
                    }
                    Some(Ok(Message::Binary(_))) => return Err(Some(POLICY_VIOLATION)),
                    Some(Ok(Message::Ping(_) | Message::Pong(_))) => last_frame = Instant::now(),
                    Some(Err(error)) => return Err(read_error(error)),
                    Some(Ok(Message::Close(_))) | None => return Err(None),
                },
                frame = upstream.next() => match frame {
                    Some(Ok(tungstenite::Message::Text(text))) => {
                        self.from_asterisk += 1;
                        self.send_browser(browser, Message::Text(text.as_str().into())).await?;
                    }
                    Some(Ok(tungstenite::Message::Binary(data))) => {
                        self.from_asterisk += 1;
                        self.send_browser(browser, Message::Binary(data)).await?;
                    }
                    Some(Ok(tungstenite::Message::Ping(_) | tungstenite::Message::Pong(_)
                        | tungstenite::Message::Frame(_))) => {}
                    Some(Ok(tungstenite::Message::Close(_)) | Err(_)) | None => {
                        tracing::warn!(
                            "SIP del browser: connessione {}: Asterisk ha chiuso",
                            self.id
                        );
                        return Err(Some(UPSTREAM_UNAVAILABLE));
                    }
                },
            }
        }
    }

    /// La connessione verso Asterisk con il sottoprotocollo `sip`, entro
    /// [`UPSTREAM_TIMEOUT_S`] (§11.3); fallita: 1011.
    async fn connect(&self) -> Result<Upstream, End> {
        let unavailable = || {
            tracing::warn!(
                "SIP del browser: connessione {}: Asterisk non raggiungibile",
                self.id
            );
            Some(UPSTREAM_UNAVAILABLE)
        };
        let Some(ari) = self.state.ari.as_ref() else {
            return Err(unavailable());
        };
        let Ok(mut request) = ari.sip_ws_url().into_client_request() else {
            return Err(unavailable());
        };
        request.headers_mut().insert(
            header::SEC_WEBSOCKET_PROTOCOL,
            header::HeaderValue::from_static("sip"),
        );
        match tokio::time::timeout(
            Duration::from_secs(UPSTREAM_TIMEOUT_S),
            tokio_tungstenite::connect_async(request),
        )
        .await
        {
            Ok(Ok((upstream, _))) => Ok(upstream),
            _ => Err(unavailable()),
        }
    }

    /// Un messaggio del browser: regole, frequenza, firma, inoltro.
    async fn forward_from_browser(
        &mut self,
        upstream: &mut Upstream,
        text: &str,
    ) -> Result<(), End> {
        let checked = match sip::inspect(text, &self.device) {
            Ok(checked) => checked,
            Err(violation) => return Err(self.violation(violation).await),
        };
        if let Some(request) = &checked.request
            && !self.rate.allow(Instant::now(), request.initial_invite)
        {
            return Err(self.violation(Violation::Rate).await);
        }
        let outgoing = match (checked.rewrite, &checked.request) {
            (Rewrite::Sign(_), Some(request)) => {
                let password = self.password().await?;
                match digest::sign(text, &self.device, &request.uri, &request.method, &password) {
                    Ok(signed) => signed,
                    Err(violation) => return Err(self.violation(violation).await),
                }
            }
            _ => text.to_string(),
        };
        self.from_browser += 1;
        self.send_upstream(upstream, tungstenite::Message::text(outgoing))
            .await
    }

    /// La password del dispositivo letta adesso da MongoDB (§11.6): mai
    /// tenuta fra un messaggio e l'altro. Interno non più dell'utente o
    /// browser spento: 4410.
    async fn password(&self) -> Result<String, End> {
        match find_extension(&self.ctx.db, &self.number).await {
            Ok(Some(extension))
                if extension.user_id.as_deref() == Some(self.user_id.as_str())
                    && web_active(&extension) =>
            {
                Ok(extension
                    .webrtc
                    .map(|device| device.password)
                    .unwrap_or_default())
            }
            Ok(_) => Err(Some(DEVICE_GONE)),
            Err(_) => {
                tracing::error!(
                    "SIP del browser: connessione {}: interno non leggibile",
                    self.id
                );
                Err(Some(UPSTREAM_UNAVAILABLE))
            }
        }
    }

    /// Una violazione delle regole: audit `webrtc.refused` col motivo, log
    /// senza il messaggio, chiusura 1008.
    async fn violation(&self, violation: Violation) -> End {
        let reason = violation.reason();
        tracing::warn!(
            "SIP del browser: connessione {} chiusa per la violazione {reason} (tenant {}, \
             utente {})",
            self.id,
            self.ctx.slug.as_str(),
            self.user_id
        );
        let subject = format!("extension {} ip {} reason {reason}", self.number, self.ip);
        if audit::record(&self.ctx.db, &self.user_id, WEBRTC_REFUSED, &subject)
            .await
            .is_err()
        {
            tracing::error!(
                "SIP del browser: connessione {}: audit della violazione non scritto",
                self.id
            );
        }
        Some(POLICY_VIOLATION)
    }

    async fn send_browser(&self, browser: &mut WebSocket, message: Message) -> Result<(), End> {
        match tokio::time::timeout(self.write, browser.send(message)).await {
            Ok(Ok(())) => Ok(()),
            // Browser andato o che non legge.
            _ => Err(None),
        }
    }

    async fn send_upstream(
        &self,
        upstream: &mut Upstream,
        message: tungstenite::Message,
    ) -> Result<(), End> {
        match tokio::time::timeout(self.write, upstream.send(message)).await {
            Ok(Ok(())) => Ok(()),
            _ => Err(Some(UPSTREAM_UNAVAILABLE)),
        }
    }

    /// Rilegge sessione, livello `WebCti`, interno legato e browser (§11.8).
    /// Gli errori passeggeri si riprovano alla rilettura dopo.
    async fn reread(&mut self) -> Result<(), End> {
        match get_tenant(&self.state.mongo, &self.ctx.slug).await {
            Ok(Some(document)) if document.status == TenantStatus::Active => {}
            Ok(_) => return Err(Some(SESSION_ENDED)),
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
        match cti::own_extension(&self.ctx, &principal.user_id).await {
            Ok(Some(own)) if own.number == self.number && own.browser_enabled() => Ok(()),
            Ok(_) => Err(Some(DEVICE_GONE)),
            Err(_) => Ok(()),
        }
    }
}

/// Un errore di lettura del browser: il frame oltre [`MAX_FRAME`] chiude con
/// 1009; il resto è un browser andato, chiuso senza frame.
fn read_error(error: axum::Error) -> End {
    match error.into_inner().downcast_ref::<tungstenite::Error>() {
        Some(tungstenite::Error::Capacity(_)) => Some(Close::MESSAGE_TOO_BIG),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Ruling T5-b (M3): l'audit fallito rimette al suo posto la connessione
    /// precedente, che non riceve il 4409; quello riuscito la chiude.
    #[test]
    fn claim_undo_and_confirm() {
        let key = ("claim-test".to_string(), "u1".to_string());
        let first = claim(&key, 1).confirm();
        let failed = claim(&key, 2);
        assert!(failed.took_over());
        failed.undo(&key, 2);
        assert!(!first.is_cancelled());
        let second = claim(&key, 3);
        assert!(second.took_over());
        let second = second.confirm();
        assert!(first.is_cancelled());
        assert!(!second.is_cancelled());
        release(&key, 3);
        assert!(!claim(&key, 4).took_over());
        release(&key, 4);
    }

    /// Tre aperture concorrenti dello stesso utente, con l'audit di quella
    /// di mezzo che fallisce mentre la terza aspetta: alla fine resta una
    /// sola connessione viva e registrata, la prima chiude con 4409, la
    /// seconda non entra mai; nessun turno resta in memoria.
    #[tokio::test]
    async fn take_over_serialized_three_opens() {
        let key = ("take-over-test".to_string(), "u1".to_string());
        let first = take_over(&key, 1, async |took_over| !took_over)
            .await
            .expect("prima apertura");
        let (middle_started, started) = tokio::sync::oneshot::channel();
        let middle = {
            let key = key.clone();
            tokio::spawn(async move {
                take_over(&key, 2, async |_| {
                    let _ = middle_started.send(());
                    tokio::time::sleep(Duration::from_millis(100)).await;
                    false
                })
                .await
            })
        };
        started.await.unwrap();
        let third = {
            let key = key.clone();
            tokio::spawn(async move { take_over(&key, 3, async |took_over| took_over).await })
        };
        assert!(middle.await.unwrap().is_none());
        let third = third.await.unwrap().expect("terza apertura");
        assert!(
            first.is_cancelled(),
            "la prima resta viva fuori dal registro"
        );
        assert!(!third.is_cancelled());
        let active = crate::util::lock_unpoisoned(&ACTIVE);
        assert_eq!(active.get(&key).map(|active| active.id), Some(3));
        drop(active);
        release(&key, 3);
        assert!(!crate::util::lock_unpoisoned(&TURNS).contains_key(&key));
    }

    #[test]
    fn panel_route_declared() {
        let declared: Vec<&PanelRoute> = inventory::iter::<PanelRoute>()
            .filter(|route| route.route == "GET /{tenant}/cti/sip")
            .collect();
        assert_eq!(declared.len(), 1);
        assert_eq!(
            declared[0].reason,
            "SIP su WebSocket del telefono nel browser, solo con la sessione"
        );
    }

    #[test]
    fn texts_match_spec() {
        assert_eq!(BAD_REQUEST, "Richiesta non valida.");
        assert_eq!(NOT_SECURE, "Serve il pannello in HTTPS.");
        assert_eq!(
            ONLY_WEBSOCKET,
            "Questa rotta accetta solo connessioni WebSocket."
        );
        assert_eq!(MAX_FRAME, 16 * 1024);
        assert_eq!(MAX_HEADERS, 100);
        assert_eq!(RATE_WINDOW_S, 10);
        assert_eq!(RATE_MAX, 30);
        assert_eq!(INVITES_PER_MIN, 10);
        assert_eq!(OPENS_PER_MIN, 10);
        assert_eq!(MAX_SIP_PER_USER, 5);
        assert_eq!(PING_S, 25);
        assert_eq!(IDLE_S, 90);
        assert_eq!(UPSTREAM_TIMEOUT_S, 5);
        assert_eq!(RECHECK_S, 30);
        assert_eq!(CLOSE_REPLACED, 4409);
        assert_eq!(CLOSE_DEVICE_GONE, 4410);
    }
}
