//! Interfaccia interattiva di `yggdrasil tui` (ratatui).
//!
//! [`App`] è lo stato puro; questo modulo ha il ciclo che legge tasti,
//! risposte ed eventi, esegue le [`Action`] (socket, file di log, comandi
//! del servizio) e ridisegna. Il client sta in un task a parte che esegue
//! le richieste una alla volta: il disegno non aspetta mai una risposta.
//! Il terminale è ripristinato (modalità raw, schermo alternativo) a ogni
//! uscita, anche d'errore o di panico.

pub mod actuator_steps;
pub mod actuators;
pub mod app;
pub mod applications;
pub mod backup;
pub mod calls;
pub mod cdr;
pub mod classes;
pub mod conferences;
pub mod confirm;
pub mod contacts;
pub mod destination;
pub mod dynamic_routes;
pub mod extensions;
pub mod firmware;
pub mod flow_steps;
pub mod follow_me;
pub mod form;
pub mod inbound_routes;
pub mod ivrs;
pub mod layout;
pub mod login;
pub mod logs;
pub mod manage;
pub mod outbound_routes;
pub mod paging;
pub mod parking;
pub mod password;
pub mod personal_tokens;
pub mod phone_files;
pub mod phone_keys;
pub mod phones;
pub mod platform_trunks;
pub mod poll;
pub mod presence;
pub mod provisioning;
pub mod queues;
pub mod recordings;
pub mod ring_groups;
pub mod roles;
pub mod route_rules;
pub mod schedules;
pub mod script_approvals;
pub mod scripts;
pub mod secretary_filter;
pub mod security;
pub mod service_down;
pub mod settings;
pub mod shell;
pub mod sip_tls;
pub mod sounds;
pub mod status;
pub mod trunk_pricing;
pub mod trunks;
pub mod users;
pub mod vault;
pub mod voicemail;
pub mod webhooks;

pub use app::{Action, App, ConnectOutcome, Env, Overlay, Purpose, Section, Submit};
pub use cdr::CdrFetch;
pub use form::{Field, FieldKind, Form, FormEvent};
pub use layout::TOO_SMALL;
pub use manage::{Fetch, Save};

use std::io;
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::{Duration, Instant};

use crossterm::event::{Event, EventStream, KeyEventKind};
use futures::StreamExt;
use ratatui::DefaultTerminal;
use serde_json::Value;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use tokio::time::{MissedTickBehavior, timeout};

use crate::cli::TuiOptions;
use crate::client::{Client, ClientError, Connect, LoginFailure, connect};
use crate::logtail::LogFollower;
use crate::protocol::{Identity, LogKind, Op, ServerMsg};
use crate::service::{InitSystem, ServiceAction, detect_init, is_root, run_service};

/// Cadenza del ciclo: orologio dell'app e lettura dei log dal disco.
const TICK: Duration = Duration::from_millis(250);
/// Righe iniziali di un log letto dal disco.
const DISK_INITIAL_LINES: usize = 500;
/// Attesa massima, all'uscita, perché il logout parta.
const SHUTDOWN_WAIT: Duration = Duration::from_secs(1);

/// Avvia l'interfaccia; restituisce il codice d'uscita del processo.
pub async fn run_interactive(options: TuiOptions) -> ExitCode {
    let env = Env {
        is_root: is_root(),
        init: detect_init(),
        logs: options.logs.clone(),
        openrc_logs: options.openrc_logs.clone(),
        sudo_command: options.sudo_command.clone(),
    };
    let mut terminal = match ratatui::try_init() {
        Ok(terminal) => terminal,
        Err(error) => {
            ratatui::restore();
            eprintln!("Impossibile preparare il terminale: {error}");
            return ExitCode::from(1);
        }
    };
    let guard = RestoreTerminal;
    let result = event_loop(&mut terminal, env, options.socket).await;
    drop(guard);
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("Errore del terminale: {error}");
            ExitCode::from(1)
        }
    }
}

/// Ripristina il terminale quando esce di scena (anche su `?` e panico con
/// unwind; il panic hook di ratatui copre il resto).
struct RestoreTerminal;

impl Drop for RestoreTerminal {
    fn drop(&mut self) {
        ratatui::restore();
    }
}

