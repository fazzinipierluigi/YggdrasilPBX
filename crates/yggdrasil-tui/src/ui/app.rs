//! Stato della TUI, senza I/O: riceve tasti, risposte ed eventi e
//! restituisce le [`Action`] che il ciclo di `ui/mod.rs` esegue. I test lo
//! guidano senza socket.
//!
//! Per aggiungere una sezione (task 6): una variante di [`Section`] (con
//! etichetta e regola del menu), una di [`Content`] con i suoi metodi, le
//! [`Purpose`] delle sue risposte e, per i moduli, le varianti di
//! [`Submit`].

use std::collections::HashMap;
use std::fmt;
use std::io;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use ratatui::Frame;
use serde::de::DeserializeOwned;
use serde_json::Value;

use yggdrasil_ui::layout::tenant_nav;
use yggdrasil_ui::server::{
    ACCESS_DENIED, AccessLevel, CallsSnapshot, MAX_REASON_CHARS, PlatformTrunkTarget,
    REASON_TOO_LONG, SERVICE_UNAVAILABLE, SESSION_MISSING, SystemStatus,
};

use crate::client::{CONNECTION_LOST, ClientError};
use crate::logtail::LogChunk;
use crate::protocol::{Identity, LogKind, LogPaths, ManageError, Op, ServerMsg, ServiceMode};
use crate::service::{InitSystem, ServiceAction};
use crate::ui::calls::CallsView;
use crate::ui::cdr;
use crate::ui::confirm::{Confirm, ConfirmEvent, Then};
use crate::ui::form::{Form, FormEvent};
use crate::ui::layout::{self, KeyHint};
use crate::ui::login::Login;
use crate::ui::logs::LogView;
use crate::ui::platform_trunks::TrunksView;
use crate::ui::service_down::{DownReason, ServiceDown, SetupScreen};
use crate::ui::status::{self, StatusView};

/// Cadenza dello stato di Asterisk e MongoDB (come la dashboard web).
pub const STATUS_PERIOD: Duration = Duration::from_secs(5);
/// Cadenza delle chiamate attive (come la pagina web).
pub const CALLS_PERIOD: Duration = Duration::from_secs(2);
/// Nuovo tentativo di connessione a servizio fermo o irraggiungibile.
pub const RECONNECT_PERIOD: Duration = Duration::from_secs(2);
/// Attesa del socket dopo l'avvio del servizio.
pub const START_POLL: Duration = Duration::from_millis(500);
pub const START_TIMEOUT: Duration = Duration::from_secs(60);

/// Ambiente della TUI, letto all'avvio.
#[derive(Debug, Clone)]
pub struct Env {
    pub is_root: bool,
    pub init: Option<InitSystem>,
    pub logs: LogPaths,
    pub openrc_logs: Vec<PathBuf>,
}

/// Operazione che il ciclo esegue.
#[derive(Clone, PartialEq, Eq)]
pub enum Action {
    /// Apre il socket e fa l'handshake; esito con [`App::on_connect`].
    Connect,
    /// Chiude la connessione corrente (le risposte in volo si scartano).
    Disconnect,
    /// Esito con [`App::on_login`].
    Login {
        tenant: Option<String>,
        username: String,
        password: String,
    },
    Logout,
    /// Esito con [`App::on_reply`].
    Call {
        purpose: Purpose,
        op: Op,
    },
    Subscribe(LogKind),
    Unsubscribe(LogKind),
    /// Segue un file di log dal disco; righe con [`App::on_file`].
    FollowFile(PathBuf),
    StopFollow,
    /// Avvio o arresto del servizio; esito con [`App::on_service`].
    Service(ServiceAction),
    Quit,
}

/// Senza la password.
impl fmt::Debug for Action {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Connect => f.write_str("Connect"),
            Self::Disconnect => f.write_str("Disconnect"),
            Self::Login {
                tenant, username, ..
            } => f
                .debug_struct("Login")
                .field("tenant", tenant)
                .field("username", username)
                .field("password", &"<oscurata>")
                .finish(),
            Self::Logout => f.write_str("Logout"),
            Self::Call { purpose, op } => f
                .debug_struct("Call")
                .field("purpose", purpose)
                .field("op", op)
                .finish(),
            Self::Subscribe(kind) => f.debug_tuple("Subscribe").field(kind).finish(),
            Self::Unsubscribe(kind) => f.debug_tuple("Unsubscribe").field(kind).finish(),
            Self::FollowFile(path) => f.debug_tuple("FollowFile").field(path).finish(),
            Self::StopFollow => f.write_str("StopFollow"),
            Self::Service(action) => f.debug_tuple("Service").field(action).finish(),
            Self::Quit => f.write_str("Quit"),
        }
    }
}

