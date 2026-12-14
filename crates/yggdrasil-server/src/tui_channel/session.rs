//! Una connessione del canale locale: `Hello`, login e logout, chiamate e
//! log seguiti.

use super::dispatch;
use crate::auth::SESSION_COOKIE_NAME;
use crate::login::{LoginError, create_tenant_session, dummy_password_verification};
use crate::platform_auth::{PLATFORM_SESSION_COOKIE_NAME, create_platform_session};
use crate::tenant::AppState;
use axum::http::{HeaderMap, HeaderValue, header};
use axum::response::IntoResponse;
use axum_extra::extract::cookie::SignedCookieJar;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::BufReader;
use tokio::net::UnixStream;
use tokio::net::unix::{OwnedReadHalf, OwnedWriteHalf};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use yggdrasil_auth::session::{
    PLATFORM_SESSIONS_COLLECTION, Session, TENANT_SESSIONS_COLLECTION, delete_session,
};
use yggdrasil_db::TenantSlug;
use yggdrasil_tui::{
    ClientMsg, FrameError, Identity, LogChunk, LogFollower, LogKind, LogPaths, MAX_FRAME,
    ManageError, Op, PROTOCOL_VERSION, ServerMsg, ServiceMode, read_frame, write_frame,
};
use yggdrasil_ui::server::{
    INVALID_CREDENTIALS, SERVICE_UNAVAILABLE, SESSION_MISSING, SETUP_REQUIRED,
};

/// Righe iniziali di un log seguito.
const LOG_INITIAL_LINES: usize = 500;
/// Cadenza della lettura dei log seguiti.
const LOG_POLL: Duration = Duration::from_millis(500);
/// Ogni quante letture dei log si verifica di nuovo la sessione di
/// piattaforma (una sessione revocata smette di ricevere righe).
const LOG_SESSION_CHECK_EVERY: u32 = 10;
/// Margine sotto [`MAX_FRAME`] per il resto del messaggio `LogLines`.
const LOG_FRAME_BUDGET: usize = MAX_FRAME - 1024;

/// Dati comuni a tutte le connessioni.
pub(super) struct Shared {
    pub state: AppState,
    pub mode: ServiceMode,
    pub logs: LogPaths,
}

/// Sessione della connessione dopo il login. Niente `Debug`: contiene il
/// token.
pub(super) enum Auth {
    Platform {
        token: String,
        cookie: HeaderValue,
    },
    Tenant {
        tenant: TenantSlug,
        token: String,
        cookie: HeaderValue,
        /// Sessione limitata: password da cambiare, solo `PasswordChange`.
        limited: bool,
    },
}

impl Auth {
    pub(super) fn cookie(&self) -> &HeaderValue {
        match self {
            Auth::Platform { cookie, .. } | Auth::Tenant { cookie, .. } => cookie,
        }
    }

    pub(super) fn tenant(&self) -> Option<&str> {
        match self {
            Auth::Platform { .. } => None,
            Auth::Tenant { tenant, .. } => Some(tenant.as_str()),
        }
    }

    /// La sessione deve prima cambiare la password.
    pub(super) fn limited(&self) -> bool {
        matches!(self, Auth::Tenant { limited: true, .. })
    }
}

struct Subscription {
    kind: LogKind,
    follower: LogFollower,
    /// L'ultima lettura ha trovato il file assente (già comunicato).
    missing: bool,
    /// L'ultima lettura è fallita (già nel log).
    failing: bool,
}

/// Messaggio non scritto: la connessione va chiusa.
struct Closed;

struct Connection {
    shared: Arc<Shared>,
    writer: OwnedWriteHalf,
    auth: Option<Auth>,
    subscriptions: Vec<Subscription>,
    polls: u32,
}

/// Serve una connessione fino alla sua chiusura (dal client, per un errore
/// di protocollo o allo shutdown); alla fine cancella la sessione.
pub(super) async fn run(stream: UnixStream, shared: Arc<Shared>, cancel: CancellationToken) {
    let (read, writer) = stream.into_split();
    let (tx, mut rx) = mpsc::channel(8);
    // Lettura in un task a parte: `read_frame` non si può interrompere a
    // metà messaggio, il ciclo qui sotto aspetta anche il timer dei log.
    let reader = tokio::spawn(read_loop(read, tx));
    let mut conn = Connection {
        shared,
        writer,
        auth: None,
        subscriptions: Vec::new(),
        polls: 0,
    };
    if conn.handshake(&mut rx, &cancel).await.is_ok() {
        conn.serve(&mut rx, &cancel).await;
    }
    conn.logout().await;
    reader.abort();
}

