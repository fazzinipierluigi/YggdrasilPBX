//! Test di contratto della TUI (Task 11, W5): ogni `Op` del canale locale
//! si esegue davvero sul canale e la risposta si decodifica nel tipo che la
//! TUI usa per quella `Op`. La tabella `Op` → tipo ([`tui_reply`]) è un
//! `match` esaustivo senza `_`: un `Op` nuovo non compila finché non ha la
//! sua riga. Le `Op` che il servizio di prova non può eseguire (Asterisk
//! vivo, cartelle fisse fuori dalla sandbox) sono segnate con il motivo.

use std::collections::{BTreeMap, BTreeSet};
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use yggdrasil_acl::{Level, Module};
use yggdrasil_db::{TenantSlug, TenantStatus};
use yggdrasil_server::TenantContext;
use yggdrasil_server::services::astdb::{
    AstDb, AstDbFuture, DndOp, DndReply, HotDesk, QueueMemberState, QueueOp, QueueState,
};
use yggdrasil_server::webhooks::net::DestinationPolicy;
use yggdrasil_tui::ui::actuators::Actuators;
use yggdrasil_tui::ui::applications::Applications;
use yggdrasil_tui::ui::classes::Classes;
use yggdrasil_tui::ui::conferences::Conferences;
use yggdrasil_tui::ui::dynamic_routes::DynamicRoutes;
use yggdrasil_tui::ui::extensions::Extensions;
use yggdrasil_tui::ui::inbound_routes::InboundRoutes;
use yggdrasil_tui::ui::ivrs::Ivrs;
use yggdrasil_tui::ui::manage::Kind;
use yggdrasil_tui::ui::outbound_routes::OutboundRoutes;
use yggdrasil_tui::ui::paging::Paging;
use yggdrasil_tui::ui::parking::Parking;
use yggdrasil_tui::ui::personal_tokens::{MyTokens, PersonalTokens};
use yggdrasil_tui::ui::queues::Queues;
use yggdrasil_tui::ui::recordings::Recordings;
use yggdrasil_tui::ui::ring_groups::RingGroups;
use yggdrasil_tui::ui::roles::Roles;
use yggdrasil_tui::ui::schedules::Schedules;
use yggdrasil_tui::ui::script_approvals::ScriptApprovals;
use yggdrasil_tui::ui::scripts::Scripts;
use yggdrasil_tui::ui::sounds::Sounds;
use yggdrasil_tui::ui::trunks::Trunks;
use yggdrasil_tui::ui::users::Users;
use yggdrasil_tui::ui::vault::Vault;
use yggdrasil_tui::ui::voicemail::Voicemail;
use yggdrasil_tui::{
    FirmwareChoice, Op, ParticipantAction, RecordOptions, RecordOptionsView, RecordTarget,
    RoomAction, Secret, ServerMsg, ServiceMode,
};
use yggdrasil_ui::contacts::{CallerNameMode, ImportMode};
use yggdrasil_ui::server::{
    self as ui, AccessLevel, BackupStatusView, BansView, CallsSnapshot, CdrPage, CheckRow,
    ContactDetail, ContactSettingsView, ContactsView, CreatedPersonalTokenView, CreatedSecretView,
    CreatedTokenView, CreatedUserView, DeliveriesPage, DeliveryDetailView, DestinationChoices,
    DirectorySettingsView, EventView, ExtensionChoices, ExtensionUsage, FollowMeView,
    InboundFormOptions, KeyErrorRow, LinkableUserView, LookupOutcome, MemberOption, ModuleView,
    NetworksView, OutboundFormOptions, PageGroupChoices, ParkingLiveView, PasswordResetView,
    PlatformCounts, PlatformTenantUsersView, PlatformTrunkRow, PresenceRow, PresenceView,
    QueueAppForm, QueueLiveView, QueueUsage, RefusedExit, RestoreDoneView, RouteOption,
    SavedContact, SecretaryFilterView, SipCredentials, SipTlsView, SystemStatus, TenantCounts,
    TenantSettingsForm, TftpSettingsView, TrunkUsage, WebhookDetail, WebhookNetworkRow,
    WebhooksView,
};
use yggdrasil_wire::firmware::LibraryWithDefaults;
use yggdrasil_wire::phone_files::{
    FileTemplateRow, FileTemplateView, FirmwareRow, TemplatePreview,
};
use yggdrasil_wire::phone_keys::{ModelRow, PhoneKeysView, TemplateRow, TemplateView};
use yggdrasil_wire::phones::{PhoneDetailWithPreview, PhoneRow, ProvisioningView, UnknownRow};
use yggdrasil_wire::provisioning::PlatformProvisioning;

use crate::common;
use crate::tui_channel::{
    Client, Service, add_extension, add_firmware, add_tenant, add_user, app_input,
    asterisk_document, contact_payload, directory_form, key_row, message_ref, my_token_input,
    phone_form, put_message, role_input, start_with_state, state_with, token_input, user_input,
    wait_for_backup, webhook_input, webhook_sink,
};

// --- Tabella `Op` → tipo della TUI -----------------------------------------

/// Controllo della risposta: la decodifica nel tipo (o nei tipi) della TUI.
type Check = fn(&Value) -> Result<(), String>;