/// A che cosa serve una chiamata: dice ad [`App::on_reply`] come leggere la
/// risposta.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Purpose {
    /// Stato di Asterisk e MongoDB (barra in alto e sezione Stato).
    SystemStatus,
    DashboardCounts,
    Calls,
    /// Chiamate attive da mostrare nella conferma d'arresto di Asterisk.
    StopCount,
    /// Comando confermato (avvio/arresto di Asterisk, approvazione…), con
    /// il numero che lega la risposta al suo avviso.
    Command(u32),
    PlatformTrunks,
    /// Invio del modulo aperto.
    Submit,
}

/// Esito della connessione, senza il client (lo tiene il ciclo).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConnectOutcome {
    Connected(ServiceMode),
    ServiceDown,
    PermissionDenied,
    Incompatible(String),
}

/// Voci del menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Section {
    Status,
    Calls,
    PlatformTrunks,
    LogAsterisk,
    LogYggdrasil,
    Cdr,
}

impl Section {
    pub fn label(self) -> &'static str {
        match self {
            Self::Status => "Stato",
            Self::Calls => "Chiamate",
            Self::PlatformTrunks => "Trunk IP",
            Self::LogAsterisk => "Log Asterisk",
            Self::LogYggdrasil => "Log Yggdrasil",
            Self::Cdr => "CDR",
        }
    }
}

/// Voci del tenant in ordine, con il percorso della pagina web che
/// corrisponde (la regola dei permessi è quella di `tenant_nav`). Il task 6
/// aggiunge interni, code, trunk e rotte.
const TENANT_SECTIONS: &[(&str, Section)] =
    &[("", Section::Status), ("admin/calls", Section::Calls)];

fn menu_for(identity: &Identity) -> Vec<Section> {
    match identity {
        Identity::Platform { .. } => vec![
            Section::Status,
            Section::Calls,
            Section::PlatformTrunks,
            Section::LogAsterisk,
            Section::LogYggdrasil,
            Section::Cdr,
        ],
        Identity::Tenant {
            tenant,
            permissions,
            ..
        } => {
            let allowed: Vec<String> = tenant_nav(tenant, permissions)
                .into_iter()
                .map(|item| item.href)
                .collect();
            TENANT_SECTIONS
                .iter()
                .filter(|(path, _)| allowed.contains(&format!("/{tenant}/{path}")))
                .map(|(_, section)| *section)
                .chain(std::iter::once(Section::Cdr))
                .collect()
        }
    }
}

/// Richiesta periodica (o una tantum, senza periodo) che non si
/// sovrappone a se stessa.
#[derive(Debug, Clone)]
pub struct Poll {
    period: Option<Duration>,
    next: Option<Instant>,
    forced: bool,
    inflight: bool,
    stopped: bool,
}

impl Poll {
    pub fn every(period: Duration) -> Self {
        Self {
            period: Some(period),
            next: None,
            forced: true,
            inflight: false,
            stopped: false,
        }
    }

    pub fn once() -> Self {
        Self {
            period: None,
            ..Self::every(Duration::ZERO)
        }
    }

    /// `true` se è il momento di chiedere; segna la richiesta in volo.
    pub fn due(&mut self, now: Instant) -> bool {
        if self.stopped || self.inflight {
            return false;
        }
        let scheduled = self.period.is_some() && self.next.is_none_or(|next| now >= next);
        if !(self.forced || scheduled) {
            return false;
        }
        self.forced = false;
        self.inflight = true;
        self.next = self.period.map(|period| now + period);
        true
    }

    pub fn done(&mut self) {
        self.inflight = false;
    }

    /// Chiede di nuovo al prossimo giro.
    pub fn force(&mut self) {
        self.forced = true;
    }

    /// Smette di chiedere (sessione senza permesso).
    pub fn stop(&mut self) {
        self.stopped = true;
    }
}

/// Legge la risposta come `T`.
pub fn decode<T: DeserializeOwned>(value: Value) -> Result<T, ManageError> {
    serde_json::from_value(value)
        .map_err(|_| ManageError::general("Risposta del servizio non valida"))
}

/// Avviso sotto il contenuto (esito di un'azione).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    pub text: String,
    pub error: bool,
}

impl Notice {
    pub fn ok(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            error: false,
        }
    }

    pub fn error(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            error: true,
        }
    }

    /// Testo a video: l'esito si legge anche senza colori.
    pub fn shown(&self) -> String {
        if self.error {
            format!("Errore: {}", self.text)
        } else {
            format!("✓ {}", self.text)
        }
    }
}

/// Invio di un modulo: che operazione costruire e che cosa dire dopo.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Submit {
    RejectTrunk(PlatformTrunkTarget),
    RevokeTrunk(PlatformTrunkTarget),
}

impl Submit {
    /// Operazione dai valori del modulo; `Err` (mostrato con
    /// [`Form::apply_error`], senza inviare nulla) se un valore non si può
    /// leggere.
    pub fn op(&self, form: &Form) -> Result<Op, ManageError> {
        match self {
            Self::RejectTrunk(target) => Ok(Op::PlatformTrunkReject {
                target: target.clone(),
                reason: reason_value(form)?,
            }),
            Self::RevokeTrunk(target) => Ok(Op::PlatformTrunkRevoke {
                target: target.clone(),
                reason: reason_value(form)?,
            }),
        }
    }

