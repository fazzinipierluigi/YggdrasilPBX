//! Sale di conferenza del tenant per REST, pannello e TUI: elenco, lettura,
//! creazione, modifica e cancellazione (PIN solo in scrittura), vista dal
//! vivo con i numeri mascherati senza `PersonalData` e comandi sulla sala
//! viva. Vedi
//! `docs/superpowers/specs/2026-11-25-phase2-voicemail-conferences-design.md`,
//! §4 e §6.
//!
//! I comandi passano da [`crate::call_services::conference::ConferenceControl`]
//! con lo stesso registro delle sale dell'applicazione ARI
//! (`AppState::services`): il controllo che il canale sia in quella sala di
//! quel tenant è suo. Senza applicazione collegata rispondono `Unavailable`
//! (503).

use super::cdr::shown_number;
use super::{ServiceError, regenerate_and_reload};
use crate::tenant::{AppState, TenantContext};
use mongodb::bson::DateTime;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use yggdrasil_ari::ActiveCalls;
use yggdrasil_telephony::TelephonyError;
use yggdrasil_telephony::cdr::number::normalize;
use yggdrasil_telephony::conference::{
    self as domain, ConferenceRoom, ConferenceRoomView, Role, list_sessions,
};
use yggdrasil_telephony::extension::find_extension;
use yggdrasil_telephony::settings;
use yggdrasil_telephony::voicemail::{Secret, SecretInput};

/// Campi di una sala (il numero è a parte: in modifica non cambia). Un campo
/// assente prende il valore predefinito, tranne i PIN: assenti (o `keep`)
/// restano quelli salvati, `{"set": ""}` li toglie.
#[derive(Debug, Clone, Deserialize)]
pub struct RoomInput {
    pub name: String,
    #[serde(default)]
    pub user_pin: Option<SecretInput>,
    #[serde(default)]
    pub admin_pin: Option<SecretInput>,
    #[serde(default)]
    pub max_members: Option<u32>,
    #[serde(default)]
    pub wait_for_admin: bool,
    #[serde(default)]
    pub end_on_admin_leave: bool,
    #[serde(default)]
    pub muted_on_join: bool,
    #[serde(default)]
    pub announce_count: Option<bool>,
    #[serde(default)]
    pub join_leave_sound: bool,
    #[serde(default)]
    pub music_class: Option<String>,
    #[serde(default)]
    pub trunk_reachable: bool,
    /// Registra la sala; assente: resta com'è (un salvataggio che non lo
    /// manda non la spegne).
    #[serde(default)]
    pub record: Option<bool>,
    /// Audio dell'avviso a chi entra; assente: resta com'è, vuoto: quello
    /// predefinito.
    #[serde(default)]
    pub record_announce_sound: Option<String>,
}

/// Il PIN che risulta da `input` e dal salvato `current`.
fn merge_pin(input: Option<SecretInput>, current: Option<&Secret>) -> Option<Secret> {
    match input {
        Some(SecretInput::Set(value)) if value.is_empty() => None,
        Some(SecretInput::Set(value)) => Some(Secret::new(&value)),
        Some(SecretInput::Keep) | None => current.cloned(),
    }
}

impl RoomInput {
    fn into_room(self, number: &str, current: Option<&ConferenceRoom>) -> ConferenceRoom {
        let mut room = ConferenceRoom::new(&self.name, number);
        room.user_pin = merge_pin(self.user_pin, current.and_then(|c| c.user_pin.as_ref()));
        room.admin_pin = merge_pin(self.admin_pin, current.and_then(|c| c.admin_pin.as_ref()));
        room.max_members = self.max_members.unwrap_or(room.max_members);
        room.wait_for_admin = self.wait_for_admin;
        room.end_on_admin_leave = self.end_on_admin_leave;
        room.muted_on_join = self.muted_on_join;
        room.announce_count = self.announce_count.unwrap_or(room.announce_count);
        room.join_leave_sound = self.join_leave_sound;
        room.music_class = super::non_empty(self.music_class);
        room.trunk_reachable = self.trunk_reachable;
        room.record = self
            .record
            .or_else(|| current.map(|current| current.record))
            .unwrap_or(false);
        room.record_announce_sound = match self.record_announce_sound {
            Some(sound) => super::non_empty(Some(sound.trim().to_string())),
            None => current.and_then(|current| current.record_announce_sound.clone()),
        };
        room
    }
}

