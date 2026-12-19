//! Guscio dopo il login: menu delle sezioni, contenuto della sezione
//! aperta e stato di Asterisk e MongoDB della barra in alto.
//!
//! Per aggiungere una sezione: una variante di [`Section`] (con etichetta e
//! voce in `TENANT_SECTIONS`), una di [`Content`] con i suoi metodi, le
//! [`Purpose`] delle sue risposte e, per i moduli, le varianti di
//! [`crate::ui::app::Submit`].

use std::time::Instant;

use crossterm::event::KeyEvent;
use ratatui::Frame;
use ratatui::text::Line;
use serde_json::Value;

use yggdrasil_ui::layout::tenant_nav;
use yggdrasil_ui::server::{ACCESS_DENIED, AccessLevel, SystemStatus};

use crate::protocol::{Identity, LogKind, ManageError, Op};
use crate::ui::app::{Action, Effects, Env, Purpose, STATUS_PERIOD, decode};
use crate::ui::backup::BackupView;
use crate::ui::calls::CallsView;
use crate::ui::cdr::CdrView;
use crate::ui::contacts::ContactsView;
use crate::ui::firmware::FirmwareView;
use crate::ui::layout::{KeyHint, muted_style, wrapped};
use crate::ui::logs::LogView;
use crate::ui::manage::ManageView;
use crate::ui::password::{PasswordView, must_change};
use crate::ui::phones::PhonesView;
use crate::ui::platform_trunks::TrunksView;
use crate::ui::poll::Poll;
use crate::ui::provisioning::ProvisioningView;
use crate::ui::security::SecurityView;
use crate::ui::settings::SettingsView;
use crate::ui::sip_tls::SipTlsPage;
use crate::ui::status::{self, StatusView};
use crate::ui::users::PlatformUsersView;

/// Voci del menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Section {
    Status,
    Extensions,
    Phones,
    Queues,
    Sounds,
    Ivrs,
    RingGroups,
    Parking,
    Paging,
    Voicemail,
    Conferences,
    Trunks,
    OutboundRoutes,
    InboundRoutes,
    Schedules,
    Classes,
    Calls,
    PlatformTrunks,
    /// Approvazioni degli script della piattaforma.
    ScriptApprovals,
    Security,
    SipTls,
    Provisioning,
    Firmware,
    Backup,
    LogAsterisk,
    LogYggdrasil,
    Cdr,
    Recordings,
    Contacts,
    Users,
    Roles,
    /// Applicazioni del tenant e loro token.
    Applications,
    /// Credenziali del tenant (portafoglio dei segreti).
    Vault,
    /// Attuatori del tenant: sequenze di passi su un numero.
    Actuators,
    /// Instradamenti dinamici del tenant: destinazioni che decidono dove va
    /// la chiamata con una sequenza di passi.
    DynamicRoutes,
    /// Script del tenant: codice JavaScript eseguito in isolamento dai
    /// passi Script.
    Scripts,
    /// Token personali del tenant (amministratore).
    PersonalTokens,
    /// I propri token personali.
    MyTokens,
    Password,
    /// Utenti dei tenant, dalla piattaforma.
    PlatformUsers,
    Settings,
}