/// Che cosa fa la TUI con la risposta di un'`Op`.
enum Reply {
    /// La decodifica con `Check` (tutti i tipi in cui la legge).
    Decode(Check),
    /// Non la legge: le basta l'esito (riuscita o errore).
    NoPayload,
    /// Il servizio di prova non la può eseguire: il motivo.
    NotExecutable(&'static str),
}

fn decodes<T: DeserializeOwned>(value: &Value) -> Result<(), String> {
    serde_json::from_value::<T>(value.clone())
        .map(|_| ())
        .map_err(|error| format!("{}: {error}", std::any::type_name::<T>()))
}

type List<K> = <K as Kind>::List;
/// Il dettaglio di una sezione di gestione si legge come `Option`: `null`
/// è l'elemento sparito.
type Detail<K> = Option<<K as Kind>::Detail>;
type Extra<K> = <K as Kind>::Extra;

const ARI: &str = "comando sulla sala viva via l'applicazione ARI dei servizi di chiamata \
                   (`ServicesShared::conference_control`): il servizio di prova non ha un \
                   Asterisk a cui collegarla, risponde sempre Unavailable";
const IMPORT_DIR: &str = "legge dalla cartella fissa /srv/yggdrasil-import/<slug>, fuori dalla \
                          sandbox del test (il percorso non è configurabile nello stato)";

/// Il tipo in cui la TUI decodifica la risposta di ogni `Op` (cercato negli
/// schermi di `yggdrasil-tui`: `decode::<T>`, `Kind::List`/`Detail`/`Extra`,
/// le letture dei moduli e degli invii). Esaustivo, senza `_`.
fn tui_reply(op: &Op) -> Reply {
    use Reply::{Decode, NoPayload, NotExecutable};
    match op {
        Op::TenantSystemStatus | Op::PlatformSystemStatus => Decode(decodes::<SystemStatus>),
        Op::AsteriskStart | Op::AsteriskStop => NoPayload,

        Op::ExtensionsList => Decode(decodes::<List<Extensions>>),
        Op::ExtensionGet { .. } => Decode(decodes::<Detail<Extensions>>),
        Op::ExtensionBlockers { .. } => Decode(decodes::<ExtensionUsage>),
        // Credenziali SIP mostrate una volta (`Submit::Extension(Create)`).
        Op::ExtensionCreate { .. } => Decode(decodes::<SipCredentials>),
        // La TUI non la manda (salva con `ExtensionSave`).
        Op::ExtensionUpdate { .. } => NoPayload,
        Op::ExtensionDelete { .. } => NoPayload,
        Op::ExtensionRegeneratePassword { .. } => Decode(decodes::<SipCredentials>),
        Op::ExtensionFormOptions => Decode(decodes::<ExtensionChoices>),
        Op::ExtensionSave { .. } => NoPayload,
        Op::ExtensionSetPin { .. } | Op::ExtensionClearPin { .. } => NoPayload,
        // Il modulo dell'interno scarta una risposta `null`.
        Op::ExtensionLinkableUsers => Decode(decodes::<Option<Vec<LinkableUserView>>>),
        // La TUI non la manda (la usa `ExtensionSaveLinked` nel servizio).
        Op::ExtensionLinkSet { .. } => NoPayload,
        Op::ExtensionSaveLinked { .. } => NoPayload,
        Op::DeskLogin { .. } | Op::DeskLogout { .. } => NoPayload,

        Op::ClassesList => Decode(decodes::<List<Classes>>),
        Op::ClassGet { .. } => Decode(decodes::<Detail<Classes>>),
        Op::ClassRouteOptions => Decode(decodes::<Vec<RouteOption>>),
        Op::ClassCreate { .. } | Op::ClassUpdate { .. } | Op::ClassDelete { .. } => NoPayload,

        Op::QueuesList => Decode(decodes::<List<Queues>>),
        Op::QueueGet { .. } => Decode(decodes::<Detail<Queues>>),
        Op::QueueBlockers { .. } => Decode(decodes::<QueueUsage>),
        Op::QueueMemberOptions => Decode(decodes::<Vec<MemberOption>>),
        Op::QueueCreate { .. } | Op::QueueUpdate { .. } | Op::QueueDelete { .. } => NoPayload,

        Op::TrunksList => Decode(decodes::<List<Trunks>>),
        Op::TrunkGet { .. } => Decode(decodes::<Detail<Trunks>>),
        Op::TrunkBlockers { .. } => Decode(decodes::<TrunkUsage>),
        Op::TrunkCreate { .. }
        | Op::TrunkUpdate { .. }
        | Op::TrunkDelete { .. }
        | Op::TrunkRequestApproval { .. } => NoPayload,
        Op::TrunkPricing { .. } => Decode(decodes::<Extra<Trunks>>),
        Op::TrunkTariffSet { .. } | Op::TrunkLimitSet { .. } => NoPayload,

        // Anche la lista degli orari delle regole (`route_rules`).
        Op::SchedulesList => Decode(decodes::<List<Schedules>>),
        Op::ScheduleGet { .. } => Decode(decodes::<Detail<Schedules>>),
        Op::SchedulePreview { .. } => Decode(decodes::<Extra<Schedules>>),
        Op::ScheduleCreate { .. }
        | Op::ScheduleUpdate { .. }
        | Op::ScheduleDelete { .. }
        | Op::ScheduleCreateHolidays { .. } => NoPayload,

        Op::OutboundRoutesList => Decode(decodes::<List<OutboundRoutes>>),
        Op::OutboundRouteGet { .. } => Decode(decodes::<Detail<OutboundRoutes>>),
        Op::OutboundRouteOptions => Decode(decodes::<OutboundFormOptions>),
        Op::OutboundRouteCreate { .. }
        | Op::OutboundRouteUpdate { .. }
        | Op::OutboundRouteDelete { .. }
        | Op::OutboundRouteMove { .. } => NoPayload,
        Op::InboundRoutesList => Decode(decodes::<List<InboundRoutes>>),
        Op::InboundRouteGet { .. } => Decode(decodes::<Detail<InboundRoutes>>),
        Op::InboundRouteOptions => Decode(decodes::<InboundFormOptions>),
        Op::InboundRouteCreate { .. }
        | Op::InboundRouteUpdate { .. }
        | Op::InboundRouteDelete { .. } => NoPayload,
        Op::InboundRouteRules { .. } => Decode(decodes::<Extra<InboundRoutes>>),
        Op::InboundRulesSet { .. } | Op::InboundRulesReorder { .. } => NoPayload,
        Op::OutboundRouteRules { .. } => Decode(decodes::<Extra<OutboundRoutes>>),
        Op::OutboundRulesSet { .. }
        | Op::OutboundRulesReorder { .. }
        | Op::OutboundFallbackSet { .. } => NoPayload,

        Op::ActiveCallsList | Op::PlatformActiveCalls => Decode(decodes::<CallsSnapshot>),
        Op::TenantDashboardCounts => Decode(decodes::<TenantCounts>),
        Op::PlatformDashboardCounts => Decode(decodes::<PlatformCounts>),
        Op::PlatformIpTrunks => Decode(decodes::<Vec<PlatformTrunkRow>>),
        Op::PlatformTrunkApprove { .. }
        | Op::PlatformTrunkReject { .. }
        | Op::PlatformTrunkRevoke { .. } => NoPayload,

        Op::PlatformSecurityNetworks => Decode(decodes::<NetworksView>),
        Op::PlatformSecurityNetworkAdd { .. }
        | Op::PlatformSecurityNetworkRemove { .. }
        | Op::PlatformSecurityAccessSet { .. } => NoPayload,
        Op::PlatformSecurityBans { .. } => Decode(decodes::<BansView>),
        Op::PlatformSecurityBanAdd { .. } | Op::PlatformSecurityBanRemove { .. } => NoPayload,
        Op::PlatformSecurityEvents => Decode(decodes::<Vec<EventView>>),
        Op::PlatformSecuritySettingsSet { .. } => NoPayload,
        Op::PlatformSecurityCheck => Decode(decodes::<Vec<CheckRow>>),

        Op::PlatformBackupStatus => Decode(decodes::<BackupStatusView>),
        Op::PlatformBackupSettingsSet { .. } | Op::PlatformBackupDelete { .. } => NoPayload,
        // Il nome del file avviato (`BackupCall::Run`).
        Op::PlatformBackupRun => Decode(decodes::<String>),
        // Avviso e avvisi da sistemare (`backup::restore_done`/`_warnings`).
        Op::PlatformBackupRestore { .. } => Decode(decodes::<RestoreDoneView>),

        Op::SipTlsGet => Decode(decodes::<SipTlsView>),
        // Comandi con l'avviso fisso: la vista risposta non si legge.
        Op::SipTlsSet { .. } | Op::SipTlsReload => NoPayload,

        Op::CdrSearch { .. } => Decode(decodes::<CdrPage>),
        Op::CdrSetView { .. } => NoPayload,
        Op::TenantSettingsGet => Decode(decodes::<TenantSettingsForm>),
        Op::TenantSettingsUpdate { .. } => NoPayload,
        Op::TenantTimezoneGet => Decode(decodes::<String>),
        Op::TenantTimezoneSet { .. } => NoPayload,

        Op::SoundsList => Decode(decodes::<List<Sounds>>),
        // Dettaglio e blocchi dell'eliminazione.
        Op::SoundGet { .. } => Decode(decodes::<Detail<Sounds>>),
        Op::SoundCreate { .. } | Op::SoundUpdate { .. } | Op::SoundDelete { .. } => NoPayload,
        Op::SoundUploadPath { .. } => NotExecutable(IMPORT_DIR),

        Op::IvrsList => Decode(decodes::<List<Ivrs>>),
        Op::IvrGet { .. } => Decode(decodes::<Detail<Ivrs>>),
        Op::IvrOptions => Decode(decodes::<DestinationChoices>),
        Op::IvrSave { .. } | Op::IvrDelete { .. } => NoPayload,
        Op::RingGroupsList => Decode(decodes::<List<RingGroups>>),
        Op::RingGroupGet { .. } => Decode(decodes::<Detail<RingGroups>>),
        Op::RingGroupOptions => Decode(decodes::<DestinationChoices>),
        Op::RingGroupSave { .. } | Op::RingGroupDelete { .. } => NoPayload,
        Op::QueueAppGet { .. } => Decode(decodes::<Option<QueueAppForm>>),
        Op::QueueAppOptions => Decode(decodes::<DestinationChoices>),
        Op::QueueAppSave { .. } => NoPayload,
        Op::QueueLive { .. } => Decode(decodes::<QueueLiveView>),
        Op::QueueAgentAction { .. } => NoPayload,
        Op::FollowMeGet { .. } => Decode(decodes::<FollowMeView>),
        // Scelte del modulo di un passo e del filtro segretaria.
        Op::FollowMeOptions => Decode(decodes::<DestinationChoices>),
        Op::FollowMeSave { .. } | Op::FollowMeClear { .. } | Op::FollowMeSetActive { .. } => {
            NoPayload
        }
        // Colonna «DND» dell'elenco degli interni.
        Op::PresenceList => Decode(decodes::<Vec<PresenceRow>>),
        Op::PresenceGet { .. } => Decode(decodes::<Option<PresenceView>>),
        Op::PresenceSetDnd { .. } | Op::PresenceSetStatus { .. } => NoPayload,
        Op::ParkingLotsList => Decode(decodes::<List<Parking>>),
        Op::ParkingLotGet { .. } => Decode(decodes::<Detail<Parking>>),
        Op::ParkingLotOptions => Decode(decodes::<DestinationChoices>),
        Op::ParkingLotSave { .. } | Op::ParkingLotDelete { .. } => NoPayload,
        Op::ParkingLive { .. } => Decode(decodes::<ParkingLiveView>),
        Op::PageGroupsList => Decode(decodes::<List<Paging>>),
        Op::PageGroupGet { .. } => Decode(decodes::<Detail<Paging>>),
        Op::PageGroupOptions => Decode(decodes::<PageGroupChoices>),
        Op::PageGroupSave { .. } | Op::PageGroupDelete { .. } => NoPayload,
        Op::SecretaryFilterGet { .. } => Decode(decodes::<SecretaryFilterView>),
        Op::SecretaryFilterSave { .. }
        | Op::SecretaryFilterClear { .. }
        | Op::SecretaryFilterSetActive { .. } => NoPayload,
        Op::TrunkForeignCliSet { .. } => NoPayload,
        Op::TenantLanguageGet => Decode(decodes::<String>),
        Op::TenantLanguageSet { .. } => NoPayload,
        Op::InboundRouteRefused { .. } => Decode(decodes::<Vec<RefusedExit>>),

        Op::VoicemailBoxesList => Decode(decodes::<List<Voicemail>>),
        Op::VoicemailMessages { .. } => Decode(decodes::<Detail<Voicemail>>),
        Op::VoicemailMarkRead { .. } | Op::VoicemailMessageDelete { .. } => NoPayload,
        Op::ConferenceRoomsList => Decode(decodes::<List<Conferences>>),
        Op::ConferenceLive { .. } => Decode(decodes::<Detail<Conferences>>),
        Op::ConferenceParticipant { .. } | Op::ConferenceRoomAction { .. } => NotExecutable(ARI),
        Op::RecordingsList => Decode(decodes::<List<Recordings>>),
        Op::RecordingGet { .. } => Decode(decodes::<Detail<Recordings>>),
        Op::RecordingDelete { .. } => NoPayload,
        Op::RecordOptionsGet { .. } => Decode(decodes::<RecordOptionsView>),
        Op::RecordOptionsSet { .. } | Op::RecordedSave { .. } => NoPayload,

        Op::PhonesList => Decode(decodes::<Vec<PhoneRow>>),
        // Dettaglio e modulo di modifica.
        Op::PhoneGet { .. } => Decode(decodes::<PhoneDetailWithPreview>),
        Op::PhoneCreate { .. } | Op::PhoneUpdate { .. } | Op::PhoneDelete { .. } => NoPayload,
        Op::ProvisioningGet => Decode(decodes::<ProvisioningView>),
        Op::ProvisioningSet { .. } | Op::ProvisioningRotate { .. } => NoPayload,
        Op::ProvisioningUnknownList => Decode(decodes::<Vec<UnknownRow>>),
        Op::ProvisioningUnknownDelete { .. } => NoPayload,
        // Anche la rilettura prima di salvare con l'HTTP in chiaro.
        Op::PlatformProvisioningGet => Decode(decodes::<PlatformProvisioning>),
        Op::PlatformProvisioningSet { .. } => NoPayload,
        Op::TftpGet => Decode(decodes::<TftpSettingsView>),
        Op::TftpSet { .. } => NoPayload,
        Op::PhoneModels => Decode(decodes::<Vec<ModelRow>>),
        Op::PhoneKeysGet { .. } => Decode(decodes::<PhoneKeysView>),
        // «Personalizza partendo dal modello»: i tasti salvati e `skipped`.
        Op::PhoneKeysSet { .. } => Decode(|value| {
            decodes::<PhoneKeysView>(value)?;
            match value.get("skipped") {
                Some(skipped) => decodes::<Vec<KeyErrorRow>>(skipped),
                None => Ok(()),
            }
        }),
        Op::PhoneTemplatesList => Decode(decodes::<Vec<TemplateRow>>),
        Op::PhoneTemplateGet { .. } => Decode(decodes::<Option<TemplateView>>),
        Op::PhoneTemplateSet { .. } | Op::PhoneTemplateDelete { .. } => NoPayload,
        Op::PhoneFilesList => Decode(decodes::<Vec<FileTemplateRow>>),
        Op::PhoneFileGet { .. } => Decode(decodes::<FileTemplateView>),
        Op::PhoneFilePreview { .. } => Decode(decodes::<TemplatePreview>),
        Op::PhoneFileDelete { .. } => NoPayload,
        Op::FirmwareList => Decode(decodes::<Vec<FirmwareRow>>),
        Op::FirmwareChoiceSet { .. } => NoPayload,
        Op::FirmwareLibrary => Decode(decodes::<LibraryWithDefaults>),
        Op::FirmwareDefaultSet { .. } | Op::FirmwareDelete { .. } => NoPayload,

        Op::ContactsList { .. } => Decode(decodes::<ContactsView>),
        Op::ContactGet { .. } => Decode(decodes::<ContactDetail>),
        Op::ContactSave { .. } => Decode(decodes::<SavedContact>),
        Op::ContactDelete { .. } | Op::ContactsDelete { .. } => NoPayload,
        Op::ContactLookup { .. } => Decode(decodes::<LookupOutcome>),
        Op::ContactsImportPath { .. } => NotExecutable(IMPORT_DIR),
        Op::ContactsExportPath { .. } => NotExecutable(
            "scrive nella cartella fissa /var/lib/yggdrasil/exports/<slug>, fuori dalla \
             sandbox del test (il percorso non è configurabile nello stato)",
        ),
        // Lettura e salvataggio rispondono con la vista (`ContactsCall`).
        Op::ContactsSettingsGet | Op::ContactsSettingsSet { .. } => {
            Decode(decodes::<ContactSettingsView>)
        }
        Op::DirectorySettingsGet => Decode(decodes::<DirectorySettingsView>),
        Op::DirectorySettingsSet { .. } => NoPayload,

        // Elenco e modulo del nuovo utente.
        Op::UsersList { .. } => Decode(decodes::<List<Users>>),
        Op::UserGet { .. } => Decode(decodes::<Detail<Users>>),
        // La password generata (`users::reveal`).
        Op::UserCreate { .. } | Op::PlatformTenantUserCreate { .. } => {
            Decode(decodes::<CreatedUserView>)
        }
        Op::UserUpdate { .. } | Op::UserDelete { .. } | Op::UserSetRoles { .. } => NoPayload,
        Op::UserResetPassword { .. } | Op::PlatformTenantUserResetPassword { .. } => {
            Decode(decodes::<PasswordResetView>)
        }
        // Elenco e moduli dei ruoli.
        Op::RolesList => Decode(decodes::<List<Roles>>),
        Op::RoleGet { .. } => Decode(decodes::<Detail<Roles>>),
        Op::RoleCreate { .. } | Op::RoleUpdate { .. } | Op::RoleDelete { .. } => NoPayload,
        Op::ModuleCatalog => Decode(decodes::<Vec<ModuleView>>),
        Op::PasswordChange { .. } => NoPayload,
        Op::PlatformTenantUsersList { .. } => Decode(decodes::<PlatformTenantUsersView>),
        Op::PlatformTenantUserSetRoles { .. } => NoPayload,

        Op::ApplicationsList { .. } => Decode(decodes::<List<Applications>>),
        // Dettaglio (`Option`) e modulo di modifica (il dettaglio intero).
        Op::ApplicationGet { .. } => Decode(|value| {
            decodes::<Detail<Applications>>(value)?;
            decodes::<<Applications as Kind>::Detail>(value)
        }),
        Op::ApplicationCreate { .. }
        | Op::ApplicationUpdate { .. }
        | Op::ApplicationDelete { .. }
        | Op::ApplicationTokenRevoke { .. } => NoPayload,
        Op::ApplicationTokenCreate { .. } => Decode(decodes::<CreatedTokenView>),
        // Portafoglio credenziali: mai il valore, in nessuna risposta.
        Op::VaultSecretsList { .. } => Decode(decodes::<List<Vault>>),
        Op::VaultSecretGet { .. } => Decode(decodes::<Detail<Vault>>),
        Op::VaultSecretCreate { .. }
        | Op::VaultSecretUpdate { .. }
        | Op::VaultSecretSetValue { .. } => Decode(decodes::<yggdrasil_ui::server::SecretRow>),
        Op::VaultSecretDelete { .. } => NoPayload,
        // Attuatori: la scheda dell'editor porta anche gli elenchi delle
        // scelte; la modifica risponde con le righe del 422 dei passi.
        Op::ActuatorsList { .. } => Decode(decodes::<List<Actuators>>),
        Op::ActuatorGet { .. } => Decode(decodes::<Detail<Actuators>>),
        Op::ActuatorCreate { .. } => Decode(decodes::<yggdrasil_ui::server::ActuatorRow>),
        Op::ActuatorUpdate { .. } => {
            Decode(decodes::<Vec<yggdrasil_wire::actuators::StepIssueRow>>)
        }
        Op::ActuatorDelete { .. } => NoPayload,
        Op::ActuatorRunsList { .. } => Decode(decodes::<yggdrasil_ui::server::RunsPage>),
        Op::ActuatorRunGet { .. } => Decode(decodes::<yggdrasil_ui::server::RunDetailView>),
        // Instradamenti dinamici: come gli attuatori, registro coi tipi
        // comuni.
        Op::DynamicRoutesList { .. } => Decode(decodes::<List<DynamicRoutes>>),
        Op::DynamicRouteGet { .. } => Decode(decodes::<Detail<DynamicRoutes>>),
        Op::DynamicRouteCreate { .. } => Decode(decodes::<yggdrasil_ui::server::DynamicRouteRow>),
        Op::DynamicRouteUpdate { .. } => {
            Decode(decodes::<Vec<yggdrasil_wire::actuators::StepIssueRow>>)
        }
        Op::DynamicRouteDelete { .. } => NoPayload,
        Op::DynamicRouteRunsList { .. } => Decode(decodes::<yggdrasil_ui::server::RunsPage>),
        Op::DynamicRouteRunGet { .. } => Decode(decodes::<yggdrasil_ui::server::RunDetailView>),
        // Script: elenco e scheda della sezione, salvataggi e verifica come
        // dati (errori di sintassi e righe dei permessi), stato
        // dell'isolamento.
        Op::ScriptsList { .. } => Decode(decodes::<List<Scripts>>),
        Op::ScriptGet { .. } => Decode(decodes::<Detail<Scripts>>),
        Op::ScriptCreate { .. } | Op::ScriptUpdate { .. } => {
            Decode(decodes::<yggdrasil_ui::server::ScriptSaved>)
        }
        Op::ScriptDelete { .. } => NoPayload,
        Op::ScriptCheck { .. } => Decode(decodes::<yggdrasil_ui::server::ScriptCheck>),
        Op::ScriptSandbox => Decode(decodes::<yggdrasil_wire::scripts::SandboxView>),
        Op::MyTokensList { .. } => Decode(decodes::<List<MyTokens>>),
        Op::MyTokenGet { .. } => Decode(decodes::<Detail<MyTokens>>),
        Op::MyTokenCreate { .. } => Decode(decodes::<CreatedPersonalTokenView>),
        Op::MyTokenRevoke { .. } | Op::PersonalTokenRevoke { .. } => NoPayload,
        Op::PersonalTokensList { .. } => Decode(decodes::<List<PersonalTokens>>),
        Op::PersonalTokenGet { .. } => Decode(decodes::<Detail<PersonalTokens>>),

        // Finestra dei webhook e riquadro dell'applicazione.
        Op::WebhooksList { .. } => Decode(decodes::<WebhooksView>),
        Op::WebhookGet { .. } => Decode(decodes::<WebhookDetail>),
        // Il segreto mostrato una volta (`WebhookSave::secret`).
        Op::WebhookCreate { .. } | Op::WebhookRotateSecret { .. } => {
            Decode(decodes::<CreatedSecretView>)
        }
        Op::WebhookUpdate { .. } | Op::WebhookDelete { .. } | Op::WebhookDeliveryRetry { .. } => {
            NoPayload
        }
        // L'esito della prova (`WebhookDone::Pinged`).
        Op::WebhookPing { .. } | Op::WebhookDelivery { .. } => {
            Decode(decodes::<DeliveryDetailView>)
        }
        Op::WebhookDeliveries { .. } => Decode(decodes::<DeliveriesPage>),
        Op::PlatformWebhookNetworksGet => Decode(decodes::<Vec<WebhookNetworkRow>>),
        Op::PlatformWebhookNetworksSet { .. } => NoPayload,
        Op::ScriptDbNetworksGet => {
            Decode(decodes::<Vec<yggdrasil_wire::security::ScriptDbNetworkRow>>)
        }
        Op::ScriptDbNetworksSet { .. } => NoPayload,
        // Approvazioni degli script: elenco e scheda della sezione, le tre
        // decisioni solo con l'esito.
        Op::PlatformScriptApprovals { .. } => Decode(decodes::<List<ScriptApprovals>>),
        Op::PlatformScriptApproval { .. } => Decode(decodes::<Detail<ScriptApprovals>>),
        Op::PlatformScriptApprove { .. }
        | Op::PlatformScriptRefuse { .. }
        | Op::PlatformScriptRevoke { .. } => NoPayload,
    }
}

/// Nomi di tutte le `Op` del protocollo, presi dal `Deserialize` derivato:
/// un tag sconosciuto fa elencare a serde ogni variante.
fn all_op_names() -> BTreeSet<String> {
    let error = serde_json::from_value::<Op>(json!({ "op": "__nessuna__" }))
        .expect_err("tag sconosciuto accettato")
        .to_string();
    let (_, expected) = error
        .split_once("expected one of ")
        .unwrap_or_else(|| panic!("errore di serde inatteso: {error}"));
    expected
        .split(", ")
        .map(|name| name.trim().trim_matches('`').to_string())
        .collect()
}

// --- Registro del giro ------------------------------------------------------

#[derive(Default)]
struct Contract {
    /// `Op` eseguite con successo, con la risposta decodificata (`true`) o
    /// senza dati da leggere (`false`).
    executed: BTreeMap<&'static str, bool>,
    /// `Op` non eseguibili, con il motivo.
    not_executable: BTreeMap<&'static str, &'static str>,
    failures: Vec<String>,
}

impl Contract {
    /// Annota un errore e lo stampa subito: un `unwrap` successivo (un id
    /// mancante) non lo nasconde.
    fn fail(&mut self, failure: String) {
        eprintln!("CONTRATTO: {failure}");
        self.failures.push(failure);
    }