/// Modifica parziale della v1 (spec 7b §12): un campo assente resta com'è.
/// `user_pin`/`admin_pin`: `Some(Some(pin))` lo imposta, `Some(None)` (o
/// vuoto) lo toglie. `music_class: Some(None)` (o vuota) toglie la classe;
/// `record_announce_sound: Some(None)` (o vuoto) torna all'avviso
/// predefinito. `Debug` oscura i PIN.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct RoomPatch {
    pub name: Option<String>,
    pub user_pin: Option<Option<String>>,
    pub admin_pin: Option<Option<String>>,
    pub max_members: Option<u32>,
    pub wait_for_admin: Option<bool>,
    pub end_on_admin_leave: Option<bool>,
    pub muted_on_join: Option<bool>,
    pub announce_count: Option<bool>,
    pub join_leave_sound: Option<bool>,
    pub music_class: Option<Option<String>>,
    pub trunk_reachable: Option<bool>,
    pub record: Option<bool>,
    pub record_announce_sound: Option<Option<String>>,
}

/// Come appare un PIN nel `Debug`: mai il valore.
fn hidden_pin(pin: &Option<Option<String>>) -> &'static str {
    match pin {
        Some(Some(_)) => "<oscurato>",
        Some(None) => "<tolto>",
        None => "<assente>",
    }
}

impl std::fmt::Debug for RoomPatch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RoomPatch")
            .field("name", &self.name)
            .field("user_pin", &hidden_pin(&self.user_pin))
            .field("admin_pin", &hidden_pin(&self.admin_pin))
            .field("max_members", &self.max_members)
            .field("wait_for_admin", &self.wait_for_admin)
            .field("end_on_admin_leave", &self.end_on_admin_leave)
            .field("muted_on_join", &self.muted_on_join)
            .field("announce_count", &self.announce_count)
            .field("join_leave_sound", &self.join_leave_sound)
            .field("music_class", &self.music_class)
            .field("trunk_reachable", &self.trunk_reachable)
            .field("record", &self.record)
            .field("record_announce_sound", &self.record_announce_sound)
            .finish()
    }
}

impl RoomPatch {
    /// Nessun campo da cambiare.
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// La sala `current` con i campi presenti cambiati.
    fn apply(self, current: &ConferenceRoom) -> ConferenceRoom {
        let pin = |change: Option<Option<String>>, saved: &Option<Secret>| match change {
            Some(pin) => super::non_empty(pin).map(|pin| Secret::new(&pin)),
            None => saved.clone(),
        };
        let mut room = current.clone();
        if let Some(name) = self.name {
            room.name = name;
        }
        room.user_pin = pin(self.user_pin, &current.user_pin);
        room.admin_pin = pin(self.admin_pin, &current.admin_pin);
        room.max_members = self.max_members.unwrap_or(room.max_members);
        room.wait_for_admin = self.wait_for_admin.unwrap_or(room.wait_for_admin);
        room.end_on_admin_leave = self.end_on_admin_leave.unwrap_or(room.end_on_admin_leave);
        room.muted_on_join = self.muted_on_join.unwrap_or(room.muted_on_join);
        room.announce_count = self.announce_count.unwrap_or(room.announce_count);
        room.join_leave_sound = self.join_leave_sound.unwrap_or(room.join_leave_sound);
        if let Some(music_class) = self.music_class {
            room.music_class = super::non_empty(music_class);
        }
        room.trunk_reachable = self.trunk_reachable.unwrap_or(room.trunk_reachable);
        room.record = self.record.unwrap_or(room.record);
        if let Some(sound) = self.record_announce_sound {
            room.record_announce_sound =
                super::non_empty(sound.map(|sound| sound.trim().to_string()));
        }
        room
    }
}

/// Un partecipante nella vista dal vivo.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct LiveParticipant {
    /// Canale ARI: l'argomento dei comandi.
    pub channel: String,
    /// Numero di chi è in sala: un interno com'è, un numero esterno completo
    /// con `PersonalData: Lettura` e censurato senza. `None` se la chiamata
    /// non è nota (chiamate attive non disponibili).
    pub caller: Option<String>,
    pub role: Role,
    pub muted: bool,
    /// Secondi dall'ingresso.
    pub joined_s: u64,
}

/// Vista dal vivo di una sala.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct ConferenceLive {
    pub number: String,
    pub name: String,
    pub locked: bool,
    pub participants: Vec<LiveParticipant>,
}