impl Section {
    pub fn label(self) -> &'static str {
        match self {
            Self::Status => "Stato",
            Self::Extensions => "Interni",
            Self::Phones => yggdrasil_ui::phones::PAGE_TITLE,
            Self::Queues => "Code",
            Self::Sounds => "Audio",
            Self::Ivrs => "IVR",
            Self::RingGroups => "Ring group",
            Self::Parking => "Parcheggio",
            Self::Paging => "Paging",
            Self::Voicemail => "Segreteria",
            Self::Conferences => "Conferenze",
            Self::Trunks => "Trunk",
            Self::OutboundRoutes => "Rotte uscita",
            Self::InboundRoutes => "Rotte entrata",
            Self::Schedules => "Orari",
            Self::Classes => "Classi",
            Self::Calls => "Chiamate",
            Self::PlatformTrunks => "Trunk IP",
            Self::ScriptApprovals => "Approvazioni",
            Self::Security => "Sicurezza",
            Self::SipTls => yggdrasil_ui::security::SIP_TLS_TITLE,
            Self::Provisioning => yggdrasil_ui::phones::PLATFORM_TITLE,
            Self::Firmware => yggdrasil_ui::phones::FIRMWARE_PAGE_TITLE,
            Self::Backup => yggdrasil_ui::backup::PAGE_TITLE,
            Self::LogAsterisk => "Log Asterisk",
            Self::LogYggdrasil => "Log Yggdrasil",
            Self::Cdr => "CDR",
            Self::Recordings => "Registrazioni",
            Self::Contacts => yggdrasil_ui::contacts::PAGE_TITLE,
            Self::Users => yggdrasil_ui::users::USERS_TITLE,
            Self::Roles => yggdrasil_ui::users::ROLES_TITLE,
            Self::Applications => yggdrasil_ui::applications::TITLE,
            Self::Vault => yggdrasil_ui::vault::TITLE,
            Self::Actuators => yggdrasil_ui::actuators::TITLE,
            // Il menu è stretto: il titolo intero sopra il contenuto.
            Self::DynamicRoutes => "Instradamenti",
            Self::Scripts => yggdrasil_ui::scripts::TITLE,
            Self::PersonalTokens => yggdrasil_ui::personal_tokens::PAGE_TITLE_ADMIN,
            Self::MyTokens => yggdrasil_ui::personal_tokens::PAGE_TITLE_MINE,
            Self::Password => yggdrasil_ui::users::PASSWORD_TITLE,
            Self::PlatformUsers => yggdrasil_ui::users::PLATFORM_TENANTS_TITLE,
            Self::Settings => "Impostazioni",
        }
    }

    /// Titolo sopra il contenuto (il menu è stretto: lì le voci lunghe
    /// sono abbreviate).
    pub fn title(self) -> &'static str {
        match self {
            Self::OutboundRoutes => "Rotte in uscita",
            Self::InboundRoutes => "Rotte in entrata",
            Self::DynamicRoutes => yggdrasil_ui::dynamic_routes::TITLE,
            Self::Classes => "Classi di servizio",
            Self::ScriptApprovals => yggdrasil_ui::platform_scripts::TITLE,
            other => other.label(),
        }
    }
}

/// Voci del tenant in ordine, con il percorso della pagina web che
/// corrisponde (la regola dei permessi è quella di `tenant_nav`).
const TENANT_SECTIONS: &[(&str, Section)] = &[
    ("", Section::Status),
    ("admin/extensions", Section::Extensions),
    ("admin/phones", Section::Phones),
    ("admin/queues", Section::Queues),
    ("admin/sounds", Section::Sounds),
    ("admin/ivrs", Section::Ivrs),
    ("admin/ring-groups", Section::RingGroups),
    ("admin/parking", Section::Parking),
    ("admin/paging", Section::Paging),
    ("admin/trunks", Section::Trunks),
    ("admin/outbound-routes", Section::OutboundRoutes),
    ("admin/inbound-routes", Section::InboundRoutes),
    ("admin/schedules", Section::Schedules),
    ("admin/classes", Section::Classes),
    ("admin/calls", Section::Calls),
];

