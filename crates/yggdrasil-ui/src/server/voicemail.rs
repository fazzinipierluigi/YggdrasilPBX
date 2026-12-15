//! Server function di caselle vocali, conferenze ed email del tenant. Il
//! backend (`yggdrasil_server::ui_voicemail`) controlla il permesso sul
//! tenant dell'argomento e chiama i servizi delle API REST. I moduli
//! viaggiano come JSON nel campo `payload`.
//!
//! PIN e password sono solo in scrittura: il server non li manda mai, i
//! moduli li portano vuoti e un campo vuoto lascia il valore salvato.
//! L'audio dei messaggi non passa da qui: il lettore e il download usano le
//! rotte REST (`/{tenant}/voicemail-boxes/…/audio` e `…/download`), che
//! controllano `PersonalData` e scrivono l'audit.

use super::manage::ManageError;
use leptos::prelude::*;
use serde::{Deserialize, Serialize};

fn default_true() -> bool {
    true
}

fn default_ring() -> u32 {
    crate::call_apps::VM_DEFAULT_RING
}

/// Modulo della casella dell'interno. `pin`: il PIN nuovo, vuoto per
/// lasciarlo com'è (il server non lo manda mai); `language`: `it`, `en` o
/// vuoto per la lingua del tenant. Le opzioni dell'interno (`on_*` e
/// `ring_seconds`) dicono quando la chiamata va nella casella; assenti,
/// sono accese con 20 s di squillo.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VoicemailBoxForm {
    pub enabled: bool,
    pub pin: String,
    pub email: String,
    pub attach: bool,
    pub delete_after_email: bool,
    pub language: String,
    pub max_seconds: u32,
    pub max_messages: u32,
    pub skip_pin_on_own_phone: bool,
    #[serde(default = "default_true")]
    pub on_no_answer: bool,
    #[serde(default = "default_true")]
    pub on_busy: bool,
    #[serde(default = "default_true")]
    pub on_unavailable: bool,
    #[serde(default = "default_ring")]
    pub ring_seconds: u32,
}

/// Saluti registrati dal telefono.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct VoicemailGreetings {
    pub unavailable: bool,
    pub busy: bool,
    pub name: bool,
}

/// La casella dell'interno nella sua pagina.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VoicemailBoxView {
    pub form: VoicemailBoxForm,
    pub pin_set: bool,
    pub greetings: VoicemailGreetings,
    pub new: usize,
    pub old: usize,
}

/// Una casella nell'elenco.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Hash)]
pub struct VoicemailBoxRow {
    pub extension: String,
    pub enabled: bool,
    pub new: usize,
    pub old: usize,
}

/// Un messaggio; la riga si indica con `folder` (`inbox`, `old`), `index` e
/// `id`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Hash)]
pub struct VoicemailMessageRow {
    pub id: String,
    pub folder: String,
    pub index: u32,
    /// Censurato senza `PersonalData: Lettura` (numero esterno).
    pub caller: Option<String>,
    pub caller_name: Option<String>,
    /// Ricezione nell'ora locale del tenant, `AAAA-MM-GG hh:mm`.
    pub received: String,
    pub duration_s: u32,
}

/// I messaggi di una casella.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct VoicemailMessagesView {
    pub messages: Vec<VoicemailMessageRow>,
    /// L'utente ha `PersonalData: Lettura`: ascolto e download.
    pub can_listen: bool,
    pub enabled: bool,
}

/// Modulo di una sala. I PIN vuoti restano com'erano; `clear_*` li toglie.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConferenceRoomForm {
    pub name: String,
    pub number: String,
    pub user_pin: String,
    pub admin_pin: String,
    #[serde(default)]
    pub clear_user_pin: bool,
    #[serde(default)]
    pub clear_admin_pin: bool,
    pub max_members: u32,
    pub wait_for_admin: bool,
    pub end_on_admin_leave: bool,
    pub muted_on_join: bool,
    pub announce_count: bool,
    pub join_leave_sound: bool,
    pub music_class: String,
    pub trunk_reachable: bool,
}