/// Comando su un partecipante.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ParticipantCommand {
    Mute,
    Unmute,
    Kick,
}

/// Comando sulla sala.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RoomCommand {
    Lock,
    Unlock,
    End,
}

fn write_error(error: TelephonyError, field: &'static str) -> ServiceError {
    match error {
        TelephonyError::AlreadyExists => ServiceError::Duplicate { field: "number" },
        TelephonyError::Conflict(message) => ServiceError::Invalid {
            field: "trunk_reachable",
            message,
        },
        TelephonyError::InvalidValue(message) | TelephonyError::InvalidIdentifier(message) => {
            let field = if message.starts_with("PIN partecipanti") || message.contains("PIN dei") {
                "user_pin"
            } else if message.starts_with("PIN moderatori") {
                "admin_pin"
            } else if message.starts_with("partecipanti") {
                "max_members"
            } else if message.starts_with("nome") {
                "name"
            } else {
                field
            };
            ServiceError::Invalid { field, message }
        }
        error => ServiceError::from_validation(error, field, false),
    }
}

/// Le sale del tenant, per numero, senza PIN.
pub async fn list(
    _state: &AppState,
    tenant: &TenantContext,
) -> Result<Vec<ConferenceRoomView>, ServiceError> {
    Ok(domain::list_rooms(&tenant.db)
        .await
        .map_err(ServiceError::internal)?
        .iter()
        .map(ConferenceRoomView::from)
        .collect())
}

async fn find(tenant: &TenantContext, number: &str) -> Result<ConferenceRoom, ServiceError> {
    domain::find_room(&tenant.db, number)
        .await
        .map_err(ServiceError::internal)?
        .ok_or(ServiceError::NotFound)
}

/// La sala `number`, senza PIN.
pub async fn get(
    _state: &AppState,
    tenant: &TenantContext,
    number: &str,
) -> Result<ConferenceRoomView, ServiceError> {
    Ok(ConferenceRoomView::from(&find(tenant, number).await?))
}

/// Crea la sala `number` e rigenera la configurazione. `Duplicate` se il
/// numero è già usato o il nome c'è già.
pub async fn create(
    state: &AppState,
    tenant: &TenantContext,
    number: &str,
    input: RoomInput,
) -> Result<ConferenceRoomView, ServiceError> {
    let room = input.into_room(number, None);
    let room = domain::create_room(&tenant.db, &room)
        .await
        .map_err(|error| write_error(error, "number"))?;
    regenerate_and_reload(state).await?;
    Ok(ConferenceRoomView::from(&room))
}

/// Sostituisce i campi della sala `number` e rigenera la configurazione.
pub async fn update(
    state: &AppState,
    tenant: &TenantContext,
    number: &str,
    input: RoomInput,
) -> Result<ConferenceRoomView, ServiceError> {
    // Prima l'esistenza: una sala inesistente è 404 anche con campi non
    // validi.
    let current = find(tenant, number).await?;
    let room = input.into_room(number, Some(&current));
    replace(tenant, &room).await?;
    regenerate_and_reload(state).await?;
    Ok(ConferenceRoomView::from(&room))
}

/// Modifica parziale della v1: i campi presenti sulla sala salvata, tutte
/// le regole del dominio controllate prima della scrittura (PIN numerici,
/// partecipanti, sala raggiungibile da trunk), una rigenerazione. Le
/// funzioni del pannello non cambiano.
pub async fn patch(
    state: &AppState,
    tenant: &TenantContext,
    number: &str,
    changes: RoomPatch,
) -> Result<ConferenceRoomView, ServiceError> {
    let current = find(tenant, number).await?;
    let room = changes.apply(&current);
    replace(tenant, &room).await?;
    regenerate_and_reload(state).await?;
    Ok(ConferenceRoomView::from(&room))
}

/// Sostituisce la sala `room.number` con `room`, controllata dal dominio.
async fn replace(tenant: &TenantContext, room: &ConferenceRoom) -> Result<(), ServiceError> {
    match domain::update_room(&tenant.db, room).await {
        Ok(true) => Ok(()),
        Ok(false) => Err(ServiceError::NotFound),
        Err(error) => Err(write_error(error, "name")),
    }
}

/// Cancella la sala `number`; `InUse` con chi la usa.
pub async fn delete(
    state: &AppState,
    tenant: &TenantContext,
    number: &str,
) -> Result<(), ServiceError> {
    match domain::delete_room(&tenant.db, number).await {
        Ok(true) => {}
        Ok(false) => return Err(ServiceError::NotFound),
        Err(error) => return Err(write_error(error, "number")),
    }
    regenerate_and_reload(state).await
}

