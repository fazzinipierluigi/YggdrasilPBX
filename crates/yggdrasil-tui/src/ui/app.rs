//! Stato della TUI, senza I/O: riceve tasti, risposte ed eventi e
//! restituisce le [`Action`] che il ciclo di `ui/mod.rs` esegue. I test lo
//! guidano senza socket.
//!
//! Guscio, sezioni e contenuto stanno in `ui/shell.rs` (che spiega come
//! aggiungere una sezione); la richiesta periodica in `ui/poll.rs`.

use std::collections::HashMap;
use std::fmt;
use std::io;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use ratatui::Frame;
use serde::de::DeserializeOwned;
use serde_json::Value;

use yggdrasil_ui::server::{
    AccessView, CallsSnapshot, CreatedPersonalTokenView, CreatedSecretView, CreatedTokenView,
    MAX_REASON_CHARS, PlatformTrunkTarget, REASON_TOO_LONG, SERVICE_UNAVAILABLE, SESSION_MISSING,
    SipCredentials,
};

use crate::client::{ClientError, LoginFailure};
use crate::logtail::LogChunk;
use crate::protocol::{Identity, LogKind, LogPaths, ManageError, Op, ServerMsg, ServiceMode};
use crate::service::{InitSystem, ServiceAction};
use crate::ui::cdr::CdrFetch;
use crate::ui::confirm::{Confirm, ConfirmEvent, Then};
use crate::ui::destination::Editor;
use crate::ui::follow_me::FollowMeSave;
use crate::ui::form::{Form, FormEvent};
use crate::ui::ivrs::IvrSave;
use crate::ui::layout::{self, KeyHint};
use crate::ui::login::Login;
use crate::ui::manage::{Fetch, Save};
use crate::ui::queues::QueueAppSave;
use crate::ui::ring_groups::RingSave;
use crate::ui::route_rules::RuleSave;
use crate::ui::schedules::ScheduleSave;
use crate::ui::secretary_filter::FilterSave;
use crate::ui::service_down::{DownReason, ServiceDown, SetupScreen};
use crate::ui::sounds::SoundSave;
use crate::ui::status;
use crate::ui::trunk_pricing::PricingSave;
use crate::ui::{
    actuator_steps, actuators, applications, backup, classes, dynamic_routes, extensions,
    follow_me, inbound_routes, ivrs, outbound_routes, paging, parking, password, personal_tokens,
    phone_keys, phones, provisioning, queues, ring_groups, roles, route_rules, schedules,
    script_approvals, scripts, secretary_filter, security, settings, sounds, trunk_pricing, trunks,
    users, vault, webhooks,
};

pub use crate::ui::poll::Poll;
pub use crate::ui::shell::{Content, Ctx, Focus, Main, Section, SystemPanel};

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
    /// Comando da suggerire con `sudo`: quello con cui la TUI è stata lanciata.
    pub sudo_command: String,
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
    /// Una scheda della sezione Sicurezza della piattaforma.
    Security(crate::ui::security::SecurityTab),
    /// Stato dei backup o «Esegui ora».
    Backup(crate::ui::backup::BackupCall),
    /// Stato del SIP cifrato della piattaforma.
    SipTls,
    /// Invio del modulo aperto.
    Submit,
    /// Risposta di una sezione di gestione (con la sezione: una risposta
    /// arrivata dopo averla lasciata si scarta).
    Manage(Section, Fetch),
    /// Credenziali SIP da mostrare una volta (rigenerazione della password).
    Credentials,
    /// Risposta della sezione CDR.
    Cdr(CdrFetch),
    /// Lettura delle impostazioni del tenant.
    Settings,
    /// Lettura del fuso orario del tenant.
    Timezone,
    /// Lettura della lingua dei messaggi di sistema.
    Language,
    /// Una chiamata della sezione Telefoni.
    Phones(crate::ui::phones::PhonesCall),
    /// Una chiamata della sezione Rubrica.
    Contacts(crate::ui::contacts::ContactsCall),
    /// Utenti di un tenant, dalla piattaforma.
    PlatformUsers(crate::ui::users::PlatformCall),
    /// Lettura del provisioning di piattaforma.
    Provisioning,
    /// Lettura del TFTP della piattaforma (nella sezione Provisioning).
    Tftp,
    /// Libreria dei firmware della piattaforma.
    Firmware,
    /// Risposta della finestra dei webhook di un'applicazione.
    Webhooks(webhooks::WebhookCall),
    /// Risposta di una finestra di un flusso (passi o registro), attuatore
    /// o instradamento dinamico.
    Actuator(actuators::ActuatorCall),
    /// Rilettura dell'HTTP in chiaro prima di salvare il modulo aperto del
    /// provisioning: se sul server era spento si chiede la conferma.
    PlainHttpCheck,
    /// Rilettura dei tasti prima di salvare il modulo aperto di un tasto:
    /// il tasto va sui tasti appena letti.
    KeysReread,
}