/// Una sala letta: il modulo con i PIN vuoti e se ci sono.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConferenceRoomDetail {
    pub form: ConferenceRoomForm,
    pub user_pin_set: bool,
    pub admin_pin_set: bool,
}

/// Una sala nell'elenco.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Hash)]
pub struct ConferenceRoomRow {
    pub number: String,
    pub name: String,
    pub summary: String,
}

/// Chi è in sala. `role`: `admin`, `user`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Hash)]
pub struct ConferenceParticipantRow {
    pub channel: String,
    /// Censurato senza `PersonalData: Lettura` (numero esterno); `None` se
    /// la chiamata non è nota.
    pub caller: Option<String>,
    pub role: String,
    pub muted: bool,
    pub joined_s: u64,
}

/// Vista dal vivo di una sala.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConferenceLiveView {
    pub locked: bool,
    pub participants: Vec<ConferenceParticipantRow>,
}

/// Modulo del server SMTP; `security`: `starttls`, `tls`, `none`;
/// `password` vuota: resta quella salvata.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SmtpForm {
    pub host: String,
    pub port: u32,
    pub security: String,
    pub user: String,
    pub password: String,
    pub from: String,
}

impl std::fmt::Debug for SmtpForm {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SmtpForm")
            .field("host", &self.host)
            .field("port", &self.port)
            .field("security", &self.security)
            .finish_non_exhaustive()
    }
}

/// Impostazioni email del tenant: server SMTP (senza password) e modello.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EmailSettingsView {
    pub smtp: Option<SmtpForm>,
    pub password_set: bool,
    pub subject: String,
    pub body: String,
}

/// Esito della prova di invio: `error` ha solo tipo e codice.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SmtpTestView {
    pub sent: bool,
    pub error: Option<String>,
}

#[cfg(feature = "ssr")]
pub use backend::VoicemailBackend;

#[cfg(feature = "ssr")]
mod backend {
    use super::*;
    use crate::server::manage::ManageFuture;

    /// Implementazione lato server, nel [`crate::server::ManageBackend`].
    #[derive(Debug, Clone, Copy)]
    pub struct VoicemailBackend {
        pub voicemail_box_get: fn(String, String) -> ManageFuture<VoicemailBoxView>,
        pub voicemail_box_save: fn(String, String, String) -> ManageFuture<()>,
        pub voicemail_box_clear_pin: fn(String, String) -> ManageFuture<()>,
        pub voicemail_boxes_list: fn(String) -> ManageFuture<Vec<VoicemailBoxRow>>,
        pub voicemail_messages: fn(String, String) -> ManageFuture<VoicemailMessagesView>,
        pub voicemail_message_move:
            fn(String, String, String, u32, String, String) -> ManageFuture<()>,
        pub voicemail_message_delete: fn(String, String, String, u32, String) -> ManageFuture<()>,
        pub conference_rooms_list: fn(String) -> ManageFuture<Vec<ConferenceRoomRow>>,
        pub conference_room_get: fn(String, String) -> ManageFuture<Option<ConferenceRoomDetail>>,
        pub conference_room_save: fn(String, bool, String) -> ManageFuture<()>,
        pub conference_room_delete: fn(String, String) -> ManageFuture<()>,
        pub conference_live: fn(String, String) -> ManageFuture<ConferenceLiveView>,
        pub conference_participant_command: fn(String, String, String, String) -> ManageFuture<()>,
        pub conference_room_command: fn(String, String, String) -> ManageFuture<()>,
        pub email_settings_get: fn(String) -> ManageFuture<EmailSettingsView>,
        pub smtp_save: fn(String, String) -> ManageFuture<()>,
        pub smtp_clear: fn(String) -> ManageFuture<()>,
        pub smtp_test: fn(String) -> ManageFuture<SmtpTestView>,
        pub email_template_save: fn(String, String, String) -> ManageFuture<()>,
    }
}

/// Backend dal contesto.
#[cfg(feature = "ssr")]
fn backend() -> Result<VoicemailBackend, ManageError> {
    Ok(super::manage::manage_backend()?.voicemail)
}