async fn read_loop(read: OwnedReadHalf, tx: mpsc::Sender<Result<ClientMsg, FrameError>>) {
    let mut reader = BufReader::new(read);
    loop {
        match read_frame::<_, ClientMsg>(&mut reader).await {
            Ok(Some(msg)) => {
                if tx.send(Ok(msg)).await.is_err() {
                    return;
                }
            }
            Ok(None) => return,
            Err(error) => {
                let _ = tx.send(Err(error)).await;
                return;
            }
        }
    }
}

type Incoming = mpsc::Receiver<Result<ClientMsg, FrameError>>;

impl Connection {
    async fn send(&mut self, msg: &ServerMsg) -> Result<(), Closed> {
        write_frame(&mut self.writer, msg).await.map_err(|error| {
            match error {
                FrameError::Io(_) => {}
                _ => tracing::warn!("canale locale della TUI: messaggio non inviato: {error}"),
            }
            Closed
        })
    }

    async fn bye(&mut self, message: &str) {
        let _ = self
            .send(&ServerMsg::Bye {
                message: message.to_string(),
            })
            .await;
    }

    /// Primo messaggio: `Hello` con la versione del protocollo.
    async fn handshake(
        &mut self,
        rx: &mut Incoming,
        cancel: &CancellationToken,
    ) -> Result<(), Closed> {
        let first = tokio::select! {
            msg = rx.recv() => msg,
            () = cancel.cancelled() => return Err(Closed),
        };
        match first {
            Some(Ok(ClientMsg::Hello { version })) if version == PROTOCOL_VERSION => {
                let mode = self.shared.mode;
                self.send(&ServerMsg::Hello {
                    version: PROTOCOL_VERSION,
                    mode,
                })
                .await
            }
            Some(Ok(ClientMsg::Hello { .. })) => {
                tracing::info!("canale locale della TUI: versione del protocollo diversa");
                self.bye("Versione del protocollo non supportata").await;
                Err(Closed)
            }
            Some(Ok(_)) => {
                tracing::info!("canale locale della TUI: primo messaggio diverso da Hello");
                self.bye("Primo messaggio atteso: Hello").await;
                Err(Closed)
            }
            Some(Err(error)) => {
                self.frame_error(&error).await;
                Err(Closed)
            }
            None => Err(Closed),
        }
    }

    async fn frame_error(&mut self, error: &FrameError) {
        match error {
            FrameError::Io(_) => {}
            FrameError::TooLong | FrameError::Malformed => {
                tracing::info!("canale locale della TUI: {error}, connessione chiusa");
                self.bye(&error.to_string()).await;
            }
        }
    }