/// Esito della connessione, senza il client (lo tiene il ciclo).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConnectOutcome {
    Connected(ServiceMode),
    ServiceDown,
    PermissionDenied,
    Incompatible(String),
}

/// L'effetto di un errore del servizio: un avviso; con l'elenco strutturato
/// di chi blocca l'operazione (`ManageError::users`, «in uso») una finestra
/// con il messaggio e una riga per voce.
pub fn failure(error: ManageError) -> Effects {
    if error.users.is_empty() {
        return Effects::notice(Notice::error(error.message));
    }
    let lines = error
        .users
        .iter()
        .map(|user| format!("  • {user}"))
        .collect();
    Effects {
        overlay: Some(Overlay::Confirm(Confirm::notice(
            error.message.clone(),
            lines,
        ))),
        notice: Some(Notice::error(error.message)),
        ..Effects::default()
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
    /// Rete aggiunta, accesso ai servizi, blocco manuale e impostazioni
    /// del rilevamento (sezione Sicurezza).
    SecurityNetwork,
    /// Con l'accesso com'era prima: chi passa a «solo fidate» si conferma.
    SecurityAccess(AccessView),
    SecurityBan,
    SecuritySettings,
    /// Impostazioni dei backup.
    BackupSettings,
    /// Ripristino di un tenant dal backup (il nome del file).
    BackupRestore(String),
    Extension(Save),
    Queue(Save),
    Trunk(Save),
    OutboundRoute(Save),
    /// La rotta, e se una sua regola oraria esce verso un numero esterno.
    InboundRoute(Save, bool),
    Class(Save),
    /// Utente nuovo o modificato (nome, email, stato).
    User(Save),
    /// Ruoli di un utente (l'id).
    UserRoles(String),
    /// Reimpostazione della password di un utente (l'id).
    UserPassword(String),
    /// Ruolo nuovo o modificato, con i moduli dei campi dei livelli.
    Role(Save, Vec<String>),
    /// Applicazione nuova o modificata, con i moduli dei campi dei livelli.
    Application(Save, Vec<String>),
    /// Token nuovo di un'applicazione (l'id): il valore della risposta si
    /// mostra una volta, in [`Overlay::Token`].
    ApplicationToken(String),
    /// Token personale proprio nuovo, con i moduli dei campi dei livelli:
    /// il valore della risposta si mostra una volta, in
    /// [`Overlay::PersonalToken`].
    PersonalToken(Vec<String>),
    /// Webhook nuovo o modificato, o segreto ruotato: il segreto della
    /// risposta si mostra una volta, in [`Overlay::Secret`].
    Webhook(webhooks::WebhookSave),
    /// Reti interne dei webhook (piattaforma): l'elenco com'era, a cui si
    /// aggiunge la rete del modulo.
    WebhookNetwork(Vec<yggdrasil_ui::server::WebhookNetworkRow>),
    /// Indirizzi dei database degli script (piattaforma): l'elenco com'era,
    /// a cui si aggiunge la voce del modulo dopo la conferma.
    ScriptDbNetwork(Vec<yggdrasil_wire::security::ScriptDbNetworkRow>),
    /// Credenziale nuova, modificata o con il valore sostituito.
    Vault(vault::VaultSave),
    /// Attuatore nuovo o impostazioni di un attuatore.
    Actuator(actuators::ActuatorSave),
    /// Instradamento dinamico nuovo o sue impostazioni.
    DynamicRoute(dynamic_routes::RouteSave),
    /// Script nuovo o modificato: un errore di sintassi o una riga dei
    /// permessi tornano come dati e il modulo resta aperto.
    Script(scripts::ScriptSave),
    /// Decisione sulla richiesta di un programma (nota, poi conferma).
    ScriptDecision(script_approvals::DecisionSave),
    /// Modulo di un passo nella finestra dei passi (attuatore o
    /// instradamento): si applica alla lista aperta e non parte come
    /// chiamata.
    ActuatorStep,
    /// Cambio della propria password.
    PasswordChange,
    /// Utenti di un tenant dalla piattaforma.
    PlatformUser(crate::ui::users::PlatformSave),
    /// PIN di accesso alle postazioni dell'interno (il numero).
    Pin(String),
    /// Chi far entrare nella postazione (il numero della postazione).
    DeskLogin(String),
    /// Stato manuale dell'interno (il numero).
    PresenceStatus(String),
    /// Impostazioni del tenant.
    Settings,
    /// Fuso orario del tenant.
    Timezone,
    /// Orari: nuovo, descrizione, una regola, festività.
    Schedule(ScheduleSave),
    /// Una regola di una rotta o il gruppo «altrimenti».
    RouteRule(RuleSave),
    /// Listino o limite di un trunk.
    Pricing(PricingSave),
    Sound(SoundSave),
    Ivr(IvrSave),
    RingGroup(RingSave),
    ParkingLot(Save),
    PageGroup(Save),
    SecretaryFilter(FilterSave),
    /// Impostazioni complete di una coda.
    QueueApp(QueueAppSave),
    FollowMe(FollowMeSave),
    /// Lingua dei messaggi di sistema.
    Language,
    /// Telefono nuovo o modificato.
    Phone(crate::ui::phones::PhoneSave),
    /// Impostazioni del provisioning del tenant.
    ProvisioningSettings,
    /// Rubrica sui telefoni (pezzo 8).
    DirectorySettings,
    /// Nuovo URL del provisioning, con lo slug del tenant da scrivere.
    ProvisioningRotate(String),
    /// Provisioning di piattaforma: chi attiva l'HTTP in chiaro, spento sul
    /// server, si conferma.
    PlatformProvisioning,
    /// TFTP della piattaforma: accensione e porta.
    Tftp,
    /// Un tasto di un telefono o di un modello dei tasti.
    Key(Box<crate::ui::phone_keys::KeySave>),
    /// Scelta del firmware del tenant per un modello.
    FirmwareChoice(crate::ui::phone_files::ChoiceSave),
    /// Predefinito di piattaforma del firmware di un modello.
    FirmwareDefault(crate::ui::firmware::DefaultSave),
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
            Self::SecurityNetwork => security::network_op(form),
            Self::SecurityAccess(_) => Ok(security::access_op(form)),
            Self::SecurityBan => security::ban_op(form),
            Self::SecuritySettings => security::settings_op(form),
            Self::BackupSettings => backup::settings_op(form),
            Self::BackupRestore(name) => backup::restore_op(name, form),
            Self::Extension(save) => extensions::op(save, form),
            Self::Queue(save) => queues::op(save, form),
            Self::Trunk(save) => trunks::op(save, form),
            Self::OutboundRoute(save) => outbound_routes::op(save, form),
            Self::InboundRoute(save, rules_external) => {
                inbound_routes::op(save, *rules_external, form)
            }
            Self::Class(save) => classes::op(save, form),
            Self::User(save) => users::op(save, form),
            Self::UserRoles(id) => Ok(users::roles_op(id, form)),
            Self::UserPassword(id) => users::password_op(id, form),
            Self::Role(save, modules) => roles::op(save, modules, form),
            Self::Application(save, modules) => applications::op(save, modules, form),
            Self::ApplicationToken(id) => {
                applications::token_op(id, form, applications::today_days())
            }
            Self::PersonalToken(modules) => personal_tokens::op(modules, form),
            Self::Webhook(save) => save.op(form),
            Self::WebhookNetwork(current) => security::webhook_network_op(current, form),
            Self::ScriptDbNetwork(current) => security::db_network_op(current, form),
            Self::Vault(save) => vault::op(save, form),
            Self::Actuator(save) => actuators::op(save, form),
            Self::DynamicRoute(save) => dynamic_routes::op(save, form),
            Self::Script(save) => scripts::op(save, form),
            Self::ScriptDecision(save) => script_approvals::op(save, form),
            Self::ActuatorStep => Err(ManageError::general(
                yggdrasil_ui::server::SERVICE_UNAVAILABLE,
            )),
            Self::PasswordChange => password::op(form),
            Self::PlatformUser(save) => users::platform_op(save, form),
            Self::Pin(number) => Ok(extensions::pin_op(number, form)),
            Self::DeskLogin(desk) => Ok(extensions::desk_login_op(desk, form)),
            Self::PresenceStatus(number) => Ok(crate::ui::presence::status_op(number, form)),
            Self::Settings => settings::op(form),
            Self::Timezone => Ok(settings::timezone_op(form)),
            Self::Schedule(save) => schedules::op(save, form),
            Self::RouteRule(save) => route_rules::op(save, form),
            Self::Pricing(save) => trunk_pricing::op(save, form),
            Self::Sound(save) => sounds::op(save, form),
            Self::Ivr(save) => ivrs::op(save, form),
            Self::RingGroup(save) => ring_groups::op(save, form),
            Self::ParkingLot(save) => parking::op(save, form),
            Self::PageGroup(save) => paging::op(save, form),
            Self::SecretaryFilter(save) => secretary_filter::op(save, form),
            Self::QueueApp(save) => queues::app_op(save, form),
            Self::FollowMe(save) => follow_me::op(save, form),
            Self::Language => Ok(settings::language_op(form)),
            Self::Phone(save) => phones::phone_op(save, form),
            Self::ProvisioningSettings => phones::settings_op(form),
            Self::DirectorySettings => phones::directory_op(form),
            Self::ProvisioningRotate(slug) => phones::rotate_op(slug, form),
            Self::PlatformProvisioning => Ok(provisioning::op(form)),
            Self::Tftp => provisioning::tftp_op(form),
            Self::Key(save) => phone_keys::key_op(save, form),
            Self::FirmwareChoice(save) => crate::ui::phone_files::choice_op(save, form),
            Self::FirmwareDefault(save) => Ok(crate::ui::firmware::default_op(save, form)),
        }
    }

    /// Rilettura dal server da fare prima di inviare (la risposta va a
    /// [`Purpose::KeysReread`]).
    fn reread(&self) -> Option<Op> {
        match self {
            Self::Key(save) => Some(phone_keys::reread(save)),
            _ => None,
        }
    }

    /// Campi che seguono i valori di altri campi (il valore di un tasto
    /// segue il tipo).
    fn sync(&self, form: &mut Form) {
        match self {
            Self::Key(save) => phone_keys::sync(save, form),
            Self::Script(save) => scripts::sync(save, form),
            _ => {}
        }
    }

    /// Conferma da chiedere prima di inviare `op`, se serve.
    fn confirm(&self, op: &Op) -> Option<Confirm> {
        match (self, op) {
            (Self::SecurityAccess(before), Op::PlatformSecurityAccessSet { access }) => {
                security::access_confirm(before, access, op)
            }
            (Self::ScriptDecision(save), _) => Some(script_approvals::confirm(save, op)),
            (Self::ScriptDbNetwork(_), _) => security::db_network_confirm(op),
            _ => None,
        }
    }

    /// Avviso dopo l'invio riuscito (`reply`: la risposta del servizio).
    fn done(&self, form: &Form, reply: &Value) -> String {
        match self {
            Self::RejectTrunk(target) => crate::ui::platform_trunks::outcome("rifiutato", target),
            Self::RevokeTrunk(target) => crate::ui::platform_trunks::outcome("revocato", target),
            Self::SecurityNetwork => security::network_done(form),
            Self::SecurityAccess(_) => security::access_done(),
            Self::SecurityBan => security::ban_done(form),
            Self::SecuritySettings => security::settings_done(),
            Self::BackupSettings => backup::settings_done(),
            Self::BackupRestore(_) => backup::restore_done(form, reply),
            Self::Extension(save) => extensions::done(save, form),
            Self::Queue(save) => queues::done(save, form),
            Self::Trunk(save) => trunks::done(save, form),
            Self::OutboundRoute(save) => outbound_routes::done(save, form),
            Self::InboundRoute(save, _) => inbound_routes::done(save, form),
            Self::Class(save) => classes::done(save, form),
            Self::User(save) => users::done(save),
            Self::UserRoles(_) => yggdrasil_ui::users::ROLES_SAVED.to_string(),
            Self::UserPassword(_) => yggdrasil_ui::users::PASSWORD_RESET_DONE.to_string(),
            Self::Role(save, _) => roles::done(save),
            Self::Application(save, _) => applications::done(save),
            Self::ApplicationToken(_) => yggdrasil_ui::applications::TOKEN_SHOWN_TITLE.to_string(),
            Self::PersonalToken(_) => yggdrasil_ui::personal_tokens::TOKEN_SHOWN_TITLE.to_string(),
            Self::Webhook(save) => save.done(),
            Self::WebhookNetwork(_) => security::webhook_network_done(),
            Self::ScriptDbNetwork(_) => security::db_network_done(),
            Self::Vault(save) => vault::done(save),
            Self::Actuator(save) => actuators::done(save),
            Self::DynamicRoute(save) => dynamic_routes::done(save),
            Self::Script(save) => scripts::done(save),
            Self::ScriptDecision(save) => script_approvals::done(save),
            Self::ActuatorStep => String::new(),
            Self::PasswordChange => password::done(),
            Self::PlatformUser(save) => users::platform_done(save),
            Self::Pin(_) => "PIN impostato".to_string(),
            Self::DeskLogin(desk) => extensions::desk_login_done(desk, form),
            Self::PresenceStatus(number) => crate::ui::presence::status_done(number, form),
            Self::Settings => settings::done(),
            Self::Timezone => settings::timezone_done(),
            Self::Schedule(save) => schedules::done(save, form),
            Self::RouteRule(save) => route_rules::done(save),
            Self::Pricing(save) => trunk_pricing::done(save),
            Self::Sound(save) => sounds::done(save, form),
            Self::Ivr(save) => ivrs::done(save, form),
            Self::RingGroup(save) => ring_groups::done(save, form),
            Self::ParkingLot(save) => parking::done(save, form),
            Self::PageGroup(save) => paging::done(save, form),
            Self::SecretaryFilter(save) => secretary_filter::done(save),
            Self::QueueApp(save) => queues::app_done(save),
            Self::FollowMe(save) => follow_me::done(save),
            Self::Language => settings::language_done(),
            Self::Phone(_) => phones::phone_done(),
            Self::ProvisioningSettings => phones::settings_done(),
            Self::DirectorySettings => phones::directory_done(),
            Self::ProvisioningRotate(_) => phones::rotate_done(),
            Self::PlatformProvisioning => provisioning::done(),
            Self::Tftp => provisioning::tftp_done(),
            Self::Key(save) => phone_keys::done(save),
            Self::FirmwareChoice(_) => crate::ui::phone_files::choice_done(),
            Self::FirmwareDefault(_) => crate::ui::firmware::default_done(),
        }
    }

    /// Una risposta riuscita che però non ha salvato (errore di sintassi,
    /// righe dei permessi di uno script): l'errore va nel modulo, che resta
    /// aperto.
    fn rejected(&self, reply: &Value) -> Option<ManageError> {
        match self {
            Self::Script(_) => scripts::rejected(reply),
            _ => None,
        }
    }

    /// La risposta sono credenziali SIP da mostrare una volta.
    fn returns_credentials(&self) -> bool {
        matches!(self, Self::Extension(Save::Create))
    }

    /// Avvisi da mostrare in una finestra dopo un invio riuscito (il
    /// ripristino di un tenant con cose da sistemare).
    pub fn warnings(&self, reply: &Value) -> Vec<String> {
        match self {
            Self::BackupRestore(_) => backup::restore_warnings(reply),
            _ => Vec::new(),
        }
    }

    /// Righe calcolate dai valori del modulo, sotto i campi (anteprima del
    /// numero di una rotta in uscita, regola a parole).
    pub fn preview(&self, form: &Form) -> Vec<String> {
        match self {
            Self::OutboundRoute(_) => outbound_routes::preview(form),
            Self::Extension(_) => extensions::preview(form),
            Self::Schedule(save) => schedules::preview(save, form),
            Self::RouteRule(save) => route_rules::preview(save, form),
            Self::Ivr(save) => ivrs::preview(save, form),
            Self::BackupRestore(_) => backup::restore_preview(form),
            _ => Vec::new(),
        }
    }

    /// Errore del servizio sul campo che lo mostra in questo modulo: il
    /// servizio nomina il gruppo («destinations», «queue_exits»), il modulo
    /// ha un campo per destinazione.
    fn placed(&self, mut error: ManageError) -> ManageError {
        let field = match (self, error.field.as_deref()) {
            (Self::InboundRoute(..), Some("destinations"))
            | (Self::RouteRule(RuleSave::Inbound { .. }), Some("destinations" | "rules")) => {
                Some("destination_type")
            }
            (Self::QueueApp(_), Some("queue_exits")) => Some("on_timeout"),
            _ => None,
        };
        if let Some(field) = field {
            error.field = Some(field.to_string());
        }
        error
    }

    /// Campi segreti da svuotare dopo un errore (il PIN, le password): non
    /// restano nel modulo in attesa di un nuovo invio.
    fn secret_fields(&self) -> &'static [&'static str] {
        match self {
            Self::Pin(_) => &["pin"],
            Self::PasswordChange => &["current_password", "new_password", "confirm_password"],
            Self::UserPassword(_) | Self::PlatformUser(_) => &["password"],
            Self::User(Save::Create) => &["password"],
            _ => &[],
        }
    }

    /// Finestra con la password generata, mostrata una sola volta.
    fn reveal(&self, reply: &Value) -> Option<Confirm> {
        users::reveal(self, reply)
    }

    /// L'invio riuscito toglie la sessione limitata (cambio della password).
    fn unlocks(&self) -> bool {
        matches!(self, Self::PasswordChange)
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
    /// Destinazioni del modulo: il campo dell'elemento segue il tipo.
    pub editor: Option<Box<Editor>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Overlay {
    Help,
    Confirm(Confirm),
    Form(FormOverlay),
    /// Credenziali SIP appena create o rigenerate: chiusa la finestra, la
    /// TUI non le ha più.
    Credentials(SipCredentials),
    /// Token di un'applicazione appena creato: chiusa la finestra, la TUI
    /// non lo ha più. Il `Debug` non mostra il valore.
    Token(CreatedTokenView),
    /// Token personale appena creato: chiusa la finestra, la TUI non lo ha
    /// più. Il `Debug` non mostra il valore.
    PersonalToken(CreatedPersonalTokenView),
    /// Segreto di un webhook appena creato o ruotato: chiusa la finestra, la
    /// TUI non lo ha più. Il `Debug` non mostra il valore.
    Secret(CreatedSecretView),
    /// Webhook di un'applicazione: elenco, schermata del webhook e
    /// consegne. Non porta mai un segreto.
    Webhooks(Box<webhooks::WebhooksScreen>),
    /// Editor dei passi di un attuatore o di un instradamento dinamico
    /// (la modalità sta nella finestra): la lista in lavorazione, le
    /// finestre dei suoi moduli. Non porta mai un segreto.
    ActuatorSteps(Box<actuator_steps::StepsScreen>),
    /// Registro delle esecuzioni di un attuatore o di un instradamento.
    ActuatorRuns(Box<actuators::RunsScreen>),
}

/// Effetti di un tasto o di una risposta in una sezione.
#[derive(Debug, Default)]
pub struct Effects {
    pub actions: Vec<Action>,
    pub overlay: Option<Overlay>,
    pub notice: Option<Notice>,
    /// Chiamata senza conferma con l'avviso dopo la risposta riuscita
    /// (riordino delle rotte, nuova approvazione di un trunk).
    pub command: Option<(Op, String)>,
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

    pub fn command(op: Op, done: impl Into<String>) -> Self {
        Self {
            command: Some((op, done.into())),
            ..Self::default()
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
    /// Modulo di login da riproporre dopo la riconnessione per un login
    /// senza risposta.
    reconnect_login: Option<Login>,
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
            reconnect_login: None,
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
            Screen::Login(login) if login.disk.is_some() => vec![Action::StopFollow],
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
        let mut actions = effects.actions;
        if let Some((op, done)) = effects.command {
            actions.push(self.command(op, done));
        }
        actions
    }

    /// Chiamata di un comando, legata al suo avviso.
    fn command(&mut self, op: Op, done: String) -> Action {
        let id = self.next_command;
        self.next_command = self.next_command.wrapping_add(1);
        self.commands.insert(id, done);
        Action::Call {
            purpose: Purpose::Command(id),
            op,
        }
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
        let reconnect_login = self.reconnect_login.take();
        let screen = match outcome {
            ConnectOutcome::Connected(ServiceMode::Normal) => {
                if let Some(login) = reconnect_login {
                    self.set_screen(Screen::Login(login));
                    return actions;
                }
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

    pub fn on_login(&mut self, result: Result<Identity, LoginFailure>) -> Vec<Action> {
        let Screen::Login(login) = &mut self.screen else {
            return Vec::new();
        };
        match result {
            Ok(identity) => {
                let mut actions = self.leave();
                let forced = password::must_change(&identity);
                let (mut main, opened) = Main::new(identity, &self.env);
                actions.extend(opened);
                actions.extend(main.tick(self.now));
                self.set_screen(Screen::Main(Box::new(main)));
                // Password temporanea: si apre subito il solo cambio.
                if forced {
                    self.overlays.push(password::PasswordView::overlay(true));
                }
                actions
            }
            Err(LoginFailure::Disconnected) => self.connection_lost(None),
            // Come una connessione persa: si chiude e si riapre, così la
            // risposta tardiva non viene mai letta. Il modulo resta (senza
            // password) per la nuova connessione.
            Err(LoginFailure::Timeout) => {
                login.fail(SERVICE_UNAVAILABLE.to_string());
                let mut login = login.clone();
                login.disk = None;
                let mut actions = self.leave();
                self.set_screen(Screen::Connecting);
                self.reconnect_login = Some(login);
                self.connecting = true;
                actions.extend([Action::Disconnect, Action::Connect]);
                actions
            }
            Err(LoginFailure::Rejected(message)) => {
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
            Purpose::DashboardCounts
            | Purpose::Calls
            | Purpose::PlatformTrunks
            | Purpose::Security(..)
            | Purpose::Backup(..)
            | Purpose::SipTls
            | Purpose::Cdr(..)
            | Purpose::Settings
            | Purpose::Timezone
            | Purpose::Language
            | Purpose::Phones(..)
            | Purpose::Contacts(..)
            | Purpose::PlatformUsers(..)
            | Purpose::Provisioning
            | Purpose::Tftp
            | Purpose::Firmware
            | Purpose::Manage(..) => {
                let ctx = Ctx {
                    identity: &main.identity,
                    now,
                    can_stop_service: main.can_stop_service,
                    system: &main.system,
                };
                main.content.on_reply(purpose, result, &ctx)
            }
            Purpose::Webhooks(call) => {
                let screen = self.overlays.iter_mut().find_map(|overlay| match overlay {
                    Overlay::Webhooks(screen) => Some(screen),
                    _ => None,
                });
                match screen {
                    Some(screen) => screen.on_reply(call, result),
                    None => Effects::default(),
                }
            }
            Purpose::Actuator(call) => match call {
                actuators::ActuatorCall::StepsSaved(nr) => {
                    let screen = self.overlays.iter_mut().find_map(|overlay| match overlay {
                        Overlay::ActuatorSteps(screen) => Some(screen),
                        _ => None,
                    });
                    match screen {
                        Some(screen) => {
                            // L'elenco e la scheda dietro si rileggono.
                            main.refresh();
                            screen.on_saved(nr, result)
                        }
                        None => Effects::default(),
                    }
                }
                actuators::ActuatorCall::Runs(..) | actuators::ActuatorCall::Run(_) => {
                    let screen = self.overlays.iter_mut().find_map(|overlay| match overlay {
                        Overlay::ActuatorRuns(screen) => Some(screen),
                        _ => None,
                    });
                    match screen {
                        Some(screen) => screen.on_reply(call, result),
                        None => Effects::default(),
                    }
                }
            },
            Purpose::Credentials => match result.and_then(decode::<SipCredentials>) {
                Ok(credentials) => {
                    main.refresh();
                    Effects::overlay(Overlay::Credentials(credentials))
                }
                Err(error) => Effects::notice(Notice::error(error.message)),
            },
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
                    Err(error) => failure(error),
                }
            }
            Purpose::PlainHttpCheck => {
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
                let op = overlay.submit.op(&overlay.form);
                match (provisioning::plain_http_on(result), op) {
                    // Già attivo sul server: si salva come sempre.
                    (Ok(true), Ok(op)) => {
                        return vec![Action::Call {
                            purpose: Purpose::Submit,
                            op,
                        }];
                    }
                    // Spento: il modulo si chiude, la conferma invia da sé.
                    (Ok(false), Ok(op)) => {
                        self.overlays.remove(index);
                        Effects::overlay(Overlay::Confirm(provisioning::confirm(&op)))
                    }
                    (Err(error), _) | (_, Err(error)) => {
                        overlay.busy = false;
                        overlay.form.apply_error(&error);
                        Effects::default()
                    }
                }
            }
            Purpose::KeysReread => {
                let Some(Overlay::Form(overlay)) = self
                    .overlays
                    .iter_mut()
                    .rev()
                    .find(|o| matches!(o, Overlay::Form(_)))
                else {
                    return Vec::new();
                };
                let Submit::Key(save) = &overlay.submit else {
                    return Vec::new();
                };
                match phone_keys::fresh_op(save, &overlay.form, result) {
                    Ok(op) => {
                        return vec![Action::Call {
                            purpose: Purpose::Submit,
                            op,
                        }];
                    }
                    Err(error) => {
                        overlay.busy = false;
                        overlay.form.apply_error(&error);
                        Effects::default()
                    }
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
                let result = match result {
                    Ok(value) => match overlay.submit.rejected(&value) {
                        Some(error) => Err(error),
                        None => Ok(value),
                    },
                    Err(error) => Err(error),
                };
                match result {
                    Ok(value) => {
                        let done = overlay.submit.done(&overlay.form, &value);
                        let credentials = overlay.submit.returns_credentials();
                        let warnings = overlay.submit.warnings(&value);
                        let reveal = overlay.submit.reveal(&value);
                        let token = applications::created_token(&overlay.submit, &value);
                        let personal = personal_tokens::created_token(&overlay.submit, &value);
                        let webhook = match &overlay.submit {
                            Submit::Webhook(save) => Some(save.clone()),
                            _ => None,
                        };
                        let secret = webhook.as_ref().and_then(|save| save.secret(&value));
                        let unlocks = overlay.submit.unlocks();
                        self.overlays.remove(index);
                        if unlocks {
                            main.unlock();
                        }
                        main.refresh();
                        let mut effects = Effects::notice(Notice::ok(done));
                        if !warnings.is_empty() {
                            effects.overlay = Some(Overlay::Confirm(Confirm::notice(
                                "Ripristino da completare",
                                warnings,
                            )));
                        }
                        if let Some(confirm) = reveal {
                            effects.overlay = Some(Overlay::Confirm(confirm));
                        }
                        if let Some(created) = token {
                            effects.overlay = Some(Overlay::Token(created));
                        }
                        if let Some(created) = personal {
                            effects.overlay = Some(Overlay::PersonalToken(created));
                        }
                        if let Some(created) = secret {
                            effects.overlay = Some(Overlay::Secret(created));
                        }
                        if let Some(save) = webhook {
                            // La finestra dei webhook rilegge quello che è cambiato.
                            let screen = self.overlays.iter_mut().find_map(|o| match o {
                                Overlay::Webhooks(screen) => Some(screen),
                                _ => None,
                            });
                            if let Some(screen) = screen {
                                effects.actions.extend(screen.after_save(&save));
                            }
                        }
                        if credentials {
                            match decode::<SipCredentials>(value) {
                                Ok(credentials) => {
                                    effects.overlay = Some(Overlay::Credentials(credentials));
                                }
                                Err(error) => effects.notice = Some(Notice::error(error.message)),
                            }
                        }
                        effects
                    }
                    Err(error) => {
                        overlay.busy = false;
                        let error = overlay.submit.placed(error);
                        overlay.form.apply_error(&error);
                        for name in overlay.submit.secret_fields() {
                            if let Some(field) = overlay.form.field_mut(name) {
                                field.value.clear();
                            }
                        }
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
            Screen::Login(login) => login.disk.as_mut(),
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
            Screen::Login(login) => login.handle_key(key, &env),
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
                        KeyCode::Esc
                            if main.focus == Focus::Content && !main.content.handles_esc() =>
                        {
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
                        Then::Call { op, done } => vec![self.command(*op, done)],
                        Then::Reply { purpose, op } => vec![Action::Call { purpose, op: *op }],
                        Then::Credentials(op) => vec![Action::Call {
                            purpose: Purpose::Credentials,
                            op: *op,
                        }],
                        Then::Service(action) => vec![Action::Service(action)],
                        Then::Quit => self.quit(),
                        Then::Nothing => Vec::new(),
                    }
                }
            },
            Overlay::Credentials(_)
            | Overlay::Token(_)
            | Overlay::PersonalToken(_)
            | Overlay::Secret(_) => {
                if matches!(key.code, KeyCode::Esc | KeyCode::Enter) {
                    self.overlays.pop();
                }
                Vec::new()
            }
            Overlay::ActuatorSteps(screen) => match screen.handle_key(key) {
                Some(effects) => self.apply(effects),
                None => {
                    self.overlays.pop();
                    // La scheda dell'attuatore si rilegge: i passi sono cambiati.
                    if let Screen::Main(main) = &mut self.screen {
                        main.refresh();
                    }
                    Vec::new()
                }
            },
            Overlay::ActuatorRuns(screen) => match screen.handle_key(key) {
                Some(effects) => self.apply(effects),
                None => {
                    self.overlays.pop();
                    Vec::new()
                }
            },
            Overlay::Webhooks(screen) => match screen.handle_key(key) {
                Some(effects) => self.apply(effects),
                None => {
                    self.overlays.pop();
                    // La scheda dell'applicazione si rilegge: i webhook sono cambiati.
                    if let Screen::Main(main) = &mut self.screen {
                        main.refresh();
                    }
                    Vec::new()
                }
            },
            Overlay::Form(overlay) => {
                if overlay.busy {
                    return Vec::new();
                }
                match overlay.form.handle_key(key) {
                    FormEvent::None => {
                        if let Some(editor) = &overlay.editor {
                            editor.sync(&mut overlay.form);
                        }
                        overlay.submit.sync(&mut overlay.form);
                        Vec::new()
                    }
                    FormEvent::Cancel => {
                        self.overlays.pop();
                        Vec::new()
                    }
                    FormEvent::Submit => match overlay.submit.op(&overlay.form) {
                        Ok(op) => {
                            if let Some(check) = provisioning::plain_http_check(&op) {
                                // La risposta decide fra conferma e invio.
                                overlay.form.clear_errors();
                                overlay.busy = true;
                                return vec![Action::Call {
                                    purpose: Purpose::PlainHttpCheck,
                                    op: check,
                                }];
                            }
                            if let Some(check) = overlay.submit.reread() {
                                // Si salva sui dati riletti (risposta in
                                // `Purpose::KeysReread`).
                                overlay.form.clear_errors();
                                overlay.busy = true;
                                return vec![Action::Call {
                                    purpose: Purpose::KeysReread,
                                    op: check,
                                }];
                            }
                            if let Some(confirm) = overlay.submit.confirm(&op) {
                                // Il modulo si chiude: la conferma invia da sé.
                                self.overlays.pop();
                                self.overlays.push(Overlay::Confirm(confirm));
                                return Vec::new();
                            }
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
                &[crate::invocation::denied_text(&self.env.sudo_command)],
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
                Overlay::Credentials(credentials) => {
                    extensions::render_credentials(frame, credentials);
                }
                Overlay::Token(created) => applications::render_token(frame, created),
                Overlay::PersonalToken(created) => personal_tokens::render_token(frame, created),
                Overlay::Secret(created) => webhooks::render_secret(frame, created),
                Overlay::Webhooks(screen) => screen.render(frame),
                Overlay::ActuatorSteps(screen) => screen.render(frame),
                Overlay::ActuatorRuns(screen) => screen.render(frame),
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
