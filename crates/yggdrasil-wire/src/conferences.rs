//! Sale di conferenza: la sala (solo se i PIN ci sono, mai il loro valore),
//! la vista dal vivo e i ruoli, come li mandano REST, pannello e TUI.

use serde::{Deserialize, Serialize};

/// Ruolo di chi è in sala.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "snake_case")]
pub enum Role {
    /// Moderatore: blocca la sala, silenzia, espelle.
    Admin,
    User,
}

/// Sala come la vedono REST e pannello: senza PIN, solo se ci sono.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ConferenceRoomView {
    pub name: String,
    pub number: String,
    pub user_pin_set: bool,
    pub admin_pin_set: bool,
    pub max_members: u32,
    pub wait_for_admin: bool,
    pub end_on_admin_leave: bool,
    pub muted_on_join: bool,
    pub announce_count: bool,
    pub join_leave_sound: bool,
    pub music_class: Option<String>,
    pub trunk_reachable: bool,
    pub record: bool,
    pub record_announce_sound: Option<String>,
}

/// Un partecipante nella vista dal vivo.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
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
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ConferenceLive {
    pub number: String,
    pub name: String,
    pub locked: bool,
    pub participants: Vec<LiveParticipant>,
}