    async fn serve(&mut self, rx: &mut Incoming, cancel: &CancellationToken) {
        let mut tick = tokio::time::interval(LOG_POLL);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            let outcome = tokio::select! {
                () = cancel.cancelled() => {
                    self.bye("Servizio in arresto").await;
                    return;
                }
                msg = rx.recv() => match msg {
                    None => return,
                    Some(Err(error)) => {
                        self.frame_error(&error).await;
                        return;
                    }
                    Some(Ok(msg)) => self.handle(msg).await,
                },
                _ = tick.tick(), if !self.subscriptions.is_empty() => self.poll_logs().await,
            };
            if outcome.is_err() {
                return;
            }
        }
    }

    async fn handle(&mut self, msg: ClientMsg) -> Result<(), Closed> {
        match msg {
            ClientMsg::Hello { .. } => {
                tracing::info!("canale locale della TUI: Hello ripetuto, ignorato");
                Ok(())
            }
            ClientMsg::Login {
                tenant,
                username,
                password,
            } => {
                let reply = self.login(tenant, &username, &password).await;
                self.send(&reply).await
            }
            ClientMsg::Logout => {
                self.logout().await;
                Ok(())
            }
            ClientMsg::Call { id, op } => {
                let name = op.name();
                let changes_password = matches!(op, Op::PasswordChange { .. });
                let result = match &self.auth {
                    None => Err(ManageError::general(SESSION_MISSING)),
                    // Sessione limitata: solo il cambio della password (la
                    // guardia delle rotte lo ripete, vedi
                    // `auth::PASSWORD_CHANGE_ROUTES`).
                    Some(auth) if auth.limited() && !changes_password => Err(ManageError::general(
                        yggdrasil_ui::users::PASSWORD_CHANGE_REQUIRED,
                    )),
                    Some(auth) => dispatch::call(&self.shared.state, auth, op).await,
                };
                if changes_password
                    && result.is_ok()
                    && let Some(Auth::Tenant { limited, .. }) = &mut self.auth
                {
                    *limited = false;
                }
                match &result {
                    Ok(_) => tracing::debug!("canale locale della TUI: {name} riuscita"),
                    Err(error) => tracing::info!(
                        "canale locale della TUI: {name} rifiutata: {}",
                        error.message
                    ),
                }
                self.send(&reply_within_frame(id, result, name)).await
            }
            ClientMsg::SubscribeLog { kind } => self.subscribe(kind).await,
            ClientMsg::UnsubscribeLog { kind } => {
                self.subscriptions.retain(|sub| sub.kind != kind);
                Ok(())
            }
        }
    }

    // --- Login ---------------------------------------------------------

    async fn login(&mut self, tenant: Option<String>, username: &str, password: &str) -> ServerMsg {
        if self.shared.mode == ServiceMode::Setup {
            tracing::info!("canale locale della TUI: login rifiutato in modalità setup");
            return ServerMsg::LoginFailed {
                message: SETUP_REQUIRED.to_string(),
            };
        }
        // Un nuovo login sostituisce la sessione precedente.
        self.logout().await;
        let tenant = tenant.filter(|tenant| !tenant.is_empty());
        let platform = tenant.is_none();
        let outcome = match tenant {
            None => self.login_platform(username, password).await,
            Some(tenant) => self.login_tenant(&tenant, username, password).await,
        };
        let scope = if platform { "piattaforma" } else { "tenant" };
        match outcome {
            Ok((auth, identity)) => {
                tracing::info!("canale locale della TUI: login riuscito ({scope})");
                self.auth = Some(auth);
                ServerMsg::LoginOk { identity }
            }
            Err(message) => {
                tracing::info!("canale locale della TUI: login fallito ({scope})");
                ServerMsg::LoginFailed {
                    message: message.to_string(),
                }
            }
        }
    }

    async fn login_platform(
        &self,
        username: &str,
        password: &str,
    ) -> Result<(Auth, Identity), &'static str> {
        let state = &self.shared.state;
        let session = create_platform_session(&state.mongo.control(), username, password)
            .await
            .map_err(login_message)?;
        let Some(cookie) = cookie_header(state, PLATFORM_SESSION_COOKIE_NAME, &session) else {
            discard(state, None, &session.token).await;
            return Err(SERVICE_UNAVAILABLE);
        };
        let identity = crate::ui_auth::platform_identity(state, &jar(state, &cookie)).await;
        let Ok((_, username)) = identity else {
            discard(state, None, &session.token).await;
            return Err(SERVICE_UNAVAILABLE);
        };
        Ok((
            Auth::Platform {
                token: session.token,
                cookie,
            },
            Identity::Platform { username },
        ))
    }

    /// Come la server function `tenant_login` della web: un tenant
    /// inesistente o non attivo risponde come un utente inesistente.
    async fn login_tenant(
        &self,
        tenant: &str,
        username: &str,
        password: &str,
    ) -> Result<(Auth, Identity), &'static str> {
        let state = &self.shared.state;
        let (slug, session) = match crate::tenant::active_tenant(state, tenant).await {
            Ok(context) => create_tenant_session(&context.db, username, password)
                .await
                .map(|session| (context.slug, session)),
            Err(crate::tenant::ActiveTenantError::NotFound) => {
                dummy_password_verification(password).and(Err(LoginError::InvalidCredentials))
            }
            Err(crate::tenant::ActiveTenantError::Db(error)) => Err(crate::login::internal(error)),
        }
        .map_err(login_message)?;
        let Some(cookie) = cookie_header(state, SESSION_COOKIE_NAME, &session) else {
            discard(state, Some(&slug), &session.token).await;
            return Err(SERVICE_UNAVAILABLE);
        };
        let identity =
            crate::ui_auth::tenant_identity(state, slug.as_str(), &jar(state, &cookie)).await;
        let Ok((user, permissions)) = identity else {
            discard(state, Some(&slug), &session.token).await;
            return Err(SERVICE_UNAVAILABLE);
        };
        let limited =
            yggdrasil_auth::user::find_user_by_id(&state.mongo.tenant(&slug), &user.user_id)
                .await
                .ok()
                .flatten()
                .is_some_and(|user| user.must_change_password);
        Ok((
            Auth::Tenant {
                tenant: slug.clone(),
                token: session.token,
                cookie,
                limited,
            },
            Identity::Tenant {
                tenant: slug.as_str().to_string(),
                username: user.username,
                permissions,
                must_change_password: limited,
            },
        ))
    }

    /// Cancella la sessione (logout o chiusura della connessione) e smette
    /// di seguire i log.
    async fn logout(&mut self) {
        self.subscriptions.clear();
        match self.auth.take() {
            None => {}
            Some(Auth::Platform { token, .. }) => discard(&self.shared.state, None, &token).await,
            Some(Auth::Tenant { tenant, token, .. }) => {
                discard(&self.shared.state, Some(&tenant), &token).await
            }
        }
    }

    // --- Log -----------------------------------------------------------

    /// Sessione di piattaforma ancora valida (come `require_platform`).
    async fn platform_session(&self) -> bool {
        let Some(auth @ Auth::Platform { .. }) = &self.auth else {
            return false;
        };
        let state = &self.shared.state;
        crate::ui_auth::authorize_platform(state, &jar(state, auth.cookie()))
            .await
            .is_ok()
    }

    /// Solo la piattaforma: per gli altri la richiesta è ignorata.
    async fn subscribe(&mut self, kind: LogKind) -> Result<(), Closed> {
        if !self.platform_session().await {
            tracing::info!("canale locale della TUI: log richiesto senza sessione di piattaforma");
            return Ok(());
        }
        if self.subscriptions.iter().any(|sub| sub.kind == kind) {
            return Ok(());
        }
        let path = match kind {
            LogKind::Yggdrasil => self.shared.logs.yggdrasil.clone(),
            LogKind::Asterisk => self.shared.logs.asterisk.clone(),
        };
        self.subscriptions.push(Subscription {
            kind,
            follower: LogFollower::open(path, LOG_INITIAL_LINES),
            missing: false,
            failing: false,
        });
        self.poll_one(self.subscriptions.len() - 1).await
    }

    async fn poll_logs(&mut self) -> Result<(), Closed> {
        self.polls = self.polls.wrapping_add(1);
        if self.polls.is_multiple_of(LOG_SESSION_CHECK_EVERY) && !self.platform_session().await {
            tracing::info!("canale locale della TUI: sessione non più valida, log interrotti");
            self.subscriptions.clear();
            return Ok(());
        }
        for index in 0..self.subscriptions.len() {
            self.poll_one(index).await?;
        }
        Ok(())
    }

    async fn poll_one(&mut self, index: usize) -> Result<(), Closed> {
        let Some(sub) = self.subscriptions.get_mut(index) else {
            return Ok(());
        };
        let kind = sub.kind;
        let batches = match sub.follower.poll() {
            Ok(LogChunk::Missing) => {
                sub.failing = false;
                if sub.missing {
                    return Ok(());
                }
                sub.missing = true;
                vec![(Vec::new(), true)]
            }
            Ok(LogChunk::Lines { lines, reset }) => {
                sub.failing = false;
                sub.missing = false;
                if lines.is_empty() && !reset {
                    return Ok(());
                }
                log_batches(lines, reset)
            }
            Err(error) => {
                if !sub.failing {
                    sub.failing = true;
                    tracing::warn!("canale locale della TUI: lettura del log {kind:?}: {error}");
                }
                return Ok(());
            }
        };
        for (lines, reset) in batches {
            self.send(&ServerMsg::LogLines { kind, lines, reset })
                .await?;
        }
        Ok(())
    }
}