    fn done(&self) -> String {
        match self {
            Self::RejectTrunk(target) => crate::ui::platform_trunks::outcome("rifiutato", target),
            Self::RevokeTrunk(target) => crate::ui::platform_trunks::outcome("revocato", target),
        }
    }
}

/// Motivo di rifiuto o revoca: al massimo `MAX_REASON_CHARS` caratteri.
fn reason_value(form: &Form) -> Result<String, ManageError> {
    let reason = form.value("reason").trim().to_string();
    if reason.chars().count() > MAX_REASON_CHARS {
        let max = MAX_REASON_CHARS.to_string();
        return Err(ManageError::with_params(
            Some("reason"),
            REASON_TOO_LONG,
            &[&max],
        ));
    }
    Ok(reason)
}

/// Modulo in una finestra sopra il contenuto.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FormOverlay {
    /// Righe di spiegazione sopra i campi.
    pub intro: Vec<String>,
    pub form: Form,
    pub submit: Submit,
    /// Inviato, in attesa della risposta.
    pub busy: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Overlay {
    Help,
    Confirm(Confirm),
    Form(FormOverlay),
}

/// Effetti di un tasto o di una risposta in una sezione.
#[derive(Debug, Default)]
pub struct Effects {
    pub actions: Vec<Action>,
    pub overlay: Option<Overlay>,
    pub notice: Option<Notice>,
}

impl Effects {
    pub fn actions(actions: Vec<Action>) -> Self {
        Self {
            actions,
            ..Self::default()
        }
    }

    pub fn overlay(overlay: Overlay) -> Self {
        Self {
            overlay: Some(overlay),
            ..Self::default()
        }
    }

    pub fn notice(notice: Notice) -> Self {
        Self {
            notice: Some(notice),
            ..Self::default()
        }
    }
}

/// Stato di Asterisk e MongoDB della barra in alto.
#[derive(Debug, Clone)]
pub struct SystemPanel {
    pub status: Option<SystemStatus>,
    pub error: Option<String>,
    /// Il tenant senza `Stato: Lettura` non lo chiede.
    pub enabled: bool,
    poll: Poll,
}

/// Contesto delle sezioni.
pub struct Ctx<'a> {
    pub identity: &'a Identity,
    pub now: Instant,
    /// Tasto `S`: root e sessione di piattaforma, con un init riconosciuto.
    pub can_stop_service: bool,
    pub system: &'a SystemPanel,
}

impl Ctx<'_> {
    pub fn platform(&self) -> bool {
        matches!(self.identity, Identity::Platform { .. })
    }
}

/// Contenuto della sezione aperta.
#[derive(Debug, Clone)]
pub enum Content {
    Status(StatusView),
    Calls(CallsView),
    Log(LogKind, LogView),
    PlatformTrunks(TrunksView),
    Cdr,
}

impl Content {
    fn open(section: Section) -> (Self, Vec<Action>) {
        match section {
            Section::Status => (Self::Status(StatusView::new()), Vec::new()),
            Section::Calls => (Self::Calls(CallsView::new()), Vec::new()),
            Section::PlatformTrunks => (Self::PlatformTrunks(TrunksView::new()), Vec::new()),
            Section::LogAsterisk => (
                Self::Log(LogKind::Asterisk, LogView::default()),
                vec![Action::Subscribe(LogKind::Asterisk)],
            ),
            Section::LogYggdrasil => (
                Self::Log(LogKind::Yggdrasil, LogView::default()),
                vec![Action::Subscribe(LogKind::Yggdrasil)],
            ),
            Section::Cdr => (Self::Cdr, Vec::new()),
        }
    }

    /// Azioni per lasciare la sezione.
    fn close(&self) -> Vec<Action> {
        match self {
            Self::Log(kind, _) => vec![Action::Unsubscribe(*kind)],
            _ => Vec::new(),
        }
    }

    fn tick(&mut self, ctx: &Ctx) -> Vec<Action> {
        match self {
            Self::Status(view) => view.tick(ctx),
            Self::Calls(view) => view.tick(ctx),
            Self::PlatformTrunks(view) => view.tick(ctx),
            Self::Log(..) | Self::Cdr => Vec::new(),
        }
    }

    fn refresh(&mut self) {
        match self {
            Self::Status(view) => view.refresh(),
            Self::Calls(view) => view.refresh(),
            Self::PlatformTrunks(view) => view.refresh(),
            Self::Log(..) | Self::Cdr => {}
        }
    }

    /// Il contenuto riceve testo: tutti i tasti vanno a lui.
    pub fn captures_input(&self) -> bool {
        match self {
            Self::Log(_, view) => view.editing(),
            _ => false,
        }
    }

    fn handle_key(&mut self, key: KeyEvent, ctx: &Ctx) -> Effects {
        match self {
            Self::Status(view) => view.handle_key(key, ctx),
            Self::Calls(view) => view.handle_key(key),
            Self::PlatformTrunks(view) => view.handle_key(key),
            Self::Log(_, view) => {
                view.handle_key(key);
                Effects::default()
            }
            Self::Cdr => Effects::default(),
        }
    }