/// Richiesta al task del client. Niente `Debug`: il login porta la password.
enum Request {
    Login {
        tenant: Option<String>,
        username: String,
        password: String,
    },
    Call(Purpose, Op),
    Subscribe(LogKind),
    Unsubscribe(LogKind),
    Logout,
}

enum WorkerOut {
    Login(Result<Identity, LoginFailure>),
    Reply(Purpose, Result<Value, ClientError>),
    Lost,
}

enum Msg {
    Connected(Connect),
    /// Esito del task del client della connessione `generation`.
    Worker(u64, WorkerOut),
    Service(ServiceAction, Result<(), String>),
}

enum Exec {
    Continue,
    Quit,
    /// Nessuna connessione a cui mandare la richiesta.
    Lost,
}

/// Task che possiede il client ed esegue le richieste in ordine.
fn spawn_worker(
    mut client: Client,
    generation: u64,
    tx: mpsc::UnboundedSender<Msg>,
) -> (mpsc::UnboundedSender<Request>, JoinHandle<()>) {
    let (requests, mut rx) = mpsc::unbounded_channel::<Request>();
    let handle = tokio::spawn(async move {
        while let Some(request) = rx.recv().await {
            let out = match request {
                Request::Login {
                    tenant,
                    username,
                    password,
                } => WorkerOut::Login(client.login(tenant, username, password).await),
                Request::Call(purpose, op) => {
                    WorkerOut::Reply(purpose, client.call::<Value>(op).await)
                }
                Request::Subscribe(kind) => match client.subscribe_log(kind).await {
                    Ok(()) => continue,
                    Err(_) => WorkerOut::Lost,
                },
                Request::Unsubscribe(kind) => match client.unsubscribe_log(kind).await {
                    Ok(()) => continue,
                    Err(_) => WorkerOut::Lost,
                },
                Request::Logout => {
                    let _ = client.logout().await;
                    continue;
                }
            };
            if tx.send(Msg::Worker(generation, out)).is_err() {
                return;
            }
        }
    });
    (requests, handle)
}

struct Runtime {
    socket: PathBuf,
    init: Option<InitSystem>,
    tx: mpsc::UnboundedSender<Msg>,
    /// Cresce a ogni connessione chiusa: gli esiti vecchi si scartano.
    generation: u64,
    worker: Option<(mpsc::UnboundedSender<Request>, JoinHandle<()>)>,
    events: Option<mpsc::UnboundedReceiver<ServerMsg>>,
    follower: Option<LogFollower>,
}

impl Runtime {
    fn drop_connection(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        // Chiudere il canale delle richieste ferma il task, che chiude il client.
        self.worker = None;
        self.events = None;
    }

    fn request(&mut self, request: Request) -> Exec {
        match &self.worker {
            Some((requests, _)) if requests.send(request).is_ok() => Exec::Continue,
            _ => Exec::Lost,
        }
    }

    fn execute(&mut self, action: Action) -> Exec {
        match action {
            Action::Connect => {
                let tx = self.tx.clone();
                let socket = self.socket.clone();
                tokio::spawn(async move {
                    let outcome = connect(&socket).await;
                    let _ = tx.send(Msg::Connected(outcome));
                });
                Exec::Continue
            }
            Action::Disconnect => {
                self.drop_connection();
                Exec::Continue
            }
            Action::Login {
                tenant,
                username,
                password,
            } => self.request(Request::Login {
                tenant,
                username,
                password,
            }),
            Action::Logout => {
                // Senza connessione non c'è sessione da chiudere.
                let _ = self.request(Request::Logout);
                Exec::Continue
            }
            Action::Call { purpose, op } => self.request(Request::Call(purpose, op)),
            Action::Subscribe(kind) => self.request(Request::Subscribe(kind)),
            Action::Unsubscribe(kind) => {
                let _ = self.request(Request::Unsubscribe(kind));
                Exec::Continue
            }
            Action::FollowFile(path) => {
                self.follower = Some(LogFollower::open(path, DISK_INITIAL_LINES));
                Exec::Continue
            }
            Action::StopFollow => {
                self.follower = None;
                Exec::Continue
            }
            Action::Service(action) => {
                let tx = self.tx.clone();
                let init = self.init;
                tokio::spawn(async move {
                    let result = match init {
                        Some(init) => {
                            tokio::task::spawn_blocking(move || run_service(init, action))
                                .await
                                .unwrap_or_else(|_| {
                                    Err("Comando del servizio interrotto".to_string())
                                })
                        }
                        None => Err("Gestore dei servizi non riconosciuto".to_string()),
                    };
                    let _ = tx.send(Msg::Service(action, result));
                });
                Exec::Continue
            }
            Action::Quit => Exec::Quit,
        }
    }