pub(crate) fn menu_for(identity: &Identity) -> Vec<Section> {
    match identity {
        Identity::Platform { .. } => vec![
            Section::Status,
            Section::Calls,
            Section::PlatformTrunks,
            Section::ScriptApprovals,
            Section::Security,
            Section::SipTls,
            Section::Provisioning,
            Section::Firmware,
            Section::Backup,
            Section::PlatformUsers,
            Section::LogAsterisk,
            Section::LogYggdrasil,
        ],
        Identity::Tenant {
            tenant,
            permissions,
            ..
        } => {
            // Password temporanea: solo il cambio.
            if must_change(identity) {
                return vec![Section::Password];
            }
            let allowed: Vec<String> = tenant_nav(tenant, permissions)
                .into_iter()
                .map(|item| item.href)
                .collect();
            // Come nella web (`tenant_nav`): il registro con `Cdr: Lettura`,
            // le impostazioni solo con `Cdr: Scrittura`. La sezione resta in
            // sola lettura per chi ha solo `Lettura`.
            let cdr = (permissions.cdr >= AccessLevel::Lettura).then_some(Section::Cdr);
            let settings = (permissions.cdr >= AccessLevel::Scrittura).then_some(Section::Settings);
            let mut sections: Vec<Section> = TENANT_SECTIONS
                .iter()
                .filter(|(path, _)| allowed.contains(&format!("/{tenant}/{path}")))
                .map(|(_, section)| *section)
                .collect();
            // Segreteria e conferenze seguono le altre voci di telefonia.
            let voice_sections = [
                (permissions.voicemail, Section::Voicemail),
                (permissions.conferences, Section::Conferences),
            ]
            .into_iter()
            .filter(|(level, _)| *level >= AccessLevel::Elenco)
            .map(|(_, section)| section);
            let at = sections
                .iter()
                .rposition(|section| {
                    matches!(
                        section,
                        Section::Extensions
                            | Section::Phones
                            | Section::Queues
                            | Section::Sounds
                            | Section::Ivrs
                            | Section::RingGroups
                            | Section::Parking
                            | Section::Paging
                    )
                })
                .map_or(sections.len(), |index| index + 1);
            sections.splice(at..at, voice_sections);
            // La rubrica si vede con `Contacts: Elenco`.
            sections
                .extend((permissions.contacts >= AccessLevel::Elenco).then_some(Section::Contacts));
            sections.extend(cdr);
            // Le registrazioni seguono il registro chiamate (`CallRecordings`
            // è un altro modulo: `Lettura` basta per vederle).
            sections.extend(
                (permissions.call_recordings >= AccessLevel::Lettura)
                    .then_some(Section::Recordings),
            );
            sections.extend(settings);
            // Utenti e ruoli si vedono con `Users: Elenco`; il cambio della
            // propria password è di ogni utente.
            if permissions.users >= AccessLevel::Elenco {
                sections.extend([Section::Users, Section::Roles]);
            }
            // Le applicazioni con `Applications: Elenco`, come nella web.
            sections.extend(
                (permissions.applications >= AccessLevel::Elenco).then_some(Section::Applications),
            );
            // Le credenziali con `Vault: Elenco`, come la voce del gruppo
            // «Automazioni» della web (la TUI non ha gruppi: sta qui, dopo
            // le applicazioni).
            sections.extend((permissions.vault >= AccessLevel::Elenco).then_some(Section::Vault));
            // Gli attuatori con `Actuators: Elenco`, subito dopo le
            // credenziali (gruppo «Automazioni» della web).
            sections.extend(
                (permissions.actuators >= AccessLevel::Elenco).then_some(Section::Actuators),
            );
            // Gli instradamenti dinamici con `DynamicRoutes: Elenco`, subito
            // dopo gli attuatori (come nel gruppo «Automazioni» della web).
            sections.extend(
                (permissions.dynamic_routes >= AccessLevel::Elenco)
                    .then_some(Section::DynamicRoutes),
            );
            // Gli script con `Scripts: Elenco`, subito dopo gli
            // instradamenti dinamici (come nel gruppo «Automazioni» della
            // web).
            sections
                .extend((permissions.scripts >= AccessLevel::Elenco).then_some(Section::Scripts));
            // Token personali: l'elenco del tenant con `Users: Elenco`; «I
            // miei token» sono di ogni utente (la TUI non ha il gruppo
            // «Personale»: la voce sta prima del cambio password).
            sections.extend(
                (permissions.users >= AccessLevel::Elenco).then_some(Section::PersonalTokens),
            );
            sections.push(Section::MyTokens);
            sections.push(Section::Password);
            sections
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
    pub(crate) poll: Poll,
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
    Security(SecurityView),
    Provisioning(ProvisioningView),
    Firmware(Box<FirmwareView>),
    Phones(Box<PhonesView>),
    Contacts(Box<ContactsView>),
    Password(PasswordView),
    PlatformUsers(Box<PlatformUsersView>),
    Backup(BackupView),
    SipTls(SipTlsPage),
    /// Interni, code, audio, IVR, ring group, trunk, rotte, orari e classi
    /// del tenant.
    Manage(Box<ManageView>),
    Cdr(Box<CdrView>),
    Settings(SettingsView),
    /// Nessuna sezione ammessa dai permessi.
    Empty,
}

impl Content {
    pub(crate) fn open(section: Section) -> (Self, Vec<Action>) {
        if let Some(view) = ManageView::open(section) {
            return (Self::Manage(Box::new(view)), Vec::new());
        }
        match section {
            Section::Status => (Self::Status(StatusView::new()), Vec::new()),
            Section::Calls => (Self::Calls(CallsView::new()), Vec::new()),
            Section::PlatformTrunks => (Self::PlatformTrunks(TrunksView::new()), Vec::new()),
            Section::Security => (Self::Security(SecurityView::new()), Vec::new()),
            Section::Provisioning => (Self::Provisioning(ProvisioningView::new()), Vec::new()),
            Section::Firmware => (Self::Firmware(Box::default()), Vec::new()),
            Section::Phones => (Self::Phones(Box::default()), Vec::new()),
            Section::Contacts => (Self::Contacts(Box::default()), Vec::new()),
            Section::Password => (Self::Password(PasswordView::new()), Vec::new()),
            Section::PlatformUsers => (Self::PlatformUsers(Box::default()), Vec::new()),
            Section::Backup => (Self::Backup(BackupView::new()), Vec::new()),
            Section::SipTls => (Self::SipTls(SipTlsPage::new()), Vec::new()),
            Section::LogAsterisk => (
                Self::Log(LogKind::Asterisk, LogView::default()),
                vec![Action::Subscribe(LogKind::Asterisk)],
            ),
            Section::LogYggdrasil => (
                Self::Log(LogKind::Yggdrasil, LogView::default()),
                vec![Action::Subscribe(LogKind::Yggdrasil)],
            ),
            Section::Cdr => (Self::Cdr(Box::default()), Vec::new()),
            Section::Settings => (Self::Settings(SettingsView::new()), Vec::new()),
            // Le sezioni di gestione sono aperte sopra.
            Section::Extensions
            | Section::Queues
            | Section::Sounds
            | Section::Ivrs
            | Section::RingGroups
            | Section::Parking
            | Section::Paging
            | Section::Voicemail
            | Section::Conferences
            | Section::Recordings
            | Section::Trunks
            | Section::OutboundRoutes
            | Section::InboundRoutes
            | Section::Schedules
            | Section::Classes
            | Section::Users
            | Section::Roles
            | Section::Applications
            | Section::Vault
            | Section::Actuators
            | Section::DynamicRoutes
            | Section::Scripts
            | Section::ScriptApprovals
            | Section::PersonalTokens
            | Section::MyTokens => (Self::Empty, Vec::new()),
        }
    }

    /// Azioni per lasciare la sezione.
    pub(crate) fn close(&self) -> Vec<Action> {
        match self {
            Self::Log(kind, _) => vec![Action::Unsubscribe(*kind)],
            _ => Vec::new(),
        }
    }

    pub(crate) fn tick(&mut self, ctx: &Ctx) -> Vec<Action> {
        match self {
            Self::Status(view) => view.tick(ctx),
            Self::Calls(view) => view.tick(ctx),
            Self::PlatformTrunks(view) => view.tick(ctx),
            Self::Security(view) => view.tick(ctx),
            Self::Provisioning(view) => view.tick(),
            Self::Firmware(view) => view.tick(),
            Self::Phones(view) => view.tick(ctx),
            Self::Contacts(view) => view.tick(),
            Self::PlatformUsers(view) => view.tick(),
            Self::Backup(view) => view.tick(ctx),
            Self::SipTls(view) => view.tick(ctx),
            Self::Manage(view) => view.tick(ctx),
            Self::Cdr(view) => view.tick(),
            Self::Settings(view) => view.tick(),
            Self::Password(_) | Self::Log(..) | Self::Empty => Vec::new(),
        }
    }

    pub(crate) fn refresh(&mut self) {
        match self {
            Self::Status(view) => view.refresh(),
            Self::Calls(view) => view.refresh(),
            Self::PlatformTrunks(view) => view.refresh(),
            Self::Security(view) => view.refresh(),
            Self::Provisioning(view) => view.refresh(),
            Self::Firmware(view) => view.refresh(),
            Self::Phones(view) => view.refresh(),
            Self::Contacts(view) => view.refresh(),
            Self::PlatformUsers(view) => view.refresh(),
            Self::Backup(view) => view.refresh(),
            Self::SipTls(view) => view.refresh(),
            Self::Manage(view) => view.refresh(),
            Self::Cdr(view) => view.refresh(),
            Self::Settings(view) => view.refresh(),
            Self::Password(_) | Self::Log(..) | Self::Empty => {}
        }
    }

    /// Il contenuto riceve testo: tutti i tasti vanno a lui.
    pub fn captures_input(&self) -> bool {
        match self {
            Self::Log(_, view) => view.editing(),
            Self::Manage(view) => view.captures_input(),
            Self::Cdr(view) => view.captures_input(),
            Self::Contacts(view) => view.captures_input(),
            Self::PlatformUsers(view) => view.captures_input(),
            _ => false,
        }
    }

    /// `Esc` serve al contenuto (chiude un dettaglio o una ricerca) invece
    /// di tornare al menu.
    pub fn handles_esc(&self) -> bool {
        match self {
            Self::Manage(view) => view.handles_esc(),
            Self::Phones(view) => view.handles_esc(),
            Self::Contacts(view) => view.handles_esc(),
            Self::PlatformUsers(view) => view.handles_esc(),
            Self::Cdr(view) => view.handles_esc(),
            _ => false,
        }
    }

    pub(crate) fn handle_key(&mut self, key: KeyEvent, ctx: &Ctx) -> Effects {
        match self {
            Self::Status(view) => view.handle_key(key, ctx),
            Self::Calls(view) => view.handle_key(key),
            Self::PlatformTrunks(view) => view.handle_key(key),
            Self::Security(view) => view.handle_key(key),
            Self::Provisioning(view) => view.handle_key(key),
            Self::Firmware(view) => view.handle_key(key),
            Self::Phones(view) => view.handle_key(key, ctx),
            Self::Contacts(view) => view.handle_key(key, ctx),
            Self::Password(view) => view.handle_key(key, must_change(ctx.identity)),
            Self::PlatformUsers(view) => view.handle_key(key),
            Self::Backup(view) => view.handle_key(key),
            Self::SipTls(view) => view.handle_key(key),
            Self::Manage(view) => view.handle_key(key, ctx),
            Self::Log(_, view) => {
                view.handle_key(key);
                Effects::default()
            }
            Self::Cdr(view) => view.handle_key(key),
            Self::Settings(view) => view.handle_key(key, ctx),
            Self::Empty => Effects::default(),
        }
    }

    pub(crate) fn on_reply(
        &mut self,
        purpose: Purpose,
        result: Result<Value, ManageError>,
        ctx: &Ctx,
    ) -> Effects {
        match (self, purpose) {
            (Self::Status(view), Purpose::DashboardCounts) => view.on_counts(result, ctx),
            (Self::Calls(view), Purpose::Calls) => view.on_reply(result, ctx.now),
            (Self::PlatformTrunks(view), Purpose::PlatformTrunks) => view.on_reply(result),
            (Self::Security(view), Purpose::Security(tab)) => view.on_reply(tab, result),
            (Self::Provisioning(view), Purpose::Provisioning) => view.on_reply(result),
            (Self::Provisioning(view), Purpose::Tftp) => view.on_tftp_reply(result),
            (Self::Firmware(view), Purpose::Firmware) => view.on_reply(result),
            (Self::Phones(view), Purpose::Phones(call)) => return view.on_reply(call, result),
            (Self::Contacts(view), Purpose::Contacts(call)) => return view.on_reply(call, result),
            (Self::PlatformUsers(view), Purpose::PlatformUsers(_)) => return view.on_reply(result),
            (Self::Backup(view), Purpose::Backup(call)) => return view.on_reply(call, result),
            (Self::SipTls(view), Purpose::SipTls) => view.on_reply(result),
            (Self::Cdr(view), Purpose::Cdr(fetch)) => return view.on_reply(fetch, result),
            (Self::Settings(view), Purpose::Settings) => view.on_reply(result),
            (Self::Settings(view), Purpose::Timezone) => view.on_timezone(result),
            (Self::Settings(view), Purpose::Language) => view.on_language(result),
            (Self::Manage(view), Purpose::Manage(section, fetch)) if view.section() == section => {
                return view.on_reply(fetch, result);
            }
            // Risposta di una sezione già lasciata.
            _ => {}
        }
        Effects::default()
    }

    pub fn keys(&self, ctx: &Ctx) -> Vec<KeyHint> {
        match self {
            Self::Status(_) => status::keys(ctx),
            Self::Calls(view) => view.keys(),
            Self::PlatformTrunks(view) => view.keys(),
            Self::Security(view) => view.keys(),
            Self::Provisioning(view) => view.keys(),
            Self::Firmware(view) => view.keys(),
            Self::Phones(view) => view.keys(),
            Self::Contacts(view) => view.keys(ctx),
            Self::Password(view) => view.keys(),
            Self::PlatformUsers(view) => view.keys(),
            Self::Backup(view) => view.keys(),
            Self::SipTls(view) => view.keys(),
            Self::Manage(view) => view.keys(ctx),
            Self::Log(_, view) => view.keys(),
            Self::Cdr(view) => view.keys(),
            Self::Settings(view) => view.keys(ctx),
            Self::Empty => Vec::new(),
        }
    }

    pub fn render(&self, frame: &mut Frame, area: ratatui::layout::Rect, ctx: &Ctx) {
        match self {
            Self::Status(view) => view.render(frame, area, ctx),
            Self::Calls(view) => view.render(frame, area, ctx),
            Self::PlatformTrunks(view) => view.render(frame, area),
            Self::Security(view) => view.render(frame, area),
            Self::Provisioning(view) => view.render(frame, area),
            Self::Firmware(view) => view.render(frame, area),
            Self::Phones(view) => view.render(frame, area),
            Self::Contacts(view) => view.render(frame, area, ctx),
            Self::Password(view) => view.render(frame, area, must_change(ctx.identity)),
            Self::PlatformUsers(view) => view.render(frame, area),
            Self::Backup(view) => view.render(frame, area),
            Self::SipTls(view) => view.render(frame, area),
            Self::Manage(view) => view.render(frame, area, ctx),
            Self::Log(_, view) => view.render(frame, area),
            Self::Cdr(view) => view.render(frame, area),
            Self::Settings(view) => view.render(frame, area, ctx),
            Self::Empty => frame.render_widget(
                wrapped(Line::styled(
                    "Nessuna sezione disponibile con i tuoi permessi.",
                    muted_style(),
                )),
                area,
            ),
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
    pub(crate) fn new(identity: Identity, env: &Env) -> (Self, Vec<Action>) {
        let menu = menu_for(&identity);
        let first = menu.first().copied();
        let (enabled, can_stop_service) = match &identity {
            Identity::Platform { .. } => (true, env.is_root && env.init.is_some()),
            Identity::Tenant { permissions, .. } => (
                permissions.stato >= AccessLevel::Lettura && !must_change(&identity),
                false,
            ),
        };
        let (content, actions) = match first {
            Some(first) => Content::open(first),
            None => (Content::Empty, Vec::new()),
        };
        let first = first.unwrap_or(Section::Status);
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

    pub(crate) fn ctx(&self, now: Instant) -> Ctx<'_> {
        Ctx {
            identity: &self.identity,
            now,
            can_stop_service: self.can_stop_service,
            system: &self.system,
        }
    }

    pub(crate) fn platform(&self) -> bool {
        matches!(self.identity, Identity::Platform { .. })
    }

    pub(crate) fn tick(&mut self, now: Instant) -> Vec<Action> {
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

    pub(crate) fn open_section(&mut self, section: Section, now: Instant) -> Vec<Action> {
        let mut actions = self.content.close();
        let (content, opened) = Content::open(section);
        self.content = content;
        self.open = section;
        actions.extend(opened);
        actions.extend(self.tick(now));
        actions
    }

    /// Password cambiata: la sessione non è più limitata, il menu torna
    /// intero.
    pub(crate) fn unlock(&mut self) {
        if let Identity::Tenant {
            must_change_password,
            permissions,
            ..
        } = &mut self.identity
        {
            *must_change_password = false;
            self.system.enabled = permissions.stato >= AccessLevel::Lettura;
        }
        self.menu = menu_for(&self.identity);
        self.cursor = self
            .menu
            .iter()
            .position(|section| *section == Section::Password)
            .unwrap_or(0);
    }

    pub(crate) fn refresh(&mut self) {
        self.system.poll.force();
        self.content.refresh();
    }

    /// Con `timed_out` (il servizio non ha risposto, per esempio MongoDB
    /// giù) lo stato vecchio non vale più: "Stato non disponibile".
    pub(crate) fn on_system_status(&mut self, result: Result<Value, ManageError>, timed_out: bool) {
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