macro_rules! voicemail_fn {
    ($(#[$doc:meta])* $endpoint:literal, $name:ident ( $($arg:ident : $ty:ty),* $(,)? ) -> $out:ty) => {
        $(#[$doc])*
        #[server(prefix = "/api", endpoint = $endpoint)]
        pub async fn $name(tenant: String, $($arg: $ty),*) -> Result<$out, ManageError> {
            (backend()?.$name)(tenant, $($arg),*).await
        }
    };
}

voicemail_fn!(
    /// Casella dell'interno, senza PIN. `Extensions: Lettura`.
    "voicemail_box_get",
    voicemail_box_get(number: String) -> VoicemailBoxView
);
voicemail_fn!(
    /// `Extensions: Scrittura`.
    "voicemail_box_save",
    voicemail_box_save(number: String, payload: String) -> ()
);
voicemail_fn!(
    /// «Togli il PIN». `Extensions: Scrittura`.
    "voicemail_box_clear_pin",
    voicemail_box_clear_pin(number: String) -> ()
);
voicemail_fn!(/// `Voicemail: Elenco`.
    "voicemail_boxes_list", voicemail_boxes_list() -> Vec<VoicemailBoxRow>);
voicemail_fn!(
    /// Chiamante censurato senza `PersonalData: Lettura`. `Voicemail: Elenco`.
    "voicemail_messages",
    voicemail_messages(number: String) -> VoicemailMessagesView
);
voicemail_fn!(
    /// Sposta la riga in `target` (`old`: segna letto). `Voicemail: Scrittura`.
    "voicemail_message_move",
    voicemail_message_move(
        number: String,
        folder: String,
        index: u32,
        id: String,
        target: String,
    ) -> ()
);
voicemail_fn!(
    /// `Voicemail: Scrittura`.
    "voicemail_message_delete",
    voicemail_message_delete(number: String, folder: String, index: u32, id: String) -> ()
);
voicemail_fn!(/// `Conferences: Elenco`.
    "conference_rooms_list", conference_rooms_list() -> Vec<ConferenceRoomRow>);
voicemail_fn!(
    /// Senza PIN. `Conferences: Elenco`.
    "conference_room_get",
    conference_room_get(number: String) -> Option<ConferenceRoomDetail>
);
voicemail_fn!(
    /// Crea (`creating`) o modifica. `Conferences: Scrittura`.
    "conference_room_save",
    conference_room_save(creating: bool, payload: String) -> ()
);
voicemail_fn!(
    /// `Conferences: Scrittura`.
    "conference_room_delete",
    conference_room_delete(number: String) -> ()
);
voicemail_fn!(
    /// Numeri censurati senza `PersonalData: Lettura`. `Conferences: Elenco`.
    "conference_live",
    conference_live(number: String) -> ConferenceLiveView
);
voicemail_fn!(
    /// `command`: `mute`, `unmute`, `kick`. `Conferences: Scrittura`.
    "conference_participant_command",
    conference_participant_command(number: String, channel: String, command: String) -> ()
);
voicemail_fn!(
    /// `command`: `lock`, `unlock`, `end`. `Conferences: Scrittura`.
    "conference_room_command",
    conference_room_command(number: String, command: String) -> ()
);
voicemail_fn!(/// Senza password. `Cdr: Lettura`, come le altre impostazioni.
    "email_settings_get", email_settings_get() -> EmailSettingsView);
voicemail_fn!(
    /// `Cdr: Scrittura`.
    "smtp_save",
    smtp_save(payload: String) -> ()
);
voicemail_fn!(/// `Cdr: Scrittura`.
    "smtp_clear", smtp_clear() -> ());
voicemail_fn!(/// Email di prova al mittente. `Cdr: Scrittura`.
    "smtp_test", smtp_test() -> SmtpTestView);
voicemail_fn!(
    /// `Cdr: Scrittura`.
    "email_template_save",
    email_template_save(subject: String, body: String) -> ()
);
