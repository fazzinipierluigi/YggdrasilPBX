//! Server function di audio, IVR, ring group, operatori delle code e
//! follow-me. Il backend (`yggdrasil_server::ui_call_apps`) controlla il
//! permesso sul tenant dell'argomento. I moduli annidati viaggiano come JSON
//! nel campo `payload`.

use super::manage::ManageError;
use super::routes::DestinationOption;
use super::rules::RuleDestination;
use leptos::prelude::*;
use serde::{Deserialize, Serialize};

/// Elementi da scegliere in una destinazione: ogni elenco solo a chi vede il
/// modulo (altrimenti il nome si scrive).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DestinationChoices {
    pub extensions: Option<Vec<DestinationOption>>,
    pub queues: Option<Vec<DestinationOption>>,
    pub ivrs: Option<Vec<DestinationOption>>,
    pub ring_groups: Option<Vec<DestinationOption>>,
    pub sounds: Option<Vec<DestinationOption>>,
    /// Caselle vocali attive (numero dell'interno), con `Voicemail: Elenco`.
    #[serde(default)]
    pub voicemail: Option<Vec<DestinationOption>>,
    /// Sale di conferenza, con `Conferences: Elenco`.
    #[serde(default)]
    pub conferences: Option<Vec<DestinationOption>>,
    /// Attuatori, con `Actuators: Elenco`.
    #[serde(default)]
    pub actuators: Option<Vec<DestinationOption>>,
    /// Instradamenti dinamici (il nome), con `DynamicRoutes: Elenco`.
    #[serde(default)]
    pub dynamic_routes: Option<Vec<DestinationOption>>,
    /// Classi di servizio per le uscite esterne.
    pub classes: Vec<String>,
}

/// Stato di un audio.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Hash)]
pub enum SoundState {
    Uploaded,
    Recorded,
    Pending,
}

impl SoundState {
    pub fn label(self) -> &'static str {
        match self {
            SoundState::Uploaded => "Caricato",
            SoundState::Recorded => "Registrato dal telefono",
            SoundState::Pending => "Da registrare",
        }
    }
}

/// Audio della libreria.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Hash)]
pub struct SoundRow {
    pub name: String,
    pub description: String,
    pub duration_ms: u32,
    pub state: SoundState,
    pub phone_code: String,
    /// Chi lo usa, già in italiano.
    pub used_by: Vec<String>,
}

/// Uscita esterna rifiutata (Ruling 7): dove, verso quale numero, da quale
/// rotta e trunk; i nomi solo a chi ha `Routes: Elenco` e `Trunks: Elenco`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RefusedExit {
    pub step: String,
    pub number: String,
    pub route: Option<String>,
    pub trunk: Option<String>,
}

/// Opzione di un IVR.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IvrOptionForm {
    pub key: String,
    pub destination: RuleDestination,
}

/// Modulo di un IVR.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IvrForm {
    pub name: String,
    pub number: String,
    pub greeting: String,
    pub options: Vec<IvrOptionForm>,
    pub timeout_s: u8,
    pub timeout_repeats: u8,
    pub no_input: RuleDestination,
    pub invalid_sound: String,
    pub invalid_attempts: u8,
    pub invalid: RuleDestination,
    pub direct_dial: bool,
    pub external_class: String,
}

/// IVR con chi lo usa e le uscite rifiutate.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IvrDetail {
    pub form: IvrForm,
    pub used_by: Vec<String>,
    pub refused: Vec<RefusedExit>,
}

/// Membro di un ring group.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RingMemberForm {
    pub external: bool,
    pub number: String,
}

/// Modulo di un ring group; `strategy`: `all`, `ordered`, `memory`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RingGroupForm {
    pub name: String,
    pub number: String,
    pub strategy: String,
    pub members: Vec<RingMemberForm>,
    pub ring_s: u8,
    pub no_answer: RuleDestination,
    pub cid_prefix: String,
    pub confirm_external: bool,
    pub external_class: String,
}

/// Ring group con chi lo usa e le uscite rifiutate.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RingGroupDetail {
    pub form: RingGroupForm,
    pub used_by: Vec<String>,
    pub refused: Vec<RefusedExit>,
}

/// Riga di un elenco di IVR o ring group.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Hash)]
pub struct CallAppRow {
    pub name: String,
    pub number: String,
    pub summary: String,
}

/// Passo del follow-me.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FollowMeStepForm {
    pub destination: RuleDestination,
    pub ring_s: u8,
}

/// Modulo del follow-me.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FollowMeForm {
    pub initial_ring_s: u8,
    pub steps: Vec<FollowMeStepForm>,
    pub confirm_external: bool,
}