    fn on_reply(&mut self, purpose: Purpose, result: Result<Value, ManageError>, ctx: &Ctx) {
        match (self, purpose) {
            (Self::Status(view), Purpose::DashboardCounts) => view.on_counts(result, ctx),
            (Self::Calls(view), Purpose::Calls) => view.on_reply(result, ctx.now),
            (Self::PlatformTrunks(view), Purpose::PlatformTrunks) => view.on_reply(result),
            // Risposta di una sezione già lasciata.
            _ => {}
        }
    }

    pub fn keys(&self, ctx: &Ctx) -> Vec<KeyHint> {
        match self {
            Self::Status(_) => status::keys(ctx),
            Self::Calls(view) => view.keys(),
            Self::PlatformTrunks(view) => view.keys(),
            Self::Log(_, view) => view.keys(),
            Self::Cdr => Vec::new(),
        }
    }

    pub fn render(&self, frame: &mut Frame, area: ratatui::layout::Rect, ctx: &Ctx) {
        match self {
            Self::Status(view) => view.render(frame, area, ctx),
            Self::Calls(view) => view.render(frame, area, ctx),
            Self::PlatformTrunks(view) => view.render(frame, area),
            Self::Log(_, view) => view.render(frame, area),
            Self::Cdr => cdr::render(frame, area),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Focus {
    Menu,
    Content,
}

/// Schermata principale dopo il login.
#[derive(Debug, Clone)]
pub struct Main {
    pub identity: Identity,
    pub menu: Vec<Section>,
    pub cursor: usize,
    pub open: Section,
    pub focus: Focus,
    pub system: SystemPanel,
    pub content: Content,
    pub can_stop_service: bool,
}

impl Main {
    fn new(identity: Identity, env: &Env) -> (Self, Vec<Action>) {
        let menu = menu_for(&identity);
        let first = menu.first().copied().unwrap_or(Section::Cdr);
        let (enabled, can_stop_service) = match &identity {
            Identity::Platform { .. } => (true, env.is_root && env.init.is_some()),
            Identity::Tenant { permissions, .. } => {
                (permissions.stato >= AccessLevel::Lettura, false)
            }
        };
        let (content, actions) = Content::open(first);
        let main = Self {
            identity,
            menu,
            cursor: 0,
            open: first,
            focus: Focus::Menu,
            system: SystemPanel {
                status: None,
                error: None,
                enabled,
                poll: Poll::every(STATUS_PERIOD),
            },
            content,
            can_stop_service,
        };
        (main, actions)
    }

    fn ctx(&self, now: Instant) -> Ctx<'_> {
        Ctx {
            identity: &self.identity,
            now,
            can_stop_service: self.can_stop_service,
            system: &self.system,
        }
    }

    fn platform(&self) -> bool {
        matches!(self.identity, Identity::Platform { .. })
    }

    fn tick(&mut self, now: Instant) -> Vec<Action> {
        let mut actions = Vec::new();
        if self.system.enabled && self.system.poll.due(now) {
            let op = if self.platform() {
                Op::PlatformSystemStatus
            } else {
                Op::TenantSystemStatus
            };
            actions.push(Action::Call {
                purpose: Purpose::SystemStatus,
                op,
            });
        }
        let ctx = Ctx {
            identity: &self.identity,
            now,
            can_stop_service: self.can_stop_service,
            system: &self.system,
        };
        actions.extend(self.content.tick(&ctx));
        actions
    }

    fn open_section(&mut self, section: Section, now: Instant) -> Vec<Action> {
        let mut actions = self.content.close();
        let (content, opened) = Content::open(section);
        self.content = content;
        self.open = section;
        actions.extend(opened);
        actions.extend(self.tick(now));
        actions
    }

    fn refresh(&mut self) {
        self.system.poll.force();
        self.content.refresh();
    }

    /// Con `timed_out` (il servizio non ha risposto, per esempio MongoDB
    /// giù) lo stato vecchio non vale più: "Stato non disponibile".
    fn on_system_status(&mut self, result: Result<Value, ManageError>, timed_out: bool) {
        self.system.poll.done();
        match result.and_then(decode::<SystemStatus>) {
            Ok(status) => {
                self.system.status = Some(status);
                self.system.error = None;
            }
            Err(error) => {
                if timed_out {
                    self.system.status = None;
                }
                if error.message == ACCESS_DENIED {
                    self.system.poll.stop();
                    self.system.status = None;
                }
                self.system.error = Some(error.message);
            }
        }
    }
}

#[derive(Debug, Clone)]
pub enum Screen {
    Connecting,
    Down(ServiceDown),
    /// Il socket esiste ma l'utente non può aprirlo.
    Denied,
    Incompatible(String),
    Setup(SetupScreen),
    Login(Login),
    Main(Box<Main>),
}

pub const DENIED_TEXT: &str = "Serve root o l'utente yggdrasil: sudo yggdrasil tui";

#[derive(Debug, Clone)]
pub struct App {
    pub env: Env,
    pub screen: Screen,
    /// Finestre aperte, l'ultima riceve i tasti.
    pub overlays: Vec<Overlay>,
    pub notice: Option<Notice>,
    pub now: Instant,
    connecting: bool,
    /// Avvisi dei comandi confermati in attesa di risposta, per numero.
    commands: HashMap<u32, String>,
    next_command: u32,
}

impl App {
    pub fn new(env: Env) -> Self {
        Self {
            env,
            screen: Screen::Connecting,
            overlays: Vec::new(),
            notice: None,
            now: Instant::now(),
            connecting: false,
            commands: HashMap::new(),
            next_command: 0,
        }
    }

    /// Prime azioni: la connessione.
    pub fn start(&mut self) -> Vec<Action> {
        self.connecting = true;
        vec![Action::Connect]
    }

    /// Etichette del menu (vuoto prima del login).
    pub fn menu_labels(&self) -> Vec<&'static str> {
        match &self.screen {
            Screen::Main(main) => main.menu.iter().map(|s| s.label()).collect(),
            _ => Vec::new(),
        }
    }

    /// Righe del log aperto, se la sezione è un log.
    pub fn log_len(&self) -> Option<usize> {
        match &self.screen {
            Screen::Main(main) => match &main.content {
                Content::Log(_, view) => Some(view.len()),
                _ => None,
            },
            _ => None,
        }
    }

    fn set_screen(&mut self, screen: Screen) {
        self.screen = screen;
        self.overlays.clear();
        self.notice = None;
        self.commands.clear();
    }

    /// Azioni per lasciare la schermata corrente (log seguiti).
    fn leave(&self) -> Vec<Action> {
        match &self.screen {
            Screen::Main(main) => main.content.close(),
            Screen::Down(down) if down.disk.is_some() => vec![Action::StopFollow],
            Screen::Setup(setup) if setup.disk.is_some() => vec![Action::StopFollow],
            _ => Vec::new(),
        }
    }

    fn logged_in(&self) -> bool {
        matches!(self.screen, Screen::Main(_))
    }

    fn quit(&self) -> Vec<Action> {
        if self.logged_in() {
            vec![Action::Logout, Action::Quit]
        } else {
            vec![Action::Quit]
        }
    }

    fn unsaved(&self) -> bool {
        self.overlays
            .iter()
            .any(|o| matches!(o, Overlay::Form(f) if f.form.is_dirty()))
    }

    fn request_quit(&mut self) -> Vec<Action> {
        if self.unsaved() {
            self.overlays.push(Overlay::Confirm(Confirm::new(
                "Uscire dalla TUI?",
                vec!["Il modulo aperto ha modifiche non salvate: andranno perse.".to_string()],
                "esci",
                Then::Quit,
            )));
            return Vec::new();
        }
        self.quit()
    }

    /// Torna al login con `message`: nessun dato della sessione resta.
    fn session_expired(&mut self) -> Vec<Action> {
        let actions = self.leave();
        self.set_screen(Screen::Login(Login::new(Some(SESSION_MISSING.to_string()))));
        actions
    }

    /// Connessione persa: schermata "servizio non raggiungibile" con
    /// riconnessione ogni 2 s.
    fn connection_lost(&mut self, message: Option<String>) -> Vec<Action> {
        if matches!(self.screen, Screen::Down(_)) {
            return Vec::new();
        }
        let mut actions = self.leave();
        actions.retain(|a| *a == Action::StopFollow);
        self.set_screen(Screen::Down(ServiceDown::new(
            DownReason::Lost(message),
            self.now,
        )));
        self.connecting = false;
        actions.push(Action::Disconnect);
        actions
    }

    fn apply(&mut self, effects: Effects) -> Vec<Action> {
        if let Some(overlay) = effects.overlay {
            self.overlays.push(overlay);
        }
        if let Some(notice) = effects.notice {
            self.notice = Some(notice);
        }
        effects.actions
    }

    // --- Ingressi dal ciclo --------------------------------------------

    pub fn on_tick(&mut self, now: Instant) -> Vec<Action> {
        self.now = now;
        match &mut self.screen {
            Screen::Down(down) => {
                if down.tick(now, self.connecting) {
                    self.connecting = true;
                    return vec![Action::Connect];
                }
                Vec::new()
            }
            Screen::Main(main) => main.tick(now),
            _ => Vec::new(),
        }
    }

    pub fn on_connect(&mut self, outcome: ConnectOutcome) -> Vec<Action> {
        self.connecting = false;
        if !matches!(self.screen, Screen::Connecting | Screen::Down(_)) {
            return Vec::new();
        }
        let actions = self.leave();
        let screen = match outcome {
            ConnectOutcome::Connected(ServiceMode::Normal) => {
                let message = matches!(
                    &self.screen,
                    Screen::Down(ServiceDown {
                        reason: DownReason::Lost(_),
                        ..
                    })
                )
                .then(|| "Connessione ripristinata: accedere di nuovo".to_string());
                Screen::Login(Login::new(message))
            }
            ConnectOutcome::Connected(ServiceMode::Setup) => Screen::Setup(SetupScreen::default()),
            ConnectOutcome::ServiceDown => match &self.screen {
                Screen::Down(_) => return Vec::new(),
                _ => Screen::Down(ServiceDown::new(DownReason::Stopped, self.now)),
            },
            ConnectOutcome::PermissionDenied => Screen::Denied,
            ConnectOutcome::Incompatible(message) => Screen::Incompatible(message),
        };
        self.set_screen(screen);
        actions
    }

    pub fn on_login(&mut self, result: Result<Identity, String>) -> Vec<Action> {
        let Screen::Login(login) = &mut self.screen else {
            return Vec::new();
        };
        match result {
            Ok(identity) => {
                let (mut main, mut actions) = Main::new(identity, &self.env);
                actions.extend(main.tick(self.now));
                self.set_screen(Screen::Main(Box::new(main)));
                actions
            }
            Err(message) if message == CONNECTION_LOST => self.connection_lost(None),
            Err(message) => {
                login.fail(message);
                Vec::new()
            }
        }
    }

    pub fn on_reply(
        &mut self,
        purpose: Purpose,
        result: Result<Value, ClientError>,
    ) -> Vec<Action> {
        let timed_out = matches!(result, Err(ClientError::Timeout));
        let result = match result {
            Err(ClientError::Disconnected) => return self.connection_lost(None),
            // Nessuna risposta entro 10 s: connessione e sessione restano.
            Err(ClientError::Timeout) => Err(ManageError::general(SERVICE_UNAVAILABLE)),
            Err(ClientError::Manage(error)) if error.message == SESSION_MISSING => {
                if !self.logged_in() {
                    return Vec::new();
                }
                return self.session_expired();
            }
            Err(ClientError::Manage(error)) => Err(error),
            Ok(value) => Ok(value),
        };
        let now = self.now;
        let Screen::Main(main) = &mut self.screen else {
            return Vec::new();
        };
        let effects = match purpose {
            Purpose::SystemStatus => {
                main.on_system_status(result, timed_out);
                Effects::default()
            }
            Purpose::DashboardCounts | Purpose::Calls | Purpose::PlatformTrunks => {
                let ctx = Ctx {
                    identity: &main.identity,
                    now,
                    can_stop_service: main.can_stop_service,
                    system: &main.system,
                };
                main.content.on_reply(purpose, result, &ctx);
                Effects::default()
            }
            Purpose::StopCount => {
                if let Content::Status(view) = &mut main.content {
                    view.stop_count_done();
                }
                match result.and_then(decode::<CallsSnapshot>) {
                    Ok(snapshot) => {
                        Effects::overlay(Overlay::Confirm(status::stop_confirm(&snapshot)))
                    }
                    Err(error) => Effects::notice(Notice::error(error.message)),
                }
            }
            Purpose::Command(id) => {
                let done = self.commands.remove(&id);
                match result {
                    Ok(_) => {
                        main.refresh();
                        Effects::notice(Notice::ok(done.unwrap_or_default()))
                    }
                    Err(error) => Effects::notice(Notice::error(error.message)),
                }
            }
            Purpose::Submit => {
                // Il modulo può avere sopra un'altra finestra (conferma d'uscita).
                let Some(index) = self
                    .overlays
                    .iter()
                    .rposition(|o| matches!(o, Overlay::Form(_)))
                else {
                    return Vec::new();
                };
                let Some(Overlay::Form(overlay)) = self.overlays.get_mut(index) else {
                    return Vec::new();
                };
                match result {
                    Ok(_) => {
                        let done = overlay.submit.done();
                        self.overlays.remove(index);
                        main.refresh();
                        Effects::notice(Notice::ok(done))
                    }
                    Err(error) => {
                        overlay.busy = false;
                        overlay.form.apply_error(&error);
                        Effects::default()
                    }
                }
            }
        };
        let actions = self.apply(effects);
        if timed_out && self.notice.is_none() {
            self.notice = Some(Notice::error(SERVICE_UNAVAILABLE));
        }
        actions
    }

    pub fn on_event(&mut self, msg: ServerMsg) -> Vec<Action> {
        match msg {
            ServerMsg::LogLines { kind, lines, reset } => {
                if let Screen::Main(main) = &mut self.screen
                    && let Content::Log(open, view) = &mut main.content
                    && *open == kind
                {
                    view.push(lines, reset);
                }
                Vec::new()
            }
            ServerMsg::Bye { message } => self.connection_lost(Some(message)),
            _ => Vec::new(),
        }
    }

    /// Il canale degli eventi si è chiuso: la connessione è caduta.
    pub fn on_connection_lost(&mut self) -> Vec<Action> {
        self.connection_lost(None)
    }

    pub fn on_service(&mut self, action: ServiceAction, result: Result<(), String>) -> Vec<Action> {
        match (action, result) {
            (ServiceAction::Start, Ok(())) => {
                if let Screen::Down(down) = &mut self.screen {
                    down.start_waiting(self.now);
                }
                Vec::new()
            }
            (ServiceAction::Start, Err(message)) => {
                if let Screen::Down(down) = &mut self.screen {
                    down.error = Some(message);
                }
                Vec::new()
            }
            (ServiceAction::Stop, Ok(())) => {
                let mut actions = self.leave();
                actions.retain(|a| *a == Action::StopFollow);
                self.set_screen(Screen::Down(ServiceDown::new(
                    DownReason::Stopped,
                    self.now,
                )));
                self.connecting = false;
                actions.push(Action::Disconnect);
                actions
            }
            (ServiceAction::Stop, Err(message)) => {
                match &mut self.screen {
                    Screen::Down(down) => down.error = Some(message),
                    _ => self.notice = Some(Notice::error(message)),
                }
                Vec::new()
            }
        }
    }

    pub fn on_file(&mut self, chunk: io::Result<LogChunk>) -> Vec<Action> {
        let disk = match &mut self.screen {
            Screen::Down(down) => down.disk.as_mut(),
            Screen::Setup(setup) => setup.disk.as_mut(),
            _ => None,
        };
        if let Some(disk) = disk {
            disk.on_chunk(chunk);
        }
        Vec::new()
    }

    // --- Tasti -----------------------------------------------------------

    pub fn handle_key(&mut self, key: KeyEvent) -> Vec<Action> {
        if key.kind == KeyEventKind::Release {
            return Vec::new();
        }
        if key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL) {
            return self.request_quit();
        }
        if !self.overlays.is_empty() {
            return self.overlay_key(key);
        }
        if matches!(self.screen, Screen::Main(_)) {
            self.notice = None;
        }
        let now = self.now;
        let env = self.env.clone();
        match &mut self.screen {
            Screen::Connecting | Screen::Denied | Screen::Incompatible(_) => match key.code {
                KeyCode::Char('q') | KeyCode::Esc => vec![Action::Quit],
                _ => Vec::new(),
            },
            Screen::Down(down) => match down.handle_key(key, &env) {
                crate::ui::service_down::DownKey::Actions(actions) => actions,
                crate::ui::service_down::DownKey::ConfirmStart => {
                    self.overlays.push(Overlay::Confirm(Confirm::new(
                        "Avviare il servizio Yggdrasil?",
                        vec![format!(
                            "Esegue: {}",
                            crate::ui::service_down::start_command(&env)
                        )],
                        "avvia",
                        Then::Service(ServiceAction::Start),
                    )));
                    Vec::new()
                }
                crate::ui::service_down::DownKey::Help => {
                    self.overlays.push(Overlay::Help);
                    Vec::new()
                }
                crate::ui::service_down::DownKey::Quit => vec![Action::Quit],
            },
            Screen::Setup(setup) => match setup.handle_key(key, &env) {
                Some(actions) => actions,
                None => vec![Action::Quit],
            },
            Screen::Login(login) => login.handle_key(key),
            Screen::Main(main) => {
                if !main.content.captures_input() {
                    match key.code {
                        KeyCode::Char('?') => {
                            self.overlays.push(Overlay::Help);
                            return Vec::new();
                        }
                        KeyCode::Char('q') => return self.quit(),
                        KeyCode::Tab | KeyCode::BackTab => {
                            main.focus = match main.focus {
                                Focus::Menu => Focus::Content,
                                Focus::Content => Focus::Menu,
                            };
                            return Vec::new();
                        }
                        KeyCode::Esc if main.focus == Focus::Content => {
                            main.focus = Focus::Menu;
                            return Vec::new();
                        }
                        KeyCode::Up if main.focus == Focus::Menu => {
                            main.cursor = main.cursor.saturating_sub(1);
                            return Vec::new();
                        }
                        KeyCode::Down if main.focus == Focus::Menu => {
                            if main.cursor + 1 < main.menu.len() {
                                main.cursor += 1;
                            }
                            return Vec::new();
                        }
                        KeyCode::Enter if main.focus == Focus::Menu => {
                            return match main.menu.get(main.cursor).copied() {
                                Some(section) => main.open_section(section, now),
                                None => Vec::new(),
                            };
                        }
                        _ => {}
                    }
                }
                let effects = {
                    let Main {
                        identity,
                        can_stop_service,
                        system,
                        content,
                        ..
                    } = main.as_mut();
                    let ctx = Ctx {
                        identity,
                        now,
                        can_stop_service: *can_stop_service,
                        system,
                    };
                    content.handle_key(key, &ctx)
                };
                self.apply(effects)
            }
        }
    }