/// Vista dal vivo della sala `number`. `numbers_visible`: l'utente ha
/// `PersonalData: Lettura`. Il numero viene dalle chiamate attive di ARI
/// (`AppState::active_calls`), il resto dalle sessioni della sala.
pub async fn live(
    state: &AppState,
    tenant: &TenantContext,
    number: &str,
    numbers_visible: bool,
) -> Result<ConferenceLive, ServiceError> {
    let room = find(tenant, number).await?;
    let sessions = list_sessions(&tenant.db, Some(number))
        .await
        .map_err(ServiceError::internal)?;
    let country = settings::get_settings(&tenant.db)
        .await
        .map_err(ServiceError::internal)?
        .default_country;
    let callers: std::collections::HashMap<String, String> = match &*state.active_calls.borrow() {
        ActiveCalls::Known(calls) => calls
            .iter()
            .map(|call| (call.channel_id.clone(), call.caller.clone()))
            .collect(),
        ActiveCalls::Unavailable => Default::default(),
    };
    let now = DateTime::now().timestamp_millis();
    let mut participants = Vec::with_capacity(sessions.len());
    for session in sessions {
        let caller = match callers.get(&session.channel).filter(|c| !c.is_empty()) {
            Some(caller) => {
                let internal = find_extension(&tenant.db, caller)
                    .await
                    .map_err(ServiceError::internal)?
                    .is_some();
                Some(if internal {
                    caller.clone()
                } else {
                    shown_number(&normalize(caller, &country), numbers_visible)
                })
            }
            None => None,
        };
        let joined_ms = (now - session.joined_at.timestamp_millis()).max(0);
        participants.push(LiveParticipant {
            channel: session.channel,
            caller,
            role: session.role,
            muted: session.muted,
            joined_s: u64::try_from(joined_ms / 1000).unwrap_or(0),
        });
    }
    let locked = state
        .services
        .conferences()
        .is_locked(tenant.slug.as_str(), number)
        .await;
    Ok(ConferenceLive {
        number: room.number,
        name: room.name,
        locked,
        participants,
    })
}

/// Comando sul partecipante `channel` della sala `number`. `NotFound` se la
/// sala non è del tenant o il canale non è in quella sala; `Unavailable` se
/// l'applicazione ARI non è collegata o Asterisk non risponde.
pub async fn participant_command(
    state: &AppState,
    tenant: &TenantContext,
    number: &str,
    channel: &str,
    command: ParticipantCommand,
) -> Result<(), ServiceError> {
    find(tenant, number).await?;
    let control = state.services.conference_control(state.mongo.clone())?;
    match command {
        ParticipantCommand::Mute => control.mute(&tenant.slug, number, channel).await,
        ParticipantCommand::Unmute => control.unmute(&tenant.slug, number, channel).await,
        ParticipantCommand::Kick => control.kick(&tenant.slug, number, channel).await,
    }
}

/// Comando sulla sala `number`: blocca, sblocca o chiude. `NotFound` se la
/// sala non è del tenant, non è aperta (blocco) o è vuota (chiusura).
pub async fn room_command(
    state: &AppState,
    tenant: &TenantContext,
    number: &str,
    command: RoomCommand,
) -> Result<(), ServiceError> {
    find(tenant, number).await?;
    let control = state.services.conference_control(state.mongo.clone())?;
    match command {
        RoomCommand::Lock => control.lock(&tenant.slug, number, true).await,
        RoomCommand::Unlock => control.lock(&tenant.slug, number, false).await,
        RoomCommand::End => control.end(&tenant.slug, number).await,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pins_are_kept_set_or_removed() {
        let saved = Secret::new("1111");
        assert_eq!(merge_pin(None, Some(&saved)), Some(saved.clone()));
        assert_eq!(
            merge_pin(Some(SecretInput::Keep), Some(&saved)),
            Some(saved.clone())
        );
        assert_eq!(
            merge_pin(Some(SecretInput::Set("2222".to_string())), Some(&saved)),
            Some(Secret::new("2222"))
        );
        assert_eq!(
            merge_pin(Some(SecretInput::Set(String::new())), Some(&saved)),
            None
        );
        assert_eq!(merge_pin(None, None), None);
    }
}
