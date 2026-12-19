//! Canale locale della TUI (Fase 1, pezzo 3, Task 3): socket Unix nel
//! servizio, login con le stesse sessioni della web, chiamate alle stesse
//! funzioni dei backend della web nel contesto sintetico, avvio e arresto
//! di Asterisk e log solo per la piattaforma.

use crate::common;

use serde_json::Value;
use std::os::unix::fs::{FileTypeExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;
use tokio::net::unix::{OwnedReadHalf, OwnedWriteHalf};
use yggdrasil_acl::{GrantEntry, Level, Module, Role, assign_roles};
use yggdrasil_asterisk_supervisor::AsteriskDesired;
use yggdrasil_auth::session::{PLATFORM_SESSIONS_COLLECTION, TENANT_SESSIONS_COLLECTION};
use yggdrasil_db::{TenantDocument, TenantSlug, TenantStatus};
use yggdrasil_server::services::extensions::{NewExtension, create_extension};
use yggdrasil_server::tui_channel::serve_local_channel;
use yggdrasil_server::webhooks::net::DestinationPolicy;
use yggdrasil_server::{AppState, TenantContext};
use yggdrasil_tui::Secret;
use yggdrasil_tui::{
    ClientMsg, Identity, LogKind, LogPaths, ManageError, Op, PROTOCOL_VERSION, RecordOptions,
    RecordTarget, ServerMsg, ServiceMode, read_frame, write_frame,
};
use yggdrasil_ui::server::{
    self as ui, AccessLevel, CdrQuery, ExtensionInput, GrantView, RoleInput, UserInput,
    UserUpdateInput,
};
use yggdrasil_ui::users as text;

const TIMEOUT: Duration = Duration::from_secs(15);

// --- Client di prova -------------------------------------------------------

pub(crate) struct Client {
    reader: BufReader<OwnedReadHalf>,
    writer: OwnedWriteHalf,
    next_id: u64,
}

impl Client {
    async fn raw(path: &Path) -> Self {
        let stream = UnixStream::connect(path).await.unwrap();
        let (r, w) = stream.into_split();
        Self {
            reader: BufReader::new(r),
            writer: w,
            next_id: 0,
        }
    }

    /// Connessione con lo scambio di `Hello`; il modo del servizio.
    pub(crate) async fn connect(path: &Path) -> (Self, ServiceMode) {
        let mut client = Self::raw(path).await;
        client
            .send(&ClientMsg::Hello {
                version: PROTOCOL_VERSION,
            })
            .await;
        match client.recv().await {
            ServerMsg::Hello { version, mode } => {
                assert_eq!(version, PROTOCOL_VERSION);
                (client, mode)
            }
            other => panic!("atteso Hello, ricevuto {other:?}"),
        }
    }

    async fn send(&mut self, msg: &ClientMsg) {
        write_frame(&mut self.writer, msg).await.unwrap();
    }

    async fn recv(&mut self) -> ServerMsg {
        tokio::time::timeout(TIMEOUT, read_frame(&mut self.reader))
            .await
            .expect("nessuna risposta entro il timeout")
            .unwrap()
            .expect("connessione chiusa")
    }

    /// La connessione viene chiusa dal servizio (fine flusso o errore).
    async fn expect_closed(&mut self) {
        let mut buf = [0u8; 64];
        let res = tokio::time::timeout(TIMEOUT, self.reader.read(&mut buf))
            .await
            .expect("connessione non chiusa entro il timeout");
        assert!(matches!(res, Ok(0) | Err(_)), "{res:?}");
    }

    pub(crate) async fn login(
        &mut self,
        tenant: Option<&str>,
        username: &str,
        password: &str,
    ) -> ServerMsg {
        self.send(&ClientMsg::Login {
            tenant: tenant.map(str::to_string),
            username: username.to_string(),
            password: password.to_string(),
        })
        .await;
        self.recv().await
    }

    pub(crate) async fn call(&mut self, op: Op) -> Result<serde_json::Value, ManageError> {
        self.next_id += 1;
        let id = self.next_id;
        self.send(&ClientMsg::Call { id, op }).await;
        loop {
            match self.recv().await {
                ServerMsg::Reply { id: got, result } if got == id => return result,
                ServerMsg::LogLines { .. } => continue,
                other => panic!("attesa Reply {id}, ricevuto {other:?}"),
            }
        }
    }
}

fn denied() -> Result<serde_json::Value, ManageError> {
    Err(ManageError::general(ui::ACCESS_DENIED))
}

fn missing() -> Result<serde_json::Value, ManageError> {
    Err(ManageError::general(ui::SESSION_MISSING))
}

// --- Servizio di prova -----------------------------------------------------

pub(crate) struct Service {
    dir: tempfile::TempDir,
    pub(crate) socket: PathBuf,
    logs: LogPaths,
    pub(crate) state: AppState,
    stop: tokio_util::sync::CancellationToken,
    handle: tokio::task::JoinHandle<()>,
    control: tokio::sync::watch::Receiver<AsteriskDesired>,
}

impl Service {
    pub(crate) async fn shutdown(self) -> tempfile::TempDir {
        self.stop.cancel();
        tokio::time::timeout(TIMEOUT, self.handle)
            .await
            .expect("canale non fermato")
            .unwrap();
        self.dir
    }
}

pub(crate) fn state_with(
    mongo: yggdrasil_db::MongoContext,
    config_dir: PathBuf,
) -> (AppState, tokio::sync::watch::Receiver<AsteriskDesired>) {
    let (control_tx, control_rx) = yggdrasil_asterisk_supervisor::control_channel();
    let state = AppState {
        asterisk_config_dir: config_dir.clone(),
        asterisk_data_dir: config_dir,
        asterisk_control: control_tx,
        ..AppState::for_tests(mongo)
    };
    (state, control_rx)
}

/// MongoDB che non risponde: il driver si collega solo alla prima
/// operazione.
async fn mongo_unreachable() -> yggdrasil_db::MongoContext {
    yggdrasil_db::MongoContext::connect("mongodb://127.0.0.1:1/?serverSelectionTimeoutMS=300")
        .await
        .unwrap()
}

async fn wait_for_socket(path: &Path) {
    let deadline = tokio::time::Instant::now() + TIMEOUT;
    loop {
        if std::fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_socket())
            && UnixStream::connect(path).await.is_ok()
        {
            return;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "socket non creato: {}",
            path.display()
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

async fn start_in(
    dir: tempfile::TempDir,
    mongo: yggdrasil_db::MongoContext,
    mode: ServiceMode,
) -> Service {
    let config_dir = dir.path().join("asterisk-etc");
    std::fs::create_dir_all(&config_dir).unwrap();
    let (state, control) = state_with(mongo, config_dir);
    start_with_state(dir, state, control, mode).await
}

/// Canale su uno stato già pronto (per esempio con il contesto dei backup).
pub(crate) async fn start_with_state(
    dir: tempfile::TempDir,
    state: AppState,
    control: tokio::sync::watch::Receiver<AsteriskDesired>,
    mode: ServiceMode,
) -> Service {
    let socket = dir.path().join("tui.sock");
    let logs = LogPaths {
        yggdrasil: dir.path().join("yggdrasil.log"),
        asterisk: dir.path().join("asterisk.log"),
    };
    let stop = tokio_util::sync::CancellationToken::new();
    let token = stop.clone();
    let handle = tokio::spawn(serve_local_channel(
        socket.clone(),
        state.clone(),
        mode,
        logs.clone(),
        async move { token.cancelled().await },
    ));
    wait_for_socket(&socket).await;
    Service {
        dir,
        socket,
        logs,
        state,
        stop,
        handle,
        control,
    }
}

async fn start(mongo: yggdrasil_db::MongoContext, mode: ServiceMode) -> Service {
    start_in(tempfile::tempdir().unwrap(), mongo, mode).await
}

// --- Dati di prova ---------------------------------------------------------

pub(crate) async fn add_tenant(state: &AppState, slug: &str, status: TenantStatus) {
    state
        .mongo
        .control()
        .collection::<TenantDocument>("tenants")
        .insert_one(TenantDocument {
            slug: slug.to_string(),
            display_name: slug.to_string(),
            status,
            created_at: mongodb::bson::DateTime::now(),
        })
        .await
        .unwrap();
    let db = state.mongo.tenant(&TenantSlug::parse(slug).unwrap());
    yggdrasil_db::apply_pending(&db, &yggdrasil_telephony::TELEPHONY_MIGRATIONS)
        .await
        .unwrap();
}

/// Utente di `tenant` (password `password123`) con un ruolo che ha solo le
/// grant indicate.
/// Crea l'utente con un ruolo dei permessi dati e ne restituisce l'id.
pub(crate) async fn add_user(
    state: &AppState,
    tenant: &str,
    username: &str,
    grants: Vec<(Module, Level)>,
) -> String {
    let slug = TenantSlug::parse(tenant).unwrap();
    let db = state.mongo.tenant(&slug);
    let role = format!("ruolo-{username}");
    db.collection::<Role>("roles")
        .insert_one(Role {
            slug: role.clone(),
            name: role.clone(),
            description: None,
            priority: 10,
            is_system: false,
            grants: grants
                .into_iter()
                .map(|(module, level)| GrantEntry { module, level })
                .collect(),
        })
        .await
        .unwrap();
    let user = yggdrasil_auth::user::create_user(&db, username, username, None, "password123")
        .await
        .unwrap();
    assign_roles(&state.mongo, &slug, &user.user_id, vec![role])
        .await
        .unwrap();
    user.user_id
}

fn all_write() -> Vec<(Module, Level)> {
    [
        Module::Stato,
        Module::Extensions,
        Module::Queues,
        Module::Trunks,
        Module::Routes,
        Module::ActiveCalls,
    ]
    .into_iter()
    .map(|m| (m, Level::Scrittura))
    .collect()
}

pub(crate) async fn add_extension(state: &AppState, tenant: &str, number: &str) {
    let slug = TenantSlug::parse(tenant).unwrap();
    let db = state.mongo.tenant(&slug);
    create_extension(
        state,
        &TenantContext { slug, db },
        NewExtension {
            number: number.to_string(),
            display_name: format!("Interno {number}"),
            outbound_caller_id: None,
        },
    )
    .await
    .unwrap();
}

/// Servizio con MongoDB vero: tenant `acme` e `beta` attivi, `gamma`
/// sospeso; `admin` (tutto in scrittura) e `lister` (solo `Extensions:
/// Elenco`) in `acme`, `bob` in `beta`, `carl` in `gamma`; piattaforma
/// `root`. Tutte le password: `password123`.
async fn seeded() -> (common::TestMongo, Service) {
    let mongo = common::start().await;
    let ctx = yggdrasil_db::MongoContext::connect(&mongo.uri)
        .await
        .unwrap();
    let service = start(ctx, ServiceMode::Normal).await;
    let state = &service.state;
    add_tenant(state, "acme", TenantStatus::Active).await;
    add_tenant(state, "beta", TenantStatus::Active).await;
    add_tenant(state, "gamma", TenantStatus::Suspended).await;
    add_user(state, "acme", "admin", all_write()).await;
    add_user(
        state,
        "acme",
        "lister",
        vec![(Module::Extensions, Level::Elenco)],
    )
    .await;
    add_user(state, "beta", "bob", all_write()).await;
    add_user(state, "gamma", "carl", all_write()).await;
    yggdrasil_auth::platform_admin::create_platform_admin(
        &state.mongo.control(),
        "Root",
        "root",
        None,
        "password123",
    )
    .await
    .unwrap();
    (mongo, service)
}

async fn sessions(state: &AppState, tenant: Option<&str>) -> u64 {
    let db = match tenant {
        Some(t) => state.mongo.tenant(&TenantSlug::parse(t).unwrap()),
        None => state.mongo.control(),
    };
    let collection = if tenant.is_some() {
        TENANT_SESSIONS_COLLECTION
    } else {
        PLATFORM_SESSIONS_COLLECTION
    };
    db.collection::<mongodb::bson::Document>(collection)
        .count_documents(mongodb::bson::doc! {})
        .await
        .unwrap()
}

/// Attende che il numero di sessioni diventi `want` (la chiusura della
/// connessione le cancella in modo asincrono).
async fn wait_sessions(state: &AppState, tenant: Option<&str>, want: u64) {
    let deadline = tokio::time::Instant::now() + TIMEOUT;
    loop {
        let got = sessions(state, tenant).await;
        if got == want {
            return;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "sessioni {tenant:?}: {got}, attese {want}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

fn rows_numbers(list: &serde_json::Value) -> Vec<String> {
    list["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["number"].as_str().unwrap().to_string())
        .collect()
}

// --- Prova del contesto sintetico -----------------------------------------

/// `ExtensionsList` attraverso il contesto sintetico: stessa funzione della
/// web, solo gli interni del tenant della sessione.
#[tokio::test]
async fn extensions_list_runs_the_web_backend() {
    let (_mongo, service) = seeded().await;
    add_extension(&service.state, "acme", "101").await;
    add_extension(&service.state, "beta", "201").await;

    let (mut client, mode) = Client::connect(&service.socket).await;
    assert_eq!(mode, ServiceMode::Normal);
    let login = client.login(Some("acme"), "admin", "password123").await;
    assert!(matches!(login, ServerMsg::LoginOk { .. }), "{login:?}");
    let list = client.call(Op::ExtensionsList).await.unwrap();
    assert_eq!(rows_numbers(&list), vec!["101".to_string()]);
    service.shutdown().await;
}

// --- Login -----------------------------------------------------------------

#[tokio::test]
async fn login_right_and_wrong_platform_and_tenant() {
    let (_mongo, service) = seeded().await;
    let (mut client, _) = Client::connect(&service.socket).await;

    // Prima del login: nessuna sessione.
    assert_eq!(client.call(Op::ExtensionsList).await, missing());

    let invalid = ServerMsg::LoginFailed {
        message: ui::INVALID_CREDENTIALS.to_string(),
    };
    assert_eq!(client.login(None, "root", "sbagliata").await, invalid);
    assert_eq!(
        client.login(Some(""), "nessuno", "password123").await,
        invalid
    );
    assert_eq!(
        client.login(Some("acme"), "admin", "sbagliata").await,
        invalid
    );
    assert_eq!(
        client
            .login(Some("inesistente"), "admin", "password123")
            .await,
        invalid
    );
    // Tenant sospeso: come un utente inesistente.
    assert_eq!(
        client.login(Some("gamma"), "carl", "password123").await,
        invalid
    );
    assert_eq!(sessions(&service.state, Some("gamma")).await, 0);

    // Piattaforma: tenant assente o vuoto.
    assert_eq!(
        client.login(None, "root", "password123").await,
        ServerMsg::LoginOk {
            identity: Identity::Platform {
                username: "root".to_string()
            }
        }
    );
    assert_eq!(sessions(&service.state, None).await, 1);
    assert_eq!(
        client.login(Some(""), "root", "password123").await,
        ServerMsg::LoginOk {
            identity: Identity::Platform {
                username: "root".to_string()
            }
        }
    );
    // Il nuovo login sostituisce la sessione precedente.
    assert_eq!(sessions(&service.state, None).await, 1);

    // Tenant: utente, permessi dagli stessi ruoli effettivi della web.
    match client.login(Some("acme"), "lister", "password123").await {
        ServerMsg::LoginOk {
            identity:
                Identity::Tenant {
                    tenant,
                    username,
                    permissions,
                    ..
                },
        } => {
            assert_eq!(tenant, "acme");
            assert_eq!(username, "lister");
            assert_eq!(permissions.extensions, AccessLevel::Elenco);
            assert_eq!(permissions.trunks, AccessLevel::Nessuno);
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(sessions(&service.state, None).await, 0);
    assert_eq!(sessions(&service.state, Some("acme")).await, 1);

    // Logout: sessione cancellata, poi nessuna sessione.
    client.send(&ClientMsg::Logout).await;
    wait_sessions(&service.state, Some("acme"), 0).await;
    assert_eq!(client.call(Op::ExtensionsList).await, missing());

    // Chiusura della connessione: sessione cancellata.
    let login = client.login(Some("acme"), "admin", "password123").await;
    assert!(matches!(login, ServerMsg::LoginOk { .. }), "{login:?}");
    assert_eq!(sessions(&service.state, Some("acme")).await, 1);
    drop(client);
    wait_sessions(&service.state, Some("acme"), 0).await;
    service.shutdown().await;
}

// --- Isolamento e permessi -------------------------------------------------

#[tokio::test]
async fn tenant_isolation_and_permissions() {
    let (_mongo, service) = seeded().await;
    add_extension(&service.state, "acme", "101").await;
    add_extension(&service.state, "beta", "201").await;

    // `bob` di beta: le `Op` non portano il tenant, vede e tocca solo beta.
    let (mut bob, _) = Client::connect(&service.socket).await;
    let login = bob.login(Some("beta"), "bob", "password123").await;
    assert!(matches!(login, ServerMsg::LoginOk { .. }), "{login:?}");
    let list = bob.call(Op::ExtensionsList).await.unwrap();
    assert_eq!(rows_numbers(&list), vec!["201".to_string()]);
    assert_eq!(
        bob.call(Op::ExtensionGet {
            number: "101".into()
        })
        .await,
        Ok(serde_json::Value::Null)
    );
    assert!(
        bob.call(Op::ExtensionDelete {
            number: "101".into()
        })
        .await
        .is_err()
    );
    bob.call(Op::ExtensionUpdate {
        input: ExtensionInput {
            encryption: String::new(),
            number: "101".into(),
            display_name: "Rubato".into(),
            outbound_caller_id: String::new(),
        },
    })
    .await
    .unwrap_err();

    // I dati di acme non sono cambiati.
    let (mut admin, _) = Client::connect(&service.socket).await;
    let login = admin.login(Some("acme"), "admin", "password123").await;
    assert!(matches!(login, ServerMsg::LoginOk { .. }), "{login:?}");
    let detail = admin
        .call(Op::ExtensionGet {
            number: "101".into(),
        })
        .await
        .unwrap();
    assert_eq!(detail["display_name"], "Interno 101");

    // Op di piattaforma con una sessione di tenant e viceversa.
    assert_eq!(admin.call(Op::PlatformIpTrunks).await, denied());
    assert_eq!(admin.call(Op::PlatformSystemStatus).await, denied());
    let (mut root, _) = Client::connect(&service.socket).await;
    let login = root.login(None, "root", "password123").await;
    assert!(matches!(login, ServerMsg::LoginOk { .. }), "{login:?}");
    assert_eq!(root.call(Op::ExtensionsList).await, denied());
    assert_eq!(root.call(Op::TenantSystemStatus).await, denied());
    root.call(Op::PlatformIpTrunks).await.unwrap();
    let status = root.call(Op::PlatformSystemStatus).await.unwrap();
    assert_eq!(status["mongo_ok"], true);

    // Solo `Extensions: Elenco`: elenco sì, dettaglio e creazione no.
    let (mut lister, _) = Client::connect(&service.socket).await;
    let login = lister.login(Some("acme"), "lister", "password123").await;
    assert!(matches!(login, ServerMsg::LoginOk { .. }), "{login:?}");
    lister.call(Op::ExtensionsList).await.unwrap();
    assert_eq!(
        lister
            .call(Op::ExtensionGet {
                number: "101".into()
            })
            .await,
        denied()
    );
    assert_eq!(
        lister
            .call(Op::ExtensionCreate {
                input: ExtensionInput {
                    encryption: String::new(),
                    number: "102".into(),
                    display_name: "Nuovo".into(),
                    outbound_caller_id: String::new(),
                },
            })
            .await,
        denied()
    );
    assert_eq!(lister.call(Op::TenantSystemStatus).await, denied());
    service.shutdown().await;
}

// --- Creazione come la web -------------------------------------------------

async fn reload_notified(state: &AppState) -> bool {
    tokio::time::timeout(Duration::from_millis(300), state.asterisk_reload.notified())
        .await
        .is_ok()
}

#[tokio::test]
async fn extension_create_regenerates_config_and_shows_password_once() {
    let (_mongo, service) = seeded().await;
    let (mut admin, _) = Client::connect(&service.socket).await;
    let login = admin.login(Some("acme"), "admin", "password123").await;
    assert!(matches!(login, ServerMsg::LoginOk { .. }), "{login:?}");
    // Eventuale notifica rimasta in sospeso dalla preparazione.
    reload_notified(&service.state).await;

    let created = admin
        .call(Op::ExtensionCreate {
            input: ExtensionInput {
                encryption: String::new(),
                number: "105".into(),
                display_name: "Anna".into(),
                outbound_caller_id: String::new(),
            },
        })
        .await
        .unwrap();
    let password = created["sip_password"].as_str().unwrap().to_string();
    assert!(password.len() >= 16, "{password}");
    assert_eq!(created["sip_server"], serde_json::Value::Null);
    let pjsip =
        std::fs::read_to_string(service.state.asterisk_config_dir.join("pjsip.conf")).unwrap();
    assert!(pjsip.contains("[acme-105]"), "{pjsip}");
    assert!(reload_notified(&service.state).await);

    // Mai nell'elenco né nel dettaglio.
    let list = admin.call(Op::ExtensionsList).await.unwrap();
    let detail = admin
        .call(Op::ExtensionGet {
            number: "105".into(),
        })
        .await
        .unwrap();
    for value in [&list, &detail] {
        let text = value.to_string();
        assert!(!text.contains(&password), "{text}");
        assert!(!text.contains("sip_password"), "{text}");
    }

    // La rigenerazione la mostra di nuovo, diversa.
    let regenerated = admin
        .call(Op::ExtensionRegeneratePassword {
            number: "105".into(),
        })
        .await
        .unwrap();
    let new_password = regenerated["sip_password"].as_str().unwrap();
    assert_ne!(new_password, password);
    service.shutdown().await;
}

// --- Sessione revocata -----------------------------------------------------

#[tokio::test]
async fn session_deleted_in_mongo_means_session_missing() {
    let (_mongo, service) = seeded().await;
    let (mut admin, _) = Client::connect(&service.socket).await;
    let login = admin.login(Some("acme"), "admin", "password123").await;
    assert!(matches!(login, ServerMsg::LoginOk { .. }), "{login:?}");
    admin.call(Op::ExtensionsList).await.unwrap();
    let (mut root, _) = Client::connect(&service.socket).await;
    let login = root.login(None, "root", "password123").await;
    assert!(matches!(login, ServerMsg::LoginOk { .. }), "{login:?}");
    root.call(Op::PlatformIpTrunks).await.unwrap();

    let acme = service
        .state
        .mongo
        .tenant(&TenantSlug::parse("acme").unwrap());
    acme.collection::<mongodb::bson::Document>(TENANT_SESSIONS_COLLECTION)
        .delete_many(mongodb::bson::doc! {})
        .await
        .unwrap();
    service
        .state
        .mongo
        .control()
        .collection::<mongodb::bson::Document>(PLATFORM_SESSIONS_COLLECTION)
        .delete_many(mongodb::bson::doc! {})
        .await
        .unwrap();

    assert_eq!(admin.call(Op::ExtensionsList).await, missing());
    assert_eq!(root.call(Op::PlatformIpTrunks).await, missing());
    assert_eq!(root.call(Op::AsteriskStop).await, missing());
    assert_eq!(*service.control.borrow(), AsteriskDesired::Running);
    service.shutdown().await;
}

// --- Asterisk e log --------------------------------------------------------

#[tokio::test]
async fn asterisk_control_only_for_the_platform() {
    let (_mongo, service) = seeded().await;
    let (mut admin, _) = Client::connect(&service.socket).await;
    let login = admin.login(Some("acme"), "admin", "password123").await;
    assert!(matches!(login, ServerMsg::LoginOk { .. }), "{login:?}");
    assert_eq!(admin.call(Op::AsteriskStop).await, denied());
    assert_eq!(*service.control.borrow(), AsteriskDesired::Running);

    let (mut root, _) = Client::connect(&service.socket).await;
    let login = root.login(None, "root", "password123").await;
    assert!(matches!(login, ServerMsg::LoginOk { .. }), "{login:?}");
    root.call(Op::AsteriskStop).await.unwrap();
    assert_eq!(*service.control.borrow(), AsteriskDesired::Stopped);
    root.call(Op::AsteriskStart).await.unwrap();
    assert_eq!(*service.control.borrow(), AsteriskDesired::Running);
    service.shutdown().await;
}

/// Come in setup mode: nessun supervisore, il ricevitore del comando è
/// caduto. L'arresto non risulta comunque un errore.
#[tokio::test]
async fn asterisk_control_without_receiver_is_not_a_failure() {
    let (_mongo, service) = seeded().await;
    // Il ricevitore della fixture resta vivo: uno stato con un canale il cui
    // ricevitore è già caduto.
    let mut state = service.state.clone();
    state.asterisk_control = yggdrasil_asterisk_supervisor::control_channel().0;
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("tui2.sock");
    let stop = tokio_util::sync::CancellationToken::new();
    let token = stop.clone();
    let handle = tokio::spawn(serve_local_channel(
        socket.clone(),
        state.clone(),
        ServiceMode::Normal,
        service.logs.clone(),
        async move { token.cancelled().await },
    ));
    wait_for_socket(&socket).await;
    let (mut root, _) = Client::connect(&socket).await;
    let login = root.login(None, "root", "password123").await;
    assert!(matches!(login, ServerMsg::LoginOk { .. }), "{login:?}");
    assert_eq!(
        root.call(Op::AsteriskStop).await,
        Ok(serde_json::Value::Null)
    );
    assert_eq!(*state.asterisk_control.borrow(), AsteriskDesired::Stopped);
    stop.cancel();
    handle.await.unwrap();
    service.shutdown().await;
}

async fn next_log_lines(client: &mut Client) -> (LogKind, Vec<String>, bool) {
    match client.recv().await {
        ServerMsg::LogLines { kind, lines, reset } => (kind, lines, reset),
        other => panic!("attese LogLines, ricevuto {other:?}"),
    }
}

#[tokio::test]
async fn logs_only_for_the_platform() {
    let (_mongo, service) = seeded().await;
    let lines: Vec<String> = (0..600).map(|i| format!("riga {i}")).collect();
    std::fs::write(&service.logs.yggdrasil, lines.join("\n") + "\n").unwrap();

    // Tenant: nessuna riga; la richiesta successiva riceve la sua risposta.
    let (mut admin, _) = Client::connect(&service.socket).await;
    let login = admin.login(Some("acme"), "admin", "password123").await;
    assert!(matches!(login, ServerMsg::LoginOk { .. }), "{login:?}");
    admin
        .send(&ClientMsg::SubscribeLog {
            kind: LogKind::Yggdrasil,
        })
        .await;
    tokio::time::sleep(Duration::from_millis(800)).await;
    admin
        .send(&ClientMsg::Call {
            id: 99,
            op: Op::ExtensionsList,
        })
        .await;
    match admin.recv().await {
        ServerMsg::Reply { id: 99, result } => assert!(result.is_ok()),
        other => panic!("{other:?}"),
    }

    // Prima del login: nessuna riga.
    let (mut anon, _) = Client::connect(&service.socket).await;
    anon.send(&ClientMsg::SubscribeLog {
        kind: LogKind::Yggdrasil,
    })
    .await;
    tokio::time::sleep(Duration::from_millis(800)).await;
    assert_eq!(anon.call(Op::ExtensionsList).await, missing());

    // Piattaforma: le ultime 500 righe, poi le nuove.
    let (mut root, _) = Client::connect(&service.socket).await;
    let login = root.login(None, "root", "password123").await;
    assert!(matches!(login, ServerMsg::LoginOk { .. }), "{login:?}");
    root.send(&ClientMsg::SubscribeLog {
        kind: LogKind::Yggdrasil,
    })
    .await;
    let (kind, got, reset) = next_log_lines(&mut root).await;
    assert_eq!(kind, LogKind::Yggdrasil);
    assert!(reset);
    assert_eq!(got.len(), 500);
    assert_eq!(got[0], "riga 100");
    assert_eq!(got[499], "riga 599");
    {
        let mut file = std::fs::OpenOptions::new()
            .append(true)
            .open(&service.logs.yggdrasil)
            .unwrap();
        std::io::Write::write_all(&mut file, b"riga nuova\n").unwrap();
    }
    let (_, got, reset) = next_log_lines(&mut root).await;
    assert!(!reset);
    assert_eq!(got, vec!["riga nuova".to_string()]);

    // Log di Asterisk assente: vuoto con reset, poi il file quando appare.
    root.send(&ClientMsg::SubscribeLog {
        kind: LogKind::Asterisk,
    })
    .await;
    let (kind, got, reset) = next_log_lines(&mut root).await;
    assert_eq!((kind, got.len(), reset), (LogKind::Asterisk, 0, true));
    std::fs::write(&service.logs.asterisk, "avvio\n").unwrap();
    let (kind, got, reset) = next_log_lines(&mut root).await;
    assert_eq!(kind, LogKind::Asterisk);
    assert!(reset);
    assert_eq!(got, vec!["avvio".to_string()]);

    // Disiscrizione: nessuna riga in più.
    root.send(&ClientMsg::UnsubscribeLog {
        kind: LogKind::Asterisk,
    })
    .await;
    root.send(&ClientMsg::UnsubscribeLog {
        kind: LogKind::Yggdrasil,
    })
    .await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    std::fs::write(&service.logs.asterisk, "avvio\naltro\n").unwrap();
    tokio::time::sleep(Duration::from_millis(800)).await;
    root.call(Op::PlatformIpTrunks).await.unwrap();
    service.shutdown().await;
}

/// Righe lunghe: le 500 iniziali superano un messaggio e arrivano in più
/// `LogLines`, la prima con `reset`.
#[tokio::test]
async fn long_log_lines_are_split_across_frames() {
    let (_mongo, service) = seeded().await;
    let line = "x".repeat(4000);
    let content: String = (0..500).map(|_| format!("{line}\n")).collect();
    std::fs::write(&service.logs.yggdrasil, content).unwrap();
    let (mut root, _) = Client::connect(&service.socket).await;
    let login = root.login(None, "root", "password123").await;
    assert!(matches!(login, ServerMsg::LoginOk { .. }), "{login:?}");
    root.send(&ClientMsg::SubscribeLog {
        kind: LogKind::Yggdrasil,
    })
    .await;
    let (_, first, reset) = next_log_lines(&mut root).await;
    assert!(reset);
    let mut total = first.len();
    while total < 500 {
        let (_, more, reset) = next_log_lines(&mut root).await;
        assert!(!reset);
        total += more.len();
    }
    assert_eq!(total, 500);
    assert!(first.len() < 500);
    service.shutdown().await;
}

// --- Protocollo e socket (senza MongoDB) -----------------------------------

#[tokio::test]
async fn protocol_errors_close_only_that_connection() {
    let service = start(mongo_unreachable().await, ServiceMode::Normal).await;

    // Versione sbagliata.
    let mut c = Client::raw(&service.socket).await;
    c.send(&ClientMsg::Hello { version: 999 }).await;
    assert!(matches!(c.recv().await, ServerMsg::Bye { .. }));
    c.expect_closed().await;

    // Primo messaggio diverso da Hello.
    let mut c = Client::raw(&service.socket).await;
    c.send(&ClientMsg::Logout).await;
    assert!(matches!(c.recv().await, ServerMsg::Bye { .. }));
    c.expect_closed().await;

    // JSON rotto, anche dopo Hello.
    let mut c = Client::raw(&service.socket).await;
    c.writer.write_all(b"{rotto\n").await.unwrap();
    assert!(matches!(c.recv().await, ServerMsg::Bye { .. }));
    c.expect_closed().await;
    let (mut c, _) = Client::connect(&service.socket).await;
    c.writer
        .write_all(b"{\"Call\":{\"id\":1}}\n")
        .await
        .unwrap();
    assert!(matches!(c.recv().await, ServerMsg::Bye { .. }));
    c.expect_closed().await;

    // Messaggio oltre 1 MiB.
    let (mut c, _) = Client::connect(&service.socket).await;
    let big = vec![b'a'; yggdrasil_tui::MAX_FRAME + 10];
    // Il servizio può chiudere prima di aver letto tutto: errori di
    // scrittura ammessi.
    let _ = c.writer.write_all(&big).await;
    let _ = c.writer.write_all(b"\n").await;
    match tokio::time::timeout(TIMEOUT, read_frame::<_, ServerMsg>(&mut c.reader))
        .await
        .unwrap()
    {
        Ok(Some(ServerMsg::Bye { .. })) | Ok(None) | Err(_) => {}
        other => panic!("{other:?}"),
    }
    c.expect_closed().await;

    // Una connessione nuova funziona.
    let (mut c, mode) = Client::connect(&service.socket).await;
    assert_eq!(mode, ServiceMode::Normal);
    assert_eq!(c.call(Op::ExtensionsList).await, missing());
    service.shutdown().await;
}

#[tokio::test]
async fn socket_mode_and_removal_at_shutdown() {
    let service = start(mongo_unreachable().await, ServiceMode::Normal).await;
    let meta = std::fs::metadata(&service.socket).unwrap();
    assert!(meta.file_type().is_socket());
    assert_eq!(meta.permissions().mode() & 0o777, 0o660);
    let socket = service.socket.clone();
    let _dir = service.shutdown().await;
    assert!(!socket.exists(), "socket non rimosso allo shutdown");
}

#[tokio::test]
async fn orphan_socket_is_replaced() {
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("tui.sock");
    // Socket rimasto da un processo morto: il file c'è, nessuno ascolta.
    drop(std::os::unix::net::UnixListener::bind(&socket).unwrap());
    assert!(socket.exists());
    let service = start_in(dir, mongo_unreachable().await, ServiceMode::Normal).await;
    let (_c, mode) = Client::connect(&service.socket).await;
    assert_eq!(mode, ServiceMode::Normal);
    service.shutdown().await;
}

#[tokio::test]
async fn live_socket_or_other_file_is_left_alone() {
    let dir = tempfile::tempdir().unwrap();
    let (state, _control) = state_with(mongo_unreachable().await, dir.path().to_path_buf());
    let logs = LogPaths {
        yggdrasil: dir.path().join("y.log"),
        asterisk: dir.path().join("a.log"),
    };

    // Qualcuno risponde già: il canale rinuncia e il socket resta suo.
    let live = dir.path().join("live.sock");
    let listener = tokio::net::UnixListener::bind(&live).unwrap();
    tokio::time::timeout(
        TIMEOUT,
        serve_local_channel(
            live.clone(),
            state.clone(),
            ServiceMode::Normal,
            logs.clone(),
            std::future::pending(),
        ),
    )
    .await
    .expect("il canale doveva rinunciare");
    assert!(live.exists());
    // Il socket risponde ancora: la prova del canale, poi una connessione
    // nuova.
    let accept = tokio::spawn(async move {
        listener.accept().await.unwrap();
        listener.accept().await.is_ok()
    });
    let _probe = UnixStream::connect(&live).await.unwrap();
    assert!(
        tokio::time::timeout(TIMEOUT, accept)
            .await
            .unwrap()
            .unwrap()
    );

    // Un file normale: il canale rinuncia e non lo tocca.
    let file = dir.path().join("file.sock");
    std::fs::write(&file, "dati").unwrap();
    tokio::time::timeout(
        TIMEOUT,
        serve_local_channel(
            file.clone(),
            state,
            ServiceMode::Normal,
            logs,
            std::future::pending(),
        ),
    )
    .await
    .expect("il canale doveva rinunciare");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "dati");
}

#[tokio::test]
async fn at_most_16_connections() {
    let service = start(mongo_unreachable().await, ServiceMode::Normal).await;
    let mut open = Vec::new();
    for _ in 0..16 {
        open.push(Client::connect(&service.socket).await.0);
    }
    // La diciassettesima viene chiusa senza risposta.
    let mut extra = Client::raw(&service.socket).await;
    let _ = extra
        .writer
        .write_all(b"{\"Hello\":{\"version\":1}}\n")
        .await;
    extra.expect_closed().await;
    // Liberato un posto, si entra di nuovo.
    drop(open.pop());
    let deadline = tokio::time::Instant::now() + TIMEOUT;
    loop {
        let mut c = Client::raw(&service.socket).await;
        c.send(&ClientMsg::Hello {
            version: PROTOCOL_VERSION,
        })
        .await;
        if let Ok(Ok(Some(ServerMsg::Hello { .. }))) = tokio::time::timeout(
            Duration::from_secs(2),
            read_frame::<_, ServerMsg>(&mut c.reader),
        )
        .await
        {
            break;
        }
        assert!(tokio::time::Instant::now() < deadline);
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    service.shutdown().await;
}

#[tokio::test]
async fn setup_mode_says_setup_and_refuses_login() {
    let service = start(mongo_unreachable().await, ServiceMode::Setup).await;
    let (mut c, mode) = Client::connect(&service.socket).await;
    assert_eq!(mode, ServiceMode::Setup);
    assert_eq!(
        c.login(None, "root", "password123").await,
        ServerMsg::LoginFailed {
            message: ui::SETUP_REQUIRED.to_string()
        }
    );
    assert_eq!(
        c.login(Some("acme"), "admin", "password123").await,
        ServerMsg::LoginFailed {
            message: ui::SETUP_REQUIRED.to_string()
        }
    );
    assert!(ui::KNOWN_ERROR_MESSAGES.contains(&ui::SETUP_REQUIRED));
    service.shutdown().await;
}

// --- Registro chiamate -------------------------------------------------------

/// Il canale locale non manda mai il numero esterno completo a chi non ha
/// `PersonalData: Lettura` (qui l'amministratore del tenant del seed: `Cdr`
/// in scrittura, dati personali a Nessuno): né nel JSON della ricerca né in
/// quello delle impostazioni.
#[tokio::test]
async fn cdr_search_over_the_socket_is_masked_for_the_seed_admin() {
    use mongodb::bson::DateTime;
    use yggdrasil_telephony::cdr::number::{mask_number, normalize};
    use yggdrasil_telephony::cdr::record::{
        CdrRecord, Direction, OutcomeKind, Party, PartyKind, Step,
    };

    const NUMBER: &str = "+393331234567";
    let (_mongo, service) = seeded().await;
    add_user(
        &service.state,
        "acme",
        "cdradmin",
        vec![(Module::Cdr, Level::Scrittura)],
    )
    .await;
    let db = service
        .state
        .mongo
        .tenant(&TenantSlug::parse("acme").unwrap());
    let started = 1_793_348_042_000;
    common::insert_cdr(
        &db,
        &CdrRecord {
            id: "1793348042.1".to_string(),
            started_at: DateTime::from_millis(started),
            answered_at: Some(DateTime::from_millis(started + 5_000)),
            ended_at: DateTime::from_millis(started + 65_000),
            total_ms: 65_000,
            talk_ms: 60_000,
            direction: Direction::Inbound,
            caller: Party {
                kind: PartyKind::External,
                number: NUMBER.to_string(),
                name: None,
                e164: Some(NUMBER.to_string()),
                country: Some("IT".to_string()),
                contact: None,
            },
            callee: Party {
                kind: PartyKind::Extension,
                number: "202".to_string(),
                name: None,
                e164: None,
                country: None,
                contact: None,
            },
            outcome: OutcomeKind::Answered,
            answered_by: Some("202".to_string()),
            incomplete: false,
            steps: vec![Step {
                offset_ms: 0,
                kind: "ring".to_string(),
                subject: NUMBER.to_string(),
                subject_kind: PartyKind::External,
                outcome: Some("risposto".to_string()),
                duration_ms: Some(5_000),
                detail: None,
                from: None,
                name: None,
            }],
            search_numbers: vec![NUMBER.to_string()],
            search_extensions: vec!["202".to_string()],
        },
    )
    .await;

    let (mut client, _) = Client::connect(&service.socket).await;
    let login = client.login(Some("acme"), "cdradmin", "password123").await;
    assert!(matches!(login, ServerMsg::LoginOk { .. }), "{login:?}");
    let page = client
        .call(Op::CdrSearch {
            query: CdrQuery::default(),
        })
        .await
        .unwrap();
    let raw = serde_json::to_string(&page).unwrap();
    assert_eq!(page["rows"].as_array().unwrap().len(), 1, "{raw}");
    assert!(!raw.contains("3331234567"), "numero in chiaro: {raw}");
    assert!(
        raw.contains(&mask_number(&normalize(NUMBER, "IT"))),
        "numero non censurato: {raw}"
    );
    assert_eq!(page["numbers_visible"], false, "{raw}");

    // Impostazioni e vista: stessa funzione della web, ammesse a `Cdr`.
    let settings = client.call(Op::TenantSettingsGet).await.unwrap();
    assert!(settings["retention_months"].is_number(), "{settings}");
    client
        .call(Op::CdrSetView {
            view: ui::PathViewChoice::Table,
        })
        .await
        .unwrap();
    let page = client
        .call(Op::CdrSearch {
            query: CdrQuery::default(),
        })
        .await
        .unwrap();
    assert_eq!(page["view"], "Table");

    // Un utente senza `Cdr` non legge il registro.
    let (mut other, _) = Client::connect(&service.socket).await;
    other.login(Some("acme"), "lister", "password123").await;
    let result = other
        .call(Op::CdrSearch {
            query: CdrQuery::default(),
        })
        .await;
    assert_eq!(result, denied());
    service.shutdown().await;
}

// --- Classi di servizio, dispositivi e postazioni (Fase 2) ------------------

fn settings(
    number: &str,
    class: &str,
    max_devices: &str,
    hot_desk: bool,
) -> ui::ExtensionSettingsInput {
    ui::ExtensionSettingsInput {
        encryption: String::new(),
        number: number.into(),
        display_name: format!("Interno {number}"),
        outbound_caller_id: String::new(),
        class_of_service: class.into(),
        max_devices: max_devices.into(),
        mobile_number: String::new(),
        mobile_mode: ui::MOBILE_TOGETHER.into(),
        mobile_delay: String::new(),
        hot_desk: hot_desk.to_string(),
        can_record_sounds: String::new(),
        allowed_networks: None,
        webrtc: None,
    }
}

/// Le funzioni nuove della web attraverso il canale: classi, modulo
/// completo dell'interno, PIN (mai nelle risposte) e postazioni (senza
/// Asterisk: l'errore della web), con i permessi della web.
#[tokio::test]
async fn classes_devices_pin_and_desks_run_the_web_backend() {
    let (_mongo, service) = seeded().await;
    add_extension(&service.state, "acme", "101").await;
    add_extension(&service.state, "acme", "103").await;
    let (mut admin, _) = Client::connect(&service.socket).await;
    let login = admin.login(Some("acme"), "admin", "password123").await;
    assert!(matches!(login, ServerMsg::LoginOk { .. }), "{login:?}");

    // Classi: crea, elenca, leggi, modifica.
    assert_eq!(admin.call(Op::ClassesList).await, Ok(serde_json::json!([])));
    assert_eq!(
        admin.call(Op::ClassRouteOptions).await,
        Ok(serde_json::json!([]))
    );
    admin
        .call(Op::ClassCreate {
            input: ui::ClassInput {
                name: "italia".into(),
                description: "Solo Italia".into(),
                allowed_routes: String::new(),
            },
        })
        .await
        .unwrap();
    let list = admin.call(Op::ClassesList).await.unwrap();
    assert_eq!(list[0]["name"], "italia");
    admin
        .call(Op::ClassUpdate {
            input: ui::ClassInput {
                name: "italia".into(),
                description: "Chiamate in Italia".into(),
                allowed_routes: String::new(),
            },
        })
        .await
        .unwrap();
    let class = admin
        .call(Op::ClassGet {
            name: "italia".into(),
        })
        .await
        .unwrap();
    assert_eq!(class["description"], "Chiamate in Italia");

    // Modulo completo dell'interno con la classe.
    let choices = admin.call(Op::ExtensionFormOptions).await.unwrap();
    assert_eq!(choices["classes"], serde_json::json!(["italia"]));
    admin
        .call(Op::ExtensionSave {
            input: Box::new(ui::ExtensionSettingsInput {
                allowed_networks: Some("10.0.0.0/8\n192.168.1.7".into()),
                ..settings("101", "italia", "2", false)
            }),
        })
        .await
        .unwrap();
    let detail = admin
        .call(Op::ExtensionGet {
            number: "101".into(),
        })
        .await
        .unwrap();
    assert_eq!(detail["devices"]["class_of_service"], "italia");
    assert_eq!(detail["devices"]["max_devices"], 2);
    assert_eq!(
        detail["devices"]["allowed_networks"],
        serde_json::json!(["10.0.0.0/8", "192.168.1.7/32"])
    );
    let refused = admin
        .call(Op::ExtensionSave {
            input: Box::new(settings("101", "italia", "9", false)),
        })
        .await
        .unwrap_err();
    assert_eq!(refused.field.as_deref(), Some("max_devices"));

    // Una classe usata non si elimina.
    assert!(
        admin
            .call(Op::ClassDelete {
                name: "italia".into()
            })
            .await
            .is_err()
    );

    // PIN: impostato e tolto, mai nelle risposte.
    admin
        .call(Op::ExtensionSetPin {
            number: "101".into(),
            pin: ui::Pin("97531".into()),
        })
        .await
        .unwrap();
    let detail = admin
        .call(Op::ExtensionGet {
            number: "101".into(),
        })
        .await
        .unwrap();
    assert_eq!(detail["devices"]["has_pin"], true);
    let text = detail.to_string();
    assert!(!text.contains("97531"), "{text}");
    assert!(!text.contains("pin_hash"), "{text}");
    // Neanche l'hash che il servizio conserva.
    let hash = yggdrasil_telephony::extension::pin_hash("acme", "101", "97531");
    assert!(!text.contains(&hash), "{text}");
    let invalid = admin
        .call(Op::ExtensionSetPin {
            number: "101".into(),
            pin: ui::Pin("12".into()),
        })
        .await
        .unwrap_err();
    assert!(!invalid.message.contains("12"), "{invalid:?}");
    assert!(!invalid.message.contains(&hash), "{invalid:?}");
    admin
        .call(Op::ExtensionClearPin {
            number: "101".into(),
        })
        .await
        .unwrap();
    let detail = admin
        .call(Op::ExtensionGet {
            number: "101".into(),
        })
        .await
        .unwrap();
    assert_eq!(detail["devices"]["has_pin"], false);

    // Il tenant della sessione: `bob` di beta non vede né tocca le classi
    // di acme (che esiste ancora).
    let (mut bob, _) = Client::connect(&service.socket).await;
    let login = bob.login(Some("beta"), "bob", "password123").await;
    assert!(matches!(login, ServerMsg::LoginOk { .. }), "{login:?}");
    assert_eq!(bob.call(Op::ClassesList).await, Ok(serde_json::json!([])));
    assert_eq!(
        bob.call(Op::ClassGet {
            name: "italia".into()
        })
        .await,
        Ok(serde_json::Value::Null)
    );
    for op in [
        Op::ClassUpdate {
            input: ui::ClassInput {
                name: "italia".into(),
                description: "Rubata".into(),
                allowed_routes: String::new(),
            },
        },
        Op::ClassDelete {
            name: "italia".into(),
        },
    ] {
        assert!(bob.call(op).await.is_err());
    }

    // `Routes: Elenco`: le classi si vedono (dettaglio compreso) ma non si
    // toccano.
    add_user(
        &service.state,
        "acme",
        "router",
        vec![(Module::Routes, Level::Elenco)],
    )
    .await;
    let (mut router, _) = Client::connect(&service.socket).await;
    let login = router.login(Some("acme"), "router", "password123").await;
    assert!(matches!(login, ServerMsg::LoginOk { .. }), "{login:?}");
    let list = router.call(Op::ClassesList).await.unwrap();
    assert_eq!(list[0]["name"], "italia");
    let class = router
        .call(Op::ClassGet {
            name: "italia".into(),
        })
        .await
        .unwrap();
    assert_eq!(class["description"], "Chiamate in Italia");
    let input = || ui::ClassInput {
        name: "italia".into(),
        description: "x".into(),
        allowed_routes: String::new(),
    };
    for op in [
        Op::ClassRouteOptions,
        Op::ClassCreate { input: input() },
        Op::ClassUpdate { input: input() },
        Op::ClassDelete {
            name: "italia".into(),
        },
    ] {
        assert_eq!(router.call(op).await, denied());
    }

    // Classe tolta all'interno: ora si elimina.
    admin
        .call(Op::ExtensionSave {
            input: Box::new(settings("101", "", "1", false)),
        })
        .await
        .unwrap();
    admin
        .call(Op::ClassDelete {
            name: "italia".into(),
        })
        .await
        .unwrap();

    // Postazione: senza Asterisk (ARI assente) l'errore della web.
    let slug = TenantSlug::parse("acme").unwrap();
    service
        .state
        .mongo
        .tenant(&slug)
        .collection::<mongodb::bson::Document>("extensions")
        .update_one(
            mongodb::bson::doc! { "_id": "103" },
            mongodb::bson::doc! { "$set": { "hot_desk": true } },
        )
        .await
        .unwrap();
    let down = Err(ManageError::general(ui::ASTERISK_DOWN));
    assert_eq!(
        admin
            .call(Op::DeskLogin {
                desk: "103".into(),
                user: "101".into(),
            })
            .await,
        down
    );
    assert_eq!(
        admin.call(Op::DeskLogout { desk: "103".into() }).await,
        down
    );

    // Senza `Routes` niente classi; senza `Extensions: Scrittura` niente
    // PIN né postazioni.
    let (mut lister, _) = Client::connect(&service.socket).await;
    let login = lister.login(Some("acme"), "lister", "password123").await;
    assert!(matches!(login, ServerMsg::LoginOk { .. }), "{login:?}");
    assert_eq!(lister.call(Op::ClassesList).await, denied());
    assert_eq!(lister.call(Op::ExtensionFormOptions).await, denied());
    assert_eq!(
        lister
            .call(Op::ExtensionSetPin {
                number: "101".into(),
                pin: ui::Pin("4321".into()),
            })
            .await,
        denied()
    );
    assert_eq!(
        lister.call(Op::DeskLogout { desk: "103".into() }).await,
        denied()
    );
    service.shutdown().await;
}

// --- Orari, regole delle rotte, listini e fuso orario (Fase 2, pezzo 2) -----

/// Regole di un orario: lun-ven dalle 9 alle 18.
const OFFICE_RULES: &str = r#"[{"times":[{"start":"09:00","end":"18:00"}],"weekdays":[{"day":"mon"},{"day":"tue"},{"day":"wed"},{"day":"thu"},{"day":"fri"}]}]"#;

/// Le `Op` nuove hanno il nome della server function della web e il suo
/// stesso permesso (spec, decisione 6): orari e regole `Routes`, listino e
/// limite `Trunks`, fuso orario quello delle impostazioni (`Cdr`).
#[test]
fn routing_ops_are_the_web_functions_with_their_permissions() {
    use yggdrasil_server::ui_auth::{UI_SERVER_FNS, UiAccess};
    let s = String::new;
    let input = || ui::ScheduleInput {
        name: s(),
        description: s(),
        rules: s(),
    };
    let cases = [
        (Op::SchedulesList, Module::Routes, Level::Elenco),
        (Op::ScheduleGet { name: s() }, Module::Routes, Level::Elenco),
        (
            Op::SchedulePreview { name: s() },
            Module::Routes,
            Level::Elenco,
        ),
        (
            Op::ScheduleCreate { input: input() },
            Module::Routes,
            Level::Scrittura,
        ),
        (
            Op::ScheduleUpdate { input: input() },
            Module::Routes,
            Level::Scrittura,
        ),
        (
            Op::ScheduleDelete { name: s() },
            Module::Routes,
            Level::Scrittura,
        ),
        (
            Op::ScheduleCreateHolidays { name: s() },
            Module::Routes,
            Level::Scrittura,
        ),
        (
            Op::InboundRouteRules { name: s() },
            Module::Routes,
            Level::Elenco,
        ),
        (
            Op::InboundRulesSet {
                name: s(),
                rules: s(),
            },
            Module::Routes,
            Level::Scrittura,
        ),
        (
            Op::InboundRulesReorder {
                name: s(),
                rules: s(),
            },
            Module::Routes,
            Level::Scrittura,
        ),
        (
            Op::OutboundRouteRules { name: s() },
            Module::Routes,
            Level::Elenco,
        ),
        (
            Op::OutboundRulesSet {
                name: s(),
                rules: s(),
            },
            Module::Routes,
            Level::Scrittura,
        ),
        (
            Op::OutboundRulesReorder {
                name: s(),
                rules: s(),
            },
            Module::Routes,
            Level::Scrittura,
        ),
        (
            Op::OutboundFallbackSet {
                name: s(),
                trunks: s(),
                strategy: s(),
            },
            Module::Routes,
            Level::Scrittura,
        ),
        (
            Op::TrunkPricing { name: s() },
            Module::Trunks,
            Level::Lettura,
        ),
        (
            Op::TrunkTariffSet {
                name: s(),
                tariff: s(),
            },
            Module::Trunks,
            Level::Scrittura,
        ),
        (
            Op::TrunkLimitSet {
                name: s(),
                max_channels: s(),
            },
            Module::Trunks,
            Level::Scrittura,
        ),
        (Op::TenantTimezoneGet, Module::Cdr, Level::Lettura),
        (
            Op::TenantTimezoneSet { timezone: s() },
            Module::Cdr,
            Level::Scrittura,
        ),
    ];
    for (op, module, level) in cases {
        let path = format!("/api/{}", op.name());
        let function = UI_SERVER_FNS
            .iter()
            .find(|function| function.path == path)
            .unwrap_or_else(|| panic!("nessuna server function {path}"));
        match function.access {
            UiAccess::Tenant(required) => {
                assert_eq!((required.module, required.level), (module, level), "{path}");
            }
            other => panic!("{path}: accesso {other:?}"),
        }
        assert!(!op.is_platform(), "{path}");
    }
}

/// Orari, regole delle rotte (con il riordino), listino, limite e fuso
/// orario attraverso il canale, con i permessi della web e il tenant della
/// sessione.
#[tokio::test]
async fn schedules_rules_pricing_and_timezone_run_the_web_backend() {
    let (_mongo, service) = seeded().await;
    let state = &service.state;
    add_extension(state, "acme", "101").await;
    add_extension(state, "acme", "102").await;
    let (mut admin, _) = Client::connect(&service.socket).await;
    let login = admin.login(Some("acme"), "admin", "password123").await;
    assert!(matches!(login, ServerMsg::LoginOk { .. }), "{login:?}");

    // Orari: crea, elenca, leggi, anteprima, modifica, festività.
    admin
        .call(Op::ScheduleCreate {
            input: ui::ScheduleInput {
                name: "ufficio".into(),
                description: "Lun–ven 9–18".into(),
                rules: OFFICE_RULES.into(),
            },
        })
        .await
        .unwrap();
    admin
        .call(Op::ScheduleCreateHolidays {
            name: ui::HOLIDAYS_NAME.into(),
        })
        .await
        .unwrap();
    let list = admin.call(Op::SchedulesList).await.unwrap();
    let names: Vec<&str> = list
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["festivita", "ufficio"]);
    let preview = admin
        .call(Op::SchedulePreview {
            name: "ufficio".into(),
        })
        .await
        .unwrap();
    assert_eq!(
        preview.as_array().map(Vec::len),
        Some(usize::from(ui::PREVIEW_DAYS))
    );
    let refused = admin
        .call(Op::ScheduleUpdate {
            input: ui::ScheduleInput {
                name: "ufficio".into(),
                description: String::new(),
                rules: r#"[{"times":[{"start":"25:00","end":"26:00"}]}]"#.into(),
            },
        })
        .await
        .unwrap_err();
    assert_eq!(refused.field.as_deref(), Some("rules"));

    // Trunk e rotte per le regole.
    admin
        .call(Op::TrunkCreate {
            input: ui::TrunkInput {
                transport: String::new(),
                encryption: String::new(),
                name: "sede".into(),
                display_name: "Sede".into(),
                host: "sip.example.com".into(),
                port: "5060".into(),
                auth_mode: "registration".into(),
                username: "utente".into(),
                password: "segreto".into(),
                caller_id: String::new(),
            },
        })
        .await
        .unwrap();
    admin
        .call(Op::InboundRouteCreate {
            input: ui::InboundRouteInput {
                name: "centralino".into(),
                trunk: "sede".into(),
                did: "0212345678".into(),
                destination_type: "extension".into(),
                destination_number: "101".into(),
                destination_priority: None,
                external_class: None,
                full_editor: false,
            },
        })
        .await
        .unwrap();
    admin
        .call(Op::OutboundRouteCreate {
            input: ui::OutboundRouteInput {
                name: "esterne".into(),
                priority: "10".into(),
                pattern: "_0X.".into(),
                strip: "0".into(),
                prepend: String::new(),
                trunk: "sede".into(),
                caller_id: String::new(),
            },
        })
        .await
        .unwrap();

    // Regole in entrata: due regole, riordino con la permutazione intera,
    // riordino con un elenco che non è più quello salvato rifiutato.
    let first = r#"{"schedule":"ufficio","destination":{"kind":"extension","number":"101"}}"#;
    let second = r#"{"schedule":"festivita","destination":{"kind":"extension","number":"102"}}"#;
    admin
        .call(Op::InboundRulesSet {
            name: "centralino".into(),
            rules: format!("[{first},{second}]"),
        })
        .await
        .unwrap();
    admin
        .call(Op::InboundRulesReorder {
            name: "centralino".into(),
            rules: format!("[{second},{first}]"),
        })
        .await
        .unwrap();
    let view = admin
        .call(Op::InboundRouteRules {
            name: "centralino".into(),
        })
        .await
        .unwrap();
    assert_eq!(view["rules"][0]["schedule"], "festivita");
    assert_eq!(view["rules"][1]["schedule"], "ufficio");
    assert_eq!(view["fallback"]["number"], "101");
    assert_eq!(
        admin
            .call(Op::InboundRulesReorder {
                name: "centralino".into(),
                rules: format!("[{first}]"),
            })
            .await,
        Err(ManageError::general(ui::LIST_CHANGED))
    );
    // Un orario usato non si elimina.
    assert!(
        admin
            .call(Op::ScheduleDelete {
                name: "ufficio".into()
            })
            .await
            .is_err()
    );

    // Regole in uscita, riordino e gruppo «altrimenti» intero.
    let rule = |prefix: &str| {
        format!(
            r#"{{"conditions":{{"prefixes":["{prefix}"]}},"group":{{"trunks":["sede"],"strategy":"ordered"}}}}"#
        )
    };
    admin
        .call(Op::OutboundRulesSet {
            name: "esterne".into(),
            rules: format!("[{},{}]", rule("3"), rule("00")),
        })
        .await
        .unwrap();
    admin
        .call(Op::OutboundRulesReorder {
            name: "esterne".into(),
            rules: format!("[{},{}]", rule("00"), rule("3")),
        })
        .await
        .unwrap();
    admin
        .call(Op::OutboundFallbackSet {
            name: "esterne".into(),
            trunks: "sede".into(),
            strategy: "cost".into(),
        })
        .await
        .unwrap();
    let view = admin
        .call(Op::OutboundRouteRules {
            name: "esterne".into(),
        })
        .await
        .unwrap();
    assert_eq!(view["rules"][0]["conditions"]["prefixes"][0], "00");
    assert_eq!(view["fallback"]["strategy"], "cost");
    let refused = admin
        .call(Op::OutboundFallbackSet {
            name: "esterne".into(),
            trunks: String::new(),
            strategy: "ordered".into(),
        })
        .await
        .unwrap_err();
    assert_eq!(refused.field.as_deref(), Some("fallback"));

    // Listino e limite del trunk.
    admin
        .call(Op::TrunkTariffSet {
            name: "sede".into(),
            tariff: r#"[{"prefix":"39","per_minute":150,"setup":0}]"#.into(),
        })
        .await
        .unwrap();
    admin
        .call(Op::TrunkLimitSet {
            name: "sede".into(),
            max_channels: "4".into(),
        })
        .await
        .unwrap();
    let pricing = admin
        .call(Op::TrunkPricing {
            name: "sede".into(),
        })
        .await
        .unwrap();
    assert_eq!(pricing["tariff"][0]["per_minute"], 150);
    assert_eq!(pricing["max_channels"], 4);
    let refused = admin
        .call(Op::TrunkLimitSet {
            name: "sede".into(),
            max_channels: "0".into(),
        })
        .await
        .unwrap_err();
    assert_eq!(refused.field.as_deref(), Some("max_channels"));

    // Fuso orario: con il permesso delle impostazioni (`Cdr`), che `admin`
    // non ha.
    assert_eq!(admin.call(Op::TenantTimezoneGet).await, denied());
    add_user(state, "acme", "tz", vec![(Module::Cdr, Level::Scrittura)]).await;
    let (mut tz, _) = Client::connect(&service.socket).await;
    let login = tz.login(Some("acme"), "tz", "password123").await;
    assert!(matches!(login, ServerMsg::LoginOk { .. }), "{login:?}");
    assert_eq!(
        tz.call(Op::TenantTimezoneGet).await,
        Ok(serde_json::json!("Europe/Rome"))
    );
    let refused = tz
        .call(Op::TenantTimezoneSet {
            timezone: "Marte/Base".into(),
        })
        .await
        .unwrap_err();
    assert_eq!(refused.field.as_deref(), Some("timezone"));
    tz.call(Op::TenantTimezoneSet {
        timezone: "Europe/London".into(),
    })
    .await
    .unwrap();
    assert_eq!(
        tz.call(Op::TenantTimezoneGet).await,
        Ok(serde_json::json!("Europe/London"))
    );
    assert_eq!(tz.call(Op::SchedulesList).await, denied());

    // Il tenant della sessione: `bob` di beta non vede né tocca nulla di
    // acme.
    let (mut bob, _) = Client::connect(&service.socket).await;
    let login = bob.login(Some("beta"), "bob", "password123").await;
    assert!(matches!(login, ServerMsg::LoginOk { .. }), "{login:?}");
    assert_eq!(bob.call(Op::SchedulesList).await, Ok(serde_json::json!([])));
    for op in [
        Op::ScheduleGet {
            name: "ufficio".into(),
        },
        Op::InboundRouteRules {
            name: "centralino".into(),
        },
        Op::OutboundRouteRules {
            name: "esterne".into(),
        },
        Op::TrunkPricing {
            name: "sede".into(),
        },
    ] {
        assert_eq!(bob.call(op).await, Ok(serde_json::Value::Null));
    }
    for op in [
        Op::ScheduleDelete {
            name: "festivita".into(),
        },
        Op::InboundRulesSet {
            name: "centralino".into(),
            rules: "[]".into(),
        },
        Op::OutboundFallbackSet {
            name: "esterne".into(),
            trunks: "sede".into(),
            strategy: "ordered".into(),
        },
        Op::TrunkLimitSet {
            name: "sede".into(),
            max_channels: String::new(),
        },
    ] {
        // Nel tenant di bob nessuno di questi esiste.
        let name = op.name();
        assert_eq!(
            bob.call(op).await,
            Err(ManageError::general(ui::NOT_FOUND)),
            "{name}"
        );
    }
    // In acme nulla è cambiato.
    let view = admin
        .call(Op::InboundRouteRules {
            name: "centralino".into(),
        })
        .await
        .unwrap();
    assert_eq!(view["rules"].as_array().map(Vec::len), Some(2));
    let detail = admin
        .call(Op::ScheduleGet {
            name: "festivita".into(),
        })
        .await
        .unwrap();
    assert_eq!(detail["name"], "festivita");
    let view = admin
        .call(Op::OutboundRouteRules {
            name: "esterne".into(),
        })
        .await
        .unwrap();
    assert_eq!(
        view["fallback"],
        serde_json::json!({"trunks": ["sede"], "strategy": "cost"})
    );
    let pricing = admin
        .call(Op::TrunkPricing {
            name: "sede".into(),
        })
        .await
        .unwrap();
    assert_eq!(pricing["max_channels"], 4);

    // `Routes: Elenco`: orari e regole si vedono ma non si toccano; listino
    // solo con `Trunks: Lettura`.
    add_user(
        state,
        "acme",
        "router",
        vec![
            (Module::Routes, Level::Elenco),
            (Module::Trunks, Level::Elenco),
        ],
    )
    .await;
    let (mut router, _) = Client::connect(&service.socket).await;
    let login = router.login(Some("acme"), "router", "password123").await;
    assert!(matches!(login, ServerMsg::LoginOk { .. }), "{login:?}");
    let detail = router
        .call(Op::ScheduleGet {
            name: "ufficio".into(),
        })
        .await
        .unwrap();
    assert_eq!(detail["used_by"], serde_json::json!(["centralino"]));
    assert!(
        router
            .call(Op::OutboundRouteRules {
                name: "esterne".into()
            })
            .await
            .is_ok()
    );
    for op in [
        Op::ScheduleCreateHolidays {
            name: "altre".into(),
        },
        Op::ScheduleDelete {
            name: "festivita".into(),
        },
        Op::InboundRulesReorder {
            name: "centralino".into(),
            rules: "[]".into(),
        },
        Op::OutboundRulesSet {
            name: "esterne".into(),
            rules: "[]".into(),
        },
        Op::TrunkPricing {
            name: "sede".into(),
        },
        Op::TrunkTariffSet {
            name: "sede".into(),
            tariff: "[]".into(),
        },
        Op::TenantTimezoneGet,
    ] {
        assert_eq!(router.call(op).await, denied());
    }
    service.shutdown().await;
}

// --- Audio, IVR, ring group, code e follow-me (Fase 2, pezzo 3) -------------

/// Una `Op` per ogni server function nuova, con il suo modulo e livello.
fn call_app_cases() -> Vec<(Op, Module, Level)> {
    let s = String::new;
    vec![
        (Op::SoundsList, Module::Sounds, Level::Elenco),
        (Op::SoundGet { name: s() }, Module::Sounds, Level::Elenco),
        (
            Op::SoundCreate {
                name: s(),
                description: s(),
                phone_code: s(),
            },
            Module::Sounds,
            Level::Scrittura,
        ),
        (
            Op::SoundUpdate {
                name: s(),
                description: s(),
                phone_code: s(),
            },
            Module::Sounds,
            Level::Scrittura,
        ),
        (
            Op::SoundDelete { name: s() },
            Module::Sounds,
            Level::Scrittura,
        ),
        (Op::IvrsList, Module::Ivr, Level::Elenco),
        (Op::IvrGet { name: s() }, Module::Ivr, Level::Elenco),
        (Op::IvrOptions, Module::Ivr, Level::Scrittura),
        (
            Op::IvrSave {
                creating: true,
                payload: s(),
            },
            Module::Ivr,
            Level::Scrittura,
        ),
        (Op::IvrDelete { name: s() }, Module::Ivr, Level::Scrittura),
        (Op::RingGroupsList, Module::RingGroups, Level::Elenco),
        (
            Op::RingGroupGet { name: s() },
            Module::RingGroups,
            Level::Elenco,
        ),
        (Op::RingGroupOptions, Module::RingGroups, Level::Scrittura),
        (
            Op::RingGroupSave {
                creating: true,
                payload: s(),
            },
            Module::RingGroups,
            Level::Scrittura,
        ),
        (
            Op::RingGroupDelete { name: s() },
            Module::RingGroups,
            Level::Scrittura,
        ),
        (
            Op::QueueAppGet { number: s() },
            Module::Queues,
            Level::Lettura,
        ),
        (Op::QueueAppOptions, Module::Queues, Level::Scrittura),
        (
            Op::QueueAppSave {
                number: s(),
                payload: s(),
            },
            Module::Queues,
            Level::Scrittura,
        ),
        (Op::QueueLive { number: s() }, Module::Queues, Level::Elenco),
        (
            Op::QueueAgentAction {
                number: s(),
                extension: s(),
                action: s(),
            },
            Module::Queues,
            Level::Scrittura,
        ),
        (
            Op::FollowMeGet { number: s() },
            Module::Extensions,
            Level::Elenco,
        ),
        (Op::FollowMeOptions, Module::Extensions, Level::Scrittura),
        (
            Op::FollowMeSave {
                number: s(),
                payload: s(),
            },
            Module::Extensions,
            Level::Scrittura,
        ),
        (
            Op::FollowMeClear { number: s() },
            Module::Extensions,
            Level::Scrittura,
        ),
        (
            Op::FollowMeSetActive {
                number: s(),
                active: true,
            },
            Module::Extensions,
            Level::Scrittura,
        ),
        (
            Op::TrunkForeignCliSet {
                name: s(),
                accepts: true,
            },
            Module::Trunks,
            Level::Scrittura,
        ),
        (Op::TenantLanguageGet, Module::Cdr, Level::Lettura),
        (
            Op::TenantLanguageSet { language: s() },
            Module::Cdr,
            Level::Scrittura,
        ),
        (
            Op::InboundRouteRefused { name: s() },
            Module::Routes,
            Level::Lettura,
        ),
    ]
}

#[test]
fn call_app_ops_are_the_web_functions_with_their_permissions() {
    use yggdrasil_server::ui_auth::{UI_SERVER_FNS, UiAccess};
    for (op, module, level) in call_app_cases() {
        let path = format!("/api/{}", op.name());
        let function = UI_SERVER_FNS
            .iter()
            .find(|function| function.path == path)
            .unwrap_or_else(|| panic!("nessuna server function {path}"));
        match function.access {
            UiAccess::Tenant(required) => {
                assert_eq!((required.module, required.level), (module, level), "{path}");
            }
            other => panic!("{path}: accesso {other:?}"),
        }
        assert!(!op.is_platform(), "{path}");
    }
}

/// WAV PCM di un decimo di secondo.
fn short_wav() -> Vec<u8> {
    let samples = 800u32;
    let data = samples * 2;
    let mut out = Vec::new();
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&8000u32.to_le_bytes());
    out.extend_from_slice(&16000u32.to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data.to_le_bytes());
    out.resize(out.len() + data as usize, 0);
    out
}

/// Importazione dalla cartella del tenant: solo un nome, solo la cartella
/// propria, niente collegamenti né FIFO, un errore unico.
#[tokio::test]
async fn sound_import_stays_in_the_tenant_folder() {
    use yggdrasil_server::ui_call_apps::{import_sound, read_import_file};
    use yggdrasil_ui::call_apps::{SOUND_IMPORT_UNAVAILABLE, SOUND_WRONG_TYPE};
    let (_mongo, service) = seeded().await;
    let state = &service.state;
    for tenant in ["acme", "beta"] {
        add_user(
            state,
            tenant,
            "audio",
            vec![(Module::Sounds, Level::Scrittura)],
        )
        .await;
    }
    add_user(
        state,
        "acme",
        "ascolta",
        vec![(Module::Sounds, Level::Elenco)],
    )
    .await;
    let (mut acme, _) = Client::connect(&service.socket).await;
    acme.login(Some("acme"), "audio", "password123").await;
    let (mut reader, _) = Client::connect(&service.socket).await;
    reader.login(Some("acme"), "ascolta", "password123").await;
    acme.call(Op::SoundCreate {
        name: "saluto".into(),
        description: String::new(),
        phone_code: String::new(),
    })
    .await
    .unwrap();

    let root = tempfile::tempdir().unwrap();
    let base = root.path().join("import");
    let (own, other) = (base.join("acme"), base.join("beta"));
    std::fs::create_dir_all(&own).unwrap();
    std::fs::create_dir_all(&other).unwrap();
    std::fs::write(own.join("saluto.wav"), short_wav()).unwrap();
    std::fs::write(own.join("finto.wav"), "non è un wav").unwrap();
    std::fs::write(other.join("privato.wav"), short_wav()).unwrap();
    std::fs::create_dir(own.join("cartella.wav")).unwrap();
    std::os::unix::fs::symlink(other.join("privato.wav"), own.join("link.wav")).unwrap();
    let fifo = std::ffi::CString::new(own.join("fifo.wav").to_str().unwrap()).unwrap();
    // SAFETY: percorso valido terminato da NUL, per la sola durata della chiamata.
    assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) }, 0);
    // La cartella di un tenant come collegamento a quella di un altro.
    std::os::unix::fs::symlink(&other, base.join("gamma")).unwrap();

    let data = state.asterisk_data_dir.clone();
    let read = |slug: &str, file: &str| read_import_file(&base, &data, slug, file);
    assert_eq!(read("acme", "saluto.wav").unwrap(), short_wav());
    for (slug, file) in [
        ("acme", "assente.wav"),
        ("acme", "privato.wav"),
        ("acme", "link.wav"),
        ("acme", "cartella.wav"),
        ("acme", "../beta/privato.wav"),
        ("acme", "..wav"),
        ("acme", "a/b.wav"),
        ("acme", "/etc/passwd.wav"),
        ("acme", "a\0b.wav"),
        ("acme", ""),
        ("gamma", "privato.wav"),
        ("delta", "saluto.wav"),
    ] {
        assert_eq!(
            read(slug, file),
            Err(SOUND_IMPORT_UNAVAILABLE),
            "{slug}/{file}"
        );
    }
    // Una FIFO non blocca: stesso errore, entro il tempo del test.
    let (fifo_base, fifo_data) = (base.clone(), data.clone());
    let outcome = tokio::time::timeout(
        TIMEOUT,
        tokio::task::spawn_blocking(move || {
            read_import_file(&fifo_base, &fifo_data, "acme", "fifo.wav")
        }),
    )
    .await
    .expect("la FIFO ha bloccato la lettura")
    .unwrap();
    assert_eq!(outcome, Err(SOUND_IMPORT_UNAVAILABLE));
    assert_eq!(read("acme", "nota.txt"), Err(SOUND_WRONG_TYPE));
    // Dentro i dati del servizio: rifiutata anche se è la cartella del tenant.
    let inside = data.join("import");
    std::fs::create_dir_all(inside.join("acme")).unwrap();
    std::fs::write(inside.join("acme/saluto.wav"), short_wav()).unwrap();
    assert_eq!(
        read_import_file(&inside, &data, "acme", "saluto.wav"),
        Err(SOUND_IMPORT_UNAVAILABLE)
    );

    let tenant = |slug: &str| {
        let slug = TenantSlug::parse(slug).unwrap();
        let db = state.mongo.tenant(&slug);
        TenantContext { slug, db }
    };
    let context = tenant("acme");
    import_sound(state, &context, &base, "saluto", "saluto.wav")
        .await
        .unwrap();
    let row = acme
        .call(Op::SoundGet {
            name: "saluto".into(),
        })
        .await
        .unwrap();
    assert_eq!(row["state"], "Uploaded");
    assert!(row["duration_ms"].as_u64().unwrap() > 0);
    let error = import_sound(state, &context, &base, "saluto", "finto.wav")
        .await
        .unwrap_err();
    assert_eq!(error.field.as_deref(), Some("path"));
    // L'audio di un altro tenant non si raggiunge.
    assert!(
        import_sound(state, &tenant("beta"), &base, "saluto", "privato.wav")
            .await
            .is_err()
    );

    // Dal canale: permesso, poi la cartella vera (qui non esiste): errore unico.
    let upload = |file: &str| Op::SoundUploadPath {
        name: "saluto".into(),
        file: file.to_string(),
    };
    assert_eq!(reader.call(upload("saluto.wav")).await, denied());
    for file in ["saluto.wav", "../beta/privato.wav"] {
        let error = acme.call(upload(file)).await.unwrap_err();
        assert_eq!(error.field.as_deref(), Some("path"), "{file}");
        assert_eq!(error.message, SOUND_IMPORT_UNAVAILABLE, "{file}");
    }
    service.shutdown().await;
}

/// Le `Op` nuove passano dal canale con il tenant della sessione.
#[tokio::test]
async fn call_app_ops_keep_permissions_and_tenant_isolation() {
    let (_mongo, service) = seeded().await;
    let state = &service.state;
    let everything = vec![
        (Module::Sounds, Level::Scrittura),
        (Module::Ivr, Level::Scrittura),
        (Module::RingGroups, Level::Scrittura),
        (Module::Extensions, Level::Scrittura),
        (Module::Queues, Level::Scrittura),
        (Module::Cdr, Level::Scrittura),
    ];
    add_user(state, "acme", "capo", everything.clone()).await;
    add_user(state, "beta", "capo", everything).await;
    add_extension(state, "acme", "101").await;
    let (mut acme, _) = Client::connect(&service.socket).await;
    acme.login(Some("acme"), "capo", "password123").await;
    let (mut beta, _) = Client::connect(&service.socket).await;
    beta.login(Some("beta"), "capo", "password123").await;
    let (mut lister, _) = Client::connect(&service.socket).await;
    lister.login(Some("acme"), "lister", "password123").await;

    acme.call(Op::SoundCreate {
        name: "benvenuto".into(),
        description: String::new(),
        phone_code: String::new(),
    })
    .await
    .unwrap();
    let hangup = ui::RuleDestination {
        kind: "hangup".into(),
        number: String::new(),
        priority: None,
        greeting: None,
    };
    let form = ui::IvrForm {
        name: "menu".into(),
        number: String::new(),
        greeting: "benvenuto".into(),
        options: vec![ui::IvrOptionForm {
            key: "1".into(),
            destination: hangup.clone(),
        }],
        timeout_s: 5,
        timeout_repeats: 1,
        no_input: hangup.clone(),
        invalid_sound: String::new(),
        invalid_attempts: 3,
        invalid: hangup,
        direct_dial: false,
        external_class: String::new(),
    };
    acme.call(Op::IvrSave {
        creating: true,
        payload: serde_json::to_string(&form).unwrap(),
    })
    .await
    .unwrap();

    // Tasti doppi: rifiutati sul campo delle opzioni.
    let mut doubled = form.clone();
    doubled.options.push(doubled.options[0].clone());
    let error = acme
        .call(Op::IvrSave {
            creating: false,
            payload: serde_json::to_string(&doubled).unwrap(),
        })
        .await
        .unwrap_err();
    assert_eq!(error.field.as_deref(), Some("options"));

    // Audio in uso: localizzato in chi lo usa.
    let row = acme
        .call(Op::SoundGet {
            name: "benvenuto".into(),
        })
        .await
        .unwrap();
    assert_eq!(row["used_by"], serde_json::json!(["IVR menu"]));

    // Isolamento: il tenant `beta` non vede l'IVR di `acme`.
    let list = beta.call(Op::IvrsList).await.unwrap();
    assert_eq!(list, serde_json::json!([]));
    let other = beta
        .call(Op::IvrGet {
            name: "menu".into(),
        })
        .await
        .unwrap();
    assert!(other.is_null());

    // Permessi: chi ha solo `Extensions: Elenco`.
    assert!(
        lister
            .call(Op::FollowMeGet {
                number: "101".into()
            })
            .await
            .is_ok()
    );
    for op in [
        Op::SoundsList,
        Op::IvrsList,
        Op::RingGroupsList,
        Op::QueueAppOptions,
        Op::FollowMeOptions,
        Op::TenantLanguageGet,
        Op::FollowMeSetActive {
            number: "101".into(),
            active: true,
        },
        Op::SoundUploadPath {
            name: "benvenuto".into(),
            file: "a.wav".into(),
        },
    ] {
        assert_eq!(lister.call(op).await, denied());
    }
    service.shutdown().await;
}

// --- Parcheggio, paging e filtro segretaria (Fase 2, pezzo 4) ---------------

/// Una `Op` per ogni server function nuova, con il suo modulo e livello.
fn call_service_cases() -> Vec<(Op, Module, Level)> {
    let s = String::new;
    vec![
        (Op::ParkingLotsList, Module::Parking, Level::Elenco),
        (
            Op::ParkingLotGet { name: s() },
            Module::Parking,
            Level::Elenco,
        ),
        (Op::ParkingLotOptions, Module::Parking, Level::Scrittura),
        (
            Op::ParkingLotSave {
                creating: true,
                payload: s(),
            },
            Module::Parking,
            Level::Scrittura,
        ),
        (
            Op::ParkingLotDelete { name: s() },
            Module::Parking,
            Level::Scrittura,
        ),
        (
            Op::ParkingLive { name: s() },
            Module::Parking,
            Level::Elenco,
        ),
        (Op::PageGroupsList, Module::Paging, Level::Elenco),
        (
            Op::PageGroupGet { name: s() },
            Module::Paging,
            Level::Elenco,
        ),
        (Op::PageGroupOptions, Module::Paging, Level::Scrittura),
        (
            Op::PageGroupSave {
                creating: true,
                payload: s(),
            },
            Module::Paging,
            Level::Scrittura,
        ),
        (
            Op::PageGroupDelete { name: s() },
            Module::Paging,
            Level::Scrittura,
        ),
        (
            Op::SecretaryFilterGet { number: s() },
            Module::Extensions,
            Level::Elenco,
        ),
        (
            Op::SecretaryFilterSave {
                number: s(),
                payload: s(),
            },
            Module::Extensions,
            Level::Scrittura,
        ),
        (
            Op::SecretaryFilterClear { number: s() },
            Module::Extensions,
            Level::Scrittura,
        ),
        (
            Op::SecretaryFilterSetActive {
                number: s(),
                active: true,
            },
            Module::Extensions,
            Level::Scrittura,
        ),
    ]
}

#[test]
fn call_service_ops_are_the_web_functions_with_their_permissions() {
    use yggdrasil_server::ui_auth::{UI_SERVER_FNS, UiAccess};
    for (op, module, level) in call_service_cases() {
        let path = format!("/api/{}", op.name());
        let function = UI_SERVER_FNS
            .iter()
            .find(|function| function.path == path)
            .unwrap_or_else(|| panic!("nessuna server function {path}"));
        match function.access {
            UiAccess::Tenant(required) => {
                assert_eq!((required.module, required.level), (module, level), "{path}");
            }
            other => panic!("{path}: accesso {other:?}"),
        }
        assert!(!op.is_platform(), "{path}");
    }
}

/// Dal canale valgono i permessi della web: chi legge non scrive, un
/// modulo non apre l'altro, un tenant non vede i dati di un altro e il
/// chiamante di uno slot arriva censurato a chi non ha i dati personali.
#[tokio::test]
async fn dispatch_enforces_permissions() {
    use mongodb::bson::DateTime;
    use yggdrasil_telephony::parking::{ParkState, ParkedCall, claim_slot};
    let (_mongo, service) = seeded().await;
    let state = &service.state;
    add_extension(state, "acme", "101").await;
    add_user(
        state,
        "acme",
        "gestore",
        vec![
            (Module::Parking, Level::Scrittura),
            (Module::Paging, Level::Scrittura),
            (Module::Extensions, Level::Scrittura),
        ],
    )
    .await;
    add_user(
        state,
        "acme",
        "lettore",
        vec![
            (Module::Parking, Level::Elenco),
            (Module::Paging, Level::Elenco),
            (Module::Extensions, Level::Elenco),
        ],
    )
    .await;
    add_user(
        state,
        "acme",
        "solo-parcheggio",
        vec![(Module::Parking, Level::Scrittura)],
    )
    .await;
    add_user(
        state,
        "beta",
        "gestore",
        vec![
            (Module::Parking, Level::Scrittura),
            (Module::Paging, Level::Scrittura),
        ],
    )
    .await;
    let connect = |tenant: &'static str, user: &'static str| {
        let socket = service.socket.clone();
        async move {
            let (mut client, _) = Client::connect(&socket).await;
            client.login(Some(tenant), user, "password123").await;
            client
        }
    };
    let mut gestore = connect("acme", "gestore").await;
    let mut lettore = connect("acme", "lettore").await;
    let mut parcheggio = connect("acme", "solo-parcheggio").await;
    let mut beta = connect("beta", "gestore").await;

    // Scrive chi ha `Scrittura`: lotto e gruppo si creano dal canale.
    let hangup = ui::RuleDestination {
        kind: "hangup".into(),
        number: String::new(),
        priority: None,
        greeting: None,
    };
    let lot = ui::ParkingLotForm {
        name: "principale".into(),
        number: "750".into(),
        first_slot: 751,
        slot_count: 3,
        timeout_s: 90,
        return_to_parker: true,
        on_timeout: hangup.clone(),
        fallback: ui::RuleDestination {
            kind: "extension".into(),
            number: "101".into(),
            priority: None,
            greeting: None,
        },
        music_class: String::new(),
        announce_slot: true,
    };
    let save_lot = |lot: &ui::ParkingLotForm, creating| Op::ParkingLotSave {
        creating,
        payload: serde_json::to_string(lot).unwrap(),
    };
    gestore.call(save_lot(&lot, true)).await.unwrap();
    // Gli intervalli sono quelli condivisi con la web, sul campo.
    let mut wrong = lot.clone();
    wrong.timeout_s = 5;
    let error = gestore.call(save_lot(&wrong, false)).await.unwrap_err();
    assert_eq!(error.field.as_deref(), Some("timeout_s"));
    assert_eq!(error.message, ui::INVALID_PARK_TIMEOUT);
    let group = ui::PageGroupForm {
        name: "tutti".into(),
        number: "790".into(),
        members: vec!["101".into()],
        mode: "one_way".into(),
        skip_busy: true,
        auto_answer: "auto".into(),
        max_seconds: 120,
        allowed_classes: Vec::new(),
    };
    gestore
        .call(Op::PageGroupSave {
            creating: true,
            payload: serde_json::to_string(&group).unwrap(),
        })
        .await
        .unwrap();

    // Chi legge vede, ma non scrive né apre le scelte del modulo.
    let list = lettore.call(Op::ParkingLotsList).await.unwrap();
    assert_eq!(list[0]["name"], "principale");
    assert!(
        lettore
            .call(Op::ParkingLotGet {
                name: "principale".into()
            })
            .await
            .is_ok()
    );
    let groups = lettore.call(Op::PageGroupsList).await.unwrap();
    assert_eq!(groups[0]["name"], "tutti");
    assert!(
        lettore
            .call(Op::SecretaryFilterGet {
                number: "101".into()
            })
            .await
            .is_ok()
    );
    for op in [
        Op::ParkingLotOptions,
        save_lot(&lot, false),
        Op::ParkingLotDelete {
            name: "principale".into(),
        },
        Op::PageGroupOptions,
        Op::PageGroupSave {
            creating: false,
            payload: serde_json::to_string(&group).unwrap(),
        },
        Op::PageGroupDelete {
            name: "tutti".into(),
        },
        Op::SecretaryFilterSave {
            number: "101".into(),
            payload: "{}".into(),
        },
        Op::SecretaryFilterClear {
            number: "101".into(),
        },
        Op::SecretaryFilterSetActive {
            number: "101".into(),
            active: true,
        },
    ] {
        assert_eq!(lettore.call(op).await, denied());
    }

    // Un modulo non apre l'altro.
    for op in [
        Op::PageGroupsList,
        Op::PageGroupGet {
            name: "tutti".into(),
        },
        Op::PageGroupOptions,
        Op::SecretaryFilterGet {
            number: "101".into(),
        },
    ] {
        assert_eq!(parcheggio.call(op).await, denied());
    }

    // Il chiamante di uno slot arriva censurato: nessuno dei due ha
    // `PersonalData: Lettura`.
    let slug = TenantSlug::parse("acme").unwrap();
    let now = DateTime::now().timestamp_millis();
    claim_slot(
        &state.mongo.tenant(&slug),
        &ParkedCall {
            lot: "principale".into(),
            slot: 752,
            channel: "PJSIP/ch-752".into(),
            state: ParkState::Parked,
            parked_by: Some("101".into()),
            caller: "+390698765432".into(),
            parked_at: DateTime::from_millis(now - 10_000),
            deadline: DateTime::from_millis(now + 60_000),
            bridge: None,
        },
    )
    .await
    .unwrap();
    for client in [&mut gestore, &mut lettore] {
        let live = client
            .call(Op::ParkingLive {
                name: "principale".into(),
            })
            .await
            .unwrap();
        let slots = live["slots"].as_array().unwrap();
        assert_eq!(slots.len(), 3);
        let busy = slots.iter().find(|slot| slot["slot"] == 752).unwrap();
        assert_eq!(busy["state"], "parked");
        let caller = busy["caller"].as_str().unwrap();
        assert!(!caller.contains("698765432"), "{caller}");
    }

    // I numeri che passano del filtro arrivano censurati senza dati
    // personali, pattern compresi.
    add_extension(state, "acme", "102").await;
    let mut filter =
        yggdrasil_telephony::secretary_filter::SecretaryFilter::new("101", vec!["102".to_string()]);
    filter.pass_numbers = vec!["+393331234567".to_string(), "_0331X.".to_string()];
    yggdrasil_telephony::secretary_filter::create_filter(&state.mongo.tenant(&slug), &filter)
        .await
        .unwrap();
    for client in [&mut gestore, &mut lettore] {
        let view = client
            .call(Op::SecretaryFilterGet {
                number: "101".into(),
            })
            .await
            .unwrap();
        assert_eq!(view["numbers_visible"], false);
        assert_eq!(
            view["form"]["pass_numbers"],
            serde_json::json!(["+39 333 ••• •567", "pattern nascosto"])
        );
    }

    // Isolamento: il tenant `beta` non vede lotti né gruppi di `acme`.
    assert_eq!(
        beta.call(Op::ParkingLotsList).await.unwrap(),
        serde_json::json!([])
    );
    assert!(
        beta.call(Op::ParkingLotGet {
            name: "principale".into()
        })
        .await
        .unwrap()
        .is_null()
    );
    assert_eq!(
        beta.call(Op::PageGroupsList).await.unwrap(),
        serde_json::json!([])
    );
    service.shutdown().await;
}

// --- Segreteria e conferenze (Fase 2, pezzo 5) -------------------------------

/// Scrive un messaggio nello spool della casella `number` di acme.
pub(crate) fn put_message(spool: &Path, number: &str, folder: &str, index: u32, callerid: &str) {
    let dir = spool.join("tenant-acme").join(number).join(folder);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join(format!("msg{index:04}.txt")),
        format!(
            ";\n; Message Information file\n;\n[message]\norigmailbox={number}\ncallerid={callerid}\norigtime=1795000000\nduration=12\n"
        ),
    )
    .unwrap();
    std::fs::write(dir.join(format!("msg{index:04}.wav")), b"audio").unwrap();
}

/// Riferimento di un messaggio dalla riga JSON dell'elenco.
pub(crate) fn message_ref(row: &serde_json::Value) -> yggdrasil_tui::MessageRef {
    yggdrasil_tui::MessageRef {
        folder: serde_json::from_value(row["folder"].clone()).unwrap(),
        index: u32::try_from(row["index"].as_u64().unwrap()).unwrap(),
        id: row["id"].as_str().unwrap().to_string(),
    }
}

/// Dal canale valgono i permessi delle rotte REST: chi legge non scrive, un
/// modulo non apre l'altro, un tenant non vede i dati di un altro, il
/// chiamante esterno arriva censurato e il runtime giù mostra il messaggio
/// del 503. Chi accede alla sessione riceve i livelli dei due moduli.
#[tokio::test]
async fn dispatch_enforces_permissions_for_voicemail_and_conferences() {
    use yggdrasil_server::services::conferences::{self, RoomInput};
    use yggdrasil_server::services::voicemail::{self, BoxInput};
    let (_mongo, service) = seeded().await;
    let state = &service.state;
    add_extension(state, "acme", "101").await;
    add_extension(state, "acme", "102").await;
    let slug = TenantSlug::parse("acme").unwrap();
    let tenant = TenantContext {
        db: state.mongo.tenant(&slug),
        slug,
    };
    voicemail::set_box(
        state,
        &tenant,
        "101",
        serde_json::from_value::<BoxInput>(
            serde_json::json!({ "enabled": true, "pin": { "set": "4321" } }),
        )
        .unwrap(),
    )
    .await
    .unwrap();
    conferences::create(
        state,
        &tenant,
        "800",
        serde_json::from_value::<RoomInput>(serde_json::json!({ "name": "riunione" })).unwrap(),
    )
    .await
    .unwrap();
    let spool = yggdrasil_asterisk_supervisor::voicemail_spool_dir(&state.asterisk_data_dir);
    put_message(&spool, "101", "INBOX", 0, "\"Rossi\" <3331234567>");
    put_message(&spool, "101", "INBOX", 1, "<102>");

    let both = |level| vec![(Module::Voicemail, level), (Module::Conferences, level)];
    add_user(state, "acme", "gestore", both(Level::Scrittura)).await;
    add_user(state, "acme", "lettore", both(Level::Elenco)).await;
    add_user(
        state,
        "acme",
        "solo-segreteria",
        vec![(Module::Voicemail, Level::Scrittura)],
    )
    .await;
    add_user(state, "beta", "gestore", both(Level::Scrittura)).await;
    let connect = |tenant: &'static str, user: &'static str| {
        let socket = service.socket.clone();
        async move {
            let (mut client, _) = Client::connect(&socket).await;
            let reply = client.login(Some(tenant), user, "password123").await;
            (client, reply)
        }
    };
    let (mut gestore, reply) = connect("acme", "gestore").await;
    match reply {
        ServerMsg::LoginOk {
            identity: Identity::Tenant { permissions, .. },
        } => {
            assert_eq!(permissions.voicemail, AccessLevel::Scrittura);
            assert_eq!(permissions.conferences, AccessLevel::Scrittura);
        }
        other => panic!("atteso LoginOk, ricevuto {other:?}"),
    }
    let (mut lettore, reply) = connect("acme", "lettore").await;
    match reply {
        ServerMsg::LoginOk {
            identity: Identity::Tenant { permissions, .. },
        } => {
            assert_eq!(permissions.voicemail, AccessLevel::Elenco);
            assert_eq!(permissions.conferences, AccessLevel::Elenco);
        }
        other => panic!("atteso LoginOk, ricevuto {other:?}"),
    }
    let (mut segreteria, _) = connect("acme", "solo-segreteria").await;
    let (mut beta, _) = connect("beta", "gestore").await;

    // Chi legge vede caselle e messaggi, con il numero esterno censurato.
    let boxes = lettore.call(Op::VoicemailBoxesList).await.unwrap();
    assert_eq!(boxes[0]["extension"], "101");
    assert_eq!(boxes[0]["new"], 2);
    let messages = lettore
        .call(Op::VoicemailMessages {
            number: "101".into(),
        })
        .await
        .unwrap();
    let text = messages.to_string();
    assert!(!text.contains("3331234567"), "{text}");
    assert!(text.contains("102"), "{text}");
    let reference = message_ref(&messages[0]);
    let rooms = lettore.call(Op::ConferenceRoomsList).await.unwrap();
    assert_eq!(rooms[0]["number"], "800");
    assert!(
        lettore
            .call(Op::ConferenceLive {
                number: "800".into()
            })
            .await
            .is_ok()
    );

    // Ma non scrive.
    for op in [
        Op::VoicemailMarkRead {
            number: "101".into(),
            message: reference.clone(),
        },
        Op::VoicemailMessageDelete {
            number: "101".into(),
            message: reference.clone(),
        },
        Op::ConferenceParticipant {
            number: "800".into(),
            channel: "PJSIP/x".into(),
            action: yggdrasil_tui::ParticipantAction::Kick,
        },
        Op::ConferenceRoomAction {
            number: "800".into(),
            action: yggdrasil_tui::RoomAction::End,
        },
    ] {
        assert_eq!(lettore.call(op).await, denied());
    }

    // Un modulo non apre l'altro.
    for op in [
        Op::ConferenceRoomsList,
        Op::ConferenceLive {
            number: "800".into(),
        },
    ] {
        assert_eq!(segreteria.call(op).await, denied());
    }

    // «Segna letto» sposta il messaggio nei vecchi; con lo stesso
    // riferimento, ormai superato, l'elenco risulta cambiato.
    gestore
        .call(Op::VoicemailMarkRead {
            number: "101".into(),
            message: reference.clone(),
        })
        .await
        .unwrap();
    let boxes = gestore.call(Op::VoicemailBoxesList).await.unwrap();
    assert_eq!(boxes[0]["new"], 1);
    assert_eq!(boxes[0]["old"], 1);
    let stale = gestore
        .call(Op::VoicemailMarkRead {
            number: "101".into(),
            message: reference.clone(),
        })
        .await
        .unwrap_err();
    assert_eq!(stale.message, "L'elenco è cambiato: aggiorna");

    // Il runtime giù mostra il messaggio del 503.
    let down = gestore
        .call(Op::ConferenceRoomAction {
            number: "800".into(),
            action: yggdrasil_tui::RoomAction::Lock,
        })
        .await
        .unwrap_err();
    assert!(
        down.message.contains("non connessi ad Asterisk"),
        "{down:?}"
    );

    // Chi può, cancella.
    let remaining = gestore
        .call(Op::VoicemailMessages {
            number: "101".into(),
        })
        .await
        .unwrap();
    gestore
        .call(Op::VoicemailMessageDelete {
            number: "101".into(),
            message: message_ref(&remaining[0]),
        })
        .await
        .unwrap();
    let boxes = gestore.call(Op::VoicemailBoxesList).await.unwrap();
    assert_eq!(
        boxes[0]["new"].as_u64().unwrap() + boxes[0]["old"].as_u64().unwrap(),
        1
    );

    // Isolamento: il tenant `beta` non vede caselle né sale di `acme`.
    assert_eq!(
        beta.call(Op::VoicemailBoxesList).await.unwrap(),
        serde_json::json!([])
    );
    assert_eq!(
        beta.call(Op::ConferenceRoomsList).await.unwrap(),
        serde_json::json!([])
    );
    assert!(
        beta.call(Op::VoicemailMessages {
            number: "101".into()
        })
        .await
        .is_err()
    );
    assert!(
        beta.call(Op::ConferenceLive {
            number: "800".into()
        })
        .await
        .is_err()
    );
    service.shutdown().await;
}

// --- Registrazioni (Fase 2, pezzo 6) ------------------------------------------

/// Dal canale valgono i permessi delle rotte REST: chi legge non cancella,
/// le opzioni «Registra» seguono il permesso dell'oggetto e non danno
/// accesso ai file, il numero esterno arriva censurato, un tenant non vede
/// le registrazioni di un altro. Chi accede alla sessione riceve il livello
/// del modulo.
#[tokio::test]
async fn dispatch_enforces_permissions_for_recordings() {
    use mongodb::bson::DateTime as BsonDateTime;
    use yggdrasil_server::recordings::recordings_root;
    use yggdrasil_server::services::conferences::{self, RoomInput};
    use yggdrasil_telephony::recording::{RecordingMeta, RecordingOrigin, insert_recording};
    let (_mongo, service) = seeded().await;
    let state = &service.state;
    add_extension(state, "acme", "101").await;
    let slug = TenantSlug::parse("acme").unwrap();
    let tenant = TenantContext {
        db: state.mongo.tenant(&slug),
        slug,
    };
    conferences::create(
        state,
        &tenant,
        "800",
        serde_json::from_value::<RoomInput>(serde_json::json!({ "name": "riunione" })).unwrap(),
    )
    .await
    .unwrap();
    let now = BsonDateTime::now().timestamp_millis();
    for id in ["r1", "r2"] {
        let file = format!("acme/2026/06/15/rec-{id}.wav");
        let path = recordings_root(&state.asterisk_data_dir).join(&file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, b"RIFF0123WAVE").unwrap();
        assert!(
            insert_recording(
                &tenant.db,
                &RecordingMeta {
                    id: id.to_string(),
                    linkedid: format!("call-{id}"),
                    origin: RecordingOrigin::Queue {
                        id: "vendite".into(),
                        name: "Vendite".into(),
                    },
                    file,
                    started_at: BsonDateTime::from_millis(now - 120_000),
                    ended_at: BsonDateTime::from_millis(now - 60_000),
                    duration_s: 60,
                    size_bytes: 12,
                    caller: "+393331234567".into(),
                    called: "101".into(),
                    extensions: vec!["101".into()],
                    search_numbers: vec!["+393331234567".into()],
                    missing: false,
                },
            )
            .await
            .unwrap()
        );
    }

    let all = |level| {
        vec![
            (Module::CallRecordings, level),
            (Module::Extensions, level),
            (Module::Conferences, level),
        ]
    };
    let gestore_id = add_user(state, "acme", "gestore", all(Level::Scrittura)).await;
    add_user(state, "acme", "lettore", all(Level::Lettura)).await;
    add_user(
        state,
        "acme",
        "senza-registrazioni",
        vec![(Module::Extensions, Level::Scrittura)],
    )
    .await;
    add_user(state, "beta", "gestore", all(Level::Scrittura)).await;
    let connect = |tenant: &'static str, user: &'static str| {
        let socket = service.socket.clone();
        async move {
            let (mut client, _) = Client::connect(&socket).await;
            let reply = client.login(Some(tenant), user, "password123").await;
            (client, reply)
        }
    };
    let recordings_level = |reply: ServerMsg| match reply {
        ServerMsg::LoginOk {
            identity: Identity::Tenant { permissions, .. },
        } => permissions.call_recordings,
        other => panic!("atteso LoginOk, ricevuto {other:?}"),
    };
    let (mut gestore, reply) = connect("acme", "gestore").await;
    assert_eq!(recordings_level(reply), AccessLevel::Scrittura);
    let (mut lettore, reply) = connect("acme", "lettore").await;
    assert_eq!(recordings_level(reply), AccessLevel::Lettura);
    let (mut senza, reply) = connect("acme", "senza-registrazioni").await;
    assert_eq!(recordings_level(reply), AccessLevel::Nessuno);
    let (mut beta, _) = connect("beta", "gestore").await;

    // Chi legge vede l'elenco con il numero esterno censurato e le
    // impostazioni; chi non ha il modulo non vede nulla.
    let overview = lettore.call(Op::RecordingsList).await.unwrap();
    // La forma è quella che la TUI legge.
    let read: yggdrasil_wire::recordings::RecordingsOverview =
        serde_json::from_value(overview.clone()).unwrap();
    assert_eq!(read.recordings.len(), 2);
    assert_eq!(overview["recordings"].as_array().unwrap().len(), 2);
    assert_eq!(overview["retention_days"], 30);
    assert!(overview["announce_sound"].is_null());
    let text = overview.to_string();
    assert!(!text.contains("3331234567"), "{text}");
    assert!(!text.contains("rec-r1.wav"), "il percorso non esce: {text}");
    let one = lettore
        .call(Op::RecordingGet { id: "r1".into() })
        .await
        .unwrap();
    assert_eq!(one["origin"]["kind"], "queue");
    assert_eq!(senza.call(Op::RecordingsList).await, denied());
    assert_eq!(
        senza.call(Op::RecordingGet { id: "r1".into() }).await,
        denied()
    );

    // Ma non cancella: solo `Scrittura`.
    assert_eq!(
        lettore.call(Op::RecordingDelete { id: "r1".into() }).await,
        denied()
    );
    assert_eq!(
        senza.call(Op::RecordingDelete { id: "r1".into() }).await,
        denied()
    );

    // Le opzioni seguono il permesso dell'oggetto, non quello delle
    // registrazioni: chi può scrivere gli interni le cambia, chi li legge
    // soltanto no.
    let options = RecordOptions {
        mode: "all".into(),
        on_demand: true,
        ..RecordOptions::default()
    };
    assert_eq!(
        lettore
            .call(Op::RecordOptionsSet {
                target: RecordTarget::Extension,
                key: "101".into(),
                options: options.clone(),
            })
            .await,
        denied()
    );
    assert!(
        lettore
            .call(Op::RecordOptionsGet {
                target: RecordTarget::Extension,
                key: "101".into()
            })
            .await
            .is_ok()
    );
    senza
        .call(Op::RecordOptionsSet {
            target: RecordTarget::Extension,
            key: "101".into(),
            options: options.clone(),
        })
        .await
        .unwrap();
    let view = gestore
        .call(Op::RecordOptionsGet {
            target: RecordTarget::Extension,
            key: "101".into(),
        })
        .await
        .unwrap();
    assert_eq!(view["options"]["mode"], "all");
    assert_eq!(view["options"]["on_demand"], true);
    // L'audio dell'avviso non è scelto: la TUI lo segnala.
    assert_eq!(view["announce_missing"], true);

    // Un salvataggio con le opzioni salva l'oggetto e poi le opzioni; se il
    // salvataggio fallisce le opzioni restano quelle di prima.
    let save = |caller_id: &str| Op::ExtensionUpdate {
        input: ExtensionInput {
            encryption: String::new(),
            number: "101".into(),
            display_name: "Nuovo nome".into(),
            outbound_caller_id: caller_id.into(),
        },
    };
    let none = RecordOptions::default();
    assert!(
        gestore
            .call(Op::RecordedSave {
                save: Box::new(save("non valido!")),
                target: RecordTarget::Extension,
                key: "101".into(),
                options: none.clone(),
            })
            .await
            .is_err()
    );
    let view = gestore
        .call(Op::RecordOptionsGet {
            target: RecordTarget::Extension,
            key: "101".into(),
        })
        .await
        .unwrap();
    assert_eq!(view["options"]["mode"], "all");
    gestore
        .call(Op::RecordedSave {
            save: Box::new(save("")),
            target: RecordTarget::Extension,
            key: "101".into(),
            options: none,
        })
        .await
        .unwrap();
    let view = gestore
        .call(Op::RecordOptionsGet {
            target: RecordTarget::Extension,
            key: "101".into(),
        })
        .await
        .unwrap();
    assert_eq!(view["options"]["mode"], "none");
    // Un salvataggio annidato o della piattaforma non passa.
    for inner in [
        Op::AsteriskStop,
        Op::RecordedSave {
            save: Box::new(save("")),
            target: RecordTarget::Extension,
            key: "101".into(),
            options: RecordOptions::default(),
        },
    ] {
        assert_eq!(
            gestore
                .call(Op::RecordedSave {
                    save: Box::new(inner),
                    target: RecordTarget::Extension,
                    key: "101".into(),
                    options: RecordOptions::default(),
                })
                .await,
            denied()
        );
    }

    // Salvataggio riuscito e opzioni no (oggetto delle opzioni sparito):
    // il messaggio lo dice. Un audio non valido si rifiuta prima di salvare.
    let error = gestore
        .call(Op::RecordedSave {
            save: Box::new(save("")),
            target: RecordTarget::Extension,
            key: "999".into(),
            options: RecordOptions::default(),
        })
        .await
        .unwrap_err();
    assert!(
        error.message.starts_with("Salvato, ma le opzioni"),
        "{error:?}"
    );
    let error = gestore
        .call(Op::RecordedSave {
            save: Box::new(Op::ExtensionUpdate {
                input: ExtensionInput {
                    encryption: String::new(),
                    number: "101".into(),
                    display_name: "Mai salvato".into(),
                    outbound_caller_id: String::new(),
                },
            }),
            target: RecordTarget::Extension,
            key: "101".into(),
            options: RecordOptions {
                announce_sound: "x".repeat(65),
                ..RecordOptions::default()
            },
        })
        .await
        .unwrap_err();
    assert!(error.message.contains("non valido"), "{error:?}");
    let name = gestore
        .call(Op::ExtensionGet {
            number: "101".into(),
        })
        .await
        .unwrap();
    assert_eq!(name["display_name"], "Nuovo nome");

    // Sala: il tasto accende la registrazione e il resto resta.
    gestore
        .call(Op::RecordOptionsSet {
            target: RecordTarget::Room,
            key: "800".into(),
            options: RecordOptions {
                enabled: true,
                ..RecordOptions::default()
            },
        })
        .await
        .unwrap();
    let view = lettore
        .call(Op::RecordOptionsGet {
            target: RecordTarget::Room,
            key: "800".into(),
        })
        .await
        .unwrap();
    assert_eq!(view["options"]["enabled"], true);

    // Isolamento: il tenant `beta` non vede le registrazioni di `acme`.
    assert_eq!(
        beta.call(Op::RecordingsList).await.unwrap()["recordings"],
        serde_json::json!([])
    );
    assert!(
        beta.call(Op::RecordingGet { id: "r1".into() })
            .await
            .is_err()
    );
    assert!(
        beta.call(Op::RecordingDelete { id: "r1".into() })
            .await
            .is_err()
    );

    // Chi può, cancella: file e metadati spariscono, l'altra resta.
    let path = recordings_root(&state.asterisk_data_dir).join("acme/2026/06/15/rec-r1.wav");
    assert!(path.exists());
    gestore
        .call(Op::RecordingDelete { id: "r1".into() })
        .await
        .unwrap();
    assert!(!path.exists());
    let overview = gestore.call(Op::RecordingsList).await.unwrap();
    assert_eq!(overview["recordings"].as_array().unwrap().len(), 1);
    assert_eq!(overview["recordings"][0]["id"], "r2");
    // L'audit della TUI scrive l'id dell'utente, come REST e pannello.
    let entries = yggdrasil_server::services::audit::list(&tenant.db)
        .await
        .unwrap();
    let deleted: Vec<_> = entries
        .iter()
        .filter(|entry| entry.action == yggdrasil_server::services::audit::RECORDING_DELETE)
        .collect();
    assert_eq!(deleted.len(), 1);
    assert_eq!(deleted[0].user, gestore_id);
    assert_eq!(deleted[0].subject, "r1");
    service.shutdown().await;
}

// --- Sicurezza di piattaforma (Fase 2, pezzo 7, Task 9) ---------------------

fn security_ops() -> Vec<Op> {
    use yggdrasil_ui::server::{AccessView, DetectionSettings, NetworkInput, RuleSettings};
    let rule = RuleSettings {
        enabled: true,
        threshold: 5,
        window_min: 10,
    };
    vec![
        Op::PlatformSecurityNetworks,
        Op::PlatformSecurityNetworkAdd {
            entry: NetworkInput {
                network: "10.0.0.0/8".into(),
                zone: "fidata".into(),
                note: String::new(),
            },
        },
        Op::PlatformSecurityNetworkRemove {
            network: "10.0.0.0/8".into(),
        },
        Op::PlatformSecurityAccessSet {
            access: AccessView {
                sip: "tutti".into(),
                web_tenant: "tutti".into(),
                web_piattaforma: "tutti".into(),
                provisioning: "tutti".into(),
            },
        },
        Op::PlatformSecurityBans { history: true },
        Op::PlatformSecurityBanAdd {
            ip: "192.0.2.1".into(),
            duration_s: 3600,
            scope: "sip".into(),
        },
        Op::PlatformSecurityBanRemove { id: "x".into() },
        Op::PlatformSecurityEvents,
        Op::PlatformSecuritySettingsSet {
            input: DetectionSettings {
                sip_password: rule,
                sip_scan: rule,
                web_login: rule,
                prov_scan: rule,
                ban_base_s: 3600,
                ban_max_s: 86_400,
                recidive_s: 604_800,
            },
        },
        Op::PlatformSecurityCheck,
    ]
}

#[tokio::test]
async fn dispatch_security_ops_need_platform_session() {
    let (_mongo, service) = seeded().await;
    let (mut admin, _) = Client::connect(&service.socket).await;
    let login = admin.login(Some("acme"), "admin", "password123").await;
    assert!(matches!(login, ServerMsg::LoginOk { .. }), "{login:?}");
    // Un tenant, anche con tutti i permessi, non tocca la sicurezza.
    for op in security_ops() {
        assert!(op.is_platform());
        assert_eq!(admin.call(op.clone()).await, denied(), "{op:?}");
    }

    let (mut root, _) = Client::connect(&service.socket).await;
    let login = root.login(None, "root", "password123").await;
    assert!(matches!(login, ServerMsg::LoginOk { .. }), "{login:?}");
    let networks = root.call(Op::PlatformSecurityNetworks).await.unwrap();
    assert_eq!(networks["access"]["sip"], "tutti");
    assert!(networks["implicit"].as_array().is_some());
    let bans = root
        .call(Op::PlatformSecurityBans { history: true })
        .await
        .unwrap();
    assert_eq!(bans["active"], serde_json::json!([]));
    assert_eq!(bans["settings"]["ban_base_s"], 3600);
    assert_eq!(
        root.call(Op::PlatformSecurityEvents).await.unwrap(),
        serde_json::json!([])
    );
    // Una rete che non c'è: «non trovato», senza toccare nulla.
    let error = root
        .call(Op::PlatformSecurityNetworkRemove {
            network: "198.51.100.0/24".into(),
        })
        .await
        .unwrap_err();
    assert_eq!(error.message, ui::NOT_FOUND);
    service.shutdown().await;
}

/// Dalla TUI l'IP è `None`: restringere l'accesso del pannello di
/// piattaforma o bloccare a mano passa senza controllo anti-chiusura (la
/// REST lo rifiuterebbe con 409). L'audit parte senza IP.
#[tokio::test]
async fn tui_can_restrict_access_without_lockout_check() {
    use yggdrasil_ui::server::AccessView;
    let (_mongo, service) = seeded().await;
    let (mut root, _) = Client::connect(&service.socket).await;
    let login = root.login(None, "root", "password123").await;
    assert!(matches!(login, ServerMsg::LoginOk { .. }), "{login:?}");

    root.call(Op::PlatformSecurityAccessSet {
        access: AccessView {
            sip: "tutti".into(),
            web_tenant: "tutti".into(),
            web_piattaforma: "solo_fidate".into(),
            provisioning: "tutti".into(),
        },
    })
    .await
    .unwrap();
    let networks = root.call(Op::PlatformSecurityNetworks).await.unwrap();
    assert_eq!(networks["access"]["web_piattaforma"], "solo_fidate");

    // Un valore non valido: nessun servizio cambia (una sola scrittura).
    let refused = root
        .call(Op::PlatformSecurityAccessSet {
            access: AccessView {
                sip: "solo_fidate".into(),
                web_tenant: "tutti".into(),
                web_piattaforma: "sbagliato".into(),
                provisioning: "tutti".into(),
            },
        })
        .await
        .unwrap_err();
    assert_eq!(refused.field.as_deref(), Some("access"));
    let networks = root.call(Op::PlatformSecurityNetworks).await.unwrap();
    assert_eq!(networks["access"]["sip"], "tutti");

    // Un blocco manuale con ambito web: nessun 409.
    root.call(Op::PlatformSecurityBanAdd {
        ip: "192.0.2.1".into(),
        duration_s: 3600,
        scope: "web".into(),
    })
    .await
    .unwrap();
    let bans = root
        .call(Op::PlatformSecurityBans { history: false })
        .await
        .unwrap();
    let active = bans["active"].as_array().unwrap();
    assert_eq!(active.len(), 1);
    assert_eq!(active[0]["rule"], "manuale");
    let id = active[0]["id"].as_str().unwrap().to_string();
    root.call(Op::PlatformSecurityBanRemove { id })
        .await
        .unwrap();

    let audit = yggdrasil_server::services::platform_audit::list(&service.state.mongo.control())
        .await
        .unwrap();
    let access = audit
        .iter()
        .find(|entry| entry.action == "security.access.set")
        .expect("voce di audit dell'accesso");
    assert_eq!(access.ip, None);
    assert!(audit.iter().any(|entry| entry.action == "security.ban.add"));
    assert!(
        audit
            .iter()
            .any(|entry| entry.action == "security.ban.remove")
    );
    service.shutdown().await;
}

// --- Backup di piattaforma (Fase 2, pezzo 8, Task 8) ------------------------

/// Documento della configurazione di Asterisk (come dopo il setup): il
/// contesto dei backup ne legge le cartelle.
pub(crate) fn asterisk_document(data_dir: &Path, config_dir: &Path) -> mongodb::bson::Document {
    let key_b64 = base64::Engine::encode(&base64::engine::general_purpose::STANDARD, [0u8; 32]);
    mongodb::bson::doc! {
        "_id": "asterisk",
        "data_dir": data_dir.to_str().unwrap(),
        "config_dir": config_dir.to_str().unwrap(),
        "download_url": "https://example.invalid/asterisk.tar.gz",
        "public_keys": [key_b64],
        "version": "22.0.1",
        "ari_port": 8088i32,
        "ari_username": "yggdrasil",
        "ari_password": "changeme",
        "health_check_interval_secs": 5i64,
        "max_consecutive_health_check_failures": 3i32,
        "restart_backoff": {
            "initial_delay_secs": 1i64,
            "max_delay_secs": 30i64,
            "multiplier": 2.0,
        },
    }
}

/// Servizio con il contesto dei backup pronto, i tenant `acme` e `beta`
/// (con un utente di tutti i permessi in `acme`) e l'amministratore `root`.
async fn seeded_with_backup() -> (common::TestMongo, Service, PathBuf) {
    use yggdrasil_server::backup::ops::{BackupCtx, BackupShared};
    let mongo = common::start().await;
    let ctx = yggdrasil_db::MongoContext::connect(&mongo.uri)
        .await
        .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let config_dir = dir.path().join("asterisk-etc");
    let data_dir = dir.path().join("asterisk-data");
    let backups = dir.path().join("backups");
    std::fs::create_dir_all(&config_dir).unwrap();
    std::fs::create_dir_all(&data_dir).unwrap();
    ctx.control()
        .collection::<mongodb::bson::Document>("platform_config")
        .insert_one(asterisk_document(&data_dir, &config_dir))
        .await
        .unwrap();
    let (mut state, control) = state_with(ctx, config_dir);
    state.asterisk_data_dir = data_dir;
    state.backup = BackupShared::with_ctx(
        BackupCtx::from_platform(state.mongo.clone(), backups.clone())
            .await
            .unwrap(),
    );
    let service = start_with_state(dir, state, control, ServiceMode::Normal).await;
    let state = &service.state;
    add_tenant(state, "acme", TenantStatus::Active).await;
    add_tenant(state, "beta", TenantStatus::Active).await;
    add_user(state, "acme", "admin", all_write()).await;
    yggdrasil_auth::platform_admin::create_platform_admin(
        &state.mongo.control(),
        "Root",
        "root",
        None,
        "password123",
    )
    .await
    .unwrap();
    (mongo, service, backups)
}

fn backup_ops(name: &str) -> Vec<Op> {
    vec![
        Op::PlatformBackupStatus,
        Op::PlatformBackupSettingsSet {
            input: ui::BackupSettingsView::default(),
        },
        Op::PlatformBackupRun,
        Op::PlatformBackupDelete {
            name: name.to_string(),
        },
        Op::PlatformBackupRestore {
            name: name.to_string(),
            tenant: "acme".to_string(),
        },
    ]
}

/// Aspetta che il backup `name` sia scritto e il lucchetto libero.
pub(crate) async fn wait_for_backup(dir: &Path, name: &str) {
    use yggdrasil_server::backup::ops::BackupLock;
    for _ in 0..600 {
        if dir.join(name).is_file() && BackupLock::try_acquire(dir).is_ok() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("il backup {name} non è comparso");
}

/// Esegui, impostazioni, cancella e ripristina passano dal servizio dei
/// backup (`services::backup`, lo stesso della REST): audit di piattaforma
/// senza IP, errori con i testi condivisi di `yggdrasil_ui::backup`.
#[tokio::test]
async fn backup_ops_run_the_shared_service() {
    use yggdrasil_ui::backup as texts;
    let (_mongo, service, backups) = seeded_with_backup().await;
    let some_name = "yggdrasil-20200101-000000-manuale.yggbak";

    // Un tenant, anche con tutti i permessi, non tocca i backup.
    let (mut admin, _) = Client::connect(&service.socket).await;
    let login = admin.login(Some("acme"), "admin", "password123").await;
    assert!(matches!(login, ServerMsg::LoginOk { .. }), "{login:?}");
    for op in backup_ops(some_name) {
        assert!(op.is_platform());
        assert_eq!(admin.call(op.clone()).await, denied(), "{op:?}");
    }

    let (mut root, _) = Client::connect(&service.socket).await;
    let login = root.login(None, "root", "password123").await;
    assert!(matches!(login, ServerMsg::LoginOk { .. }), "{login:?}");
    let status = root.call(Op::PlatformBackupStatus).await.unwrap();
    let status: ui::BackupStatusView = serde_json::from_value(status).unwrap();
    assert_eq!(status.impostazioni, ui::BackupSettingsView::default());
    assert!(!status.chiave_salvata);
    assert!(status.file.is_empty());

    // Impostazioni: il campo sbagliato con il testo condiviso.
    let error = root
        .call(Op::PlatformBackupSettingsSet {
            input: ui::BackupSettingsView {
                conserva: 0,
                ..ui::BackupSettingsView::default()
            },
        })
        .await
        .unwrap_err();
    assert_eq!(error, ManageError::at("conserva", texts::INVALID_KEEP));
    root.call(Op::PlatformBackupSettingsSet {
        input: ui::BackupSettingsView {
            conserva: 14,
            ..ui::BackupSettingsView::default()
        },
    })
    .await
    .unwrap();

    // Esegui ora: il nome subito, il file poco dopo.
    let name = root.call(Op::PlatformBackupRun).await.unwrap();
    let name = name.as_str().unwrap().to_string();
    assert!(texts::is_backup_name(&name), "{name}");
    assert!(name.ends_with("-manuale.yggbak"), "{name}");
    wait_for_backup(&backups, &name).await;
    let status: ui::BackupStatusView =
        serde_json::from_value(root.call(Op::PlatformBackupStatus).await.unwrap()).unwrap();
    assert_eq!(status.impostazioni.conserva, 14);
    let row = status
        .file
        .iter()
        .find(|row| row.nome == name)
        .expect("backup nell'elenco");
    assert_eq!(row.tenants, ["acme", "beta"]);

    // Con il lucchetto preso: «già in corso».
    {
        let _lock = yggdrasil_server::backup::ops::BackupLock::try_acquire(&backups).unwrap();
        let error = root.call(Op::PlatformBackupRun).await.unwrap_err();
        assert_eq!(error, ManageError::general(texts::BUSY));
    }

    // Ripristino: tenant assente dal backup, poi quello giusto.
    let error = root
        .call(Op::PlatformBackupRestore {
            name: name.clone(),
            tenant: "zeta".into(),
        })
        .await
        .unwrap_err();
    assert_eq!(
        error,
        ManageError::at("tenant", texts::TENANT_NOT_IN_BACKUP)
    );
    let done = root
        .call(Op::PlatformBackupRestore {
            name: name.clone(),
            tenant: "acme".into(),
        })
        .await
        .unwrap();
    let done: ui::RestoreDoneView = serde_json::from_value(done).unwrap();
    assert_eq!(done.tenant, "acme");
    assert_eq!(done.nome, name);
    assert!(
        done.backup_di_sicurezza
            .ends_with("-prima_del_ripristino.yggbak"),
        "{done:?}"
    );

    // Cancella: nome non valido, file assente, file vero.
    let error = root
        .call(Op::PlatformBackupDelete {
            name: "../segreto".into(),
        })
        .await
        .unwrap_err();
    assert_eq!(error.message, texts::UNREADABLE_BACKUP);
    let error = root
        .call(Op::PlatformBackupDelete {
            name: some_name.into(),
        })
        .await
        .unwrap_err();
    assert_eq!(error.message, ui::NOT_FOUND);
    root.call(Op::PlatformBackupDelete { name: name.clone() })
        .await
        .unwrap();
    assert!(!backups.join(&name).exists());

    let audit = yggdrasil_server::services::platform_audit::list(&service.state.mongo.control())
        .await
        .unwrap();
    for action in [
        "backup.settings",
        "backup.run",
        "backup.restore.tenant",
        "backup.delete",
    ] {
        let entry = audit
            .iter()
            .find(|entry| entry.action == action)
            .unwrap_or_else(|| panic!("manca l'audit {action}"));
        assert_eq!(entry.ip, None, "{action}");
    }
    // Dalla TUI la chiave non esce mai né si scarica nulla.
    assert!(
        !audit
            .iter()
            .any(|entry| entry.action == "backup.key.view" || entry.action == "backup.download")
    );
    service.shutdown().await;
}

// --- Telefoni e provisioning (Fase 3, pezzo 1, Task 10) --------------------

pub(crate) fn phone_form(mac: &str, model: &str, extension: &str) -> ui::PhoneForm {
    ui::PhoneForm {
        mac: mac.into(),
        vendor: "yealink".into(),
        model: model.into(),
        extension: extension.into(),
        transport: String::new(),
        label: String::new(),
        ..ui::PhoneForm::default()
    }
}

fn tenant_phone_ops() -> Vec<(Op, Level)> {
    let form = || phone_form("80:5e:c0:aa:16:01", "T54W", "101");
    let settings = || ui::ProvisioningForm {
        sip_host: String::new(),
        resync_min: "60".into(),
        language: "it".into(),
        networks: String::new(),
        ..ui::ProvisioningForm::default()
    };
    let mac = || "80:5e:c0:aa:16:01".to_string();
    vec![
        (Op::PhonesList, Level::Elenco),
        (Op::PhoneGet { mac: mac() }, Level::Lettura),
        (Op::PhoneCreate { input: form() }, Level::Scrittura),
        (
            Op::PhoneUpdate {
                mac: mac(),
                input: form(),
            },
            Level::Scrittura,
        ),
        (Op::PhoneDelete { mac: mac() }, Level::Scrittura),
        (Op::ProvisioningGet, Level::Lettura),
        (Op::ProvisioningSet { input: settings() }, Level::Scrittura),
        (
            Op::ProvisioningRotate { immediate: false },
            Level::Scrittura,
        ),
        (Op::ProvisioningUnknownList, Level::Lettura),
        (
            Op::ProvisioningUnknownDelete { mac: mac() },
            Level::Scrittura,
        ),
    ]
}

/// `tftp_get` e `tftp_set` (Fase 3, pezzo 5): solo la sessione di
/// piattaforma, stessi servizio, codici e messaggi della REST, audit senza
/// IP, e la guida DHCP del tenant (`tftp_url`, `dhcp`) dalla operazione
/// esistente del provisioning.
#[tokio::test]
async fn tftp_ops_are_platform_only_and_use_the_shared_service() {
    use yggdrasil_server::services::platform_audit;
    use yggdrasil_ui::phones::{INVALID_TFTP_PORT, TFTP_PORT_IS_SIP};
    let (_mongo, service) = seeded().await;
    let state = &service.state;
    add_user(
        state,
        "acme",
        "gestore",
        vec![(Module::Phones, Level::Scrittura)],
    )
    .await;
    let connect = |tenant: Option<&'static str>, user: &'static str| {
        let socket = service.socket.clone();
        async move {
            let (mut client, _) = Client::connect(&socket).await;
            let reply = client.login(tenant, user, "password123").await;
            assert!(matches!(reply, ServerMsg::LoginOk { .. }), "{reply:?}");
            client
        }
    };
    let mut gestore = connect(Some("acme"), "gestore").await;
    let mut root = connect(None, "root").await;

    // Una sessione del tenant non li raggiunge.
    for op in [
        Op::TftpGet,
        Op::TftpSet {
            enabled: true,
            port: None,
        },
    ] {
        assert!(op.is_platform());
        assert_eq!(gestore.call(op.clone()).await, denied(), "{op:?}");
    }

    // Stato iniziale: spento, porta 6969; la forma è quella della vista.
    let off = root.call(Op::TftpGet).await.unwrap();
    assert_eq!(off["enabled"], false);
    assert_eq!(off["port"], 6969);
    assert_eq!(off["status"]["listening"], false);
    assert_eq!(off["status"]["transfers"], 0);
    assert_eq!(off["status"]["refused_untrusted"], 0);

    // Porte fuori regola: stessi testi del pannello, nulla salvato.
    for (port, message) in [
        (1023, INVALID_TFTP_PORT),
        (80, INVALID_TFTP_PORT),
        (5060, TFTP_PORT_IS_SIP),
        (5061, TFTP_PORT_IS_SIP),
    ] {
        assert_eq!(
            root.call(Op::TftpSet {
                enabled: true,
                port: Some(port)
            })
            .await,
            Err(ManageError::at("port", message)),
            "{port}"
        );
    }
    assert_eq!(root.call(Op::TftpGet).await.unwrap()["enabled"], false);
    assert!(
        platform_audit::list(&state.mongo.control())
            .await
            .unwrap()
            .is_empty()
    );

    // Accensione con la porta nuova, poi spegnimento che tiene la porta.
    let on = root
        .call(Op::TftpSet {
            enabled: true,
            port: Some(7070),
        })
        .await
        .unwrap();
    assert_eq!(on["enabled"], true);
    assert_eq!(on["port"], 7070);
    let off = root
        .call(Op::TftpSet {
            enabled: false,
            port: None,
        })
        .await
        .unwrap();
    assert_eq!(off["enabled"], false);
    assert_eq!(off["port"], 7070);
    let log = platform_audit::list(&state.mongo.control()).await.unwrap();
    assert_eq!(log.len(), 2);
    assert!(
        log.iter()
            .all(|entry| entry.action == platform_audit::TFTP_SETTINGS_SET && entry.ip.is_none()),
        "dalla TUI non c'è IP"
    );
    let subjects: Vec<&str> = log.iter().map(|entry| entry.subject.as_str()).collect();
    assert!(subjects.contains(&"acceso, porta 7070"), "{subjects:?}");
    assert!(subjects.contains(&"spento"), "{subjects:?}");

    // Il tenant legge `tftp_url` e `dhcp` dall'operazione di sempre: senza
    // provisioning acceso né host SIP non c'è guida.
    let own = gestore.call(Op::ProvisioningGet).await.unwrap();
    assert!(own["tftp_url"].is_null(), "{own}");
    assert_eq!(own["dhcp"], serde_json::json!([]));
}

/// Con il provisioning e il TFTP accesi, chi ha solo `Phones: Lettura`
/// riceve `url` e `tftp_url` (e la guida DHCP) con il token mascherato:
/// il token non esce dal canale (Task 11, W2: la TUI decodifica lo stesso
/// `ProvisioningView` della REST).
#[tokio::test]
async fn settings_without_write_has_no_token() {
    let (_mongo, service) = seeded().await;
    let state = &service.state;
    add_user(
        state,
        "acme",
        "gestore",
        vec![(Module::Phones, Level::Scrittura)],
    )
    .await;
    add_user(
        state,
        "acme",
        "lettore",
        vec![(Module::Phones, Level::Lettura)],
    )
    .await;
    let connect = |tenant: Option<&'static str>, user: &'static str| {
        let socket = service.socket.clone();
        async move {
            let (mut client, _) = Client::connect(&socket).await;
            let reply = client.login(tenant, user, "password123").await;
            assert!(matches!(reply, ServerMsg::LoginOk { .. }), "{reply:?}");
            client
        }
    };
    let mut root = connect(None, "root").await;
    let mut gestore = connect(Some("acme"), "gestore").await;
    let mut lettore = connect(Some("acme"), "lettore").await;
    root.call(Op::PlatformProvisioningSet {
        input: ui::PlatformProvisioningForm {
            public_url: "https://pbx.example.org".into(),
            sip_host: "sip.example.org".into(),
            allow_plain_http: "false".into(),
        },
    })
    .await
    .unwrap();
    root.call(Op::TftpSet {
        enabled: true,
        port: Some(7070),
    })
    .await
    .unwrap();

    // Chi scrive vede il token, nell'URL HTTPS e in quello TFTP.
    let own = gestore.call(Op::ProvisioningGet).await.unwrap();
    let url = own["url"].as_str().unwrap();
    let token = url
        .split("/_prov/")
        .nth(1)
        .unwrap()
        .trim_end_matches('/')
        .to_string();
    assert!(!token.is_empty() && token != "********", "{url}");
    assert_eq!(
        own["tftp_url"],
        format!("tftp://sip.example.org:7070/{token}/"),
        "{own}"
    );

    // Chi legge soltanto no: né nell'URL, né nel TFTP, né nella guida DHCP.
    let masked = lettore.call(Op::ProvisioningGet).await.unwrap();
    assert_eq!(masked["url_masked"], true, "{masked}");
    assert_eq!(
        masked["url"], "https://pbx.example.org/_prov/********/",
        "{masked}"
    );
    assert_eq!(
        masked["tftp_url"], "tftp://sip.example.org:7070/********/",
        "{masked}"
    );
    assert!(
        masked["dhcp"]
            .as_array()
            .is_some_and(|dhcp| !dhcp.is_empty()),
        "{masked}"
    );
    assert!(!masked.to_string().contains(&token), "{masked}");
    service.shutdown().await;
}

/// Ogni operazione passa dal servizio dei telefoni con il permesso della
/// rotta REST, gli stessi testi d'errore della web e senza mai mostrare la
/// password SIP né il token a chi non ha `Phones: Scrittura`.
#[tokio::test]
async fn phones_ops_run_the_shared_service_with_its_permissions_and_messages() {
    use yggdrasil_server::services::{audit, platform_audit};
    use yggdrasil_ui::phones::{
        EXTENSION_FULL, INVALID_MAC, INVALID_PUBLIC_URL, MAC_TAKEN, MISSING_EXTENSION,
    };
    let (_mongo, service) = seeded().await;
    let state = &service.state;
    add_extension(state, "acme", "101").await;
    add_extension(state, "beta", "101").await;
    let writer_id = add_user(
        state,
        "acme",
        "gestore",
        vec![(Module::Phones, Level::Scrittura)],
    )
    .await;
    add_user(
        state,
        "acme",
        "lettore",
        vec![(Module::Phones, Level::Lettura)],
    )
    .await;
    add_user(
        state,
        "acme",
        "elenco",
        vec![(Module::Phones, Level::Elenco)],
    )
    .await;
    add_user(
        state,
        "acme",
        "senza",
        vec![(Module::Extensions, Level::Scrittura)],
    )
    .await;
    add_user(
        state,
        "beta",
        "gestore",
        vec![(Module::Phones, Level::Scrittura)],
    )
    .await;
    let connect = |tenant: Option<&'static str>, user: &'static str| {
        let socket = service.socket.clone();
        async move {
            let (mut client, _) = Client::connect(&socket).await;
            let reply = client.login(tenant, user, "password123").await;
            assert!(matches!(reply, ServerMsg::LoginOk { .. }), "{reply:?}");
            client
        }
    };
    let mut gestore = connect(Some("acme"), "gestore").await;
    let mut lettore = connect(Some("acme"), "lettore").await;
    let mut elenco = connect(Some("acme"), "elenco").await;
    let mut senza = connect(Some("acme"), "senza").await;
    let mut beta = connect(Some("beta"), "gestore").await;
    let mut root = connect(None, "root").await;

    // Permessi: ogni livello vede solo le sue operazioni, la piattaforma
    // nessuna del tenant e il tenant nessuna di piattaforma.
    for (op, level) in tenant_phone_ops() {
        assert!(!op.is_platform());
        assert_eq!(root.call(op.clone()).await, denied(), "{op:?}");
        assert_eq!(senza.call(op.clone()).await, denied(), "{op:?}");
        if level > Level::Elenco {
            assert_eq!(elenco.call(op.clone()).await, denied(), "{op:?}");
        }
        if level > Level::Lettura {
            assert_eq!(lettore.call(op.clone()).await, denied(), "{op:?}");
        }
    }
    for op in [
        Op::PlatformProvisioningGet,
        Op::PlatformProvisioningSet {
            input: Default::default(),
        },
    ] {
        assert!(op.is_platform());
        assert_eq!(gestore.call(op.clone()).await, denied(), "{op:?}");
    }

    // La piattaforma configura il provisioning con i testi della web.
    let bad = root
        .call(Op::PlatformProvisioningSet {
            input: ui::PlatformProvisioningForm {
                public_url: "ftp://pbx".into(),
                ..Default::default()
            },
        })
        .await
        .unwrap_err();
    assert_eq!(bad, ManageError::at("public_url", INVALID_PUBLIC_URL));
    root.call(Op::PlatformProvisioningSet {
        input: ui::PlatformProvisioningForm {
            public_url: "https://pbx.example.org".into(),
            sip_host: "sip.example.org".into(),
            allow_plain_http: "false".into(),
        },
    })
    .await
    .unwrap();
    let platform = root.call(Op::PlatformProvisioningGet).await.unwrap();
    assert_eq!(platform["public_url"], "https://pbx.example.org");
    assert_eq!(platform["allow_plain_http"], false);
    let platform_log = platform_audit::list(&state.mongo.control()).await.unwrap();
    assert_eq!(platform_log.len(), 1);
    assert_eq!(platform_log[0].ip, None, "dalla TUI non c'è IP");

    // Creazione con gli stessi controlli e testi della web.
    let created = gestore
        .call(Op::PhoneCreate {
            input: phone_form("805EC0AA1601", "T54W", "101"),
        })
        .await
        .unwrap();
    assert_eq!(created["phone"]["mac"], "80:5e:c0:aa:16:01");
    assert_eq!(created["phone"]["extension"], "101");
    let error = |field: &str, message: &str| Err(ManageError::at(field, message));
    assert_eq!(
        gestore
            .call(Op::PhoneCreate {
                input: phone_form("non-un-mac", "T54W", ""),
            })
            .await,
        error("mac", INVALID_MAC)
    );
    assert_eq!(
        gestore
            .call(Op::PhoneCreate {
                input: phone_form("80:5e:c0:aa:16:01", "T54W", ""),
            })
            .await,
        error("mac", MAC_TAKEN)
    );
    assert_eq!(
        gestore
            .call(Op::PhoneCreate {
                input: phone_form("80:5e:c0:aa:16:02", "T54W", "999"),
            })
            .await,
        error("extension", MISSING_EXTENSION)
    );
    assert_eq!(
        gestore
            .call(Op::PhoneCreate {
                input: phone_form("80:5e:c0:aa:16:02", "T54W", "101"),
            })
            .await,
        error("extension", EXTENSION_FULL)
    );

    // `--raw`: la risposta di `PhonesList` ha MAC, modello, interno e data
    // dell'ultimo scaricamento.
    for client in [&mut gestore, &mut lettore, &mut elenco] {
        let list = client.call(Op::PhonesList).await.unwrap();
        let [row] = list.as_array().unwrap().as_slice() else {
            panic!("attesa una riga: {list}");
        };
        assert_eq!(row["mac"], "80:5e:c0:aa:16:01");
        assert_eq!(row["model"], "T54W");
        assert_eq!(row["extension"], "101");
        assert!(row["last_fetch_at"].is_null());
    }
    // Un altro tenant non vede né legge il telefono.
    assert_eq!(
        beta.call(Op::PhonesList).await.unwrap(),
        serde_json::json!([])
    );
    assert_eq!(
        beta.call(Op::PhoneGet {
            mac: "80:5e:c0:aa:16:01".into()
        })
        .await,
        Err(ManageError::general(ui::NOT_FOUND))
    );

    // Il token e la password non escono senza `Scrittura`.
    let own = gestore.call(Op::ProvisioningGet).await.unwrap();
    assert_eq!(own["url_masked"], false);
    let url = own["url"].as_str().unwrap().to_string();
    let token = url
        .split("/_prov/")
        .nth(1)
        .unwrap()
        .trim_end_matches('/')
        .to_string();
    assert!(!token.is_empty() && token != "********", "{url}");
    let slug = TenantSlug::parse("acme").unwrap();
    let password =
        yggdrasil_telephony::extension::find_extension(&state.mongo.tenant(&slug), "101")
            .await
            .unwrap()
            .unwrap()
            .sip_password;
    let masked = lettore.call(Op::ProvisioningGet).await.unwrap();
    assert_eq!(masked["url_masked"], true);
    assert!(masked["url"].as_str().unwrap().contains("********"));
    let detail = lettore
        .call(Op::PhoneGet {
            mac: "80:5e:c0:aa:16:01".into(),
        })
        .await
        .unwrap();
    let preview = detail["preview"].as_str().unwrap();
    assert!(
        preview.contains("********") && preview.contains("<token>"),
        "{preview}"
    );
    assert_eq!(detail["warnings"], serde_json::json!(["mai_scaricato"]));
    let unknown = lettore.call(Op::ProvisioningUnknownList).await.unwrap();
    for (name, value) in [
        ("lettore ProvisioningGet", &masked),
        ("lettore PhoneGet", &detail),
        ("lettore unknown", &unknown),
        (
            "elenco PhonesList",
            &elenco.call(Op::PhonesList).await.unwrap(),
        ),
        (
            "gestore PhoneGet",
            &gestore
                .call(Op::PhoneGet {
                    mac: "80:5e:c0:aa:16:01".into(),
                })
                .await
                .unwrap(),
        ),
        ("gestore created", &created),
    ] {
        let text = value.to_string();
        assert!(!text.contains(&token), "{name}: il token è uscito");
        assert!(!text.contains(&password), "{name}: la password è uscita");
    }

    // Modifica, rotazione, sconosciuti e cancellazione, con l'audit di chi li fa.
    let mut form = phone_form("", "T46U", "101");
    form.label = "Reception".into();
    let updated = gestore
        .call(Op::PhoneUpdate {
            mac: "805ec0aa1601".into(),
            input: form,
        })
        .await
        .unwrap();
    assert_eq!(updated["phone"]["model"], "T46U");
    assert_eq!(updated["phone"]["label"], "Reception");
    let rotated = gestore
        .call(Op::ProvisioningRotate { immediate: false })
        .await
        .unwrap();
    assert_ne!(rotated["url"], own["url"]);
    assert!(rotated["previous_until"].is_string());
    let saved = gestore
        .call(Op::ProvisioningSet {
            input: ui::ProvisioningForm {
                sip_host: String::new(),
                resync_min: "5".into(),
                language: "it".into(),
                networks: String::new(),
                ..ui::ProvisioningForm::default()
            },
        })
        .await;
    assert_eq!(
        saved,
        Err(ManageError::at(
            "resync_min",
            yggdrasil_ui::phones::INVALID_RESYNC
        ))
    );
    let saved = gestore
        .call(Op::ProvisioningSet {
            input: ui::ProvisioningForm {
                sip_host: "sip.acme.example".into(),
                resync_min: "30".into(),
                language: "en".into(),
                networks: "192.168.1.0/24, 10.0.0.0/8".into(),
                ..ui::ProvisioningForm::default()
            },
        })
        .await
        .unwrap();
    assert_eq!(saved["resync_min"], 30);
    assert_eq!(saved["language"], "en");
    assert_eq!(
        saved["networks"],
        serde_json::json!(["192.168.1.0/24", "10.0.0.0/8"])
    );
    assert_eq!(
        gestore
            .call(Op::ProvisioningUnknownDelete {
                mac: "80:5e:c0:aa:16:99".into()
            })
            .await,
        Err(ManageError::general(ui::NOT_FOUND))
    );
    gestore
        .call(Op::PhoneDelete {
            mac: "80:5e:c0:aa:16:01".into(),
        })
        .await
        .unwrap();
    assert_eq!(
        gestore
            .call(Op::PhoneGet {
                mac: "80:5e:c0:aa:16:01".into()
            })
            .await,
        Err(ManageError::general(ui::NOT_FOUND))
    );
    let entries = audit::list(&state.mongo.tenant(&slug)).await.unwrap();
    let actions: Vec<&str> = entries.iter().map(|e| e.action.as_str()).collect();
    assert_eq!(
        actions,
        [
            audit::PHONE_CREATE,
            audit::PHONE_UPDATE,
            audit::PROVISIONING_TOKEN_ROTATE,
            audit::PROVISIONING_SETTINGS,
            audit::PHONE_DELETE,
        ]
    );
    assert!(entries.iter().all(|entry| entry.user == writer_id));
    service.shutdown().await;
}

// --- Tasti e modelli dei tasti (Fase 3, pezzo 2, Task 14) -------------------

pub(crate) fn key_row(index: u16, kind: &str, value: &str, label: &str) -> ui::KeyRow {
    ui::KeyRow {
        module: 0,
        index,
        kind: kind.into(),
        value: value.into(),
        label: label.into(),
    }
}

fn tenant_key_ops() -> Vec<(Op, Level)> {
    let mac = || "80:5e:c0:aa:16:01".to_string();
    let t54w = |op: fn(String, String) -> Op| op("yealink".into(), "T54W".into());
    vec![
        (Op::PhoneModels, Level::Elenco),
        (Op::PhoneKeysGet { mac: mac() }, Level::Lettura),
        (
            Op::PhoneKeysSet {
                mac: mac(),
                input: ui::KeysForm {
                    mode: "inherit".into(),
                    keys: Vec::new(),
                },
            },
            Level::Scrittura,
        ),
        (Op::PhoneTemplatesList, Level::Lettura),
        (
            t54w(|vendor, model| Op::PhoneTemplateGet { vendor, model }),
            Level::Lettura,
        ),
        (
            t54w(|vendor, model| Op::PhoneTemplateSet {
                vendor,
                model,
                keys: Vec::new(),
            }),
            Level::Scrittura,
        ),
        (
            t54w(|vendor, model| Op::PhoneTemplateDelete { vendor, model }),
            Level::Scrittura,
        ),
    ]
}

/// Ogni operazione nuova dei tasti passa dal servizio dei telefoni con il
/// permesso della rotta REST e i testi condivisi; `phone_keys_get` dà lo
/// stesso JSON della REST (quello che usa la prova end-to-end). Telefono,
/// provisioning e linee in più portano i campi nuovi, e un client che non
/// li manda non azzera niente.
#[tokio::test]
async fn phone_keys_ops_run_the_shared_service_with_its_permissions_and_messages() {
    use serde_json::json;
    use yggdrasil_server::services::audit;
    use yggdrasil_ui::phones::{
        INVALID_KEY_LABEL, INVALID_KEYS_MODE, INVALID_SPEED_DIAL, INVALID_TEMPLATE_MODEL,
        KEY_EXTENSION_MISSING, KEY_KIND_INVALID, KEY_LINE_MISSING, KEY_POSITION_MISSING,
        KEY_SERVICE_INVALID, KEY_VALUE_MISSING, TEMPLATE_MISSING, position_label,
    };
    let (_mongo, service) = seeded().await;
    let state = &service.state;
    for number in ["101", "102", "103", "104"] {
        add_extension(state, "acme", number).await;
    }
    let writer_id = add_user(
        state,
        "acme",
        "gestore",
        vec![(Module::Phones, Level::Scrittura)],
    )
    .await;
    add_user(
        state,
        "acme",
        "lettore",
        vec![(Module::Phones, Level::Lettura)],
    )
    .await;
    add_user(
        state,
        "acme",
        "elenco",
        vec![(Module::Phones, Level::Elenco)],
    )
    .await;
    add_user(
        state,
        "acme",
        "senza",
        vec![(Module::Extensions, Level::Scrittura)],
    )
    .await;
    let connect = |tenant: Option<&'static str>, user: &'static str| {
        let socket = service.socket.clone();
        async move {
            let (mut client, _) = Client::connect(&socket).await;
            let reply = client.login(tenant, user, "password123").await;
            assert!(matches!(reply, ServerMsg::LoginOk { .. }), "{reply:?}");
            client
        }
    };
    let mut gestore = connect(Some("acme"), "gestore").await;
    let mut lettore = connect(Some("acme"), "lettore").await;
    let mut elenco = connect(Some("acme"), "elenco").await;
    let mut senza = connect(Some("acme"), "senza").await;
    let mut root = connect(None, "root").await;

    for (op, level) in tenant_key_ops() {
        assert!(!op.is_platform());
        assert_eq!(root.call(op.clone()).await, denied(), "{op:?}");
        assert_eq!(senza.call(op.clone()).await, denied(), "{op:?}");
        if level > Level::Elenco {
            assert_eq!(elenco.call(op.clone()).await, denied(), "{op:?}");
        }
        if level > Level::Lettura {
            assert_eq!(lettore.call(op.clone()).await, denied(), "{op:?}");
        }
    }

    // Il catalogo viene dal servizio, come per la REST.
    let models = elenco.call(Op::PhoneModels).await.unwrap();
    let models = models.as_array().unwrap();
    let t54w = models.iter().find(|m| m["model"] == "T54W").unwrap();
    assert_eq!(t54w["vendor"], "yealink");
    assert_eq!(t54w["kind"], "desk");
    assert_eq!(t54w["keys"], 27);
    let w70b = models.iter().find(|m| m["model"] == "W70B").unwrap();
    assert_eq!(w70b["kind"], "dect_base");
    assert_eq!(w70b["lines"], 10);

    gestore
        .call(Op::PhoneCreate {
            input: phone_form("80:5e:c0:aa:16:01", "T54W", "101"),
        })
        .await
        .unwrap();

    // Modello dei tasti: errori con i testi condivisi, mai quelli del dominio.
    let template_set = |keys: Vec<ui::KeyRow>| Op::PhoneTemplateSet {
        vendor: "yealink".into(),
        model: "T54W".into(),
        keys,
    };
    let error = |field: &str, message: &str| Err(ManageError::at(field, message));
    // Gli errori per posizione del pannello web: «Tasto N: messaggio».
    let at = |index: u16, message: &str| {
        error("keys", &format!("{}: {message}", position_label(0, index)))
    };
    for (row, expected) in [
        (key_row(99, "blf", "102", ""), at(99, KEY_POSITION_MISSING)),
        (key_row(1, "blf", "999", ""), at(1, KEY_EXTENSION_MISSING)),
        (key_row(1, "boh", "1", ""), at(1, KEY_KIND_INVALID)),
        (key_row(1, "blf", " ", ""), at(1, KEY_VALUE_MISSING)),
        (key_row(1, "service", "boh", ""), at(1, KEY_SERVICE_INVALID)),
        (
            key_row(1, "speed_dial", "12a", ""),
            at(1, INVALID_SPEED_DIAL),
        ),
        (
            key_row(1, "blf", "102", &"x".repeat(21)),
            at(1, INVALID_KEY_LABEL),
        ),
    ] {
        assert_eq!(gestore.call(template_set(vec![row])).await, expected);
    }
    // Più righe sbagliate: tutte, come nel pannello web (non solo la prima).
    assert_eq!(
        gestore
            .call(template_set(vec![
                key_row(1, "boh", "1", ""),
                key_row(2, "blf", "102", ""),
                key_row(3, "blf", " ", ""),
            ]))
            .await,
        error(
            "keys",
            &format!(
                "{}: {KEY_KIND_INVALID}; {}: {KEY_VALUE_MISSING}",
                position_label(0, 1),
                position_label(0, 3)
            )
        )
    );
    assert_eq!(
        gestore
            .call(Op::PhoneTemplateSet {
                vendor: "yealink".into(),
                model: "W70B".into(),
                keys: Vec::new(),
            })
            .await,
        error("model", INVALID_TEMPLATE_MODEL)
    );
    let saved = gestore
        .call(template_set(vec![
            key_row(1, "blf", "102", ""),
            key_row(2, "service", "voicemail", "VM"),
        ]))
        .await
        .unwrap();
    assert_eq!(saved["keys"].as_array().unwrap().len(), 2);
    assert_eq!(
        lettore.call(Op::PhoneTemplatesList).await.unwrap(),
        json!([{"vendor": "yealink", "model": "T54W", "keys": 2, "phones": 1}])
    );
    let template = lettore
        .call(Op::PhoneTemplateGet {
            vendor: "yealink".into(),
            model: "T54W".into(),
        })
        .await
        .unwrap();
    assert_eq!(
        template["keys"][1],
        json!({"module": 0, "index": 2, "kind": {"type": "service", "code": "voicemail"}, "label": "VM"})
    );
    assert_eq!(
        lettore
            .call(Op::PhoneTemplateGet {
                vendor: "yealink".into(),
                model: "T46U".into(),
            })
            .await,
        Ok(serde_json::Value::Null)
    );

    // `phone_keys_get`: lo stesso JSON della REST.
    let keys = lettore
        .call(Op::PhoneKeysGet {
            mac: "80:5e:c0:aa:16:01".into(),
        })
        .await
        .unwrap();
    assert_eq!(keys["mode"], "inherit");
    assert_eq!(
        keys["keys"][0],
        json!({"module": 0, "index": 1, "kind": {"type": "blf", "extension": "102"}, "label": null})
    );
    assert_eq!(
        keys["effective"][0]["action"],
        json!({"type": "blf", "number": "102"})
    );
    assert_eq!(
        keys["effective"][1]["action"],
        json!({"type": "speed_dial", "number": "*97"})
    );
    assert_eq!(keys["effective"][1]["label"], "VM");
    assert_eq!(keys["warnings"], json!([]));

    // Tasti propri, errori e ritorno al modello.
    let keys_set = |mode: &str, keys: Vec<ui::KeyRow>| Op::PhoneKeysSet {
        mac: "80:5e:c0:aa:16:01".into(),
        input: ui::KeysForm {
            mode: mode.into(),
            keys,
        },
    };
    assert_eq!(
        gestore.call(keys_set("boh", Vec::new())).await,
        error("mode", INVALID_KEYS_MODE)
    );
    assert_eq!(
        gestore
            .call(keys_set("custom", vec![key_row(1, "line", "17", "")]))
            .await,
        at(1, KEY_LINE_MISSING)
    );
    let custom = gestore
        .call(keys_set(
            "custom",
            vec![key_row(3, "speed_dial", "0612345", "Ufficio")],
        ))
        .await
        .unwrap();
    assert_eq!(custom["mode"], "custom");
    assert_eq!(custom["effective"][0]["index"], 3);
    let inherit = gestore.call(keys_set("inherit", Vec::new())).await.unwrap();
    assert_eq!(inherit["mode"], "inherit");
    assert_eq!(inherit["keys"].as_array().unwrap().len(), 2);
    assert_eq!(
        gestore
            .call(Op::PhoneKeysGet {
                mac: "80:5e:c0:aa:16:99".into()
            })
            .await,
        Err(ManageError::general(ui::NOT_FOUND))
    );

    // «Personalizza partendo dal modello» (`p` della TUI, modo `copy`): un
    // tasto del modello su un modulo che il telefono non ha non si copia e
    // torna in `skipped` con il testo del pannello web.
    let mut with_module = key_row(3, "blf", "102", "");
    with_module.module = 1;
    gestore
        .call(Op::PhoneTemplateSet {
            vendor: "yealink".into(),
            model: "T54W".into(),
            keys: vec![key_row(1, "blf", "102", ""), with_module],
        })
        .await
        .unwrap();
    let copied = gestore.call(keys_set("copy", Vec::new())).await.unwrap();
    assert_eq!(copied["mode"], "custom");
    assert_eq!(
        copied["keys"],
        json!([{"module": 0, "index": 1, "kind": {"type": "blf", "extension": "102"}, "label": null}])
    );
    assert_eq!(
        copied["skipped"],
        json!([{"module": 1, "index": 3, "message": KEY_POSITION_MISSING}])
    );
    gestore.call(keys_set("inherit", Vec::new())).await.unwrap();

    // Cancellazione del modello: la seconda volta non c'è più.
    let delete = || Op::PhoneTemplateDelete {
        vendor: "yealink".into(),
        model: "T54W".into(),
    };
    gestore.call(delete()).await.unwrap();
    assert_eq!(
        gestore.call(delete()).await,
        Err(ManageError::general(TEMPLATE_MISSING))
    );

    // Base DECT con «Portatile 2» e impostazioni proprie; un client che non
    // manda i campi nuovi non li azzera.
    let mut w70b = phone_form("80:5e:c0:aa:16:02", "W70B", "103");
    w70b.extra_lines = Some(vec![ui::ExtraLine {
        line: 2,
        extension: "104".into(),
    }]);
    w70b.overrides = Some(Box::new(ui::OverridesForm {
        language: "en".into(),
        timezone: String::new(),
        time_format: "h12".into(),
        ringtone: String::new(),
    }));
    gestore.call(Op::PhoneCreate { input: w70b }).await.unwrap();
    let mut old_client = phone_form("", "W70B", "103");
    old_client.label = "Magazzino".into();
    gestore
        .call(Op::PhoneUpdate {
            mac: "80:5e:c0:aa:16:02".into(),
            input: old_client,
        })
        .await
        .unwrap();
    let detail = lettore
        .call(Op::PhoneGet {
            mac: "80:5e:c0:aa:16:02".into(),
        })
        .await
        .unwrap();
    assert_eq!(
        detail["extra_lines"],
        json!([{"line": 2, "extension": "104"}])
    );
    assert_eq!(detail["overrides"]["language"], "en");
    assert_eq!(detail["overrides"]["time_format"], "h12");
    assert_eq!(detail["effective"]["time_format"], "h12");

    // Impostazioni del tenant con fuso, formato dell'ora e suoneria.
    let settings = |timezone: Option<&str>, time_format: Option<&str>, ringtone: Option<&str>| {
        Op::ProvisioningSet {
            input: ui::ProvisioningForm {
                sip_host: String::new(),
                resync_min: "60".into(),
                language: "it".into(),
                networks: String::new(),
                timezone: timezone.map(str::to_string),
                time_format: time_format.map(str::to_string),
                ringtone: ringtone.map(str::to_string),
            },
        }
    };
    let saved = gestore
        .call(settings(Some("Europe/Rome"), Some("h24"), Some("ring2")))
        .await
        .unwrap();
    assert_eq!(saved["timezone"], "Europe/Rome");
    assert_eq!(saved["time_format"], "h24");
    assert_eq!(saved["ringtone"], "ring2");
    assert_eq!(
        gestore.call(settings(None, Some("h36"), None)).await,
        error("time_format", yggdrasil_ui::phones::INVALID_TIME_FORMAT)
    );
    let kept = gestore.call(settings(None, None, None)).await.unwrap();
    assert_eq!(kept["timezone"], "Europe/Rome");
    assert_eq!(kept["time_format"], "h24");
    assert_eq!(kept["ringtone"], "ring2");

    let slug = TenantSlug::parse("acme").unwrap();
    let entries = audit::list(&state.mongo.tenant(&slug)).await.unwrap();
    let actions: Vec<&str> = entries.iter().map(|e| e.action.as_str()).collect();
    assert_eq!(
        actions,
        [
            audit::PHONE_CREATE,
            audit::PHONE_TEMPLATE_SET,
            audit::PHONE_KEYS,
            audit::PHONE_KEYS,
            // Modello con il tasto sul modulo, copia e ritorno al modello.
            audit::PHONE_TEMPLATE_SET,
            audit::PHONE_KEYS,
            audit::PHONE_KEYS,
            audit::PHONE_TEMPLATE_DELETE,
            audit::PHONE_CREATE,
            audit::PHONE_UPDATE,
            audit::PROVISIONING_SETTINGS,
            audit::PROVISIONING_SETTINGS,
        ]
    );
    assert!(entries.iter().all(|entry| entry.user == writer_id));
    service.shutdown().await;
}

// --- File personalizzati e firmware (Fase 3, pezzo 3, Task 9) ----------------

/// Come [`seeded`], con il binario vero per il processo figlio del
/// rendering (anteprime dei file personalizzati).
async fn seeded_with_render() -> (common::TestMongo, Service) {
    let mongo = common::start().await;
    let ctx = yggdrasil_db::MongoContext::connect(&mongo.uri)
        .await
        .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let config_dir = dir.path().join("asterisk-etc");
    std::fs::create_dir_all(&config_dir).unwrap();
    let (mut state, control) = state_with(ctx, config_dir);
    state.provisioning.render_binary = Some(PathBuf::from(env!("CARGO_BIN_EXE_yggdrasil")));
    state.provisioning.firmware_dir = dir.path().join("firmware");
    let service = start_with_state(dir, state, control, ServiceMode::Normal).await;
    let state = &service.state;
    add_tenant(state, "acme", TenantStatus::Active).await;
    add_tenant(state, "beta", TenantStatus::Active).await;
    yggdrasil_auth::platform_admin::create_platform_admin(
        &state.mongo.control(),
        "Root",
        "root",
        None,
        "password123",
    )
    .await
    .unwrap();
    (mongo, service)
}

fn firmware_entry(fill: char, vendor: &str, models: &[&str], version: &str) -> serde_json::Value {
    let sha = fill.to_string().repeat(64);
    serde_json::json!({
        "sha256": sha,
        "short_id": &sha[..16],
        "vendor": vendor,
        "models": models,
        "version": version,
        "file_name": format!("{vendor}-{version}.bin"),
        "size": 1024,
        "uploaded_by": "root",
    })
}

pub(crate) async fn add_firmware(
    state: &AppState,
    fill: char,
    vendor: &str,
    models: &[&str],
    version: &str,
) {
    use yggdrasil_telephony::provisioning::{FirmwareEntry, Vendor, firmware_store};
    let value = firmware_entry(fill, vendor, models, version);
    let entry = FirmwareEntry {
        sha256: value["sha256"].as_str().unwrap().to_string(),
        short_id: value["short_id"].as_str().unwrap().to_string(),
        vendor: serde_json::from_value::<Vendor>(value["vendor"].clone()).unwrap(),
        models: models.iter().map(|m| (*m).to_string()).collect(),
        version: version.to_string(),
        file_name: value["file_name"].as_str().unwrap().to_string(),
        size: 1024,
        uploaded_at: mongodb::bson::DateTime::now(),
        uploaded_by: "root".to_string(),
        note: None,
    };
    firmware_store::insert_firmware(&state.mongo.control(), &entry)
        .await
        .unwrap();
}

fn tenant_file_ops() -> Vec<(Op, Level)> {
    let vendor = || "yealink".to_string();
    let model = || "T54W".to_string();
    vec![
        (Op::PhoneFilesList, Level::Lettura),
        (
            Op::PhoneFileGet {
                vendor: vendor(),
                model: model(),
            },
            Level::Scrittura,
        ),
        (
            Op::PhoneFilePreview {
                vendor: vendor(),
                model: model(),
                mac: None,
            },
            Level::Scrittura,
        ),
        (
            Op::PhoneFileDelete {
                vendor: vendor(),
                model: model(),
            },
            Level::Scrittura,
        ),
        (Op::FirmwareList, Level::Lettura),
        (
            Op::FirmwareChoiceSet {
                vendor: vendor(),
                model: model(),
                choice: yggdrasil_tui::FirmwareChoice::Off,
            },
            Level::Scrittura,
        ),
    ]
}

fn platform_firmware_ops() -> Vec<Op> {
    vec![
        Op::FirmwareLibrary,
        Op::FirmwareDefaultSet {
            vendor: "yealink".into(),
            model: "T54W".into(),
            version: None,
        },
        Op::FirmwareDelete {
            short_id: "aaaaaaaaaaaaaaaa".into(),
        },
    ]
}

/// Ogni operazione nuova passa dal servizio con il permesso della rotta
/// REST e i testi condivisi: con `Lettura` niente sorgente né anteprima del
/// template (Ruling 32), la libreria solo dalla sessione di piattaforma;
/// `phone_files_list`, `firmware_list` e `firmware_library` danno il JSON
/// del servizio, lo stesso della REST, che usa la prova end-to-end.
#[tokio::test]
async fn phone_files_and_firmware_ops_run_the_shared_services() {
    use serde_json::json;
    use yggdrasil_server::services::{audit, firmware, phones, platform_audit};
    use yggdrasil_telephony::provisioning::custom::TemplateMode;
    use yggdrasil_telephony::provisioning::{Vendor, file_templates, find_model};
    use yggdrasil_ui::phones::{
        FILE_TEMPLATE_MISSING, FIRMWARE_ENTRY_MISSING, FIRMWARE_IN_USE, INVALID_FIRMWARE_CHOICE,
        INVALID_MAC, NO_FIRMWARE_VENDOR, PREVIEW_PHONE_INVALID, PREVIEW_PHONE_MISSING,
    };
    let (_mongo, service) = seeded_with_render().await;
    let state = &service.state;
    add_extension(state, "acme", "101").await;
    add_extension(state, "acme", "102").await;
    let writer_id = add_user(
        state,
        "acme",
        "gestore",
        vec![(Module::Phones, Level::Scrittura)],
    )
    .await;
    add_user(
        state,
        "acme",
        "lettore",
        vec![(Module::Phones, Level::Lettura)],
    )
    .await;
    add_user(
        state,
        "acme",
        "elenco",
        vec![(Module::Phones, Level::Elenco)],
    )
    .await;
    add_user(
        state,
        "acme",
        "senza",
        vec![(Module::Extensions, Level::Scrittura)],
    )
    .await;
    let connect = |tenant: Option<&'static str>, user: &'static str| {
        let socket = service.socket.clone();
        async move {
            let (mut client, _) = Client::connect(&socket).await;
            let reply = client.login(tenant, user, "password123").await;
            assert!(matches!(reply, ServerMsg::LoginOk { .. }), "{reply:?}");
            client
        }
    };
    let mut gestore = connect(Some("acme"), "gestore").await;
    let mut lettore = connect(Some("acme"), "lettore").await;
    let mut elenco = connect(Some("acme"), "elenco").await;
    let mut senza = connect(Some("acme"), "senza").await;
    let mut root = connect(None, "root").await;

    // Permessi delle rotte REST; la piattaforma nessuna del tenant e il
    // tenant nessuna della libreria.
    for (op, level) in tenant_file_ops() {
        assert!(!op.is_platform(), "{op:?}");
        assert_eq!(root.call(op.clone()).await, denied(), "{op:?}");
        assert_eq!(senza.call(op.clone()).await, denied(), "{op:?}");
        assert_eq!(elenco.call(op.clone()).await, denied(), "{op:?}");
        if level > Level::Lettura {
            assert_eq!(lettore.call(op.clone()).await, denied(), "{op:?}");
        }
    }
    for op in platform_firmware_ops() {
        assert!(op.is_platform(), "{op:?}");
        assert_eq!(gestore.call(op.clone()).await, denied(), "{op:?}");
    }

    // Provisioning, un T54W e uno Snom D785 di acme, il file personalizzato
    // del T54W e due firmware nella libreria.
    root.call(Op::PlatformProvisioningSet {
        input: ui::PlatformProvisioningForm {
            public_url: "https://pbx.example.org".into(),
            sip_host: "sip.example.org".into(),
            allow_plain_http: "false".into(),
        },
    })
    .await
    .unwrap();
    gestore
        .call(Op::PhoneCreate {
            input: phone_form("80:5e:c0:aa:16:01", "T54W", "101"),
        })
        .await
        .unwrap();
    let mut snom = phone_form("00:04:13:aa:16:02", "D785", "102");
    snom.vendor = "snom".into();
    gestore.call(Op::PhoneCreate { input: snom }).await.unwrap();
    let slug = TenantSlug::parse("acme").unwrap();
    let tenant = TenantContext {
        db: state.mongo.tenant(&slug),
        slug: slug.clone(),
    };
    let t54w = find_model(Vendor::Yealink, "T54W").unwrap();
    file_templates::put_file_template(
        &tenant.db,
        t54w,
        TemplateMode::Extra,
        "custom.model = {{ phone.model }}",
        &writer_id,
        mongodb::bson::DateTime::now(),
    )
    .await
    .unwrap();
    add_firmware(state, 'a', "yealink", &["T54W", "T57W"], "96.86.0.70").await;
    add_firmware(state, 'b', "snom", &["D785"], "10.1.2").await;

    // Elenco dei file personalizzati con `Lettura`: il JSON della REST,
    // senza sorgente.
    let list = lettore.call(Op::PhoneFilesList).await.unwrap();
    let rest = serde_json::to_value(phones::file_templates(state, &tenant).await.unwrap()).unwrap();
    assert_eq!(list, rest);
    assert_eq!(list[0]["vendor"], "yealink");
    assert_eq!(list[0]["model"], "T54W");
    assert_eq!(list[0]["mode"], "extra");
    assert_eq!(list[0]["error"], false);
    assert_eq!(list[0]["phones"], 1);
    assert!(list[0].get("source").is_none(), "{list}");
    assert!(!list.to_string().contains("custom.model"), "{list}");

    // Sorgente solo con `Scrittura`; il modello senza file: il testo
    // condiviso.
    assert_eq!(
        lettore
            .call(Op::PhoneFileGet {
                vendor: "yealink".into(),
                model: "T54W".into(),
            })
            .await,
        denied()
    );
    let source = gestore
        .call(Op::PhoneFileGet {
            vendor: "yealink".into(),
            model: "T54W".into(),
        })
        .await
        .unwrap();
    assert_eq!(source["source"], "custom.model = {{ phone.model }}");
    assert_eq!(source["mode"], "extra");
    assert_eq!(
        gestore
            .call(Op::PhoneFileGet {
                vendor: "snom".into(),
                model: "D785".into(),
            })
            .await,
        Err(ManageError::general(FILE_TEMPLATE_MISSING))
    );

    // Anteprima del template salvato, per il telefono d'esempio e per un
    // telefono del modello, mascherata.
    let preview = |mac: Option<&str>| Op::PhoneFilePreview {
        vendor: "yealink".into(),
        model: "T54W".into(),
        mac: mac.map(str::to_string),
    };
    let sample = gestore.call(preview(None)).await.unwrap();
    assert!(
        sample["text"]
            .as_str()
            .unwrap()
            .contains("custom.model = T54W"),
        "{sample}"
    );
    assert_eq!(sample["errors"], json!([]));
    let real = gestore
        .call(preview(Some("80:5e:c0:aa:16:01")))
        .await
        .unwrap();
    let text = real["text"].as_str().unwrap();
    assert!(text.contains("custom.model = T54W"), "{text}");
    assert!(text.contains("********"), "{text}");
    assert_eq!(
        gestore.call(preview(Some("00:04:13:aa:16:02"))).await,
        Err(ManageError::at("mac", PREVIEW_PHONE_INVALID))
    );
    assert_eq!(
        gestore.call(preview(Some("80:5e:c0:aa:16:09"))).await,
        Err(ManageError::at("mac", PREVIEW_PHONE_MISSING))
    );
    assert_eq!(
        gestore.call(preview(Some("non-un-mac"))).await,
        Err(ManageError::at("mac", INVALID_MAC))
    );
    assert_eq!(
        gestore
            .call(Op::PhoneFilePreview {
                vendor: "snom".into(),
                model: "D785".into(),
                mac: None,
            })
            .await,
        Err(ManageError::general(FILE_TEMPLATE_MISSING))
    );

    // Anteprima del telefono (Ruling 14, revisione finale I1): il file
    // personalizzato solo con `Scrittura`; con `Lettura` il file generato e
    // `preview_without_template`.
    let phone_get = || Op::PhoneGet {
        mac: "80:5e:c0:aa:16:01".into(),
    };
    let full = gestore.call(phone_get()).await.unwrap();
    assert!(
        full["preview"]
            .as_str()
            .unwrap()
            .contains("custom.model = T54W"),
        "{full}"
    );
    assert_eq!(full["preview_without_template"], false);
    let read = lettore.call(phone_get()).await.unwrap();
    let text = read["preview"].as_str().unwrap();
    assert!(!text.contains("custom.model"), "{text}");
    assert!(text.contains("********"), "{text}");
    assert_eq!(read["preview_without_template"], true);

    // Firmware del tenant: il JSON della REST con `Lettura`, la scelta con
    // `Scrittura` e i testi condivisi.
    let rows = lettore.call(Op::FirmwareList).await.unwrap();
    let rest = serde_json::to_value(phones::firmware(state, &tenant).await.unwrap()).unwrap();
    assert_eq!(rows, rest);
    let choice = |model: &str, vendor: &str, choice| Op::FirmwareChoiceSet {
        vendor: vendor.into(),
        model: model.into(),
        choice,
    };
    let version = |v: &str| yggdrasil_tui::FirmwareChoice::Version {
        version: v.to_string(),
    };
    let row = gestore
        .call(choice("T54W", "yealink", version("96.86.0.70")))
        .await
        .unwrap();
    assert_eq!(row["effective"], "96.86.0.70");
    assert_eq!(
        row["choice"],
        json!({"type": "version", "version": "96.86.0.70"})
    );
    assert_eq!(
        gestore
            .call(choice("T54W", "yealink", version("9.9.9")))
            .await,
        Err(ManageError::at("choice", INVALID_FIRMWARE_CHOICE))
    );
    assert_eq!(
        gestore
            .call(choice("X5U", "fanvil", yggdrasil_tui::FirmwareChoice::Off))
            .await,
        Err(ManageError::at("choice", NO_FIRMWARE_VENDOR))
    );

    // Libreria di piattaforma: il JSON del servizio (quello di `GET
    // /platform/firmware`) con i predefiniti.
    let set_default = |version: Option<&str>| Op::FirmwareDefaultSet {
        vendor: "yealink".into(),
        model: "T54W".into(),
        version: version.map(str::to_string),
    };
    root.call(set_default(Some("96.86.0.70"))).await.unwrap();
    let library = root.call(Op::FirmwareLibrary).await.unwrap();
    let rest = serde_json::to_value(firmware::library(state).await.unwrap()).unwrap();
    assert_eq!(library["entries"], rest["entries"]);
    assert_eq!(library["total_size"], rest["total_size"]);
    assert_eq!(library["quota"], rest["quota"]);
    assert_eq!(library["total_size"], 2048);
    assert_eq!(library["defaults"], json!({"yealink/T54W": "96.86.0.70"}));
    let yealink = library["entries"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["short_id"] == "aaaaaaaaaaaaaaaa")
        .expect("voce Yealink");
    assert_eq!(yealink["file_present"], false);
    assert_eq!(
        yealink["used_by"],
        json!([{"type": "platform", "model": "yealink/T54W"},
               {"type": "tenant", "slug": "acme", "model": "yealink/T54W"}])
    );

    // Cancellazione bloccata da predefinito e scelta, con chi la usa.
    let delete = || Op::FirmwareDelete {
        short_id: "aaaaaaaaaaaaaaaa".into(),
    };
    let blocked = root.call(delete()).await.unwrap_err();
    assert!(blocked.message.starts_with(FIRMWARE_IN_USE), "{blocked:?}");
    assert!(
        blocked.message.contains("piattaforma yealink/T54W"),
        "{blocked:?}"
    );
    assert!(
        blocked.message.contains("tenant acme (yealink/T54W)"),
        "{blocked:?}"
    );
    root.call(set_default(None)).await.unwrap();
    gestore
        .call(choice(
            "T54W",
            "yealink",
            yggdrasil_tui::FirmwareChoice::Platform,
        ))
        .await
        .unwrap();
    root.call(delete()).await.unwrap();
    assert_eq!(
        root.call(delete()).await,
        Err(ManageError::general(FIRMWARE_ENTRY_MISSING))
    );

    // Ritorno al file generato: la seconda volta non c'è più.
    let reset = || Op::PhoneFileDelete {
        vendor: "yealink".into(),
        model: "T54W".into(),
    };
    gestore.call(reset()).await.unwrap();
    assert_eq!(
        gestore.call(reset()).await,
        Err(ManageError::general(FILE_TEMPLATE_MISSING))
    );

    let actions: Vec<String> = audit::list(&tenant.db)
        .await
        .unwrap()
        .into_iter()
        .filter(|entry| entry.user == writer_id)
        .map(|entry| entry.action)
        .filter(|action| !action.starts_with("phone."))
        .collect();
    assert_eq!(
        actions,
        [
            audit::FIRMWARE_CHOICE,
            audit::FIRMWARE_CHOICE,
            audit::PHONE_FILE_DELETE
        ]
    );
    let platform: Vec<(String, Option<String>)> = platform_audit::list(&state.mongo.control())
        .await
        .unwrap()
        .into_iter()
        .filter(|entry| entry.action.starts_with("firmware."))
        .map(|entry| (entry.action, entry.ip))
        .collect();
    assert_eq!(
        platform,
        [
            (platform_audit::FIRMWARE_DEFAULT.to_string(), None),
            (platform_audit::FIRMWARE_DEFAULT.to_string(), None),
            (platform_audit::FIRMWARE_DELETE.to_string(), None),
        ]
    );
    service.shutdown().await;
}

// --- SIP cifrato (Fase 3, pezzo 4) ----------------------------------------

fn sip_tls_ops() -> Vec<Op> {
    vec![
        Op::SipTlsGet,
        Op::SipTlsSet {
            enabled: true,
            restart: false,
        },
        Op::SipTlsReload,
    ]
}

/// Servizio con una fonte dedicata del certificato (`with_source`), Asterisk
/// «acceso», i tenant `acme` e `beta` e l'amministratore `root`. Restituisce
/// anche il trasmettitore dello stato di Asterisk (deve restare vivo).
async fn seeded_with_sip_tls(
    with_source: bool,
) -> (
    common::TestMongo,
    Service,
    tokio::sync::watch::Sender<yggdrasil_asterisk_supervisor::AsteriskStatus>,
) {
    use yggdrasil_server::sip_tls::{SipTlsShared, SourcePaths};
    let mongo = common::start().await;
    let ctx = yggdrasil_db::MongoContext::connect(&mongo.uri)
        .await
        .unwrap();
    yggdrasil_db::apply_pending(
        &ctx.control(),
        &yggdrasil_telephony::security::SECURITY_MIGRATIONS,
    )
    .await
    .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let config_dir = dir.path().join("asterisk-etc");
    let source_dir = dir.path().join("sorgente");
    std::fs::create_dir_all(&config_dir).unwrap();
    std::fs::create_dir_all(&source_dir).unwrap();
    let cert_path = source_dir.join("fullchain.pem");
    let key_path = source_dir.join("privkey.pem");
    let rcgen::CertifiedKey { cert, signing_key } =
        rcgen::generate_simple_self_signed(vec!["pbx.example".to_string()]).unwrap();
    for (path, text) in [
        (&cert_path, cert.pem()),
        (&key_path, signing_key.serialize_pem()),
    ] {
        std::fs::write(path, text).unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o640)).unwrap();
    }
    let (mut state, control) = state_with(ctx, config_dir);
    let (status_tx, status_rx) = yggdrasil_asterisk_supervisor::status_channel();
    status_tx.send_modify(|s| s.state = yggdrasil_asterisk_supervisor::AsteriskState::Running);
    state.asterisk_status = status_rx;
    state.sip_tls = std::sync::Arc::new(SipTlsShared {
        interval: Duration::from_millis(100),
        restart_timeout: Duration::from_millis(300),
        ..SipTlsShared::new(with_source.then_some(SourcePaths::Dedicated {
            cert: cert_path,
            key: key_path,
        }))
    });
    let service = start_with_state(dir, state, control, ServiceMode::Normal).await;
    let state = &service.state;
    add_tenant(state, "acme", TenantStatus::Active).await;
    add_tenant(state, "beta", TenantStatus::Active).await;
    add_user(state, "acme", "admin", all_write()).await;
    add_extension(state, "acme", "100").await;
    yggdrasil_auth::platform_admin::create_platform_admin(
        &state.mongo.control(),
        "Root",
        "root",
        None,
        "password123",
    )
    .await
    .unwrap();
    (mongo, service, status_tx)
}

async fn root_client(service: &Service) -> Client {
    let (mut root, _) = Client::connect(&service.socket).await;
    let login = root.login(None, "root", "password123").await;
    assert!(matches!(login, ServerMsg::LoginOk { .. }), "{login:?}");
    root
}

/// Le tre operazioni sono solo di piattaforma: una sessione del tenant,
/// anche con tutti i permessi, è rifiutata senza toccare nulla.
#[tokio::test]
async fn sip_tls_ops_are_platform_only() {
    let (_mongo, service, _status) = seeded_with_sip_tls(true).await;
    let names: Vec<&str> = sip_tls_ops().iter().map(Op::name).collect();
    assert_eq!(names, ["sip_tls_get", "sip_tls_set", "sip_tls_reload"]);
    let (mut admin, _) = Client::connect(&service.socket).await;
    let login = admin.login(Some("acme"), "admin", "password123").await;
    assert!(matches!(login, ServerMsg::LoginOk { .. }), "{login:?}");
    for op in sip_tls_ops() {
        assert!(op.is_platform(), "{op:?}");
        assert_eq!(admin.call(op.clone()).await, denied(), "{op:?}");
    }
    let state = yggdrasil_telephony::sip_tls::load_sip_tls(&service.state.mongo.control())
        .await
        .unwrap();
    assert!(!state.enabled);
}

/// Senza fonte il JSON dello stato è quello della prova e le operazioni che
/// la richiedono rispondono con i messaggi della REST.
#[tokio::test]
async fn sip_tls_without_source_reports_and_refuses() {
    use yggdrasil_ui::security as texts;
    let (_mongo, service, _status) = seeded_with_sip_tls(false).await;
    let mut root = root_client(&service).await;
    let status = root.call(Op::SipTlsGet).await.unwrap();
    assert_eq!(status["enabled"], serde_json::json!(false));
    assert_eq!(status["source"], serde_json::Value::Null);
    assert_eq!(status["active"], serde_json::Value::Null);
    assert_eq!(status["last_error"], serde_json::Value::Null);
    assert_eq!(status["references"], serde_json::json!([]));
    assert_eq!(status["restart_pending"], serde_json::json!(false));
    let view: ui::SipTlsView = serde_json::from_value(status).unwrap();
    assert!(!view.enabled);
    let no_source = Err(ManageError::general(texts::NO_SOURCE));
    for op in [
        Op::SipTlsSet {
            enabled: true,
            restart: false,
        },
        Op::SipTlsReload,
    ] {
        assert_eq!(root.call(op.clone()).await, no_source, "{op:?}");
    }
}

/// Accensione, ricarica e spegnimento: stessi esiti e messaggi della REST
/// (il riavvio chiesto, i tenant che lo usano).
#[tokio::test]
async fn sip_tls_enable_reload_and_disable_follow_the_rest() {
    use yggdrasil_ui::security as texts;
    let (_mongo, service, _status) = seeded_with_sip_tls(true).await;
    let mut root = root_client(&service).await;

    let enabled = root
        .call(Op::SipTlsSet {
            enabled: true,
            restart: false,
        })
        .await
        .unwrap();
    let view: ui::SipTlsView = serde_json::from_value(enabled).unwrap();
    assert!(view.enabled);
    assert_eq!(view.source.as_deref(), Some("dedicated"));
    let cert = view.active.expect("certificato attivo");
    assert_eq!(cert.short.len(), 16);
    assert!(cert.sans.iter().any(|san| san.contains("pbx.example")));
    assert!(cert.not_after_unix > cert.not_before_unix);
    assert!(cert.installed_unix > 0);

    // Lo stato riletto è lo stesso.
    let again: ui::SipTlsView =
        serde_json::from_value(root.call(Op::SipTlsGet).await.unwrap()).unwrap();
    assert!(again.enabled);
    assert_eq!(again.active.map(|c| c.short), Some(cert.short));

    // «Ricarica ora» riesce con la coppia buona.
    let reloaded = root.call(Op::SipTlsReload).await.unwrap();
    assert_eq!(reloaded["enabled"], serde_json::json!(true));

    // Spegnere senza la conferma del riavvio: rifiutato, nulla cambia.
    let refused = root
        .call(Op::SipTlsSet {
            enabled: false,
            restart: false,
        })
        .await;
    assert_eq!(refused, Err(ManageError::general(texts::RESTART_REQUIRED)));

    // Un tenant che lo usa: rifiutato anche col riavvio, con i conteggi
    // per tenant nello stato.
    service
        .state
        .mongo
        .tenant(&TenantSlug::parse("acme").unwrap())
        .collection::<mongodb::bson::Document>("extensions")
        .update_one(
            mongodb::bson::doc! { "_id": "100" },
            mongodb::bson::doc! { "$set": { "encryption": "obbligatoria" } },
        )
        .await
        .unwrap();
    let in_use = root
        .call(Op::SipTlsSet {
            enabled: false,
            restart: true,
        })
        .await;
    assert_eq!(in_use, Err(ManageError::general(texts::SIP_TLS_IN_USE)));
    let status: ui::SipTlsView =
        serde_json::from_value(root.call(Op::SipTlsGet).await.unwrap()).unwrap();
    assert!(status.enabled);
    assert_eq!(
        status.references,
        vec![ui::TenantTlsUse {
            tenant: "acme".into(),
            extensions: 1,
            phones: 0,
            trunks: 0,
        }]
    );
}

/// La «Cifratura» dell'interno e il trasporto e la cifratura del trunk
/// scritti dalla TUI arrivano all'archivio (stessi servizi del pannello) e
/// si rileggono; con il SIP cifrato spento sono rifiutati con il testo fisso.
#[tokio::test]
async fn tui_writes_extension_encryption_and_trunk_transport() {
    use yggdrasil_ui::security as texts;
    let (_mongo, service, _status) = seeded_with_sip_tls(true).await;

    let (mut admin, _) = Client::connect(&service.socket).await;
    let login = admin.login(Some("acme"), "admin", "password123").await;
    assert!(matches!(login, ServerMsg::LoginOk { .. }), "{login:?}");
    let extension = |encryption: &str| ExtensionInput {
        number: "100".into(),
        display_name: "Interno 100".into(),
        outbound_caller_id: String::new(),
        encryption: encryption.into(),
    };
    let trunk = |name: &str, transport: &str, port: &str, encryption: &str| ui::TrunkInput {
        name: name.into(),
        display_name: "Sede".into(),
        host: "sip.example.com".into(),
        port: port.into(),
        auth_mode: "registration".into(),
        username: "utente".into(),
        password: "segreto".into(),
        caller_id: String::new(),
        transport: transport.into(),
        encryption: encryption.into(),
    };

    // SIP cifrato spento: rifiutato, nulla scritto.
    let refused = admin
        .call(Op::ExtensionUpdate {
            input: extension("obbligatoria"),
        })
        .await
        .unwrap_err();
    assert_eq!(refused.message, texts::ENCRYPTION_OFF);
    let refused = admin
        .call(Op::TrunkCreate {
            input: trunk("cifrato", "tls", "5061", "preferita"),
        })
        .await
        .unwrap_err();
    assert_eq!(refused.message, texts::ENCRYPTION_OFF);

    // Acceso dall'amministratore di piattaforma.
    let mut root = root_client(&service).await;
    root.call(Op::SipTlsSet {
        enabled: true,
        restart: false,
    })
    .await
    .unwrap();

    admin
        .call(Op::ExtensionUpdate {
            input: extension("obbligatoria"),
        })
        .await
        .unwrap();
    let detail = admin
        .call(Op::ExtensionGet {
            number: "100".into(),
        })
        .await
        .unwrap();
    assert_eq!(detail["encryption"], "obbligatoria", "{detail}");

    admin
        .call(Op::TrunkCreate {
            input: trunk("cifrato", "tls", "5061", "preferita"),
        })
        .await
        .unwrap();
    let detail = admin
        .call(Op::TrunkGet {
            name: "cifrato".into(),
        })
        .await
        .unwrap();
    assert_eq!(detail["transport"], "tls", "{detail}");
    assert_eq!(detail["encryption"], "preferita", "{detail}");
    // Cifratura senza il trasporto TLS: rifiutata.
    let refused = admin
        .call(Op::TrunkCreate {
            input: trunk("misto", "udp", "5060", "obbligatoria"),
        })
        .await
        .unwrap_err();
    assert_eq!(refused.message, texts::TRUNK_ENCRYPTION_NEEDS_TLS);
}

// --- Rubrica (Fase 3, pezzo 6, Task 7) --------------------------------------

pub(crate) fn contact_payload(first: &str, company: &str, numbers: &[(&str, &str)]) -> String {
    serde_json::json!({
        "first_name": first,
        "last_name": "",
        "company": company,
        "email": "x@example.com",
        "notes": "una nota",
        "numbers": numbers
            .iter()
            .map(|(kind, number)| serde_json::json!({"type": kind, "number": number}))
            .collect::<Vec<_>>(),
    })
    .to_string()
}

/// Le dieci operazioni, con un argomento qualunque, per i controlli dei
/// permessi: ogni livello le vede o no come la REST.
fn contacts_ops() -> Vec<(Op, Level)> {
    use yggdrasil_ui::contacts::{CallerNameMode, ImportMode};
    vec![
        (
            Op::ContactsList {
                q: String::new(),
                page: 0,
            },
            Level::Elenco,
        ),
        (
            Op::ContactLookup {
                number: "06".into(),
            },
            Level::Elenco,
        ),
        (Op::ContactGet { id: "x".into() }, Level::Lettura),
        (Op::ContactsExportPath { q: String::new() }, Level::Lettura),
        (Op::ContactsSettingsGet, Level::Lettura),
        (
            Op::ContactSave {
                id: None,
                payload: contact_payload("Prova", "", &[]),
            },
            Level::Scrittura,
        ),
        (Op::ContactDelete { id: "x".into() }, Level::Scrittura),
        (Op::ContactsDelete { ids: Vec::new() }, Level::Scrittura),
        (
            Op::ContactsImportPath {
                file: "a.csv".into(),
                mode: ImportMode::Aggiungi,
                dry_run: true,
            },
            Level::Scrittura,
        ),
        (
            Op::ContactsSettingsSet {
                caller_name: CallerNameMode::Mai,
            },
            Level::Scrittura,
        ),
    ]
}

#[test]
fn contacts_ops_have_the_names_of_the_spec() {
    let names: Vec<&str> = contacts_ops().iter().map(|(op, _)| op.name()).collect();
    assert_eq!(
        names,
        [
            "contacts_list",
            "contact_lookup",
            "contact_get",
            "contacts_export_path",
            "contacts_settings_get",
            "contact_save",
            "contact_delete",
            "contacts_delete",
            "contacts_import_path",
            "contacts_settings_set",
        ]
    );
    for (op, _) in contacts_ops() {
        assert!(!op.is_platform(), "{}", op.name());
    }
}

#[tokio::test]
async fn contacts_ops_follow_the_rest_permissions_codes_and_messages() {
    use yggdrasil_ui::contacts as text;
    let (_mongo, service) = seeded().await;
    let state = &service.state;
    for (user, level) in [
        ("scrive", Level::Scrittura),
        ("legge", Level::Lettura),
        ("elenca", Level::Elenco),
    ] {
        add_user(state, "acme", user, vec![(Module::Contacts, level)]).await;
    }
    add_user(
        state,
        "beta",
        "scrive",
        vec![(Module::Contacts, Level::Scrittura)],
    )
    .await;
    let mut clients = Vec::new();
    for (tenant, user) in [
        ("acme", "scrive"),
        ("acme", "legge"),
        ("acme", "elenca"),
        // Nessuna grant sulla rubrica: come un tenant senza il modulo.
        ("acme", "admin"),
        ("beta", "scrive"),
    ] {
        let (mut client, _) = Client::connect(&service.socket).await;
        client.login(Some(tenant), user, "password123").await;
        clients.push(client);
    }
    let mut beta = clients.pop().unwrap();
    let mut none = clients.pop().unwrap();
    let mut elenca = clients.pop().unwrap();
    let mut legge = clients.pop().unwrap();
    let mut scrive = clients.pop().unwrap();

    // Ogni operazione col livello della REST: sotto è `ACCESS_DENIED`, da lì
    // in su passa (qui con argomenti che il servizio rifiuta o accetta).
    for (op, needed) in contacts_ops() {
        assert_eq!(none.call(op.clone()).await, denied(), "{}", op.name());
        for (client, level) in [
            (&mut elenca, Level::Elenco),
            (&mut legge, Level::Lettura),
            (&mut scrive, Level::Scrittura),
        ] {
            if level < needed {
                assert_eq!(
                    client.call(op.clone()).await,
                    denied(),
                    "{} con {level:?}",
                    op.name()
                );
            }
        }
    }

    // Creazione con duplicati, elenco senza email né note sotto `Lettura`.
    let first = scrive
        .call(Op::ContactSave {
            id: None,
            payload: contact_payload("Mario", "Acme", &[("ufficio", "+39 06 1234567")]),
        })
        .await
        .unwrap();
    let id = first["id"].as_str().unwrap().to_string();
    assert_eq!(first["duplicates"], serde_json::json!([]));
    let second = scrive
        .call(Op::ContactSave {
            id: None,
            payload: contact_payload(
                "Anna",
                "",
                &[("cellulare", "335 1234567"), ("casa", "+39 06 1234567")],
            ),
        })
        .await
        .unwrap();
    let id2 = second["id"].as_str().unwrap().to_string();
    // Lo stesso numero (a meno degli spazi) del primo.
    assert_eq!(second["duplicates"][0]["id"], id.as_str());
    assert_eq!(second["duplicates"][0]["label"], "Mario");

    let list = |q: &str, page: u64| Op::ContactsList {
        q: q.to_string(),
        page,
    };
    let full = scrive.call(list("", 0)).await.unwrap();
    assert_eq!(full["total"], 2);
    assert_eq!(full["page"], 0);
    assert_eq!(full["page_size"], text::PAGE_SIZE);
    assert_eq!(full["details_visible"], true);
    let first_row = &full["rows"][0];
    assert_eq!(first_row["id"], id2.as_str(), "ordine per cognome e nome");
    assert_eq!(first_row["label"], "Anna");
    assert_eq!(
        first_row["numbers"][0],
        serde_json::json!({"type": "cellulare", "number": "335 1234567"})
    );
    assert_eq!(first_row["email"], "x@example.com");
    let seen = elenca.call(list("", 0)).await.unwrap();
    assert_eq!(seen["details_visible"], false);
    assert_eq!(seen["rows"][0]["email"], "");
    assert_eq!(seen["rows"][0]["label"], "Anna");
    assert_eq!(scrive.call(list("acme", 0)).await.unwrap()["total"], 1);

    // Dettaglio: la nota si vede da `Lettura` in su.
    let detail = legge.call(Op::ContactGet { id: id.clone() }).await.unwrap();
    assert_eq!(detail["form"]["notes"], "una nota");
    assert_eq!(detail["form"]["email"], "x@example.com");
    assert_eq!(detail["label"], "Mario");
    assert!(detail["created_unix"].as_i64().unwrap() > 0);

    // Stessi 422 e 404 della REST, con campo e testo.
    let invalid = |field: &str, message: &str| Err(ManageError::at(field, message));
    assert_eq!(
        scrive.call(list("", 400)).await,
        invalid("page", text::PAGE_OUT_OF_RANGE)
    );
    assert_eq!(
        scrive.call(list(&"a".repeat(101), 0)).await,
        invalid("q", text::QUERY_TOO_LONG)
    );
    assert_eq!(
        scrive
            .call(Op::ContactSave {
                id: None,
                payload: contact_payload("", "", &[]),
            })
            .await,
        invalid("first_name", text::NAME_REQUIRED)
    );
    assert_eq!(
        scrive
            .call(Op::ContactSave {
                id: Some(id.clone()),
                payload: "non json".into(),
            })
            .await,
        invalid("payload", text::INVALID_FORM_PAYLOAD)
    );
    let not_found = Err(ManageError::general(ui::NOT_FOUND));
    assert_eq!(
        legge
            .call(Op::ContactGet {
                id: "non-un-id".into()
            })
            .await,
        not_found
    );
    assert_eq!(
        scrive
            .call(Op::ContactDelete {
                id: "000000000000000000000000".into()
            })
            .await,
        not_found
    );
    assert_eq!(
        scrive
            .call(Op::ContactsDelete {
                ids: vec!["x".into(); 1001]
            })
            .await,
        invalid("ids", text::TOO_MANY_IDS)
    );
    assert_eq!(
        scrive
            .call(Op::ContactsDelete {
                ids: vec!["xyz".into()]
            })
            .await,
        invalid("ids", text::INVALID_CONTACT_ID)
    );

    // Aggiornamento: l'id nel salvataggio modifica, non crea.
    let updated = scrive
        .call(Op::ContactSave {
            id: Some(id.clone()),
            payload: contact_payload("Mario", "Beta Srl", &[("fax", "06 7654321")]),
        })
        .await
        .unwrap();
    assert_eq!(updated["id"], id.as_str());
    let after = legge.call(Op::ContactGet { id: id.clone() }).await.unwrap();
    assert_eq!(after["form"]["company"], "Beta Srl");
    assert_eq!(
        after["form"]["numbers"],
        serde_json::json!([{"type": "fax", "number": "06 7654321"}])
    );

    // «Prova un numero» da `Elenco`.
    let hit = elenca
        .call(Op::ContactLookup {
            number: "335 1234567".into(),
        })
        .await
        .unwrap();
    assert_eq!(hit["matched"]["id"], id2.as_str());
    assert_eq!(hit["name"], "Anna");
    assert!(!hit["keys"].as_array().unwrap().is_empty());
    let miss = elenca
        .call(Op::ContactLookup {
            number: "+39 06 999".into(),
        })
        .await
        .unwrap();
    assert!(miss["matched"].is_null());
    assert!(miss["name"].is_null());

    // Impostazioni: lettura con `Lettura`, scrittura con `Scrittura`.
    let settings = legge.call(Op::ContactsSettingsGet).await.unwrap();
    assert_eq!(settings["caller_name"], "sempre");
    assert_eq!(settings["lookup"]["active"], false);
    let saved = scrive
        .call(Op::ContactsSettingsSet {
            caller_name: text::CallerNameMode::SeManca,
        })
        .await
        .unwrap();
    assert_eq!(saved["caller_name"], "se_manca");
    assert_eq!(
        legge.call(Op::ContactsSettingsGet).await.unwrap()["caller_name"],
        "se_manca"
    );

    // Isolamento: l'altro tenant non vede nulla e non cancella nulla.
    assert_eq!(beta.call(list("", 0)).await.unwrap()["total"], 0);
    assert_eq!(
        beta.call(Op::ContactGet { id: id.clone() }).await,
        not_found
    );
    assert_eq!(
        beta.call(Op::ContactDelete { id: id.clone() }).await,
        not_found
    );

    // Cancellazioni: una, poi la multipla con il conteggio.
    assert_eq!(
        scrive.call(Op::ContactDelete { id: id.clone() }).await,
        Ok(serde_json::Value::Null)
    );
    assert_eq!(
        scrive
            .call(Op::ContactsDelete {
                ids: vec![id2.clone()]
            })
            .await
            .unwrap(),
        serde_json::json!({"deleted": 1})
    );
    assert_eq!(scrive.call(list("", 0)).await.unwrap()["total"], 0);
    service.shutdown().await;
}

const CSV_HEADER: &str = "Nome;Cognome;Azienda;Email;Ufficio;Cellulare;Casa;Fax;Altro;Note\n";

/// Importazione ed esportazione dalla cartella del tenant: solo un nome,
/// solo la cartella propria, file `0600`, tutto o niente.
#[tokio::test]
async fn contacts_import_and_export_stay_in_the_tenant_folder() {
    use yggdrasil_server::tui_channel::{export_contacts_file, import_contacts_file};
    use yggdrasil_ui::call_apps::SOUND_IMPORT_UNAVAILABLE;
    use yggdrasil_ui::contacts::{self as text, ImportMode};
    let (_mongo, service) = seeded().await;
    let state = &service.state;
    add_user(
        state,
        "acme",
        "scrive",
        vec![(Module::Contacts, Level::Scrittura)],
    )
    .await;
    add_user(
        state,
        "acme",
        "legge",
        vec![(Module::Contacts, Level::Lettura)],
    )
    .await;
    let (mut writer, _) = Client::connect(&service.socket).await;
    writer.login(Some("acme"), "scrive", "password123").await;
    let (mut reader, _) = Client::connect(&service.socket).await;
    reader.login(Some("acme"), "legge", "password123").await;

    let root = tempfile::tempdir().unwrap();
    let base = root.path().join("import");
    let (own, other) = (base.join("acme"), base.join("beta"));
    std::fs::create_dir_all(&own).unwrap();
    std::fs::create_dir_all(&other).unwrap();
    let good = format!(
        "{CSV_HEADER}Mario;Rossi;Acme;m@example.com;0612345678;;;;;ciao\nAnna;Verdi;;;;3351234567;;;;\n"
    );
    std::fs::write(own.join("rubrica.csv"), &good).unwrap();
    std::fs::write(
        own.join("errori.csv"),
        format!("{CSV_HEADER}Luca;Bianchi;;non-una-email;;;;;;\n;;;;;;;;;\n"),
    )
    .unwrap();
    std::fs::write(other.join("privato.csv"), &good).unwrap();
    std::os::unix::fs::symlink(other.join("privato.csv"), own.join("link.csv")).unwrap();
    std::os::unix::fs::symlink(&other, base.join("gamma")).unwrap();

    let slug = TenantSlug::parse("acme").unwrap();
    let context = TenantContext {
        db: state.mongo.tenant(&slug),
        slug,
    };
    macro_rules! import {
        ($file:expr, $mode:expr, $dry_run:expr) => {
            import_contacts_file(state, &context, "utente", &base, $file, $mode, $dry_run)
        };
    }
    // Un nome solo, nella cartella propria, mai un collegamento.
    for file in [
        "assente.csv",
        "privato.csv",
        "link.csv",
        "../beta/privato.csv",
        "..csv",
        "a/b.csv",
        "/etc/passwd",
        "a\0b.csv",
        "",
    ] {
        let error = import!(file, ImportMode::Aggiungi, true).await.unwrap_err();
        assert_eq!(error.field.as_deref(), Some("file"), "{file:?}");
        assert_eq!(error.message, SOUND_IMPORT_UNAVAILABLE, "{file:?}");
    }

    async fn count(client: &mut Client) -> u64 {
        let op = Op::ContactsList {
            q: String::new(),
            page: 0,
        };
        client.call(op).await.unwrap()["total"].as_u64().unwrap()
    }
    // Anteprima: errori per riga con 200, nulla scritto; il file con
    // errori non scrive nemmeno senza `dry_run`.
    let preview = import!("errori.csv", ImportMode::Aggiungi, true)
        .await
        .unwrap();
    assert_eq!(preview.errors.len(), 1, "{preview:?}");
    assert_eq!(preview.errors[0].row, 2);
    assert_eq!(preview.errors[0].column, "Email");
    assert_eq!(preview.errors[0].message, text::INVALID_CONTACT_EMAIL);
    assert_eq!(count(&mut reader).await, 0);
    let refused = import!("errori.csv", ImportMode::Aggiungi, false)
        .await
        .unwrap();
    assert_eq!(refused.errors.len(), 1);
    assert_eq!((refused.created, refused.updated), (0, 0));
    assert_eq!(count(&mut reader).await, 0);

    // Anteprima buona, poi l'importazione vera.
    let ok = import!("rubrica.csv", ImportMode::Aggiungi, true)
        .await
        .unwrap();
    assert!(ok.errors.is_empty());
    assert_eq!((ok.created, ok.updated, ok.deleted), (2, 0, 0));
    assert_eq!(count(&mut reader).await, 0);
    let done = import!("rubrica.csv", ImportMode::Aggiungi, false)
        .await
        .unwrap();
    assert_eq!((done.created, done.updated), (2, 0));
    assert_eq!(count(&mut reader).await, 2);

    // Dal canale: permesso, poi la cartella vera (qui non esiste): errore
    // unico anche per un nome che esce dalla cartella.
    let op = |file: &str| Op::ContactsImportPath {
        file: file.to_string(),
        mode: ImportMode::Aggiungi,
        dry_run: true,
    };
    assert_eq!(reader.call(op("rubrica.csv")).await, denied());
    for file in ["rubrica.csv", "../beta/privato.csv", ".."] {
        let error = writer.call(op(file)).await.unwrap_err();
        assert_eq!(error.field.as_deref(), Some("file"), "{file}");
        assert_eq!(error.message, SOUND_IMPORT_UNAVAILABLE, "{file}");
    }

    // «Sostituisci» toglie i contatti che non sono nel file.
    std::fs::write(
        own.join("uno.csv"),
        format!("{CSV_HEADER}Nuovo;;;;0699999999;;;;;\n"),
    )
    .unwrap();
    let replaced = import!("uno.csv", ImportMode::Sostituisci, false)
        .await
        .unwrap();
    assert_eq!((replaced.created, replaced.deleted), (1, 2));
    assert_eq!(count(&mut reader).await, 1);

    // Esportazione: cartelle `0700` create dal servizio sotto la cartella
    // delle esportazioni, file `0600`, mai nella cartella d'importazione.
    use yggdrasil_server::services::audit;
    let exports = root.path().join("exports");
    let mode_of = |path: &std::path::Path| {
        std::fs::symlink_metadata(path)
            .unwrap()
            .permissions()
            .mode()
            & 0o777
    };
    async fn exported_audits(context: &TenantContext) -> usize {
        audit::list(&context.db)
            .await
            .unwrap()
            .iter()
            .filter(|entry| entry.action == audit::CONTACTS_EXPORT)
            .count()
    }
    macro_rules! export {
        ($q:expr) => {
            export_contacts_file(state, &context, "utente", &exports, $q)
        };
    }
    let exported = export!("").await.unwrap();
    let name = exported.file.clone();
    assert!(
        name.starts_with("rubrica-") && name.ends_with(".csv") && name.len() == 27,
        "{name}"
    );
    let own_export = exports.join("acme");
    let path = own_export.join(&name);
    // La risposta porta anche il percorso completo, da mostrare nella TUI.
    assert_eq!(exported.path, path.to_string_lossy());
    assert_eq!(mode_of(&path), 0o600);
    assert_eq!(mode_of(&exports), 0o700);
    assert_eq!(mode_of(&own_export), 0o700);
    let body = std::fs::read_to_string(&path).unwrap();
    assert!(body.contains("Nuovo"), "{body}");
    assert!(body.contains("0699999999"), "{body}");
    assert!(!own.join(&name).exists());
    assert_eq!(std::fs::read_dir(&other).unwrap().count(), 1);
    assert_eq!(exported_audits(&context).await, 1);
    // Un collegamento al posto della cartella del tenant: errore unico,
    // niente scritto altrove, nessun audit.
    let slug = TenantSlug::parse("gamma").unwrap();
    let gamma = TenantContext {
        db: state.mongo.tenant(&slug),
        slug,
    };
    std::os::unix::fs::symlink(&other, exports.join("gamma")).unwrap();
    let error = export_contacts_file(state, &gamma, "utente", &exports, "")
        .await
        .unwrap_err();
    assert_eq!(error.field.as_deref(), Some("file"));
    assert_eq!(error.message, text::EXPORT_UNAVAILABLE);
    assert_eq!(std::fs::read_dir(&other).unwrap().count(), 1);
    assert_eq!(exported_audits(&gamma).await, 0);
    // Una ricerca che non trova nulla esporta solo l'intestazione.
    let empty = export!("zzzz").await.unwrap();
    let body = std::fs::read_to_string(own_export.join(&empty.file)).unwrap();
    assert_eq!(body.lines().count(), 1, "{body}");
    assert_eq!(exported_audits(&context).await, 2);
    // Dal canale: `Lettura` basta, `Elenco` no; qui la cartella vera
    // (`/var/lib/yggdrasil/exports`) non si può creare: nessun audit.
    let error = reader
        .call(Op::ContactsExportPath { q: String::new() })
        .await
        .unwrap_err();
    assert_eq!(error.message, text::EXPORT_UNAVAILABLE);
    assert_eq!(exported_audits(&context).await, 2);

    // Giro notturno: i file oltre 7 giorni e le cartelle dei tenant che non
    // ci sono più se ne vanno; il resto, e il bersaglio dei collegamenti,
    // resta.
    let old = own_export.join("rubrica-vecchio.csv");
    std::fs::write(&old, b"Nome\n").unwrap();
    std::fs::OpenOptions::new()
        .write(true)
        .open(&old)
        .unwrap()
        .set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(8 * 86_400))
        .unwrap();
    let deleted = exports.join("andato");
    std::fs::create_dir(&deleted).unwrap();
    std::fs::write(deleted.join("rubrica.csv"), b"Nome\n").unwrap();
    yggdrasil_server::nightly::prune_contact_exports(state, &exports).await;
    assert!(!old.exists());
    assert!(path.exists());
    assert!(!deleted.exists());
    assert!(own_export.is_dir());
    assert_eq!(std::fs::read_dir(&other).unwrap().count(), 1);
    service.shutdown().await;
}

// --- Legame utente-interno (Fase 3, pezzo 7) --------------------------------

/// `extension_linkable_users` e `extension_link_set` fanno quello che fanno le
/// due rotte REST: stessi casi (404, 409, 422), stessi messaggi, stesso
/// effetto sul dettaglio; il modulo dell'interno salva anche il legame.
#[tokio::test]
async fn extension_link_ops_answer_like_the_rest_routes() {
    let (_mongo, service) = seeded().await;
    let state = &service.state;
    add_extension(state, "acme", "101").await;
    add_extension(state, "acme", "102").await;
    add_extension(state, "acme", "103").await;
    let alice = add_user(state, "acme", "alice", Vec::new()).await;
    let bruno = add_user(state, "acme", "bruno", Vec::new()).await;
    let slug = TenantSlug::parse("acme").unwrap();
    state
        .mongo
        .tenant(&slug)
        .collection::<mongodb::bson::Document>("extensions")
        .update_one(
            mongodb::bson::doc! { "_id": "103" },
            mongodb::bson::doc! { "$set": { "hot_desk": true } },
        )
        .await
        .unwrap();
    let (mut admin, _) = Client::connect(&service.socket).await;
    admin.login(Some("acme"), "admin", "password123").await;

    // Elenco: id, nome utente e nome visualizzato, mai altro.
    let users = admin.call(Op::ExtensionLinkableUsers).await.unwrap();
    let alice_row = users
        .as_array()
        .unwrap()
        .iter()
        .find(|user| user["id"] == alice.as_str())
        .unwrap()
        .clone();
    assert_eq!(alice_row["username"], "alice");
    assert!(alice_row["extension"].is_null());
    assert!(alice_row.get("email").is_none() && alice_row.get("password").is_none());

    // Lega, e il dettaglio mostra l'utente.
    let set = |number: &str, user_id: Option<&str>| Op::ExtensionLinkSet {
        number: number.into(),
        user_id: user_id.map(str::to_string),
    };
    assert_eq!(
        admin.call(set("101", Some(&alice))).await,
        Ok(serde_json::Value::Null)
    );
    let detail = admin
        .call(Op::ExtensionGet {
            number: "101".into(),
        })
        .await
        .unwrap();
    assert_eq!(detail["user"]["id"], alice.as_str());
    assert_eq!(detail["user"]["username"], "alice");
    let users = admin.call(Op::ExtensionLinkableUsers).await.unwrap();
    let alice_row = users
        .as_array()
        .unwrap()
        .iter()
        .find(|user| user["id"] == alice.as_str())
        .unwrap();
    assert_eq!(alice_row["extension"], "101");

    // 409: l'utente è già di un altro interno, con il numero di quello.
    assert_eq!(
        admin.call(set("102", Some(&alice))).await,
        Err(ManageError::at(
            "user_id",
            "Utente già legato all'interno 101"
        ))
    );
    // 422: utente inesistente e postazione condivisa.
    assert_eq!(
        admin.call(set("102", Some("nessuno"))).await,
        Err(ManageError::at("user_id", "Utente inesistente"))
    );
    assert_eq!(
        admin.call(set("103", Some(&bruno))).await,
        Err(ManageError::at(
            "user_id",
            "Una postazione condivisa non si lega a un utente"
        ))
    );
    // 404: interno inesistente.
    assert_eq!(
        admin.call(set("999", Some(&bruno))).await,
        Err(ManageError::general(ui::NOT_FOUND))
    );

    // Il modulo salva anche il legame, e solo se cambia.
    let save = |user_id: Option<&str>| Op::ExtensionSaveLinked {
        save: Box::new(Op::ExtensionSave {
            input: Box::new(settings("102", "", "1", false)),
        }),
        number: "102".into(),
        user_id: user_id.map(str::to_string),
    };
    admin.call(save(Some(&bruno))).await.unwrap();
    let detail = admin
        .call(Op::ExtensionGet {
            number: "102".into(),
        })
        .await
        .unwrap();
    assert_eq!(detail["user"]["id"], bruno.as_str());
    assert_eq!(
        admin.call(save(Some(&alice))).await,
        Err(ManageError::at(
            "user_id",
            "Utente già legato all'interno 101"
        ))
    );
    admin.call(save(None)).await.unwrap();
    let detail = admin
        .call(Op::ExtensionGet {
            number: "102".into(),
        })
        .await
        .unwrap();
    assert!(detail["user"].is_null());
    // Solo il salvataggio dell'interno: altro dentro il modulo è negato.
    assert_eq!(
        admin
            .call(Op::ExtensionSaveLinked {
                save: Box::new(Op::ExtensionsList),
                number: "102".into(),
                user_id: None,
            })
            .await,
        denied()
    );
    service.shutdown().await;
}

/// Senza `Extensions: Scrittura` (e senza sessione di tenant) nessuna delle
/// operazioni del legame passa, e il tenant di un altro non si tocca.
#[tokio::test]
async fn extension_link_ops_need_extensions_write_and_stay_in_the_tenant() {
    let (_mongo, service) = seeded().await;
    let state = &service.state;
    add_extension(state, "acme", "101").await;
    let alice = add_user(state, "acme", "alice", Vec::new()).await;
    let (mut lister, _) = Client::connect(&service.socket).await;
    lister.login(Some("acme"), "lister", "password123").await;
    let (mut root, _) = Client::connect(&service.socket).await;
    root.login(None, "root", "password123").await;
    let (mut bob, _) = Client::connect(&service.socket).await;
    bob.login(Some("beta"), "bob", "password123").await;
    for client in [&mut lister, &mut root] {
        assert_eq!(client.call(Op::ExtensionLinkableUsers).await, denied());
        assert_eq!(
            client
                .call(Op::ExtensionLinkSet {
                    number: "101".into(),
                    user_id: Some(alice.clone()),
                })
                .await,
            denied()
        );
        assert_eq!(
            client
                .call(Op::ExtensionSaveLinked {
                    save: Box::new(Op::ExtensionSave {
                        input: Box::new(settings("101", "", "1", false)),
                    }),
                    number: "101".into(),
                    user_id: Some(alice.clone()),
                })
                .await,
            denied()
        );
    }
    // Un altro tenant non vede l'interno di acme.
    assert_eq!(
        bob.call(Op::ExtensionLinkSet {
            number: "101".into(),
            user_id: None,
        })
        .await,
        Err(ManageError::general(ui::NOT_FOUND))
    );
    let detail = {
        let (mut admin, _) = Client::connect(&service.socket).await;
        admin.login(Some("acme"), "admin", "password123").await;
        admin
            .call(Op::ExtensionGet {
                number: "101".into(),
            })
            .await
            .unwrap()
    };
    assert!(detail["user"].is_null());
    service.shutdown().await;
}

/// Nessuna operazione sui contatti personali: un nome sconosciuto riceve
/// l'errore di oggi (protocollo violato, la connessione si chiude).
#[tokio::test]
async fn personal_contacts_ops_do_not_exist_in_the_channel() {
    let (_mongo, service) = seeded().await;
    let (mut admin, _) = Client::connect(&service.socket).await;
    admin.login(Some("acme"), "admin", "password123").await;
    admin
        .writer
        .write_all(b"{\"Call\":{\"id\":7,\"op\":{\"PersonalContactsList\":{}}}}\n")
        .await
        .unwrap();
    assert!(matches!(admin.recv().await, ServerMsg::Bye { .. }));
    admin.expect_closed().await;
    // Una connessione nuova funziona.
    let (mut again, _) = Client::connect(&service.socket).await;
    again.login(Some("acme"), "admin", "password123").await;
    again.call(Op::ExtensionsList).await.unwrap();
    service.shutdown().await;
}

// --- Rubrica sui telefoni (Fase 3, pezzo 8, Task 7) -------------------------

pub(crate) fn directory_form(enabled: &str, lists: [&str; 3], max: &str) -> ui::DirectoryForm {
    ui::DirectoryForm {
        enabled: enabled.into(),
        extensions: lists[0].into(),
        shared: lists[1].into(),
        personal: lists[2].into(),
        max_entries: max.into(),
        refresh_min: "60".into(),
        outside_prefix: "0".into(),
    }
}

/// `directory_settings_get` e `directory_settings_set`: stesso servizio e
/// stessi testi del pannello (422 col campo), `Lettura` per leggere e
/// `Scrittura` per salvare; nessuna operazione personale nuova.
#[tokio::test]
async fn directory_settings_ops_use_the_shared_service() {
    use yggdrasil_ui::phones::{DIRECTORY_NO_LISTS, INVALID_DIRECTORY_MAX_ENTRIES};
    let (_mongo, service) = seeded().await;
    let state = &service.state;
    add_user(
        state,
        "acme",
        "gestore",
        vec![(Module::Phones, Level::Scrittura)],
    )
    .await;
    add_user(
        state,
        "acme",
        "lettore",
        vec![(Module::Phones, Level::Lettura)],
    )
    .await;
    add_user(
        state,
        "acme",
        "elenco",
        vec![(Module::Phones, Level::Elenco)],
    )
    .await;
    let connect = |user: &'static str| {
        let socket = service.socket.clone();
        async move {
            let (mut client, _) = Client::connect(&socket).await;
            let reply = client.login(Some("acme"), user, "password123").await;
            assert!(matches!(reply, ServerMsg::LoginOk { .. }), "{reply:?}");
            client
        }
    };
    let mut gestore = connect("gestore").await;
    let mut lettore = connect("lettore").await;
    let mut elenco = connect("elenco").await;

    for op in [
        Op::DirectorySettingsGet,
        Op::DirectorySettingsSet {
            settings: directory_form("true", ["true", "true", "false"], "1000"),
        },
    ] {
        assert!(!op.is_platform(), "{op:?}");
    }

    // Lettura: spenta per difetto, con i limiti di sempre.
    let off = lettore.call(Op::DirectorySettingsGet).await.unwrap();
    assert_eq!(off["enabled"], false, "{off}");
    assert_eq!(off["max_entries"], 1000);
    assert_eq!(off["url_masked"], true);
    assert_eq!(elenco.call(Op::DirectorySettingsGet).await, denied());

    // Scrittura negata a chi ha solo `Lettura`.
    assert_eq!(
        lettore
            .call(Op::DirectorySettingsSet {
                settings: directory_form("true", ["true", "true", "false"], "1000"),
            })
            .await,
        denied()
    );

    // Errori sul campo con i testi condivisi; nulla salvato.
    assert_eq!(
        gestore
            .call(Op::DirectorySettingsSet {
                settings: directory_form("true", ["true", "true", "false"], "20"),
            })
            .await,
        Err(ManageError::at(
            "max_entries",
            INVALID_DIRECTORY_MAX_ENTRIES
        ))
    );
    assert_eq!(
        gestore
            .call(Op::DirectorySettingsSet {
                settings: directory_form("true", ["false", "false", "false"], "1000"),
            })
            .await,
        Err(ManageError::at("enabled", DIRECTORY_NO_LISTS))
    );
    assert_eq!(
        gestore.call(Op::DirectorySettingsGet).await.unwrap()["enabled"],
        false
    );

    // Salvataggio: la risposta è la vista nuova, riletta uguale.
    let saved = gestore
        .call(Op::DirectorySettingsSet {
            settings: directory_form("true", ["true", "false", "true"], "500"),
        })
        .await
        .unwrap();
    assert_eq!(saved["enabled"], true, "{saved}");
    assert_eq!(saved["shared"], false);
    assert_eq!(saved["personal"], true);
    assert_eq!(saved["max_entries"], 500);
    assert_eq!(saved["outside_prefix"], "0");
    assert_eq!(saved["url_masked"], false);
    let again = lettore.call(Op::DirectorySettingsGet).await.unwrap();
    assert_eq!(again["max_entries"], 500);
    assert_eq!(again["url_masked"], true);

    // Nessuna operazione personale: un nome sconosciuto chiude la
    // connessione come oggi.
    gestore
        .writer
        .write_all(
            b"{\"Call\":{\"id\":9,\"op\":{\"op\":\"phone_directory_set\",\"enabled\":true}}}\n",
        )
        .await
        .unwrap();
    assert!(matches!(gestore.recv().await, ServerMsg::Bye { .. }));
    gestore.expect_closed().await;
    service.shutdown().await;
}

// --- Utenti, ruoli e cambio password (Fase 4, pezzo 1) ----------------------

async fn login_as(service: &Service, tenant: &str, username: &str) -> Client {
    let (mut client, _) = Client::connect(&service.socket).await;
    let login = client.login(Some(tenant), username, "password123").await;
    assert!(matches!(login, ServerMsg::LoginOk { .. }), "{login:?}");
    client
}

pub(crate) fn user_input(username: &str, password: &str, roles: &[&str]) -> UserInput {
    UserInput {
        username: username.to_string(),
        display_name: format!("Utente {username}"),
        email: String::new(),
        password: password.to_string(),
        roles: roles.iter().map(|role| role.to_string()).collect(),
    }
}

pub(crate) fn role_input(slug: &str, name: &str, grants: &[(&str, AccessLevel)]) -> RoleInput {
    RoleInput {
        slug: slug.to_string(),
        name: name.to_string(),
        description: String::new(),
        priority: 10,
        grants: grants
            .iter()
            .map(|(module, level)| GrantView {
                module: module.to_string(),
                level: *level,
            })
            .collect(),
    }
}

fn secret(value: &str) -> Secret {
    Secret(value.to_string())
}

fn usernames(view: &Value) -> Vec<String> {
    view["users"]
        .as_array()
        .unwrap()
        .iter()
        .map(|user| user["username"].as_str().unwrap().to_string())
        .collect()
}

fn row<'a>(view: &'a Value, username: &str) -> &'a Value {
    view["users"]
        .as_array()
        .unwrap()
        .iter()
        .find(|user| user["username"] == username)
        .unwrap_or_else(|| panic!("utente {username} assente: {view}"))
}

/// `Elenco` vede, `Scrittura` scrive; le regole del servizio tornano come
/// errori leggibili con i testi condivisi e, dove serve, il campo.
#[tokio::test]
async fn users_ops_follow_permissions() {
    let (_mongo, service) = seeded().await;
    let state = &service.state;
    add_user(
        state,
        "acme",
        "viewer",
        vec![(Module::Users, Level::Elenco)],
    )
    .await;
    let manager_id = add_user(
        state,
        "acme",
        "manager",
        vec![(Module::Users, Level::Scrittura)],
    )
    .await;

    // Senza il modulo: niente.
    let mut lister = login_as(&service, "acme", "lister").await;
    for op in [
        Op::UsersList {
            q: String::new(),
            after: String::new(),
        },
        Op::RolesList,
        Op::ModuleCatalog,
    ] {
        assert_eq!(lister.call(op).await, denied());
    }

    // `Elenco`: vede elenco, ruoli e catalogo, nient'altro.
    let mut viewer = login_as(&service, "acme", "viewer").await;
    let list = viewer
        .call(Op::UsersList {
            q: String::new(),
            after: String::new(),
        })
        .await
        .unwrap();
    assert_eq!(list["can_write"], false, "{list}");
    assert!(usernames(&list).contains(&"manager".to_string()), "{list}");
    assert_eq!(
        row(&list, "manager")["actions"],
        serde_json::json!({
            "edit": false, "toggle_active": false, "delete": false,
            "reset_password": false, "set_roles": false
        })
    );
    let filtered = viewer
        .call(Op::UsersList {
            q: "manag".to_string(),
            after: String::new(),
        })
        .await
        .unwrap();
    assert_eq!(usernames(&filtered), vec!["manager".to_string()]);
    let roles = viewer.call(Op::RolesList).await.unwrap();
    assert_eq!(roles["can_write"], false);
    let catalog = viewer.call(Op::ModuleCatalog).await.unwrap();
    assert_eq!(
        catalog.as_array().unwrap().len(),
        Module::ALL.len(),
        "{catalog}"
    );
    assert_eq!(
        viewer
            .call(Op::UserGet {
                id: manager_id.clone()
            })
            .await,
        denied()
    );
    assert_eq!(
        viewer
            .call(Op::UserCreate {
                input: user_input("nuovo", "", &[])
            })
            .await,
        denied()
    );
    assert_eq!(
        viewer
            .call(Op::RoleCreate {
                input: role_input("supporto", "Supporto", &[])
            })
            .await,
        denied()
    );

    // `Scrittura`: crea con la password generata, una sola volta.
    let mut manager = login_as(&service, "acme", "manager").await;
    let created = manager
        .call(Op::UserCreate {
            input: user_input("nuovo", "", &[]),
        })
        .await
        .unwrap();
    let generated = created["generated_password"].as_str().unwrap();
    assert_eq!(generated.chars().count(), 20, "{created}");
    assert_eq!(created["user"]["must_change_password"], true);
    let new_id = created["user"]["id"].as_str().unwrap().to_string();
    let again = manager
        .call(Op::UserGet { id: new_id.clone() })
        .await
        .unwrap();
    assert!(!again.to_string().contains(generated), "{again}");

    // Con la password scelta niente password generata.
    let chosen = manager
        .call(Op::UserCreate {
            input: user_input("scelta", "segreta-123", &[]),
        })
        .await
        .unwrap();
    assert!(chosen["generated_password"].is_null(), "{chosen}");
    let chosen_id = chosen["user"]["id"].as_str().unwrap().to_string();

    // Errori leggibili, sul campo.
    assert_eq!(
        manager
            .call(Op::UserCreate {
                input: user_input("nuovo", "", &[])
            })
            .await,
        Err(ManageError::at("username", text::DUPLICATE_USERNAME))
    );
    assert_eq!(
        manager
            .call(Op::UserCreate {
                input: user_input("A", "", &[])
            })
            .await,
        Err(ManageError::at("username", text::INVALID_USERNAME))
    );
    assert_eq!(
        manager
            .call(Op::UserCreate {
                input: user_input("debole", "corta", &[])
            })
            .await,
        Err(ManageError::at("password", text::WEAK_PASSWORD))
    );
    assert_eq!(
        manager
            .call(Op::UserCreate {
                input: UserInput {
                    display_name: String::new(),
                    ..user_input("senzanome", "", &[])
                }
            })
            .await,
        Err(ManageError::at("display_name", text::INVALID_DISPLAY_NAME))
    );
    assert_eq!(
        manager
            .call(Op::UserCreate {
                input: UserInput {
                    email: "non-una-email".to_string(),
                    ..user_input("conemail", "", &[])
                }
            })
            .await,
        Err(ManageError::at("email", text::INVALID_USER_EMAIL))
    );
    assert_eq!(
        manager
            .call(Op::UserCreate {
                input: user_input("conruolo", "", &["inesistente"])
            })
            .await,
        Err(ManageError::at("roles", text::UNKNOWN_ROLE))
    );

    // Un ruolo sopra i propri livelli non si concede; se stessi, mai.
    assert_eq!(
        manager
            .call(Op::UserSetRoles {
                id: new_id.clone(),
                roles: vec!["ruolo-admin".to_string()]
            })
            .await,
        Err(ManageError::general(text::FORBIDDEN))
    );
    assert_eq!(
        manager
            .call(Op::UserUpdate {
                id: manager_id.clone(),
                input: UserUpdateInput {
                    display_name: "Manager".to_string(),
                    email: String::new(),
                    active: false,
                }
            })
            .await,
        Err(ManageError::general(text::FORBIDDEN))
    );
    assert_eq!(
        manager
            .call(Op::UserDelete {
                id: manager_id.clone()
            })
            .await,
        Err(ManageError::general(text::FORBIDDEN))
    );
    assert_eq!(
        manager
            .call(Op::UserResetPassword {
                id: manager_id.clone(),
                password: secret("")
            })
            .await,
        Err(ManageError::general(text::FORBIDDEN))
    );

    // Le azioni mostrate sono quelle che il servizio accetta.
    let list = manager
        .call(Op::UsersList {
            q: String::new(),
            after: String::new(),
        })
        .await
        .unwrap();
    assert_eq!(list["can_write"], true);
    assert_eq!(list["self_id"], manager_id.as_str());
    let all_on = serde_json::json!({
        "edit": true, "toggle_active": true, "delete": true,
        "reset_password": true, "set_roles": true
    });
    let all_off = serde_json::json!({
        "edit": false, "toggle_active": false, "delete": false,
        "reset_password": false, "set_roles": false
    });
    assert_eq!(row(&list, "nuovo")["actions"], all_on);
    assert_eq!(row(&list, "admin")["actions"], all_off, "{list}");
    assert_eq!(row(&list, "manager")["actions"]["delete"], false);
    let choice = |slug: &str| -> Value {
        list["roles"]
            .as_array()
            .unwrap()
            .iter()
            .find(|role| role["slug"] == slug)
            .unwrap()
            .clone()
    };
    assert_eq!(choice("ruolo-admin")["assignable"], false);
    assert_eq!(choice("ruolo-viewer")["assignable"], true);

    // Modifica, disattivazione, password, ruoli, cancellazione.
    let updated = manager
        .call(Op::UserUpdate {
            id: new_id.clone(),
            input: UserUpdateInput {
                display_name: "Nuovo Nome".to_string(),
                email: "nuovo@example.com".to_string(),
                active: false,
            },
        })
        .await
        .unwrap();
    assert_eq!(updated["display_name"], "Nuovo Nome");
    assert_eq!(updated["active"], false);
    let reset = manager
        .call(Op::UserResetPassword {
            id: new_id.clone(),
            password: secret(""),
        })
        .await
        .unwrap();
    assert_eq!(
        reset["generated_password"]
            .as_str()
            .unwrap()
            .chars()
            .count(),
        20
    );
    let reset_chosen = manager
        .call(Op::UserResetPassword {
            id: new_id.clone(),
            password: secret("un-altra-pass"),
        })
        .await
        .unwrap();
    assert!(reset_chosen["generated_password"].is_null());
    assert_eq!(
        manager
            .call(Op::UserResetPassword {
                id: new_id.clone(),
                password: secret("corta")
            })
            .await,
        Err(ManageError::at("password", text::WEAK_PASSWORD))
    );
    let with_role = manager
        .call(Op::UserSetRoles {
            id: chosen_id.clone(),
            roles: vec!["ruolo-viewer".to_string()],
        })
        .await
        .unwrap();
    assert_eq!(with_role["roles"], serde_json::json!(["ruolo-viewer"]));

    // Ruoli: creazione, doppioni, livelli sopra i propri, uso, eliminazione.
    let role = manager
        .call(Op::RoleCreate {
            input: role_input("supporto", "Supporto", &[("Users", AccessLevel::Elenco)]),
        })
        .await
        .unwrap();
    assert_eq!(role["slug"], "supporto");
    assert_eq!(role["editable"], true);
    assert_eq!(
        manager
            .call(Op::RoleCreate {
                input: role_input("supporto", "Altro", &[])
            })
            .await,
        Err(ManageError::at("slug", text::DUPLICATE_ROLE_SLUG))
    );
    assert_eq!(
        manager
            .call(Op::RoleCreate {
                input: role_input("altro-ruolo", "Supporto", &[])
            })
            .await,
        Err(ManageError::at("name", text::DUPLICATE_ROLE_NAME))
    );
    assert_eq!(
        manager
            .call(Op::RoleCreate {
                input: role_input(
                    "troppo",
                    "Troppo",
                    &[("Extensions", AccessLevel::Scrittura)]
                )
            })
            .await,
        Err(ManageError::general(text::FORBIDDEN))
    );
    assert_eq!(
        manager
            .call(Op::RoleCreate {
                input: role_input("Sbagliato!", "Sbagliato", &[])
            })
            .await,
        Err(ManageError::at("slug", text::INVALID_ROLE_SLUG))
    );
    let updated_role = manager
        .call(Op::RoleUpdate {
            input: RoleInput {
                description: "Assistenza".to_string(),
                ..role_input(
                    "supporto",
                    "Supporto clienti",
                    &[("Users", AccessLevel::Lettura)],
                )
            },
        })
        .await
        .unwrap();
    assert_eq!(updated_role["name"], "Supporto clienti");
    manager
        .call(Op::UserSetRoles {
            id: chosen_id.clone(),
            roles: vec!["supporto".to_string()],
        })
        .await
        .unwrap();
    assert_eq!(
        manager
            .call(Op::RoleDelete {
                slug: "supporto".to_string()
            })
            .await,
        Err(ManageError::with_params(
            None,
            text::ROLE_IN_USE,
            &["scelta"]
        ))
    );
    manager
        .call(Op::UserSetRoles {
            id: chosen_id.clone(),
            roles: Vec::new(),
        })
        .await
        .unwrap();
    manager
        .call(Op::RoleDelete {
            slug: "supporto".to_string(),
        })
        .await
        .unwrap();
    assert_eq!(
        manager
            .call(Op::RoleGet {
                slug: "supporto".to_string()
            })
            .await,
        Err(ManageError::general(text::ROLE_NOT_FOUND))
    );
    manager
        .call(Op::UserDelete { id: new_id.clone() })
        .await
        .unwrap();
    assert_eq!(
        manager.call(Op::UserGet { id: new_id }).await,
        Err(ManageError::general(text::USER_NOT_FOUND))
    );
    service.shutdown().await;
}

/// Con la password temporanea (sessione limitata) l'unica operazione ammessa
/// è il cambio della password; dopo, la stessa connessione lavora.
#[tokio::test]
async fn must_change_password_only_allows_change() {
    let (_mongo, service) = seeded().await;
    let state = &service.state;
    let user_id = add_user(
        state,
        "acme",
        "temporanea",
        vec![
            (Module::Users, Level::Scrittura),
            (Module::Extensions, Level::Elenco),
        ],
    )
    .await;
    let db = state.mongo.tenant(&TenantSlug::parse("acme").unwrap());
    db.collection::<mongodb::bson::Document>("users")
        .update_one(
            mongodb::bson::doc! { "_id": &user_id },
            mongodb::bson::doc! { "$set": { "must_change_password": true } },
        )
        .await
        .unwrap();

    let (mut client, _) = Client::connect(&service.socket).await;
    match client
        .login(Some("acme"), "temporanea", "password123")
        .await
    {
        ServerMsg::LoginOk {
            identity:
                Identity::Tenant {
                    must_change_password,
                    ..
                },
        } => assert!(must_change_password),
        other => panic!("{other:?}"),
    }
    let required = || Err(ManageError::general(text::PASSWORD_CHANGE_REQUIRED));
    for op in [
        Op::ExtensionsList,
        Op::UsersList {
            q: String::new(),
            after: String::new(),
        },
        Op::RolesList,
        Op::ModuleCatalog,
        Op::UserCreate {
            input: user_input("nuovo", "", &[]),
        },
        Op::TenantSystemStatus,
    ] {
        assert_eq!(client.call(op).await, required());
    }

    // Il cambio: errori leggibili, sempre limitata.
    assert_eq!(
        client
            .call(Op::PasswordChange {
                current_password: secret("sbagliata"),
                new_password: secret("nuova-password"),
            })
            .await,
        Err(ManageError::at(
            "current_password",
            text::WRONG_CURRENT_PASSWORD
        ))
    );
    assert_eq!(
        client
            .call(Op::PasswordChange {
                current_password: secret("password123"),
                new_password: secret("password123"),
            })
            .await,
        Err(ManageError::at("new_password", text::SAME_PASSWORD))
    );
    assert_eq!(
        client
            .call(Op::PasswordChange {
                current_password: secret("password123"),
                new_password: secret("corta"),
            })
            .await,
        Err(ManageError::at("new_password", text::WEAK_PASSWORD))
    );
    assert_eq!(client.call(Op::RolesList).await, required());

    client
        .call(Op::PasswordChange {
            current_password: secret("password123"),
            new_password: secret("nuova-password"),
        })
        .await
        .unwrap();
    client.call(Op::RolesList).await.unwrap();
    client.call(Op::ExtensionsList).await.unwrap();

    // Il nuovo accesso: password nuova, nessun obbligo.
    let (mut other, _) = Client::connect(&service.socket).await;
    assert!(matches!(
        other.login(Some("acme"), "temporanea", "password123").await,
        ServerMsg::LoginFailed { .. }
    ));
    match other
        .login(Some("acme"), "temporanea", "nuova-password")
        .await
    {
        ServerMsg::LoginOk {
            identity:
                Identity::Tenant {
                    must_change_password,
                    ..
                },
        } => assert!(!must_change_password),
        other => panic!("{other:?}"),
    }
    service.shutdown().await;
}

/// Le operazioni sugli utenti dei tenant sono della piattaforma e quelle del
/// tenant non valgono per la piattaforma; la piattaforma crea, assegna
/// qualunque ruolo e reimposta, e lascia il segno nei due registri.
#[tokio::test]
async fn platform_user_ops_need_platform_session() {
    let (_mongo, service) = seeded().await;
    let state = &service.state;
    add_user(
        state,
        "acme",
        "capo",
        vec![(Module::Users, Level::Scrittura)],
    )
    .await;

    let list_acme = || Op::PlatformTenantUsersList {
        slug: "acme".to_string(),
    };
    let mut tenant = login_as(&service, "acme", "capo").await;
    assert_eq!(tenant.call(list_acme()).await, denied());
    assert_eq!(
        tenant
            .call(Op::PlatformTenantUserCreate {
                slug: "acme".to_string(),
                input: user_input("dalcentro", "", &[]),
            })
            .await,
        denied()
    );

    let (mut platform, _) = Client::connect(&service.socket).await;
    let login = platform.login(None, "root", "password123").await;
    assert!(matches!(login, ServerMsg::LoginOk { .. }), "{login:?}");
    for op in [
        Op::UsersList {
            q: String::new(),
            after: String::new(),
        },
        Op::RolesList,
        Op::ModuleCatalog,
        Op::UserCreate {
            input: user_input("dalcentro", "", &[]),
        },
        Op::PasswordChange {
            current_password: secret("password123"),
            new_password: secret("nuova-password"),
        },
    ] {
        assert_eq!(platform.call(op).await, denied());
    }

    let view = platform.call(list_acme()).await.unwrap();
    assert_eq!(view["tenant"], "acme");
    assert!(usernames(&view).contains(&"capo".to_string()), "{view}");
    let capo_row = row(&view, "capo");
    assert_eq!(capo_row["actions"]["reset_password"], true);
    assert_eq!(capo_row["actions"]["set_roles"], true);
    assert_eq!(capo_row["actions"]["delete"], false);
    assert_eq!(capo_row["actions"]["toggle_active"], false);
    assert_eq!(capo_row["actions"]["edit"], false);
    assert!(
        view["roles"]
            .as_array()
            .unwrap()
            .iter()
            .all(|role| role["assignable"] == true),
        "{view}"
    );
    assert_eq!(
        platform
            .call(Op::PlatformTenantUsersList {
                slug: "inesistente".to_string()
            })
            .await,
        Err(ManageError::general(text::TENANT_NOT_FOUND))
    );

    // Qualunque ruolo, anche sopra quelli di chi gestisce il tenant.
    let created = platform
        .call(Op::PlatformTenantUserCreate {
            slug: "acme".to_string(),
            input: user_input("dalcentro", "", &["ruolo-admin"]),
        })
        .await
        .unwrap();
    assert_eq!(
        created["generated_password"]
            .as_str()
            .unwrap()
            .chars()
            .count(),
        20
    );
    assert_eq!(created["user"]["roles"], serde_json::json!(["ruolo-admin"]));
    let id = created["user"]["id"].as_str().unwrap().to_string();
    assert_eq!(
        platform
            .call(Op::PlatformTenantUserCreate {
                slug: "acme".to_string(),
                input: user_input("dalcentro", "", &[]),
            })
            .await,
        Err(ManageError::at("username", text::DUPLICATE_USERNAME))
    );
    let roles = platform
        .call(Op::PlatformTenantUserSetRoles {
            slug: "acme".to_string(),
            id: id.clone(),
            roles: Vec::new(),
        })
        .await
        .unwrap();
    assert_eq!(roles["roles"], serde_json::json!([]));
    let reset = platform
        .call(Op::PlatformTenantUserResetPassword {
            slug: "acme".to_string(),
            id: id.clone(),
            password: secret("scelta-dal-centro"),
        })
        .await
        .unwrap();
    assert!(reset["generated_password"].is_null(), "{reset}");
    assert_eq!(
        platform
            .call(Op::PlatformTenantUserSetRoles {
                slug: "acme".to_string(),
                id: "inesistente".to_string(),
                roles: Vec::new(),
            })
            .await,
        Err(ManageError::general(text::USER_NOT_FOUND))
    );

    // L'utente creato entra con la password scelta, da cambiare.
    let (mut created_client, _) = Client::connect(&service.socket).await;
    match created_client
        .login(Some("acme"), "dalcentro", "scelta-dal-centro")
        .await
    {
        ServerMsg::LoginOk {
            identity:
                Identity::Tenant {
                    must_change_password,
                    ..
                },
        } => assert!(must_change_password),
        other => panic!("{other:?}"),
    }

    // Registro della piattaforma: soggetto `<slug>/<utente>`, senza password.
    let entries = yggdrasil_server::services::platform_audit::list(&state.mongo.control())
        .await
        .unwrap();
    let actions: Vec<&str> = entries.iter().map(|entry| entry.action.as_str()).collect();
    assert!(actions.contains(&"tenant_user.create"), "{actions:?}");
    assert!(actions.contains(&"tenant_user.roles"), "{actions:?}");
    assert!(
        actions.contains(&"tenant_user.password_reset"),
        "{actions:?}"
    );
    assert!(
        entries
            .iter()
            .any(|entry| entry.subject == "acme/dalcentro"),
        "{entries:?}"
    );
    assert!(
        !format!("{entries:?}").contains("scelta-dal-centro"),
        "{entries:?}"
    );
    service.shutdown().await;
}

/// Un utente disattivato non apre una sessione della TUI (stessa risposta
/// delle credenziali errate) e non tiene quella già aperta.
#[tokio::test]
async fn disabled_user_cannot_open_or_keep_a_tui_session() {
    let (_mongo, service) = seeded().await;
    let state = &service.state;
    let user_id = add_user(state, "acme", "sospeso", all_write()).await;

    let mut open = login_as(&service, "acme", "sospeso").await;
    open.call(Op::ExtensionsList).await.unwrap();
    // Disattivato senza passare dal servizio: la sessione resta nel database.
    let db = state.mongo.tenant(&TenantSlug::parse("acme").unwrap());
    db.collection::<mongodb::bson::Document>("users")
        .update_one(
            mongodb::bson::doc! { "_id": &user_id },
            mongodb::bson::doc! { "$set": { "active": false } },
        )
        .await
        .unwrap();
    assert_eq!(open.call(Op::ExtensionsList).await, missing());

    let invalid = ServerMsg::LoginFailed {
        message: ui::INVALID_CREDENTIALS.to_string(),
    };
    let (mut fresh, _) = Client::connect(&service.socket).await;
    assert_eq!(
        fresh.login(Some("acme"), "sospeso", "password123").await,
        invalid
    );
    assert_eq!(
        fresh.login(Some("acme"), "sospeso", "sbagliata").await,
        invalid
    );
    service.shutdown().await;
}

// --- Applicazioni e loro token (Fase 4, pezzo 2) ----------------------------

pub(crate) fn app_input(name: &str, grants: &[(Module, AccessLevel)]) -> ui::ApplicationInput {
    ui::ApplicationInput {
        name: name.to_string(),
        description: String::new(),
        grants: grants
            .iter()
            .map(|(module, level)| GrantView {
                module: format!("{module:?}"),
                level: *level,
            })
            .collect(),
    }
}

pub(crate) fn token_input(label: &str, expires_on: &str) -> ui::TokenInput {
    ui::TokenInput {
        label: label.to_string(),
        expires_on: expires_on.to_string(),
    }
}

fn app_names(view: &Value) -> Vec<String> {
    view["applications"]
        .as_array()
        .unwrap()
        .iter()
        .map(|app| app["name"].as_str().unwrap().to_string())
        .collect()
}

fn list_all() -> Op {
    Op::ApplicationsList {
        q: String::new(),
        after: String::new(),
    }
}

/// Utenti di `acme` per le applicazioni: `appviewer` con `Applications:
/// Elenco`, `appmanager` con `Applications: Scrittura`, `Extensions:
/// Scrittura` e `Cdr: Lettura`.
async fn add_application_users(state: &AppState) {
    add_user(
        state,
        "acme",
        "appviewer",
        vec![(Module::Applications, Level::Elenco)],
    )
    .await;
    add_user(
        state,
        "acme",
        "appmanager",
        vec![
            (Module::Applications, Level::Scrittura),
            (Module::Extensions, Level::Scrittura),
            (Module::Cdr, Level::Lettura),
        ],
    )
    .await;
}

/// `Elenco` vede, `Scrittura` scrive; le regole del servizio delle
/// applicazioni tornano come errori leggibili con i testi condivisi e il
/// campo, uguali a quelli del pannello.
#[tokio::test]
async fn applications_ops_follow_permissions() {
    use yggdrasil_ui::applications as texts;
    let (_mongo, service) = seeded().await;
    add_application_users(&service.state).await;

    // Senza il modulo: niente.
    let mut lister = login_as(&service, "acme", "lister").await;
    assert_eq!(lister.call(list_all()).await, denied());

    // `Scrittura`: crea, con i permessi entro i propri.
    let mut manager = login_as(&service, "acme", "appmanager").await;
    let created = manager
        .call(Op::ApplicationCreate {
            input: app_input("crm", &[(Module::Extensions, AccessLevel::Scrittura)]),
        })
        .await
        .unwrap();
    assert_eq!(created["name"], "crm", "{created}");
    assert_eq!(created["active"], true, "{created}");
    assert_eq!(created["can_act"], true, "{created}");
    let id = created["id"].as_str().unwrap().to_string();

    // Regole del servizio come errori leggibili.
    let cases = [
        (
            app_input("crm", &[]),
            ManageError::at("name", texts::DUPLICATE_NAME),
        ),
        (
            app_input("  ", &[]),
            ManageError::at("name", texts::INVALID_NAME),
        ),
        (
            app_input(&"x".repeat(61), &[]),
            ManageError::at("name", texts::INVALID_NAME),
        ),
        (
            app_input("utenti", &[(Module::Users, AccessLevel::Elenco)]),
            ManageError::at("grants", texts::INVALID_GRANTS),
        ),
        (
            app_input("app", &[(Module::Applications, AccessLevel::Elenco)]),
            ManageError::at("grants", texts::INVALID_GRANTS),
        ),
        (
            app_input("sopra", &[(Module::Cdr, AccessLevel::Scrittura)]),
            ManageError::general(texts::FORBIDDEN),
        ),
    ];
    for (input, expected) in cases {
        assert_eq!(
            manager.call(Op::ApplicationCreate { input }).await,
            Err(expected)
        );
    }

    // `Elenco`: vede l'elenco senza poter scrivere, né aprire la scheda.
    let mut viewer = login_as(&service, "acme", "appviewer").await;
    let list = viewer.call(list_all()).await.unwrap();
    assert_eq!(list["can_write"], false, "{list}");
    assert_eq!(app_names(&list), vec!["crm".to_string()]);
    assert_eq!(list["applications"][0]["can_act"], false, "{list}");
    let modules: Vec<&str> = list["modules"]
        .as_array()
        .unwrap()
        .iter()
        .map(|module| module["module"].as_str().unwrap())
        .collect();
    assert!(!modules.contains(&"Users"), "{list}");
    assert!(!modules.contains(&"Applications"), "{list}");
    assert!(!modules.contains(&"PersonalTokens"), "{list}");
    assert!(!modules.contains(&"WebCti"), "{list}");
    assert_eq!(modules.len(), Module::ALL.len() - 4, "{list}");
    for op in [
        Op::ApplicationGet { id: id.clone() },
        Op::ApplicationCreate {
            input: app_input("altra", &[]),
        },
        Op::ApplicationUpdate {
            id: id.clone(),
            input: ui::ApplicationUpdateInput {
                name: "crm".to_string(),
                active: false,
                ..ui::ApplicationUpdateInput::default()
            },
        },
        Op::ApplicationDelete { id: id.clone() },
        Op::ApplicationTokenCreate {
            id: id.clone(),
            input: token_input("", ""),
        },
        Op::ApplicationTokenRevoke {
            id: id.clone(),
            token_id: "0123456789abcdef".to_string(),
        },
    ] {
        assert_eq!(viewer.call(op).await, denied());
    }

    // Ricerca, modifica e sospensione.
    let list = manager
        .call(Op::ApplicationsList {
            q: "nessuna".to_string(),
            after: String::new(),
        })
        .await
        .unwrap();
    assert!(app_names(&list).is_empty(), "{list}");
    let list = manager.call(list_all()).await.unwrap();
    assert_eq!(list["can_write"], true, "{list}");
    let extensions = list["modules"]
        .as_array()
        .unwrap()
        .iter()
        .find(|module| module["module"] == "Extensions")
        .unwrap();
    assert_eq!(extensions["max_level"], "Scrittura", "{list}");
    let updated = manager
        .call(Op::ApplicationUpdate {
            id: id.clone(),
            input: ui::ApplicationUpdateInput {
                name: "crm esterno".to_string(),
                description: "Il CRM".to_string(),
                grants: vec![GrantView {
                    module: "Cdr".to_string(),
                    level: AccessLevel::Lettura,
                }],
                active: false,
            },
        })
        .await
        .unwrap();
    assert_eq!(updated["application"]["name"], "crm esterno", "{updated}");
    assert_eq!(updated["application"]["active"], false, "{updated}");
    let detail = manager
        .call(Op::ApplicationGet { id: id.clone() })
        .await
        .unwrap();
    assert_eq!(detail["application"]["description"], "Il CRM", "{detail}");
    assert_eq!(detail["tokens"], serde_json::json!([]), "{detail}");

    // Token: al più 5 attivi; il sesto è il limite dei token.
    for n in 0..5 {
        manager
            .call(Op::ApplicationTokenCreate {
                id: id.clone(),
                input: token_input(&format!("t{n}"), ""),
            })
            .await
            .unwrap();
    }
    assert_eq!(
        manager
            .call(Op::ApplicationTokenCreate {
                id: id.clone(),
                input: token_input("sesto", ""),
            })
            .await,
        Err(ManageError::general(texts::LIMIT_TOKENS))
    );
    assert_eq!(
        manager
            .call(Op::ApplicationTokenCreate {
                id: id.clone(),
                input: token_input(&"e".repeat(61), ""),
            })
            .await,
        Err(ManageError::at("label", texts::INVALID_LABEL))
    );
    assert_eq!(
        manager
            .call(Op::ApplicationTokenRevoke {
                id: id.clone(),
                token_id: "0123456789abcdef".to_string(),
            })
            .await,
        Err(ManageError::general(texts::TOKEN_NOT_FOUND))
    );

    // Un altro tenant non la vede, nemmeno con il suo id.
    add_user(
        &service.state,
        "beta",
        "betamanager",
        vec![(Module::Applications, Level::Scrittura)],
    )
    .await;
    let mut other = login_as(&service, "beta", "betamanager").await;
    assert!(app_names(&other.call(list_all()).await.unwrap()).is_empty());
    assert_eq!(
        other.call(Op::ApplicationGet { id: id.clone() }).await,
        Err(ManageError::general(texts::APPLICATION_NOT_FOUND))
    );

    // Eliminazione: poi la scheda non c'è più.
    assert_eq!(
        manager.call(Op::ApplicationDelete { id: id.clone() }).await,
        Ok(Value::Null)
    );
    assert_eq!(
        manager.call(Op::ApplicationGet { id }).await,
        Err(ManageError::general(texts::APPLICATION_NOT_FOUND))
    );
    service.shutdown().await;
}

/// Il valore di un token esce solo nella risposta della creazione: mai
/// nella scheda, nell'elenco o nella revoca; una scadenza passata è
/// rifiutata sul suo campo.
#[tokio::test]
async fn token_value_only_on_create() {
    use yggdrasil_ui::applications as texts;
    let (_mongo, service) = seeded().await;
    add_application_users(&service.state).await;
    let mut manager = login_as(&service, "acme", "appmanager").await;
    let created = manager
        .call(Op::ApplicationCreate {
            input: app_input("crm", &[(Module::Cdr, AccessLevel::Lettura)]),
        })
        .await
        .unwrap();
    let id = created["id"].as_str().unwrap().to_string();

    assert_eq!(
        manager
            .call(Op::ApplicationTokenCreate {
                id: id.clone(),
                input: token_input("", "2000-01-01"),
            })
            .await,
        Err(ManageError::at("expires_at", texts::INVALID_EXPIRES))
    );

    let token = manager
        .call(Op::ApplicationTokenCreate {
            id: id.clone(),
            input: token_input("produzione", ""),
        })
        .await
        .unwrap();
    let value = token["value"].as_str().unwrap().to_string();
    let prefix = token["token"]["prefix"].as_str().unwrap().to_string();
    let token_id = token["token"]["id"].as_str().unwrap().to_string();
    assert!(prefix.starts_with("yggt_acme_"), "{prefix}");
    assert!(value.starts_with(&format!("{prefix}_")), "{prefix}");
    let secret = value.rsplit('_').next().unwrap().to_string();
    assert_eq!(secret.len(), 43);
    assert_eq!(token["token"]["label"], "produzione");
    assert_eq!(token["token"]["state"], "active");

    let replies = [
        manager
            .call(Op::ApplicationGet { id: id.clone() })
            .await
            .unwrap(),
        manager.call(list_all()).await.unwrap(),
        manager
            .call(Op::ApplicationTokenRevoke {
                id: id.clone(),
                token_id: token_id.clone(),
            })
            .await
            .unwrap(),
        manager
            .call(Op::ApplicationGet { id: id.clone() })
            .await
            .unwrap(),
    ];
    for reply in &replies {
        let text = reply.to_string();
        assert!(!text.contains(&secret), "{text}");
    }
    // La scheda mostra il token dal prefisso, senza il segreto.
    assert_eq!(replies[0]["tokens"][0]["prefix"], prefix.as_str());
    assert_eq!(replies[2], Value::Null);
    assert_eq!(
        replies[3]["tokens"][0]["state"], "revoked",
        "{}",
        replies[3]
    );
    // La revoca di un token già revocato non è un errore.
    assert_eq!(
        manager
            .call(Op::ApplicationTokenRevoke { id, token_id })
            .await,
        Ok(Value::Null)
    );
    service.shutdown().await;
}

// --- Presenza (Fase 4, pezzo 6) ---------------------------------------------

/// Una `Op` per ogni server function della presenza, con il suo modulo e
/// livello.
fn presence_cases() -> Vec<(Op, Module, Level)> {
    vec![
        (Op::PresenceList, Module::Presence, Level::Elenco),
        (
            Op::PresenceGet {
                number: "101".into(),
            },
            Module::Presence,
            Level::Lettura,
        ),
        (
            Op::PresenceSetDnd {
                number: "101".into(),
                dnd: true,
            },
            Module::Presence,
            Level::Scrittura,
        ),
        (
            Op::PresenceSetStatus {
                number: "101".into(),
                status: "away".into(),
            },
            Module::Presence,
            Level::Scrittura,
        ),
    ]
}

#[test]
fn presence_ops_are_the_web_functions_with_their_permissions() {
    use yggdrasil_server::ui_auth::{UI_SERVER_FNS, UiAccess};
    for (op, module, level) in presence_cases() {
        let path = format!("/api/{}", op.name());
        let function = UI_SERVER_FNS
            .iter()
            .find(|function| function.path == path)
            .unwrap_or_else(|| panic!("nessuna server function {path}"));
        match function.access {
            UiAccess::Tenant(required) => {
                assert_eq!((required.module, required.level), (module, level), "{path}");
            }
            other => panic!("{path}: accesso {other:?}"),
        }
        assert!(!op.is_platform(), "{path}");
    }
}

/// Non disturbare di Asterisk in memoria: la chiave e l'origine di ogni
/// richiesta a `ygg-dnd`.
#[derive(Default)]
struct DndMemory {
    keys: std::sync::Mutex<std::collections::BTreeMap<String, String>>,
    sources: std::sync::Mutex<Vec<String>>,
}

impl yggdrasil_server::services::astdb::AstDb for DndMemory {
    fn get<'a>(
        &'a self,
        family: &'a str,
        key: &'a str,
    ) -> yggdrasil_server::services::astdb::AstDbFuture<'a, Option<String>> {
        Box::pin(async move {
            Ok(self
                .keys
                .lock()
                .unwrap()
                .get(&format!("{family}/{key}"))
                .cloned())
        })
    }

    fn put<'a>(
        &'a self,
        family: &'a str,
        key: &'a str,
        value: &'a str,
    ) -> yggdrasil_server::services::astdb::AstDbFuture<'a, ()> {
        Box::pin(async move {
            self.keys
                .lock()
                .unwrap()
                .insert(format!("{family}/{key}"), value.to_string());
            Ok(())
        })
    }

    fn del<'a>(
        &'a self,
        family: &'a str,
        key: &'a str,
    ) -> yggdrasil_server::services::astdb::AstDbFuture<'a, bool> {
        Box::pin(async move {
            Ok(self
                .keys
                .lock()
                .unwrap()
                .remove(&format!("{family}/{key}"))
                .is_some())
        })
    }

    fn del_if<'a>(
        &'a self,
        family: &'a str,
        key: &'a str,
        _expected: &'a str,
    ) -> yggdrasil_server::services::astdb::AstDbFuture<'a, bool> {
        self.del(family, key)
    }

    fn tree<'a>(
        &'a self,
        _family: &'a str,
    ) -> yggdrasil_server::services::astdb::AstDbFuture<'a, Vec<(String, String)>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    fn dnd<'a>(
        &'a self,
        slug: &'a str,
        extension: &'a str,
        op: yggdrasil_server::services::astdb::DndOp,
        source: &'a str,
    ) -> yggdrasil_server::services::astdb::AstDbFuture<
        'a,
        yggdrasil_server::services::astdb::DndReply,
    > {
        Box::pin(async move {
            let key = format!("ygg/{slug}/dnd/{extension}");
            let mut keys = self.keys.lock().unwrap();
            // `clear` (creazione e cancellazione di un interno) toglie la
            // chiave e non conta fra le origini dei cambi.
            if matches!(op, yggdrasil_server::services::astdb::DndOp::Clear) {
                let prev = keys.remove(&key).as_deref() == Some("1");
                return Ok(yggdrasil_server::services::astdb::DndReply {
                    req: "tui-clear".to_string(),
                    dnd: false,
                    prev,
                });
            }
            let mut sources = self.sources.lock().unwrap();
            sources.push(source.to_string());
            let prev = keys.get(&key).map(String::as_str) == Some("1");
            let dnd = matches!(op, yggdrasil_server::services::astdb::DndOp::On);
            keys.insert(key, if dnd { "1" } else { "0" }.to_string());
            Ok(yggdrasil_server::services::astdb::DndReply {
                req: format!("tui-{}", sources.len()),
                dnd,
                prev,
            })
        })
    }
}

/// Dalla TUI la presenza passa dalle stesse funzioni della web, con i
/// permessi `Presence` e l'origine `tui`.
#[tokio::test]
async fn presence_ops_keep_permissions_and_source() {
    let mongo = common::start().await;
    let ctx = yggdrasil_db::MongoContext::connect(&mongo.uri)
        .await
        .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let config_dir = dir.path().join("asterisk-etc");
    std::fs::create_dir_all(&config_dir).unwrap();
    let (mut state, control) = state_with(ctx, config_dir);
    let astdb = std::sync::Arc::new(DndMemory::default());
    let backend: std::sync::Arc<dyn yggdrasil_server::services::astdb::AstDb> = astdb.clone();
    state.hotdesk = yggdrasil_server::services::astdb::HotDesk::new(Some(backend));
    let service = start_with_state(dir, state, control, ServiceMode::Normal).await;
    let state = &service.state;
    add_tenant(state, "acme", TenantStatus::Active).await;
    add_extension(state, "acme", "101").await;
    let user_id = add_user(
        state,
        "acme",
        "capo",
        vec![
            (Module::Extensions, Level::Lettura),
            (Module::Presence, Level::Scrittura),
        ],
    )
    .await;
    add_user(
        state,
        "acme",
        "lettore",
        vec![
            (Module::Extensions, Level::Lettura),
            (Module::Presence, Level::Lettura),
        ],
    )
    .await;
    add_user(
        state,
        "acme",
        "senza",
        vec![(Module::Extensions, Level::Scrittura)],
    )
    .await;
    let (mut writer, _) = Client::connect(&service.socket).await;
    writer.login(Some("acme"), "capo", "password123").await;
    let (mut reader, _) = Client::connect(&service.socket).await;
    reader.login(Some("acme"), "lettore", "password123").await;
    let (mut none, _) = Client::connect(&service.socket).await;
    none.login(Some("acme"), "senza", "password123").await;

    // Scrittura: il non disturbare con origine `tui`, poi lo stato.
    let view = writer
        .call(Op::PresenceSetDnd {
            number: "101".into(),
            dnd: true,
        })
        .await
        .unwrap();
    assert_eq!(view["dnd"], true);
    assert_eq!(view["dnd_source"], "tui");
    assert_eq!(*astdb.sources.lock().unwrap(), vec!["tui"]);
    let view = writer
        .call(Op::PresenceSetStatus {
            number: "101".into(),
            status: "break".into(),
        })
        .await
        .unwrap();
    assert_eq!(view["status"], "break");
    let slug = TenantSlug::parse("acme").unwrap();
    let entries: Vec<(String, String)> =
        yggdrasil_server::services::audit::list(&state.mongo.tenant(&slug))
            .await
            .unwrap()
            .into_iter()
            .filter(|entry| entry.action.starts_with("presence."))
            .map(|entry| (entry.user, entry.action))
            .collect();
    assert_eq!(
        entries.len(),
        2,
        "un audit per cambio, con l'utente: {entries:?}"
    );
    assert!(entries.iter().all(|(user, _)| *user == user_id));

    // Lettura: elenco e dettaglio, nessuna scrittura.
    let rows = reader.call(Op::PresenceList).await.unwrap();
    assert_eq!(rows[0]["extension"], "101");
    assert_eq!(rows[0]["dnd"], true);
    let view = reader
        .call(Op::PresenceGet {
            number: "101".into(),
        })
        .await
        .unwrap();
    assert_eq!(view["status"], "break");
    for op in [
        Op::PresenceSetDnd {
            number: "101".into(),
            dnd: false,
        },
        Op::PresenceSetStatus {
            number: "101".into(),
            status: "away".into(),
        },
    ] {
        assert_eq!(reader.call(op).await, denied());
    }
    // Senza `Presence` nulla, nemmeno l'elenco.
    for (op, _, _) in presence_cases() {
        assert_eq!(none.call(op).await, denied());
    }
    assert_eq!(astdb.sources.lock().unwrap().len(), 1);
    service.shutdown().await;
}

// --- Webhook (Fase 4, pezzo 9) ----------------------------------------------

pub(crate) fn webhook_input(url: &str) -> ui::WebhookInput {
    ui::WebhookInput {
        url: url.to_string(),
        description: String::new(),
        events: vec!["*".to_string()],
    }
}

/// Destinatario locale su 127.0.0.1: 200, o 500 se `ok` è spento.
#[derive(Clone)]
pub(crate) struct WebhookSink {
    hits: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    pub(crate) ok: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

pub(crate) async fn webhook_sink() -> (std::net::SocketAddr, WebhookSink) {
    use std::sync::atomic::Ordering;
    let sink = WebhookSink {
        hits: Default::default(),
        ok: std::sync::Arc::new(true.into()),
    };
    let app = axum::Router::new()
        .fallback(
            |axum::extract::State(sink): axum::extract::State<WebhookSink>| async move {
                sink.hits.fetch_add(1, Ordering::SeqCst);
                if sink.ok.load(Ordering::SeqCst) {
                    axum::http::StatusCode::OK
                } else {
                    axum::http::StatusCode::INTERNAL_SERVER_ERROR
                }
            },
        )
        .with_state(sink.clone());
    let listener = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
        .await
        .unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    (addr, sink)
}

/// Una `Op` per ogni operazione dei webhook del tenant, con il livello che
/// la guardia chiede (`Applications`).
fn webhook_cases(app: &str, webhook: &str, delivery: &str) -> Vec<(Op, Level)> {
    let (app_id, webhook_id, delivery_id) =
        (app.to_string(), webhook.to_string(), delivery.to_string());
    vec![
        (
            Op::WebhooksList {
                app_id: app_id.clone(),
            },
            Level::Lettura,
        ),
        (
            Op::WebhookGet {
                app_id: app_id.clone(),
                webhook_id: webhook_id.clone(),
            },
            Level::Lettura,
        ),
        (
            Op::WebhookDeliveries {
                app_id: app_id.clone(),
                webhook_id: webhook_id.clone(),
                status: String::new(),
                after: String::new(),
            },
            Level::Lettura,
        ),
        (
            Op::WebhookDelivery {
                app_id: app_id.clone(),
                webhook_id: webhook_id.clone(),
                delivery_id: delivery_id.clone(),
            },
            Level::Lettura,
        ),
        (
            Op::WebhookCreate {
                app_id: app_id.clone(),
                input: webhook_input("https://crm.example.com/altro"),
            },
            Level::Scrittura,
        ),
        (
            Op::WebhookUpdate {
                app_id: app_id.clone(),
                webhook_id: webhook_id.clone(),
                input: ui::WebhookUpdateInput {
                    url: "https://crm.example.com/altro".to_string(),
                    events: vec!["*".to_string()],
                    ..ui::WebhookUpdateInput::default()
                },
            },
            Level::Scrittura,
        ),
        (
            Op::WebhookRotateSecret {
                app_id: app_id.clone(),
                webhook_id: webhook_id.clone(),
                keep_previous: false,
            },
            Level::Scrittura,
        ),
        (
            Op::WebhookPing {
                app_id: app_id.clone(),
                webhook_id: webhook_id.clone(),
            },
            Level::Scrittura,
        ),
        (
            Op::WebhookDeliveryRetry {
                app_id: app_id.clone(),
                webhook_id: webhook_id.clone(),
                delivery_id,
            },
            Level::Scrittura,
        ),
        (Op::WebhookDelete { app_id, webhook_id }, Level::Scrittura),
    ]
}

/// Le operazioni dei webhook passano dalla guardia del pannello: senza
/// `Applications: Lettura` (anche con `Elenco`) e per le scritture senza
/// `Scrittura` rispondono con il testo di «accesso negato»; il segreto
/// compare solo nelle risposte di creazione e rotazione, l'URL intero solo
/// nella scheda.
#[tokio::test]
async fn webhook_ops_follow_permissions_and_secret_only_in_create_and_rotate() {
    use std::sync::atomic::Ordering;
    let (_mongo, service) = seeded().await;
    add_application_users(&service.state).await;
    add_user(
        &service.state,
        "acme",
        "appreader",
        vec![(Module::Applications, Level::Lettura)],
    )
    .await;
    let mut manager = login_as(&service, "acme", "appmanager").await;
    let app = manager
        .call(Op::ApplicationCreate {
            input: app_input("crm", &[(Module::Extensions, AccessLevel::Scrittura)]),
        })
        .await
        .unwrap();
    let app_id = app["id"].as_str().unwrap().to_string();

    // Senza il modulo o con `Elenco`: ogni operazione è negata.
    let cases = webhook_cases(&app_id, "w", "d");
    for user in ["lister", "appviewer"] {
        let mut client = login_as(&service, "acme", user).await;
        for (op, _) in &cases {
            assert_eq!(client.call(op.clone()).await, denied(), "{user}: {op:?}");
        }
    }

    // Creazione: il segreto esce qui, una volta.
    let (addr, sink) = webhook_sink().await;
    service
        .state
        .services
        .webhooks()
        .set_policy(DestinationPolicy {
            allow_loopback: true,
            lookup: Some(std::sync::Arc::new(|host: &str| {
                (host == "ricevitore.test")
                    .then(|| vec![std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST)])
            })),
            ..Default::default()
        });
    let (mut root, _) = Client::connect(&service.socket).await;
    let login = root.login(None, "root", "password123").await;
    assert!(matches!(login, ServerMsg::LoginOk { .. }), "{login:?}");
    root.call(Op::PlatformWebhookNetworksSet {
        networks: vec![ui::WebhookNetworkRow {
            network: "10.0.0.0/8".to_string(),
            tenants: None,
        }],
    })
    .await
    .unwrap();
    let url = format!(
        "http://ricevitore.test:{}/hooks/pbx?k=querysegreta",
        addr.port()
    );
    let url = url.as_str();
    let created = manager
        .call(Op::WebhookCreate {
            app_id: app_id.clone(),
            input: webhook_input(url),
        })
        .await
        .unwrap();
    let secret = created["secret"].as_str().unwrap().to_string();
    assert!(secret.starts_with("whsec_"), "{created}");
    let webhook_id = created["webhook"]["id"].as_str().unwrap().to_string();
    assert!(!created.to_string().contains("querysegreta"), "{created}");

    // `Lettura`: legge tutto, scrive niente.
    let mut reader = login_as(&service, "acme", "appreader").await;
    for (op, level) in webhook_cases(&app_id, &webhook_id, "d") {
        if level == Level::Scrittura {
            assert_eq!(reader.call(op.clone()).await, denied(), "{op:?}");
        }
    }
    let list = reader
        .call(Op::WebhooksList {
            app_id: app_id.clone(),
        })
        .await
        .unwrap();
    assert_eq!(list["can_act"], false, "{list}");
    assert_eq!(list["webhooks"][0]["id"], webhook_id.as_str(), "{list}");
    assert!(!list.to_string().contains("querysegreta"), "{list}");
    assert!(!list["choices"].as_array().unwrap().is_empty(), "{list}");
    let detail = reader
        .call(Op::WebhookGet {
            app_id: app_id.clone(),
            webhook_id: webhook_id.clone(),
        })
        .await
        .unwrap();
    assert_eq!(detail["url"], url, "{detail}");
    assert_eq!(detail["enabled"], true, "{detail}");

    // Rotazione: un segreto nuovo; il precedente resta 24 ore se si chiede.
    let rotated = manager
        .call(Op::WebhookRotateSecret {
            app_id: app_id.clone(),
            webhook_id: webhook_id.clone(),
            keep_previous: true,
        })
        .await
        .unwrap();
    let second = rotated["secret"].as_str().unwrap().to_string();
    assert!(
        second.starts_with("whsec_") && second != secret,
        "{rotated}"
    );

    // Le altre risposte non hanno mai un segreto.
    let updated = manager
        .call(Op::WebhookUpdate {
            app_id: app_id.clone(),
            webhook_id: webhook_id.clone(),
            input: ui::WebhookUpdateInput {
                url: url.to_string(),
                description: "Il CRM".to_string(),
                events: vec!["*".to_string()],
                enabled: Some(false),
            },
        })
        .await
        .unwrap();
    assert_eq!(updated["enabled"], false, "{updated}");
    let replies = [
        updated,
        manager
            .call(Op::WebhooksList {
                app_id: app_id.clone(),
            })
            .await
            .unwrap(),
        manager
            .call(Op::WebhookGet {
                app_id: app_id.clone(),
                webhook_id: webhook_id.clone(),
            })
            .await
            .unwrap(),
        manager
            .call(Op::WebhookDeliveries {
                app_id: app_id.clone(),
                webhook_id: webhook_id.clone(),
                status: String::new(),
                after: String::new(),
            })
            .await
            .unwrap(),
    ];
    assert!(replies[2]["previous_secret_expires_at"].is_i64());
    for reply in &replies {
        let text = reply.to_string();
        assert!(!text.contains(&secret) && !text.contains(&second), "{text}");
        assert!(!text.contains("whsec_"), "{text}");
    }
    assert_eq!(replies[3]["items"], serde_json::json!([]));

    // Un filtro sconosciuto e una consegna che non c'è: testi nostri.
    assert!(
        manager
            .call(Op::WebhookDeliveries {
                app_id: app_id.clone(),
                webhook_id: webhook_id.clone(),
                status: "boh".to_string(),
                after: String::new(),
            })
            .await
            .is_err()
    );
    let missing_delivery = manager
        .call(Op::WebhookDelivery {
            app_id: app_id.clone(),
            webhook_id: webhook_id.clone(),
            delivery_id: "00000000-0000-4000-8000-000000000000".to_string(),
        })
        .await
        .unwrap_err();
    assert_eq!(
        missing_delivery.message,
        yggdrasil_ui::webhooks::DELIVERY_NOT_FOUND
    );

    // Prova verso il destinatario locale (politica dei test): 200, poi 500.
    // Anche a webhook spento; il corpo della prova è sempre visibile.
    let ping = |status_ok: bool| {
        sink.ok.store(status_ok, Ordering::SeqCst);
        Op::WebhookPing {
            app_id: app_id.clone(),
            webhook_id: webhook_id.clone(),
        }
    };
    let delivered = manager.call(ping(true)).await.unwrap();
    assert_eq!(sink.hits.load(Ordering::SeqCst), 1);
    assert_eq!(delivered["row"]["kind"], "ping", "{delivered}");
    assert_eq!(delivered["row"]["status"], "delivered", "{delivered}");
    assert_eq!(delivered["row"]["last_status_code"], 200, "{delivered}");
    assert_eq!(delivered["payload_hidden"], false, "{delivered}");
    assert!(!delivered.to_string().contains("whsec_"), "{delivered}");
    let mut failed_ids = Vec::new();
    for _ in 0..2 {
        let failed = manager.call(ping(false)).await.unwrap();
        assert_eq!(failed["row"]["status"], "failed", "{failed}");
        assert_eq!(failed["row"]["last_status_code"], 500, "{failed}");
        assert_eq!(failed["row"]["last_error"], "http_status", "{failed}");
        assert_eq!(failed["can_retry"], true, "{failed}");
        failed_ids.push(failed["row"]["id"].as_str().unwrap().to_string());
    }
    assert_eq!(sink.hits.load(Ordering::SeqCst), 3);
    let retry = |delivery_id: &String| Op::WebhookDeliveryRetry {
        app_id: app_id.clone(),
        webhook_id: webhook_id.clone(),
        delivery_id: delivery_id.clone(),
    };
    let update = |enabled: bool| Op::WebhookUpdate {
        app_id: app_id.clone(),
        webhook_id: webhook_id.clone(),
        input: ui::WebhookUpdateInput {
            url: url.to_string(),
            description: "Il CRM".to_string(),
            events: vec!["*".to_string()],
            enabled: Some(enabled),
        },
    };
    // Spento: il nuovo tentativo si rifiuta e la consegna resta fallita.
    assert_eq!(
        manager.call(retry(&failed_ids[1])).await,
        Err(ManageError::general(
            yggdrasil_ui::webhooks::RETRY_WEBHOOK_OFF
        ))
    );
    // Acceso: la consegna torna in coda, e la risposta lo dice.
    manager.call(update(true)).await.unwrap();
    let queued = manager.call(retry(&failed_ids[0])).await.unwrap();
    assert_eq!(queued["row"]["status"], "pending", "{queued}");
    assert_eq!(queued["row"]["id"], failed_ids[0].as_str(), "{queued}");
    assert_eq!(queued["can_retry"], false, "{queued}");
    let logged = manager
        .call(Op::WebhookDelivery {
            app_id: app_id.clone(),
            webhook_id: webhook_id.clone(),
            delivery_id: failed_ids[1].clone(),
        })
        .await
        .unwrap();
    assert_eq!(logged["row"]["status"], "failed", "{logged}");

    // Eliminazione; poi il webhook non c'è più.
    assert_eq!(
        manager
            .call(Op::WebhookDelete {
                app_id: app_id.clone(),
                webhook_id: webhook_id.clone(),
            })
            .await,
        Ok(Value::Null)
    );
    let gone = manager
        .call(Op::WebhookGet { app_id, webhook_id })
        .await
        .unwrap_err();
    assert_eq!(gone.message, yggdrasil_ui::webhooks::WEBHOOK_NOT_FOUND);
    service.shutdown().await;
}

/// Le reti interne dei webhook sono della piattaforma: un tenant è negato,
/// la piattaforma legge e sostituisce l'elenco intero.
#[tokio::test]
async fn webhook_networks_ops_are_platform_only() {
    let (_mongo, service) = seeded().await;
    let networks = vec![ui::WebhookNetworkRow {
        network: "10.20.0.0/16".to_string(),
        tenants: Some(vec!["acme".to_string()]),
    }];
    let ops = [
        Op::PlatformWebhookNetworksGet,
        Op::PlatformWebhookNetworksSet {
            networks: networks.clone(),
        },
    ];
    let mut admin = login_as(&service, "acme", "admin").await;
    for op in &ops {
        assert!(op.is_platform());
        assert_eq!(admin.call(op.clone()).await, denied(), "{op:?}");
    }
    let (mut root, _) = Client::connect(&service.socket).await;
    let login = root.login(None, "root", "password123").await;
    assert!(matches!(login, ServerMsg::LoginOk { .. }), "{login:?}");
    assert_eq!(
        root.call(Op::PlatformWebhookNetworksGet).await,
        Ok(serde_json::json!([]))
    );
    let saved = root
        .call(Op::PlatformWebhookNetworksSet { networks })
        .await
        .unwrap();
    assert_eq!(
        saved,
        serde_json::json!([{"network": "10.20.0.0/16", "tenants": ["acme"]}])
    );
    assert_eq!(root.call(Op::PlatformWebhookNetworksGet).await, Ok(saved));
    // Un tenant sconosciuto: errore sul campo con il testo nostro.
    let error = root
        .call(Op::PlatformWebhookNetworksSet {
            networks: vec![ui::WebhookNetworkRow {
                network: "10.30.0.0/16".to_string(),
                tenants: Some(vec!["nessuno".to_string()]),
            }],
        })
        .await
        .unwrap_err();
    assert_eq!(error.field.as_deref(), Some("networks"), "{error:?}");
    service.shutdown().await;
}

/// La lista dei database degli script è della piattaforma (pezzo 6, §27):
/// un tenant è negato, la piattaforma legge e sostituisce l'elenco intero,
/// e un rifiuto arriva sul campo con il testo nostro.
#[tokio::test]
async fn tui_script_db_networks_ops() {
    use yggdrasil_wire::security::ScriptDbNetworkRow;
    let (_mongo, service) = seeded().await;
    yggdrasil_server::scripts::db::own_mongo::set(&service.state.scripts, Vec::new());
    let networks = vec![ScriptDbNetworkRow {
        network: "127.0.0.1/32".to_string(),
        ports: vec![3306],
        tenants: Some(vec!["acme".to_string()]),
    }];
    let ops = [
        Op::ScriptDbNetworksGet,
        Op::ScriptDbNetworksSet {
            networks: networks.clone(),
        },
    ];
    let mut admin = login_as(&service, "acme", "admin").await;
    for op in &ops {
        assert!(op.is_platform());
        assert_eq!(admin.call(op.clone()).await, denied(), "{op:?}");
    }
    let (mut root, _) = Client::connect(&service.socket).await;
    let login = root.login(None, "root", "password123").await;
    assert!(matches!(login, ServerMsg::LoginOk { .. }), "{login:?}");
    assert_eq!(
        root.call(Op::ScriptDbNetworksGet).await,
        Ok(serde_json::json!([]))
    );
    let saved = root
        .call(Op::ScriptDbNetworksSet { networks })
        .await
        .unwrap();
    assert_eq!(
        saved,
        serde_json::json!([{"network": "127.0.0.1/32", "ports": [3306], "tenants": ["acme"]}])
    );
    assert_eq!(root.call(Op::ScriptDbNetworksGet).await, Ok(saved));
    // Una rete pubblica: errore sul campo con il testo nostro.
    let error = root
        .call(Op::ScriptDbNetworksSet {
            networks: vec![ScriptDbNetworkRow {
                network: "8.8.8.0/24".to_string(),
                ports: vec![5432],
                tenants: None,
            }],
        })
        .await
        .unwrap_err();
    assert_eq!(error.field.as_deref(), Some("networks"), "{error:?}");
    assert_eq!(
        error.message,
        yggdrasil_ui::webhooks::DB_NETWORK_CLASS_TEMPLATE.replacen("{}", "8.8.8.0/24", 1),
        "{error:?}"
    );
    service.shutdown().await;
}

// --- Token personali (Fase 4, pezzo 10) --------------------------------------

pub(crate) fn my_token_input(label: &str) -> ui::NewPersonalTokenInput {
    ui::NewPersonalTokenInput {
        label: label.to_string(),
        days: 30,
        all_permissions: true,
        grants: Vec::new(),
        me_access: true,
    }
}

/// «I miei token» sono di ogni utente del tenant e sempre del proprietario
/// della sessione; il valore esce solo dalla creazione; quelli
/// dell'amministratore seguono `Users` e rifiutano col testo del pannello.
#[tokio::test]
async fn personal_token_ops_follow_the_panel_rules() {
    let (_mongo, service) = seeded().await;
    let owner_id = add_user(
        &service.state,
        "acme",
        "tokener",
        vec![
            (Module::PersonalTokens, Level::Scrittura),
            (Module::Cdr, Level::Lettura),
        ],
    )
    .await;
    add_user(
        &service.state,
        "acme",
        "tokenadmin",
        vec![
            (Module::Users, Level::Scrittura),
            (Module::PersonalTokens, Level::Scrittura),
            (Module::Cdr, Level::Lettura),
        ],
    )
    .await;

    // Senza `Users: Elenco`: le operazioni dell'amministratore sono
    // rifiutate (come la guardia della pagina), le «mie» no.
    let mut lister = login_as(&service, "acme", "lister").await;
    let list = Op::PersonalTokensList {
        user_id: String::new(),
        status: String::new(),
        after: String::new(),
    };
    assert_eq!(lister.call(list.clone()).await, denied());
    assert_eq!(
        lister
            .call(Op::PersonalTokenGet {
                id: "0123456789abcdef".to_string()
            })
            .await,
        denied()
    );
    assert_eq!(
        lister
            .call(Op::PersonalTokenRevoke {
                id: "0123456789abcdef".to_string()
            })
            .await,
        denied()
    );
    let mine = lister
        .call(Op::MyTokensList {
            after: String::new(),
        })
        .await
        .unwrap();
    assert_eq!(mine["items"], serde_json::json!([]), "{mine}");
    assert_eq!(mine["can_create"], false, "{mine}");
    // Senza `PersonalTokens: Scrittura` non si crea.
    assert!(
        lister
            .call(Op::MyTokenCreate {
                input: my_token_input("no")
            })
            .await
            .is_err()
    );

    // Il proprietario crea: il valore c'è solo qui.
    let mut owner = login_as(&service, "acme", "tokener").await;
    let created = owner
        .call(Op::MyTokenCreate {
            input: my_token_input("cron"),
        })
        .await
        .unwrap();
    let value = created["value"].as_str().unwrap().to_string();
    assert!(value.starts_with("yggp_acme_"), "{created}");
    let id = created["token"]["id"].as_str().unwrap().to_string();
    assert_eq!(created["token"]["user_id"], owner_id.as_str());
    let others = [
        owner
            .call(Op::MyTokensList {
                after: String::new(),
            })
            .await
            .unwrap(),
        owner.call(Op::MyTokenGet { id: id.clone() }).await.unwrap(),
    ];
    for reply in &others {
        let text = reply.to_string();
        assert!(!text.contains("\"value\":"), "{text}");
        assert!(!text.contains(&value), "{text}");
    }
    assert_eq!(others[0]["items"][0]["id"], id.as_str());
    assert_eq!(others[0]["can_create"], true);

    // Il token di un altro utente, per le «mie», è inesistente.
    let mut admin = login_as(&service, "acme", "tokenadmin").await;
    let foreign = admin.call(Op::MyTokenGet { id: id.clone() }).await;
    assert!(foreign.is_err(), "{foreign:?}");
    assert!(
        admin
            .call(Op::MyTokenRevoke { id: id.clone() })
            .await
            .is_err()
    );

    // L'amministratore lo vede (filtro per utente e stato), senza valore.
    let listed = admin
        .call(Op::PersonalTokensList {
            user_id: owner_id.clone(),
            status: "active".to_string(),
            after: String::new(),
        })
        .await
        .unwrap();
    assert_eq!(listed["items"][0]["id"], id.as_str(), "{listed}");
    assert_eq!(listed["items"][0]["can_revoke"], true, "{listed}");
    assert!(!listed.to_string().contains(&value));
    let detail = admin
        .call(Op::PersonalTokenGet { id: id.clone() })
        .await
        .unwrap();
    assert_eq!(detail["usable"], true, "{detail}");
    assert_eq!(
        admin.call(Op::PersonalTokenRevoke { id: id.clone() }).await,
        Ok(Value::Null)
    );
    let after = owner.call(Op::MyTokenGet { id }).await.unwrap();
    assert_eq!(after["row"]["status"], "revoked", "{after}");
    service.shutdown().await;
}

/// Servizio con il portafoglio credenziali con la sua chiave: tenant
/// `acme` con le migrazioni del portafoglio, `writer` (`Vault: Scrittura`)
/// e `lister` (`Vault: Elenco`).
async fn seeded_with_vault() -> (common::TestMongo, Service) {
    let mongo = common::start().await;
    let ctx = yggdrasil_db::MongoContext::connect(&mongo.uri)
        .await
        .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let config_dir = dir.path().join("asterisk-etc");
    std::fs::create_dir_all(&config_dir).unwrap();
    let (mut state, control) = state_with(ctx, config_dir);
    state.vault = yggdrasil_vault::Vault::load(&dir.path().join("vault-data")).unwrap();
    let service = start_with_state(dir, state, control, ServiceMode::Normal).await;
    let state = &service.state;
    add_tenant(state, "acme", TenantStatus::Active).await;
    yggdrasil_db::apply_pending(
        &state.mongo.tenant(&TenantSlug::parse("acme").unwrap()),
        &yggdrasil_vault::VAULT_MIGRATIONS,
    )
    .await
    .unwrap();
    add_user(
        state,
        "acme",
        "writer",
        vec![(Module::Vault, Level::Scrittura)],
    )
    .await;
    add_user(
        state,
        "acme",
        "lister",
        vec![(Module::Vault, Level::Elenco)],
    )
    .await;
    (mongo, service)
}

fn secret_input(name: &str, value: &str) -> ui::NewSecretInput {
    ui::NewSecretInput {
        name: name.to_string(),
        description: String::new(),
        kind: "token".to_string(),
        username: String::new(),
        value: value.to_string(),
    }
}

/// Il valore di una credenziale esce da nessuna risposta del canale (né di
/// creazione, né di elenco, scheda, modifica, sostituzione, né degli errori
/// di validazione), e le scritture seguono i livelli di `Vault`.
#[tokio::test]
async fn tui_vault_never_returns_value() {
    const MARKER: &str = "marcatore-tui-UNO-ABCDEF123456";
    const MARKER_2: &str = "marcatore-tui-DUE-ZYXWVU654321";
    let (_mongo, service) = seeded_with_vault().await;
    let mut writer = login_as(&service, "acme", "writer").await;
    let mut replies: Vec<String> = Vec::new();
    let mut keep = |reply: &Result<Value, ManageError>| {
        replies.push(format!("{reply:?}"));
    };

    let created = writer
        .call(Op::VaultSecretCreate {
            input: secret_input("crm", MARKER),
        })
        .await;
    keep(&created);
    let created = created.unwrap();
    assert_eq!(created["value_set"], true, "{created}");
    assert_eq!(created["name"], "crm");
    let id = created["id"].as_str().unwrap().to_string();

    // Nome doppio, valore troppo lungo con il marcatore dentro, tipo ignoto.
    let duplicate = writer
        .call(Op::VaultSecretCreate {
            input: secret_input("crm", MARKER),
        })
        .await;
    keep(&duplicate);
    assert!(duplicate.is_err());
    let long = format!("{MARKER}{}", "x".repeat(8193));
    let too_long = writer
        .call(Op::VaultSecretCreate {
            input: secret_input("lungo", &long),
        })
        .await;
    keep(&too_long);
    assert!(too_long.is_err());

    for reply in [
        writer
            .call(Op::VaultSecretsList {
                after: String::new(),
            })
            .await,
        writer.call(Op::VaultSecretGet { id: id.clone() }).await,
        writer
            .call(Op::VaultSecretUpdate {
                id: id.clone(),
                input: ui::SecretUpdateInput {
                    name: "crm".to_string(),
                    description: "Chiave del CRM".to_string(),
                    username: String::new(),
                },
            })
            .await,
        writer
            .call(Op::VaultSecretSetValue {
                id: id.clone(),
                value: Secret(MARKER_2.to_string()),
            })
            .await,
        writer.call(Op::VaultSecretGet { id: id.clone() }).await,
    ] {
        keep(&reply);
        reply.unwrap();
    }
    let detail = writer
        .call(Op::VaultSecretGet { id: id.clone() })
        .await
        .unwrap();
    assert_eq!(detail["row"]["decryptable"], true, "{detail}");
    assert_eq!(detail["row"]["value_hint"], "4321", "{detail}");

    for text in &replies {
        for marker in [
            MARKER,
            MARKER_2,
            "ABCDEF123456",
            "ZYXWVU654321",
            "x".repeat(40).as_str(),
        ] {
            assert!(!text.contains(marker), "{marker} in {text}");
        }
    }
    assert!(!replies.iter().any(|text| text.contains("\"value\":")));

    // Solo `Elenco`: elenco sì, scheda e scritture no.
    let mut lister = login_as(&service, "acme", "lister").await;
    let list = lister
        .call(Op::VaultSecretsList {
            after: String::new(),
        })
        .await
        .unwrap();
    assert_eq!(list["items"][0]["name"], "crm", "{list}");
    assert_eq!(list["can_write"], false, "{list}");
    assert_eq!(
        lister.call(Op::VaultSecretGet { id: id.clone() }).await,
        denied()
    );
    for op in [
        Op::VaultSecretCreate {
            input: secret_input("altro", MARKER),
        },
        Op::VaultSecretSetValue {
            id: id.clone(),
            value: Secret(MARKER.to_string()),
        },
        Op::VaultSecretDelete { id: id.clone() },
    ] {
        assert_eq!(lister.call(op).await, denied());
    }

    // Elimina e id sconosciuto.
    writer
        .call(Op::VaultSecretDelete { id: id.clone() })
        .await
        .unwrap();
    assert!(writer.call(Op::VaultSecretGet { id }).await.is_err());
    service.shutdown().await;
}

/// Servizio con gli attuatori e il portafoglio: tenant `acme` con le
/// migrazioni del portafoglio, i riferimenti ai segreti degli attuatori e
/// quattro utenti: `nobody` (solo `Vault: Elenco`), `lister`
/// (`Actuators: Elenco`), `reader` (`Actuators: Lettura`) e `writer`
/// (`Actuators` e `Vault: Scrittura`).
async fn seeded_with_actuators() -> (common::TestMongo, Service) {
    let mongo = common::start().await;
    let ctx = yggdrasil_db::MongoContext::connect(&mongo.uri)
        .await
        .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let config_dir = dir.path().join("asterisk-etc");
    std::fs::create_dir_all(&config_dir).unwrap();
    let (mut state, control) = state_with(ctx, config_dir);
    state.vault = yggdrasil_vault::Vault::load(&dir.path().join("vault-data")).unwrap();
    let state = state.with_secret_references(std::sync::Arc::new(
        yggdrasil_server::services::FlowSecretReferences,
    ));
    let service = start_with_state(dir, state, control, ServiceMode::Normal).await;
    let state = &service.state;
    add_tenant(state, "acme", TenantStatus::Active).await;
    yggdrasil_db::apply_pending(
        &state.mongo.tenant(&TenantSlug::parse("acme").unwrap()),
        &yggdrasil_vault::VAULT_MIGRATIONS,
    )
    .await
    .unwrap();
    for (name, grants) in [
        ("nobody", vec![(Module::Vault, Level::Elenco)]),
        ("lister", vec![(Module::Actuators, Level::Elenco)]),
        ("reader", vec![(Module::Actuators, Level::Lettura)]),
        (
            "writer",
            vec![
                (Module::Actuators, Level::Scrittura),
                (Module::Vault, Level::Scrittura),
            ],
        ),
        (
            "vlister",
            vec![
                (Module::Actuators, Level::Scrittura),
                (Module::Vault, Level::Elenco),
            ],
        ),
        (
            "auditor",
            vec![
                (Module::Actuators, Level::Lettura),
                (Module::PersonalData, Level::Lettura),
            ],
        ),
    ] {
        add_user(state, "acme", name, grants).await;
    }
    (mongo, service)
}

fn actuator_ops() -> Vec<Op> {
    vec![
        Op::ActuatorsList {
            after: String::new(),
        },
        Op::ActuatorGet { id: "600".into() },
        Op::ActuatorCreate {
            number: "600".into(),
            name: "Cancello".into(),
            description: String::new(),
        },
        Op::ActuatorUpdate {
            id: "600".into(),
            patch: Default::default(),
        },
        Op::ActuatorDelete { id: "600".into() },
        Op::ActuatorRunsList {
            id: "600".into(),
            after: String::new(),
            outcome: String::new(),
        },
        Op::ActuatorRunGet {
            id: "600".into(),
            run_id: "0".into(),
        },
    ]
}

/// Ogni operazione degli attuatori chiede il suo livello di `Actuators`: chi
/// non ha il modulo non fa nulla, `Elenco` legge solo l'elenco.
#[tokio::test]
async fn tui_actuators_requires_module() {
    let (_mongo, service) = seeded_with_actuators().await;
    let mut nobody = login_as(&service, "acme", "nobody").await;
    for op in actuator_ops() {
        assert_eq!(nobody.call(op.clone()).await, denied(), "{op:?}");
    }
    let mut lister = login_as(&service, "acme", "lister").await;
    let list = lister
        .call(Op::ActuatorsList {
            after: String::new(),
        })
        .await
        .unwrap();
    assert_eq!(list["items"], serde_json::json!([]), "{list}");
    assert_eq!(list["can_write"], false, "{list}");
    for op in actuator_ops().into_iter().skip(1) {
        assert_eq!(lister.call(op.clone()).await, denied(), "{op:?}");
    }
    // Con `Lettura` le letture partono (l'attuatore non c'è), le scritture no.
    let mut reader = login_as(&service, "acme", "reader").await;
    for op in [
        Op::ActuatorCreate {
            number: "600".into(),
            name: "Cancello".into(),
            description: String::new(),
        },
        Op::ActuatorUpdate {
            id: "600".into(),
            patch: Default::default(),
        },
        Op::ActuatorDelete { id: "600".into() },
    ] {
        assert_eq!(reader.call(op.clone()).await, denied(), "{op:?}");
    }
    assert_ne!(
        reader.call(Op::ActuatorGet { id: "600".into() }).await,
        denied()
    );
    service.shutdown().await;
}

/// Creazione, scheda, modifica dei passi (con le righe del 422 per
/// percorso), registro e cancellazione; una credenziale usata da un
/// attuatore non si cancella e la risposta elenca chi la usa.
#[tokio::test]
async fn tui_actuators_rows() {
    use yggdrasil_wire::actuators::ActuatorPatchInput;
    use yggdrasil_wire::flow::{AuthMode, HttpAuth, HttpMethod, HttpStep, Step, WaitStep};
    let (_mongo, service) = seeded_with_actuators().await;
    let mut writer = login_as(&service, "acme", "writer").await;

    let created = writer
        .call(Op::ActuatorCreate {
            number: "600".into(),
            name: "Cancello".into(),
            description: "Apre il cancello".into(),
        })
        .await
        .unwrap();
    assert_eq!(created["number"], "600", "{created}");
    assert_eq!(created["enabled"], true, "{created}");
    let id = created["id"].as_str().unwrap().to_string();
    // Numero doppio.
    assert!(
        writer
            .call(Op::ActuatorCreate {
                number: "600".into(),
                name: "Altro".into(),
                description: String::new(),
            })
            .await
            .is_err()
    );

    let list = writer
        .call(Op::ActuatorsList {
            after: String::new(),
        })
        .await
        .unwrap();
    assert_eq!(list["items"][0]["name"], "Cancello", "{list}");
    assert_eq!(list["items"][0]["steps_count"], 1, "{list}");
    assert_eq!(list["can_write"], true, "{list}");
    let view = writer
        .call(Op::ActuatorGet { id: id.clone() })
        .await
        .unwrap();
    assert_eq!(
        view["detail"]["steps"],
        serde_json::json!([{"type": "hangup"}]),
        "{view}"
    );
    assert_eq!(view["can_write"], true, "{view}");
    // Anche con il numero al posto dell'id.
    assert_eq!(
        writer
            .call(Op::ActuatorGet { id: "600".into() })
            .await
            .unwrap()["detail"]["id"],
        id
    );

    // Un passo non valido: righe col percorso, nulla cambia.
    let rows = writer
        .call(Op::ActuatorUpdate {
            id: id.clone(),
            patch: ActuatorPatchInput {
                steps: Some(vec![Step::Wait(WaitStep { seconds: 0 })]),
                ..ActuatorPatchInput::default()
            },
        })
        .await
        .unwrap();
    let rows = rows.as_array().unwrap();
    assert!(!rows.is_empty());
    assert!(
        rows[0]["path"].as_str().unwrap().starts_with("steps.0"),
        "{rows:?}"
    );
    let view = writer
        .call(Op::ActuatorGet { id: id.clone() })
        .await
        .unwrap();
    assert_eq!(
        view["detail"]["steps"],
        serde_json::json!([{"type": "hangup"}])
    );

    // Una credenziale nel portafoglio e un passo che la usa.
    let secret = writer
        .call(Op::VaultSecretCreate {
            input: secret_input("crm", "marcatore-attuatori-ABCDEF123456"),
        })
        .await
        .unwrap();
    let secret_id = secret["id"].as_str().unwrap().to_string();
    let http = Step::Http(HttpStep {
        method: HttpMethod::Get,
        url: "https://cancello.example/apri".to_string(),
        headers: Vec::new(),
        auth: Some(HttpAuth {
            secret_id: secret_id.clone(),
            mode: AuthMode::Bearer,
            header_name: None,
            param: None,
        }),
        body: None,
        timeout_s: None,
        any_status: false,
        status_var: None,
        extract: Vec::new(),
        on_error: Vec::new(),
    });
    // Con `Vault: Elenco` ma senza `Vault: Scrittura` i passi con una
    // credenziale non si salvano (Ruling P6): 403 col testo del pannello.
    let mut vlister = login_as(&service, "acme", "vlister").await;
    let error = vlister
        .call(Op::ActuatorUpdate {
            id: id.clone(),
            patch: ActuatorPatchInput {
                steps: Some(vec![http.clone(), Step::Hangup]),
                ..ActuatorPatchInput::default()
            },
        })
        .await
        .unwrap_err();
    assert_eq!(
        error.message,
        yggdrasil_ui::actuators::VAULT_WRITE_REQUIRED,
        "{error:?}"
    );
    // `writer` ha `Vault: Scrittura`: salva.
    let saved = writer
        .call(Op::ActuatorUpdate {
            id: id.clone(),
            patch: ActuatorPatchInput {
                steps: Some(vec![http, Step::Hangup]),
                ..ActuatorPatchInput::default()
            },
        })
        .await
        .unwrap();
    assert_eq!(saved, serde_json::json!([]), "{saved}");
    let view = writer
        .call(Op::ActuatorGet { id: id.clone() })
        .await
        .unwrap();
    assert_eq!(view["detail"]["steps"][0]["auth"]["secret_id"], secret_id);
    assert!(
        !view.to_string().contains("marcatore-attuatori"),
        "il valore non esce: {view}"
    );

    // La credenziale è usata: la cancellazione dice da chi.
    let error = writer
        .call(Op::VaultSecretDelete {
            id: secret_id.clone(),
        })
        .await
        .unwrap_err();
    assert_eq!(
        error.users,
        vec!["Attuatore 600 Cancello".to_string()],
        "{error:?}"
    );

    // Registro vuoto, esecuzione sconosciuta.
    let runs = writer
        .call(Op::ActuatorRunsList {
            id: id.clone(),
            after: String::new(),
            outcome: String::new(),
        })
        .await
        .unwrap();
    assert_eq!(runs["items"], serde_json::json!([]), "{runs}");
    assert_eq!(runs["personal_data"], false, "{runs}");
    assert!(
        writer
            .call(Op::ActuatorRunGet {
                id: id.clone(),
                run_id: "6760a1b2c3d4e5f607182930".into(),
            })
            .await
            .is_err()
    );

    // Impostazioni: spento, solo il campo dato cambia e i passi restano.
    let rows = writer
        .call(Op::ActuatorUpdate {
            id: id.clone(),
            patch: ActuatorPatchInput {
                enabled: Some(false),
                ..ActuatorPatchInput::default()
            },
        })
        .await
        .unwrap();
    assert_eq!(rows, serde_json::json!([]));
    let view = writer
        .call(Op::ActuatorGet { id: id.clone() })
        .await
        .unwrap();
    assert_eq!(view["detail"]["enabled"], false, "{view}");
    assert_eq!(view["detail"]["steps"].as_array().unwrap().len(), 2);

    assert_eq!(
        writer.call(Op::ActuatorDelete { id: id.clone() }).await,
        Ok(Value::Null)
    );
    assert!(writer.call(Op::ActuatorGet { id }).await.is_err());
    service.shutdown().await;
}

/// Il registro dal canale locale: senza `PersonalData: Lettura` numeri
/// mascherati e URL, corpi e valori `null`; con, tutto.
#[tokio::test]
async fn tui_actuator_runs_masking() {
    use mongodb::bson::DateTime;
    use mongodb::bson::oid::ObjectId;
    use yggdrasil_heimdall::runs::{
        FlowRef, FlowRun, HttpRecord, RunOutcome, StepRecord, StepResult, VarRecord, start_run,
    };
    const CALLER: &str = "+393331234567";
    let (_mongo, service) = seeded_with_actuators().await;
    let mut writer = login_as(&service, "acme", "writer").await;
    let created = writer
        .call(Op::ActuatorCreate {
            number: "600".into(),
            name: "Cancello".into(),
            description: String::new(),
        })
        .await
        .unwrap();
    let id = created["id"].as_str().unwrap().to_string();
    let run = FlowRun {
        id: ObjectId::new(),
        flow: FlowRef {
            kind: "actuator".to_string(),
            id: ObjectId::parse_str(&id).unwrap(),
            number: "600".to_string(),
            name: "Cancello".to_string(),
        },
        call_id: "1700000000.1".to_string(),
        caller_number: CALLER.to_string(),
        dialed: "600".to_string(),
        started_at: DateTime::from_millis(1_700_000_000_000),
        ended_at: Some(DateTime::from_millis(1_700_000_000_500)),
        duration_ms: Some(500),
        outcome: RunOutcome::Completed,
        destination: None,
        error: None,
        steps: vec![StepRecord {
            path: "0".to_string(),
            kind: "http".to_string(),
            started_ms: 0,
            duration_ms: 100,
            result: StepResult::Ok,
            error: None,
            http: Some(HttpRecord {
                method: "POST".to_string(),
                url: format!("https://example.com/verifica/{CALLER}"),
                status: Some(200),
                bytes: Some(12),
                request_body: Some("corpo-della-richiesta".to_string()),
                response_body: Some("corpo-della-risposta".to_string()),
            }),
            branch: None,
            condition_results: Vec::new(),
            vars: vec![VarRecord {
                name: "caller.number".to_string(),
                value: CALLER.to_string(),
            }],
            script: None,
        }],
        fallback: false,
    };
    let db = service
        .state
        .mongo
        .tenant(&TenantSlug::parse("acme").unwrap());
    start_run(&db, &run).await.unwrap();
    let run_id = run.id.to_hex();

    // `writer` non ha `PersonalData`.
    let list = writer
        .call(Op::ActuatorRunsList {
            id: id.clone(),
            after: String::new(),
            outcome: String::new(),
        })
        .await
        .unwrap();
    assert_eq!(list["personal_data"], false, "{list}");
    assert!(!list.to_string().contains("1234567"), "{list}");
    let detail = writer
        .call(Op::ActuatorRunGet {
            id: id.clone(),
            run_id: run_id.clone(),
        })
        .await
        .unwrap();
    let text = detail.to_string();
    for hidden in ["1234567", "corpo-della-richiesta", "corpo-della-risposta"] {
        assert!(!text.contains(hidden), "{hidden}: {text}");
    }
    let step = &detail["run"]["steps"][0];
    assert_eq!(step["http"]["url"], Value::Null, "{detail}");
    assert_eq!(step["http"]["request_body"], Value::Null, "{detail}");
    assert_eq!(step["http"]["response_body"], Value::Null, "{detail}");
    assert_eq!(step["http"]["status"], 200, "{detail}");
    assert_eq!(step["vars"][0]["value"], Value::Null, "{detail}");

    // `auditor` ha `PersonalData: Lettura`.
    let mut auditor = login_as(&service, "acme", "auditor").await;
    let detail = auditor
        .call(Op::ActuatorRunGet {
            id: id.clone(),
            run_id,
        })
        .await
        .unwrap();
    assert_eq!(detail["personal_data"], true, "{detail}");
    assert_eq!(detail["run"]["caller_number"], CALLER, "{detail}");
    let step = &detail["run"]["steps"][0];
    assert_eq!(
        step["http"]["url"],
        format!("https://example.com/verifica/{CALLER}"),
        "{detail}"
    );
    assert_eq!(
        step["http"]["request_body"], "corpo-della-richiesta",
        "{detail}"
    );
    assert_eq!(step["vars"][0]["value"], CALLER, "{detail}");
    service.shutdown().await;
}

/// Servizio con gli instradamenti dinamici e il portafoglio: tenant `acme`
/// con le migrazioni del portafoglio, i riferimenti ai segreti dei flussi e
/// gli utenti `nobody` (solo `Vault: Elenco`), `lister` (`DynamicRoutes:
/// Elenco`), `reader` (`DynamicRoutes: Lettura`), `writer` (`DynamicRoutes`
/// e `Vault: Scrittura`), `vlister` (`DynamicRoutes: Scrittura`, `Vault:
/// Elenco`) e `auditor` (`DynamicRoutes: Lettura`, `PersonalData:
/// Lettura`).
async fn seeded_with_dynamic_routes() -> (common::TestMongo, Service) {
    let mongo = common::start().await;
    let ctx = yggdrasil_db::MongoContext::connect(&mongo.uri)
        .await
        .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let config_dir = dir.path().join("asterisk-etc");
    std::fs::create_dir_all(&config_dir).unwrap();
    let (mut state, control) = state_with(ctx, config_dir);
    state.vault = yggdrasil_vault::Vault::load(&dir.path().join("vault-data")).unwrap();
    let state = state.with_secret_references(std::sync::Arc::new(
        yggdrasil_server::services::FlowSecretReferences,
    ));
    let service = start_with_state(dir, state, control, ServiceMode::Normal).await;
    let state = &service.state;
    add_tenant(state, "acme", TenantStatus::Active).await;
    yggdrasil_db::apply_pending(
        &state.mongo.tenant(&TenantSlug::parse("acme").unwrap()),
        &yggdrasil_vault::VAULT_MIGRATIONS,
    )
    .await
    .unwrap();
    for (name, grants) in [
        ("nobody", vec![(Module::Vault, Level::Elenco)]),
        ("lister", vec![(Module::DynamicRoutes, Level::Elenco)]),
        ("reader", vec![(Module::DynamicRoutes, Level::Lettura)]),
        (
            "writer",
            vec![
                (Module::DynamicRoutes, Level::Scrittura),
                (Module::Vault, Level::Scrittura),
            ],
        ),
        (
            "vlister",
            vec![
                (Module::DynamicRoutes, Level::Scrittura),
                (Module::Vault, Level::Elenco),
            ],
        ),
        (
            "auditor",
            vec![
                (Module::DynamicRoutes, Level::Lettura),
                (Module::PersonalData, Level::Lettura),
            ],
        ),
    ] {
        add_user(state, "acme", name, grants).await;
    }
    (mongo, service)
}

/// Creazione di un instradamento col ripiego `fallback` e i passi `steps`.
fn route_input(
    name: &str,
    fallback: yggdrasil_wire::destination::Destination,
    steps: Vec<yggdrasil_wire::flow::Step>,
) -> yggdrasil_wire::dynamic_routes::DynamicRouteInput {
    yggdrasil_wire::dynamic_routes::DynamicRouteInput {
        name: name.to_string(),
        description: String::new(),
        enabled: true,
        fallback,
        external_class: None,
        limits: None,
        steps,
    }
}

fn hangup_destination() -> yggdrasil_wire::destination::Destination {
    yggdrasil_wire::destination::Destination::new(
        yggdrasil_wire::destination::DestinationKind::Hangup,
        "",
    )
}

fn dynamic_route_ops() -> Vec<Op> {
    vec![
        Op::DynamicRoutesList {
            after: String::new(),
        },
        Op::DynamicRouteGet {
            id: "moroso".into(),
        },
        Op::DynamicRouteCreate {
            input: route_input(
                "moroso",
                hangup_destination(),
                vec![yggdrasil_wire::flow::Step::Hangup],
            ),
        },
        Op::DynamicRouteUpdate {
            id: "moroso".into(),
            patch: Default::default(),
        },
        Op::DynamicRouteDelete {
            id: "moroso".into(),
        },
        Op::DynamicRouteRunsList {
            id: "moroso".into(),
            after: String::new(),
            outcome: String::new(),
        },
        Op::DynamicRouteRunGet {
            id: "moroso".into(),
            run_id: "0".into(),
        },
    ]
}

/// Ogni operazione degli instradamenti chiede il suo livello di
/// `DynamicRoutes`: chi non ha il modulo non fa nulla, `Elenco` legge solo
/// l'elenco, `Lettura` non scrive.
#[tokio::test]
async fn tui_dynamic_routes_requires_module() {
    let (_mongo, service) = seeded_with_dynamic_routes().await;
    let mut nobody = login_as(&service, "acme", "nobody").await;
    for op in dynamic_route_ops() {
        assert_eq!(nobody.call(op.clone()).await, denied(), "{op:?}");
    }
    let mut lister = login_as(&service, "acme", "lister").await;
    let list = lister
        .call(Op::DynamicRoutesList {
            after: String::new(),
        })
        .await
        .unwrap();
    assert_eq!(list["items"], serde_json::json!([]), "{list}");
    assert_eq!(list["can_write"], false, "{list}");
    for op in dynamic_route_ops().into_iter().skip(1) {
        assert_eq!(lister.call(op.clone()).await, denied(), "{op:?}");
    }
    let mut reader = login_as(&service, "acme", "reader").await;
    for op in dynamic_route_ops().into_iter().skip(2).take(3) {
        assert_eq!(reader.call(op.clone()).await, denied(), "{op:?}");
    }
    assert_ne!(
        reader
            .call(Op::DynamicRouteGet {
                id: "moroso".into()
            })
            .await,
        denied()
    );
    service.shutdown().await;
}

/// Creazione, scheda (anche dal nome, con `open_ends`), passi con una
/// credenziale solo con `Vault: Scrittura`, la credenziale usata che dice
/// da chi, un instradamento citato che non si cancella, registro con URL
/// nascosto senza `PersonalData`, cancellazione.
#[tokio::test]
async fn tui_dynamic_routes_rows() {
    use mongodb::bson::DateTime;
    use mongodb::bson::oid::ObjectId;
    use yggdrasil_heimdall::runs::{
        FlowRef, FlowRun, HttpRecord, RunOutcome, StepRecord, StepResult, start_run,
    };
    use yggdrasil_wire::destination::{Destination, DestinationKind};
    use yggdrasil_wire::dynamic_routes::DynamicRoutePatchInput;
    use yggdrasil_wire::flow::{
        AuthMode, CondOp, Condition, HttpAuth, HttpMethod, HttpStep, IfStep, Match, SetStep, Step,
        WaitStep,
    };
    const CALLER: &str = "+393331234567";
    let (_mongo, service) = seeded_with_dynamic_routes().await;
    let mut writer = login_as(&service, "acme", "writer").await;

    let created = writer
        .call(Op::DynamicRouteCreate {
            input: route_input("moroso", hangup_destination(), vec![Step::Hangup]),
        })
        .await
        .unwrap();
    assert_eq!(created["name"], "moroso", "{created}");
    assert_eq!(created["enabled"], true, "{created}");
    let id = created["id"].as_str().unwrap().to_string();
    // Nome non valido: il testo del pannello.
    let error = writer
        .call(Op::DynamicRouteCreate {
            input: route_input("new", hangup_destination(), vec![Step::Hangup]),
        })
        .await
        .unwrap_err();
    assert_eq!(
        error.message,
        yggdrasil_ui::dynamic_routes::INVALID_NAME,
        "{error:?}"
    );

    let list = writer
        .call(Op::DynamicRoutesList {
            after: String::new(),
        })
        .await
        .unwrap();
    assert_eq!(list["items"][0]["name"], "moroso", "{list}");
    assert_eq!(list["items"][0]["steps_count"], 1, "{list}");
    assert_eq!(list["can_write"], true, "{list}");
    // Dal nome come dall'id.
    let view = writer
        .call(Op::DynamicRouteGet {
            id: "moroso".into(),
        })
        .await
        .unwrap();
    assert_eq!(view["detail"]["id"], id, "{view}");
    assert_eq!(
        view["detail"]["fallback"],
        serde_json::json!({"kind": "hangup", "number": ""})
    );
    assert_eq!(view["detail"]["open_ends"], serde_json::json!([]), "{view}");

    // Un ramo aperto si salva e torna in `open_ends`.
    let branch = Step::If(IfStep {
        match_: Match::All,
        conditions: vec![Condition {
            var: "stato".to_string(),
            op: CondOp::Eq,
            value: Some("open".to_string()),
        }],
        then: vec![Step::Hangup],
        else_: vec![Step::Wait(WaitStep { seconds: 1 })],
    });
    let rows = writer
        .call(Op::DynamicRouteUpdate {
            id: id.clone(),
            patch: DynamicRoutePatchInput {
                steps: Some(vec![
                    Step::Set(SetStep {
                        var: "stato".to_string(),
                        value: "open".to_string(),
                    }),
                    branch,
                ]),
                ..DynamicRoutePatchInput::default()
            },
        })
        .await
        .unwrap();
    assert_eq!(rows, serde_json::json!([]), "{rows}");
    let view = writer
        .call(Op::DynamicRouteGet { id: id.clone() })
        .await
        .unwrap();
    assert_eq!(
        view["detail"]["open_ends"],
        serde_json::json!(["1.else"]),
        "{view}"
    );
    // Un passo non valido: righe col percorso.
    let rows = writer
        .call(Op::DynamicRouteUpdate {
            id: id.clone(),
            patch: DynamicRoutePatchInput {
                steps: Some(vec![Step::Wait(WaitStep { seconds: 0 })]),
                ..DynamicRoutePatchInput::default()
            },
        })
        .await
        .unwrap();
    assert!(
        rows[0]["path"].as_str().unwrap().starts_with("steps.0"),
        "{rows}"
    );

    // Un passo con una credenziale: solo con `Vault: Scrittura`.
    let secret = writer
        .call(Op::VaultSecretCreate {
            input: secret_input("crm", "marcatore-instradamenti-ABCDEF123456"),
        })
        .await
        .unwrap();
    let secret_id = secret["id"].as_str().unwrap().to_string();
    let http = Step::Http(HttpStep {
        method: HttpMethod::Get,
        url: "https://crm.example/moroso".to_string(),
        headers: Vec::new(),
        auth: Some(HttpAuth {
            secret_id: secret_id.clone(),
            mode: AuthMode::Bearer,
            header_name: None,
            param: None,
        }),
        body: None,
        timeout_s: None,
        any_status: false,
        status_var: None,
        extract: Vec::new(),
        on_error: Vec::new(),
    });
    let mut vlister = login_as(&service, "acme", "vlister").await;
    let error = vlister
        .call(Op::DynamicRouteUpdate {
            id: id.clone(),
            patch: DynamicRoutePatchInput {
                steps: Some(vec![http.clone(), Step::Hangup]),
                ..DynamicRoutePatchInput::default()
            },
        })
        .await
        .unwrap_err();
    assert_eq!(
        error.message,
        yggdrasil_ui::actuators::VAULT_WRITE_REQUIRED,
        "{error:?}"
    );
    let saved = writer
        .call(Op::DynamicRouteUpdate {
            id: id.clone(),
            patch: DynamicRoutePatchInput {
                steps: Some(vec![http, Step::Hangup]),
                ..DynamicRoutePatchInput::default()
            },
        })
        .await
        .unwrap();
    assert_eq!(saved, serde_json::json!([]), "{saved}");
    let view = writer
        .call(Op::DynamicRouteGet { id: id.clone() })
        .await
        .unwrap();
    assert!(
        !view.to_string().contains("marcatore-instradamenti"),
        "il valore non esce: {view}"
    );
    let error = writer
        .call(Op::VaultSecretDelete {
            id: secret_id.clone(),
        })
        .await
        .unwrap_err();
    assert_eq!(
        error.users,
        vec!["Instradamento dinamico moroso".to_string()],
        "{error:?}"
    );

    // Un secondo instradamento che ripiega sul primo: il primo non si
    // cancella e la risposta dice chi lo usa.
    writer
        .call(Op::DynamicRouteCreate {
            input: route_input(
                "capo",
                Destination::new(DestinationKind::DynamicRoute, "moroso"),
                vec![Step::Hangup],
            ),
        })
        .await
        .unwrap();
    let error = writer
        .call(Op::DynamicRouteDelete { id: id.clone() })
        .await
        .unwrap_err();
    assert_eq!(
        error.message,
        yggdrasil_ui::dynamic_routes::IN_USE,
        "{error:?}"
    );
    assert_eq!(
        error.users,
        vec!["Instradamento dinamico capo".to_string()],
        "{error:?}"
    );

    // Registro: un'esecuzione finita al ripiego.
    let run = FlowRun {
        id: ObjectId::new(),
        flow: FlowRef {
            kind: "dynamic_route".to_string(),
            id: ObjectId::parse_str(&id).unwrap(),
            number: String::new(),
            name: "moroso".to_string(),
        },
        call_id: "1700000000.1".to_string(),
        caller_number: CALLER.to_string(),
        dialed: "0612000700".to_string(),
        started_at: DateTime::from_millis(1_700_000_000_000),
        ended_at: Some(DateTime::from_millis(1_700_000_000_500)),
        duration_ms: Some(500),
        outcome: RunOutcome::Completed,
        destination: None,
        error: None,
        steps: vec![StepRecord {
            path: "0".to_string(),
            kind: "http".to_string(),
            started_ms: 0,
            duration_ms: 100,
            result: StepResult::Ok,
            error: None,
            http: Some(HttpRecord {
                method: "GET".to_string(),
                url: format!("https://crm.example/moroso/{CALLER}"),
                status: Some(200),
                bytes: Some(12),
                request_body: None,
                response_body: Some("{\"moroso\": false}".to_string()),
            }),
            branch: None,
            condition_results: Vec::new(),
            vars: Vec::new(),
            script: None,
        }],
        fallback: true,
    };
    let db = service
        .state
        .mongo
        .tenant(&TenantSlug::parse("acme").unwrap());
    start_run(&db, &run).await.unwrap();
    let runs = writer
        .call(Op::DynamicRouteRunsList {
            id: id.clone(),
            after: String::new(),
            outcome: String::new(),
        })
        .await
        .unwrap();
    assert_eq!(runs["items"][0]["fallback"], true, "{runs}");
    assert_eq!(runs["personal_data"], false, "{runs}");
    assert!(!runs.to_string().contains("1234567"), "{runs}");
    let detail = writer
        .call(Op::DynamicRouteRunGet {
            id: id.clone(),
            run_id: run.id.to_hex(),
        })
        .await
        .unwrap();
    assert_eq!(
        detail["run"]["steps"][0]["http"]["url"],
        Value::Null,
        "{detail}"
    );
    let mut auditor = login_as(&service, "acme", "auditor").await;
    let detail = auditor
        .call(Op::DynamicRouteRunGet {
            id: id.clone(),
            run_id: run.id.to_hex(),
        })
        .await
        .unwrap();
    assert_eq!(
        detail["run"]["steps"][0]["http"]["url"],
        format!("https://crm.example/moroso/{CALLER}"),
        "{detail}"
    );

    // Via il secondo, poi il primo.
    assert_eq!(
        writer
            .call(Op::DynamicRouteDelete { id: "capo".into() })
            .await,
        Ok(Value::Null)
    );
    assert_eq!(
        writer.call(Op::DynamicRouteDelete { id: id.clone() }).await,
        Ok(Value::Null)
    );
    assert!(writer.call(Op::DynamicRouteGet { id }).await.is_err());
    service.shutdown().await;
}

/// Servizio con gli script e il portafoglio: tenant `acme` con le
/// migrazioni del portafoglio e di heimdall, i riferimenti ai segreti dei
/// flussi e gli utenti `nobody` (solo `Vault: Elenco`), `lister` (`Scripts:
/// Elenco`), `reader` (`Scripts: Lettura`), `writer` (`Scripts`,
/// `DynamicRoutes` e `Vault: Scrittura`) e `vlister` (`Scripts: Scrittura`,
/// `Vault: Elenco`). Con `isolated` l'isolamento è confermato da una sonda
/// vera di `muspell` (`YGGDRASIL_TEST_MUSPELL`, da `packaging/dev/test.sh`).
async fn seeded_with_scripts(isolated: bool) -> (common::TestMongo, Service) {
    use yggdrasil_server::scripts::ScriptsShared;
    use yggdrasil_server::scripts::limiter::ScriptLimiter;
    use yggdrasil_server::scripts::sandbox::SandboxState;
    let mongo = common::start().await;
    let ctx = yggdrasil_db::MongoContext::connect(&mongo.uri)
        .await
        .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let config_dir = dir.path().join("asterisk-etc");
    std::fs::create_dir_all(&config_dir).unwrap();
    let (mut state, control) = state_with(ctx, config_dir);
    let vault_dir = dir.path().join("vault-data");
    state.vault = yggdrasil_vault::Vault::load(&vault_dir).unwrap();
    if isolated {
        let muspell = PathBuf::from(
            std::env::var("YGGDRASIL_TEST_MUSPELL")
                .expect("YGGDRASIL_TEST_MUSPELL mancante: lanciare con packaging/dev/test.sh"),
        );
        let sandbox = SandboxState::new(muspell, vault_dir.join("vault/master.key"));
        let status = sandbox.probe_now().await;
        assert!(status.available, "sonda non riuscita: {status:?}");
        state.scripts = ScriptsShared {
            sandbox,
            limiter: ScriptLimiter::default(),
            ..Default::default()
        };
    }
    let state = state.with_secret_references(std::sync::Arc::new(
        yggdrasil_server::services::FlowSecretReferences,
    ));
    let service = start_with_state(dir, state, control, ServiceMode::Normal).await;
    let state = &service.state;
    add_tenant(state, "acme", TenantStatus::Active).await;
    let db = state.mongo.tenant(&TenantSlug::parse("acme").unwrap());
    for migrations in [
        &yggdrasil_vault::VAULT_MIGRATIONS,
        &yggdrasil_heimdall::HEIMDALL_MIGRATIONS,
    ] {
        yggdrasil_db::apply_pending(&db, migrations).await.unwrap();
    }
    for (name, grants) in [
        ("nobody", vec![(Module::Vault, Level::Elenco)]),
        ("lister", vec![(Module::Scripts, Level::Elenco)]),
        ("reader", vec![(Module::Scripts, Level::Lettura)]),
        (
            "writer",
            vec![
                (Module::Scripts, Level::Scrittura),
                (Module::DynamicRoutes, Level::Scrittura),
                (Module::Vault, Level::Scrittura),
            ],
        ),
        (
            "vlister",
            vec![
                (Module::Scripts, Level::Scrittura),
                (Module::Vault, Level::Elenco),
            ],
        ),
    ] {
        add_user(state, "acme", name, grants).await;
    }
    (mongo, service)
}

const SCRIPT_CODE: &str = "function main(vars) { return { vars: { moroso: \"no\" } }; }";

fn script_input(name: &str, code: &str) -> yggdrasil_wire::scripts::ScriptInput {
    yggdrasil_wire::scripts::ScriptInput {
        name: name.to_string(),
        description: String::new(),
        language: Default::default(),
        code: code.to_string(),
        network: Vec::new(),
        credentials: Vec::new(),
        databases: Vec::new(),
        exec: Vec::new(),
    }
}

fn script_ops() -> Vec<Op> {
    vec![
        Op::ScriptsList {
            after: String::new(),
        },
        Op::ScriptSandbox,
        Op::ScriptGet { id: "new".into() },
        Op::ScriptCreate {
            input: script_input("crm_moroso", SCRIPT_CODE),
        },
        Op::ScriptUpdate {
            id: "crm_moroso".into(),
            patch: Default::default(),
        },
        Op::ScriptDelete {
            id: "crm_moroso".into(),
        },
        Op::ScriptCheck {
            code: SCRIPT_CODE.into(),
            language: Default::default(),
        },
    ]
}

/// Ogni operazione degli script chiede il suo livello di `Scripts`: chi non
/// ha il modulo non fa nulla, `Elenco` legge l'elenco e lo stato
/// dell'isolamento, `Lettura` non scrive né verifica. Nessuna operazione
/// esegue uno script.
#[tokio::test]
async fn tui_scripts_requires_module() {
    let (_mongo, service) = seeded_with_scripts(false).await;
    let mut nobody = login_as(&service, "acme", "nobody").await;
    for op in script_ops() {
        assert_eq!(nobody.call(op.clone()).await, denied(), "{op:?}");
    }
    let mut lister = login_as(&service, "acme", "lister").await;
    let list = lister
        .call(Op::ScriptsList {
            after: String::new(),
        })
        .await
        .unwrap();
    assert_eq!(list["items"], serde_json::json!([]), "{list}");
    assert_eq!(list["can_write"], false, "{list}");
    assert_eq!(list["sandbox"]["available"], false, "{list}");
    let sandbox = lister.call(Op::ScriptSandbox).await.unwrap();
    assert_eq!(sandbox["available"], false, "{sandbox}");
    assert!(
        sandbox["limits"]["max_scripts"].as_u64().unwrap() > 0,
        "{sandbox}"
    );
    for op in script_ops().into_iter().skip(2) {
        assert_eq!(lister.call(op.clone()).await, denied(), "{op:?}");
    }
    let mut reader = login_as(&service, "acme", "reader").await;
    for op in script_ops().into_iter().skip(3) {
        assert_eq!(reader.call(op.clone()).await, denied(), "{op:?}");
    }
    let view = reader
        .call(Op::ScriptGet { id: "new".into() })
        .await
        .unwrap();
    assert_eq!(view["detail"], Value::Null, "{view}");
    assert_eq!(view["can_write"], false, "{view}");
    service.shutdown().await;
}

/// Creazione, errori di sintassi e righe dei permessi come dati, elenco,
/// scheda senza valori dei segreti, verifica con `muspell check` vero,
/// credenziali e host citati solo con `Vault: Scrittura`, credenziale e
/// script usati che dicono da chi, cancellazione.
#[tokio::test]
async fn tui_scripts_rows() {
    use yggdrasil_wire::flow::{ScriptStep, Step};
    use yggdrasil_wire::scripts::{
        CredentialGrant, CredentialMode, NetworkGrant, Scheme, ScriptPatchInput,
    };
    const MARKER: &str = "marcatore-script-TUI-55821";
    let (_mongo, service) = seeded_with_scripts(true).await;
    let mut writer = login_as(&service, "acme", "writer").await;

    // Nome non valido: il testo del pannello.
    let error = writer
        .call(Op::ScriptCreate {
            input: script_input("new", SCRIPT_CODE),
        })
        .await
        .unwrap_err();
    assert_eq!(
        error.message,
        yggdrasil_ui::scripts::INVALID_NAME,
        "{error:?}"
    );
    // Errore di sintassi: dato del campo del codice, testo nostro.
    let bad = "function main(vars) {\n  return {;\n}";
    let saved = writer
        .call(Op::ScriptCreate {
            input: script_input("rotto", bad),
        })
        .await
        .unwrap();
    assert_eq!(saved["id"], Value::Null, "{saved}");
    let message = saved["code_error"].as_str().unwrap().to_string();
    assert!(
        message.starts_with("riga 2, colonna ") && message.ends_with(": errore di sintassi."),
        "{message}"
    );
    let check = writer
        .call(Op::ScriptCheck {
            code: bad.into(),
            language: Default::default(),
        })
        .await
        .unwrap();
    assert_eq!(check["ok"], false, "{check}");
    assert_eq!(check["message"], message.as_str(), "{check}");
    let check = writer
        .call(Op::ScriptCheck {
            code: SCRIPT_CODE.into(),
            language: Default::default(),
        })
        .await
        .unwrap();
    assert_eq!(check["ok"], true, "{check}");
    // Righe dei permessi: ognuna al suo percorso.
    let mut input = script_input("rete", SCRIPT_CODE);
    input.network = vec![NetworkGrant {
        host: "127.0.0.1".to_string(),
        scheme: Scheme::Https,
        port: None,
    }];
    let saved = writer.call(Op::ScriptCreate { input }).await.unwrap();
    assert_eq!(saved["id"], Value::Null, "{saved}");
    assert_eq!(saved["rows"][0]["path"], "network.0.host", "{saved}");

    // Uno script con una credenziale.
    let secret = writer
        .call(Op::VaultSecretCreate {
            input: secret_input("crm", MARKER),
        })
        .await
        .unwrap();
    let secret_id = secret["id"].as_str().unwrap().to_string();
    let host = NetworkGrant {
        host: "crm.example.com".to_string(),
        scheme: Scheme::Https,
        port: Some(443),
    };
    let grant = CredentialGrant {
        name: "crm".to_string(),
        secret_id: secret_id.clone(),
        mode: CredentialMode::Bearer,
        hosts: vec!["crm.example.com".to_string()],
    };
    let mut input = script_input("crm_moroso", SCRIPT_CODE);
    input.network = vec![host.clone()];
    input.credentials = vec![grant.clone()];
    // Senza `Vault: Scrittura` le credenziali non si scelgono.
    let mut vlister = login_as(&service, "acme", "vlister").await;
    let error = vlister
        .call(Op::ScriptCreate {
            input: input.clone(),
        })
        .await
        .unwrap_err();
    assert_eq!(
        error.message,
        yggdrasil_ui::scripts::VAULT_WRITE_REQUIRED,
        "{error:?}"
    );
    let saved = writer.call(Op::ScriptCreate { input }).await.unwrap();
    let id = saved["id"].as_str().unwrap().to_string();

    let list = writer
        .call(Op::ScriptsList {
            after: String::new(),
        })
        .await
        .unwrap();
    assert_eq!(list["items"][0]["name"], "crm_moroso", "{list}");
    assert_eq!(list["items"][0]["credential_count"], 1, "{list}");
    assert_eq!(list["can_write"], true, "{list}");
    assert_eq!(list["sandbox"]["available"], true, "{list}");
    let view = writer.call(Op::ScriptGet { id: id.clone() }).await.unwrap();
    assert_eq!(view["detail"]["code"], SCRIPT_CODE, "{view}");
    assert_eq!(view["can_use_secrets"], true, "{view}");
    assert_eq!(view["secrets"][0]["name"], "crm", "{view}");
    assert!(
        !view.to_string().contains(MARKER),
        "il valore non esce: {view}"
    );

    // `vlister`: il codice sì, le credenziali e l'host citato no.
    let saved = vlister
        .call(Op::ScriptUpdate {
            id: id.clone(),
            patch: ScriptPatchInput {
                code: Some("function main() {}".to_string()),
                ..ScriptPatchInput::default()
            },
        })
        .await
        .unwrap();
    assert_eq!(saved["id"], id.as_str(), "{saved}");
    let view = vlister
        .call(Op::ScriptGet { id: id.clone() })
        .await
        .unwrap();
    assert_eq!(view["can_use_secrets"], false, "{view}");
    assert_eq!(view["detail"]["revision"], 2, "{view}");
    for patch in [
        ScriptPatchInput {
            credentials: Some(Vec::new()),
            ..ScriptPatchInput::default()
        },
        ScriptPatchInput {
            network: Some(Vec::new()),
            ..ScriptPatchInput::default()
        },
    ] {
        let error = vlister
            .call(Op::ScriptUpdate {
                id: id.clone(),
                patch,
            })
            .await
            .unwrap_err();
        assert_eq!(
            error.message,
            yggdrasil_ui::scripts::VAULT_WRITE_REQUIRED,
            "{error:?}"
        );
    }

    // La credenziale usata dallo script non si cancella.
    let error = writer
        .call(Op::VaultSecretDelete {
            id: secret_id.clone(),
        })
        .await
        .unwrap_err();
    assert_eq!(
        error.users,
        vec!["Script crm_moroso".to_string()],
        "{error:?}"
    );

    // Un instradamento che usa lo script: lo script non si cancella.
    let route = writer
        .call(Op::DynamicRouteCreate {
            input: route_input(
                "moroso",
                hangup_destination(),
                vec![
                    Step::Script(ScriptStep {
                        script_id: id.clone(),
                        timeout_s: 5,
                        outputs: vec!["moroso".to_string()],
                        destinations: Vec::new(),
                        on_error: None,
                    }),
                    Step::Hangup,
                ],
            ),
        })
        .await
        .unwrap();
    let view = writer.call(Op::ScriptGet { id: id.clone() }).await.unwrap();
    assert_eq!(
        view["detail"]["used_by"],
        serde_json::json!(["dynamic_route moroso"]),
        "{view}"
    );
    let error = writer
        .call(Op::ScriptDelete { id: id.clone() })
        .await
        .unwrap_err();
    assert_eq!(error.message, yggdrasil_ui::scripts::IN_USE, "{error:?}");
    assert_eq!(
        error.users,
        vec!["Instradamento dinamico moroso".to_string()],
        "{error:?}"
    );
    assert_eq!(
        writer
            .call(Op::DynamicRouteDelete {
                id: route["id"].as_str().unwrap().to_string(),
            })
            .await,
        Ok(Value::Null)
    );
    assert_eq!(
        writer.call(Op::ScriptDelete { id: id.clone() }).await,
        Ok(Value::Null)
    );
    assert!(writer.call(Op::ScriptGet { id }).await.is_err());
    service.shutdown().await;
}

/// Servizio degli script con la collezione delle approvazioni e
/// l'amministratore di piattaforma `root`.
async fn seeded_with_approvals() -> (common::TestMongo, Service) {
    let (mongo, service) = seeded_with_scripts(false).await;
    let control = service.state.mongo.control();
    yggdrasil_db::apply_pending(
        &control,
        &yggdrasil_heimdall::exec_approvals::SANDBOX_MIGRATIONS,
    )
    .await
    .unwrap();
    yggdrasil_auth::platform_admin::create_platform_admin(
        &control,
        "Root",
        "root",
        None,
        "password123",
    )
    .await
    .unwrap();
    (mongo, service)
}

/// Le cinque operazioni delle approvazioni degli script.
fn approval_ops() -> Vec<Op> {
    vec![
        Op::PlatformScriptApprovals {
            tab: "pending".into(),
            after: String::new(),
        },
        Op::PlatformScriptApproval { id: "a1".into() },
        Op::PlatformScriptApprove {
            id: "a1".into(),
            note: String::new(),
        },
        Op::PlatformScriptRefuse {
            id: "a1".into(),
            note: "no".into(),
        },
        Op::PlatformScriptRevoke {
            id: "a1".into(),
            note: String::new(),
        },
    ]
}

/// Uno script di `acme` con la richiesta `prog` su `path` (creata dal
/// tenant con il suo servizio, come dal pannello).
async fn script_with_program(writer: &mut Client, name: &str, path: &str) -> String {
    use yggdrasil_wire::scripts::{ArgRule, ExecGrant};
    let mut input = script_input(name, SCRIPT_CODE);
    input.exec = vec![ExecGrant {
        name: "prog".into(),
        path: path.into(),
        args: vec![ArgRule::Literal("--varco".into())],
        read_paths: Vec::new(),
        reason: "apre il varco".into(),
    }];
    let saved = writer.call(Op::ScriptCreate { input }).await.unwrap();
    saved["id"].as_str().unwrap().to_string()
}

/// Le cinque operazioni sono solo della piattaforma: una sessione del
/// tenant, anche con tutti i permessi, è rifiutata senza toccare nulla.
#[tokio::test]
async fn tui_approvals_platform_only() {
    let (_mongo, service) = seeded_with_approvals().await;
    let names: Vec<&str> = approval_ops().iter().map(Op::name).collect();
    assert_eq!(
        names,
        [
            "platform_script_approvals",
            "platform_script_approval",
            "platform_script_approve",
            "platform_script_refuse",
            "platform_script_revoke",
        ]
    );
    let mut writer = login_as(&service, "acme", "writer").await;
    let id = script_with_program(&mut writer, "apri", "/usr/bin/echo").await;
    for op in approval_ops() {
        assert!(op.is_platform(), "{op:?}");
        assert_eq!(writer.call(op.clone()).await, denied(), "{op:?}");
    }
    // Nessuna decisione è passata: la richiesta del tenant è ancora in attesa.
    let view = writer.call(Op::ScriptGet { id }).await.unwrap();
    assert_eq!(view["detail"]["exec"][0]["status"], "pending", "{view}");
    service.shutdown().await;
}

/// Elenco per scheda, dettaglio col codice e i controlli, approvazione,
/// revoca e rifiuto con nota obbligatoria; il programma non valido non si
/// approva (lo rifiuta anche il server).
#[tokio::test]
async fn tui_approvals_rows() {
    let (_mongo, service) = seeded_with_approvals().await;
    let mut writer = login_as(&service, "acme", "writer").await;
    let good = script_with_program(&mut writer, "apri", "/usr/bin/echo").await;
    script_with_program(&mut writer, "rotto", "/usr/bin/yggdrasil-non-esiste").await;
    let mut root = root_client(&service).await;
    let list = |tab: &str| Op::PlatformScriptApprovals {
        tab: tab.into(),
        after: String::new(),
    };

    let pending = root.call(list("pending")).await.unwrap();
    assert_eq!(pending["pending"], 2, "{pending}");
    let items = pending["items"].as_array().unwrap();
    assert_eq!(items.len(), 2, "{pending}");
    let row = |name: &str| {
        items
            .iter()
            .find(|row| row["script_name"] == name)
            .unwrap_or_else(|| panic!("{name} assente: {pending}"))
    };
    assert_eq!(row("apri")["tenant"], "acme", "{pending}");
    assert_eq!(row("apri")["path"], "/usr/bin/echo", "{pending}");
    assert_eq!(row("apri")["status"], "pending", "{pending}");
    let good_id = row("apri")["id"].as_str().unwrap().to_string();
    let bad_id = row("rotto")["id"].as_str().unwrap().to_string();
    for tab in ["approved", "refused"] {
        let page = root.call(list(tab)).await.unwrap();
        assert_eq!(page["items"], serde_json::json!([]), "{page}");
    }

    // Dettaglio: codice completo, controlli, impronta attuale.
    let detail = root
        .call(Op::PlatformScriptApproval {
            id: good_id.clone(),
        })
        .await
        .unwrap();
    assert_eq!(detail["code"], SCRIPT_CODE, "{detail}");
    assert_eq!(detail["code_current"], true, "{detail}");
    assert!(
        detail["checks"]
            .as_array()
            .unwrap()
            .iter()
            .all(|c| c["ok"] == true),
        "{detail}"
    );
    assert!(detail["current"]["sha256"].is_string(), "{detail}");
    let bad = root
        .call(Op::PlatformScriptApproval { id: bad_id.clone() })
        .await
        .unwrap();
    assert!(
        bad["checks"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["ok"] == false),
        "{bad}"
    );

    // Il programma non valido non si approva; il rifiuto vuole la nota.
    let error = root
        .call(Op::PlatformScriptApprove {
            id: bad_id.clone(),
            note: String::new(),
        })
        .await
        .unwrap_err();
    assert_eq!(
        error.message,
        yggdrasil_ui::platform_scripts::PROGRAM_INVALID
    );
    let error = root
        .call(Op::PlatformScriptRefuse {
            id: bad_id.clone(),
            note: String::new(),
        })
        .await
        .unwrap_err();
    assert_eq!(error.message, yggdrasil_ui::platform_scripts::NOTE_REQUIRED);
    assert_eq!(
        root.call(Op::PlatformScriptRefuse {
            id: bad_id,
            note: "il file non c'è".into(),
        })
        .await,
        Ok(Value::Null)
    );

    // Approva, controlla le schede e il tenant, poi revoca.
    assert_eq!(
        root.call(Op::PlatformScriptApprove {
            id: good_id.clone(),
            note: "ok".into(),
        })
        .await,
        Ok(Value::Null)
    );
    let approved = root.call(list("approved")).await.unwrap();
    assert_eq!(approved["items"][0]["id"], good_id.as_str(), "{approved}");
    assert_eq!(approved["pending"], 0, "{approved}");
    let refused = root.call(list("refused")).await.unwrap();
    assert_eq!(refused["items"][0]["status"], "refused", "{refused}");
    let view = writer
        .call(Op::ScriptGet { id: good.clone() })
        .await
        .unwrap();
    assert_eq!(view["detail"]["exec"][0]["status"], "approved", "{view}");
    assert_eq!(view["detail"]["exec"][0]["note"], "ok", "{view}");
    assert_eq!(
        root.call(Op::PlatformScriptRevoke {
            id: good_id,
            note: "non serve più".into(),
        })
        .await,
        Ok(Value::Null)
    );
    let view = writer.call(Op::ScriptGet { id: good }).await.unwrap();
    assert_eq!(view["detail"]["exec"][0]["status"], "revoked", "{view}");
    let refused = root.call(list("refused")).await.unwrap();
    assert_eq!(refused["items"].as_array().unwrap().len(), 2, "{refused}");
    service.shutdown().await;
}