    fn overlay_key(&mut self, key: KeyEvent) -> Vec<Action> {
        let Some(top) = self.overlays.last_mut() else {
            return Vec::new();
        };
        match top {
            Overlay::Help => {
                if matches!(
                    key.code,
                    KeyCode::Esc | KeyCode::Enter | KeyCode::Char('?') | KeyCode::Char('q')
                ) {
                    self.overlays.pop();
                }
                Vec::new()
            }
            Overlay::Confirm(confirm) => match confirm.handle_key(key) {
                ConfirmEvent::None => Vec::new(),
                ConfirmEvent::Cancel => {
                    self.overlays.pop();
                    Vec::new()
                }
                ConfirmEvent::Yes(then) => {
                    self.overlays.pop();
                    match then {
                        Then::Call { op, done } => {
                            let id = self.next_command;
                            self.next_command = self.next_command.wrapping_add(1);
                            self.commands.insert(id, done);
                            vec![Action::Call {
                                purpose: Purpose::Command(id),
                                op: *op,
                            }]
                        }
                        Then::Service(action) => vec![Action::Service(action)],
                        Then::Quit => self.quit(),
                        Then::Nothing => Vec::new(),
                    }
                }
            },
            Overlay::Form(overlay) => {
                if overlay.busy {
                    return Vec::new();
                }
                match overlay.form.handle_key(key) {
                    FormEvent::None => Vec::new(),
                    FormEvent::Cancel => {
                        self.overlays.pop();
                        Vec::new()
                    }
                    FormEvent::Submit => match overlay.submit.op(&overlay.form) {
                        Ok(op) => {
                            overlay.form.clear_errors();
                            overlay.busy = true;
                            vec![Action::Call {
                                purpose: Purpose::Submit,
                                op,
                            }]
                        }
                        Err(error) => {
                            overlay.form.apply_error(&error);
                            Vec::new()
                        }
                    },
                }
            }
        }
    }