    /// Esegue `op` sul canale e controlla la risposta con la tabella.
    async fn run(&mut self, client: &mut Client, op: Op) -> Value {
        let name = op.name();
        let reply = tui_reply(&op);
        if let Reply::NotExecutable(reason) = reply {
            self.fail(format!(
                "{name}: eseguita ma segnata non eseguibile ({reason})"
            ));
            return Value::Null;
        }
        match client.call(op).await {
            Ok(value) => {
                let decoded = match reply {
                    Reply::Decode(check) => {
                        if let Err(error) = check(&value) {
                            self.fail(format!(
                                "{name}: la risposta non si decodifica nel tipo della TUI: \
                                 {error}\n  risposta: {value}"
                            ));
                            return value;
                        }
                        true
                    }
                    Reply::NoPayload | Reply::NotExecutable(_) => false,
                };
                self.executed.insert(name, decoded);
                value
            }
            Err(error) => {
                self.fail(format!("{name}: errore del servizio {error:?}"));
                Value::Null
            }
        }
    }

    /// Segna `op` come non eseguita: la tabella deve dirla non eseguibile.
    fn skip(&mut self, op: Op) {
        let name = op.name();
        match tui_reply(&op) {
            Reply::NotExecutable(reason) => {
                self.not_executable.insert(name, reason);
            }
            Reply::Decode(_) | Reply::NoPayload => {
                self.fail(format!("{name}: saltata ma eseguibile secondo la tabella"))
            }
        }
    }

    fn counts(&self) -> (usize, usize, usize) {
        let decoded = self.executed.values().filter(|decoded| **decoded).count();
        (
            decoded,
            self.not_executable.len(),
            self.executed.len() - decoded,
        )
    }
}

// --- Servizio di prova ------------------------------------------------------

/// AstDB in memoria, come quello di Asterisk visto dai control context:
/// chiavi, operatori delle code (`ygg-queue`), follow-me (`ygg-followme`) e
/// non disturbare (`ygg-dnd`). Basta alle `Op` che scrivono in AstDB.
#[derive(Default)]
struct MemoryAstDb {
    keys: Mutex<BTreeMap<String, String>>,
}

impl MemoryAstDb {
    fn keys(&self) -> std::sync::MutexGuard<'_, BTreeMap<String, String>> {
        self.keys
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }
}

impl AstDb for MemoryAstDb {
    fn get<'a>(&'a self, family: &'a str, key: &'a str) -> AstDbFuture<'a, Option<String>> {
        Box::pin(async move { Ok(self.keys().get(&format!("{family}/{key}")).cloned()) })
    }

    fn put<'a>(&'a self, family: &'a str, key: &'a str, value: &'a str) -> AstDbFuture<'a, ()> {
        Box::pin(async move {
            self.keys()
                .insert(format!("{family}/{key}"), value.to_string());
            Ok(())
        })
    }

    fn del<'a>(&'a self, family: &'a str, key: &'a str) -> AstDbFuture<'a, bool> {
        Box::pin(async move { Ok(self.keys().remove(&format!("{family}/{key}")).is_some()) })
    }

    fn del_if<'a>(
        &'a self,
        family: &'a str,
        key: &'a str,
        expected: &'a str,
    ) -> AstDbFuture<'a, bool> {
        Box::pin(async move {
            let full = format!("{family}/{key}");
            let mut keys = self.keys();
            if keys.get(&full).map(String::as_str) == Some(expected) {
                keys.remove(&full);
                return Ok(true);
            }
            Ok(false)
        })
    }

    fn tree<'a>(&'a self, family: &'a str) -> AstDbFuture<'a, Vec<(String, String)>> {
        Box::pin(async move {
            let prefix = format!("{family}/");
            Ok(self
                .keys()
                .iter()
                .filter_map(|(key, value)| {
                    let key = key.strip_prefix(&prefix)?;
                    (!key.contains('/')).then(|| (key.to_string(), value.clone()))
                })
                .collect())
        })
    }

    fn queue_op<'a>(
        &'a self,
        op: QueueOp,
        slug: &'a str,
        queue: &'a str,
        extension: &'a str,
    ) -> AstDbFuture<'a, String> {
        Box::pin(async move {
            let key = format!("queue/{slug}/{queue}/{extension}");
            let mut keys = self.keys();
            let present = keys.contains_key(&key);
            let reply = match op {
                QueueOp::Add if present => "MEMBERALREADY",
                QueueOp::Add => {
                    keys.insert(key, "0".into());
                    "ADDED"
                }
                QueueOp::Remove => {
                    keys.remove(&key);
                    if present { "REMOVED" } else { "NOTINQUEUE" }
                }
                QueueOp::Pause => {
                    keys.insert(key, "1".into());
                    "PAUSED"
                }
                QueueOp::Resume => {
                    keys.insert(key, "0".into());
                    "UNPAUSED"
                }
            };
            Ok(reply.to_string())
        })
    }

    fn queue_read<'a>(&'a self, slug: &'a str, queue: &'a str) -> AstDbFuture<'a, QueueState> {
        Box::pin(async move {
            let prefix = format!("queue/{slug}/{queue}/");
            let members = self
                .keys()
                .iter()
                .filter_map(|(key, paused)| {
                    Some(QueueMemberState {
                        extension: key.strip_prefix(&prefix)?.to_string(),
                        paused: paused == "1",
                        state: "NOT_INUSE".to_string(),
                    })
                })
                .collect();
            Ok(QueueState {
                exists: true,
                members,
                waiting: 0,
            })
        })
    }

    fn follow_me<'a>(
        &'a self,
        slug: &'a str,
        extension: &'a str,
        active: bool,
    ) -> AstDbFuture<'a, bool> {
        Box::pin(async move {
            self.keys().insert(
                format!("ygg/{slug}/followme/{extension}"),
                if active { "1" } else { "0" }.to_string(),
            );
            Ok(active)
        })
    }

    fn follow_me_seed<'a>(&'a self, slug: &'a str, extension: &'a str) -> AstDbFuture<'a, bool> {
        Box::pin(async move {
            let value = self
                .keys()
                .entry(format!("ygg/{slug}/followme/{extension}"))
                .or_insert_with(|| "1".to_string())
                .clone();
            Ok(value == "1")
        })
    }

    fn dnd<'a>(
        &'a self,
        slug: &'a str,
        extension: &'a str,
        op: DndOp,
        _source: &'a str,
    ) -> AstDbFuture<'a, DndReply> {
        Box::pin(async move {
            let key = format!("ygg/{slug}/dnd/{extension}");
            let mut keys = self.keys();
            let prev = keys.get(&key).map(String::as_str) == Some("1");
            let dnd = match op {
                DndOp::On => true,
                DndOp::Off => false,
                DndOp::Seed => keys.get(&key).is_none_or(|value| value == "1"),
                DndOp::Clear => {
                    keys.remove(&key);
                    return Ok(DndReply {
                        req: "contratto".into(),
                        dnd: false,
                        prev,
                    });
                }
            };
            keys.insert(key, if dnd { "1" } else { "0" }.to_string());
            Ok(DndReply {
                req: "contratto".into(),
                dnd,
                prev,
            })
        })
    }

    fn dnd_desk<'a>(&'a self, _slug: &'a str, _desk: &'a str) -> AstDbFuture<'a, ()> {
        Box::pin(async { Ok(()) })
    }
}

/// Tutto in uno: contesto dei backup, render dei file dei telefoni, SIP
/// cifrato con la fonte dedicata e Asterisk «acceso», migrazioni della
/// sicurezza; tenant `acme` (utente `admin` con ogni modulo in scrittura) e
/// `beta`, piattaforma `root`.
struct Fixture {
    _mongo: common::TestMongo,
    service: Service,
    backups: PathBuf,
    admin_id: String,
    _status: tokio::sync::watch::Sender<yggdrasil_asterisk_supervisor::AsteriskStatus>,
}