    fn receive(&mut self, msg: Msg, app: &mut App) -> Vec<Action> {
        match msg {
            Msg::Connected(Connect::Connected(mut client, mode)) => {
                self.drop_connection();
                let (_unused, empty) = mpsc::unbounded_channel();
                self.events = Some(std::mem::replace(&mut client.events, empty));
                self.worker = Some(spawn_worker(client, self.generation, self.tx.clone()));
                app.on_connect(ConnectOutcome::Connected(mode))
            }
            Msg::Connected(Connect::ServiceDown) => app.on_connect(ConnectOutcome::ServiceDown),
            Msg::Connected(Connect::PermissionDenied) => {
                app.on_connect(ConnectOutcome::PermissionDenied)
            }
            Msg::Connected(Connect::Incompatible(message)) => {
                app.on_connect(ConnectOutcome::Incompatible(message))
            }
            Msg::Worker(generation, out) if generation == self.generation => match out {
                WorkerOut::Login(result) => app.on_login(result),
                WorkerOut::Reply(purpose, result) => app.on_reply(purpose, result),
                WorkerOut::Lost => app.on_connection_lost(),
            },
            Msg::Worker(..) => Vec::new(),
            Msg::Service(action, result) => app.on_service(action, result),
        }
    }

    /// Lascia partire il logout già in coda, poi chiude.
    async fn shutdown(&mut self) {
        if let Some((requests, handle)) = self.worker.take() {
            drop(requests);
            let _ = timeout(SHUTDOWN_WAIT, handle).await;
        }
    }
}

/// Prossimo evento della connessione; senza connessione non arriva mai.
async fn next_event(events: &mut Option<mpsc::UnboundedReceiver<ServerMsg>>) -> Option<ServerMsg> {
    match events {
        Some(events) => events.recv().await,
        None => std::future::pending().await,
    }
}

async fn event_loop(terminal: &mut DefaultTerminal, env: Env, socket: PathBuf) -> io::Result<()> {
    let (tx, mut rx) = mpsc::unbounded_channel();
    let mut rt = Runtime {
        socket,
        init: env.init,
        tx,
        generation: 0,
        worker: None,
        events: None,
        follower: None,
    };
    let mut app = App::new(env);
    let mut keys = EventStream::new();
    let mut tick = tokio::time::interval(TICK);
    tick.set_missed_tick_behavior(MissedTickBehavior::Skip);
    let mut pending = app.start();
    loop {
        while !pending.is_empty() {
            let mut next = Vec::new();
            for action in pending.drain(..) {
                match rt.execute(action) {
                    Exec::Continue => {}
                    Exec::Quit => {
                        rt.shutdown().await;
                        return Ok(());
                    }
                    Exec::Lost => next.extend(app.on_connection_lost()),
                }
            }
            pending = next;
        }
        terminal.draw(|frame| app.render(frame))?;
        pending = tokio::select! {
            event = keys.next() => match event {
                Some(Ok(Event::Key(key))) if key.kind != KeyEventKind::Release => app.handle_key(key),
                // Ridimensionamento e altri eventi: basta ridisegnare.
                Some(Ok(_)) => Vec::new(),
                Some(Err(error)) => return Err(error),
                None => return Ok(()),
            },
            _ = tick.tick() => {
                let mut actions = app.on_tick(Instant::now());
                if let Some(follower) = rt.follower.as_mut() {
                    actions.extend(app.on_file(follower.poll()));
                }
                actions
            },
            Some(msg) = rx.recv() => rt.receive(msg, &mut app),
            event = next_event(&mut rt.events) => match event {
                Some(msg) => app.on_event(msg),
                None => {
                    rt.events = None;
                    app.on_connection_lost()
                }
            },
        };
    }
}