    // --- Disegno ---------------------------------------------------------

    pub fn render(&self, frame: &mut Frame) {
        if layout::too_small(frame.area()) {
            layout::render_too_small(frame);
            return;
        }
        match &self.screen {
            Screen::Connecting => layout::render_message(
                frame,
                "connessione",
                &["Connessione al servizio…".to_string()],
            ),
            Screen::Denied => layout::render_message(
                frame,
                "Accesso al servizio negato",
                &[DENIED_TEXT.to_string()],
            ),
            Screen::Incompatible(message) => layout::render_message(
                frame,
                "Servizio non compatibile",
                std::slice::from_ref(message),
            ),
            Screen::Down(down) => down.render(frame, &self.env, self.now),
            Screen::Setup(setup) => setup.render(frame),
            Screen::Login(login) => login.render(frame),
            Screen::Main(main) => layout::render_main(frame, main, self.now, self.notice.as_ref()),
        }
        for overlay in &self.overlays {
            match overlay {
                Overlay::Help => layout::render_help(frame, &self.help()),
                Overlay::Confirm(confirm) => confirm.render(frame),
                Overlay::Form(overlay) => layout::render_form_overlay(frame, overlay),
            }
        }
    }

    fn help(&self) -> Vec<(&'static str, Vec<KeyHint>)> {
        let mut sections: Vec<(&'static str, Vec<KeyHint>)> = Vec::new();
        match &self.screen {
            Screen::Main(main) => {
                sections.push((
                    "Navigazione",
                    vec![
                        ("Tab Maiusc+Tab", "passa fra menu e contenuto"),
                        ("↑↓", "muovi"),
                        ("Invio", "apri la sezione"),
                        ("Esc", "indietro o annulla"),
                        ("?", "aiuto"),
                        ("q Ctrl+C", "esci"),
                    ],
                ));
                sections.push((main.open.label(), main.content.keys(&main.ctx(self.now))));
            }
            Screen::Down(down) => sections.push(("Servizio fermo", down.keys(&self.env))),
            _ => sections.push(("Tasti", vec![("q Ctrl+C", "esci")])),
        }
        sections
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::form::Field;

    fn target() -> PlatformTrunkTarget {
        PlatformTrunkTarget {
            tenant: "acme".into(),
            name: "sede".into(),
            host: "10.0.0.1".into(),
            port: "5060".into(),
        }
    }

    #[test]
    fn submit_op_rejects_values_it_cannot_send() {
        let mut form = Form::new("Rifiuto", vec![Field::text("reason", "Motivo")]);
        if let Some(field) = form.field_mut("reason") {
            field.value = "x".repeat(MAX_REASON_CHARS + 1);
        }
        let error = Submit::RejectTrunk(target())
            .op(&form)
            .expect_err("motivo troppo lungo");
        assert_eq!(error.field.as_deref(), Some("reason"));
        assert_eq!(error.message, "Il motivo supera i 500 caratteri");
        form.apply_error(&error);
        assert!(form.field("reason").is_some_and(|f| f.error.is_some()));

        if let Some(field) = form.field_mut("reason") {
            field.value = "  ok  ".into();
        }
        assert_eq!(
            Submit::RevokeTrunk(target()).op(&form),
            Ok(Op::PlatformTrunkRevoke {
                target: target(),
                reason: "ok".into(),
            })
        );
    }
}