/// Follow-me di un interno.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FollowMeView {
    pub form: Option<FollowMeForm>,
    pub active: bool,
    pub refused: Vec<RefusedExit>,
}

/// Impostazioni complete di una coda.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueueAppForm {
    pub moh_sounds: Vec<String>,
    pub moh_random: bool,
    pub join_sound: String,
    pub announce_every_s: u16,
    pub announce_position: bool,
    pub announce_holdtime: bool,
    pub periodic_sound: String,
    pub max_wait_s: String,
    pub on_timeout: Option<RuleDestination>,
    pub max_len: String,
    pub on_full: Option<RuleDestination>,
    pub on_no_agents: Option<RuleDestination>,
    pub agent_ring_s: u8,
    pub retry_s: u8,
    pub wrapup_s: u16,
    pub dynamic_agents: Vec<String>,
}

pub use yggdrasil_wire::call_apps::AgentLive;

/// Vista dal vivo di una coda.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueueLiveView {
    pub agents: Vec<AgentLive>,
    pub waiting: u32,
}

#[cfg(feature = "ssr")]
pub use backend::CallAppsBackend;

#[cfg(feature = "ssr")]
mod backend {
    use super::*;
    use crate::server::manage::ManageFuture;

    /// Implementazione lato server, nel [`crate::server::ManageBackend`].
    #[derive(Debug, Clone, Copy)]
    pub struct CallAppsBackend {
        pub sounds_list: fn(String) -> ManageFuture<Vec<SoundRow>>,
        pub sound_get: fn(String, String) -> ManageFuture<Option<SoundRow>>,
        pub sound_create: fn(String, String, String, String) -> ManageFuture<()>,
        pub sound_update: fn(String, String, String, String) -> ManageFuture<()>,
        pub sound_delete: fn(String, String) -> ManageFuture<()>,
        pub ivrs_list: fn(String) -> ManageFuture<Vec<CallAppRow>>,
        pub ivr_get: fn(String, String) -> ManageFuture<Option<IvrDetail>>,
        pub ivr_options: fn(String) -> ManageFuture<DestinationChoices>,
        pub ivr_save: fn(String, bool, String) -> ManageFuture<()>,
        pub ivr_delete: fn(String, String) -> ManageFuture<()>,
        pub ring_groups_list: fn(String) -> ManageFuture<Vec<CallAppRow>>,
        pub ring_group_get: fn(String, String) -> ManageFuture<Option<RingGroupDetail>>,
        pub ring_group_options: fn(String) -> ManageFuture<DestinationChoices>,
        pub ring_group_save: fn(String, bool, String) -> ManageFuture<()>,
        pub ring_group_delete: fn(String, String) -> ManageFuture<()>,
        pub queue_app_get: fn(String, String) -> ManageFuture<Option<QueueAppForm>>,
        pub queue_app_options: fn(String) -> ManageFuture<DestinationChoices>,
        pub queue_app_save: fn(String, String, String) -> ManageFuture<()>,
        pub queue_live: fn(String, String) -> ManageFuture<QueueLiveView>,
        pub queue_agent_action: fn(String, String, String, String) -> ManageFuture<()>,
        pub follow_me_get: fn(String, String) -> ManageFuture<FollowMeView>,
        pub follow_me_options: fn(String) -> ManageFuture<DestinationChoices>,
        pub follow_me_save: fn(String, String, String) -> ManageFuture<()>,
        pub follow_me_clear: fn(String, String) -> ManageFuture<()>,
        pub follow_me_set_active: fn(String, String, bool) -> ManageFuture<()>,
        pub trunk_foreign_cli_set: fn(String, String, bool) -> ManageFuture<()>,
        pub tenant_language_get: fn(String) -> ManageFuture<String>,
        pub tenant_language_set: fn(String, String) -> ManageFuture<()>,
        pub inbound_route_refused: fn(String, String) -> ManageFuture<Vec<RefusedExit>>,
    }
}

/// Backend dal contesto.
#[cfg(feature = "ssr")]
fn apps() -> Result<CallAppsBackend, ManageError> {
    Ok(super::manage::manage_backend()?.call_apps)
}