async fn fixture() -> Fixture {
    use yggdrasil_server::backup::ops::{BackupCtx, BackupShared};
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
    let data_dir = dir.path().join("asterisk-data");
    let backups = dir.path().join("backups");
    let source_dir = dir.path().join("sorgente");
    for path in [&config_dir, &data_dir, &source_dir] {
        std::fs::create_dir_all(path).unwrap();
    }
    ctx.control()
        .collection::<mongodb::bson::Document>("platform_config")
        .insert_one(asterisk_document(&data_dir, &config_dir))
        .await
        .unwrap();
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
    // Portafoglio con la sua chiave, per le operazioni delle credenziali.
    state.vault = yggdrasil_vault::Vault::load(&data_dir).unwrap();
    state.asterisk_data_dir = data_dir;
    state.backup = BackupShared::with_ctx(
        BackupCtx::from_platform(state.mongo.clone(), backups.clone())
            .await
            .unwrap(),
    );
    state.provisioning.render_binary = Some(PathBuf::from(env!("CARGO_BIN_EXE_yggdrasil")));
    state.provisioning.firmware_dir = dir.path().join("firmware");
    let astdb: Arc<dyn AstDb> = Arc::new(MemoryAstDb::default());
    state.hotdesk = HotDesk::new(Some(astdb));
    let (status_tx, status_rx) = yggdrasil_asterisk_supervisor::status_channel();
    status_tx.send_modify(|s| s.state = yggdrasil_asterisk_supervisor::AsteriskState::Running);
    state.asterisk_status = status_rx;
    // Il controllo di sicurezza legge la configurazione del processo.
    yggdrasil_server::security::check::set_config(yggdrasil_server::Config {
        mode: yggdrasil_server::Mode::BehindProxy,
        bind_addr: std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST),
        http_port: 8080,
        domain: None,
        logging: yggdrasil_server::LoggingConfig {
            path: dir.path().join("log"),
            level: tracing::level_filters::LevelFilter::INFO,
        },
        asterisk_release: None,
        tui_socket: dir.path().join("tui.sock"),
        sip_tls: None,
        scripts: Default::default(),
        trusted_proxies: vec![yggdrasil_telephony::security::Cidr::parse("127.0.0.1/32").unwrap()],
    });
    // Isolamento confermato da una sonda vera di `muspell`
    // (`YGGDRASIL_TEST_MUSPELL`, da `packaging/dev/test.sh`): la verifica
    // degli script gira davvero.
    let sandbox = yggdrasil_server::scripts::sandbox::SandboxState::new(
        PathBuf::from(
            std::env::var("YGGDRASIL_TEST_MUSPELL")
                .expect("YGGDRASIL_TEST_MUSPELL mancante: lanciare con packaging/dev/test.sh"),
        ),
        state.asterisk_data_dir.join("vault/master.key"),
    );
    let status = sandbox.probe_now().await;
    assert!(status.available, "sonda non riuscita: {status:?}");
    state.scripts = yggdrasil_server::scripts::ScriptsShared {
        sandbox,
        limiter: Default::default(),
        ..Default::default()
    };
    // Il MongoDB del centralino già risolto, come dopo il primo giro
    // dell'avvio: la lista dei database accetta voci.
    yggdrasil_server::scripts::db::own_mongo::set(&state.scripts, Vec::new());
    state.sip_tls = Arc::new(SipTlsShared {
        interval: Duration::from_millis(100),
        restart_timeout: Duration::from_millis(300),
        ..SipTlsShared::new(Some(SourcePaths::Dedicated {
            cert: cert_path,
            key: key_path,
        }))
    });
    let service = start_with_state(dir, state, control, ServiceMode::Normal).await;

    let state = &service.state;
    add_tenant(state, "acme", TenantStatus::Active).await;
    add_tenant(state, "beta", TenantStatus::Active).await;
    yggdrasil_db::apply_pending(
        &state
            .mongo
            .tenant(&yggdrasil_db::TenantSlug::parse("acme").unwrap()),
        &yggdrasil_vault::VAULT_MIGRATIONS,
    )
    .await
    .unwrap();
    let everything = Module::ALL
        .into_iter()
        .map(|module| (module, Level::Scrittura))
        .collect();
    let admin_id = add_user(state, "acme", "admin", everything).await;
    for number in ["101", "102", "103"] {
        add_extension(state, "acme", number).await;
    }
    yggdrasil_auth::platform_admin::create_platform_admin(
        &state.mongo.control(),
        "Root",
        "root",
        None,
        "password123",
    )
    .await
    .unwrap();
    Fixture {
        _mongo: mongo,
        service,
        backups,
        admin_id,
        _status: status_tx,
    }
}

async fn login(service: &Service, tenant: Option<&str>, username: &str) -> Client {
    let (mut client, _) = Client::connect(&service.socket).await;
    let reply = client.login(tenant, username, "password123").await;
    assert!(matches!(reply, ServerMsg::LoginOk { .. }), "{reply:?}");
    client
}

fn acme(state: &yggdrasil_server::AppState) -> TenantContext {
    let slug = TenantSlug::parse("acme").unwrap();
    TenantContext {
        db: state.mongo.tenant(&slug),
        slug,
    }
}

fn hangup() -> ui::RuleDestination {
    ui::RuleDestination {
        kind: "hangup".into(),
        number: String::new(),
        priority: None,
        greeting: None,
    }
}

fn to_extension(number: &str) -> ui::RuleDestination {
    ui::RuleDestination {
        kind: "extension".into(),
        number: number.into(),
        priority: None,
        greeting: None,
    }
}

fn text(value: &Value, pointer: &str) -> String {
    value
        .pointer(pointer)
        .and_then(Value::as_str)
        .unwrap_or_else(|| panic!("{pointer} assente in {value}"))
        .to_string()
}

// --- Il giro: ogni `Op` una volta almeno ----------------------------------

/// Interni, classi, code, trunk, orari, rotte, impostazioni, chiamate e CDR.
async fn tenant_configuration(c: &mut Contract, admin: &mut Client, f: &Fixture) {
    let state = &f.service.state;
    let settings = |number: &str, class: &str| ui::ExtensionSettingsInput {
        encryption: String::new(),
        number: number.into(),
        display_name: format!("Interno {number}"),
        outbound_caller_id: String::new(),
        class_of_service: class.into(),
        max_devices: "1".into(),
        mobile_number: String::new(),
        mobile_mode: ui::MOBILE_TOGETHER.into(),
        mobile_delay: String::new(),
        hot_desk: (number == "103").to_string(),
        can_record_sounds: String::new(),
        allowed_networks: None,
        webrtc: None,
    };

    c.run(admin, Op::TenantSystemStatus).await;
    c.run(admin, Op::TenantDashboardCounts).await;
    c.run(admin, Op::ActiveCallsList).await;

    // Interni.
    c.run(
        admin,
        Op::ExtensionCreate {
            input: ui::ExtensionInput {
                number: "104".into(),
                display_name: "Interno 104".into(),
                outbound_caller_id: String::new(),
                encryption: String::new(),
            },
        },
    )
    .await;
    c.run(
        admin,
        Op::ExtensionUpdate {
            input: ui::ExtensionInput {
                number: "104".into(),
                display_name: "Magazzino".into(),
                outbound_caller_id: String::new(),
                encryption: String::new(),
            },
        },
    )
    .await;
    c.run(admin, Op::ExtensionsList).await;
    c.run(admin, Op::ExtensionFormOptions).await;
    c.run(
        admin,
        Op::ExtensionRegeneratePassword {
            number: "104".into(),
        },
    )
    .await;
    c.run(
        admin,
        Op::ExtensionSetPin {
            number: "101".into(),
            pin: ui::Pin("97531".into()),
        },
    )
    .await;
    c.run(
        admin,
        Op::ExtensionClearPin {
            number: "101".into(),
        },
    )
    .await;

    // Classi.
    c.run(admin, Op::ClassRouteOptions).await;
    let class = |description: &str| ui::ClassInput {
        name: "italia".into(),
        description: description.into(),
        allowed_routes: String::new(),
    };
    c.run(
        admin,
        Op::ClassCreate {
            input: class("Solo Italia"),
        },
    )
    .await;
    c.run(
        admin,
        Op::ClassUpdate {
            input: class("Chiamate in Italia"),
        },
    )
    .await;
    c.run(admin, Op::ClassesList).await;
    c.run(
        admin,
        Op::ClassGet {
            name: "italia".into(),
        },
    )
    .await;
    c.run(
        admin,
        Op::ExtensionSave {
            input: Box::new(settings("101", "italia")),
        },
    )
    .await;

    // Legame con un utente, anche dentro il salvataggio del modulo.
    let alice = add_user(state, "acme", "alice", Vec::new()).await;
    c.run(admin, Op::ExtensionLinkableUsers).await;
    c.run(
        admin,
        Op::ExtensionLinkSet {
            number: "102".into(),
            user_id: Some(alice),
        },
    )
    .await;
    c.run(
        admin,
        Op::ExtensionSaveLinked {
            save: Box::new(Op::RecordedSave {
                save: Box::new(Op::ExtensionSave {
                    input: Box::new(settings("102", "")),
                }),
                target: RecordTarget::Extension,
                key: "102".into(),
                options: RecordOptions {
                    mode: "inbound".into(),
                    ..RecordOptions::default()
                },
            }),
            number: "102".into(),
            user_id: None,
        },
    )
    .await;
    c.run(
        admin,
        Op::ExtensionGet {
            number: "101".into(),
        },
    )
    .await;
    c.run(
        admin,
        Op::ExtensionBlockers {
            number: "101".into(),
        },
    )
    .await;
    // Postazione condivisa 103 (AstDB in memoria).
    c.run(
        admin,
        Op::ExtensionSave {
            input: Box::new(settings("103", "")),
        },
    )
    .await;
    c.run(
        admin,
        Op::DeskLogin {
            desk: "103".into(),
            user: "101".into(),
        },
    )
    .await;
    c.run(admin, Op::DeskLogout { desk: "103".into() }).await;

    // Code.
    c.run(admin, Op::QueueMemberOptions).await;
    let queue = |name: &str| ui::QueueInput {
        number: "600".into(),
        display_name: name.into(),
        strategy: "ring_all".into(),
        members: "101,102".into(),
    };
    c.run(
        admin,
        Op::QueueCreate {
            input: queue("Vendite"),
        },
    )
    .await;
    c.run(
        admin,
        Op::QueueUpdate {
            input: queue("Vendite Italia"),
        },
    )
    .await;
    c.run(admin, Op::QueuesList).await;
    c.run(
        admin,
        Op::QueueGet {
            number: "600".into(),
        },
    )
    .await;
    c.run(
        admin,
        Op::QueueBlockers {
            number: "600".into(),
        },
    )
    .await;

    // Trunk.
    let trunk = |name: &str, display: &str, auth_mode: &str, host: &str| ui::TrunkInput {
        transport: String::new(),
        encryption: String::new(),
        name: name.into(),
        display_name: display.into(),
        host: host.into(),
        port: "5060".into(),
        auth_mode: auth_mode.into(),
        username: if auth_mode == "registration" {
            "utente".into()
        } else {
            String::new()
        },
        password: if auth_mode == "registration" {
            "segreto".into()
        } else {
            String::new()
        },
        caller_id: String::new(),
    };
    c.run(
        admin,
        Op::TrunkCreate {
            input: trunk("sede", "Sede", "registration", "sip.example.com"),
        },
    )
    .await;
    c.run(
        admin,
        Op::TrunkUpdate {
            input: trunk("sede", "Sede centrale", "registration", "sip.example.com"),
        },
    )
    .await;
    c.run(
        admin,
        Op::TrunkTariffSet {
            name: "sede".into(),
            tariff: r#"[{"prefix":"39","per_minute":150,"setup":0}]"#.into(),
        },
    )
    .await;
    c.run(
        admin,
        Op::TrunkLimitSet {
            name: "sede".into(),
            max_channels: "4".into(),
        },
    )
    .await;
    c.run(
        admin,
        Op::TrunkForeignCliSet {
            name: "sede".into(),
            accepts: true,
        },
    )
    .await;
    c.run(admin, Op::TrunksList).await;
    c.run(
        admin,
        Op::TrunkGet {
            name: "sede".into(),
        },
    )
    .await;
    c.run(
        admin,
        Op::TrunkPricing {
            name: "sede".into(),
        },
    )
    .await;
    // Trunk per IP: da approvare dalla piattaforma (vedi `platform`).
    for (name, host) in [("ipuno", "198.51.100.10"), ("ipdue", "198.51.100.20")] {
        c.run(
            admin,
            Op::TrunkCreate {
                input: trunk(name, name, "ip", host),
            },
        )
        .await;
    }

    // Orari.
    const OFFICE_RULES: &str = r#"[{"times":[{"start":"09:00","end":"18:00"}],"weekdays":[{"day":"mon"},{"day":"tue"},{"day":"wed"},{"day":"thu"},{"day":"fri"}]}]"#;
    let schedule = |name: &str, description: &str| ui::ScheduleInput {
        name: name.into(),
        description: description.into(),
        rules: OFFICE_RULES.into(),
    };
    c.run(
        admin,
        Op::ScheduleCreate {
            input: schedule("ufficio", "Lun–ven 9–18"),
        },
    )
    .await;
    c.run(
        admin,
        Op::ScheduleUpdate {
            input: schedule("ufficio", "Ufficio"),
        },
    )
    .await;
    c.run(
        admin,
        Op::ScheduleCreateHolidays {
            name: ui::HOLIDAYS_NAME.into(),
        },
    )
    .await;
    c.run(admin, Op::SchedulesList).await;
    c.run(
        admin,
        Op::ScheduleGet {
            name: "ufficio".into(),
        },
    )
    .await;
    c.run(
        admin,
        Op::SchedulePreview {
            name: "ufficio".into(),
        },
    )
    .await;

    // Rotte in uscita.
    c.run(admin, Op::OutboundRouteOptions).await;
    let outbound = |name: &str, priority: &str| ui::OutboundRouteInput {
        name: name.into(),
        priority: priority.into(),
        pattern: "_0X.".into(),
        strip: "0".into(),
        prepend: String::new(),
        trunk: "sede".into(),
        caller_id: String::new(),
    };
    c.run(
        admin,
        Op::OutboundRouteCreate {
            input: outbound("esterne", "10"),
        },
    )
    .await;
    c.run(
        admin,
        Op::OutboundRouteCreate {
            input: outbound("riserva", "20"),
        },
    )
    .await;
    c.run(
        admin,
        Op::OutboundRouteUpdate {
            input: outbound("esterne", "15"),
        },
    )
    .await;
    c.run(
        admin,
        Op::OutboundRouteMove {
            name: "riserva".into(),
            direction: "up".into(),
        },
    )
    .await;
    let rule = |prefix: &str| {
        format!(
            r#"{{"conditions":{{"prefixes":["{prefix}"]}},"group":{{"trunks":["sede"],"strategy":"ordered"}}}}"#
        )
    };
    c.run(
        admin,
        Op::OutboundRulesSet {
            name: "esterne".into(),
            rules: format!("[{},{}]", rule("3"), rule("00")),
        },
    )
    .await;
    c.run(
        admin,
        Op::OutboundRulesReorder {
            name: "esterne".into(),
            rules: format!("[{},{}]", rule("00"), rule("3")),
        },
    )
    .await;
    c.run(
        admin,
        Op::OutboundFallbackSet {
            name: "esterne".into(),
            trunks: "sede".into(),
            strategy: "cost".into(),
        },
    )
    .await;
    c.run(admin, Op::OutboundRoutesList).await;
    c.run(
        admin,
        Op::OutboundRouteGet {
            name: "esterne".into(),
        },
    )
    .await;
    c.run(
        admin,
        Op::OutboundRouteRules {
            name: "esterne".into(),
        },
    )
    .await;

    // Rotte in entrata.
    c.run(admin, Op::InboundRouteOptions).await;
    let inbound = |number: &str| ui::InboundRouteInput {
        name: "centralino".into(),
        trunk: "sede".into(),
        did: "0212345678".into(),
        destination_type: "extension".into(),
        destination_number: number.into(),
        destination_priority: None,
        external_class: None,
        full_editor: false,
    };
    c.run(
        admin,
        Op::InboundRouteCreate {
            input: inbound("101"),
        },
    )
    .await;
    c.run(
        admin,
        Op::InboundRouteUpdate {
            input: inbound("102"),
        },
    )
    .await;
    // Con le opzioni di registrazione: la `Op` interna non conta, si
    // registra solo `RecordedSave`.
    c.run(
        admin,
        Op::RecordedSave {
            save: Box::new(Op::InboundRouteUpdate {
                input: inbound("102"),
            }),
            target: RecordTarget::InboundRoute,
            key: "centralino".into(),
            options: RecordOptions {
                enabled: true,
                ..RecordOptions::default()
            },
        },
    )
    .await;
    let first = r#"{"schedule":"ufficio","destination":{"kind":"extension","number":"101"}}"#;
    let second = r#"{"schedule":"festivita","destination":{"kind":"extension","number":"102"}}"#;
    c.run(
        admin,
        Op::InboundRulesSet {
            name: "centralino".into(),
            rules: format!("[{first},{second}]"),
        },
    )
    .await;
    c.run(
        admin,
        Op::InboundRulesReorder {
            name: "centralino".into(),
            rules: format!("[{second},{first}]"),
        },
    )
    .await;
    c.run(admin, Op::InboundRoutesList).await;
    c.run(
        admin,
        Op::InboundRouteGet {
            name: "centralino".into(),
        },
    )
    .await;
    c.run(
        admin,
        Op::InboundRouteRules {
            name: "centralino".into(),
        },
    )
    .await;
    c.run(
        admin,
        Op::InboundRouteRefused {
            name: "centralino".into(),
        },
    )
    .await;
    // Blocchi con una rotta che usa trunk e orario.
    c.run(
        admin,
        Op::TrunkBlockers {
            name: "sede".into(),
        },
    )
    .await;
    c.run(
        admin,
        Op::RecordOptionsGet {
            target: RecordTarget::InboundRoute,
            key: "centralino".into(),
        },
    )
    .await;

    // Impostazioni, fuso orario, lingua, CDR.
    c.run(admin, Op::TenantSettingsGet).await;
    c.run(
        admin,
        Op::TenantSettingsUpdate {
            input: TenantSettingsForm {
                retention_months: 12,
                mask_external_names: false,
                default_country: "IT".into(),
                countries: Vec::new(),
            },
        },
    )
    .await;
    c.run(
        admin,
        Op::TenantTimezoneSet {
            timezone: "Europe/Rome".into(),
        },
    )
    .await;
    c.run(admin, Op::TenantTimezoneGet).await;
    c.run(
        admin,
        Op::TenantLanguageSet {
            language: "it".into(),
        },
    )
    .await;
    c.run(admin, Op::TenantLanguageGet).await;
    insert_cdr(state).await;
    c.run(
        admin,
        Op::CdrSearch {
            query: ui::CdrQuery::default(),
        },
    )
    .await;
    c.run(
        admin,
        Op::CdrSetView {
            view: ui::PathViewChoice::Table,
        },
    )
    .await;
}