/// Divide le righe in messaggi entro [`MAX_FRAME`]; solo il primo porta
/// `reset`.
fn log_batches(lines: Vec<String>, reset: bool) -> Vec<(Vec<String>, bool)> {
    let mut batches: Vec<Vec<String>> = Vec::new();
    let mut current: Vec<String> = Vec::new();
    let mut size = 0usize;
    for line in lines {
        // Lunghezza nel JSON (con l'escape) più la virgola.
        let len = serde_json::to_string(&line).map_or(line.len() * 6 + 2, |s| s.len()) + 1;
        if !current.is_empty() && size + len > LOG_FRAME_BUDGET {
            batches.push(std::mem::take(&mut current));
            size = 0;
        }
        size += len;
        current.push(line);
    }
    if !current.is_empty() || batches.is_empty() {
        batches.push(current);
    }
    batches
        .into_iter()
        .enumerate()
        .map(|(index, lines)| (lines, reset && index == 0))
        .collect()
}

/// `Reply` da inviare. Una risposta che serializzata supera [`MAX_FRAME`]
/// non si può scrivere (e chiuderebbe la connessione): diventa
/// "servizio non disponibile", con il nome dell'operazione nel log.
fn reply_within_frame(
    id: u64,
    result: Result<serde_json::Value, ManageError>,
    name: &str,
) -> ServerMsg {
    let reply = ServerMsg::Reply { id, result };
    let fits = serde_json::to_vec(&reply).is_ok_and(|data| data.len() <= MAX_FRAME);
    if fits {
        return reply;
    }
    tracing::warn!(
        "canale locale della TUI: risposta di {name} oltre {MAX_FRAME} byte, sostituita con un errore"
    );
    ServerMsg::Reply {
        id,
        result: Err(ManageError::general(SERVICE_UNAVAILABLE)),
    }
}