macro_rules! call_app_fn {
    ($(#[$doc:meta])* $endpoint:literal, $name:ident ( $($arg:ident : $ty:ty),* ) -> $out:ty) => {
        $(#[$doc])*
        #[server(prefix = "/api", endpoint = $endpoint)]
        pub async fn $name(tenant: String, $($arg: $ty),*) -> Result<$out, ManageError> {
            (apps()?.$name)(tenant, $($arg),*).await
        }
    };
}

call_app_fn!(/// `Sounds: Elenco`.
    "sounds_list", sounds_list() -> Vec<SoundRow>);
call_app_fn!(
    /// `Sounds: Elenco`.
    "sound_get",
    sound_get(name: String) -> Option<SoundRow>
);
call_app_fn!(
    /// Voce da registrare dal telefono. `Sounds: Scrittura`.
    "sound_create",
    sound_create(name: String, description: String, phone_code: String) -> ()
);
call_app_fn!(
    /// `Sounds: Scrittura`.
    "sound_update",
    sound_update(name: String, description: String, phone_code: String) -> ()
);
call_app_fn!(
    /// `Sounds: Scrittura`.
    "sound_delete",
    sound_delete(name: String) -> ()
);
call_app_fn!(/// `Ivr: Elenco`.
    "ivrs_list", ivrs_list() -> Vec<CallAppRow>);
call_app_fn!(
    /// `Ivr: Elenco`.
    "ivr_get",
    ivr_get(name: String) -> Option<IvrDetail>
);
call_app_fn!(/// `Ivr: Scrittura`.
    "ivr_options", ivr_options() -> DestinationChoices);
call_app_fn!(
    /// Crea (`creating`) o modifica. `Ivr: Scrittura`.
    "ivr_save",
    ivr_save(creating: bool, payload: String) -> ()
);
call_app_fn!(
    /// `Ivr: Scrittura`.
    "ivr_delete",
    ivr_delete(name: String) -> ()
);
call_app_fn!(/// `RingGroups: Elenco`.
    "ring_groups_list", ring_groups_list() -> Vec<CallAppRow>);
call_app_fn!(
    /// `RingGroups: Elenco`.
    "ring_group_get",
    ring_group_get(name: String) -> Option<RingGroupDetail>
);
call_app_fn!(/// `RingGroups: Scrittura`.
    "ring_group_options", ring_group_options() -> DestinationChoices);
call_app_fn!(
    /// Crea (`creating`) o modifica. `RingGroups: Scrittura`.
    "ring_group_save",
    ring_group_save(creating: bool, payload: String) -> ()
);
call_app_fn!(
    /// `RingGroups: Scrittura`.
    "ring_group_delete",
    ring_group_delete(name: String) -> ()
);
call_app_fn!(
    /// `Queues: Lettura`.
    "queue_app_get",
    queue_app_get(number: String) -> Option<QueueAppForm>
);
call_app_fn!(/// `Queues: Scrittura`.
    "queue_app_options", queue_app_options() -> DestinationChoices);
call_app_fn!(
    /// `Queues: Scrittura`.
    "queue_app_save",
    queue_app_save(number: String, payload: String) -> ()
);
call_app_fn!(
    /// `Queues: Elenco`.
    "queue_live",
    queue_live(number: String) -> QueueLiveView
);
call_app_fn!(
    /// `action`: `login`, `logout`, `pause`, `resume`. `Queues: Scrittura`.
    "queue_agent_action",
    queue_agent_action(number: String, extension: String, action: String) -> ()
);
call_app_fn!(
    /// `Extensions: Elenco` (Ruling 9).
    "follow_me_get",
    follow_me_get(number: String) -> FollowMeView
);
call_app_fn!(/// `Extensions: Scrittura`.
    "follow_me_options", follow_me_options() -> DestinationChoices);
call_app_fn!(
    /// `Extensions: Scrittura`.
    "follow_me_save",
    follow_me_save(number: String, payload: String) -> ()
);
call_app_fn!(
    /// `Extensions: Scrittura`.
    "follow_me_clear",
    follow_me_clear(number: String) -> ()
);
call_app_fn!(
    /// `Extensions: Scrittura`.
    "follow_me_set_active",
    follow_me_set_active(number: String, active: bool) -> ()
);
call_app_fn!(
    /// `Trunks: Scrittura`.
    "trunk_foreign_cli_set",
    trunk_foreign_cli_set(name: String, accepts: bool) -> ()
);
call_app_fn!(/// `Cdr: Lettura`.
    "tenant_language_get", tenant_language_get() -> String);
call_app_fn!(
    /// `Cdr: Scrittura`.
    "tenant_language_set",
    tenant_language_set(language: String) -> ()
);
call_app_fn!(
    /// Uscite esterne rifiutate di una rotta in entrata. `Routes: Lettura`.
    "inbound_route_refused",
    inbound_route_refused(name: String) -> Vec<RefusedExit>
);