async fn insert_cdr(state: &yggdrasil_server::AppState) {
    use mongodb::bson::DateTime;
    use yggdrasil_telephony::cdr::record::{
        CdrRecord, Direction, OutcomeKind, Party, PartyKind, Step,
    };
    const NUMBER: &str = "+393331234567";
    let started = 1_793_348_042_000;
    let party = |kind, number: &str| Party {
        kind,
        number: number.to_string(),
        name: None,
        e164: None,
        country: None,
        contact: None,
    };
    common::insert_cdr(
        &acme(state).db,
        &CdrRecord {
            id: "1793348042.1".to_string(),
            started_at: DateTime::from_millis(started),
            answered_at: Some(DateTime::from_millis(started + 5_000)),
            ended_at: DateTime::from_millis(started + 65_000),
            total_ms: 65_000,
            talk_ms: 60_000,
            direction: Direction::Inbound,
            caller: party(PartyKind::External, NUMBER),
            callee: party(PartyKind::Extension, "101"),
            outcome: OutcomeKind::Answered,
            answered_by: Some("101".to_string()),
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
            search_extensions: vec!["101".to_string()],
        },
    )
    .await;
}

/// Audio, IVR, ring group, impostazioni delle code, follow-me, presenza,
/// parcheggio, paging e filtro segretaria.
async fn tenant_call_apps(c: &mut Contract, admin: &mut Client, f: &Fixture) {
    let state = &f.service.state;
    c.run(
        admin,
        Op::SoundCreate {
            name: "benvenuto".into(),
            description: "Benvenuto".into(),
            phone_code: String::new(),
        },
    )
    .await;
    c.run(
        admin,
        Op::SoundUpdate {
            name: "benvenuto".into(),
            description: "Saluto iniziale".into(),
            phone_code: String::new(),
        },
    )
    .await;
    c.skip(Op::SoundUploadPath {
        name: "benvenuto".into(),
        file: "benvenuto.wav".into(),
    });

    // IVR.
    c.run(admin, Op::IvrOptions).await;
    let ivr = ui::IvrForm {
        name: "menu".into(),
        number: String::new(),
        greeting: "benvenuto".into(),
        options: vec![ui::IvrOptionForm {
            key: "1".into(),
            destination: to_extension("101"),
        }],
        timeout_s: 5,
        timeout_repeats: 1,
        no_input: hangup(),
        invalid_sound: String::new(),
        invalid_attempts: 3,
        invalid: hangup(),
        direct_dial: false,
        external_class: String::new(),
    };
    for creating in [true, false] {
        c.run(
            admin,
            Op::IvrSave {
                creating,
                payload: serde_json::to_string(&ivr).unwrap(),
            },
        )
        .await;
    }
    c.run(admin, Op::IvrsList).await;
    c.run(
        admin,
        Op::IvrGet {
            name: "menu".into(),
        },
    )
    .await;
    c.run(admin, Op::SoundsList).await;
    c.run(
        admin,
        Op::SoundGet {
            name: "benvenuto".into(),
        },
    )
    .await;

    // Ring group.
    c.run(admin, Op::RingGroupOptions).await;
    let group = ui::RingGroupForm {
        name: "squadra".into(),
        number: "650".into(),
        strategy: "all".into(),
        members: vec![
            ui::RingMemberForm {
                external: false,
                number: "101".into(),
            },
            ui::RingMemberForm {
                external: false,
                number: "102".into(),
            },
        ],
        ring_s: 20,
        no_answer: hangup(),
        cid_prefix: String::new(),
        confirm_external: false,
        external_class: String::new(),
    };
    for creating in [true, false] {
        c.run(
            admin,
            Op::RingGroupSave {
                creating,
                payload: serde_json::to_string(&group).unwrap(),
            },
        )
        .await;
    }
    c.run(admin, Op::RingGroupsList).await;
    c.run(
        admin,
        Op::RingGroupGet {
            name: "squadra".into(),
        },
    )
    .await;

    // Impostazioni e vista dal vivo della coda 600.
    c.run(admin, Op::QueueAppOptions).await;
    let app = QueueAppForm {
        moh_sounds: Vec::new(),
        moh_random: false,
        join_sound: String::new(),
        announce_every_s: 0,
        announce_position: false,
        announce_holdtime: false,
        periodic_sound: String::new(),
        max_wait_s: String::new(),
        on_timeout: None,
        max_len: String::new(),
        on_full: None,
        on_no_agents: None,
        agent_ring_s: 15,
        retry_s: 5,
        wrapup_s: 0,
        dynamic_agents: vec!["103".into()],
    };
    c.run(
        admin,
        Op::QueueAppSave {
            number: "600".into(),
            payload: serde_json::to_string(&app).unwrap(),
        },
    )
    .await;
    c.run(
        admin,
        Op::QueueAppGet {
            number: "600".into(),
        },
    )
    .await;
    c.run(
        admin,
        Op::QueueAgentAction {
            number: "600".into(),
            extension: "103".into(),
            action: "login".into(),
        },
    )
    .await;
    c.run(
        admin,
        Op::QueueLive {
            number: "600".into(),
        },
    )
    .await;
    c.run(
        admin,
        Op::RecordedSave {
            save: Box::new(Op::QueueUpdate {
                input: ui::QueueInput {
                    number: "600".into(),
                    display_name: "Vendite".into(),
                    strategy: "ring_all".into(),
                    members: "101,102".into(),
                },
            }),
            target: RecordTarget::Queue,
            key: "600".into(),
            options: RecordOptions {
                enabled: true,
                ..RecordOptions::default()
            },
        },
    )
    .await;

    // Follow-me dell'interno 101.
    c.run(admin, Op::FollowMeOptions).await;
    let follow = ui::FollowMeForm {
        initial_ring_s: 20,
        steps: vec![ui::FollowMeStepForm {
            destination: to_extension("102"),
            ring_s: 20,
        }],
        confirm_external: true,
    };
    c.run(
        admin,
        Op::FollowMeSave {
            number: "101".into(),
            payload: serde_json::to_string(&follow).unwrap(),
        },
    )
    .await;
    c.run(
        admin,
        Op::FollowMeSetActive {
            number: "101".into(),
            active: true,
        },
    )
    .await;
    c.run(
        admin,
        Op::FollowMeGet {
            number: "101".into(),
        },
    )
    .await;

    // Presenza.
    c.run(
        admin,
        Op::PresenceSetDnd {
            number: "101".into(),
            dnd: true,
        },
    )
    .await;
    c.run(
        admin,
        Op::PresenceSetStatus {
            number: "101".into(),
            status: "away".into(),
        },
    )
    .await;
    c.run(admin, Op::PresenceList).await;
    c.run(
        admin,
        Op::PresenceGet {
            number: "101".into(),
        },
    )
    .await;

    // Parcheggio, con uno slot occupato.
    c.run(admin, Op::ParkingLotOptions).await;
    let lot = ui::ParkingLotForm {
        name: "principale".into(),
        number: "750".into(),
        first_slot: 751,
        slot_count: 3,
        timeout_s: 90,
        return_to_parker: true,
        on_timeout: hangup(),
        fallback: to_extension("101"),
        music_class: String::new(),
        announce_slot: true,
    };
    for creating in [true, false] {
        c.run(
            admin,
            Op::ParkingLotSave {
                creating,
                payload: serde_json::to_string(&lot).unwrap(),
            },
        )
        .await;
    }
    park_a_call(state).await;
    c.run(admin, Op::ParkingLotsList).await;
    c.run(
        admin,
        Op::ParkingLotGet {
            name: "principale".into(),
        },
    )
    .await;
    c.run(
        admin,
        Op::ParkingLive {
            name: "principale".into(),
        },
    )
    .await;

    // Paging.
    c.run(admin, Op::PageGroupOptions).await;
    let page = ui::PageGroupForm {
        name: "tutti".into(),
        number: "790".into(),
        members: vec!["101".into(), "102".into()],
        mode: "one_way".into(),
        skip_busy: true,
        auto_answer: "auto".into(),
        max_seconds: 120,
        allowed_classes: Vec::new(),
    };
    for creating in [true, false] {
        c.run(
            admin,
            Op::PageGroupSave {
                creating,
                payload: serde_json::to_string(&page).unwrap(),
            },
        )
        .await;
    }
    c.run(admin, Op::PageGroupsList).await;
    c.run(
        admin,
        Op::PageGroupGet {
            name: "tutti".into(),
        },
    )
    .await;

    // Filtro segretaria dell'interno 101.
    let filter = ui::SecretaryFilterForm {
        secretaries: vec!["102".into()],
        strategy: "ring_all".into(),
        ring_seconds: yggdrasil_ui::call_apps::FILTER_DEFAULT_RING,
        pass_numbers: vec!["+393331234567".into()],
        pass_extensions: Vec::new(),
        no_answer: "ring_target".into(),
        destination: hangup(),
    };
    c.run(
        admin,
        Op::SecretaryFilterSave {
            number: "101".into(),
            payload: serde_json::to_string(&filter).unwrap(),
        },
    )
    .await;
    c.run(
        admin,
        Op::SecretaryFilterSetActive {
            number: "101".into(),
            active: true,
        },
    )
    .await;
    c.run(
        admin,
        Op::SecretaryFilterGet {
            number: "101".into(),
        },
    )
    .await;
}