fn login_message(error: LoginError) -> &'static str {
    match error {
        LoginError::InvalidCredentials => INVALID_CREDENTIALS,
        LoginError::Internal => SERVICE_UNAVAILABLE,
    }
}

/// Valore dell'intestazione `Cookie` che il browser manderebbe con la
/// sessione: il cookie `name` firmato con la chiave di `AppState`, come lo
/// imposta il login della web.
fn cookie_header(state: &AppState, name: &'static str, session: &Session) -> Option<HeaderValue> {
    let response = SignedCookieJar::new(state.key.clone())
        .add(crate::login::session_cookie(name, session.token.clone()))
        .into_response();
    let set_cookie = response.headers().get(header::SET_COOKIE)?.to_str().ok()?;
    let pair = set_cookie.split(';').next()?;
    HeaderValue::from_str(pair).ok()
}

/// Cookie firmati della connessione, come li leggerebbe la guardia.
fn jar(state: &AppState, cookie: &HeaderValue) -> SignedCookieJar {
    let mut headers = HeaderMap::new();
    headers.insert(header::COOKIE, cookie.clone());
    SignedCookieJar::from_headers(&headers, state.key.clone())
}

/// Cancella la sessione `token` (del tenant, o di piattaforma se `tenant`
/// è `None`); un errore resta nel log.
async fn discard(state: &AppState, tenant: Option<&TenantSlug>, token: &str) {
    let result = match tenant {
        Some(slug) => {
            delete_session(&state.mongo.tenant(slug), TENANT_SESSIONS_COLLECTION, token).await
        }
        None => delete_session(&state.mongo.control(), PLATFORM_SESSIONS_COLLECTION, token).await,
    };
    if let Err(error) = result {
        tracing::error!("canale locale della TUI: cancellazione della sessione fallita: {error}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn oversized_reply_becomes_service_unavailable() {
        let big = serde_json::json!({ "rows": "x".repeat(MAX_FRAME) });
        let reply = reply_within_frame(7, Ok(big), "extensions_list");
        match &reply {
            ServerMsg::Reply {
                id: 7,
                result: Err(error),
            } => assert_eq!(error.message, SERVICE_UNAVAILABLE),
            other => panic!("attesa Reply 7 con errore, ottenuto {other:?}"),
        }
        assert!(serde_json::to_vec(&reply).unwrap().len() <= MAX_FRAME);
    }

    #[test]
    fn reply_within_the_limit_is_unchanged() {
        let value = serde_json::json!({ "rows": [1, 2, 3] });
        let reply = reply_within_frame(8, Ok(value.clone()), "extensions_list");
        assert_eq!(
            reply,
            ServerMsg::Reply {
                id: 8,
                result: Ok(value)
            }
        );
        let error = ManageError::general("Accesso negato");
        let reply = reply_within_frame(9, Err(error.clone()), "extensions_list");
        assert_eq!(
            reply,
            ServerMsg::Reply {
                id: 9,
                result: Err(error)
            }
        );
    }

    #[test]
    fn short_lines_fit_one_batch() {
        let batches = log_batches(vec!["a".into(), "b".into()], true);
        assert_eq!(
            batches,
            vec![(vec!["a".to_string(), "b".to_string()], true)]
        );
        assert_eq!(log_batches(Vec::new(), true), vec![(Vec::new(), true)]);
    }

    #[test]
    fn long_lines_are_split_and_only_the_first_resets() {
        let line = "\u{1}".repeat(4096);
        let lines: Vec<String> = (0..500).map(|_| line.clone()).collect();
        let batches = log_batches(lines, true);
        assert!(batches.len() > 1);
        assert!(batches[0].1);
        assert!(batches[1..].iter().all(|(_, reset)| !reset));
        assert_eq!(batches.iter().map(|(l, _)| l.len()).sum::<usize>(), 500);
        for (lines, reset) in batches {
            let msg = ServerMsg::LogLines {
                kind: LogKind::Asterisk,
                lines,
                reset,
            };
            assert!(serde_json::to_vec(&msg).unwrap().len() <= MAX_FRAME);
        }
    }
}