async fn park_a_call(state: &yggdrasil_server::AppState) {
    use mongodb::bson::DateTime;
    use yggdrasil_telephony::parking::{ParkState, ParkedCall, claim_slot};
    let now = DateTime::now().timestamp_millis();
    claim_slot(
        &acme(state).db,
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
}

/// Segreteria, conferenze e registrazioni.
async fn tenant_voice(c: &mut Contract, admin: &mut Client, f: &Fixture) {
    use mongodb::bson::DateTime;
    use yggdrasil_server::recordings::recordings_root;
    use yggdrasil_server::services::conferences::{self, RoomInput};
    use yggdrasil_server::services::voicemail::{self, BoxInput};
    use yggdrasil_telephony::recording::{RecordingMeta, RecordingOrigin, insert_recording};
    let state = &f.service.state;
    let tenant = acme(state);
    voicemail::set_box(
        state,
        &tenant,
        "101",
        serde_json::from_value::<BoxInput>(json!({ "enabled": true, "pin": { "set": "4321" } }))
            .unwrap(),
    )
    .await
    .unwrap();
    let spool = yggdrasil_asterisk_supervisor::voicemail_spool_dir(&state.asterisk_data_dir);
    put_message(&spool, "101", "INBOX", 0, "\"Rossi\" <3331234567>");
    put_message(&spool, "101", "INBOX", 1, "<102>");
    conferences::create(
        state,
        &tenant,
        "800",
        serde_json::from_value::<RoomInput>(json!({ "name": "riunione" })).unwrap(),
    )
    .await
    .unwrap();
    let now = DateTime::now().timestamp_millis();
    for id in ["r1", "r2"] {
        let file = format!("acme/2026/06/15/rec-{id}.wav");
        let path = recordings_root(&state.asterisk_data_dir).join(&file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, b"RIFF0123WAVE").unwrap();
        insert_recording(
            &tenant.db,
            &RecordingMeta {
                id: id.to_string(),
                linkedid: format!("call-{id}"),
                origin: RecordingOrigin::Queue {
                    id: "600".into(),
                    name: "Vendite".into(),
                },
                file,
                started_at: DateTime::from_millis(now - 120_000),
                ended_at: DateTime::from_millis(now - 60_000),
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
        .unwrap();
    }

    c.run(admin, Op::VoicemailBoxesList).await;
    let messages = c
        .run(
            admin,
            Op::VoicemailMessages {
                number: "101".into(),
            },
        )
        .await;
    c.run(
        admin,
        Op::VoicemailMarkRead {
            number: "101".into(),
            message: message_ref(&messages[0]),
        },
    )
    .await;
    let messages = admin
        .call(Op::VoicemailMessages {
            number: "101".into(),
        })
        .await
        .unwrap();
    c.run(
        admin,
        Op::VoicemailMessageDelete {
            number: "101".into(),
            message: message_ref(&messages[0]),
        },
    )
    .await;

    c.run(admin, Op::ConferenceRoomsList).await;
    c.run(
        admin,
        Op::ConferenceLive {
            number: "800".into(),
        },
    )
    .await;
    c.run(
        admin,
        Op::RecordOptionsSet {
            target: RecordTarget::Room,
            key: "800".into(),
            options: RecordOptions {
                enabled: true,
                ..RecordOptions::default()
            },
        },
    )
    .await;
    c.run(
        admin,
        Op::RecordOptionsGet {
            target: RecordTarget::Room,
            key: "800".into(),
        },
    )
    .await;
    c.skip(Op::ConferenceParticipant {
        number: "800".into(),
        channel: "PJSIP/101-00000001".into(),
        action: ParticipantAction::Mute,
    });
    c.skip(Op::ConferenceRoomAction {
        number: "800".into(),
        action: RoomAction::Lock,
    });

    c.run(admin, Op::RecordingsList).await;
    c.run(admin, Op::RecordingGet { id: "r1".into() }).await;
    c.run(admin, Op::RecordingDelete { id: "r2".into() }).await;
}

/// Telefoni, provisioning, tasti, file personalizzati, firmware e rubrica
/// sui telefoni (le parti del tenant).
async fn tenant_phones(c: &mut Contract, admin: &mut Client, root: &mut Client, f: &Fixture) {
    use yggdrasil_telephony::provisioning::custom::TemplateMode;
    use yggdrasil_telephony::provisioning::{Vendor, file_templates, find_model};
    let state = &f.service.state;
    let mac = "80:5e:c0:aa:16:01";
    // Il provisioning di piattaforma serve all'anteprima dei file.
    c.run(
        root,
        Op::PlatformProvisioningSet {
            input: ui::PlatformProvisioningForm {
                public_url: "https://pbx.example.org".into(),
                sip_host: "sip.example.org".into(),
                allow_plain_http: "false".into(),
            },
        },
    )
    .await;
    c.run(
        admin,
        Op::ProvisioningSet {
            input: ui::ProvisioningForm {
                sip_host: String::new(),
                resync_min: "60".into(),
                language: "it".into(),
                networks: String::new(),
                ..ui::ProvisioningForm::default()
            },
        },
    )
    .await;
    c.run(admin, Op::ProvisioningRotate { immediate: false })
        .await;
    c.run(admin, Op::ProvisioningGet).await;
    c.run(admin, Op::PhoneModels).await;
    c.run(
        admin,
        Op::PhoneCreate {
            input: phone_form(mac, "T54W", "101"),
        },
    )
    .await;
    let mut updated = phone_form(mac, "T54W", "101");
    updated.label = "Reception".into();
    c.run(
        admin,
        Op::PhoneUpdate {
            mac: mac.into(),
            input: updated,
        },
    )
    .await;
    c.run(admin, Op::PhonesList).await;
    c.run(admin, Op::PhoneGet { mac: mac.into() }).await;

    // Un telefono sconosciuto che ha chiesto il suo file.
    yggdrasil_telephony::provisioning::note_unknown(
        &acme(state).db,
        &yggdrasil_telephony::provisioning::Mac::parse("00:15:65:aa:bb:cc").unwrap(),
        "192.0.2.50",
        "y000000000108.cfg",
        "Yealink SIP-T54W 96.86.0.70",
        mongodb::bson::DateTime::now(),
    )
    .await
    .unwrap();
    c.run(admin, Op::ProvisioningUnknownList).await;
    c.run(
        admin,
        Op::ProvisioningUnknownDelete {
            mac: "00:15:65:aa:bb:cc".into(),
        },
    )
    .await;

    // Tasti: modello del tenant, poi tasti propri del telefono.
    let keys = vec![key_row(1, "blf", "102", "Bruno")];
    c.run(
        admin,
        Op::PhoneTemplateSet {
            vendor: "yealink".into(),
            model: "T54W".into(),
            keys: keys.clone(),
        },
    )
    .await;
    c.run(admin, Op::PhoneTemplatesList).await;
    c.run(
        admin,
        Op::PhoneTemplateGet {
            vendor: "yealink".into(),
            model: "T54W".into(),
        },
    )
    .await;
    c.run(
        admin,
        Op::PhoneKeysSet {
            mac: mac.into(),
            input: ui::KeysForm {
                mode: "copy".into(),
                keys: Vec::new(),
            },
        },
    )
    .await;
    c.run(admin, Op::PhoneKeysGet { mac: mac.into() }).await;

    // File personalizzati e firmware.
    let t54w = find_model(Vendor::Yealink, "T54W").unwrap();
    file_templates::put_file_template(
        &acme(state).db,
        t54w,
        TemplateMode::Extra,
        "custom.model = {{ phone.model }}",
        &f.admin_id,
        mongodb::bson::DateTime::now(),
    )
    .await
    .unwrap();
    add_firmware(state, 'a', "yealink", &["T54W", "T57W"], "96.86.0.70").await;
    c.run(admin, Op::PhoneFilesList).await;
    c.run(
        admin,
        Op::PhoneFileGet {
            vendor: "yealink".into(),
            model: "T54W".into(),
        },
    )
    .await;
    c.run(
        admin,
        Op::PhoneFilePreview {
            vendor: "yealink".into(),
            model: "T54W".into(),
            mac: Some(mac.into()),
        },
    )
    .await;
    c.run(
        admin,
        Op::FirmwareChoiceSet {
            vendor: "yealink".into(),
            model: "T54W".into(),
            choice: FirmwareChoice::Version {
                version: "96.86.0.70".into(),
            },
        },
    )
    .await;
    c.run(admin, Op::FirmwareList).await;

    // Rubrica sui telefoni.
    c.run(
        admin,
        Op::DirectorySettingsSet {
            settings: directory_form("true", ["true", "true", "false"], "500"),
        },
    )
    .await;
    c.run(admin, Op::DirectorySettingsGet).await;
}

/// Rubrica, utenti, ruoli, applicazioni, token personali e webhook.
async fn tenant_people(c: &mut Contract, admin: &mut Client, root: &mut Client, f: &Fixture) {
    let state = &f.service.state;

    // Rubrica.
    let saved = c
        .run(
            admin,
            Op::ContactSave {
                id: None,
                payload: contact_payload("Mario", "Rossi Srl", &[("cellulare", "3331234567")]),
            },
        )
        .await;
    let id = text(&saved, "/id");
    c.run(
        admin,
        Op::ContactSave {
            id: Some(id.clone()),
            payload: contact_payload("Mario", "Rossi Spa", &[("cellulare", "3331234567")]),
        },
    )
    .await;
    let other = admin
        .call(Op::ContactSave {
            id: None,
            payload: contact_payload("Anna", "", &[("ufficio", "0612345678")]),
        })
        .await
        .unwrap();
    c.run(
        admin,
        Op::ContactsList {
            q: String::new(),
            page: 0,
        },
    )
    .await;
    c.run(admin, Op::ContactGet { id: id.clone() }).await;
    c.run(
        admin,
        Op::ContactLookup {
            number: "3331234567".into(),
        },
    )
    .await;
    c.run(
        admin,
        Op::ContactsSettingsSet {
            caller_name: CallerNameMode::Mai,
        },
    )
    .await;
    c.run(admin, Op::ContactsSettingsGet).await;
    c.skip(Op::ContactsImportPath {
        file: "rubrica.csv".into(),
        mode: ImportMode::Aggiungi,
        dry_run: true,
    });
    c.skip(Op::ContactsExportPath { q: String::new() });
    c.run(admin, Op::ContactDelete { id }).await;
    c.run(
        admin,
        Op::ContactsDelete {
            ids: vec![text(&other, "/id")],
        },
    )
    .await;

    // Ruoli e utenti.
    c.run(admin, Op::ModuleCatalog).await;
    c.run(
        admin,
        Op::RoleCreate {
            input: role_input(
                "centralinisti",
                "Centralinisti",
                &[("Extensions", AccessLevel::Lettura)],
            ),
        },
    )
    .await;
    c.run(
        admin,
        Op::RoleUpdate {
            input: role_input(
                "centralinisti",
                "Centralino",
                &[("Extensions", AccessLevel::Scrittura)],
            ),
        },
    )
    .await;
    c.run(admin, Op::RolesList).await;
    c.run(
        admin,
        Op::RoleGet {
            slug: "centralinisti".into(),
        },
    )
    .await;
    let created = c
        .run(
            admin,
            Op::UserCreate {
                input: user_input("bianca", "", &["centralinisti"]),
            },
        )
        .await;
    let bianca = text(&created, "/user/id");
    c.run(
        admin,
        Op::UserUpdate {
            id: bianca.clone(),
            input: ui::UserUpdateInput {
                display_name: "Bianca Neri".into(),
                email: "bianca@example.com".into(),
                active: true,
            },
        },
    )
    .await;
    c.run(
        admin,
        Op::UserSetRoles {
            id: bianca.clone(),
            roles: Vec::new(),
        },
    )
    .await;
    c.run(
        admin,
        Op::UserResetPassword {
            id: bianca.clone(),
            password: Secret(String::new()),
        },
    )
    .await;
    c.run(
        admin,
        Op::UsersList {
            q: String::new(),
            after: String::new(),
        },
    )
    .await;
    c.run(admin, Op::UserGet { id: bianca.clone() }).await;
    c.run(admin, Op::UserDelete { id: bianca }).await;
    c.run(
        admin,
        Op::RoleDelete {
            slug: "centralinisti".into(),
        },
    )
    .await;
    // Cambio della propria password: con un utente suo, per non toccare
    // la sessione del giro.
    add_user(state, "acme", "cambio", Vec::new()).await;
    let mut cambio = login(&f.service, Some("acme"), "cambio").await;
    c.run(
        &mut cambio,
        Op::PasswordChange {
            current_password: Secret("password123".into()),
            new_password: Secret("una-password-nuova-1".into()),
        },
    )
    .await;

    // Applicazioni e token.
    let app = c
        .run(
            admin,
            Op::ApplicationCreate {
                input: app_input("crm", &[(Module::Extensions, AccessLevel::Lettura)]),
            },
        )
        .await;
    let app_id = text(&app, "/id");
    c.run(
        admin,
        Op::ApplicationUpdate {
            id: app_id.clone(),
            input: ui::ApplicationUpdateInput {
                name: "crm".into(),
                description: "Il CRM".into(),
                grants: app_input("crm", &[(Module::Extensions, AccessLevel::Scrittura)]).grants,
                active: true,
            },
        },
    )
    .await;
    let token = c
        .run(
            admin,
            Op::ApplicationTokenCreate {
                id: app_id.clone(),
                input: token_input("ufficio", ""),
            },
        )
        .await;
    c.run(
        admin,
        Op::ApplicationsList {
            q: String::new(),
            after: String::new(),
        },
    )
    .await;
    c.run(admin, Op::ApplicationGet { id: app_id.clone() })
        .await;
    c.run(
        admin,
        Op::ApplicationTokenRevoke {
            id: app_id.clone(),
            token_id: text(&token, "/token/id"),
        },
    )
    .await;

    // Webhook dell'applicazione, verso un destinatario locale.
    let (addr, sink) = webhook_sink().await;
    state.services.webhooks().set_policy(DestinationPolicy {
        allow_loopback: true,
        lookup: Some(Arc::new(|host: &str| {
            (host == "ricevitore.test")
                .then(|| vec![std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST)])
        })),
        ..Default::default()
    });
    // L'HTTP in chiaro va solo verso una rete interna aperta.
    c.run(
        root,
        Op::PlatformWebhookNetworksSet {
            networks: vec![WebhookNetworkRow {
                network: "10.0.0.0/8".into(),
                tenants: None,
            }],
        },
    )
    .await;
    c.run(root, Op::PlatformWebhookNetworksGet).await;
    // Lista dei database degli script (pezzo 6): sostituita e riletta.
    c.run(
        root,
        Op::ScriptDbNetworksSet {
            networks: vec![yggdrasil_wire::security::ScriptDbNetworkRow {
                network: "127.0.0.1/32".into(),
                ports: vec![3306],
                tenants: None,
            }],
        },
    )
    .await;
    c.run(root, Op::ScriptDbNetworksGet).await;
    let url = format!("http://ricevitore.test:{}/hooks/pbx", addr.port());
    let created = c
        .run(
            admin,
            Op::WebhookCreate {
                app_id: app_id.clone(),
                input: webhook_input(&url),
            },
        )
        .await;
    let webhook_id = text(&created, "/webhook/id");
    let ids = || (app_id.clone(), webhook_id.clone());
    let (app_id_, webhook_id_) = ids();
    c.run(
        admin,
        Op::WebhookUpdate {
            app_id: app_id_,
            webhook_id: webhook_id_,
            input: ui::WebhookUpdateInput {
                url: url.clone(),
                description: "Il CRM".into(),
                events: vec!["*".into()],
                enabled: Some(true),
            },
        },
    )
    .await;
    let (app_id_, webhook_id_) = ids();
    c.run(
        admin,
        Op::WebhookRotateSecret {
            app_id: app_id_,
            webhook_id: webhook_id_,
            keep_previous: true,
        },
    )
    .await;
    sink.ok.store(false, std::sync::atomic::Ordering::SeqCst);
    let (app_id_, webhook_id_) = ids();
    let failed = c
        .run(
            admin,
            Op::WebhookPing {
                app_id: app_id_,
                webhook_id: webhook_id_,
            },
        )
        .await;
    let delivery_id = text(&failed, "/row/id");
    let (app_id_, webhook_id_) = ids();
    c.run(
        admin,
        Op::WebhookDeliveries {
            app_id: app_id_,
            webhook_id: webhook_id_,
            status: String::new(),
            after: String::new(),
        },
    )
    .await;
    let (app_id_, webhook_id_) = ids();
    c.run(
        admin,
        Op::WebhookDelivery {
            app_id: app_id_,
            webhook_id: webhook_id_,
            delivery_id: delivery_id.clone(),
        },
    )
    .await;
    let (app_id_, webhook_id_) = ids();
    c.run(
        admin,
        Op::WebhookDeliveryRetry {
            app_id: app_id_,
            webhook_id: webhook_id_,
            delivery_id,
        },
    )
    .await;
    c.run(
        admin,
        Op::WebhooksList {
            app_id: app_id.clone(),
        },
    )
    .await;
    let (app_id_, webhook_id_) = ids();
    c.run(
        admin,
        Op::WebhookGet {
            app_id: app_id_,
            webhook_id: webhook_id_,
        },
    )
    .await;
    let (app_id_, webhook_id_) = ids();
    c.run(
        admin,
        Op::WebhookDelete {
            app_id: app_id_,
            webhook_id: webhook_id_,
        },
    )
    .await;
    c.run(admin, Op::ApplicationDelete { id: app_id }).await;

    // Token personali.
    let mine = c
        .run(
            admin,
            Op::MyTokenCreate {
                input: my_token_input("portatile"),
            },
        )
        .await;
    let mine_id = text(&mine, "/token/id");
    let other = admin
        .call(Op::MyTokenCreate {
            input: my_token_input("telefono"),
        })
        .await
        .unwrap();
    c.run(
        admin,
        Op::MyTokensList {
            after: String::new(),
        },
    )
    .await;
    c.run(
        admin,
        Op::MyTokenGet {
            id: mine_id.clone(),
        },
    )
    .await;
    c.run(
        admin,
        Op::PersonalTokensList {
            user_id: String::new(),
            status: String::new(),
            after: String::new(),
        },
    )
    .await;
    c.run(
        admin,
        Op::PersonalTokenGet {
            id: mine_id.clone(),
        },
    )
    .await;
    c.run(admin, Op::MyTokenRevoke { id: mine_id }).await;
    c.run(
        admin,
        Op::PersonalTokenRevoke {
            id: text(&other, "/token/id"),
        },
    )
    .await;

    // Portafoglio credenziali.
    let secret = c
        .run(
            admin,
            Op::VaultSecretCreate {
                input: yggdrasil_ui::server::NewSecretInput {
                    name: "crm".to_string(),
                    description: String::new(),
                    kind: "token".to_string(),
                    username: String::new(),
                    value: "valore-di-prova-0123456789".to_string(),
                },
            },
        )
        .await;
    let secret_id = text(&secret, "/id");
    c.run(
        admin,
        Op::VaultSecretsList {
            after: String::new(),
        },
    )
    .await;
    c.run(
        admin,
        Op::VaultSecretGet {
            id: secret_id.clone(),
        },
    )
    .await;
    c.run(
        admin,
        Op::VaultSecretUpdate {
            id: secret_id.clone(),
            input: yggdrasil_ui::server::SecretUpdateInput {
                name: "crm-2".to_string(),
                description: "Chiave del CRM".to_string(),
                username: String::new(),
            },
        },
    )
    .await;
    c.run(
        admin,
        Op::VaultSecretSetValue {
            id: secret_id.clone(),
            value: yggdrasil_tui::Secret("altro-valore-di-prova-9876".to_string()),
        },
    )
    .await;
    c.run(admin, Op::VaultSecretDelete { id: secret_id }).await;

    // Attuatori: un attuatore con un passo, il suo registro, poi via.
    let actuator = c
        .run(
            admin,
            Op::ActuatorCreate {
                number: "690".to_string(),
                name: "Cancello".to_string(),
                description: String::new(),
            },
        )
        .await;
    let actuator_id = text(&actuator, "/id");
    c.run(
        admin,
        Op::ActuatorsList {
            after: String::new(),
        },
    )
    .await;
    c.run(
        admin,
        Op::ActuatorGet {
            id: actuator_id.clone(),
        },
    )
    .await;
    c.run(
        admin,
        Op::ActuatorUpdate {
            id: actuator_id.clone(),
            patch: yggdrasil_wire::actuators::ActuatorPatchInput {
                steps: Some(vec![
                    yggdrasil_wire::flow::Step::Wait(yggdrasil_wire::flow::WaitStep { seconds: 1 }),
                    yggdrasil_wire::flow::Step::Hangup,
                ]),
                ..Default::default()
            },
        },
    )
    .await;
    let run = yggdrasil_heimdall::runs::FlowRun {
        id: mongodb::bson::oid::ObjectId::new(),
        flow: yggdrasil_heimdall::runs::FlowRef {
            kind: "actuator".to_string(),
            id: mongodb::bson::oid::ObjectId::parse_str(&actuator_id).unwrap(),
            number: "690".to_string(),
            name: "Cancello".to_string(),
        },
        call_id: "1700000000.1".to_string(),
        caller_number: "+393331234567".to_string(),
        dialed: "690".to_string(),
        started_at: mongodb::bson::DateTime::from_millis(1_700_000_000_000),
        ended_at: Some(mongodb::bson::DateTime::from_millis(1_700_000_000_500)),
        duration_ms: Some(500),
        outcome: yggdrasil_heimdall::runs::RunOutcome::Completed,
        destination: None,
        error: None,
        steps: Vec::new(),
        fallback: false,
    };
    yggdrasil_heimdall::runs::start_run(
        &f.service
            .state
            .mongo
            .tenant(&yggdrasil_db::TenantSlug::parse("acme").unwrap()),
        &run,
    )
    .await
    .unwrap();
    c.run(
        admin,
        Op::ActuatorRunsList {
            id: actuator_id.clone(),
            after: String::new(),
            outcome: String::new(),
        },
    )
    .await;
    c.run(
        admin,
        Op::ActuatorRunGet {
            id: actuator_id.clone(),
            run_id: run.id.to_hex(),
        },
    )
    .await;
    c.run(admin, Op::ActuatorDelete { id: actuator_id }).await;

    // Instradamenti dinamici: uno col solo riaggancio, il suo registro,
    // poi via.
    let hangup_fallback = yggdrasil_wire::destination::Destination::new(
        yggdrasil_wire::destination::DestinationKind::Hangup,
        "",
    );
    let route = c
        .run(
            admin,
            Op::DynamicRouteCreate {
                input: yggdrasil_wire::dynamic_routes::DynamicRouteInput {
                    name: "moroso".to_string(),
                    description: String::new(),
                    enabled: true,
                    fallback: hangup_fallback,
                    external_class: None,
                    limits: None,
                    steps: vec![yggdrasil_wire::flow::Step::Hangup],
                },
            },
        )
        .await;
    let route_id = text(&route, "/id");
    c.run(
        admin,
        Op::DynamicRoutesList {
            after: String::new(),
        },
    )
    .await;
    c.run(
        admin,
        Op::DynamicRouteGet {
            id: route_id.clone(),
        },
    )
    .await;
    c.run(
        admin,
        Op::DynamicRouteUpdate {
            id: route_id.clone(),
            patch: yggdrasil_wire::dynamic_routes::DynamicRoutePatchInput {
                steps: Some(vec![
                    yggdrasil_wire::flow::Step::Wait(yggdrasil_wire::flow::WaitStep { seconds: 1 }),
                    yggdrasil_wire::flow::Step::Hangup,
                ]),
                ..Default::default()
            },
        },
    )
    .await;
    let route_run = yggdrasil_heimdall::runs::FlowRun {
        id: mongodb::bson::oid::ObjectId::new(),
        flow: yggdrasil_heimdall::runs::FlowRef {
            kind: "dynamic_route".to_string(),
            id: mongodb::bson::oid::ObjectId::parse_str(&route_id).unwrap(),
            number: String::new(),
            name: "moroso".to_string(),
        },
        call_id: "1700000000.2".to_string(),
        caller_number: "+393331234567".to_string(),
        dialed: "0612000700".to_string(),
        started_at: mongodb::bson::DateTime::from_millis(1_700_000_000_000),
        ended_at: Some(mongodb::bson::DateTime::from_millis(1_700_000_000_500)),
        duration_ms: Some(500),
        outcome: yggdrasil_heimdall::runs::RunOutcome::Completed,
        destination: None,
        error: None,
        steps: Vec::new(),
        fallback: true,
    };
    yggdrasil_heimdall::runs::start_run(
        &f.service
            .state
            .mongo
            .tenant(&yggdrasil_db::TenantSlug::parse("acme").unwrap()),
        &route_run,
    )
    .await
    .unwrap();
    c.run(
        admin,
        Op::DynamicRouteRunsList {
            id: route_id.clone(),
            after: String::new(),
            outcome: String::new(),
        },
    )
    .await;
    c.run(
        admin,
        Op::DynamicRouteRunGet {
            id: route_id.clone(),
            run_id: route_run.id.to_hex(),
        },
    )
    .await;
    c.run(admin, Op::DynamicRouteDelete { id: route_id }).await;

    // Script: verifica, creazione, elenco, scheda, modifica, stato
    // dell'isolamento, poi via.
    let script_code = "function main(vars) { return { vars: {} }; }";
    c.run(
        admin,
        Op::ScriptCheck {
            code: script_code.to_string(),
            language: Default::default(),
        },
    )
    .await;
    let script = c
        .run(
            admin,
            Op::ScriptCreate {
                input: yggdrasil_wire::scripts::ScriptInput {
                    name: "crm_moroso".to_string(),
                    description: String::new(),
                    language: Default::default(),
                    code: script_code.to_string(),
                    network: Vec::new(),
                    credentials: Vec::new(),
                    databases: Vec::new(),
                    exec: Vec::new(),
                },
            },
        )
        .await;
    let script_id = text(&script, "/id");
    c.run(
        admin,
        Op::ScriptsList {
            after: String::new(),
        },
    )
    .await;
    c.run(
        admin,
        Op::ScriptGet {
            id: script_id.clone(),
        },
    )
    .await;
    c.run(
        admin,
        Op::ScriptUpdate {
            id: script_id.clone(),
            patch: yggdrasil_wire::scripts::ScriptPatchInput {
                description: Some("Chiede al CRM".to_string()),
                ..Default::default()
            },
        },
    )
    .await;
    c.run(admin, Op::ScriptSandbox).await;
    c.run(admin, Op::ScriptDelete { id: script_id }).await;
}

/// Le eliminazioni del tenant, dopo le letture che vogliono i dati.
async fn tenant_deletions(c: &mut Contract, admin: &mut Client, f: &Fixture) {
    let state = &f.service.state;
    let mac = "80:5e:c0:aa:16:01";
    c.run(
        admin,
        Op::PhoneTemplateDelete {
            vendor: "yealink".into(),
            model: "T54W".into(),
        },
    )
    .await;
    c.run(
        admin,
        Op::PhoneFileDelete {
            vendor: "yealink".into(),
            model: "T54W".into(),
        },
    )
    .await;
    c.run(admin, Op::PhoneDelete { mac: mac.into() }).await;
    c.run(
        admin,
        Op::SecretaryFilterClear {
            number: "101".into(),
        },
    )
    .await;
    c.run(
        admin,
        Op::FollowMeClear {
            number: "101".into(),
        },
    )
    .await;
    c.run(
        admin,
        Op::PageGroupDelete {
            name: "tutti".into(),
        },
    )
    .await;
    // Lo slot occupato blocca l'eliminazione: la chiamata se ne va.
    yggdrasil_telephony::parking::release_slot(&acme(state).db, "principale", 752, "PJSIP/ch-752")
        .await
        .unwrap();
    c.run(
        admin,
        Op::ParkingLotDelete {
            name: "principale".into(),
        },
    )
    .await;
    c.run(
        admin,
        Op::RingGroupDelete {
            name: "squadra".into(),
        },
    )
    .await;
    c.run(
        admin,
        Op::IvrDelete {
            name: "menu".into(),
        },
    )
    .await;
    c.run(
        admin,
        Op::SoundDelete {
            name: "benvenuto".into(),
        },
    )
    .await;
    c.run(
        admin,
        Op::InboundRouteDelete {
            name: "centralino".into(),
        },
    )
    .await;
    for name in ["esterne", "riserva"] {
        c.run(admin, Op::OutboundRouteDelete { name: name.into() })
            .await;
    }
    c.run(
        admin,
        Op::ScheduleDelete {
            name: "ufficio".into(),
        },
    )
    .await;
    c.run(
        admin,
        Op::QueueDelete {
            number: "600".into(),
        },
    )
    .await;
    c.run(
        admin,
        Op::TrunkDelete {
            name: "sede".into(),
        },
    )
    .await;
    c.run(
        admin,
        Op::ExtensionSave {
            input: Box::new(ui::ExtensionSettingsInput {
                encryption: String::new(),
                number: "101".into(),
                display_name: "Interno 101".into(),
                outbound_caller_id: String::new(),
                class_of_service: String::new(),
                max_devices: "1".into(),
                mobile_number: String::new(),
                mobile_mode: ui::MOBILE_TOGETHER.into(),
                mobile_delay: String::new(),
                hot_desk: "false".into(),
                can_record_sounds: String::new(),
                allowed_networks: None,
                webrtc: None,
            }),
        },
    )
    .await;
    c.run(
        admin,
        Op::ClassDelete {
            name: "italia".into(),
        },
    )
    .await;
    c.run(
        admin,
        Op::ExtensionDelete {
            number: "104".into(),
        },
    )
    .await;
}

/// Le operazioni della piattaforma; il ripristino per ultimo.
async fn platform(c: &mut Contract, admin: &mut Client, root: &mut Client, f: &Fixture) {
    c.run(root, Op::PlatformSystemStatus).await;
    c.run(root, Op::PlatformDashboardCounts).await;
    c.run(root, Op::PlatformActiveCalls).await;
    c.run(root, Op::AsteriskStart).await;
    c.run(root, Op::AsteriskStop).await;

    // Trunk per IP: approva e revoca il primo, rifiuta il secondo, che il
    // tenant ripropone.
    let rows = c.run(root, Op::PlatformIpTrunks).await;
    let target = |name: &str| {
        let row = rows
            .as_array()
            .and_then(|rows| rows.iter().find(|row| row["name"] == name))
            .unwrap_or_else(|| panic!("trunk {name} assente: {rows}"));
        ui::PlatformTrunkTarget {
            tenant: text(row, "/tenant"),
            name: name.into(),
            host: text(row, "/host"),
            port: row["port"].to_string(),
        }
    };
    c.run(
        root,
        Op::PlatformTrunkApprove {
            target: target("ipuno"),
        },
    )
    .await;
    c.run(
        root,
        Op::PlatformTrunkRevoke {
            target: target("ipuno"),
            reason: "Host cambiato".into(),
        },
    )
    .await;
    c.run(
        root,
        Op::PlatformTrunkReject {
            target: target("ipdue"),
            reason: "Host sconosciuto".into(),
        },
    )
    .await;
    c.run(
        admin,
        Op::TrunkRequestApproval {
            name: "ipdue".into(),
        },
    )
    .await;

    // Sicurezza.
    let rule = ui::RuleSettings {
        enabled: true,
        threshold: 5,
        window_min: 10,
    };
    c.run(
        root,
        Op::PlatformSecurityNetworkAdd {
            entry: ui::NetworkInput {
                network: "10.0.0.0/8".into(),
                zone: "fidata".into(),
                note: "Sede".into(),
            },
        },
    )
    .await;
    c.run(
        root,
        Op::PlatformSecurityAccessSet {
            access: ui::AccessView {
                sip: "tutti".into(),
                web_tenant: "tutti".into(),
                web_piattaforma: "tutti".into(),
                provisioning: "tutti".into(),
            },
        },
    )
    .await;
    c.run(root, Op::PlatformSecurityNetworks).await;
    c.run(
        root,
        Op::PlatformSecurityNetworkRemove {
            network: "10.0.0.0/8".into(),
        },
    )
    .await;
    c.run(
        root,
        Op::PlatformSecuritySettingsSet {
            input: ui::DetectionSettings {
                sip_password: rule,
                sip_scan: rule,
                web_login: rule,
                prov_scan: rule,
                ban_base_s: 3600,
                ban_max_s: 86_400,
                recidive_s: 604_800,
            },
        },
    )
    .await;
    c.run(
        root,
        Op::PlatformSecurityBanAdd {
            ip: "192.0.2.1".into(),
            duration_s: 3600,
            scope: "sip".into(),
        },
    )
    .await;
    let bans = c
        .run(root, Op::PlatformSecurityBans { history: true })
        .await;
    c.run(
        root,
        Op::PlatformSecurityBanRemove {
            id: text(&bans, "/active/0/id"),
        },
    )
    .await;
    c.run(root, Op::PlatformSecurityEvents).await;
    c.run(root, Op::PlatformSecurityCheck).await;

    // SIP cifrato.
    c.run(
        root,
        Op::SipTlsSet {
            enabled: true,
            restart: false,
        },
    )
    .await;
    c.run(root, Op::SipTlsReload).await;
    c.run(root, Op::SipTlsGet).await;

    // Provisioning, TFTP, firmware.
    c.run(root, Op::PlatformProvisioningGet).await;
    c.run(
        root,
        Op::TftpSet {
            enabled: true,
            port: Some(7070),
        },
    )
    .await;
    c.run(root, Op::TftpGet).await;
    c.run(
        root,
        Op::FirmwareDefaultSet {
            vendor: "yealink".into(),
            model: "T54W".into(),
            version: Some("96.86.0.70".into()),
        },
    )
    .await;
    c.run(root, Op::FirmwareLibrary).await;
    c.run(
        root,
        Op::FirmwareDefaultSet {
            vendor: "yealink".into(),
            model: "T54W".into(),
            version: None,
        },
    )
    .await;
    c.run(
        admin,
        Op::FirmwareChoiceSet {
            vendor: "yealink".into(),
            model: "T54W".into(),
            choice: FirmwareChoice::Platform,
        },
    )
    .await;
    c.run(
        root,
        Op::FirmwareDelete {
            short_id: "aaaaaaaaaaaaaaaa".into(),
        },
    )
    .await;

    // Utenti di un tenant dalla piattaforma.
    let created = c
        .run(
            root,
            Op::PlatformTenantUserCreate {
                slug: "beta".into(),
                input: user_input("bob", "", &[]),
            },
        )
        .await;
    let bob = text(&created, "/user/id");
    c.run(
        root,
        Op::PlatformTenantUserSetRoles {
            slug: "beta".into(),
            id: bob.clone(),
            roles: Vec::new(),
        },
    )
    .await;
    c.run(
        root,
        Op::PlatformTenantUserResetPassword {
            slug: "beta".into(),
            id: bob,
            password: Secret(String::new()),
        },
    )
    .await;
    c.run(
        root,
        Op::PlatformTenantUsersList {
            slug: "beta".into(),
        },
    )
    .await;

    // Approvazioni degli script: due richieste di programmi del tenant,
    // una approvata e poi revocata, l'altra rifiutata.
    yggdrasil_db::apply_pending(
        &f.service.state.mongo.control(),
        &yggdrasil_heimdall::exec_approvals::SANDBOX_MIGRATIONS,
    )
    .await
    .unwrap();
    let with_program = |name: &str| yggdrasil_wire::scripts::ScriptInput {
        name: name.to_string(),
        description: String::new(),
        language: Default::default(),
        code: "function main(vars) { return { vars: {} }; }".to_string(),
        network: Vec::new(),
        credentials: Vec::new(),
        databases: Vec::new(),
        exec: vec![yggdrasil_wire::scripts::ExecGrant {
            name: "prog".to_string(),
            path: "/usr/bin/echo".to_string(),
            args: vec![yggdrasil_wire::scripts::ArgRule::Literal(
                "ciao".to_string(),
            )],
            read_paths: Vec::new(),
            reason: "prova del contratto".to_string(),
        }],
    };
    let first = c
        .run(
            admin,
            Op::ScriptCreate {
                input: with_program("approvato"),
            },
        )
        .await;
    let second = c
        .run(
            admin,
            Op::ScriptCreate {
                input: with_program("rifiutato"),
            },
        )
        .await;
    let pending = c
        .run(
            root,
            Op::PlatformScriptApprovals {
                tab: "pending".into(),
                after: String::new(),
            },
        )
        .await;
    let request_of = |name: &str| {
        pending["items"]
            .as_array()
            .and_then(|rows| rows.iter().find(|row| row["script_name"] == name))
            .map(|row| text(row, "/id"))
            .unwrap_or_else(|| panic!("richiesta di {name} assente: {pending}"))
    };
    let (approve_id, refuse_id) = (request_of("approvato"), request_of("rifiutato"));
    c.run(
        root,
        Op::PlatformScriptApproval {
            id: approve_id.clone(),
        },
    )
    .await;
    c.run(
        root,
        Op::PlatformScriptApprove {
            id: approve_id.clone(),
            note: "ok".into(),
        },
    )
    .await;
    c.run(
        root,
        Op::PlatformScriptRevoke {
            id: approve_id,
            note: String::new(),
        },
    )
    .await;
    c.run(
        root,
        Op::PlatformScriptRefuse {
            id: refuse_id,
            note: "non serve".into(),
        },
    )
    .await;
    for tab in ["approved", "refused"] {
        c.run(
            root,
            Op::PlatformScriptApprovals {
                tab: tab.into(),
                after: String::new(),
            },
        )
        .await;
    }
    c.run(
        admin,
        Op::ScriptDelete {
            id: text(&first, "/id"),
        },
    )
    .await;
    c.run(
        admin,
        Op::ScriptDelete {
            id: text(&second, "/id"),
        },
    )
    .await;

    // Backup: impostazioni, esecuzione, stato, ripristino di `beta`,
    // cancellazione.
    c.run(
        root,
        Op::PlatformBackupSettingsSet {
            input: ui::BackupSettingsView {
                conserva: 14,
                ..ui::BackupSettingsView::default()
            },
        },
    )
    .await;
    let name = c.run(root, Op::PlatformBackupRun).await;
    let name = name.as_str().expect("nome del backup").to_string();
    wait_for_backup(&f.backups, &name).await;
    c.run(root, Op::PlatformBackupStatus).await;
    c.run(
        root,
        Op::PlatformBackupRestore {
            name: name.clone(),
            tenant: "beta".into(),
        },
    )
    .await;
    c.run(root, Op::PlatformBackupDelete { name }).await;
}

/// Il giro intero, su un servizio solo.
async fn sweep() -> Contract {
    let f = fixture().await;
    let mut c = Contract::default();
    let mut admin = login(&f.service, Some("acme"), "admin").await;
    let mut root = login(&f.service, None, "root").await;
    tenant_configuration(&mut c, &mut admin, &f).await;
    tenant_call_apps(&mut c, &mut admin, &f).await;
    tenant_voice(&mut c, &mut admin, &f).await;
    tenant_phones(&mut c, &mut admin, &mut root, &f).await;
    tenant_people(&mut c, &mut admin, &mut root, &f).await;
    platform(&mut c, &mut admin, &mut root, &f).await;
    tenant_deletions(&mut c, &mut admin, &f).await;
    c
}

/// Ogni `Op` che restituisce dati, eseguita davvero sul canale, risponde
/// con un JSON che si decodifica nel tipo che la TUI usa per quella `Op`.
#[tokio::test]
async fn op_responses_decode_in_tui_types() {
    let c = sweep().await;
    let (decoded, not_executable, no_payload) = c.counts();
    eprintln!(
        "contratto della TUI: {decoded} decodificate, {not_executable} non eseguibili, \
         {no_payload} senza dati"
    );
    for (name, reason) in &c.not_executable {
        eprintln!("  non eseguibile {name}: {reason}");
    }
    assert!(c.failures.is_empty(), "{}", c.failures.join("\n"));
}

/// Il `match` di [`tui_reply`] prova che ogni `Op` ha la sua riga; qui in
/// più ogni `Op` del protocollo è stata eseguita con successo (e, se ha
/// dati, decodificata) almeno una volta, o è segnata non eseguibile.
#[tokio::test]
async fn every_op_is_covered() {
    let all = all_op_names();
    assert!(all.len() > 200, "nomi delle Op non letti: {all:?}");
    let c = sweep().await;
    let covered: BTreeSet<String> = c
        .executed
        .keys()
        .chain(c.not_executable.keys())
        .map(|name| name.to_string())
        .collect();
    let missing: Vec<&String> = all.difference(&covered).collect();
    assert!(
        missing.is_empty(),
        "Op mai eseguite né segnate non eseguibili: {missing:?}\n{}",
        c.failures.join("\n")
    );
    // Nessun nome sconosciuto: i nomi del registro sono quelli di `Op::name`.
    let unknown: Vec<&String> = covered.difference(&all).collect();
    assert!(unknown.is_empty(), "{unknown:?}");
}
